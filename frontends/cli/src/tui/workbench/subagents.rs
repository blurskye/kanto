//! Actual run hierarchy and observations. View closure never stops a worker.
use crate::tui::theme;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use kanto_client::connection::{
    ClientError, ClientSession, Reply, RunEvents, RuntimeConnection, Subscription,
};
use kanto_client::runs::RunHistoryConnection;
use kanto_contracts::runs::{
    history::{RunListRequest, RunRecord, MAX_PAGE},
    workers::{Worker, WorkerTree},
    AgentEvent, AgentRunInspection, SequencedAgentEvent,
};
use kanto_frontend_shared::conversations::{
    ending::{ending_from_event, RunEnding},
    run_projection::{MessageRole, RunProjection},
};
use ratatui::{layout::Rect, text::Line, widgets::Paragraph, Frame};

mod view;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
pub(crate) use view::render;

#[derive(Clone, Debug)]
pub(crate) struct RunNode {
    pub run_id: String,
    pub parent_run_id: Option<String>,
    /// None means discovered in an event, awaiting authorized snapshot/inspection.
    pub worker: Option<Worker>,
    child_label: Option<(String, String)>,
    pub inspection: Option<AgentRunInspection>,
    pub created_at: Option<i64>,
    pub settled_at: Option<i64>,
    pub cursor: i64,
    pub snapshot_floor: i64,
    pub ending: Option<RunEnding>,
    pub reports: BTreeMap<i64, String>,
    /// Only public text actually received through this run's authorized feed.
    pub projection: RunProjection,
    pub stop: Option<StopState>,
}
impl RunNode {
    fn public_source(&self, tools: bool) -> String {
        let mut source = String::new();
        for message in &self.projection.messages {
            let label = match message.role {
                MessageRole::Assistant => "Answer",
                MessageRole::Thinking => "Thinking",
                MessageRole::Tool => "Tool",
            };
            if message.tool.is_some() && !tools {
                continue;
            }
            source.push_str(&format!("\n{label}\n"));
            if let Some(tool) = &message.tool {
                source.push_str(&format!("{}\n{}\n", tool.name, tool.arguments_json));
            }
            source.push_str(&message.content);
            source.push('\n');
        }
        source
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StopState {
    Pending(u64),
    Received,
    Unknown(String),
    Failed(String),
}
pub(crate) enum SubagentIntent {
    Refresh,
    Inspect(String),
    Updates(String),
    Stop(String),
    OpenChat(i64),
    Copy(String),
}
pub(crate) struct SubagentsPane<C> {
    session: ClientSession<C>,
    epoch: Arc<()>,
    chat_id: i64,
    expected_root: Option<String>,
    serial: u64,
    latest_refresh: u64,
    inspections: BTreeMap<String, u64>,
    feeds: BTreeMap<String, u64>,
    readers: BTreeMap<String, tokio::sync::watch::Sender<()>>,
    pub detail_run: Option<String>,
    pub detail_top: usize,
    pub left: usize,
    pub root_run_id: Option<String>,
    pub nodes: BTreeMap<String, RunNode>,
    pub selected: usize,
    pub top: usize,
    pub more: bool,
    pub error: Option<String>,
    inspect_refused: bool,
    pub diagnostics: bool,
    stop_confirmation: Option<Identity>,
    pub composer_prefix: Option<crate::tui::prompt::AgentPick>,
}
#[derive(Clone, PartialEq, Eq)]
struct Identity {
    run_id: String,
    chat_id: Option<i64>,
    parent_run_id: Option<String>,
    root_run_id: String,
}
enum RequestKind {
    Refresh { history: bool },
    Inspect(Identity),
    Updates(Identity, i64),
    Stop(Identity),
}
pub(crate) struct SubagentRequest<C> {
    id: u64,
    session: ClientSession<C>,
    epoch: Arc<()>,
    chat_id: i64,
    kind: RequestKind,
}
enum CompletionKind<E> {
    Refresh(Reply<(WorkerTree, Vec<RunRecord>)>),
    Inspect(Identity, Reply<Option<AgentRunInspection>>),
    Updates(
        Identity,
        Reply<(AgentRunInspection, Subscription<E>, Vec<RunRecord>)>,
    ),
    Stop(Identity, bool, Reply<()>, Option<AgentRunInspection>),
}
pub(crate) struct SubagentCompletion<E> {
    id: u64,
    epoch: Arc<()>,
    chat_id: i64,
    kind: CompletionKind<E>,
}
pub(crate) struct RunFeed<E, C> {
    session: ClientSession<C>,
    epoch: Arc<()>,
    generation: u64,
    run_id: String,
    subscription: Subscription<E>,
    closed: tokio::sync::watch::Receiver<()>,
    cancelled: Option<Reply<Option<SequencedAgentEvent>>>,
    retried: bool,
}
pub(crate) struct RunUpdate {
    epoch: Arc<()>,
    generation: u64,
    run_id: String,
    reply: Reply<Option<SequencedAgentEvent>>,
    history: Vec<RunRecord>,
}
impl<E: RunEvents, C: RunHistoryConnection> RunFeed<E, C> {
    pub fn run_id(&self) -> &str {
        &self.run_id
    }
    pub async fn next(&mut self) -> RunUpdate {
        let reply = tokio::select! {
            biased;
            _ = self.closed.changed() => return RunUpdate {
                epoch: self.epoch.clone(), generation: self.generation,
                run_id: self.run_id.clone(), reply: self.cancelled.take().expect("reader stopped once"),
                history: Vec::new(),
            },
            reply = self.subscription.next() => reply,
        };
        // Fetch durable times only on lifecycle pushes, never on clock ticks.
        let event = reply.into_current(&self.session);
        let ids = match &event {
            Ok(Some(event))
                if ending_from_event(&event.event).is_some_and(RunEnding::is_durable)
                    || matches!(event.event, AgentEvent::RunStarted { .. }) =>
            {
                BTreeSet::from([self.run_id.clone()])
            }
            _ => BTreeSet::new(),
        };
        let history = load_history(&self.session, ids).await.unwrap_or_default();
        RunUpdate {
            epoch: self.epoch.clone(),
            generation: self.generation,
            run_id: self.run_id.clone(),
            reply: self.session.reply(event),
            history,
        }
    }
}

impl<C: RuntimeConnection + RunHistoryConnection> RunFeed<C::Events, C> {
    pub fn recovered(&mut self) {
        self.retried = false;
    }

    pub async fn reconnect(&mut self, cursor: i64) -> bool {
        if std::mem::replace(&mut self.retried, true) {
            return false;
        }
        tokio::select! {
            biased;
            _ = self.closed.changed() => false,
            reply = async {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                self.session.subscribe_run(&self.run_id, cursor).await
            } => {
                if let Ok(subscription) = reply.into_current(&self.session) {
                    self.subscription = subscription;
                    true
                } else { false }
            }
        }
    }
}

async fn load_history<C: RunHistoryConnection>(
    session: &ClientSession<C>,
    mut ids: BTreeSet<String>,
) -> Result<Vec<RunRecord>, ClientError> {
    let mut records = Vec::new();
    let mut before = None;
    while !ids.is_empty() {
        let page = session
            .connection()
            .list_runs(RunListRequest {
                from: 0,
                to: i64::MAX,
                before,
                limit: MAX_PAGE,
            })
            .await?;
        for record in page.runs {
            if ids.remove(&record.run_id) {
                records.push(record);
            }
        }
        match page.next_before {
            Some(next) if next > 0 && before.is_none_or(|previous| next < previous) => {
                before = Some(next)
            }
            None => break,
            _ => return Err(ClientError::InvalidResponse),
        }
    }
    Ok(records)
}

pub(crate) async fn execute<C: RuntimeConnection + RunHistoryConnection>(
    request: SubagentRequest<C>,
) -> SubagentCompletion<C::Events> {
    let kind = match request.kind {
        RequestKind::Refresh { history } => {
            let result = async {
                let read = || request.session.connection().workers(request.chat_id);
                let tree = match read().await {
                    Err(error) if !error.definitely_rejected() => {
                        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                        read().await?
                    }
                    result => result?,
                };
                let history = if history {
                    let ids = tree
                        .workers
                        .iter()
                        .map(|worker| worker.run_id.clone())
                        .collect();
                    load_history(&request.session, ids)
                        .await
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                Ok((tree, history))
            }
            .await;
            CompletionKind::Refresh(request.session.reply(result))
        }
        RequestKind::Inspect(identity) => {
            let result = request
                .session
                .inspect_run(&identity.run_id)
                .await
                .into_current(&request.session);
            let reply = match result {
                Err(error) if !error.definitely_rejected() => {
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    request.session.inspect_run(&identity.run_id).await
                }
                result => request.session.reply(result),
            };
            CompletionKind::Inspect(identity, reply)
        }
        RequestKind::Stop(identity) => {
            let mut dispatched = false;
            let result = async {
                let inspection = request
                    .session
                    .inspect_run(&identity.run_id)
                    .await
                    .into_current(&request.session)?
                    .ok_or(ClientError::InvalidResponse)?;
                validate_inspection(&identity, &inspection)?;
                if !inspection.status.is_active() {
                    return Err(ClientError::Conflict);
                }
                dispatched = true;
                request
                    .session
                    .cancel_run(&identity.run_id)
                    .await
                    .into_current(&request.session)
            }
            .await;
            let confirmation = if dispatched
                && result
                    .as_ref()
                    .err()
                    .is_some_and(|error| !stop_refused(error))
            {
                let read = || async {
                    request
                        .session
                        .inspect_run(&identity.run_id)
                        .await
                        .into_current(&request.session)
                };
                let mut observed = read().await;
                if observed
                    .as_ref()
                    .err()
                    .is_some_and(|error| !error.definitely_rejected())
                {
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    observed = read().await;
                }
                observed
                    .ok()
                    .flatten()
                    .filter(|inspection| validate_inspection(&identity, inspection).is_ok())
            } else {
                None
            };
            CompletionKind::Stop(
                identity,
                dispatched,
                request.session.reply(result),
                confirmation,
            )
        }
        RequestKind::Updates(identity, cursor) => {
            let read = || async {
                let inspection = request
                    .session
                    .inspect_run(&identity.run_id)
                    .await
                    .into_current(&request.session)?
                    .ok_or(ClientError::InvalidResponse)?;
                validate_inspection(&identity, &inspection)?;
                if cursor > inspection.last_sequence {
                    return Err(ClientError::InvalidResponse);
                }
                // Inspect snapshot first. Replay reports from our actual applied cursor, not
                // today's snapshot floor (which does not contain historical reports).
                let subscription = request
                    .session
                    .subscribe_run(&identity.run_id, cursor)
                    .await
                    .into_current(&request.session)?;
                let history =
                    load_history(&request.session, BTreeSet::from([identity.run_id.clone()]))
                        .await
                        .unwrap_or_default();
                Ok::<_, ClientError>((inspection, subscription, history))
            };
            let result = match read().await {
                Err(error) if !error.definitely_rejected() => {
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    read().await
                }
                result => result,
            };
            CompletionKind::Updates(identity, request.session.reply(result))
        }
    };
    SubagentCompletion {
        id: request.id,
        epoch: request.epoch,
        chat_id: request.chat_id,
        kind,
    }
}
fn stop_refused(error: &ClientError) -> bool {
    *error != ClientError::StaleContext
        && (error.definitely_rejected() || *error == ClientError::Conflict)
}
fn validate_inspection(
    identity: &Identity,
    inspection: &AgentRunInspection,
) -> Result<(), ClientError> {
    if inspection.run_id != identity.run_id
        || inspection.chat_id <= 0
        || identity
            .chat_id
            .is_some_and(|chat| inspection.chat_id != chat)
        || inspection.parent_run_id != identity.parent_run_id
        || inspection.root_run_id != identity.root_run_id
        || inspection.last_sequence < 0
        || inspection.depth < 0
        || inspection.attempt < 0
    {
        return Err(ClientError::InvalidResponse);
    }
    Ok(())
}
fn node(run_id: String, parent_run_id: Option<String>) -> RunNode {
    RunNode {
        run_id,
        parent_run_id,
        worker: None,
        child_label: None,
        inspection: None,
        created_at: None,
        settled_at: None,
        cursor: 0,
        snapshot_floor: 0,
        ending: None,
        reports: BTreeMap::new(),
        projection: RunProjection::new(0),
        stop: None,
    }
}
impl<C: Clone> SubagentsPane<C> {
    pub fn new(
        session: ClientSession<C>,
        chat_id: i64,
        expected_root: Option<String>,
    ) -> Result<Self, ClientError> {
        if chat_id <= 0
            || session.context().runtime_id.is_empty()
            || session.context().principal_id.is_empty()
            || expected_root.as_ref().is_some_and(|id| id.is_empty())
        {
            return Err(ClientError::InvalidRequest);
        }
        Ok(Self {
            session,
            epoch: Arc::new(()),
            chat_id,
            expected_root,
            serial: 0,
            latest_refresh: 0,
            inspections: BTreeMap::new(),
            feeds: BTreeMap::new(),
            readers: BTreeMap::new(),
            detail_run: None,
            detail_top: 0,
            left: 0,
            root_run_id: None,
            nodes: BTreeMap::new(),
            selected: 0,
            top: 0,
            more: false,
            error: None,
            inspect_refused: false,
            diagnostics: false,
            stop_confirmation: None,
            composer_prefix: None,
        })
    }
    /// Only authorized snapshots/inspections supply navigable chat IDs. Event
    /// placeholders and orphan rows cannot become conversation targets.
    pub fn chat_targets(&self) -> Option<(i64, Vec<i64>)> {
        let root = self.nodes.get(self.root_run_id.as_ref()?)?;
        if root.parent_run_id.is_some() {
            return None;
        }
        let chat_id = |node: &RunNode| {
            node.worker
                .as_ref()
                .map(|worker| worker.chat_id)
                .or_else(|| {
                    node.inspection
                        .as_ref()
                        .map(|inspection| inspection.chat_id)
                })
                .filter(|chat| *chat > 0)
        };
        let main = chat_id(root)?;
        let mut children = Vec::new();
        for (id, depth, orphan) in self.rows() {
            if orphan || depth == 0 {
                continue;
            }
            // rows() also includes detached roots; require this actual root.
            let mut ancestor = self.nodes.get(&id)?;
            let mut connected = false;
            for _ in 0..self.nodes.len() {
                let Some(parent) = ancestor.parent_run_id.as_ref() else {
                    break;
                };
                if Some(parent) == self.root_run_id.as_ref() {
                    connected = true;
                    break;
                }
                let Some(parent) = self.nodes.get(parent) else {
                    break;
                };
                ancestor = parent;
            }
            if connected {
                if let Some(chat) = chat_id(&self.nodes[&id]) {
                    if chat != main && !children.contains(&chat) {
                        children.push(chat);
                    }
                }
            }
        }
        Some((main, children))
    }
    pub fn retry_cursor(&self, id: &str) -> Option<i64> {
        let run = self.nodes.get(id)?;
        (!run.ending.is_some_and(RunEnding::is_durable)
            && run
                .inspection
                .as_ref()
                .is_none_or(|snapshot| snapshot.status.is_active()))
        .then_some(run.cursor)
    }

    pub fn can_retire(&self) -> bool {
        self.nodes.values().all(|run| {
            let terminal = run.ending.is_some_and(RunEnding::is_durable)
                || run
                    .inspection
                    .as_ref()
                    .map(|i| i.status)
                    .or_else(|| run.worker.as_ref().map(|w| w.status))
                    .is_some_and(|s| !s.is_active());
            terminal
                && !matches!(
                    run.stop,
                    Some(StopState::Pending(_) | StopState::Unknown(_))
                )
        })
    }
    pub fn is_current(&self, current: &ClientSession<C>) -> bool {
        self.session.reply(Ok(())).into_current(current).is_ok()
    }
    fn request(&mut self, kind: RequestKind) -> SubagentRequest<C> {
        self.serial += 1;
        SubagentRequest {
            id: self.serial,
            session: self.session.clone(),
            epoch: self.epoch.clone(),
            chat_id: self.chat_id,
            kind,
        }
    }
    pub fn begin_refresh(&mut self) -> SubagentRequest<C> {
        self.refresh_request(true)
    }

    pub fn begin_bar_refresh(&mut self) -> SubagentRequest<C> {
        self.refresh_request(false)
    }

    fn refresh_request(&mut self, history: bool) -> SubagentRequest<C> {
        let request = self.request(RequestKind::Refresh { history });
        self.latest_refresh = request.id;
        request
    }
    fn identity(&self, id: &str) -> Result<Identity, ClientError> {
        let root = self.root_run_id.as_ref().ok_or(ClientError::StaleContext)?;
        let node = self.nodes.get(id).ok_or(ClientError::InvalidRequest)?;
        let chat_id = node
            .worker
            .as_ref()
            .map(|w| w.chat_id)
            .or_else(|| node.inspection.as_ref().map(|i| i.chat_id));
        Ok(Identity {
            run_id: id.into(),
            chat_id,
            parent_run_id: node.parent_run_id.clone(),
            root_run_id: root.clone(),
        })
    }
    pub fn begin_inspect(&mut self, id: &str) -> Result<SubagentRequest<C>, ClientError> {
        let identity = self.identity(id)?;
        let request = self.request(RequestKind::Inspect(identity));
        if self.detail_run.as_deref() == Some(id) {
            self.inspect_refused = false;
        }
        self.inspections.insert(id.into(), request.id);
        Ok(request)
    }
    pub fn begin_updates(&mut self, id: &str) -> Result<SubagentRequest<C>, ClientError> {
        let identity = self.identity(id)?;
        let cursor = self
            .nodes
            .get(id)
            .ok_or(ClientError::InvalidRequest)?
            .cursor;
        let request = self.request(RequestKind::Updates(identity, cursor));
        self.inspections.insert(id.into(), request.id);
        self.feeds.insert(id.into(), request.id);
        // Dropping the previous sender wakes even a quiet network reader.
        self.readers
            .insert(id.into(), tokio::sync::watch::channel(()).0);
        Ok(request)
    }
    pub fn begin_stop(&mut self, id: &str) -> Result<SubagentRequest<C>, ClientError> {
        let identity = self.identity(id)?;
        let run = self.nodes.get(id).ok_or(ClientError::InvalidRequest)?;
        if identity.chat_id.is_none() {
            return Err(ClientError::StaleContext);
        }
        if matches!(
            run.stop,
            Some(StopState::Pending(_) | StopState::Received | StopState::Unknown(_))
        ) {
            return Err(ClientError::Conflict);
        }
        if run
            .inspection
            .as_ref()
            .map(|i| i.status)
            .or_else(|| run.worker.as_ref().map(|w| w.status))
            .is_some_and(|s| !s.is_active())
            || run.ending.is_some_and(RunEnding::is_durable)
        {
            return Err(ClientError::InvalidRequest);
        }
        let request = self.request(RequestKind::Stop(identity));
        self.nodes
            .get_mut(id)
            .ok_or(ClientError::InvalidRequest)?
            .stop = Some(StopState::Pending(request.id));
        Ok(request)
    }
    pub fn redirect_unavailable(&self) -> &'static str {
        "Redirecting workers isn't available yet."
    }
    pub fn resume_unavailable(&self) -> &'static str {
        "Resuming isn't available. Open the subagent's chat instead."
    }
    pub fn accept<E>(
        &mut self,
        current: &ClientSession<C>,
        completion: SubagentCompletion<E>,
    ) -> Result<Option<RunFeed<E, C>>, ClientError> {
        if !self.is_current(current)
            || !Arc::ptr_eq(&self.epoch, &completion.epoch)
            || self.chat_id != completion.chat_id
        {
            return Err(ClientError::StaleContext);
        }
        match completion.kind {
            CompletionKind::Refresh(reply) => {
                if completion.id != self.latest_refresh {
                    return Err(ClientError::StaleContext);
                }
                let (tree, history) = reply.into_current(current)?;
                self.install_tree(tree)?;
                self.install_history(history);
            }
            CompletionKind::Inspect(identity, reply) => {
                if self.inspections.get(&identity.run_id) != Some(&completion.id) {
                    return Err(ClientError::StaleContext);
                }
                let reply = reply.into_current(current);
                let refused = matches!(&reply, Ok(None))
                    || reply.as_ref().err().is_some_and(|error| {
                        *error != ClientError::StaleContext && error.definitely_rejected()
                    });
                let inspection = reply.and_then(|value| {
                    let inspection = value.ok_or(ClientError::InvalidResponse)?;
                    validate_inspection(&identity, &inspection)?;
                    self.install_inspection(inspection)
                });
                let cached = self.nodes.get(&identity.run_id).is_some_and(|run| {
                    run.worker.is_some()
                        || run.inspection.is_some()
                        || !run.projection.messages.is_empty()
                        || !run.reports.is_empty()
                });
                if inspection.is_ok()
                    || refused
                    || (cached && inspection != Err(ClientError::StaleContext))
                {
                    if self.detail_run.as_deref() != Some(identity.run_id.as_str()) {
                        self.detail_top = 0;
                        self.left = 0;
                    }
                    self.detail_run = Some(identity.run_id);
                    self.inspect_refused = refused && !cached;
                }
                inspection?;
            }
            CompletionKind::Updates(identity, reply) => {
                if self.inspections.get(&identity.run_id) != Some(&completion.id) {
                    return Err(ClientError::StaleContext);
                }
                let (inspection, subscription, history) = reply.into_current(current)?;
                validate_inspection(&identity, &inspection)?;
                self.install_inspection(inspection)?;
                self.install_history(history);
                return Ok(Some(RunFeed {
                    session: self.session.clone(),
                    epoch: self.epoch.clone(),
                    generation: completion.id,
                    closed: self.readers[&identity.run_id].subscribe(),
                    cancelled: Some(current.reply(Err(ClientError::StaleContext))),
                    run_id: identity.run_id,
                    subscription,
                    retried: false,
                }));
            }
            CompletionKind::Stop(identity, dispatched, reply, confirmation) => {
                let run = self
                    .nodes
                    .get_mut(&identity.run_id)
                    .ok_or(ClientError::StaleContext)?;
                if run.stop != Some(StopState::Pending(completion.id)) {
                    return Err(ClientError::StaleContext);
                }
                run.stop = Some(match reply.into_current(current) {
                    Ok(()) => StopState::Received, // cancellation request, NOT physical settlement
                    Err(error) if !dispatched || stop_refused(&error) => {
                        StopState::Failed(error.to_string())
                    }
                    Err(error) => StopState::Unknown(error.to_string()),
                });
                if let Some(inspection) = confirmation {
                    let _ = self.install_inspection(inspection);
                }
            }
        }
        Ok(None)
    }
    fn install_history(&mut self, records: Vec<RunRecord>) {
        for record in records {
            let Some(run) = self.nodes.get_mut(&record.run_id) else {
                continue;
            };
            if record.created_at < 0
                || record.settled_at.is_some_and(|end| end < record.created_at)
                || run.parent_run_id != record.parent_run_id
                || run
                    .worker
                    .as_ref()
                    .is_some_and(|worker| worker.chat_id != record.chat_id)
                || run
                    .inspection
                    .as_ref()
                    .is_some_and(|inspection| inspection.chat_id != record.chat_id)
            {
                continue;
            }
            run.created_at = Some(record.created_at);
            // A later in-flight snapshot cannot un-settle the same run.
            run.settled_at = run.settled_at.or(record.settled_at);
        }
    }
    fn install_tree(&mut self, tree: WorkerTree) -> Result<(), ClientError> {
        if tree.workers.len() > 256
            || self
                .expected_root
                .as_ref()
                .is_some_and(|root| tree.root_run_id.as_ref() != Some(root))
        {
            return Err(ClientError::InvalidResponse);
        }
        let mut seen = BTreeSet::new();
        for worker in &tree.workers {
            if worker.run_id.is_empty()
                || worker.chat_id <= 0
                || worker.depth < 0
                || !seen.insert(&worker.run_id)
                || worker.parent_run_id.as_ref() == Some(&worker.run_id)
            {
                return Err(ClientError::InvalidResponse);
            }
            if worker.parent_run_id.is_none()
                && worker.chat_id != self.chat_id
                && tree.root_run_id.as_ref() != Some(&worker.run_id)
            {
                return Err(ClientError::InvalidResponse);
            }
            if let Some(existing) = self.nodes.get(&worker.run_id) {
                if existing.parent_run_id != worker.parent_run_id {
                    return Err(ClientError::InvalidResponse);
                }
            }
        }
        if !tree.workers.is_empty()
            && self.expected_root.is_none()
            && !tree.workers.iter().any(|w| w.chat_id == self.chat_id)
        {
            return Err(ClientError::InvalidResponse);
        }
        // Refresh is chat-scoped unless explicitly pinned. Old controls keep
        // their run identities, but superseded reads/feeds cannot change the new tree.
        if self.root_run_id.is_some() && self.root_run_id != tree.root_run_id {
            self.composer_prefix = None;
            self.nodes.retain(|_, node| {
                matches!(
                    node.stop,
                    Some(StopState::Pending(_) | StopState::Unknown(_))
                )
            });
            self.inspections.clear();
            self.feeds.clear();
            self.readers.clear();
            self.detail_run = None;
            self.inspect_refused = false;
            self.stop_confirmation = None;
            self.selected = 0;
            self.top = 0;
        }
        // A partial snapshot of the same root cannot erase observed children.
        let selected_id = self.rows().get(self.selected).map(|(id, _, _)| id.clone());
        self.root_run_id = tree.root_run_id;
        self.more = tree.more;
        for worker in tree.workers {
            let entry = self
                .nodes
                .entry(worker.run_id.clone())
                .or_insert_with(|| node(worker.run_id.clone(), worker.parent_run_id.clone()));
            if !worker.status.is_active() {
                entry.stop = None;
            }
            entry.worker = Some(worker);
        }
        if let Some(id) = selected_id {
            if let Some(index) = self.rows().iter().position(|(row, _, _)| row == &id) {
                self.selected = index;
            }
        }
        self.error = None;
        Ok(())
    }
    fn install_inspection(&mut self, inspection: AgentRunInspection) -> Result<(), ClientError> {
        if self.root_run_id.as_ref() != Some(&inspection.root_run_id) {
            return Err(ClientError::InvalidResponse);
        }
        let run = self
            .nodes
            .get_mut(&inspection.run_id)
            .ok_or(ClientError::InvalidResponse)?;
        if inspection.last_sequence < run.snapshot_floor || inspection.last_sequence < run.cursor {
            return Err(ClientError::StaleContext);
        }
        if !inspection.status.is_active() {
            run.stop = None;
        }
        if self.detail_run.as_deref() == Some(inspection.run_id.as_str()) {
            self.inspect_refused = false;
        }
        run.snapshot_floor = inspection.last_sequence;
        run.inspection = Some(inspection);
        Ok(())
    }
    /// Returns false on duplicate replay. Gaps keep their last applied cursor and request a fresh snapshot/reconnect.
    pub fn accept_update(
        &mut self,
        current: &ClientSession<C>,
        update: RunUpdate,
    ) -> Result<bool, ClientError> {
        if !self.is_current(current)
            || !Arc::ptr_eq(&self.epoch, &update.epoch)
            || self.feeds.get(&update.run_id) != Some(&update.generation)
        {
            return Err(ClientError::StaleContext);
        }
        let event = match update.reply.into_current(current) {
            Ok(Some(event)) => event,
            Ok(None) => {
                return Ok(false);
            }
            Err(error) => {
                return Err(error);
            }
        };
        let child = match &event.event {
            AgentEvent::ChildRunStarted { run_id, .. }
            | AgentEvent::ChildRunProgress { run_id, .. }
            | AgentEvent::ChildRunCompleted { run_id, .. } => Some(run_id.clone()),
            _ => None,
        };
        if child.as_ref().is_some_and(|id| {
            id.is_empty()
                || id == &update.run_id
                || matches!(&event.event, AgentEvent::ChildRunStarted { depth, .. } if *depth < 0)
                || self
                    .nodes
                    .get(id)
                    .is_some_and(|n| n.parent_run_id.as_deref() != Some(update.run_id.as_str()))
        }) {
            return Err(ClientError::InvalidResponse);
        }
        let run = self
            .nodes
            .get_mut(&update.run_id)
            .ok_or(ClientError::InvalidResponse)?;
        if let AgentEvent::RunStarted { parent_run_id, .. } = &event.event {
            if parent_run_id != &run.parent_run_id {
                return Err(ClientError::InvalidResponse);
            }
        }
        if event.sequence <= run.cursor {
            return Ok(false);
        }
        if event.sequence != run.cursor + 1 {
            return Err(ClientError::InvalidResponse);
        }
        if event.sequence > run.snapshot_floor && run.ending.is_none() {
            run.ending = ending_from_event(&event.event); // shared terminal truth; Done never settles
            if run.ending.is_some_and(RunEnding::is_durable) {
                run.stop = None;
            }
        }
        run.projection.apply(&event.event);
        if let AgentEvent::ChildRunCompleted { summary, .. } = &event.event {
            run.reports.insert(event.sequence, summary.clone());
        }
        run.cursor = event.sequence;
        // The SOURCE stream is the actual parent. Never attach a child to whichever root is selected.
        if let Some(child) = child {
            let selected_id = self.rows().get(self.selected).map(|(id, _, _)| id.clone());
            let node = self
                .nodes
                .entry(child.clone())
                .or_insert_with(|| node(child, Some(update.run_id)));
            if let AgentEvent::ChildRunStarted {
                agent_name: Some(name),
                task,
                ..
            } = &event.event
            {
                node.child_label = Some((name.clone(), task.clone().unwrap_or_default()));
            }
            if let Some(id) = selected_id {
                if let Some(index) = self.rows().iter().position(|(row, _, _)| row == &id) {
                    self.selected = index;
                }
            }
        }
        self.install_history(update.history);
        Ok(true)
    }
    pub fn rows(&self) -> Vec<(String, usize, bool)> {
        let mut output = Vec::new();
        let mut seen = BTreeSet::new();
        let mut stack: Vec<_> = self
            .nodes
            .values()
            .rev()
            .filter(|n| n.parent_run_id.is_none())
            .map(|n| (n.run_id.clone(), 0usize, false))
            .collect();
        while let Some((id, depth, orphan)) = stack.pop() {
            if !seen.insert(id.clone()) {
                continue;
            }
            output.push((id.clone(), depth.min(16), orphan));
            stack.extend(
                self.nodes
                    .values()
                    .rev()
                    .filter(|n| n.parent_run_id.as_ref() == Some(&id))
                    .map(|n| (n.run_id.clone(), depth.saturating_add(1), false)),
            );
        }
        for id in self.nodes.keys().filter(|id| !seen.contains(*id)) {
            output.push((id.clone(), 0, true));
        }
        output
    }
    pub fn detail_source(&self, id: &str) -> Option<String> {
        self.worker_source(id, true, true)
    }
    fn arm_stop(&mut self, id: &str) {
        if self.nodes.get(id).is_some_and(|run| {
            matches!(
                run.stop,
                Some(StopState::Pending(_) | StopState::Received | StopState::Unknown(_))
            ) || run.ending.is_some_and(RunEnding::is_durable)
                || run
                    .inspection
                    .as_ref()
                    .map(|i| i.status)
                    .or_else(|| run.worker.as_ref().map(|w| w.status))
                    .is_some_and(|status| !status.is_active())
        }) {
            return;
        }
        match self.identity(id) {
            Ok(identity) if identity.chat_id.is_some() => self.stop_confirmation = Some(identity),
            _ => self.error = Some("Open this worker before stopping it.".into()),
        }
    }
    pub fn input_is_modal(&self) -> bool {
        self.stop_confirmation.is_some()
    }
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<SubagentIntent> {
        if key.kind == KeyEventKind::Release
            || key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return None;
        }
        if let Some(capture) = self.stop_confirmation.clone() {
            if key.kind != KeyEventKind::Press {
                return None;
            }
            self.stop_confirmation = None;
            if key.code == KeyCode::Char('y') {
                if self.identity(&capture.run_id).ok().as_ref() == Some(&capture) {
                    return Some(SubagentIntent::Stop(capture.run_id));
                }
                self.error = Some("This worker changed. Open it again before stopping.".into());
            }
            return None;
        }
        if key.code == KeyCode::Char('v') {
            self.diagnostics = !self.diagnostics;
            self.detail_top = 0;
            self.left = 0;
            if self.detail_run.is_none() {
                self.detail_run = self.rows().get(self.selected).map(|(id, _, _)| id.clone());
            }
            return None;
        }
        if let Some(id) = self.detail_run.clone() {
            let length = self.visible_source(&id).lines().count();
            match key.code {
                KeyCode::Esc => {
                    self.detail_run = None;
                    self.inspect_refused = false;
                    self.diagnostics = false;
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.detail_top = self
                        .detail_top
                        .saturating_add(1)
                        .min(length.saturating_sub(1))
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.detail_top = self.detail_top.saturating_sub(1)
                }
                KeyCode::PageDown => {
                    self.detail_top = self
                        .detail_top
                        .saturating_add(20)
                        .min(length.saturating_sub(1))
                }
                KeyCode::PageUp => self.detail_top = self.detail_top.saturating_sub(20),
                KeyCode::Home => self.detail_top = 0,
                KeyCode::End => self.detail_top = length.saturating_sub(1),
                KeyCode::Left | KeyCode::Char('h') => self.left = self.left.saturating_sub(8),
                KeyCode::Right | KeyCode::Char('l') => self.left = self.left.saturating_add(8),
                KeyCode::Char('y') => return self.detail_source(&id).map(SubagentIntent::Copy),
                KeyCode::Char('u') => return Some(SubagentIntent::Updates(id)),
                KeyCode::Char('s') => self.arm_stop(&id),
                KeyCode::Char('o') => {
                    if let Ok(identity) = self.identity(&id) {
                        if let Some(chat) = identity.chat_id {
                            return Some(SubagentIntent::OpenChat(chat));
                        }
                    }
                }
                _ => {}
            }
            return None;
        }
        let rows = self.rows();
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => {
                self.selected = self
                    .selected
                    .saturating_add(1)
                    .min(rows.len().saturating_sub(1))
            }
            KeyCode::Up | KeyCode::Char('k') => self.selected = self.selected.saturating_sub(1),
            KeyCode::Char('r') => return Some(SubagentIntent::Refresh),
            KeyCode::Enter => {
                if let Some((id, _, _)) = rows.get(self.selected) {
                    return Some(SubagentIntent::Inspect(id.clone()));
                }
            }
            KeyCode::Char('u') => {
                if let Some((id, _, _)) = rows.get(self.selected) {
                    return Some(SubagentIntent::Updates(id.clone()));
                }
            }
            KeyCode::Char('s') => {
                if let Some((id, _, _)) = rows.get(self.selected) {
                    self.arm_stop(id);
                }
            }
            KeyCode::PageDown => {
                self.selected = self
                    .selected
                    .saturating_add(20)
                    .min(rows.len().saturating_sub(1))
            }
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(20),
            KeyCode::Home => self.selected = 0,
            KeyCode::End => self.selected = rows.len().saturating_sub(1),
            KeyCode::Char('o') => {
                if let Some((id, _, _)) = rows.get(self.selected) {
                    if let Some(chat) = self.nodes.get(id).and_then(|n| {
                        n.worker
                            .as_ref()
                            .map(|w| w.chat_id)
                            .or_else(|| n.inspection.as_ref().map(|i| i.chat_id))
                    }) {
                        return Some(SubagentIntent::OpenChat(chat));
                    }
                }
            }
            KeyCode::Char('d') => self.error = Some(self.redirect_unavailable().into()),
            KeyCode::Char('c') => self.error = Some(self.resume_unavailable().into()),
            _ => {}
        }
        self.top = self.selected.saturating_sub(1);
        None
    }
    fn visible_source(&self, id: &str) -> String {
        self.worker_source(id, self.diagnostics, false)
            .unwrap_or_default()
    }

    fn worker_source(&self, id: &str, tools: bool, for_copy: bool) -> Option<String> {
        let run = self.nodes.get(id)?;
        let status = view::status(run);
        let mut source = if for_copy {
            format!("{}\n{status}\n", view::name(run))
        } else if status == "Didn't finish" {
            format!("{}\n", crate::tui::transcript::TURN_FAILED)
        } else {
            format!("{status}\n")
        };
        if let Some(worker) = &run.worker {
            source.push('\n');
            source.push_str(&worker.assignment);
            source.push('\n');
        }
        source.push_str(&run.public_source(tools));
        for report in run.reports.values() {
            source.push_str("\nReport\n");
            source.push_str(report);
            source.push('\n');
        }
        Some(source)
    }
}

#[cfg(test)]
mod tests;
