//! Built-in pure-Rust fallback IntelliSense providers for C++, C, Rust, TypeScript,
//! and JavaScript (complementing [`crate::python_fallback::PythonFallbackProvider`]).
//!
//! Provides sub-millisecond local symbol extraction (functions, methods, structs, classes,
//! interfaces, enums, parameters, variables), language keywords, stdlib builtins, hover docs,
//! callable signature help with active parameter tracking, and document symbols — working
//! 100% in-process with zero external binaries when no LSP server is connected.

mod catalog;
mod provider;
mod symbols;
mod toml;

pub use self::provider::{register_builtin_intellisense_providers, BuiltinLangProvider};
pub use self::toml::TomlFallbackProvider;
