//! Per-runtime, authorized unsaved parser buffers and lazy trusted LSP owners.
//! This service never saves files. Eviction drops backend caches, not UI buffers.
mod agent;
pub(crate) use agent::CHAT_DOCUMENTS;
mod captured;
mod cleanup;
#[cfg(test)]
pub(crate) mod fixture_server;
mod preferences;
mod syntax;
#[cfg(test)]
mod tests;
use super::{Directory, Projects};
use crate::{
    identity::{IdentityService, Principal},
    integrations::lsp::{self, DocumentServer},
    resources::RuntimeLifecycle,
    storage::db::Database,
};
use anyhow::{ensure, Context, Result};
use kanto_contracts::projects::language::*;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use syntax::{Grammar, SyntaxDocument};
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};

const MAX_DOCUMENTS: usize = 32;
const IDLE: Duration = Duration::from_secs(600);
const SERVER_DEADLINE: Duration = Duration::from_secs(10);
/// A request the owner refuses. The API answers it with this status and message, not a server error.
#[derive(Debug)]
pub struct LanguageRefusal {
    pub status: u16,
    pub message: &'static str,
}
impl std::fmt::Display for LanguageRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message)
    }
}
impl std::error::Error for LanguageRefusal {}
fn refuse_unless(holds: bool, status: u16, message: &'static str) -> Result<()> {
    if holds {
        Ok(())
    } else {
        Err(LanguageRefusal { status, message }.into())
    }
}
struct DocumentState {
    closed: bool,
    syntax: SyntaxDocument,
    server: Option<DocumentServer>,
    server_permit: Option<OwnedSemaphorePermit>,
    server_caller: Option<LiveLanguageCaller>,
    #[cfg(test)]
    stop_control: Option<cleanup::StopControl>,
}
struct Document {
    principal: String,
    scope: LanguageScope,
    path: String,
    language: String,
    directory: Directory,
    last_used: Mutex<Instant>,
    state: tokio::sync::Mutex<DocumentState>,
}
/// Protected request authority for process effects; never serialized or logged.
/// HTTP composition authenticates the actual token; paired-device composition
/// supplies only the opaque proof minted by real MachineService authentication.
#[derive(Clone)]
pub struct LiveLanguageCaller {
    runtime_id: String,
    authority: LanguageAuthority,
    principal: Principal,
}
#[derive(Clone)]
enum LanguageAuthority {
    Session {
        identity: IdentityService,
        token: String,
    },
    Device(crate::machines::DeviceAuthority),
    /// An agent run, whose tool dispatch has already authorized the user.
    Run {
        identity: IdentityService,
        live: crate::projects::effect::LiveAuthority,
    },
}
impl LiveLanguageCaller {
    pub async fn authenticate(
        runtime_id: String,
        database: Database,
        token: String,
    ) -> Result<Self> {
        Self::from_session(runtime_id, IdentityService::new(database), token).await
    }
    pub async fn from_session(
        runtime_id: String,
        identity: IdentityService,
        token: String,
    ) -> Result<Self> {
        let principal = identity
            .authenticate(&token, auth_now()?)
            .await?
            .context("Language session is not authenticated.")?;
        Ok(Self {
            runtime_id,
            authority: LanguageAuthority::Session { identity, token },
            principal,
        })
    }
    pub async fn from_device(
        runtime_id: String,
        authority: crate::machines::DeviceAuthority,
    ) -> Result<Self> {
        authority.revalidate().await?;
        Ok(Self {
            runtime_id,
            principal: authority.principal().clone(),
            authority: LanguageAuthority::Device(authority),
        })
    }
    pub fn principal(&self) -> &Principal {
        &self.principal
    }
    async fn verify(&self) -> Result<Principal> {
        let principal = match &self.authority {
            LanguageAuthority::Session { identity, token } => identity
                .authenticate(token, auth_now()?)
                .await?
                .context("Language session was revoked or expired.")?,
            LanguageAuthority::Device(authority) => {
                authority.revalidate().await?;
                authority.principal().clone()
            }
            LanguageAuthority::Run { identity, live } => {
                live().await?;
                let user = self.principal.user_id();
                ensure!(
                    identity.user_role(user).await?.as_deref() == Some("admin"),
                    "Language principal is no longer authorized."
                );
                Principal::verified(user.into(), "admin".into())
            }
        };
        ensure!(principal == self.principal, "Language principal changed.");
        Ok(principal)
    }
}
fn auth_now() -> Result<i64> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs()
        .try_into()?)
}

pub struct LanguageService {
    runtime_id: String,
    database: Database,
    data_dir: PathBuf,
    lifecycle: Arc<RuntimeLifecycle>,
    documents: Mutex<HashMap<String, Arc<Document>>>,
    grammars: Mutex<HashMap<String, Arc<Grammar>>>,
    captured: Mutex<captured::CapturedCache>,
    servers: Arc<Semaphore>,
    pending: Mutex<HashMap<(String, String), (u64, watch::Sender<bool>)>>,
    /// Serializes finding or opening the agent's documents.
    agent_documents: tokio::sync::Mutex<()>,
    cleanup: cleanup::CleanupTasks,
    stopping: AtomicBool,
}
impl LanguageService {
    /// Composition supplies actual installed runtime authority; never construct
    /// this per API request. Parent runs maintenance periodically and shutdown.
    pub fn new(
        runtime_id: String,
        database: Database,
        data_dir: PathBuf,
        lifecycle: Arc<RuntimeLifecycle>,
    ) -> Self {
        Self {
            runtime_id,
            database,
            data_dir,
            cleanup: cleanup::CleanupTasks::new(lifecycle.clone()),
            lifecycle,
            documents: Mutex::new(HashMap::new()),
            grammars: Mutex::new(HashMap::new()),
            captured: Mutex::new(Default::default()),
            servers: Arc::new(Semaphore::new(8)),
            pending: Mutex::new(HashMap::new()),
            agent_documents: tokio::sync::Mutex::new(()),
            stopping: AtomicBool::new(false),
        }
    }
    async fn authorize(&self, principal: &Principal, scope: &LanguageScope) -> Result<Directory> {
        ensure!(
            !self.stopping.load(Ordering::Acquire) && !self.lifecycle.is_stopping(),
            "Language service is stopping."
        );
        refuse_unless(
            scope.runtime_id == self.runtime_id,
            400,
            "Language request targets another runtime.",
        )?;
        refuse_unless(
            !scope.client_epoch.is_empty() && scope.client_epoch.len() <= 128,
            400,
            "Invalid language client epoch.",
        )?;
        // A project without chats sends no chat id. Zero names no chat.
        refuse_unless(
            scope.chat_id.is_none_or(|id| id > 0),
            400,
            "Invalid language chat context.",
        )?;
        refuse_unless(
            scope.project_directory_id.len() <= 128,
            400,
            "Invalid language project id.",
        )?;
        // Checked here too so a demoted principal gets a 403, not a generic error.
        refuse_unless(
            IdentityService::new(self.database.clone())
                .user_role(principal.user_id())
                .await?
                .as_deref()
                == Some("admin"),
            403,
            "Language principal is no longer authorized.",
        )?;
        Projects::new(self.database.clone())
            .open_authorized(principal, &scope.project_directory_id)
            .await
    }
    fn grammar(&self, language: &str) -> Result<Option<Arc<Grammar>>> {
        let mut cache = self
            .grammars
            .lock()
            .map_err(|_| anyhow::anyhow!("Syntax cache unavailable."))?;
        if let Some(grammar) = cache.get(language) {
            return Ok(Some(grammar.clone()));
        }
        let grammar = Grammar::load(language)?;
        if let Some(grammar) = &grammar {
            cache.insert(language.into(), grammar.clone());
        }
        Ok(grammar)
    }
    pub async fn open(
        &self,
        principal: &Principal,
        request: OpenDocument,
    ) -> Result<DocumentOpened> {
        ensure!(
            request.content.len() <= syntax::MAX_CONTENT && request.language.len() <= 80,
            "Language document exceeds limits."
        );
        let directory = self.authorize(principal, &request.scope).await?;
        validate_path(&request.path)?;
        // Descriptor-relative resolution validates existing parents/file without
        // reading beyond the selected grant; unsaved new files remain possible.
        directory.read_optional(&request.path)?;
        let state = DocumentState {
            closed: false,
            syntax: SyntaxDocument::new(
                request.content,
                request.revision,
                self.grammar(preferences::application_language(&request.language))?,
            )?,
            server: None,
            server_permit: None,
            server_caller: None,
            #[cfg(test)]
            stop_control: None,
        };
        let support = state.syntax.support();
        self.evict_idle()?;
        let id = uuid::Uuid::new_v4().to_string();
        let document = DocumentVersion {
            scope: request.scope.clone(),
            document_id: id.clone(),
            revision: request.revision,
        };
        let mut pool = self
            .documents
            .lock()
            .map_err(|_| anyhow::anyhow!("Language sessions unavailable."))?;
        ensure!(
            pool.len() < MAX_DOCUMENTS,
            "Language session limit reached; close unused documents."
        );
        pool.insert(
            id,
            Arc::new(Document {
                principal: principal.user_id().into(),
                scope: request.scope,
                path: request.path,
                language: preferences::application_language(&request.language).into(),
                directory,
                last_used: Mutex::new(Instant::now()),
                state: tokio::sync::Mutex::new(state),
            }),
        );
        Ok(DocumentOpened {
            document,
            syntax: support,
        })
    }
    /// The file was saved. Each running server for it hears about the save, as far as it asked. The
    /// save already happened, so a server that cannot take the notice is not an error here.
    pub(crate) async fn saved(&self, project_directory_id: &str, path: &str, text: &str) {
        let documents: Vec<Arc<Document>> = match self.documents.lock() {
            Ok(pool) => pool
                .values()
                .filter(|d| d.scope.project_directory_id == project_directory_id && d.path == path)
                .cloned()
                .collect(),
            Err(_) => return,
        };
        for document in documents {
            let Ok(mut state) = tokio::time::timeout(SERVER_DEADLINE, document.state.lock()).await
            else {
                continue;
            };
            if let Some(server) = state.server.as_mut() {
                let _ = tokio::time::timeout(SERVER_DEADLINE, server.saved(text)).await;
            }
        }
    }
    async fn document(
        &self,
        principal: &Principal,
        version: &DocumentVersion,
    ) -> Result<Arc<Document>> {
        let directory = self.authorize(principal, &version.scope).await?;
        self.evict_idle()?;
        let document = self
            .documents
            .lock()
            .map_err(|_| anyhow::anyhow!("Language sessions unavailable."))?
            .get(&version.document_id)
            .cloned()
            .ok_or(LanguageRefusal {
                status: 410,
                message: "Language document expired; reopen from retained unsaved buffer.",
            })?;
        ensure!(
            document.principal == principal.user_id() && document.scope == version.scope,
            "Language document scope changed."
        );
        ensure!(
            document.directory.same_directory(&directory)?,
            "Language project directory changed."
        );
        *document
            .last_used
            .lock()
            .map_err(|_| anyhow::anyhow!("Language session unavailable."))? = Instant::now();
        Ok(document)
    }
    pub async fn change(
        &self,
        principal: &Principal,
        request: ChangeDocument,
    ) -> Result<DocumentVersion> {
        let document = self.document(principal, &request.document).await?;
        let mut state = document.state.lock().await;
        ensure_open(&state)?;
        let current = self.authorize(principal, &request.document.scope).await?;
        ensure!(
            current.same_directory(&document.directory)?,
            "Language project changed while waiting."
        );
        state.syntax.change(
            request.document.revision,
            request.next_revision,
            &request.edits,
        )?;
        if let Some(server) = &mut state.server {
            server.invalidate_diagnostics();
        }
        Ok(DocumentVersion {
            revision: request.next_revision,
            ..request.document
        })
    }
    pub async fn syntax(
        &self,
        principal: &Principal,
        request: SyntaxRequest,
    ) -> Result<SyntaxView> {
        let document = self.document(principal, &request.document).await?;
        let state = document.state.lock().await;
        ensure_open(&state)?;
        let current = self.authorize(principal, &request.document.scope).await?;
        ensure!(
            current.same_directory(&document.directory)?,
            "Language project changed while waiting."
        );
        state.syntax.query(request.document, request.range)
    }
    pub async fn lsp(
        &self,
        caller: &LiveLanguageCaller,
        request: LanguageRequest,
    ) -> Result<LanguageReply> {
        // The editor reads its own project files; the agent's tool rules do not apply.
        self.lsp_within(caller, request, SERVER_DEADLINE, &|_: &str| true)
            .await
    }
    /// `allowed` filters location results by the agent's tool rules before any
    /// result file is read; the editor passes a filter that allows everything.
    async fn lsp_within(
        &self,
        caller: &LiveLanguageCaller,
        request: LanguageRequest,
        deadline: Duration,
        allowed: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<LanguageReply> {
        ensure!(
            caller.runtime_id == self.runtime_id,
            "Language caller belongs to another runtime."
        );
        let principal = caller.verify().await?;
        let principal = &principal;
        ensure!(
            !request.request_id.is_empty()
                && request.request_id.len() <= 128
                && request.server_id.len() <= 80,
            "Invalid language request id."
        );
        let document = self.document(principal, &request.document).await?;
        // Register before waiting for a document lock, so queued work is also
        // cancellable. The RAII registration retires on dropped ingress futures.
        let key = (
            request.document.document_id.clone(),
            request.request_id.clone(),
        );
        let (cancel, mut cancelled) = watch::channel(false);
        {
            let mut pending = self
                .pending
                .lock()
                .map_err(|_| anyhow::anyhow!("Language cancellation unavailable."))?;
            ensure!(
                pending.len() < 64 && !pending.contains_key(&key),
                "Language request already pending or limit reached."
            );
            pending.insert(key.clone(), (request.document.revision, cancel));
        }
        let _registration = Pending { service: self, key };
        let admission = self.lifecycle.try_admit().context("Runtime is stopping.")?;
        let lifecycle = self.lifecycle.clone();
        let work = async {
            let mut state = document.state.lock().await;
            ensure_open(&state)?;
            ensure!(
                state.syntax.revision == request.document.revision,
                "Stale language request revision."
            );
            caller.verify().await?;
            let directory = self.authorize(principal, &request.document.scope).await?;
            ensure!(
                directory.same_directory(&document.directory)?,
                "Language project changed."
            );
            // Resolve every request against trusted registration, including a
            // cached process. A changed command/config under the same ID is not
            // the same registered identity and must retire before replacement.
            let configuration = crate::configuration::service::current(&self.database).await?;
            let server_id = match preferences::server_id(
                &configuration.preferences.editor,
                &document.language,
                &request.server_id,
                &request.operation,
            ) {
                Ok(id) => id,
                Err(error) => {
                    if state.server.is_some() {
                        self.cleanup.retire_cached(&mut state);
                        self.cleanup.wait().await?;
                    }
                    return Ok(LanguageResult::Unavailable {
                        reason: error.to_string(),
                    });
                }
            };
            let config = match lsp::resolve_server(
                &self.data_dir,
                &server_id,
                &document.language,
                &document.path,
            ) {
                Ok(config) => config,
                Err(error) => {
                    if state.server.is_some() {
                        self.cleanup.retire_cached(&mut state);
                        self.cleanup.wait().await?;
                    }
                    return Ok(LanguageResult::Unavailable {
                        reason: error.to_string(),
                    });
                }
            };
            let owner_revoked = if let Some(owner) = &state.server_caller {
                owner.verify().await.is_err()
            } else {
                false
            };
            if owner_revoked
                || state
                    .server
                    .as_ref()
                    .is_some_and(|server| !server.matches_config(&config))
            {
                self.cleanup.retire_cached(&mut state);
                // Do not replace an unconfirmed process or release its slot.
                // A cancelled observer leaves the same retirement job retained.
                self.cleanup.wait().await?;
            }
            // A cancelled future poisons its stream. The guard transfers that
            // actual process and original slot into shared cleanup tasks.
            if state.server_permit.is_none() && self.servers.available_permits() == 0 {
                self.reclaim_cached_server().await?;
            }
            let permit = if let Some(permit) = state.server_permit.take() {
                permit
            } else {
                self.servers
                    .clone()
                    .try_acquire_owned()
                    .context("LSP process limit reached.")?
            };
            let mut owned = self.cleanup.request(&mut state, permit);
            if owned.server().is_none() {
                let (path, _, _) = Projects::new(self.database.clone())
                    .record(
                        principal.user_id(),
                        &request.document.scope.project_directory_id,
                    )
                    .await?;
                let root = lsp::ProjectRoot::new(path.into(), &directory)?;
                document.directory.read_optional(&document.path)?;
                // Replacement retirement/registry/root lookups are waits, not
                // fresh authority. Recheck the captured caller/root afterward.
                caller.verify().await?;
                let current = self.authorize(principal, &request.document.scope).await?;
                ensure!(
                    current.same_directory(&document.directory)? && !self.lifecycle.is_stopping(),
                    "Language project or runtime changed before server start."
                );
                ensure!(
                    lsp::resolve_server(
                        &self.data_dir,
                        &config.id,
                        &document.language,
                        &document.path
                    )? == config,
                    "Trusted LSP registration changed before server start."
                );
                ensure!(
                    crate::configuration::service::current(&self.database)
                        .await?
                        .revision
                        == configuration.revision,
                    "Editor settings changed before server effect; no stale process was started."
                );
                caller.verify().await?;
                // No await from actual spawn through the guard's install.
                *owned.server() = Some(DocumentServer::spawn(
                    &config,
                    root,
                    &document.path,
                    &document.language,
                    state.syntax.revision,
                )?);
                let language = lsp::document_language(&document.language, &document.path)?;
                owned
                    .server()
                    .as_mut()
                    .context("LSP server unavailable.")?
                    .initialize(language, &state.syntax.text)
                    .await?;
            }
            let server = owned.server().as_mut().context("LSP server unavailable.")?;
            caller.verify().await?;
            ensure!(
                crate::configuration::service::current(&self.database)
                    .await?
                    .revision
                    == configuration.revision,
                "Editor settings changed before language operation; stale dispatch rejected."
            );
            caller.verify().await?;
            let request_started = std::time::SystemTime::now();
            let read = |path: &str| {
                if matches!(request.operation, LanguageOperation::Rename { .. }) {
                    document
                        .directory
                        .read_unchanged_since(path, request_started)
                } else {
                    document.directory.read(path)
                }
            };
            let result = server
                .operation(
                    &request.document,
                    &document.path,
                    &state.syntax.text,
                    &request.operation,
                    &read,
                    allowed,
                )
                .await?;
            caller.verify().await?;
            let directory = self.authorize(principal, &request.document.scope).await?;
            ensure!(
                directory.same_directory(&document.directory)?,
                "Language authority changed while awaiting server."
            );
            ensure!(
                state.syntax.revision == request.document.revision,
                "Stale server response."
            );
            ensure!(crate::configuration::service::current(&self.database).await?.revision == configuration.revision, "Editor settings changed while awaiting server; stale result rejected (including A-B-A).");
            ensure!(
                lsp::resolve_server(
                    &self.data_dir,
                    &config.id,
                    &document.language,
                    &document.path
                )? == config,
                "Trusted LSP registration changed while awaiting server."
            );
            if let LanguageResult::EditProposal(proposals) = &result {
                for proposal in proposals {
                    validate_proposal(&state.syntax, proposal)?;
                }
            }
            owned.cache(&mut state, caller.clone());
            Ok(result)
        };
        let result: Result<LanguageResult> = tokio::select! {
            result = tokio::time::timeout(deadline, work) => match result {
                Ok(result) => result,
                Err(_) if matches!(request.operation, LanguageOperation::Diagnostics) => {
                    caller.verify().await?;
                    let current = self.authorize(principal, &request.document.scope).await?;
                    ensure!(current.same_directory(&document.directory)?, "Language project changed while awaiting diagnostics.");
                    Ok(LanguageResult::Unavailable { reason: "No diagnostics arrived before the deadline. The language server is stopping; try again.".into() })
                },
                Err(_) => Err(anyhow::anyhow!("Language server deadline exceeded.")),
            },
            _ = cancelled.changed() => Err(anyhow::anyhow!("Language request cancelled. The language server is stopping.")),
            _ = lifecycle.wait_for_stop() => Err(anyhow::anyhow!("Runtime is stopping. The language server is stopping.")),
        };
        drop(admission);
        Ok(LanguageReply {
            document: request.document,
            request_id: request.request_id,
            result: result?,
        })
    }
    /// Idle document buffers can stay open without reserving a process slot.
    async fn reclaim_cached_server(&self) -> Result<()> {
        let mut documents: Vec<_> = self
            .documents
            .lock()
            .map_err(|_| anyhow::anyhow!("Language sessions unavailable."))?
            .values()
            .cloned()
            .collect();
        documents.sort_by_key(|document| document.last_used.lock().map(|time| *time).ok());
        for document in documents {
            if let Ok(mut state) = document.state.try_lock() {
                if state.server.is_some() {
                    self.cleanup.retire_cached(&mut state);
                    drop(state);
                    self.cleanup.wait().await?;
                    break;
                }
            }
        }
        Ok(())
    }
    pub async fn cancel(
        &self,
        principal: &Principal,
        request: CancelLanguageRequest,
    ) -> Result<()> {
        self.document(principal, &request.document).await?;
        let key = (request.document.document_id, request.request_id);
        let pending = self
            .pending
            .lock()
            .map_err(|_| anyhow::anyhow!("Language cancellation unavailable."))?;
        if let Some((revision, cancel)) = pending.get(&key) {
            if *revision == request.document.revision {
                cancel.send_replace(true);
            }
        }
        Ok(())
    }
    /// All-or-nothing validation only. The frontend must apply proposals in one
    /// Rust buffer transaction after rechecking *its* current revisions too.
    pub async fn validate_edits(
        &self,
        principal: &Principal,
        request: ValidateEdits,
    ) -> Result<Vec<BufferEditProposal>> {
        self.authorize(principal, &request.scope).await?;
        ensure!(
            !request.proposals.is_empty() && request.proposals.len() <= 32,
            "Choose 1–32 edit proposals."
        );
        let mut seen = HashSet::new();
        let mut paths = HashSet::new();
        let mut documents = Vec::new();
        for proposal in &request.proposals {
            ensure!(
                proposal.document.scope == request.scope
                    && seen.insert(proposal.document.document_id.clone())
                    && paths.insert(proposal.path.clone()),
                "Edit scopes differ or contain duplicate documents."
            );
            let document = self.document(principal, &proposal.document).await?;
            ensure!(
                proposal.path == document.path,
                "Edit target path does not match the document."
            );
            document.directory.read_optional(&document.path)?;
            documents.push((proposal, document));
        }
        // Deterministic lock order prevents two multi-file validations deadlocking.
        documents.sort_by(|a, b| a.0.document.document_id.cmp(&b.0.document.document_id));
        let mut guards = Vec::new();
        for (_, document) in &documents {
            guards.push(document.state.lock().await);
        }
        for ((proposal, _), state) in documents.iter().zip(&guards) {
            ensure_open(state)?;
            validate_proposal(&state.syntax, proposal)?;
        }
        self.authorize(principal, &request.scope).await?;
        drop(guards);
        drop(documents);
        Ok(request.proposals)
    }
    pub async fn close(&self, principal: &Principal, version: DocumentVersion) -> Result<()> {
        let document = self.document(principal, &version).await?;
        // Signal active/queued work before trying to acquire its document lock.
        {
            let pending = self
                .pending
                .lock()
                .map_err(|_| anyhow::anyhow!("Language cancellation unavailable."))?;
            for ((id, _), (revision, cancel)) in pending.iter() {
                if id == &version.document_id && *revision == version.revision {
                    cancel.send_replace(true);
                }
            }
        }
        let mut state = document.state.lock().await;
        let current = self.authorize(principal, &version.scope).await?;
        ensure!(
            current.same_directory(&document.directory)?,
            "Language project changed while waiting."
        );
        ensure!(
            state.syntax.revision == version.revision,
            "Stale close revision; buffer cache retained."
        );
        state.closed = true;
        self.documents
            .lock()
            .map_err(|_| anyhow::anyhow!("Language sessions unavailable."))?
            .remove(&version.document_id);
        self.cleanup.retire_cached(&mut state);
        drop(state);
        // Closing the cache is not proof of physical stop. The same retirement
        // owner survives a cancelled close and participates in later shutdown.
        self.cleanup.wait().await
    }
    /// Call every 30 seconds from daemon lifecycle, also run at admission. Does
    /// not evict busy sessions and never deletes frontend buffers/user files.
    pub fn evict_idle(&self) -> Result<()> {
        let mut pool = self
            .documents
            .lock()
            .map_err(|_| anyhow::anyhow!("Language sessions unavailable."))?;
        pool.retain(|_, document| {
            let idle = document
                .last_used
                .lock()
                .map(|t| t.elapsed() >= IDLE)
                .unwrap_or(false);
            if idle && Arc::strong_count(document) == 1 {
                if let Ok(mut state) = document.state.try_lock() {
                    if state.server.is_some() {
                        self.cleanup.retire_cached(&mut state);
                    }
                    return false;
                }
            }
            true
        });
        Ok(())
    }
    /// Daemon-owned 30s maintenance: idle eviction plus live authority checks
    /// for cached servers. Revocation is checked immediately on each operation;
    /// idle background servers retire by this polling boundary, not instantly.
    pub async fn maintenance(&self) -> Result<()> {
        let evicted = self.evict_idle();
        let documents: Vec<_> = match self.documents.lock() {
            Ok(documents) => documents.values().cloned().collect(),
            Err(poisoned) => {
                self.cleanup.interrupted();
                poisoned.into_inner().values().cloned().collect()
            }
        };
        for document in documents {
            let lock = document.state.try_lock();
            if let Ok(mut state) = lock {
                if state.server.is_some() {
                    let authorized = if let Some(caller) = &state.server_caller {
                        match caller.verify().await {
                            Ok(principal) => {
                                self.authorize(&principal, &document.scope).await.is_ok()
                            }
                            Err(_) => false,
                        }
                    } else {
                        false
                    };
                    let registered =
                        match crate::configuration::service::current(&self.database).await {
                            Ok(configuration) => preferences::server_id(
                                &configuration.preferences.editor,
                                &document.language,
                                "",
                                &LanguageOperation::Hover { offset: 0 },
                            )
                            .and_then(|id| {
                                lsp::resolve_server(
                                    &self.data_dir,
                                    &id,
                                    &document.language,
                                    &document.path,
                                )
                            })
                            .is_ok_and(|config| {
                                state
                                    .server
                                    .as_ref()
                                    .is_some_and(|server| server.matches_config(&config))
                            }),
                            Err(_) => false,
                        };
                    // Revocation or a disabled/replaced registration retires cached processes too.
                    if !authorized || !registered {
                        self.cleanup.retire_cached(&mut state);
                    }
                }
            }
        }
        let captured = self.evict_captured(false);
        let stopped = self.cleanup.wait().await;
        stopped.and(captured).and(evicted)
    }
    pub async fn shutdown(&self) -> Result<()> {
        self.stopping.store(true, Ordering::Release);
        {
            let pending = match self.pending.lock() {
                Ok(pending) => pending,
                Err(poisoned) => {
                    self.cleanup.interrupted();
                    poisoned.into_inner()
                }
            };
            for (_, cancel) in pending.values() {
                cancel.send_replace(true);
            }
        }
        {
            let mut documents = match self.documents.lock() {
                Ok(documents) => documents,
                Err(poisoned) => {
                    self.cleanup.interrupted();
                    poisoned.into_inner()
                }
            };
            // Transfer every document before the first await. Each retirement
            // waits on its own busy document; one failure cannot skip others.
            for (_, document) in documents.drain() {
                self.cleanup.retire_document(document);
            }
        }
        let captured = self.evict_captured(true);
        self.cleanup.wait().await.and(captured)
    }
}
struct Pending<'a> {
    service: &'a LanguageService,
    key: (String, String),
}
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if let Ok(mut pending) = self.service.pending.lock() {
            pending.remove(&self.key);
        }
    }
}
fn ensure_open(state: &DocumentState) -> Result<()> {
    refuse_unless(
        !state.closed,
        410,
        "Language document expired; reopen from retained unsaved buffer.",
    )
}
fn validate_path(path: &str) -> Result<()> {
    ensure!(
        !path.is_empty()
            && path.len() <= 4096
            && !path.contains('\0')
            && !path
                .split('/')
                .any(|p| p.is_empty() || p == "." || p == ".."),
        "Choose a normalized project-relative language path."
    );
    Directory::parts(path)?;
    Ok(())
}
fn validate_proposal(syntax: &SyntaxDocument, proposal: &BufferEditProposal) -> Result<()> {
    ensure!(
        proposal.document.revision == syntax.revision,
        "Stale edit proposal revision."
    );
    ensure!(proposal.edits.len() <= 128, "Edit proposal exceeds limit.");
    let mut edits: Vec<_> = proposal.edits.iter().collect();
    edits.sort_by_key(|edit| (edit.range.start, edit.range.end));
    let mut end = 0;
    let mut previous = None;
    let mut size = syntax.text.len();
    for edit in edits {
        syntax::validate_range(&syntax.text, edit.range)?;
        ensure!(
            edit.range.start >= end && previous != Some(edit.range.start),
            "Edit proposal ranges overlap."
        );
        size = size
            .checked_sub((edit.range.end - edit.range.start) as usize)
            .and_then(|s| s.checked_add(edit.text.len()))
            .context("Edit proposal size overflow.")?;
        end = edit.range.end;
        previous = Some(edit.range.start);
    }
    ensure!(
        size <= syntax::MAX_CONTENT,
        "Edit proposal exceeds buffer limit."
    );
    Ok(())
}
