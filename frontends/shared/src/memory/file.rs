//! The memory file as plain text, with the rules both editors follow: a save
//! only goes through while the file still holds the text this editor loaded or
//! saved, and unsaved text is never replaced by a read.

/// Where the memory file editor stands. A refused or lost save never touches the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileState {
    Ready,
    Saving,
    /// The server's file no longer matches the text this editor loaded.
    Changed,
    NotSaved,
}

/// The memory file as plain text. `loaded` is what the server held when the
/// text was last read or saved; a save is only accepted while it still does.
#[derive(Clone)]
pub struct FileDraft {
    pub loaded: String,
    pub text: String,
    pub composing: bool,
    pub state: FileState,
    /// The server's current text after a conflict, shown until the user chooses.
    pub incoming: Option<String>,
    /// How many saves have started. A read that began before a save is out of date.
    pub saves: u64,
}

impl FileDraft {
    pub fn new(text: String) -> Self {
        Self {
            loaded: text.clone(),
            text,
            composing: false,
            state: FileState::Ready,
            incoming: None,
            saves: 0,
        }
    }

    /// Starts a save and returns its number, so its reply can be matched to it.
    pub fn begin_save(&mut self) -> u64 {
        self.saves += 1;
        self.state = FileState::Saving;
        self.saves
    }

    pub fn dirty(&self) -> bool {
        self.text != self.loaded
    }

    pub fn saving(&self) -> bool {
        self.state == FileState::Saving
    }

    /// Whether save number `save` is the one still waiting for its reply.
    pub fn saving_as(&self, save: u64) -> bool {
        self.saving() && self.saves == save
    }

    pub fn validation_error(&self) -> Option<&'static str> {
        (self.text.len() > kanto_contracts::memory::MAX_FILE_BYTES || self.text.contains('\0'))
            .then_some("Memory file must be at most 256 KiB and contain no NUL characters.")
    }

    pub fn can_save(&self) -> bool {
        self.validation_error().is_none()
            && self.dirty()
            && !self.composing
            && matches!(self.state, FileState::Ready | FileState::NotSaved)
    }

    /// Whether the text holds anything the user would lose if it were replaced.
    pub fn unsaved(&self) -> bool {
        self.dirty() || self.composing || self.saving() || self.incoming.is_some()
    }

    /// A read made when the editor opens: only text with nothing to lose takes
    /// it. `saves` is the count when the read began.
    pub fn refresh(&mut self, text: String, saves: u64) {
        if self.saves == saves && !self.unsaved() {
            self.loaded = text.clone();
            self.text = text;
            self.state = FileState::Ready;
        }
    }

    /// A read the user asked for. Their own text is never replaced here; if the
    /// file differs from it, the file's text is offered next to it instead. A
    /// read that began before the latest save says nothing about the file now.
    pub fn review(&mut self, text: String, saves: u64) {
        if self.saving() || self.saves != saves {
            return;
        }
        if text == self.text || (!self.dirty() && !self.composing) {
            self.text = text.clone();
            self.loaded = text;
            self.state = FileState::Ready;
            self.incoming = None;
        } else {
            self.incoming = Some(text);
        }
    }

    pub fn saved(&mut self, sent: String) {
        self.loaded = sent;
        self.state = FileState::Ready;
        self.incoming = None;
    }

    pub fn use_incoming(&mut self) {
        if let Some(text) = self.incoming.take() {
            self.loaded = text.clone();
            self.text = text;
            self.state = FileState::Ready;
        }
    }

    pub fn keep_text(&mut self) {
        if let Some(text) = self.incoming.take() {
            self.loaded = text;
            self.state = FileState::Ready;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_text_can_be_corrected_without_reloading() {
        let mut file = FileDraft::new(String::new());
        file.text = "x".repeat(kanto_contracts::memory::MAX_FILE_BYTES + 1);
        assert!(file.validation_error().is_some());
        assert!(!file.can_save());
        file.text = "corrected".into();
        assert!(file.validation_error().is_none());
        assert!(file.can_save());
    }

    #[test]
    fn file_text_is_never_replaced_while_it_has_unsaved_changes() {
        let mut file = FileDraft::new("one".into());
        file.refresh("two".into(), 0);
        assert_eq!((file.loaded.as_str(), file.text.as_str()), ("two", "two"));
        file.text = "mine".into();
        file.refresh("three".into(), 0);
        assert_eq!((file.loaded.as_str(), file.text.as_str()), ("two", "mine"));
        assert!(file.incoming.is_none());
    }

    #[test]
    fn reloading_the_file_offers_its_text_next_to_unsaved_text() {
        let mut file = FileDraft::new("one".into());
        file.text = "mine".into();
        file.state = FileState::Changed;
        file.review("theirs".into(), 0);
        assert_eq!(file.text, "mine");
        assert_eq!(file.incoming.as_deref(), Some("theirs"));
        assert!(file.unsaved());
        file.keep_text();
        assert_eq!(
            (file.loaded.as_str(), file.text.as_str()),
            ("theirs", "mine")
        );
        assert!(file.can_save());
        file.saved("mine".into());
        assert!(!file.unsaved());
    }

    #[test]
    fn reloading_lets_the_user_throw_away_unsaved_file_text() {
        let mut file = FileDraft::new("one".into());
        file.text = "mine".into();
        file.review("one".into(), 0);
        assert_eq!(file.incoming.as_deref(), Some("one"));
        file.use_incoming();
        assert_eq!((file.loaded.as_str(), file.text.as_str()), ("one", "one"));
        assert!(!file.unsaved());
    }

    #[test]
    fn a_read_that_began_before_a_save_cannot_replace_the_saved_text() {
        let mut file = FileDraft::new("A".into());
        file.text = "B".into();
        let before_save = file.saves;
        let save = file.begin_save();
        assert!(file.saving_as(save));
        file.saved("B".into());
        assert!(!file.saving_as(save));
        file.review("A".into(), before_save);
        file.refresh("A".into(), before_save);
        assert_eq!((file.loaded.as_str(), file.text.as_str()), ("B", "B"));
        file.review("C".into(), file.saves);
        assert_eq!((file.loaded.as_str(), file.text.as_str()), ("C", "C"));
    }
}
