use super::*;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

/// Common text keys; panels keep their own paste limits and submit/navigation keys.
pub(super) fn edit_key(editor: &mut Editor, key: &KeyEvent, limit: usize) {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Char('z') if ctrl => editor.undo(),
        KeyCode::Char('y') if ctrl => editor.redo(),
        KeyCode::Char('u') if ctrl => {
            editor.replace_range(0..editor.text().len(), "");
        }
        KeyCode::Char(c)
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
                && editor.text().len() + c.len_utf8() <= limit =>
        {
            editor.insert(&c.to_string())
        }
        KeyCode::Backspace => editor.backspace(),
        KeyCode::Delete => editor.delete(),
        KeyCode::Left => editor.left(),
        KeyCode::Right => editor.right(),
        KeyCode::Home => editor.home(),
        KeyCode::End => editor.end(),
        _ => {}
    }
}

pub(super) enum Action {
    Save,
    Reload,
    Closed,
    Quit,
}
impl SettingsOwner {
    pub(super) fn input(&mut self, event: &Event) -> Option<Action> {
        if !self.visible {
            return None;
        }
        let Some(form) = &mut self.form else {
            self.visible = false;
            return Some(Action::Closed);
        };
        if let Event::Key(key) = event {
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            if ctrl && key.code == KeyCode::Char('q') {
                return Some(Action::Quit);
            }
            if form.close_guard {
                match key.code {
                    KeyCode::Esc => form.close_guard = false,
                    KeyCode::Char('h') => {
                        self.visible = false;
                        form.close_guard = false;
                        return Some(Action::Closed);
                    }
                    KeyCode::Char('d') if form.pending.is_none() => {
                        form.drafts = form.baseline.clone();
                        form.editing = None;
                        form.close_guard = false;
                        self.visible = false;
                        return Some(Action::Closed);
                    }
                    _ => {}
                }
                return None;
            }
            if key.code == KeyCode::Esc {
                if form.editing.take().is_some() {
                    return None;
                }
                if form.dirty() || form.pending.is_some() {
                    form.close_guard = true;
                } else {
                    self.visible = false;
                    return Some(Action::Closed);
                }
                return None;
            }
            if let Some(pending) = &form.pending {
                // A lost acknowledgement is never resent, but what was saved can be read.
                return (pending.unknown && key.code == KeyCode::F(5)).then_some(Action::Reload);
            }
            if key.code == KeyCode::F(5) && form.editing.is_none() {
                return Some(Action::Reload);
            }
            if ctrl && key.code == KeyCode::Char('s') && form.editing.is_none() {
                return Some(Action::Save);
            }
        }
        if let Some(edit) = &mut form.editing {
            let multiline = matches!(edit.field, Field::Stop | Field::Schema);
            match event {
                Event::Paste(text) => {
                    if edit.editor.text().len().saturating_add(text.len()) <= 16 * 1024 {
                        edit.editor
                            .insert(if multiline { text } else { text.trim() });
                    } else {
                        form.error = Some("Field exceeds 16 KiB; paste was not inserted".into());
                    }
                }
                Event::Key(key) => {
                    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
                    match key.code {
                        KeyCode::Enter
                            if multiline && key.modifiers.contains(KeyModifiers::SHIFT) =>
                        {
                            edit.editor.insert("\n")
                        }
                        KeyCode::Enter => {
                            let edit = form.editing.take().unwrap();
                            form.draft_mut().inherit = false;
                            form.draft_mut().values[edit.field.index()] = edit.editor.text().into();
                            form.error = None;
                        }

                        KeyCode::Char('a') if ctrl => edit.editor.home(),
                        KeyCode::Char('e') if ctrl => edit.editor.end(),
                        KeyCode::Up => edit.editor.vertical(-1, 60),
                        KeyCode::Down => edit.editor.vertical(1, 60),
                        _ => edit_key(&mut edit.editor, key, 16 * 1024),
                    }
                }
                _ => {}
            }
            return None;
        }
        if form.view.is_none() || form.load.is_some() {
            return None;
        }
        if let Event::Key(key) = event {
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            match key.code {
                KeyCode::Tab | KeyCode::BackTab if form.origin.target.chat_id.is_some() => {
                    form.scope = if form.scope == SettingsScope::Chat {
                        SettingsScope::ModelDefault
                    } else {
                        SettingsScope::Chat
                    };
                    form.selected = 0;
                    form.error = None;
                }
                KeyCode::Char('i') if ctrl && form.scope == SettingsScope::Chat => {
                    let inherit = !form.draft().inherit;
                    form.draft_mut().inherit = inherit;
                }
                KeyCode::Char('d') if ctrl => {
                    *form.draft_mut() = Draft::empty();
                    form.error = None;
                    form.selected = 0;
                }
                KeyCode::Char('r') if ctrl => {
                    if form.draft().inherit {
                        form.error =
                            Some("This chat uses the model defaults. Ctrl+I to customize.".into());
                    } else if let Some(field) = form.selected_field() {
                        form.draft_mut().reset(field);
                        form.error = None;
                    }
                }
                KeyCode::Up => form.selected = form.selected.saturating_sub(1),
                KeyCode::Down => {
                    form.selected = (form.selected + 1).min(form.fields().len().saturating_sub(1))
                }
                KeyCode::Left | KeyCode::Right | KeyCode::Enter => {
                    if form.draft().inherit {
                        form.error = Some("This chat uses the model defaults. Ctrl+I to customize · Ctrl+D provider defaults.".into());
                    } else if let Some(field) = form.selected_field() {
                        let caps = &form.view.as_ref().unwrap().capabilities;
                        if let Some(choices) = draft::choices(field, caps) {
                            let current = choices
                                .iter()
                                .position(|choice| *choice == form.draft().values[field.index()])
                                .unwrap_or(0);
                            let next = if key.code == KeyCode::Left {
                                (current + choices.len() - 1) % choices.len()
                            } else {
                                (current + 1) % choices.len()
                            };
                            form.draft_mut().values[field.index()] = choices[next].into();
                            form.error = None;
                        } else if key.code == KeyCode::Enter {
                            let original = form.draft().values[field.index()].clone();
                            let mut editor = Editor::default();
                            editor.set(&original);
                            form.editing = Some(FieldEdit {
                                field,
                                editor,
                                original,
                            });
                        }
                    }
                }
                KeyCode::Backspace => {
                    form.query.pop();
                    form.selected = 0;
                }
                KeyCode::Char('u') if ctrl => {
                    form.query.clear();
                    form.selected = 0;
                }
                KeyCode::Char(c)
                    if !key.modifiers.intersects(
                        KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                    ) =>
                {
                    if form.query.len() < 256 {
                        form.query.push(c);
                        form.selected = 0;
                    }
                }
                _ => {}
            }
        }
        None
    }
}
