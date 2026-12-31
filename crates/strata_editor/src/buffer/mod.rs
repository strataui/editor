//! Virtualized Balanced B-Tree Rope Line Buffer with O(log N) line indexing and fine-grained mutations.

mod encoding;
mod line_buffer;
mod rope_node;
mod text_rope;

pub use self::encoding::{
    byte_col_to_char_col, byte_col_to_utf16, char_col_to_byte_col, char_col_to_utf16,
    utf16_to_byte_col, utf16_to_char_col,
};
pub use self::line_buffer::LineBuffer;
pub use self::rope_node::{
    byte_to_char, char_to_byte, RopeChunk, RopeInternal, RopeLeaf, RopeNode, SplitResult,
    SubtreeMetrics, CHUNK_CAPACITY, MAX_INTERNAL_CHILDREN, MIN_CHUNK_SIZE, MIN_INTERNAL_CHILDREN,
};
pub use self::text_rope::TextRope;
