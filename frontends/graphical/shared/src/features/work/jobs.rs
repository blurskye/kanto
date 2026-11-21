//! Chat-owned command status; this view never owns the command lifetime.
use crate::{
    models::AppState,
    primitives::controls::{Button, Div},
};
use dioxus::prelude::*;
use kanto_client::connection::{ClientError, RuntimeConnection};

#[component]
pub(crate) fn BackgroundCommands(app: Signal<AppState>) -> Element {
    let mut refresh = use_signal(|| 0u64);
    let mut stopping = use_signal(|| None::<String>);
    let mut notice = use_signal(|| None::<String>);
    let view = use_memo(move || {
        let state = app.read();
        (
            state.chat.selected_chat,
            state.chat.attachment_epoch,
            state.projects.selected_id.clone(),
            state.auth.selection_epoch.clone(),
            state.runtime.selection_epoch.clone(),
            state.auth.binding.clone(),
        )
    });
    let jobs = use_resource(move || {
        let identity = view();
        let _ = refresh();
        let source = crate::features::run_view::capture(app);
        async move {
            let result = if source.chat_id <= 0 {
                Ok(Vec::new())
            } else {
                match &source.connection.endpoint {
                    Ok(endpoint) => endpoint.background_jobs(source.chat_id).await,
                    Err(error) => Err(error.clone()),
                }
            };
            (
                identity,
                if source.current() {
                    result
                } else {
                    Err(ClientError::StaleContext)
                },
            )
        }
    });
    use_future(move || async move {
        loop {
            futures_timer::Delay::new(std::time::Duration::from_secs(2)).await;
            if view.peek().0 > 0 {
                refresh += 1;
            }
        }
    });
    let running = jobs()
        .filter(|(identity, _)| identity == &view())
        .and_then(|(_, result)| result.ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|job| job.status == "running")
        .collect::<Vec<_>>();
    rsx! {
        if !running.is_empty() {
            Div { class: "shrink-0 border-b border-kanto-border px-4 py-2 text-xs", aria_label: "Background commands",
                details {
                    summary { class: "cursor-pointer text-kanto-secondary", "Background commands ({running.len()})" }
                    for job in running {
                        {
                            let source = crate::features::run_view::capture(app);
                            let id = job.id.clone();
                            rsx! {
                                Div { key: "{job.id}", class: "flex items-center gap-2",
                                    span { class: "min-w-0 flex-1 truncate", title: "{job.command}", "{job.command}" }
                                    Button { class: "min-h-11 px-2 text-kanto-danger", disabled: stopping().as_ref() == Some(&id),
                                        onclick: move |_| {
                                            if !source.current() { return; }
                                            let source = source.clone(); let id = id.clone();
                                            stopping.set(Some(id.clone())); notice.set(None);
                                            spawn(async move {
                                                let result = match &source.connection.endpoint {
                                                    Ok(endpoint) => endpoint.stop_background_job(source.chat_id, &id).await,
                                                    Err(error) => Err(error.clone()),
                                                };
                                                if source.current() {
                                                    stopping.set(None);
                                                    if let Err(error) = result { notice.set(Some(format!("Stop failed: {error}"))); }
                                                    refresh += 1;
                                                }
                                            });
                                        }, "Stop" }
                                }
                            }
                        }
                    }
                }
                if let Some(message) = notice() { p { role: "alert", class: "text-kanto-danger", "{message}" } }
            }
        }
    }
}
