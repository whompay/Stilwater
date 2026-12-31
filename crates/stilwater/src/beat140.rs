// SPDX-License-Identifier: Apache-2.0
//! play140 #199: retail melee pacing for fist fights against the player (tss01 initiation beatdown) and
//! retail inv_item_remove_all (tss01 takes the player's guns for the fight).
//!
//! VERIFIED retail values:
//! - gameplay_constants.xtbl Melee_attack / Melee_attack_speeds ("Melee attack speeds, based on the number of NPCs
//!   attacking the target"; "Minimum/Maximum time between attacks (in ms)"): 1 attacker 500-700, 2: 1000-1200, 3: 1300-1400.
//! - ai_rank_attribs.xtbl Rank 0 Melee Hit_to_attack_time 0.7-1.2 s.
//! - tss01.lua tss01_start: inv_item_get_all() + inv_item_remove_all(); tss01_cleanup: inv_item_add(saved weapons).
//! GUESSED: the delay counts from the end of the attack clip, 4+ attackers use the 3-attacker row, a hit on the player
//! does not restart a flinch that is already playing and the player has RECOVER s after a flinch in which a hit
//! deals damage but does not flinch / cancel the player's own move (stops chain stun by 2+ attackers).

use std::cell::{Cell, RefCell};

/// Switch STILWATER_BEAT140 (default ON, =0 old pacing).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BEAT140").map_or(true, |v| v.trim() != "0"))
}

/// Switch STILWATER_STRIP140 (default ON, =0 old: inv_item_remove_all was a no-op).
pub fn strip_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STRIP140").map_or(true, |v| v.trim() != "0"))
}

/// Retail delay between one NPC's melee attacks for `n` NPCs attacking the player (seconds, r in 0..1).
pub fn attack_delay(n: usize, r: f32) -> f32 {
    let (lo, hi) = match n { 0 | 1 => (0.5, 0.7), 2 => (1.0, 1.2), _ => (1.3, 1.4) };
    lo + (hi - lo) * r.clamp(0.0, 1.0)
}

/// Retail rank 0 Hit_to_attack_time (seconds, r in 0..1).
pub fn hit_to_attack(r: f32) -> f32 { 0.7 + 0.5 * r.clamp(0.0, 1.0) }

/// GUESSED: seconds after a flinch ends in which a hit does not flinch the player again.
pub const RECOVER: f32 = 0.6;
/// GUESSED: seconds of a flinch that always play before an attack press may cut it.
pub const FLINCH_MIN: f32 = 0.3;

thread_local! {
    /// Seconds left of the player's post-flinch recover window.
    pub static RECOVER_T: Cell<f32> = const { Cell::new(0.0) };
    /// Weapons taken by inv_item_remove_all (given back when the mission no longer holds them).
    pub static STASH: RefCell<Option<crate::combat::WeaponInventory>> = const { RefCell::new(None) };
}

/// Mission frame: take / give back the player's weapons (`want` = the running script stripped them).
pub fn strip_frame(want: bool, inv: &mut crate::combat::WeaponInventory) {
    if !strip_on() { return; }
    STASH.with(|st| {
        let mut st = st.borrow_mut();
        if want && st.is_none() {
            let saved = std::mem::take(inv);
            log::info!("strip140: inv_item_remove_all -> player weapons taken {:?}", saved.listing().iter().map(|w| w.1.clone()).collect::<Vec<_>>());
            *st = Some(saved);
        } else if want && inv.slots.iter().any(|s| s.is_some()) && let Some(saved) = st.as_mut() {
            // a weapon given / picked up while stripped (the start-up --give, a pickup) is kept for later, not usable now
            let got: Vec<String> = inv.listing().into_iter().map(|w| w.1).collect();
            for (i, s) in std::mem::take(inv).slots.into_iter().enumerate() {
                if saved.slots[i].is_none() { saved.slots[i] = s; }
            }
            if saved.selected.is_none() { saved.selected = (0..saved.slots.len()).find(|i| saved.slots[*i].is_some()); }
            log::info!("strip140: weapons {got:?} arrived while stripped -> kept for the mission end");
        } else if !want && let Some(saved) = st.take() {
            for (i, s) in saved.slots.into_iter().enumerate() {
                if inv.slots[i].is_none() { inv.slots[i] = s; }
            }
            if inv.selected.is_none() { inv.selected = saved.selected.filter(|i| inv.slots[*i].is_some()); }
            log::info!("strip140: player weapons given back {:?}", inv.listing().iter().map(|w| w.1.clone()).collect::<Vec<_>>());
        }
    });
}

/// QA state (STILWATER_BEAT140_QA=1, mission bot, tss01 only): (start t, last LMB, last shot, last log, landed at start, done).
#[derive(Clone, Copy, Default)]
pub struct Qa { pub t0: Option<f32>, pub press: f32, pub shot: f32, pub log: f32, pub landed0: u32, pub hits0: u32, pub done: bool }
thread_local! { pub static QA: Cell<Qa> = const { Cell::new(Qa { t0: None, press: 0.0, shot: 0.0, log: 0.0, landed0: 0, hits0: 0, done: false }) }; }
pub fn qa_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(qa_on_raw146); } qa_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn qa_on_raw146() -> bool { std::env::var("STILWATER_BEAT140_QA").is_ok_and(|v| v.trim() == "1") }

/// play140 #202 QA: the NPC a script vehicle_exit_do() was called for (name, bot time of the first look, last shot step).
static EXIT_QA: std::sync::Mutex<(Option<String>, Option<f32>, i32)> = std::sync::Mutex::new((None, None, -1));
pub fn exit_qa_start(name: &str) { if let Ok(mut q) = EXIT_QA.lock() && q.0.is_none() { q.0 = Some(name.to_ascii_lowercase()); } }
pub fn exit_qa(now: f32) -> Option<(String, f32)> { let mut q = EXIT_QA.lock().ok()?; let n = q.0.clone()?; let t0 = *q.1.get_or_insert(now); Some((n, t0)) }
/// true once per 0.3 s step
pub fn exit_qa_shot(e: f32) -> bool { let Ok(mut q) = EXIT_QA.lock() else { return false }; let k = (e / 0.3) as i32; if k != q.2 { q.2 = k; true } else { false } }

/// play140 #202 EXIT140 switch (default ON, STILWATER_EXIT140=0 = old pop-out).
pub fn exit_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_EXIT140").map_or(true, |v| v.trim() != "0"))
}
/// play140 #202: NPCs a script vehicle_exit_do() is waiting for (lower-case name, since). Retail ug_lib vehicle_exit polls
/// vehicle_exit_check_done until the get-out finished (tss01a_end: then delay(1) + mission_end_success + destroy_group Troy);
/// ours was an auto-stub 'done' -> Troy was destroyed 1 s into his exit clip.
static EXIT_PENDING: std::sync::Mutex<Vec<(String, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());
pub fn exit_pending_add(name: &str) { if let Ok(mut v) = EXIT_PENDING.lock() { let n = name.to_ascii_lowercase(); v.retain(|x| x.0 != n); v.push((n, std::time::Instant::now())); } }
/// still getting out (4 s safety cap, GUESSED > the ~2 s exit clips)
pub fn exit_pending(name: &str) -> bool { let n = name.to_ascii_lowercase(); EXIT_PENDING.lock().map(|mut v| { v.retain(|x| x.1.elapsed().as_secs_f32() < 4.0); v.iter().any(|x| x.0 == n) }).unwrap_or(false) }
/// car128: drop the names that no longer sit in / get out of a car (`riding` = lower-case names with a ride).
pub fn exit_pending_keep(riding: &[String]) { if let Ok(mut v) = EXIT_PENDING.lock() { let before = v.len(); v.retain(|x| x.1.elapsed().as_secs_f32() < 0.25 || riding.contains(&x.0)); if v.len() != before { log::info!("exit140: get-out finished (vehicle_exit_check_done -> true)"); } } }
