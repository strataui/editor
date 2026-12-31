//! [`crate::language::SyntaxProvider`] trait adapter for [`SyntaxHighlighter`].

use crate::buffer::LineBuffer;
use crate::cursor::Position;
use crate::language::{FoldRange, SyntaxDiagnostic, SyntaxToken};

use super::highlighter::SyntaxHighlighter;

impl crate::language::SyntaxProvider for SyntaxHighlighter {
    fn language_id(&self) -> crate::language::LanguageId {
        self.language().to_language_id()
    }

    fn clone_box(&self) -> Box<dyn crate::language::SyntaxProvider> {
        Box::new(self.clone())
    }

    fn parse_full(&mut self, buffer: &LineBuffer) {
        self.parse_buffer(buffer);
    }

    fn apply_edit(&mut self, _buffer: &LineBuffer, edit: &crate::language::TextEditDelta) {
        let ts_edit: tree_sitter::InputEdit = edit.into();
        self.edit(&ts_edit);
    }

    fn reparse_range(&mut self, buffer: &LineBuffer, dirty_start: usize, dirty_end: usize) {
        self.reparse_incremental_buffer(buffer, dirty_start, dirty_end);
    }

    fn tokenize_line(&self, line_idx: usize, line_text: &str) -> Vec<SyntaxToken> {
        if let Ok(mut cache) = self.line_token_cache.try_borrow_mut() {
            if line_idx < cache.len() {
                if let Some(ref cached) = cache[line_idx] {
                    return cached.clone();
                }
                let tokens = self.highlight_line_ast(line_idx, line_text);
                cache[line_idx] = Some(tokens.clone());
                return tokens;
            }
        }
        self.highlight_line_ast(line_idx, line_text)
    }

    fn fold_ranges(&self, buffer: &LineBuffer) -> Vec<FoldRange> {
        self.compute_fold_ranges(buffer)
    }

    fn syntax_diagnostics(&self, buffer: &LineBuffer) -> Vec<SyntaxDiagnostic> {
        self.collect_syntax_diagnostics(buffer)
    }

    fn matching_bracket(&self, buffer: &LineBuffer, pos: Position) -> Option<(Position, Position)> {
        let mate = self.find_matching_bracket(buffer, pos)?;
        Some((pos, mate))
    }

    fn compute_auto_indent(&self, buffer: &LineBuffer, line_idx: usize, _tab_size: usize) -> usize {
        SyntaxHighlighter::compute_auto_indent(self, buffer, line_idx)
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}
