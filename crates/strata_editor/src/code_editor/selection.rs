//! Multi-cursor management, occurrence selection, word/line bounds, and smart selection expansion.

use super::{is_word_char, CodeEditor};
use crate::cursor::{MultiCursor, Position, Selection};

impl CodeEditor {
    /// Selects all text in the document.
    pub fn select_all(&mut self) {
        let total_lines = self.buffer.line_count();
        let last_line = total_lines.saturating_sub(1);
        let last_col = self.buffer.line_len(last_line);
        self.cursors.set_single(Position::ZERO);
        self.cursors.all_mut()[0] =
            Selection::range(Position::ZERO, Position::new(last_line, last_col));
    }

    /// Adds a cursor on the line above the topmost active cursor (`Shift+Alt+Up` / `Ctrl+Alt+Up`).
    pub fn add_cursor_above(&mut self) {
        let mut additions = Vec::new();
        for sel in self.cursors.all() {
            if sel.focus.line > 0 {
                let target_line = sel.focus.line - 1;
                let col = sel.focus.col.min(self.buffer.line_len(target_line));
                additions.push(Position::new(target_line, col));
            }
        }
        for pos in additions {
            self.cursors.add_cursor(pos);
        }
        self.ensure_cursor_visible();
    }

    /// Adds a cursor on the line below the bottommost active cursor (`Shift+Alt+Down` / `Ctrl+Alt+Down`).
    pub fn add_cursor_below(&mut self) {
        let max_line = self.buffer.line_count().saturating_sub(1);
        let mut additions = Vec::new();
        for sel in self.cursors.all() {
            if sel.focus.line < max_line {
                let target_line = sel.focus.line + 1;
                let col = sel.focus.col.min(self.buffer.line_len(target_line));
                additions.push(Position::new(target_line, col));
            }
        }
        for pos in additions {
            self.cursors.add_cursor(pos);
        }
        self.ensure_cursor_visible();
    }

    /// Places a collapsed cursor at the end of every line spanned by active selections (`Shift+Alt+I`).
    pub fn add_cursors_to_line_ends(&mut self) {
        let mut lines = Vec::new();
        for sel in self.cursors.all() {
            let (s, e) = sel.ordered_range();
            let last_line = if e.line > s.line && e.col == 0 {
                e.line - 1
            } else {
                e.line
            };
            for line in s.line..=last_line {
                if !lines.contains(&line) {
                    lines.push(line);
                }
            }
        }
        if lines.is_empty() {
            return;
        }
        let sels: Vec<Selection> = lines
            .into_iter()
            .map(|l| Selection::point(Position::new(l, self.buffer.line_len(l))))
            .collect();
        self.cursors = MultiCursor::from_selections(sels);
    }

    /// Selects the word under cursor if collapsed, or adds a cursor on the next matching occurrence (`Ctrl+D`).
    pub fn add_next_occurrence(&mut self) -> bool {
        let primary = *self.cursors.primary();
        if primary.is_collapsed() {
            let (ws, we) = self.word_bounds_at(primary.focus);
            if ws != we {
                self.cursors.set_single(ws);
                self.cursors.all_mut()[0] = Selection::range(ws, we);
                return true;
            }
            return false;
        }
        let needle =
            crate::clipboard::ClipboardBridge::from_selection(&self.buffer, primary).plain_text;
        if needle.is_empty() || needle.contains('\n') {
            return false;
        }
        let needle_chars = needle.chars().count();
        let last_end = self
            .cursors
            .all()
            .iter()
            .map(|s| s.ordered_range().1)
            .max()
            .unwrap_or(Position::ZERO);

        let all_matches = self.find_literal_occurrences(&needle, needle_chars);
        let existing: Vec<(Position, Position)> = self
            .cursors
            .all()
            .iter()
            .map(|s| s.ordered_range())
            .collect();

        // First look after `last_end`, then wrap around from the start of the file.
        let next = all_matches
            .iter()
            .find(|&&(s, e)| s >= last_end && !existing.contains(&(s, e)))
            .or_else(|| {
                all_matches
                    .iter()
                    .find(|&&(s, e)| !existing.contains(&(s, e)))
            })
            .copied();

        if let Some((s, e)) = next {
            self.cursors.add_selection(Selection::range(s, e));
            self.ensure_line_visible(s.line);
            true
        } else {
            false
        }
    }

    /// Adds a cursor on the previous matching occurrence of the selected text (or current word).
    pub fn add_previous_occurrence(&mut self) -> bool {
        let primary = *self.cursors.primary();
        if primary.is_collapsed() {
            let (ws, we) = self.word_bounds_at(primary.focus);
            if ws != we {
                self.cursors.set_single(ws);
                self.cursors.all_mut()[0] = Selection::range(ws, we);
                return true;
            }
            return false;
        }
        let needle =
            crate::clipboard::ClipboardBridge::from_selection(&self.buffer, primary).plain_text;
        if needle.is_empty() || needle.contains('\n') {
            return false;
        }
        let needle_chars = needle.chars().count();
        let first_start = self
            .cursors
            .all()
            .iter()
            .map(|s| s.ordered_range().0)
            .min()
            .unwrap_or(Position::ZERO);

        let all_matches = self.find_literal_occurrences(&needle, needle_chars);
        let existing: Vec<(Position, Position)> = self
            .cursors
            .all()
            .iter()
            .map(|s| s.ordered_range())
            .collect();

        let prev = all_matches
            .iter()
            .rev()
            .find(|&&(s, e)| e <= first_start && !existing.contains(&(s, e)))
            .or_else(|| {
                all_matches
                    .iter()
                    .rev()
                    .find(|&&(s, e)| !existing.contains(&(s, e)))
            })
            .copied();

        if let Some((s, e)) = prev {
            self.cursors.add_selection(Selection::range(s, e));
            self.ensure_line_visible(s.line);
            true
        } else {
            false
        }
    }

    /// Selects every occurrence of the currently selected text (or word under caret) (`Ctrl+Shift+L` / `Ctrl+F2`).
    pub fn select_all_occurrences(&mut self) -> usize {
        let primary = *self.cursors.primary();
        let needle = if primary.is_collapsed() {
            let (ws, we) = self.word_bounds_at(primary.focus);
            if ws == we {
                return 0;
            }
            crate::clipboard::ClipboardBridge::from_selection(
                &self.buffer,
                Selection::range(ws, we),
            )
            .plain_text
        } else {
            crate::clipboard::ClipboardBridge::from_selection(&self.buffer, primary).plain_text
        };
        if needle.is_empty() || needle.contains('\n') {
            return 0;
        }
        let needle_chars = needle.chars().count();
        let matches = self.find_literal_occurrences(&needle, needle_chars);
        if matches.is_empty() {
            return 0;
        }
        let count = matches.len();
        let sels: Vec<Selection> = matches
            .into_iter()
            .map(|(s, e)| Selection::range(s, e))
            .collect();
        self.cursors = MultiCursor::from_selections(sels);
        count
    }

    fn find_literal_occurrences(
        &self,
        needle: &str,
        needle_chars: usize,
    ) -> Vec<(Position, Position)> {
        let mut out = Vec::new();
        for line_idx in 0..self.buffer.line_count() {
            let Some(line) = self.buffer.line(line_idx) else {
                continue;
            };
            let mut search_from = 0usize;
            while let Some(rel) = line[search_from..].find(needle) {
                let start_byte = search_from + rel;
                let start_col = line[..start_byte].chars().count();
                out.push((
                    Position::new(line_idx, start_col),
                    Position::new(line_idx, start_col + needle_chars),
                ));
                search_from = start_byte + needle.len().max(1);
                if search_from >= line.len() {
                    break;
                }
            }
        }
        out
    }

    /// Selects the current line, or extends the selection down by one more line on repeated `Ctrl+L`.
    pub fn select_current_line_extend(&mut self) {
        let sel = *self.cursors.primary();
        let (s, e) = sel.ordered_range();
        let line_count = self.buffer.line_count();
        let start = Position::new(s.line, 0);
        let target_line = if sel.is_collapsed() {
            s.line
        } else if e.col == 0 && e.line > s.line {
            e.line.min(line_count.saturating_sub(1))
        } else {
            e.line
        };
        let end = if target_line + 1 < line_count {
            Position::new(target_line + 1, 0)
        } else {
            Position::new(target_line, self.buffer.line_len(target_line))
        };
        self.cursors.set_single(start);
        self.cursors.all_mut()[0] = Selection::range(start, end);
        self.ensure_cursor_visible();
    }

    /// Smart selection expansion (`Shift+Alt+Right`):
    /// caret -> word -> enclosing quote/bracket interior -> enclosing brackets -> full line -> full document.
    pub fn expand_selection(&mut self) {
        let current = self.cursors.all().to_vec();
        let sel = *self.cursors.primary();
        let (s, e) = sel.ordered_range();
        let total_lines = self.buffer.line_count();
        let doc_end = Position::new(
            total_lines.saturating_sub(1),
            self.buffer.line_len(total_lines.saturating_sub(1)),
        );

        let next_range: Option<(Position, Position)> = if sel.is_collapsed() {
            let (ws, we) = self.word_bounds_at(s);
            if ws != we {
                Some((ws, we))
            } else {
                Some((
                    Position::new(s.line, 0),
                    Position::new(s.line, self.buffer.line_len(s.line)),
                ))
            }
        } else {
            // Try enclosing brackets/quotes on the same line, then full line, then whole document.
            let mut candidate = None;
            if s.line == e.line {
                if let Some(line_str) = self.buffer.line(s.line) {
                    let chars: Vec<char> = line_str.chars().collect();
                    let pairs = [('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('\'', '\'')];
                    'outer: for &(open, close) in &pairs {
                        let mut left = s.col;
                        while left > 0 {
                            left -= 1;
                            if chars[left] == open {
                                if let Some(rel_r) =
                                    chars[e.col..].iter().position(|&c| c == close)
                                {
                                    let right = e.col + rel_r;
                                    let inner =
                                        (Position::new(s.line, left + 1), Position::new(s.line, right));
                                    let outer = (
                                        Position::new(s.line, left),
                                        Position::new(s.line, right + 1),
                                    );
                                    if (s, e) != inner && inner.0 < inner.1 {
                                        candidate = Some(inner);
                                    } else if (s, e) != outer {
                                        candidate = Some(outer);
                                    }
                                    if candidate.is_some() {
                                        break 'outer;
                                    }
                                }
                            }
                        }
                    }
                    if candidate.is_none() {
                        let line_start = Position::new(s.line, 0);
                        let line_end = Position::new(s.line, chars.len());
                        if (s, e) != (line_start, line_end) {
                            candidate = Some((line_start, line_end));
                        }
                    }
                }
            }
            candidate.or_else(|| {
                if (s, e) != (Position::ZERO, doc_end) {
                    Some((Position::ZERO, doc_end))
                } else {
                    None
                }
            })
        };

        if let Some((ns, ne)) = next_range {
            if (ns, ne) != (s, e) {
                self.selection_expansion_stack.push(current);
                self.cursors.set_single(ns);
                self.cursors.all_mut()[0] = Selection::range(ns, ne);
            }
        }
    }

    /// Reverses the last `expand_selection` step (`Shift+Alt+Left`).
    pub fn shrink_selection(&mut self) {
        if let Some(prev) = self.selection_expansion_stack.pop() {
            self.cursors = MultiCursor::from_selections(prev);
        } else {
            let focus = self.cursors.primary().focus;
            self.cursors.set_single(focus);
        }
    }

    /// Returns the `(start, end)` word/token boundaries surrounding `pos`.
    pub fn word_bounds_at(&self, pos: Position) -> (Position, Position) {
        let line = pos.line.min(self.buffer.line_count().saturating_sub(1));
        let Some(line_str) = self.buffer.line(line) else {
            return (Position::new(line, 0), Position::new(line, 0));
        };
        let chars: Vec<char> = line_str.chars().collect();
        if chars.is_empty() {
            return (Position::new(line, 0), Position::new(line, 0));
        }
        let idx = pos.col.min(chars.len().saturating_sub(1));
        if chars[idx].is_whitespace() {
            let mut start = idx;
            while start > 0 && chars[start - 1].is_whitespace() {
                start -= 1;
            }
            let mut end = idx + 1;
            while end < chars.len() && chars[end].is_whitespace() {
                end += 1;
            }
            return (Position::new(line, start), Position::new(line, end));
        }
        let target_is_word = is_word_char(chars[idx]);
        let mut start = idx;
        while start > 0
            && is_word_char(chars[start - 1]) == target_is_word
            && !chars[start - 1].is_whitespace()
        {
            start -= 1;
        }
        let mut end = idx + 1;
        while end < chars.len()
            && is_word_char(chars[end]) == target_is_word
            && !chars[end].is_whitespace()
        {
            end += 1;
        }
        (Position::new(line, start), Position::new(line, end))
    }

    /// Selects the identifier/word surrounding `pos` (used on double-click).
    pub fn select_word_at(&mut self, pos: Position) {
        let (start, end) = self.word_bounds_at(pos);
        self.cursors.set_single(start);
        self.cursors.all_mut()[0] = Selection::range(start, end);
    }

    /// Selects the entire logical line (used on triple-click).
    pub fn select_line(&mut self, line: usize) {
        let clamped = line.min(self.buffer.line_count().saturating_sub(1));
        let len = self.buffer.line_len(clamped);
        self.cursors.set_single(Position::new(clamped, 0));
        self.cursors.all_mut()[0] =
            Selection::range(Position::new(clamped, 0), Position::new(clamped, len));
    }
}
