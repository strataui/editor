//! Built-in pure-Rust fallback IntelliSense providers for C++, C, Rust, TypeScript,
//! and JavaScript (complementing [`crate::python_fallback::PythonFallbackProvider`]).
//!
//! Provides sub-millisecond local symbol extraction (functions, methods, structs, classes,
//! interfaces, enums, parameters, variables), language keywords, stdlib builtins, hover docs,
//! callable signature help with active parameter tracking, and document symbols — working
//! 100% in-process with zero external binaries when no LSP server is connected.

use std::collections::HashSet;
use std::sync::Arc;

use crate::cursor::Position;
use crate::language::{
    CompletionItem, CompletionItemKind, CompletionProvider, DocumentSymbol, DocumentSymbolProvider,
    HoverInfo, HoverProvider, LanguageId, LanguageRegistry, ParameterInformation, RequestContext,
    SignatureHelp, SignatureHelpProvider, SignatureInformation, SymbolKind,
};

struct BuiltinEntry {
    name: &'static str,
    kind: CompletionItemKind,
    signature: &'static str,
    params: &'static [&'static str],
    doc: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LangFlavor {
    Cpp,
    Rust,
    TypeScript,
}

/// Pure-Rust fallback IntelliSense provider for a C-family, Rust, or JS/TS language.
pub struct BuiltinLangProvider {
    lang_id: &'static str,
    flavor: LangFlavor,
    triggers: &'static [&'static str],
    keywords: &'static [&'static str],
    builtins: &'static [BuiltinEntry],
}

impl BuiltinLangProvider {
    pub fn cpp() -> Arc<Self> {
        Arc::new(Self {
            lang_id: "cpp",
            flavor: LangFlavor::Cpp,
            triggers: &[".", "->", "::", "<", "/"],
            keywords: CPP_KEYWORDS,
            builtins: CPP_BUILTINS,
        })
    }

    pub fn c() -> Arc<Self> {
        Arc::new(Self {
            lang_id: "c",
            flavor: LangFlavor::Cpp,
            triggers: &[".", "->", "<", "/"],
            keywords: CPP_KEYWORDS,
            builtins: CPP_BUILTINS,
        })
    }

    pub fn rust() -> Arc<Self> {
        Arc::new(Self {
            lang_id: "rust",
            flavor: LangFlavor::Rust,
            triggers: &[".", "::"],
            keywords: RUST_KEYWORDS,
            builtins: RUST_BUILTINS,
        })
    }

    pub fn typescript() -> Arc<Self> {
        Arc::new(Self {
            lang_id: "typescript",
            flavor: LangFlavor::TypeScript,
            triggers: &[".", "/", "@"],
            keywords: TS_KEYWORDS,
            builtins: TS_BUILTINS,
        })
    }

    pub fn javascript() -> Arc<Self> {
        Arc::new(Self {
            lang_id: "javascript",
            flavor: LangFlavor::TypeScript,
            triggers: &[".", "/", "@"],
            keywords: TS_KEYWORDS,
            builtins: TS_BUILTINS,
        })
    }

    pub fn register_all(self: &Arc<Self>, registry: &LanguageRegistry) {
        registry.register_completion_provider(Arc::clone(self) as Arc<dyn CompletionProvider>);
        registry.register_hover_provider(Arc::clone(self) as Arc<dyn HoverProvider>);
        registry
            .register_signature_help_provider(Arc::clone(self) as Arc<dyn SignatureHelpProvider>);
        registry.register_symbol_provider(Arc::clone(self) as Arc<dyn DocumentSymbolProvider>);
    }
}

/// Registers built-in pure-Rust fallback IntelliSense providers for **all** core languages
/// (`python`, `cpp`, `c`, `rust`, `typescript`, `javascript`) on `registry`.
pub fn register_builtin_intellisense_providers(registry: &LanguageRegistry) {
    crate::python_fallback::register_python_fallback_provider(registry);
    BuiltinLangProvider::cpp().register_all(registry);
    BuiltinLangProvider::c().register_all(registry);
    BuiltinLangProvider::rust().register_all(registry);
    BuiltinLangProvider::typescript().register_all(registry);
    BuiltinLangProvider::javascript().register_all(registry);
}

#[derive(Debug, Clone)]
struct LocalSym {
    name: String,
    kind: CompletionItemKind,
    symbol_kind: SymbolKind,
    signature: String,
    params: Vec<String>,
    line: usize,
    col: usize,
}

impl CompletionProvider for BuiltinLangProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new(self.lang_id)
    }

    fn trigger_sequences(&self) -> &'static [&'static str] {
        self.triggers
    }

    fn provide_completions(&self, text: &str, pos: Position) -> Vec<CompletionItem> {
        let prefix = identifier_prefix_at(text, pos);
        let prefix_lower = prefix.to_ascii_lowercase();
        let mut items = Vec::new();
        let mut seen = HashSet::new();

        // 1. Local file symbols (highest priority)
        for sym in extract_local_symbols(text, self.flavor) {
            if !prefix.is_empty() && !sym.name.to_ascii_lowercase().starts_with(&prefix_lower) {
                continue;
            }
            if !seen.insert(sym.name.clone()) {
                continue;
            }
            items.push(CompletionItem {
                label: sym.name.clone(),
                insert_text: sym.name,
                kind: sym.kind,
                detail: Some(sym.signature),
                documentation: None,
                sort_priority: 10,
            });
        }

        // 2. Language stdlib builtins
        for b in self.builtins {
            if !prefix.is_empty() && !b.name.to_ascii_lowercase().starts_with(&prefix_lower) {
                continue;
            }
            if !seen.insert(b.name.to_string()) {
                continue;
            }
            items.push(CompletionItem {
                label: b.name.to_string(),
                insert_text: b.name.to_string(),
                kind: b.kind,
                detail: Some(b.signature.to_string()),
                documentation: Some(b.doc.to_string()),
                sort_priority: 20,
            });
        }

        // 3. Language keywords
        for &kw in self.keywords {
            if !prefix.is_empty() && !kw.to_ascii_lowercase().starts_with(&prefix_lower) {
                continue;
            }
            if !seen.insert(kw.to_string()) {
                continue;
            }
            items.push(CompletionItem {
                label: kw.to_string(),
                insert_text: kw.to_string(),
                kind: CompletionItemKind::Keyword,
                detail: Some("keyword".to_string()),
                documentation: None,
                sort_priority: 30,
            });
        }

        items.sort_by(|a, b| {
            a.sort_priority
                .cmp(&b.sort_priority)
                .then_with(|| a.label.cmp(&b.label))
        });
        items
    }
}

impl HoverProvider for BuiltinLangProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new(self.lang_id)
    }

    fn provide_hover(&self, text: &str, pos: Position) -> Option<HoverInfo> {
        let (word, start_col, end_col) = identifier_at(text, pos)?;
        let range = Some((Position::new(pos.line, start_col), Position::new(pos.line, end_col)));

        if let Some(sym) = extract_local_symbols(text, self.flavor)
            .into_iter()
            .find(|s| s.name == word)
        {
            return Some(HoverInfo {
                title: sym.name,
                markdown: format!("```{}\n{}\n```", self.lang_id, sym.signature),
                range,
            });
        }
        if let Some(b) = self.builtins.iter().find(|b| b.name == word) {
            return Some(HoverInfo {
                title: b.name.to_string(),
                markdown: format!("```{}\n{}\n```\n\n{}", self.lang_id, b.signature, b.doc),
                range,
            });
        }
        if self.keywords.contains(&word.as_str()) {
            return Some(HoverInfo {
                title: word.clone(),
                markdown: format!("```{}\nkeyword {}\n```", self.lang_id, word),
                range,
            });
        }
        None
    }
}

impl SignatureHelpProvider for BuiltinLangProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new(self.lang_id)
    }

    fn provide_signature_help(
        &self,
        text: &str,
        pos: Position,
        _ctx: &RequestContext,
    ) -> Option<SignatureHelp> {
        let (callee, active_param) = find_enclosing_call(text, pos)?;

        if let Some(sym) = extract_local_symbols(text, self.flavor)
            .into_iter()
            .find(|s| {
                s.name == callee
                    && matches!(
                        s.kind,
                        CompletionItemKind::Function | CompletionItemKind::Method
                    )
            })
        {
            let clamped = if sym.params.is_empty() {
                None
            } else {
                Some(active_param.min(sym.params.len() - 1))
            };
            return Some(SignatureHelp {
                signatures: vec![SignatureInformation {
                    label: sym.signature,
                    documentation: None,
                    parameters: sym
                        .params
                        .into_iter()
                        .map(|p| ParameterInformation {
                            label: p,
                            documentation: None,
                        })
                        .collect(),
                    active_parameter: clamped,
                }],
                active_signature: 0,
                active_parameter: clamped,
            });
        }

        if let Some(b) = self.builtins.iter().find(|b| b.name == callee) {
            let clamped = if b.params.is_empty() {
                None
            } else {
                Some(active_param.min(b.params.len() - 1))
            };
            return Some(SignatureHelp {
                signatures: vec![SignatureInformation {
                    label: b.signature.to_string(),
                    documentation: Some(b.doc.to_string()),
                    parameters: b
                        .params
                        .iter()
                        .map(|p| ParameterInformation {
                            label: (*p).to_string(),
                            documentation: None,
                        })
                        .collect(),
                    active_parameter: clamped,
                }],
                active_signature: 0,
                active_parameter: clamped,
            });
        }

        None
    }
}

impl DocumentSymbolProvider for BuiltinLangProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new(self.lang_id)
    }

    fn provide_symbols(&self, text: &str) -> Vec<DocumentSymbol> {
        extract_local_symbols(text, self.flavor)
            .into_iter()
            .filter(|s| {
                matches!(
                    s.symbol_kind,
                    SymbolKind::Class
                        | SymbolKind::Struct
                        | SymbolKind::Enum
                        | SymbolKind::Interface
                        | SymbolKind::Trait
                        | SymbolKind::Function
                        | SymbolKind::Method
                )
            })
            .map(|s| DocumentSymbol {
                name: s.name,
                detail: Some(s.signature),
                kind: s.symbol_kind,
                start_line: s.line,
                end_line: s.line,
                selection_col: s.col,
                children: Vec::new(),
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Fast Local Symbol Scanner (C/C++, Rust, TypeScript/JavaScript)
// ---------------------------------------------------------------------------

fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn identifier_prefix_at(text: &str, pos: Position) -> String {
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

fn identifier_at(text: &str, pos: Position) -> Option<(String, usize, usize)> {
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

fn find_enclosing_call(text: &str, pos: Position) -> Option<(String, usize)> {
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
                let lhs = lhs
                    .trim_start_matches("mut ")
                    .trim_start_matches('&')
                    .trim_start_matches("...")
                    .trim_end_matches('?')
                    .trim();
                lhs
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

fn extract_local_symbols(text: &str, flavor: LangFlavor) -> Vec<LocalSym> {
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
            LangFlavor::Rust => {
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
                        push_param_vars(&mut out, &params, flavor, line_idx);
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
            LangFlavor::TypeScript => {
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
                        push_param_vars(&mut out, &params, flavor, line_idx);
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
            LangFlavor::Cpp => {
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
                    if !is_control && before.contains(' ') && (trimmed.contains('{') || trimmed.ends_with(')')) {
                        if let Some(name) = before
                            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                            .rfind(|s| !s.is_empty())
                        {
                            if name.chars().next().is_some_and(is_ident_start)
                                && !CPP_KEYWORDS.contains(&name)
                            {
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
                                push_param_vars(&mut out, &params, flavor, line_idx);
                            }
                        }
                    }
                }
            }
        }
    }
    out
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

// ---------------------------------------------------------------------------
// Language Keywords & Stdlib Builtins
// ---------------------------------------------------------------------------

const CPP_KEYWORDS: &[&str] = &[
    "auto", "bool", "break", "case", "catch", "char", "class", "const", "constexpr", "continue",
    "default", "delete", "do", "double", "else", "enum", "explicit", "extern", "false", "float",
    "for", "if", "inline", "int", "int32_t", "int64_t", "long", "namespace", "new", "noexcept",
    "nullptr", "operator", "override", "private", "protected", "public", "return", "short",
    "signed", "size_t", "sizeof", "static", "struct", "switch", "template", "this", "throw",
    "true", "try", "typedef", "typename", "uint16_t", "uint32_t", "uint64_t", "uint8_t", "union",
    "unsigned", "using", "virtual", "void", "volatile", "while",
];

const CPP_BUILTINS: &[BuiltinEntry] = &[
    BuiltinEntry {
        name: "vector",
        kind: CompletionItemKind::Class,
        signature: "template <class T> class std::vector",
        params: &[],
        doc: "Contiguous growable sequence container (`<vector>`).",
    },
    BuiltinEntry {
        name: "string",
        kind: CompletionItemKind::Class,
        signature: "class std::string",
        params: &[],
        doc: "Owned mutable character sequence (`<string>`).",
    },
    BuiltinEntry {
        name: "clamp",
        kind: CompletionItemKind::Function,
        signature: "constexpr const T& std::clamp(const T& v, const T& lo, const T& hi)",
        params: &["const T& v", "const T& lo", "const T& hi"],
        doc: "Clamps `v` into `[lo, hi]` (`<algorithm>`).",
    },
    BuiltinEntry {
        name: "sqrt",
        kind: CompletionItemKind::Function,
        signature: "double std::sqrt(double arg)",
        params: &["double arg"],
        doc: "Computes the square root of `arg` (`<cmath>`).",
    },
    BuiltinEntry {
        name: "printf",
        kind: CompletionItemKind::Function,
        signature: "int printf(const char* format, ...)",
        params: &["const char* format", "..."],
        doc: "Writes formatted output to `stdout` (`<stdio.h>`).",
    },
    BuiltinEntry {
        name: "snprintf",
        kind: CompletionItemKind::Function,
        signature: "int snprintf(char* buf, size_t size, const char* format, ...)",
        params: &["char* buf", "size_t size", "const char* format", "..."],
        doc: "Writes bounded formatted output into `buf` (`<stdio.h>`).",
    },
    BuiltinEntry {
        name: "memcpy",
        kind: CompletionItemKind::Function,
        signature: "void* memcpy(void* dest, const void* src, size_t n)",
        params: &["void* dest", "const void* src", "size_t n"],
        doc: "Copies `n` bytes from `src` to non-overlapping `dest` (`<string.h>`).",
    },
];

const RUST_KEYWORDS: &[&str] = &[
    "Self", "as", "async", "await", "bool", "break", "char", "const", "continue", "crate", "dyn",
    "else", "enum", "extern", "f32", "f64", "false", "fn", "for", "i16", "i32", "i64", "i8", "if",
    "impl", "in", "isize", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
    "self", "static", "str", "struct", "super", "trait", "true", "type", "u16", "u32", "u64", "u8",
    "unsafe", "use", "usize", "where", "while",
];

const RUST_BUILTINS: &[BuiltinEntry] = &[
    BuiltinEntry {
        name: "Vec",
        kind: CompletionItemKind::Struct,
        signature: "pub struct Vec<T>",
        params: &[],
        doc: "A contiguous growable array type (`std::vec::Vec`).",
    },
    BuiltinEntry {
        name: "String",
        kind: CompletionItemKind::Struct,
        signature: "pub struct String",
        params: &[],
        doc: "A UTF-8–encoded, growable string (`std::string::String`).",
    },
    BuiltinEntry {
        name: "Option",
        kind: CompletionItemKind::Enum,
        signature: "pub enum Option<T> { None, Some(T) }",
        params: &[],
        doc: "Represents an optional value.",
    },
    BuiltinEntry {
        name: "Result",
        kind: CompletionItemKind::Enum,
        signature: "pub enum Result<T, E> { Ok(T), Err(E) }",
        params: &[],
        doc: "Error-handling return type (`Ok` or `Err`).",
    },
    BuiltinEntry {
        name: "Arc",
        kind: CompletionItemKind::Struct,
        signature: "pub struct Arc<T: ?Sized>",
        params: &[],
        doc: "Thread-safe reference-counting pointer (`std::sync::Arc`).",
    },
    BuiltinEntry {
        name: "HashMap",
        kind: CompletionItemKind::Struct,
        signature: "pub struct HashMap<K, V>",
        params: &[],
        doc: "Hash map implemented with quadratic probing and SIMD lookup.",
    },
    BuiltinEntry {
        name: "println!",
        kind: CompletionItemKind::Function,
        signature: "macro_rules! println!($fmt:expr, ...)",
        params: &["fmt", "...args"],
        doc: "Prints formatted text to standard output with a trailing newline.",
    },
];

const TS_KEYWORDS: &[&str] = &[
    "any", "as", "async", "await", "boolean", "break", "case", "catch", "class", "const",
    "continue", "default", "else", "enum", "export", "extends", "false", "finally", "for", "from",
    "function", "if", "implements", "import", "in", "instanceof", "interface", "keyof", "let",
    "namespace", "never", "new", "null", "number", "private", "protected", "public", "readonly",
    "return", "static", "string", "super", "switch", "this", "throw", "true", "try", "type",
    "typeof", "undefined", "unknown", "var", "void", "while",
];

const TS_BUILTINS: &[BuiltinEntry] = &[
    BuiltinEntry {
        name: "Promise",
        kind: CompletionItemKind::Class,
        signature: "interface Promise<T>",
        params: &[],
        doc: "Represents the eventual completion or failure of an asynchronous operation.",
    },
    BuiltinEntry {
        name: "Array",
        kind: CompletionItemKind::Class,
        signature: "interface Array<T>",
        params: &[],
        doc: "Indexed mutable list type.",
    },
    BuiltinEntry {
        name: "Map",
        kind: CompletionItemKind::Class,
        signature: "interface Map<K, V>",
        params: &[],
        doc: "Key-value collection preserving insertion order.",
    },
    BuiltinEntry {
        name: "Set",
        kind: CompletionItemKind::Class,
        signature: "interface Set<T>",
        params: &[],
        doc: "Collection of unique values.",
    },
    BuiltinEntry {
        name: "Record",
        kind: CompletionItemKind::TypeParameter,
        signature: "type Record<K extends keyof any, T>",
        params: &[],
        doc: "Constructs an object type whose property keys are `K` and values are `T`.",
    },
    BuiltinEntry {
        name: "console",
        kind: CompletionItemKind::Module,
        signature: "declare var console: Console",
        params: &[],
        doc: "Standard runtime debugging console.",
    },
    BuiltinEntry {
        name: "JSON",
        kind: CompletionItemKind::Module,
        signature: "declare var JSON: JSON",
        params: &[],
        doc: "Intrinsic object providing `JSON.parse` and `JSON.stringify`.",
    },
    BuiltinEntry {
        name: "Math",
        kind: CompletionItemKind::Module,
        signature: "declare var Math: Math",
        params: &[],
        doc: "Intrinsic mathematical constants and functions.",
    },
];
