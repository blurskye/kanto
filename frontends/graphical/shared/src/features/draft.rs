//! Root-owned edit identity. Equal text is not proof that a draft is untouched.
use std::rc::Rc;

#[derive(Clone, Debug)]
pub(crate) struct Edit(Rc<()>);
impl Default for Edit {
    fn default() -> Self {
        Self(Rc::new(()))
    }
}
impl PartialEq for Edit {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Activity {
    pub edit: Edit,
    pub composing: bool,
}
impl Activity {
    pub fn edited(&mut self) {
        self.edit = Edit::default();
    }
    pub fn composition(&mut self, active: bool) {
        self.edited();
        self.composing = active;
    }
    pub fn accepts(&self, submitted: &Edit) -> bool {
        !self.composing && self.edit == *submitted
    }
}

pub(crate) fn submit_key(event: &dioxus::prelude::KeyboardEvent) -> bool {
    use dioxus::prelude::{Key, Modifiers, ModifiersInteraction};
    !event.is_composing()
        && event.key() == Key::Enter
        && !event.modifiers().contains(Modifiers::SHIFT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dioxus::prelude::*;
    struct Keys {
        modifiers: Modifiers,
        composing: bool,
    }
    impl ModifiersInteraction for Keys {
        fn modifiers(&self) -> Modifiers {
            self.modifiers
        }
    }
    impl dioxus::html::HasKeyboardData for Keys {
        fn key(&self) -> Key {
            Key::Enter
        }
        fn code(&self) -> Code {
            Code::Enter
        }
        fn location(&self) -> Location {
            Location::Standard
        }
        fn is_auto_repeating(&self) -> bool {
            false
        }
        fn is_composing(&self) -> bool {
            self.composing
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }
    #[test]
    fn enter_submission_preserves_composition_and_shift_enter() {
        for composing in [false, true] {
            for shifted in [false, true] {
                let data = Keys {
                    modifiers: if shifted {
                        Modifiers::SHIFT
                    } else {
                        Modifiers::empty()
                    },
                    composing,
                };
                let event = Event::new(Rc::new(KeyboardData::new(data)), true);
                assert_eq!(submit_key(&event), !composing && !shifted);
            }
        }
    }
    #[test]
    fn equal_text_and_finished_composition_do_not_reuse_an_edit_identity() {
        let mut draft = Activity::default();
        let submitted = draft.edit.clone();
        assert!(draft.accepts(&submitted));
        draft.composition(true);
        assert!(!draft.accepts(&submitted));
        draft.composition(false);
        assert!(!draft.accepts(&submitted));
        let committed = draft.edit.clone();
        draft.edited();
        assert!(!draft.accepts(&committed));
    }
}
