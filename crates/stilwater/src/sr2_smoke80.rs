// SPDX-License-Identifier: Apache-2.0
//! smoke80: SR2 vehicle damage smoke / fire for the flow62 mission vehicles (tss01 enemy speedboats boat_speed01, police helis
//! heli_4dr_police01, the yacht). USER s80: "there's no smoke or fire coming from damaged boats". STILWATER_SMOKE80 (=0 old).
//!
//! RETAIL (VERIFIED):
//! - effects.xtbl 'Vehicle Effects': CarDamage-Smoke (CarDamage-Smoke.effectx, Fade_Distance 150, Ambient SFX_STEAM_SM,
//!   Wind_Effect 1) and CarDamage-Fire (Fade 150, Ambient SFX_FIRE_LRG, Wind_Effect 1) (probe wake79 9900).
//! - cardamage-smoke.effect_pc bitmaps smk_vol_full02 / smoke_normal04 / ds_smoke_light_haze; cardamage-fire.effect_pc
//!   bitmaps ds_fire04 / ds_smoke_brn02 / ds_exp_billow03_r256 / smk_vol_full02 (+ normal / heat maps).
//! - car_pc points (flow62 load62, same as the probe): boat_speed01 'engine' (0, -0.63, -4.12), boat_yacht02 'engine'
//!   (0, 0.47, -9.65), heli_4dr_police01 'engine' (0, 0.76, -0.05) + two 'exhaust' (+-0.39, 1.03, -1.25).
//! - hit points: sr2_gun70 veh_hp (gun79: <kind>_veh.xtbl Max_Hitpoints speed01 15000, heli 7000, yacht 45000).
//! GUESSED (marked): hp-fraction stages (0.66 light smoke, 0.4 black smoke, 0.2 fire), the boat emit lift (engine points of the
//! boats are below the deck), particle rates / sizes / lives / colours (the .effectx emitter records are not decoded), wind.
//!
//! API for wreck80: burn80(pos engine space, intensity 0..1, fire) once per frame per burning wreck.
//! QA: STILWATER_SMOKE80_HP=<0..1> forces the hp fraction of every shown boat / heli (not the player's vehicle).

use glam::{Mat4, Vec3};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SMOKE80").map_or(true, |v| v.trim() != "0")) // smoke80: default ON (job 10062 b_fire LOOKED: flames at the engine point of speedboat + helis, moving with the pose; =0 old)
}
/// smoke81: STILWATER_SMOKE81 (=0 smoke80 look). USER s81: "The smoke and damage are still not visible on the boat".
/// Job 10140 (user path, real hp, CAM79): AR200 hits a speedboat 10x/s -> smoke80 light smoke 1.0 s, black 0.8 s, fire 0.7 s
/// before the boom; 0.35 m lit cards at 40-70 m in the night harbour = invisible. smoke81: earlier stages, dense / big / unlit
/// plume, distance-scaled cards, fire glow, scorched hull paint.
pub(crate) fn on81() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_SMOKE81").map_or(true, |v| v.trim() != "0"))
}
/// stage thresholds (light, heavy, fire) - GUESSED (retail vehicle damage effect thresholds not decoded).
/// smoke81: earlier, so each stage is on screen for a while from a full-auto AR200 (38 hits to kill a speedboat).
fn stages() -> (f32, f32, f32) { if on81() { (0.8, 0.55, 0.32) } else { (LIGHT, HEAVY, FIRE) } }
fn qa_hp() -> Option<f32> {
    static H: OnceLock<Option<f32>> = OnceLock::new();
    *H.get_or_init(|| std::env::var("STILWATER_SMOKE80_HP").ok().and_then(|v| v.trim().parse().ok()))
}

/// GUESSED stages (hp fraction): below LIGHT white/grey smoke, below HEAVY black smoke, below FIRE flames + black smoke.
const LIGHT: f32 = 0.66;
const HEAVY: f32 = 0.4;
const FIRE: f32 = 0.2;
const MAX_PARTS: usize = 700;

/// one damage emitter this frame (engine space)
#[derive(Clone, Copy)]
struct Em { pos: Vec3, vel: Vec3, smoke: f32, dark: f32, fire: f32, scale: f32 }

#[derive(Clone, Copy)]
struct Part { pos: Vec3, vel: Vec3, age: f32, life: f32, s0: f32, s1: f32, col: [f32; 4], add: bool, rot: f32, spin: f32, rise: f32, tex: u8 }

#[derive(Default)]
struct Veh { last: Option<(Vec3, f32)>, vel: Vec3, acc_s: f32, acc_f: f32, smoke_h: i64, fire_h: i64, seen: bool, stage: u8 }

struct St {
    ems: HashMap<String, (Vec<Em>, f32)>,
    burns: Vec<Em>,
    burn_acc: HashMap<(i32, i32, i32), (f32, f32)>,
    vehs: HashMap<String, Veh>,
    parts: Vec<Part>,
    t0: std::time::Instant,
    last_t: f32,
    rng: u32,
    tex: Option<[Option<String>; 3]>,
    log_t: f32,
}

thread_local! {
    static ST: RefCell<St> = RefCell::new(St { ems: HashMap::new(), burns: Vec::new(), burn_acc: HashMap::new(), vehs: HashMap::new(), parts: Vec::new(), t0: std::time::Instant::now(), last_t: 0.0, rng: 0x5eed_8080, tex: None, log_t: 0.0 });
}
fn with<R>(f: impl FnOnce(&mut St) -> R) -> R { ST.with(|s| f(&mut s.borrow_mut())) }

impl St {
    fn rnd(&mut self) -> f32 { let mut r = self.rng; r ^= r << 13; r ^= r >> 17; r ^= r << 5; self.rng = r; (r % 10_000) as f32 / 10_000.0 }
    fn rv(&mut self, k: f32) -> Vec3 { Vec3::new(self.rnd() - 0.5, self.rnd() - 0.5, self.rnd() - 0.5) * 2.0 * k }
    fn now(&self) -> f32 { self.t0.elapsed().as_secs_f32() }
    /// spawn this frame's particles of one emitter (acc = (smoke, fire) accumulators)
    fn emit(&mut self, e: Em, acc: &mut (f32, f32), dt: f32) {
        if on81() { return self.emit81(e, acc, dt); }
        let s = e.scale;
        if e.smoke > 0.0 {
            // GUESSED rates: light 9/s, black 16/s at full strength
            acc.0 += dt * (9.0 + 7.0 * e.dark) * e.smoke.clamp(0.0, 1.0);
            let mut n = 0;
            while acc.0 >= 1.0 && n < 5 {
                acc.0 -= 1.0; n += 1;
                let j = self.rv(0.25 * s);
                // textured (retail bitmaps, rgb ~0.45 grey / ~0.35 brown): white-grey x1.6, black x0.35 (GUESSED tints)
                let dk = e.dark > 0.5;
                let g = if dk { 0.28 + self.rnd() * 0.12 } else { 1.45 + self.rnd() * 0.3 };
                let life = (2.2 + self.rnd() * 1.4) * (1.0 + 0.4 * e.dark);
                let a = if dk { 0.85 } else { 0.6 };
                let (rot, spin) = (self.rnd() * 6.28, (self.rnd() - 0.5) * 0.8);
                let up = 1.4 + self.rnd() * 0.8;
                self.parts.push(Part { pos: e.pos + j, vel: e.vel * 0.25 + Vec3::Y * up + j, age: 0.0, life, s0: 0.35 * s, s1: (2.2 + 1.2 * e.dark) * s, col: [g, g, g * 1.03, a], add: false, rot, spin, rise: 0.35, tex: if dk { 2 } else { 0 } });
            }
        }
        if e.fire > 0.0 {
            // GUESSED: 22 flame cards/s, short lives, licking up from the engine
            acc.1 += dt * 22.0 * e.fire.clamp(0.0, 1.0);
            let mut n = 0;
            while acc.1 >= 1.0 && n < 6 {
                acc.1 -= 1.0; n += 1;
                let j = self.rv(0.35 * s);
                let k = 0.75 + self.rnd() * 0.5;
                let life = 0.35 + self.rnd() * 0.35;
                let (rot, spin) = (self.rnd() * 6.28, (self.rnd() - 0.5) * 2.0);
                self.parts.push(Part { pos: e.pos + Vec3::new(j.x, j.y * 0.3, j.z), vel: e.vel * 0.6 + Vec3::Y * (1.8 + k) , age: 0.0, life, s0: 0.55 * s, s1: 0.25 * s, col: [1.8 * k, 1.5 * k, 1.2 * k, 1.0], add: true, rot, spin, rise: 1.0, tex: 1 });
            }
        }
        if self.parts.len() > MAX_PARTS { let k = self.parts.len() - MAX_PARTS; self.parts.drain(..k); }
    }
}

impl St {
    /// smoke81 emitter (GUESSED numbers, tuned on the user path at 25-80 m from CAM79 at night): a dense plume of big puffs
    /// rising ~2.5 m/s (light grey -> near-black), unlit so the night ambient does not turn it into the background;
    /// fire = big licking flames. Bitmaps = retail CarDamage-Smoke / -Fire (VERIFIED names).
    fn emit81(&mut self, e: Em, acc: &mut (f32, f32), dt: f32) {
        let s = e.scale;
        if e.smoke > 0.0 {
            acc.0 += dt * (20.0 + 6.0 * e.dark) * e.smoke.clamp(0.0, 1.0);
            let mut n = 0;
            while acc.0 >= 1.0 && n < 8 {
                acc.0 -= 1.0; n += 1;
                let j = self.rv(0.35 * s);
                let dk = e.dark > 0.5;
                // texture rgb ~0.45: light x1.3-1.6 = 0.6-0.7 grey, black x0.14-0.22 = 0.06-0.1 (fire-lit brown when burning)
                let g = if dk { 0.14 + self.rnd() * 0.08 } else { 1.3 + self.rnd() * 0.3 };
                let col = if dk && e.fire > 0.0 { [g * 1.5, g * 1.05, g * 0.8, 0.92] } else if dk { [g, g, g * 1.03, 0.9] } else { [g, g, g * 1.04, 0.7] };
                let life = (3.0 + self.rnd() * 1.6) * (1.0 + 0.35 * e.dark);
                let (rot, spin) = (self.rnd() * 6.28, (self.rnd() - 0.5) * 0.7);
                let up = 2.2 + self.rnd() * 1.0;
                self.parts.push(Part { pos: e.pos + j, vel: e.vel * 0.3 + Vec3::Y * up + j * 0.6, age: 0.0, life, s0: 0.8 * s, s1: (4.0 + 1.2 * e.dark) * s, col, add: false, rot, spin, rise: 0.45, tex: if dk { 2 } else { 0 } });
            }
        }
        if e.fire > 0.0 {
            acc.1 += dt * 34.0 * e.fire.clamp(0.0, 1.0);
            let mut n = 0;
            while acc.1 >= 1.0 && n < 8 {
                acc.1 -= 1.0; n += 1;
                let j = self.rv(0.5 * s);
                let k = 0.8 + self.rnd() * 0.5;
                let life = 0.45 + self.rnd() * 0.45;
                let (rot, spin) = (self.rnd() * 6.28, (self.rnd() - 0.5) * 2.0);
                self.parts.push(Part { pos: e.pos + Vec3::new(j.x, j.y * 0.3, j.z), vel: e.vel * 0.7 + Vec3::Y * (2.4 + k), age: 0.0, life, s0: 1.25 * s, s1: 0.5 * s, col: [2.2 * k, 1.55 * k, 0.95 * k, 1.0], add: true, rot, spin, rise: 1.2, tex: 1 });
            }
        }
        let max = if on81() { 1800 } else { MAX_PARTS };
        if self.parts.len() > max { let k = self.parts.len() - max; self.parts.drain(..k); }
    }
}

/// smoke81: scorched hull (GUESSED: retail damage material not decoded) - flow62 paint darkened with the damage stage
/// (light smoke 10 %, black smoke 30 %, fire 50 %). Mission vehicles drawn by flow62 only; wrecks keep wreck80 paint80.
pub(crate) fn scorch81(name: &str, paint: [f32; 3]) -> [f32; 3] {
    if !on81() || paint[0] >= 2.5 { return paint; }
    let st = with(|st| st.vehs.get(name).map_or(0, |v| v.stage));
    let k = [1.0, 0.9, 0.7, 0.5][st.min(3) as usize];
    [paint[0] * k, paint[1] * k, paint[2] * k]
}

/// hp fraction of a mission vehicle (1 = intact): sr2_gun70 hit points / gun79 retail Max_Hitpoints.
fn frac(name: &str, kind: &str) -> f32 {
    let Some(max) = crate::sr2_gun79::hp79(kind) else { return 1.0 };
    crate::sr2_gun70::veh_hp80(name).map_or(1.0, |hp| (hp / max.max(1.0)).clamp(0.0, 1.0))
}

/// flow62 push (// smoke80): one drawn vehicle this frame: name, kind, final draw transform, car_pc points (engine car space).
pub(crate) fn veh80(name: &str, kind: &str, xf: Mat4, pts: &[(String, Vec3)], player: bool) {
    if !on() { return; }
    let k = kind.to_ascii_lowercase();
    let mut f = frac(name, &k);
    if !player && let Some(q) = qa_hp() && (k.contains("boat") || k.contains("heli")) { f = q; }
    with(|st| {
        let now = st.now();
        let v = st.vehs.entry(name.to_string()).or_default();
        let p0 = xf.transform_point3(Vec3::ZERO);
        if let Some((lp, lt)) = v.last && now - lt > 1e-3 { let nv = (p0 - lp) / (now - lt); v.vel = if nv.length() < 80.0 { v.vel.lerp(nv, 0.3) } else { v.vel }; }
        v.last = Some((p0, now));
        v.seen = true;
        let (l81, h81, f81) = stages(); // smoke81
        let stage = if f >= l81 { 0 } else if f >= h81 { 1 } else if f >= f81 { 2 } else { 3 };
        if stage != v.stage { log::info!("smoke80: {name} ({k}) hp {f:.2} -> stage {stage} (0 none, 1 light smoke, 2 black smoke, 3 fire)"); v.stage = stage; }
        let vel = v.vel;
        if stage == 0 { st.ems.remove(name); return; }
        let heli = k.contains("heli");
        let boat = k.contains("boat");
        let scale = if k.contains("yacht") { 1.6 } else { 1.0 }; // GUESSED: the yacht is 3x a speedboat
        let pt = |n: &str| pts.iter().filter(|p| p.0.eq_ignore_ascii_case(n)).map(|p| p.1).collect::<Vec<_>>();
        let engine = pt("engine").first().copied().unwrap_or(Vec3::new(0.0, 0.5, 0.0));
        // GUESSED: boat engine points sit inside the hull (speed01 y -0.63, deck ~0.1-0.5) -> emit 0.9 m higher
        let eng = if boat { engine + Vec3::Y * 0.9 } else { engine };
        let w = |p: Vec3| xf.transform_point3(p);
        // smoke strength: light grows from LIGHT to HEAVY; dark from HEAVY down
        let smoke = if stage == 1 { 0.5 + 0.5 * ((l81 - f) / (l81 - h81)).clamp(0.0, 1.0) } else { 1.0 };
        let dark = if stage == 1 { 0.0 } else { 1.0 };
        let fire = if stage == 3 { 0.6 + 0.4 * ((f81 - f) / f81).clamp(0.0, 1.0) } else { 0.0 };
        let mut ems = Vec::new();
        let ex = pt("exhaust");
        if heli && !ex.is_empty() {
            for e in &ex { ems.push(Em { pos: w(*e), vel, smoke: smoke * 0.7, dark, fire: 0.0, scale }); }
            ems.push(Em { pos: w(eng), vel, smoke: 0.0, dark, fire, scale });
        } else {
            ems.push(Em { pos: w(eng), vel, smoke, dark, fire, scale });
        }
        st.ems.insert(name.to_string(), (ems, now));
    })
}

/// wreck80 API: a burning / smoking point this frame (engine space). intensity 0..1, fire = flames + black smoke.
pub(crate) fn burn80(pos: [f32; 3], intensity: f32, fire: bool) {
    if !on() { return; }
    let i = intensity.clamp(0.0, 1.0);
    if i <= 0.0 { return; }
    with(|st| st.burns.push(Em { pos: Vec3::from(pos), vel: Vec3::ZERO, smoke: i, dark: if fire { 1.0 } else { 0.4 }, fire: if fire { i } else { 0.0 }, scale: 1.0 + 0.3 * i }));
}

/// retail bitmaps of CarDamage-Smoke / CarDamage-Fire (see probe 10060) -> renderer cache keys
fn load_tex(renderer: &mut sr_render::Renderer) -> [Option<String>; 3] {
    let mut get = |names: &[&str], stem: &str| -> Option<String> {
        for b in names { if crate::sr2_assets::ensure_gpu(renderer, b, &[stem]).is_some() { log::info!("smoke80: texture {b} ({stem})"); return Some(crate::sr2_assets::key(b)); } }
        log::info!("smoke80: no texture for {stem} {names:?} (white soft card)");
        None
    };
    [get(&SMOKE_TEX, "cardamage-smoke"), get(&FIRE_TEX, "cardamage-fire"), get(&DARK_TEX, "cardamage-fire")]
}
/// VERIFIED names from cardamage-smoke / -fire.effect_pc (probe 10061, sheet out/s80/smoke80/tex_sheet.jpg); which one is the
/// main card = GUESSED: smk_vol_full02 (CarDamage-Smoke volume puff), ds_fire04 (CarDamage-Fire flame, alpha-masked -> additive
/// rgb*a), ds_smoke_brn02 (CarDamage-Fire smoke, tinted black).
const SMOKE_TEX: [&str; 2] = ["smk_vol_full02.tga", "ds_smoke_light_haze.tga"];
const FIRE_TEX: [&str; 1] = ["ds_fire04.tga"];
const DARK_TEX: [&str; 2] = ["ds_smoke_brn02.tga", "smk_vol_full02.tga"];

/// sr2_marker66 frame (// smoke80): step + this frame's damage smoke / fire cards.
pub(crate) fn cards80(renderer: &mut sr_render::Renderer, eye: Vec3) -> Vec<sr_render::ParticleCard> {
    if !on() { return Vec::new(); }
    let tex = with(|st| st.tex.clone());
    let tex = match tex { Some(t) => t, None => { let t = load_tex(renderer); with(|st| st.tex = Some(t.clone())); t } };
    with(|st| {
        let now = st.now();
        let dt = (now - st.last_t).clamp(0.0, 0.1);
        st.last_t = now;
        // emitters (drop stale: vehicle not drawn for 0.5 s = destroyed / hidden)
        st.ems.retain(|_, e| now - e.1 < 0.5);
        let mut all: Vec<(String, Em)> = st.ems.iter().flat_map(|(n, (v, _))| v.iter().enumerate().map(move |(i, e)| (format!("{n}#{i}"), *e))).collect();
        let burns = std::mem::take(&mut st.burns);
        all.extend(burns.into_iter().enumerate().map(|(i, e)| (format!("burn{i}"), e))); // stable per-call-order keys (moving wrecks)
        // Fade_Distance 150 (VERIFIED)
        all.retain(|(_, e)| (e.pos - eye).length() < 150.0);
        let glow81: Vec<(Vec3, f32, f32)> = if on81() { all.iter().filter(|(_, e)| e.fire > 0.0).map(|(_, e)| (e.pos, e.fire, e.scale)).collect() } else { Vec::new() }; // smoke81: fire glow
        thread_local! { static ACC: RefCell<HashMap<String, (f32, f32)>> = RefCell::new(HashMap::new()); }
        for (key, e) in all {
            let mut acc = ACC.with(|a| a.borrow().get(&key).copied().unwrap_or((0.0, 0.0)));
            st.emit(e, &mut acc, dt);
            ACC.with(|a| { a.borrow_mut().insert(key, acc); });
        }
        // damage loops (retail Ambient cues): nearest smoking / burning vehicles within 60 m
        let names: Vec<String> = st.vehs.keys().cloned().collect();
        for n in names {
            let pos = st.ems.get(&n).and_then(|e| e.0.first().map(|x| x.pos));
            let v = st.vehs.get_mut(&n).unwrap();
            let near = pos.is_some_and(|p| (p - eye).length() < 60.0);
            let want_s = near && (v.stage == 1 || v.stage == 2);
            let want_f = near && v.stage == 3;
            let p = pos.unwrap_or(Vec3::ZERO);
            for (want, h, cue) in [(want_s, &mut v.smoke_h, "SFX_STEAM_SM"), (want_f, &mut v.fire_h, "SFX_FIRE_LRG")] {
                let (live, _) = crate::sr2_sfx61::veh_live73(*h);
                if want && !live && *h >= 0 { *h = crate::sr2_sfx61::veh73(None, cue, p, 0.8, 1.0, true).unwrap_or(-1); log::info!("smoke80: {n} loop {cue} #{h}"); }
                else if want && live { crate::sr2_sfx61::veh_set73(*h, p, 0.8, 1.0); }
                else if !want && *h > 0 { crate::sr2_sfx61::stop61(*h); *h = 0; }
            }
            v.seen = false;
        }
        // step (Wind_Effect 1: GUESSED light wind +x)
        let wind = Vec3::new(0.6, 0.0, 0.25);
        for p in st.parts.iter_mut() {
            p.age += dt;
            p.vel.y += p.rise * dt;
            p.vel *= (1.0 - 0.9 * dt).max(0.0);
            p.pos += (p.vel + if p.add { Vec3::ZERO } else { wind }) * dt;
            p.rot += p.spin * dt;
        }
        st.parts.retain(|p| p.age < p.life);
        st.log_t += dt;
        if st.log_t > 3.0 { st.log_t = 0.0; if !st.parts.is_empty() { log::info!("smoke80: {} cards, {} emitting vehicles", st.parts.len(), st.ems.len()); } }
        let s81 = on81();
        let t_now = now;
        let mut out: Vec<sr_render::ParticleCard> = st.parts.iter().map(|p| {
            let k = p.age / p.life;
            let mut size = p.s0 + (p.s1 - p.s0) * k;
            // smoke81: keep the plume readable at 40-100 m (cards grow with distance, GUESSED; retail Fade_Distance 150)
            if s81 { let d = (p.pos - eye).length(); size *= (d / 40.0).clamp(1.0, if p.add { 1.5 } else { 1.9 }); }
            let t = &tex[p.tex as usize];
            let col = if p.add { let f = (1.0 - k) * (k * 8.0).min(1.0); [p.col[0] * f, p.col[1] * f, p.col[2] * f, 1.0] }
                else if s81 { [p.col[0], p.col[1], p.col[2], p.col[3] * (k * 12.0).min(1.0) * (1.0 - k).powf(0.7)] }
                else { [p.col[0], p.col[1], p.col[2], p.col[3] * (k * 5.0).min(1.0) * (1.0 - k)] };
            sr_render::ParticleCard { pos: p.pos, size, rotation: p.rot, colour: col, texture: t.clone(), uv: [0.0, 0.0, 1.0, 1.0], additive: p.add, soft: t.is_none() || s81, lit: !p.add && !s81, ..Default::default() }
        }).collect();
        // smoke81: flickering orange glow at each burning point (reads as fire from far away; GUESSED)
        for (i, (p, f, sc)) in glow81.iter().enumerate() {
            let fl = 0.8 + 0.2 * (t_now * 17.0 + i as f32 * 1.7).sin() * (t_now * 7.3).cos();
            let d = (*p - eye).length();
            let size = 1.4 * sc * (0.6 + 0.4 * f) * (d / 40.0).clamp(1.0, 1.5);
            out.push(sr_render::ParticleCard { pos: *p + Vec3::Y * 0.4, size, colour: [0.95 * fl, 0.4 * fl, 0.1 * fl, 1.0], texture: None, additive: true, soft: true, ..Default::default() });
        }
        out
    })
}

#[cfg(test)]
mod tests {
    /// smoke81 probe: does the retail boat / heli carry damage materials or textures? strings of the car_pc files.
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn smoke81_dmg_probe() {
        for v in ["boat_speed01", "heli_4dr_police01", "boat_yacht02", "car_4dr_police01"] {
            let Some(d) = crate::sr2_assets::mesh_file(&format!("{v}.car_pc")) else { eprintln!("smoke81p {v}.car_pc missing"); continue };
            let mut out: Vec<String> = Vec::new();
            let mut cur = Vec::new();
            for &b in d.iter().chain(std::iter::once(&0u8)) {
                if (0x20..0x7f).contains(&b) { cur.push(b); continue; }
                if cur.len() >= 4 { let s = String::from_utf8_lossy(&cur).to_string(); let l = s.to_ascii_lowercase(); if (l.contains(".tga") || l.contains("dmg") || l.contains("damage") || l.contains("dent") || l.contains("burn") || l.contains("char") || l.contains("scorch") || l.contains("fire") || l.contains("smoke")) && !out.contains(&s) { out.push(s); } }
                cur.clear();
            }
            eprintln!("smoke81p {v}.car_pc {} bytes: {out:?}", d.len());
        }
    }
    /// smoke80 probe: retail CarDamage-Smoke / -Fire / car_smoke / car_fire effect_pc bytes + bitmaps -> _engine_scratch/s80/smoke80/
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn smoke80_probe() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s80/smoke80");
        std::fs::create_dir_all(&dir).unwrap();
        let mut bms: Vec<(String, String)> = Vec::new();
        for stem in ["cardamage-smoke", "cardamage-fire", "car_smoke", "car_smoke02", "car_fire", "car_smoke_linger", "exp_big", "exp_boat"] {
            for ext in ["effect_pc", "g_effect_pc"] {
                let n = format!("{stem}.{ext}");
                let Some(d) = crate::sr2_assets::mesh_file(&n) else { eprintln!("smoke80p {n} missing"); continue };
                std::fs::write(dir.join(&n), &d).unwrap();
                let mut cur = Vec::new();
                for &b in d.iter().chain(std::iter::once(&0u8)) {
                    if (0x20..0x7f).contains(&b) { cur.push(b); continue; }
                    if cur.len() >= 5 { let s = String::from_utf8_lossy(&cur).to_string(); let l = s.to_ascii_lowercase(); if (l.ends_with(".tga") || l.ends_with(".dds")) && !bms.iter().any(|x| x.0 == l) { bms.push((l, stem.to_string())); } }
                    cur.clear();
                }
                eprintln!("smoke80p {n} {} bytes", d.len());
            }
        }
        for (b, stem) in bms {
            let Some((w, h, px)) = crate::sr2_assets::rgba(&b, &[&stem]) else { eprintln!("smoke80p bitmap {b} not found"); continue };
            let mut t = vec![0u8; 18];
            t[2] = 2; t[12] = w as u8; t[13] = (w >> 8) as u8; t[14] = h as u8; t[15] = (h >> 8) as u8; t[16] = 32; t[17] = 0x28;
            for p in px.chunks(4) { t.extend_from_slice(&[p[2], p[1], p[0], p[3]]); }
            std::fs::write(dir.join(&b), &t).unwrap();
            let am = px.chunks(4).map(|p| p[3] as f32).sum::<f32>() / (w * h) as f32;
            let amax = px.chunks(4).map(|p| p[3]).max().unwrap_or(0);
            eprintln!("smoke80p bitmap {b} {w}x{h} alpha mean {am:.1} max {amax} (from {stem})");
        }
        // vehicle damage fields in the tss01 vehicle tables
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().expect("install");
        for v in ["boat_speed01", "heli_4dr_police01", "boat_yacht02"] {
            if let Ok(x) = inst.xtbl(&format!("{v}_veh.xtbl")) { for r in x.records() { let mut kv = Vec::new(); r.walk(&mut |e, _| { let l = e.name.to_ascii_lowercase(); if !e.text.trim().is_empty() && ["hit", "damage", "smoke", "fire", "burn", "health", "explo", "effect"].iter().any(|k| l.contains(k)) { kv.push(format!("{}={}", e.name, e.text.trim())); } }); eprintln!("smoke80v {v} {kv:?}"); } }
        }
        for t in ["explosions.xtbl", "vehicle_damage.xtbl", "damage.xtbl"] {
            match inst.xtbl(t) { Ok(x) => { for r in x.records() { let n = r.str("Name").unwrap_or("").to_ascii_lowercase(); if ["boat", "plane", "car", "veh"].iter().any(|k| n.contains(k)) { let mut kv = Vec::new(); r.walk(&mut |e, _| { if !e.text.trim().is_empty() && kv.len() < 60 { kv.push(format!("{}={}", e.name, e.text.trim())); } }); eprintln!("smoke80t {t} {kv:?}"); } } } Err(e) => eprintln!("smoke80t {t}: {e:#}") }
        }
    }
}
