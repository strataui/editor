//! Balanced B-Tree Rope document container with logarithmic line operations.

use super::rope_node::{
    char_to_byte, RopeInternal, RopeLeaf, RopeNode, SplitResult, CHUNK_CAPACITY,
    MAX_INTERNAL_CHILDREN,
};

/// Balanced B-Tree Rope text data structure for logarithmic-time
/// line indexing, splitting, joining, and editing across massive documents (100,000+ lines).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextRope {
    root: RopeNode,
}

impl Default for TextRope {
    fn default() -> Self {
        Self::new()
    }
}

impl TextRope {
    /// Creates an empty rope containing a single empty line.
    pub fn new() -> Self {
        Self {
            root: RopeNode::Leaf(RopeLeaf::new(vec![String::new()])),
        }
    }

    /// Accesses the root node of the B-Tree.
    pub fn root(&self) -> &RopeNode {
        &self.root
    }

    /// Accesses the root node of the B-Tree mutably.
    pub fn root_mut(&mut self) -> &mut RopeNode {
        &mut self.root
    }

    /// Returns the tree height of the balanced B-Tree rope.
    pub fn height(&self) -> usize {
        self.root.height()
    }

    /// Constructs a TextRope by splitting an input string along linebreaks (`\n` or `\r\n`).
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> Self {
        let raw_lines: Vec<String> = text
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
            .collect();
        let lines = if raw_lines.is_empty() {
            vec![String::new()]
        } else {
            raw_lines
        };

        let mut current_level: Vec<RopeNode> = lines
            .chunks(CHUNK_CAPACITY / 2)
            .map(|chunk| RopeNode::Leaf(RopeLeaf::new(chunk.to_vec())))
            .collect();

        if current_level.is_empty() {
            current_level.push(RopeNode::Leaf(RopeLeaf::new(vec![String::new()])));
        }

        while current_level.len() > 1 {
            let mut next_level = Vec::new();
            for chunk in current_level.chunks(MAX_INTERNAL_CHILDREN) {
                next_level.push(RopeNode::Internal(RopeInternal::new(chunk.to_vec())));
            }
            current_level = next_level;
        }

        Self {
            root: current_level.remove(0),
        }
    }

    /// Total number of lines in the buffer.
    #[inline]
    pub fn line_count(&self) -> usize {
        self.root.line_count()
    }

    /// Total number of characters in the buffer.
    #[inline]
    pub fn total_char_count(&self) -> usize {
        self.root.char_count()
    }

    /// Total number of bytes in the buffer.
    #[inline]
    pub fn total_byte_count(&self) -> usize {
        self.root.byte_count()
    }

    /// Inserts a new line into the B-Tree at index `line_idx`, maintaining B-Tree balance.
    pub fn insert_line(&mut self, line_idx: usize, text: String) {
        if let SplitResult::Split(sibling) = self.root.insert_line(line_idx, text) {
            let old_root =
                std::mem::replace(&mut self.root, RopeNode::Leaf(RopeLeaf::new(Vec::new())));
            self.root = RopeNode::Internal(RopeInternal::new(vec![old_root, sibling]));
        }
    }

    /// Deletes the line at index `line_idx`, collapsing internal nodes if necessary.
    pub fn delete_line(&mut self, line_idx: usize) -> Option<String> {
        let deleted = self.root.delete_line(line_idx);
        if let RopeNode::Internal(ref mut internal) = self.root {
            if internal.children.len() == 1 {
                self.root = internal.children.remove(0);
            }
        }
        deleted
    }

    /// Returns a reference to the line at the specified 0-based index.
    pub fn line(&self, idx: usize) -> Option<&str> {
        self.root.get_line(idx)
    }

    /// Returns a mutable reference to the line at the specified 0-based index.
    pub fn line_mut(&mut self, idx: usize) -> Option<&mut String> {
        self.root.get_line_mut(idx)
    }

    /// Returns the character length of the line at the specified index.
    pub fn line_len(&self, idx: usize) -> usize {
        self.line(idx).map_or(0, |l| l.chars().count())
    }

    /// Returns the character count of the line at the specified index.
    pub fn line_char_count(&self, idx: usize) -> usize {
        self.line_len(idx)
    }

    /// Returns the byte length of the line at the specified index.
    pub fn line_byte_len(&self, idx: usize) -> usize {
        self.line(idx).map_or(0, |l| l.len())
    }

    /// Inserts a character at the specified line and character column.
    pub fn insert_char(&mut self, line: usize, col: usize, ch: char) {
        if ch == '\n' {
            self.split_line(line, col);
            return;
        }

        self.root.insert_char(line, col, ch);
    }

    /// Inserts a string at the specified line and character column, automatically handling multiline breaks.
    pub fn insert_str(&mut self, line: usize, col: usize, text: &str) {
        if text.is_empty() {
            return;
        }

        if !text.contains('\n') {
            self.root.insert_str_single_line(line, col, text);
            return;
        }

        let parts: Vec<&str> = text.split('\n').collect();
        let remainder = match self.root.mutate_line(line, |l| {
            let byte_idx = char_to_byte(l, col);
            let rem = l[byte_idx..].to_string();
            l.truncate(byte_idx);
            l.push_str(parts[0]);
            rem
        }) {
            Some((rem, _, _)) => rem,
            None => return,
        };

        let mut insert_idx = line + 1;
        for part in &parts[1..parts.len() - 1] {
            self.insert_line(insert_idx, part.to_string());
            insert_idx += 1;
        }

        let mut last_line = parts[parts.len() - 1].to_string();
        last_line.push_str(&remainder);
        self.insert_line(insert_idx, last_line);
    }

    /// Splits a line into two lines at the given character column index.
    pub fn split_line(&mut self, line: usize, col: usize) {
        if let SplitResult::Split(sibling) = self.root.split_line(line, col) {
            let old_root =
                std::mem::replace(&mut self.root, RopeNode::Leaf(RopeLeaf::new(Vec::new())));
            self.root = RopeNode::Internal(RopeInternal::new(vec![old_root, sibling]));
        }
    }

    /// Joins the specified line with the subsequent line.
    pub fn join_line_with_next(&mut self, line: usize) {
        if line + 1 < self.line_count() {
            if let Some(next_line) = self.delete_line(line + 1) {
                self.root.append_to_line(line, &next_line);
            }
        }
    }

    /// Deletes a character before the specified position (backspace).
    pub fn delete_backwards(&mut self, line: usize, col: usize) -> Option<(usize, usize)> {
        if col > 0 {
            if self.root.delete_char_at(line, col).is_some() {
                return Some((line, col - 1));
            }
        } else if line > 0 {
            let prev_line_len = self.line_len(line - 1);
            self.join_line_with_next(line - 1);
            return Some((line - 1, prev_line_len));
        }
        None
    }

    /// Deletes text within the given bounding character range and returns the deleted substring.
    pub fn delete_range(
        &mut self,
        start_line: usize,
        start_col: usize,
        end_line: usize,
        end_col: usize,
    ) -> String {
        if start_line > end_line || (start_line == end_line && start_col >= end_col) {
            return String::new();
        }

        if start_line == end_line {
            return self
                .root
                .mutate_line(start_line, |line| {
                    let sc = char_to_byte(line, start_col);
                    let ec = char_to_byte(line, end_col);
                    let deleted = line[sc..ec].to_string();
                    line.replace_range(sc..ec, "");
                    deleted
                })
                .map(|(d, _, _)| d)
                .unwrap_or_default();
        }

        let mut deleted = String::new();

        // 1. First line
        let remainder = if let Some((first_tail, _, _)) = self.root.mutate_line(start_line, |first| {
            let sc = char_to_byte(first, start_col);
            let tail = first[sc..].to_string();
            first.truncate(sc);
            tail
        }) {
            deleted.push_str(&first_tail);
            deleted.push('\n');
            true
        } else {
            false
        };

        // 2. Middle lines
        let remove_count = end_line - start_line - 1;
        for _ in 0..remove_count {
            if start_line + 1 < self.line_count() {
                if let Some(mid) = self.delete_line(start_line + 1) {
                    deleted.push_str(&mid);
                    deleted.push('\n');
                }
            }
        }

        // 3. Last line
        if remainder && start_line + 1 < self.line_count() {
            if let Some(last) = self.delete_line(start_line + 1) {
                let ec = char_to_byte(&last, end_col);
                deleted.push_str(&last[..ec]);
                let tail = &last[ec..];
                if !tail.is_empty() {
                    self.root.append_to_line(start_line, tail);
                }
            }
        }

        deleted
    }

    /// Total UTF-8 byte length of the serialized `\n`-joined document.
    #[inline]
    pub fn total_text_byte_len(&self) -> usize {
        self.root.byte_count() + self.line_count().saturating_sub(1)
    }

    /// Computes the exact byte offset of `(line, char_col)` in the `\n`-joined document in O(log N).
    pub fn position_to_byte(&self, line: usize, char_col: usize) -> usize {
        let clamped_line = line.min(self.line_count().saturating_sub(1));
        self.root.position_to_byte(clamped_line, char_col)
    }

    /// Computes a pure-Rust [`crate::language::TextPoint`] (row, byte column) for `(line, char_col)`.
    pub fn position_to_text_point(&self, line: usize, char_col: usize) -> crate::language::TextPoint {
        let clamped_line = line.min(self.line_count().saturating_sub(1));
        let byte_col = self
            .line(clamped_line)
            .map_or(0, |l| char_to_byte(l, char_col));
        crate::language::TextPoint::new(clamped_line, byte_col)
    }

    /// Computes the Tree-Sitter `Point { row, column }` (byte column within row) for `(line, char_col)`.
    #[cfg(feature = "builtin-syntax")]
    pub fn position_to_point(&self, line: usize, char_col: usize) -> tree_sitter::Point {
        let pt = self.position_to_text_point(line, char_col);
        tree_sitter::Point {
            row: pt.row,
            column: pt.column,
        }
    }

    /// Converts a byte offset in the `\n`-joined document into `(line, char_col)` in O(log N).
    pub fn byte_to_position(&self, byte_offset: usize) -> (usize, usize) {
        self.root.byte_to_position(byte_offset, 0)
    }

    /// Computes a pure-Rust [`crate::language::TextEditDelta`] describing replacing `[start..old_end)`
    /// with `inserted_text` **before** applying the mutation to the rope.
    pub fn compute_edit_delta(
        &self,
        start: crate::cursor::Position,
        old_end: crate::cursor::Position,
        inserted_text: &str,
    ) -> (crate::language::TextEditDelta, crate::cursor::Position) {
        let start_byte = self.position_to_byte(start.line, start.col);
        let old_end_byte = self.position_to_byte(old_end.line, old_end.col);
        let new_end_byte = start_byte + inserted_text.len();

        let start_position = self.position_to_text_point(start.line, start.col);
        let old_end_position = self.position_to_text_point(old_end.line, old_end.col);

        let (new_end_position, new_end_char_pos) = if let Some(last_nl) = inserted_text.rfind('\n') {
            let added_rows = inserted_text.bytes().filter(|&b| b == b'\n').count();
            let tail = &inserted_text[last_nl + 1..];
            (
                crate::language::TextPoint::new(start_position.row + added_rows, tail.len()),
                crate::cursor::Position::new(start.line + added_rows, tail.chars().count()),
            )
        } else {
            (
                crate::language::TextPoint::new(
                    start_position.row,
                    start_position.column + inserted_text.len(),
                ),
                crate::cursor::Position::new(start.line, start.col + inserted_text.chars().count()),
            )
        };

        (
            crate::language::TextEditDelta {
                start_byte,
                old_end_byte,
                new_end_byte,
                start_position,
                old_end_position,
                new_end_position,
                inserted_text: inserted_text.to_string(),
            },
            new_end_char_pos,
        )
    }

    /// Computes an exact [`tree_sitter::InputEdit`] describing replacing `[start..old_end)` with
    /// `inserted_text` **before** applying the mutation to the rope.
    #[cfg(feature = "builtin-syntax")]
    pub fn compute_input_edit(
        &self,
        start: crate::cursor::Position,
        old_end: crate::cursor::Position,
        inserted_text: &str,
    ) -> (tree_sitter::InputEdit, crate::cursor::Position) {
        let (delta, pos) = self.compute_edit_delta(start, old_end, inserted_text);
        ((&delta).into(), pos)
    }

    /// Returns a slice of lines for virtual viewport rendering in logarithmic time.
    pub fn slice_lines(&self, start: usize, count: usize) -> Vec<(usize, &str)> {
        let total = self.line_count();
        let end = (start + count).min(total);
        if start >= end {
            return Vec::new();
        }

        let mut out = Vec::with_capacity(end - start);
        self.root.slice_lines(0, start, end, &mut out);
        out
    }

    /// Serializes entire rope back into a single newline-separated String.
    pub fn to_text(&self) -> String {
        let mut out = String::with_capacity(self.root.byte_count() + self.line_count());
        let mut is_first = true;
        self.root.write_text(&mut out, &mut is_first);
        out
    }
}
