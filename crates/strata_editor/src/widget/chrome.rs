//! Editor chrome overlays and bars: default right-click context menu, Go to Line bar, and status bar.

use std::rc::Rc;

use strata_dom::{Attribute, Event, EventType, NodeBlueprint, Tag};

use crate::code_editor::{CodeEditor, EditorIntelligenceRequest};
use crate::theme::EditorTheme;

use super::handle::CodeEditorHandle;
use super::options::CodeEditorOptions;

fn context_menu_divider(theme: &EditorTheme) -> NodeBlueprint {
    NodeBlueprint::element(
        Tag::Div,
        vec!["my-1 border-t".to_string()],
        vec![Attribute::property(
            "style",
            format!("border-color: {};", theme.panel_border),
        )],
        Vec::new(),
    )
}

fn make_context_menu_item(
    handle: &CodeEditorHandle,
    theme: &EditorTheme,
    action_id: &str,
    label: &str,
    shortcut: &str,
    on_act: Rc<dyn Fn(&CodeEditorHandle)>,
) -> NodeBlueprint {
    let h_click = handle.clone();
    let aid = action_id.to_string();
    NodeBlueprint::element(
        Tag::Button,
        vec![
            "w-full flex items-center justify-between gap-4 px-3 py-1 text-left text-xs font-sans bg-transparent border-0 cursor-pointer hover:bg-white/10"
                .to_string(),
        ],
        vec![
            Attribute::property("data-context-menu-action", aid),
            Attribute::property("style", format!("color: {};", theme.fg)),
            Attribute::event_listener(EventType::MouseDown, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::Click, move |e: Event| {
                e.stop_propagation();
                h_click.ui.context_menu_pos.set(None);
                on_act(&h_click);
                h_click.notify();
            }),
        ],
        vec![
            NodeBlueprint::element(
                Tag::Span,
                vec!["whitespace-nowrap".to_string()],
                Vec::new(),
                vec![NodeBlueprint::text(label)],
            ),
            NodeBlueprint::element(
                Tag::Span,
                vec!["text-[11px] opacity-65 whitespace-nowrap font-sans".to_string()],
                vec![Attribute::property(
                    "style",
                    format!("color: {};", theme.gutter_fg),
                )],
                vec![NodeBlueprint::text(shortcut)],
            ),
        ],
    )
}

fn compute_context_menu_top(rows: &[NodeBlueprint], menu_y: f32, viewport_height: f32) -> (f32, f32) {
    let (item_count, divider_count) = rows.iter().fold((0usize, 0usize), |(items, divs), r| {
        if matches!(r, NodeBlueprint::Element { tag: Tag::Button, .. }) {
            (items + 1, divs)
        } else {
            (items, divs + 1)
        }
    });
    const MENU_MARGIN: f32 = 6.0;
    let max_menu_h = (viewport_height - 2.0 * MENU_MARGIN).max(80.0);
    let raw_menu_h = item_count as f32 * 26.0 + divider_count as f32 * 9.0 + 12.0;
    let menu_h = raw_menu_h.min(max_menu_h);
    let top_px = if menu_y + menu_h + MENU_MARGIN <= viewport_height {
        menu_y.max(MENU_MARGIN)
    } else {
        (menu_y - menu_h).clamp(
            MENU_MARGIN,
            (viewport_height - menu_h - MENU_MARGIN).max(MENU_MARGIN),
        )
    };
    (top_px, max_menu_h)
}

pub(super) fn build_default_context_menu(
    handle: &CodeEditorHandle,
    theme: &EditorTheme,
    menu_x: f32,
    menu_y: f32,
    viewport_height: f32,
    options: &CodeEditorOptions,
) -> NodeBlueprint {
    let left_px = menu_x.clamp(8.0, 520.0);
    let mut rows: Vec<NodeBlueprint> = Vec::new();
    let registry = options.language_registry.clone();
    let document_uri = options.document_uri.clone();
    let workspace_root = options.workspace_root.clone();
    let on_goto_definition = options.on_goto_definition.clone();
    let on_change = options.on_change.clone();
    let on_change_revision = options.on_change_revision.clone();
    let on_change_debounce_ms = options.on_change_debounce_ms;
    let diagnostics_debounce_ms = options.diagnostics_debounce_ms;

    {
        let reg = registry.clone();
        let uri = document_uri.clone();
        let ws = workspace_root.clone();
        let on_def = on_goto_definition.clone();
        rows.push(make_context_menu_item(
            handle,
            theme,
            "goto_definition",
            "Go to Definition",
            "F12",
            Rc::new(move |h| {
                h.with_editor_mut(|ed| {
                    let pos = ed.cursors().primary().focus;
                    ed.push_intelligence_request(EditorIntelligenceRequest::Definition { pos });
                });
                h.flush_intelligence_requests(
                    reg.as_ref(),
                    uri.as_deref(),
                    ws.as_deref(),
                    on_def.as_ref(),
                );
            }),
        ));
    }
    rows.push(context_menu_divider(theme));
    {
        let oc = on_change.clone();
        let ocr = on_change_revision.clone();
        rows.push(make_context_menu_item(
            handle,
            theme,
            "cut",
            "Cut",
            "Ctrl+X",
            Rc::new(move |h| {
                let before_rev = h.with_editor_mut(|ed| {
                    let r = ed.edit_revision();
                    let _ = ed.cut_selection();
                    r
                });
                h.notify_edit_change(
                    before_rev,
                    oc.as_ref(),
                    ocr.as_ref(),
                    on_change_debounce_ms,
                    diagnostics_debounce_ms,
                );
            }),
        ));
    }
    rows.push(make_context_menu_item(
        handle,
        theme,
        "copy",
        "Copy",
        "Ctrl+C",
        Rc::new(|h| {
            let _ = h.inner.borrow().copy_selection();
        }),
    ));
    {
        let oc = on_change.clone();
        let ocr = on_change_revision.clone();
        rows.push(make_context_menu_item(
            handle,
            theme,
            "paste",
            "Paste",
            "Ctrl+V",
            Rc::new(move |h| {
                if let Some(clip) = strata_dom::clipboard::get_clipboard_text() {
                    let before_rev = h.with_editor_mut(|ed| {
                        let r = ed.edit_revision();
                        let _ = ed.paste_text(&clip);
                        r
                    });
                    h.notify_edit_change(
                        before_rev,
                        oc.as_ref(),
                        ocr.as_ref(),
                        on_change_debounce_ms,
                        diagnostics_debounce_ms,
                    );
                }
            }),
        ));
    }
    rows.push(make_context_menu_item(
        handle,
        theme,
        "select_all",
        "Select All",
        "Ctrl+A",
        Rc::new(|h| {
            h.with_editor_mut(CodeEditor::select_all);
        }),
    ));
    rows.push(context_menu_divider(theme));
    {
        let oc = on_change.clone();
        let ocr = on_change_revision.clone();
        rows.push(make_context_menu_item(
            handle,
            theme,
            "toggle_line_comment",
            "Toggle Line Comment",
            "Ctrl+/",
            Rc::new(move |h| {
                let before_rev = h.with_editor_mut(|ed| {
                    let r = ed.edit_revision();
                    ed.toggle_line_comment();
                    r
                });
                h.notify_edit_change(
                    before_rev,
                    oc.as_ref(),
                    ocr.as_ref(),
                    on_change_debounce_ms,
                    diagnostics_debounce_ms,
                );
            }),
        ));
    }
    {
        let oc = on_change.clone();
        let ocr = on_change_revision.clone();
        rows.push(make_context_menu_item(
            handle,
            theme,
            "toggle_block_comment",
            "Toggle Block Comment",
            "Shift+Alt+A",
            Rc::new(move |h| {
                let before_rev = h.with_editor_mut(|ed| {
                    let r = ed.edit_revision();
                    ed.toggle_block_comment();
                    r
                });
                h.notify_edit_change(
                    before_rev,
                    oc.as_ref(),
                    ocr.as_ref(),
                    on_change_debounce_ms,
                    diagnostics_debounce_ms,
                );
            }),
        ));
    }
    {
        let reg = registry;
        let uri = document_uri;
        let ws = workspace_root;
        let on_def = on_goto_definition;
        let oc = on_change;
        let ocr = on_change_revision;
        rows.push(make_context_menu_item(
            handle,
            theme,
            "format_document",
            "Format Document",
            "Shift+Alt+F",
            Rc::new(move |h| {
                let before_rev = h.with_editor_mut(|ed| {
                    let r = ed.edit_revision();
                    ed.push_intelligence_request(EditorIntelligenceRequest::FormatDocument);
                    r
                });
                h.flush_intelligence_requests(
                    reg.as_ref(),
                    uri.as_deref(),
                    ws.as_deref(),
                    on_def.as_ref(),
                );
                h.notify_edit_change(
                    before_rev,
                    oc.as_ref(),
                    ocr.as_ref(),
                    on_change_debounce_ms,
                    diagnostics_debounce_ms,
                );
            }),
        ));
    }
    rows.push(make_context_menu_item(
        handle,
        theme,
        "change_all_occurrences",
        "Change All Occurrences",
        "Ctrl+F2",
        Rc::new(|h| {
            h.with_editor_mut(|ed| {
                let _ = ed.select_all_occurrences();
            });
        }),
    ));
    rows.push(context_menu_divider(theme));
    rows.push(make_context_menu_item(
        handle,
        theme,
        "fold_all",
        "Fold All",
        "",
        Rc::new(|h| {
            h.with_editor_mut(CodeEditor::fold_all);
        }),
    ));
    rows.push(make_context_menu_item(
        handle,
        theme,
        "unfold_all",
        "Unfold All",
        "",
        Rc::new(|h| {
            h.with_editor_mut(CodeEditor::unfold_all);
        }),
    ));

    let (top_px, max_menu_h) = compute_context_menu_top(&rows, menu_y, viewport_height);

    NodeBlueprint::element(
        Tag::Div,
        vec![
            "absolute rounded border py-1 shadow-lg z-40 min-w-[210px] font-sans text-xs flex flex-col overflow-y-auto"
                .to_string(),
        ],
        vec![
            Attribute::property("data-editor-context-menu", "true"),
            Attribute::property(
                "style",
                format!(
                    "top: {:.1}px; left: {:.1}px; max-height: {:.1}px; background-color: {}; color: {}; border-color: {};",
                    top_px, left_px, max_menu_h, theme.panel_bg, theme.fg, theme.panel_border
                ),
            ),
            Attribute::event_listener(EventType::MouseDown, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::MouseMove, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::Wheel, |e: Event| {
                e.stop_propagation();
            }),
        ],
        rows,
    )
}

pub(super) fn build_goto_line_bar(
    handle: &CodeEditorHandle,
    theme: &EditorTheme,
    line_count: usize,
) -> NodeBlueprint {
    let h_input = handle.clone();
    let h_key = handle.clone();
    let h_close = handle.clone();
    let query = handle.ui.goto_line_query.borrow().clone();

    NodeBlueprint::element(
        Tag::Div,
        vec!["absolute top-2 right-3 z-30 flex items-center gap-1.5 rounded border px-2 py-1 shadow-lg font-sans text-xs".to_string()],
        vec![
            Attribute::property("data-editor-goto-line-bar", "true"),
            Attribute::property(
                "style",
                format!(
                    "background-color: {}; color: {}; border-color: {};",
                    theme.panel_bg, theme.fg, theme.panel_border
                ),
            ),
            Attribute::event_listener(EventType::MouseDown, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::MouseMove, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::Wheel, |e: Event| {
                e.stop_propagation();
            }),
        ],
        vec![
            NodeBlueprint::element(
                Tag::Input,
                vec!["font-sans text-xs px-1.5 py-0.5 rounded border outline-none min-w-[180px]".to_string()],
                vec![
                    Attribute::property("id", handle.goto_line_input_dom_id()),
                    Attribute::property("data-goto-line-input", "true"),
                    Attribute::property("autofocus", "true"),
                    Attribute::property("type", "text"),
                    Attribute::property(
                        "placeholder",
                        format!("Go to line (1–{})[:col]", line_count.max(1)),
                    ),
                    Attribute::property("value", query),
                    Attribute::property(
                        "style",
                        format!(
                            "background-color: {}; color: {}; border-color: {};",
                            theme.bg, theme.fg, theme.panel_border
                        ),
                    ),
                    Attribute::event_listener(EventType::MouseDown, |e: Event| {
                        e.stop_propagation();
                    }),
                    Attribute::event_listener(EventType::Input, move |e: Event| {
                        e.stop_propagation();
                        *h_input.ui.goto_line_query.borrow_mut() = e.value.clone();
                        h_input.notify();
                    }),
                    Attribute::event_listener(EventType::KeyDown, move |e: Event| {
                        e.stop_propagation();
                        match e.key.as_str() {
                            "Enter" => {
                                e.prevent_default();
                                let q = h_key.ui.goto_line_query.borrow().clone();
                                h_key.goto_line_query(&q);
                                h_key.close_goto_line();
                            }
                            "Escape" | "Esc" | "\u{1b}" => {
                                e.prevent_default();
                                h_key.close_goto_line();
                            }
                            _ => {}
                        }
                    }),
                ],
                Vec::new(),
            ),
            NodeBlueprint::element(
                Tag::Button,
                vec!["px-1 py-0.5 text-[11px] font-sans rounded border-0 bg-transparent cursor-pointer hover:bg-white/10".to_string()],
                vec![
                    Attribute::property("data-goto-line-close", "true"),
                    Attribute::property("title", "Close (Escape)"),
                    Attribute::property("style", format!("color: {};", theme.gutter_active_fg)),
                    Attribute::event_listener(EventType::MouseDown, |e: Event| {
                        e.stop_propagation();
                    }),
                    Attribute::event_listener(EventType::Click, move |e: Event| {
                        e.stop_propagation();
                        h_close.close_goto_line();
                    }),
                ],
                vec![NodeBlueprint::text("×")],
            ),
        ],
    )
}

pub(super) fn build_status_bar(ed: &CodeEditor, theme: &EditorTheme) -> NodeBlueprint {
    let primary = ed.cursors().primary().focus;
    let counts = ed.diagnostic_counts();
    let sel_chars = ed.selected_char_count();
    let cursor_badge = if ed.cursors().count() > 1 {
        if sel_chars > 0 {
            format!(
                "Ln {}, Col {} ({} cursors, {} selected)",
                primary.line + 1,
                primary.col + 1,
                ed.cursors().count(),
                sel_chars
            )
        } else {
            format!(
                "Ln {}, Col {} ({} cursors)",
                primary.line + 1,
                primary.col + 1,
                ed.cursors().count()
            )
        }
    } else if sel_chars > 0 {
        format!(
            "Ln {}, Col {} ({} selected)",
            primary.line + 1,
            primary.col + 1,
            sel_chars
        )
    } else {
        format!("Ln {}, Col {}", primary.line + 1, primary.col + 1)
    };
    let indent_label = if ed.insert_spaces() {
        format!("Spaces: {}", ed.tab_size())
    } else {
        format!("Tab Size: {}", ed.tab_size())
    };

    NodeBlueprint::element(
        Tag::Div,
        vec![
            "flex items-center justify-between gap-3 px-3 py-1 text-[11px] font-mono border-t select-none shrink-0 whitespace-nowrap overflow-hidden"
                .to_string(),
        ],
        vec![
            Attribute::property("data-editor-statusbar", "true"),
            Attribute::property(
                "style",
                format!(
                    "background-color: {}; color: {}; border-color: {};",
                    theme.gutter_bg, theme.gutter_fg, theme.border
                ),
            ),
        ],
        vec![
            NodeBlueprint::element(
                Tag::Div,
                vec!["flex items-center gap-3 whitespace-nowrap overflow-hidden shrink-0".to_string()],
                Vec::new(),
                vec![
                    NodeBlueprint::element(
                        Tag::Span,
                        vec!["whitespace-nowrap shrink-0".to_string()],
                        vec![Attribute::property(
                            "style",
                            format!("color: {};", theme.diag_error),
                        )],
                        vec![NodeBlueprint::text(format!("✕ {}", counts.errors))],
                    ),
                    NodeBlueprint::element(
                        Tag::Span,
                        vec!["whitespace-nowrap shrink-0".to_string()],
                        vec![Attribute::property(
                            "style",
                            format!("color: {};", theme.diag_warning),
                        )],
                        vec![NodeBlueprint::text(format!("▲ {}", counts.warnings))],
                    ),
                    NodeBlueprint::element(
                        Tag::Span,
                        vec!["whitespace-nowrap shrink-0".to_string()],
                        vec![Attribute::property("data-status-cursor", "true")],
                        vec![NodeBlueprint::text(cursor_badge)],
                    ),
                ],
            ),
            NodeBlueprint::element(
                Tag::Div,
                vec!["flex items-center gap-3 whitespace-nowrap overflow-hidden shrink-0".to_string()],
                Vec::new(),
                vec![
                    NodeBlueprint::element(
                        Tag::Span,
                        vec!["whitespace-nowrap shrink-0".to_string()],
                        vec![Attribute::property("data-status-spaces", "true")],
                        vec![NodeBlueprint::text(indent_label)],
                    ),
                    NodeBlueprint::element(
                        Tag::Span,
                        vec!["whitespace-nowrap shrink-0".to_string()],
                        Vec::new(),
                        vec![NodeBlueprint::text("UTF-8")],
                    ),
                    NodeBlueprint::element(
                        Tag::Span,
                        vec!["font-semibold whitespace-nowrap shrink-0".to_string()],
                        vec![Attribute::property(
                            "style",
                            format!("color: {};", theme.gutter_active_fg),
                        )],
                        vec![NodeBlueprint::text(ed.language_display_name())],
                    ),
                ],
            ),
        ],
    )
}
