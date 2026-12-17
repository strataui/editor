//! Central Language Server Manager (`LanguageServerManager`) for `strata-editor`.
//!
//! Coordinates shared, lazily-spawned LSP processes per `(language_family, workspace_root)`
//! across all open editor buffers (`python`, `cpp`/`c`, `rust`, `typescript`/`javascript`),
//! auto-detects installed server binaries on `PATH`, and seamlessly falls back to the built-in
//! pure-Rust [`LanguageRegistry`] providers whenever a language server binary is not installed.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::language::{HexColorProvider, LanguageId, LanguageRegistry};
use crate::lsp::client::{LspClient, LspClientConfig, LspLanguageAdapter, LspWakeupCallback};
use crate::lsp::installer::{LspInstallProgress, LspInstaller, ManagedLspServer};
use crate::widget::CodeEditorHandle;

/// Live connection status for a language managed by [`LanguageServerManager`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LanguageServerStatus {
    /// Active external LSP process connected and shared across open tabs.
    Connected { binary: String },
    /// External LSP binary is currently being downloaded/installed into app-data;
    /// built-in pure-Rust IntelliSense remains active in the meantime.
    Installing { server: String, stage: String },
    /// External LSP binary was not found on `PATH` or in app-data; built-in pure-Rust IntelliSense is active.
    FallbackOnly { expected_binary: String },
    /// Spawning the external LSP binary failed; built-in pure-Rust IntelliSense is active.
    Failed { binary: String, error: String },
    /// No external LSP server is configured for this language; built-in providers are active.
    BuiltinOnly,
}

impl LanguageServerStatus {
    /// Concise status badge suitable for an IDE status bar.
    pub fn short_label(&self) -> String {
        match self {
            Self::Connected { binary } => {
                let short = std::path::Path::new(binary)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(binary);
                format!("LSP: {short}")
            }
            Self::Installing { server, .. } => format!("Installing {server}..."),
            Self::FallbackOnly { .. } | Self::Failed { .. } | Self::BuiltinOnly => {
                "IntelliSense: Built-in".to_string()
            }
        }
    }

    pub fn is_lsp_connected(&self) -> bool {
        matches!(self, Self::Connected { .. })
    }
}

/// Custom factory callback for registering additional language servers on [`LanguageServerManager`].
pub type CustomServerFactory =
    Arc<dyn Fn(&PathBuf, Option<LspWakeupCallback>) -> Result<Arc<LspClient>, String> + Send + Sync>;

struct ManagedSlot {
    client: Option<Arc<LspClient>>,
    status: LanguageServerStatus,
}

struct ManagerInner {
    workspace_root: PathBuf,
    on_wakeup: Option<LspWakeupCallback>,
    auto_spawn_lsp: bool,
    auto_install: bool,
    /// `None` = every built-in language server family is allowed; `Some(set)` = opt-in only.
    enabled_families: Option<HashSet<String>>,
    installer: Option<LspInstaller>,
    slots: HashMap<String, ManagedSlot>,
    custom_factories: HashMap<String, (CustomServerFactory, &'static [&'static str])>,
    #[cfg(feature = "builtin-lsp-python")]
    python_config: Option<crate::lsp::PythonLspConfig>,
    #[cfg(feature = "builtin-lsp-cpp")]
    clangd_config: Option<crate::lsp::ClangdConfig>,
    #[cfg(feature = "builtin-lsp-rust")]
    rust_config: Option<crate::lsp::RustAnalyzerConfig>,
    #[cfg(feature = "builtin-lsp-ts")]
    ts_config: Option<crate::lsp::TypeScriptLspConfig>,
    #[cfg(feature = "builtin-lsp-toml")]
    toml_config: Option<crate::lsp::TaploConfig>,
}

impl ManagerInner {
    fn is_family_enabled(&self, family: &str) -> bool {
        match &self.enabled_families {
            None => true,
            Some(set) => set.contains(family),
        }
    }
}

impl Drop for ManagerInner {
    fn drop(&mut self) {
        for slot in self.slots.values_mut() {
            if let Some(client) = slot.client.take() {
                client.shutdown();
            }
        }
    }
}

/// Central workspace-scoped Language Server & IntelliSense hub.
///
/// - Lazily spawns at most **one** LSP process per language family (`python`, `cpp`/`c`, `rust`,
///   `typescript`/`javascript`) and shares it across all open tabs.
/// - Probes `PATH` before spawning so missing binaries never stall the UI thread.
/// - Pre-populates a shared [`LanguageRegistry`] with built-in syntax highlighting, pure-Rust
///   fallback IntelliSense (completions, hover, signature help, document symbols), and color swatches.
/// - Automatically shuts down all managed LSP processes when the last clone is dropped.
#[derive(Clone)]
pub struct LanguageServerManager {
    inner: Arc<Mutex<ManagerInner>>,
    registry: LanguageRegistry,
}

impl LanguageServerManager {
    /// Creates a new central manager targeting `workspace_root` with built-in syntax
    /// highlighting, pure-Rust multi-language fallback IntelliSense, and auto-detected LSP support.
    pub fn new(workspace_root: impl Into<PathBuf>) -> Self {
        let registry = LanguageRegistry::new();
        #[cfg(feature = "builtin-syntax")]
        crate::syntax::register_builtin_syntax_languages(&registry);
        registry.register_builtin_intellisense();
        registry.register_color_provider(Arc::new(HexColorProvider));

        Self {
            inner: Arc::new(Mutex::new(ManagerInner {
                workspace_root: workspace_root.into(),
                on_wakeup: None,
                auto_spawn_lsp: true,
                auto_install: false,
                enabled_families: None,
                installer: None,
                slots: HashMap::new(),
                custom_factories: HashMap::new(),
                #[cfg(feature = "builtin-lsp-python")]
                python_config: None,
                #[cfg(feature = "builtin-lsp-cpp")]
                clangd_config: None,
                #[cfg(feature = "builtin-lsp-rust")]
                rust_config: None,
                #[cfg(feature = "builtin-lsp-ts")]
                ts_config: None,
                #[cfg(feature = "builtin-lsp-toml")]
                toml_config: None,
            })),
            registry,
        }
    }

    /// Creates a new central manager targeting `workspace_root` and storing managed LSP
    /// binaries in the OS-standard app-data directory for `app_name` (e.g. `~/.local/share/slate/lsp`).
    pub fn for_app(workspace_root: impl Into<PathBuf>, app_name: &str) -> Self {
        Self::new(workspace_root).with_installer(LspInstaller::for_app(app_name))
    }

    /// Configures an explicit application data directory where managed LSP binaries are stored
    /// (`<app_data_dir>/lsp/`).
    pub fn with_app_data_dir(self, app_data_dir: impl Into<PathBuf>) -> Self {
        self.with_installer(LspInstaller::new(app_data_dir))
    }

    /// Attaches a custom [`LspInstaller`] for resolving and downloading managed LSP binaries.
    pub fn with_installer(self, installer: LspInstaller) -> Self {
        self.inner.lock().unwrap().installer = Some(installer);
        self
    }

    /// Enables or disables automatic background installation of missing language servers into
    /// the configured app-data directory when [`Self::ensure_server`] / [`Self::attach_handle`]
    /// is called (default: `false`).
    pub fn with_auto_install(self, enabled: bool) -> Self {
        self.inner.lock().unwrap().auto_install = enabled;
        self
    }

    /// Returns a clone of the configured [`LspInstaller`], if any.
    pub fn installer(&self) -> Option<LspInstaller> {
        self.inner.lock().unwrap().installer.clone()
    }

    /// Triggers a non-blocking background download & install of `server` into the configured
    /// app-data directory. Returns `true` if an installation was started.
    pub fn install_server_async(&self, server: ManagedLspServer) -> bool {
        let (installer, on_wakeup) = {
            let mut guard = self.inner.lock().unwrap();
            let Some(inst) = guard.installer.clone() else {
                return false;
            };
            let family = Self::family_key(server.subdir_name()).to_string();
            if matches!(
                guard.slots.get(&family).map(|s| &s.status),
                Some(LanguageServerStatus::Installing { .. } | LanguageServerStatus::Connected { .. })
            ) {
                return false;
            }
            guard.slots.insert(
                family,
                ManagedSlot {
                    client: None,
                    status: LanguageServerStatus::Installing {
                        server: server.display_name().to_string(),
                        stage: "Preparing download...".to_string(),
                    },
                },
            );
            (inst, guard.on_wakeup.clone())
        };

        let family = Self::family_key(server.subdir_name()).to_string();
        let inner_prog = Arc::clone(&self.inner);
        let wake_prog = on_wakeup.clone();
        let fam_prog = family.clone();
        let progress_cb = Arc::new(move |prog: LspInstallProgress| {
            if let Ok(mut guard) = inner_prog.lock() {
                guard.slots.insert(
                    fam_prog.clone(),
                    ManagedSlot {
                        client: None,
                        status: LanguageServerStatus::Installing {
                            server: prog.server.display_name().to_string(),
                            stage: prog.stage,
                        },
                    },
                );
            }
            if let Some(ref w) = wake_prog {
                w();
            }
        });

        let inner_done = Arc::clone(&self.inner);
        let wake_done = on_wakeup;
        let fam_done = family;
        installer.install_async(server, Some(progress_cb), move |res| {
            if let Ok(mut guard) = inner_done.lock() {
                match res {
                    Ok(_bin_path) => {
                        // Remove placeholder slot so the next `ensure_server`/`attach_handle`
                        // spawns the freshly installed binary from app-data.
                        guard.slots.remove(&fam_done);
                    }
                    Err(error) => {
                        guard.slots.insert(
                            fam_done,
                            ManagedSlot {
                                client: None,
                                status: LanguageServerStatus::Failed {
                                    binary: server.display_name().to_string(),
                                    error,
                                },
                            },
                        );
                    }
                }
            }
            if let Some(ref w) = wake_done {
                w();
            }
        });
        true
    }

    /// Configures a wakeup callback fired whenever any managed LSP receives asynchronous events.
    pub fn with_wakeup(self, cb: LspWakeupCallback) -> Self {
        self.inner.lock().unwrap().on_wakeup = Some(cb);
        self
    }

    /// Enables or disables automatic spawning of external LSP binaries (default: `true`).
    /// When `false`, all languages use the built-in pure-Rust IntelliSense providers only.
    pub fn with_auto_spawn_lsp(self, enabled: bool) -> Self {
        self.inner.lock().unwrap().auto_spawn_lsp = enabled;
        self
    }

    /// Restricts external language servers to the given languages (opt-in). Languages that are
    /// not listed keep using the built-in pure-Rust syntax and IntelliSense providers.
    pub fn with_enabled_languages<I, S>(self, langs: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let set: HashSet<String> = langs
            .into_iter()
            .map(|l| Self::family_key(l.as_ref()).to_string())
            .collect();
        self.inner.lock().unwrap().enabled_families = Some(set);
        self
    }

    /// Enables the external language server for `lang_id` at runtime.
    pub fn enable_language(&self, lang_id: &str) {
        let family = Self::family_key(lang_id).to_string();
        let mut guard = self.inner.lock().unwrap();
        if let Some(set) = guard.enabled_families.as_mut() {
            set.insert(family.clone());
        }
        if matches!(
            guard.slots.get(&family).map(|s| &s.status),
            Some(LanguageServerStatus::BuiltinOnly | LanguageServerStatus::FallbackOnly { .. })
        ) {
            guard.slots.remove(&family);
        }
    }

    /// Disables (and shuts down) the external language server for `lang_id`.
    pub fn disable_language(&self, lang_id: &str) {
        let family = Self::family_key(lang_id).to_string();
        let mut guard = self.inner.lock().unwrap();
        let set = guard.enabled_families.get_or_insert_with(|| {
            ["cpp", "python", "rust", "typescript", "toml"]
                .into_iter()
                .map(String::from)
                .collect()
        });
        set.remove(&family);
        if let Some(mut slot) = guard.slots.remove(&family) {
            if let Some(client) = slot.client.take() {
                client.shutdown();
            }
        }
    }

    /// Whether an external language server may be used for `lang_id`.
    pub fn is_language_enabled(&self, lang_id: &str) -> bool {
        let family = Self::family_key(lang_id);
        self.inner.lock().unwrap().is_family_enabled(family)
    }

    /// Directory where managed language-server binaries are cached, if configured.
    pub fn cache_dir(&self) -> Option<PathBuf> {
        self.inner
            .lock()
            .unwrap()
            .installer
            .as_ref()
            .map(|i| i.app_data_dir().to_path_buf())
    }

    #[cfg(feature = "builtin-lsp-python")]
    pub fn with_python_config(self, config: crate::lsp::PythonLspConfig) -> Self {
        self.inner.lock().unwrap().python_config = Some(config);
        self
    }

    #[cfg(feature = "builtin-lsp-cpp")]
    pub fn with_clangd_config(self, config: crate::lsp::ClangdConfig) -> Self {
        self.inner.lock().unwrap().clangd_config = Some(config);
        self
    }

    #[cfg(feature = "builtin-lsp-rust")]
    pub fn with_rust_analyzer_config(self, config: crate::lsp::RustAnalyzerConfig) -> Self {
        self.inner.lock().unwrap().rust_config = Some(config);
        self
    }

    #[cfg(feature = "builtin-lsp-ts")]
    pub fn with_typescript_config(self, config: crate::lsp::TypeScriptLspConfig) -> Self {
        self.inner.lock().unwrap().ts_config = Some(config);
        self
    }

    #[cfg(feature = "builtin-lsp-toml")]
    pub fn with_taplo_config(self, config: crate::lsp::TaploConfig) -> Self {
        self.inner.lock().unwrap().toml_config = Some(config);
        self
    }

    /// Registers a custom LSP server factory for any additional language ID (e.g. `"go"`, `"lua"`).
    pub fn register_custom_server(
        &self,
        lang_id: impl Into<String>,
        trigger_sequences: &'static [&'static str],
        factory: CustomServerFactory,
    ) {
        self.inner
            .lock()
            .unwrap()
            .custom_factories
            .insert(lang_id.into(), (factory, trigger_sequences));
    }

    /// Returns the shared [`LanguageRegistry`] configured with built-in IntelliSense and any
    /// connected LSP adapters. Pass `Some(manager.registry().clone())` to [`crate::CodeEditorOptions::language_registry`].
    pub fn registry(&self) -> &LanguageRegistry {
        &self.registry
    }

    /// Returns the canonical server family key for `lang_id` so related languages share one server
    /// (`c`/`cpp` -> `"cpp"`, `javascript`/`typescript` -> `"typescript"`).
    fn family_key(lang_id: &str) -> &str {
        match lang_id {
            "c" | "cpp" | "c++" => "cpp",
            "js" | "javascript" | "ts" | "typescript" => "typescript",
            "py" | "python" => "python",
            "rs" | "rust" => "rust",
            other => other,
        }
    }

    /// Ensures the language server for `lang_id` is started (if installed and enabled) and returns
    /// `(Option<Arc<LspClient>>, LanguageServerStatus)`.
    pub fn ensure_server(&self, lang_id: &LanguageId) -> (Option<Arc<LspClient>>, LanguageServerStatus) {
        let family = Self::family_key(lang_id.as_str()).to_string();

        // Fast path: already initialized or probed
        {
            let guard = self.inner.lock().unwrap();
            if let Some(slot) = guard.slots.get(&family) {
                return (slot.client.clone(), slot.status.clone());
            }
            if !guard.auto_spawn_lsp || !guard.is_family_enabled(&family) {
                return (None, LanguageServerStatus::BuiltinOnly);
            }
        }

        // Probe and start outside the mutex lock so other threads never block on process spawn
        let (client_opt, status, triggers): (Option<Arc<LspClient>>, LanguageServerStatus, &'static [&'static str]) =
            self.probe_and_start_family(&family);

        if let Some(ref client) = client_opt {
            self.register_adapter_for_family(&family, Arc::clone(client), triggers);
        }

        let mut guard = self.inner.lock().unwrap();
        let entry = guard.slots.entry(family).or_insert(ManagedSlot {
            client: client_opt,
            status,
        });
        (entry.client.clone(), entry.status.clone())
    }

    /// Attaches an editor buffer (`CodeEditorHandle`) to the managed language server for `lang_id`
    /// (if available on `PATH`). If no external LSP binary is installed, leaves the handle in
    /// zero-overhead built-in IntelliSense mode and returns [`LanguageServerStatus::FallbackOnly`].
    pub fn attach_handle(
        &self,
        handle: &CodeEditorHandle,
        uri: impl Into<String>,
        lang_id: LanguageId,
    ) -> LanguageServerStatus {
        let (client_opt, status) = self.ensure_server(&lang_id);
        if let Some(client) = client_opt {
            handle.attach_lsp(client, uri, lang_id.as_str());
        }
        status
    }

    /// Returns the last-known [`LanguageServerStatus`] for `lang_id`.
    pub fn status(&self, lang_id: &LanguageId) -> LanguageServerStatus {
        let family = Self::family_key(lang_id.as_str());
        self.inner
            .lock()
            .unwrap()
            .slots
            .get(family)
            .map(|s| s.status.clone())
            .unwrap_or(LanguageServerStatus::BuiltinOnly)
    }

    /// Gracefully shuts down all active managed LSP processes.
    pub fn shutdown_all(&self) {
        let mut guard = self.inner.lock().unwrap();
        for slot in guard.slots.values_mut() {
            if let Some(client) = slot.client.take() {
                client.shutdown();
            }
        }
        guard.slots.clear();
    }

    fn register_adapter_for_family(
        &self,
        family: &str,
        client: Arc<LspClient>,
        triggers: &'static [&'static str],
    ) {
        match family {
            "cpp" => {
                for id in ["cpp", "c"] {
                    let adapter = Arc::new(LspLanguageAdapter::new(
                        LanguageId::new(id),
                        Arc::clone(&client),
                        triggers,
                    ));
                    adapter.register_all(&self.registry);
                }
            }
            "typescript" => {
                for id in ["typescript", "javascript"] {
                    let adapter = Arc::new(LspLanguageAdapter::new(
                        LanguageId::new(id),
                        Arc::clone(&client),
                        triggers,
                    ));
                    adapter.register_all(&self.registry);
                }
            }
            other => {
                let adapter = Arc::new(LspLanguageAdapter::new(
                    LanguageId::new(other),
                    client,
                    triggers,
                ));
                adapter.register_all(&self.registry);
            }
        }
    }

    fn probe_and_start_family(
        &self,
        family: &str,
    ) -> (Option<Arc<LspClient>>, LanguageServerStatus, &'static [&'static str]) {
        #[allow(unused_variables)]
        let (workspace_root, on_wakeup, custom, installer, auto_install) = {
            let guard = self.inner.lock().unwrap();
            (
                guard.workspace_root.clone(),
                guard.on_wakeup.clone(),
                guard.custom_factories.get(family).cloned(),
                guard.installer.clone(),
                guard.auto_install,
            )
        };

        #[allow(unused_variables)]
        let resolve_bin = |server: ManagedLspServer, configured: &str| -> Option<String> {
            if let Some(ref inst) = installer {
                if let Some(managed) = inst.find_managed_binary(server) {
                    return Some(managed.to_string_lossy().into_owned());
                }
            }
            if binary_exists_on_path(configured) {
                return Some(configured.to_string());
            }
            None
        };

        if let Some((factory, triggers)) = custom {
            return match factory(&workspace_root, on_wakeup) {
                Ok(client) => (
                    Some(client),
                    LanguageServerStatus::Connected {
                        binary: family.to_string(),
                    },
                    triggers,
                ),
                Err(error) => (
                    None,
                    LanguageServerStatus::Failed {
                        binary: family.to_string(),
                        error,
                    },
                    triggers,
                ),
            };
        }

        match family {
            #[cfg(feature = "builtin-lsp-python")]
            "python" => {
                let mut cfg = self
                    .inner
                    .lock()
                    .unwrap()
                    .python_config
                    .clone()
                    .unwrap_or_else(|| crate::lsp::PythonLspConfig::auto_detect(&workspace_root));
                if cfg.on_wakeup.is_none() {
                    cfg.on_wakeup = on_wakeup;
                }
                if let Some(resolved) = resolve_bin(ManagedLspServer::Python, &cfg.binary_path) {
                    cfg.binary_path = resolved;
                } else {
                    if auto_install && installer.is_some() {
                        self.install_server_async(ManagedLspServer::Python);
                        return (
                            None,
                            LanguageServerStatus::Installing {
                                server: ManagedLspServer::Python.display_name().to_string(),
                                stage: "Downloading...".to_string(),
                            },
                            crate::lsp::PYTHON_TRIGGER_SEQUENCES,
                        );
                    }
                    return (
                        None,
                        LanguageServerStatus::FallbackOnly {
                            expected_binary: cfg.binary_path,
                        },
                        crate::lsp::PYTHON_TRIGGER_SEQUENCES,
                    );
                }
                match cfg.start() {
                    Ok(client) => (
                        Some(client),
                        LanguageServerStatus::Connected {
                            binary: cfg.binary_path,
                        },
                        crate::lsp::PYTHON_TRIGGER_SEQUENCES,
                    ),
                    Err(error) => (
                        None,
                        LanguageServerStatus::Failed {
                            binary: cfg.binary_path,
                            error,
                        },
                        crate::lsp::PYTHON_TRIGGER_SEQUENCES,
                    ),
                }
            }
            #[cfg(feature = "builtin-lsp-cpp")]
            "cpp" => {
                let mut cfg = self
                    .inner
                    .lock()
                    .unwrap()
                    .clangd_config
                    .clone()
                    .unwrap_or_else(|| crate::lsp::ClangdConfig::new(&workspace_root));
                if cfg.on_wakeup.is_none() {
                    cfg.on_wakeup = on_wakeup;
                }
                if let Some(resolved) = resolve_bin(ManagedLspServer::Cpp, &cfg.binary_path) {
                    cfg.binary_path = resolved;
                } else {
                    if auto_install && installer.is_some() {
                        self.install_server_async(ManagedLspServer::Cpp);
                        return (
                            None,
                            LanguageServerStatus::Installing {
                                server: ManagedLspServer::Cpp.display_name().to_string(),
                                stage: "Downloading...".to_string(),
                            },
                            crate::lsp::CLANGD_TRIGGER_SEQUENCES,
                        );
                    }
                    return (
                        None,
                        LanguageServerStatus::FallbackOnly {
                            expected_binary: cfg.binary_path,
                        },
                        crate::lsp::CLANGD_TRIGGER_SEQUENCES,
                    );
                }
                match cfg.start() {
                    Ok(client) => (
                        Some(client),
                        LanguageServerStatus::Connected {
                            binary: cfg.binary_path,
                        },
                        crate::lsp::CLANGD_TRIGGER_SEQUENCES,
                    ),
                    Err(error) => (
                        None,
                        LanguageServerStatus::Failed {
                            binary: cfg.binary_path,
                            error,
                        },
                        crate::lsp::CLANGD_TRIGGER_SEQUENCES,
                    ),
                }
            }
            #[cfg(feature = "builtin-lsp-rust")]
            "rust" => {
                let mut cfg = self
                    .inner
                    .lock()
                    .unwrap()
                    .rust_config
                    .clone()
                    .unwrap_or_else(|| crate::lsp::RustAnalyzerConfig::new(&workspace_root));
                if cfg.on_wakeup.is_none() {
                    cfg.on_wakeup = on_wakeup;
                }
                if let Some(resolved) = resolve_bin(ManagedLspServer::Rust, &cfg.binary_path) {
                    cfg.binary_path = resolved;
                } else {
                    if auto_install && installer.is_some() {
                        self.install_server_async(ManagedLspServer::Rust);
                        return (
                            None,
                            LanguageServerStatus::Installing {
                                server: ManagedLspServer::Rust.display_name().to_string(),
                                stage: "Downloading...".to_string(),
                            },
                            crate::lsp::RUST_ANALYZER_TRIGGER_SEQUENCES,
                        );
                    }
                    return (
                        None,
                        LanguageServerStatus::FallbackOnly {
                            expected_binary: cfg.binary_path,
                        },
                        crate::lsp::RUST_ANALYZER_TRIGGER_SEQUENCES,
                    );
                }
                match cfg.start() {
                    Ok(client) => (
                        Some(client),
                        LanguageServerStatus::Connected {
                            binary: cfg.binary_path,
                        },
                        crate::lsp::RUST_ANALYZER_TRIGGER_SEQUENCES,
                    ),
                    Err(error) => (
                        None,
                        LanguageServerStatus::Failed {
                            binary: cfg.binary_path,
                            error,
                        },
                        crate::lsp::RUST_ANALYZER_TRIGGER_SEQUENCES,
                    ),
                }
            }
            #[cfg(feature = "builtin-lsp-ts")]
            "typescript" => {
                let mut cfg = self
                    .inner
                    .lock()
                    .unwrap()
                    .ts_config
                    .clone()
                    .unwrap_or_else(|| crate::lsp::TypeScriptLspConfig::new(&workspace_root));
                if cfg.on_wakeup.is_none() {
                    cfg.on_wakeup = on_wakeup;
                }
                if let Some(resolved) = resolve_bin(ManagedLspServer::TypeScript, &cfg.binary_path)
                {
                    cfg.binary_path = resolved;
                } else {
                    if auto_install && installer.is_some() {
                        self.install_server_async(ManagedLspServer::TypeScript);
                        return (
                            None,
                            LanguageServerStatus::Installing {
                                server: ManagedLspServer::TypeScript.display_name().to_string(),
                                stage: "Downloading...".to_string(),
                            },
                            crate::lsp::TYPESCRIPT_TRIGGER_SEQUENCES,
                        );
                    }
                    return (
                        None,
                        LanguageServerStatus::FallbackOnly {
                            expected_binary: cfg.binary_path,
                        },
                        crate::lsp::TYPESCRIPT_TRIGGER_SEQUENCES,
                    );
                }
                match cfg.start() {
                    Ok(client) => (
                        Some(client),
                        LanguageServerStatus::Connected {
                            binary: cfg.binary_path,
                        },
                        crate::lsp::TYPESCRIPT_TRIGGER_SEQUENCES,
                    ),
                    Err(error) => (
                        None,
                        LanguageServerStatus::Failed {
                            binary: cfg.binary_path,
                            error,
                        },
                        crate::lsp::TYPESCRIPT_TRIGGER_SEQUENCES,
                    ),
                }
            }
            #[cfg(feature = "builtin-lsp-toml")]
            "toml" => {
                let mut cfg = self
                    .inner
                    .lock()
                    .unwrap()
                    .toml_config
                    .clone()
                    .unwrap_or_else(|| crate::lsp::TaploConfig::new(&workspace_root));
                if cfg.on_wakeup.is_none() {
                    cfg.on_wakeup = on_wakeup;
                }
                if let Some(resolved) = resolve_bin(ManagedLspServer::Toml, &cfg.binary_path) {
                    cfg.binary_path = resolved;
                } else {
                    if auto_install && installer.is_some() {
                        self.install_server_async(ManagedLspServer::Toml);
                        return (
                            None,
                            LanguageServerStatus::Installing {
                                server: ManagedLspServer::Toml.display_name().to_string(),
                                stage: "Downloading...".to_string(),
                            },
                            crate::lsp::TAPLO_TRIGGER_SEQUENCES,
                        );
                    }
                    return (
                        None,
                        LanguageServerStatus::FallbackOnly {
                            expected_binary: cfg.binary_path,
                        },
                        crate::lsp::TAPLO_TRIGGER_SEQUENCES,
                    );
                }
                match cfg.start() {
                    Ok(client) => (
                        Some(client),
                        LanguageServerStatus::Connected {
                            binary: cfg.binary_path,
                        },
                        crate::lsp::TAPLO_TRIGGER_SEQUENCES,
                    ),
                    Err(error) => (
                        None,
                        LanguageServerStatus::Failed {
                            binary: cfg.binary_path,
                            error,
                        },
                        crate::lsp::TAPLO_TRIGGER_SEQUENCES,
                    ),
                }
            }
            _ => (None, LanguageServerStatus::BuiltinOnly, &[".", "::"]),
        }
    }

    /// Creates a pre-configured [`LspClientConfig`] probe helper for testing.
    #[doc(hidden)]
    pub fn is_binary_available(binary: &str) -> bool {
        binary_exists_on_path(binary)
    }
}

/// Checks whether an executable (either absolute/relative path or `PATH` command name) exists.
pub(crate) fn binary_exists_on_path(binary: &str) -> bool {
    let p = std::path::Path::new(binary);
    if p.components().count() > 1 {
        return p.is_file();
    }
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    for dir in std::env::split_paths(&path_var) {
        if dir.join(binary).is_file() {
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

#[allow(dead_code)]
fn _assert_lsp_config_send_sync() {
    fn assert_send<T: Send>() {}
    assert_send::<LspClientConfig>();
    assert_send::<LanguageServerManager>();
}
