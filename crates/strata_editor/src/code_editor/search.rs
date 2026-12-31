//! Find & Replace controller delegation.

use super::CodeEditor;
use crate::cursor::Selection;
use crate::search::SearchMatch;

impl CodeEditor {
    pub fn open_find(&mut self) {
        self.search.open_find();
        if !self.search.query.is_empty() {
            self.search.recompute_matches(&self.buffer);
        }
    }

    pub fn open_replace(&mut self) {
        self.search.open_replace();
        if !self.search.query.is_empty() {
            self.search.recompute_matches(&self.buffer);
        }
    }

    pub fn close_find(&mut self) {
        self.search.close();
    }

    pub fn set_find_query(&mut self, query: impl Into<String>) {
        self.search.set_query(query, &self.buffer);
        if let Some(m) = self.search.active_match().cloned() {
            self.select_search_match(&m);
        }
    }

    pub fn set_replace_text(&mut self, replacement: impl Into<String>) {
        self.search.set_replacement(replacement);
    }

    pub fn find_next(&mut self) -> Option<SearchMatch> {
        if self.search.matches.is_empty() && !self.search.query.is_empty() {
            self.search.recompute_matches(&self.buffer);
        }
        let m = self.search.find_next()?;
        self.select_search_match(&m);
        Some(m)
    }

    pub fn find_prev(&mut self) -> Option<SearchMatch> {
        if self.search.matches.is_empty() && !self.search.query.is_empty() {
            self.search.recompute_matches(&self.buffer);
        }
        let m = self.search.find_prev()?;
        self.select_search_match(&m);
        Some(m)
    }

    pub fn replace_current(&mut self) -> bool {
        if self.read_only {
            return false;
        }
        let mut search = std::mem::take(&mut self.search);
        let replaced = search.replace_current(self);
        self.search = search;
        if let Some(m) = self.search.active_match().cloned() {
            self.select_search_match(&m);
        }
        replaced
    }

    pub fn replace_all(&mut self) -> usize {
        if self.read_only {
            return 0;
        }
        let mut search = std::mem::take(&mut self.search);
        let count = search.replace_all(self);
        self.search = search;
        count
    }

    fn select_search_match(&mut self, m: &SearchMatch) {
        self.cursors.set_single(m.start);
        self.cursors.all_mut()[0] = Selection::range(m.start, m.end);
        self.ensure_line_visible(m.start.line);
    }
}
