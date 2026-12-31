// SPDX-License-Identifier: Apache-2.0
//! move6: SR1 on-foot locomotion driven by the clips' root motion.
//!
//! The retail data has no walk/run/sprint speed or acceleration tables: the
//! locomotion clips are authored in place and carry a motion track (the root
//! translation and yaw over time). This controller therefore moves the body
//! with that root motion:
//!
//! * loops (walk / run / sprint / crouch walk / swim) move at the clip's
//!   root speed (walk 1.11, run 4.50, sprint 10.59, crouch walk 1.43,
//!   breaststroke 2.08, crawl 2.83 m/s for `gml1`);
//! * one-shots (run stop `bs_skid`, run 180 `bs_skid_trn`, walk stop, the
//!   90 degree stand turns, the climb clips) move and turn the body exactly
//!   as their motion track says, so the feet stay planted.
//!
//! The exe moves a collision capsule with the velocity this returns
//! (`Sr1Output::velocity`) except while climbing or swimming, where
//! `Sr1Output::owns_body` is set and `position` is authoritative.
//!
//! Engine conventions: facing 0 = -Z, positive facing turns left;
//! forward = (-sin f, 0, -cos f), right = (-forward.z, 0, forward.x).
//! Clip (rig) space: forward +Z, right +X (the `_lft` strafe clips move -X),
//! a positive yaw about +Y turns the clip to its right.

use crate::player_move::{Animation, Event, Probe};
use glam::Vec3;
use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

/// Single-player metered sprint (metered_sprint.xtbl, verified).
pub const SPRINT_USE_TIME: f32 = 10.0;
pub const SPRINT_RECHARGE_TIME: f32 = 9.0;
pub const SPRINT_RECHARGE_DELAY: f32 = 2.0;
pub const SPRINT_PANT_PERCENT: f32 = 0.25;
pub const SPRINT_JUMP_PENALTY: f32 = 0.0;
/// Fall speed that starts the panic fall (gameplay_constants.xtbl
/// `panic_fall_velocity`, verified).
pub const PANIC_FALL_VELOCITY: f32 = VERIFIED_PANIC_FALL_SPEED_MPS;
/// curb8b: ground this close under the feet keeps the controller grounded (m, GUESSED).
pub const CURB_COYOTE: f32 = 0.4;
/// curb8b: least drop (m) for Fall / HardLand (GUESSED; 12 m/s free fall needs ~7 m).
pub const CURB_HARD_DROP: f32 = 2.0;

/// Clip stems (without the anim-set prefix) used by the controller. All of
/// them are the `gml1` Default-group clips named in GML1.xtbl.
pub mod clip {
    pub const IDLE: &str = "bs_sd";
    pub const WALK: &str = "bs_walk";
    pub const RUN: &str = "bs_run";
    pub const SPRINT: &str = "bs_sprint";
    pub const CROUCH: &str = "bs_ch";
    pub const CROUCH_WALK: &str = "bs_ch_walk";
    pub const WALK_STOP: &str = "bs_walk_stp";
    pub const RUN_STOP: &str = "bs_skid";
    pub const RUN_180: &str = "bs_skid_trn";
    pub const TURN_LEFT: &str = "bs_sd_sttle_lft";
    pub const TURN_RIGHT: &str = "bs_sd_sttle_rgt";
    pub const JUMP_STAND: &str = "bs_jm_jump";
    pub const AIR_STAND: &str = "bs_jm_air";
    pub const LAND_STAND: &str = "bs_jm_land";
    pub const JUMP_RUN: &str = "bs_jr_jump";
    pub const AIR_RUN: &str = "bs_jr_air";
    pub const LAND_RUN: &str = "bs_jr_land";
    pub const TO_FALL: &str = "bs_jm_to_fl";
    pub const FALL: &str = "bs_fl";
    /// player55: PML1.xtbl `panic fall` = gml1_fl_pan, `land hard` = GML1_FL_Hrd, `land slam` = GML1_FL_Slm (VERIFIED).
    pub const FALL_PAN: &str = "fl_pan";
    pub const LAND_HARD: &str = "fl_hrd";
    pub const LAND_SLAM: &str = "fl_slm";
    pub const GRIP: [&str; 3] = ["bs_jm_to_gr_low", "bs_jm_to_gr_med", "bs_jm_to_gr_hi"];
    pub const CLIMB: [&str; 3] = ["bs_gr_sd_low", "bs_gr_sd_med", "bs_gr_sd_hi"];
    pub const TREAD: &str = "bs_swim_tred";
    pub const SWIM: &str = "bs_swim_breast";
    pub const SWIM_FAST: &str = "bs_swim_crawl";
    pub const PANT: &str = "bs_pt";
    pub const TO_PANT: &str = "bs_sd_topt";
    pub const PANT_TO_STAND: &str = "bs_pt_to_sd";
    pub const STAND_TO_CROUCH: &str = "bs_sd_to_ch";
    pub const CROUCH_TO_STAND: &str = "bs_ch_to_sd";
    pub const STRAFE: [&str; 4] = ["ps_rd_walk", "ps_rd_walk_bck", "ps_rd_walk_lft", "ps_rd_walk_rgt"];
    pub const STRAFE_JOG: [&str; 4] = ["ps_rd_jog", "ps_rd_jog_bck", "ps_rd_jog_lft", "ps_rd_jog_rgt"];

    /// Every stem the controller may ask for.
    pub fn all() -> Vec<&'static str> {
        let mut v = vec![
            IDLE, WALK, RUN, SPRINT, CROUCH, CROUCH_WALK, WALK_STOP, RUN_STOP, RUN_180, TURN_LEFT, TURN_RIGHT, JUMP_STAND,
            AIR_STAND, LAND_STAND, JUMP_RUN, AIR_RUN, LAND_RUN, TO_FALL, FALL, TREAD, SWIM, SWIM_FAST, PANT, TO_PANT,
            PANT_TO_STAND, STAND_TO_CROUCH, CROUCH_TO_STAND, FALL_PAN, LAND_HARD, LAND_SLAM, // player55
        ];
        v.extend(GRIP);
        v.extend(CLIMB);
        v.extend(STRAFE);
        v.extend(STRAFE_JOG);
        v
    }
}

/// Root motion of one clip: (seconds, rig-space translation from the clip
/// start, rig yaw from the start in radians). Rig yaw > 0 turns right.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MotionTrack {
    pub duration: f32,
    pub keys: Vec<(f32, Vec3, f32)>,
}

impl MotionTrack {
    /// A track moving straight forward at `speed` for `duration` seconds.
    pub fn linear(duration: f32, speed: f32) -> Self {
        Self { duration, keys: vec![(0.0, Vec3::ZERO, 0.0), (duration, Vec3::new(0.0, 0.0, speed * duration), 0.0)] }
    }

    /// Translation and yaw at `t` (clamped to the clip).
    pub fn sample(&self, t: f32) -> (Vec3, f32) {
        let k = &self.keys;
        if k.is_empty() {
            return (Vec3::ZERO, 0.0);
        }
        let t = t.clamp(0.0, self.duration.max(0.0));
        let j = k.partition_point(|key| key.0 <= t);
        if j == 0 {
            return (k[0].1, k[0].2);
        }
        if j >= k.len() {
            let l = k[k.len() - 1];
            return (l.1, l.2);
        }
        let (a, b) = (k[j - 1], k[j]);
        let f = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 0.0 };
        (a.1.lerp(b.1, f), a.2 + (b.2 - a.2) * f)
    }

    /// Whole-clip translation and yaw.
    pub fn total(&self) -> (Vec3, f32) {
        self.sample(self.duration)
    }

    /// Average horizontal root speed (m/s).
    pub fn speed(&self) -> f32 {
        let (p, _) = self.total();
        if self.duration > 1e-3 { Vec3::new(p.x, 0.0, p.z).length() / self.duration } else { 0.0 }
    }
}

/// The clips' lengths and root motion, by full lower-case stem.
#[derive(Clone, Debug, Default)]
pub struct ClipLib {
    /// Anim-set prefix, e.g. `gml1`.
    pub set: String,
    pub tracks: HashMap<String, MotionTrack>,
}

impl ClipLib {
    pub fn new(set: &str) -> Self {
        Self { set: set.to_ascii_lowercase(), tracks: HashMap::new() }
    }

    pub fn name(&self, short: &str) -> String {
        format!("{}_{short}", self.set)
    }

    pub fn get(&self, short: &str) -> Option<&MotionTrack> {
        self.tracks.get(&self.name(short))
    }

    pub fn has(&self, short: &str) -> bool {
        self.get(short).is_some()
    }

    pub fn duration(&self, short: &str) -> f32 {
        self.get(short).map(|t| t.duration).filter(|d| *d > 0.0).unwrap_or(0.5)
    }

    /// Root speed of a clip, or `fallback` when it is missing / static.
    pub fn speed_or(&self, short: &str, fallback: f32) -> f32 {
        self.get(short).map(MotionTrack::speed).filter(|s| *s > 0.05).unwrap_or(fallback)
    }
}

// s7-movefeel: The clip measurements below are the only physical movement
// numbers recovered from SR1 data.  Controller policy numbers remain guesses:
// the inspected player/controller code selects states and clips but does not
// expose acceleration, braking, heading-rate, jump impulse, or gravity.
pub const VERIFIED_WALK_ROOT_SPEED_MPS: f32 = 1.11;
pub const VERIFIED_RUN_ROOT_SPEED_MPS: f32 = 4.50;
/// move29: sprint 10.59 m/s is also the speed the RETAIL game moves the player at: a native trace of the
/// unmodified game logged walk 1.11 / sprint 10.3-10.6 m/s (research/HANDOFF-2026-10-02-locomotion-mod.md
/// :134-135, the "speed:" log before that mod scaled anything). The 3.7 m/s in that handoff is the mod's own
/// slowed sprint, NOT retail. Keep 10.59.
pub const VERIFIED_SPRINT_ROOT_SPEED_MPS: f32 = 10.59;
pub const VERIFIED_CROUCH_WALK_ROOT_SPEED_MPS: f32 = 1.43;
pub const VERIFIED_STRAFE_WALK_ROOT_SPEED_MPS: f32 = 1.20;
pub const VERIFIED_SWIM_BREAST_ROOT_SPEED_MPS: f32 = 2.08;
pub const VERIFIED_SWIM_CRAWL_ROOT_SPEED_MPS: f32 = 2.83;
pub const VERIFIED_RUN_STOP_ROOT_DISTANCE_M: f32 = 1.01;
pub const VERIFIED_RUN_STOP_ROOT_TIME_S: f32 = 0.733;
pub const VERIFIED_RUN_180_ROOT_DISTANCE_M: f32 = 0.97;
pub const VERIFIED_RUN_180_TURN_TIME_S: f32 = 0.167;
pub const VERIFIED_RUN_180_BACK_DISTANCE_M: f32 = 0.70;
pub const VERIFIED_WALK_STOP_ROOT_DISTANCE_M: f32 = 0.106;
pub const VERIFIED_WALK_STOP_TIME_S: f32 = 0.667;
pub const VERIFIED_STAND_TURN_LEFT_TIME_S: f32 = 0.67;
pub const VERIFIED_STAND_TURN_RIGHT_TIME_S: f32 = 0.70;
pub const VERIFIED_PANIC_FALL_SPEED_MPS: f32 = 12.0;

/// play145 JUMP145 (#238 'jump in place feels wrong, like the gravity is off'): retail jump, VERIFIED in the exe image + GML1 tables:
/// Jump_height [827D099C] = 0.85 m, Character_gravity_multiplier [827D0988] = 1.5 (world 9.8 -> 14.7 m/s2), launch speed =
/// sqrt(2 * g * height) (sub_8227C208) = 5.0 m/s, 0.68 s in the air (old: 1 g, 0.86 s = floaty). The body leaves the ground at
/// the start clip's 'jump takeoff' trigger (frame 3 at 30 fps, sub_823F6E78), not on the key press, and the landing clip can be
/// cut by the next jump from its 'interruptable' trigger (frame 3), by walking at 50 % (sub_823F6CB0). STILWATER_JUMP145=0 = old.
pub fn jump145_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_JUMP145").is_ok_and(|v| v.trim() == "0"))
}
pub const JUMP145_HEIGHT: f32 = 0.85;
pub const JUMP145_GRAVITY: f32 = 9.8 * 1.5;
/// Start clip time (s) of the 'jump takeoff' trigger; also the landing clip's 'interruptable' trigger.
pub const JUMP145_TRIGGER: f32 = 3.0 / 30.0;

/// Every field is annotated as VERIFIED (clip/table evidence) or GUESSED
/// (controller policy not recoverable from the inspected retail evidence).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sr1Tuning {
    /// Loop speeds (m/s): VERIFIED from the named clips' root motion.
    pub walk_speed: f32,
    pub run_speed: f32,
    pub sprint_speed: f32,
    pub crouch_speed: f32,
    pub strafe_speed: f32,
    /// GUESSED: the inspected handoff measured only `ps_rd_walk`.
    pub strafe_jog_speed: f32,
    /// VERIFIED from `bs_swim_breast` root motion.
    pub swim_speed: f32,
    /// VERIFIED from `bs_swim_crawl` root motion.
    pub swim_fast_speed: f32,
    /// Stick magnitude that runs instead of walking (GUESSED).
    pub run_threshold: f32,
    /// Stick dead zone (GUESSED).
    pub dead_zone: f32,
    /// Speeding up / slowing down between loop speeds (m/s^2, GUESSED:
    /// idle -> run in 0.25 s, run -> sprint in 0.35 s).
    pub accel: f32,
    pub sprint_accel: f32,
    pub decel: f32,
    /// Turn rates (rad/s) toward the stick at walk / run / sprint (GUESSED).
    pub turn_slow: f32,
    pub turn_run: f32,
    pub turn_sprint: f32,
    /// Turn rate toward the aim heading while strafing (GUESSED).
    pub turn_aim: f32,
    /// Stick vs facing angle that plays the run 180 (GUESSED).
    pub skid_angle: f32,
    /// Speed above which releasing the stick plays the run stop / a
    /// reversal plays the run 180 (GUESSED; between walk and run).
    pub skid_speed: f32,
    /// Running jump above this speed (GUESSED).
    pub run_jump_speed: f32,
    /// Jump take-off vertical speed (m/s, GUESSED: ~0.9 m apex with g).
    pub jump_speed: f32,
    /// Gravity (m/s^2, GUESSED: Havok default).
    pub gravity: f32,
    /// Air steering: turn rate (rad/s) and horizontal accel (GUESSED).
    pub air_turn: f32,
    pub air_accel: f32,
    /// One-shots may be interrupted by new input after this fraction.
    pub interrupt_at: f32,
    /// Climb height bands (feet to ledge top, m). The clips' root motion
    /// rises 0.96 (low), 1.78 (med) and 2.50 m (high); the band limits are
    /// the midpoints (GUESSED), climb_min / climb_max GUESSED.
    pub climb_min: f32,
    pub climb_low_max: f32,
    pub climb_med_max: f32,
    pub climb_max: f32,
    /// Water: start swimming when the surface is this far above the feet;
    /// the body origin floats this far under the surface (GUESSED).
    pub swim_depth: f32,
    pub swim_float: f32,
    pub swim_turn: f32,
    /// Drop (m) that plays a landing clip without a jump (GUESSED).
    pub land_drop: f32,
    /// move7: use the traced retail gait selector (`crate::retail`): stick
    /// smoothing, walk/run threshold, run stop / run 180 only from sprint.
    pub retail_gait: bool,
    /// move7: speed cross-fade time between gaits (s). INFERRED from the
    /// retail action blend `[8201ECBC]` = 0.2 (the gait speed is the clip's
    /// root speed, so a clip cross-fade blends the speed over this time).
    pub gait_blend: f32,
}

/// climb134 FENCE134 (#49): fence / thin-wall climb-over. STILWATER_FENCE134=0 = old (climb_max 2.65, no fence-over).
pub fn fence134_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_FENCE134").is_ok_and(|v| v.trim() == "0"))
}
/// climb134: retail cvar max_climb_height [827AE140] = 3.15 m (VERIFIED, play128 exe image). Old engine limit 2.65 (GUESSED).
pub const FENCE134_CLIMB_MAX: f32 = 3.15;
/// climb134: retail cvar min_climb_height [827AE13C] = 0.75 m (VERIFIED, play128) - used as the fence-over minimum.
pub const FENCE134_CLIMB_MIN: f32 = 0.75;

/// climb135 FENCE135 (#49 polish): a fence-over leaves the climb clip once its root motion is done (body over the edge) and
/// drops at once in the air / fall clips (FENCE134 played the whole grip-to-stand clip: a kneel + stand-up in mid-air past the
/// edge, then walked off it); the follow camera skips the fence sheet the head pokes through while climbing (FENCE134: the
/// camera ray started inside the fence -> pulled in to 0.2 m = into the player's face). Followers climb the same fence.
/// STILWATER_FENCE135=0 = old (FENCE134 as shipped). Release push 1.2 m/s GUESSED.
pub fn fence135_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_FENCE135").is_ok_and(|v| v.trim() == "0"))
}
/// climb135: forward speed (m/s) given when a fence-over lets go of the edge (GUESSED: clears the capsule off the rail).
pub const FENCE135_PUSH: f32 = 1.2;
/// climb135: true while the player's controller runs a climb (grip / climb clips); read by the follow camera.
pub static CLIMB135: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn climbing135() -> bool {
    fence135_on() && CLIMB135.load(std::sync::atomic::Ordering::Relaxed)
}
/// climb135: share of the climb clip's root-motion time after which a fence-over lets go (LOOKED job 14600: the gr_sd pose is
/// over the rail at ~0.6 of it and kneels on air by 0.8; the root is then ~0.34 m past the fence face = clear of the 0.35 m
/// capsule; GUESSED). QA override STILWATER_FENCE135_CUT.
pub fn fence135_cut() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_FENCE135_CUT").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.65).clamp(0.3, 1.0))
}
/// climb135: time (s) in a climb clip where its root motion is done (first key with >= 97 % of the final rise), clamped to the clip.
pub fn root_done135(t: &MotionTrack) -> f32 {
    let total = t.keys.last().map_or(Vec3::ZERO, |k| k.1);
    if total.y <= 0.05 { return t.duration; }
    t.keys.iter().find(|k| k.1.y >= total.y * 0.97).map_or(t.duration, |k| k.0).clamp(0.05, t.duration.max(0.05))
}

impl Default for Sr1Tuning {
    fn default() -> Self {
        Self {
            walk_speed: VERIFIED_WALK_ROOT_SPEED_MPS,
            run_speed: VERIFIED_RUN_ROOT_SPEED_MPS,
            sprint_speed: VERIFIED_SPRINT_ROOT_SPEED_MPS,
            crouch_speed: VERIFIED_CROUCH_WALK_ROOT_SPEED_MPS,
            strafe_speed: VERIFIED_STRAFE_WALK_ROOT_SPEED_MPS,
            strafe_jog_speed: 3.0,
            swim_speed: VERIFIED_SWIM_BREAST_ROOT_SPEED_MPS,
            swim_fast_speed: VERIFIED_SWIM_CRAWL_ROOT_SPEED_MPS,
            run_threshold: 0.6,
            dead_zone: 0.12,
            accel: 18.0,
            sprint_accel: 17.0,
            decel: 20.0,
            turn_slow: 12.0,
            turn_run: 7.0,
            turn_sprint: 4.0,
            turn_aim: 15.0,
            skid_angle: 2.6,
            skid_speed: 3.0,
            run_jump_speed: 2.5,
            jump_speed: if jump145_on() { (2.0 * JUMP145_GRAVITY * JUMP145_HEIGHT).sqrt() } else { 4.2 }, // play145
            gravity: if jump145_on() { JUMP145_GRAVITY } else { 9.81 }, // play145
            air_turn: 1.5,
            air_accel: 2.0,
            interrupt_at: 0.45,
            climb_min: 0.5,
            climb_low_max: 1.37,
            climb_med_max: 2.14,
            climb_max: if fence134_on() { FENCE134_CLIMB_MAX } else { 2.65 }, // climb134: retail max_climb_height VERIFIED
            swim_depth: 1.1,
            swim_float: 0.15,
            swim_turn: 3.0,
            land_drop: 0.8,
            retail_gait: true,
            gait_blend: crate::retail::ACTION_BLEND,
        }
    }
}

/// One frame of player input, already camera-relative.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sr1Input {
    /// World-space move direction (y ignored); its length is the stick
    /// magnitude (keyboard: 1 = run, 0.5 = walk).
    pub stick: Vec3,
    pub sprint: bool,
    /// Crouch toggle state (the exe flips it on the key press).
    pub crouch: bool,
    /// Jump pressed this frame.
    pub jump: bool,
    /// Aiming: strafe, face this heading (engine facing).
    pub aim: Option<f32>,
}

/// What the body does this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sr1State {
    Idle,
    Walk,
    Run,
    Sprint,
    WalkStop,
    RunStop,
    Run180,
    TurnInPlace,
    Crouch,
    CrouchWalk,
    CrouchTransition,
    Strafe,
    Takeoff,
    Air,
    Fall,
    Land,
    HardLand,
    Grip,
    Climb,
    Tread,
    Swim,
    Pant,
}

impl Sr1State {
    pub fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Walk => "walk",
            Self::Run => "run",
            Self::Sprint => "sprint",
            Self::WalkStop => "walk_stop",
            Self::RunStop => "run_stop",
            Self::Run180 => "run_180",
            Self::TurnInPlace => "turn",
            Self::Crouch => "crouch",
            Self::CrouchWalk => "crouch_walk",
            Self::CrouchTransition => "crouch_trans",
            Self::Strafe => "strafe",
            Self::Takeoff => "takeoff",
            Self::Air => "air",
            Self::Fall => "fall",
            Self::Land => "land",
            Self::HardLand => "hard_land",
            Self::Grip => "grip",
            Self::Climb => "climb",
            Self::Tread => "tread",
            Self::Swim => "swim",
            Self::Pant => "pant",
        }
    }

    fn grounded_move(self) -> bool {
        matches!(self, Self::Idle | Self::Walk | Self::Run | Self::Sprint | Self::Crouch | Self::CrouchWalk | Self::Strafe | Self::Pant)
    }
}

/// A clip playing once (its root motion may move / turn the body).
#[derive(Clone, Debug, PartialEq)]
struct OneShot {
    short: &'static str,
    t: f32,
    duration: f32,
    /// Apply the clip's root motion to the body.
    root: bool,
    /// Facing / position at the clip start (root motion is relative to it).
    facing0: f32,
    /// Root translation already applied (rig space).
    applied: Vec3,
    applied_yaw: f32,
    /// May be cut short by input after `interrupt_at`.
    interruptible: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ClimbPlan {
    start: Vec3,
    facing: f32,
    band: usize,
    /// Scale of the clips' root motion (forward, up) to reach the landing.
    scale_fwd: f32,
    scale_up: f32,
    grip_done: bool,
    /// climb135 FENCE135: Some(climb clip time where the fence-over lets go of the edge) for a fence, None = ledge.
    fence135: Option<f32>,
}

/// Controller output for one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Sr1Output {
    pub state: Sr1State,
    /// Wanted world velocity (horizontal) for the collision capsule.
    pub velocity: Vec3,
    /// Start a jump with this vertical speed this frame.
    pub jump_velocity: Option<f32>,
    /// The controller places the body (climb, swim): use `position`.
    pub owns_body: bool,
    pub position: Vec3,
    pub facing: f32,
    pub speed: f32,
    pub stamina: f32,
    pub exhausted: bool,
    pub animation: Animation,
    pub events: Vec<Event>,
    /// player55: landed this frame (drop height, kind) - fall damage / landing fx.
    pub land55: Option<Land55>,
    /// player55: entered the water this frame at this speed (m/s) - splash fx.
    pub water55: Option<f32>,
}

/// player55: one landing. Retail (recomp sub_82460BF0 landing handler + sub_82463668 fall damage, VERIFIED):
/// jump state: drop >= 2.5 m -> `land hard` (action 50) else the jump land clips; panic fall state -> `land slam`
/// (action 51); both then fall damage = max hp * (drop - 4.0) * Human_fall_damage_percent 0.2.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Land55 {
    /// Fall start height minus the landing height (m).
    pub drop: f32,
    /// Fastest fall speed of the airborne phase (m/s).
    pub speed: f32,
    /// 0 normal land, 1 land hard, 2 land slam.
    pub kind: u8,
    /// fall166: the old (apex-based, s55) drop of the same landing, for the log.
    pub old: f32,
}

/// player55: retail `land hard` drop (sub_82460BF0: y - start < -2.5, float 0x82089AC8, VERIFIED).
pub const HARD_LAND_DROP55: f32 = 2.5;

/// fall166 (#119 USER s166 'fall damage still weird, use the real game values'): retail fall start height + damage rule
/// (VERIFIED recomp: sub_8243A7B0 / sub_823F6990 / sub_82463100 / sub_82460BF0 / sub_82463668). STILWATER_FALL166=0 = old
/// (drop from the apex of the air phase, FALL123 0.05 guess).
pub fn fall166_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_FALL166").is_ok_and(|v| v.trim() == "0"))
}
/// fall166 FALLANIM166 (USER s166 'the falling animation happens at weird moments'): retail rule for leaving the ground
/// (sub_8243A7B0, VERIFIED): a human without ground contact only enters the fall state when it already falls faster than
/// 3 m/s (float 0x82089844 = -3.0) AND a ray from 1 m over the feet to 2 m under them (floats 0x820875F8 = 1.0,
/// 0x8203B42C = 2.0) finds no ground. Until then the ground states / clips go on (no air clip, no landing clip, one-shots
/// keep playing). STILWATER_FALLANIM166=0 = old (air clip after 0.25 s off the ground, landing clip after 0.8 m).
pub fn fallanim166_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_FALLANIM166").is_ok_and(|v| v.trim() == "0"))
}
/// fall166: retail fall-state entry speed (m/s, VERIFIED float 0x82089844) and ground ray (1 m up, 2 m down, VERIFIED).
pub const FALL166_SPEED: f32 = 3.0;
pub const FALL166_RAY_UP: f32 = 1.0;
pub const FALL166_RAY_DOWN: f32 = 2.0;

/// player55: STILWATER_FALL55=0 = old landings (no land hard / slam / panic clip, no fall damage).
pub fn fall55_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FALL55").map_or(true, |v| v.trim() != "0"))
}

/// feedback55: SPRINT55 - a sprint TAP (button released for a moment) keeps sprinting (speed + anim)
/// for this long while the stick stays at run, so tapping sprint (MP habit) does not drop to the run
/// clip and back every tap. GUESSED value (taps at >= 2.5 Hz stay a sprint).
pub const SPRINT_TAP_GRACE55: f32 = 0.4;

/// feedback55: STILWATER_SPRINT55=0 = old (sprint ends the frame the button is released).
pub fn sprint55_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SPRINT55").map_or(true, |v| v.trim() != "0"))
}

/// The SR1 on-foot controller.
pub struct Sr1Move {
    pub tuning: Sr1Tuning,
    pub clips: ClipLib,
    pub position: Vec3,
    pub facing: f32,
    /// Current horizontal speed along `move_dir` (m/s).
    pub speed: f32,
    move_dir: Vec3,
    pub state: Sr1State,
    pub stamina: f32,
    stamina_delay: f32,
    pub exhausted: bool,
    grounded: bool,
    vertical: f32,
    air_time: f32,
    fall_speed: f32,
    /// Highest point of the current airborne phase.
    air_peak: f32,
    jumped: bool,
    oneshot: Option<OneShot>,
    climb: Option<ClimbPlan>,
    swimming: bool,
    swim_from118: Vec3, // swim118
    was_crouched: bool,
    /// Clock of the current loop (for the output time).
    loop_time: f32,
    loop_clip: &'static str,
    /// move7: retail gait selector + speed cross-fade state.
    gait: crate::retail::RetailGait,
    blend_from: f32,
    blend_target: f32,
    /// player55: pending landing / water entry for the next output.
    land55: Option<Land55>,
    water55: Option<f32>,
    /// feedback55: sprint tap grace left (s).
    sprint_tap55: f32,
    /// climb135 FENCE135: (y where a fence-over let go, seconds since) - airborne until 0.6 m below it (the capsule brushes the rail).
    drop135: Option<(f32, f32)>,
    /// play145 JUMP145: seconds until the take-off of a started jump (wind-up on the ground).
    windup145: Option<f32>,
    /// fall166: retail airborne flag (human +216 bit 0x10000000): set at jump take-off or when the fall state starts (sub_8243A7B0).
    fell166: bool,
    /// fall166: retail fall start height (human +564): y when the fall state started.
    start166: f32,
    /// fall166 FALLANIM166: off the ground this frame but not falling by the retail rule (ground within 2 m) -> ground states.
    soft166: bool,
    /// fall166: highest feet height since the last ground contact (frame-rate independent fall start).
    peak166: f32,
}

impl Sr1Move {
    pub fn new(position: Vec3, facing: f32, clips: ClipLib) -> Self {
        let mut m = Self {
            tuning: Sr1Tuning::default(),
            clips,
            position,
            facing: if facing.is_finite() { facing } else { 0.0 },
            speed: 0.0,
            move_dir: Vec3::ZERO,
            state: Sr1State::Idle,
            stamina: 1.0,
            stamina_delay: 0.0,
            exhausted: false,
            grounded: true,
            vertical: 0.0,
            air_time: 0.0,
            fall_speed: 0.0,
            air_peak: position.y,
            jumped: false,
            oneshot: None,
            climb: None,
            swimming: false,
            swim_from118: Vec3::ZERO, // swim118
            was_crouched: false,
            loop_time: 0.0,
            loop_clip: clip::IDLE,
            gait: crate::retail::RetailGait::default(),
            blend_from: 0.0,
            blend_target: 0.0,
            land55: None,
            water55: None,
            sprint_tap55: 0.0,
            drop135: None,
            windup145: None,
            fell166: false, // fall166
            start166: position.y,
            soft166: false,
            peak166: position.y,
        };
        m.apply_clip_speeds();
        m
    }

    /// Set the loop speeds from the clips' root motion (call after filling
    /// `clips`).
    pub fn apply_clip_speeds(&mut self) {
        let c = &self.clips;
        let t = &mut self.tuning;
        t.walk_speed = c.speed_or(clip::WALK, t.walk_speed);
        t.run_speed = c.speed_or(clip::RUN, t.run_speed);
        t.sprint_speed = c.speed_or(clip::SPRINT, t.sprint_speed);
        t.crouch_speed = c.speed_or(clip::CROUCH_WALK, t.crouch_speed);
        t.strafe_speed = c.speed_or(clip::STRAFE[0], t.strafe_speed);
        t.strafe_jog_speed = c.speed_or(clip::STRAFE_JOG[0], t.strafe_jog_speed);
        t.swim_speed = c.speed_or(clip::SWIM, t.swim_speed);
        t.swim_fast_speed = c.speed_or(clip::SWIM_FAST, t.swim_fast_speed);
    }

    /// Teleport (keeps nothing of the previous motion).
    pub fn reset(&mut self, position: Vec3, facing: f32) {
        self.position = position;
        if facing.is_finite() {
            self.facing = facing;
        }
        self.speed = 0.0;
        self.move_dir = Vec3::ZERO;
        self.state = Sr1State::Idle;
        self.oneshot = None;
        self.climb = None;
        self.swimming = false;
        self.grounded = true;
        self.vertical = 0.0;
        self.air_time = 0.0;
        self.gait.reset();
        // move7: a full reset (respawn / teleport) also clears air + stamina state.
        self.jumped = false;
        self.windup145 = None; // play145
        self.fell166 = false; // fall166
        self.soft166 = false;
        self.start166 = position.y;
        self.peak166 = position.y;
        self.fall_speed = 0.0;
        self.air_peak = position.y;
        self.loop_time = 0.0;
        self.stamina = 1.0;
        self.stamina_delay = 0.0;
        self.exhausted = false;
        self.blend_from = 0.0;
        self.blend_target = 0.0;
    }

    /// Climbing or swimming: the controller places the body.
    pub fn owns_body(&self) -> bool {
        self.climb.is_some() || self.swimming
    }

    /// Face `facing` (combat aim) without other changes.
    pub fn set_facing(&mut self, facing: f32) {
        if facing.is_finite() {
            self.facing = facing;
        }
    }

    /// One frame. `position` / `vertical` / `grounded` describe where the
    /// collision capsule ended up after the previous frame.
    pub fn update<P: Probe>(&mut self, input: Sr1Input, position: Vec3, vertical: f32, grounded: bool, probe: &P, dt: f32) -> Sr1Output {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        let mut events = Vec::new();
        if !self.owns_body() && position.is_finite() {
            self.position = position;
        }
        let was_grounded = self.grounded;
        self.vertical = if vertical.is_finite() { vertical } else { 0.0 };
        // motion14: right after a jump the capsule is still within its ground
        // snap distance for a few steps (at 240 fps it moves ~2 cm per step) and
        // reports `grounded`; that reset `jumped` mid-air, skipped the landing and
        // let sprint start in the air (30 vs 240 fps diverged by 1.6 m). Ground
        // only counts again once the jump stops rising (real-time rule).
        let rising_jump = self.jumped && !was_grounded && self.vertical > 0.1;
        self.grounded = (grounded && !rising_jump) || self.owns_body();
        // curb8b: the capsule loses `grounded` for a frame or two on curb
        // edges (step-up / step-down, curb-road seams). Walkable ground within
        // CURB_COYOTE under the feet (not after a jump, not rising) still counts
        // as ground, so the controller does not flicker to Air / Fall, cancel
        // its one-shots or play landings on sidewalks.
        if !self.grounded && !self.jumped && self.vertical <= 0.5 && self.position.is_finite() {
            // Centre plus capsule rim: the feet sag into curb / road slits
            // where the centre ray falls through.
            let r = 0.35;
            // move9 (s9-rev-move): diagonal rim samples too, and ignore surfaces above the feet.
            let d = r * std::f32::consts::FRAC_1_SQRT_2;
            let near = [
                Vec3::ZERO,
                Vec3::X * r,
                -Vec3::X * r,
                Vec3::Z * r,
                -Vec3::Z * r,
                Vec3::new(d, 0.0, d),
                Vec3::new(d, 0.0, -d),
                Vec3::new(-d, 0.0, d),
                Vec3::new(-d, 0.0, -d),
            ]
            .into_iter()
            .any(|o| {
                probe.ground(self.position + o, CURB_COYOTE).is_some_and(|g| {
                    g.normal.y > 0.7 && g.point.y >= self.position.y - CURB_COYOTE && g.point.y <= self.position.y + 0.2
                })
            });
            if near {
                self.grounded = true;
            }
        }
        // climb135 FENCE135: after a fence-over lets go, the capsule brushes the rail top for a few frames (job 14602: 'grounded'
        // 2 frames at the edge, then 'run' 0.35 s in mid-air) -> airborne until 0.6 m below the release height (max 1.5 s, GUESSED).
        if let Some((y0, t)) = self.drop135 {
            let t = t + dt;
            if self.position.y < y0 - 0.6 || t > 1.5 || self.swimming {
                self.drop135 = None;
            } else {
                self.drop135 = Some((y0, t));
                self.grounded = false;
            }
        }
        // fall166: retail fall-state entry (sub_8243A7B0): off the ground, falling faster than 3 m/s, no ground within 2 m below.
        self.soft166 = false;
        if self.owns_body() {
            self.fell166 = false;
            self.peak166 = self.position.y;
        } else if self.grounded {
            if !self.fell166 && !self.jumped {
                self.peak166 = self.position.y;
            }
        } else if !self.fell166 && !self.jumped && self.position.is_finite() {
            self.peak166 = self.peak166.max(self.position.y);
            let falling = self.vertical < -FALL166_SPEED && probe.ground(self.position + Vec3::Y * (FALL166_RAY_UP - 0.3), FALL166_RAY_UP - 0.3 + FALL166_RAY_DOWN).is_none();
            if falling {
                self.fell166 = true;
                // retail sets the start height in the first frame faster than 3 m/s (at its 30 fps ~0.31 m under the edge); a slow
                // frame here would see it later and lower (job 16761: a 12 m lift read 10.56 m) -> where 3 m/s was reached.
                let g = self.tuning.gravity.max(1.0);
                self.start166 = (self.peak166 - FALL166_SPEED * FALL166_SPEED / (2.0 * g)).max(self.position.y).min(self.peak166);
            } else if fallanim166_on() {
                // FALLANIM166: not a fall by the retail rule -> ground states and clips go on (curbs, stairs, slopes, small ledges).
                self.soft166 = true;
                self.grounded = true;
            }
        }
        let mut stick = Vec3::new(input.stick.x, 0.0, input.stick.z);
        if !stick.is_finite() {
            stick = Vec3::ZERO;
        }
        let mag = stick.length().min(1.0);
        let dir = if mag > self.tuning.dead_zone { stick / stick.length() } else { Vec3::ZERO };
        let mut jump_velocity = None;

        // ---- water
        let water = probe.water(self.position);
        if let Some(w) = water {
            let depth = w.surface_y - self.position.y;
            let floor_near = probe.ground(Vec3::new(self.position.x, w.surface_y + 0.5, self.position.z), 0.5 + self.tuning.swim_depth).is_some();
            let enter = depth > self.tuning.swim_depth || depth > 0.3 && !floor_near;
            if !self.swimming && enter && self.climb.is_none() {
                self.swimming = true;
                self.oneshot = None;
                self.fell166 = false; // fall166
                events.push(Event::EnteredWater);
                if fall55_on() {
                    // player55: entry speed for the splash (fall speed + horizontal speed), then forget the air phase.
                    let v = self.fall_speed.max(-self.vertical).max(0.0);
                    self.water55 = Some((v * v + self.speed * self.speed).sqrt());
                    self.air_time = 0.0;
                    self.fall_speed = 0.0;
                    self.jumped = false;
                }
            } else if self.swimming && floor_near {
                self.swimming = false;
                self.grounded = true;
                events.push(Event::ExitedWater);
            }
        } else if self.swimming {
            self.swimming = false;
            events.push(Event::ExitedWater);
        }
        if self.swimming {
            let w = water.map_or(self.position.y, |w| w.surface_y);
            self.swim(dir, input.sprint, w, dt);
            if swim118_on() && !swim118_nowall_qa() {
                self.swim_collide118(probe); // swim118: walls block the swimmer
            }
            return self.output(None, events);
        }

        // ---- climbing
        if self.climb.is_some() {
            if self.climb_step(dt, &mut events) {
                return self.output(None, events);
            }
        }

        // ---- air / landing
        if !self.grounded {
            if self.air_time == 0.0 {
                self.air_peak = self.position.y;
            }
            self.air_time += dt;
            self.air_peak = self.air_peak.max(self.position.y);
            self.fall_speed = self.fall_speed.max(-self.vertical);
        }
        // Landing clip after a jump or a real drop (not after stepping off a
        // curb or running down stairs; drop limit GUESSED).
        let dropped = self.air_peak - self.position.y;
        if self.grounded && !was_grounded && self.air_time > 0.12 && (self.jumped || dropped > self.tuning.land_drop) && (!fallanim166_on() || self.jumped || self.fell166) {
            // curb8b: a velocity spike while wedged on a curb is no fall: a
            // hard landing also needs a real drop.
            let hard = self.fall_speed >= PANIC_FALL_VELOCITY && dropped > CURB_HARD_DROP;
            // player55: the coyote ground test reports `grounded` up to CURB_COYOTE above the floor, so measure the
            // drop to the floor under the feet (QA job 6500: lifts of 3/6/10 m read 2.63/5.62/9.69).
            let dropped = if fall55_on() {
                probe.ground(self.position, CURB_COYOTE + 0.3).map_or(dropped, |g| (self.air_peak - g.point.y).max(dropped))
            } else {
                dropped
            };
            // player55: retail landing pick (sub_82460BF0): panic fall -> land slam, drop >= 2.5 m -> land hard.
            let kind = if !fall55_on() {
                0
            } else if self.state == Sr1State::Fall && self.clips.has(clip::LAND_SLAM) {
                2
            } else if dropped >= HARD_LAND_DROP55 && self.clips.has(clip::LAND_HARD) {
                1
            } else {
                0
            };
            // fall166: retail drop = fall start height (jump take-off / fall-state entry) - landing floor; damage only after a
            // jump or a real fall state (the landing handler only runs in air states 12 / 13).
            // ray from 1 m over the feet: a fast landing sinks the capsule into the street for a frame (job 16761: 20 m lift read 20.91 m).
            let floor166 = probe.ground(self.position + Vec3::Y * 0.7, 0.7 + CURB_COYOTE + 0.3).map_or(self.position.y, |g| g.point.y);
            let drop166 = if self.fell166 || self.jumped { (self.start166 - floor166).max(0.0) } else { 0.0 };
            let kind = if fall166_on() && fall55_on() && kind == 1 && drop166 < HARD_LAND_DROP55 { 0 } else if fall166_on() && fall55_on() && kind == 0 && drop166 >= HARD_LAND_DROP55 && self.clips.has(clip::LAND_HARD) { 1 } else { kind };
            if fall55_on() {
                self.land55 = Some(Land55 { drop: if fall166_on() { drop166 } else { dropped }, speed: self.fall_speed, kind, old: dropped });
            }
            events.push(Event::Landed { hard: if fall55_on() { kind > 0 } else { hard } });
            if kind > 0 {
                // player55: `land hard` / `land slam` are Blocking + Controller Block anims (anim_actions.xtbl).
                self.speed = 0.0;
                self.start_oneshot(if kind == 2 { clip::LAND_SLAM } else { clip::LAND_HARD }, Sr1State::HardLand, false, false);
            } else if hard && !fall55_on() {
                self.speed = 0.0;
                self.start_oneshot(clip::LAND_STAND, Sr1State::HardLand, false, false);
            } else if dir != Vec3::ZERO && self.speed > self.tuning.run_jump_speed {
                self.start_oneshot(clip::LAND_RUN, Sr1State::Land, false, true);
            } else {
                self.speed = self.speed.min(self.tuning.walk_speed);
                self.start_oneshot(clip::LAND_STAND, Sr1State::Land, false, true);
            }
            self.air_time = 0.0;
            self.fall_speed = 0.0;
            self.jumped = false;
        }
        if self.grounded {
            self.air_time = 0.0;
            self.fall_speed = 0.0;
            self.jumped = false;
            self.fell166 = false; // fall166
        }

        // ---- stamina (only sprinting on the ground drains it)
        // feedback55: SPRINT55 tap grace (see SPRINT_TAP_GRACE55).
        let sprint_in = if !sprint55_on() {
            input.sprint
        } else if input.sprint {
            self.sprint_tap55 = SPRINT_TAP_GRACE55;
            true
        } else if self.sprint_tap55 > 0.0 && self.state == Sr1State::Sprint {
            self.sprint_tap55 -= dt;
            true
        } else {
            self.sprint_tap55 = 0.0;
            false
        };
        let sprint_wanted = sprint_in && mag >= self.tuning.run_threshold && !input.crouch && input.aim.is_none();
        let sprinting = sprint_wanted && !self.exhausted && self.grounded && self.oneshot.is_none() || self.state == Sr1State::Sprint && sprint_wanted && !self.exhausted;
        self.update_stamina(sprinting && self.grounded, dt, &mut events);
        // move7: retail gait (stick smoothing, walk/run/sprint, run stop / run 180 triggers).
        let gait_stick = if input.crouch || input.aim.is_some() || mag <= self.tuning.dead_zone { Vec3::ZERO } else { stick };
        let prev_gait = self.gait.gait;
        let gf = self.gait.update(gait_stick, sprinting, dt);

        // ---- jump / climb (from the ground, not during a blocking one-shot)
        let blocking = self.oneshot.as_ref().is_some_and(|o| {
            let at = if jump145_on() && self.state == Sr1State::Land { JUMP145_TRIGGER.min(o.duration) } else { o.duration * self.tuning.interrupt_at }; // play145
            !o.interruptible || o.t < at
        });
        if input.jump && self.grounded && !blocking && !self.jumped && !self.soft166 {
            let fwd = if dir != Vec3::ZERO { dir } else { forward(self.facing) };
            if let Some(l) = probe.ledge(self.position, fwd, &crate::player_move::Tuning {
                climb_min: self.tuning.climb_min,
                climb_high_max: self.tuning.climb_max,
                climb_low_max: self.tuning.climb_low_max,
                climb_med_max: self.tuning.climb_med_max,
                ..Default::default()
            }) {
                if self.begin_climb(l.lower, l.landing, l.normal) {
                    // climb135 FENCE135: a fence-over lets go of the edge when the climb clip's root motion is done
                    if l.fence.is_some() && fence135_on() && let Some(p) = self.climb.as_mut() {
                        let c = clip::CLIMB[p.band];
                        p.fence135 = Some(self.clips.get(c).map_or(self.clips.duration(c), root_done135) * fence135_cut());
                    }
                    CLIMB135.store(true, std::sync::atomic::Ordering::Relaxed); // climb135
                    return self.output(None, events);
                }
            }
            let running = self.speed > self.tuning.run_jump_speed;
            let c = if running { clip::JUMP_RUN } else { clip::JUMP_STAND };
            self.start_oneshot(c, Sr1State::Takeoff, false, false);
            if jump145_on() {
                self.windup145 = Some(JUMP145_TRIGGER); // play145: leaves the ground at the clip's take-off trigger
            } else {
                jump_velocity = Some(self.tuning.jump_speed);
                self.grounded = false;
                self.jumped = true;
                self.fell166 = true; // fall166: retail start height = take-off (sub_823F6990)
                self.start166 = self.position.y;
                self.air_time = 0.0;
            }
            if self.move_dir == Vec3::ZERO {
                self.move_dir = forward(self.facing);
            }
            self.stamina = (self.stamina - SPRINT_JUMP_PENALTY).max(0.0);
            events.push(Event::JumpStarted);
        }

        // play145 JUMP145: take-off at the start clip's trigger
        if let Some(t) = self.windup145 {
            let t = t - dt;
            if self.state != Sr1State::Takeoff {
                self.windup145 = None; // swimming / a ledge / something else took over
            } else if t > 1e-4 {
                self.windup145 = Some(t);
            } else {
                self.windup145 = None;
                jump_velocity = Some(self.tuning.jump_speed);
                self.grounded = false;
                self.jumped = true;
                self.fell166 = true; // fall166: retail start height = take-off (sub_823F6990)
                self.start166 = self.position.y;
                self.air_time = 0.0;
            }
        }

        // ---- one-shots (stops, run 180, landings, take-off)
        // s7-movefeel: stop/skid/turn distances and durations come from the
        // measured root tracks.  The trigger thresholds and interrupt point
        // remain GUESSED controller policy; no retail threshold was found.
        if let Some(o) = self.oneshot.as_mut() {
            o.t += dt;
            let done = o.t >= o.duration;
            let cut_at = match self.state { // play145: retail landing: next jump from 0.1 s, walking from 50 %
                Sr1State::Land if jump145_on() => if input.jump { JUMP145_TRIGGER.min(o.duration) } else { o.duration * 0.5 },
                _ => o.duration * self.tuning.interrupt_at,
            };
            let can_cut = o.interruptible && o.t >= cut_at;
            let cut = can_cut && match self.state {
                Sr1State::WalkStop | Sr1State::RunStop => dir != Vec3::ZERO,
                Sr1State::Land | Sr1State::CrouchTransition | Sr1State::TurnInPlace => dir != Vec3::ZERO || input.jump,
                _ => false,
            };
            if self.oneshot.as_ref().is_some_and(|o| o.root) {
                self.apply_root(dt);
            }
            if done || cut {
                let finished = self.oneshot.take();
                if let Some(f) = finished {
                    if f.short == clip::RUN_180 {
                        // The clip turns exactly 180 degrees.
                        self.facing = wrap(f.facing0 + PI);
                        self.move_dir = forward(self.facing);
                        events.push(Event::SkidEnded);
                    }
                    if f.short == clip::RUN_STOP {
                        events.push(Event::SkidEnded);
                    }
                }
                if !self.grounded {
                    self.state = Sr1State::Air;
                } else {
                    self.state = Sr1State::Idle;
                }
            } else {
                if !self.grounded && !self.oneshot.as_ref().is_some_and(|o| o.short == clip::JUMP_RUN || o.short == clip::JUMP_STAND) {
                    self.oneshot = None;
                    self.state = Sr1State::Air;
                } else {
                    // Take-off: keep the run-up speed; air steering below.
                    if self.state == Sr1State::Takeoff {
                        self.air_steer(dir, mag, sprinting, dt);
                    }
                    return self.output(jump_velocity, events);
                }
            }
        }

        // ---- airborne
        if !self.grounded {
            self.air_steer(dir, mag, sprinting, dt);
            let falling_long = self.air_time > 0.25 || self.jumped || fallanim166_on() && self.fell166; // fall166: retail plays the fall clip at fall-state entry
            // curb8b: Fall (panic) only after a real drop, not a vy spike on a curb.
            if self.fall_speed >= PANIC_FALL_VELOCITY && self.air_peak - self.position.y > CURB_HARD_DROP || self.state == Sr1State::Fall {
                if self.state != Sr1State::Fall {
                    self.loop_time = 0.0;
                }
                self.state = Sr1State::Fall;
            } else if falling_long {
                self.state = Sr1State::Air;
            }
            return self.output(jump_velocity, events);
        }

        // ---- on the ground
        if input.crouch != self.was_crouched {
            self.was_crouched = input.crouch;
            if self.speed < 0.5 && dir == Vec3::ZERO {
                let c = if input.crouch { clip::STAND_TO_CROUCH } else { clip::CROUCH_TO_STAND };
                if self.clips.has(c) {
                    self.start_oneshot(c, Sr1State::CrouchTransition, false, true);
                    return self.output(jump_velocity, events);
                }
            }
        }
        if let Some(aim) = input.aim {
            self.strafe(dir, mag, aim, dt);
            return self.output(jump_velocity, events);
        }
        let wanted = if dir != Vec3::ZERO { heading(dir) } else { self.facing };
        let delta = wrap(wanted - self.facing);

        // Reversal at speed: the run 180 (move7: retail = sprint only, stick
        // turned > 60 degrees in one frame, 0.75 s cooldown).
        let reversal = if self.tuning.retail_gait {
            gf.run_180 && self.speed >= self.tuning.skid_speed
        } else {
            self.speed >= self.tuning.skid_speed && delta.abs() > self.tuning.skid_angle
        };
        if dir != Vec3::ZERO && reversal && !input.crouch && self.clips.has(clip::RUN_180) {
            self.start_oneshot(clip::RUN_180, Sr1State::Run180, true, false);
            events.push(Event::SkidStarted);
            return self.output(jump_velocity, events);
        }
        // Released at speed: run stop / walk stop.
        if dir == Vec3::ZERO && self.speed > 0.5 && !input.crouch && self.state != Sr1State::Pant {
            // move7: retail plays the run stop only when leaving SPRINT; a
            // released run just blends out (speed cross-fade below).
            let skid = if self.tuning.retail_gait { gf.run_stop } else { self.speed >= self.tuning.skid_speed };
            if skid && self.clips.has(clip::RUN_STOP) {
                self.start_oneshot(clip::RUN_STOP, Sr1State::RunStop, true, true);
                events.push(Event::SkidStarted);
                return self.output(jump_velocity, events);
            }
            // move7: walk stop only on the release frame out of walk (GUESSED:
            // the traced loco update does not play action 332 itself).
            let walk_stop = !self.tuning.retail_gait || prev_gait == crate::retail::Gait::Walk;
            if walk_stop && self.clips.has(clip::WALK_STOP) {
                self.start_oneshot(clip::WALK_STOP, Sr1State::WalkStop, true, true);
                return self.output(jump_velocity, events);
            }
        }

        // Turn toward the stick, faster when slow.
        if dir != Vec3::ZERO {
            let rate = if self.speed > self.tuning.run_speed + 0.5 {
                self.tuning.turn_sprint
            } else if self.speed > self.tuning.walk_speed + 0.5 {
                self.tuning.turn_run
            } else {
                self.tuning.turn_slow
            };
            self.facing = wrap(self.facing + delta.clamp(-rate * dt, rate * dt));
        }
        // Loop speed for the gait the stick asks for.
        let target = if dir == Vec3::ZERO {
            0.0
        } else if input.crouch {
            self.tuning.crouch_speed
        } else if sprinting {
            self.tuning.sprint_speed
        } else if mag >= self.tuning.run_threshold {
            self.tuning.run_speed
        } else {
            self.tuning.walk_speed
        };
        let target = if self.tuning.retail_gait && dir != Vec3::ZERO && !input.crouch {
            match gf.gait {
                crate::retail::Gait::Stand => 0.0,
                crate::retail::Gait::Walk => self.tuning.walk_speed,
                crate::retail::Gait::Run => self.tuning.run_speed,
                crate::retail::Gait::Sprint => self.tuning.sprint_speed,
            }
        } else {
            target
        };
        // move7: retail crouch: from a stop, turn in place first while the stick
        // is more than 22.5 degrees off the facing (sub_82469780).
        let target = if self.tuning.retail_gait && input.crouch && self.speed < 0.15 && delta.abs() > crate::retail::CROUCH_START_MAX_ANGLE {
            0.0
        } else {
            target
        };
        if self.tuning.retail_gait {
            // move7: clip cross-fade -> linear speed blend over gait_blend.
            if (target - self.blend_target).abs() > 1e-4 {
                self.blend_target = target;
                self.blend_from = self.speed;
            }
            let rate = (target - self.blend_from).abs().max(0.5) / self.tuning.gait_blend.max(0.01);
            self.speed = approach(self.speed, target, rate * dt);
        } else {
            let rate = if target > self.speed {
                if self.speed >= self.tuning.run_speed - 0.01 { self.tuning.sprint_accel } else { self.tuning.accel }
            } else {
                self.tuning.decel
            };
            self.speed = approach(self.speed, target, rate * dt);
        }
        self.move_dir = forward(self.facing);
        self.state = if input.crouch {
            if self.speed > 0.15 { Sr1State::CrouchWalk } else { Sr1State::Crouch }
        } else if self.speed < 0.15 {
            if self.exhausted { Sr1State::Pant } else { Sr1State::Idle }
        } else if self.speed > (self.tuning.run_speed + self.tuning.sprint_speed) * 0.5 || sprinting && self.speed > self.tuning.run_speed + 0.3 {
            Sr1State::Sprint
        } else if self.speed > (self.tuning.walk_speed + self.tuning.run_speed) * 0.5 {
            Sr1State::Run
        } else {
            Sr1State::Walk
        };
        self.output(jump_velocity, events)
    }

    fn update_stamina(&mut self, sprinting: bool, dt: f32, events: &mut Vec<Event>) {
        if sprinting {
            self.stamina = (self.stamina - dt / SPRINT_USE_TIME).max(0.0);
            self.stamina_delay = SPRINT_RECHARGE_DELAY;
            if self.stamina <= 0.0 && !self.exhausted {
                self.exhausted = true;
                events.push(Event::StaminaEmpty);
            }
        } else {
            self.stamina_delay = (self.stamina_delay - dt).max(0.0);
            if self.stamina_delay <= 0.0 {
                self.stamina = (self.stamina + dt / SPRINT_RECHARGE_TIME).min(1.0);
            }
            if self.exhausted && self.stamina >= SPRINT_PANT_PERCENT {
                self.exhausted = false;
            }
        }
    }

    fn start_oneshot(&mut self, short: &'static str, state: Sr1State, root: bool, interruptible: bool) {
        let duration = self.clips.duration(short);
        self.oneshot = Some(OneShot { short, t: 0.0, duration, root, facing0: self.facing, applied: Vec3::ZERO, applied_yaw: 0.0, interruptible });
        self.state = state;
    }

    /// Move / turn by the one-shot's root motion since the last frame.
    fn apply_root(&mut self, dt: f32) {
        let Some(o) = self.oneshot.as_mut() else { return };
        let Some(track) = self.clips.tracks.get(&format!("{}_{}", self.clips.set, o.short)) else { return };
        let (p, yaw) = track.sample(o.t);
        let dp = p - o.applied;
        let dyaw = yaw - o.applied_yaw;
        o.applied = p;
        o.applied_yaw = yaw;
        // Root translation is in the clip-start frame.
        let f0 = forward(o.facing0);
        let r0 = right(f0);
        let world = f0 * dp.z + r0 * dp.x;
        // Rig yaw > 0 turns right = engine facing decreases.
        self.facing = wrap(self.facing - dyaw);
        if dt > 1e-5 {
            let v = world / dt;
            self.speed = v.length();
            self.move_dir = if self.speed > 1e-4 { v / self.speed } else { self.move_dir };
        }
    }

    fn air_steer(&mut self, dir: Vec3, mag: f32, sprinting: bool, dt: f32) {
        let _ = sprinting;
        if dir == Vec3::ZERO || mag <= 0.0 {
            return;
        }
        let cur = heading(if self.move_dir == Vec3::ZERO { forward(self.facing) } else { self.move_dir });
        let d = wrap(heading(dir) - cur);
        let h = wrap(cur + d.clamp(-self.tuning.air_turn * dt, self.tuning.air_turn * dt));
        self.move_dir = forward(h);
        self.facing = wrap(self.facing + wrap(h - self.facing).clamp(-self.tuning.air_turn * dt, self.tuning.air_turn * dt));
        // Standing jumps can drift forward a little.
        let cap = self.tuning.walk_speed.max(self.speed);
        self.speed = approach(self.speed, cap, self.tuning.air_accel * dt);
    }

    fn strafe(&mut self, dir: Vec3, mag: f32, aim: f32, dt: f32) {
        let d = wrap(aim - self.facing);
        self.facing = wrap(self.facing + d.clamp(-self.tuning.turn_aim * dt, self.tuning.turn_aim * dt));
        let target = if dir == Vec3::ZERO {
            0.0
        } else if mag >= self.tuning.run_threshold && self.clips.has(clip::STRAFE_JOG[0]) {
            self.tuning.strafe_jog_speed
        } else {
            self.tuning.strafe_speed
        };
        // Velocity, not speed, approaches the target: strafing changes
        // direction without a turn.
        let v = self.move_dir * self.speed;
        let want = dir * target;
        let rate = if target > 0.0 { self.tuning.accel } else { self.tuning.decel };
        let dv = want - v;
        let step = rate * dt;
        let nv = if dv.length() <= step { want } else { v + dv.normalize() * step };
        self.speed = nv.length();
        self.move_dir = if self.speed > 1e-4 { nv / self.speed } else { Vec3::ZERO };
        self.state = if self.speed > 0.15 { Sr1State::Strafe } else { Sr1State::Idle };
    }

    fn swim(&mut self, dir: Vec3, sprint: bool, surface: f32, dt: f32) {
        let target = if dir == Vec3::ZERO { 0.0 } else if sprint { self.tuning.swim_fast_speed } else { self.tuning.swim_speed };
        if dir != Vec3::ZERO {
            let d = wrap(heading(dir) - self.facing);
            self.facing = wrap(self.facing + d.clamp(-self.tuning.swim_turn * dt, self.tuning.swim_turn * dt));
        }
        self.speed = approach(self.speed, target, 3.0 * dt);
        self.move_dir = forward(self.facing);
        self.swim_from118 = self.position; // swim118
        self.position += self.move_dir * self.speed * dt;
        self.state = if self.speed > 0.2 { Sr1State::Swim } else { Sr1State::Tread };
        // qa35: per-clip float (root height vs the surface), from the measured clip pelvis heights.
        let float = if !swim35_on() {
            self.tuning.swim_float
        } else if let Some(f) = swim35_float() {
            f
        } else if self.state == Sr1State::Tread {
            0.0
        } else if self.speed > (self.tuning.swim_speed + self.tuning.swim_fast_speed) * 0.5 {
            -0.09 // bs_swim_crawl pelvis -0.21 m: back at the surface
        } else {
            -0.21 // bs_swim_breast pelvis -0.33 m: back at the surface
        };
        let y = surface - float;
        self.position.y += (y - self.position.y) * (1.0 - (-6.0 * dt).exp());
        self.vertical = 0.0;
    }

    /// swim118: the swim step (swim_from118 -> position, horizontal) against the collision: three rays (0.25 m under the
    /// root, 0.1 m and 0.45 m over it = waterline band; the root floats at the surface) per sweep, slide along the wall, then
    /// push out of walls closer than the body radius (8 directions). Radius 0.35 m = the capsule rim used elsewhere (GUESSED).
    fn swim_collide118<P: Probe>(&mut self, probe: &P) {
        const R: f32 = 0.35;
        const SKIN: f32 = 0.02;
        let from = self.swim_from118;
        let y = self.position.y;
        let sweep = |start: Vec3, step: Vec3| -> (Vec3, Option<Vec3>) {
            let len = step.length();
            if !len.is_finite() || len < 1e-5 {
                return (Vec3::ZERO, None);
            }
            let base = start - Vec3::Y * 0.6;
            match probe.cast_capsule(base, base + step, R, 1.4) {
                Some(h) if h.distance < len + R => {
                    let n = Vec3::new(h.normal.x, 0.0, h.normal.z).normalize_or_zero();
                    let ok = (h.distance - R - SKIN).max(0.0).min(len);
                    (step / len * ok, (n != Vec3::ZERO).then_some(n))
                }
                _ => (step, None),
            }
        };
        if !from.is_finite() {
            return;
        }
        let want = Vec3::new(self.position.x - from.x, 0.0, self.position.z - from.z);
        let (moved, hit) = sweep(from, want);
        let mut p = from + moved;
        if let Some(n) = hit {
            let rest = want - moved;
            let slide = rest - n * rest.dot(n);
            let (m2, _) = sweep(p, slide);
            p += m2;
        }
        // push out of walls the body overlaps (rays from the centre outwards).
        for i in 0..8 {
            let a = i as f32 * std::f32::consts::FRAC_PI_4;
            let d = Vec3::new(a.cos(), 0.0, a.sin());
            let base = Vec3::new(p.x, y, p.z) - Vec3::Y * 0.6;
            if let Some(h) = probe.cast_capsule(base, base + d * 0.001, R, 1.4) {
                if h.distance < R {
                    p -= d * (R - h.distance);
                }
            }
        }
        // swim118: no swimming in under a low overhang (job 11802: under the bridge abutment at 608 -251 the canal wall has no
        // collider at the waterline, only the sloped underside 1.6 m over the root; the swimmer went in under the land there).
        // Ceiling < 2.0 m over the root (head + arms ~0.5 m out of the water) = blocked; GUESSED. Try each axis alone first.
        let low = |q: Vec3| -> bool {
            let b = Vec3::new(q.x, y, q.z);
            probe.cast_capsule(b, b + Vec3::Y * 1.7, 0.3, 0.6).is_some_and(|h| h.distance < 1.7)
        };
        if low(p) && !low(from) {
            let px = Vec3::new(p.x, y, from.z);
            let pz = Vec3::new(from.x, y, p.z);
            p = if !low(px) { px } else if !low(pz) { pz } else { Vec3::new(from.x, y, from.z) };
        }
        self.position = Vec3::new(p.x, y, p.z);
    }

    /// swim118: put the body somewhere else while the controller owns it (player.rs under-the-map recovery).
    pub fn place118(&mut self, p: Vec3) {
        if p.is_finite() {
            self.position = p;
            self.swim_from118 = p;
        }
    }

    /// Start climbing onto a ledge whose top is at `landing`.
    fn begin_climb(&mut self, lower: Vec3, landing: Vec3, normal: Vec3) -> bool {
        let height = landing.y - self.position.y;
        if !(self.tuning.climb_min..=self.tuning.climb_max).contains(&height) {
            return false;
        }
        let band = if height <= self.tuning.climb_low_max { 0 } else if height <= self.tuning.climb_med_max { 1 } else { 2 };
        let (g, c) = (clip::GRIP[band], clip::CLIMB[band]);
        let facing = heading(Vec3::new(normal.x, 0.0, normal.z).normalize_or(forward(self.facing)));
        // Total root motion of both clips (forward, up), to scale onto the ledge.
        let tot = |s: &str| self.clips.get(s).map(|t| t.total().0).unwrap_or(Vec3::ZERO);
        let (tg, tc) = (tot(g), tot(c));
        let clip_up = (tg.y + tc.y).max(0.3);
        let clip_fwd = (tg.z + tc.z).max(0.2);
        let start = Vec3::new(lower.x, self.position.y, lower.z);
        let flat = Vec3::new(landing.x - start.x, 0.0, landing.z - start.z);
        let want_fwd = flat.dot(forward(facing)).max(0.2);
        self.position = start;
        self.facing = facing;
        self.speed = 0.0;
        self.climb = Some(ClimbPlan {
            start,
            facing,
            band,
            scale_fwd: (want_fwd / clip_fwd).clamp(0.3, 3.0),
            scale_up: (height / clip_up).clamp(0.4, 2.5),
            grip_done: false,
            fence135: None,
        });
        self.oneshot = Some(OneShot { short: g, t: 0.0, duration: self.clips.duration(g), root: false, facing0: facing, applied: Vec3::ZERO, applied_yaw: 0.0, interruptible: false });
        self.state = Sr1State::Grip;
        true
    }

    /// Returns true while the climb continues (the caller stops there).
    fn climb_step(&mut self, dt: f32, events: &mut Vec<Event>) -> bool {
        let Some(mut plan) = self.climb else { return false };
        let Some(o) = self.oneshot.as_mut() else {
            self.climb = None;
            return false;
        };
        o.t += dt;
        let (g, c) = (clip::GRIP[plan.band], clip::CLIMB[plan.band]);
        let grip_total = self.clips.get(g).map(|t| t.total().0).unwrap_or(Vec3::ZERO);
        let (p, _) = self.clips.get(o.short).map(|t| t.sample(o.t)).unwrap_or((Vec3::ZERO, 0.0));
        let local = if plan.grip_done { grip_total + p } else { p };
        let f = forward(plan.facing);
        let r = right(f);
        self.position = plan.start + f * (local.z * plan.scale_fwd) + r * local.x + Vec3::Y * (local.y * plan.scale_up);
        self.facing = plan.facing;
        self.speed = 0.0;
        // climb135 FENCE135: over the edge -> let go and fall onto the far side (air clip), no kneel / stand-up in mid-air
        if plan.grip_done && let Some(cut) = plan.fence135 && o.t >= cut {
            self.oneshot = None;
            self.climb = None;
            CLIMB135.store(false, std::sync::atomic::Ordering::Relaxed);
            self.grounded = false;
            self.jumped = false;
            self.air_time = 0.26; /* climb135: > 0.25 s = straight into the air clip (job 14600: 0.27 s of 'walk' in mid-air) */
            self.drop135 = Some((self.position.y, 0.0));
            self.fell166 = true; // fall166: climb let-go = retail (6,12) with start height here (sub_824623C8)
            self.start166 = self.position.y;
            self.air_peak = self.position.y;
            self.fall_speed = 0.0;
            self.move_dir = f;
            self.speed = FENCE135_PUSH;
            self.loop_time = 0.0;
            self.state = Sr1State::Air;
            events.push(Event::Climbed(match plan.band {
                0 => crate::player_move::ClimbBand::Low,
                1 => crate::player_move::ClimbBand::Medium,
                _ => crate::player_move::ClimbBand::High,
            }));
            return false;
        }
        if o.t >= o.duration {
            if !plan.grip_done {
                plan.grip_done = true;
                self.climb = Some(plan);
                self.oneshot = Some(OneShot { short: c, t: 0.0, duration: self.clips.duration(c), root: false, facing0: plan.facing, applied: Vec3::ZERO, applied_yaw: 0.0, interruptible: false });
                self.state = Sr1State::Climb;
            } else {
                self.oneshot = None;
                self.climb = None;
                CLIMB135.store(false, std::sync::atomic::Ordering::Relaxed); // climb135
                self.state = Sr1State::Idle;
                self.grounded = true;
                events.push(Event::Climbed(match plan.band {
                    0 => crate::player_move::ClimbBand::Low,
                    1 => crate::player_move::ClimbBand::Medium,
                    _ => crate::player_move::ClimbBand::High,
                }));
                return false;
            }
        }
        true
    }

    fn output(&mut self, jump_velocity: Option<f32>, events: Vec<Event>) -> Sr1Output {
        CLIMB135.store(self.climb.is_some(), std::sync::atomic::Ordering::Relaxed); // climb135: camera knows the climb
        let animation = self.animation();
        Sr1Output {
            state: self.state,
            velocity: if self.owns_body() { Vec3::ZERO } else { self.move_dir * self.speed },
            jump_velocity,
            owns_body: self.owns_body(),
            position: self.position,
            facing: self.facing,
            speed: self.speed,
            stamina: self.stamina,
            exhausted: self.exhausted,
            animation,
            events,
            land55: self.land55.take(),
            water55: self.water55.take(),
        }
    }

    /// The clip for the current state.
    fn animation(&mut self) -> Animation {
        if let Some(o) = &self.oneshot {
            return Animation { name: self.clips.name(o.short), time: o.t.min(o.duration), duration: o.duration, looping: false, blend: 1.0 };
        }
        let short = match self.state {
            Sr1State::Walk => clip::WALK,
            Sr1State::Run => clip::RUN,
            Sr1State::Sprint => clip::SPRINT,
            Sr1State::Crouch => clip::CROUCH,
            Sr1State::CrouchWalk => clip::CROUCH_WALK,
            Sr1State::Strafe => {
                let jog = self.speed > (self.tuning.strafe_speed + self.tuning.strafe_jog_speed) * 0.5;
                let f = forward(self.facing);
                let (a, b) = (self.move_dir.dot(f), self.move_dir.dot(right(f)));
                let i = if a.abs() >= b.abs() { if a >= 0.0 { 0 } else { 1 } } else if b >= 0.0 { 3 } else { 2 };
                if jog { clip::STRAFE_JOG[i] } else { clip::STRAFE[i] }
            }
            Sr1State::Air => if self.jumped && self.speed > self.tuning.run_jump_speed { clip::AIR_RUN } else { clip::AIR_STAND },
            Sr1State::Fall => if fall55_on() && self.clips.has(clip::FALL_PAN) { clip::FALL_PAN } else { clip::FALL }, // player55: PML1 `panic fall`
            Sr1State::Tread => clip::TREAD,
            Sr1State::Swim => if self.speed > (self.tuning.swim_speed + self.tuning.swim_fast_speed) * 0.5 { clip::SWIM_FAST } else { clip::SWIM },
            Sr1State::Pant if self.clips.has(clip::PANT) => clip::PANT,
            _ => clip::IDLE,
        };
        if short != self.loop_clip {
            self.loop_clip = short;
            self.loop_time = 0.0;
        }
        let duration = self.clips.duration(short);
        Animation { name: self.clips.name(short), time: self.loop_time, duration, looping: true, blend: 1.0 }
    }
}

/// Unit forward vector of an engine facing.
pub fn forward(facing: f32) -> Vec3 {
    Vec3::new(-facing.sin(), 0.0, -facing.cos())
}

/// Engine right of a forward vector.
pub fn right(fwd: Vec3) -> Vec3 {
    Vec3::new(-fwd.z, 0.0, fwd.x)
}

/// Engine facing of a direction.
pub fn heading(dir: Vec3) -> f32 {
    (-dir.x).atan2(-dir.z)
}

pub fn wrap(a: f32) -> f32 {
    (a + PI).rem_euclid(TAU) - PI
}

fn approach(a: f32, b: f32, step: f32) -> f32 {
    if (b - a).abs() <= step { b } else { a + step.copysign(b - a) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player_move::{CapsuleHit, GroundHit, Ledge, Tuning, WaterInfo};

    /// Flat ground at y = 0; optional ledge `height` m high 1 m ahead of x/z.
    struct Flat {
        ledge: Option<f32>,
        water: Option<f32>,
    }
    impl Probe for Flat {
        fn ground(&self, at: Vec3, distance: f32) -> Option<GroundHit> {
            (at.y - distance <= 0.0 && self.water.is_none()).then_some(GroundHit { point: Vec3::new(at.x, 0.0, at.z), normal: Vec3::Y })
        }
        fn cast_capsule(&self, _: Vec3, _: Vec3, _: f32, _: f32) -> Option<CapsuleHit> {
            None
        }
        fn water(&self, _: Vec3) -> Option<WaterInfo> {
            self.water.map(|surface_y| WaterInfo { surface_y, bottom_y: None })
        }
        fn ledge(&self, feet: Vec3, fwd: Vec3, _: &Tuning) -> Option<Ledge> {
            let h = self.ledge?;
            let f = Vec3::new(fwd.x, 0.0, fwd.z).normalize();
            Some(Ledge {
                lower: feet + f * 0.6,
                upper: feet + f * 0.9 + Vec3::Y * h,
                normal: f,
                band: crate::player_move::ClimbBand::Low,
                landing: feet + f * 1.3 + Vec3::Y * h,
                fence: None,
            })
        }
    }

    /// The gml1 numbers measured from the packfiles (root motion keys).
    fn lib() -> ClipLib {
        let mut l = ClipLib::new("gml1");
        let mut put = |s: &str, t: MotionTrack| {
            l.tracks.insert(format!("gml1_{s}"), t);
        };
        put(clip::IDLE, MotionTrack { duration: 5.467, keys: vec![] });
        put(clip::WALK, MotionTrack::linear(1.2, 1.106));
        put(clip::RUN, MotionTrack::linear(0.667, 4.5));
        put(clip::SPRINT, MotionTrack::linear(0.533, 10.59));
        put(clip::CROUCH_WALK, MotionTrack::linear(1.3, 1.435));
        put(clip::RUN_STOP, MotionTrack {
            duration: 0.733,
            keys: vec![(0.0, Vec3::ZERO, 0.0), (0.133, Vec3::new(0.015, 0.0, 0.367), 0.0), (0.4, Vec3::new(0.042, 0.0, 1.01), 0.0), (0.733, Vec3::new(0.042, 0.0, 1.01), 0.0)],
        });
        put(clip::RUN_180, MotionTrack {
            duration: 0.633,
            keys: vec![
                (0.0, Vec3::ZERO, 0.0),
                (0.167, Vec3::new(-0.112, 0.0, 0.968), 0.0),
                (0.333, Vec3::new(-0.112, 0.0, 0.968), PI),
                (0.633, Vec3::new(0.173, 0.0, 0.266), PI),
            ],
        });
        put(clip::WALK_STOP, MotionTrack { duration: 0.667, keys: vec![(0.0, Vec3::ZERO, 0.0), (0.267, Vec3::new(0.0, 0.0, 0.106), 0.0), (0.667, Vec3::new(0.0, 0.0, 0.106), 0.0)] });
        put(clip::JUMP_RUN, MotionTrack::linear(0.2, 4.6));
        put(clip::JUMP_STAND, MotionTrack { duration: 0.233, keys: vec![] });
        put(clip::LAND_STAND, MotionTrack { duration: 0.433, keys: vec![] });
        put(clip::LAND_RUN, MotionTrack::linear(0.3, 4.5));
        put(clip::GRIP[1], MotionTrack { duration: 0.267, keys: vec![(0.0, Vec3::ZERO, 0.0), (0.267, Vec3::new(-0.086, 0.14, 0.344), 0.0)] });
        put(clip::CLIMB[1], MotionTrack { duration: 1.733, keys: vec![(0.0, Vec3::ZERO, 0.0), (0.933, Vec3::new(0.082, 1.641, 0.662), 0.0), (1.733, Vec3::new(0.082, 1.641, 0.662), 0.0)] });
        put(clip::SWIM, MotionTrack::linear(0.933, 2.08));
        put(clip::TREAD, MotionTrack { duration: 2.2, keys: vec![] });
        l
    }

    /// Simulated body on flat ground: integrates the controller's velocity
    /// and a ballistic jump.
    struct Sim {
        m: Sr1Move,
        pos: Vec3,
        vy: f32,
        probe: Flat,
    }
    impl Sim {
        fn new() -> Self {
            Self { m: Sr1Move::new(Vec3::ZERO, 0.0, lib()), pos: Vec3::ZERO, vy: 0.0, probe: Flat { ledge: None, water: None } }
        }
        fn step(&mut self, input: Sr1Input) -> Sr1Output {
            let dt = 1.0 / 60.0;
            let grounded = self.pos.y <= 1e-4 && self.vy <= 0.0;
            let o = self.m.update(input, self.pos, self.vy, grounded, &self.probe, dt);
            if o.owns_body {
                self.pos = o.position;
                self.vy = 0.0;
                return o;
            }
            if let Some(v) = o.jump_velocity {
                self.vy = v;
            }
            self.pos += o.velocity * dt;
            if self.pos.y > 0.0 || self.vy > 0.0 {
                self.vy -= self.m.tuning.gravity * dt;
                self.pos.y += self.vy * dt;
                if self.pos.y <= 0.0 {
                    self.pos.y = 0.0;
                    self.vy = 0.0;
                }
            }
            o
        }
        fn run(&mut self, input: Sr1Input, seconds: f32) -> Sr1Output {
            let mut o = self.step(input);
            for _ in 1..(seconds * 60.0).round() as usize {
                o = self.step(input);
            }
            o
        }
    }

    fn stick(x: f32, z: f32) -> Sr1Input {
        Sr1Input { stick: Vec3::new(x, 0.0, z), ..Default::default() }
    }

    /// curb8b: the capsule flickers to ungrounded on a curb (feet within
    /// CURB_COYOTE of walkable ground): stay on the ground, no Air / Fall /
    /// landing; a real drop still goes airborne.
    #[test]
    fn curb_grounded_flicker_stays_on_ground() {
        let mut m = Sr1Move::new(Vec3::ZERO, 0.0, lib());
        let probe = Flat { ledge: None, water: None };
        let dt = 1.0 / 60.0;
        let mut pos = Vec3::ZERO;
        for i in 0..120 {
            // Every third frame ungrounded with a big downward speed spike.
            let flicker = i % 3 == 0;
            let o = m.update(stick(0.0, 1.0), pos + Vec3::Y * if flicker { 0.15 } else { 0.0 }, if flicker { -14.0 } else { 0.0 }, !flicker, &probe, dt);
            assert!(!matches!(o.state, Sr1State::Air | Sr1State::Fall | Sr1State::Land | Sr1State::HardLand), "frame {i}: {:?}", o.state);
            pos += Vec3::new(o.velocity.x, 0.0, o.velocity.z) * dt;
        }
        // 3 m above the ground: airborne.
        // fall166: falling faster than the retail 3 m/s (sub_8243A7B0) with no ground within 2 m.
        let mut o = m.update(stick(0.0, 1.0), pos + Vec3::Y * 3.0, -4.0, false, &probe, dt);
        for _ in 0..30 {
            o = m.update(stick(0.0, 1.0), pos + Vec3::Y * 3.0, -4.0, false, &probe, dt);
        }
        assert!(matches!(o.state, Sr1State::Air | Sr1State::Fall), "{:?}", o.state);
    }

    /// fall166 FALLANIM166: off the ground with the floor within 2 m (a small ledge / stairs / a slope), even falling fast:
    /// ground states, no air / landing clip (retail sub_8243A7B0); a 6 m drop at -4 m/s goes into the air clip at once
    /// and lands with the drop counted from the fall-state entry height.
    #[test]
    fn fall166_small_drop_keeps_ground_states() {
        let mut m = Sr1Move::new(Vec3::ZERO, 0.0, lib());
        let probe = Flat { ledge: None, water: None };
        let dt = 1.0 / 60.0;
        let _ = m.update(stick(0.0, 1.0), Vec3::ZERO, 0.0, true, &probe, dt);
        for i in 0..25 {
            let o = m.update(stick(0.0, 1.0), Vec3::new(0.0, 1.5 - i as f32 * 0.06, 0.0), -5.0, false, &probe, dt);
            assert!(!matches!(o.state, Sr1State::Air | Sr1State::Fall | Sr1State::Land | Sr1State::HardLand), "frame {i}: {:?}", o.state);
            assert!(o.land55.is_none());
        }
        let _ = m.update(stick(0.0, 1.0), Vec3::ZERO, 0.0, true, &probe, dt);
        let o = m.update(stick(0.0, 1.0), Vec3::new(0.0, 6.0, 0.0), -4.0, false, &probe, dt);
        assert!(matches!(o.state, Sr1State::Air | Sr1State::Fall), "{:?}", o.state);
        for i in 1..26 {
            // stays above the 0.4 m coyote probe (which would land the player inside the loop)
            let _ = m.update(stick(0.0, 1.0), Vec3::new(0.0, 6.0 - i as f32 * 0.2, 0.0), -8.0, false, &probe, dt);
        }
        let o = m.update(stick(0.0, 1.0), Vec3::ZERO, 0.0, true, &probe, dt);
        let l = o.land55.expect("landed");
        assert!((l.drop - 6.0).abs() < 0.01, "drop {}", l.drop);
    }

    #[test]
    fn loop_speeds_come_from_root_motion() {
        let m = Sr1Move::new(Vec3::ZERO, 0.0, lib());
        assert!((m.tuning.walk_speed - 1.106).abs() < 0.01);
        assert!((m.tuning.run_speed - 4.5).abs() < 0.01);
        assert!((m.tuning.sprint_speed - 10.59).abs() < 0.01);
        assert!((m.tuning.crouch_speed - 1.435).abs() < 0.01);
    }

    #[test]
    fn run_reaches_clip_speed_quickly_and_faces_the_stick() {
        let mut s = Sim::new();
        // Stick to the right (+X): facing -PI/2.
        // move7: retail = walk while the stick^2 ramps (0.29 s), then run
        // (0.2 s cross-fade) -> full run speed after ~0.5 s.
        let o = s.run(stick(1.0, 0.0), 0.2);
        assert_eq!(o.state, Sr1State::Walk);
        let o = s.run(stick(1.0, 0.0), 0.35);
        assert!((o.speed - 4.5).abs() < 0.05, "speed {}", o.speed);
        assert!((wrap(o.facing + PI / 2.0)).abs() < 0.05, "facing {}", o.facing);
        assert_eq!(o.state, Sr1State::Run);
        let o = s.run(stick(0.5, 0.0), 0.5);
        assert_eq!(o.state, Sr1State::Walk);
        assert!((o.speed - 1.106).abs() < 0.05);
    }

    #[test]
    fn releasing_at_run_plays_the_run_stop_with_its_root_motion() {
        // move7: retail plays the run stop only out of sprint.
        let mut s = Sim::new();
        s.run(stick(0.0, -1.0), 1.0);
        let before = s.pos;
        let o = s.step(Sr1Input::default());
        assert_ne!(o.state, Sr1State::RunStop);
        let o = s.run(Sr1Input::default(), 0.5);
        assert_eq!(o.state, Sr1State::Idle);
        let slid = (s.pos - before).length();
        assert!(slid < 0.6, "slid {slid}");
        s.run(Sr1Input { stick: Vec3::new(0.0, 0.0, -1.0), sprint: true, ..Default::default() }, 1.5);
        let before = s.pos;
        let o = s.step(Sr1Input::default());
        assert_eq!(o.state, Sr1State::RunStop);
        assert!(o.animation.name.ends_with("bs_skid"));
        let o = s.run(Sr1Input::default(), 0.8);
        assert_eq!(o.state, Sr1State::Idle);
        let slid = (s.pos - before).length();
        assert!((slid - 1.01).abs() < 0.25, "slid {slid}");
    }

    #[test]
    fn reversing_at_run_plays_the_run_180() {
        // move7: retail = sprint only, after the 0.75 s cooldown.
        let mut s = Sim::new();
        s.run(stick(0.0, -1.0), 1.0);
        let o = s.step(stick(0.0, 1.0));
        assert_ne!(o.state, Sr1State::Run180);
        let mut s = Sim::new();
        let sp = |x: f32, z: f32| Sr1Input { stick: Vec3::new(x, 0.0, z), sprint: true, ..Default::default() };
        s.run(sp(0.0, -1.0), 1.5);
        let o = s.step(sp(0.0, 1.0));
        assert_eq!(o.state, Sr1State::Run180);
        let o = s.run(stick(0.0, 1.0), 0.7);
        assert!(wrap(o.facing - PI).abs() < 0.2, "facing {}", o.facing);
        let o = s.run(stick(0.0, 1.0), 0.5);
        assert_eq!(o.state, Sr1State::Run);
    }

    #[test]
    fn sprint55_tap_keeps_sprint() {
        // feedback55: tapping sprint (button on/off) while running.
        for (on, off) in [(6usize, 6usize), (9, 9), (12, 12), (6, 18)] {
            let mut s = Sim::new();
            let held = Sr1Input { stick: Vec3::new(0.0, 0.0, -1.0), sprint: true, ..Default::default() };
            let free = Sr1Input { sprint: false, ..held };
            s.run(held, 1.0);
            let (mut sprint_frames, mut flips, mut min_speed, mut frames) = (0, 0, f32::MAX, 0);
            let mut last = Sr1State::Sprint;
            for _ in 0..6 {
                for k in 0..on + off {
                    let o = s.step(if k < on { held } else { free });
                    frames += 1;
                    if o.state == Sr1State::Sprint { sprint_frames += 1; }
                    if o.state != last { flips += 1; last = o.state; }
                    min_speed = min_speed.min(o.speed);
                }
            }
            let o = s.run(free, 0.7);
            println!("feedback55 tap on {on} off {off} frames: sprint {sprint_frames}/{frames} state flips {flips} min speed {min_speed:.2} | 0.7 s after release: {:?} {:.2} m/s (SPRINT55 {})",
                o.state, o.speed, sprint55_on());
            if sprint55_on() && on + off <= 24 && off < 24 {
                assert_eq!(flips, 0);
                assert!(min_speed > 10.0);
                assert_eq!(o.state, Sr1State::Run);
            }
        }
    }

    #[test]
    fn sprint_drains_in_ten_seconds_then_pants() {
        let mut s = Sim::new();
        let i = Sr1Input { stick: Vec3::new(0.0, 0.0, -1.0), sprint: true, ..Default::default() };
        let o = s.run(i, 1.0);
        assert_eq!(o.state, Sr1State::Sprint);
        assert!((o.speed - 10.59).abs() < 0.1);
        let o = s.run(i, 9.2);
        assert!(o.exhausted, "stamina {}", o.stamina);
        assert_eq!(o.state, Sr1State::Run);
        let _ = s.run(Sr1Input::default(), 1.0);
        let o = s.run(Sr1Input::default(), 0.5);
        assert_eq!(o.state, Sr1State::Pant);
    }

    #[test]
    fn running_jump_keeps_momentum_and_lands() {
        let mut s = Sim::new();
        s.run(stick(0.0, -1.0), 1.0);
        let o = s.step(Sr1Input { stick: Vec3::new(0.0, 0.0, -1.0), jump: true, ..Default::default() });
        assert_eq!(o.state, Sr1State::Takeoff);
        assert!(o.animation.name.ends_with("bs_jr_jump"));
        let mut peak = 0.0f32;
        let mut landed = false;
        for _ in 0..120 {
            let o = s.step(stick(0.0, -1.0));
            peak = peak.max(s.pos.y);
            if o.events.iter().any(|e| matches!(e, Event::Landed { .. })) {
                landed = true;
                assert!(o.animation.name.ends_with("bs_jr_land"), "{}", o.animation.name);
                break;
            }
        }
        assert!(landed);
        assert!((peak - 0.9).abs() < 0.1, "peak {peak}");
    }

    #[test]
    fn climb_medium_ledge_ends_on_top() {
        let mut s = Sim::new();
        s.probe.ledge = Some(1.7);
        s.run(stick(0.0, -1.0), 0.2);
        let o = s.step(Sr1Input { stick: Vec3::new(0.0, 0.0, -1.0), jump: true, ..Default::default() });
        assert_eq!(o.state, Sr1State::Grip);
        let start = s.pos;
        let mut o = o;
        for _ in 0..200 {
            o = s.step(Sr1Input::default());
            if !o.owns_body {
                break;
            }
        }
        assert!(!o.owns_body);
        assert!((s.pos.y - 1.7).abs() < 0.05, "top {:?}", s.pos);
        assert!((s.pos - start).z < -0.5);
    }

    #[test]
    fn swims_at_breaststroke_speed() {
        let mut s = Sim::new();
        s.probe.water = Some(2.0);
        let o = s.run(stick(1.0, 0.0), 3.0);
        assert!(o.owns_body);
        assert_eq!(o.state, Sr1State::Swim);
        assert!((o.speed - 2.08).abs() < 0.05);
    }

    #[test]
    fn strafing_faces_the_aim_and_moves_with_the_stick() {
        let mut s = Sim::new();
        let o = s.run(Sr1Input { stick: Vec3::new(1.0, 0.0, 0.0), aim: Some(0.0), ..Default::default() }, 1.0);
        assert!(o.facing.abs() < 0.01);
        assert!(o.velocity.x > 1.0);
        assert!(o.animation.name.contains("ps_rd_"));
    }

    #[test]
    fn nan_input_is_harmless() {
        let mut s = Sim::new();
        let o = s.step(Sr1Input { stick: Vec3::splat(f32::NAN), ..Default::default() });
        assert!(o.velocity.is_finite());
    }
}

/// qa35: swim float fix. The retail swim clips (gml1_bs_swim_tred / _breast / _crawl) are authored with the
/// root at the water surface: measured live (job 3596, rag24 KNEE log) tread head bone +0.05..+0.15 m above
/// the root, breast pelvis -0.33 m, crawl pelvis -0.21 m. With the old swim_float 0.15 (root under the
/// surface) the whole body was under the visible water (QA job 3593 shots k6_02..05). Job 3597 A/B: root at the
/// surface = tread shows head + shoulders; swimming needs the root 0.1-0.2 m up (only the hair showed). `STILWATER_SWIM35=0` = old;
/// `STILWATER_SWIM35_FLOAT=<m>` = root depth under the surface (tuning A/B).
/// swim118 (SR1_ISSUES #29): the swimmer collides with walls (quay / canal walls). No climbing out of the water: retail SR1
/// has no swim-exit / swim-climb clip (gml1_bs_swim_tred / _breast / _crawl / _uw / _exitcar only), exit = walk out where the floor is near.
/// `STILWATER_SWIM118=0` = old (swim straight through everything).
pub fn swim118_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SWIM118").map_or(true, |v| v.trim() != "0"))
}

/// swim118 QA only: STILWATER_SWIM118_NOWALL=1 = no wall collision (to test the player.rs under-the-land guard alone).
fn swim118_nowall_qa() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SWIM118_NOWALL").is_ok_and(|v| v.trim() == "1"))
}

fn swim35_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SWIM35").map_or(true, |v| v != "0"))
}

fn swim35_float() -> Option<f32> {
    static F: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *F.get_or_init(|| std::env::var("STILWATER_SWIM35_FLOAT").ok().and_then(|v| v.trim().parse().ok()))
}
