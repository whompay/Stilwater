//! civ67 (session 67): SR2 mission civilians - perception (sight cone) + reactions for Team Civilian NPCs.
//! User: "The doctor doesn't do anything even if he sees me."
//!
//! RETAIL (VERIFIED, dumps _engine_scratch/s64/story64/x + _engine_scratch/s65/npc65/x):
//! - tss01.cts $Human tss01_$doctor: npc_doctor_lab, +AttackPlayerOnSight, +CantFlee.
//! - npc_doctor_lab_pre: Team Civilian, rank 'Civilian - Normal', AI_Personality 'civilian normal'; persona WM_DR.
//! - tss01.lua: setup = inv_item_remove_all(doctor) (unarmed) + set_ignore_ai_flag(doctor, true); kill_doctor (after 5 s or
//!   the player < 5 m) = set_ignore_ai_flag(doctor, false) (+ persona 'threat - alert (solo attack)' when triggered by distance).
//!   => from then on the doctor is a civilian with AttackPlayerOnSight: she sees the player and attacks (fists), never flees.
//! - ai_rank_attribs rank 1 detection cone: far 40 m / 120 deg, near 8 m (all-round) (npc66).
//! - panic_reactions.xtbl has no gunfire entry (only fire / pepper spray / flashbang / sticky) -> gunfire panic GUESSED.
//! GUESSED (marked): no LOS test (same floor |dy| < 3 m), see -> alert 0.4 s, alert -> attack 0.5 s, gunfire panic radius 20 m,
//! civilians without AttackPlayerOnSight flee from gunfire (sr2_combat Flee) and stop after 8 s.
//! npc69 (session 69): gunfire reaction = retail Gunfire_Evade (gameplay_constants.xtbl Idle_AI: Cower_Flee_Chance 0.1,
//! Cower_Flee_Max_Rank 2): a civilian near gunfire COWERS in place (PML1_BS_SD_To_CW_* -> PML1_BS_CW_* loop, anims.vpp_pc
//! 'bystander cower' clips, BS/CW reading GUESSED) and only 10 % flee (cower run PML1_BS_CW_Run_*); panic is renewed while the
//! shooting goes on. Also fired by the npc67 police gun path now. STILWATER_CIV69_COWER=0 = old (everyone flees, no clip).
//! STILWATER_CIV67=0 = old (doctor idles until hit).
use glam::Vec3;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use sr_anim::sr2_pose::Sr2Clip;

fn cower_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CIV69_COWER").map_or(true, |v| v.trim() != "0"))
}
const COWER_FLEE69: f32 = 0.1; // gameplay_constants.xtbl Idle_AI Gunfire_Evade Cower_Flee_Chance
const CW69: [&str; 4] = ["A", "B", "C", "D"];
const CW_RUN69: [&str; 6] = ["A", "B", "C", "D", "E", "F"];

/// npc69: per-civilian gunfire reaction (variant letter index, fleeing, age s)
#[derive(Clone, Copy, Debug)]
struct React69 { var: usize, flee: bool, age: f32 }

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CIV67").map_or(true, |v| v.trim() != "0"))
}

const SEE_FAR: f32 = 40.0; // ai_rank_attribs Detection_cone_length_far (rank 1)
const SEE_FAR_DEG: f32 = 120.0;
const SEE_NEAR: f32 = 8.0;
const FLOOR_DY: f32 = 3.0; // GUESSED: same floor instead of a LOS test
const NOTICE_T: f32 = 0.4; // GUESSED: continuous sight before the alert
const ALERT_T: f32 = 0.5; // GUESSED: alert (turn + shout) -> attack
const PANIC_R: f32 = 20.0; // GUESSED
const PANIC_T: f32 = 8.0; // GUESSED

#[derive(Clone, Debug, Default)]
struct Flags { on_sight: bool, cant_flee: bool }

struct Loaded { teams: HashMap<String, (String, String)>, flags: HashMap<String, Flags>, clips: HashMap<String, Arc<Sr2Clip>> }

#[derive(Clone, Copy, Debug, PartialEq)]
enum St { Calm, Noticing(f32), Alert(f32), Attack, Panic(f32) }

#[derive(Default)]
struct World {
    rx: Option<std::sync::mpsc::Receiver<Loaded>>,
    data: Option<Loaded>,
    st: HashMap<String, St>,
    /// seconds since ignore_ai went false (script just played its own alert line when < 1 s and the player < 5 m)
    awake_t: HashMap<String, f32>,
    shots: Vec<Vec3>,
    stats: HashMap<&'static str, u32>,
    log_t: f32,
    react: HashMap<String, React69>,
    rng: u64,
}

thread_local! { static W: RefCell<World> = RefCell::new(World::default()); }
fn with<R>(f: impl FnOnce(&mut World) -> R) -> R { W.with(|w| f(&mut w.borrow_mut())) }
fn g(e: Vec3) -> Vec3 { Vec3::new(-e.x, e.y, e.z) }
fn wrap(a: f32) -> f32 { (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI }

fn load(presets: Vec<String>, mission: String, rig: Option<sr_anim::Rig>) -> Loaded {
    let mut teams = HashMap::new();
    let mut flags = HashMap::new();
    if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
        for p in presets {
            if let Ok(x) = inst.xtbl(&format!("{p}_pre")) && let Some(r) = x.records().first() {
                teams.insert(p.to_ascii_lowercase(), (r.str("Team").unwrap_or("").to_ascii_lowercase(), r.str("AI_Personality").unwrap_or("").to_ascii_lowercase()));
            }
        }
        if let Some(d) = inst.read(&format!("{mission}.cts")) && let Ok(c) = sr_cutscene::parse(&d) {
            for ch in c.scene().characters {
                let mut f = Flags::default();
                for dv in ch.extra.attributes.iter().chain(&ch.extra.fields) {
                    match dv.key.to_ascii_lowercase().as_str() { "attackplayeronsight" => f.on_sight = true, "cantflee" => f.cant_flee = true, _ => {} }
                }
                if f.on_sight || f.cant_flee { flags.insert(ch.name.to_ascii_lowercase(), f); }
            }
        }
    }
    log::info!("civ67: data: presets {teams:?}, {mission}.cts flags {:?}", flags.iter().filter(|(_, f)| f.cant_flee).map(|(n, f)| format!("{n}:sight {} cantflee {}", f.on_sight, f.cant_flee)).collect::<Vec<_>>());
    // npc69: bystander cower clips
    let mut clips = HashMap::new();
    if cower_on() && let Some(rig) = rig && let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) {
        let names: Vec<String> = CW69.iter().flat_map(|x| [format!("PML1_BS_CW_{x}"), format!("PML1_BS_SD_To_CW_{x}")]).chain(CW_RUN69.iter().map(|x| format!("PML1_BS_CW_Run_{x}"))).collect();
        for f in names {
            let c = v.find(&format!("{f}.anim_pc")).and_then(|e| v.read(e).ok()).and_then(|d| Sr2Clip::parse(&f, &d, &rig).ok()).filter(|c| c.anim.ticks > 0);
            match c { Some(c) => { clips.insert(f, Arc::new(c)); } None => log::warn!("civ69: clip {f} missing") }
        }
        log::info!("civ69: {} cower clips loaded", clips.len());
    }
    Loaded { teams, flags, clips }
}

/// Lua natives reset (mission start).
pub(crate) fn reset() { with(|w| { w.st.clear(); w.awake_t.clear(); w.shots.clear(); w.react.clear(); }); }

/// police66 hook: an NPC gun fired at `at_engine` (civilians nearby panic, GUESSED).
pub(crate) fn gunshot67(at_engine: Vec3) { crate::sr2_grab89::gunshot89(at_engine); /* grab89: street peds flee */ crate::sr2_club96::gunshot97(at_engine); /* club97: club actors startle */ crate::sr2_life101::gunshot101(at_engine); /* life101: street node actors startle / flee (dens101) */ if on() { with(|w| { if w.shots.len() < 16 { w.shots.push(at_engine); } }); } }

/// npc65::frame hook, once per frame.
pub(crate) fn frame(io: &crate::sr2_mission::Io, rig: &sr_anim::Rig, dt: f32) {
    if !on() { return; }
    with(|w| {
        if w.data.is_none() && w.rx.is_none() {
            if io.chars.is_empty() { return; }
            let (tx, rx) = std::sync::mpsc::channel();
            let presets: Vec<String> = io.chars.values().map(|c| c.0.clone()).collect::<HashSet<_>>().into_iter().collect();
            let mission = io.chars.keys().find_map(|k| k.split_once("_$").map(|x| x.0.to_string())).unwrap_or_else(|| "tss01".into());
            let rig = Some(rig.clone());
            let _ = std::thread::Builder::new().name("civ67load".into()).spawn(move || { let _ = tx.send(load(presets, mission, rig)); });
            w.rx = Some(rx);
        }
        if let Some(rx) = &w.rx && let Ok(l) = rx.try_recv() { w.data = Some(l); w.rx = None; }
        if w.data.is_none() { return; }
        step(w, io, dt);
    });
}

fn set_st(w: &mut World, n: &str, s: St, why: &str) {
    let old = w.st.insert(n.to_string(), s);
    if old.map(|v| std::mem::discriminant(&v)) != Some(std::mem::discriminant(&s)) { log::info!("civ67: {n} {:?} -> {s:?} ({why})", old.unwrap_or(St::Calm)); }
}

fn step(w: &mut World, io: &crate::sr2_mission::Io, dt: f32) {
    use crate::sr2_combat as c;
    let Some((pp, _)) = c::pos(c::PLAYER) else { return };
    let pdead = c::is_dead(c::PLAYER);
    let shots = std::mem::take(&mut w.shots);
    let d = w.data.as_ref().unwrap();
    // civilians alive in the world
    let mut civ: Vec<(String, Flags, String)> = Vec::new();
    for (n, a) in &io.actors {
        if a.removed || a.dead || !c::exists(n) || c::is_dead(n) { continue; }
        let Some(ch) = io.chars.get(n) else { continue };
        let Some((team, pers)) = d.teams.get(&ch.0.to_ascii_lowercase()) else { continue };
        if team != "civilian" { continue; }
        civ.push((n.clone(), d.flags.get(n).cloned().unwrap_or_default(), pers.clone()));
    }
    civ.sort_by(|a, b| a.0.cmp(&b.0));
    let mut dbg: Vec<String> = Vec::new();
    w.st.retain(|n, _| civ.iter().any(|x| &x.0 == n));
    for (n, fl, _pers) in &civ {
        let Some((p, yaw)) = c::pos(n) else { continue };
        let a = io.actors.get(n);
        let ignore = a.is_some_and(|a| a.ignore_ai);
        let scripted = a.is_some_and(|a| a.attack.is_some() || a.follow);
        let (order, busy) = c::state66(n).unwrap_or((c::Order::Idle, true));
        let st = w.st.get(n).copied().unwrap_or(St::Calm);
        if ignore && fl.on_sight { dbg.push(format!("{n} ignore_ai")); }
        if ignore { w.awake_t.remove(n); if st != St::Calm { set_st(w, n, St::Calm, "ignore_ai"); } continue; }
        let awake = { let t = w.awake_t.entry(n.clone()).or_insert(0.); *t += dt; *t };
        // retail +CantFlee: never runs (a melee reaction / retaliation flee becomes a fight or nothing)
        if fl.cant_flee && matches!(order, c::Order::Flee(_)) {
            if fl.on_sight { c::attack(n, Some(c::PLAYER)); set_st(w, n, St::Attack, "CantFlee: flee -> fight"); } else { c::go_idle(n); }
            *w.stats.entry("cantflee").or_default() += 1;
            continue;
        }
        let to = pp - p;
        let dist = Vec3::new(to.x, 0., to.z).length();
        let ang = wrap(to.x.atan2(to.z) - yaw).abs().to_degrees();
        let sees = !pdead && to.y.abs() < FLOOR_DY && (dist < SEE_NEAR || (dist < SEE_FAR && ang < SEE_FAR_DEG * 0.5));
        if fl.on_sight { dbg.push(format!("{n} d {dist:.1} ang {ang:.0} sees {sees} order {order:?}")); }
        // gunfire panic (GUESSED) for civilians that may flee and are not on a scripted order
        let near_shot = shots.iter().find(|s| s.distance(p) < PANIC_R && (s.y - p.y).abs() < FLOOR_DY).copied();
        if matches!(st, St::Panic(_)) && near_shot.is_some() && cower_on() { w.st.insert(n.clone(), St::Panic(PANIC_T)); continue; } // npc69: still shooting -> keep cowering
        if !fl.cant_flee && !fl.on_sight && !scripted && !matches!(st, St::Panic(_)) && let Some(s) = near_shot {
            crate::sr2_npc65::release67(n);
            if w.rng == 0 { w.rng = 0x9E37_79B9_7F4A_7C15; }
            w.rng ^= w.rng << 13; w.rng ^= w.rng >> 7; w.rng ^= w.rng << 17;
            let r = (w.rng >> 11) as f32 / (1u64 << 53) as f32;
            let flee = !cower_on() || r < COWER_FLEE69;
            if flee {
                crate::sr2_sfx61::bark67(n, "FLE_DANGER", Some(g(p))); // retail WMPRI/WMDR_FLE_DANGER_* (situation mapping GUESSED)
                c::flee(n, c::PLAYER);
            } else {
                crate::sr2_sfx61::bark67(n, "COW_DANGER", Some(g(p))); // retail *_COW_DANGER_* lines (mapping GUESSED)
                c::go_idle(n);
                c::face66(n, (s.x - p.x).atan2(s.z - p.z));
            }
            let var = ((r * 1000.) as usize) % if flee { CW_RUN69.len() } else { CW69.len() };
            w.react.insert(n.clone(), React69 { var, flee, age: 0. });
            set_st(w, n, St::Panic(PANIC_T), &format!("gunfire d {:.1} m -> {}", s.distance(p), if flee { "flee" } else { "cower" }));
            *w.stats.entry(if flee { "panic_flee" } else { "cower" }).or_default() += 1;
            continue;
        }
        match st {
            St::Calm => {
                if fl.on_sight && sees && !scripted { set_st(w, n, St::Noticing(0.), &format!("sees the player d {dist:.1} m ang {ang:.0}")); }
                else if fl.on_sight && matches!(order, c::Order::Attack(ref t) if t == c::PLAYER) { set_st(w, n, St::Attack, "retaliates"); }
            }
            St::Noticing(t) => {
                if !sees { set_st(w, n, St::Calm, "lost sight"); continue; }
                let t = t + dt;
                if t >= NOTICE_T {
                    crate::sr2_npc65::release67(n);
                    c::go_idle(n);
                    c::face66(n, to.x.atan2(to.z));
                    // the script's kill_doctor_distance thread plays the same line when the player came within 5 m right at wake-up
                    // retail: the script's 'threat - alert (solo attack)' has no WMDR_THR_ALERT_* line (audio_boot.idx_map: WMDR has
                    // VOC_STARTLED / THR_MEL_MISS / THR_DAMREC_MEL / FLE_* / COW_* ...) -> she is startled (GUESSED situation choice)
                    let _ = awake;
                    crate::sr2_sfx61::bark67(n, "VOC_STARTLED", Some(g(p)));
                    set_st(w, n, St::Alert(ALERT_T), &format!("AttackPlayerOnSight d {dist:.1} m"));
                    *w.stats.entry("alert").or_default() += 1;
                } else { w.st.insert(n.clone(), St::Noticing(t)); }
            }
            St::Alert(t) => {
                c::face66(n, to.x.atan2(to.z));
                let t = t - dt;
                if t <= 0. { c::attack(n, Some(c::PLAYER)); set_st(w, n, St::Attack, &format!("attacks (fists) d {dist:.1} m")); }
                else { w.st.insert(n.clone(), St::Alert(t)); }
            }
            St::Attack => {
                if pdead { c::go_idle(n); set_st(w, n, St::Calm, "player dead"); continue; }
                if !busy && !matches!(order, c::Order::Attack(_)) { c::attack(n, Some(c::PLAYER)); }
            }
            St::Panic(t) => {
                let t = t - dt;
                if t <= 0. { c::go_idle(n); w.react.remove(n); set_st(w, n, St::Calm, "panic over"); } else {
                    w.st.insert(n.clone(), St::Panic(t));
                    if let Some(r) = w.react.get_mut(n) { r.age += dt; if !r.flee && !busy && !matches!(order, c::Order::Idle) { c::go_idle(n); } }
                }
            }
        }
    }
    w.log_t += dt;
    if w.log_t > 5.0 {
        w.log_t = 0.;
        let s: Vec<String> = w.st.iter().filter(|(_, s)| **s != St::Calm).map(|(n, s)| format!("{n}:{s:?}")).collect();
        log::info!("civ67: {} civilians, active {s:?} stats {:?} on_sight {dbg:?}", civ.len(), w.stats);
    }
}

/// npc69 (sr2_npc65::pose): cower / cower-run clip over the civilian's pose while it panics at gunfire.
pub(crate) fn pose69(name: &str, rig: &sr_anim::Rig, base: Vec<(glam::Quat, Vec3)>) -> Vec<(glam::Quat, Vec3)> {
    if !on() || !cower_on() { return base; }
    with(|w| {
        let (Some(d), Some(r)) = (w.data.as_ref(), w.react.get(name)) else { return base };
        if !matches!(w.st.get(name), Some(St::Panic(_))) { return base; }
        if crate::sr2_combat::state66(name).is_none_or(|(_, b)| b) { return base; } // hit reactions / falls win
        let (clip, t) = if r.flee {
            let c = format!("PML1_BS_CW_Run_{}", CW_RUN69[r.var % CW_RUN69.len()]);
            let Some(cl) = d.clips.get(&c) else { return base };
            (cl, r.age % cl.duration().max(1e-3))
        } else {
            let v = CW69[r.var % CW69.len()];
            let into = d.clips.get(&format!("PML1_BS_SD_To_CW_{v}"));
            match into {
                Some(i) if r.age < i.duration() => (i, r.age),
                _ => { let Some(cl) = d.clips.get(&format!("PML1_BS_CW_{v}")) else { return base }; let t0 = into.map_or(0., |i| i.duration()); (cl, (r.age - t0).max(0.) % cl.duration().max(1e-3)) }
            }
        };
        let p = clip.sample_local_trs(rig, t.min(clip.duration() * 0.999));
        let wgt = (r.age / 0.2).min(1.0);
        if wgt >= 1.0 { p } else { sr_anim::sr2_pose::blend_local(&base, &p, wgt) }
    })
}
