// SPDX-License-Identifier: Apache-2.0
//! carfx73: retail vehicle audio + effects for the SR2 mission cars (sr2_missionveh65 physics cars).
//! USER s72 (docs/user72 item 4, shot 2): the tss01 gate police car v009 "still looks bad, no effects from it, no engine sound".
//!
//! RETAIL DATA (VERIFIED names / files, SR2 PC install):
//! - `<car>_veh.xtbl` record `Foley/Engine` = engine family (heli47 uses the same field for helis), e.g. CAR_4DR_STANDARD01.
//! - `foley_engine.xtbl` `<Engine><Name>family</Name><Engine_Foleys><Engine_Foley><Layer>FAMILY_1000</Layer>..`
//!   + `<EngineStart>` / `<EngineOff>` = XACT cues of the family's own bank (audio.vpp_pc `<FAMILY>.xsb/.xwb`).
//! - `<FAMILY>.engine_foley` (common.vpp_pc, text): one `#Layer` block per layer of `$Set: rpm volume pitch_offset`
//!   (same shape as SR1 foley_engine rpm knots, pitch = 1 + offset) + `#Gear Pitch Scalar` per gear.
//! - Impacts: Other InMemory IMP_CAR_HARD / IMP_CAR_LITE / IMP_CAR_SCRAPE (foley_collision OBJ_IMP_CAR_LITE 0.5..20 m/s).
//! - effects.xtbl 'Vehicle Effects': car_exhaust (Fade 50), CarDamage-Smoke (ambient SFX_STEAM_SM), CarDamage-Fire
//!   (ambient SFX_FIRE_LRG), car_sparks01, car_crash. The .effectx emitters are not decoded -> GUESSED card particles.
//! GUESSED (marked): layer -> engine_foley block order (= foley_engine.xtbl Engine_Foley order), idle rpm floor,
//! impact threshold, hit points lost per impact, smoke/fire thresholds, particle looks, light bar light cast.
//! STILWATER_CARFX73=0 = old (silent mission cars, no effects); sub-switches STILWATER_CARFX73_AUDIO / _FX / _LIGHT =0.
//! QA: STILWATER_CARFX73_HP="tss01_$v009=0.2,..." forces a car's hit points (0..1) to see smoke / fire.

use glam::{Quat, Vec3};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARFX73").map_or(true, /* coord74 ON */ |v| v.trim() != "0"))
}
fn sub(tag: &str) -> bool {
    static S: [OnceLock<bool>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    let i = match tag { "AUDIO" => 0, "FX" => 1, _ => 2 };
    on() && *S[i].get_or_init(|| std::env::var(format!("STILWATER_CARFX73_{tag}")).map_or(true, |v| v.trim() != "0"))
}

/// vsnd87: STILWATER_VSND87 (default ON, =0 old): sr2_traffic77 cars (ambient traffic, the player's taken car) also get engine audio.
pub(crate) fn on87() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| { let v = on() && std::env::var("STILWATER_VSND87").map_or(true, |v| v.trim() != "0"); log::info!("vsnd87: traffic77 engine audio {} (STILWATER_VSND87=0 off)", if v { "on" } else { "off" }); v })
}
/// vsnd87: (traffic77 cars of the last traffic frame, name of the car the player drives)
static T87: Mutex<(Vec<Car73>, Option<String>, Vec<Ext87>)> = Mutex::new((Vec::new(), None, Vec::new()));
/// vsnd87: per traffic77 car extras (parallel to the cars): seconds blocked by a car ahead, driver door opening 0..1, horn key held.
#[derive(Clone, Copy, Default)]
pub(crate) struct Ext87 { pub blocked: f32, pub door: f32, pub horn: bool }
/// vsnd87: sr2_traffic77 (after its physics step) hands its cars over; frame73 (called by veh65 every frame) merges them.
pub(crate) fn traffic87(cars: Vec<Car73>, player: Option<String>, ext: Vec<Ext87>) {
    if !on87() { return; }
    *T87.lock().unwrap_or_else(|e| e.into_inner()) = (cars, player, ext);
}
/// vsnd87: retail foley_tires.xtbl 'Standard' Tire_Foley TIRES, material Concrete: (MPH, volume) knots (VERIFIED job 11221 probe).
const TIRE_KNOTS87: [(f32, f32); 4] = [(0.0, 0.0), (45.0, 0.6), (80.0, 0.85), (200.0, 1.0)];

/// One mission car this frame (engine space, from sr2_missionveh65 after the physics step).
pub(crate) struct Car73 {
    pub name: String,
    pub kind: String,
    pub pos: Vec3,
    pub rot: Quat,
    pub vel: Vec3,
    pub rpm: f32,
    pub gear: usize,
    pub throttle: f32,
    pub center: Vec3,
    pub half: Vec3,
    /// a driver / crew aboard, the player drives it or it moves = the engine runs
    pub running: bool,
}

/// Retail engine data of one vehicle kind.
#[derive(Default, Debug)]
struct Eng {
    family: String,
    /// (cue, rpm knots (rpm, volume, pitch offset))
    layers: Vec<(String, Vec<(f32, f32, f32)>)>,
    start: String,
    off: String,
    gears: Vec<f32>,
    /// car points (engine space, body frame): engine, exhaust (GUESSED from gas_tank side + rear), siren centre
    engine_pt: Option<Vec3>,
    gas_pt: Option<Vec3>,
    /// vsnd87: retail Foley/Horn -> foley_horns.xtbl HornLoop cue; Foley/Door_Open / Door_Close -> Vehicle Sfx Streaming cue
    horn: String,
    door_open: String,
    door_close: String,
}

fn inst() -> Option<&'static sr_formats::sr2_tables::Sr2Install> {
    static I: OnceLock<Option<sr_formats::sr2_tables::Sr2Install>> = OnceLock::new();
    I.get_or_init(sr_formats::sr2_tables::Sr2Install::find_default).as_ref()
}

fn parse_engine_foley(t: &str) -> (Vec<Vec<(f32, f32, f32)>>, Vec<f32>) {
    let layers = crate::heli::parse_engine_foley(t);
    let mut gears = Vec::new();
    let mut in_gear = false;
    for l in t.lines() {
        let l = l.trim();
        if l.starts_with("#Gear") { in_gear = true; continue; }
        if l.starts_with('#') { in_gear = false; continue; }
        if in_gear && let Some((_, v)) = l.split_once(':') && let Ok(x) = v.trim().parse::<f32>() { gears.push(x); }
    }
    (layers, gears)
}

/// CPU: retail engine data of `kind` (background thread).
fn load_eng(kind: &str) -> Eng {
    let mut e = Eng::default();
    let Some(inst) = inst() else { log::warn!("carfx73: {kind}: no SR2 install"); return e };
    let mut foley_dump = Vec::new();
    for t in [format!("{kind}_veh"), kind.to_string()] {
        let Ok(x) = inst.xtbl(&t) else { continue };
        for r in x.records() {
            if let Some(f) = r.child("Foley") { for c in &f.children { foley_dump.push(format!("{}={}", c.name, c.text())); } }
            if e.family.is_empty() && let Some(f) = r.get("Foley/Engine") { e.family = f.trim().to_string(); }
        }
        if !e.family.is_empty() { break; }
    }
    log::info!("carfx73: {kind}: retail Foley {{{}}}", foley_dump.join(", "));
    // vsnd87: horn + door cues (retail Foley fields; missing -> foley_horns 'Default' / generic CAR_DOOR_OPEN/CLOSE)
    let fd = |k: &str| foley_dump.iter().find_map(|f| f.strip_prefix(&format!("{k}=")).map(|v| v.trim().to_string())).filter(|v| !v.is_empty());
    let horn_name = fd("Horn").unwrap_or_else(|| "Default".into());
    e.horn = inst.xtbl("foley_horns").ok().and_then(|x| x.get(&horn_name).and_then(|r| r.get("HornLoop")).map(|h| h.trim().to_string())).unwrap_or_default();
    e.door_open = fd("Door_Open").map(|d| d.to_ascii_uppercase()).unwrap_or_else(|| "CAR_DOOR_OPEN".into());
    e.door_close = fd("Door_Close").map(|d| d.to_ascii_uppercase()).unwrap_or_else(|| "CAR_DOOR_CLOSE".into());
    if on87() { log::info!("vsnd87: {kind}: horn {horn_name} -> {:?}, doors {} / {}", e.horn, e.door_open, e.door_close); }
    if e.family.is_empty() { log::warn!("carfx73: {kind}: no Foley/Engine in its _veh.xtbl -> silent"); }
    if !e.family.is_empty() && let Ok(fe) = inst.xtbl("foley_engine") && let Some(r) = fe.get(&e.family) {
        let cues: Vec<String> = r.child("Engine_Foleys").map(|l| l.children.iter().filter_map(|c| c.get("Layer").map(|s| s.trim().to_string())).collect()).unwrap_or_default();
        e.start = r.get("EngineStart").unwrap_or("").trim().to_string();
        e.off = r.get("EngineOff").unwrap_or("").trim().to_string();
        let (curves, gears) = inst.read(&format!("{}.engine_foley", e.family)).map(|b| parse_engine_foley(&String::from_utf8_lossy(&b))).unwrap_or_default();
        log::info!("carfx73: engine {}: foley_engine layers {cues:?}, start {}, off {}, engine_foley {} curves {:?} points, gears {gears:?}", e.family, e.start, e.off, curves.len(), curves.iter().map(|c| c.len()).collect::<Vec<_>>());
        for (k, c) in cues.iter().enumerate() {
            // layer k <- curve block k (GUESSED order); no curve: flat volume, pitch by rpm / nominal (name suffix)
            let curve = curves.get(k).filter(|c| !c.is_empty()).cloned().unwrap_or_else(|| {
                let nom: f32 = c.rsplit('_').next().and_then(|x| x.parse().ok()).unwrap_or(1000.0);
                vec![(nom * 0.5, 0.6, -0.5), (nom, 0.8, 0.0), (nom * 2.0, 0.8, 1.0)]
            });
            e.layers.push((c.clone(), curve));
        }
        e.gears = gears;
    } else if !e.family.is_empty() { log::warn!("carfx73: engine {} not in foley_engine.xtbl", e.family); }
    if let Ok(v) = sr_formats::sr2_vehicle::load_sr2_vehicle_from(inst, kind) {
        let pt = |n: &str| v.points.iter().find(|p| p.name.eq_ignore_ascii_case(n)).map(|p| Vec3::new(-p.pos[0], p.pos[1], p.pos[2]));
        e.engine_pt = pt("engine");
        e.gas_pt = pt("gas_tank");
    }
    e
}

// ---- runtime --------------------------------------------------------------------------------------------------

/// GUESSED: engines audible / simulated for the nearest N cars within HEAR m.
const MAX_ENG: usize = 4;
const HEAR: f32 = 70.0;
/// GUESSED idle floor (the sim's rpm reads ~0 while parked with the brake on).
const IDLE_RPM: f32 = 900.0;
/// GUESSED engine gain (retail engine_foley volumes are already 0..1 knots).
const ENG_GAIN: f32 = 1.0;

#[derive(Default)]
struct Run {
    layers: Vec<i64>,
    start_h: i64,
    started: bool,
    t_on: f32,
    rpm: f32,
    last_vel: Option<Vec3>,
    hp: f32,
    impact_cd: f32,
    exhaust_acc: f32,
    smoke_acc: f32,
    fire_h: i64,
    smoke_h: i64,
    seen: bool,
    pos: Vec3,
    rot: Quat,
    engine_w: Vec3,
    age: f32,
    qa_done: bool,
    last_pos: Option<Vec3>,
    /// vsnd87: tyre roll / skid / horn loop handles, horn time left, honk cooldown, last door opening
    tire_h: i64,
    skid_h: i64,
    horn_h: i64,
    horn_t: f32,
    honk_cd: f32,
    door: f32,
    /// vsnd87: skid hold time left, speed window (seconds, speed at its start) and the decel measured over it (m/s^2)
    skid_t: f32,
    spd_win: (f32, f32),
    decel87: f32,
}

#[derive(Clone, Copy)]
struct Part { pos: Vec3, vel: Vec3, age: f32, life: f32, s0: f32, s1: f32, col: [f32; 4], add: bool, beam: bool, lit: bool, rise: f32 }

struct St {
    tx: Sender<(String, Eng)>,
    rx: Receiver<(String, Eng)>,
    engs: HashMap<String, Option<Arc<Eng>>>,
    run: HashMap<String, Run>,
    parts: Vec<Part>,
    rng: u64,
    log_t: f32,
    t: f32,
    hp_qa: Vec<(String, f32)>,
    cards: Vec<sr_render::ParticleCard>,
    /// (pos, colour, radius, intensity) light casts for sr2light62
    lights: Vec<(Vec3, Vec3, f32, f32)>,
    impacts: u32,
}

static ST: Mutex<Option<St>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut St) -> R) -> Option<R> {
    if !on() { return None; }
    let mut g = ST.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        let (tx, rx) = channel();
        let hp_qa = std::env::var("STILWATER_CARFX73_HP").unwrap_or_default().split(',').filter_map(|e| { let (n, v) = e.split_once('=')?; Some((n.trim().to_ascii_lowercase(), v.trim().parse().ok()?)) }).collect();
        *g = Some(St { tx, rx, engs: HashMap::new(), run: HashMap::new(), parts: Vec::new(), rng: 0x7331_c4f7_9e37_79b9, log_t: 0.0, t: 0.0, hp_qa, cards: Vec::new(), lights: Vec::new(), impacts: 0 });
        log::info!("carfx73: vehicle audio + effects on (STILWATER_CARFX73=0 = off; audio {} fx {} light {})", sub("AUDIO"), sub("FX"), sub("LIGHT"));
    }
    g.as_mut().map(f)
}

impl St {
    fn rnd(&mut self) -> f32 { self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17; (self.rng % 10_000) as f32 / 10_000.0 }
    fn rv(&mut self, k: f32) -> Vec3 { Vec3::new(self.rnd() - 0.5, self.rnd() - 0.5, self.rnd() - 0.5) * 2.0 * k }
    fn eng(&mut self, kind: &str) -> Option<Arc<Eng>> {
        let k = kind.to_ascii_lowercase();
        if !self.engs.contains_key(&k) {
            self.engs.insert(k.clone(), None);
            let tx = self.tx.clone();
            let kk = k.clone();
            let _ = std::thread::Builder::new().name("carfx73-load".into()).spawn(move || { let e = load_eng(&kk); let _ = tx.send((kk, e)); });
        }
        while let Ok((k, e)) = self.rx.try_recv() { self.engs.insert(k, Some(Arc::new(e))); }
        self.engs.get(&k).cloned().flatten()
    }

    fn sparks(&mut self, at: Vec3, dir: Vec3, n: usize) {
        if !sub("FX") { return; }
        for _ in 0..n {
            let v = dir * (2.0 + self.rnd() * 4.0) + self.rv(3.0) + Vec3::Y * (1.5 + self.rnd() * 2.5);
            let life = 0.25 + self.rnd() * 0.45;
            self.parts.push(Part { pos: at, vel: v, age: 0.0, life, s0: 0.025, s1: 0.012, col: [6.0, 3.2, 0.9, 1.0], add: true, beam: true, lit: false, rise: -9.8 });
        }
        // crash dust puff (car_crash GUESSED look)
        for _ in 0..6 {
            let v = self.rv(1.2) + Vec3::Y * 0.6;
            let life = 1.2 + self.rnd() * 0.6;
            self.parts.push(Part { pos: at, vel: v, age: 0.0, life, s0: 0.25, s1: 1.1, col: [0.55, 0.52, 0.48, 0.45], add: false, beam: false, lit: true, rise: 0.2 });
        }
    }

    /// an impact on car `n` (dv = speed change m/s) at engine point `at`.
    fn impact(&mut self, n: &str, at: Vec3, dir: Vec3, dv: f32, why: &str) {
        let Some(r) = self.run.get_mut(n) else { return };
        if r.impact_cd > 0.0 { return; }
        r.impact_cd = 0.35;
        // GUESSED: hit points lost per impact above 3 m/s (no retail vehicle damage table decoded here)
        let before = r.hp;
        r.hp = (r.hp - ((dv - 3.0).max(0.0) * 0.035)).max(0.0);
        let hp = r.hp;
        self.impacts += 1;
        // foley_collision OBJ_IMP_CAR_LITE MinimumSpeed 0.5 / MaximumSpeed 20 -> volume ramp
        let vol = ((dv - 0.5) / 19.5).clamp(0.25, 1.0);
        let cue = if dv > 6.0 { "IMP_CAR_HARD" } else { "IMP_CAR_LITE" };
        let h = if sub("AUDIO") { crate::sr2_sfx61::veh73(None, cue, at, vol, 1.0, false).unwrap_or(0) } else { 0 };
        if dv > 6.0 && sub("AUDIO") { let _ = crate::sr2_sfx61::veh73(None, "IMP_CAR_COMPONENTS", at, vol * 0.8, 1.0, false); }
        let k = (4.0 + dv * 2.5).min(40.0) as usize;
        self.sparks(at, dir, k);
        log::info!("carfx73: IMPACT {n} ({why}) dv {dv:.1} m/s at {at:.1} -> {cue} #{h} vol {vol:.2}, {k} sparks, hp {before:.2} -> {hp:.2}");
    }
}

/// Engine-space world position of a body-frame point.
fn w(c: &Car73, p: Vec3) -> Vec3 { c.pos + c.rot * p }

fn interp(t: &[(f32, f32, f32)], rpm: f32) -> (f32, f32) {
    if t.is_empty() { return (0.0, 0.0); }
    if rpm <= t[0].0 { return (t[0].1, t[0].2); }
    for k in t.windows(2) { if rpm <= k[1].0 { let a = (rpm - k[0].0) / (k[1].0 - k[0].0).max(1.0); return (k[0].1 + (k[1].1 - k[0].1) * a, k[0].2 + (k[1].2 - k[0].2) * a); } }
    let l = t[t.len() - 1];
    (l.1, l.2)
}

/// audio70 vehicles row: cue names that belong to vehicles (engine family cues + car impacts).
pub(crate) fn is_veh_cue73(cue: &str) -> bool {
    if !on() { return false; }
    const P: [&str; 15] = ["CAR_", "TRUCK_", "SUV_", "VAN_", "MINIVAN_", "WAGON_", "SP_", "BIKE_", "HELI_", "BOAT_", "IMP_CAR_", "AMBLNC_SIREN", "TIRES_", "SKID_BRAKES", "HORN_SHHH"]; // vsnd87: + tyres / skids / default horn
    P.iter().any(|p| cue.starts_with(p)) || cue.starts_with("FBI_SIREN") || cue.starts_with("FIRETRK_SIREN")
}

/// sr2_missionveh65 (every frame, after the physics step): engine loops, impacts, exhaust / damage smoke / fire / sparks.
/// `ear` = player feet (engine space) for the nearest-N engine budget.
pub(crate) fn frame73(cars: &[Car73], ear: Vec3, dt: f32) {
    if !on() { return; }
    // vsnd87: + traffic77 cars (taken: a stale list is dropped if traffic77 stops calling); the player's car first in the budget
    let (extra, player87, ext87) = if on87() { std::mem::take(&mut *T87.lock().unwrap_or_else(|e| e.into_inner())) } else { (Vec::new(), None, Vec::new()) };
    let n65 = cars.len();
    let all87: Vec<&Car73> = cars.iter().chain(extra.iter()).collect();
    let cars = &all87[..];
    with(|st| {
        let dt = dt.clamp(0.0, 0.1);
        st.t += dt;
        for r in st.run.values_mut() { r.seen = false; }
        // nearest cars get engines
        let mut order: Vec<(f32, usize)> = cars.iter().enumerate().map(|(i, c)| (if player87.as_deref() == Some(c.name.as_str()) { 0.0 } else { (c.pos - ear).length() }, i)).collect(); // vsnd87: player car = distance 0
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (rank, &(d, i)) in order.iter().enumerate() {
            let c = &cars[i];
            let eng = st.eng(&c.kind);
            let qa_hp = st.hp_qa.iter().find(|(n, _)| *n == c.name.to_ascii_lowercase()).map(|x| x.1);
            let r = st.run.entry(c.name.clone()).or_insert_with(|| Run { hp: 1.0, ..Default::default() });
            r.seen = true;
            if let Some(h) = qa_hp && !r.qa_done { r.qa_done = true; r.hp = h; log::info!("carfx73 QA: {} hit points forced to {h:.2}", c.name); }
            r.age += dt;
            r.t_on += dt;
            r.impact_cd = (r.impact_cd - dt).max(0.0);
            r.pos = c.pos;
            r.rot = c.rot;
            let ept = eng.as_ref().and_then(|e| e.engine_pt).unwrap_or(c.center + Vec3::new(0.0, 0.1, c.half.z * 0.75));
            r.engine_w = w(c, ept);
            // --- impacts: speed change in one frame far above braking / gravity (GUESSED 3 m/s per frame step)
            let last = r.last_vel.replace(c.vel);
            let jumped = r.last_pos.replace(c.pos).is_none_or(|lp| (lp - c.pos).length() > 3.0 + c.vel.length() * dt * 2.0); // teleport / place_vehicle
            let mut hit: Option<(f32, Vec3)> = None;
            if let Some(lv) = last && !jumped && r.age > 1.5 {
                let dv = (c.vel - lv).length();
                if dv > 3.0 + 12.0 * dt { hit = Some((dv, (lv - c.vel).normalize_or_zero())); }
            }
            // --- engine audio
            let audible = sub("AUDIO") && c.running && rank < MAX_ENG && d < HEAR && (r.hp > 0.0 || on87()); // vsnd87: no car explosion here -> a wrecked car that still drives keeps its engine (was silent at hp 0)
            let target = c.rpm.max(IDLE_RPM);
            if r.rpm < 1.0 { r.rpm = target; }
            r.rpm += (target - r.rpm) * (dt * 6.0).min(1.0);
            let rpm = r.rpm.max(IDLE_RPM * 0.8);
            let mut layer_dbg = String::new();
            if audible && let Some(e) = eng.as_ref() && !e.layers.is_empty() {
                let pos = r.engine_w;
                if !r.started {
                    r.started = true;
                    r.t_on = 0.0;
                    if !e.start.is_empty() { r.start_h = crate::sr2_sfx61::veh73(Some(&e.family), &e.start, pos, 1.0, 1.0, false).unwrap_or(0); }
                    log::info!("carfx73: {} engine START {} #{} ({} layers of {}) at {:.0} m", c.name, e.start, r.start_h, e.layers.len(), e.family, d);
                }
                if r.layers.len() != e.layers.len() { r.layers = vec![0; e.layers.len()]; }
                let gear_k = if c.gear >= 1 { e.gears.get(c.gear).copied().unwrap_or(1.0) } else { e.gears.first().copied().unwrap_or(1.0) };
                // the layers come in after the start cue (GUESSED 0.6 s)
                if r.t_on > 0.6 || e.start.is_empty() {
                    for (li, (cue, curve)) in e.layers.iter().enumerate() {
                        let (vol, off) = interp(curve, rpm);
                        let pitch = (1.0 + off) * gear_k;
                        let vol = vol * ENG_GAIN;
                        let h = r.layers[li];
                        let (live, _) = crate::sr2_sfx61::veh_live73(h);
                        if live { crate::sr2_sfx61::veh_set73(h, pos, vol, pitch); }
                        else if h >= 0 { r.layers[li] = crate::sr2_sfx61::veh73(Some(&e.family), cue, pos, vol, pitch, true).unwrap_or(0); if r.layers[li] > 0 { log::info!("carfx73: {} layer {cue} #{} rpm {rpm:.0} vol {vol:.2} pitch {pitch:.2}", c.name, r.layers[li]); } }
                        if h > 0 && crate::sr2_sfx61::veh_bad73(h) { crate::sr2_sfx61::stop61(h); r.layers[li] = -1; log::warn!("carfx73: {} layer {cue}: decode failed -> off", c.name); }
                        layer_dbg += &format!(" {cue} v{vol:.2} p{pitch:.2}");
                    }
                }
            } else if r.started && !audible {
                for h in r.layers.drain(..) { if h > 0 { crate::sr2_sfx61::stop61(h); } }
                if !c.running && let Some(e) = eng.as_ref() && !e.off.is_empty() && d < HEAR && sub("AUDIO") { let _ = crate::sr2_sfx61::veh73(Some(&e.family), &e.off, r.engine_w, 1.0, 1.0, false); log::info!("carfx73: {} engine OFF {}", c.name, e.off); }
                r.started = false;
            }
            // vsnd87: tyres / skids / horn / doors (traffic77 cars carry Ext87; mission cars: tyres + skids only)
            if on87() && sub("AUDIO") && let Some(e) = eng.as_ref() {
                let ext = if i >= n65 { ext87.get(i - n65).copied().unwrap_or_default() } else { Ext87::default() };
                let is_player = player87.as_deref() == Some(c.name.as_str());
                let pos = c.pos + c.rot * Vec3::new(0.0, c.center.y - c.half.y + 0.2, 0.0);
                let speed = c.vel.length();
                let mph = speed * 2.237;
                // rolling tyres: retail TIRES (Concrete = city roads GUESSED, no ground material lookup) by MPH, nearest cars only
                let tire_on = st.run.get(&c.name).is_some_and(|r| r.tire_h > 0);
                let want_tire = (is_player || (rank < MAX_ENG && d < 30.0)) && mph > if tire_on { 2.0 } else { 4.5 }; // vsnd87 fix: hysteresis (11223 restarted TIRES at 3 mph)
                let tv = { let k = &TIRE_KNOTS87; let mut v = k[k.len() - 1].1; for w in k.windows(2) { if mph <= w[1].0 { v = w[0].1 + (w[1].1 - w[0].1) * (mph - w[0].0) / (w[1].0 - w[0].0); break; } } v };
                let tp = 0.85 + 0.3 * (mph / 80.0).min(1.0); // GUESSED pitch
                // skid: sideways slip or hard deceleration on the ground (GUESSED thresholds 2.5 m/s slip, 7 m/s^2)
                let right = c.rot * Vec3::X;
                let lat = c.vel.dot(right).abs();
                // vsnd87 fix (job 11222: 233 skid starts from smoothly driving traffic): decel measured over >= 0.12 s windows, not per
                // render frame (physics velocity steps in chunks at high fps -> huge per-frame dv/dt); traffic needs more side slip; hysteresis.
                let _ = last;
                let r = st.run.get_mut(&c.name).unwrap();
                if r.spd_win.0 <= 0.0 { r.spd_win = (1e-4, speed); }
                else { r.spd_win.0 += dt; if r.spd_win.0 >= 0.12 { r.decel87 = ((r.spd_win.1 - speed) / r.spd_win.0).max(0.0); r.spd_win = (1e-4, speed); } }
                let decel = if hit.is_some() { 0.0 } else { r.decel87 };
                let lat0 = if is_player { 2.5 } else { 4.0 }; // GUESSED
                let slip = ((lat - lat0) / 5.0).max(if speed > 4.0 && decel > 7.0 { ((decel - 7.0) / 8.0).min(1.0) * 0.8 } else { 0.0 }).clamp(0.0, 1.0);
                let skid_on = r.skid_h > 0;
                if slip > (if skid_on { 0.03 } else { 0.12 }) { r.skid_t = 0.3; } else { r.skid_t = (r.skid_t - dt).max(0.0); }
                let want_skid = (is_player || (rank < MAX_ENG && d < 40.0)) && speed > 2.0 && r.skid_t > 0.0;
                if is_player && c.throttle < -0.5 && speed > 3.0 && (st.t * 4.0).fract() < dt * 4.0 { log::info!("vsnd87: {} braking v {speed:.1} m/s decel {decel:.1} side {lat:.1} slip {slip:.2} skid {}", c.name, want_skid); }
                for (want, h, cue, v, p) in [(want_tire, &mut r.tire_h, "TIRES_CO", tv, tp), (want_skid, &mut r.skid_h, "SKID_BRAKES_CO", 0.3 + 0.7 * slip, 1.0)] {
                    let (live, _) = crate::sr2_sfx61::veh_live73(*h);
                    if want && live { crate::sr2_sfx61::veh_set73(*h, pos, v, p); }
                    else if want && *h >= 0 { *h = crate::sr2_sfx61::veh73(None, cue, pos, v, p, true).unwrap_or(-1); if *h > 0 { log::info!("vsnd87: {} {cue} #{} mph {mph:.0} vol {v:.2} (side {lat:.1} m/s decel {decel:.1})", c.name, *h); } }
                    else if !want && *h > 0 { crate::sr2_sfx61::stop61(*h); *h = 0; }
                }
                // horn: player key (H, GUESSED binding) or an AI car blocked > 2 s by a car ahead honks 0.4-0.9 s, then waits 5-9 s (GUESSED)
                r.honk_cd = (r.honk_cd - dt).max(0.0);
                r.horn_t = (r.horn_t - dt).max(0.0);
                let honk_ai = !is_player && c.running && ext.blocked > 2.0 && r.honk_cd <= 0.0 && d < 60.0;
                let mut new_honk = None;
                if honk_ai { new_honk = Some(r.horn_t); }
                let want_horn = !e.horn.is_empty() && (ext.horn && is_player || r.horn_t > 0.0 || honk_ai);
                let (live, _) = crate::sr2_sfx61::veh_live73(r.horn_h);
                if want_horn && live { crate::sr2_sfx61::veh_set73(r.horn_h, r.engine_w, 1.0, 1.0); }
                else if want_horn && r.horn_h >= 0 { r.horn_h = crate::sr2_sfx61::veh73(None, &e.horn, r.engine_w, 1.0, 1.0, true).unwrap_or(-1); log::info!("vsnd87: {} HORN {} #{} ({})", c.name, e.horn, r.horn_h, if is_player { "player key" } else { "blocked" }); }
                else if !want_horn && r.horn_h > 0 { crate::sr2_sfx61::stop61(r.horn_h); r.horn_h = 0; }
                // doors: driver/passenger door opening from the jack77 / enter sequence -> retail open / close cue
                let door = ext.door.abs();
                if r.door <= 0.02 && door > 0.02 { let h = crate::sr2_sfx61::veh73(None, &e.door_open, r.engine_w, 1.0, 1.0, false).unwrap_or(0); log::info!("vsnd87: {} door OPEN {} #{h}", c.name, e.door_open); }
                if r.door > 0.15 && door <= 0.15 && door < r.door { let h = crate::sr2_sfx61::veh73(None, &e.door_close, r.engine_w, 1.0, 1.0, false).unwrap_or(0); log::info!("vsnd87: {} door CLOSE {} #{h}", c.name, e.door_close); r.door = 0.0; }
                if door > r.door || door <= 0.02 { r.door = door; }
                if new_honk.is_some() { let k = st.rnd(); let k2 = st.rnd(); let r = st.run.get_mut(&c.name).unwrap(); r.horn_t = 0.4 + 0.5 * k; r.honk_cd = 5.0 + 4.0 * k2; }
            }
            if st.log_t >= 2.0 && rank < MAX_ENG { log::info!("carfx73: {} {} d {d:.0} m running {} rpm sim {:.0} -> {rpm:.0} gear {} thr {:.2} v {:.1} hp {:.2}{layer_dbg}", c.name, c.kind, c.running, c.rpm, c.gear, c.throttle, c.vel.length(), st.run.get(&c.name).map_or(0.0, |r| r.hp)); } // vsnd87: re-borrow
            let (eng_w, hp, running) = { let r = st.run.get(&c.name).unwrap(); (r.engine_w, r.hp, c.running) }; // vsnd87: re-borrow
            if let Some((dv, dir)) = hit {
                let front = w(c, c.center + Vec3::new(0.0, 0.0, c.half.z * dir.dot(c.rot * Vec3::Z).signum()));
                let at = front + Vec3::Y * 0.1;
                st.impact(&c.name, at, -dir, dv, "speed change");
            }
            // --- effects (cards): exhaust, damage smoke, fire
            if sub("FX") && d < 120.0 {
                let r = st.run.get_mut(&c.name).unwrap();
                let speed = c.vel.length();
                if running && hp > 0.0 && d < 50.0 {
                    // car_exhaust (Fade_Distance 50): puffs at the rear under the gas tank side (GUESSED point / look)
                    r.exhaust_acc += dt * (5.0 + c.throttle.abs() * 14.0);
                    let gx = eng.as_ref().and_then(|e| e.gas_pt).map_or(c.half.x * 0.5, |g| g.x);
                    let ex = w(c, Vec3::new(gx.signum() * c.half.x.min(0.9) * 0.55, c.center.y - c.half.y + 0.22, c.center.z - c.half.z + 0.05));
                    let back = c.rot * Vec3::NEG_Z;
                    let mut n = 0;
                    while r.exhaust_acc >= 1.0 && n < 4 { r.exhaust_acc -= 1.0; n += 1; }
                    let thr = c.throttle.abs();
                    for _ in 0..n {
                        let j = st.rv(0.25);
                        let life = 0.7 + st.rnd() * 0.6;
                        let a = 0.10 + 0.12 * thr;
                        st.parts.push(Part { pos: ex, vel: back * (0.8 + thr * 1.2) + c.vel * 0.6 + j + Vec3::Y * 0.15, age: 0.0, life, s0: 0.06, s1: 0.32 + thr * 0.2, col: [0.62, 0.62, 0.64, a], add: false, beam: false, lit: true, rise: 0.25 });
                    }
                }
                // CarDamage-Smoke / CarDamage-Fire by hit points (GUESSED thresholds 0.5 smoke, 0.25 black smoke, 0.1 fire)
                let r = st.run.get_mut(&c.name).unwrap();
                if hp < 0.5 {
                    let rate = if hp < 0.25 { 16.0 } else { 7.0 } + speed * 0.2;
                    r.smoke_acc += dt * rate;
                    let mut n = 0;
                    while r.smoke_acc >= 1.0 && n < 6 { r.smoke_acc -= 1.0; n += 1; }
                    let dark = hp < 0.25;
                    for _ in 0..n {
                        let j = st.rv(0.3);
                        let life = 1.6 + st.rnd() * 1.4;
                        let g = if dark { 0.12 + st.rnd() * 0.06 } else { 0.72 + st.rnd() * 0.1 };
                        let up = 0.9 + st.rnd() * 0.6;
                        st.parts.push(Part { pos: eng_w + Vec3::Y * 0.35 + j * 0.5, vel: Vec3::Y * up + c.vel * 0.3 + j, age: 0.0, life, s0: 0.25, s1: if dark { 1.6 } else { 1.2 }, col: [g, g, g * 1.02, if dark { 0.55 } else { 0.35 }], add: false, beam: false, lit: true, rise: 0.4 });
                    }
                }
                if hp < 0.1 {
                    for _ in 0..3 {
                        let j = st.rv(0.35);
                        let life = 0.35 + st.rnd() * 0.35;
                        let k = 0.7 + st.rnd() * 0.6;
                        st.parts.push(Part { pos: eng_w + Vec3::Y * 0.3 + Vec3::new(j.x, 0.0, j.z), vel: Vec3::Y * (1.6 + k * 0.7) + c.vel * 0.5, age: 0.0, life, s0: 0.35, s1: 0.12, col: [5.0 * k, 1.9 * k, 0.35 * k, 1.0], add: true, beam: false, lit: false, rise: 0.8 });
                    }
                }
            }
            // damage loops: CarDamage-Smoke ambient SFX_STEAM_SM, CarDamage-Fire ambient SFX_FIRE_LRG
            if sub("AUDIO") {
                let r = st.run.get_mut(&c.name).unwrap();
                let want_smoke = hp < 0.5 && hp >= 0.1 && d < 60.0;
                let want_fire = hp < 0.1 && d < 80.0;
                for (want, h, cue) in [(want_smoke, &mut r.smoke_h, "SFX_STEAM_SM"), (want_fire, &mut r.fire_h, "SFX_FIRE_LRG")] {
                    let (live, _) = crate::sr2_sfx61::veh_live73(*h);
                    if want && !live && *h >= 0 { *h = crate::sr2_sfx61::veh73(None, cue, eng_w, 0.8, 1.0, true).unwrap_or(-1); log::info!("carfx73: {} damage loop {cue} #{h}", c.name); }
                    else if want && live { crate::sr2_sfx61::veh_set73(*h, eng_w, 0.8, 1.0); }
                    else if !want && *h > 0 { crate::sr2_sfx61::stop61(*h); *h = 0; }
                }
            }
        }
        if st.log_t >= 2.0 { st.log_t = 0.0; } else { st.log_t += dt; }
        // cars gone: stop their sounds
        let gone: Vec<String> = st.run.iter().filter(|(_, r)| !r.seen).map(|(n, _)| n.clone()).collect();
        for n in gone {
            if let Some(r) = st.run.remove(&n) {
                for h in r.layers.iter().chain([r.fire_h, r.smoke_h, r.tire_h, r.skid_h, r.horn_h].iter()) { if *h > 0 { crate::sr2_sfx61::stop61(*h); } } // vsnd87: + tyre / skid / horn
                log::info!("carfx73: {n} gone -> sounds stopped");
            }
        }
        // particles
        for p in st.parts.iter_mut() {
            p.age += dt;
            p.vel.y += p.rise * dt;
            if !p.beam { p.vel *= (1.0 - 1.2 * dt).max(0.0); }
            p.pos += p.vel * dt;
        }
        st.parts.retain(|p| p.age < p.life);
        if st.parts.len() > 1500 { let k = st.parts.len() - 1500; st.parts.drain(..k); }
        st.cards.clear();
        for p in &st.parts {
            let k = p.age / p.life;
            let size = p.s0 + (p.s1 - p.s0) * k;
            let fade = if p.add { 1.0 - k } else { (k * 6.0).min(1.0) * (1.0 - k) };
            let col = if p.add { [p.col[0] * fade, p.col[1] * fade, p.col[2] * fade, 1.0] } else { [p.col[0], p.col[1], p.col[2], p.col[3] * fade] };
            let axis = if p.beam { p.vel * 0.035 } else { Vec3::ZERO };
            st.cards.push(sr_render::ParticleCard { pos: p.pos, axis, size, rotation: p.age * 0.7, colour: col, additive: p.add, soft: true, lit: p.lit, ..Default::default() });
        }
        // light casts: fire flicker (CarDamage-Fire)
        st.lights.clear();
        if sub("LIGHT") {
            let t = st.t;
            let fires: Vec<Vec3> = st.run.values().filter(|r| r.hp < 0.1).map(|r| r.engine_w).collect();
            for f in fires { let fl = 0.8 + 0.2 * (t * 23.0).sin() * (t * 7.3).cos(); st.lights.push((f + Vec3::Y * 0.8, Vec3::new(1.0, 0.5, 0.15) * 2.5 * fl, 7.0, 1.0)); }
        }
    });
}

/// sr2_door61 GATE72 (esc72): a car rammed a gate leaf at `speed` m/s near `at` (engine space) -> crash sound + sparks + damage.
pub(crate) fn ram73(at: Vec3, speed: f32) {
    with(|st| {
        let near = st.run.iter().map(|(n, r)| (n.clone(), (r.pos - at).length(), r.rot)).filter(|x| x.1 < 6.0).min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((n, _, q)) = near {
            let fwd = q * Vec3::Z;
            let p = st.run[&n].pos + fwd * 2.3 + Vec3::Y * 0.2;
            st.impact(&n, p, fwd, speed.max(6.5) * 0.8, "gate ram");
        }
    });
}

/// sr2_marker66: this frame's vehicle effect cards (exhaust, smoke, fire, sparks).
pub(crate) fn cards73() -> Vec<sr_render::ParticleCard> { if !sub("FX") { return Vec::new(); } with(|st| st.cards.clone()).unwrap_or_default() }

/// ride76 SELF76 marker added to a light-bar cast's intensity in `add` (stripped before upload).
const SELF76: f32 = 100.0;

/// sr2light62 (after its lamp pick, `n` slots used): police light bar + fire light casts into free / farthest slots.
/// Light bar casts come from sr2_esc67's lit lamp cards (red / blue, colour >= 3): one light per colour per car (GUESSED
/// radius 9 m, retail siren effect light not decoded).
pub(crate) fn lights73(out: &mut [sr_render::PointLight; sr_render::PointLight::MAX], spots: &mut [sr_render::SpotCone; sr_render::PointLight::MAX], tags: &mut [sr_render::LightTag60; sr_render::PointLight::MAX], n: usize, eye: Vec3) {
    if !sub("LIGHT") { return; }
    let mut add: Vec<(Vec3, Vec3, f32, f32)> = with(|st| st.lights.clone()).unwrap_or_default();
    // light bar: cluster the lit red / blue lamp cards within 1.6 m
    let mut cl: Vec<(Vec3, u32, u8)> = Vec::new();
    // ride76 LBAR76: lit lamps straight from esc67 (the card-colour test below lost every lamp once LBAR75 dimmed the cards)
    let lamps: Vec<(Vec3, u8)> = if crate::sr2_esc67::lbar76() { crate::sr2_esc67::casts76() } else {
        crate::sr2_esc67::cards().into_iter().filter_map(|c| {
            let col = c.colour;
            let kind = if col[0] >= 3.0 && col[2] < 1.0 { 0u8 } else if col[2] >= 3.0 && col[0] < 1.0 { 1 } else { return None };
            Some((c.pos, kind))
        }).collect()
    };
    for (pos, kind) in lamps {
        if (pos - eye).length() > 80.0 { continue; }
        match cl.iter_mut().find(|x| x.2 == kind && (x.0 / x.1 as f32 - pos).length() < 1.6) { Some(x) => { x.0 += pos; x.1 += 1; } None => cl.push((pos, 1, kind)) }
    }
    for (sum, k, kind) in cl {
        // ride76 LBAR76: cast point 1.2 m over the bar (was 0.25 m): from just over the roof the light reached the up-facing
        // inner rim barrels / wheel arches of its own car at ~1.5 m (no shadows) -> pink-glowing rims (job 9144 f_29). GUESSED.
        let p = sum / k as f32 + Vec3::Y * if crate::sr2_esc67::lbar76() { 1.2 } else { 0.25 };
        let col = if kind == 0 { Vec3::new(1.0, 0.08, 0.05) } else { Vec3::new(0.08, 0.2, 1.0) };
        add.push((p, col * if crate::sr2_esc67::lbar75() { 1.0 } else { 1.5 }, 9.0, if crate::sr2_esc67::lbar76() { 1.0 + SELF76 } else { 1.0 })); // ride75 LBAR75: ground cast 1.5 -> 1.0 (job 9143: whole yard red/blue) // coord74: light bar cast x3 too strong (carfx73 shots) -> 1.5
    }
    if add.is_empty() { return; }
    add.sort_by(|a, b| (a.0 - eye).length().total_cmp(&(b.0 - eye).length()));
    let max = sr_render::PointLight::MAX;
    let mut slot = n.min(max);
    let mut used = 0;
    static LOG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    for (p, c, r, i) in add.into_iter().take(8) {
        // free slots first, then replace the last (farthest-sorted not guaranteed: the end of the lamp list)
        let s = if slot < max { slot += 1; slot - 1 } else { max - 1 - used };
        // ride76 SELF76: light-bar casts carry intensity 1 + SELF76 as a marker -> common.wgsl self-occluder (R 2.7 m, the
        // car body / rims within it get no cast; drop 2.65 m = 1.2 m lift + ~1.45 m roof). GUESSED sizes.
        let (i, dir, drop) = if i > SELF76 * 0.5 { (i - SELF76, Vec3::new(0.0, -2.7 / 20.0, 0.0), 2.65) } else { (i, Vec3::ZERO, 1.0) };
        out[s] = sr_render::PointLight { position: p, color: c, radius: r, intensity: i };
        spots[s] = sr_render::SpotCone { direction: dir, cos_inner: 2.0, cos_outer: drop, start: 0.5 };
        tags[s] = sr_render::LightTag60 { position: p, group: 3, excl: 0, start: -1.0 };
        used += 1;
    }
    if LOG.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 300 == 0 { log::info!("carfx73: {used} vehicle light casts (lamp slots {n})"); }
}

#[cfg(test)]
mod tests87 {
    /// vsnd87: retail tyre / horn / door foley data + vehicle cue names (cargo test vsnd87_probe -- --ignored --nocapture).
    #[test]
    #[ignore]
    fn vsnd87_probe() {
        fn dump(e: &sr_formats::sr2_tables::XElem, d: usize, out: &mut String) {
            let t = e.text().trim();
            out.push_str(&format!("{}{}{}\n", "  ".repeat(d), e.name, if t.is_empty() { String::new() } else { format!("={t}") }));
            for c in &e.children { dump(c, d + 1, out); }
        }
        let i = super::inst().expect("install");
        for t in ["foley_tires", "foley_horns", "foley_horn", "vehicle_horns", "foley_vehicle", "foley_doors", "foley_door", "foley_collision", "foley_skids", "foley_vehicle_misc"] {
            match i.xtbl(t) {
                Ok(x) => { let mut s = String::new(); for r in x.records().iter().take(40) { dump(r, 0, &mut s); } println!("vsnd87x {t}: {} records\n{}", x.records().len(), s.lines().take(400).collect::<Vec<_>>().join("\n")); }
                Err(e) => println!("vsnd87x {t}: ERR {e}"),
            }
        }
        let v = crate::sr2_audio::Sr2Voice::open().unwrap();
        let mut banks: Vec<_> = v.idx.banks.keys().cloned().collect();
        banks.sort();
        println!("vsnd87b banks: {banks:?}");
        for b in &banks {
            if b.starts_with("SR2_VOC") || b.starts_with("SR2_CUT") { continue; }
            let mut n: Vec<&String> = v.idx.banks[b].keys().filter(|n| { let u = n.to_ascii_uppercase(); ["SKID", "HORN", "TIRE", "TYRE", "SCREECH", "DOOR", "OPEN", "CLOSE", "SHIFT", "GEAR", "SQUEAL", "ROLL", "_WA"].iter().any(|k| u.contains(k)) }).collect();
            n.sort();
            if !n.is_empty() { println!("vsnd87b {b}: {n:?}"); }
        }
    }
}
