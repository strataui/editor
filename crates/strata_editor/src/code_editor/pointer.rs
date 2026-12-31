//! Pointer press/drag/release gestures, wheel scrolling, and minimap scrubbing.

use super::{CodeEditor, MultiCursorModifier, PointerDragMode};
use crate::cursor::{MultiCursor, Position, Selection};
use crate::minimap::{minimap_y_to_scroll_top, MinimapConfig};

impl CodeEditor {
    /// Full pointer press handler supporting single/double/triple-click streaks, Double-Click + Drag,
    /// Triple-Click + Drag, configurable `Alt+Click` / `Ctrl+Click` multi-cursor add & toggle-remove,
    /// `Shift+Alt+Drag` rectangular Column Box selection, and right-click cursor placement.
    #[allow(clippy::too_many_arguments)]
    pub fn handle_pointer_down_ex(
        &mut self,
        rel_x: f32,
        rel_y: f32,
        detail: i32,
        alt_key: bool,
        shift_key: bool,
        ctrl_or_meta: bool,
        button: i16,
        gutter_width: f32,
    ) {
        let before = self.cursors.all().to_vec();
        self.decorations.completion.close();
        self.handle_pointer_down_ex_inner(
            rel_x, rel_y, detail, alt_key, shift_key, ctrl_or_meta, button, gutter_width,
        );
        let after = self.cursors.all().to_vec();
        self.history.record_selection_change(before, after);
    }

    fn handle_pointer_down_ex_inner(
        &mut self,
        rel_x: f32,
        rel_y: f32,
        detail: i32,
        alt_key: bool,
        shift_key: bool,
        ctrl_or_meta: bool,
        button: i16,
        gutter_width: f32,
    ) {
        let pos = self.position_from_point(rel_x, rel_y, gutter_width);

        // Right-click moves caret only if clicking outside existing selections; never starts drag.
        if button == 2 {
            self.is_pointer_dragging = false;
            let inside_existing = self
                .cursors
                .all()
                .iter()
                .any(|s| !s.is_collapsed() && s.contains(pos));
            if !inside_existing {
                self.cursors.set_single(pos);
            }
            return;
        }

        // Defense-in-depth multi-click streak tracking when host supplies detail <= 1.
        let now = std::time::Instant::now();
        let effective_detail = if detail >= 2 {
            self.last_pointer_click = Some((now, rel_x, rel_y, detail));
            detail
        } else {
            let streak = match self.last_pointer_click {
                Some((prev_t, prev_x, prev_y, prev_streak))
                    if now.duration_since(prev_t).as_millis() <= 450
                        && (rel_x - prev_x).abs() <= 6.0
                        && (rel_y - prev_y).abs() <= 6.0 =>
                {
                    if prev_streak >= 3 {
                        1
                    } else {
                        prev_streak + 1
                    }
                }
                _ => 1,
            };
            self.last_pointer_click = Some((now, rel_x, rel_y, streak));
            streak
        };

        let is_multi_cursor_click = match self.multi_cursor_modifier {
            MultiCursorModifier::Alt => alt_key && !shift_key && !ctrl_or_meta,
            MultiCursorModifier::CtrlCmd => ctrl_or_meta && !shift_key && !alt_key,
        };
        let is_column_drag =
            (alt_key && shift_key) || (self.column_selection_mode && !is_multi_cursor_click);

        self.selection_expansion_stack.clear();

        if effective_detail >= 3 {
            self.is_pointer_dragging = true;
            self.drag_mode = PointerDragMode::Line {
                origin_line: pos.line,
            };
            self.select_line(pos.line);
        } else if effective_detail == 2 {
            self.is_pointer_dragging = true;
            let (ws, we) = self.word_bounds_at(pos);
            self.drag_mode = PointerDragMode::Word {
                origin_start: ws,
                origin_end: we,
            };
            self.cursors.set_single(ws);
            self.cursors.all_mut()[0] = Selection::range(ws, we);
        } else if is_column_drag {
            self.is_pointer_dragging = true;
            self.drag_mode = PointerDragMode::Column { origin: pos };
            self.cursors.set_single(pos);
        } else if is_multi_cursor_click {
            self.is_pointer_dragging = false;
            self.drag_mode = PointerDragMode::Char;
            // Toggle off an existing cursor at `pos` when multiple cursors exist; otherwise add one.
            if self.cursors.count() > 1 {
                if let Some(idx) = self
                    .cursors
                    .all()
                    .iter()
                    .position(|s| s.is_collapsed() && s.focus == pos)
                {
                    let mut remaining = self.cursors.all().to_vec();
                    remaining.remove(idx);
                    self.cursors = MultiCursor::from_selections(remaining);
                    return;
                }
            }
            self.cursors.add_cursor(pos);
        } else if shift_key {
            self.is_pointer_dragging = true;
            self.drag_mode = PointerDragMode::Char;
            let anchor = self.cursors.primary().anchor;
            self.cursors.set_single(anchor);
            self.cursors.all_mut()[0] = Selection::range(anchor, pos);
        } else {
            self.is_pointer_dragging = true;
            self.drag_mode = PointerDragMode::Char;
            self.cursors.set_single(pos);
        }
    }

    /// Backwards-compatible pointer press handler inside the code viewport (click, Shift+click,
    /// Alt+click multi-cursor, double-click word selection, triple-click line selection).
    pub fn handle_pointer_down(
        &mut self,
        rel_x: f32,
        rel_y: f32,
        detail: i32,
        alt_key: bool,
        shift_key: bool,
        gutter_width: f32,
    ) {
        self.handle_pointer_down_ex(
            rel_x,
            rel_y,
            detail,
            alt_key,
            shift_key,
            false,
            0,
            gutter_width,
        );
    }

    /// Extends the active selection while dragging the pointer according to `self.drag_mode`
    /// (`Char`, `Word`, `Line`, or rectangular `Column`), with viewport-edge auto-scrolling.
    ///
    /// Returns `true` only when the selection or scroll position actually changed, so callers
    /// can skip a repaint for sub-cell pointer movement.
    pub fn handle_pointer_drag(&mut self, rel_x: f32, rel_y: f32, gutter_width: f32) -> bool {
        if !self.is_pointer_dragging {
            return false;
        }
        let prev_scroll = self.scroll_top;
        let prev_sels = self.cursors.all().to_vec();
        self.apply_pointer_drag(rel_x, rel_y, gutter_width);
        let new_sels = self.cursors.all().to_vec();
        self.history.record_selection_change(prev_sels.clone(), new_sels);
        (self.scroll_top - prev_scroll).abs() > f32::EPSILON || self.cursors.all() != prev_sels.as_slice()
    }

    fn apply_pointer_drag(&mut self, rel_x: f32, rel_y: f32, gutter_width: f32) {
        // Auto-scroll smoothly when dragging above or below viewport bounds.
        if rel_y < 0.0 {
            self.scroll_by(-(-rel_y).min(self.line_height * 2.0));
        } else if rel_y > self.viewport_height {
            self.scroll_by((rel_y - self.viewport_height).min(self.line_height * 2.0));
        }

        let pos = self.position_from_point(rel_x, rel_y, gutter_width);
        match self.drag_mode {
            PointerDragMode::Char => {
                let anchor = self.cursors.primary().anchor;
                self.cursors.set_single(anchor);
                self.cursors.all_mut()[0] = Selection::range(anchor, pos);
            }
            PointerDragMode::Word {
                origin_start,
                origin_end,
            } => {
                let (ws, we) = self.word_bounds_at(pos);
                let sel = if pos < origin_start {
                    Selection::range(origin_end, ws)
                } else if pos > origin_end {
                    Selection::range(origin_start, we)
                } else {
                    Selection::range(origin_start, origin_end)
                };
                self.cursors.set_single(sel.anchor);
                self.cursors.all_mut()[0] = sel;
            }
            PointerDragMode::Line { origin_line } => {
                let origin_len = self.buffer.line_len(origin_line);
                let target_len = self.buffer.line_len(pos.line);
                let sel = if pos.line >= origin_line {
                    Selection::range(
                        Position::new(origin_line, 0),
                        Position::new(pos.line, target_len),
                    )
                } else {
                    Selection::range(
                        Position::new(origin_line, origin_len),
                        Position::new(pos.line, 0),
                    )
                };
                self.cursors.set_single(sel.anchor);
                self.cursors.all_mut()[0] = sel;
            }
            PointerDragMode::Column { origin } => {
                let min_line = origin.line.min(pos.line);
                let max_line = origin.line.max(pos.line);
                let mut sels = Vec::with_capacity(max_line - min_line + 1);
                for line in min_line..=max_line {
                    let len = self.buffer.line_len(line);
                    let c_anchor = origin.col.min(len);
                    let c_focus = if self.decorations.has_inlay_hints() {
                        self.position_from_point(
                            rel_x,
                            line as f32 * self.line_height.max(1.0) - self.scroll_top + 1.0,
                            gutter_width,
                        )
                        .col
                    } else {
                        let code_x = (rel_x - gutter_width + self.scroll_left).max(0.0);
                        (code_x / self.char_width.max(1.0)).round() as usize
                    }
                    .min(len);
                    sels.push(Selection::range(
                        Position::new(line, c_anchor),
                        Position::new(line, c_focus),
                    ));
                }
                self.cursors = MultiCursor::from_selections(sels);
            }
        }
    }

    /// Returns `true` while a pointer selection drag gesture is active.
    pub fn is_pointer_dragging(&self) -> bool {
        self.is_pointer_dragging
    }

    /// Ends a pointer drag gesture.
    pub fn handle_pointer_up(&mut self) {
        self.is_pointer_dragging = false;
    }

    /// Handles wheel scrolling over the editor viewport.
    pub fn handle_wheel(&mut self, delta_y: f32) {
        self.scroll_by(delta_y);
    }

    /// Handles click or drag inside the Canvas2D minimap to jump/scrub `scroll_top`.
    pub fn handle_minimap_pointer(
        &mut self,
        pointer_y: f32,
        minimap_height: f32,
        config: &MinimapConfig,
    ) {
        let target = minimap_y_to_scroll_top(
            pointer_y,
            minimap_height,
            self.visible_logical_lines().len().max(1),
            self.viewport_height,
            self.line_height,
            config,
        );
        self.set_scroll_top(target);
    }
}
