//! High-performance Code Editor controller with virtualized lines, syntax highlighting, and gutter.

mod accessors;
mod commands;
mod diagnostics;
mod editing;
mod folding;
mod input;
mod intelligence;
mod metrics;
mod navigation;
mod pointer;
mod render;
mod search;
mod selection;
mod syntax;
#[cfg(test)]
mod tests;

pub(crate) use self::metrics::{
    inlay_hint_visual_width, inlay_width_offset_for_col, measure_mono_text_width,
    mono_char_width_at,
};

#[cfg(feature = "builtin-syntax")]
use self::diagnostics::SyntaxDiagnosticsWorker;
use crate::buffer::LineBuffer;
use crate::cursor::{MultiCursor, Position, Selection};
use crate::decorations::DecorationStore;
use crate::diagnostics::DiagnosticCollection;
use crate::history::HistoryStack;
use crate::ime::ImeComposition;
use crate::language::{
    FoldRange, LanguageConfig, PlainTextSyntaxProvider, StickyScope, SyntaxProvider, SyntaxToken,
    TextEditDelta,
};
use crate::search::FindReplaceState;
#[cfg(feature = "builtin-syntax")]
use crate::syntax::{Language, SyntaxHighlighter};
use crate::theme::EditorTheme;

/// Pending asynchronous intelligence request queued by editor keybindings or trigger characters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorIntelligenceRequest {
    Completion {
        pos: Position,
        trigger: Option<String>,
    },
    Hover {
        pos: Position,
    },
    Definition {
        pos: Position,
    },
    SignatureHelp {
        pos: Position,
    },
    CodeActions {
        start: Position,
        end: Position,
    },
    FormatDocument,
}

/// Modifier key used to place additional multi-cursors with mouse clicks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MultiCursorModifier {
    #[default]
    Alt,
    CtrlCmd,
}

/// Whitespace rendering mode matching VS Code's `editor.renderWhitespace`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenderWhitespace {
    None,
    Boundary,
    #[default]
    Selection,
    Trailing,
    All,
}

/// Active pointer drag gesture mode tracking character, word-by-word, line-by-line,
/// and rectangular column/box selection drags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerDragMode {
    Char,
    Word {
        origin_start: Position,
        origin_end: Position,
    },
    Line {
        origin_line: usize,
    },
    Column {
        origin: Position,
    },
}

/// High-level code editor managing buffer state, multi-cursors, pluggable incremental syntax,
/// decorations, search/replace, folding, diagnostics, theming, and virtualized rendering.
///
/// The raw microkernel knows nothing about specific languages: callers either use
/// [`CodeEditor::new_raw`] for a zero-grammar plain-text buffer, [`CodeEditor::with_provider`]
/// to attach any language plugin's [`SyntaxProvider`], or (when the default `builtin-syntax`
/// feature is enabled) [`CodeEditor::new`] with built-in grammars.
pub struct CodeEditor {
    buffer: LineBuffer,
    cursors: MultiCursor,
    history: HistoryStack,
    syntax_provider: Box<dyn SyntaxProvider>,
    language_config: LanguageConfig,
    decorations: DecorationStore,
    pending_edit_deltas: Vec<TextEditDelta>,
    pending_intelligence_requests: Vec<EditorIntelligenceRequest>,
    folded_lines: Vec<usize>,
    cached_folds: Vec<FoldRange>,
    cached_fold_starts: std::collections::HashSet<usize>,
    folds_valid: bool,
    line_token_cache: std::cell::RefCell<(
        u64,
        std::collections::HashMap<usize, std::sync::Arc<[SyntaxToken]>>,
    )>,
    sticky_scope_cache: std::cell::RefCell<Option<(u64, usize, Vec<StickyScope>)>>,
    bracket_cache: std::cell::RefCell<Option<(u64, Position, Option<Position>)>>,
    ime: ImeComposition,
    tab_size: usize,
    insert_spaces: bool,
    auto_closing_pairs_enabled: bool,
    wrap_column: Option<usize>,
    search: FindReplaceState,
    diagnostics: DiagnosticCollection,
    theme: EditorTheme,
    scroll_top: f32,
    scroll_left: f32,
    viewport_height: f32,
    line_height: f32,
    char_width: f32,
    read_only: bool,
    is_pointer_dragging: bool,
    drag_mode: PointerDragMode,
    multi_cursor_modifier: MultiCursorModifier,
    column_selection_mode: bool,
    render_whitespace: RenderWhitespace,
    render_control_chars: bool,
    last_pointer_click: Option<(std::time::Instant, f32, f32, i32)>,
    selection_expansion_stack: Vec<Vec<Selection>>,
    edit_revision: u64,
    diagnostics_debounce: Option<std::time::Duration>,
    diagnostics_dirty_revision: Option<u64>,
    diagnostics_dirty_since: Option<std::time::Instant>,
    diagnostics_in_flight: bool,
    #[cfg(feature = "builtin-syntax")]
    diagnostics_worker: Option<SyntaxDiagnosticsWorker>,
}

impl Clone for CodeEditor {
    fn clone(&self) -> Self {
        Self {
            buffer: self.buffer.clone(),
            cursors: self.cursors.clone(),
            history: self.history.clone(),
            syntax_provider: self.syntax_provider.clone_box(),
            language_config: self.language_config.clone(),
            decorations: self.decorations.clone(),
            pending_edit_deltas: self.pending_edit_deltas.clone(),
            pending_intelligence_requests: self.pending_intelligence_requests.clone(),
            folded_lines: self.folded_lines.clone(),
            cached_folds: self.cached_folds.clone(),
            cached_fold_starts: self.cached_fold_starts.clone(),
            folds_valid: self.folds_valid,
            line_token_cache: std::cell::RefCell::new((u64::MAX, std::collections::HashMap::new())),
            sticky_scope_cache: std::cell::RefCell::new(None),
            bracket_cache: std::cell::RefCell::new(None),
            ime: self.ime.clone(),
            tab_size: self.tab_size,
            insert_spaces: self.insert_spaces,
            auto_closing_pairs_enabled: self.auto_closing_pairs_enabled,
            wrap_column: self.wrap_column,
            search: self.search.clone(),
            diagnostics: self.diagnostics.clone(),
            theme: self.theme.clone(),
            scroll_top: self.scroll_top,
            scroll_left: self.scroll_left,
            viewport_height: self.viewport_height,
            line_height: self.line_height,
            char_width: self.char_width,
            read_only: self.read_only,
            is_pointer_dragging: self.is_pointer_dragging,
            drag_mode: self.drag_mode,
            multi_cursor_modifier: self.multi_cursor_modifier,
            column_selection_mode: self.column_selection_mode,
            render_whitespace: self.render_whitespace,
            render_control_chars: self.render_control_chars,
            last_pointer_click: self.last_pointer_click,
            selection_expansion_stack: self.selection_expansion_stack.clone(),
            edit_revision: self.edit_revision,
            diagnostics_debounce: self.diagnostics_debounce,
            diagnostics_dirty_revision: self.diagnostics_dirty_revision,
            diagnostics_dirty_since: self.diagnostics_dirty_since,
            diagnostics_in_flight: false,
            #[cfg(feature = "builtin-syntax")]
            diagnostics_worker: None,
        }
    }
}

impl std::fmt::Debug for CodeEditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodeEditor")
            .field("language_id", &self.language_config.id)
            .field("lines", &self.buffer.line_count())
            .field("cursors", &self.cursors.count())
            .field("edit_revision", &self.edit_revision)
            .field("read_only", &self.read_only)
            .finish()
    }
}

impl CodeEditor {
    /// Constructs a raw, zero-grammar microkernel editor backed by [`PlainTextSyntaxProvider`].
    pub fn new_raw(content: &str) -> Self {
        Self::with_provider(
            content,
            LanguageConfig::plaintext(),
            Box::new(PlainTextSyntaxProvider::new()),
        )
    }

    /// Constructs a code editor with a pluggable [`LanguageConfig`] and [`SyntaxProvider`].
    pub fn with_provider(
        content: &str,
        config: LanguageConfig,
        mut syntax_provider: Box<dyn SyntaxProvider>,
    ) -> Self {
        let buffer = LineBuffer::from_str(content);
        syntax_provider.parse_full(&buffer);
        let mut diagnostics = DiagnosticCollection::new();
        diagnostics.set_syntax_diagnostics(syntax_provider.syntax_diagnostics(&buffer));
        let tab_size = config.indent_size.max(1);
        Self {
            buffer,
            cursors: MultiCursor::new(),
            history: HistoryStack::default(),
            syntax_provider,
            language_config: config,
            decorations: DecorationStore::new(),
            pending_edit_deltas: Vec::new(),
            pending_intelligence_requests: Vec::new(),
            folded_lines: Vec::new(),
            cached_folds: Vec::new(),
            cached_fold_starts: std::collections::HashSet::new(),
            folds_valid: false,
            line_token_cache: std::cell::RefCell::new((u64::MAX, std::collections::HashMap::new())),
            sticky_scope_cache: std::cell::RefCell::new(None),
            bracket_cache: std::cell::RefCell::new(None),
            ime: ImeComposition::new(),
            tab_size,
            insert_spaces: true,
            auto_closing_pairs_enabled: false,
            wrap_column: None,
            search: FindReplaceState::new(),
            diagnostics,
            theme: EditorTheme::default(),
            scroll_top: 0.0,
            scroll_left: 0.0,
            viewport_height: 480.0,
            line_height: 22.0,
            char_width: 7.8,
            read_only: false,
            is_pointer_dragging: false,
            drag_mode: PointerDragMode::Char,
            multi_cursor_modifier: MultiCursorModifier::Alt,
            column_selection_mode: false,
            render_whitespace: RenderWhitespace::Selection,
            render_control_chars: false,
            last_pointer_click: None,
            selection_expansion_stack: Vec::new(),
            edit_revision: 0,
            diagnostics_debounce: None,
            diagnostics_dirty_revision: None,
            diagnostics_dirty_since: None,
            diagnostics_in_flight: false,
            #[cfg(feature = "builtin-syntax")]
            diagnostics_worker: None,
        }
    }

    /// Constructs a new code editor with initial source code and a built-in [`Language`].
    #[cfg(feature = "builtin-syntax")]
    pub fn new(content: &str, language: Language) -> Self {
        let config = language.to_language_config();
        let highlighter = SyntaxHighlighter::with_language(language);
        Self::with_provider(content, config, Box::new(highlighter))
    }
}

#[inline]
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
