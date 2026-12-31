// SPDX-License-Identifier: Apache-2.0
// sr2rig43: new file - Saints Row 2 CAR enter / seated / exit poses on the SR2 rig.
//!
//! Retail clips (anims.vpp_pc, names VERIFIED present + parse on sr2_main_rig 47-52 tracks, probe
//! job qa19_4631 -> _engine_scratch/s43/sr2/sr2rig43/car_clips.txt). `L` = driver side (car
//! -X, the `driver` point), `R` = passenger side (+X, `passenger_1`):
//! - `AUTO_EntrL_opn` / `EntrR_opn` (0.97 s): standing, open the door. Ends in the exact start
//!   pose of the Entr clips (pelvis 0.05,0.94,-0.11 both), zero root motion.
//! - `AUTO_EntrL_{Low,Med,Hi,Trck}` / `EntrR_*` (1.33 s; Trck 0.77 s): get in. Header root motion
//!   T = (+-0.68, seat height, 1.01), yaw 53 deg (Trck 64): the ped starts 1.22 m to the side of
//!   the seat at the same z, facing the car diagonally forward, and ends with the Pelvis on the
//!   seat (clip origin). Seat heights from T.y: Low 0.44, Med 0.65, Hi 0.91, Trck 0.60.
//! - `AUTO_Drv` (driver seated, 10.5 s loop), `AUTO_Drv_Ster_Lft/Rgt`, `AUTO_Drv_RV`,
//!   `AUTO_Drv_Idle_A`; passenger `AUTO_RideR` (10.5 s).
//! - `AUTO_RideL_Close` / `RideR_Close` (1.17 s, seated): pull the door shut (outer hand reaches
//!   out 0.55 m at mid clip). Using RideL_Close for the DRIVER is GUESSED (name says RideL).
//! - `AUTO_ExtL_{Low,Med,Hi}` / `ExtR_*` (0.9-1.17 s): get out, opens the door itself; ends
//!   standing (pelvis y 0.95) at T = (-+1.08, -seat height, 0.12) turned away from the car.
//! FRAME (VERIFIED): seated clips put the Pelvis at the clip origin facing +Z (same as the rider
//! clips): ped_world = car_world * T(seat point) * pose.root. Root motion is applied linearly in
//! time + the rider ground rule (feet on the ground or pelvis on the seat), GUESSED.
//! DOOR (GUESSED, no door-sync markers seen yet): opens with the opn clip (smoothstep), stays
//! open while getting in, closes over 30..70% of the Close clip; on exit opens over the first
//! 35% of the Ext clip and is left OPEN (door01 stays 1 after done; caller closes / leaves it).

use glam::{Mat4, Quat, Vec3};

use crate::rig::Rig;
use crate::sr2_pose::{SR2_BLEND_SECS, Sr2Clip, blend_local, global_from_local, skin_matrices, skin_matrices_mirror_x};

/// Entry / exit clip set by seat height.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sr2CarSize {
    /// sports cars (seat ~0.44 m above ground).
    Low,
    /// sedans (~0.65 m).
    Med,
    /// SUVs / vans (~0.91 m).
    Hi,
    /// pickups (~0.60 m, step-up entry; no Ext clip -> Med exit).
    Trck,
}

impl Sr2CarSize {
    pub fn suffix(self) -> &'static str {
        match self {
            Sr2CarSize::Low => "Low",
            Sr2CarSize::Med => "Med",
            Sr2CarSize::Hi => "Hi",
            Sr2CarSize::Trck => "Trck",
        }
    }
    /// Nearest retail seat height (Low 0.44 / Med 0.65 / Hi 0.91). Trck only on request.
    pub fn for_seat_height(h: f32) -> Sr2CarSize {
        if h < 0.545 {
            Sr2CarSize::Low
        } else if h < 0.78 {
            Sr2CarSize::Med
        } else {
            Sr2CarSize::Hi
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sr2CarClip {
    OpenL, OpenR, EnterL, EnterR, CloseL, CloseR, ExitL, ExitR, Drive, SteerL, SteerR, Reverse, IdleDrive, RideR,
    /// sr2anim43: rear-left passenger seated loop (AUTO_RideL).
    RideL,
}

impl Sr2CarClip {
    pub const ALL: [Sr2CarClip; 15] = [
        Sr2CarClip::OpenL, Sr2CarClip::OpenR, Sr2CarClip::EnterL, Sr2CarClip::EnterR, Sr2CarClip::CloseL, Sr2CarClip::CloseR,
        Sr2CarClip::ExitL, Sr2CarClip::ExitR, Sr2CarClip::Drive, Sr2CarClip::SteerL, Sr2CarClip::SteerR, Sr2CarClip::Reverse,
        Sr2CarClip::IdleDrive, Sr2CarClip::RideR, Sr2CarClip::RideL, // coord44: finish sr2anim43 half edit
    ];
    fn idx(self) -> usize {
        Sr2CarClip::ALL.iter().position(|&c| c == self).unwrap()
    }
}

/// Retail names tried in order for `clip` (lower case, no extension).
pub fn car_clip_names(size: Sr2CarSize, clip: Sr2CarClip) -> Vec<String> {
    use Sr2CarClip::*;
    let s = size.suffix();
    let ext = if size == Sr2CarSize::Trck { "Med" } else { s };
    let v: Vec<String> = match clip {
        OpenL => vec!["AUTO_EntrL_opn".into()],
        OpenR => vec!["AUTO_EntrR_opn".into()],
        EnterL => vec![format!("AUTO_EntrL_{s}"), "AUTO_EntrL_Med".into()],
        EnterR => vec![format!("AUTO_EntrR_{s}"), "AUTO_EntrR_Med".into()],
        CloseL => vec!["AUTO_RideL_Close".into()],
        CloseR => vec!["AUTO_RideR_Close".into()],
        ExitL => vec![format!("AUTO_ExtL_{ext}"), "AUTO_ExtL_Med".into()],
        ExitR => vec![format!("AUTO_ExtR_{ext}"), "AUTO_ExtR_Med".into()],
        Drive => vec!["AUTO_Drv".into()],
        SteerL => vec!["AUTO_Drv_Ster_Lft".into()],
        SteerR => vec!["AUTO_Drv_Ster_Rgt".into()],
        Reverse => vec!["AUTO_Drv_RV".into()],
        IdleDrive => vec!["AUTO_Drv_Idle_A".into()],
        RideR => vec!["AUTO_RideR".into()],
        RideL => vec!["AUTO_RideL".into(), "AUTO_RideR".into()], // coord44: fallback RideR if retail lacks RideL
    };
    v.into_iter().map(|n| n.to_ascii_lowercase()).collect()
}

/// Loaded car clips for one size (load once per size, share between peds).
#[derive(Debug, Clone)]
pub struct Sr2CarClips {
    pub size: Sr2CarSize,
    pub clips: Vec<Option<Sr2Clip>>,
    pub names: Vec<String>,
}

impl Sr2CarClips {
    /// `get(name)` -> `.anim_pc` bytes (name lower case, no extension; look up case-insensitively).
    pub fn load(rig: &Rig, size: Sr2CarSize, mut get: impl FnMut(&str) -> Option<Vec<u8>>) -> Sr2CarClips {
        let (mut clips, mut names) = (Vec::new(), Vec::new());
        for c in Sr2CarClip::ALL {
            let f = car_clip_names(size, c).into_iter().find_map(|n| {
                let d = get(&n)?;
                let k = Sr2Clip::parse(&n, &d, rig).ok().filter(|k| k.anim.ticks > 0 && k.mapped >= 30)?;
                Some((n, k))
            });
            names.push(f.as_ref().map_or(String::new(), |x| x.0.clone()));
            clips.push(f.map(|x| x.1));
        }
        Sr2CarClips { size, clips, names }
    }
    pub fn get(&self, c: Sr2CarClip) -> Option<&Sr2Clip> {
        self.clips[c.idx()].as_ref()
    }
    /// Number found (14 = complete).
    pub fn found(&self) -> usize {
        self.clips.iter().filter(|c| c.is_some()).count()
    }
    /// Seat height (m above ground) the entry clip was made for (header T.y).
    pub fn seat_height(&self) -> f32 {
        self.get(Sr2CarClip::EnterL).map_or(0.65, |k| k.anim.root_motion_translation.y)
    }
}

/// Seat point + seat height above the ground of an SR2 car (`driver` / `passenger_1` point in
/// car space; ground = lowest wheel centre - `tire_radius`, stock vcomp tire 0.317). VERIFIED
/// point names (taxi driver (-0.478,-0.234,0.384)).
pub fn sr2_car_seat(v: &sr_formats::sr2_vehicle::Sr2Vehicle, passenger: bool, tire_radius: f32) -> Option<(Vec3, f32)> {
    let p = v.point(if passenger { "passenger_1" } else { "driver" })?;
    let seat = Vec3::from(p.pos);
    let ground = v.wheels.iter().map(|w| w.pos[1]).fold(f32::INFINITY, f32::min) - tire_radius;
    let h = if ground.is_finite() { seat.y - ground } else { 0.65 };
    Some((seat, h))
}

/// Car-ride state of one ped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sr2CarRideState {
    OpenDoor,
    GetIn,
    CloseDoor,
    Seated,
    GetOut,
    /// Standing next to the car (exit finished).
    Out,
}

/// One pose step.
#[derive(Debug, Clone)]
pub struct Sr2CarRidePose {
    pub local: Vec<(Quat, Vec3)>,
    /// Ped root relative to the seat frame (identity while seated).
    pub root: Mat4,
    /// Door opening 0 (shut) .. 1 (fully open) for this ped's door (feed Sr2Hinge::transform).
    pub door01: f32,
    pub state: Sr2CarRideState,
}

/// Per-ped playback: `Sr2CarRider::enter(passenger)` then `update(..)` each frame (any FPS);
/// `exit()` starts the get-out; state `Out` = done (switch the ped to on-foot at
/// `car_world * T(seat) * root`).
#[derive(Debug, Clone)]
pub struct Sr2CarRider {
    pub passenger: bool,
    pub state: Sr2CarRideState,
    pub phase: f32,
    pub loop_t: f32,
    /// Real seat height above ground of this car (m; e.g. from [`sr2_car_seat`]); None = the
    /// clip's own. Keeps the feet on the ground when the car's seat differs from the clip's.
    pub seat_height: Option<f32>,
    door: f32,
    from: Option<(Vec<(Quat, Vec3)>, Mat4)>,
    fade: f32,
    last: Option<(Vec<(Quat, Vec3)>, Mat4)>,
    /// sr2anim45: car-jack victim clip (AUTO_ExtL_Extctd_Pull) played instead of the plain exit.
    jack: Option<Sr2Clip>,
}

impl Sr2CarRider {
    /// Start entering from outside (door shut).
    pub fn enter(passenger: bool) -> Sr2CarRider {
        Sr2CarRider { passenger, state: Sr2CarRideState::OpenDoor, phase: 0.0, loop_t: 0.0, seat_height: None, door: 0.0, from: None, fade: 1.0, last: None, jack: None }
    }
    /// Already seated (spawned in the car).
    pub fn seated(passenger: bool) -> Sr2CarRider {
        Sr2CarRider { state: Sr2CarRideState::Seated, ..Sr2CarRider::enter(passenger) }
    }
    /// Start getting out (from any in-car state).
    pub fn exit(&mut self) {
        if !matches!(self.state, Sr2CarRideState::GetOut | Sr2CarRideState::Out) {
            self.go(Sr2CarRideState::GetOut);
        }
    }
    /// sr2anim45: get pulled out by a car-jacker with the retail victim clip `clip`
    /// (anim_auto.xtbl 'Exit Left Extracted Pull' = AUTO_ExtL_Extctd_Pull, VERIFIED row). The
    /// victim ends sitting on the ground beside the door (state `Out`).
    pub fn exit_jacked(&mut self, clip: Sr2Clip) {
        self.jack = Some(clip);
        self.go(Sr2CarRideState::GetOut);
    }
    /// sr2anim45: playing the jack clip.
    pub fn jacked(&self) -> bool {
        self.jack.is_some()
    }
    fn go(&mut self, s: Sr2CarRideState) {
        self.from = self.last.clone();
        self.fade = if self.from.is_some() { 0.0 } else { 1.0 };
        self.state = s;
        self.phase = 0.0;
    }
    pub fn door01(&self) -> f32 {
        self.door
    }

    /// Advance by `dt`; `steer` -1 (left) .. 1 (right), `speed` m/s (negative = reversing).
    pub fn update(&mut self, set: &Sr2CarClips, rig: &Rig, steer: f32, speed: f32, dt: f32) -> Sr2CarRidePose {
        use Sr2CarClip::*;
        use Sr2CarRideState as S;
        let dt = dt.max(0.0);
        self.loop_t += dt;
        let p = self.passenger;
        let side = |l: Sr2CarClip, r: Sr2CarClip| if p { r } else { l };
        let bind = || rig.bones.iter().map(|b| (Quat::IDENTITY, b.local_offset)).collect::<Vec<_>>();
        // one-shot clip: advance phase, return (pose, finished)
        let step = |me: &mut Self, c: Sr2CarClip| -> (Vec<(Quat, Vec3)>, bool, Option<Sr2Clip>) {
            match set.get(c) {
                Some(k) => {
                    me.phase = (me.phase + dt / k.duration().max(1e-3)).min(1.0);
                    (k.sample_local_trs(rig, me.phase * k.duration() * 0.999), me.phase >= 1.0, Some(k.clone()))
                }
                None => {
                    me.phase = 1.0;
                    (bind(), true, None)
                }
            }
        };
        let enter = set.get(side(EnterL, EnterR));
        let start_root = enter.map_or(Mat4::IDENTITY, |k| ride_root(k, 0.0, true));
        let (pose, mut root) = match self.state {
            S::OpenDoor => {
                let (pose, done, _) = step(self, side(OpenL, OpenR));
                self.door = smooth(self.phase);
                if done { self.go(S::GetIn) }
                (pose, start_root)
            }
            S::GetIn => {
                let (pose, done, k) = step(self, side(EnterL, EnterR));
                self.door = 1.0;
                let r = k.as_ref().map_or(Mat4::IDENTITY, |k| ride_root(k, self.phase, true));
                if done { self.go(S::CloseDoor) }
                (pose, r)
            }
            S::CloseDoor => {
                let (pose, done, _) = step(self, side(CloseL, CloseR));
                self.door = 1.0 - smooth(((self.phase - 0.3) / 0.4).clamp(0.0, 1.0));
                if done { self.go(S::Seated) }
                (pose, Mat4::IDENTITY)
            }
            S::Seated => {
                self.door = 0.0;
                (self.seated_pose(set, rig, steer, speed), Mat4::IDENTITY)
            }
            S::GetOut if self.jack.is_some() => { // sr2anim45
                let k = self.jack.clone().unwrap();
                self.phase = (self.phase + dt / k.duration().max(1e-3)).min(1.0);
                let pose = k.sample_local_trs(rig, self.phase * k.duration() * 0.999);
                self.door = self.door.max(smooth((self.phase / 0.3).clamp(0.0, 1.0)));
                let r = jack_root(&k, self.phase);
                if self.phase >= 1.0 { self.go(S::Out) }
                (pose, r)
            }
            S::Out if self.jack.is_some() => {
                let k = self.jack.clone().unwrap();
                (k.sample_local_trs(rig, k.duration() * 0.999), jack_root(&k, 1.0))
            }
            S::GetOut => {
                let (pose, done, k) = step(self, side(ExitL, ExitR));
                self.door = self.door.max(smooth((self.phase / 0.35).clamp(0.0, 1.0)));
                let r = k.as_ref().map_or(Mat4::IDENTITY, |k| ride_root(k, self.phase, false));
                if done { self.go(S::Out) }
                (pose, r)
            }
            S::Out => {
                let k = set.get(side(ExitL, ExitR));
                let pose = k.map_or_else(bind, |k| k.sample_local_trs(rig, k.duration() * 0.999));
                (pose, k.map_or(Mat4::IDENTITY, |k| ride_root(k, 1.0, false)))
            }
        };
        // ground rule (as sr2_rider): lowest foot on the ground or pelvis on the seat, whichever
        // is higher, while the root is moving between ground and seat.
        if let Some(k) = self.jack.as_ref().filter(|_| matches!(self.state, S::GetOut | S::Out)) {
            // sr2anim45: jack ground rule - the root sinks from the seat to the ground with the
            // pull progress; the lowest point (feet or seat bones) never goes below the ground.
            let g = global_from_local(rig, &pose);
            let y = |n: &str| rig.find(n).map(|i| g[i].w_axis.y);
            let sh = self.seat_height.unwrap_or(set.seat_height());
            let prog = if self.state == S::Out { 1.0 } else { jack_progress(k, self.phase) };
            if let (Some(pel), Some(lf), Some(rf)) = (y("Pelvis"), y("L-Foot"), y("R-Foot")) {
                let low = (lf.min(rf) - crate::sr2_rider::SR2_RIDER_ANKLE).min(pel - 0.12);
                root.w_axis.y = (-sh - low).max(-sh * prog).min(0.0);
            }
        } else if matches!(self.state, S::OpenDoor | S::GetIn | S::GetOut | S::Out) || root != Mat4::IDENTITY {
            let g = global_from_local(rig, &pose);
            let y = |n: &str| rig.find(n).map(|i| g[i].w_axis.y);
            if let (Some(pel), Some(lf), Some(rf)) = (y("Pelvis"), y("L-Foot"), y("R-Foot")) {
                let foot = lf.min(rf) - crate::sr2_rider::SR2_RIDER_ANKLE;
                root.w_axis.y = (-self.seat_height.unwrap_or(set.seat_height()) - foot).max(-pel);
                // veh156 VEXIT156 (#224 'NPC stands up inside the car, sits down again, then gets out', s156 job 14201: SR2 traffic
                // driver exit root height 0 -> -0.63 -> -1.39 -> -1.04 -> end = up, down, up): while getting out the body only goes
                // DOWN from the seat to its end height (the same rule on the clip's last frame), never below it, never back up.
                if vexit156() && matches!(self.state, S::GetOut | S::Out) && let Some(k) = set.get(side(ExitL, ExitR)) {
                    let ge = global_from_local(rig, &k.sample_local_trs(rig, k.duration() * 0.999));
                    let ye = |n: &str| rig.find(n).map(|i| ge[i].w_axis.y);
                    if let (Some(pe), Some(le), Some(re)) = (ye("Pelvis"), ye("L-Foot"), ye("R-Foot")) {
                        let end = (-self.seat_height.unwrap_or(set.seat_height()) - (le.min(re) - crate::sr2_rider::SR2_RIDER_ANKLE)).max(-pe);
                        let prev = if self.state == S::GetOut && self.phase > 0.0 { self.last.as_ref().map_or(0.0, |l| l.1.w_axis.y) } else { 0.0 };
                        root.w_axis.y = root.w_axis.y.min(prev).max(end.min(0.0));
                    }
                }
            }
        }
        self.fade = (self.fade + dt / SR2_BLEND_SECS).min(1.0);
        let (pose, root) = match &self.from {
            Some((fp, fr)) if self.fade < 1.0 => {
                let w = smooth(self.fade);
                let (fs, fq, ft) = fr.to_scale_rotation_translation();
                let (_, q, t) = root.to_scale_rotation_translation();
                (blend_local(fp, &pose, w), Mat4::from_scale_rotation_translation(fs, fq.slerp(q, w), ft.lerp(t, w)))
            }
            _ => {
                self.from = None;
                (pose, root)
            }
        };
        self.last = Some((pose.clone(), root));
        Sr2CarRidePose { local: pose, root, door01: self.door, state: self.state }
    }

    /// `update` then the skinning palette (rig space). Returns (palette, root, door01, state).
    pub fn palette(&mut self, set: &Sr2CarClips, rig: &Rig, steer: f32, speed: f32, dt: f32, mirror_x: bool) -> (Vec<Mat4>, Mat4, f32, Sr2CarRideState) {
        let p = self.update(set, rig, steer, speed, dt);
        let g = global_from_local(rig, &p.local);
        let pal = if mirror_x { skin_matrices_mirror_x(rig, &g) } else { skin_matrices(rig, &g) };
        (pal, p.root, p.door01, p.state)
    }

    /// sr2anim43: root for an X-mirrored engine mesh: S*root*S, S = scale(-1,1,1).
    /// Use with palette(.., mirror_x=true) and seat (-x,y,z): model = car_world * T(seat_m) * mirror_root_x(root).
    pub fn mirror_root_x(root: Mat4) -> Mat4 {
        let s = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        s * root * s
    }

    fn sample_loop(&self, set: &Sr2CarClips, rig: &Rig, c: Sr2CarClip) -> Option<Vec<(Quat, Vec3)>> {
        let k = set.get(c)?;
        Some(k.sample_local_trs(rig, self.loop_t.rem_euclid(k.duration().max(1e-3))))
    }

    fn seated_pose(&self, set: &Sr2CarClips, rig: &Rig, steer: f32, speed: f32) -> Vec<(Quat, Vec3)> {
        use Sr2CarClip::*;
        let bind = || rig.bones.iter().map(|b| (Quat::IDENTITY, b.local_offset)).collect::<Vec<_>>();
        if self.passenger {
            return self.sample_loop(set, rig, RideR).unwrap_or_else(bind);
        }
        let mut pose = self.sample_loop(set, rig, Drive).unwrap_or_else(bind);
        if speed < -0.3 {
            if let Some(r) = self.sample_loop(set, rig, Reverse) {
                pose = blend_local(&pose, &r, smooth(((-0.3 - speed) / 0.7).clamp(0.0, 1.0)));
            }
        }
        let s = steer.clamp(-1.0, 1.0);
        if s.abs() > 1e-3 {
            if let Some(t) = self.sample_loop(set, rig, if s < 0.0 { SteerL } else { SteerR }) {
                pose = blend_local(&pose, &t, s.abs());
            }
        }
        pose
    }
}

/// sr2anim45: share of the jack clip's root motion done at `phase` (GUESSED curve: the anim_pc
/// has only the total T; the pose stays seated for the first ~35% while the jacker opens the door
/// and grabs, the body is lifted at 50-80% and lands at ~92% - read off the local pelvis/feet).
pub fn jack_progress(k: &Sr2Clip, phase: f32) -> f32 {
    let short = k.duration() < 1.5; // _Trck: 1.03 s, lifted from 30%
    let (a, b) = if short { (0.28, 0.95) } else { (0.36, 0.9) };
    smooth(((phase - a) / (b - a)).clamp(0.0, 1.0))
}

fn jack_root(k: &Sr2Clip, phase: f32) -> Mat4 {
    let p = jack_progress(k, phase);
    Mat4::from_rotation_translation(Quat::IDENTITY.slerp(k.anim.root_motion_rotation, p), k.anim.root_motion_translation * p)
}

/// enter87: use the clip's per-key root motion curve (SR2 anim_pc footer track, look71 VERIFIED: starts at 0 and ends at
/// the header root_motion_translation) instead of a linear slide. Set by the game (STILWATER_ENTER87, default ON there).
pub static ROOT_CURVE87: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// enter92: STILWATER_ENTER92 (default ON, =0 old): root curve uses the footer's yaw keys + its own frame (see root_at87).
/// veh156 VEXIT156: SR2 car exit body height only goes down (seat -> end height). STILWATER_VEXIT156=0 = old.
pub fn vexit156() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_VEXIT156").map_or(true, |v| v.trim() != "0"))
}

pub fn root_rot92() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ENTER92").map_or(true, |v| v.trim() != "0"))
}

/// enter87: clip root transform at `phase` (0..1) in the clip's start frame: (rotation, translation). Translation from the
/// footer root curve when present (ROOT_CURVE87), rotation by the same share of the total move (GUESSED: no rotation curve
/// in the file). Falls back to the old linear T * phase.
pub fn root_at87(k: &Sr2Clip, phase: f32) -> Mat4 {
    let t = k.anim.root_motion_translation;
    let q = k.anim.root_motion_rotation;
    let phase = phase.clamp(0.0, 1.0);
    // enter92: the footer track is the root's own path: yaw keys + positions in ONE fixed frame (not the clip start frame: AUTO_EntrL_*
    // starts at yaw 53 and ends at 0, so its positions are in the end/seat-aligned frame). Root at phase relative to the start =
    // M(0)^-1 * M(t), M = (yaw key, position key). VERIFIED: M(0)^-1 * M(end) = header (R, T) for EntrL_Med/ExtL_Med/Extct_Pull.
    // The old reading (positions as start-frame, yaw by distance share) put the enter start 0.7 m forward into the door swing.
    if ROOT_CURVE87.load(std::sync::atomic::Ordering::Relaxed)
        && root_rot92()
        && let Some(m) = k.anim.motion.as_ref().filter(|m| m.rotations.len() >= 1 && m.positions.len() >= 2)
    {
        let tick = phase * k.duration() * crate::anim::TICKS_PER_SECOND;
        let at = |tk: f32| -> Option<Mat4> { Some(Mat4::from_rotation_translation(m.rotation_at(tk)?, m.position_at(tk)?)) };
        if let (Some(a), Some(b)) = (at(0.0), at(tick)) {
            return a.inverse() * b;
        }
    }
    if ROOT_CURVE87.load(std::sync::atomic::Ordering::Relaxed)
        && let Some(c) = k.anim.motion.as_ref().and_then(|m| m.position_at(phase * k.duration() * crate::anim::TICKS_PER_SECOND))
    {
        let s = if t.length_squared() > 0.0025 { (c.dot(t) / t.length_squared()).clamp(0.0, 1.0) } else { phase };
        return Mat4::from_rotation_translation(Quat::IDENTITY.slerp(q, s), c);
    }
    Mat4::from_rotation_translation(Quat::IDENTITY.slerp(q, phase), t * phase)
}

/// Enter: the ped starts `T` (header root motion) away from the seat and ends on it; exit: starts
/// on the seat, ends `T` away. Linear in phase (GUESSED); enter87: root curve (root_at87).
fn ride_root(k: &Sr2Clip, phase: f32, enter: bool) -> Mat4 {
    if ROOT_CURVE87.load(std::sync::atomic::Ordering::Relaxed) && k.anim.motion.is_some() { // enter87
        let m = root_at87(k, phase);
        return if enter { root_at87(k, 1.0).inverse() * m } else { m };
    }
    let t = k.anim.root_motion_translation;
    let q = k.anim.root_motion_rotation;
    if enter {
        let r = Quat::IDENTITY.slerp(q, 1.0 - phase).inverse();
        Mat4::from_rotation_translation(r, -(r * (t * (1.0 - phase))))
    } else {
        Mat4::from_rotation_translation(Quat::IDENTITY.slerp(q, phase), t * phase)
    }
}

fn smooth(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sr2_anim::parse_sr2_rig;
    use std::path::PathBuf;

    fn scratch() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch")
    }
    fn rig() -> Rig {
        parse_sr2_rig(&std::fs::read(scratch().join("s37/sr2/sr2_main_rig.rig_pc")).unwrap()).unwrap()
    }
    fn loader() -> impl FnMut(&str) -> Option<Vec<u8>> {
        let mut idx = std::collections::HashMap::new();
        for e in std::fs::read_dir(scratch().join("s36/sr2/anims_all")).unwrap() {
            let p = e.unwrap().path();
            idx.insert(p.file_stem().unwrap().to_string_lossy().to_ascii_lowercase(), p);
        }
        move |n: &str| idx.get(&n.to_ascii_lowercase()).and_then(|p| std::fs::read(p).ok())
    }
    fn world(rig: &Rig, p: &Sr2CarRidePose, bone: &str) -> Vec3 {
        p.root.transform_point3(global_from_local(rig, &p.local)[rig.find(bone).unwrap()].w_axis.truncate())
    }

    /// sr2rig43: all sizes load 14/14; enter starts standing on the ground on the correct side
    /// and ends seated with the door shut; exit ends standing on the side with the door open.
    #[test]
    fn sr2anim43_mirror_root_x() { // sr2anim43
        let r = Mat4::from_rotation_translation(Quat::from_rotation_y(0.7), Vec3::new(0.5, 0.2, -0.3));
        let m = Sr2CarRider::mirror_root_x(r);
        let p = Vec3::new(0.3, 0.1, 0.4);
        let s = Vec3::new(-1.0, 1.0, 1.0);
        // mirrored root of mirrored point == mirror of root of point
        assert!((m.transform_point3(p * s) - r.transform_point3(p) * s).length() < 1e-5);
        assert!(Sr2CarRider::mirror_root_x(m).abs_diff_eq(r, 1e-5));
    }

    #[test]
    fn sr2rig43_car_enter_exit() {
        let rig = rig();
        for size in [Sr2CarSize::Low, Sr2CarSize::Med, Sr2CarSize::Hi, Sr2CarSize::Trck] {
            let set = Sr2CarClips::load(&rig, size, loader());
            eprintln!("sr2rig43: {size:?} {}/14 seat {:.2} {:?}", set.found(), set.seat_height(), set.names);
            assert!(set.found() >= 14, "{size:?}"); // coord44: 15 with RideL
            for passenger in [false, true] {
                let sx = if passenger { 1.0 } else { -1.0 };
                let mut r = Sr2CarRider::enter(passenger);
                let p0 = r.update(&set, &rig, 0.0, 0.0, 0.0);
                let pel0 = world(&rig, &p0, "Pelvis");
                let foot0 = world(&rig, &p0, "L-Foot").y.min(world(&rig, &p0, "R-Foot").y);
                eprintln!("sr2rig43:   {size:?} pass {passenger} start pelvis {pel0} foot {foot0:.2}");
                assert!(pel0.x * sx > 0.8 && pel0.x * sx < 1.6, "side {pel0}");
                assert!((foot0 - crate::sr2_rider::SR2_RIDER_ANKLE + set.seat_height()).abs() < 0.08, "feet on ground {foot0}");
                let (mut t, mut door_max, mut last_door) = (0.0, 0.0f32, 0.0f32);
                while r.state != Sr2CarRideState::Seated && t < 10.0 {
                    let p = r.update(&set, &rig, 0.0, 0.0, 1.0 / 60.0);
                    door_max = door_max.max(p.door01);
                    last_door = p.door01;
                    t += 1.0 / 60.0;
                }
                assert!(r.state == Sr2CarRideState::Seated && door_max > 0.99 && last_door < 0.01, "{t} {door_max} {last_door}");
                for _ in 0..30 { r.update(&set, &rig, 0.5, 5.0, 1.0 / 60.0); }
                let ps = r.update(&set, &rig, 0.0, 5.0, 1.0 / 60.0);
                assert!(world(&rig, &ps, "Pelvis").length() < 0.05);
                r.exit();
                let mut t2 = 0.0;
                while r.state != Sr2CarRideState::Out && t2 < 10.0 {
                    r.update(&set, &rig, 0.0, 0.0, 1.0 / 144.0);
                    t2 += 1.0 / 144.0;
                }
                let pe = r.update(&set, &rig, 0.0, 0.0, 1.0 / 144.0);
                let pel = world(&rig, &pe, "Pelvis");
                eprintln!("sr2rig43:   {size:?} pass {passenger} enter {t:.2}s exit {t2:.2}s end pelvis {pel} door {:.2}", pe.door01);
                assert!(r.state == Sr2CarRideState::Out && pe.door01 > 0.99);
                assert!(pel.x * sx > 0.7 && (pel.y + set.seat_height() - 0.95).abs() < 0.15, "exit {pel}");
            }
        }
    }

    /// sr2rig43: same timing at 30 and 144 FPS.
    #[test]
    fn sr2rig43_car_fps_independent() {
        let rig = rig();
        let set = Sr2CarClips::load(&rig, Sr2CarSize::Med, loader());
        let run = |fps: f32| {
            let mut r = Sr2CarRider::enter(false);
            let mut t = 0.0;
            while r.state != Sr2CarRideState::Seated && t < 10.0 {
                r.update(&set, &rig, 0.0, 0.0, 1.0 / fps);
                t += 1.0 / fps;
            }
            t
        };
        let (a, b) = (run(30.0), run(144.0));
        eprintln!("sr2rig43: enter time 30fps {a:.3} 144fps {b:.3}");
        assert!((a - b).abs() < 0.12);
    }

    /// sr2rig43: dump a Med driver enter -> seated -> exit timeline (16 frames) for the stick
    /// figure sheet (_agents/qa19/sr2rig43_render_car.py).
    #[test]
    #[ignore]
    fn sr2rig43_dump_car() {
        let rig = rig();
        let out = scratch().join("s43/sr2/sr2rig43");
        std::fs::create_dir_all(&out).unwrap();
        for (size, passenger, tag) in [(Sr2CarSize::Med, false, "med_drv"), (Sr2CarSize::Med, true, "med_pass"), (Sr2CarSize::Low, false, "low_drv"), (Sr2CarSize::Hi, false, "hi_drv")] {
            let set = Sr2CarClips::load(&rig, size, loader());
            let mut s = format!("# seat_height {}\n", set.seat_height());
            let mut r = Sr2CarRider::enter(passenger);
            let dt = 1.0 / 60.0;
            let (mut t, mut fi, mut next) = (0.0f32, 0, 0.0f32);
            let mut exited = false;
            while fi < 16 && t < 20.0 {
                if !exited && r.state == Sr2CarRideState::Seated && t > 4.2 { r.exit(); exited = true; }
                let p = r.update(&set, &rig, 0.0, 0.0, dt);
                t += dt;
                if t >= next {
                    let g = global_from_local(&rig, &p.local);
                    s += &format!("# frame {fi} t {t:.2} state {:?} door {:.2}\n", p.state, p.door01);
                    for (i, b) in rig.bones.iter().enumerate().take(rig.main_bone_count) {
                        let w = p.root.transform_point3(g[i].w_axis.truncate());
                        s += &format!("{fi} {i} {} {:.4} {:.4} {:.4}\n", b.parent.map_or(-1, |q| q as i32), w.x, w.y, w.z);
                    }
                    fi += 1;
                    next += 0.38;
                }
            }
            std::fs::write(out.join(format!("car_{tag}.txt")), s).unwrap();
        }
    }
    /// sr2anim45: jacked driver: seated for the first third, ends on the ground ~2.9 m out of the
    /// driver door (-X, rig space), same result at 30 and 144 FPS.
    #[test]
    fn sr2anim45_jacked_driver() { // sr2anim45
        let rig = rig();
        let set = Sr2CarClips::load(&rig, Sr2CarSize::Med, loader());
        let mut get = loader();
        let k = Sr2Clip::parse("auto_extl_extctd_pull", &get("auto_extl_extctd_pull").unwrap(), &rig).unwrap();
        let run = |fps: f32| {
            let mut r = Sr2CarRider::seated(false);
            r.seat_height = Some(0.61);
            r.update(&set, &rig, 0.0, 0.0, 1.0 / fps);
            r.exit_jacked(k.clone());
            let mut t = 0.0;
            let mut early = Vec3::ZERO;
            while r.state != Sr2CarRideState::Out && t < 10.0 {
                let p = r.update(&set, &rig, 0.0, 0.0, 1.0 / fps);
                t += 1.0 / fps;
                if (t - 0.5).abs() < 0.5 / fps { early = world(&rig, &p, "Pelvis"); }
            }
            for _ in 0..(fps as usize / 2) { r.update(&set, &rig, 0.0, 0.0, 1.0 / fps); } // blend into Out settles
            let p = r.update(&set, &rig, 0.0, 0.0, 1.0 / fps);
            (t, early, world(&rig, &p, "Pelvis"), world(&rig, &p, "L-Foot").y.min(world(&rig, &p, "R-Foot").y))
        };
        let (t30, e30, p30, f30) = run(30.0);
        let (t144, _, p144, _) = run(144.0);
        eprintln!("sr2anim45: jack {t30:.2}s/{t144:.2}s early pelvis {e30} end pelvis {p30} / {p144} low foot {f30:.2}");
        assert!(e30.length() < 0.1, "still seated at 0.5 s {e30}");
        assert!(p30.x < -2.0 && p30.y < -0.3 && p30.y > -0.61, "on the ground out of the driver door {p30}");
        assert!((t30 - t144).abs() < 0.05 && (p30 - p144).length() < 0.05);
    }

    /// enter92: dump the footer (root) track of the car enter / exit clips: rotation keys (yaw deg) + position keys vs the header T/R.
    #[test]
    #[ignore]
    fn enter92_dump_root() { // enter92
        let mut get = loader();
        let mut log = String::new();
        for n in ["AUTO_EntrL_Med", "AUTO_EntrL_Low", "AUTO_EntrL_Hi", "AUTO_EntrL_Trck", "AUTO_EntrR_Med", "AUTO_ExtL_Med", "AUTO_ExtL_Hi", "AUTO_EntrL_opn", "AUTO_RideL_Close", "AUTO_EntrL_Extct_Pull", "AUTO_ExtL_Fast", "AUTO_ExtL_Extctd_Pull"] {
            let Some(d) = get(n) else { log += &format!("{n}: missing\n"); continue };
            let a = match crate::sr2_anim::Sr2Anim::parse(&d) { Ok(a) => a, Err(e) => { log += &format!("{n}: {e:?}\n"); continue } };
            let (ry, _, _) = a.root_motion_rotation.to_euler(glam::EulerRot::YXZ);
            log += &format!("{n}: ticks {} T {:?} R yaw {:.1} footer {}\n", a.ticks, a.root_motion_translation, ry.to_degrees(), a.footer_decoded);
            if let Some(f) = a.footer_track.as_ref() {
                for (t, q) in f.rot_times.iter().zip(&f.rotations) { let q = q.conjugate().normalize(); let (y, x, z) = q.to_euler(glam::EulerRot::YXZ); log += &format!("  rot t {t} yaw {:.1} pitch {:.1} roll {:.1}\n", y.to_degrees(), x.to_degrees(), z.to_degrees()); }
                for (t, p) in f.pos_times.iter().zip(&f.positions) { log += &format!("  pos t {t} {:.3} {:.3} {:.3}\n", p.x, p.y, p.z); }
            }
        }
        let out = scratch().join("s92/enter92");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("root_dump.txt"), &log).unwrap();
        eprintln!("{log}");
    }

    /// sr2anim45: dump anim_auto*.xtbl from retail common.vpp_pc + header facts (duration, root
    /// motion) of every AUTO_*Extct* / *Extctd* clip -> _engine_scratch/s45/sr2/sr2anim45/.
    #[test]
    #[ignore]
    fn sr2anim45_dump_jack() { // sr2anim45
        let out = scratch().join("s45/sr2/sr2anim45");
        std::fs::create_dir_all(&out).unwrap();
        let mut log = String::new();
        if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() {
            for vp in ["common.vpp_pc", "anims.vpp_pc"] {
                let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join(vp)) else { log += &format!("{vp}: open failed\n"); continue };
                for e in &v.entries {
                    let n = e.name.to_ascii_lowercase();
                    if (n.starts_with("anim_auto") || n.contains("anim_group") || n.starts_with("anim_actions")) && n.ends_with(".xtbl") {
                        if let Ok(d) = v.read(e) { std::fs::write(out.join(&e.name), &d).unwrap(); log += &format!("{vp}: {} {} B\n", e.name, d.len()); }
                    }
                    if n.starts_with("auto_") && n.contains("extct") { log += &format!("{vp}: clip {}\n", e.name); }
                }
            }
        } else { log += "no SR2 install\n"; }
        let rig = rig();
        let mut get = loader();
        for n in ["AUTO_EntrL_Extct_Pull", "AUTO_EntrL_Extct_Pull_Hi", "AUTO_EntrL_Extct_Pull_Trck", "AUTO_ExtL_Extctd_Pull", "AUTO_ExtL_Extctd_Pull_Trck",
                  "AUTO_EntrR_Extct_Pull", "AUTO_ExtR_Extctd_Pull", "AUTO_ExtL_Med", "AUTO_EntrL_Med"] {
            let Some(d) = get(n) else { log += &format!("{n}: missing\n"); continue };
            match Sr2Clip::parse(n, &d, &rig) {
                Ok(k) => {
                    let p0 = global_from_local(&rig, &k.sample_local_trs(&rig, 0.0));
                    let p1 = global_from_local(&rig, &k.sample_local_trs(&rig, k.duration() * 0.999));
                    let pel = rig.find("Pelvis").unwrap();
                    log += &format!("{n}: dur {:.3} ticks {} mapped {} T {:?} R(yaw deg) {:.1} pelvis0 {:?} pelvis1 {:?}\n", k.duration(), k.anim.ticks, k.mapped,
                        k.anim.root_motion_translation, k.anim.root_motion_rotation.to_euler(glam::EulerRot::YXZ).0.to_degrees(), p0[pel].w_axis.truncate(), p1[pel].w_axis.truncate());
                }
                Err(e) => log += &format!("{n}: parse error {e:?}\n"),
            }
        }
        // trajectory (local pose, no root motion) + end-pose match against the getup clips
        let bones = ["Pelvis", "Head", "L-Foot", "R-Foot", "Spine1"];
        let rel = |g: &[Mat4]| -> Vec<Vec3> { let pi = rig.find("Pelvis").unwrap(); (0..rig.main_bone_count).map(|i| g[i].w_axis.truncate() - g[pi].w_axis.truncate()).collect() };
        let mut ends = Vec::new();
        for n in ["AUTO_ExtL_Extctd_Pull", "AUTO_EntrL_Extct_Pull", "AUTO_ExtL_Extctd_Pull_Trck"] {
            let Some(k) = get(n).and_then(|d| Sr2Clip::parse(n, &d, &rig).ok()) else { continue };
            let mut t = 0.0;
            while t <= k.duration() + 1e-3 {
                let g = global_from_local(&rig, &k.sample_local_trs(&rig, t.min(k.duration() * 0.999)));
                log += &format!("{n} t {t:.2}:");
                for b in bones { if let Some(i) = rig.find(b) { let w = g[i].w_axis; log += &format!(" {b} ({:.2},{:.2},{:.2})", w.x, w.y, w.z); } }
                log += "\n";
                t += 0.2;
            }
            if n == "AUTO_ExtL_Extctd_Pull" { ends.push(rel(&global_from_local(&rig, &k.sample_local_trs(&rig, k.duration() * 0.999)))); }
        }
        for n in ["gml1_fl_bk_getup", "gml1_fl_fr_getup", "gml1_fl_bk_getup_onf", "gml1_fl_fr_getup_onf", "gml1_fl_bk_down", "gml1_fl_fr_down"] {
            let Some(k) = get(n).and_then(|d| Sr2Clip::parse(n, &d, &rig).ok()) else { log += &format!("{n}: missing\n"); continue };
            let g0 = global_from_local(&rig, &k.sample_local_trs(&rig, 0.0));
            let g1 = global_from_local(&rig, &k.sample_local_trs(&rig, k.duration() * 0.999));
            let r0 = rel(&g0);
            let best = (0..72).map(|a| { let q = Quat::from_rotation_y(a as f32 * 5f32.to_radians()); let e = ends.first().map_or(0.0, |e| e.iter().zip(&r0).map(|(x, y)| (q * *x - *y).length_squared()).sum::<f32>() / r0.len() as f32); (e.sqrt(), a * 5) })
                .min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            let pi = rig.find("Pelvis").unwrap(); let hi = rig.find("Head").unwrap();
            log += &format!("{n}: dur {:.3} T {:?} start pelvis {:?} head {:?} end pelvis {:?} head {:?} | pull-end match rms {:.3} m at yaw {} deg\n", k.duration(), k.anim.root_motion_translation,
                g0[pi].w_axis.truncate(), g0[hi].w_axis.truncate(), g1[pi].w_axis.truncate(), g1[hi].w_axis.truncate(), best.0, best.1);
        }
        std::fs::write(out.join("jack.txt"), &log).unwrap();
        eprintln!("{log}");
    }
}
