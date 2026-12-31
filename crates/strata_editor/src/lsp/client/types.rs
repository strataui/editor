//! Public configuration, state, and event types plus internal shared state for [`LspClient`].

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicI64;
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;

use serde_json::Value;

use crate::buffer::LineBuffer;
use crate::cursor::Position;
use crate::diagnostics::EditorDiagnostic;
use crate::language::{
    CodeAction, DocumentSymbol, HoverInfo, InlayHint, LanguageId, SignatureHelp, SourceLocation,
    TextEdit,
};
use crate::lsp::protocol::{LspCompletionItem, ServerCapabilitiesSummary};
use crate::lsp::transport::LspProcessGuard;

/// Optional UI wakeup callback fired from the background reader thread whenever an [`LspEvent`]
/// is pushed to the inbound queue.
pub type LspWakeupCallback = Arc<dyn Fn() + Send + Sync>;

/// Launch & initialization configuration for an [`LspClient`].
#[derive(Clone)]
pub struct LspClientConfig {
    /// Logical language identifier served by this client (e.g. `"cpp"`, `"rust"`).
    pub language_id: LanguageId,
    /// Server executable name or absolute path (e.g. `"clangd"`, `"rust-analyzer"`).
    pub program: String,
    /// CLI arguments passed to the language server process.
    pub args: Vec<String>,
    /// Workspace root directory used for `rootUri` / `workspaceFolders`.
    pub workspace_root: PathBuf,
    /// Server-specific `initializationOptions` JSON payload.
    pub initialization_options: Value,
    /// Extra environment variables passed to the spawned language server.
    pub env: Vec<(String, String)>,
    /// Optional wakeup callback invoked when new [`LspEvent`]s arrive.
    pub on_wakeup: Option<LspWakeupCallback>,
}

impl std::fmt::Debug for LspClientConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LspClientConfig")
            .field("language_id", &self.language_id)
            .field("program", &self.program)
            .field("args", &self.args)
            .field("workspace_root", &self.workspace_root)
            .field("initialization_options", &self.initialization_options)
            .field("env", &self.env)
            .field("on_wakeup", &self.on_wakeup.is_some())
            .finish()
    }
}

/// Lifecycle state of an [`LspClient`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LspClientState {
    Starting,
    Initializing,
    Ready,
    Failed(String),
    Shutdown,
}

/// Classification of an outbound LSP request for superseding/cancellation tracking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LspRequestKind {
    Initialize,
    Completion,
    Hover,
    Definition,
    SignatureHelp,
    CodeAction,
    InlayHints,
    DocumentSymbols,
    Formatting,
    Shutdown,
}

/// Asynchronous events pushed by the background LSP reader thread for non-blocking UI polling.
#[derive(Debug, Clone)]
pub enum LspEvent {
    /// Server completed the `initialize` / `initialized` handshake.
    Ready {
        capabilities: ServerCapabilitiesSummary,
    },
    /// Push diagnostics received from `textDocument/publishDiagnostics`.
    Diagnostics {
        uri: String,
        version: Option<i64>,
        diagnostics: Vec<EditorDiagnostic>,
    },
    /// Completion items returned from `textDocument/completion`.
    Completions {
        request_id: i64,
        uri: String,
        position: Position,
        items: Vec<LspCompletionItem>,
    },
    /// Hover documentation returned from `textDocument/hover`.
    Hover {
        request_id: i64,
        uri: String,
        position: Position,
        info: Option<HoverInfo>,
    },
    /// Definition targets returned from `textDocument/definition`.
    Definition {
        request_id: i64,
        uri: String,
        locations: Vec<SourceLocation>,
    },
    /// Callable signature help returned from `textDocument/signatureHelp`.
    SignatureHelp {
        request_id: i64,
        uri: String,
        position: Position,
        help: Option<SignatureHelp>,
    },
    /// Quick fixes / refactors returned from `textDocument/codeAction`.
    CodeActions {
        request_id: i64,
        uri: String,
        actions: Vec<CodeAction>,
    },
    /// Inline type/parameter hints returned from `textDocument/inlayHint`.
    InlayHints {
        request_id: i64,
        uri: String,
        hints: Vec<InlayHint>,
    },
    /// Hierarchical document symbols returned from `textDocument/documentSymbol`.
    DocumentSymbols {
        request_id: i64,
        uri: String,
        symbols: Vec<DocumentSymbol>,
    },
    /// Formatting edits returned from `textDocument/formatting`.
    Formatting {
        request_id: i64,
        uri: String,
        edits: Vec<TextEdit>,
    },
    /// Informational or warning log message from `window/logMessage` / `window/showMessage`.
    LogMessage { level: u64, message: String },
    /// Transport or protocol error.
    Error(String),
}

pub(super) struct PendingRequestMeta {
    pub(super) kind: LspRequestKind,
    pub(super) uri: String,
    pub(super) position: Position,
    pub(super) direct_reply: Option<mpsc::Sender<Result<Value, String>>>,
}

pub(super) struct ShadowDoc {
    pub(super) buffer: LineBuffer,
    pub(super) version: i64,
}

pub(super) enum OutgoingCommand {
    Send(Value),
    Shutdown,
}

pub(super) struct SharedState {
    pub(super) state: LspClientState,
    pub(super) capabilities: ServerCapabilitiesSummary,
    pub(super) pending_requests: HashMap<i64, PendingRequestMeta>,
    pub(super) latest_by_slot: HashMap<(String, LspRequestKind), i64>,
    pub(super) queued_until_ready: Vec<Value>,
    pub(super) docs: HashMap<String, ShadowDoc>,
    pub(super) init_request_id: Option<i64>,
    pub(super) shutdown_sent: bool,
}

impl Default for SharedState {
    fn default() -> Self {
        Self {
            state: LspClientState::Starting,
            capabilities: ServerCapabilitiesSummary::default(),
            pending_requests: HashMap::new(),
            latest_by_slot: HashMap::new(),
            queued_until_ready: Vec::new(),
            docs: HashMap::new(),
            init_request_id: None,
            shutdown_sent: false,
        }
    }
}

/// Pure-`std` non-blocking Language Server Protocol client.
pub struct LspClient {
    pub(super) config: LspClientConfig,
    pub(super) next_id: AtomicI64,
    pub(super) tx_out: mpsc::Sender<OutgoingCommand>,
    pub(super) rx_events: Mutex<mpsc::Receiver<LspEvent>>,
    pub(super) shared: Arc<Mutex<SharedState>>,
    pub(super) process_guard: Mutex<Option<LspProcessGuard>>,
    pub(super) writer_thread: Mutex<Option<JoinHandle<()>>>,
    pub(super) reader_thread: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for LspClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}
