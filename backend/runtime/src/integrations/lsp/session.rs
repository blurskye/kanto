use super::places::{self, Files};
use super::{
    positions::Encoding,
    protocol::{Process, ServerBusy, STILL_ANALYZING},
};
use anyhow::{ensure, Context, Result};
use kanto_contracts::{lsp::LspServerConfig, projects::language::*};
use serde_json::{json, Value};
use std::{path::PathBuf, time::Duration};

/// How long a request waits for a server that is still loading before it reports the server as busy.
const READY_WAIT: Duration = Duration::from_secs(6);
/// How long a push-only server gets to publish a report for the current document version.
const DIAGNOSTICS_WAIT: Duration = Duration::from_secs(3);

pub(crate) struct DocumentServer {
    process: Process,
    encoding: Encoding,
    capabilities: Value,
    uri: String,
    root: PathBuf,
    root_uri: String,
    initialized: bool,
    version: i32,
    revision: u64,
    config: LspServerConfig,
}
impl DocumentServer {
    /// Spawn synchronously so the caller installs retirement custody before
    /// initialization's first await, including malformed/stalled initialize.
    pub fn spawn(
        config: &LspServerConfig,
        root: super::ProjectRoot,
        path: &str,
        language: &str,
        revision: u64,
    ) -> Result<Self> {
        ensure!(
            super::selection::compatible(config, language, path)?,
            "Registered LSP language does not match the buffer."
        );
        let root_uri = url::Url::from_directory_path(&root.path)
            .map_err(|_| anyhow::anyhow!("Invalid project URI."))?
            .to_string();
        let uri = url::Url::from_file_path(root.path.join(path))
            .map_err(|_| anyhow::anyhow!("Invalid document URI."))?
            .to_string();
        let project = root.path.clone();
        let process = Process::start(config, root)?;
        Ok(Self {
            process,
            encoding: Encoding::Utf16,
            capabilities: Value::Null,
            uri,
            root: project,
            root_uri,
            initialized: false,
            version: 1,
            revision,
            config: config.clone(),
        })
    }
    pub async fn initialize(&mut self, language: &str, text: &str) -> Result<()> {
        ensure!(!self.initialized, "LSP document already initialized.");
        let result = self.process.request("initialize", json!({
            "processId":std::process::id(),"rootUri":self.root_uri,
            "workspaceFolders":[{"uri":self.root_uri,"name":"Kanto project"}],
            "clientInfo":{"name":"Kanto","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{
                "general":{"positionEncodings":["utf-8","utf-16","utf-32"]},
                "workspace":{"applyEdit":false,"workspaceEdit":{"documentChanges":false},"configuration":true},
                "window":{"workDoneProgress":true},
                "textDocument":{
                    "synchronization":{"dynamicRegistration":false,"didSave":false,"willSave":false},
                    "hover":{"dynamicRegistration":false,"contentFormat":["plaintext","markdown"]},
                    "completion":{"dynamicRegistration":false,"insertTextMode":1,"completionItem":{"snippetSupport":false,"insertReplaceSupport":false}},
                    "documentSymbol":{"dynamicRegistration":false,"hierarchicalDocumentSymbolSupport":true},
                    "formatting":{"dynamicRegistration":false},
                    "definition":{"dynamicRegistration":false,"linkSupport":true},
                    "references":{"dynamicRegistration":false},
                    "rename":{"dynamicRegistration":false,"prepareSupport":false},
                    "diagnostic":{"dynamicRegistration":false,"relatedDocumentSupport":false},
                    "publishDiagnostics":{"versionSupport":true,"relatedInformation":false}
                }
            }
        })).await?;
        let capabilities = result
            .get("capabilities")
            .filter(|v| v.is_object())
            .context("Server did not provide capabilities.")?
            .clone();
        let encoding =
            Encoding::negotiate(capabilities.get("positionEncoding").and_then(Value::as_str))?;
        let sync = &capabilities["textDocumentSync"];
        let change = sync
            .as_u64()
            .or_else(|| sync.get("change").and_then(Value::as_u64));
        ensure!(
            matches!(change, Some(1 | 2)),
            "Server cannot synchronize unsaved buffer changes."
        );
        if sync.is_object() {
            ensure!(
                sync.get("openClose").and_then(Value::as_bool) == Some(true),
                "Server cannot synchronize opened buffers."
            );
        }
        self.process.notify("initialized", json!({})).await?;
        self.process.diagnostics.track(&self.uri, self.version);
        self.process.notify("textDocument/didOpen", json!({"textDocument":{"uri":self.uri,"languageId":language,"version":1,"text":text}})).await?;
        self.encoding = encoding;
        self.capabilities = capabilities;
        self.initialized = true;
        Ok(())
    }
    pub fn matches_config(&self, config: &LspServerConfig) -> bool {
        &self.config == config
    }
    pub fn invalidate_diagnostics(&mut self) {
        self.process.diagnostics.clear();
    }
    /// The document was saved to disk. A server that asks for didSave gets it, with the saved text
    /// when it asks for that. The next request then waits for the check the save starts.
    pub async fn saved(&mut self, text: &str) -> Result<()> {
        let Some(save) = self.capabilities["textDocumentSync"].get("save") else {
            return Ok(());
        };
        let includes_text = match save {
            Value::Bool(true) => false,
            Value::Object(options) => {
                options.get("includeText").and_then(Value::as_bool) == Some(true)
            }
            _ => return Ok(()),
        };
        let mut params = json!({"textDocument":{"uri":self.uri}});
        if includes_text {
            params["text"] = json!(text);
        }
        self.process.notify("textDocument/didSave", params).await?;
        self.process.expect_check();
        Ok(())
    }
    pub async fn stop(&mut self) -> Result<()> {
        self.invalidate_diagnostics();
        self.process.stop().await
    }
    /// `read` loads another project file from disk; the server only has this
    /// document open, so results in other files are placed against disk text.
    /// `allowed` filters location results before those files are read.
    /// One request for the open document. A server still analyzing it gives an unavailable answer, not
    /// an error, so the editor can ask again.
    pub async fn operation(
        &mut self,
        document: &DocumentVersion,
        path: &str,
        text: &str,
        operation: &LanguageOperation,
        read: places::ReadFile<'_>,
        allowed: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<LanguageResult> {
        match self
            .dispatch(document, path, text, operation, read, allowed)
            .await
        {
            Err(error) if error.downcast_ref::<ServerBusy>().is_some() => {
                Ok(LanguageResult::Unavailable {
                    reason: STILL_ANALYZING.into(),
                })
            }
            result => result,
        }
    }
    async fn dispatch(
        &mut self,
        document: &DocumentVersion,
        path: &str,
        text: &str,
        operation: &LanguageOperation,
        read: places::ReadFile<'_>,
        allowed: &(dyn Fn(&str) -> bool + Sync),
    ) -> Result<LanguageResult> {
        ensure!(self.initialized, "LSP document is not initialized.");
        if self.revision != document.revision {
            self.version = self
                .version
                .checked_add(1)
                .context("LSP document version exhausted; reopen session.")?;
            self.process.diagnostics.track(&self.uri, self.version);
            self.process.notify("textDocument/didChange", json!({"textDocument":{"uri":self.uri,"version":self.version},"contentChanges":[{"text":text}]})).await?;
            self.revision = document.revision;
        }
        // A server that is still loading answers with empty results. Wait until it has finished, so an
        // empty answer means no problems or no match, not an unfinished analysis.
        if !self.process.await_ready(READY_WAIT).await? {
            return Ok(LanguageResult::Unavailable {
                reason: STILL_ANALYZING.into(),
            });
        }
        if matches!(operation, LanguageOperation::Diagnostics) {
            return self.diagnostics(text).await;
        }
        let (method, capability, mut params) = match operation {
            LanguageOperation::Hover { offset } => (
                "textDocument/hover",
                "hoverProvider",
                json!({"position":self.encoding.position(text,*offset)?}),
            ),
            LanguageOperation::Completion { offset } => (
                "textDocument/completion",
                "completionProvider",
                json!({"position":self.encoding.position(text,*offset)?}),
            ),
            LanguageOperation::Symbols => (
                "textDocument/documentSymbol",
                "documentSymbolProvider",
                json!({}),
            ),
            LanguageOperation::Formatting {
                tab_size,
                insert_spaces,
            } => {
                ensure!((1..=16).contains(tab_size), "Invalid formatting tab size.");
                (
                    "textDocument/formatting",
                    "documentFormattingProvider",
                    json!({"options":{"tabSize":tab_size,"insertSpaces":insert_spaces}}),
                )
            }
            LanguageOperation::Definitions { offset } => (
                "textDocument/definition",
                "definitionProvider",
                json!({"position":self.encoding.position(text,*offset)?}),
            ),
            LanguageOperation::Locate {
                target: LocateTarget::Definition,
                offset,
            } => (
                "textDocument/definition",
                "definitionProvider",
                json!({"position":self.encoding.position(text,*offset)?}),
            ),
            LanguageOperation::Locate {
                target: LocateTarget::References,
                offset,
            } => (
                "textDocument/references",
                "referencesProvider",
                json!({"position":self.encoding.position(text,*offset)?,"context":{"includeDeclaration":true}}),
            ),
            LanguageOperation::Rename { offset, new_name } => {
                ensure!(
                    !new_name.is_empty()
                        && new_name.len() <= 256
                        && !new_name.chars().any(char::is_control),
                    "Invalid new name."
                );
                (
                    "textDocument/rename",
                    "renameProvider",
                    json!({"position":self.encoding.position(text,*offset)?,"newName":new_name}),
                )
            }
            LanguageOperation::Diagnostics => unreachable!(),
        };
        if !advertised(&self.capabilities[capability]) {
            return Ok(LanguageResult::Unavailable {
                reason: format!("Server does not advertise {capability}."),
            });
        }
        params["textDocument"] = json!({"uri":self.uri});
        let response = self.process.request(method, params).await?;
        match operation {
            LanguageOperation::Hover { .. } => {
                let mut contents = Vec::new();
                if !response.is_null() {
                    hover_contents(&response["contents"], &mut contents)?;
                }
                let range = response
                    .get("range")
                    .map(|range| self.encoding.range(text, range))
                    .transpose()?;
                Ok(LanguageResult::Hover { contents, range })
            }
            LanguageOperation::Completion { .. } => {
                ensure!(
                    response.get("itemDefaults").is_none(),
                    "Completion list defaults are not implemented by this adapter."
                );
                let items = if response.is_null() {
                    &[][..]
                } else if let Some(array) = response.as_array() {
                    array.as_slice()
                } else {
                    response
                        .get("items")
                        .and_then(Value::as_array)
                        .context("Invalid completion result.")?
                        .as_slice()
                };
                ensure!(items.len() <= 512, "Completion result limit exceeded.");
                let mut result = Vec::new();
                for item in items {
                    result.push(super::completion::item(self.encoding, text, item)?);
                }
                Ok(LanguageResult::Completion {
                    items: result,
                    incomplete: response
                        .get("isIncomplete")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                })
            }
            LanguageOperation::Symbols => {
                let mut symbols = Vec::new();
                if !response.is_null() {
                    self.symbols(
                        text,
                        response.as_array().context("Invalid symbols response.")?,
                        0,
                        &mut symbols,
                    )?;
                }
                Ok(LanguageResult::Symbols(symbols))
            }
            LanguageOperation::Formatting { .. } => {
                let edits = if response.is_null() {
                    vec![]
                } else {
                    let array = response
                        .as_array()
                        .context("Invalid formatting response.")?;
                    ensure!(array.len() <= 128, "Formatting edit limit exceeded.");
                    array
                        .iter()
                        .map(|edit| self.edit(text, edit))
                        .collect::<Result<Vec<_>>>()?
                };
                Ok(LanguageResult::EditProposal(vec![BufferEditProposal {
                    document: document.clone(),
                    path: path.into(),
                    edits,
                }]))
            }
            LanguageOperation::Definitions { .. } => {
                super::definitions::parse(self.encoding, document, path, &self.uri, text, &response)
            }
            LanguageOperation::Locate { .. } | LanguageOperation::Rename { .. } => {
                let files = Files {
                    encoding: self.encoding,
                    root: &self.root,
                    path,
                    text,
                    version: self.version,
                    read,
                };
                if matches!(operation, LanguageOperation::Rename { .. }) {
                    super::rename::parse(&files, &response, allowed)
                } else {
                    places::parse(&files, &response, allowed)
                }
            }
            LanguageOperation::Diagnostics => unreachable!(),
        }
    }
    async fn diagnostics(&mut self, text: &str) -> Result<LanguageResult> {
        let pulled = if advertised(&self.capabilities["diagnosticProvider"]) {
            let mut params = json!({"textDocument":{"uri":self.uri}});
            if let Some(identifier) = self.capabilities["diagnosticProvider"].get("identifier") {
                ensure!(
                    identifier.is_string(),
                    "Invalid diagnostic provider identifier."
                );
                params["identifier"] = identifier.clone();
            }
            // No previousResultId: require a full response for this exact
            // request revision, not an unchanged report from an older buffer.
            let response = self
                .process
                .request("textDocument/diagnostic", params)
                .await?;
            ensure!(
                response.get("kind").and_then(Value::as_str) == Some("full"),
                "Expected full revision-bound diagnostic report."
            );
            if response.get("relatedDocuments").is_some_and(|value| {
                !value.is_null() && value.as_object().is_none_or(|items| !items.is_empty())
            }) {
                return Ok(LanguageResult::Unavailable {
                    reason:
                        "Related-document diagnostics are not revision-grounded by this adapter."
                            .into(),
                });
            }
            Some(super::diagnostics::parse(
                self.encoding,
                text,
                &response["items"],
            )?)
        } else {
            None
        };
        // A pull with items is the report. Some servers answer a pull with nothing and publish
        // their errors as a notification instead (rust-analyzer does for some), so an empty pull,
        // or no pull at all, takes the report pushed for this exact version. A pull server does not
        // wait for that push: a clean file never gets one, and waiting would hold up every request.
        let items = match pulled {
            Some(items) if !items.is_empty() => items,
            pulled => {
                let wait = if pulled.is_some() {
                    Duration::ZERO
                } else {
                    DIAGNOSTICS_WAIT
                };
                // LSP has no server push-diagnostics capability bit. Only an actual versioned
                // publication establishes push support; absence or an unversioned publication is
                // unavailable, never a fabricated empty success.
                match self.process.published_diagnostics(wait).await? {
                    Some(super::diagnostics::LanguagePush::Report(items)) => {
                        super::diagnostics::parse(self.encoding, text, &items)?
                    }
                    Some(super::diagnostics::LanguagePush::Unversioned) if pulled.is_none() => {
                        return Ok(LanguageResult::Unavailable {
                            reason: "Server publishes unversioned diagnostics; exact buffer revision cannot be established.".into(),
                        });
                    }
                    None if pulled.is_none() => {
                        return Ok(LanguageResult::Unavailable {
                            reason: "The language server has not published diagnostics for this version yet.".into(),
                        });
                    }
                    _ => pulled.unwrap_or_default(),
                }
            }
        };
        Ok(LanguageResult::Diagnostics {
            items,
            incomplete: false,
        })
    }
    fn edit(&self, text: &str, edit: &Value) -> Result<TextEdit> {
        Ok(TextEdit {
            range: self.encoding.range(text, &edit["range"])?,
            text: string(edit, "newText")?,
        })
    }
    fn symbols(
        &self,
        text: &str,
        values: &[Value],
        depth: usize,
        output: &mut Vec<DocumentSymbol>,
    ) -> Result<()> {
        ensure!(depth <= 32, "Symbol nesting limit exceeded.");
        for value in values {
            ensure!(output.len() < 1024, "Symbol result limit exceeded.");
            // SymbolInformation is only accepted for this exact document URI.
            let range = if let Some(location) = value.get("location") {
                ensure!(
                    location.get("uri").and_then(Value::as_str) == Some(self.uri.as_str()),
                    "Symbol location is outside the opened document."
                );
                &location["range"]
            } else {
                &value["range"]
            };
            output.push(DocumentSymbol {
                name: string(value, "name")?,
                kind: value
                    .get("kind")
                    .and_then(Value::as_u64)
                    .filter(|k| *k <= u32::MAX as u64)
                    .context("Invalid symbol kind.")? as u32,
                range: self.encoding.range(text, range)?,
            });
            if let Some(children) = value.get("children") {
                self.symbols(
                    text,
                    children.as_array().context("Invalid symbol children.")?,
                    depth + 1,
                    output,
                )?;
            }
        }
        Ok(())
    }
}
fn advertised(value: &Value) -> bool {
    value.as_bool() == Some(true) || value.is_object()
}
pub(super) fn string(value: &Value, key: &str) -> Result<String> {
    let text = value
        .get(key)
        .and_then(Value::as_str)
        .context("Missing language result text.")?;
    ensure!(
        text.len() <= 256 * 1024,
        "Language result text exceeds limit."
    );
    Ok(text.into())
}
pub(super) fn optional_string(value: &Value, key: &str) -> Result<Option<String>> {
    value
        .get(key)
        .filter(|v| !v.is_null())
        .map(|_| string(value, key))
        .transpose()
}
fn hover_contents(value: &Value, result: &mut Vec<String>) -> Result<()> {
    if let Some(values) = value.as_array() {
        ensure!(
            values.len() <= 64 && !values.iter().any(Value::is_array),
            "Invalid hover contents."
        );
        for value in values {
            hover_contents(value, result)?;
        }
    } else {
        let text = value
            .as_str()
            .or_else(|| value.get("value").and_then(Value::as_str))
            .context("Invalid hover content.")?;
        ensure!(text.len() <= 256 * 1024, "Hover text exceeds limit.");
        result.push(text.into());
    }
    Ok(())
}
