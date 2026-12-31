//! [`PythonFallbackProvider`] implementation for completions, hover, signature help, and symbols.

use std::collections::HashSet;
use std::sync::Arc;

use crate::cursor::Position;
use crate::language::{
    CompletionItem, CompletionItemKind, CompletionProvider, DocumentSymbol, DocumentSymbolProvider,
    HoverInfo, HoverProvider, LanguageId, LanguageRegistry, ParameterInformation, RequestContext,
    SignatureHelp, SignatureHelpProvider, SignatureInformation, SymbolKind,
};

use super::builtins::{PYTHON_BUILTINS, PYTHON_KEYWORDS};
use super::parser::{extract_local_symbols, find_enclosing_call, identifier_at, identifier_prefix_at};

/// Lightweight pure-Rust Python IntelliSense provider (keywords, stdlib builtins, and
/// local file `def` / `class` / variable / `import` symbols) usable without any external
/// Python language server binary.
#[derive(Debug, Default)]
pub struct PythonFallbackProvider;

impl PythonFallbackProvider {
    pub fn new() -> Self {
        Self
    }

    /// Registers this provider for completions, hover, signature help, and document symbols
    /// on `registry` under [`LanguageId::new("python")`].
    pub fn register_all(self: &Arc<Self>, registry: &LanguageRegistry) {
        registry.register_completion_provider(Arc::clone(self) as Arc<dyn CompletionProvider>);
        registry.register_hover_provider(Arc::clone(self) as Arc<dyn HoverProvider>);
        registry.register_signature_help_provider(
            Arc::clone(self) as Arc<dyn SignatureHelpProvider>,
        );
        registry.register_symbol_provider(
            Arc::clone(self) as Arc<dyn DocumentSymbolProvider>,
        );
    }
}

/// Registers the built-in pure-Rust [`PythonFallbackProvider`] on `registry` for
/// `"python"` completions, hover, signature help, and document symbols.
pub fn register_python_fallback_provider(
    registry: &LanguageRegistry,
) -> Arc<PythonFallbackProvider> {
    let provider = Arc::new(PythonFallbackProvider::new());
    provider.register_all(registry);
    provider
}

impl CompletionProvider for PythonFallbackProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new("python")
    }

    fn trigger_characters(&self) -> &[char] {
        &['.', '@']
    }

    fn trigger_sequences(&self) -> &'static [&'static str] {
        &[".", "@"]
    }

    fn provide_completions(&self, text: &str, pos: Position) -> Vec<CompletionItem> {
        let prefix = identifier_prefix_at(text, pos);
        let prefix_lower = prefix.to_ascii_lowercase();
        let mut items = Vec::new();
        let mut seen = HashSet::new();

        // 1. Local file symbols (highest priority)
        let locals = extract_local_symbols(text);
        for sym in &locals {
            if !prefix.is_empty() && !sym.name.to_ascii_lowercase().starts_with(&prefix_lower) {
                continue;
            }
            if !seen.insert(sym.name.clone()) {
                continue;
            }
            items.push(CompletionItem {
                label: sym.name.clone(),
                insert_text: sym.name.clone(),
                kind: sym.kind,
                detail: sym.detail.clone().or_else(|| sym.signature.clone()),
                documentation: sym.doc.clone(),
                sort_priority: 10,
            });
        }

        // 2. Python stdlib builtins
        for b in PYTHON_BUILTINS {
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

        // 3. Python keywords
        for (kw, doc) in PYTHON_KEYWORDS {
            if !prefix.is_empty() && !kw.to_ascii_lowercase().starts_with(&prefix_lower) {
                continue;
            }
            if !seen.insert((*kw).to_string()) {
                continue;
            }
            items.push(CompletionItem {
                label: (*kw).to_string(),
                insert_text: (*kw).to_string(),
                kind: CompletionItemKind::Keyword,
                detail: Some("keyword".to_string()),
                documentation: Some((*doc).to_string()),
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

impl HoverProvider for PythonFallbackProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new("python")
    }

    fn provide_hover(&self, text: &str, pos: Position) -> Option<HoverInfo> {
        let (word, start_col, end_col) = identifier_at(text, pos)?;
        let range = Some((Position::new(pos.line, start_col), Position::new(pos.line, end_col)));

        // 1. Check local file symbols first
        let locals = extract_local_symbols(text);
        if let Some(sym) = locals.iter().find(|s| s.name == word) {
            let header = sym
                .signature
                .clone()
                .or_else(|| sym.detail.clone())
                .unwrap_or_else(|| sym.name.clone());
            let mut md = format!("```python\n{header}\n```");
            if let Some(ref doc) = sym.doc {
                md.push_str("\n\n");
                md.push_str(doc);
            }
            return Some(HoverInfo {
                title: sym.name.clone(),
                markdown: md,
                range,
            });
        }

        // 2. Check stdlib builtins
        if let Some(b) = PYTHON_BUILTINS.iter().find(|b| b.name == word) {
            return Some(HoverInfo {
                title: b.name.to_string(),
                markdown: format!("```python\n{}\n```\n\n{}", b.signature, b.doc),
                range,
            });
        }

        // 3. Check keywords
        if let Some((kw, doc)) = PYTHON_KEYWORDS.iter().find(|(kw, _)| *kw == word) {
            return Some(HoverInfo {
                title: (*kw).to_string(),
                markdown: format!("```python\nkeyword {kw}\n```\n\n{doc}"),
                range,
            });
        }

        None
    }
}

impl SignatureHelpProvider for PythonFallbackProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new("python")
    }

    fn provide_signature_help(
        &self,
        text: &str,
        pos: Position,
        _ctx: &RequestContext,
    ) -> Option<SignatureHelp> {
        let (callee, active_param) = find_enclosing_call(text, pos)?;
        let locals = extract_local_symbols(text);

        // 1. Check local functions / methods
        if let Some(sym) = locals.iter().find(|s| {
            s.name == callee
                && matches!(
                    s.kind,
                    CompletionItemKind::Function | CompletionItemKind::Method
                )
        }) {
            let label = sym
                .signature
                .clone()
                .unwrap_or_else(|| format!("{}({})", sym.name, sym.params.join(", ")));
            let clamped = if sym.params.is_empty() {
                None
            } else {
                Some(active_param.min(sym.params.len().saturating_sub(1)))
            };
            return Some(SignatureHelp {
                signatures: vec![SignatureInformation {
                    label,
                    documentation: sym.doc.clone(),
                    parameters: sym
                        .params
                        .iter()
                        .map(|p| ParameterInformation {
                            label: p.clone(),
                            documentation: None,
                        })
                        .collect(),
                    active_parameter: clamped,
                }],
                active_signature: 0,
                active_parameter: clamped,
            });
        }

        // 2. Check local classes (use their `__init__` parameters if defined)
        if let Some(cls) = locals
            .iter()
            .find(|s| s.name == callee && s.kind == CompletionItemKind::Class)
        {
            let init_sym = locals.iter().find(|s| {
                s.name == "__init__" && s.parent_class.as_deref() == Some(cls.name.as_str())
            });
            let params: Vec<String> = init_sym
                .map(|init| {
                    init.params
                        .iter()
                        .filter(|p| p.trim() != "self" && !p.trim().starts_with("self:"))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            let label = format!("{}({})", cls.name, params.join(", "));
            let clamped = if params.is_empty() {
                None
            } else {
                Some(active_param.min(params.len().saturating_sub(1)))
            };
            return Some(SignatureHelp {
                signatures: vec![SignatureInformation {
                    label,
                    documentation: cls
                        .doc
                        .clone()
                        .or_else(|| init_sym.and_then(|i| i.doc.clone())),
                    parameters: params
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

        // 3. Check stdlib builtins
        if let Some(b) = PYTHON_BUILTINS.iter().find(|b| b.name == callee) {
            let clamped = if b.params.is_empty() {
                None
            } else {
                Some(active_param.min(b.params.len().saturating_sub(1)))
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

impl DocumentSymbolProvider for PythonFallbackProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new("python")
    }

    fn provide_symbols(&self, text: &str) -> Vec<DocumentSymbol> {
        let locals = extract_local_symbols(text);
        let mut top_level: Vec<DocumentSymbol> = Vec::new();
        for sym in locals {
            if matches!(
                sym.symbol_kind,
                SymbolKind::Class | SymbolKind::Function | SymbolKind::Method
            ) {
                let doc_sym = DocumentSymbol {
                    name: sym.name,
                    detail: sym.detail.or(sym.signature),
                    kind: sym.symbol_kind,
                    start_line: sym.line,
                    end_line: sym.line,
                    selection_col: sym.col,
                    children: Vec::new(),
                };
                if let Some(ref cls_name) = sym.parent_class {
                    if let Some(parent) = top_level
                        .iter_mut()
                        .rev()
                        .find(|p| p.kind == SymbolKind::Class && &p.name == cls_name)
                    {
                        parent.children.push(doc_sym);
                        continue;
                    }
                }
                top_level.push(doc_sym);
            }
        }
        top_level
    }
}
