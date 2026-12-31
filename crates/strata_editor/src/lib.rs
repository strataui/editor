//! Strata Editor (**Slate**): Headless Document Model, Rich Text WYSIWYG & Raw Pluggable Code Editor Microkernel.
//!
//! Provides a zero-DOM, pure-Rust equivalent to TipTap, Lexical, Slate, and Monaco.
//! Supports hierarchical block nodes, inline marks (bold, italic, code, links), bi-directional
//! GitHub Flavored Markdown serialization, B-Tree rope virtualized line buffers, multi-cursor
//! editing, pluggable incremental [`SyntaxProvider`] & [`LanguageRegistry`] architecture,
//! decoupled intelligence traits (completion, hover, document symbols, color swatches, formatting),
//! plugin-isolated [`DecorationStore`] (gutter markers, breakpoints, Git diff bars, inline color
//! swatches, inlay hints, sticky scroll, completion & hover popups), bracket matching, fold-aware
//! virtualization, Find & Replace, Canvas2D minimap, LSP-compatible diagnostics, CSS-variable
//! theming (`--strata-editor-*`), transactional undo/redo history, multi-format clipboard exchange,
//! and CJK IME composition.

pub mod buffer;
pub mod builtin_intellisense;
pub mod clipboard;
pub mod code_editor;
pub mod cursor;
pub mod decorations;
pub mod diagnostics;
pub mod editor;
#[cfg(feature = "builtin-syntax")]
pub mod generic_lang;
pub mod history;
pub mod ime;
pub mod intelligence;
pub mod language;
#[cfg(feature = "builtin-lsp")]
pub mod lsp;
pub mod markdown;
pub mod minimap;
pub mod model;
pub mod python_fallback;
pub mod search;
pub mod soft_wrap;
#[cfg(feature = "builtin-syntax")]
pub mod syntax;
pub mod theme;
pub mod widget;

pub use buffer::{
    byte_col_to_char_col, byte_col_to_utf16, char_col_to_byte_col, char_col_to_utf16,
    utf16_to_byte_col, utf16_to_char_col, LineBuffer, TextRope,
};
pub use builtin_intellisense::{
    register_builtin_intellisense_providers, BuiltinLangProvider, TomlFallbackProvider,
};
pub use clipboard::{ClipboardBridge, ClipboardPayload};
pub use code_editor::{
    CodeEditor, EditorIntelligenceRequest, MultiCursorModifier, PointerDragMode, RenderWhitespace,
};
pub use cursor::{MultiCursor, Position, Selection};
pub use decorations::{
    CodeActionPopupState, CompletionPopupState, DecorationStore, GutterMarker, GutterMarkerKind,
    HoverPopupState, SignatureHelpPopupState,
};
pub use diagnostics::{DiagnosticCollection, DiagnosticCounts, DiagnosticSeverity, EditorDiagnostic};
pub use editor::{use_editor, EditorState};
pub use history::{EditOperation, EditorTransaction, HistoryStack};
pub use ime::{ImeComposition, ImeState};
pub use intelligence::{EditorIntelligence, EditorIntelligenceBuilder};
pub use language::{
    default_enclosing_scopes, default_matching_bracket, CodeAction, CodeActionProvider,
    ColorProvider, CompletionItem, CompletionItemKind, CompletionProvider, DefinitionProvider,
    DetectedColor, DocumentSymbol, DocumentSymbolProvider, FoldRange, FormattingProvider,
    HexColorProvider, HoverInfo, HoverProvider, InlayHint, InlayHintProvider, LanguageConfig,
    LanguageId, LanguageRegistry, ParameterInformation, PlainTextSyntaxProvider, RequestContext,
    SignatureHelp, SignatureHelpProvider, SignatureInformation, SourceLocation, StickyScope,
    SymbolKind, SyntaxDiagnostic, SyntaxProvider, SyntaxProviderFactory, SyntaxToken, TextEdit,
    TextEditDelta, TextPoint, TokenType,
};
#[cfg(feature = "builtin-lsp-cpp")]
pub use lsp::{register_clangd_extension, ClangdConfig, CLANGD_TRIGGER_SEQUENCES};
#[cfg(feature = "builtin-lsp-python")]
pub use lsp::{
    register_pylsp_extension, register_pyright_extension, register_python_lsp_extension,
    PyrightConfig, PythonLspBackend, PythonLspConfig, VirtualPythonStub, PYTHON_TRIGGER_SEQUENCES,
};
#[cfg(feature = "builtin-lsp-rust")]
pub use lsp::{
    register_rust_analyzer_extension, RustAnalyzerConfig, RustAnalyzerFeatures,
    RUST_ANALYZER_TRIGGER_SEQUENCES,
};
#[cfg(feature = "builtin-lsp-toml")]
pub use lsp::{register_taplo_extension, TaploConfig, TAPLO_TRIGGER_SEQUENCES};
#[cfg(feature = "builtin-lsp-ts")]
pub use lsp::{
    register_javascript_extension, register_typescript_extension, TypeScriptLspConfig,
    TYPESCRIPT_TRIGGER_SEQUENCES,
};
#[cfg(feature = "builtin-lsp")]
pub use lsp::{
    default_app_data_dir, file_uri_to_path, path_to_file_uri, strip_lsp_snippet,
    CustomServerFactory, LanguageServerManager, LanguageServerStatus, LspClient, LspClientConfig,
    LspClientState, LspCompletionItem, LspEvent, LspInstallProgress, LspInstallProgressCallback,
    LspInstaller, LspIoTransport, LspLanguageAdapter, LspRequestKind, LspWakeupCallback,
    ManagedLspServer, PositionEncoding, ServerCapabilitiesSummary, TextDocumentSyncKind,
};
pub use markdown::{from_markdown, to_markdown};
pub use minimap::{
    compute_minimap_metrics, minimap_y_to_scroll_top, render_minimap_canvas_commands,
    render_minimap_canvas_commands_cached, MinimapCache, MinimapConfig, MinimapMetrics,
};
pub use model::{BlockKind, BlockNode, Document, InlineMark, InlineSpan};
pub use python_fallback::{register_python_fallback_provider, PythonFallbackProvider};
pub use search::{FindReplaceState, SearchMatch};
pub use soft_wrap::{logical_to_visual, visual_to_logical, wrap_logical_line, VisualLine};
#[cfg(feature = "builtin-syntax")]
pub use generic_lang::GenericLang;
#[cfg(feature = "builtin-syntax")]
pub use syntax::{register_builtin_syntax_languages, Language, LineLexState, SyntaxHighlighter};
pub use theme::EditorTheme;
#[cfg(feature = "builtin-syntax")]
pub use widget::use_code_editor;
pub use widget::{
    render_interactive_editor, use_code_editor_raw, CodeEditorHandle, CodeEditorOptions,
    CodeEditorView, CodeEditorWidget,
};

pub mod prelude {
    pub use crate::intelligence::{EditorIntelligence, EditorIntelligenceBuilder};
    pub use crate::buffer::{
        byte_col_to_char_col, byte_col_to_utf16, char_col_to_byte_col, char_col_to_utf16,
        utf16_to_byte_col, utf16_to_char_col, LineBuffer, TextRope,
    };
    pub use crate::builtin_intellisense::{
        register_builtin_intellisense_providers, BuiltinLangProvider, TomlFallbackProvider,
    };
    pub use crate::clipboard::{ClipboardBridge, ClipboardPayload};
    pub use crate::code_editor::{
        CodeEditor, EditorIntelligenceRequest, MultiCursorModifier, PointerDragMode,
        RenderWhitespace,
    };
    pub use crate::cursor::{MultiCursor, Position, Selection};
    pub use crate::decorations::{
        CodeActionPopupState, CompletionPopupState, DecorationStore, GutterMarker,
        GutterMarkerKind, HoverPopupState, SignatureHelpPopupState,
    };
    pub use crate::diagnostics::{
        DiagnosticCollection, DiagnosticCounts, DiagnosticSeverity, EditorDiagnostic,
    };
    pub use crate::editor::{use_editor, EditorState};
    pub use crate::history::{EditOperation, EditorTransaction, HistoryStack};
    pub use crate::ime::{ImeComposition, ImeState};
    pub use crate::language::{
        CodeAction, CodeActionProvider, ColorProvider, CompletionItem, CompletionItemKind,
        CompletionProvider, DefinitionProvider, DetectedColor, DocumentSymbol,
        DocumentSymbolProvider, FoldRange, FormattingProvider, HexColorProvider, HoverInfo,
        HoverProvider, InlayHint, InlayHintProvider, LanguageConfig, LanguageId, LanguageRegistry,
        ParameterInformation, PlainTextSyntaxProvider, RequestContext, SignatureHelp,
        SignatureHelpProvider, SignatureInformation, SourceLocation, StickyScope, SymbolKind,
        SyntaxDiagnostic, SyntaxProvider, SyntaxProviderFactory, SyntaxToken, TextEdit,
        TextEditDelta, TextPoint, TokenType,
    };
    #[cfg(feature = "builtin-lsp-cpp")]
    pub use crate::lsp::{register_clangd_extension, ClangdConfig, CLANGD_TRIGGER_SEQUENCES};
    #[cfg(feature = "builtin-lsp-python")]
    pub use crate::lsp::{
        register_pylsp_extension, register_pyright_extension, register_python_lsp_extension,
        PyrightConfig, PythonLspBackend, PythonLspConfig, VirtualPythonStub,
        PYTHON_TRIGGER_SEQUENCES,
    };
    #[cfg(feature = "builtin-lsp-rust")]
    pub use crate::lsp::{
        register_rust_analyzer_extension, RustAnalyzerConfig, RustAnalyzerFeatures,
        RUST_ANALYZER_TRIGGER_SEQUENCES,
    };
    #[cfg(feature = "builtin-lsp-toml")]
    pub use crate::lsp::{register_taplo_extension, TaploConfig, TAPLO_TRIGGER_SEQUENCES};
    #[cfg(feature = "builtin-lsp-ts")]
    pub use crate::lsp::{
        register_javascript_extension, register_typescript_extension, TypeScriptLspConfig,
        TYPESCRIPT_TRIGGER_SEQUENCES,
    };
    #[cfg(feature = "builtin-lsp")]
    pub use crate::lsp::{
        default_app_data_dir, file_uri_to_path, path_to_file_uri, strip_lsp_snippet,
        CustomServerFactory, LanguageServerManager, LanguageServerStatus, LspClient,
        LspClientConfig, LspClientState, LspCompletionItem, LspEvent, LspInstallProgress,
        LspInstallProgressCallback, LspInstaller, LspIoTransport, LspLanguageAdapter,
        LspRequestKind, LspWakeupCallback, ManagedLspServer, PositionEncoding,
        ServerCapabilitiesSummary, TextDocumentSyncKind,
    };
    pub use crate::markdown::{from_markdown, to_markdown};
    pub use crate::minimap::{
        compute_minimap_metrics, minimap_y_to_scroll_top, render_minimap_canvas_commands,
        render_minimap_canvas_commands_cached, MinimapCache, MinimapConfig, MinimapMetrics,
    };
    pub use crate::model::{BlockKind, BlockNode, Document, InlineMark, InlineSpan};
    pub use crate::python_fallback::{register_python_fallback_provider, PythonFallbackProvider};
    pub use crate::search::{FindReplaceState, SearchMatch};
    pub use crate::soft_wrap::{
        logical_to_visual, visual_to_logical, wrap_logical_line, VisualLine,
    };
    #[cfg(feature = "builtin-syntax")]
    pub use crate::syntax::{
        register_builtin_syntax_languages, Language, LineLexState, SyntaxHighlighter,
    };
    pub use crate::theme::EditorTheme;
    #[cfg(feature = "builtin-syntax")]
    pub use crate::widget::use_code_editor;
    pub use crate::widget::{
        render_interactive_editor, use_code_editor_raw, CodeEditorHandle, CodeEditorOptions,
        CodeEditorView, CodeEditorWidget,
    };
}
