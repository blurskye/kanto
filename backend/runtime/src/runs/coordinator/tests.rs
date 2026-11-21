use super::*;
use kanto_contracts::providers::wire::{ChatResponse, FinishReason};

#[test]
fn prompt_cache_identity_is_stable_and_scoped() {
    let key = cache_identity("runtime-a", "owner-a", "account-a", 42);
    assert_eq!(key.len(), 64);
    assert_eq!(key, cache_identity("runtime-a", "owner-a", "account-a", 42));
    for other in [
        cache_identity("runtime-b", "owner-a", "account-a", 42),
        cache_identity("runtime-a", "owner-b", "account-a", 42),
        cache_identity("runtime-a", "owner-a", "account-b", 42),
        cache_identity("runtime-a", "owner-a", "account-a", 43),
    ] {
        assert_ne!(key, other);
    }
    assert_ne!(
        cache_identity("ab", "c", "d", 1),
        cache_identity("a", "bc", "d", 1)
    );
}

#[test]
fn system_prompt_includes_user_and_agent_instructions() {
    let prompt = system_prompt(
        "Prefer short answers.",
        Some("Inspect files first.".into()),
        Some("You are Researcher, a durable teammate the user keeps.".into()),
    );
    assert!(prompt.contains("User instructions:\nPrefer short answers."));
    assert!(prompt.contains("Selected agent instructions:\nInspect files first."));
    assert!(prompt.contains("This thread belongs to a durable bot:\nYou are Researcher"));
    assert!(prompt.contains("externally observable boundary"));
    assert!(prompt.contains("Batch independent tool calls"));
    assert!(prompt.contains("choices that depend on unseen results"));
    assert!(prompt.contains("smallest root-cause change"));
    assert!(prompt.contains("Run focused checks"));
    assert!(!prompt.contains("work ledger"));
    assert!(!prompt.contains("Set a concise chat title"));
    assert!(!prompt.contains("Save durable memory"));
    assert!(system_prompt("", None, None).split_whitespace().count() < 130);
}

#[test]
fn plan_mode_is_explicit_compact_and_non_mutating() {
    use kanto_contracts::runs::AgentRunMode;
    assert_eq!(mode_instructions(AgentRunMode::Build), "");
    let prompt = mode_instructions(AgentRunMode::Plan);
    for required in [
        "Planning mode:",
        "decision-complete",
        "captured access scope",
        "otherwise present the plan as text",
        "Do not edit files",
        "run commands, or delegate work",
        "do not ask whether to proceed",
    ] {
        assert!(prompt.contains(required));
    }
    assert!(prompt.split_whitespace().count() < 60);
}

#[test]
fn detects_short_repeated_tool_cycles_without_stopping_the_run() {
    let values = |items: &[&str]| {
        items
            .iter()
            .map(|value| (*value).to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(repeated_tool_cycle(&values(&["a", "a"])), None);
    assert_eq!(repeated_tool_cycle(&values(&["a", "a", "a"])), Some(1));
    assert_eq!(
        repeated_tool_cycle(&values(&["a", "b", "a", "b", "a", "b"])),
        Some(2)
    );
    assert_eq!(
        repeated_tool_cycle(&values(&["a", "b", "c", "a", "b", "c", "a", "b", "c"])),
        Some(3)
    );
    assert_eq!(
        repeated_tool_cycle(&values(&["a", "b", "c", "a", "b", "c", "a", "b", "d"])),
        None
    );
    assert!(loop_recovery_prompt(3).contains("Do not repeat this cycle"));
}

#[test]
fn selected_model_is_not_silently_replaced_by_provider_fallback() {
    let mut models = vec!["ling".into(), "mimo".into()];
    restrict_to_selected_model(
        "opencode-free",
        &mut models,
        Some("opencode-free"),
        Some("ling"),
    )
    .unwrap();
    assert_eq!(models, vec!["ling"]);
}

#[test]
fn promotes_reasoning_when_provider_returns_no_answer_channel() {
    let mut turn = AgentTurn {
        replay: None,
        context_tokens: None,
        response: ChatResponse {
            finish_reason: None,
            text: String::new(),
            tool_calls: vec![],
            ..Default::default()
        },
        thinking: "Hello again!".into(),
        finish_reason: Some(FinishReason::Stop),
    };
    assert!(promote_orphaned_thinking(&mut turn));
    assert_eq!(turn.response.text, "Hello again!");
    assert!(turn.thinking.is_empty());
}

#[test]
fn truncated_reasoning_is_not_promoted_to_an_answer() {
    let mut turn = AgentTurn {
        response: ChatResponse {
            finish_reason: None,
            text: String::new(),
            tool_calls: vec![],
            ..Default::default()
        },
        replay: None,
        context_tokens: None,
        thinking: "unfinished internal reasoning".into(),
        finish_reason: Some(FinishReason::Length),
    };
    assert!(!promote_orphaned_thinking(&mut turn));
    assert!(turn.response.text.is_empty());
}

#[test]
fn unknown_finish_reasoning_is_not_promoted_to_an_answer() {
    let mut turn = AgentTurn {
        response: ChatResponse {
            finish_reason: None,
            text: String::new(),
            tool_calls: vec![],
            ..Default::default()
        },
        replay: None,
        context_tokens: None,
        thinking: "unfinished internal reasoning".into(),
        finish_reason: Some(FinishReason::Other("unrecognized_future_state".into())),
    };
    assert!(!promote_orphaned_thinking(&mut turn));
    assert!(turn.response.text.is_empty());
}

/// Execution errors settle through one typed decision: cancellation and
/// runtime interruption stay distinct from an ordinary failure so shutdown
/// never fabricates completion or rewrites a durable cancellation.
#[test]
fn execution_errors_map_to_one_terminal_decision() {
    use crate::runs::lifecycle::TerminalStatus;
    assert_eq!(
        terminal_for_run_error(&RunCancelled.into()),
        TerminalStatus::Cancelled
    );
    assert_eq!(
        terminal_for_run_error(&crate::runs::cancellation::RuntimeStopping.into()),
        TerminalStatus::Interrupted
    );
    assert_eq!(
        terminal_for_run_error(&anyhow::anyhow!("provider stream failed")),
        TerminalStatus::Failed
    );
}

#[test]
fn secret_prompt_line_lists_names_and_never_values() {
    assert_eq!(super::secret_prompt_line(&[]), None);
    let line =
        super::secret_prompt_line(&["GITHUB_TOKEN".to_owned(), "NPM_TOKEN".to_owned()]).unwrap();
    assert!(line.contains("GITHUB_TOKEN, NPM_TOKEN"));
    assert!(line.contains(
        "Use secrets through shell.execute({secrets:[...]}). Never print, write or send their values."
    ));
    assert!(!line.contains('\n'));
}
