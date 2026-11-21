use super::{
    input,
    state::{TerminalScope, TerminalStore},
    transport::Calls,
};
use dioxus::prelude::*;
use kanto_client::terminal::execute;
use kanto_contracts::projects::terminal::*;
use kanto_frontend_shared::terminal::encode_key;
use std::{rc::Rc, time::Duration};

#[derive(Clone, PartialEq)]
struct ViewBinding {
    scope: TerminalScope,
    active: bool,
}
#[cfg(all(
    test,
    target_os = "linux",
    not(target_arch = "wasm32"),
    not(feature = "device-store"),
    any(feature = "server", not(feature = "desktop-client"))
))]
mod paired_tests;

#[component]
pub(crate) fn TerminalPane(
    app: Signal<crate::models::AppState>,
    scope: TerminalScope,
    mut store: Signal<TerminalStore>,
    #[props(default = true)] active: bool,
    #[props(default)] phone: bool,
    #[props(default)] phone_controls: bool,
    #[props(default)] desktop: bool,
) -> Element {
    let verified = crate::features::workspace::use_verified_source(
        app,
        active && scope.matches_app(&app.read()),
    );
    let exposed = verified.is_some() && scope.matches_app(&app.read());
    let owner = use_hook(|| Rc::new(()));
    let mut binding = use_signal(|| ViewBinding {
        scope: scope.clone(),
        active,
    });
    let effect_scope = scope.clone();
    let effect_owner = owner.clone();
    use_effect(use_reactive!(|effect_scope, active| {
        binding.set(ViewBinding {
            scope: effect_scope.clone(),
            active,
        });
        if active {
            store.write().activate(&effect_scope, effect_owner.clone());
        } else if store.peek().current(&effect_scope, &effect_owner) {
            store.write().owner = None;
        }
    }));
    let mut host = use_signal(|| None::<Rc<MountedData>>);
    let mut measure = use_signal(|| None::<Rc<MountedData>>);
    let mut sink = use_signal(|| None::<Rc<MountedData>>);
    // The first start asks once, in a small dialog. The answer holds for this terminal.
    let mut confirm = use_signal(|| false);
    let driver_owner = owner.clone();
    // The engine picks each call; this loop sends it through the authority gate and hands the reply
    // back. Captured endpoint is NEVER replaced inside a request.
    let _driver = use_future(move || {
        let driver_owner = driver_owner.clone();
        async move {
            loop {
                futures_timer::Delay::new(Duration::from_millis(100)).await;
                let captured = binding.peek().clone();
                if !captured.active || !store.peek().current(&captured.scope, &driver_owner) {
                    continue;
                }
                // Capture before renderer/network waits; never resolve today's endpoint after an
                // await or replace the original session.
                let source = crate::features::run_view::capture(app);
                if source.identity() != Some(&captured.scope.binding)
                    || !captured.scope.matches_app(&app.peek())
                {
                    continue;
                }
                let reset_capture = {
                    let mut retained = store.write();
                    let model = retained.model_mut(&captured.scope);
                    if (model.capture_reset || model.capture_text.len() > 32 * 1024)
                        && !model.composing
                        && model.settled()
                        && (model.capture_reset
                            || crate::platform::clock::now_nanos()
                                .saturating_sub(model.last_input_at)
                                > 1_000_000_000)
                    {
                        // A changed controlled value MUST reach the renderer
                        // before another native input event can use its baseline.
                        model.capture_reset = true;
                        model.capture_text.clear();
                        true
                    } else {
                        false
                    }
                };
                if reset_capture {
                    crate::platform::frame::next().await;
                    crate::platform::frame::next().await;
                    // The signal's borrow ends here, so nothing is held across the await.
                    let target = sink.peek().clone();
                    if let Some(element) = target {
                        let _ = element.get_client_rect().await;
                    }
                    if !source.current()
                        || *binding.peek() != captured
                        || !store.peek().current(&captured.scope, &driver_owner)
                    {
                        continue;
                    }
                    store.write().model_mut(&captured.scope).capture_reset = false;
                }
                // Real renderer geometry yields the PTY dimensions; no guessed
                // character widths. Measurement callbacks are scope/epoch gated.
                let elements = (host.peek().clone(), measure.peek().clone());
                if let (Some(host), Some(measure)) = elements {
                    if let (Ok(rect), Ok(cell)) = (
                        host.get_client_rect().await,
                        measure.get_client_rect().await,
                    ) {
                        if !source.current()
                            || *binding.peek() != captured
                            || !store.peek().current(&captured.scope, &driver_owner)
                        {
                            continue;
                        }
                        if cell.size.width > 0.0
                            && cell.size.height > 0.0
                            && rect.size.width > 0.0
                            && rect.size.height > 0.0
                        {
                            let dimensions = TerminalSize {
                                rows: (rect.size.height / cell.size.height)
                                    .floor()
                                    .clamp(2.0, MAX_ROWS as f64)
                                    as u16,
                                cols: (rect.size.width / cell.size.width)
                                    .floor()
                                    .clamp(2.0, MAX_COLS as f64)
                                    as u16,
                            };
                            store.write().model_mut(&captured.scope).grid = Some(dimensions);
                        }
                    }
                }
                // A retired root may only read or stop; the session holds anything else.
                let retired = !source.root_current();
                let request = store
                    .write()
                    .model_mut(&captured.scope)
                    .next_request(retired);
                let Some(request) = request else {
                    continue;
                };
                let reply = execute(
                    &Calls {
                        source: &source,
                        scope: &captured.scope,
                    },
                    request,
                )
                .await;
                store.write().model_mut(&captured.scope).finish(reply);
            }
        }
    });
    let current = store.read();
    let model = current.model(&scope);
    let shown = model.filter(|_| exposed);
    let snapshot = shown.and_then(|m| m.session.snapshot().cloned());
    let screen = snapshot.as_ref().and_then(|s| s.screen.clone());
    let error = shown.and_then(|m| m.error.clone());
    let retry_pending = shown.is_some_and(|m| m.session.pending().is_some());
    let text = shown.map(|m| m.capture_text.clone()).unwrap_or_default();
    let acknowledgement = model.is_some_and(|m| m.acknowledgement);
    let in_flight = model.is_some_and(|m| m.in_flight);
    let capture_reset = model.is_some_and(|m| m.capture_reset);
    let scrollback = model.map(|m| m.session.scrollback()).unwrap_or_default();
    let call_waiting = model.is_some_and(|m| m.session.pending().is_some());
    let unavailable = model.is_some_and(|m| m.session.unavailable());
    drop(current);
    let running = snapshot
        .as_ref()
        .is_some_and(|s| s.status.phase == TerminalPhase::Running);
    let starting = snapshot
        .as_ref()
        .is_some_and(|s| s.status.phase == TerminalPhase::Starting);
    let closed = snapshot
        .as_ref()
        .is_some_and(|s| s.status.cleanup_confirmed);
    let restartable = snapshot.is_none() || closed;
    let live = active && exposed && store.peek().current(&scope, &owner);
    let start_scope = scope.clone();
    let confirm_scope = scope.clone();
    let stop_scope = scope.clone();
    let retry_scope = scope.clone();
    let unavailable_scope = scope.clone();
    let history_scope = scope.clone();
    let latest_scope = scope.clone();
    let input_scope = scope.clone();
    let key_scope = scope.clone();
    let compose_start_scope = scope.clone();
    let compose_end_scope = scope.clone();
    let paste_scope = scope.clone();
    let key_owner = owner.clone();
    let input_owner = owner.clone();
    let composition_owner = owner.clone();
    let focus_scope = scope.clone();
    let focus_owner = owner.clone();
    let status = if exposed {
        snapshot
            .as_ref()
            .map(|_| String::new())
            .unwrap_or_else(|| "Start a terminal for this chat.".into())
    } else {
        "Sign in again to use this terminal.".into()
    };
    let terminal_status = snapshot.as_ref().and_then(|s| status_text(&s.status));
    let geometry = screen
        .as_ref()
        .map(|s| {
            format!(
                "--terminal-cursor-row:{};--terminal-cursor-col:{};",
                s.cursor_row, s.cursor_col
            )
        })
        .unwrap_or_default();
    rsx! {
        style { {include_str!("style.css")} }
        section { class: "kanto-terminal", aria_label: "Project host terminal", hidden: !active, inert: (!live).then_some("true"),
            if !exposed { p { role: "status", "Terminal output is hidden until you sign in again." } }
            if running || starting {
                details { class: "kanto-terminal-controls", open: !desktop, hidden: phone && !phone_controls,
                summary { hidden: !desktop, aria_label: "Terminal controls", title: "Terminal controls", "⋯" }
                div { class: "kanto-terminal-tools",
                button { disabled: !live || !(running || starting), onclick: move |_| { store.write().stop(&stop_scope); }, "Stop" }
                button { disabled: !live || screen.is_none(), onclick: move |_| {
                    if !active || store.peek().binding.as_ref() != Some(&history_scope) { return; }
                    let mut state = store.write(); let model = state.model_mut(&history_scope);
                    let rows = (model.session.scrollback() + 10).min(SCROLLBACK_ROWS);
                    model.session.set_scrollback(rows);
                }, "Earlier" }
                button { disabled: !live || scrollback == 0, onclick: move |_| { if active && store.peek().binding.as_ref() == Some(&latest_scope) { store.write().model_mut(&latest_scope).session.set_scrollback(0); } }, "Live" }
                }
                }
            }
            if restartable && !unavailable {
                div { class: "kanto-terminal-start",
                    if !status.is_empty() { p { role: "status", "{status}" } }
                    button { class: "kanto-button", r#type: "button", disabled: !live || in_flight || call_waiting, onclick: move |_| {
                        if !active || store.peek().binding.as_ref() != Some(&start_scope) { return; }
                        if acknowledgement { store.write().start(&start_scope); } else { confirm.set(true); }
                    }, "Start" }
                }
            }
            if confirm() {
                div { class: "kanto-terminal-confirm", role: "dialog", aria_modal: "true", aria_label: "Start the terminal",
                    p { "A shell started here has full access to this computer: its files, network and programs. Only admins can start it." }
                    div { class: "kanto-terminal-confirm-actions",
                        button { class: "kanto-button", r#type: "button", onclick: move |_| confirm.set(false), "Cancel" }
                        button { class: "kanto-button", r#type: "button", disabled: !live || in_flight || call_waiting, onclick: move |_| {
                            if !active || store.peek().binding.as_ref() != Some(&confirm_scope) { return; }
                            store.write().model_mut(&confirm_scope).acknowledgement = true;
                            store.write().start(&confirm_scope);
                            confirm.set(false);
                        }, "Start terminal" }
                    }
                }
            }
            {
                #[cfg(target_arch = "wasm32")]
                let action = rsx! { if desktop && !phone && live && screen.is_some() {
                    crate::features::shortcuts::selection::DomSelection { app, source: crate::features::shortcuts::selection::Source::Terminal }
                } };
                #[cfg(not(target_arch = "wasm32"))]
                let action = VNode::empty();
                action
            }
            div { class: "kanto-terminal-grid", style: "{geometry}",
                "data-terminal-selection": (cfg!(target_arch = "wasm32") && desktop && !phone && live).then_some("true"),
                tabindex: (cfg!(target_arch = "wasm32") && desktop && !phone && live).then_some("-1"),
                onmounted: move |event| host.set(Some(event.data())),
                onclick: move |_| {
                    if !active || !store.peek().current(&focus_scope, &focus_owner) { return; }
                    #[cfg(target_arch = "wasm32")]
                    if desktop && !phone && crate::features::shortcuts::selection::terminal_selected() { return; }
                    let captured = binding.peek().clone();
                    if let Some(element) = sink.peek().clone() { spawn(async move {
                        if *binding.peek() == captured && captured.active { let _ = element.set_focus(true).await; }
                    }); }
                },
                span { class: "kanto-terminal-measure", aria_hidden: "true", onmounted: move |event| measure.set(Some(event.data())), "M" }
                if let Some(screen) = &screen {
                    for (row_number, row) in screen.rows.iter().enumerate() {
                        div { key: "terminal-row-{row_number}", class: "kanto-terminal-row",
                            for (col, cell) in row.cells.iter().enumerate().filter(|(_, c)| !c.continuation) {
                                span { key: "terminal-cell-{col}", class: if screen.cursor_visible && screen.cursor_row as usize == row_number && screen.cursor_col as usize == col { "kanto-terminal-cell cursor" } else { "kanto-terminal-cell" },
                                    style: "{cell_style(cell)}", if cell.text.is_empty() { " " } else { "{cell.text}" }
                                }
                            }
                        }
                    }
                }
                textarea { class: "kanto-terminal-input", aria_label: "Terminal input (full host access)", value: "{text}",
                    disabled: !live || !running || scrollback != 0 || capture_reset, spellcheck: "false", autocomplete: "off", autocapitalize: "off", maxlength: 65536,
                    onmounted: move |event| sink.set(Some(event.data())),
                    onpaste: move |_| { if active && store.peek().binding.as_ref() == Some(&paste_scope) { store.write().model_mut(&paste_scope).paste_next = true; } },
                    oncompositionstart: move |_| { if active && store.peek().binding.as_ref() == Some(&compose_start_scope) {
                        let mut state = store.write(); let model = state.model_mut(&compose_start_scope);
                        model.composing = true; model.capture_base = model.capture_text.clone();
                    } },
                    oncompositionend: move |event: CompositionEvent| {
                        if !active || !store.peek().current(&compose_end_scope, &composition_owner) { return; }
                        let text = event.data().data();
                        {
                            let mut state = store.write(); let model = state.model_mut(&compose_end_scope);
                            model.composing = false; model.capture_text = format!("{}{text}", model.capture_base);
                        }
                        if !text.is_empty() { store.write().input(&compose_end_scope, text, false); }
                    },
                    oninput: move |event: FormEvent| {
                        if !active || !store.peek().current(&input_scope, &input_owner) { return; }
                        let value = event.value();
                        let typed = {
                            let mut state = store.write(); let model = state.model_mut(&input_scope);
                            if model.capture_reset { return; }
                            if model.composing { model.capture_text = value; return; }
                            let text = input::scratch_delta(&model.capture_text, &value);
                            let paste = std::mem::take(&mut model.paste_next);
                            model.capture_text = value;
                            (!text.is_empty()).then_some((text, paste))
                        };
                        if let Some((text, paste)) = typed { store.write().input(&input_scope, text, paste); }
                    },
                    onkeydown: move |event: KeyboardEvent| {
                        if !active || !store.peek().current(&key_scope, &key_owner) || event.is_composing() || store.peek().model(&key_scope).is_some_and(|m| m.composing || m.capture_reset) { return; }
                        let modifiers = event.modifiers();
                        let alt_graph = modifiers.contains(Modifiers::ALT_GRAPH);
                        let ctrl = modifiers.contains(Modifiers::CONTROL) && !alt_graph; let meta = modifiers.contains(Modifiers::META);
                        let alt = modifiers.contains(Modifiers::ALT) && !alt_graph; let shift = modifiers.contains(Modifiers::SHIFT);
                        // Native 16 customizable app shortcuts retain precedence.
                        let run_active = try_consume_context::<Signal<crate::models::AppState>>().is_some_and(|app| {
                            let state = app.peek(); state.chat.pending_run_chat_id == Some(state.chat.selected_chat as i64)
                        });
                        let application = crate::features::shortcuts::effective().resolve(crate::platform::input::shortcut_platform(),
                            kanto_frontend_shared::commands::shortcuts::ShortcutContext { editable: true, surface_open: crate::primitives::focus::modal_open(), run_active },
                            &event.key().to_string(), ctrl, meta, alt, shift);
                        if application.is_some() || meta || (ctrl && shift) || (ctrl && event.key().to_string().eq_ignore_ascii_case("v")) { return; }
                        let modes = store.peek().model(&key_scope).and_then(|m| m.session.snapshot()).and_then(|s| s.screen.as_ref()).map(|s| s.modes).unwrap_or_default();
                        let typed = input::terminal_key(&event.key().to_string(), &event.code().to_string(), ctrl, alt, shift, modes)
                            .and_then(|key| encode_key(key, modes))
                            .or_else(|| if !ctrl && !alt { match event.key() { Key::Character(text) => Some(text), _ => None } } else { None });
                        if let Some(text) = typed {
                            event.prevent_default(); event.stop_propagation();
                            // Keys bypass the native scratch receiver. Its old text no longer
                            // describes the shell cursor or command, even for a plain character.
                            {
                                let mut state = store.write();
                                let model = state.model_mut(&key_scope);
                                model.capture_reset |= !model.capture_text.is_empty();
                            }
                            store.write().input(&key_scope, text, false);
                        }
                    }
                }
            }
            if phone {
                div { class: "phone-terminal-keys", aria_label: "Terminal keys",
                    for (label, key, ctrl) in [("Esc", "Escape", false), ("Tab", "Tab", false), ("Ctrl C", "c", true), ("Ctrl D", "d", true), ("↑", "ArrowUp", false), ("↓", "ArrowDown", false)] {
                        { let scope = scope.clone(); let owner = owner.clone(); rsx! {
                            button { key: "{label}", r#type: "button", disabled: !live || !running || scrollback != 0 || capture_reset,
                                onpointerdown: move |event: PointerEvent| event.prevent_default(),
                                onclick: move |_| {
                                    if !active || !store.peek().current(&scope, &owner) || store.peek().model(&scope).is_some_and(|m| m.composing || m.capture_reset) { return; }
                                    let modes = store.peek().model(&scope).and_then(|m| m.session.snapshot()).and_then(|s| s.screen.as_ref()).map(|s| s.modes).unwrap_or_default();
                                    if let Some(text) = input::terminal_key(key, "", ctrl, false, false, modes).and_then(|key| encode_key(key, modes)) {
                                        let mut retained = store.write();
                                        let model = retained.model_mut(&scope);
                                        model.capture_reset |= !model.capture_text.is_empty();
                                        retained.input(&scope, text, false);
                                    }
                                }, "{label}"
                            }
                        } }
                    }
                }
            }
            if unavailable {
                div { class: "kanto-terminal-error", role: "alert",
                    "The terminal could not be read. Pending work was retained."
                    button { r#type: "button", disabled: !live || in_flight, onclick: move |_| {
                        if !active || store.peek().binding.as_ref() != Some(&unavailable_scope) { return; }
                        store.write().retry(&unavailable_scope);
                    }, "Retry" }
                }
            } else if let Some(error) = error {
                div { class: "kanto-terminal-error", role: "alert", "{error}"
                    if retry_pending {
                        button { disabled: !live || in_flight, onclick: move |_| {
                            if !active || store.peek().binding.as_ref() != Some(&retry_scope) { return; }
                            store.write().retry(&retry_scope);
                        }, "Retry same operation" }
                    }
                }
            }
            if let Some(status) = terminal_status {
                div { class: "kanto-terminal-status", role: "status", "{status}" }
            }
        }
    }
}
/// Only settled phases have a label; backend details never belong on screen.
fn status_text(status: &TerminalStatus) -> Option<String> {
    let label = match status.phase {
        TerminalPhase::Exited => {
            return Some(match status.exit_code {
                Some(code) => format!("Exited · exit {code}"),
                None => "Exited".into(),
            });
        }
        TerminalPhase::Closed => "Stopped",
        TerminalPhase::Failed => "Failed",
        TerminalPhase::OutputLimit => "Output limit reached",
        TerminalPhase::TimedOut => "Session deadline reached",
        TerminalPhase::Revoked => "Authority revoked",
        TerminalPhase::Starting
        | TerminalPhase::Running
        | TerminalPhase::Closing
        | TerminalPhase::Eof => {
            return None;
        }
    };
    Some(label.into())
}
fn color(value: TerminalColor, foreground: bool) -> String {
    match value {
        TerminalColor::Default => if foreground {
            "var(--kanto-text-primary)"
        } else {
            "var(--kanto-canvas)"
        }
        .into(),
        TerminalColor::Rgb { r, g, b } => format!("rgb({r},{g},{b})"),
        TerminalColor::Indexed { index } => {
            const ANSI: [&str; 16] = [
                "#000000", "#cd0000", "#00cd00", "#cdcd00", "#0000ee", "#cd00cd", "#00cdcd",
                "#e5e5e5", "#7f7f7f", "#ff0000", "#00ff00", "#ffff00", "#5c5cff", "#ff00ff",
                "#00ffff", "#ffffff",
            ];
            if index < 16 {
                return ANSI[index as usize].into();
            }
            if index >= 232 {
                let v = 8 + (index as u16 - 232) * 10;
                return format!("rgb({v},{v},{v})");
            }
            let value = index - 16;
            let component = |v: u8| if v == 0 { 0 } else { 55 + v as u16 * 40 };
            format!(
                "rgb({},{},{})",
                component(value / 36),
                component((value / 6) % 6),
                component(value % 6)
            )
        }
    }
}
fn cell_style(cell: &TerminalCell) -> String {
    let foreground = color(cell.foreground, true);
    let background = color(cell.background, false);
    let (fg, bg) = if cell.inverse {
        (background, foreground)
    } else {
        (foreground, background)
    };
    format!("width:{}ch;color:{};background:{};font-weight:{};font-style:{};text-decoration:{};opacity:{};", if cell.wide { 2 } else { 1 }, fg, bg,
        if cell.bold { "700" } else { "400" }, if cell.italic { "italic" } else { "normal" }, if cell.underline { "underline" } else { "none" }, if cell.dim { "0.6" } else { "1" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(phase: TerminalPhase, exit_code: Option<u32>) -> TerminalStatus {
        TerminalStatus {
            phase,
            exit_code,
            signal: Some("SIGTERM".into()),
            cleanup_confirmed: true,
            output_bytes: 0,
            detail: Some("PTY EOF observed; shell exit is not yet known.".into()),
        }
    }

    #[test]
    fn terminal_active_and_unknown_exit_phases_show_nothing() {
        for phase in [
            TerminalPhase::Starting,
            TerminalPhase::Running,
            TerminalPhase::Closing,
            TerminalPhase::Eof,
        ] {
            assert_eq!(status_text(&status(phase, None)), None);
        }
    }

    #[test]
    fn terminal_exited_shows_the_known_exit_code() {
        assert_eq!(
            status_text(&status(TerminalPhase::Exited, Some(2))).as_deref(),
            Some("Exited · exit 2")
        );
    }

    #[test]
    fn terminal_ended_phases_show_labels_not_backend_details() {
        for (phase, label) in [
            (TerminalPhase::Exited, "Exited"),
            (TerminalPhase::Closed, "Stopped"),
            (TerminalPhase::Failed, "Failed"),
            (TerminalPhase::OutputLimit, "Output limit reached"),
            (TerminalPhase::TimedOut, "Session deadline reached"),
            (TerminalPhase::Revoked, "Authority revoked"),
        ] {
            assert_eq!(status_text(&status(phase, None)).as_deref(), Some(label));
        }
    }
}
