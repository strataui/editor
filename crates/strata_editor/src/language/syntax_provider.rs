//! Pluggable syntax provider trait, plain-text fallback, and default structural helpers.

use std::sync::Arc;

use crate::buffer::LineBuffer;
use crate::cursor::Position;

use super::types::{
    FoldRange, LanguageId, StickyScope, SyntaxDiagnostic, SyntaxToken, TextEditDelta, TokenType,
};

/// Pluggable syntax highlighting, folding, sticky-scroll, and bracket-matching provider.
///
/// Raw `CodeEditor` delegates ALL language-specific parsing to an implementation of this trait.
/// Language plugins implement this using Tree-Sitter, TextMate rules, regex state machines,
/// or WebAssembly modules.
pub trait SyntaxProvider: Send {
    /// Language identifier served by this provider.
    fn language_id(&self) -> LanguageId;

    /// Clones this provider into a boxed trait object (preserves `CodeEditor: Clone`).
    fn clone_box(&self) -> Box<dyn SyntaxProvider>;

    /// Performs a full parse/tokenization pass over `buffer`.
    fn parse_full(&mut self, buffer: &LineBuffer);

    /// Applies an incremental [`TextEditDelta`] and updates internal parse/lex caches.
    fn apply_edit(&mut self, buffer: &LineBuffer, edit: &TextEditDelta) {
        let _ = edit;
        self.parse_full(buffer);
    }

    /// Re-parses a dirty line range `[dirty_start..dirty_end)`.
    fn reparse_range(&mut self, buffer: &LineBuffer, dirty_start: usize, dirty_end: usize) {
        let _ = (dirty_start, dirty_end);
        self.parse_full(buffer);
    }

    /// Tokenizes a single logical line for display & minimap rendering.
    fn tokenize_line(&self, line_idx: usize, line_text: &str) -> Vec<SyntaxToken>;

    /// Computes collapsible structural fold ranges across the buffer.
    fn fold_ranges(&self, _buffer: &LineBuffer) -> Vec<FoldRange> {
        Vec::new()
    }

    /// Extracts lightweight local syntax diagnostics (unclosed delimiters, invalid JSON/XML, etc.).
    fn syntax_diagnostics(&self, _buffer: &LineBuffer) -> Vec<SyntaxDiagnostic> {
        Vec::new()
    }

    /// Finds the matching bracket position for the cursor at `pos`, if any.
    fn matching_bracket(&self, buffer: &LineBuffer, pos: Position) -> Option<(Position, Position)> {
        default_matching_bracket(buffer, pos)
    }

    /// Computes auto-indentation spaces for a new line inserted after `line_idx`.
    fn compute_auto_indent(&self, buffer: &LineBuffer, line_idx: usize, tab_size: usize) -> usize {
        let prev_line = buffer.line(line_idx).unwrap_or("");
        let leading = prev_line.chars().take_while(|&c| c == ' ').count();
        let trimmed = prev_line.trim_end();
        if trimmed.ends_with('{') || trimmed.ends_with('[') || trimmed.ends_with('(') {
            leading + tab_size
        } else {
            leading
        }
    }

    /// Computes enclosing scope lines for the Sticky Scroll header when scrolled to `top_line`.
    fn enclosing_scopes(&self, buffer: &LineBuffer, top_line: usize) -> Vec<StickyScope> {
        default_enclosing_scopes(buffer, top_line)
    }

    /// Optional read-only downcast hook for concrete syntax provider inspection.
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }

    /// Optional mutable downcast hook for concrete syntax provider inspection.
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        None
    }
}

/// Zero-dependency default syntax provider used by the raw microkernel editor.
#[derive(Debug, Clone, Default)]
pub struct PlainTextSyntaxProvider {
    id: LanguageId,
}

impl PlainTextSyntaxProvider {
    pub fn new() -> Self {
        Self {
            id: LanguageId::plaintext(),
        }
    }

    pub fn with_language_id(id: LanguageId) -> Self {
        Self { id }
    }
}

impl SyntaxProvider for PlainTextSyntaxProvider {
    fn language_id(&self) -> LanguageId {
        self.id.clone()
    }

    fn clone_box(&self) -> Box<dyn SyntaxProvider> {
        Box::new(self.clone())
    }

    fn parse_full(&mut self, _buffer: &LineBuffer) {}

    fn apply_edit(&mut self, _buffer: &LineBuffer, _edit: &TextEditDelta) {}

    fn reparse_range(&mut self, _buffer: &LineBuffer, _dirty_start: usize, _dirty_end: usize) {}

    fn tokenize_line(&self, _line_idx: usize, line_text: &str) -> Vec<SyntaxToken> {
        if line_text.is_empty() {
            return Vec::new();
        }
        vec![SyntaxToken {
            token_type: TokenType::Identifier,
            start_col: 0,
            end_col: line_text.len(),
            text: line_text.to_string(),
        }]
    }
}

/// Generic brace/bracket matcher used as the default for any [`SyntaxProvider`].
pub fn default_matching_bracket(
    buffer: &LineBuffer,
    pos: Position,
) -> Option<(Position, Position)> {
    let line = buffer.line(pos.line)?;
    let chars: Vec<char> = line.chars().collect();
    let check_cols = [Some(pos.col), pos.col.checked_sub(1)];
    for col in check_cols.into_iter().flatten() {
        let Some(&ch) = chars.get(col) else {
            continue;
        };
        let (target, forward) = match ch {
            '(' => (')', true),
            '[' => (']', true),
            '{' => ('}', true),
            ')' => ('(', false),
            ']' => ('[', false),
            '}' => ('{', false),
            _ => continue,
        };
        let origin = Position::new(pos.line, col);
        let mut depth = 0i32;
        if forward {
            for l_idx in pos.line..buffer.line_count() {
                let Some(l) = buffer.line(l_idx) else {
                    break;
                };
                let start_c = if l_idx == pos.line { col } else { 0 };
                for (c_idx, c) in l.chars().enumerate().skip(start_c) {
                    if c == ch {
                        depth += 1;
                    } else if c == target {
                        depth -= 1;
                        if depth == 0 {
                            return Some((origin, Position::new(l_idx, c_idx)));
                        }
                    }
                }
            }
        } else {
            for l_idx in (0..=pos.line).rev() {
                let Some(l) = buffer.line(l_idx) else {
                    break;
                };
                let l_chars: Vec<char> = l.chars().collect();
                let end_c = if l_idx == pos.line {
                    col
                } else if l_chars.is_empty() {
                    continue;
                } else {
                    l_chars.len() - 1
                };
                for c_idx in (0..=end_c).rev() {
                    let c = l_chars[c_idx];
                    if c == ch {
                        depth += 1;
                    } else if c == target {
                        depth -= 1;
                        if depth == 0 {
                            return Some((origin, Position::new(l_idx, c_idx)));
                        }
                    }
                }
            }
        }
    }
    None
}

/// Generic brace/indentation-based sticky-scroll enclosing scope detector.
pub fn default_enclosing_scopes(buffer: &LineBuffer, top_line: usize) -> Vec<StickyScope> {
    if top_line == 0 || buffer.line_count() == 0 {
        return Vec::new();
    }
    let limit = top_line.min(buffer.line_count().saturating_sub(1));
    let mut stack: Vec<(usize, String, usize)> = Vec::new();
    let mut depth = 0usize;

    for idx in 0..=limit {
        let Some(line) = buffer.line(idx) else {
            break;
        };
        let trimmed = line.trim();
        let opens = line.chars().filter(|&c| c == '{').count();
        let closes = line.chars().filter(|&c| c == '}').count();

        if closes > 0 {
            let pop_n = closes.min(depth);
            depth = depth.saturating_sub(pop_n);
            while stack.last().is_some_and(|(_, _, d)| *d > depth) {
                stack.pop();
            }
        }
        if opens > closes && idx < limit && !trimmed.is_empty() {
            let header = trimmed.to_string();
            // Skip trivial brace-only lines for cleaner sticky headers
            if header != "{" && !header.starts_with("//") {
                depth += opens - closes;
                stack.push((idx, line.to_string(), depth));
            } else {
                depth += opens - closes;
            }
        } else if opens > 0 && opens == closes {
            // Single-line block `{ ... }` — does not enclose subsequent lines
        }
    }

    stack
        .into_iter()
        .take(4)
        .enumerate()
        .map(|(d, (line_idx, text, _))| StickyScope {
            line_idx,
            text,
            depth: d,
        })
        .collect()
}

/// Factory closure producing a fresh [`SyntaxProvider`] instance per open document buffer.
pub type SyntaxProviderFactory = Arc<dyn Fn() -> Box<dyn SyntaxProvider> + Send + Sync>;
