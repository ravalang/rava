//! Bounded stdio LSP transport. Analysis is serialized; input remains cancellable.
#![forbid(unsafe_code)]
mod project_scope;
mod protocol_error;
pub mod transport;
use protocol_error::{Problem, RequestError};
use rava_source::diagnostic::Reason;
use rava_tooling::failure::WorkspaceError;
use rava_tooling::workspace::{Position, ToolingWorkspace};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufRead, Write},
    sync::{Arc, Mutex, mpsc},
};
pub use transport::{read_frame, write_message};

pub const MAX_MESSAGE: usize = 16 * 1024 * 1024;
const MAX_HEADER: usize = 8192;

#[derive(Default)]
pub struct Server {
    pub workspace: ToolingWorkspace,
    initialized: bool,
    shutdown: bool,
    published: BTreeSet<String>,
    inlay_hints: bool,
    /// What the editor declared it supports: snippet completions, definition
    /// links and Markdown hover.
    snippets: bool,
    definition_links: bool,
    markdown_hover: bool,
}
impl Server {
    fn notifications(&mut self) -> Vec<Value> {
        let open = self
            .workspace
            .documents()
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        let mut diagnostics = BTreeMap::new();
        let mut analyzed = BTreeSet::new();
        for uri in open {
            if analyzed.contains(&uri) {
                continue;
            }
            match self.workspace.analyze(&uri) {
                Ok(analysis) => {
                    analyzed.extend(analysis.sources.keys().cloned());
                    diagnostics.extend(analysis.diagnostics.clone());
                    for (uri, metadata) in
                        rava_tooling::metadata::editor::diagnostics(&analysis, &uri)
                    {
                        diagnostics
                            .entry(uri)
                            .or_insert_with(Vec::new)
                            .extend(metadata);
                    }
                }
                Err(error) => {
                    diagnostics.extend(error.lsp_diagnostics(&uri));
                }
            }
        }
        for uri in &self.published {
            diagnostics.entry(uri.clone()).or_default();
        }
        self.published = diagnostics
            .iter()
            .filter(|(_, d)| !d.is_empty())
            .map(|(u, _)| u.clone())
            .collect();
        diagnostics
            .into_iter()
            .map(|(uri, diagnostics)| {
                let mut params = json!({"uri":uri,"diagnostics":diagnostics});
                if let Some(document) = self.workspace.documents().get(&uri) {
                    params["version"] = json!(document.version);
                }
                json!({"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":params})
            })
            .collect()
    }
    fn request(&mut self, method: &str, params: &Value) -> Result<Value, RequestError> {
        if method == "initialize" {
            if self.initialized {
                return Err(RequestError::new(Problem::AlreadyInitialized, method));
            }
            project_scope::initialize(&mut self.workspace, params)?;
            self.initialized = true;
            self.inlay_hints = params["initializationOptions"]["inlayHints"]
                .as_bool()
                .unwrap_or(false);
            let text = &params["capabilities"]["textDocument"];
            self.snippets = text["completion"]["completionItem"]["snippetSupport"]
                .as_bool()
                .unwrap_or(false);
            self.definition_links = text["definition"]["linkSupport"].as_bool().unwrap_or(false);
            self.markdown_hover = text["hover"]["contentFormat"]
                .as_array()
                .is_some_and(|formats| formats.iter().any(|f| f == "markdown"));
            return Ok(json!({"capabilities":{
                "workspace":{"workspaceFolders":{"supported":true,"changeNotifications":true}},
                "positionEncoding":"utf-16","textDocumentSync":{"openClose":true,"change":1},
                "hoverProvider":true,"definitionProvider":true,"referencesProvider":true,"renameProvider":{"prepareProvider":true},"documentHighlightProvider":true,"documentFormattingProvider":true,
                "completionProvider":{"triggerCharacters":[".",":","'"," "],"resolveProvider":false},
                "signatureHelpProvider":{"triggerCharacters":["(",",",":"],"retriggerCharacters":[")"]},
                "documentSymbolProvider":true,"semanticTokensProvider":{"legend":{"tokenTypes":rava_tooling::editor::TOKEN_TYPES,"tokenModifiers":["declaration"]},"full":true},
                "inlayHintProvider":true,"codeActionProvider":{"codeActionKinds":["quickfix","source.format"]}
            },"serverInfo":{"name":"rava-lsp","version":env!("CARGO_PKG_VERSION")}}));
        }
        if !self.initialized {
            return Err(RequestError::new(Problem::NotInitialized, method));
        }
        if self.shutdown {
            return Err(RequestError::new(Problem::Shutdown, method));
        }
        if method == "shutdown" {
            self.shutdown = true;
            return Ok(Value::Null);
        }
        let supported = [
            "textDocument/references",
            "textDocument/prepareRename",
            "textDocument/rename",
            "textDocument/documentHighlight",
            "textDocument/hover",
            "textDocument/definition",
            "textDocument/formatting",
            "textDocument/completion",
            "textDocument/signatureHelp",
            "textDocument/documentSymbol",
            "textDocument/semanticTokens/full",
            "textDocument/inlayHint",
            "textDocument/codeAction",
        ];
        if !supported.contains(&method) {
            return Err(RequestError::new(Problem::Method, method));
        }
        let invalid = || RequestError::new(Problem::Parameters, method);
        let uri = params["textDocument"]["uri"].as_str().ok_or_else(invalid)?;
        let uri =
            ToolingWorkspace::canonical_uri(uri).map_err(|e| RequestError::workspace(-32602, e))?;
        if method == "textDocument/formatting" {
            return self
                .workspace
                .format(&uri)
                .map_err(|e| RequestError::workspace(-32803, e));
        }
        // Fixes the diagnostics carry need no analysis, so a project that does not load, such as
        // one importing a module missing from [standard], still gets them.
        let carried = if method == "textDocument/codeAction" {
            rava_tooling::editor::carried_fixes(&params["context"]["diagnostics"])
        } else {
            Vec::new()
        };
        let analysis = match self.workspace.analyze(&uri) {
            Ok(analysis) => analysis,
            Err(_) if !carried.is_empty() => return Ok(json!(carried)),
            Err(e) => return Err(RequestError::workspace(-32803, e)),
        };
        let uri = analysis
            .sources
            .get(&uri)
            .and_then(|source| {
                rava_tooling::workspace::uri_from_path(std::path::Path::new(source.name())).ok()
            })
            .unwrap_or(uri);
        let position = if [
            "textDocument/references",
            "textDocument/prepareRename",
            "textDocument/rename",
            "textDocument/documentHighlight",
            "textDocument/hover",
            "textDocument/definition",
            "textDocument/completion",
            "textDocument/signatureHelp",
        ]
        .contains(&method)
        {
            let pos = Position::from_json(&params["position"]).ok_or_else(invalid)?;
            if analysis
                .sources
                .get(&uri)
                .and_then(|s| rava_tooling::workspace::byte_offset(s, pos))
                .is_none()
            {
                return Err(invalid());
            }
            pos
        } else {
            Position::default()
        };
        if method == "textDocument/references" {
            let include = params["context"]["includeDeclaration"]
                .as_bool()
                .ok_or_else(invalid)?;
            return rava_tooling::refactoring::references(&analysis, &uri, position, include)
                .map_err(|e| RequestError::workspace(-32803, e));
        }
        if method == "textDocument/prepareRename" {
            return rava_tooling::refactoring::prepare_rename(
                &self.workspace,
                &analysis,
                &uri,
                position,
            )
            .map_err(|e| RequestError::workspace(-32803, e));
        }
        if method == "textDocument/rename" {
            let name = params["newName"].as_str().ok_or_else(invalid)?;
            return rava_tooling::refactoring::rename(
                &mut self.workspace,
                &analysis,
                &uri,
                position,
                name,
            )
            .map_err(|e| RequestError::workspace(-32803, e));
        }
        Ok(match method {
            "textDocument/documentHighlight" => {
                rava_tooling::editor::document_highlights(&analysis, &uri, position)
            }
            "textDocument/hover" if self.markdown_hover => analysis.hover_markdown(&uri, position),
            "textDocument/hover" => analysis.hover(&uri, position),
            "textDocument/definition" if self.definition_links => {
                analysis.definition_link(&uri, position)
            }
            "textDocument/definition" => analysis.definition(&uri, position),
            "textDocument/completion" => rava_tooling::editor::completion_with(
                &analysis,
                &uri,
                position,
                rava_tooling::editor::CompletionOptions {
                    snippets: self.snippets,
                },
            ),
            "textDocument/signatureHelp" => {
                rava_tooling::editor::signature_help(&analysis, &uri, position)
            }
            "textDocument/documentSymbol" => rava_tooling::editor::symbols(&analysis, &uri),
            "textDocument/semanticTokens/full" => {
                rava_tooling::editor::semantic_tokens(&analysis, &uri)
            }
            "textDocument/inlayHint" => rava_tooling::editor::inlay_hints(
                &analysis,
                &uri,
                &params["range"],
                self.inlay_hints,
            ),
            "textDocument/codeAction" => {
                let mut actions = carried;
                if let Value::Array(more) =
                    rava_tooling::editor::code_actions(&analysis, &uri, &params["range"])
                {
                    actions.extend(more);
                }
                json!(actions)
            }
            _ => unreachable!(),
        })
    }
    pub fn handle(&mut self, message: &Value) -> Vec<Value> {
        let id = message.get("id");
        if message["jsonrpc"] != "2.0"
            || !message["method"].is_string()
            || id.is_some_and(|id| !id.is_string() && !id.is_i64() && !id.is_null())
        {
            return vec![
                RequestError::new(Problem::Message, "decode editor request").reply(Value::Null),
            ];
        }
        let method = message["method"].as_str().unwrap();
        let params = &message["params"];
        if let Some(id) = id {
            return vec![match self.request(method, params) {
                Ok(value) => json!({"jsonrpc":"2.0","id":id,"result":value}),
                Err(error) => error.reply(id.clone()),
            }];
        }
        if !self.initialized || self.shutdown {
            return Vec::new();
        }
        let document = &params["textDocument"];
        let uri = document["uri"].as_str().unwrap_or("");
        let update = match method {
            "textDocument/didOpen" => {
                match (document["version"].as_i64(), document["text"].as_str()) {
                    (Some(version), Some(text)) => self.workspace.open(uri, version, text),
                    _ => Err(WorkspaceError::requirement(
                        Reason::WorkspaceState,
                        uri,
                        "open this document",
                        "didOpen requires an integer version and String text.",
                    )),
                }
            }
            "textDocument/didChange" => match (
                document["version"].as_i64(),
                params["contentChanges"].as_array(),
            ) {
                (Some(version), Some(changes))
                    if changes.len() == 1 && changes[0].get("range").is_none() =>
                {
                    match changes[0]["text"].as_str() {
                        Some(text) => self.workspace.change(uri, version, text),
                        None => Err(WorkspaceError::requirement(
                            Reason::WorkspaceState,
                            uri,
                            "apply this document change",
                            "A full-document change requires String text.",
                        )),
                    }
                }
                _ => Err(WorkspaceError::requirement(
                    Reason::WorkspaceState,
                    uri,
                    "apply this document change",
                    "Send exactly one full-document change without a range.",
                )),
            },
            "textDocument/didClose" => self.workspace.close(uri),
            "workspace/didChangeWorkspaceFolders" => {
                project_scope::update(&mut self.workspace, params)
            }
            "workspace/didChangeConfiguration" => {
                project_scope::configuration(&mut self.workspace, params).map(|()| {
                    self.inlay_hints = params["settings"]["rava"]["inlayHints"]
                        .as_bool()
                        .unwrap_or(false);
                })
            }
            _ => return Vec::new(),
        };
        match update {
            Ok(()) => self.notifications(),
            Err(error) => vec![
                json!({"jsonrpc":"2.0","method":"window/logMessage","params":{"type":2,"message":error.to_string()}}),
            ],
        }
    }
}

enum Input {
    Message(Value),
    ParseError,
    TransportError(io::Error),
}
pub fn serve(input: impl BufRead + Send + 'static, mut output: impl Write) -> io::Result<i32> {
    let (send, receive) = mpsc::sync_channel(8);
    let pending = Arc::new(Mutex::new(BTreeMap::<String, bool>::new()));
    let cancellations = pending.clone();
    std::thread::Builder::new()
        .name("rava-lsp-input".into())
        .spawn(move || {
            let mut input = input;
            loop {
                let item = match read_frame(&mut input) {
                    Ok(None) => break,
                    Err(error) => {
                        let _ = send.send(Input::TransportError(error));
                        break;
                    }
                    Ok(Some(bytes)) => match serde_json::from_slice::<Value>(&bytes) {
                        Ok(message) => {
                            if message["method"] == "$/cancelRequest" {
                                if let Some(cancelled) = cancellations
                                    .lock()
                                    .unwrap()
                                    .get_mut(&message["params"]["id"].to_string())
                                {
                                    *cancelled = true;
                                }
                                continue;
                            }
                            if let Some(id) = message.get("id") {
                                cancellations.lock().unwrap().insert(id.to_string(), false);
                            }
                            Input::Message(message)
                        }
                        Err(_) => Input::ParseError,
                    },
                };
                if send.send(item).is_err() {
                    break;
                }
            }
        })
        .map_err(|error| transport::operation("start input worker", error))?;
    let mut server = Server::default();
    for input in receive {
        match input {
            Input::TransportError(error) => {
                let diagnostic = transport::diagnostic(&error);
                let reply = RequestError::workspace(-32600, WorkspaceError::single(diagnostic))
                    .reply(Value::Null);
                write_message(&mut output, &reply)?;
                return Err(error);
            }
            Input::ParseError => write_message(
                &mut output,
                &RequestError::new(Problem::Json, "decode message body").reply(Value::Null),
            )?,
            Input::Message(message) => {
                if message["jsonrpc"] == "2.0"
                    && message["method"] == "exit"
                    && message.get("id").is_none()
                {
                    return if server.shutdown {
                        Ok(0)
                    } else {
                        Err(transport::session_end())
                    };
                }
                let replies = server.handle(&message);
                let cancelled = message
                    .get("id")
                    .and_then(|id| pending.lock().unwrap().remove(&id.to_string()))
                    .unwrap_or(false);
                if cancelled {
                    write_message(
                        &mut output,
                        &RequestError::new(
                            Problem::Cancelled,
                            message["method"].as_str().unwrap_or("editor request"),
                        )
                        .reply(message["id"].clone()),
                    )?;
                } else {
                    for reply in replies {
                        write_message(&mut output, &reply)?;
                    }
                }
            }
        }
    }
    if server.shutdown {
        Ok(0)
    } else {
        Err(transport::session_end())
    }
}
