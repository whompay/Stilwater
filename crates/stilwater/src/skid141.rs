// SPDX-License-Identifier: Apache-2.0
//! car141 SKID141 (#216 USER s140 'I want effects on the road as well for when drifting and doing donuts'): tyre skid marks
//! (dark flat world quads along each sliding wheel's path, fading after SKID_LIFE s, at most MAX_SEGS) + tyre smoke puffs at
//! wheels sliding faster than SMOKE_SLIP. Driven by sr-vehicle SimWheel::slip141 (car141 DONUT141). Player's car only.
//! Retail skid texture / effect names NOT found (no SR1 skid decal located) -> plain dark quads, all values GUESSED.
//! STILWATER_SKID141=0 = off.

use glam::Vec3;
use std::collections::VecDeque;

const MAX_SEGS: usize = 600;
const SKID_LIFE: f32 = 25.0;
const MARK_SLIP: f32 = 2.0;
const SMOKE_SLIP: f32 = 4.0;
const HALF_W: f32 = 0.14;

struct Seg { a: Vec3, b: Vec3, age: f32, k: f32 }

#[derive(Default)]
struct Skids { segs: VecDeque<Seg>, last: Vec<Option<Vec3>>, smoke_t: Vec<f32>, log_t: f32, made: u64 }

static S: std::sync::Mutex<Option<Skids>> = std::sync::Mutex::new(None);

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SKID141").map_or(true, |v| v.trim() != "0"))
}

/// One frame for the player's car (`None` = on foot): extend marks at sliding wheels, puff smoke, age the marks.
pub(crate) fn frame(sim: Option<&sr_vehicle::sim::VehicleSim>, fx: &mut crate::fx::Fx, dt: f32) {
    if !on() { return; }
    let Ok(mut g) = S.lock() else { return };
    let s = g.get_or_insert_with(Skids::default);
    for seg in s.segs.iter_mut() { seg.age += dt; }
    while s.segs.front().is_some_and(|x| x.age > SKID_LIFE) { s.segs.pop_front(); }
    let Some(sim) = sim else { s.last.clear(); return };
    let up = sim.rotation * Vec3::Y;
    if s.last.len() != sim.wheels.len() { s.last = vec![None; sim.wheels.len()]; s.smoke_t = vec![0.0; sim.wheels.len()]; }
    let mut max_slip = 0.0f32;
    for (i, w) in sim.wheels.iter().enumerate() {
        let travel = w.axle.spring_length.max(0.05);
        let p = sim.position + sim.rotation * (w.mount + Vec3::Y * (w.compression - 0.5 * travel)) - up * w.radius + Vec3::Y * 0.025;
        max_slip = max_slip.max(w.slip141);
        if w.slip141 > MARK_SLIP && w.normal_force > 0.0 && p.is_finite() {
            let k = ((w.slip141 - MARK_SLIP) / 6.0).clamp(0.25, 1.0);
            match s.last[i] {
                Some(a) if (p - a).length() > 0.25 => {
                    if (p - a).length() < 3.0 { s.segs.push_back(Seg { a, b: p, age: 0.0, k }); s.made += 1; }
                    s.last[i] = Some(p);
                }
                Some(_) => {}
                None => s.last[i] = Some(p),
            }
            if w.slip141 > SMOKE_SLIP {
                s.smoke_t[i] -= dt;
                if s.smoke_t[i] <= 0.0 { s.smoke_t[i] = 0.05; fx.tyre_smoke141(p + Vec3::Y * 0.4, sim.velocity * 0.15, /* car141b: 0.4 m up (puff now procedural, see fx.rs) */ ((w.slip141 - SMOKE_SLIP) / 8.0).clamp(0.2, 1.0)); }
            }
        } else {
            s.last[i] = None;
        }
    }
    while s.segs.len() > MAX_SEGS { s.segs.pop_front(); }
    s.log_t += dt;
    if s.log_t > 0.5 && max_slip > MARK_SLIP {
        s.log_t = 0.0;
        let (pm, pl, py) = fx.smoke_diag141(); // car141b diag
        log::info!("skid141: speed {:.1} m/s yaw {:.2} rad/s slip {:?} marks {} (made {}) | smoke puffs made {} live {} mean y {:.2} (car y {:.2}) dt {:.4}", sim.velocity.length(), sim.angular_velocity.y,
            sim.wheels.iter().map(|w| (w.slip141 * 10.0).round() / 10.0).collect::<Vec<_>>(), s.segs.len(), s.made, pm, pl, py, sim.position.y, dt);
    }
}

/// Skid mark cards (flat world quads, dark, alpha fading over the last third of SKID_LIFE).
pub(crate) fn cards() -> Vec<sr_render::ParticleCard> {
    if !on() { return Vec::new(); }
    let Ok(g) = S.lock() else { return Vec::new() };
    let Some(s) = g.as_ref() else { return Vec::new() };
    s.segs.iter().filter_map(|x| {
        let d = x.b - x.a;
        let h = Vec3::new(d.x, 0.0, d.z);
        if h.length() < 1e-3 { return None; }
        let across = Vec3::new(-h.z, 0.0, h.x).normalize();
        let fade = ((SKID_LIFE - x.age) / (SKID_LIFE / 3.0)).clamp(0.0, 1.0);
        let c = sr_render::ParticleCard { pos: x.a, axis: d, size: HALF_W, colour: [0.02, 0.02, 0.02, 0.75 * x.k * fade], texture: None,
            additive: false, soft: false, lit: true, world_yaw: Some(across.z.atan2(across.x)), ..Default::default() };
        c.is_valid().then_some(c)
    }).collect()
}
