// SPDX-License-Identifier: Apache-2.0
//! player55: retail SR1 fall damage and the player's water effects.
//!
//! FALL (STILWATER_FALL55, default on; =0 = old). VERIFIED in the recompiled retail code:
//! - landing handler sub_82460BF0: in the jump state a drop of >= 2.5 m (float 0x82089AC8 = -2.5) plays
//!   action 50 `land hard`, in the panic-fall state (entered at `panic_fall_velocity` 12 m/s,
//!   gameplay_constants.xtbl) action 51 `land slam`; PML1.xtbl: land hard = GML1_FL_Hrd, land slam =
//!   GML1_FL_Slm, panic fall = gml1_fl_pan (anim_actions.xtbl: Blocking + Controller Block anims).
//!   The clip choice lives in stilwater-move sr1.rs (`Land55`).
//! - fall damage sub_82463668: drop = fall start y (human +564) - y; if drop > 4.0 m (float 0x8203815C):
//!   damage = max hit points (human +1908) * (drop - 4.0) * Human_fall_damage_percent (0x827ACE58 = 0.2,
//!   console var `fall_damage_percent`). Player max hp 1000 -> 5 m 200, 6 m 400, 8 m 800, >= 9 m dead
//!   (death33 smoked flow, ragdoll, hospital).
//! - OF_IMP_Landing (feedback.xtbl, "Player Landed") has 0/0 rumble: retail has no landing shake.
//!   GUESSED: drop measured from the highest point of the airborne phase.
//!
//! WATER FX (STILWATER_SWIMFX55, default on; =0 = none). VERIFIED spawn rules (recomp):
//! - water entry (generic water object sub_821550A8): contact speed >= 2.5 m/s (0x82055AD... float 2.5)
//!   spawns the size-class splash, > 9.0 m/s `wtr_splash_direction` (SFX_SPLASH_LG); class table
//!   0x8203B3E0 = foot/none/step/splash_sm/splash01/splash_lg + ripples ripple/none/none/ripple/ripple/ripple_lg.
//! - moving in water: ripple every 200 ms at >= 1.5 m/s, else every 500 ms (same function).
//! - swimming (sub_82469338): `wtr_swim` looping on 3 points of the body (one rig bone + the two hand
//!   bones +2348/+2352); a stroke ripple `wtr_ripple` on the water surface, at most every
//!   Human_swim_wave_interval = 75 ms.
//! - effect sizes from the .effect_xbox2 headers: wtr_ripple radius 1.63 m / 1.667 s, wtr_ripple_lg 7.65 m,
//!   wtr_splash01 0.91 m / 0.667 s, wtr_splash_direction 6.0 m / 0.834 s, wtr_swim card 0.38 m life 0.667 s;
//!   textures ds_wtr_ripple01 / ds_wtr_sparse / cf_wtr_drop_01 / ds_liquid_wht / ds_smoke_light_haze.
//! GUESSED: the human's size class (medium splash01 under 9 m/s), the particle motion (the emitter words
//! are not decoded), hand positions from the facing, spray rates.
//!
//! QA: STILWATER_FALL55_QA=<h>[,<h>...] lifts the player <h> m up (one per 9 s) once standing.

use glam::Vec3;
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

/// sub_82463668 (VERIFIED).
pub(crate) const FALL_DAMAGE_DROP: f32 = 4.0;
pub(crate) const FALL_DAMAGE_PERCENT: f32 = 0.2;
/// sub_821550A8 (VERIFIED).
const SPLASH_MIN_SPEED: f32 = 2.5;
const SPLASH_BIG_SPEED: f32 = 9.0;
const RIPPLE_FAST_SPEED: f32 = 1.5;
const RIPPLE_FAST_GAP: f32 = 0.2;
const RIPPLE_SLOW_GAP: f32 = 0.5;
/// Human_swim_wave_interval 75 ms (VERIFIED).
const STROKE_GAP: f32 = 0.075;

/// GUESSED: unlit, slightly blue-white water cards (lit cards came out as dark smoke, job 6504 swimb_06/16).
const WHITE: [f32; 3] = [0.92, 0.95, 1.0];

/// STILWATER_SWIMFX55_GAIN = alpha multiplier on the water fx cards (default 1.5, GUESSED).
fn fx_gain() -> f32 {
    static G: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *G.get_or_init(|| std::env::var("STILWATER_SWIMFX55_GAIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.5))
}

/// fix168b WADE168 (#269): STILWATER_WADE168=0 = c167_1 (no PC_WADE_WATER_L/R wading foley).
fn wade168_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_WADE168").is_ok_and(|v| v.trim() == "0"))
}
/// world120 (#77): STILWATER_WADE120=0 = old wading splash rule (clip phase; only the first step splashed in game).
fn wade120_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_WADE120").is_ok_and(|v| v.trim() == "0"))
}

pub(crate) fn fall_on() -> bool {
    stilwater_move::sr1::fall55_on()
}

/// road149 (#269): STILWATER_SWIMSND149=0 = old (no swim stroke / tread foley).
fn swimsnd149_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_SWIMSND149").is_ok_and(|v| v.trim() == "0"))
}

pub(crate) fn swimfx_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SWIMFX55").map_or(true, |v| v.trim() != "0"))
}

/// Retail fall damage for a drop (m) and max hit points.
pub(crate) fn fall_damage(drop: f32, max_hp: f32) -> f32 {
    if drop > FALL_DAMAGE_DROP { max_hp * (drop - FALL_DAMAGE_DROP) * fall123_percent() } else { 0.0 }
}

const TEX: [(&str, &str, &str); 5] = [
    // player55: the shared water textures live in always_loaded.peg_xbox2 (VERIFIED peg scan); only the drop is in wtr_swim.peg.
    ("always_loaded.peg_xbox2", "ds_wtr_ripple01.tga", "fx55_ripple"),
    ("always_loaded.peg_xbox2", "ds_wtr_sparse.tga", "fx55_sparse"),
    ("wtr_swim.peg_xbox2", "cf_wtr_drop_01.tga", "fx55_drop"),
    ("always_loaded.peg_xbox2", "ds_liquid_wht.tga", "fx55_liquid"),
    ("always_loaded.peg_xbox2", "ds_smoke_light_haze.tga", "fx55_haze"),
];

#[derive(Clone, Copy)]
struct P {
    pos: Vec3,
    vel: Vec3,
    age: f32,
    life: f32,
    size: (f32, f32),
    alpha: f32,
    tex: usize,
    gravity: f32,
    /// Flat on the water (ripple ring) instead of a billboard.
    flat: bool,
    rot: f32,
    floor: f32,
}

type TexMsg = Vec<(usize, Option<(u32, u32, Vec<u8>)>)>;

#[derive(Default)]
struct State {
    parts: Vec<P>,
    rng: u32,
    tex_rx: Option<Receiver<TexMsg>>,
    tex_tried: bool,
    tex: Vec<Arc<sr_render::GpuTexture>>,
    have: [bool; 5],
    /// Peak texture alpha (the retail water textures are very thin: alpha mean 10/255).
    amax: [f32; 5],
    ripple_t: f32,
    stroke_t: f32,
    spray_acc: f32,
    last: Option<(stilwater_move::sr1::Land55, Vec3)>,
    last_water: Option<(f32, Vec3)>,
    qa: Option<Vec<f32>>,
    qa_clock: f32,
    qa_wait: f32,
    logged_swim: bool,
    foot_step: Option<u8>,
    // world120 (#77): wading splash on every foot strike
    wading120: bool,
    strikes120: u32,
    stride120: f32,
    left120: bool,
    log120: f32,
    splashes120: u32,
    probe121: f32, // world121: wade121 probe log timer
    swim149_cue: String, // road149 SWIMSND149: current swim foley cue
    swim149_t: f32,
    swim149_clock: f32,
    swim149_n: u32,
}

thread_local! { static ST: RefCell<State> = RefCell::new(State { rng: 0x5eed_1234, ..Default::default() }); }

impl State {
    fn rnd(&mut self) -> f32 {
        self.rng = self.rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.rng >> 8) as f32 / (1u32 << 24) as f32
    }
    fn rs(&mut self) -> f32 {
        self.rnd() * 2.0 - 1.0
    }

    fn load_textures(&mut self, renderer: &mut sr_render::Renderer) {
        if !self.tex_tried {
            self.tex_tried = true;
            let (tx, rx) = channel();
            std::thread::Builder::new()
                .name("fx55-tex".into())
                .spawn(move || {
                    let Some(dir) = crate::audio::default_packs_dir() else { return };
                    let Ok(packs) = sr_formats::vpp::PackSet::open_dir(&dir) else { return };
                    let assets = sr_character::Assets::from_packset(Arc::new(packs));
                    let v: TexMsg = TEX
                        .iter()
                        .enumerate()
                        .map(|(i, (peg, tex, _))| (i, assets.texture(&[peg.to_string()], tex).map(|t| (t.width as u32, t.height as u32, t.rgba.clone()))))
                        .collect();
                    let _ = tx.send(v);
                })
                .ok();
            self.tex_rx = Some(rx);
        }
        if let Some(rx) = &self.tex_rx
            && let Ok(v) = rx.try_recv()
        {
            for (i, r) in v {
                match r {
                    Some((w, h, px)) => {
                        let n = (px.len() / 4).max(1) as f32;
                        let am = px.chunks_exact(4).map(|c| c[3] as f32).sum::<f32>() / n;
                        let ax = px.chunks_exact(4).map(|c| c[3]).max().unwrap_or(255);
                        let rgb = px.chunks_exact(4).fold([0.0f32; 3], |a, c| [a[0] + c[0] as f32, a[1] + c[1] as f32, a[2] + c[2] as f32]).map(|v| v / n);
                        self.amax[i] = (ax as f32 / 255.0).max(0.05);
                        let mut d = sr_render::TextureData::from_rgba(TEX[i].2, w, h, px);
                        d.alpha = sr_render::AlphaMode::Blend;
                        self.tex.push(renderer.upload_texture(&d));
                        self.have[i] = true;
                        log::info!("player55: water fx texture {} ({}) {w}x{h} alpha mean {am:.0} max {ax} rgb mean {rgb:.0?}", TEX[i].1, TEX[i].0);
                    }
                    None => log::warn!("player55: water fx texture {} not found in {}", TEX[i].1, TEX[i].0),
                }
            }
            self.tex_rx = None;
        }
    }

    fn ripple(&mut self, at: Vec3, radius: f32, life: f32, alpha: f32) {
        let rot = self.rnd() * std::f32::consts::TAU;
        self.parts.push(P { pos: at + Vec3::Y * 0.06, vel: Vec3::ZERO, age: 0.0, life, size: (radius * 0.15, radius), alpha, tex: 0, gravity: 0.0, flat: true, rot, floor: at.y });
    }

    /// Water entry splash (retail class splash01 / big wtr_splash_direction; motion GUESSED).
    fn splash(&mut self, at: Vec3, speed: f32) {
        let big = speed > SPLASH_BIG_SPEED;
        let k = if big { (speed / SPLASH_BIG_SPEED).min(2.5) } else { 1.0 };
        // hostage55: STILWATER_SPLASHBIG55 (default on, =0 old): the big entry splash scaled towards the
        // retail wtr_splash_direction header radius 6.0 m (vs splash01 0.91 m): wider crown, more and bigger
        // columns, a tall centre plume and more drops. Sizes GUESSED from the header radius ratio.
        let big55 = big && std::env::var("STILWATER_SPLASHBIG55").map_or(true, |v| v.trim() != "0");
        let (n_col, n_drop, up, r) = if big55 { (46, 120, 8.0 * k, 1.8) } else if big { (26, 60, 7.0 * k, 0.9) } else { (12, 28, 3.6, 0.45) };
        if big55 {
            // centre plume: tall, slow-growing sheets straight up
            for _ in 0..10 {
                let off = Vec3::new(self.rs(), 0.0, self.rs()) * 0.35;
                let rot = self.rnd() * 6.28;
                let s0 = 1.0 + 0.5 * self.rnd();
                let vup = up * (1.0 + 0.3 * self.rnd());
                self.parts.push(P { pos: at + off + Vec3::Y * 0.2, vel: off * 0.6 + Vec3::Y * vup, age: 0.0, life: 1.6, size: (s0, s0 * 3.0), alpha: 1.0, tex: 3, gravity: -9.8, flat: false, rot, floor: at.y });
            }
        }
        for _ in 0..n_col {
            let a = self.rnd() * std::f32::consts::TAU;
            let rr = r * self.rnd().sqrt();
            let off = Vec3::new(a.cos() * rr, 0.0, a.sin() * rr);
            let vel = off * 1.6 + Vec3::Y * up * (0.55 + 0.45 * self.rnd());
            let s0 = if big55 { 1.1 } else if big { 0.7 } else { 0.35 } * (0.8 + 0.4 * self.rnd());
            let rot = self.rnd() * 6.28;
            let life = if big { 1.3 } else { 0.9 } * (0.8 + 0.4 * self.rnd());
            self.parts.push(P { pos: at + off + Vec3::Y * 0.1, vel, age: 0.0, life, size: (s0, s0 * 2.2), alpha: 0.95, tex: 3, gravity: -9.8, flat: false, rot, floor: at.y });
        }
        for _ in 0..n_drop {
            let a = self.rnd() * std::f32::consts::TAU;
            let h = 0.4 + 0.6 * self.rnd();
            let vel = Vec3::new(a.cos(), 0.0, a.sin()) * (1.5 + 2.5 * self.rnd()) * if big { 1.8 } else { 1.0 } + Vec3::Y * up * h;
            let s0 = if big55 { 0.18 } else if big { 0.12 } else { 0.08 } * (0.7 + 0.6 * self.rnd());
            let life = 0.7 + 0.8 * self.rnd();
            self.parts.push(P { pos: at + Vec3::Y * 0.1, vel, age: 0.0, life, size: (s0, s0), alpha: 1.0, tex: 2, gravity: -9.8, flat: false, rot: 0.0, floor: at.y });
        }
        // haze puffs at the base
        for _ in 0..if big55 { 8 } else if big { 4 } else { 2 } {
            let off = Vec3::new(self.rs(), 0.0, self.rs()) * r;
            let rot = self.rnd() * 6.28;
            self.parts.push(P { pos: at + off + Vec3::Y * 0.3, vel: off * 0.8 + Vec3::Y * 0.6, age: 0.0, life: 1.2, size: (r * 1.0, r * 2.2), alpha: 0.12, tex: 4, gravity: 0.0, flat: false, rot, floor: at.y - 1.0 });
        }
        if big {
            self.ripple(at, 7.65, 2.2, 0.8); // wtr_ripple_lg
        }
        self.ripple(at, 1.63, 1.667, 0.9); // wtr_ripple
    }

    /// wtr_splash_foot (wtr_splash_sm, radius 1.16 m in the header): a small spray + ripple at a foot (motion GUESSED).
    fn foot_splash(&mut self, at: Vec3, speed: f32) {
        let k = (speed / 4.5).clamp(0.4, 1.5);
        for _ in 0..8 {
            let a = self.rnd() * std::f32::consts::TAU;
            let vel = Vec3::new(a.cos(), 0.0, a.sin()) * (0.6 + 0.8 * self.rnd()) + Vec3::Y * (1.2 + 1.5 * self.rnd()) * k;
            let s = 0.04 + 0.04 * self.rnd();
            self.parts.push(P { pos: at + Vec3::Y * 0.05, vel, age: 0.0, life: 0.6, size: (s, s), alpha: 1.0, tex: 2, gravity: -9.8, flat: false, rot: 0.0, floor: at.y - 0.02 });
        }
        for _ in 0..3 {
            let vel = Vec3::new(self.rs(), 0.0, self.rs()) * 0.4 + Vec3::Y * (0.8 + 0.8 * self.rnd()) * k;
            let rot = self.rnd() * 6.28;
            self.parts.push(P { pos: at + Vec3::Y * 0.1, vel, age: 0.0, life: 0.5, size: (0.12, 0.3 * k), alpha: 0.9, tex: 3, gravity: -6.0, flat: false, rot, floor: at.y - 0.02 });
        }
        self.ripple(at, 0.6, 1.0, 0.8);
    }

    /// wtr_swim: sparse spray + drops at a body point (size 0.38 m, life 0.667 s from the effect file).
    fn spray(&mut self, at: Vec3, fwd: Vec3, strong: f32) {
        let vel = Vec3::new(self.rs(), 0.0, self.rs()) * 0.5 + fwd * 0.6 + Vec3::Y * (0.8 + 1.2 * self.rnd()) * strong;
        let rot = self.rnd() * 6.28;
        self.parts.push(P { pos: at, vel, age: 0.0, life: 0.667, size: (0.19, 0.38), alpha: 0.85, tex: 1, gravity: -6.0, flat: false, rot, floor: at.y - 0.05 });
        if self.rnd() < 0.7 {
            let vel = Vec3::new(self.rs(), 0.0, self.rs()) * 0.8 + Vec3::Y * (1.2 + 1.5 * self.rnd()) * strong;
            let s = 0.04 + 0.04 * self.rnd();
            self.parts.push(P { pos: at, vel, age: 0.0, life: 0.6, size: (s, s), alpha: 1.0, tex: 2, gravity: -9.8, flat: false, rot: 0.0, floor: at.y - 0.05 });
        }
    }

    fn step(&mut self, dt: f32) {
        for p in &mut self.parts {
            p.age += dt;
            p.vel.y += p.gravity * dt;
            p.pos += p.vel * dt;
            if !p.flat && p.pos.y < p.floor && p.vel.y < 0.0 {
                p.age = p.life; // fell back into the water
            }
        }
        self.parts.retain(|p| p.age < p.life);
        if self.parts.len() > 1500 {
            let n = self.parts.len() - 1500;
            self.parts.drain(..n);
        }
    }

    fn cards(&self) -> Vec<sr_render::ParticleCard> {
        let mut out = Vec::new();
        for p in &self.parts {
            if !self.have[p.tex] {
                continue;
            }
            let f = (p.age / p.life).clamp(0.0, 1.0);
            let size = p.size.0 + (p.size.1 - p.size.0) * if p.flat { 1.0 - (1.0 - f) * (1.0 - f) } else { f };
            // GUESSED look: alpha normalised to the texture peak (as heli50 did for the same thin retail textures) x fxgain.
            let a = (p.alpha * (1.0 - f) * (f * 12.0).min(1.0) * fx_gain() / self.amax[p.tex]).min(1.0 / self.amax[p.tex]);
            if a < 0.01 {
                continue;
            }
            // GUESSED: cf_wtr_drop_01 is a round droplet; at full size/alpha it read as soap bubbles (job 6505 swimc).
            let (size, a) = if p.tex == 2 { (size * 0.4, a * 0.5) } else { (size, a) };
            let tex = Some(TEX[p.tex].2.to_string());
            if p.flat {
                // Flat quad on the water: a world-yaw beam along +Z of length 2r and half width r.
                let (s, c) = p.rot.sin_cos();
                let along = Vec3::new(-s, 0.0, c);
                out.push(sr_render::ParticleCard { pos: p.pos - along * size, axis: along * (2.0 * size), size, colour: [WHITE[0], WHITE[1], WHITE[2], a], texture: tex, lit: false, world_yaw: Some(p.rot), ..Default::default() });
            } else {
                out.push(sr_render::ParticleCard { pos: p.pos, size, colour: [WHITE[0], WHITE[1], WHITE[2], a], texture: tex, lit: false, rotation: p.rot + p.age * 0.5, ..Default::default() });
            }
        }
        out
    }
}

/// One frame, after the player moved (app.rs). Fall damage, landing / water fx, the QA drop.
pub(crate) fn frame(dt: f32, player: &mut crate::player::Player, combat: &mut crate::combat::Combat, renderer: &mut sr_render::Renderer, water: &dyn Fn(f32, f32) -> Option<f32>) {
    let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
    ST.with(|st| {
        let st = &mut *st.borrow_mut();
        qa(st, dt, player, combat);
        qa166(dt, player, combat); // fall166
        let out = player.move_output().filter(|_| player.active && !player.in_vehicle()).cloned();
        if let Some(o) = &out {
            // ---- landing: fall damage
            if let Some(l) = o.land55
                && st.last != Some((l, o.position))
            {
                st.last = Some((l, o.position));
                let max = combat.ctl.health.health.maximum;
                let dmg = if fall_on() { fall_damage(l.drop, max) } else { 0.0 };
                let mut applied = 0.0;
                let mut killed = false;
                if dmg > 0.0 && combat.loaded() && !qa_nodmg166() {
                    let packet = sr_gameplay::DamagePacket { amount: dmg, kind: sr_gameplay::DamageKind::Fall, target: sr_gameplay::DamageTarget::Player, impulse: Vec3::ZERO, cause: sr_gameplay::DeathCause::Fall };
                    let e = sr_gameplay::apply_damage(&mut combat.ctl.health, packet, o.position);
                    applied = e.applied;
                    killed = e.killed;
                }
                log::info!(
                    "player55: LANDED drop {:.2} m fall speed {:.1} m/s kind {} ({}) -> fall damage {:.0} applied {:.0} hp {:.0}/{:.0}{} at {:.1?} | {}",
                    l.drop,
                    l.speed,
                    l.kind,
                    ["land", "land hard (GML1_FL_Hrd)", "land slam (GML1_FL_Slm)"][l.kind.min(2) as usize],
                    dmg,
                    applied,
                    combat.ctl.health.health.current,
                    max,
                    if killed { " KILLED (smoked)" } else { "" },
                    o.position,
                    line166(&l, max)
                );
            }
            // ---- water entry splash
            if let Some(v) = o.water55
                && st.last_water != Some((v, o.position))
            {
                st.last_water = Some((v, o.position));
                let wy = water(o.position.x, o.position.z).unwrap_or(o.position.y);
                let at = Vec3::new(o.position.x, wy, o.position.z);
                log::info!("player55: ENTERED WATER at {v:.1} m/s -> {} at {at:.1?}", if v > SPLASH_BIG_SPEED { "wtr_splash_direction (big)" } else if v >= SPLASH_MIN_SPEED { "wtr_splash01" } else { "ripple only" });
                if swimfx_on() {
                    if v >= SPLASH_MIN_SPEED {
                        st.splash(at, v);
                        crate::sfx::play(if v > SPLASH_BIG_SPEED { "SFX_SPLASH_LG" } else { "SFX_SPLASH" }, Some(at), 1.0);
                    } else {
                        st.ripple(at, 1.63, 1.667, 0.9);
                    }
                }
            }
        }
        if !swimfx_on() {
            return;
        }
        st.load_textures(renderer);
        // ---- swimming: ripples + wtr_swim spray
        if player.swimming()
            && let Some(o) = &out
        {
            let p = o.position;
            let wy = water(p.x, p.z).unwrap_or(p.y);
            let speed = o.speed;
            let f = o.facing;
            let fwd = Vec3::new(-f.sin(), 0.0, -f.cos());
            let right = Vec3::new(-fwd.z, 0.0, fwd.x);
            if !st.logged_swim {
                st.logged_swim = true;
                log::info!("player55: swimming ({:?} clip {} speed {speed:.2}) water y {wy:.2} body y {:.2}", o.state, o.animation.name, p.y);
            }
            st.ripple_t -= dt;
            if st.ripple_t <= 0.0 {
                st.ripple_t = if speed >= RIPPLE_FAST_SPEED { RIPPLE_FAST_GAP } else { RIPPLE_SLOW_GAP };
                let at = Vec3::new(p.x, wy, p.z) - fwd * 0.3;
                st.ripple(at, 1.63, 1.667, if speed > 0.2 { 0.75 } else { 0.5 });
            }
            let swimming = o.state == stilwater_move::sr1::Sr1State::Swim;
            // road149 SWIMSND149 (#269, default ON, =0 old = silent): retail GML1.xtbl swim states carry a Sound ID
            // (swim / swim_slow gml1_bs_swim_breast -> ANI_GML1_SWIM_BSTROKE01, swim-crawl -> ANI_GML1_SWIM_CRAWL01,
            // tread gml1_bs_swim_tred -> ANI_GML1_SWIM_TREAD01); anim_foley.xtbl plays foley <ID>_1 one-shot at
            // frame 1 of the clip (VERIFIED tables; foley.xtbl bank Animation, vol 0.75, 1..20 m). Fired on clip
            // start + every loop wrap; if the clip clock does not advance, every clip duration (GUESSED fallback).
            if swimsnd149_on() {
                let n = o.animation.name.to_ascii_lowercase();
                let cue = if n.contains("crawl") { "ANI_GML1_SWIM_CRAWL01_1" } else if n.contains("tred") || !swimming { "ANI_GML1_SWIM_TREAD01_1" } else { "ANI_GML1_SWIM_BSTROKE01_1" };
                let dur = if o.animation.duration > 0.2 { o.animation.duration } else { 1.2 };
                let t = o.animation.time;
                let fire = if st.swim149_cue != cue {
                    st.swim149_cue = cue.to_owned();
                    true
                } else {
                    st.swim149_clock += dt;
                    let wrapped = t + 1e-3 < st.swim149_t;
                    let stuck = (t - st.swim149_t).abs() < 1e-5;
                    wrapped || (stuck && st.swim149_clock >= dur) || st.swim149_clock >= dur * 1.5
                };
                st.swim149_t = t;
                if fire {
                    st.swim149_clock = 0.0;
                    st.swim149_n += 1;
                    crate::sfx::play(cue, Some(Vec3::new(p.x, wy, p.z)), 1.0);
                    if st.swim149_n <= 8 || st.swim149_n % 20 == 0 {
                        log::info!("swimsnd149: #{} {cue} clip {} t {t:.2}/{dur:.2} state {:?} speed {speed:.2}", st.swim149_n, o.animation.name, o.state);
                    }
                }
            }
            // stroke: the hands enter the water twice per clip loop (breast: both hands, crawl: alternating) GUESSED.
            let phase = if o.animation.duration > 0.0 { (o.animation.time / o.animation.duration).fract() } else { 0.0 };
            st.stroke_t -= dt;
            if swimming && st.stroke_t <= 0.0 && (phase * 2.0).fract() < 0.12 {
                st.stroke_t = STROKE_GAP.max(o.animation.duration * 0.3);
                let side = if phase < 0.5 { 1.0 } else { -1.0 };
                let at = Vec3::new(p.x, wy, p.z) + fwd * 0.6 + right * 0.3 * side;
                st.ripple(at, 0.9, 1.2, 0.8);
                for _ in 0..6 {
                    st.spray(at + Vec3::Y * 0.05, fwd, 1.3);
                }
            }
            // wtr_swim looping on 3 points (body + both hands): rate GUESSED.
            let rate = if swimming { 18.0 + 6.0 * speed } else { 5.0 };
            st.spray_acc += rate * dt;
            while st.spray_acc >= 1.0 {
                st.spray_acc -= 1.0;
                let k = (st.rnd() * 3.0) as usize;
                let at = Vec3::new(p.x, wy + 0.03, p.z)
                    + match k {
                        0 => fwd * 0.35,
                        1 => fwd * 0.55 + right * 0.35,
                        _ => fwd * 0.55 - right * 0.35,
                    };
                st.spray(at, fwd, if swimming { 1.0 } else { 0.5 });
            }
        } else {
            st.logged_swim = false;
            st.spray_acc = 0.0;
            st.swim149_cue.clear(); // road149
            // ---- wading: wtr_splash_foot (= wtr_splash_sm, SFX_WATER_STEP) per footstep while the water is under
            // 1.2 m deep (sub_8246A718: depth float 0x827AC074 = 1.2, foot bones +2364/+2368, VERIFIED). Steps =
            // two per walk/run loop (GUESSED: the retail trigger is the clip's foot tag).
            if let Some(o) = &out {
                let p = o.position;
                let depth = water(p.x, p.z).map(|w| w - p.y);
                let moving = matches!(o.state, stilwater_move::sr1::Sr1State::Walk | stilwater_move::sr1::Sr1State::Run | stilwater_move::sr1::Sr1State::Sprint) && o.speed > 0.4;
                // world121 (#77 verify): 1 Hz probe of water depth under the player (log only).
                st.probe121 -= dt;
                if st.probe121 <= 0.0 {
                    st.probe121 = 1.0;
                    log::info!("wade121 probe: pos ({:.1},{:.2},{:.1}) water {:?} depth {:?} state {:?} speed {:.2} splashes {}", p.x, p.y, p.z, water(p.x, p.z), depth, o.state, o.speed, st.splashes120);
                }
                if let (Some(d), true) = (depth, moving)
                    && d > 0.02
                    && d < 1.2
                {
                    let phase = if o.animation.duration > 0.0 { (o.animation.time / o.animation.duration).fract() } else { 0.0 };
                    // world120 (#77, STILWATER_WADE120, default ON; =0 = the old clip-phase rule): the old rule read
                    // o.animation.time, which does not advance for the looping locomotion clips (movement.rs keeps its own
                    // clip clock) -> only the first step splashed. Now: a splash on entry + on every foot strike of the
                    // clip (movement.rs foot115 strikes), distance stride fallback (sfx.rs old rule, GUESSED) if none come.
                    let mut fire: Option<bool> = None;
                    if wade120_on() {
                        let (n, left) = crate::movement::strikes120();
                        if !st.wading120 {
                            st.wading120 = true;
                            st.left120 = !left;
                            fire = Some(st.left120);
                            st.stride120 = 0.0;
                        } else if n != st.strikes120 {
                            fire = Some(left);
                            st.left120 = left;
                            st.stride120 = 0.0;
                        } else {
                            st.stride120 += o.speed * dt;
                            if st.stride120 >= (0.45 + o.speed * 0.16).clamp(0.6, 1.5) * 1.5 {
                                st.stride120 = 0.0;
                                st.left120 = !st.left120;
                                fire = Some(st.left120);
                            }
                        }
                        st.strikes120 = n;
                        st.log120 -= dt;
                        if st.log120 <= 0.0 {
                            st.log120 = 2.0;
                            log::info!("wade120: depth {d:.2} speed {:.2} state {:?} anim t {:.2}/{:.2} strikes {n} splashes {}", o.speed, o.state, o.animation.time, o.animation.duration, st.splashes120);
                        }
                    } else {
                        let step = (phase * 2.0) as u8;
                        if st.foot_step != Some(step) {
                            st.foot_step = Some(step);
                            fire = Some(step != 0); // step 0 = right foot (+0.12), as before
                        }
                        st.log120 -= dt; // world120b: same log for the old rule (A/B count)
                        if st.log120 <= 0.0 {
                            st.log120 = 2.0;
                            log::info!("wade120 OLD: depth {d:.2} speed {:.2} state {:?} anim t {:.2}/{:.2} splashes {}", o.speed, o.state, o.animation.time, o.animation.duration, st.splashes120 + u32::from(fire.is_some()));
                        }
                    }
                    if let Some(left) = fire {
                        st.splashes120 += 1;
                        let f = o.facing;
                        let fwd = Vec3::new(-f.sin(), 0.0, -f.cos());
                        let right = Vec3::new(-fwd.z, 0.0, fwd.x);
                        let at = Vec3::new(p.x, p.y + d, p.z) + right * if left { -0.12 } else { 0.12 } + fwd * 0.25;
                        st.foot_splash(at, o.speed);
                        crate::sfx::play("SFX_WATER_STEP", Some(at), 0.8);
                        // fix168b WADE168 (#269, default ON, STILWATER_WADE168=0 = c167_1): the player module caches the foley ids
                        // PC_JUMP, PC_WADE_WATER_L, PC_WADE_WATER_R together (sub_8243D628, VERIFIED exe strings + hash lookups);
                        // foley.xtbl: Movement bank, mov_wa_wade_1/3.wav, vol 0.75, 1..20 m. Played on every wading foot strike
                        // (left / right by foot) next to the splash sound = GUESSED use (the reading caller is not traced).
                        if wade168_on() { crate::sfx::play(if left { "PC_WADE_WATER_L" } else { "PC_WADE_WATER_R" }, Some(at), 1.0); }
                    }
                } else {
                    st.foot_step = None;
                    st.wading120 = false;
                    st.strikes120 = crate::movement::strikes120().0;
                }
            }
        }
        st.step(dt);
        combat.extra_cards.retain(|c| !c.texture.as_deref().is_some_and(|t| t.starts_with("fx55_")));
        combat.extra_cards.extend(st.cards());
    });
}

/// STILWATER_FALL55_QA=<h>[,<h>...]: lift the player <h> m straight up (one drop per 9 s, once standing).
fn qa(st: &mut State, dt: f32, player: &mut crate::player::Player, combat: &crate::combat::Combat) {
    if st.qa.is_none() {
        let Ok(v) = std::env::var("STILWATER_FALL55_QA") else { return };
        st.qa = Some(v.split(',').rev().filter_map(|x| x.trim().parse::<f32>().ok()).collect());
        st.qa_wait = 4.0;
    }
    let ready = player.ready() && (player.grounded() || player.swimming()) && !player.in_vehicle() && combat.loaded() && !combat.ctl.health.health.is_dead();
    if !ready {
        return;
    }
    st.qa_clock += dt;
    if st.qa.as_ref().is_some_and(|q| q.is_empty()) {
        // STILWATER_SWIM55_QA=1: after the drops, swim to the camera's right 6 s (sprint = crawl the last 3 s), tread 3 s, repeat.
        if std::env::var("STILWATER_SWIM55_QA").is_ok_and(|v| v.trim() == "1") && player.swimming() && st.qa_clock > 2.0 {
            let t = (st.qa_clock - 2.0) % 9.0;
            let k = crate::player::WalkKeys { right: t < 6.0, run: (3.0..6.0).contains(&t), ..Default::default() };
            player.move_demo_keys = Some(k);
        }
        return;
    }
    if st.qa_clock < st.qa_wait {
        return;
    }
    let Some(h) = st.qa.as_mut().and_then(|q| q.pop()) else { return };
    st.qa_clock = 0.0;
    st.qa_wait = std::env::var("STILWATER_FALL166_QA_GAP").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|g| *g >= 2.0).unwrap_or(9.0); // fall166
    let p = player.position();
    let f = player.facing();
    log::info!("player55 QA: drop from {h:.1} m (feet {p:.2?} -> y {:.2}), hp {:.0}", p.y + h, combat.ctl.health.health.current);
    player.place(p + Vec3::Y * h, f);
}


/// fall166 QA (live game loop): STILWATER_FALL166_QA_RUN="<t0>,<t1>[,s][,j<t>..]" holds forward (s = + sprint, j<t> = tap jump at t) from t0 to t1 s after the player
/// is first ready (camera-relative: aim it with --look); STILWATER_FALL166_LOG=1 logs every controller state / clip change with
/// the feet height, so air / fall / landing clips on stairs, curbs, slopes and ledges show in the log.
fn qa166(dt: f32, player: &mut crate::player::Player, combat: &crate::combat::Combat) {
    thread_local! { static C: std::cell::Cell<(f32, bool)> = const { std::cell::Cell::new((0.0, false)) }; static L: RefCell<(String, String)> = RefCell::new((String::new(), String::new())); }
    if std::env::var("STILWATER_FALL166_LOG").is_ok_and(|v| v.trim() == "1") && let Some(o) = player.move_output() {
        let (st, an) = (o.state.name().to_string(), o.animation.name.clone());
        let y = o.position.y;
        let ground = player.grounded();
        L.with(|l| {
            let mut l = l.borrow_mut();
            if l.0 != st || l.1 != an {
                log::info!("fall166 log: t {:.2} state {st} clip {an} y {y:.2} grounded {ground} pos {:.1?}", C.with(|c| c.get().0), o.position);
                *l = (st, an);
            }
        });
    }
    let Ok(v) = std::env::var("STILWATER_FALL166_QA_RUN") else { return };
    let q: Vec<&str> = v.split(',').map(str::trim).collect();
    let (Some(t0), Some(t1)) = (q.first().and_then(|x| x.parse::<f32>().ok()), q.get(1).and_then(|x| x.parse::<f32>().ok())) else { return };
    let ready = player.ready() && !player.in_vehicle() && combat.loaded();
    let (mut t, mut on) = C.with(|c| c.get());
    if ready || t > 0.0 {
        t += dt;
    }
    let want = (t0..t1).contains(&t);
    // ",j<t>" fields: tap jump for 0.1 s at t (climb / vault QA, #273)
    let jump = q.iter().skip(2).filter_map(|x| x.strip_prefix('j').and_then(|v| v.parse::<f32>().ok())).any(|j| (j..j + 0.1).contains(&t));
    if want {
        player.move_demo_keys = Some(crate::player::WalkKeys { forward: true, run: q.iter().skip(2).any(|x| *x == "s"), jump, ..Default::default() });
    } else if on {
        player.move_demo_keys = None;
    }
    if want != on {
        log::info!("fall166 QA run: {} at t {t:.2} pos {:.1?}", if want { "start" } else { "stop" }, player.position());
    }
    on = want;
    C.with(|c| c.set((t, on)));
}

/// fall166 QA: STILWATER_FALL166_QA_NODMG=1 logs the fall damage but does not apply it (all drops in one run).
fn qa_nodmg166() -> bool {
    std::env::var("STILWATER_FALL166_QA_NODMG").is_ok_and(|v| v.trim() == "1")
}

/// fall166: one landing, new (retail) vs old (c165_1 = apex drop x FALL123 0.05) for the logs (game + --move-script).
pub(crate) fn line166(l: &stilwater_move::sr1::Land55, max: f32) -> String {
    let new = fall_damage(l.drop, max);
    let old = if l.old > FALL_DAMAGE_DROP { max * (l.old - FALL_DAMAGE_DROP) * 0.05 } else { 0.0 };
    format!("fall166: retail drop {:.2} m -> {:.0} ({:.0} % of {:.0}){} | old apex drop {:.2} m x 0.05 -> {:.0}", l.drop, new, 100.0 * new / max.max(1.0), max, if new >= max { " LETHAL" } else { "" }, l.old, old)
}

/// coord123 FALL123 (#119 USER s123 11:39 'fall damage kills me no matter the height'; USER log: 6.2 m -> 445 hp, 11 m / 17 m dead):
/// the recomp read 0.2 of max hp per metre over 4 m (9 m = dead) does not match the USER's retail experience - either the decode or the
/// hit-point scale is off. GUESSED 0.05 per metre: 6 m 10 %, 11 m 35 %, 16 m 60 %, ~24 m dead. STILWATER_FALL123=0 = the 0.2 read;
/// STILWATER_FALL123_PERCENT=<x> overrides.
pub(crate) fn fall123_percent() -> f32 {
    static P: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *P.get_or_init(|| {
        // fall166 (#119 s166): retail value VERIFIED twice: cvar table (fall_damage_percent 0x827ACE58 = 0x3E4CCCCD = 0.2) and
        // the code path sub_82463668 -> sub_824470D0 (player damage multiplier human +2068 = 1.0, sub_8243DAE8 / sub_821BAD38;
        // only a drug's Damage_Reduction % lowers it). The USER's 'too strong' came from measuring the drop from the jump apex
        // and from any air phase; FALL166 measures it like retail (stilwater-move sr1.rs fall166). STILWATER_FALL166=0 = FALL123.
        if stilwater_move::sr1::fall166_on() && std::env::var("STILWATER_FALL123_PERCENT").is_err() { return FALL_DAMAGE_PERCENT; }
        if std::env::var("STILWATER_FALL123").is_ok_and(|v| v.trim() == "0") { return FALL_DAMAGE_PERCENT; }
        std::env::var("STILWATER_FALL123_PERCENT").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|x| x.is_finite() && *x >= 0.0).unwrap_or(0.05)
    })
}
