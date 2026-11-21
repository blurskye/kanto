//! Explicit bot switching and one-shot test messages. Unknown sends are inspected, never retried.

use super::*;

impl ConnectorsPage {
    pub(super) fn use_for_bot(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.editor.as_ref().is_none_or(|editor| editor.dirty(cx)) {
            return;
        }
        let Some(index) = self.selected_index() else {
            return;
        };
        if !self.confirming_switch {
            self.confirming_switch = true;
            cx.notify();
            return;
        }
        let view = &self.connectors[index];
        let request = SwitchConnector {
            bot_id: view.definition.draft.bot_id.clone(),
            expected_binding_revision: view.binding.revision,
            expected_connection_id: view.binding.connection_id.clone(),
            connection_id: Some(view.definition.id.clone()),
            expected_connection_revision: Some(view.definition.revision),
        };
        let connection = self.session.connection.clone();
        self.busy = true;
        run(
            cx,
            async move {
                connection
                    .switch_connector(request)
                    .await
                    .map_err(change_failure)
            },
            |page, result, cx| {
                page.busy = false;
                page.confirming_switch = false;
                match result {
                    Ok(_) => page.reload(cx),
                    Err(error) => {
                        page.message = Some(format!("Couldn't switch the connection: {error}"))
                    }
                }
                cx.notify();
            },
        );
    }

    fn test_request(&self, cx: &App) -> Option<TestConnectorMessage> {
        let editor = self.editor.as_ref()?;
        let index = self.selected_index()?;
        let view = &self.connectors[index];
        if editor.dirty(cx)
            || editor.test_operation.is_some()
            || view.status != ConnectorStatus::Connected
            || editor.test_text.read(cx).text().trim().is_empty()
        {
            return None;
        }
        Some(TestConnectorMessage {
            operation_id: editor::operation_id(),
            connection: ConnectorRevision {
                id: view.definition.id.clone(),
                expected_revision: view.definition.revision,
            },
            expected_binding_revision: view.binding.revision,
            destination: view
                .definition
                .draft
                .access
                .destinations
                .get(editor.test_destination)?
                .clone(),
            text: editor.test_text.read(cx).text().into(),
        })
    }

    fn send_test(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(request) = self.test_request(cx) else {
            return;
        };
        if !self.confirming_test {
            self.confirming_test = true;
            cx.notify();
            return;
        }
        if let Some(editor) = &mut self.editor {
            editor.test_operation = Some(request.operation_id.clone());
        }
        self.confirming_test = false;
        self.busy = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .test_connector_message(request)
                    .await
                    .map_err(change_failure)
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                Ok(delivery) => if let Some(editor) = &mut page.editor { editor.test_delivery = Some(delivery); },
                Err(error) => page.message = Some(format!("{error}. Check status before sending another message; nothing is resent automatically.")),
            }
                cx.notify();
            },
        );
    }

    fn inspect_test(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(operation_id) = self
            .editor
            .as_ref()
            .and_then(|editor| editor.test_operation.clone())
        else {
            return;
        };
        self.busy = true;
        let connection = self.session.connection.clone();
        run(
            cx,
            async move {
                connection
                    .connector_delivery(ConnectorDeliveryRequest { operation_id })
                    .await
                    .map_err(change_failure)
            },
            |page, result, cx| {
                page.busy = false;
                match result {
                Ok(Some(delivery)) => if let Some(editor) = &mut page.editor { editor.test_delivery = Some(delivery); },
                Ok(None) => page.message = Some("No record of this message was found. Check activity before sending another.".into()),
                Err(error) => page.message = Some(format!("Couldn't check the message: {error}")),
            }
                cx.notify();
            },
        );
    }

    pub(super) fn test_form(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let editor = self.editor.as_ref().unwrap();
        let Some(index) = self.selected_index() else {
            return card(theme).child(empty("Save the connection first", theme));
        };
        let view = &self.connectors[index];
        if view.definition.draft.access.destinations.is_empty() {
            return card(theme).child(empty("Add a chat first", theme));
        }
        let mut destinations = div().flex().flex_wrap().gap(px(6.));
        for (index, destination) in view.definition.draft.access.destinations.iter().enumerate() {
            let label = format!(
                "{}{}",
                destination.conversation_id,
                destination
                    .thread_id
                    .as_ref()
                    .map(|thread| format!(" / {thread}"))
                    .unwrap_or_default()
            );
            destinations = destinations.child(
                segment(
                    ("connector-test-destination", index),
                    &label,
                    editor.test_destination == index,
                    theme,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if this.busy {
                        return;
                    }
                    this.confirming_test = false;
                    if let Some(editor) = &mut this.editor {
                        editor.test_destination = index;
                    }
                    cx.notify();
                })),
            );
        }
        let mut form = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(labelled("Send to", destinations, theme))
            .child(note("Message", theme))
            .child(tall_box(editor.test_text.clone(), theme));
        if let Some(delivery) = &editor.test_delivery {
            form = form.child(note(delivery.explanation.clone(), theme));
        }
        if editor.test_operation.is_some() {
            form = form.child(
                outline_button("connector-test-status", "Check status", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.inspect_test(cx))),
            );
            if editor.test_delivery.as_ref().is_some_and(|delivery| {
                matches!(
                    delivery.state,
                    DeliveryState::Sent | DeliveryState::Rejected | DeliveryState::Blocked
                )
            }) {
                form = form.child(
                    outline_button("connector-test-another", "New message", theme).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            if this.busy {
                                return;
                            }
                            if let Some(editor) = &mut this.editor {
                                editor.test_operation = None;
                                editor.test_delivery = None;
                                editor
                                    .test_text
                                    .update(cx, |input, cx| input.set_text("", cx));
                            }
                            cx.notify();
                        }),
                    ),
                );
            }
        } else {
            let ready = !self.busy && self.test_request(cx).is_some();
            form = form.child(
                outline_button(
                    "connector-test-send",
                    if self.confirming_test {
                        "Confirm send"
                    } else {
                        "Send"
                    },
                    theme,
                )
                .when(!ready, |style| style.opacity(0.45))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send_test(cx))),
            );
            if self.confirming_test {
                form = form.child(note(
                    "Send a test message? Posts your text to the selected chat.",
                    theme,
                ));
            }
            if editor.dirty(cx) {
                form = form.child(note(
                    "Save your edits before sending a test message.",
                    theme,
                ));
            } else if view.status != ConnectorStatus::Connected {
                form = form.child(note("Connect before sending a test message.", theme));
            }
        }
        form
    }
}
