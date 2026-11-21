//! Device-view state only. No execution authority or canonical project writes.
use crate::features::session::OwnerIdentity;
use crate::{features::draft::Edit, models::AppState};
#[cfg(test)]
use kanto_contracts::identity::SessionBinding;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scope {
    pub runtime_id: String,
    pub principal_id: String,
    pub chat_id: i64,
    pub project_directory_id: Option<String>,
    /// Mounted view identity is never restored from a cosmetic layout record.
    #[serde(skip)]
    pub owner: Option<u64>,
}
impl Scope {
    pub(crate) fn capture(app: &AppState) -> Option<Self> {
        let binding = app
            .auth
            .owner_identity()
            .filter(|binding| binding.is_valid())?;
        Some(Self {
            runtime_id: binding.runtime_id.clone(),
            principal_id: binding.principal_id.clone(),
            chat_id: app.chat.selected_chat as i64,
            project_directory_id: app.projects.selected_id.clone(),
            owner: crate::features::chat_sessions::active_owner(app),
        })
    }
    pub(crate) fn current(&self, app: &AppState) -> bool {
        Self::capture(app).as_ref() == Some(self)
    }
    pub(super) fn labels_match(&self, other: &Self) -> bool {
        self.runtime_id == other.runtime_id
            && self.principal_id == other.principal_id
            && self.chat_id == other.chat_id
            && self.project_directory_id == other.project_directory_id
    }
}

/// Labels can return in A -> B -> A. A request must also match the captured
/// session and edit identities; retained view state is not a reply permit.
#[derive(Clone, PartialEq)]
pub(super) struct Stamp {
    scope: Option<Scope>,
    binding: Option<OwnerIdentity>,
    account: Edit,
    runtime: Edit,
    chat_epoch: u64,
}
impl Stamp {
    pub(super) fn capture(app: &AppState) -> Self {
        Self {
            scope: Scope::capture(app),
            binding: app.auth.owner_identity(),
            account: app.auth.selection_epoch.clone(),
            runtime: app.runtime.selection_epoch.clone(),
            chat_epoch: app.chat.attachment_epoch,
        }
    }
    pub(super) fn current(&self, app: &AppState) -> bool {
        *self == Self::capture(app)
    }
}

/// What a workspace tab shows. Opening a tool never starts a shell or invents
/// a file; Terminal and Editor need an explicitly captured project context.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Tool {
    Terminal,
    Subagents,
    Browser,
    Editor,
    Workflows,
    Media,
}
impl Tool {
    pub(crate) const ALL: [Self; 6] = [
        Self::Terminal,
        Self::Subagents,
        Self::Browser,
        Self::Editor,
        Self::Workflows,
        Self::Media,
    ];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Terminal => "Terminal",
            Self::Subagents => "Subagents",
            Self::Browser => "Browser",
            Self::Editor => "Editor",
            Self::Workflows => "Workflows",
            Self::Media => "Media",
        }
    }
    /// Terminal shells and browser pages each open in their own tab.
    pub(crate) fn repeats(self) -> bool {
        matches!(self, Self::Terminal | Self::Browser)
    }
}

/// Enough for real use and keeps the saved layout small.
pub(crate) const MAX_TABS: usize = 12;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tab {
    /// Never reused within a pane: terminal sessions and editor views are
    /// keyed by it, so a new tab cannot pick up a closed tab's state.
    pub id: u64,
    /// `None` is the New tab page.
    pub tool: Option<Tool>,
    /// "Terminal 2"; the lowest number no open tab of the tool uses.
    pub number: u32,
    /// A tool mounts when its tab is first shown, so a restored layout starts nothing.
    pub visited: bool,
    pub browser: super::web_tabs::Page,
}
impl Tab {
    pub(crate) fn label(&self) -> String {
        if self.tool == Some(Tool::Browser) {
            return self.browser.label();
        }
        match self.tool {
            None => "New tab".into(),
            Some(tool) if self.number > 1 => format!("{} {}", tool.label(), self.number),
            Some(tool) => tool.label().into(),
        }
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct Entry {
    pub id: u64,
    pub scope: Scope,
    pub open: bool,
    pub tabs: Vec<Tab>,
    /// Id of the selected tab.
    pub active: u64,
    pub worker: Option<kanto_contracts::runs::workers::Worker>,
    next_tab: u64,
    /// Unclamped user preference. A temporary narrow viewport cannot erase it.
    pub width: Option<f64>,
    /// Last completed resize, excluding a captured drag preview.
    pub committed_width: Option<f64>,
    pub layout_revision: u64,
    pub browser_closed: Vec<super::web_tabs::Binding>,
    pub browser_sessions: Vec<super::web_tabs::Session>,
}
impl Entry {
    fn new(id: u64, scope: Scope) -> Self {
        Self {
            id,
            scope,
            open: false,
            tabs: Vec::new(),
            active: 0,
            worker: None,
            next_tab: 0,
            width: None,
            committed_width: None,
            layout_revision: 0,
            browser_closed: Vec::new(),
            browser_sessions: Vec::new(),
        }
    }
    pub(crate) fn tab(&self, id: u64) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }
    /// The selected tab's tool; `None` on the New tab page.
    pub(crate) fn tool(&self) -> Option<Tool> {
        self.tab(self.active).and_then(|tab| tab.tool)
    }
    pub(super) fn untouched(&self) -> bool {
        !self.tabs.iter().any(|tab| tab.visited)
    }
    pub(crate) fn select(&mut self, id: u64) {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        tab.visited = true;
        self.active = id;
        self.worker = None;
    }
    fn tab_for(&mut self, tool: Option<Tool>) -> Tab {
        let id = self.next_tab;
        self.next_tab = id.checked_add(1).expect("workspace tab identity exhausted");
        let number = (1..)
            .find(|n| !self.tabs.iter().any(|t| t.tool == tool && t.number == *n))
            .unwrap();
        Tab {
            id,
            tool,
            number,
            visited: false,
            browser: Default::default(),
        }
    }
    /// Append a tool tab without selecting it. Also used to restore a layout.
    pub(super) fn push(&mut self, tool: Option<Tool>) -> u64 {
        let tab = self.tab_for(tool);
        let id = tab.id;
        self.tabs.push(tab);
        id
    }
    /// Open a tool in a new tab (Subagents: its one tab) and select it. Picking
    /// a tool on the New tab page replaces that page.
    pub(crate) fn add(&mut self, tool: Tool) -> Option<u64> {
        if tool == Tool::Browser
            && self
                .tabs
                .iter()
                .filter(|tab| tab.tool == Some(tool))
                .count()
                >= kanto_contracts::browser::MAX_TABS
        {
            return None;
        }
        let launcher = self
            .tabs
            .iter()
            .position(|tab| tab.id == self.active && tab.tool.is_none());
        let existing = (!tool.repeats())
            .then(|| self.tabs.iter().find(|tab| tab.tool == Some(tool)))
            .flatten()
            .map(|tab| tab.id);
        let id = match (existing, launcher) {
            (Some(id), Some(index)) => {
                self.tabs.remove(index);
                id
            }
            (Some(id), None) => id,
            (None, Some(index)) => {
                let tab = self.tab_for(Some(tool));
                let id = tab.id;
                self.tabs[index] = tab;
                id
            }
            (None, None) if self.tabs.len() < MAX_TABS => self.push(Some(tool)),
            (None, None) => return None,
        };
        self.select(id);
        Some(id)
    }
    /// "+": show the New tab page, reusing an open one.
    pub(crate) fn launcher(&mut self) {
        let id = match self.tabs.iter().find(|tab| tab.tool.is_none()) {
            Some(tab) => tab.id,
            None if self.tabs.len() < MAX_TABS => self.push(None),
            None => return,
        };
        self.select(id);
    }
    /// Remove a tab and select its neighbour. The last tab leaves a New tab page.
    pub(crate) fn close_tab(&mut self, id: u64) -> Option<Tab> {
        let index = self.tabs.iter().position(|tab| tab.id == id)?;
        let removed = self.tabs.remove(index);
        if let Some(binding) = &removed.browser.binding {
            self.browser_closed.push(binding.clone());
        }
        if self.tabs.is_empty() {
            self.push(None);
        }
        if self.active == id {
            let next = self.tabs[index.min(self.tabs.len() - 1)].id;
            self.select(next);
        }
        Some(removed)
    }
}

/// Mounted for this application session, not restored as open on reload.
/// Entries are never evicted implicitly: a tool owner may hold dirty buffers.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct State {
    pub entries: Vec<Entry>,
    next: u64,
    pub layout_revision: u64,
}
impl State {
    pub(crate) fn get(&self, scope: &Scope) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|entry| entry.scope == *scope)
            .or_else(|| {
                self.entries.iter().find(|entry| {
                    entry.scope.owner.is_none()
                        && !entry.open
                        && entry.untouched()
                        && entry.scope.labels_match(scope)
                })
            })
    }
    pub(crate) fn get_mut(&mut self, scope: &Scope) -> Option<&mut Entry> {
        let index = self
            .entries
            .iter()
            .position(|entry| entry.scope == *scope)
            .or_else(|| {
                self.entries.iter().position(|entry| {
                    entry.scope.owner.is_none()
                        && !entry.open
                        && entry.untouched()
                        && entry.scope.labels_match(scope)
                })
            })?;
        self.entries.get_mut(index)
    }
    pub(crate) fn id(&self, scope: &Scope) -> u64 {
        self.get(scope).map(|entry| entry.id).unwrap_or(self.next)
    }
    pub(super) fn ensure(&mut self, scope: Scope) -> &mut Entry {
        if self.get(&scope).is_none() {
            let id = self.next;
            self.next = self
                .next
                .checked_add(1)
                .expect("workspace view identity exhausted");
            self.entries.push(Entry::new(id, scope.clone()));
        }
        let entry = self.get_mut(&scope).unwrap();
        // Only untouched closed cosmetic layouts may adopt a fresh numeric owner.
        entry.scope = scope;
        entry
    }
    pub(super) fn changed(&mut self, scope: &Scope) {
        self.layout_revision = self
            .layout_revision
            .checked_add(1)
            .expect("workspace layout revision exhausted");
        let revision = self.layout_revision;
        if let Some(entry) = self.get_mut(scope) {
            entry.layout_revision = revision;
        }
    }
    pub(crate) fn toggle(&mut self, scope: Scope) {
        let entry = self.ensure(scope.clone());
        entry.open = !entry.open;
        if entry.open {
            let id = match entry.tab(entry.active).or(entry.tabs.first()) {
                Some(tab) => tab.id,
                None => entry.push(None),
            };
            entry.select(id);
        }
        self.changed(&scope);
    }
    pub(super) fn select(&mut self, scope: &Scope, tab: u64) {
        if let Some(entry) = self.get_mut(scope) {
            entry.select(tab);
            self.changed(scope);
        }
    }
    pub(crate) fn add(&mut self, scope: &Scope, tool: Tool) -> Option<u64> {
        let id = self.get_mut(scope)?.add(tool);
        self.changed(scope);
        id
    }
    pub(super) fn launcher(&mut self, scope: &Scope) {
        if let Some(entry) = self.get_mut(scope) {
            entry.launcher();
            self.changed(scope);
        }
    }
    pub(super) fn close_tab(&mut self, scope: &Scope, tab: u64) -> Option<Tab> {
        let removed = self.get_mut(scope)?.close_tab(tab);
        self.changed(scope);
        removed
    }
    pub(super) fn commit_width(&mut self, scope: &Scope, width: Option<f64>) {
        if let Some(entry) = self.get_mut(scope) {
            entry.width = width;
            entry.committed_width = width;
            self.changed(scope);
        }
    }
    pub(crate) fn close(&mut self, scope: &Scope) {
        if let Some(entry) = self.get_mut(scope) {
            entry.open = false;
        }
    }
    /// Matching backend admission can materialize the one unsent chat and/or
    /// resolve its unassigned project. Keep the mounted pane's numeric owner.
    /// A manual pin, existing destination or another principal is never merged.
    pub(crate) fn accepted(&mut self, old: &Scope, new: Scope) -> bool {
        if old == &new {
            return self.get(old).is_some();
        }
        if old.runtime_id != new.runtime_id
            || old.principal_id != new.principal_id
            || old.owner != new.owner
            || new.chat_id <= 0
            || (old.chat_id != 0 && old.chat_id != new.chat_id)
            || (old.project_directory_id.is_some()
                && old.project_directory_id != new.project_directory_id)
            || self.get(&new).is_some()
        {
            return false;
        }
        let Some(entry) = self.get_mut(old) else {
            return false;
        };
        entry.scope = new.clone();
        self.changed(&new);
        true
    }
}

pub(crate) fn blocked(app: &AppState) -> bool {
    app.chat.loading_chat
        || app.chat.draft_activity.composing
        || app.ui.active_modal.is_some()
        || app.runtime.picker.is_some()
        || app.ui.sidebar_open
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app() -> AppState {
        let mut app = AppState::default();
        app.auth.binding = Some(SessionBinding {
            runtime_id: "a".repeat(32),
            principal_id: "owner".into(),
            session_id: "b".repeat(64),
        });
        app.chat.selected_chat = 7;
        app
    }
    #[test]
    fn explicit_toggle_retains_tabs_width_visits_and_never_opens_on_reload() {
        let scope = Scope::capture(&app()).unwrap();
        let mut state = State::default();
        assert!(state.get(&scope).is_none());
        state.toggle(scope.clone());
        let entry = state.get_mut(&scope).unwrap();
        assert_eq!(entry.tabs.len(), 1);
        assert_eq!(entry.tool(), None, "the first open shows the New tab page");
        let browser = entry.add(Tool::Browser).unwrap();
        assert_eq!(entry.tabs.len(), 1, "a tool picked there replaces the page");
        entry.width = Some(712.0);
        let subagents = entry.add(Tool::Subagents).unwrap();
        state.close(&scope);
        state.toggle(scope.clone());
        let entry = state.get(&scope).unwrap();
        assert!(entry.open);
        assert_eq!(entry.tool(), Some(Tool::Subagents));
        assert_eq!(entry.width, Some(712.0));
        assert!(entry.tab(browser).unwrap().visited);
        assert!(entry.tab(subagents).unwrap().visited);
        assert!(!entry
            .tabs
            .iter()
            .any(|tab| tab.tool == Some(Tool::Terminal)));
        assert!(
            State::default().entries.is_empty(),
            "reload has no auto-open state"
        );
    }
    #[test]
    fn terminal_and_subagents_open_in_many_tabs_and_subagents_in_one() {
        let scope = Scope::capture(&app()).unwrap();
        let mut state = State::default();
        state.toggle(scope.clone());
        let entry = state.get_mut(&scope).unwrap();
        let one = entry.add(Tool::Terminal).unwrap();
        let two = entry.add(Tool::Terminal).unwrap();
        let browser = entry.add(Tool::Browser).unwrap();
        let subagents = entry.add(Tool::Subagents).unwrap();
        assert_eq!(entry.add(Tool::Subagents), Some(subagents));
        let labels: Vec<_> = entry.tabs.iter().map(Tab::label).collect();
        assert_eq!(labels, ["Terminal", "Terminal 2", "Browser", "Subagents"]);
        // Closing selects the neighbour. A new tab reuses the free number, not the id.
        entry.select(two);
        assert_eq!(entry.close_tab(two).unwrap().id, two);
        assert_eq!(entry.active, browser);
        let three = entry.add(Tool::Terminal).unwrap();
        assert_ne!(three, two);
        assert_eq!(entry.tab(three).unwrap().label(), "Terminal 2");
        assert_eq!(entry.tab(one).unwrap().label(), "Terminal");
        while entry.tabs.len() < MAX_TABS {
            entry.add(Tool::Terminal).unwrap();
        }
        assert_eq!(entry.add(Tool::Terminal), None);
        for id in entry.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>() {
            entry.close_tab(id);
        }
        assert_eq!(
            entry.tabs.len(),
            1,
            "closing the last tab leaves a New tab page"
        );
        assert_eq!(entry.tool(), None);
        entry.launcher();
        assert_eq!(entry.tabs.len(), 1, "\"+\" reuses an open New tab page");
    }
    #[test]
    fn matching_materialization_keeps_the_pane_owner_and_never_merges_other_scopes() {
        let mut app = app();
        app.chat.selected_chat = 0;
        let old = Scope::capture(&app).unwrap();
        let mut state = State::default();
        state.toggle(old.clone());
        state.get_mut(&old).unwrap().width = Some(712.0);
        let id = state.get(&old).unwrap().id;
        app.chat.selected_chat = 19;
        app.projects.selected_id = Some("resolved-grant".into());
        let new = Scope::capture(&app).unwrap();
        let mut wrong = new.clone();
        wrong.principal_id = "other".into();
        assert!(!state.accepted(&old, wrong));
        assert!(state.accepted(&old, new.clone()));
        assert!(state.get(&old).is_none());
        assert_eq!(state.get(&new).unwrap().id, id);
        assert_eq!(state.get(&new).unwrap().width, Some(712.0));
        assert!(state.get(&new).unwrap().open);
        assert!(!state.accepted(
            &new,
            Scope {
                project_directory_id: Some("different-pin".into()),
                ..new.clone()
            }
        ));
        state.toggle(old.clone());
        assert!(
            !state.accepted(&old, new),
            "existing pane identities are never overwritten"
        );
    }
    #[test]
    fn retention_is_separate_for_chat_machine_principal_and_project() {
        let mut app = app();
        let original = Scope::capture(&app).unwrap();
        let mut state = State::default();
        state.toggle(original.clone());
        state.get_mut(&original).unwrap().width = Some(680.0);
        let mut scopes = vec![original.clone()];
        app.chat.selected_chat += 1;
        scopes.push(Scope::capture(&app).unwrap());
        app.auth.binding.as_mut().unwrap().runtime_id = "c".repeat(32);
        scopes.push(Scope::capture(&app).unwrap());
        app.auth.binding.as_mut().unwrap().principal_id = "other".into();
        scopes.push(Scope::capture(&app).unwrap());
        app.projects.selected_id = Some("grant".into());
        scopes.push(Scope::capture(&app).unwrap());
        for scope in scopes.iter().skip(1) {
            assert!(state.get(scope).is_none());
            state.toggle(scope.clone());
            assert_eq!(state.get(scope).unwrap().width, None);
        }
        assert_eq!(state.entries.len(), 5);
        assert_eq!(state.get(&original).unwrap().width, Some(680.0));
    }
    #[test]
    fn a_b_a_and_reauthentication_reject_old_replies_not_retained_views() {
        let mut app = app();
        let scope = Scope::capture(&app).unwrap();
        let stamp = Stamp::capture(&app);
        app.chat.selected_chat = 8;
        app.chat.attachment_epoch += 1;
        assert!(!stamp.current(&app));
        app.chat.selected_chat = 7;
        assert!(scope.current(&app));
        assert!(!stamp.current(&app));
        let stamp = Stamp::capture(&app);
        app.runtime.selection_epoch = Edit::default();
        assert!(!stamp.current(&app));
        let stamp = Stamp::capture(&app);
        app.auth.binding.as_mut().unwrap().session_id = "d".repeat(64);
        assert!(scope.current(&app));
        assert!(!stamp.current(&app));
        app.auth.binding = None;
        assert!(!scope.current(&app));
    }
}
