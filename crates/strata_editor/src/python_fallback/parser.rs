//! Lightweight Python source scanner helpers for local symbols, docstrings, and call context.

use crate::cursor::Position;
use crate::language::{CompletionItemKind, SymbolKind};

use super::builtins::PYTHON_KEYWORDS;

#[derive(Debug, Clone)]
pub(super) struct LocalPythonSymbol {
    pub(super) name: String,
    pub(super) kind: CompletionItemKind,
    pub(super) symbol_kind: SymbolKind,
    pub(super) detail: Option<String>,
    pub(super) signature: Option<String>,
    pub(super) params: Vec<String>,
    pub(super) doc: Option<String>,
    pub(super) line: usize,
    pub(super) col: usize,
    pub(super) parent_class: Option<String>,
}

fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn line_at(text: &str, line_idx: usize) -> Option<&str> {
    text.split('\n').nth(line_idx)
}

pub(super) fn identifier_prefix_at(text: &str, pos: Position) -> String {
    let Some(line) = line_at(text, pos.line) else {
        return String::new();
    };
    let chars: Vec<char> = line.chars().collect();
    let end = pos.col.min(chars.len());
    let mut start = end;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    chars[start..end].iter().collect()
}

pub(super) fn identifier_at(text: &str, pos: Position) -> Option<(String, usize, usize)> {
    let line = line_at(text, pos.line)?;
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut idx = pos.col.min(chars.len());
    if idx == chars.len() || !is_ident_char(chars[idx]) {
        if idx > 0 && is_ident_char(chars[idx - 1]) {
            idx -= 1;
        } else {
            return None;
        }
    }
    let mut start = idx;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_ident_char(chars[end]) {
        end += 1;
    }
    let word: String = chars[start..end].iter().collect();
    if word.chars().next().is_some_and(is_ident_start) {
        Some((word, start, end))
    } else {
        None
    }
}

/// Walks backwards from `pos` on the current line to locate an enclosing `callee(arg0, arg1`
/// call and returns `(callee_name, active_parameter_index)`.
pub(super) fn find_enclosing_call(text: &str, pos: Position) -> Option<(String, usize)> {
    let line = line_at(text, pos.line)?;
    let chars: Vec<char> = line.chars().collect();
    let end = pos.col.min(chars.len());
    let mut depth = 0i32;
    let mut commas = 0usize;
    let mut open_paren_idx = None;
    let mut in_single = false;
    let mut in_double = false;

    for i in (0..end).rev() {
        let ch = chars[i];
        if ch == '\'' && !in_double {
            in_single = !in_single;
            continue;
        }
        if ch == '"' && !in_single {
            in_double = !in_double;
            continue;
        }
        if in_single || in_double {
            continue;
        }
        match ch {
            ')' | ']' | '}' => depth += 1,
            '(' => {
                if depth == 0 {
                    open_paren_idx = Some(i);
                    break;
                }
                depth -= 1;
            }
            '[' | '{' => {
                if depth > 0 {
                    depth -= 1;
                }
            }
            ',' if depth == 0 => commas += 1,
            _ => {}
        }
    }

    let mut name_end = open_paren_idx?;
    while name_end > 0 && chars[name_end - 1].is_ascii_whitespace() {
        name_end -= 1;
    }
    let mut name_start = name_end;
    while name_start > 0 && is_ident_char(chars[name_start - 1]) {
        name_start -= 1;
    }
    if name_start == name_end {
        return None;
    }
    let callee: String = chars[name_start..name_end].iter().collect();
    Some((callee, commas))
}

fn split_params(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut in_single = false;
    let mut in_double = false;
    for ch in raw.chars() {
        if ch == '\'' && !in_double {
            in_single = !in_single;
            cur.push(ch);
            continue;
        }
        if ch == '"' && !in_single {
            in_double = !in_double;
            cur.push(ch);
            continue;
        }
        if !in_single && !in_double {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = (depth - 1).max(0),
                ',' if depth == 0 => {
                    let trimmed = cur.trim();
                    if !trimmed.is_empty() && trimmed != "/" && trimmed != "*" {
                        out.push(trimmed.to_string());
                    }
                    cur.clear();
                    continue;
                }
                _ => {}
            }
        }
        cur.push(ch);
    }
    let trimmed = cur.trim();
    if !trimmed.is_empty() && trimmed != "/" && trimmed != "*" {
        out.push(trimmed.to_string());
    }
    out
}

fn extract_docstring(lines: &[&str], def_line: usize, def_indent: usize) -> Option<String> {
    let next = lines.get(def_line + 1)?;
    let trimmed = next.trim();
    let indent = next.len() - next.trim_start().len();
    if indent <= def_indent {
        return None;
    }
    let quote = if trimmed.starts_with("\"\"\"") {
        "\"\"\""
    } else if trimmed.starts_with("'''") {
        "'''"
    } else {
        return None;
    };
    let rest = &trimmed[3..];
    if let Some(end_idx) = rest.find(quote) {
        return Some(rest[..end_idx].trim().to_string());
    }
    let mut doc = rest.to_string();
    for line in lines.iter().skip(def_line + 2).take(12) {
        if let Some(end_idx) = line.find(quote) {
            if !doc.is_empty() {
                doc.push('\n');
            }
            doc.push_str(line[..end_idx].trim());
            return Some(doc.trim().to_string());
        }
        if !doc.is_empty() {
            doc.push('\n');
        }
        doc.push_str(line.trim());
    }
    Some(doc.trim().to_string())
}

pub(super) fn extract_local_symbols(text: &str) -> Vec<LocalPythonSymbol> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut symbols = Vec::new();
    let mut class_stack: Vec<(usize, String)> = Vec::new();

    for (line_idx, raw_line) in lines.iter().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = raw_line.len() - raw_line.trim_start().len();
        while class_stack
            .last()
            .is_some_and(|(cls_indent, _)| indent <= *cls_indent)
        {
            class_stack.pop();
        }
        let enclosing_class = class_stack.last().map(|(_, name)| name.clone());

        if let Some(rest) = trimmed.strip_prefix("class ") {
            if let Some(name) = extract_class_symbol(
                &lines,
                trimmed,
                rest,
                line_idx,
                indent,
                enclosing_class,
                &mut symbols,
            ) {
                class_stack.push((indent, name));
            }
            continue;
        }

        if let Some(rest) = trimmed
            .strip_prefix("async def ")
            .or_else(|| trimmed.strip_prefix("def "))
        {
            extract_def_symbol(
                &lines,
                trimmed,
                rest,
                line_idx,
                indent,
                enclosing_class,
                &mut symbols,
            );
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix("import ") {
            extract_import_symbols(rest, line_idx, indent, &mut symbols);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("from ") {
            extract_from_import_symbols(rest, line_idx, indent, &mut symbols);
            continue;
        }

        extract_assignment_symbol(trimmed, line_idx, indent, enclosing_class, &mut symbols);
    }

    symbols
}

fn extract_class_symbol(
    lines: &[&str],
    trimmed: &str,
    rest: &str,
    line_idx: usize,
    indent: usize,
    enclosing_class: Option<String>,
    symbols: &mut Vec<LocalPythonSymbol>,
) -> Option<String> {
    let name_end = rest
        .find(|c: char| !is_ident_char(c))
        .unwrap_or(rest.len());
    let name = &rest[..name_end];
    if name.is_empty() || !name.chars().next().is_some_and(is_ident_start) {
        return None;
    }
    let header = trimmed.trim_end_matches(':').to_string();
    let doc = extract_docstring(lines, line_idx, indent);
    let col = indent + "class ".len();
    symbols.push(LocalPythonSymbol {
        name: name.to_string(),
        kind: CompletionItemKind::Class,
        symbol_kind: SymbolKind::Class,
        detail: Some(header.clone()),
        signature: Some(header),
        params: Vec::new(),
        doc,
        line: line_idx,
        col,
        parent_class: enclosing_class,
    });
    Some(name.to_string())
}

fn extract_def_symbol(
    lines: &[&str],
    trimmed: &str,
    rest: &str,
    line_idx: usize,
    indent: usize,
    enclosing_class: Option<String>,
    symbols: &mut Vec<LocalPythonSymbol>,
) {
    let name_end = rest
        .find(|c: char| !is_ident_char(c))
        .unwrap_or(rest.len());
    let name = &rest[..name_end];
    if name.is_empty() || !name.chars().next().is_some_and(is_ident_start) {
        return;
    }
    let params = rest[name_end..]
        .find('(')
        .and_then(|open| {
            let after_open = &rest[name_end + open + 1..];
            after_open
                .rfind(')')
                .map(|close| split_params(&after_open[..close]))
        })
        .unwrap_or_default();
    let sig = trimmed.trim_end_matches(':').to_string();
    let doc = extract_docstring(lines, line_idx, indent);
    let is_method = enclosing_class.is_some();
    let prefix_len = if trimmed.starts_with("async def ") {
        "async def ".len()
    } else {
        "def ".len()
    };
    symbols.push(LocalPythonSymbol {
        name: name.to_string(),
        kind: if is_method {
            CompletionItemKind::Method
        } else {
            CompletionItemKind::Function
        },
        symbol_kind: if is_method {
            SymbolKind::Method
        } else {
            SymbolKind::Function
        },
        detail: Some(sig.clone()),
        signature: Some(sig),
        params: params.clone(),
        doc,
        line: line_idx,
        col: indent + prefix_len,
        parent_class: enclosing_class.clone(),
    });
    // Also expose function parameters as local variable completions (e.g. `err`, `dt`)
    for param in &params {
        let p_name = param
            .trim_start_matches('*')
            .split([':', '='])
            .next()
            .unwrap_or("")
            .trim();
        if !p_name.is_empty()
            && p_name != "self"
            && p_name != "cls"
            && p_name.chars().next().is_some_and(is_ident_start)
            && p_name.chars().all(is_ident_char)
        {
            symbols.push(LocalPythonSymbol {
                name: p_name.to_string(),
                kind: CompletionItemKind::Variable,
                symbol_kind: SymbolKind::Variable,
                detail: Some(format!("parameter {param}")),
                signature: None,
                params: Vec::new(),
                doc: None,
                line: line_idx,
                col: indent + prefix_len,
                parent_class: enclosing_class.clone(),
            });
        }
    }
}

fn extract_import_symbols(
    rest: &str,
    line_idx: usize,
    indent: usize,
    symbols: &mut Vec<LocalPythonSymbol>,
) {
    for part in rest.split(',') {
        let p = part.trim();
        let bound = if let Some((_, alias)) = p.split_once(" as ") {
            alias.trim()
        } else {
            p.split('.').next().unwrap_or("").trim()
        };
        if !bound.is_empty() && bound.chars().all(is_ident_char) {
            symbols.push(LocalPythonSymbol {
                name: bound.to_string(),
                kind: CompletionItemKind::Module,
                symbol_kind: SymbolKind::Module,
                detail: Some(format!("module {p}")),
                signature: None,
                params: Vec::new(),
                doc: None,
                line: line_idx,
                col: indent,
                parent_class: None,
            });
        }
    }
}

fn extract_from_import_symbols(
    rest: &str,
    line_idx: usize,
    indent: usize,
    symbols: &mut Vec<LocalPythonSymbol>,
) {
    if let Some((pkg, imports)) = rest.split_once(" import ") {
        for part in imports.trim_matches(|c| c == '(' || c == ')').split(',') {
            let p = part.trim();
            let bound = if let Some((_, alias)) = p.split_once(" as ") {
                alias.trim()
            } else {
                p
            };
            if !bound.is_empty() && bound != "*" && bound.chars().all(is_ident_char) {
                symbols.push(LocalPythonSymbol {
                    name: bound.to_string(),
                    kind: CompletionItemKind::Variable,
                    symbol_kind: SymbolKind::Variable,
                    detail: Some(format!("from {} import {}", pkg.trim(), p)),
                    signature: None,
                    params: Vec::new(),
                    doc: None,
                    line: line_idx,
                    col: indent,
                    parent_class: None,
                });
            }
        }
    }
}

fn extract_assignment_symbol(
    trimmed: &str,
    line_idx: usize,
    indent: usize,
    enclosing_class: Option<String>,
    symbols: &mut Vec<LocalPythonSymbol>,
) {
    if let Some((lhs, rhs_or_ty)) = parse_python_assignment(trimmed) {
        if lhs.chars().next().is_some_and(is_ident_start)
            && lhs.chars().all(is_ident_char)
            && !PYTHON_KEYWORDS.iter().any(|(kw, _)| *kw == lhs)
        {
            let is_const = lhs.len() >= 2
                && lhs
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
            symbols.push(LocalPythonSymbol {
                name: lhs.to_string(),
                kind: if is_const {
                    CompletionItemKind::Constant
                } else {
                    CompletionItemKind::Variable
                },
                symbol_kind: if is_const {
                    SymbolKind::Constant
                } else {
                    SymbolKind::Variable
                },
                detail: Some(rhs_or_ty),
                signature: None,
                params: Vec::new(),
                doc: None,
                line: line_idx,
                col: indent,
                parent_class: enclosing_class,
            });
        }
    }
}

fn parse_python_assignment(trimmed: &str) -> Option<(&str, String)> {
    // Skip control statements that contain `:` or `=`
    for kw in [
        "if ", "elif ", "while ", "for ", "with ", "return ", "yield ", "assert ", "raise ",
        "except ",
    ] {
        if trimmed.starts_with(kw) {
            return None;
        }
    }
    // Check typed annotation `name: Type` or `name: Type = value`
    if let Some(colon_idx) = trimmed.find(':') {
        let before = trimmed[..colon_idx].trim();
        if !before.is_empty() && before.chars().all(is_ident_char) {
            let after = trimmed[colon_idx + 1..].trim();
            if !after.is_empty() {
                let ty = after.split('=').next().unwrap_or(after).trim();
                return Some((before, format!("{before}: {ty}")));
            }
        }
    }
    // Check plain assignment `name = value` (excluding `==`, `!=`, `<=`, `>=`)
    let bytes = trimmed.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'=' {
            let prev = if i > 0 { bytes[i - 1] } else { 0 };
            let next = bytes.get(i + 1).copied().unwrap_or(0);
            if next == b'='
                || matches!(prev, b'=' | b'!' | b'<' | b'>' | b'+' | b'-' | b'*' | b'/')
            {
                return None;
            }
            let lhs = trimmed[..i].trim();
            if !lhs.is_empty() && lhs.chars().all(is_ident_char) {
                return Some((lhs, trimmed.to_string()));
            }
            return None;
        }
    }
    None
}
