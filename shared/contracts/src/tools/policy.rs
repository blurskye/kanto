//! Settings intent, never a grant to an executor. Existing runtime authority is an upper bound.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleChoice {
    Allow,
    Block,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolRule {
    pub tool: String,
    pub enabled: bool,
    pub granted: bool,
    pub rule: RuleChoice,
    /// None adds no restriction; empty explicitly permits no targets.
    pub projects: Option<Vec<String>>,
    /// Canonical descriptor-relative path prefixes, not globs or cwd confinement.
    pub paths: Option<Vec<String>>,
    /// Exact executable identities measured by the protected supervisor.
    pub programs: Option<Vec<String>>,
    /// Exact lower-case hosts measured at dispatch; redirects must be checked too.
    pub hosts: Option<Vec<String>>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolPolicy {
    pub rules: Vec<ToolRule>,
    #[serde(default = "on")]
    pub internet: bool,
}

fn on() -> bool {
    true
}

impl Default for ToolPolicy {
    fn default() -> Self {
        Self {
            rules: Vec::new(),
            internet: on(),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolPolicyView {
    /// Public built-in tool identities supported by the selected runtime.
    pub tools: Vec<String>,
    pub revision: i64,
    pub policy: ToolPolicy,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveToolPolicy {
    pub expected_revision: i64,
    pub policy: ToolPolicy,
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_save_and_load_share_the_rule_wire_format() {
        let request: SaveToolPolicy = serde_json::from_str(
            r#"{"expected_revision":3,"policy":{"internet":false,"rules":[{"tool":"file_write","enabled":true,"granted":true,"rule":"block","projects":null,"paths":null,"programs":null,"hosts":null}]}}"#,
        )
        .unwrap();
        let view = ToolPolicyView {
            revision: 4,
            tools: vec!["file_write".into()],
            policy: request.policy.clone(),
        };
        let wire = serde_json::to_value(view).unwrap();
        assert_eq!(wire["policy"]["rules"][0]["rule"], "block");
        assert_eq!(wire["policy"]["internet"], false);
        assert_eq!(
            serde_json::from_value::<ToolPolicyView>(wire)
                .unwrap()
                .policy,
            request.policy
        );
    }

    #[test]
    fn rejects_claimed_authority_and_distinguishes_disabled_from_ungranted() {
        assert!(serde_json::from_str::<SaveToolPolicy>(
            r#"{"expected_revision":0,"policy":{"rules":[]},"principal":"admin"}"#
        )
        .is_err());
        let mut r = ToolRule {
            tool: "file_read".into(),
            enabled: true,
            granted: false,
            rule: RuleChoice::Allow,
            projects: None,
            paths: Some(vec![]),
            programs: None,
            hosts: None,
        };
        for (choice, wire) in [(RuleChoice::Allow, "allow"), (RuleChoice::Block, "block")] {
            r.rule = choice;
            let json = serde_json::to_value(&r).unwrap();
            assert_eq!(json["rule"], wire);
            assert_eq!(serde_json::from_value::<ToolRule>(json).unwrap(), r);
        }
    }
}
