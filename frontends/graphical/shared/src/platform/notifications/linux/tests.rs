//! Real D-Bus wire checks on an owned disposable bus, never the session bus.
use super::*;
use std::{
    fs,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
};
struct Bus {
    path: PathBuf,
    child: Child,
}
impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.path);
    }
}
impl Bus {
    fn start() -> Self {
        let path = std::env::temp_dir().join(format!(
            "kanto-notifications-bus-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let config = path.join("bus.conf");
        fs::write(&config, format!("<busconfig><type>session</type><listen>unix:path={}/bus</listen><auth>EXTERNAL</auth><policy context=\"default\"><allow own=\"*\"/><allow send_destination=\"*\"/><allow receive_sender=\"*\"/></policy></busconfig>", path.display())).unwrap();
        let executable = std::env::var_os("KANTO_TEST_DBUS_DAEMON").map_or_else(
            || PathBuf::from("dbus-daemon"),
            |value| {
                let path = PathBuf::from(value);
                assert!(
                    path.is_absolute() && path.is_file(),
                    "Explicit private-bus fixture executable is unavailable."
                );
                path
            },
        );
        let child = Command::new(executable)
            .arg("--nofork")
            .arg(format!("--config-file={}", config.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Self { path, child }
    }
    fn address(&self) -> String {
        format!("unix:path={}/bus", self.path.display())
    }
    async fn connect(&mut self) -> Connection {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                assert!(self.child.try_wait().unwrap().is_none());
                if let Ok(c) = zbus::connection::Builder::address(self.address().as_str())
                    .unwrap()
                    .build()
                    .await
                {
                    return c;
                }
                futures_timer::Delay::new(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap()
    }
}
#[derive(Clone)]
struct Server {
    delivered: Arc<Mutex<Vec<(String, bool)>>>,
    zero_id: bool,
    sound: bool,
    delayed_reply: bool,
    capability_gate: Option<Arc<(tokio::sync::Notify, tokio::sync::Notify)>>,
}
impl Default for Server {
    fn default() -> Self {
        Self {
            delivered: Default::default(),
            zero_id: false,
            sound: true,
            delayed_reply: false,
            capability_gate: None,
        }
    }
}
#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    async fn get_capabilities(&self) -> Vec<String> {
        if let Some(gate) = &self.capability_gate {
            gate.0.notify_one();
            gate.1.notified().await;
        }
        if self.sound {
            vec!["sound".into()]
        } else {
            vec![]
        }
    }
    async fn notify(
        &self,
        app: String,
        replaces: u32,
        icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expiry: i32,
    ) -> u32 {
        assert_eq!(app, "Kanto Bot");
        assert_eq!(replaces, 0);
        assert!(icon.is_empty());
        assert_eq!(summary, "Kanto Bot");
        assert!(actions.is_empty());
        assert_eq!(expiry, -1);
        let silent = bool::try_from(hints.get("suppress-sound").unwrap()).unwrap();
        assert!(bool::try_from(hints.get("transient").unwrap()).unwrap());
        self.delivered.lock().unwrap().push((body, silent));
        if self.delayed_reply {
            futures_timer::Delay::new(Duration::from_secs(3)).await;
        }
        if self.zero_id {
            0
        } else {
            42
        }
    }
}
#[tokio::test(flavor = "current_thread")]
#[ignore = "starts only an owned disposable dbus-daemon; run explicitly"]
async fn native_wire_permission_sound_revocation_and_unconfirmed_outcome() {
    let mut bus = Bus::start();
    let client = bus.connect().await;
    let proxy = proxy_connection(client).await.unwrap();
    assert_eq!(permission_proxy(&proxy).await, Permission::Unavailable);
    let server = Server::default();
    let view = server.delivered.clone();
    let service = zbus::connection::Builder::address(bus.address().as_str())
        .unwrap()
        .name(SERVICE)
        .unwrap()
        .serve_at(PATH, server)
        .unwrap()
        .build()
        .await
        .unwrap();
    assert_eq!(
        permission_proxy(&proxy).await,
        Permission::LinuxService { sound: true }
    );
    assert_eq!(
        deliver_proxy(&proxy, "A run finished.", false, None, Permit::default()).await,
        Delivery::Accepted
    );
    assert_eq!(
        deliver_proxy(&proxy, "A run failed.", true, None, Permit::default()).await,
        Delivery::Accepted
    );
    let revoked = Permit::default();
    revoked.revoke();
    assert_eq!(
        deliver_proxy(&proxy, "Must not display", true, None, revoked).await,
        Delivery::Suppressed
    );
    assert_eq!(
        *view.lock().unwrap(),
        vec![
            ("A run finished.".into(), true),
            ("A run failed.".into(), false)
        ]
    );
    service
        .object_server()
        .remove::<Server, _>(PATH)
        .await
        .unwrap();
    service
        .object_server()
        .at(
            PATH,
            Server {
                zero_id: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        deliver_proxy(&proxy, "Unconfirmed", false, None, Permit::default()).await,
        Delivery::Unknown
    );
}
#[tokio::test(flavor = "current_thread")]
#[ignore = "starts only an owned disposable dbus-daemon; run explicitly"]
async fn physical_dispatch_rechecks_revocation_sound_and_unknown_reply_without_resend() {
    let mut bus = Bus::start();
    let client = bus.connect().await;
    let proxy = proxy_connection(client).await.unwrap();
    let gate = Arc::new((tokio::sync::Notify::new(), tokio::sync::Notify::new()));
    let server = Server {
        sound: false,
        capability_gate: Some(gate.clone()),
        ..Default::default()
    };
    let view = server.delivered.clone();
    let service = zbus::connection::Builder::address(bus.address().as_str())
        .unwrap()
        .name(SERVICE)
        .unwrap()
        .serve_at(PATH, server)
        .unwrap()
        .build()
        .await
        .unwrap();
    let permit = Permit::default();
    let held = permit.clone();
    let retire = async {
        gate.0.notified().await;
        permit.revoke();
        gate.1.notify_one();
    };
    let (delivery, ()) = tokio::join!(
        deliver_proxy(&proxy, "Retired while checking service", true, None, held),
        retire
    );
    assert_eq!(delivery, Delivery::Suppressed);
    assert!(view.lock().unwrap().is_empty());
    service
        .object_server()
        .remove::<Server, _>(PATH)
        .await
        .unwrap();
    let server = Server {
        sound: false,
        ..Default::default()
    };
    let view = server.delivered.clone();
    service.object_server().at(PATH, server).await.unwrap();
    assert_eq!(
        deliver_proxy(&proxy, "Silent service", true, None, Permit::default()).await,
        Delivery::Accepted
    );
    assert_eq!(*view.lock().unwrap(), vec![("Silent service".into(), true)]);
    let invalid = Some(kanto_contracts::device_preferences::QuietHours {
        start_minute: 2,
        end_minute: 2,
    });
    assert_eq!(
        deliver_proxy(
            &proxy,
            "Invalid quiet hours",
            true,
            invalid,
            Permit::default()
        )
        .await,
        Delivery::Suppressed
    );
    assert_eq!(view.lock().unwrap().len(), 1);
    service
        .object_server()
        .remove::<Server, _>(PATH)
        .await
        .unwrap();
    let server = Server {
        delayed_reply: true,
        ..Default::default()
    };
    let view = server.delivered.clone();
    service.object_server().at(PATH, server).await.unwrap();
    assert_eq!(
        deliver_proxy(
            &proxy,
            "Accepted but reply lost",
            false,
            None,
            Permit::default()
        )
        .await,
        Delivery::Unknown
    );
    assert_eq!(
        view.lock().unwrap().len(),
        1,
        "unknown is one attempted external effect, not replay"
    );
}
