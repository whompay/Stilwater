// SPDX-License-Identifier: Apache-2.0
//! follow92 (session 92): party members (tss01 Carlos) follow the player ON FOOT like a retail SR2 homie.
//! New file, owner follow92. STILWATER_FOLLOW92=0 = old sr2_combat Order::Follow (walk 1.6 m/s, run 4.5 m/s at > 6 m, stop at 2.5 m).
//!
//! WHY (user s92 'Carlos ... he's horrible at following the player'; user log 01:02Z): the old follow walked to the player's feet at
//! 1.6 / 4.5 m/s only (player runs ~5-6 m/s, sprints ~9.6 m/s = he can never keep up), stopped/started at one 2.5 m edge, and planned
//! around the prison stairs with the 3 ms nav71 A* (y 32 -> 28 m: 'no path' / 'unreachable hold 2.5 s' loop -> stuck 20-54 m behind
//! for 35 s, then the car give-up warp).
//! Now (all numbers GUESSED unless marked; retail follower code is in the exe, no follower distances in gameplay_constants / tss01.lua):
//! - formation slot 2.0 m behind and 1.0 m to one side of the moving player (sticky side); stops 2.8 m from a standing player,
//!   restarts past 4.2 m (hysteresis = no stop/start flicker), turns to face the player when > 57 deg off (idle).
//! - speed = player speed + catch-up (1.1/s x distance behind the slot), in 3 gaits with hysteresis whose ranges sit inside the
//!   retail gml1_bs_walk / run / sprint clips (root speeds 1.10 / 4.72 / 9.94 m/s VERIFIED log), so the speed-matched clip never
//!   flips between walk/run/sprint every frame; accel 7 / decel 9 m/s2 (no 0 -> 4.5 m/s in one frame).
//! - path: straight to the slot when the line to the player is clear (nav71 steering for walls); otherwise he follows the player's
//!   own footprints (trail every 0.5 m, 120 m) - stairs, doors, corners the player walked are walkable for him too.
//! - catch-up warp: > 35 m for 2 s, or stuck 6 s while > 8 m behind -> placed on the player's trail 6-25 m behind the player at a
//!   point the camera can not see (cone + wall ray), only while his own position is not visible either.
//! - steps out of the player's way when he stands in front of a moving player.
//! QA: STILWATER_FOLLOW92_QA_CAM=side|top|front (camera on player + follower), log 'follow92:' every 0.25 s (STILWATER_FOLLOW92_LOG=0 off).

use glam::Vec3;
use std::cell::RefCell;
use std::collections::HashMap;

pub(crate) fn on92() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FOLLOW92").map_or(true, |v| v.trim() != "0"))
}
fn log_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FOLLOW92_LOG").map_or(true, |v| v.trim() != "0"))
}

/// gait speed ranges (m/s) inside the retail clips: walk 1.10, run 4.72, sprint 9.94 root speed (sr2 anim rate clamp 0.3..2.0;
/// sr2_pose state_for_speed: walk < 2.91, run < 6.14, sprint above).
const GAIT92: [(f32, f32); 3] = [(0.7, 2.2), (3.4, 5.9), (6.8, 10.3)];
const BACK92: f32 = 2.0;
const SIDE92: f32 = 1.0;
const STOP_R92: f32 = 2.8;
const GO_R92: f32 = 4.2;
const ACC92: f32 = 7.0;
const DEC92: f32 = 9.0;
const CATCH92: f32 = 1.1;
const TRAIL_STEP92: f32 = 0.5;
const TRAIL_MAX92: usize = 240;
const WARP_D92: f32 = 35.0;
const WARP_T92: f32 = 2.0;
const STUCK_T92: f32 = 6.0;

pub(crate) struct Out92 { pub want: Option<(Vec3, f32)>, pub face: Option<Vec3>, pub raw: bool, pub tp: Option<Vec3> }

#[derive(Default)]
struct F92 { spd: f32, gait: usize, moving: bool, side: f32, mode: u8, ti: usize, aim: usize, chk_t: f32, clear: bool, aim_ok: bool, far_t: f32, stuck_t: f32, log_t: f32, turn: bool, warp_cd: f32, warps: u32 }

#[derive(Default)]
struct G92 {
    trail: Vec<Vec3>,
    pv: Vec3,
    pfwd: Vec3,
    last: Option<Vec3>,
    cam: Option<(Vec3, Vec3, f32)>,
    saved: Option<(Vec3, f32, f32, f32, f32)>,
    who: Option<(Vec3, f32)>,
    eye: Option<Vec3>,
    t: f32,
    f: HashMap<String, F92>,
}
thread_local! { static G: RefCell<G92> = RefCell::new(G92::default()); }

fn flat(v: Vec3) -> Vec3 { Vec3::new(v.x, 0., v.z) }
fn wrap(a: f32) -> f32 { (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI }
fn clear(phys: Option<&sr_physics::PhysicsWorld>, a: Vec3, b: Vec3) -> bool { phys.is_none_or(|p| crate::sr2_nav65::walk_clear72(p, a, b)) }

/// follow92 (sr2_map, every frame after the cameras): record the real camera (catch-up warp out of view), the player's footprints
/// + velocity, then the QA camera override (restored by cam_restore92 before the next walk input).
pub(crate) fn cam92(cam: &mut sr_render::FlyCamera, feet: Vec3, walk: bool, phys: Option<&sr_physics::PhysicsWorld>, dt: f32) {
    if !crate::sr2_combat::enabled() { return; }
    G.with(|g| {
        let mut g = g.borrow_mut();
        g.t += dt;
        g.cam = Some((cam.pos, cam.forward(), cam.fov_y_deg));
        // player velocity (smoothed 0.12 s) + footprints
        if let Some(l) = g.last && dt > 1e-4 {
            let v = flat(feet - l) / dt;
            if v.length() > 16. { g.trail.clear(); for f in g.f.values_mut() { f.ti = 0; f.aim = 0; f.mode = 0; } } // teleport / car
            else { g.pv = g.pv.lerp(v, 1. - (-8. * dt).exp()); }
        }
        g.last = Some(feet);
        if g.pv.length() > 0.5 { g.pfwd = flat(g.pv).normalize_or_zero(); }
        if walk {
            let push = g.trail.last().is_none_or(|l| flat(feet - *l).length() >= TRAIL_STEP92 || (feet.y - l.y).abs() > 0.3);
            if push { g.trail.push(feet); }
            if g.trail.len() > TRAIL_MAX92 {
                let k = 40;
                g.trail.drain(0..k);
                for f in g.f.values_mut() { f.ti = f.ti.saturating_sub(k); f.aim = f.aim.saturating_sub(k); }
            }
        } else if !g.trail.is_empty() { g.trail.clear(); for f in g.f.values_mut() { f.mode = 0; } }
        // QA camera: STILWATER_FOLLOW92_QA_CAM=side|top
        static QC: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let qc = QC.get_or_init(|| std::env::var("STILWATER_FOLLOW92_QA_CAM").unwrap_or_default().trim().to_ascii_lowercase());
        if qc.is_empty() || !walk { return; }
        let Some((c, ct)) = g.who else { return };
        if g.t - ct > 1.0 { return; }
        let mid = (feet + c) * 0.5;
        let sep = flat(c - feet).length();
        let dir = if sep > 0.5 { flat(c - feet) / sep } else if g.pfwd.length() > 0.5 { -g.pfwd } else { Vec3::Z };
        let mut perp = Vec3::new(-dir.z, 0., dir.x);
        if let Some(e) = g.eye && flat(e - mid).dot(perp) < 0. { perp = -perp; } // stay on the side the camera is on
        let look = mid + Vec3::Y * 0.9;
        let want = if qc == "top" { mid + Vec3::Y * (7. + 0.6 * sep) - g.pfwd * 3. } else if qc == "front" { let fw = if g.pfwd.length() > 0.5 { g.pfwd } else { -dir }; feet + fw * 4.5 + perp * 1.2 + Vec3::Y * (2.0 + 0.1 * sep) } else { mid + perp * (5. + 0.7 * sep) + Vec3::Y * (2.2 + 0.12 * sep) };
        let mut eye = match g.eye { Some(e) if e.distance(want) < 25. => e.lerp(want, 1. - (-4. * dt).exp()), _ => want };
        if let Some(p) = phys { let d = eye - look; if let Some(h) = p.raycast_static(look, d, d.length()) { eye = look + d.normalize_or_zero() * (h.distance - 0.3).max(0.5); } }
        g.eye = Some(eye);
        let (sp, sy, spi) = (cam.pos, cam.yaw_deg, cam.pitch_deg);
        cam.pos = eye;
        cam.look_at(look);
        g.saved = Some((sp, sy, spi, cam.yaw_deg, cam.pitch_deg));
    });
}

/// follow92 (sr2_map, before the walk input): put back the follow camera under the QA camera.
pub(crate) fn cam_restore92(cam: &mut sr_render::FlyCamera) {
    // only what nobody changed since the override (QA goto / mouse set the yaw before the walk input)
    G.with(|g| if let Some((p, y, pi, my, mp)) = g.borrow_mut().saved.take() { cam.pos = p; if (cam.yaw_deg - my).abs() < 1e-3 { cam.yaw_deg = y; } if (cam.pitch_deg - mp).abs() < 1e-3 { cam.pitch_deg = pi; } });
}

/// camera can see world point `p` (cone + static wall ray). No camera yet = visible (no warp).
fn seen(cam: Option<(Vec3, Vec3, f32)>, phys: Option<&sr_physics::PhysicsWorld>, p: Vec3) -> bool {
    let Some((cp, cf, fov)) = cam else { return true };
    let q = p + Vec3::Y * 1.0;
    let d = q - cp;
    let l = d.length();
    if l > 90. { return false; }
    if l < 2. { return true; }
    let half = (fov * 0.5 * 16. / 9.).to_radians().min(1.4) + 0.15; // horizontal half angle at 16:9 + body margin
    if (d / l).dot(cf) < half.cos() { return false; }
    !phys.is_some_and(|ph| ph.raycast_static(cp, d, l - 0.5).is_some())
}

/// follow92 log only (FOLLOW92=0 old follow): same 0.25 s line for A/B.
pub(crate) fn log92(name: &str, pos: Vec3, meas: f32, player: Vec3, dt: f32) {
    if !log_on() { return; }
    G.with(|g| {
        let mut g = g.borrow_mut();
        let t = g.t;
        g.who = Some((pos, t));
        let ps = g.pv.length();
        let f = g.f.entry(name.to_string()).or_default();
        f.log_t += dt;
        if f.log_t >= 0.25 { f.log_t = 0.; log::info!("follow92: {name} OLD t {t:.2} d {:.1} dy {:.1} meas {meas:.1} ps {ps:.1} pos {:.1} {:.1} {:.1} player {:.1} {:.1} {:.1}", flat(player - pos).length(), player.y - pos.y, pos.x, pos.y, pos.z, player.x, player.y, player.z); }
    });
}

/// follow92 (sr2_combat ai, Order::Follow of the player): where to go and how fast.
pub(crate) fn follow92(name: &str, pos: Vec3, yaw: f32, meas: f32, player: Vec3, phys: Option<&sr_physics::PhysicsWorld>, dt: f32) -> Out92 {
    G.with(|g| {
        let mut g = g.borrow_mut();
        let t = g.t;
        g.who = Some((pos, t));
        let pv = g.pv;
        let ps = pv.length();
        let fwd = if g.pfwd.length() > 0.5 { g.pfwd } else { Vec3::new(yaw.sin(), 0., yaw.cos()) };
        let right = Vec3::new(fwd.z, 0., -fwd.x);
        let to_p = flat(player - pos);
        let d = to_p.length();
        let dy = player.y - pos.y;
        let d3 = (player - pos).length();
        let trail = std::mem::take(&mut g.trail);
        let cam = g.cam;
        let in_view = seen(cam, phys, pos);
        let mut out = Out92 { want: None, face: None, raw: false, tp: None };
        let f = g.f.entry(name.to_string()).or_default();
        f.warp_cd = (f.warp_cd - dt).max(0.);
        // straight line to the player (every 0.25 s)
        f.chk_t -= dt;
        if f.chk_t <= 0. { f.chk_t = 0.25; f.clear = dy.abs() < 1.0 && clear(phys, pos, player); }
        if f.side == 0. || (ps < 0.5 && !f.moving) { f.side = if (pos - player).dot(right) >= 0. { 1. } else { -1. }; }
        let slot = player - fwd * BACK92 + right * (SIDE92 * f.side);
        // route: direct (slot) or the player's footprints
        let mut target = slot;
        let mut route = flat(slot - pos).length();
        let use_trail = !f.clear && trail.len() >= 2;
        if use_trail {
            if f.mode != 1 || f.ti >= trail.len() {
                // nearest footprint (flat + 2x height) to join the trail at
                f.ti = trail.iter().enumerate().map(|(k, q)| (k, flat(*q - pos).length() + 2. * (q.y - pos.y).abs())).min_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |x| x.0);
                f.aim = f.ti;
                f.chk_t = 0.;
                f.mode = 1;
            }
            while f.ti + 1 < trail.len() && flat(trail[f.ti] - pos).length() < 0.9 && (trail[f.ti].y - pos.y).abs() < 1.0 { f.ti += 1; }
            if f.aim < f.ti { f.aim = f.ti; }
            if f.chk_t >= 0.249 || f.aim >= trail.len() {
                // look ahead: farthest footprint (<= 8 m on) he can walk to in a straight line
                f.aim = f.ti;
                f.aim_ok = clear(phys, pos, trail[f.ti]);
                if f.aim_ok { for j in ((f.ti + 1)..trail.len().min(f.ti + 17)).rev() { if clear(phys, pos, trail[j]) { f.aim = j; break; } } }
            }
            target = trail[f.aim.min(trail.len() - 1)];
            route = flat(target - pos).length() + (trail.len() - 1 - f.aim.min(trail.len() - 1)) as f32 * TRAIL_STEP92 + flat(player - *trail.last().unwrap()).length() - BACK92;
            out.raw = f.aim_ok;
        } else { f.mode = 0; }
        // start / stop with hysteresis
        let player_moving = ps > 0.8;
        if !f.moving {
            if d > GO_R92 || (player_moving && d > STOP_R92) || (use_trail && d3 > 3.0) { f.moving = true; }
        } else if !player_moving && d < STOP_R92 && !use_trail { f.moving = false; }
        // speed wanted: player's speed (when he moves away from us) + catch-up on the distance behind the slot
        let away = pv.dot(-to_p.normalize_or_zero()) < 0.; // player moving away from the follower (or across)
        let base = if player_moving && away { ps } else if player_moving { ps * 0.5 } else { 0. };
        let behind = if player_moving { route } else { (route.max(d) - STOP_R92).max(0.) };
        let want_v = if f.moving { base + CATCH92 * behind } else { 0. };
        // gait with hysteresis
        f.gait = match f.gait {
            0 if want_v > 2.7 => 1,
            1 if want_v > 7.2 || (behind > 16. && d3 > 16.) => 2,
            2 if want_v < 6.2 && behind < 10. => 1,
            1 if want_v < 2.3 => 0,
            g => g,
        };
        let (lo, hi) = GAIT92[f.gait];
        let mut tgt = if f.moving { want_v.clamp(lo, hi) } else { 0. };
        if f.moving && !player_moving && !use_trail { tgt = tgt.min((2. * DEC92 * 0.6 * (d - STOP_R92 + 0.3).max(0.)).sqrt()); } // brake into the stop
        f.spd = if tgt > f.spd { (f.spd + ACC92 * dt).min(tgt) } else { (f.spd - DEC92 * dt).max(tgt) };
        // stuck (moving but no ground progress) / far timers -> catch-up warp
        if f.moving && f.spd > 1.0 && meas < 0.3 * f.spd { f.stuck_t += dt; } else { f.stuck_t = (f.stuck_t - dt).max(0.); }
        if d3 > WARP_D92 { f.far_t += dt; } else { f.far_t = 0.; }
        if f.warp_cd <= 0. && trail.len() >= 4 && (f.far_t > WARP_T92 || (f.stuck_t > STUCK_T92 && d3 > 8.)) && (!in_view || d3 > 60.) {
            let mut acc = flat(player - *trail.last().unwrap()).length();
            let mut pick = None;
            for k in (0..trail.len() - 1).rev() {
                acc += flat(trail[k + 1] - trail[k]).length();
                if acc < 6. { continue; }
                if acc > 25. { break; }
                if (trail[k].y - player.y).abs() < 3. && !seen(cam, phys, trail[k]) { pick = Some(k); break; }
            }
            if let Some(k) = pick {
                f.warps += 1;
                log::info!("follow92: {name} CATCH-UP WARP #{} {:.1} m -> footprint {:.1} m behind the player (far {:.1} s stuck {:.1} s, both points out of view) GUESSED", f.warps, d3, acc, f.far_t, f.stuck_t);
                out.tp = Some(trail[k] + Vec3::Y * 0.05);
                f.far_t = 0.; f.stuck_t = 0.; f.warp_cd = 3.; f.mode = 0; f.ti = k; f.aim = k; f.chk_t = 0.;
                f.spd = if ps > 0.8 { ps.clamp(GAIT92[1].0, GAIT92[2].1) } else { 0. };
            }
        }
        // step out of the way of the player walking into him
        let ahead = (pos - player).dot(fwd);
        let lat = (pos - player).dot(right);
        let blocking = player_moving && ahead > 0. && ahead < 2.5 && lat.abs() < 0.9 && !use_trail;
        if blocking { let s = if lat >= 0. { 1. } else { -1. }; target = pos + right * s * 1.6 + fwd * 0.3; f.spd = f.spd.max(2.0); }
        if f.moving || f.spd > 0.15 || blocking {
            out.want = Some((target, f.spd.max(0.3)));
            f.turn = false;
        } else {
            let a = wrap(to_p.x.atan2(to_p.z) - yaw).abs();
            if a > 1.0 { f.turn = true; } else if a < 0.15 { f.turn = false; }
            if f.turn { out.face = Some(player); }
        }
        f.log_t += dt;
        if log_on() && f.log_t >= 0.25 {
            f.log_t = 0.;
            log::info!("follow92: {name} t {t:.2} d {d:.1} dy {dy:.1} route {route:.1} {} gait {} cmd {:.1} meas {meas:.1} ps {ps:.1} mv {} clear {} ti {}/{} aim {} ok {} stuck {:.1} far {:.1} view {} pos {:.1} {:.1} {:.1} player {:.1} {:.1} {:.1}",
                if use_trail { "TRAIL" } else { "direct" }, ["walk", "run", "sprint"][f.gait], f.spd, f.moving, f.clear, f.ti, trail.len(), f.aim, f.aim_ok, f.stuck_t, f.far_t, in_view, pos.x, pos.y, pos.z, player.x, player.y, player.z);
        }
        g.trail = trail;
        out
    })
}
