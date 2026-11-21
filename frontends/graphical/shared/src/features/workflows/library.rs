//! Paged list of saved workflows. A row opens that workflow's latest version.
//! Unsaved text is kept until the user confirms replacing it. Rows come only from
//! the listing that the signed-in owner loaded.
use super::{
    actions,
    model::{listed_for, ListStatus, Panel},
};
use crate::primitives::controls::{Button, Div};
use dioxus::prelude::*;

/// What a row needs to render. Copying only these keeps the list from holding
/// whole scripts on every render.
#[derive(Clone, PartialEq)]
struct Row {
    id: String,
    title: String,
    revision: i64,
    retired: bool,
}

#[component]
pub(super) fn Library(panel: Panel) -> Element {
    let owner = panel.signed_in();
    let (rows, status, more, selected) = {
        let listing = panel.listing.read();
        let owned = listing.owner == owner;
        let rows = listed_for(&listing, owner.as_ref())
            .iter()
            .map(|view| Row {
                id: view.reference.id.clone(),
                title: view.definition.title.clone(),
                revision: view.reference.revision,
                retired: view.retired,
            })
            .collect::<Vec<_>>();
        let selected = panel.editing().and_then(|editing| {
            editing
                .draft
                .reference()
                .map(|reference| reference.id.clone())
        });
        // A listing from an earlier owner is not shown; the pane is loading the current one.
        let status = if owned {
            listing.status.clone()
        } else {
            ListStatus::Loading
        };
        let more = owned && listing.next_after.is_some();
        (rows, status, more, selected)
    };
    rsx! {
        Div { class: "flex min-h-0 flex-1 flex-col",
            Div { class: "flex flex-wrap items-center gap-2 px-3 py-2",
                Button {
                    r#type: "button",
                    class: "kanto-button",
                    onclick: move |_| actions::new_draft(panel),
                    "New workflow"
                }
                Button {
                    r#type: "button",
                    class: "kanto-button",
                    disabled: status == ListStatus::Loading,
                    onclick: move |_| actions::refresh(panel),
                    "Refresh"
                }
            }
            if let ListStatus::Failed(message) = &status {
                p { role: "alert", class: "m-0 px-3 pb-2 text-xs text-kanto-danger",
                    "Workflows unavailable: {message}"
                }
            }
            if rows.is_empty() && status == ListStatus::Ready {
                p { class: "m-0 px-3 pb-3 text-xs text-kanto-muted", "No saved workflows yet." }
            }
            ul { class: "m-0 min-h-0 list-none overflow-y-auto p-0", aria_label: "Saved workflows",
                for row in rows {
                    LibraryRow { key: "{row.id}", panel, row, selected: selected.clone() }
                }
            }
            if more {
                Button {
                    r#type: "button",
                    class: "kanto-button m-3 self-start",
                    disabled: status == ListStatus::Loading,
                    onclick: move |_| actions::load_more(panel),
                    "More workflows"
                }
            }
        }
    }
}

#[component]
fn LibraryRow(panel: Panel, row: Row, selected: Option<String>) -> Element {
    let is_selected = selected.as_deref() == Some(row.id.as_str());
    let id = row.id.clone();
    rsx! {
        li {
            Button {
                r#type: "button",
                class: "flex min-h-11 w-full min-w-0 flex-col items-start gap-0.5 border-b border-kanto-border px-3 py-2 text-left text-sm",
                aria_pressed: is_selected,
                onclick: move |_| actions::pick(panel, id.clone()),
                span { class: "w-full truncate text-kanto-primary", "{row.title}" }
                span { class: "text-xs text-kanto-muted", "Revision {row.revision}" }
                if row.retired {
                    span { class: "text-xs text-kanto-danger", "Retired" }
                }
            }
        }
    }
}
