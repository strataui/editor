//! Caret movement, bracket jumping, viewport scrolling, and screen-to-buffer hit testing.

use super::{inlay_hint_visual_width, is_word_char, CodeEditor};
use crate::cursor::{MultiCursor, Position, Selection};

impl CodeEditor {
    /// Moves all active cursors left by 1 character.
    pub fn move_left(&mut self, select: bool) {
        let before = self.cursors.all().to_vec();
        let mut new_cursors = Vec::with_capacity(before.len());

        for sel in &before {
            let focus = sel.focus;
            let new_focus = if focus.col > 0 {
                Position::new(focus.line, focus.col - 1)
            } else if focus.line > 0 {
                let prev_line = focus.line - 1;
                let prev_len = self.buffer.line_len(prev_line);
                Position::new(prev_line, prev_len)
            } else {
                Position::ZERO
            };

            let anchor = if select { sel.anchor } else { new_focus };
            new_cursors.push(Selection::range(anchor, new_focus));
        }

        self.cursors = MultiCursor::from_selections(new_cursors);
    }

    /// Moves all active cursors right by 1 character.
    pub fn move_right(&mut self, select: bool) {
        let before = self.cursors.all().to_vec();
        let mut new_cursors = Vec::with_capacity(before.len());

        for sel in &before {
            let focus = sel.focus;
            let cur_line_len = self.buffer.line_len(focus.line);

            let new_focus = if focus.col < cur_line_len {
                Position::new(focus.line, focus.col + 1)
            } else if focus.line + 1 < self.buffer.line_count() {
                Position::new(focus.line + 1, 0)
            } else {
                Position::new(focus.line, cur_line_len)
            };

            let anchor = if select { sel.anchor } else { new_focus };
            new_cursors.push(Selection::range(anchor, new_focus));
        }

        self.cursors = MultiCursor::from_selections(new_cursors);
    }

    /// Moves all active cursors up by 1 line.
    pub fn move_up(&mut self, select: bool) {
        let before = self.cursors.all().to_vec();
        let mut new_cursors = Vec::with_capacity(before.len());

        for sel in &before {
            let focus = sel.focus;
            let new_focus = if focus.line > 0 {
                let prev_line = focus.line - 1;
                let prev_len = self.buffer.line_len(prev_line);
                Position::new(prev_line, focus.col.min(prev_len))
            } else {
                Position::new(0, 0)
            };

            let anchor = if select { sel.anchor } else { new_focus };
            new_cursors.push(Selection::range(anchor, new_focus));
        }

        self.cursors = MultiCursor::from_selections(new_cursors);
    }

    /// Moves all active cursors down by 1 line.
    pub fn move_down(&mut self, select: bool) {
        let before = self.cursors.all().to_vec();
        let mut new_cursors = Vec::with_capacity(before.len());

        for sel in &before {
            let focus = sel.focus;
            let new_focus = if focus.line + 1 < self.buffer.line_count() {
                let next_line = focus.line + 1;
                let next_len = self.buffer.line_len(next_line);
                Position::new(next_line, focus.col.min(next_len))
            } else {
                let last_len = self.buffer.line_len(focus.line);
                Position::new(focus.line, last_len)
            };

            let anchor = if select { sel.anchor } else { new_focus };
            new_cursors.push(Selection::range(anchor, new_focus));
        }

        self.cursors = MultiCursor::from_selections(new_cursors);
    }

    /// Moves all active cursors to the start of their respective line.
    pub fn move_to_line_start(&mut self, select: bool) {
        let before = self.cursors.all().to_vec();
        let mut new_cursors = Vec::with_capacity(before.len());

        for sel in &before {
            let new_focus = Position::new(sel.focus.line, 0);
            let anchor = if select { sel.anchor } else { new_focus };
            new_cursors.push(Selection::range(anchor, new_focus));
        }

        self.cursors = MultiCursor::from_selections(new_cursors);
    }

    /// Moves all active cursors to the end of their respective line.
    pub fn move_to_line_end(&mut self, select: bool) {
        let before = self.cursors.all().to_vec();
        let mut new_cursors = Vec::with_capacity(before.len());

        for sel in &before {
            let line_len = self.buffer.line_len(sel.focus.line);
            let new_focus = Position::new(sel.focus.line, line_len);
            let anchor = if select { sel.anchor } else { new_focus };
            new_cursors.push(Selection::range(anchor, new_focus));
        }

        self.cursors = MultiCursor::from_selections(new_cursors);
    }

    /// Smart `Home`: toggles each cursor between the first non-whitespace column on its line
    /// and column 0 (standard VS Code / IDE behavior).
    pub fn move_to_line_start_smart(&mut self, select: bool) {
        let before = self.cursors.all().to_vec();
        let mut next = Vec::with_capacity(before.len());
        for sel in &before {
            let line = sel.focus.line;
            let first_non_ws = self
                .buffer
                .line(line)
                .map(|l| l.chars().take_while(|c| *c == ' ' || *c == '\t').count())
                .unwrap_or(0);
            let target_col = if sel.focus.col == first_non_ws {
                0
            } else {
                first_non_ws
            };
            let new_focus = Position::new(line, target_col);
            let anchor = if select { sel.anchor } else { new_focus };
            next.push(Selection::range(anchor, new_focus));
        }
        self.cursors = MultiCursor::from_selections(next);
    }

    /// Jumps the primary cursor to its matching bracket (`Ctrl+Shift+\`).
    pub fn goto_matching_bracket(&mut self) -> bool {
        let pos = self.cursors.primary().focus;
        let mate = self.matching_bracket(pos).or_else(|| {
            if pos.col > 0 {
                self.matching_bracket(Position::new(pos.line, pos.col - 1))
            } else {
                None
            }
        });
        if let Some(target) = mate {
            self.cursors.set_single(target);
            self.ensure_cursor_visible();
            true
        } else {
            false
        }
    }

    /// Moves all cursors left by one word boundary.
    pub fn move_word_left(&mut self, select: bool) {
        let before = self.cursors.all().to_vec();
        let mut next = Vec::with_capacity(before.len());
        for sel in &before {
            let focus = sel.focus;
            let new_focus = if focus.col == 0 {
                if focus.line > 0 {
                    let prev = focus.line - 1;
                    Position::new(prev, self.buffer.line_len(prev))
                } else {
                    Position::ZERO
                }
            } else if let Some(line_str) = self.buffer.line(focus.line) {
                let chars: Vec<char> = line_str.chars().collect();
                let mut col = focus.col.min(chars.len());
                while col > 0 && chars[col - 1].is_whitespace() {
                    col -= 1;
                }
                if col > 0 {
                    let is_word = is_word_char(chars[col - 1]);
                    while col > 0
                        && is_word_char(chars[col - 1]) == is_word
                        && !chars[col - 1].is_whitespace()
                    {
                        col -= 1;
                    }
                }
                Position::new(focus.line, col)
            } else {
                Position::new(focus.line, 0)
            };
            let anchor = if select { sel.anchor } else { new_focus };
            next.push(Selection::range(anchor, new_focus));
        }
        self.cursors = MultiCursor::from_selections(next);
    }

    /// Moves all cursors right by one word boundary.
    pub fn move_word_right(&mut self, select: bool) {
        let before = self.cursors.all().to_vec();
        let mut next = Vec::with_capacity(before.len());
        for sel in &before {
            let focus = sel.focus;
            let cur_len = self.buffer.line_len(focus.line);
            let new_focus = if focus.col >= cur_len {
                if focus.line + 1 < self.buffer.line_count() {
                    Position::new(focus.line + 1, 0)
                } else {
                    Position::new(focus.line, cur_len)
                }
            } else if let Some(line_str) = self.buffer.line(focus.line) {
                let chars: Vec<char> = line_str.chars().collect();
                let mut col = focus.col.min(chars.len());
                while col < chars.len() && chars[col].is_whitespace() {
                    col += 1;
                }
                if col < chars.len() {
                    let is_word = is_word_char(chars[col]);
                    while col < chars.len()
                        && is_word_char(chars[col]) == is_word
                        && !chars[col].is_whitespace()
                    {
                        col += 1;
                    }
                }
                Position::new(focus.line, col)
            } else {
                Position::new(focus.line, cur_len)
            };
            let anchor = if select { sel.anchor } else { new_focus };
            next.push(Selection::range(anchor, new_focus));
        }
        self.cursors = MultiCursor::from_selections(next);
    }

    /// Moves cursors up by one viewport page.
    pub fn page_up(&mut self, select: bool) {
        let step = ((self.viewport_height / self.line_height.max(1.0)).floor() as usize).max(1);
        let before = self.cursors.all().to_vec();
        let mut next = Vec::with_capacity(before.len());
        for sel in &before {
            let target_line = sel.focus.line.saturating_sub(step);
            let target_col = sel.focus.col.min(self.buffer.line_len(target_line));
            let new_focus = Position::new(target_line, target_col);
            let anchor = if select { sel.anchor } else { new_focus };
            next.push(Selection::range(anchor, new_focus));
        }
        self.cursors = MultiCursor::from_selections(next);
        self.ensure_cursor_visible();
    }

    /// Moves cursors down by one viewport page.
    pub fn page_down(&mut self, select: bool) {
        let step = ((self.viewport_height / self.line_height.max(1.0)).floor() as usize).max(1);
        let max_line = self.buffer.line_count().saturating_sub(1);
        let before = self.cursors.all().to_vec();
        let mut next = Vec::with_capacity(before.len());
        for sel in &before {
            let target_line = (sel.focus.line + step).min(max_line);
            let target_col = sel.focus.col.min(self.buffer.line_len(target_line));
            let new_focus = Position::new(target_line, target_col);
            let anchor = if select { sel.anchor } else { new_focus };
            next.push(Selection::range(anchor, new_focus));
        }
        self.cursors = MultiCursor::from_selections(next);
        self.ensure_cursor_visible();
    }

    /// Scrolls the viewport vertically by `delta_y` pixels.
    pub fn scroll_by(&mut self, delta_y: f32) {
        self.set_scroll_top(self.scroll_top + delta_y);
    }

    /// Scrolls so that `logical_line` is positioned near the top of the viewport.
    pub fn scroll_to_line(&mut self, logical_line: usize) {
        if let Some(display_row) = self.logical_to_display_row(logical_line) {
            self.set_scroll_top(display_row as f32 * self.line_height);
        }
    }

    /// Adjusts `scroll_top` minimally so `logical_line` sits inside the visible viewport.
    pub fn ensure_line_visible(&mut self, logical_line: usize) {
        let Some(display_row) = self.logical_to_display_row(logical_line) else {
            return;
        };
        let row_top = display_row as f32 * self.line_height;
        let row_bottom = row_top + self.line_height;
        if row_top < self.scroll_top {
            self.set_scroll_top(row_top);
        } else if row_bottom > self.scroll_top + self.viewport_height {
            self.set_scroll_top(row_bottom - self.viewport_height);
        }
    }

    /// Scrolls minimally to keep the primary caret visible.
    pub fn ensure_cursor_visible(&mut self) {
        let line = self.cursors.primary().focus.line;
        self.ensure_line_visible(line);
    }

    /// Maps an editor-local pointer `(rel_x, rel_y)` to a document [`Position`].
    pub fn position_from_point(&self, rel_x: f32, rel_y: f32, gutter_width: f32) -> Position {
        let display_row =
            ((rel_y + self.scroll_top).max(0.0) / self.line_height.max(1.0)).floor() as usize;
        let visible = self.visible_logical_lines();
        let line = if visible.is_empty() {
            0
        } else {
            visible[display_row.min(visible.len() - 1)]
        };
        let code_x = (rel_x - gutter_width + self.scroll_left).max(0.0);
        let cw = self.char_width.max(1.0);
        let max_col = self.buffer.line_len(line);
        if !self.decorations.has_inlay_hints() {
            let raw_col = (code_x / cw).round() as usize;
            return Position::new(line, raw_col.min(max_col));
        }
        let hints = self.decorations.inlay_hints_on_line(line);
        let mut cum_hint_w = 0.0_f32;
        for hint in hints {
            let h_col = hint.col.min(max_col);
            let hint_start_x = h_col as f32 * cw + cum_hint_w;
            let hint_w = inlay_hint_visual_width(&hint.label);
            let hint_end_x = hint_start_x + hint_w;
            if code_x < hint_start_x {
                break;
            }
            if code_x < hint_end_x {
                return Position::new(line, h_col);
            }
            cum_hint_w += hint_w;
        }
        let doc_x = (code_x - cum_hint_w).max(0.0);
        let raw_col = (doc_x / cw).round() as usize;
        Position::new(line, raw_col.min(max_col))
    }
}
