// SPDX-License-Identifier: Apache-2.0
//! next83: shared SR2 mission natives that many retail story scripts call (registered from
//! Sr2Mission::start_at after every other natives block, so existing implementations win only
//! where this module does not register the name) + the offline coverage census test
//! (`cargo test next83_coverage`): every story mission started headless with the QA autopilot.
//! Switch STILWATER_NEXT83 (default ON, =0 = old: these natives stay logged stubs).

use crate::sr2_mission::Io;
use mlua::{MultiValue, Value};
use sr_script::ScriptHost;
use std::cell::RefCell;
use std::rc::Rc;

pub(crate) fn on83() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(on83_raw146); } on83_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn on83_raw146() -> bool { std::env::var("STILWATER_NEXT83").map_or(true, |v| v.trim() != "0") }

/// Names already registered by the engine before us (we never override them).
fn has(h: &ScriptHost, n: &str) -> bool { matches!(h.lua().globals().raw_get::<Value>(n), Ok(Value::Function(_))) }

fn arg_s(a: &MultiValue, i: usize) -> Option<String> { match a.get(i)? { Value::String(s) => Some(s.to_string_lossy().to_string()), _ => None } }
fn arg_n(a: &MultiValue, i: usize) -> Option<f64> { match a.get(i)? { Value::Number(n) => Some(*n), Value::Integer(n) => Some(*n as f64), Value::String(s) => s.to_string_lossy().trim().parse().ok(), _ => None } }
fn one(v: Value) -> mlua::Result<MultiValue> { Ok(MultiValue::from_iter([v])) }

/// Per-mission state of the natives below (a new one per Sr2Mission::start_at = per retry).
#[derive(Default)]
struct St83 {
    watching: bool,
    /// hud timers: index -> (ms left, callback, paused)
    timers: std::collections::BTreeMap<i64, (f64, String, bool)>,
    /// lowercase vehicle -> callback
    on_enter: std::collections::HashMap<String, String>,
    on_exit: std::collections::HashMap<String, String>,
    on_destroyed: std::collections::HashMap<String, String>,
    last_veh: Option<String>,
    destroyed_seen: std::collections::HashSet<String>,
    waypoint: Option<String>,
}

/// next83: Lua 5.0 `for k, v in some_table do` (implicit next) -> `for k, v in pairs(some_table) do` (Lua 5.1 raises
/// 'attempt to call a table value': retail rn10 / ss02 / ss05 / ss08 died on it). Only lines whose iterator expression has
/// no call and no comma are rewritten. Applied to SR2 mission sources (sr2_mission ScriptHost source fn).
pub(crate) fn compat83(src: Vec<u8>) -> Vec<u8> {
    if !on83() { return src; }
    let text: String = match std::str::from_utf8(&src) { Ok(s) => s.to_owned(), Err(_) => src.iter().map(|&c| c as char).collect() };
    let mut out = String::with_capacity(text.len() + 256);
    let mut n = 0;
    for line in text.split_inclusive('\n') {
        let t = line.trim_start();
        let rewritten = (|| {
            if !t.starts_with("for ") && !t.starts_with("for\t") { return None; }
            let i = line.find(" in ")?;
            let head = &line[..i];
            if head.contains('=') { return None; }
            let rest = &line[i + 4..];
            // iterator expression ends at the first ' do' that is followed by whitespace / end
            let mut j = None;
            for (k, _) in rest.match_indices("do") {
                let before = rest[..k].chars().last();
                let after = rest[k + 2..].chars().next();
                if before.is_some_and(|c| c.is_whitespace() || c == ')') && after.is_none_or(|c| !c.is_alphanumeric() && c != '_') { j = Some(k); break; }
            }
            let j = j?;
            let expr = rest[..j].trim();
            if expr.is_empty() || expr.contains('(') || expr.contains(',') { return None; }
            Some(format!("{head} in pairs({expr}) {}", &rest[j..]))
        })();
        match rewritten { Some(r) => { n += 1; out.push_str(&r); } None => out.push_str(line) }
    }
    if n > 0 { log::info!("next83 compat83: {n} Lua 5.0 table for-loops -> pairs()"); }
    out.into_bytes()
}

pub(crate) fn natives83(h: &ScriptHost, io: &Rc<RefCell<Io>>) -> mlua::Result<()> {
    if !on83() { return Ok(()); }
    let st = Rc::new(RefCell::new(St83::default()));
    let mut added: Vec<&str> = Vec::new();
    macro_rules! reg { ($n:expr, $f:expr) => { if !has(h, $n) { h.register($n, $f)?; added.push($n); } } }
    // the watcher thread: polls timers + vehicle events once per frame (started by the first native that needs it)
    h.lua().load("function next83_watch() while true do next83_poll() thread_yield() end end").set_name("=next83_watch").exec()?;
    let start_watch = { let st = st.clone(); move |lua: &mlua::Lua| -> mlua::Result<()> {
        if st.borrow().watching { return Ok(()); }
        st.borrow_mut().watching = true;
        let f: mlua::Function = lua.globals().get("thread_new_do")?;
        f.call::<()>(("next83_watch", lua.create_table()?))
    } };
    let start_watch = Rc::new(start_watch);
    { let st = st.clone(); let io = io.clone(); h.register("next83_poll", move |_, _| {
        let mut st = st.borrow_mut();
        let mut s = io.borrow_mut();
        let dt_ms = s.frame_time * 1000.0;
        let mut fire = Vec::new();
        for (i, t) in st.timers.iter_mut() { if !t.2 && t.0 > 0.0 { t.0 -= dt_ms; if t.0 <= 0.0 { t.0 = 0.0; log::info!("next83: hud timer {i} expired -> {:?}", t.1); if !t.1.is_empty() { fire.push((t.1.clone(), vec![])); } } } }
        let now = s.player_veh.clone().map(|v| v.to_ascii_lowercase());
        if now != st.last_veh {
            if let Some(v) = &st.last_veh && let Some(cb) = st.on_exit.get(v).filter(|c| !c.is_empty()) { fire.push((cb.clone(), vec!["#PLAYER1#".to_string(), s.orig.get(v).cloned().unwrap_or_else(|| v.clone())])); }
            if let Some(v) = &now && let Some(cb) = st.on_enter.get(v).filter(|c| !c.is_empty()) { fire.push((cb.clone(), vec!["#PLAYER1#".to_string(), s.orig.get(v).cloned().unwrap_or_else(|| v.clone())])); }
            st.last_veh = now;
        }
        let dead: Vec<String> = s.vehicles.iter().filter(|(n, v)| v.destroyed && !st.destroyed_seen.contains(*n)).map(|(n, _)| n.clone()).collect();
        for n in dead {
            st.destroyed_seen.insert(n.clone());
            if let Some(cb) = st.on_destroyed.get(&n).filter(|c| !c.is_empty()) { log::info!("next83: vehicle {n} destroyed -> {cb}"); fire.push((cb.clone(), vec![s.orig.get(&n).cloned().unwrap_or(n.clone())])); }
        }
        s.fire.extend(fire);
        Ok(MultiValue::new())
    })?; }
    // ---- notoriety as a fraction (bh04 / bh10 / ss04 / ss06 compare it with numbers: nil crashed those threads)
    reg!("notoriety_get_decimal", move |lua: &mlua::Lua, a: MultiValue| {
        let v = match lua.globals().raw_get::<Value>("notoriety_get")? { Value::Function(f) => f.call::<Value>(a).unwrap_or(Value::Nil), _ => Value::Nil };
        let n = match v { Value::Integer(i) => i as f64, Value::Number(n) => n, _ => 0.0 };
        one(Value::Number(n))
    });
    // ---- party order (bh02 / rn01 / rn05: 'if idx > 0 then swap' crashed on nil). 0-based, -1 = not a follower (GUESSED).
    { let io = io.clone(); reg!("party_get_follower_index", move |_, a: MultiValue| {
        let s = io.borrow();
        let mut f: Vec<&String> = s.actors.iter().filter(|(_, x)| x.follow && !x.dead && !x.removed).map(|(n, _)| n).collect();
        f.sort();
        let want = arg_s(&a, 0).unwrap_or_default().to_ascii_lowercase();
        one(Value::Integer(f.iter().position(|n| **n == want).map_or(-1, |i| i as i64)))
    }); }
    reg!("party_swap_follower_indices", |_, _| Ok(MultiValue::new()));
    // ---- hud timers (retail hud_timer_set(index, ms, callback) / get_remainder / stop / pause / hide)
    { let st = st.clone(); let sw = start_watch.clone(); reg!("hud_timer_set", move |lua: &mlua::Lua, a: MultiValue| {
        let i = arg_n(&a, 0).unwrap_or(0.0) as i64;
        let ms = arg_n(&a, 1).unwrap_or(0.0);
        let cb = arg_s(&a, 2).unwrap_or_default();
        log::info!("next83: hud_timer_set({i}, {ms} ms, {cb:?})");
        st.borrow_mut().timers.insert(i, (ms, cb, false));
        sw(lua)?;
        Ok(MultiValue::new())
    }); }
    { let st = st.clone(); reg!("hud_timer_get_remainder", move |_, a: MultiValue| { let i = arg_n(&a, 0).unwrap_or(0.0) as i64; one(Value::Number(st.borrow().timers.get(&i).map_or(0.0, |t| t.0.max(0.0)))) }); }
    { let st = st.clone(); reg!("hud_timer_stop", move |_, a: MultiValue| { let i = arg_n(&a, 0).unwrap_or(0.0) as i64; st.borrow_mut().timers.remove(&i); Ok(MultiValue::new()) }); }
    { let st = st.clone(); reg!("hud_timer_pause", move |_, a: MultiValue| { let i = arg_n(&a, 0).unwrap_or(0.0) as i64; let p = !matches!(a.get(1), Some(Value::Boolean(false))); if let Some(t) = st.borrow_mut().timers.get_mut(&i) { t.2 = p; } Ok(MultiValue::new()) }); }
    // ---- vehicle callbacks (player enters / exits a mission vehicle, a mission vehicle is destroyed); "" unregisters
    for (n, k) in [("on_vehicle_enter", 0), ("on_vehicle_exit", 1), ("on_vehicle_destroyed", 2)] {
        let st = st.clone(); let sw = start_watch.clone();
        reg!(n, move |lua: &mlua::Lua, a: MultiValue| {
            let (Some(cb), Some(v)) = (arg_s(&a, 0), arg_s(&a, 1)) else { return Ok(MultiValue::new()) };
            { let mut st = st.borrow_mut(); let m = match k { 0 => &mut st.on_enter, 1 => &mut st.on_exit, _ => &mut st.on_destroyed }; m.insert(v.to_ascii_lowercase(), cb); }
            sw(lua)?;
            Ok(MultiValue::new())
        });
    }
    // ---- objectives / paths / simple queries
    { let io = io.clone(); reg!("objective_text_clear", move |_, _| { io.borrow_mut().objective = None; Ok(MultiValue::new()) }); }
    { let io = io.clone(); reg!("path_name_is_path", move |_, a: MultiValue| { let s = io.borrow(); one(Value::Boolean(arg_s(&a, 0).is_some_and(|p| s.paths.contains_key(&p.to_ascii_lowercase())))) }); }
    for n in ["character_is_ragdolled", "character_is_on_fire", "character_has_specific_human_shield", "mesh_mover_wielding", "vehicle_in_air"] { reg!(n, |_, _| one(Value::Boolean(false))); }
    reg!("character_is_combat_ready", |_, _| one(Value::Boolean(true)));
    // ---- character_kill: same path as a scripted death (on_death callback, kill marker removed)
    { let io = io.clone(); reg!("character_kill", move |_, a: MultiValue| {
        let Some(name) = arg_s(&a, 0) else { return Ok(MultiValue::new()) };
        let l = name.to_ascii_lowercase();
        if crate::sr2_combat::exists(&l) { crate::sr2_combat::set_health(&l, 0.0); }
        let mut s = io.borrow_mut();
        let first = s.actors.get_mut(&l).is_some_and(|x| { let f = !x.dead; x.dead = true; x.goal = None; f });
        if first {
            s.markers.remove(&l);
            if let Some(cb) = s.on_death.get(&l).cloned().filter(|c| !c.is_empty()) { s.fire.push((cb, vec![name.clone()])); }
            log::info!("next83: character_kill({name})");
        }
        Ok(MultiValue::new())
    }); }
    // ---- teleport_vehicle(vehicle, nav)
    { let io = io.clone(); reg!("teleport_vehicle", move |_, a: MultiValue| {
        let (Some(v), Some(n)) = (arg_s(&a, 0), arg_s(&a, 1)) else { return Ok(MultiValue::new()) };
        let mut s = io.borrow_mut();
        if let Some(&(p, y)) = s.navs.get(&n.to_ascii_lowercase()) && let Some(x) = s.vehicles.get_mut(&v.to_ascii_lowercase()) { x.pos = p; x.yaw = y; x.path.clear(); x.moving = false; }
        Ok(MultiValue::new())
    }); }
    // ---- GPS waypoint: remembered (no minimap route yet)
    { let st = st.clone(); reg!("waypoint_add", move |_, a: MultiValue| { st.borrow_mut().waypoint = arg_s(&a, 0); Ok(MultiValue::new()) }); }
    { let st = st.clone(); reg!("waypoint_remove", move |_, _| { st.borrow_mut().waypoint = None; Ok(MultiValue::new()) }); }
    log::info!("next83: {} shared natives registered: {added:?}", added.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use mlua::Value;
    use std::collections::BTreeSet;

    fn c_globals(lua: &mlua::Lua) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for (k, v) in lua.globals().pairs::<Value, Value>().flatten() {
            if let (Value::String(k), Value::Function(f)) = (k, v) && format!("{:?}", f.info().what).contains('C') { out.insert(k.to_string_lossy().to_string()); }
        }
        out
    }

    /// next83: coverage census. Prints NEXT83 REG (engine-registered C natives per mission, minus Lua std), NEXT83 BARE
    /// (sr-script core + defaults), then per mission a headless autopilot run: OBJ/HELP changes, SUM, STUB/CALL counts, ERR.
    #[test]
    fn next83_coverage() {
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Warn).try_init();
        let std_set = c_globals(&mlua::Lua::new());
        let bare = sr_script::ScriptHost::new(Box::new(|_| None)).unwrap();
        let bare_set: BTreeSet<String> = c_globals(bare.lua()).difference(&std_set).cloned().collect();
        println!("NEXT83 BARE {}", bare_set.iter().cloned().collect::<Vec<_>>().join(" "));
        let def = "tss01 tss02 tss03 tss04 bh01 bh02 bh03 bh04 bh05 bh06 bh07 bh08 bh09 bh10 bh11 rn01 rn02 rn03 rn04 rn05 rn06 rn07 rn08 rn09 rn10 rn11 ss01 ss02 ss03 ss04 ss05 ss06 ss07 ss08 ss09 ss10 ss11 sh_tss_caverns sh_bh_airport sh_bh_apartments sh_bh_chinatown sh_bh_docks sh_rn_museum_pier sh_rn_rec_center sh_rn_sciencemuseum sh_rn_stripclub sh_ss_crackhouse sh_ss_fishingdock sh_ss_student_union sh_ss_trailerpark sh_tss_ugmall ep01 ep02 ep03 ep04 em01 em02 cdl01 pcr01";
        let list = std::env::var("STILWATER_NEXT83_LIST").unwrap_or_else(|_| def.into());
        let secs: usize = std::env::var("STILWATER_NEXT83_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(180);
        for name in list.split_whitespace() {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let t0 = std::time::Instant::now();
                let mut m = match crate::sr2_mission::Sr2Mission::start(name) { Ok(m) => m, Err(e) => { println!("NEXT83 STARTFAIL {name} {e:#}"); return; } };
                let reg: BTreeSet<String> = c_globals(m.host83().lua()).difference(&std_set).cloned().collect();
                println!("NEXT83 REG {name} {}", reg.iter().cloned().collect::<Vec<_>>().join(" "));
                m.io.borrow_mut().auto = true;
                let (mut objs, mut helps, mut last_obj, mut last_help, mut ended, mut t_end) = (0, 0, None::<String>, None::<String>, None, secs as f32);
                let mut cutscenes = Vec::new();
                for i in 0..(30 * secs) {
                    m.tick(1.0 / 30.0);
                    let t = i as f32 / 30.0;
                    let mut io = m.io.borrow_mut();
                    if let Some(c) = io.cutscene.take() { cutscenes.push(c); io.cutscene_running = false; }
                    if let Some((p, _)) = io.teleport.take() { io.player = p; }
                    let hh = io.help.as_ref().map(|h| h.0.clone());
                    if hh.is_some() && hh != last_help { helps += 1; println!("NEXT83 HELP {name} t {t:.1} {:?}", hh.as_deref().unwrap_or("")); }
                    last_help = hh;
                    if io.objective.is_some() && io.objective != last_obj { objs += 1; println!("NEXT83 OBJ {name} t {t:.1} {:?}", io.objective.as_deref().unwrap_or("")); }
                    last_obj = io.objective.clone();
                    if let Some(e) = io.ended { ended = Some(e); t_end = t; break; }
                }
                let calls = m.host83().call_counts();
                let st = m.stubbed();
                let errs = m.errors();
                println!("NEXT83 SUM {name} ended {ended:?} t {t_end:.1} objectives {objs} helps {helps} cutscenes {cutscenes:?} errors {} stubbed {} threads {:?} wall {:.1}s", errs.len(), st.len(), m.host83().live_threads(), t0.elapsed().as_secs_f32());
                for (n, c) in &calls { println!("NEXT83 CALL {name} {n} {c} {}", if st.contains(n) { "stub" } else { "reg" }); }
                for e in errs.iter().take(8) { println!("NEXT83 ERR {name} {}", e.replace('\n', " | ")); }
            }));
            if r.is_err() { println!("NEXT83 PANIC {name}"); }
        }
    }
}
