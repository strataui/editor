//! Built-in Python IntelliSense extension backed by `basedpyright-langserver`,
//! `pyright-langserver`, or `pylsp`.
//!
//! Supports configurable `extra_paths`, Python interpreter selection, type-checking mode,
//! inlay hints, and optional in-memory virtual `.pyi` stub files so host applications can
//! expose embedded Python scripting APIs cleanly to the language server.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value};

use crate::language::{LanguageId, LanguageRegistry};
use crate::lsp::client::{LspClient, LspClientConfig, LspLanguageAdapter, LspWakeupCallback};

/// Trigger sequences for Python completion (`obj.attr`, `@decorator`).
pub const PYTHON_TRIGGER_SEQUENCES: &[&str] = &[".", "@"];

/// Supported external Python language server backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PythonLspBackend {
    /// `basedpyright-langserver --stdio` (recommended default).
    #[default]
    BasedPyright,
    /// `pyright-langserver --stdio`.
    Pyright,
    /// `pylsp` (`python-lsp-server`, communicates over stdio by default).
    Pylsp,
}

impl PythonLspBackend {
    /// Default executable name for this backend.
    pub const fn default_binary(self) -> &'static str {
        match self {
            Self::BasedPyright => "basedpyright-langserver",
            Self::Pyright => "pyright-langserver",
            Self::Pylsp => "pylsp",
        }
    }

    /// Default CLI arguments required to run this backend over stdio.
    pub const fn default_args(self) -> &'static [&'static str] {
        match self {
            Self::BasedPyright | Self::Pyright => &["--stdio"],
            Self::Pylsp => &[],
        }
    }

    /// Probes `PATH` for the first installed Python language server in preference order:
    /// `basedpyright-langserver` -> `pyright-langserver` -> `pylsp`.
    pub fn detect_available() -> Option<Self> {
        for backend in [Self::BasedPyright, Self::Pyright, Self::Pylsp] {
            if binary_exists_on_path(backend.default_binary()) {
                return Some(backend);
            }
        }
        None
    }
}

/// An in-memory `.pyi` type stub file materialized for the Python language server so
/// host applications can expose embedded scripting APIs with full completion, hover,
/// and signature help.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VirtualPythonStub {
    /// Relative path inside the stub root (e.g. `"host_api.pyi"` or `"sdk/math.pyi"`).
    pub relative_path: PathBuf,
    /// Python stub source text (`.pyi`).
    pub content: String,
}

impl VirtualPythonStub {
    /// Creates a new virtual `.pyi` stub entry.
    ///
    /// If `relative_path` does not end with `.pyi` or `.py`, `.pyi` is appended automatically.
    pub fn new(relative_path: impl Into<PathBuf>, content: impl Into<String>) -> Self {
        let mut path = relative_path.into();
        let has_py_ext = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("pyi") || e.eq_ignore_ascii_case("py"));
        if !has_py_ext {
            let mut os = path.into_os_string();
            os.push(".pyi");
            path = PathBuf::from(os);
        }
        Self {
            relative_path: path,
            content: content.into(),
        }
    }
}

/// Configuration for launching a built-in Python language server session
/// (`basedpyright-langserver`, `pyright-langserver`, or `pylsp`).
#[derive(Clone)]
pub struct PythonLspConfig {
    /// Target language server backend (default: [`PythonLspBackend::BasedPyright`]).
    pub backend: PythonLspBackend,
    /// Path or executable name of the language server binary.
    pub binary_path: String,
    /// Workspace root directory used as `rootUri` / `workspaceFolders`.
    pub workspace_root: PathBuf,
    /// Optional explicit Python interpreter executable (`python.pythonPath` / `jedi.environment`).
    pub python_path: Option<PathBuf>,
    /// Extra module search directories (`python.analysis.extraPaths` / `jedi.extra_paths` / `PYTHONPATH`).
    pub extra_paths: Vec<PathBuf>,
    /// Optional in-memory `.pyi` stub files materialized on startup and added to `extra_paths`.
    pub virtual_stubs: Vec<VirtualPythonStub>,
    /// Optional explicit directory where `virtual_stubs` are materialized (defaults to a
    /// deterministic directory under `std::env::temp_dir()`).
    pub stub_dir: Option<PathBuf>,
    /// Pyright/BasedPyright type-checking strictness (`"off"`, `"basic"`, `"standard"`, `"strict"`).
    pub type_checking_mode: String,
    /// Enables auto-import completions (`python.analysis.autoImportCompletions`, default: `true`).
    pub auto_import_completions: bool,
    /// Enables variable type inlay hints (`inlayHints.variableTypes`, default: `true`).
    pub inlay_hints_variable_types: bool,
    /// Enables function return type inlay hints (`inlayHints.functionReturnTypes`, default: `true`).
    pub inlay_hints_function_return_types: bool,
    /// Enables call argument name inlay hints (`inlayHints.callArgumentNames`, default: `true`).
    pub inlay_hints_call_argument_names: bool,
    /// Extra CLI arguments appended verbatim to the server command line.
    pub extra_args: Vec<String>,
    /// Optional extra JSON `initializationOptions` deep-merged over the generated settings.
    pub extra_init_options: Option<Value>,
    /// Optional wakeup callback fired when background LSP events arrive.
    pub on_wakeup: Option<LspWakeupCallback>,
}

/// Alias matching the Pyright / BasedPyright naming convention.
pub type PyrightConfig = PythonLspConfig;

impl std::fmt::Debug for PythonLspConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PythonLspConfig")
            .field("backend", &self.backend)
            .field("binary_path", &self.binary_path)
            .field("workspace_root", &self.workspace_root)
            .field("python_path", &self.python_path)
            .field("extra_paths", &self.extra_paths)
            .field("virtual_stubs_count", &self.virtual_stubs.len())
            .field("stub_dir", &self.stub_dir)
            .field("type_checking_mode", &self.type_checking_mode)
            .field("auto_import_completions", &self.auto_import_completions)
            .field("extra_args", &self.extra_args)
            .field("extra_init_options", &self.extra_init_options)
            .field("on_wakeup", &self.on_wakeup.is_some())
            .finish()
    }
}

impl PythonLspConfig {
    /// Creates a new Python LSP configuration targeting `workspace_root` with
    /// [`PythonLspBackend::BasedPyright`].
    pub fn new(workspace_root: impl Into<PathBuf>) -> Self {
        Self::with_backend_for_root(PythonLspBackend::BasedPyright, workspace_root)
    }

    /// Creates a configuration targeting `pyright-langserver`.
    pub fn pyright(workspace_root: impl Into<PathBuf>) -> Self {
        Self::with_backend_for_root(PythonLspBackend::Pyright, workspace_root)
    }

    /// Creates a configuration targeting `pylsp` (`python-lsp-server`).
    pub fn pylsp(workspace_root: impl Into<PathBuf>) -> Self {
        Self::with_backend_for_root(PythonLspBackend::Pylsp, workspace_root)
    }

    /// Creates a configuration using the first installed backend found on `PATH`
    /// (`basedpyright-langserver` -> `pyright-langserver` -> `pylsp`), falling back
    /// to [`PythonLspBackend::BasedPyright`] if none is detected.
    pub fn auto_detect(workspace_root: impl Into<PathBuf>) -> Self {
        let backend = PythonLspBackend::detect_available().unwrap_or(PythonLspBackend::BasedPyright);
        Self::with_backend_for_root(backend, workspace_root)
    }

    fn with_backend_for_root(backend: PythonLspBackend, workspace_root: impl Into<PathBuf>) -> Self {
        Self {
            backend,
            binary_path: backend.default_binary().to_string(),
            workspace_root: workspace_root.into(),
            python_path: None,
            extra_paths: Vec::new(),
            virtual_stubs: Vec::new(),
            stub_dir: None,
            type_checking_mode: "standard".to_string(),
            auto_import_completions: true,
            inlay_hints_variable_types: true,
            inlay_hints_function_return_types: true,
            inlay_hints_call_argument_names: true,
            extra_args: Vec::new(),
            extra_init_options: None,
            on_wakeup: None,
        }
    }

    /// Switches the backend and updates `binary_path` to that backend's default executable.
    pub fn with_backend(mut self, backend: PythonLspBackend) -> Self {
        self.backend = backend;
        self.binary_path = backend.default_binary().to_string();
        self
    }

    pub fn with_binary_path(mut self, path: impl Into<String>) -> Self {
        self.binary_path = path.into();
        self
    }

    pub fn with_python_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.python_path = Some(path.into());
        self
    }

    pub fn with_extra_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.extra_paths.push(path.into());
        self
    }

    pub fn with_extra_paths<I, P>(mut self, paths: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        self.extra_paths.extend(paths.into_iter().map(Into::into));
        self
    }

    /// Adds an in-memory `.pyi` stub file (e.g. `"host_sdk.pyi"` or `"sdk/math.pyi"`).
    pub fn with_virtual_stub(
        mut self,
        relative_path: impl Into<PathBuf>,
        content: impl Into<String>,
    ) -> Self {
        self.virtual_stubs
            .push(VirtualPythonStub::new(relative_path, content));
        self
    }

    pub fn with_virtual_stubs<I>(mut self, stubs: I) -> Self
    where
        I: IntoIterator<Item = VirtualPythonStub>,
    {
        self.virtual_stubs.extend(stubs);
        self
    }

    /// Sets an explicit directory where `virtual_stubs` will be materialized.
    pub fn with_stub_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.stub_dir = Some(dir.into());
        self
    }

    pub fn with_type_checking_mode(mut self, mode: impl Into<String>) -> Self {
        self.type_checking_mode = mode.into();
        self
    }

    pub fn with_auto_import_completions(mut self, enabled: bool) -> Self {
        self.auto_import_completions = enabled;
        self
    }

    pub fn with_inlay_hints(
        mut self,
        variable_types: bool,
        function_return_types: bool,
        call_argument_names: bool,
    ) -> Self {
        self.inlay_hints_variable_types = variable_types;
        self.inlay_hints_function_return_types = function_return_types;
        self.inlay_hints_call_argument_names = call_argument_names;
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

    /// Returns the deterministic directory where `virtual_stubs` are materialized when non-empty.
    pub fn resolved_stub_dir(&self) -> Option<PathBuf> {
        if self.virtual_stubs.is_empty() {
            return None;
        }
        if let Some(ref dir) = self.stub_dir {
            return Some(dir.clone());
        }
        let mut hasher = DefaultHasher::new();
        self.workspace_root.hash(&mut hasher);
        for stub in &self.virtual_stubs {
            stub.relative_path.hash(&mut hasher);
            stub.content.hash(&mut hasher);
        }
        Some(std::env::temp_dir().join(format!("strata-editor-py-stubs-{:016x}", hasher.finish())))
    }

    /// Materializes all configured `virtual_stubs` into `target_dir`, creating parent package
    /// directories as needed and rejecting any path traversal (`..` / absolute paths).
    pub fn materialize_stubs_to(&self, target_dir: &Path) -> Result<PathBuf, String> {
        std::fs::create_dir_all(target_dir).map_err(|e| {
            format!(
                "Failed to create virtual stub directory `{}`: {e}",
                target_dir.display()
            )
        })?;
        for stub in &self.virtual_stubs {
            let safe_rel = sanitize_relative_stub_path(&stub.relative_path)?;
            let dest = target_dir.join(&safe_rel);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    format!(
                        "Failed to create stub parent directory `{}`: {e}",
                        parent.display()
                    )
                })?;
            }
            std::fs::write(&dest, stub.content.as_bytes()).map_err(|e| {
                format!("Failed to write virtual stub `{}`: {e}", dest.display())
            })?;
        }
        Ok(target_dir.to_path_buf())
    }

    /// Materializes `virtual_stubs` into [`Self::resolved_stub_dir`] if any stubs are configured.
    pub fn materialize_virtual_stubs(&self) -> Result<Option<PathBuf>, String> {
        let Some(dir) = self.resolved_stub_dir() else {
            return Ok(None);
        };
        self.materialize_stubs_to(&dir).map(Some)
    }

    /// Returns the effective `extra_paths` list including the resolved virtual stub directory
    /// (prepended so embedded API stubs take precedence).
    pub fn effective_extra_paths(&self) -> Vec<PathBuf> {
        let mut out = Vec::with_capacity(self.extra_paths.len() + 1);
        if let Some(stub_dir) = self.resolved_stub_dir() {
            out.push(stub_dir);
        }
        for p in &self.extra_paths {
            if !out.contains(p) {
                out.push(p.clone());
            }
        }
        out
    }

    /// Builds the deterministic CLI argument list passed to the configured Python language server.
    pub fn build_args(&self) -> Vec<String> {
        let mut args: Vec<String> = self
            .backend
            .default_args()
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        args.extend(self.extra_args.iter().cloned());
        args
    }

    /// Builds the `initializationOptions` / `workspace/configuration` JSON payload for
    /// `basedpyright-langserver`, `pyright-langserver`, or `pylsp`.
    pub fn build_init_options(&self) -> Value {
        let extra_path_strings: Vec<Value> = self
            .effective_extra_paths()
            .into_iter()
            .map(|p| Value::String(p.to_string_lossy().into_owned()))
            .collect();
        let stub_dir_val = self
            .resolved_stub_dir()
            .map(|p| Value::String(p.to_string_lossy().into_owned()));

        let mut analysis = json!({
            "autoSearchPaths": true,
            "useLibraryCodeForTypes": true,
            "autoImportCompletions": self.auto_import_completions,
            "typeCheckingMode": self.type_checking_mode,
            "extraPaths": extra_path_strings,
            "inlayHints": {
                "variableTypes": self.inlay_hints_variable_types,
                "functionReturnTypes": self.inlay_hints_function_return_types,
                "callArgumentNames": self.inlay_hints_call_argument_names,
            },
        });
        if let Some(ref stub_path) = stub_dir_val {
            analysis["stubPath"] = stub_path.clone();
        }

        let mut python_section = json!({
            "analysis": analysis.clone(),
        });
        if let Some(ref py) = self.python_path {
            python_section["pythonPath"] = Value::String(py.to_string_lossy().into_owned());
        }

        let mut jedi = json!({
            "extra_paths": extra_path_strings,
        });
        if let Some(ref py) = self.python_path {
            jedi["environment"] = Value::String(py.to_string_lossy().into_owned());
        }

        let mut base = json!({
            "python": python_section,
            "basedpyright": {
                "analysis": analysis,
            },
            "pylsp": {
                "plugins": {
                    "jedi": jedi,
                    "jedi_completion": {
                        "enabled": true,
                        "include_params": true,
                        "include_class_objects": true,
                        "include_function_objects": true,
                        "fuzzy": true,
                    },
                    "jedi_hover": { "enabled": true },
                    "jedi_signature_help": { "enabled": true },
                    "jedi_definition": { "enabled": true },
                    "jedi_symbols": { "enabled": true },
                },
            },
        });

        if let Some(extra) = &self.extra_init_options {
            merge_json(&mut base, extra);
        }
        base
    }

    /// Converts this configuration into a generic [`LspClientConfig`].
    pub fn to_lsp_config(&self) -> LspClientConfig {
        let mut env = Vec::new();
        let extra_paths = self.effective_extra_paths();
        if !extra_paths.is_empty() {
            let mut joined = std::env::split_paths(
                &std::env::var_os("PYTHONPATH").unwrap_or_default(),
            )
            .collect::<Vec<_>>();
            let mut combined = extra_paths;
            combined.append(&mut joined);
            if let Ok(py_path) = std::env::join_paths(combined) {
                env.push((
                    "PYTHONPATH".to_string(),
                    py_path.to_string_lossy().into_owned(),
                ));
            }
        }
        LspClientConfig {
            language_id: LanguageId::new("python"),
            program: self.binary_path.clone(),
            args: self.build_args(),
            workspace_root: self.workspace_root.clone(),
            initialization_options: self.build_init_options(),
            env,
            on_wakeup: self.on_wakeup.clone(),
        }
    }

    /// Materializes any configured `virtual_stubs` and spawns the Python language server,
    /// returning an active non-blocking [`LspClient`].
    pub fn start(&self) -> Result<Arc<LspClient>, String> {
        self.materialize_virtual_stubs()?;
        LspClient::start(self.to_lsp_config())
    }
}

/// Registers an active Python [`LspClient`] (`basedpyright-langserver`, `pyright-langserver`,
/// or `pylsp`) as the Python (`"python"`) intelligence provider set on `registry`
/// (completions, hover, definition, signature help, code actions, inlay hints,
/// document symbols, and formatting).
pub fn register_python_lsp_extension(
    registry: &LanguageRegistry,
    client: Arc<LspClient>,
) -> Arc<LspLanguageAdapter> {
    let adapter = Arc::new(LspLanguageAdapter::new(
        LanguageId::new("python"),
        client,
        PYTHON_TRIGGER_SEQUENCES,
    ));
    adapter.register_all(registry);
    adapter
}

/// Registers an active Pyright / BasedPyright [`LspClient`] as the Python (`"python"`)
/// intelligence provider set on `registry`.
pub fn register_pyright_extension(
    registry: &LanguageRegistry,
    client: Arc<LspClient>,
) -> Arc<LspLanguageAdapter> {
    register_python_lsp_extension(registry, client)
}

/// Registers an active `pylsp` (`python-lsp-server`) [`LspClient`] as the Python (`"python"`)
/// intelligence provider set on `registry`.
pub fn register_pylsp_extension(
    registry: &LanguageRegistry,
    client: Arc<LspClient>,
) -> Arc<LspLanguageAdapter> {
    register_python_lsp_extension(registry, client)
}

fn sanitize_relative_stub_path(rel: &Path) -> Result<PathBuf, String> {
    let mut clean = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "Virtual stub path `{}` must be a safe relative path without `..` or root prefixes",
                    rel.display()
                ));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err("Virtual stub path must not be empty".to_string());
    }
    Ok(clean)
}

fn binary_exists_on_path(binary: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return true;
        }
        #[cfg(windows)]
        {
            for ext in ["exe", "cmd", "bat"] {
                if dir.join(format!("{binary}.{ext}")).is_file() {
                    return true;
                }
            }
        }
    }
    false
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
