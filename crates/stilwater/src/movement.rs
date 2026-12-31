// SPDX-License-Identifier: Apache-2.0
//! adopt1/move6: SR1 player locomotion on top of the Rapier character controller.
//!
//! move6: `stilwater_move::sr1::Sr1Move` is the state machine (idle / walk /
//! run / sprint with stamina / run stop / run 180 / crouch / jump / land /
//! fall / climb / swim / strafe) and picks the real `gml1_bs_*` clips. The
//! body moves with the clips' root motion: loop speeds are the clips' root
//! speeds and one-shots replay their motion tracks (decoded here from the
//! `.anim_xbox2` motion track). The Rapier [`sr_physics::Character`] still
//! moves the capsule (its step-up handles the curbs); the controller places
//! the body itself only while climbing or swimming.

use crate::entities::GpuChar;
use glam::{Mat4, Vec3};
use sr_physics::PhysicsWorld;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, channel};
use stilwater_move as mv;

/// Clip set of the player body. GUESSED: the player uses the gang male
/// set (every `bs_*` locomotion clip exists in it).
pub const ANIM_SET: &str = "gml1";
/// Car entry clips (driver door / no door).
pub const CAR_ENTER_CLIPS: [&str; 2] = ["gml1_dr_climb_dr", "gml1_dr_climb_nodr"];
/// Lowest obstacle that is climbed; the controller steps up anything lower.
const CLIMB_MIN: f32 = 0.45;
/// Cross-fade between move clips (seconds). GUESSED.
const BLEND: f32 = 0.2;

/// Names and lengths of the move clips that exist, published once loaded.
static CLIP_INFO: OnceLock<ClipInfo> = OnceLock::new();
/// Log why obstacle tests fail (move demos).
static LEDGE_LOG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// move6: log why ledge tests fail (move scripts).
pub fn set_ledge_log(on: bool) {
    LEDGE_LOG.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// play151 CLIMBTOP151 (#273): STILWATER_CLIMBTOP151=0 = old (only a 1.6 m up-ray checked the top).
pub fn climbtop151_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CLIMBTOP151").map_or(true, |v| v.trim() != "0"))
}

fn ledge_fail(why: &str) -> Option<mv::Ledge> {
    if LEDGE_LOG.load(std::sync::atomic::Ordering::Relaxed) {
        log::info!("move: no climb: {why}");
    }
    None
}

#[derive(Default)]
pub struct ClipInfo {
    /// (stem, duration s, root-motion speed m/s)
    pub clips: Vec<(String, f32, f32)>,
    /// move6: root motion tracks by stem.
    pub tracks: HashMap<String, mv::sr1::MotionTrack>,
}

impl ClipInfo {
    fn speed(&self, name: &str) -> Option<f32> {
        self.clips.iter().find(|c| c.0 == name).map(|c| c.2).filter(|s| *s > 0.1)
    }
}

/// The clip table once the loader finished (None before).
pub fn clip_info() -> Option<&'static ClipInfo> {
    CLIP_INFO.get()
}

/// move6: fill the controller's clip library (lengths + root motion) and
/// take the walk / run / sprint / crouch / swim speeds from the clips' root
/// motion. Returns false until the clips are loaded.
pub fn configure(m: &mut mv::sr1::Sr1Move) -> bool {
    let Some(info) = clip_info() else { return false };
    m.clips.tracks = info.tracks.clone();
    m.apply_clip_speeds();
    let t = &m.tuning;
    log::info!(
        "move: {} clips; speeds from root motion walk {:.2} run {:.2} sprint {:.2} crouch {:.2} strafe {:.2}/{:.2} swim {:.2}/{:.2} m/s",
        info.clips.len(),
        t.walk_speed,
        t.run_speed,
        t.sprint_speed,
        t.crouch_speed,
        t.strafe_speed,
        t.strafe_jog_speed,
        t.swim_speed,
        t.swim_fast_speed
    );
    true
}

/// A new controller (clips arrive with [`configure`]).
pub fn new_controller() -> mv::sr1::Sr1Move {
    mv::sr1::Sr1Move::new(Vec3::ZERO, 0.0, mv::sr1::ClipLib::new(ANIM_SET))
}

/// move6: an `.anim_xbox2` motion track as root motion keys (seconds,
/// rig-space translation, signed rig yaw about +Y).
pub fn motion_track(a: &sr_anim::Anim) -> mv::sr1::MotionTrack {
    let duration = a.duration();
    let Some(m) = &a.motion else { return mv::sr1::MotionTrack { duration, keys: Vec::new() } };
    let mut times: Vec<u16> = m.pos_times.iter().chain(m.rot_times.iter()).copied().collect();
    times.sort_unstable();
    times.dedup();
    let keys = times
        .into_iter()
        .map(|tick| {
            let tk = tick as f32;
            let p = m.position_at(tk).unwrap_or(Vec3::ZERO);
            let yaw = m.rotation_at(tk).map_or(0.0, |q| {
                let q = if q.w < 0.0 { -q } else { q };
                2.0 * q.y.atan2(q.w)
            });
            (tk / sr_anim::TICKS_PER_SECOND, if p.is_finite() { p } else { Vec3::ZERO }, if yaw.is_finite() { yaw } else { 0.0 })
        })
        .collect();
    mv::sr1::MotionTrack { duration, keys }
}

/// World queries for the controller: Rapier ray casts plus the water surface.
pub struct PhysProbe<'a> {
    pub physics: &'a PhysicsWorld,
    /// Water surface height at the player (World::water_height_at).
    pub water: Option<f32>,
}

impl mv::Probe for PhysProbe<'_> {
    fn ground(&self, at: Vec3, distance: f32) -> Option<mv::GroundHit> {
        let h = self.physics.raycast(at + Vec3::Y * 0.3, Vec3::NEG_Y, distance.max(0.0) + 0.3)?;
        Some(mv::GroundHit { point: h.point, normal: h.normal })
    }

    fn cast_capsule(&self, start: Vec3, end: Vec3, radius: f32, height: f32) -> Option<mv::CapsuleHit> {
        // Three rays (ankle, waist, head) stand in for a capsule sweep.
        let d = end - start;
        let len = d.length();
        if !len.is_finite() || len < 1e-4 {
            return None;
        }
        let dir = d / len;
        [radius, height * 0.5, (height - radius).max(radius)].into_iter().find_map(|h| {
            self.physics
                .raycast(start + Vec3::Y * h, dir, len + radius)
                .map(|hit| mv::CapsuleHit { point: hit.point, normal: hit.normal, distance: hit.distance })
        })
    }

    fn water(&self, _at: Vec3) -> Option<mv::WaterInfo> {
        self.water.filter(|y| y.is_finite()).map(|surface_y| mv::WaterInfo { surface_y, bottom_y: None })
    }

    /// move6: wall ahead (knee / waist / chest rays within 1.1 m), a
    /// walkable top 0.5 .. 2.65 m above the feet (the climb clips' root
    /// motion rises 0.96 / 1.78 / 2.50 m), nothing on top of it, and head
    /// room to stand there. Reach and clearances GUESSED.
    fn ledge(&self, feet: Vec3, forward: Vec3, t: &mv::Tuning) -> Option<mv::Ledge> {
        let fwd = Vec3::new(forward.x, 0.0, forward.z).normalize_or_zero();
        if fwd == Vec3::ZERO {
            return None;
        }
        let reach = 1.1;
        let Some(wall) = [0.35, 0.7, 1.1].into_iter().find_map(|h| self.physics.raycast(feet + Vec3::Y * h, fwd, reach)) else {
            return ledge_fail("no wall ahead");
        };
        if wall.normal.y.abs() > 0.6 {
            return ledge_fail(&format!("wall not vertical (normal y {:.2})", wall.normal.y));
        }
        // Into the wall: against the hit normal, or along the move when the
        // ray hit a back face.
        let n = Vec3::new(wall.normal.x, 0.0, wall.normal.z).normalize_or_zero();
        let into = if n.dot(fwd) < -0.1 { -n } else { fwd };
        // climb134 FENCE134 (#49): a fence (thin sheet, rails, no walkable top with head room) -> climb to the edge and drop
        // on the far side. Tried whenever the normal ledge test fails after a wall was found.
        let fence = |me: &Self| if mv::sr1::fence134_on() { me.fence134(feet, &wall, into, t) } else { None };
        // Thin walls: try several depths past the face for the top.
        let Some(top) = [0.06, 0.12, 0.2, 0.3, 0.45].into_iter().find_map(|d| {
            let over = Vec3::new(wall.point.x, feet.y, wall.point.z) + into * d;
            let from = over + Vec3::Y * (t.climb_high_max + 0.4);
            self.physics.raycast(from, Vec3::NEG_Y, t.climb_high_max + 0.4 - t.climb_min * 0.5).filter(|h| h.distance > 0.05 && h.normal.y > 0.7)
        }) else {
            return fence(self).or_else(|| ledge_fail("no top surface"));
        };
        let height = top.point.y - feet.y;
        if top.distance < 0.05 {
            return fence(self).or_else(|| ledge_fail("top ray starts inside geometry (too tall)"));
        }
        if top.normal.y < 0.7 || height < t.climb_min || height > t.climb_high_max {
            return fence(self).or_else(|| ledge_fail(&format!("top {height:.2} m high, normal y {:.2}", top.normal.y)));
        }
        let landing = top.point + into * 0.15 + Vec3::Y * 0.02;
        if self.physics.raycast(landing + Vec3::Y * 0.05, Vec3::Y, 1.6).is_some() {
            return fence(self).or_else(|| ledge_fail(&format!("no head room on top (top {height:.2} m)")));
        }
        // play151 CLIMBTOP151 (#273): the body must fit on top: rays at +0.3 / +1.0 / +1.6 m over the top from the feet along the
        // climb to 0.35 m (body radius, GUESSED) past the landing. A fence standing on a low wall used to pass the single up-ray
        // test (sheet parallel to it) and the climb put the player through the fence -> fence-over (FENCE134) or no climb.
        if climbtop151_on() {
            let reach = Vec3::new(landing.x - feet.x, 0.0, landing.z - feet.z).dot(into) + 0.35;
            for up in [0.3f32, 1.0, 1.6] {
                if let Some(h) = self.physics.raycast(feet + Vec3::Y * (height + up), into, reach.max(0.2)) {
                    log::info!("move: climbtop151: blocked {up} m over the {height:.2} m top at {:.2} m -> fence-over or no climb", h.distance);
                    return fence(self).or_else(|| ledge_fail(&format!("climbtop151: blocked over the top (+{up} m)")));
                }
            }
        }
        let band = if height <= t.climb_low_max {
            mv::ClimbBand::Low
        } else if height <= t.climb_med_max {
            mv::ClimbBand::Medium
        } else {
            mv::ClimbBand::High
        };
        let lower = feet + into * (wall.distance - 0.35).max(0.0);
        log::info!("move: ledge {height:.2} m high {:.2} m ahead ({band:?})", wall.distance);
        Some(mv::Ledge { lower, upper: Vec3::new(wall.point.x, top.point.y, wall.point.z), normal: into, band, landing, fence: None })
    }
}

impl PhysProbe<'_> {
    /// climb134 FENCE134 (#49): fence-over. Retail climbs fences on authored climbing splines (level data, not decoded);
    /// here the edge is found by geometry: the lowest height (0.75 .. 3.15 m, retail cvars VERIFIED) where a ray along the
    /// climb clears the wall, then the far side must have walkable ground no lower than 1.5 m under our feet (safe drop,
    /// GUESSED) and room over the edge. The climb clips carry the body up and over (reuse = GUESSED); landing is just past
    /// the edge at edge height, the normal fall + landing clip then drops the player onto the far side.
    fn fence134(&self, feet: Vec3, wall: &sr_physics::RayHit, into: Vec3, t: &mv::Tuning) -> Option<mv::Ledge> {
        let max_h = mv::sr1::FENCE134_CLIMB_MAX.min(t.climb_high_max);
        let span = wall.distance + 0.6;
        let mut edge = None;
        let mut h = mv::sr1::FENCE134_CLIMB_MIN;
        while h <= max_h + 0.051 {
            if self.physics.raycast(feet + Vec3::Y * h, into, span).is_none() {
                edge = Some(h);
                break;
            }
            h += 0.05;
        }
        let Some(edge_h) = edge else {
            return ledge_fail("fence134: no edge 0.75..3.15 m");
        };
        if edge_h < mv::sr1::FENCE134_CLIMB_MIN + 0.01 {
            return ledge_fail("fence134: wall lower than 0.75 m");
        }
        let edge_y = feet.y + edge_h;
        // Body room over the edge: clear 0.25 and 0.7 m above it, far enough to pass.
        for up in [0.25f32, 0.7] {
            if self.physics.raycast(feet + Vec3::Y * (edge_h + up), into, wall.distance + 1.0).is_some() {
                return ledge_fail(&format!("fence134: blocked over the edge (+{up} m)"));
            }
        }
        let face = Vec3::new(wall.point.x, feet.y, wall.point.z);
        // Far side ground (walkable, below the edge, safe drop).
        let far = face + into * 0.7;
        let drop_max = 1.5;
        let Some(g) = self.physics.raycast(Vec3::new(far.x, edge_y + 0.3, far.z), Vec3::NEG_Y, edge_h + 0.3 + drop_max) else {
            return ledge_fail("fence134: no ground on the far side within a safe drop");
        };
        if g.normal.y < 0.7 || g.point.y > edge_y - 0.6 {
            return ledge_fail(&format!("fence134: far side not a drop (ground y {:.2}, normal y {:.2})", g.point.y - feet.y, g.normal.y));
        }
        // Thick blocks fail above: the 0.7 m column then hits their top (not a drop) or a slope (normal y < 0.7).
        let band = if edge_h <= t.climb_low_max {
            mv::ClimbBand::Low
        } else if edge_h <= t.climb_med_max {
            mv::ClimbBand::Medium
        } else {
            mv::ClimbBand::High
        };
        let lower = feet + into * (wall.distance - 0.35).max(0.0);
        let landing = Vec3::new(face.x, edge_y + 0.02, face.z) + into * 0.55;
        log::info!("move: fence134 over {edge_h:.2} m high {:.2} m ahead ({band:?}), far ground {:+.2} m", wall.distance, g.point.y - feet.y);
        crate::fence135::crossed(lower, face, into, edge_h, g.point); // climb135 FENCE135: followers climb the same fence
        Some(mv::Ledge { lower, upper: Vec3::new(wall.point.x, edge_y, wall.point.z), normal: into, band, landing, fence: Some(g.point) })
    }
}

// ------------------------------------------------------------- clips

struct Loaded {
    clips: Vec<(String, sr_anim::Anim)>,
}

/// The player's move clips (sampled each frame from the controller's pick).
pub struct MoveClips {
    rx: Option<Receiver<Loaded>>,
    clips: HashMap<String, sr_anim::Anim>,
    cur: Option<(String, f32)>,
    prev: Option<(String, f32)>,
    blend: f32,
    /// fix144b HEAD144 (#225): the current / previous clip is timed by the caller (non-looping: enter / exit clips) - held, not played on.
    cur_ext144: bool,
    prev_ext144: bool,
    missing_logged: Vec<String>,
    /// foot115: per clip, foot strike times (s, left foot?) from the clip's own L-/R-Foot heights.
    contacts115: HashMap<String, Vec<(f32, bool)>>,
}

/// foot115 (#20): player footsteps on the locomotion clip's foot strikes instead of a distance timer.
/// STILWATER_FOOT115=0 = old (sfx.rs distance stride 0.45 + 0.16 * speed, GUESSED).
pub fn foot115_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_FOOT115").is_ok_and(|v| v.trim() == "0"))
}
/// eng116 FOOT116: heel strike = end of the swing's forward reach (even walk steps). STILWATER_FOOT116=0 = foot115 rule.
pub fn foot116_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_FOOT116").is_ok_and(|v| v.trim() == "0"))
}
/// foot115: strikes since the last take: (left foot?, gait cue RUN/WALK). Plus the time of the last pose() call.
static FOOT115: std::sync::Mutex<(Vec<(bool, &'static str)>, Option<std::time::Instant>)> = std::sync::Mutex::new((Vec::new(), None));
/// world120 (#77): every player foot strike (count, last foot left?) - read by player55's wading splash, not drained.
static STRIKES120: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static LEFT120: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn strikes120() -> (u32, bool) {
    (STRIKES120.load(std::sync::atomic::Ordering::Relaxed), LEFT120.load(std::sync::atomic::Ordering::Relaxed))
}
/// foot115: Some(strikes) while the player's locomotion clips drive the feet (pose() ran < 0.25 s ago), else None (old timer).
pub fn take_steps115() -> Option<Vec<(bool, &'static str)>> {
    let mut g = FOOT115.lock().ok()?;
    let live = g.1.is_some_and(|t| t.elapsed().as_secs_f32() < 0.25);
    let v = std::mem::take(&mut g.0);
    live.then_some(v)
}
/// foot115: foot strike times of one clip: each foot's height (rig space, Y up) sampled at 120 Hz; a strike is the
/// first frame the foot comes down to within 2.5 cm of its lowest point after having been > 5 cm above it.
/// (world115 wrap: this rule ran in job render12 11651: run 0.125 L / 0.458 R, sprint 0.100 L / 0.358 R = even;
/// walk 0.433 R / 1.175 L uneven. A 'fall stops' rule tried in 11653 evened the walk but split the sprint 0.142/0.258 - reverted.)
fn foot_contacts115(clip: &sr_anim::Anim, rig: &sr_anim::Rig) -> Vec<(f32, bool)> {
    let (Some(li), Some(ri)) = (rig.find("L-Foot"), rig.find("R-Foot")) else { return Vec::new() };
    let d = clip.duration().max(1e-3);
    let n = ((d * 120.0).ceil() as usize).max(8);
    let ys: Vec<(f32, f32)> = (0..n).map(|k| { let g = clip.sample(rig, d * k as f32 / n as f32); (g[li].w_axis.y, g[ri].w_axis.y) }).collect();
    let mut out = Vec::new();
    if foot116_on() {
        // eng116 FOOT116: heel strike = the foot's most forward point (rig z) at the end of its swing: walk from the swing's
        // highest point, the strike is where z (forward) stops growing after a >= 10 cm reach. Python check on the
        // foot115 dump (job render12 11701, 60 Hz): walk 0.550 R / 1.133 L (0.58/0.62 s apart, old 0.43/1.18 = 0.74/0.46),
        // run 0.067 L / 0.400 R, sprint 0.067 L / 0.333 R = even. STILWATER_FOOT116=0 = the foot115 height rule.
        let zs: Vec<(f32, f32)> = (0..n).map(|k| { let g = clip.sample(rig, d * k as f32 / n as f32); (g[li].w_axis.z, g[ri].w_axis.z) }).collect();
        for left in [true, false] {
            let h: Vec<f32> = ys.iter().map(|y| if left { y.0 } else { y.1 }).collect();
            let z: Vec<f32> = zs.iter().map(|v| if left { v.0 } else { v.1 }).collect();
            let lo = h.iter().copied().fold(f32::MAX, f32::min);
            let hi = h.iter().copied().fold(f32::MIN, f32::max);
            if !(hi - lo > 0.05) { continue; }
            let s0 = (0..n).max_by(|&a, &b| h[a].total_cmp(&h[b])).unwrap_or(0);
            let (mut swing, mut zmin) = (true, z[s0]);
            for j in 0..n {
                let k = (s0 + j) % n; let k1 = (k + 1) % n; let k2 = (k + 2) % n;
                if swing {
                    zmin = zmin.min(z[k]);
                    // eng116 11702: sprint R had a mid-swing z wobble at 0.133 s (3 strikes) -> the foot must be low
                    // (<= 10 cm over its lowest) and z must keep falling for 2 samples.
                    if z[k] > zmin + 0.1 && h[k] <= lo + 0.1 && z[k1] < z[k] - 0.001 && z[k2] < z[k] { out.push((d * k as f32 / n as f32, left)); swing = false; }
                } else if h[k] > lo + 0.05 { swing = true; zmin = z[k]; }
            }
        }
        if out.len() >= 2 { out.sort_by(|a, b| a.0.total_cmp(&b.0)); return out; }
        out.clear(); // fall back to the foot115 rule
    }
    for left in [true, false] {
        let h: Vec<f32> = ys.iter().map(|y| if left { y.0 } else { y.1 }).collect();
        let lo = h.iter().copied().fold(f32::MAX, f32::min);
        let hi = h.iter().copied().fold(f32::MIN, f32::max);
        if !(hi - lo > 0.05) { continue; }
        let Some(s0) = (0..n).find(|&k| h[k] > lo + 0.05) else { continue };
        let mut up = true;
        for j in 0..n {
            let k = (s0 + j) % n;
            if up && h[k] <= lo + 0.025 { out.push((d * k as f32 / n as f32, left)); up = false; }
            else if !up && h[k] > lo + 0.05 { up = true; }
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

impl MoveClips {
    pub fn new(packs_dir: Option<PathBuf>) -> Self {
        let rx = packs_dir.map(|dir| {
            let (tx, rx) = channel();
            std::thread::Builder::new()
                .name("move-clips".into())
                .spawn(move || {
                    if let Some(l) = load(dir) {
                        tx.send(l).ok();
                    }
                })
                .ok();
            rx
        });
        Self { rx, clips: HashMap::new(), cur: None, prev: None, blend: 1.0, cur_ext144: false, prev_ext144: false, missing_logged: Vec::new(), contacts115: HashMap::new() }
    }

    fn receive(&mut self) {
        if let Some(rx) = &self.rx {
            if let Ok(l) = rx.try_recv() {
                self.clips.extend(l.clips);
                self.rx = None;
            }
        }
    }

    /// gun165 (#294): normalized phase (0..1) of the clip the body plays now (the mover's own Animation::time of a loop stays 0).
    pub fn phase165(&self) -> Option<f32> {
        let (n, t) = self.cur.as_ref()?;
        let d = self.clips.get(n.as_str())?.duration().max(1e-3);
        Some((*t / d).rem_euclid(1.0))
    }

    /// Model-space pose for `anim` (the controller's pick), cross-faded from
    /// the previous clip; None when the clip is not loaded (the caller keeps
    /// its own locomotion pose).
    pub fn pose(&mut self, body: &GpuChar, anim: &mv::Animation, speed: f32, dt: f32) -> Option<Vec<Mat4>> {
        self.receive();
        let name = anim.name.to_ascii_lowercase();
        let Some(clip) = self.clips.get(&name) else {
            if !self.clips.is_empty() && !self.missing_logged.contains(&name) {
                log::warn!("move: clip {name} not in the packfiles");
                self.missing_logged.push(name);
            }
            return None;
        };
        let d = clip.duration().max(1e-3);
        let rate = |c: &sr_anim::Anim| {
            let cs = c.root_motion_translation.length() / c.duration().max(1e-3);
            if anim.looping && cs > 0.1 && speed > 0.1 { (speed / cs).clamp(0.5, 2.0) } else { 1.0 }
        };
        let changed = self.cur.as_ref().is_none_or(|(n, _)| *n != name);
        if changed {
            self.prev = self.cur.take();
            self.prev_ext144 = self.cur_ext144; // fix144b HEAD144
            self.cur_ext144 = !anim.looping && name.contains("_getin_"); // only the car get-in clips (the one held by veh_enter)
            self.blend = 0.0;
            self.cur = Some((name.clone(), if anim.looping { 0.0 } else { anim.time }));
        }
        let r = rate(clip);
        let t_before = self.cur.as_ref().map_or(0.0, |c| c.1); // foot115
        if let Some((_, t)) = &mut self.cur {
            *t = if anim.looping { (*t + dt * r).rem_euclid(d) } else { anim.time.clamp(0.0, d) };
        }
        // foot115: a footstep each time the looping locomotion clip passes one of its own foot strikes.
        if foot115_on() {
            let gait: Option<&'static str> = if !anim.looping { None } else if name.contains("sprint") || name.contains("run") || name.contains("jog") { Some("RUN") } else if name.contains("walk") { Some("WALK") } else { None };
            let mut ev = Vec::new();
            if let Some(gait) = gait {
                if !self.contacts115.contains_key(&name) {
                    let c = foot_contacts115(clip, &body.ch.rig);
                    log::info!("foot115: {name} {:.3} s, root {:.2} m/s, foot strikes {:?} -> {:.2} steps/s at clip rate 1", d, clip.root_motion_translation.length() / d, c.iter().map(|x| (format!("{:.3}", x.0), if x.1 { 'L' } else { 'R' })).collect::<Vec<_>>(), c.len() as f32 / d);
                    self.contacts115.insert(name.clone(), c);
                }
                let t_after = self.cur.as_ref().map_or(0.0, |c| c.1);
                if !changed && dt * r < d {
                    for &(ct, left) in self.contacts115.get(&name).map(|v| v.as_slice()).unwrap_or(&[]) {
                        let hit = if t_after >= t_before { ct > t_before && ct <= t_after } else { ct > t_before || ct <= t_after };
                        if hit { ev.push((left, gait)); }
                    }
                }
            }
            for &(left, _) in &ev { // world120 (#77): non-draining strike counter for the wading splash (player55)
                STRIKES120.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                LEFT120.store(left, std::sync::atomic::Ordering::Relaxed);
            }
            if let Ok(mut g) = FOOT115.lock() {
                g.1 = Some(std::time::Instant::now()); // clips drive the body: no distance timer (also during stop / turn clips)
                if g.0.len() < 16 { g.0.extend(ev); }
            }
        }
        if let Some((pn, pt)) = &mut self.prev {
            if let Some(pc) = self.clips.get(pn.as_str()) {
                let pd = pc.duration().max(1e-3);
                // fix144b HEAD144 (#225): a caller-timed clip (getin_med held at its motion end) is not played on into its last 0.1 s
                // during the crossfade (= pelvis +0.6 m, head through the roof for 1 frame, LOOKED h2n_63 job world12 15051).
                if !(self.prev_ext144 && crate::veh_enter::head144_on()) { *pt = (*pt + dt).min(pd); }
            }
        }
        self.blend = (self.blend + dt / BLEND).min(1.0);
        let t = self.cur.as_ref().map_or(0.0, |c| c.1);
        let cur = clip.sample(&body.ch.rig, t);
        match (&self.prev, self.blend < 1.0) {
            (Some((pn, pt)), true) => match self.clips.get(pn.as_str()) {
                Some(pc) => Some(crate::entities::blend_global(&pc.sample(&body.ch.rig, *pt), &cur, self.blend)),
                None => Some(cur),
            },
            _ => {
                self.prev = None;
                Some(cur)
            }
        }
    }
}

/// play141b STEER141 (#205 driver does not turn the wheel): the retail seated steer poses (held full-lock poses, VERIFIED test
/// sr-character steer141 job front12 13513: 0.967 s static, right hand moves 0.21 m (left) / 0.32 m (right) vs gml1_dr_dr), the
/// same clips traffic_drivers blends for SR1 NPC drivers. STILWATER_STEER141=0 = old (plain gml1_dr_dr, arms never move).
pub const STEER141_CLIPS: [&str; 2] = ["gml1_dr_dr_ster_lft", "gml1_dr_dr_ster_rgt"];
pub fn steer141_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STEER141").map_or(true, |v| v.trim() != "0"))
}

impl MoveClips {
    /// pers159: a loaded clip sampled at `t` (looped), for the creator walk-style preview. None = not loaded (yet).
    pub fn sample159(&mut self, body: &GpuChar, name: &str, t: f32) -> Option<Vec<Mat4>> {
        self.receive();
        let c = self.clips.get(&name.to_ascii_lowercase())?;
        Some(c.sample(&body.ch.rig, t.rem_euclid(c.duration().max(1e-3))))
    }

    /// play141b STEER141: blend the seated driver pose `base` toward the steer-left (steer > 0, GUESSED sign = sim Controls) or
    /// steer-right pose by |steer| (0..1).
    pub fn steer141(&mut self, body: &GpuChar, base: Vec<Mat4>, steer: f32) -> Vec<Mat4> {
        self.receive();
        let st = steer.clamp(-1.0, 1.0);
        if st.abs() < 0.02 { return base; }
        let name = if st > 0.0 { STEER141_CLIPS[1] } else { STEER141_CLIPS[0] }; // coord141: USER s141 13:29 'steer left/right flipped' -> steer > 0 plays _rgt (sign VERIFIED by USER)
        let Some(c) = self.clips.get(name) else { return base };
        let t = self.cur.as_ref().map_or(0.0, |c| c.1).rem_euclid(c.duration().max(1e-3));
        let g = c.sample(&body.ch.rig, t);
        let w = st.abs();
        if g.len() == base.len() { crate::entities::blend_global(&base, &g, w * w * (3.0 - 2.0 * w)) } else { base }
    }
}

fn load(dir: PathBuf) -> Option<Loaded> {
    let t0 = std::time::Instant::now();
    let packs = match sr_formats::vpp::PackSet::open_dir(&dir) {
        Ok(p) => std::sync::Arc::new(p),
        Err(e) => {
            log::error!("move: cannot open {}: {e}", dir.display());
            return None;
        }
    };
    let assets = sr_character::Assets::from_packset(packs);
    let mut names: Vec<String> = mv::sr1::clip::all().iter().map(|c| format!("{ANIM_SET}_{c}")).collect(); // move6
    names.extend(mv::ClipSet::candidate_names(ANIM_SET));
    names.extend(CAR_ENTER_CLIPS.iter().map(|s| s.to_string()));
    names.extend(crate::veh_enter::CLIPS.iter().map(|s| s.to_string())); // veh27
    names.extend(["gml1_fl_bk_getup", "gml1_fl_fr_getup"].iter().map(|s| s.to_string())); // bike53: motorbike crash get-up (player)
    names.extend(STEER141_CLIPS.iter().map(|s| s.to_string())); // play141b STEER141
    if crate::pers159::on() { names.extend(crate::pers159::clips().iter().map(|s| s.to_string())); } // pers159: retail walk-style clips
    let mut clips = Vec::new();
    let mut info = ClipInfo::default();
    for name in names {
        let name = name.to_ascii_lowercase();
        if clips.iter().any(|(n, _): &(String, sr_anim::Anim)| *n == name) {
            continue;
        }
        if !assets.exists(&sr_character::xbox_name(&name, "anim_xbox2")) {
            continue;
        }
        match assets.anim(&name) {
            Ok(a) => {
                let d = a.duration();
                let speed = a.root_motion_translation.length() / d.max(1e-3);
                info.clips.push((name.clone(), d, speed));
                info.tracks.insert(name.clone(), motion_track(&a)); // move6
                clips.push((name, a));
            }
            Err(e) => log::warn!("move: {name}: {e}"),
        }
    }
    log::info!("move: loaded {} clips in {:.1}s", clips.len(), t0.elapsed().as_secs_f32());
    CLIP_INFO.set(info).ok();
    Some(Loaded { clips })
}

// ------------------------------------------------------------- screenshots

/// `--move-demo <state>`: synthetic input for a walk-mode screenshot. The
/// player moves to the camera's right so the body is seen from the side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveDemo {
    Idle,
    Walk,
    Run,
    Sprint,
    Crouch,
    CrouchWalk,
    Jump,
    Climb,
    Swim,
    Car,
}

impl MoveDemo {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.to_ascii_lowercase().as_str() {
            "idle" => Self::Idle,
            "walk" => Self::Walk,
            "run" => Self::Run,
            "sprint" => Self::Sprint,
            "crouch" => Self::Crouch,
            "crouchwalk" | "crouch-walk" => Self::CrouchWalk,
            "jump" => Self::Jump,
            "climb" => Self::Climb,
            "swim" => Self::Swim,
            "car" => Self::Car,
            _ => return None,
        })
    }

    /// Keys held during the demo (the crouch toggle is pressed by `run_demo`).
    pub fn keys(self) -> crate::player::WalkKeys {
        let mut k = crate::player::WalkKeys::default();
        match self {
            Self::Idle | Self::Crouch | Self::Swim | Self::Car => {}
            Self::Walk => {
                k.right = true;
                k.walk = true;
            }
            Self::Run | Self::CrouchWalk => k.right = true,
            Self::Sprint => {
                k.right = true;
                k.run = true;
            }
            Self::Jump => {
                k.right = true;
                k.jump = true;
            }
            Self::Climb => {
                // At the default spot (lc01 church) the low wall is to the left.
                k.left = true;
                k.jump = true;
            }
        }
        k
    }
}

/// After the walk-mode settle loop of a screenshot: play the demo state for
/// a moment so the shot shows it (mid-jump, mid-climb, mid-stride).
pub fn run_demo(
    demo: MoveDemo,
    player: &mut crate::player::Player,
    ents: &mut crate::entities::Entities,
    drive: &mut crate::drive::Drive,
    cam: &mut sr_render::FlyCamera,
    world: &crate::world::World,
    renderer: &mut sr_render::Renderer,
) {
    let dt = 1.0 / 30.0;
    let keys = std::collections::HashSet::new();
    if demo == MoveDemo::Car {
        // Walk in front of a demo car and get in: the entry clip plays at the door.
        for _ in 0..30 {
            drive.frame(&keys, dt, cam, player, ents, renderer);
            player.frame(&keys, dt, cam, world, renderer);
            ents.update(dt, player, renderer);
        }
        let entered = drive.enter(player, 30.0);
        log::info!("move-demo car: entered {entered}");
        for _ in 0..12 {
            drive.frame(&keys, dt, cam, player, ents, renderer);
            player.frame(&keys, dt, cam, world, renderer);
            ents.update(dt, player, renderer);
        }
        return;
    }
    player.move_demo = Some(demo);
    LEDGE_LOG.store(demo == MoveDemo::Climb, std::sync::atomic::Ordering::Relaxed);
    // Jump / climb: tap the key once (held keys would re-jump on landing).
    let frames = match demo {
        MoveDemo::Jump => 12,
        MoveDemo::Climb => 120,
        MoveDemo::Idle | MoveDemo::Swim | MoveDemo::Crouch => 45,
        _ => 50,
    };
    let crouch = matches!(demo, MoveDemo::Crouch | MoveDemo::CrouchWalk);
    let mut climb_frames = 0;
    for i in 0..frames {
        let mut k = demo.keys();
        if matches!(demo, MoveDemo::Jump) {
            k.jump = i == 0;
        }
        if matches!(demo, MoveDemo::Climb) {
            k.jump = i % 10 == 9; // run at the obstacle, jump when close
        }
        k.crouch = crouch && i == 0;
        player.move_demo_keys = Some(k);
        player.frame(&keys, dt, cam, world, renderer);
        ents.update(dt, player, renderer);
        if let Some(o) = player.move_output() {
            if i % 10 == 0 || climb_frames > 0 {
                log::info!("move-demo {demo:?} f{i}: {:?} clip {} t {:.2} pos {:?}", o.state, o.animation.name, o.animation.time, o.position);
            }
            if demo == MoveDemo::Climb
                && matches!(o.state, mv::sr1::Sr1State::Grip | mv::sr1::Sr1State::Climb)
            {
                climb_frames += 1;
                if climb_frames > 12 {
                    break;
                }
            }
        }
    }
    player.move_demo_keys = None;
    player.move_demo = None;
    if let Some(o) = player.move_output() {
        log::info!("move-demo {demo:?} done: {:?} clip {} stamina {:.2}", o.state, o.animation.name, o.stamina);
    }
}
