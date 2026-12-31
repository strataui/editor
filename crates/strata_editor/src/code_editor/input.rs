//! Clipboard operations, DOM input events, and keyboard shortcut dispatch.

use super::{CodeEditor, EditorIntelligenceRequest};
use crate::cursor::{MultiCursor, Position, Selection};
use strata_dom::Event;

impl CodeEditor {
    /// Copies the active selection(s) to Strata's unified clipboard and returns the copied string.
    /// When all cursors are collapsed, copies the primary cursor's full logical line (Monaco/VS Code parity).
    pub fn copy_selection(&self) -> Option<String> {
        let mut parts = Vec::new();
        for &sel in self.cursors.all() {
            if !sel.is_collapsed() {
                let payload = crate::clipboard::ClipboardBridge::from_selection(&self.buffer, sel);
                parts.push(payload.plain_text);
            }
        }
        let copied = if !parts.is_empty() {
            parts.join("\n")
        } else {
            let line = self.cursors.primary().focus.line;
            let text = self.buffer.line(line)?;
            format!("{text}\n")
        };
        strata_dom::clipboard::set_clipboard_text(&copied);
        Some(copied)
    }

    /// Cuts the active selection(s) (or primary logical line when collapsed) to Strata's unified clipboard.
    pub fn cut_selection(&mut self) -> Option<String> {
        if self.read_only {
            return None;
        }
        let copied = self.copy_selection()?;
        let has_selection = self.cursors.all().iter().any(|s| !s.is_collapsed());
        if has_selection {
            let edits: Vec<(Position, Position, String)> = self
                .cursors
                .all()
                .iter()
                .filter(|s| !s.is_collapsed())
                .map(|s| {
                    let (start, end) = s.ordered_range();
                    (start, end, String::new())
                })
                .collect();
            self.replace_ranges_atomic(edits);
        } else {
            let line = self.cursors.primary().focus.line;
            let line_count = self.buffer.line_count();
            let cur_len = self.buffer.line_len(line);
            if line + 1 < line_count {
                self.replace_range(Position::new(line, 0), Position::new(line + 1, 0), "");
            } else if line > 0 {
                let prev_len = self.buffer.line_len(line - 1);
                self.replace_range(
                    Position::new(line - 1, prev_len),
                    Position::new(line, cur_len),
                    "",
                );
            } else if cur_len > 0 {
                self.replace_range(Position::new(0, 0), Position::new(0, cur_len), "");
            }
        }
        Some(copied)
    }

    /// Pastes UTF-8 text (normalizing CRLF/CR line endings) at all active cursors.
    /// When multiple cursors are active and clipboard line count equals cursor count,
    /// spreads each clipboard line into its corresponding cursor (VS Code multi-cursor paste).
    pub fn paste_text(&mut self, text: &str) -> bool {
        if self.read_only || text.is_empty() {
            return false;
        }
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        if normalized.is_empty() {
            return false;
        }
        let cursor_count = self.cursors.count();
        if cursor_count > 1 {
            let lines: Vec<&str> = normalized.split('\n').collect();
            if lines.len() == cursor_count {
                self.cursors.normalize();
                let before_all = self.cursors.all().to_vec();
                let mut pairs: Vec<(Selection, &str)> = before_all
                    .iter()
                    .copied()
                    .zip(lines)
                    .collect();
                pairs.sort_by_key(|(sel, _)| std::cmp::Reverse(sel.ordered_range().0));

                let mut operations = Vec::with_capacity(pairs.len() * 2);
                let mut syntax_edits = Vec::with_capacity(pairs.len() * 2);
                let mut processed_carets: Vec<Position> = Vec::with_capacity(pairs.len());

                for (sel, line_text) in pairs {
                    let (start, end) = sel.ordered_range();
                    if start != end {
                        let (del_edit, _) = self.buffer.compute_edit_delta(start, end, "");
                        let deleted =
                            self.buffer
                                .delete_range(start.line, start.col, end.line, end.col);
                        syntax_edits.push(del_edit);
                        operations.push(crate::history::EditOperation::Delete {
                            start,
                            end,
                            text: deleted,
                        });
                    }
                    if !line_text.is_empty() {
                        let (ins_edit, _) = self.buffer.compute_edit_delta(start, start, line_text);
                        self.buffer.insert_str(start.line, start.col, line_text);
                        syntax_edits.push(ins_edit);
                        operations.push(crate::history::EditOperation::Insert {
                            pos: start,
                            text: line_text.to_string(),
                        });
                    }
                    let my_new_pos =
                        Position::new(start.line, start.col + line_text.chars().count());
                    for caret in &mut processed_carets {
                        *caret = crate::cursor::shift_position_after_edit(
                            *caret,
                            start,
                            end,
                            &[line_text],
                        );
                    }
                    processed_carets.push(my_new_pos);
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
                return true;
            }
        }
        self.insert_text(&normalized);
        true
    }

    /// Handles a W3C DOM `EventType::Input` event (e.g. atomic multi-character `ImeCommit`).
    pub fn handle_input_event(&mut self, e: &Event) -> bool {
        if self.read_only || matches!(e.key.as_str(), "Escape" | "Esc" | "\u{1b}") {
            return false;
        }
        let raw = if !e.value.is_empty() {
            e.value.as_str()
        } else if let Some(ref data) = e.data {
            data.as_str()
        } else {
            ""
        };
        let sanitized: String;
        let text = if raw
            .chars()
            .all(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
        {
            raw
        } else {
            sanitized = raw
                .chars()
                .filter(|&c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
                .collect();
            sanitized.as_str()
        };
        if text.is_empty() {
            return false;
        }
        if self.paste_text(text) {
            self.ensure_cursor_visible();
            if text.len() <= 32 {
                let single_ch = if text.chars().count() == 1 {
                    text.chars().next()
                } else {
                    None
                };
                self.queue_auto_intelligence_after_edit(single_ch);
            }
            true
        } else {
            false
        }
    }

    /// Handles a W3C-compatible Strata [`Event`] keydown with full VS Code / Monaco coding keybindings.
    /// Returns `true` if the event was handled and mutated editor state.
    pub fn handle_key_event(&mut self, e: &Event) -> bool {
        let before = self.cursors.all().to_vec();
        let rev = self.edit_revision();
        let handled = self.handle_key_event_inner(e);
        let is_history_key = (e.ctrl_key || e.meta_key)
            && matches!(e.key.as_str(), "z" | "Z" | "y" | "Y");
        if handled
            && !is_history_key
            && self.edit_revision() == rev
            && self.cursors.all() != before.as_slice()
        {
            let after = self.cursors.all().to_vec();
            self.history.record_selection_change(before, after);
        }
        handled
    }

    fn handle_key_event_inner(&mut self, e: &Event) -> bool {
        let cmd = e.ctrl_key || e.meta_key;
        let key = e.key.as_str();

        if cmd {
            return self.handle_cmd_key_event(e, key);
        }

        // Alt-chorded editing & multi-cursor keybindings (without Ctrl/Meta).
        if e.alt_key {
            return self.handle_alt_key_event(e, key);
        }

        if self.handle_popup_key_event(key) {
            return true;
        }

        self.handle_plain_key_event(e, key)
    }

    fn handle_cmd_key_event(&mut self, e: &Event, key: &str) -> bool {
        self.handle_cmd_edit_and_clipboard_key(e, key)
            .unwrap_or_else(|| self.handle_cmd_fold_nav_and_intel_key(e, key))
    }

    fn handle_cmd_edit_and_clipboard_key(&mut self, e: &Event, key: &str) -> Option<bool> {
        match key {
            "f" | "F" if !e.shift_key && !e.alt_key => {
                self.open_find();
                Some(true)
            }
            "h" | "H" if !e.shift_key && !e.alt_key => {
                self.open_replace();
                Some(true)
            }
            "a" | "A" if e.shift_key && !e.alt_key => {
                self.toggle_block_comment();
                Some(true)
            }
            "a" | "A" if !e.shift_key && !e.alt_key => {
                self.select_all();
                Some(true)
            }
            "c" | "C" if !e.shift_key && !e.alt_key => {
                let _ = self.copy_selection();
                Some(true)
            }
            "x" | "X" if !e.shift_key && !e.alt_key => {
                if !self.read_only {
                    let _ = self.cut_selection();
                    self.ensure_cursor_visible();
                }
                Some(true)
            }
            "v" | "V" if !e.shift_key && !e.alt_key => {
                if !self.read_only {
                    if let Some(clip) = strata_dom::clipboard::get_clipboard_text() {
                        if self.paste_text(&clip) {
                            self.ensure_cursor_visible();
                        }
                    }
                }
                Some(true)
            }
            "z" | "Z" if !e.alt_key => {
                if !self.read_only {
                    if e.shift_key {
                        self.redo();
                    } else {
                        self.undo();
                    }
                    self.ensure_cursor_visible();
                }
                Some(true)
            }
            "y" | "Y" if !e.shift_key && !e.alt_key => {
                if !self.read_only {
                    self.redo();
                    self.ensure_cursor_visible();
                }
                Some(true)
            }
            "/" | "?" => {
                self.toggle_line_comment();
                Some(true)
            }
            "7" | "&" if e.shift_key && !e.alt_key => {
                // Non-US keyboard layout alias for Toggle Line Comment (`Ctrl+Shift+7`).
                self.toggle_line_comment();
                Some(true)
            }
            "d" | "D" if !e.shift_key && !e.alt_key => {
                self.add_next_occurrence();
                Some(true)
            }
            "l" | "L" if e.shift_key && !e.alt_key => {
                self.select_all_occurrences();
                Some(true)
            }
            "F2" if !e.shift_key && !e.alt_key => {
                self.select_all_occurrences();
                Some(true)
            }
            "l" | "L" if !e.shift_key && !e.alt_key => {
                self.select_current_line_extend();
                Some(true)
            }
            "k" | "K" if e.shift_key && !e.alt_key => {
                self.delete_line();
                Some(true)
            }
            "Enter" if !e.alt_key => {
                if e.shift_key {
                    self.insert_line_above();
                } else {
                    self.insert_line_below();
                }
                Some(true)
            }
            "Backspace" if !e.alt_key => {
                self.delete_word_left();
                self.ensure_cursor_visible();
                Some(true)
            }
            "Delete" if !e.alt_key => {
                self.delete_word_right();
                self.ensure_cursor_visible();
                Some(true)
            }
            "\\" | "|" if e.shift_key && !e.alt_key => {
                self.goto_matching_bracket();
                Some(true)
            }
            _ => None,
        }
    }

    fn handle_cmd_fold_nav_and_intel_key(&mut self, e: &Event, key: &str) -> bool {
        match key {
            "[" | "{" if e.shift_key && !e.alt_key => {
                let line = self.cursors.primary().focus.line;
                self.toggle_fold_at(line);
                true
            }
            "]" | "}" if e.shift_key && !e.alt_key => {
                let line = self.cursors.primary().focus.line;
                if self.is_folded(line) {
                    self.toggle_fold(line);
                }
                true
            }
            "[" if !e.shift_key && !e.alt_key => {
                self.outdent_selection();
                true
            }
            "]" if !e.shift_key && !e.alt_key => {
                self.indent_selection();
                true
            }
            "ArrowUp" if e.alt_key && e.shift_key => {
                self.copy_line_up();
                true
            }
            "ArrowDown" if e.alt_key && e.shift_key => {
                self.copy_line_down();
                true
            }
            "ArrowUp" if e.alt_key && !e.shift_key => {
                self.add_cursor_above();
                true
            }
            "ArrowDown" if e.alt_key && !e.shift_key => {
                self.add_cursor_below();
                true
            }
            "ArrowLeft" if !e.alt_key => {
                self.decorations.completion.close();
                self.move_word_left(e.shift_key);
                self.ensure_cursor_visible();
                true
            }
            "ArrowRight" if !e.alt_key => {
                self.decorations.completion.close();
                self.move_word_right(e.shift_key);
                self.ensure_cursor_visible();
                true
            }
            "Home" if !e.alt_key => {
                self.decorations.completion.close();
                let anchor = if e.shift_key {
                    self.cursors.primary().anchor
                } else {
                    Position::ZERO
                };
                self.cursors.set_single(Position::ZERO);
                self.cursors.all_mut()[0] = Selection::range(anchor, Position::ZERO);
                self.ensure_cursor_visible();
                true
            }
            "End" if !e.alt_key => {
                self.decorations.completion.close();
                let last_line = self.buffer.line_count().saturating_sub(1);
                let end = Position::new(last_line, self.buffer.line_len(last_line));
                let anchor = if e.shift_key {
                    self.cursors.primary().anchor
                } else {
                    end
                };
                self.cursors.set_single(end);
                self.cursors.all_mut()[0] = Selection::range(anchor, end);
                self.ensure_cursor_visible();
                true
            }
            " " | "Space" if !e.shift_key && !e.alt_key => {
                let pos = self.cursors.primary().focus;
                self.pending_intelligence_requests
                    .push(EditorIntelligenceRequest::Completion { pos, trigger: None });
                true
            }
            " " | "Space" if e.shift_key && !e.alt_key => {
                let pos = self.cursors.primary().focus;
                self.pending_intelligence_requests
                    .push(EditorIntelligenceRequest::SignatureHelp { pos });
                true
            }
            "." if !e.shift_key && !e.alt_key => {
                let (start, end) = self.cursors.primary().ordered_range();
                self.pending_intelligence_requests
                    .push(EditorIntelligenceRequest::CodeActions { start, end });
                true
            }
            _ => false,
        }
    }

    fn handle_alt_key_event(&mut self, e: &Event, key: &str) -> bool {
        match key {
            "a" | "A" if e.shift_key => {
                self.toggle_block_comment();
                true
            }
            "f" | "F" if e.shift_key => {
                self.pending_intelligence_requests
                    .push(EditorIntelligenceRequest::FormatDocument);
                true
            }
            "i" | "I" if e.shift_key => {
                self.add_cursors_to_line_ends();
                true
            }
            "ArrowUp" if e.shift_key => {
                self.add_cursor_above();
                true
            }
            "ArrowDown" if e.shift_key => {
                self.add_cursor_below();
                true
            }
            "ArrowUp" if !e.shift_key => {
                self.move_line_up();
                true
            }
            "ArrowDown" if !e.shift_key => {
                self.move_line_down();
                true
            }
            "ArrowRight" if e.shift_key => {
                self.expand_selection();
                true
            }
            "ArrowLeft" if e.shift_key => {
                self.shrink_selection();
                true
            }
            _ => false,
        }
    }

    fn handle_popup_key_event(&mut self, key: &str) -> bool {
        if self.decorations.code_actions.visible {
            match key {
                "ArrowDown" => {
                    self.decorations.code_actions.select_next();
                    return true;
                }
                "ArrowUp" => {
                    self.decorations.code_actions.select_prev();
                    return true;
                }
                "Enter" => {
                    self.accept_code_action();
                    return true;
                }
                "Escape" | "Esc" | "\u{1b}" => {
                    self.decorations.code_actions.close();
                    return true;
                }
                _ => {}
            }
        }

        if self.decorations.completion.visible {
            match key {
                "ArrowDown" => {
                    self.decorations.completion.select_next();
                    return true;
                }
                "ArrowUp" => {
                    self.decorations.completion.select_prev();
                    return true;
                }
                "Enter" | "Tab" => {
                    self.accept_completion();
                    return true;
                }
                "Escape" | "Esc" | "\u{1b}" => {
                    self.decorations.completion.close();
                    return true;
                }
                _ => {}
            }
        }

        false
    }

    fn handle_plain_key_event(&mut self, e: &Event, key: &str) -> bool {
        match key {
            "F12" => {
                let pos = self.cursors.primary().focus;
                self.pending_intelligence_requests
                    .push(EditorIntelligenceRequest::Definition { pos });
                true
            }
            "Escape" | "Esc" | "\u{1b}" => {
                if self.search.is_open {
                    self.close_find();
                    return true;
                }
                if self.decorations.signature_help.visible {
                    self.decorations.signature_help.hide();
                    return true;
                }
                if self.decorations.hover.visible {
                    self.decorations.hover.hide();
                    return true;
                }
                if self.cursors.count() > 1 {
                    let p = self.cursors.primary().focus;
                    self.cursors.set_single(p);
                    return true;
                }
                false
            }
            "ArrowLeft" => {
                self.decorations.completion.close();
                self.move_left(e.shift_key);
                self.ensure_cursor_visible();
                true
            }
            "ArrowRight" => {
                self.decorations.completion.close();
                self.move_right(e.shift_key);
                self.ensure_cursor_visible();
                true
            }
            "ArrowUp" => {
                self.move_up(e.shift_key);
                self.ensure_cursor_visible();
                true
            }
            "ArrowDown" => {
                self.move_down(e.shift_key);
                self.ensure_cursor_visible();
                true
            }
            "Home" => {
                self.decorations.completion.close();
                self.move_to_line_start_smart(e.shift_key);
                self.ensure_cursor_visible();
                true
            }
            "End" => {
                self.decorations.completion.close();
                self.move_to_line_end(e.shift_key);
                self.ensure_cursor_visible();
                true
            }
            "PageUp" => {
                self.decorations.completion.close();
                self.page_up(e.shift_key);
                true
            }
            "PageDown" => {
                self.decorations.completion.close();
                self.page_down(e.shift_key);
                true
            }
            "Enter" => {
                if !self.read_only {
                    self.insert_newline();
                    self.ensure_cursor_visible();
                }
                true
            }
            "Backspace" => {
                if !self.read_only {
                    self.delete_backwards();
                    self.ensure_cursor_visible();
                    self.queue_auto_intelligence_after_edit(None);
                }
                true
            }
            "Delete" => {
                if !self.read_only {
                    self.delete_forward();
                    self.ensure_cursor_visible();
                }
                true
            }
            "Tab" => {
                if !self.read_only {
                    if e.shift_key {
                        self.outdent_selection();
                    } else {
                        self.indent_selection();
                    }
                }
                true
            }
            other if !e.alt_key && other.chars().count() == 1 => {
                if let Some(ch) = other.chars().next() {
                    if !ch.is_control() {
                        if !self.read_only {
                            self.insert_char(ch);
                            self.ensure_cursor_visible();
                            self.queue_auto_intelligence_after_edit(Some(ch));
                        }
                        return true;
                    }
                }
                false
            }
            _ => false,
        }
    }
}
