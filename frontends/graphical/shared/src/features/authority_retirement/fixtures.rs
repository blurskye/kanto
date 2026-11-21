//! Mounted test composition using the SAME production lifetime/custody owners.
//! Not backend authentication. No provider/OS effects or native-session invention.
#![cfg(test)]
use super::*;

pub(crate) fn provide(app: Signal<AppState>) -> Relay {
    #[cfg(all(
        target_os = "linux",
        any(feature = "webview", feature = "device-store"),
        not(feature = "server")
    ))]
    {
        crate::platform::device_preferences::fixtures::provide();
        // Tests with an explicitly injected verified/denied endpoint retain it.
        // Offline is a transport result, NOT an authenticated native session.
        use_hook(|| {
            if try_consume_context::<crate::features::session::Connection>().is_none() {
                provide_context(crate::features::session::Connection {
                    endpoint: Err(kanto_client::connection::ClientError::Offline),
                    owner: dioxus::core::current_scope_id(),
                    run_observer: Default::default(),
                });
            }
        });
        #[cfg(feature = "webview")]
        crate::features::appearance::provide_test();
        let relay = super::provide();
        let epoch = relay.capture();
        provide_root_authority(&epoch);
        use_context_provider(|| app);
        crate::features::session::provide();
        let operations = crate::features::session::operations::use_owner();
        use_context_provider(|| operations);
        crate::features::conversations::composer::access::provide();
        workspace::provide(app);
        let device = crate::features::device_preferences::provide(app);
        // Subscribe this test root to actual load completion/error. Peek-only
        // external probes cannot wake a VDOM whose IO task has no visible UI.
        let _ = device.ready.read();
        let _ = device.error.read();
        let notifications = crate::features::notifications::retained_state_for_test();
        register(&epoch, app, notifications, device)
            .expect("disposable SAME native root registration");
        relay
    }
    #[cfg(not(all(
        target_os = "linux",
        any(feature = "webview", feature = "device-store"),
        not(feature = "server")
    )))]
    super::provide_test_root(app)
}

/// Wait for the actual disposable record read, not a fabricated ready flag.
/// The sink lets renderer-facing fixtures retain ALL mutations for their guards.
pub(crate) fn settle_with(dom: &mut VirtualDom, mut observe: impl FnMut(dioxus::core::Mutations)) {
    #[cfg(all(
        target_os = "linux",
        any(feature = "webview", feature = "device-store"),
        not(feature = "server")
    ))]
    {
        let device = dom
            .in_scope(ScopeId::APP, try_consume_context::<DeviceExperience>)
            .expect("fixture must mount the SAME real device owner");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(3), async {
                loop {
                    observe(dom.render_immediate_to_vec());
                    if *device.ready.peek() {
                        break;
                    }
                    assert!(
                        device.error.peek().is_none(),
                        "disposable device record load failed"
                    );
                    dom.wait_for_work().await;
                }
            })
            .await
            .expect("actual disposable device read must finish");
        });
    }
    #[cfg(not(all(
        target_os = "linux",
        any(feature = "webview", feature = "device-store"),
        not(feature = "server")
    )))]
    {
        let _ = (&mut *dom, &mut observe);
    }
}
pub(crate) fn settle(dom: &mut VirtualDom) {
    settle_with(dom, |_| {});
}
