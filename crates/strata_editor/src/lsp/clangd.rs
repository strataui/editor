//! Built-in C / C++ IntelliSense extension backed by `clangd`.
//!
//! Launches `clangd` cleanly with configurable `--compile-commands-dir=<path>`, `--query-driver`,
//! background indexing, header insertion, and multi-character trigger sequences
//! `[".", "->", "::", "<", "/"]` (including `#include <...>` header completion).

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::language::{LanguageId, LanguageRegistry};
use crate::lsp::client::{LspClient, LspClientConfig, LspLanguageAdapter, LspWakeupCallback};

/// Trigger sequences for C/C++ completion (`obj.foo`, `ptr->bar`, `std::vec`, `#include <...>`).
pub const CLANGD_TRIGGER_SEQUENCES: &[&str] = &[".", "->", "::", "<", "/"];

/// Configuration for launching a built-in `clangd` C/C++ language server session.
#[derive(Clone)]
pub struct ClangdConfig {
    /// Path or executable name of `clangd` (default: `"clangd"`).
    pub binary_path: String,
    /// Optional directory containing `compile_commands.json` (`--compile-commands-dir=<path>`).
    pub compile_commands_dir: Option<PathBuf>,
    /// Workspace root directory used as `rootUri` / `workspaceFolders`.
    pub workspace_root: PathBuf,
    /// Optional compiler glob for cross-toolchain system includes (`--query-driver=<glob>`).
    pub query_driver: Option<String>,
    /// Enables background symbol indexing (`--background-index`, default: `true`).
    pub background_index: bool,
    /// Header insertion policy (`"iwyu"` or `"never"`, default: `"iwyu"`).
    pub header_insertion: String,
    /// Extra CLI arguments appended verbatim to the `clangd` command line.
    pub extra_args: Vec<String>,
    /// Optional extra JSON `initializationOptions` merged into the `initialize` request.
    pub extra_init_options: Option<Value>,
    /// Optional wakeup callback fired when background LSP events arrive.
    pub on_wakeup: Option<LspWakeupCallback>,
}

impl std::fmt::Debug for ClangdConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClangdConfig")
            .field("binary_path", &self.binary_path)
            .field("compile_commands_dir", &self.compile_commands_dir)
            .field("workspace_root", &self.workspace_root)
            .field("query_driver", &self.query_driver)
            .field("background_index", &self.background_index)
            .field("header_insertion", &self.header_insertion)
            .field("extra_args", &self.extra_args)
            .field("extra_init_options", &self.extra_init_options)
            .field("on_wakeup", &self.on_wakeup.is_some())
            .finish()
    }
}

impl ClangdConfig {
    /// Creates a new `clangd` configuration targeting `workspace_root`.
    pub fn new(workspace_root: impl Into<PathBuf>) -> Self {
        Self {
            binary_path: "clangd".to_string(),
            compile_commands_dir: None,
            workspace_root: workspace_root.into(),
            query_driver: None,
            background_index: true,
            header_insertion: "iwyu".to_string(),
            extra_args: Vec::new(),
            extra_init_options: None,
            on_wakeup: None,
        }
    }

    pub fn with_binary_path(mut self, path: impl Into<String>) -> Self {
        self.binary_path = path.into();
        self
    }

    pub fn with_compile_commands_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.compile_commands_dir = Some(dir.into());
        self
    }

    pub fn with_query_driver(mut self, glob: impl Into<String>) -> Self {
        self.query_driver = Some(glob.into());
        self
    }

    pub fn with_background_index(mut self, enabled: bool) -> Self {
        self.background_index = enabled;
        self
    }

    pub fn with_header_insertion(mut self, policy: impl Into<String>) -> Self {
        self.header_insertion = policy.into();
        self
    }

    pub fn with_extra_args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.extra_args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn with_extra_init_options(mut self, opts: Value) -> Self {
        self.extra_init_options = Some(opts);
        self
    }

    pub fn with_wakeup(mut self, cb: LspWakeupCallback) -> Self {
        self.on_wakeup = Some(cb);
        self
    }

    /// Builds the deterministic CLI argument list passed to `clangd`.
    pub fn build_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if let Some(dir) = &self.compile_commands_dir {
            args.push(format!("--compile-commands-dir={}", dir.display()));
        }
        if let Some(driver) = &self.query_driver {
            args.push(format!("--query-driver={driver}"));
        }
        if self.background_index {
            args.push("--background-index".to_string());
        }
        if !self.header_insertion.trim().is_empty() {
            args.push(format!("--header-insertion={}", self.header_insertion));
        }
        args.push("--completion-style=detailed".to_string());
        args.push("--clang-tidy".to_string());
        args.extend(self.extra_args.iter().cloned());
        args
    }

    /// Builds the `initializationOptions` JSON payload for `clangd`.
    pub fn build_init_options(&self) -> Value {
        let mut base = json!({
            "clangdFileStatus": true,
            "usePlaceholders": true,
            "completeUnimported": true,
            "semanticHighlighting": true,
        });
        if let Some(extra) = &self.extra_init_options {
            merge_json(&mut base, extra);
        }
        base
    }

    /// Converts this configuration into a generic [`LspClientConfig`].
    pub fn to_lsp_config(&self) -> LspClientConfig {
        LspClientConfig {
            language_id: LanguageId::new("cpp"),
            program: self.binary_path.clone(),
            args: self.build_args(),
            workspace_root: self.workspace_root.clone(),
            initialization_options: self.build_init_options(),
            env: Vec::new(),
            on_wakeup: self.on_wakeup.clone(),
        }
    }

    /// Spawns `clangd` and returns an active non-blocking [`LspClient`].
    pub fn start(&self) -> Result<Arc<LspClient>, String> {
        LspClient::start(self.to_lsp_config())
    }
}

/// Registers an active `clangd` [`LspClient`] as the C++ (`"cpp"`) intelligence provider set
/// on `registry` (completions, hover, definition, signature help, code actions, inlay hints,
/// document symbols, and formatting).
pub fn register_clangd_extension(
    registry: &LanguageRegistry,
    client: Arc<LspClient>,
) -> Arc<LspLanguageAdapter> {
    let adapter = Arc::new(LspLanguageAdapter::new(
        LanguageId::new("cpp"),
        client,
        CLANGD_TRIGGER_SEQUENCES,
    ));
    adapter.register_all(registry);
    adapter
}

pub(crate) fn merge_json(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(t_map), Value::Object(p_map)) => {
            for (k, v) in p_map {
                merge_json(t_map.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (t, p) => *t = p.clone(),
    }
}
