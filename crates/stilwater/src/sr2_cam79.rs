// SPDX-License-Identifier: Apache-2.0
//! cam79: SR2 camera while the player RIDES a mission vehicle as a passenger (tss01: seat passenger_4 on the aft deck
//! of boat_yacht02 while Carlos drives). User s79: "there's clearly something wrong with the camera while on the boat".
//! FOUND (job 9860, per-frame log): (1) the yacht's yaw SNAPPED at every script path node (sr2_mission node step set
//! yaw = segment direction, up to 69 deg in one frame); the player's seat is 7.8 m behind the boat origin, so seat +
//! camera teleported 2.4-9 m sideways in one frame every few seconds. (2) Riding used the ON-FOOT follow camera (4 m,
//! fov 58, never turns with the boat, goes into the cabin when looking forward: the boat is not in the physics world).
//! RETAIL (VERIFIED values, common.vpp_pc camera_free.xtbl <Vehicle_Fine_Aims>, widescreen rows):
//!   'Yacht Primary'   lookat (-1.1, 1.8, -7.8) = seat passenger_4 (car_pc point -1.113 0.52 -7.76), pitch -45..25, x_shift 0.65,
//!                     Heading_Range 0, Heading_Center 270, base_fov 40, z_dist 1.5, y_dist 0, flags turn_player_toward_camera
//!   'Yacht Secondary' lookat (1.3, 1.75, -7.8) = passenger_5, x_shift 0.6, Heading_Center 90 (rest as Primary)
//!   (Heli Primary/Secondary + Fireworks Truck carry limit_heading_range; the truck also turn_camera_with_vehicle.)
//! INFERRED: lookat is in vehicle space and rides with the vehicle; the yacht rows have no turn_camera_with_vehicle /
//! limit_heading_range -> heading is free (world, mouse) and unlimited; heading centre = initial heading in vehicle space
//! (270 = the -X side = outward from passenger_4); camera = lookat + right * x_shift - forward * z_dist; pitch limits =
//! look pitch; row picked by the lookat nearest the seat (< 1 m). GUESSED: initial pitch 0, boat yaw smoothing tau 0.45 s,
//! collision margin 0.25 m, backaway 3 m/s (camera_free backaway_speed 3.0 VERIFIED value, use INFERRED).
//! STILWATER_CAM79 (=0 old): smoothed mission-vehicle yaw (STILWATER_CAM79_YAW=0 keeps the snap), retail vehicle fine-aim
//! camera while riding a seat that has one (player turns toward the camera = aims where you look), else the follow camera
//! with no pivot lag + carried with the vehicle yaw; both collide with the ridden vehicle's triangles.
//! QA: STILWATER_CAM79_LOG=1 logs 'cam79 f:' every frame while riding; STILWATER_CAM79_QA="<t>:<yaw deg/s>,<pitch deg/s>,<secs>;..."
//! (t = seconds since boarding) turns the camera like the mouse.

use glam::{Mat4, Quat, Vec3};
use sr_physics::PhysicsWorld;
use sr_render::FlyCamera;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

pub(crate) fn on79() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CAM79").map_or(true, |v| v.trim() != "0")) // DEFAULT ON (9861 shots LOOKED + 9862 user path, no GOD68), =0 = old follow camera + yaw snap
}
/// cam79: smooth the yaw of script-path vehicles (sr2_mission node step) instead of snapping at nodes.
pub(crate) fn yaw79_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| on79() && std::env::var("STILWATER_CAM79_YAW").map_or(true, |v| v.trim() != "0"))
}
/// cam79: heading `cur` toward `want` (rad, cts yaw), exponential, tau 0.45 s (GUESSED: retail boats turn, never snap).
pub(crate) fn turn79(cur: f32, want: f32, dt: f32) -> f32 {
    let mut d = want - cur;
    while d > std::f32::consts::PI { d -= std::f32::consts::TAU; }
    while d < -std::f32::consts::PI { d += std::f32::consts::TAU; }
    if !cur.is_finite() { return want; }
    cur + d * (1.0 - (-dt.max(0.0) / 0.45).exp())
}
fn log_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CAM79_LOG").is_ok_and(|v| v.trim() == "1"))
}

/// cam79: one camera_free.xtbl Vehicle_Fine_Aim row (widescreen), lookat in ENGINE vehicle space (x mirrored).
#[derive(Clone, Debug)]
pub(crate) struct Fa79 { name: String, look: Vec3, min_p: f32, max_p: f32, x_shift: f32, range: f32, center: f32, fov: f32, z: f32, y: f32, limit: bool, carry: bool, turn_player: bool }

fn fine_aims() -> Option<Vec<Fa79>> {
    static T: OnceLock<Mutex<Option<Vec<Fa79>>>> = OnceLock::new();
    let mut first = false;
    let m = T.get_or_init(|| { first = true; Mutex::new(None) });
    if first {
        std::thread::spawn(|| {
            let mut out = Vec::new();
            match sr_formats::sr2_tables::Sr2Install::find_default().map(|i| i.xtbl("camera_free")) {
                Some(Ok(x)) => {
                    x.root.walk(&mut |e, _| {
                        if !e.name.eq_ignore_ascii_case("Vehicle_Fine_Aim") { return; }
                        if e.str("Aspect").is_some_and(|a| !a.eq_ignore_ascii_case("widescreen")) { return; }
                        let f = |k: &str, d: f32| e.f32(k).unwrap_or(d);
                        let flags: Vec<String> = e.child("flags").map(|fl| fl.children_named("Flag").map(|c| c.text().to_ascii_lowercase()).collect()).unwrap_or_default();
                        out.push(Fa79 { name: e.str("Name").unwrap_or("?").to_string(), look: Vec3::new(-f("Lookat_Offset/X", 0.0), f("Lookat_Offset/Y", 1.5), f("Lookat_Offset/Z", 0.0)),
                            min_p: f("Min_Pitch", -45.0), max_p: f("Max_Pitch", 45.0), x_shift: f("X_Shift", 0.0), range: f("Heading_Range", 0.0), center: f("Heading_Center", 0.0),
                            fov: f("base_fov", 50.0), z: f("z_dist", 1.5), y: f("y_dist", 0.0), limit: flags.iter().any(|x| x == "limit_heading_range"),
                            carry: flags.iter().any(|x| x == "turn_camera_with_vehicle"), turn_player: flags.iter().any(|x| x == "turn_player_toward_camera") });
                    });
                    log::info!("cam79: camera_free.xtbl {} Vehicle_Fine_Aim rows: {:?}", out.len(), out);
                }
                Some(Err(e)) => log::warn!("cam79: camera_free.xtbl: {e}"),
                None => log::warn!("cam79: no SR2 install -> no vehicle fine-aim cameras"),
            }
            if let Some(m) = T.get() && let Ok(mut g) = m.lock() { *g = Some(out); }
        });
    }
    m.lock().ok()?.clone()
}

#[derive(Default)]
struct St { riding: Option<String>, t: f32, yaw: f32, n: u64, last_cam: Vec3, last_seat: Vec3, hull: Option<(Arc<Hull>, Mat4)>, hits: u32,
    fa: Option<Fa79>, fa_init: bool, dist: f32, l2w: Mat4, face: Option<f32>, k86: f32 /* yacht86f: fine-aim blend 0..1 */, qa86: Option<(f32, f32)> /* yacht86f QA eye: saved yaw/pitch */ }
thread_local! { static ST: RefCell<St> = RefCell::new(St::default()); }

/// QA synthetic mouse: (start s, yaw deg/s, pitch deg/s, secs)
fn qa() -> &'static [(f32, f32, f32, f32)] {
    static Q: OnceLock<Vec<(f32, f32, f32, f32)>> = OnceLock::new();
    Q.get_or_init(|| std::env::var("STILWATER_CAM79_QA").unwrap_or_default().split(';').filter_map(|e| {
        let (t, r) = e.split_once(':')?;
        let v: Vec<f32> = r.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        Some((t.trim().parse().ok()?, *v.first()?, *v.get(1).unwrap_or(&0.0), *v.get(2).unwrap_or(&1.0)))
    }).collect())
}

/// cam79: player facing while a fine-aim camera with turn_player_toward_camera is active (= camera heading, rad).
pub(crate) fn face79() -> Option<f32> { ST.with(|s| s.borrow().face) }

/// cam79: before the follow camera update while riding vehicle `veh` = (name, kind, cts yaw rad, engine pos); `feet` = seat.
pub(crate) fn pre79(cam: &mut FlyCamera, follow: &mut crate::camera_follow::FollowCam, veh: Option<(&str, &str, f32, Vec3)>, feet: Vec3, dt: f32) -> bool {
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let Some((vn, kind, yaw, pos)) = veh else {
            if s.riding.take().is_some() && s.fa.is_some() { follow.snap(); } // back to the on-foot camera behind the player
            s.hull = None; s.fa = None; s.face = None; follow.ride79 = false; return false
        };
        let l2w = Mat4::from_rotation_translation(Quat::from_rotation_y(-yaw), pos); // = sr2_flow62 xform62
        if s.riding.as_deref() != Some(vn) {
            s.riding = Some(vn.to_string()); s.t = 0.0; s.yaw = yaw; s.fa = None; s.fa_init = false; s.dist = 100.0;
            log::info!("cam79: riding {vn} ({kind}, yaw {:.1}) cam79 {}", yaw.to_degrees(), on79());
        }
        s.t += dt;
        let t = s.t;
        let mut dy = yaw - s.yaw;
        while dy > std::f32::consts::PI { dy -= std::f32::consts::TAU; }
        while dy < -std::f32::consts::PI { dy += std::f32::consts::TAU; }
        s.yaw = yaw;
        s.l2w = l2w;
        // QA mouse (same path as app.rs mouse: it turns the FlyCamera before the follow update)
        for &(t0, yr, pr, secs) in qa() {
            if t >= t0 && t < t0 + secs { cam.yaw_deg = (cam.yaw_deg + yr * dt).rem_euclid(360.0); cam.pitch_deg += pr * dt; }
        }
        follow.ride79 = on79();
        if !on79() { s.hull = None; s.face = None; return false; }
        s.hull = hull(kind).map(|h| (h, l2w.inverse()));
        // retail fine-aim row for this seat (lookat within 1 m of the seat, horizontally)
        if s.fa.is_none() && let Some(rows) = fine_aims() {
            let local = l2w.inverse().transform_point3(feet);
            let best = rows.iter().map(|r| (Vec3::new(r.look.x - local.x, 0.0, r.look.z - local.z).length(), r)).filter(|(d, _)| *d < 1.0).min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((d, r)) = best { log::info!("cam79: {vn} seat local ({:.2} {:.2} {:.2}) -> retail fine aim '{}' ({d:.2} m)", local.x, local.y, local.z, r.name); s.fa = Some(r.clone()); }
            else if s.t < 0.05 + dt { log::info!("cam79: {vn} seat local ({:.2} {:.2} {:.2}): no retail fine aim row -> follow camera carried with the vehicle", local.x, local.y, local.z); }
        }
        let carry = s.fa.as_ref().map_or(true, |f| f.carry);
        if carry { follow.carry79(cam, dy.to_degrees()); }
        true
    })
}

/// cam79: heading (cam yaw deg) of a vehicle-space direction at heading `h` deg (retail: 0 = +Z forward, 90 = +X).
fn heading_deg(l2w: &Mat4, h: f32) -> f32 {
    let r = h.to_radians();
    let d = l2w.transform_vector3(Vec3::new(-r.sin(), 0.0, r.cos())); // engine mirrors X
    (-d.x).atan2(-d.z).to_degrees().rem_euclid(360.0) // FlyCamera forward = (-sin yaw, 0, -cos yaw)
}

/// cam79: after the follow camera placed `cam`: retail vehicle fine-aim camera (when the seat has one) + per-frame diag.
pub(crate) fn post79(cam: &mut FlyCamera, physics: Option<&PhysicsWorld>, feet: Vec3, boat: Option<(Vec3, f32)>, dt: f32) {
    let fa = ST.with(|s| { let s = s.borrow(); if s.riding.is_some() && on79() { s.fa.clone().map(|f| (f, s.l2w, s.fa_init)) } else { None } });
    if let Some((f, l2w, init)) = fa {
        // yacht86f: the retail Vehicle_Fine_Aim row is the FINE AIM (RMB) camera of the seat, like the on-foot 'fine aim' submode;
        // without RMB the SR2 follow camera ('exterior close' z 4 / y 0.63 / fov 58, already placed by follow.update with the hull
        // rays) stays. Blend 0.2 s (camera_free fine aim blend_time). Before: the 1.5 m / fov 40 fine-aim view all the time.
        let y86 = crate::sr2_yacht86::cam_on();
        if let Some((y, p)) = ST.with(|s| s.borrow_mut().qa86.take()) { cam.yaw_deg = y; cam.pitch_deg = p; } // yacht86f QA eye: the aim yaw is the saved one
        let (follow_pos, follow_fov) = (cam.pos, cam.fov_y_deg);
        let k86 = ST.with(|s| { let mut s = s.borrow_mut(); let want = if crate::sr2_gun70::rmb86() || crate::sr2_yacht86::qa_fine(s.t) { 1.0 } else { 0.0 }; s.k86 = if want > s.k86 { (s.k86 + dt / 0.2).min(1.0) } else { (s.k86 - dt / 0.2).max(0.0) }; s.k86 });
        if !init {
            cam.yaw_deg = heading_deg(&l2w, f.center);
            cam.pitch_deg = 0.0; // GUESSED
            ST.with(|s| s.borrow_mut().fa_init = true);
            log::info!("cam79: fine aim '{}' start heading {:.1} (centre {} in vehicle space) fov {} z {} x_shift {}", f.name, cam.yaw_deg, f.center, f.fov, f.z, f.x_shift);
        }
        if f.limit && f.range > 0.0 {
            let c = heading_deg(&l2w, f.center);
            let mut d = cam.yaw_deg - c;
            while d > 180.0 { d -= 360.0; }
            while d < -180.0 { d += 360.0; }
            cam.yaw_deg = (c + d.clamp(-f.range, f.range)).rem_euclid(360.0);
        }
        if !y86 || k86 > 0.0 { cam.pitch_deg = cam.pitch_deg.clamp(f.min_p, f.max_p); } // yacht86f: fine-aim pitch limits only while fine aiming
        let pivot = l2w.transform_point3(f.look);
        let (fwd, right) = (cam.forward(), cam.right());
        const MARGIN: f32 = 0.25;
        let ray = |o: Vec3, d: Vec3, max: f32| -> Option<f32> {
            let a = hull_ray(o, d, max);
            let b = physics.and_then(|p| p.raycast_no_soft(o, d, max)).map(|h| h.distance);
            match (a, b) { (Some(a), Some(b)) => Some(a.min(b)), (a, b) => a.or(b) }
        };
        let side = right * f.x_shift + Vec3::Y * f.y;
        let sl = side.length();
        let from = if sl > 1e-3 { pivot + side / sl * ray(pivot, side / sl, sl + MARGIN).map_or(sl, |h| (h - MARGIN).clamp(0.0, sl)) } else { pivot };
        let want = f.z;
        let allowed = ray(from, -fwd, want + MARGIN).map_or(want, |h| (h - MARGIN).max(0.2));
        let d = ST.with(|s| { let mut s = s.borrow_mut(); s.dist = if allowed < s.dist { allowed } else { (s.dist + 3.0 * dt).min(allowed) }; s.dist });
        cam.pos = from - fwd * d;
        cam.fov_y_deg = f.fov;
        if y86 { let k = k86 * k86 * (3.0 - 2.0 * k86); cam.pos = follow_pos.lerp(cam.pos, k); cam.fov_y_deg = follow_fov + (f.fov - follow_fov) * k; } // yacht86f
        ST.with(|s| s.borrow_mut().face = f.turn_player.then(|| cam.yaw_deg.to_radians()));
        if let Some((side, h)) = crate::sr2_yacht86::qa_eye() { // yacht86f QA only: side view of the player on the deck (STILWATER_YACHT86_QA_EYE=side,height)
            // the camera keeps the aim direction (sr2_gun70 aims along the render camera ray): beside + behind the player, wide fov
            let (fw, rt) = (Vec3::new(cam.forward().x, 0.0, cam.forward().z).normalize_or_zero(), cam.right());
            cam.pos = feet + Vec3::Y * h + rt * side - fw * 1.5;
            cam.fov_y_deg = 75.0;
        }
    }
    if !log_on() { return; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        if s.riding.is_none() { return; }
        s.n += 1;
        let (bp, by) = boat.unwrap_or((Vec3::ZERO, 0.0));
        let jc = (cam.pos - s.last_cam).length();
        let js = (feet - s.last_seat).length();
        s.last_cam = cam.pos; s.last_seat = feet;
        let f = cam.forward();
        let hits = std::mem::take(&mut s.hits);
        let fa = s.fa.as_ref().map_or("-", |f| f.name.as_str()).to_string();
        log::info!("cam79 f: t {:.3} dt {:.4} boat ({:.2} {:.2} {:.2}) yaw {:.1} seat ({:.2} {:.2} {:.2}) cam ({:.2} {:.2} {:.2}) yaw {:.1} pitch {:.1} fov {:.0} hullhits {} d {:.2} step cam {:.3} seat {:.3} fwd ({:.2} {:.2} {:.2}) fa {}",
            s.t, dt, bp.x, bp.y, bp.z, by.to_degrees(), feet.x, feet.y, feet.z, cam.pos.x, cam.pos.y, cam.pos.z, cam.yaw_deg, cam.pitch_deg, cam.fov_y_deg, hits, (cam.pos - feet).length(), jc, js, f.x, f.y, f.z, fa);
    })
}

/// cam79: one vehicle's render triangles (vehicle space, engine axes), in chunks with bounds (ray cull).
pub(crate) struct Hull { chunks: Vec<(Vec3, Vec3, Vec<[Vec3; 3]>)>, tris: usize }

/// cam79: triangles of `kind` (loaded on a thread the first time; None until ready / on failure).
fn hull(kind: &str) -> Option<Arc<Hull>> {
    static H: OnceLock<Mutex<HashMap<String, Option<Arc<Hull>>>>> = OnceLock::new();
    let k = kind.to_ascii_lowercase();
    let m = H.get_or_init(|| Mutex::new(HashMap::new()));
    let mut g = m.lock().ok()?;
    if let Some(h) = g.get(&k) { return h.clone(); }
    g.insert(k.clone(), None);
    std::thread::spawn(move || {
        let r = (|| -> anyhow::Result<Hull> {
            let v = sr_formats::sr2_vehicle::load_sr2_vehicle(&k).map_err(|e| anyhow::anyhow!("{e}"))?;
            let lod = v.assemble_default(0);
            let p: Vec<Vec3> = lod.vertices.iter().map(|x| Vec3::new(-x.pos[0], x.pos[1], x.pos[2])).collect();
            let tris: Vec<[Vec3; 3]> = lod.indices.chunks_exact(3).filter_map(|t| Some([*p.get(t[0] as usize)?, *p.get(t[1] as usize)?, *p.get(t[2] as usize)?])).collect();
            let n = tris.len();
            let chunks = tris.chunks(48).map(|c| {
                let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                for t in c { for q in t { lo = lo.min(*q); hi = hi.max(*q); } }
                (lo, hi, c.to_vec())
            }).collect();
            Ok(Hull { chunks, tris: n })
        })();
        match &r { Ok(h) => log::info!("cam79: hull {k}: {} tris for camera collision", h.tris), Err(e) => log::warn!("cam79: hull {k}: {e:#}") }
        if let Ok(h) = r && let Some(m) = H.get() && let Ok(mut g) = m.lock() { g.insert(k, Some(Arc::new(h))); }
    });
    None
}

fn ray_box(o: Vec3, inv: Vec3, lo: Vec3, hi: Vec3, max: f32) -> bool {
    let (t1, t2) = ((lo - o) * inv, (hi - o) * inv);
    let (tn, tf) = (t1.min(t2).max_element(), t1.max(t2).min_element());
    tf >= tn.max(0.0) && tn <= max
}

fn ray_tri(o: Vec3, d: Vec3, t: &[Vec3; 3]) -> Option<f32> {
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-9 { return None; }
    let inv = 1.0 / det;
    let s = o - t[0];
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) { return None; }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 { return None; }
    let h = e2.dot(q) * inv;
    (h > 0.0).then_some(h)
}

/// cam79: camera ray (world) against the hull of the vehicle the player rides (both faces). Distance or None.
pub(crate) fn hull_ray(o: Vec3, d: Vec3, max: f32) -> Option<f32> {
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let (h, w2l) = s.hull.as_ref()?;
        let (lo, ld) = (w2l.transform_point3(o), w2l.transform_vector3(d));
        let inv = Vec3::ONE / ld;
        let mut best: Option<f32> = None;
        for (a, b, tris) in &h.chunks {
            if !ray_box(lo, inv, *a, *b, max) { continue; }
            for t in tris { if let Some(x) = ray_tri(lo, ld, t) && x <= max && best.is_none_or(|b| x < b) { best = Some(x); } }
        }
        if best.is_some() { s.hits += 1; }
        best
    })
}

#[cfg(test)]
mod tests {
    /// cam79: dump retail camera_free.xtbl / vehicle_cameras.xtbl / tss01.lua / camera xtbls to _engine_scratch/s79/cam79.
    #[test]
    #[ignore]
    fn cam79_dump() {
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s79/cam79");
        let _ = std::fs::create_dir_all(&out);
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().expect("sr2 install");
        for f in ["camera_free.xtbl", "vehicle_cameras.xtbl", "tss01.lua", "camera_fixed.xtbl", "cameras.xtbl", "camera_shakes.xtbl", "vehicles.xtbl", "ug_lib.lua"] {
            match inst.read(f) { Some(b) => { let _ = std::fs::write(out.join(f), &b); eprintln!("cam79 dump {f} {} bytes", b.len()); } None => eprintln!("cam79 dump {f} missing") }
        }
    }

    /// cam79: yacht hull profile + rays from the passenger_4 / Yacht Primary pivot (engine vehicle space).
    #[test]
    #[ignore]
    fn cam79_hull_probe() {
        let v = sr_formats::sr2_vehicle::load_sr2_vehicle("boat_yacht02").expect("yacht");
        let lod = v.assemble_default(0);
        let p: Vec<glam::Vec3> = lod.vertices.iter().map(|x| glam::Vec3::new(-x.pos[0], x.pos[1], x.pos[2])).collect();
        let (mut lo, mut hi) = (glam::Vec3::splat(1e9), glam::Vec3::splat(-1e9));
        for q in &p { lo = lo.min(*q); hi = hi.max(*q); }
        eprintln!("cam79 probe: {} verts {} tris bounds {lo:?} .. {hi:?}", p.len(), lod.indices.len() / 3);
        for z in (-13..=11).map(|z| z as f32) {
            let ys: Vec<f32> = p.iter().filter(|q| (q.z - z).abs() < 0.5 && q.x.abs() < 0.8).map(|q| q.y).collect();
            let mx = ys.iter().cloned().fold(f32::MIN, f32::max);
            eprintln!("cam79 probe: z {z:>5} centre-line max y {mx:.2} ({} verts)", ys.len());
        }
    }
}

