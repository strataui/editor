//! Built-in non-blocking Language Server Protocol (LSP) bridge and language extensions
//! (`clangd` for C/C++, `rust-analyzer` for Rust, and `basedpyright`/`pyright`/`pylsp` for Python).

#[cfg(feature = "builtin-lsp-cpp")]
pub mod clangd;
pub mod client;
pub mod protocol;
#[cfg(feature = "builtin-lsp-python")]
pub mod python;
#[cfg(feature = "builtin-lsp-rust")]
pub mod rust_analyzer;
pub mod transport;

#[cfg(feature = "builtin-lsp-cpp")]
pub use clangd::{register_clangd_extension, ClangdConfig, CLANGD_TRIGGER_SEQUENCES};
pub use client::{
    LspClient, LspClientConfig, LspClientState, LspEvent, LspLanguageAdapter, LspRequestKind,
    LspWakeupCallback,
};
pub use protocol::{
    file_uri_to_path, path_to_file_uri, strip_lsp_snippet, JsonRpcError, JsonRpcMessage,
    LspCompletionItem, PositionEncoding, ServerCapabilitiesSummary, TextDocumentSyncKind,
};
#[cfg(feature = "builtin-lsp-python")]
pub use python::{
    register_pylsp_extension, register_pyright_extension, register_python_lsp_extension,
    PyrightConfig, PythonLspBackend, PythonLspConfig, VirtualPythonStub, PYTHON_TRIGGER_SEQUENCES,
};
#[cfg(feature = "builtin-lsp-rust")]
pub use rust_analyzer::{
    register_rust_analyzer_extension, RustAnalyzerConfig, RustAnalyzerFeatures,
    RUST_ANALYZER_TRIGGER_SEQUENCES,
};
pub use transport::{read_lsp_message, write_lsp_message, LspIoTransport};
