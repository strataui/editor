//! Floating intelligence popups: completion, hover docs, signature help, and code actions.

use strata_dom::{Attribute, Event, EventType, NodeBlueprint, Tag};

use crate::code_editor::CodeEditor;
use crate::theme::EditorTheme;

use super::handle::CodeEditorHandle;
use super::hover::render_hover_markdown;
use super::options::CodeEditorOptions;

pub(super) struct PopupCtx<'a> {
    pub(super) handle: &'a CodeEditorHandle,
    pub(super) ed: &'a CodeEditor,
    pub(super) theme: &'a EditorTheme,
    pub(super) options: &'a CodeEditorOptions,
    pub(super) effective_lh: f32,
    pub(super) effective_vh: f32,
    pub(super) scroll_top: f32,
    pub(super) gutter_width: f32,
}

pub(super) fn build_completion_popup(ctx: &PopupCtx<'_>) -> Option<NodeBlueprint> {
    let comp = &ctx.ed.decorations().completion;
    if !comp.visible || comp.items.is_empty() {
        return None;
    }
    let anchor_row = ctx
        .ed
        .logical_to_display_row(comp.anchor_line)
        .unwrap_or(comp.anchor_line);
    let top_px = ((anchor_row + 1) as f32 * ctx.effective_lh - ctx.scroll_top)
        .clamp(4.0, (ctx.effective_vh - 140.0).max(4.0));
    let left_px = (ctx.gutter_width + 10.0 + ctx.ed.col_to_x(comp.anchor_line, comp.anchor_col))
        .clamp(ctx.gutter_width + 8.0, 520.0);

    let mut comp_rows = Vec::new();
    for (idx, item) in comp.items.iter().take(12).enumerate() {
        let is_sel = idx == comp.selected;
        let h_comp = ctx.handle.clone();
        let on_accept = ctx.options.on_completion_accept.clone();
        let on_chg = ctx.options.on_change.clone();
        let on_chg_rev = ctx.options.on_change_revision.clone();
        let chg_debounce = ctx.options.on_change_debounce_ms;
        let diag_debounce = ctx.options.diagnostics_debounce_ms;
        let row_bg = if is_sel {
            ctx.theme.selection_bg.as_str()
        } else {
            "transparent"
        };
        let mut row_kids = vec![
            NodeBlueprint::element(
                Tag::Span,
                vec!["inline-flex items-center justify-center w-4 h-4 rounded text-[10px] font-bold mr-1.5 shrink-0".to_string()],
                vec![Attribute::property(
                    "style",
                    format!(
                        "background-color: {}; color: {};",
                        ctx.theme.border, ctx.theme.caret
                    ),
                )],
                vec![NodeBlueprint::text(item.kind.short_badge())],
            ),
            NodeBlueprint::element(
                Tag::Span,
                vec!["text-xs font-mono truncate".to_string()],
                vec![Attribute::property(
                    "style",
                    format!("color: {};", ctx.theme.fg),
                )],
                vec![NodeBlueprint::text(item.label.clone())],
            ),
        ];
        if let Some(detail) = &item.detail {
            row_kids.push(NodeBlueprint::element(
                Tag::Span,
                vec!["text-[11px] font-mono ml-auto pl-3 truncate".to_string()],
                vec![Attribute::property(
                    "style",
                    format!("color: {};", ctx.theme.gutter_fg),
                )],
                vec![NodeBlueprint::text(detail.clone())],
            ));
        }
        comp_rows.push(NodeBlueprint::element(
            Tag::Div,
            vec!["flex items-center px-2 py-1 cursor-pointer whitespace-nowrap".to_string()],
            vec![
                Attribute::property("data-completion-item", item.label.clone()),
                Attribute::property("data-selected", if is_sel { "true" } else { "false" }),
                Attribute::property("style", format!("background-color: {row_bg};")),
                Attribute::event_listener(EventType::Click, move |e: Event| {
                    e.stop_propagation();
                    let (accepted, before_rev) = h_comp.with_editor_mut(|editor| {
                        let before_rev = editor.edit_revision();
                        editor.decorations_mut().completion.selected = idx;
                        (editor.accept_completion(), before_rev)
                    });
                    if let (Some(cb), Some(lbl)) = (&on_accept, accepted) {
                        cb(lbl);
                    }
                    h_comp.notify_edit_change(
                        before_rev,
                        on_chg.as_ref(),
                        on_chg_rev.as_ref(),
                        chg_debounce,
                        diag_debounce,
                    );
                }),
            ],
            row_kids,
        ));
    }

    Some(NodeBlueprint::element(
        Tag::Div,
        vec!["absolute flex flex-col rounded border shadow-lg z-30 min-w-[240px] max-w-[420px] overflow-hidden".to_string()],
        vec![
            Attribute::property("data-editor-completion-popup", "true"),
            Attribute::property(
                "style",
                format!(
                    "top: {:.1}px; left: {:.1}px; background-color: {}; border-color: {};",
                    top_px, left_px, ctx.theme.panel_bg, ctx.theme.panel_border
                ),
            ),
        ],
        comp_rows,
    ))
}

pub(super) fn build_hover_popup(ctx: &PopupCtx<'_>) -> Option<NodeBlueprint> {
    let hover = &ctx.ed.decorations().hover;
    if !hover.visible {
        return None;
    }
    let info = hover.info.as_ref()?;
    let anchor_row = ctx
        .ed
        .logical_to_display_row(hover.anchor_line)
        .unwrap_or(hover.anchor_line);
    let max_h = 260.0_f32.min((ctx.effective_vh - 16.0).max(64.0));
    let top_px = ((anchor_row + 1) as f32 * ctx.effective_lh - ctx.scroll_top)
        .clamp(4.0, (ctx.effective_vh - 72.0).max(4.0));
    let max_h_clamped = max_h.min((ctx.effective_vh - top_px - 6.0).max(56.0));
    let left_px = (ctx.gutter_width + 10.0 + ctx.ed.col_to_x(hover.anchor_line, hover.anchor_col))
        .clamp(ctx.gutter_width + 8.0, 440.0);

    let hover_kids = render_hover_markdown(info, ctx.theme);
    let h_hover_enter = ctx.handle.clone();
    let h_hover_leave = ctx.handle.clone();

    Some(NodeBlueprint::element(
        Tag::Div,
        vec!["absolute rounded border px-2.5 py-1.5 text-[12px] font-sans leading-snug shadow-lg z-30 max-w-[460px] max-h-[260px] overflow-y-auto select-text cursor-text flex flex-col gap-0.5".to_string()],
        vec![
            Attribute::property("data-editor-hover-popup", "true"),
            Attribute::property(
                "style",
                format!(
                    "top: {:.1}px; left: {:.1}px; max-height: {:.1}px; background-color: {}; color: {}; border-color: {};",
                    top_px, left_px, max_h_clamped, ctx.theme.panel_bg, ctx.theme.fg, ctx.theme.panel_border
                ),
            ),
            Attribute::event_listener(EventType::MouseMove, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::MouseDown, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::Wheel, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::MouseEnter, move |_| {
                h_hover_enter.ui.pointer_in_hover_popup.set(true);
                if let Some(tid) = h_hover_enter.ui.hover_hide_timer.take() {
                    strata_dom::cancel_timeout(tid);
                }
            }),
            Attribute::event_listener(EventType::MouseLeave, move |_| {
                h_hover_leave.ui.pointer_in_hover_popup.set(false);
                h_hover_leave.schedule_hover_hide();
            }),
        ],
        hover_kids,
    ))
}

pub(super) fn build_signature_help_popup(ctx: &PopupCtx<'_>) -> Option<NodeBlueprint> {
    let sh = &ctx.ed.decorations().signature_help;
    if !sh.visible {
        return None;
    }
    let help = sh.help.as_ref()?;
    let sig = help
        .signatures
        .get(help.active_signature)
        .or_else(|| help.signatures.first())?;
    let anchor_row = ctx
        .ed
        .logical_to_display_row(sh.anchor_line)
        .unwrap_or(sh.anchor_line);
    let top_px = (anchor_row as f32 * ctx.effective_lh - ctx.scroll_top - 42.0)
        .clamp(4.0, (ctx.effective_vh - 64.0).max(4.0));
    let left_px = (ctx.gutter_width + 10.0 + ctx.ed.col_to_x(sh.anchor_line, sh.anchor_col))
        .clamp(ctx.gutter_width + 8.0, 480.0);

    let mut sh_kids = vec![NodeBlueprint::element(
        Tag::Div,
        vec!["font-semibold whitespace-pre-wrap".to_string()],
        vec![Attribute::property(
            "style",
            format!("color: {};", ctx.theme.caret),
        )],
        vec![NodeBlueprint::text(sig.label.clone())],
    )];
    if let Some(doc) = &sig.documentation {
        if !doc.is_empty() {
            sh_kids.push(NodeBlueprint::element(
                Tag::Div,
                vec!["text-[11px] opacity-85 pt-0.5 whitespace-pre-wrap".to_string()],
                Vec::new(),
                vec![NodeBlueprint::text(doc.clone())],
            ));
        }
    }
    Some(NodeBlueprint::element(
        Tag::Div,
        vec!["absolute rounded border px-2.5 py-1 text-xs font-mono shadow-lg z-30 max-w-[520px] max-h-[240px] overflow-y-auto select-text cursor-text flex flex-col".to_string()],
        vec![
            Attribute::property("data-editor-signature-help-popup", "true"),
            Attribute::property(
                "style",
                format!(
                    "top: {:.1}px; left: {:.1}px; background-color: {}; color: {}; border-color: {};",
                    top_px, left_px, ctx.theme.panel_bg, ctx.theme.fg, ctx.theme.panel_border
                ),
            ),
            Attribute::event_listener(EventType::MouseMove, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::MouseDown, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::Wheel, |e: Event| {
                e.stop_propagation();
            }),
        ],
        sh_kids,
    ))
}

pub(super) fn build_code_action_popup(ctx: &PopupCtx<'_>) -> Option<NodeBlueprint> {
    let ca = &ctx.ed.decorations().code_actions;
    if !ca.visible || ca.actions.is_empty() {
        return None;
    }
    let anchor_row = ctx
        .ed
        .logical_to_display_row(ca.anchor_line)
        .unwrap_or(ca.anchor_line);
    let top_px = ((anchor_row + 1) as f32 * ctx.effective_lh - ctx.scroll_top)
        .clamp(4.0, (ctx.effective_vh - 120.0).max(4.0));
    let left_px = (ctx.gutter_width + 10.0 + ctx.ed.col_to_x(ca.anchor_line, ca.anchor_col))
        .clamp(ctx.gutter_width + 8.0, 480.0);

    let mut action_rows = Vec::new();
    for (idx, action) in ca.actions.iter().take(10).enumerate() {
        let is_sel = idx == ca.selected;
        let h_ca = ctx.handle.clone();
        let on_ca = ctx.options.on_code_action.clone();
        let on_chg = ctx.options.on_change.clone();
        let on_chg_rev = ctx.options.on_change_revision.clone();
        let chg_debounce = ctx.options.on_change_debounce_ms;
        let diag_debounce = ctx.options.diagnostics_debounce_ms;
        let row_bg = if is_sel {
            ctx.theme.selection_bg.as_str()
        } else {
            "transparent"
        };
        action_rows.push(NodeBlueprint::element(
            Tag::Div,
            vec!["flex items-center px-2 py-1 cursor-pointer whitespace-nowrap text-xs font-mono".to_string()],
            vec![
                Attribute::property("data-code-action-item", action.title.clone()),
                Attribute::property("data-selected", if is_sel { "true" } else { "false" }),
                Attribute::property(
                    "style",
                    format!("background-color: {row_bg}; color: {};", ctx.theme.fg),
                ),
                Attribute::event_listener(EventType::Click, move |e: Event| {
                    e.stop_propagation();
                    let (accepted, before_rev) = h_ca.with_editor_mut(|editor| {
                        let before_rev = editor.edit_revision();
                        editor.decorations_mut().code_actions.selected = idx;
                        (editor.accept_code_action(), before_rev)
                    });
                    if let (Some(cb), Some(act)) = (&on_ca, accepted) {
                        cb(act);
                    }
                    h_ca.notify_edit_change(
                        before_rev,
                        on_chg.as_ref(),
                        on_chg_rev.as_ref(),
                        chg_debounce,
                        diag_debounce,
                    );
                }),
            ],
            vec![NodeBlueprint::text(action.title.clone())],
        ));
    }

    Some(NodeBlueprint::element(
        Tag::Div,
        vec!["absolute flex flex-col rounded border shadow-lg z-30 min-w-[220px] max-w-[440px] overflow-hidden".to_string()],
        vec![
            Attribute::property("data-editor-code-action-popup", "true"),
            Attribute::property(
                "style",
                format!(
                    "top: {:.1}px; left: {:.1}px; background-color: {}; border-color: {};",
                    top_px, left_px, ctx.theme.panel_bg, ctx.theme.panel_border
                ),
            ),
            Attribute::event_listener(EventType::MouseMove, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::MouseDown, |e: Event| {
                e.stop_propagation();
            }),
            Attribute::event_listener(EventType::Wheel, |e: Event| {
                e.stop_propagation();
            }),
        ],
        action_rows,
    ))
}
