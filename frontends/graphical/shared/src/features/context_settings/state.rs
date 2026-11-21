//! Retained context and ordinary-chat policy share one configuration CAS owner.
use super::budget::BudgetDraft;
use kanto_contracts::configuration::{Configuration, TailFile};
use std::collections::BTreeMap;
#[derive(Clone)]
pub(crate) struct Draft {
    pub base: Configuration,
    pub common: String,
    pub instruction_bundles: Vec<kanto_contracts::extension_settings::ExtensionRef>,
    pub tails: BTreeMap<String, Option<TailFile>>,
    pub retained_tails: BTreeMap<String, TailFile>,
    pub compaction_percent: String,
    pub goal_turns: String,
    pub tail_cadence: BTreeMap<String, String>,
    pub chat_budget: BudgetDraft,
    budget_base: BudgetDraft,
    operation: u64,
    retained_after_ack: bool,
    pub edit: u64,
    pub composing: bool,
    pub pending: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct SaveCapture {
    pub operation: u64,
    pub edit: u64,
    pub revision: i64,
}
impl SaveCapture {
    pub fn matches(
        &self,
        saved: &Configuration,
        budget: Option<kanto_contracts::configuration::OrdinaryChatBudget>,
    ) -> bool {
        self.revision.checked_add(1) == Some(saved.revision)
            && saved.preferences.chat_budget == budget
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ReviewCapture {
    operation: u64,
    edit: u64,
    revision: i64,
}
#[derive(Clone)]
pub(super) struct Reviewed {
    pub saved: Configuration,
    pub capture: ReviewCapture,
}
impl Draft {
    pub fn new(base: Configuration) -> Self {
        let chat_budget = BudgetDraft::new(base.preferences.chat_budget);
        Self {
            chat_budget: chat_budget.clone(),
            budget_base: chat_budget,
            operation: 0,
            retained_after_ack: false,
            common: base.preferences.custom_instructions.clone(),
            instruction_bundles: base.preferences.instruction_bundles.clone(),
            compaction_percent: base
                .preferences
                .context
                .compaction_trigger_percent
                .to_string(),
            goal_turns: base.preferences.context.goal_turn_limit.to_string(),
            tails: base
                .agents
                .iter()
                .map(|a| (a.id.clone(), a.tail.clone()))
                .collect(),
            retained_tails: base
                .agents
                .iter()
                .map(|a| (a.id.clone(), a.tail.clone().unwrap_or_default()))
                .collect(),
            tail_cadence: base
                .agents
                .iter()
                .map(|a| {
                    (
                        a.id.clone(),
                        a.tail.clone().unwrap_or_default().every_turns.to_string(),
                    )
                })
                .collect(),
            base,
            edit: 0,
            composing: false,
            pending: false,
        }
    }
    pub fn edited(&mut self) {
        self.edit = self
            .edit
            .checked_add(1)
            .expect("context edit generation exhausted");
    }
    pub fn budget_dirty(&self) -> bool {
        !self.chat_budget.same_choices(&self.budget_base)
    }
    pub fn dirty(&self) -> bool {
        self.retained_after_ack
            || self.budget_dirty()
            || self.common != self.base.preferences.custom_instructions
            || self.instruction_bundles != self.base.preferences.instruction_bundles
            || self.compaction_percent
                != self
                    .base
                    .preferences
                    .context
                    .compaction_trigger_percent
                    .to_string()
            || self.goal_turns != self.base.preferences.context.goal_turn_limit.to_string()
            || self.base.agents.iter().any(|a| {
                self.tails.get(&a.id) != Some(&a.tail)
                    || (self.tails.get(&a.id).is_some_and(Option::is_some)
                        && self.tail_cadence.get(&a.id)
                            != Some(&a.tail.clone().unwrap_or_default().every_turns.to_string()))
            })
    }
    pub fn numbers_valid(&self) -> bool {
        self.context_numbers_valid() && self.chat_budget.policy().is_ok()
    }
    pub fn context_numbers_valid(&self) -> bool {
        self.compaction_percent
            .parse::<u8>()
            .is_ok_and(|v| (50..=95).contains(&v))
            && self
                .goal_turns
                .parse::<u32>()
                .is_ok_and(|v| (1..=10_000).contains(&v))
            && self
                .tails
                .iter()
                .filter(|(_, v)| v.is_some())
                .all(|(id, _)| {
                    self.tail_cadence
                        .get(id)
                        .is_some_and(|v| v.parse::<u32>().is_ok_and(|v| (1..=1000).contains(&v)))
                })
    }
    pub fn request(&self) -> Option<Configuration> {
        if self.pending || self.composing || !self.dirty() || !self.numbers_valid() {
            return None;
        }
        let mut value = self.base.clone();
        if !kanto_contracts::configuration::valid_instruction_selection(&self.instruction_bundles) {
            return None;
        }
        value.preferences.custom_instructions = self.common.clone();
        value.preferences.instruction_bundles = self.instruction_bundles.clone();
        value.preferences.context.compaction_trigger_percent =
            self.compaction_percent.parse().ok()?;
        value.preferences.context.goal_turn_limit = self.goal_turns.parse().ok()?;
        value.preferences.chat_budget = self.chat_budget.policy().ok()?;
        for agent in &mut value.agents {
            agent.tail = self.tails.get(&agent.id)?.clone();
            if let Some(tail) = &mut agent.tail {
                tail.every_turns = self.tail_cadence.get(&agent.id)?.parse().ok()?;
                if !tail.valid() {
                    return None;
                }
            }
        }
        Some(value)
    }
    fn advance_operation(&mut self) {
        self.operation = self
            .operation
            .checked_add(1)
            .expect("context operation generation exhausted");
    }
    pub fn begin_save(&mut self) -> SaveCapture {
        self.advance_operation();
        self.pending = true;
        SaveCapture {
            operation: self.operation,
            edit: self.edit,
            revision: self.base.revision,
        }
    }
    pub fn save_current(&self, capture: SaveCapture) -> bool {
        self.pending
            && self.operation == capture.operation
            && self.base.revision == capture.revision
    }
    pub fn save_edit_current(&self, capture: SaveCapture) -> bool {
        self.save_current(capture) && self.edit == capture.edit && !self.composing
    }
    pub fn rejected(&mut self, capture: SaveCapture) {
        if self.save_current(capture) {
            self.pending = false;
            self.advance_operation();
        }
    }
    pub fn review_capture(&self) -> ReviewCapture {
        ReviewCapture {
            operation: self.operation,
            edit: self.edit,
            revision: self.base.revision,
        }
    }
    pub fn review_current(&self, capture: ReviewCapture) -> bool {
        !self.composing && self.review_capture() == capture
    }
    pub fn can_review(&self, reviewed: &Reviewed) -> bool {
        self.review_current(reviewed.capture) && reviewed.saved.revision >= self.base.revision
    }
    pub fn acknowledge(&mut self, saved: Configuration, edit: u64, form: bool) {
        let matched = form && self.edit == edit && !self.composing;
        // A late ACK never clears a newer edit, even after edit -> Undo -> equal bytes.
        if form {
            self.retained_after_ack = !matched;
        }
        if matched && self.chat_budget.policy() == Ok(saved.preferences.chat_budget) {
            self.budget_base = self.chat_budget.clone();
        } else if self.budget_base.policy() != Ok(saved.preferences.chat_budget) {
            self.budget_base = BudgetDraft::new(saved.preferences.chat_budget);
        }
        self.pending = false;
        self.advance_operation();
        if matched {
            self.common = saved.preferences.custom_instructions.clone();
            self.instruction_bundles = saved.preferences.instruction_bundles.clone();
            self.tails = saved
                .agents
                .iter()
                .map(|a| (a.id.clone(), a.tail.clone()))
                .collect();
            self.compaction_percent = saved
                .preferences
                .context
                .compaction_trigger_percent
                .to_string();
            self.goal_turns = saved.preferences.context.goal_turn_limit.to_string();
            for agent in &saved.agents {
                if let Some(tail) = &agent.tail {
                    self.retained_tails.insert(agent.id.clone(), tail.clone());
                    self.tail_cadence
                        .insert(agent.id.clone(), tail.every_turns.to_string());
                }
            }
        }
        self.base = saved;
    }
    pub fn select_instructions(
        &mut self,
        reference: kanto_contracts::extension_settings::ExtensionRef,
        selected: bool,
    ) {
        if self.pending || self.composing {
            return;
        }
        self.instruction_bundles.retain(|r| r.id != reference.id);
        if selected {
            self.instruction_bundles.push(reference);
        }
        self.edited();
    }
    pub fn review(&mut self, reviewed: &Reviewed) -> bool {
        if !self.can_review(reviewed) {
            return false;
        }
        let saved = reviewed.saved.clone();
        let budget_untouched = !self.budget_dirty() && !self.retained_after_ack;
        if self.budget_base.policy() != Ok(saved.preferences.chat_budget) {
            self.budget_base = BudgetDraft::new(saved.preferences.chat_budget);
        }
        if budget_untouched {
            self.chat_budget = self.budget_base.clone();
        }
        // Newly added profiles inherit the actually reviewed saved row. Existing
        // profile drafts, including disabled paths/numeric text, stay mounted.
        for agent in &saved.agents {
            self.tails
                .entry(agent.id.clone())
                .or_insert_with(|| agent.tail.clone());
            self.retained_tails
                .entry(agent.id.clone())
                .or_insert_with(|| agent.tail.clone().unwrap_or_default());
            self.tail_cadence
                .entry(agent.id.clone())
                .or_insert_with(|| {
                    agent
                        .tail
                        .clone()
                        .unwrap_or_default()
                        .every_turns
                        .to_string()
                });
        }
        self.base = saved;
        self.pending = false;
        self.advance_operation();
        self.edited();
        true
    }
    pub fn discard(&mut self) {
        if self.pending || self.composing {
            return;
        }
        let next = self
            .edit
            .checked_add(1)
            .expect("context edit generation exhausted");
        self.advance_operation();
        let operation = self.operation;
        *self = Self::new(self.base.clone());
        self.edit = next;
        self.operation = operation;
    }
}
#[cfg(test)]
mod budget_tests;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_text_scoped_save_and_newer_composition_survive_ack_and_discard() {
        let mut base = Configuration {
            revision: 7,
            ..Default::default()
        };
        base.preferences.display_name = "Unrelated".into();
        let mut draft = Draft::new(base.clone());
        draft.common = "  日本語 e\u{301}\r\nlast\n".into();
        draft.edited();
        let request = draft.request().unwrap();
        assert_eq!(
            request.preferences.display_name,
            base.preferences.display_name
        );
        assert_eq!(
            request.preferences.custom_instructions.as_bytes(),
            draft.common.as_bytes()
        );
        let edit = draft.edit;
        draft.common.push_str("IME");
        draft.edited();
        draft.composing = true;
        let mut saved = request;
        saved.revision += 1;
        draft.acknowledge(saved, edit, true);
        assert!(draft.common.ends_with("IME"));
        draft.discard();
        assert!(draft.common.ends_with("IME"));
        draft.composing = false;
        draft.discard();
        assert_eq!(draft.common, "  日本語 e\u{301}\r\nlast\n");
    }
    #[test]
    fn runtime_and_principal_aba_reject_old_context_ack_without_touching_chat_draft() {
        use dioxus::prelude::*;
        let mut dom = VirtualDom::new(|| {
            let mut app = use_signal(crate::models::AppState::default);
            use_hook(move || {
                app.write().chat.input = "日本 e\u{301}\r\n unsent\n".into();
                let source_a = crate::features::run_view::capture(app);
                app.write().runtime.selection_epoch = crate::features::draft::Edit::default();
                let source_b = crate::features::run_view::capture(app);
                app.write().runtime.selection_epoch = crate::features::draft::Edit::default();
                assert!(!source_a.runtime_current());
                assert!(!source_b.runtime_current());
                let source_a2 = crate::features::run_view::capture(app);
                app.write().auth.selection_epoch = crate::features::draft::Edit::default();
                app.write().auth.selection_epoch = crate::features::draft::Edit::default();
                assert!(!source_a2.runtime_current());
                assert_eq!(app.peek().chat.input, "日本 e\u{301}\r\n unsent\n");
            });
            rsx! {}
        });
        dom.rebuild_in_place();
    }
    #[test]
    fn invalid_numeric_intermediate_text_is_retained_across_immediate_ack() {
        let base = Configuration {
            revision: 1,
            ..Default::default()
        };
        let mut draft = Draft::new(base.clone());
        draft.compaction_percent = "".into();
        draft.edited();
        assert!(draft.dirty());
        assert!(draft.request().is_none());
        let mut saved = base;
        saved.revision = 2;
        draft.acknowledge(saved, draft.edit, false);
        assert_eq!(draft.compaction_percent, "");
        draft.compaction_percent = "81".into();
        draft.edited();
        assert_eq!(
            draft
                .request()
                .unwrap()
                .preferences
                .context
                .compaction_trigger_percent,
            81
        );
    }
    #[test]
    fn instruction_discovery_never_selects_and_immediate_ack_keeps_explicit_draft() {
        let base = Configuration {
            revision: 1,
            ..Default::default()
        };
        let mut draft = Draft::new(base.clone());
        assert!(draft.instruction_bundles.is_empty());
        let reference = kanto_contracts::extension_settings::ExtensionRef {
            id: "bundle".into(),
            revision: 3,
        };
        draft.select_instructions(reference.clone(), true);
        let mut saved = base;
        saved.revision += 1;
        draft.acknowledge(saved, draft.edit, false);
        assert_eq!(
            draft.request().unwrap().preferences.instruction_bundles,
            vec![reference.clone()]
        );
        draft.select_instructions(reference, false);
        assert!(draft.instruction_bundles.is_empty());
    }
    #[test]
    fn immediate_ack_does_not_save_or_discard_form_draft() {
        let base = Configuration {
            revision: 1,
            ..Default::default()
        };
        let mut draft = Draft::new(base.clone());
        draft.common = "draft".into();
        draft.edited();
        let mut saved = base;
        saved.revision = 2;
        saved.preferences.compaction = kanto_contracts::configuration::CompactionMode::Native;
        draft.acknowledge(saved, draft.edit, false);
        assert_eq!(draft.common, "draft");
        assert!(draft.dirty());
        assert_eq!(
            draft.request().unwrap().preferences.compaction,
            kanto_contracts::configuration::CompactionMode::Native
        );
    }
}
