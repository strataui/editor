//! LSP attachment and intelligence request dispatching for [`CodeEditorHandle`].

use std::rc::Rc;
#[cfg(feature = "builtin-lsp")]
use std::sync::Arc;

#[cfg(feature = "builtin-lsp")]
use crate::code_editor::CodeEditor;
use crate::code_editor::EditorIntelligenceRequest;
use crate::cursor::Position;
use crate::decorations::{
    CodeActionPopupState, CompletionPopupState, HoverPopupState, SignatureHelpPopupState,
};
#[cfg(feature = "builtin-lsp")]
use crate::diagnostics::EditorDiagnostic;
use crate::language::{LanguageId, LanguageRegistry, RequestContext, SourceLocation};

use super::handle::CodeEditorHandle;

#[cfg(feature = "builtin-lsp")]
pub(super) struct LspAttachment {
    pub(super) client: Arc<crate::lsp::LspClient>,
    pub(super) uri: String,
    pub(super) synced_version: i64,
    pub(super) last_inlay_revision: Option<u64>,
}

impl CodeEditorHandle {
    /// Attaches a non-blocking [`crate::lsp::LspClient`] to this editor handle for `uri` and
    /// immediately sends `textDocument/didOpen` with the current buffer contents.
    #[cfg(feature = "builtin-lsp")]
    pub fn attach_lsp(
        &self,
        client: Arc<crate::lsp::LspClient>,
        uri: impl Into<String>,
        language_id: impl Into<String>,
    ) {
        let uri = uri.into();
        let language_id = language_id.into();
        let (text, version) = {
            let mut ed = self.inner.borrow_mut();
            let _ = ed.take_edit_deltas();
            (ed.text(), ed.edit_revision() as i64)
        };
        client.did_open(&uri, &language_id, version, &text);
        *self.lsp_attachment.borrow_mut() = Some(LspAttachment {
            client,
            uri,
            synced_version: version,
            last_inlay_revision: None,
        });
    }

    /// Notifies the attached LSP server that the document was saved (`textDocument/didSave`).
    #[cfg(feature = "builtin-lsp")]
    pub fn notify_lsp_saved(&self, include_text: bool) {
        let att = self.lsp_attachment.borrow();
        if let Some(a) = att.as_ref() {
            let text = if include_text {
                Some(self.inner.borrow().text())
            } else {
                None
            };
            a.client.did_save(&a.uri, text.as_deref());
        }
    }

    /// Detaches the active LSP client and sends `textDocument/didClose`.
    #[cfg(feature = "builtin-lsp")]
    pub fn detach_lsp(&self) {
        if let Some(a) = self.lsp_attachment.borrow_mut().take() {
            a.client.did_close(&a.uri);
        }
    }

    /// Non-blocking per-frame intelligence poll:
    /// 1. Flushes pending [`crate::language::TextEditDelta`]s to `textDocument/didChange`.
    /// 2. Dispatches queued [`EditorIntelligenceRequest`]s to the attached LSP client.
    /// 3. Refreshes visible-range `inlayHints` when the document revision advances.
    /// 4. Drains all queued [`crate::lsp::LspEvent`]s and updates diagnostics, completions,
    ///    hover, signature help, code actions, inlay hints, and definition jumps.
    ///
    /// Returns `true` if any editor visual state changed. Never blocks the render thread.
    #[cfg(feature = "builtin-lsp")]
    pub fn poll_intelligence(
        &self,
        on_goto_definition: Option<&Rc<dyn Fn(SourceLocation)>>,
    ) -> bool {
        self.poll_intelligence_inner(on_goto_definition, true, false)
    }

    #[cfg(feature = "builtin-lsp")]
    pub(super) fn poll_intelligence_inner(
        &self,
        on_goto_definition: Option<&Rc<dyn Fn(SourceLocation)>>,
        notify_on_change: bool,
        defer_callbacks: bool,
    ) -> bool {
        let mut att_guard = self.lsp_attachment.borrow_mut();
        let Some(att) = att_guard.as_mut() else {
            return false;
        };

        // 1. Flush incremental TextEditDeltas -> textDocument/didChange
        let (
            deltas,
            requests,
            edit_rev,
            full_text,
            diags_snapshot,
            visible_range,
            tab_size,
            insert_spaces,
        ) = {
            let mut ed = self.inner.borrow_mut();
            let deltas = ed.take_edit_deltas();
            let requests = ed.take_intelligence_requests();
            let edit_rev = ed.edit_revision();
            let full_text = if deltas.is_empty() {
                String::new()
            } else {
                ed.text()
            };
            let diags_snapshot = if requests
                .iter()
                .any(|r| matches!(r, EditorIntelligenceRequest::CodeActions { .. }))
            {
                ed.diagnostics().all_sorted()
            } else {
                Vec::new()
            };
            let last_line = ed.line_count().saturating_sub(1);
            let last_col = ed.buffer().line_len(last_line);
            (
                deltas,
                requests,
                edit_rev,
                full_text,
                diags_snapshot,
                (Position::new(0, 0), Position::new(last_line, last_col)),
                ed.tab_size(),
                ed.insert_spaces(),
            )
        };

        if !deltas.is_empty() {
            att.synced_version = att.synced_version.saturating_add(1).max(edit_rev as i64);
            att.client
                .did_change_deltas(&att.uri, att.synced_version, &deltas, &full_text);
        }

        // 2. Dispatch queued intelligence requests asynchronously
        dispatch_lsp_requests(att, requests, &diags_snapshot, tab_size, insert_spaces);

        // 3. Refresh inlay hints when document revision changes and server supports them
        if att.client.is_ready()
            && att.client.capabilities().supports_inlay_hint
            && att.last_inlay_revision != Some(edit_rev)
        {
            att.last_inlay_revision = Some(edit_rev);
            att.client
                .request_inlay_hints(&att.uri, visible_range.0, visible_range.1);
        }

        // 4. Drain inbound LspEvents non-blockingly
        let events = att.client.try_drain_events();
        let target_uri = att.uri.clone();
        drop(att_guard);

        if events.is_empty() {
            return false;
        }

        let (changed, def_to_emit) = {
            let mut ed = self.inner.borrow_mut();
            apply_lsp_events(&mut ed, events, &target_uri)
        };

        if let (Some(cb), Some(loc)) = (on_goto_definition, def_to_emit) {
            if defer_callbacks {
                // Never re-enter host callbacks while the host is borrowing UI state in render.
                let cb = Rc::clone(cb);
                strata_dom::schedule_timeout(std::time::Duration::from_millis(0), move || cb(loc));
            } else {
                cb(loc);
            }
        }
        if changed && notify_on_change {
            self.notify();
        }
        changed
    }

    /// Dispatches any queued [`EditorIntelligenceRequest`]s to an attached LSP client (non-blocking)
    /// or, if no LSP client is attached, to an in-process [`LanguageRegistry`].
    pub(super) fn flush_intelligence_requests(
        &self,
        registry: Option<&LanguageRegistry>,
        document_uri: Option<&str>,
        workspace_root: Option<&str>,
        on_goto_definition: Option<&Rc<dyn Fn(SourceLocation)>>,
    ) {
        #[cfg(feature = "builtin-lsp")]
        if self.lsp_attachment.borrow().is_some() {
            let _ = self.poll_intelligence(on_goto_definition);
            return;
        }

        let Some(reg) = registry else {
            let _ = self.inner.borrow_mut().take_intelligence_requests();
            return;
        };
        let requests = self.inner.borrow_mut().take_intelligence_requests();
        if requests.is_empty() {
            return;
        }
        let (lang_id, text, rev, tab_size) = {
            let ed = self.inner.borrow();
            (
                ed.language_id().clone(),
                ed.text(),
                ed.edit_revision(),
                ed.tab_size(),
            )
        };
        let mut ctx = RequestContext {
            uri: document_uri.map(str::to_string),
            workspace_root: workspace_root.map(str::to_string),
            version: rev,
            language_id: Some(lang_id.clone()),
            trigger_character: None,
        };
        let mut def_to_emit: Option<SourceLocation> = None;
        let mut changed = false;

        for req in requests {
            let (req_changed, req_def) = apply_registry_intelligence_request(
                self,
                reg,
                &lang_id,
                &text,
                tab_size,
                document_uri,
                &mut ctx,
                req,
            );
            changed |= req_changed;
            if req_def.is_some() {
                def_to_emit = req_def;
            }
        }

        if let (Some(cb), Some(loc)) = (on_goto_definition, def_to_emit) {
            cb(loc);
        }
        if changed {
            self.notify();
        }
    }
}

#[cfg(feature = "builtin-lsp")]
fn dispatch_lsp_requests(
    att: &LspAttachment,
    requests: Vec<EditorIntelligenceRequest>,
    diags_snapshot: &[EditorDiagnostic],
    tab_size: usize,
    insert_spaces: bool,
) {
    for req in requests {
        match req {
            EditorIntelligenceRequest::Completion { pos, trigger } => {
                att.client
                    .request_completion(&att.uri, pos, trigger.as_deref());
            }
            EditorIntelligenceRequest::Hover { pos } => {
                att.client.request_hover(&att.uri, pos);
            }
            EditorIntelligenceRequest::Definition { pos } => {
                att.client.request_definition(&att.uri, pos);
            }
            EditorIntelligenceRequest::SignatureHelp { pos } => {
                att.client.request_signature_help(&att.uri, pos);
            }
            EditorIntelligenceRequest::CodeActions { start, end } => {
                att.client
                    .request_code_actions(&att.uri, start, end, diags_snapshot);
            }
            EditorIntelligenceRequest::FormatDocument => {
                att.client
                    .request_formatting(&att.uri, tab_size, insert_spaces);
            }
        }
    }
}

#[cfg(feature = "builtin-lsp")]
fn apply_lsp_events(
    ed: &mut CodeEditor,
    events: Vec<crate::lsp::LspEvent>,
    target_uri: &str,
) -> (bool, Option<SourceLocation>) {
    let mut changed = false;
    let mut def_to_emit: Option<SourceLocation> = None;

    for ev in events {
        match ev {
            crate::lsp::LspEvent::Diagnostics {
                uri, diagnostics, ..
            } if uri == target_uri => {
                ed.diagnostics_mut().set_external(diagnostics);
                changed = true;
            }
            crate::lsp::LspEvent::Completions {
                uri,
                position,
                items,
                ..
            } if uri == target_uri => {
                if ed.cursors().primary().focus != position {
                    continue;
                }
                if items.is_empty() {
                    ed.decorations_mut().completion.close();
                } else {
                    let mut core_items = Vec::with_capacity(items.len());
                    let mut edits = Vec::with_capacity(items.len());
                    for c in items {
                        core_items.push(c.item);
                        edits.push((c.text_edit, c.additional_text_edits));
                    }
                    ed.decorations_mut().completion = CompletionPopupState::open_with_edits(
                        position.line,
                        position.col,
                        core_items,
                        edits,
                    );
                }
                changed = true;
            }
            crate::lsp::LspEvent::Hover {
                uri,
                position,
                info,
                ..
            } if uri == target_uri => {
                if let Some(h) = info {
                    ed.decorations_mut().hover =
                        HoverPopupState::show(position.line, position.col, h);
                } else {
                    ed.decorations_mut().hover.hide();
                }
                changed = true;
            }
            crate::lsp::LspEvent::Definition { uri, locations, .. } if uri == target_uri => {
                if let Some(first) = locations.into_iter().next() {
                    if first.uri == target_uri {
                        ed.set_cursor(Position::new(first.line, first.col));
                        ed.ensure_cursor_visible();
                        changed = true;
                    }
                    def_to_emit = Some(first);
                }
            }
            crate::lsp::LspEvent::SignatureHelp {
                uri,
                position,
                help,
                ..
            } if uri == target_uri => {
                if let Some(h) = help {
                    ed.decorations_mut().signature_help =
                        SignatureHelpPopupState::show(position.line, position.col, h);
                } else {
                    ed.decorations_mut().signature_help.hide();
                }
                changed = true;
            }
            crate::lsp::LspEvent::CodeActions { uri, actions, .. } if uri == target_uri => {
                let pos = ed.cursors().primary().focus;
                if actions.is_empty() {
                    ed.decorations_mut().code_actions.close();
                } else {
                    ed.decorations_mut().code_actions =
                        CodeActionPopupState::open(pos.line, pos.col, actions);
                }
                changed = true;
            }
            crate::lsp::LspEvent::InlayHints { uri, hints, .. } if uri == target_uri => {
                ed.decorations_mut().set_inlay_hints("lsp", hints);
                changed = true;
            }
            crate::lsp::LspEvent::Formatting { uri, edits, .. } if uri == target_uri => {
                if ed.apply_text_edits(&edits) {
                    changed = true;
                }
            }
            crate::lsp::LspEvent::Ready { .. } => {
                changed = true;
            }
            _ => {}
        }
    }

    (changed, def_to_emit)
}

#[allow(clippy::too_many_arguments)]
fn apply_registry_intelligence_request(
    handle: &CodeEditorHandle,
    reg: &LanguageRegistry,
    lang_id: &LanguageId,
    text: &str,
    tab_size: usize,
    document_uri: Option<&str>,
    ctx: &mut RequestContext,
    req: EditorIntelligenceRequest,
) -> (bool, Option<SourceLocation>) {
    match req {
        EditorIntelligenceRequest::Completion { pos, trigger } => {
            ctx.trigger_character = trigger;
            let items = reg.provide_completions_with_context(lang_id, text, pos, ctx);
            let mut ed = handle.inner.borrow_mut();
            if items.is_empty() {
                ed.decorations_mut().completion.close();
            } else {
                ed.decorations_mut().completion =
                    CompletionPopupState::open(pos.line, pos.col, items);
            }
            (true, None)
        }
        EditorIntelligenceRequest::Hover { pos } => {
            let info = reg.provide_hover_with_context(lang_id, text, pos, ctx);
            let mut ed = handle.inner.borrow_mut();
            if let Some(h) = info {
                ed.decorations_mut().hover = HoverPopupState::show(pos.line, pos.col, h);
            } else {
                ed.decorations_mut().hover.hide();
            }
            (true, None)
        }
        EditorIntelligenceRequest::Definition { pos } => {
            let locs = reg.provide_definition(lang_id, text, pos, ctx);
            if let Some(first) = locs.into_iter().next() {
                let mut changed = false;
                if document_uri.is_some_and(|u| u == first.uri) {
                    let mut ed = handle.inner.borrow_mut();
                    ed.set_cursor(Position::new(first.line, first.col));
                    ed.ensure_cursor_visible();
                    changed = true;
                }
                (changed, Some(first))
            } else {
                (false, None)
            }
        }
        EditorIntelligenceRequest::SignatureHelp { pos } => {
            let help = reg.provide_signature_help(lang_id, text, pos, ctx);
            let mut ed = handle.inner.borrow_mut();
            if let Some(h) = help {
                ed.decorations_mut().signature_help =
                    SignatureHelpPopupState::show(pos.line, pos.col, h);
            } else {
                ed.decorations_mut().signature_help.hide();
            }
            (true, None)
        }
        EditorIntelligenceRequest::CodeActions { start, end } => {
            let actions = reg.provide_code_actions(lang_id, text, (start, end), ctx);
            let mut ed = handle.inner.borrow_mut();
            if actions.is_empty() {
                ed.decorations_mut().code_actions.close();
            } else {
                ed.decorations_mut().code_actions =
                    CodeActionPopupState::open(start.line, start.col, actions);
            }
            (true, None)
        }
        EditorIntelligenceRequest::FormatDocument => {
            if let Some(formatted) = reg.format_document_with_context(lang_id, text, tab_size, ctx)
            {
                handle.inner.borrow_mut().set_text(&formatted);
                (true, None)
            } else {
                (false, None)
            }
        }
    }
}
