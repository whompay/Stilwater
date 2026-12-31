// SPDX-License-Identifier: Apache-2.0
//! cpu146 ENVCACHE146: the plain `fn x_on() -> bool { std::env::var("STILWATER_X")... }` switch functions
//! (102 of them, names never changed with set_var at run time) keep their first answer in a OnceLock.
//! On Windows every std::env::var is a locked environment-block scan + UTF-16 conversion; some of
//! these ran per vertex (sr2_peds split_part uv1_45_on) or per entity per frame.
//! Default OFF since job 15152 (no measured win beyond noise); STILWATER_ENVCACHE146=1 = cache on.

/// Is the cache on (default no, =1 on)?
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ENVCACHE146").is_ok_and(|v| v.trim() == "1")) // 15152 ABBA: no win beyond noise -> default OFF
}
