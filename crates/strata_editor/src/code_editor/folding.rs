//! Code folding cache, toggle/fold-all actions, and logical-to-display line mapping.

use super::CodeEditor;
use crate::language::FoldRange;

impl CodeEditor {
    /// Ensures structural fold ranges are computed and cached for the current buffer state.
    pub fn ensure_folds_cached(&mut self) -> &[FoldRange] {
        if !self.folds_valid {
            self.cached_folds = self.syntax_provider.fold_ranges(&self.buffer);
            self.cached_fold_starts.clear();
            for f in &self.cached_folds {
                if f.end_line > f.start_line {
                    self.cached_fold_starts.insert(f.start_line);
                }
            }
            self.folds_valid = true;
            // Prune stale folded line indices that no longer correspond to a fold start.
            self.folded_lines
                .retain(|line| self.cached_fold_starts.contains(line));
        }
        &self.cached_folds
    }

    /// O(1) check whether `line` begins a foldable region.
    pub fn is_fold_start(&self, line: usize) -> bool {
        if self.folds_valid {
            self.cached_fold_starts.contains(&line)
        } else {
            self.fold_ranges()
                .iter()
                .any(|f| f.start_line == line && f.end_line > f.start_line)
        }
    }

    /// Returns all structural fold ranges for the current document (using cache when valid).
    pub fn fold_ranges(&self) -> Vec<FoldRange> {
        if self.folds_valid {
            self.cached_folds.clone()
        } else {
            self.syntax_provider.fold_ranges(&self.buffer)
        }
    }

    /// Toggles code folding on the specified line.
    pub fn toggle_fold(&mut self, line: usize) {
        if let Some(pos) = self.folded_lines.iter().position(|&l| l == line) {
            self.folded_lines.remove(pos);
        } else {
            self.folded_lines.push(line);
        }
    }

    /// Toggles folding at `line` only if `line` starts a foldable range; returns `true` if toggled.
    pub fn toggle_fold_at(&mut self, line: usize) -> bool {
        let is_fold_start = self
            .ensure_folds_cached()
            .iter()
            .any(|f| f.start_line == line && f.end_line > f.start_line);
        if !is_fold_start {
            return false;
        }
        self.toggle_fold(line);
        true
    }

    /// Collapses every foldable block in the document.
    pub fn fold_all(&mut self) {
        let starts: Vec<usize> = self
            .ensure_folds_cached()
            .iter()
            .filter(|f| f.end_line > f.start_line)
            .map(|f| f.start_line)
            .collect();
        self.folded_lines = starts;
        self.folded_lines.sort_unstable();
        self.folded_lines.dedup();
    }

    /// Expands all folded regions in the document.
    pub fn unfold_all(&mut self) {
        self.folded_lines.clear();
    }

    /// Checks if the line is currently folded.
    pub fn is_folded(&self, line: usize) -> bool {
        self.folded_lines.contains(&line)
    }

    /// If `line` is currently folded, returns the number of hidden lines beneath it.
    pub fn folded_hidden_count(&self, line: usize) -> Option<usize> {
        if !self.is_folded(line) {
            return None;
        }
        let folds = self.fold_ranges();
        folds
            .iter()
            .filter(|f| f.start_line == line && f.end_line > line)
            .map(|f| f.end_line - f.start_line)
            .max()
    }

    /// Returns the ordered list of visible 0-indexed logical line numbers after skipping
    /// lines concealed inside collapsed fold regions.
    /// O(1) count of visible (unfolded) lines when no folds are collapsed.
    pub fn visible_line_count(&self) -> usize {
        if self.folded_lines.is_empty() {
            return self.buffer.line_count();
        }
        self.visible_logical_lines().len()
    }

    /// Returns only the visible logical line indices in `[start_row..end_row]` without allocating
    /// a full-document `Vec<usize>` when no folds are collapsed.
    pub fn visible_logical_slice(&self, start_row: usize, end_row: usize) -> Vec<usize> {
        if self.folded_lines.is_empty() {
            let total = self.buffer.line_count();
            let s = start_row.min(total);
            let e = end_row.min(total);
            return (s..e).collect();
        }
        let all = self.visible_logical_lines();
        let s = start_row.min(all.len());
        let e = end_row.min(all.len());
        all[s..e].to_vec()
    }

    pub fn visible_logical_lines(&self) -> Vec<usize> {
        let total = self.buffer.line_count();
        if self.folded_lines.is_empty() {
            return (0..total).collect();
        }
        let folds = self.fold_ranges();
        let mut collapsed_spans: Vec<(usize, usize)> = folds
            .iter()
            .filter(|f| self.folded_lines.contains(&f.start_line) && f.end_line > f.start_line)
            .map(|f| (f.start_line + 1, f.end_line.min(total.saturating_sub(1))))
            .collect();
        if collapsed_spans.is_empty() {
            return (0..total).collect();
        }
        collapsed_spans.sort_unstable_by_key(|&(s, _)| s);

        let mut visible = Vec::with_capacity(total);
        let mut line = 0usize;
        let mut span_idx = 0usize;
        while line < total {
            while span_idx < collapsed_spans.len() && collapsed_spans[span_idx].1 < line {
                span_idx += 1;
            }
            if span_idx < collapsed_spans.len()
                && line >= collapsed_spans[span_idx].0
                && line <= collapsed_spans[span_idx].1
            {
                line = collapsed_spans[span_idx].1 + 1;
                continue;
            }
            visible.push(line);
            line += 1;
        }
        visible
    }

    /// Maps a 0-indexed logical line number to its visible display row index (or `None` if hidden inside a fold).
    pub fn logical_to_display_row(&self, logical_line: usize) -> Option<usize> {
        if self.folded_lines.is_empty() {
            return (logical_line < self.buffer.line_count()).then_some(logical_line);
        }
        let visible = self.visible_logical_lines();
        visible.binary_search(&logical_line).ok()
    }

    /// Maps a visible display row index back to its 0-indexed logical line number.
    pub fn display_row_to_logical(&self, display_row: usize) -> Option<usize> {
        if self.folded_lines.is_empty() {
            return (display_row < self.buffer.line_count()).then_some(display_row);
        }
        let visible = self.visible_logical_lines();
        visible.get(display_row).copied()
    }
}
