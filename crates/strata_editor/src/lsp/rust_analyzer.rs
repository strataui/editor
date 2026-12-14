//! Built-in Rust IntelliSense extension backed by `rust-analyzer`.
//!
//! Launches `rust-analyzer` against a configurable `Cargo.toml` workspace root with customizable
//! `initializationOptions` (`cargo.features`, `cargo.allTargets`, `cargo.target` for `#![no_std]`
//! embedded builds, `checkOnSave`, `procMacro.enable`, and inlay hints).

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::language::{LanguageId, LanguageRegistry};
use crate::lsp::client::{LspClient, LspClientConfig, LspLanguageAdapter, LspWakeupCallback};

/// Trigger sequences for Rust completion (`value.method`, `module::Item`).
pub const RUST_ANALYZER_TRIGGER_SEQUENCES: &[&str] = &[".", "::"];

/// Cargo feature selection mode passed to `rust-analyzer`'s `cargo.features` setting.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum RustAnalyzerFeatures {
    /// Use the crate's default features (`"default"` / omitted).
    #[default]
    Default,
    /// Enable all Cargo features (`"all"`).
    All,
    /// Enable an explicit list of Cargo features.
    List(Vec<String>),
}

/// Configuration for launching a built-in `rust-analyzer` Rust language server session.
#[derive(Clone)]
pub struct RustAnalyzerConfig {
    /// Path or executable name of `rust-analyzer` (default: `"rust-analyzer"`).
    pub binary_path: String,
    /// Directory containing the workspace `Cargo.toml`.
    pub workspace_root: PathBuf,
    /// Cargo feature configuration (`cargo.features`).
    pub cargo_features: RustAnalyzerFeatures,
    /// Whether to analyze all Cargo targets (`cargo.allTargets`, default: `true`; set `false` for `#![no_std]`).
    pub cargo_all_targets: bool,
    /// Optional target triple for cross-compilation / `#![no_std]` (`cargo.target`).
    pub cargo_target: Option<String>,
    /// Enables `cargo check` diagnostics on save (`checkOnSave`, default: `true`).
    pub check_on_save: bool,
    /// Command executed by `checkOnSave` (e.g. `"check"` or `"clippy"`, default: `"check"`).
    pub check_command: String,
    /// Enables procedural macro expansion for hover & completion (`procMacro.enable`, default: `true`).
    pub proc_macro_enable: bool,
    /// Enables chaining method type inlay hints (`inlayHints.chainingHints.enable`).
    pub inlay_hints_chaining: bool,
    /// Enables function parameter name inlay hints (`inlayHints.parameterHints.enable`).
    pub inlay_hints_parameter: bool,
    /// Enables local binding type inlay hints (`inlayHints.typeHints.enable`).
    pub inlay_hints_type: bool,
    /// Extra CLI arguments appended to `rust-analyzer`.
    pub extra_args: Vec<String>,
    /// Optional extra JSON `initializationOptions` deep-merged over the generated settings.
    pub extra_init_options: Option<Value>,
    /// Optional wakeup callback fired when background LSP events arrive.
    pub on_wakeup: Option<LspWakeupCallback>,
}

impl std::fmt::Debug for RustAnalyzerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RustAnalyzerConfig")
            .field("binary_path", &self.binary_path)
            .field("workspace_root", &self.workspace_root)
            .field("cargo_features", &self.cargo_features)
            .field("cargo_all_targets", &self.cargo_all_targets)
            .field("cargo_target", &self.cargo_target)
            .field("check_on_save", &self.check_on_save)
            .field("check_command", &self.check_command)
            .field("proc_macro_enable", &self.proc_macro_enable)
            .field("inlay_hints_chaining", &self.inlay_hints_chaining)
            .field("inlay_hints_parameter", &self.inlay_hints_parameter)
            .field("inlay_hints_type", &self.inlay_hints_type)
            .field("extra_args", &self.extra_args)
            .field("extra_init_options", &self.extra_init_options)
            .field("on_wakeup", &self.on_wakeup.is_some())
            .finish()
    }
}

impl RustAnalyzerConfig {
    /// Creates a new `rust-analyzer` configuration targeting `workspace_root`.
    pub fn new(workspace_root: impl Into<PathBuf>) -> Self {
        Self {
            binary_path: "rust-analyzer".to_string(),
            workspace_root: workspace_root.into(),
            cargo_features: RustAnalyzerFeatures::Default,
            cargo_all_targets: true,
            cargo_target: None,
            check_on_save: true,
            check_command: "check".to_string(),
            proc_macro_enable: true,
            inlay_hints_chaining: true,
            inlay_hints_parameter: true,
            inlay_hints_type: true,
            extra_args: Vec::new(),
            extra_init_options: None,
            on_wakeup: None,
        }
    }

    pub fn with_binary_path(mut self, path: impl Into<String>) -> Self {
        self.binary_path = path.into();
        self
    }

    pub fn with_cargo_features(mut self, features: RustAnalyzerFeatures) -> Self {
        self.cargo_features = features;
        self
    }

    pub fn with_cargo_all_targets(mut self, all_targets: bool) -> Self {
        self.cargo_all_targets = all_targets;
        self
    }

    pub fn with_cargo_target(mut self, target: impl Into<String>) -> Self {
        self.cargo_target = Some(target.into());
        self
    }

    pub fn with_check_on_save(mut self, enabled: bool) -> Self {
        self.check_on_save = enabled;
        self
    }

    pub fn with_check_command(mut self, command: impl Into<String>) -> Self {
        self.check_command = command.into();
        self
    }

    pub fn with_proc_macro_enable(mut self, enabled: bool) -> Self {
        self.proc_macro_enable = enabled;
        self
    }

    pub fn with_inlay_hints(mut self, type_hints: bool, param_hints: bool, chaining: bool) -> Self {
        self.inlay_hints_type = type_hints;
        self.inlay_hints_parameter = param_hints;
        self.inlay_hints_chaining = chaining;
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

    /// Builds the `initializationOptions` JSON payload for `rust-analyzer`, deep-merging
    /// `extra_init_options` if provided.
    pub fn build_init_options(&self) -> Value {
        let mut cargo = serde_json::Map::new();
        cargo.insert(
            "allTargets".to_string(),
            Value::Bool(self.cargo_all_targets),
        );
        match &self.cargo_features {
            RustAnalyzerFeatures::Default => {}
            RustAnalyzerFeatures::All => {
                cargo.insert("features".to_string(), Value::String("all".to_string()));
            }
            RustAnalyzerFeatures::List(list) => {
                cargo.insert(
                    "features".to_string(),
                    Value::Array(list.iter().cloned().map(Value::String).collect()),
                );
            }
        }
        if let Some(target) = &self.cargo_target {
            cargo.insert("target".to_string(), Value::String(target.clone()));
        }

        let mut base = json!({
            "cargo": Value::Object(cargo),
            "checkOnSave": self.check_on_save,
            "check": {
                "command": self.check_command,
            },
            "procMacro": {
                "enable": self.proc_macro_enable,
            },
            "inlayHints": {
                "chainingHints": { "enable": self.inlay_hints_chaining },
                "parameterHints": { "enable": self.inlay_hints_parameter },
                "typeHints": { "enable": self.inlay_hints_type },
            },
        });
        if let Some(extra) = &self.extra_init_options {
            merge_json(&mut base, extra);
        }
        base
    }

    /// Converts this configuration into a generic [`LspClientConfig`].
    pub fn to_lsp_config(&self) -> LspClientConfig {
        LspClientConfig {
            language_id: LanguageId::new("rust"),
            program: self.binary_path.clone(),
            args: self.extra_args.clone(),
            workspace_root: self.workspace_root.clone(),
            initialization_options: self.build_init_options(),
            env: Vec::new(),
            on_wakeup: self.on_wakeup.clone(),
        }
    }

    /// Spawns `rust-analyzer` and returns an active non-blocking [`LspClient`].
    pub fn start(&self) -> Result<Arc<LspClient>, String> {
        LspClient::start(self.to_lsp_config())
    }
}

/// Registers an active `rust-analyzer` [`LspClient`] as the Rust (`"rust"`) intelligence provider
/// set on `registry` (completions, hover, definition, signature help, code actions, inlay hints,
/// document symbols, and formatting).
pub fn register_rust_analyzer_extension(
    registry: &LanguageRegistry,
    client: Arc<LspClient>,
) -> Arc<LspLanguageAdapter> {
    let adapter = Arc::new(LspLanguageAdapter::new(
        LanguageId::new("rust"),
        client,
        RUST_ANALYZER_TRIGGER_SEQUENCES,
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
