//! Reactive Strata hooks for constructing persistent [`CodeEditorHandle`] instances.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use strata_dom::{use_ref, use_signal};

use crate::code_editor::CodeEditor;
use crate::minimap::MinimapCache;
#[cfg(feature = "builtin-syntax")]
use crate::syntax::Language;

use super::handle::{CodeEditorHandle, PendingChangeState};
#[cfg(feature = "builtin-lsp")]
use super::handle_lsp::LspAttachment;

#[cfg(feature = "builtin-lsp")]
type EditorHookState = (
    Rc<RefCell<CodeEditor>>,
    Rc<Cell<bool>>,
    Rc<Cell<Option<f32>>>,
    Rc<RefCell<Option<MinimapCache>>>,
    Rc<RefCell<PendingChangeState>>,
    Rc<RefCell<Option<LspAttachment>>>,
);

#[cfg(not(feature = "builtin-lsp"))]
type EditorHookState = (
    Rc<RefCell<CodeEditor>>,
    Rc<Cell<bool>>,
    Rc<Cell<Option<f32>>>,
    Rc<RefCell<Option<MinimapCache>>>,
    Rc<RefCell<PendingChangeState>>,
);

fn use_code_editor_with(init: impl FnOnce() -> CodeEditor) -> CodeEditorHandle {
    let shared_ref = use_ref::<Option<EditorHookState>>(None);
    let revision = use_signal(0u64);
    #[cfg(feature = "builtin-lsp")]
    let (shared, minimap_dragging, measured_vh, minimap_cache, pending_change, lsp_att) =
        shared_ref.with_mut(|slot| {
            let entry = slot.get_or_insert_with(|| {
                (
                    Rc::new(RefCell::new(init())),
                    Rc::new(Cell::new(false)),
                    Rc::new(Cell::new(None)),
                    Rc::new(RefCell::new(None)),
                    Rc::new(RefCell::new(PendingChangeState::default())),
                    Rc::new(RefCell::new(None)),
                )
            });
            (
                Rc::clone(&entry.0),
                Rc::clone(&entry.1),
                Rc::clone(&entry.2),
                Rc::clone(&entry.3),
                Rc::clone(&entry.4),
                Rc::clone(&entry.5),
            )
        });
    #[cfg(not(feature = "builtin-lsp"))]
    let (shared, minimap_dragging, measured_vh, minimap_cache, pending_change) =
        shared_ref.with_mut(|slot| {
            let entry = slot.get_or_insert_with(|| {
                (
                    Rc::new(RefCell::new(init())),
                    Rc::new(Cell::new(false)),
                    Rc::new(Cell::new(None)),
                    Rc::new(RefCell::new(None)),
                    Rc::new(RefCell::new(PendingChangeState::default())),
                )
            });
            (
                Rc::clone(&entry.0),
                Rc::clone(&entry.1),
                Rc::clone(&entry.2),
                Rc::clone(&entry.3),
                Rc::clone(&entry.4),
            )
        });
    CodeEditorHandle::from_parts(
        shared,
        revision,
        minimap_dragging,
        measured_vh,
        minimap_cache,
        pending_change,
        #[cfg(feature = "builtin-lsp")]
        lsp_att,
    )
}

/// Reactive Strata hook returning a raw, zero-grammar [`CodeEditorHandle`] across re-renders.
pub fn use_code_editor_raw(initial_text: &str) -> CodeEditorHandle {
    use_code_editor_with(|| CodeEditor::new_raw(initial_text))
}

/// Reactive Strata hook returning a persistent [`CodeEditorHandle`] across component re-renders.
#[cfg(feature = "builtin-syntax")]
pub fn use_code_editor(initial_text: &str, language: Language) -> CodeEditorHandle {
    use_code_editor_with(|| CodeEditor::new(initial_text, language))
}
