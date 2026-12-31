// SPDX-License-Identifier: Apache-2.0
//! blood176 BLOOD176 (SR1_ISSUES #262, USER s146 'integrate blood ... the player chooses how bloody'): Options > Gore.
//!
//! RETAIL (VERIFIED in the exe, docs/agent_notes/blood176.md): the only blood in play is the bullet hit spray BloodHit =
//! blood-hit01.effect (sub_82132BA8), at most once per 200 ms per victim, thrown towards the SHOOTER. Blood pools and wall
//! splats were cut: the console command blood_pool is an empty function, bloodsplat01.tga is in no packfile, their 24 pool
//! and 148 splat slots are set up and never used. So: Retail (default) = the retail spray; Off = no blood;
//! Extra (OUR addition, all sizes / times GUESSED) = pools under bodies, splats on walls and ground, car hits.
//! Hard cap = the retail slot counts. STILWATER_BLOOD176=0 = old hand-made spray, no Gore row effect. STILWATER_GORE176=0|1|2 (QA) forces the setting.

use glam::Vec3;
use sr_physics::PhysicsWorld;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};

const MAX_POOLS: usize = 24;
const MAX_SPLATS: usize = 148;
const SPLAT_LIFE: f32 = 45.0;
const POOL_GROW: f32 = 10.0;
const POOL_AFTER: f32 = 30.0;
const FADE: f32 = 6.0;
const DRAW_DIST: f32 = 50.0; // retail Fade_Distance of the blood effects
/// Pending ray jobs handled per frame.
const JOBS_PER_FRAME: usize = 3;
pub const TEX_POOL: &str = "blood176_pool";
pub const TEX_SPLAT: [&str; 3] = ["blood176_splat0", "blood176_splat1", "blood176_splat2"];

/// Options > Gore: 0 Off, 1 Retail, 2 Extra.
pub static GORE: AtomicU8 = AtomicU8::new(1);

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BLOOD176").map_or(true, |v| v.trim() != "0"))
}
pub fn gore() -> u8 {
    static QA: std::sync::OnceLock<Option<u8>> = std::sync::OnceLock::new();
    QA.get_or_init(|| std::env::var("STILWATER_GORE176").ok().and_then(|v| v.trim().parse().ok())).unwrap_or_else(|| GORE.load(Ordering::Relaxed))
}
fn extra() -> bool { on() && gore() == 2 }

#[derive(Clone, Debug)]
struct Decal { pos: Vec3, axis: Vec3, half: f32, yaw: f32, tex: usize, age: f32, life: f32, tint: f32 }
#[derive(Clone, Debug)]
struct Pool { key: u64, body: Vec3, pos: Vec3, n: Vec3, yaw: f32, max: f32, age: f32, gone: f32 }
enum Job { Wall { pos: Vec3, dir: Vec3, big: f32 }, Drip { pos: Vec3 }, Pool { key: u64, pel: Vec3 } }

#[derive(Default)]
struct State {
    splats: std::collections::VecDeque<Decal>,
    pools: Vec<Pool>,
    jobs: std::collections::VecDeque<Job>,
    cars: Vec<(Vec3, Vec3)>,
    /// Bodies seen this frame -> pelvis; bodies already tried without a floor.
    bodies: HashMap<u64, Vec3>,
    tried: HashMap<u64, Vec3>,
    recent: Vec<(Vec3, f32)>,
    seed: u32,
    made: (u32, u32),
    log_t: f32,
    us: f32,
}
static S: std::sync::Mutex<Option<State>> = std::sync::Mutex::new(None);
fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> { S.lock().ok().map(|mut g| f(g.get_or_insert_with(|| State { seed: 0x9E37_79B9, ..Default::default() }))) }
impl State {
    fn r(&mut self) -> f32 { // 0..1
        let mut x = self.seed.max(1);
        x ^= x << 13; x ^= x >> 17; x ^= x << 5;
        self.seed = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }
}

/// A blood hit at `pos`, the bullet travelling along `dir`. False = too soon after the last one there (retail: 200 ms per
/// victim; here per 0.7 m sphere, the callers do not know the victim).
pub(crate) fn hit(pos: Vec3, dir: Vec3) -> bool {
    with(|s| {
        if s.recent.iter().any(|(p, _)| (*p - pos).length_squared() < 0.49) { return false; }
        s.recent.push((pos, 0.2));
        if gore() == 2 {
            s.jobs.push_back(Job::Wall { pos, dir, big: 1.0 });
            s.jobs.push_back(Job::Drip { pos });
            while s.jobs.len() > 24 { s.jobs.pop_front(); }
        }
        true
    }).unwrap_or(true)
}

/// A car hit a person at `pos` moving with `v` (Extra only).
pub(crate) fn car_hit(pos: Vec3, dir: Vec3) { if extra() { with(|s| if s.cars.len() < 6 { s.cars.push((pos, dir)) }); } }

/// A dead body lies still with its pelvis at `pel` (called every frame while it lies there).
pub(crate) fn body(key: u64, pel: Vec3) { if extra() && pel.is_finite() { with(|s| { s.bodies.insert(key, pel); }); } }

/// Once per frame (combat update): ageing, new pools, at most JOBS_PER_FRAME ray jobs.
pub(crate) fn frame(phys: &PhysicsWorld, fx: &mut crate::fx::Fx, dt: f32) {
    if !on() { return; }
    let cars = with(|s| std::mem::take(&mut s.cars)).unwrap_or_default();
    for (p, d) in cars { // our addition: spray + a wide splash on the road along the car's way
        fx.blood(p, -d);
        with(|s| { for k in 0..3 { s.jobs.push_back(Job::Drip { pos: p + d * (0.4 + 0.7 * k as f32) }); } s.jobs.push_back(Job::Wall { pos: p, dir: d, big: 1.5 }); });
    }
    with(|s| {
        let t0 = std::time::Instant::now();
        s.recent.retain_mut(|r| { r.1 -= dt; r.1 > 0.0 });
        if gore() != 2 { if !s.splats.is_empty() || !s.pools.is_empty() { s.splats.clear(); s.pools.clear(); } s.jobs.clear(); s.bodies.clear(); s.tried.clear(); return; }
        for d in s.splats.iter_mut() { d.age += dt; }
        s.splats.retain(|d| d.age < d.life);
        let bodies = std::mem::take(&mut s.bodies);
        for p in s.pools.iter_mut() {
            p.age += dt;
            if bodies.get(&p.key).is_some_and(|b| (*b - p.body).length() < 0.8) { p.gone = 0.0; } else { p.gone += dt; }
        }
        s.pools.retain(|p| p.gone < POOL_AFTER);
        for (k, pel) in &bodies {
            if s.pools.iter().any(|p| p.key == *k && p.gone == 0.0) || s.tried.get(k).is_some_and(|t| (*t - *pel).length() < 0.3) { continue; }
            s.tried.insert(*k, *pel);
            s.jobs.push_front(Job::Pool { key: *k, pel: *pel });
        }
        s.tried.retain(|k, _| bodies.contains_key(k));
        for _ in 0..JOBS_PER_FRAME {
            let Some(j) = s.jobs.pop_front() else { break };
            match j {
                Job::Wall { pos, dir, big } => {
                    let d = (dir.normalize_or(Vec3::Z) + Vec3::new(s.r() - 0.5, s.r() * 0.3 - 0.25, s.r() - 0.5) * 0.35).normalize_or(Vec3::Z);
                    if let Some(h) = phys.raycast_static(pos, d, 3.2) { splat(s, phys, h.point, h.normal, (0.42 - 0.07 * h.distance).max(0.16) * big, d); }
                }
                Job::Drip { pos } => {
                    let o = Vec3::new(s.r() - 0.5, 0.0, s.r() - 0.5) * 0.7;
                    if let Some(h) = phys.raycast_static(pos + o, Vec3::NEG_Y, 2.6) { let r = 0.09 + 0.12 * s.r(); splat(s, phys, h.point, h.normal, r, o); }
                }
                Job::Pool { key, pel } => {
                    let Some(h) = phys.raycast_static(pel + Vec3::Y * 0.4, Vec3::NEG_Y, 1.6).filter(|h| h.normal.y > 0.8) else { continue };
                    let want = 0.8 + 0.35 * s.r(); // 18650: 0.55-0.85 was nearly hidden by the body
                    let max = flat_radius(phys, h.point, h.normal, want);
                    if max < 0.15 { continue; }
                    if s.pools.len() >= MAX_POOLS { s.pools.remove(0); }
                    let yaw = s.r() * std::f32::consts::TAU;
                    s.pools.push(Pool { key, body: pel, pos: h.point, n: h.normal, yaw, max, age: 0.0, gone: 0.0 });
                    s.made.0 += 1;
                    log::info!("blood176: pool under body {key:x} at {:.1?} radius {max:.2} ({} live)", h.point, s.pools.len());
                }
            }
        }
        s.us = s.us.max(t0.elapsed().as_secs_f32() * 1e6);
        s.log_t += dt;
        if s.log_t > 5.0 { s.log_t = 0.0; if !s.splats.is_empty() || !s.pools.is_empty() { log::info!("blood176: {} splats {} pools live (made {} / {}), worst frame() {:.0} us", s.splats.len(), s.pools.len(), s.made.1, s.made.0, s.us); } s.us = 0.0; }
    });
}

/// Largest radius <= `want` whose rim still lies on the same flat surface (no overhang over kerbs, stairs, wall ends).
fn flat_radius(phys: &PhysicsWorld, p: Vec3, n: Vec3, want: f32) -> f32 {
    let u = n.any_orthonormal_vector();
    let v = n.cross(u);
    let mut r = want;
    for _ in 0..3 {
        let ok = (0..4).all(|k| {
            let a = k as f32 * std::f32::consts::FRAC_PI_2 + 0.6;
            let q = p + (u * a.cos() + v * a.sin()) * r * 0.85;
            phys.raycast_static(q + n * 0.25, -n, 0.5).is_some_and(|h| (h.distance - 0.25).abs() < 0.05 && h.normal.dot(n) > 0.9)
        });
        if ok { return r; }
        r *= 0.55;
    }
    0.0
}

fn splat(s: &mut State, phys: &PhysicsWorld, p: Vec3, n: Vec3, half: f32, along: Vec3) {
    let wall = n.y.abs() < 0.5;
    if !wall && n.y < 0.7 { return; } // ceilings, steep slopes
    let half = flat_radius(phys, p, n, half);
    if half < 0.05 { return; }
    // The card is spanned by `axis` and a level `across` = (cos yaw, 0, sin yaw): both have to lie in the surface.
    let (up, across) = if wall {
        let a = Vec3::new(-n.z, 0.0, n.x).normalize_or(Vec3::X);
        (a.cross(n).normalize_or(Vec3::Y), a)
    } else {
        let f = Vec3::new(along.x, 0.0, along.z).normalize_or(Vec3::Z);
        let a = Vec3::new(-f.z, 0.0, f.x);
        (a.cross(n).normalize_or(f), a)
    };
    let up = if wall && up.y < 0.0 { -up } else { up };
    let len = half * 2.0 * (1.0 + 0.35 * s.r());
    if s.splats.len() >= MAX_SPLATS { s.splats.pop_front(); }
    let lift = n * (0.018 + 0.004 * s.r());
    let (tex, tint, extra) = ((s.r() * 2.99) as usize, 0.8 + 0.3 * s.r(), s.r() * 15.0);
    s.splats.push_back(Decal { pos: p + lift - up * len * 0.5, axis: up * len, half, yaw: across.z.atan2(across.x), tex, age: 0.0, life: SPLAT_LIFE + extra, tint });
    s.made.1 += 1;
}

/// Decal cards for the renderer.
pub(crate) fn cards(eye: Vec3) -> Vec<sr_render::ParticleCard> {
    if !extra() { return Vec::new(); }
    with(|s| {
        let near = |p: Vec3| (p - eye).length_squared() < DRAW_DIST * DRAW_DIST;
        let mut out: Vec<sr_render::ParticleCard> = Vec::with_capacity(s.pools.len() + s.splats.len());
        for p in s.pools.iter().filter(|p| near(p.pos)) {
            let g = (p.age / POOL_GROW).clamp(0.0, 1.0);
            let r = p.max * (0.25 + 0.75 * (1.0 - (1.0 - g) * (1.0 - g)));
            let a = Vec3::new(p.yaw.cos(), 0.0, p.yaw.sin());
            let up = a.cross(p.n).normalize_or(Vec3::Z);
            let fade = ((POOL_AFTER - p.gone) / FADE).clamp(0.0, 1.0) * (p.age / 0.6).clamp(0.0, 1.0);
            out.push(card(TEX_POOL, p.pos + p.n * 0.016 - up * r, up * r * 2.0, r, p.yaw, 1.0, 0.94 * fade));
        }
        for d in s.splats.iter().filter(|d| near(d.pos)) {
            out.push(card(TEX_SPLAT[d.tex.min(2)], d.pos, d.axis, d.half, d.yaw, d.tint, 0.9 * ((d.life - d.age) / FADE).clamp(0.0, 1.0)));
        }
        out
    }).unwrap_or_default()
}
fn card(tex: &str, pos: Vec3, axis: Vec3, size: f32, yaw: f32, tint: f32, alpha: f32) -> sr_render::ParticleCard {
    sr_render::ParticleCard { pos, axis, size, colour: [tint, tint, tint, alpha], texture: Some(tex.to_owned()), soft: false, lit: true, world_yaw: Some(yaw), ..Default::default() }
}

/// QA only: STILWATER_BLOOD176_QA=gun|car: 5 s after the start the nearest person gets 4 hits (0.7 s apart) and dies (gun), or is hit
/// by a car at 14 m/s (car); the camera stands beside them. Shot towards a wall when there is one within 3 m.
pub(crate) fn qa(peds: &mut crate::peds::Peds, phys: &PhysicsWorld, me: Vec3, fx: &mut crate::fx::Fx, dt: f32) {
    static M: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    let m = *M.get_or_init(|| match std::env::var("STILWATER_BLOOD176_QA").unwrap_or_default().trim() { "gun" => 1, "car" => 2, "wall" => 3, _ => 0 });
    if m == 0 { return; }
    if m == 3 { // five hits 1.3 m in front of the wall nearest to the player, camera beside them
        static W: std::sync::Mutex<(f32, u32, Option<(Vec3, Vec3)>)> = std::sync::Mutex::new((0.0, 0, None));
        let Ok(mut w) = W.lock() else { return };
        w.0 += dt.min(0.1);
        if w.0 < 5.0 { return; }
        if w.2.is_none() {
            let o = me + Vec3::Y * 0.4;
            w.2 = (0..24).filter_map(|k| { let a = k as f32 * 0.2618; let d = Vec3::new(a.sin(), 0.0, a.cos()); phys.raycast_static(o, d, 12.0).filter(|h| h.normal.y.abs() < 0.3 && h.distance > 1.4).map(|h| (h.distance, h.point - d * 1.3, d)) }).min_by(|a, b| a.0.total_cmp(&b.0)).map(|b| (b.1, b.2));
            log::info!("blood176 QA: wall spot {:?} from {me:.1?}", w.2);
            if w.2.is_none() { w.0 = 4.0; return; }
        }
        let Some((p, d)) = w.2 else { return };
        if w.0 >= 6.0 + 0.8 * w.1 as f32 && w.1 < 5 { w.1 += 1; fx.blood(p, d); }
        let side = Vec3::new(-d.z, 0.0, d.x);
        let look = p + d * 0.9;
        let clear = |s: Vec3| phys.raycast_static(look, (s * 2.2 - d * 1.5).normalize(), 2.7).is_none();
        let cam = look + if clear(side) { side } else { -side } * 2.2 - d * 1.5 + Vec3::Y * 0.3;
        let v = look - cam;
        if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = Some((cam, (-v.x).atan2(-v.z).to_degrees(), (v.y / v.length().max(1e-3)).asin().to_degrees())); }
        return;
    }
    struct Q { t: f32, id: u64, at: Vec3, dir: Vec3, n: u32, cam: Vec3 }
    static ST: std::sync::Mutex<Q> = std::sync::Mutex::new(Q { t: 0.0, id: 0, at: Vec3::ZERO, dir: Vec3::Z, n: 0, cam: Vec3::ZERO });
    let Ok(mut q) = ST.lock() else { return };
    q.t += dt.min(0.1);
    if q.t < 5.0 { return; }
    let view = peds.combat_view();
    if q.id == 0 {
        let wall = |p: Vec3| (0..12).filter_map(|k| { let a = k as f32 * 0.5236; let d = Vec3::new(a.sin(), 0.0, a.cos()); phys.raycast_static(p + Vec3::Y * 1.2, d, 2.6).filter(|h| h.normal.y.abs() < 0.3).map(|h| (h.distance, d)) }).min_by(|a, b| a.0.total_cmp(&b.0));
        let best = view.iter().filter(|v| v.alive && (v.feet - me).length() < 25.0).map(|v| { let w = wall(v.feet); (v.id, v.feet, w, (v.feet - me).length() + if w.is_some() || m == 2 { 0.0 } else { 14.0 }) }).min_by(|a, b| a.3.total_cmp(&b.3));
        let Some((id, at, w, _)) = best else { q.t = 4.0; return };
        q.id = id; q.at = at; q.dir = w.map_or((at - me).with_y(0.0).normalize_or(Vec3::Z), |w| w.1); q.t = 5.0;
        log::info!("blood176 QA: ped {id} at {at:.1?}, wall {:?}", w.map(|w| w.0));
    }
    let now = view.iter().find(|v| v.id == q.id).map(|v| v.feet);
    if q.n < 5 && let Some(p) = now { q.at = p; }
    let due = 6.0 + 0.7 * q.n as f32;
    if q.t >= due && q.n < 5 {
        q.n += 1;
        let from = q.at - q.dir * 4.0;
        if m == 2 {
            q.n = 5;
            let r = peds.hit(q.id, crate::ped_react::PedHit { from: q.at - q.dir * 1.5, dir: q.dir, damage: 112.0, kind: crate::ped_react::PedHitKind::Vehicle, knockdown: true, killed: true });
            log::info!("blood176 QA: car hit -> {r:?}");
        } else {
            fx.blood(q.at + Vec3::Y * 1.25 - q.dir * 0.2, q.dir);
            let r = peds.hit(q.id, crate::ped_react::PedHit { from, dir: q.dir, damage: 10.0, kind: crate::ped_react::PedHitKind::Bullet, knockdown: false, killed: q.n >= 5 });
            log::info!("blood176 QA: shot {} -> {r:?}", q.n);
        }
    }
    let look = q.at + Vec3::Y * if q.n >= 5 { 0.4 } else { 1.0 };
    let side = Vec3::new(-q.dir.z, 0.0, q.dir.x);
    if q.cam == Vec3::ZERO || q.n < 5 {
        let clear = |s: Vec3| { let d = s * 2.6 - q.dir * 1.6 + Vec3::Y * 1.1; let l = d.length(); (phys.raycast_static(look, d / l, l).map_or(l, |h| h.distance - 0.2), d / l) };
        let (a, b) = (clear(side), clear(-side));
        let (l, d) = if a.0 >= b.0 { a } else { b };
        q.cam = look + d * l.max(1.2);
    }
    let v = look - q.cam;
    if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = Some((q.cam, (-v.x).atan2(-v.z).to_degrees(), (v.y / v.length().max(1e-3)).asin().to_degrees())); }
}

/// Generated textures (retail ships none): one pool, three splats, 128 x 128 RGBA.
pub fn textures() -> Vec<(String, u32, u32, Vec<u8>)> {
    const N: i32 = 128;
    let mut seed = 0x1357_2468u32;
    let mut r = move || { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; (seed >> 8) as f32 / (1u32 << 24) as f32 };
    let mut out = Vec::new();
    for k in 0..4usize {
        // Circles (x, y, radius) in -1..1 joined by a smooth field -> uneven rim.
        let mut c: Vec<(f32, f32, f32)> = Vec::new();
        if k == 0 {
            c.push((0.0, 0.0, 0.55));
            for i in 0..9 { let a = i as f32 * 0.698 + r() * 0.5; let d = 0.38 + 0.16 * r(); c.push((a.cos() * d, a.sin() * d, 0.2 + 0.13 * r())); }
        } else {
            c.push((0.05 * r(), 0.1, 0.24 + 0.08 * r()));
            for _ in 0..7 { let a = r() * 6.283; let d = 0.18 + 0.2 * r(); c.push((a.cos() * d, a.sin() * d + 0.05, 0.07 + 0.09 * r())); }
            for _ in 0..34 { let a = r() * 6.283; let d = 0.4 + 0.52 * r(); c.push((a.cos() * d, a.sin() * d, 0.012 + 0.04 * r() * (1.1 - d))); }
        }
        let mut px = Vec::with_capacity((N * N * 4) as usize);
        for y in 0..N { for x in 0..N {
            let (u, v) = ((x as f32 + 0.5) / N as f32 * 2.0 - 1.0, (y as f32 + 0.5) / N as f32 * 2.0 - 1.0);
            // signed "inside" depth in texture units: smooth union of the circles
            let mut f = -9.0f32;
            for &(cx, cy, cr) in &c {
                let e = cr - ((u - cx) * (u - cx) + (v - cy) * (v - cy)).sqrt();
                let h = (0.5 + 0.5 * (e - f) / 0.06).clamp(0.0, 1.0);
                f = if f < -8.0 { e } else { f + (e - f) * h + 0.06 * h * (1.0 - h) };
            }
            let a = (f / 0.03).clamp(0.0, 1.0);
            let deep = (f / 0.22).clamp(0.0, 1.0); // thin rim lighter, middle darker
            let red = 118.0 - 52.0 * deep;
            px.extend_from_slice(&[red as u8, (red * 0.05) as u8, (red * 0.04) as u8, (a * (0.78 + 0.22 * deep) * 255.0) as u8]);
        } }
        out.push((if k == 0 { TEX_POOL.to_owned() } else { TEX_SPLAT[k - 1].to_owned() }, N as u32, N as u32, px));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blood176_textures_have_shape() {
        for (n, w, h, px) in textures() {
            assert_eq!(px.len(), (w * h * 4) as usize);
            let solid = px.chunks(4).filter(|p| p[3] > 128).count() as f32 / (w * h) as f32;
            assert!((0.03..0.8).contains(&solid), "{n}: {solid}");
            assert!(px[3] == 0, "{n}: corner is empty");
        }
    }
    #[test]
    fn blood176_same_victim_cooldown() {
        let p = Vec3::new(9000.0, 1.0, 9000.0);
        assert!(hit(p, Vec3::X));
        assert!(!hit(p + Vec3::X * 0.2, Vec3::X));
        assert!(hit(p + Vec3::X * 3.0, Vec3::X));
    }
}
