//! Integration tests for [`LspInstaller`], per-app app-data resolution, and
//! [`LanguageServerManager`] managed-binary discovery.

use std::path::PathBuf;

use strata_editor::{
    default_app_data_dir, LanguageId, LanguageServerManager, LanguageServerStatus, LspInstaller,
    ManagedLspServer,
};

#[test]
fn test_default_app_data_dir_and_server_mapping() {
    let dir = default_app_data_dir("slate");
    assert!(
        dir.ends_with("slate"),
        "Expected app-data dir to end with 'slate', got {:?}",
        dir
    );
    let fallback = default_app_data_dir("   ");
    assert!(fallback.ends_with("strata-editor"));

    assert_eq!(
        ManagedLspServer::from_language_id("python"),
        Some(ManagedLspServer::Python)
    );
    assert_eq!(
        ManagedLspServer::from_language_id("c"),
        Some(ManagedLspServer::Cpp)
    );
    assert_eq!(
        ManagedLspServer::from_language_id("cpp"),
        Some(ManagedLspServer::Cpp)
    );
    assert_eq!(
        ManagedLspServer::from_language_id("rust"),
        Some(ManagedLspServer::Rust)
    );
    assert_eq!(
        ManagedLspServer::from_language_id("typescript"),
        Some(ManagedLspServer::TypeScript)
    );
    assert_eq!(
        ManagedLspServer::from_language_id("javascript"),
        Some(ManagedLspServer::TypeScript)
    );
    assert_eq!(ManagedLspServer::from_language_id("json"), None);
}

#[test]
fn test_lsp_installer_resolves_managed_app_data_binaries_before_path() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let app_data = std::env::temp_dir().join(format!("strata-lsp-installer-test-{unique}"));
    let installer = LspInstaller::new(&app_data);

    assert_eq!(installer.app_data_dir(), app_data.as_path());
    assert_eq!(installer.lsp_root(), app_data.join("lsp").as_path());

    // Initially nothing is installed under this fresh app-data directory
    assert!(installer.find_managed_binary(ManagedLspServer::Python).is_none());
    assert!(installer.find_managed_binary(ManagedLspServer::TypeScript).is_none());
    assert!(installer.find_managed_binary(ManagedLspServer::Cpp).is_none());
    assert!(installer.find_managed_binary(ManagedLspServer::Rust).is_none());

    // Simulate installed managed binaries in app-data layouts
    let py_bin = installer
        .server_dir(ManagedLspServer::Python)
        .join("venv/bin/basedpyright-langserver");
    let ts_bin = installer
        .server_dir(ManagedLspServer::TypeScript)
        .join("node_modules/.bin/typescript-language-server");
    let cpp_bin = installer
        .server_dir(ManagedLspServer::Cpp)
        .join("clangd_19.1.2/bin/clangd");
    let rs_bin = installer
        .server_dir(ManagedLspServer::Rust)
        .join("bin/rust-analyzer");

    for p in [&py_bin, &ts_bin, &cpp_bin, &rs_bin] {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"#!/bin/sh\n").unwrap();
    }

    assert_eq!(
        installer.find_managed_binary(ManagedLspServer::Python),
        Some(py_bin.clone())
    );
    assert_eq!(
        installer.find_managed_binary(ManagedLspServer::TypeScript),
        Some(ts_bin.clone())
    );
    assert_eq!(
        installer.find_managed_binary(ManagedLspServer::Cpp),
        Some(cpp_bin.clone())
    );
    assert_eq!(
        installer.find_managed_binary(ManagedLspServer::Rust),
        Some(rs_bin.clone())
    );

    // LanguageId lookup resolves through managed app-data directory
    assert_eq!(
        installer.resolve_binary_for_language(&LanguageId::new("python")),
        Some(py_bin.clone())
    );
    assert_eq!(
        installer.resolve_binary_for_language(&LanguageId::new("c")),
        Some(cpp_bin.clone())
    );
    assert_eq!(
        installer.resolve_binary_for_language(&LanguageId::new("javascript")),
        Some(ts_bin.clone())
    );

    // Already-installed blocking call returns immediately without network access
    let res = installer
        .install_blocking(ManagedLspServer::Python, None)
        .expect("already installed returns Ok");
    assert_eq!(res, py_bin);

    // LanguageServerManager configured with app_data_dir exposes the installer
    let mgr = LanguageServerManager::new(&app_data)
        .with_app_data_dir(&app_data)
        .with_auto_spawn_lsp(false);
    assert_eq!(
        mgr.installer().unwrap().lsp_root(),
        PathBuf::from(&app_data).join("lsp").as_path()
    );
    let status = LanguageServerStatus::Installing {
        server: "basedpyright".to_string(),
        stage: "Downloading...".to_string(),
    };
    assert_eq!(status.short_label(), "Installing basedpyright...");

    let _ = std::fs::remove_dir_all(&app_data);
}
