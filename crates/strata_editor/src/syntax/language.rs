//! Built-in language enum, registration helper, and cross-line lexer state.

use serde::{Deserialize, Serialize};

use super::highlighter::SyntaxHighlighter;

/// Supported language syntaxes for the Monaco-class code editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Language {
    #[default]
    Rust,
    Python,
    Json,
    Yaml,
    Toml,
    XmlSdf,
    Cpp,
    JavaScript,
    TypeScript,
    Markdown,
    Shell,
    Html,
    PlainText,
    /// Table-driven language extension covering 40+ additional built-in languages.
    Generic(crate::generic_lang::GenericLang),
}

impl Language {
    /// Returns all 10 primary code/config languages supported by `strata-editor`.
    pub const ALL_LANGUAGES: &'static [Language] = &[
        Language::Rust,
        Language::Python,
        Language::Json,
        Language::Yaml,
        Language::Toml,
        Language::XmlSdf,
        Language::Cpp,
        Language::JavaScript,
        Language::TypeScript,
        Language::Markdown,
        Language::Shell,
    ];

    /// Infers the [`Language`] from a file extension or Markdown fence info string
    /// (case-insensitive, with or without leading dot).
    pub fn from_extension(ext: &str) -> Self {
        let cleaned = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        match cleaned.as_str() {
            "rs" | "rust" => Self::Rust,
            "py" | "pyi" | "pyw" | "python" | "python3" => Self::Python,
            "json" | "jsonc" | "geojson" => Self::Json,
            "yml" | "yaml" => Self::Yaml,
            "toml" => Self::Toml,
            "xml" | "sdf" | "urdf" | "xacro" | "world" | "launch" | "svg" => Self::XmlSdf,
            "h" | "cc" | "cpp" | "c++" | "cxx" | "hh" | "hpp" | "hxx" | "ino" => Self::Cpp,
            "js" | "mjs" | "cjs" | "jsx" | "javascript" => Self::JavaScript,
            "ts" | "mts" | "cts" | "tsx" | "typescript" => Self::TypeScript,
            "md" | "markdown" | "mdx" => Self::Markdown,
            "sh" | "bash" | "zsh" | "ksh" | "shell" | "console" => Self::Shell,
            "html" | "htm" => Self::Html,
            other => {
                if let Some(g) = crate::generic_lang::GenericLang::from_extension(other)
                    .or_else(|| crate::generic_lang::GenericLang::from_id(other))
                {
                    Self::Generic(g)
                } else {
                    Self::PlainText
                }
            }
        }
    }

    /// Infers the [`Language`] from a filename or path.
    pub fn from_filename(path: &str) -> Self {
        let base = path.rsplit(['/', '\\']).next().unwrap_or(path);
        match base {
            "Cargo.lock" | "Cargo.toml" => return Self::Toml,
            ".bashrc" | ".zshrc" | ".profile" => return Self::Shell,
            _ => {}
        }
        if let Some(g) = crate::generic_lang::GenericLang::from_filename(base) {
            return Self::Generic(g);
        }
        if let Some((_, ext)) = base.rsplit_once('.') {
            Self::from_extension(ext)
        } else {
            Self::PlainText
        }
    }

    /// Human-readable display label for status bars and language pickers.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Python => "Python",
            Self::Json => "JSON",
            Self::Yaml => "YAML",
            Self::Toml => "TOML",
            Self::XmlSdf => "XML / SDF",
            Self::Cpp => "C / C++",
            Self::JavaScript => "JavaScript",
            Self::TypeScript => "TypeScript",
            Self::Markdown => "Markdown",
            Self::Shell => "Shell",
            Self::Html => "HTML",
            Self::PlainText => "Plain Text",
            Self::Generic(g) => {
                let idx = g.0 as usize;
                if idx < crate::generic_lang::SPECS.len() {
                    crate::generic_lang::SPECS[idx].name
                } else {
                    "Plain Text"
                }
            }
        }
    }

    /// Default single-line comment prefix for `Ctrl+/` toggle-comment actions.
    pub const fn line_comment_prefix(self) -> Option<&'static str> {
        match self {
            Self::Rust | Self::Cpp | Self::JavaScript | Self::TypeScript => Some("//"),
            Self::Python | Self::Yaml | Self::Toml | Self::Shell => Some("#"),
            Self::XmlSdf | Self::Html | Self::Markdown | Self::Json | Self::PlainText => None,
            Self::Generic(g) => {
                let idx = g.0 as usize;
                if idx < crate::generic_lang::SPECS.len()
                    && !crate::generic_lang::SPECS[idx].line_comments.is_empty()
                {
                    Some(crate::generic_lang::SPECS[idx].line_comments[0])
                } else {
                    None
                }
            }
        }
    }

    /// Default block comment delimiters for `Ctrl+Shift+A` / `Shift+Alt+A` toggle-block-comment.
    pub const fn block_comment_delimiters(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Rust | Self::Cpp | Self::JavaScript | Self::TypeScript => Some(("/*", "*/")),
            Self::XmlSdf | Self::Html | Self::Markdown => Some(("<!--", "-->")),
            Self::Python | Self::Yaml | Self::Toml | Self::Shell | Self::Json | Self::PlainText => {
                None
            }
            Self::Generic(g) => {
                let idx = g.0 as usize;
                if idx < crate::generic_lang::SPECS.len() {
                    crate::generic_lang::SPECS[idx].block_comment
                } else {
                    None
                }
            }
        }
    }

    /// Whether this language uses a native Tree-Sitter grammar by default.
    pub const fn has_builtin_tree_sitter(self) -> bool {
        matches!(
            self,
            Self::Rust | Self::JavaScript | Self::Cpp | Self::Python
        )
    }

    /// File extensions associated with this built-in language.
    pub const fn file_extensions(self) -> &'static [&'static str] {
        match self {
            Self::Rust => &["rs"],
            Self::Python => &["py", "pyi", "pyw"],
            Self::Json => &["json", "jsonc", "geojson"],
            Self::Yaml => &["yml", "yaml"],
            Self::Toml => &["toml"],
            Self::XmlSdf => &["xml", "sdf", "urdf", "xacro", "world", "launch", "svg"],
            Self::Cpp => &["cpp", "cc", "cxx", "hpp", "h", "hh", "hxx", "c++", "ino"],
            Self::JavaScript => &["js", "mjs", "cjs", "jsx"],
            Self::TypeScript => &["ts", "mts", "cts", "tsx"],
            Self::Markdown => &["md", "markdown", "mdx"],
            Self::Shell => &["sh", "bash", "zsh", "ksh"],
            Self::Html => &["html", "htm"],
            Self::PlainText => &["txt"],
            Self::Generic(g) => {
                let idx = g.0 as usize;
                if idx < crate::generic_lang::SPECS.len() {
                    crate::generic_lang::SPECS[idx].exts
                } else {
                    &[]
                }
            }
        }
    }

    /// Converts this legacy enum variant into an open [`crate::language::LanguageId`].
    pub fn to_language_id(self) -> crate::language::LanguageId {
        let id = match self {
            Self::Rust => "rust",
            Self::Python => "python",
            Self::Json => "json",
            Self::Yaml => "yaml",
            Self::Toml => "toml",
            Self::XmlSdf => "xml",
            Self::Cpp => "cpp",
            Self::JavaScript => "javascript",
            Self::TypeScript => "typescript",
            Self::Markdown => "markdown",
            Self::Shell => "shell",
            Self::Html => "html",
            Self::PlainText => "plaintext",
            Self::Generic(g) => g.spec().id,
        };
        crate::language::LanguageId::new(id)
    }

    /// Converts this legacy enum variant into a [`crate::language::LanguageConfig`].
    pub fn to_language_config(self) -> crate::language::LanguageConfig {
        let mut cfg = crate::language::LanguageConfig::plaintext();
        cfg.id = self.to_language_id();
        cfg.display_name = self.display_name().to_string();
        cfg.extensions = self
            .file_extensions()
            .iter()
            .map(|ext| (*ext).to_string())
            .collect();
        cfg.filenames = match self {
            Self::Toml => vec!["Cargo.toml".to_string(), "Cargo.lock".to_string()],
            Self::Shell => vec![
                ".bashrc".to_string(),
                ".zshrc".to_string(),
                ".profile".to_string(),
            ],
            Self::Generic(g) => g.spec().files.iter().map(|s| (*s).to_string()).collect(),
            _ => Vec::new(),
        };
        cfg.line_comment = self.line_comment_prefix().map(str::to_string);
        cfg.block_comment = self
            .block_comment_delimiters()
            .map(|(open, close)| (open.to_string(), close.to_string()));
        cfg
    }
}

/// Registers all built-in syntax languages (including Tree-Sitter Rust, C/C++, Python, and
/// JavaScript plus incremental multi-line lexers across 50+ languages) onto `registry`.
pub fn register_builtin_syntax_languages(registry: &crate::language::LanguageRegistry) {
    let base = [
        Language::Rust,
        Language::Cpp,
        Language::Python,
        Language::JavaScript,
        Language::TypeScript,
        Language::Json,
        Language::Yaml,
        Language::Toml,
        Language::XmlSdf,
        Language::Markdown,
        Language::Shell,
        Language::Html,
    ];
    for lang in base
        .into_iter()
        .chain(crate::generic_lang::GenericLang::all().map(Language::Generic))
    {
        registry.register_language(
            lang.to_language_config(),
            std::sync::Arc::new(move || Box::new(SyntaxHighlighter::with_language(lang))),
        );
    }
}

/// Persistent cross-line lexer state stored per line for O(delta) incremental re-tokenization.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum LineLexState {
    #[default]
    Normal,
    /// Inside `/* ... */` block comment (Rust, C/C++, JS/TS) with nesting depth for Rust.
    BlockComment { depth: u16, doc: bool },
    /// Inside `<!-- ... -->` XML/SDF/HTML/Markdown comment.
    XmlComment,
    /// Inside `<![CDATA[ ... ]]>` XML/SDF section.
    XmlCdata,
    /// Inside Python/TOML triple-quoted string (`"""` or `'''`).
    TripleString { quote: u8 },
    /// Inside Rust raw string `r###"..."###`.
    RustRawString { hashes: u8 },
    /// Inside Markdown fenced code block with optional embedded language.
    MarkdownFence {
        fence_char: u8,
        fence_len: u8,
        embedded: Language,
    },
    /// Inside Shell heredoc `<<EOF ... EOF`.
    ShellHeredoc { delimiter: String },
    /// Inside YAML block scalar (`|` or `>`) indented deeper than `base_indent`.
    YamlBlockScalar { base_indent: usize },
}
