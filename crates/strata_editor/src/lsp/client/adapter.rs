//! [`LspLanguageAdapter`] bridging [`LspClient`] onto all [`crate::language::LanguageRegistry`] traits.

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

use crate::buffer::LineBuffer;
use crate::cursor::Position;
use crate::language::{
    CodeAction, CodeActionProvider, CompletionItem, CompletionProvider, DefinitionProvider,
    DocumentSymbol, DocumentSymbolProvider, FormattingProvider, HoverInfo, HoverProvider,
    InlayHint, InlayHintProvider, LanguageId, RequestContext, SignatureHelp, SignatureHelpProvider,
    SourceLocation,
};
use crate::lsp::protocol::{
    parse_code_actions_response, parse_completion_response, parse_definition_response,
    parse_document_symbols_response, parse_formatting_edits, parse_hover_response,
    parse_inlay_hints_response, parse_signature_help_response, position_to_lsp,
};

use super::types::{LspClient, LspRequestKind};

/// Bridges an [`Arc<LspClient>`] onto all [`crate::language::LanguageRegistry`] intelligence traits.
pub struct LspLanguageAdapter {
    language_id: LanguageId,
    client: Arc<LspClient>,
    trigger_sequences: &'static [&'static str],
    timeout: Duration,
}

impl LspLanguageAdapter {
    /// Creates a new adapter with custom completion trigger sequences and request timeout.
    pub fn new(
        language_id: LanguageId,
        client: Arc<LspClient>,
        trigger_sequences: &'static [&'static str],
    ) -> Self {
        Self {
            language_id,
            client,
            trigger_sequences,
            timeout: Duration::from_millis(1500),
        }
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Registers this adapter on `registry` for all 8 intelligence provider roles.
    pub fn register_all(self: &Arc<Self>, registry: &crate::language::LanguageRegistry) {
        registry.register_completion_provider(Arc::clone(self) as Arc<dyn CompletionProvider>);
        registry.register_hover_provider(Arc::clone(self) as Arc<dyn HoverProvider>);
        registry.register_definition_provider(Arc::clone(self) as Arc<dyn DefinitionProvider>);
        registry
            .register_signature_help_provider(Arc::clone(self) as Arc<dyn SignatureHelpProvider>);
        registry.register_code_action_provider(Arc::clone(self) as Arc<dyn CodeActionProvider>);
        registry.register_inlay_hint_provider(Arc::clone(self) as Arc<dyn InlayHintProvider>);
        registry.register_symbol_provider(Arc::clone(self) as Arc<dyn DocumentSymbolProvider>);
        registry.register_formatting_provider(Arc::clone(self) as Arc<dyn FormattingProvider>);
    }

    fn resolve_uri(&self, ctx: &RequestContext) -> Option<String> {
        ctx.uri.clone()
    }
}

impl CompletionProvider for LspLanguageAdapter {
    fn language_id(&self) -> LanguageId {
        self.language_id.clone()
    }

    fn trigger_sequences(&self) -> &'static [&'static str] {
        self.trigger_sequences
    }

    fn provide_completions(&self, _text: &str, _pos: Position) -> Vec<CompletionItem> {
        Vec::new()
    }

    fn provide_completions_with_context(
        &self,
        text: &str,
        pos: Position,
        ctx: &RequestContext,
    ) -> Vec<CompletionItem> {
        let Some(uri) = self.resolve_uri(ctx) else {
            return Vec::new();
        };
        let buf = LineBuffer::from_str(text);
        let enc = self.client.capabilities().position_encoding;
        let mut params = json!({
            "textDocument": { "uri": uri },
            "position": position_to_lsp(&buf, pos, enc),
        });
        if let Some(tc) = &ctx.trigger_character {
            params["context"] = json!({ "triggerKind": 2, "triggerCharacter": tc });
        }
        match self.client.request_blocking(
            LspRequestKind::Completion,
            "textDocument/completion",
            &uri,
            pos,
            params,
            self.timeout,
        ) {
            Ok(val) => parse_completion_response(&val, Some(&buf), enc)
                .into_iter()
                .map(|c| c.item)
                .collect(),
            Err(_) => Vec::new(),
        }
    }
}

impl HoverProvider for LspLanguageAdapter {
    fn language_id(&self) -> LanguageId {
        self.language_id.clone()
    }

    fn provide_hover(&self, _text: &str, _pos: Position) -> Option<HoverInfo> {
        None
    }

    fn provide_hover_with_context(
        &self,
        text: &str,
        pos: Position,
        ctx: &RequestContext,
    ) -> Option<HoverInfo> {
        let uri = self.resolve_uri(ctx)?;
        let buf = LineBuffer::from_str(text);
        let enc = self.client.capabilities().position_encoding;
        let params = json!({
            "textDocument": { "uri": uri },
            "position": position_to_lsp(&buf, pos, enc),
        });
        let val = self
            .client
            .request_blocking(
                LspRequestKind::Hover,
                "textDocument/hover",
                &uri,
                pos,
                params,
                self.timeout,
            )
            .ok()?;
        parse_hover_response(&val, Some(&buf), enc)
    }
}

impl DefinitionProvider for LspLanguageAdapter {
    fn language_id(&self) -> LanguageId {
        self.language_id.clone()
    }

    fn provide_definition(
        &self,
        text: &str,
        pos: Position,
        ctx: &RequestContext,
    ) -> Vec<SourceLocation> {
        let Some(uri) = self.resolve_uri(ctx) else {
            return Vec::new();
        };
        let buf = LineBuffer::from_str(text);
        let enc = self.client.capabilities().position_encoding;
        let params = json!({
            "textDocument": { "uri": uri },
            "position": position_to_lsp(&buf, pos, enc),
        });
        match self.client.request_blocking(
            LspRequestKind::Definition,
            "textDocument/definition",
            &uri,
            pos,
            params,
            self.timeout,
        ) {
            Ok(val) => parse_definition_response(&val),
            Err(_) => Vec::new(),
        }
    }
}

impl SignatureHelpProvider for LspLanguageAdapter {
    fn language_id(&self) -> LanguageId {
        self.language_id.clone()
    }

    fn provide_signature_help(
        &self,
        text: &str,
        pos: Position,
        ctx: &RequestContext,
    ) -> Option<SignatureHelp> {
        let uri = self.resolve_uri(ctx)?;
        let buf = LineBuffer::from_str(text);
        let enc = self.client.capabilities().position_encoding;
        let params = json!({
            "textDocument": { "uri": uri },
            "position": position_to_lsp(&buf, pos, enc),
        });
        let val = self
            .client
            .request_blocking(
                LspRequestKind::SignatureHelp,
                "textDocument/signatureHelp",
                &uri,
                pos,
                params,
                self.timeout,
            )
            .ok()?;
        parse_signature_help_response(&val)
    }
}

impl CodeActionProvider for LspLanguageAdapter {
    fn language_id(&self) -> LanguageId {
        self.language_id.clone()
    }

    fn provide_code_actions(
        &self,
        text: &str,
        range: (Position, Position),
        ctx: &RequestContext,
    ) -> Vec<CodeAction> {
        let Some(uri) = self.resolve_uri(ctx) else {
            return Vec::new();
        };
        let buf = LineBuffer::from_str(text);
        let enc = self.client.capabilities().position_encoding;
        let params = json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": position_to_lsp(&buf, range.0, enc),
                "end": position_to_lsp(&buf, range.1, enc),
            },
            "context": { "diagnostics": [] },
        });
        match self.client.request_blocking(
            LspRequestKind::CodeAction,
            "textDocument/codeAction",
            &uri,
            range.0,
            params,
            self.timeout,
        ) {
            Ok(val) => parse_code_actions_response(&val, &uri, Some(&buf), enc),
            Err(_) => Vec::new(),
        }
    }
}

impl InlayHintProvider for LspLanguageAdapter {
    fn language_id(&self) -> LanguageId {
        self.language_id.clone()
    }

    fn provide_inlay_hints(
        &self,
        text: &str,
        range: (Position, Position),
        ctx: &RequestContext,
    ) -> Vec<InlayHint> {
        let Some(uri) = self.resolve_uri(ctx) else {
            return Vec::new();
        };
        let buf = LineBuffer::from_str(text);
        let enc = self.client.capabilities().position_encoding;
        let params = json!({
            "textDocument": { "uri": uri },
            "range": {
                "start": position_to_lsp(&buf, range.0, enc),
                "end": position_to_lsp(&buf, range.1, enc),
            },
        });
        match self.client.request_blocking(
            LspRequestKind::InlayHints,
            "textDocument/inlayHint",
            &uri,
            range.0,
            params,
            self.timeout,
        ) {
            Ok(val) => parse_inlay_hints_response(&val, Some(&buf), enc),
            Err(_) => Vec::new(),
        }
    }
}

impl DocumentSymbolProvider for LspLanguageAdapter {
    fn language_id(&self) -> LanguageId {
        self.language_id.clone()
    }

    fn provide_symbols(&self, _text: &str) -> Vec<DocumentSymbol> {
        Vec::new()
    }

    fn provide_symbols_with_context(
        &self,
        text: &str,
        ctx: &RequestContext,
    ) -> Vec<DocumentSymbol> {
        let Some(uri) = self.resolve_uri(ctx) else {
            return Vec::new();
        };
        let buf = LineBuffer::from_str(text);
        let enc = self.client.capabilities().position_encoding;
        let params = json!({
            "textDocument": { "uri": uri },
        });
        match self.client.request_blocking(
            LspRequestKind::DocumentSymbols,
            "textDocument/documentSymbol",
            &uri,
            Position::new(0, 0),
            params,
            self.timeout,
        ) {
            Ok(val) => parse_document_symbols_response(&val, Some(&buf), enc),
            Err(_) => Vec::new(),
        }
    }
}

impl FormattingProvider for LspLanguageAdapter {
    fn language_id(&self) -> LanguageId {
        self.language_id.clone()
    }

    fn format_document(&self, _text: &str, _tab_size: usize) -> Option<String> {
        None
    }

    fn format_document_with_context(
        &self,
        text: &str,
        tab_size: usize,
        ctx: &RequestContext,
    ) -> Option<String> {
        let uri = self.resolve_uri(ctx)?;
        let mut buf = LineBuffer::from_str(text);
        let enc = self.client.capabilities().position_encoding;
        let params = json!({
            "textDocument": { "uri": uri },
            "options": {
                "tabSize": tab_size,
                "insertSpaces": true,
            },
        });
        let val = self
            .client
            .request_blocking(
                LspRequestKind::Formatting,
                "textDocument/formatting",
                &uri,
                Position::new(0, 0),
                params,
                self.timeout,
            )
            .ok()?;
        let mut edits = parse_formatting_edits(&val, Some(&buf), enc);
        if edits.is_empty() {
            return None;
        }
        // Apply in reverse document order so earlier offsets remain valid
        edits.sort_by(|a, b| b.start.cmp(&a.start).then_with(|| b.end.cmp(&a.end)));
        for edit in edits {
            if edit.start < edit.end {
                buf.delete_range(edit.start.line, edit.start.col, edit.end.line, edit.end.col);
            }
            if !edit.new_text.is_empty() {
                buf.insert_str(edit.start.line, edit.start.col, &edit.new_text);
            }
        }
        Some(buf.to_text())
    }
}
