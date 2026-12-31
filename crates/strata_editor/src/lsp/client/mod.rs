//! Non-blocking pure-`std` LSP client engine and [`LspLanguageAdapter`] bridge.
//!
//! All JSON-RPC I/O runs on dedicated background writer and reader threads using `std::sync::mpsc`
//! so the editor render loop stays locked at 144 FPS with zero main-thread stalls.

mod adapter;
mod io_loop;
mod requests;
mod types;

pub use self::adapter::LspLanguageAdapter;
pub use self::types::{
    LspClient, LspClientConfig, LspClientState, LspEvent, LspRequestKind, LspWakeupCallback,
};
