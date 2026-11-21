//! Read-only project history in the Editor's Explorer switch.
use super::store::EditorScope;
use crate::{
    models::AppState,
    primitives::controls::{Button, Div},
};
use dioxus::prelude::*;
use kanto_client::{connection::ClientError, projects::git::GitConnection};
use kanto_contracts::projects::git::{
    GitHistoryCursor, GitQuery, GitQueryRequest, GitQueryResult, GitScope,
};

#[component]
pub(super) fn History(app: Signal<AppState>, scope: EditorScope, active: bool) -> Element {
    let mut cursor = use_signal(|| None::<GitHistoryCursor>);
    let mut refresh = use_signal(|| 0_u64);
    let current_scope = scope.clone();
    let page = use_resource(use_reactive((&scope, &active), move |(scope, active)| {
        let cursor = cursor();
        let _ = refresh();
        let source = crate::features::run_view::capture(app);
        async move {
            if !active || !scope.current(&app.peek()) {
                return None;
            }
            let result = async {
                source.revalidate().await?;
                let reply = source
                    .endpoint()?
                    .git_query(GitQueryRequest {
                        scope: GitScope {
                            runtime_id: scope.binding.runtime_id.clone(),
                            project_directory_id: scope.project_directory_id.clone(),
                            chat_id: None,
                        },
                        query: GitQuery::Graph { cursor, limit: 50 },
                        expected_state: None,
                    })
                    .await?;
                source.revalidate().await?;
                match reply {
                    GitQueryResult::Graph(page) => Ok(page),
                    _ => Err(ClientError::InvalidResponse),
                }
            }
            .await;
            Some((scope, result))
        }
    }));
    let result = page()
        .flatten()
        .filter(|(scope, _)| active && scope == &current_scope && scope.current(&app.peek()))
        .map(|(_, page)| page);
    rsx! {
        Div { class: "kanto-editor-history", aria_label: "History",
            Button { r#type: "button", class: "kanto-editor-history-refresh", disabled: !active,
                onclick: move |_| { cursor.set(None); refresh += 1; }, "Refresh" }
            match result {
                None => rsx! { p { class: "kanto-workspace-meta", role: "status", "Loading history…" } },
                Some(Err(error)) => rsx! { p { class: "kanto-workspace-error", role: "alert", "History unavailable: {error}" } },
                Some(Ok(page)) => rsx! {
                    if page.commits.is_empty() { p { class: "kanto-workspace-meta", "No history yet." } }
                    for commit in page.commits {
                        details { key: "{commit.object_id}", class: "kanto-editor-history-row",
                            summary {
                                span { "{commit.subject}" }
                                small { "{commit.author} · {commit.object_id.chars().take(7).collect::<String>()}" }
                            }
                            pre { "{commit.message}" }
                        }
                    }
                    if let Some(next) = page.next_cursor {
                        Button { r#type: "button", class: "kanto-editor-history-refresh", disabled: !active,
                            onclick: move |_| cursor.set(Some(next.clone())), "Older commits" }
                    }
                },
            }
        }
    }
}
