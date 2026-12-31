//! Plugin-isolated decorations, LSP text edits, completions, code actions, and auto-intelligence triggers.

use super::{is_word_char, CodeEditor, EditorIntelligenceRequest};
use crate::cursor::Position;
use crate::decorations::DecorationStore;
use crate::language::{CodeAction, TextEdit, TextEditDelta};

impl CodeEditor {
    /// Accesses the plugin-isolated [`DecorationStore`] (gutter markers, breakpoints, colors,
    /// inlay hints, sticky scroll, completion & hover popups).
    pub fn decorations(&self) -> &DecorationStore {
        &self.decorations
    }

    /// Mutably accesses the plugin-isolated [`DecorationStore`].
    pub fn decorations_mut(&mut self) -> &mut DecorationStore {
        &mut self.decorations
    }

    /// Drains accumulated pure-Rust [`TextEditDelta`] records emitted since the last call
    /// (for incremental LSP `textDocument/didChange` and live Git diff listeners).
    pub fn take_edit_deltas(&mut self) -> Vec<TextEditDelta> {
        std::mem::take(&mut self.pending_edit_deltas)
    }

    /// Drains pending intelligence requests queued by keybindings (`Ctrl+Space`, `F12`, `Ctrl+.`,
    /// `Ctrl+Shift+Space`, `Shift+Alt+F`) or trigger characters.
    pub fn take_intelligence_requests(&mut self) -> Vec<EditorIntelligenceRequest> {
        std::mem::take(&mut self.pending_intelligence_requests)
    }

    /// Queues an explicit [`EditorIntelligenceRequest`] for the host widget or LSP bridge.
    pub fn push_intelligence_request(&mut self, req: EditorIntelligenceRequest) {
        self.pending_intelligence_requests.push(req);
    }

    /// Applies a batch of LSP [`TextEdit`]s atomically as a single undoable transaction,
    /// returning `true` if any edit was applied.
    pub fn apply_text_edits(&mut self, edits: &[TextEdit]) -> bool {
        if self.read_only || edits.is_empty() {
            return false;
        }
        let max_line = self.buffer.line_count().saturating_sub(1);
        let mapped: Vec<(Position, Position, String)> = edits
            .iter()
            .map(|e| {
                let s_line = e.start.line.min(max_line);
                let e_line = e.end.line.min(max_line);
                let s_col = e.start.col.min(self.buffer.line_len(s_line));
                let e_col = e.end.col.min(self.buffer.line_len(e_line));
                (
                    Position::new(s_line, s_col),
                    Position::new(e_line, e_col),
                    e.new_text.clone(),
                )
            })
            .collect();
        self.replace_ranges_atomic(mapped);
        self.ensure_cursor_visible();
        true
    }

    /// Accepts the currently highlighted item in the IntelliSense completion popup, honoring
    /// LSP `textEdit` + `additionalTextEdits` when present or replacing the identifier prefix
    /// immediately before the primary cursor. Returns the accepted label.
    pub fn accept_completion(&mut self) -> Option<String> {
        if self.read_only || !self.decorations.completion.visible {
            return None;
        }
        let item = self.decorations.completion.active_item()?.clone();
        let active_edits = self.decorations.completion.active_edits().cloned();
        self.decorations.completion.close();

        if let Some((Some(primary_edit), additional)) = active_edits {
            let mut all_edits = Vec::with_capacity(1 + additional.len());
            all_edits.push(primary_edit);
            all_edits.extend(additional);
            self.apply_text_edits(&all_edits);
            return Some(item.label);
        }

        let focus = self.cursors.primary().focus;
        let line_str = self.buffer.line(focus.line).unwrap_or("");
        let chars: Vec<char> = line_str.chars().collect();
        let mut prefix_start = focus.col.min(chars.len());
        while prefix_start > 0 && is_word_char(chars[prefix_start - 1]) {
            prefix_start -= 1;
        }
        let replace_start = Position::new(focus.line, prefix_start);
        let insert_text = if item.insert_text.is_empty() {
            item.label.clone()
        } else {
            item.insert_text.clone()
        };
        if let Some((None, additional)) = active_edits {
            if !additional.is_empty() {
                let mut all_edits = Vec::with_capacity(1 + additional.len());
                all_edits.push(TextEdit {
                    start: replace_start,
                    end: focus,
                    new_text: insert_text,
                });
                all_edits.extend(additional);
                self.apply_text_edits(&all_edits);
                return Some(item.label);
            }
        }
        self.replace_range(replace_start, focus, &insert_text);
        self.ensure_cursor_visible();
        Some(item.label)
    }

    /// Accepts the currently highlighted [`CodeAction`] in the `Ctrl+.` popup, applying its
    /// [`TextEdit`]s atomically and returning the accepted action.
    pub fn accept_code_action(&mut self) -> Option<CodeAction> {
        if !self.decorations.code_actions.visible {
            return None;
        }
        let action = self.decorations.code_actions.active_action()?.clone();
        self.decorations.code_actions.close();
        if !action.edits.is_empty() && !self.read_only {
            self.apply_text_edits(&action.edits);
        }
        Some(action)
    }

    /// Queues VS Code / Monaco-style automatic IntelliSense requests (completions &
    /// signature help) after typing or backspacing.
    pub(super) fn queue_auto_intelligence_after_edit(&mut self, typed_char: Option<char>) {
        if self.read_only {
            return;
        }
        let pos = self.cursors.primary().focus;
        let line_prefix: String = self
            .buffer
            .line(pos.line)
            .map(|l| l.chars().take(pos.col).collect())
            .unwrap_or_default();

        if matches!(typed_char, Some('(' | ',')) {
            self.decorations.completion.close();
            self.pending_intelligence_requests
                .push(EditorIntelligenceRequest::SignatureHelp { pos });
            return;
        }
        if typed_char == Some(')') {
            self.decorations.signature_help.hide();
            self.decorations.completion.close();
            return;
        }
        if (typed_char.is_some() || self.decorations.completion.visible)
            && line_prefix.ends_with("->")
        {
            self.pending_intelligence_requests
                .push(EditorIntelligenceRequest::Completion {
                    pos,
                    trigger: Some("->".to_string()),
                });
            return;
        }
        if (typed_char.is_some() || self.decorations.completion.visible)
            && line_prefix.ends_with("::")
        {
            self.pending_intelligence_requests
                .push(EditorIntelligenceRequest::Completion {
                    pos,
                    trigger: Some("::".to_string()),
                });
            return;
        }
        if let Some(ch @ ('.' | '<' | '/' | '@')) = typed_char {
            self.pending_intelligence_requests
                .push(EditorIntelligenceRequest::Completion {
                    pos,
                    trigger: Some(ch.to_string()),
                });
            return;
        }

        // Extract trailing identifier prefix before cursor (UTF-8 safe)
        let ident_start = line_prefix
            .char_indices()
            .rev()
            .find(|&(_, c)| !(c.is_ascii_alphanumeric() || c == '_'))
            .map_or(0, |(idx, c)| idx + c.len_utf8());
        let ident = &line_prefix[ident_start..];
        let valid_ident = !ident.is_empty()
            && ident
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');

        match typed_char {
            Some(ch) if ch.is_ascii_alphanumeric() || ch == '_' => {
                if valid_ident {
                    self.pending_intelligence_requests
                        .push(EditorIntelligenceRequest::Completion { pos, trigger: None });
                } else {
                    self.decorations.completion.close();
                }
            }
            None => {
                // Backspace / edit: only refresh an already-visible completion popup,
                // never open completions from scratch on Backspace.
                if self.decorations.completion.visible {
                    if valid_ident {
                        self.pending_intelligence_requests
                            .push(EditorIntelligenceRequest::Completion { pos, trigger: None });
                    } else {
                        self.decorations.completion.close();
                    }
                }
            }
            Some(_) => {
                self.decorations.completion.close();
            }
        }
    }
}
