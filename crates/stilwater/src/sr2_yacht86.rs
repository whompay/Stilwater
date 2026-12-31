// SPDX-License-Identifier: Apache-2.0
//! yacht86f (session 86 round 7): tss01 boat ride - the player's yacht (HIGH_SEAS_VEHICLE tss01_$v000) can be destroyed,
//! its health shows in the retail HUD GSI meter, Carlos's 'boat taking damage' lines run, and the player stands combat ready.
//! STILWATER_YACHT86 (default ON, =0 old: yacht hp only logged by shoot86, natives stay stubs).
//!
//! RETAIL (VERIFIED, tss01.lua _engine_scratch/s55/sr2story55/x/tss01.lua):
//! - set_max_hit_points(HIGH_SEAS_VEHICLE, HIGH_SEAS_VEHICLE_HIT_POINTS 5000, true); on_vehicle_destroyed("tss01_failure_yacht",
//!   HIGH_SEAS_VEHICLE) -> mission_end_failure("tss01", "tss01_yacht_destroyed"); on_take_damage("tss01_enable_carlos_damage_line",
//!   HIGH_SEAS_VEHICLE) -> Tss01_carlos_damage_line_enabled; thread tss01_play_carlos_boat_lines plays CARLOS_TSSP1_DAMBOAT at most
//!   every 20-25 s (CARLOS_BOAT_DAMAGE_LINE_DELAY_MIN/MAX_S) when enabled in the last second.
//! - tss01_defend_boat: damage_indicator_on(0, HIGH_SEAS_VEHICLE, 0.0, "tss01_boat_health", get_max_hit_points(..), SYNC_ALL), then
//!   turn_vulnerable(HIGH_SEAS_VEHICLE) once the yacht is 50 m past waypoint 12; cleanup damage_indicator_off(0).
//! - tss01_keep_ar200_equipped: every 0.25 s character_set_combat_ready(player, true, 1.0) -> the player stands in the rifle READY
//!   stance (two hands) the whole ride (was a stub -> unready one-hand idle).
//! - hud_gsi.lua: data group sr2_local_player_gameplay_indicator_status rows ("configuration", state, config 1000 = mission, icon,
//!   title crc, title, level, visible, is_diversion, indicator_count) + ("meter", index, visible, label crc, label, pct, skin, flashing);
//!   HUD_GSI_METER = 5; skins: "Damage" yellow / "Health" red.
//! GUESSED: damage_indicator index 0 -> GSI meter index 5 and skin "Damage" (the C++ side is not in the scripts); meter flashes
//!   below 25 %; on_take_damage fired at most every 0.5 s (lua only sets a flag polled each second); the yacht takes damage from the
//!   moment the indicator is on (retail: a few seconds later at turn_vulnerable; logged when it comes); per hull hit damage =
//!   m16 Player_Damage 40 x vehicle_small_arms_resistance 0.5 x Normal Vehicle_Damage_Received_Mult 0.8 (VERIFIED values) x K
//!   (K GUESSED, sr2_shoot86 YACHT_K86: our gunners hit the hull far more often than retail AI, tuned so a passive run survives).
//! QA: STILWATER_YACHT86_QA_K=<mult> multiplies yacht damage (failure test).
use mlua::{MultiValue, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::OnceLock;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("STILWATER_YACHT86").map_or(true, |v| v.trim() != "0"); // yacht86f: default ON, =0 old
        log::info!("yacht86f: {}", if on { "on" } else { "off" });
        on
    })
}
/// yacht86f: camera part (=0 keeps cam79's always-fine-aim yacht camera).
pub(crate) fn cam_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_YACHT86_CAM").map_or(true, |v| v.trim() != "0"))
}
/// QA only: STILWATER_YACHT86_QA_FINE="a-b" = hold fine aim (as RMB) from a to b seconds after boarding (unset = never).
pub(crate) fn qa_fine(t: f32) -> bool {
    static R: OnceLock<Option<(f32, f32)>> = OnceLock::new();
    R.get_or_init(|| std::env::var("STILWATER_YACHT86_QA_FINE").ok().and_then(|v| { let (a, b) = v.split_once('-')?; Some((a.trim().parse().ok()?, b.trim().parse().ok()?)) }))
        .is_some_and(|(a, b)| t >= a && t < b)
}
/// QA only: STILWATER_YACHT86_QA_EYE="side,height" (m) = camera beside the player on the deck (unset = nothing).
pub(crate) fn qa_eye() -> Option<(f32, f32)> {
    static R: OnceLock<Option<(f32, f32)>> = OnceLock::new();
    *R.get_or_init(|| std::env::var("STILWATER_YACHT86_QA_EYE").ok().and_then(|v| { let (a, b) = v.split_once(',')?; Some((a.trim().parse().ok()?, b.trim().parse().ok()?)) }))
}
fn qa_k() -> f32 {
    static K: OnceLock<f32> = OnceLock::new();
    *K.get_or_init(|| std::env::var("STILWATER_YACHT86_QA_K").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.0))
}

const GSI: &str = "sr2_local_player_gameplay_indicator_status";
const GSI_METER: f64 = 5.0; // hud_gsi.lua HUD_GSI_METER
const GSI_CONFIG_MISSION: f64 = 1000.0; // hud_gsi.lua HUD_GSI_CONFIG_MISSION

#[derive(Clone, Debug)]
struct Ind { target: String, key: String, text: String, max: f32 }

#[derive(Default)]
struct St {
    max: HashMap<String, f32>,
    hp: HashMap<String, f32>,
    invuln: HashSet<String>,
    on_dmg: HashMap<String, String>,
    ind: Option<Ind>,
    /// vehicles damaged since the last on_take_damage fire
    hurt: HashSet<String>,
    fire_t: f32,
    log_t: f32,
    dead: HashSet<String>,
    hits: u32,
}
thread_local! {
    static ST: RefCell<St> = RefCell::new(St::default());
    /// HUD rows (config handle, meter handle), last sent (pct x1000, flashing), closed
    static HUD: RefCell<(Option<(u32, u32)>, (i32, bool), bool)> = const { RefCell::new((None, (-1, false), false)) };
}

fn arg_s(a: &MultiValue, i: usize) -> Option<String> { match a.get(i)? { Value::String(s) => Some(s.to_string_lossy().to_string()), _ => None } }
fn arg_n(a: &MultiValue, i: usize) -> Option<f64> { match a.get(i)? { Value::Number(n) => Some(*n), Value::Integer(n) => Some(*n as f64), _ => None } }
fn is_player(n: &str) -> bool { let l = n.to_ascii_lowercase(); l == "#player1#" || l == crate::sr2_combat::PLAYER }

/// Sr2Mission::start_at (after buddy86d natives86, before natives83): yacht hp / damage indicator / combat ready natives.
pub(crate) fn natives(h: &sr_script::ScriptHost, io: &Rc<RefCell<crate::sr2_mission::Io>>) -> mlua::Result<()> {
    ST.with(|s| *s.borrow_mut() = St::default());
    HUD.with(|h| { let mut h = h.borrow_mut(); h.1 = (-1, false); });
    if !on() { return Ok(()); }
    let g = h.lua().globals();
    let orig = |n: &str| match g.raw_get::<Value>(n) { Ok(Value::Function(f)) => Some(f), _ => None };
    let is_veh = |io: &Rc<RefCell<crate::sr2_mission::Io>>, n: &str| io.borrow().vehicles.contains_key(&n.to_ascii_lowercase());
    // vehicle hit points live here (sr2_combat only knows characters); characters go on to the old native
    { let o = orig("set_max_hit_points"); let io = io.clone(); h.register("set_max_hit_points", move |_, a| {
        if let (Some(n), Some(v)) = (arg_s(&a, 0), arg_n(&a, 1)) && is_veh(&io, &n) {
            let l = n.to_ascii_lowercase();
            ST.with(|s| { let mut s = s.borrow_mut(); s.max.insert(l.clone(), v as f32); s.hp.insert(l.clone(), v as f32); s.dead.remove(&l); });
            log::info!("yacht86f lua: set_max_hit_points({n}, {v}) (vehicle)");
        }
        match &o { Some(f) => f.call::<MultiValue>(a), None => Ok(MultiValue::new()) }
    })?; }
    { let o = orig("get_max_hit_points"); h.register("get_max_hit_points", move |_, a| {
        if let Some(n) = arg_s(&a, 0) && let Some(v) = ST.with(|s| s.borrow().max.get(&n.to_ascii_lowercase()).copied()) { return Ok(MultiValue::from_iter([Value::Number(v as f64)])); }
        match &o { Some(f) => f.call::<MultiValue>(a), None => Ok(MultiValue::from_iter([Value::Number(100.0)])) }
    })?; }
    for (n, inv) in [("turn_invulnerable", true), ("turn_vulnerable", false)] {
        let o = orig(n); let io = io.clone();
        h.register(n, move |_, a| {
            if let Some(v) = arg_s(&a, 0) && is_veh(&io, &v) {
                let l = v.to_ascii_lowercase();
                ST.with(|s| { let mut s = s.borrow_mut(); if inv { s.invuln.insert(l); } else { s.invuln.remove(&l); } });
                log::info!("yacht86f lua: {n}({v}) (vehicle)");
            }
            match &o { Some(f) => f.call::<MultiValue>(a), None => Ok(MultiValue::new()) }
        })?;
    }
    h.register("on_take_damage", move |_, a| {
        if let (Some(cb), Some(v)) = (arg_s(&a, 0), arg_s(&a, 1)) {
            ST.with(|s| { let mut s = s.borrow_mut(); if cb.is_empty() { s.on_dmg.remove(&v.to_ascii_lowercase()); } else { s.on_dmg.insert(v.to_ascii_lowercase(), cb.clone()); } });
            log::info!("yacht86f lua: on_take_damage({cb:?}, {v})");
        }
        Ok(MultiValue::new())
    })?;
    { let io = io.clone(); h.register("damage_indicator_on", move |lua, a| {
        let target = arg_s(&a, 1).unwrap_or_default();
        let key = arg_s(&a, 3).unwrap_or_default();
        let l = target.to_ascii_lowercase();
        let max_arg = arg_n(&a, 4).map(|v| v as f32);
        let max = ST.with(|s| s.borrow().max.get(&l).copied()).or(max_arg).filter(|m| *m > 0.0)
            .or_else(|| lua.globals().get::<f64>("HIGH_SEAS_VEHICLE_HIT_POINTS").ok().map(|v| v as f32)).unwrap_or(5000.0);
        let text = io.borrow().text(&key).unwrap_or_default();
        log::info!("yacht86f lua: damage_indicator_on({:?}, {target}, label {key:?} = {text:?}, max {max} (arg {max_arg:?}))", arg_n(&a, 0));
        ST.with(|s| { let mut s = s.borrow_mut(); s.hp.entry(l.clone()).or_insert(max); s.max.entry(l.clone()).or_insert(max); s.ind = Some(Ind { target: l, key, text, max }); });
        Ok(MultiValue::new())
    })?; }
    h.register("damage_indicator_off", move |_, a| {
        log::info!("yacht86f lua: damage_indicator_off({:?})", arg_n(&a, 0));
        ST.with(|s| s.borrow_mut().ind = None);
        Ok(MultiValue::new())
    })?;
    // retail character_set_combat_ready(who, on, secs): the player's held gun stays in the ready stance
    h.register("character_set_combat_ready", move |_, a| {
        if let Some(n) = arg_s(&a, 0) && is_player(&n) {
            let on = !matches!(a.get(1), Some(Value::Boolean(false)));
            crate::sr2_gun70::combat_ready86(if on { arg_n(&a, 2).unwrap_or(1.0) as f32 } else { 0.0 });
        }
        Ok(MultiValue::new())
    })?;
    log::info!("yacht86f: natives registered (vehicle hit points, on_take_damage, damage_indicator_on/off, character_set_combat_ready)");
    Ok(())
}

/// sr2_shoot86 hull hit on the player's vehicle `veh` (base damage before K): returns the vehicle hp after the hit if tracked.
pub(crate) fn hit(veh: &str, dmg: f32) -> Option<f32> {
    if !on() { return None; }
    let l = veh.to_ascii_lowercase();
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let tracked = s.ind.as_ref().is_some_and(|i| i.target == l);
        if !tracked || s.dead.contains(&l) { return s.hp.get(&l).copied(); }
        s.hits += 1;
        s.hurt.insert(l.clone());
        if s.invuln.contains(&l) { return s.hp.get(&l).copied(); }
        let max = s.max.get(&l).copied().unwrap_or(5000.0);
        let hp = s.hp.entry(l).or_insert(max);
        *hp = (*hp - dmg * qa_k()).max(0.0);
        Some(*hp)
    })
}

/// Sr2Mission::frame (after buddy86d frame86): on_take_damage callbacks + destroyed -> on_vehicle_destroyed (natives83 watcher).
pub(crate) fn frame(io: &mut crate::sr2_mission::Io, dt: f32) {
    if !on() { return; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        s.fire_t -= dt;
        if s.fire_t <= 0.0 && !s.hurt.is_empty() {
            s.fire_t = 0.5;
            let hurt: Vec<String> = s.hurt.drain().collect();
            for v in hurt {
                if let Some(cb) = s.on_dmg.get(&v) { io.fire.push((cb.clone(), vec![io.orig.get(&v).cloned().unwrap_or(v.clone())])); }
            }
        }
        let zero: Vec<String> = s.hp.iter().filter(|(v, hp)| **hp <= 0.0 && !s.dead.contains(*v)).map(|(v, _)| v.clone()).collect();
        for v in zero {
            s.dead.insert(v.clone());
            if let Some(x) = io.vehicles.get_mut(&v) { x.destroyed = true; x.moving = false; }
            log::info!("yacht86f: {v} DESTROYED (hp 0 after {} hull hits) -> on_vehicle_destroyed (retail tss01_failure_yacht)", s.hits);
            let p = io.vehicles.get(&v).map(|x| x.pos);
            if let Some(p) = p { crate::sr2_gun79::explode79(glam::Vec3::new(-p.x, p.y + 1.5, p.z), true); } // retail yacht explodes (look = gun79 boat explosion)
        }
        s.log_t += dt;
        if s.log_t > 5.0 {
            s.log_t = 0.0;
            if let Some(i) = s.ind.as_ref() { log::info!("yacht86f: {} hp {:.0}/{:.0} hull hits {} invuln {}", i.target, s.hp.get(&i.target).copied().unwrap_or(-1.0), i.max, s.hits, s.invuln.contains(&i.target)); }
        }
    });
}

/// sr2_hud59 Hud60::frame (after buddy86d hud86): retail GSI meter for damage_indicator_on.
pub(crate) fn hud(vint: &crate::sr2_vint::VintHost, mission: Option<&crate::sr2_mission::Sr2Mission>) {
    use crate::sr2_vint::DV;
    if !on() { return; }
    let live = mission.is_some_and(|m| m.io.borrow().ended.is_none()); // mission over (complete / failed) or gone -> meter closes
    let ind = if !live { None } else { ST.with(|s| { let s = s.borrow(); s.ind.clone().map(|i| { let hp = s.hp.get(&i.target).copied().unwrap_or(i.max); let p = (hp / i.max.max(1.0)).clamp(0.0, 1.0); (i, p) }) }) };
    HUD.with(|h| {
        let mut h = h.borrow_mut();
        let config = |state: f64| vec![DV::S("configuration".into()), DV::N(state), DV::N(GSI_CONFIG_MISSION), DV::S(String::new()), DV::N(0.0), DV::S(String::new()), DV::N(0.0), DV::B(true), DV::B(false), DV::N(1.0)];
        match ind {
            Some((i, pct)) => {
                let crc = crate::sr2_vint::vcrc(&i.key);
                if !i.text.is_empty() { vint.ui.borrow_mut().strings.entry(crc).or_insert_with(|| i.text.clone()); }
                let flash = pct < 0.25;
                let want = ((pct * 1000.0).round() as i32, flash);
                let meter = |p: f32| vec![DV::S("meter".into()), DV::N(GSI_METER), DV::B(true), DV::N(crc as f64), DV::S(i.text.clone()), DV::N(p as f64), DV::S("Damage".into()), DV::B(flash)];
                match h.0 {
                    None => {
                        let c = vint.group_insert(GSI, config(1.0));
                        let m = vint.group_insert(GSI, meter(pct));
                        h.0 = Some((c, m)); h.1 = want; h.2 = false;
                        log::info!("yacht86f hud: GSI meter on ({:?} {:?}) {:.0} %", i.key, i.text, pct * 100.0);
                    }
                    Some((c, m)) => {
                        if h.2 { vint.group_update(c, config(1.0)); h.2 = false; h.1 = (-1, false); log::info!("yacht86f hud: GSI meter on again"); }
                        if h.1 != want { vint.group_update(m, meter(pct)); if h.1.0 / 50 != want.0 / 50 { log::info!("yacht86f hud: meter {:.1} %{}", pct * 100.0, if flash { " flashing" } else { "" }); } h.1 = want; }
                    }
                }
            }
            None => {
                if let Some((c, _)) = h.0 && !h.2 { vint.group_update(c, config(3.0)); h.2 = true; log::info!("yacht86f hud: GSI meter off"); }
            }
        }
    });
}
