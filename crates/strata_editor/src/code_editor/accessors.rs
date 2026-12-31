//! Buffer, viewport, theme, cursor, IME, and editor configuration accessors.

use super::metrics::{inlay_width_offset_for_col, measure_mono_text_width};
use super::{CodeEditor, MultiCursorModifier, PointerDragMode, RenderWhitespace};
use crate::buffer::LineBuffer;
use crate::cursor::{MultiCursor, Position};
use crate::history::HistoryStack;
use crate::ime::ImeComposition;
use crate::search::FindReplaceState;
use crate::theme::EditorTheme;

impl CodeEditor {
    /// Accesses the underlying line buffer.
    pub fn buffer(&self) -> &LineBuffer {
        &self.buffer
    }

    /// Accesses the undo/redo history stack.
    pub fn history(&self) -> &HistoryStack {
        &self.history
    }

    /// Accesses the active Find & Replace state.
    pub fn search(&self) -> &FindReplaceState {
        &self.search
    }

    /// Mutably accesses the active Find & Replace state.
    pub fn search_mut(&mut self) -> &mut FindReplaceState {
        &mut self.search
    }

    /// Moves the primary cursor to `pos` (clamped to valid buffer bounds) and collapses selection.
    pub fn set_cursor(&mut self, pos: Position) {
        let max_line = self.buffer.line_count().saturating_sub(1);
        let line = pos.line.min(max_line);
        let col = pos.col.min(self.buffer.line_len(line));
        self.cursors.set_single(Position::new(line, col));
        self.decorations.completion.close();
    }

    /// Accesses the active CSS-variable editor theme.
    pub fn theme(&self) -> &EditorTheme {
        &self.theme
    }

    /// Updates the active editor theme.
    pub fn set_theme(&mut self, theme: EditorTheme) {
        self.theme = theme;
    }

    pub fn read_only(&self) -> bool {
        self.read_only
    }

    pub fn set_read_only(&mut self, read_only: bool) {
        self.read_only = read_only;
    }

    pub fn scroll_top(&self) -> f32 {
        self.scroll_top
    }

    pub fn set_scroll_top(&mut self, scroll_top: f32) {
        let max_scroll = self.max_scroll_top();
        self.scroll_top = scroll_top.clamp(0.0, max_scroll);
    }

    pub fn scroll_left(&self) -> f32 {
        self.scroll_left
    }

    pub fn set_scroll_left(&mut self, scroll_left: f32) {
        self.scroll_left = scroll_left.max(0.0);
    }

    pub fn viewport_height(&self) -> f32 {
        self.viewport_height
    }

    pub fn set_viewport_height(&mut self, height: f32) {
        self.viewport_height = height.max(40.0);
        let max_scroll = self.max_scroll_top();
        self.scroll_top = self.scroll_top.clamp(0.0, max_scroll);
    }

    pub fn line_height(&self) -> f32 {
        self.line_height
    }

    pub fn set_line_height(&mut self, line_height: f32) {
        self.line_height = line_height.max(12.0);
    }

    pub fn char_width(&self) -> f32 {
        self.char_width
    }

    pub fn set_char_width(&mut self, char_width: f32) {
        self.char_width = char_width.max(4.0);
    }

    /// Computes the horizontal visual X offset (relative to the code content start, excluding
    /// gutter and left padding) for `(line, col)`, accounting for all preceding inlay hints.
    pub fn col_to_x(&self, line: usize, col: usize) -> f32 {
        let max_col = self.buffer.line_len(line);
        let c = col.min(max_col);
        let text_x = if let Some(line_str) = self.buffer.line(line) {
            if line_str.is_ascii() && !line_str.as_bytes().contains(&b'\t') {
                c as f32 * self.char_width
            } else {
                let end_byte = line_str
                    .char_indices()
                    .nth(c)
                    .map(|(b, _)| b)
                    .unwrap_or(line_str.len());
                let cw = self.char_width.max(1.0);
                let measured = measure_mono_text_width(&line_str[..end_byte], cw / 0.60);
                if measured.is_finite() && measured > 0.0 {
                    measured
                } else {
                    c as f32 * cw
                }
            }
        } else {
            c as f32 * self.char_width
        };
        let hint_x = if self.decorations.has_inlay_hints() {
            let hints = self.decorations.inlay_hints_on_line(line);
            inlay_width_offset_for_col(&hints, c, false, max_col)
        } else {
            0.0
        };
        text_x + hint_x
    }

    pub fn max_scroll_top(&self) -> f32 {
        let visible_rows = self.visible_logical_lines().len().max(1) as f32;
        // Bottom slack of two rows keeps the final line fully reachable even when the measured
        // viewport overlaps chrome (horizontal scrollbar, status bar, sticky header).
        (visible_rows * self.line_height + 2.0 * self.line_height - self.viewport_height).max(0.0)
    }

    /// Accesses the active cursors.
    pub fn cursors(&self) -> &MultiCursor {
        &self.cursors
    }

    /// Accesses the active cursors mutably.
    pub fn cursors_mut(&mut self) -> &mut MultiCursor {
        &mut self.cursors
    }

    /// Returns the active IME composition state.
    pub fn ime(&self) -> &ImeComposition {
        &self.ime
    }

    /// Mutably accesses the IME composition state.
    pub fn ime_mut(&mut self) -> &mut ImeComposition {
        &mut self.ime
    }

    /// Returns the configured tab size (in spaces).
    pub fn tab_size(&self) -> usize {
        self.tab_size
    }

    /// Configures tab size.
    pub fn set_tab_size(&mut self, size: usize) {
        self.tab_size = size.max(1);
    }

    /// Returns whether indentation inserts spaces (`true`) or literal `\t` tabs (`false`).
    pub fn insert_spaces(&self) -> bool {
        self.insert_spaces
    }

    /// Configures whether indentation inserts spaces (`true`) or literal `\t` tabs (`false`).
    pub fn set_insert_spaces(&mut self, insert_spaces: bool) {
        self.insert_spaces = insert_spaces;
    }

    /// Returns whether `LanguageConfig::auto_closing_pairs` auto-close on single-char typing.
    pub fn auto_closing_pairs_enabled(&self) -> bool {
        self.auto_closing_pairs_enabled
    }

    /// Enables or disables `LanguageConfig`-driven auto-closing brackets and quotes.
    pub fn set_auto_closing_pairs(&mut self, enabled: bool) {
        self.auto_closing_pairs_enabled = enabled;
    }

    /// Returns whether undo history has at least one transaction.
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// Returns whether redo history has at least one transaction.
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Returns the active multi-cursor click modifier (`Alt` or `CtrlCmd`).
    pub fn multi_cursor_modifier(&self) -> MultiCursorModifier {
        self.multi_cursor_modifier
    }

    /// Sets the active multi-cursor click modifier.
    pub fn set_multi_cursor_modifier(&mut self, modifier: MultiCursorModifier) {
        self.multi_cursor_modifier = modifier;
    }

    /// Toggles the multi-cursor click modifier between `Alt` and `CtrlCmd` and returns the new mode.
    pub fn toggle_multi_cursor_modifier(&mut self) -> MultiCursorModifier {
        self.multi_cursor_modifier = match self.multi_cursor_modifier {
            MultiCursorModifier::Alt => MultiCursorModifier::CtrlCmd,
            MultiCursorModifier::CtrlCmd => MultiCursorModifier::Alt,
        };
        self.multi_cursor_modifier
    }

    /// Returns whether rectangular Column Selection Mode is active.
    pub fn column_selection_mode(&self) -> bool {
        self.column_selection_mode
    }

    /// Enables or disables rectangular Column Selection Mode.
    pub fn set_column_selection_mode(&mut self, enabled: bool) {
        self.column_selection_mode = enabled;
    }

    /// Returns the active whitespace rendering mode.
    pub fn render_whitespace(&self) -> RenderWhitespace {
        self.render_whitespace
    }

    /// Sets the active whitespace rendering mode.
    pub fn set_render_whitespace(&mut self, mode: RenderWhitespace) {
        self.render_whitespace = mode;
    }

    /// Returns whether control characters are rendered visibly.
    pub fn render_control_chars(&self) -> bool {
        self.render_control_chars
    }

    /// Sets whether control characters are rendered visibly.
    pub fn set_render_control_chars(&mut self, enabled: bool) {
        self.render_control_chars = enabled;
    }

    /// Returns the current active pointer drag gesture mode.
    pub fn drag_mode(&self) -> PointerDragMode {
        self.drag_mode
    }

    /// Counts the total number of selected UTF-8 characters across all active selections
    /// (including line breaks between selected lines) for VS Code's `Ln X, Col Y (N selected)` badge.
    pub fn selected_char_count(&self) -> usize {
        let mut total = 0usize;
        for sel in self.cursors.all() {
            if sel.is_collapsed() {
                continue;
            }
            let (s, e) = sel.ordered_range();
            if s.line == e.line {
                total += e.col.saturating_sub(s.col);
            } else {
                let first_len = self.buffer.line_len(s.line);
                total += first_len.saturating_sub(s.col) + 1;
                for line in (s.line + 1)..e.line {
                    total += self.buffer.line_len(line) + 1;
                }
                total += e.col;
            }
        }
        total
    }

    /// Returns the soft-wrap column limit, if enabled.
    pub fn wrap_column(&self) -> Option<usize> {
        self.wrap_column
    }

    /// Configures soft-wrap column limit.
    pub fn set_wrap_column(&mut self, wrap: Option<usize>) {
        self.wrap_column = wrap;
    }

    /// Total number of lines in the buffer.
    pub fn line_count(&self) -> usize {
        self.buffer.line_count()
    }

    /// Serializes entire buffer content to a String.
    pub fn text(&self) -> String {
        self.buffer.to_string()
    }

    /// Replaces entire buffer content and resets history.
    pub fn set_text(&mut self, text: &str) {
        self.buffer = LineBuffer::from_str(text);
        self.cursors.set_single(Position::ZERO);
        self.history = HistoryStack::default();
        self.folded_lines.clear();
        self.selection_expansion_stack.clear();
        self.scroll_top = 0.0;
        self.scroll_left = 0.0;
        self.syntax_provider.parse_full(&self.buffer);
        self.edit_revision = self.edit_revision.wrapping_add(1);
        self.on_buffer_mutated();
    }
}
