//! Local schedule editors. Refresh/CAS never replaces a mounted unsaved draft.
use super::*;
use crate::features::draft::Activity;
use kanto_contracts::hooks::HookOriginalOutcome;

#[derive(Clone)]
pub(super) struct Draft {
    pub id: String,
    pub baseline: Option<ScheduleView>,
    pub definition: ScheduleDefinition,
    pub activity: Activity,
    pub pending: bool,
    pub notice: Option<String>,
    pub conflict: Option<Conflict>,
    pub numbers: [String; 4],
    pub once: String,
    pub manual: Option<RunScheduleNow>,
    pub unconfirmed_save: Option<SaveSchedule>,
    // Renderer-normalized value -> exact observed bytes. The native editor owns
    // Undo ordering; this projection only restores line endings on its events.
    pub prompt_variants: std::collections::BTreeMap<String, String>,
}
impl Draft {
    pub fn new(id: String, view: Option<ScheduleView>) -> Self {
        let definition =
            view.as_ref()
                .map(|v| v.definition.clone())
                .unwrap_or(ScheduleDefinition {
                    name: String::new(),
                    prompt: String::new(),
                    project_directory_id: None,
                    bot_id: None,
                    agent_id: None,
                    selection: ScheduleSelection::Direct {
                        provider_id: String::new(),
                        account_id: String::new(),
                        model_id: String::new(),
                    },
                    access_scope: AccessScope::ReadOnly,
                    timing: ScheduleTiming::Daily {
                        timezone: "UTC".into(),
                        hour: 9,
                        minute: 0,
                        ambiguous: AmbiguousTime::Earlier,
                        gap: GapTime::Skip,
                    },
                    overlap: OverlapPolicy::SkipWhileActive,
                    missed: MissedPolicy::Skip { grace_seconds: 60 },
                    limits: TaskLimits {
                        model_attempts: 0,
                        tool_calls: 0,
                        parallel_workers: 0,
                        elapsed_seconds: 0,
                    },
                    paused: true,
                    workflow: None,
                });
        let numbers = if view.is_some() {
            [
                definition.limits.model_attempts.to_string(),
                definition.limits.tool_calls.to_string(),
                definition.limits.parallel_workers.to_string(),
                definition.limits.elapsed_seconds.to_string(),
            ]
        } else {
            Default::default()
        };
        let once = match definition.timing {
            ScheduleTiming::Once { at, .. } => at.to_string(),
            _ => String::new(),
        };
        let mut prompt_variants = std::collections::BTreeMap::new();
        prompt_variants.insert(display_text(&definition.prompt), definition.prompt.clone());
        Self {
            id,
            baseline: view,
            definition,
            activity: Default::default(),
            pending: false,
            notice: None,
            conflict: None,
            numbers,
            once,
            manual: None,
            unconfirmed_save: None,
            prompt_variants,
        }
    }
    pub fn revision(&self) -> i64 {
        self.baseline.as_ref().map(|v| v.revision).unwrap_or(0)
    }
    pub fn request(&self) -> Result<SaveSchedule, String> {
        let mut definition = self.definition.clone();
        let parse = |s: &str| {
            s.parse::<u32>()
                .map_err(|_| "Enter each limit as a whole number.".to_owned())
        };
        definition.limits = TaskLimits {
            model_attempts: parse(&self.numbers[0])?,
            tool_calls: parse(&self.numbers[1])?,
            parallel_workers: parse(&self.numbers[2])?
                .try_into()
                .map_err(|_| "Worker limit must be at most 65535.".to_owned())?,
            elapsed_seconds: parse(&self.numbers[3])?,
        };
        if let ScheduleTiming::Once { timezone, .. } = &definition.timing {
            definition.timing = ScheduleTiming::Once {
                at: self
                    .once
                    .parse()
                    .map_err(|_| "Choose a date and time.".to_owned())?,
                timezone: timezone.clone(),
            };
        }
        Ok(SaveSchedule {
            id: self.id.clone(),
            expected_revision: self.revision(),
            definition,
        })
    }
    pub fn dirty(&self) -> bool {
        self.request().map_or(true, |r| {
            self.baseline
                .as_ref()
                .is_none_or(|v| v.definition != r.definition)
        })
    }
    /// ACK updates only the baseline/revision. Edits typed after dispatch remain.
    pub fn accepted(&mut self, view: ScheduleView) {
        self.baseline = Some(view);
        self.pending = false;
        self.unconfirmed_save = None;
        self.notice = None;
    }
    pub fn changed(&mut self) {
        self.activity.edited();
    }
    pub fn observe_prompt(&mut self, normalized: String) {
        let exact = self
            .prompt_variants
            .get(&normalized)
            .cloned()
            .unwrap_or_else(|| input_text(&self.definition.prompt, &normalized));
        self.prompt_variants.insert(normalized, exact.clone());
        self.definition.prompt = exact;
        self.changed();
    }
}
/// Outcome choices for a project-work trigger, in the order they are shown.
pub(super) const PROJECT_WORK_OUTCOMES: [(HookOriginalOutcome, &str); 4] = [
    (HookOriginalOutcome::Succeeded, "Succeeded"),
    (HookOriginalOutcome::Failed, "Failed"),
    (HookOriginalOutcome::Cancelled, "Cancelled"),
    (HookOriginalOutcome::Unknown, "Interrupted or unknown"),
];
/// Toggling keeps the fixed display order and never duplicates an outcome.
pub(super) fn with_outcome(
    current: &[HookOriginalOutcome],
    outcome: HookOriginalOutcome,
    selected: bool,
) -> Vec<HookOriginalOutcome> {
    PROJECT_WORK_OUTCOMES
        .iter()
        .map(|(choice, _)| *choice)
        .filter(|choice| {
            if *choice == outcome {
                selected
            } else {
                current.contains(choice)
            }
        })
        .collect()
}
#[derive(Clone)]
pub(super) struct Conflict {
    pub latest: ScheduleView,
    pub local: ScheduleDefinition,
    pub merged: ScheduleDefinition,
    pub fields: Vec<&'static str>,
}
impl Conflict {
    pub fn new(base: &ScheduleDefinition, local: ScheduleDefinition, latest: ScheduleView) -> Self {
        let mut merged = latest.definition.clone();
        let mut fields = Vec::new();
        macro_rules! merge {
            ($field:ident) => {
                if local.$field != base.$field {
                    if latest.definition.$field == base.$field
                        || latest.definition.$field == local.$field
                    {
                        merged.$field = local.$field.clone();
                    } else {
                        fields.push(stringify!($field));
                    }
                }
            };
        }
        merge!(name);
        merge!(prompt);
        merge!(project_directory_id);
        merge!(bot_id);
        merge!(agent_id);
        merge!(selection);
        merge!(access_scope);
        merge!(timing);
        merge!(overlap);
        merge!(missed);
        merge!(limits);
        merge!(paused);
        Self {
            latest,
            local,
            merged,
            fields,
        }
    }
    pub fn without_baseline(local: ScheduleDefinition, latest: ScheduleView) -> Self {
        let mut fields = Vec::new();
        macro_rules! compare {($($field:ident),*)=>{$(if local.$field!=latest.definition.$field {fields.push(stringify!($field));})*};}
        compare!(
            name,
            prompt,
            project_directory_id,
            bot_id,
            agent_id,
            selection,
            access_scope,
            timing,
            overlap,
            missed,
            limits,
            paused
        );
        Self {
            merged: latest.definition.clone(),
            latest,
            local,
            fields,
        }
    }
    pub fn choose(&mut self, field: &str, local: bool) {
        macro_rules! choose {($($f:ident),*)=>{match field {$ (stringify!($f)=>self.merged.$f=if local {self.local.$f.clone()} else {self.latest.definition.$f.clone()},)* _=>return}};}
        choose!(
            name,
            prompt,
            project_directory_id,
            bot_id,
            agent_id,
            selection,
            access_scope,
            timing,
            overlap,
            missed,
            limits,
            paused
        );
        self.fields.retain(|f| *f != field);
    }
}
/// WebView textarea exposes normalized LF. Preserve an unchanged loaded CRLF
/// buffer byte-for-byte; on a real edit retain unchanged prefix/suffix bytes and
/// use the existing line-ending convention only for newly inserted line breaks.
pub(super) fn display_text(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}
pub(super) fn input_text(old: &str, new: &str) -> String {
    let normalized = display_text(old);
    if normalized == new {
        return old.to_owned();
    }
    if !old.contains('\r') {
        return new.to_owned();
    }
    let old_chars: Vec<char> = normalized.chars().collect();
    let new_chars: Vec<char> = new.chars().collect();
    let prefix = old_chars
        .iter()
        .zip(&new_chars)
        .take_while(|(a, b)| a == b)
        .count();
    let suffix = old_chars[prefix..]
        .iter()
        .rev()
        .zip(new_chars[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut offsets = vec![0];
    let mut iter = old.char_indices().peekable();
    while let Some((offset, ch)) = iter.next() {
        let mut end = offset + ch.len_utf8();
        if ch == '\r' && iter.peek().is_some_and(|(_, c)| *c == '\n') {
            end = iter.next().unwrap().0 + 1;
        }
        offsets.push(end);
    }
    let start = offsets[prefix];
    let end = offsets[old_chars.len() - suffix];
    let inserted = new_chars[prefix..new_chars.len() - suffix]
        .iter()
        .collect::<String>();
    let inserted = if old.contains("\r\n") {
        inserted.replace('\n', "\r\n")
    } else {
        inserted.replace('\n', "\r")
    };
    format!("{}{}{}", &old[..start], inserted, &old[end..])
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unicode_crlf_trailing_lines_and_no_edit_normalization_preserved() {
        let old = " α\r\n你好\n\n";
        assert_eq!(input_text(old, " α\n你好\n\n"), old);
        assert_eq!(input_text(old, " α\n你们好\n\n"), " α\r\n你们好\n\n");
        assert_eq!(input_text(old, " β\n你好\n\n"), " β\r\n你好\n\n");
    }
    #[test]
    fn conflict_merges_only_disjoint_fields_with_explicit_choice_for_prompt() {
        let draft = Draft::new("id".into(), None);
        let base = draft.definition.clone();
        let mut local = base.clone();
        local.prompt = "local\r\n".into();
        local.name = "changed locally".into();
        let mut durable = base.clone();
        durable.prompt = "remote α\n".into();
        durable.paused = false;
        let latest = ScheduleView {
            id: "id".into(),
            revision: 2,
            definition: durable.clone(),
            retired: false,
            next_at: None,
            last: None,
            support_reason: None,
        };
        let mut conflict = Conflict::new(&base, local.clone(), latest);
        assert_eq!(conflict.fields, vec!["prompt"]);
        assert_eq!(conflict.merged.name, local.name);
        assert!(!conflict.merged.paused);
        conflict.choose("prompt", true);
        assert!(conflict.fields.is_empty());
        assert_eq!(conflict.merged.prompt, local.prompt);
    }
    #[test]
    fn lost_create_ack_keeps_original_save_and_requires_explicit_unknown_base_resolution() {
        let mut draft = Draft::new("id".into(), None);
        let mut initial = draft.definition.clone();
        initial.name = "Original".into();
        initial.prompt = "original\r\n".into();
        draft.unconfirmed_save = Some(SaveSchedule {
            id: "id".into(),
            expected_revision: 0,
            definition: initial.clone(),
        });
        draft.definition.prompt = "newer local α\r\n".into();
        draft.changed();
        assert_eq!(
            draft.unconfirmed_save.as_ref().unwrap().definition.prompt,
            "original\r\n"
        );
        let latest = ScheduleView {
            id: "id".into(),
            revision: 2,
            definition: initial.clone(),
            retired: false,
            next_at: None,
            last: None,
            support_reason: None,
        };
        let mut conflict = Conflict::without_baseline(draft.definition.clone(), latest);
        assert!(conflict.fields.contains(&"prompt"));
        assert_eq!(conflict.merged.prompt, initial.prompt);
        conflict.choose("prompt", true);
        assert_eq!(conflict.merged.prompt, "newer local α\r\n");
    }
    #[test]
    fn native_undo_events_restore_exact_previously_observed_mixed_line_endings() {
        let mut draft = Draft::new("id".into(), None);
        draft.definition.prompt = "α\r\nβ\nγ\r".into();
        draft.prompt_variants.insert(
            display_text(&draft.definition.prompt),
            draft.definition.prompt.clone(),
        );
        draft.observe_prompt("α\nB\nγ\n".into());
        let intermediate = draft.definition.prompt.clone();
        draft.observe_prompt("α\nBγ\n".into());
        draft.observe_prompt("α\nB\nγ\n".into());
        assert_eq!(draft.definition.prompt, intermediate);
        draft.observe_prompt("α\nβ\nγ\n".into());
        assert_eq!(draft.definition.prompt, "α\r\nβ\nγ\r");
    }
    #[test]
    fn acknowledgement_preserves_newer_typing_ime_and_unknown_manual_identity() {
        let mut draft = Draft::new("id".into(), None);
        draft.manual = Some(RunScheduleNow {
            target: ScheduleMutation {
                id: "id".into(),
                expected_revision: 1,
            },
            operation_id: "same-unknown".into(),
        });
        let token = draft.activity.edit.clone();
        draft.definition.prompt = "newer α\r\n".into();
        draft.changed();
        draft.activity.composition(true);
        let saved = ScheduleView {
            id: "id".into(),
            revision: 1,
            definition: Draft::new("id".into(), None).definition,
            retired: false,
            next_at: None,
            last: None,
            support_reason: None,
        };
        draft.accepted(saved);
        assert_eq!(draft.definition.prompt, "newer α\r\n");
        assert!(draft.activity.composing);
        assert!(!draft.activity.accepts(&token));
        assert_eq!(draft.manual.as_ref().unwrap().operation_id, "same-unknown");
    }
    #[test]
    fn project_work_outcomes_keep_display_order_without_duplicates() {
        let chosen = with_outcome(
            &[HookOriginalOutcome::Unknown],
            HookOriginalOutcome::Succeeded,
            true,
        );
        assert_eq!(
            chosen,
            vec![HookOriginalOutcome::Succeeded, HookOriginalOutcome::Unknown]
        );
        assert_eq!(
            with_outcome(&chosen, HookOriginalOutcome::Succeeded, true),
            chosen
        );
        assert_eq!(
            with_outcome(&chosen, HookOriginalOutcome::Unknown, false),
            vec![HookOriginalOutcome::Succeeded]
        );
    }
    #[test]
    fn new_editor_paused_and_no_default_budget() {
        let draft = Draft::new("id".into(), None);
        assert!(draft.definition.paused);
        assert!(draft.request().is_err());
    }
}
