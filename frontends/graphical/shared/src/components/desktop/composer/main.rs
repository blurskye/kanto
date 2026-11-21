//! Desktop chrome and the retained composer shared by wide/phone presentation.
//! Feature owners keep input, native Undo/IME, selectors and submission custody.
use crate::components::shared::icons::IconSend;
use crate::features::chat_sessions::MessageEditors;
use crate::features::conversations::composer::{
    context::AccessStatus,
    layout::{self, Slot},
    model_picker_value, parse_model_picker_value, restore_mounted_focus, slash, RuntimePicker,
    RuntimePickerOption,
};
use crate::features::formatting::{format_cost, format_tokens};
use crate::features::provider_catalog::state::RuntimePickerView as RuntimePickerKind;
use crate::models::AppState;
use crate::primitives::controls::{Button, Div, Section};
use dioxus::prelude::*;

pub(super) mod compact;
mod files;
mod request_bar;
mod runtime_control;
use files::UploadMenu;
use runtime_control::RuntimeControl;

const AGENT_DEFAULT_VARIANT: &str = "__agent_default_variant__";

#[component]
pub(crate) fn LandingView(
    has_messages: bool,
    app: Signal<AppState>,
    on_send: EventHandler<()>,
) -> Element {
    rsx! { RetainedComposer { has_messages, app, on_send } }
}

#[component]
pub(crate) fn RetainedComposer(
    has_messages: bool,
    mut app: Signal<AppState>,
    on_send: EventHandler<()>,
    #[props(default)] phone: Option<crate::components::responsive::PhoneComposer>,
    #[props(default)] shell_sheet: bool,
    #[props(default)] on_editor_pointer: EventHandler<PointerEvent>,
    #[props(default)] on_editor_focus: EventHandler<FocusEvent>,
    #[props(default)] on_editor_blur: EventHandler<FocusEvent>,
) -> Element {
    // This component and the editor slot below are never keyed by presentation.
    // Phone/wide chrome changes attributes or siblings, not the native receiver.
    let phone_layout = phone.is_some();
    let web_queue = try_consume_context::<crate::models::AppPlatform>()
        == Some(crate::models::AppPlatform::Web);
    let media = try_consume_context::<crate::features::media_interaction::ForegroundMedia>();
    let mut geometry = layout::provide();
    let adaptive = crate::routes::use_adaptive_layout();
    let compact = !phone_layout && adaptive() == crate::routes::AdaptiveLayout::Mobile;
    let wide = !phone_layout && !compact;
    // Production shell hosts the sheet outside the contained workspace. Keep
    // the standalone composer fixtures usable without inventing another root.
    let shell_controls = try_use_context::<compact::Compact>();
    let local_controls = compact::provide();
    let compact_controls = shell_controls.unwrap_or(local_controls);
    let mut runtime_open = use_signal(|| false);
    let mut open_picker = use_signal(|| None::<RuntimePickerKind>);
    let model_picker_open = use_memo(move || open_picker() == Some(RuntimePickerKind::Model));
    crate::features::provider_catalog::use_picker_refresh(model_picker_open, app);
    let source = crate::features::run_view::capture(app);
    let question_source = source.clone();
    let queue_source = source.clone();
    let focus = use_hook(crate::primitives::focus::current);
    let branch =
        use_hook(|| try_consume_context::<crate::primitives::focus::Branch>().unwrap_or_default());
    let send_focus = focus.clone();
    let send_branch = branch.clone();
    let guarded_send = use_callback(move |()| {
        if source.current()
            && phone.is_none_or(|controls| !(controls.open)())
            && send_focus.branch_active(&send_branch)
            && !crate::primitives::focus::modal_open()
            && crate::features::chat_sessions::active_owner(&app.peek()).is_some()
        {
            on_send.call(());
        }
    });
    let guarded_queue = use_callback(move |()| {
        if web_queue
            && queue_source.current()
            && phone.is_none_or(|controls| !(controls.open)())
            && focus.branch_active(&branch)
            && !crate::primitives::focus::modal_open()
        {
            crate::features::conversations::queue::enqueue(app);
        }
    });
    let snapshot = app.read();
    let can_queue = web_queue && crate::features::conversations::queue::can_enqueue(&snapshot);
    use_effect(use_reactive!(|phone| {
        if let Some(mut controls) = phone {
            let picker = app.read().runtime.picker;
            if let Some(picker) = picker {
                use crate::components::mobile::DrawerPage;
                let page = match picker {
                    RuntimePickerKind::Project | RuntimePickerKind::Worktree => DrawerPage::Project,
                    RuntimePickerKind::Agent => DrawerPage::Agent,
                    RuntimePickerKind::Model => DrawerPage::Model,
                    RuntimePickerKind::Variant => DrawerPage::Effort,
                    RuntimePickerKind::Speed => DrawerPage::Speed,
                };
                app.write().runtime.picker = None;
                controls.page.set(page);
                controls.open.set(true);
                crate::primitives::focus::request("mobile-composer-drawer");
            }
            runtime_open.set(false);
            open_picker.set(None);
            return;
        }
        if app.read().chat.loading_chat {
            if *runtime_open.peek() {
                runtime_open.set(false);
            }
            if open_picker.peek().is_some() {
                open_picker.set(None);
            }
            return;
        }
        let picker = app.read().runtime.picker;
        if adaptive() == crate::routes::AdaptiveLayout::Mobile {
            if let Some(picker) = picker {
                use crate::components::mobile::DrawerPage;
                compact_controls.show(
                    app,
                    match picker {
                        RuntimePickerKind::Project | RuntimePickerKind::Worktree => {
                            DrawerPage::Project
                        }
                        RuntimePickerKind::Agent => DrawerPage::Agent,
                        RuntimePickerKind::Model => DrawerPage::Model,
                        RuntimePickerKind::Variant => DrawerPage::Effort,
                        RuntimePickerKind::Speed => DrawerPage::Speed,
                    },
                );
                app.write().runtime.picker = None;
            }
            runtime_open.set(false);
            open_picker.set(None);
            return;
        }
        if let Some(picker) = picker.filter(|p| *p != RuntimePickerKind::Project) {
            runtime_open.set(true);
            open_picker.set(Some(picker));
            app.write().runtime.picker = None;
        }
    }));
    let model_error = snapshot
        .settings
        .runtime_error
        .clone()
        .filter(|message| message != "Couldn't open settings. Try again.");
    use_effect(use_reactive!(|model_error| {
        if model_error.is_some() {
            app.write().runtime.picker = Some(RuntimePickerKind::Model);
        }
    }));
    let appearance = try_consume_context::<crate::features::appearance::Appearance>();
    let device = appearance.map(|a| a.value());
    let composer_at_bottom = phone_layout
        || has_messages
        || device
            .and_then(|d| d.composer_bottom)
            .unwrap_or(snapshot.chat.composer_stick_to_bottom);
    let motion = device
        .and_then(|d| d.composer_motion)
        .unwrap_or(snapshot.chat.composer_motion);
    let stage_modifiers = composer_stage_modifiers(composer_at_bottom, motion);
    let input_value = snapshot.chat.input.clone();
    let slash_menu = slash::use_slash_menu(&input_value);
    let slash_open = slash_menu.open();
    let slash_commands = slash_menu.rows();
    let slash_selected = slash_menu.selected();
    let mut slash_keys = slash_menu.clone();
    let mut slash_input = slash_menu.clone();
    let mut slash_hover = slash_menu.clone();
    let mut slash_pick = slash_menu.clone();
    let slash_input_value = input_value.clone();
    let attachments = snapshot.chat.attachments.clone();
    let attachment_uploads = snapshot.chat.attachment_uploads;
    let attachment_error = snapshot.chat.attachment_error.clone();
    let input_has_text = !input_value.trim().is_empty() || !attachments.is_empty();
    let run_active = snapshot.chat.pending_run_chat_id == Some(snapshot.chat.selected_chat as i64);
    let mut held_question = use_signal(|| {
        None::<(
            kanto_contracts::runs::questions::PendingQuestion,
            crate::features::run_view::Source,
        )>
    });
    let question = held_question
        .read()
        .as_ref()
        .filter(|(_, source)| source.current())
        .map(|(question, _)| question.clone())
        .or_else(|| {
            run_active
                .then(|| request_bar::pending(&snapshot))
                .flatten()
        });
    let asking = question.is_some();
    let effective_provider = snapshot.effective_provider();
    let effective_model = snapshot.effective_model();
    let connected_providers = snapshot
        .auth
        .accounts
        .iter()
        .filter(|account| {
            account.status == crate::features::provider_catalog::state::ProviderAccountStatus::Ready
                && (!wide || account.credential_present)
        })
        .map(|account| account.provider_id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let available_models = use_memo(use_reactive!(|phone_layout, wide| {
        let state = app.read();
        let connected = state
            .auth
            .accounts
            .iter()
            .filter(|account| {
                account.status
                    == crate::features::provider_catalog::state::ProviderAccountStatus::Ready
                    && (!(phone_layout || wide) || account.credential_present)
            })
            .map(|account| account.provider_id.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        // Phone runtime lists belong to its drawer and are loaded only there.
        // The retained input needs just its exact selected model projection.
        if phone_layout {
            let provider = state.effective_provider();
            let selected = state.effective_model();
            return if connected.contains(provider.as_str()) {
                state
                    .catalog_for(&provider)
                    .and_then(|models| models.iter().find(|m| m.id == selected))
                    .cloned()
                    .map(|model| vec![(provider, model)])
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
        }
        state
            .model_catalogs()
            .into_iter()
            .filter(|(provider_id, _)| connected.contains(provider_id.as_str()))
            .flat_map(|(provider_id, models)| {
                models
                    .into_iter()
                    .map(move |model| (provider_id.clone(), model))
            })
            .collect::<Vec<_>>()
    }));
    let available_models = available_models.read();
    let has_runtime_catalog = !available_models.is_empty();
    let active_agent_name = snapshot
        .active_agent()
        .map(|agent| agent.name.clone())
        .unwrap_or_else(|| "Agent".to_owned());
    let agent_default_thinking = snapshot
        .active_agent()
        .map(|agent| agent.default_thinking_variant)
        .unwrap_or(kanto_contracts::providers::ThinkingVariant::Default);
    let effective_thinking = snapshot.effective_thinking();
    let active_model = available_models
        .iter()
        .find(|(provider_id, model)| {
            provider_id == &effective_provider && model.id == effective_model
        })
        .map(|(_, model)| model);
    let mut last_model_label = use_signal(|| None);
    let model_identity = (
        snapshot.auth.owner_identity(),
        snapshot.machine_name.clone(),
        effective_provider.clone(),
        effective_model.clone(),
    );
    let reported_label = active_model.map(|model| model.label.clone());
    let retained_identity = model_identity.clone();
    use_effect(use_reactive!(|(retained_identity, reported_label)| {
        if let Some(label) = reported_label {
            last_model_label.set(Some((retained_identity, label)));
        }
    }));
    // A saved pool alias is the real intent; the direct pin behind it is obsolete.
    let pool_alias = match &snapshot.runtime.model_selection {
        Some(kanto_contracts::providers::pools::ModelSelection::PoolAlias { alias_id, .. }) => {
            Some(alias_id.clone())
        }
        _ => None,
    };
    let model_label = if pool_alias.is_some() {
        snapshot
            .runtime
            .pool_label
            .clone()
            .unwrap_or_else(|| "Saved pool alias".into())
    } else {
        active_model
            .map(|model| model.label.clone())
            .or_else(|| {
                last_model_label
                    .read()
                    .as_ref()
                    .filter(|(identity, _)| identity == &model_identity)
                    .map(|(_, label)| label.clone())
            })
            .unwrap_or_else(|| {
                if wide && effective_model.is_empty() {
                    "Choose model".into()
                } else {
                    effective_model.clone()
                }
            })
    };
    let provider_label = kanto_contracts::providers::inventory::find_provider(&effective_provider)
        .map_or_else(
            || effective_provider.clone(),
            |provider| provider.label.to_owned(),
        );
    let goal_command = kanto_frontend_shared::commands::goal::parse(&input_value).is_some();
    let goal_pending = crate::features::goal::pending(&snapshot);
    let runtime_ready = snapshot.auth.accounts.iter().any(|account| {
        account.provider_id == effective_provider
            && account.status
                == crate::features::provider_catalog::state::ProviderAccountStatus::Ready
            && account.credential_present
    });
    let attachments_block_send = crate::features::attachments::blocks_send(&snapshot);
    let can_send = input_has_text
        && !snapshot.chat.draft_activity.composing
        && !snapshot.chat.loading_chat
        && !snapshot.chat.conversation_pending
        && snapshot.projects.pending.is_none()
        && (goal_command || crate::features::projects::selection_ready(&snapshot))
        && (goal_command
            || pool_alias.is_some()
            || (active_model.is_some() && (!phone_layout || runtime_ready)))
        && attachment_uploads == 0
        && !crate::features::attachments::blocks_send(&snapshot)
        && !goal_pending
        && !crate::features::conversations::composer::access::blocked(app);
    let agent_options = snapshot
        .agents
        .items
        .iter()
        .filter(|agent| !phone_layout && agent.is_main_agent)
        .map(|agent| RuntimePickerOption {
            value: agent.id.clone(),
            label: agent.name.clone(),
            detail: "Main agent".to_owned(),
            notice: None,
        })
        .collect::<Vec<_>>();
    let model_options = available_models
        .iter()
        .map(|(provider_id, model)| {
            let provider_label = kanto_contracts::providers::inventory::find_provider(provider_id)
                .map(|provider| provider.label)
                .unwrap_or(provider_id);
            RuntimePickerOption {
                value: model_picker_value(provider_id, &model.id),
                label: model.label.clone(),
                detail: format!("{} · {}", provider_label, model_capability_summary(model)),
                notice: model.selection_notice.clone(),
            }
        })
        .collect::<Vec<_>>();
    let active_reasoning = active_model
        .and_then(|model| model.capabilities.reasoning.value())
        .filter(|reasoning| reasoning.supported);
    let discovered_variants = active_reasoning
        .filter(|reasoning| reasoning.wire_format.value().is_some())
        .map(|reasoning| reasoning.variants.clone())
        .unwrap_or_default();
    let valid_agent_default = if agent_default_thinking
        == kanto_contracts::providers::ThinkingVariant::Default
        || discovered_variants.contains(&agent_default_thinking)
    {
        agent_default_thinking
    } else {
        kanto_contracts::providers::ThinkingVariant::Default
    };
    let mut variant_options = Vec::new();
    if !discovered_variants.is_empty() {
        variant_options.push(RuntimePickerOption {
            value: AGENT_DEFAULT_VARIANT.to_owned(),
            label: "Use agent default".to_owned(),
            detail: valid_agent_default.label().to_owned(),
            notice: None,
        });
        variant_options.extend(discovered_variants.into_iter().map(|variant| {
            RuntimePickerOption {
                value: variant.label().to_owned(),
                label: variant.label().to_owned(),
                notice: None,
                detail: if variant == valid_agent_default {
                    "Agent default".to_owned()
                } else {
                    String::new()
                },
            }
        }));
    }
    let variants_available = !variant_options.is_empty();
    let variant_label = if variants_available {
        effective_thinking.label()
    } else if active_reasoning.is_some() {
        "Default"
    } else {
        ""
    };
    // The wide pill names a real level only; with the provider's own default
    // (or no reasoning at all) the effort part is left out.
    let variant_label = if wide && variant_label == "Default" {
        ""
    } else {
        variant_label
    };
    let selected_variant = if snapshot.runtime.thinking_override.is_some() {
        effective_thinking.label().to_owned()
    } else {
        AGENT_DEFAULT_VARIANT.to_owned()
    };
    // Speed is advertised per model by its adapter; only then does the picker exist.
    let speed_variants = active_model
        .as_ref()
        .map(|model| model.speed_variants.clone())
        .unwrap_or_default();
    let speed_notice = active_model
        .as_ref()
        .and_then(|model| model.capabilities.speed.value())
        .and_then(|speed| speed.notice.clone());
    let mut speed_options = Vec::new();
    if speed_variants.len() > 1 {
        speed_options.push(RuntimePickerOption {
            value: AGENT_DEFAULT_VARIANT.to_owned(),
            label: "Use model default".to_owned(),
            detail: "Normal".to_owned(),
            notice: None,
        });
        for variant in speed_variants {
            if variant == kanto_contracts::providers::SpeedVariant::Default {
                continue;
            }
            speed_options.push(RuntimePickerOption {
                value: variant.label().to_owned(),
                label: variant.label().to_owned(),
                detail: "Per-model speed tier".to_owned(),
                notice: (variant == kanto_contracts::providers::SpeedVariant::Fast)
                    .then(|| speed_notice.clone())
                    .flatten(),
            });
        }
    }
    let speed_available = !speed_options.is_empty();
    let speed_label = snapshot
        .runtime
        .speed_override
        .map(|variant| variant.label())
        .unwrap_or("Default");
    let selected_speed = if snapshot.runtime.speed_override.is_some() {
        speed_label.to_owned()
    } else {
        AGENT_DEFAULT_VARIANT.to_owned()
    };
    let send_runtime_ready = if phone_layout {
        runtime_ready
    } else {
        has_runtime_catalog
    };
    let completion = rsx! {
        if slash_open {
            slash::SlashMenuList {
                commands: slash_commands, selected: slash_selected,
                on_highlight: move |index| slash_hover.select(index),
                on_pick: move |command| slash_pick.accept(app, command),
            }
        }
    };
    use_effect(move || {
        if app.read().chat.model_unavailable.is_some() {
            app.with_mut(|state| {
                state.chat.model_unavailable = None;
                state.settings.runtime_error = Some("Choose another model.".into());
                state.runtime.picker = Some(RuntimePickerKind::Model);
            });
        }
    });
    let mut agent_pick = use_signal(|| false);
    rsx! {
        crate::features::conversations::composer::ComposerStyles {}
        if wide { style { dangerous_inner_html: include_str!("composer.css") } }
        if shell_controls.is_none() && !shell_sheet && !phone_layout { compact::Sheet { app, controls: compact_controls, compact } }
        // The wide empty state is the composer alone on the backdrop.
        if !phone_layout && !wide && !has_messages && composer_at_bottom {
            Section { class: "pointer-events-none absolute inset-x-5 top-[42%] -translate-y-1/2 text-center",
                if !wide { h1 { class: "m-0 text-[27px] font-medium tracking-[-0.025em] text-kanto-primary", "How can I help with this repo?" } }
            }
        }
        Div { class: if phone_layout {
                "mobile-composer-wrap relative shrink-0 z-[60] bg-kanto-canvas px-3.5 pb-[calc(8px+env(safe-area-inset-bottom,0px))] pt-2".to_owned()
            } else { format!("composer-stage {stage_modifiers} flex flex-col items-center") },
            aria_busy: snapshot.chat.loading_chat,
            onpointerdown: move |event: PointerEvent| if phone_layout { event.stop_propagation(); },
            onwheel: move |event: WheelEvent| if phone_layout { event.stop_propagation(); },
            onresize: move |event: ResizeEvent| {
                if let (Some(mut controls), Ok(size)) = (phone, event.data().get_border_box_size()) {
                    let next = size.height.round();
                    if next.is_finite() && (next - *controls.height.peek()).abs() > 0.5 { controls.height.set(next); }
                }
            },
            if phone_layout {
                crate::features::run_view::SubmissionNotice { app }
                if !asking { {completion.clone()} }
            }
            if !composer_at_bottom && !wide {
                Div { class: "composer-intro w-full text-center",
                    if !wide { h1 { class: "mb-0 text-[27px] font-medium tracking-[-0.025em] text-kanto-primary", "How can I help with this repo?" } }
                }
            }

            if phone_layout {
                crate::components::mobile::composer::subagent_bar::PhoneSubagentBar { app }
            } else {
                crate::features::conversations::subagent_bar::SubagentBar { app, armed: agent_pick }
            }
            crate::features::conversations::todo_list::TodoList { app }
            if web_queue { crate::features::conversations::queue::Tray { app } }
            Div { class: if phone_layout { "mobile-input-row w-full" } else { "w-full" },
                Div { class: if phone_layout {
                        "mobile-input-pill flex w-full min-w-0 min-h-[104px] flex-col overflow-hidden rounded-[26px] border border-kanto-border bg-kanto-content [padding:14px_10px_8px_18px] shadow-none"
                    } else { "composer-surface composer-parity relative min-h-[92px] rounded-[26px] border border-kanto-border bg-kanto-content px-3.5 pb-[9px] pt-3 shadow-none" },
                    style: "--composer-width:{geometry.width()}px",
                    onmounted: move |node| geometry.surface.set(Some(node)),
                    onresize: move |_| geometry.revision += 1,
                    crate::features::goal::GoalContext { app, class: if phone_layout { "-mt-[14px] -mr-[10px] -ml-[18px] mb-3 pl-[18px] pr-[10px]".to_owned() } else { "-mx-3.5 -mt-3 mb-3 px-3.5".to_owned() } }
                    if !asking && !phone_layout { {completion} }
                    crate::features::attachments::AttachmentStrip { app, attachments }
                    if let Some(error) = attachment_error.as_deref() {
                        Div { class: if phone_layout { "mobile-composer-status flex min-h-9 items-center gap-2 rounded-lg bg-kanto-raised py-1 pl-2.5 text-[12px] leading-4 text-kanto-danger" } else { "mb-1.5 flex min-h-7 items-start gap-2 rounded-lg bg-kanto-raised px-2.5 py-1.5 text-[11px] leading-4 text-kanto-danger" }, role: "alert",
                            span { class: "min-w-0 flex-1", crate::features::errors::InlineError { message: error.to_owned() } }
                            Button {
                                class: if phone_layout { "-my-1 grid size-11 shrink-0 place-items-center rounded-lg border-0 bg-transparent text-base text-kanto-muted active:bg-kanto-hover focus-visible:outline-2 focus-visible:outline-kanto-accent" } else { "grid size-5 shrink-0 place-items-center rounded border-0 bg-transparent text-kanto-muted hover:bg-kanto-hover hover:text-kanto-primary focus-visible:outline-2 focus-visible:outline-kanto-accent" },
                                r#type: "button",
                                aria_label: "Dismiss attachment error",
                                onclick: move |_| app.write().chat.attachment_error = None,
                                "×"
                            }
                        }
                    }
                    if let Some(question) = question {
                        {
                            let request = rsx! {
                                request_bar::RequestBar { key: "{question.id}", question, app, phone: phone_layout,
                                    on_hold: move |value: Option<kanto_contracts::runs::questions::PendingQuestion>| held_question.set(value.map(|q| (q, question_source.clone()))) }
                            };
                            if phone_layout {
                                rsx! { crate::components::mobile::PhoneRequestBar { {request} } }
                            } else {
                                request
                            }
                        }
                    }
                    Div { class: if asking { "hidden" } else if phone_layout { "mobile-textarea-slot flex [min-height:24px] min-w-0 [flex:1_1_auto]" } else { "composer-editor-slot flex min-h-[34px]" },
                        hidden: asking, inert: asking.then_some("true"),
                        MessageEditors {
                            app,
                            mentions: wide,
                            phone: phone_layout,
                            phone_chips: phone_layout,
                            active: !asking && phone.map_or(!(compact_controls.open)(), |controls| !(controls.open)()),
                            class: if phone_layout { "composer-text-input w-full min-w-0 min-h-6 max-h-[min(42dvh,264px)] flex-1 resize-none overflow-y-auto border-0 bg-transparent p-0 text-base leading-6 text-kanto-primary outline-none placeholder:text-kanto-secondary" } else { "composer-text-input min-w-0 min-h-8 max-h-[200px] flex-1 resize-none overflow-y-auto border-0 bg-transparent px-0.5 py-1 text-base leading-6 text-kanto-primary outline-none placeholder:text-kanto-muted" },
                            onpointerdown: on_editor_pointer,
                            onfocus: on_editor_focus,
                            onblur: move |event| { agent_pick.set(false); on_editor_blur.call(event); },
                            placeholder: if phone_layout { "Message" } else { "Message..." },
                            oninput: move |_| slash_input.rearm(),
                            oncommand: move |event: KeyboardEvent| {
                                !phone_layout && crate::features::conversations::subagent_bar::composer_key(app, agent_pick, &event)
                            },
                            onkeydown: move |event: KeyboardEvent| {
                                if slash_keys.handle_key(app, &event, &slash_input_value) {
                                    return;
                                }
                                if crate::features::device_preferences::submit_key_current(&event) {
                                    event.prevent_default();
                                    if !event.is_auto_repeating() {
                                        if can_queue {
                                            guarded_queue.call(());
                                        } else if can_send && !run_active {
                                            guarded_send.call(());
                                        }
                                    }
                                }
                            },
                        }
                    }
                    if !phone_layout { crate::features::run_view::SubmissionNotice { app } }
                    Div { class: if phone_layout { "mobile-toolbar-row flex min-w-0 w-full items-center justify-between [gap:10px] [margin-top:8px]" } else { "composer-toolbar text-xs text-kanto-muted" }, "data-stacked": (!phone_layout && !compact && geometry.stacked()).to_string(),
                        onresize: move |event: ResizeEvent| if let Ok(size) = event.data().get_border_box_size() {
                            geometry.measure(None, size.width);
                        },
                        Div { class: if phone_layout { "mobile-toolbar-left flex min-w-0 items-center [gap:8px] [flex:1_1_auto]" } else if compact { "composer-files-slot min-w-[max(44px,calc(44px/var(--ui-scale,1)))]" } else { "composer-files-slot" },
                            onresize: move |event: ResizeEvent| if let Ok(size) = event.data().get_border_box_size() {
                                geometry.measure(Some(Slot::Files), size.width);
                            },
                            if let Some(mut controls) = phone {
                                Button { id: "mobile-composer-trigger",
                                    class: "mobile-plus-button grid size-11 shrink-0 place-items-center rounded-full border-0 bg-kanto-raised text-kanto-primary outline-none transition-[background-color,transform] duration-150 hover:bg-kanto-hover focus-visible:outline-2 focus-visible:outline-kanto-accent active:scale-[.96]",
                                    aria_label: "Message composer",
                                    onclick: move |_| {
                                        controls.page.set(crate::components::mobile::DrawerPage::Actions);
                                        controls.open.set(true);
                                        crate::primitives::focus::request("mobile-composer-drawer");
                                    },
                                    crate::components::shared::icons::IconPlus {}
                                }
                                crate::components::mobile::PhoneAccess { app, controls }
                            } else if compact { compact::Trigger { app, controls: compact_controls } }
                            else { UploadMenu { app } }
                        }
                        if !phone_layout {
                        if compact { compact::Access { app, controls: compact_controls } }
                        else { AccessStatus { app } }
                        Div { class: "composer-selectors", hidden: compact,
                            inert: if compact || snapshot.chat.loading_chat { Some("true") } else { None },
                            if wide && connected_providers.is_empty() {
                                Div { class: "runtime-control", "data-reduced": appearance.is_some_and(|a| a.value().reduce_motion((a.system)())).to_string(),
                                    Button {
                                        class: "runtime-summary runtime-connect", r#type: "button",
                                        onresize: move |event: ResizeEvent| {
                                            if let Ok(size) = event.data().get_border_box_size() {
                                                geometry.measure(Some(Slot::Runtime), size.width);
                                            }
                                        },
                                        onclick: move |_| {
                                            dioxus::router::navigator().push(crate::routes::AppRoute::SettingsSection { section: "providers".into() });
                                        },
                                        svg { style: crate::components::shared::icons::OUTLINE_ICON_STYLE, view_box: "0 0 24 24", "aria-hidden": "true",
                                            path { d: "M12 22v-5M15 8V2M17 8a1 1 0 0 1 1 1v4a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V9a1 1 0 0 1 1-1zM9 8V2" }
                                        }
                                        span { "Connect a provider" }
                                    }
                                }
                            } else {
                            RuntimeControl {
                                agent: active_agent_name.clone(), provider: provider_label.clone(), model: model_label.clone(), effort: variant_label,
                                open: runtime_open(), speed: speed_available.then(|| speed_label.to_owned()),
                                selection: open_picker(), on_back: move |_| open_picker.set(None),
                                on_toggle: move |_| { runtime_open.toggle(); open_picker.set(None); },
                                on_close: move |_| { runtime_open.set(false); open_picker.set(None); },
                            RuntimePicker {
                                nested: true,
                                kind: RuntimePickerKind::Agent,
                                label: active_agent_name,
                                aria_label: "Choose agent",
                                open: open_picker() == Some(RuntimePickerKind::Agent),
                                disabled: agent_options.is_empty() || crate::features::conversations::run::runtime_save_pending(&app.read()),
                                options: agent_options,
                                selected_value: snapshot.effective_agent_id(),
                                on_toggle: move |_| {
                                    open_picker.set(Some(RuntimePickerKind::Agent));
                                },
                                on_close: move |_| open_picker.set(None),
                                on_select: move |agent_id: String| {
                                    if crate::features::conversations::run::runtime_save_pending(&app.peek()) { return; }
                                    app.with_mut(|state| {
                                        if let Some(agent) = state.agents.items.iter().find(|agent| agent.id == agent_id).cloned() {
                                            state.select_agent_runtime(agent);
                                        }
                                    });
                                    crate::features::conversations::run::persist_runtime(app);
                                    open_picker.set(None);
                                },
                            }
                            RuntimePicker {
                                nested: true,
                                initial_focus: open_picker().is_none(),
                                kind: RuntimePickerKind::Model,
                                label: if pool_alias.is_some() { model_label.clone() } else { format!("{provider_label}/{model_label}") },
                                aria_label: "Choose model",
                                open: open_picker() == Some(RuntimePickerKind::Model),
                                disabled: connected_providers.is_empty() || crate::features::conversations::run::runtime_save_pending(&app.read()),
                                app,
                                action_error: crate::features::conversations::composer::model_action_error(snapshot.settings.runtime_error.as_deref().filter(|message| *message != "Couldn't open settings. Try again.")).map(str::to_owned),
                                options: model_options,
                                has_pools: true,
                                pool_selected: pool_alias.is_some(),
                                pool_choices: rsx! { crate::features::provider_catalog::pool_picker::ComposerPoolSelection { app, active: open_picker() == Some(RuntimePickerKind::Model), on_selected: move |_| open_picker.set(None) } },
                                selected_value: model_picker_value(&effective_provider, &effective_model),
                                on_toggle: move |_| {
                                    open_picker.set(Some(RuntimePickerKind::Model));
                                },
                                on_close: move |_| open_picker.set(None),
                                on_select: move |selection: String| {
                                    if crate::features::conversations::run::runtime_save_pending(&app.peek()) { return; }
                                    let Some((provider_id, model_id)) = parse_model_picker_value(&selection) else {
                                        return;
                                    };
                                    app.with_mut(|state| {
                                        state.auth.select_provider(&provider_id, state.runtime.provider != provider_id);
                                        state.runtime.provider = provider_id.clone();
                                        state.runtime.set_model_override(&provider_id, model_id);
                                    });
                                    crate::features::conversations::run::persist_runtime(app);
                                    // Root-owned refresh uses the captured authenticated service.
                                    drop(crate::features::connections::capture(app).selection(provider_id));
                                    open_picker.set(None);
                                },
                            }
                            RuntimePicker {
                                nested: true,
                                kind: RuntimePickerKind::Variant,
                                label: variant_label,
                                aria_label: "Choose effort",
                                open: open_picker() == Some(RuntimePickerKind::Variant),
                                disabled: !variants_available || crate::features::conversations::run::runtime_save_pending(&app.read()),
                                options: variant_options,
                                selected_value: selected_variant,
                                on_toggle: move |_| {
                                    open_picker.set(Some(RuntimePickerKind::Variant));
                                },
                                on_close: move |_| open_picker.set(None),
                                on_select: move |variant: String| {
                                    if crate::features::conversations::run::runtime_save_pending(&app.peek()) { return; }
                                    if variant == AGENT_DEFAULT_VARIANT {
                                        app.write().runtime.reset_thinking_to_agent(valid_agent_default);
                                    } else {
                                        app.write().runtime.set_thinking_override(kanto_contracts::providers::ThinkingVariant::from_label(&variant));
                                    }
                                    crate::features::conversations::run::persist_runtime(app);
                                    open_picker.set(None);
                                },
                            }
                            if speed_available {
                                RuntimePicker {
                                    nested: true,
                                    kind: RuntimePickerKind::Speed,
                                    label: speed_label.to_owned(),
                                    aria_label: "Choose speed",
                                    open: open_picker() == Some(RuntimePickerKind::Speed),
                                    disabled: false,
                                    options: speed_options,
                                    selected_value: selected_speed,
                                    on_toggle: move |_| {
                                        open_picker.set(Some(RuntimePickerKind::Speed));
                                    },
                                    on_close: move |_| open_picker.set(None),
                                    on_select: move |value: String| {
                                        app.with_mut(|state| {
                                            if value == AGENT_DEFAULT_VARIANT {
                                                state.runtime.speed_override = None;
                                            } else {
                                                state.runtime.set_speed_override(kanto_contracts::providers::SpeedVariant::from_label(&value));
                                            }
                                        });
                                        open_picker.set(None);
                                    },
                                }
                            }
                            AdvancedSettingsEntry {
                                error: snapshot.settings.runtime_error.clone().filter(|message| message == "Couldn't open settings. Try again."),
                                on_open: move |_| {
                                    app.write().settings.runtime_error = None;
                                    if crate::features::model_settings::open(app).is_err() {
                                        app.write().settings.runtime_error = Some("Couldn't open settings. Try again.".into());
                                    } else {
                                        runtime_open.set(false); open_picker.set(None);
                                    }
                                },
                            }
                            }
                            }
                            ContextUsageIndicator {
                                chat_id: snapshot.chat.selected_chat as i64,
                                usage: snapshot.chat.context_usage.clone(),
                                provider_id: effective_provider.clone(),
                                model: active_model.cloned(),
                            }
                        }
                        }
                        Div { class: if phone_layout { "mobile-toolbar-right flex min-w-0 items-center [gap:8px] [flex:0_0_auto]" } else { "composer-actions" },
                            crate::features::voice_call::CallControls {
                                app,
                                compact: compact || phone_layout,
                                entry: compact && !phone_layout,
                            }
                            if let Some(media) = media.filter(|_| compact) {
                                crate::features::media_interaction::DictationMic {
                                    app, media,
                                    class: "grid size-9 shrink-0 place-items-center rounded-full border-0 bg-transparent text-kanto-secondary outline-none hover:bg-kanto-hover focus-visible:outline-2 focus-visible:outline-kanto-accent".to_string(),
                                    on_insert: move |dictation| crate::features::conversations::composer::dictation::insert(app, dictation),
                                }
                            }
                            if can_queue {
                                Button { class: "composer-queue-add sk-btn", r#type: "button",
                                    aria_label: "Queue message", title: "Queue message",
                                    onclick: move |_| guarded_queue.call(()),
                                    IconSend {}
                                }
                            }
                            Button {
                                class: if phone_layout { (if can_send || run_active { "mobile-send-btn grid size-11 shrink-0 place-items-center rounded-full border-0 bg-kanto-primary text-kanto-inverse outline-none transition-[opacity,transform] duration-150 hover:opacity-85 focus-visible:outline-2 focus-visible:outline-kanto-accent active:scale-[.96] active" } else { "mobile-send-btn grid size-11 shrink-0 place-items-center rounded-full border-0 bg-kanto-raised text-kanto-muted outline-none focus-visible:outline-2 focus-visible:outline-kanto-accent disabled:opacity-100" }).to_owned() } else { format!("{} {}", if compact { "min-h-[max(44px,calc(44px/var(--ui-scale,1)))] min-w-[max(44px,calc(44px/var(--ui-scale,1)))]" } else { "" }, if can_send || run_active {
                                    "composer-send flex cursor-pointer items-center justify-center rounded-full border-0 bg-kanto-primary text-kanto-inverse outline-none transition-opacity duration-150 hover:opacity-85 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-kanto-accent active:opacity-70"
                                } else {
                                    "composer-send flex cursor-default items-center justify-center rounded-full border-0 bg-kanto-raised text-kanto-muted"
                                }) },
                                onresize: move |event: ResizeEvent| if let Ok(size) = event.data().get_border_box_size() {
                                    geometry.measure(Some(Slot::Send), size.width);
                                },
                                aria_label: if run_active { "Stop generating" } else if attachment_uploads > 0 { "Wait for attachments to finish" } else if phone_layout && attachments_block_send { "Resolve attachment before sending" } else if goal_pending { "Wait for goal command" } else if goal_command { "Apply goal command" } else if send_runtime_ready { "Send message" } else { "Connect a provider before sending" },
                                disabled: !can_send && !run_active,
                                onclick: move |_| guarded_send.call(()),
                                if run_active { StopIcon { phone: phone_layout } } else { IconSend {} }
                            }
                        }
                    }
                }
                if !phone_layout && !compact {
                    Div { class: "composer-checkout", aria_label: "Project context",
                        Div { class: "composer-project-slot", crate::features::projects::ProjectPicker { app } }
                        // The middle: the last reply's stats, nothing before the first reply.
                        Div { class: "composer-checkout-stats",
                            if has_messages { crate::features::developer::MetricsFooter { app, inline: true } }
                        }
                        Div { class: "composer-checkout-end", crate::features::projects::worktrees::WorktreePicker { app } }
                    }
                }
            }
        }
    }
}

#[component]
fn AdvancedSettingsEntry(
    on_open: EventHandler<()>,
    #[props(default)] error: Option<String>,
) -> Element {
    let layout = try_use_context::<crate::features::conversations::composer::Cascading>();
    let inactive =
        layout.is_some_and(|layout| !(layout.available)() && (layout.selected)().is_some());
    rsx! { Button { class: "runtime-category runtime-advanced", r#type: "button", aria_haspopup: "dialog",
        inert: inactive.then_some("true"), onclick: move |_| on_open.call(()),
        span { "Advanced model settings" } crate::components::shared::icons::IconChevronDown {}
    }
    if let Some(error) = error {
        p { class: "px-2 py-2 text-xs text-kanto-danger", role: "alert", "{error}" }
    } }
}

#[component]
fn StopIcon(#[props(default)] phone: bool) -> Element {
    rsx! {
        svg { style: "fill:currentColor;stroke:none", view_box: "0 0 24 24", class: if phone { "size-[18px]" } else { "size-4 fill-current" },
            rect { x: "7", y: "7", width: "10", height: "10", rx: "1.5" }
        }
    }
}

#[component]
fn ContextUsageIndicator(
    chat_id: i64,
    usage: Option<kanto_contracts::conversations::sessions::ChatContextUsage>,
    provider_id: String,
    model: Option<kanto_contracts::providers::catalog::CatalogModelView>,
) -> Element {
    let model_id = model
        .as_ref()
        .map(|model| model.id.clone())
        .unwrap_or_default();
    let projected = crate::features::conversations::composer::usage::project(
        usage.as_ref(),
        chat_id,
        &provider_id,
        &model_id,
        model
            .as_ref()
            .and_then(|model| model.capabilities.context_window.value().copied()),
    );
    let percent = projected.percent();
    let costs = projected.costs;
    let total_cost = projected.total_cost();
    let geometry = try_use_context::<layout::ComposerLayout>();
    // With no measured share there is nothing to show, and the toolbar gets
    // the ring's room back.
    let shown = percent.is_some();
    use_effect(use_reactive!(|shown| {
        if let (false, Some(geometry)) = (shown, geometry) {
            geometry.forget(Slot::Context);
        }
    }));
    let Some(progress) = percent else {
        return rsx! {};
    };
    let context_label = format!(
        "{} / {}",
        projected
            .used
            .map(format_tokens)
            .unwrap_or_else(|| "—".into()),
        projected
            .window
            .map(format_tokens)
            .unwrap_or_else(|| "—".into()),
    );
    let share = format_percent(progress);
    let headline = format!("{share}% context");
    let label = format!("{headline}; cost {}", format_cost(total_cost));
    let level = if progress >= 95.0 {
        "full"
    } else if progress >= 80.0 {
        "warn"
    } else {
        "ok"
    };
    let circumference = 2.0 * std::f64::consts::PI * 8.0;
    let dash_offset = circumference * (1.0 - progress / 100.0);

    rsx! {
        Div {
            class: "composer-context-usage group relative shrink-0",
            onresize: move |event: ResizeEvent| if let (Some(geometry), Ok(size)) = (geometry, event.data().get_border_box_size()) {
                geometry.measure(Some(Slot::Context), size.width + 8.0);
            },
            tabindex: "0",
            aria_label: label,
            svg { class: "overflow-visible", width: "20", height: "20", view_box: "0 0 20 20", "aria-hidden": "true",
                g { transform: "rotate(-90 10 10)",
                    circle { class: "context-ring-track", fill: "none", stroke_width: "2", cx: "10", cy: "10", r: "8" }
                    circle {
                        class: "context-ring-arc", "data-level": level, fill: "none", stroke_width: "2", stroke_linecap: "round",
                        cx: "10", cy: "10", r: "8",
                        stroke_dasharray: "{circumference}", stroke_dashoffset: "{dash_offset}",
                    }
                }
            }
            span { class: "context-percent", aria_hidden: "true", "{share}%" }
            Div { class: "composer-context-tooltip absolute bottom-[calc(100%+10px)] right-0 z-30 hidden group-hover:block group-focus-visible:block", role: "tooltip",
                strong { class: "usage-headline", "{headline}" }
                Div { class: "mt-2 h-1 overflow-hidden rounded-full bg-kanto-selected",
                    Div { class: "h-full bg-kanto-accent", style: "width: {progress}%;" }
                }
                dl { class: "usage-rows",
                    Div { dt { "Context" } dd { "{context_label}" } }
                }
                dl { class: "usage-rows",
                    Div { dt { strong { "Cost" } } dd { strong { "{format_cost(total_cost)}" } } }
                    CostRow { label: "Input", cost: costs[0] }
                    CostRow { label: "Cache read", cost: costs[1] }
                    CostRow { label: "Cache write", cost: costs[2] }
                    CostRow { label: "Output", cost: costs[3] }
                }
                Div { class: "usage-source", "{provider_id}/{model_id}" }
            }
        }
    }
}

/// Whole percents, with "<1" for a share that is real but rounds to nothing.
fn format_percent(value: f64) -> String {
    if value > 0.0 && value < 1.0 {
        "<1".into()
    } else {
        format!("{}", value.round() as u64)
    }
}

#[component]
fn CostRow(label: &'static str, cost: Option<f64>) -> Element {
    rsx! { Div { dt { "{label}" } dd { "{format_cost(cost)}" } } }
}

fn model_capability_summary(
    model: &kanto_contracts::providers::catalog::CatalogModelView,
) -> String {
    let mut details = vec![model.protocol.label().to_owned()];
    if let Some(context) = model.capabilities.context_window.value() {
        details.push(format!("{} context", format_tokens(*context)));
    }
    if let Some(output) = model.capabilities.max_output_tokens.value() {
        details.push(format!("{} max output", format_tokens(*output)));
    }
    if let Some(modalities) = model
        .capabilities
        .input_modalities
        .value()
        .filter(|values| !values.is_empty())
    {
        details.push(format!("{} input", modalities.join(" + ")));
    }
    details.join(" · ")
}

fn composer_stage_modifiers(at_bottom: bool, animate: bool) -> &'static str {
    match (at_bottom, animate) {
        (true, true) => "composer-stage-bottom composer-stage-motion",
        (true, false) => "composer-stage-bottom",
        (false, true) => "composer-stage-motion",
        (false, false) => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn authenticated() -> AppState {
        let mut state = AppState::default();
        state.auth.binding = Some(kanto_contracts::identity::SessionBinding {
            runtime_id: "a".repeat(32),
            principal_id: "owner".into(),
            session_id: "b".repeat(64),
        });
        crate::features::chat_sessions::state::synchronize(&mut state);
        state
    }

    #[test]
    fn project_uses_the_shared_search_picker_without_a_permanent_registration_form() {
        fn fixture() -> Element {
            let app = use_signal(|| {
                let mut state = authenticated();
                state.runtime.picker =
                    Some(crate::features::provider_catalog::state::RuntimePickerView::Project);
                state
                    .projects
                    .registered
                    .push(kanto_contracts::projects::ProjectDirectory {
                        id: "fixture-directory".into(),
                        label: "Kanto".into(),
                        path: "/projects/kanto".into(),
                        record_id: None,
                    });
                state
            });
            rsx! {
                div { style: "height:100dvh;display:flex;flex-direction:column",
                    crate::components::desktop::top_bar::TopBar { app }
                    div { class: "composer-layout relative flex min-h-0 flex-1 flex-col overflow-hidden",
                        LandingView { has_messages: false, app, on_send: |_| {} }
                    }
                }
            }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        // Effects run after renderer commits. A retained attachment surface can
        // request an earlier commit before the project-open effect is polled.
        // Drain ready work, just as the renderer does; do not sleep or change UI state.
        use std::{
            future::Future,
            task::{Context, Waker},
        };
        for turn in 0..64 {
            dom.render_immediate_to_vec();
            let pending = {
                let mut work = std::pin::pin!(dom.wait_for_work());
                work.as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()))
                    .is_pending()
            };
            if pending {
                break;
            }
            assert!(turn < 63, "Project picker did not settle");
        }
        let html = dioxus::ssr::pre_render(&dom);
        // The wide popup matches the mock: no ellipsis, no group heading, the agent row first.
        assert!(html.contains("placeholder=\"Search projects\""));
        assert!(html.contains("aria-label=\"Search projects\""));
        assert!(html.contains("/projects/kanto"));
        // Hydration markers wrap dynamic text, so match the words alone.
        assert!(html.contains("Let the agent pick"));
        assert!(!html.contains("class=\"composer-picker-group"));
        assert!(!html.contains("private working folder"));
        assert!(!html.contains("<details"));
    }

    #[test]
    fn closed_composer_starts_with_one_file_menu_and_one_project_picker() {
        fn fixture() -> Element {
            let app = use_signal(|| {
                let mut state = authenticated();
                state.runtime.thinking_override =
                    Some(kanto_contracts::providers::ThinkingVariant::Default);
                state
                    .projects
                    .registered
                    .push(kanto_contracts::projects::ProjectDirectory {
                        id: "fixture-directory".into(),
                        label: "workspace".into(),
                        path: "/projects/workspace".into(),
                        record_id: None,
                    });
                state.projects.selected_id = Some("fixture-directory".into());
                state
            });
            rsx! { LandingView { has_messages: false, app, on_send: |_| {} } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let full = dioxus::ssr::render(&dom);
        // The inert retained compact drawer has its own project action. Inspect
        // the live wide composer, not hidden controls in the other presentation.
        let html = full.split_once("class=\"composer-surface").unwrap().1;
        assert_eq!(html.matches("aria-label=\"Add files\"").count(), 1);
        assert_eq!(html.matches("aria-label=\"Choose project\"").count(), 1);
        assert!(
            html.find("aria-label=\"Add files\"").unwrap()
                < html.find("aria-label=\"Choose project\"").unwrap()
        );
        // The wide strip names the project without a "Project:" prefix.
        assert!(html.contains("class=\"composer-picker-label\">workspace</span>"));
        assert!(html.contains("title=\"Choose project: workspace\""));
        assert!(!html.contains(">Saved files<"));
        assert!(!html.contains("Choose thinking variant"));
        assert_eq!(html.matches("<textarea").count(), 1);
        let toolbar = html.find("class=\"composer-toolbar").unwrap();
        let checkout = html.find("class=\"composer-checkout\"").unwrap();
        let project = html.find("aria-label=\"Choose project\"").unwrap();
        assert!(
            toolbar < checkout && checkout < project,
            "Project must be below the composer toolbar"
        );
        assert!(!html.contains("composer-access-trigger"));
        assert!(!html.contains("Branch: Auto, not available yet"));
        // The branch chip waits for the real branch; it never says Auto.
        assert!(!html[checkout..].contains("Choose branch and worktree"));
        assert!(!html[checkout..].contains("Auto"));
    }

    #[test]
    fn strip_names_no_machine_and_never_says_auto() {
        fn fixture() -> Element {
            let app = use_signal(authenticated);
            rsx! { LandingView { has_messages: false, app, on_send: |_| {} } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        let strip = &html[html.find("class=\"composer-checkout\"").unwrap()..];
        assert!(
            strip.contains("class=\"composer-picker-label\">No project</span>"),
            "{strip}"
        );
        assert!(!strip.contains("Auto"), "{strip}");
        assert!(!strip.to_lowercase().contains("machine"), "{strip}");
        assert!(!strip.contains(&"a".repeat(32)), "{strip}");
        // No reply yet, so no stats line and no branch chip.
        assert!(!strip.contains("request-stats"), "{strip}");
        assert!(!strip.contains("Choose branch and worktree"), "{strip}");
    }

    #[test]
    fn wide_empty_state_has_no_heading_and_the_context_ring_hides_when_unknown() {
        fn fixture() -> Element {
            let app = use_signal(authenticated);
            rsx! { LandingView { has_messages: false, app, on_send: |_| {} } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert!(!html.contains("<h1"), "{html}");
        assert!(!html.contains("Connect a model provider in Settings to start chatting."));
        assert!(html.contains("Connect a provider"));
        assert!(!html.contains("class=\"composer-context-usage"));
        assert!(!html.contains("stroke-dasharray=\"2 2\""));
    }

    #[test]
    fn provider_action_requires_a_ready_credential_not_a_model_catalog() {
        use crate::features::provider_catalog::state::{ProviderAccount, ProviderAccountStatus};
        fn fixture((status, credential_present): (ProviderAccountStatus, bool)) -> Element {
            let app = use_signal(move || {
                let mut state = authenticated();
                state.auth.accounts.push(ProviderAccount {
                    id: "account".into(),
                    provider_id: "openai".into(),
                    label: "OpenAI".into(),
                    credential_present,
                    status,
                    detail: None,
                    method: String::new(),
                    region: String::new(),
                });
                state
            });
            rsx! { LandingView { has_messages: false, app, on_send: |_| {} } }
        }
        for (status, credential, picker) in [
            (ProviderAccountStatus::Ready, true, true),
            (ProviderAccountStatus::Ready, false, false),
            (ProviderAccountStatus::Disabled, true, false),
        ] {
            let mut dom = VirtualDom::new_with_props(fixture, (status, credential));
            dom.rebuild_in_place();
            let html = dioxus::ssr::render(&dom);
            assert_eq!(html.contains(">Connect a provider</span>"), !picker);
            assert_eq!(
                html.contains("aria-label=\"Choose agent, model and effort\""),
                picker
            );
            assert!(!html.contains("runtime-summary runtime-unavailable"));
        }
    }

    #[test]
    fn capability_tooltip_keeps_only_reported_facts() {
        use kanto_contracts::providers::catalog::{
            CapabilityStatus, CatalogModelView, ModelProtocol,
        };
        let mut model = CatalogModelView {
            id: "model".into(),
            label: "Model".into(),
            protocol: ModelProtocol::OpenAiResponses,
            speed_variants: vec![],
            supports_forced_tool_choice: false,
            operations: vec![],
            capabilities: Default::default(),
            selection_notice: None,
            cached_at: 0,
        };
        assert_eq!(model_capability_summary(&model), model.protocol.label());
        model.capabilities.context_window = CapabilityStatus::available(1000);
        assert_eq!(
            model_capability_summary(&model),
            "OpenAI Responses · 1.0K context"
        );
    }

    #[test]
    fn context_share_rounds_like_the_mock() {
        assert_eq!(format_percent(0.4), "<1");
        assert_eq!(format_percent(0.0), "0");
        assert_eq!(format_percent(42.5), "43");
        assert_eq!(format_percent(100.0), "100");
    }

    #[test]
    fn wide_composer_rules_reach_the_wide_layout_only() {
        let css = include_str!("composer.css");
        let mut rules = 0;
        for rule in css.split('}') {
            let selector = rule
                .rsplit("*/")
                .next()
                .unwrap()
                .split('{')
                .next()
                .unwrap()
                .trim();
            if selector.is_empty() {
                continue;
            }
            rules += 1;
            assert!(
                selector.starts_with(".kanto-app[data-phone=false] "),
                "{selector}"
            );
        }
        assert!(rules > 40);
        assert!(!css.contains('#'), "colours come from tokens");
        for value in [
            "border-radius: 18px",
            "height: 46px",
            "margin: -14px 0 0",
            "border-radius: 0 0 16px 16px",
        ] {
            assert!(css.contains(value), "{value}");
        }
    }

    #[test]
    fn slash_draft_opens_the_command_completion_menu() {
        fn fixture() -> Element {
            let app = use_signal(|| {
                let mut state = authenticated();
                state.chat.input = "/".into();
                state
            });
            rsx! { LandingView { has_messages: false, app, on_send: |_| {} } }
        }
        let mut dom = VirtualDom::new(fixture);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert_eq!(html.matches("role=\"option\"").count(), 2, "{html}");
        assert!(html.contains("/plan"));
        assert!(html.contains("/goal"));
    }

    #[test]
    fn composer_position_and_animation_are_independent() {
        assert_eq!(composer_stage_modifiers(false, false), "");
        assert_eq!(
            composer_stage_modifiers(false, true),
            "composer-stage-motion"
        );
        assert_eq!(
            composer_stage_modifiers(true, false),
            "composer-stage-bottom"
        );
        assert_eq!(
            composer_stage_modifiers(true, true),
            "composer-stage-bottom composer-stage-motion"
        );
    }
}
