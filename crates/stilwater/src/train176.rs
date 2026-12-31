// SPDX-License-Identifier: Apache-2.0
//! fix176 TRAIN176 (SR1_ISSUES #252, USER s144 + s171 'did you add the train yet?'): the retail El train.
//!
//! RETAIL DATA (VERIFIED):
//! - sr_city.bbcity: after the train station records (map55::parse_stations) a rail block: 439 cubic Bezier splines (point / in / out
//!   arrays, length, next / previous links, side 0 / 1 / -1) = two parallel tracks round the whole city + a third loop, ~23 km.
//! - exe (sub_8242D460 / CBB8 / CF18 / E3D0 / E618 + the Num_cars_per_train.. cvars): 4 cars of `sp_eltrain_01` per train, 12.94 m
//!   car to car, axle points at (0, -1.8456, +-4.66), speed 17.8816 m/s (40 mph), one train at a time: on a random spline within 200 m
//!   of the player, gone past 250 m, the next one 1-2 s later. First car = variant 'El Train Front', the others 'El Train Rear'.
//! - foley_engine EL_TRAIN_new = SFX_TRAIN_ENGINE_1 / _2 (15..150 m), SFX_TRAIN_HORN_1; map_other_train on the map.
//! - gameplay_constants hit_by_car: ragdoll_vel_threshold_mph_train 10, high_vel_damage_pct 0.5 at 40 mph.
//! OURS: the train appears further away (SPAWN_R: our draw distance is longer than retail's), engine loop level at the constant speed
//! (GUESSED 3000 rpm), horn when someone is on the rails ahead + sometimes when it comes near (GUESSED), cars are kinematic boxes.
//! STILWATER_TRAIN176=0 = no trains (old). QA: STILWATER_TRAIN176_QA (see qa()).

use std::cell::RefCell;
use std::sync::mpsc::{Receiver, channel};

use glam::{Mat3, Mat4, Quat, Vec3};
use sr_render::{EntityInstance, Renderer};

use crate::drive::{CarModels, CarPrep, CarUpload};
use sr_formats::vpp::PackSet;

const CARS: usize = 4;
const SPACING: f32 = 12.94;
const AXLE_Z: f32 = 4.66;
const AXLE_Y: f32 = -1.8456;
const SPEED: f32 = 17.8816;
/// Retail 200 m (train_spawn_distance); further out here so it never pops in in plain view (GUESSED).
const SPAWN_R: f32 = 340.0;
const NEAR_R: f32 = 200.0;
const GONE: f32 = 1.25;
const STEP: f32 = 1.0;
const ID: u32 = 0xA000_0000;

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TRAIN176").map_or(true, |v| v.trim() != "0"))
}

/// One rail spline, sampled every ~STEP m (engine space).
pub struct Rail {
    pub pts: Vec<Vec3>,
    pub len: f32,
    pub next: Vec<usize>,
    pub prev: Vec<usize>,
}

impl Rail {
    fn at(&self, s: f32) -> Vec3 {
        let n = self.pts.len() - 1;
        let f = (s / self.len.max(1e-3)).clamp(0.0, 1.0) * n as f32;
        let i = (f as usize).min(n - 1);
        self.pts[i].lerp(self.pts[i + 1], f - i as f32)
    }
}

/// The rail block of sr_city.bbcity_xbox2.
pub fn parse(d: &[u8]) -> Vec<Rail> {
    const STATIONS: usize = 0x2C7D68;
    let u = |o: usize| d.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let v3 = |o: usize| Some(Vec3::new(-f32::from_bits(u(o)? as u32), f32::from_bits(u(o + 4)? as u32), f32::from_bits(u(o + 8)? as u32)));
    let go = || -> Option<Vec<Rail>> {
        let n = u(STATIONS + 0x18)?;
        let b = STATIONS + 0x1C + n * 0x1D8 + 0x40;
        // count, spline records; count, points; count, in handles; count, out handles; links
        let (count, recs) = (u(b)?, u(b + 4)?);
        let (np, p) = (u(b + 8)?, u(b + 12)?);
        let (i, o) = (u(b + 20)?, u(b + 28)?);
        let (nl, next, prev) = (u(b + 32)?, u(b + 36)?, u(b + 52)?);
        if count == 0 || count > 4096 || np > 65536 || nl > 65536 { return None; }
        let mut out = Vec::with_capacity(count);
        for k in 0..count {
            let r = b + recs + 80 * k;
            let c = u(r + 12)? >> 16;
            if c < 2 || c > np { return None; }
            let arr = |base: usize, off: usize, j: usize| v3(b + base + off + 12 * j);
            let mut fine = Vec::new();
            for j in 0..c - 1 {
                let (a, h0, h1, z) = (arr(p, u(r)?, j)?, arr(o, u(r + 8)?, j)?, arr(i, u(r + 4)?, j + 1)?, arr(p, u(r)?, j + 1)?);
                let n = ((a.distance(z) / STEP * 4.0).ceil() as usize).clamp(8, 4096);
                for q in 0..n {
                    let t = q as f32 / n as f32;
                    let w = 1.0 - t;
                    fine.push(a * (w * w * w) + h0 * (3.0 * w * w * t) + h1 * (3.0 * w * t * t) + z * (t * t * t));
                }
            }
            fine.push(arr(p, u(r)?, c - 1)?);
            // even spacing along the arc
            let len: f32 = fine.windows(2).map(|w| w[0].distance(w[1])).sum();
            let n = ((len / STEP).round() as usize).max(1);
            let mut pts = Vec::with_capacity(n + 1);
            let (mut seg, mut done) = (0usize, 0.0f32);
            for q in 0..n {
                let want = len * q as f32 / n as f32;
                while seg + 2 < fine.len() && done + fine[seg].distance(fine[seg + 1]) < want { done += fine[seg].distance(fine[seg + 1]); seg += 1; }
                let l = fine[seg].distance(fine[seg + 1]).max(1e-6);
                pts.push(fine[seg].lerp(fine[seg + 1], ((want - done) / l).clamp(0.0, 1.0)));
            }
            pts.push(*fine.last()?);
            let (nn, np) = (u(r + 48)? >> 16, u(r + 48)? & 0xffff);
            let link = |base: usize, off: usize, n: usize| -> Option<Vec<usize>> { (0..n).map(|j| Some(u(b + base + off + 4 * j)? / 80).filter(|x| *x < count)).collect() };
            out.push(Rail { pts, len, next: link(next, u(r + 52)?, nn)?, prev: link(prev, u(r + 56)?, np)? });
        }
        Some(out)
    };
    go().unwrap_or_default()
}

struct Loaded {
    rails: Vec<Rail>,
    front: Option<CarPrep>,
    rear: Option<CarPrep>,
}

struct Model {
    models: CarModels,
    lo: Vec3,
    hi: Vec3,
}

#[derive(Clone, Copy)]
struct Pose {
    pos: Vec3,
    rot: Quat,
}

struct Train {
    /// splines from the tail to the front, the front axle runs `s` m into the last one
    route: Vec<usize>,
    s: f32,
    cars: [Pose; CARS],
    horn: f32,
    honked: bool,
    spin: f32,
}

#[derive(Default)]
struct St {
    rx: Option<Receiver<Loaded>>,
    rails: Vec<Rail>,
    up: Vec<(bool, CarUpload, Vec3, Vec3)>,
    front: Option<&'static Model>,
    rear: Option<&'static Model>,
    train: Option<Train>,
    wait: f32,
    rng: u32,
    asked: bool,
    qa_t: f32,
    qa_near: bool,
    qa_hit: bool,
    log_t: f32,
}

thread_local! { static ST: RefCell<St> = RefCell::new(St { wait: 3.0, rng: 0x51f1_5e0d, ..Default::default() }); }

fn rnd(s: &mut u32) -> f32 {
    *s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    (*s >> 8) as f32 / (1u32 << 24) as f32
}

fn load(dir: std::path::PathBuf) -> anyhow::Result<Loaded> {
    let packs = std::sync::Arc::new(PackSet::open_dir(&dir).map_err(|e| anyhow::anyhow!("{e}"))?);
    let city = packs.read("sr_city.bbcity_xbox2").map_err(|e| anyhow::anyhow!("{e}"))?;
    let rails = parse(&city);
    let tables = sr_tables::TableSet::from_packset(packs.clone());
    let one = |variant: &str| -> Option<CarPrep> {
        crate::carvar150::FORCE176.with(|f| *f.borrow_mut() = Some(variant.to_string()));
        let r = crate::drive::load_car_data(&packs, &tables, "sp_eltrain_01", true);
        crate::carvar150::FORCE176.with(|f| *f.borrow_mut() = None);
        match r {
            Ok(d) => {
                log::info!("train176: sp_eltrain_01 '{variant}' built {:?}, {} wheels, box {:.2?} .. {:.2?}", d.car.variant, d.car.wheels.len(), d.car.bbox_min, d.car.bbox_max);
                Some(crate::drive::prepare_car(&format!("sp_eltrain_01#{variant}"), d))
            }
            Err(e) => { log::warn!("train176: sp_eltrain_01: {e:#}"); None }
        }
    };
    let front = one("El Train Front");
    let rear = one("El Train Rear");
    Ok(Loaded { rails, front, rear })
}

/// The point `back` m behind the front axle.
fn behind(rails: &[Rail], t: &Train, back: f32) -> Vec3 {
    let mut s = t.s - back;
    let mut i = t.route.len() - 1;
    while s < 0.0 && i > 0 { i -= 1; s += rails[t.route[i]].len; }
    rails[t.route[i]].at(s)
}

fn pose(rails: &[Rail], t: &Train) -> [Pose; CARS] {
    std::array::from_fn(|k| {
        let f = behind(rails, t, k as f32 * SPACING);
        let r = behind(rails, t, k as f32 * SPACING + 2.0 * AXLE_Z);
        let z = (f - r).normalize_or(Vec3::Z);
        let x = Vec3::Y.cross(z).normalize_or(Vec3::X);
        let rot = Quat::from_mat3(&Mat3::from_cols(x, z.cross(x), z));
        Pose { pos: (f + r) * 0.5 - rot * (Vec3::Y * AXLE_Y), rot }
    })
}

/// A train for a player at `p`: random spline in reach (retail rule), started upstream outside SPAWN_R.
fn spawn(rails: &[Rail], p: Vec3, rng: &mut u32) -> Option<Train> {
    let near: Vec<usize> = (0..rails.len()).filter(|&i| rails[i].pts.iter().step_by(8).any(|q| q.distance(p) < NEAR_R)).collect();
    if near.is_empty() { return None; }
    let k = near[(rnd(rng) * near.len() as f32) as usize % near.len()];
    let need = CARS as f32 * SPACING + 20.0;
    // upstream until out of reach, then the length of the train more
    let (mut route, mut cur, mut total) = (vec![k], k, 0.0f32);
    let mut start = None;
    while total < 6000.0 {
        let pr = &rails[cur].prev;
        if pr.is_empty() { break; }
        cur = pr[(rnd(rng) * pr.len() as f32) as usize % pr.len()];
        route.push(cur);
        total += rails[cur].len;
        match start {
            None if rails[cur].pts.iter().all(|q| q.distance(p) > SPAWN_R) => start = Some((route.len() - 1, 0.0f32)),
            Some((_, l)) if l > need => break,
            Some((i, l)) => start = Some((i, l + rails[cur].len)),
            _ => {}
        }
    }
    let (i, l) = start?;
    if l < need { return None; }
    let mut r: Vec<usize> = route[i..].to_vec();
    r.reverse();
    let s = rails[route[i]].len * 0.5;
    let mut t = Train { route: r, s, cars: [Pose { pos: Vec3::ZERO, rot: Quat::IDENTITY }; CARS], horn: 0.0, honked: false, spin: 0.0 };
    // up to the edge of the reach (long splines start far out: it must not count as gone at once)
    for _ in 0..3000 { if t.cars[0].pos.distance(p) < SPAWN_R { break; } advance(rails, &mut t, 1.0, rng); t.cars = pose(rails, &t); }
    t.cars = pose(rails, &t);
    log::info!("train176: train on the way: spline {k} (one of {} within {NEAR_R} m), starts {:.0} m out at {:.0}", near.len(), t.cars[0].pos.distance(p), t.cars[0].pos);
    Some(t)
}

fn half(m: &Model) -> (Vec3, Vec3) {
    let lo = Vec3::new(m.lo.x, AXLE_Y + 0.35, m.lo.z);
    ((lo + m.hi) * 0.5, (m.hi - lo) * 0.5)
}

/// Per frame (app.rs, before sync_colliders). `p` = player (or camera).
pub(crate) fn frame(dt: f32, p: Vec3, dir: Option<&std::path::Path>, player: &mut crate::player::Player, traffic: &mut crate::traffic::TrafficRuntime, renderer: &mut Renderer) {
    if !on() { return; }
    ST.with(|st| {
        let st = &mut *st.borrow_mut();
        if !st.asked {
            st.asked = true;
            st.qa_near = std::env::var("STILWATER_TRAIN176_QA").is_ok_and(|v| v.trim() == "1");
            let Some(dir) = dir.map(|d| d.to_path_buf()) else { return };
            let (tx, rx) = channel();
            std::thread::Builder::new().name("train176".into()).spawn(move || match load(dir) {
                Ok(l) => { tx.send(l).ok(); }
                Err(e) => log::warn!("train176: {e:#}"),
            }).ok();
            st.rx = Some(rx);
        }
        if let Some(l) = st.rx.as_ref().and_then(|r| r.try_recv().ok()) {
            st.rx = None;
            log::info!("train176: {} rail splines, {:.1} km", l.rails.len(), l.rails.iter().map(|r| r.len).sum::<f32>() / 1000.0);
            st.rails = l.rails;
            for (front, c) in [(true, l.front), (false, l.rear)] {
                if let Some(c) = c { let (lo, hi) = (c.car.bbox_min, c.car.bbox_max); st.up.push((front, CarUpload::new(c), lo, hi)); }
            }
        }
        if let Some((_, u, ..)) = st.up.first_mut() {
            if u.step(renderer, std::time::Duration::from_micros(800)) {
                let (front, u, lo, hi) = st.up.remove(0);
                if let Some((_, _, _, models)) = u.finish() {
                    let m: Option<&'static Model> = Some(Box::leak(Box::new(Model { models, lo, hi }))); // two for the whole run
                    if front { st.front = m } else { st.rear = m }
                }
            }
            return;
        }
        qa(st, dt);
        let St { rails, front, rear, train, wait, rng, log_t, qa_near, qa_hit, .. } = st;
        let (Some(front), Some(rear)) = (*front, *rear) else { return };
        if rails.is_empty() || dt <= 0.0 { return; }
        let model = |k: usize| if k == 0 { front } else { rear };
        // gone?
        if let Some(t) = train.as_ref() {
            if t.cars.iter().all(|c| c.pos.distance(p) > SPAWN_R * GONE) {
                log::info!("train176: train gone");
                *train = None;
                *wait = 1.0 + rnd(rng);
            }
        }
        if train.is_none() {
            *wait -= dt;
            if *wait > 0.0 { return; }
            *wait = 1.0 + rnd(rng);
            *train = spawn(rails, p, rng);
            if std::mem::take(qa_near) && let Some(t) = train.as_mut() {
                // QA: bring it close at once
                for _ in 0..6000 { if t.cars[0].pos.distance(p) < 110.0 { break; } advance(rails, t, 1.0, rng); t.cars = pose(rails, t); }
            }
        }
        let Some(t) = train.as_mut() else { return };
        // QA: STILWATER_TRAIN176_HITQA=rail|roof - once: the player on the rails 40 m ahead / on the roof of the second car
        if !*qa_hit && t.cars[0].pos.distance(p) < 100.0 && let Ok(m) = std::env::var("STILWATER_TRAIN176_HITQA") {
            *qa_hit = true;
            let k = if m.trim() == "roof" { 1 } else { 0 };
            let c = t.cars[k];
            let at = if k == 1 { c.pos + c.rot * Vec3::new(0.3, model(1).hi.y + 0.1, 0.0) } else { let mut a = Train { route: t.route.clone(), s: t.s, cars: t.cars, horn: 0.0, honked: true, spin: 0.0 }; advance(rails, &mut a, 40.0, rng); behind(rails, &a, 0.0) };
            let f = c.rot * Vec3::Z;
            player.place(at, f.x.atan2(f.z));
            log::info!("train176 qa: player put at {at:.1} ({m})");
        }
        let old = t.cars;
        advance(rails, t, SPEED * dt, rng);
        t.spin += SPEED * dt / 0.45;
        t.cars = pose(rails, t);
        // a passenger on the roof moves along
        let feet = player.position();
        let onfoot = player.active && !player.in_vehicle();
        if onfoot {
            for k in 0..CARS {
                let m = model(k);
                let l = old[k].rot.inverse() * (feet - old[k].pos);
                if l.x > m.lo.x - 0.2 && l.x < m.hi.x + 0.2 && l.z > m.lo.z - 0.2 && l.z < m.hi.z + 0.2 && (l.y - m.hi.y).abs() < 0.5 {
                    let d = t.cars[k].pos + t.cars[k].rot * l - feet;
                    player.carry176(d);
                    break;
                }
            }
        }
        // cars on the rails are thrown aside
        for k in 0..CARS {
            let (c, h) = half(model(k));
            let (pos, rot) = (t.cars[k].pos, t.cars[k].rot);
            let vel = rot * Vec3::Z * SPEED;
            let hit = |q: Vec3| -> Option<Vec3> {
                let l = rot.inverse() * (q - pos) - c;
                (l.x.abs() < h.x + 0.9 && l.z.abs() < h.z + 1.6 && l.y.abs() < h.y + 0.6).then(|| vel + rot * Vec3::X * if l.x >= 0.0 { 5.0 } else { -5.0 } + Vec3::Y * 1.5)
            };
            let ids: Vec<_> = player.physics().vehicle_ids().collect();
            for id in ids {
                let Some(v) = player.physics_mut().vehicle_mut(id) else { continue };
                if let Some(nv) = hit(v.sim.position) && v.sim.velocity.dot(nv) < SPEED * SPEED * 0.6 {
                    v.sim.velocity = nv;
                    v.sim.angular_velocity += Vec3::Y * 1.2;
                    v.asleep = false;
                    crate::sfx::play("IMP TRAIN HARD", Some(v.sim.position), 1.0);
                    log::info!("train176: hits a car at {:.1}", v.sim.position);
                }
            }
            for v in traffic.director.cars.iter_mut() {
                if let Some(nv) = hit(v.sim.position) && v.sim.velocity.dot(nv) < SPEED * SPEED * 0.6 {
                    v.sim.velocity = nv;
                    v.sim.angular_velocity += Vec3::Y * 1.2;
                    v.panic_t = v.panic_t.max(7.0);
                    crate::sfx::play("IMP TRAIN HARD", Some(v.sim.position), 1.0);
                    log::info!("train176: hits traffic car {} at {:.1}", v.id, v.sim.position);
                }
            }
        }
        // horn: somebody on the rails ahead, or (sometimes) once per pass near the player
        t.horn -= dt;
        let (f, fz) = (t.cars[0].pos, t.cars[0].rot * Vec3::Z);
        let rel = p - f;
        let (ahead, side) = (rel.dot(fz), (rel - fz * rel.dot(fz)).length());
        if t.horn <= 0.0 && ((ahead > 0.0 && ahead < 90.0 && side < 4.0) || (!t.honked && rel.length() < 110.0 && ahead > 0.0)) {
            let danger = side < 4.0;
            if danger || rnd(rng) < 0.5 { crate::sfx::play("SFX_TRAIN_HORN_1", Some(f), 1.0); log::info!("train176: horn ({ahead:.0} m ahead, {side:.0} m aside)"); }
            t.honked = true;
            t.horn = if danger { 2.5 } else { 6.0 };
        }
        let (a, b) = (t.cars[0].pos, t.cars[CARS - 1].pos);
        if a.distance(p).min(b.distance(p)) < 220.0 {
            crate::sfx::loops35("train176", &[(0, "SFX_TRAIN_ENGINE_1", a, 0.55), (1, "SFX_TRAIN_ENGINE_2", a, 0.333), (2, "SFX_TRAIN_ENGINE_1", b, 0.55)]);
        } else {
            crate::sfx::loops35("train176", &[]);
        }
        *log_t -= dt;
        if *log_t <= 0.0 { *log_t = 5.0; log::info!("train176: front car at {:.0}, {:.0} m from the player", a, a.distance(p)); }
    });
}

fn advance(rails: &[Rail], t: &mut Train, d: f32, rng: &mut u32) {
    t.s += d;
    while let Some(&k) = t.route.last() && t.s > rails[k].len {
        let n = &rails[k].next;
        if n.is_empty() { t.s = rails[k].len; break; }
        t.s -= rails[k].len;
        t.route.push(n[(rnd(rng) * n.len() as f32) as usize % n.len()]);
    }
    // drop splines behind the last car
    let mut l: f32 = t.s + t.route[..t.route.len() - 1].iter().map(|i| rails[*i].len).sum::<f32>();
    while t.route.len() > 2 && l - rails[t.route[0]].len > CARS as f32 * SPACING + 10.0 { l -= rails[t.route[0]].len; t.route.remove(0); }
}

/// Collision boxes of the cars (kinematic, like traffic cars).
pub(crate) fn boxes(focus: Vec3) -> Vec<sr_physics::ObstacleBox> {
    if !on() { return Vec::new(); }
    ST.with(|st| {
        let st = st.borrow();
        let (Some(t), Some(f), Some(r)) = (st.train.as_ref(), st.front, st.rear) else { return Vec::new() };
        t.cars.iter().enumerate().filter(|(_, c)| c.pos.distance_squared(focus) < 110.0 * 110.0).map(|(k, c)| {
            let (o, h) = half(if k == 0 { f } else { r });
            sr_physics::ObstacleBox { id: ID + k as u32, center: c.pos + c.rot * o, rotation: c.rot, half: h, velocity: c.rot * Vec3::Z * SPEED, mass: 60_000.0 }
        }).collect()
    })
}

/// The cars as boxes AI traffic never drives into (level crossings).
pub(crate) fn solid(focus: Vec3) -> Vec<(Vec3, Quat, Vec3)> { boxes(focus).into_iter().map(|b| (b.center, b.rotation, b.half)).collect() }

/// The train touching the on-foot player at `feet` (traffic.rs player_frame124).
pub(crate) fn foot_hit(feet: Vec3) -> Option<crate::traffic::FootHit124> {
    if !on() { return None; }
    ST.with(|st| {
        let st = st.borrow();
        let (t, f, r) = (st.train.as_ref()?, st.front?, st.rear?);
        for (k, c) in t.cars.iter().enumerate() {
            let (o, h) = half(if k == 0 { f } else { r });
            let l = c.rot.inverse() * (feet - c.pos) - o;
            if l.y > h.y - 0.6 || l.y + 1.8 < -h.y { continue; }
            let (px, pz) = (h.x + 0.35 - l.x.abs(), h.z + 0.35 - l.z.abs());
            if px <= 0.0 || pz <= 0.0 { continue; }
            let vel = c.rot * Vec3::Z * SPEED;
            let front = k == 0 && l.z > 0.0 && pz < 1.5;
            let n = c.rot * if front { Vec3::Z } else { Vec3::X * l.x.signum() };
            let n = n.with_y(0.0).normalize_or_zero();
            return Some(crate::traffic::FootHit124 { id: ID + k as u32, push: n * (if front { pz } else { px } + 0.02), impact: if front { SPEED } else { 0.0 }, vel, speed: SPEED });
        }
        None
    })
}

pub(crate) fn is_train(id: u32) -> bool { (id & 0xF000_0000) == ID }

/// Cars to draw.
pub(crate) fn instances() -> Vec<EntityInstance<'static>> {
    if !on() { return Vec::new(); }
    ST.with(|st| {
        let st = st.borrow();
        let (Some(t), Some(f), Some(r)) = (st.train.as_ref(), st.front, st.rear) else { return Vec::new() };
        let mut out = Vec::new();
        for (k, c) in t.cars.iter().enumerate() {
            let m = if k == 0 { f } else { r };
            let w = Mat4::from_rotation_translation(c.rot, c.pos);
            out.push(EntityInstance { model: &m.models.body, transform: w, palette: None, paint: [1.0; 3] });
            for (_, rest, g) in &m.models.wheels { out.push(EntityInstance { model: g, transform: w * *rest * Mat4::from_rotation_x(t.spin), palette: None, paint: [1.0; 3] }); }
        }
        out
    })
}

/// QA only. STILWATER_TRAIN176_QA=1: the first train is brought to 110 m of the player at once. STILWATER_TRAIN176_CAM =
/// "t,car,x,y,z;..." (seconds since the train is there): camera fixed to car <car> at that car-local offset, looking at the car.
fn qa(st: &mut St, dt: f32) {
    static CAM: std::sync::OnceLock<Vec<[f32; 5]>> = std::sync::OnceLock::new();
    let cam = CAM.get_or_init(|| std::env::var("STILWATER_TRAIN176_CAM").unwrap_or_default().split(';').filter_map(|s| {
        let v: Vec<f32> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        <[f32; 5]>::try_from(v).ok()
    }).collect());
    if cam.is_empty() { return; }
    let Some(t) = st.train.as_ref() else { return };
    st.qa_t += dt;
    let Some(c) = cam.iter().rev().find(|c| st.qa_t >= c[0]) else { return };
    let car = t.cars[(c[1] as usize).min(CARS - 1)];
    let at = car.pos + car.rot * Vec3::new(c[2], c[3], c[4]);
    let l = (car.pos + Vec3::Y * 0.3) - at;
    if let Ok(mut v) = crate::mission::actors::VQA_CAM124.lock() {
        *v = (c[2] != 0.0 || c[4] != 0.0).then(|| (at, (-l.x).atan2(-l.z).to_degrees(), (l.y / l.length().max(1e-3)).asin().to_degrees()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn train176_rails_from_retail_data() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let packs = PackSet::open_dir(std::path::Path::new(&dir)).expect("packs");
        let r = parse(&packs.read("sr_city.bbcity_xbox2").expect("city"));
        assert_eq!(r.len(), 439);
        for (i, a) in r.iter().enumerate() {
            for &n in &a.next { assert!(a.pts.last().unwrap().distance(r[n].pts[0]) < 1.0, "spline {i} -> {n}"); }
            for &n in &a.prev { assert!(a.pts[0].distance(*r[n].pts.last().unwrap()) < 1.0, "spline {i} <- {n}"); }
        }
        // a train near Saint's Row station drives without gaps between the cars
        let p = Vec3::new(577.0, 5.0, 128.0);
        let mut rng = 7;
        for _ in 0..6 {
            let mut t = spawn(&r, p, &mut rng).expect("train");
            assert!(t.cars.iter().all(|c| c.pos.distance(p) > SPAWN_R - 60.0) && t.cars[0].pos.distance(p) < SPAWN_R + 5.0);
            let mut near = f32::MAX;
            for _ in 0..3000 {
                let o = t.cars;
                advance(&r, &mut t, 0.3, &mut rng);
                t.cars = pose(&r, &t);
                for k in 0..CARS {
                    assert!((t.cars[k].pos.distance(o[k].pos) - 0.3).abs() < 0.12, "jump {}", t.cars[k].pos.distance(o[k].pos));
                    if k > 0 { let g = t.cars[k].pos.distance(t.cars[k - 1].pos); assert!((g - SPACING).abs() < 0.6, "gap {g}"); }
                }
                near = near.min(t.cars[0].pos.distance(p));
            }
            assert!(near < NEAR_R + 30.0, "never came near: {near}");
        }
    }
}
