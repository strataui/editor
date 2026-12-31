//! Real-time incremental syntax tokenization, Tree-Sitter `InputEdit` AST updates,
//! multi-line incremental grammar state machines for 10 languages, bracket pair matching,
//! structural code folding, and syntax diagnostic extraction.

mod folds;
mod highlighter;
mod keywords;
mod language;
mod lex_c_like;
mod lex_data;
mod lex_markup;
mod lex_script;
mod provider;
#[cfg(test)]
mod tests;
mod treesitter;

pub use crate::language::{FoldRange, SyntaxDiagnostic, SyntaxToken, TokenType};
pub use self::folds::compute_structural_diagnostics_for_text;
pub use self::highlighter::SyntaxHighlighter;
pub use self::language::{register_builtin_syntax_languages, Language, LineLexState};
