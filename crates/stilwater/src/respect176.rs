// SPDX-License-Identifier: Apache-2.0
//! act176 (#254): the retail respect price of story missions. OFF by default (STILWATER_RESPECT176=1 turns it on), so that nobody is
//! locked out of a mission in his save. VERIFIED (mission_global.lua): lc / vk / wr missions and tss02 are registered with
//! respect_cost MISSION_REQUIRED_PROPS = TSS_REQUIRED_PROPS = 2000 (one full bar), tss01 with 0; text HUD_TRIGGER_NEEDS_RESPECT.
//! GUESSED: the price is taken when the mission is completed (a failed try costs nothing); the last tss missions cost nothing.
use std::sync::atomic::{AtomicBool, Ordering};

static NEEDS: AtomicBool = AtomicBool::new(false);

pub fn lock_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::activity145::on() && std::env::var("STILWATER_RESPECT176").is_ok_and(|v| v.trim() == "1"))
}

/// Respect price of a mission; everything that is not a retail story mission is free.
pub fn cost(mission: &str) -> i32 {
    let m = mission.to_ascii_lowercase();
    let lane = ["lc", "vk", "wr"].iter().any(|p| m.strip_prefix(p).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit())));
    if lane || m == "tss02" { crate::activity145::RESPECT_BAR } else { 0 }
}

/// Start marker of `mission`: true = the bar is not full yet (the lock must be on). The HUD line is shown by act145_hud.
pub fn blocked(mission: &str) -> bool {
    let b = lock_on() && crate::activity145::progress().balance() < cost(mission);
    if b { NEEDS.store(true, Ordering::Relaxed); }
    b
}
pub fn take_needs() -> bool { NEEDS.swap(false, Ordering::Relaxed) }

/// A story mission was completed: take its price (never below zero).
pub fn pay(mission: &str) {
    if !lock_on() { return; }
    let mut p = crate::activity145::progress();
    let c = cost(mission).min(p.balance());
    if c <= 0 { return; }
    p.spent += c;
    log::info!("respect176: {mission} completed, {c} respect used, {} left", p.balance());
    crate::activity145::set_progress(p);
}

#[cfg(test)]
mod tests {
    #[test]
    fn respect176_costs() {
        for (m, c) in [("tss01", 0), ("tss01a", 0), ("tss02", 2000), ("lc01", 2000), ("VK03a", 2000), ("wr09", 2000), ("act145", 0), ("lcx", 0), ("cm144", 0)] { assert_eq!(super::cost(m), c, "{m}"); }
        assert!(!super::blocked("lc01") || super::lock_on());
    }
}
