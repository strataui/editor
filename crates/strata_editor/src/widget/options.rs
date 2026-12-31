//! Visual and behavioral configuration options for `<CodeEditorWidget>`.

use std::rc::Rc;
#[cfg(feature = "builtin-lsp")]
use std::sync::Arc;

use crate::diagnostics::EditorDiagnostic;
use crate::language::{CodeAction, LanguageRegistry, SourceLocation};
use crate::minimap::MinimapConfig;
use crate::theme::EditorTheme;

/// Visual and behavioral configuration for interactive `<CodeEditorWidget>` rendering.
#[derive(Clone)]
pub struct CodeEditorOptions {
    pub show_line_numbers: bool,
    pub show_fold_gutter: bool,
    pub show_minimap: bool,
    pub show_status_bar: bool,
    pub show_sticky_scroll: bool,
    pub read_only: bool,
    pub font_size: f32,
    pub line_height: f32,
    /// Explicit pixel height for the code viewport, or `None` (default) to automatically
    /// measure the laid-out `flex-1 min-h-0` container height via resize observer.
    pub viewport_height: Option<f32>,
    /// Controls cursor blink visibility (`true` = visible, `false` = blink-off phase).
    pub caret_visible: bool,
    /// Caret geometry style (`"line"`, `"block"`, `"underline"`).
    pub cursor_style: String,
    pub minimap: MinimapConfig,
    pub theme: Option<EditorTheme>,
    pub class: String,
    pub on_change: Option<Rc<dyn Fn(String)>>,
    /// Lightweight O(1) edit notification invoked immediately on buffer mutation with the
    /// monotonic `edit_revision()` without materializing a full-document `String`.
    pub on_change_revision: Option<Rc<dyn Fn(u64)>>,
    /// Optional debounce delay (in milliseconds) for `on_change` full-text callbacks.
    /// When `Some(ms)` with `ms > 0`, `editor.text()` is deferred until typing pauses.
    pub on_change_debounce_ms: Option<u64>,
    /// Optional debounce delay (in milliseconds) for incremental syntax diagnostics
    /// (`Some(150)` default; `None` or `Some(0)` runs synchronously on every edit).
    pub diagnostics_debounce_ms: Option<u64>,
    pub on_gutter_click: Option<Rc<dyn Fn(usize)>>,
    pub on_completion_accept: Option<Rc<dyn Fn(String)>>,
    pub on_context_menu: Option<Rc<dyn Fn(f32, f32)>>,
    pub on_focus: Option<Rc<dyn Fn()>>,
    /// Optional [`LanguageRegistry`] for in-process completion, hover, definition, signature help,
    /// code action, inlay hint, and formatting providers.
    pub language_registry: Option<LanguageRegistry>,
    /// Optional document URI (e.g. `"file:///workspace/src/main.cpp"`) passed into `RequestContext` & LSP.
    pub document_uri: Option<String>,
    /// Optional workspace root directory path or URI passed into `RequestContext`.
    pub workspace_root: Option<String>,
    /// Optional non-blocking [`crate::lsp::LspClient`] attached to this editor widget.
    #[cfg(feature = "builtin-lsp")]
    pub lsp_client: Option<Arc<crate::lsp::LspClient>>,
    /// Optional callback invoked when Go-to-Definition (`F12` / `Ctrl+Click`) resolves a [`SourceLocation`].
    pub on_goto_definition: Option<Rc<dyn Fn(SourceLocation)>>,
    /// Optional callback invoked when a [`CodeAction`] (`Ctrl+.`) is accepted.
    pub on_code_action: Option<Rc<dyn Fn(CodeAction)>>,
    /// Optional callback invoked (deferred, never re-entrantly during render) whenever the
    /// editor's diagnostics collection changes (syntax or LSP/external diagnostics).
    pub on_diagnostics_change: Option<Rc<dyn Fn(&[EditorDiagnostic])>>,
    /// When `true`, the editor runs its own 530ms caret blink timer (no host timer required).
    pub auto_blink_caret: bool,
}

impl std::fmt::Debug for CodeEditorOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut ds = f.debug_struct("CodeEditorOptions");
        ds.field("show_line_numbers", &self.show_line_numbers)
            .field("show_fold_gutter", &self.show_fold_gutter)
            .field("show_minimap", &self.show_minimap)
            .field("show_status_bar", &self.show_status_bar)
            .field("show_sticky_scroll", &self.show_sticky_scroll)
            .field("read_only", &self.read_only)
            .field("font_size", &self.font_size)
            .field("line_height", &self.line_height)
            .field("viewport_height", &self.viewport_height)
            .field("caret_visible", &self.caret_visible)
            .field("cursor_style", &self.cursor_style)
            .field("minimap", &self.minimap)
            .field("theme", &self.theme)
            .field("class", &self.class)
            .field("on_change", &self.on_change.as_ref().map(|_| "<callback>"))
            .field(
                "on_change_revision",
                &self.on_change_revision.as_ref().map(|_| "<callback>"),
            )
            .field("on_change_debounce_ms", &self.on_change_debounce_ms)
            .field("diagnostics_debounce_ms", &self.diagnostics_debounce_ms)
            .field(
                "on_gutter_click",
                &self.on_gutter_click.as_ref().map(|_| "<callback>"),
            )
            .field(
                "on_completion_accept",
                &self.on_completion_accept.as_ref().map(|_| "<callback>"),
            )
            .field(
                "on_context_menu",
                &self.on_context_menu.as_ref().map(|_| "<callback>"),
            )
            .field("on_focus", &self.on_focus.as_ref().map(|_| "<callback>"))
            .field("language_registry", &self.language_registry.is_some())
            .field("document_uri", &self.document_uri)
            .field("workspace_root", &self.workspace_root)
            .field(
                "on_goto_definition",
                &self.on_goto_definition.as_ref().map(|_| "<callback>"),
            )
            .field(
                "on_code_action",
                &self.on_code_action.as_ref().map(|_| "<callback>"),
            )
            .field(
                "on_diagnostics_change",
                &self.on_diagnostics_change.as_ref().map(|_| "<callback>"),
            )
            .field("auto_blink_caret", &self.auto_blink_caret);
        #[cfg(feature = "builtin-lsp")]
        ds.field("lsp_client", &self.lsp_client.is_some());
        ds.finish()
    }
}

impl Default for CodeEditorOptions {
    fn default() -> Self {
        Self {
            show_line_numbers: true,
            show_fold_gutter: true,
            show_minimap: true,
            show_status_bar: true,
            show_sticky_scroll: true,
            read_only: false,
            font_size: 13.0,
            line_height: 22.0,
            viewport_height: None,
            caret_visible: true,
            cursor_style: "line".to_string(),
            minimap: MinimapConfig::default(),
            theme: None,
            class: String::new(),
            on_change: None,
            on_change_revision: None,
            on_change_debounce_ms: None,
            diagnostics_debounce_ms: Some(150),
            on_gutter_click: None,
            on_completion_accept: None,
            on_context_menu: None,
            on_focus: None,
            language_registry: None,
            document_uri: None,
            workspace_root: None,
            #[cfg(feature = "builtin-lsp")]
            lsp_client: None,
            on_goto_definition: None,
            on_code_action: None,
            on_diagnostics_change: None,
            auto_blink_caret: false,
        }
    }
}
