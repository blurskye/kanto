//! Owns packaged Linux daemon startup, local TCP and Unix listeners, and managed shutdown.
//! `launch` validates the package and creates the executor; `run` opens installed
//! resources, assembles authenticated routes and starts background owners.
//! It does not implement domain operations or a second resource lifecycle;
//! runtime modules own behavior and `lifecycle` supplies shared startup and cleanup.
#[cfg(feature = "iroh")]
use crate::lifecycle::bounded_machine_shutdown;
use crate::lifecycle::{
    open_resources, shutdown_signal, start_dispatchers, stop_owned_work, with_cleanup_failures,
    InstallationAuthority, OWNED_SHUTDOWN_BOUND,
};
use anyhow::{ensure, Context, Result};
use dioxus::server::axum::{
    self,
    extract::Extension,
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use kanto_api::{auth::http::HttpState, host};
use kanto_contracts::daemon::{DaemonPrincipal, DaemonReady, API_VERSION, DEFAULT_PORT};
use kanto_platform::installation::Directory;
use kanto_runtime::identity::{IdentityService, Principal};
use private_socket::{LocalIngress, PrivateSocket};
use std::{
    net::{Ipv4Addr, Ipv6Addr},
    os::unix::fs::PermissionsExt,
    sync::Arc,
};
use tokio::sync::watch;
pub(crate) mod connectors;
mod local_sign_in;
mod package;
mod private_socket;
#[cfg(test)]
mod tests;

#[derive(Clone)]
struct State {
    ready: DaemonReady,
    identity: IdentityService,
    shutdown: watch::Sender<bool>,
    lifecycle: Arc<kanto_runtime::resources::RuntimeLifecycle>,
}
async fn ready(
    Extension(state): Extension<State>,
    local: Option<Extension<LocalIngress>>,
) -> Result<Json<DaemonReady>, StatusCode> {
    let _local = local.ok_or(StatusCode::NOT_FOUND)?;
    let mut ready = state.ready;
    ready.setup_required = !state
        .identity
        .owner_configured()
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(Json(ready))
}
async fn session(Extension(principal): Extension<Principal>) -> Json<DaemonPrincipal> {
    Json(DaemonPrincipal {
        user_id: principal.user_id().into(),
    })
}
async fn shutdown(
    Extension(state): Extension<State>,
    Extension(principal): Extension<Principal>,
) -> Result<Json<()>, StatusCode> {
    if !principal.is_admin() {
        return Err(StatusCode::FORBIDDEN);
    }
    // Close admission before ingress drains so no new attempt starts while
    // accepted work is being stopped and joined.
    state.lifecycle.request_stop();
    state.shutdown.send_replace(true);
    Ok(Json(()))
}
async fn stopped(mut receiver: watch::Receiver<bool>) {
    while !*receiver.borrow_and_update() {
        if receiver.changed().await.is_err() {
            break;
        }
    }
}

/// Called before creating a Tokio executor, so environment-based Dioxus asset
/// configuration is set once before any worker threads or frontend are created.
pub fn launch(app: fn() -> dioxus::prelude::Element) -> Result<()> {
    ensure!(
        !cfg!(debug_assertions),
        "Managed daemon requires a production bundle; use scripts/package-daemon.sh."
    );
    let executable = std::env::current_exe()?.canonicalize()?;
    let package_dir = executable
        .parent()
        .context("Daemon executable has no package directory.")?;
    package::verify(package_dir, &executable)?;
    std::env::set_var("DIOXUS_PUBLIC_PATH", package_dir.join("public"));
    let data_dir = kanto_platform::paths::default_data_dir()?;
    // Effect-free preflight before the managed root or daemon.lock exists.
    kanto_runtime::resources::ensure_supported_installation_configuration(&data_dir)?;
    let directory = Arc::new(Directory::open(&data_dir)?);
    let port = match std::env::var("KANTO_DAEMON_PORT") {
        Ok(value) => value.parse::<u16>()?,
        Err(std::env::VarError::NotPresent) => DEFAULT_PORT,
        Err(error) => return Err(error.into()),
    };
    ensure!(port > 0, "Managed daemon port must be nonzero.");
    if let Ok(configured) = std::env::var("KANTO_PUBLIC_ORIGIN") {
        ensure!(configured == format!("http://localhost:{port}"), "Managed daemon requires its localhost origin; use standalone hosting for other origins.");
    }
    tokio::runtime::Runtime::new()?.block_on(run(directory, port, host::ssr_frontend(app)))
}

fn optional_ipv6_unavailable(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::AddrNotAvailable
        || [
            rustix::io::Errno::AFNOSUPPORT,
            rustix::io::Errno::PROTONOSUPPORT,
        ]
        .iter()
        .any(|errno| error.raw_os_error() == Some(errno.raw_os_error()))
}

pub(crate) async fn run(
    directory: Arc<Directory>,
    port: u16,
    frontend: host::Frontend,
) -> Result<()> {
    // The same secured `daemon.lock` gate standalone hosting takes, before any
    // bootstrap or pending database transition. It stays locked through owned
    // cleanup and is attached to the runtime handles below.
    let authority = InstallationAuthority::acquire_at(Arc::clone(&directory))?;
    // Bind before migrations or bootstrap. A foreign port cannot cause a second
    // executor/store to begin work, nor is it sent credentials during readiness.
    let tcp = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .context("Cannot bind daemon port; no alternate port will be selected.")?;
    // IPv6 loopback is optional: a host without that address family still serves
    // IPv4 and the private socket. Any other failure, including another process
    // already holding this port on IPv6, still stops startup.
    let tcp6 = match tokio::net::TcpListener::bind((Ipv6Addr::LOCALHOST, port)).await {
        Ok(listener) => Some(listener),
        Err(error) if optional_ipv6_unavailable(&error) => None,
        Err(error) => return Err(error).context("Cannot bind IPv6 localhost daemon port."),
    };
    let origin = format!("http://localhost:{port}");
    let startup_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(25);
    let resources = tokio::time::timeout_at(startup_deadline, open_resources(&authority))
        .await
        .context("Canonical store startup timed out.")??;
    if !tokio::time::timeout_at(
        startup_deadline,
        resources.store.identity().owner_configured(),
    )
    .await
    .context("Identity startup timed out.")??
    {
        resources
            .store
            .identity()
            .ensure_initialization_token(&directory.path)?;
        eprintln!(
            "First-owner proof is in {}. Enter it in setup; do not share or log it.",
            directory.path.join("initialization-token").display()
        );
    }
    let (stop, _) = watch::channel(false);
    let state = State {
        ready: DaemonReady {
            api_version: API_VERSION,
            installation_id: directory.identity()?,
            instance_id: format!("{:032x}", rand::random::<u128>()),
            origin: origin.clone(),
            setup_required: false,
        },
        identity: resources.store.identity().clone(),
        shutdown: stop.clone(),
        lifecycle: resources.handles.lifecycle.clone(),
    };
    // Local-only routes refuse every caller without the private-socket marker.
    let services = Router::new()
        .route("/api/daemon/ready", post(ready))
        .route("/api/daemon/session", post(session))
        .route("/api/daemon/shutdown", post(shutdown))
        .route(
            "/api/daemon/local-session",
            post(local_sign_in::local_session),
        )
        .route("/api/daemon/web-link", post(local_sign_in::web_link))
        .route("/api/auth/link", get(local_sign_in::redeem_web_link))
        .layer(Extension(state));
    let (resources, connectors) = connectors::install(resources).await?;
    let mut security = HttpState::new(&resources.store, directory.path.clone(), &origin)?;
    let endpoint = security.policy.engine_endpoint(tcp.local_addr()?)?;
    let _ = resources.handles.engine_endpoint.set(endpoint);
    let ready_identity = resources.store.identity().clone();
    let languages = host::LanguageRuntime::new(&resources, &security)?;
    let app = languages
        .attach(host::router_with(
            frontend,
            resources.clone(),
            security,
            services,
        ))
        .layer(Extension(connectors.as_ref().clone()));
    let app = connectors::with_hook_capabilities(app, &resources);
    // Bind the private socket before starting machine ingress or the task
    // dispatcher: a failure here returns with no owned background work or Iroh
    // endpoint to leak. A stale socket file after such a failure is removed by
    // the next actual lock holder.
    let socket = directory.socket_path();
    if std::fs::symlink_metadata(&socket).is_ok() {
        directory.check_socket()?;
        std::fs::remove_file(&socket)?;
    }
    let unix = tokio::net::UnixListener::bind(&socket)?;
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
    #[cfg(feature = "iroh")]
    let iroh = tokio::time::timeout_at(
        startup_deadline,
        kanto_api::iroh_runtime::native::start_server(resources.clone(), app.clone(), &origin),
    )
    .await
    .context("Machine ingress startup timed out.")??;
    #[cfg(feature = "iroh")]
    if !ready_identity.owner_configured().await.unwrap_or(true) {
        match iroh
            .create_bootstrap_ticket(kanto_platform::clock::unix_timestamp())
            .await
        {
            Ok(ticket) => {
                eprintln!("Pair the first device (owner) with this one-time ticket:\n{ticket}");
                kanto_api::iroh_runtime::print_ticket_qr(&ticket);
            }
            Err(error) => eprintln!("Pairing ticket unavailable: {error}"),
        }
    }
    #[cfg(feature = "iroh")]
    let app = iroh.with_machine_ingress(app);
    // Capture the owner-injected router for in-process SSR only after the machine
    // layer is installed, so SSR calls see the same routes as HTTP callers. In-process
    // requests re-enter the gate and share the same language Arc.
    let app = crate::presentation::attach(app);
    let unix_app = app.clone().layer(Extension(LocalIngress));
    // The dispatcher starts only after every fallible identity/ingress/socket
    // step, so a startup failure cannot leak its background discovery loop.
    // Every later exit, including a serve error, stops it through
    // `stop_owned_work` before the installation lock is released.
    let tasks = match start_dispatchers(&resources, connectors.clone()).await {
        Ok(tasks) => tasks,
        Err(error) => {
            #[cfg(feature = "iroh")]
            let error =
                with_cleanup_failures(error, [bounded_machine_shutdown(iroh.shutdown()).await]);
            return Err(error);
        }
    };
    if let Err(error) = languages.start() {
        // Every cleanup step runs even when an earlier one fails.
        let error = with_cleanup_failures(
            error,
            [
                stop_owned_work(&resources, tasks, OWNED_SHUTDOWN_BOUND)
                    .await
                    .map(drop),
                languages.shutdown(OWNED_SHUTDOWN_BOUND).await,
            ],
        );
        #[cfg(feature = "iroh")]
        let error = with_cleanup_failures(error, [bounded_machine_shutdown(iroh.shutdown()).await]);
        return Err(error);
    }
    eprintln!("Kanto Bot runtime listening at {origin}");
    let signal = async {
        shutdown_signal().await;
        resources.handles.lifecycle.request_stop();
        stop.send_replace(true);
    };
    let servers = async {
        // Both network families and private native ingress share this exact app.
        tokio::try_join!(
            async {
                axum::serve(tcp, app.clone())
                    .with_graceful_shutdown(stopped(stop.subscribe()))
                    .await
            },
            async {
                match tcp6 {
                    Some(listener) => {
                        axum::serve(listener, app.clone())
                            .with_graceful_shutdown(stopped(stop.subscribe()))
                            .await
                    }
                    None => Ok(()),
                }
            },
            async {
                axum::serve(PrivateSocket::new(unix), unix_app)
                    .with_graceful_shutdown(stopped(stop.subscribe()))
                    .await
            },
        )
    };
    tokio::pin!(servers);
    let finished = tokio::select! {
        result = &mut servers => Some(result),
        _ = signal => None,
        _ = stopped(stop.subscribe()) => None,
    };
    // Close the owned gate on EVERY exit, including serve errors, before
    // waiting for live response bodies. Language/PTY/provider work cannot keep
    // ingress drain waiting until cleanup is finally allowed to start.
    resources.handles.lifecycle.request_stop();
    stop.send_replace(true);
    let draining = async {
        match finished {
            Some(result) => result,
            None => tokio::time::timeout(std::time::Duration::from_secs(10), &mut servers)
                .await
                .unwrap_or_else(|_| {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "Daemon ingress did not drain within shutdown bound.",
                    ))
                }),
        }
    };
    let cleaning = async {
        let (owned, language) = tokio::join!(
            stop_owned_work(&resources, tasks, OWNED_SHUTDOWN_BOUND),
            languages.shutdown(OWNED_SHUTDOWN_BOUND)
        );
        language?;
        owned
    };
    let (result, owned) = tokio::join!(draining, cleaning);
    #[cfg(feature = "iroh")]
    let iroh_shutdown = tokio::time::timeout(std::time::Duration::from_secs(5), iroh.shutdown())
        .await
        .context("Machine ingress shutdown timed out.");
    // The lock remains held until all ingress has stopped. Stale socket files
    // after SIGKILL are removed only by the next actual lock holder.
    std::fs::remove_file(&socket)?;
    #[cfg(feature = "iroh")]
    iroh_shutdown??;
    owned?;
    result?;
    Ok(())
}
