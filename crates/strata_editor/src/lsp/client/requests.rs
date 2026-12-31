//! Outbound LSP document sync notifications and async/blocking feature requests.

use std::sync::mpsc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::buffer::LineBuffer;
use crate::cursor::Position;
use crate::diagnostics::EditorDiagnostic;
use crate::language::TextEditDelta;
use crate::lsp::protocol::{
    apply_delta_to_buffer, encode_notification, encode_request, position_to_lsp,
    text_edit_delta_to_lsp, TextDocumentSyncKind,
};

use super::types::{LspClient, LspRequestKind, PendingRequestMeta, ShadowDoc};

impl LspClient {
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

    /// Fires an asynchronous `textDocument/completion` request; results arrive as [`super::LspEvent::Completions`].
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

    /// Fires an asynchronous `textDocument/hover` request; results arrive as [`super::LspEvent::Hover`].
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

    /// Fires an asynchronous `textDocument/definition` request; results arrive as [`super::LspEvent::Definition`].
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

    /// Fires an asynchronous `textDocument/signatureHelp` request; results arrive as [`super::LspEvent::SignatureHelp`].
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

    /// Fires an asynchronous `textDocument/codeAction` request; results arrive as [`super::LspEvent::CodeActions`].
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

    /// Fires an asynchronous `textDocument/inlayHint` request; results arrive as [`super::LspEvent::InlayHints`].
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

    /// Fires an asynchronous `textDocument/documentSymbol` request; results arrive as [`super::LspEvent::DocumentSymbols`].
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

    /// Fires an asynchronous `textDocument/formatting` request; results arrive as [`super::LspEvent::Formatting`].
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

    /// Synchronous helper with bounded timeout used by [`super::LspLanguageAdapter`] trait implementations.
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
}
