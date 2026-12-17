//! High-level, opt-in editor intelligence API.
//!
//! [`EditorIntelligence`] bundles everything a host application needs to get a modern code
//! editing experience out of `strata-editor` with a handful of builder calls:
//!
//! - built-in syntax highlighting and pure-Rust IntelliSense for every bundled language,
//! - optional managed language servers (C/C++, Python, Rust, TypeScript/JavaScript, TOML),
//!   downloaded into a cache directory you choose.
//!
//! ```no_run
//! use strata_editor::EditorIntelligence;
//!
//! let intel = EditorIntelligence::builder("/path/to/project")
//!     .cache_dir("/path/to/cache/lsp")
//!     .enable_cpp()
//!     .enable_python()
//!     .auto_install(true)
//!     .build();
//! let opts = intel.configure_options(Default::default());
//! # let _ = opts;
//! ```

use std::path::PathBuf;

use crate::language::LanguageRegistry;
use crate::widget::CodeEditorOptions;

/// Builder for [`EditorIntelligence`]. Language servers are opt-in; syntax highlighting and
/// built-in IntelliSense are always available.
#[derive(Clone)]
pub struct EditorIntelligenceBuilder {
    workspace_root: PathBuf,
    cache_dir: Option<PathBuf>,
    app_cache_name: Option<String>,
    /// `None` = all language servers allowed; `Some(list)` = only the listed languages.
    enabled_languages: Option<Vec<String>>,
    auto_install: bool,
    #[cfg(feature = "builtin-lsp")]
    on_wakeup: Option<crate::lsp::LspWakeupCallback>,
}

impl EditorIntelligenceBuilder {
    fn new(workspace_root: PathBuf) -> Self {
        Self {
            workspace_root,
            cache_dir: None,
            app_cache_name: None,
            enabled_languages: Some(Vec::new()),
            auto_install: false,
            #[cfg(feature = "builtin-lsp")]
            on_wakeup: None,
        }
    }

    /// Directory where managed language-server executables are cached.
    pub fn cache_dir(mut self, path: impl Into<PathBuf>) -> Self {
        self.cache_dir = Some(path.into());
        self
    }

    /// Uses the OS-standard application-data directory for `app_name` as the cache.
    pub fn app_cache(mut self, app_name: impl Into<String>) -> Self {
        self.app_cache_name = Some(app_name.into());
        self
    }

    /// Download missing language servers into the cache automatically (default: `false`).
    pub fn auto_install(mut self, enabled: bool) -> Self {
        self.auto_install = enabled;
        self
    }

    pub fn enable_cpp(self) -> Self {
        self.enable_language("cpp")
    }

    pub fn enable_python(self) -> Self {
        self.enable_language("python")
    }

    pub fn enable_rust(self) -> Self {
        self.enable_language("rust")
    }

    pub fn enable_typescript(self) -> Self {
        self.enable_language("typescript")
    }

    pub fn enable_toml(self) -> Self {
        self.enable_language("toml")
    }

    /// Enables the language server for any language id (`"cpp"`, `"python"`, ...).
    pub fn enable_language(mut self, lang_id: impl Into<String>) -> Self {
        if let Some(list) = self.enabled_languages.as_mut() {
            list.push(lang_id.into());
        }
        self
    }

    /// Allows every built-in language server.
    pub fn enable_all_lsp(mut self) -> Self {
        self.enabled_languages = None;
        self
    }

    /// Callback fired when a language server delivers asynchronous events (request a repaint).
    #[cfg(feature = "builtin-lsp")]
    pub fn on_wakeup(mut self, cb: crate::lsp::LspWakeupCallback) -> Self {
        self.on_wakeup = Some(cb);
        self
    }

    pub fn build(self) -> EditorIntelligence {
        #[cfg(feature = "builtin-lsp")]
        {
            use crate::lsp::{LanguageServerManager, LspInstaller};
            let mut manager = LanguageServerManager::new(self.workspace_root.clone());
            if let Some(dir) = self.cache_dir.clone() {
                manager = manager.with_installer(LspInstaller::new(dir));
            } else if let Some(name) = self.app_cache_name.as_deref() {
                manager = manager.with_installer(LspInstaller::for_app(name));
            }
            manager = manager.with_auto_install(self.auto_install);
            if let Some(cb) = self.on_wakeup.clone() {
                manager = manager.with_wakeup(cb);
            }
            if let Some(list) = &self.enabled_languages {
                manager = manager.with_enabled_languages(list.iter());
            }
            EditorIntelligence { manager }
        }
        #[cfg(not(feature = "builtin-lsp"))]
        {
            let registry = LanguageRegistry::new();
            #[cfg(feature = "builtin-syntax")]
            crate::syntax::register_builtin_syntax_languages(&registry);
            registry.register_builtin_intellisense();
            registry.register_color_provider(std::sync::Arc::new(crate::language::HexColorProvider));
            let enabled = self.enabled_languages.clone();
            EditorIntelligence {
                registry,
                cache_dir: self.cache_dir.clone(),
                enabled: std::sync::Arc::new(std::sync::Mutex::new(enabled)),
            }
        }
    }
}

/// Ready-to-use language intelligence for one or more editors.
#[derive(Clone)]
pub struct EditorIntelligence {
    #[cfg(feature = "builtin-lsp")]
    manager: crate::lsp::LanguageServerManager,
    #[cfg(not(feature = "builtin-lsp"))]
    registry: LanguageRegistry,
    #[cfg(not(feature = "builtin-lsp"))]
    cache_dir: Option<PathBuf>,
    #[cfg(not(feature = "builtin-lsp"))]
    enabled: std::sync::Arc<std::sync::Mutex<Option<Vec<String>>>>,
}

impl EditorIntelligence {
    pub fn builder(workspace_root: impl Into<PathBuf>) -> EditorIntelligenceBuilder {
        EditorIntelligenceBuilder::new(workspace_root.into())
    }

    /// Shared language registry (syntax, completion, hover, ... providers).
    pub fn registry(&self) -> &LanguageRegistry {
        #[cfg(feature = "builtin-lsp")]
        {
            self.manager.registry()
        }
        #[cfg(not(feature = "builtin-lsp"))]
        {
            &self.registry
        }
    }

    /// Returns `options` wired to this intelligence instance.
    pub fn configure_options(&self, mut options: CodeEditorOptions) -> CodeEditorOptions {
        options.language_registry = Some(self.registry().clone());
        options
    }

    pub fn cache_dir(&self) -> Option<PathBuf> {
        #[cfg(feature = "builtin-lsp")]
        {
            self.manager.cache_dir()
        }
        #[cfg(not(feature = "builtin-lsp"))]
        {
            self.cache_dir.clone()
        }
    }

    pub fn enable_language(&self, lang_id: &str) {
        #[cfg(feature = "builtin-lsp")]
        self.manager.enable_language(lang_id);
        #[cfg(not(feature = "builtin-lsp"))]
        if let Some(list) = self.enabled.lock().unwrap().as_mut() {
            list.push(lang_id.to_string());
        }
    }

    pub fn disable_language(&self, lang_id: &str) {
        #[cfg(feature = "builtin-lsp")]
        self.manager.disable_language(lang_id);
        #[cfg(not(feature = "builtin-lsp"))]
        {
            let family = family(lang_id);
            let mut g = self.enabled.lock().unwrap();
            let list = g.get_or_insert_with(Vec::new);
            list.retain(|l| family_of(l) != family);
        }
    }

    pub fn is_language_enabled(&self, lang_id: &str) -> bool {
        #[cfg(feature = "builtin-lsp")]
        {
            self.manager.is_language_enabled(lang_id)
        }
        #[cfg(not(feature = "builtin-lsp"))]
        {
            let fam = family(lang_id);
            match &*self.enabled.lock().unwrap() {
                None => true,
                Some(list) => list.iter().any(|l| family_of(l) == fam),
            }
        }
    }

    /// Underlying language-server manager.
    #[cfg(feature = "builtin-lsp")]
    pub fn manager(&self) -> &crate::lsp::LanguageServerManager {
        &self.manager
    }

    #[cfg(feature = "builtin-lsp")]
    pub fn status(&self, lang_id: &str) -> crate::lsp::LanguageServerStatus {
        self.manager.status(&crate::language::LanguageId::new(lang_id))
    }

    /// Attaches `handle` to the language server for the language detected from `file_path`.
    #[cfg(feature = "builtin-lsp")]
    pub fn attach(
        &self,
        handle: &crate::widget::CodeEditorHandle,
        file_path: impl AsRef<std::path::Path>,
    ) -> crate::lsp::LanguageServerStatus {
        let lang = self
            .registry()
            .detect_language(&file_path.as_ref().to_string_lossy());
        self.attach_with_language(handle, file_path, lang)
    }

    /// Attaches `handle` using an explicit language id.
    #[cfg(feature = "builtin-lsp")]
    pub fn attach_with_language(
        &self,
        handle: &crate::widget::CodeEditorHandle,
        file_path: impl AsRef<std::path::Path>,
        lang_id: impl Into<crate::language::LanguageId>,
    ) -> crate::lsp::LanguageServerStatus {
        let uri = crate::lsp::path_to_file_uri(file_path.as_ref());
        self.manager.attach_handle(handle, uri, lang_id.into())
    }

    /// Stops all running language servers.
    pub fn shutdown(&self) {
        #[cfg(feature = "builtin-lsp")]
        self.manager.shutdown_all();
    }
}

#[cfg(not(feature = "builtin-lsp"))]
fn family(lang: &str) -> &str {
    match lang {
        "c" | "cpp" | "c++" => "cpp",
        "js" | "javascript" | "ts" | "typescript" => "typescript",
        "py" | "python" => "python",
        "rs" | "rust" => "rust",
        other => other,
    }
}

#[cfg(not(feature = "builtin-lsp"))]
fn family_of(l: &String) -> &str {
    family(l.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_opt_in_languages_and_cache_dir() {
        let tmp = std::env::temp_dir().join("strata-intel-ws");
        let cache = std::env::temp_dir().join("strata-intel-cache");
        let intel = EditorIntelligence::builder(&tmp)
            .cache_dir(&cache)
            .enable_cpp()
            .enable_python()
            .auto_install(false)
            .build();
        assert_eq!(intel.cache_dir(), Some(cache));
        assert!(intel.is_language_enabled("cpp"));
        assert!(intel.is_language_enabled("c"));
        assert!(intel.is_language_enabled("python"));
        assert!(!intel.is_language_enabled("rust"));
        assert!(!intel.is_language_enabled("typescript"));
        intel.enable_language("rust");
        assert!(intel.is_language_enabled("rust"));
        intel.disable_language("cpp");
        assert!(!intel.is_language_enabled("cpp"));
        assert!(!intel.is_language_enabled("c"));
        let opts = intel.configure_options(CodeEditorOptions::default());
        assert!(opts.language_registry.is_some());
    }
}
