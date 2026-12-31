// SPDX-License-Identifier: Apache-2.0
//! bike124 (#115, USER s123 11:37 "no engine audio from bikes"): retail SR2 motorbike engine sound in the SR1 world.
//! STILWATER_BIKESND124=0 = old (silent bikes).
//!
//! WHY IT WAS SILENT: SR1 engine audio (sfx.rs car_frame) runs only for `drive.driving()` cars with SR1 vehicles.xtbl foley;
//! the SR2 bikes (bike.rs) never reached any audio path.
//!
//! RETAIL DATA (VERIFIED, SR2 PC dump _engine_scratch/s41/sr2/sr2tbl41/xtbl):
//! - `bike_<x>_veh.xtbl` Foley/Engine = engine family (bike_rocket01 -> BIKE_ROCKET01, pocket01 -> BIKE_ROCKET02, ...).
//! - foley_engine.xtbl Engine_Foleys/Layer (BIKE_ROCKET01_1000/_2000/_4000) + EngineStart / EngineOff (BIKE_ROCKET01_ON/_OFF).
//! - foley.xtbl per cue Vol / MinDist / MaxDist (BIKE_ROCKET01_1000: Vol 0.75, 1..45 m).
//! - `<FAMILY>.engine_foley` rpm -> (volume, pitch offset) knots per layer (heli47 parser).
//! - `_veh` Engine Min_RPM / Max_RPM, Transmission Gear_Ratios / Diff_Gear_Ratio / Upshift_RPM.
//! - audio_constants DrivingSettings EngineDesiredVolumeScale 0.60 (player), NPC_EngineVolumeScale 0.55, EngineFadeInTime 650 ms
//!   (boatsnd85, VERIFIED there).
//! Waves are decoded by sr2_audio (XACT ADPCM / PCM / xWMA) on a thread and played on the SR1 mixer (sfx.rs heli47 voices).
//! GUESSED (marked): rpm model (wheel speed x gear x diff, auto upshift at Upshift_RPM, free rev on throttle when slow),
//! overall gain, max 3 traffic bikes with engines, 60 m range.

use glam::Vec3;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let v = std::env::var("STILWATER_BIKESND124").map_or(true, |v| v.trim() != "0");
        log::info!("bike124: motorbike engine audio {} (STILWATER_BIKESND124=0 = off)", if v { "on" } else { "off" });
        v
    })
}

/// GUESSED overall gain on the SR1 Sfx bus (QA STILWATER_BIKESND124_GAIN=<x>).
fn gain() -> f32 {
    static G: OnceLock<f32> = OnceLock::new();
    *G.get_or_init(|| std::env::var("STILWATER_BIKESND124_GAIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.0))
}

/// play151 LOUD151 (#230): SR2 engine loops through this path came out 5.7 dB under the SR1 cars at 25 / 50 / 80 % revs
/// (median of 45 SR2 ambient cars vs 64 SR1 engine families, test play150_engine_loudness, job scene12 14150: SR1 -14.9 / -13.3
/// / -11.1 dB, SR2 -20.6 / -19.2 / -17.4 dB). Trim x1.93 (+5.7 dB) = GUESSED matching rule (no retail SR1-vs-SR2 mix exists).
/// STILWATER_LOUD151=0 = old.
fn trim151() -> f32 {
    static G: OnceLock<f32> = OnceLock::new();
    *G.get_or_init(|| if std::env::var("STILWATER_LOUD151").is_ok_and(|v| v.trim() == "0") { 1.0 } else { 1.93 })
}
const PLAYER_ENG: f32 = 0.60; // retail EngineDesiredVolumeScale (VERIFIED boatsnd85)
const NPC_ENG: f32 = 0.55; // retail NPC_EngineVolumeScale
const NO_ACCEL: f32 = 0.55; // retail NoAccelerationVolumeScale
const FADE_IN: f32 = 0.65; // retail EngineFadeInTime 650 ms
const MAX_TRAFFIC: usize = 3; // GUESSED
const RANGE: f32 = 60.0; // GUESSED

#[derive(Clone)]
struct Wave {
    pcm: Arc<Vec<i16>>,
    rate: u32,
    loop_start: usize,
    loop_end: usize,
}

#[derive(Default, Clone)]
pub(crate) struct Data {
    family: String,
    /// (cue, wave, knots (rpm, vol, pitch offset), foley vol)
    layers: Vec<(String, Wave, Vec<(f32, f32, f32)>, f32)>,
    start: Option<Wave>,
    off: Option<Wave>,
    min_rpm: f32,
    max_rpm: f32,
    upshift: f32,
    gears: Vec<f32>,
    diff: f32,
}

impl Data {
    pub(crate) fn layer_count(&self) -> usize { self.layers.len() } // hud142
    pub(crate) fn has_start(&self) -> bool { self.start.is_some() } // hud142
}

fn decode(v: &mut crate::sr2_audio::Sr2Voice, bank: &str, cue: &str, k: usize) -> Option<Wave> {
    // cue -> first wave variation (xsb); else wave k of the bank (GUESSED order = layer order, heli47)
    let wi = v.cue(bank, cue).and_then(|c| c.waves.first().copied().map(|w| w as usize)).unwrap_or(k);
    match v.decode_index(bank, wi) {
        Ok(c) => {
            let frames = c.pcm.len() / 2;
            let le = c.loop_end.unwrap_or(frames).min(frames);
            let ls = if c.loop_start < le { c.loop_start } else { 0 };
            log::info!("bike124: {bank}/{cue} wave {wi}: {} Hz {:.2} s loop {ls}..{le}", c.sample_rate, frames as f32 / c.sample_rate.max(1) as f32);
            Some(Wave { pcm: Arc::new(c.pcm), rate: c.sample_rate, loop_start: ls, loop_end: le.max(1) })
        }
        Err(e) => {
            log::warn!("bike124: {bank}/{cue} wave {wi}: decode failed: {e}");
            None
        }
    }
}

/// CPU (thread): retail engine sound data of one bike.
pub(crate) fn load(kind: &str) -> Data {
    let mut d = Data { min_rpm: 1000.0, max_rpm: 8000.0, upshift: 7500.0, diff: 6.0, ..Default::default() };
    let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { log::warn!("bike124: {kind}: no SR2 install"); return d };
    if let Ok(x) = inst.xtbl(&format!("{kind}_veh")) && let Some(r) = x.records().first() {
        d.family = r.str("Foley/Engine").unwrap_or("").trim().to_ascii_uppercase();
        if let Some(v) = r.f32("Engine/Min_RPM") { d.min_rpm = v; }
        if let Some(v) = r.f32("Engine/Max_RPM") { d.max_rpm = v; }
        if let Some(v) = r.f32("Transmission/Upshift_RPM") { d.upshift = v; }
        if let Some(v) = r.f32("Transmission/Diff_Gear_Ratio") { d.diff = v; }
        if let Some(g) = r.at("Transmission/Gear_Ratios") { d.gears = g.children.iter().filter_map(|e| e.text().parse().ok()).collect(); }
    }
    if d.gears.is_empty() { d.gears = vec![3.0, 2.0, 1.5, 1.1]; } // GUESSED fallback
    if d.family.is_empty() { log::warn!("bike124: {kind}: no Foley/Engine"); return d; }
    let Ok(fe) = inst.xtbl("foley_engine") else { return d };
    let Some(r) = fe.get(&d.family) else { log::warn!("bike124: {kind}: engine {} not in foley_engine.xtbl", d.family); return d };
    let cues: Vec<String> = r.child("Engine_Foleys").map(|l| l.children.iter().filter_map(|c| c.str("Layer").map(|s| s.trim().to_ascii_uppercase())).collect()).unwrap_or_default();
    let start = r.str("EngineStart").unwrap_or("").trim().to_ascii_uppercase();
    let off = r.str("EngineOff").unwrap_or("").trim().to_ascii_uppercase();
    let curves = inst.read(&format!("{}.engine_foley", d.family)).map(|b| crate::heli::parse_engine_foley(&String::from_utf8_lossy(&b))).unwrap_or_default();
    let mut fvol: HashMap<String, f32> = HashMap::new();
    if let Ok(x) = inst.xtbl("foley") {
        for rr in x.records() { if let Some(n) = rr.str("Name") && n.to_ascii_uppercase().starts_with(&d.family) { fvol.insert(n.to_ascii_uppercase(), rr.f32("Vol").unwrap_or(1.0)); } }
    }
    let Ok(mut v) = crate::sr2_audio::Sr2Voice::open() else { log::warn!("bike124: {kind}: SR2 audio not available"); return d };
    for (k, c) in cues.iter().enumerate() {
        let nom: f32 = c.rsplit('_').next().and_then(|x| x.parse().ok()).unwrap_or(1000.0);
        let curve = curves.get(k).filter(|c| !c.is_empty()).cloned().unwrap_or_else(|| vec![(nom * 0.5, 0.6, -0.5), (nom, 0.8, 0.0), (nom * 2.0, 0.8, 1.0)]); // GUESSED fallback
        let fam = d.family.clone();
        if let Some(w) = decode(&mut v, &fam, c, k) { d.layers.push((c.clone(), w, curve, fvol.get(c).copied().unwrap_or(0.8))); }
    }
    if d.layers.is_empty() {
        // fallback (heli47 path): PCM waves of <FAMILY>.xwb read through the install (also zlib members), wave k = layer k
        let waves = inst.read(&format!("{}.xwb", d.family)).map(|b| crate::heli::parse_xwb47(&b)).unwrap_or_default();
        log::info!("bike124: {kind}: xsb decode gave no layers -> {}.xwb PCM fallback: {} waves", d.family, waves.len());
        for (k, c) in cues.iter().enumerate() {
            let Some(w) = waves.get(k) else { continue };
            let curve = curves.get(k).filter(|c| !c.is_empty()).cloned().unwrap_or_default();
            d.layers.push((c.clone(), Wave { pcm: Arc::new(w.pcm.clone()), rate: w.rate, loop_start: w.loop_start, loop_end: w.loop_end.max(1) }, curve, fvol.get(c).copied().unwrap_or(0.8)));
        }
    }
    let fam = d.family.clone();
    if !start.is_empty() { d.start = decode(&mut v, &fam, &start, cues.len()); }
    if !off.is_empty() { d.off = decode(&mut v, &fam, &off, cues.len() + 1); }
    log::info!("bike124: {kind}: engine {} layers {:?} start {start} off {off} curves {} rpm {:.0}..{:.0} upshift {:.0} gears {:?} diff {:.2}",
        d.family, d.layers.iter().map(|l| (l.0.clone(), l.3)).collect::<Vec<_>>(), curves.len(), d.min_rpm, d.max_rpm, d.upshift, d.gears, d.diff);
    for (c, _, k, _) in &d.layers { log::info!("bike124: {c} knots {:?}", k.iter().map(|x| format!("{:.0}:{:.2}/{:+.2}", x.0, x.1, x.2)).collect::<Vec<_>>()); }
    d
}

/// play150 (#230): RMS (0..1) of the player's engine mix at the chase camera at three shares of the rev range, full throttle.
#[cfg(test)]
pub(crate) fn loudness150(d: &Data, share: [f32; 3]) -> Option<[f32; 3]> {
    if d.layers.is_empty() { return None; }
    let mut o = [0.0f32; 3];
    for (_, w, kn, fv) in &d.layers {
        let p = &w.pcm[(w.loop_start * 2).min(w.pcm.len())..(w.loop_end * 2).min(w.pcm.len())];
        let r = (p.iter().map(|v| (*v as f64 / 32768.0).powi(2)).sum::<f64>() / p.len().max(1) as f64).sqrt() as f32;
        for k in 0..3 { o[k] += (curve(kn, d.min_rpm + (d.max_rpm - d.min_rpm) * share[k]).0 * fv * PLAYER_ENG * gain() * trim151() * r).powi(2); }
    }
    Some(o.map(|x| x.sqrt() * stilwater_audio::distance_gain(7.0, 8.0, 200.0)))
}

fn curve(t: &[(f32, f32, f32)], x: f32) -> (f32, f32) {
    if t.is_empty() { return (0.0, 0.0); }
    if x <= t[0].0 { return (t[0].1, t[0].2); }
    for k in t.windows(2) { if x <= k[1].0 { let a = (x - k[0].0) / (k[1].0 - k[0].0).max(1.0); return (k[0].1 + (k[1].1 - k[0].1) * a, k[0].2 + (k[1].2 - k[0].2) * a); } }
    let l = t[t.len() - 1];
    (l.1, l.2)
}

/// GUESSED rpm model from the retail gearbox: wheel rpm x gear x diff, lowest gear under Upshift_RPM; slow + throttle = free rev.
fn target_rpm(d: &Data, speed: f32, wheel_r: f32, throttle: f32) -> (f32, usize) {
    let wheel = speed.abs() / wheel_r.max(0.15) * 60.0 / std::f32::consts::TAU;
    let mut gear = d.gears.len().saturating_sub(1);
    for (i, g) in d.gears.iter().enumerate() { if wheel * g * d.diff <= d.upshift * 0.97 { gear = i; break; } }
    let road = wheel * d.gears.get(gear).copied().unwrap_or(1.0) * d.diff;
    let free = d.min_rpm + (d.max_rpm - d.min_rpm) * 0.45 * throttle.clamp(0.0, 1.0); // GUESSED rev when slipping / slow
    let rpm = road.max(if speed.abs() < 6.0 { free } else { d.min_rpm }).max(d.min_rpm);
    (rpm.min(d.max_rpm), gear)
}

#[derive(Default)]
struct Run {
    voices: Vec<stilwater_audio::VoiceId>,
    rpm: f32,
    fade: f32,
    seen: bool,
    pos: Vec3,
    family: String,
}

pub(crate) struct BikeSnd124 {
    tx: Sender<(String, Data)>,
    rx: Receiver<(String, Data)>,
    data: HashMap<String, Option<Arc<Data>>>,
    run: HashMap<u64, Run>,
    mine: Option<u64>,
    log_t: f32,
}

/// One bike this frame: (id, kind, position, speed m/s, throttle 0..1, wheel radius, ridden by the player, has a rider / engine on).
pub(crate) struct BikeIn<'a> {
    pub id: u64,
    pub kind: &'a str,
    pub pos: Vec3,
    pub speed: f32,
    pub throttle: f32,
    pub wheel_r: f32,
    pub mine: bool,
    pub running: bool,
}

impl BikeSnd124 {
    pub(crate) fn new() -> Self {
        let (tx, rx) = channel();
        Self { tx, rx, data: HashMap::new(), run: HashMap::new(), mine: None, log_t: 0.0 }
    }

    fn data(&mut self, kind: &str) -> Option<Arc<Data>> {
        while let Ok((k, d)) = self.rx.try_recv() { self.data.insert(k, Some(Arc::new(d))); }
        let k = kind.to_ascii_lowercase();
        if !self.data.contains_key(&k) {
            self.data.insert(k.clone(), None);
            let tx = self.tx.clone();
            let kk = k.clone();
            let _ = std::thread::Builder::new().name("bike124-snd".into()).spawn(move || { let d = load(&kk); let _ = tx.send((kk, d)); });
        }
        self.data.get(&k).cloned().flatten()
    }

    /// hud142 SND142: Some(has engine layers) once `kind`'s retail data is decoded (starts the decode), None while loading.
    pub(crate) fn ready142(&mut self, kind: &str) -> Option<bool> {
        if !on() { return Some(false); }
        self.data(kind).map(|d| !d.layers.is_empty())
    }

    fn stop(r: &mut Run) {
        for v in r.voices.drain(..) { crate::sfx::heli47_stop(v); }
    }

    /// Every frame (bike.rs player_pose53): engine loops of the player's bike + the nearest running traffic bikes.
    pub(crate) fn frame(&mut self, bikes: &[BikeIn], ear: Vec3, live: bool, dt: f32) {
        if !on() || !crate::sfx::enabled() { return; }
        // prefetch the player's bike data as soon as he is near one (decode takes a moment)
        if live { for b in bikes.iter().filter(|b| b.pos.distance(ear) < 12.0) { let _ = self.data(b.kind); } }
        for r in self.run.values_mut() { r.seen = false; }
        let mut list: Vec<(f32, &BikeIn)> = bikes.iter().filter(|b| live && (b.mine || b.running)).map(|b| (b.pos.distance(ear), b)).filter(|(d, b)| b.mine || *d < RANGE).collect();
        list.sort_by(|a, b| (!a.1.mine).cmp(&!b.1.mine).then(a.0.total_cmp(&b.0)));
        let mine_now = bikes.iter().find(|b| b.mine).map(|b| b.id);
        // engine off / start one-shots on the player's bike
        if mine_now != self.mine {
            if let Some(old) = self.mine && let Some(r) = self.run.get(&old) && let Some(d) = self.data.get(&r.family.to_ascii_lowercase()).cloned().flatten() && let Some(w) = d.off.as_ref() {
                let _ = crate::sfx::bike124_once(w.pcm.as_ref().clone(), w.rate, r.pos, 0.9 * PLAYER_ENG * gain());
            }
            if let Some(b) = bikes.iter().find(|b| b.mine) && let Some(d) = self.data(b.kind) && let Some(w) = d.start.as_ref() {
                let _ = crate::sfx::bike124_once(w.pcm.as_ref().clone(), w.rate, b.pos, 0.9 * PLAYER_ENG * gain());
                log::info!("bike124: engine start {} on {}", d.family, b.kind);
            }
            self.mine = mine_now;
        }
        let mut traffic = 0;
        let log_now = self.log_t > 2.0;
        let mut dbg = Vec::new();
        for (dist, b) in list {
            if !b.mine { traffic += 1; if traffic > MAX_TRAFFIC { continue; } }
            let Some(d) = self.data(b.kind) else { continue };
            if d.layers.is_empty() { continue; }
            let r = self.run.entry(b.id).or_default();
            r.seen = true;
            r.pos = b.pos;
            r.family = b.kind.to_string();
            let (target, gear) = target_rpm(&d, b.speed, b.wheel_r, b.throttle);
            if r.rpm < 1.0 { r.rpm = d.min_rpm; }
            r.rpm += (target - r.rpm) * (dt * 6.0).min(1.0); // GUESSED rev response
            r.fade = (r.fade + dt / FADE_IN).min(1.0);
            let scale = if b.mine { PLAYER_ENG } else { NPC_ENG };
            let noacc = if b.throttle < 0.05 && b.speed.abs() > 1.0 { NO_ACCEL } else { 1.0 };
            let p = b.pos + Vec3::Y * 0.5;
            if r.voices.is_empty() {
                for (cue, w, _, _) in &d.layers {
                    if let Some(v) = crate::sfx::heli47_start(w.pcm.as_ref().clone(), w.rate, p, 0.0, w.loop_start, w.loop_end) { r.voices.push(v); } else { log::warn!("bike124: {} {cue}: no voice", b.kind); }
                }
                log::info!("bike124: {} id {} engine {} started ({} voices, mine {}, {dist:.0} m)", b.kind, b.id, d.family, r.voices.len(), b.mine);
            }
            let mut ld = String::new();
            for (k, v) in r.voices.iter().enumerate() {
                let Some((cue, _, knots, fv)) = d.layers.get(k) else { continue };
                let (kv, off) = curve(knots, r.rpm);
                let vol = kv * fv * scale * noacc * r.fade * gain() * trim151(); // play151 LOUD151
                let pitch = (1.0 + off).clamp(0.3, 3.0);
                crate::sfx::heli47_update(*v, p, vol, pitch);
                if log_now { ld += &format!(" {cue} v{vol:.2} p{pitch:.2}"); }
            }
            if log_now { dbg.push(format!("{} id {} d {dist:.0} spd {:.1} thr {:.2} gear {} rpm {:.0}{ld}", b.kind, b.id, b.speed, b.throttle, gear + 1, r.rpm)); }
        }
        for r in self.run.values_mut() { if !r.seen { Self::stop(r); } }
        self.run.retain(|_, r| r.seen);
        if log_now { self.log_t = 0.0; if !dbg.is_empty() { log::info!("bike124 snd: {}", dbg.join(" | ")); } } else { self.log_t += dt; }
    }
}

#[cfg(test)]
mod tests {
    /// bike124: retail engine data + decode of every bike's engine cues (needs the SR2 install). Prints the rpm model per gear.
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn bike124_snd_probe() {
        for k in crate::bike::SR2_BIKES {
            let d = super::load(k);
            println!("bike124p {k}: family {} layers {} start {} off {} rpm {:.0}..{:.0} upshift {:.0} gears {:?} diff {}", d.family, d.layers.len(), d.start.is_some(), d.off.is_some(), d.min_rpm, d.max_rpm, d.upshift, d.gears, d.diff);
            for (c, w, kn, fv) in &d.layers { println!("bike124p   {c}: {} Hz {} frames loop {}..{} foley vol {fv} knots {:?}", w.rate, w.pcm.len() / 2, w.loop_start, w.loop_end, kn); }
            for s in [0.0f32, 3.0, 8.0, 15.0, 25.0, 40.0] { let (r, g) = super::target_rpm(&d, s, 0.32, 1.0); println!("bike124p   speed {s} -> gear {} rpm {r:.0}", g + 1); }
        }
    }
}
