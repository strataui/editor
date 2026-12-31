//! Fast local symbol scanner for C/C++, Rust, and TypeScript/JavaScript.

use crate::cursor::Position;
use crate::language::{CompletionItemKind, SymbolKind};

use super::catalog::CPP_KEYWORDS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LangFlavor {
    Cpp,
    Rust,
    TypeScript,
}

#[derive(Debug, Clone)]
pub(super) struct LocalSym {
    pub(super) name: String,
    pub(super) kind: CompletionItemKind,
    pub(super) symbol_kind: SymbolKind,
    pub(super) signature: String,
    pub(super) params: Vec<String>,
    pub(super) line: usize,
    pub(super) col: usize,
}

fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

pub(super) fn identifier_prefix_at(text: &str, pos: Position) -> String {
    let Some(line) = text.split('\n').nth(pos.line) else {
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
    let line = text.split('\n').nth(pos.line)?;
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

pub(super) fn find_enclosing_call(text: &str, pos: Position) -> Option<(String, usize)> {
    let line = text.split('\n').nth(pos.line)?;
    let chars: Vec<char> = line.chars().collect();
    let end = pos.col.min(chars.len());
    let mut depth = 0i32;
    let mut commas = 0usize;
    let mut open_idx = None;
    for i in (0..end).rev() {
        match chars[i] {
            ')' | ']' | '}' => depth += 1,
            '(' => {
                if depth == 0 {
                    open_idx = Some(i);
                    break;
                }
                depth -= 1;
            }
            '[' | '{' if depth > 0 => depth -= 1,
            ',' if depth == 0 => commas += 1,
            _ => {}
        }
    }
    let mut name_end = open_idx?;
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
    Some((chars[name_start..name_end].iter().collect(), commas))
}

fn split_params(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    for ch in raw.chars() {
        match ch {
            '(' | '[' | '{' | '<' => {
                depth += 1;
                cur.push(ch);
            }
            ')' | ']' | '}' | '>' => {
                depth = (depth - 1).max(0);
                cur.push(ch);
            }
            ',' if depth == 0 => {
                let t = cur.trim();
                if !t.is_empty() {
                    out.push(t.to_string());
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    let t = cur.trim();
    if !t.is_empty() {
        out.push(t.to_string());
    }
    out
}

fn extract_ident_prefix(s: &str) -> Option<&str> {
    let s = s.trim_start();
    let end = s.find(|c: char| !is_ident_char(c)).unwrap_or(s.len());
    let name = &s[..end];
    if !name.is_empty() && name.chars().next().is_some_and(is_ident_start) {
        Some(name)
    } else {
        None
    }
}

fn push_param_vars(out: &mut Vec<LocalSym>, params: &[String], flavor: LangFlavor, line: usize) {
    for p in params {
        let name = match flavor {
            LangFlavor::Rust | LangFlavor::TypeScript => {
                let lhs = p.split([':', '=']).next().unwrap_or("").trim();
                lhs.trim_start_matches("mut ")
                    .trim_start_matches('&')
                    .trim_start_matches("...")
                    .trim_end_matches('?')
                    .trim()
            }
            LangFlavor::Cpp => {
                let before_eq = p.split('=').next().unwrap_or("").trim();
                before_eq
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .rfind(|s| !s.is_empty())
                    .unwrap_or("")
            }
        };
        if !name.is_empty()
            && name != "self"
            && name != "void"
            && name.chars().next().is_some_and(is_ident_start)
            && name.chars().all(is_ident_char)
        {
            out.push(LocalSym {
                name: name.to_string(),
                kind: CompletionItemKind::Variable,
                symbol_kind: SymbolKind::Variable,
                signature: format!("parameter {p}"),
                params: Vec::new(),
                line,
                col: 0,
            });
        }
    }
}

pub(super) fn extract_local_symbols(text: &str, flavor: LangFlavor) -> Vec<LocalSym> {
    let mut out = Vec::new();
    for (line_idx, raw) in text.split('\n').enumerate() {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with("/*")
            || trimmed.starts_with('*')
            || trimmed.starts_with('#')
        {
            continue;
        }
        let col = raw.len() - raw.trim_start().len();

        match flavor {
            LangFlavor::Rust => extract_rust_line_symbol(trimmed, line_idx, col, &mut out),
            LangFlavor::TypeScript => extract_ts_line_symbol(trimmed, line_idx, col, &mut out),
            LangFlavor::Cpp => extract_cpp_line_symbol(trimmed, line_idx, col, &mut out),
        }
    }
    out
}

fn extract_rust_line_symbol(trimmed: &str, line_idx: usize, col: usize, out: &mut Vec<LocalSym>) {
    let s = trimmed
        .strip_prefix("pub(crate) ")
        .or_else(|| trimmed.strip_prefix("pub "))
        .unwrap_or(trimmed);
    let s = s.strip_prefix("async ").unwrap_or(s);
    if let Some(rest) = s.strip_prefix("fn ") {
        if let Some(name) = extract_ident_prefix(rest) {
            let params = extract_paren_params(rest);
            let sig = trimmed.split('{').next().unwrap_or(trimmed).trim().to_string();
            out.push(LocalSym {
                name: name.to_string(),
                kind: CompletionItemKind::Function,
                symbol_kind: SymbolKind::Function,
                signature: sig,
                params: params.clone(),
                line: line_idx,
                col,
            });
            push_param_vars(out, &params, LangFlavor::Rust, line_idx);
        }
    } else if let Some(rest) = s.strip_prefix("struct ") {
        if let Some(name) = extract_ident_prefix(rest) {
            out.push(LocalSym {
                name: name.to_string(),
                kind: CompletionItemKind::Struct,
                symbol_kind: SymbolKind::Struct,
                signature: trimmed.split('{').next().unwrap_or(trimmed).trim().to_string(),
                params: Vec::new(),
                line: line_idx,
                col,
            });
        }
    } else if let Some(rest) = s.strip_prefix("enum ") {
        if let Some(name) = extract_ident_prefix(rest) {
            out.push(LocalSym {
                name: name.to_string(),
                kind: CompletionItemKind::Enum,
                symbol_kind: SymbolKind::Enum,
                signature: trimmed.split('{').next().unwrap_or(trimmed).trim().to_string(),
                params: Vec::new(),
                line: line_idx,
                col,
            });
        }
    } else if let Some(rest) = s.strip_prefix("trait ") {
        if let Some(name) = extract_ident_prefix(rest) {
            out.push(LocalSym {
                name: name.to_string(),
                kind: CompletionItemKind::Interface,
                symbol_kind: SymbolKind::Trait,
                signature: trimmed.split('{').next().unwrap_or(trimmed).trim().to_string(),
                params: Vec::new(),
                line: line_idx,
                col,
            });
        }
    } else if let Some(rest) = s.strip_prefix("let ") {
        let rest = rest.strip_prefix("mut ").unwrap_or(rest);
        if let Some(name) = extract_ident_prefix(rest) {
            out.push(LocalSym {
                name: name.to_string(),
                kind: CompletionItemKind::Variable,
                symbol_kind: SymbolKind::Variable,
                signature: trimmed.to_string(),
                params: Vec::new(),
                line: line_idx,
                col,
            });
        }
    }
}

fn extract_ts_line_symbol(trimmed: &str, line_idx: usize, col: usize, out: &mut Vec<LocalSym>) {
    let s = trimmed.strip_prefix("export ").unwrap_or(trimmed);
    let s = s.strip_prefix("default ").unwrap_or(s);
    let s = s.strip_prefix("async ").unwrap_or(s);
    if let Some(rest) = s.strip_prefix("function ") {
        if let Some(name) = extract_ident_prefix(rest) {
            let params = extract_paren_params(rest);
            let sig = trimmed.split('{').next().unwrap_or(trimmed).trim().to_string();
            out.push(LocalSym {
                name: name.to_string(),
                kind: CompletionItemKind::Function,
                symbol_kind: SymbolKind::Function,
                signature: sig,
                params: params.clone(),
                line: line_idx,
                col,
            });
            push_param_vars(out, &params, LangFlavor::TypeScript, line_idx);
        }
    } else if let Some(rest) = s.strip_prefix("class ") {
        if let Some(name) = extract_ident_prefix(rest) {
            out.push(LocalSym {
                name: name.to_string(),
                kind: CompletionItemKind::Class,
                symbol_kind: SymbolKind::Class,
                signature: trimmed.split('{').next().unwrap_or(trimmed).trim().to_string(),
                params: Vec::new(),
                line: line_idx,
                col,
            });
        }
    } else if let Some(rest) = s.strip_prefix("interface ") {
        if let Some(name) = extract_ident_prefix(rest) {
            out.push(LocalSym {
                name: name.to_string(),
                kind: CompletionItemKind::Interface,
                symbol_kind: SymbolKind::Interface,
                signature: trimmed.split('{').next().unwrap_or(trimmed).trim().to_string(),
                params: Vec::new(),
                line: line_idx,
                col,
            });
        }
    } else if let Some(rest) = s.strip_prefix("type ") {
        if let Some(name) = extract_ident_prefix(rest) {
            out.push(LocalSym {
                name: name.to_string(),
                kind: CompletionItemKind::TypeParameter,
                symbol_kind: SymbolKind::Struct,
                signature: trimmed.to_string(),
                params: Vec::new(),
                line: line_idx,
                col,
            });
        }
    } else if let Some(rest) = s
        .strip_prefix("const ")
        .or_else(|| s.strip_prefix("let "))
        .or_else(|| s.strip_prefix("var "))
    {
        if let Some(name) = extract_ident_prefix(rest) {
            out.push(LocalSym {
                name: name.to_string(),
                kind: CompletionItemKind::Variable,
                symbol_kind: SymbolKind::Variable,
                signature: trimmed.to_string(),
                params: Vec::new(),
                line: line_idx,
                col,
            });
        }
    }
}

fn extract_cpp_line_symbol(trimmed: &str, line_idx: usize, col: usize, out: &mut Vec<LocalSym>) {
    if let Some(rest) = trimmed.strip_prefix("struct ") {
        if let Some(name) = extract_ident_prefix(rest) {
            out.push(LocalSym {
                name: name.to_string(),
                kind: CompletionItemKind::Struct,
                symbol_kind: SymbolKind::Struct,
                signature: trimmed.split('{').next().unwrap_or(trimmed).trim().to_string(),
                params: Vec::new(),
                line: line_idx,
                col,
            });
        }
    } else if let Some(rest) = trimmed.strip_prefix("class ") {
        if let Some(name) = extract_ident_prefix(rest) {
            out.push(LocalSym {
                name: name.to_string(),
                kind: CompletionItemKind::Class,
                symbol_kind: SymbolKind::Class,
                signature: trimmed.split('{').next().unwrap_or(trimmed).trim().to_string(),
                params: Vec::new(),
                line: line_idx,
                col,
            });
        }
    } else if let Some(open) = trimmed.find('(') {
        let before = trimmed[..open].trim();
        let is_control = matches!(
            before.split_whitespace().next(),
            Some("if" | "for" | "while" | "switch" | "return" | "catch")
        );
        if !is_control && before.contains(' ') && (trimmed.contains('{') || trimmed.ends_with(')'))
        {
            if let Some(name) = before
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .rfind(|s| !s.is_empty())
            {
                if name.chars().next().is_some_and(is_ident_start) && !CPP_KEYWORDS.contains(&name) {
                    let params = extract_paren_params(&trimmed[open..]);
                    let sig = trimmed.split('{').next().unwrap_or(trimmed).trim().to_string();
                    out.push(LocalSym {
                        name: name.to_string(),
                        kind: CompletionItemKind::Function,
                        symbol_kind: SymbolKind::Function,
                        signature: sig,
                        params: params.clone(),
                        line: line_idx,
                        col,
                    });
                    push_param_vars(out, &params, LangFlavor::Cpp, line_idx);
                }
            }
        }
    }
}

fn extract_paren_params(s: &str) -> Vec<String> {
    let Some(open) = s.find('(') else {
        return Vec::new();
    };
    let rest = &s[open + 1..];
    let mut depth = 0i32;
    for (i, ch) in rest.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    return split_params(&rest[..i]);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    Vec::new()
}
