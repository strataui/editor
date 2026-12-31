//! Reactive shared [`CodeEditorHandle`] and transient interaction state.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use strata_dom::{NodeBlueprint, Signal, View};

use crate::buffer::LineBuffer;
use crate::code_editor::CodeEditor;
use crate::cursor::Position;
use crate::decorations::DecorationStore;
use crate::diagnostics::{DiagnosticCounts, EditorDiagnostic};
use crate::language::{LanguageConfig, LanguageId, SyntaxProvider};
use crate::minimap::MinimapCache;
#[cfg(feature = "builtin-syntax")]
use crate::syntax::Language;
use crate::theme::EditorTheme;

#[cfg(feature = "builtin-lsp")]
use super::handle_lsp::LspAttachment;
use super::options::CodeEditorOptions;
use super::render::render_interactive_editor;

/// Transient interaction state shared by all clones of a [`CodeEditorHandle`] (and persisted
/// across hook re-renders via `PendingChangeState`).
#[derive(Default)]
pub(super) struct EditorUiState {
    pub(super) pointer_in_hover_popup: Cell<bool>,
    pub(super) hover_hide_timer: Cell<Option<strata_dom::TimerId>>,
    /// `(line, start_col, end_col)` of the Ctrl/Cmd+hover navigable token.
    pub(super) ctrl_hover_link: Cell<Option<(usize, usize, usize)>>,
    /// Viewport-relative position of the built-in right-click context menu.
    pub(super) context_menu_pos: Cell<Option<(f32, f32)>>,
    pub(super) goto_line_open: Cell<bool>,
    pub(super) goto_line_query: RefCell<String>,
    pub(super) blink_hidden: Cell<bool>,
    pub(super) blink_timer: Cell<Option<strata_dom::TimerId>>,
}

#[derive(Default)]
pub(super) struct PendingChangeState {
    pub(super) ui: Rc<EditorUiState>,
    pub(super) last_diag_revision: u64,
    pub(super) on_change_timer: Option<strata_dom::TimerId>,
    pub(super) diag_timer: Option<strata_dom::TimerId>,
    pub(super) last_on_change: Option<Rc<dyn Fn(String)>>,
    pub(super) last_notified_revision: u64,
}

/// Reactive shared handle to a [`CodeEditor`] instance.
///
/// Wraps `Rc<RefCell<CodeEditor>>` alongside a reactive `Signal<u64>` revision counter so
/// editing, scrolling, folding, and Find & Replace trigger immediate fine-grained UI updates
/// without cloning the underlying B-Tree text rope.
#[derive(Clone)]
pub struct CodeEditorHandle {
    pub(super) inner: Rc<RefCell<CodeEditor>>,
    pub(super) revision: Signal<u64>,
    pub(super) minimap_dragging: Rc<Cell<bool>>,
    pub(super) measured_viewport_height: Rc<Cell<Option<f32>>>,
    pub(super) minimap_cache: Rc<RefCell<Option<MinimapCache>>>,
    pub(super) pending_change: Rc<RefCell<PendingChangeState>>,
    pub(super) hover_timer: Rc<Cell<Option<strata_dom::TimerId>>>,
    pub(super) last_hover_cell: Rc<Cell<Option<Position>>>,
    pub(super) ui: Rc<EditorUiState>,
    #[cfg(feature = "builtin-lsp")]
    pub(super) lsp_attachment: Rc<RefCell<Option<LspAttachment>>>,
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
    fn from_editor(editor: CodeEditor) -> Self {
        Self {
            inner: Rc::new(RefCell::new(editor)),
            revision: Signal::new(0),
            minimap_dragging: Rc::new(Cell::new(false)),
            measured_viewport_height: Rc::new(Cell::new(None)),
            minimap_cache: Rc::new(RefCell::new(None)),
            pending_change: Rc::new(RefCell::new(PendingChangeState::default())),
            hover_timer: Rc::new(Cell::new(None)),
            last_hover_cell: Rc::new(Cell::new(None)),
            ui: Rc::new(EditorUiState::default()),
            #[cfg(feature = "builtin-lsp")]
            lsp_attachment: Rc::new(RefCell::new(None)),
        }
        .with_ui()
    }

    /// Creates a raw, zero-grammar handle initialized with `initial_text`.
    pub fn new_raw(initial_text: &str) -> Self {
        Self::from_editor(CodeEditor::new_raw(initial_text))
    }

    /// Creates a standalone handle initialized with a pluggable [`LanguageConfig`] and [`SyntaxProvider`].
    pub fn with_provider(
        initial_text: &str,
        config: LanguageConfig,
        provider: Box<dyn SyntaxProvider>,
    ) -> Self {
        Self::from_editor(CodeEditor::with_provider(initial_text, config, provider))
    }

    /// Creates a new standalone handle initialized with `initial_text` and a built-in [`Language`].
    #[cfg(feature = "builtin-syntax")]
    pub fn new(initial_text: &str, language: Language) -> Self {
        Self::from_editor(CodeEditor::new(initial_text, language))
    }

    pub(super) fn from_parts(
        inner: Rc<RefCell<CodeEditor>>,
        revision: Signal<u64>,
        minimap_dragging: Rc<Cell<bool>>,
        measured_viewport_height: Rc<Cell<Option<f32>>>,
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
            hover_timer: Rc::new(Cell::new(None)),
            last_hover_cell: Rc::new(Cell::new(None)),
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

    pub(super) fn cancel_blink(&self) {
        if let Some(t) = self.ui.blink_timer.take() {
            strata_dom::cancel_timeout(t);
        }
        self.ui.blink_hidden.set(false);
    }

    pub(super) fn ensure_blink_timer(&self) {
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

    pub(super) fn schedule_hover_hide(&self) {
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

    pub(super) fn clear_ctrl_link(&self) {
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

    pub(super) fn notify_edit_change(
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
}
