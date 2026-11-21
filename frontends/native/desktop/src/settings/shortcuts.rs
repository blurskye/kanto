//! Device-local binding editor; validation and dispatch share the web's binding map.
use super::{
    layout::{
        card, icon_button, note, row, row_text, section_title, shortcut_feedback, ShortcutFeedback,
    },
    prefs,
};
use crate::{
    composer::input::{InputEvent, TextInput},
    dropdown,
    theme::{px, Theme},
};
use gpui::{
    anchored, div, point, prelude::*, AnchoredPositionMode, AnyElement, Bounds, ClickEvent,
    Context, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton, Pixels, Render, Window,
};
use kanto_client::shortcut_bindings::{
    available_while_typing, editable, Bindings, Chord, Resolution, ShortcutSequence, MAX_BINDINGS,
};
use kanto_frontend_shared::commands::shortcuts::{
    shortcut_spec, EffectiveBinding, ShortcutAction, ShortcutContext, ShortcutPlatform, SHORTCUTS,
};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{OnceLock, RwLock},
};

const SAVE_FAILURE: &str = "Couldn't save the shortcut. Try again.";
const PLATFORM: ShortcutPlatform = ShortcutPlatform::WindowsLinux;
static BINDINGS: OnceLock<RwLock<Result<Bindings, String>>> = OnceLock::new();
fn store() -> &'static RwLock<Result<Bindings, String>> {
    BINDINGS.get_or_init(|| {
        RwLock::new((|| {
            let path = prefs::file()
                .ok_or("Couldn't locate device shortcuts.")?
                .with_file_name("desktop-shortcuts.json");
            match std::fs::read_to_string(path) {
                Ok(raw) => Bindings::parse(&raw, PLATFORM),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    Ok(Bindings::default())
                }
                Err(error) => Err(format!("Couldn't load device shortcuts: {error}")),
            }
        })())
    })
}
pub(super) fn bindings() -> Result<Bindings, String> {
    store().read().unwrap().clone()
}
pub(super) fn save(next: Bindings) -> Result<(), String> {
    next.validate(PLATFORM)?;
    let path = prefs::file()
        .ok_or("Couldn't locate device shortcuts.")?
        .with_file_name("desktop-shortcuts.json");
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let raw = serde_json::to_vec(&next).map_err(|e| e.to_string())?;
    let temporary = path.with_extension("json.tmp");
    std::fs::write(&temporary, raw)
        .and_then(|_| std::fs::rename(&temporary, path))
        .map_err(|e| format!("Couldn't save device shortcuts: {e}"))?;
    *store().write().unwrap() = Ok(next);
    Ok(())
}
pub(crate) fn resolve_sequence(
    sequence: &mut ShortcutSequence,
    event: &KeyDownEvent,
    context: ShortcutContext,
) -> Resolution {
    let map = bindings().unwrap_or_default();
    resolve_with(&map, sequence, event, context)
}

fn resolve_with(
    map: &Bindings,
    sequence: &mut ShortcutSequence,
    event: &KeyDownEvent,
    context: ShortcutContext,
) -> Resolution {
    use ShortcutAction::*;
    let stroke = &event.keystroke;
    let m = stroke.modifiers;
    let key = match (stroke.key.as_str(), m.shift) {
        (";", true) => ":".into(),
        ("/", true) => "?".into(),
        ("g", true) => "G".into(),
        _ => key_name(&stroke.key),
    };
    // GPUI's physical key names are used for chords; printable shifted keys
    // are used only for the second key of a Leader sequence.
    let physical = key_name(&stroke.key);
    let event_key = if m.control || m.alt || m.platform {
        &physical
    } else {
        &key
    };
    let chord = EffectiveBinding {
        key: event_key,
        control: m.control,
        meta: m.platform,
        alt: m.alt,
        shift: m.shift,
    };
    let available =
        |action| action == Leader || crate::navigation::Command::from_shortcut(action).is_some();
    // Workspace cancels on changes to the actual GPUI focus handle.
    let context = if map
        .resolve(
            PLATFORM,
            ShortcutContext::default(),
            &physical,
            m.control,
            m.platform,
            m.alt,
            m.shift,
        )
        .is_some_and(|action| {
            matches!(
                action,
                SelectModel | SelectMainAgent | SelectThinking | ToggleReasoning
            )
        }) {
        ShortcutContext {
            editable: false,
            ..context
        }
    } else {
        context
    };
    sequence.resolve(map, PLATFORM, context, 0, chord, available)
}

pub(crate) fn resolve(event: &KeyDownEvent, context: ShortcutContext) -> Resolution {
    resolve_sequence(&mut ShortcutSequence::default(), event, context)
}

fn key_name(key: &str) -> String {
    match key {
        "escape" => "Escape",
        "space" => " ",
        "control" => "Control",
        "alt" => "Alt",
        "shift" => "Shift",
        "meta" | "super" => "Meta",
        "enter" => "Enter",
        "backspace" => "Backspace",
        "delete" => "Delete",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        _ => {
            return if key.starts_with('f') && key[1..].parse::<u8>().is_ok() {
                key.to_uppercase()
            } else {
                key.to_lowercase()
            }
        }
    }
    .into()
}
struct Editor {
    action: ShortcutAction,
    index: Option<usize>,
    candidate: Option<Chord>,
    adding: bool,
    commands_open: bool,
    picked: bool,
    draft: Vec<Chord>,
    original: Vec<Chord>,
}
pub struct ShortcutsPage {
    search: Entity<TextInput>,
    command_search: Entity<TextInput>,
    command_trigger: FocusHandle,
    command_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    command_highlight: usize,
    command_focus_pending: bool,
    command_turn: crate::motion::Transition,
    editor: Option<Editor>,
    resetting: bool,
    error: Option<String>,
    recorder: FocusHandle,
    focus_pending: bool,
    saving: bool,
}
impl ShortcutsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new(cx, "Search keybindings", false, false));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        let command_search = cx.new(|cx| TextInput::new(cx, "Search command…", false, false));
        cx.subscribe(&command_search, |this, _, event: &InputEvent, cx| {
            let map = bindings().unwrap_or_default();
            let options = command_options(&map, this.command_search.read(cx).text());
            match event {
                InputEvent::Changed => this.command_highlight = 0,
                InputEvent::Up => this.command_highlight = this.command_highlight.saturating_sub(1),
                InputEvent::Down => {
                    this.command_highlight =
                        (this.command_highlight + 1).min(options.len().saturating_sub(1))
                }
                InputEvent::Submit => {
                    if let Some(action) = options.get(this.command_highlight) {
                        this.pick_command(*action, cx);
                    }
                }
            }
            cx.notify();
        })
        .detach();
        Self {
            search,
            command_search,
            command_trigger: cx.focus_handle(),
            command_bounds: Rc::new(Cell::new(None)),
            command_highlight: 0,
            command_focus_pending: false,
            command_turn: crate::motion::Transition::new(0., crate::motion::FAST),
            editor: None,
            resetting: false,
            error: bindings().err(),
            recorder: cx.focus_handle(),
            focus_pending: false,
            saving: false,
        }
    }
    fn open(&mut self, action: ShortcutAction, adding: bool, cx: &mut Context<Self>) {
        let draft = bindings()
            .map(|b| b.chords(action, PLATFORM))
            .unwrap_or_default();
        self.editor = Some(Editor {
            action,
            index: if adding || draft.is_empty() {
                None
            } else {
                Some(0)
            },
            candidate: None,
            adding,
            commands_open: false,
            picked: !adding,
            original: draft.clone(),
            draft,
        });
        self.error = None;
        self.focus_pending = true;
        cx.notify();
    }
    pub(super) fn dismiss_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.editor.is_some() || self.resetting;
        if self.editor.as_ref().is_some_and(|e| e.commands_open) {
            self.close_commands(cx);
        } else if open {
            self.close(cx);
        }
        open
    }
    fn open_commands(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.editor {
            editor.commands_open = true;
        }
        self.command_search
            .update(cx, |input, cx| input.set_text("", cx));
        self.command_highlight = 0;
        self.focus_pending = false;
        self.command_focus_pending = true;
        cx.notify();
    }
    fn close_commands(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.editor {
            editor.commands_open = false;
        }
        self.command_focus_pending = true;
        cx.notify();
    }
    fn pick_command(&mut self, action: ShortcutAction, cx: &mut Context<Self>) {
        self.open(action, true, cx);
        if let Some(editor) = &mut self.editor {
            editor.picked = true;
        }
    }
    fn close(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.editor = None;
        self.command_focus_pending = false;
        self.resetting = false;
        self.error = None;
        cx.notify();
    }
    fn save_editor(&mut self, cx: &mut Context<Self>) {
        if !self.can_save() {
            return;
        }
        let Some(editor) = &self.editor else { return };
        let result = bindings().and_then(|map| {
            if map.chords(editor.action, PLATFORM) != editor.original {
                return Err(SAVE_FAILURE.into());
            }
            draft_map(&map, editor, editor.candidate.clone())
        });
        self.persist(result, cx);
    }

    fn can_save(&self) -> bool {
        !self.saving
            && self
                .editor
                .as_ref()
                .is_some_and(|editor| editor.candidate.is_some() || editor.draft != editor.original)
    }

    fn persist(&mut self, result: Result<Bindings, String>, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Ok(map) = result else {
            self.saved(Err(SAVE_FAILURE.into()), cx);
            return;
        };
        self.saving = true;
        self.error = None;
        cx.notify();
        let save = cx.background_executor().spawn(async move { save(map) });
        cx.spawn(async move |this, cx| {
            let result = save.await;
            this.update(cx, |page, cx| page.saved(result, cx)).ok();
        })
        .detach();
    }

    fn saved(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.saving = false;
        match result {
            Ok(()) => self.close(cx),
            Err(_) => {
                self.error = Some(SAVE_FAILURE.into());
                cx.notify();
            }
        }
    }

    fn command_menu(
        &self,
        bounds: Bounds<Pixels>,
        map: &Bindings,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let options = command_options(map, self.command_search.read(cx).text());
        let width = bounds.size.width.max(px(340.));
        let viewport = window.viewport_size();
        let below = viewport.height - bounds.bottom() - px(12.);
        let above = bounds.top() - px(12.);
        let up = below < px(220.) && above > below;
        let room = if up { above } else { below };
        let list_height = (px(330.)).min(room.max(px(160.)) - px(24.));
        let height = (px(28. * options.len() as f32 + 28. + 33. + 10.)).min(list_height + px(43.));
        let left = bounds
            .left()
            .min(viewport.width - width - px(12.))
            .max(px(12.));
        let top = if up {
            bounds.top() - height - px(5.)
        } else {
            bounds.bottom() + px(5.)
        };
        let mut rows = div()
            .id("shortcut-command-options")
            .max_h(list_height)
            .overflow_y_scroll();
        if !options.is_empty() {
            rows = rows.child(
                div()
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(px(11.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(theme.muted)
                    .child("Options"),
            );
        }
        for (index, action) in options.iter().copied().enumerate() {
            let selected = self
                .editor
                .as_ref()
                .is_some_and(|e| e.picked && e.action == action);
            rows = rows.child(
                shortcut_feedback(
                    div()
                        .id(("shortcut-command-choice", index))
                        .w_full()
                        .h(px(28.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(4.))
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::NORMAL)
                        .child(crate::icons::icon(
                            crate::icons::KIT_LAYERS,
                            px(14.),
                            theme.muted,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(title(action)),
                        )
                        .child(
                            note(group(action), theme)
                                .text_size(px(12.))
                                .whitespace_nowrap(),
                        )
                        .when(selected, |s| {
                            s.child(crate::icons::icon(
                                crate::icons::KIT_CHECK,
                                px(14.),
                                theme.text,
                            ))
                        }),
                    if self.command_highlight == index {
                        theme.hover
                    } else {
                        gpui::transparent_black()
                    },
                    theme.hover,
                )
                .on_mouse_move(cx.listener(move |this, _: &gpui::MouseMoveEvent, _, cx| {
                    if this.command_highlight != index {
                        this.command_highlight = index;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.pick_command(action, cx);
                    cx.stop_propagation();
                })),
            );
        }
        if options.is_empty() {
            rows = rows.child(note("No results found.", theme).p(px(16.)));
        }
        let menu = dropdown::surface(theme)
            .id("shortcut-command-menu")
            .w(width)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close_commands(cx);
                    cx.stop_propagation();
                }
            }))
            .child(dropdown::search(self.command_search.clone(), theme))
            .child(rows);
        // The dialog already owns the deferred layer. Keep the input in that
        // layer's normal child tree, rather than a separate deferred sibling.
        anchored()
            .position_mode(AnchoredPositionMode::Window)
            .position(point(px(0.), px(0.)))
            .child(
                div()
                    .w(viewport.width)
                    .h(viewport.height)
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.close_commands(cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(div().absolute().left(left).top(top).child(menu)),
            )
            .into_any_element()
    }
    fn capture(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            self.close(cx);
            cx.stop_propagation();
            return;
        }
        if self.saving {
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key == "tab" || event.is_held {
            return;
        }
        let Some(editor) = &mut self.editor else {
            return;
        };
        if !editor.picked || !editable(editor.action) {
            return;
        }
        let modifiers = event.keystroke.modifiers;
        let chord = Chord {
            key: key_name(&event.keystroke.key),
            control: modifiers.control,
            meta: modifiers.platform,
            alt: modifiers.alt,
            shift: modifiers.shift,
        };
        match bindings().and_then(|map| draft_map(&map, editor, Some(chord.clone()))) {
            Ok(_) => {
                editor.candidate = Some(chord);
                self.error = None;
            }
            Err(error) => {
                editor.candidate = None;
                self.error = Some(error);
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}
fn command_options(map: &Bindings, query: &str) -> Vec<ShortcutAction> {
    let query = query.trim().to_lowercase();
    ["General", "Navigation", "Chat", "Transcript"]
        .into_iter()
        .flat_map(|heading| {
            SHORTCUTS
                .iter()
                .filter(move |spec| group(spec.action) == heading)
        })
        .filter(|spec| {
            editable(spec.action)
                && map.chords(spec.action, PLATFORM).len() < MAX_BINDINGS
                && format!("{} {}", title(spec.action), group(spec.action))
                    .to_lowercase()
                    .contains(&query)
        })
        .map(|spec| spec.action)
        .collect()
}
fn draft_map(
    map: &Bindings,
    editor: &Editor,
    candidate: Option<Chord>,
) -> Result<Bindings, String> {
    let mut draft = editor.draft.clone();
    if let Some(chord) = candidate {
        if let Some(index) = editor.index {
            draft[index] = chord;
        } else {
            draft.push(chord);
        }
    }
    let mut value = serde_json::to_value(map).map_err(|_| "Couldn't save".to_owned())?;
    value[editor.action.id()] =
        serde_json::to_value(draft).map_err(|_| "Couldn't save".to_owned())?;
    Bindings::parse(&value.to_string(), PLATFORM)
}
fn group(action: ShortcutAction) -> &'static str {
    match action {
        ShortcutAction::CommandPalette
        | ShortcutAction::NewChat
        | ShortcutAction::ToggleSidebar
        | ShortcutAction::OpenSettings
        | ShortcutAction::ShowShortcuts => "General",
        ShortcutAction::SelectModel
        | ShortcutAction::SelectMainAgent
        | ShortcutAction::SelectThinking => "Chat",
        _ => shortcut_spec(action).category,
    }
}
fn title(action: ShortcutAction) -> &'static str {
    match action {
        ShortcutAction::CommandPalette => "All commands",
        ShortcutAction::ToggleSidebar => "Sidebar",
        ShortcutAction::OpenSettings => "Settings",
        ShortcutAction::ShowShortcuts => "All shortcuts",
        ShortcutAction::SurfaceClose => "Close",
        ShortcutAction::SelectMainAgent => "Choose main agent",
        ShortcutAction::ToggleTools => "Cycle tool view",
        _ => shortcut_spec(action).title,
    }
}
fn when(action: ShortcutAction) -> &'static str {
    match action {
        ShortcutAction::SurfaceClose
        | ShortcutAction::SelectModel
        | ShortcutAction::SelectMainAgent
        | ShortcutAction::SelectThinking => "",
        ShortcutAction::RunStop => "A run is going",
        _ if available_while_typing(action) => "",
        _ => "Not typing",
    }
}
fn matches(action: ShortcutAction, map: &Bindings, query: &str) -> bool {
    format!(
        "{} {} {} {} {}",
        title(action),
        shortcut_spec(action).description,
        group(action),
        when(action),
        map.chords(action, PLATFORM)
            .iter()
            .map(|c| c.label(PLATFORM))
            .collect::<Vec<_>>()
            .join(" ")
    )
    .to_lowercase()
    .contains(&query.trim().to_lowercase())
}
fn button(id: impl Into<gpui::ElementId>, label: &str, theme: Theme) -> ShortcutFeedback {
    shortcut_feedback(
        icon_button(id, "", label, theme),
        gpui::transparent_black(),
        theme.hover,
    )
}
fn caps(chord: &Chord, theme: Theme) -> gpui::Div {
    key_caps(chord.label(PLATFORM).split('+'), theme)
}

fn key_caps<'a>(labels: impl IntoIterator<Item = &'a str>, theme: Theme) -> gpui::Div {
    let mut keys = div().flex().items_center().gap(px(2.));
    for key in labels {
        keys = keys.child(
            div()
                .min_w(px(20.))
                .h(px(20.))
                .px(px(5.))
                .border_1()
                .border_color(theme.line_strong)
                .rounded(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .font_family(theme.mono)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_size(px(10.5))
                .text_color(theme.secondary)
                .child(key.to_owned()),
        );
    }
    keys
}
impl Render for ShortcutsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if self.focus_pending {
            self.focus_pending = false;
            window.focus(&self.recorder);
        }
        let commands_open = self.editor.as_ref().is_some_and(|e| e.commands_open);
        if self.command_focus_pending {
            self.command_focus_pending = false;
            // Workspace restores its root focus before this newly mounted field
            // joins the focus tree. Apply the request here, after that root check.
            if commands_open {
                window.focus(&self.command_search.read(cx).focus_handle(cx));
            } else {
                window.focus(&self.command_trigger);
            }
        }
        let command_turn =
            self.command_turn
                .draw(if commands_open { 0.5 } else { 0. }, theme.motion, window);
        let map = bindings().unwrap_or_default();
        let query = self.search.read(cx).text().to_owned();
        let can_add = SHORTCUTS
            .iter()
            .any(|s| editable(s.action) && map.chords(s.action, PLATFORM).len() < MAX_BINDINGS);
        let search_focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let mut page = div().flex().flex_col().gap(px(32.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(28.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .border_1()
                        .border_color(if search_focused {
                            theme.secondary
                        } else {
                            theme.line_strong
                        })
                        .rounded(px(6.))
                        .bg(theme.input)
                        .text_size(px(13.))
                        .child(crate::icons::icon(
                            crate::icons::KIT_SEARCH,
                            px(14.),
                            theme.muted,
                        ))
                        .child(self.search.clone()),
                )
                .child(
                    shortcut_feedback(
                        icon_button(
                            "shortcut-add",
                            crate::icons::KIT_PLUS,
                            "Add keybinding",
                            theme,
                        ),
                        gpui::transparent_black(),
                        theme.hover,
                    )
                    .when(!can_add, |s| s.disabled().opacity(0.5))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(spec) = SHORTCUTS.iter().find(|s| {
                            editable(s.action)
                                && bindings().is_ok_and(|b| {
                                    b.chords(s.action, PLATFORM).len() < MAX_BINDINGS
                                })
                        }) {
                            this.open(spec.action, true, cx);
                        }
                    })),
                )
                .child(
                    shortcut_feedback(
                        icon_button("shortcut-reset", crate::icons::KIT_REFRESH, "", theme),
                        gpui::transparent_black(),
                        theme.hover,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.resetting = true;
                        this.error = None;
                        cx.notify();
                    })),
                ),
        );
        let leader = ShortcutAction::Leader;
        let mut found = matches(leader, &map, &query);
        if found {
            let mut keys = div().flex().items_center().gap(px(6.));
            let chords = map.chords(leader, PLATFORM);
            for (index, chord) in chords.iter().enumerate() {
                if index > 0 {
                    keys = keys.child(note("or", theme).text_size(px(11.)));
                }
                keys = keys.child(caps(chord, theme));
            }
            if chords.is_empty() {
                keys = keys.child(note("Unassigned", theme).text_size(px(11.)));
            }
            page = page.child(
                card(theme).child(
                    shortcut_feedback(
                        row(theme, true)
                            .id(leader.id())
                            .child(row_text("Leader key", "", theme))
                            .child(keys),
                        gpui::transparent_black(),
                        theme.hover,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.open(ShortcutAction::Leader, false, cx);
                    })),
                ),
            );
        }
        // The order is the desktop mock's, not the shared command registry's order.
        for (heading, actions) in [
            (
                "General",
                &[
                    ShortcutAction::CommandPalette,
                    ShortcutAction::NewChat,
                    ShortcutAction::ToggleSidebar,
                    ShortcutAction::OpenSettings,
                    ShortcutAction::ShowShortcuts,
                ][..],
            ),
            (
                "Navigation",
                &[
                    ShortcutAction::SurfaceClose,
                    ShortcutAction::SearchChats,
                    ShortcutAction::SearchProjects,
                ][..],
            ),
            (
                "Chat",
                &[
                    ShortcutAction::RunStop,
                    ShortcutAction::FocusComposer,
                    ShortcutAction::SelectModel,
                    ShortcutAction::SelectMainAgent,
                    ShortcutAction::SelectThinking,
                ][..],
            ),
            (
                "Transcript",
                &[
                    ShortcutAction::ToggleTools,
                    ShortcutAction::ToggleReasoning,
                    ShortcutAction::CopyLastResponse,
                ][..],
            ),
        ] {
            let actions: Vec<_> = actions
                .iter()
                .copied()
                .filter(|a| matches(*a, &map, &query))
                .collect();
            use crate::chat::markdown::{ADD_KEYS, ADD_TO_CHAT};
            let needle = query.trim().to_lowercase();
            let add_selection = heading == "Chat"
                && (ADD_TO_CHAT.to_lowercase().contains(&needle)
                    || ADD_KEYS.to_lowercase().contains(&needle));
            if actions.is_empty() && !add_selection {
                continue;
            }
            found = true;
            let mut rows = card(theme);
            for (position, action) in actions.iter().copied().enumerate() {
                let chords = map.chords(action, PLATFORM);
                let mut keys = div().flex().items_center().gap(px(6.));
                for (index, chord) in chords.iter().enumerate() {
                    if index > 0 {
                        keys = keys.child(note("or", theme).text_size(px(11.)));
                    }
                    keys = keys.child(caps(chord, theme));
                }
                if chords.is_empty() {
                    keys = keys.child(note("Unassigned", theme).text_size(px(11.)));
                }
                if !editable(action) {
                    keys = keys.child(note("Built-in", theme).text_size(px(11.)).ml(px(6.)));
                }
                rows =
                    rows.child(
                        shortcut_feedback(
                            row(theme, position + 1 == actions.len() && !add_selection)
                                .id(action.id())
                                .when(!when(action).is_empty(), |s| s.min_h(px(56.)))
                                .child(row_text(title(action), when(action), theme))
                                .child(keys),
                            gpui::transparent_black(),
                            theme.hover,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| this.open(action, false, cx),
                        )),
                    );
            }
            if add_selection {
                rows = rows.child(
                    row(theme, true)
                        .child(row_text(ADD_TO_CHAT, "", theme))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(key_caps(ADD_KEYS.split('+'), theme))
                                .child(note("Built-in", theme).text_size(px(11.))),
                        ),
                );
            }
            page = page.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(section_title(heading, theme))
                    .child(rows),
            );
        }
        let composer_keys: Vec<_> = [
            ("Mention a file or agent", "In the composer", "@"),
            ("Remove a chip", "After a chip", "Backspace"),
        ]
        .into_iter()
        .filter(|(title, when, key)| {
            [*title, *when, *key].iter().any(|label| {
                label
                    .to_lowercase()
                    .contains(query.trim().to_lowercase().as_str())
            })
        })
        .collect();
        if !composer_keys.is_empty() {
            found = true;
            let mut rows = card(theme);
            for (index, (title, when, key)) in composer_keys.iter().copied().enumerate() {
                rows = rows.child(
                    row(theme, index + 1 == composer_keys.len())
                        .min_h(px(56.))
                        .child(row_text(title, when, theme))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(key_caps([key], theme))
                                .child(note("Built-in", theme).text_size(px(11.))),
                        ),
                );
            }
            page = page.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(section_title("Composer", theme))
                    .child(rows),
            );
        }
        if !found {
            page = page.child(note("No matching shortcuts.", theme));
        }
        if let Some(editor) = &self.editor {
            let action = editor.action;
            let built_in = !editable(action);
            let mut body = div().flex().flex_col();
            if editor.adding {
                let trigger = div()
                    .id("shortcut-command")
                    .track_focus(&self.command_trigger)
                    .relative()
                    .w_full()
                    .h(px(28.))
                    .mt(px(6.))
                    .pl(px(10.))
                    .pr(px(8.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .border_1()
                    .border_color(theme.line_strong)
                    .rounded(px(6.))
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::NORMAL)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(if editor.picked {
                                title(action)
                            } else {
                                "Select a command"
                            }),
                    )
                    .child(
                        gpui::svg()
                            .path(crate::icons::KIT_CHEVRON)
                            .size(px(14.))
                            .flex_none()
                            .text_color(theme.muted)
                            .with_transformation(gpui::Transformation::rotate(gpui::percentage(
                                command_turn,
                            ))),
                    )
                    .child({
                        let bounds = self.command_bounds.clone();
                        gpui::canvas(
                            |_, _, _| {},
                            move |rect, _, _, _| {
                                // The inset canvas measures the padding box; include
                                // the trigger\'s one-pixel border in its anchor bounds.
                                bounds.set(Some(rect.dilate(px(1.))));
                            },
                        )
                        .absolute()
                        .inset_0()
                    });
                body = body.child(note("Command", theme)).child(
                    shortcut_feedback(
                        trigger,
                        if commands_open {
                            theme.hover
                        } else {
                            gpui::transparent_black()
                        },
                        theme.hover,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        if this.editor.as_ref().is_some_and(|e| e.commands_open) {
                            this.close_commands(cx);
                        } else {
                            this.open_commands(window, cx);
                        }
                    }))
                    .on_key_down(cx.listener(
                        |this, event: &KeyDownEvent, window, cx| {
                            if matches!(
                                event.keystroke.key.as_str(),
                                "down" | "up" | "enter" | "space"
                            ) {
                                this.open_commands(window, cx);
                                cx.stop_propagation();
                            }
                        },
                    )),
                );
            } else if built_in {
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .children(editor.draft.iter().map(|chord| {
                            div()
                                .px(px(8.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .bg(theme.selected)
                                .font_family(theme.mono)
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .text_color(theme.secondary)
                                .child(chord.label(PLATFORM))
                        }))
                        .child(note("Built-in", theme).text_size(px(11.))),
                );
            } else {
                let mut list = div().flex().flex_col().gap(px(16.));
                for (position, chord) in editor.draft.iter().enumerate() {
                    list = list.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                button(
                                    ("shortcut-existing", position),
                                    &chord.label(PLATFORM),
                                    theme,
                                )
                                .when(editor.index == Some(position), |s| {
                                    s.border_color(theme.text)
                                })
                                .on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| {
                                        if let Some(e) = &mut this.editor {
                                            e.index = Some(position);
                                            e.candidate = None;
                                        }
                                        this.error = None;
                                        this.focus_pending = true;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(div().flex_1())
                            .child(
                                button(("shortcut-remove", position), "Remove", theme)
                                    .foreground(theme.secondary, theme.text)
                                    .border_color(gpui::transparent_black())
                                    .text_color(theme.secondary)
                                    .when(self.saving, |s| s.disabled())
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        if this.saving {
                                            return;
                                        }
                                        if let Some(e) = &mut this.editor {
                                            e.draft.remove(position);
                                            e.index =
                                                if e.draft.is_empty() { None } else { Some(0) };
                                            e.candidate = None;
                                        }
                                        this.error = None;
                                        this.focus_pending = true;
                                        cx.notify();
                                    })),
                            ),
                    );
                }
                if editor.draft.len() < MAX_BINDINGS && !self.saving {
                    list = list.child(button("shortcut-another", "Add shortcut", theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            if let Some(e) = &mut this.editor {
                                e.index = None;
                                e.candidate = None;
                            }
                            this.error = None;
                            this.focus_pending = true;
                            cx.notify();
                        }),
                    ));
                }
                body = body.child(list);
            }
            if !built_in {
                let label = editor
                    .candidate
                    .as_ref()
                    .map(|c| c.label(PLATFORM))
                    .unwrap_or_else(|| {
                        if editor.index.is_none() {
                            "Press keys to add…"
                        } else {
                            "Press keys to replace…"
                        }
                        .into()
                    });
                body = body.child(
                    shortcut_feedback(
                        div()
                            .id("shortcut-recorder")
                            .track_focus(&self.recorder)
                            .on_key_down(cx.listener(Self::capture))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.focus_pending = true;
                                cx.notify();
                            }))
                            .min_h(px(56.))
                            .mt(px(12.))
                            .p(px(12.))
                            .border_1()
                            .border_dashed()
                            .border_color(theme.line_strong)
                            .rounded(px(10.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family(theme.mono)
                            .text_size(px(13.))
                            .line_height(px(20.))
                            .text_color(theme.secondary)
                            .when(!editor.picked, |s| s.opacity(0.5))
                            .child(label),
                        gpui::transparent_black(),
                        gpui::transparent_black(),
                    )
                    .when(!editor.picked, |s| s.disabled()),
                );
            }
            if let Some(error) = &self.error {
                body = body.child(
                    note(error.clone(), theme)
                        .text_color(theme.danger)
                        .mt(px(8.)),
                );
            }
            let mut footer = div().flex().items_center().gap(px(8.));
            if !editor.adding && !built_in {
                let custom = map.is_custom(action);
                footer = footer.child(
                    button("shortcut-restore", "Restore default", theme)
                        .when(!custom || self.saving, |s| s.disabled().opacity(0.5))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if !custom {
                                return;
                            }
                            let result = bindings().and_then(|b| b.restored(action, PLATFORM));
                            this.persist(result, cx);
                        })),
                );
            }
            footer = footer.child(div().flex_1());
            if !built_in {
                let can_save = self.can_save();
                footer = footer
                    .child(
                        button("shortcut-cancel", "Cancel", theme)
                            .when(self.saving, |s| s.disabled())
                            .min_w(px(64.))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))),
                    )
                    .child(
                        shortcut_feedback(
                            icon_button(
                                "shortcut-save",
                                "",
                                if editor.adding { "Add" } else { "Save" },
                                theme,
                            )
                            .min_w(px(64.))
                            .border_color(if can_save {
                                theme.text
                            } else {
                                theme.line_strong
                            })
                            .text_color(if can_save { theme.bg } else { theme.muted })
                            .when(!can_save, |s| s.cursor_default()),
                            if can_save {
                                theme.text
                            } else {
                                gpui::transparent_black()
                            },
                            if can_save {
                                crate::motion::mix(theme.text, theme.bg, 0.12)
                            } else {
                                gpui::transparent_black()
                            },
                        )
                        .when(!can_save, |s| s.disabled())
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                if can_save {
                                    this.save_editor(cx);
                                }
                            },
                        )),
                    );
            }
            page = page.child(super::modal::shortcut(
                if editor.adding {
                    "Add keybinding"
                } else {
                    title(action)
                },
                Some(body.into_any_element()),
                (!built_in).then(|| footer.into_any_element()),
                self.command_bounds
                    .get()
                    .filter(|_| commands_open)
                    .map(|bounds| self.command_menu(bounds, &map, theme, window, cx)),
                theme,
                window,
                cx,
                Self::close,
            ));
        }
        if self.resetting {
            let footer = div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(
                    button("shortcut-reset-cancel", "Cancel", theme)
                        .min_w(px(64.))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))),
                )
                .child(
                    button("shortcut-reset-confirm", "Restore", theme)
                        .min_w(px(64.))
                        .text_color(theme.danger)
                        .border_color(gpui::transparent_black())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            match save(Bindings::default()) {
                                Ok(()) => this.close(cx),
                                Err(_) => {
                                    this.error = Some("Couldn't save".into());
                                    cx.notify();
                                }
                            }
                        })),
                );
            let body = self.error.as_ref().map(|error| {
                note(error.clone(), theme)
                    .text_color(theme.danger)
                    .into_any_element()
            });
            page = page.child(super::modal::shortcut(
                "Restore all shortcuts?",
                body,
                Some(footer.into_any_element()),
                None,
                theme,
                window,
                cx,
                Self::close,
            ));
        }
        page
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editor_uses_shared_titles_context_and_default_keys() {
        assert_eq!(group(ShortcutAction::CommandPalette), "General");
        assert_eq!(group(ShortcutAction::SelectModel), "Chat");
        assert_eq!(title(ShortcutAction::SurfaceClose), "Close");
        assert_eq!(title(ShortcutAction::CommandPalette), "All commands");
        assert_eq!(when(ShortcutAction::RunStop), "A run is going");
        assert_eq!(
            Bindings::default()
                .label(ShortcutAction::NewChat, PLATFORM)
                .as_deref(),
            Some("Ctrl+Shift+O")
        );
        assert_eq!(key_name("enter"), "Enter");
        assert_eq!(key_name("f12"), "F12");
    }
    #[test]
    fn search_filters_rows() {
        let map = Bindings::default();
        let found: Vec<_> = SHORTCUTS
            .iter()
            .filter(|s| matches(s.action, &map, "  SEARCH CHATS  "))
            .map(|s| s.action)
            .collect();
        assert_eq!(found, [ShortcutAction::SearchChats]);
    }
    #[test]
    fn restore_default_puts_the_default_key_back() {
        let action = ShortcutAction::NewChat;
        let map = Bindings::default()
            .changed(
                action,
                Some(0),
                Some(Chord {
                    key: "F12".into(),
                    control: true,
                    alt: true,
                    meta: false,
                    shift: false,
                }),
                PLATFORM,
            )
            .unwrap();
        let restored = map.restored(action, PLATFORM).unwrap();
        assert_eq!(
            restored.label(action, PLATFORM).as_deref(),
            Some("Ctrl+Shift+O")
        );
        assert!(!restored.is_custom(action));
    }
    #[test]
    fn command_picker_searches_titles_and_category_hints() {
        let map = Bindings::default();
        assert_eq!(
            command_options(&map, "  MODEL  "),
            [ShortcutAction::SelectModel]
        );
        assert_eq!(
            command_options(&map, "Navigation"),
            [ShortcutAction::SearchChats, ShortcutAction::SearchProjects]
        );
        assert!(command_options(&map, "Close").is_empty());
    }
    #[gpui::test]
    fn command_picker_types_and_enter_selects(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.bind_keys(crate::composer::input::key_bindings()));
        let (page, cx) = cx.add_window_view(|_, cx| ShortcutsPage::new(cx));
        page.update(cx, |page, cx| page.open(ShortcutAction::NewChat, true, cx));
        cx.run_until_parked();
        cx.update(|window, cx| {
            page.update(cx, |page, cx| page.open_commands(window, cx));
            // Reproduce the workspace root check before the new field is mounted.
            window.focus(&cx.focus_handle());
        });
        cx.run_until_parked();
        cx.simulate_input("model");
        page.read_with(cx, |page, cx| {
            assert_eq!(page.command_search.read(cx).text(), "model");
            assert_eq!(
                command_options(&Bindings::default(), "model"),
                [ShortcutAction::SelectModel]
            );
        });
        cx.simulate_keystrokes("enter");
        page.read_with(cx, |page, _| {
            let editor = page.editor.as_ref().unwrap();
            assert!(editor.picked && !editor.commands_open);
            assert_eq!(editor.action, ShortcutAction::SelectModel);
        });
    }
    #[gpui::test]
    fn leader_editor_keeps_changes_on_failure_and_locks_save_while_pending(
        cx: &mut gpui::TestAppContext,
    ) {
        let page = cx.new(|cx| ShortcutsPage::new(cx));
        page.update(cx, |page, cx| {
            let action = ShortcutAction::Leader;
            page.open(action, false, cx);
            let chord = Chord {
                key: "F12".into(),
                control: true,
                alt: true,
                meta: false,
                shift: false,
            };
            page.editor.as_mut().unwrap().candidate = Some(chord.clone());
            assert!(page.can_save());
            let map = draft_map(
                &Bindings::default(),
                page.editor.as_ref().unwrap(),
                Some(chord),
            )
            .unwrap();
            let map = Bindings::parse(&serde_json::to_string(&map).unwrap(), PLATFORM).unwrap();
            let evt = |keys| KeyDownEvent {
                keystroke: gpui::Keystroke::parse(keys).unwrap(),
                is_held: false,
            };
            let mut sequence = ShortcutSequence::default();
            let mut resolve =
                |keys| resolve_with(&map, &mut sequence, &evt(keys), ShortcutContext::default());
            assert_eq!(resolve("ctrl-space"), Resolution::Pass);
            assert_eq!(resolve("ctrl-alt-f12"), Resolution::LeaderPending);
            assert_eq!(resolve("n"), Resolution::Action(ShortcutAction::NewChat));
            page.saving = true;
            assert!(!page.can_save());
            page.saved(Err("private I/O error".into()), cx);
            assert_eq!(page.error.as_deref(), Some(SAVE_FAILURE));
            assert!(page.can_save());
            page.saved(Ok(()), cx);
            assert!(page.editor.is_none());
        });
    }

    #[gpui::test]
    fn list_and_recorder_render(cx: &mut gpui::TestAppContext) {
        let page = cx.add_window(|_, cx| ShortcutsPage::new(cx));
        page.update(cx, |page, window, cx| {
            let _ = page.render(window, cx);
            page.open(ShortcutAction::NewChat, false, cx);
            let _ = page.render(window, cx);
            page.open(ShortcutAction::SurfaceClose, false, cx);
            let _ = page.render(window, cx);
            page.open(ShortcutAction::NewChat, true, cx);
            page.editor.as_mut().unwrap().commands_open = true;
            page.pick_command(ShortcutAction::SelectModel, cx);
            let editor = page.editor.as_ref().unwrap();
            assert!(editor.picked && !editor.commands_open);
            assert_eq!(editor.action, ShortcutAction::SelectModel);
            let _ = page.render(window, cx);
        })
        .unwrap();
    }
}
