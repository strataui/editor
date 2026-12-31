//! Unit tests for multi-language syntax resolution and lexical token classification.

use super::*;

#[test]
fn resolves_filenames_and_extensions_for_new_languages() {
    assert_eq!(Language::from_extension("go").to_language_id().as_str(), "go");
    assert_eq!(Language::from_extension("css").to_language_id().as_str(), "css");
    assert_eq!(Language::from_extension("sql").to_language_id().as_str(), "sql");
    assert_eq!(Language::from_extension("lua").to_language_id().as_str(), "lua");
    assert_eq!(Language::from_extension("zig").to_language_id().as_str(), "zig");
    assert_eq!(Language::from_extension("diff").to_language_id().as_str(), "diff");
    assert_eq!(
        Language::from_filename("Dockerfile").to_language_id().as_str(),
        "dockerfile"
    );
    assert_eq!(
        Language::from_filename("Makefile").to_language_id().as_str(),
        "makefile"
    );
    assert_eq!(
        Language::from_filename("CMakeLists.txt").to_language_id().as_str(),
        "cmake"
    );
    assert_eq!(
        Language::from_filename(".env.production").to_language_id().as_str(),
        "dotenv"
    );

    let reg = crate::language::LanguageRegistry::new();
    register_builtin_syntax_languages(&reg);
    assert_eq!(reg.detect_language("main.go").as_str(), "go");
    assert_eq!(reg.detect_language("schema.sql").as_str(), "sql");
    assert_eq!(reg.detect_language("main.zig").as_str(), "zig");
    assert_eq!(reg.detect_language("Dockerfile").as_str(), "dockerfile");
}

#[test]
fn lexical_c_like_and_python_split_control_flow_and_keywords() {
    let rust_toks = SyntaxHighlighter::tokenize_line_lexical(
        "fn f() { if true { return } }",
        Language::Rust,
    );
    assert_eq!(
        rust_toks.iter().find(|t| t.text == "fn").unwrap().token_type,
        TokenType::Keyword
    );
    assert_eq!(
        rust_toks.iter().find(|t| t.text == "if").unwrap().token_type,
        TokenType::ControlFlow
    );
    assert_eq!(
        rust_toks
            .iter()
            .find(|t| t.text == "return")
            .unwrap()
            .token_type,
        TokenType::ControlFlow
    );

    let py_toks = SyntaxHighlighter::tokenize_line_lexical(
        "def g(x): if x: return x",
        Language::Python,
    );
    assert_eq!(
        py_toks.iter().find(|t| t.text == "def").unwrap().token_type,
        TokenType::Keyword
    );
    assert_eq!(
        py_toks.iter().find(|t| t.text == "if").unwrap().token_type,
        TokenType::ControlFlow
    );
    assert_eq!(
        py_toks
            .iter()
            .find(|t| t.text == "return")
            .unwrap()
            .token_type,
        TokenType::ControlFlow
    );
}
