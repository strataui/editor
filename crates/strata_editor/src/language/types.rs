//! Core language identity, incremental edit delta, token, fold, and configuration types.

use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::cursor::Position;

/// Open, heap-interned language identifier (e.g. `"plaintext"`, `"rust"`, `"typescript"`, `"go"`).
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LanguageId(Arc<str>);

impl Serialize for LanguageId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for LanguageId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(Self::new(s))
    }
}

impl LanguageId {
    /// Built-in raw plain-text language identifier.
    pub const PLAINTEXT_STR: &'static str = "plaintext";

    /// Constructs a new normalized (lowercase) [`LanguageId`].
    pub fn new(id: impl AsRef<str>) -> Self {
        let normalized = id.as_ref().trim().to_ascii_lowercase();
        if normalized.is_empty() {
            Self(Arc::from(Self::PLAINTEXT_STR))
        } else {
            Self(Arc::from(normalized))
        }
    }

    /// Returns the raw plain-text [`LanguageId`].
    pub fn plaintext() -> Self {
        Self(Arc::from(Self::PLAINTEXT_STR))
    }

    /// Returns the underlying string identifier.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for LanguageId {
    fn default() -> Self {
        Self::plaintext()
    }
}

impl fmt::Debug for LanguageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LanguageId({:?})", self.0)
    }
}

impl fmt::Display for LanguageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for LanguageId {
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}

impl From<String> for LanguageId {
    fn from(s: String) -> Self {
        Self::new(s)
    }
}

/// Zero-indexed `(row, byte_column)` point matching Tree-Sitter & incremental edit conventions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TextPoint {
    pub row: usize,
    pub column: usize,
}

impl TextPoint {
    pub const fn new(row: usize, column: usize) -> Self {
        Self { row, column }
    }
}

/// Pure-Rust incremental text edit record emitted on every buffer mutation.
///
/// Consumed by Tree-Sitter syntax plugins, LSP incremental sync clients, and live Git diff trackers
/// without requiring any `tree-sitter` dependency inside the raw editor core.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextEditDelta {
    pub start_byte: usize,
    pub old_end_byte: usize,
    pub new_end_byte: usize,
    pub start_position: TextPoint,
    pub old_end_position: TextPoint,
    pub new_end_position: TextPoint,
    pub inserted_text: String,
}

#[cfg(feature = "builtin-syntax")]
impl From<&TextEditDelta> for tree_sitter::InputEdit {
    fn from(d: &TextEditDelta) -> Self {
        tree_sitter::InputEdit {
            start_byte: d.start_byte,
            old_end_byte: d.old_end_byte,
            new_end_byte: d.new_end_byte,
            start_position: tree_sitter::Point {
                row: d.start_position.row,
                column: d.start_position.column,
            },
            old_end_position: tree_sitter::Point {
                row: d.old_end_position.row,
                column: d.old_end_position.column,
            },
            new_end_position: tree_sitter::Point {
                row: d.new_end_position.row,
                column: d.new_end_position.column,
            },
        }
    }
}

#[cfg(feature = "builtin-syntax")]
impl From<tree_sitter::InputEdit> for TextEditDelta {
    fn from(e: tree_sitter::InputEdit) -> Self {
        Self {
            start_byte: e.start_byte,
            old_end_byte: e.old_end_byte,
            new_end_byte: e.new_end_byte,
            start_position: TextPoint::new(e.start_position.row, e.start_position.column),
            old_end_position: TextPoint::new(e.old_end_position.row, e.old_end_position.column),
            new_end_position: TextPoint::new(e.new_end_position.row, e.new_end_position.column),
            inserted_text: String::new(),
        }
    }
}

/// Token classification for semantic and lexical syntax highlighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TokenType {
    Keyword,
    ControlFlow,
    Type,
    Function,
    Macro,
    Identifier,
    Parameter,
    Property,
    String,
    StringEscape,
    Number,
    Boolean,
    Comment,
    DocComment,
    Operator,
    Punctuation,
    Tag,
    Attribute,
    Namespace,
    Heading,
    Link,
    Variable,
}

/// A highlighted syntax token with UTF-8 byte column span offsets within its line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxToken {
    pub token_type: TokenType,
    pub start_col: usize,
    pub end_col: usize,
    pub text: String,
}

/// A collapsible structural fold range spanning `start_line..=end_line` (0-indexed).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoldRange {
    pub start_line: usize,
    pub end_line: usize,
    pub collapsed: bool,
}

/// Lightweight structural syntax diagnostic emitted directly by a syntax provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyntaxDiagnostic {
    pub start: Position,
    pub end: Position,
    pub message: String,
    pub is_warning: bool,
}

/// A single pinned scope line rendered in the Sticky Scroll header above the viewport.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StickyScope {
    pub line_idx: usize,
    pub text: String,
    pub depth: usize,
}

/// Declarative language configuration registered by a language plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageConfig {
    pub id: LanguageId,
    pub display_name: String,
    pub extensions: Vec<String>,
    pub filenames: Vec<String>,
    pub line_comment: Option<String>,
    pub block_comment: Option<(String, String)>,
    pub brackets: Vec<(char, char)>,
    pub auto_closing_pairs: Vec<(char, char)>,
    pub indent_size: usize,
}

impl LanguageConfig {
    /// Returns the built-in minimal configuration for raw plain text.
    pub fn plaintext() -> Self {
        Self {
            id: LanguageId::plaintext(),
            display_name: "Plain Text".to_string(),
            extensions: vec!["txt".to_string()],
            filenames: Vec::new(),
            line_comment: None,
            block_comment: None,
            brackets: vec![('(', ')'), ('[', ']'), ('{', '}')],
            auto_closing_pairs: vec![
                ('(', ')'),
                ('[', ']'),
                ('{', '}'),
                ('"', '"'),
                ('\'', '\''),
            ],
            indent_size: 4,
        }
    }
}
