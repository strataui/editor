//! Top-level interactive `<CodeEditorWidget>` DOM blueprint assembly.

use std::rc::Rc;
#[cfg(feature = "builtin-lsp")]
use std::sync::Arc;

use strata_dom::{Attribute, NodeBlueprint, Tag};

use super::chrome::{build_default_context_menu, build_goto_line_bar, build_status_bar};
use super::events::{build_minimap_node, build_root_attrs, build_viewport_attrs};
use super::find_bar::build_find_replace_bar;
use super::handle::CodeEditorHandle;
use super::options::CodeEditorOptions;
use super::popups::{
    build_code_action_popup, build_completion_popup, build_hover_popup,
    build_signature_help_popup, PopupCtx,
};
use super::rows::{build_editor_rows, build_sticky_scroll_header, RowRenderCtx};
use super::spans::cached_mono_char_width;

#[cfg(feature = "builtin-lsp")]
fn attach_and_poll_lsp(handle: &CodeEditorHandle, options: &CodeEditorOptions) {
    if let (Some(client), Some(uri)) = (&options.lsp_client, &options.document_uri) {
        let needs_attach = {
            let att = handle.lsp_attachment.borrow();
            att.as_ref()
                .is_none_or(|a| !Arc::ptr_eq(&a.client, client) || a.uri != *uri)
        };
        if needs_attach {
            let lang_str = handle.inner.borrow().language_id().as_str().to_string();
            handle.attach_lsp(Arc::clone(client), uri.clone(), lang_str);
        }
    }
    let _ = handle.poll_intelligence_inner(options.on_goto_definition.as_ref(), false, true);
}

fn sync_editor_metrics(handle: &CodeEditorHandle, options: &CodeEditorOptions, effective_vh: f32) {
    let mut ed = handle.inner.borrow_mut();
    ed.set_read_only(options.read_only);
    ed.set_line_height(options.line_height);
    ed.set_viewport_height(effective_vh);
    let measured_cw = cached_mono_char_width(options.font_size);
    let cw = if measured_cw.is_finite() && measured_cw > 2.0 {
        measured_cw
    } else {
        (options.font_size * 0.60).max(5.5)
    };
    ed.set_char_width(cw);
    ed.set_diagnostics_debounce(
        options
            .diagnostics_debounce_ms
            .filter(|&m| m > 0)
            .map(std::time::Duration::from_millis),
    );
    let _ = ed.poll_diagnostics();
    let _ = ed.ensure_folds_cached();
}

fn schedule_diagnostics_callback(handle: &CodeEditorHandle, options: &CodeEditorOptions) {
    let Some(cb) = options.on_diagnostics_change.as_ref() else {
        return;
    };
    let rev = handle.inner.borrow().diagnostics_revision();
    let advanced = {
        let mut st = handle.pending_change.borrow_mut();
        if st.last_diag_revision != rev {
            st.last_diag_revision = rev;
            true
        } else {
            false
        }
    };
    if advanced {
        let cb = Rc::clone(cb);
        let h = handle.clone();
        strata_dom::schedule_timeout(std::time::Duration::from_millis(0), move || {
            let diags = h.inner.borrow().diagnostics().all_sorted();
            cb(&diags);
        });
    }
}

fn update_caret_blink(handle: &CodeEditorHandle, options: &CodeEditorOptions) -> bool {
    if options.auto_blink_caret {
        handle.ensure_blink_timer();
    } else if handle.ui.blink_timer.get().is_some() || handle.ui.blink_hidden.get() {
        handle.cancel_blink();
    }
    options.caret_visible && !(options.auto_blink_caret && handle.ui.blink_hidden.get())
}

/// Builds the full interactive Monaco-class DOM blueprint (with live event listeners,
/// virtualized fold-aware rows, Find & Replace overlay, Canvas2D minimap, and status bar).
pub fn render_interactive_editor(
    handle: &CodeEditorHandle,
    options: &CodeEditorOptions,
) -> NodeBlueprint {
    // Subscribe to reactive revision changes.
    let _rev = handle.version();

    // Auto-attach options.lsp_client if configured and drain queued LSP events non-blockingly.
    #[cfg(feature = "builtin-lsp")]
    attach_and_poll_lsp(handle, options);

    const DEFAULT_AUTO_VIEWPORT_HEIGHT: f32 = 480.0;
    let auto_measure = options.viewport_height.is_none();
    let effective_vh = options
        .viewport_height
        .or_else(|| handle.measured_viewport_height.get())
        .unwrap_or(DEFAULT_AUTO_VIEWPORT_HEIGHT)
        .max(80.0);

    // Synchronize layout metrics, diagnostics debounce, & fold cache once per render pass.
    sync_editor_metrics(handle, options, effective_vh);

    // Deferred (never re-entrant) diagnostics-change notification.
    schedule_diagnostics_callback(handle, options);

    // Built-in opt-in caret blink timer.
    let caret_vis = update_caret_blink(handle, options);
    let ctrl_link = handle.ui.ctrl_hover_link.get();

    let ed = handle.inner.borrow();
    let theme = options.theme.clone().unwrap_or_else(|| ed.theme().clone());
    let effective_lh = options.line_height.max(14.0);
    let scroll_top = ed.scroll_top();
    let gutter_width = compute_gutter_width(options);

    let total_visible = ed.visible_line_count().max(1);
    let first_visible = (scroll_top / effective_lh).floor() as usize;
    let visible_count = (effective_vh / effective_lh).ceil() as usize;
    let start_idx = first_visible.saturating_sub(2).min(total_visible);
    let end_idx = (first_visible + visible_count + 6).min(total_visible);
    let visible_slice = ed.visible_logical_slice(start_idx, end_idx);
    let slice_offset_y = -(scroll_top - (start_idx as f32 * effective_lh));

    let primary_pos = ed.cursors().primary().focus;
    let matching_bracket = ed.matching_bracket(primary_pos);
    let sticky_scopes = if options.show_sticky_scroll {
        ed.enclosing_scopes_at_scroll()
    } else {
        Vec::new()
    };

    let row_ctx = RowRenderCtx {
        handle,
        ed: &ed,
        options,
        theme: &theme,
        effective_lh,
        gutter_width,
        caret_vis,
        ctrl_link,
        primary_pos,
        matching_bracket,
        active_search_idx: ed.search().active_match_index,
        active_debug_line: ed.decorations().active_debug_line(),
        has_diags: !ed.diagnostics().is_empty(),
        has_gutter: ed.decorations().has_gutter_markers(),
        has_swatches: ed.decorations().has_color_swatches(),
        has_inlays: ed.decorations().has_inlay_hints(),
    };
    let row_nodes = build_editor_rows(&row_ctx, &visible_slice);

    let slice_container = NodeBlueprint::element(
        Tag::Div,
        vec!["flex flex-col w-full relative".to_string()],
        vec![
            Attribute::property("data-editor-slice", "true"),
            Attribute::property("style", format!("top: {:.2}px;", slice_offset_y)),
        ],
        row_nodes,
    );

    let mut viewport_children = vec![slice_container];

    // Optional Sticky Scroll header pinned at top of editor viewport
    if !sticky_scopes.is_empty() {
        viewport_children.push(build_sticky_scroll_header(
            handle,
            &ed,
            options,
            &theme,
            &sticky_scopes,
            effective_lh,
            gutter_width,
        ));
    }

    // Optional Floating Inline Find & Replace Overlay
    if ed.search().is_open {
        viewport_children.push(build_find_replace_bar(handle, &ed, &theme, options));
    }

    // Optional Floating Go to Line[:Col] Quick-Jump Overlay (`Ctrl+G`)
    if handle.is_goto_line_open() {
        viewport_children.push(build_goto_line_bar(handle, &theme, ed.line_count()));
    }

    let popup_ctx = PopupCtx {
        handle,
        ed: &ed,
        theme: &theme,
        options,
        effective_lh,
        effective_vh,
        scroll_top,
        gutter_width,
    };
    if let Some(comp) = build_completion_popup(&popup_ctx) {
        viewport_children.push(comp);
    }
    if let Some(hover) = build_hover_popup(&popup_ctx) {
        viewport_children.push(hover);
    }
    if let Some(sig_help) = build_signature_help_popup(&popup_ctx) {
        viewport_children.push(sig_help);
    }
    if let Some(code_actions) = build_code_action_popup(&popup_ctx) {
        viewport_children.push(code_actions);
    }

    // Built-in Default Right-Click Context Menu (when host does not supply `on_context_menu`)
    if options.on_context_menu.is_none() {
        if let Some((menu_x, menu_y)) = handle.ui.context_menu_pos.get() {
            viewport_children.push(build_default_context_menu(
                handle,
                &theme,
                menu_x,
                menu_y,
                effective_vh,
                options,
            ));
        }
    }

    // Main virtualized viewport pane with exact coordinate frame, I-beam cursor, pointer capture,
    // double/triple-click drag, Alt+Click / Ctrl+Click multi-cursor, Ctrl+Click go-to-definition,
    // and right-click context hook.
    let code_left_offset = if options.show_line_numbers || options.show_fold_gutter {
        gutter_width + 10.0
    } else {
        10.0
    };
    let flex_fill = auto_measure || options.class.contains("flex-1");
    let viewport_attrs = build_viewport_attrs(
        handle,
        options,
        code_left_offset,
        effective_vh,
        auto_measure,
        flex_fill,
    );
    let viewport_cursor_cls = if ctrl_link.is_some() {
        "cursor-pointer"
    } else {
        "cursor-text"
    };
    let viewport_node = NodeBlueprint::element(
        Tag::Div,
        vec![
            format!("flex-1 min-w-0 min-h-0 h-full overflow-hidden select-none relative {viewport_cursor_cls}"),
        ],
        viewport_attrs,
        viewport_children,
    );

    // Optional Canvas2D minimap
    let mut body_children = vec![viewport_node];
    if options.show_minimap {
        body_children.push(build_minimap_node(
            handle,
            &ed,
            options,
            &theme,
            scroll_top,
            effective_vh,
            effective_lh,
            flex_fill,
        ));
    }

    // Split body (viewport + minimap)
    let mut root_children = Vec::with_capacity(2);
    root_children.push(NodeBlueprint::element(
        Tag::Div,
        vec!["flex flex-1 min-h-0 w-full overflow-hidden".to_string()],
        Vec::new(),
        body_children,
    ));

    // Optional Monaco-style status bar
    if options.show_status_bar {
        root_children.push(build_status_bar(&ed, &theme));
    }

    // Drop read borrow before wiring root keyboard listener
    let lang_name = ed.language_display_name().to_string();
    drop(ed);

    let base_root_classes = if auto_measure {
        "strata-code-editor flex flex-col flex-1 min-h-0 font-mono rounded-lg border overflow-hidden relative outline-none"
    } else {
        "strata-code-editor flex flex-col font-mono rounded-lg border overflow-hidden relative outline-none"
    };
    let root_classes = if options.class.is_empty() {
        base_root_classes.to_string()
    } else {
        format!("{base_root_classes} {}", options.class)
    };
    let root_attrs = build_root_attrs(handle, options, &theme, &lang_name);

    NodeBlueprint::element(Tag::Div, vec![root_classes], root_attrs, root_children)
}

pub(super) fn compute_gutter_width(options: &CodeEditorOptions) -> f32 {
    let mut w = 18.0; // padding + breakpoint/diagnostic marker + git diff bar
    if options.show_line_numbers {
        w += 42.0;
    }
    if options.show_fold_gutter {
        w += 18.0;
    }
    w
}
