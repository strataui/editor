//! High-level editing commands: comments, indentation, line moves, whitespace cleanup, and Emmet expansion.

use super::CodeEditor;
use crate::cursor::{MultiCursor, Position, Selection};

impl CodeEditor {
    /// Toggles single-line comments across all lines touched by active selections,
    /// driven 100% by `LanguageConfig::line_comment` (falling back to `block_comment` if
    /// `line_comment` is `None`). Uses minimum common indentation across non-empty lines
    /// and preserves active cursor positions.
    pub fn toggle_line_comment(&mut self) {
        if self.read_only {
            return;
        }
        let Some(prefix_owned) = self.language_config.line_comment.clone() else {
            if self.language_config.block_comment.is_some() {
                self.toggle_block_comment();
            }
            return;
        };
        let prefix = prefix_owned.as_str();
        let mut lines: Vec<usize> = Vec::new();
        for sel in self.cursors.all() {
            let (s, e) = sel.ordered_range();
            let last_line = if e.line > s.line && e.col == 0 {
                e.line - 1
            } else {
                e.line
            };
            for line in s.line..=last_line {
                if !lines.contains(&line) {
                    lines.push(line);
                }
            }
        }
        if lines.is_empty() {
            return;
        }
        lines.sort_unstable();

        let non_empty_lines: Vec<usize> = lines
            .iter()
            .copied()
            .filter(|&l| {
                self.buffer
                    .line(l)
                    .map(|txt| !txt.trim().is_empty())
                    .unwrap_or(false)
            })
            .collect();

        let target_lines = if non_empty_lines.is_empty() {
            lines.clone()
        } else {
            non_empty_lines
        };

        let all_commented = target_lines.iter().all(|&l| {
            self.buffer
                .line(l)
                .map(|txt| txt.trim_start().starts_with(prefix))
                .unwrap_or(true)
        });

        let min_indent = target_lines
            .iter()
            .filter_map(|&l| self.buffer.line(l))
            .map(|txt| txt.chars().take_while(|c| *c == ' ' || *c == '\t').count())
            .min()
            .unwrap_or(0);

        let before_sels = self.cursors.all().to_vec();
        let mut edits = Vec::new();
        let mut line_deltas: Vec<(usize, usize, isize)> = Vec::new();
        let prefix_chars = prefix.chars().count();

        for line in target_lines {
            let Some(txt) = self.buffer.line(line) else {
                continue;
            };
            let indent = txt.chars().take_while(|c| *c == ' ' || *c == '\t').count();
            if all_commented {
                let after_indent: String = txt.chars().skip(indent).collect();
                if let Some(rest) = after_indent.strip_prefix(prefix) {
                    let remove_len = if rest.starts_with(' ') {
                        prefix_chars + 1
                    } else {
                        prefix_chars
                    };
                    edits.push((
                        Position::new(line, indent),
                        Position::new(line, indent + remove_len),
                        String::new(),
                    ));
                    line_deltas.push((line, indent, -(remove_len as isize)));
                }
            } else {
                let insert_col = min_indent.min(txt.chars().count());
                let insert_str = format!("{prefix} ");
                let delta = insert_str.chars().count() as isize;
                edits.push((
                    Position::new(line, insert_col),
                    Position::new(line, insert_col),
                    insert_str,
                ));
                line_deltas.push((line, insert_col, delta));
            }
        }
        if edits.is_empty() {
            return;
        }
        self.replace_ranges_atomic(edits);

        // Restore cursor selections shifted cleanly by per-line comment deltas.
        let adjust_pos = |pos: Position| -> Position {
            if let Some(&(_, col_at, delta)) = line_deltas.iter().find(|&&(l, _, _)| l == pos.line)
            {
                let new_col = if pos.col >= col_at {
                    (pos.col as isize + delta).max(col_at as isize) as usize
                } else {
                    pos.col
                };
                Position::new(pos.line, new_col.min(self.buffer.line_len(pos.line)))
            } else {
                pos
            }
        };
        let adjusted: Vec<Selection> = before_sels
            .into_iter()
            .map(|sel| Selection::range(adjust_pos(sel.anchor), adjust_pos(sel.focus)))
            .collect();
        self.cursors = MultiCursor::from_selections(adjusted);
    }

    /// Toggles block comments (`/* ... */`, `<!-- ... -->`, etc.) across active selections,
    /// driven 100% by `LanguageConfig::block_comment`.
    pub fn toggle_block_comment(&mut self) {
        if self.read_only {
            return;
        }
        let Some((open, close)) = self.language_config.block_comment.clone() else {
            return;
        };
        let open_chars = open.chars().count();
        let close_chars = close.chars().count();
        let sels = self.cursors.selections_descending();
        let mut edits = Vec::new();
        let mut final_caret: Option<Position> = None;

        for sel in sels {
            let (s, e) = sel.ordered_range();
            if s != e {
                let selected =
                    crate::clipboard::ClipboardBridge::from_selection(&self.buffer, sel).plain_text;
                let trimmed = selected.trim();
                if trimmed.starts_with(&open)
                    && trimmed.ends_with(&close)
                    && trimmed.len() >= open.len() + close.len()
                {
                    let inner_raw = &trimmed[open.len()..trimmed.len() - close.len()];
                    let unwrapped = inner_raw
                        .strip_prefix(' ')
                        .unwrap_or(inner_raw)
                        .strip_suffix(' ')
                        .unwrap_or_else(|| inner_raw.strip_prefix(' ').unwrap_or(inner_raw));
                    edits.push((s, e, unwrapped.to_string()));
                } else {
                    edits.push((s, e, format!("{open} {selected} {close}")));
                }
            } else if let Some(line_str) = self.buffer.line(s.line) {
                let trimmed = line_str.trim();
                let indent = line_str
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .count();
                let line_len = line_str.chars().count();
                if trimmed.is_empty() {
                    edits.push((s, s, format!("{open}  {close}")));
                    final_caret = Some(Position::new(s.line, s.col + open_chars + 1));
                } else if trimmed.starts_with(&open)
                    && trimmed.ends_with(&close)
                    && trimmed.len() >= open.len() + close.len()
                {
                    let inner_raw = &trimmed[open.len()..trimmed.len() - close.len()];
                    let unwrapped = inner_raw
                        .strip_prefix(' ')
                        .unwrap_or(inner_raw)
                        .strip_suffix(' ')
                        .unwrap_or_else(|| inner_raw.strip_prefix(' ').unwrap_or(inner_raw));
                    edits.push((
                        Position::new(s.line, indent),
                        Position::new(s.line, line_len),
                        unwrapped.to_string(),
                    ));
                } else {
                    let _ = close_chars;
                    edits.push((
                        Position::new(s.line, indent),
                        Position::new(s.line, line_len),
                        format!("{open} {trimmed} {close}"),
                    ));
                }
            }
        }
        if !edits.is_empty() {
            self.replace_ranges_atomic(edits);
            if let Some(caret) = final_caret {
                self.cursors.set_single(caret);
            }
        }
    }

    /// Indents selected lines by one indent unit (`tab_size` spaces or `\t`),
    /// or inserts an indent unit at collapsed carets.
    pub fn indent_selection(&mut self) {
        if self.read_only {
            return;
        }
        let unit = self.indent_unit();
        let has_multiline = self
            .cursors
            .all()
            .iter()
            .any(|s| s.anchor.line != s.focus.line);
        if !has_multiline && self.cursors.all().iter().all(|s| s.is_collapsed()) {
            self.insert_text(&unit);
            return;
        }

        let mut lines = Vec::new();
        for sel in self.cursors.all() {
            let (s, e) = sel.ordered_range();
            let last_line = if e.line > s.line && e.col == 0 {
                e.line - 1
            } else {
                e.line
            };
            for line in s.line..=last_line {
                if !lines.contains(&line) {
                    lines.push(line);
                }
            }
        }
        let edits: Vec<(Position, Position, String)> = lines
            .into_iter()
            .map(|l| (Position::new(l, 0), Position::new(l, 0), unit.clone()))
            .collect();
        self.replace_ranges_atomic(edits);
    }

    /// Outdents selected lines by removing up to `tab_size` leading spaces (or one leading `\t`).
    pub fn outdent_selection(&mut self) {
        if self.read_only {
            return;
        }
        let mut lines = Vec::new();
        for sel in self.cursors.all() {
            let (s, e) = sel.ordered_range();
            let last_line = if e.line > s.line && e.col == 0 {
                e.line - 1
            } else {
                e.line
            };
            for line in s.line..=last_line {
                if !lines.contains(&line) {
                    lines.push(line);
                }
            }
        }
        let mut edits = Vec::new();
        for line in lines {
            let Some(txt) = self.buffer.line(line) else {
                continue;
            };
            if txt.starts_with('\t') {
                edits.push((
                    Position::new(line, 0),
                    Position::new(line, 1),
                    String::new(),
                ));
            } else {
                let leading_spaces = txt.chars().take_while(|&c| c == ' ').count();
                let remove = leading_spaces.min(self.tab_size.max(1));
                if remove > 0 {
                    edits.push((
                        Position::new(line, 0),
                        Position::new(line, remove),
                        String::new(),
                    ));
                }
            }
        }
        self.replace_ranges_atomic(edits);
    }

    /// Moves selected lines (or current line) up by one line (`Alt+Up`).
    pub fn move_line_up(&mut self) {
        if self.read_only {
            return;
        }
        let sel = *self.cursors.primary();
        let (s, e) = sel.ordered_range();
        let first_line = s.line;
        let last_line = if e.line > s.line && e.col == 0 {
            e.line - 1
        } else {
            e.line
        };
        if first_line == 0 {
            return;
        }
        let above = self
            .buffer
            .line(first_line - 1)
            .unwrap_or("")
            .to_string();
        let mut block = Vec::with_capacity(last_line - first_line + 1);
        for l in first_line..=last_line {
            block.push(self.buffer.line(l).unwrap_or("").to_string());
        }
        block.push(above);
        let replacement = block.join("\n");
        let end_col = self.buffer.line_len(last_line);
        self.replace_range(
            Position::new(first_line - 1, 0),
            Position::new(last_line, end_col),
            &replacement,
        );
        self.cursors.set_single(Position::new(
            sel.focus.line.saturating_sub(1),
            sel.focus.col,
        ));
        if !sel.is_collapsed() {
            self.cursors.all_mut()[0] = Selection::range(
                Position::new(sel.anchor.line.saturating_sub(1), sel.anchor.col),
                Position::new(sel.focus.line.saturating_sub(1), sel.focus.col),
            );
        }
        self.ensure_cursor_visible();
    }

    /// Moves selected lines (or current line) down by one line (`Alt+Down`).
    pub fn move_line_down(&mut self) {
        if self.read_only {
            return;
        }
        let sel = *self.cursors.primary();
        let (s, e) = sel.ordered_range();
        let first_line = s.line;
        let last_line = if e.line > s.line && e.col == 0 {
            e.line - 1
        } else {
            e.line
        };
        if last_line + 1 >= self.buffer.line_count() {
            return;
        }
        let below = self
            .buffer
            .line(last_line + 1)
            .unwrap_or("")
            .to_string();
        let mut block = Vec::with_capacity(last_line - first_line + 2);
        block.push(below);
        for l in first_line..=last_line {
            block.push(self.buffer.line(l).unwrap_or("").to_string());
        }
        let replacement = block.join("\n");
        let end_col = self.buffer.line_len(last_line + 1);
        self.replace_range(
            Position::new(first_line, 0),
            Position::new(last_line + 1, end_col),
            &replacement,
        );
        self.cursors
            .set_single(Position::new(sel.focus.line + 1, sel.focus.col));
        if !sel.is_collapsed() {
            self.cursors.all_mut()[0] = Selection::range(
                Position::new(sel.anchor.line + 1, sel.anchor.col),
                Position::new(sel.focus.line + 1, sel.focus.col),
            );
        }
        self.ensure_cursor_visible();
    }

    /// Copies selected lines (or current line) above (`Ctrl+Shift+Alt+Up`).
    pub fn copy_line_up(&mut self) {
        if self.read_only {
            return;
        }
        let sel = *self.cursors.primary();
        let (s, e) = sel.ordered_range();
        let first_line = s.line;
        let last_line = if e.line > s.line && e.col == 0 {
            e.line - 1
        } else {
            e.line
        };
        let mut block = Vec::with_capacity(last_line - first_line + 1);
        for l in first_line..=last_line {
            block.push(self.buffer.line(l).unwrap_or("").to_string());
        }
        let insert = format!("{}\n", block.join("\n"));
        self.replace_range(
            Position::new(first_line, 0),
            Position::new(first_line, 0),
            &insert,
        );
        self.cursors.set_single(sel.focus);
        if !sel.is_collapsed() {
            self.cursors.all_mut()[0] = sel;
        }
        self.ensure_cursor_visible();
    }

    /// Copies selected lines (or current line) below (`Ctrl+Shift+Alt+Down`).
    pub fn copy_line_down(&mut self) {
        if self.read_only {
            return;
        }
        let sel = *self.cursors.primary();
        let (s, e) = sel.ordered_range();
        let first_line = s.line;
        let last_line = if e.line > s.line && e.col == 0 {
            e.line - 1
        } else {
            e.line
        };
        let span = last_line - first_line + 1;
        let mut block = Vec::with_capacity(span);
        for l in first_line..=last_line {
            block.push(self.buffer.line(l).unwrap_or("").to_string());
        }
        let end_col = self.buffer.line_len(last_line);
        let insert = format!("\n{}", block.join("\n"));
        self.replace_range(
            Position::new(last_line, end_col),
            Position::new(last_line, end_col),
            &insert,
        );
        self.cursors
            .set_single(Position::new(sel.focus.line + span, sel.focus.col));
        if !sel.is_collapsed() {
            self.cursors.all_mut()[0] = Selection::range(
                Position::new(sel.anchor.line + span, sel.anchor.col),
                Position::new(sel.focus.line + span, sel.focus.col),
            );
        }
        self.ensure_cursor_visible();
    }

    /// Duplicates the active selection(s) inline, or duplicates the current line if collapsed.
    pub fn duplicate_selection(&mut self) {
        if self.read_only {
            return;
        }
        if self.cursors.all().iter().all(|s| s.is_collapsed()) {
            self.copy_line_down();
            return;
        }
        let mut edits = Vec::new();
        for &sel in self.cursors.all() {
            if !sel.is_collapsed() {
                let (_, end) = sel.ordered_range();
                let text =
                    crate::clipboard::ClipboardBridge::from_selection(&self.buffer, sel).plain_text;
                edits.push((end, end, text));
            }
        }
        self.replace_ranges_atomic(edits);
        self.ensure_cursor_visible();
    }

    /// Deletes the line(s) touched by active cursors (`Ctrl+Shift+K`).
    pub fn delete_line(&mut self) {
        if self.read_only {
            return;
        }
        let mut lines = Vec::new();
        for sel in self.cursors.all() {
            let (s, e) = sel.ordered_range();
            let last_line = if e.line > s.line && e.col == 0 {
                e.line - 1
            } else {
                e.line
            };
            for line in s.line..=last_line {
                if !lines.contains(&line) {
                    lines.push(line);
                }
            }
        }
        if lines.is_empty() {
            return;
        }
        lines.sort_unstable();
        let line_count = self.buffer.line_count();
        let first = lines[0];
        let last = *lines.last().unwrap_or(&first);
        let focus_col = self.cursors.primary().focus.col;

        if last + 1 < line_count {
            self.replace_range(Position::new(first, 0), Position::new(last + 1, 0), "");
            let target_line = first.min(self.buffer.line_count().saturating_sub(1));
            self.cursors.set_single(Position::new(
                target_line,
                focus_col.min(self.buffer.line_len(target_line)),
            ));
        } else if first > 0 {
            let prev_len = self.buffer.line_len(first - 1);
            let last_len = self.buffer.line_len(last);
            self.replace_range(
                Position::new(first - 1, prev_len),
                Position::new(last, last_len),
                "",
            );
            let target_line = (first - 1).min(self.buffer.line_count().saturating_sub(1));
            self.cursors.set_single(Position::new(
                target_line,
                focus_col.min(self.buffer.line_len(target_line)),
            ));
        } else {
            let last_len = self.buffer.line_len(last);
            self.replace_range(Position::new(0, 0), Position::new(last, last_len), "");
            self.cursors.set_single(Position::ZERO);
        }
        self.ensure_cursor_visible();
    }

    /// Inserts a blank indented line below the current line (`Ctrl+Enter`).
    pub fn insert_line_below(&mut self) {
        if self.read_only {
            return;
        }
        let line = self.cursors.primary().focus.line;
        let len = self.buffer.line_len(line);
        self.cursors.set_single(Position::new(line, len));
        self.insert_newline();
        self.ensure_cursor_visible();
    }

    /// Inserts a blank indented line above the current line (`Ctrl+Shift+Enter`).
    pub fn insert_line_above(&mut self) {
        if self.read_only {
            return;
        }
        let line = self.cursors.primary().focus.line;
        let indent: String = self
            .buffer
            .line(line)
            .unwrap_or("")
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let insert_col = indent.chars().count();
        self.replace_range(
            Position::new(line, 0),
            Position::new(line, 0),
            &format!("{indent}\n"),
        );
        self.cursors.set_single(Position::new(line, insert_col));
        self.ensure_cursor_visible();
    }

    /// Deletes one word to the left of every cursor (`Ctrl+Backspace`).
    pub fn delete_word_left(&mut self) {
        if self.read_only {
            return;
        }
        if self.cursors.all().iter().any(|s| !s.is_collapsed()) {
            self.delete_backwards();
            return;
        }
        self.move_word_left(true);
        self.delete_backwards();
    }

    /// Deletes one word to the right of every cursor (`Ctrl+Delete`).
    pub fn delete_word_right(&mut self) {
        if self.read_only {
            return;
        }
        if self.cursors.all().iter().any(|s| !s.is_collapsed()) {
            self.delete_forward();
            return;
        }
        self.move_word_right(true);
        self.delete_forward();
    }

    /// Removes trailing spaces and tabs from every line in the buffer as one undo transaction.
    pub fn trim_trailing_whitespace(&mut self) -> usize {
        if self.read_only {
            return 0;
        }
        let mut edits = Vec::new();
        for line_idx in 0..self.buffer.line_count() {
            if let Some(line) = self.buffer.line(line_idx) {
                let len = line.chars().count();
                let trimmed = line.trim_end_matches([' ', '\t']).chars().count();
                if trimmed < len {
                    edits.push((
                        Position::new(line_idx, trimmed),
                        Position::new(line_idx, len),
                        String::new(),
                    ));
                }
            }
        }
        let count = edits.len();
        if !edits.is_empty() {
            self.replace_ranges_atomic(edits);
        }
        count
    }

    /// Converts leading indentation across the whole document between Spaces and Tabs.
    pub fn convert_indentation(&mut self, to_spaces: bool) -> usize {
        if self.read_only {
            return 0;
        }
        self.insert_spaces = to_spaces;
        let tab_sz = self.tab_size.max(1);
        let mut edits = Vec::new();
        for line_idx in 0..self.buffer.line_count() {
            let Some(line) = self.buffer.line(line_idx) else {
                continue;
            };
            let leading: String = line
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            if leading.is_empty() {
                continue;
            }
            let leading_chars = leading.chars().count();
            let visual_spaces: usize = leading
                .chars()
                .map(|c| if c == '\t' { tab_sz } else { 1 })
                .sum();
            let replacement = if to_spaces {
                " ".repeat(visual_spaces)
            } else {
                let tabs = visual_spaces / tab_sz;
                let rem = visual_spaces % tab_sz;
                format!("{}{}", "\t".repeat(tabs), " ".repeat(rem))
            };
            if replacement != leading {
                edits.push((
                    Position::new(line_idx, 0),
                    Position::new(line_idx, leading_chars),
                    replacement,
                ));
            }
        }
        let count = edits.len();
        if !edits.is_empty() {
            self.replace_ranges_atomic(edits);
        }
        count
    }

    /// Expands a basic Emmet abbreviation immediately before the primary cursor
    /// (e.g. `div.card#hero`, `ul>li*3`, `span.badge`). Returns `true` if expanded.
    pub fn expand_emmet_abbreviation(&mut self) -> bool {
        if self.read_only {
            return false;
        }
        let focus = self.cursors.primary().focus;
        let Some(line) = self.buffer.line(focus.line) else {
            return false;
        };
        let chars: Vec<char> = line.chars().collect();
        let end = focus.col.min(chars.len());
        let mut start = end;
        while start > 0 && !chars[start - 1].is_whitespace() {
            start -= 1;
        }
        if start == end {
            return false;
        }
        let abbr: String = chars[start..end].iter().collect();
        let Some(expanded) = expand_emmet_expr(&abbr) else {
            return false;
        };
        let new_end = self.replace_range(
            Position::new(focus.line, start),
            Position::new(focus.line, end),
            &expanded,
        );
        self.cursors.set_single(new_end);
        self.ensure_cursor_visible();
        true
    }
}

fn expand_emmet_expr(expr: &str) -> Option<String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed == "!" {
        return Some(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n    <meta charset=\"UTF-8\">\n    <title>Document</title>\n</head>\n<body>\n    \n</body>\n</html>"
                .to_string(),
        );
    }
    let parts: Vec<&str> = trimmed.split('>').collect();
    if parts.iter().any(|p| p.is_empty()) {
        return None;
    }
    expand_emmet_chain(&parts)
}

fn expand_emmet_chain(parts: &[&str]) -> Option<String> {
    let head = parts.first()?;
    let (atom, repeat) = if let Some((left, count_str)) = head.rsplit_once('*') {
        let count = count_str.parse::<usize>().ok()?.clamp(1, 32);
        (left, count)
    } else {
        (*head, 1)
    };
    let mut tag = String::new();
    let mut id: Option<String> = None;
    let mut classes: Vec<String> = Vec::new();
    let mut mode = 0u8; // 0 = tag, 1 = class, 2 = id
    let mut cur = String::new();
    let flush = |mode: u8,
                 cur: &mut String,
                 tag: &mut String,
                 id: &mut Option<String>,
                 classes: &mut Vec<String>| {
        if cur.is_empty() {
            return;
        }
        let val = std::mem::take(cur);
        match mode {
            0 => *tag = val,
            1 => classes.push(val),
            2 => *id = Some(val),
            _ => {}
        }
    };
    for ch in atom.chars() {
        match ch {
            '.' => {
                flush(mode, &mut cur, &mut tag, &mut id, &mut classes);
                mode = 1;
            }
            '#' => {
                flush(mode, &mut cur, &mut tag, &mut id, &mut classes);
                mode = 2;
            }
            c if c.is_ascii_alphanumeric() || c == '-' || c == '_' => cur.push(c),
            _ => return None,
        }
    }
    flush(mode, &mut cur, &mut tag, &mut id, &mut classes);
    if tag.is_empty() {
        if id.is_some() || !classes.is_empty() {
            tag = "div".to_string();
        } else {
            return None;
        }
    }
    if !tag.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut attrs = String::new();
    if let Some(id_val) = id {
        attrs.push_str(&format!(" id=\"{id_val}\""));
    }
    if !classes.is_empty() {
        attrs.push_str(&format!(" class=\"{}\"", classes.join(" ")));
    }
    let inner = if parts.len() > 1 {
        expand_emmet_chain(&parts[1..])?
    } else {
        String::new()
    };
    let single = format!("<{tag}{attrs}>{inner}</{tag}>");
    if repeat == 1 {
        Some(single)
    } else {
        Some(vec![single; repeat].join("\n"))
    }
}
