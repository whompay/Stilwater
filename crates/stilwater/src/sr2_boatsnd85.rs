// SPDX-License-Identifier: Apache-2.0
//! boatsnd85: retail SR2 boat / heli audio for the tss01 boat chase (USER s85 19:05: "there's no sound from the engine or the water lol.
//! Just the sirens and gunshots pretty much"). STILWATER_BOATSND85=0 = old (silent boats / helis).
//!
//! WHY IT WAS SILENT: the only SR2 vehicle audio (sr2_carfx73) runs for sr2_missionveh65 physics cars. Boats and helis have no wheel
//! hubs -> veh65 leaves them to sr2_flow62 (path-driven by sr2_mission, drawn only) -> nobody ever started their engine cues.
//!
//! RETAIL DATA (VERIFIED, SR2 PC install):
//! - `<kind>_veh.xtbl` Foley/Engine = engine family (boat_yacht02 -> BOAT_YACHT01, boat_speed01 -> BOAT_SPEED01, heli -> HELI_POLICE01 ..).
//! - foley_engine.xtbl Engine_Foley layers (BOAT_YACHT01_1000/_3000, BOAT_SPEED01_1000/_3000/_5000, HELI_POLICE01_1000/_2000) + EngineStart/Off,
//!   cues in audio.vpp_pc `<family>.xsb/.xwb`; `<FAMILY>.engine_foley` rpm/volume/pitch knots per layer.
//! - foley.xtbl per cue Vol / MinDist / MaxDist (BOAT_YACHT01_* 0.90 5..100 m, BOAT_SPEED01_* 0.75 5..100, HELI_POLICE01_* 0.95 80..600).
//! - Water rush = the boat's "tire" foley: foley_tires.xtbl Yacht_Water / Regboat_Water (material Water, MPH -> volume knots),
//!   foley.xtbl YACHT_WATER / REGBOAT_WATER (Vehicle Sfx Streaming, Per-Material -> cue <NAME>_WA, Vol 1.0, 15..50 m).
//! - audio_constants.xtbl DrivingSettings: EngineDesiredVolumeScale 0.60 (player's vehicle), NPC_EngineVolumeScale 0.55 (surface),
//!   NPC_EngineVolumeScaleAir 1.0, NoAccelerationVolumeScale 0.55, EngineFadeInTime 650 ms.
//! - Sea ambience cues exist in the Ambients bank (AMB_AT_SEA_LT/MED/HVY, AMB_EXT_HULL_WATER_01/02, AMB_EXT_WATER_LAP_LITE_1..5).
//! GUESSED (marked): rpm from the path speed (no boat engine sim), vmax per kind, splash timing, sea-bed volume, ambience choice.

use glam::{Quat, Vec3};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let v = std::env::var("STILWATER_BOATSND85").map_or(true, |v| v.trim() != "0");
        log::info!("boatsnd85: boat / heli engine + water audio {} (STILWATER_BOATSND85=0 = off)", if v { "on" } else { "off" });
        v
    })
}

fn inst() -> Option<&'static sr_formats::sr2_tables::Sr2Install> {
    static I: OnceLock<Option<sr_formats::sr2_tables::Sr2Install>> = OnceLock::new();
    I.get_or_init(sr_formats::sr2_tables::Sr2Install::find_default).as_ref()
}

/// retail foley.xtbl (Vol, MinDist, MaxDist) by cue name (uppercase).
fn foley() -> &'static HashMap<String, (f32, f32, f32)> {
    static F: OnceLock<HashMap<String, (f32, f32, f32)>> = OnceLock::new();
    F.get_or_init(|| {
        let mut m = HashMap::new();
        if let Some(i) = inst() && let Ok(x) = i.xtbl("foley") {
            for r in x.records() { if let Some(n) = r.str("Name") { m.insert(n.to_ascii_uppercase(), (r.f32("Vol").unwrap_or(1.0), r.f32("MinDist").unwrap_or(5.0), r.f32("MaxDist").unwrap_or(100.0))); } }
        }
        m
    })
}

#[derive(Default, Debug, Clone)]
struct Data {
    family: String,
    /// (cue, knots (rpm, vol, pitch offset), retail foley Vol, (min, max) m)
    layers: Vec<(String, Vec<(f32, f32, f32)>, f32, (f32, f32))>,
    start: String,
    rpm_lo: f32,
    rpm_hi: f32,
    /// water "tire" cue, (mph, vol) knots, foley Vol, dist
    water: Option<(String, Vec<(f32, f32)>, f32, (f32, f32))>,
    engine_pt: Option<Vec3>,
    splash_pt: Option<Vec3>,
    air: bool,
    vmax: f32,
}

fn parse_tire(t: &sr_formats::sr2_tables::Xtbl, name: &str) -> Option<(String, Vec<(f32, f32)>)> {
    let r = t.get(name)?;
    let cue = r.str("Tire_Foley/Foley_Name")?.to_ascii_uppercase();
    let mut knots = Vec::new();
    let mut mph: Option<f32> = None;
    r.walk(&mut |e, _| {
        if e.name.eq_ignore_ascii_case("MPH") { mph = e.text().parse().ok(); }
        if e.name.eq_ignore_ascii_case("Volume") && let (Some(m), Ok(v)) = (mph.take(), e.text().parse::<f32>()) { knots.push((m, v)); }
    });
    Some((cue, knots))
}

/// CPU (thread): retail audio data of one vehicle kind.
fn load(kind: &str) -> Data {
    let mut d = Data { air: kind.contains("heli"), ..Default::default() };
    let Some(inst) = inst() else { log::warn!("boatsnd85: {kind}: no SR2 install"); return d };
    let mut dump = Vec::new();
    let mut tire_hint = String::new();
    for t in [format!("{kind}_veh"), kind.to_string()] {
        let Ok(x) = inst.xtbl(&t) else { continue };
        for r in x.records() {
            r.walk(&mut |e, _| {
                let l = e.name.to_ascii_lowercase();
                let tx = e.text();
                if !tx.is_empty() && ["foley", "engine", "tire", "speed", "water", "sound"].iter().any(|k| l.contains(k)) && dump.len() < 40 { dump.push(format!("{}={}", e.name, tx)); }
                if tx.to_ascii_lowercase().ends_with("_water") { tire_hint = tx.to_string(); }
                if d.vmax == 0.0 && (l == "maximum_speed" || l == "max_speed" || l == "top_speed") && let Ok(v) = tx.parse::<f32>() && v > 1.0 { d.vmax = v * 0.447; } // mph -> m/s (GUESSED unit)
            });
            if d.family.is_empty() && let Some(f) = r.str("Foley/Engine") { d.family = f.trim().to_string(); }
        }
        if !d.family.is_empty() { break; }
    }
    log::info!("boatsnd85: {kind}: retail fields {{{}}}", dump.join(", "));
    if d.family.is_empty() { log::warn!("boatsnd85: {kind}: no Foley/Engine -> no engine"); }
    if !d.family.is_empty() && let Ok(fe) = inst.xtbl("foley_engine") && let Some(r) = fe.get(&d.family) {
        let cues: Vec<String> = r.child("Engine_Foleys").map(|l| l.children.iter().filter_map(|c| c.str("Layer").map(|s| s.trim().to_ascii_uppercase())).collect()).unwrap_or_default();
        d.start = r.str("EngineStart").unwrap_or("").trim().to_ascii_uppercase();
        let curves = inst.read(&format!("{}.engine_foley", d.family)).map(|b| crate::heli::parse_engine_foley(&String::from_utf8_lossy(&b))).unwrap_or_default();
        for (k, c) in cues.iter().enumerate() {
            let nom: f32 = c.rsplit('_').next().and_then(|x| x.parse().ok()).unwrap_or(1000.0);
            let curve = curves.get(k).filter(|c| !c.is_empty()).cloned().unwrap_or_else(|| vec![(nom * 0.5, 0.6, -0.5), (nom, 0.8, 0.0), (nom * 2.0, 0.8, 1.0)]);
            let (fv, a, b) = foley().get(c).copied().unwrap_or((0.8, 5.0, 100.0));
            d.layers.push((c.clone(), curve, fv, (a, b)));
        }
        // GUESSED working range: retail knots run 0..10000+ (layers flat past ~7000); idle 800 (first non-zero knot of the
        // upper layers) .. 6500 (SR2 boat engine sim / redline not decoded)
        d.rpm_lo = 800.0;
        d.rpm_hi = 6500.0;
        log::info!("boatsnd85: {kind}: engine {} layers {:?} start {} engine_foley curves {} rpm {:.0}..{:.0} foley {:?}", d.family, cues, d.start, curves.len(), d.rpm_lo, d.rpm_hi,
            d.layers.iter().map(|l| (l.2, l.3)).collect::<Vec<_>>());
        for (c, k, _, _) in &d.layers { log::info!("boatsnd85: {} knots {:?}", c, k.iter().map(|x| format!("{:.0}:{:.2}/{:+.2}", x.0, x.1, x.2)).collect::<Vec<_>>()); }
    } else if !d.family.is_empty() { log::warn!("boatsnd85: engine {} not in foley_engine.xtbl", d.family); }
    if !d.air && let Ok(ft) = inst.xtbl("foley_tires") {
        let name = if !tire_hint.is_empty() { tire_hint.clone() } else if kind.contains("yacht") { "Yacht_Water".into() } else { "Regboat_Water".into() };
        if let Some((cue, knots)) = parse_tire(&ft, &name) {
            let (fv, a, b) = foley().get(&cue).copied().unwrap_or((1.0, 15.0, 50.0));
            log::info!("boatsnd85: {kind}: water tire {name} -> {cue}_WA (Water material) knots mph:vol {knots:?} foley vol {fv} dist {a}..{b}{}", if tire_hint.is_empty() { " (tire set by kind name GUESSED)" } else { "" });
            d.water = Some((format!("{cue}_WA"), knots, fv, (a, b)));
        }
    }
    if let Ok(v) = sr_formats::sr2_vehicle::load_sr2_vehicle_from(inst, kind) {
        let pt = |n: &str| v.points.iter().find(|p| p.name.eq_ignore_ascii_case(n)).map(|p| Vec3::new(-p.pos[0], p.pos[1], p.pos[2]));
        d.engine_pt = pt("engine").or_else(|| pt("exhaust"));
        d.splash_pt = pt("splash_front");
        log::info!("boatsnd85: {kind}: points engine {:?} splash_front {:?}", d.engine_pt, d.splash_pt);
    }
    if d.vmax <= 0.0 { d.vmax = if d.air { 35.0 } else if kind.contains("yacht") { 18.0 } else { 26.0 }; } // GUESSED m/s
    d
}

fn interp3(t: &[(f32, f32, f32)], x: f32) -> (f32, f32) {
    if t.is_empty() { return (0.0, 0.0); }
    if x <= t[0].0 { return (t[0].1, t[0].2); }
    for k in t.windows(2) { if x <= k[1].0 { let a = (x - k[0].0) / (k[1].0 - k[0].0).max(1.0); return (k[0].1 + (k[1].1 - k[0].1) * a, k[0].2 + (k[1].2 - k[0].2) * a); } }
    let l = t[t.len() - 1];
    (l.1, l.2)
}
fn interp2(t: &[(f32, f32)], x: f32) -> f32 { let t3: Vec<(f32, f32, f32)> = t.iter().map(|k| (k.0, k.1, 0.0)).collect(); interp3(&t3, x).0 }

// ---- runtime ---------------------------------------------------------------------------------------------------------

/// retail audio_constants DrivingSettings (VERIFIED values)
const PLAYER_ENG: f32 = 0.60;
const NPC_ENG: f32 = 0.55;
const NPC_ENG_AIR: f32 = 1.0;
const NO_ACCEL: f32 = 0.55;
const FADE_IN: f32 = 0.65;
/// GUESSED overall boat-audio gain 0.4 (mix sanity, job 10704: 0.5 put the bed at the siren level; XACT categories give no hint -
/// every SR2 cue incl. engines / sirens / guns / voice is category 1 of saintsrow.xgs, retail mixes in-engine);
/// QA STILWATER_BOATSND85_GAIN=<x>.
fn gain() -> f32 {
    static G: OnceLock<f32> = OnceLock::new();
    *G.get_or_init(|| std::env::var("STILWATER_BOATSND85_GAIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.4))
}
/// GUESSED budget: nearest N boats / helis with engines.
const MAX_VEH: usize = 8;
/// GUESSED mix caps (retail XACT engine instance limits not decoded): nearest N enemy boats / helis get engines.
const MAX_BOATS: usize = 3;
const MAX_HELIS: usize = 2;
/// GUESSED sea bed level (2D, Ambient bus) while riding a boat.
const SEA_VOL: f32 = 0.35;
const SEA_CUES: [&str; 4] = ["AMB_AT_SEA_LT", "AMB_AT_SEA_MED", "AMB_EXT_WATER_LAP_LITE_1", "AMB_EXT_HARBOR_LAPPING_1"];

#[derive(Default)]
struct Run {
    layers: Vec<i64>,
    water: i64,
    vel: Vec3,
    last: Option<Vec3>,
    speed: f32,
    accel: f32,
    fade: f32,
    rpm: f32,
    splash_t: f32,
    seen: bool,
    started: bool,
}

struct St {
    tx: Sender<(String, Data)>,
    rx: Receiver<(String, Data)>,
    data: HashMap<String, Option<Arc<Data>>>,
    run: HashMap<String, Run>,
    sea: i64,
    sea_k: usize,
    active: bool,
    log_t: f32,
    rng: u64,
    why: String,
}
static ST: Mutex<Option<St>> = Mutex::new(None);

impl St {
    fn rnd(&mut self) -> f32 { self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17; (self.rng % 10_000) as f32 / 10_000.0 }
    fn data(&mut self, kind: &str) -> Option<Arc<Data>> {
        while let Ok((k, d)) = self.rx.try_recv() { self.data.insert(k, Some(Arc::new(d))); }
        let k = kind.to_ascii_lowercase();
        if !self.data.contains_key(&k) {
            self.data.insert(k.clone(), None);
            let tx = self.tx.clone();
            let kk = k.clone();
            let _ = std::thread::Builder::new().name("boatsnd85-load".into()).spawn(move || { let d = load(&kk); let _ = tx.send((kk, d)); });
        }
        self.data.get(&k).cloned().flatten()
    }
    fn stop_run(r: &mut Run) {
        for h in r.layers.drain(..) { if h > 0 { crate::sr2_sfx61::stop61(h); } }
        if r.water > 0 { crate::sr2_sfx61::stop61(r.water); }
        r.water = 0;
        r.started = false;
        r.fade = 0.0;
    }
    fn stop_all(&mut self, why: &str) {
        let n = self.run.len();
        for r in self.run.values_mut() { Self::stop_run(r); }
        self.run.clear();
        if self.sea > 0 { crate::sr2_sfx61::stop61(self.sea); }
        self.sea = 0;
        if self.active { log::info!("boatsnd85: OFF ({why}) - stopped {n} vehicles + sea bed"); }
        self.active = false;
    }
}

/// sr2_map update (every frame, after frame61): engine / water / heli rotor loops of the mission boats + helis, sea bed.
/// `live` = gameplay (no cutscene playing, no creator). Camera = listener (engine space).
pub(crate) fn frame85(io: Option<&crate::sr2_mission::Io>, cam: Vec3, live: bool, dt: f32) {
    if !on() { return; }
    let mut g = ST.lock().unwrap_or_else(|e| e.into_inner());
    let st = g.get_or_insert_with(|| { let (tx, rx) = channel(); St { tx, rx, data: HashMap::new(), run: HashMap::new(), sea: 0, sea_k: 0, active: false, log_t: 0.0, rng: 0x85b0_a7, why: String::new() } });
    let dt = dt.clamp(0.0, 0.1);
    // gate: riding a boat in a running mission, gameplay camera (stops at MISSION COMPLETE / cutscenes / on foot)
    let mine = io.and_then(|io| io.player_veh.as_ref().map(|p| p.to_ascii_lowercase()));
    let why = match io {
        None => "no mission",
        Some(_) if !live => "cutscene / creator",
        Some(io) if io.ended.is_some() => "mission ended",
        Some(io) if io.cutscene_running => "mission cutscene",
        Some(io) if !mine.as_ref().is_some_and(|m| io.vehicles.get(m).is_some_and(|v| v.shown && v.kind.to_ascii_lowercase().starts_with("boat"))) => "player not on a boat",
        _ => "",
    };
    if !why.is_empty() {
        if st.active || st.why != why { st.stop_all(why); st.why = why.to_string(); }
        return;
    }
    let io = io.unwrap();
    if !st.active { log::info!("boatsnd85: ON (player rides {:?})", mine); st.active = true; st.why.clear(); }
    for r in st.run.values_mut() { r.seen = false; }
    let mut list: Vec<(f32, String, Vec3, f32)> = io.vehicles.iter().filter(|(_, v)| v.shown && !v.destroyed && { let k = v.kind.to_ascii_lowercase(); k.starts_with("boat") || k.starts_with("heli") })
        .map(|(n, v)| { let p = Vec3::new(-v.pos.x, v.pos.y, v.pos.z); ((p - cam).length(), n.clone(), p, v.yaw) }).collect();
    list.sort_by(|a, b| a.0.total_cmp(&b.0));
    let log_now = st.log_t >= 2.0;
    let mut dbg = Vec::new();
    let (mut nb, mut nh) = (0usize, 0usize);
    for (rank, (d, name, p, yaw)) in list.into_iter().enumerate() {
        let v = &io.vehicles[&name];
        let Some(data) = st.data(&v.kind) else { continue };
        let is_mine = mine.as_deref() == Some(name.as_str());
        let r = st.run.entry(name.clone()).or_default();
        r.seen = true;
        // speed from the script motion (smoothed ~0.35 s); teleports ignored
        if let Some(l) = r.last && dt > 1e-4 {
            let raw = (p - l) / dt;
            if raw.length() < 90.0 { let raw = if data.air { raw } else { Vec3::new(raw.x, 0.0, raw.z) }; let k = (dt / 0.35).min(1.0); r.vel += (raw - r.vel) * k; }
        }
        r.last = Some(p);
        let sp = r.vel.length();
        let acc = (sp - r.speed) / dt.max(1e-3);
        r.accel += (acc - r.accel) * (dt / 0.5).min(1.0);
        r.speed = sp;
        let running = data.air || v.moving || sp > 0.5 || !v.riders.is_empty();
        let capped = if is_mine { false } else if data.air { nh += 1; nh > MAX_HELIS } else { nb += 1; nb > MAX_BOATS };
        let range = if data.air { data.layers.first().map_or(300.0, |l| l.3.1.min(400.0)) } else { 120.0 };
        if !(running && !capped && rank < MAX_VEH && d < range) { if r.started { Self_stop(r); } continue; }
        let rot = Quat::from_rotation_y(-yaw);
        let ep = p + rot * data.engine_pt.unwrap_or(Vec3::new(0.0, 0.5, -2.0));
        let s = (sp / data.vmax).clamp(0.0, 1.0);
        // GUESSED rpm: path speed -> rpm range of the retail knots (helis: rotor near constant, a little more with speed)
        let f = if data.air { 0.55 + 0.35 * s } else { 0.08 + 0.80 * s.powf(0.8) + if r.accel > 0.4 { 0.08 } else { 0.0 } };
        let target = data.rpm_lo + (data.rpm_hi - data.rpm_lo) * f.clamp(0.0, 1.0);
        if r.rpm < 1.0 { r.rpm = target; }
        r.rpm += (target - r.rpm) * (dt * 3.0).min(1.0);
        r.fade = (r.fade + dt / FADE_IN).min(1.0);
        let scale = if is_mine { PLAYER_ENG } else if data.air { NPC_ENG_AIR } else { NPC_ENG };
        let noacc = if !data.air && (r.accel < -0.3 || sp < 0.5) { NO_ACCEL } else { 1.0 };
        if !r.started {
            r.started = true;
            log::info!("boatsnd85: {name} {} engine {} ({} layers) at {d:.0} m speed {sp:.1} mine {is_mine}", v.kind, data.family, data.layers.len());
        }
        if r.layers.len() != data.layers.len() { r.layers = vec![0; data.layers.len()]; }
        let mut ld = String::new();
        for (li, (cue, curve, fv, (a, b))) in data.layers.iter().enumerate() {
            let (kv, off) = interp3(curve, r.rpm);
            let vol = kv * fv * scale * noacc * r.fade * gain();
            let pitch = 1.0 + off;
            // the player's own boat: retail plays it 2D at EngineDesiredVolumeScale -> keep it near full by a wide min distance
            let dist = if is_mine { (a.max(15.0), b.max(100.0)) } else { (*a, *b) };
            let h = r.layers[li];
            if crate::sr2_sfx61::veh_live73(h).0 { crate::sr2_sfx61::set85(h, Some(ep), vol, pitch); }
            else if h >= 0 {
                r.layers[li] = crate::sr2_sfx61::play85(Some(&data.family), cue, Some(ep), vol, pitch, true, false, Some(dist)).unwrap_or(0);
                if r.layers[li] > 0 { log::info!("boatsnd85: {name} layer {cue} #{} rpm {:.0} vol {vol:.2} pitch {pitch:.2} dist {:.0}..{:.0}", r.layers[li], r.rpm, dist.0, dist.1); }
            }
            if h > 0 && crate::sr2_sfx61::veh_bad73(h) { crate::sr2_sfx61::stop61(h); r.layers[li] = -1; log::warn!("boatsnd85: {name} layer {cue}: decode failed -> off"); }
            ld += &format!(" {cue} v{vol:.2} p{pitch:.2}");
        }
        // water rush (retail tire foley on material Water, MPH knots)
        if let Some((cue, knots, fv, (a, b))) = data.water.as_ref() {
            let mph = sp * 2.237;
            let vol = interp2(knots, mph) * fv * r.fade * gain();
            let pitch = 0.92 + 0.16 * s; // GUESSED slight rise with speed
            let wp = p + Vec3::Y * 0.3;
            let dist = if is_mine { (a.max(15.0), *b) } else { (*a, *b) };
            if crate::sr2_sfx61::veh_live73(r.water).0 { crate::sr2_sfx61::set85(r.water, Some(wp), vol, pitch); }
            else if r.water >= 0 {
                r.water = crate::sr2_sfx61::play85(None, cue, Some(wp), vol, pitch, true, false, Some(dist)).unwrap_or(0);
                if r.water > 0 { log::info!("boatsnd85: {name} water {cue} #{} mph {mph:.0} vol {vol:.2}", r.water); }
            }
            if r.water > 0 && crate::sr2_sfx61::veh_bad73(r.water) { crate::sr2_sfx61::stop61(r.water); r.water = -1; log::warn!("boatsnd85: {name} water {cue}: decode failed -> off"); }
            ld += &format!(" {cue} v{vol:.2}");
        }
        // bow splashes at speed (GUESSED timing: retail splash effect sounds not decoded) - retail SFX_SPLASH / SFX_SPLASH_LG
        if !data.air && sp > 4.0 && d < 45.0 {
            r.splash_t -= dt;
            if r.splash_t <= 0.0 {
                let big = s > 0.6;
                let bow = p + rot * data.splash_pt.unwrap_or(Vec3::new(0.0, 0.3, 4.0));
                let k = 0.5 + 0.5 * s;
                let (cue, fv, a, b) = if big { ("SFX_SPLASH_LG", 0.75, 5.0, 60.0) } else { ("SFX_SPLASH", 0.5, 1.0, 30.0) };
                let _ = crate::sr2_sfx61::play85(None, cue, Some(bow), fv * k * gain() * if is_mine { 0.8 } else { 1.0 }, 0.9 + 0.2 * k, false, false, Some((a, b)));
                let _ = name;
                r.splash_t = -1.0; // re-armed below (needs st.rnd)
            }
        }
        if log_now && rank < 6 { dbg.push(format!("{name} {} d {d:.0} spd {sp:.1} acc {:.1} rpm {:.0} mine {is_mine}{ld}", v.kind, r.accel, r.rpm)); }
    }
    // re-arm splash timers
    let names: Vec<String> = st.run.iter().filter(|(_, r)| r.splash_t < 0.0).map(|(n, _)| n.clone()).collect();
    for n in names { let x = st.rnd(); if let Some(r) = st.run.get_mut(&n) { let s = (r.speed / 20.0).clamp(0.0, 1.0); r.splash_t = (2.0 + 4.0 * x) * (1.6 - s); } } // GUESSED: ~2-6 s apart (10705: 166 splashes / 100 s incl. gun79 hits = too busy)
    // vehicles gone / out of range: stop
    for r in st.run.values_mut() { if !r.seen && r.started { Self_stop(r); } }
    st.run.retain(|_, r| r.seen || r.started);
    // sea bed (2D, Ambient bus)
    if st.sea_k < SEA_CUES.len() {
        let mine_sp = mine.as_ref().and_then(|m| st.run.get(m)).map_or(0.0, |r| r.speed);
        let vol = gain() * SEA_VOL * (0.6 + 0.4 * (mine_sp / 15.0).clamp(0.0, 1.0));
        if crate::sr2_sfx61::veh_live73(st.sea).0 { crate::sr2_sfx61::set85(st.sea, None, vol, 1.0); }
        else { st.sea = crate::sr2_sfx61::play85(None, SEA_CUES[st.sea_k], None, vol, 1.0, true, true, None).unwrap_or(0); if st.sea > 0 { log::info!("boatsnd85: sea bed {} #{} vol {vol:.2}", SEA_CUES[st.sea_k], st.sea); } else { st.sea_k += 1; } }
        if st.sea > 0 && crate::sr2_sfx61::veh_bad73(st.sea) { crate::sr2_sfx61::stop61(st.sea); log::warn!("boatsnd85: sea bed {} decode failed -> next", SEA_CUES[st.sea_k]); st.sea = 0; st.sea_k += 1; }
    }
    if log_now { st.log_t = 0.0; log::info!("boatsnd85: {} vehicles | {}", st.run.len(), dbg.join(" | ")); } else { st.log_t += dt; }
}

#[allow(non_snake_case)]
fn Self_stop(r: &mut Run) { St::stop_run(r); }

#[cfg(test)]
mod tests {
    /// boatsnd85: retail data + decode of every boat / heli / water / sea cue used (needs the SR2 install).
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn boatsnd85_probe() {
        for k in ["boat_yacht02", "boat_speed01", "heli_4dr_police01"] {
            let d = super::load(k);
            println!("boatsnd85p {k}: {d:?}");
        }
        let mut v = crate::sr2_audio::Sr2Voice::open().unwrap();
        let names = [("BOAT_YACHT01", "BOAT_YACHT01_1000"), ("BOAT_YACHT01", "BOAT_YACHT01_3000"), ("BOAT_YACHT01", "BOAT_YACHT01_ON"), ("BOAT_SPEED01", "BOAT_SPEED01_1000"), ("BOAT_SPEED01", "BOAT_SPEED01_3000"), ("BOAT_SPEED01", "BOAT_SPEED01_5000"),
            ("HELI_POLICE01", "HELI_POLICE01_1000"), ("HELI_POLICE01", "HELI_POLICE01_2000"), ("Vehicle Sfx Streaming", "YACHT_WATER_WA"), ("Vehicle Sfx Streaming", "REGBOAT_WATER_WA"),
            ("Other InMemory", "SFX_SPLASH"), ("Other InMemory", "SFX_SPLASH_LG"), ("Ambients", "AMB_AT_SEA_LT"), ("Ambients", "AMB_AT_SEA_MED"), ("Ambients", "AMB_EXT_WATER_LAP_LITE_1"), ("Ambients", "AMB_EXT_HARBOR_LAPPING_1"), ("Ambients", "AMB_EXT_HULL_WATER_01"), ("Other Streaming", "SFX_TSSP_BOAT_LOOP")];
        let more = [("Weapons", "M249_FIRE_PLAYER"), ("Vehicle Sfx Streaming", "POLICE_SIREN_LOOP"), ("SR2_VOC_SP", "CARLOS_TSSP1_ATKBOAT_1"), ("Other InMemory", "IMP_CAR_LITE"), ("CAR_4DR_TAXI01", "CAR_4DR_TAXI01_1000")];
        for (b, n) in names.iter().chain(more.iter()) { if let Some(c) = v.cue(b, n) { println!("boatsnd85c {b}/{n}: category {} volume {:#x} limit {} flags {}", c.category, c.volume, c.instance_limit, c.instance_flags); } }
        if let Some(i) = super::inst() && let Some(x) = i.read("saintsrow.xgs") { let _ = std::fs::write("../../../_engine_scratch/s85/boatsnd85/saintsrow.xgs", &x); println!("boatsnd85x xgs {} bytes head {:02x?}", x.len(), &x[..x.len().min(96)]); }
        for (b, n) in names {
            let Some(cue) = v.cue(b, n) else { println!("boatsnd85p {b}/{n}: NO CUE (idx {:?})", v.idx.index(b, n)); continue };
            let wi = cue.waves[0] as usize;
            match v.decode_index(b, wi) {
                Ok(c) => {
                    let rms = (c.pcm.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / c.pcm.len().max(1) as f64).sqrt();
                    println!("boatsnd85p {b}/{n}: waves {:?} loop {} vol {:#x} rate {} {:.2} s rms {rms:.0}", cue.waves, cue.looped, cue.volume, c.sample_rate, c.pcm.len() as f32 / 2.0 / c.sample_rate as f32);
                }
                Err(e) => println!("boatsnd85p {b}/{n}: decode ERR {e}"),
            }
        }
    }
}
