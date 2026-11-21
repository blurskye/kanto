//! Installed Claude Code, with Kanto's sole MCP server and no built-in tools.
//! Kanto holds the account's sign-in; Claude Code gets that token and the
//! account's own folder in its environment, never the runtime's own sign-in.
use super::oauth;
use super::*;
use crate::providers::session::{OpenedSession, SessionOpen, SessionProvider};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub struct Adapter;
pub static ADAPTER: Adapter = Adapter;
pub const SIGN_IN: &str = "Install Claude Code to use this connection.";
/// Claude Code's minimum: the release this adapter's flags and protocol were checked against.
const MINIMUM_VERSION: &str = "2.1.319";
/// The MCP server name Kanto registers; Claude Code prefixes its tools with it.
pub(super) const SERVER: &str = "harness";
/// Prefix Claude Code gives every tool of [`SERVER`] in tool uses and hooks.
pub(super) const TOOL_PREFIX: &str = "mcp__harness__";
impl ProviderAdapter for Adapter {
    fn connection_method(&self) -> &'static str {
        "claude_code"
    }

    fn spec(&self) -> &'static Provider {
        &kanto_contracts::providers::inventory::CLAUDE
    }
    fn requires_credential(&self) -> bool {
        true
    }
    fn session_provider(&self) -> Option<&dyn SessionProvider> {
        Some(self)
    }
    fn capabilities(&self) -> &'static [ProviderCapability] {
        &[
            ProviderCapability::ModelCatalog,
            ProviderCapability::ToolCalling,
            ProviderCapability::Reasoning,
            ProviderCapability::Vision,
        ]
    }
    fn start_oauth<'a>(
        &'a self,
        _: &'a data::AdapterClient,
        _: Option<&'a str>,
    ) -> ProviderFuture<'a, OAuthDeviceAuthorization> {
        Box::pin(async move { oauth::start_browser_login().await })
    }
    fn abandon_oauth_flow(&self, authorization: &OAuthDeviceAuthorization) {
        oauth::abandon(authorization);
    }
    fn finish_oauth<'a>(
        &'a self,
        client: &'a data::AdapterClient,
        authorization: OAuthDeviceAuthorization,
    ) -> ProviderFuture<'a, OAuthConnection> {
        Box::pin(finish_sign_in(client, authorization))
    }
    fn refresh_remote<'a>(
        &'a self,
        client: &'a data::AdapterClient,
        stored: &'a str,
        _region: &'a str,
    ) -> ProviderFuture<'a, ProviderRemoteState> {
        Box::pin(refresh_sign_in(client, stored))
    }
}
impl SessionProvider for Adapter {
    fn protocol(&self) -> ModelProtocol {
        ModelProtocol::ClaudeAgentSdk
    }
    fn runtime_compatibility(&self) -> &'static str {
        "claude-code/2.1.319;kanto/1"
    }
    fn open<'a>(&'a self, request: SessionOpen) -> ProviderFuture<'a, OpenedSession> {
        Box::pin(open(request))
    }
}

/// The account's live catalog through its own sign-in, rotating it first when
/// it is close to expiry. The rotated sign-in goes back to the account.
pub(super) async fn refresh_sign_in(
    client: &data::AdapterClient,
    stored: &str,
) -> Result<ProviderRemoteState> {
    let mut credential = oauth::Credential::parse(stored)?;
    let changed = oauth::refresh(client, &mut credential, oauth::REQUEST_MARGIN_SECONDS).await?;
    let mut remote = live_catalog(client, &credential).await?;
    if changed {
        remote.updated_credential = Some(serde_json::to_string(&credential)?);
    }
    Ok(remote)
}

/// The account's live models: the installed Claude Code's session models when it
/// is usable, otherwise the HTTP catalog the direct method reads. Signing in and
/// refreshing therefore never needs the CLI, and each model runs on the protocol
/// it was listed for.
async fn live_catalog(
    client: &data::AdapterClient,
    credential: &oauth::Credential,
) -> Result<ProviderRemoteState> {
    if cfg!(unix) && readiness().await.is_ok() {
        return catalog(&credential.access_token).await;
    }
    super::direct::discover_remote(client, credential).await
}

/// A finished browser sign-in and its live models, for the first account save.
pub(super) async fn finish_sign_in(
    client: &data::AdapterClient,
    authorization: OAuthDeviceAuthorization,
) -> Result<OAuthConnection> {
    let credential = oauth::complete(client, &authorization).await?;
    let remote = live_catalog(client, &credential).await?;
    oauth::connection(&credential, remote)
}

/// The account's own Claude Code folder. Its session files and `--resume` stay
/// with this account; the owner's `~/.claude` is never used.
pub(crate) fn config_dir(data_dir: &Path, account: &str) -> Result<PathBuf> {
    ensure!(
        !account.is_empty()
            && account.len() <= 256
            && account
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')),
        "The account id cannot name a Claude Code folder."
    );
    Ok(data_dir.join("providers").join("claude").join(account))
}

/// Signing out removes the account's Claude Code folder with its session files.
pub(crate) fn remove_account_config(data_dir: &Path, account: &str) -> Result<()> {
    match std::fs::remove_dir_all(config_dir(data_dir, account)?) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn binary_in(path: Option<&std::ffi::OsStr>, override_path: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(path) = override_path {
        ensure!(path.is_file(), SIGN_IN);
        return Ok(path);
    }
    std::env::split_paths(path.unwrap_or_default())
        .map(|dir| dir.join("claude"))
        .find(|path| path.is_file())
        .context(SIGN_IN)
}
pub fn binary() -> Result<PathBuf> {
    binary_in(
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("KANTO_CLAUDE_PATH").map(PathBuf::from),
    )
}
/// The binary and its version. Sign-in comes from Kanto's own account, not from
/// a login left on this computer.
pub async fn readiness() -> Result<PathBuf> {
    let binary = binary()?;
    let output = tokio::time::timeout(
        Duration::from_secs(10),
        tokio::process::Command::new(&binary)
            .arg("--version")
            .env_remove("ANTHROPIC_API_KEY")
            .env_remove("ANTHROPIC_AUTH_TOKEN")
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| anyhow::anyhow!(SIGN_IN))?
    .map_err(|_| anyhow::anyhow!(SIGN_IN))?;
    ensure!(output.status.success(), SIGN_IN);
    let found = String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_owned();
    ensure!(
        version_at_least(&found, MINIMUM_VERSION),
        "Update Claude Code to {MINIMUM_VERSION} or newer."
    );
    Ok(binary)
}

/// Dotted numeric versions compare part by part; a missing part counts as zero.
pub(super) fn version_at_least(found: &str, minimum: &str) -> bool {
    let parse = |text: &str| -> Option<Vec<u64>> {
        text.split('.').map(|part| part.parse().ok()).collect()
    };
    let (Some(mut found), Some(mut minimum)) = (parse(found), parse(minimum)) else {
        return false;
    };
    let len = found.len().max(minimum.len());
    found.resize(len, 0);
    minimum.resize(len, 0);
    found >= minimum
}

/// Claude Code's `--effort` for the run's reasoning choice. The model default
/// leaves the flag out, so Claude Code's own default applies.
pub(crate) fn effort(variant: Option<ThinkingVariant>) -> Result<Option<String>> {
    Ok(match variant.unwrap_or_default() {
        ThinkingVariant::Default => None,
        ThinkingVariant::Low => Some("low".into()),
        ThinkingVariant::Medium => Some("medium".into()),
        ThinkingVariant::High => Some("high".into()),
        ThinkingVariant::XHigh => Some("xhigh".into()),
        ThinkingVariant::Max => Some("max".into()),
        _ => anyhow::bail!(
            "Claude Code does not offer that reasoning level for this model. Choose another level."
        ),
    })
}

/// Flags checked against the installed 2.1.319 help. Credentials are expanded
/// from the child environment, never placed in its command line.
fn argv(
    model: &str,
    system: &str,
    endpoint: &str,
    session: Option<(&str, bool)>,
    effort: Option<&str>,
) -> Vec<String> {
    let mcp = json!({"mcpServers":{SERVER:{"type":"http","url":endpoint,"alwaysLoad":true,
        "headers":{"Authorization":"Bearer ${KANTO_SDK_MCP_TOKEN}"}}}});
    let mut args = vec![
        "--print".into(),
        "--verbose".into(),
        "--input-format".into(),
        "stream-json".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--include-partial-messages".into(),
        "--tools".into(),
        "".into(),
        "--strict-mcp-config".into(),
        "--mcp-config".into(),
        mcp.to_string(),
        "--allowedTools".into(),
        format!("{TOOL_PREFIX}*"),
        "--permission-mode".into(),
        "dontAsk".into(),
        "--permission-prompts".into(),
        "none".into(),
        "--setting-sources".into(),
        "".into(),
        "--settings".into(),
        "{}".into(),
        "--disable-slash-commands".into(),
        "--no-chrome".into(),
        "--model".into(),
        model.into(),
        "--system-prompt".into(),
        system.into(),
    ];
    if let Some((id, resume)) = session {
        args.extend([
            if resume { "--resume" } else { "--session-id" }.into(),
            id.into(),
        ]);
    }
    if let Some(effort) = effort {
        args.extend(["--effort".into(), effort.into()]);
    }
    args
}
fn control(id: &str, request: Value) -> Value {
    json!({"type":"control_request","request_id":id,"request":request})
}
#[cfg(unix)]
async fn response(
    process: &mut crate::execution::json_process::Process,
    id: &str,
) -> Result<Value> {
    let frame = tokio::time::timeout(Duration::from_secs(75), process.next_frame())
        .await
        .context("Claude Code did not finish starting.")?
        .context("Claude Code stopped while starting.")??;
    ensure!(
        frame["type"] == "control_response"
            && frame["response"]["request_id"] == id
            && frame["response"]["subtype"] == "success",
        "Claude Code could not open this connection."
    );
    Ok(frame["response"]["response"].clone())
}
/// The child's whole environment: Kanto's loopback token, the account's own
/// sign-in and folder, and nothing inherited from the runtime's own sign-in.
fn environment(mcp_token: &str, sign_in: &str, config_dir: &Path) -> Vec<(&'static str, String)> {
    let folder = config_dir.to_string_lossy().into_owned();
    let mut env = vec![
        ("KANTO_SDK_MCP_TOKEN", mcp_token.into()),
        ("CLAUDE_CODE_OAUTH_TOKEN", sign_in.into()),
        ("CLAUDE_CONFIG_DIR", folder.clone()),
        ("HOME", folder),
        ("ENABLE_TOOL_SEARCH", "false".into()),
        ("ENABLE_CLAUDEAI_MCP_SERVERS", "false".into()),
        ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1".into()),
        ("DISABLE_AUTOUPDATER", "1".into()),
    ];
    if let Ok(path) = std::env::var("PATH") {
        env.push(("PATH", path));
    }
    env
}
#[cfg(unix)]
async fn initialized(process: &mut crate::execution::json_process::Process) -> Result<Value> {
    // The stream-json control protocol is the official SDK's initialize protocol.
    process
        .send(&control(
            "init",
            json!({"subtype":"initialize", "skills":[], "agents":{},
        "hooks":{"PreToolUse":[{"matcher":null,"hookCallbackIds":["harness_only"]}]}}),
        ))
        .await?;
    response(process, "init").await
}
#[cfg(unix)]
async fn open(request: SessionOpen) -> Result<OpenedSession> {
    let binary = readiness().await?;
    let endpoint = url::Url::parse(&request.endpoint)?;
    ensure!(
        endpoint.scheme() == "http"
            && matches!(endpoint.host_str(), Some("127.0.0.1" | "[::1]"))
            && endpoint.port().is_some()
            && endpoint.username().is_empty()
            && endpoint.password().is_none()
            && endpoint.fragment().is_none(),
        "Kanto tools require a local connection."
    );
    ensure!(
        request.cwd.is_absolute() && request.cwd.is_dir(),
        "The working folder is unavailable."
    );
    ensure!(
        request.config_dir.is_absolute() && request.config_dir.is_dir(),
        "The Claude Code folder is unavailable."
    );
    ensure!(
        !request.credential.is_empty(),
        "Sign in to use this connection method."
    );
    let mut env = request.environment.clone();
    env.extend(environment(
        &request.token,
        &request.credential,
        &request.config_dir,
    ));
    let mut process = crate::execution::json_process::Process::start(
        &binary,
        &argv(
            &request.model,
            &request.system_prompt,
            &request.endpoint,
            Some((&request.session_id, request.resume)),
            request.effort.as_deref(),
        ),
        &request.cwd,
        &env,
    )?;
    initialized(&mut process).await?;
    process
        .send(&control("mcp", json!({"subtype":"mcp_status"})))
        .await?;
    let status = response(&mut process, "mcp").await?;
    let servers = status["mcpServers"]
        .as_array()
        .context("Claude Code did not report its tools.")?;
    ensure!(
        servers.len() == 1 && servers[0]["name"] == SERVER && servers[0]["status"] == "connected",
        "Claude Code could not connect to Kanto tools."
    );
    super::agent_sdk::transport::serve(request, process, true)
}
#[cfg(not(unix))]
async fn open(_: SessionOpen) -> Result<OpenedSession> {
    anyhow::bail!("Claude Code needs a supported Linux runtime.")
}

/// Both CLI methods use the official runtime's live initialize model catalog,
/// not a bundled model list. The run uses the account's own sign-in, in a
/// private scratch folder that is removed afterwards.
#[cfg(unix)]
pub(super) async fn catalog(token: &str) -> Result<ProviderRemoteState> {
    let binary = readiness().await?;
    let scratch = std::env::temp_dir().join(format!(
        "kanto-claude-catalog-{}",
        uuid::Uuid::new_v4().simple()
    ));
    super::agent_sdk::input::private_directory(&scratch)?;
    let mut process = crate::execution::json_process::Process::start(
        &binary,
        &[
            "--print".into(),
            "--verbose".into(),
            "--input-format".into(),
            "stream-json".into(),
            "--output-format".into(),
            "stream-json".into(),
            "--tools".into(),
            "".into(),
            "--strict-mcp-config".into(),
            "--mcp-config".into(),
            "{\"mcpServers\":{}}".into(),
            "--setting-sources".into(),
            "".into(),
            "--disable-slash-commands".into(),
        ],
        &scratch,
        &environment("", token, &scratch),
    )?;
    let result = initialized(&mut process).await;
    process.shutdown(Duration::from_secs(1)).await;
    let _ = std::fs::remove_dir_all(&scratch);
    parse_catalog(&result?)
}
pub(super) fn parse_catalog(init: &Value) -> Result<ProviderRemoteState> {
    let entries = init["models"]
        .as_array()
        .context("Claude Code did not provide its model list.")?;
    let mut seen = std::collections::BTreeSet::new();
    let models = entries
        .iter()
        .filter_map(|entry| {
            let id = entry["resolvedModel"].as_str().or_else(|| {
                entry["value"]
                    .as_str()
                    .filter(|id| id.starts_with("claude-"))
            })?;
            if !seen.insert(id.to_owned()) {
                return None;
            }
            let mut metadata = entry.clone();
            metadata["tool_call"] = json!(true);
            let mut model = discovery::model_from_metadata(
                &metadata,
                id,
                entry["displayName"].as_str().unwrap_or(id),
                "claude-code://session",
                ModelProtocol::ClaudeAgentSdk,
            );
            // Each model lists the effort levels Claude Code accepts for it; the default needs no flag.
            let mut variants = vec![ThinkingVariant::Default];
            if entry["supportsEffort"] == true {
                variants.extend(
                    entry["supportedEffortLevels"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|level| match level.as_str()? {
                            "low" => Some(ThinkingVariant::Low),
                            "medium" => Some(ThinkingVariant::Medium),
                            "high" => Some(ThinkingVariant::High),
                            "xhigh" => Some(ThinkingVariant::XHigh),
                            "max" => Some(ThinkingVariant::Max),
                            _ => None,
                        }),
                );
            }
            model.thinking_variants = variants;
            model.supports_forced_tool_choice = false;
            Some(model)
        })
        .collect::<Vec<_>>();
    ensure!(
        !models.is_empty(),
        "Claude Code did not provide its model list."
    );
    Ok(ProviderRemoteState {
        models,
        subscription_quota: quota::Status::Unavailable,
        payg: payg::Status::Unavailable,
        account_label: None,
        updated_credential: None,
    })
}
#[cfg(not(unix))]
pub(super) async fn catalog(_: &str) -> Result<ProviderRemoteState> {
    anyhow::bail!(SIGN_IN)
}

/// Only the PreToolUse hook callback for a tool this run offered is allowed.
fn may_use(codec: &super::codec::Codec, request: &Value) -> bool {
    request["subtype"] == "hook_callback"
        && request["callback_id"] == "harness_only"
        && request["input"]["tool_name"]
            .as_str()
            .is_some_and(|name| codec.permits_tool(name))
}
pub(super) async fn incoming(
    process: &mut crate::execution::json_process::Process,
    codec: &mut super::codec::Codec,
    frame: Value,
) -> Result<Vec<crate::providers::session::SessionEvent>> {
    if frame["type"] == "control_request" {
        let request = &frame["request"];
        let permitted = codec.initialized() && may_use(codec, request);
        let output = if permitted {
            json!({})
        } else {
            json!({"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"Only tools admitted by Kanto are available"}})
        };
        let output = if request["subtype"] == "can_use_tool" {
            json!({"behavior":"deny","message":"Kanto authorizes tools"})
        } else {
            output
        };
        process.send(&json!({"type":"control_response","response":{"subtype":"success","request_id":frame["request_id"],"response":output}})).await?;
        return Ok(vec![]);
    }
    if frame["type"] == "control_response" {
        return Ok(vec![]);
    }
    codec.receive_cli(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn missing_binary_has_plain_install_message() {
        let empty = std::ffi::OsStr::new("/a-folder-that-does-not-exist");
        assert_eq!(
            binary_in(Some(empty), None).unwrap_err().to_string(),
            SIGN_IN
        );
    }
    #[test]
    fn argv_removes_native_tools_and_limits_mcp() {
        let args = argv(
            "model",
            "Kanto prompt",
            "http://127.0.0.1:1234/mcp",
            Some(("id", false)),
            None,
        );
        let value = |flag: &str| args[args.iter().position(|v| v == flag).unwrap() + 1].clone();
        assert_eq!(value("--tools"), "");
        assert!(args.contains(&"--strict-mcp-config".into()));
        assert_eq!(value("--allowedTools"), "mcp__harness__*");
        assert_eq!(value("--permission-prompts"), "none");
        assert_eq!(value("--system-prompt"), "Kanto prompt");
        assert_eq!(value("--input-format"), "stream-json");
        let config: Value = serde_json::from_str(&value("--mcp-config")).unwrap();
        assert_eq!(config["mcpServers"].as_object().unwrap().len(), 1);
        assert!(config["mcpServers"]["harness"].is_object());
        assert!(!args.iter().any(|arg| arg.contains("secret-token")));
        assert!(
            !args.contains(&"--effort".into()),
            "the default effort passes no flag"
        );
    }
    #[test]
    fn effort_flag_follows_the_run() {
        assert_eq!(effort(None).unwrap(), None);
        assert_eq!(effort(Some(ThinkingVariant::Default)).unwrap(), None);
        assert_eq!(
            effort(Some(ThinkingVariant::XHigh)).unwrap().as_deref(),
            Some("xhigh")
        );
        assert!(effort(Some(ThinkingVariant::Minimal)).is_err());
        let args = argv(
            "model",
            "prompt",
            "http://127.0.0.1:1234/mcp",
            None,
            Some("max"),
        );
        let at = args.iter().position(|arg| arg == "--effort").unwrap();
        assert_eq!(args[at + 1], "max");
    }
    #[test]
    fn a_restarted_process_resumes_the_same_session() {
        let args = argv(
            "model",
            "prompt",
            "http://127.0.0.1:1234/mcp",
            Some(("session-1", true)),
            None,
        );
        let at = args.iter().position(|arg| arg == "--resume").unwrap();
        assert_eq!(args[at + 1], "session-1");
        assert!(!args.iter().any(|arg| arg == "--session-id"));
    }
    #[test]
    fn version_minimum_accepts_the_release_and_newer() {
        assert!(version_at_least("2.1.319", "2.1.319"));
        assert!(version_at_least("2.1.320", "2.1.319"));
        assert!(version_at_least("2.2", "2.1.319"));
        assert!(version_at_least("3.0.0", "2.1.319"));
        assert!(!version_at_least("2.1.318", "2.1.319"));
        assert!(!version_at_least("2.1", "2.1.319"));
        assert!(!version_at_least("unknown", "2.1.319"));
    }
    #[test]
    fn hook_admits_only_the_tools_this_run_offered() {
        let codec = super::super::codec::Codec::new("s".into(), "m".into(), vec!["exec".into()]);
        let call = |name: &str| json!({"subtype":"hook_callback","callback_id":"harness_only","input":{"tool_name":name}});
        assert!(may_use(&codec, &call("mcp__harness__exec")));
        assert!(
            !may_use(&codec, &call("mcp__harness__file_read")),
            "a tool this run did not offer is denied"
        );
        assert!(!may_use(&codec, &call("Bash")), "a native tool is denied");
        assert!(!may_use(
            &codec,
            &json!({"subtype":"hook_callback","callback_id":"other","input":{"tool_name":"mcp__harness__exec"}})
        ));
    }
    #[test]
    fn models_offer_only_the_effort_levels_they_list() {
        let init = json!({"models":[
            {"value":"default","resolvedModel":"claude-opus-5-5","displayName":"Default","supportsEffort":true,
             "supportedEffortLevels":["low","medium","high","xhigh","max"]},
            {"value":"plain","resolvedModel":"claude-plain-1","displayName":"Plain","supportsEffort":false}
        ]});
        let models = parse_catalog(&init).unwrap().models;
        assert_eq!(
            models[0].thinking_variants,
            [
                ThinkingVariant::Default,
                ThinkingVariant::Low,
                ThinkingVariant::Medium,
                ThinkingVariant::High,
                ThinkingVariant::XHigh,
                ThinkingVariant::Max
            ]
        );
        assert_eq!(models[1].thinking_variants, [ThinkingVariant::Default]);
    }
    #[test]
    fn each_account_has_its_own_folder_and_sign_in() {
        let data = Path::new("/data");
        let a = config_dir(data, "account-a").unwrap();
        let b = config_dir(data, "account-b").unwrap();
        assert_eq!(a, Path::new("/data/providers/claude/account-a"));
        assert_ne!(a, b);
        assert!(config_dir(data, "../escape").is_err());
        assert!(config_dir(data, "").is_err());
        let env_a = environment("mcp-a", "token-a", &a);
        let env_b = environment("mcp-b", "token-b", &b);
        let value = |env: &[(&'static str, String)], key: &str| {
            env.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.clone())
                .unwrap()
        };
        assert_eq!(value(&env_a, "CLAUDE_CODE_OAUTH_TOKEN"), "token-a");
        assert_eq!(value(&env_b, "CLAUDE_CODE_OAUTH_TOKEN"), "token-b");
        assert_eq!(value(&env_a, "CLAUDE_CONFIG_DIR"), a.to_string_lossy());
        assert_eq!(value(&env_a, "HOME"), a.to_string_lossy());
        assert!(!env_a.iter().any(|(key, _)| *key == "ANTHROPIC_API_KEY"));
    }
    #[test]
    fn signing_out_removes_only_that_accounts_folder() {
        let data = std::env::temp_dir().join(format!(
            "kanto-claude-signout-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let keep = config_dir(&data, "account-keep").unwrap();
        let gone = config_dir(&data, "account-gone").unwrap();
        std::fs::create_dir_all(&keep).unwrap();
        std::fs::create_dir_all(gone.join("projects")).unwrap();
        std::fs::write(gone.join("projects").join("session.jsonl"), "{}").unwrap();
        remove_account_config(&data, "account-gone").unwrap();
        assert!(!gone.exists());
        assert!(keep.exists());
        remove_account_config(&data, "account-gone").unwrap();
        std::fs::remove_dir_all(&data).unwrap();
    }
}
