//! Built-in lightweight pure-Rust Python fallback intelligence provider.
//!
//! Provides zero-dependency Python completions (keywords, stdlib builtins, and local file
//! `def` / `async def` / `class` / variable / `import` symbols), hover documentation,
//! callable signature help (with active parameter tracking), and document outline symbols
//! even when no external Python LSP binary (`basedpyright`, `pyright`, `pylsp`) is installed.

mod builtins;
mod parser;
mod provider;

pub use self::provider::{register_python_fallback_provider, PythonFallbackProvider};
