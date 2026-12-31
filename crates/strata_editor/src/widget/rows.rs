//! Virtualized editor rows, gutter markers/folding, and sticky scroll header rendering.

use strata_dom::{Attribute, Event, EventType, NodeBlueprint, Tag};

use crate::code_editor::{CodeEditor, RenderWhitespace};
use crate::cursor::Position;
use crate::decorations::{GutterMarker, GutterMarkerKind};
use crate::diagnostics::{DiagnosticSeverity, EditorDiagnostic};
use crate::language::StickyScope;
use crate::theme::EditorTheme;

use super::handle::CodeEditorHandle;
use super::options::CodeEditorOptions;
use super::spans::{build_themed_line_spans, build_themed_line_spans_ex};

pub(super) struct RowRenderCtx<'a> {
    pub(super) handle: &'a CodeEditorHandle,
    pub(super) ed: &'a CodeEditor,
    pub(super) options: &'a CodeEditorOptions,
    pub(super) theme: &'a EditorTheme,
    pub(super) effective_lh: f32,
    pub(super) gutter_width: f32,
    pub(super) caret_vis: bool,
    pub(super) ctrl_link: Option<(usize, usize, usize)>,
    pub(super) primary_pos: Position,
    pub(super) matching_bracket: Option<Position>,
    pub(super) active_search_idx: usize,
    pub(super) active_debug_line: Option<usize>,
    pub(super) has_diags: bool,
    pub(super) has_gutter: bool,
    pub(super) has_swatches: bool,
    pub(super) has_inlays: bool,
}

pub(super) fn build_editor_rows(
    ctx: &RowRenderCtx<'_>,
    visible_slice: &[usize],
) -> Vec<NodeBlueprint> {
    let mut row_nodes = Vec::with_capacity(visible_slice.len());
    for &logical_line in visible_slice {
        if let Some(row) = build_editor_row(ctx, logical_line) {
            row_nodes.push(row);
        }
    }
    row_nodes
}

fn build_editor_row(ctx: &RowRenderCtx<'_>, logical_line: usize) -> Option<NodeBlueprint> {
    let ed = ctx.ed;
    let line_str = ed.buffer().line(logical_line)?;
    let is_active_line = logical_line == ctx.primary_pos.line;
    let is_debug_line = ctx.active_debug_line == Some(logical_line);
    let line_diag_sev = if ctx.has_diags {
        ed.diagnostics().max_severity_on_line(logical_line)
    } else {
        None
    };
    let line_diags = if ctx.has_diags && line_diag_sev.is_some() {
        ed.diagnostics().diagnostics_on_line(logical_line)
    } else {
        Vec::new()
    };
    let gutter_markers = if ctx.has_gutter {
        ed.decorations().gutter_markers_on_line(logical_line)
    } else {
        Vec::new()
    };
    let color_swatches = if ctx.has_swatches {
        ed.decorations().color_swatches_on_line(logical_line)
    } else {
        Vec::new()
    };
    let inlay_hints = if ctx.has_inlays {
        ed.decorations().inlay_hints_on_line(logical_line)
    } else {
        Vec::new()
    };
    let is_fold_start = ed.is_fold_start(logical_line);
    let hidden_count = ed.folded_hidden_count(logical_line);

    let mut row_children = Vec::with_capacity(4);

    // 1. Breakpoint / Diagnostic dot + Line number + Fold chevron + Git gutter diff bar
    if ctx.options.show_line_numbers || ctx.options.show_fold_gutter {
        row_children.push(build_row_gutter(
            ctx,
            logical_line,
            is_active_line,
            is_fold_start,
            line_diag_sev,
            &line_diags,
            &gutter_markers,
        ));
    }

    // 2. Syntax-colored code content with search matches, bracket match, carets,
    //    inline color swatches, inlay hints, diagnostics, and fold badge
    let tokens = ed.tokenize_line_cached(logical_line, line_str);
    let search_matches = if ed.search().is_open {
        ed.search().matches_on_line(logical_line)
    } else {
        Vec::new()
    };
    let line_selections = collect_line_selections(ed, logical_line, line_str);
    let line_carets: Vec<usize> = ed
        .cursors()
        .all()
        .iter()
        .filter(|sel| sel.focus.line == logical_line)
        .map(|sel| sel.focus.col)
        .collect();
    let line_diag_spans = collect_line_diag_spans(logical_line, line_str, &line_diags);

    let mut code_spans = build_themed_line_spans_ex(
        line_str,
        &tokens,
        ctx.theme,
        &search_matches,
        ctx.active_search_idx,
        &line_selections,
        ctx.matching_bracket
            .filter(|p| p.line == logical_line)
            .map(|p| p.col),
        &line_carets,
        &line_diag_spans,
        &color_swatches,
        &inlay_hints,
        ctx.effective_lh,
        ed.render_whitespace(),
        ed.render_control_chars(),
        ctx.options.font_size,
        ctx.caret_vis,
        &ctx.options.cursor_style,
        ctx.ctrl_link
            .filter(|(l, _, _)| *l == logical_line)
            .map(|(_, a, b)| (a, b)),
    );

    if let Some(hidden) = hidden_count {
        code_spans.push(build_fold_badge(ctx.handle, ctx.theme, logical_line, hidden));
    }

    let mut code_attrs = vec![Attribute::property("data-line-index", logical_line.to_string())];
    if line_diag_sev.is_some() {
        code_attrs.push(Attribute::property("data-has-diagnostic", "true"));
    }

    let row_cursor_cls = if ctx.ctrl_link.is_some() {
        "cursor-pointer"
    } else {
        "cursor-text"
    };
    row_children.push(NodeBlueprint::element(
        Tag::Div,
        vec![
            format!("flex-1 min-w-0 h-full flex items-center pl-2.5 pr-4 whitespace-pre font-mono relative overflow-hidden {row_cursor_cls}"),
        ],
        code_attrs,
        code_spans,
    ));

    let row_bg = if is_debug_line {
        format!(
            "height: {:.1}px; line-height: {:.1}px; background-color: rgba(234, 179, 8, 0.16);",
            ctx.effective_lh, ctx.effective_lh
        )
    } else if is_active_line {
        format!(
            "height: {:.1}px; line-height: {:.1}px; background-color: {};",
            ctx.effective_lh, ctx.effective_lh, ctx.theme.line_highlight
        )
    } else {
        format!(
            "height: {:.1}px; line-height: {:.1}px;",
            ctx.effective_lh, ctx.effective_lh
        )
    };

    Some(NodeBlueprint::element(
        Tag::Div,
        vec!["flex items-center w-full shrink-0 overflow-hidden".to_string()],
        vec![
            Attribute::property("data-editor-row", logical_line.to_string()),
            Attribute::property("style", row_bg),
        ],
        row_children,
    ))
}

fn collect_line_selections(
    ed: &CodeEditor,
    logical_line: usize,
    line_str: &str,
) -> Vec<(usize, usize)> {
    ed.cursors()
        .all()
        .iter()
        .filter_map(|sel| {
            let (s, e) = sel.ordered_range();
            if sel.is_collapsed() || logical_line < s.line || logical_line > e.line {
                return None;
            }
            let start_c = if logical_line == s.line { s.col } else { 0 };
            let end_c = if logical_line == e.line {
                e.col
            } else {
                line_str.chars().count()
            };
            Some((start_c, end_c))
        })
        .collect()
}

fn collect_line_diag_spans(
    logical_line: usize,
    line_str: &str,
    line_diags: &[&EditorDiagnostic],
) -> Vec<(usize, usize, DiagnosticSeverity)> {
    let line_char_len = line_str.chars().count();
    line_diags
        .iter()
        .map(|d| {
            let s = if logical_line == d.start.line {
                d.start.col.min(line_char_len)
            } else {
                0
            };
            let e = if logical_line == d.end.line {
                d.end.col.min(line_char_len)
            } else {
                line_char_len
            };
            let end = if e <= s {
                (s + 1).min(line_char_len.max(1))
            } else {
                e
            };
            (s, end, d.severity)
        })
        .collect()
}

fn build_row_gutter(
    ctx: &RowRenderCtx<'_>,
    logical_line: usize,
    is_active_line: bool,
    is_fold_start: bool,
    line_diag_sev: Option<DiagnosticSeverity>,
    line_diags: &[&EditorDiagnostic],
    gutter_markers: &[&GutterMarker],
) -> NodeBlueprint {
    let mut gutter_items = Vec::with_capacity(5);
    gutter_items.push(build_gutter_marker(
        ctx.options,
        ctx.theme,
        logical_line,
        line_diag_sev,
        line_diags,
        gutter_markers,
    ));

    if ctx.options.show_line_numbers {
        gutter_items.push(build_line_number(
            ctx.options,
            ctx.theme,
            logical_line,
            is_active_line,
        ));
    }

    if ctx.options.show_fold_gutter {
        gutter_items.push(build_fold_chevron(
            ctx.handle,
            ctx.ed,
            ctx.theme,
            logical_line,
            is_fold_start,
        ));
    }

    gutter_items.push(build_git_gutter_bar(gutter_markers));

    NodeBlueprint::element(
        Tag::Div,
        vec!["flex items-center h-full pl-1 pr-0.5 select-none shrink-0 border-r".to_string()],
        vec![Attribute::property(
            "style",
            format!(
                "width: {:.0}px; background-color: {}; border-color: {};",
                ctx.gutter_width, ctx.theme.gutter_bg, ctx.theme.border
            ),
        )],
        gutter_items,
    )
}

fn build_gutter_marker(
    options: &CodeEditorOptions,
    theme: &EditorTheme,
    logical_line: usize,
    line_diag_sev: Option<DiagnosticSeverity>,
    line_diags: &[&EditorDiagnostic],
    gutter_markers: &[&GutterMarker],
) -> NodeBlueprint {
    let bp_marker = gutter_markers.iter().find(|m| {
        matches!(
            m.kind,
            GutterMarkerKind::Breakpoint
                | GutterMarkerKind::BreakpointDisabled
                | GutterMarkerKind::BreakpointConditional
                | GutterMarkerKind::DebugCurrentLine
                | GutterMarkerKind::Custom { .. }
        )
    });

    let mut marker_attrs = Vec::new();
    let marker_child: Vec<NodeBlueprint>;
    let marker_class: String;

    if let Some(bm) = bp_marker {
        if let Some(tip) = &bm.tooltip {
            marker_attrs.push(Attribute::property("title", tip.clone()));
        }
        match &bm.kind {
            GutterMarkerKind::Breakpoint => {
                marker_class =
                    "inline-flex items-center justify-center w-3 h-3 mr-0.5 shrink-0 cursor-pointer"
                        .to_string();
                marker_attrs.push(Attribute::property("data-breakpoint", "active"));
                marker_child = vec![NodeBlueprint::element(
                    Tag::Span,
                    vec!["inline-block w-2.5 h-2.5 rounded-full".to_string()],
                    vec![Attribute::property("style", "background-color: #e51400;")],
                    Vec::new(),
                )];
            }
            GutterMarkerKind::BreakpointDisabled => {
                marker_class =
                    "inline-flex items-center justify-center w-3 h-3 mr-0.5 shrink-0 cursor-pointer"
                        .to_string();
                marker_attrs.push(Attribute::property("data-breakpoint", "disabled"));
                marker_child = vec![NodeBlueprint::element(
                    Tag::Span,
                    vec!["inline-block w-2.5 h-2.5 rounded-full border".to_string()],
                    vec![Attribute::property(
                        "style",
                        "border-color: #848484; background-color: transparent;",
                    )],
                    Vec::new(),
                )];
            }
            GutterMarkerKind::BreakpointConditional => {
                marker_class =
                    "inline-flex items-center justify-center w-3 h-3 mr-0.5 shrink-0 cursor-pointer"
                        .to_string();
                marker_attrs.push(Attribute::property("data-breakpoint", "conditional"));
                marker_child = vec![NodeBlueprint::element(
                    Tag::Span,
                    vec!["inline-block w-2.5 h-2.5 rounded-full".to_string()],
                    vec![Attribute::property("style", "background-color: #f97316;")],
                    Vec::new(),
                )];
            }
            GutterMarkerKind::DebugCurrentLine => {
                marker_class =
                    "inline-flex items-center justify-center w-3 h-3 mr-0.5 text-[10px] shrink-0"
                        .to_string();
                marker_attrs.push(Attribute::property("data-debug-current", "true"));
                marker_attrs.push(Attribute::property("style", "color: #eab308;"));
                marker_child = vec![NodeBlueprint::text("▶")];
            }
            GutterMarkerKind::Custom { color, glyph } => {
                marker_class =
                    "inline-flex items-center justify-center w-3 h-3 mr-0.5 text-[10px] shrink-0"
                        .to_string();
                marker_attrs.push(Attribute::property("style", format!("color: {color};")));
                marker_child = vec![NodeBlueprint::text(glyph.clone())];
            }
            _ => {
                marker_class = "inline-block w-3 h-3 mr-0.5 shrink-0".to_string();
                marker_child = Vec::new();
            }
        }
    } else if let Some(sev) = line_diag_sev {
        let tooltip = line_diags
            .first()
            .map(|d| d.message.clone())
            .unwrap_or_default();
        marker_class =
            "inline-flex items-center justify-center w-3 h-3 mr-0.5 shrink-0".to_string();
        marker_attrs.push(Attribute::property("data-diag-severity", sev.label()));
        marker_attrs.push(Attribute::property("title", tooltip));
        marker_child = vec![NodeBlueprint::element(
            Tag::Span,
            vec!["inline-block w-2 h-2 rounded-full".to_string()],
            vec![Attribute::property(
                "style",
                format!("background-color: {};", theme.diagnostic_css(sev)),
            )],
            Vec::new(),
        )];
    } else {
        marker_class =
            "inline-flex items-center justify-center w-3 h-3 mr-0.5 shrink-0 cursor-pointer"
                .to_string();
        marker_child = Vec::new();
    }

    if let Some(on_gutter) = options.on_gutter_click.clone() {
        marker_attrs.push(Attribute::property(
            "data-gutter-click-line",
            logical_line.to_string(),
        ));
        marker_attrs.push(Attribute::event_listener(EventType::Click, move |e: Event| {
            e.stop_propagation();
            on_gutter(logical_line);
        }));
    }

    NodeBlueprint::element(Tag::Span, vec![marker_class], marker_attrs, marker_child)
}

fn build_line_number(
    options: &CodeEditorOptions,
    theme: &EditorTheme,
    logical_line: usize,
    is_active_line: bool,
) -> NodeBlueprint {
    let num_color = if is_active_line {
        &theme.gutter_active_fg
    } else {
        &theme.gutter_fg
    };
    let mut ln_attrs = vec![Attribute::property("style", format!("color: {};", num_color))];
    if let Some(on_gutter) = options.on_gutter_click.clone() {
        ln_attrs.push(Attribute::event_listener(EventType::Click, move |e: Event| {
            e.stop_propagation();
            on_gutter(logical_line);
        }));
    }
    NodeBlueprint::element(
        Tag::Span,
        vec!["w-9 text-right pr-1.5 select-none font-mono text-xs shrink-0 whitespace-nowrap cursor-pointer".to_string()],
        ln_attrs,
        vec![NodeBlueprint::text((logical_line + 1).to_string())],
    )
}

fn build_fold_chevron(
    handle: &CodeEditorHandle,
    ed: &CodeEditor,
    theme: &EditorTheme,
    logical_line: usize,
    is_fold_start: bool,
) -> NodeBlueprint {
    if is_fold_start {
        let is_folded = ed.is_folded(logical_line);
        let chevron = if is_folded { "▸" } else { "▾" };
        let h_fold = handle.clone();
        NodeBlueprint::element(
            Tag::Button,
            vec![
                "w-4 h-4 flex items-center justify-center text-[11px] select-none cursor-pointer bg-transparent border-0 p-0 shrink-0"
                    .to_string(),
            ],
            vec![
                Attribute::property("data-fold-toggle", logical_line.to_string()),
                Attribute::property(
                    "title",
                    if is_folded {
                        "Expand fold"
                    } else {
                        "Collapse fold"
                    },
                ),
                Attribute::property("style", format!("color: {};", theme.gutter_active_fg)),
                Attribute::event_listener(EventType::Click, move |e: Event| {
                    e.stop_propagation();
                    h_fold.with_editor_mut(|editor| {
                        editor.toggle_fold_at(logical_line);
                    });
                }),
            ],
            vec![NodeBlueprint::text(chevron)],
        )
    } else {
        NodeBlueprint::element(
            Tag::Span,
            vec!["w-4 shrink-0 select-none".to_string()],
            Vec::new(),
            Vec::new(),
        )
    }
}

fn build_git_gutter_bar(gutter_markers: &[&GutterMarker]) -> NodeBlueprint {
    let git_marker = gutter_markers.iter().find(|m| {
        matches!(
            m.kind,
            GutterMarkerKind::GitAdded
                | GutterMarkerKind::GitModified
                | GutterMarkerKind::GitDeleted
        )
    });
    if let Some(gm) = git_marker {
        let (git_attr, git_color) = match gm.kind {
            GutterMarkerKind::GitAdded => ("added", "#2ea043"),
            GutterMarkerKind::GitModified => ("modified", "#007acc"),
            GutterMarkerKind::GitDeleted => ("deleted", "#f85149"),
            _ => ("", "transparent"),
        };
        NodeBlueprint::element(
            Tag::Span,
            vec!["inline-block w-[3px] h-full shrink-0 ml-auto".to_string()],
            vec![
                Attribute::property("data-git-gutter", git_attr),
                Attribute::property("style", format!("background-color: {git_color};")),
            ],
            Vec::new(),
        )
    } else {
        NodeBlueprint::element(
            Tag::Span,
            vec!["inline-block w-[3px] h-full shrink-0 ml-auto".to_string()],
            Vec::new(),
            Vec::new(),
        )
    }
}

fn build_fold_badge(
    handle: &CodeEditorHandle,
    theme: &EditorTheme,
    logical_line: usize,
    hidden: usize,
) -> NodeBlueprint {
    let h_unfold = handle.clone();
    NodeBlueprint::element(
        Tag::Button,
        vec![
            "ml-2 px-1.5 py-0.5 rounded text-[11px] font-mono leading-none whitespace-nowrap shrink-0 cursor-pointer border-0"
                .to_string(),
        ],
        vec![
            Attribute::property("data-fold-badge", logical_line.to_string()),
            Attribute::property(
                "style",
                format!(
                    "background-color: {}; color: {};",
                    theme.fold_badge_bg, theme.fold_badge_fg
                ),
            ),
            Attribute::event_listener(EventType::Click, move |e: Event| {
                e.stop_propagation();
                h_unfold.with_editor_mut(|editor| {
                    editor.toggle_fold_at(logical_line);
                });
            }),
        ],
        vec![NodeBlueprint::text(format!("⋯ {hidden} lines"))],
    )
}

pub(super) fn build_sticky_scroll_header(
    handle: &CodeEditorHandle,
    ed: &CodeEditor,
    options: &CodeEditorOptions,
    theme: &EditorTheme,
    sticky_scopes: &[StickyScope],
    effective_lh: f32,
    gutter_width: f32,
) -> NodeBlueprint {
    let mut scope_rows = Vec::with_capacity(sticky_scopes.len());
    for scope in sticky_scopes {
        let jump_line = scope.line_idx;
        let h_jump = handle.clone();
        let sticky_tokens = ed.tokenize_line_cached(jump_line, scope.text.as_str());
        let sticky_spans = build_themed_line_spans(
            scope.text.as_str(),
            &sticky_tokens,
            theme,
            &[],
            0,
            &[],
            None,
            &[],
            &[],
            &[],
            &[],
            effective_lh,
            RenderWhitespace::None,
            false,
            options.font_size,
            false,
            &options.cursor_style,
        );
        scope_rows.push(NodeBlueprint::element(
            Tag::Div,
            vec![
                "flex items-center w-full font-mono cursor-pointer whitespace-pre overflow-hidden shrink-0 hover:bg-white/5"
                    .to_string(),
            ],
            vec![
                Attribute::property("data-sticky-line", jump_line.to_string()),
                Attribute::property(
                    "style",
                    format!(
                        "height: {:.1}px; line-height: {:.1}px; font-size: {:.1}px; color: {};",
                        effective_lh, effective_lh, options.font_size, theme.fg
                    ),
                ),
                Attribute::event_listener(EventType::Click, move |e: Event| {
                    e.stop_propagation();
                    h_jump.with_editor_mut(|editor| {
                        editor.set_scroll_top(jump_line as f32 * effective_lh);
                    });
                }),
            ],
            vec![
                NodeBlueprint::element(
                    Tag::Div,
                    vec!["h-full flex items-center justify-end pr-4 select-none text-xs shrink-0 border-r".to_string()],
                    vec![Attribute::property(
                        "style",
                        format!(
                            "width: {:.0}px; background-color: {}; border-color: {}; color: {};",
                            gutter_width, theme.gutter_bg, theme.border, theme.gutter_fg
                        ),
                    )],
                    vec![NodeBlueprint::text((jump_line + 1).to_string())],
                ),
                NodeBlueprint::element(
                    Tag::Div,
                    vec!["flex-1 min-w-0 h-full flex items-center pl-2.5 pr-4 whitespace-pre font-mono overflow-hidden relative".to_string()],
                    Vec::new(),
                    sticky_spans,
                ),
            ],
        ));
    }
    NodeBlueprint::element(
        Tag::Div,
        vec!["absolute top-0 left-0 right-0 flex flex-col border-b z-20".to_string()],
        vec![
            Attribute::property("data-editor-sticky-scroll", "true"),
            Attribute::property(
                "style",
                format!(
                    "background-color: {}; border-color: {};",
                    theme.bg, theme.border
                ),
            ),
        ],
        scope_rows,
    )
}
