//! Language intelligence domain models and provider traits (completions, hover, symbols, LSP, colors).

use serde::{Deserialize, Serialize};

use crate::cursor::Position;

use super::types::LanguageId;

/// Kind of completion item shown in the IntelliSense popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CompletionItemKind {
    Function,
    Method,
    Class,
    Struct,
    Enum,
    Interface,
    Field,
    Variable,
    Constant,
    Module,
    Keyword,
    Snippet,
    Property,
    TypeParameter,
    Text,
}

impl CompletionItemKind {
    pub const fn short_badge(self) -> &'static str {
        match self {
            Self::Function | Self::Method => "fn",
            Self::Class => "cl",
            Self::Struct => "st",
            Self::Enum => "en",
            Self::Interface => "tr",
            Self::Field | Self::Property => "fd",
            Self::Variable => "vr",
            Self::Constant => "cn",
            Self::Module => "md",
            Self::Keyword => "kw",
            Self::Snippet => "sn",
            Self::TypeParameter => "ty",
            Self::Text => "tx",
        }
    }
}

/// One autocomplete suggestion returned by a language plugin or LSP server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletionItem {
    pub label: String,
    pub insert_text: String,
    pub kind: CompletionItemKind,
    pub detail: Option<String>,
    pub documentation: Option<String>,
    pub sort_priority: u32,
}

/// Rich hover documentation returned for a symbol under the pointer or cursor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoverInfo {
    pub title: String,
    pub markdown: String,
    pub range: Option<(Position, Position)>,
}

/// Source location returned by Go-to-Definition and Find References.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceLocation {
    pub uri: String,
    pub line: usize,
    pub col: usize,
}

/// Document outline / breadcrumb symbol kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SymbolKind {
    File,
    Module,
    Struct,
    Enum,
    Interface,
    Trait,
    Impl,
    Function,
    Method,
    Field,
    Constant,
    Variable,
    Class,
    Property,
}

impl SymbolKind {
    pub const fn badge(self) -> &'static str {
        match self {
            Self::File => "F",
            Self::Module => "M",
            Self::Struct | Self::Class => "S",
            Self::Enum => "E",
            Self::Interface | Self::Trait => "T",
            Self::Impl => "()",
            Self::Function | Self::Method => "fn",
            Self::Field | Self::Property => "f",
            Self::Constant => "C",
            Self::Variable => "v",
        }
    }
}

/// Hierarchical symbol in a document (powers Breadcrumbs, Outline view, and `@` Quick Open).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentSymbol {
    pub name: String,
    pub detail: Option<String>,
    pub kind: SymbolKind,
    pub start_line: usize,
    pub end_line: usize,
    pub selection_col: usize,
    pub children: Vec<DocumentSymbol>,
}

/// Detected inline color literal (e.g. `#047857`, `rgb(34, 211, 238)`) for swatch rendering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedColor {
    pub line: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub css_color: String,
}

/// Single text replacement edit returned by code actions or formatters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextEdit {
    pub start: Position,
    pub end: Position,
    pub new_text: String,
}

/// Quick-fix or refactor action surfaced via the Code Action lightbulb (`Ctrl+.`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeAction {
    pub title: String,
    pub kind: String,
    pub is_preferred: bool,
    pub edits: Vec<TextEdit>,
}

/// Inline type or parameter hint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlayHint {
    pub line: usize,
    pub col: usize,
    pub label: String,
    pub is_type: bool,
}

/// Document & workspace context passed into intelligence providers for multi-file, header,
/// and crate resolution.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RequestContext {
    /// Document URI (e.g. `"file:///workspace/src/main.cpp"`).
    pub uri: Option<String>,
    /// Workspace root directory path or URI (e.g. `"/workspace"` or `"file:///workspace"`).
    pub workspace_root: Option<String>,
    /// Monotonic document revision counter synchronized with `textDocument/didChange`.
    pub version: u64,
    /// Optional language identifier override.
    pub language_id: Option<LanguageId>,
    /// Optional trigger character or sequence that initiated this request (e.g. `"."`, `"->"`, `"::"`).
    pub trigger_character: Option<String>,
}

impl RequestContext {
    pub fn new(uri: impl Into<String>, workspace_root: impl Into<String>) -> Self {
        Self {
            uri: Some(uri.into()),
            workspace_root: Some(workspace_root.into()),
            version: 0,
            language_id: None,
            trigger_character: None,
        }
    }

    pub fn with_version(mut self, version: u64) -> Self {
        self.version = version;
        self
    }

    pub fn with_language_id(mut self, id: LanguageId) -> Self {
        self.language_id = Some(id);
        self
    }

    pub fn with_trigger(mut self, trigger: impl Into<String>) -> Self {
        self.trigger_character = Some(trigger.into());
        self
    }
}

/// Single parameter description inside a [`SignatureInformation`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParameterInformation {
    pub label: String,
    pub documentation: Option<String>,
}

/// Single callable overload signature shown in the Signature Help popup (`Ctrl+Shift+Space`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureInformation {
    pub label: String,
    pub documentation: Option<String>,
    pub parameters: Vec<ParameterInformation>,
    pub active_parameter: Option<usize>,
}

/// Active function/method signature help returned by a [`SignatureHelpProvider`] or LSP server.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SignatureHelp {
    pub signatures: Vec<SignatureInformation>,
    pub active_signature: usize,
    pub active_parameter: Option<usize>,
}

/// Pluggable IntelliSense completion provider (in-process language plugin, WASM, or LSP bridge).
pub trait CompletionProvider: Send + Sync {
    fn language_id(&self) -> LanguageId;
    fn trigger_characters(&self) -> &[char] {
        &['.', ':', '/']
    }
    /// Multi-character or single-character trigger sequences (e.g. `[".", "->", "::", "<", "/"]`).
    fn trigger_sequences(&self) -> &'static [&'static str] {
        &[".", "::", "/"]
    }
    fn provide_completions(&self, text: &str, pos: Position) -> Vec<CompletionItem>;
    /// Context-aware completion query carrying document URI and workspace root.
    /// Defaults to [`Self::provide_completions`] for backwards compatibility.
    fn provide_completions_with_context(
        &self,
        text: &str,
        pos: Position,
        _ctx: &RequestContext,
    ) -> Vec<CompletionItem> {
        self.provide_completions(text, pos)
    }
}

/// Pluggable hover documentation provider.
pub trait HoverProvider: Send + Sync {
    fn language_id(&self) -> LanguageId;
    fn provide_hover(&self, text: &str, pos: Position) -> Option<HoverInfo>;
    /// Context-aware hover query carrying document URI and workspace root.
    fn provide_hover_with_context(
        &self,
        text: &str,
        pos: Position,
        _ctx: &RequestContext,
    ) -> Option<HoverInfo> {
        self.provide_hover(text, pos)
    }
}

/// Pluggable Go-to-Definition provider (`F12` / `Ctrl+Click` -> [`SourceLocation`]).
pub trait DefinitionProvider: Send + Sync {
    fn language_id(&self) -> LanguageId;
    fn provide_definition(
        &self,
        text: &str,
        pos: Position,
        ctx: &RequestContext,
    ) -> Vec<SourceLocation>;
}

/// Pluggable Signature Help provider (`Ctrl+Shift+Space` / `(` / `,`).
pub trait SignatureHelpProvider: Send + Sync {
    fn language_id(&self) -> LanguageId;
    fn trigger_characters(&self) -> &[char] {
        &['(', ',']
    }
    fn provide_signature_help(
        &self,
        text: &str,
        pos: Position,
        ctx: &RequestContext,
    ) -> Option<SignatureHelp>;
}

/// Pluggable Code Action / Quick Fix provider (`Ctrl+.` -> [`CodeAction`]).
pub trait CodeActionProvider: Send + Sync {
    fn language_id(&self) -> LanguageId;
    fn provide_code_actions(
        &self,
        text: &str,
        range: (Position, Position),
        ctx: &RequestContext,
    ) -> Vec<CodeAction>;
}

/// Pluggable Inlay Hint provider (inline type & parameter annotations).
pub trait InlayHintProvider: Send + Sync {
    fn language_id(&self) -> LanguageId;
    fn provide_inlay_hints(
        &self,
        text: &str,
        range: (Position, Position),
        ctx: &RequestContext,
    ) -> Vec<InlayHint>;
}

/// Pluggable document symbol provider (Outline + Breadcrumbs).
pub trait DocumentSymbolProvider: Send + Sync {
    fn language_id(&self) -> LanguageId;
    fn provide_symbols(&self, text: &str) -> Vec<DocumentSymbol>;
    /// Context-aware document symbol query carrying document URI and workspace root.
    fn provide_symbols_with_context(
        &self,
        text: &str,
        _ctx: &RequestContext,
    ) -> Vec<DocumentSymbol> {
        self.provide_symbols(text)
    }
}

/// Pluggable inline color literal detector (renders inline 10x10 color swatches in viewport).
pub trait ColorProvider: Send + Sync {
    fn provide_colors(&self, line_idx: usize, line_text: &str) -> Vec<DetectedColor>;
}

/// Pluggable formatting provider.
pub trait FormattingProvider: Send + Sync {
    fn language_id(&self) -> LanguageId;
    fn format_document(&self, text: &str, tab_size: usize) -> Option<String>;
    /// Context-aware formatting query carrying document URI and workspace root.
    fn format_document_with_context(
        &self,
        text: &str,
        tab_size: usize,
        _ctx: &RequestContext,
    ) -> Option<String> {
        self.format_document(text, tab_size)
    }
}

/// Default CSS/Hex inline color detector (`#rgb`, `#rrggbb`, `#rrggbbaa`) usable by any language plugin.
#[derive(Debug, Clone, Default)]
pub struct HexColorProvider;

impl ColorProvider for HexColorProvider {
    fn provide_colors(&self, line_idx: usize, line_text: &str) -> Vec<DetectedColor> {
        let mut out = Vec::new();
        let chars: Vec<char> = line_text.chars().collect();
        let mut i = 0usize;
        while i < chars.len() {
            if chars[i] == '#' {
                // Only match color literals inside quotes, CSS values, or after whitespace/punctuation
                let prev_ok = i == 0
                    || matches!(
                        chars[i - 1],
                        '"' | '\'' | ' ' | '\t' | ':' | '(' | ',' | '['
                    );
                if prev_ok {
                    let start = i;
                    let mut j = i + 1;
                    while j < chars.len() && chars[j].is_ascii_hexdigit() {
                        j += 1;
                    }
                    let hex_len = j - (start + 1);
                    let next_ok = j == chars.len()
                        || !chars[j].is_ascii_alphanumeric() && chars[j] != '_';
                    if next_ok && matches!(hex_len, 6 | 8) {
                        let css_color: String = chars[start..j].iter().collect();
                        out.push(DetectedColor {
                            line: line_idx,
                            start_col: start,
                            end_col: j,
                            css_color,
                        });
                        i = j;
                        continue;
                    }
                }
            }
            i += 1;
        }
        out
    }
}
