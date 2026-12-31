// SPDX-License-Identifier: Apache-2.0
//! next69 INTLIGHT69: retail level lights of EVERY streamed SR2 chunk (not only the tss01 prison).
//! New file, owner next69 (session 69). STILWATER_INTLIGHT69=0 = old (prison lights only).
//!
//! WHY: after the jailbreak the TeeNay interior (tss02 brawl) and the courthouse gameplay rendered almost black
//! (jobs cutscene10_8161/8162 shots b_30, c_34): sr2light62 only parsed sr2_intsrmisprison.chunk_pc, so every other
//! interior got the TOD ambient only and no lamps (the sun fill is shadowed indoors).
//! RETAIL (VERIFIED for the prison, light62.md): a chunk_pc carries its level-light table ([u32 n][u32 0] + n x 148 B
//! records + names + intensities); sr2light62::parse() finds it. This file parses each chunk when sr2_map installs it
//! (background thread, bytes already read) and keeps the lamps per chunk; sr2light62::frame picks the nearest
//! (it already does that for the prison lamps).
//! GUESSED: every lamp of a streamed chunk is live day and night (retail per-light TOD / interior flags not decoded).
use crate::sr2light62::Lamp62;
use std::collections::HashMap;
use std::sync::Mutex;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_INTLIGHT69").map_or(true, |v| v.trim() != "0")) // ON: verified job cutscene10_8167 (TeeNay sr2_chunk103_sc 14 lamps, courthouse sr2_intdtmiscourt 36 lamps; exterior unchanged)
}

/// chunk name -> its level lights (prison chunk skipped: sr2light62 has it)
pub(crate) static LAMPS69: Mutex<Option<HashMap<String, Vec<Lamp62>>>> = Mutex::new(None);

/// Hook (sr2_map install): a chunk was installed; `cpu` = its chunk_pc bytes.
pub(crate) fn chunk69(name: &str, cpu: Option<Vec<u8>>) {
    if !on() || !crate::sr2light62::on() { return; }
    let n = name.to_ascii_lowercase();
    if n.starts_with("sr2_intsrmisprison") && !n.contains("02") && !n.contains("riot") { return; }
    if LAMPS69.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|m| m.contains_key(&n)) { return; }
    let Some(d) = cpu else { return };
    std::thread::spawn(move || {
        let v = crate::sr2light62::parse(&d);
        if !v.is_empty() {
            log::info!("intlight69: {n}: {} level lights ({} spots, {} flicker) e.g. {:?}", v.len(), v.iter().filter(|l| l.spot).count(), v.iter().filter(|l| l.int.len() > 1).count(), v.iter().take(3).map(|l| (&l.name, l.pos)).collect::<Vec<_>>());
        }
        LAMPS69.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(n, v);
    });
}
