//! Thread-safe central [`LanguageRegistry`] mapping languages to syntax and intelligence providers.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use crate::cursor::Position;

use super::intelligence::{
    CodeAction, CodeActionProvider, ColorProvider, CompletionItem, CompletionProvider,
    DefinitionProvider, DetectedColor, DocumentSymbol, DocumentSymbolProvider, FormattingProvider,
    HoverInfo, HoverProvider, InlayHint, InlayHintProvider, RequestContext, SignatureHelp,
    SignatureHelpProvider, SourceLocation,
};
use super::syntax_provider::{PlainTextSyntaxProvider, SyntaxProvider, SyntaxProviderFactory};
use super::types::{LanguageConfig, LanguageId};

/// Dynamic central registry decoupling raw [`crate::CodeEditor`] from all language plugins.
///
/// Plugins register languages, file-extension mappings, syntax factories, completion/hover/symbol
/// providers, formatters, and color detectors at runtime (including live WASM plugins).
#[derive(Default)]
struct LanguageRegistryInner {
    configs: HashMap<LanguageId, LanguageConfig>,
    extension_map: HashMap<String, LanguageId>,
    filename_map: HashMap<String, LanguageId>,
    syntax_factories: HashMap<LanguageId, SyntaxProviderFactory>,
    completion_providers: HashMap<LanguageId, Vec<Arc<dyn CompletionProvider>>>,
    hover_providers: HashMap<LanguageId, Vec<Arc<dyn HoverProvider>>>,
    symbol_providers: HashMap<LanguageId, Vec<Arc<dyn DocumentSymbolProvider>>>,
    formatting_providers: HashMap<LanguageId, Arc<dyn FormattingProvider>>,
    definition_providers: HashMap<LanguageId, Vec<Arc<dyn DefinitionProvider>>>,
    signature_help_providers: HashMap<LanguageId, Vec<Arc<dyn SignatureHelpProvider>>>,
    code_action_providers: HashMap<LanguageId, Vec<Arc<dyn CodeActionProvider>>>,
    inlay_hint_providers: HashMap<LanguageId, Vec<Arc<dyn InlayHintProvider>>>,
    color_providers: Vec<Arc<dyn ColorProvider>>,
}

#[derive(Clone, Default)]
pub struct LanguageRegistry {
    inner: Arc<RwLock<LanguageRegistryInner>>,
}

impl LanguageRegistry {
    /// Creates an empty microkernel registry containing only `"plaintext"`.
    pub fn new() -> Self {
        let reg = Self::default();
        reg.register_language(
            LanguageConfig::plaintext(),
            Arc::new(|| Box::new(PlainTextSyntaxProvider::new())),
        );
        reg
    }

    /// Registers a language configuration and its [`SyntaxProvider`] factory.
    pub fn register_language(&self, config: LanguageConfig, factory: SyntaxProviderFactory) {
        let mut inner = self.inner.write().unwrap();
        let id = config.id.clone();
        for ext in &config.extensions {
            let clean = ext.trim().trim_start_matches('.').to_ascii_lowercase();
            if !clean.is_empty() {
                inner.extension_map.insert(clean, id.clone());
            }
        }
        for name in &config.filenames {
            inner.filename_map.insert(name.clone(), id.clone());
        }
        inner.configs.insert(id.clone(), config);
        inner.syntax_factories.insert(id, factory);
    }

    /// Unregisters a language (used when a dynamic plugin is disabled or uninstalled).
    pub fn unregister_language(&self, id: &LanguageId) {
        let mut inner = self.inner.write().unwrap();
        if id.as_str() == LanguageId::PLAINTEXT_STR {
            return;
        }
        inner.configs.remove(id);
        inner.syntax_factories.remove(id);
        inner.completion_providers.remove(id);
        inner.hover_providers.remove(id);
        inner.symbol_providers.remove(id);
        inner.formatting_providers.remove(id);
        inner.definition_providers.remove(id);
        inner.signature_help_providers.remove(id);
        inner.code_action_providers.remove(id);
        inner.inlay_hint_providers.remove(id);
        inner.extension_map.retain(|_, v| v != id);
        inner.filename_map.retain(|_, v| v != id);
    }

    /// Registers a completion (IntelliSense) provider for a language.
    pub fn prepend_completion_provider(&self, provider: Arc<dyn CompletionProvider>) {
        let mut inner = self.inner.write().unwrap();
        inner
            .completion_providers
            .entry(provider.language_id())
            .or_default()
            .insert(0, provider);
    }

    pub fn prepend_hover_provider(&self, provider: Arc<dyn HoverProvider>) {
        let mut inner = self.inner.write().unwrap();
        inner
            .hover_providers
            .entry(provider.language_id())
            .or_default()
            .insert(0, provider);
    }

    pub fn prepend_definition_provider(&self, provider: Arc<dyn DefinitionProvider>) {
        let mut inner = self.inner.write().unwrap();
        inner
            .definition_providers
            .entry(provider.language_id())
            .or_default()
            .insert(0, provider);
    }

    pub fn register_completion_provider(&self, provider: Arc<dyn CompletionProvider>) {
        let mut inner = self.inner.write().unwrap();
        inner
            .completion_providers
            .entry(provider.language_id())
            .or_default()
            .push(provider);
    }

    /// Registers a hover provider for a language.
    pub fn register_hover_provider(&self, provider: Arc<dyn HoverProvider>) {
        let mut inner = self.inner.write().unwrap();
        inner
            .hover_providers
            .entry(provider.language_id())
            .or_default()
            .push(provider);
    }

    /// Registers a document symbol provider (Outline + Breadcrumbs) for a language.
    pub fn register_symbol_provider(&self, provider: Arc<dyn DocumentSymbolProvider>) {
        let mut inner = self.inner.write().unwrap();
        inner
            .symbol_providers
            .entry(provider.language_id())
            .or_default()
            .push(provider);
    }

    /// Registers a formatting provider for a language.
    pub fn register_formatting_provider(&self, provider: Arc<dyn FormattingProvider>) {
        let mut inner = self.inner.write().unwrap();
        inner
            .formatting_providers
            .insert(provider.language_id(), provider);
    }

    /// Registers a Go-to-Definition provider (`F12` / `Ctrl+Click`) for a language.
    pub fn register_definition_provider(&self, provider: Arc<dyn DefinitionProvider>) {
        let mut inner = self.inner.write().unwrap();
        inner
            .definition_providers
            .entry(provider.language_id())
            .or_default()
            .push(provider);
    }

    /// Registers a Signature Help provider (`Ctrl+Shift+Space`) for a language.
    pub fn register_signature_help_provider(&self, provider: Arc<dyn SignatureHelpProvider>) {
        let mut inner = self.inner.write().unwrap();
        inner
            .signature_help_providers
            .entry(provider.language_id())
            .or_default()
            .push(provider);
    }

    /// Registers a Code Action / Quick Fix provider (`Ctrl+.`) for a language.
    pub fn register_code_action_provider(&self, provider: Arc<dyn CodeActionProvider>) {
        let mut inner = self.inner.write().unwrap();
        inner
            .code_action_providers
            .entry(provider.language_id())
            .or_default()
            .push(provider);
    }

    /// Registers an Inlay Hint provider for a language.
    pub fn register_inlay_hint_provider(&self, provider: Arc<dyn InlayHintProvider>) {
        let mut inner = self.inner.write().unwrap();
        inner
            .inlay_hint_providers
            .entry(provider.language_id())
            .or_default()
            .push(provider);
    }

    /// Registers an inline color detector (e.g., [`super::HexColorProvider`]).
    pub fn register_color_provider(&self, provider: Arc<dyn ColorProvider>) {
        let mut inner = self.inner.write().unwrap();
        inner.color_providers.push(provider);
    }

    /// Detects the registered [`LanguageId`] for a file path or filename, falling back to `"plaintext"`.
    pub fn detect_language(&self, path: &str) -> LanguageId {
        let inner = self.inner.read().unwrap();
        let base = path.rsplit(['/', '\\']).next().unwrap_or(path);
        if let Some(id) = inner.filename_map.get(base) {
            return id.clone();
        }
        if let Some((_, ext)) = base.rsplit_once('.') {
            let clean = ext.to_ascii_lowercase();
            if let Some(id) = inner.extension_map.get(&clean) {
                return id.clone();
            }
        }
        LanguageId::plaintext()
    }

    /// Returns the registered [`LanguageConfig`] for `id`, falling back to plaintext config.
    pub fn config_for(&self, id: &LanguageId) -> LanguageConfig {
        let inner = self.inner.read().unwrap();
        inner
            .configs
            .get(id)
            .cloned()
            .unwrap_or_else(LanguageConfig::plaintext)
    }

    /// Lists all registered languages sorted by display name.
    pub fn list_languages(&self) -> Vec<LanguageConfig> {
        let inner = self.inner.read().unwrap();
        let mut list: Vec<LanguageConfig> = inner.configs.values().cloned().collect();
        list.sort_by(|a, b| a.display_name.cmp(&b.display_name));
        list
    }

    /// Instantiates a fresh [`SyntaxProvider`] for `id`, falling back to [`PlainTextSyntaxProvider`].
    pub fn create_syntax_provider(&self, id: &LanguageId) -> Box<dyn SyntaxProvider> {
        let inner = self.inner.read().unwrap();
        if let Some(factory) = inner.syntax_factories.get(id) {
            factory()
        } else {
            Box::new(PlainTextSyntaxProvider::with_language_id(id.clone()))
        }
    }

    /// Returns the union of completion trigger sequences registered for `id`.
    pub fn completion_trigger_sequences(&self, id: &LanguageId) -> Vec<&'static str> {
        let providers = {
            let inner = self.inner.read().unwrap();
            inner
                .completion_providers
                .get(id)
                .cloned()
                .unwrap_or_default()
        };
        let mut out = Vec::new();
        for p in providers {
            for &seq in p.trigger_sequences() {
                if !out.contains(&seq) {
                    out.push(seq);
                }
            }
        }
        out
    }

    /// Queries all completion providers registered for `id`.
    pub fn provide_completions(
        &self,
        id: &LanguageId,
        text: &str,
        pos: Position,
    ) -> Vec<CompletionItem> {
        self.provide_completions_with_context(id, text, pos, &RequestContext::default())
    }

    /// Context-aware completion query passing document URI & workspace root to providers.
    pub fn provide_completions_with_context(
        &self,
        id: &LanguageId,
        text: &str,
        pos: Position,
        ctx: &RequestContext,
    ) -> Vec<CompletionItem> {
        let providers = {
            let inner = self.inner.read().unwrap();
            inner
                .completion_providers
                .get(id)
                .cloned()
                .unwrap_or_default()
        };
        let mut out = Vec::new();
        for p in providers {
            out.extend(p.provide_completions_with_context(text, pos, ctx));
        }
        out.sort_by(|a, b| {
            a.sort_priority
                .cmp(&b.sort_priority)
                .then_with(|| a.label.cmp(&b.label))
        });
        out
    }

    /// Queries hover providers registered for `id`, returning the first match.
    pub fn provide_hover(&self, id: &LanguageId, text: &str, pos: Position) -> Option<HoverInfo> {
        self.provide_hover_with_context(id, text, pos, &RequestContext::default())
    }

    /// Context-aware hover query passing document URI & workspace root to providers.
    pub fn provide_hover_with_context(
        &self,
        id: &LanguageId,
        text: &str,
        pos: Position,
        ctx: &RequestContext,
    ) -> Option<HoverInfo> {
        let providers = {
            let inner = self.inner.read().unwrap();
            inner.hover_providers.get(id).cloned().unwrap_or_default()
        };
        for p in providers {
            if let Some(info) = p.provide_hover_with_context(text, pos, ctx) {
                return Some(info);
            }
        }
        None
    }

    /// Queries Go-to-Definition providers registered for `id`.
    pub fn provide_definition(
        &self,
        id: &LanguageId,
        text: &str,
        pos: Position,
        ctx: &RequestContext,
    ) -> Vec<SourceLocation> {
        let providers = {
            let inner = self.inner.read().unwrap();
            inner
                .definition_providers
                .get(id)
                .cloned()
                .unwrap_or_default()
        };
        let mut out = Vec::new();
        for p in providers {
            out.extend(p.provide_definition(text, pos, ctx));
        }
        out
    }

    /// Queries Signature Help providers registered for `id`, returning the first match.
    pub fn provide_signature_help(
        &self,
        id: &LanguageId,
        text: &str,
        pos: Position,
        ctx: &RequestContext,
    ) -> Option<SignatureHelp> {
        let providers = {
            let inner = self.inner.read().unwrap();
            inner
                .signature_help_providers
                .get(id)
                .cloned()
                .unwrap_or_default()
        };
        for p in providers {
            if let Some(help) = p.provide_signature_help(text, pos, ctx) {
                return Some(help);
            }
        }
        None
    }

    /// Queries Code Action providers registered for `id`.
    pub fn provide_code_actions(
        &self,
        id: &LanguageId,
        text: &str,
        range: (Position, Position),
        ctx: &RequestContext,
    ) -> Vec<CodeAction> {
        let providers = {
            let inner = self.inner.read().unwrap();
            inner
                .code_action_providers
                .get(id)
                .cloned()
                .unwrap_or_default()
        };
        let mut out = Vec::new();
        for p in providers {
            out.extend(p.provide_code_actions(text, range, ctx));
        }
        out
    }

    /// Queries Inlay Hint providers registered for `id`.
    pub fn provide_inlay_hints(
        &self,
        id: &LanguageId,
        text: &str,
        range: (Position, Position),
        ctx: &RequestContext,
    ) -> Vec<InlayHint> {
        let providers = {
            let inner = self.inner.read().unwrap();
            inner
                .inlay_hint_providers
                .get(id)
                .cloned()
                .unwrap_or_default()
        };
        let mut out = Vec::new();
        for p in providers {
            out.extend(p.provide_inlay_hints(text, range, ctx));
        }
        out
    }

    /// Queries document symbol providers registered for `id`.
    pub fn provide_symbols(&self, id: &LanguageId, text: &str) -> Vec<DocumentSymbol> {
        self.provide_symbols_with_context(id, text, &RequestContext::default())
    }

    /// Context-aware document symbol query passing document URI & workspace root to providers.
    pub fn provide_symbols_with_context(
        &self,
        id: &LanguageId,
        text: &str,
        ctx: &RequestContext,
    ) -> Vec<DocumentSymbol> {
        let providers = {
            let inner = self.inner.read().unwrap();
            inner.symbol_providers.get(id).cloned().unwrap_or_default()
        };
        let mut out = Vec::new();
        for p in providers {
            out.extend(p.provide_symbols_with_context(text, ctx));
        }
        out
    }

    /// Formats document text via the registered formatter for `id`.
    pub fn format_document(&self, id: &LanguageId, text: &str, tab_size: usize) -> Option<String> {
        self.format_document_with_context(id, text, tab_size, &RequestContext::default())
    }

    /// Context-aware document formatting query passing document URI & workspace root.
    pub fn format_document_with_context(
        &self,
        id: &LanguageId,
        text: &str,
        tab_size: usize,
        ctx: &RequestContext,
    ) -> Option<String> {
        let provider = {
            let inner = self.inner.read().unwrap();
            inner.formatting_providers.get(id).cloned()
        }?;
        provider.format_document_with_context(text, tab_size, ctx)
    }

    /// Detects inline color literals across all registered [`ColorProvider`]s.
    pub fn provide_colors(&self, line_idx: usize, line_text: &str) -> Vec<DetectedColor> {
        let providers = {
            let inner = self.inner.read().unwrap();
            inner.color_providers.clone()
        };
        let mut out = Vec::new();
        for p in providers {
            out.extend(p.provide_colors(line_idx, line_text));
        }
        out
    }

    /// Registers the built-in pure-Rust Python fallback IntelliSense provider (keywords,
    /// stdlib builtins, and local file `def`/`class`/variable symbols) for completions,
    /// hover, signature help, and document symbols.
    pub fn register_python_fallback(&self) -> Arc<crate::python_fallback::PythonFallbackProvider> {
        crate::python_fallback::register_python_fallback_provider(self)
    }

    /// Registers built-in pure-Rust fallback IntelliSense providers for **all** core languages
    /// (`python`, `cpp`, `c`, `rust`, `typescript`, `javascript`) for completions, hover,
    /// signature help, and document symbols.
    pub fn register_builtin_intellisense(&self) {
        crate::builtin_intellisense::register_builtin_intellisense_providers(self);
    }
}
