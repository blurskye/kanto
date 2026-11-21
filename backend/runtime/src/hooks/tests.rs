use kanto_contracts::hooks::*;
pub(crate) fn draft(event: HookEventKind) -> HookDraft {
    HookDraft {
        schema_version: HOOK_SCHEMA_VERSION,
        name: "Fixture hook".into(),
        event,
        scope: HookScope::Machine,
        filter: HookFilter::default(),
        action: HookAction::Check {
            check: HookCheck::FileExists {
                directory_id: "directory".into(),
                path: "source.rs".into(),
            },
        },
        timeout_seconds: 30,
        failure_policy: if event.is_gate() {
            HookFailurePolicy::Required
        } else {
            HookFailurePolicy::Warn
        },
        order: 0,
    }
}
pub(crate) fn event(kind: HookEventKind) -> super::dispatch::HookEvent {
    super::dispatch::HookEvent {
        id: "event".into(),
        kind,
        origin: super::dispatch::HookOrigin::Native,
        tool_kind: Some("file_patch".into()),
        file: None,
        file_target: None,
        intent_fingerprint: None,
        file_targets_observable: true,
        original_outcome: (!kind.is_gate()).then_some(HookOriginalOutcome::Succeeded),
        needs_you: None,
    }
}
#[test]
fn file_filtered_reads_are_refused_before_admission() {
    for event in [HookEventKind::BeforeTool, HookEventKind::AfterTool] {
        let mut draft = draft(event);
        draft.filter.tool_kinds = vec!["file_read".into()];
        draft.filter.file_globs = vec!["src/**".into()];
        assert!(super::validation::validate(&draft).is_err());
        let installation = super::HookInstallation {
            events: vec![event],
            ..Default::default()
        };
        assert!(!super::support(&draft, &installation).available);
        draft.filter.tool_kinds = vec!["file_patch".into()];
        super::validation::validate(&draft).unwrap();
    }
}

#[test]
fn disabled_import_intent_has_no_enable_or_authority_fields() {
    let mut value = serde_json::to_value(draft(HookEventKind::BeforeRun)).unwrap();
    value["enabled"] = true.into();
    assert!(serde_json::from_value::<HookDraft>(value).is_err());
}
#[test]
fn bounds_order_filters_and_failure_policy_are_validated_at_runtime() {
    let mut draft = draft(HookEventKind::AfterFileEdit);
    draft.failure_policy = HookFailurePolicy::Required;
    assert!(super::validation::validate(&draft).is_err());
    draft.failure_policy = HookFailurePolicy::Warn;
    draft.timeout_seconds = 301;
    assert!(super::validation::validate(&draft).is_err());
    draft.timeout_seconds = 30;
    draft.filter.file_globs = vec!["../outside/*".into()];
    assert!(super::validation::validate(&draft).is_err());
    draft.filter.file_globs = vec!["**/*.rs".into()];
    assert!(super::validation::validate(&draft).is_ok());
    assert!(!super::support(&draft, &super::HookInstallation::default()).available);
}
