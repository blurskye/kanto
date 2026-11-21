//! Pools & models: the pools the daemon routes requests through, and the settings of one pool.
//! Reads and changes use the pool calls the web makes; labels and limits come from the shared
//! presentation rules. Model routes are shown as saved; they cannot be edited here yet.

mod defaults;

use super::detail::{self, Trail, TrailEvent};
use super::layout::{
    card, compact_section, empty, input_box, outline_button, run, section, segment, step_button,
};
use super::models::{retry_read, watch_model_changes};
use super::Page;
use crate::composer::input::TextInput;
use crate::session::Session;
use crate::theme::{px, Theme};
use gpui::{
    div, prelude::*, AnyElement, App, ClickEvent, Context, Div, Entity, FontWeight, Render,
    Subscription, Task, Window,
};
use kanto_client::connection::ClientError;
use kanto_client::providers::pools::PoolsConnection;
use kanto_client::providers::ProviderAccountsConnection;
use kanto_contracts::providers::accounts::ProviderAccountView;
use kanto_contracts::providers::inventory::{all_providers, find_provider};
use kanto_contracts::providers::pools::{
    DuplicatePool, ListPools, PoolDraft, PoolMember, PoolRevision, PoolView, SavePool,
};
use kanto_contracts::providers::usage::reporting::ResetPolicy;
use kanto_frontend_shared::presentation::pools as rules;

const SAVE_ERROR: &str = "Couldn't save the pool. Try again.";
const LOAD_ERROR: &str = "Couldn't load the saved version. Try again.";
const COPY_ERROR: &str = "Couldn't copy the pool. Try again.";
const RETIRE_ERROR: &str = "Couldn't retire the pool. Try again.";

/// A pool being edited: its saved state, the draft the controls change, and the text fields that
/// hold names and numbers until they are saved.
struct Editor {
    /// The saved pool; `None` while a new pool is being made.
    base: Option<PoolView>,
    draft: PoolDraft,
    label: Entity<TextInput>,
    slug: Entity<TextInput>,
    description: Entity<TextInput>,
    concurrency: Entity<TextInput>,
    queue_deadline: Entity<TextInput>,
    attempts: Entity<TextInput>,
    tokens: Entity<TextInput>,
    busy: bool,
    message: Option<(bool, String)>,
    /// The saved pool changed elsewhere, so the saved version can replace this draft.
    changed: bool,
    /// Retiring waits for a second click.
    confirming_retire: bool,
}

/// What a save returned: the saved pool, or a notice that the pool changed elsewhere.
enum Saved {
    Done(Box<PoolView>),
    Changed,
}

/// The values typed into the editor, checked the way the daemon accepts them.
struct Typed {
    label: String,
    slug: String,
    description: String,
    concurrency: u16,
    queue_deadline: u32,
    attempts: Option<u64>,
    tokens: Option<u64>,
}

/// The Pools & models page: the pools the daemon holds, and the editor for one of them.
pub struct PoolsPage {
    session: Session,
    trail: Entity<Trail>,
    _trail_changes: Subscription,
    /// Every pool; `None` until the first read finishes.
    pools: Option<Vec<PoolView>>,
    watch: Option<Task<()>>,
    pool_read: Option<Task<()>>,
    account_read: Option<Task<()>>,
    defaults: Entity<defaults::DefaultsPanel>,
    /// The accounts a pool can add, read when the chooser opens.
    accounts: Option<Vec<ProviderAccountView>>,
    adding: bool,
    editor: Option<Editor>,
}

impl PoolsPage {
    pub(super) const ADD_LABEL: &'static str = "Add pool";

    pub(super) fn sections(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> [(&'static str, AnyElement); 2] {
        [
            (
                "Default for new chats",
                self.defaults.clone().into_any_element(),
            ),
            ("Pools", self.pool_list(theme, cx).into_any_element()),
        ]
    }

    /// Reads the page's daemon data again. The settings window calls this each time the page opens.
    pub fn on_open(&mut self, cx: &mut Context<Self>) {
        if self.watch.is_none() {
            self.watch = Some(watch_model_changes(&self.session, Self::refresh, cx));
        }
        self.refresh(cx);
    }

    pub fn new(session: Session, trail: Entity<Trail>, cx: &mut Context<Self>) -> Self {
        let changes = cx.subscribe(&trail, |page, _, event: &TrailEvent, cx| {
            if matches!(
                event,
                TrailEvent::Close {
                    page: Page::Models,
                    ..
                }
            ) {
                page.editor = None;
                page.adding = false;
                cx.notify();
            }
        });
        let defaults = cx.new(|cx| defaults::DefaultsPanel::new(session.clone(), cx));
        Self {
            session,
            trail,
            _trail_changes: changes,
            pools: None,
            watch: None,
            pool_read: None,
            account_read: None,
            defaults,
            accounts: None,
            adding: false,
            editor: None,
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.reload(cx);
        self.defaults.update(cx, |page, cx| page.refresh(cx));
        if self.adding || self.accounts.is_some() {
            self.read_accounts(cx);
        }
    }

    /// Reads every page before replacing the list.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        let read = crate::net::spawn(cx, async move {
            let mut pools = Vec::new();
            let mut after = None;
            loop {
                let page = retry_read(|| {
                    connection.list_pools(ListPools {
                        after: after.clone(),
                        limit: 50,
                    })
                })
                .await?;
                pools.extend(page.pools);
                match page.next_after {
                    Some(next) if after.as_ref() != Some(&next) => after = Some(next),
                    _ => break,
                }
            }
            Ok(pools)
        });
        self.pool_read = Some(cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |page, cx| page.finish_pool_read(result, cx))
                .ok();
        }));
    }

    fn finish_pool_read(
        &mut self,
        result: Result<Vec<PoolView>, ClientError>,
        cx: &mut Context<Self>,
    ) {
        if let Ok(pools) = result {
            self.pools = Some(pools);
            cx.notify();
        }
    }

    /// Reads the accounts of every provider, for the chooser.
    fn read_accounts(&mut self, cx: &mut Context<Self>) {
        let connection = self.session.connection.clone();
        let read = crate::net::spawn(cx, async move {
            let mut accounts = Vec::new();
            for provider in all_providers() {
                let rows = retry_read(|| connection.list_provider_accounts(provider.id.to_owned()))
                    .await
                    .ok()?;
                accounts.extend(rows);
            }
            Some(accounts)
        });
        self.account_read = Some(cx.spawn(async move |this, cx| {
            if let Some(accounts) = read.await {
                this.update(cx, |page, cx| {
                    page.accounts = Some(accounts);
                    cx.notify();
                })
                .ok();
            }
        }));
    }

    /// Puts a pool into the list, replacing its earlier copy.
    fn publish(&mut self, view: PoolView) {
        let pools = self.pools.get_or_insert_with(Vec::new);
        match pools.iter_mut().find(|pool| pool.id == view.id) {
            Some(existing) => *existing = view,
            None => pools.push(view),
        }
    }

    /// Opens the editor on a saved pool, or on a new one when there is none.
    fn open(&mut self, base: Option<PoolView>, cx: &mut Context<Self>) {
        let draft = match &base {
            Some(view) => view.configuration.clone(),
            None => PoolDraft::default(),
        };
        let label = cx.new(|cx| TextInput::new(cx, "Name", false, false));
        let slug = cx.new(|cx| TextInput::new(cx, "Slug", false, false));
        let description = cx.new(|cx| TextInput::new(cx, "Description", false, false));
        let concurrency = cx.new(|cx| TextInput::new(cx, "1 to 256", false, false));
        let queue_deadline = cx.new(|cx| TextInput::new(cx, "0 to 3600", false, false));
        let attempts = cx.new(|cx| TextInput::new(cx, "No limit", false, false));
        let tokens = cx.new(|cx| TextInput::new(cx, "No limit", false, false));
        label.update(cx, |input, cx| input.set_text(&draft.label, cx));
        slug.update(cx, |input, cx| input.set_text(&draft.slug, cx));
        description.update(cx, |input, cx| input.set_text(&draft.description, cx));
        concurrency.update(cx, |input, cx| {
            input.set_text(&draft.limits.concurrent_operations.to_string(), cx)
        });
        queue_deadline.update(cx, |input, cx| {
            input.set_text(&draft.queue_deadline_seconds.to_string(), cx)
        });
        attempts.update(cx, |input, cx| {
            input.set_text(
                &draft
                    .limits
                    .physical_attempts
                    .map(|n| n.to_string())
                    .unwrap_or_default(),
                cx,
            )
        });
        tokens.update(cx, |input, cx| {
            input.set_text(
                &draft
                    .limits
                    .reserved_tokens
                    .map(|n| n.to_string())
                    .unwrap_or_default(),
                cx,
            )
        });
        let title = if base.is_some() {
            draft.label.clone()
        } else {
            "New pool".into()
        };
        self.trail.update(cx, |trail, cx| {
            if trail.on(Page::Models).next().is_some() {
                trail.rename(title, cx);
            } else {
                trail.open(Page::Models, title, cx);
            }
        });
        self.editor = Some(Editor {
            base,
            draft,
            label,
            slug,
            description,
            concurrency,
            queue_deadline,
            attempts,
            tokens,
            busy: false,
            message: None,
            changed: false,
            confirming_retire: false,
        });
        self.adding = false;
        cx.notify();
    }

    /// Changes the draft the controls edit.
    fn with_draft(&mut self, change: impl FnOnce(&mut PoolDraft), cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.as_mut() {
            change(&mut editor.draft);
            editor.message = None;
        }
        cx.notify();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.editor = None;
        self.adding = false;
        self.trail.update(cx, |trail, cx| trail.close(cx));
        cx.notify();
    }

    /// Shows a message under the editor's controls.
    fn note(&mut self, ok: bool, text: String, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.as_mut() {
            editor.busy = false;
            editor.message = Some((ok, text));
        }
        cx.notify();
    }

    /// Checks the typed values, then saves the pool with the revision it was read at.
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        if editor.busy {
            return;
        }
        if editor.base.as_ref().is_some_and(|base| base.retired) {
            self.note(
                false,
                "This pool is retired, so it can't be changed.".to_owned(),
                cx,
            );
            return;
        }
        let typed = match read_typed(editor, cx) {
            Ok(typed) => typed,
            Err(message) => {
                self.note(false, message, cx);
                return;
            }
        };
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let mut draft = editor.draft.clone();
        draft.label = typed.label;
        draft.slug = typed.slug;
        draft.description = typed.description;
        draft.limits.concurrent_operations = typed.concurrency;
        draft.queue_deadline_seconds = typed.queue_deadline;
        draft.limits.physical_attempts = typed.attempts;
        draft.limits.reserved_tokens = typed.tokens;
        let request = SavePool {
            pool_id: editor.base.as_ref().map(|base| base.id.clone()),
            expected_revision: editor.base.as_ref().map_or(0, |base| base.revision),
            draft,
        };
        editor.busy = true;
        editor.changed = false;
        editor.message = None;
        let form = editor.label.clone();
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                match connection.save_pool(request).await {
                    Ok(view) => Ok(Saved::Done(Box::new(view))),
                    Err(ClientError::Conflict) => Ok(Saved::Changed),
                    Err(_) => Err(String::new()),
                }
            },
            move |page, result, cx| page.on_saved(&form, result, cx),
        );
        cx.notify();
    }

    fn on_saved(
        &mut self,
        form: &Entity<TextInput>,
        result: Result<Saved, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(Saved::Done(view)) => {
                self.finish_editor_action(form, Ok(*view), "Pool saved.", SAVE_ERROR, cx)
            }
            Ok(Saved::Changed) | Err(_) if !self.is_editor(form) => {}
            Ok(Saved::Changed) => {
                if let Some(editor) = self.editor.as_mut() {
                    editor.changed = true;
                }
                self.note(false, SAVE_ERROR.to_owned(), cx);
            }
            Err(_) => self.note(false, SAVE_ERROR.to_owned(), cx),
        }
    }

    fn is_editor(&self, form: &Entity<TextInput>) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| editor.label == *form)
    }

    fn finish_editor_action(
        &mut self,
        form: &Entity<TextInput>,
        result: Result<PoolView, String>,
        success: &str,
        failure: &str,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(view) => {
                self.publish(view.clone());
                if self.is_editor(form) {
                    self.open(Some(view), cx);
                    self.note(true, success.to_owned(), cx);
                } else {
                    cx.notify();
                }
                self.reload(cx);
            }
            Err(_) if self.is_editor(form) => self.note(false, failure.to_owned(), cx),
            Err(_) => {}
        }
    }

    /// Replaces the draft with the saved pool's latest version, discarding the local changes.
    fn use_saved(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut().filter(|editor| !editor.busy) else {
            return;
        };
        let Some(id) = editor.base.as_ref().map(|base| base.id.clone()) else {
            return;
        };
        editor.busy = true;
        editor.message = None;
        let form = editor.label.clone();
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                retry_read(|| connection.load_pool(id.clone()))
                    .await
                    .map_err(|_| String::new())
            },
            move |page, result, cx| {
                page.finish_editor_action(
                    &form,
                    result,
                    "Loaded the saved version.",
                    LOAD_ERROR,
                    cx,
                )
            },
        );
        cx.notify();
    }

    /// Makes a copy of the open pool, and opens the copy.
    fn duplicate(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let Some(base) = editor.base.clone() else {
            return;
        };
        if editor.busy {
            return;
        }
        editor.busy = true;
        editor.message = None;
        let form = editor.label.clone();
        let request = DuplicatePool {
            source: PoolRevision {
                pool_id: base.id.clone(),
                expected_revision: base.revision,
            },
            slug: format!("{}-copy", base.configuration.slug),
            label: format!("{} copy", base.configuration.label),
        };
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .duplicate_pool(request)
                    .await
                    .map_err(|_| String::new())
            },
            move |page, result, cx| {
                page.finish_editor_action(&form, result, "Made a copy.", COPY_ERROR, cx)
            },
        );
        cx.notify();
    }

    /// Retires the open pool. The first click asks for a second one.
    fn retire(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let Some(base) = editor.base.clone() else {
            return;
        };
        if editor.busy {
            return;
        }
        if !editor.confirming_retire {
            editor.confirming_retire = true;
            cx.notify();
            return;
        }
        editor.confirming_retire = false;
        editor.busy = true;
        editor.message = None;
        let form = editor.label.clone();
        let request = PoolRevision {
            pool_id: base.id.clone(),
            expected_revision: base.revision,
        };
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .retire_pool(request)
                    .await
                    .map_err(|_| String::new())
            },
            move |page, result, cx| {
                page.finish_editor_action(&form, result, "Retired the pool.", RETIRE_ERROR, cx)
            },
        );
        cx.notify();
    }

    fn toggle_adding(&mut self, cx: &mut Context<Self>) {
        self.adding = !self.adding;
        if self.adding {
            self.read_accounts(cx);
        }
        cx.notify();
    }

    fn save_label(&self) -> &'static str {
        match self.editor.as_ref().map(|editor| editor.busy) {
            Some(true) => "Saving…",
            _ => "Save",
        }
    }
}

/// The values typed into the editor, read and checked.
fn read_typed(editor: &Editor, cx: &App) -> Result<Typed, String> {
    let text = |input: &Entity<TextInput>| input.read(cx).text().trim().to_owned();
    let label = text(&editor.label);
    if label.is_empty() {
        return Err("Give the pool a name.".to_owned());
    }
    let slug = text(&editor.slug);
    if slug.is_empty() {
        return Err("Give the pool a slug.".to_owned());
    }
    let concurrency = text(&editor.concurrency)
        .parse::<u16>()
        .ok()
        .filter(|value| (1..=256).contains(value))
        .ok_or_else(|| "Concurrent operations must be 1 to 256.".to_owned())?;
    let queue_deadline = text(&editor.queue_deadline)
        .parse::<u32>()
        .ok()
        .filter(|value| *value <= 3600)
        .ok_or_else(|| "Queue deadline must be 0 to 3600 seconds.".to_owned())?;
    let attempts = typed_limit(&text(&editor.attempts))
        .ok_or_else(|| "Total attempts must be a whole number.".to_owned())?;
    let tokens = typed_limit(&text(&editor.tokens))
        .ok_or_else(|| "Total tokens must be a whole number.".to_owned())?;
    Ok(Typed {
        label,
        slug,
        description: text(&editor.description),
        concurrency,
        queue_deadline,
        attempts,
        tokens,
    })
}

/// A typed limit, where a blank or 0 means no limit. `None` when the text is not a whole number.
fn typed_limit(text: &str) -> Option<Option<u64>> {
    if text.is_empty() {
        return Some(None);
    }
    text.parse::<u64>()
        .ok()
        .filter(|value| *value <= i64::MAX as u64)
        .map(rules::optional_limit)
}

impl Render for PoolsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        if let Some(editor) = self.editor.as_ref() {
            return self.editor_panel(editor, theme, cx).into_any_element();
        }
        let mut page = div().flex().flex_col().mt(px(-2.)).gap(px(28.));
        for (title, body) in self.sections(theme, cx) {
            let action = if title == "Pools" {
                outline_button("new-pool", "", theme)
                    .gap(px(6.))
                    .child(crate::icons::icon(
                        crate::icons::KIT_PLUS,
                        px(14.),
                        theme.text,
                    ))
                    .child(Self::ADD_LABEL)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open(None, cx)))
                    .into_any_element()
            } else {
                div().into_any_element()
            };
            page = page.child(compact_section(title, action, body, theme));
        }
        page.into_any_element()
    }
}

impl PoolsPage {
    /// One row per saved pool; a click opens it.
    fn pool_list(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = card(theme);
        let Some(pools) = self.pools.as_ref() else {
            return div();
        };
        if pools.is_empty() {
            return list.child(empty("No pools yet", theme).h(px(48.)));
        }
        for (index, pool) in pools.iter().enumerate() {
            list = list.child(self.pool_row(index, pool, theme, cx));
        }
        list
    }

    fn pool_row(
        &self,
        index: usize,
        pool: &PoolView,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let config = &pool.configuration;
        let mut status = format!(
            "{} · {}",
            rules::routing_strategy_label(config.strategy),
            count_of(config.members.len(), "account", "accounts"),
        );
        if pool.retired {
            status.push_str(" · Retired");
        } else if config.paused {
            status.push_str(" · Paused");
        }
        let id = pool.id.clone();
        div()
            .id(("pool-row", index))
            .flex()
            .flex_col()
            .gap(px(4.))
            .px(px(13.))
            .py(px(10.))
            .border_b_1()
            .border_color(theme.line)
            .cursor_pointer()
            .hover(move |style| style.bg(theme.hover))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let view = this
                    .pools
                    .as_ref()
                    .and_then(|pools| pools.iter().find(|pool| pool.id == id))
                    .cloned();
                if let Some(view) = view {
                    this.open(Some(view), cx);
                }
            }))
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(config.label.clone()),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme.muted)
                    .child(status),
            )
    }

    fn editor_panel(
        &self,
        editor: &Editor,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let draft = &editor.draft;
        let mut strategies = div().flex().flex_row().flex_wrap().gap(px(6.));
        for (index, option) in rules::ROUTING_STRATEGIES.into_iter().enumerate() {
            strategies = strategies.child(
                segment(
                    ("strategy", index),
                    rules::routing_strategy_label(option),
                    draft.strategy == option,
                    theme,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.with_draft(move |draft| draft.strategy = option, cx)
                })),
            );
        }
        let mut alternates = div().flex().flex_row().gap(px(6.));
        for count in 0u8..=2 {
            alternates = alternates.child(
                segment(
                    ("alternates", usize::from(count)),
                    rules::alternates_label(count),
                    draft.max_alternates == count,
                    theme,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.with_draft(move |draft| draft.max_alternates = count, cx)
                })),
            );
        }
        let mut status = div().flex().flex_row().gap(px(6.));
        for (index, (paused, label)) in [(false, "Active"), (true, "Paused")]
            .into_iter()
            .enumerate()
        {
            status = status.child(
                segment(("status", index), label, draft.paused == paused, theme).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.with_draft(move |draft| draft.paused = paused, cx)
                    }),
                ),
            );
        }
        let mut policies = vec![ResetPolicy::ManualOnly, ResetPolicy::OnPoolExhaustion];
        if draft.reset_policy == ResetPolicy::OnAccountExhaustion {
            policies.push(ResetPolicy::OnAccountExhaustion);
        }
        let mut reset = div().flex().flex_row().flex_wrap().gap(px(6.));
        for (index, policy) in policies.into_iter().enumerate() {
            reset = reset.child(
                segment(
                    ("reset", index),
                    rules::reset_policy_label(policy),
                    draft.reset_policy == policy,
                    theme,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.with_draft(move |draft| draft.reset_policy = policy, cx)
                })),
            );
        }

        let mut members = div().flex().flex_col();
        if draft.members.is_empty() {
            members = members.child(note_line("No accounts in this pool yet.", theme.muted));
        }
        for (index, member) in draft.members.iter().enumerate() {
            members = members.child(self.member_row(index, member, theme, cx));
        }

        let mut aliases = div().flex().flex_col().gap(px(4.));
        if draft.aliases.is_empty() {
            aliases = aliases.child(note_line("No model routes yet.", theme.muted));
        }
        for alias in &draft.aliases {
            aliases = aliases.child(note_line(
                &format!(
                    "{} ({}) · {}",
                    alias.label,
                    alias.slug,
                    count_of(alias.targets.len(), "route", "routes")
                ),
                theme.text,
            ));
        }
        let mut actions = div().flex().flex_row().flex_wrap().gap(px(10.)).child(
            outline_button("pool-save", self.save_label(), theme)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save(cx))),
        );
        if editor.base.is_some() {
            actions = actions.child(
                outline_button("pool-duplicate", "Duplicate", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.duplicate(cx))),
            );
            if !editor.base.as_ref().is_some_and(|base| base.retired) {
                let retire = if editor.confirming_retire {
                    "Confirm retire"
                } else {
                    "Retire"
                };
                actions = actions.child(
                    outline_button("pool-retire", retire, theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.retire(cx))),
                );
            }
        }
        actions = actions.child(
            outline_button("pool-close", "Close", theme)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))),
        );

        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(field_row(
                "Name",
                input_box(editor.label.clone(), theme),
                theme,
            ))
            .child(field_row(
                "Slug",
                input_box(editor.slug.clone(), theme),
                theme,
            ))
            .child(field_row(
                "Description",
                input_box(editor.description.clone(), theme),
                theme,
            ))
            .child(field_row("Status", status, theme))
            .child(field_row("Routing strategy", strategies, theme))
            .child(field_row("Safe alternate bound", alternates, theme))
            .child(field_row(
                "Concurrent operations",
                input_box(editor.concurrency.clone(), theme),
                theme,
            ))
            .child(field_row(
                "Queue deadline (seconds)",
                input_box(editor.queue_deadline.clone(), theme),
                theme,
            ))
            .child(field_row(
                "Total attempts",
                input_box(editor.attempts.clone(), theme),
                theme,
            ))
            .child(field_row(
                "Total tokens",
                input_box(editor.tokens.clone(), theme),
                theme,
            ))
            .child(field_row("Use a saved reset", reset, theme))
            .child(section("Members", members))
            .child(
                outline_button("pool-add-account", "Add an existing account", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_adding(cx))),
            );
        if self.adding {
            panel = panel.child(self.account_choices(editor, theme, cx));
        }
        panel = panel.child(section("Model routes", aliases));
        if let Some((ok, text)) = editor.message.clone() {
            let ink = if ok { theme.secondary } else { theme.danger };
            actions = actions.child(note_line(&text, ink));
        }
        if editor.changed {
            actions = actions.child(
                outline_button("pool-use-saved", "Use saved version", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.use_saved(cx))),
            );
        }
        detail::view(panel, Some(actions.into_any_element()), theme)
    }

    /// One member of the pool: its account, on/off, priority, weight and removal.
    fn member_row(
        &self,
        index: usize,
        member: &PoolMember,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let provider = find_provider(&member.provider_id)
            .map_or(member.provider_id.as_str(), |found| found.label);
        let account = self
            .accounts
            .as_ref()
            .and_then(|accounts| accounts.iter().find(|a| a.id == member.account_id))
            .map_or(member.account_id.clone(), |found| found.label.clone());
        let enabled = member.enabled;
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .py(px(8.))
            .border_b_1()
            .border_color(theme.line)
            .child(
                div()
                    .text_size(px(13.))
                    .child(format!("{provider} / {account}")),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        segment(
                            ("member-enabled", index),
                            if enabled { "On" } else { "Off" },
                            enabled,
                            theme,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.with_draft(
                                    move |draft| {
                                        if let Some(member) = draft.members.get_mut(index) {
                                            member.enabled = !member.enabled;
                                        }
                                    },
                                    cx,
                                )
                            },
                        )),
                    )
                    .child(note_line("Priority", theme.muted))
                    .child(
                        step_button(("priority-down", index), "−", theme).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.with_draft(
                                    move |draft| {
                                        if let Some(member) = draft.members.get_mut(index) {
                                            member.priority = member.priority.saturating_sub(1);
                                        }
                                    },
                                    cx,
                                )
                            },
                        )),
                    )
                    .child(note_line(&member.priority.to_string(), theme.text))
                    .child(
                        step_button(("priority-up", index), "+", theme).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.with_draft(
                                    move |draft| {
                                        if let Some(member) = draft.members.get_mut(index) {
                                            member.priority = member.priority.saturating_add(1);
                                        }
                                    },
                                    cx,
                                )
                            },
                        )),
                    )
                    .child(note_line("Weight", theme.muted))
                    .child(
                        step_button(("weight-down", index), "−", theme).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.with_draft(
                                    move |draft| {
                                        if let Some(member) = draft.members.get_mut(index) {
                                            member.weight = member.weight.saturating_sub(1).max(1);
                                        }
                                    },
                                    cx,
                                )
                            },
                        )),
                    )
                    .child(note_line(&member.weight.to_string(), theme.text))
                    .child(
                        step_button(("weight-up", index), "+", theme).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.with_draft(
                                    move |draft| {
                                        if let Some(member) = draft.members.get_mut(index) {
                                            member.weight =
                                                member.weight.saturating_add(1).min(1000);
                                        }
                                    },
                                    cx,
                                )
                            },
                        )),
                    )
                    .child(
                        outline_button(("member-remove", index), "Remove", theme).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.with_draft(
                                    move |draft| {
                                        if index < draft.members.len() {
                                            draft.members.remove(index);
                                        }
                                    },
                                    cx,
                                )
                            }),
                        ),
                    ),
            )
    }

    /// The accounts that can still be added to the pool.
    fn account_choices(
        &self,
        editor: &Editor,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut list = div().flex().flex_col().gap(px(6.));
        let Some(accounts) = self.accounts.as_ref() else {
            return list;
        };
        let mut shown = 0;
        for (index, account) in accounts.iter().enumerate() {
            if editor
                .draft
                .members
                .iter()
                .any(|member| member.account_id == account.id)
            {
                continue;
            }
            shown += 1;
            let added = account.clone();
            let provider = find_provider(&account.provider_id)
                .map_or(account.provider_id.clone(), |found| found.label.to_owned());
            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(13.))
                            .child(format!("{provider} / {}", account.label)),
                    )
                    .child(
                        outline_button(("member-add", index), "Add", theme).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                let member = PoolMember {
                                    provider_id: added.provider_id.clone(),
                                    account_id: added.id.clone(),
                                    enabled: true,
                                    priority: 0,
                                    weight: 1,
                                };
                                this.adding = false;
                                this.with_draft(move |draft| draft.members.push(member), cx);
                            },
                        )),
                    ),
            );
        }
        if shown == 0 {
            list = list.child(note_line(
                "Every account is already in this pool.",
                theme.muted,
            ));
        }
        list
    }
}

/// A label above its control.
fn field_row(label: &'static str, control: impl IntoElement, theme: Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(12.))
                .text_color(theme.muted)
                .child(label),
        )
        .child(control)
}

/// A line of small text in the given colour.
fn note_line(text: &str, ink: gpui::Hsla) -> Div {
    div()
        .text_size(px(12.))
        .text_color(ink)
        .child(text.to_owned())
}

/// A count with its noun in the singular for one, and in the plural otherwise.
fn count_of(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn a_failed_read_keeps_the_pool_list(cx: &mut gpui::TestAppContext) {
        cx.new(|cx| {
            let trail = cx.new(|_| Trail::default());
            let mut page = PoolsPage::new(crate::settings::tests::session(), trail, cx);
            let saved = PoolView {
                id: "pool".into(),
                revision: 1,
                retired: false,
                default_provider: None,
                configuration: PoolDraft::default(),
            };
            page.finish_pool_read(Ok(vec![saved.clone()]), cx);
            page.finish_pool_read(Err(ClientError::Offline), cx);
            assert_eq!(page.pools, Some(vec![saved]));
            page
        });
    }

    #[gpui::test]
    fn rejected_save_and_copy_keep_the_draft_and_report_the_action(cx: &mut gpui::TestAppContext) {
        cx.new(|cx| {
            let trail = cx.new(|_| Trail::default());
            let mut page = PoolsPage::new(crate::settings::tests::session(), trail, cx);
            page.open(None, cx);
            page.with_draft(|draft| draft.max_alternates = 0, cx);
            let form = page.editor.as_ref().unwrap().label.clone();
            form.update(cx, |input, cx| input.set_text("My draft", cx));
            page.on_saved(&form, Err("private details".into()), cx);
            assert_eq!(
                page.editor.as_ref().unwrap().message,
                Some((false, SAVE_ERROR.into()))
            );
            page.finish_editor_action(
                &form,
                Err("private details".into()),
                "Made a copy.",
                COPY_ERROR,
                cx,
            );
            let editor = page.editor.as_ref().unwrap();
            assert_eq!(editor.message, Some((false, COPY_ERROR.into())));
            assert_eq!(editor.label.read(cx).text(), "My draft");
            assert_eq!(editor.draft.max_alternates, 0);
            page
        });
    }
}
