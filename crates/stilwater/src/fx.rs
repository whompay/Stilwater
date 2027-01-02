// SPDX-License-Identifier: Apache-2.0
//! combat: short-lived CPU particles for gunfire (muzzle flash, tracers,
//! impact sparks / dust / chips, blood), drawn as `sr_render::ParticleCard`s.
//!
//! Textures are the game's own effect textures (uploaded by combat.rs, see
//! `combat::FX_TEXTURES`): `ds_exp_flare_hot` (`bullethit_me`) for flashes,
//! sparks and tracers, `ds_smoke_light05` (`muzz_handgun`) / `ds_smoke_light03`
//! (`bullethit_co`) for smoke and dust, `ds_rock_gray_lt01` (`bullethit_co`)
//! for chips, `ds_bloodmist01` / `ds_bloodhit01` / `ds_blooddrops01`
//! (`blood-hit01`) for blood. The motion (counts, speeds, sizes, lifetimes,
//! colours) is ours: the emitter words of `.effect_xbox2` files are not
//! decoded yet (`sr-effects` exposes them raw), so the retail effects
//! (`muzz_handgun`, `bullethit_co`, `blood-hit01`, ...) are not played as
//! authored.

use glam::Vec3;
use sr_render::ParticleCard;

pub const TEX_FLARE: &str = "ds_exp_flare_hot.tga";
pub const TEX_SMOKE: &str = "ds_smoke_light05.tga";
pub const TEX_DUST: &str = "ds_smoke_light03.tga";
pub const TEX_ROCK: &str = "ds_rock_gray_lt01.tga";
pub const TEX_BLOOD_MIST: &str = "ds_bloodmist01.tga";
pub const TEX_BLOOD_HIT: &str = "ds_bloodhit01.tga";
pub const TEX_BLOOD_DROPS: &str = "ds_blooddrops01.tga";
/// play121b FXHIT121: textures of retail melee_hit.effect_xbox2 (melee_hit.peg_xbox2, VERIFIED names in the effect file).
pub const TEX_MH_DROP: &str = "ds_water_drop.tga";
pub const TEX_MH_STAR: &str = "glare_star.tga";
pub const TEX_MH_SPARSE: &str = "ds_wtr_sparse.tga";
/// play122 #89: ds_wtr_ripple01 IS in melee_hit.peg_xbox2 (VERIFIED: that peg holds only ds_water_drop + ds_wtr_ripple01);
/// ds_wtr_sparse is in no preload/misc/pegfiles peg, so the sparse card uses the ripple (GUESSED substitute).
pub const TEX_MH_RIPPLE: &str = "ds_wtr_ripple01.tga";
/// play122 #89: glare_star.tga is in NO preload/misc/pegfiles peg (VERIFIED scan); camera_flash.peg_xbox2 (preload_lower)
/// holds glare_star_white.tga -> used for the star card (GUESSED substitute, smaller + dimmer than before).
pub const TEX_MH_STAR_W: &str = "glare_star_white.tga";

/// play122 #89 FXWHITE122: the renderer draws a card whose texture is not loaded with its WHITE fallback (sr-render
/// particles.rs). FXHIT121's glare_star / ds_wtr_sparse were not in melee_hit.peg_xbox2 -> a white square on every
/// melee hit (user log 'effect texture ... not found'). ON: star from camera_flash.peg_xbox2 (VERIFIED), sparse ->
/// ripple, and any FX texture that failed to load is never drawn as white. STILWATER_FXWHITE122=0 = old.
pub fn fxwhite122_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FXWHITE122").map_or(true, |v| v.trim() != "0"))
}
/// play122: FX texture names the loader could not find (cards using them are dropped when FXWHITE122 is on).
static MISSING122: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
pub fn note_missing122(tex: &str) {
    if let Ok(mut m) = MISSING122.lock() {
        if !m.iter().any(|t| t == tex) {
            m.push(tex.to_owned());
        }
    }
}

/// Most live particles.
const MAX: usize = 2048;
/// Tracer streak speed (m/s) and length (m).
const TRACER_SPEED: f32 = 350.0;
const TRACER_LEN: f32 = 4.0;

#[derive(Clone, Debug)]
struct P {
    pos: Vec3,
    vel: Vec3,
    gravity: f32,
    drag: f32,
    age: f32,
    life: f32,
    size: (f32, f32),
    rot: f32,
    spin: f32,
    colour: ([f32; 4], [f32; 4]),
    tex: Option<&'static str>,
    additive: bool,
    lit: bool,
    soft: bool,
    /// Beam: (start, end) of a tracer travelling at TRACER_SPEED.
    beam: Option<(Vec3, Vec3)>,
    /// Stretch along the velocity (sparks), metres per m/s.
    stretch: f32,
}

impl Default for P {
    fn default() -> Self {
        Self {
            pos: Vec3::ZERO,
            vel: Vec3::ZERO,
            gravity: 0.0,
            drag: 0.0,
            age: 0.0,
            life: 0.5,
            size: (0.1, 0.1),
            rot: 0.0,
            spin: 0.0,
            colour: ([1.0; 4], [1.0, 1.0, 1.0, 0.0]),
            tex: None,
            additive: false,
            lit: false,
            soft: false,
            beam: None,
            stretch: 0.0,
        }
    }
}

/// The particle world.
pub struct Fx {
    parts: Vec<P>,
    seed: u32,
    /// police35: police light-bar glow cards, replaced every frame by police.rs (drawn as they are).
    pub glow35: Vec<ParticleCard>,
    /// phys131c EXPFX131: running retail explosion emitter sets.
    exp131: Vec<Inst131>,
    /// car141b diag: tyre smoke puffs pushed.
    made141: u64,
}

/// car141b QA: STILWATER_SKID141_DBG=1 draws tyre smoke puffs as bright red additive blobs (render path check).
fn dbg141() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SKID141_DBG").is_ok_and(|v| v.trim() == "1"))
}

impl Default for Fx {
    fn default() -> Self {
        Self::new()
    }
}

impl Fx {
    pub fn new() -> Self {
        Self {
            parts: Vec::new(),
            seed: 0x1234_5678,
            glow35: Vec::new(), // police35
            exp131: Vec::new(), // phys131c
            made141: 0, // car141b
        }
    }

    pub fn len(&self) -> usize {
        self.parts.len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }

    /// Uniform in [-1, 1).
    fn r(&mut self) -> f32 {
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x.max(1);
        (x >> 8) as f32 / (1u32 << 23) as f32 - 1.0
    }

    fn rv(&mut self) -> Vec3 {
        Vec3::new(self.r(), self.r(), self.r())
    }

    fn push(&mut self, p: P) {
        if self.parts.len() < MAX && p.pos.is_finite() && p.vel.is_finite() {
            self.parts.push(p);
        }
    }

    /// Flash at the muzzle `pos` firing along `dir`, plus a little smoke.
    pub fn muzzle_flash(&mut self, pos: Vec3, dir: Vec3) {
        crate::night169::flash(pos); // night169: muzzle-flash light
        let dir = dir.normalize_or(Vec3::NEG_Z);
        let hot = [3.0, 2.2, 1.2, 1.0];
        let out = [3.0, 1.6, 0.6, 0.0];
        for k in 0..2 {
            let rot = self.r() * 3.2;
            self.push(P {
                pos: pos + dir * (0.04 + 0.06 * k as f32),
                life: 0.05,
                size: (0.09 - 0.03 * k as f32, 0.13),
                rot,
                colour: (hot, out),
                tex: Some(TEX_FLARE),
                additive: true,
                ..Default::default()
            });
        }
        // Forward tongue.
        self.push(P {
            pos,
            life: 0.04,
            size: (0.045, 0.06),
            colour: (hot, out),
            tex: Some(TEX_FLARE),
            additive: true,
            beam: Some((pos, pos + dir * 0.32)),
            ..Default::default()
        });
        for _ in 0..2 {
            let v = dir * 0.6 + self.rv() * 0.25 + Vec3::Y * 0.3;
            let rot = self.r() * 3.2;
            let spin = self.r();
            self.push(P {
                pos: pos + dir * 0.08,
                vel: v,
                drag: 2.5,
                life: 0.9,
                size: (0.06, 0.35),
                rot,
                spin,
                colour: ([0.8, 0.8, 0.8, 0.35], [0.8, 0.8, 0.8, 0.0]),
                tex: Some(TEX_SMOKE),
                lit: true,
                soft: true,
                ..Default::default()
            });
        }
    }

    /// A tracer streak from `start` to `end`.
    pub fn tracer(&mut self, start: Vec3, end: Vec3) {
        let len = (end - start).length();
        if !len.is_finite() || len < 0.5 {
            return;
        }
        self.push(P {
            pos: start,
            life: len / TRACER_SPEED + 0.02,
            size: (0.012, 0.012),
            colour: ([2.2, 1.8, 1.1, 0.9], [2.2, 1.6, 0.9, 0.6]),
            additive: true,
            soft: true,
            beam: Some((start, end)),
            ..Default::default()
        });
    }

    /// car33: a car window shattering at `pos` (glass bits thrown along `dir`, falling).
    /// Motion is ours (GUESSED): small bright flecks with gravity.
    pub fn glass_shards(&mut self, pos: Vec3, dir: Vec3) {
        let d = dir.normalize_or(Vec3::Y);
        for _ in 0..28 {
            let v = (d * 0.8 + self.rv() * 0.9 + Vec3::Y * 0.4).normalize_or(Vec3::Y) * (1.5 + 3.0 * self.r().abs());
            let jitter = self.rv() * 0.35;
            let life = 0.6 + 0.5 * self.r().abs();
            let rot = self.r() * 3.2;
            let spin = self.r() * 8.0;
            self.push(P {
                pos: pos + jitter,
                vel: v,
                gravity: 9.8,
                drag: 0.5,
                life,
                size: (0.035, 0.03),
                rot,
                spin,
                colour: ([1.4, 1.6, 1.7, 0.95], [1.0, 1.2, 1.3, 0.0]),
                tex: Some(TEX_FLARE),
                additive: true,
                ..Default::default()
            });
        }
    }

    /// car33: metal-on-metal crash sparks + a dust puff at `pos` (contact normal `n`).
    pub fn crash(&mut self, pos: Vec3, n: Vec3) {
        self.impact(pos, n, -n);
        self.impact(pos, n, -n);
        let rot = self.r() * 3.2;
        self.push(P {
            pos: pos + Vec3::Y * 0.2,
            vel: n * 0.6 + Vec3::Y * 0.4,
            drag: 1.5,
            life: 1.2,
            size: (0.4, 1.4),
            rot,
            colour: ([0.6, 0.58, 0.55, 0.5], [0.6, 0.58, 0.55, 0.0]),
            tex: Some(TEX_DUST),
            lit: true,
            soft: true,
            ..Default::default()
        });
    }

    /// vehdamage: one puff of engine smoke at `pos`; `dark` 0 = grey, 1 = black.
    pub fn smoke_puff(&mut self, pos: Vec3, dark: f32) {
        let g = 0.55 - 0.45 * dark.clamp(0.0, 1.0);
        let v = Vec3::new(self.r() * 0.4, 1.2 + self.r() * 0.4, self.r() * 0.4);
        let rot = self.r() * 3.2;
        let spin = self.r() * 0.4;
        let jitter = self.rv() * 0.15;
        let life = 2.4 + self.r() * 0.6;
        self.push(P {
            // Above the hood: soft particles fade out against nearby geometry.
            pos: pos + jitter + Vec3::Y * 0.4,
            vel: v,
            drag: 0.4,
            life,
            size: (0.5, 2.4 + dark),
            rot,
            spin,
            colour: ([g, g, g, 1.0], [g, g, g, 0.0]),
            tex: Some(TEX_SMOKE),
            lit: true,
            soft: true,
            ..Default::default()
        });
    }

    /// world147 SMOKE147 (#246 USER s144 'engine smoke too far UP, does not come from the engine'): car engine smoke. smoke_puff spawned
    /// 0.4 m over a point near the ROOF (drive.rs engine = chassis centre + 0.9 half-height) and grew 0.5 -> 2.4-3.4 m, rising 1.2-1.6 m/s,
    /// so the plume floated over the car. Now it starts AT the hood seam, small (0.3 m), rises slower (0.6-0.9 m/s) and drifts back with
    /// the car's own motion; darker / bigger for Fire. Look GUESSED (retail CarDamage smoke effect not decoded).
    pub fn engine_smoke147(&mut self, pos: Vec3, dark: f32, car_vel: Vec3) {
        let g = 0.55 - 0.45 * dark.clamp(0.0, 1.0);
        let v = Vec3::new(self.r() * 0.25, 0.6 + self.r().abs() * 0.3, self.r() * 0.25) + car_vel.with_y(0.0).clamp_length_max(30.0) * 0.35;
        let rot = self.r() * 3.2;
        let spin = self.r() * 0.4;
        let jitter = self.rv() * Vec3::new(0.25, 0.02, 0.2);
        let life = 2.0 + self.r() * 0.5;
        self.push(P {
            pos: pos + jitter + Vec3::Y * 0.05,
            vel: v,
            drag: 0.6,
            life,
            size: (0.3, 1.5 + dark * 0.8),
            rot,
            spin,
            colour: ([g, g, g, 0.9], [g, g, g, 0.0]),
            tex: Some(TEX_SMOKE),
            lit: true,
            soft: true,
            ..Default::default()
        });
    }

    /// world147 HYDRANT147 (#260): `n` water drops (+ a mist puff) of a broken hydrant's column at `base`, strength `k` 0..1.
    /// Look GUESSED (retail hydrant_wtr.effectx not decoded): drops 6.5-9 m/s up, gravity, ds_water_drop streaks; pale mist.
    pub fn hydrant_water147(&mut self, base: Vec3, n: u32, k: f32) {
        let k = k.clamp(0.0, 1.0);
        if k <= 0.0 { return; }
        for _ in 0..n.min(8) {
            let v = Vec3::new(self.r() * 0.7, (6.5 + self.r().abs() * 2.5) * (0.4 + 0.6 * k), self.r() * 0.7);
            let j = self.rv() * 0.06;
            self.push(P { pos: base + Vec3::Y * 0.35 + j, vel: v, gravity: 9.8, drag: 0.15, life: 1.7, size: (0.07, 0.11), colour: ([0.85, 0.9, 1.0, 0.85], [0.85, 0.9, 1.0, 0.2]), tex: Some(TEX_MH_DROP), lit: true, stretch: 0.02, ..Default::default() });
        }
        let rot = self.r() * 3.2;
        let spin = self.r() * 0.8;
        let h = self.r().abs() * 2.6 * k;
        let v = Vec3::new(self.r() * 0.6, 1.5, self.r() * 0.6);
        self.push(P { pos: base + Vec3::Y * (0.4 + h), vel: v, gravity: 1.5, drag: 1.5, life: 1.6, size: (0.4, 1.4), rot, spin, colour: ([0.82, 0.86, 0.9, 0.3], [0.82, 0.86, 0.9, 0.0]), tex: Some(TEX_DUST), lit: true, soft: true, ..Default::default() });
    }

    /// car141 SKID141: one tyre smoke puff at a sliding wheel (pale grey, low, spreads; `k` 0..1 density). GUESSED look.
    pub fn tyre_smoke141(&mut self, pos: Vec3, vel: Vec3, k: f32) {
        /* car141b (#216, render12 13710 LOOKED): the puffs WERE made (60 live) and drawn (STILWATER_SKID141_DBG red cards show them),
           but ds_smoke_light05 x alpha 0.38 x linear fade was invisible on the grey road. Now a procedural soft round puff (no texture,
           as the dust puffs), alpha STILWATER_SKID141_SMOKEA (default 0.30) x density, pale grey, drifts out + up, half size 0.35 ->
           1.3-1.9 m (was 0.5 -> 3.4 m). All GUESSED look (no retail tyre smoke effect found). */
        let a141 = { static A: std::sync::OnceLock<f32> = std::sync::OnceLock::new(); *A.get_or_init(|| std::env::var("STILWATER_SKID141_SMOKEA").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.30f32).clamp(0.02, 1.0)) };
        let v = vel + Vec3::new(self.r() * 1.4, 0.7 + self.r() * 0.4, self.r() * 1.4);
        let rot = self.r() * 3.2;
        let spin = self.r() * 0.5;
        let jitter = self.rv() * 0.2;
        let life = 1.5 + self.r() * 0.5;
        let g = 0.82;
        let a = a141 * (0.55 + 0.45 * k.clamp(0.0, 1.0));
        self.push(P {
            pos: pos + jitter,
            vel: v,
            drag: 1.0,
            life,
            size: (0.35, 1.3 + 0.6 * k),
            rot,
            spin,
            colour: ([g, g, g, a], [g, g, g, 0.0]),
            tex: None,
            lit: true,
            soft: true,
            ..Default::default()
        });
        if dbg141() { if let Some(p) = self.parts.last_mut() { p.tex = None; p.additive = true; p.lit = false; p.colour = ([4.0, 0.0, 0.0, 1.0], [4.0, 0.0, 0.0, 0.0]); } } // car141b QA: red additive puffs
        self.made141 += 1; // car141b diag
    }

    /// car141b diag: (tyre puffs ever pushed, live smoke-textured particles, mean height of them).
    pub fn smoke_diag141(&self) -> (u64, usize, f32) {
        let live: Vec<f32> = self.parts.iter().filter(|p| (p.tex.is_none() && p.drag == 1.0 && p.soft) || (p.additive && p.colour.0[0] == 4.0)).map(|p| p.pos.y).collect();
        let n = live.len();
        (self.made141, n, if n > 0 { live.iter().sum::<f32>() / n as f32 } else { 0.0 })
    }

    /// vehdamage: one tongue of flame at `pos` (engine fire).
    pub fn flame(&mut self, pos: Vec3) {
        let v = Vec3::new(self.r() * 0.3, 1.6 + self.r() * 0.6, self.r() * 0.3);
        let rot = self.r() * 3.2;
        let jitter = self.rv() * 0.25;
        let life = 0.35 + self.r() * 0.1;
        let spin = self.r() * 2.0;
        self.push(P {
            pos: pos + jitter,
            vel: v,
            drag: 1.0,
            life,
            size: (0.45, 0.15),
            rot,
            spin,
            colour: ([3.0, 1.5, 0.4, 0.9], [2.0, 0.5, 0.1, 0.0]),
            tex: Some(TEX_FLARE),
            additive: true,
            ..Default::default()
        });
    }

    /// fx118 (SR1 #36): a flame tongue anywhere within `radius` of `pos` (retail cutscene car fire, wide fire bed).
    pub fn flame_at118(&mut self, pos: Vec3, radius: f32) {
        let o = Vec3::new(self.r(), 0.0, self.r()) * radius;
        self.flame(pos + o);
    }

    /// fx118 (SR1 #36): one soft mist / dust puff (retail cutscene spray-can nozzle mist, liquid splash, ground dust)
    /// moving with `vel` (+ random `spread` m/s). Look GUESSED: ds_smoke_light03 card, colour/size/life from the caller.
    #[allow(clippy::too_many_arguments)]
    pub fn mist118(&mut self, pos: Vec3, vel: Vec3, colour: [f32; 4], size: (f32, f32), life: f32, spread: f32, lit: bool) {
        let rot = self.r() * 3.2;
        let spin = self.r() * 1.5;
        let v = vel + self.rv() * spread;
        let life = life * (0.8 + 0.4 * self.r().abs());
        self.push(P {
            pos,
            vel: v,
            drag: 2.5,
            life,
            size,
            rot,
            spin,
            colour: (colour, [colour[0], colour[1], colour[2], 0.0]),
            tex: Some(TEX_DUST),
            lit,
            soft: true,
            ..Default::default()
        });
    }

    /// vehdamage: a car exploding at `pos` (flash, fireball, debris, smoke).
    /// Motion is ours (`CarDamage-Explosion` is not decoded).
    pub fn explosion(&mut self, pos: Vec3) {
        if self.start131(pos, "exp_big") { return; } // phys131c EXPFX131: retail CarDamage-Explosion = exp_big.effectx
        self.push(P {
            pos,
            life: 0.25,
            size: (2.5, 7.0),
            colour: ([4.0, 3.0, 1.8, 1.0], [3.0, 1.2, 0.3, 0.0]),
            tex: Some(TEX_FLARE),
            additive: true,
            ..Default::default()
        });
        for _ in 0..40 {
            let v = self.rv().normalize_or(Vec3::Y) * (3.0 + 5.0 * self.r().abs()) + Vec3::Y * 3.0;
            let rot = self.r() * 3.2;
            let jitter = self.rv() * 0.6;
            let life = 0.7 + 0.4 * self.r().abs();
            let spin = self.r() * 2.0;
            self.push(P {
                pos: pos + jitter,
                vel: v,
                drag: 2.5,
                life,
                size: (0.9, 2.4),
                rot,
                spin,
                colour: ([3.5, 1.8, 0.5, 1.0], [1.2, 0.3, 0.05, 0.0]),
                tex: Some(TEX_FLARE),
                additive: true,
                ..Default::default()
            });
        }
        for _ in 0..24 {
            let v = self.rv() * 2.0 + Vec3::Y * (2.0 + 2.0 * self.r().abs());
            let rot = self.r() * 3.2;
            let jitter = self.rv() * 1.0;
            let life = 3.5 + self.r();
            let spin = self.r() * 0.3;
            self.push(P {
                pos: pos + jitter,
                vel: v,
                drag: 0.8,
                life,
                size: (1.2, 5.0),
                rot,
                spin,
                colour: ([0.12, 0.11, 0.1, 0.8], [0.2, 0.2, 0.2, 0.0]),
                tex: Some(TEX_SMOKE),
                lit: true,
                soft: true,
                ..Default::default()
            });
        }
        for _ in 0..30 {
            let v = self.rv().normalize_or(Vec3::Y) * (6.0 + 8.0 * self.r().abs()) + Vec3::Y * 4.0;
            self.push(P {
                pos,
                vel: v,
                gravity: 9.8,
                life: 1.2,
                size: (0.05, 0.03),
                colour: ([3.0, 2.0, 0.8, 1.0], [2.0, 0.6, 0.1, 0.0]),
                tex: Some(TEX_FLARE),
                additive: true,
                stretch: 0.02,
                ..Default::default()
            });
        }
    }

    /// Bullet hitting the world at `pos` (surface `normal`, shot `dir`):
    /// sparks, a dust puff and a few chips.
    pub fn impact(&mut self, pos: Vec3, normal: Vec3, dir: Vec3) {
        let n = if normal.length_squared() > 0.5 {
            normal.normalize()
        } else {
            -dir.normalize_or(Vec3::NEG_Z)
        };
        let refl = (dir - 2.0 * dir.dot(n) * n).normalize_or(n);
        let at = pos + n * 0.03;
        for _ in 0..7 {
            let v = (refl * 0.6 + n * 0.5 + self.rv() * 0.6).normalize_or(n)
                * (4.0 + 4.0 * self.r().abs());
            let life = 0.15 + 0.15 * self.r().abs();
            self.push(P {
                pos: at,
                vel: v,
                gravity: 9.8,
                drag: 1.0,
                life,
                size: (0.012, 0.008),
                colour: ([3.0, 2.2, 1.0, 1.0], [2.5, 1.0, 0.3, 0.0]),
                tex: Some(TEX_FLARE),
                additive: true,
                stretch: 0.012,
                ..Default::default()
            });
        }
        // Flash at the point of impact.
        self.push(P {
            pos: at,
            life: 0.05,
            size: (0.08, 0.12),
            colour: ([2.0, 1.6, 1.0, 1.0], [2.0, 1.2, 0.5, 0.0]),
            tex: Some(TEX_FLARE),
            additive: true,
            ..Default::default()
        });
        for k in 0..2 {
            let v = n * (0.6 + 0.4 * k as f32) + self.rv() * 0.3;
            let rot = self.r() * 3.2;
            let spin = self.r() * 0.8;
            self.push(P {
                pos: at,
                vel: v,
                gravity: -0.1,
                drag: 2.0,
                life: 1.0 + 0.3 * k as f32,
                size: (0.08, 0.45),
                rot,
                spin,
                colour: ([0.75, 0.68, 0.6, 0.7], [0.75, 0.7, 0.62, 0.0]),
                tex: Some(TEX_DUST),
                lit: true,
                soft: true,
                ..Default::default()
            });
        }
        for _ in 0..3 {
            let v = (n + self.rv() * 0.7).normalize_or(n) * (2.0 + 1.5 * self.r().abs());
            let rot = self.r() * 3.2;
            let spin = self.r() * 12.0;
            self.push(P {
                pos: at,
                vel: v,
                gravity: 9.8,
                life: 0.6,
                size: (0.025, 0.025),
                rot,
                spin,
                colour: ([0.8, 0.8, 0.8, 1.0], [0.8, 0.8, 0.8, 1.0]),
                tex: Some(TEX_ROCK),
                lit: true,
                ..Default::default()
            });
        }
    }

    /// Bullet hitting a character at `pos` travelling along `dir`.
    pub fn blood(&mut self, pos: Vec3, dir: Vec3) {
        if crate::blood176::on() { // blood176 #262: Options > Gore + the retail blood-hit01 emitters
            if crate::blood176::gore() == 0 || !crate::blood176::hit(pos, dir) { return; }
            if self.blood_retail176(pos, dir) { return; }
        }
        let dir = dir.normalize_or(Vec3::NEG_Z);
        // Texels are dark red (~0.11): scale up, alpha-blended.
        let red = [5.0, 1.0, 1.0, 1.0];
        let rot = self.r() * 3.2;
        self.push(P {
            pos,
            life: 0.25,
            size: (0.12, 0.3),
            rot,
            colour: (red, [5.0, 1.0, 1.0, 0.0]),
            tex: Some(TEX_BLOOD_HIT),
            lit: true,
            ..Default::default()
        });
        for k in 0..2 {
            let v = dir * (0.8 + 0.6 * k as f32) + self.rv() * 0.3;
            let rot = self.r() * 3.2;
            self.push(P {
                pos: pos + dir * 0.05,
                vel: v,
                drag: 3.0,
                gravity: 1.0,
                life: 0.55,
                size: (0.1, 0.35),
                rot,
                colour: ([4.0, 0.8, 0.8, 0.8], [4.0, 0.8, 0.8, 0.0]),
                tex: Some(TEX_BLOOD_MIST),
                lit: true,
                soft: true,
                ..Default::default()
            });
        }
        for _ in 0..6 {
            let v = (dir + self.rv() * 0.5 + Vec3::Y * 0.3).normalize_or(dir)
                * (1.5 + 2.0 * self.r().abs());
            self.push(P {
                pos,
                vel: v,
                gravity: 9.8,
                life: 0.5,
                size: (0.02, 0.015),
                colour: ([3.0, 0.4, 0.4, 1.0], [3.0, 0.4, 0.4, 0.6]),
                tex: Some(TEX_BLOOD_DROPS),
                lit: true,
                stretch: 0.01,
                ..Default::default()
            });
        }
    }

    /// play121b #63 FXHIT121: retail melee.xtbl ImpactFX 'melee_hit' (effects.xtbl melee_hit.effectx). Its emitters use
    /// ds_water_drop / ds_wtr_ripple01 / glare_star / ds_wtr_sparse (VERIFIED texture list) = a sweat/spit spray with a
    /// star flash, not blood. The effect_xbox2 emitter layout is not decoded: counts, sizes, lives, speeds GUESSED.
    pub fn melee_hit(&mut self, pos: Vec3, dir: Vec3) {
        let dir = dir.normalize_or(Vec3::NEG_Z);
        let rot = self.r() * 3.2;
        if fxwhite122_on() { // play122 #89: star from camera_flash.peg (glare_star_white), size/alpha GUESSED
            self.push(P { pos, life: 0.1, size: (0.12, 0.22), rot, colour: ([1.0, 1.0, 0.95, 0.6], [1.0, 1.0, 0.95, 0.0]), tex: Some(TEX_MH_STAR_W), additive: true, ..Default::default() });
        } else {
        self.push(P { pos, life: 0.12, size: (0.22, 0.4), rot, colour: ([1.0, 1.0, 0.95, 0.9], [1.0, 1.0, 0.95, 0.0]), tex: Some(TEX_MH_STAR), additive: true, ..Default::default() });
        }
        for _ in 0..2 {
            let v = dir * 0.8 + self.rv() * 0.3 + Vec3::Y * 0.2;
            let rot = self.r() * 3.2;
            self.push(P { pos: pos + dir * 0.05, vel: v, drag: 4.0, life: 0.3, size: (0.12, 0.3), rot, colour: ([0.9, 0.9, 0.9, 0.5], [0.9, 0.9, 0.9, 0.0]), tex: Some(if fxwhite122_on() { TEX_MH_RIPPLE } else { TEX_MH_SPARSE }), lit: true, soft: true, ..Default::default() }); // play122
        }
        for _ in 0..7 {
            let v = (dir + self.rv() * 0.6 + Vec3::Y * 0.4).normalize_or(dir) * (1.5 + 1.5 * self.r().abs());
            self.push(P { pos, vel: v, gravity: 9.8, life: 0.45, size: (0.025, 0.02), colour: ([1.0, 1.0, 1.0, 0.9], [1.0, 1.0, 1.0, 0.4]), tex: Some(TEX_MH_DROP), lit: true, stretch: 0.01, ..Default::default() });
        }
    }

    /// Advance by `dt` seconds and drop dead particles.
    pub fn update(&mut self, dt: f32) {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.25)
        } else {
            0.0
        };
        self.step131(dt); // phys131c EXPFX131
        for p in &mut self.parts {
            p.age += dt;
            p.vel.y -= p.gravity * dt;
            p.vel *= (-p.drag * dt).exp();
            p.pos += p.vel * dt;
            p.rot += p.spin * dt;
        }
        self.parts.retain(|p| p.age < p.life && p.pos.is_finite());
    }

    /// Cards for the renderer.
    pub fn cards(&self) -> Vec<ParticleCard> {
        // play122 #89 FXWHITE122: never draw a card whose texture failed to load (renderer would use white).
        let missing: Vec<String> = if fxwhite122_on() { MISSING122.lock().map(|m| m.clone()).unwrap_or_default() } else { Vec::new() };
        self.parts
            .iter()
            .filter(|p| missing.is_empty() || p.tex.is_none_or(|t| !missing.iter().any(|m| m == t))) // play122
            .filter_map(|p| {
                let t = (p.age / p.life.max(1e-4)).clamp(0.0, 1.0);
                let colour =
                    std::array::from_fn(|i| p.colour.0[i] + (p.colour.1[i] - p.colour.0[i]) * t);
                let size = p.size.0 + (p.size.1 - p.size.0) * t;
                let (pos, axis) = if let Some((a, b)) = p.beam {
                    let d = b - a;
                    let len = d.length();
                    if len > 1.0 {
                        // Travelling streak.
                        let dirn = d / len;
                        let head = (p.age * TRACER_SPEED).min(len);
                        let tail = (head - TRACER_LEN).max(0.0);
                        (a + dirn * tail, dirn * (head - tail).max(0.05))
                    } else {
                        (a, d)
                    }
                } else if p.stretch > 0.0 {
                    let s = p.vel * p.stretch;
                    (p.pos - s * 0.5, s)
                } else {
                    (p.pos, Vec3::ZERO)
                };
                let card = ParticleCard {
                    pos,
                    axis,
                    size,
                    rotation: p.rot,
                    colour,
                    texture: p.tex.map(str::to_owned),
                    additive: p.additive,
                    soft: p.soft || p.tex.is_none(),
                    lit: p.lit,
                    ..Default::default()
                };
                card.is_valid().then_some(card)
            })
            .chain(self.glow35.iter().filter(|c| c.is_valid()).cloned()) // police35: light bars
            .chain(crate::cutscene::spray118::cards()) // spray118: tss_intro paint puffs
            .collect()
    }

    /// police35: one additive light-bar glow card (camera-facing flare) for this frame's glow35 list.
    pub fn glow_card35(pos: Vec3, colour: [f32; 4], size: f32) -> ParticleCard {
        ParticleCard { pos, size, colour, texture: Some(TEX_FLARE.to_owned()), additive: true, soft: true, ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_spawn_move_and_expire() {
        let mut fx = Fx::new();
        fx.muzzle_flash(Vec3::new(0.0, 1.4, 0.0), Vec3::NEG_Z);
        fx.tracer(Vec3::new(0.0, 1.4, 0.0), Vec3::new(0.0, 1.4, -40.0));
        fx.impact(Vec3::new(0.0, 1.4, -40.0), Vec3::Z, Vec3::NEG_Z);
        fx.blood(Vec3::new(0.0, 1.2, -5.0), Vec3::NEG_Z);
        let n = fx.len();
        assert!(n > 20);
        let cards = fx.cards();
        assert_eq!(cards.len(), n, "all cards valid");
        assert!(
            cards.iter().any(|c| c.additive && c.texture.is_none() && c.axis != Vec3::ZERO),
            "tracer beam"
        );
        assert!(
            cards
                .iter()
                .any(|c| c.texture.as_deref() == Some(TEX_BLOOD_MIST))
        );
        // Sparks bounce off the wall (towards +Z).
        fx.update(0.05);
        let sparks: Vec<_> = fx
            .parts
            .iter()
            .filter(|p| p.stretch > 0.0 && p.tex == Some(TEX_FLARE))
            .collect();
        assert!(sparks.iter().all(|p| p.pos.z > -40.0));
        // Tracer head moves at TRACER_SPEED.
        let tr = fx
            .cards()
            .into_iter()
            .find(|c| c.axis.length() > 0.5 && c.texture.is_none())
            .expect("tracer");
        assert!((tr.pos + tr.axis).z < -15.0 && (tr.pos + tr.axis).z > -20.0);
        for _ in 0..40 {
            fx.update(0.05);
        }
        assert!(fx.is_empty(), "everything expires within 2 s");
        fx.tracer(Vec3::ZERO, Vec3::NAN);
        assert!(fx.is_empty());
    }
}

// ---- phys131c EXPFX131 (SR1_ISSUES #165): retail explosion emitters from the .effect_xbox2 files ----
// Format (WB17 v5, big-endian; layout VERIFIED on exp_rpg / exp_big / exp_grenade, job-free python decode
// _engine_scratch/s131/phys131c_fx/fxtab.py): header +0x18 texture count, +0x1c texture name offset table, +0x28 emitter
// count, +0x2c emitter table; emitter i at table + i*0xB4 + 0x14: word0 type hash, word2 -> block whose word1 = texture index
// (VERIFIED by structure: the lit-smoke type 84f976fa carries a 2nd index = its smoke_normal map), word11 = max alive,
// word12 = particle size (m, GUESSED), word17 = particle life (s, GUESSED), words 30..39 = 5 (key count, offset) curves:
// c0 emitter offset (t,x,y,z), c1 orientation, c2 emission rate (t, per s; integral = particle count), c3 speed (m/s, GUESSED),
// c4 gravity (m/s2, negative = buoyant; GUESSED from debris 7-9 vs billows -2). Colour/alpha curves NOT decoded (GUESSED: texture
// colour, additive fire / alpha smoke by texture name, fade out). STILWATER_EXPFX131=0 = old hand-made explosion.
pub fn expfx131_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_EXPFX131").map_or(true, |v| v.trim() != "0"))
}

#[derive(Clone, Debug)]
pub struct Em131 {
    kind: u32,
    tex: &'static str,
    max: u32,
    size: f32,
    life: f32,
    speed: f32,
    grav: f32,
    rate: Vec<(f32, f32)>,
    offs: Vec<(f32, Vec3)>,
    /// blood176: words 13 (length along the velocity, 0 = round card) and 28 (vertical acceleration of the drops).
    len176: f32,
    acc176: f32,
}

struct Inst131 {
    ems: std::sync::Arc<Vec<Em131>>,
    pos: Vec3,
    t: f32,
    end: f32,
    acc: Vec<f32>,
    born: Vec<Vec<f32>>,
}

fn effects131() -> &'static std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<Vec<Em131>>>> {
    static E: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<Vec<Em131>>>>> = std::sync::OnceLock::new();
    E.get_or_init(Default::default)
}

fn be32_131(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}
fn bef_131(d: &[u8], o: usize) -> Option<f32> {
    be32_131(d, o).map(f32::from_bits).filter(|v| v.is_finite())
}

/// phys131c: parse one effect file -> (texture names, emitters with their texture name).
pub fn parse131(d: &[u8]) -> Option<Vec<(String, Em131)>> {
    if d.get(0..4)? != b"WB17" { return None; }
    let ntex = (be32_131(d, 0x18)? as usize).min(256);
    let to = be32_131(d, 0x1c)? as usize;
    let mut texs = Vec::new();
    for k in 0..ntex {
        let o = be32_131(d, to + 4 * k)? as usize;
        let e = d.get(o..)?.iter().position(|&b| b == 0)?;
        texs.push(String::from_utf8_lossy(&d[o..o + e]).into_owned());
    }
    let n = (be32_131(d, 0x28)? as usize).min(512);
    let base = be32_131(d, 0x2c)? as usize;
    let mut out = Vec::new();
    for i in 0..n {
        let r = base + i * 0xB4 + 20;
        let w = |k: usize| be32_131(d, r + 4 * k);
        let Some(ti) = w(2).and_then(|b| be32_131(d, b as usize + 4)) else { continue };
        let Some(tex) = texs.get(ti as usize) else { continue };
        let curve = |j: usize| -> Option<(usize, usize)> { Some(((w(30 + 2 * j)? as usize).min(64), w(31 + 2 * j)? as usize)) };
        let Some((rn, ro)) = curve(2) else { continue };
        let rate: Vec<(f32, f32)> = (0..rn).filter_map(|k| Some((bef_131(d, ro + 8 * k)?, bef_131(d, ro + 8 * k + 4)?))).collect();
        let offs: Vec<(f32, Vec3)> = curve(0).map_or(Vec::new(), |(cn, co)| (0..cn).filter_map(|k| {
            let b = co + 16 * k;
            Some((bef_131(d, b)?, Vec3::new(-bef_131(d, b + 4)?, bef_131(d, b + 8)?, bef_131(d, b + 12)?))) // engine x = -data x (GUESSED as chunks)
        }).collect());
        let speed = curve(3).and_then(|(_, o)| bef_131(d, o + 4)).unwrap_or(1.0);
        let grav = curve(4).and_then(|(_, o)| bef_131(d, o + 4)).unwrap_or(0.0);
        let em = Em131 {
            kind: w(0).unwrap_or(0),
            tex: "",
            max: w(11).unwrap_or(10).clamp(1, 200),
            size: bef_131(d, r + 48).unwrap_or(1.0).clamp(0.01, 20.0),
            life: bef_131(d, r + 68).unwrap_or(1.0).clamp(0.03, 12.0),
            speed: speed.clamp(-60.0, 60.0),
            grav: grav.clamp(-20.0, 20.0),
            rate,
            offs,
            len176: bef_131(d, r + 52).unwrap_or(0.0).clamp(0.0, 2.0), // blood176
            acc176: bef_131(d, r + 112).unwrap_or(0.0).clamp(-20.0, 20.0), // blood176
        };
        out.push((tex.clone(), em));
    }
    Some(out)
}

/// phys131c: combat loader thread: parse the retail explosion effects, returns their (peg, texture) list to upload.
pub fn load131(packs: &sr_formats::vpp::PackSet) -> Vec<(String, String)> {
    let mut pegs = Vec::new();
    if !expfx131_on() { return pegs; }
    for name in ["exp_rpg", "exp_big", "exp_grenade"] {
        let Ok(d) = packs.read(&format!("{name}.effect_xbox2")) else { log::warn!("expfx131: {name}.effect_xbox2 not found"); continue };
        let Some(list) = parse131(&d) else { log::warn!("expfx131: {name}: parse failed"); continue };
        let mut ems = Vec::new();
        for (tex, mut em) in list {
            if tex.to_ascii_lowercase().contains("heat_dist") { continue; } // screen distortion: not drawn (no such pass)
            em.tex = Box::leak(tex.clone().into_boxed_str());
            if !pegs.iter().any(|(_, t): &(String, String)| *t == tex) { pegs.push((format!("{name}.peg_xbox2"), tex)); }
            ems.push(em);
        }
        log::info!("expfx131: {name}: {} emitters, {} particles (rate integral)", ems.len(),
            ems.iter().map(|e| e.rate.windows(2).map(|k| (k[1].0 - k[0].0) * (k[0].1 + k[1].1) * 0.5).sum::<f32>()).sum::<f32>() as i32);
        if let Ok(mut m) = effects131().lock() { m.insert(name.to_owned(), std::sync::Arc::new(ems)); }
    }
    pegs
}

fn rate_at131(k: &[(f32, f32)], t: f32) -> f32 {
    if k.len() < 2 || t < k[0].0 || t > k[k.len() - 1].0 { return 0.0; }
    for w in k.windows(2) {
        if t >= w[0].0 && t <= w[1].0 {
            let d = (w[1].0 - w[0].0).max(1e-4);
            return (w[0].1 + (w[1].1 - w[0].1) * (t - w[0].0) / d).max(0.0);
        }
    }
    0.0
}

impl Fx {
    /// phys131c EXPFX131: start the retail emitter set `name` at `pos`. False = not loaded / switch off (caller draws the old look).
    pub fn start131(&mut self, pos: Vec3, name: &str) -> bool {
        if !expfx131_on() { return false; }
        let Some(ems) = effects131().lock().ok().and_then(|m| m.get(name).cloned()) else { return false };
        let end = ems.iter().filter_map(|e| e.rate.last().map(|k| k.0)).fold(0.0f32, f32::max).min(12.0);
        let n = ems.len();
        if self.exp131.len() >= 8 { self.exp131.remove(0); }
        self.exp131.push(Inst131 { ems, pos, t: 0.0, end, acc: vec![0.0; n], born: vec![Vec::new(); n] });
        true
    }

    /// phys131c: explosion by blast profile name (explosions.xtbl): RPG -> exp_rpg, Grenade / Pipe bomb -> exp_grenade, else exp_big.
    pub fn explosion_named(&mut self, pos: Vec3, profile: &str) {
        let l = profile.to_ascii_lowercase();
        let name = if l.contains("rpg") { "exp_rpg" } else if l.contains("grenade") || l.contains("pipe") { "exp_grenade" } else { "exp_big" };
        if !self.start131(pos, name) { self.explosion(pos); }
    }

    fn step131(&mut self, dt: f32) {
        if self.exp131.is_empty() { return; }
        let mut insts = std::mem::take(&mut self.exp131);
        for inst in &mut insts {
            inst.t += dt;
            let t = inst.t;
            let ems = inst.ems.clone();
            for (i, e) in ems.iter().enumerate() {
                inst.acc[i] += rate_at131(&e.rate, t) * dt;
                while inst.acc[i] >= 1.0 {
                    inst.acc[i] -= 1.0;
                    inst.born[i].retain(|b| t - b < e.life);
                    if inst.born[i].len() as u32 >= e.max { continue; }
                    inst.born[i].push(t);
                    self.spawn131(e, inst.pos, t);
                }
            }
        }
        insts.retain(|i| i.t <= i.end + 0.05);
        self.exp131 = insts;
    }

    fn spawn131(&mut self, e: &Em131, origin: Vec3, t: f32) {
        let off = match e.offs.len() {
            0 => Vec3::ZERO,
            1 => e.offs[0].1,
            _ => {
                let mut o = e.offs[e.offs.len() - 1].1;
                for w in e.offs.windows(2) {
                    if t >= w[0].0 && t <= w[1].0 { o = w[0].1.lerp(w[1].1, (t - w[0].0) / (w[1].0 - w[0].0).max(1e-4)); break; }
                }
                if t < e.offs[0].0 { o = e.offs[0].1; }
                o
            }
        };
        let tl = e.tex.to_ascii_lowercase();
        let debris = tl.contains("debris");
        let smoky = debris || tl.contains("smk") || tl.contains("smoke") || tl.contains("dark");
        let streak = e.kind == 0x43B3_69A3; // spark streak type (exp_flare04 at 10-50 m/s)
        let dir = if streak || debris { let v = self.rv().normalize_or(Vec3::Y); Vec3::new(v.x, v.y.abs() * 0.8 + 0.2, v.z).normalize_or(Vec3::Y) }
            else { (self.rv() + Vec3::Y * 0.6).normalize_or(Vec3::Y) };
        let speed = e.speed * (0.6 + 0.4 * self.r().abs());
        let jit = self.rv() * (e.size * 0.25).min(1.0);
        let life = e.life * (0.8 + 0.4 * self.r().abs());
        let rot = self.r() * 3.2;
        let spin = self.r() * if smoky { 0.4 } else { 1.0 };
        let size = if streak { (e.size, e.size) } else if smoky && !debris { (e.size, e.size * 1.8) } else { (e.size * 0.8, e.size * 1.3) };
        let colour = if debris { ([0.25, 0.22, 0.2, 1.0], [0.25, 0.22, 0.2, 0.0]) }
            else if smoky { ([0.32, 0.3, 0.28, 0.85], [0.42, 0.4, 0.38, 0.0]) }
            else { ([1.8, 1.5, 1.2, 1.0], [1.4, 0.6, 0.25, 0.0]) };
        self.push(P {
            pos: origin + off + jit,
            vel: dir * speed,
            gravity: e.grav,
            drag: if smoky && !debris { 1.2 } else { 0.6 },
            life,
            size,
            rot,
            spin,
            colour,
            tex: Some(e.tex),
            additive: !smoky,
            lit: smoky && !debris,
            soft: true,
            stretch: if streak { 0.03 } else { 0.0 },
            ..Default::default()
        });
    }
}

// ---- blood176 BLOOD176 (SR1_ISSUES #262): the retail bullet hit blood = blood-hit01.effect_xbox2 (14 emitters) ----
/// Combat loader thread: parse the retail blood effect, returns its (peg, texture) list to upload.
pub fn load_blood176(packs: &sr_formats::vpp::PackSet) -> Vec<(String, String)> {
    let mut pegs: Vec<(String, String)> = Vec::new();
    if !crate::blood176::on() { return pegs; }
    let Ok(d) = packs.read("blood-hit01.effect_xbox2") else { log::warn!("blood176: blood-hit01.effect_xbox2 not found"); return pegs };
    let Some(list) = parse131(&d) else { log::warn!("blood176: blood-hit01: parse failed"); return pegs };
    let mut ems = Vec::new();
    for (tex, mut em) in list {
        em.tex = Box::leak(tex.clone().into_boxed_str());
        if !pegs.iter().any(|(_, t)| *t == tex) { pegs.push(("blood-hit01.peg_xbox2".to_owned(), tex)); }
        ems.push(em);
    }
    log::info!("blood176: blood-hit01: {} emitters", ems.len());
    if let Ok(mut m) = effects131().lock() { m.insert("blood-hit01".to_owned(), std::sync::Arc::new(ems)); }
    pegs
}

impl Fx {
    /// blood176: one retail blood-hit01 burst, thrown towards the shooter (VERIFIED direction). Size, life, speed, counts and drop
    /// gravity from the file; cone width, fade and brightness (dark texels) GUESSED. False = effect not loaded (old look is drawn).
    pub(crate) fn blood_retail176(&mut self, pos: Vec3, bullet: Vec3) -> bool {
        let Some(ems) = effects131().lock().ok().and_then(|m| m.get("blood-hit01").cloned()) else { return false };
        let out = -bullet.normalize_or(Vec3::NEG_Z);
        for e in ems.iter() {
            let made = e.rate.windows(2).map(|k| (k[1].0 - k[0].0) * (k[0].1 + k[1].1) * 0.5).sum::<f32>();
            let n = (made.round() as u32).clamp(1, e.max.min(20));
            let cloud = e.tex.contains("mist") || e.tex.contains("haze");
            for _ in 0..n {
                let dir = (out + self.rv() * if cloud { 0.5 } else { 0.55 }).normalize_or(out);
                let v = dir * e.speed * (0.65 + 0.35 * self.r().abs());
                let rot = self.r() * 3.2;
                let a = if cloud { 0.45 } else { 1.0 };
                let col = if cloud { [3.6, 0.55, 0.5] } else { [4.2, 0.5, 0.45] };
                let life = e.life * (0.8 + 0.2 * self.r().abs());
                self.push(P {
                    pos: pos + out * 0.03,
                    vel: v,
                    gravity: -e.acc176,
                    drag: if cloud { 2.5 } else { 0.8 },
                    life,
                    size: if cloud { (e.size * 0.45, e.size) } else { (e.size, e.size * 1.15) },
                    rot,
                    colour: ([col[0], col[1], col[2], a], [col[0], col[1], col[2], 0.0]),
                    tex: Some(e.tex),
                    lit: true,
                    soft: cloud,
                    stretch: if e.len176 > 0.0 && !cloud { 0.02 } else { 0.0 },
                    ..Default::default()
                });
            }
        }
        true
    }
}

// ---- fix176 SMOKE176 (SR1_ISSUES #246): engine smoke + car fire = the retail CarDamage-Smoke / CarDamage-Fire effects ----
// VERIFIED (preload_lower *.effect_xbox2): smoke = ds_smoke_wht04 (4.8 puffs / s, card 1.29, life 0.83 s, 1.0 m/s), two
// ds_smoke_light_haze (4.8 + 6 / s, 1.40 / 2.01) and ds_smk_vol_gray01 (12 / s, 1.95, 0.67 s, 1.81 m/s); fire = ds_fire04, ds_fire_haze,
// two animated fire_a.mov cards (drawn with ds_fire04 here), sparks, spark streaks (48 / s) and ds_smoke_fire01. Heat distortion
// cards are not drawn (no such pass). GUESSED: card size = full width, grows from half of it (word 24), linear fade, colours.
// Default: the retail fire and the retail smoke. STILWATER_SMOKE176=2 = retail fire + the s147 smoke puff, =0 = old for both (one generic smoke puff + a flare card near the roof).
pub fn smoke176_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SMOKE176").map_or(true, |v| v.trim() != "0"))
}
/// The retail smoke for the Smoke stage: DEFAULT ON since s190 (looked at side by side), =2 = the s147 puff.
pub(crate) fn retail_smoke176() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SMOKE176").map_or(true, |v| v.trim() != "0" && v.trim() != "2"))
}
pub(crate) const CAR_SMOKE176: &str = "cardamage-smoke";
pub(crate) const CAR_FIRE176: &str = "cardamage-fire";

/// Combat loader thread: parse both effects, returns their (peg, texture) list to upload.
pub fn load_smoke176(packs: &sr_formats::vpp::PackSet) -> Vec<(String, String)> {
    let mut pegs: Vec<(String, String)> = Vec::new();
    if !smoke176_on() { return pegs; }
    for name in [CAR_SMOKE176, CAR_FIRE176] {
        let Some(list) = packs.read(&format!("{name}.effect_xbox2")).ok().and_then(|d| parse131(&d)) else { log::warn!("smoke176: {name}.effect_xbox2 not read"); continue };
        let mut ems = Vec::new();
        for (tex, mut em) in list {
            let l = tex.to_ascii_lowercase();
            if l.contains("heat_dist") { continue; }
            let tex = if l.ends_with(".mov") { "ds_fire04.tga".to_owned() } else { tex };
            em.tex = Box::leak(tex.clone().into_boxed_str());
            if !pegs.iter().any(|(_, t)| *t == tex) { pegs.push((format!("{name}.peg_xbox2"), tex)); }
            ems.push(em);
        }
        log::info!("smoke176: {name}: {} emitters", ems.len());
        if let Ok(mut m) = effects131().lock() { m.insert(name.to_owned(), std::sync::Arc::new(ems)); }
    }
    pegs
}

fn rate176(e: &Em131) -> f32 { e.rate.first().map_or(0.0, |k| k.1.max(0.0)) }

impl Fx {
    /// fix176 SMOKE176: puffs per second of a retail looping effect (None = not loaded / off).
    pub(crate) fn rate_of176(&self, name: &str) -> Option<f32> {
        if !smoke176_on() { return None; }
        let r: f32 = effects131().lock().ok()?.get(name)?.iter().map(rate176).sum();
        (r > 0.0).then_some(r.min(120.0))
    }

    /// fix176 SMOKE176: one puff at the hood seam, emitter picked by its share of the rate. False = not loaded (old look).
    pub(crate) fn car_puff176(&mut self, name: &str, pos: Vec3, car_vel: Vec3) -> bool {
        let Some(ems) = effects131().lock().ok().and_then(|m| m.get(name).cloned()) else { return false };
        let mut pick = (self.r() * 0.5 + 0.5) * ems.iter().map(rate176).sum::<f32>();
        let Some(e) = ems.iter().find(|e| { pick -= rate176(e); pick <= 0.0 }).or(ems.last()) else { return false };
        let (haze, fire) = (e.tex.contains("haze"), name == CAR_FIRE176);
        let streak = e.kind == 0x43B3_69A3;
        let glow = fire && !e.tex.contains("smoke");
        // fix177: ds_smoke_wht04 is DXT1 WITHOUT alpha, white wisps on black (VERIFIED weed_cough.peg): alpha-blended it was the s176 'black
        // blob with cracks'; it only makes sense added to the picture.
        let wisp = e.tex.contains("smoke_wht04");
        let half = e.size * 0.5;
        let side = if streak { 0.7 } else { 0.2 };
        let v = Vec3::new(self.r() * side, 1.0, self.r() * side) * e.speed * (0.85 + 0.15 * self.r()) + car_vel.with_y(0.0).clamp_length_max(30.0) * 0.35;
        let jitter = self.rv() * Vec3::new(0.25, 0.02, 0.2);
        let (rot, spin) = (self.r() * 3.2, self.r() * 0.4);
        let life = e.life * (1.0 + 0.15 * self.r());
        let (c, a) = match (glow, fire, haze) {
            (true, _, true) => ([1.2, 0.8, 0.45], 0.6),
            (true, _, false) => ([2.6, 2.3, 1.5], 1.6),
            (false, true, _) => ([0.3, 0.28, 0.26], 0.9),
            // never > 1 for the alpha-blended ones: 1.7 gave black blobs (LOOKED out/s176/fix176/sm2.jpg)
            (false, false, true) => ([0.8; 3], 0.7),
            (false, false, false) if wisp => ([0.5; 3], 0.8), // fix177 GUESSED
            (false, false, false) => ([0.75; 3], 0.9),
        };
        let small = if streak { half.max(0.012) } else { half };
        self.push(P {
            pos: pos + jitter + Vec3::Y * 0.1,
            vel: v,
            gravity: -e.acc176,
            life,
            size: if streak { (small, small) } else { (small * 0.5, small) },
            rot,
            spin,
            colour: ([c[0], c[1], c[2], a], [c[0], c[1], c[2], 0.0]),
            tex: Some(e.tex),
            additive: glow || wisp,
            lit: !glow,
            soft: !glow,
            stretch: if streak { 0.03 } else { 0.0 },
            ..Default::default()
        });
        true
    }
}

// ---- ui178 DRUG178 (SR1_ISSUES #44): the retail mouth effects of the drug clips ----
// effects.xtbl 'Character Effects' vomit / weed_smoke / weed_cough (VERIFIED names; exe sub_8245D210 / D110 / D5E0 start them at the
// 'Mouth' tag). Rate, size, life, speed and fall from the files; cone, fade and colours GUESSED.
pub(crate) const MOUTH178: [&str; 3] = ["vomit", "weed_smoke", "weed_cough"];

/// Combat loader thread: parse the effects, returns their (peg, texture) list to upload.
pub fn load_mouth178(packs: &sr_formats::vpp::PackSet) -> Vec<(String, String)> {
    let mut pegs: Vec<(String, String)> = Vec::new();
    if !crate::item168::drug178_on() { return pegs; }
    for name in MOUTH178 {
        let Some(list) = packs.read(&format!("{name}.effect_xbox2")).ok().and_then(|d| parse131(&d)) else { log::warn!("drug178: {name}.effect_xbox2 not read"); continue };
        let mut ems = Vec::new();
        for (tex, mut em) in list {
            if tex.to_ascii_lowercase().contains("heat_dist") { continue; }
            em.tex = Box::leak(tex.clone().into_boxed_str());
            if !pegs.iter().any(|(_, t)| *t == tex) { pegs.push((format!("{name}.peg_xbox2"), tex)); }
            log::info!("drug178: {name}: {} rate {:?} size {:.2} life {:.2} speed {:.2} fall {:.2} len {:.2} max {}", em.tex, em.rate, em.size, em.life, em.speed, em.acc176, em.len176, em.max);
            ems.push(em);
        }
        if let Ok(mut m) = effects131().lock() { m.insert(name.to_owned(), std::sync::Arc::new(ems)); }
    }
    pegs
}

impl Fx {
    /// ui178: `dt` seconds of a retail mouth effect (one-shot effects: their whole burst). `out` = where the face points.
    pub(crate) fn mouth178(&mut self, name: &str, pos: Vec3, out: Vec3, vel: Vec3, dt: f32) {
        let Some(ems) = effects131().lock().ok().and_then(|m| m.get(name).cloned()) else { return };
        let burst = name == "weed_cough";
        for e in ems.iter() {
            let rate = e.rate.iter().map(|k| k.1).fold(0.0f32, f32::max).max(0.0);
            let want = if burst { e.rate.windows(2).map(|k| (k[1].0 - k[0].0) * (k[0].1 + k[1].1) * 0.5).sum::<f32>().clamp(1.0, 12.0) } else { rate.min(90.0) * dt };
            let n = want as u32 + ((self.r() * 0.5 + 0.5) < want.fract()) as u32;
            let l = e.tex.to_ascii_lowercase();
            let smoke = l.contains("smoke") || l.contains("smk") || l.contains("haze");
            let wisp = l.contains("smoke_wht04"); // white on black without alpha (fix177)
            for _ in 0..n {
                let dir = (out + self.rv() * if smoke { 0.25 } else { 0.12 }).normalize_or(out);
                let speed = e.speed.abs() * (0.75 + 0.25 * self.r());
                let c = if smoke { [0.75, 0.75, 0.75] } else { [1.0, 1.0, 1.0] };
                let a = if wisp { 0.5 } else if smoke { 0.35 } else { 0.9 };
                let (rot, spin, life) = (self.r() * 3.2, self.r() * 0.5, e.life * (0.9 + 0.1 * self.r()));
                self.push(P {
                    pos,
                    vel: vel + dir * speed,
                    gravity: if e.acc176 != 0.0 { -e.acc176 } else { e.grav },
                    drag: if smoke { 1.5 } else { 0.0 },
                    life,
                    size: if smoke { (e.size * 0.25, e.size * 0.5) } else { (e.size * 0.5, e.size * 0.5) },
                    rot,
                    spin,
                    colour: ([c[0], c[1], c[2], a], [c[0], c[1], c[2], 0.0]),
                    tex: Some(e.tex),
                    additive: wisp,
                    lit: true,
                    soft: smoke,
                    stretch: if e.len176 > 0.0 && !smoke { 0.02 } else { 0.0 },
                    ..Default::default()
                });
            }
        }
    }
}
