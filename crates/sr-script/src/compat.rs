// SPDX-License-Identifier: Apache-2.0
//! Lua 5.0 -> 5.1 source compatibility.
//!
//! The game's scripts are Lua 5.0 source. Lua 5.1 as vendored by mlua keeps
//! `LUA_COMPAT_VARARG` (implicit `arg` table in vararg functions, used by
//! ug_lib wrappers via `arg.n` / `arg[1]`), `LUA_COMPAT_MOD` (`math.mod`) and
//! `LUA_COMPAT_GFIND` (`string.gfind`); `table.getn` still exists in 5.1.
//! So no runtime shim is needed. Source rewrites live here.

use std::borrow::Cow;

/// Rewrite 5.0-only syntax. Currently the identity (no shipped script
/// needs a rewrite; see docs/sr-script.md for the compile results).
pub fn rewrite(src: &str) -> Cow<'_, str> {
    Cow::Borrowed(src)
}
