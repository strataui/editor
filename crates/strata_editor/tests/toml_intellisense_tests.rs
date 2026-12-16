//! Integration tests for TOML IntelliSense (`TomlFallbackProvider`, `TaploConfig`,
//! `ManagedLspServer::Toml`, and `LanguageServerManager` TOML routing).

use strata_editor::{
    CompletionItemKind, LanguageId, LanguageRegistry, LanguageServerManager, LspInstaller,
    ManagedLspServer, Position, SymbolKind, TaploConfig, TAPLO_TRIGGER_SEQUENCES,
};

#[test]
fn test_taplo_config_and_managed_installer_discovery() {
    let cfg = TaploConfig::new("/tmp/mock-toml-ws").with_schema_enabled(true);
    assert_eq!(cfg.binary_path, "taplo");
    assert_eq!(cfg.build_args(), vec!["lsp", "stdio"]);
    assert_eq!(TAPLO_TRIGGER_SEQUENCES, &[".", "[", "=", "\"", "'"]);

    let init = cfg.build_init_options();
    assert_eq!(init["evenBetterToml"]["schema"]["enabled"].as_bool(), Some(true));

    let lsp_cfg = cfg.to_lsp_config();
    assert_eq!(lsp_cfg.language_id, LanguageId::new("toml"));
    assert_eq!(
        ManagedLspServer::from_language_id("toml"),
        Some(ManagedLspServer::Toml)
    );

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let app_data = std::env::temp_dir().join(format!("strata-toml-installer-{unique}"));
    let installer = LspInstaller::new(&app_data);
    let taplo_bin = installer.server_dir(ManagedLspServer::Toml).join("bin/taplo");
    std::fs::create_dir_all(taplo_bin.parent().unwrap()).unwrap();
    std::fs::write(&taplo_bin, b"#!/bin/sh\n").unwrap();

    assert_eq!(
        installer.resolve_binary_for_language(&LanguageId::new("toml")),
        Some(taplo_bin)
    );
    let _ = std::fs::remove_dir_all(&app_data);
}

#[test]
fn test_toml_fallback_completions_hover_and_document_symbols() {
    let manager = LanguageServerManager::new(std::env::temp_dir()).with_auto_spawn_lsp(false);
    let registry: &LanguageRegistry = manager.registry();
    let toml_id = LanguageId::new("toml");

    let doc = r#"[package]
name = "demo"
ed
edition = 

[dependencies]
serde = { ver

[profile.release]
opt

[dep
"#;

    // 1. Inside `[package]`, typing `ed` suggests `edition`
    let pkg_items = registry.provide_completions(&toml_id, doc, Position::new(2, 2));
    assert!(
        pkg_items
            .iter()
            .any(|c| c.label == "edition" && c.kind == CompletionItemKind::Property),
        "Expected `edition` completion in [package]: {pkg_items:?}"
    );

    // 2. Value completion after `edition = ` suggests `"2021"` and `"2024"`
    let val_items = registry.provide_completions(&toml_id, doc, Position::new(3, 10));
    assert!(val_items.iter().any(|c| c.label == "\"2021\""));
    assert!(val_items.iter().any(|c| c.label == "\"2024\""));

    // 3. Inside `[dependencies]` inline table `{ ver`, suggests `version`
    let dep_items = registry.provide_completions(&toml_id, doc, Position::new(6, 13));
    assert!(
        dep_items
            .iter()
            .any(|c| c.label == "version" && c.kind == CompletionItemKind::Property),
        "Expected `version` completion in [dependencies]: {dep_items:?}"
    );

    // 4. Inside `[profile.release]`, typing `opt` suggests `opt-level`
    let prof_items = registry.provide_completions(&toml_id, doc, Position::new(9, 3));
    assert!(prof_items.iter().any(|c| c.label == "opt-level"));

    // 5. Section header `[dep` suggests `dependencies`
    let sec_items = registry.provide_completions(&toml_id, doc, Position::new(11, 4));
    assert!(
        sec_items
            .iter()
            .any(|c| c.label == "dependencies" && c.kind == CompletionItemKind::Module),
        "Expected `dependencies` section completion: {sec_items:?}"
    );

    // 6. Hover documentation on `edition` and `dependencies`
    let hover_ed = registry
        .provide_hover(&toml_id, doc, Position::new(3, 3))
        .expect("hover on edition");
    assert_eq!(hover_ed.title, "edition");
    assert!(hover_ed.markdown.contains("Rust language edition"));

    let hover_dep = registry
        .provide_hover(&toml_id, doc, Position::new(5, 4))
        .expect("hover on dependencies");
    assert_eq!(hover_dep.title, "dependencies");

    // 7. Hierarchical document symbols: `[package]` contains `name`
    let symbols = registry.provide_symbols(&toml_id, doc);
    let pkg_sym = symbols
        .iter()
        .find(|s| s.name == "package" && s.kind == SymbolKind::Module)
        .expect("package section symbol");
    assert!(pkg_sym
        .children
        .iter()
        .any(|c| c.name == "name" && c.kind == SymbolKind::Property));
}
