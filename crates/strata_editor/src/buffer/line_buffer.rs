//! Indexed line buffer facade backed by [`TextRope`].

use super::encoding::{
    byte_col_to_char_col, byte_col_to_utf16, char_col_to_byte_col, char_col_to_utf16,
    utf16_to_byte_col, utf16_to_char_col,
};
use super::text_rope::TextRope;

/// Fast, indexed line-based text buffer backed by a balanced B-Tree Rope.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LineBuffer {
    rope: TextRope,
}

impl LineBuffer {
    /// Creates an empty buffer containing a single empty line.
    pub fn new() -> Self {
        Self {
            rope: TextRope::new(),
        }
    }

    /// Constructs a LineBuffer by splitting an input string along linebreaks (`\n` or `\r\n`).
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Self {
        Self {
            rope: TextRope::from_str(text),
        }
    }

    /// Accesses the underlying balanced B-Tree TextRope.
    pub fn rope(&self) -> &TextRope {
        &self.rope
    }

    /// Accesses the underlying balanced B-Tree TextRope mutably.
    pub fn rope_mut(&mut self) -> &mut TextRope {
        &mut self.rope
    }

    /// Total number of lines in the buffer.
    pub fn line_count(&self) -> usize {
        self.rope.line_count()
    }

    /// Total number of characters in the buffer.
    pub fn total_char_count(&self) -> usize {
        self.rope.total_char_count()
    }

    /// Total number of bytes in the buffer (excluding `\n` separators).
    pub fn total_byte_count(&self) -> usize {
        self.rope.total_byte_count()
    }

    /// Total UTF-8 byte length of the serialized `\n`-joined document.
    pub fn total_text_byte_len(&self) -> usize {
        self.rope.total_text_byte_len()
    }

    /// Computes the exact byte offset of `pos` in the `\n`-joined document in O(log N).
    pub fn position_to_byte(&self, pos: crate::cursor::Position) -> usize {
        self.rope.position_to_byte(pos.line, pos.col)
    }

    /// Computes a pure-Rust [`crate::language::TextPoint`] (row, byte column) for `pos`.
    pub fn position_to_text_point(&self, pos: crate::cursor::Position) -> crate::language::TextPoint {
        self.rope.position_to_text_point(pos.line, pos.col)
    }

    /// Computes the Tree-Sitter `Point` (byte column) for `pos`.
    #[cfg(feature = "builtin-syntax")]
    pub fn position_to_point(&self, pos: crate::cursor::Position) -> tree_sitter::Point {
        self.rope.position_to_point(pos.line, pos.col)
    }

    /// Converts a byte offset in the `\n`-joined document into a character `Position` in O(log N).
    pub fn byte_to_position(&self, byte_offset: usize) -> crate::cursor::Position {
        let (line, col) = self.rope.byte_to_position(byte_offset);
        crate::cursor::Position::new(line, col)
    }

    /// Computes a pure-Rust [`crate::language::TextEditDelta`] describing replacing `[start..old_end)`
    /// with `inserted_text` **before** applying the mutation to the buffer.
    pub fn compute_edit_delta(
        &self,
        start: crate::cursor::Position,
        old_end: crate::cursor::Position,
        inserted_text: &str,
    ) -> (crate::language::TextEditDelta, crate::cursor::Position) {
        self.rope.compute_edit_delta(start, old_end, inserted_text)
    }

    /// Computes an exact [`tree_sitter::InputEdit`] describing replacing `[start..old_end)` with
    /// `inserted_text` **before** applying the mutation to the buffer.
    #[cfg(feature = "builtin-syntax")]
    pub fn compute_input_edit(
        &self,
        start: crate::cursor::Position,
        old_end: crate::cursor::Position,
        inserted_text: &str,
    ) -> (tree_sitter::InputEdit, crate::cursor::Position) {
        self.rope.compute_input_edit(start, old_end, inserted_text)
    }

    /// Tree height of the B-Tree rope.
    pub fn height(&self) -> usize {
        self.rope.height()
    }

    /// Returns a reference to the line at the specified 0-based index.
    pub fn line(&self, idx: usize) -> Option<&str> {
        self.rope.line(idx)
    }

    /// Returns a mutable reference to the line at the specified 0-based index.
    pub fn line_mut(&mut self, idx: usize) -> Option<&mut String> {
        self.rope.line_mut(idx)
    }

    /// Returns the character length of the line at the specified index.
    pub fn line_len(&self, idx: usize) -> usize {
        self.rope.line_len(idx)
    }

    /// Returns the character count of the line at the specified index.
    pub fn line_char_count(&self, idx: usize) -> usize {
        self.rope.line_char_count(idx)
    }

    /// Returns the byte length of the line at the specified index.
    pub fn line_byte_len(&self, idx: usize) -> usize {
        self.rope.line_byte_len(idx)
    }

    /// Inserts a character at the specified line and character column.
    pub fn insert_char(&mut self, line: usize, col: usize, ch: char) {
        self.rope.insert_char(line, col, ch);
    }

    /// Inserts a string at the specified line and character column, automatically handling multiline breaks.
    pub fn insert_str(&mut self, line: usize, col: usize, text: &str) {
        self.rope.insert_str(line, col, text);
    }

    /// Splits a line into two lines at the given character column index.
    pub fn split_line(&mut self, line: usize, col: usize) {
        self.rope.split_line(line, col);
    }

    /// Joins the specified line with the subsequent line.
    pub fn join_line_with_next(&mut self, line: usize) {
        self.rope.join_line_with_next(line);
    }

    /// Deletes a character before the specified position (backspace).
    pub fn delete_backwards(&mut self, line: usize, col: usize) -> Option<(usize, usize)> {
        self.rope.delete_backwards(line, col)
    }

    /// Deletes text within the given bounding character range and returns the deleted substring.
    pub fn delete_range(
        &mut self,
        start_line: usize,
        start_col: usize,
        end_line: usize,
        end_col: usize,
    ) -> String {
        self.rope
            .delete_range(start_line, start_col, end_line, end_col)
    }

    /// Returns a slice of lines for virtual viewport rendering in logarithmic time.
    pub fn slice_lines(&self, start: usize, count: usize) -> Vec<(usize, &str)> {
        self.rope.slice_lines(start, count)
    }

    /// Serializes entire buffer back into a single newline-separated String.
    pub fn to_text(&self) -> String {
        self.rope.to_text()
    }

    /// Converts a 0-indexed character column on `line` into a UTF-16 code unit offset (LSP default).
    pub fn char_col_to_utf16(&self, line: usize, char_col: usize) -> u32 {
        self.line(line)
            .map_or(0, |text| char_col_to_utf16(text, char_col))
    }

    /// Converts a UTF-16 code unit offset on `line` into a 0-indexed character column.
    pub fn utf16_to_char_col(&self, line: usize, utf16_col: u32) -> usize {
        self.line(line)
            .map_or(0, |text| utf16_to_char_col(text, utf16_col))
    }

    /// Converts a UTF-8 byte column on `line` into a UTF-16 code unit offset.
    pub fn byte_col_to_utf16(&self, line: usize, byte_col: usize) -> u32 {
        self.line(line)
            .map_or(0, |text| byte_col_to_utf16(text, byte_col))
    }

    /// Converts a UTF-16 code unit offset on `line` into a UTF-8 byte column.
    pub fn utf16_to_byte_col(&self, line: usize, utf16_col: u32) -> usize {
        self.line(line)
            .map_or(0, |text| utf16_to_byte_col(text, utf16_col))
    }

    /// Converts a UTF-8 byte column on `line` into a 0-indexed character column.
    pub fn byte_col_to_char_col(&self, line: usize, byte_col: usize) -> usize {
        self.line(line)
            .map_or(0, |text| byte_col_to_char_col(text, byte_col))
    }

    /// Converts a 0-indexed character column on `line` into a UTF-8 byte column.
    pub fn char_col_to_byte_col(&self, line: usize, char_col: usize) -> usize {
        self.line(line)
            .map_or(0, |text| char_col_to_byte_col(text, char_col))
    }
}

impl std::str::FromStr for LineBuffer {
    type Err = std::convert::Infallible;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Ok(Self::from_str(text))
    }
}

impl std::fmt::Display for LineBuffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.to_text())
    }
}
