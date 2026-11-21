//! Device chat choices use the existing preference consumers.
use super::{appearance::AppearanceSaveError, catalog::SettingsTab, general::DeviceSaveFeedback};
use crate::features::conversations::state::{ToolCallDisplay, ToolStatus};
use crate::{
    features::{
        appearance::{Appearance, SaveFeedback, Setting},
        device_preferences::{Change, DeviceConsumers, DeviceExperience, DeviceSetting},
    },
    models::{AppPlatform, AppState},
    primitives::controls::{Button, Div, Input, Section},
};
use dioxus::prelude::*;
use kanto_contracts::device_preferences::{
    CodemodeCallView, SendShortcut, ThinkingView, ToolCallView,
};
use kanto_contracts::tools::{ToolPresentation, ToolPresentationKind};
use kanto_frontend_shared::commands::shortcuts::ShortcutAction;

#[component]
pub(super) fn ChatInputPanel(
    app: Signal<AppState>,
    on_navigate: EventHandler<SettingsTab>,
    #[props(default)] compact: bool,
) -> Element {
    let appearance = try_consume_context::<Appearance>();
    let feedback: SaveFeedback = use_signal(|| None);
    let platform = try_consume_context::<AppPlatform>().unwrap_or(AppPlatform::Web);
    let consumed = platform != AppPlatform::Mobile;
    let state = app.read();
    let motion = appearance
        .and_then(|a| a.value().composer_motion)
        .unwrap_or(state.chat.composer_motion);
    let bottom = appearance
        .and_then(|a| a.value().composer_bottom)
        .unwrap_or(state.chat.composer_stick_to_bottom);
    let busy = appearance.is_none_or(|a| !(a.ready)() || (a.saving)());
    rsx! {
        if consumed {
            details { class: "settings-release-more settings-composer-more", open: compact,
                summary { "Composer" }
            Section { class: "settings-release-section", aria_label: "Composer",
                h2 { "Composer" }
                div { class: "settings-card",
                    label { class: "settings-release-switch-row",
                        span { "Animate the composer" }
                        Input { r#type: "checkbox", role: "switch", aria_label: "Animate the composer", checked: motion, aria_checked: motion, disabled: busy,
                            onchange: move |e: FormEvent| if let Some(owner) = appearance { let mut next = owner.value(); next.composer_motion = Some(e.checked()); owner.change(next, feedback, Setting::ComposerMotion); } }
                    }
                    AppearanceSaveError { failed: feedback() == Some(Setting::ComposerMotion), compact: true }
                    label { class: "settings-release-switch-row",
                        span { "Keep composer at bottom" }
                        Input { r#type: "checkbox", role: "switch", aria_label: "Keep composer at bottom", checked: bottom, aria_checked: bottom, disabled: busy,
                            onchange: move |e: FormEvent| if let Some(owner) = appearance { let mut next = owner.value(); next.composer_bottom = Some(e.checked()); owner.change(next, feedback, Setting::ComposerBottom); } }
                    }
                    AppearanceSaveError { failed: feedback() == Some(Setting::ComposerBottom), compact: true }
                }
            }
        }
        }
        // Compact settings keep their existing navigation row.
        if compact { super::panels::NavigateRow { title: "New chats start with", target: SettingsTab::PoolsModels, on_navigate } }
    }
}

/// How tool calls, thinking and codemode calls show; each row appears only when something reads it.
#[component]
fn ViewRows(
    app: Signal<AppState>,
    device: DeviceExperience,
    tool_calls: bool,
    thinking: bool,
    codemode_calls: bool,
) -> Element {
    let chat = device.value().chat;
    let busy = !(device.ready)() || (device.saving)();
    let save =
        move |edit: Box<dyn Fn(&mut kanto_contracts::device_preferences::ChatPreferences)>| {
            let mut next = device.value.peek().chat;
            edit(&mut next);
            device.change(app, device.value.peek().revision, Change::Chat(next));
        };
    rsx! {
        if tool_calls {
            div { class: "settings-release-fact",
                strong { "Tool calls" }
                div { class: "settings-release-choice-group", role: "group", aria_label: "Tool calls",
                    for (view, label) in [(ToolCallView::Full, "Full"), (ToolCallView::Minimal, "Minimal"), (ToolCallView::Compressed, "Compressed")] {
                        Button { class: "settings-release-action", aria_pressed: chat.tool_calls == view, disabled: busy,
                            onclick: move |_| save(Box::new(move |c| c.tool_calls = view)), "{label}" }
                    }
                }
            }
            DeviceSaveFeedback { app, device, setting: DeviceSetting::ToolCalls, compact: true }
        }
        if thinking {
            div { class: "settings-release-fact",
                strong { "Thinking" }
                div { class: "settings-release-choice-group", role: "group", aria_label: "Thinking",
                    for (view, label) in [(ThinkingView::Compressed, "Compressed"), (ThinkingView::Compact, "Compact"), (ThinkingView::Full, "Full")] {
                        Button { class: "settings-release-action", aria_pressed: chat.thinking == view, disabled: busy,
                            onclick: move |_| save(Box::new(move |c| c.thinking = view)), "{label}" }
                    }
                }
            }
            DeviceSaveFeedback { app, device, setting: DeviceSetting::Thinking, compact: true }
        }
        if codemode_calls {
            div { class: "settings-release-fact",
                strong { "Codemode calls" }
                div { class: "settings-release-choice-group", role: "group", aria_label: "Codemode calls",
                    for (view, label) in [(CodemodeCallView::Tools, "Tools"), (CodemodeCallView::Script, "Script")] {
                        Button { class: "settings-release-action", aria_pressed: chat.codemode_calls == view, disabled: busy,
                            onclick: move |_| save(Box::new(move |c| c.codemode_calls = view)), "{label}" }
                    }
                }
            }
            DeviceSaveFeedback { app, device, setting: DeviceSetting::CodemodeCalls, compact: true }
        }
    }
}

#[component]
fn PhoneChatPreferences(
    app: Signal<AppState>,
    device: DeviceExperience,
    send_shortcut: bool,
    thinking: bool,
) -> Element {
    use super::kit::{SkRow, SkSeg, SkSwitch};
    let value = device.value();
    let busy = !(device.ready)() || (device.saving)();
    rsx! {
        Section { class: "phone-settings-section phone-general-controls", aria_label: "Chat",
            h2 { "Chat" }
            Div { class: "phone-settings-card phone-settings-chat-card",
                if send_shortcut {
                    SkRow { title: "Send with",
                        end: rsx! { SkSeg { label: "Send shortcut", labels: vec!["Enter", "Ctrl+Enter"], disabled: busy,
                            selected: Some(usize::from(value.chat.send_shortcut == SendShortcut::ControlEnter)),
                            on_change: move |index: usize| {
                                let mut next = device.value.peek().chat;
                                next.send_shortcut = if index == 0 { SendShortcut::Enter } else { SendShortcut::ControlEnter };
                                device.change(app, device.value.peek().revision, Change::Chat(next));
                            }
                        } }
                    }
                    DeviceSaveFeedback { app, device, setting: DeviceSetting::SendShortcut, compact: true }
                }
                if thinking {
                    SkRow { title: "Expand reasoning",
                        end: rsx! { SkSwitch { label: "Expand received reasoning", value: value.chat.thinking == ThinkingView::Full, disabled: busy,
                            on_change: move |expanded: bool| {
                                let mut next = device.value.peek().chat;
                                next.thinking = if expanded { ThinkingView::Full } else { ThinkingView::Compressed };
                                device.change(app, device.value.peek().revision, Change::PhoneReasoning(next));
                            }
                        } }
                    }
                    DeviceSaveFeedback { app, device, setting: DeviceSetting::PhoneReasoning, compact: true }
                }
                crate::features::developer::PhoneVisibilityRows {}
            }
        }
    }
}

/// Extra transcript and clipboard choices stay reachable without crowding Chat.
#[component]
pub(super) fn PhoneChatExtras(app: Signal<AppState>) -> Element {
    let Some(device) = try_consume_context::<DeviceExperience>() else {
        return rsx! {};
    };
    let consumers = try_consume_context::<DeviceConsumers>().unwrap_or_default();
    let value = device.value();
    let busy = !(device.ready)() || (device.saving)();
    rsx! {
        ViewRows { app, device, tool_calls: false, thinking: consumers.thinking, codemode_calls: false }
        if consumers.paste_attachments {
            label { class: "settings-release-switch-row", span { "Paste files as attachments" }
                Input { r#type: "checkbox", role: "switch", aria_label: "Accept pasted attachments", checked: value.chat.paste_attachments, disabled: busy,
                    onchange: move |event: FormEvent| {
                        let mut next = device.value.peek().chat;
                        next.paste_attachments = event.checked();
                        device.change(app, device.value.peek().revision, Change::Chat(next));
                    }
                }
            }
            DeviceSaveFeedback { app, device, setting: DeviceSetting::PasteAttachments, compact: true }
        }
        if consumers.clipboard_copy {
            label { class: "settings-release-switch-row", span { "Allow app copy actions" }
                Input { r#type: "checkbox", role: "switch", aria_label: "Allow app copy actions", checked: value.chat.clipboard_copy, disabled: busy,
                    onchange: move |event: FormEvent| {
                        let mut next = device.value.peek().chat;
                        next.clipboard_copy = event.checked();
                        device.change(app, device.value.peek().revision, Change::Chat(next));
                    }
                }
            }
            DeviceSaveFeedback { app, device, setting: DeviceSetting::ClipboardCopy, compact: true }
        }
    }
}

#[cfg(test)]
mod phone_tests {
    use super::*;

    #[test]
    fn phone_chat_settings_share_a_card_and_only_offer_connected_consumers() {
        fn scene(consumed: bool) -> Element {
            let app = use_signal(AppState::default);
            let device = crate::features::device_preferences::provide(app);
            use_context_provider(|| DeviceConsumers {
                thinking: consumed,
                clipboard_copy: consumed,
                paste_attachments: consumed,
                ..Default::default()
            });
            rsx! {
                PhoneChatPreferences { app, device, send_shortcut: consumed, thinking: consumed }
                details { PhoneChatExtras { app } }
            }
        }
        for consumed in [true, false] {
            let mut dom = VirtualDom::new_with_props(scene, consumed);
            dom.rebuild_in_place();
            let html = dioxus::ssr::render(&dom);
            assert_eq!(html.matches("phone-settings-chat-card").count(), 1);
            assert!(!html.contains("Transcript defaults"));
            for label in [
                "Send with",
                "Expand reasoning",
                "Thinking",
                "Allow app copy actions",
                "Paste files as attachments",
            ] {
                assert_eq!(html.contains(label), consumed, "{label}: {html}");
            }
            if consumed {
                assert!(html.find("Send with").unwrap() < html.find("Expand reasoning").unwrap());
            }
        }
    }

    #[test]
    fn only_the_changed_chat_setting_shows_save_feedback() {
        fn scene() -> Element {
            let app = use_signal(AppState::default);
            let mut device = crate::features::device_preferences::provide(app);
            device.failed_setting.set(Some(DeviceSetting::Thinking));
            rsx! {
                ViewRows { app, device, tool_calls: true, thinking: true, codemode_calls: true }
            }
        }
        let mut dom = VirtualDom::new(scene);
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);
        assert_eq!(html.matches("role=\"alert\"").count(), 1);
        let alert = html.find("role=\"alert\"").unwrap();
        assert!(
            html.find("Thinking").unwrap() < alert && alert < html.find("Codemode calls").unwrap()
        );
    }

    #[test]
    fn wide_transcript_rows_sit_over_a_live_preview_of_the_chosen_views() {
        fn scene(view: (ToolCallView, CodemodeCallView)) -> Element {
            let app = use_signal(move || {
                let mut state = AppState::default();
                state.chat.tool_calls = view.0;
                state.chat.codemode_calls = view.1;
                state
            });
            use_context_provider(crate::platform::clipboard::Clipboard::default);
            use_context_provider(|| app);
            crate::features::device_preferences::provide(app);
            use_context_provider(|| DeviceConsumers {
                tool_calls: true,
                thinking: true,
                codemode_calls: true,
                ..Default::default()
            });
            rsx! { DesktopChatPanel { app } }
        }
        let render = |view| {
            let mut dom = VirtualDom::new_with_props(scene, view);
            dom.rebuild_in_place();
            dioxus::ssr::render(&dom)
        };
        let full = render((ToolCallView::Full, CodemodeCallView::Tools));
        assert!(full.contains(">Transcript</h2>"), "{full}");
        assert_eq!(full.matches("class=\"sk-seg\"").count(), 3, "{full}");
        // Nothing reads the composer choices in this scene, so that section stays out.
        assert!(!full.contains(">Composer</h2>"), "{full}");
        for label in [
            "Tool calls",
            "Thinking",
            "Codemode calls",
            "Tool calls preview",
        ] {
            assert!(full.contains(label), "{label}: {full}");
        }
        assert!(
            full.contains("research/pipeline.py") && full.contains("bun test"),
            "{full}"
        );
        assert!(
            full.contains("4 pass"),
            "the run's output shows in Full: {full}"
        );
        let minimal = render((ToolCallView::Minimal, CodemodeCallView::Tools));
        assert_eq!(
            minimal.matches("transcript-tool minimal").count(),
            3,
            "{minimal}"
        );
        let compressed = render((ToolCallView::Compressed, CodemodeCallView::Tools));
        assert!(
            compressed.contains("Read 1 file, edited 1 file, ran 1 shell command"),
            "{compressed}"
        );
        let script = render((ToolCallView::Full, CodemodeCallView::Script));
        assert!(
            script.contains("Ran a script") && script.contains("· 3 tools"),
            "{script}"
        );
        assert!(
            script.contains("4 pass, 0 fail") && script.contains("command_run"),
            "{script}"
        );
    }
}

/// The phone's chat card. The phone transcript keeps its own fold and has no Script view yet.
#[component]
pub(super) fn TranscriptInputPreferences(app: Signal<AppState>) -> Element {
    let Some(device) = try_consume_context::<DeviceExperience>() else {
        return rsx! {};
    };
    let consumers = try_consume_context::<DeviceConsumers>().unwrap_or_default();
    rsx! { PhoneChatPreferences { app, device,
        send_shortcut: consumers.send_shortcut,
        thinking: consumers.thinking,
    } }
}

/// App › Chat: the composer, then how a transcript reads on this device.
#[component]
pub(crate) fn DesktopChatPanel(app: Signal<AppState>) -> Element {
    use super::kit::{SkCard, SkPage, SkRow, SkSection, SkSeg, SkSwitch};
    const SENDS: [SendShortcut; 2] = [SendShortcut::Enter, SendShortcut::ControlEnter];
    let device = try_consume_context::<DeviceExperience>();
    let consumers = try_consume_context::<DeviceConsumers>().unwrap_or_default();
    let appearance = try_consume_context::<Appearance>();
    let feedback: SaveFeedback = use_signal(|| None);
    // The phone build draws its own composer and reads neither choice.
    let composer = appearance.is_some()
        && try_consume_context::<AppPlatform>().unwrap_or(AppPlatform::Web) != AppPlatform::Mobile;
    let (motion, bottom) = {
        let state = app.read();
        let look = appearance.map(|a| a.value());
        (
            look.as_ref()
                .and_then(|v| v.composer_motion)
                .unwrap_or(state.chat.composer_motion),
            look.as_ref()
                .and_then(|v| v.composer_bottom)
                .unwrap_or(state.chat.composer_stick_to_bottom),
        )
    };
    let look_busy = appearance.is_none_or(|a| !(a.ready)() || (a.saving)());
    let chat = device.map(|d| d.value().chat);
    let busy = device.is_none_or(|d| !(d.ready)() || (d.saving)());
    let save = move |edit: &dyn Fn(&mut kanto_contracts::device_preferences::ChatPreferences)| {
        if let Some(device) = device {
            let mut next = device.value.peek().chat;
            edit(&mut next);
            device.change(app, device.value.peek().revision, Change::Chat(next));
        }
    };
    let look = move |setting, edit: &dyn Fn(&mut crate::features::appearance::DeviceAppearance)| {
        if let Some(owner) = appearance {
            let mut next = owner.value();
            edit(&mut next);
            owner.change(next, feedback, setting);
        }
    };
    let has_composer = composer
        || chat.is_some()
            && (consumers.send_shortcut || consumers.paste_attachments || consumers.clipboard_copy);
    rsx! {
        SkPage { label: "Chat",
            if has_composer {
                SkSection { title: "Composer",
                    SkCard {
                        if let Some(chat) = chat.filter(|_| consumers.send_shortcut) {
                            SkRow { title: "Send with",
                                end: rsx! { SkSeg { label: "Send with", labels: vec!["Enter", "Ctrl+Enter"], disabled: busy,
                                    selected: SENDS.iter().position(|send| *send == chat.send_shortcut),
                                    on_change: move |index: usize| save(&|next| next.send_shortcut = SENDS[index]) } }
                            }
                            if let Some(device) = device { DeviceSaveFeedback { app, device, setting: DeviceSetting::SendShortcut } }
                        }
                        if let Some(chat) = chat.filter(|_| consumers.paste_attachments) {
                            SkRow { title: "Paste files as attachments",
                                end: rsx! { SkSwitch { label: "Paste files as attachments", value: chat.paste_attachments, disabled: busy,
                                    on_change: move |value: bool| save(&|next| next.paste_attachments = value) } }
                            }
                            if let Some(device) = device { DeviceSaveFeedback { app, device, setting: DeviceSetting::PasteAttachments } }
                        }
                        if composer {
                            SkRow { title: "Composer at the bottom", meta: "Also in empty chats",
                                end: rsx! { SkSwitch { label: "Composer at the bottom", value: bottom, disabled: look_busy,
                                    on_change: move |value: bool| look(Setting::ComposerBottom, &|next| next.composer_bottom = Some(value)) } }
                            }
                            AppearanceSaveError { failed: feedback() == Some(Setting::ComposerBottom) }
                            SkRow { title: "Composer motion",
                                end: rsx! { SkSwitch { label: "Composer motion", value: motion, disabled: look_busy,
                                    on_change: move |value: bool| look(Setting::ComposerMotion, &|next| next.composer_motion = Some(value)) } }
                            }
                            AppearanceSaveError { failed: feedback() == Some(Setting::ComposerMotion) }
                        }
                        if let Some(chat) = chat.filter(|_| consumers.clipboard_copy) {
                            SkRow { title: "Copy buttons",
                                end: rsx! { SkSwitch { label: "Copy buttons", value: chat.clipboard_copy, disabled: busy,
                                    on_change: move |value: bool| save(&|next| next.clipboard_copy = value) } }
                            }
                            if let Some(device) = device { DeviceSaveFeedback { app, device, setting: DeviceSetting::ClipboardCopy } }
                        }
                    }
                }
            }
            if let Some(device) = device {
                if consumers.tool_calls || consumers.thinking || consumers.codemode_calls {
                    TranscriptViews { app, device, tool_calls: consumers.tool_calls, thinking: consumers.thinking, codemode_calls: consumers.codemode_calls }
                }
            }
        }
    }
}

/// Tool calls, thinking and codemode calls over a live preview of the choice.
#[component]
fn TranscriptViews(
    app: Signal<AppState>,
    device: DeviceExperience,
    tool_calls: bool,
    thinking: bool,
    codemode_calls: bool,
) -> Element {
    use super::kit::{SkRow, SkSection, SkSeg};
    const TOOLS: [ToolCallView; 3] = [
        ToolCallView::Full,
        ToolCallView::Minimal,
        ToolCallView::Compressed,
    ];
    const THINKING: [ThinkingView; 3] = [
        ThinkingView::Compressed,
        ThinkingView::Compact,
        ThinkingView::Full,
    ];
    const CODEMODE: [CodemodeCallView; 2] = [CodemodeCallView::Tools, CodemodeCallView::Script];
    let chat = device.value().chat;
    let busy = !(device.ready)() || (device.saving)();
    let save = move |edit: &dyn Fn(&mut kanto_contracts::device_preferences::ChatPreferences)| {
        let mut next = device.value.peek().chat;
        edit(&mut next);
        device.change(app, device.value.peek().revision, Change::Chat(next));
    };
    let note = tool_calls
        .then(|| {
            crate::features::shortcuts::effective().label(
                ShortcutAction::ToggleTools,
                crate::platform::input::shortcut_platform(),
            )
        })
        .flatten()
        .map(|keys| format!("Shortcut {keys}"));
    rsx! {
        SkSection { title: "Transcript", note,
            div { class: "sk-card",
                if tool_calls {
                    SkRow { title: "Tool calls",
                        end: rsx! { SkSeg { label: "Tool calls", labels: vec!["Full", "Minimal", "Compressed"], disabled: busy,
                            selected: TOOLS.iter().position(|view| *view == chat.tool_calls),
                            on_change: move |index: usize| save(&|next| next.tool_calls = TOOLS[index]) } }
                    }
                    DeviceSaveFeedback { app, device, setting: DeviceSetting::ToolCalls }
                }
                if thinking {
                    SkRow { title: "Thinking",
                        end: rsx! { SkSeg { label: "Thinking", labels: vec!["Compressed", "Compact", "Full"], disabled: busy,
                            selected: THINKING.iter().position(|view| *view == chat.thinking),
                            on_change: move |index: usize| save(&|next| next.thinking = THINKING[index]) } }
                    }
                    DeviceSaveFeedback { app, device, setting: DeviceSetting::Thinking }
                }
                if codemode_calls {
                    SkRow { title: "Codemode calls",
                        end: rsx! { SkSeg { label: "Codemode calls", labels: vec!["Tools", "Script"], disabled: busy,
                            selected: CODEMODE.iter().position(|view| *view == chat.codemode_calls),
                            on_change: move |index: usize| save(&|next| next.codemode_calls = CODEMODE[index]) } }
                    }
                    DeviceSaveFeedback { app, device, setting: DeviceSetting::CodemodeCalls }
                }
                if tool_calls {
                    div { class: "sk-tool-preview settings-tool-preview", aria_label: "Tool calls preview", inert: "true",
                        crate::features::conversations::transcript::ToolViewPreview { app, calls: preview_calls(), script: preview_script() }
                    }
                }
            }
        }
    }
}

// Preview samples for Settings only: a read, a patch and a test run, and the script that made them.
const PREVIEW_PATH: &str = "research/pipeline.py";
const PREVIEW_BEFORE: &str = "def window(rows):\n    return rows[-7:]\n";
const PREVIEW_AFTER: &str = "def window(rows):\n    if len(rows) < 7:\n        raise ValueError(\"incomplete window\")\n    return rows[-7:]\n";
const PREVIEW_TEST: &str = "bun test v1.3.4\n\ntests/pipeline.test.ts:\n✓ keeps the last seven rows\n✓ rejects an incomplete window\n✓ keeps citations with each claim\n✓ lists both sources when they disagree\n\n 4 pass\n 0 fail\nRan 4 tests across 1 file. [182ms]";
const PREVIEW_SCRIPT: &str = "const source = await file.read(\"research/pipeline.py\");\nawait file.patch(\"research/pipeline.py\", guard(source));\nreturn (await shell.execute(\"bun test\")).summary;";

fn preview_call(
    id: &str,
    name: &str,
    presentation: ToolPresentation,
    details: &str,
    duration_ms: u64,
) -> ToolCallDisplay {
    ToolCallDisplay {
        id: id.into(),
        name: name.into(),
        title: presentation.title.clone(),
        target: presentation.target.clone(),
        presentation_json: serde_json::to_string(&ToolPresentation {
            duration_ms: Some(duration_ms),
            ..presentation
        })
        .ok(),
        arguments_json: "{}".into(),
        details: details.into(),
        success: true,
        status: ToolStatus::Succeeded,
        duration_ms: Some(duration_ms),
    }
}

fn preview_calls() -> Vec<ToolCallDisplay> {
    let at = |kind, title: &str, target: &str| ToolPresentation {
        kind,
        title: title.into(),
        target: Some(target.into()),
        ..Default::default()
    };
    vec![
        preview_call(
            "preview:js:1",
            "file_read",
            at(ToolPresentationKind::Read, "Read", PREVIEW_PATH),
            PREVIEW_BEFORE,
            100,
        ),
        preview_call(
            "preview:js:2",
            "file_patch",
            ToolPresentation {
                before: Some(PREVIEW_BEFORE.into()),
                after: Some(PREVIEW_AFTER.into()),
                ..at(ToolPresentationKind::Edit, "Edit", PREVIEW_PATH)
            },
            "",
            200,
        ),
        preview_call(
            "preview:js:3",
            "command_run",
            at(ToolPresentationKind::Command, "Run", "bun test"),
            PREVIEW_TEST,
            1400,
        ),
    ]
}

fn preview_script() -> ToolCallDisplay {
    let audit = serde_json::json!({
        "version": 1,
        "code": PREVIEW_SCRIPT,
        "model": { "text": "4 pass, 0 fail", "host_calls": 3, "failed_calls": 0 },
        "calls": [],
    });
    preview_call(
        "preview",
        "exec",
        ToolPresentation {
            kind: ToolPresentationKind::Command,
            title: "Run code".into(),
            target: PREVIEW_SCRIPT.lines().next().map(str::to_owned),
            ..Default::default()
        },
        &audit.to_string(),
        1800,
    )
}
