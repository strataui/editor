//! Viewport pointer/wheel/resize listeners, minimap canvas wiring, and root keyboard/input listeners.

use std::sync::Arc;

use strata_dom::{Attribute, Event, EventType, NodeBlueprint, Tag};
use strata_render::canvas2d::CanvasCommand;

use crate::code_editor::{CodeEditor, EditorIntelligenceRequest, MultiCursorModifier};
use crate::minimap::render_minimap_canvas_commands_cached;
use crate::theme::EditorTheme;

use super::handle::CodeEditorHandle;
use super::options::CodeEditorOptions;

pub(super) fn build_viewport_attrs(
    handle: &CodeEditorHandle,
    options: &CodeEditorOptions,
    code_left_offset: f32,
    effective_vh: f32,
    auto_measure: bool,
    flex_fill: bool,
) -> Vec<Attribute> {
    let h_down = handle.clone();
    let h_move = handle.clone();
    let h_leave = handle.clone();
    let h_up = handle.clone();
    let h_wheel = handle.clone();
    let on_ctx = options.on_context_menu.clone();
    let on_focus_down = options.on_focus.clone();
    let reg_down = options.language_registry.clone();
    let reg_move = options.language_registry.clone();
    let doc_uri_down = options.document_uri.clone();
    let doc_uri_move = options.document_uri.clone();
    let ws_root_down = options.workspace_root.clone();
    let ws_root_move = options.workspace_root.clone();
    let on_def_down = options.on_goto_definition.clone();
    let auto_blink_down = options.auto_blink_caret;

    let viewport_style = if flex_fill {
        format!("font-size: {:.1}px;", options.font_size)
    } else {
        format!(
            "height: {:.1}px; font-size: {:.1}px;",
            effective_vh, options.font_size
        )
    };

    let mut viewport_attrs = vec![
        Attribute::property("data-editor-viewport", "true"),
        Attribute::property("style", viewport_style),
        Attribute::event_listener(EventType::MouseDown, move |e: Event| {
            if let Some(tid) = h_down.hover_timer.take() {
                strata_dom::cancel_timeout(tid);
            }
            if let Some(tid) = h_down.ui.hover_hide_timer.take() {
                strata_dom::cancel_timeout(tid);
            }
            if auto_blink_down {
                h_down.cancel_blink();
                h_down.ensure_blink_timer();
            }
            if let Some(cb) = &on_focus_down {
                cb();
            }
            {
                let mut ed = h_down.inner.borrow_mut();
                if ed.decorations().hover.visible {
                    ed.decorations_mut().hover.hide();
                }
            }
            if e.button == 2 {
                h_down.with_editor_mut(|editor| {
                    editor.handle_pointer_down_ex(
                        e.offset_x as f32,
                        e.offset_y as f32,
                        e.detail,
                        e.alt_key,
                        e.shift_key,
                        e.ctrl_key || e.meta_key,
                        e.button,
                        code_left_offset,
                    );
                });
                if let Some(cb) = &on_ctx {
                    cb(e.client_x as f32, e.client_y as f32);
                } else {
                    h_down
                        .ui
                        .context_menu_pos
                        .set(Some((e.offset_x as f32, e.offset_y as f32)));
                    h_down.notify();
                }
                return;
            }
            if h_down.ui.context_menu_pos.take().is_some() {
                h_down.notify();
            }
            // Ctrl+Click (or Cmd+Click) Go-to-Definition when multi-cursor modifier is Alt
            let trigger_def = (e.ctrl_key || e.meta_key)
                && !e.alt_key
                && !e.shift_key
                && e.button == 0
                && h_down.inner.borrow().multi_cursor_modifier() != MultiCursorModifier::CtrlCmd;
            e.set_pointer_capture(e.pointer_id);
            h_down.with_editor_mut(|editor| {
                editor.handle_pointer_down_ex(
                    e.offset_x as f32,
                    e.offset_y as f32,
                    e.detail,
                    e.alt_key,
                    e.shift_key,
                    e.ctrl_key || e.meta_key,
                    e.button,
                    code_left_offset,
                );
                if trigger_def {
                    let pos = editor.cursors().primary().focus;
                    editor.push_intelligence_request(EditorIntelligenceRequest::Definition { pos });
                }
            });
            if trigger_def {
                h_down.flush_intelligence_requests(
                    reg_down.as_ref(),
                    doc_uri_down.as_deref(),
                    ws_root_down.as_deref(),
                    on_def_down.as_ref(),
                );
            }
        }),
        Attribute::event_listener(EventType::MouseMove, move |e: Event| {
            let next_link = if (reg_move.is_some() || h_move.has_lsp())
                && (e.ctrl_key || e.meta_key)
                && !e.alt_key
                && !e.shift_key
                && (e.buttons & 1 == 0)
                && (e.offset_x as f32) >= code_left_offset
            {
                let ed = h_move.inner.borrow();
                let pos = ed.position_from_point(
                    e.offset_x as f32,
                    e.offset_y as f32,
                    code_left_offset,
                );
                ed.navigable_token_range_at(pos)
            } else {
                None
            };
            if h_move.ui.ctrl_hover_link.get() != next_link {
                h_move.ui.ctrl_hover_link.set(next_link);
                h_move.notify();
            }

            if e.buttons & 1 != 0 {
                if let Some(tid) = h_move.hover_timer.take() {
                    strata_dom::cancel_timeout(tid);
                }
                let changed = {
                    let mut editor = h_move.inner.borrow_mut();
                    editor.handle_pointer_drag(
                        e.offset_x as f32,
                        e.offset_y as f32,
                        code_left_offset,
                    )
                };
                if changed {
                    h_move.notify();
                }
            } else if (reg_move.is_some() || h_move.has_lsp())
                && (e.offset_x as f32) >= code_left_offset
            {
                let pos = h_move.inner.borrow().position_from_point(
                    e.offset_x as f32,
                    e.offset_y as f32,
                    code_left_offset,
                );
                if h_move.last_hover_cell.get() == Some(pos) {
                    return;
                }
                h_move.last_hover_cell.set(Some(pos));
                if let Some(tid) = h_move.hover_timer.take() {
                    strata_dom::cancel_timeout(tid);
                }
                if h_move.inner.borrow().decorations().hover.visible
                    && !h_move.ui.pointer_in_hover_popup.get()
                {
                    h_move.schedule_hover_hide();
                }
                let h_timer = h_move.clone();
                let reg_timer = reg_move.clone();
                let doc_uri_timer = doc_uri_move.clone();
                let ws_root_timer = ws_root_move.clone();
                let tid = strata_dom::schedule_timeout(
                    std::time::Duration::from_millis(350),
                    move || {
                        h_timer.hover_timer.set(None);
                        if h_timer.inner.borrow().is_pointer_dragging()
                            || h_timer.last_hover_cell.get() != Some(pos)
                            || h_timer.ui.pointer_in_hover_popup.get()
                        {
                            return;
                        }
                        if let Some(hide_tid) = h_timer.ui.hover_hide_timer.take() {
                            strata_dom::cancel_timeout(hide_tid);
                        }
                        {
                            let mut ed = h_timer.inner.borrow_mut();
                            ed.push_intelligence_request(EditorIntelligenceRequest::Hover { pos });
                        }
                        h_timer.flush_intelligence_requests(
                            reg_timer.as_ref(),
                            doc_uri_timer.as_deref(),
                            ws_root_timer.as_deref(),
                            None,
                        );
                        if h_timer.inner.borrow().decorations().hover.visible {
                            h_timer.notify();
                        }
                    },
                );
                h_move.hover_timer.set(Some(tid));
            }
        }),
        Attribute::event_listener(EventType::MouseLeave, move |_| {
            if let Some(tid) = h_leave.hover_timer.take() {
                strata_dom::cancel_timeout(tid);
            }
            h_leave.last_hover_cell.set(None);
            h_leave.clear_ctrl_link();
            if h_leave.inner.borrow().decorations().hover.visible {
                h_leave.schedule_hover_hide();
            }
        }),
        Attribute::event_listener(EventType::MouseUp, move |e: Event| {
            e.release_pointer_capture(e.pointer_id);
            h_up.with_editor_mut(CodeEditor::handle_pointer_up);
        }),
        Attribute::event_listener(EventType::Wheel, move |e: Event| {
            e.prevent_default();
            h_wheel.with_editor_mut(|editor| {
                editor.handle_wheel(e.delta_y as f32);
            });
        }),
    ];
    if auto_measure {
        let h_resize = handle.clone();
        viewport_attrs.push(Attribute::event_listener(EventType::Resize, move |e: Event| {
            let measured_h = e.height as f32;
            if measured_h.is_finite() && measured_h >= 40.0 {
                let prev = h_resize.measured_viewport_height.get();
                if prev.is_none_or(|p| (p - measured_h).abs() > 0.5) {
                    h_resize.measured_viewport_height.set(Some(measured_h));
                    h_resize.with_editor_mut(|editor| {
                        editor.set_viewport_height(measured_h);
                    });
                }
            }
        }));
    }
    viewport_attrs
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_minimap_node(
    handle: &CodeEditorHandle,
    ed: &CodeEditor,
    options: &CodeEditorOptions,
    theme: &EditorTheme,
    scroll_top: f32,
    effective_vh: f32,
    effective_lh: f32,
    flex_fill: bool,
) -> NodeBlueprint {
    let minimap_cfg = options.minimap;
    let commands: Arc<Vec<CanvasCommand>> = {
        let mut mm_cache = handle.minimap_cache.borrow_mut();
        Arc::new(render_minimap_canvas_commands_cached(
            ed,
            scroll_top,
            effective_vh,
            effective_lh,
            effective_vh,
            &minimap_cfg,
            theme,
            &mut *mm_cache,
        ))
    };
    let h_mm_down = handle.clone();
    let h_mm_move = handle.clone();
    let h_mm_up = handle.clone();
    let mm_drag_down = handle.minimap_dragging.clone();
    let mm_drag_move = handle.minimap_dragging.clone();
    let mm_drag_up = handle.minimap_dragging.clone();

    let minimap_style = if flex_fill {
        format!(
            "width: {:.0}px; height: 100%; background-color: {}; border-color: {};",
            minimap_cfg.width, theme.minimap_bg, theme.border
        )
    } else {
        format!(
            "width: {:.0}px; height: {:.0}px; background-color: {}; border-color: {};",
            minimap_cfg.width, effective_vh, theme.minimap_bg, theme.border
        )
    };
    NodeBlueprint::element(
        Tag::Canvas,
        vec!["shrink-0 border-l cursor-pointer".to_string()],
        vec![
            Attribute::property("data-editor-minimap", "true"),
            Attribute::property("width", format!("{:.0}", minimap_cfg.width)),
            Attribute::property("height", format!("{:.0}", effective_vh)),
            Attribute::property("style", minimap_style),
            Attribute::scene_payload_arc(commands),
            Attribute::event_listener(EventType::MouseDown, move |e: Event| {
                e.stop_propagation();
                mm_drag_down.set(true);
                h_mm_down.with_editor_mut(|editor| {
                    editor.handle_minimap_pointer(e.offset_y as f32, effective_vh, &minimap_cfg);
                });
            }),
            Attribute::event_listener(EventType::MouseMove, move |e: Event| {
                if mm_drag_move.get() && (e.buttons & 1 != 0) {
                    h_mm_move.with_editor_mut(|editor| {
                        editor.handle_minimap_pointer(
                            e.offset_y as f32,
                            effective_vh,
                            &minimap_cfg,
                        );
                    });
                }
            }),
            Attribute::event_listener(EventType::MouseUp, move |_e: Event| {
                mm_drag_up.set(false);
                let _ = &h_mm_up;
            }),
        ],
        Vec::new(),
    )
}

pub(super) fn build_root_attrs(
    handle: &CodeEditorHandle,
    options: &CodeEditorOptions,
    theme: &EditorTheme,
    lang_name: &str,
) -> Vec<Attribute> {
    let h_key = handle.clone();
    let on_change_key = options.on_change.clone();
    let on_change_rev_key = options.on_change_revision.clone();
    let h_input = handle.clone();
    let h_keyup = handle.clone();
    let h_blur = handle.clone();
    let on_change_input = options.on_change.clone();
    let on_change_rev_input = options.on_change_revision.clone();
    let chg_debounce_key = options.on_change_debounce_ms;
    let chg_debounce_input = options.on_change_debounce_ms;
    let diag_debounce_key = options.diagnostics_debounce_ms;
    let diag_debounce_input = options.diagnostics_debounce_ms;
    let reg_key = options.language_registry.clone();
    let doc_uri_key = options.document_uri.clone();
    let ws_root_key = options.workspace_root.clone();
    let on_def_key = options.on_goto_definition.clone();
    let reg_input = options.language_registry.clone();
    let doc_uri_input = options.document_uri.clone();
    let ws_root_input = options.workspace_root.clone();
    let on_def_input = options.on_goto_definition.clone();
    let auto_blink_key = options.auto_blink_caret;
    let auto_blink_input = options.auto_blink_caret;

    vec![
        Attribute::property("role", "textbox"),
        Attribute::property("aria-multiline", "true"),
        Attribute::property("aria-label", format!("Code editor ({lang_name})")),
        Attribute::property("tabindex", "0"),
        Attribute::property("data-strata-code-editor", "true"),
        Attribute::property("data-editor-theme", theme.name.clone()),
        Attribute::property(
            "style",
            format!(
                "background-color: {}; color: {}; border-color: {};",
                theme.bg, theme.fg, theme.border
            ),
        ),
        Attribute::event_listener(EventType::KeyDown, move |e: Event| {
            if auto_blink_key {
                h_key.cancel_blink();
                h_key.ensure_blink_timer();
            }
            if (e.ctrl_key || e.meta_key)
                && !e.shift_key
                && !e.alt_key
                && matches!(e.key.as_str(), "g" | "G")
            {
                e.prevent_default();
                e.stop_propagation();
                h_key.open_goto_line();
                return;
            }
            if matches!(e.key.as_str(), "Escape" | "Esc" | "\u{1b}") {
                let closed_ctx = h_key.ui.context_menu_pos.take().is_some();
                let closed_goto = h_key.ui.goto_line_open.replace(false);
                if closed_ctx || closed_goto {
                    e.prevent_default();
                    e.stop_propagation();
                    h_key.notify();
                    return;
                }
            }
            let (handled, before_edit_rev, focus_find) = h_key.with_editor_mut(|editor| {
                let before_edit_rev = editor.edit_revision();
                let handled = editor.handle_key_event(&e);
                let focus_find = handled
                    && (e.ctrl_key || e.meta_key)
                    && !e.shift_key
                    && !e.alt_key
                    && matches!(e.key.as_str(), "f" | "F" | "h" | "H")
                    && editor.search().is_open;
                (handled, before_edit_rev, focus_find)
            });
            if handled {
                e.prevent_default();
                e.stop_propagation();
                if focus_find {
                    strata_dom::hooks::request_focus_by_id(h_key.find_input_dom_id());
                }
                h_key.flush_intelligence_requests(
                    reg_key.as_ref(),
                    doc_uri_key.as_deref(),
                    ws_root_key.as_deref(),
                    on_def_key.as_ref(),
                );
                h_key.notify_edit_change(
                    before_edit_rev,
                    on_change_key.as_ref(),
                    on_change_rev_key.as_ref(),
                    chg_debounce_key,
                    diag_debounce_key,
                );
            }
        }),
        Attribute::event_listener(EventType::KeyUp, move |e: Event| {
            if matches!(e.key.as_str(), "Control" | "Meta" | "Super")
                || !(e.ctrl_key || e.meta_key)
            {
                h_keyup.clear_ctrl_link();
            }
        }),
        Attribute::event_listener(EventType::Blur, move |_| {
            h_blur.clear_ctrl_link();
            if h_blur.ui.context_menu_pos.take().is_some() {
                h_blur.notify();
            }
        }),
        Attribute::event_listener(EventType::Input, move |e: Event| {
            if auto_blink_input {
                h_input.cancel_blink();
                h_input.ensure_blink_timer();
            }
            let (handled, before_edit_rev) = h_input.with_editor_mut(|editor| {
                let before_edit_rev = editor.edit_revision();
                let handled = editor.handle_input_event(&e);
                (handled, before_edit_rev)
            });
            if handled {
                e.prevent_default();
                e.stop_propagation();
                h_input.flush_intelligence_requests(
                    reg_input.as_ref(),
                    doc_uri_input.as_deref(),
                    ws_root_input.as_deref(),
                    on_def_input.as_ref(),
                );
                h_input.notify_edit_change(
                    before_edit_rev,
                    on_change_input.as_ref(),
                    on_change_rev_input.as_ref(),
                    chg_debounce_input,
                    diag_debounce_input,
                );
            }
        }),
    ]
}
