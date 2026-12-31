//! Drop-in interactive Monaco-class `<CodeEditorWidget>` component, reactive `CodeEditorHandle`,
//! and `use_code_editor` hook.
//!
//! Renders a virtualized, fold-aware viewport with line numbers, clickable fold chevrons,
//! diagnostic gutter indicators & inline squiggles, Find & Replace overlay bar, matching
//! bracket highlights, multi-cursor carets & selections, Canvas2D minimap with scrub-to-scroll,
//! Monaco status bar, and full `--strata-editor-*` CSS-variable theming.

#![allow(non_snake_case)]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use strata_dom::{
    use_ref, use_signal, Attribute, Event, EventType, NodeBlueprint, Signal, Tag, View,
};
use strata_macro::component;
use strata_render::canvas2d::CanvasCommand;

use crate::buffer::LineBuffer;
use crate::code_editor::{
    CodeEditor, EditorIntelligenceRequest, MultiCursorModifier, RenderWhitespace,
};
use crate::cursor::Position;
use crate::decorations::{
    CodeActionPopupState, CompletionPopupState, DecorationStore, GutterMarkerKind, HoverPopupState,
    SignatureHelpPopupState,
};
use crate::diagnostics::{DiagnosticCounts, DiagnosticSeverity, EditorDiagnostic};
use crate::language::{
    CodeAction, DetectedColor, InlayHint, LanguageConfig, LanguageId, LanguageRegistry,
    RequestContext, SourceLocation, SyntaxProvider, SyntaxToken, TokenType,
};
use crate::minimap::{render_minimap_canvas_commands_cached, MinimapCache, MinimapConfig};
#[cfg(feature = "builtin-syntax")]
use crate::syntax::Language;
use crate::theme::EditorTheme;

#[cfg(feature = "builtin-lsp")]
struct LspAttachment {
    client: Arc<crate::lsp::LspClient>,
    uri: String,
    synced_version: i64,
    last_inlay_revision: Option<u64>,
}

/// Visual and behavioral configuration for interactive `<CodeEditorWidget>` rendering.
#[derive(Clone)]
pub struct CodeEditorOptions {
    pub show_line_numbers: bool,
    pub show_fold_gutter: bool,
    pub show_minimap: bool,
    pub show_status_bar: bool,
    pub show_sticky_scroll: bool,
    pub read_only: bool,
    pub font_size: f32,
    pub line_height: f32,
    /// Explicit pixel height for the code viewport, or `None` (default) to automatically
    /// measure the laid-out `flex-1 min-h-0` container height via resize observer.
    pub viewport_height: Option<f32>,
    /// Controls cursor blink visibility (`true` = visible, `false` = blink-off phase).
    pub caret_visible: bool,
    /// Caret geometry style (`"line"`, `"block"`, `"underline"`).
    pub cursor_style: String,
    pub minimap: MinimapConfig,
    pub theme: Option<EditorTheme>,
    pub class: String,
    pub on_change: Option<Rc<dyn Fn(String)>>,
    /// Lightweight O(1) edit notification invoked immediately on buffer mutation with the
    /// monotonic `edit_revision()` without materializing a full-document `String`.
    pub on_change_revision: Option<Rc<dyn Fn(u64)>>,
    /// Optional debounce delay (in milliseconds) for `on_change` full-text callbacks.
    /// When `Some(ms)` with `ms > 0`, `editor.text()` is deferred until typing pauses.
    pub on_change_debounce_ms: Option<u64>,
    /// Optional debounce delay (in milliseconds) for incremental syntax diagnostics
    /// (`Some(150)` default; `None` or `Some(0)` runs synchronously on every edit).
    pub diagnostics_debounce_ms: Option<u64>,
    pub on_gutter_click: Option<Rc<dyn Fn(usize)>>,
    pub on_completion_accept: Option<Rc<dyn Fn(String)>>,
    pub on_context_menu: Option<Rc<dyn Fn(f32, f32)>>,
    pub on_focus: Option<Rc<dyn Fn()>>,
    /// Optional [`LanguageRegistry`] for in-process completion, hover, definition, signature help,
    /// code action, inlay hint, and formatting providers.
    pub language_registry: Option<LanguageRegistry>,
    /// Optional document URI (e.g. `"file:///workspace/src/main.cpp"`) passed into `RequestContext` & LSP.
    pub document_uri: Option<String>,
    /// Optional workspace root directory path or URI passed into `RequestContext`.
    pub workspace_root: Option<String>,
    /// Optional non-blocking [`crate::lsp::LspClient`] attached to this editor widget.
    #[cfg(feature = "builtin-lsp")]
    pub lsp_client: Option<Arc<crate::lsp::LspClient>>,
    /// Optional callback invoked when Go-to-Definition (`F12` / `Ctrl+Click`) resolves a [`SourceLocation`].
    pub on_goto_definition: Option<Rc<dyn Fn(SourceLocation)>>,
    /// Optional callback invoked when a [`CodeAction`] (`Ctrl+.`) is accepted.
    pub on_code_action: Option<Rc<dyn Fn(CodeAction)>>,
    /// Optional callback invoked (deferred, never re-entrantly during render) whenever the
    /// editor's diagnostics collection changes (syntax or LSP/external diagnostics).
    pub on_diagnostics_change: Option<Rc<dyn Fn(&[EditorDiagnostic])>>,
    /// When `true`, the editor runs its own 530ms caret blink timer (no host timer required).
    pub auto_blink_caret: bool,
}

impl std::fmt::Debug for CodeEditorOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut ds = f.debug_struct("CodeEditorOptions");
        ds.field("show_line_numbers", &self.show_line_numbers)
            .field("show_fold_gutter", &self.show_fold_gutter)
            .field("show_minimap", &self.show_minimap)
            .field("show_status_bar", &self.show_status_bar)
            .field("show_sticky_scroll", &self.show_sticky_scroll)
            .field("read_only", &self.read_only)
            .field("font_size", &self.font_size)
            .field("line_height", &self.line_height)
            .field("viewport_height", &self.viewport_height)
            .field("caret_visible", &self.caret_visible)
            .field("cursor_style", &self.cursor_style)
            .field("minimap", &self.minimap)
            .field("theme", &self.theme)
            .field("class", &self.class)
            .field("on_change", &self.on_change.as_ref().map(|_| "<callback>"))
            .field(
                "on_change_revision",
                &self.on_change_revision.as_ref().map(|_| "<callback>"),
            )
            .field("on_change_debounce_ms", &self.on_change_debounce_ms)
            .field("diagnostics_debounce_ms", &self.diagnostics_debounce_ms)
            .field(
                "on_gutter_click",
                &self.on_gutter_click.as_ref().map(|_| "<callback>"),
            )
            .field(
                "on_completion_accept",
                &self.on_completion_accept.as_ref().map(|_| "<callback>"),
            )
            .field(
                "on_context_menu",
                &self.on_context_menu.as_ref().map(|_| "<callback>"),
            )
            .field("on_focus", &self.on_focus.as_ref().map(|_| "<callback>"))
            .field("language_registry", &self.language_registry.is_some())
            .field("document_uri", &self.document_uri)
            .field("workspace_root", &self.workspace_root)
            .field(
                "on_goto_definition",
                &self.on_goto_definition.as_ref().map(|_| "<callback>"),
            )
            .field(
                "on_code_action",
                &self.on_code_action.as_ref().map(|_| "<callback>"),
            )
            .field(
                "on_diagnostics_change",
                &self.on_diagnostics_change.as_ref().map(|_| "<callback>"),
            )
            .field("auto_blink_caret", &self.auto_blink_caret);
        #[cfg(feature = "builtin-lsp")]
        ds.field("lsp_client", &self.lsp_client.is_some());
        ds.finish()
    }
}

impl Default for CodeEditorOptions {
    fn default() -> Self {
        Self {
            show_line_numbers: true,
            show_fold_gutter: true,
            show_minimap: true,
            show_status_bar: true,
            show_sticky_scroll: true,
            read_only: false,
            font_size: 13.0,
            line_height: 22.0,
            viewport_height: None,
            caret_visible: true,
            cursor_style: "line".to_string(),
            minimap: MinimapConfig::default(),
            theme: None,
            class: String::new(),
            on_change: None,
            on_change_revision: None,
            on_change_debounce_ms: None,
            diagnostics_debounce_ms: Some(150),
            on_gutter_click: None,
            on_completion_accept: None,
            on_context_menu: None,
            on_focus: None,
            language_registry: None,
            document_uri: None,
            workspace_root: None,
            #[cfg(feature = "builtin-lsp")]
            lsp_client: None,
            on_goto_definition: None,
            on_code_action: None,
            on_diagnostics_change: None,
            auto_blink_caret: false,
        }
    }
}

/// Transient interaction state shared by all clones of a [`CodeEditorHandle`] (and persisted
/// across hook re-renders via `PendingChangeState`).
#[derive(Default)]
struct EditorUiState {
    pointer_in_hover_popup: std::cell::Cell<bool>,
    hover_hide_timer: std::cell::Cell<Option<strata_dom::TimerId>>,
    /// `(line, start_col, end_col)` of the Ctrl/Cmd+hover navigable token.
    ctrl_hover_link: std::cell::Cell<Option<(usize, usize, usize)>>,
    /// Viewport-relative position of the built-in right-click context menu.
    context_menu_pos: std::cell::Cell<Option<(f32, f32)>>,
    goto_line_open: std::cell::Cell<bool>,
    goto_line_query: RefCell<String>,
    blink_hidden: std::cell::Cell<bool>,
    blink_timer: std::cell::Cell<Option<strata_dom::TimerId>>,
}

#[derive(Default)]
struct PendingChangeState {
    ui: Rc<EditorUiState>,
    last_diag_revision: u64,
    on_change_timer: Option<strata_dom::TimerId>,
    diag_timer: Option<strata_dom::TimerId>,
    last_on_change: Option<Rc<dyn Fn(String)>>,
    last_notified_revision: u64,
}

/// Reactive shared handle to a [`CodeEditor`] instance.
///
/// Wraps `Rc<RefCell<CodeEditor>>` alongside a reactive `Signal<u64>` revision counter so
/// editing, scrolling, folding, and Find & Replace trigger immediate fine-grained UI updates
/// without cloning the underlying B-Tree text rope.
#[derive(Clone)]
pub struct CodeEditorHandle {
    inner: Rc<RefCell<CodeEditor>>,
    revision: Signal<u64>,
    minimap_dragging: Rc<std::cell::Cell<bool>>,
    measured_viewport_height: Rc<std::cell::Cell<Option<f32>>>,
    minimap_cache: Rc<RefCell<Option<MinimapCache>>>,
    pending_change: Rc<RefCell<PendingChangeState>>,
    hover_timer: Rc<std::cell::Cell<Option<strata_dom::TimerId>>>,
    last_hover_cell: Rc<std::cell::Cell<Option<Position>>>,
    ui: Rc<EditorUiState>,
    #[cfg(feature = "builtin-lsp")]
    lsp_attachment: Rc<RefCell<Option<LspAttachment>>>,
}

impl std::fmt::Debug for CodeEditorHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ed = self.inner.borrow();
        f.debug_struct("CodeEditorHandle")
            .field("language_id", ed.language_id())
            .field("lines", &ed.line_count())
            .field("revision", &self.revision.get())
            .field("measured_viewport_height", &self.measured_viewport_height.get())
            .finish()
    }
}

impl CodeEditorHandle {
    /// Creates a raw, zero-grammar handle initialized with `initial_text`.
    pub fn new_raw(initial_text: &str) -> Self {
        Self {
            inner: Rc::new(RefCell::new(CodeEditor::new_raw(initial_text))),
            revision: Signal::new(0),
            minimap_dragging: Rc::new(std::cell::Cell::new(false)),
            measured_viewport_height: Rc::new(std::cell::Cell::new(None)),
            minimap_cache: Rc::new(RefCell::new(None)),
            pending_change: Rc::new(RefCell::new(PendingChangeState::default())),
            hover_timer: Rc::new(std::cell::Cell::new(None)),
            last_hover_cell: Rc::new(std::cell::Cell::new(None)),
            ui: Rc::new(EditorUiState::default()),
            #[cfg(feature = "builtin-lsp")]
            lsp_attachment: Rc::new(RefCell::new(None)),
        }
        .with_ui()
    }

    /// Creates a standalone handle initialized with a pluggable [`LanguageConfig`] and [`SyntaxProvider`].
    pub fn with_provider(
        initial_text: &str,
        config: LanguageConfig,
        provider: Box<dyn SyntaxProvider>,
    ) -> Self {
        Self {
            inner: Rc::new(RefCell::new(CodeEditor::with_provider(
                initial_text,
                config,
                provider,
            ))),
            revision: Signal::new(0),
            minimap_dragging: Rc::new(std::cell::Cell::new(false)),
            measured_viewport_height: Rc::new(std::cell::Cell::new(None)),
            minimap_cache: Rc::new(RefCell::new(None)),
            pending_change: Rc::new(RefCell::new(PendingChangeState::default())),
            hover_timer: Rc::new(std::cell::Cell::new(None)),
            last_hover_cell: Rc::new(std::cell::Cell::new(None)),
            ui: Rc::new(EditorUiState::default()),
            #[cfg(feature = "builtin-lsp")]
            lsp_attachment: Rc::new(RefCell::new(None)),
        }
        .with_ui()
    }

    /// Creates a new standalone handle initialized with `initial_text` and a built-in [`Language`].
    #[cfg(feature = "builtin-syntax")]
    pub fn new(initial_text: &str, language: Language) -> Self {
        Self {
            inner: Rc::new(RefCell::new(CodeEditor::new(initial_text, language))),
            revision: Signal::new(0),
            minimap_dragging: Rc::new(std::cell::Cell::new(false)),
            measured_viewport_height: Rc::new(std::cell::Cell::new(None)),
            minimap_cache: Rc::new(RefCell::new(None)),
            pending_change: Rc::new(RefCell::new(PendingChangeState::default())),
            hover_timer: Rc::new(std::cell::Cell::new(None)),
            last_hover_cell: Rc::new(std::cell::Cell::new(None)),
            ui: Rc::new(EditorUiState::default()),
            #[cfg(feature = "builtin-lsp")]
            lsp_attachment: Rc::new(RefCell::new(None)),
        }
        .with_ui()
    }

    fn from_parts(
        inner: Rc<RefCell<CodeEditor>>,
        revision: Signal<u64>,
        minimap_dragging: Rc<std::cell::Cell<bool>>,
        measured_viewport_height: Rc<std::cell::Cell<Option<f32>>>,
        minimap_cache: Rc<RefCell<Option<MinimapCache>>>,
        pending_change: Rc<RefCell<PendingChangeState>>,
        #[cfg(feature = "builtin-lsp")] lsp_attachment: Rc<RefCell<Option<LspAttachment>>>,
    ) -> Self {
        Self {
            inner,
            revision,
            minimap_dragging,
            measured_viewport_height,
            minimap_cache,
            pending_change,
            hover_timer: Rc::new(std::cell::Cell::new(None)),
            last_hover_cell: Rc::new(std::cell::Cell::new(None)),
            ui: Rc::new(EditorUiState::default()),
            #[cfg(feature = "builtin-lsp")]
            lsp_attachment,
        }
        .with_ui()
    }

    fn with_ui(mut self) -> Self {
        self.ui = Rc::clone(&self.pending_change.borrow().ui);
        self
    }

    /// Monotonic diagnostics revision (bumps on every syntax/LSP diagnostics change), letting
    /// embedders react to async diagnostics without hashing them each frame.
    pub fn diagnostics_revision(&self) -> u64 {
        let _ = self.revision.get();
        self.inner.borrow().diagnostics_revision()
    }

    fn cancel_blink(&self) {
        if let Some(t) = self.ui.blink_timer.take() {
            strata_dom::cancel_timeout(t);
        }
        self.ui.blink_hidden.set(false);
    }

    fn ensure_blink_timer(&self) {
        if self.ui.blink_timer.get().is_some() {
            return;
        }
        let h = self.clone();
        let tid = strata_dom::schedule_timeout(std::time::Duration::from_millis(530), move || {
            h.ui.blink_timer.set(None);
            h.ui.blink_hidden.set(!h.ui.blink_hidden.get());
            h.notify();
        });
        self.ui.blink_timer.set(Some(tid));
    }

    fn schedule_hover_hide(&self) {
        if let Some(t) = self.ui.hover_hide_timer.take() {
            strata_dom::cancel_timeout(t);
        }
        let h = self.clone();
        let tid = strata_dom::schedule_timeout(std::time::Duration::from_millis(180), move || {
            h.ui.hover_hide_timer.set(None);
            if h.ui.pointer_in_hover_popup.get() {
                return;
            }
            let visible = h.inner.borrow().decorations().hover.visible;
            if visible {
                h.inner.borrow_mut().decorations_mut().hover.hide();
                h.notify();
            }
        });
        self.ui.hover_hide_timer.set(Some(tid));
    }

    fn clear_ctrl_link(&self) {
        if self.ui.ctrl_hover_link.take().is_some() {
            self.notify();
        }
    }

    pub(crate) fn goto_line_input_dom_id(&self) -> String {
        format!("strata-editor-goto-line-{:x}", Rc::as_ptr(&self.inner) as usize)
    }

    /// Opens the built-in `Go to Line[:Col]` quick-jump bar (`Ctrl+G`).
    pub fn open_goto_line(&self) {
        self.ui.goto_line_query.borrow_mut().clear();
        self.ui.goto_line_open.set(true);
        self.ui.context_menu_pos.set(None);
        strata_dom::hooks::request_focus_by_id(self.goto_line_input_dom_id());
        self.notify();
    }

    /// Closes the built-in Go to Line bar.
    pub fn close_goto_line(&self) {
        if self.ui.goto_line_open.replace(false) {
            self.notify();
        }
    }

    /// Returns `true` while the built-in Go to Line bar is visible.
    pub fn is_goto_line_open(&self) -> bool {
        self.ui.goto_line_open.get()
    }

    /// Parses `line` or `line:col` (1-based) and jumps the primary cursor there.
    pub fn goto_line_query(&self, query: &str) -> bool {
        let mut parts = query.trim().splitn(2, ':');
        let Some(line) = parts.next().and_then(|l| l.trim().parse::<usize>().ok()) else {
            return false;
        };
        let col = parts
            .next()
            .and_then(|c| c.trim().parse::<usize>().ok())
            .unwrap_or(1);
        self.with_editor_mut(|ed| {
            let last = ed.line_count().saturating_sub(1);
            let l = line.saturating_sub(1).min(last);
            let max_col = ed.buffer().line_len(l);
            let c = col.saturating_sub(1).min(max_col);
            ed.set_cursor(Position::new(l, c));
            ed.ensure_cursor_visible();
        });
        true
    }

    /// Returns `true` when an external LSP client is attached directly to this handle.
    pub fn has_lsp(&self) -> bool {
        #[cfg(feature = "builtin-lsp")]
        {
            self.lsp_attachment.borrow().is_some()
        }
        #[cfg(not(feature = "builtin-lsp"))]
        {
            false
        }
    }

    /// Returns the monotonic buffer-mutation revision (`CodeEditor::edit_revision`) without
    /// serializing the underlying text rope.
    pub fn edit_revision(&self) -> u64 {
        let _ = self.revision.get();
        self.inner.borrow().edit_revision()
    }

    /// Executes a zero-copy read-only closure directly against the underlying [`LineBuffer`] rope.
    pub fn with_buffer<R>(&self, f: impl FnOnce(&LineBuffer) -> R) -> R {
        let _ = self.revision.get();
        let guard = self.inner.borrow();
        f(guard.buffer())
    }

    /// Polls debounced/worker syntax diagnostics and bumps the revision signal if updated.
    pub fn poll_diagnostics(&self) -> bool {
        let changed = self.inner.borrow_mut().poll_diagnostics();
        if changed {
            self.notify();
        }
        changed
    }

    /// Immediately flushes any pending debounced `on_change` text callback.
    pub fn flush_pending_change(&self) {
        let cb_opt = {
            let mut st = self.pending_change.borrow_mut();
            if let Some(tid) = st.on_change_timer.take() {
                strata_dom::cancel_timeout(tid);
            }
            let cur_rev = self.inner.borrow().edit_revision();
            if cur_rev == st.last_notified_revision {
                None
            } else {
                st.last_notified_revision = cur_rev;
                st.last_on_change.clone()
            }
        };
        if let Some(cb) = cb_opt {
            let text = self.inner.borrow().text();
            cb(text);
        }
    }

    fn schedule_diagnostics_poll_timer(&self, delay_ms: u64) {
        let mut st = self.pending_change.borrow_mut();
        if let Some(tid) = st.diag_timer.take() {
            strata_dom::cancel_timeout(tid);
        }
        let h_cb = self.clone();
        let tid = strata_dom::schedule_timeout(
            std::time::Duration::from_millis(delay_ms),
            move || {
                {
                    let mut st_inner = h_cb.pending_change.borrow_mut();
                    st_inner.diag_timer = None;
                }
                let changed = h_cb.inner.borrow_mut().poll_diagnostics();
                if changed {
                    h_cb.notify();
                }
                if h_cb.inner.borrow().has_in_flight_diagnostics() {
                    h_cb.schedule_diagnostics_poll_timer(16);
                }
            },
        );
        st.diag_timer = Some(tid);
    }

    fn notify_edit_change(
        &self,
        before_edit_rev: u64,
        on_change: Option<&Rc<dyn Fn(String)>>,
        on_change_revision: Option<&Rc<dyn Fn(u64)>>,
        on_change_debounce_ms: Option<u64>,
        diagnostics_debounce_ms: Option<u64>,
    ) {
        let after_rev = self.inner.borrow().edit_revision();
        if after_rev == before_edit_rev {
            return;
        }
        if let Some(rev_cb) = on_change_revision {
            rev_cb(after_rev);
        }
        if let Some(cb) = on_change {
            if let Some(ms) = on_change_debounce_ms.filter(|&m| m > 0) {
                let mut st = self.pending_change.borrow_mut();
                if let Some(tid) = st.on_change_timer.take() {
                    strata_dom::cancel_timeout(tid);
                }
                st.last_on_change = Some(Rc::clone(cb));
                let h_flush = self.clone();
                let tid = strata_dom::schedule_timeout(
                    std::time::Duration::from_millis(ms),
                    move || {
                        h_flush.flush_pending_change();
                    },
                );
                st.on_change_timer = Some(tid);
            } else {
                {
                    let mut st = self.pending_change.borrow_mut();
                    if let Some(tid) = st.on_change_timer.take() {
                        strata_dom::cancel_timeout(tid);
                    }
                    st.last_on_change = Some(Rc::clone(cb));
                    st.last_notified_revision = after_rev;
                }
                let text = self.inner.borrow().text();
                cb(text);
            }
        }
        if let Some(diag_ms) = diagnostics_debounce_ms.filter(|&m| m > 0) {
            if self.inner.borrow().has_pending_diagnostics() {
                self.schedule_diagnostics_poll_timer(diag_ms);
            }
        }
    }

    /// Returns the last auto-measured viewport container height (in logical px) when
    /// rendered with `CodeEditorOptions::viewport_height == None`.
    pub fn measured_viewport_height(&self) -> Option<f32> {
        self.measured_viewport_height.get()
    }

    /// Reads the reactive revision signal (subscribes callers to editor updates).
    pub fn version(&self) -> u64 {
        self.revision.get()
    }

    /// Bumps the reactive revision counter to schedule a repaint.
    pub fn notify(&self) {
        let next = self.revision.get().wrapping_add(1);
        self.revision.set(next);
    }

    /// Executes a read-only closure against the inner [`CodeEditor`].
    pub fn with_editor<R>(&self, f: impl FnOnce(&CodeEditor) -> R) -> R {
        let _ = self.revision.get();
        let guard = self.inner.borrow();
        f(&guard)
    }

    /// Executes a mutating closure against the inner [`CodeEditor`] and notifies subscribers.
    pub fn with_editor_mut<R>(&self, f: impl FnOnce(&mut CodeEditor) -> R) -> R {
        let result = {
            let mut guard = self.inner.borrow_mut();
            f(&mut guard)
        };
        self.notify();
        result
    }

    /// Mutates the plugin-isolated [`DecorationStore`] and triggers a reactive repaint.
    pub fn with_decorations_mut<R>(&self, f: impl FnOnce(&mut DecorationStore) -> R) -> R {
        self.with_editor_mut(|ed| f(ed.decorations_mut()))
    }

    /// Replaces the active [`LanguageConfig`] and [`SyntaxProvider`] dynamically.
    pub fn set_syntax_provider(&self, config: LanguageConfig, provider: Box<dyn SyntaxProvider>) {
        self.with_editor_mut(|ed| ed.set_syntax_provider(config, provider));
    }

    /// Returns the active decoupled [`LanguageId`].
    pub fn language_id(&self) -> LanguageId {
        self.with_editor(|ed| ed.language_id().clone())
    }

    /// Returns the display name of the active language.
    pub fn language_display_name(&self) -> String {
        self.with_editor(|ed| ed.language_display_name().to_string())
    }

    /// Returns the full document text.
    pub fn text(&self) -> String {
        self.with_editor(CodeEditor::text)
    }

    /// Replaces document contents and resets history.
    pub fn set_text(&self, text: &str) {
        self.with_editor_mut(|ed| ed.set_text(text));
    }

    /// Returns the active built-in language.
    #[cfg(feature = "builtin-syntax")]
    pub fn language(&self) -> Language {
        self.with_editor(CodeEditor::language)
    }

    /// Changes syntax language using the built-in grammar engine and re-parses the buffer.
    #[cfg(feature = "builtin-syntax")]
    pub fn set_language(&self, language: Language) {
        self.with_editor_mut(|ed| ed.set_language(language));
    }

    /// Updates the active CSS-variable [`EditorTheme`].
    pub fn set_theme(&self, theme: EditorTheme) {
        self.with_editor_mut(|ed| ed.set_theme(theme));
    }

    /// Updates external/LSP diagnostics without clobbering live syntax diagnostics.
    pub fn set_diagnostics(&self, diagnostics: Vec<EditorDiagnostic>) {
        self.with_editor_mut(|ed| ed.set_external_diagnostics(diagnostics));
    }

    /// Returns diagnostic severity counts.
    pub fn diagnostic_counts(&self) -> DiagnosticCounts {
        self.with_editor(CodeEditor::diagnostic_counts)
    }

    pub(crate) fn find_input_dom_id(&self) -> String {
        format!("strata-editor-find-query-{:x}", Rc::as_ptr(&self.inner) as usize)
    }

    /// Opens the Find bar.
    pub fn open_find(&self) {
        self.with_editor_mut(CodeEditor::open_find);
        strata_dom::hooks::request_focus_by_id(self.find_input_dom_id());
    }

    /// Opens the Find & Replace bar.
    pub fn open_replace(&self) {
        self.with_editor_mut(CodeEditor::open_replace);
        strata_dom::hooks::request_focus_by_id(self.find_input_dom_id());
    }

    /// Collapses all foldable blocks.
    pub fn fold_all(&self) {
        self.with_editor_mut(CodeEditor::fold_all);
    }

    /// Expands all folded blocks.
    pub fn unfold_all(&self) {
        self.with_editor_mut(CodeEditor::unfold_all);
    }

    /// Renders the complete interactive Monaco-class [`NodeBlueprint`] using `options`.
    pub fn render_interactive(&self, options: &CodeEditorOptions) -> NodeBlueprint {
        render_interactive_editor(self, options)
    }

    /// Renders the interactive editor wrapped in a Strata [`View`].
    pub fn render_view(&self, options: &CodeEditorOptions) -> View {
        View::new(self.render_interactive(options))
    }

    /// Attaches a non-blocking [`crate::lsp::LspClient`] to this editor handle for `uri` and
    /// immediately sends `textDocument/didOpen` with the current buffer contents.
    #[cfg(feature = "builtin-lsp")]
    pub fn attach_lsp(
        &self,
        client: Arc<crate::lsp::LspClient>,
        uri: impl Into<String>,
        language_id: impl Into<String>,
    ) {
        let uri = uri.into();
        let language_id = language_id.into();
        let (text, version) = {
            let mut ed = self.inner.borrow_mut();
            let _ = ed.take_edit_deltas();
            (ed.text(), ed.edit_revision() as i64)
        };
        client.did_open(&uri, &language_id, version, &text);
        *self.lsp_attachment.borrow_mut() = Some(LspAttachment {
            client,
            uri,
            synced_version: version,
            last_inlay_revision: None,
        });
    }

    /// Notifies the attached LSP server that the document was saved (`textDocument/didSave`).
    #[cfg(feature = "builtin-lsp")]
    pub fn notify_lsp_saved(&self, include_text: bool) {
        let att = self.lsp_attachment.borrow();
        if let Some(a) = att.as_ref() {
            let text = if include_text {
                Some(self.inner.borrow().text())
            } else {
                None
            };
            a.client.did_save(&a.uri, text.as_deref());
        }
    }

    /// Detaches the active LSP client and sends `textDocument/didClose`.
    #[cfg(feature = "builtin-lsp")]
    pub fn detach_lsp(&self) {
        if let Some(a) = self.lsp_attachment.borrow_mut().take() {
            a.client.did_close(&a.uri);
        }
    }

    /// Non-blocking per-frame intelligence poll:
    /// 1. Flushes pending [`crate::language::TextEditDelta`]s to `textDocument/didChange`.
    /// 2. Dispatches queued [`EditorIntelligenceRequest`]s to the attached LSP client.
    /// 3. Refreshes visible-range `inlayHints` when the document revision advances.
    /// 4. Drains all queued [`crate::lsp::LspEvent`]s and updates diagnostics, completions,
    ///    hover, signature help, code actions, inlay hints, and definition jumps.
    ///
    /// Returns `true` if any editor visual state changed. Never blocks the render thread.
    #[cfg(feature = "builtin-lsp")]
    pub fn poll_intelligence(
        &self,
        on_goto_definition: Option<&Rc<dyn Fn(SourceLocation)>>,
    ) -> bool {
        self.poll_intelligence_inner(on_goto_definition, true, false)
    }

    #[cfg(feature = "builtin-lsp")]
    fn poll_intelligence_inner(
        &self,
        on_goto_definition: Option<&Rc<dyn Fn(SourceLocation)>>,
        notify_on_change: bool,
        defer_callbacks: bool,
    ) -> bool {
        let mut att_guard = self.lsp_attachment.borrow_mut();
        let Some(att) = att_guard.as_mut() else {
            return false;
        };

        // 1. Flush incremental TextEditDeltas -> textDocument/didChange
        let (deltas, requests, edit_rev, full_text, diags_snapshot, visible_range, tab_size, insert_spaces) = {
            let mut ed = self.inner.borrow_mut();
            let deltas = ed.take_edit_deltas();
            let requests = ed.take_intelligence_requests();
            let edit_rev = ed.edit_revision();
            let full_text = if deltas.is_empty() {
                String::new()
            } else {
                ed.text()
            };
            let diags_snapshot = if requests
                .iter()
                .any(|r| matches!(r, EditorIntelligenceRequest::CodeActions { .. }))
            {
                ed.diagnostics().all_sorted()
            } else {
                Vec::new()
            };
            let last_line = ed.line_count().saturating_sub(1);
            let last_col = ed.buffer().line_len(last_line);
            (
                deltas,
                requests,
                edit_rev,
                full_text,
                diags_snapshot,
                (Position::new(0, 0), Position::new(last_line, last_col)),
                ed.tab_size(),
                ed.insert_spaces(),
            )
        };

        if !deltas.is_empty() {
            att.synced_version = att.synced_version.saturating_add(1).max(edit_rev as i64);
            att.client
                .did_change_deltas(&att.uri, att.synced_version, &deltas, &full_text);
        }

        // 2. Dispatch queued intelligence requests asynchronously
        for req in requests {
            match req {
                EditorIntelligenceRequest::Completion { pos, trigger } => {
                    att.client
                        .request_completion(&att.uri, pos, trigger.as_deref());
                }
                EditorIntelligenceRequest::Hover { pos } => {
                    att.client.request_hover(&att.uri, pos);
                }
                EditorIntelligenceRequest::Definition { pos } => {
                    att.client.request_definition(&att.uri, pos);
                }
                EditorIntelligenceRequest::SignatureHelp { pos } => {
                    att.client.request_signature_help(&att.uri, pos);
                }
                EditorIntelligenceRequest::CodeActions { start, end } => {
                    att.client
                        .request_code_actions(&att.uri, start, end, &diags_snapshot);
                }
                EditorIntelligenceRequest::FormatDocument => {
                    att.client
                        .request_formatting(&att.uri, tab_size, insert_spaces);
                }
            }
        }

        // 3. Refresh inlay hints when document revision changes and server supports them
        if att.client.is_ready()
            && att.client.capabilities().supports_inlay_hint
            && att.last_inlay_revision != Some(edit_rev)
        {
            att.last_inlay_revision = Some(edit_rev);
            att.client
                .request_inlay_hints(&att.uri, visible_range.0, visible_range.1);
        }

        // 4. Drain inbound LspEvents non-blockingly
        let events = att.client.try_drain_events();
        let target_uri = att.uri.clone();
        drop(att_guard);

        if events.is_empty() {
            return false;
        }

        let mut changed = false;
        let mut def_to_emit: Option<SourceLocation> = None;
        {
            let mut ed = self.inner.borrow_mut();
            for ev in events {
                match ev {
                    crate::lsp::LspEvent::Diagnostics {
                        uri, diagnostics, ..
                    } if uri == target_uri => {
                        ed.diagnostics_mut().set_external(diagnostics);
                        changed = true;
                    }
                    crate::lsp::LspEvent::Completions {
                        uri,
                        position,
                        items,
                        ..
                    } if uri == target_uri => {
                        if ed.cursors().primary().focus != position {
                            continue;
                        }
                        if items.is_empty() {
                            ed.decorations_mut().completion.close();
                        } else {
                            let mut core_items = Vec::with_capacity(items.len());
                            let mut edits = Vec::with_capacity(items.len());
                            for c in items {
                                core_items.push(c.item);
                                edits.push((c.text_edit, c.additional_text_edits));
                            }
                            ed.decorations_mut().completion =
                                CompletionPopupState::open_with_edits(
                                    position.line,
                                    position.col,
                                    core_items,
                                    edits,
                                );
                        }
                        changed = true;
                    }
                    crate::lsp::LspEvent::Hover {
                        uri,
                        position,
                        info,
                        ..
                    } if uri == target_uri => {
                        if let Some(h) = info {
                            ed.decorations_mut().hover =
                                HoverPopupState::show(position.line, position.col, h);
                        } else {
                            ed.decorations_mut().hover.hide();
                        }
                        changed = true;
                    }
                    crate::lsp::LspEvent::Definition { uri, locations, .. }
                        if uri == target_uri =>
                    {
                        if let Some(first) = locations.into_iter().next() {
                            if first.uri == target_uri {
                                ed.set_cursor(Position::new(first.line, first.col));
                                ed.ensure_cursor_visible();
                                changed = true;
                            }
                            def_to_emit = Some(first);
                        }
                    }
                    crate::lsp::LspEvent::SignatureHelp {
                        uri,
                        position,
                        help,
                        ..
                    } if uri == target_uri => {
                        if let Some(h) = help {
                            ed.decorations_mut().signature_help =
                                SignatureHelpPopupState::show(position.line, position.col, h);
                        } else {
                            ed.decorations_mut().signature_help.hide();
                        }
                        changed = true;
                    }
                    crate::lsp::LspEvent::CodeActions { uri, actions, .. }
                        if uri == target_uri =>
                    {
                        let pos = ed.cursors().primary().focus;
                        if actions.is_empty() {
                            ed.decorations_mut().code_actions.close();
                        } else {
                            ed.decorations_mut().code_actions =
                                CodeActionPopupState::open(pos.line, pos.col, actions);
                        }
                        changed = true;
                    }
                    crate::lsp::LspEvent::InlayHints { uri, hints, .. } if uri == target_uri => {
                        ed.decorations_mut().set_inlay_hints("lsp", hints);
                        changed = true;
                    }
                    crate::lsp::LspEvent::Formatting { uri, edits, .. } if uri == target_uri => {
                        if ed.apply_text_edits(&edits) {
                            changed = true;
                        }
                    }
                    crate::lsp::LspEvent::Ready { .. } => {
                        changed = true;
                    }
                    _ => {}
                }
            }
        }

        if let (Some(cb), Some(loc)) = (on_goto_definition, def_to_emit) {
            if defer_callbacks {
                // Never re-enter host callbacks while the host is borrowing UI state in render.
                let cb = Rc::clone(cb);
                strata_dom::schedule_timeout(std::time::Duration::from_millis(0), move || cb(loc));
            } else {
                cb(loc);
            }
        }
        if changed && notify_on_change {
            self.notify();
        }
        changed
    }

    /// Dispatches any queued [`EditorIntelligenceRequest`]s to an attached LSP client (non-blocking)
    /// or, if no LSP client is attached, to an in-process [`LanguageRegistry`].
    fn flush_intelligence_requests(
        &self,
        registry: Option<&LanguageRegistry>,
        document_uri: Option<&str>,
        workspace_root: Option<&str>,
        on_goto_definition: Option<&Rc<dyn Fn(SourceLocation)>>,
    ) {
        #[cfg(feature = "builtin-lsp")]
        if self.lsp_attachment.borrow().is_some() {
            let _ = self.poll_intelligence(on_goto_definition);
            return;
        }

        let Some(reg) = registry else {
            let _ = self.inner.borrow_mut().take_intelligence_requests();
            return;
        };
        let requests = self.inner.borrow_mut().take_intelligence_requests();
        if requests.is_empty() {
            return;
        }
        let (lang_id, text, rev, tab_size) = {
            let ed = self.inner.borrow();
            (
                ed.language_id().clone(),
                ed.text(),
                ed.edit_revision(),
                ed.tab_size(),
            )
        };
        let mut ctx = RequestContext {
            uri: document_uri.map(str::to_string),
            workspace_root: workspace_root.map(str::to_string),
            version: rev,
            language_id: Some(lang_id.clone()),
            trigger_character: None,
        };
        let mut def_to_emit: Option<SourceLocation> = None;
        let mut changed = false;

        for req in requests {
            match req {
                EditorIntelligenceRequest::Completion { pos, trigger } => {
                    ctx.trigger_character = trigger;
                    let items = reg.provide_completions_with_context(&lang_id, &text, pos, &ctx);
                    let mut ed = self.inner.borrow_mut();
                    if items.is_empty() {
                        ed.decorations_mut().completion.close();
                    } else {
                        ed.decorations_mut().completion =
                            CompletionPopupState::open(pos.line, pos.col, items);
                    }
                    changed = true;
                }
                EditorIntelligenceRequest::Hover { pos } => {
                    let info = reg.provide_hover_with_context(&lang_id, &text, pos, &ctx);
                    let mut ed = self.inner.borrow_mut();
                    if let Some(h) = info {
                        ed.decorations_mut().hover = HoverPopupState::show(pos.line, pos.col, h);
                    } else {
                        ed.decorations_mut().hover.hide();
                    }
                    changed = true;
                }
                EditorIntelligenceRequest::Definition { pos } => {
                    let locs = reg.provide_definition(&lang_id, &text, pos, &ctx);
                    if let Some(first) = locs.into_iter().next() {
                        if document_uri.is_some_and(|u| u == first.uri) {
                            let mut ed = self.inner.borrow_mut();
                            ed.set_cursor(Position::new(first.line, first.col));
                            ed.ensure_cursor_visible();
                            changed = true;
                        }
                        def_to_emit = Some(first);
                    }
                }
                EditorIntelligenceRequest::SignatureHelp { pos } => {
                    let help = reg.provide_signature_help(&lang_id, &text, pos, &ctx);
                    let mut ed = self.inner.borrow_mut();
                    if let Some(h) = help {
                        ed.decorations_mut().signature_help =
                            SignatureHelpPopupState::show(pos.line, pos.col, h);
                    } else {
                        ed.decorations_mut().signature_help.hide();
                    }
                    changed = true;
                }
                EditorIntelligenceRequest::CodeActions { start, end } => {
                    let actions = reg.provide_code_actions(&lang_id, &text, (start, end), &ctx);
                    let mut ed = self.inner.borrow_mut();
                    if actions.is_empty() {
                        ed.decorations_mut().code_actions.close();
                    } else {
                        ed.decorations_mut().code_actions =
                            CodeActionPopupState::open(start.line, start.col, actions);
                    }
                    changed = true;
                }
                EditorIntelligenceRequest::FormatDocument => {
                    if let Some(formatted) =
                        reg.format_document_with_context(&lang_id, &text, tab_size, &ctx)
                    {
                        self.inner.borrow_mut().set_text(&formatted);
                        changed = true;
                    }
                }
            }
        }

        if let (Some(cb), Some(loc)) = (on_goto_definition, def_to_emit) {
            cb(loc);
        }
        if changed {
            self.notify();
        }
    }
}

/// Reactive Strata hook returning a raw, zero-grammar [`CodeEditorHandle`] across re-renders.
pub fn use_code_editor_raw(initial_text: &str) -> CodeEditorHandle {
    #[cfg(feature = "builtin-lsp")]
    type EditorHookState = (
        Rc<RefCell<CodeEditor>>,
        Rc<std::cell::Cell<bool>>,
        Rc<std::cell::Cell<Option<f32>>>,
        Rc<RefCell<Option<MinimapCache>>>,
        Rc<RefCell<PendingChangeState>>,
        Rc<RefCell<Option<LspAttachment>>>,
    );
    #[cfg(not(feature = "builtin-lsp"))]
    type EditorHookState = (
        Rc<RefCell<CodeEditor>>,
        Rc<std::cell::Cell<bool>>,
        Rc<std::cell::Cell<Option<f32>>>,
        Rc<RefCell<Option<MinimapCache>>>,
        Rc<RefCell<PendingChangeState>>,
    );
    let shared_ref = use_ref::<Option<EditorHookState>>(None);
    let revision = use_signal(0u64);
    #[cfg(feature = "builtin-lsp")]
    let (shared, minimap_dragging, measured_vh, minimap_cache, pending_change, lsp_att) =
        shared_ref.with_mut(|slot| {
            let entry = slot.get_or_insert_with(|| {
                (
                    Rc::new(RefCell::new(CodeEditor::new_raw(initial_text))),
                    Rc::new(std::cell::Cell::new(false)),
                    Rc::new(std::cell::Cell::new(None)),
                    Rc::new(RefCell::new(None)),
                    Rc::new(RefCell::new(PendingChangeState::default())),
                    Rc::new(RefCell::new(None)),
                )
            });
            (
                Rc::clone(&entry.0),
                Rc::clone(&entry.1),
                Rc::clone(&entry.2),
                Rc::clone(&entry.3),
                Rc::clone(&entry.4),
                Rc::clone(&entry.5),
            )
        });
    #[cfg(not(feature = "builtin-lsp"))]
    let (shared, minimap_dragging, measured_vh, minimap_cache, pending_change) =
        shared_ref.with_mut(|slot| {
            let entry = slot.get_or_insert_with(|| {
                (
                    Rc::new(RefCell::new(CodeEditor::new_raw(initial_text))),
                    Rc::new(std::cell::Cell::new(false)),
                    Rc::new(std::cell::Cell::new(None)),
                    Rc::new(RefCell::new(None)),
                    Rc::new(RefCell::new(PendingChangeState::default())),
                )
            });
            (
                Rc::clone(&entry.0),
                Rc::clone(&entry.1),
                Rc::clone(&entry.2),
                Rc::clone(&entry.3),
                Rc::clone(&entry.4),
            )
        });
    CodeEditorHandle::from_parts(
        shared,
        revision,
        minimap_dragging,
        measured_vh,
        minimap_cache,
        pending_change,
        #[cfg(feature = "builtin-lsp")]
        lsp_att,
    )
}

/// Reactive Strata hook returning a persistent [`CodeEditorHandle`] across component re-renders.
#[cfg(feature = "builtin-syntax")]
pub fn use_code_editor(initial_text: &str, language: Language) -> CodeEditorHandle {
    #[cfg(feature = "builtin-lsp")]
    type EditorHookState = (
        Rc<RefCell<CodeEditor>>,
        Rc<std::cell::Cell<bool>>,
        Rc<std::cell::Cell<Option<f32>>>,
        Rc<RefCell<Option<MinimapCache>>>,
        Rc<RefCell<PendingChangeState>>,
        Rc<RefCell<Option<LspAttachment>>>,
    );
    #[cfg(not(feature = "builtin-lsp"))]
    type EditorHookState = (
        Rc<RefCell<CodeEditor>>,
        Rc<std::cell::Cell<bool>>,
        Rc<std::cell::Cell<Option<f32>>>,
        Rc<RefCell<Option<MinimapCache>>>,
        Rc<RefCell<PendingChangeState>>,
    );
    let shared_ref = use_ref::<Option<EditorHookState>>(None);
    let revision = use_signal(0u64);
    #[cfg(feature = "builtin-lsp")]
    let (shared, minimap_dragging, measured_vh, minimap_cache, pending_change, lsp_att) =
        shared_ref.with_mut(|slot| {
            let entry = slot.get_or_insert_with(|| {
                (
                    Rc::new(RefCell::new(CodeEditor::new(initial_text, language))),
                    Rc::new(std::cell::Cell::new(false)),
                    Rc::new(std::cell::Cell::new(None)),
                    Rc::new(RefCell::new(None)),
                    Rc::new(RefCell::new(PendingChangeState::default())),
                    Rc::new(RefCell::new(None)),
                )
            });
            (
                Rc::clone(&entry.0),
                Rc::clone(&entry.1),
                Rc::clone(&entry.2),
                Rc::clone(&entry.3),
                Rc::clone(&entry.4),
                Rc::clone(&entry.5),
            )
        });
    #[cfg(not(feature = "builtin-lsp"))]
    let (shared, minimap_dragging, measured_vh, minimap_cache, pending_change) =
        shared_ref.with_mut(|slot| {
            let entry = slot.get_or_insert_with(|| {
                (
                    Rc::new(RefCell::new(CodeEditor::new(initial_text, language))),
                    Rc::new(std::cell::Cell::new(false)),
                    Rc::new(std::cell::Cell::new(None)),
                    Rc::new(RefCell::new(None)),
                    Rc::new(RefCell::new(PendingChangeState::default())),
                )
            });
            (
                Rc::clone(&entry.0),
                Rc::clone(&entry.1),
                Rc::clone(&entry.2),
                Rc::clone(&entry.3),
                Rc::clone(&entry.4),
            )
        });
    CodeEditorHandle::from_parts(
        shared,
        revision,
        minimap_dragging,
        measured_vh,
        minimap_cache,
        pending_change,
        #[cfg(feature = "builtin-lsp")]
        lsp_att,
    )
}

/// Drop-in Monaco-class interactive `<CodeEditorWidget>` Strata component.
///
/// Supports virtualized rendering, pluggable incremental syntax highlighting, sticky scroll,
/// gutter folding, breakpoints, Git gutter bars, inline color swatches, inlay hints,
/// completion & hover popups, Find & Replace (`Ctrl+F` / `Ctrl+H`), Canvas2D minimap,
/// LSP/syntax diagnostics, multi-cursor editing, and `--strata-editor-*` CSS-variable theming.
#[cfg(feature = "builtin-syntax")]
#[allow(clippy::too_many_arguments)]
#[component]
pub fn CodeEditorWidget(
    handle: CodeEditorHandle,
    language: Option<Language>,
    theme: Option<EditorTheme>,
    show_minimap: Option<bool>,
    show_line_numbers: Option<bool>,
    show_fold_gutter: Option<bool>,
    show_status_bar: Option<bool>,
    read_only: Option<bool>,
    font_size: Option<f32>,
    line_height: Option<f32>,
    viewport_height: Option<f32>,
    on_change: Option<Rc<dyn Fn(String)>>,
    on_change_revision: Option<Rc<dyn Fn(u64)>>,
    on_change_debounce_ms: Option<u64>,
    diagnostics_debounce_ms: Option<u64>,
    class: Option<&'static str>,
) -> View {
    if let Some(lang) = language {
        let needs_switch = handle.inner.borrow().language() != lang;
        if needs_switch {
            handle.inner.borrow_mut().set_language(lang);
        }
    }
    if let Some(ro) = read_only {
        handle.inner.borrow_mut().set_read_only(ro);
    }

    let defaults = CodeEditorOptions::default();
    let options = CodeEditorOptions {
        show_line_numbers: show_line_numbers.unwrap_or(true),
        show_fold_gutter: show_fold_gutter.unwrap_or(true),
        show_minimap: show_minimap.unwrap_or(true),
        show_status_bar: show_status_bar.unwrap_or(true),
        show_sticky_scroll: true,
        read_only: read_only.unwrap_or(false),
        font_size: font_size.unwrap_or(13.0),
        line_height: line_height.unwrap_or(22.0),
        viewport_height,
        theme,
        class: class.unwrap_or("").to_string(),
        on_change,
        on_change_revision,
        on_change_debounce_ms,
        diagnostics_debounce_ms: diagnostics_debounce_ms.or(defaults.diagnostics_debounce_ms),
        ..defaults
    };

    View::new(render_interactive_editor(&handle, &options))
}

/// Raw, zero-grammar interactive `<CodeEditorWidget>` when `builtin-syntax` is disabled.
#[cfg(not(feature = "builtin-syntax"))]
#[allow(clippy::too_many_arguments)]
#[component]
pub fn CodeEditorWidget(
    handle: CodeEditorHandle,
    theme: Option<EditorTheme>,
    show_minimap: Option<bool>,
    show_line_numbers: Option<bool>,
    show_fold_gutter: Option<bool>,
    show_status_bar: Option<bool>,
    read_only: Option<bool>,
    font_size: Option<f32>,
    line_height: Option<f32>,
    viewport_height: Option<f32>,
    on_change: Option<Rc<dyn Fn(String)>>,
    on_change_revision: Option<Rc<dyn Fn(u64)>>,
    on_change_debounce_ms: Option<u64>,
    diagnostics_debounce_ms: Option<u64>,
    class: Option<&'static str>,
) -> View {
    if let Some(ro) = read_only {
        handle.inner.borrow_mut().set_read_only(ro);
    }

    let defaults = CodeEditorOptions::default();
    let options = CodeEditorOptions {
        show_line_numbers: show_line_numbers.unwrap_or(true),
        show_fold_gutter: show_fold_gutter.unwrap_or(true),
        show_minimap: show_minimap.unwrap_or(true),
        show_status_bar: show_status_bar.unwrap_or(true),
        show_sticky_scroll: true,
        read_only: read_only.unwrap_or(false),
        font_size: font_size.unwrap_or(13.0),
        line_height: line_height.unwrap_or(22.0),
        viewport_height,
        theme,
        class: class.unwrap_or("").to_string(),
        on_change,
        on_change_revision,
        on_change_debounce_ms,
        diagnostics_debounce_ms: diagnostics_debounce_ms.or(defaults.diagnostics_debounce_ms),
        ..defaults
    };

    View::new(render_interactive_editor(&handle, &options))
}

/// Alias matching `<CodeEditorView ... />` naming convention.
pub use CodeEditorWidget as CodeEditorView;

/// Builds the full interactive Monaco-class DOM blueprint (with live event listeners,
/// virtualized fold-aware rows, Find & Replace overlay, Canvas2D minimap, and status bar).
pub fn render_interactive_editor(
    handle: &CodeEditorHandle,
    options: &CodeEditorOptions,
) -> NodeBlueprint {
    // Subscribe to reactive revision changes.
    let _rev = handle.version();

    // Auto-attach options.lsp_client if configured and drain queued LSP events non-blockingly.
    #[cfg(feature = "builtin-lsp")]
    {
        if let (Some(client), Some(uri)) = (&options.lsp_client, &options.document_uri) {
            let needs_attach = {
                let att = handle.lsp_attachment.borrow();
                att.as_ref()
                    .is_none_or(|a| !Arc::ptr_eq(&a.client, client) || a.uri != *uri)
            };
            if needs_attach {
                let lang_str = handle.inner.borrow().language_id().as_str().to_string();
                handle.attach_lsp(Arc::clone(client), uri.clone(), lang_str);
            }
        }
        let _ = handle.poll_intelligence_inner(options.on_goto_definition.as_ref(), false, true);
    }

    const DEFAULT_AUTO_VIEWPORT_HEIGHT: f32 = 480.0;
    let auto_measure = options.viewport_height.is_none();
    let effective_vh = options
        .viewport_height
        .or_else(|| handle.measured_viewport_height.get())
        .unwrap_or(DEFAULT_AUTO_VIEWPORT_HEIGHT)
        .max(80.0);

    // Synchronize layout metrics, diagnostics debounce, & fold cache once per render pass.
    {
        let mut ed = handle.inner.borrow_mut();
        ed.set_read_only(options.read_only);
        ed.set_line_height(options.line_height);
        ed.set_viewport_height(effective_vh);
        let measured_cw = cached_mono_char_width(options.font_size);
        let cw = if measured_cw.is_finite() && measured_cw > 2.0 {
            measured_cw
        } else {
            (options.font_size * 0.60).max(5.5)
        };
        ed.set_char_width(cw);
        ed.set_diagnostics_debounce(
            options
                .diagnostics_debounce_ms
                .filter(|&m| m > 0)
                .map(std::time::Duration::from_millis),
        );
        let _ = ed.poll_diagnostics();
        let _ = ed.ensure_folds_cached();
    }

    // Deferred (never re-entrant) diagnostics-change notification.
    if let Some(cb) = options.on_diagnostics_change.as_ref() {
        let rev = handle.inner.borrow().diagnostics_revision();
        let advanced = {
            let mut st = handle.pending_change.borrow_mut();
            if st.last_diag_revision != rev {
                st.last_diag_revision = rev;
                true
            } else {
                false
            }
        };
        if advanced {
            let cb = Rc::clone(cb);
            let h = handle.clone();
            strata_dom::schedule_timeout(std::time::Duration::from_millis(0), move || {
                let diags = h.inner.borrow().diagnostics().all_sorted();
                cb(&diags);
            });
        }
    }

    // Built-in opt-in caret blink timer.
    if options.auto_blink_caret {
        handle.ensure_blink_timer();
    } else if handle.ui.blink_timer.get().is_some() || handle.ui.blink_hidden.get() {
        handle.cancel_blink();
    }
    let caret_vis =
        options.caret_visible && !(options.auto_blink_caret && handle.ui.blink_hidden.get());
    let ctrl_link = handle.ui.ctrl_hover_link.get();

    let ed = handle.inner.borrow();
    let theme = options.theme.clone().unwrap_or_else(|| ed.theme().clone());
    let effective_lh = options.line_height.max(14.0);
    let scroll_top = ed.scroll_top();
    let gutter_width = compute_gutter_width(options);

    let total_visible = ed.visible_line_count().max(1);
    let first_visible = (scroll_top / effective_lh).floor() as usize;
    let visible_count = (effective_vh / effective_lh).ceil() as usize;
    let start_idx = first_visible.saturating_sub(2).min(total_visible);
    let end_idx = (first_visible + visible_count + 6).min(total_visible);
    let visible_slice = ed.visible_logical_slice(start_idx, end_idx);
    let slice_offset_y = -(scroll_top - (start_idx as f32 * effective_lh));

    let primary_pos = ed.cursors().primary().focus;
    let matching_bracket = ed.matching_bracket(primary_pos);
    let active_search_idx = ed.search().active_match_index;
    let active_debug_line = ed.decorations().active_debug_line();
    let has_diags = !ed.diagnostics().is_empty();
    let has_gutter = ed.decorations().has_gutter_markers();
    let has_swatches = ed.decorations().has_color_swatches();
    let has_inlays = ed.decorations().has_inlay_hints();
    let sticky_scopes = if options.show_sticky_scroll {
        ed.enclosing_scopes_at_scroll()
    } else {
        Vec::new()
    };

    let mut row_nodes = Vec::with_capacity(visible_slice.len());

    for &logical_line in &visible_slice {
        let Some(line_str) = ed.buffer().line(logical_line) else {
            continue;
        };
        let is_active_line = logical_line == primary_pos.line;
        let is_debug_line = active_debug_line == Some(logical_line);
        let line_diag_sev = if has_diags {
            ed.diagnostics().max_severity_on_line(logical_line)
        } else {
            None
        };
        let line_diags = if has_diags && line_diag_sev.is_some() {
            ed.diagnostics().diagnostics_on_line(logical_line)
        } else {
            Vec::new()
        };
        let gutter_markers = if has_gutter {
            ed.decorations().gutter_markers_on_line(logical_line)
        } else {
            Vec::new()
        };
        let color_swatches = if has_swatches {
            ed.decorations().color_swatches_on_line(logical_line)
        } else {
            Vec::new()
        };
        let inlay_hints = if has_inlays {
            ed.decorations().inlay_hints_on_line(logical_line)
        } else {
            Vec::new()
        };
        let is_fold_start = ed.is_fold_start(logical_line);
        let hidden_count = ed.folded_hidden_count(logical_line);

        let mut row_children = Vec::with_capacity(4);

        // 1. Breakpoint / Diagnostic dot + Line number + Fold chevron + Git gutter diff bar
        if options.show_line_numbers || options.show_fold_gutter {
            let mut gutter_items = Vec::with_capacity(5);

            // Breakpoint / Debug arrow / Diagnostic indicator (clickable when on_gutter_click is set)
            let bp_marker = gutter_markers.iter().find(|m| {
                matches!(
                    m.kind,
                    GutterMarkerKind::Breakpoint
                        | GutterMarkerKind::BreakpointDisabled
                        | GutterMarkerKind::BreakpointConditional
                        | GutterMarkerKind::DebugCurrentLine
                        | GutterMarkerKind::Custom { .. }
                )
            });

            let mut marker_attrs = Vec::new();
            let marker_child: Vec<NodeBlueprint>;
            let marker_class: String;

            if let Some(bm) = bp_marker {
                if let Some(tip) = &bm.tooltip {
                    marker_attrs.push(Attribute::property("title", tip.clone()));
                }
                match &bm.kind {
                    GutterMarkerKind::Breakpoint => {
                        marker_class =
                            "inline-flex items-center justify-center w-3 h-3 mr-0.5 shrink-0 cursor-pointer"
                                .to_string();
                        marker_attrs.push(Attribute::property("data-breakpoint", "active"));
                        marker_child = vec![NodeBlueprint::element(
                            Tag::Span,
                            vec!["inline-block w-2.5 h-2.5 rounded-full".to_string()],
                            vec![Attribute::property("style", "background-color: #e51400;")],
                            Vec::new(),
                        )];
                    }
                    GutterMarkerKind::BreakpointDisabled => {
                        marker_class =
                            "inline-flex items-center justify-center w-3 h-3 mr-0.5 shrink-0 cursor-pointer"
                                .to_string();
                        marker_attrs.push(Attribute::property("data-breakpoint", "disabled"));
                        marker_child = vec![NodeBlueprint::element(
                            Tag::Span,
                            vec!["inline-block w-2.5 h-2.5 rounded-full border".to_string()],
                            vec![Attribute::property(
                                "style",
                                "border-color: #848484; background-color: transparent;",
                            )],
                            Vec::new(),
                        )];
                    }
                    GutterMarkerKind::BreakpointConditional => {
                        marker_class =
                            "inline-flex items-center justify-center w-3 h-3 mr-0.5 shrink-0 cursor-pointer"
                                .to_string();
                        marker_attrs.push(Attribute::property("data-breakpoint", "conditional"));
                        marker_child = vec![NodeBlueprint::element(
                            Tag::Span,
                            vec!["inline-block w-2.5 h-2.5 rounded-full".to_string()],
                            vec![Attribute::property("style", "background-color: #f97316;")],
                            Vec::new(),
                        )];
                    }
                    GutterMarkerKind::DebugCurrentLine => {
                        marker_class =
                            "inline-flex items-center justify-center w-3 h-3 mr-0.5 text-[10px] shrink-0"
                                .to_string();
                        marker_attrs.push(Attribute::property("data-debug-current", "true"));
                        marker_attrs.push(Attribute::property("style", "color: #eab308;"));
                        marker_child = vec![NodeBlueprint::text("▶")];
                    }
                    GutterMarkerKind::Custom { color, glyph } => {
                        marker_class =
                            "inline-flex items-center justify-center w-3 h-3 mr-0.5 text-[10px] shrink-0"
                                .to_string();
                        marker_attrs.push(Attribute::property("style", format!("color: {color};")));
                        marker_child = vec![NodeBlueprint::text(glyph.clone())];
                    }
                    _ => {
                        marker_class = "inline-block w-3 h-3 mr-0.5 shrink-0".to_string();
                        marker_child = Vec::new();
                    }
                }
            } else if let Some(sev) = line_diag_sev {
                let tooltip = line_diags
                    .first()
                    .map(|d| d.message.clone())
                    .unwrap_or_default();
                marker_class =
                    "inline-flex items-center justify-center w-3 h-3 mr-0.5 shrink-0".to_string();
                marker_attrs.push(Attribute::property("data-diag-severity", sev.label()));
                marker_attrs.push(Attribute::property("title", tooltip));
                marker_child = vec![NodeBlueprint::element(
                    Tag::Span,
                    vec!["inline-block w-2 h-2 rounded-full".to_string()],
                    vec![Attribute::property(
                        "style",
                        format!("background-color: {};", theme.diagnostic_css(sev)),
                    )],
                    Vec::new(),
                )];
            } else {
                marker_class =
                    "inline-flex items-center justify-center w-3 h-3 mr-0.5 shrink-0 cursor-pointer"
                        .to_string();
                marker_child = Vec::new();
            }

            if let Some(on_gutter) = options.on_gutter_click.clone() {
                marker_attrs.push(Attribute::property(
                    "data-gutter-click-line",
                    logical_line.to_string(),
                ));
                marker_attrs.push(Attribute::event_listener(EventType::Click, move |e: Event| {
                    e.stop_propagation();
                    on_gutter(logical_line);
                }));
            }

            gutter_items.push(NodeBlueprint::element(
                Tag::Span,
                vec![marker_class],
                marker_attrs,
                marker_child,
            ));

            // Line number
            if options.show_line_numbers {
                let num_color = if is_active_line {
                    &theme.gutter_active_fg
                } else {
                    &theme.gutter_fg
                };
                let mut ln_attrs = vec![Attribute::property("style", format!("color: {};", num_color))];
                if let Some(on_gutter) = options.on_gutter_click.clone() {
                    ln_attrs.push(Attribute::event_listener(EventType::Click, move |e: Event| {
                        e.stop_propagation();
                        on_gutter(logical_line);
                    }));
                }
                gutter_items.push(NodeBlueprint::element(
                    Tag::Span,
                    vec!["w-9 text-right pr-1.5 select-none font-mono text-xs shrink-0 whitespace-nowrap cursor-pointer".to_string()],
                    ln_attrs,
                    vec![NodeBlueprint::text((logical_line + 1).to_string())],
                ));
            }

            // Clickable fold chevron
            if options.show_fold_gutter {
                if is_fold_start {
                    let is_folded = ed.is_folded(logical_line);
                    let chevron = if is_folded { "▸" } else { "▾" };
                    let h_fold = handle.clone();
                    gutter_items.push(NodeBlueprint::element(
                        Tag::Button,
                        vec![
                            "w-4 h-4 flex items-center justify-center text-[11px] select-none cursor-pointer bg-transparent border-0 p-0 shrink-0"
                                .to_string(),
                        ],
                        vec![
                            Attribute::property("data-fold-toggle", logical_line.to_string()),
                            Attribute::property(
                                "title",
                                if is_folded { "Expand fold" } else { "Collapse fold" },
                            ),
                            Attribute::property(
                                "style",
                                format!("color: {};", theme.gutter_active_fg),
                            ),
                            Attribute::event_listener(EventType::Click, move |e: Event| {
                                e.stop_propagation();
                                h_fold.with_editor_mut(|editor| {
                                    editor.toggle_fold_at(logical_line);
                                });
                            }),
                        ],
                        vec![NodeBlueprint::text(chevron)],
                    ));
                } else {
                    gutter_items.push(NodeBlueprint::element(
                        Tag::Span,
                        vec!["w-4 shrink-0 select-none".to_string()],
                        Vec::new(),
                        Vec::new(),
                    ));
                }
            }

            // Git diff vertical indicator bar on right edge of gutter
            let git_marker = gutter_markers.iter().find(|m| {
                matches!(
                    m.kind,
                    GutterMarkerKind::GitAdded
                        | GutterMarkerKind::GitModified
                        | GutterMarkerKind::GitDeleted
                )
            });
            if let Some(gm) = git_marker {
                let (git_attr, git_color) = match gm.kind {
                    GutterMarkerKind::GitAdded => ("added", "#2ea043"),
                    GutterMarkerKind::GitModified => ("modified", "#007acc"),
                    GutterMarkerKind::GitDeleted => ("deleted", "#f85149"),
                    _ => ("", "transparent"),
                };
                gutter_items.push(NodeBlueprint::element(
                    Tag::Span,
                    vec!["inline-block w-[3px] h-full shrink-0 ml-auto".to_string()],
                    vec![
                        Attribute::property("data-git-gutter", git_attr),
                        Attribute::property("style", format!("background-color: {git_color};")),
                    ],
                    Vec::new(),
                ));
            } else {
                gutter_items.push(NodeBlueprint::element(
                    Tag::Span,
                    vec!["inline-block w-[3px] h-full shrink-0 ml-auto".to_string()],
                    Vec::new(),
                    Vec::new(),
                ));
            }

            row_children.push(NodeBlueprint::element(
                Tag::Div,
                vec!["flex items-center h-full pl-1 pr-0.5 select-none shrink-0 border-r".to_string()],
                vec![Attribute::property(
                    "style",
                    format!(
                        "width: {:.0}px; background-color: {}; border-color: {};",
                        gutter_width, theme.gutter_bg, theme.border
                    ),
                )],
                gutter_items,
            ));
        }

        // 2. Syntax-colored code content with search matches, bracket match, carets,
        //    inline color swatches, inlay hints, diagnostics, and fold badge
        let tokens = ed.tokenize_line_cached(logical_line, line_str);
        let search_matches = if ed.search().is_open {
            ed.search().matches_on_line(logical_line)
        } else {
            Vec::new()
        };
        let line_selections: Vec<(usize, usize)> = ed
            .cursors()
            .all()
            .iter()
            .filter_map(|sel| {
                let (s, e) = sel.ordered_range();
                if sel.is_collapsed() || logical_line < s.line || logical_line > e.line {
                    return None;
                }
                let start_c = if logical_line == s.line { s.col } else { 0 };
                let end_c = if logical_line == e.line {
                    e.col
                } else {
                    line_str.chars().count()
                };
                Some((start_c, end_c))
            })
            .collect();
        let line_carets: Vec<usize> = ed
            .cursors()
            .all()
            .iter()
            .filter(|sel| sel.focus.line == logical_line)
            .map(|sel| sel.focus.col)
            .collect();

        let line_char_len = line_str.chars().count();
        let line_diag_spans: Vec<(usize, usize, DiagnosticSeverity)> = line_diags
            .iter()
            .map(|d| {
                let s = if logical_line == d.start.line {
                    d.start.col.min(line_char_len)
                } else {
                    0
                };
                let e = if logical_line == d.end.line {
                    d.end.col.min(line_char_len)
                } else {
                    line_char_len
                };
                let end = if e <= s {
                    (s + 1).min(line_char_len.max(1))
                } else {
                    e
                };
                (s, end, d.severity)
            })
            .collect();

        let mut code_spans = build_themed_line_spans_ex(
            line_str,
            &tokens,
            &theme,
            &search_matches,
            active_search_idx,
            &line_selections,
            matching_bracket
                .filter(|p| p.line == logical_line)
                .map(|p| p.col),
            &line_carets,
            &line_diag_spans,
            &color_swatches,
            &inlay_hints,
            effective_lh,
            ed.render_whitespace(),
            ed.render_control_chars(),
            options.font_size,
            caret_vis,
            &options.cursor_style,
            ctrl_link
                .filter(|(l, _, _)| *l == logical_line)
                .map(|(_, a, b)| (a, b)),
        );

        // Collapsed fold pill `⋯ N lines`
        if let Some(hidden) = hidden_count {
            let h_unfold = handle.clone();
            code_spans.push(NodeBlueprint::element(
                Tag::Button,
                vec![
                    "ml-2 px-1.5 py-0.5 rounded text-[11px] font-mono leading-none whitespace-nowrap shrink-0 cursor-pointer border-0"
                        .to_string(),
                ],
                vec![
                    Attribute::property("data-fold-badge", logical_line.to_string()),
                    Attribute::property(
                        "style",
                        format!(
                            "background-color: {}; color: {};",
                            theme.fold_badge_bg, theme.fold_badge_fg
                        ),
                    ),
                    Attribute::event_listener(EventType::Click, move |e: Event| {
                        e.stop_propagation();
                        h_unfold.with_editor_mut(|editor| {
                            editor.toggle_fold_at(logical_line);
                        });
                    }),
                ],
                vec![NodeBlueprint::text(format!("⋯ {hidden} lines"))],
            ));
        }

        let mut code_attrs = vec![Attribute::property("data-line-index", logical_line.to_string())];
        if line_diag_sev.is_some() {
            code_attrs.push(Attribute::property("data-has-diagnostic", "true"));
        }

        let row_cursor_cls = if ctrl_link.is_some() {
            "cursor-pointer"
        } else {
            "cursor-text"
        };
        row_children.push(NodeBlueprint::element(
            Tag::Div,
            vec![
                format!("flex-1 min-w-0 h-full flex items-center pl-2.5 pr-4 whitespace-pre font-mono relative overflow-hidden {row_cursor_cls}"),
            ],
            code_attrs,
            code_spans,
        ));

        let row_bg = if is_debug_line {
            format!(
                "height: {:.1}px; line-height: {:.1}px; background-color: rgba(234, 179, 8, 0.16);",
                effective_lh, effective_lh
            )
        } else if is_active_line {
            format!(
                "height: {:.1}px; line-height: {:.1}px; background-color: {};",
                effective_lh, effective_lh, theme.line_highlight
            )
        } else {
            format!(
                "height: {:.1}px; line-height: {:.1}px;",
                effective_lh, effective_lh
            )
        };

        row_nodes.push(NodeBlueprint::element(
            Tag::Div,
            vec!["flex items-center w-full shrink-0 overflow-hidden".to_string()],
            vec![
                Attribute::property("data-editor-row", logical_line.to_string()),
                Attribute::property("style", row_bg),
            ],
            row_children,
        ));
    }

    let slice_container = NodeBlueprint::element(
        Tag::Div,
        vec!["flex flex-col w-full relative".to_string()],
        vec![
            Attribute::property("data-editor-slice", "true"),
            Attribute::property("style", format!("top: {:.2}px;", slice_offset_y)),
        ],
        row_nodes,
    );

    let mut viewport_children = vec![slice_container];

    // Optional Sticky Scroll header pinned at top of editor viewport
    if !sticky_scopes.is_empty() {
        let mut scope_rows = Vec::with_capacity(sticky_scopes.len());
        for scope in &sticky_scopes {
            let jump_line = scope.line_idx;
            let h_jump = handle.clone();
            let sticky_tokens = ed.tokenize_line_cached(jump_line, scope.text.as_str());
            let sticky_spans = build_themed_line_spans(
                scope.text.as_str(),
                &sticky_tokens,
                &theme,
                &[],
                0,
                &[],
                None,
                &[],
                &[],
                &[],
                &[],
                effective_lh,
                RenderWhitespace::None,
                false,
                options.font_size,
                false,
                &options.cursor_style,
            );
            scope_rows.push(NodeBlueprint::element(
                Tag::Div,
                vec![
                    "flex items-center w-full font-mono cursor-pointer whitespace-pre overflow-hidden shrink-0 hover:bg-white/5"
                        .to_string(),
                ],
                vec![
                    Attribute::property("data-sticky-line", jump_line.to_string()),
                    Attribute::property(
                        "style",
                        format!(
                            "height: {:.1}px; line-height: {:.1}px; font-size: {:.1}px; color: {};",
                            effective_lh, effective_lh, options.font_size, theme.fg
                        ),
                    ),
                    Attribute::event_listener(EventType::Click, move |e: Event| {
                        e.stop_propagation();
                        h_jump.with_editor_mut(|editor| {
                            editor.set_scroll_top(jump_line as f32 * effective_lh);
                        });
                    }),
                ],
                vec![
                    NodeBlueprint::element(
                        Tag::Div,
                        vec!["h-full flex items-center justify-end pr-4 select-none text-xs shrink-0 border-r".to_string()],
                        vec![Attribute::property(
                            "style",
                            format!(
                                "width: {:.0}px; background-color: {}; border-color: {}; color: {};",
                                gutter_width, theme.gutter_bg, theme.border, theme.gutter_fg
                            ),
                        )],
                        vec![NodeBlueprint::text((jump_line + 1).to_string())],
                    ),
                    NodeBlueprint::element(
                        Tag::Div,
                        vec!["flex-1 min-w-0 h-full flex items-center pl-2.5 pr-4 whitespace-pre font-mono overflow-hidden relative".to_string()],
                        Vec::new(),
                        sticky_spans,
                    ),
                ],
            ));
        }
        viewport_children.push(NodeBlueprint::element(
            Tag::Div,
            vec!["absolute top-0 left-0 right-0 flex flex-col border-b z-20".to_string()],
            vec![
                Attribute::property("data-editor-sticky-scroll", "true"),
                Attribute::property(
                    "style",
                    format!(
                        "background-color: {}; border-color: {};",
                        theme.bg, theme.border
                    ),
                ),
            ],
            scope_rows,
        ));
    }

    // Optional Floating Inline Find & Replace Overlay
    if ed.search().is_open {
        viewport_children.push(build_find_replace_bar(
            handle,
            &ed,
            &theme,
            options.on_change.clone(),
            options.on_change_revision.clone(),
            options.on_change_debounce_ms,
            options.diagnostics_debounce_ms,
        ));
    }

    // Optional Floating Go to Line[:Col] Quick-Jump Overlay (`Ctrl+G`)
    if handle.is_goto_line_open() {
        viewport_children.push(build_goto_line_bar(handle, &theme, ed.line_count()));
    }

    // Optional IntelliSense Completion Popup
    if ed.decorations().completion.visible && !ed.decorations().completion.items.is_empty() {
        let comp = &ed.decorations().completion;
        let anchor_row = ed
            .logical_to_display_row(comp.anchor_line)
            .unwrap_or(comp.anchor_line);
        let top_px = ((anchor_row + 1) as f32 * effective_lh - scroll_top)
            .clamp(4.0, (effective_vh - 140.0).max(4.0));
        let left_px = (gutter_width + 10.0 + ed.col_to_x(comp.anchor_line, comp.anchor_col))
            .clamp(gutter_width + 8.0, 520.0);

        let mut comp_rows = Vec::new();
        for (idx, item) in comp.items.iter().take(12).enumerate() {
            let is_sel = idx == comp.selected;
            let h_comp = handle.clone();
            let on_accept = options.on_completion_accept.clone();
            let on_chg = options.on_change.clone();
            let on_chg_rev = options.on_change_revision.clone();
            let chg_debounce = options.on_change_debounce_ms;
            let diag_debounce = options.diagnostics_debounce_ms;
            let row_bg = if is_sel {
                theme.selection_bg.as_str()
            } else {
                "transparent"
            };
            let mut row_kids = vec![
                NodeBlueprint::element(
                    Tag::Span,
                    vec!["inline-flex items-center justify-center w-4 h-4 rounded text-[10px] font-bold mr-1.5 shrink-0".to_string()],
                    vec![Attribute::property(
                        "style",
                        format!("background-color: {}; color: {};", theme.border, theme.caret),
                    )],
                    vec![NodeBlueprint::text(item.kind.short_badge())],
                ),
                NodeBlueprint::element(
                    Tag::Span,
                    vec!["text-xs font-mono truncate".to_string()],
                    vec![Attribute::property("style", format!("color: {};", theme.fg))],
                    vec![NodeBlueprint::text(item.label.clone())],
                ),
            ];
            if let Some(detail) = &item.detail {
                row_kids.push(NodeBlueprint::element(
                    Tag::Span,
                    vec!["text-[11px] font-mono ml-auto pl-3 truncate".to_string()],
                    vec![Attribute::property(
                        "style",
                        format!("color: {};", theme.gutter_fg),
                    )],
                    vec![NodeBlueprint::text(detail.clone())],
                ));
            }
            comp_rows.push(NodeBlueprint::element(
                Tag::Div,
                vec!["flex items-center px-2 py-1 cursor-pointer whitespace-nowrap".to_string()],
                vec![
                    Attribute::property("data-completion-item", item.label.clone()),
                    Attribute::property("data-selected", if is_sel { "true" } else { "false" }),
                    Attribute::property("style", format!("background-color: {row_bg};")),
                    Attribute::event_listener(EventType::Click, move |e: Event| {
                        e.stop_propagation();
                        let (accepted, before_rev) = h_comp.with_editor_mut(|editor| {
                            let before_rev = editor.edit_revision();
                            editor.decorations_mut().completion.selected = idx;
                            (editor.accept_completion(), before_rev)
                        });
                        if let (Some(cb), Some(lbl)) = (&on_accept, accepted) {
                            cb(lbl);
                        }
                        h_comp.notify_edit_change(
                            before_rev,
                            on_chg.as_ref(),
                            on_chg_rev.as_ref(),
                            chg_debounce,
                            diag_debounce,
                        );
                    }),
                ],
                row_kids,
            ));
        }

        viewport_children.push(NodeBlueprint::element(
            Tag::Div,
            vec!["absolute flex flex-col rounded border shadow-lg z-30 min-w-[240px] max-w-[420px] overflow-hidden".to_string()],
            vec![
                Attribute::property("data-editor-completion-popup", "true"),
                Attribute::property(
                    "style",
                    format!(
                        "top: {:.1}px; left: {:.1}px; background-color: {}; border-color: {};",
                        top_px, left_px, theme.panel_bg, theme.panel_border
                    ),
                ),
            ],
            comp_rows,
        ));
    }

    // Optional Floating Hover Documentation Card
    if ed.decorations().hover.visible {
        if let Some(info) = &ed.decorations().hover.info {
            let hover = &ed.decorations().hover;
            let anchor_row = ed
                .logical_to_display_row(hover.anchor_line)
                .unwrap_or(hover.anchor_line);
            let max_h = 260.0_f32.min((effective_vh - 16.0).max(64.0));
            let top_px = ((anchor_row + 1) as f32 * effective_lh - scroll_top)
                .clamp(4.0, (effective_vh - 72.0).max(4.0));
            let max_h_clamped = max_h.min((effective_vh - top_px - 6.0).max(56.0));
            let left_px = (gutter_width + 10.0 + ed.col_to_x(hover.anchor_line, hover.anchor_col))
                .clamp(gutter_width + 8.0, 440.0);

            let hover_kids = render_hover_markdown(info, &theme);
            let h_hover_enter = handle.clone();
            let h_hover_leave = handle.clone();

            viewport_children.push(NodeBlueprint::element(
                Tag::Div,
                vec!["absolute rounded border px-2.5 py-1.5 text-[12px] font-sans leading-snug shadow-lg z-30 max-w-[460px] max-h-[260px] overflow-y-auto select-text cursor-text flex flex-col gap-0.5".to_string()],
                vec![
                    Attribute::property("data-editor-hover-popup", "true"),
                    Attribute::property(
                        "style",
                        format!(
                            "top: {:.1}px; left: {:.1}px; max-height: {:.1}px; background-color: {}; color: {}; border-color: {};",
                            top_px, left_px, max_h_clamped, theme.panel_bg, theme.fg, theme.panel_border
                        ),
                    ),
                    Attribute::event_listener(EventType::MouseMove, |e: Event| {
                        e.stop_propagation();
                    }),
                    Attribute::event_listener(EventType::MouseDown, |e: Event| {
                        e.stop_propagation();
                    }),
                    Attribute::event_listener(EventType::Wheel, |e: Event| {
                        e.stop_propagation();
                    }),
                    Attribute::event_listener(EventType::MouseEnter, move |_| {
                        h_hover_enter.ui.pointer_in_hover_popup.set(true);
                        if let Some(tid) = h_hover_enter.ui.hover_hide_timer.take() {
                            strata_dom::cancel_timeout(tid);
                        }
                    }),
                    Attribute::event_listener(EventType::MouseLeave, move |_| {
                        h_hover_leave.ui.pointer_in_hover_popup.set(false);
                        h_hover_leave.schedule_hover_hide();
                    }),
                ],
                hover_kids,
            ));
        }
    }

    // Optional Floating Signature Help Card (`Ctrl+Shift+Space` / `(` / `,`)
    if ed.decorations().signature_help.visible {
        if let Some(help) = &ed.decorations().signature_help.help {
            if let Some(sig) = help
                .signatures
                .get(help.active_signature)
                .or_else(|| help.signatures.first())
            {
                let sh = &ed.decorations().signature_help;
                let anchor_row = ed
                    .logical_to_display_row(sh.anchor_line)
                    .unwrap_or(sh.anchor_line);
                let top_px = (anchor_row as f32 * effective_lh - scroll_top - 42.0)
                    .clamp(4.0, (effective_vh - 64.0).max(4.0));
                let left_px = (gutter_width + 10.0 + ed.col_to_x(sh.anchor_line, sh.anchor_col))
                    .clamp(gutter_width + 8.0, 480.0);

                let mut sh_kids = vec![NodeBlueprint::element(
                    Tag::Div,
                    vec!["font-semibold whitespace-pre-wrap".to_string()],
                    vec![Attribute::property(
                        "style",
                        format!("color: {};", theme.caret),
                    )],
                    vec![NodeBlueprint::text(sig.label.clone())],
                )];
                if let Some(doc) = &sig.documentation {
                    if !doc.is_empty() {
                        sh_kids.push(NodeBlueprint::element(
                            Tag::Div,
                            vec!["text-[11px] opacity-85 pt-0.5 whitespace-pre-wrap".to_string()],
                            Vec::new(),
                            vec![NodeBlueprint::text(doc.clone())],
                        ));
                    }
                }
                viewport_children.push(NodeBlueprint::element(
                    Tag::Div,
                    vec!["absolute rounded border px-2.5 py-1 text-xs font-mono shadow-lg z-30 max-w-[520px] max-h-[240px] overflow-y-auto select-text cursor-text flex flex-col".to_string()],
                    vec![
                        Attribute::property("data-editor-signature-help-popup", "true"),
                        Attribute::property(
                            "style",
                            format!(
                                "top: {:.1}px; left: {:.1}px; background-color: {}; color: {}; border-color: {};",
                                top_px, left_px, theme.panel_bg, theme.fg, theme.panel_border
                            ),
                        ),
                        Attribute::event_listener(EventType::MouseMove, |e: Event| {
                            e.stop_propagation();
                        }),
                        Attribute::event_listener(EventType::MouseDown, |e: Event| {
                            e.stop_propagation();
                        }),
                        Attribute::event_listener(EventType::Wheel, |e: Event| {
                            e.stop_propagation();
                        }),
                    ],
                    sh_kids,
                ));
            }
        }
    }

    // Optional Code Action / Quick Fix Popup (`Ctrl+.`)
    if ed.decorations().code_actions.visible && !ed.decorations().code_actions.actions.is_empty() {
        let ca = &ed.decorations().code_actions;
        let anchor_row = ed
            .logical_to_display_row(ca.anchor_line)
            .unwrap_or(ca.anchor_line);
        let top_px = ((anchor_row + 1) as f32 * effective_lh - scroll_top)
            .clamp(4.0, (effective_vh - 120.0).max(4.0));
        let left_px = (gutter_width + 10.0 + ed.col_to_x(ca.anchor_line, ca.anchor_col))
            .clamp(gutter_width + 8.0, 480.0);

        let mut action_rows = Vec::new();
        for (idx, action) in ca.actions.iter().take(10).enumerate() {
            let is_sel = idx == ca.selected;
            let h_ca = handle.clone();
            let on_ca = options.on_code_action.clone();
            let on_chg = options.on_change.clone();
            let on_chg_rev = options.on_change_revision.clone();
            let chg_debounce = options.on_change_debounce_ms;
            let diag_debounce = options.diagnostics_debounce_ms;
            let row_bg = if is_sel {
                theme.selection_bg.as_str()
            } else {
                "transparent"
            };
            action_rows.push(NodeBlueprint::element(
                Tag::Div,
                vec!["flex items-center px-2 py-1 cursor-pointer whitespace-nowrap text-xs font-mono".to_string()],
                vec![
                    Attribute::property("data-code-action-item", action.title.clone()),
                    Attribute::property("data-selected", if is_sel { "true" } else { "false" }),
                    Attribute::property("style", format!("background-color: {row_bg}; color: {};", theme.fg)),
                    Attribute::event_listener(EventType::Click, move |e: Event| {
                        e.stop_propagation();
                        let (accepted, before_rev) = h_ca.with_editor_mut(|editor| {
                            let before_rev = editor.edit_revision();
                            editor.decorations_mut().code_actions.selected = idx;
                            (editor.accept_code_action(), before_rev)
                        });
                        if let (Some(cb), Some(act)) = (&on_ca, accepted) {
                            cb(act);
                        }
                        h_ca.notify_edit_change(
                            before_rev,
                            on_chg.as_ref(),
                            on_chg_rev.as_ref(),
                            chg_debounce,
                            diag_debounce,
                        );
                    }),
                ],
                vec![NodeBlueprint::text(action.title.clone())],
            ));
        }

        viewport_children.push(NodeBlueprint::element(
            Tag::Div,
            vec!["absolute flex flex-col rounded border shadow-lg z-30 min-w-[220px] max-w-[440px] overflow-hidden".to_string()],
            vec![
                Attribute::property("data-editor-code-action-popup", "true"),
                Attribute::property(
                    "style",
                    format!(
                        "top: {:.1}px; left: {:.1}px; background-color: {}; border-color: {};",
                        top_px, left_px, theme.panel_bg, theme.panel_border
                    ),
                ),
                Attribute::event_listener(EventType::MouseMove, |e: Event| {
                    e.stop_propagation();
                }),
                Attribute::event_listener(EventType::MouseDown, |e: Event| {
                    e.stop_propagation();
                }),
                Attribute::event_listener(EventType::Wheel, |e: Event| {
                    e.stop_propagation();
                }),
            ],
            action_rows,
        ));
    }

    // Built-in Default Right-Click Context Menu (when host does not supply `on_context_menu`)
    if options.on_context_menu.is_none() {
        if let Some((menu_x, menu_y)) = handle.ui.context_menu_pos.get() {
            viewport_children.push(build_default_context_menu(
                handle,
                &theme,
                menu_x,
                menu_y,
                effective_vh,
                options.language_registry.clone(),
                options.document_uri.clone(),
                options.workspace_root.clone(),
                options.on_goto_definition.clone(),
                options.on_change.clone(),
                options.on_change_revision.clone(),
                options.on_change_debounce_ms,
                options.diagnostics_debounce_ms,
            ));
        }
    }

    // Main virtualized viewport pane with exact coordinate frame, I-beam cursor, pointer capture,
    // double/triple-click drag, Alt+Click / Ctrl+Click multi-cursor, Ctrl+Click go-to-definition,
    // and right-click context hook.
    let code_left_offset = if options.show_line_numbers || options.show_fold_gutter {
        gutter_width + 10.0
    } else {
        10.0
    };
    let h_down = handle.clone();
    let h_move = handle.clone();
    let h_leave = handle.clone();
    let h_up = handle.clone();
    let h_wheel = handle.clone();
    let on_ctx = options.on_context_menu.clone();
    let on_focus_down = options.on_focus.clone();
    let reg_down = options.language_registry.clone();
    let reg_move = options.language_registry.clone();
    let doc_uri_down = options.document_uri.clone();
    let doc_uri_move = options.document_uri.clone();
    let ws_root_down = options.workspace_root.clone();
    let ws_root_move = options.workspace_root.clone();
    let on_def_down = options.on_goto_definition.clone();
    let flex_fill = auto_measure || options.class.contains("flex-1");
    let viewport_style = if flex_fill {
        format!("font-size: {:.1}px;", options.font_size)
    } else {
        format!(
            "height: {:.1}px; font-size: {:.1}px;",
            effective_vh, options.font_size
        )
    };
    let auto_blink_down = options.auto_blink_caret;
    let auto_blink_key = options.auto_blink_caret;
    let auto_blink_input = options.auto_blink_caret;
    let mut viewport_attrs = vec![
        Attribute::property("data-editor-viewport", "true"),
        Attribute::property("style", viewport_style),
        Attribute::event_listener(EventType::MouseDown, move |e: Event| {
            if let Some(tid) = h_down.hover_timer.take() {
                strata_dom::cancel_timeout(tid);
            }
            if let Some(tid) = h_down.ui.hover_hide_timer.take() {
                strata_dom::cancel_timeout(tid);
            }
            if auto_blink_down {
                h_down.cancel_blink();
                h_down.ensure_blink_timer();
            }
            if let Some(cb) = &on_focus_down {
                cb();
            }
            {
                let mut ed = h_down.inner.borrow_mut();
                if ed.decorations().hover.visible {
                    ed.decorations_mut().hover.hide();
                }
            }
            if e.button == 2 {
                h_down.with_editor_mut(|editor| {
                    editor.handle_pointer_down_ex(
                        e.offset_x as f32,
                        e.offset_y as f32,
                        e.detail,
                        e.alt_key,
                        e.shift_key,
                        e.ctrl_key || e.meta_key,
                        e.button,
                        code_left_offset,
                    );
                });
                if let Some(cb) = &on_ctx {
                    cb(e.client_x as f32, e.client_y as f32);
                } else {
                    h_down
                        .ui
                        .context_menu_pos
                        .set(Some((e.offset_x as f32, e.offset_y as f32)));
                    h_down.notify();
                }
                return;
            }
            if h_down.ui.context_menu_pos.take().is_some() {
                h_down.notify();
            }
            // Ctrl+Click (or Cmd+Click) Go-to-Definition when multi-cursor modifier is Alt
            let trigger_def = (e.ctrl_key || e.meta_key)
                && !e.alt_key
                && !e.shift_key
                && e.button == 0
                && h_down.inner.borrow().multi_cursor_modifier() != MultiCursorModifier::CtrlCmd;
            e.set_pointer_capture(e.pointer_id);
            h_down.with_editor_mut(|editor| {
                editor.handle_pointer_down_ex(
                    e.offset_x as f32,
                    e.offset_y as f32,
                    e.detail,
                    e.alt_key,
                    e.shift_key,
                    e.ctrl_key || e.meta_key,
                    e.button,
                    code_left_offset,
                );
                if trigger_def {
                    let pos = editor.cursors().primary().focus;
                    editor.push_intelligence_request(EditorIntelligenceRequest::Definition { pos });
                }
            });
            if trigger_def {
                h_down.flush_intelligence_requests(
                    reg_down.as_ref(),
                    doc_uri_down.as_deref(),
                    ws_root_down.as_deref(),
                    on_def_down.as_ref(),
                );
            }
        }),
        Attribute::event_listener(EventType::MouseMove, move |e: Event| {
            let next_link = if (reg_move.is_some() || h_move.has_lsp())
                && (e.ctrl_key || e.meta_key)
                && !e.alt_key
                && !e.shift_key
                && (e.buttons & 1 == 0)
                && (e.offset_x as f32) >= code_left_offset
            {
                let ed = h_move.inner.borrow();
                let pos = ed.position_from_point(
                    e.offset_x as f32,
                    e.offset_y as f32,
                    code_left_offset,
                );
                ed.navigable_token_range_at(pos)
            } else {
                None
            };
            if h_move.ui.ctrl_hover_link.get() != next_link {
                h_move.ui.ctrl_hover_link.set(next_link);
                h_move.notify();
            }

            if e.buttons & 1 != 0 {
                if let Some(tid) = h_move.hover_timer.take() {
                    strata_dom::cancel_timeout(tid);
                }
                let changed = {
                    let mut editor = h_move.inner.borrow_mut();
                    editor.handle_pointer_drag(
                        e.offset_x as f32,
                        e.offset_y as f32,
                        code_left_offset,
                    )
                };
                if changed {
                    h_move.notify();
                }
            } else if (reg_move.is_some() || h_move.has_lsp())
                && (e.offset_x as f32) >= code_left_offset
            {
                let pos = h_move.inner.borrow().position_from_point(
                    e.offset_x as f32,
                    e.offset_y as f32,
                    code_left_offset,
                );
                if h_move.last_hover_cell.get() == Some(pos) {
                    return;
                }
                h_move.last_hover_cell.set(Some(pos));
                if let Some(tid) = h_move.hover_timer.take() {
                    strata_dom::cancel_timeout(tid);
                }
                if h_move.inner.borrow().decorations().hover.visible
                    && !h_move.ui.pointer_in_hover_popup.get()
                {
                    h_move.schedule_hover_hide();
                }
                let h_timer = h_move.clone();
                let reg_timer = reg_move.clone();
                let doc_uri_timer = doc_uri_move.clone();
                let ws_root_timer = ws_root_move.clone();
                let tid = strata_dom::schedule_timeout(
                    std::time::Duration::from_millis(350),
                    move || {
                        h_timer.hover_timer.set(None);
                        if h_timer.inner.borrow().is_pointer_dragging()
                            || h_timer.last_hover_cell.get() != Some(pos)
                            || h_timer.ui.pointer_in_hover_popup.get()
                        {
                            return;
                        }
                        if let Some(hide_tid) = h_timer.ui.hover_hide_timer.take() {
                            strata_dom::cancel_timeout(hide_tid);
                        }
                        {
                            let mut ed = h_timer.inner.borrow_mut();
                            ed.push_intelligence_request(EditorIntelligenceRequest::Hover { pos });
                        }
                        h_timer.flush_intelligence_requests(
                            reg_timer.as_ref(),
                            doc_uri_timer.as_deref(),
                            ws_root_timer.as_deref(),
                            None,
                        );
                        if h_timer.inner.borrow().decorations().hover.visible {
                            h_timer.notify();
                        }
                    },
                );
                h_move.hover_timer.set(Some(tid));
            }
        }),
        Attribute::event_listener(EventType::MouseLeave, move |_| {
            if let Some(tid) = h_leave.hover_timer.take() {
                strata_dom::cancel_timeout(tid);
            }
            h_leave.last_hover_cell.set(None);
            h_leave.clear_ctrl_link();
            if h_leave.inner.borrow().decorations().hover.visible {
                h_leave.schedule_hover_hide();
            }
        }),
        Attribute::event_listener(EventType::MouseUp, move |e: Event| {
            e.release_pointer_capture(e.pointer_id);
            h_up.with_editor_mut(CodeEditor::handle_pointer_up);
        }),
        Attribute::event_listener(EventType::Wheel, move |e: Event| {
            e.prevent_default();
            h_wheel.with_editor_mut(|editor| {
                editor.handle_wheel(e.delta_y as f32);
            });
        }),
    ];
    if auto_measure {
        let h_resize = handle.clone();
        viewport_attrs.push(Attribute::event_listener(EventType::Resize, move |e: Event| {
            let measured_h = e.height as f32;
            if measured_h.is_finite() && measured_h >= 40.0 {
                let prev = h_resize.measured_viewport_height.get();
                if prev.is_none_or(|p| (p - measured_h).abs() > 0.5) {
                    h_resize.measured_viewport_height.set(Some(measured_h));
                    h_resize.with_editor_mut(|editor| {
                        editor.set_viewport_height(measured_h);
                    });
                }
            }
        }));
    }
    let viewport_cursor_cls = if ctrl_link.is_some() {
        "cursor-pointer"
    } else {
        "cursor-text"
    };
    let viewport_node = NodeBlueprint::element(
        Tag::Div,
        vec![
            format!("flex-1 min-w-0 min-h-0 h-full overflow-hidden select-none relative {viewport_cursor_cls}"),
        ],
        viewport_attrs,
        viewport_children,
    );

    // Optional Canvas2D minimap
    let mut body_children = vec![viewport_node];
    if options.show_minimap {
        let minimap_cfg = options.minimap;
        let commands: Arc<Vec<CanvasCommand>> = {
            let mut mm_cache = handle.minimap_cache.borrow_mut();
            Arc::new(render_minimap_canvas_commands_cached(
                &ed,
                scroll_top,
                effective_vh,
                effective_lh,
                effective_vh,
                &minimap_cfg,
                &theme,
                &mut *mm_cache,
            ))
        };
        let h_mm_down = handle.clone();
        let h_mm_move = handle.clone();
        let h_mm_up = handle.clone();
        let mm_drag_down = handle.minimap_dragging.clone();
        let mm_drag_move = handle.minimap_dragging.clone();
        let mm_drag_up = handle.minimap_dragging.clone();

        let minimap_style = if flex_fill {
            format!(
                "width: {:.0}px; height: 100%; background-color: {}; border-color: {};",
                minimap_cfg.width, theme.minimap_bg, theme.border
            )
        } else {
            format!(
                "width: {:.0}px; height: {:.0}px; background-color: {}; border-color: {};",
                minimap_cfg.width, effective_vh, theme.minimap_bg, theme.border
            )
        };
        let minimap_node = NodeBlueprint::element(
            Tag::Canvas,
            vec!["shrink-0 border-l cursor-pointer".to_string()],
            vec![
                Attribute::property("data-editor-minimap", "true"),
                Attribute::property("width", format!("{:.0}", minimap_cfg.width)),
                Attribute::property("height", format!("{:.0}", effective_vh)),
                Attribute::property("style", minimap_style),
                Attribute::scene_payload_arc(commands),
                Attribute::event_listener(EventType::MouseDown, move |e: Event| {
                    e.stop_propagation();
                    mm_drag_down.set(true);
                    h_mm_down.with_editor_mut(|editor| {
                        editor.handle_minimap_pointer(
                            e.offset_y as f32,
                            effective_vh,
                            &minimap_cfg,
                        );
                    });
                }),
                Attribute::event_listener(EventType::MouseMove, move |e: Event| {
                    if mm_drag_move.get() && (e.buttons & 1 != 0) {
                        h_mm_move.with_editor_mut(|editor| {
                            editor.handle_minimap_pointer(
                                e.offset_y as f32,
                                effective_vh,
                                &minimap_cfg,
                            );
                        });
                    }
                }),
                Attribute::event_listener(EventType::MouseUp, move |_e: Event| {
                    mm_drag_up.set(false);
                    let _ = &h_mm_up;
                }),
            ],
            Vec::new(),
        );
        body_children.push(minimap_node);
    }

    // Split body (viewport + minimap)
    let mut root_children = Vec::with_capacity(2);
    root_children.push(NodeBlueprint::element(
        Tag::Div,
        vec!["flex flex-1 min-h-0 w-full overflow-hidden".to_string()],
        Vec::new(),
        body_children,
    ));

    // Optional Monaco-style status bar
    if options.show_status_bar {
        root_children.push(build_status_bar(&ed, &theme));
    }

    // Drop read borrow before wiring root keyboard listener
    let lang_name = ed.language_display_name().to_string();
    drop(ed);

    let h_key = handle.clone();
    let on_change_key = options.on_change.clone();
    let on_change_rev_key = options.on_change_revision.clone();
    let h_input = handle.clone();
    let h_keyup = handle.clone();
    let h_blur = handle.clone();
    let on_change_input = options.on_change.clone();
    let on_change_rev_input = options.on_change_revision.clone();
    let chg_debounce_key = options.on_change_debounce_ms;
    let chg_debounce_input = options.on_change_debounce_ms;
    let diag_debounce_key = options.diagnostics_debounce_ms;
    let diag_debounce_input = options.diagnostics_debounce_ms;
    let reg_key = options.language_registry.clone();
    let doc_uri_key = options.document_uri.clone();
    let ws_root_key = options.workspace_root.clone();
    let on_def_key = options.on_goto_definition.clone();
    let reg_input = options.language_registry.clone();
    let doc_uri_input = options.document_uri.clone();
    let ws_root_input = options.workspace_root.clone();
    let on_def_input = options.on_goto_definition.clone();
    let base_root_classes = if auto_measure {
        "strata-code-editor flex flex-col flex-1 min-h-0 font-mono rounded-lg border overflow-hidden relative outline-none"
    } else {
        "strata-code-editor flex flex-col font-mono rounded-lg border overflow-hidden relative outline-none"
    };
    let root_classes = if options.class.is_empty() {
        base_root_classes.to_string()
    } else {
        format!("{base_root_classes} {}", options.class)
    };

    NodeBlueprint::element(
        Tag::Div,
        vec![root_classes],
        vec![
            Attribute::property("role", "textbox"),
            Attribute::property("aria-multiline", "true"),
            Attribute::property("aria-label", format!("Code editor ({lang_name})")),
            Attribute::property("tabindex", "0"),
            Attribute::property("data-strata-code-editor", "true"),
            Attribute::property("data-editor-theme", theme.name.clone()),
            Attribute::property(
                "style",
                format!(
                    "background-color: {}; color: {}; border-color: {};",
                    theme.bg, theme.fg, theme.border
                ),
            ),
            Attribute::event_listener(EventType::KeyDown, move |e: Event| {
                if auto_blink_key {
                    h_key.cancel_blink();
                    h_key.ensure_blink_timer();
                }
                if (e.ctrl_key || e.meta_key)
                    && !e.shift_key
                    && !e.alt_key
                    && matches!(e.key.as_str(), "g" | "G")
                {
                    e.prevent_default();
                    e.stop_propagation();
                    h_key.open_goto_line();
                    return;
                }
                if matches!(e.key.as_str(), "Escape" | "Esc" | "\u{1b}") {
                    let closed_ctx = h_key.ui.context_menu_pos.take().is_some();
                    let closed_goto = h_key.ui.goto_line_open.replace(false);
                    if closed_ctx || closed_goto {
                        e.prevent_default();
                        e.stop_propagation();
                        h_key.notify();
                        return;
                    }
                }
                let (handled, before_edit_rev, focus_find) = h_key.with_editor_mut(|editor| {
                    let before_edit_rev = editor.edit_revision();
                    let handled = editor.handle_key_event(&e);
                    let focus_find = handled
                        && (e.ctrl_key || e.meta_key)
                        && !e.shift_key
                        && !e.alt_key
                        && matches!(e.key.as_str(), "f" | "F" | "h" | "H")
                        && editor.search().is_open;
                    (handled, before_edit_rev, focus_find)
                });
                if handled {
                    e.prevent_default();
                    e.stop_propagation();
                    if focus_find {
                        strata_dom::hooks::request_focus_by_id(h_key.find_input_dom_id());
                    }
                    h_key.flush_intelligence_requests(
                        reg_key.as_ref(),
                        doc_uri_key.as_deref(),
                        ws_root_key.as_deref(),
                        on_def_key.as_ref(),
                    );
                    h_key.notify_edit_change(
                        before_edit_rev,
                        on_change_key.as_ref(),
                        on_change_rev_key.as_ref(),
                        chg_debounce_key,
                        diag_debounce_key,
                    );
                }
            }),
            Attribute::event_listener(EventType::KeyUp, move |e: Event| {
                if matches!(e.key.as_str(), "Control" | "Meta" | "Super")
                    || !(e.ctrl_key || e.meta_key)
                {
                    h_keyup.clear_ctrl_link();
                }
            }),
            Attribute::event_listener(EventType::Blur, move |_| {
                h_blur.clear_ctrl_link();
                if h_blur.ui.context_menu_pos.take().is_some() {
                    h_blur.notify();
                }
            }),
            Attribute::event_listener(EventType::Input, move |e: Event| {
                if auto_blink_input {
                    h_input.cancel_blink();
                    h_input.ensure_blink_timer();
                }
                let (handled, before_edit_rev) = h_input.with_editor_mut(|editor| {
                    let before_edit_rev = editor.edit_revision();
                    let handled = editor.handle_input_event(&e);
                    (handled, before_edit_rev)
                });
                if handled {
                    e.prevent_default();
                    e.stop_propagation();
                    h_input.flush_intelligence_requests(
                        reg_input.as_ref(),
                        doc_uri_input.as_deref(),
                        ws_root_input.as_deref(),
                        on_def_input.as_ref(),
                    );
                    h_input.notify_edit_change(
                        before_edit_rev,
                        on_change_input.as_ref(),
                        on_change_rev_input.as_ref(),
                        chg_debounce_input,
                        diag_debounce_input,
                    );
                }
            }),
        ],
        root_children,
    )
}

fn compute_gutter_width(options: &CodeEditorOptions) -> f32 {
    let mut w = 18.0; // padding + breakpoint/diagnostic marker + git diff bar
    if options.show_line_numbers {
        w += 42.0;
    }
    if options.show_fold_gutter {
        w += 18.0;
    }
    w
}

#[inline]
fn char_slice_to_str(s: &str, start_char: usize, end_char: usize) -> &str {
    if start_char >= end_char {
        return "";
    }
    let start_byte = s
        .char_indices()
        .nth(start_char)
        .map(|(b, _)| b)
        .unwrap_or(s.len());
    let end_byte = s
        .char_indices()
        .nth(end_char)
        .map(|(b, _)| b)
        .unwrap_or(s.len());
    if start_byte <= end_byte {
        &s[start_byte..end_byte]
    } else {
        ""
    }
}

/// Monospace character advance width in pixels using the registered `FONT_MONO` face.
fn cached_mono_char_width(font_size: f32) -> f32 {
    crate::code_editor::mono_char_width_at(font_size)
}

/// Width in px of `prefix` laid out in the monospace face (`FONT_MONO`, no wrapping).
fn measure_mono_prefix_width(prefix: &str, font_size: f32) -> f32 {
    crate::code_editor::measure_mono_text_width(prefix, font_size)
}

/// Width in px that a source slice must advance (`N * char_width` for plain ASCII), or `None`
/// when the slice contains tabs / non-ASCII glyphs that need real shaping.
fn exact_ascii_span_width(src: &str, font_size: f32) -> Option<f32> {
    if !src.is_empty() && src.is_ascii() && !src.as_bytes().contains(&b'\t') {
        Some(measure_mono_prefix_width(src, font_size))
    } else {
        None
    }
}

fn make_code_span(text: String, style: Option<&str>, width_px: Option<f32>) -> NodeBlueprint {
    let mut css = style.unwrap_or("").trim().to_string();
    if let Some(w) = width_px.filter(|w| w.is_finite() && *w > 0.0) {
        if !css.is_empty() && !css.ends_with(';') {
            css.push(';');
        }
        if !css.is_empty() {
            css.push(' ');
        }
        css.push_str(&format!("width: {w:.3}px;"));
    }
    let attrs = if css.is_empty() {
        Vec::new()
    } else {
        vec![Attribute::property("style", css)]
    };
    NodeBlueprint::element(
        Tag::Span,
        vec!["whitespace-pre shrink-0 pointer-events-none".to_string()],
        attrs,
        vec![NodeBlueprint::text(text)],
    )
}

fn make_caret_anchor_abs(
    col: usize,
    left_px: f32,
    caret_color: &str,
    line_height: f32,
    caret_visible: bool,
    cursor_style: &str,
) -> NodeBlueprint {
    let caret_h = (line_height - 4.0).max(12.0);
    let top_px = ((line_height - caret_h) * 0.5).max(0.0);
    let opacity = if caret_visible { "1" } else { "0" };
    let style = match cursor_style {
        "block" => format!(
            "left: {left_px:.2}px; top: {top_px:.2}px; width: 8px; height: {caret_h:.1}px; background-color: {caret_color}; opacity: {};",
            if caret_visible { "0.65" } else { "0" }
        ),
        "underline" => format!(
            "left: {left_px:.2}px; top: {:.2}px; width: 8px; height: 2px; background-color: {caret_color}; opacity: {opacity};",
            top_px + caret_h - 2.0
        ),
        _ => format!(
            "left: {left_px:.2}px; top: {top_px:.2}px; width: 2px; height: {caret_h:.1}px; background-color: {caret_color}; opacity: {opacity};"
        ),
    };
    NodeBlueprint::element(
        Tag::Div,
        vec!["absolute pointer-events-none z-20".to_string()],
        vec![
            Attribute::property("data-editor-caret-anchor", col.to_string()),
            Attribute::property("data-editor-caret-col", col.to_string()),
            Attribute::property(
                "data-editor-caret-visible",
                if caret_visible { "true" } else { "false" },
            ),
            Attribute::property("style", style),
        ],
        Vec::new(),
    )
}

fn make_color_swatch(color: &DetectedColor) -> NodeBlueprint {
    NodeBlueprint::element(
        Tag::Span,
        vec![
            "inline-block w-[10px] h-[10px] mr-[4px] ml-[1px] rounded-[2px] border align-middle shrink-0 pointer-events-none"
                .to_string(),
        ],
        vec![
            Attribute::property("data-color-swatch", color.css_color.clone()),
            Attribute::property("title", color.css_color.clone()),
            Attribute::property(
                "style",
                format!(
                    "background-color: {}; border-color: rgba(255,255,255,0.45);",
                    color.css_color
                ),
            ),
        ],
        Vec::new(),
    )
}

fn make_inlay_hint(hint: &InlayHint, theme: &EditorTheme) -> NodeBlueprint {
    NodeBlueprint::element(
        Tag::Span,
        vec!["inline-block px-1 mx-0.5 rounded text-[11px] font-mono select-none shrink-0 pointer-events-none".to_string()],
        vec![
            Attribute::property("data-inlay-hint", hint.label.clone()),
            Attribute::property(
                "style",
                format!(
                    "background-color: {}; color: {}; opacity: 0.85;",
                    theme.panel_bg, theme.gutter_fg
                ),
            ),
        ],
        vec![NodeBlueprint::text(hint.label.clone())],
    )
}

#[allow(clippy::too_many_arguments)]
fn transform_display_chars(
    piece: &str,
    piece_char_start: usize,
    line_chars: &[char],
    leading_ws_end: usize,
    trailing_ws_start: usize,
    selections: &[(usize, usize)],
    render_whitespace: RenderWhitespace,
    render_control_chars: bool,
) -> String {
    let needs_ws = render_whitespace != RenderWhitespace::None
        && piece.chars().any(|c| c == ' ' || c == '\t');
    let needs_ctrl = render_control_chars
        && piece
            .chars()
            .any(|c| c.is_control() && c != '\t' && c != '\n' && c != '\r');
    if !needs_ws && !needs_ctrl {
        return piece.to_string();
    }

    let mut out = String::with_capacity(piece.len() + 8);
    for (offset, ch) in piece.chars().enumerate() {
        let col = piece_char_start + offset;
        if ch == ' ' || ch == '\t' {
            let show_ws = match render_whitespace {
                RenderWhitespace::None => false,
                RenderWhitespace::All => true,
                RenderWhitespace::Trailing => col >= trailing_ws_start,
                // Never swap glyphs on selection: advances must stay identical.
                RenderWhitespace::Selection => {
                    let _ = selections;
                    false
                }
                RenderWhitespace::Boundary => {
                    col < leading_ws_end
                        || col >= trailing_ws_start
                        || (col > 0 && line_chars.get(col - 1) == Some(&' '))
                        || line_chars.get(col + 1) == Some(&' ')
                }
            };
            if show_ws {
                out.push(if ch == '\t' { '→' } else { '·' });
            } else {
                out.push(ch);
            }
        } else if render_control_chars && ch.is_control() && ch != '\n' && ch != '\r' {
            let code = ch as u32;
            if code < 32 {
                out.push('^');
                out.push((b'@' + code as u8) as char);
            } else {
                out.push('\u{FFFD}');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn build_themed_line_spans(
    line_text: &str,
    tokens: &[SyntaxToken],
    theme: &EditorTheme,
    search_matches: &[(usize, &crate::search::SearchMatch)],
    active_search_idx: usize,
    selections: &[(usize, usize)],
    matching_bracket_col: Option<usize>,
    carets: &[usize],
    line_diag_spans: &[(usize, usize, DiagnosticSeverity)],
    color_swatches: &[&DetectedColor],
    inlay_hints: &[&InlayHint],
    line_height: f32,
    render_whitespace: RenderWhitespace,
    render_control_chars: bool,
    font_size: f32,
    caret_visible: bool,
    cursor_style: &str,
) -> Vec<NodeBlueprint> {
    build_themed_line_spans_ex(
        line_text, tokens, theme, search_matches, active_search_idx, selections,
        matching_bracket_col, carets, line_diag_spans, color_swatches, inlay_hints, line_height,
        render_whitespace, render_control_chars, font_size, caret_visible, cursor_style, None,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_themed_line_spans_ex(
    line_text: &str,
    tokens: &[SyntaxToken],
    theme: &EditorTheme,
    search_matches: &[(usize, &crate::search::SearchMatch)],
    active_search_idx: usize,
    selections: &[(usize, usize)],
    matching_bracket_col: Option<usize>,
    carets: &[usize],
    line_diag_spans: &[(usize, usize, DiagnosticSeverity)],
    color_swatches: &[&DetectedColor],
    inlay_hints: &[&InlayHint],
    line_height: f32,
    render_whitespace: RenderWhitespace,
    render_control_chars: bool,
    font_size: f32,
    caret_visible: bool,
    cursor_style: &str,
    ctrl_link_span: Option<(usize, usize)>,
) -> Vec<NodeBlueprint> {
    let needs_char_vec = matches!(
        render_whitespace,
        RenderWhitespace::All | RenderWhitespace::Trailing | RenderWhitespace::Boundary
    ) || render_control_chars;
    let line_char_vec: Vec<char> = if needs_char_vec {
        line_text.chars().collect()
    } else {
        Vec::new()
    };
    let line_chars = if needs_char_vec {
        line_char_vec.len()
    } else if line_text.is_ascii() {
        line_text.len()
    } else {
        line_text.chars().count()
    };
    let leading_ws_end = if needs_char_vec {
        line_char_vec
            .iter()
            .take_while(|c| **c == ' ' || **c == '\t')
            .count()
    } else {
        0
    };
    let trailing_ws_start = if needs_char_vec {
        line_char_vec
            .iter()
            .rposition(|c| *c != ' ' && *c != '\t')
            .map(|i| i + 1)
            .unwrap_or(0)
    } else {
        0
    };

    let decorate_style = |base: String, char_start: usize, char_end: usize| -> String {
        let mut style = base;
        if let Some((ls, le)) = ctrl_link_span {
            if char_start < le && char_end > ls {
                style.push_str(&format!(
                    " text-decoration: underline; color: {};",
                    theme.tok_link
                ));
            }
        }
        if let Some(sev) = line_diag_spans
            .iter()
            .filter(|&&(ds, de, _)| char_start < de && char_end > ds)
            .map(|&(_, _, s)| s)
            .max()
        {
            style.push_str(&format!(
                " border-bottom: 2px dotted {};",
                theme.diagnostic_css(sev)
            ));
        }
        style
    };

    // 1. Build contiguous base token runs covering `line_text` (un-decorated).
    let mut base_runs: Vec<(usize, usize, String, String)> = Vec::new();
    if tokens.is_empty() {
        if !line_text.is_empty() {
            base_runs.push((0, line_chars, line_text.to_string(), String::new()));
        }
    } else {
        let mut last_byte = 0usize;
        let mut cur_char = 0usize;
        for tok in tokens {
            let start_b = tok.start_col.min(line_text.len());
            let end_b = tok.end_col.min(line_text.len());
            if start_b > last_byte
                && line_text.is_char_boundary(last_byte)
                && line_text.is_char_boundary(start_b)
            {
                let gap = &line_text[last_byte..start_b];
                let gap_len = gap.chars().count();
                base_runs.push((cur_char, cur_char + gap_len, gap.to_string(), String::new()));
                cur_char += gap_len;
            }

            let tok_char_start = if line_text.is_char_boundary(start_b) {
                line_text[..start_b].chars().count()
            } else {
                cur_char
            };
            let tok_char_len = tok.text.chars().count();
            let tok_char_end = tok_char_start + tok_char_len;

            let mut base_style = format!("color: {};", theme.token_css(tok.token_type));
            if matches!(
                tok.token_type,
                TokenType::Keyword | TokenType::ControlFlow | TokenType::Heading
            ) {
                base_style.push_str(" font-weight: 600;");
            } else if matches!(
                tok.token_type,
                TokenType::Comment | TokenType::DocComment
            ) {
                base_style.push_str(" font-style: italic;");
            }
            base_runs.push((tok_char_start, tok_char_end, tok.text.clone(), base_style));
            last_byte = end_b.max(last_byte);
            cur_char = tok_char_end;
        }
        if last_byte < line_text.len() && line_text.is_char_boundary(last_byte) {
            let tail = &line_text[last_byte..];
            let tail_len = tail.chars().count();
            base_runs.push((cur_char, cur_char + tail_len, tail.to_string(), String::new()));
        }
    }

    // 1b. Split base runs at exact selection, search match, diagnostic, and matching-bracket column
    //     boundaries so partial-word highlights and LSP squiggles align to exact characters.
    let mut split_cols: Vec<usize> = Vec::new();
    for &(ds, de, _) in line_diag_spans {
        split_cols.push(ds.min(line_chars));
        split_cols.push(de.min(line_chars));
    }
    if let Some((ls, le)) = ctrl_link_span {
        split_cols.push(ls.min(line_chars));
        split_cols.push(le.min(line_chars));
    }
    split_cols.sort_unstable();
    split_cols.dedup();

    let mut runs: Vec<(usize, usize, String, String)> =
        Vec::with_capacity(base_runs.len() + split_cols.len());
    for (r_start, r_end, text, base_style) in base_runs {
        if split_cols.is_empty() {
            let st = decorate_style(base_style, r_start, r_end);
            runs.push((r_start, r_end, text, st));
            continue;
        }
        let mut cursor = r_start;
        for &cut in &split_cols {
            if cut > cursor && cut < r_end {
                let piece = char_slice_to_str(&text, cursor - r_start, cut - r_start);
                if !piece.is_empty() {
                    let st = decorate_style(base_style.clone(), cursor, cut);
                    runs.push((cursor, cut, piece.to_string(), st));
                }
                cursor = cut;
            }
        }
        if cursor == r_start {
            let st = decorate_style(base_style, r_start, r_end);
            runs.push((r_start, r_end, text, st));
        } else if cursor < r_end {
            let tail = char_slice_to_str(&text, cursor - r_start, r_end - r_start);
            if !tail.is_empty() {
                let st = decorate_style(base_style, cursor, r_end);
                runs.push((cursor, r_end, tail.to_string(), st));
            }
        }
    }

    // 2. Collect inline injection points (carets, color swatches, inlay hints) sorted by char column.
    #[derive(Clone, Copy)]
    enum InlinePoint<'a> {
        Swatch(&'a DetectedColor),
        Inlay(&'a InlayHint),
    }

    let mut points: Vec<(usize, u8, InlinePoint<'_>)> = Vec::with_capacity(
        carets.len() + color_swatches.len() + inlay_hints.len(),
    );
    for sw in color_swatches {
        points.push((sw.start_col.min(line_chars), 0, InlinePoint::Swatch(sw)));
    }
    for hint in inlay_hints {
        points.push((hint.col.min(line_chars), 1, InlinePoint::Inlay(hint)));
    }
    let mut clamped_carets: Vec<usize> = carets.iter().map(|&c| c.min(line_chars)).collect();
    clamped_carets.sort_unstable();
    clamped_carets.dedup();
    points.sort_by_key(|&(col, order, _)| (col, order));

    let emit_point = |nodes: &mut Vec<NodeBlueprint>, pt: InlinePoint<'_>| match pt {
        InlinePoint::Swatch(sw) => nodes.push(make_color_swatch(sw)),
        InlinePoint::Inlay(hint) => nodes.push(make_inlay_hint(hint, theme)),
    };

    let mut nodes = Vec::with_capacity(runs.len() + points.len() * 2);
    let mut overlays: Vec<NodeBlueprint> = Vec::new();
    let mut pt_idx = 0usize;
    let pad_left = 10.0_f32;
    let overlay = |attr: &str, val: String, x0: f32, x1: f32, bg: &str| {
        NodeBlueprint::element(
            Tag::Div,
            vec!["absolute top-0 bottom-0 pointer-events-none z-0".to_string()],
            vec![
                Attribute::property(attr.to_string(), val),
                Attribute::property(
                    "style",
                    format!(
                        "left: {x0:.2}px; width: {:.2}px; background-color: {bg}; border-radius: 2px;",
                        (x1 - x0).max(0.0)
                    ),
                ),
            ],
            Vec::new(),
        )
    };
    let col_x = |c: usize, include_at_col: bool| -> f32 {
        pad_left
            + measure_mono_prefix_width(char_slice_to_str(line_text, 0, c), font_size)
            + crate::code_editor::inlay_width_offset_for_col(
                inlay_hints,
                c,
                include_at_col,
                line_chars,
            )
    };
    for &(idx, m) in search_matches {
        let (s_col, e_col) = (m.start.col.min(line_chars), m.end.col.min(line_chars));
        if e_col <= s_col {
            continue;
        }
        let bg = if idx == active_search_idx { &theme.find_active_bg } else { &theme.find_match_bg };
        let x0 = col_x(s_col, true);
        let x1 = col_x(e_col, false);
        overlays.push(overlay("data-editor-search-match", format!("{s_col}-{e_col}"), x0, x1, bg));
    }
    if let Some(b_col) = matching_bracket_col {
        if b_col < line_chars {
            let x0 = col_x(b_col, true);
            let x1 = col_x((b_col + 1).min(line_chars), false);
            overlays.push(overlay("data-editor-bracket-match", b_col.to_string(), x0, x1, &theme.bracket_match_bg));
        }
    }
    for &(s_col, e_col) in selections {
        let (s_col, e_col) = (s_col.min(line_chars), e_col.min(line_chars));
        if e_col <= s_col {
            continue;
        }
        let x0 = col_x(s_col, true);
        let x1 = col_x(e_col, false);
        overlays.push(NodeBlueprint::element(
            Tag::Div,
            vec!["absolute top-0 bottom-0 pointer-events-none z-0".to_string()],
            vec![
                Attribute::property("data-editor-selection", format!("{s_col}-{e_col}")),
                Attribute::property(
                    "style",
                    format!(
                        "left: {x0:.2}px; width: {:.2}px; background-color: {};",
                        (x1 - x0).max(0.0),
                        theme.selection_bg
                    ),
                ),
            ],
            Vec::new(),
        ));
    }

    for (r_start, r_end, text, style) in runs {
        while pt_idx < points.len() && points[pt_idx].0 <= r_start {
            emit_point(&mut nodes, points[pt_idx].2);
            pt_idx += 1;
        }

        let mut local_start = 0usize;
        let run_len = r_end.saturating_sub(r_start);
        while pt_idx < points.len() && points[pt_idx].0 < r_end {
            let col = points[pt_idx].0;
            let split_at = col.saturating_sub(r_start).min(run_len);
            if split_at > local_start {
                let piece = char_slice_to_str(&text, local_start, split_at);
                if !piece.is_empty() {
                    let rendered = transform_display_chars(
                        piece,
                        r_start + local_start,
                        &line_char_vec,
                        leading_ws_end,
                        trailing_ws_start,
                        selections,
                        render_whitespace,
                        render_control_chars,
                    );
                    nodes.push(make_code_span(
                        rendered,
                        Some(style.as_str()),
                        exact_ascii_span_width(piece, font_size),
                    ));
                }
            }
            emit_point(&mut nodes, points[pt_idx].2);
            local_start = split_at;
            pt_idx += 1;
        }

        if local_start == 0 {
            if !text.is_empty() {
                let src_w = exact_ascii_span_width(&text, font_size);
                let rendered = if needs_char_vec {
                    transform_display_chars(
                        &text,
                        r_start,
                        &line_char_vec,
                        leading_ws_end,
                        trailing_ws_start,
                        selections,
                        render_whitespace,
                        render_control_chars,
                    )
                } else {
                    text
                };
                nodes.push(make_code_span(rendered, Some(style.as_str()), src_w));
            }
        } else if local_start < run_len {
            let tail = char_slice_to_str(&text, local_start, run_len);
            if !tail.is_empty() {
                let rendered = if needs_char_vec {
                    transform_display_chars(
                        tail,
                        r_start + local_start,
                        &line_char_vec,
                        leading_ws_end,
                        trailing_ws_start,
                        selections,
                        render_whitespace,
                        render_control_chars,
                    )
                } else {
                    tail.to_string()
                };
                nodes.push(make_code_span(
                    rendered,
                    Some(style.as_str()),
                    exact_ascii_span_width(tail, font_size),
                ));
            }
        }
    }

    while pt_idx < points.len() {
        emit_point(&mut nodes, points[pt_idx].2);
        pt_idx += 1;
    }

    // One stacking wrapper for all text runs (instead of one per token span) keeps the display
    // list free of per-span clip/stacking churn while text still paints above the overlays.
    let mut out = overlays;
    if !nodes.is_empty() {
        out.push(NodeBlueprint::element(
            Tag::Div,
            vec!["relative z-10 flex items-center whitespace-pre shrink-0 pointer-events-none".to_string()],
            vec![Attribute::property("data-editor-line-text", "true")],
            nodes,
        ));
    }
    let mut nodes = out;

    for c in clamped_carets {
        let left_px = col_x(c, false);
        nodes.push(make_caret_anchor_abs(
            c,
            left_px,
            &theme.caret,
            line_height,
            caret_visible,
            cursor_style,
        ));
    }

    nodes
}

fn build_find_replace_bar(
    handle: &CodeEditorHandle,
    ed: &CodeEditor,
    theme: &EditorTheme,
    on_change: Option<Rc<dyn Fn(String)>>,
    on_change_revision: Option<Rc<dyn Fn(u64)>>,
    on_change_debounce_ms: Option<u64>,
    diagnostics_debounce_ms: Option<u64>,
) -> NodeBlueprint {
    let search = ed.search();
    let status = if search.query.is_empty() {
        "No results".to_string()
    } else {
        search.status_label()
    };

    let h_toggle_replace = handle.clone();
    let h_query = handle.clone();
    let h_case = handle.clone();
    let h_word = handle.clone();
    let h_regex = handle.clone();
    let h_prev = handle.clone();
    let h_next = handle.clone();
    let h_close = handle.clone();
    let h_find_key = handle.clone();
    let h_bar_esc = handle.clone();

    let toggle_btn = |label: &str, title: &str, active: bool, attr: &str, on_click: Box<dyn Fn(Event)>| {
        let style = if active {
            format!(
                "background-color: {}; color: {}; border-color: {};",
                theme.selection_bg, theme.fg, theme.caret
            )
        } else {
            format!(
                "background-color: transparent; color: {}; border-color: transparent;",
                theme.gutter_fg
            )
        };
        NodeBlueprint::element(
            Tag::Button,
            vec!["px-1 py-0.5 text-[11px] font-sans rounded-[3px] border cursor-pointer whitespace-nowrap shrink-0 hover:bg-white/10".to_string()],
            vec![
                Attribute::property("data-find-action", attr),
                Attribute::property("title", title),
                Attribute::property("style", style),
                Attribute::event_listener(EventType::MouseDown, |e: Event| {
                    e.stop_propagation();
                }),
                Attribute::event_listener(EventType::Click, move |e: Event| {
                    e.stop_propagation();
                    on_click(e);
                }),
            ],
            vec![NodeBlueprint::text(label)],
        )
    };

    let find_input_box = NodeBlueprint::element(
        Tag::Div,
        vec!["flex items-center flex-1 min-w-[160px] rounded-[2px] border px-1".to_string()],
        vec![Attribute::property(
            "style",
            format!(
                "background-color: {}; border-color: {};",
                theme.bg, theme.panel_border
            ),
        )],
        vec![
            NodeBlueprint::element(
                Tag::Input,
                vec!["flex-1 min-w-[84px] px-1 py-0.5 text-xs font-sans bg-transparent border-0 outline-none".to_string()],
                vec![
                    Attribute::property("id", handle.find_input_dom_id()),
                    Attribute::property("autofocus", "true"),
                    Attribute::property("type", "text"),
                    Attribute::property("placeholder", "Find"),
                    Attribute::property("value", search.query.clone()),
                    Attribute::property("data-find-input", "query"),
                    Attribute::property("style", format!("color: {};", theme.fg)),
                    Attribute::event_listener(EventType::MouseDown, |e: Event| {
                        e.stop_propagation();
                    }),
                    Attribute::event_listener(EventType::Input, move |e: Event| {
                        e.stop_propagation();
                        h_query.with_editor_mut(|editor| editor.set_find_query(e.value.clone()));
                    }),
                    Attribute::event_listener(EventType::KeyDown, move |e: Event| {
                        match e.key.as_str() {
                            "Escape" | "Esc" | "\u{1b}" => {
                                e.prevent_default();
                                e.stop_propagation();
                                h_find_key.with_editor_mut(CodeEditor::close_find);
                            }
                            "Enter" => {
                                e.prevent_default();
                                e.stop_propagation();
                                let shift = e.shift_key;
                                h_find_key.with_editor_mut(|editor| {
                                    if shift {
                                        let _ = editor.find_prev();
                                    } else {
                                        let _ = editor.find_next();
                                    }
                                });
                            }
                            _ => {
                                e.stop_propagation();
                            }
                        }
                    }),
                ],
                Vec::new(),
            ),
            toggle_btn(
                "Aa",
                "Match Case (Alt+C)",
                search.case_sensitive,
                "case",
                Box::new(move |_| {
                    h_case.with_editor_mut(|editor| {
                        let mut s = std::mem::take(editor.search_mut());
                        s.toggle_case_sensitive(editor.buffer());
                        *editor.search_mut() = s;
                    });
                }),
            ),
            toggle_btn(
                "ab",
                "Match Whole Word (Alt+W)",
                search.whole_word,
                "whole-word",
                Box::new(move |_| {
                    h_word.with_editor_mut(|editor| {
                        let mut s = std::mem::take(editor.search_mut());
                        s.toggle_whole_word(editor.buffer());
                        *editor.search_mut() = s;
                    });
                }),
            ),
            toggle_btn(
                ".*",
                "Use Regular Expression (Alt+R)",
                search.use_regex,
                "regex",
                Box::new(move |_| {
                    h_regex.with_editor_mut(|editor| {
                        let mut s = std::mem::take(editor.search_mut());
                        s.toggle_regex(editor.buffer());
                        *editor.search_mut() = s;
                    });
                }),
            ),
        ],
    );

    let find_row = NodeBlueprint::element(
        Tag::Div,
        vec!["flex items-center gap-1 w-full".to_string()],
        Vec::new(),
        vec![
            find_input_box,
            NodeBlueprint::element(
                Tag::Span,
                vec!["text-[11px] font-sans px-1 min-w-[60px] text-center select-none whitespace-nowrap shrink-0".to_string()],
                vec![
                    Attribute::property("data-find-status", "true"),
                    Attribute::property("style", format!("color: {};", theme.gutter_active_fg)),
                ],
                vec![NodeBlueprint::text(status)],
            ),
            toggle_btn(
                "↑",
                "Previous Match (Shift+Enter)",
                false,
                "prev",
                Box::new(move |_| {
                    h_prev.with_editor_mut(|editor| {
                        let _ = editor.find_prev();
                    });
                }),
            ),
            toggle_btn(
                "↓",
                "Next Match (Enter)",
                false,
                "next",
                Box::new(move |_| {
                    h_next.with_editor_mut(|editor| {
                        let _ = editor.find_next();
                    });
                }),
            ),
            toggle_btn(
                "×",
                "Close (Escape)",
                false,
                "close",
                Box::new(move |_| {
                    h_close.with_editor_mut(CodeEditor::close_find);
                }),
            ),
        ],
    );

    let mut rows = vec![find_row];

    if search.show_replace {
        let h_repl_in = handle.clone();
        let h_repl_key = handle.clone();
        let h_preserve = handle.clone();
        let h_repl_one = handle.clone();
        let h_repl_all = handle.clone();
        let cb_repl_enter = on_change.clone();
        let cb_one = on_change.clone();
        let cb_all = on_change;
        let rev_repl_enter = on_change_revision.clone();
        let rev_one = on_change_revision.clone();
        let rev_all = on_change_revision;

        let replace_input_box = NodeBlueprint::element(
            Tag::Div,
            vec!["flex items-center flex-1 min-w-[160px] rounded-[2px] border px-1".to_string()],
            vec![Attribute::property(
                "style",
                format!(
                    "background-color: {}; border-color: {};",
                    theme.bg, theme.panel_border
                ),
            )],
            vec![
                NodeBlueprint::element(
                    Tag::Input,
                    vec!["flex-1 min-w-[84px] px-1 py-0.5 text-xs font-sans bg-transparent border-0 outline-none".to_string()],
                    vec![
                        Attribute::property("type", "text"),
                        Attribute::property("placeholder", "Replace"),
                        Attribute::property("value", search.replacement.clone()),
                        Attribute::property("data-find-input", "replace"),
                        Attribute::property("style", format!("color: {};", theme.fg)),
                        Attribute::event_listener(EventType::MouseDown, |e: Event| {
                            e.stop_propagation();
                        }),
                        Attribute::event_listener(EventType::Input, move |e: Event| {
                            e.stop_propagation();
                            h_repl_in.with_editor_mut(|editor| {
                                editor.set_replace_text(e.value.clone());
                            });
                        }),
                        Attribute::event_listener(EventType::KeyDown, move |e: Event| {
                            match e.key.as_str() {
                                "Escape" | "Esc" | "\u{1b}" => {
                                    e.prevent_default();
                                    e.stop_propagation();
                                    h_repl_key.with_editor_mut(CodeEditor::close_find);
                                }
                                "Enter" => {
                                    e.prevent_default();
                                    e.stop_propagation();
                                    let (replaced, before_rev) = h_repl_key.with_editor_mut(|editor| {
                                        let before_rev = editor.edit_revision();
                                        (editor.replace_current(), before_rev)
                                    });
                                    if replaced {
                                        h_repl_key.notify_edit_change(
                                            before_rev,
                                            cb_repl_enter.as_ref(),
                                            rev_repl_enter.as_ref(),
                                            on_change_debounce_ms,
                                            diagnostics_debounce_ms,
                                        );
                                    }
                                }
                                _ => {
                                    e.stop_propagation();
                                }
                            }
                        }),
                    ],
                    Vec::new(),
                ),
                toggle_btn(
                    "AB",
                    "Preserve Case (Alt+P)",
                    search.preserve_case,
                    "preserve-case",
                    Box::new(move |_| {
                        h_preserve.with_editor_mut(|editor| {
                            editor.search_mut().toggle_preserve_case();
                        });
                    }),
                ),
            ],
        );

        rows.push(NodeBlueprint::element(
            Tag::Div,
            vec!["flex items-center gap-1 mt-1 w-full".to_string()],
            Vec::new(),
            vec![
                replace_input_box,
                toggle_btn(
                    "Replace",
                    "Replace (Enter)",
                    false,
                    "replace",
                    Box::new(move |_| {
                        let (replaced, before_rev) = h_repl_one.with_editor_mut(|editor| {
                            let before_rev = editor.edit_revision();
                            (editor.replace_current(), before_rev)
                        });
                        if replaced {
                            h_repl_one.notify_edit_change(
                                before_rev,
                                cb_one.as_ref(),
                                rev_one.as_ref(),
                                on_change_debounce_ms,
                                diagnostics_debounce_ms,
                            );
                        }
                    }),
                ),
                toggle_btn(
                    "All",
                    "Replace All (Ctrl+Alt+Enter)",
                    false,
                    "replace-all",
                    Box::new(move |_| {
                        let (count, before_rev) = h_repl_all.with_editor_mut(|editor| {
                            let before_rev = editor.edit_revision();
                            (editor.replace_all(), before_rev)
                        });
                        if count > 0 {
                            h_repl_all.notify_edit_change(
                                before_rev,
                                cb_all.as_ref(),
                                rev_all.as_ref(),
                                on_change_debounce_ms,
                                diagnostics_debounce_ms,
                            );
                        }
                    }),
                ),
            ],
        ));
    }

    let replace_chevron = NodeBlueprint::element(
        Tag::Button,
        vec!["w-4 h-6 self-start flex items-center justify-center text-[11px] font-sans bg-transparent border-0 rounded-[3px] cursor-pointer shrink-0 hover:bg-white/10".to_string()],
        vec![
            Attribute::property("data-find-action", "toggle-replace"),
            Attribute::property("title", "Toggle Replace"),
            Attribute::property("style", format!("color: {};", theme.gutter_active_fg)),
            Attribute::event_listener(EventType::MouseDown, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::Click, move |e: Event| {
                e.stop_propagation();
                h_toggle_replace.with_editor_mut(|editor| {
                    editor.search_mut().show_replace = !editor.search().show_replace;
                });
            }),
        ],
        vec![NodeBlueprint::text(if search.show_replace { "▾" } else { "▸" })],
    );

    NodeBlueprint::element(
        Tag::Div,
        vec!["absolute top-1 right-4 z-30 w-[412px] max-w-[94%] px-1.5 py-1.5 rounded-[4px] border shadow-xl flex items-start gap-1 cursor-default font-sans".to_string()],
        vec![
            Attribute::property("data-find-replace-bar", "true"),
            Attribute::property(
                "style",
                format!(
                    "background-color: {}; border-color: {};",
                    theme.panel_bg, theme.panel_border
                ),
            ),
            Attribute::event_listener(EventType::MouseDown, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::Input, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::KeyDown, move |e: Event| {
                if matches!(e.key.as_str(), "Escape" | "Esc" | "\u{1b}") {
                    e.prevent_default();
                    e.stop_propagation();
                    h_bar_esc.with_editor_mut(CodeEditor::close_find);
                }
            }),
        ],
        vec![
            replace_chevron,
            NodeBlueprint::element(
                Tag::Div,
                vec!["flex-1 min-w-0 flex flex-col".to_string()],
                Vec::new(),
                rows,
            ),
        ],
    )
}

fn strip_hover_heading_decor(line: &str) -> &str {
    let mut s = line.trim().trim_start_matches('#').trim();
    loop {
        if let Some(inner) = s.strip_prefix("**").and_then(|v| v.strip_suffix("**")) {
            s = inner.trim();
        } else if let Some(inner) = s.strip_prefix('`').and_then(|v| v.strip_suffix('`')) {
            s = inner.trim();
        } else {
            break;
        }
    }
    s
}

fn is_markdown_hr(line: &str) -> bool {
    let t = line.trim();
    t.len() >= 3
        && (t.chars().all(|c| c == '-')
            || t.chars().all(|c| c == '*')
            || t.chars().all(|c| c == '_'))
}

fn parse_hover_inline_spans(text: &str) -> Vec<NodeBlueprint> {
    let push_plain = |nodes: &mut Vec<NodeBlueprint>, slice: &str| {
        let trimmed = slice.trim_matches(' ');
        if !trimmed.is_empty() {
            nodes.push(NodeBlueprint::text(trimmed));
        }
    };
    let mut nodes = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let tick_pos = rest.find('`');
        let bold_pos = rest.find("**");
        let next = match (tick_pos, bold_pos) {
            (Some(a), Some(b)) => {
                if a <= b {
                    Some((a, true))
                } else {
                    Some((b, false))
                }
            }
            (Some(a), None) => Some((a, true)),
            (None, Some(b)) => Some((b, false)),
            (None, None) => None,
        };
        let Some((idx, is_code)) = next else {
            push_plain(&mut nodes, rest);
            break;
        };
        if idx > 0 {
            push_plain(&mut nodes, &rest[..idx]);
        }
        if is_code {
            let after = &rest[idx + 1..];
            if let Some(end) = after.find('`') {
                let code_txt = &after[..end];
                nodes.push(NodeBlueprint::element(
                    Tag::Span,
                    vec!["w-fit inline-flex font-mono text-[11.5px] leading-snug px-1 py-0 rounded".to_string()],
                    vec![
                        Attribute::property("data-hover-inline-code", "true"),
                        Attribute::property("style", "background-color: rgba(128,128,128,0.16);"),
                    ],
                    vec![NodeBlueprint::text(code_txt)],
                ));
                rest = &after[end + 1..];
            } else {
                nodes.push(NodeBlueprint::text("`"));
                rest = after;
            }
        } else {
            let after = &rest[idx + 2..];
            if let Some(end) = after.find("**") {
                let bold_txt = &after[..end];
                nodes.push(NodeBlueprint::element(
                    Tag::Span,
                    vec!["w-fit inline-flex font-semibold leading-snug".to_string()],
                    Vec::new(),
                    vec![NodeBlueprint::text(bold_txt)],
                ));
                rest = &after[end + 2..];
            } else {
                nodes.push(NodeBlueprint::text("**"));
                rest = after;
            }
        }
    }
    if nodes.is_empty() {
        nodes.push(NodeBlueprint::text(""));
    }
    nodes
}

fn highlight_hover_code_line(
    line: &str,
    lang_tag: &str,
    theme: &EditorTheme,
) -> NodeBlueprint {
    #[cfg(feature = "builtin-syntax")]
    {
        let lang = Language::from_extension(lang_tag);
        if !lang_tag.is_empty() && lang != Language::PlainText {
            let tokens = crate::syntax::SyntaxHighlighter::tokenize_line_lexical(line, lang);
            if !tokens.is_empty() {
                let total_chars = line.chars().count();
                let mut kids = Vec::with_capacity(tokens.len() * 2);
                let gap_span = |text: &str| {
                    NodeBlueprint::element(
                        Tag::Span,
                        vec!["whitespace-pre".to_string()],
                        Vec::new(),
                        vec![NodeBlueprint::text(text)],
                    )
                };
                let mut col = 0usize;
                for tok in tokens {
                    let s = tok.start_col.min(total_chars);
                    let e = tok.end_col.min(total_chars);
                    if s > col {
                        kids.push(gap_span(char_slice_to_str(line, col, s)));
                    }
                    if e > s {
                        kids.push(NodeBlueprint::element(
                            Tag::Span,
                            vec!["whitespace-pre".to_string()],
                            vec![Attribute::property(
                                "style",
                                format!("color: {};", theme.token_css(tok.token_type)),
                            )],
                            vec![NodeBlueprint::text(char_slice_to_str(line, s, e))],
                        ));
                    }
                    col = col.max(e);
                }
                if col < total_chars {
                    kids.push(gap_span(char_slice_to_str(line, col, total_chars)));
                }
                return NodeBlueprint::element(
                    Tag::Div,
                    vec![
                        "flex flex-row flex-wrap items-baseline whitespace-pre-wrap break-words leading-snug shrink-0"
                            .to_string(),
                    ],
                    vec![Attribute::property(
                        "style",
                        "overflow-wrap: anywhere; word-break: break-word;",
                    )],
                    kids,
                );
            }
        }
    }
    let _ = (lang_tag, theme);
    NodeBlueprint::element(
        Tag::Div,
        vec!["whitespace-pre-wrap break-words leading-snug shrink-0".to_string()],
        vec![Attribute::property(
            "style",
            "overflow-wrap: anywhere; word-break: break-word;",
        )],
        vec![NodeBlueprint::text(line)],
    )
}

fn render_hover_markdown(
    info: &crate::language::HoverInfo,
    theme: &EditorTheme,
) -> Vec<NodeBlueprint> {
    let mut kids = Vec::new();
    let title_clean = strip_hover_heading_decor(info.title.trim());
    let lines: Vec<&str> = info.markdown.lines().collect();

    // Check whether the first non-empty markdown line repeats `info.title`
    let mut skip_first_non_empty = false;
    if !title_clean.is_empty() {
        if let Some(first_non_empty) = lines.iter().copied().find(|l| !l.trim().is_empty()) {
            let cleaned = strip_hover_heading_decor(first_non_empty);
            if cleaned.eq_ignore_ascii_case(title_clean) {
                skip_first_non_empty = true;
            }
        }
    }

    let mut body_nodes = Vec::new();
    let mut in_code_block = false;
    let mut code_lang = String::new();
    let mut code_lines: Vec<&str> = Vec::new();
    let mut para_lines: Vec<&str> = Vec::new();
    let mut skipped_title_line = false;

    let flush_para = |para: &mut Vec<&str>, out: &mut Vec<NodeBlueprint>| {
        if para.is_empty() {
            return;
        }
        for line in para.drain(..) {
            out.push(NodeBlueprint::element(
                Tag::Div,
                vec![
                    "flex flex-row flex-wrap items-baseline gap-x-1 text-[12px] leading-snug shrink-0"
                        .to_string(),
                ],
                Vec::new(),
                parse_hover_inline_spans(line),
            ));
        }
    };

    let flush_code = |code: &mut Vec<&str>,
                      lang_tag: &mut String,
                      out: &mut Vec<NodeBlueprint>,
                      theme: &EditorTheme| {
        let code_children: Vec<NodeBlueprint> = if code.is_empty() {
            Vec::new()
        } else {
            code.drain(..)
                .map(|ln| highlight_hover_code_line(ln, lang_tag.as_str(), theme))
                .collect()
        };
        let mut attrs = vec![
            Attribute::property("data-hover-code-block", "true"),
            Attribute::property(
                "style",
                format!(
                    "background-color: rgba(128,128,128,0.12); color: {}; overflow-wrap: anywhere; word-break: break-word;",
                    theme.fg
                ),
            ),
        ];
        if !lang_tag.is_empty() {
            attrs.push(Attribute::property(
                "data-hover-code-lang",
                std::mem::take(lang_tag),
            ));
        }
        out.push(NodeBlueprint::element(
            Tag::Div,
            vec!["font-mono text-[11.5px] leading-snug rounded px-2 py-1 my-0.5 whitespace-pre-wrap break-words shrink-0 flex flex-col".to_string()],
            attrs,
            code_children,
        ));
    };

    for raw_line in lines {
        if skip_first_non_empty && !skipped_title_line {
            if raw_line.trim().is_empty() {
                continue;
            }
            skipped_title_line = true;
            continue;
        }

        let trimmed_start = raw_line.trim_start();
        if trimmed_start.starts_with("```") {
            flush_para(&mut para_lines, &mut body_nodes);
            if in_code_block {
                flush_code(&mut code_lines, &mut code_lang, &mut body_nodes, theme);
                in_code_block = false;
            } else {
                code_lang = trimmed_start
                    .trim_start_matches('`')
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_string();
                in_code_block = true;
            }
            continue;
        }
        if in_code_block {
            code_lines.push(raw_line);
            continue;
        }
        if raw_line.trim().is_empty() {
            flush_para(&mut para_lines, &mut body_nodes);
            continue;
        }
        if is_markdown_hr(raw_line) {
            flush_para(&mut para_lines, &mut body_nodes);
            body_nodes.push(NodeBlueprint::element(
                Tag::Div,
                vec!["border-t my-1 opacity-50 shrink-0".to_string()],
                vec![
                    Attribute::property("data-hover-hr", "true"),
                    Attribute::property("style", format!("border-color: {};", theme.panel_border)),
                ],
                Vec::new(),
            ));
            continue;
        }
        if trimmed_start.starts_with('#') {
            let hashes = trimmed_start.bytes().take_while(|&b| b == b'#').count();
            let rest = &trimmed_start[hashes..];
            if hashes <= 6 && (rest.is_empty() || rest.starts_with(char::is_whitespace)) {
                flush_para(&mut para_lines, &mut body_nodes);
                let heading_txt = rest.trim();
                if !heading_txt.is_empty() {
                    body_nodes.push(NodeBlueprint::element(
                        Tag::Div,
                        vec!["flex flex-row flex-wrap items-baseline gap-x-1 font-semibold text-[12px] leading-snug shrink-0".to_string()],
                        vec![
                            Attribute::property("data-hover-heading", "true"),
                            Attribute::property("style", format!("color: {};", theme.caret)),
                        ],
                        parse_hover_inline_spans(heading_txt),
                    ));
                }
                continue;
            }
        }
        para_lines.push(raw_line);
    }

    if in_code_block {
        flush_code(&mut code_lines, &mut code_lang, &mut body_nodes, theme);
    } else {
        flush_para(&mut para_lines, &mut body_nodes);
    }

    if !title_clean.is_empty() {
        let title_cls = if body_nodes.is_empty() {
            "font-semibold font-mono text-[12px] leading-snug shrink-0"
        } else {
            "font-semibold font-mono text-[12px] leading-snug pb-1 mb-0.5 border-b shrink-0"
        };
        kids.push(NodeBlueprint::element(
            Tag::Div,
            vec![title_cls.to_string()],
            vec![
                Attribute::property("data-hover-title", "true"),
                Attribute::property(
                    "style",
                    format!("border-color: {}; color: {};", theme.panel_border, theme.caret),
                ),
            ],
            vec![NodeBlueprint::text(title_clean)],
        ));
    }
    kids.extend(body_nodes);
    kids
}

#[allow(clippy::too_many_arguments)]
fn build_default_context_menu(
    handle: &CodeEditorHandle,
    theme: &EditorTheme,
    menu_x: f32,
    menu_y: f32,
    viewport_height: f32,
    registry: Option<LanguageRegistry>,
    document_uri: Option<String>,
    workspace_root: Option<String>,
    on_goto_definition: Option<Rc<dyn Fn(SourceLocation)>>,
    on_change: Option<Rc<dyn Fn(String)>>,
    on_change_revision: Option<Rc<dyn Fn(u64)>>,
    on_change_debounce_ms: Option<u64>,
    diagnostics_debounce_ms: Option<u64>,
) -> NodeBlueprint {
    let left_px = menu_x.clamp(8.0, 520.0);
    let mut rows: Vec<NodeBlueprint> = Vec::new();

    let divider = || {
        NodeBlueprint::element(
            Tag::Div,
            vec!["my-1 border-t".to_string()],
            vec![Attribute::property(
                "style",
                format!("border-color: {};", theme.panel_border),
            )],
            Vec::new(),
        )
    };

    let make_item = |action_id: &str,
                     label: &str,
                     shortcut: &str,
                     on_act: Rc<dyn Fn(&CodeEditorHandle)>| {
        let h_click = handle.clone();
        let aid = action_id.to_string();
        NodeBlueprint::element(
            Tag::Button,
            vec![
                "w-full flex items-center justify-between gap-4 px-3 py-1 text-left text-xs font-sans bg-transparent border-0 cursor-pointer hover:bg-white/10"
                    .to_string(),
            ],
            vec![
                Attribute::property("data-context-menu-action", aid),
                Attribute::property("style", format!("color: {};", theme.fg)),
                Attribute::event_listener(EventType::MouseDown, |e: Event| {
                    e.stop_propagation();
                }),
                Attribute::event_listener(EventType::Click, move |e: Event| {
                    e.stop_propagation();
                    h_click.ui.context_menu_pos.set(None);
                    on_act(&h_click);
                    h_click.notify();
                }),
            ],
            vec![
                NodeBlueprint::element(
                    Tag::Span,
                    vec!["whitespace-nowrap".to_string()],
                    Vec::new(),
                    vec![NodeBlueprint::text(label)],
                ),
                NodeBlueprint::element(
                    Tag::Span,
                    vec!["text-[11px] opacity-65 whitespace-nowrap font-sans".to_string()],
                    vec![Attribute::property(
                        "style",
                        format!("color: {};", theme.gutter_fg),
                    )],
                    vec![NodeBlueprint::text(shortcut)],
                ),
            ],
        )
    };

    {
        let reg = registry.clone();
        let uri = document_uri.clone();
        let ws = workspace_root.clone();
        let on_def = on_goto_definition.clone();
        rows.push(make_item(
            "goto_definition",
            "Go to Definition",
            "F12",
            Rc::new(move |h| {
                h.with_editor_mut(|ed| {
                    let pos = ed.cursors().primary().focus;
                    ed.push_intelligence_request(EditorIntelligenceRequest::Definition { pos });
                });
                h.flush_intelligence_requests(
                    reg.as_ref(),
                    uri.as_deref(),
                    ws.as_deref(),
                    on_def.as_ref(),
                );
            }),
        ));
    }
    rows.push(divider());
    {
        let oc = on_change.clone();
        let ocr = on_change_revision.clone();
        rows.push(make_item(
            "cut",
            "Cut",
            "Ctrl+X",
            Rc::new(move |h| {
                let before_rev = h.with_editor_mut(|ed| {
                    let r = ed.edit_revision();
                    let _ = ed.cut_selection();
                    r
                });
                h.notify_edit_change(
                    before_rev,
                    oc.as_ref(),
                    ocr.as_ref(),
                    on_change_debounce_ms,
                    diagnostics_debounce_ms,
                );
            }),
        ));
    }
    rows.push(make_item(
        "copy",
        "Copy",
        "Ctrl+C",
        Rc::new(|h| {
            let _ = h.inner.borrow().copy_selection();
        }),
    ));
    {
        let oc = on_change.clone();
        let ocr = on_change_revision.clone();
        rows.push(make_item(
            "paste",
            "Paste",
            "Ctrl+V",
            Rc::new(move |h| {
                if let Some(clip) = strata_dom::clipboard::get_clipboard_text() {
                    let before_rev = h.with_editor_mut(|ed| {
                        let r = ed.edit_revision();
                        let _ = ed.paste_text(&clip);
                        r
                    });
                    h.notify_edit_change(
                        before_rev,
                        oc.as_ref(),
                        ocr.as_ref(),
                        on_change_debounce_ms,
                        diagnostics_debounce_ms,
                    );
                }
            }),
        ));
    }
    rows.push(make_item(
        "select_all",
        "Select All",
        "Ctrl+A",
        Rc::new(|h| {
            h.with_editor_mut(CodeEditor::select_all);
        }),
    ));
    rows.push(divider());
    {
        let oc = on_change.clone();
        let ocr = on_change_revision.clone();
        rows.push(make_item(
            "toggle_line_comment",
            "Toggle Line Comment",
            "Ctrl+/",
            Rc::new(move |h| {
                let before_rev = h.with_editor_mut(|ed| {
                    let r = ed.edit_revision();
                    ed.toggle_line_comment();
                    r
                });
                h.notify_edit_change(
                    before_rev,
                    oc.as_ref(),
                    ocr.as_ref(),
                    on_change_debounce_ms,
                    diagnostics_debounce_ms,
                );
            }),
        ));
    }
    {
        let oc = on_change.clone();
        let ocr = on_change_revision.clone();
        rows.push(make_item(
            "toggle_block_comment",
            "Toggle Block Comment",
            "Shift+Alt+A",
            Rc::new(move |h| {
                let before_rev = h.with_editor_mut(|ed| {
                    let r = ed.edit_revision();
                    ed.toggle_block_comment();
                    r
                });
                h.notify_edit_change(
                    before_rev,
                    oc.as_ref(),
                    ocr.as_ref(),
                    on_change_debounce_ms,
                    diagnostics_debounce_ms,
                );
            }),
        ));
    }
    {
        let reg = registry;
        let uri = document_uri;
        let ws = workspace_root;
        let on_def = on_goto_definition;
        let oc = on_change;
        let ocr = on_change_revision;
        rows.push(make_item(
            "format_document",
            "Format Document",
            "Shift+Alt+F",
            Rc::new(move |h| {
                let before_rev = h.with_editor_mut(|ed| {
                    let r = ed.edit_revision();
                    ed.push_intelligence_request(EditorIntelligenceRequest::FormatDocument);
                    r
                });
                h.flush_intelligence_requests(
                    reg.as_ref(),
                    uri.as_deref(),
                    ws.as_deref(),
                    on_def.as_ref(),
                );
                h.notify_edit_change(
                    before_rev,
                    oc.as_ref(),
                    ocr.as_ref(),
                    on_change_debounce_ms,
                    diagnostics_debounce_ms,
                );
            }),
        ));
    }
    rows.push(make_item(
        "change_all_occurrences",
        "Change All Occurrences",
        "Ctrl+F2",
        Rc::new(|h| {
            h.with_editor_mut(|ed| {
                let _ = ed.select_all_occurrences();
            });
        }),
    ));
    rows.push(divider());
    rows.push(make_item(
        "fold_all",
        "Fold All",
        "",
        Rc::new(|h| {
            h.with_editor_mut(CodeEditor::fold_all);
        }),
    ));
    rows.push(make_item(
        "unfold_all",
        "Unfold All",
        "",
        Rc::new(|h| {
            h.with_editor_mut(CodeEditor::unfold_all);
        }),
    ));

    let (item_count, divider_count) = rows.iter().fold((0usize, 0usize), |(items, divs), r| {
        if matches!(r, NodeBlueprint::Element { tag: Tag::Button, .. }) {
            (items + 1, divs)
        } else {
            (items, divs + 1)
        }
    });
    const MENU_MARGIN: f32 = 6.0;
    let max_menu_h = (viewport_height - 2.0 * MENU_MARGIN).max(80.0);
    let raw_menu_h = item_count as f32 * 26.0 + divider_count as f32 * 9.0 + 12.0;
    let menu_h = raw_menu_h.min(max_menu_h);
    let top_px = if menu_y + menu_h + MENU_MARGIN <= viewport_height {
        menu_y.max(MENU_MARGIN)
    } else {
        (menu_y - menu_h).clamp(
            MENU_MARGIN,
            (viewport_height - menu_h - MENU_MARGIN).max(MENU_MARGIN),
        )
    };

    NodeBlueprint::element(
        Tag::Div,
        vec![
            "absolute rounded border py-1 shadow-lg z-40 min-w-[210px] font-sans text-xs flex flex-col overflow-y-auto"
                .to_string(),
        ],
        vec![
            Attribute::property("data-editor-context-menu", "true"),
            Attribute::property(
                "style",
                format!(
                    "top: {:.1}px; left: {:.1}px; max-height: {:.1}px; background-color: {}; color: {}; border-color: {};",
                    top_px, left_px, max_menu_h, theme.panel_bg, theme.fg, theme.panel_border
                ),
            ),
            Attribute::event_listener(EventType::MouseDown, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::MouseMove, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::Wheel, |e: Event| {
                e.stop_propagation();
            }),
        ],
        rows,
    )
}

fn build_goto_line_bar(
    handle: &CodeEditorHandle,
    theme: &EditorTheme,
    line_count: usize,
) -> NodeBlueprint {
    let h_input = handle.clone();
    let h_key = handle.clone();
    let h_close = handle.clone();
    let query = handle.ui.goto_line_query.borrow().clone();

    NodeBlueprint::element(
        Tag::Div,
        vec!["absolute top-2 right-3 z-30 flex items-center gap-1.5 rounded border px-2 py-1 shadow-lg font-sans text-xs".to_string()],
        vec![
            Attribute::property("data-editor-goto-line-bar", "true"),
            Attribute::property(
                "style",
                format!(
                    "background-color: {}; color: {}; border-color: {};",
                    theme.panel_bg, theme.fg, theme.panel_border
                ),
            ),
            Attribute::event_listener(EventType::MouseDown, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::MouseMove, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::Wheel, |e: Event| {
                e.stop_propagation();
            }),
        ],
        vec![
            NodeBlueprint::element(
                Tag::Input,
                vec!["font-sans text-xs px-1.5 py-0.5 rounded border outline-none min-w-[180px]".to_string()],
                vec![
                    Attribute::property("id", handle.goto_line_input_dom_id()),
                    Attribute::property("data-goto-line-input", "true"),
                    Attribute::property("autofocus", "true"),
                    Attribute::property("type", "text"),
                    Attribute::property(
                        "placeholder",
                        format!("Go to line (1–{})[:col]", line_count.max(1)),
                    ),
                    Attribute::property("value", query),
                    Attribute::property(
                        "style",
                        format!(
                            "background-color: {}; color: {}; border-color: {};",
                            theme.bg, theme.fg, theme.panel_border
                        ),
                    ),
                    Attribute::event_listener(EventType::MouseDown, |e: Event| {
                        e.stop_propagation();
                    }),
                    Attribute::event_listener(EventType::Input, move |e: Event| {
                        e.stop_propagation();
                        *h_input.ui.goto_line_query.borrow_mut() = e.value.clone();
                        h_input.notify();
                    }),
                    Attribute::event_listener(EventType::KeyDown, move |e: Event| {
                        e.stop_propagation();
                        match e.key.as_str() {
                            "Enter" => {
                                e.prevent_default();
                                let q = h_key.ui.goto_line_query.borrow().clone();
                                h_key.goto_line_query(&q);
                                h_key.close_goto_line();
                            }
                            "Escape" | "Esc" | "\u{1b}" => {
                                e.prevent_default();
                                h_key.close_goto_line();
                            }
                            _ => {}
                        }
                    }),
                ],
                Vec::new(),
            ),
            NodeBlueprint::element(
                Tag::Button,
                vec!["px-1 py-0.5 text-[11px] font-sans rounded border-0 bg-transparent cursor-pointer hover:bg-white/10".to_string()],
                vec![
                    Attribute::property("data-goto-line-close", "true"),
                    Attribute::property("title", "Close (Escape)"),
                    Attribute::property("style", format!("color: {};", theme.gutter_active_fg)),
                    Attribute::event_listener(EventType::MouseDown, |e: Event| {
                        e.stop_propagation();
                    }),
                    Attribute::event_listener(EventType::Click, move |e: Event| {
                        e.stop_propagation();
                        h_close.close_goto_line();
                    }),
                ],
                vec![NodeBlueprint::text("×")],
            ),
        ],
    )
}

fn build_status_bar(ed: &CodeEditor, theme: &EditorTheme) -> NodeBlueprint {
    let primary = ed.cursors().primary().focus;
    let counts = ed.diagnostic_counts();
    let sel_chars = ed.selected_char_count();
    let cursor_badge = if ed.cursors().count() > 1 {
        if sel_chars > 0 {
            format!(
                "Ln {}, Col {} ({} cursors, {} selected)",
                primary.line + 1,
                primary.col + 1,
                ed.cursors().count(),
                sel_chars
            )
        } else {
            format!(
                "Ln {}, Col {} ({} cursors)",
                primary.line + 1,
                primary.col + 1,
                ed.cursors().count()
            )
        }
    } else if sel_chars > 0 {
        format!(
            "Ln {}, Col {} ({} selected)",
            primary.line + 1,
            primary.col + 1,
            sel_chars
        )
    } else {
        format!("Ln {}, Col {}", primary.line + 1, primary.col + 1)
    };
    let indent_label = if ed.insert_spaces() {
        format!("Spaces: {}", ed.tab_size())
    } else {
        format!("Tab Size: {}", ed.tab_size())
    };

    NodeBlueprint::element(
        Tag::Div,
        vec![
            "flex items-center justify-between gap-3 px-3 py-1 text-[11px] font-mono border-t select-none shrink-0 whitespace-nowrap overflow-hidden"
                .to_string(),
        ],
        vec![
            Attribute::property("data-editor-statusbar", "true"),
            Attribute::property(
                "style",
                format!(
                    "background-color: {}; color: {}; border-color: {};",
                    theme.gutter_bg, theme.gutter_fg, theme.border
                ),
            ),
        ],
        vec![
            NodeBlueprint::element(
                Tag::Div,
                vec!["flex items-center gap-3 whitespace-nowrap overflow-hidden shrink-0".to_string()],
                Vec::new(),
                vec![
                    NodeBlueprint::element(
                        Tag::Span,
                        vec!["whitespace-nowrap shrink-0".to_string()],
                        vec![Attribute::property(
                            "style",
                            format!("color: {};", theme.diag_error),
                        )],
                        vec![NodeBlueprint::text(format!("✕ {}", counts.errors))],
                    ),
                    NodeBlueprint::element(
                        Tag::Span,
                        vec!["whitespace-nowrap shrink-0".to_string()],
                        vec![Attribute::property(
                            "style",
                            format!("color: {};", theme.diag_warning),
                        )],
                        vec![NodeBlueprint::text(format!("▲ {}", counts.warnings))],
                    ),
                    NodeBlueprint::element(
                        Tag::Span,
                        vec!["whitespace-nowrap shrink-0".to_string()],
                        vec![Attribute::property("data-status-cursor", "true")],
                        vec![NodeBlueprint::text(cursor_badge)],
                    ),
                ],
            ),
            NodeBlueprint::element(
                Tag::Div,
                vec!["flex items-center gap-3 whitespace-nowrap overflow-hidden shrink-0".to_string()],
                Vec::new(),
                vec![
                    NodeBlueprint::element(
                        Tag::Span,
                        vec!["whitespace-nowrap shrink-0".to_string()],
                        vec![Attribute::property("data-status-spaces", "true")],
                        vec![NodeBlueprint::text(indent_label)],
                    ),
                    NodeBlueprint::element(
                        Tag::Span,
                        vec!["whitespace-nowrap shrink-0".to_string()],
                        Vec::new(),
                        vec![NodeBlueprint::text("UTF-8")],
                    ),
                    NodeBlueprint::element(
                        Tag::Span,
                        vec!["font-semibold whitespace-nowrap shrink-0".to_string()],
                        vec![Attribute::property(
                            "style",
                            format!("color: {};", theme.gutter_active_fg),
                        )],
                        vec![NodeBlueprint::text(ed.language_display_name())],
                    ),
                ],
            ),
        ],
    )
}

#[cfg(test)]
mod selection_stability_tests {
    use super::*;

    fn all_text(nodes: &[NodeBlueprint]) -> String {
        fn walk(n: &NodeBlueprint, out: &mut String) {
            match n {
                NodeBlueprint::Text(s) => out.push_str(s),
                NodeBlueprint::Element { children, .. } => {
                    for c in children {
                        walk(c, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = String::new();
        for n in nodes {
            walk(n, &mut out);
        }
        out
    }

    fn has_attr(nodes: &[NodeBlueprint], key: &str) -> bool {
        fn walk(n: &NodeBlueprint, key: &str) -> bool {
            if let NodeBlueprint::Element { attributes, children, .. } = n {
                for a in attributes {
                    if let Attribute::Property { key: k, .. } = a {
                        if k == key {
                            return true;
                        }
                    }
                }
                return children.iter().any(|c| walk(c, key));
            }
            false
        }
        nodes.iter().any(|n| walk(n, key))
    }

    fn build(sel: &[(usize, usize)], carets: &[usize]) -> Vec<NodeBlueprint> {
        build_themed_line_spans(
            "let value = 42;  ",
            &[],
            &EditorTheme::default(),
            &[],
            0,
            sel,
            None,
            carets,
            &[],
            &[],
            &[],
            22.0,
            RenderWhitespace::Selection,
            false,
            13.0,
            true,
            "line",
        )
    }

    #[test]
    fn matching_bracket_never_splits_or_shifts_text_spans() {
        let build_b = |b: Option<usize>| {
            build_themed_line_spans(
                "foo(bar) baz", &[], &EditorTheme::default(), &[], 0, &[], b, &[],
                &[], &[], &[], 22.0, RenderWhitespace::Selection, false, 13.0, true, "line",
            )
        };
        let (a, b) = (build_b(None), build_b(Some(3)));
        assert_eq!(all_text(&a), all_text(&b));
        assert_eq!(a.len() + 1, b.len());
        assert!(has_attr(&b, "data-editor-bracket-match"));
        assert!(!has_attr(&a, "data-editor-bracket-match"));
    }

    #[test]
    fn selection_and_caret_never_change_rendered_text() {
        let plain = build(&[], &[0]);
        let selected = build(&[(4, 9)], &[9]);
        assert_eq!(all_text(&plain), all_text(&selected));
        assert_eq!(all_text(&selected), "let value = 42;  ");
        assert!(has_attr(&selected, "data-editor-selection"));
        assert!(has_attr(&selected, "data-editor-caret-col"));
        assert!(!has_attr(&plain, "data-editor-selection"));
    }
}

#[cfg(test)]
mod sticky_highlight_tests {
    use super::*;

    #[test]
    fn sticky_rows_are_syntax_colored() {
        let src = "fn outer() {\n    let a = 1;\n}\n";
        let handle = CodeEditorHandle::new(src, Language::Rust);
        handle.with_editor_mut(|ed| {
            ed.decorations_mut().set_sticky_scopes(vec![crate::language::StickyScope {
                line_idx: 0,
                text: "fn outer() {".to_string(),
                depth: 0,
            }]);
        });
        let tree = handle.render_interactive(&CodeEditorOptions::default());
        let dbg = format!("{tree:?}");
        let idx = dbg.find("data-sticky-line").expect("sticky row");
        assert!(dbg[idx..].contains("color: "), "sticky row must carry token colors");
    }
}

#[cfg(test)]
mod find_bar_tests {
    use super::*;

    fn find_element<'a>(
        bp: &'a NodeBlueprint,
        attr_key: &str,
        attr_val: &str,
    ) -> Option<&'a NodeBlueprint> {
        match bp {
            NodeBlueprint::Element {
                attributes,
                children,
                ..
            } => {
                if attributes.iter().any(|a| {
                    matches!(a, Attribute::Property { key, value } if key == attr_key && value == attr_val)
                }) {
                    return Some(bp);
                }
                for child in children {
                    if let Some(found) = find_element(child, attr_key, attr_val) {
                        return Some(found);
                    }
                }
                None
            }
            NodeBlueprint::Fragment(children) => {
                for child in children {
                    if let Some(found) = find_element(child, attr_key, attr_val) {
                        return Some(found);
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn collect_find_bar_classes(bp: &NodeBlueprint, out: &mut Vec<String>) {
        match bp {
            NodeBlueprint::Element {
                classes, children, ..
            } => {
                out.extend(classes.iter().map(str::to_string));
                for child in children {
                    collect_find_bar_classes(child, out);
                }
            }
            NodeBlueprint::Fragment(children) => {
                for child in children {
                    collect_find_bar_classes(child, out);
                }
            }
            _ => {}
        }
    }

    fn prop_value(bp: &NodeBlueprint, key_name: &str) -> Option<String> {
        if let NodeBlueprint::Element { attributes, .. } = bp {
            attributes.iter().find_map(|a| match a {
                Attribute::Property { key, value } if key == key_name => Some(value.clone()),
                _ => None,
            })
        } else {
            None
        }
    }

    #[test]
    fn find_bar_uses_sans_font_and_top_aligned_chevron() {
        let handle = CodeEditorHandle::new("fn main() {\n    let x = 1;\n}\n", Language::Rust);
        handle.open_replace();
        let tree = handle.render_interactive(&CodeEditorOptions::default());

        let bar = find_element(&tree, "data-find-replace-bar", "true").expect("find bar");
        let mut all_classes = Vec::new();
        collect_find_bar_classes(bar, &mut all_classes);
        let joined = all_classes.join(" ");
        assert!(joined.contains("font-sans"), "find bar chrome must use font-sans");
        assert!(
            !joined.contains("font-mono"),
            "find bar chrome must not use font-mono: {joined}"
        );

        for (attr, val) in [
            ("data-find-input", "query"),
            ("data-find-input", "replace"),
            ("data-find-status", "true"),
            ("data-find-action", "case"),
            ("data-find-action", "toggle-replace"),
        ] {
            let el = find_element(bar, attr, val).unwrap_or_else(|| panic!("missing {attr}={val}"));
            let mut cls = Vec::new();
            collect_find_bar_classes(el, &mut cls);
            let s = cls.join(" ");
            assert!(s.contains("font-sans"), "{attr}={val} missing font-sans: {s}");
            assert!(!s.contains("font-mono"), "{attr}={val} must not have font-mono: {s}");
        }

        let chevron = find_element(bar, "data-find-action", "toggle-replace").expect("chevron");
        if let NodeBlueprint::Element { classes, .. } = chevron {
            let s = classes.join(" ");
            assert!(s.contains("h-6") && s.contains("self-start"), "chevron classes: {s}");
            assert!(!s.contains("self-stretch"), "chevron must not self-stretch: {s}");
        }
    }

    #[test]
    fn find_and_replace_inputs_stop_input_propagation_and_have_autofocus() {
        let initial = "alpha beta\n";
        let handle = CodeEditorHandle::new(initial, Language::PlainText);
        handle.open_replace();
        let tree = handle.render_interactive(&CodeEditorOptions::default());

        let query_input = find_element(&tree, "data-find-input", "query").expect("query input");
        assert_eq!(prop_value(query_input, "autofocus").as_deref(), Some("true"));
        assert_eq!(
            prop_value(query_input, "id").as_deref(),
            Some(handle.find_input_dom_id().as_str())
        );

        if let NodeBlueprint::Element { attributes, .. } = query_input {
            let on_input = attributes
                .iter()
                .find_map(|a| match a {
                    Attribute::EventListener {
                        event: EventType::Input,
                        handler,
                    } => Some(handler),
                    _ => None,
                })
                .expect("query input listener");
            let ev = Event::with_value(EventType::Input, "beta");
            on_input(ev.clone());
            assert!(ev.propagation_stopped.get(), "query Input must stop propagation");
        }
        assert_eq!(handle.with_editor(|ed| ed.search().query.clone()), "beta");
        assert_eq!(handle.text(), initial);

        let replace_input =
            find_element(&tree, "data-find-input", "replace").expect("replace input");
        if let NodeBlueprint::Element { attributes, .. } = replace_input {
            let on_input = attributes
                .iter()
                .find_map(|a| match a {
                    Attribute::EventListener {
                        event: EventType::Input,
                        handler,
                    } => Some(handler),
                    _ => None,
                })
                .expect("replace input listener");
            let ev = Event::with_value(EventType::Input, "gamma");
            on_input(ev.clone());
            assert!(ev.propagation_stopped.get(), "replace Input must stop propagation");
        }
        assert_eq!(handle.with_editor(|ed| ed.search().replacement.clone()), "gamma");
        assert_eq!(handle.text(), initial);
    }

    fn key_ev(k: &str) -> Event {
        let mut ev = Event::new(EventType::KeyDown);
        ev.key = k.to_string();
        ev
    }

    #[test]
    fn escape_closes_find_and_never_inserts_characters() {
        let initial = "let a = 1;\n";
        let mut ed = CodeEditor::new(initial, Language::Rust);
        ed.open_find();
        ed.decorations_mut().hover.visible = true;

        assert!(ed.search().is_open);
        assert!(ed.handle_key_event(&key_ev("Escape")));
        assert!(!ed.search().is_open, "Escape must close open Find bar");
        assert!(ed.decorations().hover.visible, "Find closes before hover");
        assert!(ed.handle_key_event(&key_ev("Escape")));
        assert!(!ed.decorations().hover.visible, "Next Escape hides hover");
        assert_eq!(ed.text(), initial);

        for k in ["Escape", "Esc", "\u{1b}"] {
            ed.open_find();
            assert!(ed.handle_key_event(&key_ev(k)));
            assert!(!ed.search().is_open, "{k} must close open Find bar");
            assert!(!ed.handle_key_event(&key_ev(k)));

            let mut inp = Event::with_value(EventType::Input, k);
            inp.key = k.to_string();
            assert!(!ed.handle_input_event(&inp));
        }
        assert_eq!(ed.text(), initial);
    }

    fn cmd_key(k: &str, shift: bool) -> Event {
        let mut ev = Event::new(EventType::KeyDown);
        ev.key = k.to_string();
        ev.ctrl_key = true;
        ev.shift_key = shift;
        ev
    }

    #[test]
    fn undo_redo_steps_through_cursor_selection_and_edits() {
        let mut ed = CodeEditor::new("abc\ndef\n", Language::PlainText);
        let start = ed.cursors().primary().focus;
        ed.handle_key_event(&cmd_key("a", false));
        let selected = ed.cursors().all().to_vec();
        assert!(!selected[0].is_collapsed());
        ed.handle_key_event(&cmd_key("z", false));
        assert_eq!(ed.cursors().primary().focus, start);
        assert!(ed.cursors().primary().is_collapsed());
        assert_eq!(ed.text(), "abc\ndef\n");
        ed.redo();
        assert_eq!(ed.cursors().all(), selected.as_slice());
    }
}

#[cfg(test)]
mod editor_ux_tests {
    use super::*;
    use crate::language::{
        CodeAction, HoverInfo, SignatureHelp, SignatureInformation,
    };

    fn find_by_attr<'a>(
        bp: &'a NodeBlueprint,
        attr_key: &str,
        attr_val: &str,
    ) -> Option<&'a NodeBlueprint> {
        match bp {
            NodeBlueprint::Element {
                attributes,
                children,
                ..
            } => {
                if attributes.iter().any(|a| {
                    matches!(a, Attribute::Property { key, value } if key == attr_key && value == attr_val)
                }) {
                    return Some(bp);
                }
                for child in children {
                    if let Some(found) = find_by_attr(child, attr_key, attr_val) {
                        return Some(found);
                    }
                }
                None
            }
            NodeBlueprint::Fragment(children) => {
                for child in children {
                    if let Some(found) = find_by_attr(child, attr_key, attr_val) {
                        return Some(found);
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn count_attr(bp: &NodeBlueprint, attr_key: &str, attr_val: &str) -> usize {
        match bp {
            NodeBlueprint::Element {
                attributes,
                children,
                ..
            } => {
                let here = attributes.iter().any(|a| {
                    matches!(a, Attribute::Property { key, value } if key == attr_key && value == attr_val)
                }) as usize;
                here + children
                    .iter()
                    .map(|c| count_attr(c, attr_key, attr_val))
                    .sum::<usize>()
            }
            NodeBlueprint::Fragment(children) => children
                .iter()
                .map(|c| count_attr(c, attr_key, attr_val))
                .sum(),
            _ => 0,
        }
    }

    fn collect_text(bp: &NodeBlueprint, out: &mut String) {
        match bp {
            NodeBlueprint::Text(s) => out.push_str(s),
            NodeBlueprint::Element { children, .. } | NodeBlueprint::Fragment(children) => {
                for c in children {
                    collect_text(c, out);
                }
            }
            _ => {}
        }
    }

    fn dispatch_listener(bp: &NodeBlueprint, ev_type: EventType, ev: Event) -> Event {
        if let NodeBlueprint::Element { attributes, .. } = bp {
            let handler = attributes
                .iter()
                .find_map(|a| match a {
                    Attribute::EventListener { event, handler } if *event == ev_type => {
                        Some(handler)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {ev_type:?} listener"));
            handler(ev.clone());
        } else {
            panic!("expected element node");
        }
        ev
    }

    fn classes_str(bp: &NodeBlueprint) -> String {
        if let NodeBlueprint::Element { classes, .. } = bp {
            classes.join(" ")
        } else {
            String::new()
        }
    }

    #[test]
    fn hover_popup_renders_markdown_dedupes_title_scrolls_and_stops_propagation() {
        let handle = CodeEditorHandle::new("let foo = 1;\n", Language::Rust);
        handle.with_editor_mut(|ed| {
            ed.decorations_mut().hover = HoverPopupState::show(
                0,
                4,
                HoverInfo {
                    title: "### `foo`".to_string(),
                    markdown: "### `foo`\n## Details\nReturns `i32`.\n---\n```rust\nfn foo() -> i32 {}\n```".to_string(),
                    range: None,
                },
            );
        });

        let tree = handle.render_interactive(&CodeEditorOptions::default());
        let popup = find_by_attr(&tree, "data-editor-hover-popup", "true").expect("hover popup");
        let cls = classes_str(popup);
        assert!(cls.contains("max-h-[260px]"), "hover classes: {cls}");
        assert!(cls.contains("overflow-y-auto"), "hover classes: {cls}");
        assert!(cls.contains("select-text"), "hover classes: {cls}");

        let mut text = String::new();
        collect_text(popup, &mut text);
        assert!(!text.contains("###"), "headings must not show raw ###: {text}");
        assert!(!text.contains("```"), "fences must not show raw backticks: {text}");
        assert!(!text.contains("---"), "hr must not render literal ---: {text}");
        assert_eq!(
            text.matches("foo").count(),
            2,
            "title + code example only, no duplicate heading: {text}"
        );

        assert_eq!(count_attr(popup, "data-hover-title", "true"), 1);
        assert_eq!(count_attr(popup, "data-hover-heading", "true"), 1);
        assert_eq!(count_attr(popup, "data-hover-inline-code", "true"), 1);
        assert_eq!(count_attr(popup, "data-hover-hr", "true"), 1);
        assert_eq!(count_attr(popup, "data-hover-code-block", "true"), 1);

        let inline_code = find_by_attr(popup, "data-hover-inline-code", "true").unwrap();
        let ic_cls = classes_str(inline_code);
        assert!(
            ic_cls.contains("w-fit") && ic_cls.contains("inline-flex"),
            "inline code must not stretch full-width: {ic_cls}"
        );

        let code_block = find_by_attr(popup, "data-hover-code-block", "true").unwrap();
        let cb_cls = classes_str(code_block);
        assert!(cb_cls.contains("shrink-0") && cb_cls.contains("break-words") && !cb_cls.contains("overflow-x-auto"), "code block classes: {cb_cls}");
        assert!(format!("{code_block:?}").contains("color: "), "code block should be syntax highlighted");

        for ev_type in [EventType::MouseMove, EventType::MouseDown, EventType::Wheel] {
            let ev = dispatch_listener(popup, ev_type, Event::new(ev_type));
            assert!(ev.propagation_stopped.get(), "{ev_type:?} must stop propagation");
        }
    }

    #[cfg(feature = "builtin-lsp")]
    #[test]
    fn lsp_hover_response_leaves_title_empty_and_renders_inline_rows() {
        let val = serde_json::json!({
            "contents": {
                "kind": "markdown",
                "value": "### param `ctx`\n---\nType: `Foo &`\n```cpp\nint x = 1;\n```"
            }
        });
        let info = crate::lsp::protocol::parse_hover_response(&val, None, crate::lsp::PositionEncoding::Utf16)
            .expect("parsed hover");
        assert!(info.title.is_empty(), "LSP markup hover should leave title empty: {:?}", info.title);

        let handle = CodeEditorHandle::new("int x = 1;\n", Language::Cpp);
        handle.with_editor_mut(|ed| {
            ed.decorations_mut().hover = HoverPopupState::show(0, 4, info);
        });
        let tree = handle.render_interactive(&CodeEditorOptions::default());
        let popup = find_by_attr(&tree, "data-editor-hover-popup", "true").expect("hover popup");
        assert_eq!(count_attr(popup, "data-hover-title", "true"), 0);
        assert_eq!(count_attr(popup, "data-hover-heading", "true"), 1);
        assert_eq!(count_attr(popup, "data-hover-inline-code", "true"), 2);

        let heading = find_by_attr(popup, "data-hover-heading", "true").unwrap();
        let h_cls = classes_str(heading);
        assert!(
            h_cls.contains("flex-row") && h_cls.contains("flex-wrap") && h_cls.contains("items-baseline"),
            "heading must lay out inline spans horizontally: {h_cls}"
        );
        let mut h_txt = String::new();
        collect_text(heading, &mut h_txt);
        assert!(!h_txt.contains("###") && !h_txt.contains('`'), "heading text must be clean: {h_txt}");
        assert!(h_txt.contains("param") && h_txt.contains("ctx"));

        let cpp_block = find_by_attr(popup, "data-hover-code-lang", "cpp").expect("cpp code block");
        assert!(format!("{cpp_block:?}").contains("color: "));
    }

    #[test]
    fn signature_help_and_code_action_popups_stop_propagation() {
        let handle = CodeEditorHandle::new("call(a, b)\n", Language::Rust);
        handle.with_editor_mut(|ed| {
            ed.decorations_mut().signature_help = SignatureHelpPopupState::show(
                0,
                5,
                SignatureHelp {
                    signatures: vec![SignatureInformation {
                        label: "fn call(a: i32, b: i32)".to_string(),
                        documentation: Some("Invokes call".to_string()),
                        parameters: Vec::new(),
                        active_parameter: Some(0),
                    }],
                    active_signature: 0,
                    active_parameter: Some(0),
                },
            );
            ed.decorations_mut().code_actions = CodeActionPopupState::open(
                0,
                0,
                vec![CodeAction {
                    title: "Fix call".to_string(),
                    kind: "quickfix".to_string(),
                    is_preferred: true,
                    edits: Vec::new(),
                }],
            );
        });

        let tree = handle.render_interactive(&CodeEditorOptions::default());
        let sh = find_by_attr(&tree, "data-editor-signature-help-popup", "true")
            .expect("signature help popup");
        let sh_cls = classes_str(sh);
        assert!(sh_cls.contains("max-h-[240px]") && sh_cls.contains("overflow-y-auto") && sh_cls.contains("select-text"));
        for ev_type in [EventType::MouseMove, EventType::MouseDown, EventType::Wheel] {
            let ev = dispatch_listener(sh, ev_type, Event::new(ev_type));
            assert!(ev.propagation_stopped.get(), "sig help {ev_type:?}");
        }

        let ca = find_by_attr(&tree, "data-editor-code-action-popup", "true")
            .expect("code action popup");
        for ev_type in [EventType::MouseMove, EventType::MouseDown, EventType::Wheel] {
            let ev = dispatch_listener(ca, ev_type, Event::new(ev_type));
            assert!(ev.propagation_stopped.get(), "code action {ev_type:?}");
        }
    }

    #[test]
    fn ctrl_hover_underlines_link_switches_to_pointer_and_clears_on_keyup_leave_blur() {
        let handle = CodeEditorHandle::new("#include \"foo/bar.h\"\nlet alpha = 1;\n", Language::Cpp);
        let reg = LanguageRegistry::new();
        let opts = CodeEditorOptions {
            language_registry: Some(reg),
            ..Default::default()
        };

        let tree = handle.render_interactive(&opts);
        let vp = find_by_attr(&tree, "data-editor-viewport", "true").expect("viewport");
        assert!(classes_str(vp).contains("cursor-text"));

        let (cw, lh) = handle.with_editor(|ed| (ed.char_width(), ed.line_height()));
        let code_left = compute_gutter_width(&opts) + 10.0;

        // Ctrl+MouseMove over `"foo/bar.h"`
        let mut mv = Event::new(EventType::MouseMove);
        mv.ctrl_key = true;
        mv.offset_x = (code_left + 12.0 * cw) as f64;
        mv.offset_y = (0.25 * lh) as f64;
        dispatch_listener(vp, EventType::MouseMove, mv);
        assert!(
            handle.ui.ctrl_hover_link.get().is_some(),
            "Ctrl+Hover should mark navigable link (cw={cw}, lh={lh}, code_left={code_left})"
        );

        let tree_linked = handle.render_interactive(&opts);
        let vp_linked = find_by_attr(&tree_linked, "data-editor-viewport", "true").unwrap();
        assert!(classes_str(vp_linked).contains("cursor-pointer"));
        let row0 = find_by_attr(&tree_linked, "data-line-index", "0").unwrap();
        assert!(classes_str(row0).contains("cursor-pointer"));
        let dbg_tree = format!("{tree_linked:?}");
        assert!(dbg_tree.contains("text-decoration: underline"), "Ctrl+Hover token must be underlined");

        // KeyUp of Control clears link
        let mut ku = Event::new(EventType::KeyUp);
        ku.key = "Control".to_string();
        dispatch_listener(&tree_linked, EventType::KeyUp, ku);
        assert!(handle.ui.ctrl_hover_link.get().is_none(), "Control KeyUp clears link");

        // Re-hover on line 1 (`alpha`) then test MouseLeave
        let mut mv2 = Event::new(EventType::MouseMove);
        mv2.ctrl_key = true;
        mv2.offset_x = (code_left + 6.0 * cw) as f64;
        mv2.offset_y = (1.25 * lh) as f64;
        dispatch_listener(vp_linked, EventType::MouseMove, mv2);
        assert!(handle.ui.ctrl_hover_link.get().is_some());
        dispatch_listener(vp_linked, EventType::MouseLeave, Event::new(EventType::MouseLeave));
        assert!(handle.ui.ctrl_hover_link.get().is_none(), "MouseLeave clears link");

        // Re-hover then test Blur
        let mut mv3 = Event::new(EventType::MouseMove);
        mv3.ctrl_key = true;
        mv3.offset_x = (code_left + 6.0 * cw) as f64;
        mv3.offset_y = (1.25 * lh) as f64;
        dispatch_listener(vp_linked, EventType::MouseMove, mv3);
        assert!(handle.ui.ctrl_hover_link.get().is_some());
        dispatch_listener(&tree_linked, EventType::Blur, Event::new(EventType::Blur));
        assert!(handle.ui.ctrl_hover_link.get().is_none(), "Blur clears link");
    }

    #[test]
    fn default_context_menu_opens_when_unoverridden_executes_actions_and_respects_override() {
        let handle = CodeEditorHandle::new("let x = 1;\n", Language::Rust);
        let opts = CodeEditorOptions::default();
        let tree = handle.render_interactive(&opts);
        let vp = find_by_attr(&tree, "data-editor-viewport", "true").unwrap();

        let mut rclick = Event::new(EventType::MouseDown);
        rclick.button = 2;
        rclick.offset_x = 120.0;
        rclick.offset_y = 12.0;
        dispatch_listener(vp, EventType::MouseDown, rclick.clone());

        let tree_menu = handle.render_interactive(&opts);
        let menu = find_by_attr(&tree_menu, "data-editor-context-menu", "true")
            .expect("built-in context menu should open");

        let comment_btn = find_by_attr(menu, "data-context-menu-action", "toggle_line_comment")
            .expect("toggle_line_comment item");
        dispatch_listener(comment_btn, EventType::Click, Event::new(EventType::Click));
        assert_eq!(handle.text(), "// let x = 1;\n");
        let tree_after = handle.render_interactive(&opts);
        assert!(find_by_attr(&tree_after, "data-editor-context-menu", "true").is_none());

        // Host override prevents built-in context menu
        let custom_called = Rc::new(std::cell::Cell::new(false));
        let custom_called_c = Rc::clone(&custom_called);
        let custom_opts = CodeEditorOptions {
            on_context_menu: Some(Rc::new(move |_, _| custom_called_c.set(true))),
            ..Default::default()
        };
        let tree_custom = handle.render_interactive(&custom_opts);
        let vp_custom = find_by_attr(&tree_custom, "data-editor-viewport", "true").unwrap();
        dispatch_listener(vp_custom, EventType::MouseDown, rclick);
        assert!(custom_called.get());
        let tree_custom_after = handle.render_interactive(&custom_opts);
        assert!(find_by_attr(&tree_custom_after, "data-editor-context-menu", "true").is_none());
    }

    #[test]
    fn ctrl_g_opens_goto_line_bar_jumps_and_closes_on_escape() {
        let handle = CodeEditorHandle::new("line1\nline2\nline3 foo bar\nline4\n", Language::PlainText);
        let opts = CodeEditorOptions::default();
        let tree = handle.render_interactive(&opts);

        let mut cg = Event::new(EventType::KeyDown);
        cg.key = "g".to_string();
        cg.ctrl_key = true;
        dispatch_listener(&tree, EventType::KeyDown, cg);
        assert!(handle.is_goto_line_open());

        let tree_bar = handle.render_interactive(&opts);
        assert!(find_by_attr(&tree_bar, "data-editor-goto-line-bar", "true").is_some());
        let inp = find_by_attr(&tree_bar, "data-goto-line-input", "true").expect("goto input");
        dispatch_listener(inp, EventType::Input, Event::with_value(EventType::Input, "3:5"));
        let mut enter = Event::new(EventType::KeyDown);
        enter.key = "Enter".to_string();
        dispatch_listener(inp, EventType::KeyDown, enter);

        assert!(!handle.is_goto_line_open());
        assert_eq!(handle.with_editor(|ed| ed.cursors().primary().focus), Position::new(2, 4));

        // Re-open and close with Escape on root
        handle.open_goto_line();
        assert!(handle.is_goto_line_open());
        let mut esc = Event::new(EventType::KeyDown);
        esc.key = "Escape".to_string();
        dispatch_listener(&tree, EventType::KeyDown, esc);
        assert!(!handle.is_goto_line_open());
    }

    #[cfg(all(feature = "builtin-lsp", unix))]
    #[test]
    fn diagnostics_revision_bumps_and_goto_definition_is_deferred_from_render() {
        use std::os::unix::net::UnixStream;
        use crate::diagnostics::{EditorDiagnostic, DiagnosticSeverity};
        use crate::lsp::{write_lsp_message, LspClient, LspClientConfig, LspIoTransport};

        let handle = CodeEditorHandle::new("fn main() {}\n", Language::Rust);
        let r0 = handle.diagnostics_revision();
        handle.with_editor_mut(|ed| {
            ed.diagnostics_mut().set_external(vec![EditorDiagnostic {
                start: Position::new(0, 0),
                end: Position::new(0, 2),
                severity: DiagnosticSeverity::Error,
                message: "err".to_string(),
                source: Some("test".to_string()),
                code: None,
            }]);
        });
        assert!(handle.diagnostics_revision() > r0);

        let (mut server_stream, client_stream) = UnixStream::pair().expect("unix stream pair");
        let transport = LspIoTransport::from_streams(
            Box::new(client_stream.try_clone().expect("clone reader")),
            Box::new(client_stream),
        );
        let cfg = LspClientConfig {
            language_id: LanguageId::new("rust"),
            program: "mock-lsp".to_string(),
            args: Vec::new(),
            workspace_root: std::path::PathBuf::from("/tmp"),
            initialization_options: serde_json::json!({}),
            env: Vec::new(),
            on_wakeup: None,
        };
        let client = LspClient::from_transport(cfg, transport);
        handle.attach_lsp(client.clone(), "file:///main.rs", "rust");

        let mut server_reader = std::io::BufReader::new(
            server_stream.try_clone().expect("clone server reader"),
        );
        let srv = std::thread::spawn(move || {
            for _ in 0..4 {
                let Ok(Some(msg)) = crate::lsp::read_lsp_message(&mut server_reader) else {
                    break;
                };
                let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
                let id = msg.get("id").cloned();
                match (method, id) {
                    ("initialize", Some(id)) => {
                        let resp = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "capabilities": {} }
                        });
                        let _ = write_lsp_message(&mut server_stream, &resp);
                    }
                    ("textDocument/definition", Some(id)) => {
                        let resp = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": [{
                                "uri": "file:///other.rs",
                                "range": {
                                    "start": { "line": 2, "character": 3 },
                                    "end": { "line": 2, "character": 8 }
                                }
                            }]
                        });
                        let _ = write_lsp_message(&mut server_stream, &resp);
                        break;
                    }
                    _ => {}
                }
            }
        });

        client.request_definition("file:///main.rs", Position::new(0, 3));
        let _ = srv.join();
        // Yield briefly so reader_thread pushes LspEvent::Definition into rx_events
        std::thread::sleep(std::time::Duration::from_millis(30));

        // Prove that render_interactive NEVER synchronously invokes `on_goto_definition`
        // (simulating an embedder actively holding a RefCell borrow during render).
        let host_state = Rc::new(RefCell::new(0usize));
        let host_cb = Rc::clone(&host_state);
        let opts = CodeEditorOptions {
            on_goto_definition: Some(Rc::new(move |_| {
                *host_cb.borrow_mut() += 1;
            })),
            ..Default::default()
        };
        let _guard = host_state.borrow_mut();
        let _ = handle.render_interactive(&opts);
        drop(_guard);
        assert_eq!(*host_state.borrow(), 0, "on_goto_definition must not fire synchronously during render");
    }

    #[cfg(all(feature = "builtin-lsp", unix))]
    #[test]
    fn stale_async_lsp_completion_response_is_discarded_when_cursor_moved() {
        use std::os::unix::net::UnixStream;
        use crate::lsp::{write_lsp_message, LspClient, LspClientConfig, LspIoTransport};

        let handle = CodeEditorHandle::new("let alpha = beta;\n", Language::Rust);
        handle.with_editor_mut(|ed| ed.set_cursor(Position::new(0, 6)));

        let (mut server_stream, client_stream) = UnixStream::pair().expect("unix stream pair");
        let transport = LspIoTransport::from_streams(
            Box::new(client_stream.try_clone().expect("clone reader")),
            Box::new(client_stream),
        );
        let cfg = LspClientConfig {
            language_id: LanguageId::new("rust"),
            program: "mock-lsp".to_string(),
            args: Vec::new(),
            workspace_root: std::path::PathBuf::from("/tmp"),
            initialization_options: serde_json::json!({}),
            env: Vec::new(),
            on_wakeup: None,
        };
        let client = LspClient::from_transport(cfg, transport);
        handle.attach_lsp(client.clone(), "file:///main.rs", "rust");

        let mut server_reader = std::io::BufReader::new(
            server_stream.try_clone().expect("clone server reader"),
        );
        let srv = std::thread::spawn(move || {
            for _ in 0..4 {
                let Ok(Some(msg)) = crate::lsp::read_lsp_message(&mut server_reader) else {
                    break;
                };
                let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
                let id = msg.get("id").cloned();
                match (method, id) {
                    ("initialize", Some(id)) => {
                        let resp = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "capabilities": {} }
                        });
                        let _ = write_lsp_message(&mut server_stream, &resp);
                    }
                    ("textDocument/completion", Some(id)) => {
                        let resp = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": [{ "label": "alpha_item", "kind": 6 }]
                        });
                        let _ = write_lsp_message(&mut server_stream, &resp);
                        break;
                    }
                    _ => {}
                }
            }
        });

        client.request_completion("file:///main.rs", Position::new(0, 6), None);
        // Move cursor away before polling the completion response
        handle.with_editor_mut(|ed| ed.set_cursor(Position::new(0, 14)));
        let _ = srv.join();
        std::thread::sleep(std::time::Duration::from_millis(30));

        let _ = handle.poll_intelligence(None);
        assert!(
            handle.with_editor(|ed| !ed.decorations().completion.visible),
            "stale completion response for old cursor position must be discarded"
        );
    }

    #[test]
    fn inlay_hints_shift_caret_and_selection_x_coordinates() {
        let line = "compute(10, 20)";
        let hints = [
            InlayHint {
                line: 0,
                col: 8,
                label: "a: ".to_string(),
                is_type: false,
            },
            InlayHint {
                line: 0,
                col: 12,
                label: "b: ".to_string(),
                is_type: false,
            },
        ];
        let hint_refs: Vec<&InlayHint> = hints.iter().collect();
        let nodes = build_themed_line_spans_ex(
            line,
            &[],
            &EditorTheme::default(),
            &[],
            0,
            &[(12, 15)],
            None,
            &[15],
            &[],
            &[],
            &hint_refs,
            22.0,
            RenderWhitespace::Selection,
            false,
            13.0,
            true,
            "line",
            None,
        );

        let w_a = crate::code_editor::inlay_hint_visual_width("a: ");
        let w_b = crate::code_editor::inlay_hint_visual_width("b: ");
        let pad_left = 10.0_f32;
        let expected_caret_left = pad_left + measure_mono_prefix_width(line, 13.0) + w_a + w_b;
        let expected_sel_left = pad_left + measure_mono_prefix_width(&line[..12], 13.0) + w_a + w_b;

        let frag = NodeBlueprint::Fragment(nodes);
        let caret = find_by_attr(&frag, "data-editor-caret-col", "15")
            .expect("caret node");
        let caret_style = if let NodeBlueprint::Element { attributes, .. } = caret {
            attributes
                .iter()
                .find_map(|a| match a {
                    Attribute::Property { key, value } if key == "style" => Some(value.as_str()),
                    _ => None,
                })
                .unwrap()
        } else {
            panic!("expected element");
        };
        assert!(
            caret_style.contains(&format!("left: {expected_caret_left:.2}px;")),
            "expected caret left {expected_caret_left:.2}px in style: {caret_style}"
        );

        let sel = find_by_attr(&frag, "data-editor-selection", "12-15")
            .expect("selection node");
        let sel_style = if let NodeBlueprint::Element { attributes, .. } = sel {
            attributes
                .iter()
                .find_map(|a| match a {
                    Attribute::Property { key, value } if key == "style" => Some(value.as_str()),
                    _ => None,
                })
                .unwrap()
        } else {
            panic!("expected element");
        };
        assert!(
            sel_style.contains(&format!("left: {expected_sel_left:.2}px;")),
            "expected selection left {expected_sel_left:.2}px in style: {sel_style}"
        );
    }
}

/// Test-support entry points (not part of the stable API).
#[doc(hidden)]
pub mod __test_support {
    use super::*;

    /// Renders a fenced hover code line exactly as the hover popup does.
    pub fn hover_code_line(line: &str, lang_tag: &str) -> NodeBlueprint {
        highlight_hover_code_line(line, lang_tag, &EditorTheme::default())
    }

    /// Renders one syntax-highlighted line (lexical tokens) with a caret at end-of-line.
    #[cfg(feature = "builtin-syntax")]
    pub fn highlighted_line_with_eol_caret(
        line: &str,
        lang: Language,
        font_size: f32,
    ) -> Vec<NodeBlueprint> {
        let tokens = crate::syntax::SyntaxHighlighter::tokenize_line_lexical(line, lang);
        build_themed_line_spans_ex(
            line,
            &tokens,
            &EditorTheme::default(),
            &[],
            0,
            &[],
            None,
            &[line.chars().count()],
            &[],
            &[],
            &[],
            22.0,
            RenderWhitespace::Selection,
            false,
            font_size,
            true,
            "line",
            None,
        )
    }
}
