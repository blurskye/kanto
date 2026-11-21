//! Test-only real WebView interactions. No daemon, credentials, or provider calls.
use crate::{
    components::shared::command_picker::{CommandPicker, ShortcutListener},
    models::{AppState, CommandSurface},
    primitives::{controls::*, focus},
};
use dioxus::prelude::*;
use kanto_frontend_shared::commands::shortcuts::ShortcutAction;

pub(crate) fn run() {
    dioxus::LaunchBuilder::desktop()
        .with_cfg(
            dioxus_desktop::Config::new()
                .with_window(
                    dioxus_desktop::WindowBuilder::new()
                        .with_title("Kanto focus fixture")
                        .with_inner_size(dioxus_desktop::LogicalSize::new(960.0, 720.0)),
                )
                .with_menu(None)
                .with_navigation_handler(|_| false),
        )
        .launch(if std::env::var_os("KANTO_FOCUS_BASELINE").is_some() {
            Baseline
        } else {
            Fixture
        });
}
#[component]
fn Fixture() -> Element {
    let focus = focus::provide();
    let mut app = use_signal(AppState::default);
    let mut draft = use_signal(String::new);
    let mut focused = use_signal(String::new);
    let mut actions = use_signal(|| 0_u32);
    let mut modal = use_signal(|| false);
    let mut nested = use_signal(|| false);
    let observer = use_callback(move |name| focused.set(name));
    use_hook(|| focus.observe(observer));
    let on_action = use_callback(move |action| {
        actions += 1;
        if action == ShortcutAction::CommandPalette {
            focus::current().remember();
            app.write().ui.command_surface = Some(CommandSurface::Palette);
        } else if action == ShortcutAction::FocusComposer {
            focus::request("Message Kanto Bot");
        }
    });
    use_effect(move || {
        let snapshot = serde_json::json!({"focus":focused(), "actions":actions(), "draft_length":draft().len(), "palette":app.read().ui.command_surface.is_some(), "modal":modal(), "nested":nested()});
        if let Ok(path) = std::env::var("KANTO_FOCUS_FIXTURE_STATE") {
            let path = std::path::PathBuf::from(path);
            let temporary = path.with_extension("pending");
            std::fs::write(&temporary, snapshot.to_string()).unwrap();
            std::fs::rename(temporary, path).unwrap();
        }
    });
    let pointer = focus.clone();
    let initial = focus.clone();
    rsx! {
        FixtureStyles {}
        Div { id:"kanto-focus-root", tabindex:"-1", style:"height:100%;width:100%",
            onmounted:move |_:MountedEvent| initial.initial_focus(),
            onmousedown:move |_:MouseEvent| pointer.invalidate(),
            onkeydown:move |event:KeyboardEvent| focus.dispatch(event),
            Div { id:"fixture-background",
                h1 { "Rust focus fixture" }
                Textarea { id:"editor", aria_label:"Message Kanto Bot", value:draft(), oninput:move |event:FormEvent|draft.set(event.value()), placeholder:"Editable field: Ctrl+K must not open commands" }
                Input { id:"password", aria_label:"Synthetic password", r#type:"password" }
                Select { id:"select", option { "Choice A" } option { "Choice B" } }
                Button { id:"commands-trigger", onclick:move |_| { focus::current().remember(); app.write().ui.command_surface=Some(CommandSurface::Palette); }, "Open commands" }
                Button { id:"dialog-trigger", onclick:move |_|modal.set(true), "Open test dialog" }
                Button { id:"composer-target", onclick:move |_|focus::request("Message Kanto Bot"), "Focus composer" }
                output { "Focused: {focused} · actions: {actions}" }
            }
            if modal() {
                Div { role:"dialog", aria_modal:"true", aria_label:"Test dialog", style:"position:fixed;left:80px;top:60px;padding:24px;background:#333;display:grid;gap:12px;width:500px",
                    onkeydown:move |event:KeyboardEvent| if event.key()==Key::Escape { event.prevent_default(); event.stop_propagation(); if nested(){nested.set(false)}else{modal.set(false)} },
                    Input { id:"dialog-first", aria_label:"First field", value:"First", autofocus:true }
                    Button { id:"dialog-disabled", disabled:true, "Disabled" }
                    Button { id:"dialog-hidden", style:"display:none", "Hidden" }
                    Button { id:"nested-trigger", onclick:move |_|nested.set(true), "Open nested" }
                    Button { id:"dialog-last", onclick:move |_|modal.set(false), "Close dialog" }
                    if nested() {
                        Div { role:"alertdialog", aria_modal:"true", aria_label:"Nested dialog", style:"position:absolute;inset:20px;background:#444;padding:24px",
                            Button { id:"inner", onclick:move |_|nested.set(false), "Close nested" }
                        }
                    }
                }
            }
            ShortcutListener { app, on_action }
            CommandPicker { app, on_action }
        }
    }
}

#[component]
fn FixtureStyles() -> Element {
    let css = format!("{} :root{{ {} }} #fixture-background{{padding:32px;display:grid;gap:16px;max-width:600px}} #fixture-background input,#fixture-background textarea,#fixture-background select,#fixture-background button{{padding:10px;border:1px solid #777}}", include_str!("../assets/tailwind.css"), include_str!("features/appearance/dark.css"));
    rsx! { style { dangerous_inner_html: css } }
}

/// Diagnostic baseline: raw Dioxus elements, no focus registry or control wrappers.
#[component]
fn Baseline() -> Element {
    let mut draft = use_signal(String::new);
    let mut focused = use_signal(String::new);
    use_effect(move || {
        let snapshot = serde_json::json!({"focus": focused(), "actions": 0, "draft_length": draft().len(), "palette": false, "modal": false, "nested": false});
        if let Ok(path) = std::env::var("KANTO_FOCUS_FIXTURE_STATE") {
            let path = std::path::PathBuf::from(path);
            let temporary = path.with_extension("pending");
            std::fs::write(&temporary, snapshot.to_string()).unwrap();
            std::fs::rename(temporary, path).unwrap();
        }
    });
    // A/B diagnosis only. Omitting value cannot implement application resets
    // or draft restoration and is deliberately not used by production controls.
    let attributes = if std::env::var_os("KANTO_FOCUS_UNCONTROLLED").is_some() {
        Vec::new()
    } else {
        vec![Attribute::new("value", draft(), None, true)]
    };
    rsx! {
        div {
            tabindex: "-1",
            onmounted: move |event: MountedEvent| async move { let _ = event.set_focus(true).await; },
            onfocus: move |_| focused.set("kanto-focus-root".into()),
            textarea {
                oninput: move |event: FormEvent| draft.set(event.value()),
                onfocus: move |event: FocusEvent| { event.stop_propagation(); focused.set("editor".into()); },
                ..attributes,
            }
        }
    }
}
