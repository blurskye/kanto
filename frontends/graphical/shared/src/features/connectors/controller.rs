use super::*;
use crate::features::run_view;
use kanto_client::{bots::BotConnection, connectors::ConnectorConnection};

pub(super) fn refresh(app: Signal<AppState>, mut panel: Signal<PanelState>) {
    if panel.peek().loading {
        return;
    }
    let source = run_view::capture(app);
    let Ok(endpoint) = source.connection.endpoint.clone() else {
        panel.write().error =
            Some("Connect to the selected machine first. Your connector drafts were kept.".into());
        return;
    };
    panel.write().loading = true;
    source.clone().spawn(async move {
        let result = async {
            Ok::<_, kanto_client::connection::ClientError>((
                endpoint.connectors().await?,
                endpoint.bots().await?,
            ))
        }
        .await;
        if !source.runtime_current() {
            return;
        }
        let Ok(mut state) = panel.try_write() else {
            return;
        };
        state.loading = false;
        match result {
            Ok((items, bots)) => state.publish_snapshot(items, bots),
            Err(error) => state.error = Some(error.to_string()),
        }
    });
}
pub(super) fn save(
    app: Signal<AppState>,
    mut panel: Signal<PanelState>,
    mut token: Signal<String>,
    mut app_token: Signal<String>,
) {
    let state = panel.peek();
    if state.pending || state.activity.composing || !state.editor_current() {
        return;
    }
    let Some(editor) = state.editor.clone() else {
        return;
    };
    let edit = state.activity.edit.clone();
    let generation = state.generation;
    drop(state);
    let source = run_view::capture(app);
    let Ok(endpoint) = source.connection.endpoint.clone() else {
        return;
    };
    if let Err(error) = validate_replacement(editor.draft.service, &token.peek(), &app_token.peek())
    {
        panel.write().error = Some(error.into());
        return;
    }
    let replacement = if token.peek().is_empty() {
        None
    } else {
        Some(ConnectorCredentialWrite {
            bot_token: token.peek().clone(),
            app_token: (editor.draft.service == ConnectorService::Slack)
                .then(|| app_token.peek().clone()),
        })
    };
    if editor.id.is_none() && replacement.is_none() {
        panel.write().error = Some("Enter the credentials to add this connector.".into());
        return;
    }
    let draft = editor.request_draft();
    let operation_id = panel
        .peek()
        .save_operation
        .as_ref()
        .filter(|(old, _)| old == &edit)
        .map(|(_, id)| id.clone())
        .unwrap_or_else(|| {
            format!(
                "save_{}_{}",
                generation,
                crate::platform::clock::now_nanos()
            )
        });
    panel.write().save_operation = Some((edit.clone(), operation_id.clone()));
    let request = SaveConnector {
        operation_id,
        id: editor.id,
        expected_revision: editor.revision,
        draft,
        replacement,
    };
    panel.write().pending = true;
    source.clone().spawn(async move {
        let result = endpoint.save_connector(request).await;
        if !source.runtime_current() {
            return;
        }
        let Ok(mut state) = panel.try_write() else {
            return;
        };
        if state.generation != generation {
            return;
        }
        state.pending = false;
        match result {
            Ok(view) => {
                // Matching ACK updates metadata, not mounted input values.
                // It cannot roll back a newer saved definition/binding fact.
                if state.acknowledge_saved(&view, generation, &edit) {
                    if let Ok(mut value) = token.try_write() {
                        value.clear();
                    }
                    if let Ok(mut value) = app_token.try_write() {
                        value.clear();
                    }
                }
            }
            Err(error) => {
                state.error = Some(format!(
                    "{error} Your draft was kept. Check the saved state before trying again."
                ))
            }
        }
    });
}
fn validate_replacement(
    service: ConnectorService,
    token: &str,
    app_token: &str,
) -> Result<(), &'static str> {
    if service == ConnectorService::Slack && token.is_empty() != app_token.is_empty() {
        return Err("To replace Slack credentials, re-enter both the bot token and app token. Your inputs are kept.");
    }
    Ok(())
}

#[cfg(test)]
mod credential_tests {
    use super::*;
    #[test]
    fn incomplete_slack_rotation_is_refused_before_metadata_save() {
        assert!(validate_replacement(ConnectorService::Slack, "", "xapp-new").is_err());
        assert!(validate_replacement(ConnectorService::Slack, "xoxb-new", "").is_err());
        assert!(validate_replacement(ConnectorService::Slack, "xoxb-new", "xapp-new").is_ok());
        assert!(validate_replacement(ConnectorService::Slack, "", "").is_ok());
    }
}

pub(super) fn check(app: Signal<AppState>, mut panel: Signal<PanelState>, view: ConnectorView) {
    if panel.peek().pending || !panel.peek().editor_current() {
        return;
    }
    let source = run_view::capture(app);
    let Ok(endpoint) = source.connection.endpoint.clone() else {
        return;
    };
    let generation = panel.peek().generation;
    panel.write().pending = true;
    source.clone().spawn(async move {
        let result = endpoint
            .check_connector(ConnectorRevision {
                id: view.definition.id,
                expected_revision: view.definition.revision,
            })
            .await;
        if !source.runtime_current() {
            return;
        }
        let Ok(mut state) = panel.try_write() else {
            return;
        };
        if state.generation != generation {
            return;
        }
        state.pending = false;
        match result {
            Ok(check) => {
                state.notice = Some(format!(
                    "{} Issued scopes: {}",
                    check.explanation,
                    if check.scopes.is_empty() {
                        "Not reported".into()
                    } else {
                        check.scopes.join(", ")
                    }
                ))
            }
            Err(error) => state.error = Some(error.to_string()),
        }
        drop(state);
        refresh(app, panel);
    });
}
pub(super) fn confirm(
    app: Signal<AppState>,
    mut panel: Signal<PanelState>,
    mut token: Signal<String>,
    mut app_token: Signal<String>,
) {
    if panel.peek().pending || panel.peek().activity.composing {
        return;
    }
    let Some(action) = panel.write().confirmation.take() else {
        return;
    };
    if let Confirm::Select(view) = action {
        panel.write().select(view, run_view::capture(app));
        token.set(String::new());
        app_token.set(String::new());
        return;
    }
    if let Confirm::New(service) = action {
        panel
            .write()
            .new_connection(service, run_view::capture(app));
        token.set(String::new());
        app_token.set(String::new());
        return;
    }
    if !panel.peek().editor_current() {
        return;
    }
    if let Confirm::Resolve(view) = &action {
        let mut state = panel.write();
        if state.resolve_compared_revision(view) {
            state.notice = Some("Compared with the saved version. Your edits were kept.".into());
        }
        return;
    }
    let source = run_view::capture(app);
    let Ok(endpoint) = source.connection.endpoint.clone() else {
        return;
    };
    let generation = panel.peek().generation;
    let test_request = if matches!(action, Confirm::Test) {
        let state = panel.peek();
        let Some(editor) = &state.editor else {
            return;
        };
        let Some(view) = state
            .items
            .iter()
            .find(|v| Some(&v.definition.id) == editor.id.as_ref())
            .cloned()
        else {
            return;
        };
        let Some(destination) = view
            .definition
            .draft
            .access
            .destinations
            .get(state.selected_destination)
            .cloned()
        else {
            return;
        };
        if state.test_operation.is_some() {
            drop(state);
            panel.write().error = Some(
                "The last test message may have been sent. Check activity before sending another."
                    .into(),
            );
            return;
        }
        let text = state.test_text.clone();
        drop(state);
        // Randomness is not required for effect identity: stable per-mounted
        // source session + edit generation/time creates a bounded opaque ID.
        let operation_id = format!(
            "test_{}_{}",
            generation,
            crate::platform::clock::now_nanos()
        );
        panel.write().test_operation = Some(operation_id.clone());
        panel.write().test_source = Some(source.clone());
        Some(TestConnectorMessage {
            operation_id,
            connection: ConnectorRevision {
                id: view.definition.id,
                expected_revision: view.definition.revision,
            },
            expected_binding_revision: view.binding.revision,
            destination,
            text,
        })
    } else {
        None
    };
    panel.write().pending = true;
    source.clone().spawn(async move {
        let result = match action {
            Confirm::Bind(view) => endpoint
                .switch_connector(SwitchConnector {
                    bot_id: view.definition.draft.bot_id,
                    expected_binding_revision: view.binding.revision,
                    expected_connection_id: view.binding.connection_id,
                    connection_id: Some(view.definition.id),
                    expected_connection_revision: Some(view.definition.revision),
                })
                .await
                .map(|_| {
                    (
                        "Connection saved."
                            .to_owned(),
                        None,
                    )
                }),
            Confirm::Lifecycle(view, action) => endpoint
                .connector_lifecycle(ConnectorLifecycle {
                    id: view.definition.id,
                    expected_revision: view.definition.revision,
                    action,
                })
                .await
                .map(|_| {
                    (
                        "Saved."
                            .to_owned(),
                        None,
                    )
                }),
            Confirm::Test => match test_request {
                Some(request) => endpoint
                    .test_connector_message(request)
                    .await
                    .map(|view| (view.explanation.clone(), Some(view))),
                None => return,
            },
            Confirm::Select(_) | Confirm::New(_) | Confirm::Resolve(_) => return,
        };
        if !source.runtime_current() {
            return;
        }
        let Ok(mut state) = panel.try_write() else {
            return;
        };
        if state.generation != generation {
            return;
        }
        state.pending = false;
        match result {
            Ok((notice, delivery)) => {
                state.notice = Some(notice);
                if let Some(delivery) = delivery {
                    state.test_delivery = Some(delivery);
                }
            }
            Err(error) => {
                state.error = Some(format!(
                    "{error} Check the saved state and activity before trying again; nothing is resent automatically."
                ))
            }
        }
        drop(state);
        refresh(app, panel);
    });
}
pub(super) fn inspect_test(app: Signal<AppState>, mut panel: Signal<PanelState>) {
    if panel.peek().pending
        || !panel
            .peek()
            .test_source
            .as_ref()
            .is_some_and(crate::features::run_view::Source::runtime_current)
    {
        return;
    }
    let Some(operation_id) = panel.peek().test_operation.clone() else {
        return;
    };
    let source = run_view::capture(app);
    let Ok(endpoint) = source.connection.endpoint.clone() else {
        return;
    };
    panel.write().pending = true;
    source.clone().spawn(async move {
        let result = endpoint
            .connector_delivery(ConnectorDeliveryRequest {
                operation_id: operation_id.clone(),
            })
            .await;
        if !source.runtime_current() {
            return;
        }
        let Ok(mut state) = panel.try_write() else {
            return;
        };
        if state.test_operation.as_ref() != Some(&operation_id) {
            return;
        }
        state.pending = false;
        match result {
            Ok(Some(delivery)) => {
                state.test_delivery = Some(delivery);
            }
            Ok(None) => {
                state.notice = Some("No record of this message was found.".into());
            }
            Err(error) => state.error = Some(error.to_string()),
        }
    });
}
pub(super) fn activity(app: Signal<AppState>, mut panel: Signal<PanelState>, id: String) {
    if panel.peek().pending {
        return;
    }
    let source = run_view::capture(app);
    let Ok(endpoint) = source.connection.endpoint.clone() else {
        return;
    };
    let generation = panel.peek().generation;
    let after = panel.peek().cursor;
    panel.write().pending = true;
    source.clone().spawn(async move {
        let result = endpoint
            .connector_activity(ConnectorActivityRequest {
                id,
                after,
                limit: 50,
            })
            .await;
        if !source.runtime_current() {
            return;
        }
        let Ok(mut state) = panel.try_write() else {
            return;
        };
        if state.generation != generation {
            return;
        }
        state.pending = false;
        match result {
            Ok(page) => {
                state.events.extend(page.items);
                state.cursor = page.next;
                state.has_more = page.has_more;
            }
            Err(error) => state.error = Some(error.to_string()),
        }
    });
}

/// Pause or resume a connection from its row: no editor needed, no confirm.
pub(super) fn lifecycle(
    app: Signal<AppState>,
    mut panel: Signal<PanelState>,
    view: ConnectorView,
    action: LifecycleAction,
) {
    if panel.peek().pending {
        return;
    }
    let source = run_view::capture(app);
    let Ok(endpoint) = source.connection.endpoint.clone() else {
        return;
    };
    panel.write().pending = true;
    source.clone().spawn(async move {
        let result = endpoint
            .connector_lifecycle(ConnectorLifecycle {
                id: view.definition.id,
                expected_revision: view.definition.revision,
                action,
            })
            .await;
        if !source.runtime_current() {
            return;
        }
        let Ok(mut state) = panel.try_write() else {
            return;
        };
        state.pending = false;
        if let Err(error) = result {
            state.error = Some(error.to_string());
        }
        drop(state);
        refresh(app, panel);
    });
}
