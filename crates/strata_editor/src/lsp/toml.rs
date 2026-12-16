//! Built-in TOML IntelliSense extension backed by `taplo` (`taplo lsp stdio`).
//!
//! Provides JSON Schema-driven completions, hover documentation, formatting, and validation
//! for `Cargo.toml`, `pyproject.toml`, and generic `.toml` configuration files.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::language::{LanguageId, LanguageRegistry};
use crate::lsp::client::{LspClient, LspClientConfig, LspLanguageAdapter, LspWakeupCallback};

/// Trigger sequences for TOML completion (`[table]`, `key.subkey`, `key = "..."`).
pub const TAPLO_TRIGGER_SEQUENCES: &[&str] = &[".", "[", "=", "\"", "'"];

/// Configuration for launching a built-in `taplo` TOML language server session.
#[derive(Clone)]
pub struct TaploConfig {
    /// Executable name or path (default: `"taplo"`).
    pub binary_path: String,
    /// Workspace root directory used as `rootUri` / `workspaceFolders`.
    pub workspace_root: PathBuf,
    /// Enables automatic SchemaStore schema matching (`Cargo.toml`, `pyproject.toml`, etc.).
    pub schema_enabled: bool,
    /// Extra CLI arguments appended after `lsp stdio`.
    pub extra_args: Vec<String>,
    /// Optional extra JSON `initializationOptions` deep-merged over the generated settings.
    pub extra_init_options: Option<Value>,
    /// Optional wakeup callback fired when background LSP events arrive.
    pub on_wakeup: Option<LspWakeupCallback>,
}

impl std::fmt::Debug for TaploConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TaploConfig")
            .field("binary_path", &self.binary_path)
            .field("workspace_root", &self.workspace_root)
            .field("schema_enabled", &self.schema_enabled)
            .field("extra_args", &self.extra_args)
            .field("extra_init_options", &self.extra_init_options)
            .field("on_wakeup", &self.on_wakeup.is_some())
            .finish()
    }
}

impl TaploConfig {
    /// Creates a new `taplo` configuration targeting `workspace_root`.
    pub fn new(workspace_root: impl Into<PathBuf>) -> Self {
        Self {
            binary_path: "taplo".to_string(),
            workspace_root: workspace_root.into(),
            schema_enabled: true,
            extra_args: Vec::new(),
            extra_init_options: None,
            on_wakeup: None,
        }
    }

    pub fn with_binary_path(mut self, path: impl Into<String>) -> Self {
        self.binary_path = path.into();
        self
    }

    pub fn with_schema_enabled(mut self, enabled: bool) -> Self {
        self.schema_enabled = enabled;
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

    /// Returns `true` if `taplo` is available on `PATH`.
    pub fn is_available() -> bool {
        crate::lsp::manager::binary_exists_on_path("taplo")
    }

    /// Builds the CLI argument list (`["lsp", "stdio", ...]`).
    pub fn build_args(&self) -> Vec<String> {
        let mut args = vec!["lsp".to_string(), "stdio".to_string()];
        args.extend(self.extra_args.iter().cloned());
        args
    }

    /// Builds the `initializationOptions` JSON payload for `taplo`.
    pub fn build_init_options(&self) -> Value {
        let mut base = json!({
            "evenBetterToml": {
                "schema": {
                    "enabled": self.schema_enabled,
                },
                "formatter": {
                    "alignEntries": false,
                    "reorderKeys": false,
                },
            },
        });
        if let Some(ref extra) = self.extra_init_options {
            merge_json(&mut base, extra);
        }
        base
    }

    /// Converts this configuration into a generic [`LspClientConfig`].
    pub fn to_lsp_config(&self) -> LspClientConfig {
        LspClientConfig {
            language_id: LanguageId::new("toml"),
            program: self.binary_path.clone(),
            args: self.build_args(),
            workspace_root: self.workspace_root.clone(),
            initialization_options: self.build_init_options(),
            env: Vec::new(),
            on_wakeup: self.on_wakeup.clone(),
        }
    }

    /// Spawns `taplo lsp stdio` and returns an active non-blocking [`LspClient`].
    pub fn start(&self) -> Result<Arc<LspClient>, String> {
        LspClient::start(self.to_lsp_config())
    }
}

/// Registers an active `taplo` [`LspClient`] as the TOML (`"toml"`) intelligence provider set
/// on `registry`.
pub fn register_taplo_extension(
    registry: &LanguageRegistry,
    client: Arc<LspClient>,
) -> Arc<LspLanguageAdapter> {
    let adapter = Arc::new(LspLanguageAdapter::new(
        LanguageId::new("toml"),
        client,
        TAPLO_TRIGGER_SEQUENCES,
    ));
    adapter.register_all(registry);
    adapter
}

fn merge_json(target: &mut Value, patch: &Value) {
    match (target, patch) {
        (Value::Object(t_map), Value::Object(p_map)) => {
            for (k, v) in p_map {
                merge_json(t_map.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (t, p) => *t = p.clone(),
    }
}
