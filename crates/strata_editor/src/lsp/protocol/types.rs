//! Core JSON-RPC 2.0 & LSP 3.17 message and capability types.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::language::{CompletionItem, TextEdit};

/// Negotiated LSP column position encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PositionEncoding {
    /// Standard LSP default: UTF-16 code units.
    #[default]
    Utf16,
    /// Negotiated UTF-8 byte offsets (`positionEncodings: ["utf-8", "utf-16"]`).
    Utf8,
}

/// Negotiated LSP text document synchronization mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TextDocumentSyncKind {
    None = 0,
    Full = 1,
    #[default]
    Incremental = 2,
}

/// Summary of capabilities negotiated during `initialize`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerCapabilitiesSummary {
    pub position_encoding: PositionEncoding,
    pub sync_kind: TextDocumentSyncKind,
    pub completion_triggers: Vec<String>,
    pub signature_help_triggers: Vec<String>,
    pub supports_hover: bool,
    pub supports_definition: bool,
    pub supports_signature_help: bool,
    pub supports_code_action: bool,
    pub supports_inlay_hint: bool,
    pub supports_document_symbol: bool,
    pub supports_formatting: bool,
}

/// Completion item carrying optional LSP `textEdit` and `additionalTextEdits` alongside
/// the core [`CompletionItem`] without changing [`CompletionItem`]'s struct layout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspCompletionItem {
    pub item: CompletionItem,
    pub text_edit: Option<TextEdit>,
    pub additional_text_edits: Vec<TextEdit>,
}

/// JSON-RPC 2.0 error object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    #[serde(default)]
    pub data: Option<Value>,
}

/// Decoded inbound JSON-RPC 2.0 message from a language server.
#[derive(Debug, Clone)]
pub enum JsonRpcMessage {
    Response {
        id: i64,
        result: Option<Value>,
        error: Option<JsonRpcError>,
    },
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Notification {
        method: String,
        params: Value,
    },
}

impl JsonRpcMessage {
    /// Parses a raw JSON value into a typed [`JsonRpcMessage`].
    pub fn from_value(v: Value) -> Result<Self, String> {
        let obj = v
            .as_object()
            .ok_or_else(|| "JSON-RPC message must be a JSON object".to_string())?;
        let has_method = obj.get("method").and_then(Value::as_str);
        let id = obj.get("id").cloned();

        match (has_method, id) {
            (Some(method), Some(req_id)) => Ok(Self::Request {
                id: req_id,
                method: method.to_string(),
                params: obj.get("params").cloned().unwrap_or(Value::Null),
            }),
            (Some(method), None) => Ok(Self::Notification {
                method: method.to_string(),
                params: obj.get("params").cloned().unwrap_or(Value::Null),
            }),
            (None, Some(resp_id)) => {
                let id_num = resp_id
                    .as_i64()
                    .or_else(|| resp_id.as_str().and_then(|s| s.parse::<i64>().ok()))
                    .ok_or_else(|| format!("Unsupported JSON-RPC response id: {resp_id}"))?;
                let error = match obj.get("error") {
                    Some(err_val) if !err_val.is_null() => {
                        serde_json::from_value::<JsonRpcError>(err_val.clone()).ok()
                    }
                    _ => None,
                };
                let result = obj.get("result").cloned();
                Ok(Self::Response {
                    id: id_num,
                    result,
                    error,
                })
            }
            (None, None) => Err("JSON-RPC message has neither 'method' nor 'id'".to_string()),
        }
    }
}

/// Builds a JSON-RPC 2.0 request payload.
pub fn encode_request(id: i64, method: &str, params: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    })
}

/// Builds a JSON-RPC 2.0 notification payload.
pub fn encode_notification(method: &str, params: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params,
    })
}

/// Builds a JSON-RPC 2.0 response payload (used to reply to server-initiated requests).
pub fn encode_response(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}
