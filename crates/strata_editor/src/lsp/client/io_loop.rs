//! Background reader/writer thread lifecycle, handshake, shutdown, and inbound dispatch.

use std::io::BufReader;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;

use serde_json::{json, Value};

use crate::cursor::Position;
use crate::language::LanguageId;
use crate::lsp::protocol::{
    encode_notification, encode_request, encode_response, parse_code_actions_response,
    parse_completion_response, parse_definition_response, parse_document_symbols_response,
    parse_formatting_edits, parse_hover_response, parse_inlay_hints_response,
    parse_publish_diagnostics, parse_server_capabilities, parse_signature_help_response,
    path_to_file_uri, JsonRpcError, JsonRpcMessage,
};
use crate::lsp::transport::{read_lsp_message, write_lsp_message, LspIoTransport, LspProcessGuard};

use super::types::{
    LspClient, LspClientConfig, LspClientState, LspEvent, LspRequestKind, LspWakeupCallback,
    OutgoingCommand, PendingRequestMeta, SharedState,
};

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
    pub fn capabilities(&self) -> crate::lsp::protocol::ServerCapabilitiesSummary {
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

    pub(super) fn alloc_id(&self) -> i64 {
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

    pub(super) fn send_or_queue(&self, payload: Value) {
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
                handle_server_request(id, &method, &params, tx_out, init_options);
            }
            JsonRpcMessage::Notification { method, params } => {
                handle_notification(&method, &params, shared, tx_events, wakeup);
            }
            JsonRpcMessage::Response { id, result, error } => {
                handle_response(id, result, error, shared, tx_out, tx_events, wakeup);
            }
        }
    }
}

fn handle_server_request(
    id: Value,
    method: &str,
    params: &Value,
    tx_out: &mpsc::Sender<OutgoingCommand>,
    init_options: &Value,
) {
    // Auto-reply to standard server-initiated requests so clangd & rust-analyzer never stall.
    let reply = match method {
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

fn handle_notification(
    method: &str,
    params: &Value,
    shared: &Arc<Mutex<SharedState>>,
    tx_events: &mpsc::Sender<LspEvent>,
    wakeup: &Option<LspWakeupCallback>,
) {
    match method {
        "textDocument/publishDiagnostics" => {
            let parsed = {
                let st = shared.lock().unwrap();
                let uri_hint = params.get("uri").and_then(Value::as_str);
                let buf = uri_hint.and_then(|u| st.docs.get(u)).map(|d| &d.buffer);
                parse_publish_diagnostics(params, buf, st.capabilities.position_encoding)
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
    }
}

fn handle_response(
    id: i64,
    result: Option<Value>,
    error: Option<JsonRpcError>,
    shared: &Arc<Mutex<SharedState>>,
    tx_out: &mpsc::Sender<OutgoingCommand>,
    tx_events: &mpsc::Sender<LspEvent>,
    wakeup: &Option<LspWakeupCallback>,
) {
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
