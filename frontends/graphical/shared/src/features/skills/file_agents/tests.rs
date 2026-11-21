use super::*;
use kanto_client::connection::ClientError;
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

#[derive(Default)]
struct Control {
    active: Option<Signal<bool>>,
    app: Option<Signal<AppState>>,
    replies: VecDeque<Result<serde_json::Value, ClientError>>,
    calls: usize,
}
fn root(control: Rc<RefCell<Control>>) -> Element {
    let app = use_signal(|| {
        let mut state = AppState::default();
        state.auth.binding = Some(kanto_contracts::identity::SessionBinding {
            runtime_id: "a".repeat(32),
            principal_id: "owner".into(),
            session_id: "b".repeat(64),
        });
        state
    });
    let active = use_signal(|| true);
    use_hook(|| {
        control.borrow_mut().active = Some(active);
        control.borrow_mut().app = Some(app);
    });
    use_context_provider(|| {
        let wire = control.clone();
        session::Connection {
            endpoint: Ok(
                kanto_client::in_process::InProcessConnection::from_dispatch(move |path, _, _| {
                    assert_eq!(path, "/api/settings/agents/files");
                    let mut wire = wire.borrow_mut();
                    wire.calls += 1;
                    let reply = wire.replies.pop_front().expect("queued response");
                    Box::pin(async move {
                        reply.map(|value| {
                            kanto_client::in_process::InProcessBody::from_bytes(
                                serde_json::to_vec(&value).unwrap(),
                            )
                        })
                    })
                }),
            ),
            owner: dioxus::core::current_scope_id(),
            run_observer: Default::default(),
        }
    });
    crate::features::authority_retirement::provide_test_root(app);
    rsx! { FileAgentsSection { app, active: active() } }
}
fn pump(dom: &mut VirtualDom) {
    for _ in 0..5 {
        dom.render_immediate_to_vec();
    }
}
fn reload(dom: &mut VirtualDom, control: &Rc<RefCell<Control>>) {
    let mut active = control.borrow().active.unwrap();
    active.set(false);
    pump(dom);
    active.set(true);
    pump(dom);
}
#[test]
fn failed_load_is_quiet_and_recovers_without_an_action() {
    let control = Rc::new(RefCell::new(Control::default()));
    control
        .borrow_mut()
        .replies
        .extend([Err(ClientError::Offline), Ok(serde_json::json!([]))]);
    let mut dom = VirtualDom::new_with_props(root, control.clone());
    dom.rebuild_in_place();
    assert!(!dioxus::ssr::render(&dom).contains("No agents found"));
    pump(&mut dom);
    let html = dioxus::ssr::render(&dom);
    assert!(!html.contains("role=\"alert\""));
    assert!(!html.contains("No agents found"));
    std::thread::sleep(std::time::Duration::from_millis(300));
    pump(&mut dom);
    let html = dioxus::ssr::render(&dom);
    assert!(!html.contains("No agents found in files."));
    assert!(!html.contains("Could not load"));
    assert_eq!(control.borrow().calls, 2);
}
#[test]
fn failed_refresh_keeps_previous_agents_but_project_switch_clears_them() {
    let agent = FileAgent {
        id: "reviewer".into(),
        name: "File reviewer".into(),
        description: "Review work".into(),
        tools: None,
        model: None,
        prompt: "Review".into(),
        path: "/project/.claude/agents/reviewer.md".into(),
        scope: SkillScope::Project,
    };
    let control = Rc::new(RefCell::new(Control::default()));
    control.borrow_mut().replies.extend([
        Ok(serde_json::to_value(vec![agent]).unwrap()),
        Err(ClientError::Offline),
        Err(ClientError::Offline),
    ]);
    let mut dom = VirtualDom::new_with_props(root, control.clone());
    dom.rebuild_in_place();
    pump(&mut dom);
    assert!(dioxus::ssr::render(&dom).contains("File reviewer"));
    reload(&mut dom, &control);
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("File reviewer"));
    assert!(!html.contains("role=\"alert\""));
    let mut app = control.borrow().app.unwrap();
    app.write().projects.selected_id = Some("another-project".into());
    pump(&mut dom);
    let html = dioxus::ssr::render(&dom);
    assert!(!html.contains("File reviewer"));
    assert!(!html.contains("role=\"alert\""));
    assert_eq!(control.borrow().calls, 3);
}
