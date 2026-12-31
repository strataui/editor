//! Pluggable syntax provider integration, incremental reparsing, token caching, and bracket matching.

use super::CodeEditor;
use crate::cursor::Position;
use crate::language::{
    LanguageConfig, LanguageId, StickyScope, SyntaxProvider, SyntaxToken, TextEditDelta,
};
#[cfg(feature = "builtin-syntax")]
use crate::syntax::{Language, SyntaxHighlighter};

const MAX_PENDING_DELTAS: usize = 2048;

impl CodeEditor {
    /// Replaces the active [`LanguageConfig`] and [`SyntaxProvider`] dynamically and re-parses.
    pub fn set_syntax_provider(
        &mut self,
        config: LanguageConfig,
        mut provider: Box<dyn SyntaxProvider>,
    ) {
        provider.parse_full(&self.buffer);
        self.tab_size = config.indent_size.max(1);
        self.language_config = config;
        self.syntax_provider = provider;
        self.folded_lines.clear();
        self.cached_fold_starts.clear();
        self.line_token_cache.borrow_mut().1.clear();
        self.line_token_cache.borrow_mut().0 = u64::MAX;
        *self.sticky_scope_cache.borrow_mut() = None;
        *self.bracket_cache.borrow_mut() = None;
        self.on_buffer_mutated();
    }

    /// Accesses the active pluggable [`SyntaxProvider`].
    pub fn syntax_provider(&self) -> &dyn SyntaxProvider {
        self.syntax_provider.as_ref()
    }

    /// Mutably accesses the active pluggable [`SyntaxProvider`].
    pub fn syntax_provider_mut(&mut self) -> &mut dyn SyntaxProvider {
        self.syntax_provider.as_mut()
    }

    /// Returns the active decoupled [`LanguageId`].
    pub fn language_id(&self) -> &LanguageId {
        &self.language_config.id
    }

    /// Returns the active [`LanguageConfig`].
    pub fn language_config(&self) -> &LanguageConfig {
        &self.language_config
    }

    /// Returns the human-readable display name for the active language (e.g. `"Plain Text"`, `"Rust"`).
    pub fn language_display_name(&self) -> &str {
        &self.language_config.display_name
    }

    /// Tokenizes a single logical line using the active [`SyntaxProvider`].
    pub fn tokenize_line(&self, line_idx: usize, line_text: &str) -> Vec<SyntaxToken> {
        self.syntax_provider.tokenize_line(line_idx, line_text)
    }

    /// Returns syntax tokens for `line_idx` as a zero-copy `Arc<[SyntaxToken]>`, cached per
    /// `edit_revision` so repeated renders (scrolling, selection, caret moves) never re-tokenize
    /// or clone token vectors.
    pub fn tokenize_line_cached(
        &self,
        line_idx: usize,
        line_text: &str,
    ) -> std::sync::Arc<[SyntaxToken]> {
        if let Ok(mut cache) = self.line_token_cache.try_borrow_mut() {
            if cache.0 != self.edit_revision {
                cache.1.clear();
                cache.0 = self.edit_revision;
            }
            if let Some(tokens) = cache.1.get(&line_idx) {
                return std::sync::Arc::clone(tokens);
            }
            let tokens: std::sync::Arc<[SyntaxToken]> =
                self.syntax_provider.tokenize_line(line_idx, line_text).into();
            cache.1.insert(line_idx, std::sync::Arc::clone(&tokens));
            return tokens;
        }
        self.syntax_provider.tokenize_line(line_idx, line_text).into()
    }

    /// Returns the matching bracket position for `pos`, if any (cached per `(edit_revision, pos)`).
    pub fn matching_bracket(&self, pos: Position) -> Option<Position> {
        if let Ok(cache) = self.bracket_cache.try_borrow() {
            if let Some((rev, cached_pos, res)) = *cache {
                if rev == self.edit_revision && cached_pos == pos {
                    return res;
                }
            }
        }
        let res = self
            .syntax_provider
            .matching_bracket(&self.buffer, pos)
            .map(|(_, mate)| mate);
        if let Ok(mut cache) = self.bracket_cache.try_borrow_mut() {
            *cache = Some((self.edit_revision, pos, res));
        }
        res
    }

    /// Returns the pinned Sticky Scroll scopes for the current top scroll line.
    ///
    /// Uses plugin-provided sticky scopes if present; otherwise queries the active
    /// [`SyntaxProvider::enclosing_scopes`] automatically (cached per `(edit_revision, logical_top)`).
    pub fn enclosing_scopes_at_scroll(&self) -> Vec<StickyScope> {
        if !self.decorations.sticky_scroll_enabled() {
            return Vec::new();
        }
        let explicit = self.decorations.sticky_scopes();
        if !explicit.is_empty() {
            return explicit.to_vec();
        }
        let effective_lh = self.line_height.max(14.0);
        let first_visible = (self.scroll_top / effective_lh).floor() as usize;
        let logical_top = self
            .display_row_to_logical(first_visible)
            .unwrap_or(first_visible);
        if logical_top == 0 {
            return Vec::new();
        }
        if let Ok(cache) = self.sticky_scope_cache.try_borrow() {
            if let Some((rev, top, ref scopes)) = *cache {
                if rev == self.edit_revision && top == logical_top {
                    return scopes.clone();
                }
            }
        }
        let scopes = self
            .syntax_provider
            .enclosing_scopes(&self.buffer, logical_top);
        if let Ok(mut cache) = self.sticky_scope_cache.try_borrow_mut() {
            *cache = Some((self.edit_revision, logical_top, scopes.clone()));
        }
        scopes
    }

    /// Accesses the active built-in [`SyntaxHighlighter`] if this editor was constructed with one.
    #[cfg(feature = "builtin-syntax")]
    pub fn try_highlighter(&self) -> Option<&SyntaxHighlighter> {
        self.syntax_provider
            .as_any()
            .and_then(|a| a.downcast_ref::<SyntaxHighlighter>())
    }

    /// Accesses the active built-in [`SyntaxHighlighter`].
    ///
    /// Panics if the editor was constructed with [`CodeEditor::new_raw`] or a custom non-builtin
    /// [`SyntaxProvider`]; prefer [`CodeEditor::tokenize_line`] or [`CodeEditor::try_highlighter`]
    /// for provider-agnostic code.
    #[cfg(feature = "builtin-syntax")]
    pub fn highlighter(&self) -> &SyntaxHighlighter {
        self.try_highlighter().expect(
            "CodeEditor does not use builtin SyntaxHighlighter; use tokenize_line() or syntax_provider()",
        )
    }

    /// Mutably accesses the active built-in [`SyntaxHighlighter`].
    #[cfg(feature = "builtin-syntax")]
    pub fn highlighter_mut(&mut self) -> &mut SyntaxHighlighter {
        self.syntax_provider
            .as_any_mut()
            .and_then(|a| a.downcast_mut::<SyntaxHighlighter>())
            .expect(
                "CodeEditor does not use builtin SyntaxHighlighter; use syntax_provider_mut()",
            )
    }

    /// Returns the active built-in [`Language`] enum (defaults to `Language::PlainText` for
    /// custom or raw providers).
    #[cfg(feature = "builtin-syntax")]
    pub fn language(&self) -> Language {
        if let Some(h) = self.try_highlighter() {
            return h.language();
        }
        match self.language_config.id.as_str() {
            "rust" => Language::Rust,
            "javascript" => Language::JavaScript,
            "typescript" => Language::TypeScript,
            "python" => Language::Python,
            "cpp" => Language::Cpp,
            "json" => Language::Json,
            "yaml" => Language::Yaml,
            "toml" => Language::Toml,
            "xml" => Language::XmlSdf,
            "markdown" => Language::Markdown,
            "shell" => Language::Shell,
            "html" => Language::Html,
            other => crate::generic_lang::GenericLang::from_id(other)
                .map(Language::Generic)
                .unwrap_or(Language::PlainText),
        }
    }

    /// Changes the syntax language using the built-in grammar engine and re-parses the rope buffer.
    #[cfg(feature = "builtin-syntax")]
    pub fn set_language(&mut self, language: Language) {
        let config = language.to_language_config();
        let highlighter = SyntaxHighlighter::with_language(language);
        self.set_syntax_provider(config, Box::new(highlighter));
    }

    /// Re-parses the document incrementally with the active [`SyntaxProvider`].
    pub fn reparse(&mut self) {
        let total = self.buffer.line_count();
        self.syntax_provider.reparse_range(&self.buffer, 0, total);
        self.on_buffer_mutated();
    }

    /// Feeds one or more chronological [`TextEditDelta`] records into the active [`SyntaxProvider`],
    /// queues them for external listeners (LSP / Git), and runs localized incremental reparsing.
    pub(super) fn apply_syntax_edits_and_reparse(&mut self, edits: &[TextEditDelta]) {
        if edits.is_empty() {
            return;
        }
        self.edit_revision = self.edit_revision.wrapping_add(1);
        let mut dirty_start = usize::MAX;
        let mut dirty_end = 0usize;
        for edit in edits {
            self.syntax_provider.apply_edit(&self.buffer, edit);
            if self.pending_edit_deltas.len() >= MAX_PENDING_DELTAS {
                self.pending_edit_deltas.drain(..MAX_PENDING_DELTAS / 2);
            }
            self.pending_edit_deltas.push(edit.clone());
            dirty_start = dirty_start.min(edit.start_position.row);
            let row_delta =
                edit.new_end_position.row as isize - edit.old_end_position.row as isize;
            let shifted_end = (dirty_end as isize + row_delta).max(0) as usize;
            dirty_end = shifted_end.max(edit.new_end_position.row.saturating_add(1));
        }
        if dirty_start == usize::MAX {
            dirty_start = 0;
        }
        self.syntax_provider
            .reparse_range(&self.buffer, dirty_start, dirty_end);
        self.on_buffer_mutated_mode(false);
    }

    /// Returns `(line, start_col, end_col)` (char columns) of the navigable symbol, identifier,
    /// or `#include` / `import` path under `pos` for Ctrl/Cmd+hover link affordances.
    pub fn navigable_token_range_at(&self, pos: Position) -> Option<(usize, usize, usize)> {
        let line: String = self.buffer.line(pos.line).map(|l| l.chars().collect())?;
        let chars: Vec<char> = line.chars().collect();
        if pos.col >= chars.len() {
            return None;
        }
        // 1. Quoted / angle-bracket path in an import-like statement.
        let is_open = |c: char| c == '"' || c == '\'' || c == '<';
        let mut open = None;
        for i in (0..=pos.col).rev() {
            if is_open(chars[i]) {
                open = Some(i);
                break;
            }
            if chars[i] == ' ' || chars[i] == ';' {
                break; // Paths contain no spaces.
            }
        }
        if let Some(o) = open {
            let close_ch = if chars[o] == '<' { '>' } else { chars[o] };
            if pos.col > o {
                if let Some(rel) = chars[o + 1..].iter().position(|&c| c == close_ch) {
                    let close = o + 1 + rel;
                    if pos.col < close {
                        let head: String = chars[..o].iter().collect();
                        let head = head.trim();
                        let is_import = ["include", "import", "from", "require", "use", "mod"]
                            .iter()
                            .any(|kw| head.split_whitespace().any(|w| w.trim_start_matches('#') == *kw)
                                || head.ends_with(kw));
                        if is_import && close > o + 1 {
                            return Some((pos.line, o + 1, close));
                        }
                    }
                }
            }
        }
        // 2. Identifier / symbol under the pointer.
        let is_id = |c: char| c.is_alphanumeric() || c == '_';
        if !is_id(chars[pos.col]) {
            return None;
        }
        let mut s = pos.col;
        while s > 0 && is_id(chars[s - 1]) {
            s -= 1;
        }
        let mut e = pos.col + 1;
        while e < chars.len() && is_id(chars[e]) {
            e += 1;
        }
        Some((pos.line, s, e))
    }
}
