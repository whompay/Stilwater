// SPDX-License-Identifier: Apache-2.0
//! climb135 FENCE135 (SR1_ISSUES #49 follow-up, #80 #96 #124 #139 follower rows): party followers after the player climbed a
//! fence with the FENCE134 fence-over. The follower first walks round as before (follow125 A* / steer125, USER #124: retail
//! paths round); when he makes no progress towards the player for WAIT s while the player is past a fence the player climbed,
//! he walks to the spot where the player started the climb and climbs the SAME fence with the player's clips (grip + climb
//! up to the end of the root motion, then drops onto the far side in the air clip) - no hop, no pop.
//! Switch = STILWATER_FENCE135 (stilwater_move::sr1::fence135_on, =0 old). WAIT / ages / ranges GUESSED (retail follower
//! climbing data not decoded; retail climbs on authored climbing splines, play128).
use glam::Vec3;
use std::sync::Mutex;
use std::time::Instant;
use stilwater_move::sr1 as mv1;

/// climb135: seconds without 1 m of progress towards the player before a follower takes the fence (GUESSED).
pub const WAIT135: f32 = 2.5;
/// climb135: a crossing is used for this long after the player climbed (GUESSED).
const MAX_AGE135: f32 = 120.0;
/// climb135: followers farther than this from the crossing ignore it (GUESSED).
const RANGE135: f32 = 30.0;
/// climb135: release push (m/s) and gravity for the drop (GUESSED, same push as the player).
const G135: f32 = 9.81;

#[derive(Clone, Copy, Debug)]
pub struct Crossing {
    /// feet where the climb starts (0.35 m before the fence face)
    pub start: Vec3,
    /// fence face at feet height
    pub face: Vec3,
    /// horizontal unit vector into / over the fence
    pub into: Vec3,
    pub edge_h: f32,
    /// far-side ground point
    pub far: Vec3,
    pub at: Instant,
}

impl Crossing {
    /// signed horizontal distance past the fence face (> 0 = far side)
    fn side(&self, p: Vec3) -> f32 {
        Vec3::new(p.x - self.face.x, 0.0, p.z - self.face.z).dot(self.into)
    }
}

static CROSS: Mutex<Vec<Crossing>> = Mutex::new(Vec::new());

pub fn on() -> bool {
    mv1::fence135_on()
}

/// play136 FENCE136 (#49 FENCE135 risks): after a climb, a follow camera blocked by the fence between it and the player swings
/// round (along the fence) or, failing that, cranes up, instead of pulling in to ~0.6 m behind the head (camera_follow.rs).
/// STILWATER_FENCE136=0 = old (FENCE135).
pub fn fence136_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && !std::env::var("STILWATER_FENCE136").is_ok_and(|v| v.trim() == "0"))
}

/// The player starts a fence-over (movement.rs fence134).
pub fn crossed(start: Vec3, face: Vec3, into: Vec3, edge_h: f32, far: Vec3) {
    if !on() {
        return;
    }
    let Ok(mut c) = CROSS.lock() else { return };
    c.retain(|x| x.start.distance(start) > 1.0 && x.at.elapsed().as_secs_f32() < MAX_AGE135);
    c.push(Crossing { start, face, into, edge_h, far, at: Instant::now() });
    if c.len() > 4 {
        c.remove(0);
    }
    log::info!("fence135: player crosses a {:.2} m fence at ({:.1},{:.2},{:.1}) -> far ground ({:.1},{:.2},{:.1})", edge_h, start.x, start.y, start.z, far.x, far.y, far.z);
}

/// Per follower: (id, seconds without progress, best distance, going to the crossing).
static WAIT: Mutex<Vec<(u64, f32, f32, bool)>> = Mutex::new(Vec::new());

/// A climb in progress.
#[derive(Clone)]
struct Climb {
    id: u64,
    c: Crossing,
    band: usize,
    grip: mv1::MotionTrack,
    climb: mv1::MotionTrack,
    cut: f32,
    scale_up: f32,
    scale_fwd: f32,
    phase: u8,
    t: f32,
    drop_from: Vec3,
    vy: f32,
    pos: Vec3,
    last: usize,
}

/// One frame of a follower climb.
pub struct Step135 {
    pub pos: Vec3,
    pub yaw: f32,
    /// index into the clip list ([grip low/med/hi, climb low/med/hi, air])
    pub clip: usize,
    pub t: f32,
    /// the clip changed this frame
    pub new_clip: bool,
    pub done: bool,
}
static CLIMBS: Mutex<Vec<Climb>> = Mutex::new(Vec::new());

fn crossing_for(pos: Vec3, ppos: Vec3) -> Option<Crossing> {
    let c = CROSS.lock().ok()?;
    c.iter()
        .rev()
        .filter(|x| x.at.elapsed().as_secs_f32() < MAX_AGE135)
        .filter(|x| x.side(pos) < -0.05 && x.side(ppos) > 0.3)
        .filter(|x| Vec3::new(pos.x - x.start.x, 0.0, pos.z - x.start.z).length() < RANGE135)
        .copied()
        .next()
}

/// Follow target: Some(the crossing start) once the follower is stuck on the near side of a fence the player climbed.
pub fn goal(id: u64, name: &str, pos: Vec3, ppos: Vec3, dt: f32) -> Option<Vec3> {
    if !on() {
        return None;
    }
    let Ok(mut w) = WAIT.lock() else { return None };
    let i = match w.iter().position(|e| e.0 == id) {
        Some(i) => i,
        None => {
            w.push((id, 0.0, f32::MAX, false));
            w.len() - 1
        }
    };
    let Some(c) = crossing_for(pos, ppos) else {
        w[i] = (id, 0.0, f32::MAX, false);
        return None;
    };
    let d = Vec3::new(ppos.x - pos.x, 0.0, ppos.z - pos.z).length();
    if !w[i].3 {
        if d < w[i].2 - 1.0 {
            w[i].1 = 0.0;
            w[i].2 = d;
        } else {
            w[i].1 += dt.max(0.0);
        }
        if w[i].1 >= WAIT135 {
            w[i].3 = true;
            log::info!("fence135: {name} no way round for {WAIT135} s ({d:.1} m from the player) -> to the fence the player climbed ({:.1},{:.2},{:.1})", c.start.x, c.start.y, c.start.z);
        }
    }
    w[i].3.then_some(c.start)
}

/// Start the climb when the follower reached the crossing start (within 0.8 m). Clips: [grip low/med/hi, climb low/med/hi, air].
pub fn try_start(id: u64, name: &str, pos: Vec3, ppos: Vec3, clips: &[sr_anim::Anim]) -> bool {
    if !on() || clips.len() < 7 {
        return false;
    }
    let Some(c) = crossing_for(pos, ppos) else { return false };
    if Vec3::new(pos.x - c.start.x, 0.0, pos.z - c.start.z).length() > 0.8 || (pos.y - c.start.y).abs() > 0.5 {
        return false;
    }
    let t = mv1::Sr1Tuning::default();
    let band = if c.edge_h <= t.climb_low_max { 0 } else if c.edge_h <= t.climb_med_max { 1 } else { 2 };
    let grip = crate::movement::motion_track(&clips[band]);
    let climb = crate::movement::motion_track(&clips[3 + band]);
    let (tg, tc) = (grip.total().0, climb.total().0);
    let landing = c.face + c.into * 0.55;
    let want_fwd = Vec3::new(landing.x - c.start.x, 0.0, landing.z - c.start.z).dot(c.into).max(0.2);
    let cut = mv1::root_done135(&climb) * mv1::fence135_cut();
    let cl = Climb {
        id,
        c,
        band,
        scale_up: (c.edge_h / (tg.y + tc.y).max(0.3)).clamp(0.4, 2.5),
        scale_fwd: (want_fwd / (tg.z + tc.z).max(0.2)).clamp(0.3, 3.0),
        grip,
        climb,
        cut,
        phase: 0,
        t: 0.0,
        drop_from: c.start,
        vy: 0.0,
        pos: c.start,
        last: usize::MAX,
    };
    log::info!("fence135: {name} climbs the {:.2} m fence (band {band}, cut {cut:.2} s) at ({:.1},{:.2},{:.1})", c.edge_h, c.start.x, c.start.y, c.start.z);
    if let Ok(mut v) = CLIMBS.lock() {
        v.retain(|x| x.id != id);
        v.push(cl);
    }
    if let Ok(mut w) = WAIT.lock() {
        w.retain(|e| e.0 != id);
    }
    true
}

/// One step of a follower's climb -> (position, yaw, clip index into the clip list, clip time, finished).
pub fn step(id: u64, dt: f32) -> Option<Step135> {
    let Ok(mut v) = CLIMBS.lock() else { return None };
    let i = v.iter().position(|x| x.id == id)?;
    let k = &mut v[i];
    let dt = dt.max(0.0);
    k.t += dt;
    let yaw = k.c.into.x.atan2(k.c.into.z);
    let place = |k: &Climb, local: Vec3| k.c.start + k.c.into * (local.z * k.scale_fwd) + Vec3::Y * (local.y * k.scale_up);
    let out = match k.phase {
        0 => {
            let local = k.grip.sample(k.t).0;
            k.pos = place(k, local);
            let r = (k.pos, yaw, k.band, k.t, false);
            if k.t >= k.grip.duration {
                k.phase = 1;
                k.t = 0.0;
            }
            r
        }
        1 => {
            let local = k.grip.total().0 + k.climb.sample(k.t).0;
            k.pos = place(k, local);
            let r = (k.pos, yaw, 3 + k.band, k.t, false);
            if k.t >= k.cut {
                k.phase = 2;
                k.t = 0.0;
                k.drop_from = k.pos;
                k.vy = 0.0;
            }
            r
        }
        _ => {
            k.vy -= G135 * dt;
            let mut p = k.pos + k.c.into * (mv1::FENCE135_PUSH * dt) + Vec3::Y * (k.vy * dt);
            let done = p.y <= k.c.far.y;
            if done {
                p.y = k.c.far.y;
            }
            k.pos = p;
            (p, yaw, 6, k.t, done)
        }
    };
    let new_clip = k.last != out.2;
    k.last = out.2;
    if out.4 {
        log::info!("fence135: follower {id} over the fence, down at ({:.1},{:.2},{:.1}) after a {:.2} m drop", out.0.x, out.0.y, out.0.z, k.drop_from.y - out.0.y);
        v.remove(i);
    }
    Some(Step135 { pos: out.0, yaw: out.1, clip: out.2, t: out.3, new_clip, done: out.4 })
}
