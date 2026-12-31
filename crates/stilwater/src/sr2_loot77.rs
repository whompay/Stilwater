// SPDX-License-Identifier: Apache-2.0
//! story77 (session 77): SR2 mission NPC weapon drops on death (STILWATER_LOOT77, default ON; =0 old = dead police drop nothing).
//! RETAIL DATA (VERIFIED retail tss01.cts / tss01.lua, offline copy _engine_scratch/s55/sr2story55/x):
//! - tss01.cts `$Human` records carry `+Item:` (held weapon) and `+Loot:` (dropped on death). The cafe guards tss01_$guard3 /
//!   $guard4 and the rooftop guards $wp06 / $rt02..04 hold a "nightstick" and have `+Loot: "glock"`: this glock is the player's
//!   FIRST FIREARM on both tss01 paths (lua: "The player(s) and Carlos should not have a weapon until this point...",
//!   on_weapon_pickup -> tutorial_start("combat_weapons")). Run-and-gun path: tss01_blazing_guns() attack(cafe guards).
//! - armed NPCs drop their weapon on death (combat71 DROP71). Before s77 dead police never dropped: sr2_police66 removes dead
//!   cops from its roster, so Weap67::hand found no held prop and returned before sr2_gun70::place71.
//! This module remembers each mission NPC's weapon prop while alive (held or holstered) so a dead one still drops it, and adds
//! the `+Loot` weapon as a second drop (key `<npc>#loot77`) that sr2_weap75 picks up like any dropped gun (WEAP75=1).
//! GUESSED: the loot leaves from the right hand like the held weapon (retail spawn point of loot unknown).
use std::cell::RefCell;
use std::collections::HashMap;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LOOT77").map_or(true, |v| v.trim() != "0"))
}

#[derive(Default)]
struct S {
    /// npc -> last weapon prop while alive (cs_pistol / cs_shotgun / cs_nightstick)
    prop: HashMap<String, &'static str>,
    /// mission -> (npc lowercase -> loot item lowercase); None while loading
    loot: HashMap<String, Option<HashMap<String, String>>>,
    rx: Vec<(String, std::sync::mpsc::Receiver<HashMap<String, String>>)>,
    logged: std::collections::HashSet<String>,
}
thread_local! { static ST: RefCell<S> = RefCell::new(S::default()); }

/// retail weapon name -> the cutscene prop mesh drawn for it (the props sr2_police66 Weap67 loads; others are not drawn yet).
pub(crate) fn prop_of(item: &str) -> Option<&'static str> {
    match item.to_ascii_lowercase().as_str() {
        "glock" => Some("cs_pistol"),
        "pump_action_shotgun" => Some("cs_shotgun"),
        "nightstick" => Some("cs_nightstick"),
        _ => None,
    }
}

fn load(mission: String) -> HashMap<String, String> {
    let mut m = HashMap::new();
    if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default()
        && let Some(d) = inst.read(&format!("{mission}.cts")) && let Ok(c) = sr_cutscene::parse(&d) {
        for ch in c.scene().characters {
            for dv in ch.extra.attributes.iter().chain(&ch.extra.fields) {
                if dv.key.trim_start_matches('+').trim().eq_ignore_ascii_case("loot") && let Some(t) = dv.value.as_text() {
                    m.insert(ch.name.to_ascii_lowercase(), t.trim().trim_matches('"').to_ascii_lowercase());
                }
            }
        }
    }
    log::info!("story77: LOOT77 {mission}.cts +Loot {} NPCs: {:?}", m.len(), m);
    m
}

/// Weap67::hand, every frame per mission NPC: `alive_prop` = its weapon prop regardless of combat state (None = unarmed),
/// `held` = the state-gated prop drawn in the hand (as before). Alive -> `held`; dead -> `held` or the remembered prop.
pub(crate) fn held77(name: &str, alive_prop: Option<&'static str>, held: Option<&'static str>, dead: bool) -> Option<&'static str> {
    if !on() { return held; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        if !dead {
            if let Some(p) = alive_prop.or(held) { s.prop.insert(name.to_string(), p); }
            return held;
        }
        let p = held.or_else(|| s.prop.get(name).copied());
        if p.is_some() && s.logged.insert(format!("{name}#held")) { log::info!("story77: LOOT77 dead {name} drops its weapon {p:?}"); }
        p
    })
}

/// Weap67::hand for a dead NPC: its `+Loot` prop (cs_pistol for "glock"), drawn + dropped under the key `key77(name)`.
pub(crate) fn loot77(name: &str) -> Option<&'static str> { loot_q(name, true) }
fn loot_q(name: &str, dead: bool) -> Option<&'static str> {
    if !on() { return None; }
    let mission = name.split_once("_$").map(|x| x.0.to_ascii_lowercase())?;
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let mut done = Vec::new();
        for (i, (m, rx)) in s.rx.iter().enumerate() { if let Ok(map) = rx.try_recv() { done.push((i, m.clone(), map)); } }
        for (i, m, map) in done.into_iter().rev() { s.rx.remove(i); s.loot.insert(m, Some(map)); }
        if !s.loot.contains_key(&mission) {
            s.loot.insert(mission.clone(), None);
            let (tx, rx) = std::sync::mpsc::channel();
            let m2 = mission.clone();
            let _ = std::thread::Builder::new().name("loot77".into()).spawn(move || { let _ = tx.send(load(m2)); });
            s.rx.push((mission.clone(), rx));
        }
        let item = s.loot.get(&mission)?.as_ref()?.get(&name.to_ascii_lowercase())?.clone();
        let p = prop_of(&item);
        if dead && s.logged.insert(format!("{name}#loot")) { log::info!("story77: LOOT77 dead {name} drops +Loot {item} -> {p:?}"); }
        p
    })
}

/// key of a loot drop in sr2_gun70's drop list.
pub(crate) fn key77(name: &str) -> String { format!("{name}#loot77") }

/// Weap67::begin: start the +Loot load of the current mission early (first NPC name seen).
pub(crate) fn warm77(name: &str) { let _ = loot_q(name, false); }
