use super::dispatch::HookEvent;
use anyhow::{ensure, Result};
use kanto_contracts::hooks::*;

pub(crate) fn matches(draft: &HookDraft, event: &HookEvent) -> Result<bool> {
    // A committed file edit is the one specialized after-tool event. Parent
    // emits ONE event ID, not both callbacks for the same registration.
    if draft.event != event.kind
        && !(draft.event == HookEventKind::AfterTool && event.kind == HookEventKind::AfterFileEdit)
    {
        return Ok(false);
    }
    if !draft.filter.tool_kinds.is_empty()
        && !event
            .tool_kind
            .as_ref()
            .is_some_and(|tool| draft.filter.tool_kinds.contains(tool))
    {
        return Ok(false);
    }
    if !draft.filter.outcomes.is_empty()
        && !event
            .original_outcome
            .is_some_and(|outcome| draft.filter.outcomes.contains(&outcome))
    {
        return Ok(false);
    }
    if !draft.filter.file_globs.is_empty() {
        ensure!(event.file_targets_observable || draft.failure_policy != HookFailurePolicy::Required,
            "Required file-filter gate has unobservable targets. Reject engine/effect, never silently bypass.");
        let Some(target) = event
            .file_target
            .as_ref()
            .or_else(|| event.file.as_ref().map(|file| &file.target))
        else {
            return Ok(false);
        };
        let mut matched = false;
        for pattern in &draft.filter.file_globs {
            let glob = globset::GlobBuilder::new(pattern)
                .literal_separator(true)
                .build()?
                .compile_matcher();
            matched |= glob.is_match(&target.path);
        }
        if !matched {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unobservable_required_targets_fail_closed_and_cancellation_is_distinct() {
        let draft = crate::hooks::tests::draft(HookEventKind::BeforeTool);
        let mut draft = draft;
        draft.filter.file_globs = vec!["**/*.rs".into()];
        let mut event = crate::hooks::tests::event(HookEventKind::BeforeTool);
        event.file_targets_observable = false;
        assert!(matches(&draft, &event).is_err());
        event.file_targets_observable = true;
        assert!(!matches(&draft, &event).unwrap());
        draft.event = HookEventKind::AfterTool;
        draft.failure_policy = HookFailurePolicy::Warn;
        draft.filter.file_globs.clear();
        draft.filter.outcomes = vec![HookOriginalOutcome::Failed];
        event.kind = HookEventKind::AfterTool;
        event.original_outcome = Some(HookOriginalOutcome::Cancelled);
        assert!(!matches(&draft, &event).unwrap());
    }
    #[test]
    fn after_edit_is_a_specialization_not_a_second_registration() {
        let mut draft = crate::hooks::tests::draft(HookEventKind::AfterTool);
        draft.failure_policy = HookFailurePolicy::Warn;
        let event = crate::hooks::tests::event(HookEventKind::AfterFileEdit);
        assert!(matches(&draft, &event).unwrap());
    }
}
