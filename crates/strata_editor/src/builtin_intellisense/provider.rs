//! [`BuiltinLangProvider`] and top-level registration entry point.

use std::collections::HashSet;
use std::sync::Arc;

use crate::cursor::Position;
use crate::language::{
    CompletionItem, CompletionItemKind, CompletionProvider, DocumentSymbol, DocumentSymbolProvider,
    HoverInfo, HoverProvider, LanguageId, LanguageRegistry, ParameterInformation, RequestContext,
    SignatureHelp, SignatureHelpProvider, SignatureInformation, SymbolKind,
};

use super::catalog::{
    BuiltinEntry, CPP_BUILTINS, CPP_KEYWORDS, RUST_BUILTINS, RUST_KEYWORDS, TS_BUILTINS,
    TS_KEYWORDS,
};
use super::symbols::{
    extract_local_symbols, find_enclosing_call, identifier_at, identifier_prefix_at, LangFlavor,
};
use super::toml::TomlFallbackProvider;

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
/// (`python`, `cpp`, `c`, `rust`, `typescript`, `javascript`, `toml`) on `registry`.
pub fn register_builtin_intellisense_providers(registry: &LanguageRegistry) {
    crate::python_fallback::register_python_fallback_provider(registry);
    BuiltinLangProvider::cpp().register_all(registry);
    BuiltinLangProvider::c().register_all(registry);
    BuiltinLangProvider::rust().register_all(registry);
    BuiltinLangProvider::typescript().register_all(registry);
    BuiltinLangProvider::javascript().register_all(registry);
    TomlFallbackProvider::new().register_all(registry);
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
