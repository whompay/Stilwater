// SPDX-License-Identifier: Apache-2.0
// sr2rig42: new file - Saints Row 2 motorbike rider poses on the SR2 rig (sr2_main_rig).
//!
//! Retail clip families in anims.vpp_pc (names VERIFIED present, all parse on sr2_main_rig,
//! 46-52 tracks, probe job qa19_4450 -> _engine_scratch/s42/sr2/sr2rig42/rider_probe.txt):
//! - `RCKT_*` sport bike: Drv_Stopped, DR, DR_fast, Drv_TrnL/TrnR, Drv_RV, Drv_Wheelie, Drv_Endo,
//!   EntrL/R/B/F_DR, ExtL/R/B/F_ClmOff_Drvr, ExtF_DR, passenger *_RDR.
//! - `CHOP_*` chopper: Drv, Drv_Stopped, EntrL/R_DR, ExtL/R/B_DR.
//! - `DIRT_*` dirt bike: Drv_Stopped, Drv_TrnL/TrnR, EntrL/R/B_DR, ExtL/R/B_DR.
//! - `MOPD_*` moped: Drv_Stopped, EntrL/R/B_DR, ExtL/R/B/F_DR.
//! - `CRSR_*` cruiser (parent set of rocket/dirt/moped), `PCKT_*` pocket bike (parent rocket),
//!   `CRFT_Drv` = moped drive.
//! Bike -> set and state -> clip rows are the retail anim_moto_*.xtbl tables with Parent_Skeleton
//! inheritance (codex cx5_sr2rig42_sr2_bike_rider, VERIFIED); chopper has no parent recorded ->
//! cruiser fallback GUESSED. Attach point = the bike's `driver` point in the car_pc body block
//! (passenger: `passenger_1`), VERIFIED names; the rider's pelvis sits on it.
//!
//! FRAME (VERIFIED from the clips): riding clips put the Pelvis at the clip origin (0,0,0) with
//! the rider facing +Z, left at -X (same as the rig). So the rider's model matrix is the bike's
//! SEAT frame (pelvis point): `rider_world = bike_world * seat_offset * pose.root`. The bike's
//! lean (roll) is applied by the caller through `bike_world` (rider follows the bike fully,
//! GUESSED). Mount / dismount clips start / end STANDING (pelvis y 0.96) with header root motion
//! (VERIFIED: mount T = (~0, seat height, 0.83) with a 90 deg yaw: the rider starts on the
//! ground ~0.85 m to the side facing the bike); [`Sr2RiderPose::root`] carries that offset
//! (linear in time, GUESSED).
//!
//! TURN CLIPS: `TrnL` shifts the whole rider ~0.45 m to +X and up 0.15 m, `TrnR` to -X (bodily
//! shift, no roll; VERIFIED numbers). Which lean side each belongs to in retail is NOT SEEN: the
//! API takes `lean` -1 (= full TrnL) .. +1 (= full TrnR); the caller maps its lean to that.

use glam::{Mat4, Quat, Vec3};

use crate::rig::Rig;
use crate::sr2_pose::{SR2_BLEND_SECS, Sr2Clip, blend_local, global_from_local, skin_matrices, skin_matrices_mirror_x};

static FIT55: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// bike55: rider-fit clip choices on/off (game: STILWATER_RIDERFIT55, default ON). Set before loading the clips.
pub fn set_fit55(on: bool) {
    FIT55.store(on, std::sync::atomic::Ordering::Relaxed);
}
pub fn fit55() -> bool {
    FIT55.load(std::sync::atomic::Ordering::Relaxed)
}

/// Rider clip family (one per bike type).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sr2BikeFamily {
    /// RCKT_* (sport / race bikes).
    Sport,
    /// CHOP_* (choppers / cruisers).
    Chopper,
    /// DIRT_* (dirt / motocross).
    Dirt,
    /// MOPD_* (mopeds / scooters).
    Moped,
    /// CRSR_* (anim_moto_cruiser: bike_standard02; parent set of rocket/dirt/moped).
    Cruiser,
    /// PCKT_* (anim_moto_pocket: bike_pocket01; parent = rocket).
    Pocket,
}

impl Sr2BikeFamily {
    pub const ALL: [Sr2BikeFamily; 6] = [Self::Sport, Self::Chopper, Self::Dirt, Self::Moped, Self::Cruiser, Self::Pocket];
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Sport => "rckt",
            Self::Chopper => "chop",
            Self::Dirt => "dirt",
            Self::Moped => "mopd",
            Self::Cruiser => "crsr",
            Self::Pocket => "pckt",
        }
    }
    /// Retail Parent_Skeleton of the set (codex cx5_sr2rig42_sr2_bike_rider, VERIFIED rows):
    /// rocket/dirt/moped -> cruiser, pocket -> rocket. Chopper: none recorded -> cruiser GUESSED.
    pub fn parent(self) -> Option<Sr2BikeFamily> {
        match self {
            Self::Cruiser => None,
            Self::Pocket => Some(Self::Sport),
            _ => Some(Self::Cruiser),
        }
    }
    /// Family for a retail `Character_Animation_Set` (bike_*_veh.xtbl, via sr2_tables
    /// Sr2Motorcycle.anim_set): anim_moto_rocket/cruiser/chopper/dirt/moped/pocket (VERIFIED, all
    /// 9 retail bikes, codex cx5_sr2rig42_sr2_bike_rider).
    pub fn for_anim_set(set: &str) -> Option<Sr2BikeFamily> {
        let n = set.to_ascii_lowercase();
        let n = n.trim_start_matches("anim_moto_");
        Some(match n {
            _ if n.starts_with("rocket") => Self::Sport,
            _ if n.starts_with("chop") => Self::Chopper,
            _ if n.starts_with("cruis") => Self::Cruiser,
            _ if n.starts_with("dirt") => Self::Dirt,
            _ if n.starts_with("moped") => Self::Moped,
            _ if n.starts_with("pocket") => Self::Pocket,
            _ => return None,
        })
    }
    /// Family for an SR2 vehicle name: the 9 retail bikes VERIFIED (their _veh.xtbl
    /// Character_Animation_Set), anything else GUESSED by name.
    pub fn for_vehicle(name: &str) -> Sr2BikeFamily {
        let n = name.to_ascii_lowercase();
        match n.as_str() {
            "bike_standard02" => return Self::Cruiser,
            "bike_standard01" | "bike_exotic01" | "bike_rocket01" | "bike_rocket02" => return Self::Sport,
            _ => {}
        }
        if n.contains("pocket") {
            Self::Pocket
        } else if ["chop", "hog", "harley"].iter().any(|k| n.contains(k)) {
            Self::Chopper
        } else if n.contains("cruis") {
            Self::Cruiser
        } else if ["dirt", "moto", "offroad", "enduro"].iter().any(|k| n.contains(k)) {
            Self::Dirt
        } else if ["moped", "scoot", "vespa"].iter().any(|k| n.contains(k)) {
            Self::Moped
        } else {
            Self::Sport
        }
    }
}

/// What the rider is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sr2RiderState {
    /// Getting on from the left (`left = true`) or right side.
    Mount { left: bool },
    /// Seated: stopped / driving / turning / reversing chosen from `speed` and `lean`.
    Ride,
    /// Getting off to the left / right side.
    Dismount { left: bool },
}

/// Individual rider clips.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sr2RiderClip {
    Stopped,
    Drive,
    DriveFast,
    TurnL,
    TurnR,
    Reverse,
    MountL,
    MountR,
    DismountL,
    DismountR,
    /// bike53: stunt loops (anim_moto_* Wheelie / Endo states, cx5_bike53_bike_wheelie53).
    Wheelie,
    Endo,
}

impl Sr2RiderClip {
    pub const ALL: [Sr2RiderClip; 12] = [
        Self::Stopped,
        Self::Drive,
        Self::DriveFast,
        Self::TurnL,
        Self::TurnR,
        Self::Reverse,
        Self::MountL,
        Self::MountR,
        Self::DismountL,
        Self::DismountR,
        Self::Wheelie,
        Self::Endo,
    ];
    fn idx(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap()
    }
    pub fn looping(self) -> bool {
        !matches!(self, Self::MountL | Self::MountR | Self::DismountL | Self::DismountR)
    }
}

/// Retail clip names (lower case, no extension) for `family`/`clip`, own set first, then the
/// parent sets (retail Parent_Skeleton inheritance). Rows VERIFIED from the anim_moto_*.xtbl sets
/// (codex cx5_sr2rig42_sr2_bike_rider); empty own row = NOT in the set, inherited.
pub fn rider_clip_names(family: Sr2BikeFamily, clip: Sr2RiderClip) -> Vec<String> {
    use Sr2BikeFamily as F;
    use Sr2RiderClip::*;
    let fit = fit55();
    let own: &[&str] = match (family, clip) {
        // bike55 (STILWATER_RIDERFIT55): rckt_/dirt_drv_trnl/trnr are NOT lean poses: probe job 6506 = the whole rider
        // (pelvis, hands, feet) shifted 0.45-0.55 m sideways + 0.15-0.23 m up with no roll (= where an upright rider
        // sits relative to a bike leaned 35 deg about its contact patch). We roll the rider with the bike, so they threw
        // him half a metre off the seat (hands off the bars, knees on the road). The cruiser turn clips (inherited)
        // lean the torso 15 deg with hands on the grips and feet on the pegs.
        (F::Sport | F::Dirt, TurnL | TurnR) if fit => &[],
        // retail anim_moto_moped 'drive fast' = crft_drv.animx (VERIFIED xtbl), not the inherited crsr_drv_fast.
        (F::Moped, DriveFast) if fit => &["crft_drv"],
        (F::Cruiser, Stopped) => &["crsr_drv_stopped"],
        (F::Cruiser, Drive) => &["crsr_drvr"],
        (F::Cruiser, DriveFast) => &["crsr_drv_fast"],
        (F::Cruiser, TurnL) => &["crsr_drv_trnl"],
        (F::Cruiser, TurnR) => &["crsr_drv_trnr"],
        (F::Cruiser, Reverse) => &["crsr_drv_rv"],
        (F::Cruiser, MountL) => &["crsr_entrl_drvr"],
        (F::Cruiser, MountR) => &["crsr_entrr_dr"],
        (F::Cruiser, DismountL) => &["crsr_extl_clmoff_drvr"],
        (F::Cruiser, DismountR) => &["crsr_extr_clmoff_drvr"],
        (F::Cruiser, Wheelie) => &["crsr_drv_wheelie"], // bike53
        (F::Cruiser, Endo) => &["crsr_drv_endo"],
        (F::Sport, Stopped) => &["rckt_drv_stopped"],
        (F::Sport, Drive) => &["rckt_dr"],
        (F::Sport, DriveFast) => &["rckt_dr_fast"],
        (F::Sport, TurnL) => &["rckt_drv_trnl"],
        (F::Sport, TurnR) => &["rckt_drv_trnr"],
        (F::Sport, Reverse) => &["rckt_drv_rv"],
        (F::Sport, MountL) => &["rckt_entrl_dr"],
        (F::Sport, MountR) => &["rckt_entrr_dr"],
        (F::Sport, DismountL) => &["rckt_extl_clmoff_drvr"],
        (F::Sport, DismountR) => &["rckt_extr_clmoff_drvr"],
        (F::Sport, Wheelie) => &["rckt_drv_wheelie"], // bike53
        (F::Sport, Endo) => &["rckt_drv_endo"],
        (F::Chopper, Stopped) => &["chop_drv_stopped"],
        (F::Chopper, Drive | DriveFast) => &["chop_drv"],
        (F::Chopper, MountL) => &["chop_entrl_dr"],
        (F::Chopper, MountR) => &["chop_entrr_dr"],
        (F::Chopper, DismountL) => &["chop_extl_dr"],
        (F::Chopper, DismountR) => &["chop_extr_dr"],
        (F::Dirt, Stopped) => &["dirt_drv_stopped"],
        (F::Dirt, TurnL) => &["dirt_drv_trnl"],
        (F::Dirt, TurnR) => &["dirt_drv_trnr"],
        (F::Dirt, MountL) => &["dirt_entrl_dr"],
        (F::Dirt, MountR) => &["dirt_entrr_dr"],
        (F::Dirt, DismountL) => &["dirt_extl_dr"],
        (F::Dirt, DismountR) => &["dirt_extr_dr"],
        (F::Moped, Stopped) => &["mopd_drv_stopped"],
        (F::Moped, Drive) => &["crft_drv"],
        (F::Moped, MountL) => &["mopd_entrl_dr"],
        (F::Moped, MountR) => &["mopd_entrr_dr"],
        (F::Moped, DismountL) => &["mopd_extl_dr"],
        (F::Moped, DismountR) => &["mopd_extr_dr"],
        (F::Pocket, Stopped | Drive | DriveFast) => &["pckt_drv"],
        (F::Pocket, TurnL) => &["pckt_drv_trnl"],
        (F::Pocket, TurnR) => &["pckt_drv_trnr"],
        (F::Pocket, Reverse) => &["pckt_drv_rv"],
        (F::Pocket, MountL) => &["pckt_entrl"],
        (F::Pocket, MountR) => &["pckt_entrr"],
        (F::Pocket, DismountL) => &["pckt_extl"],
        (F::Pocket, DismountR) => &["pckt_extr"],
        _ => &[],
    };
    let mut v: Vec<String> = own.iter().map(|s| s.to_string()).collect();
    if let Some(p) = family.parent() {
        v.extend(rider_clip_names(p, clip));
    }
    v
}

/// Loaded rider clips for one family (load once, share).
#[derive(Debug, Clone)]
pub struct Sr2RiderClips {
    pub family: Sr2BikeFamily,
    pub clips: Vec<Option<Sr2Clip>>,
    /// Retail name actually used per clip (for logs).
    pub names: Vec<String>,
}

impl Sr2RiderClips {
    /// `get(name)` -> `.anim_pc` bytes (name lower case without extension; look up
    /// case-insensitively, retail names are mixed case).
    pub fn load(rig: &Rig, family: Sr2BikeFamily, mut get: impl FnMut(&str) -> Option<Vec<u8>>) -> Sr2RiderClips {
        let mut clips = Vec::new();
        let mut names = Vec::new();
        for c in Sr2RiderClip::ALL {
            let found = rider_clip_names(family, c).into_iter().find_map(|n| {
                let d = get(&n)?;
                let clip = Sr2Clip::parse(&n, &d, rig).ok().filter(|k| k.anim.ticks > 0 && k.mapped >= 30)?;
                Some((n, clip))
            });
            match found {
                Some((n, k)) => {
                    names.push(n);
                    clips.push(Some(k));
                }
                None => {
                    names.push(String::new());
                    clips.push(None);
                }
            }
        }
        Sr2RiderClips { family, clips, names }
    }
    pub fn get(&self, c: Sr2RiderClip) -> Option<&Sr2Clip> {
        self.clips[c.idx()].as_ref()
    }
    /// Seat (pelvis) height above the ground in metres, from the mount clip's header root motion
    /// (VERIFIED retail: RCKT 0.838, CHOP 0.732, DIRT 0.988, MOPD 0.892). Use it to place the
    /// seat frame if the bike mesh has no seat point.
    pub fn seat_height(&self) -> f32 {
        self.get(Sr2RiderClip::MountL).map_or(0.84, |k| k.anim.root_motion_translation.y)
    }
    /// Number of clips found (10 = complete).
    pub fn found(&self) -> usize {
        self.clips.iter().filter(|c| c.is_some()).count()
    }
}

/// Speed (m/s) where the drive pose has fully replaced the stopped (foot down) pose. GUESSED.
pub const SR2_RIDER_DRIVE_SPEED: f32 = 2.0;
/// Speed band (m/s) over which DR_fast (tucked) blends in. GUESSED.
pub const SR2_RIDER_FAST_FROM: f32 = 18.0;
pub const SR2_RIDER_FAST_TO: f32 = 35.0;
/// Foot bone height above the sole when standing (sr2_main_rig bind L-Foot y 0.107).
pub const SR2_RIDER_ANKLE: f32 = 0.107;
/// Reverse below this speed (m/s, negative = backwards). GUESSED.
pub const SR2_RIDER_REVERSE_SPEED: f32 = -0.3;

/// Result of one [`Sr2Rider::rider_pose`] call.
#[derive(Debug, Clone)]
pub struct Sr2RiderPose {
    /// Local (rotation, translation) per rig bone.
    pub local: Vec<(Quat, Vec3)>,
    /// Rider root relative to the bike seat frame (identity while riding; mount/dismount
    /// root-motion offset otherwise).
    pub root: Mat4,
    /// Mount / dismount clip finished (switch to Ride / on foot).
    pub done: bool,
}

/// Per-rider playback state.
#[derive(Debug, Clone)]
pub struct Sr2Rider {
    pub state: Sr2RiderState,
    /// Mount / dismount progress 0..1.
    pub phase: f32,
    /// Running time of the looping ride clips (s).
    pub loop_t: f32,
    /// Pose to fade out from after a state change, and fade progress 0..1.
    from: Option<(Vec<(Quat, Vec3)>, Mat4)>,
    fade: f32,
    last: Option<(Vec<(Quat, Vec3)>, Mat4)>,
    /// bike53: stunt weight while riding: > 0 = wheelie clip, < 0 = endo clip (|w| 0..1, caller sets it).
    pub stunt: f32,
    /// bike55: last Ride pose BEFORE the turn / stunt blend (drive / fast / reverse only). Its hands are on the bars
    /// (the bars do not move when the rider leans): the game's hand IK target. None outside Ride.
    pub base55: Option<Vec<(Quat, Vec3)>>,
}

impl Sr2Rider {
    pub fn new(state: Sr2RiderState) -> Sr2Rider {
        Sr2Rider { state, phase: 0.0, loop_t: 0.0, from: None, fade: 1.0, last: None, stunt: 0.0, base55: None }
    }

    /// Advance by `dt` s and return the rider pose. `lean` -1..1 (-1 = full TrnL clip, +1 = full
    /// TrnR, see module docs), `speed` m/s along the bike (negative = reversing). Any FPS.
    pub fn rider_pose(&mut self, set: &Sr2RiderClips, rig: &Rig, state: Sr2RiderState, lean: f32, speed: f32, dt: f32) -> Sr2RiderPose {
        let dt = dt.max(0.0);
        if state != self.state {
            self.from = self.last.take();
            self.fade = if self.from.is_some() { 0.0 } else { 1.0 };
            self.state = state;
            self.phase = 0.0;
        }
        self.loop_t += dt;
        let bind = || rig.bones.iter().map(|b| (Quat::IDENTITY, b.local_offset)).collect::<Vec<_>>();
        let mut done = false;
        let (pose, root) = match state {
            Sr2RiderState::Ride => {
                let base = self.base_pose(set, rig, speed); // bike55
                let pose = self.turn_pose(set, rig, base.clone(), lean);
                self.base55 = Some(base);
                (pose, Mat4::IDENTITY)
            }
            Sr2RiderState::Mount { left } | Sr2RiderState::Dismount { left } => {
                self.base55 = None; // bike55
                let mount = matches!(state, Sr2RiderState::Mount { .. });
                let c = match (mount, left) {
                    (true, true) => Sr2RiderClip::MountL,
                    (true, false) => Sr2RiderClip::MountR,
                    (false, true) => Sr2RiderClip::DismountL,
                    (false, false) => Sr2RiderClip::DismountR,
                };
                match set.get(c) {
                    Some(k) => {
                        self.phase = (self.phase + dt / k.duration().max(1e-3)).min(1.0);
                        done = self.phase >= 1.0;
                        let pose = k.sample_local_trs(rig, self.phase * k.duration());
                        let mut root = mount_root(k, self.phase, mount);
                        // height: header root motion is one total, linear in time made the feet
                        // sink / float mid-clip (looked at, sheet v1). Ground rule instead
                        // (GUESSED): lowest foot on the ground or pelvis on the seat, whichever
                        // is higher. Ends: standing on the ground / seated (VERIFIED by tests).
                        let g = global_from_local(rig, &pose);
                        let y = |n: &str| rig.find(n).map(|i| g[i].w_axis.y);
                        if let (Some(pel), Some(lf), Some(rf)) = (y("Pelvis"), y("L-Foot"), y("R-Foot")) {
                            let foot = lf.min(rf) - SR2_RIDER_ANKLE;
                            root.w_axis.y = (-set.seat_height() - foot).max(-pel);
                        }
                        (pose, root)
                    }
                    None => {
                        done = true;
                        (bind(), Mat4::IDENTITY)
                    }
                }
            }
        };
        self.fade = (self.fade + dt / SR2_BLEND_SECS).min(1.0);
        let (pose, root) = match &self.from {
            Some((fp, fr)) if self.fade < 1.0 => {
                let w = smooth(self.fade);
                let (fs, fq, ft) = fr.to_scale_rotation_translation();
                let (_, q, t) = root.to_scale_rotation_translation();
                let r = Mat4::from_scale_rotation_translation(fs, fq.slerp(q, w), ft.lerp(t, w));
                (blend_local(fp, &pose, w), r)
            }
            _ => {
                self.from = None;
                (pose, root)
            }
        };
        self.last = Some((pose.clone(), root));
        Sr2RiderPose { local: pose, root, done }
    }

    /// `rider_pose` then the 127-entry skinning palette (rig space; multiply the model matrix by
    /// `bike_world * seat * pose.root` yourself). Returns (palette, root, done).
    pub fn rider_palette(&mut self, set: &Sr2RiderClips, rig: &Rig, state: Sr2RiderState, lean: f32, speed: f32, dt: f32, mirror_x: bool) -> (Vec<Mat4>, Mat4, bool) {
        let p = self.rider_pose(set, rig, state, lean, speed, dt);
        let g = global_from_local(rig, &p.local);
        let pal = if mirror_x { skin_matrices_mirror_x(rig, &g) } else { skin_matrices(rig, &g) };
        (pal, p.root, p.done)
    }

    fn sample_loop(&self, set: &Sr2RiderClips, rig: &Rig, c: Sr2RiderClip) -> Option<Vec<(Quat, Vec3)>> {
        let k = set.get(c)?;
        let d = k.duration().max(1e-3);
        Some(k.sample_local_trs(rig, self.loop_t.rem_euclid(d)))
    }

    /// bike55: split of the old ride_pose: stopped / drive / fast / reverse blend ...
    fn base_pose(&self, set: &Sr2RiderClips, rig: &Rig, speed: f32) -> Vec<(Quat, Vec3)> {
        use Sr2RiderClip::*;
        let bind = || rig.bones.iter().map(|b| (Quat::IDENTITY, b.local_offset)).collect::<Vec<_>>();
        let stopped = self.sample_loop(set, rig, Stopped);
        let drive = self.sample_loop(set, rig, Drive);
        let mut pose = match (stopped, drive) {
            (Some(s), Some(d)) => blend_local(&s, &d, smooth((speed.abs() / SR2_RIDER_DRIVE_SPEED).clamp(0.0, 1.0))),
            (Some(s), None) => s,
            (None, Some(d)) => d,
            (None, None) => bind(),
        };
        if speed > SR2_RIDER_FAST_FROM {
            if let Some(f) = self.sample_loop(set, rig, DriveFast) {
                let w = ((speed - SR2_RIDER_FAST_FROM) / (SR2_RIDER_FAST_TO - SR2_RIDER_FAST_FROM)).clamp(0.0, 1.0);
                pose = blend_local(&pose, &f, smooth(w));
            }
        }
        if speed < SR2_RIDER_REVERSE_SPEED {
            if let Some(r) = self.sample_loop(set, rig, Reverse) {
                let w = ((SR2_RIDER_REVERSE_SPEED - speed) / 0.7).clamp(0.0, 1.0);
                pose = blend_local(&pose, &r, smooth(w));
            }
        }
        pose
    }

    /// ... then the turn and stunt clips on top.
    fn turn_pose(&self, set: &Sr2RiderClips, rig: &Rig, mut pose: Vec<(Quat, Vec3)>, lean: f32) -> Vec<(Quat, Vec3)> {
        use Sr2RiderClip::*;
        let l = lean.clamp(-1.0, 1.0);
        if l.abs() > 1e-3 {
            if let Some(t) = self.sample_loop(set, rig, if l < 0.0 { TurnL } else { TurnR }) {
                pose = blend_local(&pose, &t, l.abs());
            }
        }
        // bike53: wheelie / endo loop by the bike's trick angle (weight = angle / balance angle, GUESSED)
        let s = self.stunt.clamp(-1.0, 1.0);
        if s.abs() > 1e-3 {
            if let Some(k) = self.sample_loop(set, rig, if s > 0.0 { Wheelie } else { Endo }) {
                pose = blend_local(&pose, &k, smooth(s.abs()));
            }
        }
        pose
    }
}

/// Mount: the rider starts `T` (header root motion) before the seat and ends on it; dismount:
/// starts on the seat and ends `T` away. Linear in phase (GUESSED, no per-key root curve).
fn mount_root(k: &Sr2Clip, phase: f32, mount: bool) -> Mat4 {
    let t = k.anim.root_motion_translation;
    let q = k.anim.root_motion_rotation;
    // offset of the root from the seat frame: mount = -(1-p) of the total, dismount = p of it
    let (tq, tt) = if mount {
        let r = Quat::IDENTITY.slerp(q, 1.0 - phase).inverse();
        (r, -(r * (t * (1.0 - phase))))
    } else {
        (Quat::IDENTITY.slerp(q, phase), t * phase)
    };
    Mat4::from_rotation_translation(tq, tt)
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
        std::env::var_os("SR2_SAMPLES")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch"))
    }
    fn rig() -> Rig {
        parse_sr2_rig(&std::fs::read(scratch().join("s37/sr2/sr2_main_rig.rig_pc")).unwrap()).unwrap()
    }
    fn loader() -> impl FnMut(&str) -> Option<Vec<u8>> {
        let dir = scratch().join("s36/sr2/anims_all");
        let mut idx = std::collections::HashMap::new();
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            idx.insert(p.file_stem().unwrap().to_string_lossy().to_ascii_lowercase(), p);
        }
        move |n: &str| idx.get(&n.to_ascii_lowercase()).and_then(|p| std::fs::read(p).ok())
    }
    fn gpos(rig: &Rig, local: &[(Quat, Vec3)], name: &str) -> Vec3 {
        global_from_local(rig, local)[rig.find(name).unwrap()].w_axis.truncate()
    }

    #[test]
    fn sr2rig42_rider_sets_load() {
        let rig = rig();
        for f in Sr2BikeFamily::ALL {
            let set = Sr2RiderClips::load(&rig, f, loader());
            eprintln!("sr2rig42: {f:?} {}/12 {:?}", set.found(), set.names);
            assert!(set.found() >= 10, "{f:?} {:?}", set.names); // bike53: + Wheelie / Endo (inherited where present)
            // family's own stopped clip is used
            assert!(set.names[0].starts_with(f.prefix()), "{f:?} {:?}", set.names[0]);
            for c in Sr2RiderClip::ALL {
                let Some(k) = set.get(c) else { eprintln!("sr2rig42:   {c:?} MISSING"); continue };
                eprintln!("sr2rig42:   {c:?} {} root T {:?} R {:?}", k.name, k.anim.root_motion_translation, k.anim.root_motion_rotation);
            }
        }
    }

    /// Seated: pelvis at the seat origin, hands forward on the bars, feet below the seat.
    #[test]
    fn sr2rig42_ride_pose_seated() {
        let rig = rig();
        for f in Sr2BikeFamily::ALL {
            let set = Sr2RiderClips::load(&rig, f, loader());
            let mut r = Sr2Rider::new(Sr2RiderState::Ride);
            for speed in [0.0f32, 5.0, 25.0] {
                let p = r.rider_pose(&set, &rig, Sr2RiderState::Ride, 0.0, speed, 0.1);
                let pel = gpos(&rig, &p.local, "Pelvis");
                let lh = gpos(&rig, &p.local, "L-Hand");
                let rf = gpos(&rig, &p.local, "R-Foot");
                assert!(pel.length() < 0.1, "{f:?} {speed} pelvis {pel}");
                assert!(lh.z > 0.3 && lh.x < 0.0, "{f:?} {speed} lhand {lh}");
                assert!(rf.y < -0.2, "{f:?} {speed} rfoot {rf}");
                assert!(p.local.iter().all(|(q, t)| q.is_finite() && t.is_finite()));
            }
        }
    }

    /// Lean -1 / +1 shift the rider to opposite sides; 0 is centred.
    #[test]
    fn sr2rig42_lean_sides() {
        let rig = rig();
        let set = Sr2RiderClips::load(&rig, Sr2BikeFamily::Sport, loader());
        let mut x = Vec::new();
        for lean in [-1.0f32, 0.0, 1.0] {
            let mut r = Sr2Rider::new(Sr2RiderState::Ride);
            let p = r.rider_pose(&set, &rig, Sr2RiderState::Ride, lean, 10.0, 0.0);
            x.push(gpos(&rig, &p.local, "Head").x);
        }
        eprintln!("sr2rig42: head x at lean -1/0/1 = {x:?}");
        assert!(x[0] > x[1] + 0.2 && x[2] < x[1] - 0.2, "{x:?}");
    }

    /// Mount ends seated on the seat with root identity and done; dismount ends standing.
    #[test]
    fn sr2rig42_mount_dismount() {
        let rig = rig();
        for f in Sr2BikeFamily::ALL {
            let set = Sr2RiderClips::load(&rig, f, loader());
            for left in [true, false] {
                let mut r = Sr2Rider::new(Sr2RiderState::Mount { left });
                let mut done = false;
                let mut start = None;
                let mut last = None;
                for i in 0..400 {
                    let p = r.rider_pose(&set, &rig, Sr2RiderState::Mount { left }, 0.0, 0.0, 1.0 / 120.0);
                    let w = p.root.transform_point3(gpos(&rig, &p.local, "Pelvis"));
                    if i == 0 {
                        start = Some(w);
                    }
                    let g = global_from_local(&rig, &p.local);
                    for n in ["L-Foot", "R-Foot"] {
                        let fy = p.root.transform_point3(g[rig.find(n).unwrap()].w_axis.truncate()).y;
                        assert!(fy > -set.seat_height() + SR2_RIDER_ANKLE - 0.03, "{f:?} {n} below ground {fy} at {i}");
                    }
                    last = Some(w);
                    if p.done {
                        done = true;
                        break;
                    }
                }
                assert!(done, "{f:?} mount never done");
                let (s, e) = (start.unwrap(), last.unwrap());
                eprintln!("sr2rig42: {f:?} mount left={left} pelvis start {s} end {e}");
                assert!(e.length() < 0.1, "{f:?} end {e}");
                // starts standing on the ground beside the bike: pelvis ~0.1 above the seat
                // (seat height = root motion y 0.73-0.99 m), on the mount side
                assert!(s.y > -0.1 && s.y < 0.97 - set.seat_height() + 0.1, "{f:?} start standing {s}"); // pocket bike seat is low
                assert!(if left { s.x < -0.4 } else { s.x > 0.4 }, "{f:?} start side {s}");
                // dismount
                let mut r = Sr2Rider::new(Sr2RiderState::Dismount { left });
                let mut end = Vec3::ZERO;
                for _ in 0..600 {
                    let p = r.rider_pose(&set, &rig, Sr2RiderState::Dismount { left }, 0.0, 0.0, 1.0 / 60.0);
                    end = p.root.transform_point3(gpos(&rig, &p.local, "Pelvis"));
                    if p.done {
                        break;
                    }
                }
                eprintln!("sr2rig42: {f:?} dismount left={left} pelvis end {end}");
                assert!(end.y > -0.1 && end.y < 0.97 - set.seat_height() + 0.1, "{f:?} dismount end {end}");
                assert!(if left { end.x < -0.4 } else { end.x > 0.4 }, "{f:?} dismount side {end}");
            }
        }
    }

    /// Same end state at 30 / 144 Hz.
    #[test]
    fn sr2rig42_rider_fps_independent() {
        let rig = rig();
        let set = Sr2RiderClips::load(&rig, Sr2BikeFamily::Sport, loader());
        let run = |hz: f32| {
            let mut r = Sr2Rider::new(Sr2RiderState::Ride);
            let n = (2.0 * hz) as usize;
            let mut p = None;
            for i in 0..n {
                let st = if i < n / 4 { Sr2RiderState::Ride } else { Sr2RiderState::Dismount { left: true } };
                p = Some(r.rider_pose(&set, &rig, st, 0.3, 4.0, 1.0 / hz));
            }
            let p = p.unwrap();
            p.root.transform_point3(gpos(&rig, &p.local, "Head"))
        };
        let (a, b) = (run(30.0), run(144.0));
        assert!((a - b).length() < 0.05, "{a} vs {b}");
    }

    #[test]
    fn sr2rig42_family_names() {
        assert_eq!(Sr2BikeFamily::for_vehicle("bike_moped01"), Sr2BikeFamily::Moped);
        assert_eq!(Sr2BikeFamily::for_vehicle("bike_chopper02"), Sr2BikeFamily::Chopper);
        assert_eq!(Sr2BikeFamily::for_vehicle("bike_rocket01"), Sr2BikeFamily::Sport);
        assert_eq!(Sr2BikeFamily::for_anim_set("anim_moto_rocket"), Some(Sr2BikeFamily::Sport));
        assert_eq!(Sr2BikeFamily::for_anim_set("anim_moto_cruiser"), Some(Sr2BikeFamily::Cruiser));
        assert_eq!(Sr2BikeFamily::for_anim_set("anim_moto_pocket"), Some(Sr2BikeFamily::Pocket));
        assert_eq!(Sr2BikeFamily::for_vehicle("bike_standard02"), Sr2BikeFamily::Cruiser);
    }

    /// Dump rider poses (seat frame, root applied) for the contact sheet:
    /// _engine_scratch/s42/sr2/sr2rig42/rider_<family>.txt lines "frame bone parent x y z".
    #[test]
    #[ignore]
    fn sr2rig42_dump_rider() {
        let rig = rig();
        let out = scratch().join("s42/sr2/sr2rig42");
        std::fs::create_dir_all(&out).unwrap();
        for f in Sr2BikeFamily::ALL {
            let set = Sr2RiderClips::load(&rig, f, loader());
            let mut s = format!("# seat_height {}\n", set.seat_height());
            let frames: [(Sr2RiderState, f32, f32, f32); 9] = [
                (Sr2RiderState::Ride, 0.0, 0.0, 0.5),
                (Sr2RiderState::Ride, 0.0, 6.0, 0.5),
                (Sr2RiderState::Ride, 0.0, 30.0, 0.5),
                (Sr2RiderState::Ride, -1.0, 8.0, 0.5),
                (Sr2RiderState::Ride, 1.0, 8.0, 0.5),
                (Sr2RiderState::Mount { left: true }, 0.0, 0.0, 0.0),
                (Sr2RiderState::Mount { left: true }, 0.0, 0.0, 0.5),
                (Sr2RiderState::Dismount { left: true }, 0.0, 0.0, 0.5),
                (Sr2RiderState::Dismount { left: true }, 0.0, 0.0, 1.0),
            ];
            for (fi, (st, lean, speed, ph)) in frames.into_iter().enumerate() {
                let mut r = Sr2Rider::new(st);
                let dur = match st {
                    Sr2RiderState::Mount { .. } => set.get(Sr2RiderClip::MountL).unwrap().duration(),
                    Sr2RiderState::Dismount { .. } => set.get(Sr2RiderClip::DismountL).unwrap().duration(),
                    _ => 1.0,
                };
                let p = r.rider_pose(&set, &rig, st, lean, speed, ph * dur);
                let g = global_from_local(&rig, &p.local);
                for (i, b) in rig.bones.iter().enumerate().take(rig.main_bone_count) {
                    let w = p.root.transform_point3(g[i].w_axis.truncate());
                    s += &format!("{fi} {i} {} {:.4} {:.4} {:.4}\n", b.parent.map_or(-1, |q| q as i32), w.x, w.y, w.z);
                }
            }
            std::fs::write(out.join(format!("rider_{}.txt", f.prefix())), s).unwrap();
        }
    }

    /// bike124 (#115): retail pick-up clips (anim_moto_cruiser 'Enter Left/Right PickUp Near/Far', Anim_Files trigger
    /// 'pickup item' frame 19) vs the normal mount: duration, header root motion, pelvis / hands / feet over the clip.
    #[test]
    fn bike124_pickup_probe() {
        let rig = rig();
        let mut get = loader();
        for n in ["CRSR_EntrL_Pkup_Near", "CRSR_EntrL_Pkup_Far", "CRSR_EntrR_Pkup_Near", "CRSR_EntrR_Pkup_Far", "CRSR_EntrL_Drvr", "GML1_CYCL_Pkup_near", "GML1_CYCL_Pkup_far"] {
            let Some(d) = get(n) else { eprintln!("bike124p {n}: NOT FOUND"); continue };
            let k = match Sr2Clip::parse(n, &d, &rig) { Ok(k) => k, Err(e) => { eprintln!("bike124p {n}: parse {e}"); continue } };
            eprintln!("bike124p {n}: ticks {} dur {:.3} s mapped {} root T {:?} R {:?} (yaw {:.1} deg)", k.anim.ticks, k.duration(), k.mapped, k.anim.root_motion_translation, k.anim.root_motion_rotation, k.anim.root_motion_rotation.to_euler(glam::EulerRot::YXZ).0.to_degrees());
            let dur = k.duration();
            for f in [0.0f32, 10.0, 19.0, 25.0, 30.0, 40.0, 50.0, 60.0, 80.0, 1000.0] {
                let t = (f / 30.0).min(dur);
                let l = k.sample_local_trs(&rig, t);
                let g = |b: &str| gpos(&rig, &l, b);
                eprintln!("bike124p {n} f{f:.0} t {t:.2}: pel {:.2?} lh {:.2?} rh {:.2?} lf {:.2?} rf {:.2?} head {:.2?}", g("Pelvis"), g("L-Hand"), g("R-Hand"), g("L-Foot"), g("R-Foot"), g("Head"));
                if t >= dur { break; }
            }
        }
    }
}
