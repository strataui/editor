//! Built-in pure-Rust TOML fallback IntelliSense provider.

use std::collections::HashSet;
use std::sync::Arc;

use crate::cursor::Position;
use crate::language::{
    CompletionItem, CompletionItemKind, CompletionProvider, DocumentSymbol, DocumentSymbolProvider,
    HoverInfo, HoverProvider, LanguageId, LanguageRegistry, SymbolKind,
};

struct TomlKeySpec {
    name: &'static str,
    detail: &'static str,
    doc: &'static str,
}

const TOML_SECTIONS: &[TomlKeySpec] = &[
    TomlKeySpec { name: "package", detail: "Cargo package metadata", doc: "Defines package identity (`name`, `version`, `edition`, `license`, etc.)." },
    TomlKeySpec { name: "dependencies", detail: "Runtime crate dependencies", doc: "Specifies library and binary runtime dependencies." },
    TomlKeySpec { name: "dev-dependencies", detail: "Test/example/bench dependencies", doc: "Dependencies compiled only for tests, examples, and benchmarks." },
    TomlKeySpec { name: "build-dependencies", detail: "build.rs dependencies", doc: "Dependencies available to the package's `build.rs` build script." },
    TomlKeySpec { name: "features", detail: "Conditional compilation features", doc: "Declares optional Cargo feature flags and their dependency activations." },
    TomlKeySpec { name: "workspace", detail: "Cargo workspace configuration", doc: "Configures multi-crate workspace `members`, `resolver`, and shared dependencies." },
    TomlKeySpec { name: "workspace.package", detail: "Shared workspace package metadata", doc: "Fields inherited by member crates via `field.workspace = true`." },
    TomlKeySpec { name: "workspace.dependencies", detail: "Shared workspace dependencies", doc: "Central dependency versions inherited via `dep = { workspace = true }`." },
    TomlKeySpec { name: "profile.dev", detail: "Development build profile", doc: "Compiler optimization, debug info, and incremental build settings for `cargo build`." },
    TomlKeySpec { name: "profile.release", detail: "Release build profile", doc: "Compiler optimization, LTO, and stripping settings for `cargo build --release`." },
    TomlKeySpec { name: "lib", detail: "Library target settings", doc: "Configures library crate name, path, and `crate-type`." },
    TomlKeySpec { name: "bin", detail: "Binary target (`[[bin]]`)", doc: "Declares a runnable executable target." },
    TomlKeySpec { name: "example", detail: "Example target (`[[example]]`)", doc: "Declares an example target under `examples/`." },
    TomlKeySpec { name: "test", detail: "Integration test (`[[test]]`)", doc: "Declares an integration test target under `tests/`." },
    TomlKeySpec { name: "bench", detail: "Benchmark target (`[[bench]]`)", doc: "Declares a benchmark target under `benches/`." },
    TomlKeySpec { name: "lints.rust", detail: "rustc lint levels", doc: "Configures `allow`, `warn`, `deny`, or `forbid` for rustc lints." },
    TomlKeySpec { name: "lints.clippy", detail: "Clippy lint levels", doc: "Configures `allow`, `warn`, `deny`, or `forbid` for Clippy lints." },
    TomlKeySpec { name: "build-system", detail: "PEP 518 Python build system", doc: "Specifies Python build backend (`requires`, `build-backend`)." },
    TomlKeySpec { name: "project", detail: "PEP 621 Python project metadata", doc: "Standard Python package metadata (`name`, `version`, `requires-python`, `dependencies`)." },
    TomlKeySpec { name: "tool.pyright", detail: "Pyright configuration", doc: "Type-checking and import search path settings for Pyright." },
    TomlKeySpec { name: "tool.basedpyright", detail: "BasedPyright configuration", doc: "Type-checking and analysis settings for BasedPyright." },
    TomlKeySpec { name: "tool.ruff", detail: "Ruff linter/formatter config", doc: "Python linting and formatting settings for Ruff." },
    TomlKeySpec { name: "tool.pytest.ini_options", detail: "pytest configuration", doc: "Test discovery and execution options for pytest." },
];

const TOML_PACKAGE_KEYS: &[TomlKeySpec] = &[
    TomlKeySpec { name: "name", detail: "string", doc: "Unique package name." },
    TomlKeySpec { name: "version", detail: "semver string", doc: "Semantic version (e.g. `\"0.1.0\"`)." },
    TomlKeySpec { name: "edition", detail: "\"2018\" | \"2021\" | \"2024\"", doc: "Rust language edition for this package." },
    TomlKeySpec { name: "authors", detail: "array[string]", doc: "List of package authors." },
    TomlKeySpec { name: "description", detail: "string", doc: "Short description of the package." },
    TomlKeySpec { name: "license", detail: "SPDX string", doc: "SPDX license expression (e.g. `\"MIT OR Apache-2.0\"`)." },
    TomlKeySpec { name: "repository", detail: "URL string", doc: "Source repository URL." },
    TomlKeySpec { name: "homepage", detail: "URL string", doc: "Project homepage URL." },
    TomlKeySpec { name: "documentation", detail: "URL string", doc: "API documentation URL." },
    TomlKeySpec { name: "readme", detail: "path | bool", doc: "Path to README file (e.g. `\"README.md\"`)." },
    TomlKeySpec { name: "keywords", detail: "array[string]", doc: "Up to 5 crate discovery keywords." },
    TomlKeySpec { name: "categories", detail: "array[string]", doc: "crates.io category slugs." },
    TomlKeySpec { name: "publish", detail: "bool | array[string]", doc: "Set `false` to prevent accidental publishing." },
    TomlKeySpec { name: "rust-version", detail: "string", doc: "Minimum supported Rust version (MSRV)." },
    TomlKeySpec { name: "default-run", detail: "string", doc: "Default binary executed by `cargo run`." },
];

const TOML_DEPENDENCY_KEYS: &[TomlKeySpec] = &[
    TomlKeySpec { name: "version", detail: "semver req", doc: "Version requirement string (e.g. `\"1.0\"`)." },
    TomlKeySpec { name: "path", detail: "relative path", doc: "Local filesystem path to a path dependency." },
    TomlKeySpec { name: "git", detail: "git URL", doc: "Git repository URL for a git dependency." },
    TomlKeySpec { name: "branch", detail: "string", doc: "Git branch name." },
    TomlKeySpec { name: "tag", detail: "string", doc: "Git tag name." },
    TomlKeySpec { name: "rev", detail: "commit SHA", doc: "Exact Git commit revision." },
    TomlKeySpec { name: "features", detail: "array[string]", doc: "List of dependency features to enable." },
    TomlKeySpec { name: "default-features", detail: "bool", doc: "Whether to enable the dependency's `default` feature set." },
    TomlKeySpec { name: "optional", detail: "bool", doc: "Marks this dependency as optional (activated via `[features]`)." },
    TomlKeySpec { name: "workspace", detail: "bool", doc: "Inherits dependency specification from `[workspace.dependencies]`." },
    TomlKeySpec { name: "package", detail: "string", doc: "Renames the crate locally while referring to its real package name." },
];

const TOML_PROFILE_KEYS: &[TomlKeySpec] = &[
    TomlKeySpec { name: "opt-level", detail: "0 | 1 | 2 | 3 | \"s\" | \"z\"", doc: "Compiler optimization level." },
    TomlKeySpec { name: "debug", detail: "bool | 0 | 1 | 2 | \"line-tables-only\"", doc: "Amount of debug info emitted." },
    TomlKeySpec { name: "lto", detail: "bool | \"thin\" | \"fat\"", doc: "Link-time optimization mode." },
    TomlKeySpec { name: "codegen-units", detail: "integer", doc: "Number of parallel codegen units (1 gives maximum optimization)." },
    TomlKeySpec { name: "panic", detail: "\"unwind\" | \"abort\"", doc: "Panic unwinding strategy." },
    TomlKeySpec { name: "strip", detail: "\"none\" | \"debuginfo\" | \"symbols\"", doc: "Symbols/debuginfo stripped from the final binary." },
    TomlKeySpec { name: "incremental", detail: "bool", doc: "Enables or disables incremental compilation." },
];

const TOML_WORKSPACE_KEYS: &[TomlKeySpec] = &[
    TomlKeySpec { name: "resolver", detail: "\"1\" | \"2\" | \"3\"", doc: "Cargo feature resolver version." },
    TomlKeySpec { name: "members", detail: "array[string]", doc: "Workspace member crate paths or globs." },
    TomlKeySpec { name: "exclude", detail: "array[string]", doc: "Paths excluded from the workspace." },
    TomlKeySpec { name: "default-members", detail: "array[string]", doc: "Default crates built when invoking Cargo at the workspace root." },
];

const TOML_PROJECT_KEYS: &[TomlKeySpec] = &[
    TomlKeySpec { name: "name", detail: "string", doc: "Python distribution package name." },
    TomlKeySpec { name: "version", detail: "string", doc: "PEP 440 version string." },
    TomlKeySpec { name: "description", detail: "string", doc: "One-line summary of the project." },
    TomlKeySpec { name: "requires-python", detail: "version spec", doc: "Supported Python version range (e.g. `\">=3.10\"`)." },
    TomlKeySpec { name: "dependencies", detail: "array[string]", doc: "PEP 508 runtime dependency specifiers." },
    TomlKeySpec { name: "optional-dependencies", detail: "table", doc: "Optional dependency groups (extras)." },
    TomlKeySpec { name: "readme", detail: "string", doc: "Path to project README file." },
    TomlKeySpec { name: "license", detail: "table | string", doc: "Project license metadata." },
    TomlKeySpec { name: "requires", detail: "array[string]", doc: "Build-time dependencies for `[build-system]`." },
    TomlKeySpec { name: "build-backend", detail: "string", doc: "PEP 517 build backend import path." },
];

/// Pure-Rust TOML IntelliSense provider (section-aware keys & headers for `Cargo.toml`,
/// `pyproject.toml`, and generic `.toml` files, plus hover docs and hierarchical outline symbols).
#[derive(Debug, Default)]
pub struct TomlFallbackProvider;

impl TomlFallbackProvider {
    pub fn new() -> Arc<Self> {
        Arc::new(Self)
    }

    pub fn register_all(self: &Arc<Self>, registry: &LanguageRegistry) {
        registry.register_completion_provider(Arc::clone(self) as Arc<dyn CompletionProvider>);
        registry.register_hover_provider(Arc::clone(self) as Arc<dyn HoverProvider>);
        registry.register_symbol_provider(Arc::clone(self) as Arc<dyn DocumentSymbolProvider>);
    }
}

fn is_toml_key_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.')
}

fn toml_prefix_at(text: &str, pos: Position) -> String {
    let Some(line) = text.split('\n').nth(pos.line) else {
        return String::new();
    };
    let chars: Vec<char> = line.chars().collect();
    let end = pos.col.min(chars.len());
    let mut start = end;
    while start > 0 && is_toml_key_char(chars[start - 1]) {
        start -= 1;
    }
    chars[start..end].iter().collect()
}

fn toml_word_at(text: &str, pos: Position) -> Option<(String, usize, usize)> {
    let line = text.split('\n').nth(pos.line)?;
    let chars: Vec<char> = line.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut idx = pos.col.min(chars.len());
    if idx == chars.len() || !is_toml_key_char(chars[idx]) {
        if idx > 0 && is_toml_key_char(chars[idx - 1]) {
            idx -= 1;
        } else {
            return None;
        }
    }
    let mut start = idx;
    while start > 0 && is_toml_key_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_toml_key_char(chars[end]) {
        end += 1;
    }
    let word: String = chars[start..end].iter().collect();
    if word.is_empty() {
        None
    } else {
        Some((word, start, end))
    }
}

fn active_toml_section(text: &str, line_idx: usize) -> Option<String> {
    let mut section = None;
    for (idx, raw) in text.split('\n').enumerate() {
        if idx > line_idx {
            break;
        }
        let trimmed = raw.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let inner = trimmed
                .trim_start_matches('[')
                .trim_end_matches(']')
                .trim();
            if !inner.is_empty() {
                section = Some(inner.to_string());
            }
        }
    }
    section
}

fn keys_for_toml_section(section: Option<&str>) -> &'static [TomlKeySpec] {
    match section {
        Some("package") | Some("workspace.package") => TOML_PACKAGE_KEYS,
        Some(s) if s.ends_with("dependencies") => TOML_DEPENDENCY_KEYS,
        Some(s) if s.starts_with("profile.") => TOML_PROFILE_KEYS,
        Some("workspace") => TOML_WORKSPACE_KEYS,
        Some("project") | Some("build-system") => TOML_PROJECT_KEYS,
        _ => TOML_PACKAGE_KEYS,
    }
}

impl CompletionProvider for TomlFallbackProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new("toml")
    }

    fn trigger_characters(&self) -> &[char] {
        &['.', '[', '=', '"']
    }

    fn trigger_sequences(&self) -> &'static [&'static str] {
        &[".", "[", "=", "\""]
    }

    fn provide_completions(&self, text: &str, pos: Position) -> Vec<CompletionItem> {
        let line = text.split('\n').nth(pos.line).unwrap_or("");
        let line_before: String = line.chars().take(pos.col).collect();
        let trimmed_before = line_before.trim_start();
        let prefix = toml_prefix_at(text, pos);
        let prefix_lower = prefix.to_ascii_lowercase();

        let mut items = Vec::new();
        let mut seen = HashSet::new();

        // 1. Section header completion (`[pack|` or `[[bi|`)
        if trimmed_before.starts_with('[') && !trimmed_before.contains(']') {
            for sec in TOML_SECTIONS {
                if !prefix.is_empty() && !sec.name.to_ascii_lowercase().starts_with(&prefix_lower) {
                    continue;
                }
                if seen.insert(sec.name.to_string()) {
                    items.push(CompletionItem {
                        label: sec.name.to_string(),
                        insert_text: sec.name.to_string(),
                        kind: CompletionItemKind::Module,
                        detail: Some(sec.detail.to_string()),
                        documentation: Some(sec.doc.to_string()),
                        sort_priority: 10,
                    });
                }
            }
            return items;
        }

        // 2. Value completion after `=` (outside inline `{ ... }` key positions)
        let in_inline_table = line_before.contains('{') && !line_before.ends_with('}');
        let active_segment = if in_inline_table {
            line_before
                .rsplit(['{', ','])
                .next()
                .unwrap_or(&line_before)
        } else {
            line_before.as_str()
        };
        if let Some((lhs, _)) = active_segment.split_once('=') {
            let key = lhs.trim();
            let value_suggestions: &[(&str, &str)] = match key {
                "edition" => &[("\"2021\"", "Rust 2021 edition"), ("\"2024\"", "Rust 2024 edition")],
                "resolver" => &[("\"2\"", "Cargo v2 resolver"), ("\"3\"", "Cargo v3 resolver")],
                "lto" => &[("\"thin\"", "Thin LTO"), ("\"fat\"", "Fat LTO"), ("true", "Enable LTO"), ("false", "Disable LTO")],
                "panic" => &[("\"unwind\"", "Stack unwinding"), ("\"abort\"", "Abort on panic")],
                "strip" => &[("\"symbols\"", "Strip symbols"), ("\"debuginfo\"", "Strip debuginfo"), ("\"none\"", "Keep all")],
                _ => &[("true", "TOML boolean true"), ("false", "TOML boolean false")],
            };
            for (val, doc) in value_suggestions {
                if !prefix.is_empty() && !val.trim_matches('"').starts_with(&prefix_lower) {
                    continue;
                }
                if seen.insert((*val).to_string()) {
                    items.push(CompletionItem {
                        label: (*val).to_string(),
                        insert_text: (*val).to_string(),
                        kind: CompletionItemKind::Constant,
                        detail: Some((*doc).to_string()),
                        documentation: None,
                        sort_priority: 10,
                    });
                }
            }
            return items;
        }

        // 3. Context-aware keys for the active `[section]` (or inline `{ ... }` dependency table)
        let section = active_toml_section(text, pos.line);
        let section_keys = if in_inline_table
            && section
                .as_deref()
                .is_some_and(|s| s.ends_with("dependencies"))
        {
            TOML_DEPENDENCY_KEYS
        } else {
            keys_for_toml_section(section.as_deref())
        };

        for spec in section_keys {
            if !prefix.is_empty() && !spec.name.to_ascii_lowercase().starts_with(&prefix_lower) {
                continue;
            }
            if seen.insert(spec.name.to_string()) {
                items.push(CompletionItem {
                    label: spec.name.to_string(),
                    insert_text: spec.name.to_string(),
                    kind: CompletionItemKind::Property,
                    detail: Some(spec.detail.to_string()),
                    documentation: Some(spec.doc.to_string()),
                    sort_priority: 10,
                });
            }
        }

        // 4. Local keys already defined in this file
        for raw in text.split('\n') {
            let t = raw.trim();
            if t.is_empty() || t.starts_with('#') || t.starts_with('[') {
                continue;
            }
            if let Some((lhs, _)) = t.split_once('=') {
                let k = lhs.trim();
                if !k.is_empty()
                    && k.chars().all(is_toml_key_char)
                    && (prefix.is_empty() || k.to_ascii_lowercase().starts_with(&prefix_lower))
                    && seen.insert(k.to_string())
                {
                    items.push(CompletionItem {
                        label: k.to_string(),
                        insert_text: k.to_string(),
                        kind: CompletionItemKind::Variable,
                        detail: Some("local key".to_string()),
                        documentation: None,
                        sort_priority: 20,
                    });
                }
            }
        }

        // 5. TOML boolean literals
        for kw in ["true", "false"] {
            if !prefix.is_empty() && !kw.starts_with(&prefix_lower) {
                continue;
            }
            if seen.insert(kw.to_string()) {
                items.push(CompletionItem {
                    label: kw.to_string(),
                    insert_text: kw.to_string(),
                    kind: CompletionItemKind::Keyword,
                    detail: Some("boolean".to_string()),
                    documentation: None,
                    sort_priority: 30,
                });
            }
        }

        items.sort_by(|a, b| {
            a.sort_priority
                .cmp(&b.sort_priority)
                .then_with(|| a.label.cmp(&b.label))
        });
        items
    }
}

impl HoverProvider for TomlFallbackProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new("toml")
    }

    fn provide_hover(&self, text: &str, pos: Position) -> Option<HoverInfo> {
        let (word, start_col, end_col) = toml_word_at(text, pos)?;
        let range = Some((Position::new(pos.line, start_col), Position::new(pos.line, end_col)));

        let all_specs = TOML_SECTIONS
            .iter()
            .chain(TOML_PACKAGE_KEYS.iter())
            .chain(TOML_DEPENDENCY_KEYS.iter())
            .chain(TOML_PROFILE_KEYS.iter())
            .chain(TOML_WORKSPACE_KEYS.iter())
            .chain(TOML_PROJECT_KEYS.iter());

        if let Some(spec) = all_specs.into_iter().find(|s| s.name == word) {
            return Some(HoverInfo {
                title: spec.name.to_string(),
                markdown: format!("```toml\n{} # {}\n```\n\n{}", spec.name, spec.detail, spec.doc),
                range,
            });
        }
        None
    }
}

impl DocumentSymbolProvider for TomlFallbackProvider {
    fn language_id(&self) -> LanguageId {
        LanguageId::new("toml")
    }

    fn provide_symbols(&self, text: &str) -> Vec<DocumentSymbol> {
        let mut sections: Vec<DocumentSymbol> = Vec::new();
        for (line_idx, raw) in text.split('\n').enumerate() {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let col = raw.len() - raw.trim_start().len();
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                let is_array = trimmed.starts_with("[[");
                let name = trimmed
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .trim()
                    .to_string();
                if !name.is_empty() {
                    sections.push(DocumentSymbol {
                        name,
                        detail: Some(if is_array { "array of tables" } else { "table" }.to_string()),
                        kind: if is_array {
                            SymbolKind::Struct
                        } else {
                            SymbolKind::Module
                        },
                        start_line: line_idx,
                        end_line: line_idx,
                        selection_col: col,
                        children: Vec::new(),
                    });
                }
            } else if let Some((lhs, rhs)) = trimmed.split_once('=') {
                let key = lhs.trim();
                if !key.is_empty() {
                    let prop = DocumentSymbol {
                        name: key.to_string(),
                        detail: Some(rhs.trim().to_string()),
                        kind: SymbolKind::Property,
                        start_line: line_idx,
                        end_line: line_idx,
                        selection_col: col,
                        children: Vec::new(),
                    };
                    if let Some(parent) = sections.last_mut() {
                        parent.end_line = line_idx;
                        parent.children.push(prop);
                    } else {
                        sections.push(prop);
                    }
                }
            }
        }
        sections
    }
}
