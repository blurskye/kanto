//! Configured restrictions intersect actual authority. Never claims shell confinement from cwd.
use crate::{
    identity::Principal,
    storage::db::{
        queries::{credentials::named as authority, tool_policy_settings as q},
        Database,
    },
};
use kanto_contracts::tools::policy::*;

#[derive(Debug)]
pub(crate) struct BlockedByRule;

impl std::fmt::Display for BlockedByRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Blocked by your rule")
    }
}

impl std::error::Error for BlockedByRule {}

#[derive(Clone)]
pub struct ToolPolicies {
    database: Database,
}
/// Backend-only measurements. Populate at the effect owner, never from public requests.
pub struct MeasuredEffect<'a> {
    pub project: Option<&'a str>,
    pub path: Option<&'a str>,
    pub program: Option<&'a str>,
    pub host: Option<&'a str>,
    pub path_confined: bool,
    pub program_confined: bool,
    pub network_confined: bool,
}
impl ToolPolicies {
    pub fn new(database: Database) -> Self {
        Self { database }
    }
    pub async fn load(&self, principal: &Principal) -> anyhow::Result<ToolPolicyView> {
        anyhow::ensure!(
            principal.is_admin(),
            "Tool settings require administrator access."
        );
        let mut tx = self.database.transaction().await?;
        authority::authorize(&mut tx, principal.user_id(), None, true).await?;
        let mut view = q::load(&mut tx, principal.user_id()).await?;
        tx.commit().await?;
        view.tools = crate::tools::registry::supported_tool_names();
        Ok(view)
    }
    pub async fn save(
        &self,
        principal: &Principal,
        request: SaveToolPolicy,
    ) -> anyhow::Result<ToolPolicyView> {
        anyhow::ensure!(
            principal.is_admin(),
            "Tool settings require administrator access."
        );
        validate(&request.policy)?;
        let mut tx = self.database.write_transaction().await?;
        authority::authorize(&mut tx, principal.user_id(), None, true).await?;
        let mut view = q::save(&mut tx, principal.user_id(), &request).await?;
        tx.commit().await?;
        view.tools = crate::tools::registry::supported_tool_names();
        Ok(view)
    }
    /// Common admission calls inside its existing writer; never supplied by public intent.
    pub async fn capture(
        tx: &mut crate::storage::db::Transaction<'_>,
        principal: &str,
        project: Option<&str>,
    ) -> anyhow::Result<ToolPolicyView> {
        authority::authorize(tx, principal, project, false).await?;
        q::load(tx, principal).await
    }
    /// Call AFTER current run/directory/cancellation/budget checks, immediately before every effect.
    /// Absent explicit rule preserves the old executor's policy; it never supplies a grant.
    pub async fn require(
        &self,
        principal: &str,
        captured_revision: i64,
        tool: &str,
        effect: &MeasuredEffect<'_>,
    ) -> anyhow::Result<()> {
        self.checked(principal, captured_revision, effect.project, |policy| {
            intersect(policy, tool, effect)
        })
        .await
    }
    /// The saved policy, after the checks `require` makes first. A call
    /// that measures many paths takes this once and asks [`intersect`] about each.
    pub async fn snapshot(
        &self,
        principal: &str,
        project: Option<&str>,
        captured_revision: i64,
    ) -> anyhow::Result<ToolPolicy> {
        self.checked(principal, captured_revision, project, |policy| {
            Ok(policy.clone())
        })
        .await
    }
    /// A skill folder read lies outside every project, so a saved project or
    /// path restriction on the tool does not apply to it. The tool must still
    /// be enabled, granted and allowed, and the revision must be current.
    pub async fn require_skill_read(
        &self,
        principal: &str,
        captured_revision: i64,
        tool: &str,
        project: Option<&str>,
    ) -> anyhow::Result<()> {
        self.checked(principal, captured_revision, project, |policy| match policy
            .rules
            .iter()
            .find(|r| r.tool == tool)
        {
            Some(rule) => ensure_usable(rule),
            None => Ok(()),
        })
        .await
    }
    pub(crate) async fn require_rule(
        &self,
        principal: &str,
        project: Option<&str>,
        captured_revision: i64,
        tool: &str,
    ) -> anyhow::Result<()> {
        self.checked(principal, captured_revision, project, |policy| {
            check_rule(policy.rules.iter().find(|rule| rule.tool == tool))
        })
        .await
    }

    /// Loads the saved policy once, runs `check` on it, and commits the read.
    async fn checked<T>(
        &self,
        principal: &str,
        captured_revision: i64,
        project: Option<&str>,
        check: impl FnOnce(&ToolPolicy) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let mut tx = self.database.transaction().await?;
        authority::authorize(&mut tx, principal, project, false).await?;
        let view = q::load(&mut tx, principal).await?;
        anyhow::ensure!(
            view.revision == captured_revision,
            "Tool permissions changed since admission; admit fresh intent."
        );
        let value = check(&view.policy)?;
        tx.commit().await?;
        Ok(value)
    }
    pub(crate) async fn current_bot(
        &self,
        request: &crate::runs::context::AdmittedRunRequest,
    ) -> anyhow::Result<Option<kanto_contracts::bots::Bot>> {
        if request.connector_delegation.is_some() {
            return Ok(None);
        }
        let Some(bot) = request.bot_id.as_deref() else {
            return Ok(None);
        };
        let principal = request
            .execution_principal
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Bot does not belong to this account."))?;
        crate::storage::db::queries::bots::by_id(&self.database, principal, bot)
            .await?
            .map(Some)
            .ok_or_else(|| anyhow::anyhow!("This chat's bot no longer exists."))
    }

    pub(crate) async fn bot_tool_scopes(
        &self,
        request: &crate::runs::context::AdmittedRunRequest,
        call: &kanto_contracts::providers::wire::ToolCall,
    ) -> anyhow::Result<Vec<kanto_contracts::bots::BotScope>> {
        use crate::policy::access::{call_effect, Effect};
        use kanto_contracts::bots::BotScope;
        let effect = call_effect(call);
        if !matches!(effect, Effect::ScopedFileEdit | Effect::SandboxedCommand) {
            return Ok(Vec::new());
        }
        let Some(bot) = self.current_bot(request).await? else {
            return Ok(Vec::new());
        };
        let mut asks = Vec::new();
        if effect == Effect::SandboxedCommand && bot.ask_first.contains(&BotScope::Commands) {
            asks.push(BotScope::Commands);
        }
        if let Some(project) = request.project_directory_id() {
            let specific = BotScope::Project(project.to_owned());
            if bot.ask_first.contains(&specific) {
                asks.push(specific);
            } else if bot.ask_first.contains(&BotScope::AllProjects) {
                asks.push(BotScope::AllProjects);
            }
        }
        Ok(asks)
    }

    /// The effect owner rechecks the exact call's grants just before starting.
    pub(crate) async fn require_bot(
        &self,
        run: &str,
        request: &crate::runs::context::AdmittedRunRequest,
        call: &kanto_contracts::providers::wire::ToolCall,
    ) -> anyhow::Result<()> {
        use crate::storage::db::queries::runs::bot_asks;
        use kanto_contracts::bots::BotAskAnswer;
        let scopes = self.bot_tool_scopes(request, call).await?;
        if !scopes.is_empty() {
            let mut tx = self.database.transaction().await?;
            for scope in &scopes {
                anyhow::ensure!(
                    bot_asks::find_in(&mut tx, run, Some(&call.id), scope)
                        .await?
                        .and_then(|ask| ask.answer)
                        == Some(BotAskAnswer::Allowed),
                    crate::runs::bot_asks::DENIED
                );
            }
        }
        Ok(())
    }
}
pub fn validate(policy: &ToolPolicy) -> anyhow::Result<()> {
    anyhow::ensure!(policy.rules.len() <= 256, "Too many tool rules.");
    let mut names = std::collections::BTreeSet::new();
    for r in &policy.rules {
        anyhow::ensure!(
            !r.tool.is_empty()
                && r.tool.len() <= 512
                && r.tool
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
                && names.insert(&r.tool),
            "Invalid or duplicate tool identity."
        );
        for list in [&r.projects, &r.paths, &r.programs, &r.hosts]
            .into_iter()
            .flatten()
        {
            anyhow::ensure!(
                list.len() <= 128
                    && list
                        .iter()
                        .all(|s| !s.is_empty() && s.len() <= 4096 && !s.contains('\0')),
                "Invalid rule targets."
            );
        }
        if let Some(paths) = &r.paths {
            anyhow::ensure!(
                paths.iter().all(|p| relative_path(p)),
                "Paths must be normalized project-relative prefixes."
            );
        }
        if let Some(hosts) = &r.hosts {
            anyhow::ensure!(
                hosts
                    .iter()
                    .all(|h| h.bytes().all(|b| b.is_ascii_lowercase()
                        || b.is_ascii_digit()
                        || b == b'.'
                        || b == b'-')),
                "Hosts must be exact lower-case names."
            );
        }
    }
    Ok(())
}
pub fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 160
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}
fn relative_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && path
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != "..")
}
fn check_rule(rule: Option<&ToolRule>) -> anyhow::Result<()> {
    if rule.is_some_and(|r| r.rule == RuleChoice::Block) {
        return Err(BlockedByRule.into());
    }
    Ok(())
}
fn ensure_usable(r: &ToolRule) -> anyhow::Result<()> {
    check_rule(Some(r))?;
    anyhow::ensure!(r.enabled && r.granted, "Tool is disabled or not granted.");
    Ok(())
}
/// Argument restrictions remain effect-time checks; unconditional refusals hide the tool.
pub(crate) fn catalog_allows(policy: &ToolPolicy, tool: &str) -> bool {
    policy
        .rules
        .iter()
        .find(|rule| rule.tool == tool)
        .is_none_or(|rule| ensure_usable(rule).is_ok())
}

pub fn intersect(policy: &ToolPolicy, tool: &str, e: &MeasuredEffect<'_>) -> anyhow::Result<()> {
    let Some(r) = policy.rules.iter().find(|r| r.tool == tool) else {
        return Ok(());
    };
    ensure_usable(r)?;
    if let Some(projects) = &r.projects {
        anyhow::ensure!(
            e.project.is_some_and(|p| projects.iter().any(|v| v == p)),
            "Tool project is denied."
        );
    }
    if let Some(paths) = &r.paths {
        anyhow::ensure!(
            e.path_confined
                && e.path.is_some_and(|p| relative_path(p)
                    && paths
                        .iter()
                        .any(|v| p == v || p.strip_prefix(v).is_some_and(|s| s.starts_with('/')))),
            "Actual executor cannot honor this path restriction."
        );
    }
    if let Some(programs) = &r.programs {
        anyhow::ensure!(
            e.program_confined && e.program.is_some_and(|p| programs.iter().any(|v| v == p)),
            "Actual executor cannot honor this program restriction."
        );
    }
    if let Some(hosts) = &r.hosts {
        anyhow::ensure!(
            e.network_confined && e.host.is_some_and(|p| hosts.iter().any(|v| v == p)),
            "Actual executor cannot honor this network restriction."
        );
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn rule() -> ToolRule {
        ToolRule {
            tool: "file_read".into(),
            enabled: true,
            granted: true,
            rule: RuleChoice::Allow,
            projects: Some(vec!["p".into()]),
            paths: Some(vec!["src".into()]),
            programs: None,
            hosts: None,
        }
    }
    fn measured() -> MeasuredEffect<'static> {
        MeasuredEffect {
            project: Some("p"),
            path: Some("src/lib.rs"),
            program: None,
            host: None,
            path_confined: true,
            program_confined: false,
            network_confined: false,
        }
    }
    #[tokio::test]
    async fn current_policy_revision_and_disabled_principal_gate_the_next_effect() {
        let fixture = crate::storage::db::queries::extension_settings::fixture().await;
        let owner = ToolPolicies::new(fixture.0.clone());
        let p = Principal::verified("owner".into(), "admin".into());
        let mut r = rule();
        r.projects = None;
        let mut e = measured();
        e.project = None;
        let first = owner
            .save(
                &p,
                SaveToolPolicy {
                    expected_revision: 0,
                    policy: ToolPolicy {
                        internet: true,
                        rules: vec![r.clone()],
                    },
                },
            )
            .await
            .unwrap();
        assert!(owner
            .require(p.user_id(), 0, "file_read", &e)
            .await
            .is_err());
        assert!(owner
            .require(p.user_id(), first.revision, "file_read", &e)
            .await
            .is_ok());
        r.enabled = false;
        let disabled = owner
            .save(
                &p,
                SaveToolPolicy {
                    expected_revision: first.revision,
                    policy: ToolPolicy {
                        internet: true,
                        rules: vec![r.clone()],
                    },
                },
            )
            .await
            .unwrap();
        r.enabled = true;
        let restored = owner
            .save(
                &p,
                SaveToolPolicy {
                    expected_revision: disabled.revision,
                    policy: ToolPolicy {
                        internet: true,
                        rules: vec![r],
                    },
                },
            )
            .await
            .unwrap();
        assert!(
            owner
                .require(p.user_id(), first.revision, "file_read", &e)
                .await
                .is_err(),
            "A-B-A must not restore a captured permission revision"
        );
        fixture.revoke(p.user_id()).await;
        assert!(owner
            .require(p.user_id(), restored.revision, "file_read", &e)
            .await
            .is_err());
    }
    #[tokio::test]
    async fn skill_reads_pass_project_and_path_restrictions_but_not_a_disabled_tool() {
        let fixture = crate::storage::db::queries::extension_settings::fixture().await;
        let owner = ToolPolicies::new(fixture.0.clone());
        let principal = Principal::verified("owner".into(), "admin".into());
        let mut revision = 0;
        for (projects, paths, enabled, allowed) in [
            (None, None, true, true),
            (Some(vec![]), None, true, true),
            (None, Some(vec![]), true, true),
            (None, Some(vec!["src".into()]), true, true),
            (None, None, false, false),
        ] {
            let mut rule = rule();
            rule.projects = projects;
            rule.paths = paths;
            rule.enabled = enabled;
            revision = owner
                .save(
                    &principal,
                    SaveToolPolicy {
                        expected_revision: revision,
                        policy: ToolPolicy {
                            internet: true,
                            rules: vec![rule],
                        },
                    },
                )
                .await
                .unwrap()
                .revision;
            assert_eq!(
                owner
                    .require_skill_read("owner", revision, "file_read", None)
                    .await
                    .is_ok(),
                allowed
            );
        }
    }
    #[test]
    fn enabled_does_not_grant_and_cwd_does_not_confine() {
        let mut r = rule();
        r.granted = false;
        assert!(intersect(
            &ToolPolicy {
                internet: true,
                rules: vec![r.clone()]
            },
            "file_read",
            &measured()
        )
        .is_err());
        r.granted = true;
        let mut e = measured();
        e.path_confined = false;
        assert!(intersect(
            &ToolPolicy {
                internet: true,
                rules: vec![r],
            },
            "file_read",
            &e,
        )
        .is_err());
    }
    #[test]
    fn normalized_boundary_denies_sibling_prefix_and_traversal() {
        let policy = ToolPolicy {
            internet: true,
            rules: vec![rule()],
        };
        assert!(intersect(&policy, "file_read", &measured()).is_ok());
        for path in ["src-private/key", "src/../secret", "/src/lib.rs"] {
            let mut e = measured();
            e.path = Some(path);
            assert!(intersect(&policy, "file_read", &e).is_err());
        }
    }
    #[test]
    fn revoke_is_effective_for_the_next_effect() {
        let mut policy = ToolPolicy {
            internet: true,
            rules: vec![rule()],
        };
        assert!(intersect(&policy, "file_read", &measured()).is_ok());
        policy.rules[0].enabled = false;
        assert!(intersect(&policy, "file_read", &measured()).is_err());
    }
}
