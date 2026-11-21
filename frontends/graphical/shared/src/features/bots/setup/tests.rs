use super::*;
use crate::features::provider_catalog::state::ProviderAccount;
use kanto_contracts::{
    configuration::{Configuration, StoredAgent},
    providers::catalog::{
        AccountCatalog, CapabilityStatus, CatalogModelView, ModelLifecycleStatus, ModelProtocol,
    },
};

fn state() -> AppState {
    let mut state = AppState::default();
    let profile = |id: &str| StoredAgent {
        tools: None,
        id: id.into(),
        name: id.into(),
        is_main_agent: true,
        is_subagent: false,
        description: "Specialist".into(),
        icon: "agent".into(),
        provider: "other".into(),
        model: "agent-default".into(),
        default_thinking_variant: "Low".into(),
        prompt: "Agent instructions".into(),
        tail: None,
        model_selection: None,
    };
    let configuration = Configuration {
        revision: 1,
        agents: vec![profile("first"), profile("second")],
        ..Default::default()
    };
    state.agents.items = configuration
        .agents
        .iter()
        .cloned()
        .map(crate::features::agents::state::agent_from_store)
        .collect();
    state.configuration = Some(configuration);
    state.auth.accounts = vec![ProviderAccount {
        id: "account".into(),
        provider_id: "provider".into(),
        label: "Account".into(),
        credential_present: true,
        status: ProviderAccountStatus::Ready,
        detail: None,
        method: String::new(),
        region: String::new(),
    }];
    state.auth.active_account_id = None;
    state.account_catalogs.clear();
    state.account_catalogs.insert(
        ("provider".into(), "account".into()),
        AccountCatalog {
            provider_id: "provider".into(),
            account_id: "account".into(),
            revision: 1,
            usage: None,
            models: vec![CatalogModelView {
                id: "model".into(),
                label: "Fixture model".into(),
                protocol: ModelProtocol::OpenAiResponses,
                speed_variants: vec![],
                supports_forced_tool_choice: false,
                operations: vec![
                    kanto_contracts::providers::operations::ProviderOperation::Conversation,
                ],
                capabilities: kanto_contracts::providers::catalog::ModelCapabilities {
                    reasoning: CapabilityStatus::available(kanto_contracts::providers::catalog::ReasoningCapabilities {
                        supported: true, variants: vec![ThinkingVariant::High],
                        wire_format: CapabilityStatus::available(kanto_contracts::providers::catalog::ReasoningWireFormat::OpenAiResponsesEffort),
                    }),
                    ..Default::default()
                },
                selection_notice: None,
                cached_at: 1,
            }],
        },
    );
    state.bots.draft = BotDraft {
        name: "Teammate".into(),
        agent_id: "first".into(),
        provider: "provider".into(),
        model: "model".into(),
        thinking_variant: "High".into(),
        ..Default::default()
    };
    state
}

#[test]
fn model_status_distinguishes_configuration_from_verified_live_access() {
    let original = state();
    assert_eq!(
        model_status(&original, &original.bots.draft),
        ModelStatus::Configured
    );
    assert!(ModelStatus::Configured.detail().is_empty());
    let cases: Vec<(ModelStatus, Box<dyn Fn(&mut AppState)>)> = vec![
        (
            ModelStatus::MissingAgent,
            Box::new(|s| s.configuration.as_mut().unwrap().agents[0].is_main_agent = false),
        ),
        (
            ModelStatus::MissingAgent,
            Box::new(|s| s.configuration = None),
        ),
        (
            ModelStatus::MissingModel,
            Box::new(|s| s.bots.draft.model.clear()),
        ),
        (
            ModelStatus::MissingConnection,
            Box::new(|s| s.auth.accounts[0].credential_present = false),
        ),
        (
            ModelStatus::MissingConnection,
            Box::new(|s| s.auth.accounts[0].status = ProviderAccountStatus::Disabled),
        ),
        (
            ModelStatus::MissingConnection,
            Box::new(|s| s.auth.accounts[0].status = ProviderAccountStatus::ClaimRequired),
        ),
        (
            ModelStatus::UnavailableModel,
            Box::new(|s| s.account_catalogs.clear()),
        ),
        (
            ModelStatus::UnavailableModel,
            Box::new(|s| s.bots.draft.model = "missing-pin".into()),
        ),
        (
            ModelStatus::UnavailableReasoning,
            Box::new(|s| s.bots.draft.thinking_variant = "Max".into()),
        ),
        (
            ModelStatus::AmbiguousAccount,
            Box::new(|s| {
                let mut second = s.auth.accounts[0].clone();
                second.id = "another-account".into();
                s.auth.accounts.push(second);
            }),
        ),
    ];
    for (expected, change) in cases {
        let mut app = state();
        change(&mut app);
        let draft = app.bots.draft.clone();
        assert_eq!(model_status(&app, &draft), expected);
        assert!(
            app.bots.draft == draft,
            "status checks must not replace pins"
        );
    }
}

#[test]
fn retained_variants_do_not_override_unavailable_reasoning() {
    let mut app = state();
    for reasoning in [
        CapabilityStatus::Unavailable,
        CapabilityStatus::available(kanto_contracts::providers::catalog::ReasoningCapabilities {
            supported: false,
            variants: vec![ThinkingVariant::High],
            wire_format: CapabilityStatus::available(
                kanto_contracts::providers::catalog::ReasoningWireFormat::OpenAiResponsesEffort,
            ),
        }),
        CapabilityStatus::available(kanto_contracts::providers::catalog::ReasoningCapabilities {
            supported: true,
            variants: vec![ThinkingVariant::High],
            wire_format: CapabilityStatus::Unavailable,
        }),
    ] {
        app.account_catalogs.values_mut().next().unwrap().models[0]
            .capabilities
            .reasoning = reasoning;
        assert_eq!(
            model_status(&app, &app.bots.draft),
            ModelStatus::UnavailableReasoning
        );
        assert!(thinking_options_for_model(&app, "provider", "model").is_empty());
    }
}

#[test]
fn retired_catalog_entries_are_not_offered_as_ready_or_selected_implicitly() {
    let mut app = state();
    app.account_catalogs.values_mut().next().unwrap().models[0]
        .capabilities
        .lifecycle_status = CapabilityStatus::available(ModelLifecycleStatus::Retired);
    assert_eq!(
        model_status(&app, &app.bots.draft),
        ModelStatus::UnavailableModel
    );
    app.bots.draft.model = "keep-unavailable".into();
    select_model(&mut app, "provider", "model");
    assert_eq!(app.bots.draft.model, "keep-unavailable");
}

#[test]
fn specialist_changes_preserve_explicit_model_and_reasoning_pins() {
    let mut app = state();
    let original = app.bots.draft.clone();
    select_agent(&mut app, "second");
    assert_eq!(app.bots.draft.agent_id, "second");
    assert_eq!(app.bots.draft.provider, original.provider);
    assert_eq!(app.bots.draft.model, original.model);
    assert_eq!(app.bots.draft.thinking_variant, original.thinking_variant);
    select_agent(&mut app, "unsaved-profile");
    assert_eq!(app.bots.draft.agent_id, "second");
    app.bots.saving = true;
    select_agent(&mut app, "first");
    assert_eq!(app.bots.draft.agent_id, "second");
}

#[test]
fn model_selection_keeps_unavailable_reasoning_until_user_changes_it() {
    let mut app = state();
    app.bots.draft.thinking_variant = "Max".into();
    app.bots.draft.model = "old-model".into();
    select_model(&mut app, "provider", "model");
    assert_eq!(app.bots.draft.model, "model");
    assert_eq!(app.bots.draft.thinking_variant, "Max");
    assert_eq!(
        model_status(&app, &app.bots.draft),
        ModelStatus::UnavailableReasoning
    );
    select_model(&mut app, "provider", "not-in-catalog");
    assert_eq!(app.bots.draft.model, "model");
    for default in ["", "Default"] {
        app.bots.draft.thinking_variant = default.into();
        assert_eq!(model_status(&app, &app.bots.draft), ModelStatus::Configured);
    }
}

#[test]
fn identity_can_be_saved_offline_but_new_bots_require_a_saved_main_agent() {
    let mut app = state();
    app.auth.accounts.clear();
    assert!(validation(&app).is_none());
    app.bots.draft.name = " ".into();
    assert_eq!(validation(&app), Some("Give this bot a name."));
    app.bots.draft.name = "界".repeat(64);
    assert!(validation(&app).is_none());
    app.bots.draft.name.push('界');
    assert!(validation(&app).unwrap().contains("64"));
    app.bots.draft.name = "Teammate".into();
    app.bots.draft.instructions = "界".repeat(6000);
    assert!(validation(&app).unwrap().contains("16 KiB"));
    app.bots.draft.instructions.clear();
    app.configuration.as_mut().unwrap().agents[0].is_main_agent = false;
    assert!(validation(&app).unwrap().contains("enabled main agent"));
    app.bots.editing = Some("existing-bot".into());
    assert!(
        validation(&app).is_none(),
        "editing identity must not replace an unavailable agent pin"
    );
}

/// The phone's own bot page.
fn scene() -> Element {
    let app = use_signal(state);
    rsx! { crate::components::shared::bots::BotPage { app, on_close: |_| {} } }
}

fn render(component: fn() -> Element) -> String {
    let mut dom = VirtualDom::new(component);
    dom.rebuild_in_place();
    dioxus::ssr::render(&dom)
}

/// The wide layout's bot page in Settings › Bots, holding the draft as
/// `bots::open_page` leaves it.
fn desktop(initial: AppState) -> Element {
    let app = use_signal(move || {
        let mut state = initial.clone();
        state.bots.page_open = true;
        state
    });
    let connections = crate::features::connectors::desktop::use_connections(app);
    rsx! { crate::features::settings::bots::BotDetail { app, connections, on_close: |_| {}, on_link: |_| {} } }
}

fn render_desktop(initial: AppState) -> String {
    let mut dom = VirtualDom::new_with_props(desktop, initial);
    dom.rebuild_in_place();
    dioxus::ssr::render(&dom)
}

#[test]
fn phone_bot_page_shows_command_choices_without_a_caption() {
    {
        let html = render(scene);
        for text in [
            "settings-modal-backdrop",
            "<h2>New bot</h2>",
            "avatar-camera",
            "image/*,.svg",
            "What this bot does and how it works.",
            "Bot model",
            "Bot reasoning",
            ">Cancel</button>",
            "Run commands",
        ] {
            assert!(html.contains(text), "Missing {text}: {html}");
        }
        assert!(!html.contains("role=\"status\""));
        assert!(!html.contains("<select"));
        assert!(!html.contains("Connect accounts in Settings"));
        assert!(!html.contains("Added to the agent"));
        assert!(!html.contains("Identity &#38; instructions"));
        assert!(!html.contains("Upload photo"));
        assert!(!html.contains("Use default avatar"));
        assert_eq!(html.matches("<h2>New bot</h2>").count(), 1);
        assert!(
            html.find("<h2>New bot</h2>").unwrap() < html.find("class=\"avatar-editor\"").unwrap()
        );
        assert!(html.contains("Allowed"));
        assert!(html.contains("Ask first"));
        assert!(!html.contains("Ask first uses read-only tools. Choose Auto to allow changes."));
        assert!(!html.contains("approval requests"));
        assert!(html.find("Bot reasoning").unwrap() < html.find("bot-instructions").unwrap());
    }
}

fn bot(app: &AppState) -> kanto_contracts::bots::Bot {
    let draft = app.bots.draft.request();
    kanto_contracts::bots::Bot {
        id: "saved-bot".into(),
        name: draft.name,
        icon: draft.icon,
        avatar_seed: draft.avatar_seed,
        instructions: draft.instructions,
        agent_id: draft.agent_id,
        provider: draft.provider,
        model: draft.model,
        model_selection: draft.model_selection,
        thinking_variant: draft.thinking_variant,
        engine: draft.engine,
        ask_first: draft.ask_first,
        secrets: Vec::new(),
        projects: draft.projects,
        revision: 1,
        created_at: 1,
    }
}

fn editing_state() -> AppState {
    let mut app = state();
    let opened = bot(&app);
    app.bots.draft = BotDraft::from_bot(&opened);
    app.bots.editing = Some(opened.id.clone());
    app.bots.items = vec![opened];
    app.bots.draft_epoch = 7;
    app.ui.active_modal = Some(crate::models::ModalView::CreateBot);
    app
}

#[test]
fn stale_bot_editor_keeps_original_revision_and_unsaved_fields_on_conflict() {
    let mut app = editing_state();
    app.bots.draft.instructions = "Unsaved local instructions".into();
    let submitted = app.bots.draft.clone();
    let mut newer = app.bots.items[0].clone();
    newer.revision = 2;
    newer.instructions = "Newer saved instructions".into();
    newer.ask_first = vec![];
    app.bots.items[0] = newer;
    // A roster refresh must not silently rebase an already-open editor.
    let request = app.bots.draft.update_request("saved-bot".into()).unwrap();
    assert_eq!(request.expected_revision, 1);
    assert_eq!(request.draft.instructions, "Unsaved local instructions");
    assert_eq!(
        request.draft.ask_first,
        vec![kanto_contracts::bots::BotScope::Commands]
    );
    app.bots.saving = true;
    super::super::publish_save_error(
        &mut app,
        kanto_client::connection::ClientError::Conflict,
        &Some("saved-bot".into()),
        7,
    );
    assert!(app.bots.draft == submitted);
    assert_eq!(app.bots.draft.revision, Some(1));
    assert!(app.bots.save_conflict);
    assert!(!app.bots.saving);
    assert!(app
        .bots
        .save_error
        .as_ref()
        .unwrap()
        .contains("Reload to see the latest version"));
    assert!(app.ui.active_modal == Some(crate::models::ModalView::CreateBot));
}

#[test]
fn explicit_bot_reload_replaces_conflicted_fields_and_revision() {
    let mut app = editing_state();
    app.bots.draft.instructions = "Unsaved local instructions".into();
    app.bots.save_conflict = true;
    app.bots.save_error = Some("Conflict".into());
    app.bots.reloading = true;
    let draft = app.bots.draft.clone();
    let mut newer = app.bots.items[0].clone();
    newer.revision = 2;
    newer.instructions = "Newer saved instructions".into();
    newer.ask_first = vec![];
    super::super::publish_reloaded(&mut app, Ok(vec![newer.clone()]), "saved-bot", 7, &draft);
    assert!(app.bots.draft == BotDraft::from_bot(&newer));
    assert_eq!(app.bots.draft_epoch, 8);
    assert_eq!(
        app.bots
            .draft
            .update_request("saved-bot".into())
            .unwrap()
            .expected_revision,
        2
    );
    assert!(!app.bots.save_conflict);
    assert!(!app.bots.reloading);
    assert!(app.bots.save_error.is_none());
    assert!(app.ui.active_modal == Some(crate::models::ModalView::CreateBot));
}

#[test]
fn failed_or_missing_bot_reload_preserves_unsaved_fields() {
    for result in [
        Err(kanto_client::connection::ClientError::Offline),
        Ok(vec![]),
    ] {
        let mut app = editing_state();
        app.bots.draft.instructions = "Keep my unsaved instructions".into();
        app.bots.save_conflict = true;
        app.bots.reloading = true;
        let draft = app.bots.draft.clone();
        super::super::publish_reloaded(&mut app, result, "saved-bot", 7, &draft);
        assert!(app.bots.draft == draft);
        assert_eq!(app.bots.draft.revision, Some(1));
        assert!(app.bots.save_conflict);
        assert!(!app.bots.reloading);
        assert_eq!(
            app.bots.save_error.as_deref(),
            Some("Couldn't reload the bot. Try again.")
        );
    }
}

fn refused() -> kanto_client::connection::ClientError {
    kanto_client::connection::ClientError::Refused {
        status: 503,
        message: "PRIVATE-SENTINEL".into(),
    }
}

#[test]
fn failed_bot_list_retains_the_roster_without_feedback() {
    let mut app = editing_state();
    app.bots.loading = true;
    super::super::publish_list(&mut app, Err(refused()));
    assert_eq!(app.bots.items[0].id, "saved-bot");
    assert!(!app.bots.loaded && !app.bots.loading && app.bots.read_failed);
    assert!(app.bots.save_error.is_none() && app.ui.shortcut_status.is_none());
}

#[test]
fn failed_bot_save_renders_only_the_safe_action_error() {
    let mut app = editing_state();
    let draft = app.bots.draft.clone();
    super::super::publish_save_error(&mut app, refused(), &Some("saved-bot".into()), 7);
    assert!(app.bots.draft == draft);
    let html = render_desktop(app);
    assert_eq!(
        html.matches("Couldn&#39;t save this bot.").count(),
        1,
        "{html}"
    );
    assert!(!html.contains("PRIVATE-SENTINEL"));
}

#[test]
fn failed_bot_delete_uses_the_toast_and_keeps_the_roster() {
    render(|| {
        let app = use_signal(editing_state);
        use_hook(move || {
            super::super::publish_removed(app, "saved-bot", Err(refused()));
            assert_eq!(app.peek().bots.items[0].id, "saved-bot");
            assert!(!app.peek().bots.read_failed && app.peek().bots.save_error.is_none());
            assert_eq!(
                app.peek().ui.shortcut_status.as_deref(),
                Some("Couldn't delete the bot. Try again.")
            );
        });
        rsx! { crate::routes::ShortcutStatus { app } }
    });
}

#[test]
fn bot_reload_does_not_replace_a_reopened_editor() {
    let mut app = editing_state();
    let old_draft = app.bots.draft.clone();
    let mut newer = app.bots.items[0].clone();
    newer.revision = 2;
    newer.instructions = "Server copy".into();
    app.bots.draft_epoch += 1;
    app.bots.draft.instructions = "Reopened editor's unsaved copy".into();
    let current = app.bots.draft.clone();
    super::super::publish_reloaded(&mut app, Ok(vec![newer]), "saved-bot", 7, &old_draft);
    assert!(app.bots.draft == current);
    super::super::publish_save_error(
        &mut app,
        kanto_client::connection::ClientError::Conflict,
        &Some("saved-bot".into()),
        7,
    );
    assert!(!app.bots.save_conflict);
    assert!(app.bots.save_error.is_none());
}

fn conflicted() -> AppState {
    let mut app = editing_state();
    app.bots.draft.instructions = "Unsaved instructions stay visible".into();
    super::super::publish_save_error(
        &mut app,
        kanto_client::connection::ClientError::Conflict,
        &Some("saved-bot".into()),
        7,
    );
    app
}

fn conflict_scene() -> Element {
    let app = use_signal(conflicted);
    rsx! { crate::components::shared::bots::BotPage { app, on_close: |_| {} } }
}

#[test]
fn conflicted_bot_layouts_offer_reload_and_show_unsaved_instructions() {
    let html = render(conflict_scene);
    assert!(html.contains("Unsaved instructions stay visible"));
    assert!(html.contains("Reload to see the latest version"));
    assert!(html.contains("Reload saved bot (discard these edits)"));
    assert!(html.contains(&format!("<h2>{}</h2>", conflicted().bots.items[0].name)));

    let mut app = conflicted();
    app.bots.page_open = true;
    let html = render_desktop(app);
    assert!(html.contains("Unsaved instructions stay visible"), "{html}");
    assert!(html.contains("Reload to see the latest version"));
    assert!(html.contains("Reload saved bot"));
    assert!(!html.contains("discard these edits"));
}

#[test]
fn opening_a_bot_applies_provider_model_and_explicit_reasoning_as_one_selection() {
    let mut app = state();
    let selected = bot(&app);
    app.runtime.provider = "previous-provider".into();
    app.runtime.model_override = Some("previous-model".into());
    super::super::select_runtime(&mut app, &selected);
    assert_eq!(app.effective_provider(), "provider");
    assert_eq!(app.effective_model(), "model");
    assert_eq!(app.effective_thinking(), ThinkingVariant::High);
    assert_eq!(app.auth.active_account_id.as_deref(), Some("account"));
    let mut default = selected;
    default.thinking_variant.clear();
    super::super::select_runtime(&mut app, &default);
    assert_eq!(app.effective_thinking(), ThinkingVariant::Default);
}

#[test]
fn opening_a_bot_keeps_an_explicit_account_when_its_provider_does_not_change() {
    let mut app = state();
    let selected = bot(&app);
    app.runtime.provider = "provider".into();
    let mut second = app.auth.accounts[0].clone();
    second.id = "explicit-account".into();
    app.auth.accounts.push(second);
    app.auth.active_account_id = Some("explicit-account".into());
    super::super::select_runtime(&mut app, &selected);
    assert_eq!(
        app.auth.active_account_id.as_deref(),
        Some("explicit-account")
    );
}

#[test]
fn opening_an_unavailable_bot_keeps_its_identity_instead_of_the_previous_agent() {
    let mut app = state();
    let mut selected = bot(&app);
    selected.agent_id = "removed-profile".into();
    selected.provider = "disconnected-provider".into();
    super::super::select_runtime(&mut app, &selected);
    assert_eq!(app.runtime.selected_agent_id, "removed-profile");
    assert_eq!(app.effective_provider(), "disconnected-provider");
    assert_eq!(app.effective_model(), "model");
    assert!(app.auth.active_account_id.is_none());
}

#[test]
fn acknowledged_edit_updates_one_roster_row_without_closing_another_surface() {
    let mut app = state();
    let mut saved = bot(&app);
    app.bots.items.push(saved.clone());
    saved.name = "Updated bot".into();
    app.bots.read_failed = true;
    app.bots.saving = true;
    // The user has closed the edit form and opened agent configuration.
    app.ui.active_modal = Some(crate::models::ModalView::Agents);
    app.bots.editing = None;
    let draft = app.bots.draft.clone();
    super::super::publish_saved(&mut app, saved, &Some("saved-bot".into()), &draft);
    assert_eq!(app.bots.items.len(), 1);
    assert_eq!(app.bots.items[0].name, "Updated bot");
    assert!(app.ui.active_modal == Some(crate::models::ModalView::Agents));
    assert!(app.bots.read_failed);
    assert!(!app.bots.saving);
}

#[test]
fn acknowledged_creation_does_not_consume_a_newer_draft() {
    let mut app = state();
    let saved = bot(&app);
    let submitted = app.bots.draft.clone();
    app.ui.active_modal = Some(crate::models::ModalView::CreateBot);
    app.bots.draft.instructions = "Newer instructions".into();
    super::super::publish_saved(&mut app, saved.clone(), &None, &submitted);
    assert!(app.ui.active_modal == Some(crate::models::ModalView::CreateBot));
    assert_eq!(app.bots.draft.instructions, "Newer instructions");
    let current = app.bots.draft.clone();
    super::super::publish_saved(&mut app, saved, &None, &current);
    assert!(app.ui.active_modal.is_none());
    assert_eq!(app.bots.items.len(), 1);
}

#[test]
fn opening_bot_setup_does_not_clear_a_failed_roster_fetch() {
    let mut dom = VirtualDom::new(|| {
        let app = use_signal(|| {
            let mut s = state();
            s.bots.read_failed = true;
            s
        });
        use_hook(move || {
            super::super::open_create(app, Some("first".into()));
            assert!(app.peek().bots.read_failed);
        });
        rsx! {}
    });
    dom.rebuild_in_place();
}

#[test]
fn bots_new_look_rolls_a_different_face_in_the_wide_editor_only() {
    use kanto_frontend_shared::presentation::bot_face::bot_face;
    let mut dom = VirtualDom::new(|| {
        let app = use_signal(state);
        use_hook(move || {
            super::super::open_create(app, Some("first".into()));
            let created = app.peek().bots.draft.avatar_seed.clone();
            assert_eq!(
                created.len(),
                8,
                "a new bot's face is chosen before it saves"
            );
            let mut app = app;
            app.write().bots.editing = Some("old-bot".into());
            app.write().bots.draft.avatar_seed.clear();
            assert_eq!(super::super::draft_look(&app.peek()), "old-bot");
            super::super::new_look(app);
            let rolled = app.peek().bots.draft.avatar_seed.clone();
            let (before, after) = (bot_face("old-bot"), bot_face(&rolled));
            assert_ne!(before.color, after.color);
            assert!(before.shape != after.shape || before.eyes != after.eyes);
            app.write().bots.saving = true;
            super::super::new_look(app);
            assert_eq!(
                app.peek().bots.draft.avatar_seed,
                rolled,
                "no New look while saving"
            );
        });
        rsx! {}
    });
    dom.rebuild_in_place();

    for (wide, html) in [(false, render(scene)), (true, render_desktop(state()))] {
        assert_eq!(html.contains("aria-label=\"New look\""), wide, "{html}");
        assert_eq!(html.contains("avatar-editor square"), wide);
        assert_eq!(html.contains("class=\"bot-avatar"), wide);
        assert!(html.contains("data-avatar-host=\"true\""));
    }
}

#[test]
fn wide_new_bot_page_shows_identity_model_engine_and_approvals() {
    let html = render_desktop(state());
    for text in [
        "aria-label=\"New bot\"",
        "Identity",
        "Instructions",
        "What this bot does and how it works.",
        "aria-label=\"Bot agent\"",
        "aria-label=\"Bot model\"",
        "aria-label=\"Bot thinking\"",
        "Runs on",
        "This computer",
        "Your commands run on this computer.",
        "Projects",
        "Chosen projects",
        "Secrets",
        "Ask first",
        "Run commands",
        "Allowed",
        ">Add<",
        ">Cancel<",
    ] {
        assert!(html.contains(text), "Missing {text}: {html}");
    }
    for text in [
        "<select",
        "Remove bot",
        "Also for this bot",
        ">Connections<",
        "bot-problem",
    ] {
        assert!(!html.contains(text), "Unexpected {text}: {html}");
    }
}

#[test]
fn wide_saved_bot_page_adds_connections_links_and_remove() {
    let html = render_desktop(editing_state());
    for text in [
        "aria-label=\"Teammate\"",
        "Connections",
        "Add connection",
        "Also for this bot",
        "Hooks",
        "Schedules",
        "Memory",
        "Browser profile",
        "Export transcripts",
        "Remove bot",
        ">Save<",
    ] {
        assert!(html.contains(text), "Missing {text}: {html}");
    }
    assert!(!html.contains("<select"));
}

#[test]
fn wide_bot_page_shows_only_the_chosen_engines_fields() {
    let with = |kind: &str| {
        let mut app = state();
        app.bots.draft.engine = new_engine(kind);
        render_desktop(app)
    };
    let html = with("sandbox");
    assert!(html.contains("Sandbox (bwrap)") && html.contains("aria-label=\"Network\""));
    assert!(!html.contains("bot-line"));
    assert!(!html.contains("Container image"));

    let html = with("container");
    assert!(html.contains("aria-label=\"Container image\"") && html.contains("debian:stable"));
    assert!(html.contains("Your commands run in a container on this computer."));
    assert!(!html.contains("Disk image"));

    let html = with("virtual_machine");
    for text in [
        "Download Debian",
        "Download Arch",
        "Your own",
        "aria-label=\"CPUs\"",
        "In MB",
        "Your commands run in a virtual machine.",
    ] {
        assert!(html.contains(text), "Missing {text}: {html}");
    }
    assert!(
        !html.contains("Disk image path"),
        "the path shows only for your own image"
    );
    let mut app = state();
    app.bots.draft.engine = EngineConfig::VirtualMachine {
        image: VmImage::Path(String::new()),
        cpus: 2,
        memory_mb: 4096,
    };
    assert!(render_desktop(app).contains("~/vms/dev.qcow2"));

    let html = with("remote");
    for text in [
        "build.example.com",
        "aria-label=\"Remote port\"",
        "Add the key under Secrets first",
        "Your commands run on another computer.",
    ] {
        assert!(html.contains(text), "Missing {text}: {html}");
    }
    assert!(
        !html.contains("SSH key secret"),
        "no picker without saved keys"
    );
    assert!(!html.contains("aria-label=\"Network\""));
}

#[test]
fn wide_bot_page_names_what_stops_the_bot_from_running() {
    let mut app = state();
    app.bots.draft.model.clear();
    assert!(render_desktop(app).contains("Choose a model."));
    let mut app = state();
    for agent in &mut app.configuration.as_mut().unwrap().agents {
        agent.is_main_agent = false;
    }
    assert!(render_desktop(app).contains("Turn on a main agent under Agents first."));
}

#[test]
fn engines_start_with_their_own_fields_and_reject_unusable_ones() {
    for kind in ENGINE_KINDS {
        assert_eq!(new_engine(kind).kind(), kind);
    }
    for kind in ["host", "sandbox", "container", "virtual_machine"] {
        assert!(
            engine_problem(&new_engine(kind)).is_none(),
            "{kind} starts usable"
        );
    }
    // A remote computer has no sensible default host or user.
    assert_eq!(
        engine_problem(&new_engine("remote")),
        Some("Add the host and user.")
    );
    let remote = EngineConfig::Remote {
        host: "build".into(),
        port: 0,
        user: "kanto".into(),
        key_secret: String::new(),
    };
    assert!(engine_problem(&remote).unwrap().contains("65535"));
    let container = EngineConfig::Container {
        image: " ".into(),
        network: false,
    };
    assert_eq!(
        engine_problem(&container),
        Some("Choose a container image.")
    );
    let vm = |image, cpus, memory_mb| EngineConfig::VirtualMachine {
        image,
        cpus,
        memory_mb,
    };
    assert_eq!(
        engine_problem(&vm(VmImage::Path(String::new()), 2, 4096)),
        Some("Choose a disk image.")
    );
    assert_eq!(
        engine_problem(&vm(VmImage::Debian, 0, 4096)),
        Some("Use 1 to 64 CPUs.")
    );
    assert!(engine_problem(&vm(VmImage::Arch, 2, 256))
        .unwrap()
        .contains("512"));
}

#[test]
fn the_wide_page_owns_the_draft_until_saved_or_closed() {
    let mut dom = VirtualDom::new(|| {
        let app = use_signal(|| {
            let mut app = editing_state();
            app.ui.active_modal = None;
            app.bots.editing = None;
            app
        });
        use_hook(move || {
            let mut app = app;
            assert!(!super::super::open_page(app, Some("missing-bot")));
            assert!(super::super::open_page(app, Some("saved-bot")));
            assert!(app.peek().bots.page_open);
            assert_eq!(app.peek().bots.editing.as_deref(), Some("saved-bot"));
            assert!(
                app.peek().ui.active_modal.is_none(),
                "the wide page is not a modal"
            );
            super::super::close_page(app);
            assert!(!app.peek().bots.page_open);
            assert!(app.peek().bots.editing.is_none());

            assert!(super::super::open_page(app, None));
            let draft = app.peek().bots.draft.clone();
            let saved = bot(&app.peek());
            app.with_mut(|state| super::super::publish_saved(state, saved, &None, &draft));
            assert!(!app.peek().bots.page_open, "a save goes back to the list");

            app.write().bots.saving = true;
            assert!(
                !super::super::open_page(app, Some("saved-bot")),
                "not while saving"
            );
        });
        rsx! {}
    });
    dom.rebuild_in_place();
}
