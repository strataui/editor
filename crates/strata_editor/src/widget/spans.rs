//! Line span construction, whitespace/control glyph mapping, inline overlays, and text metrics.

use strata_dom::{Attribute, NodeBlueprint, Tag};

use crate::code_editor::RenderWhitespace;
use crate::diagnostics::DiagnosticSeverity;
use crate::language::{DetectedColor, InlayHint, SyntaxToken, TokenType};
use crate::search::SearchMatch;
use crate::theme::EditorTheme;

#[inline]
pub(super) fn char_slice_to_str(s: &str, start_char: usize, end_char: usize) -> &str {
    if start_char >= end_char {
        return "";
    }
    let start_byte = s
        .char_indices()
        .nth(start_char)
        .map(|(b, _)| b)
        .unwrap_or(s.len());
    let end_byte = s
        .char_indices()
        .nth(end_char)
        .map(|(b, _)| b)
        .unwrap_or(s.len());
    if start_byte <= end_byte {
        &s[start_byte..end_byte]
    } else {
        ""
    }
}

/// Monospace character advance width in pixels using the registered `FONT_MONO` face.
pub(super) fn cached_mono_char_width(font_size: f32) -> f32 {
    crate::code_editor::mono_char_width_at(font_size)
}

/// Width in px of `prefix` laid out in the monospace face (`FONT_MONO`, no wrapping).
pub(super) fn measure_mono_prefix_width(prefix: &str, font_size: f32) -> f32 {
    crate::code_editor::measure_mono_text_width(prefix, font_size)
}

/// Width in px that a source slice must advance (`N * char_width` for plain ASCII), or `None`
/// when the slice contains tabs / non-ASCII glyphs that need real shaping.
fn exact_ascii_span_width(src: &str, font_size: f32) -> Option<f32> {
    if !src.is_empty() && src.is_ascii() && !src.as_bytes().contains(&b'\t') {
        Some(measure_mono_prefix_width(src, font_size))
    } else {
        None
    }
}

fn make_code_span(text: String, style: Option<&str>, width_px: Option<f32>) -> NodeBlueprint {
    let mut css = style.unwrap_or("").trim().to_string();
    if let Some(w) = width_px.filter(|w| w.is_finite() && *w > 0.0) {
        if !css.is_empty() && !css.ends_with(';') {
            css.push(';');
        }
        if !css.is_empty() {
            css.push(' ');
        }
        css.push_str(&format!("width: {w:.3}px;"));
    }
    let attrs = if css.is_empty() {
        Vec::new()
    } else {
        vec![Attribute::property("style", css)]
    };
    NodeBlueprint::element(
        Tag::Span,
        vec!["whitespace-pre shrink-0 pointer-events-none".to_string()],
        attrs,
        vec![NodeBlueprint::text(text)],
    )
}

fn make_caret_anchor_abs(
    col: usize,
    left_px: f32,
    caret_color: &str,
    line_height: f32,
    caret_visible: bool,
    cursor_style: &str,
) -> NodeBlueprint {
    let caret_h = (line_height - 4.0).max(12.0);
    let top_px = ((line_height - caret_h) * 0.5).max(0.0);
    let opacity = if caret_visible { "1" } else { "0" };
    let style = match cursor_style {
        "block" => format!(
            "left: {left_px:.2}px; top: {top_px:.2}px; width: 8px; height: {caret_h:.1}px; background-color: {caret_color}; opacity: {};",
            if caret_visible { "0.65" } else { "0" }
        ),
        "underline" => format!(
            "left: {left_px:.2}px; top: {:.2}px; width: 8px; height: 2px; background-color: {caret_color}; opacity: {opacity};",
            top_px + caret_h - 2.0
        ),
        _ => format!(
            "left: {left_px:.2}px; top: {top_px:.2}px; width: 2px; height: {caret_h:.1}px; background-color: {caret_color}; opacity: {opacity};"
        ),
    };
    NodeBlueprint::element(
        Tag::Div,
        vec!["absolute pointer-events-none z-20".to_string()],
        vec![
            Attribute::property("data-editor-caret-anchor", col.to_string()),
            Attribute::property("data-editor-caret-col", col.to_string()),
            Attribute::property(
                "data-editor-caret-visible",
                if caret_visible { "true" } else { "false" },
            ),
            Attribute::property("style", style),
        ],
        Vec::new(),
    )
}

fn make_color_swatch(color: &DetectedColor) -> NodeBlueprint {
    NodeBlueprint::element(
        Tag::Span,
        vec![
            "inline-block w-[10px] h-[10px] mr-[4px] ml-[1px] rounded-[2px] border align-middle shrink-0 pointer-events-none"
                .to_string(),
        ],
        vec![
            Attribute::property("data-color-swatch", color.css_color.clone()),
            Attribute::property("title", color.css_color.clone()),
            Attribute::property(
                "style",
                format!(
                    "background-color: {}; border-color: rgba(255,255,255,0.45);",
                    color.css_color
                ),
            ),
        ],
        Vec::new(),
    )
}

fn make_inlay_hint(hint: &InlayHint, theme: &EditorTheme) -> NodeBlueprint {
    NodeBlueprint::element(
        Tag::Span,
        vec!["inline-block px-1 mx-0.5 rounded text-[11px] font-mono select-none shrink-0 pointer-events-none".to_string()],
        vec![
            Attribute::property("data-inlay-hint", hint.label.clone()),
            Attribute::property(
                "style",
                format!(
                    "background-color: {}; color: {}; opacity: 0.85;",
                    theme.panel_bg, theme.gutter_fg
                ),
            ),
        ],
        vec![NodeBlueprint::text(hint.label.clone())],
    )
}

#[allow(clippy::too_many_arguments)]
fn transform_display_chars(
    piece: &str,
    piece_char_start: usize,
    line_chars: &[char],
    leading_ws_end: usize,
    trailing_ws_start: usize,
    selections: &[(usize, usize)],
    render_whitespace: RenderWhitespace,
    render_control_chars: bool,
) -> String {
    let needs_ws = render_whitespace != RenderWhitespace::None
        && piece.chars().any(|c| c == ' ' || c == '\t');
    let needs_ctrl = render_control_chars
        && piece
            .chars()
            .any(|c| c.is_control() && c != '\t' && c != '\n' && c != '\r');
    if !needs_ws && !needs_ctrl {
        return piece.to_string();
    }

    let mut out = String::with_capacity(piece.len() + 8);
    for (offset, ch) in piece.chars().enumerate() {
        let col = piece_char_start + offset;
        if ch == ' ' || ch == '\t' {
            let show_ws = match render_whitespace {
                RenderWhitespace::None => false,
                RenderWhitespace::All => true,
                RenderWhitespace::Trailing => col >= trailing_ws_start,
                // Never swap glyphs on selection: advances must stay identical.
                RenderWhitespace::Selection => {
                    let _ = selections;
                    false
                }
                RenderWhitespace::Boundary => {
                    col < leading_ws_end
                        || col >= trailing_ws_start
                        || (col > 0 && line_chars.get(col - 1) == Some(&' '))
                        || line_chars.get(col + 1) == Some(&' ')
                }
            };
            if show_ws {
                out.push(if ch == '\t' { '→' } else { '·' });
            } else {
                out.push(ch);
            }
        } else if render_control_chars && ch.is_control() && ch != '\n' && ch != '\r' {
            let code = ch as u32;
            if code < 32 {
                out.push('^');
                out.push((b'@' + code as u8) as char);
            } else {
                out.push('\u{FFFD}');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

struct LineWhitespaceInfo {
    needs_char_vec: bool,
    line_char_vec: Vec<char>,
    line_chars: usize,
    leading_ws_end: usize,
    trailing_ws_start: usize,
}

fn compute_whitespace_info(
    line_text: &str,
    render_whitespace: RenderWhitespace,
    render_control_chars: bool,
) -> LineWhitespaceInfo {
    let needs_char_vec = matches!(
        render_whitespace,
        RenderWhitespace::All | RenderWhitespace::Trailing | RenderWhitespace::Boundary
    ) || render_control_chars;
    let line_char_vec: Vec<char> = if needs_char_vec {
        line_text.chars().collect()
    } else {
        Vec::new()
    };
    let line_chars = if needs_char_vec {
        line_char_vec.len()
    } else if line_text.is_ascii() {
        line_text.len()
    } else {
        line_text.chars().count()
    };
    let leading_ws_end = if needs_char_vec {
        line_char_vec
            .iter()
            .take_while(|c| **c == ' ' || **c == '\t')
            .count()
    } else {
        0
    };
    let trailing_ws_start = if needs_char_vec {
        line_char_vec
            .iter()
            .rposition(|c| *c != ' ' && *c != '\t')
            .map(|i| i + 1)
            .unwrap_or(0)
    } else {
        0
    };
    LineWhitespaceInfo {
        needs_char_vec,
        line_char_vec,
        line_chars,
        leading_ws_end,
        trailing_ws_start,
    }
}

fn build_base_token_runs(
    line_text: &str,
    tokens: &[SyntaxToken],
    theme: &EditorTheme,
    line_chars: usize,
) -> Vec<(usize, usize, String, String)> {
    let mut base_runs: Vec<(usize, usize, String, String)> = Vec::new();
    if tokens.is_empty() {
        if !line_text.is_empty() {
            base_runs.push((0, line_chars, line_text.to_string(), String::new()));
        }
        return base_runs;
    }

    let mut last_byte = 0usize;
    let mut cur_char = 0usize;
    for tok in tokens {
        let start_b = tok.start_col.min(line_text.len());
        let end_b = tok.end_col.min(line_text.len());
        if start_b > last_byte
            && line_text.is_char_boundary(last_byte)
            && line_text.is_char_boundary(start_b)
        {
            let gap = &line_text[last_byte..start_b];
            let gap_len = gap.chars().count();
            base_runs.push((cur_char, cur_char + gap_len, gap.to_string(), String::new()));
            cur_char += gap_len;
        }

        let tok_char_start = if line_text.is_char_boundary(start_b) {
            line_text[..start_b].chars().count()
        } else {
            cur_char
        };
        let tok_char_len = tok.text.chars().count();
        let tok_char_end = tok_char_start + tok_char_len;

        let mut base_style = format!("color: {};", theme.token_css(tok.token_type));
        if matches!(
            tok.token_type,
            TokenType::Keyword | TokenType::ControlFlow | TokenType::Heading
        ) {
            base_style.push_str(" font-weight: 600;");
        } else if matches!(
            tok.token_type,
            TokenType::Comment | TokenType::DocComment
        ) {
            base_style.push_str(" font-style: italic;");
        }
        base_runs.push((tok_char_start, tok_char_end, tok.text.clone(), base_style));
        last_byte = end_b.max(last_byte);
        cur_char = tok_char_end;
    }
    if last_byte < line_text.len() && line_text.is_char_boundary(last_byte) {
        let tail = &line_text[last_byte..];
        let tail_len = tail.chars().count();
        base_runs.push((cur_char, cur_char + tail_len, tail.to_string(), String::new()));
    }
    base_runs
}

fn split_and_decorate_runs(
    base_runs: Vec<(usize, usize, String, String)>,
    theme: &EditorTheme,
    line_diag_spans: &[(usize, usize, DiagnosticSeverity)],
    ctrl_link_span: Option<(usize, usize)>,
    line_chars: usize,
) -> Vec<(usize, usize, String, String)> {
    let decorate_style = |base: String, char_start: usize, char_end: usize| -> String {
        let mut style = base;
        if let Some((ls, le)) = ctrl_link_span {
            if char_start < le && char_end > ls {
                style.push_str(&format!(
                    " text-decoration: underline; color: {};",
                    theme.tok_link
                ));
            }
        }
        if let Some(sev) = line_diag_spans
            .iter()
            .filter(|&&(ds, de, _)| char_start < de && char_end > ds)
            .map(|&(_, _, s)| s)
            .max()
        {
            style.push_str(&format!(
                " border-bottom: 2px dotted {};",
                theme.diagnostic_css(sev)
            ));
        }
        style
    };

    let mut split_cols: Vec<usize> = Vec::new();
    for &(ds, de, _) in line_diag_spans {
        split_cols.push(ds.min(line_chars));
        split_cols.push(de.min(line_chars));
    }
    if let Some((ls, le)) = ctrl_link_span {
        split_cols.push(ls.min(line_chars));
        split_cols.push(le.min(line_chars));
    }
    split_cols.sort_unstable();
    split_cols.dedup();

    let mut runs: Vec<(usize, usize, String, String)> =
        Vec::with_capacity(base_runs.len() + split_cols.len());
    for (r_start, r_end, text, base_style) in base_runs {
        if split_cols.is_empty() {
            let st = decorate_style(base_style, r_start, r_end);
            runs.push((r_start, r_end, text, st));
            continue;
        }
        let mut cursor = r_start;
        for &cut in &split_cols {
            if cut > cursor && cut < r_end {
                let piece = char_slice_to_str(&text, cursor - r_start, cut - r_start);
                if !piece.is_empty() {
                    let st = decorate_style(base_style.clone(), cursor, cut);
                    runs.push((cursor, cut, piece.to_string(), st));
                }
                cursor = cut;
            }
        }
        if cursor == r_start {
            let st = decorate_style(base_style, r_start, r_end);
            runs.push((r_start, r_end, text, st));
        } else if cursor < r_end {
            let tail = char_slice_to_str(&text, cursor - r_start, r_end - r_start);
            if !tail.is_empty() {
                let st = decorate_style(base_style, cursor, r_end);
                runs.push((cursor, r_end, tail.to_string(), st));
            }
        }
    }
    runs
}

#[allow(clippy::too_many_arguments)]
fn build_line_overlays(
    theme: &EditorTheme,
    search_matches: &[(usize, &SearchMatch)],
    active_search_idx: usize,
    selections: &[(usize, usize)],
    matching_bracket_col: Option<usize>,
    line_chars: usize,
    col_x: &impl Fn(usize, bool) -> f32,
) -> Vec<NodeBlueprint> {
    let mut overlays: Vec<NodeBlueprint> = Vec::new();
    let overlay = |attr: &str, val: String, x0: f32, x1: f32, bg: &str| {
        NodeBlueprint::element(
            Tag::Div,
            vec!["absolute top-0 bottom-0 pointer-events-none z-0".to_string()],
            vec![
                Attribute::property(attr.to_string(), val),
                Attribute::property(
                    "style",
                    format!(
                        "left: {x0:.2}px; width: {:.2}px; background-color: {bg}; border-radius: 2px;",
                        (x1 - x0).max(0.0)
                    ),
                ),
            ],
            Vec::new(),
        )
    };
    for &(idx, m) in search_matches {
        let (s_col, e_col) = (m.start.col.min(line_chars), m.end.col.min(line_chars));
        if e_col <= s_col {
            continue;
        }
        let bg = if idx == active_search_idx {
            &theme.find_active_bg
        } else {
            &theme.find_match_bg
        };
        let x0 = col_x(s_col, true);
        let x1 = col_x(e_col, false);
        overlays.push(overlay(
            "data-editor-search-match",
            format!("{s_col}-{e_col}"),
            x0,
            x1,
            bg,
        ));
    }
    if let Some(b_col) = matching_bracket_col {
        if b_col < line_chars {
            let x0 = col_x(b_col, true);
            let x1 = col_x((b_col + 1).min(line_chars), false);
            overlays.push(overlay(
                "data-editor-bracket-match",
                b_col.to_string(),
                x0,
                x1,
                &theme.bracket_match_bg,
            ));
        }
    }
    for &(s_col, e_col) in selections {
        let (s_col, e_col) = (s_col.min(line_chars), e_col.min(line_chars));
        if e_col <= s_col {
            continue;
        }
        let x0 = col_x(s_col, true);
        let x1 = col_x(e_col, false);
        overlays.push(NodeBlueprint::element(
            Tag::Div,
            vec!["absolute top-0 bottom-0 pointer-events-none z-0".to_string()],
            vec![
                Attribute::property("data-editor-selection", format!("{s_col}-{e_col}")),
                Attribute::property(
                    "style",
                    format!(
                        "left: {x0:.2}px; width: {:.2}px; background-color: {};",
                        (x1 - x0).max(0.0),
                        theme.selection_bg
                    ),
                ),
            ],
            Vec::new(),
        ));
    }
    overlays
}

#[derive(Clone, Copy)]
enum InlinePoint<'a> {
    Swatch(&'a DetectedColor),
    Inlay(&'a InlayHint),
}

#[allow(clippy::too_many_arguments)]
fn interleave_runs_and_inline_points(
    runs: Vec<(usize, usize, String, String)>,
    points: Vec<(usize, u8, InlinePoint<'_>)>,
    theme: &EditorTheme,
    ws: &LineWhitespaceInfo,
    selections: &[(usize, usize)],
    render_whitespace: RenderWhitespace,
    render_control_chars: bool,
    font_size: f32,
) -> Vec<NodeBlueprint> {
    let emit_point = |nodes: &mut Vec<NodeBlueprint>, pt: InlinePoint<'_>| match pt {
        InlinePoint::Swatch(sw) => nodes.push(make_color_swatch(sw)),
        InlinePoint::Inlay(hint) => nodes.push(make_inlay_hint(hint, theme)),
    };

    let mut nodes = Vec::with_capacity(runs.len() + points.len() * 2);
    let mut pt_idx = 0usize;

    for (r_start, r_end, text, style) in runs {
        while pt_idx < points.len() && points[pt_idx].0 <= r_start {
            emit_point(&mut nodes, points[pt_idx].2);
            pt_idx += 1;
        }

        let mut local_start = 0usize;
        let run_len = r_end.saturating_sub(r_start);
        while pt_idx < points.len() && points[pt_idx].0 < r_end {
            let col = points[pt_idx].0;
            let split_at = col.saturating_sub(r_start).min(run_len);
            if split_at > local_start {
                let piece = char_slice_to_str(&text, local_start, split_at);
                if !piece.is_empty() {
                    let rendered = transform_display_chars(
                        piece,
                        r_start + local_start,
                        &ws.line_char_vec,
                        ws.leading_ws_end,
                        ws.trailing_ws_start,
                        selections,
                        render_whitespace,
                        render_control_chars,
                    );
                    nodes.push(make_code_span(
                        rendered,
                        Some(style.as_str()),
                        exact_ascii_span_width(piece, font_size),
                    ));
                }
            }
            emit_point(&mut nodes, points[pt_idx].2);
            local_start = split_at;
            pt_idx += 1;
        }

        if local_start == 0 {
            if !text.is_empty() {
                let src_w = exact_ascii_span_width(&text, font_size);
                let rendered = if ws.needs_char_vec {
                    transform_display_chars(
                        &text,
                        r_start,
                        &ws.line_char_vec,
                        ws.leading_ws_end,
                        ws.trailing_ws_start,
                        selections,
                        render_whitespace,
                        render_control_chars,
                    )
                } else {
                    text
                };
                nodes.push(make_code_span(rendered, Some(style.as_str()), src_w));
            }
        } else if local_start < run_len {
            let tail = char_slice_to_str(&text, local_start, run_len);
            if !tail.is_empty() {
                let rendered = if ws.needs_char_vec {
                    transform_display_chars(
                        tail,
                        r_start + local_start,
                        &ws.line_char_vec,
                        ws.leading_ws_end,
                        ws.trailing_ws_start,
                        selections,
                        render_whitespace,
                        render_control_chars,
                    )
                } else {
                    tail.to_string()
                };
                nodes.push(make_code_span(
                    rendered,
                    Some(style.as_str()),
                    exact_ascii_span_width(tail, font_size),
                ));
            }
        }
    }

    while pt_idx < points.len() {
        emit_point(&mut nodes, points[pt_idx].2);
        pt_idx += 1;
    }

    nodes
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_themed_line_spans(
    line_text: &str,
    tokens: &[SyntaxToken],
    theme: &EditorTheme,
    search_matches: &[(usize, &SearchMatch)],
    active_search_idx: usize,
    selections: &[(usize, usize)],
    matching_bracket_col: Option<usize>,
    carets: &[usize],
    line_diag_spans: &[(usize, usize, DiagnosticSeverity)],
    color_swatches: &[&DetectedColor],
    inlay_hints: &[&InlayHint],
    line_height: f32,
    render_whitespace: RenderWhitespace,
    render_control_chars: bool,
    font_size: f32,
    caret_visible: bool,
    cursor_style: &str,
) -> Vec<NodeBlueprint> {
    build_themed_line_spans_ex(
        line_text, tokens, theme, search_matches, active_search_idx, selections,
        matching_bracket_col, carets, line_diag_spans, color_swatches, inlay_hints, line_height,
        render_whitespace, render_control_chars, font_size, caret_visible, cursor_style, None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_themed_line_spans_ex(
    line_text: &str,
    tokens: &[SyntaxToken],
    theme: &EditorTheme,
    search_matches: &[(usize, &SearchMatch)],
    active_search_idx: usize,
    selections: &[(usize, usize)],
    matching_bracket_col: Option<usize>,
    carets: &[usize],
    line_diag_spans: &[(usize, usize, DiagnosticSeverity)],
    color_swatches: &[&DetectedColor],
    inlay_hints: &[&InlayHint],
    line_height: f32,
    render_whitespace: RenderWhitespace,
    render_control_chars: bool,
    font_size: f32,
    caret_visible: bool,
    cursor_style: &str,
    ctrl_link_span: Option<(usize, usize)>,
) -> Vec<NodeBlueprint> {
    let ws = compute_whitespace_info(line_text, render_whitespace, render_control_chars);

    // 1. Build contiguous base token runs covering `line_text` and split at exact
    //    diagnostic / link boundaries so highlights and squiggles align to exact characters.
    let base_runs = build_base_token_runs(line_text, tokens, theme, ws.line_chars);
    let runs = split_and_decorate_runs(
        base_runs,
        theme,
        line_diag_spans,
        ctrl_link_span,
        ws.line_chars,
    );

    // 2. Collect inline injection points (color swatches, inlay hints) sorted by char column.
    let mut points: Vec<(usize, u8, InlinePoint<'_>)> =
        Vec::with_capacity(carets.len() + color_swatches.len() + inlay_hints.len());
    for sw in color_swatches {
        points.push((sw.start_col.min(ws.line_chars), 0, InlinePoint::Swatch(sw)));
    }
    for hint in inlay_hints {
        points.push((hint.col.min(ws.line_chars), 1, InlinePoint::Inlay(hint)));
    }
    let mut clamped_carets: Vec<usize> = carets.iter().map(|&c| c.min(ws.line_chars)).collect();
    clamped_carets.sort_unstable();
    clamped_carets.dedup();
    points.sort_by_key(|&(col, order, _)| (col, order));

    let pad_left = 10.0_f32;
    let col_x = |c: usize, include_at_col: bool| -> f32 {
        pad_left
            + measure_mono_prefix_width(char_slice_to_str(line_text, 0, c), font_size)
            + crate::code_editor::inlay_width_offset_for_col(
                inlay_hints,
                c,
                include_at_col,
                ws.line_chars,
            )
    };

    let mut out = build_line_overlays(
        theme,
        search_matches,
        active_search_idx,
        selections,
        matching_bracket_col,
        ws.line_chars,
        &col_x,
    );
    let text_nodes = interleave_runs_and_inline_points(
        runs,
        points,
        theme,
        &ws,
        selections,
        render_whitespace,
        render_control_chars,
        font_size,
    );

    // One stacking wrapper for all text runs (instead of one per token span) keeps the display
    // list free of per-span clip/stacking churn while text still paints above the overlays.
    if !text_nodes.is_empty() {
        out.push(NodeBlueprint::element(
            Tag::Div,
            vec!["relative z-10 flex items-center whitespace-pre shrink-0 pointer-events-none".to_string()],
            vec![Attribute::property("data-editor-line-text", "true")],
            text_nodes,
        ));
    }

    for c in clamped_carets {
        let left_px = col_x(c, false);
        out.push(make_caret_anchor_abs(
            c,
            left_px,
            &theme.caret,
            line_height,
            caret_visible,
            cursor_style,
        ));
    }

    out
}
