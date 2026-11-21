//! Saved workflows: a paged list, one script with exact revisions, and runs
//! started from a saved version. The backend owns versions, admission and
//! cancellation. This feature keeps unsaved text, pending replies and runtime
//! guards in the state that the workspace provides once.
mod actions;
mod discovery;
mod editor;
mod library;
mod model;
mod run;
#[cfg(test)]
mod tests;

use crate::{
    features::{back, dialogs::ConfirmSettingsActionDialog},
    models::AppState,
};
use dioxus::prelude::*;
use model::{Confirm, Listing, Opening, Panel, Run};

/// Opaque, copyable handle the workspace keeps for retirement checks. It reads
/// the live state directly, so callbacks never need a context lookup.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct WorkflowsStore {
    panel: Panel,
}

impl WorkflowsStore {
    /// True while retiring the signed-in owner would discard unsaved text or a write
    /// that is not settled.
    pub(crate) fn blocks_retirement(self) -> bool {
        self.panel.blocks_retirement()
    }
}

/// Installs the Workflows state and returns its store. Call it once in
/// `workspace::provide`, after the composer access store, so drafts and started
/// runs survive navigation between destinations.
pub(crate) fn use_workflows_state(app: Signal<AppState>) -> WorkflowsStore {
    let listing = use_signal(Listing::default);
    let drafts = use_signal(Vec::<model::Editing>::new);
    let runs = use_signal(Vec::<Run>::new);
    let run_listing = use_signal(discovery::Listing::default);
    let unresolved = use_signal(Vec::<model::Unresolved>::new);
    let opening = use_signal(|| None::<Opening>);
    let switches = use_signal(|| 0u64);
    let tickets = use_signal(|| 0u64);
    let detail = use_signal(|| false);
    let confirm = use_signal(|| None::<Confirm>);
    let notice = use_signal(|| None::<String>);
    let seen_owner = use_signal(|| None::<model::OwnerKey>);
    let panel = Panel {
        app,
        listing,
        drafts,
        runs,
        run_listing,
        unresolved,
        opening,
        switches,
        tickets,
        detail,
        confirm,
        notice,
        seen_owner,
    };
    use_context_provider(|| panel);
    WorkflowsStore { panel }
}

/// The Workflows pane. `active: false` keeps its state mounted but inert, and
/// stops background run polling. `on_open_chat` receives the chat that holds a
/// started run. The workspace applies its own navigation guard there.
#[component]
pub(crate) fn WorkflowsPane(
    app: Signal<AppState>,
    #[props(default = true)] active: bool,
    on_open_chat: EventHandler<i64>,
) -> Element {
    let panel = consume_context::<Panel>();
    let identity = use_memo(move || {
        let state = app.read();
        (
            state.auth.selection_epoch.clone(),
            state.runtime.selection_epoch.clone(),
            state.auth.binding.clone(),
        )
    });
    use_effect(move || {
        identity();
        actions::sync_owner(panel);
        discovery::reload(panel, None);
    });
    use_resource(use_reactive!(|active| async move {
        loop {
            futures_timer::Delay::new(std::time::Duration::from_secs(2)).await;
            if active {
                actions::poll_runs(panel);
            }
        }
    }));
    let compact = crate::routes::use_adaptive_layout()() == crate::routes::AdaptiveLayout::Mobile;
    // The system Back gesture leaves the editor for the list, as its Back control
    // does. Otherwise it is left to the shell.
    back::use_back_handler(move || {
        if active && compact && panel.detail() {
            actions::back_to_list(panel);
            true
        } else {
            false
        }
    });
    let detail = panel.detail();
    let show_list = !compact || !detail;
    let show_detail = !compact || detail;
    let dialog = panel
        .confirm()
        .map(|confirm| (model::confirm_copy(&confirm), confirm));
    let notice = panel.notice();
    rsx! {
        section {
            class: if active { "flex min-h-0 flex-1 flex-col" } else { "hidden" },
            inert: if active { None } else { Some("") },
            aria_label: "Workflows",
            if let Some(message) = notice {
                div { class: "flex items-start gap-2 px-3 py-2 text-xs",
                    p { role: "alert", class: "m-0 min-w-0 flex-1 text-kanto-danger", "{message}" }
                    button {
                        r#type: "button",
                        class: "kanto-button",
                        onclick: move |_| panel.set_notice(None),
                        "Dismiss"
                    }
                }
            }
            div { class: "flex min-h-0 flex-1 flex-col min-[760px]:flex-row",
                if show_list {
                    div { class: "flex min-h-0 flex-1 flex-col border-b border-kanto-border min-[760px]:w-72 min-[760px]:flex-none min-[760px]:border-r min-[760px]:border-b-0",
                        library::Library { panel }
                        run::RunsPanel { panel, on_open_chat }
                    }
                }
                if show_detail {
                    editor::Editor { panel, compact, on_open_chat }
                }
            }
            crate::primitives::motion::Presented { open: dialog.is_some(),
            if let Some(((title, description, action), confirm)) = dialog {
                ConfirmSettingsActionDialog {
                    title,
                    description,
                    action,
                    on_cancel: move |_| panel.set_confirm(None),
                    on_confirm: move |_| {
                        panel.set_confirm(None);
                        actions::run_confirmed(panel, confirm.clone(), on_open_chat);
                    },
                }
            }
            }
        }
    }
}
