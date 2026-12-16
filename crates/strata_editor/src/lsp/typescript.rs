//! Built-in TypeScript & JavaScript IntelliSense extension backed by
//! `typescript-language-server`.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::language::{LanguageId, LanguageRegistry};
use crate::lsp::client::{LspClient, LspClientConfig, LspLanguageAdapter, LspWakeupCallback};

/// Trigger sequences for TypeScript / JavaScript completion (`obj.prop`, imports, decorators).
pub const TYPESCRIPT_TRIGGER_SEQUENCES: &[&str] = &[".", "\"", "'", "/", "@", "<"];

/// Configuration for launching a built-in `typescript-language-server` session.
#[derive(Clone)]
pub struct TypeScriptLspConfig {
    /// Executable name or path (default: `"typescript-language-server"`).
    pub binary_path: String,
    /// Workspace root directory (`tsconfig.json` / `package.json` root).
    pub workspace_root: PathBuf,
    /// Optional explicit path to `tsserver.js`.
    pub tsserver_path: Option<PathBuf>,
    /// Extra CLI arguments appended after `--stdio`.
    pub extra_args: Vec<String>,
    /// Optional extra JSON `initializationOptions` deep-merged over the generated settings.
    pub extra_init_options: Option<Value>,
    /// Optional wakeup callback fired when background LSP events arrive.
    pub on_wakeup: Option<LspWakeupCallback>,
}

impl std::fmt::Debug for TypeScriptLspConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TypeScriptLspConfig")
            .field("binary_path", &self.binary_path)
            .field("workspace_root", &self.workspace_root)
            .field("tsserver_path", &self.tsserver_path)
            .field("extra_args", &self.extra_args)
            .field("extra_init_options", &self.extra_init_options)
            .field("on_wakeup", &self.on_wakeup.is_some())
            .finish()
    }
}

impl TypeScriptLspConfig {
    /// Creates a new `typescript-language-server` configuration targeting `workspace_root`.
    pub fn new(workspace_root: impl Into<PathBuf>) -> Self {
        Self {
            binary_path: "typescript-language-server".to_string(),
            workspace_root: workspace_root.into(),
            tsserver_path: None,
            extra_args: Vec::new(),
            extra_init_options: None,
            on_wakeup: None,
        }
    }

    pub fn with_binary_path(mut self, path: impl Into<String>) -> Self {
        self.binary_path = path.into();
        self
    }

    pub fn with_tsserver_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.tsserver_path = Some(path.into());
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

    /// Returns `true` if `typescript-language-server` is available on `PATH`.
    pub fn is_available() -> bool {
        crate::lsp::manager::binary_exists_on_path("typescript-language-server")
    }

    /// Builds the CLI argument list passed to `typescript-language-server`.
    pub fn build_args(&self) -> Vec<String> {
        let mut args = vec!["--stdio".to_string()];
        args.extend(self.extra_args.iter().cloned());
        args
    }

    /// Builds the `initializationOptions` JSON payload for `typescript-language-server`.
    pub fn build_init_options(&self) -> Value {
        let mut base = json!({
            "hostInfo": "strata-editor",
            "preferences": {
                "includeInlayParameterNameHints": "literals",
                "includeInlayVariableTypeHints": true,
                "includeInlayFunctionLikeReturnTypeHints": true,
                "includeCompletionsForModuleExports": true,
            },
        });
        if let Some(ref ts_path) = self.tsserver_path {
            base["tsserver"] = json!({
                "path": ts_path.to_string_lossy(),
            });
        }
        if let Some(ref extra) = self.extra_init_options {
            merge_json(&mut base, extra);
        }
        base
    }

    /// Converts this configuration into a generic [`LspClientConfig`].
    pub fn to_lsp_config(&self) -> LspClientConfig {
        LspClientConfig {
            language_id: LanguageId::new("typescript"),
            program: self.binary_path.clone(),
            args: self.build_args(),
            workspace_root: self.workspace_root.clone(),
            initialization_options: self.build_init_options(),
            env: Vec::new(),
            on_wakeup: self.on_wakeup.clone(),
        }
    }

    /// Spawns `typescript-language-server` and returns an active non-blocking [`LspClient`].
    pub fn start(&self) -> Result<Arc<LspClient>, String> {
        LspClient::start(self.to_lsp_config())
    }
}

/// Registers an active `typescript-language-server` [`LspClient`] for TypeScript (`"typescript"`).
pub fn register_typescript_extension(
    registry: &LanguageRegistry,
    client: Arc<LspClient>,
) -> Arc<LspLanguageAdapter> {
    let adapter = Arc::new(LspLanguageAdapter::new(
        LanguageId::new("typescript"),
        client,
        TYPESCRIPT_TRIGGER_SEQUENCES,
    ));
    adapter.register_all(registry);
    adapter
}

/// Registers an active `typescript-language-server` [`LspClient`] for JavaScript (`"javascript"`).
pub fn register_javascript_extension(
    registry: &LanguageRegistry,
    client: Arc<LspClient>,
) -> Arc<LspLanguageAdapter> {
    let adapter = Arc::new(LspLanguageAdapter::new(
        LanguageId::new("javascript"),
        client,
        TYPESCRIPT_TRIGGER_SEQUENCES,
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
