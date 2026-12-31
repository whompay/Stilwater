// SPDX-License-Identifier: Apache-2.0
//! stuck93: the player never ends up inside colliders / softlocked (user s93: "if I punch then I move a little bit and I can
//! move into stuff that have colliders, which locks my movement").
//! CAUSE: sr2_map added the melee ROOT73 player root motion (+ melee92 SEP92 push-out) straight to walker.position - no shape
//! sweep; root73's own wall check is one knee ray that ignores soft props, cars and traffic boxes. Inside a collider the rapier
//! character controller rejects every move (it starts each sweep in penetration) = softlock.
//! FIX (STILWATER_STUCK93, default ON, =0 old):
//!  1. root motion / SEP92 push go through the controller sweep (Character::sweep93) like walking.
//!  2. after every walk frame: depenetrate (Character::overlap93: shortest horizontal exit out of walls / props / cars / traffic
//!     boxes; floor / ceiling contacts ignored) - also fixes car exits / teleports that land in geometry.
//!  3. still overlapping for STUCK93_REVERT s: back to the last spot where the body overlapped nothing (if within 4 m).
//! QA: STILWATER_STUCK93_QA="t:wall[=depth],t:car[=depth],t:tp=x;y;z" (clock = s of walk frames) = put the player `depth` m
//! (default 0.2) INSIDE the first collider ahead (wall = statics + props, car = anything incl. cars / traffic boxes), or warp.
//! STILWATER_STUCK93_LOG=1 = pos / overlap every 0.25 s.
use glam::Vec3;
use sr_physics::{Character, PhysicsWorld};
use std::cell::RefCell;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STUCK93").map_or(true, |v| v.trim() != "0"))
}
fn log_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STUCK93_LOG").is_ok_and(|v| v.trim() == "1"))
}
fn env_f(k: &str, d: f32) -> f32 { std::env::var(k).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d) }

/// GUESSED: body test capsule 1 cm thinner than the walker (controller skin 2 cm), from 0.55 m (above step height 0.45).
const SHRINK93: f32 = 0.01;
const LIFT93: f32 = 0.55;

#[derive(Default)]
struct St {
    safe: Option<Vec3>,
    last: Option<Vec3>,
    stuck_t: f32,
    qa_t: f32,
    qa_done: Vec<usize>,
    log_t: f32,
    note_t: f32,
    pushes: u32,
    reverts: u32,
    root_blocked: f32,
    yaw: Option<f32>,
    search_cd: f32,
}
thread_local! { static ST: RefCell<St> = RefCell::new(St::default()); }

/// stuck93 hook (sr2_map walk branch, after walker.update): `r73` = melee root motion + SEP92 push this frame (taken from
/// sr2_combat), `free` = walking (not riding a car / seat), `fwd` = player facing direction (QA).
pub(crate) fn after93(w: &mut Character, ph: &PhysicsWorld, r73: Vec3, free: bool, fwd: Vec3, dt: f32) {
    ST.with(|s| {
        let s = &mut *s.borrow_mut();
        if !free {
            s.last = None;
            s.safe = None;
            s.stuck_t = 0.;
            return;
        }
        s.qa_t += dt;
        qa93(s, w, ph, fwd, dt);
        // 1. root motion through the sweep
        if r73.length_squared() > 1e-10 {
            let got = w.sweep93(ph, r73, dt);
            let lost = (Vec3::new(r73.x, 0., r73.z) - got).length();
            s.root_blocked += lost;
            if lost > 0.005 && log_on() { log::info!("stuck93: root motion {:.3} m blocked {:.3} m at {:.2} {:.2} {:.2}", r73.length(), lost, w.position.x, w.position.y, w.position.z); }
        }
        // a big jump since last frame = teleport (car exit, store, QA): the old safe spot is not near any more
        if s.last.is_some_and(|l| (l - w.position).length() > 3.0) { s.safe = None; s.stuck_t = 0.; }
        // 2. depenetrate
        match w.overlap93(ph, SHRINK93, LIFT93) {
            None => { s.safe = Some(w.position); s.stuck_t = 0.; }
            Some((fix0, depth, n)) => {
                let from = w.position;
                let mut how = "shortest exit";
                // a) came from a free spot close by: replay the horizontal move from there through the sweep (the move that put
                //    us inside was not swept, or something moved into us) - never ends on the far side of a thin wall
                let mut done = false;
                if let Some(sf) = s.safe.filter(|p| Vec3::new(p.x - from.x, 0., p.z - from.z).length() < 2.0) {
                    w.position = Vec3::new(sf.x, from.y, sf.z);
                    w.sweep93(ph, from - sf, dt);
                    if w.overlap93(ph, SHRINK93, LIFT93).is_none() { done = true; how = "swept from last free spot"; } else { w.position = from; }
                }
                // b) horizontal exit search: 16 directions, nearest spot (5 cm steps up to 1.5 m) where the body overlaps nothing.
                //    Prefer the last free spot's side (something moved into us: door leaf, car) or, without one (teleport / car
                //    exit), the side with more open space (a collision soup is a thin shell: the shortest way out of a wall can be
                //    INTO the building; the contact push alone also stalls deep inside a car shape, 12021: 0.39 m, 1 mm a frame).
                if !done && s.search_cd > 0. { w.position = from + fix0; how = "contact push (exit search cooling down)"; done = true; }
                if !done {
                    let sf = s.safe.filter(|p| (*p - from).length() < 2.0);
                    let mut best: Option<(f32, Vec3)> = None;
                    for k in 0..16 {
                        let a = k as f32 * std::f32::consts::TAU / 16.;
                        let d = Vec3::new(a.sin(), 0., a.cos());
                        let Some(t) = (1..=30).map(|i| i as f32 * 0.05).find(|t| w.overlap93_at(ph, from + d * *t, SHRINK93, LIFT93).is_none()) else { continue };
                        let p = from + d * t;
                        let score = match sf { Some(q) => t + if d.dot(q - from) < 0. { 0.6 } else { 0. }, None => t - open93(ph, p) / 96. * 0.6 };
                        if best.is_none_or(|(b, _)| score < b) { best = Some((score, p)); }
                    }
                    match best {
                        Some((_, p)) => { w.position = p; how = if sf.is_some() { "exit search (free spot side)" } else { "exit search (open side)" }; }
                        None => { w.position = from + fix0; how = "contact push (no free spot within 1.5 m)"; s.search_cd = 0.5; /* perf: up to 480 queries, not every frame */ }
                    }
                }
                let fix = w.position - from;
                let h = Vec3::new(w.velocity.x, 0., w.velocity.z);
                if fix.length() > 1e-4 && h.dot(fix) < 0. { // stop pushing back in
                    let nf = fix.normalize();
                    let v = h - nf * h.dot(nf);
                    w.velocity = Vec3::new(v.x, w.velocity.y, v.z);
                }
                s.pushes += 1;
                let still = w.overlap93(ph, SHRINK93, LIFT93);
                if still.is_some() { s.stuck_t += dt; } else { s.stuck_t = 0.; s.safe = Some(w.position); }
                if log_on() || s.note_t <= 0. {
                    log::info!("stuck93: inside {n} collider(s) depth {depth:.3} m at {:.2} {:.2} {:.2} -> {how}: moved {:.3} m ({:.2} {:.2}){} [pushes {} reverts {}]",
                        from.x, from.y, from.z, fix.length(), fix.x, fix.z, if still.is_some() { " STILL OVERLAPPING" } else { "" }, s.pushes, s.reverts);
                    s.note_t = 1.0;
                }
                // 3. fallback: still stuck -> last free spot
                if s.stuck_t > env_f("STILWATER_STUCK93_REVERT", 0.3) {
                    s.stuck_t = 0.;
                    if let Some(p) = s.safe.filter(|p| (*p - w.position).length() < 4.0) {
                        log::info!("stuck93: still inside geometry -> back to last free spot {:.2} {:.2} {:.2} ({:.2} m)", p.x, p.y, p.z, (p - w.position).length());
                        w.position = p;
                        w.velocity = Vec3::ZERO;
                        s.reverts += 1;
                    } else {
                        log::info!("stuck93: still inside geometry at {:.2} {:.2} {:.2}, no free spot within 4 m", w.position.x, w.position.y, w.position.z);
                    }
                }
            }
        }
        s.note_t -= dt;
        s.search_cd -= dt;
        if log_on() {
            s.log_t -= dt;
            if s.log_t <= 0. {
                s.log_t = 0.25;
                let ov = w.overlap93(ph, SHRINK93, LIFT93);
                let moved = s.last.map_or(0., |l| (w.position - l).length());
                log::info!("stuck93 log: t {:.2} feet {:.2} {:.2} {:.2} vel {:.2} grounded {} moved {:.3} overlap {} root_blocked_total {:.2}",
                    s.qa_t, w.position.x, w.position.y, w.position.z, Vec3::new(w.velocity.x, 0., w.velocity.z).length(), w.grounded, moved,
                    ov.map_or("none".to_string(), |(_, d, n)| format!("{d:.3} m x{n}")), s.root_blocked);
            }
        }
        s.last = Some(w.position);
    });
}

/// stuck93 QA: camera yaw (deg) toward the collider the last QA command used (once).
pub(crate) fn take_yaw93() -> Option<f32> { ST.with(|s| s.borrow_mut().yaw.take()) }

/// stuck93 =0 path with the QA warps (A/B: same test, old resolve).
pub(crate) fn qa_old93(w: &mut Character, ph: &PhysicsWorld, free: bool, fwd: Vec3, dt: f32) {
    ST.with(|s| {
        let s = &mut *s.borrow_mut();
        if !free { return; }
        s.qa_t += dt;
        qa93(s, w, ph, fwd, dt);
        if log_on() {
            s.log_t -= dt;
            if s.log_t <= 0. {
                s.log_t = 0.25;
                let ov = w.overlap93(ph, SHRINK93, LIFT93);
                let moved = s.last.map_or(0., |l| (w.position - l).length());
                log::info!("stuck93 log(OLD): t {:.2} feet {:.2} {:.2} {:.2} vel {:.2} grounded {} moved {:.3} overlap {}",
                    s.qa_t, w.position.x, w.position.y, w.position.z, Vec3::new(w.velocity.x, 0., w.velocity.z).length(), w.grounded, moved,
                    ov.map_or("none".to_string(), |(_, d, n)| format!("{d:.3} m x{n}")));
            }
        }
        s.last = Some(w.position);
    });
}

/// stuck93: open space around a spot = summed free length of 16 horizontal rays at chest height (max 6 m each).
fn open93(ph: &PhysicsWorld, feet: Vec3) -> f32 {
    let o = feet + Vec3::Y * 1.2;
    (0..16).map(|k| { let a = k as f32 * std::f32::consts::TAU / 16.; let d = Vec3::new(a.sin(), 0., a.cos()); ph.raycast(o, d, 6.0).map_or(6.0, |h| h.distance) }).sum()
}

fn qa93(s: &mut St, w: &mut Character, ph: &PhysicsWorld, fwd: Vec3, dt: f32) {
    let Ok(spec) = std::env::var("STILWATER_STUCK93_QA") else { return };
    for (i, item) in spec.split(',').enumerate() {
        let Some((at, what)) = item.trim().split_once(':') else { continue };
        let Ok(at) = at.trim().parse::<f32>() else { continue };
        if s.qa_done.contains(&i) || s.qa_t < at || s.qa_t - dt >= at + 1.0 { continue; }
        s.qa_done.push(i);
        let what = what.trim();
        if let Some(v) = what.strip_prefix("tp=") {
            let f: Vec<f32> = v.split(';').filter_map(|x| x.trim().parse().ok()).collect();
            if f.len() >= 3 { w.teleport(Vec3::new(f[0], f[1], f[2])); log::info!("stuck93 QA: {:.1} s warp to {v}", s.qa_t); }
            continue;
        }
        let (kind, depth) = what.split_once('=').map_or((what, 0.2), |(k, d)| (k, d.parse().unwrap_or(0.2)));
        // shovewall / shovecar = like wall / car but a raw unswept shove from where the player stands (the old ROOT73 bug path):
        // the last free spot is kept
        let shove = kind.starts_with("shove");
        let kind = kind.trim_start_matches("shove");
        let o = w.position + Vec3::Y * 1.0;
        // ahead = along the facing; wall = nearest static (world / props) of 32 directions; car = nearest NON-static hit
        // (cars, traffic boxes, soft props) of 32 directions
        let mut best: Option<(Vec3, sr_physics::RayHit)> = None;
        let dirs: Vec<Vec3> = if kind == "ahead" { vec![Vec3::new(fwd.x, 0., fwd.z).normalize_or_zero()] } else { (0..32).map(|k| { let a = k as f32 * std::f32::consts::TAU / 32.; Vec3::new(a.sin(), 0., a.cos()) }).collect() };
        for d in dirs {
            if d == Vec3::ZERO { continue; }
            let hs = ph.raycast_static(o, d, 8.0);
            let h = if kind == "car" { match (ph.raycast(o, d, 8.0), hs) { (Some(a), Some(b)) if a.distance < b.distance - 0.05 => Some(a), (Some(a), None) => Some(a), _ => None } } else { hs };
            if let Some(h) = h && best.as_ref().is_none_or(|(_, b)| h.distance < b.distance) { best = Some((d, h)); }
        }
        match best {
            Some((d, h)) => {
                let c = h.point + d * depth;
                let feet = Vec3::new(c.x, w.position.y, c.z);
                log::info!("stuck93 QA: {:.1} s {}{kind}: hit {:.2} m away at {:.2} {:.2} {:.2} n {:.2} {:.2} {:.2} -> player put {depth} m {} at {:.2} {:.2} {:.2}, camera toward it",
                    s.qa_t, if shove { "shove " } else { "" }, h.distance, h.point.x, h.point.y, h.point.z, h.normal.x, h.normal.y, h.normal.z, if depth > 0. { "INSIDE" } else { "before the surface" }, feet.x, feet.y, feet.z);
                w.position = feet;
                w.velocity = Vec3::ZERO;
                if !shove { s.safe = None; }
                s.last = Some(feet);
                s.yaw = Some((-d.x).atan2(-d.z).to_degrees().rem_euclid(360.0));
            }
            None => log::info!("stuck93 QA: {:.1} s {kind}: nothing within 8 m", s.qa_t),
        }
    }
}
