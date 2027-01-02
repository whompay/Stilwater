// SPDX-License-Identifier: Apache-2.0
//! veh27: retail-like vehicle enter / exit sequence (item 10b, session 27).
//!
//! Enter: run/walk to the door start point -> `gml1_dr_open_out` (door swings open) ->
//! `gml1_dr_getin_{hi,med,low}` -> seated `gml1_dr_close_in` (door swings shut) -> drive with
//! the seated `gml1_dr_dr` pose visible. Exit: `gml1_dr_open_in` (door opens) ->
//! `gml1_dr_gtout_{hi,med,low}` -> on foot; the door stays open (closes when the car drives off).
//! Passenger-side clips (`gml1_pa_*`) when the player stands on the passenger side / the
//! driver side is blocked.
//!
//! VERIFIED (GML1_Vehicles.xtbl + clip dump `sr-character/tests/veh27_anims.rs`): action -> clip
//! names, trigger frames, clip lengths, motion tracks (getin: start -> seat 1.28 m sideways,
//! 0.87/0.60/0.38 m up for hi/med/low, facing 64 deg into the car -> 0; gtout the reverse),
//! door hinges (`Car::doors`, parent-space hinge pivot/axis/max angle), `driver` /
//! `front_passenger` locators.
//! GUESSED: the motion track is in the seat frame (game space, mirrored X here) with its end at
//! the seat locator; hi/med/low by seat height above the wheel bottoms; door opening times inside
//! the open/close clips (no trigger in open_out; close_in "close door" frame 15 is used).
//! A/B: `STILWATER_VEH27_OLD=1` = old instant enter/teleport exit; `STILWATER_VEH27_SEATED=0`
//! hides the seated body again.

use glam::{Affine3A, Mat4, Quat, Vec3};
use sr_vehicle::Car;

pub fn on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(on_raw146); } on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn on_raw146() -> bool {
    std::env::var("STILWATER_VEH27_OLD").map_or(true, |v| v.trim().is_empty() || v.trim() == "0")
}

/// car32: speed-dependent enter (run / sprint approach, door slap, jump-in) and moving exits
/// (fast step-out / dive). `STILWATER_CAR32=0` = the veh27 behaviour.
pub fn car32_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(car32_on_raw146); } car32_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn car32_on_raw146() -> bool {
    std::env::var("STILWATER_CAR32").map_or(true, |v| v.trim() != "0")
}

/// veh55: enter / exit polish (user s55 item 1). STILWATER_ENTER55=0 = old:
/// - getin holds its motion at the seat for the last 0.1 s (the track drops Y there: the body fell to the
///   ground and popped back into the seat for 1-2 frames, 0.58-0.61 m, job audio12_6503 trace),
/// - feet follow the real ground (curbs) while walking to / standing at the door and stepping out,
///   faded in/out over getin / getout (no feet in the curb, no exit-end jump),
/// - spawned / parked cars settle on their wheels instead of sleeping 0.22-0.26 m above the road (drive.rs).
/// fix144b HEAD144 (#225): get-in pose held at the motion end (no head through the roof). DEFAULT ON, STILWATER_HEAD144=0 = old.
pub fn head144_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HEAD144").map_or(true, |v| v.trim() != "0"))
}

pub fn enter55_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ENTER55").map_or(true, |v| v.trim() != "0"))
}

/// veh55: STILWATER_SR2DOOR55 (DEFAULT ON, =0 old): SR2 cars start the get-in at least SR2DOOR55_MARGIN in front of
/// the door's rear edge (was 0.15 m on sr2_car_2dr_compact03 = at the B-pillar). Margin GUESSED (SR1 sports05: 0.46 m).
pub fn sr2door55_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2DOOR55").map_or(true, |v| v.trim() != "0"))
}
const SR2DOOR55_MARGIN: f32 = 0.35;

/// car32: QA override of the player's speed at F (`STILWATER_CAR32_QA_SPEED`, m/s).
pub fn qa_speed() -> Option<f32> { if crate::envc146::on() { static C146: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new(); return *C146.get_or_init(qa_speed_raw146); } qa_speed_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn qa_speed_raw146() -> Option<f32> {
    std::env::var("STILWATER_CAR32_QA_SPEED").ok().and_then(|v| v.trim().parse().ok())
}

/// eject188: a player who leaves a vehicle at speed stays on his side of the walls. STILWATER_EJECT188=0 = old.
/// Cause (from this code): the dive out of a fast car (F at >= 9 m/s) carried the body on by 0.4 s of the car's speed (12 m at
/// 30 m/s) with no look at the city collision, then put the player on the ground wherever that ended.
pub fn eject188_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_EJECT188").map_or(true, |v| v.trim() != "0"))
}
/// eject188: distance kept from a wall (m). GUESSED: a little over the walking capsule's 0.3 m radius.
const WALL188: f32 = 0.35;
/// eject188: heights over the feet that are checked (m). GUESSED: shin and chest, so a low kerb does not stop the body.
const HEIGHTS188: [f32; 2] = [0.5, 1.1];

/// eject188: move the feet from `from` to `to` without crossing a wall: in front of one the body keeps WALL188 and slides along it.
/// `cast(origin, direction, length)` = nearest hit (distance, normal). Floors and ramps are not walls. The height stays that of `to`.
pub fn sweep188(from: Vec3, to: Vec3, cast: &dyn Fn(Vec3, Vec3, f32) -> Option<(f32, Vec3)>) -> Vec3 {
    // nearest wall on the way: (distance, point at foot height, flat normal towards the body)
    let wall = |to: Vec3, extra: f32| -> Option<(f32, Vec3, Vec3)> {
        let mv = to - from;
        let len = mv.length();
        if !len.is_finite() || len < 1e-4 { return None; }
        let dir = mv / len;
        HEIGHTS188.iter().filter_map(|h| {
            let (d, n) = cast(from + Vec3::Y * *h, dir, len + extra)?;
            let flat = n.with_y(0.0).normalize_or_zero();
            if n.y.abs() >= 0.6 || flat == Vec3::ZERO { return None; }
            Some((d, from + dir * d, if flat.dot(dir) > 0.0 { -flat } else { flat }))
        }).min_by(|a, b| a.0.total_cmp(&b.0))
    };
    let mut at = to;
    for _ in 0..3 { // wall, corner, check
        let Some((_, p, n)) = wall(at, WALL188) else { return at };
        let gap = (at - p).dot(n);
        if gap >= WALL188 - 1e-3 { return at; }
        at += n * (WALL188 - gap);
    }
    if wall(at, 0.0).is_some() { Vec3::new(from.x, to.y, from.z) } else { at }
}

/// car32: how the player leaves the car.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitKind {
    /// Stopped: open_in + gtout through the door.
    Normal,
    /// Rolling: "vehicle exit driver fast f/b/l" (gtotf_med_*).
    Fast(char),
    /// Fast: "vehicle exit dive driver" (gml1_dr_dive / gml1_pa_dvout) + hard landing.
    Dive,
    /// drive38: car on its roof: retail "vehicle exit overturned" (gml1_dr_clm_ovr, crawl out of the window).
    Overturned,
}

/// car32 thresholds (m/s). GUESSED: retail keeps them in code (not in any xtbl); the clips
/// themselves are VERIFIED (GML1_Vehicles.xtbl actions above).
pub const FAST_EXIT_SPEED: f32 = 2.0;
pub const DIVE_EXIT_SPEED: f32 = 9.0;
/// Player speed (m/s) at F from which the door is slapped open (`vehicle open door slap`).
pub const SLAP_SPEED: f32 = 3.0;
/// Player speed (m/s) at F from which the player jumps in (`vehicle enter driver extreme`).
pub const JUMP_IN_SPEED: f32 = 6.0;

/// car32: pick the exit for a car moving with `v_local` (car space, engine axes, +Z forward).
pub fn exit_kind(v_local: Vec3) -> ExitKind {
    let sp = v_local.with_y(0.0).length();
    if !car32_on() || sp < FAST_EXIT_SPEED {
        return ExitKind::Normal;
    }
    if sp >= DIVE_EXIT_SPEED {
        return ExitKind::Dive;
    }
    if v_local.x.abs() > v_local.z.abs() {
        ExitKind::Fast('l')
    } else if v_local.z >= 0.0 {
        ExitKind::Fast('f')
    } else {
        ExitKind::Fast('b')
    }
}

pub fn seated_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(seated_on_raw146); } seated_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn seated_on_raw146() -> bool {
    std::env::var("STILWATER_VEH27_SEATED").map_or(true, |v| v.trim() != "0")
}

/// Clips the movement loader must load (driver + passenger side).
pub const CLIPS: &[&str] = &[
    "gml1_dr_open_out", "gml1_dr_getin_hi", "gml1_dr_getin_med", "gml1_dr_getin_low", "gml1_dr_close_in", "gml1_dr_dr",
    "gml1_dr_open_in", "gml1_dr_gtout_hi", "gml1_dr_gtout_med", "gml1_dr_gtout_low",
    "gml1_pa_open_out", "gml1_pa_getin_hi", "gml1_pa_getin_med", "gml1_pa_getin_low", "gml1_pa_close_in", "gml1_pa_dr_a",
    "gml1_pa_open_in", "gml1_pa_gtout_hi", "gml1_pa_gtout_med", "gml1_pa_gtout_low",
    // car32: door slap, jump-in, moving exits, dive + landing, sprint approach
    "gml1_dr_open_slap", "gml1_pa_open_slap", "gml1_dr_getin_xrm", "gml1_pa_getin_xrm",
    "cml1_dr_gtotf_med_f", "gml1_dr_gtotf_med_b", "gml1_dr_gtotf_med_l",
    "cml1_pa_gtotf_med_f", "gml1_pa_gtotf_med_b", "gml1_pa_gtotf_med_l",
    "gml1_dr_dive", "gml1_pa_dvout", "gml1_fl_hrd", "gml1_bs_sprint", "gml1_pa_to_dr",
    "gml1_dr_clm_ovr", // drive38: vehicle exit overturned
    "gml1_dr_plout_a", // veh55: jacker pulls the driver out (retail 'open door' frame 8)
    "gml1_dr_pdout_a", // car136 EXIT136: carjack victim 'vehicle pulled normal driver' (VERIFIED GML1_Vehicles.xtbl, car131b)
];

/// bugs143 STANDUP143 (#224 USER s141 'NPCs first STAND UP inside the car, then sit down again, then the exit clip'). CAUSE (VERIFIED,
/// test sr-character exitpose143): the retail passenger clip gml1_pa_open_in ('vehicle open door inside p') holds the pelvis 0.32 m
/// above the seat with the feet 0.53 m below it = half standing for its 1.17 s, while the ride clip gml1_pa_dr_a (0.01 m) and the start
/// of gml1_pa_gtout_* (0.02 m) sit. The driver's gml1_dr_open_in is a proper seated clip (0.03 m). Passenger-side exits (homies, and
/// the player when the driver door is blocked) now open the door with the seated close clip gml1_pa_close_in played backwards
/// (GUESSED stand-in: how retail hides the bad clip is unknown). fix144a s144: DEFAULT ON (LOOKED tss02 Troy exit frame by frame, out/s144/fix144a/x4crop.jpg: old stands up through the roof 0.35-1.04 s, new stays seated), STILWATER_STANDUP143=0 = old.
pub fn standup143_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STANDUP143").map_or(true, |v| v.trim() != "0")) // fix144a s144: DEFAULT ON (LOOKED x4crop.jpg), =0 old
}

/// car136 EXIT136: carjack victim clip (VERIFIED name, GML1_Vehicles.xtbl).
pub const PULLED136: &str = "gml1_dr_pdout_a";

/// drive38: retail overturned exit clip (anim_actions 'vehicle exit overturned', GML1_Vehicles.xtbl; Vehicle_Anim_Seat Driver).
pub const OVERTURNED_CLIP: &str = "gml1_dr_clm_ovr";

const WALK: &str = "gml1_bs_walk";
const RUN: &str = "gml1_bs_run";
const WALK_SPEED: f32 = 1.6;
const RUN_SPEED: f32 = 4.2;
/// car32: retail clip speeds (root motion: gml1_bs_run 3.0 m / 0.667 s, gml1_bs_sprint 5.65 m / 0.533 s).
const RUN_SPEED32: f32 = 4.5;
const SPRINT_SPEED32: f32 = 10.6;
const SPRINT: &str = "gml1_bs_sprint";
const TURN_RATE: f32 = 9.0; // rad/s (GUESSED)
/// Approach farther than this (m) is not walked (teleport to the door).
const MAX_WALK: f32 = 12.0;
/// car135 WALKIN135 (#177): party members (car128 seat override) walk/run approaches up to this long (GUESSED), farther = old snap.
const WALK135_MAX: f32 = 30.0;
/// drive147 RUNIN147 (#261 USER s146 'the player teleports / slides the last steps to the car door'): F grabs a car up to
/// RUNIN147_RADIUS m from its body (was 3 m: the whole approach was a 0.5 s glide at full run speed from a standstill) and the player
/// runs there with normal locomotion: speed ramps up from his current speed (RUNIN147_ACC), walk clip below 2.4 m/s, clip rate follows
/// the speed (no foot slide), and he slows to RUNIN147_END m/s over the last metres (RUNIN147_DEC) unless he arrives for a door slap /
/// jump-in. Retail: vehicle_entry_initial_timeout_delay_ms 6000 (+ extra 1500) [0x827AC038] = the retail enter is a run-to-the-car
/// action of several seconds (VERIFIED value); radius / ramp numbers GUESSED. STILWATER_RUNIN147=0 = old.
pub fn runin147_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_RUNIN147").map_or(true, |v| v.trim() != "0"))
}
pub const RUNIN147_RADIUS: f32 = 10.0;
const RUNIN147_ACC: f32 = 8.0;
const RUNIN147_DEC: f32 = 5.0;
const RUNIN147_END: f32 = 1.2;
/// car135 WALKIN135: STILWATER_WALKIN135=0 = old (party approaches over MAX_WALK 12 m start at the door).
pub fn walkin135_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WALKIN135").map_or(true, |v| v.trim() != "0"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase { Approach, OpenOut, GetIn, CloseIn, Shuffle, OpenIn, GetOut, Bail, BailLand }

/// A door of a car (hinged part + everything parented below it).
#[derive(Clone, Debug)]
pub struct DoorGeo {
    pub part: usize,
    /// +1 driver side (+X), -1 passenger side.
    pub side: f32,
    pub parent_world: Affine3A,
    pub local: Affine3A,
    pub pivot: Vec3,
    pub axis: Vec3,
    pub max_angle: f32,
    pub subtree: Vec<usize>,
}

impl DoorGeo {
    /// Car-space transform of the door model (built in the door part's rest frame) at `frac` open.
    pub fn transform(&self, frac: f32) -> Mat4 {
        let a = self.max_angle * frac.clamp(0.0, 1.0);
        let h = Affine3A::from_translation(self.pivot) * Affine3A::from_quat(Quat::from_axis_angle(self.axis, a)) * Affine3A::from_translation(-self.pivot);
        Mat4::from(self.parent_world * h * self.local)
    }
}

fn subtree(car: &Car, root: usize) -> Vec<usize> {
    car.parts
        .iter()
        .filter(|p| {
            let mut cur = Some(p.index);
            for _ in 0..=car.parts.len() {
                match cur {
                    Some(c) if c == root => return true,
                    Some(c) => cur = car.parts.get(c).and_then(|q| q.parent),
                    None => return false,
                }
            }
            false
        })
        .map(|p| p.index)
        .collect()
}

/// The front door on each side (driver = +X). Rear doors stay part of the body.
pub fn front_doors(car: &Car) -> Vec<DoorGeo> {
    let mut best: [Option<(f32, usize)>; 2] = [None, None];
    for &d in &car.doors {
        let Some(p) = car.parts.get(d) else { continue };
        let Some(h) = p.hinge else { continue };
        if !p.visible {
            continue;
        }
        let pw = p.parent.and_then(|q| car.parts.get(q)).map_or(Affine3A::IDENTITY, |q| q.world);
        let piv = pw.transform_point3(Vec3::from(h.pivot));
        let s = if piv.x >= 0.0 { 0 } else { 1 };
        if best[s].is_none_or(|(z, _)| piv.z > z) {
            best[s] = Some((piv.z, d));
        }
    }
    let mut out = Vec::new();
    for (s, b) in best.iter().enumerate() {
        let Some((_, d)) = b else { continue };
        let p = &car.parts[*d];
        let h = p.hinge.expect("hinge");
        let pw = p.parent.and_then(|q| car.parts.get(q)).map_or(Affine3A::IDENTITY, |q| q.world);
        out.push(DoorGeo {
            part: *d,
            side: if s == 0 { 1.0 } else { -1.0 },
            parent_world: pw,
            local: p.local,
            pivot: Vec3::from(h.pivot),
            axis: Vec3::from(h.axis).normalize_or_zero(),
            max_angle: h.max_angle.clamp(0.3, 1.6),
            subtree: subtree(car, *d),
        });
    }
    out
}

/// car142 DOOR142 (#229, USER s141 13:28: Julius got into the rear seat of sr2_car_4dr_sports01 but the rear door never opened and
/// his get-in started at the FRONT door): every door of a 4-door car. Slot 0 driver front (+X), 1 passenger front, 2 rear +X
/// (rear_left_passenger), 3 rear -X (rear_right_passenger). Rear door of a side = the visible hinged door (car.doors, retail door
/// list / SR2 sr2rig42 hinges) with a vertical hinge whose pivot is >= 0.4 m behind that side's front door pivot (GUESSED rule;
/// logged once per car). STILWATER_DOOR142=0 = old (front doors only: rear doors stay part of the body, rear get-in at the front door).
pub fn door142_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DOOR142").map_or(true, |v| v.trim() != "0"))
}
pub fn doors142(car: &Car) -> Vec<(usize, DoorGeo)> {
    let mut out: Vec<(usize, DoorGeo)> = front_doors(car).into_iter().map(|d| (if d.side > 0.0 { 0 } else { 1 }, d)).collect();
    if !door142_on() { return out; }
    for (slot, s) in [(2usize, 1.0f32), (3, -1.0)] {
        let Some(fz) = out.iter().find(|x| x.1.side == s).map(|x| x.1.parent_world.transform_point3(x.1.pivot).z) else { continue };
        let mut best: Option<(f32, usize)> = None;
        for &d in &car.doors {
            if out.iter().any(|x| x.1.part == d || x.1.subtree.contains(&d)) { continue; }
            let Some(p) = car.parts.get(d) else { continue };
            let Some(h) = p.hinge else { continue };
            if !p.visible { continue; }
            let pw = p.parent.and_then(|q| car.parts.get(q)).map_or(Affine3A::IDENTITY, |q| q.world);
            let piv = pw.transform_point3(Vec3::from(h.pivot));
            let ax = pw.transform_vector3(Vec3::from(h.axis)).normalize_or_zero();
            if piv.x * s < 0.2 || ax.y.abs() < 0.6 || piv.z > fz - 0.4 { continue; }
            if best.is_none_or(|(z, _)| piv.z > z) { best = Some((piv.z, d)); }
        }
        let Some((_, d)) = best else { continue };
        let p = &car.parts[d];
        let h = p.hinge.expect("hinge");
        let pw = p.parent.and_then(|q| car.parts.get(q)).map_or(Affine3A::IDENTITY, |q| q.world);
        out.push((slot, DoorGeo { part: d, side: s, parent_world: pw, local: p.local, pivot: Vec3::from(h.pivot), axis: Vec3::from(h.axis).normalize_or_zero(), max_angle: h.max_angle.clamp(0.3, 1.6), subtree: subtree(car, d) }));
    }
    { // car142: log once per car type
        static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
        if let Ok(mut g) = SEEN.lock() && !g.contains(&car.name) {
            g.push(car.name.clone());
            let all: Vec<String> = car.doors.iter().filter_map(|&d| { let p = car.parts.get(d)?; let h = p.hinge?; let pw = p.parent.and_then(|q| car.parts.get(q)).map_or(Affine3A::IDENTITY, |q| q.world); let v = pw.transform_point3(Vec3::from(h.pivot)); let a = pw.transform_vector3(Vec3::from(h.axis)); Some(format!("{d} piv ({:.2},{:.2},{:.2}) ax ({:.2},{:.2},{:.2}) vis {}", v.x, v.y, v.z, a.x, a.y, a.z, p.visible)) }).collect();
            log::info!("car142 door142: {} doors {:?} -> slots {:?}", car.name, all, out.iter().map(|x| (x.0, x.1.part)).collect::<Vec<_>>());
        }
    }
    out
}
/// car142 DOOR142: door of `slot` (see doors142): (hinge pivot z, door geometry z min, z max), car space.
pub fn door_span142(car: &Car, slot: usize) -> Option<(f32, f32, f32)> {
    let (_, d) = doors142(car).into_iter().find(|x| x.0 == slot)?;
    let (mut z0, mut z1) = (f32::MAX, f32::MIN);
    for &pi in &d.subtree {
        let p = car.parts.get(pi)?;
        for v in &p.geometry.positions {
            let w = p.world.transform_point3(Vec3::from(*v));
            z0 = z0.min(w.z);
            z1 = z1.max(w.z);
        }
    }
    let piv = d.parent_world.transform_point3(d.pivot);
    (z1 > z0).then_some((piv.z, z0, z1))
}
/// car142 DOOR142: the rear door slot (2 / 3) whose opening serves a seat at car-space `seat` on `side`, if the car has one
/// and the seat sits behind that door's hinge.
pub fn rear_slot142(car: &Car, side: f32, seat: Vec3) -> Option<usize> {
    if !door142_on() { return None; }
    let slot = if side > 0.0 { 2 } else { 3 };
    let (pz, _, _) = door_span142(car, slot)?;
    (seat.z < pz).then_some(slot)
}

/// veh55: front door of `side` in car space: (hinge pivot z, door geometry z min, z max).
pub fn door_span55(car: &Car, side: f32) -> Option<(f32, f32, f32)> {
    let d = front_doors(car).into_iter().find(|d| d.side == side)?;
    let (mut z0, mut z1) = (f32::MAX, f32::MIN);
    for &pi in &d.subtree {
        let p = car.parts.get(pi)?;
        for v in &p.geometry.positions {
            let w = p.world.transform_point3(Vec3::from(*v));
            z0 = z0.min(w.z);
            z1 = z1.max(w.z);
        }
    }
    let piv = d.parent_world.transform_point3(d.pivot);
    (z1 > z0).then_some((piv.z, z0, z1))
}

/// veh55: where the plain get-in starts (car space; seat minus the getin clip's end offset) + door span frac.
pub fn start_frac55(car: &Car, side: f32) -> Option<(Vec3, f32)> {
    let st = seat(car, side);
    let getin = format!("{}_getin_{}", prefix(side), st.tier);
    let getin = if clip_len(&getin).is_some() { getin } else { format!("{}_getin_med", prefix(side)) };
    let d = clip_len(&getin)?;
    let (me, _) = motion(&getin, Seq::end_t(&getin, d));
    let start = Vec3::new(st.seat.x - me.x, st.ground_y, st.seat.z - me.z);
    let (_, z0, z1) = door_span55(car, side)?;
    Some((start, (start.z - z0) / (z1 - z0).max(0.1)))
}

/// Seat geometry of one side, car space.
#[derive(Clone, Copy, Debug)]
pub struct Seat {
    pub seat: Vec3,
    pub ground_y: f32,
    pub side: f32,
    pub tier: &'static str,
}

pub fn seat(car: &Car, side: f32) -> Seat {
    let ground_y = car
        .wheels
        .iter()
        .map(|w| w.position.y - w.radius)
        .reduce(f32::min)
        .unwrap_or(car.bbox_min.y);
    let name = if side > 0.0 { "driver" } else { "front_passenger" };
    // veh55 (SR2DOOR55): SR2 cars have no 'front_passenger' locator (SR2 points 'passenger*') -> the front SR2
    // passenger point on the -X side, else the driver seat mirrored (was the GUESSED box fallback, 0.29 m off).
    let sr2_pa = (side < 0.0 && sr2door55_on() && car.name.starts_with("sr2_") && car.locator(name).is_none()).then(|| {
        car.locators.iter().filter(|l| l.name.to_ascii_lowercase().starts_with("passenger") && l.position[0] < 0.0).map(|l| Vec3::from(l.position)).max_by(|a, b| a.z.total_cmp(&b.z))
            .or_else(|| car.locator("driver").map(|l| { let p = Vec3::from(l.position); Vec3::new(-p.x, p.y, p.z) }))
    }).flatten();
    let seat = sr2_pa.or_else(|| car.locator(name).map(|l| Vec3::from(l.position))).unwrap_or_else(|| {
        let c = (car.bbox_min + car.bbox_max) * 0.5;
        Vec3::new(side * 0.42, ground_y + 0.6, c.z - 0.3)
    });
    let h = seat.y - ground_y;
    let tier = if h > 0.75 { "hi" } else if h < 0.48 { "low" } else { "med" };
    Seat { seat, ground_y, side, tier }
}

/// follow128 CAR128 (#62): seat at a named SR1 seat locator (front_passenger / rear_left_passenger / rear_right_passenger),
/// ground + tier like `seat`. None when the car has no such locator.
pub fn seat_named128(car: &Car, name: &str, side: f32) -> Option<Seat> {
    let l = car.locator(name)?;
    let mut s = seat(car, side);
    s.seat = Vec3::from(l.position);
    let h = s.seat.y - s.ground_y;
    s.tier = if h > 0.75 { "hi" } else if h < 0.48 { "low" } else { "med" };
    Some(s)
}

fn prefix(side: f32) -> &'static str {
    if side > 0.0 { "gml1_dr" } else { "gml1_pa" }
}

fn clip_len(name: &str) -> Option<f32> {
    crate::movement::clip_info()?.clips.iter().find(|c| c.0 == name).map(|c| c.1)
}

/// Motion track at `t`, mirrored into engine space: (offset, model yaw).
fn motion(name: &str, t: f32) -> (Vec3, f32) {
    let Some(tr) = crate::movement::clip_info().and_then(|i| i.tracks.get(name)) else { return (Vec3::ZERO, 0.0) };
    let (p, yaw) = tr.sample(t);
    (Vec3::new(-p.x, p.y, p.z), -yaw)
}

/// All clips of a side are loaded.
pub fn ready(side: f32) -> bool {
    let p = prefix(side);
    ["open_out", "getin_med", "close_in", "open_in", "gtout_med"].iter().all(|s| clip_len(&format!("{p}_{s}")).is_some())
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn wrap(a: f32) -> f32 {
    (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

/// The running sequence. Positions are car-local (the car may roll a little).
pub struct Seq {
    pub car: usize,
    pub phase: Phase,
    pub t: f32,
    pub exit: bool,
    pub seat: Seat,
    /// Approach waypoints (car space, feet), last = door start point.
    path: Vec<Vec3>,
    pos: Vec3,
    yaw: f32,
    walk_t: f32,
    run: bool,
    /// Door already open when the sequence started (skip open_out).
    door_was_open: bool,
    pub clip: String,
    pub logged: Phase,
    /// car32: approach speed (m/s) and clip, door-open clip (open_out or open_slap).
    speed: f32,
    move_clip: &'static str,
    open_clip: String,
    /// car32: moving exit: world-space seat frame at the start (feet / yaw follow the clip in it),
    /// momentum carried from the car, landing clip.
    bail: Option<(Vec3, Quat)>,
    bail_vel: Vec3,
    land: Option<String>,
    pub kind: ExitKind,
    /// car32: entered through the passenger door: slide over (`vehicle passenger to driver`).
    shuffle: Option<Seat>,
    /// veh55: SR2 door start shift along the car (m, +z = forward), faded out over getin.
    dz55: f32,
    /// drive147 RUNIN147: the player's current approach speed (m/s); < 0 = old constant speed (party members, exits).
    v147: f32,
}

pub struct Frame {
    /// Clip to show and its time.
    pub anim: stilwater_move::Animation,
    /// Car-space body transform (feet, model yaw).
    pub body: Mat4,
    /// Door open fraction of the side used, if this frame drives it.
    pub door: Option<f32>,
    /// Sequence finished.
    pub done: bool,
    /// The player is in the seat (drive from now on).
    pub seated: bool,
    /// car32: `body` is in world space (moving exit), not car space.
    pub world: bool,
}

impl Seq {
    /// Enter: `p_local` = player feet in car space. `half` = chassis half extents, `centre` local centre.
    pub fn enter(car_idx: usize, car: &Car, p_local: Vec3, p_yaw_local: f32, side: f32, door_open: f32, player_speed: f32) -> Option<Seq> {
        Self::enter_with128(car_idx, car, p_local, p_yaw_local, side, door_open, player_speed, None) // follow128
    }

    /// follow128 CAR128 (#62): enter with `seat_over` = a party member's seat (front passenger / rear seat locator):
    /// same retail clips and motion tracks as the player, no slide over to the driver seat.
    #[allow(clippy::too_many_arguments)]
    pub fn enter_with128(car_idx: usize, car: &Car, p_local: Vec3, p_yaw_local: f32, side: f32, door_open: f32, player_speed: f32, seat_over: Option<Seat>) -> Option<Seq> {
        if !ready(side) {
            return None;
        }
        let own128 = seat_over.is_none(); // follow128
        let seat = seat_over.unwrap_or_else(|| seat(car, side)); // follow128
        // car32: faster approach = door slap / jump-in (GUESSED speed bands, VERIFIED clips).
        let c32 = car32_on();
        let slap = c32 && player_speed >= SLAP_SPEED && clip_len(&format!("{}_open_slap", prefix(side))).is_some();
        let jump_in = c32 && player_speed >= JUMP_IN_SPEED && clip_len(&format!("{}_getin_xrm", prefix(side))).is_some();
        let getin = if jump_in { format!("{}_getin_xrm", prefix(side)) } else { format!("{}_getin_{}", prefix(side), seat.tier) };
        let getin = if clip_len(&getin).is_some() { getin } else { format!("{}_getin_med", prefix(side)) };
        let d = clip_len(&getin)?;
        let (me, _) = motion(&getin, Self::end_t(&getin, d));
        let mut start = Vec3::new(seat.seat.x - me.x, seat.ground_y, seat.seat.z - me.z);
        // veh55: SR2 cars - the SR1 clip offset puts the player at the rear edge of the (longer, further forward)
        // SR2 door opening; keep the start >= SR2DOOR55_MARGIN in front of the door's rear edge. SR1 cars untouched.
        let rear142 = if own128 { None } else { rear_slot142(car, side, seat.seat) }; // car142 DOOR142: rear seat -> its rear door
        let span142 = match rear142 { Some(k) => door_span142(car, k), None => door_span55(car, side) };
        let dz55 = if sr2door55_on() && car.name.starts_with("sr2_") { span142.map_or(0.0, |(_, z0, z1)| { let d = (z0 + SR2DOOR55_MARGIN - start.z).max(0.0); if rear142.is_some() { d.min(z1 - SR2DOOR55_MARGIN - start.z) } else { d } }) } else { 0.0 }; // car142: rear door = keep inside its opening
        if let Some(k) = rear142 { log::info!("car142 door142: {} rear seat z {:.2} uses door slot {k} span {:?} start z {:.2} dz {dz55:.2}", car.name, seat.seat.z, span142, start.z); }
        start.z += dz55;
        // Route around the car when the player is on the other side (corner waypoints outside the box).
        let (lo, hi) = (car.bbox_min, car.bbox_max);
        let m = 0.9;
        let mut path = Vec::new();
        let half_x = lo.x.abs().max(hi.x.abs());
        let sx = p_local.x * side;
        if sx < half_x {
            let z = if p_local.z > (lo.z + hi.z) * 0.5 { hi.z + m } else { lo.z - m };
            let inside_z = p_local.z > lo.z - 0.2 && p_local.z < hi.z + 0.2;
            if inside_z && sx < 0.0 {
                path.push(Vec3::new(-side * (half_x + m), seat.ground_y, z));
            }
            path.push(Vec3::new(side * (half_x + m), seat.ground_y, z));
        }
        path.push(start);
        let total: f32 = std::iter::once(p_local).chain(path.iter().copied()).collect::<Vec<_>>().windows(2).map(|w| (w[1] - w[0]).with_y(0.0).length()).sum();
        let mut pos = Vec3::new(p_local.x, seat.ground_y, p_local.z);
        // car135 WALKIN135 (#177, USER s134 'the homie teleports to the car door'): a party member going round the car to the far /
        // rear door (Troy 5.5 m from the car -> rear-left door path 12.2-13.7 m, job 13401) was over MAX_WALK and started AT the door.
        // Party members now run the whole path (retail: they run to their door, GUESSED from the USER report); the snap is kept only
        // past WALK135_MAX (GUESSED; car128 starts a walk within 8 m of the car, so this is only a far / odd case).
        let max_walk = if !own128 && walkin135_on() { WALK135_MAX } else if own128 && runin147_on() { WALK135_MAX } else { MAX_WALK }; // drive147 RUNIN147: the player runs the longer approaches too
        if total > max_walk {
            if !own128 { log::info!("car135: party approach {total:.1} m > {max_walk} m -> starts AT the door (snap)"); } // car135 #177
            pos = start;
            path = vec![start];
        } else if !own128 { log::info!("car135: party approach {total:.1} m walked ({} waypoints)", path.len()); } // car135 #177
        // car32: run (retail 4.5 m/s) from a standstill unless right at the door, sprint when sprinting.
        let (speed, move_clip, run) = if !c32 {
            (if total > 2.5 { RUN_SPEED } else { WALK_SPEED }, if total > 2.5 { RUN } else { WALK }, total > 2.5)
        } else if player_speed >= JUMP_IN_SPEED {
            (SPRINT_SPEED32.min(player_speed.max(RUN_SPEED32)), SPRINT, true)
        } else if total > 0.8 || player_speed >= SLAP_SPEED {
            (RUN_SPEED32.max(player_speed.min(SPRINT_SPEED32)), RUN, true)
        } else {
            (WALK_SPEED, WALK, false)
        };
        let open_clip = format!("{}_{}", prefix(side), if slap { "open_slap" } else { "open_out" });
        let s = Seq {
            car: car_idx,
            phase: Phase::Approach,
            t: 0.0,
            exit: false,
            seat,
            path,
            pos,
            yaw: p_yaw_local,
            walk_t: 0.0,
            run,
            door_was_open: door_open > 0.9,
            clip: getin,
            logged: Phase::GetOut,
            speed,
            move_clip,
            open_clip,
            bail: None,
            bail_vel: Vec3::ZERO,
            land: None,
            kind: ExitKind::Normal,
            shuffle: (own128 && c32 && side < 0.0 && clip_len("gml1_pa_to_dr").is_some()).then(|| self::seat(car, 1.0)), // follow128: own128
            dz55,
            v147: if own128 && runin147_on() { player_speed.clamp(0.0, speed) } else { -1.0 }, // drive147 RUNIN147
        };
        for n in [s.open_clip.as_str(), s.clip.as_str(), &format!("{}_close_in", prefix(side)), &format!("{}_gtout_{}", prefix(side), s.seat.tier), "gml1_pa_to_dr"] { // veh55: motion track time base check
            if let Some(tr) = crate::movement::clip_info().and_then(|i| i.tracks.get(n)) {
                let ks: Vec<String> = tr.keys.iter().step_by((tr.keys.len() / 12).max(1)).map(|k| format!("{:.2}:({:.2},{:.2},{:.2})/{:.0}", k.0, -k.1.x, k.1.y, k.1.z, -k.2.to_degrees())).collect();
                log::info!("veh55 track {n}: clip {:.3} s track dur {:.3} keys {} last t {:.3} | {}", clip_len(n).unwrap_or(-1.0), tr.duration, tr.keys.len(), tr.keys.last().map_or(-1.0, |k| k.0), ks.join(" "));
            }
        }
        if let Some((pz, z0, z1)) = door_span55(car, side) { log::info!("veh55 door: {} side {side:+} seat z {:.2} start ({:.2},{:.2}) door pivot z {pz:.2} span z {z0:.2}..{z1:.2} -> start frac {:.2} (0 = rear edge) sr2door55 dz {dz55:.2}", car.name, seat.seat.z, start.x, start.z, (start.z - z0) / (z1 - z0).max(0.1)); } // veh55
        log::info!("veh27: enter side {side:+} tier {} seat {:?} start {start:?} walk {total:.1} m | car32 player {player_speed:.1} m/s approach {speed:.1} {move_clip} open {} getin {}", s.seat.tier, s.seat.seat, s.open_clip, s.clip);
        Some(s)
    }

    /// Exit. car32: `kind` != Normal needs `car_world` (car rotation + position) and the car velocity.
    pub fn exit(car_idx: usize, car: &Car, side: f32, kind: ExitKind, car_world: (Quat, Vec3), car_vel: Vec3) -> Option<Seq> {
        if !ready(side) {
            return None;
        }
        let seat = seat(car, side);
        let out = format!("{}_gtout_{}", prefix(side), seat.tier);
        let out = if clip_len(&out).is_some() { out } else { format!("{}_gtout_med", prefix(side)) };
        // car32: moving exits (retail "vehicle exit driver fast f/b/l" / "vehicle exit dive driver").
        let fast = match kind {
            ExitKind::Normal => None,
            ExitKind::Fast(c) => Some(match (side > 0.0, c) {
                (true, 'f') => "cml1_dr_gtotf_med_f".to_string(),
                (false, 'f') => "cml1_pa_gtotf_med_f".to_string(),
                (_, c) => format!("{}_gtotf_med_{c}", prefix(side)),
            }),
            ExitKind::Dive => Some(if side > 0.0 { "gml1_dr_dive" } else { "gml1_pa_dvout" }.to_string()),
            ExitKind::Overturned => None, // drive38: see exit_overturned
        }
        .filter(|c| clip_len(c).is_some());
        let (rot, pos) = car_world;
        if let Some(clip) = fast {
            let land = (kind == ExitKind::Dive).then(|| "gml1_fl_hrd".to_string()).filter(|c| clip_len(c).is_some());
            log::info!("car32: exit side {side:+} {kind:?} clip {clip} land {land:?} car speed {:.1} m/s", car_vel.length());
            let w = pos + rot * seat.seat;
            return Some(Seq {
                car: car_idx, phase: Phase::Bail, t: 0.0, exit: true, seat, path: Vec::new(), pos: seat.seat, yaw: 0.0, walk_t: 0.0, run: false,
                door_was_open: false, clip, logged: Phase::Approach, speed: 0.0, move_clip: RUN, open_clip: String::new(),
                bail: Some((w, rot)), bail_vel: car_vel.with_y(0.0), land, kind, shuffle: None, dz55: 0.0, v147: -1.0,
            });
        }
        log::info!("veh27: exit side {side:+} tier {} clip {out}", seat.tier);
        Some(Seq {
            car: car_idx, phase: Phase::OpenIn, t: 0.0, exit: true, seat, path: Vec::new(), pos: seat.seat, yaw: 0.0, walk_t: 0.0, run: false,
            door_was_open: false, clip: out, logged: Phase::Approach, speed: 0.0, move_clip: RUN, open_clip: String::new(),
            bail: None, bail_vel: Vec3::ZERO, land: None, kind: ExitKind::Normal, shuffle: None, dz55: 0.0, v147: -1.0,
        })
    }

    /// follow128 CAR128 (#62): a party member's normal exit from `seat` (retail open_in + gtout_<tier> of the seat's side).
    pub fn exit_seat128(car_idx: usize, seat: Seat) -> Option<Seq> {
        let side = seat.side;
        if !ready(side) {
            return None;
        }
        let out = format!("{}_gtout_{}", prefix(side), seat.tier);
        let out = if clip_len(&out).is_some() { out } else { format!("{}_gtout_med", prefix(side)) };
        Some(Seq {
            car: car_idx, phase: Phase::OpenIn, t: 0.0, exit: true, seat, path: Vec::new(), pos: seat.seat, yaw: 0.0, walk_t: 0.0, run: false,
            door_was_open: false, clip: out, logged: Phase::Approach, speed: 0.0, move_clip: RUN, open_clip: String::new(),
            bail: None, bail_vel: Vec3::ZERO, land: None, kind: ExitKind::Normal, shuffle: None, dz55: 0.0, v147: -1.0,
        })
    }

    /// car136 EXIT136 (#161): a car-jack victim pulled out of the driver seat ('vehicle pulled normal driver' gml1_dr_pdout_a,
    /// VERIFIED GML1_Vehicles.xtbl; the jacker opened the door) = the GetOut phase with that clip (track mapped like gtout).
    pub fn exit_pulled136(car_idx: usize, seat: Seat) -> Option<Seq> {
        clip_len(PULLED136)?;
        let mut s = Self::exit_seat128(car_idx, seat)?;
        s.phase = Phase::GetOut;
        s.clip = PULLED136.to_string();
        let d = clip_len(PULLED136).unwrap_or(0.0);
        for k in 0..=4 { let (m, y) = motion(PULLED136, d * k as f32 / 4.0); log::info!("exit136: pdout motion t {:.2} off {m:.2?} yaw {:.1}", d * k as f32 / 4.0, y.to_degrees()); }
        Some(s)
    }

    /// car137 BAIL137 (#191): a party member dives out of `seat` of a moving car (retail GML1_Vehicles.xtbl VERIFIED: 'vehicle exit dive
    /// pass' gml1_pa_dvout, 'vehicle exit dive rear driver' gml1_dr_dive, landing 'land hard' gml1_fl_hrd; rear right = pa_dvout GUESSED,
    /// no rear-pass dive entry). Same world-space Bail phase as the player's Dive exit (car32), from the party seat locator.
    pub fn bail_seat137(car_idx: usize, seat: Seat, car_world: (Quat, Vec3), car_vel: Vec3) -> Option<Seq> {
        let clip = if seat.side > 0.0 { "gml1_dr_dive" } else { "gml1_pa_dvout" }.to_string();
        clip_len(&clip)?;
        let land = Some("gml1_fl_hrd".to_string()).filter(|c| clip_len(c).is_some());
        let (rot, pos) = car_world;
        let w = pos + rot * seat.seat;
        Some(Seq {
            car: car_idx, phase: Phase::Bail, t: 0.0, exit: true, seat, path: Vec::new(), pos: seat.seat, yaw: 0.0, walk_t: 0.0, run: false,
            door_was_open: false, clip, logged: Phase::Approach, speed: 0.0, move_clip: RUN, open_clip: String::new(),
            bail: Some((w, rot)), bail_vel: car_vel.with_y(0.0), land, kind: ExitKind::Dive, shuffle: None, dz55: 0.0, v147: -1.0,
        })
    }

    /// drive38: crawl out of a car on its roof. `w` = ground point under the driver seat, `frame` = yaw frame whose +Z (drive39; was +X)
    /// points out of the (upside-down) driver window. The clip's motion track is used unscaled in that frame.
    pub fn exit_overturned(car_idx: usize, car: &Car, w: Vec3, frame: Quat) -> Option<Seq> {
        clip_len(OVERTURNED_CLIP)?;
        let mut seat = seat(car, 1.0);
        seat.ground_y = seat.seat.y; // no seat-height scaling of the track
        log::info!("drive38: overturned exit clip {OVERTURNED_CLIP} ({:.2} s) at {w:.2?}", clip_len(OVERTURNED_CLIP).unwrap_or(0.0));
        let d = clip_len(OVERTURNED_CLIP).unwrap_or(0.0); // drive39: motion track samples
        for k in 0..=4 {
            let (m, y) = motion(OVERTURNED_CLIP, d * k as f32 / 4.0);
            log::info!("drive39: ovr motion t {:.2} off {m:.2?} yaw {:.1}", d * k as f32 / 4.0, y.to_degrees());
        }
        Some(Seq {
            car: car_idx, phase: Phase::Bail, t: 0.0, exit: true, seat, path: Vec::new(), pos: seat.seat, yaw: 0.0, walk_t: 0.0, run: false,
            door_was_open: false, clip: OVERTURNED_CLIP.to_string(), logged: Phase::Approach, speed: 0.0, move_clip: RUN, open_clip: String::new(),
            bail: Some((w, frame)), bail_vel: Vec3::ZERO, land: None, kind: ExitKind::Overturned, shuffle: None, dz55: 0.0, v147: -1.0,
        })
    }

    /// homie145 BOARD145: the door spot (car space feet) this enter walks to.
    pub fn start145(&self) -> Vec3 { self.path.last().copied().unwrap_or(self.pos) }
    /// homie145 BOARD145: he already stands near the door spot: only the last straight leg from `p_local`.
    pub fn direct145(&mut self, p_local: Vec3) {
        let s = self.start145();
        self.pos = Vec3::new(p_local.x, self.seat.ground_y, p_local.z);
        self.path = vec![s];
    }

    /// veh55: how much of the real-ground offset (curb) the body takes this frame: 1 while walking to / at
    /// the door, fading to 0 over getin (feet leave the ground), 0 seated, back to 1 over getout.
    pub fn ground_weight55(&self) -> f32 {
        match self.phase {
            Phase::Approach | Phase::OpenOut => 1.0,
            Phase::GetIn => {
                let d = clip_len(&self.clip).unwrap_or(1.0);
                1.0 - smooth(0.0, Self::end_t(&self.clip, d).max(0.1), self.t)
            }
            Phase::GetOut => smooth(0.0, clip_len(&self.clip).unwrap_or(1.0), self.t),
            _ => 0.0,
        }
    }

    /// car32: time of the getin motion end (getin_hi/med/low drop the track's Y in the last frames; xrm does not).
    fn end_t(name: &str, d: f32) -> f32 {
        if name.ends_with("_xrm") { d } else { d - 0.1 }
    }

    /// car32: world feet + facing (engine yaw) at the end of a moving exit.
    pub fn bail_end(&self) -> Option<(Vec3, f32)> {
        let (w, rot) = self.bail?;
        let d = clip_len(&self.clip).unwrap_or(1.0);
        let (me, yaw) = motion(&self.clip, d);
        let h = self.seat.seat.y - self.seat.ground_y;
        let p = w + rot * Vec3::new(me.x, -h, me.z);
        let f = rot * Vec3::Z;
        Some((p, f.x.atan2(f.z) + yaw - std::f32::consts::PI))
    }

    /// eject188: where a moving exit's body (feet) is now, in the world; None = no such exit is carrying it.
    pub(crate) fn bail_at188(&self) -> Option<Vec3> {
        let (w, rot) = self.bail.filter(|_| self.phase == Phase::Bail)?;
        if self.t <= 0.0 { return Some(w); } // the seat
        let d = clip_len(&self.clip).unwrap_or(1.0);
        let (me, _) = motion(&self.clip, self.t.min(d));
        let (me_end, _) = motion(&self.clip, d);
        let yk = if self.kind == ExitKind::Overturned { 1.0 } else { (self.seat.seat.y - self.seat.ground_y) / (-me_end.y).max(0.2) };
        Some(w + rot * Vec3::new(me.x, me.y * yk, me.z))
    }

    /// eject188: a wall moved the body by `by`: the rest of the exit goes on from there, without the speed into the wall.
    pub(crate) fn push188(&mut self, by: Vec3) {
        if let Some((w, _)) = self.bail.as_mut() { *w += by; }
        let n = by.with_y(0.0).normalize_or_zero();
        self.bail_vel -= n * self.bail_vel.dot(n).min(0.0);
    }

    /// Where the player ends up after the exit clip (car space feet, model yaw).
    pub fn exit_end(&self) -> (Vec3, f32) {
        let d = clip_len(&self.clip).unwrap_or(1.0);
        let (me, yaw) = motion(&self.clip, d);
        let drop = (-me.y).max(0.2);
        let h = self.seat.seat.y - self.seat.ground_y;
        (self.seat.seat + Vec3::new(me.x, me.y * h / drop, me.z), yaw)
    }

    fn done_frame(&self) -> Frame {
        Frame { anim: Self::anim("gml1_bs_sd", 0.0, true), body: Self::body(self.seat.seat, 0.0), door: None, done: true, seated: false, world: false }
    }

    fn anim(name: &str, time: f32, looping: bool) -> stilwater_move::Animation {
        let duration = clip_len(name).unwrap_or(1.0);
        stilwater_move::Animation { name: name.to_string(), time, duration, looping, blend: 0.0 }
    }

    fn body(pos: Vec3, yaw: f32) -> Mat4 {
        Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), pos)
    }

    /// Advance by `dt`.
    pub fn step(&mut self, dt: f32) -> Frame {
        self.t += dt;
        if self.logged != self.phase {
            self.logged = self.phase;
            log::info!("veh27: phase {:?}", self.phase);
        }
        let p = prefix(self.seat.side);
        let seat = self.seat.seat;
        let h = seat.y - self.seat.ground_y;
        match self.phase {
            Phase::Approach => {
                let speed = if self.v147 >= 0.0 { // drive147 RUNIN147: accelerate from the player's speed, slow down at the door
                    let rem: f32 = std::iter::once(self.pos).chain(self.path.iter().copied()).collect::<Vec<_>>().windows(2).map(|w| (w[1] - w[0]).with_y(0.0).length()).sum();
                    let end = if self.open_clip.ends_with("open_slap") || self.move_clip == SPRINT { self.speed } else { RUNIN147_END };
                    let stop = (2.0 * RUNIN147_DEC * rem).sqrt().max(end);
                    self.v147 = (self.v147 + RUNIN147_ACC * dt).min(self.speed).min(stop);
                    self.v147
                } else { self.speed };
                let mut step = speed * dt;
                while step > 0.0 && self.path.len() > 1 {
                    let to = self.path[0] - self.pos;
                    let l = to.with_y(0.0).length();
                    if l <= step {
                        self.pos = self.path.remove(0);
                        step -= l;
                    } else {
                        break;
                    }
                }
                let target = self.path[0];
                let to = (target - self.pos).with_y(0.0);
                let l = to.length();
                let mut arrived = false;
                if l > 1e-3 {
                    let mv = to / l * step.min(l);
                    self.pos += mv;
                    let mut want = to.x.atan2(to.z);
                    // veh55: on the last leg, turn towards the door clip's start facing over the last 1.2 m
                    // (was: run straight in, then spin ~100 deg on the spot at ~1000 deg/s)
                    if enter55_on() && self.path.len() == 1 {
                        let first = if self.door_was_open { self.clip.clone() } else { self.open_clip.clone() };
                        let (_, face) = motion(&first, 0.0);
                        let k = (1.0 - (l - step.min(l)) / 1.2).clamp(0.0, 1.0);
                        want += wrap(face - want) * k * k;
                    }
                    let dy = wrap(want - self.yaw);
                    self.yaw += dy.clamp(-TURN_RATE * dt, TURN_RATE * dt);
                    self.walk_t += if self.v147 >= 0.0 { // drive147 RUNIN147: clip rate follows the speed
                        let cs = if speed < 2.4 { WALK_SPEED } else if self.move_clip == SPRINT { SPRINT_SPEED32 } else { RUN_SPEED32 };
                        dt * (speed / cs).clamp(0.5, 1.5)
                    } else { dt };
                } else {
                    // At the door: turn to the clip's start facing.
                    let first = if self.door_was_open { self.clip.clone() } else { self.open_clip.clone() };
                    let (_, want) = motion(&first, 0.0);
                    let dy = wrap(want - self.yaw);
                    // car32: a running player swings round faster (GUESSED).
                    let rate = if car32_on() && self.run { TURN_RATE * 2.0 } else { TURN_RATE };
                    self.yaw += dy.clamp(-rate * dt, rate * dt);
                    arrived = dy.abs() < if car32_on() && self.run { 0.25 } else { 0.05 };
                }
                let moving = l > 1e-3;
                let name = if !moving { "gml1_bs_sd" } else if self.v147 >= 0.0 && speed < 2.4 { WALK } else { self.move_clip }; // drive147 RUNIN147: walk while slow
                let frame = Frame { anim: Self::anim(name, self.walk_t, true), body: Self::body(self.pos, self.yaw), door: None, done: false, seated: false, world: false };
                if arrived {
                    self.phase = if self.door_was_open { Phase::GetIn } else { Phase::OpenOut };
                    self.t = 0.0;
                }
                frame
            }
            Phase::OpenOut => {
                let name = self.open_clip.clone();
                let d = clip_len(&name).unwrap_or(1.0);
                let (_, yaw) = motion(&name, self.t);
                // car32: open_slap "open door" trigger frame 8 (VERIFIED, 0.27 s); swing length GUESSED.
                let door = if name.ends_with("open_slap") { smooth(0.20, 0.45, self.t) } else { smooth(0.30, 0.80, self.t) };
                let f = Frame { anim: Self::anim(&name, self.t, false), body: Self::body(self.pos, yaw), door: Some(door), done: false, seated: false, world: false };
                if self.t >= d {
                    self.phase = Phase::GetIn;
                    self.t = 0.0;
                }
                f
            }
            Phase::GetIn => {
                let d = clip_len(&self.clip).unwrap_or(1.0);
                let tm = if enter55_on() { self.t.min(Self::end_t(&self.clip, d)) } else { self.t }; // veh55: no Y drop at the end
                let (me, _) = motion(&self.clip, tm);
                let (_, yaw) = motion(&self.clip, self.t);
                let (me_end, _) = motion(&self.clip, Self::end_t(&self.clip, d));
                let scale = if me_end.y.abs() > 0.1 { h / me_end.y } else { 1.0 };
                let start = Vec3::new(seat.x - me_end.x, self.seat.ground_y, seat.z - me_end.z);
                let pos = start + Vec3::new(me.x, me.y * scale, me.z) + Vec3::Z * self.dz55 * (1.0 - smooth(0.0, Self::end_t(&self.clip, d), self.t)); // veh55: SR2 door shift fades out
                // fix144b HEAD144 (#225 USER s141 'head pokes through the roof while getting in'): the pose is held at end_t too. getin_med's last
                // 0.1 s lifts the pelvis 0.60 m / head to 1.18 m above the seat (the clip's root drops Y there; ENTER55 holds only the root) =
                // head up through the roof for ~0.1 s before close_in (VERIFIED test head225, job world12 15050). STILWATER_HEAD144=0 = old.
                let ta = if enter55_on() && head144_on() { tm } else { self.t };
                let f = Frame { anim: Self::anim(&self.clip, ta, false), body: Self::body(pos, yaw), door: Some(1.0), done: false, seated: false, world: false };
                if self.t >= d {
                    // car32: passenger door -> slide straight over (the door swings shut meanwhile).
                    self.phase = if self.shuffle.is_some() { Phase::Shuffle } else { Phase::CloseIn };
                    self.t = 0.0;
                }
                f
            }
            Phase::CloseIn => {
                let name = format!("{p}_close_in");
                let d = clip_len(&name).unwrap_or(1.0);
                // "close door" trigger at frame 15 (VERIFIED); the swing before it is GUESSED.
                let door = 1.0 - smooth(0.22, 0.5, self.t);
                let done = self.t >= d;
                if done && self.shuffle.is_some() {
                    self.phase = Phase::Shuffle;
                    self.t = 0.0;
                    return Frame { anim: Self::anim(&name, d, false), body: Self::body(seat, 0.0), door: Some(door), done: false, seated: false, world: false };
                }
                Frame { anim: Self::anim(&name, self.t, false), body: Self::body(seat, 0.0), door: Some(door), done, seated: self.shuffle.is_none(), world: false }
            }
            Phase::Shuffle => {
                // car32: slide from the passenger seat to the driver seat (gml1_pa_to_dr; its track
                // is mapped onto the seat-to-seat line, GUESSED).
                let name = "gml1_pa_to_dr";
                let d = clip_len(name).unwrap_or(1.0);
                let to = self.shuffle.map_or(seat, |s| s.seat);
                let (me, yaw) = motion(name, self.t.min(d));
                let (me_end, _) = motion(name, d);
                let frac = if me_end.x.abs() > 0.05 { (me.x / me_end.x).clamp(0.0, 1.0) } else { (self.t / d).clamp(0.0, 1.0) };
                let pos = seat + (to - seat) * frac;
                let done = self.t >= d;
                if done {
                    if let Some(dr) = self.shuffle.take() {
                        self.seat = dr;
                    }
                }
                let door = (!done).then(|| 1.0 - smooth(0.15, 0.55, self.t)); // GUESSED swing
                Frame { anim: Self::anim(name, self.t.min(d), false), body: Self::body(pos, yaw), door, done, seated: done, world: false }
            }
            Phase::OpenIn => {
                let name = format!("{p}_open_in");
                let d = clip_len(&name).unwrap_or(0.6);
                let door = smooth(0.08, 0.5, self.t);
                // bugs143 STANDUP143 (#224): passenger side = the close clip backwards (seated), see standup143_on
                if p == "gml1_pa" && standup143_on() && let Some(dc) = clip_len("gml1_pa_close_in") {
                    const SPAN: f32 = 0.6; // GUESSED: length of the push (driver clip 0.63 s)
                    let from = (0.15 + SPAN).min(dc);
                    let f = Frame { anim: Self::anim("gml1_pa_close_in", (from - self.t).max(0.0), false), body: Self::body(seat, 0.0), door: Some(door), done: false, seated: false, world: false };
                    if self.t >= SPAN { self.phase = Phase::GetOut; self.t = 0.0; }
                    return f;
                }
                let f = Frame { anim: Self::anim(&name, self.t, false), body: Self::body(seat, 0.0), door: Some(door), done: false, seated: false, world: false };
                if self.t >= d {
                    self.phase = Phase::GetOut;
                    self.t = 0.0;
                }
                f
            }
            Phase::Bail => {
                // car32: moving exit, world space. Momentum carries the body while airborne,
                // then it slides to a stop (GUESSED decay); the clip's motion track is in the
                // seat frame at the moment the player let go.
                let d = clip_len(&self.clip).unwrap_or(1.0);
                let Some((mut w, rot)) = self.bail else { return self.done_frame() };
                let carry = if self.t < 0.3 { 0.85 } else { 0.0 };
                w += self.bail_vel * carry * dt;
                if self.t >= 0.3 {
                    w += self.bail_vel * 0.85 * (-(self.t - 0.3) * 6.0).exp() * dt;
                }
                self.bail = Some((w, rot));
                let (me, yaw) = motion(&self.clip, self.t.min(d));
                let (me_end, _) = motion(&self.clip, d);
                let drop = (-me_end.y).max(0.2);
                let yk = if self.kind == ExitKind::Overturned { 1.0 } else { h / drop }; // drive38: overturned = track unscaled
                let pos = w + rot * Vec3::new(me.x, me.y * yk, me.z);
                let body = Mat4::from_rotation_translation(rot * Quat::from_rotation_y(yaw), pos);
                let door = smooth(0.0, 0.15, self.t);
                let done = self.t >= d && self.land.is_none();
                if self.t >= d && self.land.is_some() {
                    self.phase = Phase::BailLand;
                    self.t = 0.0;
                }
                Frame { anim: Self::anim(&self.clip, self.t.min(d), false), body, door: Some(door), done, seated: false, world: true }
            }
            Phase::BailLand => {
                let name = self.land.clone().unwrap_or_default();
                let d = clip_len(&name).unwrap_or(0.5);
                let (w, rot) = self.bail.unwrap_or((Vec3::ZERO, Quat::IDENTITY));
                let (me, yaw) = motion(&self.clip, clip_len(&self.clip).unwrap_or(1.0));
                let pos = w + rot * Vec3::new(me.x, -h, me.z);
                let body = Mat4::from_rotation_translation(rot * Quat::from_rotation_y(yaw), pos);
                Frame { anim: Self::anim(&name, self.t.min(d), false), body, door: None, done: self.t >= d, seated: false, world: true }
            }
            Phase::GetOut => {
                let d = clip_len(&self.clip).unwrap_or(1.0);
                let (me, yaw) = motion(&self.clip, self.t);
                let (me_end, _) = motion(&self.clip, d);
                let drop = (-me_end.y).max(0.2);
                let pos = seat + Vec3::new(me.x, me.y * h / drop, me.z);
                Frame { anim: Self::anim(&self.clip, self.t, false), body: Self::body(pos, yaw), door: Some(1.0), done: self.t >= d, seated: false, world: false }
            }
        }
    }
}

/// Seated pose while driving (car space).
pub fn seated_frame(car: &Car, side: f32, t: f32) -> Option<(stilwater_move::Animation, Mat4)> {
    let name = if side > 0.0 { "gml1_dr_dr" } else { "gml1_pa_dr_a" };
    clip_len(name)?;
    let s = seat(car, side);
    Some((Seq::anim(name, t, true), Mat4::from_translation(s.seat)))
}

/// cars53 (U6): the user's F / pad Y. Inside a vehicle: get out of it. On foot: enter the NEAREST vehicle in
/// reach (car: distance outside its box / 3 m, motorbike: centre / 2.5 m, heli: centre / 7 m - each game
/// radius normalised, GUESSED comparison); nothing in reach: the car toggle still goes through (a moving
/// traffic car next to the player is car-jacked by sr2_cars hijack44) but never spawns a car.
/// STILWATER_FNEAREST53=0 = old order (heli in reach, then motorbike in reach, then car).
pub(crate) fn toggle_nearest53(drive: &mut crate::drive::Drive, bikes: &mut crate::bike::Bikes, helis: &mut crate::heli::Helis, player: &crate::player::Player) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let nearest = *ON.get_or_init(|| !std::env::var("STILWATER_FNEAREST53").is_ok_and(|v| v.trim() == "0"));
    if drive.driving() { drive.request_toggle_user53(); return; }
    if !nearest || bikes.riding() || helis.flying() || player.in_vehicle() {
        if !bikes.riding() && helis.request_toggle(player) {} else if !bikes.request_toggle(player) { drive.request_toggle_user53(); }
        return;
    }
    let p = player.position();
    let r147 = crate::drive::enter_radius147(); // drive147 RUNIN147
    let car = drive.near_dist53(player.physics(), p, r147).map(|d| d / r147);
    let bike = bikes.nearest(p).filter(|(_, d)| *d < 2.5).map(|(_, d)| d / 2.5);
    let heli = helis.sim.as_ref().map(|s| s.pos.distance(p)).filter(|d| *d < 7.0).map(|d| d / 7.0);
    let best = [(0, car), (1, bike), (2, heli)].into_iter().filter_map(|(k, d)| d.map(|d| (k, d))).min_by(|a, b| a.1.total_cmp(&b.1));
    log::info!("cars53: F nearest vehicle car {car:.2?} motorbike {bike:.2?} heli {heli:.2?} -> {:?}", best.map(|b| ["car", "motorbike", "heli"][b.0]));
    match best.map(|b| b.0) {
        Some(2) if helis.request_toggle(player) => {}
        Some(1) if bikes.request_toggle(player) => {}
        _ => drive.request_toggle_user53(),
    }
}

/// cars53 (U7): motorbike chase camera with free look. The camera's yaw / pitch changed since the last
/// frame we set = user look (mouse / right stick) -> an orbit offset on top of the behind-the-bike yaw
/// and base pitch; after BIKECAM53_HOLD s without look input it eases back (GUESSED, like carcam34).
/// Without STILWATER_ENTERCAM53 returns (behind, base) = old fixed camera.
pub(crate) fn bike_cam53(camera: &sr_render::FlyCamera, behind: f32, base_pitch: f32, dt: f32) -> (f32, f32) {
    const BIKECAM53_HOLD: f32 = 1.5;
    if !crate::drive::entercam53_on() { return (behind, base_pitch); }
    #[derive(Default)]
    struct St { set: Option<(f32, f32)>, off: (f32, f32), idle: f32, last: Option<std::time::Instant> }
    static S: std::sync::Mutex<Option<St>> = std::sync::Mutex::new(None);
    let Ok(mut g) = S.lock() else { return (behind, base_pitch) };
    let st = g.get_or_insert_with(St::default);
    let now = std::time::Instant::now();
    if st.last.is_none_or(|l| now.duration_since(l).as_secs_f32() > 0.5) { *st = St::default(); } // new ride
    st.last = Some(now);
    let wrap = |a: f32| (a + 540.0).rem_euclid(360.0) - 180.0;
    if let Some((y, p)) = st.set {
        let (dy, dp) = (wrap(camera.yaw_deg - y), camera.pitch_deg - p);
        if dy.abs() + dp.abs() > 0.05 { st.idle = 0.0; } else { st.idle += dt; }
        st.off.0 = wrap(st.off.0 + dy);
        st.off.1 = (st.off.1 + dp).clamp(-50.0, 50.0);
    }
    let spin = std::env::var("STILWATER_ENTERCAM53_QA_SPIN").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.0); // cars53 QA = mouse
    if spin != 0.0 { st.off.0 = wrap(st.off.0 + spin * dt); st.idle = 0.0; }
    if st.idle > BIKECAM53_HOLD {
        let k = (-2.0 * dt).exp();
        st.off.0 *= k;
        st.off.1 *= k;
    }
    let out = (behind + st.off.0, (base_pitch + st.off.1).clamp(-80.0, 60.0));
    st.set = Some((out.0.rem_euclid(360.0), out.1));
    out
}

#[cfg(test)]
mod tests188 {
    use super::*;

    /// Walls = planes (point, normal), hit from both sides.
    fn cast(walls: &[(Vec3, Vec3)], o: Vec3, d: Vec3, max: f32) -> Option<(f32, Vec3)> {
        walls.iter().filter_map(|(p, n)| {
            let k = d.dot(*n);
            if k.abs() < 1e-6 { return None; }
            let t = (*p - o).dot(*n) / k;
            (t >= 0.0 && t <= max).then_some((t, if k > 0.0 { -*n } else { *n }))
        }).min_by(|a, b| a.0.total_cmp(&b.0))
    }

    #[test]
    fn body_stays_in_front_of_walls() {
        let w = [(Vec3::Z * 2.0, Vec3::NEG_Z)];
        let c = |o: Vec3, d: Vec3, m: f32| cast(&w, o, d, m);
        // head-on, far past the wall in one frame
        let p = sweep188(Vec3::ZERO, Vec3::Z * 12.0, &c);
        assert!((p.z - (2.0 - WALL188)).abs() < 1e-3, "{p}");
        // at an angle: stopped by the wall, still slides along it
        let p = sweep188(Vec3::ZERO, Vec3::new(3.0, 0.0, 3.0), &c);
        assert!((p.z - (2.0 - WALL188)).abs() < 1e-3 && (p.x - 3.0).abs() < 1e-3, "{p}");
        // short of the wall, and away from it: untouched
        for to in [Vec3::Z, Vec3::new(4.0, -0.3, -9.0)] { assert_eq!(sweep188(Vec3::ZERO, to, &c), to); }
    }

    #[test]
    fn corner_holds_and_floor_is_no_wall() {
        let w = [(Vec3::Z * 2.0, Vec3::NEG_Z), (Vec3::X * 2.0, Vec3::NEG_X)];
        let p = sweep188(Vec3::ZERO, Vec3::new(9.0, 0.0, 10.0), &|o, d, m| cast(&w, o, d, m));
        assert!(p.x < 2.0 && p.z < 2.0, "{p}");
        let floor = [(Vec3::ZERO, Vec3::Y)];
        let to = Vec3::new(1.0, -2.0, 0.0);
        assert_eq!(sweep188(Vec3::ZERO, to, &|o, d, m| cast(&floor, o, d, m)), to);
    }
}
