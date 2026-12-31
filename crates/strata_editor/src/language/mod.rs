//! Decoupled Language Identity, Syntax Provider, Intelligence Provider, and Registry Traits.
//!
//! This module forms the microkernel extension boundary of the raw **Slate** editor core.
//! The core editor knows nothing about specific programming languages, grammars, or LSPs —
//! all language grammars, folding rules, syntax diagnostics, completions, hovers, definitions,
//! document symbols, color swatches, code actions, inlay hints, and formatters are plugged in
//! dynamically through [`LanguageRegistry`] and [`SyntaxProvider`].

mod intelligence;
mod registry;
mod syntax_provider;
mod types;

pub use self::intelligence::{
    CodeAction, CodeActionProvider, ColorProvider, CompletionItem, CompletionItemKind,
    CompletionProvider, DefinitionProvider, DetectedColor, DocumentSymbol, DocumentSymbolProvider,
    FormattingProvider, HexColorProvider, HoverInfo, HoverProvider, InlayHint, InlayHintProvider,
    ParameterInformation, RequestContext, SignatureHelp, SignatureHelpProvider,
    SignatureInformation, SourceLocation, SymbolKind, TextEdit,
};
pub use self::registry::LanguageRegistry;
pub use self::syntax_provider::{
    default_enclosing_scopes, default_matching_bracket, PlainTextSyntaxProvider, SyntaxProvider,
    SyntaxProviderFactory,
};
pub use self::types::{
    FoldRange, LanguageConfig, LanguageId, StickyScope, SyntaxDiagnostic, SyntaxToken,
    TextEditDelta, TextPoint, TokenType,
};
