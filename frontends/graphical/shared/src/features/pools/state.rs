//! Retained pool drafts. Refresh, tab changes and mismatched ACKs never erase edits.
use super::*;
use crate::features::draft::{Activity, Edit};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tab {
    Pools,
    Aliases,
    Catalog,
}
#[derive(Clone)]
pub(super) struct Editor {
    pub base: Option<PoolView>,
    pub draft: PoolDraft,
    pub activity: Activity,
    pub source: crate::features::run_view::Source,
    pub alias_keys: Vec<u64>,
    pub target_keys: Vec<Vec<u64>>,
    pub next_key: u64,
    pub numbers: BTreeMap<String, String>,
    pub invalid_numbers: BTreeSet<String>,
}
impl Editor {
    pub fn new(
        base: Option<PoolView>,
        draft: PoolDraft,
        source: crate::features::run_view::Source,
    ) -> Self {
        let mut result = Self {
            base,
            draft,
            source,
            activity: Default::default(),
            alias_keys: vec![],
            target_keys: vec![],
            next_key: 0,
            numbers: BTreeMap::new(),
            invalid_numbers: BTreeSet::new(),
        };
        result.rekey();
        result
    }
    fn allocate(&mut self) -> u64 {
        let key = self.next_key;
        self.next_key = self.next_key.checked_add(1).expect("bounded editor keys");
        key
    }
    pub fn rekey(&mut self) {
        self.alias_keys.clear();
        self.target_keys.clear();
        self.numbers.clear();
        self.invalid_numbers.clear();
        for index in 0..self.draft.aliases.len() {
            let key = self.allocate();
            self.alias_keys.push(key);
            let mut targets = vec![];
            for _ in 0..self.draft.aliases[index].targets.len() {
                targets.push(self.allocate());
            }
            self.target_keys.push(targets);
        }
    }
    pub fn dirty(&self) -> bool {
        self.base
            .as_ref()
            .is_none_or(|p| p.configuration != self.draft)
    }
    pub fn request(&self) -> SavePool {
        SavePool {
            pool_id: self.base.as_ref().map(|p| p.id.clone()),
            expected_revision: self.base.as_ref().map_or(0, |p| p.revision),
            draft: self.draft.clone(),
        }
    }
    pub fn identity_capture(&self) -> IdentityCapture {
        IdentityCapture {
            aliases: self.alias_keys.clone(),
            targets: self.target_keys.clone(),
        }
    }
    pub fn acknowledge(&mut self, view: PoolView, submitted: &Edit, identities: &IdentityCapture) {
        if !self.activity.accepts(submitted) {
            merge_identities(
                &mut self.draft,
                &self.alias_keys,
                &self.target_keys,
                &view.configuration,
                identities,
            );
        }
        apply_ack(
            &mut self.draft,
            &mut self.base,
            &self.activity,
            view,
            submitted,
        );
    }
}
#[derive(Clone)]
pub(super) struct IdentityCapture {
    pub aliases: Vec<u64>,
    pub targets: Vec<Vec<u64>>,
}
fn merge_identities(
    draft: &mut PoolDraft,
    aliases: &[u64],
    targets: &[Vec<u64>],
    saved: &PoolDraft,
    captured: &IdentityCapture,
) {
    for (saved_index, alias) in saved.aliases.iter().enumerate() {
        let Some(key) = captured.aliases.get(saved_index) else {
            continue;
        };
        let Some(current) = aliases.iter().position(|id| id == key) else {
            continue;
        };
        let Some(draft_alias) = draft.aliases.get_mut(current) else {
            continue;
        };
        if draft_alias.id.is_none() {
            draft_alias.id = alias.id.clone();
        }
        for (saved_target, target) in alias.targets.iter().enumerate() {
            let Some(key) = captured
                .targets
                .get(saved_index)
                .and_then(|ids| ids.get(saved_target))
            else {
                continue;
            };
            let Some(current_target) = targets
                .get(current)
                .and_then(|ids| ids.iter().position(|id| id == key))
            else {
                continue;
            };
            if let Some(draft_target) = draft_alias.targets.get_mut(current_target) {
                if draft_target.id.is_none() {
                    draft_target.id = target.id.clone();
                }
            }
        }
    }
}
fn apply_ack(
    draft: &mut PoolDraft,
    base: &mut Option<PoolView>,
    activity: &Activity,
    view: PoolView,
    submitted: &Edit,
) {
    // If IME or an edit began after Save, only advance the observed baseline.
    if activity.accepts(submitted) {
        *draft = view.configuration.clone();
    }
    *base = Some(view);
}
/// The slug a pool name gives: lowercase letters and digits, with each run of
/// other characters becoming one dash. The backend accepts at most 80 characters.
fn slug_from_name(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(80);
    slug.trim_end_matches('-').to_owned()
}
fn join_member(draft: &mut PoolDraft, provider_id: &str, account_id: &str) {
    let present = draft
        .members
        .iter()
        .any(|m| m.provider_id == provider_id && m.account_id == account_id);
    if !present {
        draft.members.push(PoolMember {
            provider_id: provider_id.to_owned(),
            account_id: account_id.to_owned(),
            enabled: true,
            priority: 0,
            weight: 1,
        });
    }
}
fn leave_member(draft: &mut PoolDraft, provider_id: &str, account_id: &str) {
    let routed = draft
        .aliases
        .iter()
        .flat_map(|a| &a.targets)
        .any(|t| t.provider_id == provider_id && t.account_id == account_id);
    if !routed {
        draft
            .members
            .retain(|m| m.provider_id != provider_id || m.account_id != account_id);
    }
}
pub(super) struct State {
    pub tab: Tab,
    pub search: String,
    pub page: Option<PoolPage>,
    pub loading: bool,
    pub scope_number: u64,
    /// Serial for unsaved draft keys; it only grows, so keys are never reused.
    pub next_draft: u64,
    pub source: Option<crate::features::run_view::Source>,
    pub request: Edit,
    pub editors: BTreeMap<String, Editor>,
    pub selected: Option<String>,
    pub pending: bool,
    pub error: Option<String>,
    pub unconfirmed: bool,
    pub conflict: Option<PoolView>,
    pub conflict_key: Option<String>,
    pub preflight: Option<PoolPreflight>,
    pub provider: String,
    pub account: String,
    pub catalog: Option<kanto_contracts::providers::catalog::AccountCatalog>,
    /// Bounded read-only projections from the SAME account owner, never another store/editor.
    pub account_lists:
        BTreeMap<String, Vec<kanto_contracts::providers::accounts::ProviderAccountView>>,
    /// Wide layout: model lists read for the accounts a pool routes to. `None`
    /// while the read is in flight or after it failed, so it is asked once.
    pub route_catalogs:
        BTreeMap<(String, String), Option<kanto_contracts::providers::catalog::AccountCatalog>>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            tab: Tab::Pools,
            search: String::new(),
            page: None,
            loading: false,
            scope_number: 0,
            next_draft: 0,
            source: None,
            request: Edit::default(),
            editors: BTreeMap::new(),
            selected: None,
            pending: false,
            error: None,
            unconfirmed: false,
            conflict: None,
            conflict_key: None,
            preflight: None,
            provider: "openai".into(),
            account: String::new(),
            catalog: None,
            account_lists: BTreeMap::new(),
            route_catalogs: BTreeMap::new(),
        }
    }
}
impl State {
    pub fn editor(&self) -> Option<&Editor> {
        self.selected.as_ref().and_then(|key| self.editors.get(key))
    }
    pub fn edit(&mut self, change: impl FnOnce(&mut PoolDraft)) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        if let Some(editor) = self.editors.get_mut(&key) {
            editor.activity.edited();
            change(&mut editor.draft);
        }
        self.preflight = None;
    }
    /// A new pool takes its slug from its name. A saved pool keeps its slug,
    /// because selections record the slug they were made with.
    pub fn set_name(&mut self, name: String) {
        let new_pool = self.editor().is_some_and(|editor| editor.base.is_none());
        self.edit(|draft| {
            if new_pool {
                draft.slug = slug_from_name(&name);
            }
            draft.label = name;
        });
    }
    pub fn remove_member(&mut self, index: usize) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        if let Some(editor) = self.editors.get_mut(&key) {
            let prefix = format!("member-{}/", editor.draft.members[index].account_id);
            editor
                .numbers
                .retain(|field, _| !field.starts_with(&prefix));
            editor
                .invalid_numbers
                .retain(|field| !field.starts_with(&prefix));
            editor.draft.members.remove(index);
            editor.activity.edited();
        }
        self.preflight = None;
    }
    pub fn remove_alias(&mut self, index: usize) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        if let Some(editor) = self.editors.get_mut(&key) {
            let prefix = format!("alias-{}/", editor.alias_keys[index]);
            editor
                .numbers
                .retain(|field, _| !field.starts_with(&prefix));
            editor
                .invalid_numbers
                .retain(|field| !field.starts_with(&prefix));
            editor.draft.aliases.remove(index);
            editor.alias_keys.remove(index);
            editor.target_keys.remove(index);
            editor.activity.edited();
        }
        self.preflight = None;
    }
    pub fn remove_target(&mut self, alias: usize, target: usize) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        if let Some(editor) = self.editors.get_mut(&key) {
            editor.draft.aliases[alias].targets.remove(target);
            editor.target_keys[alias].remove(target);
            editor.activity.edited();
        }
        self.preflight = None;
    }
    pub fn add_alias(&mut self) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        if let Some(editor) = self.editors.get_mut(&key) {
            let id = editor.allocate();
            editor.alias_keys.push(id);
            editor.target_keys.push(vec![]);
            editor.draft.aliases.push(AliasDraft {
                id: None,
                slug: String::new(),
                label: String::new(),
                declared_identity: String::new(),
                requirements: Default::default(),
                targets: vec![],
            });
            editor.activity.edited();
        }
        self.preflight = None;
    }
    pub fn add_target(&mut self, alias: usize) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        if let Some(editor) = self.editors.get_mut(&key) {
            if let Some(member) = editor.draft.members.first().cloned() {
                let id = editor.allocate();
                editor.target_keys[alias].push(id);
                editor.draft.aliases[alias].targets.push(TargetDraft {
                    id: None,
                    provider_id: member.provider_id,
                    account_id: member.account_id,
                    model_id: String::new(),
                    protocol: kanto_contracts::providers::catalog::ModelProtocol::OpenAiCompatible,
                    enabled: true,
                    priority: None,
                    weight: None,
                });
                editor.activity.edited();
            }
        }
        self.preflight = None;
    }
    /// Wide layout: renaming a pool also renames the alias that carries its
    /// routes, while that alias still matches the old name.
    pub fn set_name_with_alias(&mut self, name: String) {
        let new_pool = self.editor().is_some_and(|editor| editor.base.is_none());
        self.edit(|draft| {
            let slug = if new_pool {
                slug_from_name(&name)
            } else {
                draft.slug.clone()
            };
            for alias in &mut draft.aliases {
                if alias.label == draft.label {
                    alias.label = name.clone();
                }
                if alias.declared_identity == draft.label {
                    alias.declared_identity = name.clone();
                }
                if new_pool && alias.slug == draft.slug {
                    alias.slug = slug.clone();
                }
            }
            draft.slug = slug;
            draft.label = name;
        });
    }
    /// Wide layout: an account row is a route of the pool's first alias. A pool
    /// without an alias gets one named after the pool; the account joins the members.
    pub fn add_route(&mut self, provider_id: String, account_id: String) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        if let Some(editor) = self.editors.get_mut(&key) {
            if editor.draft.aliases.is_empty() {
                let id = editor.allocate();
                editor.alias_keys.push(id);
                editor.target_keys.push(vec![]);
                let (slug, label) = (editor.draft.slug.clone(), editor.draft.label.clone());
                editor.draft.aliases.push(AliasDraft {
                    id: None,
                    slug,
                    declared_identity: label.clone(),
                    label,
                    requirements: Default::default(),
                    targets: vec![],
                });
            }
            let id = editor.allocate();
            editor.target_keys[0].push(id);
            editor.draft.aliases[0].targets.push(TargetDraft {
                id: None,
                provider_id: provider_id.clone(),
                account_id: account_id.clone(),
                model_id: String::new(),
                protocol: kanto_contracts::providers::catalog::ModelProtocol::OpenAiCompatible,
                enabled: true,
                priority: None,
                weight: None,
            });
            join_member(&mut editor.draft, &provider_id, &account_id);
            editor.activity.edited();
        }
        self.preflight = None;
    }
    /// Points a route at another account; its model is chosen again.
    pub fn set_route_account(
        &mut self,
        alias: usize,
        target: usize,
        provider_id: String,
        account_id: String,
    ) {
        self.edit(|draft| {
            let Some(route) = draft
                .aliases
                .get_mut(alias)
                .and_then(|a| a.targets.get_mut(target))
            else {
                return;
            };
            let previous = (route.provider_id.clone(), route.account_id.clone());
            route.provider_id = provider_id.clone();
            route.account_id = account_id.clone();
            route.model_id.clear();
            join_member(draft, &provider_id, &account_id);
            leave_member(draft, &previous.0, &previous.1);
        });
    }
    /// Removes a route, and its account from the members once no route uses it.
    pub fn remove_route(&mut self, alias: usize, target: usize) {
        let account = self.editor().and_then(|e| {
            e.draft
                .aliases
                .get(alias)
                .and_then(|a| a.targets.get(target))
                .map(|t| (t.provider_id.clone(), t.account_id.clone()))
        });
        let Some((provider_id, account_id)) = account else {
            return;
        };
        self.remove_target(alias, target);
        self.edit(|draft| leave_member(draft, &provider_id, &account_id));
    }
    pub fn merge_page(&mut self, incoming: PoolPage) {
        if let Some(existing) = &mut self.page {
            for pool in incoming.pools {
                if let Some(row) = existing.pools.iter_mut().find(|p| p.id == pool.id) {
                    *row = pool;
                } else {
                    existing.pools.push(pool);
                }
            }
            existing.next_after = incoming.next_after;
        } else {
            self.page = Some(incoming);
        }
    }
    pub fn publish(&mut self, view: PoolView) {
        if let Some(page) = &mut self.page {
            if let Some(row) = page.pools.iter_mut().find(|p| p.id == view.id) {
                *row = view;
            } else {
                page.pools.push(view);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn saved() -> PoolView {
        PoolView {
            id: "p".into(),
            revision: 2,
            retired: false,
            default_provider: None,
            configuration: PoolDraft {
                slug: "p".into(),
                label: "Saved".into(),
                description: "acknowledged".into(),
                ..Default::default()
            },
        }
    }
    #[test]
    fn save_ack_keeps_newer_unicode_crlf_and_ime_drafts() {
        for composition in [false, true] {
            let mut draft = saved().configuration;
            draft.description = "日本語\r\n🙂\n\n".into();
            let bytes = draft.description.as_bytes().to_vec();
            let mut base = None;
            let mut activity = Activity::default();
            let submitted = activity.edit.clone();
            if composition {
                activity.composition(true);
            } else {
                activity.edited();
            }
            apply_ack(&mut draft, &mut base, &activity, saved(), &submitted);
            assert_eq!(draft.description.as_bytes(), bytes);
            assert_eq!(base.unwrap().revision, 2);
        }
    }
    #[test]
    fn identity_ack_after_newer_edits_changes_ids_only_not_alias_text() {
        let target = TargetDraft {
            id: None,
            provider_id: "provider".into(),
            account_id: "a".into(),
            model_id: "exact".into(),
            protocol: kanto_contracts::providers::catalog::ModelProtocol::OpenAiCompatible,
            enabled: true,
            priority: None,
            weight: None,
        };
        let mut draft = PoolDraft::default();
        draft.aliases.push(AliasDraft {
            id: None,
            slug: "newer-slug".into(),
            label: "日本語\r\n🙂".into(),
            declared_identity: "declared".into(),
            requirements: Default::default(),
            targets: vec![target],
        });
        let mut saved = draft.clone();
        saved.aliases[0].slug = "submitted-slug".into();
        saved.aliases[0].id = Some("alias-id".into());
        saved.aliases[0].targets[0].id = Some("target-id".into());
        merge_identities(
            &mut draft,
            &[10],
            &[vec![11]],
            &saved,
            &IdentityCapture {
                aliases: vec![10],
                targets: vec![vec![11]],
            },
        );
        assert_eq!(draft.aliases[0].slug, "newer-slug");
        assert_eq!(draft.aliases[0].label, "日本語\r\n🙂");
        assert_eq!(draft.aliases[0].id.as_deref(), Some("alias-id"));
        assert_eq!(draft.aliases[0].targets[0].id.as_deref(), Some("target-id"));
    }
    #[test]
    fn matching_ack_advances_exact_configuration_only() {
        let mut draft = PoolDraft::default();
        let mut base = None;
        let activity = Activity::default();
        apply_ack(&mut draft, &mut base, &activity, saved(), &activity.edit);
        assert_eq!(draft, saved().configuration);
        assert_eq!(base.unwrap(), saved());
    }
    #[test]
    fn refresh_preserves_selection_search_and_every_retained_draft_key() {
        let mut state = State::default();
        state.search = "日本語".into();
        state.selected = Some("unsaved".into());
        state.merge_page(PoolPage {
            pools: vec![],
            next_after: Some("p".into()),
        });
        state.merge_page(PoolPage {
            pools: vec![],
            next_after: None,
        });
        assert_eq!(state.search, "日本語");
        assert_eq!(state.selected.as_deref(), Some("unsaved"));
    }
    #[test]
    fn new_pool_slug_comes_from_its_name() {
        assert_eq!(slug_from_name("Opus 5.5"), "opus-5-5");
        assert_eq!(slug_from_name("  Team -- Alpha!  "), "team-alpha");
        assert_eq!(slug_from_name(&"a".repeat(100)).len(), 80);
    }
}
