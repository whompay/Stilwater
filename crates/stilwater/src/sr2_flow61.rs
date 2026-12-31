// SPDX-License-Identifier: Apache-2.0
//! flow61: SR2 tss01 progression past 'Follow Carlos up to the roof' (natives the retail script blocks on after
//! the tutorial doors: actions, helicopters / boats / navmesh paths, vehicle exits, los) + the follow camera
//! inside the player's head fix (player hidden while the camera is inside his head).
//! STILWATER_FLOW61=0 = sr2mission58 behaviour.

use crate::sr2_mission::Io;
use glam::Vec3;
use mlua::{MultiValue, Value};
use sr_script::ScriptHost;
use std::cell::RefCell;
use std::rc::Rc;

/// flow61: STILWATER_FLOW61=0 off (default ON).
pub(crate) fn on61() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FLOW61").map_or(true, |v| v.trim() != "0"))
}

fn arg_str(a: &MultiValue, i: usize) -> Option<String> {
    match a.get(i)? { Value::String(s) => Some(s.to_string_lossy().to_string()), _ => None }
}
fn num(a: &MultiValue, i: usize) -> Option<f64> { match a.get(i)? { Value::Number(n) => Some(*n), Value::Integer(n) => Some(*n as f64), _ => None } }

/// flow61: targets of a ug_lib path call (count + table, or a single name) -> game positions ($Path = its navs).
fn targets(s: &Io, cnt: Option<f64>, t: Option<&Value>) -> Vec<Vec3> {
    let mut names = Vec::new();
    match t {
        Some(Value::Table(t)) => {
            let n = cnt.map_or_else(|| t.raw_len() as i64, |c| c.max(1.0) as i64);
            for i in 1..=n { if let Ok(Some(x)) = t.raw_get::<Option<String>>(i) { names.push(x); } }
        }
        Some(Value::String(x)) => names.push(x.to_string_lossy().to_string()),
        _ => {}
    }
    let mut pts = Vec::new();
    for x in names {
        let l = x.to_ascii_lowercase();
        if let Some(navs) = s.paths.get(&l) { pts.extend(navs.iter().filter_map(|v| s.navs.get(v).map(|p| p.0))); } else if let Some(p) = s.pos_of(&l) { pts.push(p); }
    }
    pts
}

/// flow61: start a cts vehicle along `pts` at `speed` m/s (helicopters fly the navs directly; GUESSED no AI driving).
fn drive(s: &mut Io, name: &str, pts: Vec<Vec3>, speed: Option<f64>, what: &str) -> bool {
    let Some(v) = s.vehicles.get_mut(&name.to_ascii_lowercase()) else { log::warn!("flow61 lua: {what} unknown vehicle {name}"); return false };
    log::info!("flow61 lua: {what} {name} {} nodes at {speed:?}", pts.len());
    v.moving = !pts.is_empty();
    v.path = pts;
    v.shown = true;
    if let Some(sp) = speed.filter(|x| *x > 0.0) { v.speed = sp as f32; } else if v.speed <= 0.0 { v.speed = 14.0; }
    v.moving
}

/// flow61: natives registered after natives58 (tss01 past the key door to mission_end_success).
pub(crate) fn natives61(h: &ScriptHost, io: &Rc<RefCell<Io>>) -> mlua::Result<()> {
    if !on61() { return Ok(()); }
    // ---- actions: ug_lib action_play_non_blocking loops `while not action_play_do(...)` (unregistered stub = nil = forever:
    // tss01_kick_open_door stalled here). The action starts at once; action_play_is_finished = true (natives58).
    h.register("action_play_do", move |_, a| {
        let (n, anim) = (arg_str(&a, 0).unwrap_or_default(), arg_str(&a, 1).unwrap_or_default());
        log::info!("flow61 lua: action_play {n} '{anim}'"); // TODO flow61: play the retail clip on the npc
        Ok(MultiValue::from_iter([Value::Boolean(true)]))
    })?;
    // ---- line of sight: ug_lib los_check retries while -1; 1 = visible (GUESSED: always visible)
    h.register("los_check_do", move |_, _| Ok(MultiValue::from_iter([Value::Integer(1)])))?;
    // ---- vehicles: helicopters / planes / navmesh / turret paths (ug_lib *_do then vehicle_pathfind_check_done == 0 while moving)
    let i = io.clone();
    h.register("helicopter_fly_to_do", move |_, a| {
        // (name, speed, direct, follow, continue_at_goal, num, targets)
        let Some(n) = arg_str(&a, 0) else { return Ok(MultiValue::from_iter([Value::Boolean(false)])) };
        let mut s = i.borrow_mut();
        let pts = targets(&s, num(&a, 5), a.get(6));
        let r = drive(&mut s, &n, pts, num(&a, 1), "helicopter_fly_to");
        Ok(MultiValue::from_iter([Value::Boolean(r)]))
    })?;
    let i = io.clone();
    h.register("airplane_fly_to_do", move |_, a| {
        let Some(n) = arg_str(&a, 0) else { return Ok(MultiValue::from_iter([Value::Boolean(false)])) };
        let mut s = i.borrow_mut();
        let pts = targets(&s, num(&a, 2), a.get(3));
        let r = drive(&mut s, &n, pts, num(&a, 1), "airplane_fly_to");
        Ok(MultiValue::from_iter([Value::Boolean(r)]))
    })?;
    let i = io.clone();
    h.register("vehicle_pathfind_navmesh_do", move |_, a| {
        // (name, force_path, stop_at_goal, suppress_errors, start_index, num, targets)
        let Some(n) = arg_str(&a, 0) else { return Ok(MultiValue::from_iter([Value::Boolean(false)])) };
        let mut s = i.borrow_mut();
        let mut pts = targets(&s, num(&a, 5), a.get(6));
        let st = num(&a, 4).unwrap_or(1.0).max(1.0) as usize - 1;
        if st < pts.len() { pts.drain(..st); }
        let r = drive(&mut s, &n, pts, None, "vehicle_pathfind_navmesh");
        Ok(MultiValue::from_iter([Value::Boolean(r)]))
    })?;
    let i = io.clone();
    h.register("vehicle_turret_base_to_do", move |_, a| {
        let Some(n) = arg_str(&a, 0) else { return Ok(MultiValue::from_iter([Value::Boolean(false)])) };
        let mut s = i.borrow_mut();
        let pts = targets(&s, num(&a, 2), a.get(3));
        let r = drive(&mut s, &n, pts, None, "vehicle_turret_base_to");
        Ok(MultiValue::from_iter([Value::Boolean(r)]))
    })?;
    let i = io.clone();
    h.register("vehicle_speed_override", move |_, a| {
        if let (Some(n), Some(sp)) = (arg_str(&a, 0), num(&a, 1)) && let Some(v) = i.borrow_mut().vehicles.get_mut(&n.to_ascii_lowercase()) && sp > 0.0 { v.speed = sp as f32; }
        Ok(MultiValue::new())
    })?;
    let i = io.clone();
    h.register("vehicle_speed_cancel", move |_, a| {
        // tss01_setup_carlos_entry overrides the boat to 0.05 m/s, tss01_goto_mainland cancels it -> cruise speed again
        if let Some(n) = arg_str(&a, 0) && let Some(v) = i.borrow_mut().vehicles.get_mut(&n.to_ascii_lowercase()) { v.speed = 0.0; }
        Ok(MultiValue::new())
    })?;
    let i = io.clone();
    h.register("vehicle_stop_do", move |_, a| {
        if let Some(n) = arg_str(&a, 0) && let Some(v) = i.borrow_mut().vehicles.get_mut(&n.to_ascii_lowercase()) { v.moving = false; v.path.clear(); }
        Ok(MultiValue::new())
    })?;
    let i = io.clone();
    h.register("get_vehicle_speed", move |_, a| {
        let s = i.borrow();
        let sp = arg_str(&a, 0).and_then(|n| s.vehicles.get(&n.to_ascii_lowercase())).map_or(0.0, |v| if v.moving { v.speed as f64 } else { 0.0 });
        Ok(MultiValue::from_iter([Value::Number(sp)]))
    })?;
    let i = io.clone();
    h.register("vehicle_exit_do", move |_, a| {
        let mut s = i.borrow_mut();
        let n = arg_str(&a, 0).unwrap_or_default().to_ascii_lowercase();
        let mut at = None;
        for v in s.vehicles.values_mut() { if v.riders.contains(&n) { v.riders.retain(|r| *r != n); at = Some(v.pos); } }
        if n.starts_with('#') { s.player_veh = None; if let Some(p) = at { s.teleport = Some((p + Vec3::new(2.0, 0.0, 0.0), 0.0)); } }
        else if let (Some(p), Some(x)) = (at, s.actors.get_mut(&n)) { x.pos = p + Vec3::new(1.5, 0.0, 0.0); }
        log::info!("flow61 lua: vehicle_exit {n} (was in a vehicle: {})", at.is_some());
        Ok(MultiValue::from_iter([Value::Boolean(at.is_some())]))
    })?;
    // ug_lib vehicle_enter loops `until vehicle_enter_check_done(name) ~= 0`; teleport variants call vehicle_enter_teleport_do
    let i = io.clone();
    h.register("vehicle_enter_teleport_do", move |_, a| {
        if let (Some(n), Some(v)) = (arg_str(&a, 0), arg_str(&a, 1)) { board61(&mut i.borrow_mut(), &n, &v); }
        Ok(MultiValue::from_iter([Value::Boolean(true)]))
    })?;
    let i = io.clone();
    h.register("vehicle_enter_group_teleport_do", move |_, a| {
        if let (Some(v), Some(Value::Table(t))) = (arg_str(&a, 0), a.get(1).or(a.get(2))) { let mut s = i.borrow_mut(); for n in t.clone().sequence_values::<String>().flatten() { board61(&mut s, &n, &v); } }
        Ok(MultiValue::from_iter([Value::Boolean(true)]))
    })?;
    Ok(())
}

/// flow61: same as natives58 board (who rides veh).
fn board61(s: &mut Io, who: &str, veh: &str) {
    let (w, v) = (who.to_ascii_lowercase(), veh.to_ascii_lowercase());
    for x in s.vehicles.values_mut() { x.riders.retain(|r| *r != w); }
    let Some(x) = s.vehicles.get_mut(&v) else { log::warn!("flow61 lua: enter unknown vehicle {veh}"); return };
    x.riders.push(w.clone());
    let p = x.pos;
    let show = { let x = x.clone(); s.show_on_board75(&x) }; // ride75 HIDE75
    if let Some(x) = s.vehicles.get_mut(&v) { if show { x.shown = true; } else { log::info!("ride75 HIDE75: {veh} stays hidden (group {}) - {who} boards", x.group); } }
    if w.starts_with('#') { s.player_veh = Some(v.clone()); s.player = p; } else if let Some(a) = s.actors.get_mut(&w) { a.pos = p; a.goal = None; }
    log::info!("flow61 lua: {who} enters (teleport) {veh}");
}

/// flow61 CAM61: the follow camera got pulled in by a wall / bed behind the player until it sits inside his head
/// (s60 c_sheet: giant inside-out face at the top of the screen). Hide the player model while the camera is inside
/// his head / upper body (GUESSED: retail SR2 fades the player out when the camera is that close).
pub(crate) fn hide_player61(cam: Vec3, feet: Vec3) -> bool {
    if !on61() || std::env::var("STILWATER_CAM61").is_ok_and(|v| v.trim() == "0") { return false; }
    // capsule from chest to head top, radius 0.45 m
    let a = feet + Vec3::Y * 1.1;
    let b = feet + Vec3::Y * 1.85;
    let ab = b - a;
    let t = ((cam - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0);
    (a + ab * t).distance(cam) < 0.45
}
