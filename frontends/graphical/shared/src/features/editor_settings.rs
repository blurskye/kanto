//! Saved machine editor/shell choices. Opening Settings never launches anything.
mod desktop;
mod phone;
use crate::{
    features::run_view,
    models::AppState,
    primitives::controls::{Button, Div, Input, Textarea},
};
use dioxus::prelude::*;
use kanto_client::configuration::ConfigurationConnection;
use kanto_client::projects::language::LanguageConnection;
use kanto_contracts::configuration::{
    Configuration, EditorCommand, EditorPreferences, LanguageServerChoice,
};
use kanto_contracts::lsp::{KnownLspServer, LspServerConfig};
use kanto_contracts::projects::language::TrustedServerView;
use std::collections::BTreeMap;

#[derive(Clone)]
struct Draft {
    base: Configuration,
    value: EditorPreferences,
    edit: u64,
    operation: u64,
    composing: bool,
    pending: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Capture {
    revision: i64,
    edit: u64,
    operation: u64,
}
#[derive(Clone)]
struct Reviewed {
    saved: Configuration,
    capture: Capture,
}
impl Draft {
    fn new(base: Configuration) -> Self {
        Self {
            value: base.preferences.editor.clone(),
            base,
            edit: 0,
            operation: 0,
            composing: false,
            pending: false,
        }
    }
    fn edited(&mut self) {
        self.edit = self
            .edit
            .checked_add(1)
            .expect("editor Settings generation exhausted");
    }
    fn capture(&self) -> Capture {
        Capture {
            revision: self.base.revision,
            edit: self.edit,
            operation: self.operation,
        }
    }
    fn matches(&self, capture: Capture) -> bool {
        !self.composing && self.capture() == capture
    }
    fn advance(&mut self) {
        self.operation = self
            .operation
            .checked_add(1)
            .expect("editor operation generation exhausted");
    }
    fn can_review(&self, reviewed: &Reviewed) -> bool {
        self.matches(reviewed.capture)
            && reviewed.saved.revision >= self.base.revision
            && (!self.pending || reviewed.saved.revision > self.base.revision)
    }
    fn request(&self) -> Option<Configuration> {
        if self.composing
            || self.pending
            || !self.value.valid()
            || self.value == self.base.preferences.editor
        {
            return None;
        }
        let mut next = self.base.clone();
        next.preferences.editor = self.value.clone();
        Some(next)
    }
    fn ack(&mut self, saved: Configuration, edit: u64, form: bool) {
        self.pending = false;
        self.advance();
        if form && self.edit == edit && !self.composing {
            self.value = saved.preferences.editor.clone();
        }
        // The immediate Vim switch is independent of the larger command form.
        if !form {
            self.value.vim_mode = saved.preferences.editor.vim_mode;
        }
        self.base = saved;
    }
}
#[component]
pub(crate) fn EditorSettingsPanel(
    mut app: Signal<AppState>,
    #[props(default)] compact: bool,
) -> Element {
    let source =
        use_hook(move || super::settings_services::RequestOwner::runtime(run_view::capture(app)));
    let mut draft = use_signal(|| None::<Draft>);
    let mut error = use_signal(|| None::<String>);
    let mut reviewed = use_signal(|| None::<Reviewed>);
    let mut retry = use_signal(|| 0u64);
    let mut review_generation = use_signal(|| 0u64);
    let load_source = source.clone();
    use_effect(move || {
        let read = retry();
        if draft.peek().is_some() {
            return;
        }
        let source = load_source.clone();
        spawn(async move {
            let result = async {
                source.revalidate().await?;
                if retry() != read || draft.peek().is_some() {
                    return Err(kanto_client::connection::ClientError::StaleContext);
                }
                source.endpoint()?.load_configuration().await
            }
            .await;
            if source.revalidate().await.is_err()
                || !source.current()
                || retry() != read
                || draft.peek().is_some()
            {
                return;
            }
            match result {
                Ok(value) => draft.set(Some(Draft::new(value))),
                Err(_) => error.set(Some("Editor settings could not be loaded.".into())),
            }
        });
    });
    let page_source = source.clone();
    let on_save =
        use_callback(move |vim: Option<bool>| save(app, draft, error, page_source.clone(), vim));
    let Some(value) = draft() else {
        return rsx! { if let Some(message) = error() { p { role: "alert", "{message}" } Button { onclick: move |_| retry += 1, "Retry" } } };
    };
    let current = source.current();
    let switch_source = source.clone();
    let save_source = source.clone();
    let review_source = source.clone();
    let dirty = value.value != value.base.preferences.editor;
    let vim = value.base.preferences.editor.vim_mode;
    let actions = rsx! {
        Div { class: "flex gap-2",
            Button { class: "kanto-button", disabled: value.pending || value.composing || !dirty, onclick: move |_| draft.with_mut(|d| if let Some(d) = d { d.value = d.base.preferences.editor.clone(); d.edited(); }), "Discard changes" }
            Button { class: "kanto-button", disabled: !current || draft.peek().as_ref().and_then(Draft::request).is_none(), onclick: move |_| save(app, draft, error, save_source.clone(), None), if value.pending { "Saving…" } else if compact { "Save" } else { "Save editor settings" } }
            Button { class: "kanto-button", disabled: !current || value.composing, onclick: move |_| {
                let Some(capture) = draft.peek().as_ref().map(Draft::capture) else { return; };
                let source = review_source.clone(); review_generation += 1; let review = review_generation();
                spawn(async move { let result = async { source.revalidate().await?;
                    if review_generation() != review || !draft.peek().as_ref().is_some_and(|d| d.matches(capture)) { return Err(kanto_client::connection::ClientError::StaleContext); }
                    source.endpoint()?.load_configuration().await }.await;
                    if source.revalidate().await.is_err() || !source.current() || review_generation() != review || !draft.peek().as_ref().is_some_and(|d| d.matches(capture)) { return; }
                    match result { Ok(saved) if saved.revision >= capture.revision && app.peek().configuration.as_ref().is_none_or(|known| known.revision <= saved.revision) => reviewed.set(Some(Reviewed { saved, capture })),
                        Ok(_) => error.set(Some("Older saved settings were returned. Your edits were kept.".into())), Err(_) => error.set(Some("Could not read the current saved settings.".into())) }
                });
            }, "Review saved version" }
        }
        if let Some(comparison) = reviewed() {
            p { "Saved version {comparison.saved.revision}. Compare before keeping your edits." }
            pre { class: "whitespace-pre-wrap", {serde_json::to_string_pretty(&comparison.saved.preferences.editor).unwrap_or_else(|_| "Saved editor preview unavailable.".into())} }
            if value.pending && comparison.saved.revision <= value.base.revision { p { role: "status", "Still checking whether it saved. Your edits were kept." } }
            Button { disabled: !current || !value.can_review(&comparison), onclick: { let source = source.clone(); move |_| {
                let source = source.clone(); let comparison = comparison.clone();
                spawn(async move {
                    if source.revalidate().await.is_err() || !source.current() || app.peek().configuration.as_ref().is_some_and(|c| c.revision > comparison.saved.revision) { return; }
                    let applied = draft.with_mut(|d| { let Some(d) = d else { return false; };
                        if !d.can_review(&comparison) { return false; }
                        d.base = comparison.saved.clone(); d.pending = false; d.advance(); d.edited(); true });
                    if applied { app.write().configuration = Some(comparison.saved); reviewed.set(None); error.set(None); }
                });
            } }, "Keep my edits on this version" }
        }
    };
    if compact {
        return rsx! { phone::PhoneEditorSettings { app, draft, error, current,
            on_vim: move |_| save(app, draft, error, switch_source.clone(), Some(!vim)),
            {actions}
        } };
    }
    let show_actions = dirty || value.pending || error().is_some() || reviewed().is_some();
    rsx! { desktop::EditorPage { app, draft, error, current, on_save, actions, show_actions } }
}
/// Signals the language servers block reads and writes. Each one is a handle, so they travel together.
#[derive(Clone, Copy)]
struct TrustSignals {
    app: Signal<AppState>,
    draft: Signal<Option<Draft>>,
    error: Signal<Option<String>>,
    trusted: Signal<Vec<TrustedServerView>>,
    status: Signal<Option<String>>,
    busy: Signal<bool>,
}

/// The language servers on this computer. The daemon lists the servers it knows and the path each is
/// installed at on its own machine, so this block never searches its own PATH. A server found there
/// gets one button, as in the desktop app: it is registered at that path, its language row uses it
/// with errors on, and the settings are saved.
#[component]
fn LanguageServerTrust(
    app: Signal<AppState>,
    draft: Signal<Option<Draft>>,
    error: Signal<Option<String>>,
) -> Element {
    let source =
        use_hook(move || super::settings_services::RequestOwner::runtime(run_view::capture(app)));
    let trusted = use_signal(Vec::<TrustedServerView>::new);
    let mut found = use_signal(Vec::<KnownLspServer>::new);
    let status = use_signal(|| None::<String>);
    let busy = use_signal(|| false);
    let signals = TrustSignals {
        app,
        draft,
        error,
        trusted,
        status,
        busy,
    };
    let load_source = source.clone();
    use_effect(move || {
        let source = load_source.clone();
        spawn(async move {
            let listed = async {
                source.revalidate().await?;
                let endpoint = source.endpoint()?;
                let servers = endpoint.trusted_language_servers().await?;
                let known = endpoint.known_language_servers().await?;
                Ok::<_, kanto_client::connection::ClientError>((servers, known))
            }
            .await;
            if let Ok((servers, known)) = listed {
                let mut trusted = signals.trusted;
                trusted.set(servers);
                found.set(known);
            }
        });
    });
    let current = source.current();
    let servers: Vec<(KnownLspServer, bool, String)> = found()
        .into_iter()
        .map(|server| {
            let registered = trusted().iter().any(|view| view.id == server.id);
            let label = language_label(&server.language_id);
            (server, registered, label)
        })
        .collect();
    rsx! {
        h3 { "Language servers" }
        p { class: "settings-release-help", "Kanto runs a language server only after you set it up here. A server must be installed on the computer Kanto runs on." }
        if let Some(message) = status() { p { role: "status", "{message}" } }
        if servers.is_empty() { p { class: "settings-release-help", "No language servers were found on this computer." } }
        for (server, registered, label) in servers {
            Div { key: "{server.id}", class: "grid gap-2",
                if registered {
                    p { "{server.id} is set up for {label}." }
                } else if server.path.is_some() {
                    p { "{server.id} found" }
                    Button { class: "kanto-button", r#type: "button", disabled: !current || busy(),
                        onclick: { let source = source.clone(); let server = server.clone(); move |_| set_up(signals, source.clone(), server.clone()) },
                        "Use for {label}" }
                } else {
                    p { class: "settings-release-help", "{server.command} isn't installed where Kanto runs." }
                }
            }
        }
    }
}

/// Registers a found server at the path the daemon found it at. Then its language row uses it with
/// errors on, and the settings are saved.
fn set_up(
    signals: TrustSignals,
    source: super::settings_services::RequestOwner,
    server: KnownLspServer,
) {
    let Some(path) = server.path.clone() else {
        return;
    };
    let config = LspServerConfig {
        id: server.id.clone(),
        language_id: server.language_id.clone(),
        command: path,
        args: server.args.clone(),
        env: BTreeMap::new(),
        file_extensions: server.file_extensions.clone(),
        working_dir: None,
    };
    let TrustSignals {
        app,
        mut draft,
        error,
        mut trusted,
        mut status,
        mut busy,
    } = signals;
    busy.set(true);
    status.set(None);
    let save_source = source.clone();
    spawn(async move {
        let result = async {
            source.revalidate().await?;
            let endpoint = source.endpoint()?;
            endpoint.register_language_server(config).await?;
            endpoint.trusted_language_servers().await
        }
        .await;
        busy.set(false);
        let name = server.id.clone();
        match result {
            Ok(servers) => {
                trusted.set(servers);
                let adopted = draft.with_mut(|d| adopt_server(d, &server.language_id, &server.id));
                if adopted {
                    save(app, draft, error, save_source, None);
                    status.set(Some(format!(
                        "{name} is set up. Open a file in its language to use it."
                    )));
                } else {
                    status.set(Some(format!(
                        "{name} is set up. Add a language row to use it."
                    )));
                }
            }
            Err(_) => status.set(Some(format!(
                "Couldn't set up {name}. Check that it is installed, then try again."
            ))),
        }
    });
}

/// Sets the row for `language` to use `server_id` with errors on. The row is added when there is none.
/// False when the settings are not loaded or the form already holds as many rows as it allows.
fn adopt_server(draft: &mut Option<Draft>, language: &str, server_id: &str) -> bool {
    let Some(draft) = draft.as_mut() else {
        return false;
    };
    let index = match draft
        .value
        .language_servers
        .iter()
        .position(|row| row.language == language)
    {
        Some(index) => index,
        None => {
            if draft.value.language_servers.len() >= 32 {
                return false;
            }
            draft.value.language_servers.push(LanguageServerChoice {
                language: language.to_owned(),
                server_id: None,
                formatting: true,
                diagnostics: true,
            });
            draft.value.language_servers.len() - 1
        }
    };
    let row = &mut draft.value.language_servers[index];
    row.server_id = Some(server_id.to_owned());
    row.diagnostics = true;
    draft.edited();
    true
}

/// The name a language is shown with, such as Rust for rust.
fn language_label(language_id: &str) -> String {
    let mut chars = language_id.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn save(
    mut app: Signal<AppState>,
    mut draft: Signal<Option<Draft>>,
    mut error: Signal<Option<String>>,
    source: super::settings_services::RequestOwner,
    vim: Option<bool>,
) {
    let Some(current) = draft() else {
        return;
    };
    if current.pending || current.composing || !source.current() {
        return;
    }
    let (mut request, form) = if vim.is_some() {
        (current.base.clone(), false)
    } else {
        let Some(value) = current.request() else {
            return;
        };
        (value, true)
    };
    if let Some(vim) = vim {
        request.preferences.editor.vim_mode = vim;
    }
    let edit = current.edit;
    let expected_revision = current.base.revision;
    let Some(capture) = draft.with_mut(|d| {
        d.as_mut().map(|d| {
            d.advance();
            d.pending = true;
            d.capture()
        })
    }) else {
        return;
    };
    spawn(async move {
        let unchanged = || {
            draft
                .peek()
                .as_ref()
                .is_some_and(|d| d.pending && d.matches(capture))
        };
        if source.revalidate().await.is_err() || !source.current() || !unchanged() {
            // Nothing was sent: release this save even if edits followed it.
            draft.with_mut(|d| {
                if let Some(d) = d {
                    if d.pending && d.operation == capture.operation {
                        d.pending = false;
                    }
                }
            });
            return;
        }
        let result = match source.endpoint() {
            Ok(e) => e.save_configuration(request).await,
            Err(e) => Err(e),
        };
        if source.revalidate().await.is_err() || !source.current() || !unchanged() {
            return;
        }
        match result {
            Ok(saved) => {
                if Some(saved.revision) != expected_revision.checked_add(1)
                    || app
                        .peek()
                        .configuration
                        .as_ref()
                        .is_some_and(|c| c.revision > saved.revision)
                {
                    error.set(Some("The settings changed. Your edits were kept; check them before saving again.".into()));
                    return;
                }
                {
                    // The live preferences carry the editor slice too; without this,
                    // the saved and live copies disagree and block switching machines.
                    let mut app = app.write();
                    app.preferences.editor = saved.preferences.editor.clone();
                    app.configuration = Some(saved.clone());
                }
                draft.with_mut(|d| {
                    if let Some(d) = d {
                        d.ack(saved, edit, form);
                    }
                });
                error.set(None);
            }
            Err(failure) => {
                if super::settings_services::write_settled::<Configuration>(&Err(failure)) {
                    draft.with_mut(|d| {
                        if let Some(d) = d {
                            if d.matches(capture) {
                                d.pending = false;
                                d.advance();
                            }
                        }
                    });
                }
                error.set(Some(
                    "Couldn't confirm the save. Review the saved settings before saving again."
                        .into(),
                ));
            }
        }
    });
}
#[cfg(all(
    test,
    target_os = "linux",
    not(target_arch = "wasm32"),
    any(
        feature = "server",
        not(any(
            feature = "desktop-client",
            feature = "webview",
            feature = "device-store"
        ))
    )
))]
mod paired_tests;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn code_tools_start_off_and_save_with_the_form() {
        let mut draft = Draft::new(Configuration {
            revision: 1,
            ..Default::default()
        });
        assert!(!draft.value.code_tools && draft.request().is_none());
        draft.value.code_tools = true;
        draft.edited();
        assert!(draft.request().unwrap().preferences.editor.code_tools);
    }
    #[test]
    fn format_after_edits_starts_off_and_saves_with_the_form() {
        let mut draft = Draft::new(Configuration {
            revision: 1,
            ..Default::default()
        });
        assert!(!draft.value.format_after_edits && draft.request().is_none());
        draft.value.format_after_edits = true;
        draft.edited();
        assert!(
            draft
                .request()
                .unwrap()
                .preferences
                .editor
                .format_after_edits
        );
    }
    #[test]
    fn plain_default_immediate_vim_and_form_ack_preserve_newer_input() {
        let mut base = Configuration {
            revision: 1,
            ..Default::default()
        };
        base.preferences.custom_instructions = " exact\r\n".into();
        let mut draft = Draft::new(base.clone());
        assert!(!draft.value.vim_mode);
        draft.value.external_editor = Some(EditorCommand {
            executable: "code".into(),
            arguments: vec!["--wait".into()],
        });
        draft.edited();
        base.preferences.editor.vim_mode = true;
        base.revision += 1;
        draft.ack(base, draft.edit, false);
        assert_eq!(
            draft.value.external_editor.as_ref().unwrap().executable,
            "code"
        );
        let mut saved = draft.request().unwrap();
        saved.revision += 1;
        let edit = draft.edit;
        draft
            .value
            .external_editor
            .as_mut()
            .unwrap()
            .arguments
            .push("newer".into());
        draft.edited();
        draft.composing = true;
        draft.ack(saved, edit, true);
        assert_eq!(
            draft
                .value
                .external_editor
                .unwrap()
                .arguments
                .last()
                .unwrap(),
            "newer"
        );
        assert_eq!(draft.base.preferences.custom_instructions, " exact\r\n");
    }
}
