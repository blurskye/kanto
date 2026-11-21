use super::*;

fn state() -> AppState {
    let mut state = AppState::default();
    state.auth.binding = Some(kanto_contracts::identity::SessionBinding {
        runtime_id: "runtime".into(),
        principal_id: "owner".into(),
        session_id: "session".into(),
    });
    state.projects.selected_id = Some("project".into());
    state.attachment_state.scope = scope(&state);
    state.attachment_state.library.push(Attachment {
        file: StoredAttachment {
            id: "one".into(),
            name: "one.png".into(),
            content_type: "image/png".into(),
            size: 3,
        },
        project_directory_id: "project".into(),
        chat_id: None,
        sha256: "hash".into(),
        retired: false,
    });
    state.attachment_state.cache.loaded = true;
    state
        .attachment_state
        .cache
        .insert("one".into(), selection::Image::data("image/png", b"png"));
    state
}

#[test]
fn saved_library_can_advance_past_four_pages_with_a_bounded_window() {
    let mut state = state();
    let template = state.attachment_state.library[0].clone();
    let data = &mut state.attachment_state;
    data.library.clear();
    for page in 0..5 {
        for index in 0..256 {
            let mut file = template.clone();
            file.file.id = format!("{}", page * 256 + index);
            file.file.content_type = if page == 4 { "audio/wav" } else { "text/plain" }.into();
            data.library.push(file);
        }
        bound_window(data);
        assert!(data.library.len() <= MAX_ROWS);
    }
    assert_eq!(data.library_start.as_deref(), Some("255"));
    assert_eq!(data.library.last().unwrap().file.id, "1279");
    assert!(data
        .library
        .iter()
        .any(|file| file.file.content_type == "audio/wav"));
    assert!(snapshot(&state)
        .library
        .iter()
        .any(|file| file.file.id == "1279"));
    state.auth.binding = None;
    state.auth.principal_id = None;
    assert!(snapshot(&state).library.is_empty());
}

#[test]
fn warm_reopen_keeps_cached_content_and_requests_background_refresh() {
    fn fixture() -> Element {
        let app = use_signal(state);
        use_hook(move || {
            load(app, false);
            assert!(app.peek().attachment_state.library_loading);
            assert_eq!(app.peek().attachment_state.library.len(), 1);
            let image = cached(&app.peek(), "one").unwrap();
            let scope = scope(&app.peek());
            for content_type in ["image/png", "video/mp4"] {
                let mut file = app.peek().attachment_state.library[0].file.clone();
                file.content_type = content_type.into();
                let mut future =
                    std::pin::pin!(thumbnail(app, run_view::capture(app), scope.clone(), file));
                let mut context = std::task::Context::from_waker(std::task::Waker::noop());
                let std::task::Poll::Ready(Some(hit)) =
                    std::future::Future::poll(future.as_mut(), &mut context)
                else {
                    panic!("cached thumbnail waited for I/O");
                };
                assert!(Rc::ptr_eq(&hit, &image));
            }
        });
        rsx! {}
    }
    VirtualDom::new(fixture).rebuild_in_place();
}

#[test]
fn saved_video_composer_uses_cached_frame_without_mounting_a_player() {
    fn fixture() -> Element {
        let app = use_signal(|| {
            let mut state = state();
            let mut file = state.attachment_state.library[0].file.clone();
            file.content_type = "video/mp4".into();
            state.chat.attachments.push(file);
            state
        });
        rsx! { super::super::previews::AttachmentStrip { app, attachments: app.read().chat.attachments.clone() } }
    }
    let mut dom = VirtualDom::new(fixture);
    dom.rebuild_in_place();
    let html = dioxus::ssr::render(&dom);
    assert!(html.contains("attachment-thumbnail"));
    assert!(html.contains("attachment-video-badge"));
    assert!(!html.contains("attachment-video-poster"));
    assert!(!html.contains("<video"));
}

#[test]
fn expired_metadata_stays_visible_while_refreshing() {
    fn fixture() -> Element {
        let mut app = use_signal(state);
        use_hook(move || {
            app.write().attachment_state.cache.loaded = false;
            load(app, false);
            assert!(app.peek().attachment_state.library_loading);
            assert_eq!(app.peek().attachment_state.library.len(), 1);
            assert!(cached(&app.peek(), "one").is_some());
        });
        rsx! {}
    }
    VirtualDom::new(fixture).rebuild_in_place();
}

#[test]
fn thumbnail_cache_is_bounded_and_bound_to_runtime_principal_session_project_not_chat() {
    let mut state = state();
    state.chat.selected_chat += 1;
    assert!(cached(&state, "one").is_some());
    for field in ["runtime", "principal", "session", "project"] {
        let mut other = state.clone();
        let binding = other.auth.binding.as_mut().unwrap();
        match field {
            "runtime" => binding.runtime_id.push('x'),
            "principal" => binding.principal_id.push('x'),
            "session" => binding.session_id.push('x'),
            _ => other.projects.selected_id = Some("other".into()),
        }
        assert!(cached(&other, "one").is_none(), "{field}");
    }
    for id in 0..100 {
        state
            .attachment_state
            .cache
            .insert(id.to_string(), selection::Image::data("image/png", b"png"));
    }
    assert_eq!(state.attachment_state.cache.thumbnails.len(), THUMBNAILS);
    assert!(cached(&state, "one").is_none());
    assert!(cached(&state, "99").is_some());
}

#[test]
fn native_root_without_http_binding_still_prefetches_and_isolates_its_cache() {
    fn fixture() -> Element {
        let mut initial = state();
        initial.auth.binding = None;
        initial.auth.principal_id = Some("native-owner".into());
        initial.attachment_state.scope = scope(&initial);
        let app = use_signal(move || initial);
        use_hook(move || {
            assert!(cached(&app.peek(), "one").is_some());
            load(app, false);
            assert!(app.peek().attachment_state.library_loading);
            let mut other = app.peek().clone();
            other.attachment_state.library_owner = Edit::default();
            assert!(cached(&other, "one").is_none());
            other = app.peek().clone();
            other.auth.principal_id = Some("another-owner".into());
            assert!(cached(&other, "one").is_none());
        });
        rsx! {}
    }
    VirtualDom::new(fixture).rebuild_in_place();
}

#[test]
fn authorization_failure_discards_cached_content_but_offline_preserves_it() {
    let mut offline = state();
    discard_denied(&mut offline.attachment_state, &ClientError::Offline);
    assert!(cached(&offline, "one").is_some());
    for error in [
        ClientError::Unauthorized,
        ClientError::Forbidden,
        ClientError::StaleContext,
    ] {
        let mut denied = state();
        discard_denied(&mut denied.attachment_state, &error);
        assert!(cached(&denied, "one").is_none());
        assert!(denied.attachment_state.library.is_empty());
    }
}

#[test]
fn upload_invalidates_inflight_refresh_and_publishes_without_waiting_for_next_list() {
    let mut state = state();
    state.attachment_state.library_loading = true;
    let old = state.attachment_state.operation.clone();
    let mut attachment = state.attachment_state.library[0].clone();
    attachment.file.id = "two".into();
    uploaded(&mut state, &attachment);
    assert!(state.attachment_state.operation != old);
    assert!(!state.attachment_state.library_loading);
    assert!(state.attachment_state.cache.loaded);
    assert_eq!(state.attachment_state.library[0].file.id, "two");
    assert!(cached(&state, "one").is_some());
}

#[test]
fn scratch_saved_uses_the_chat_binding_and_never_selects_a_hidden_project() {
    let mut state = state();
    state.projects.selected_id = None;
    state.chat.selected_chat = 7;
    state.attachment_state.workspace = Some(workspace::Binding {
        target: Target::capture(&state),
        view: kanto_contracts::projects::ChatWorkspace {
            chat_id: 7,
            directory_id: "scratch".into(),
            path: "/owned/chat-files".into(),
        },
    });
    state.attachment_state.library[0].project_directory_id = "scratch".into();
    state.attachment_state.scope = scope(&state);
    assert_eq!(scope(&state).unwrap().project, "scratch");
    assert!(cached(&state, "one").is_some());
    let original = state.attachment_state.library[0].clone();
    uploaded(&mut state, &original);
    assert_eq!(state.attachment_state.library[0], original);
    assert_eq!(state.projects.selected_id, None);
    state.chat.selected_chat = 9;
    state.chat.attachment_epoch += 1;
    assert!(scope(&state).is_none());
    assert!(cached(&state, "one").is_none());
    assert_eq!(
        state.attachment_state.library[0].project_directory_id,
        "scratch"
    );
}
