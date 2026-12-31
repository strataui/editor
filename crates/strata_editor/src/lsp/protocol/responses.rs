//! LSP 3.17 response and notification parsers converting JSON payloads into domain types.

use serde_json::Value;

use crate::buffer::{utf16_to_char_col, LineBuffer};
use crate::diagnostics::{DiagnosticSeverity, EditorDiagnostic};
use crate::language::{
    CodeAction, CompletionItem, CompletionItemKind, DocumentSymbol, HoverInfo, InlayHint,
    ParameterInformation, SignatureHelp, SignatureInformation, SourceLocation, SymbolKind,
    TextEdit,
};

use super::types::{
    LspCompletionItem, PositionEncoding, ServerCapabilitiesSummary, TextDocumentSyncKind,
};
use super::uri_coords::{lsp_to_position, lsp_to_range, strip_lsp_snippet};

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
            .map_or((idx as u32).saturating_add(10), |pre| {
                if pre {
                    0
                } else {
                    (idx as u32).saturating_add(10)
                }
            });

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
    let range = obj
        .get("range")
        .and_then(|r| lsp_to_range(buf, r, encoding));
    Some(HoverInfo {
        title: String::new(),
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
