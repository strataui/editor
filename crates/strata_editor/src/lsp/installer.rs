//! Automated Language Server downloader & installer (`LspInstaller`) for `strata-editor`.
//!
//! Resolves per-application app-data directories (`~/.local/share/<app>/lsp` on Linux,
//! `~/Library/Application Support/<app>/lsp` on macOS, `%LOCALAPPDATA%\<app>\lsp` on Windows)
//! and installs isolated, self-contained language server binaries without requiring `sudo` or
//! mutating global system packages:
//! - **Python** (`basedpyright-langserver`): isolated `uv` / `python3 -m venv` + `pip install basedpyright`
//! - **TypeScript / JavaScript** (`typescript-language-server`): isolated `npm install --prefix <dir>`
//! - **C / C++** (`clangd`): official prebuilt GitHub release archive (`clangd/clangd`)
//! - **Rust** (`rust-analyzer`): `rustup component add rust-analyzer` or official GitHub release binary

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::thread;

use crate::language::LanguageId;
use crate::lsp::manager::binary_exists_on_path;

/// Built-in language servers supported by [`LspInstaller`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ManagedLspServer {
    /// Python (`basedpyright-langserver`).
    Python,
    /// C / C++ (`clangd`).
    Cpp,
    /// Rust (`rust-analyzer`).
    Rust,
    /// TypeScript / JavaScript (`typescript-language-server`).
    TypeScript,
    /// TOML (`taplo`).
    Toml,
}

impl ManagedLspServer {
    /// All built-in language servers supported for automated installation.
    pub const ALL: &'static [Self] = &[
        Self::Python,
        Self::Cpp,
        Self::Rust,
        Self::TypeScript,
        Self::Toml,
    ];

    /// Maps a [`LanguageId`] (or string alias) to its managed server family, if supported.
    pub fn from_language_id(lang: &str) -> Option<Self> {
        match lang.to_ascii_lowercase().as_str() {
            "python" | "py" => Some(Self::Python),
            "cpp" | "c" | "c++" | "cc" | "cxx" => Some(Self::Cpp),
            "rust" | "rs" => Some(Self::Rust),
            "typescript" | "ts" | "tsx" | "javascript" | "js" | "jsx" => Some(Self::TypeScript),
            "toml" => Some(Self::Toml),
            _ => None,
        }
    }

    /// Canonical subdirectory name under `<app_data>/lsp/`.
    pub const fn subdir_name(self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::Cpp => "clangd",
            Self::Rust => "rust",
            Self::TypeScript => "typescript",
            Self::Toml => "toml",
        }
    }

    /// Primary executable name for this server.
    pub const fn binary_name(self) -> &'static str {
        match self {
            Self::Python => "basedpyright-langserver",
            Self::Cpp => "clangd",
            Self::Rust => "rust-analyzer",
            Self::TypeScript => "typescript-language-server",
            Self::Toml => "taplo",
        }
    }

    /// Alternative executable names accepted on system `PATH` if already installed.
    pub const fn fallback_binary_names(self) -> &'static [&'static str] {
        match self {
            Self::Python => &["basedpyright-langserver", "pyright-langserver", "pylsp"],
            Self::Cpp => &["clangd"],
            Self::Rust => &["rust-analyzer"],
            Self::TypeScript => &["typescript-language-server"],
            Self::Toml => &["taplo"],
        }
    }

    /// Human-readable server display name.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Python => "basedpyright",
            Self::Cpp => "clangd",
            Self::Rust => "rust-analyzer",
            Self::TypeScript => "typescript-language-server",
            Self::Toml => "taplo",
        }
    }
}

/// Structured progress update emitted during [`LspInstaller`] downloads and setup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspInstallProgress {
    pub server: ManagedLspServer,
    pub stage: String,
    pub percent: Option<u8>,
}

/// Callback invoked with live installation progress updates.
pub type LspInstallProgressCallback = Arc<dyn Fn(LspInstallProgress) + Send + Sync>;

/// Resolves the platform-standard per-application data directory for `app_name`:
/// - **Linux**: `$XDG_DATA_HOME/<app_name>` or `$HOME/.local/share/<app_name>`
/// - **macOS**: `$HOME/Library/Application Support/<app_name>`
/// - **Windows**: `%LOCALAPPDATA%\<app_name>` (or `%APPDATA%\<app_name>`)
pub fn default_app_data_dir(app_name: &str) -> PathBuf {
    let clean_name = app_name.trim();
    let app = if clean_name.is_empty() {
        "strata-editor"
    } else {
        clean_name
    };

    #[cfg(target_os = "windows")]
    {
        if let Some(dir) = std::env::var_os("LOCALAPPDATA").or_else(|| std::env::var_os("APPDATA")) {
            return PathBuf::from(dir).join(app);
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join(app);
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(xdg).join(app);
        }
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home).join(".local").join("share").join(app);
        }
    }

    std::env::temp_dir().join(app)
}

/// Automated language server downloader & locator backed by an application data directory.
#[derive(Debug, Clone)]
pub struct LspInstaller {
    app_data_dir: PathBuf,
    lsp_root: PathBuf,
}

impl LspInstaller {
    /// Creates an installer storing managed servers under `<app_data_dir>/lsp`.
    pub fn new(app_data_dir: impl Into<PathBuf>) -> Self {
        let app_data_dir = app_data_dir.into();
        let lsp_root = app_data_dir.join("lsp");
        Self {
            app_data_dir,
            lsp_root,
        }
    }

    /// Creates an installer targeting the OS-standard app-data directory for `app_name`
    /// (e.g. `~/.local/share/slate/lsp` on Linux).
    pub fn for_app(app_name: &str) -> Self {
        Self::new(default_app_data_dir(app_name))
    }

    /// Returns the application data root directory.
    pub fn app_data_dir(&self) -> &Path {
        &self.app_data_dir
    }

    /// Returns the managed language server root directory (`<app_data_dir>/lsp`).
    pub fn lsp_root(&self) -> &Path {
        &self.lsp_root
    }

    /// Returns the dedicated installation directory for `server` (`<app_data_dir>/lsp/<subdir>`).
    pub fn server_dir(&self, server: ManagedLspServer) -> PathBuf {
        self.lsp_root.join(server.subdir_name())
    }

    /// Checks only the managed `<app_data_dir>/lsp/` directory for an installed binary for `server`.
    pub fn find_managed_binary(&self, server: ManagedLspServer) -> Option<PathBuf> {
        let dir = self.server_dir(server);
        let candidates = managed_binary_candidates(&dir, server);
        for c in candidates {
            if c.is_file() {
                return Some(c);
            }
        }
        // For archive-extracted servers like `clangd_19.1.2/bin/clangd`, scan 1 level deep.
        if server == ManagedLspServer::Cpp && dir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let sub = entry.path();
                    if sub.is_dir() {
                        for name in exe_names("clangd") {
                            let nested = sub.join("bin").join(&name);
                            if nested.is_file() {
                                return Some(nested);
                            }
                        }
                    }
                }
            }
        }
        None
    }

    /// Resolves the executable path for `server`, preferring an app-data managed installation
    /// under `<app_data_dir>/lsp/` and falling back to system `PATH`.
    pub fn resolve_binary(&self, server: ManagedLspServer) -> Option<PathBuf> {
        if let Some(managed) = self.find_managed_binary(server) {
            return Some(managed);
        }
        for bin in server.fallback_binary_names() {
            if binary_exists_on_path(bin) {
                return Some(PathBuf::from(bin));
            }
        }
        None
    }

    /// Resolves the executable path for a [`LanguageId`], checking app-data first then `PATH`.
    pub fn resolve_binary_for_language(&self, lang_id: &LanguageId) -> Option<PathBuf> {
        let server = ManagedLspServer::from_language_id(lang_id.as_str())?;
        self.resolve_binary(server)
    }

    /// Returns `true` if `server` is already available (in app-data or on `PATH`).
    pub fn is_installed(&self, server: ManagedLspServer) -> bool {
        self.resolve_binary(server).is_some()
    }

    /// Downloads and installs `server` into `<app_data_dir>/lsp/<subdir>` synchronously.
    ///
    /// Returns the resolved executable path on success. If `server` is already installed
    /// in app-data, returns its path immediately without re-downloading.
    pub fn install_blocking(
        &self,
        server: ManagedLspServer,
        on_progress: Option<&LspInstallProgressCallback>,
    ) -> Result<PathBuf, String> {
        if let Some(existing) = self.find_managed_binary(server) {
            emit_progress(on_progress, server, "Already installed", Some(100));
            return Ok(existing);
        }

        let target_dir = self.server_dir(server);
        std::fs::create_dir_all(&target_dir).map_err(|e| {
            format!(
                "Failed to create LSP install directory `{}`: {e}",
                target_dir.display()
            )
        })?;

        match server {
            ManagedLspServer::Python => install_python_server(&target_dir, on_progress),
            ManagedLspServer::TypeScript => install_typescript_server(&target_dir, on_progress),
            ManagedLspServer::Cpp => install_clangd_server(&target_dir, on_progress),
            ManagedLspServer::Rust => install_rust_analyzer_server(&target_dir, on_progress),
            ManagedLspServer::Toml => install_taplo_server(&target_dir, on_progress),
        }?;

        let bin = self.find_managed_binary(server).or_else(|| {
            // `rustup component add rust-analyzer` installs into the active toolchain on PATH
            if server == ManagedLspServer::Rust && binary_exists_on_path("rust-analyzer") {
                Some(PathBuf::from("rust-analyzer"))
            } else {
                None
            }
        });
        match bin {
            Some(path) => {
                emit_progress(on_progress, server, "Installed", Some(100));
                Ok(path)
            }
            None => Err(format!(
                "Installation of `{}` completed but executable was not found in `{}`",
                server.display_name(),
                target_dir.display()
            )),
        }
    }

    /// Downloads and installs `server` on a background thread so the UI never blocks.
    pub fn install_async<F>(
        &self,
        server: ManagedLspServer,
        on_progress: Option<LspInstallProgressCallback>,
        on_complete: F,
    ) where
        F: FnOnce(Result<PathBuf, String>) + Send + 'static,
    {
        let installer = self.clone();
        let _ = thread::Builder::new()
            .name(format!("strata-lsp-install-{}", server.subdir_name()))
            .spawn(move || {
                let res = installer.install_blocking(server, on_progress.as_ref());
                on_complete(res);
            });
    }
}

fn emit_progress(
    cb: Option<&LspInstallProgressCallback>,
    server: ManagedLspServer,
    stage: impl Into<String>,
    percent: Option<u8>,
) {
    if let Some(f) = cb {
        f(LspInstallProgress {
            server,
            stage: stage.into(),
            percent,
        });
    }
}

fn exe_names(base: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        vec![
            format!("{base}.exe"),
            format!("{base}.cmd"),
            format!("{base}.bat"),
            base.to_string(),
        ]
    }
    #[cfg(not(windows))]
    {
        vec![base.to_string()]
    }
}

fn managed_binary_candidates(dir: &Path, server: ManagedLspServer) -> Vec<PathBuf> {
    let mut out = Vec::new();
    match server {
        ManagedLspServer::Python => {
            for bin in ["basedpyright-langserver", "pyright-langserver", "pylsp"] {
                for name in exe_names(bin) {
                    out.push(dir.join("bin").join(&name));
                    out.push(dir.join("Scripts").join(&name));
                    out.push(dir.join("venv").join("bin").join(&name));
                    out.push(dir.join("venv").join("Scripts").join(&name));
                }
            }
        }
        ManagedLspServer::TypeScript => {
            for name in exe_names("typescript-language-server") {
                out.push(dir.join("node_modules").join(".bin").join(&name));
                out.push(dir.join("bin").join(&name));
            }
        }
        ManagedLspServer::Cpp => {
            for name in exe_names("clangd") {
                out.push(dir.join("bin").join(&name));
            }
        }
        ManagedLspServer::Rust => {
            for name in exe_names("rust-analyzer") {
                out.push(dir.join("bin").join(&name));
            }
        }
        ManagedLspServer::Toml => {
            for name in exe_names("taplo") {
                out.push(dir.join("bin").join(&name));
            }
        }
    }
    out
}

fn run_cmd(program: &str, args: &[&str], cwd: Option<&Path>) -> Result<(), String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let output = cmd
        .output()
        .map_err(|e| format!("Failed to invoke `{program}`: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let snippet = stderr.lines().rev().take(4).collect::<Vec<_>>().join(" | ");
        Err(format!(
            "`{program} {}` exited with {}: {}",
            args.join(" "),
            output.status,
            snippet
        ))
    }
}

fn install_python_server(
    target_dir: &Path,
    on_progress: Option<&LspInstallProgressCallback>,
) -> Result<(), String> {
    let venv_dir = target_dir.join("venv");
    let venv_str = venv_dir.to_string_lossy().into_owned();

    // Prefer `uv` if installed (10x faster isolated venv + pip install), else `python3 -m venv`
    if binary_exists_on_path("uv") {
        emit_progress(
            on_progress,
            ManagedLspServer::Python,
            "Creating Python environment via uv...",
            Some(25),
        );
        run_cmd("uv", &["venv", "--clear", &venv_str], Some(target_dir))?;
        let venv_python = find_venv_python(&venv_dir)
            .ok_or_else(|| "uv created venv without python executable".to_string())?;
        let py_str = venv_python.to_string_lossy().into_owned();
        emit_progress(
            on_progress,
            ManagedLspServer::Python,
            "Installing basedpyright...",
            Some(60),
        );
        return run_cmd(
            "uv",
            &["pip", "install", "--python", &py_str, "basedpyright"],
            Some(target_dir),
        );
    }

    let python = if binary_exists_on_path("python3") {
        "python3"
    } else if binary_exists_on_path("python") {
        "python"
    } else {
        return Err(
            "Neither `uv` nor `python3`/`python` was found on PATH to install `basedpyright`"
                .to_string(),
        );
    };

    emit_progress(
        on_progress,
        ManagedLspServer::Python,
        "Creating isolated Python venv...",
        Some(25),
    );
    run_cmd(python, &["-m", "venv", &venv_str], Some(target_dir))?;

    let venv_python = find_venv_python(&venv_dir)
        .ok_or_else(|| "Python venv did not contain a python executable".to_string())?;
    let py_str = venv_python.to_string_lossy().into_owned();

    emit_progress(
        on_progress,
        ManagedLspServer::Python,
        "Installing basedpyright via pip...",
        Some(60),
    );
    run_cmd(
        &py_str,
        &["-m", "pip", "install", "--quiet", "--upgrade", "basedpyright"],
        Some(target_dir),
    )
}

fn find_venv_python(venv_dir: &Path) -> Option<PathBuf> {
    for rel in ["bin/python3", "bin/python", "Scripts/python.exe"] {
        let p = venv_dir.join(rel);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn install_typescript_server(
    target_dir: &Path,
    on_progress: Option<&LspInstallProgressCallback>,
) -> Result<(), String> {
    if !binary_exists_on_path("npm") {
        return Err(
            "`npm` was not found on PATH to install `typescript-language-server`".to_string(),
        );
    }
    let prefix = target_dir.to_string_lossy().into_owned();
    emit_progress(
        on_progress,
        ManagedLspServer::TypeScript,
        "Installing typescript-language-server via npm...",
        Some(40),
    );
    run_cmd(
        "npm",
        &[
            "install",
            "--no-audit",
            "--no-fund",
            "--prefix",
            &prefix,
            "typescript",
            "typescript-language-server",
        ],
        Some(target_dir),
    )
}

fn install_clangd_server(
    target_dir: &Path,
    on_progress: Option<&LspInstallProgressCallback>,
) -> Result<(), String> {
    if !binary_exists_on_path("curl") {
        return Err("`curl` was not found on PATH to download `clangd`".to_string());
    }
    let asset_prefix = clangd_platform_asset_prefix()?;

    emit_progress(
        on_progress,
        ManagedLspServer::Cpp,
        "Querying latest clangd release...",
        Some(15),
    );
    let api_out = Command::new("curl")
        .args([
            "-fsSL",
            "-H",
            "User-Agent: strata-editor",
            "https://api.github.com/repos/clangd/clangd/releases/latest",
        ])
        .output()
        .map_err(|e| format!("Failed to query GitHub releases for clangd: {e}"))?;
    if !api_out.status.success() {
        return Err(format!(
            "GitHub API query for clangd failed ({})",
            api_out.status
        ));
    }
    let meta: serde_json::Value = serde_json::from_slice(&api_out.stdout)
        .map_err(|e| format!("Invalid GitHub release JSON for clangd: {e}"))?;
    let download_url = meta
        .get("assets")
        .and_then(|a| a.as_array())
        .and_then(|arr| {
            arr.iter().find_map(|asset| {
                let name = asset.get("name")?.as_str()?;
                if name.starts_with(asset_prefix) && name.ends_with(".zip") {
                    asset.get("browser_download_url")?.as_str().map(str::to_string)
                } else {
                    None
                }
            })
        })
        .ok_or_else(|| format!("No clangd release asset matching `{asset_prefix}*.zip` found"))?;

    let archive = target_dir.join("clangd.zip");
    let archive_str = archive.to_string_lossy().into_owned();
    emit_progress(
        on_progress,
        ManagedLspServer::Cpp,
        "Downloading clangd archive...",
        Some(45),
    );
    run_cmd("curl", &["-fsSL", "-o", &archive_str, &download_url], Some(target_dir))?;

    emit_progress(
        on_progress,
        ManagedLspServer::Cpp,
        "Extracting clangd...",
        Some(80),
    );
    let target_str = target_dir.to_string_lossy().into_owned();
    if binary_exists_on_path("unzip") {
        run_cmd("unzip", &["-q", "-o", &archive_str, "-d", &target_str], Some(target_dir))?;
    } else if binary_exists_on_path("bsdtar") {
        run_cmd("bsdtar", &["-xf", &archive_str, "-C", &target_str], Some(target_dir))?;
    } else if binary_exists_on_path("python3") {
        run_cmd(
            "python3",
            &[
                "-c",
                "import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])",
                &archive_str,
                &target_str,
            ],
            Some(target_dir),
        )?;
    } else {
        return Err("No `unzip`, `bsdtar`, or `python3` available to extract clangd.zip".to_string());
    }
    let _ = std::fs::remove_file(&archive);
    ensure_executable_under(target_dir, "clangd");
    Ok(())
}

fn clangd_platform_asset_prefix() -> Result<&'static str, String> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Ok("clangd-linux-")
    }
    #[cfg(all(target_os = "macos", any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        Ok("clangd-mac-")
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        Ok("clangd-windows-")
    }
    #[cfg(not(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "macos", any(target_arch = "aarch64", target_arch = "x86_64")),
        all(target_os = "windows", target_arch = "x86_64")
    )))]
    {
        Err("No official prebuilt clangd archive for this OS/architecture".to_string())
    }
}

fn install_rust_analyzer_server(
    target_dir: &Path,
    on_progress: Option<&LspInstallProgressCallback>,
) -> Result<(), String> {
    if binary_exists_on_path("rustup") {
        emit_progress(
            on_progress,
            ManagedLspServer::Rust,
            "Installing rust-analyzer via rustup...",
            Some(50),
        );
        if run_cmd("rustup", &["component", "add", "rust-analyzer"], Some(target_dir)).is_ok() {
            return Ok(());
        }
    }

    if !binary_exists_on_path("curl") {
        return Err("`curl` (or `rustup`) is required to install `rust-analyzer`".to_string());
    }
    let asset = rust_analyzer_asset_name()?;
    let url = format!("https://github.com/rust-lang/rust-analyzer/releases/latest/download/{asset}");
    let bin_dir = target_dir.join("bin");
    std::fs::create_dir_all(&bin_dir)
        .map_err(|e| format!("Failed to create `{}`: {e}", bin_dir.display()))?;

    let gz_path = bin_dir.join(asset);
    let gz_str = gz_path.to_string_lossy().into_owned();
    emit_progress(
        on_progress,
        ManagedLspServer::Rust,
        "Downloading rust-analyzer binary...",
        Some(50),
    );
    run_cmd("curl", &["-fsSL", "-o", &gz_str, &url], Some(&bin_dir))?;

    emit_progress(
        on_progress,
        ManagedLspServer::Rust,
        "Decompressing rust-analyzer...",
        Some(85),
    );
    let dest_bin = bin_dir.join(if cfg!(windows) {
        "rust-analyzer.exe"
    } else {
        "rust-analyzer"
    });
    if asset.ends_with(".gz") {
        if binary_exists_on_path("gzip") {
            run_cmd("gzip", &["-d", "-f", &gz_str], Some(&bin_dir))?;
            let extracted = bin_dir.join(asset.trim_end_matches(".gz"));
            if extracted.is_file() && extracted != dest_bin {
                let _ = std::fs::rename(&extracted, &dest_bin);
            }
        } else if binary_exists_on_path("python3") {
            let dest_str = dest_bin.to_string_lossy().into_owned();
            run_cmd(
                "python3",
                &[
                    "-c",
                    "import gzip, shutil, sys; \
                     src = gzip.open(sys.argv[1], 'rb'); \
                     dst = open(sys.argv[2], 'wb'); \
                     shutil.copyfileobj(src, dst); src.close(); dst.close()",
                    &gz_str,
                    &dest_str,
                ],
                Some(&bin_dir),
            )?;
            let _ = std::fs::remove_file(&gz_path);
        } else {
            return Err("No `gzip` or `python3` available to decompress rust-analyzer".to_string());
        }
    }
    set_executable_bit(&dest_bin);
    Ok(())
}

fn rust_analyzer_asset_name() -> Result<&'static str, String> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Ok("rust-analyzer-x86_64-unknown-linux-gnu.gz")
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        Ok("rust-analyzer-aarch64-unknown-linux-gnu.gz")
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Ok("rust-analyzer-aarch64-apple-darwin.gz")
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        Ok("rust-analyzer-x86_64-apple-darwin.gz")
    }
    #[cfg(not(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
    )))]
    {
        Err("Unsupported OS/architecture for direct rust-analyzer download".to_string())
    }
}

fn install_taplo_server(
    target_dir: &Path,
    on_progress: Option<&LspInstallProgressCallback>,
) -> Result<(), String> {
    if !binary_exists_on_path("curl") {
        if binary_exists_on_path("cargo") {
            let root = target_dir.to_string_lossy().into_owned();
            emit_progress(
                on_progress,
                ManagedLspServer::Toml,
                "Installing taplo-cli via cargo...",
                Some(50),
            );
            return run_cmd(
                "cargo",
                &["install", "taplo-cli", "--locked", "--features", "lsp", "--root", &root],
                Some(target_dir),
            );
        }
        return Err("`curl` (or `cargo`) is required to install `taplo`".to_string());
    }

    let asset = taplo_asset_name()?;
    let url = format!("https://github.com/tamasfe/taplo/releases/latest/download/{asset}");
    let bin_dir = target_dir.join("bin");
    std::fs::create_dir_all(&bin_dir)
        .map_err(|e| format!("Failed to create `{}`: {e}", bin_dir.display()))?;

    let gz_path = bin_dir.join(asset);
    let gz_str = gz_path.to_string_lossy().into_owned();
    emit_progress(
        on_progress,
        ManagedLspServer::Toml,
        "Downloading taplo binary...",
        Some(45),
    );
    run_cmd("curl", &["-fsSL", "-o", &gz_str, &url], Some(&bin_dir))?;

    emit_progress(
        on_progress,
        ManagedLspServer::Toml,
        "Decompressing taplo...",
        Some(80),
    );
    let dest_bin = bin_dir.join(if cfg!(windows) { "taplo.exe" } else { "taplo" });
    if binary_exists_on_path("gzip") {
        run_cmd("gzip", &["-d", "-f", &gz_str], Some(&bin_dir))?;
        let extracted = bin_dir.join(asset.trim_end_matches(".gz"));
        if extracted.is_file() && extracted != dest_bin {
            let _ = std::fs::rename(&extracted, &dest_bin);
        }
    } else if binary_exists_on_path("python3") {
        let dest_str = dest_bin.to_string_lossy().into_owned();
        run_cmd(
            "python3",
            &[
                "-c",
                "import gzip, shutil, sys; \
                 src = gzip.open(sys.argv[1], 'rb'); \
                 dst = open(sys.argv[2], 'wb'); \
                 shutil.copyfileobj(src, dst); src.close(); dst.close()",
                &gz_str,
                &dest_str,
            ],
            Some(&bin_dir),
        )?;
        let _ = std::fs::remove_file(&gz_path);
    } else {
        return Err("No `gzip` or `python3` available to decompress taplo".to_string());
    }
    set_executable_bit(&dest_bin);
    Ok(())
}

fn taplo_asset_name() -> Result<&'static str, String> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        Ok("taplo-full-linux-x86_64.gz")
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        Ok("taplo-full-linux-aarch64.gz")
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Ok("taplo-full-darwin-aarch64.gz")
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        Ok("taplo-full-darwin-x86_64.gz")
    }
    #[cfg(not(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
    )))]
    {
        Err("Unsupported OS/architecture for direct taplo download".to_string())
    }
}

fn ensure_executable_under(dir: &Path, binary_name: &str) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let candidate = p.join("bin").join(binary_name);
                if candidate.is_file() {
                    set_executable_bit(&candidate);
                }
            }
        }
    }
}

#[cfg(unix)]
fn set_executable_bit(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_mode(perms.mode() | 0o755);
        let _ = std::fs::set_permissions(path, perms);
    }
}

#[cfg(not(unix))]
fn set_executable_bit(_path: &Path) {}
