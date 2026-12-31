//! Drop-in interactive Monaco-class `<CodeEditorWidget>` component, reactive `CodeEditorHandle`,
//! and `use_code_editor` hook.
//!
//! Renders a virtualized, fold-aware viewport with line numbers, clickable fold chevrons,
//! diagnostic gutter indicators & inline squiggles, Find & Replace overlay bar, matching
//! bracket highlights, multi-cursor carets & selections, Canvas2D minimap with scrub-to-scroll,
//! Monaco status bar, and full `--strata-editor-*` CSS-variable theming.

#![allow(non_snake_case)]

mod chrome;
mod events;
mod find_bar;
mod handle;
mod handle_lsp;
mod hooks;
mod hover;
mod options;
mod popups;
mod render;
mod rows;
mod spans;
#[cfg(test)]
mod tests;

use std::rc::Rc;

use strata_dom::{NodeBlueprint, View};
use strata_macro::component;

#[cfg(feature = "builtin-syntax")]
use crate::syntax::Language;
use crate::theme::EditorTheme;

pub use handle::CodeEditorHandle;
#[cfg(feature = "builtin-syntax")]
pub use hooks::use_code_editor;
pub use hooks::use_code_editor_raw;
pub use options::CodeEditorOptions;
pub use render::render_interactive_editor;

/// Drop-in Monaco-class interactive `<CodeEditorWidget>` Strata component.
///
/// Supports virtualized rendering, pluggable incremental syntax highlighting, sticky scroll,
/// gutter folding, breakpoints, Git gutter bars, inline color swatches, inlay hints,
/// completion & hover popups, Find & Replace (`Ctrl+F` / `Ctrl+H`), Canvas2D minimap,
/// LSP/syntax diagnostics, multi-cursor editing, and `--strata-editor-*` CSS-variable theming.
#[cfg(feature = "builtin-syntax")]
#[allow(clippy::too_many_arguments)]
#[component]
pub fn CodeEditorWidget(
    handle: CodeEditorHandle,
    language: Option<Language>,
    theme: Option<EditorTheme>,
    show_minimap: Option<bool>,
    show_line_numbers: Option<bool>,
    show_fold_gutter: Option<bool>,
    show_status_bar: Option<bool>,
    read_only: Option<bool>,
    font_size: Option<f32>,
    line_height: Option<f32>,
    viewport_height: Option<f32>,
    on_change: Option<Rc<dyn Fn(String)>>,
    on_change_revision: Option<Rc<dyn Fn(u64)>>,
    on_change_debounce_ms: Option<u64>,
    diagnostics_debounce_ms: Option<u64>,
    class: Option<&'static str>,
) -> View {
    if let Some(lang) = language {
        let needs_switch = handle.inner.borrow().language() != lang;
        if needs_switch {
            handle.inner.borrow_mut().set_language(lang);
        }
    }
    if let Some(ro) = read_only {
        handle.inner.borrow_mut().set_read_only(ro);
    }

    let defaults = CodeEditorOptions::default();
    let options = CodeEditorOptions {
        show_line_numbers: show_line_numbers.unwrap_or(true),
        show_fold_gutter: show_fold_gutter.unwrap_or(true),
        show_minimap: show_minimap.unwrap_or(true),
        show_status_bar: show_status_bar.unwrap_or(true),
        show_sticky_scroll: true,
        read_only: read_only.unwrap_or(false),
        font_size: font_size.unwrap_or(13.0),
        line_height: line_height.unwrap_or(22.0),
        viewport_height,
        theme,
        class: class.unwrap_or("").to_string(),
        on_change,
        on_change_revision,
        on_change_debounce_ms,
        diagnostics_debounce_ms: diagnostics_debounce_ms.or(defaults.diagnostics_debounce_ms),
        ..defaults
    };

    View::new(render_interactive_editor(&handle, &options))
}

/// Raw, zero-grammar interactive `<CodeEditorWidget>` when `builtin-syntax` is disabled.
#[cfg(not(feature = "builtin-syntax"))]
#[allow(clippy::too_many_arguments)]
#[component]
pub fn CodeEditorWidget(
    handle: CodeEditorHandle,
    theme: Option<EditorTheme>,
    show_minimap: Option<bool>,
    show_line_numbers: Option<bool>,
    show_fold_gutter: Option<bool>,
    show_status_bar: Option<bool>,
    read_only: Option<bool>,
    font_size: Option<f32>,
    line_height: Option<f32>,
    viewport_height: Option<f32>,
    on_change: Option<Rc<dyn Fn(String)>>,
    on_change_revision: Option<Rc<dyn Fn(u64)>>,
    on_change_debounce_ms: Option<u64>,
    diagnostics_debounce_ms: Option<u64>,
    class: Option<&'static str>,
) -> View {
    if let Some(ro) = read_only {
        handle.inner.borrow_mut().set_read_only(ro);
    }

    let defaults = CodeEditorOptions::default();
    let options = CodeEditorOptions {
        show_line_numbers: show_line_numbers.unwrap_or(true),
        show_fold_gutter: show_fold_gutter.unwrap_or(true),
        show_minimap: show_minimap.unwrap_or(true),
        show_status_bar: show_status_bar.unwrap_or(true),
        show_sticky_scroll: true,
        read_only: read_only.unwrap_or(false),
        font_size: font_size.unwrap_or(13.0),
        line_height: line_height.unwrap_or(22.0),
        viewport_height,
        theme,
        class: class.unwrap_or("").to_string(),
        on_change,
        on_change_revision,
        on_change_debounce_ms,
        diagnostics_debounce_ms: diagnostics_debounce_ms.or(defaults.diagnostics_debounce_ms),
        ..defaults
    };

    View::new(render_interactive_editor(&handle, &options))
}

/// Alias matching `<CodeEditorView ... />` naming convention.
pub use CodeEditorWidget as CodeEditorView;

/// Test-support entry points (not part of the stable API).
#[doc(hidden)]
pub mod __test_support {
    use super::*;

    /// Renders a fenced hover code line exactly as the hover popup does.
    pub fn hover_code_line(line: &str, lang_tag: &str) -> NodeBlueprint {
        hover::highlight_hover_code_line(line, lang_tag, &EditorTheme::default())
    }

    /// Renders one syntax-highlighted line (lexical tokens) with a caret at end-of-line.
    #[cfg(feature = "builtin-syntax")]
    pub fn highlighted_line_with_eol_caret(
        line: &str,
        lang: Language,
        font_size: f32,
    ) -> Vec<NodeBlueprint> {
        let tokens = crate::syntax::SyntaxHighlighter::tokenize_line_lexical(line, lang);
        spans::build_themed_line_spans_ex(
            line,
            &tokens,
            &EditorTheme::default(),
            &[],
            0,
            &[],
            None,
            &[line.chars().count()],
            &[],
            &[],
            &[],
            22.0,
            crate::code_editor::RenderWhitespace::Selection,
            false,
            font_size,
            true,
            "line",
            None,
        )
    }
}
