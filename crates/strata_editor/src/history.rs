//! Transactional Undo/Redo engine with timestamp-based typing coalescing.

use crate::buffer::LineBuffer;
use crate::cursor::{Position, Selection};

/// An atomic text modification action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditOperation {
    Insert {
        pos: Position,
        text: String,
    },
    Delete {
        start: Position,
        end: Position,
        text: String,
    },
    /// Pure cursor/selection navigation step (no buffer mutation).
    SelectionChange,
}

/// A transactional unit of work containing one or more atomic operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorTransaction {
    pub operations: Vec<EditOperation>,
    pub before_cursors: Vec<Selection>,
    pub after_cursors: Vec<Selection>,
    pub timestamp_ms: u64,
}

impl EditorTransaction {
    pub fn new(
        operations: Vec<EditOperation>,
        before_cursors: Vec<Selection>,
        after_cursors: Vec<Selection>,
    ) -> Self {
        let timestamp_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);

        Self {
            operations,
            before_cursors,
            after_cursors,
            timestamp_ms,
        }
    }
}

/// Manages undo and redo history with automatic typing burst coalescing.
#[derive(Debug, Clone)]
pub struct HistoryStack {
    undo_stack: Vec<EditorTransaction>,
    redo_stack: Vec<EditorTransaction>,
    max_depth: usize,
}

impl Default for HistoryStack {
    fn default() -> Self {
        Self::new(1000)
    }
}

impl HistoryStack {
    pub fn new(max_depth: usize) -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_depth,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Records an insertion with automatic coalescing if typed within 400ms at adjacent position.
    pub fn record_insert(
        &mut self,
        pos: Position,
        text: &str,
        before_cursors: Vec<Selection>,
        after_cursors: Vec<Selection>,
    ) {
        self.redo_stack.clear();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);

        // Attempt coalescing with previous insertion
        if let Some(last) = self.undo_stack.last_mut() {
            if now_ms.saturating_sub(last.timestamp_ms) < 400 && last.operations.len() == 1 {
                if let EditOperation::Insert {
                    text: ref mut prev_text,
                    ..
                } = last.operations[0]
                {
                    if !prev_text.contains('\n') && !text.contains('\n') {
                        prev_text.push_str(text);
                        last.after_cursors = after_cursors;
                        last.timestamp_ms = now_ms;
                        return;
                    }
                }
            }
        }

        let tx = EditorTransaction {
            operations: vec![EditOperation::Insert {
                pos,
                text: text.to_string(),
            }],
            before_cursors,
            after_cursors,
            timestamp_ms: now_ms,
        };

        self.push_transaction(tx);
    }

    /// Records a pure cursor/selection change. Consecutive continuous navigation steps made
    /// within 500ms are coalesced into one undoable step.
    pub fn record_selection_change(
        &mut self,
        before_cursors: Vec<Selection>,
        after_cursors: Vec<Selection>,
    ) {
        if before_cursors == after_cursors {
            return;
        }
        self.redo_stack.clear();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);

        if let Some(last) = self.undo_stack.last_mut() {
            let pure_nav = last.operations.len() == 1
                && matches!(last.operations[0], EditOperation::SelectionChange);
            if pure_nav
                && now_ms.saturating_sub(last.timestamp_ms) < 500
                && last.after_cursors == before_cursors
            {
                last.after_cursors = after_cursors;
                last.timestamp_ms = now_ms;
                if last.before_cursors == last.after_cursors {
                    self.undo_stack.pop();
                }
                return;
            }
        }

        self.push_transaction(EditorTransaction {
            operations: vec![EditOperation::SelectionChange],
            before_cursors,
            after_cursors,
            timestamp_ms: now_ms,
        });
    }

    /// Records a deletion operation.
    pub fn record_delete(
        &mut self,
        start: Position,
        end: Position,
        text: &str,
        before_cursors: Vec<Selection>,
        after_cursors: Vec<Selection>,
    ) {
        self.redo_stack.clear();
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);

        let tx = EditorTransaction {
            operations: vec![EditOperation::Delete {
                start,
                end,
                text: text.to_string(),
            }],
            before_cursors,
            after_cursors,
            timestamp_ms: now_ms,
        };

        self.push_transaction(tx);
    }

    /// Pushes a transaction onto the undo stack, respecting max depth limit.
    pub fn push_transaction(&mut self, tx: EditorTransaction) {
        if self.undo_stack.len() >= self.max_depth {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(tx);
    }

    /// Rolls back the most recent transaction, reversing buffer changes and restoring cursors.
    pub fn undo(&mut self, buffer: &mut LineBuffer) -> Option<Vec<Selection>> {
        self.undo_with_deltas(buffer).map(|(cursors, _)| cursors)
    }

    /// Rolls back the most recent transaction and returns both the restored cursors and
    /// the ordered pure-Rust [`crate::language::TextEditDelta`] records applied to `buffer`.
    pub fn undo_with_deltas(
        &mut self,
        buffer: &mut LineBuffer,
    ) -> Option<(Vec<Selection>, Vec<crate::language::TextEditDelta>)> {
        let tx = self.undo_stack.pop()?;
        let mut edits = Vec::with_capacity(tx.operations.len());

        // Apply operations in reverse order
        for op in tx.operations.iter().rev() {
            match op {
                EditOperation::Insert { pos, text } => {
                    let lines: Vec<&str> = text.split('\n').collect();
                    let end_line = pos.line + lines.len() - 1;
                    let end_col = if lines.len() == 1 {
                        pos.col + lines[0].chars().count()
                    } else {
                        lines[lines.len() - 1].chars().count()
                    };
                    let end = Position::new(end_line, end_col);
                    let (edit, _) = buffer.compute_edit_delta(*pos, end, "");
                    buffer.delete_range(pos.line, pos.col, end_line, end_col);
                    edits.push(edit);
                }
                EditOperation::Delete { start, text, .. } => {
                    let (edit, _) = buffer.compute_edit_delta(*start, *start, text);
                    buffer.insert_str(start.line, start.col, text);
                    edits.push(edit);
                }
                EditOperation::SelectionChange => {}
            }
        }

        let restore_cursors = tx.before_cursors.clone();
        self.redo_stack.push(tx);
        Some((restore_cursors, edits))
    }

    /// Rolls back the most recent transaction and returns both the restored cursors and
    /// the ordered `tree_sitter::InputEdit` records applied to `buffer`.
    #[cfg(feature = "builtin-syntax")]
    pub fn undo_with_edits(
        &mut self,
        buffer: &mut LineBuffer,
    ) -> Option<(Vec<Selection>, Vec<tree_sitter::InputEdit>)> {
        self.undo_with_deltas(buffer)
            .map(|(sels, deltas)| (sels, deltas.iter().map(Into::into).collect()))
    }

    /// Replays the most recently undone transaction.
    pub fn redo(&mut self, buffer: &mut LineBuffer) -> Option<Vec<Selection>> {
        self.redo_with_deltas(buffer).map(|(cursors, _)| cursors)
    }

    /// Replays the most recently undone transaction and returns both the restored cursors
    /// and the ordered pure-Rust [`crate::language::TextEditDelta`] records applied to `buffer`.
    pub fn redo_with_deltas(
        &mut self,
        buffer: &mut LineBuffer,
    ) -> Option<(Vec<Selection>, Vec<crate::language::TextEditDelta>)> {
        let tx = self.redo_stack.pop()?;
        let mut edits = Vec::with_capacity(tx.operations.len());

        for op in &tx.operations {
            match op {
                EditOperation::Insert { pos, text } => {
                    let (edit, _) = buffer.compute_edit_delta(*pos, *pos, text);
                    buffer.insert_str(pos.line, pos.col, text);
                    edits.push(edit);
                }
                EditOperation::Delete { start, end, .. } => {
                    let (edit, _) = buffer.compute_edit_delta(*start, *end, "");
                    buffer.delete_range(start.line, start.col, end.line, end.col);
                    edits.push(edit);
                }
                EditOperation::SelectionChange => {}
            }
        }

        let restore_cursors = tx.after_cursors.clone();
        self.undo_stack.push(tx);
        Some((restore_cursors, edits))
    }

    /// Replays the most recently undone transaction and returns both the restored cursors
    /// and the ordered `tree_sitter::InputEdit` records applied to `buffer`.
    #[cfg(feature = "builtin-syntax")]
    pub fn redo_with_edits(
        &mut self,
        buffer: &mut LineBuffer,
    ) -> Option<(Vec<Selection>, Vec<tree_sitter::InputEdit>)> {
        self.redo_with_deltas(buffer)
            .map(|(sels, deltas)| (sels, deltas.iter().map(Into::into).collect()))
    }
}

#[cfg(test)]
mod selection_history_tests {
    use super::*;

    fn sel(l: usize, c: usize) -> Vec<Selection> {
        vec![Selection::point(Position::new(l, c))]
    }

    #[test]
    fn navigation_coalesces_and_undoes_cursor_only() {
        let mut buf = LineBuffer::from_str("hello\nworld");
        let mut h = HistoryStack::default();
        h.record_selection_change(sel(0, 0), sel(0, 1));
        h.record_selection_change(sel(0, 1), sel(0, 2));
        h.record_selection_change(sel(0, 2), sel(0, 3));
        assert!(h.can_undo());
        let (restored, deltas) = h.undo_with_deltas(&mut buf).unwrap();
        assert_eq!(restored, sel(0, 0));
        assert!(deltas.is_empty());
        assert!(!h.can_undo());
        let (restored, deltas) = h.redo_with_deltas(&mut buf).unwrap();
        assert_eq!(restored, sel(0, 3));
        assert!(deltas.is_empty());
        assert_eq!(buf.line(0).map(|l| l.to_string()), Some("hello".to_string()));
    }

    #[test]
    fn identical_selection_is_not_recorded() {
        let mut h = HistoryStack::default();
        h.record_selection_change(sel(0, 1), sel(0, 1));
        assert!(!h.can_undo());
    }
}
