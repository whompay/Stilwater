// SPDX-License-Identifier: Apache-2.0
//! Lua script host: runs the original mission/district/cutscene scripts
//! against a native API.
//!
//! - [`analysis`]: lexer + static API extraction (natives called by scripts).
//! - [`compat`]: Lua 5.0 -> 5.1 source rewrites (none needed so far).
//! - [`host`]: [`ScriptHost`] — native registry, logging stubs, cooperative
//!   threads on coroutines, `tick(dt)` scheduler.

pub mod analysis;
pub mod compat;
pub mod defaults;
pub mod host;

pub use host::{LogEntry, ScriptHost, SourceFn};

/// Script bytes -> text. Shipped scripts are ASCII/Latin-1 with CRLF; invalid
/// UTF-8 bytes are mapped as Latin-1 so the lexer never fails.
pub fn decode_source(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_owned(),
        Err(_) => b.iter().map(|&c| c as char).collect(),
    }
}
