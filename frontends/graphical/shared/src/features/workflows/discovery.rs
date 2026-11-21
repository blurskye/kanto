//! Discover runs from previous client sessions; inspection owns their live state.
use super::model::{owner_key, ListStatus, OwnerKey, Panel, Run};
use crate::features::run_view;
use dioxus::prelude::*;
use kanto_client::{connection::ClientError, workflows::WorkflowsConnection};
use kanto_contracts::workflows::{WorkflowRunCursor, WorkflowRunSummary};

#[derive(Clone, Default)]
pub(super) struct Listing {
    pub owner: Option<OwnerKey>,
    pub generation: u64,
    pub status: ListStatus,
    pub next_before: Option<WorkflowRunCursor>,
}

pub(super) fn more(panel: Panel) {
    let listing = panel.run_listing.peek();
    if listing.status == ListStatus::Loading || listing.owner != owner_key(&panel.app.peek()) {
        return;
    }
    let before = listing.next_before.clone();
    drop(listing);
    if before.is_some() {
        reload(panel, before);
    }
}

pub(super) fn reload(panel: Panel, before: Option<WorkflowRunCursor>) {
    let owner = owner_key(&panel.app.peek());
    let mut listing = panel.run_listing;
    let generation = {
        let mut listing = listing.write();
        listing.generation += 1;
        listing.owner = owner.clone();
        listing.status = if owner.is_some() {
            ListStatus::Loading
        } else {
            ListStatus::Idle
        };
        if before.is_none() {
            listing.next_before = None;
        }
        listing.generation
    };
    let Some(owner) = owner else { return };
    let source = run_view::capture(panel.app);
    source.clone().spawn(async move {
        let result = async {
            if !source.root_current() {
                return Err(ClientError::StaleContext);
            }
            source.revalidate_retained().await?;
            source.retained_endpoint()?.list_workflow_runs(before).await
        }
        .await;
        if !source.root_current()
            || !source.authority_current()
            || owner_key(&panel.app.peek()).as_ref() != Some(&owner)
            || panel.run_listing.peek().generation != generation
        {
            return;
        }
        match result {
            Ok(page) => {
                panel.update_runs(|runs| merge_page(runs, &owner, page.runs));
                listing.with_mut(|listing| {
                    listing.status = ListStatus::Ready;
                    listing.next_before = page.next_before;
                });
            }
            Err(error) => {
                listing.with_mut(|listing| listing.status = ListStatus::Failed(error.to_string()))
            }
        }
    });
}

fn merge_page(runs: &mut Vec<Run>, owner: &OwnerKey, summaries: Vec<WorkflowRunSummary>) {
    for summary in summaries {
        if let Some(run) = runs
            .iter_mut()
            .find(|run| run.owner == *owner && run.run_id == summary.run_id)
        {
            // Inspection wins over list summaries, including replies to pause and stop.
            run.title = summary.title.clone();
            run.summary = Some(summary);
        } else {
            runs.push(Run {
                run_id: summary.run_id.clone(),
                chat_id: summary.chat_id,
                title: summary.title.clone(),
                owner: owner.clone(),
                view: None,
                summary: Some(summary),
                busy: false,
                notice: None,
            });
        }
    }
    runs.sort_by(|left, right| {
        let key = |run: &Run| {
            run.summary
                .as_ref()
                .map_or(i64::MAX, |summary| summary.created_at)
        };
        key(right)
            .cmp(&key(left))
            .then_with(|| right.run_id.cmp(&left.run_id))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use kanto_contracts::{
        runs::RunLifecycleState,
        workflows::{Definition, Reference, WorkflowRunView},
    };

    #[test]
    fn delayed_page_preserves_newer_completion_and_keeps_equal_ids_on_other_machines_separate() {
        let owner = OwnerKey {
            runtime_id: "first".into(),
            principal_id: "alice".into(),
        };
        let foreign = OwnerKey {
            runtime_id: "second".into(),
            ..owner.clone()
        };
        let summary = WorkflowRunSummary {
            run_id: "same-id".into(),
            chat_id: 7,
            reference: Reference {
                id: "saved".into(),
                revision: 1,
            },
            title: "Owned script".into(),
            status: RunLifecycleState::Running,
            paused: false,
            created_at: 1,
        };
        let mut runs = Vec::new();
        merge_page(&mut runs, &owner, vec![summary.clone()]);
        runs[0].view = Some(WorkflowRunView {
            run_id: summary.run_id.clone(),
            chat_id: 7,
            reference: summary.reference.clone(),
            definition: Definition {
                title: summary.title.clone(),
                description: String::new(),
                code: "args".into(),
            },
            args: serde_json::json!({}),
            status: RunLifecycleState::Completed,
            paused: false,
            error: None,
            result: Some(serde_json::json!("finished")),
        });
        merge_page(&mut runs, &owner, vec![summary.clone()]);
        assert_eq!(runs[0].status(), Some(&RunLifecycleState::Completed));
        assert_eq!(
            runs[0].view.as_ref().unwrap().result,
            Some(serde_json::json!("finished"))
        );
        let mut second = summary;
        second.title = "Other machine".into();
        merge_page(&mut runs, &foreign, vec![second]);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].owner, owner);
        assert_eq!(runs[0].title, "Owned script");
        assert_eq!(runs[1].owner, foreign);
        assert_eq!(runs[1].title, "Other machine");
    }
}
