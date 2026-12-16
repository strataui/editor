//! Pure-`std` JSON-RPC 2.0 & LSP 3.17 protocol types, URI helpers, snippet stripping,
//! and coordinate-accurate converters into `strata-editor` domain types.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::buffer::{
    byte_col_to_char_col, byte_col_to_utf16, char_col_to_byte_col, char_col_to_utf16,
    utf16_to_char_col, LineBuffer,
};
use crate::cursor::Position;
use crate::diagnostics::{DiagnosticSeverity, EditorDiagnostic};
use crate::language::{
    CodeAction, CompletionItem, CompletionItemKind, DocumentSymbol, HoverInfo, InlayHint,
    ParameterInformation, SignatureHelp, SignatureInformation, SourceLocation, SymbolKind,
    TextEdit, TextEditDelta,
};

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

/// Converts a filesystem path into a standards-compliant `file://` URI.
pub fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut encoded = String::with_capacity(raw.len() + 16);
    encoded.push_str("file://");
    if !raw.starts_with('/') {
        encoded.push('/');
    }
    for byte in raw.bytes() {
        let is_unreserved = byte.is_ascii_alphanumeric()
            || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~' | b':');
        if is_unreserved {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{:02X}", byte));
        }
    }
    encoded
}

/// Converts a `file://` URI back into a [`PathBuf`], percent-decoding UTF-8 sequences.
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path_part = if let Some(after_host) = rest.strip_prefix("localhost") {
        after_host
    } else {
        rest
    };
    let bytes = percent_decode(path_part);
    let mut s = String::from_utf8(bytes).ok()?;
    // Handle Windows drive URIs like `/C:/foo/bar`
    if s.len() >= 3
        && s.as_bytes()[0] == b'/'
        && s.as_bytes()[1].is_ascii_alphabetic()
        && s.as_bytes()[2] == b':'
    {
        s.remove(0);
    }
    Some(PathBuf::from(s))
}

fn percent_decode(input: &str) -> Vec<u8> {
    let raw = input.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' && i + 2 < raw.len() {
            if let (Some(hi), Some(lo)) = (hex_val(raw[i + 1]), hex_val(raw[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(raw[i]);
        i += 1;
    }
    out
}

#[inline]
fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Strips LSP snippet syntax (`$0`, `$1`, `${1:default}`, `${1|a,b|}`) into plain text.
pub fn strip_lsp_snippet(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            if matches!(next, b'$' | b'}' | b'\\') {
                out.push(next as char);
                i += 2;
                continue;
            }
        }
        if bytes[i] == b'$' && i + 1 < bytes.len() {
            if bytes[i + 1].is_ascii_digit() {
                i += 2;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                continue;
            }
            if bytes[i + 1] == b'{' {
                let mut depth = 1usize;
                let mut j = i + 2;
                let mut colon_pos = None;
                let mut pipe_pos = None;
                while j < bytes.len() && depth > 0 {
                    if bytes[j] == b'\\' && j + 1 < bytes.len() {
                        j += 2;
                        continue;
                    }
                    if bytes[j] == b'{' {
                        depth += 1;
                    } else if bytes[j] == b'}' {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    } else if depth == 1 && colon_pos.is_none() && pipe_pos.is_none() {
                        if bytes[j] == b':' {
                            colon_pos = Some(j);
                        } else if bytes[j] == b'|' {
                            pipe_pos = Some(j);
                        }
                    }
                    j += 1;
                }
                if depth == 0 {
                    if let Some(cpos) = colon_pos {
                        let inner = &input[cpos + 1..j];
                        out.push_str(&strip_lsp_snippet(inner));
                    } else if let Some(ppos) = pipe_pos {
                        let inner = &input[ppos + 1..j];
                        let first = inner
                            .trim_end_matches('|')
                            .split(',')
                            .next()
                            .unwrap_or("");
                        out.push_str(first);
                    }
                    i = j + 1;
                    continue;
                }
            }
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Converts a 0-indexed character [`Position`] into an LSP `{ line, character }` JSON object.
pub fn position_to_lsp(buf: &LineBuffer, pos: Position, encoding: PositionEncoding) -> Value {
    let character = match encoding {
        PositionEncoding::Utf16 => buf.char_col_to_utf16(pos.line, pos.col) as usize,
        PositionEncoding::Utf8 => buf.char_col_to_byte_col(pos.line, pos.col),
    };
    json!({
        "line": pos.line,
        "character": character,
    })
}

/// Converts an LSP `{ line, character }` JSON object into a 0-indexed character [`Position`].
pub fn lsp_to_position(
    buf: Option<&LineBuffer>,
    val: &Value,
    encoding: PositionEncoding,
) -> Option<Position> {
    let line = val.get("line")?.as_u64()? as usize;
    let raw_col = val.get("character")?.as_u64()? as u32;
    let col = match (buf, encoding) {
        (Some(b), PositionEncoding::Utf16) => b.utf16_to_char_col(line, raw_col),
        (Some(b), PositionEncoding::Utf8) => b.byte_col_to_char_col(line, raw_col as usize),
        (None, _) => raw_col as usize,
    };
    Some(Position::new(line, col))
}

/// Converts an LSP `Range` JSON object into `(start, end)` character [`Position`]s.
pub fn lsp_to_range(
    buf: Option<&LineBuffer>,
    val: &Value,
    encoding: PositionEncoding,
) -> Option<(Position, Position)> {
    let start = lsp_to_position(buf, val.get("start")?, encoding)?;
    let end = lsp_to_position(buf, val.get("end")?, encoding)?;
    Some((start, end))
}

/// Converts a [`TextEditDelta`] (whose `TextPoint` columns are UTF-8 byte offsets) into an
/// LSP incremental `TextDocumentContentChangeEvent` JSON value.
///
/// `before_buf` MUST reflect the document state immediately prior to applying `delta`.
pub fn text_edit_delta_to_lsp(
    before_buf: &LineBuffer,
    delta: &TextEditDelta,
    encoding: PositionEncoding,
) -> Value {
    let start_line = delta.start_position.row;
    let end_line = delta.old_end_position.row;
    let start_char = match encoding {
        PositionEncoding::Utf16 => before_buf
            .line(start_line)
            .map_or(0, |l| byte_col_to_utf16(l, delta.start_position.column))
            as usize,
        PositionEncoding::Utf8 => delta.start_position.column,
    };
    let end_char = match encoding {
        PositionEncoding::Utf16 => before_buf
            .line(end_line)
            .map_or(0, |l| byte_col_to_utf16(l, delta.old_end_position.column))
            as usize,
        PositionEncoding::Utf8 => delta.old_end_position.column,
    };
    json!({
        "range": {
            "start": { "line": start_line, "character": start_char },
            "end": { "line": end_line, "character": end_char },
        },
        "text": delta.inserted_text,
    })
}

/// Applies a [`TextEditDelta`] directly to a shadow [`LineBuffer`] to keep it in exact sync.
pub fn apply_delta_to_buffer(buf: &mut LineBuffer, delta: &TextEditDelta) {
    let start_line = delta
        .start_position
        .row
        .min(buf.line_count().saturating_sub(1));
    let end_line = delta
        .old_end_position
        .row
        .min(buf.line_count().saturating_sub(1));
    let start_col = buf
        .line(start_line)
        .map_or(0, |l| byte_col_to_char_col(l, delta.start_position.column));
    let end_col = buf
        .line(end_line)
        .map_or(0, |l| byte_col_to_char_col(l, delta.old_end_position.column));
    if (start_line, start_col) < (end_line, end_col) {
        buf.delete_range(start_line, start_col, end_line, end_col);
    }
    if !delta.inserted_text.is_empty() {
        buf.insert_str(start_line, start_col, &delta.inserted_text);
    }
}

/// Parses `InitializeResult.capabilities` into [`ServerCapabilitiesSummary`].
pub fn parse_server_capabilities(result: &Value) -> ServerCapabilitiesSummary {
    let caps = result.get("capabilities").unwrap_or(&Value::Null);
    let position_encoding = match caps.get("positionEncoding").and_then(Value::as_str) {
        Some("utf-8") => PositionEncoding::Utf8,
        _ => PositionEncoding::Utf16,
    };
    let sync_kind = match caps.get("textDocumentSync") {
        Some(Value::Number(n)) => match n.as_u64() {
            Some(0) => TextDocumentSyncKind::None,
            Some(1) => TextDocumentSyncKind::Full,
            _ => TextDocumentSyncKind::Incremental,
        },
        Some(Value::Object(obj)) => match obj.get("change").and_then(Value::as_u64) {
            Some(0) => TextDocumentSyncKind::None,
            Some(1) => TextDocumentSyncKind::Full,
            _ => TextDocumentSyncKind::Incremental,
        },
        _ => TextDocumentSyncKind::Incremental,
    };
    let completion_triggers = caps
        .get("completionProvider")
        .and_then(|p| p.get("triggerCharacters"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let signature_help_triggers = caps
        .get("signatureHelpProvider")
        .and_then(|p| p.get("triggerCharacters"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let is_enabled = |key: &str| match caps.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Object(_)) => true,
        _ => false,
    };

    ServerCapabilitiesSummary {
        position_encoding,
        sync_kind,
        completion_triggers,
        signature_help_triggers,
        supports_hover: is_enabled("hoverProvider"),
        supports_definition: is_enabled("definitionProvider"),
        supports_signature_help: is_enabled("signatureHelpProvider"),
        supports_code_action: is_enabled("codeActionProvider"),
        supports_inlay_hint: is_enabled("inlayHintProvider"),
        supports_document_symbol: is_enabled("documentSymbolProvider"),
        supports_formatting: is_enabled("documentFormattingProvider"),
    }
}

fn map_completion_kind(kind: Option<u64>) -> CompletionItemKind {
    match kind {
        Some(2) => CompletionItemKind::Method,
        Some(3) | Some(4) => CompletionItemKind::Function,
        Some(5) => CompletionItemKind::Field,
        Some(6) => CompletionItemKind::Variable,
        Some(7) => CompletionItemKind::Class,
        Some(22) => CompletionItemKind::Struct,
        Some(8) => CompletionItemKind::Interface,
        Some(9) => CompletionItemKind::Module,
        Some(10) => CompletionItemKind::Property,
        Some(13) | Some(20) => CompletionItemKind::Enum,
        Some(14) => CompletionItemKind::Keyword,
        Some(15) => CompletionItemKind::Snippet,
        Some(21) => CompletionItemKind::Constant,
        Some(25) => CompletionItemKind::TypeParameter,
        _ => CompletionItemKind::Text,
    }
}

fn extract_markup_string(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => Some(s.clone()),
        Value::Object(obj) => obj
            .get("value")
            .and_then(Value::as_str)
            .map(str::to_string),
        _ => None,
    }
}

fn parse_text_edit(
    val: &Value,
    buf: Option<&LineBuffer>,
    encoding: PositionEncoding,
) -> Option<TextEdit> {
    let range = val.get("range").or_else(|| val.get("replace"))?;
    let (start, end) = lsp_to_range(buf, range, encoding)?;
    let new_text = val.get("newText")?.as_str()?.to_string();
    Some(TextEdit {
        start,
        end,
        new_text,
    })
}

/// Parses an LSP `textDocument/completion` response (`CompletionItem[]` or `CompletionList`).
pub fn parse_completion_response(
    result: &Value,
    buf: Option<&LineBuffer>,
    encoding: PositionEncoding,
) -> Vec<LspCompletionItem> {
    let items_arr = match result {
        Value::Array(arr) => arr.as_slice(),
        Value::Object(obj) => obj
            .get("items")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]),
        _ => return Vec::new(),
    };

    let mut out = Vec::with_capacity(items_arr.len());
    for (idx, item) in items_arr.iter().enumerate() {
        let Some(label) = item.get("label").and_then(Value::as_str) else {
            continue;
        };
        let is_snippet = item
            .get("insertTextFormat")
            .and_then(Value::as_u64)
            .is_some_and(|f| f == 2);

        let text_edit = item
            .get("textEdit")
            .and_then(|te| parse_text_edit(te, buf, encoding))
            .map(|mut te| {
                if is_snippet {
                    te.new_text = strip_lsp_snippet(&te.new_text);
                }
                te
            });

        let raw_insert = text_edit
            .as_ref()
            .map(|te| te.new_text.clone())
            .or_else(|| {
                item.get("insertText")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| label.to_string());
        let insert_text = if is_snippet && text_edit.is_none() {
            strip_lsp_snippet(&raw_insert)
        } else {
            raw_insert
        };

        let additional_text_edits = item
            .get("additionalTextEdits")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| parse_text_edit(e, buf, encoding))
                    .collect()
            })
            .unwrap_or_default();

        let kind = map_completion_kind(item.get("kind").and_then(Value::as_u64));
        let detail = item
            .get("detail")
            .and_then(Value::as_str)
            .map(str::to_string);
        let documentation = item.get("documentation").and_then(extract_markup_string);
        let sort_priority = item
            .get("preselect")
            .and_then(Value::as_bool)
            .map_or((idx as u32).saturating_add(10), |pre| if pre { 0 } else { (idx as u32).saturating_add(10) });

        out.push(LspCompletionItem {
            item: CompletionItem {
                label: label.to_string(),
                insert_text,
                kind,
                detail,
                documentation,
                sort_priority,
            },
            text_edit,
            additional_text_edits,
        });
    }
    out
}

/// Parses an LSP `textDocument/hover` response into [`HoverInfo`].
pub fn parse_hover_response(
    result: &Value,
    buf: Option<&LineBuffer>,
    encoding: PositionEncoding,
) -> Option<HoverInfo> {
    let obj = result.as_object()?;
    let contents = obj.get("contents")?;
    let markdown = match contents {
        Value::String(s) => s.clone(),
        Value::Object(c) => {
            let val = c.get("value").and_then(Value::as_str).unwrap_or("");
            if let Some(lang) = c.get("language").and_then(Value::as_str) {
                format!("```{lang}\n{val}\n```")
            } else {
                val.to_string()
            }
        }
        Value::Array(arr) => arr
            .iter()
            .filter_map(|el| match el {
                Value::String(s) => Some(s.clone()),
                Value::Object(c) => {
                    let val = c.get("value").and_then(Value::as_str)?;
                    if let Some(lang) = c.get("language").and_then(Value::as_str) {
                        Some(format!("```{lang}\n{val}\n```"))
                    } else {
                        Some(val.to_string())
                    }
                }
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => return None,
    };
    if markdown.trim().is_empty() {
        return None;
    }
    let title = markdown
        .lines()
        .find(|l| !l.trim().is_empty() && !l.trim_start().starts_with("```"))
        .unwrap_or("Hover")
        .trim()
        .to_string();
    let range = obj
        .get("range")
        .and_then(|r| lsp_to_range(buf, r, encoding));
    Some(HoverInfo {
        title,
        markdown,
        range,
    })
}

/// Parses an LSP `textDocument/definition` response (`Location | Location[] | LocationLink[]`).
pub fn parse_definition_response(result: &Value) -> Vec<SourceLocation> {
    let parse_one = |v: &Value| -> Option<SourceLocation> {
        // LocationLink
        if let Some(uri) = v.get("targetUri").and_then(Value::as_str) {
            let range = v
                .get("targetSelectionRange")
                .or_else(|| v.get("targetRange"))?;
            let start = range.get("start")?;
            return Some(SourceLocation {
                uri: uri.to_string(),
                line: start.get("line")?.as_u64()? as usize,
                col: start.get("character")?.as_u64()? as usize,
            });
        }
        // Location
        let uri = v.get("uri").and_then(Value::as_str)?;
        let start = v.get("range")?.get("start")?;
        Some(SourceLocation {
            uri: uri.to_string(),
            line: start.get("line")?.as_u64()? as usize,
            col: start.get("character")?.as_u64()? as usize,
        })
    };

    match result {
        Value::Object(_) => parse_one(result).into_iter().collect(),
        Value::Array(arr) => arr.iter().filter_map(parse_one).collect(),
        _ => Vec::new(),
    }
}

/// Parses an LSP `textDocument/signatureHelp` response into [`SignatureHelp`].
pub fn parse_signature_help_response(result: &Value) -> Option<SignatureHelp> {
    let obj = result.as_object()?;
    let sigs_arr = obj.get("signatures")?.as_array()?;
    if sigs_arr.is_empty() {
        return None;
    }
    let mut signatures = Vec::with_capacity(sigs_arr.len());
    for sig in sigs_arr {
        let Some(label) = sig.get("label").and_then(Value::as_str) else {
            continue;
        };
        let documentation = sig.get("documentation").and_then(extract_markup_string);
        let active_parameter = sig
            .get("activeParameter")
            .and_then(Value::as_u64)
            .map(|n| n as usize);
        let parameters = sig
            .get("parameters")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|p| {
                        let p_label = match p.get("label")? {
                            Value::String(s) => s.clone(),
                            Value::Array(pair) if pair.len() == 2 => {
                                let s_u16 = pair[0].as_u64()? as u32;
                                let e_u16 = pair[1].as_u64()? as u32;
                                let s_ch = utf16_to_char_col(label, s_u16);
                                let e_ch = utf16_to_char_col(label, e_u16);
                                label
                                    .chars()
                                    .skip(s_ch)
                                    .take(e_ch.saturating_sub(s_ch))
                                    .collect()
                            }
                            _ => return None,
                        };
                        let p_doc = p.get("documentation").and_then(extract_markup_string);
                        Some(ParameterInformation {
                            label: p_label,
                            documentation: p_doc,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        signatures.push(SignatureInformation {
            label: label.to_string(),
            documentation,
            parameters,
            active_parameter,
        });
    }
    if signatures.is_empty() {
        return None;
    }
    let active_signature = obj
        .get("activeSignature")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or(0)
        .min(signatures.len().saturating_sub(1));
    let active_parameter = obj
        .get("activeParameter")
        .and_then(Value::as_u64)
        .map(|n| n as usize);
    Some(SignatureHelp {
        signatures,
        active_signature,
        active_parameter,
    })
}

/// Parses an LSP `textDocument/codeAction` response into [`CodeAction`]s for `target_uri`.
pub fn parse_code_actions_response(
    result: &Value,
    target_uri: &str,
    buf: Option<&LineBuffer>,
    encoding: PositionEncoding,
) -> Vec<CodeAction> {
    let Some(arr) = result.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in arr {
        let Some(title) = entry.get("title").and_then(Value::as_str) else {
            continue;
        };
        let kind = entry
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("quickfix")
            .to_string();
        let is_preferred = entry
            .get("isPreferred")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut edits = Vec::new();
        if let Some(ws_edit) = entry.get("edit") {
            if let Some(changes) = ws_edit.get("changes").and_then(Value::as_object) {
                if let Some(file_edits) = changes.get(target_uri).and_then(Value::as_array) {
                    for te in file_edits {
                        if let Some(parsed) = parse_text_edit(te, buf, encoding) {
                            edits.push(parsed);
                        }
                    }
                }
            }
            if let Some(doc_changes) = ws_edit.get("documentChanges").and_then(Value::as_array) {
                for dc in doc_changes {
                    let uri_match = dc
                        .get("textDocument")
                        .and_then(|td| td.get("uri"))
                        .and_then(Value::as_str)
                        .is_some_and(|u| u == target_uri);
                    if uri_match {
                        if let Some(file_edits) = dc.get("edits").and_then(Value::as_array) {
                            for te in file_edits {
                                if let Some(parsed) = parse_text_edit(te, buf, encoding) {
                                    edits.push(parsed);
                                }
                            }
                        }
                    }
                }
            }
        }
        out.push(CodeAction {
            title: title.to_string(),
            kind,
            is_preferred,
            edits,
        });
    }
    out
}

/// Parses an LSP `textDocument/inlayHint` response into [`InlayHint`]s.
pub fn parse_inlay_hints_response(
    result: &Value,
    buf: Option<&LineBuffer>,
    encoding: PositionEncoding,
) -> Vec<InlayHint> {
    let Some(arr) = result.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len());
    for entry in arr {
        let Some(pos) = entry
            .get("position")
            .and_then(|p| lsp_to_position(buf, p, encoding))
        else {
            continue;
        };
        let label = match entry.get("label") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(parts)) => parts
                .iter()
                .filter_map(|p| p.get("value").and_then(Value::as_str))
                .collect::<String>(),
            _ => continue,
        };
        if label.is_empty() {
            continue;
        }
        // LSP InlayHintKind: 1 = Type, 2 = Parameter
        let is_type = entry.get("kind").and_then(Value::as_u64) != Some(2);
        out.push(InlayHint {
            line: pos.line,
            col: pos.col,
            label,
            is_type,
        });
    }
    out
}

fn map_symbol_kind(kind: Option<u64>) -> SymbolKind {
    match kind {
        Some(1) => SymbolKind::File,
        Some(2) | Some(3) | Some(4) => SymbolKind::Module,
        Some(5) => SymbolKind::Class,
        Some(6) => SymbolKind::Method,
        Some(7) => SymbolKind::Property,
        Some(8) => SymbolKind::Field,
        Some(10) => SymbolKind::Enum,
        Some(11) => SymbolKind::Interface,
        Some(12) => SymbolKind::Function,
        Some(13) => SymbolKind::Variable,
        Some(14) => SymbolKind::Constant,
        Some(23) => SymbolKind::Struct,
        _ => SymbolKind::Variable,
    }
}

/// Parses an LSP `textDocument/documentSymbol` response (`DocumentSymbol[]` or `SymbolInformation[]`).
pub fn parse_document_symbols_response(
    result: &Value,
    buf: Option<&LineBuffer>,
    encoding: PositionEncoding,
) -> Vec<DocumentSymbol> {
    let Some(arr) = result.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|v| parse_one_symbol(v, buf, encoding))
        .collect()
}

fn parse_one_symbol(
    v: &Value,
    buf: Option<&LineBuffer>,
    encoding: PositionEncoding,
) -> Option<DocumentSymbol> {
    let name = v.get("name")?.as_str()?.to_string();
    let kind = map_symbol_kind(v.get("kind").and_then(Value::as_u64));
    let detail = v.get("detail").and_then(Value::as_str).map(str::to_string);

    let (start_line, end_line, selection_col) = if let Some(range) = v.get("range") {
        let (s, e) = lsp_to_range(buf, range, encoding)?;
        let sel_col = v
            .get("selectionRange")
            .and_then(|sr| lsp_to_range(buf, sr, encoding))
            .map_or(s.col, |(ss, _)| ss.col);
        (s.line, e.line, sel_col)
    } else {
        let loc_range = v.get("location").and_then(|l| l.get("range"))?;
        let (s, e) = lsp_to_range(buf, loc_range, encoding)?;
        (s.line, e.line, s.col)
    };

    let children = v
        .get("children")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|c| parse_one_symbol(c, buf, encoding))
                .collect()
        })
        .unwrap_or_default();

    Some(DocumentSymbol {
        name,
        detail,
        kind,
        start_line,
        end_line,
        selection_col,
        children,
    })
}

/// Parses an LSP `textDocument/formatting` response (`TextEdit[]`).
pub fn parse_formatting_edits(
    result: &Value,
    buf: Option<&LineBuffer>,
    encoding: PositionEncoding,
) -> Vec<TextEdit> {
    let Some(arr) = result.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|e| parse_text_edit(e, buf, encoding))
        .collect()
}

/// Parses an LSP `textDocument/publishDiagnostics` notification into `(uri, version, diagnostics)`.
pub fn parse_publish_diagnostics(
    params: &Value,
    buf: Option<&LineBuffer>,
    encoding: PositionEncoding,
) -> Option<(String, Option<i64>, Vec<EditorDiagnostic>)> {
    let uri = params.get("uri")?.as_str()?.to_string();
    let version = params.get("version").and_then(Value::as_i64);
    let arr = params.get("diagnostics")?.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for diag in arr {
        let Some((start, end)) = diag
            .get("range")
            .and_then(|r| lsp_to_range(buf, r, encoding))
        else {
            continue;
        };
        let message = diag
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        // LSP DiagnosticSeverity: 1 = Error, 2 = Warning, 3 = Information, 4 = Hint
        let severity = match diag.get("severity").and_then(Value::as_u64) {
            Some(1) => DiagnosticSeverity::Error,
            Some(2) => DiagnosticSeverity::Warning,
            Some(3) => DiagnosticSeverity::Info,
            Some(4) => DiagnosticSeverity::Hint,
            _ => DiagnosticSeverity::Error,
        };
        let code = match diag.get("code") {
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Number(n)) => Some(n.to_string()),
            _ => None,
        };
        let source = diag
            .get("source")
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut ed = EditorDiagnostic::new(start, end, severity, message);
        if let Some(c) = code {
            ed = ed.with_code(c);
        }
        if let Some(s) = source {
            ed = ed.with_source(s);
        }
        out.push(ed);
    }
    Some((uri, version, out))
}

/// Helper re-export for UTF-16 column conversion in tests & adapters.
#[allow(dead_code)]
pub fn char_col_for_lsp_line(line: &str, col: usize, encoding: PositionEncoding) -> usize {
    match encoding {
        PositionEncoding::Utf16 => char_col_to_utf16(line, col) as usize,
        PositionEncoding::Utf8 => char_col_to_byte_col(line, col),
    }
}
