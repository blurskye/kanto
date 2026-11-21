//! The agent's way into the editor's language servers. Files are read from
//! disk, so a document is opened or brought up to date for each request.
use super::*;
use kanto_contracts::runs::access::AccessScope;

/// Open documents one chat keeps; the least recently used is closed for more.
pub(crate) const CHAT_DOCUMENTS: usize = 4;
/// Stands in for the editor client in `LanguageScope::client_epoch`.
const AGENT_EPOCH: &str = "agent";

impl LiveLanguageCaller {
    /// For an agent run. Its tool dispatch has already authorized the user, and
    /// each request still checks that the user is an admin. A language server runs
    /// project code with the daemon's rights, so only a Full access run may start one,
    /// including for automatic diagnostics.
    pub async fn for_run(
        runtime_id: String,
        identity: IdentityService,
        user_id: &str,
        access: Option<AccessScope>,
        live: crate::projects::effect::LiveAuthority,
    ) -> Result<Self> {
        live().await?;
        ensure!(
            access.is_some_and(AccessScope::permits_unconfined_tools),
            "Language servers need Full access for this run."
        );
        ensure!(
            identity.user_role(user_id).await?.as_deref() == Some("admin"),
            "Language principal is no longer authorized."
        );
        Ok(Self {
            runtime_id,
            principal: Principal::verified(user_id.into(), "admin".into()),
            authority: LanguageAuthority::Run { identity, live },
        })
    }
}

impl LanguageService {
    pub fn runtime_id(&self) -> &str {
        &self.runtime_id
    }
    /// Runs one operation on a project file as it is on disk right now. The
    /// operation is made from that text, which is returned with the result.
    /// `allowed` filters location results before any result file is read.
    pub async fn on_disk(
        &self,
        caller: &LiveLanguageCaller,
        project_directory_id: &str,
        chat_id: i64,
        path: &str,
        operation: impl FnOnce(&str) -> Result<LanguageOperation>,
        deadline: Duration,
        allowed: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<(String, LanguageResult)> {
        tokio::time::timeout(deadline, async {
            let Some(language) = lsp::path_language(path) else {
                return Ok((
                    String::new(),
                    LanguageResult::Unavailable {
                        reason: "No language server handles this file type.".into(),
                    },
                ));
            };
            // A .h extension alone cannot distinguish C from C++. Use the trusted
            // registration when there is an unambiguous server, not family matching's C fallback.
            let header_config = if std::path::Path::new(path)
                .extension()
                .is_some_and(|e| e == "h")
            {
                lsp::resolve_server(&self.data_dir, "", language, path).ok()
            } else {
                None
            };
            let language = header_config
                .as_ref()
                .filter(|config| matches!(config.language_id.as_str(), "cpp" | "c++"))
                .map(|_| "cpp")
                .unwrap_or(language);
            let principal = caller.verify().await?;
            let scope = LanguageScope {
                runtime_id: self.runtime_id.clone(),
                project_directory_id: project_directory_id.into(),
                client_epoch: AGENT_EPOCH.into(),
                chat_id: Some(chat_id),
            };
            let directory = self.authorize(&principal, &scope).await?;
            validate_path(path)?;
            let text = directory.read(path)?;
            let operation = operation(&text)?;
            let document = self
                .agent_document(&principal, &scope, path, language, text.clone())
                .await?;
            let reply = self
                .lsp_within(
                    caller,
                    LanguageRequest {
                        document,
                        server_id: String::new(),
                        request_id: uuid::Uuid::new_v4().to_string(),
                        operation,
                    },
                    deadline,
                    allowed,
                )
                .await?;
            Ok((text, reply.result))
        })
        .await
        .context("Language server deadline exceeded.")?
    }
    /// The chat's open document for `path`, holding exactly `text`.
    async fn agent_document(
        &self,
        principal: &Principal,
        scope: &LanguageScope,
        path: &str,
        language: &str,
        text: String,
    ) -> Result<DocumentVersion> {
        let _serial = self.agent_documents.lock().await;
        let mine: Vec<(String, Arc<Document>)> = self
            .documents
            .lock()
            .map_err(|_| anyhow::anyhow!("Language sessions unavailable."))?
            .iter()
            .filter(|(_, document)| {
                document.principal == principal.user_id() && document.scope == *scope
            })
            .map(|(id, document)| (id.clone(), document.clone()))
            .collect();
        if let Some((id, document)) = mine.iter().find(|(_, document)| document.path == path) {
            drop(_serial);
            let (revision, old_len, current) = {
                let state = document.state.lock().await;
                ensure_open(&state)?;
                (
                    state.syntax.revision,
                    state.syntax.text.len(),
                    state.syntax.text == text,
                )
            };
            let version = DocumentVersion {
                scope: scope.clone(),
                document_id: id.clone(),
                revision,
            };
            if current {
                self.document(principal, &version).await?;
                return Ok(version);
            }
            return self
                .change(
                    principal,
                    ChangeDocument {
                        document: version,
                        next_revision: revision + 1,
                        edits: vec![TextEdit {
                            range: ByteRange {
                                start: 0,
                                end: u32::try_from(old_len)?,
                            },
                            text,
                        }],
                    },
                )
                .await;
        }
        if mine.len() >= CHAT_DOCUMENTS {
            if let Some((id, oldest)) = mine
                .iter()
                .min_by_key(|(_, document)| document.last_used.lock().map(|t| *t).ok())
            {
                self.documents
                    .lock()
                    .map_err(|_| anyhow::anyhow!("Language sessions unavailable."))?
                    .remove(id);
                self.cleanup.retire_document(oldest.clone());
            }
        }
        let opened = self
            .open(
                principal,
                OpenDocument {
                    scope: scope.clone(),
                    path: path.into(),
                    language: language.into(),
                    revision: 1,
                    content: text,
                },
            )
            .await?;
        Ok(opened.document)
    }
}
