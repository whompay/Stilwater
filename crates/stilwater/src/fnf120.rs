// SPDX-License-Identifier: Apache-2.0
//! play120 #86: retail Forgive and Forget ("drive through confessionals").
//!
//! - **Where** (VERIFIED): every `.cts` `$Trigger` with `$Trigger action: "forgive and forget"` (saintsrow.cts:741
//!   `saintsrow_$sr_faf_000`, a 4.6 x 4.1 x 16.3 m box). triggers.xtbl gives the action no UseMessage (no button):
//!   US_Strings HELP_TEXT_FORGIVE "Drive or walk into Forgive and Forget and all your Gang and Police Notoriety will be
//!   removed...for a small fee of course." -> entering the box (on foot or in a car) clears every faction.
//! - **Cost** (VERIFIED table, mapping GUESSED): confessionals.xtbl `Costs` rows 1..5 = Gang 100..500 / Police 100..500;
//!   row N is read as notoriety level N, the fee = sum over the factions with notoriety.
//! - **Free one** (VERIFIED script): tss01a.lua:262 `confessionals_allow_free_one(true)` -> the next forgiveness is free
//!   (MSN_TSS01A_FORGIVE_DONE), tss01a.lua:271 sets it false once vice_kings notoriety is 0.
//! - Messages: CONFESSIONAL_FORMAT_DONE "You are forgiven.  Cost: %s", CONFESS_INSUFFICIENT_TEXT (VERIFIED strings).
//! - The cts marks the trigger `+Disabled`; retail store triggers are switched on by the exe, so all are live here (GUESSED).
//! Why: tss01a waits for notoriety_get("vice_kings") == 0 after 'Go to Forgive and Forget'; with no confessional the
//! only way on was ~80 s without any new gang event (s120 USER could not finish the mission, row #86).
//! STILWATER_FNF120=0 = old (no Forgive and Forget).

use crate::combat::Combat;
use crate::player::Player;
use crate::shops::Shops;
use glam::Vec3;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

static FREE_ONE: AtomicBool = AtomicBool::new(false);
static INSIDE: AtomicBool = AtomicBool::new(false);
static FORGIVEN: AtomicU32 = AtomicU32::new(0);

/// Times forgiveness was bought (QA bot capture).
pub fn forgiven_count() -> u32 {
    FORGIVEN.load(Ordering::Relaxed)
}

pub fn on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(on_raw146); } on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn on_raw146() -> bool {
    std::env::var("STILWATER_FNF120").map_or(true, |v| v.trim() != "0")
}

pub fn is_fnf(action: &str) -> bool {
    action.trim().eq_ignore_ascii_case("forgive and forget")
}

/// Retail `confessionals_allow_free_one(bool)`.
pub fn set_free_one(free: bool) {
    log::info!("fnf120: confessionals_allow_free_one({free})");
    FREE_ONE.store(free, Ordering::Relaxed);
}

/// Fee for the current notoriety (confessionals.xtbl Costs row = level, GUESSED mapping).
pub fn fee(costs: &[(i64, i64)], combat: &Combat) -> i64 {
    sr_gameplay::Faction::ALL.into_iter().map(|f| {
        let lvl = combat.ctl.notoriety.get_level(f) as usize;
        if lvl == 0 { return 0; }
        let row = costs.get(lvl - 1).or(costs.last()).copied().unwrap_or((100 * lvl as i64, 100 * lvl as i64));
        if f == sr_gameplay::Faction::Police { row.1 } else { row.0 }
    }).sum()
}

fn any_notoriety(combat: &Combat) -> bool {
    sr_gameplay::Faction::ALL.into_iter().any(|f| combat.ctl.notoriety.get_level(f) > 0 || combat.ctl.notoriety.get_points(f) > 0.0)
}

/// Nearest Forgive and Forget (centre), for the QA bot.
pub fn nearest(shops: &Shops, from: Vec3) -> Option<Vec3> {
    shops.cat.fnf120.iter().map(|s| s.centre).min_by(|a, b| (*a - from).length().total_cmp(&(*b - from).length()))
}

/// Per frame: entering a Forgive and Forget box (on foot or driving) buys forgiveness once per entry.
pub fn update(shops: &mut Shops, player: &Player, combat: &mut Combat) {
    if !on() || !player.active || shops.cat.fnf120.is_empty() {
        return;
    }
    let p = player.position();
    let site = shops.cat.fnf120.iter().find(|s| shops.cat.defs.trigger_contains(&s.trigger, p)).map(|s| s.trigger.name.clone());
    let was = INSIDE.swap(site.is_some(), Ordering::Relaxed);
    let Some(name) = site else { return };
    if was || !any_notoriety(combat) {
        return;
    }
    let now = combat.ctl.now;
    let levels: Vec<String> = sr_gameplay::Faction::ALL.into_iter().filter(|f| combat.ctl.notoriety.get_level(*f) > 0)
        .map(|f| format!("{} {}", f.script_name(), combat.ctl.notoriety.get_level(f))).collect();
    let free = FREE_ONE.swap(false, Ordering::Relaxed);
    let cost = if free { 0 } else { fee(&shops.cat.fnf120_costs, combat) };
    if cost > combat.ctl.wallet.cash {
        let t = shops.cat.strings.get("CONFESS_INSUFFICIENT_TEXT").unwrap_or("You don't have enough money to buy forgiveness!  You need %s.").replace("%s", &format!("${cost}"));
        log::info!("fnf120: {name} (in car {}): {levels:?} fee ${cost} > cash ${} -> refused", player.in_vehicle(), combat.ctl.wallet.cash);
        shops.say(t);
        return;
    }
    combat.ctl.wallet.remove(cost);
    for f in sr_gameplay::Faction::ALL {
        // NotorietyMin from mission scripts is a one-shot raise here (mission21), so reset goes to 0.
        combat.ctl.notoriety.set_min(f, 0.0, now);
        combat.ctl.notoriety.reset(f, now);
    }
    let t = if free {
        shops.cat.strings.get("MSN_TSS01A_FORGIVE_DONE").unwrap_or("You've received free forgiveness, next time you'll have to pay").to_owned()
    } else {
        shops.cat.strings.get("CONFESSIONAL_FORMAT_DONE").unwrap_or("You are forgiven.  Cost: %s").replace("%s", &format!("${cost}"))
    };
    log::info!("fnf120: {name} (in car {}): forgiven {levels:?} free {free} fee ${cost} -> cash ${}", player.in_vehicle(), combat.ctl.wallet.cash);
    FORGIVEN.fetch_add(1, Ordering::Relaxed);
    shops.say(t);
}
