//! Built-in non-blocking Language Server Protocol (LSP) bridge, central [`LanguageServerManager`],
//! and language extensions (`clangd` for C/C++, `rust-analyzer` for Rust,
//! `basedpyright`/`pyright`/`pylsp` for Python, and `typescript-language-server` for TS/JS).

#[cfg(feature = "builtin-lsp-cpp")]
pub mod clangd;
pub mod client;
pub mod installer;
pub mod manager;
pub mod protocol;
#[cfg(feature = "builtin-lsp-python")]
pub mod python;
#[cfg(feature = "builtin-lsp-rust")]
pub mod rust_analyzer;
pub mod transport;
#[cfg(feature = "builtin-lsp-toml")]
pub mod toml;
#[cfg(feature = "builtin-lsp-ts")]
pub mod typescript;

#[cfg(feature = "builtin-lsp-cpp")]
pub use clangd::{register_clangd_extension, ClangdConfig, CLANGD_TRIGGER_SEQUENCES};
pub use client::{
    LspClient, LspClientConfig, LspClientState, LspEvent, LspLanguageAdapter, LspRequestKind,
    LspWakeupCallback,
};
pub use installer::{
    default_app_data_dir, LspInstallProgress, LspInstallProgressCallback, LspInstaller,
    ManagedLspServer,
};
pub use manager::{CustomServerFactory, LanguageServerManager, LanguageServerStatus};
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
#[cfg(feature = "builtin-lsp-toml")]
pub use toml::{register_taplo_extension, TaploConfig, TAPLO_TRIGGER_SEQUENCES};
#[cfg(feature = "builtin-lsp-ts")]
pub use typescript::{
    register_javascript_extension, register_typescript_extension, TypeScriptLspConfig,
    TYPESCRIPT_TRIGGER_SEQUENCES,
};
