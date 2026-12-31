// SPDX-License-Identifier: Apache-2.0
// sr2rig41: new file - play Saints Row 2 clips on the SR2 rig (sr2_main_rig, 127 bones) and
// turn the pose into skinning matrices for SR2 character meshes.
//!
//! - [`Sr2Clip`]: an SR2 `.anim_pc` clip ([`Sr2Anim`]) re-indexed onto an SR2 rig (identity
//!   mapping: the decoder already resolves the clip's bone map to rig bone indices), stored as a
//!   regular [`Anim`] so the SR1 sampler (`sample_local_trs`, key interpolation, conjugate
//!   quaternion convention) is reused unchanged.
//! - [`Sr2PedState`] / [`Sr2PedClips`] / [`Sr2Player`]: ambient ped locomotion. Clip names are
//!   the retail ambient "BS" (basic) set in anims.vpp_pc (gml1_bs_sd / gml1_bs_walk /
//!   gml1_bs_run / gml1_bs_sprint, female gfl1_bs_walk_a / gfl1_bs_run / gfl1_bs_sprint).
//!   The state -> clip table is GUESSED from the names (codex cx5_sr2rig41_sr2_ped_animsets
//!   researches the retail anim-state table).
//! - Playback is frame-rate independent: phase advances by `dt * speed / clip_speed` (clips are
//!   in place, root motion is in the header) and cross-fades last a fixed time in seconds.
//! - [`skin_matrices`] / [`skin_matrices_mirror_x`]: pose -> palette. The SR2 rig bind pose is
//!   translation-only like SR1's (VERIFIED: inverse-bind = -bind position on sr2_main_rig).
//!   Whether SR2 meshes are X-mirrored against the rig like SR1 cmesh is NOT yet known
//!   (sr2chr41 reads the mesh): use the mirrored variant only if the mesh's L-* bones sit at +X.

use glam::{Mat4, Quat, Vec3};

use crate::anim::{Anim, Track, to_global};
use crate::rig::Rig;
use crate::sr2_anim::Sr2Anim;

/// An SR2 clip playable on an SR2 rig.
#[derive(Debug, Clone)]
pub struct Sr2Clip {
    pub name: String,
    pub anim: Anim,
    /// Horizontal root-motion speed of one cycle (m/s), from the clip header.
    pub root_speed: f32,
    /// Tracks that landed on a rig bone.
    pub mapped: usize,
}

impl Sr2Clip {
    /// Re-index `a` onto `rig` (SR2 rig bone i <- track for bone i). Tracks for bones the rig
    /// does not have are dropped.
    pub fn new(name: &str, a: &Sr2Anim, rig: &Rig) -> Sr2Clip {
        let mut tracks: Vec<Option<Track>> = vec![None; rig.bones.len()];
        let mut mapped = 0;
        for (b, t) in &a.tracks {
            let Some(slot) = tracks.get_mut(*b) else { continue };
            mapped += 1;
            *slot = Some(Track {
                rot_times: t.rot_times.clone(),
                rotations: t.rotations.clone(),
                pos_times: t.pos_times.clone(),
                positions: t.positions.clone(),
                weight_times: Vec::new(),
                weights: Vec::new(),
                unknown: 0,
                end: 0,
            });
        }
        let anim = Anim {
            version: 10,
            flags: a.flags as u32,
            ticks: a.ticks,
            unknown_0e: 0,
            unknown_10: 0,
            unknown_14: 0,
            animated_bones: mapped as u32,
            bone_count: rig.bones.len(),
            slot_count: 0,
            root_motion_rotation: a.root_motion_rotation,
            root_motion_translation: a.root_motion_translation,
            tracks,
            // look71: the SR2 footer record = per-key root motion curve (0 -> header root_motion_translation), as SR1's motion track
            motion: a.footer_track.as_ref().filter(|f| f.positions.len() >= 2 && f.positions.len() == f.pos_times.len()).map(|f| Track {
                // enter92: the footer also carries the root's yaw keys (VERIFIED dump s92/enter92/root_dump.txt: AUTO_EntrL_Med 53.2 -> 0 deg,
                // positions in that rotating root's frame); kept so sr2_carride::root_at87 can follow the real root path
                rot_times: if f.rotations.len() == f.rot_times.len() { f.rot_times.clone() } else { Vec::new() },
                rotations: if f.rotations.len() == f.rot_times.len() { f.rotations.clone() } else { Vec::new() },
                pos_times: f.pos_times.clone(),
                positions: f.positions.clone(),
                weight_times: Vec::new(),
                weights: Vec::new(),
                unknown: 0,
                end: 0,
            }),
            aux: None,
            aux_error: None,
        };
        Sr2Clip { name: name.to_string(), anim, root_speed: a.root_speed(), mapped }
    }

    /// Parse `.anim_pc` bytes and re-index onto `rig`.
    pub fn parse(name: &str, data: &[u8], rig: &Rig) -> sr_formats::bytes::Result<Sr2Clip> {
        Ok(Sr2Clip::new(name, &Sr2Anim::parse(data)?, rig))
    }

    pub fn duration(&self) -> f32 {
        self.anim.duration()
    }

    /// Local (rotation, translation) per rig bone at `t` seconds (clamped).
    pub fn sample_local_trs(&self, rig: &Rig, t: f32) -> Vec<(Quat, Vec3)> {
        self.anim.sample_local_trs(rig, t)
    }

    /// Model-space bone matrices at `t` seconds.
    pub fn sample(&self, rig: &Rig, t: f32) -> Vec<Mat4> {
        self.anim.sample(rig, t)
    }
}

/// Blend two local poses (per-bone slerp / lerp), `w` = weight of `b`.
pub fn blend_local(a: &[(Quat, Vec3)], b: &[(Quat, Vec3)], w: f32) -> Vec<(Quat, Vec3)> {
    let w = w.clamp(0.0, 1.0);
    a.iter()
        .zip(b)
        .map(|(&(qa, pa), &(qb, pb))| {
            let qb = if qa.dot(qb) < 0.0 { -qb } else { qb };
            (qa.slerp(qb, w).normalize(), pa.lerp(pb, w))
        })
        .collect()
}

/// Local TRS -> model-space matrices.
pub fn global_from_local(rig: &Rig, local: &[(Quat, Vec3)]) -> Vec<Mat4> {
    let m: Vec<Mat4> = local.iter().map(|&(q, p)| Mat4::from_rotation_translation(q, p)).collect();
    to_global(rig, &m)
}

/// Skinning palette: model-space pose times the rig's inverse bind (no mirroring).
pub fn skin_matrices(rig: &Rig, global: &[Mat4]) -> Vec<Mat4> {
    crate::anim::skinning_matrices(rig, global)
}

/// Skinning palette conjugated by diag(-1,1,1) (SR1 cmesh convention). Use only if the SR2
/// mesh turns out X-mirrored against the rig.
pub fn skin_matrices_mirror_x(rig: &Rig, global: &[Mat4]) -> Vec<Mat4> {
    crate::anim::mesh_skinning_matrices(rig, global)
}

/// Ambient ped animation states (maps onto sr_character::Locomotion + ped reactions).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Sr2PedState {
    Idle,
    Walk,
    Run,
    Sprint,
    /// Fleeing (sprint clip, GUESSED: retail flee set not yet identified).
    Flee,
    /// One-shot startle / react (plays once, then back to the previous loop).
    React,
}

impl Sr2PedState {
    pub const ALL: [Sr2PedState; 6] = [Self::Idle, Self::Walk, Self::Run, Self::Sprint, Self::Flee, Self::React];
    pub fn looping(self) -> bool {
        !matches!(self, Self::React)
    }
}

/// Retail clip names (lower-case, no extension) per state for the male (gml1) / female (gfl1)
/// ambient sets. First entry = default, the rest are variants. GUESSED mapping, names VERIFIED
/// present in anims.vpp_pc.
pub fn ambient_clip_names(female: bool, s: Sr2PedState) -> &'static [&'static str] {
    use Sr2PedState::*;
    match (female, s) {
        (false, Idle) => &["gml1_bs_sd", "gml1_bs_sd_b", "gml1_bs_sd_c", "gml1_bs_sd_d"],
        (false, Walk) => &["gml1_bs_walk", "gml1_bs_walk_b", "gml1_bs_walk_d", "gml1_bs_walk_e", "gml1_bs_walk_f", "gml1_bs_walk_g"],
        (false, Run) => &["gml1_bs_run"],
        (false, Sprint) | (false, Flee) => &["gml1_bs_sprint"],
        (false, React) => &["gml1_bs_sd_reac_srp", "gml1_bs_sd_reac_hrf", "gml1_bs_sd_reac_strt"],
        // Female SR2 set has no basic stand clip of its own in the BS group: uses the male one
        // (GUESSED, codex checks the retail table).
        (true, Idle) => &["gml1_bs_sd", "gml1_bs_sd_b"],
        (true, Walk) => &["gfl1_bs_walk_a", "gfl1_bs_walk_b", "gfl1_bs_walk_c", "gfl1_bs_walk_d", "gfl1_bs_walk_e", "gfl1_bs_walk_f", "gfl1_bs_walk_g"],
        (true, Run) => &["gfl1_bs_run"],
        (true, Sprint) | (true, Flee) => &["gfl1_bs_sprint"],
        (true, React) => &["gml1_bs_sd_reac_srp", "gml1_bs_sd_reac_hrf"],
    }
}

/// Loaded clips for one ped set: per state, its variants.
#[derive(Debug, Clone, Default)]
pub struct Sr2PedClips {
    pub clips: std::collections::BTreeMap<Sr2PedState, Vec<Sr2Clip>>,
}

impl Sr2PedClips {
    /// Build from a loader `get(name) -> Option<bytes>` (name lower-case without extension).
    /// States whose clips are all missing fall back: Run -> Walk, Sprint/Flee -> Run, React -> Idle.
    pub fn load(rig: &Rig, female: bool, mut get: impl FnMut(&str) -> Option<Vec<u8>>) -> Sr2PedClips {
        let mut out = Sr2PedClips::default();
        for s in Sr2PedState::ALL {
            let v: Vec<Sr2Clip> = ambient_clip_names(female, s)
                .iter()
                .filter_map(|n| get(n).and_then(|d| Sr2Clip::parse(n, &d, rig).ok()))
                .filter(|c| c.anim.ticks > 0)
                .collect();
            if !v.is_empty() {
                out.clips.insert(s, v);
            }
        }
        out
    }

    /// Clip for `s`, variant `v` (wraps), with the fallbacks above.
    pub fn get(&self, s: Sr2PedState, v: usize) -> Option<&Sr2Clip> {
        use Sr2PedState::*;
        let chain: &[Sr2PedState] = match s {
            Idle => &[Idle],
            Walk => &[Walk, Idle],
            Run => &[Run, Walk, Idle],
            Sprint | Flee => &[s, Sprint, Run, Walk, Idle],
            React => &[React, Idle],
        };
        chain.iter().find_map(|c| self.clips.get(c).filter(|l| !l.is_empty()).map(|l| &l[v % l.len()]))
    }

    /// Our ped speed -> state (thresholds GUESSED between the clips' root speeds).
    pub fn state_for_speed(&self, speed: f32, fleeing: bool) -> Sr2PedState {
        let walk = self.get(Sr2PedState::Walk, 0).map_or(1.4, |c| c.root_speed.max(0.5));
        let run = self.get(Sr2PedState::Run, 0).map_or(4.0, |c| c.root_speed.max(walk + 0.5));
        if speed < 0.15 {
            Sr2PedState::Idle
        } else if fleeing && speed > walk * 1.5 {
            Sr2PedState::Flee
        } else if speed < (walk + run) * 0.5 {
            Sr2PedState::Walk
        } else if speed < run * 1.3 {
            Sr2PedState::Run
        } else {
            Sr2PedState::Sprint
        }
    }
}

/// Cross-fade time between states (seconds of game time, any FPS). GUESSED.
pub const SR2_BLEND_SECS: f32 = 0.25;

/// Per-ped playback state (cheap, Copy).
#[derive(Debug, Clone, Copy)]
pub struct Sr2Player {
    pub state: Sr2PedState,
    pub variant: u8,
    /// Phase in the current clip, 0..1.
    pub phase: f32,
    /// Previous clip being faded out.
    pub prev: Option<(Sr2PedState, f32)>,
    /// Fade progress 0..1 (1 = done).
    pub fade: f32,
    /// State to return to after a one-shot React.
    pub after_react: Sr2PedState,
}

impl Sr2Player {
    pub fn new(state: Sr2PedState, variant: u8, phase: f32) -> Sr2Player {
        Sr2Player { state, variant, phase: phase.rem_euclid(1.0), prev: None, fade: 1.0, after_react: Sr2PedState::Idle }
    }

    fn clip<'a>(&self, set: &'a Sr2PedClips, s: Sr2PedState) -> Option<&'a Sr2Clip> {
        set.get(s, self.variant as usize)
    }

    /// Advance by `dt` seconds toward `want` moving at `speed` m/s and return the local pose.
    /// Locomotion clips play at `speed / root_speed` so the feet match the ground speed.
    pub fn advance(&mut self, set: &Sr2PedClips, rig: &Rig, want: Sr2PedState, speed: f32, dt: f32) -> Vec<(Quat, Vec3)> {
        let dt = dt.max(0.0);
        // one-shot react: finish it first, then go to the requested loop
        let target = if self.state == Sr2PedState::React && self.phase < 1.0 { Sr2PedState::React } else { want };
        if target != self.state {
            if target == Sr2PedState::React {
                self.after_react = self.state;
            }
            // matching locomotion keeps its phase (feet stay in step), others restart
            let keep = matches!(target, Sr2PedState::Walk | Sr2PedState::Run | Sr2PedState::Sprint | Sr2PedState::Flee)
                && matches!(self.state, Sr2PedState::Walk | Sr2PedState::Run | Sr2PedState::Sprint | Sr2PedState::Flee);
            self.prev = Some((self.state, self.phase));
            self.fade = 0.0;
            self.state = target;
            if !keep {
                self.phase = 0.0;
            }
        }
        let rate = |c: &Sr2Clip, s: Sr2PedState| -> f32 {
            let d = c.duration().max(1e-3);
            let k = if matches!(s, Sr2PedState::Idle | Sr2PedState::React) || c.root_speed < 0.05 {
                1.0
            } else {
                (speed / c.root_speed).clamp(0.3, 2.0)
            };
            k / d
        };
        let Some(cur) = self.clip(set, self.state) else { return rig.bones.iter().map(|b| (Quat::IDENTITY, b.local_offset)).collect() };
        let p = self.phase + dt * rate(cur, self.state);
        self.phase = if self.state.looping() { p.rem_euclid(1.0) } else { p.min(1.0) };
        let pose = cur.sample_local_trs(rig, self.phase * cur.duration());
        if self.state == Sr2PedState::React && self.phase >= 1.0 {
            // finished: start fading back to the loop we came from next call
            self.prev = Some((Sr2PedState::React, 1.0));
            self.fade = 0.0;
            self.state = if want == Sr2PedState::React { self.after_react } else { want };
            self.phase = 0.0;
        }
        self.fade = (self.fade + dt / SR2_BLEND_SECS).min(1.0);
        match self.prev {
            Some((ps, pp)) if self.fade < 1.0 => {
                let Some(pc) = self.clip(set, ps) else { return pose };
                let pp2 = if ps.looping() { (pp + dt * rate(pc, ps)).rem_euclid(1.0) } else { pp };
                self.prev = Some((ps, pp2));
                let old = pc.sample_local_trs(rig, pp2 * pc.duration());
                blend_local(&old, &pose, smooth(self.fade))
            }
            _ => {
                self.prev = None;
                pose
            }
        }
    }

    /// `advance` then model-space matrices and the skinning palette.
    pub fn advance_palette(&mut self, set: &Sr2PedClips, rig: &Rig, want: Sr2PedState, speed: f32, dt: f32, mirror_x: bool) -> Vec<Mat4> {
        let g = global_from_local(rig, &self.advance(set, rig, want, speed, dt));
        if mirror_x { skin_matrices_mirror_x(rig, &g) } else { skin_matrices(rig, &g) }
    }
}

// ---------------------------------------------------------------------------------------------
// sr2rig41: SR2 vehicle rigs (meshes.vpp_pc car_*.rig_pc etc., 36 vehicles, 149/149 retail rigs
// parse). VERIFIED from bytes: every bone is a child of `Body` (or of a door / bumper), the bind
// pose is translation only, wheels are mostly `PD_wheel_FL/FR/BL/BR` (22 of 36) at the hub
// (taxi: x +-0.749, y -0.509, z 1.657 / -1.313), doors `Door_FL/FR/BL/BR` (names vary a lot:
// door_l, ldoor, door_front_l, ...), `Hood`, `Trunk`/`Door_trunk`, windows parented to doors.
// GUESSED: the bone origin is the hinge / hub (front door origin at its front edge), car faces
// +Z with its left at -X (same as the human rig), opening axes below.
// ---------------------------------------------------------------------------------------------

/// What a vehicle rig bone does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sr2VehPart {
    /// Wheel / tyre / spinner: spins about X; `front` wheels steer about Y.
    Wheel { front: bool, left: bool },
    /// Door hinged at its bone origin, opens about Y (side doors).
    Door { front: bool, left: bool },
    Hood,
    Trunk,
    SteeringWheel,
    Other,
}

/// Classify a vehicle rig's bones by name + bind position.
pub fn classify_vehicle_rig(rig: &Rig) -> Vec<Sr2VehPart> {
    let bp = rig.bind_positions();
    // wheelbase centre: mean z of the wheels if any, else 0
    let wz: Vec<f32> = rig.bones.iter().zip(&bp).filter(|(b, _)| is_wheel(&b.name)).map(|(_, p)| p.z).collect();
    let cz = if wz.is_empty() { 0.0 } else { (wz.iter().cloned().fold(f32::MAX, f32::min) + wz.iter().cloned().fold(f32::MIN, f32::max)) * 0.5 };
    let mut parts: Vec<Sr2VehPart> = rig.bones
        .iter()
        .zip(&bp)
        .map(|(b, p)| {
            let n = b.name.to_ascii_lowercase();
            let parent_is_body = b.parent.is_none_or(|q| rig.bones[q].parent.is_none());
            if is_wheel(&n) {
                Sr2VehPart::Wheel { front: p.z > cz, left: p.x < 0.0 }
            } else if n.contains("steering") {
                Sr2VehPart::SteeringWheel
            } else if !parent_is_body {
                Sr2VehPart::Other
            } else if n.starts_with("hood") && !n.contains("ornament") {
                Sr2VehPart::Hood
            } else if n.starts_with("trunk") && !n.contains("topper") || n == "door_trunk" || n.starts_with("tailgate") && !n.contains("_") {
                Sr2VehPart::Trunk
            } else if n.contains("door") && !["win", "handle", "trim", "sill", "hinge", "border", "off", "int_", "hatch", "_side", "roof"].iter().any(|k| n.contains(k)) && p.x.abs() > 0.5 {
                Sr2VehPart::Door { front: p.z > cz, left: p.x < 0.0 }
            } else {
                Sr2VehPart::Other
            }
        })
        .collect();
    // per side, the door with the largest z is the front one, the others rear (VERIFIED against
    // names on taxi/police/limo/pickup04: hinge z orders the doors; wheelbase centre does not)
    for left in [true, false] {
        let doors: Vec<usize> = (0..parts.len()).filter(|&i| matches!(parts[i], Sr2VehPart::Door { left: l, .. } if l == left)).collect();
        let front = doors.iter().copied().max_by(|&a, &b| bp[a].z.total_cmp(&bp[b].z));
        for &i in &doors {
            parts[i] = Sr2VehPart::Door { front: Some(i) == front, left };
        }
    }
    parts
}

fn is_wheel(n: &str) -> bool {
    let n = n.to_ascii_lowercase();
    (n.contains("wheel") || n.starts_with("tire") || n.contains("spinner")) && !n.contains("cover") && !n.contains("spindle") && !n.contains("steering")
}

/// Max opening angles (radians), GUESSED.
pub const SR2_DOOR_OPEN: f32 = 1.2; // ~70 deg
pub const SR2_HOOD_OPEN: f32 = 1.0;
pub const SR2_TRUNK_OPEN: f32 = 1.2;
/// Max dangle of other hinged parts (bumpers), radians. GUESSED. // sr2rig42
pub const SR2_DANGLE: f32 = 0.6;

/// Live state of a vehicle's moving parts.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sr2VehicleState {
    /// Wheel roll angle (radians, + = rolling forward), per corner FL, FR, BL, BR.
    pub wheel_spin: [f32; 4],
    /// Front wheel steer angle (radians, + = to the left).
    pub steer: f32,
    /// Door open 0..1 per FL, FR, BL, BR.
    pub doors: [f32; 4],
    pub hood: f32,
    pub trunk: f32,
}

impl Sr2VehicleState {
    /// Roll every wheel by distance / radius (call per frame with the frame's travel; FPS-free).
    pub fn roll(&mut self, distance: f32, radius: f32) {
        let d = distance / radius.max(0.05);
        for w in &mut self.wheel_spin {
            *w = (*w + d).rem_euclid(std::f32::consts::TAU);
        }
    }
}

fn corner(front: bool, left: bool) -> usize {
    match (front, left) {
        (true, true) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (false, false) => 3,
    }
}

/// Model-space bone matrices of a vehicle rig for `st` (parts from [`classify_vehicle_rig`]).
pub fn vehicle_pose(rig: &Rig, parts: &[Sr2VehPart], st: &Sr2VehicleState) -> Vec<Mat4> {
    let local: Vec<Mat4> = rig
        .bones
        .iter()
        .zip(parts)
        .map(|(b, part)| {
            let q = match *part {
                Sr2VehPart::Wheel { front, left } => {
                    let spin = Quat::from_rotation_x(st.wheel_spin[corner(front, left)]);
                    if front { Quat::from_rotation_y(st.steer) * spin } else { spin }
                }
                // left doors swing their rear edge to -X (rotation +Y), right doors to +X
                Sr2VehPart::Door { front, left } => {
                    let a = st.doors[corner(front, left)].clamp(0.0, 1.0) * SR2_DOOR_OPEN;
                    Quat::from_rotation_y(if left { a } else { -a })
                }
                // hood hinged at its rear edge: front lifts (+Y) = rotation -X
                Sr2VehPart::Hood => Quat::from_rotation_x(-st.hood.clamp(0.0, 1.0) * SR2_HOOD_OPEN),
                // trunk hinged at its front edge, extends to -Z: lifts with rotation +X
                Sr2VehPart::Trunk => Quat::from_rotation_x(st.trunk.clamp(0.0, 1.0) * SR2_TRUNK_OPEN),
                Sr2VehPart::SteeringWheel => Quat::from_rotation_z(-st.steer * 8.0),
                Sr2VehPart::Other => Quat::IDENTITY,
            };
            Mat4::from_rotation_translation(q, b.local_offset)
        })
        .collect();
    to_global(rig, &local)
}

// ---------------------------------------------------------------------------------------------
// sr2rig42: hinges + steering straight from the car_pc part list (sr-formats sr2_vehicle.rs), so
// all 130 vehicles get doors / hood / trunk, not only the 36 with a rig_pc.
// VERIFIED (job qa19_4456, all retail vehicles, _engine_scratch/s42/sr2/sr2rig42/car_hinges.txt):
// - hinged parts have part kind 4 (= SR1 PartKind::Hinged): 496 parts, all named door/hood/trunk.
// - the part ORIGIN is the hinge: doors' mesh bbox z max = 0 (origin at the front edge, outer
//   skin: taxi Door_FL bbox x 0..0.41 z -1.36..0) on 207/342 doors exactly and most others within
//   0.25 m (exotics/scissor doors differ), hoods start at their origin and extend +Z (74/83),
//   trunks extend -Z from it (67/71).
// - steering parts have kind 23 (bike Handlebars, ATV handlebars, wavecraft); front wheel is a
//   child. Steering axis = the part's local Y (GUESSED; raked fork on choppers).
// Opening direction is not stored: it is chosen from the mesh (door swings its far edge outward,
// hood / trunk lift their far edge). Max angles GUESSED (SR2_DOOR_OPEN etc.).
// ---------------------------------------------------------------------------------------------

/// What a hinged SR2 part is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sr2HingeKind {
    Door { front: bool, left: bool },
    Hood,
    Trunk,
    /// Other kind-4 part (bumpers): hinged at one end, `transform(x)` lets it dangle (damage).
    Other,
}

/// One hinged part, everything in car space (SR2 file axes: x right, y up, z forward).
#[derive(Debug, Clone, PartialEq)]
pub struct Sr2Hinge {
    pub part: usize,
    pub name: String,
    pub kind: Sr2HingeKind,
    /// Hinge point (car space) = part origin.
    pub pivot: Vec3,
    /// Unit axis; a POSITIVE rotation about it opens the part.
    pub axis: Vec3,
    pub max_angle: f32,
    /// This part and every descendant (windows, handles ...): move them all.
    pub subtree: Vec<usize>,
}

impl Sr2Hinge {
    /// Car-space matrix for `open` 0..1 (apply to car-space vertices of `subtree`).
    pub fn transform(&self, open: f32) -> Mat4 {
        let a = open.clamp(0.0, 1.0) * self.max_angle;
        Mat4::from_translation(self.pivot) * Mat4::from_axis_angle(self.axis, a) * Mat4::from_translation(-self.pivot)
    }
    /// Same hinge after mirroring the car in X (engine space when the mesh is x-mirrored):
    /// pivot.x negated; a rotation about u by a becomes a rotation about M*u by -a.
    pub fn mirror_x(&self) -> Sr2Hinge {
        let mut h = self.clone();
        h.pivot.x = -h.pivot.x;
        h.axis = Vec3::new(self.axis.x, -self.axis.y, -self.axis.z);
        h.kind = match self.kind {
            Sr2HingeKind::Door { front, left } => Sr2HingeKind::Door { front, left: !left },
            k => k,
        };
        h
    }
}

/// Steering part (handlebars / steering column): rotate `subtree` about `axis` through `pivot`.
#[derive(Debug, Clone, PartialEq)]
pub struct Sr2Steer {
    pub part: usize,
    pub name: String,
    pub pivot: Vec3,
    /// Unit axis (the part's local Y, pointing down so that) positive angle = steer left (front
    /// wheel points to -X). Bikes: rake VERIFIED plausible (rocket 20 deg, chopper 48 deg back);
    /// bike_dirt01 handle_bars local Y tilts FORWARD 63 deg - suspect, check in game.
    pub axis: Vec3,
    pub subtree: Vec<usize>,
    /// Max steer angle (rad): retail record (rocket01 handlebars 25 deg) or GUESSED 0.6.
    pub max_angle: f32,
}

impl Sr2Steer {
    pub fn transform(&self, angle: f32) -> Mat4 {
        Mat4::from_translation(self.pivot) * Mat4::from_axis_angle(self.axis, angle) * Mat4::from_translation(-self.pivot)
    }
    pub fn mirror_x(&self) -> Sr2Steer {
        let mut s = self.clone();
        s.pivot.x = -s.pivot.x;
        s.axis = Vec3::new(self.axis.x, -self.axis.y, -self.axis.z);
        s
    }
}

fn v3(a: [f32; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}
fn m3(r: &[f32; 9], v: Vec3) -> Vec3 {
    Vec3::new(r[0] * v.x + r[1] * v.y + r[2] * v.z, r[3] * v.x + r[4] * v.y + r[5] * v.z, r[6] * v.x + r[7] * v.y + r[8] * v.z)
}

/// Every part index under `root` (inclusive).
pub fn sr2_part_subtree(v: &sr_formats::sr2_vehicle::Sr2Vehicle, root: usize) -> Vec<usize> {
    (0..v.parts.len())
        .filter(|&i| {
            let mut c = i as i32;
            for _ in 0..64 {
                if c == root as i32 {
                    return true;
                }
                if c < 0 || c as usize >= v.parts.len() {
                    return false;
                }
                c = v.parts[c as usize].parent;
            }
            false
        })
        .collect()
}

/// Car-space centre of the meshes under `root`, if any.
fn subtree_centre(v: &sr_formats::sr2_vehicle::Sr2Vehicle, sub: &[usize]) -> Option<Vec3> {
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    let mut any = false;
    for &i in sub {
        let Some((a, b)) = v.parts[i].block.and_then(|b| v.blocks.get(b)).and_then(|b| b.lods.first()).and_then(|l| l.bbox()) else { continue };
        let (r, t) = v.part_world(i);
        for k in 0..8 {
            let c = Vec3::new(if k & 1 == 0 { a[0] } else { b[0] }, if k & 2 == 0 { a[1] } else { b[1] }, if k & 4 == 0 { a[2] } else { b[2] });
            let w = m3(&r, c) + v3(t);
            lo = lo.min(w);
            hi = hi.max(w);
            any = true;
        }
    }
    any.then(|| (lo + hi) * 0.5)
}

/// Hinged parts (kind 4) of an SR2 vehicle with pivot / opening axis in car space.
pub fn sr2_vehicle_hinges(v: &sr_formats::sr2_vehicle::Sr2Vehicle) -> Vec<Sr2Hinge> {
    let mut out: Vec<Sr2Hinge> = Vec::new();
    for (i, p) in v.parts.iter().enumerate() {
        if p.kind != 4 {
            continue;
        }
        let n = p.name.to_ascii_lowercase();
        let (_, t) = v.part_world(i);
        let pivot = v3(t);
        let sub = sr2_part_subtree(v, i);
        let kind = if n.starts_with("hood") || n.contains("bonnet") {
            Sr2HingeKind::Hood
        } else if ["trunk", "tailgate", "hatch", "boot"].iter().any(|k| n.contains(k)) {
            Sr2HingeKind::Trunk
        } else if n.contains("door") {
            Sr2HingeKind::Door { front: true, left: pivot.x < 0.0 }
        } else {
            Sr2HingeKind::Other
        };
        // centre of the moving mesh relative to the hinge (fallback: typical shape)
        let c = subtree_centre(v, &sub).map(|c| c - pivot).unwrap_or(match kind {
            Sr2HingeKind::Hood => Vec3::Z,
            _ => -Vec3::Z,
        });
        let bumper = n.contains("bumper");
        let (axis, max_angle) = match kind {
            Sr2HingeKind::Door { .. } => (Vec3::Y, SR2_DOOR_OPEN),
            Sr2HingeKind::Hood => (Vec3::X, SR2_HOOD_OPEN),
            Sr2HingeKind::Trunk => (Vec3::X, SR2_TRUNK_OPEN),
            Sr2HingeKind::Other => {
                let ax = Vec3::Y.cross(c);
                (if ax.length() > 1e-3 { ax.normalize() } else { Vec3::Z }, SR2_DANGLE)
            }
        };
        // sign: bumpers dangle (far end drops); everything else opens AWAY from the car centre
        // (doors: |x| grows; others: up + |z| grows): doors swing out, hoods lift, tailgates fold
        // down, top-hinged trunks lift.
        let far = pivot + c;
        let moved = |s: f32| (Mat4::from_translation(pivot) * Mat4::from_axis_angle(axis * s, max_angle) * Mat4::from_translation(-pivot)).transform_point3(far);
        // sr2rig43: doors score by horizontal distance from the car origin (x^2+z^2), not |x|: rear
        // barn doors hinged at the outer corner tie on |x| and opened INTO the cargo bay (retail
        // hinge records disagreed on 22/441, job qa19_4464); |z| breaks the tie the retail way.
        let score = |s: f32| if bumper { -moved(s).y } else if matches!(kind, Sr2HingeKind::Door { .. }) { let m = moved(s); m.x * m.x + m.z * m.z } else { moved(s).y + moved(s).z.abs() };
        let axis = if score(1.0) >= score(-1.0) { axis } else { -axis };
        out.push(Sr2Hinge { part: i, name: p.name.clone(), kind, pivot, axis, max_angle, subtree: sub });
    }
    // front door per side = largest hinge z (as for rig doors)
    for left in [true, false] {
        let doors: Vec<usize> = (0..out.len()).filter(|&k| matches!(out[k].kind, Sr2HingeKind::Door { left: l, .. } if l == left)).collect();
        let front = doors.iter().copied().max_by(|&a, &b| out[a].pivot.z.total_cmp(&out[b].pivot.z));
        for &k in &doors {
            out[k].kind = Sr2HingeKind::Door { front: Some(k) == front, left };
        }
    }
    out
}

// sr2rig42: RETAIL hinge records (codex cx5_sr2rig42_sr2_hinge_limits, VERIFIED on taxi/sports06/
// pickup06/rocket01): part record (584 B at 0x124 + 584*i, count u32 at 0x120) +0x4c = u32 CPU
// file offset (0 = none, e.g. taxi bumpers) of 7 f32: axis[3], pivot[3], limit (rad). Taxi doors
// 90 deg, hood/trunk 60, sports06 hood/trunk 65, pickup tailgate 100, rocket01 handlebars 25.
// Sign: retail axis = MINUS our opening axis (SR1/SR2 conjugate-quaternion convention; checked
// against the mesh-derived axes on all vehicles by sr2rig42_retail_hinges).

/// Retail (axis, pivot, limit_rad) per part of a `.car_pc` (None = no hinge record).
pub fn sr2_hinge_records(cpu: &[u8]) -> Vec<Option<(Vec3, Vec3, f32)>> {
    let u32_at = |o: usize| cpu.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let f32_at = |o: usize| u32_at(o).map(f32::from_bits);
    let n = u32_at(0x120).unwrap_or(0) as usize;
    (0..n.min(1024))
        .map(|i| {
            let ptr = u32_at(0x124 + 584 * i + 0x4c)? as usize;
            if ptr == 0 || ptr + 28 > cpu.len() {
                return None;
            }
            let f: Vec<f32> = (0..7).map(|k| f32_at(ptr + 4 * k).unwrap_or(f32::NAN)).collect();
            let axis = Vec3::new(f[0], f[1], f[2]);
            let pivot = Vec3::new(f[3], f[4], f[5]);
            let ok = f.iter().all(|x| x.is_finite()) && (axis.length() - 1.0).abs() < 0.05 && f[6] > 0.0 && f[6] < 3.2;
            ok.then_some((axis.normalize(), pivot, f[6]))
        })
        .collect()
}

/// `.car_pc` bytes of a retail vehicle from the SR2 install (cached install lookup).
pub fn sr2_car_cpu(name: &str) -> Option<Vec<u8>> {
    use std::sync::OnceLock;
    static I: OnceLock<Option<sr_formats::sr2_tables::Sr2Install>> = OnceLock::new();
    let inst = I.get_or_init(sr_formats::sr2_tables::Sr2Install::find_default).as_ref()?;
    inst.read(&format!("{}.car_pc", name.trim_end_matches(".car_pc")))
}

/// [`sr2_vehicle_hinges`] with the retail axis + limit where the part has a hinge record
/// (`cpu` = the vehicle's .car_pc bytes, e.g. [`sr2_car_cpu`]). Parts without a record keep the
/// mesh-derived axis and the GUESSED angle. Prefer this one.
pub fn sr2_vehicle_hinges_retail(v: &sr_formats::sr2_vehicle::Sr2Vehicle, cpu: &[u8]) -> Vec<Sr2Hinge> {
    let rec = sr2_hinge_records(cpu);
    let mut hs = sr2_vehicle_hinges(v);
    for h in &mut hs {
        if let Some(Some((axis, _pivot, limit))) = rec.get(h.part) {
            h.axis = -*axis;
            h.max_angle = *limit;
        }
    }
    hs
}

/// [`sr2_vehicle_steer`] with the retail axis line + max steer angle where present.
pub fn sr2_vehicle_steer_retail(v: &sr_formats::sr2_vehicle::Sr2Vehicle, cpu: &[u8]) -> Vec<Sr2Steer> {
    let rec = sr2_hinge_records(cpu);
    let mut ss = sr2_vehicle_steer(v);
    for st in &mut ss {
        if let Some(Some((axis, _pivot, limit))) = rec.get(st.part) {
            // keep the "+angle = steer left" orientation (axis.y < 0, see Sr2Steer)
            st.axis = if axis.y < 0.0 { *axis } else { -*axis };
            st.max_angle = *limit;
        }
    }
    ss
}

/// Steering parts (kind 23) of an SR2 vehicle (bikes, ATV, jet ski).
pub fn sr2_vehicle_steer(v: &sr_formats::sr2_vehicle::Sr2Vehicle) -> Vec<Sr2Steer> {
    v.parts
        .iter()
        .enumerate()
        .filter(|(_, p)| p.kind == 23)
        .map(|(i, p)| {
            let (r, t) = v.part_world(i);
            let ax = m3(&r, Vec3::Y).normalize_or(Vec3::Y);
            // +angle about +Y turns +Z toward +X (right) -> negate so +angle = steer left
            let ax = if ax.y < 0.0 { ax } else { -ax };
            Sr2Steer { part: i, name: p.name.clone(), pivot: v3(t), axis: ax, subtree: sr2_part_subtree(v, i), max_angle: 0.6 }
        })
        .collect()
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
    fn sr1_rig() -> Rig {
        Rig::parse(&std::fs::read(scratch().join("s37/sr2/gml1.rig_xbox2")).unwrap()).unwrap()
    }
    /// Case-insensitive lookup in the extracted anims.vpp_pc set.
    fn loader() -> impl FnMut(&str) -> Option<Vec<u8>> {
        let dir = scratch().join("s36/sr2/anims_all");
        let mut idx = std::collections::HashMap::new();
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            let n = p.file_stem().unwrap().to_string_lossy().to_ascii_lowercase();
            idx.insert(n, p);
        }
        move |n: &str| idx.get(&n.to_ascii_lowercase()).and_then(|p| std::fs::read(p).ok())
    }
    fn pos(rig: &Rig, g: &[Mat4], name: &str) -> Vec3 {
        g[rig.find(name).unwrap()].w_axis.truncate()
    }

    #[test]
    fn sr2rig41_ambient_sets_load() {
        let rig = rig();
        for female in [false, true] {
            let mut get = loader();
            for s in Sr2PedState::ALL {
                for n in ambient_clip_names(female, s) {
                    let d = get(n).unwrap_or_else(|| panic!("{n} missing"));
                    let c = Sr2Clip::parse(n, &d, &rig).unwrap_or_else(|e| panic!("{n}: {e}"));
                    assert!(c.mapped >= 40, "{n}: {} tracks", c.mapped);
                    for k in 0..8 {
                        let g = c.sample(&rig, c.duration() * k as f32 / 8.0);
                        assert!(g.iter().all(|m| m.is_finite()), "{n}");
                    }
                    eprintln!("sr2rig41: {n:24} {:3} tracks {:5.2} s root {:5.2} m/s", c.mapped, c.duration(), c.root_speed);
                }
            }
            let set = Sr2PedClips::load(&rig, female, loader());
            assert_eq!(set.clips.len(), 6, "female {female}");
        }
    }

    /// Walk / run cycles: hips at standing height, feet touch the ground and alternate.
    #[test]
    fn sr2rig41_walk_feet_plant_and_alternate() {
        let rig = rig();
        let mut get = loader();
        for n in ["gml1_bs_walk", "gml1_bs_run", "gml1_bs_sprint", "gfl1_bs_walk_a"] {
            let c = Sr2Clip::parse(n, &get(n).unwrap(), &rig).unwrap();
            let (mut lo, mut hip_min, mut hip_max) = (f32::MAX, f32::MAX, f32::MIN);
            let (mut l_ahead, mut r_ahead) = (0, 0);
            for k in 0..60 {
                let g = c.sample(&rig, c.duration() * k as f32 / 60.0);
                let (l, r, h) = (pos(&rig, &g, "L-Foot"), pos(&rig, &g, "R-Foot"), pos(&rig, &g, "Pelvis"));
                lo = lo.min(l.y).min(r.y);
                hip_min = hip_min.min(h.y);
                hip_max = hip_max.max(h.y);
                if l.z > r.z + 0.1 { l_ahead += 1 }
                if r.z > l.z + 0.1 { r_ahead += 1 }
            }
            eprintln!("sr2rig41: {n}: lowest foot {lo:.3} m, pelvis {hip_min:.3}..{hip_max:.3} m, L ahead {l_ahead}/60, R ahead {r_ahead}/60");
            assert!((0.0..0.2).contains(&lo), "{n}: lowest foot {lo}");
            assert!(hip_min > 0.7 && hip_max < 1.15, "{n}: pelvis {hip_min}..{hip_max}");
            assert!(l_ahead >= 8 && r_ahead >= 8, "{n}: feet do not alternate {l_ahead} {r_ahead}");
        }
    }

    /// Same game time at 30 / 60 / 144 / 240 Hz gives the same pose (no FPS dependence).
    #[test]
    fn sr2rig41_player_fps_independent() {
        let rig = rig();
        let set = Sr2PedClips::load(&rig, false, loader());
        let run = |hz: f32| {
            let mut p = Sr2Player::new(Sr2PedState::Idle, 1, 0.0);
            let steps = (hz * 3.0).round() as usize;
            let mut last = Vec::new();
            for i in 0..steps {
                let t = i as f32 / hz;
                let (want, v) = if t < 1.0 { (Sr2PedState::Idle, 0.0) } else if t < 2.0 { (Sr2PedState::Walk, 1.4) } else { (Sr2PedState::Run, 4.0) };
                last = global_from_local(&rig, &p.advance(&set, &rig, want, v, 1.0 / hz));
            }
            (p, last)
        };
        let (a, ga) = run(30.0);
        for hz in [60.0, 144.0, 240.0] {
            let (b, gb) = run(hz);
            assert_eq!(a.state, b.state);
            assert!((a.phase - b.phase).abs() < 2e-3, "{hz} Hz phase {} vs {}", a.phase, b.phase);
            let worst = ga.iter().zip(&gb).map(|(x, y)| (x.w_axis - y.w_axis).length()).fold(0.0, f32::max);
            assert!(worst < 0.01, "{hz} Hz pose differs by {worst} m");
        }
    }

    /// Skinning: bind pose -> identity palette; posed palette moves a bind vertex with its bone.
    #[test]
    fn sr2rig41_palette() {
        let rig = rig();
        let g = rig.bind_global();
        for m in skin_matrices(&rig, &g) {
            assert!(m.abs_diff_eq(Mat4::IDENTITY, 1e-4));
        }
        let set = Sr2PedClips::load(&rig, false, loader());
        let mut p = Sr2Player::new(Sr2PedState::Walk, 0, 0.25);
        let pal = p.advance_palette(&set, &rig, Sr2PedState::Walk, 1.4, 0.0, false);
        let gp = global_from_local(&rig, &p.advance(&set, &rig, Sr2PedState::Walk, 1.4, 0.0));
        let h = rig.find("Head").unwrap();
        let bind_head = rig.bind_positions()[h];
        let moved = pal[h].transform_point3(bind_head);
        assert!((moved - gp[h].w_axis.truncate()).length() < 1e-4);
        assert_eq!(pal.len(), 127);
    }

    /// SR2 walk -> SR1 rig -> back to SR2: shared bones keep their rotations.
    #[test]
    fn sr2rig41_retarget_round_trip() {
        let (rig, sr1) = (rig(), sr1_rig());
        let a = Sr2Anim::parse(&loader()("gml1_bs_walk").unwrap()).unwrap();
        let c2 = Sr2Clip::new("w", &a, &rig);
        let (on1, m1) = crate::sr2_retarget::retarget(&c2.anim, &rig, &sr1, Default::default());
        let (back, m2) = crate::sr2_retarget::retarget(&on1, &sr1, &rig, Default::default());
        assert!(m1 >= 35 && m2 == m1, "{m1} {m2}");
        let t = c2.duration() * 0.4;
        let (x, y) = (c2.sample_local_trs(&rig, t), back.sample_local_trs(&rig, t));
        let mut n = 0;
        for (i, b) in rig.bones.iter().enumerate() {
            if back.tracks[i].is_some() {
                assert!(x[i].0.dot(y[i].0).abs() > 0.9999, "{}", b.name);
                n += 1;
            }
        }
        eprintln!("sr2rig41: retarget SR2->SR1 {m1} tracks, back {m2}, {n} rotations identical");
    }

    /// Every .rig_pc in the retail meshes.vpp_pc parses; writes rigs/<name>.rig_pc and
    /// rigs_summary.txt (bones, parents, names; tags) to $SR2RIG41_OUT.
    #[test]
    #[ignore]
    fn sr2rig41_all_retail_rigs() {
        use sr_formats::sr2_vpp::{find_sr2_install, Sr2Vpp};
        let Some(dir) = find_sr2_install() else { eprintln!("no SR2 install"); return };
        let out = std::env::var_os("SR2RIG41_OUT").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        std::fs::create_dir_all(out.join("rigs")).unwrap();
        let v = Sr2Vpp::open(dir.join("meshes.vpp_pc")).unwrap();
        let (mut ok, mut n, mut s) = (0, 0, String::new());
        for e in v.entries.iter().filter(|e| e.name.to_ascii_lowercase().ends_with(".rig_pc")) {
            n += 1;
            let d = v.read(e).unwrap();
            std::fs::write(out.join("rigs").join(&e.name), &d).unwrap();
            match parse_sr2_rig(&d) {
                Ok(r) => {
                    ok += 1;
                    s += &format!("RIG {} bones {} main {} tags {}\n", e.name, r.bones.len(), r.main_bone_count, r.tags.len());
                    let bp = r.bind_positions();
                    for (i, b) in r.bones.iter().enumerate() {
                        s += &format!("  b{i} {} <{} at ({:.3},{:.3},{:.3})\n", b.name, b.parent.map_or(-1, |p| p as i32), bp[i].x, bp[i].y, bp[i].z);
                    }
                    for t in &r.tags {
                        s += &format!("  tag {} bone {} ({:.3},{:.3},{:.3})\n", t.name, t.bone, t.translation.x, t.translation.y, t.translation.z);
                    }
                }
                Err(err) => s += &format!("RIG {} ERR {err}\n", e.name),
            }
        }
        std::fs::write(out.join("rigs_summary.txt"), s).unwrap();
        eprintln!("sr2rig41: {ok}/{n} retail rig_pc parse");
        assert_eq!(ok, n);
    }

    /// Vehicle rigs: taxi parts classified; wheels spin about their hub, doors swing outward.
    #[test]
    #[ignore]
    fn sr2rig41_vehicle_rigs() {
        let Some(out) = std::env::var_os("SR2RIG41_OUT").map(PathBuf::from) else { return };
        let mut s = String::new();
        let (mut cars, mut with4) = (0, 0);
        for e in std::fs::read_dir(out.join("rigs")).unwrap() {
            let p = e.unwrap().path();
            let n = p.file_name().unwrap().to_string_lossy().to_string();
            if !["car_", "suv_", "truck_", "van_", "sp_", "wagon_", "bike_"].iter().any(|k| n.starts_with(k)) {
                continue;
            }
            let r = parse_sr2_rig(&std::fs::read(&p).unwrap()).unwrap();
            let parts = classify_vehicle_rig(&r);
            let count = |f: &dyn Fn(&Sr2VehPart) -> bool| parts.iter().filter(|p| f(p)).count();
            let w = count(&|p| matches!(p, Sr2VehPart::Wheel { .. }));
            let d = count(&|p| matches!(p, Sr2VehPart::Door { .. }));
            cars += 1;
            with4 += (w >= 4) as usize;
            let names = |f: &dyn Fn(&Sr2VehPart) -> bool| r.bones.iter().zip(&parts).filter(|(_, p)| f(p)).map(|(b, p)| format!("{}={:?}", b.name, p)).collect::<Vec<_>>().join(" ");
            s += &format!("{n}: wheels {w} doors {d} | {} | {} | {}\n", names(&|p| matches!(p, Sr2VehPart::Wheel { .. })), names(&|p| matches!(p, Sr2VehPart::Door { .. })), names(&|p| matches!(p, Sr2VehPart::Hood | Sr2VehPart::Trunk | Sr2VehPart::SteeringWheel)));
            // pose: everything finite; wheel hubs stay put while spinning; open doors move out
            let st = Sr2VehicleState { wheel_spin: [1.0; 4], steer: 0.4, doors: [1.0; 4], hood: 1.0, trunk: 1.0 };
            let g0 = vehicle_pose(&r, &parts, &Default::default());
            let g = vehicle_pose(&r, &parts, &st);
            assert!(g.iter().all(|m| m.is_finite()), "{n}");
            for (i, part) in parts.iter().enumerate() {
                let top = r.bones[i].parent.is_none_or(|q| r.bones[q].parent.is_none());
                if let (Sr2VehPart::Wheel { .. }, true) = (part, top) {
                    assert!((g[i].w_axis - g0[i].w_axis).length() < 1e-4, "{n} wheel hub moved");
                }
            }
            for (i, part) in parts.iter().enumerate() {
                if let Sr2VehPart::Door { left, .. } = *part {
                    // a point 0.8 m behind the hinge moves outward
                    let q = g[i].transform_point3(Vec3::new(0.0, 0.0, -0.8));
                    let q0 = g0[i].transform_point3(Vec3::new(0.0, 0.0, -0.8));
                    assert!(if left { q.x < q0.x - 0.3 } else { q.x > q0.x + 0.3 }, "{n} door {} opens inward", r.bones[i].name);
                }
            }
        }
        std::fs::write(out.join("vehicle_parts.txt"), &s).unwrap();
        eprintln!("sr2rig41: {cars} vehicle rigs, {with4} with >= 4 wheels classified");
        assert!(cars >= 30 && with4 >= 28, "{cars} {with4}");
    }

    /// Writes bone positions of sampled frames for an offline stick-figure render:
    /// $SR2RIG41_OUT/pose_<clip>.txt lines "frame bone parent x y z".
    #[test]
    #[ignore]
    fn sr2rig41_dump_poses() {
        let Some(out) = std::env::var_os("SR2RIG41_OUT").map(PathBuf::from) else { return };
        std::fs::create_dir_all(&out).unwrap();
        let rig = rig();
        let mut get = loader();
        for n in ["gml1_bs_sd", "gml1_bs_walk", "gml1_bs_run", "gml1_bs_sprint", "gfl1_bs_walk_a", "gml1_bs_sd_reac_srp"] {
            let c = Sr2Clip::parse(n, &get(n).unwrap(), &rig).unwrap();
            let mut s = String::new();
            for f in 0..8 {
                let g = c.sample(&rig, c.duration() * f as f32 / 8.0);
                for (i, b) in rig.bones.iter().enumerate().take(rig.main_bone_count) {
                    let p = g[i].w_axis;
                    s += &format!("{f} {i} {} {:.4} {:.4} {:.4}\n", b.parent.map_or(-1, |p| p as i32), p.x, p.y, p.z);
                }
            }
            std::fs::write(out.join(format!("pose_{n}.txt")), s).unwrap();
        }
    }

    /// sr2rig42: hinges on retail vehicles (SR2 install). Taxi: 4 doors + hood + trunk, doors
    /// swing outward, hood/trunk lift; every vehicle's hinges open without NaN.
    #[test]
    #[ignore]
    fn sr2rig42_retail_hinges() {
        use sr_formats::sr2_vehicle::{list_sr2_vehicles, load_sr2_vehicle};
        let v = load_sr2_vehicle("car_4dr_taxi01").unwrap();
        let h = sr2_vehicle_hinges(&v);
        let doors = h.iter().filter(|x| matches!(x.kind, Sr2HingeKind::Door { .. })).count();
        eprintln!("sr2rig42 taxi hinges: {:?}", h.iter().map(|x| (&x.name, x.kind, x.pivot, x.axis, x.subtree.len())).collect::<Vec<_>>());
        assert_eq!(doors, 4);
        assert_eq!(h.iter().filter(|x| x.kind == Sr2HingeKind::Hood).count(), 1);
        assert_eq!(h.iter().filter(|x| x.kind == Sr2HingeKind::Trunk).count(), 1);
        for x in &h {
            let far = subtree_centre(&v, &x.subtree).unwrap();
            let moved = x.transform(1.0).transform_point3(far);
            match x.kind {
                Sr2HingeKind::Door { left, front } => {
                    assert!(if left { moved.x < far.x - 0.2 } else { moved.x > far.x + 0.2 }, "{} {far} -> {moved}", x.name);
                    let want_front = x.name.to_ascii_lowercase().contains("f");
                    assert_eq!(front, want_front, "{}", x.name);
                }
                Sr2HingeKind::Other => assert!(moved.y < far.y - 0.2, "{} {far} -> {moved}", x.name),
                _ => assert!(moved.y > far.y + 0.2, "{} {far} -> {moved}", x.name),
            }
            // mirrored hinge moves the mirrored point to the mirrored result
            let m = x.mirror_x();
            let fm = Vec3::new(-far.x, far.y, far.z);
            let mm = m.transform(1.0).transform_point3(fm);
            assert!((mm - Vec3::new(-moved.x, moved.y, moved.z)).length() < 1e-3, "{} mirror", x.name);
        }
        let (mut nv, mut nh, mut ns, mut up_ok, mut up_all) = (0, 0, 0, 0, 0);
        let (mut road_ok, mut road_all) = (0, 0);
        for n in list_sr2_vehicles().unwrap() {
            let Ok(v) = load_sr2_vehicle(&n) else { continue };
            nv += 1;
            for x in sr2_vehicle_hinges(&v) {
                nh += 1;
                assert!(x.transform(0.7).is_finite(), "{n} {}", x.name);
                if let Some(far) = subtree_centre(&v, &x.subtree) {
                    let moved = x.transform(1.0).transform_point3(far);
                    up_all += 1;
                    let ok = match x.kind {
                        Sr2HingeKind::Door { .. } => (moved.x - far.x).abs() > 0.1 && (moved.x.abs() >= far.x.abs() - 0.05),
                        _ if x.name.to_ascii_lowercase().contains("bumper") => moved.y < far.y,
                        _ => moved.y + moved.z.abs() > far.y + far.z.abs() + 0.02,
                    };
                    let road = ["car_", "suv_", "truck_", "van_", "wagon_"].iter().any(|k| n.starts_with(k)) && x.kind != Sr2HingeKind::Other;
                    if road {
                        road_all += 1;
                        if ok { road_ok += 1 }
                    }
                    if ok { up_ok += 1 } else { eprintln!("sr2rig42   odd hinge {n} {} {:?} {far} -> {moved}", x.name, x.kind) }
                }
            }
            for st in sr2_vehicle_steer(&v) {
                ns += 1;
                eprintln!("sr2rig42 steer {n} {} pivot {} axis {} sub {}", st.name, st.pivot, st.axis, st.subtree.len());
            }
        }
        eprintln!("sr2rig42 hinges: {nv} vehicles, {nh} hinges ({up_ok}/{up_all} open outward; road car doors/hood/trunk {road_ok}/{road_all}), {ns} steer parts");
        assert!(nv >= 130 && nh >= 400);
        assert!(road_ok * 100 >= road_all * 97, "{road_ok}/{road_all}");
    }

    /// sr2rig42: retail hinge records vs our mesh-derived axes on every vehicle.
    #[test]
    #[ignore]
    fn sr2rig42_retail_hinge_records() {
        use sr_formats::sr2_vehicle::{list_sr2_vehicles, load_sr2_vehicle};
        let cpu = sr2_car_cpu("car_4dr_taxi01").unwrap();
        let v = load_sr2_vehicle("car_4dr_taxi01").unwrap();
        let rec = sr2_hinge_records(&cpu);
        let fl = v.parts.iter().position(|p| p.name == "Door_FL").unwrap();
        let (ax, pv, lim) = rec[fl].unwrap();
        assert!((ax - Vec3::new(0.0, -1.0, 0.0)).length() < 1e-3 && (lim - std::f32::consts::FRAC_PI_2).abs() < 1e-3, "{ax} {lim}");
        assert!((pv - Vec3::new(-1.045893, 0.013714, 1.109305)).length() < 1e-3, "{pv}");
        let (mut n_rec, mut agree, mut piv_ok, mut cmp) = (0, 0, 0, 0);
        let mut lims = std::collections::BTreeMap::<i32, usize>::new();
        for n in list_sr2_vehicles().unwrap() {
            let (Ok(v), Some(cpu)) = (load_sr2_vehicle(&n), sr2_car_cpu(&n)) else { continue };
            let rec = sr2_hinge_records(&cpu);
            assert_eq!(rec.len(), v.parts.len(), "{n} part count");
            for h in sr2_vehicle_hinges(&v) {
                let Some((ax, pv, lim)) = rec[h.part] else { continue };
                n_rec += 1;
                *lims.entry(lim.to_degrees().round() as i32).or_default() += 1;
                if (pv - h.pivot).length() < 0.01 { piv_ok += 1 }
                if h.kind != Sr2HingeKind::Other && subtree_centre(&v, &h.subtree).is_some() {
                    // same hinge LINE: the opening sign must agree (other lines = scissor/gullwing
                    // doors etc. that only the retail record knows)
                    if ax.dot(h.axis).abs() > 0.7 { cmp += 1 }
                    if (-ax).dot(h.axis) > 0.7 { agree += 1 } else { eprintln!("sr2rig42   axis differs {n} {} {:?} ours {} retail {ax}", h.name, h.kind, h.axis) }
                }
            }
            for st in sr2_vehicle_steer_retail(&v, &cpu) {
                eprintln!("sr2rig42 steer retail {n} {} axis {} max {:.0} deg", st.name, st.axis, st.max_angle.to_degrees());
            }
        }
        eprintln!("sr2rig42 retail hinge records {n_rec}, pivot == part origin {piv_ok}, our axis == -retail {agree}/{cmp} (same line), limits deg {lims:?}");
        assert!(piv_ok * 100 >= n_rec * 95);
        assert!(agree * 100 >= cmp * 97, "{agree}/{cmp}");
    }
}
