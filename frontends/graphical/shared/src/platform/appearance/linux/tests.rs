//! Real protocol/lifecycle tests on a private D-Bus, never the user's session.
use super::*;
use crate::primitives::controls::Div;
use std::{
    cell::RefCell,
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
use tokio::sync::Notify;

#[test]
fn portal_facts_distinguish_absent_invalid_and_unspecified_values() {
    let mut values = Values::new();
    assert_eq!(snapshot(&values), SystemAppearance::default());
    values.insert(
        NAMESPACE.into(),
        HashMap::from([
            ("color-scheme".into(), OwnedValue::from(1u32)),
            ("reduced-motion".into(), OwnedValue::from(true)),
        ]),
    );
    assert_eq!(
        snapshot(&values),
        SystemAppearance {
            dark: Some(true),
            reduced_motion: None
        }
    );
    values
        .get_mut(NAMESPACE)
        .unwrap()
        .insert("reduced-motion".into(), OwnedValue::from(u32::MAX));
    assert_eq!(snapshot(&values).reduced_motion, Some(false));
    values
        .get_mut(NAMESPACE)
        .unwrap()
        .insert("color-scheme".into(), OwnedValue::from(0u32));
    assert_eq!(snapshot(&values).dark, Some(false));
}

struct Bus {
    directory: PathBuf,
    process: Child,
}
impl Bus {
    fn start() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let directory = std::env::temp_dir().join(format!(
            "kanto-appearance-bus-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&directory).unwrap();
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).unwrap();
        fs::create_dir(directory.join("services")).unwrap();
        let probe = directory.join("activation-probe");
        fs::write(
            &probe,
            format!(
                "#!/bin/sh\nprintf activated > '{}/activated'\n",
                directory.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&probe, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(
            directory.join("services/portal.service"),
            format!(
                "[D-BUS Service]\nName={SERVICE}\nExec={}\n",
                probe.display()
            ),
        )
        .unwrap();
        let config = directory.join("bus.conf");
        fs::write(&config, format!("<busconfig><type>session</type><listen>unix:path={0}/bus</listen><auth>EXTERNAL</auth><servicedir>{0}/services</servicedir><policy context=\"default\"><allow own=\"*\"/><allow send_destination=\"*\"/><allow receive_sender=\"*\"/></policy></busconfig>", directory.display())).unwrap();
        let process = Command::new("dbus-daemon")
            .arg("--nofork")
            .arg(format!("--config-file={}", config.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(fs::File::create(directory.join("daemon.log")).unwrap())
            .spawn()
            .unwrap();
        Self { directory, process }
    }
    fn address(&self) -> String {
        format!("unix:path={}/bus", self.directory.display())
    }
    async fn connect(&mut self) -> Connection {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                assert!(
                    self.process.try_wait().unwrap().is_none(),
                    "owned bus exited"
                );
                if let Ok(connection) = zbus::connection::Builder::address(self.address().as_str())
                    .unwrap()
                    .build()
                    .await
                {
                    return connection;
                }
                futures_timer::Delay::new(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("private bus must become ready")
    }
}
impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        fs::remove_dir_all(&self.directory).unwrap();
    }
}

#[derive(Clone, Default)]
struct Portal {
    values: Arc<Mutex<HashMap<String, OwnedValue>>>,
    reads: Arc<AtomicUsize>,
    completed: Arc<AtomicUsize>,
    paused: Arc<AtomicBool>,
    release: Arc<Notify>,
}
impl Portal {
    fn set(&self, dark: u32, motion: u32) {
        *self.values.lock().unwrap() = HashMap::from([
            ("color-scheme".into(), OwnedValue::from(dark)),
            ("reduced-motion".into(), OwnedValue::from(motion)),
        ]);
    }
    async fn serve(&self, bus: &Bus) -> Connection {
        zbus::connection::Builder::address(bus.address().as_str())
            .unwrap()
            .serve_at(PATH, self.clone())
            .unwrap()
            .name(SERVICE)
            .unwrap()
            .build()
            .await
            .unwrap()
    }
    async fn changed(connection: &Connection) {
        connection
            .emit_signal(
                None::<&str>,
                PATH,
                INTERFACE,
                "SettingChanged",
                &(NAMESPACE, "color-scheme", OwnedValue::from(1u32)),
            )
            .await
            .unwrap();
    }
}
#[zbus::interface(name = "org.freedesktop.portal.Settings")]
impl Portal {
    async fn read_all(&self, namespaces: Vec<String>) -> Values {
        assert_eq!(namespaces, [NAMESPACE]);
        let values = self
            .values
            .lock()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.try_clone().unwrap()))
            .collect();
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.paused.load(Ordering::SeqCst) {
            self.release.notified().await;
        }
        self.completed.fetch_add(1, Ordering::SeqCst);
        HashMap::from([(NAMESPACE.into(), values)])
    }
}

#[derive(Default)]
struct Control {
    connection: RefCell<Option<Connection>>,
    signals: RefCell<Option<(Signal<SystemAppearance>, Signal<Option<String>>)>>,
}
fn root(control: Rc<Control>) -> Element {
    let system = use_signal(SystemAppearance::default);
    let mut error = use_signal(|| None);
    let connection = use_hook(|| {
        *control.signals.borrow_mut() = Some((system, error));
        control.connection.borrow_mut().take().unwrap()
    });
    use_future(move || {
        let connection = connection.clone();
        async move {
            if let Err(message) = watch_connection(connection, system, error).await {
                error.set(Some(message));
            }
        }
    });
    rsx! { Div { "Owned portal observer" } }
}
async fn until(dom: &mut VirtualDom, condition: impl Fn() -> bool, description: &str) {
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            dom.render_immediate_to_vec();
            if condition() {
                return;
            }
            // Test-only bounded wake interval also observes the service counters,
            // which deliberately are not Dioxus reactive application state.
            futures_timer::Delay::new(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect(description);
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "starts an owned private dbus-daemon; run explicitly"]
async fn isolated_portal_arrival_changes_restart_timeout_and_root_disposal() {
    let mut bus = Bus::start();
    let admin = bus.connect().await;
    let dbus = zbus::fdo::DBusProxy::new(&admin).await.unwrap();
    assert!(dbus
        .list_activatable_names()
        .await
        .unwrap()
        .iter()
        .any(|name| name.as_str() == SERVICE));
    let connection = bus.connect().await;
    let observer_name = connection.unique_name().unwrap().to_owned();
    let control = Rc::new(Control {
        connection: RefCell::new(Some(connection)),
        ..Default::default()
    });
    let mut dom = VirtualDom::new_with_props(root, control.clone());
    dom.rebuild_in_place();
    let (system, error) = control.signals.borrow().unwrap();
    until(
        &mut dom,
        || error.peek().is_some(),
        "absent portal must report unavailability",
    )
    .await;
    assert_eq!(*system.peek(), SystemAppearance::default());
    assert!(
        !bus.directory.join("activated").exists(),
        "ReadAll must not activate even an advertised service"
    );

    let portal = Portal::default();
    portal.set(1, 1);
    let service = portal.serve(&bus).await;
    until(
        &mut dom,
        || system.peek().dark == Some(true) && system.peek().reduced_motion == Some(true),
        "portal arrival must refresh facts",
    )
    .await;
    assert!(error.peek().is_none());
    portal.set(0, 0);
    // The deliberately old signal payload is an invalidation, not a replacement
    // for the actual current snapshot. It must not revert the newer facts.
    Portal::changed(&service).await;
    until(
        &mut dom,
        || system.peek().dark == Some(false) && system.peek().reduced_motion == Some(false),
        "current snapshot must win over stale queued values",
    )
    .await;
    portal
        .values
        .lock()
        .unwrap()
        .insert("reduced-motion".into(), OwnedValue::from(true));
    Portal::changed(&service).await;
    until(
        &mut dom,
        || system.peek().reduced_motion.is_none(),
        "mistyped facts must become unknown",
    )
    .await;
    assert_eq!(error.peek().as_deref(), Some(INCOMPLETE));

    portal.paused.store(true, Ordering::SeqCst);
    Portal::changed(&service).await;
    until(
        &mut dom,
        || error.peek().as_deref() == Some(UNAVAILABLE),
        "ReadAll must time out within its bound",
    )
    .await;
    assert_eq!(
        system.peek().dark,
        Some(false),
        "timeout keeps the last fact"
    );
    assert!(system.peek().reduced_motion.is_none());
    portal.paused.store(false, Ordering::SeqCst);
    portal.release.notify_waiters();
    portal.set(1, 1);
    Portal::changed(&service).await;
    until(
        &mut dom,
        || system.peek().dark == Some(true),
        "valid notification must recover after read timeout",
    )
    .await;

    let reads = portal.reads.load(Ordering::SeqCst);
    portal.paused.store(true, Ordering::SeqCst);
    Portal::changed(&service).await;
    until(
        &mut dom,
        || portal.reads.load(Ordering::SeqCst) > reads,
        "old owner must have a pending read",
    )
    .await;
    service.release_name(SERVICE).await.unwrap();
    until(
        &mut dom,
        || system.peek().dark.is_none(),
        "departed owner must invalidate its facts",
    )
    .await;
    let replacement = Portal::default();
    replacement.set(0, 0);
    let new_service = replacement.serve(&bus).await;
    until(
        &mut dom,
        || system.peek().dark == Some(false),
        "new owner must restore observation",
    )
    .await;
    let completed = portal.completed.load(Ordering::SeqCst);
    portal.release.notify_waiters();
    until(
        &mut dom,
        || portal.completed.load(Ordering::SeqCst) > completed,
        "old service really sent its late reply",
    )
    .await;
    assert_eq!(
        *system.peek(),
        SystemAppearance {
            dark: Some(false),
            reduced_motion: Some(false)
        }
    );

    let mut detached = dbus
        .receive_name_owner_changed_with_args(&[(0, observer_name.as_str())])
        .await
        .unwrap();
    drop(dom);
    let event = tokio::time::timeout(Duration::from_secs(3), detached.next())
        .await
        .expect("root disposal must release its connection")
        .unwrap();
    assert!(event.args().unwrap().new_owner().is_none());
    assert!(
        system.try_read().is_err(),
        "disposed root signals cannot receive callbacks"
    );
    drop(new_service);
    drop(service);
    assert!(!bus.directory.join("activated").exists());
}
