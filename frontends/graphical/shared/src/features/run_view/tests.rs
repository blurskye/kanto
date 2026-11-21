use super::*;
use crate::primitives::controls::Div;
#[test]
fn late_acceptance_is_discoverable_and_does_not_replace_newer_intent() {
    fn fixture() -> Element {
        let relay = crate::features::authority_retirement::provide();
        crate::features::authority_retirement::provide_root_authority(&relay.capture());
        let mut app = use_signal(AppState::default);
        use_hook(move || {
            app.with_mut(|s| {
                s.auth.binding = Some(kanto_contracts::identity::SessionBinding {
                    runtime_id: "a".repeat(32),
                    principal_id: "alice".into(),
                    session_id: "b".repeat(64),
                });
                s.projects.selected_id = Some("project-a".into());
                s.chat.pending_run_chat_id = Some(0);
            });
            let source = capture(app);
            assert!(
                source.current(),
                "The actual mounted source starts current before the ABA"
            );
            app.write()
                .runtime
                .set_model_override("provider", "b".into());
            app.write()
                .runtime
                .set_model_override("provider", "a".into());
            assert!(
                !source.current(),
                "equal returning pins must not revive old intent"
            );
            app.write().chat.input = "newer draft".into();
            let started = kanto_contracts::runs::StartedAgentRun {
                run_id: "accepted-run".into(),
                chat_id: 7,
                title: "Accepted elsewhere".into(),
            };
            assert!(!source.accepted(&started, None));
            assert_eq!(app.peek().projects.chats[0].id, 7);
            assert_eq!(app.peek().chat.selected_chat, 0);
            assert_eq!(app.peek().chat.input, "newer draft");
            assert_eq!(app.peek().chat.pending_run_chat_id, None);
            assert!(app.peek().chat.submission_notice.is_some());
            // A changed authority cannot even insert a sidebar receipt.
            app.write().auth.binding = Some(kanto_contracts::identity::SessionBinding {
                runtime_id: "1".repeat(32),
                principal_id: "another-principal".into(),
                session_id: "2".repeat(64),
            });
            assert!(!source.accepted(
                &kanto_contracts::runs::StartedAgentRun {
                    chat_id: 8,
                    ..started
                },
                None
            ));
            assert_eq!(app.peek().projects.chats.len(), 1);
            let loading = capture(app);
            app.write().chat.loading_chat = true;
            app.write()
                .runtime
                .set_thinking_override(kanto_contracts::providers::ThinkingVariant::Default);
            assert!(!loading.current());
            loading.release_loading();
            assert!(!app.peek().chat.loading_chat);
            app.write().chat.clear_attachments();
            app.write().chat.loading_chat = true;
            loading.release_loading();
            assert!(
                app.peek().chat.loading_chat,
                "an earlier load cannot settle a newer loading generation"
            );
        });
        rsx! { Div {} }
    }
    VirtualDom::new(fixture).rebuild_in_place();
}
