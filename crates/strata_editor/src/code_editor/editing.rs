//! Atomic text editing mutations, auto-closing pairs, auto-indent newlines, and undo/redo history.

use super::{is_word_char, CodeEditor};
use crate::cursor::{MultiCursor, Position, Selection};

impl CodeEditor {
    pub(super) fn indent_unit(&self) -> String {
        if self.insert_spaces {
            " ".repeat(self.tab_size.max(1))
        } else {
            "\t".to_string()
        }
    }

    fn char_at_position(&self, pos: Position) -> Option<char> {
        self.buffer.line(pos.line)?.chars().nth(pos.col)
    }

    fn char_before_position(&self, pos: Position) -> Option<char> {
        if pos.col == 0 {
            return None;
        }
        self.buffer.line(pos.line)?.chars().nth(pos.col - 1)
    }

    /// Inserts a character at all active cursors (honoring `LanguageConfig::auto_closing_pairs`
    /// when `auto_closing_pairs_enabled()` is active, or Enter with auto-indentation).
    pub fn insert_char(&mut self, ch: char) {
        if ch == '\n' {
            self.insert_newline();
            return;
        }
        if self.auto_closing_pairs_enabled {
            self.insert_char_with_auto_close(ch);
        } else {
            self.insert_text(&ch.to_string());
        }
    }

    /// Inserts a single character applying `LanguageConfig::auto_closing_pairs`:
    /// 1. Wraps non-empty selections when `ch` is an opening pair delimiter.
    /// 2. Skips over an immediately following matching closing delimiter.
    /// 3. Inserts both `open` + `close` and places each caret between them.
    pub fn insert_char_with_auto_close(&mut self, ch: char) {
        if ch == '\n' {
            self.insert_newline();
            return;
        }
        let open_pair = self
            .language_config
            .auto_closing_pairs
            .iter()
            .copied()
            .find(|&(o, _)| o == ch);
        let is_closer = self
            .language_config
            .auto_closing_pairs
            .iter()
            .any(|&(_, c)| c == ch);

        let any_non_collapsed = self.cursors.all().iter().any(|s| !s.is_collapsed());

        // 1. Wrap non-empty selections when typing an opening pair character.
        if any_non_collapsed {
            if let Some((open, close)) = open_pair {
                self.wrap_selections_with_pair(open, close);
                return;
            }
            self.insert_text(&ch.to_string());
            return;
        }

        // 2. Skip-over closing delimiter when every collapsed cursor sits right before `ch`.
        if is_closer
            && self
                .cursors
                .all()
                .iter()
                .all(|s| self.char_at_position(s.focus) == Some(ch))
        {
            self.move_right(false);
            return;
        }

        // 3. Auto-insert matching pair when next char is boundary/whitespace (and for symmetric quotes
        //    previous char is not alphanumeric/identifier so apostrophes & lifetimes behave naturally).
        if let Some((open, close)) = open_pair {
            let can_auto_close = self.cursors.all().iter().all(|s| {
                let next_ok = match self.char_at_position(s.focus) {
                    None => true,
                    Some(nc) => {
                        nc.is_whitespace()
                            || matches!(nc, ')' | ']' | '}' | ',' | ';' | ':' | '.')
                    }
                };
                let prev_ok = if open == close {
                    !self
                        .char_before_position(s.focus)
                        .is_some_and(|pc| is_word_char(pc) || pc == '\\')
                } else {
                    true
                };
                next_ok && prev_ok
            });

            if can_auto_close {
                let pair_str = format!("{open}{close}");
                self.insert_text(&pair_str);
                self.move_left(false);
                return;
            }
        }

        self.insert_text(&ch.to_string());
    }

    fn wrap_selections_with_pair(&mut self, open: char, close: char) {
        self.cursors.normalize();
        let before_all = self.cursors.all().to_vec();
        let descending = self.cursors.selections_descending();
        let mut operations = Vec::with_capacity(descending.len() * 2);
        let mut syntax_edits = Vec::with_capacity(descending.len() * 2);
        let mut new_sels: Vec<Selection> = Vec::with_capacity(descending.len());

        for sel in descending {
            let (start, end) = sel.ordered_range();
            if start != end {
                let selected =
                    crate::clipboard::ClipboardBridge::from_selection(&self.buffer, sel).plain_text;
                let wrapped = format!("{open}{selected}{close}");
                let (del_edit, _) = self.buffer.compute_edit_delta(start, end, "");
                let deleted = self
                    .buffer
                    .delete_range(start.line, start.col, end.line, end.col);
                syntax_edits.push(del_edit);
                operations.push(crate::history::EditOperation::Delete {
                    start,
                    end,
                    text: deleted,
                });
                let (ins_edit, _) = self.buffer.compute_edit_delta(start, start, &wrapped);
                self.buffer.insert_str(start.line, start.col, &wrapped);
                syntax_edits.push(ins_edit);
                operations.push(crate::history::EditOperation::Insert {
                    pos: start,
                    text: wrapped.clone(),
                });
                let lines_vec: Vec<&str> = wrapped.split('\n').collect();
                for s in &mut new_sels {
                    s.anchor =
                        crate::cursor::shift_position_after_edit(s.anchor, start, end, &lines_vec);
                    s.focus =
                        crate::cursor::shift_position_after_edit(s.focus, start, end, &lines_vec);
                }
                let inner_start = Position::new(start.line, start.col + 1);
                let inner_end = if start.line == end.line {
                    Position::new(end.line, end.col + 1)
                } else {
                    end
                };
                new_sels.push(Selection::range(inner_start, inner_end));
            } else {
                let pair_str = format!("{open}{close}");
                let (ins_edit, _) = self.buffer.compute_edit_delta(start, start, &pair_str);
                self.buffer.insert_str(start.line, start.col, &pair_str);
                syntax_edits.push(ins_edit);
                operations.push(crate::history::EditOperation::Insert {
                    pos: start,
                    text: pair_str.clone(),
                });
                let lines_vec = [pair_str.as_str()];
                for s in &mut new_sels {
                    s.anchor =
                        crate::cursor::shift_position_after_edit(s.anchor, start, end, &lines_vec);
                    s.focus =
                        crate::cursor::shift_position_after_edit(s.focus, start, end, &lines_vec);
                }
                new_sels.push(Selection::point(Position::new(start.line, start.col + 1)));
            }
        }

        self.cursors = MultiCursor::from_selections(new_sels);
        self.history
            .push_transaction(crate::history::EditorTransaction::new(
                operations,
                before_all,
                self.cursors.all().to_vec(),
            ));
        self.apply_syntax_edits_and_reparse(&syntax_edits);
    }

    /// Inserts a newline with automatic indentation calculated from the syntax engine.
    /// When the caret sits directly between a matching `LanguageConfig::brackets` pair
    /// (e.g. `{|}`, `[|]`, `(|)`), performs smart VS Code brace splitting across 3 lines.
    pub fn insert_newline(&mut self) {
        self.cursors.normalize();
        let before_all = self.cursors.all().to_vec();
        let descending = self.cursors.selections_descending();

        let mut operations = Vec::with_capacity(descending.len() * 2);
        let mut syntax_edits = Vec::with_capacity(descending.len() * 2);
        let mut processed_carets: Vec<Position> = Vec::with_capacity(descending.len());

        for sel in descending {
            let (start, end) = sel.ordered_range();
            if start != end {
                let (del_edit, _) = self.buffer.compute_edit_delta(start, end, "");
                let deleted = self
                    .buffer
                    .delete_range(start.line, start.col, end.line, end.col);
                syntax_edits.push(del_edit);
                operations.push(crate::history::EditOperation::Delete {
                    start,
                    end,
                    text: deleted,
                });
            }

            let base_line = self.buffer.line(start.line).unwrap_or("");
            let base_indent: String = base_line
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            let prev_ch = self.char_before_position(start);
            let next_ch = self.char_at_position(start);
            let between_brackets = match (prev_ch, next_ch) {
                (Some(o), Some(c)) => self
                    .language_config
                    .brackets
                    .iter()
                    .any(|&(bo, bc)| bo == o && bc == c),
                _ => false,
            };

            if between_brackets {
                let inner_indent = format!("{base_indent}{}", self.indent_unit());
                let inserted_text = format!("\n{inner_indent}\n{base_indent}");
                let (ins_edit, _) = self.buffer.compute_edit_delta(start, start, &inserted_text);

                self.buffer.insert_str(start.line, start.col, &inserted_text);
                syntax_edits.push(ins_edit);
                operations.push(crate::history::EditOperation::Insert {
                    pos: start,
                    text: inserted_text,
                });

                let lines_slice: Vec<&str> = vec!["", &inner_indent, &base_indent];
                let my_new_pos = Position::new(start.line + 1, inner_indent.chars().count());
                for caret in &mut processed_carets {
                    *caret =
                        crate::cursor::shift_position_after_edit(*caret, start, end, &lines_slice);
                }
                processed_carets.push(my_new_pos);
                continue;
            }

            let indent_spaces = self
                .syntax_provider
                .compute_auto_indent(&self.buffer, start.line, self.tab_size);
            let indent_str = if indent_spaces > 0 {
                " ".repeat(indent_spaces)
            } else {
                String::new()
            };
            let inserted_text = format!("\n{indent_str}");
            let (ins_edit, _) = self.buffer.compute_edit_delta(start, start, &inserted_text);

            self.buffer.split_line(start.line, start.col);
            let new_line = start.line + 1;
            if !indent_str.is_empty() {
                self.buffer.insert_str(new_line, 0, &indent_str);
            }
            syntax_edits.push(ins_edit);

            operations.push(crate::history::EditOperation::Insert {
                pos: start,
                text: inserted_text,
            });

            let lines_slice: Vec<&str> = vec!["", &indent_str];
            let my_new_pos = Position::new(new_line, indent_spaces);

            for caret in &mut processed_carets {
                *caret = crate::cursor::shift_position_after_edit(*caret, start, end, &lines_slice);
            }

            processed_carets.push(my_new_pos);
        }

        let new_cursors: Vec<Selection> =
            processed_carets.into_iter().map(Selection::point).collect();

        self.cursors = MultiCursor::from_selections(new_cursors);

        self.history
            .push_transaction(crate::history::EditorTransaction::new(
                operations,
                before_all,
                self.cursors.all().to_vec(),
            ));

        self.apply_syntax_edits_and_reparse(&syntax_edits);
    }

    /// Inserts text at all cursor positions atomically in descending document order.
    pub fn insert_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }

        self.cursors.normalize();
        let before_all = self.cursors.all().to_vec();
        let descending = self.cursors.selections_descending();

        let mut operations = Vec::with_capacity(descending.len());
        let mut syntax_edits = Vec::with_capacity(descending.len() * 2);
        let mut processed_carets: Vec<Position> = Vec::with_capacity(descending.len());

        let text_lines: Vec<&str> = text.split('\n').collect();

        for sel in descending {
            let (start, end) = sel.ordered_range();
            if start != end {
                let (del_edit, _) = self.buffer.compute_edit_delta(start, end, "");
                let deleted = self
                    .buffer
                    .delete_range(start.line, start.col, end.line, end.col);
                syntax_edits.push(del_edit);
                operations.push(crate::history::EditOperation::Delete {
                    start,
                    end,
                    text: deleted,
                });
            }

            let (ins_edit, _) = self.buffer.compute_edit_delta(start, start, text);
            self.buffer.insert_str(start.line, start.col, text);
            syntax_edits.push(ins_edit);
            operations.push(crate::history::EditOperation::Insert {
                pos: start,
                text: text.to_string(),
            });

            let my_new_pos = if text_lines.len() == 1 {
                Position::new(start.line, start.col + text_lines[0].chars().count())
            } else {
                Position::new(
                    start.line + text_lines.len() - 1,
                    text_lines.last().map_or(0, |l| l.chars().count()),
                )
            };

            for caret in &mut processed_carets {
                *caret = crate::cursor::shift_position_after_edit(*caret, start, end, &text_lines);
            }

            processed_carets.push(my_new_pos);
        }

        let new_cursors: Vec<Selection> =
            processed_carets.into_iter().map(Selection::point).collect();

        self.cursors = MultiCursor::from_selections(new_cursors);

        self.history
            .push_transaction(crate::history::EditorTransaction::new(
                operations,
                before_all,
                self.cursors.all().to_vec(),
            ));

        self.apply_syntax_edits_and_reparse(&syntax_edits);
    }

    /// Performs backspace deletion at all active cursors atomically in descending document order.
    /// When `auto_closing_pairs_enabled()` is active and a cursor sits directly inside an empty
    /// matching `LanguageConfig::auto_closing_pairs` pair (e.g. `(|)`), deletes both delimiters.
    pub fn delete_backwards(&mut self) {
        self.cursors.normalize();
        let before_all = self.cursors.all().to_vec();
        let descending = self.cursors.selections_descending();

        let mut operations = Vec::with_capacity(descending.len());
        let mut syntax_edits = Vec::with_capacity(descending.len());
        let mut processed_carets: Vec<Position> = Vec::with_capacity(descending.len());

        for sel in descending {
            let (start, end) = sel.ordered_range();
            if start != end {
                let (del_edit, _) = self.buffer.compute_edit_delta(start, end, "");
                let deleted = self
                    .buffer
                    .delete_range(start.line, start.col, end.line, end.col);
                syntax_edits.push(del_edit);
                operations.push(crate::history::EditOperation::Delete {
                    start,
                    end,
                    text: deleted,
                });

                for caret in &mut processed_carets {
                    *caret = crate::cursor::shift_position_after_edit(*caret, start, end, &[""]);
                }

                processed_carets.push(start);
            } else if start.col > 0 {
                let del_start = Position::new(start.line, start.col - 1);
                let auto_delete_pair = self.auto_closing_pairs_enabled
                    && match (
                        self.char_before_position(start),
                        self.char_at_position(start),
                    ) {
                        (Some(o), Some(c)) => self
                            .language_config
                            .auto_closing_pairs
                            .iter()
                            .any(|&(po, pc)| po == o && pc == c),
                        _ => false,
                    };
                let del_end = if auto_delete_pair {
                    Position::new(start.line, start.col + 1)
                } else {
                    start
                };
                let (del_edit, _) = self.buffer.compute_edit_delta(del_start, del_end, "");
                let deleted = self.buffer.delete_range(
                    del_start.line,
                    del_start.col,
                    del_end.line,
                    del_end.col,
                );
                syntax_edits.push(del_edit);
                operations.push(crate::history::EditOperation::Delete {
                    start: del_start,
                    end: del_end,
                    text: deleted,
                });

                for caret in &mut processed_carets {
                    *caret = crate::cursor::shift_position_after_edit(
                        *caret,
                        del_start,
                        del_end,
                        &[""],
                    );
                }

                processed_carets.push(del_start);
            } else if start.line > 0 {
                let prev_line = start.line - 1;
                let prev_len = self.buffer.line_len(prev_line);
                let del_start = Position::new(prev_line, prev_len);
                let del_end = Position::new(start.line, 0);
                let (del_edit, _) = self.buffer.compute_edit_delta(del_start, del_end, "");

                self.buffer.join_line_with_next(prev_line);
                syntax_edits.push(del_edit);
                operations.push(crate::history::EditOperation::Delete {
                    start: del_start,
                    end: del_end,
                    text: "\n".to_string(),
                });

                for caret in &mut processed_carets {
                    *caret = crate::cursor::shift_position_after_edit(
                        *caret,
                        del_start,
                        del_end,
                        &[""],
                    );
                }

                processed_carets.push(del_start);
            } else {
                processed_carets.push(start);
            }
        }

        let new_cursors: Vec<Selection> =
            processed_carets.into_iter().map(Selection::point).collect();

        self.cursors = MultiCursor::from_selections(new_cursors);

        if !operations.is_empty() {
            self.history
                .push_transaction(crate::history::EditorTransaction::new(
                    operations,
                    before_all,
                    self.cursors.all().to_vec(),
                ));
            self.apply_syntax_edits_and_reparse(&syntax_edits);
        }
    }

    /// Performs forward Delete key deletion at all active cursors atomically.
    pub fn delete_forward(&mut self) {
        self.cursors.normalize();
        let before_all = self.cursors.all().to_vec();
        let descending = self.cursors.selections_descending();

        let mut operations = Vec::with_capacity(descending.len());
        let mut syntax_edits = Vec::with_capacity(descending.len());
        let mut processed_carets: Vec<Position> = Vec::with_capacity(descending.len());

        for sel in descending {
            let (start, end) = sel.ordered_range();
            if start != end {
                let (del_edit, _) = self.buffer.compute_edit_delta(start, end, "");
                let deleted = self
                    .buffer
                    .delete_range(start.line, start.col, end.line, end.col);
                syntax_edits.push(del_edit);
                operations.push(crate::history::EditOperation::Delete {
                    start,
                    end,
                    text: deleted,
                });
                for caret in &mut processed_carets {
                    *caret = crate::cursor::shift_position_after_edit(*caret, start, end, &[""]);
                }
                processed_carets.push(start);
            } else {
                let line_len = self.buffer.line_len(start.line);
                if start.col < line_len {
                    let del_end = Position::new(start.line, start.col + 1);
                    let (del_edit, _) = self.buffer.compute_edit_delta(start, del_end, "");
                    let deleted =
                        self.buffer
                            .delete_range(start.line, start.col, del_end.line, del_end.col);
                    syntax_edits.push(del_edit);
                    operations.push(crate::history::EditOperation::Delete {
                        start,
                        end: del_end,
                        text: deleted,
                    });
                    for caret in &mut processed_carets {
                        *caret = crate::cursor::shift_position_after_edit(
                            *caret,
                            start,
                            del_end,
                            &[""],
                        );
                    }
                    processed_carets.push(start);
                } else if start.line + 1 < self.buffer.line_count() {
                    let del_end = Position::new(start.line + 1, 0);
                    let (del_edit, _) = self.buffer.compute_edit_delta(start, del_end, "");
                    self.buffer.join_line_with_next(start.line);
                    syntax_edits.push(del_edit);
                    operations.push(crate::history::EditOperation::Delete {
                        start,
                        end: del_end,
                        text: "\n".to_string(),
                    });
                    for caret in &mut processed_carets {
                        *caret = crate::cursor::shift_position_after_edit(
                            *caret,
                            start,
                            del_end,
                            &[""],
                        );
                    }
                    processed_carets.push(start);
                } else {
                    processed_carets.push(start);
                }
            }
        }

        let new_cursors: Vec<Selection> =
            processed_carets.into_iter().map(Selection::point).collect();
        self.cursors = MultiCursor::from_selections(new_cursors);

        if !operations.is_empty() {
            self.history
                .push_transaction(crate::history::EditorTransaction::new(
                    operations,
                    before_all,
                    self.cursors.all().to_vec(),
                ));
            self.apply_syntax_edits_and_reparse(&syntax_edits);
        }
    }

    /// Replaces an arbitrary `[start, end)` range with `replacement` as a single undoable
    /// transaction and drives an incremental Tree-Sitter / line-state update.
    /// Returns the resulting end `Position` of `replacement`.
    pub fn replace_range(
        &mut self,
        start: Position,
        end: Position,
        replacement: &str,
    ) -> Position {
        let (s, e) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        let before_all = self.cursors.all().to_vec();
        let mut operations = Vec::with_capacity(2);
        let mut syntax_edits = Vec::with_capacity(2);

        if s != e {
            let (del_edit, _) = self.buffer.compute_edit_delta(s, e, "");
            let deleted = self.buffer.delete_range(s.line, s.col, e.line, e.col);
            syntax_edits.push(del_edit);
            operations.push(crate::history::EditOperation::Delete {
                start: s,
                end: e,
                text: deleted,
            });
        }

        let new_end = if !replacement.is_empty() {
            let (ins_edit, end_pos) = self.buffer.compute_edit_delta(s, s, replacement);
            self.buffer.insert_str(s.line, s.col, replacement);
            syntax_edits.push(ins_edit);
            operations.push(crate::history::EditOperation::Insert {
                pos: s,
                text: replacement.to_string(),
            });
            end_pos
        } else {
            s
        };

        self.cursors.set_single(new_end);
        if !operations.is_empty() {
            self.history
                .push_transaction(crate::history::EditorTransaction::new(
                    operations,
                    before_all,
                    self.cursors.all().to_vec(),
                ));
            self.apply_syntax_edits_and_reparse(&syntax_edits);
        }
        new_end
    }

    /// Atomically replaces multiple disjoint `(start, end, replacement)` ranges in descending
    /// document order as a single undo transaction and a single incremental AST reparse.
    pub fn replace_ranges_atomic(&mut self, mut replacements: Vec<(Position, Position, String)>) {
        if replacements.is_empty() {
            return;
        }
        // Normalize and sort descending so earlier offsets remain valid as later ones change.
        for item in &mut replacements {
            if item.0 > item.1 {
                std::mem::swap(&mut item.0, &mut item.1);
            }
        }
        replacements.sort_by_key(|item| std::cmp::Reverse(item.0));

        let before_all = self.cursors.all().to_vec();
        let mut operations = Vec::with_capacity(replacements.len() * 2);
        let mut syntax_edits = Vec::with_capacity(replacements.len() * 2);
        let mut last_pos = Position::ZERO;

        for (s, e, repl) in replacements {
            if s != e {
                let (del_edit, _) = self.buffer.compute_edit_delta(s, e, "");
                let deleted = self.buffer.delete_range(s.line, s.col, e.line, e.col);
                syntax_edits.push(del_edit);
                operations.push(crate::history::EditOperation::Delete {
                    start: s,
                    end: e,
                    text: deleted,
                });
            }
            if !repl.is_empty() {
                let (ins_edit, end_pos) = self.buffer.compute_edit_delta(s, s, &repl);
                self.buffer.insert_str(s.line, s.col, &repl);
                syntax_edits.push(ins_edit);
                operations.push(crate::history::EditOperation::Insert { pos: s, text: repl });
                last_pos = end_pos;
            } else {
                last_pos = s;
            }
        }

        self.cursors.set_single(last_pos);
        if !operations.is_empty() {
            self.history
                .push_transaction(crate::history::EditorTransaction::new(
                    operations,
                    before_all,
                    self.cursors.all().to_vec(),
                ));
            self.apply_syntax_edits_and_reparse(&syntax_edits);
        }
    }

    /// Undoes the last recorded transaction with incremental syntax synchronization.
    pub fn undo(&mut self) {
        if let Some((restored, edits)) = self.history.undo_with_deltas(&mut self.buffer) {
            self.cursors = MultiCursor::from_selections(restored);
            if !edits.is_empty() {
                self.apply_syntax_edits_and_reparse(&edits);
            }
            self.ensure_cursor_visible();
        }
    }

    /// Redoes the last undone transaction with incremental syntax synchronization.
    pub fn redo(&mut self) {
        if let Some((restored, edits)) = self.history.redo_with_deltas(&mut self.buffer) {
            self.cursors = MultiCursor::from_selections(restored);
            if !edits.is_empty() {
                self.apply_syntax_edits_and_reparse(&edits);
            }
            self.ensure_cursor_visible();
        }
    }
}
