//! Monospace glyph and inline inlay-hint width measurement helpers.

/// Monospace character advance width in pixels using the registered `FONT_MONO` face.
pub(crate) fn mono_char_width_at(font_size: f32) -> f32 {
    let cw = strata_layout::measure_text_bounds_with_family(
        "MMMMMMMMMM",
        font_size,
        1.0,
        None,
        true,
        strata_primitives::AtomId::FONT_MONO,
    )
    .0 / 10.0;
    if cw.is_finite() && cw > 2.0 {
        cw
    } else {
        (font_size * 0.60).max(5.5)
    }
}

/// Width in px of `text` laid out in the monospace face (`FONT_MONO`, no wrapping).
pub(crate) fn measure_mono_text_width(text: &str, font_size: f32) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    if text.is_ascii() && !text.as_bytes().contains(&b'\t') {
        return text.len() as f32 * mono_char_width_at(font_size);
    }
    strata_layout::measure_text_bounds_with_family(
        text,
        font_size,
        1.0,
        None,
        true,
        strata_primitives::AtomId::FONT_MONO,
    )
    .0
}

/// Visual pixel width of an inline inlay hint pill (`text-[11px] font-mono px-1 mx-0.5`).
pub(crate) fn inlay_hint_visual_width(label: &str) -> f32 {
    measure_mono_text_width(label, 11.0) + 12.0
}

/// Cumulative horizontal pixel width of inlay hints appearing before `col` (or at `col` when
/// `include_at_col` is true and `col < line_chars`).
pub(crate) fn inlay_width_offset_for_col(
    inlay_hints: &[&crate::language::InlayHint],
    col: usize,
    include_at_col: bool,
    line_chars: usize,
) -> f32 {
    let mut sum = 0.0_f32;
    for hint in inlay_hints {
        let h_col = hint.col.min(line_chars);
        if h_col < col || (include_at_col && h_col == col && h_col < line_chars) {
            sum += inlay_hint_visual_width(&hint.label);
        }
    }
    sum
}
