// SPDX-License-Identifier: Apache-2.0
//! wreck80 (session 80): DESTROYED mission boats / helis stay as burning WRECKS instead of vanishing.
//! USER s80: "the other boats don't explode 'correctly' - like the explosion happens but it just despawns".
//! Before: sr2_gun79 destroyed79 set io.vehicles[n].destroyed -> fireball, and sr2_flow62 push skipped destroyed vehicles
//! (gone in the same frame). STILWATER_WRECK80 (=0 old):
//! - the wreck keeps being drawn (flow62 push // wreck80), charred: every material darkened to a burnt shell (sr-render
//!   instance paint encoding char80 -> Object.misc.w, // wreck80 in entity.rs / entity.wgsl), fades in over 0.8 s.
//! - BOATS (boat_*): engine dead -> the wreck drifts on (speed decays ~3 s), slowly turns, burns + smokes on the deck,
//!   lists and settles stern-first, then sinks below the sea (y -6); removed (shown = false) when fully under / after 30 s.
//! - HELIS (heli_*): lose control: fall (gravity, part lift), spin up (tail rotor lost) and pitch/roll, burning with a smoke
//!   trail; on hitting the sea a second explosion (gun79 explode79 + spray), then it sinks like a boat and is removed.
//! - riders: killed by destroyed79 (unchanged) and stay at their seats in the wreck (sink / fall with it) - GUESSED stand-in
//!   for retail ejected burning bodies.
//! - fire / smoke: smoke80 burn80 API when STILWATER_SMOKE80 is on, else an own simple fire + black smoke emitter.
//! RETAIL (VERIFIED): boat_speed01_veh Effects/Explosion = 'Exp Boat', heli_4dr_police01_veh Effects/Explosion = 'Plane'
//! (gun79 dump 9843); tss01.lua has no own wreck logic (on_vehicle_destroyed('',...) only) = engine behaviour.
//! GUESSED: all timings / rates / angles / charred colour (retail wreck physics + burnt shader state not decoded).
//! QA: STILWATER_WRECK80_LOG=1 per-wreck log every 1 s.
use glam::{Mat4, Vec3};
use std::cell::RefCell;
use std::collections::HashMap;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WRECK80").map_or(true, |v| v.trim() != "0")) // crew81 s81: default ON (user path 10162/10163, =0 old)
}
fn log_on() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| std::env::var("STILWATER_WRECK80_LOG").is_ok_and(|v| v.trim() == "1")) }

const SEA: f32 = crate::sr2_gun79::SEA_Y79;
/// GUESSED: wreck lifetime caps
const BOAT_LIFE: f32 = 30.0;
const HELI_LIFE: f32 = 40.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase { Burn, Fall, Sink }

struct Wreck {
    heli: bool,
    phase: Phase,
    age: f32,
    sink_t: f32,
    vel: Vec3,
    yaw_rate: f32,
    pitch: f32,
    roll: f32,
    pitch_to: f32,
    roll_to: f32,
    y0: f32,
    log_t: f32,
}

#[derive(Default)]
struct Part { pos: Vec3, vel: Vec3, age: f32, life: f32, s0: f32, s1: f32, col: [f32; 4], add: bool }

#[derive(Default)]
struct St {
    wrecks: HashMap<String, Wreck>,
    /// last game pos + time of every shown boat / heli (velocity at the moment of death)
    last: HashMap<String, (Vec3, f32)>,
    vel: HashMap<String, Vec3>,
    parts: Vec<Part>,
    acc: HashMap<String, (f32, f32)>,
    t: f32,
    t0: Option<std::time::Instant>,
    rng: u32,
}
thread_local! { static ST: RefCell<St> = RefCell::new(St { rng: 0x9e37_79b9, ..Default::default() }); }
fn with<R>(f: impl FnOnce(&mut St) -> R) -> R { ST.with(|s| f(&mut s.borrow_mut())) }
impl St {
    fn rnd(&mut self) -> f32 { let mut r = self.rng; r ^= r << 13; r ^= r >> 17; r ^= r << 5; self.rng = r; (r % 10_000) as f32 / 10_000.0 }
    fn sgn(&mut self) -> f32 { if self.rnd() < 0.5 { -1.0 } else { 1.0 } }
}

fn class(kind: &str) -> Option<bool> {
    let k = kind.to_ascii_lowercase();
    if k.contains("heli") { Some(true) } else if k.contains("boat") { Some(false) } else { None }
}

/// gun79 destroyed79 (// wreck80): vehicle `n` was just destroyed by gunfire -> becomes a wreck (stops its path).
pub(crate) fn start(n: &str, v: &mut crate::sr2_mission::Veh) {
    if !on() { return; }
    let Some(heli) = class(&v.kind) else { return };
    v.moving = false;
    v.path.clear();
    v.mov79 = Vec3::ZERO;
    with(|s| {
        let vel = s.vel.get(n).copied().unwrap_or(Vec3::ZERO);
        let vel = if vel.length() > 40.0 { vel.normalize() * 40.0 } else { vel };
        let sg = s.sgn();
        let w = Wreck {
            heli, phase: if heli { Phase::Fall } else { Phase::Burn }, age: 0.0, sink_t: 0.0, vel,
            yaw_rate: if heli { 0.6 * sg } else { (0.15 + 0.2 * s.rnd()) * sg },
            pitch: 0.0, roll: 0.0,
            // GUESSED: boats settle stern-first (bow up) with a list; helis nose down
            pitch_to: if heli { 0.30 } else { -0.20 - 0.1 * s.rnd() },
            roll_to: (0.12 + 0.15 * s.rnd()) * s.sgn(),
            y0: v.pos.y, log_t: 0.0,
        };
        log::info!("wreck80: {n} ({}) WRECK start pos {:.1} vel {:.1} heli {heli}", v.kind, v.pos, w.vel);
        s.wrecks.insert(n.to_string(), w);
    });
}

/// flow62 push: is this destroyed vehicle still a live wreck (drawn)?
pub(crate) fn drawn(n: &str) -> bool { on() && with(|s| s.wrecks.contains_key(n)) }

/// flow62 push: charred paint for a wreck (sr-render char encoding: paint[0] = 3 + char amount, paint[1..] = grey).
pub(crate) fn paint80(n: &str, paint: [f32; 3]) -> [f32; 3] {
    if !on() { return paint; }
    with(|s| s.wrecks.get(n).map(|w| { let c = (w.age / 0.8).clamp(0.0, 0.999); [3.0 + c, 0.10, 0.10] }).unwrap_or(paint))
}

/// gun79 destroyed79 (// wreck80): per frame: remember velocities of live boats / helis, step every wreck
/// (drift / sink / fall / spin), emit fire + smoke, remove finished wrecks (shown = false).
pub(crate) fn frame(io: &std::rc::Rc<std::cell::RefCell<crate::sr2_mission::Io>>) {
    if !on() { return; }
    let mut s_io = io.borrow_mut();
    let player = s_io.player;
    let mut booms: Vec<Vec3> = Vec::new();
    let mut burns: Vec<(Vec3, f32, bool)> = Vec::new();
    with(|s| {
        let now = { let t0 = *s.t0.get_or_insert_with(std::time::Instant::now); t0.elapsed().as_secs_f32() };
        let dt = (now - s.t).clamp(0.0, 0.1);
        s.t = now;
        for (n, v) in s_io.vehicles.iter() {
            if !v.shown || v.destroyed || class(&v.kind).is_none() { continue; }
            if let Some((p, t)) = s.last.get(n).copied() && now - t > 0.02 {
                let nv = (v.pos - p) / (now - t);
                let e = s.vel.entry(n.clone()).or_insert(nv);
                if nv.length() < 80.0 { *e = e.lerp(nv, 0.4); }
                s.last.insert(n.clone(), (v.pos, now));
            } else if !s.last.contains_key(n) { s.last.insert(n.clone(), (v.pos, now)); }
        }
        if dt <= 0.0 { return; }
        let names: Vec<String> = s.wrecks.keys().cloned().collect();
        let mut done: Vec<String> = Vec::new();
        for n in names {
            let Some(v) = s_io.vehicles.get_mut(&n) else { done.push(n); continue };
            if !v.shown { done.push(n); continue; }
            let mut w = s.wrecks.remove(&n).unwrap();
            w.age += dt;
            let k = |tau: f32| 1.0 - (-dt / tau).exp();
            if w.phase != Phase::Fall {
                {
                    // drift: no engine; water drag (GUESSED tau 3 s), slow turn decays
                    w.vel.x -= w.vel.x * k(3.0);
                    w.vel.z -= w.vel.z * k(3.0);
                    w.vel.y = 0.0;
                    w.yaw_rate -= w.yaw_rate * k(8.0);
                    // GUESSED: burns on the surface 6 s (helis: 2 s after the crash), then settles
                    let burn_for = if w.heli { 2.0 } else { 6.0 };
                    if w.phase == Phase::Burn && w.age > burn_for { w.phase = Phase::Sink; w.sink_t = 0.0; }
                    if w.phase == Phase::Sink {
                        w.sink_t += dt;
                        // GUESSED: 0.05 -> 0.5 m/s sink speed, list + stern-first pitch grows
                        let sp = (0.05 + 0.06 * w.sink_t).min(0.5);
                        v.pos.y -= sp * dt;
                        w.pitch += (w.pitch_to - w.pitch) * k(4.0);
                        w.roll += (w.roll_to - w.roll) * k(4.0);
                    } else {
                        // burning on the surface: settle a bit lower + small list
                        v.pos.y += ((w.y0.min(SEA) - 0.35) - v.pos.y) * k(2.0);
                        w.roll += (w.roll_to * 0.4 - w.roll) * k(1.5);
                        w.pitch += (w.pitch_to * 0.3 - w.pitch) * k(1.5);
                    }
                }
            } else {
                {
                    // heli falling: gravity with some residual rotor lift (GUESSED 0.55 g), spin up to 2.6 rad/s, nose down + wobble
                    w.vel.y -= 9.8 * 0.55 * dt;
                    w.vel.x -= w.vel.x * k(6.0);
                    w.vel.z -= w.vel.z * k(6.0);
                    w.yaw_rate += (2.6 * w.yaw_rate.signum() - w.yaw_rate) * k(2.0);
                    w.pitch += (w.pitch_to - w.pitch) * k(1.5);
                    w.roll = 0.25 * (w.age * 2.3).sin();
                    if v.pos.y + w.vel.y * dt <= SEA + 0.2 {
                        // crash into the sea: second explosion + spray, then sink
                        v.pos.y = SEA + 0.2;
                        booms.push(Vec3::new(-v.pos.x, SEA + 0.8, v.pos.z));
                        w.vel = Vec3::new(w.vel.x * 0.3, 0.0, w.vel.z * 0.3);
                        w.yaw_rate *= 0.2;
                        w.phase = Phase::Burn;
                        w.age = w.age.max(0.8);
                        w.y0 = SEA;
                        w.pitch_to = 0.35; w.roll_to = 0.4 * if w.roll < 0.0 { -1.0 } else { 1.0 };
                        log::info!("wreck80: {n} heli CRASHED into the sea at {:.1}", v.pos);
                    }
                }
            }
            v.pos += Vec3::new(w.vel.x, w.vel.y, w.vel.z) * dt;
            v.yaw += w.yaw_rate * dt;
            // xform62 applies mov79 (heave, pitch, roll) for destroyed vehicles (// wreck80)
            v.mov79 = Vec3::new(0.0, w.pitch, w.roll);
            // fire / smoke: while the deck is above water (GUESSED deck 1 m above the hull origin)
            let under = v.pos.y + 1.0 < SEA;
            let i = if under { 0.0 } else if w.phase == Phase::Sink { (1.0 - w.sink_t / 14.0).clamp(0.2, 1.0) } else { 1.0 };
            let xf = crate::sr2_flow62::xform62(v);
            if i > 0.0 { burns.push((xf.transform_point3(Vec3::Y * if w.heli { 1.2 } else { 0.9 }), i, true)); }
            else if v.pos.y + 3.0 > SEA { burns.push((Vec3::new(-v.pos.x, SEA + 0.2, v.pos.z), 0.3, false)); }
            w.log_t += dt;
            if log_on() && w.log_t >= 1.0 { w.log_t = 0.0; log::info!("wreck80: {n} {:?} age {:.1} pos {:.1} yaw {:.2} pitch {:.2} roll {:.2} vel {:.1} fire {i:.2}", w.phase, w.age, v.pos, v.yaw, w.pitch, w.roll, w.vel); }
            let far = (v.pos - player).length() > 400.0;
            let gone = v.pos.y < SEA - 6.0 || w.age > if w.heli { HELI_LIFE } else { BOAT_LIFE } || far;
            if gone {
                v.shown = false;
                log::info!("wreck80: {n} REMOVED age {:.1} y {:.1} (under {} far {far})", w.age, v.pos.y, v.pos.y < SEA - 6.0);
                done.push(n.clone());
            } else { s.wrecks.insert(n, w); }
        }
        for n in done { s.wrecks.remove(&n); s.acc.remove(&n); }
        // own fire / smoke (when smoke80 is off)
        let own = !crate::sr2_smoke80::on();
        for (j, (p, i, fire)) in burns.iter().enumerate() {
            if !own { crate::sr2_smoke80::burn80([p.x, p.y, p.z], *i, *fire); continue; }
            let key = format!("{j}");
            let mut a = s.acc.get(&key).copied().unwrap_or((0.0, 0.0));
            a.0 += dt * if *fire { 28.0 * i } else { 0.0 };
            a.1 += dt * 9.0 * i.max(0.3);
            while a.0 >= 1.0 { a.0 -= 1.0; let r = Vec3::new(s.rnd() - 0.5, s.rnd() * 0.3, s.rnd() - 0.5) * 1.6; let up = 1.5 + s.rnd() * 2.0; let life = 0.45 + s.rnd() * 0.4; let s0 = 0.9 + s.rnd() * 0.5; if s.parts.len() < 1200 { s.parts.push(Part { pos: *p + r, vel: Vec3::Y * up, age: 0.0, life, s0, s1: 0.3, col: [5.0, 1.9, 0.45, 0.9], add: true }); } }
            while a.1 >= 1.0 { a.1 -= 1.0; let r = Vec3::new(s.rnd() - 0.5, 0.0, s.rnd() - 0.5) * 1.2; let up = 2.5 + s.rnd() * 1.5; let life = 4.0 + s.rnd() * 2.5; let c = if *fire { 0.05 } else { 0.35 }; if s.parts.len() < 1200 { s.parts.push(Part { pos: *p + r + Vec3::Y * 0.8, vel: Vec3::Y * up + Vec3::new(0.6, 0.0, 0.3), age: 0.0, life, s0: 1.0, s1: 5.5, col: [c, c * 0.95, c * 0.9, 0.75], add: false }); } }
            s.acc.insert(key, a);
        }
        for p in s.parts.iter_mut() { p.age += dt; p.pos += p.vel * dt; p.vel *= 1.0 - (0.6 * dt).min(0.5); }
        s.parts.retain(|p| p.age < p.life);
    });
    drop(s_io);
    for b in booms { crate::sr2_gun79::explode79(b, true); }
}

/// sr2_marker66 particle pass (// wreck80): own fire / smoke cards.
pub(crate) fn cards80w() -> Vec<sr_render::ParticleCard> {
    if !on() { return Vec::new(); }
    with(|s| s.parts.iter().map(|p| {
        let k = (p.age / p.life.max(1e-3)).clamp(0.0, 1.0);
        let mut col = p.col;
        col[3] *= if p.add { 1.0 - k } else { (k * 8.0).min(1.0) * (1.0 - k) * (1.0 - k) };
        sr_render::ParticleCard { pos: p.pos, axis: Vec3::ZERO, size: p.s0 + (p.s1 - p.s0) * k, rotation: p.age * 0.7 + p.life * 3.0, colour: col, additive: p.add, soft: true, lit: !p.add, uv: [0., 0., 1., 1.], ..Default::default() }
    }).collect())
}

/// unused helper kept for callers that want the full wreck pose
#[allow(dead_code)]
pub(crate) fn pose80(v: &crate::sr2_mission::Veh) -> Mat4 { crate::sr2_flow62::xform62(v) }

#[cfg(test)]
mod tests {
    /// retail explosion records of the tss01 wrecks: cargo test wreck80_dump -- --ignored --nocapture
    #[test]
    #[ignore]
    fn wreck80_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("wreck80 no install"); return };
        match inst.xtbl("explosions.xtbl") {
            Ok(x) => for r in x.records() {
                let n = r.str("Name").unwrap_or("").to_string();
                let l = n.to_ascii_lowercase();
                if ["exp boat", "plane", "car", "vehicle", "heli", "boat"].iter().any(|k| l.contains(k)) {
                    let mut kv = Vec::new(); r.walk(&mut |e, _| { if !e.text.trim().is_empty() { kv.push(format!("{}={}", e.name, e.text.trim())); } });
                    println!("wreck80x {n}: {kv:?}");
                }
            },
            Err(e) => println!("wreck80x explosions.xtbl: {e:#}"),
        }
        if let Ok(x) = inst.xtbl("effects.xtbl") {
            for r in x.records() {
                let n = r.str("Name").unwrap_or("").to_string(); let l = n.to_ascii_lowercase();
                if ["burn", "wreck", "destroy", "dth", "exp_boat", "exp boat", "plane", "veh_fire", "car_fire", "cardamage", "debris", "sink"].iter().any(|k| l.contains(k)) {
                    let mut kv = Vec::new(); r.walk(&mut |e, _| { if !e.text.trim().is_empty() { kv.push(format!("{}={}", e.name, e.text.trim())); } });
                    println!("wreck80e {n}: {kv:?}");
                }
            }
        }
        for t in ["vehicles.xtbl", "vehicle_damage.xtbl", "misc_tables.xtbl", "game_info.xtbl"] {
            match inst.xtbl(t) { Ok(x) => { println!("wreck80t {t} {} records", x.records().len()); for r in x.records().iter().take(400) { let mut kv = Vec::new(); r.walk(&mut |e, _| { let l = e.name.to_ascii_lowercase(); if !e.text.trim().is_empty() && ["destr", "burn", "wreck", "sink", "fire", "explo", "char", "dead", "despawn", "fade"].iter().any(|k| l.contains(k)) { kv.push(format!("{}={}", e.name, e.text.trim())); } }); if !kv.is_empty() { println!("wreck80t {t} {} {kv:?}", r.str("Name").unwrap_or("?")); } } } Err(e) => println!("wreck80t {t}: {e:#}") }
        }
    }
}
