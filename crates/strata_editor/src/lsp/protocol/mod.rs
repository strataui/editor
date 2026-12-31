//! Pure-`std` JSON-RPC 2.0 & LSP 3.17 protocol types, URI helpers, snippet stripping,
//! and coordinate-accurate converters into `strata-editor` domain types.

mod responses;
mod types;
mod uri_coords;

pub use self::responses::{
    parse_code_actions_response, parse_completion_response, parse_definition_response,
    parse_document_symbols_response, parse_formatting_edits, parse_hover_response,
    parse_inlay_hints_response, parse_publish_diagnostics, parse_server_capabilities,
    parse_signature_help_response,
};
pub use self::types::{
    encode_notification, encode_request, encode_response, JsonRpcError, JsonRpcMessage,
    LspCompletionItem, PositionEncoding, ServerCapabilitiesSummary, TextDocumentSyncKind,
};
pub use self::uri_coords::{
    apply_delta_to_buffer, char_col_for_lsp_line, file_uri_to_path, lsp_to_position, lsp_to_range,
    path_to_file_uri, position_to_lsp, strip_lsp_snippet, text_edit_delta_to_lsp,
};
