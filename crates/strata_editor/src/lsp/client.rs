//! Non-blocking pure-`std` LSP client engine and [`LspLanguageAdapter`] bridge.
//!
//! All JSON-RPC I/O runs on dedicated background writer and reader threads using `std::sync::mpsc`
//! so the editor render loop stays locked at 144 FPS with zero main-thread stalls.

use std::collections::HashMap;
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::{json, Value};

use crate::buffer::LineBuffer;
use crate::cursor::Position;
use crate::diagnostics::EditorDiagnostic;
use crate::language::{
    CodeAction, CodeActionProvider, CompletionItem, CompletionProvider, DefinitionProvider,
    DocumentSymbol, DocumentSymbolProvider, FormattingProvider, HoverInfo, HoverProvider,
    InlayHint, InlayHintProvider, LanguageId, RequestContext, SignatureHelp, SignatureHelpProvider,
    SourceLocation, TextEdit, TextEditDelta,
};
use crate::lsp::protocol::{
    apply_delta_to_buffer, encode_notification, encode_request, encode_response,
    parse_code_actions_response, parse_completion_response, parse_definition_response,
    parse_document_symbols_response, parse_formatting_edits, parse_hover_response,
    parse_inlay_hints_response, parse_publish_diagnostics, parse_server_capabilities,
    parse_signature_help_response, path_to_file_uri, position_to_lsp, text_edit_delta_to_lsp,
    JsonRpcMessage, LspCompletionItem, ServerCapabilitiesSummary, TextDocumentSyncKind,
};
use crate::lsp::transport::{read_lsp_message, write_lsp_message, LspIoTransport, LspProcessGuard};

/// Optional UI wakeup callback fired from the background reader thread whenever an [`LspEvent`]
/// is pushed to the inbound queue.
pub type LspWakeupCallback = Arc<dyn Fn() + Send + Sync>;

/// Launch & initialization configuration for an [`LspClient`].
#[derive(Clone)]
pub struct LspClientConfig {
    /// Logical language identifier served by this client (e.g. `"cpp"`, `"rust"`).
    pub language_id: LanguageId,
    /// Server executable name or absolute path (e.g. `"clangd"`, `"rust-analyzer"`).
    pub program: String,
    /// CLI arguments passed to the language server process.
    pub args: Vec<String>,
    /// Workspace root directory used for `rootUri` / `workspaceFolders`.
    pub workspace_root: PathBuf,
    /// Server-specific `initializationOptions` JSON payload.
    pub initialization_options: Value,
    /// Extra environment variables passed to the spawned language server.
    pub env: Vec<(String, String)>,
    /// Optional wakeup callback invoked when new [`LspEvent`]s arrive.
    pub on_wakeup: Option<LspWakeupCallback>,
}

impl std::fmt::Debug for LspClientConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LspClientConfig")
            .field("language_id", &self.language_id)
            .field("program", &self.program)
            .field("args", &self.args)
            .field("workspace_root", &self.workspace_root)
            .field("initialization_options", &self.initialization_options)
            .field("env", &self.env)
            .field("on_wakeup", &self.on_wakeup.is_some())
            .finish()
    }
}

/// Lifecycle state of an [`LspClient`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LspClientState {
    Starting,
    Initializing,
    Ready,
    Failed(String),
    Shutdown,
}

/// Classification of an outbound LSP request for superseding/cancellation tracking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LspRequestKind {
    Initialize,
    Completion,
    Hover,
    Definition,
    SignatureHelp,
    CodeAction,
    InlayHints,
    DocumentSymbols,
    Formatting,
    Shutdown,
}

/// Asynchronous events pushed by the background LSP reader thread for non-blocking UI polling.
#[derive(Debug, Clone)]
pub enum LspEvent {
    /// Server completed the `initialize` / `initialized` handshake.
    Ready {
        capabilities: ServerCapabilitiesSummary,
    },
    /// Push diagnostics received from `textDocument/publishDiagnostics`.
    Diagnostics {
        uri: String,
        version: Option<i64>,
        diagnostics: Vec<EditorDiagnostic>,
    },
    /// Completion items returned from `textDocument/completion`.
    Completions {
        request_id: i64,
        uri: String,
        position: Position,
        items: Vec<LspCompletionItem>,
    },
    /// Hover documentation returned from `textDocument/hover`.
    Hover {
        request_id: i64,
        uri: String,
        position: Position,
        info: Option<HoverInfo>,
    },
    /// Definition targets returned from `textDocument/definition`.
    Definition {
        request_id: i64,
        uri: String,
        locations: Vec<SourceLocation>,
    },
    /// Callable signature help returned from `textDocument/signatureHelp`.
    SignatureHelp {
        request_id: i64,
        uri: String,
        position: Position,
        help: Option<SignatureHelp>,
    },
    /// Quick fixes / refactors returned from `textDocument/codeAction`.
    CodeActions {
        request_id: i64,
        uri: String,
        actions: Vec<CodeAction>,
    },
    /// Inline type/parameter hints returned from `textDocument/inlayHint`.
    InlayHints {
        request_id: i64,
        uri: String,
        hints: Vec<InlayHint>,
    },
    /// Hierarchical document symbols returned from `textDocument/documentSymbol`.
    DocumentSymbols {
        request_id: i64,
        uri: String,
        symbols: Vec<DocumentSymbol>,
    },
    /// Formatting edits returned from `textDocument/formatting`.
    Formatting {
        request_id: i64,
        uri: String,
        edits: Vec<TextEdit>,
    },
    /// Informational or warning log message from `window/logMessage` / `window/showMessage`.
    LogMessage { level: u64, message: String },
    /// Transport or protocol error.
    Error(String),
}

struct PendingRequestMeta {
    kind: LspRequestKind,
    uri: String,
    position: Position,
    direct_reply: Option<mpsc::Sender<Result<Value, String>>>,
}

struct ShadowDoc {
    buffer: LineBuffer,
    version: i64,
}

enum OutgoingCommand {
    Send(Value),
    Shutdown,
}

struct SharedState {
    state: LspClientState,
    capabilities: ServerCapabilitiesSummary,
    pending_requests: HashMap<i64, PendingRequestMeta>,
    latest_by_slot: HashMap<(String, LspRequestKind), i64>,
    queued_until_ready: Vec<Value>,
    docs: HashMap<String, ShadowDoc>,
    init_request_id: Option<i64>,
    shutdown_sent: bool,
}

impl Default for SharedState {
    fn default() -> Self {
        Self {
            state: LspClientState::Starting,
            capabilities: ServerCapabilitiesSummary::default(),
            pending_requests: HashMap::new(),
            latest_by_slot: HashMap::new(),
            queued_until_ready: Vec::new(),
            docs: HashMap::new(),
            init_request_id: None,
            shutdown_sent: false,
        }
    }
}

/// Pure-`std` non-blocking Language Server Protocol client.
pub struct LspClient {
    config: LspClientConfig,
    next_id: AtomicI64,
    tx_out: mpsc::Sender<OutgoingCommand>,
    rx_events: Mutex<mpsc::Receiver<LspEvent>>,
    shared: Arc<Mutex<SharedState>>,
    process_guard: Mutex<Option<LspProcessGuard>>,
    writer_thread: Mutex<Option<JoinHandle<()>>>,
    reader_thread: Mutex<Option<JoinHandle<()>>>,
}

impl LspClient {
    /// Spawns the configured language server process and begins the non-blocking `initialize` handshake.
    pub fn start(config: LspClientConfig) -> Result<Arc<Self>, String> {
        let transport = LspIoTransport::spawn(
            &config.program,
            &config.args,
            Some(config.workspace_root.as_path()),
            &config.env,
        )
        .map_err(|e| format!("Failed to spawn LSP server `{}`: {e}", config.program))?;
        Ok(Self::from_transport(config, transport))
    }

    /// Attaches an [`LspClient`] to an existing [`LspIoTransport`] (used by tests and custom transports).
    pub fn from_transport(config: LspClientConfig, transport: LspIoTransport) -> Arc<Self> {
        let (reader, mut writer, guard) = transport.split();
        let (tx_out, rx_out) = mpsc::channel::<OutgoingCommand>();
        let (tx_events, rx_events) = mpsc::channel::<LspEvent>();
        let shared = Arc::new(Mutex::new(SharedState::default()));

        let tx_out_for_reader = tx_out.clone();
        let shared_for_reader = Arc::clone(&shared);
        let wakeup_for_reader = config.on_wakeup.clone();
        let init_options_for_reader = config.initialization_options.clone();

        let writer_handle = thread::Builder::new()
            .name(format!("strata-lsp-writer-{}", config.language_id))
            .spawn(move || {
                while let Ok(cmd) = rx_out.recv() {
                    match cmd {
                        OutgoingCommand::Send(payload) => {
                            if write_lsp_message(&mut writer, &payload).is_err() {
                                break;
                            }
                        }
                        OutgoingCommand::Shutdown => break,
                    }
                }
            })
            .ok();

        let reader_handle = thread::Builder::new()
            .name(format!("strata-lsp-reader-{}", config.language_id))
            .spawn(move || {
                let mut buf_reader = BufReader::new(reader);
                loop {
                    match read_lsp_message(&mut buf_reader) {
                        Ok(Some(raw)) => {
                            let Ok(msg) = JsonRpcMessage::from_value(raw) else {
                                continue;
                            };
                            Self::handle_inbound_message(
                                msg,
                                &shared_for_reader,
                                &tx_out_for_reader,
                                &tx_events,
                                &wakeup_for_reader,
                                &init_options_for_reader,
                            );
                        }
                        Ok(None) => {
                            let mut st = shared_for_reader.lock().unwrap();
                            if !matches!(st.state, LspClientState::Shutdown) {
                                st.state = LspClientState::Shutdown;
                            }
                            break;
                        }
                        Err(e) => {
                            let should_report = {
                                let mut st = shared_for_reader.lock().unwrap();
                                if matches!(st.state, LspClientState::Shutdown) {
                                    false
                                } else {
                                    st.state = LspClientState::Failed(e.to_string());
                                    true
                                }
                            };
                            if should_report {
                                let _ = tx_events.send(LspEvent::Error(e.to_string()));
                                if let Some(cb) = &wakeup_for_reader {
                                    cb();
                                }
                            }
                            break;
                        }
                    }
                }
            })
            .ok();

        let client = Arc::new(Self {
            config,
            next_id: AtomicI64::new(1),
            tx_out,
            rx_events: Mutex::new(rx_events),
            shared,
            process_guard: Mutex::new(Some(guard)),
            writer_thread: Mutex::new(writer_handle),
            reader_thread: Mutex::new(reader_handle),
        });
        client.send_initialize();
        client
    }

    /// Returns the logical [`LanguageId`] served by this client.
    pub fn language_id(&self) -> LanguageId {
        self.config.language_id.clone()
    }

    /// Returns the current lifecycle state of the client.
    pub fn state(&self) -> LspClientState {
        self.shared.lock().unwrap().state.clone()
    }

    /// Returns `true` once the `initialize` / `initialized` handshake has completed.
    pub fn is_ready(&self) -> bool {
        matches!(self.shared.lock().unwrap().state, LspClientState::Ready)
    }

    /// Returns a snapshot of negotiated server capabilities.
    pub fn capabilities(&self) -> ServerCapabilitiesSummary {
        self.shared.lock().unwrap().capabilities.clone()
    }

    /// Returns recent stderr lines captured from the spawned language server process.
    pub fn recent_stderr(&self) -> Vec<String> {
        self.process_guard
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(LspProcessGuard::recent_stderr))
            .unwrap_or_default()
    }

    /// Non-blocking drain of all queued [`LspEvent`]s received since the last call.
    pub fn try_drain_events(&self) -> Vec<LspEvent> {
        let mut out = Vec::new();
        if let Ok(rx) = self.rx_events.lock() {
            while let Ok(ev) = rx.try_recv() {
                out.push(ev);
            }
        }
        out
    }

    fn alloc_id(&self) -> i64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn send_initialize(&self) {
        let id = self.alloc_id();
        let root_uri = path_to_file_uri(&self.config.workspace_root);
        let root_name = self
            .config
            .workspace_root
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("workspace");
        let params = json!({
            "processId": std::process::id(),
            "clientInfo": {
                "name": "strata-editor",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "rootUri": root_uri,
            "workspaceFolders": [{
                "uri": root_uri,
                "name": root_name,
            }],
            "initializationOptions": self.config.initialization_options,
            "capabilities": {
                "general": {
                    "positionEncodings": ["utf-8", "utf-16"],
                },
                "textDocument": {
                    "synchronization": {
                        "dynamicRegistration": false,
                        "didSave": true,
                    },
                    "completion": {
                        "completionItem": {
                            "snippetSupport": true,
                            "documentationFormat": ["markdown", "plaintext"],
                        },
                    },
                    "hover": {
                        "contentFormat": ["markdown", "plaintext"],
                    },
                    "signatureHelp": {
                        "signatureInformation": {
                            "documentationFormat": ["markdown", "plaintext"],
                            "parameterInformation": {
                                "labelOffsetSupport": true,
                            },
                            "activeParameterSupport": true,
                        },
                    },
                    "definition": {
                        "linkSupport": true,
                    },
                    "codeAction": {
                        "codeActionLiteralSupport": {
                            "codeActionKind": {
                                "valueSet": ["quickfix", "refactor", "source"],
                            },
                        },
                    },
                    "inlayHint": {
                        "dynamicRegistration": false,
                    },
                    "documentSymbol": {
                        "hierarchicalDocumentSymbolSupport": true,
                    },
                    "formatting": {
                        "dynamicRegistration": false,
                    },
                    "publishDiagnostics": {
                        "relatedInformation": false,
                    },
                },
                "window": {
                    "workDoneProgress": true,
                },
            },
        });
        {
            let mut st = self.shared.lock().unwrap();
            st.state = LspClientState::Initializing;
            st.init_request_id = Some(id);
            st.pending_requests.insert(
                id,
                PendingRequestMeta {
                    kind: LspRequestKind::Initialize,
                    uri: String::new(),
                    position: Position::new(0, 0),
                    direct_reply: None,
                },
            );
        }
        let _ = self
            .tx_out
            .send(OutgoingCommand::Send(encode_request(id, "initialize", params)));
    }

    fn send_or_queue(&self, payload: Value) {
        let mut st = self.shared.lock().unwrap();
        match st.state {
            LspClientState::Ready => {
                let _ = self.tx_out.send(OutgoingCommand::Send(payload));
            }
            LspClientState::Starting | LspClientState::Initializing => {
                st.queued_until_ready.push(payload);
            }
            LspClientState::Failed(_) | LspClientState::Shutdown => {}
        }
    }

    /// Sends `textDocument/didOpen` and initializes the shadow document buffer for `uri`.
    pub fn did_open(&self, uri: &str, language_id: &str, version: i64, text: &str) {
        {
            let mut st = self.shared.lock().unwrap();
            st.docs.insert(
                uri.to_string(),
                ShadowDoc {
                    buffer: LineBuffer::from_str(text),
                    version,
                },
            );
        }
        let payload = encode_notification(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": language_id,
                    "version": version,
                    "text": text,
                },
            }),
        );
        self.send_or_queue(payload);
    }

    /// Sends incremental `textDocument/didChange` events converted from [`TextEditDelta`]s,
    /// falling back to full-document sync when the server negotiated `TextDocumentSyncKind::Full`
    /// or when no shadow buffer exists.
    pub fn did_change_deltas(
        &self,
        uri: &str,
        version: i64,
        deltas: &[TextEditDelta],
        full_text_fallback: &str,
    ) {
        if deltas.is_empty() {
            return;
        }
        let content_changes = {
            let mut st = self.shared.lock().unwrap();
            let encoding = st.capabilities.position_encoding;
            let sync_kind = st.capabilities.sync_kind;
            if matches!(sync_kind, TextDocumentSyncKind::None) {
                return;
            }
            if matches!(sync_kind, TextDocumentSyncKind::Full) || !st.docs.contains_key(uri) {
                st.docs.insert(
                    uri.to_string(),
                    ShadowDoc {
                        buffer: LineBuffer::from_str(full_text_fallback),
                        version,
                    },
                );
                vec![json!({ "text": full_text_fallback })]
            } else {
                let doc = st.docs.get_mut(uri).unwrap();
                let mut changes = Vec::with_capacity(deltas.len());
                for delta in deltas {
                    changes.push(text_edit_delta_to_lsp(&doc.buffer, delta, encoding));
                    apply_delta_to_buffer(&mut doc.buffer, delta);
                }
                doc.version = version;
                changes
            }
        };

        let payload = encode_notification(
            "textDocument/didChange",
            json!({
                "textDocument": {
                    "uri": uri,
                    "version": version,
                },
                "contentChanges": content_changes,
            }),
        );
        self.send_or_queue(payload);
    }

    /// Sends a full-document `textDocument/didChange` notification and refreshes the shadow buffer.
    pub fn did_change_full(&self, uri: &str, version: i64, text: &str) {
        {
            let mut st = self.shared.lock().unwrap();
            st.docs.insert(
                uri.to_string(),
                ShadowDoc {
                    buffer: LineBuffer::from_str(text),
                    version,
                },
            );
        }
        let payload = encode_notification(
            "textDocument/didChange",
            json!({
                "textDocument": {
                    "uri": uri,
                    "version": version,
                },
                "contentChanges": [{ "text": text }],
            }),
        );
        self.send_or_queue(payload);
    }

    /// Sends `textDocument/didSave`.
    pub fn did_save(&self, uri: &str, text: Option<&str>) {
        let mut params = json!({
            "textDocument": { "uri": uri },
        });
        if let Some(t) = text {
            params["text"] = Value::String(t.to_string());
        }
        self.send_or_queue(encode_notification("textDocument/didSave", params));
    }

    /// Sends `textDocument/didClose` and removes the shadow buffer for `uri`.
    pub fn did_close(&self, uri: &str) {
        {
            let mut st = self.shared.lock().unwrap();
            st.docs.remove(uri);
        }
        let payload = encode_notification(
            "textDocument/didClose",
            json!({
                "textDocument": { "uri": uri },
            }),
        );
        self.send_or_queue(payload);
    }

    fn dispatch_request(
        &self,
        kind: LspRequestKind,
        method: &str,
        uri: &str,
        position: Position,
        params: Value,
        direct_reply: Option<mpsc::Sender<Result<Value, String>>>,
    ) -> i64 {
        let id = self.alloc_id();
        let mut cancel_prev: Option<i64> = None;
        {
            let mut st = self.shared.lock().unwrap();
            if direct_reply.is_none() {
                if let Some(prev_id) = st.latest_by_slot.insert((uri.to_string(), kind), id) {
                    if st.pending_requests.remove(&prev_id).is_some() {
                        cancel_prev = Some(prev_id);
                    }
                }
            }
            st.pending_requests.insert(
                id,
                PendingRequestMeta {
                    kind,
                    uri: uri.to_string(),
                    position,
                    direct_reply,
                },
            );
        }
        if let Some(prev_id) = cancel_prev {
            self.send_or_queue(encode_notification(
                "$/cancelRequest",
                json!({ "id": prev_id }),
            ));
        }
        self.send_or_queue(encode_request(id, method, params));
        id
    }

    fn lsp_pos_for_uri(&self, uri: &str, pos: Position) -> Value {
        let st = self.shared.lock().unwrap();
        let enc = st.capabilities.position_encoding;
        if let Some(doc) = st.docs.get(uri) {
            position_to_lsp(&doc.buffer, pos, enc)
        } else {
            json!({ "line": pos.line, "character": pos.col })
        }
    }

    /// Fires an asynchronous `textDocument/completion` request; results arrive as [`LspEvent::Completions`].
    pub fn request_completion(
        &self,
        uri: &str,
        pos: Position,
        trigger_character: Option<&str>,
    ) -> i64 {
        let lsp_pos = self.lsp_pos_for_uri(uri, pos);
        let mut params = json!({
            "textDocument": { "uri": uri },
            "position": lsp_pos,
        });
        if let Some(tc) = trigger_character {
            params["context"] = json!({
                "triggerKind": 2,
                "triggerCharacter": tc,
            });
        } else {
            params["context"] = json!({ "triggerKind": 1 });
        }
        self.dispatch_request(
            LspRequestKind::Completion,
            "textDocument/completion",
            uri,
            pos,
            params,
            None,
        )
    }

    /// Fires an asynchronous `textDocument/hover` request; results arrive as [`LspEvent::Hover`].
    pub fn request_hover(&self, uri: &str, pos: Position) -> i64 {
        let lsp_pos = self.lsp_pos_for_uri(uri, pos);
        let params = json!({
            "textDocument": { "uri": uri },
            "position": lsp_pos,
        });
        self.dispatch_request(
            LspRequestKind::Hover,
            "textDocument/hover",
            uri,
            pos,
            params,
            None,
        )
    }

    /// Fires an asynchronous `textDocument/definition` request; results arrive as [`LspEvent::Definition`].
    pub fn request_definition(&self, uri: &str, pos: Position) -> i64 {
        let lsp_pos = self.lsp_pos_for_uri(uri, pos);
        let params = json!({
            "textDocument": { "uri": uri },
            "position": lsp_pos,
        });
        self.dispatch_request(
            LspRequestKind::Definition,
            "textDocument/definition",
            uri,
            pos,
            params,
            None,
        )
    }

    /// Fires an asynchronous `textDocument/signatureHelp` request; results arrive as [`LspEvent::SignatureHelp`].
    pub fn request_signature_help(&self, uri: &str, pos: Position) -> i64 {
        let lsp_pos = self.lsp_pos_for_uri(uri, pos);
        let params = json!({
            "textDocument": { "uri": uri },
            "position": lsp_pos,
        });
        self.dispatch_request(
            LspRequestKind::SignatureHelp,
            "textDocument/signatureHelp",
            uri,
            pos,
            params,
            None,
        )
    }

    /// Fires an asynchronous `textDocument/codeAction` request; results arrive as [`LspEvent::CodeActions`].
    pub fn request_code_actions(
        &self,
        uri: &str,
        start: Position,
        end: Position,
        diagnostics: &[EditorDiagnostic],
    ) -> i64 {
        let lsp_start = self.lsp_pos_for_uri(uri, start);
        let lsp_end = self.lsp_pos_for_uri(uri, end);
        let lsp_diags: Vec<Value> = diagnostics
            .iter()
            .filter(|d| d.end >= start && d.start <= end)
            .map(|d| {
                json!({
                    "range": {
                        "start": self.lsp_pos_for_uri(uri, d.start),
                        "end": self.lsp_pos_for_uri(uri, d.end),
                    },
                    "severity": match d.severity {
                        crate::diagnostics::DiagnosticSeverity::Error => 1,
                        crate::diagnostics::DiagnosticSeverity::Warning => 2,
                        crate::diagnostics::DiagnosticSeverity::Info => 3,
                        crate::diagnostics::DiagnosticSeverity::Hint => 4,
                    },
                    "message": d.message,
                })
            })
            .collect();
        let params = json!({
            "textDocument": { "uri": uri },
            "range": { "start": lsp_start, "end": lsp_end },
            "context": { "diagnostics": lsp_diags },
        });
        self.dispatch_request(
            LspRequestKind::CodeAction,
            "textDocument/codeAction",
            uri,
            start,
            params,
            None,
        )
    }

    /// Fires an asynchronous `textDocument/inlayHint` request; results arrive as [`LspEvent::InlayHints`].
    pub fn request_inlay_hints(&self, uri: &str, start: Position, end: Position) -> i64 {
        let lsp_start = self.lsp_pos_for_uri(uri, start);
        let lsp_end = self.lsp_pos_for_uri(uri, end);
        let params = json!({
            "textDocument": { "uri": uri },
            "range": { "start": lsp_start, "end": lsp_end },
        });
        self.dispatch_request(
            LspRequestKind::InlayHints,
            "textDocument/inlayHint",
            uri,
            start,
            params,
            None,
        )
    }

    /// Fires an asynchronous `textDocument/documentSymbol` request; results arrive as [`LspEvent::DocumentSymbols`].
    pub fn request_document_symbols(&self, uri: &str) -> i64 {
        let params = json!({
            "textDocument": { "uri": uri },
        });
        self.dispatch_request(
            LspRequestKind::DocumentSymbols,
            "textDocument/documentSymbol",
            uri,
            Position::new(0, 0),
            params,
            None,
        )
    }

    /// Fires an asynchronous `textDocument/formatting` request; results arrive as [`LspEvent::Formatting`].
    pub fn request_formatting(&self, uri: &str, tab_size: usize, insert_spaces: bool) -> i64 {
        let params = json!({
            "textDocument": { "uri": uri },
            "options": {
                "tabSize": tab_size,
                "insertSpaces": insert_spaces,
            },
        });
        self.dispatch_request(
            LspRequestKind::Formatting,
            "textDocument/formatting",
            uri,
            Position::new(0, 0),
            params,
            None,
        )
    }

    /// Synchronous helper with bounded timeout used by [`LspLanguageAdapter`] trait implementations.
    pub fn request_blocking(
        &self,
        kind: LspRequestKind,
        method: &str,
        uri: &str,
        position: Position,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let (tx, rx) = mpsc::channel();
        let req_id = self.dispatch_request(kind, method, uri, position, params, Some(tx));
        match rx.recv_timeout(timeout) {
            Ok(res) => res,
            Err(_) => {
                let mut st = self.shared.lock().unwrap();
                st.pending_requests.remove(&req_id);
                drop(st);
                self.send_or_queue(encode_notification(
                    "$/cancelRequest",
                    json!({ "id": req_id }),
                ));
                Err(format!("LSP request `{method}` timed out after {timeout:?}"))
            }
        }
    }

    /// Sends LSP `shutdown` and `exit`, closes the writer channel, and terminates the child process.
    pub fn shutdown(&self) {
        let should_send = {
            let mut st = self.shared.lock().unwrap();
            if st.shutdown_sent {
                false
            } else {
                st.shutdown_sent = true;
                st.state = LspClientState::Shutdown;
                true
            }
        };
        if should_send {
            let id = self.alloc_id();
            let _ = self
                .tx_out
                .send(OutgoingCommand::Send(encode_request(id, "shutdown", Value::Null)));
            let _ = self
                .tx_out
                .send(OutgoingCommand::Send(encode_notification("exit", Value::Null)));
            let _ = self.tx_out.send(OutgoingCommand::Shutdown);
        }
        if let Ok(mut h) = self.writer_thread.lock() {
            if let Some(handle) = h.take() {
                let _ = handle.join();
            }
        }
        if let Ok(mut guard) = self.process_guard.lock() {
            if let Some(mut proc_guard) = guard.take() {
                proc_guard.terminate();
            }
        }
        if let Ok(mut h) = self.reader_thread.lock() {
            if let Some(handle) = h.take() {
                let _ = handle.join();
            }
        }
    }

    fn handle_inbound_message(
        msg: JsonRpcMessage,
        shared: &Arc<Mutex<SharedState>>,
        tx_out: &mpsc::Sender<OutgoingCommand>,
        tx_events: &mpsc::Sender<LspEvent>,
        wakeup: &Option<LspWakeupCallback>,
        init_options: &Value,
    ) {
        match msg {
            JsonRpcMessage::Request { id, method, params } => {
                // Auto-reply to standard server-initiated requests so clangd & rust-analyzer never stall.
                let reply = match method.as_str() {
                    "window/workDoneProgress/create"
                    | "client/registerCapability"
                    | "client/unregisterCapability" => Value::Null,
                    "workspace/configuration" => {
                        let items = params.get("items").and_then(Value::as_array);
                        match items {
                            Some(arr) if !arr.is_empty() => Value::Array(
                                arr.iter()
                                    .map(|item| {
                                        resolve_configuration_section(
                                            init_options,
                                            item.get("section").and_then(Value::as_str),
                                        )
                                    })
                                    .collect(),
                            ),
                            _ => Value::Array(vec![init_options.clone()]),
                        }
                    }
                    "workspace/applyEdit" => json!({ "applied": false }),
                    _ => Value::Null,
                };
                let _ = tx_out.send(OutgoingCommand::Send(encode_response(id, reply)));
            }
            JsonRpcMessage::Notification { method, params } => match method.as_str() {
                "textDocument/publishDiagnostics" => {
                    let parsed = {
                        let st = shared.lock().unwrap();
                        let uri_hint = params.get("uri").and_then(Value::as_str);
                        let buf = uri_hint.and_then(|u| st.docs.get(u)).map(|d| &d.buffer);
                        parse_publish_diagnostics(&params, buf, st.capabilities.position_encoding)
                    };
                    if let Some((uri, version, diagnostics)) = parsed {
                        let _ = tx_events.send(LspEvent::Diagnostics {
                            uri,
                            version,
                            diagnostics,
                        });
                        if let Some(cb) = wakeup {
                            cb();
                        }
                    }
                }
                "window/logMessage" | "window/showMessage" => {
                    let level = params.get("type").and_then(Value::as_u64).unwrap_or(3);
                    let message = params
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let _ = tx_events.send(LspEvent::LogMessage { level, message });
                    if let Some(cb) = wakeup {
                        cb();
                    }
                }
                _ => {}
            },
            JsonRpcMessage::Response { id, result, error } => {
                let meta = {
                    let mut st = shared.lock().unwrap();
                    st.pending_requests.remove(&id)
                };
                let Some(meta) = meta else {
                    return;
                };

                if let Some(reply_tx) = meta.direct_reply {
                    let res = match error {
                        Some(err) => Err(format!("LSP error ({}): {}", err.code, err.message)),
                        None => Ok(result.unwrap_or(Value::Null)),
                    };
                    let _ = reply_tx.send(res);
                    return;
                }

                if let Some(err) = error {
                    // RequestCancelled (-32800) and ContentModified (-32801) are routine; ignore silently.
                    if err.code != -32800 && err.code != -32801 {
                        let _ = tx_events.send(LspEvent::Error(format!(
                            "LSP error ({}): {}",
                            err.code, err.message
                        )));
                        if let Some(cb) = wakeup {
                            cb();
                        }
                    }
                    return;
                }

                let val = result.unwrap_or(Value::Null);
                if meta.kind == LspRequestKind::Initialize {
                    let caps = parse_server_capabilities(&val);
                    let queued = {
                        let mut st = shared.lock().unwrap();
                        st.capabilities = caps.clone();
                        st.state = LspClientState::Ready;
                        std::mem::take(&mut st.queued_until_ready)
                    };
                    let _ = tx_out.send(OutgoingCommand::Send(encode_notification(
                        "initialized",
                        json!({}),
                    )));
                    for payload in queued {
                        let _ = tx_out.send(OutgoingCommand::Send(payload));
                    }
                    let _ = tx_events.send(LspEvent::Ready { capabilities: caps });
                    if let Some(cb) = wakeup {
                        cb();
                    }
                    return;
                }

                let event = {
                    let st = shared.lock().unwrap();
                    // Discard superseded responses
                    if st
                        .latest_by_slot
                        .get(&(meta.uri.clone(), meta.kind))
                        .is_some_and(|&latest| latest != id)
                    {
                        return;
                    }
                    let enc = st.capabilities.position_encoding;
                    let buf = st.docs.get(&meta.uri).map(|d| &d.buffer);
                    match meta.kind {
                        LspRequestKind::Completion => Some(LspEvent::Completions {
                            request_id: id,
                            uri: meta.uri,
                            position: meta.position,
                            items: parse_completion_response(&val, buf, enc),
                        }),
                        LspRequestKind::Hover => Some(LspEvent::Hover {
                            request_id: id,
                            uri: meta.uri,
                            position: meta.position,
                            info: parse_hover_response(&val, buf, enc),
                        }),
                        LspRequestKind::Definition => Some(LspEvent::Definition {
                            request_id: id,
                            uri: meta.uri,
                            locations: parse_definition_response(&val),
                        }),
                        LspRequestKind::SignatureHelp => Some(LspEvent::SignatureHelp {
                            request_id: id,
                            uri: meta.uri,
                            position: meta.position,
                            help: parse_signature_help_response(&val),
                        }),
                        LspRequestKind::CodeAction => Some(LspEvent::CodeActions {
                            request_id: id,
                            uri: meta.uri.clone(),
                            actions: parse_code_actions_response(&val, &meta.uri, buf, enc),
                        }),
                        LspRequestKind::InlayHints => Some(LspEvent::InlayHints {
                            request_id: id,
                            uri: meta.uri,
                            hints: parse_inlay_hints_response(&val, buf, enc),
                        }),
                        LspRequestKind::DocumentSymbols => Some(LspEvent::DocumentSymbols {
                            request_id: id,
                            uri: meta.uri,
                            symbols: parse_document_symbols_response(&val, buf, enc),
                        }),
                        LspRequestKind::Formatting => Some(LspEvent::Formatting {
                            request_id: id,
                            uri: meta.uri,
                            edits: parse_formatting_edits(&val, buf, enc),
                        }),
                        LspRequestKind::Initialize | LspRequestKind::Shutdown => None,
                    }
                };

                if let Some(ev) = event {
                    let _ = tx_events.send(ev);
                    if let Some(cb) = wakeup {
                        cb();
                    }
                }
            }
        }
    }
}

impl Drop for LspClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Bridges an [`Arc<LspClient>`] onto all [`crate::language::LanguageRegistry`] intelligence traits.
pub struct LspLanguageAdapter {
    language_id: LanguageId,
    client: Arc<LspClient>,
    trigger_sequences: &'static [&'static str],
    timeout: Duration,
}

impl LspLanguageAdapter {
    /// Creates a new adapter with custom completion trigger sequences and request timeout.
    pub fn new(
        language_id: LanguageId,
        client: Arc<LspClient>,
        trigger_sequences: &'static [&'static str],
    ) -> Self {
        Self {
            language_id,
            client,
            trigger_sequences,
            timeout: Duration::from_millis(1500),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Registers this adapter on `registry` for all 8 intelligence provider roles.
    pub fn register_all(self: &Arc<Self>, registry: &crate::language::LanguageRegistry) {
        registry.register_completion_provider(Arc::clone(self) as Arc<dyn CompletionProvider>);
        registry.register_hover_provider(Arc::clone(self) as Arc<dyn HoverProvider>);
        registry.register_definition_provider(Arc::clone(self) as Arc<dyn DefinitionProvider>);
        registry
            .register_signature_help_provider(Arc::clone(self) as Arc<dyn SignatureHelpProvider>);
        registry.register_code_action_provider(Arc::clone(self) as Arc<dyn CodeActionProvider>);
        registry.register_inlay_hint_provider(Arc::clone(self) as Arc<dyn InlayHintProvider>);
        registry.register_symbol_provider(Arc::clone(self) as Arc<dyn DocumentSymbolProvider>);
        registry.register_formatting_provider(Arc::clone(self) as Arc<dyn FormattingProvider>);
    }

    fn resolve_uri(&self, ctx: &RequestContext) -> Option<String> {
        ctx.uri.clone()
    }
}

impl CompletionProvider for LspLanguageAdapter {
    fn language_id(&self) -> LanguageId {
        self.language_id.clone()
    }

    fn trigger_sequences(&self) -> &'static [&'static str] {
        self.trigger_sequences
    }

    fn provide_completions(&self, _text: &str, _pos: Position) -> Vec<CompletionItem> {
        Vec::new()
    }

    fn provide_completions_with_context(
        &self,
        text: &str,
        pos: Position,
        ctx: &RequestContext,
    ) -> Vec<CompletionItem> {
        let Some(uri) = self.resolve_uri(ctx) else {
            return Vec::new();
        };
        let buf = LineBuffer::from_str(text);
        let enc = self.client.capabilities().position_encoding;
        let mut params = json!({
            "textDocument": { "uri": uri },
            "position": position_to_lsp(&buf, pos, enc),
        });
        if let Some(tc) = &ctx.trigger_character {
            params["context"] = json!({ "triggerKind": 2, "triggerCharacter": tc });
        }
        match self.client.request_blocking(
            LspRequestKind::Completion,
            "textDocument/completion",
            &uri,
            pos,
            params,
            self.timeout,
        ) {
            Ok(val) => parse_completion_response(&val, Some(&buf), enc)
                .into_iter()
                .map(|c| c.item)
                .collect(),
            Err(_) => Vec::new(),
        }
    }
}

impl HoverProvider for LspLanguageAdapter {
    fn language_id(&self) -> LanguageId {
        self.language_id.clone()
    }

    fn provide_hover(&self, _text: &str, _pos: Position) -> Option<HoverInfo> {
        None
    }

    fn provide_hover_with_context(
        &self,
        text: &str,
        pos: Position,
        ctx: &RequestContext,
    ) -> Option<HoverInfo> {
        let uri = self.resolve_uri(ctx)?;
        let buf = LineBuffer::from_str(text);
        let enc = self.client.capabilities().position_encoding;
        let params = json!({
            "textDocument": { "uri": uri },
            "position": position_to_lsp(&buf, pos, enc),
        });
        let val = self
            .client
            .request_blocking(
                LspRequestKind::Hover,
                "textDocument/hover",
                &uri,
                pos,
                params,
                self.timeout,
            )
            .ok()?;
        parse_hover_response(&val, Some(&buf), enc)
    }
}

impl DefinitionProvider for LspLanguageAdapter {
    fn language_id(&self) -> LanguageId {
        self.language_id.clone()
    }

    fn provide_definition(
        &self,
        text: &str,
        pos: Position,
        ctx: &RequestContext,
    ) -> Vec<SourceLocation> {
        let Some(uri) = self.resolve_uri(ctx) else {
            return Vec::new();
        };
        let buf = LineBuffer::from_str(text);
        let enc = self.client.capabilities().position_encoding;
        let params = json!({
            "textDocument": { "uri": uri },
            "position": position_to_lsp(&buf, pos, enc),
        });
        match self.client.request_blocking(
            LspRequestKind::Definition,
            "textDocument/definition",
            &uri,
            pos,
            params,
            self.timeout,
        ) {
            Ok(val) => parse_definition_response(&val),
            Err(_) => Vec::new(),
        }
    }
}

impl SignatureHelpProvider for LspLanguageAdapter {
    fn language_id(&self) -> LanguageId {
        self.language_id.clone()
    }

    fn provide_signature_help(
        &self,
        text: &str,
        pos: Position,
        ctx: &RequestContext,
    ) -> Option<SignatureHelp> {
        let uri = self.resolve_uri(ctx)?;
        let buf = LineBuffer::from_str(text);
        let enc = self.client.capabilities().position_encoding;
        let params = json!({
            "textDocument": { "uri": uri },
            "position": position_to_lsp(&buf, pos, enc),
        });
        let val = self
            .client
            .request_blocking(
                LspRequestKind::SignatureHelp,
                "textDocument/signatureHelp",
                &uri,
                pos,
                params,
                self.timeout,
            )
            .ok()?;
        parse_signature_help_response(&val)
    }
}

impl CodeActionProvider for LspLanguageAdapter {
    fn language_id(&self) -> LanguageId {
        self.language_id.clone()
    }

    fn provide_code_actions(
        &self,
        text: &str,
        range: (Position, Position),
        ctx: &RequestContext,
    ) -> Vec<CodeAction> {
        let Some(uri) = self.resolve_uri(ctx) else {
            return Vec::new();
        };
        let buf = LineBuffer::from_str(text);
        let enc = self.client.capabilities().position_encoding;
        let params = json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": position_to_lsp(&buf, range.0, enc),
                "end": position_to_lsp(&buf, range.1, enc),
            },
            "context": { "diagnostics": [] },
        });
        match self.client.request_blocking(
            LspRequestKind::CodeAction,
            "textDocument/codeAction",
            &uri,
            range.0,
            params,
            self.timeout,
        ) {
            Ok(val) => parse_code_actions_response(&val, &uri, Some(&buf), enc),
            Err(_) => Vec::new(),
        }
    }
}

impl InlayHintProvider for LspLanguageAdapter {
    fn language_id(&self) -> LanguageId {
        self.language_id.clone()
    }

    fn provide_inlay_hints(
        &self,
        text: &str,
        range: (Position, Position),
        ctx: &RequestContext,
    ) -> Vec<InlayHint> {
        let Some(uri) = self.resolve_uri(ctx) else {
            return Vec::new();
        };
        let buf = LineBuffer::from_str(text);
        let enc = self.client.capabilities().position_encoding;
        let params = json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": position_to_lsp(&buf, range.0, enc),
                "end": position_to_lsp(&buf, range.1, enc),
            },
        });
        match self.client.request_blocking(
            LspRequestKind::InlayHints,
            "textDocument/inlayHint",
            &uri,
            range.0,
            params,
            self.timeout,
        ) {
            Ok(val) => parse_inlay_hints_response(&val, Some(&buf), enc),
            Err(_) => Vec::new(),
        }
    }
}

impl DocumentSymbolProvider for LspLanguageAdapter {
    fn language_id(&self) -> LanguageId {
        self.language_id.clone()
    }

    fn provide_symbols(&self, _text: &str) -> Vec<DocumentSymbol> {
        Vec::new()
    }

    fn provide_symbols_with_context(
        &self,
        text: &str,
        ctx: &RequestContext,
    ) -> Vec<DocumentSymbol> {
        let Some(uri) = self.resolve_uri(ctx) else {
            return Vec::new();
        };
        let buf = LineBuffer::from_str(text);
        let enc = self.client.capabilities().position_encoding;
        let params = json!({
            "textDocument": { "uri": uri },
        });
        match self.client.request_blocking(
            LspRequestKind::DocumentSymbols,
            "textDocument/documentSymbol",
            &uri,
            Position::new(0, 0),
            params,
            self.timeout,
        ) {
            Ok(val) => parse_document_symbols_response(&val, Some(&buf), enc),
            Err(_) => Vec::new(),
        }
    }
}

impl FormattingProvider for LspLanguageAdapter {
    fn language_id(&self) -> LanguageId {
        self.language_id.clone()
    }

    fn format_document(&self, _text: &str, _tab_size: usize) -> Option<String> {
        None
    }

    fn format_document_with_context(
        &self,
        text: &str,
        tab_size: usize,
        ctx: &RequestContext,
    ) -> Option<String> {
        let uri = self.resolve_uri(ctx)?;
        let mut buf = LineBuffer::from_str(text);
        let enc = self.client.capabilities().position_encoding;
        let params = json!({
            "textDocument": { "uri": uri },
            "options": {
                "tabSize": tab_size,
                "insertSpaces": true,
            },
        });
        let val = self
            .client
            .request_blocking(
                LspRequestKind::Formatting,
                "textDocument/formatting",
                &uri,
                Position::new(0, 0),
                params,
                self.timeout,
            )
            .ok()?;
        let mut edits = parse_formatting_edits(&val, Some(&buf), enc);
        if edits.is_empty() {
            return None;
        }
        // Apply in reverse document order so earlier offsets remain valid
        edits.sort_by(|a, b| b.start.cmp(&a.start).then_with(|| b.end.cmp(&a.end)));
        for edit in edits {
            if edit.start < edit.end {
                buf.delete_range(edit.start.line, edit.start.col, edit.end.line, edit.end.col);
            }
            if !edit.new_text.is_empty() {
                buf.insert_str(edit.start.line, edit.start.col, &edit.new_text);
            }
        }
        Some(buf.to_text())
    }
}

fn resolve_configuration_section(init_options: &Value, section: Option<&str>) -> Value {
    let Some(section) = section.map(str::trim).filter(|s| !s.is_empty()) else {
        return init_options.clone();
    };
    let mut cursor = init_options;
    for part in section.split('.') {
        match cursor.get(part) {
            Some(next) => cursor = next,
            None => return init_options.clone(),
        }
    }
    cursor.clone()
}
