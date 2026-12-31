//! Core [`SyntaxHighlighter`] state, incremental re-parsing, caching, and structural queries.

use std::cell::RefCell;
use std::ops::Range;

use tree_sitter::{InputEdit, Node, Parser, Point, Tree};

use crate::buffer::LineBuffer;
use crate::cursor::Position;
use crate::language::{FoldRange, SyntaxDiagnostic, SyntaxToken};

use super::folds::{
    compute_brace_fold_ranges, compute_cpp_preproc_fold_ranges, compute_indent_fold_ranges,
    compute_markdown_fold_ranges, compute_shell_fold_ranges,
    compute_structural_diagnostics_for_text, compute_toml_fold_ranges, compute_xml_fold_ranges,
    validate_xml_tags,
};
use super::language::{Language, LineLexState};
use super::treesitter::{
    collect_ast_fold_ranges, collect_leaf_tokens, collect_tree_sitter_errors,
    create_parser_for_lang,
};

/// Syntax analysis engine providing real-time Tree-Sitter `InputEdit` incremental parsing,
/// 10-language incremental line-state tokenization, structural code folding, and diagnostics.
pub struct SyntaxHighlighter {
    parser: Option<Parser>,
    custom_ts_language: Option<tree_sitter::Language>,
    tree: Option<Tree>,
    language: Language,
    /// Multi-line lexer state entering line `i` (length == `line_count`).
    line_entry_states: Vec<LineLexState>,
    /// Cached syntax tokens per line for O(1) 120 FPS viewport rendering.
    pub(super) line_token_cache: RefCell<Vec<Option<Vec<SyntaxToken>>>>,
    /// Count of incremental `tree.edit(&InputEdit)` + reparse cycles executed.
    incremental_edit_count: u64,
    /// Last changed line ranges reported by Tree-Sitter or incremental state propagation.
    last_changed_lines: Vec<Range<usize>>,
}

impl std::fmt::Debug for SyntaxHighlighter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyntaxHighlighter")
            .field("has_parser", &self.parser.is_some())
            .field("has_tree", &self.tree.is_some())
            .field("language", &self.language)
            .field("cached_lines", &self.line_token_cache.borrow().len())
            .field("incremental_edit_count", &self.incremental_edit_count)
            .finish()
    }
}

impl Clone for SyntaxHighlighter {
    fn clone(&self) -> Self {
        let mut cloned = Self::with_language(self.language);
        if let Some(ref custom) = self.custom_ts_language {
            cloned.register_tree_sitter_language(custom.clone());
        }
        cloned.tree = self.tree.clone();
        cloned.line_entry_states = self.line_entry_states.clone();
        cloned.line_token_cache = RefCell::new(self.line_token_cache.borrow().clone());
        cloned.incremental_edit_count = self.incremental_edit_count;
        cloned.last_changed_lines = self.last_changed_lines.clone();
        cloned
    }
}

impl Default for SyntaxHighlighter {
    fn default() -> Self {
        Self::new()
    }
}

impl SyntaxHighlighter {
    pub fn new() -> Self {
        Self::with_language(Language::Rust)
    }

    pub fn with_language(lang: Language) -> Self {
        let parser = create_parser_for_lang(lang);
        Self {
            parser,
            custom_ts_language: None,
            tree: None,
            language: lang,
            line_entry_states: Vec::new(),
            line_token_cache: RefCell::new(Vec::new()),
            incremental_edit_count: 0,
            last_changed_lines: Vec::new(),
        }
    }

    /// Registers an external [`tree_sitter::Language`] grammar on this highlighter instance
    /// (e.g. if an application brings its own `tree-sitter-python` or `tree-sitter-cpp` crate).
    pub fn register_tree_sitter_language(&mut self, ts_lang: tree_sitter::Language) -> bool {
        let mut parser = Parser::new();
        if parser.set_language(&ts_lang).is_ok() {
            self.parser = Some(parser);
            self.custom_ts_language = Some(ts_lang);
            self.tree = None;
            self.line_token_cache.borrow_mut().clear();
            true
        } else {
            false
        }
    }

    pub fn set_language(&mut self, lang: Language) {
        if self.language != lang {
            self.language = lang;
            self.custom_ts_language = None;
            self.parser = create_parser_for_lang(lang);
            self.tree = None;
            self.line_entry_states.clear();
            self.line_token_cache.borrow_mut().clear();
            self.last_changed_lines.clear();
        }
    }

    pub fn language(&self) -> Language {
        self.language
    }

    /// Number of incremental edits processed via [`Self::edit`] / [`Self::apply_input_edit_and_reparse`].
    pub fn incremental_edit_count(&self) -> u64 {
        self.incremental_edit_count
    }

    /// Returns the line ranges invalidated during the most recent incremental reparse.
    pub fn last_changed_lines(&self) -> &[Range<usize>] {
        &self.last_changed_lines
    }

    /// Accesses the active Tree-Sitter AST tree, if parsed.
    pub fn tree(&self) -> Option<&Tree> {
        self.tree.as_ref()
    }

    /// Parses a complete source text into a Tree-Sitter AST and initializes line lexer states.
    pub fn parse(&mut self, source: &str) {
        if let Some(ref mut parser) = self.parser {
            self.tree = parser.parse(source, None);
        } else {
            self.tree = None;
        }
        let buf = LineBuffer::from_str(source);
        self.rebuild_line_states(&buf);
    }

    /// Parses a [`LineBuffer`] directly via zero-copy rope slices (no full-document `String` copy).
    pub fn parse_buffer(&mut self, buffer: &LineBuffer) {
        self.tree = self.parse_rope_tree(buffer, None);
        self.rebuild_line_states(buffer);
    }

    /// Internal zero-copy Tree-Sitter rope callback parser using `Parser::parse_with_options`.
    fn parse_rope_tree(&mut self, buffer: &LineBuffer, old_tree: Option<&Tree>) -> Option<Tree> {
        let parser = self.parser.as_mut()?;
        let line_count = buffer.line_count();
        let mut read_cb = |_byte_offset: usize, position: Point| -> &[u8] {
            let row = position.row;
            let col = position.column;
            if row >= line_count {
                return b"";
            }
            if let Some(line) = buffer.line(row) {
                if col < line.len() {
                    return &line.as_bytes()[col..];
                } else if col == line.len() && row + 1 < line_count {
                    return b"\n";
                }
            }
            b""
        };
        parser.parse_with_options(&mut read_cb, old_tree, None)
    }

    /// Recomputes `line_entry_states` across the entire buffer and resets the per-line token cache.
    fn rebuild_line_states(&mut self, buffer: &LineBuffer) {
        let n = buffer.line_count();
        self.line_entry_states.clear();
        self.line_entry_states.reserve(n);
        {
            let mut cache = self.line_token_cache.borrow_mut();
            cache.clear();
            cache.resize(n, None);
        }

        let mut cur_state = LineLexState::Normal;
        for row in 0..n {
            self.line_entry_states.push(cur_state.clone());
            if let Some(line) = buffer.line(row) {
                let (_, next_state) = Self::scan_line_with_state(line, self.language, &cur_state);
                cur_state = next_state;
            }
        }
        self.last_changed_lines.clear();
        self.last_changed_lines.push(0..n);
    }

    /// Informs the Tree-Sitter AST and incremental line-state cache of an edit before re-parsing.
    pub fn edit(&mut self, edit: &InputEdit) {
        if let Some(ref mut tree) = self.tree {
            tree.edit(edit);
        }
        self.apply_line_cache_splice(edit);
        self.incremental_edit_count = self.incremental_edit_count.saturating_add(1);
    }

    fn apply_line_cache_splice(&mut self, edit: &InputEdit) {
        if self.line_entry_states.is_empty() {
            return;
        }
        let start_row = edit.start_position.row;
        let old_end_row = edit.old_end_position.row;
        let new_end_row = edit.new_end_position.row;

        let mut cache = self.line_token_cache.borrow_mut();
        if old_end_row > new_end_row {
            let remove_count = old_end_row - new_end_row;
            let del_start = (new_end_row + 1).min(self.line_entry_states.len());
            let del_end = (del_start + remove_count).min(self.line_entry_states.len());
            if del_start < del_end {
                self.line_entry_states.drain(del_start..del_end);
                let c_end = del_end.min(cache.len());
                let c_start = del_start.min(c_end);
                if c_start < c_end {
                    cache.drain(c_start..c_end);
                }
            }
        } else if new_end_row > old_end_row {
            let insert_count = new_end_row - old_end_row;
            let ins_at = (old_end_row + 1).min(self.line_entry_states.len());
            let fill_state = self
                .line_entry_states
                .get(start_row)
                .cloned()
                .unwrap_or_default();
            self.line_entry_states
                .splice(ins_at..ins_at, std::iter::repeat_n(fill_state, insert_count));
            let c_ins = ins_at.min(cache.len());
            cache.splice(c_ins..c_ins, std::iter::repeat_n(None, insert_count));
        }

        // Invalidate token cache across the directly edited line span.
        let inv_start = start_row.min(cache.len());
        let inv_end = (new_end_row + 1).min(cache.len());
        for slot in &mut cache[inv_start..inv_end] {
            *slot = None;
        }
    }

    /// Re-parses the document incrementally from a full `&str` using the edited previous AST.
    pub fn parse_incremental(&mut self, source: &str) {
        let old_tree = self.tree.take();
        if let Some(ref mut parser) = self.parser {
            let new_tree = parser.parse(source, old_tree.as_ref());
            if let (Some(ref old_t), Some(ref new_t)) = (&old_tree, &new_tree) {
                self.last_changed_lines = old_t
                    .changed_ranges(new_t)
                    .map(|r| r.start_point.row..r.end_point.row.saturating_add(1))
                    .collect();
            }
            self.tree = new_tree;
        }
        let buf = LineBuffer::from_str(source);
        self.propagate_states_from(0, buf.line_count(), &buf);
    }

    /// Re-parses the [`LineBuffer`] incrementally via zero-copy rope slices after one or more
    /// [`Self::edit`] calls, invalidating ONLY the lines whose AST or multi-line lexer state changed.
    pub fn reparse_incremental_buffer(
        &mut self,
        buffer: &LineBuffer,
        dirty_start_row: usize,
        dirty_end_row: usize,
    ) -> &[Range<usize>] {
        let old_tree = self.tree.take();
        let new_tree = self.parse_rope_tree(buffer, old_tree.as_ref());
        let mut changed_ranges: Vec<Range<usize>> = Vec::new();
        let total_lines = buffer.line_count();

        if let (Some(ref old_t), Some(ref new_t)) = (&old_tree, &new_tree) {
            for r in old_t.changed_ranges(new_t) {
                let s = r.start_point.row.min(total_lines);
                let e = (r.end_point.row + 1).min(total_lines);
                if s < e {
                    changed_ranges.push(s..e);
                }
            }
        }
        self.tree = new_tree;

        if self.line_entry_states.len() != total_lines {
            self.line_entry_states
                .resize(total_lines, LineLexState::Normal);
            self.line_token_cache.borrow_mut().resize(total_lines, None);
        }

        let prop_end = self.propagate_states_from(dirty_start_row, dirty_end_row, buffer);
        let base_s = dirty_start_row.min(total_lines);
        let base_e = prop_end.min(total_lines);
        if base_s < base_e {
            changed_ranges.push(base_s..base_e);
        }

        // Invalidate token cache for every changed range.
        {
            let mut cache = self.line_token_cache.borrow_mut();
            for r in &changed_ranges {
                let s = r.start.min(cache.len());
                let e = r.end.min(cache.len());
                for slot in &mut cache[s..e] {
                    *slot = None;
                }
            }
        }

        self.last_changed_lines = changed_ranges;
        &self.last_changed_lines
    }

    /// Convenience single-edit incremental update: calls `tree.edit(edit)` and reparses via
    /// zero-copy rope slices in a single call.
    pub fn apply_input_edit_and_reparse(
        &mut self,
        edit: &InputEdit,
        buffer: &LineBuffer,
    ) -> &[Range<usize>] {
        self.edit(edit);
        self.reparse_incremental_buffer(
            buffer,
            edit.start_position.row,
            edit.new_end_position.row.saturating_add(1),
        )
    }

    /// Propagates multi-line lexer state forward from `start_row`, stopping early as soon as
    /// `row >= min_end_row` and the entry state of `row` matches the previously cached state.
    fn propagate_states_from(
        &mut self,
        start_row: usize,
        min_end_row: usize,
        buffer: &LineBuffer,
    ) -> usize {
        let total = buffer.line_count();
        if total == 0 {
            self.line_entry_states.clear();
            self.line_token_cache.borrow_mut().clear();
            return 0;
        }
        if self.line_entry_states.len() != total {
            self.rebuild_line_states(buffer);
            return total;
        }

        let mut row = start_row.min(total - 1);
        let mut cur_state = self.line_entry_states[row].clone();
        let stop_floor = min_end_row.min(total);

        let mut cache = self.line_token_cache.borrow_mut();
        while row < total {
            self.line_entry_states[row] = cur_state.clone();
            if row < cache.len() {
                cache[row] = None;
            }
            let next_state = if let Some(line) = buffer.line(row) {
                Self::scan_line_with_state(line, self.language, &cur_state).1
            } else {
                LineLexState::Normal
            };
            row += 1;
            if row < total {
                if row >= stop_floor && self.line_entry_states[row] == next_state {
                    break;
                }
                cur_state = next_state;
            }
        }
        row
    }

    /// Returns cached syntax tokens for `line_idx`, computing and memoizing them lazily on cache miss.
    pub fn tokens_for_line_cached(
        &mut self,
        line_idx: usize,
        buffer: &LineBuffer,
    ) -> &[SyntaxToken] {
        let total = buffer.line_count();
        if line_idx >= total {
            return &[];
        }
        if self.line_token_cache.get_mut().len() != total {
            self.rebuild_line_states(buffer);
        }
        if self.line_token_cache.get_mut()[line_idx].is_none() {
            let line = buffer.line(line_idx).unwrap_or("");
            let tokens = self.highlight_line_ast(line_idx, line);
            self.line_token_cache.get_mut()[line_idx] = Some(tokens);
        }
        self.line_token_cache.get_mut()[line_idx]
            .as_deref()
            .unwrap_or(&[])
    }

    /// Returns `true` if `line_idx` currently has memoized syntax tokens in `line_token_cache`.
    pub fn is_line_cached(&self, line_idx: usize) -> bool {
        self.line_token_cache
            .borrow()
            .get(line_idx)
            .is_some_and(Option::is_some)
    }

    /// Tokenizes a single line statelessly (backwards-compatible helper).
    pub fn highlight_line(&self, line: &str, lang: Language) -> Vec<SyntaxToken> {
        if line.is_empty() {
            return Vec::new();
        }
        Self::tokenize_line_lexical(line, lang)
    }

    /// Extracts syntax tokens for a line using the active Tree-Sitter AST when present,
    /// falling back to the incremental multi-line state tokenizer for non-Tree-Sitter languages.
    pub fn highlight_line_ast(&self, line_idx: usize, line: &str) -> Vec<SyntaxToken> {
        if line.is_empty() {
            return Vec::new();
        }

        let entry_state = self
            .line_entry_states
            .get(line_idx)
            .cloned()
            .unwrap_or(LineLexState::Normal);

        if let Some(ref tree) = self.tree {
            let unclosed_comment_override = matches!(entry_state, LineLexState::BlockComment { .. })
                && tree.root_node().has_error();
            if !unclosed_comment_override {
                let mut tokens = Vec::new();
                collect_leaf_tokens(tree.root_node(), line_idx, &mut tokens, line);
                if !tokens.is_empty() {
                    tokens.sort_by_key(|t| t.start_col);
                    return tokens;
                }
            }
        }

        Self::scan_line_with_state(line, self.language, &entry_state).0
    }

    /// Stateless single-line tokenizer returning tokens with UTF-8 byte offsets.
    pub fn tokenize_line_lexical(line: &str, lang: Language) -> Vec<SyntaxToken> {
        if line.is_empty() {
            return Vec::new();
        }
        Self::scan_line_with_state(line, lang, &LineLexState::Normal).0
    }

    /// Core 10-language incremental line scanner returning `(tokens_with_byte_offsets, exit_state)`.
    pub fn scan_line_with_state(
        line: &str,
        lang: Language,
        entry_state: &LineLexState,
    ) -> (Vec<SyntaxToken>, LineLexState) {
        match lang {
            Language::Json => (Self::scan_json_line(line), LineLexState::Normal),
            Language::Yaml => Self::scan_yaml_line(line, entry_state),
            Language::Toml => Self::scan_toml_line(line, entry_state),
            Language::XmlSdf | Language::Html => Self::scan_xml_line(line, entry_state),
            Language::Markdown => Self::scan_markdown_line(line, entry_state),
            Language::Shell => Self::scan_shell_line(line, entry_state),
            Language::Python => Self::scan_python_line(line, entry_state),
            Language::Cpp => Self::scan_c_like_line(line, lang, entry_state),
            Language::Rust | Language::JavaScript | Language::TypeScript => {
                Self::scan_c_like_line(line, lang, entry_state)
            }
            Language::Generic(g) => crate::generic_lang::scan_generic_line(line, g, entry_state),
            Language::PlainText => (Vec::new(), LineLexState::Normal),
        }
    }

    /// Returns the root node of the active Tree-Sitter syntax tree, if available.
    pub fn root_node(&self) -> Option<Node<'_>> {
        self.tree.as_ref().map(|t| t.root_node())
    }

    /// Finds the finest AST node at the given 0-indexed row and byte column.
    pub fn node_at_position(&self, line: usize, col: usize) -> Option<Node<'_>> {
        let tree = self.tree.as_ref()?;
        let pt = Point {
            row: line,
            column: col,
        };
        tree.root_node().descendant_for_point_range(pt, pt)
    }

    /// Finds the enclosing scope or block range (start_line, end_line) containing the given position.
    pub fn enclosing_scope_range(&self, line: usize, col: usize) -> Option<(usize, usize)> {
        let mut node = self.node_at_position(line, col)?;
        loop {
            let kind = node.kind();
            if matches!(
                kind,
                "function_item"
                    | "impl_item"
                    | "struct_item"
                    | "enum_item"
                    | "trait_item"
                    | "block"
                    | "statement_block"
                    | "class_declaration"
                    | "function_declaration"
            ) {
                return Some((node.start_position().row, node.end_position().row));
            }
            node = node.parent()?;
        }
    }

    /// Finds matching open or close bracket for delimiter at position `pos`.
    pub fn find_matching_bracket(&self, buffer: &LineBuffer, pos: Position) -> Option<Position> {
        let line = buffer.line(pos.line)?;
        let ch = line.chars().nth(pos.col)?;

        let (target, is_forward) = match ch {
            '(' => (')', true),
            '[' => (']', true),
            '{' => ('}', true),
            '<' if matches!(self.language, Language::XmlSdf | Language::Html) => ('>', true),
            ')' => ('(', false),
            ']' => ('[', false),
            '}' => ('{', false),
            '>' if matches!(self.language, Language::XmlSdf | Language::Html) => ('<', false),
            _ => return None,
        };

        let mut depth = 0;

        if is_forward {
            for l in pos.line..buffer.line_count() {
                if let Some(text) = buffer.line(l) {
                    let start_c = if l == pos.line { pos.col } else { 0 };
                    for (c, cur) in text.chars().enumerate().skip(start_c) {
                        if cur == ch {
                            depth += 1;
                        } else if cur == target {
                            depth -= 1;
                            if depth == 0 {
                                return Some(Position::new(l, c));
                            }
                        }
                    }
                }
            }
        } else {
            for l in (0..=pos.line).rev() {
                if let Some(text) = buffer.line(l) {
                    let chars: Vec<char> = text.chars().collect();
                    let start_c = if l == pos.line {
                        pos.col
                    } else {
                        chars.len().saturating_sub(1)
                    };
                    for c in (0..=start_c).rev() {
                        let cur = chars[c];
                        if cur == ch {
                            depth += 1;
                        } else if cur == target {
                            depth -= 1;
                            if depth == 0 {
                                return Some(Position::new(l, c));
                            }
                        }
                    }
                }
            }
        }

        None
    }

    /// Extracts structural multi-line code folding regions for all 10 supported languages.
    pub fn compute_fold_ranges(&self, buffer: &LineBuffer) -> Vec<FoldRange> {
        if let Some(ref tree) = self.tree {
            let mut ranges = Vec::new();
            collect_ast_fold_ranges(tree.root_node(), &mut ranges);
            if !ranges.is_empty() {
                ranges.sort_by_key(|r| (r.start_line, r.end_line));
                ranges.dedup_by_key(|r| (r.start_line, r.end_line));
                return ranges;
            }
        }

        let mut ranges = match self.language {
            Language::Python | Language::Yaml => compute_indent_fold_ranges(buffer),
            Language::Toml => compute_toml_fold_ranges(buffer),
            Language::XmlSdf | Language::Html => compute_xml_fold_ranges(buffer),
            Language::Markdown => compute_markdown_fold_ranges(buffer),
            Language::Shell => compute_shell_fold_ranges(buffer),
            Language::Cpp => {
                let mut r = compute_brace_fold_ranges(buffer, true);
                r.extend(compute_cpp_preproc_fold_ranges(buffer));
                r
            }
            Language::Json => compute_brace_fold_ranges(buffer, true),
            _ => compute_brace_fold_ranges(buffer, false),
        };

        ranges.sort_by_key(|r| (r.start_line, r.end_line));
        ranges.dedup_by_key(|r| (r.start_line, r.end_line));
        ranges
    }

    /// Collects real-time syntax diagnostics from the Tree-Sitter AST or structural validators
    /// (JSON, XML/SDF, TOML, unclosed brackets).
    pub fn collect_syntax_diagnostics(&self, buffer: &LineBuffer) -> Vec<SyntaxDiagnostic> {
        let mut out = Vec::new();
        if let Some(ref tree) = self.tree {
            collect_tree_sitter_errors(tree.root_node(), &mut out);
            return out;
        }
        match self.language {
            Language::Json => {
                let text = buffer.to_text();
                return compute_structural_diagnostics_for_text(Language::Json, &text);
            }
            Language::XmlSdf | Language::Html => {
                validate_xml_tags(buffer, &mut out);
            }
            _ => {}
        }
        out
    }

    /// Computes indentation column spaces for a newly created newline following line `line_idx`.
    pub fn compute_auto_indent(&self, buffer: &LineBuffer, line_idx: usize) -> usize {
        let prev_line = match buffer.line(line_idx) {
            Some(l) => l,
            None => return 0,
        };

        let current_indent = prev_line.chars().take_while(|c| *c == ' ').count();
        let trimmed = prev_line.trim_end();
        let indent_step = match self.language {
            Language::Yaml | Language::Json | Language::XmlSdf | Language::Html => 2,
            _ => 4,
        };

        if let Some(ref tree) = self.tree {
            let pt = Point {
                row: line_idx,
                column: prev_line.len().saturating_sub(1),
            };
            if let Some(node) = tree.root_node().descendant_for_point_range(pt, pt) {
                let kind = node.kind();
                if kind == "{" || kind == ":" || kind == "(" || kind == "[" {
                    return current_indent + indent_step;
                }
            }
        }

        if trimmed.ends_with('{')
            || trimmed.ends_with(':')
            || trimmed.ends_with('(')
            || trimmed.ends_with('[')
            || (matches!(self.language, Language::XmlSdf | Language::Html)
                && trimmed.ends_with('>')
                && !trimmed.ends_with("/>")
                && !trimmed.starts_with("</")
                && !trimmed.starts_with("<?")
                && !trimmed.starts_with("<!--"))
            || (self.language == Language::Shell
                && (trimmed.ends_with("then")
                    || trimmed.ends_with("do")
                    || trimmed.ends_with("else")))
        {
            current_indent + indent_step
        } else {
            current_indent
        }
    }
}
