//! Retained sender authority form; only safe saved intent crosses the wire.
//! Runtime seals verified session/device/resource epochs. No tokens in this view.
mod state;
use super::{ACTION, CONTROL};
use crate::{
    features::run_view,
    models::AppState,
    primitives::controls::{Button, Div, Fieldset, Input, Select},
};
use dioxus::prelude::*;
use kanto_client::connectors::ConnectorConnection;
use kanto_contracts::connectors::*;
use state::*;
#[derive(Clone)]
enum Confirmation {
    Save(SaveSenderGrant),
    Revoke(SenderGrantView, run_view::Source, ConnectorRevision),
    Select(GrantDraft, ConnectorRevision, run_view::Source),
}

#[component]
pub(super) fn SenderGrants(app: Signal<AppState>, view: ConnectorView, active: bool) -> Element {
    let mut state = use_signal(GrantState::default);
    let mut confirmation = use_signal(|| None::<Confirmation>);
    use_effect(move || {
        let app = app.read();
        let _ = (&app.runtime.selection_epoch, &app.auth.selection_epoch);
        let obsolete = state.peek().pending
            && state
                .peek()
                .pending_source
                .as_ref()
                .is_some_and(|s| !s.runtime_current());
        if obsolete {
            let mut s = state.write();
            s.pending = false;
            s.generation = s.generation.wrapping_add(1);
        }
    });
    let current = state.read();
    let draft = current.draft.clone();
    let rows = current.rows.clone();
    let pending = current.pending;
    let composing = current.activity.composing;
    let notice = current.notice.clone();
    let dirty = current.dirty();
    let stale = current.draft.is_some()
        && (!current
            .source
            .as_ref()
            .is_some_and(run_view::Source::runtime_current)
            || current.connection.as_ref().is_none_or(|c| {
                c.id != view.definition.id || c.expected_revision != view.definition.revision
            }));
    let more = current.more;
    let loaded = current.loaded_for.as_ref() == Some(&view.definition.id)
        && current.loaded_revision == Some(view.definition.revision)
        && current
            .loaded_source
            .as_ref()
            .is_some_and(run_view::Source::runtime_current);
    drop(current);
    let rows = if loaded { rows } else { Vec::new() };
    let target = ConnectorRevision {
        id: view.definition.id.clone(),
        expected_revision: view.definition.revision,
    };
    let load = use_callback({
        let target = target.clone();
        move |more: bool| {
            if !active || state.peek().pending {
                return;
            }
            let source = run_view::capture(app);
            let Ok(endpoint) = source.connection.endpoint.clone() else {
                return;
            };
            let id = target.id.clone();
            let after = if more && loaded {
                state.peek().after.clone()
            } else {
                None
            };
            let revision = target.expected_revision;
            let generation = state.peek().generation;
            {
                let mut s = state.write();
                s.pending = true;
                s.pending_source = Some(source.clone());
            }
            source.clone().spawn(async move {
                let result = endpoint
                    .sender_grants(SenderGrantRequest {
                        connection_id: id.clone(),
                        after: after.clone(),
                        limit: 50,
                    })
                    .await;
                if !source.runtime_current() {
                    return;
                }
                let Ok(mut s) = state.try_write() else {
                    return;
                };
                if s.generation != generation {
                    return;
                }
                s.pending = false;
                match result {
                    Ok(page) => {
                        if after.is_none() {
                            s.rows.clear();
                        }
                        for row in page.items {
                            if let Some(old) = s.rows.iter_mut().find(|g| g.id == row.id) {
                                if old.revision <= row.revision {
                                    *old = row;
                                }
                            } else {
                                s.rows.push(row);
                            }
                        }
                        s.loaded_for = Some(id);
                        s.loaded_revision = Some(revision);
                        s.loaded_source = Some(source);
                        s.after = page.next_after;
                        s.more = page.has_more;
                    }
                    Err(e) => s.notice = Some(format!("Couldn't load sender permissions: {e}")),
                }
            });
        }
    });
    let select = use_callback(
        move |(draft, connection): (GrantDraft, ConnectorRevision)| {
            if !active || state.peek().pending || state.peek().activity.composing {
                return;
            }
            if state.peek().dirty() || state.peek().uncertain.is_some() {
                confirmation.set(Some(Confirmation::Select(
                    draft,
                    connection,
                    run_view::capture(app),
                )));
                return;
            }
            let mut s = state.write();
            s.baseline = Some(draft.clone());
            s.draft = Some(draft);
            s.connection = Some(connection);
            s.source = Some(run_view::capture(app));
            s.generation = s.generation.wrapping_add(1);
            s.activity.edited();
            s.notice = None;
        },
    );
    let confirm_target = target.clone();
    let confirm = use_callback(move |()| {
        if !active || state.peek().pending || state.peek().activity.composing {
            return;
        }
        let Some(action) = confirmation.take() else {
            return;
        };
        if let Confirmation::Select(draft, connection, source) = action {
            if !source.runtime_current() || connection != confirm_target {
                state.write().notice = Some(
                    "This permission is from another machine or connection, so it wasn't applied."
                        .into(),
                );
                return;
            }
            let mut s = state.write();
            s.baseline = Some(draft.clone());
            s.draft = Some(draft);
            s.connection = Some(connection);
            s.source = Some(source);
            s.generation = s.generation.wrapping_add(1);
            s.activity.edited();
            s.uncertain = None;
            return;
        }
        let source = match &action {
            Confirmation::Revoke(_, source, connection) => {
                if connection != &confirm_target {
                    state.write().notice =
                        Some("The connection changed. Nothing was revoked.".into());
                    return;
                }
                source.clone()
            }
            _ => {
                let Some(source) = state.peek().source.clone() else {
                    return;
                };
                source
            }
        };
        if !source.runtime_current() {
            state.write().notice =
                Some("This form is from an earlier session. It wasn't applied.".into());
            return;
        }
        let source = source;
        let Ok(endpoint) = source.connection.endpoint.clone() else {
            return;
        };
        let generation = state.peek().generation;
        let edit = state.peek().activity.edit.clone();
        {
            let mut s = state.write();
            s.pending = true;
            s.pending_source = Some(source.clone());
        }
        if let Confirmation::Save(request) = &action {
            state.write().uncertain = Some(request.clone());
        }
        source.clone().spawn(async move {
            let result = match action {
                Confirmation::Save(request) => endpoint.save_sender_grant(request).await.map(Some),
                Confirmation::Revoke(row, _, _) => endpoint.revoke_sender_grant(RevokeSenderGrant { id: row.id, expected_revision: row.revision, confirmed: true }).await.map(|_| None),
                Confirmation::Select(_, _, _) => return,
            };
            if !source.runtime_current() { return; } let Ok(mut s) = state.try_write() else { return; };
            if s.generation != generation { return; } s.pending = false;
            let refresh = result.is_ok();
            if refresh { s.invalidate_rows(); }
            match result {
                Ok(Some(receipt)) => { if s.acknowledge(receipt, generation, &edit) { s.notice = Some("Sender permission saved.".into()); } else { s.notice = Some("Saved, but your later changes weren't included. Review before changing anything.".into()); } },
                Ok(None) => { s.notice = Some("Permission revoked.".into()); },
                Err(e) => {
                    if crate::features::settings_services::write_settled::<()>(&Err(e.clone())) { s.uncertain = None; }
                    s.notice = Some(format!("Couldn't confirm the change: {e}. Check the saved permissions."));
                },
            }
            drop(s);
            if refresh { load.call(false); }
        });
    });
    rsx! {
        Div { class: "space-y-3 border-t border-kanto-border pt-3", inert: (!active).then_some("true"),
            h3 { class: "text-base font-semibold", "Sender permissions" }
            p { class: "text-sm text-kanto-secondary", "Each sender and destination needs its own permission." }
            Button { class: ACTION, disabled: !active || pending, onclick: move |_| load.call(false), "Load saved sender permissions" }
            if loaded && rows.is_empty() { p { "No sender permissions yet." } }
            if !loaded { p { "Sender permissions haven't loaded." } }
            if let Some(notice) = notice { p { role: "status", "{notice}" } }
            for row in rows {
                Div { key: "{row.id}", class: "flex flex-wrap gap-2 border-b border-kanto-border py-2",
                    span { "Sender {row.restrictions.sender_id} · {row.restrictions.destination.conversation_id} · version {row.revision}" }
                    span { "{row.explanation}" }
                    Button { class: ACTION, disabled: !active || pending || composing, onclick: { let row = row.clone(); let target = target.clone(); move |_| select.call((GrantDraft::saved(&row), target.clone())) }, "Edit or reconfirm" }
                    Button { class: ACTION, disabled: !active || pending || composing || !row.enabled, onclick: { let row = row.clone(); let target = target.clone(); move |_| {
                        // Revoke is a new verified current-origin administrative operation.
                        confirmation.set(Some(Confirmation::Revoke(row.clone(), run_view::capture(app), target.clone())));
                    } }, "Revoke" }
                }
            }
            if more { Button { class: ACTION, disabled: !active || pending, onclick: move |_| load.call(true), "More sender permissions" } }
            Button { class: ACTION, disabled: !active || pending || composing || view.definition.draft.access.destinations.is_empty(), onclick: { let target = target.clone(); let destination = view.definition.draft.access.destinations.first().cloned(); move |_| if let Some(d) = &destination { select.call((GrantDraft::new(d.clone()), target.clone())); } }, "Add sender permission" }
            if let Some(draft) = draft {
                if stale { p { role: "status", "This permission is out of date. Reload and select it again." } }
                Fieldset { class: "space-y-3 border-0 p-0", disabled: !active || pending || stale,
                    oncompositionstart: move |_| state.write().activity.composition(true), oncompositionend: move |_| state.write().activity.composition(false),
                    legend { "Sender permission" }
                    label { "Sender ID", Input { class: CONTROL, disabled: draft.revision.is_some(), value: draft.restrictions.sender_id, oninput: move |e: FormEvent| state.write().edited(|d| d.restrictions.sender_id = e.value()) } }
                    label { "Permitted destination", Select { class: CONTROL, disabled: draft.revision.is_some(), value: view.definition.draft.access.destinations.iter().position(|d| d == &draft.restrictions.destination).map(|n| n.to_string()).unwrap_or("saved".into()),
                        onchange: { let destinations = view.definition.draft.access.destinations.clone(); move |e: FormEvent| if let Ok(i) = e.value().parse::<usize>() { if let Some(destination) = destinations.get(i) { state.write().edited(|d| d.restrictions.destination = destination.clone()); } } },
                        option { value: "saved", disabled: true, "Saved destination (or choose an allowed one)" }
                        for (i, d) in view.definition.draft.access.destinations.iter().enumerate() { option { value: "{i}", "{d.source_id} / {d.conversation_id} / {d.thread_id:?}" } }
                    } }
                    if draft.revision.is_some() { p { class: "text-xs text-kanto-secondary", "To change the sender or destination, revoke this permission and add a new one." } }
                    label { "Provider ID", Input { class: CONTROL, value: draft.restrictions.inference.provider_id, oninput: move |e: FormEvent| state.write().edited(|d| d.restrictions.inference.provider_id = e.value()) } }
                    label { "Account ID", Input { class: CONTROL, value: draft.restrictions.inference.account_id, oninput: move |e: FormEvent| state.write().edited(|d| d.restrictions.inference.account_id = e.value()) } }
                    label { "Model ID (no pool or fallback)", Input { class: CONTROL, value: draft.restrictions.inference.model_id, oninput: move |e: FormEvent| state.write().edited(|d| d.restrictions.inference.model_id = e.value()) } }
                    label { "Project directory ID (optional without tools)", Input { class: CONTROL, value: draft.restrictions.project_directory_id.unwrap_or_default(), oninput: move |e: FormEvent| state.write().edited(|d| d.restrictions.project_directory_id = (!e.value().is_empty()).then(|| e.value())) } }
                    for tool in [ConnectorTool::Glob, ConnectorTool::Grep, ConnectorTool::FileRead, ConnectorTool::FilePatch] {
                        label { class: "flex min-h-11 items-center gap-2", Input { r#type: "checkbox", checked: draft.restrictions.tools.contains(&tool), onchange: move |e: FormEvent| state.write().edited(|d| { d.restrictions.tools.remove(&tool); if e.checked() { d.restrictions.tools.insert(tool); } }) }, "{tool.name()}" }
                    }
                    p { class: "text-xs text-kanto-secondary", "File access covers the whole directory, with no shell, secrets or subtasks." }
                    for (i, label) in ["Model attempts", "Tool operations", "Elapsed seconds"].iter().enumerate() { label { "{label}", Input { class: CONTROL, inputmode: "numeric", value: draft.limits[i].clone(), oninput: move |e: FormEvent| state.write().edited(|d| d.limits[i] = e.value()) } } }
                    Button { class: ACTION, disabled: !dirty || composing || state.peek().uncertain.is_some(), onclick: move |_| { let baseline = state.peek().baseline.clone(); state.write().draft = baseline; state.write().activity.edited(); }, "Discard grant edits" }
                    Button { class: ACTION, disabled: composing || (!dirty && draft.revision.is_none() && state.peek().uncertain.is_none()), onclick: move |_| {
                        let request = state.peek().uncertain.clone().map(Ok).unwrap_or_else(|| { let s = state.peek(); s.draft.as_ref().ok_or("Permission draft unavailable.".into()).and_then(|d| d.request(target.clone())) });
                        match request { Ok(request) => confirmation.set(Some(Confirmation::Save(request))), Err(e) => state.write().notice = Some(e) }
                    }, if state.peek().uncertain.is_some() { "Review the unconfirmed permission" } else { "Review and save sender permission" } }
                }
            }
            if active {
                crate::primitives::motion::Presented { open: confirmation().is_some(),
                if let Some(action) = confirmation() {
                    crate::features::dialogs::ConfirmSettingsActionDialog {
                        title: match &action { Confirmation::Save(_) => "Allow this sender to use Kanto?", Confirmation::Revoke(_, _, _) => "Revoke sender permission?", Confirmation::Select(_, _, _) => "Replace your permission edits?" }.to_owned(),
                        description: match &action {
                            Confirmation::Save(r) => format!("Connection {} (version {}): sender {} in {} may use {}/{}/{} with up to {} model attempts, {} tool calls and {} seconds. File tools: {:?}.", r.connection.id, r.connection.expected_revision, r.restrictions.sender_id, r.restrictions.destination.conversation_id, r.restrictions.inference.provider_id, r.restrictions.inference.account_id, r.restrictions.inference.model_id, r.restrictions.limits.model_attempts, r.restrictions.limits.tool_calls, r.restrictions.limits.elapsed_seconds, r.restrictions.tools),
                            Confirmation::Revoke(r, _, c) => format!("Connection {} (version {}): revoke sender {}'s permission (version {})? Actions already taken can't be undone.", c.id, c.expected_revision, r.restrictions.sender_id, r.revision),
                            Confirmation::Select(_, _, _) => "Your permission edits will be discarded.".into(),
                        },
                        action: "Confirm change".to_owned(), on_cancel: move |_| confirmation.set(None), on_confirm: move |_| confirm.call(()),
                    }
                }
                }
            }
        }
    }
}
