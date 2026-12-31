// SPDX-License-Identifier: Apache-2.0
//! audio20: AI traffic engine audio. Before this the ~20 traffic cars driving past the
//! player were silent (only the player's own car had engine loops), a big part of the
//! "world feels dead" complaint.
//!
//! VERIFIED (s19-traffic_engine_mission): engines are the vehicles.xtbl Foley/Engine family
//! expanded by foley_engine.xtbl into RPM-keyed layers ((rpm, volume, rate) knots), the same
//! tables the player's car uses (sfx.rs Tables). Outer foley tuple 1..20 m Vol 0.75, nested
//! sphere 1..45 m.
//! GUESSED (no retail AI voice limit / AI gain found yet, cxx_audio20_traffic_engine_ai):
//! nearest MAX_CARS cars within HEAR m, two lowest layers, audible to 45 m (nested sphere),
//! RPM from the sim (else from speed), AI gain AI_GAIN.

use glam::Vec3;
use stilwater_audio::{Bus, VoiceId, VoiceUpdate};

/// One AI car as app.rs sees it this frame.
#[derive(Clone, Debug)]
pub struct AiCar { pub id: u32, pub name: String, pub pos: Vec3, pub vel: Vec3, pub rpm: f32, /** seconds held up by something ahead (not a junction wait) */ pub blocked: f32 }

const MAX_CARS: usize = 6;
const HEAR: f32 = 45.0;
const LAYERS: usize = 2;
pub const AI_GAIN: f32 = 1.0; // scene22 (s21-audio_mix): no retail AI-only gain
/// GUESSED: an AI driver held up this long honks (retail AI horn rule not found).
const HONK_AFTER: f32 = 2.5;
const HONK_RANGE: f32 = 40.0;

struct Running { id: u32, layers: Vec<(String, Vec<(f32, f32, f32)>, Option<VoiceId>)>, rpm: f32, seen: bool }

#[derive(Default)]
pub struct TrafficRt {
    pub cars: Vec<AiCar>,
    running: Vec<Running>,
    warned: std::collections::HashSet<String>,
    pub status: String,
    /// car id -> time it last honked; global last honk; running horn voices (voice, stop at)
    honked: std::collections::HashMap<u32, f64>,
    last_honk: f64,
    horns: Vec<(VoiceId, f64)>,
    t: f64,
}

impl super::Sfx {
    fn ai_layers(&mut self, name: &str) -> Vec<(String, Vec<(f32, f32, f32)>)> {
        let Some(t) = self.tables.as_ref() else { return Vec::new() };
        let n = name.rsplit(['/', '\\']).next().unwrap_or(name).split('.').next().unwrap_or(name).to_ascii_lowercase();
        let fam = super::sfx_car230::resolve_cached(t, &n).map(|f| f.engine.to_ascii_uppercase()); // hud142 SND142: SR2 cars -> class donor (was one fixed fallback)
        let mut layers = fam.as_ref().and_then(|f| t.engines.get(f).cloned()).unwrap_or_default();
        if layers.is_empty() {
            // fallback family for names vehicles.xtbl does not know (GUESSED)
            layers = t.engines.get("CAR_4DR_STANDARD02").cloned().or_else(|| t.engines.iter().find(|(k, _)| k.starts_with("CAR_4DR")).map(|(_, v)| v.clone())).unwrap_or_default();
            if self.traffic_rt.warned.insert(n.clone()) { log::info!("audio20: traffic car '{n}' has no engine family ({fam:?}) -> fallback"); }
        }
        // lowest-RPM layers carry the cruise/idle sound
        layers.sort_by(|a, b| a.1.first().map_or(0.0, |k| k.0).total_cmp(&b.1.first().map_or(0.0, |k| k.0)));
        layers.truncate(LAYERS);
        layers
    }

    /// audio20: engine loops for the nearest AI traffic cars. `live` = gameplay audible.
    pub(super) fn traffic_frame(&mut self, ear: Vec3, dt: f32, live: bool) {
        let mut near: Vec<(f32, usize)> = if live { self.traffic_rt.cars.iter().enumerate().map(|(i, c)| ((c.pos - ear).length(), i)).filter(|(d, _)| *d < HEAR).collect() } else { Vec::new() };
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.truncate(MAX_CARS);
        for r in &mut self.traffic_rt.running { r.seen = false; }
        let mut names = Vec::new();
        for &(d, i) in &near {
            let car = self.traffic_rt.cars[i].clone();
            if !self.traffic_rt.running.iter().any(|r| r.id == car.id) {
                let layers = self.ai_layers(&car.name);
                for (cue, _) in &layers { self.request(cue); }
                self.traffic_rt.running.push(Running { id: car.id, layers: layers.into_iter().map(|(a, b)| (a, b, None)).collect(), rpm: 900.0, seen: false });
            }
            let speed = car.vel.length();
            // sim RPM when the car is physically simulated, else from speed (kinematic far cars; GUESSED)
            let target = if car.rpm > 500.0 { car.rpm } else { 800.0 + speed * 140.0 }.clamp(700.0, 6000.0);
            let k = (dt * 3.0).min(1.0);
            let pos = car.pos + Vec3::Y * 0.6;
            let ri = self.traffic_rt.running.iter().position(|r| r.id == car.id).unwrap();
            self.traffic_rt.running[ri].seen = true;
            self.traffic_rt.running[ri].rpm += (target - self.traffic_rt.running[ri].rpm) * k;
            let rpm = self.traffic_rt.running[ri].rpm;
            let nl = self.traffic_rt.running[ri].layers.len();
            for li in 0..nl {
                let (cue, table, voice) = self.traffic_rt.running[ri].layers[li].clone();
                let (vol, rate) = super::interp(&table, rpm);
                let vol = vol * AI_GAIN;
                match voice {
                    Some(v) if self.out.is_active(v) => self.out.update(v, VoiceUpdate { volume: Some(vol), pitch: Some((1.0 + rate).max(0.3)), position: Some(pos) }),
                    _ => {
                        if self.ready(&cue).is_none() { self.request(&cue); continue; }
                        let Some((mut spec, mut opts)) = self.spec(&cue, Some(pos), vol, true) else { continue };
                        spec.pitch = (1.0 + rate).max(0.3);
                        opts.bus = Bus::Sfx;
                        opts.min_dist = opts.min_dist.max(2.0);
                        opts.max_dist = opts.max_dist.max(HEAR); // nested sphere 1..45 m (GUESSED pick)
                        let id = self.out.play_ex(spec, opts).ok();
                        if id.is_some() { self.triggered += 1; }
                        self.traffic_rt.running[ri].layers[li].2 = id;
                    }
                }
            }
            names.push(format!("{}@{:.0}m", car.id, d));
        }
        // horns: a car held up (blocked, not waiting at a junction) for HONK_AFTER s honks once (0.3-0.9 s)
        self.traffic_rt.t += dt as f64;
        let now = self.traffic_rt.t;
        let horns = std::mem::take(&mut self.traffic_rt.horns);
        for (v, until) in horns { if now >= until { self.out.fade_out(v, 0.05); } else { self.traffic_rt.horns.push((v, until)); } }
        if live && now - self.traffic_rt.last_honk > 3.0 {
            let cand = self.traffic_rt.cars.iter().filter(|c| c.blocked > HONK_AFTER && (c.pos - ear).length() < HONK_RANGE).find(|c| self.traffic_rt.honked.get(&c.id).map_or(true, |t| now - t > 15.0)).cloned();
            if let Some(c) = cand {
                let n = c.name.rsplit(['/', '\\']).next().unwrap_or(&c.name).split('.').next().unwrap_or(&c.name).to_ascii_lowercase();
                let cue = self.tables.as_ref().and_then(|t| t.vehicles.get(&n).and_then(|f| t.horns.get(&f.horn.to_ascii_lowercase()).cloned())).unwrap_or_else(|| "CAR_OLD_HORN_1".into());
                if self.ready(&cue).is_none() { self.request(&cue); } else if let Some(v) = self.start(&cue, Some(c.pos + Vec3::Y), 1.0, Bus::Sfx, true) {
                    let len = 0.3 + (self.rand() % 600) as f64 / 1000.0;
                    self.traffic_rt.horns.push((v, now + len));
                    self.traffic_rt.honked.insert(c.id, now);
                    self.traffic_rt.last_honk = now;
                    log::info!("audio20: car {} ({n}) honks {cue} after {:.1} s blocked, {:.0} m", c.id, c.blocked, (c.pos - ear).length());
                }
            }
        }
        // cars that left the nearest set: fade out
        let mut keep = Vec::new();
        for r in std::mem::take(&mut self.traffic_rt.running) {
            if r.seen { keep.push(r); continue; }
            for (_, _, v) in &r.layers { if let Some(v) = v { self.out.fade_out(*v, 0.6); } }
        }
        self.traffic_rt.running = keep;
        self.traffic_rt.status = format!("cars {} near {} [{}]", self.traffic_rt.cars.len(), near.len(), names.join(","));
    }
}
