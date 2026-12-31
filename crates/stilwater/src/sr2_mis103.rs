//! mis103 (session 103): retail SR2 GANG notoriety for the mission natives + HUD (STILWATER_MIS103, default ON, =0 old).
//!
//! Before: sr2_esc67 only knew the "police" team; notoriety_get("Brotherhood") was always 0, notoriety_set_min("brotherhood", 1)
//! (tss02_bump_notoriety, tss02.lua:700) did nothing -> tss02_notoriety_tutorial (tss02.lua:708) waited forever and the retail
//! 'notoriety_gang' tutorial never showed; the HUD gang meter (hud.lua Hud_noto_data.gangs) stayed empty.
//!
//! RETAIL (VERIFIED, SR2 PC common.vpp_pc extract _engine_scratch/s67/move67/files):
//! - teams.xtbl: Playas, Ultor, Police, Civilian, Neutral Gang, Brotherhood, Samedi, Ronin.
//! - notoriety_levels.xtbl: ONE table (no per-team rows): limits 0/75/300/700/1200/2500, first decay 15/8/8/8/8/0 s,
//!   decay 1/3/5/5/5/0 pts/s -> used for the gangs too (same values as esc67 police).
//! - notoriety.xtbl <Gang> rows: gang assault 90 (min 1, max 1), gang shooting 50 (1, 2), gang kill 75 (1, 5), carjacking 10 (1, 2),
//!   Delay 500 ms. character_presets <Team> (npc_tribal_male_soldier = Brotherhood).
//! - hud.lua Hud_noto_data: gangs group = brotherhood / ronin / samedi icons, police group = police / ultor; sr2_notoriety rows
//!   (team_name, noto_level, noto_icon), level = floor stars + fraction meter.
//! GUESSED: assault vs shooting = player unarmed vs holding a gun (our combat events carry no weapon); clamp shape copied from esc67;
//! gang notoriety only from mission (cts) characters (free-roam gang peds do not report hits through the mission loop);
//! cleared on mission start / success (retail <mission>_cleanup notoriety_reset).
use mlua::{MultiValue, Value};
use sr_script::ScriptHost;
use std::cell::RefCell;
use std::collections::HashMap;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let on = std::env::var("STILWATER_MIS103").map_or(true, |v| v.trim() != "0"); log::info!("mis103: gang notoriety {} (STILWATER_MIS103=0 off)", if on { "on" } else { "off" }); on })
}

/// retail notoriety_levels.xtbl (points to reach, first decay s, decay pts/s), levels 0..5 (shared by every team).
const LEVELS: [(f32, f32, f32); 6] = [(0.0, 15.0, 1.0), (75.0, 8.0, 3.0), (300.0, 8.0, 5.0), (700.0, 8.0, 5.0), (1200.0, 8.0, 5.0), (2500.0, 0.0, 0.0)];
/// retail notoriety.xtbl <Gang> rows: (event, points, min level, max level).
const EVENTS: [(&str, f32, i32, i32); 4] = [("gang assault", 90.0, 1, 1), ("gang shooting", 50.0, 1, 2), ("gang kill", 75.0, 1, 5), ("carjacking", 10.0, 1, 2)];
/// teams this module owns (lower case); "police" stays with sr2_esc67.
pub(crate) const TEAMS: [&str; 4] = ["brotherhood", "ronin", "samedi", "ultor"];

#[derive(Clone, Copy)]
struct Noto { pts: f32, min: i32, max: i32, since: f32 }
impl Default for Noto { fn default() -> Self { Self { pts: 0.0, min: 0, max: 5, since: 0.0 } } }
impl Noto {
    fn level(&self) -> usize { (0..6).rev().find(|&l| self.pts >= LEVELS[l].0).unwrap_or(0) }
    fn level_f(&self) -> f32 {
        let l = self.level();
        if l >= 5 { return 5.0; }
        l as f32 + ((self.pts - LEVELS[l].0) / (LEVELS[l + 1].0 - LEVELS[l].0)).clamp(0.0, 0.999)
    }
    fn clamp(&mut self) {
        let lo = LEVELS[self.min.clamp(0, 5) as usize].0;
        let m = self.max.clamp(0, 5) as usize;
        let hi = if m == 0 { 0.0 } else if m >= 5 { LEVELS[5].0 } else { LEVELS[m + 1].0 - 0.5 };
        self.pts = self.pts.clamp(lo.min(hi), hi.max(lo));
    }
    fn add(&mut self, team: &str, ev: &str) {
        if crate::app::trainer184::never_wanted2() { return; } // trainer184
        let Some(&(_, p, mn, mx)) = EVENTS.iter().find(|e| e.0 == ev) else { return };
        let before = self.level_f();
        let cap = if mx >= mn && mx < 5 { LEVELS[(mx + 1) as usize].0 - 0.5 } else { f32::INFINITY };
        if self.pts < cap { self.pts = (self.pts + p).min(cap); }
        self.pts = self.pts.max(LEVELS[mn.clamp(0, 5) as usize].0);
        self.clamp();
        self.since = 0.0;
        log::info!("mis103 noto: {team} event '{ev}' +{p} -> {:.0} pts level {:.2} (was {before:.2}, script min {} max {})", self.pts, self.level_f(), self.min, self.max);
    }
    fn tick(&mut self, dt: f32) {
        self.since += dt;
        let (_, first, rate) = LEVELS[self.level()];
        if self.since > first && rate > 0.0 && self.pts > 0.0 { self.pts = (self.pts - rate * dt).max(0.0); }
        self.clamp();
        if crate::app::trainer184::never_wanted2() { self.pts = 0.0; } // trainer184
    }
}

#[derive(Default)]
struct St {
    noto: HashMap<&'static str, Noto>,
    /// preset (lower) -> team (lower), from the retail <preset>_pre.xtbl; None while loading
    teams: HashMap<String, String>,
    asked: std::collections::HashSet<String>,
    rx: Option<std::sync::mpsc::Receiver<Vec<(String, String)>>>,
    ev_last: HashMap<(&'static str, &'static str), f32>,
    t: f32,
    /// frames the HUD may still show the values (refreshed by tick; 0 = no mission ticking -> HUD rows go to 0)
    ttl: u32,
    ended: bool,
}
thread_local! { static ST: RefCell<St> = RefCell::new(St::default()); }

fn team_of(name: &str) -> Option<&'static str> { let n = name.to_ascii_lowercase(); TEAMS.iter().copied().find(|t| *t == n) }
fn arg_str(a: &MultiValue, i: usize) -> Option<String> { match a.get(i)? { Value::String(s) => Some(s.to_string_lossy().to_string()), _ => None } }
fn arg_num(a: &MultiValue, i: usize) -> Option<f64> { match a.get(i)? { Value::Integer(n) => Some(*n as f64), Value::Number(n) => Some(*n), _ => None } }

/// trainer184: gang points to zero now.
pub(crate) fn clear184() { ST.with(|s| for n in s.borrow_mut().noto.values_mut() { n.pts = 0.0; n.since = 0.0; }); }
/// trainer184 QA log: highest gang points; `set` first gives every gang that many.
pub(crate) fn qa_gang184(set: Option<f32>) -> f32 {
    ST.with(|s| { let mut s = s.borrow_mut(); if let Some(p) = set { for t in TEAMS { s.noto.entry(t).or_default().pts = p; } } s.noto.values().fold(0.0, |a, n| n.pts.max(a)) })
}
/// mis103: clean gang notoriety (new mission / retry / success = retail <mission>_cleanup notoriety_reset).
pub(crate) fn reset103(why: &str) {
    if !on() { return; }
    ST.with(|s| { let mut s = s.borrow_mut(); let had: Vec<String> = s.noto.iter().filter(|(_, n)| n.pts > 0.0 || n.min != 0 || n.max != 5).map(|(t, n)| format!("{t} {:.2}", n.level_f())).collect(); s.noto.clear(); s.ev_last.clear(); s.ended = false; if !had.is_empty() { log::info!("mis103 noto: gang notoriety reset ({why}): was {had:?}"); } });
}

/// mis103: notoriety_* natives for the gang teams. Registered AFTER sr2_esc67 (police): the police versions are kept as
/// __mis103_<name> globals and called for every other team.
pub(crate) fn natives103(h: &ScriptHost) -> mlua::Result<()> {
    if !on() { return Ok(()); }
    let g = h.lua().globals();
    let names = ["notoriety_set_max", "notoriety_set_min", "notoriety_reset", "notoriety_set", "notoriety_get", "notoriety_force_no_spawn"];
    for n in names { let f: Value = g.get(n)?; g.set(format!("__mis103_{n}"), f)?; }
    fn old(lua: &mlua::Lua, n: &str, a: MultiValue) -> mlua::Result<MultiValue> {
        match lua.globals().get::<Value>(format!("__mis103_{n}"))? { Value::Function(f) => f.call::<MultiValue>(a), _ => Ok(MultiValue::new()) }
    }
    h.register("notoriety_set_max", move |lua, a| {
        let Some(t) = arg_str(&a, 0).and_then(|t| team_of(&t)) else { return old(lua, "notoriety_set_max", a) };
        let l = arg_num(&a, 1).unwrap_or(5.0) as i32;
        ST.with(|s| { let mut s = s.borrow_mut(); let n = s.noto.entry(t).or_default(); n.max = l; n.clamp(); log::info!("mis103 noto lua: set_max {t} {l} -> level {:.2}", n.level_f()); });
        Ok(MultiValue::new())
    })?;
    h.register("notoriety_set_min", move |lua, a| {
        let Some(t) = arg_str(&a, 0).and_then(|t| team_of(&t)) else { return old(lua, "notoriety_set_min", a) };
        let l = arg_num(&a, 1).unwrap_or(0.0) as i32;
        ST.with(|s| { let mut s = s.borrow_mut(); let n = s.noto.entry(t).or_default(); n.min = l; n.clamp(); log::info!("mis103 noto lua: set_min {t} {l} -> level {:.2}", n.level_f()); });
        Ok(MultiValue::new())
    })?;
    h.register("notoriety_reset", move |lua, a| {
        let Some(t) = arg_str(&a, 0).and_then(|t| team_of(&t)) else { return old(lua, "notoriety_reset", a) };
        ST.with(|s| { s.borrow_mut().noto.remove(t); });
        log::info!("mis103 noto lua: reset {t}");
        Ok(MultiValue::new())
    })?;
    h.register("notoriety_set", move |lua, a| {
        let Some(t) = arg_str(&a, 0).and_then(|t| team_of(&t)) else { return old(lua, "notoriety_set", a) };
        let l = arg_num(&a, 1).unwrap_or(0.0).clamp(0.0, 5.0) as usize;
        ST.with(|s| { let mut s = s.borrow_mut(); let n = s.noto.entry(t).or_default(); n.pts = LEVELS[l].0; n.since = 0.0; n.clamp(); log::info!("mis103 noto lua: set {t} {l} -> level {:.2}", n.level_f()); });
        Ok(MultiValue::new())
    })?;
    h.register("notoriety_get", move |lua, a| {
        let Some(t) = arg_str(&a, 0).and_then(|t| team_of(&t)) else { return old(lua, "notoriety_get", a) };
        let l = ST.with(|s| s.borrow().noto.get(t).map_or(0, |n| n.level()));
        Ok(MultiValue::from_iter([Value::Integer(l as i64)]))
    })?;
    h.register("notoriety_force_no_spawn", move |lua, a| {
        let Some(t) = arg_str(&a, 0).and_then(|t| team_of(&t)) else { return old(lua, "notoriety_force_no_spawn", a) };
        log::info!("mis103 noto lua: force_no_spawn {t} (no gang notoriety spawning exists here; ignored)");
        Ok(MultiValue::new())
    })?;
    log::info!("mis103: gang notoriety natives registered (brotherhood/ronin/samedi/ultor; police -> esc67)");
    Ok(())
}

/// mis103 (sr2_mission world57 combat event loop): a hit / death by the player on a gang member -> retail gang event.
pub(crate) fn combat_event103(e: &crate::sr2_combat::Event, chars: &HashMap<String, (String, String, String, String)>) {
    if !on() { return; }
    let (n, killed, by) = match e {
        crate::sr2_combat::Event::Died { name, killer } => (name, true, killer),
        crate::sr2_combat::Event::Damaged { name, by, .. } => (name, false, by),
    };
    if !by.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(crate::sr2_combat::PLAYER)) { return; }
    let Some(preset) = chars.get(&n.to_ascii_lowercase()).or_else(|| chars.get(n.as_str())).map(|c| c.0.to_ascii_lowercase()) else { return };
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let s = &mut *s;
        let Some(team) = s.teams.get(&preset).and_then(|t| team_of(t)) else { return };
        let ev: &'static str = if killed { "gang kill" } else if crate::sr2_gun70::armed() { "gang shooting" } else { "gang assault" };
        if s.ev_last.get(&(team, ev)).is_some_and(|t| s.t - *t < 0.5) { return; } // retail Delay 500 ms
        s.ev_last.insert((team, ev), s.t);
        s.noto.entry(team).or_default().add(team, ev);
    });
}

/// mis103 (sr2_mission world57, every frame): retail decay, preset -> team table (background load), mission success = cleanup.
pub(crate) fn tick103(chars: &HashMap<String, (String, String, String, String)>, ended: Option<bool>, dt: f32) {
    if !on() { return; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let s = &mut *s;
        s.t += dt;
        s.ttl = 10;
        if ended == Some(true) && !s.ended { s.ended = true; if !s.noto.is_empty() { log::info!("mis103 noto: gang notoriety reset (mission complete = retail cleanup notoriety_reset)"); } s.noto.clear(); s.ev_last.clear(); return; }
        if let Some(rx) = s.rx.as_ref() && let Ok(v) = rx.try_recv() { log::info!("mis103: preset teams {v:?}"); for (p, t) in v { s.teams.insert(p, t); } s.rx = None; }
        if s.rx.is_none() {
            let want: Vec<String> = chars.values().map(|c| c.0.to_ascii_lowercase()).filter(|p| !p.is_empty() && !s.asked.contains(p)).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
            if !want.is_empty() {
                for p in &want { s.asked.insert(p.clone()); }
                let (tx, rx) = std::sync::mpsc::channel();
                s.rx = Some(rx);
                std::thread::spawn(move || {
                    let mut out = Vec::new();
                    if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
                        for p in want { if let Ok(x) = inst.xtbl(&format!("{p}_pre")) && let Some(r) = x.records().first() { out.push((p, r.str("Team").unwrap_or("").to_ascii_lowercase())); } }
                    }
                    let _ = tx.send(out);
                });
            }
        }
        for (_, n) in s.noto.iter_mut() { n.tick(dt); }
    });
}

/// mis103 (sr2_hud59 frame): gang rows for the retail sr2_notoriety data group: (team, level + meter fraction).
/// When no mission ticked for 10 HUD frames, every team reads 0.
pub(crate) fn hud103() -> Option<Vec<(&'static str, f32)>> {
    if !on() { return None; }
    Some(ST.with(|s| {
        let mut s = s.borrow_mut();
        if s.ttl > 0 { s.ttl -= 1; }
        let live = s.ttl > 0;
        TEAMS.iter().map(|t| (*t, if live { s.noto.get(t).map_or(0.0, |n| n.level_f()) } else { 0.0 })).collect()
    }))
}
