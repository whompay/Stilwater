// SPDX-License-Identifier: Apache-2.0
//! sr2grab36: the Saints Row 2 grab / human shield in the SR1 engine.
//!
//! Left Ctrl on foot next to a living ped grabs him and holds him in front of the player
//! (SR2 "Grab/Quickkill/Human Shield"). While held: walk / jog (no sprint, no jump), any gun
//! fires (aim is up automatically), shots from the front at the player hit the hostage
//! instead. Left Ctrl again throws him; right mouse executes him (gun: head shot, fists:
//! neck snap). STILWATER_GRAB36=0 = off (old behaviour). STILWATER_GRAB36_LIVE=1 = scripted
//! check (grab, walk, shoot, absorb, throw, re-grab, execute).
//!
//! Retail SR2 evidence (PC install, gameplay_constants.xtbl / Anim_Files.xtbl / anim headers,
//! extracted to _engine_scratch/s35/sr2; see docs/agent_notes/sr2grab36.md):
//! - Grab_Quickkill_Human_Shield: Grab_Delay_Before_Human_Shield 0, Grab_Min_Distance_Unarmed
//!   / _Armed 1.25, Victim_Damage_Multiplier 0.25.
//! - Grab_Offsets HS_Stand / HS_Walk*: X -0.086, Y 0, Z 0.53 (victim root in the grabber's
//!   frame, +Z forward, -X left).
//! - gml1_hs_toss_a "free move" f26, gml1_hs_toss_b "human shield thrown end" f34, toss_b root
//!   motion 9.18 m over 78 ticks; gml1_hs_ncksnp_a foley f18 / free move f39, ncksnp_b ragdoll
//!   f34; gml1_hs_killd_a "weapon fire" f21 / free move f39, killd_b ragdoll f30 (30 fps frames).
//! Poses: SR1 placeholder clip on the victim until the SR2 .anim_pc decoder (sr2fmt36) lands.

use std::collections::HashSet;
use std::sync::Mutex;

use glam::{Mat4, Quat, Vec3};
use winit::keyboard::KeyCode;

/// sr2grab36: feature switch (default on).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_GRAB36").is_ok_and(|v| v.trim() == "0"))
}

/// SR2 Grab_Min_Distance_Unarmed / _Armed.
pub(crate) const GRAB_DISTANCE: f32 = 1.25;
/// SR2 Victim_Damage_Multiplier (damage a hostage takes from shots meant for the player).
pub(crate) const VICTIM_DAMAGE_MULT: f32 = 0.25;
/// SR2 Grab_Offsets HS_Stand (victim root in the grabber frame).
pub(crate) const HS_OFFSET: Vec3 = Vec3::new(-0.086, 0.0, 0.53);
/// Seconds to pull the victim into the shield slot. GUESSED (SR2 grab clips not decoded yet).
const GRAB_SECONDS: f32 = 0.45;
/// Throw: victim leaves the hands (GUESSED inside toss_b), player free (toss_a f26 = 0.87 s).
const THROW_RELEASE: f32 = 0.35;
const THROW_FREE: f32 = 26.0 / 30.0;
/// Throw speed: toss_b root motion 9.18 m / 1.3 s ~ 7 m/s (ragdoll Vehicle kind: damage / 8).
const THROW_DAMAGE: f32 = 56.0;
/// Execute with a gun: killd_a weapon fire f21, killd_b ragdoll f30, free move f39.
const EXEC_GUN_FIRE: f32 = 21.0 / 30.0;
const EXEC_GUN_DROP: f32 = 30.0 / 30.0;
/// Execute unarmed: ncksnp_a foley f18, ncksnp_b ragdoll f34, free move f39.
const EXEC_SNAP_SOUND: f32 = 18.0 / 30.0;
const EXEC_SNAP_DROP: f32 = 34.0 / 30.0;
const EXEC_FREE: f32 = 39.0 / 30.0;
/// Hostage hit points when combat has none yet (GUESSED: SR1 civilian ~100).
const HOSTAGE_HP: f32 = 100.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Grab,
    Hold,
    Throw,
    Execute { armed: bool, fired: bool },
    Dying,   // hostage55: shot dead in the holder's arms (GML1_HS_Dead / HS_Dead_B)
    Release, // hostage55: let go (GML1_HS_Rlease_A / B)
}

/// Shared with peds.rs (victim placement / pose) and the shot code (absorb).
#[derive(Clone, Copy, Debug)]
struct Shared {
    id: u64,
    phase: Phase,
    t: f32,
    /// Victim feet / yaw when grabbed (lerp source during Grab).
    from: Vec3,
    from_yaw: f32,
    /// Last placed victim feet (absorb capsule).
    feet: Vec3,
    anim: Anim38, // sr2grab38: shared clip clock of the pair
    /// sr2grab38: slot pulled back toward the holder by this much (m) because a wall is there.
    pull: f32,
    /// sr2grab38: free distance along the victim's action root motion (wall clamp, m).
    rm_cap: f32,
    /// grab113: victim yaw last placed; grabbed from behind (MG_Grab_Unarmd_Away pair); quick throw in flight.
    yaw: f32,
    away113: bool,
    qt113: Option<Qt113>,
}

/// grab113: SR2 quick throw (Ctrl tapped during the grab-in): the victim flies by the B clip header root motion from
/// where he was when the throw began (as sr2_combat fight67 fly_tick67).
#[derive(Clone, Copy, Debug)]
struct Qt113 {
    from: Vec3,
    yaw: f32,
    rm: Vec3,
    rot: f32,
    cap: f32,
    end: f32,
    free: f32,
}

/// grab113: STILWATER_GRAB113 (default ON, =0 = s55-s112 behaviour) - SR1 grab made to work like the SR2 side
/// (sr2_combat.rs fight67, which the user plays): reach 1.25 m gap (1.95 m centre) in the front half / 1.25 m any side
/// (was 1.25 m centre only: every walk-up press at 1.4 m whiffed, job motion12_11400); the holder turns to the victim;
/// whiff = GML1_MG_Grab_Fail_A; Ctrl tapped (released before the Anim_Files 'grab throw cutoff') = retail directional
/// quick throw GML1_MG_Thrw_*; victim facing away = GML1_MG_Grab_Unarmd_Away pair (no spin); grab -> human shield
/// straight from the grab clip (no 1.27 s MG_ToHS, control after 1.43 s instead of 2.70 s, as sr2_combat); the holder
/// is rooted while the grab / execute / throw / release clips play (was free to walk, the pair slid around).
pub(crate) fn grab113() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    hostage55() && entry40() && *ON.get_or_init(|| !std::env::var("STILWATER_GRAB113").is_ok_and(|v| v.trim() == "0"))
}
/// grab113: SR2 reach (sr2_combat GRAB_REACH67 / GRAB_CONE67: gameplay_constants Grab_Min_Distance 1.25 VERIFIED, read as
/// the gap between two 0.35 m capsules = GUESSED reading, same as the SR2 side).
const REACH113: f32 = 1.25 + 0.7;
/// grab113: Grab_Offsets.Melee_Grab_Away (gameplay_constants VERIFIED).
const MELEE_AWAY113: Vec3 = Vec3::new(0.0, 0.0, 0.826);
/// grab113: victim pulled to the grab spot in this time (sr2_combat REACH_T67 GUESSED).
const REACH_T113: f32 = 0.2;
/// grab113: whiff clip locks the player this long (sr2_combat WHIFF_CANCEL67 GUESSED).
const WHIFF_LOCK113: f32 = 0.4;
/// play141 #212: STILWATER_WHIFF141 (default on, =0 old). SR2 GML1_Vehicles.xtbl state table (VERIFIED):
/// 'melee grab failed' (attacker) = gml1_mg_grab_fail_B, 'melee grab failed receive' = _A -> grab113 played the
/// VICTIM's clip on the player. anim_actions 'melee grab failed' = Blocking Anim -> the player is rooted for the
/// whole clip (GUESSED reading of the flag), short blend in / out of the clip, gun follows the hand (app.rs).
pub(crate) fn whiff141() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_WHIFF141").is_ok_and(|v| v.trim() == "0"))
}
/// play141: whiff lock length (s): the whole attacker clip with WHIFF141.
fn whiff_lock141() -> f32 {
    if whiff141() { dur38(Hs38::Fail.files().0).max(WHIFF_LOCK113) } else { WHIFF_LOCK113 }
}
/// play141: a holder tail clip (whiff / slump / release) owns the player's pose now (gun goes to its hand).
pub(crate) fn tail141() -> bool {
    whiff141() && TAIL55.lock().unwrap().is_some() && held().is_none()
}
/// play141: blend in / out of the whiff clip (s, GUESSED like FADE38).
const WHIFF_FADE_IN141: f32 = 0.12;
const WHIFF_FADE_OUT141: f32 = 0.2;
static WHIFF113: Mutex<f32> = Mutex::new(0.0);
/// grab113: mission + police actors (mission/actors.rs) are grabbable too (SR2: cops / mission gangsters can be taken as
/// shields; s36-s112 only crowd peds were, Ctrl next to a mission enemy or a cop did nothing). Snapshot set by app.rs
/// each frame; hits on a held actor are queued for its Actors::update (on_hit).
static ACTORS113: Mutex<Vec<crate::peds::PedView>> = Mutex::new(Vec::new());
static ACTOR_HITS113: Mutex<Vec<(u64, bool, Vec3)>> = Mutex::new(Vec::new());
static ACTOR_YAW113: Mutex<Vec<(u64, f32)>> = Mutex::new(Vec::new());
/// grab113: app.rs hook - grabbable actors this frame (not party members / protected allies / seated).
pub(crate) fn actors113(lists: &[&crate::mission::actors::Actors]) {
    if !on() {
        return;
    }
    // (filled with GRAB113=0 too, so the g113 harness can walk the old code up to a cop for the A/B; only used when grab113())
    let ok = |a: &&crate::mission::actors::Actor| a.alive && !a.in_car && !a.follow && !a.friendly36 && a.seat40.is_none();
    let v = lists.iter().flat_map(|l| l.list.iter()).filter(ok).map(|a| crate::peds::PedView { id: a.id, feet: a.pos, alive: true, preset: a.preset.clone() }).collect();
    *ACTOR_YAW113.lock().unwrap() = lists.iter().flat_map(|l| l.list.iter()).filter(ok).map(|a| (a.id, a.yaw)).collect();
    *ACTORS113.lock().unwrap() = v;
}
/// grab113: mission/actors.rs hook - (id, killed, from) grab outcomes for the actors `own` accepts.
pub(crate) fn take_actor_hits113(own: impl Fn(u64) -> bool) -> Vec<(u64, bool, Vec3)> {
    let mut q = ACTOR_HITS113.lock().unwrap();
    if q.is_empty() {
        return Vec::new();
    }
    let (mine, rest): (Vec<_>, Vec<_>) = q.drain(..).partition(|e| own(e.0));
    *q = rest;
    mine
}
/// kd114: thrown actors (knockdown) queued for mission/actors.rs (lie + retail get-up).
static ACTOR_KD114: Mutex<Vec<u64>> = Mutex::new(Vec::new());
pub(crate) fn take_actor_kd114(own: impl Fn(u64) -> bool) -> Vec<u64> {
    let mut q = ACTOR_KD114.lock().unwrap();
    if q.is_empty() {
        return Vec::new();
    }
    let (mine, rest): (Vec<_>, Vec<_>) = q.drain(..).partition(|id| own(*id));
    *q = rest;
    mine
}
/// grab113: a grab outcome on `id`: crowd ped -> peds.hit; actor -> queued for its Actors::update.
fn hit113(peds: &mut crate::peds::Peds, id: u64, h: crate::ped_react::PedHit) -> crate::ped_react::HitOutcome {
    if grab113() && ACTORS113.lock().unwrap().iter().any(|v| v.id == id) {
        ACTOR_HITS113.lock().unwrap().push((id, h.killed, h.from));
        if h.knockdown && !h.killed && crate::mission::actors::kd114_on() { ACTOR_KD114.lock().unwrap().push(id); } // kd114: thrown -> knockdown + get-up
        log::info!("grab113: actor {id} let go (killed {})", h.killed);
    }
    peds.hit(id, h)
}
fn smooth113(x: f32) -> f32 {
    let a = x.clamp(0.0, 1.0);
    a * a * (3.0 - 2.0 * a)
}
/// grab113: (clip, A 'free move' f, B 'human shield thrown end' f, B header root motion, B root yaw deg) - the
/// sr2_combat Throw67 table (Anim_Files.xtbl triggers + anim_pc headers, VERIFIED there).
fn thrw113(away: bool, dir: u8) -> (Hs38, f32, f32, Vec3, f32) {
    match (away, dir) {
        (false, 0) => (Hs38::ThrwFrn, 29.0, 41.0, Vec3::new(-0.019, 0.0, -7.896), 180.0),
        (false, 1) => (Hs38::ThrwBck, 20.0, 24.0, Vec3::new(-0.085, 0.0, 4.976), 0.0),
        (false, 2) => (Hs38::ThrwLft, 15.0, 12.0, Vec3::new(4.409, 0.0, -0.162), 0.0),
        (false, _) => (Hs38::ThrwRgt, 15.0, 12.0, Vec3::new(-4.409, 0.0, -0.135), 0.0),
        (true, 0) => (Hs38::ThrwFrnAwy, 28.0, 37.0, Vec3::new(0.068, 0.0, 8.592), 0.0),
        (true, 1) => (Hs38::ThrwBckAwy, 16.0, 20.0, Vec3::new(0.021, 0.0, -4.765), 0.0),
        (true, 2) => (Hs38::ThrwLftAwy, 15.0, 12.0, Vec3::new(-4.239, 0.0, 0.137), 0.0),
        (true, _) => (Hs38::ThrwRgtAwy, 15.0, 12.0, Vec3::new(4.239, 0.0, 0.137), 0.0),
    }
}

static HELD: Mutex<Option<Shared>> = Mutex::new(None);
/// Shots the hostage took (shooter, hit point) since the last frame.
static ABSORBED: Mutex<Vec<(Vec3, Vec3)>> = Mutex::new(Vec::new());

fn held() -> Option<Shared> {
    *HELD.lock().unwrap()
}

/// A ped is held (grab / hold / throw / execute running).
pub(crate) fn holding() -> bool {
    on() && held().is_some()
}

/// Id of the ped in the player's hands (excluded from the player's own shot targets).
pub(crate) fn held_id() -> Option<u64> {
    if on() { held().map(|h| h.id) } else { None }
}

/// sr2_39: while holding a hostage the body faces the camera even unarmed, so moving sideways /
/// back plays the SR2 GML1_HS_Walk_Lft/Rgt/Bck pairs (they only exist for a camera-locked holder;
/// s38 unarmed strafe turned the holder 90 deg instead). STILWATER_HSFACE39=0 = old.
pub(crate) fn face_cam39() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    holding() && *ON.get_or_init(|| !std::env::var("STILWATER_HSFACE39").is_ok_and(|v| v.trim() == "0"))
}

/// sr2_39: hold-loop velocity, low-passed (time constant 0.15 s, frame-rate independent). The
/// character velocity alternated 1.1 / 0.06 m/s frame to frame while walking a hostage (s38 job
/// 3643 'hold clip Walk -> Sd' x8 in 2 s). STILWATER_HSVEL39=0 = raw velocity (old).
static VEL39: Mutex<Vec3> = Mutex::new(Vec3::ZERO);
fn vel39_reset() {
    *VEL39.lock().unwrap() = Vec3::ZERO;
}
fn vel39(raw: Vec3, dt: f32) -> Vec3 {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static V: &Mutex<Vec3> = &VEL39;
    if !*ON.get_or_init(|| !std::env::var("STILWATER_HSVEL39").is_ok_and(|v| v.trim() == "0")) {
        return raw;
    }
    let mut v = V.lock().unwrap();
    let a = 1.0 - (-dt.max(0.0) / 0.15).exp();
    *v = v.lerp(Vec3::new(raw.x, 0.0, raw.z), a);
    *v
}

/// Player stick scale while holding (sprint / jump are off too). GUESSED: SR2 HS run 3.5 m/s
/// (gml1_hs_run_a 2.683 m / 46 ticks) vs SR1 run 4.5 m/s.
pub(crate) fn stick_scale() -> f32 {
    if grab113() {
        // grab113: rooted while a pair action plays (SR2 grabber is busy until 'free move')
        if *WHIFF113.lock().unwrap() > 0.0 {
            return 0.0;
        }
        if let Some(h) = held() {
            let free = match h.phase {
                Phase::Grab | Phase::Execute { .. } | Phase::Dying => false,
                Phase::Throw => h.t >= h.qt113.map_or(THROW_FREE, |q| q.free),
                Phase::Release => h.t >= RLEASE_FREE55,
                Phase::Hold => true,
            };
            if !free {
                return 0.0;
            }
        }
    }
    if holding() { 0.78 } else { 1.0 }
}

/// grab159 (USER s158 #292 + #291): STILWATER_GRAB159 (default ON, =0 = c158_1 behaviour). #292: the holder can neither
/// move nor TURN while a blocking grab clip plays (grab-in MG_Grab / Unarmd / Away, execute, slump, throw + release before
/// their 'free move' frame, whiff). Retail SR2 anim_actions.xtbl (VERIFIED): 'melee grab', 'melee grab to hs', 'melee grab
/// throw forward' = Flag 'Blocking Anim'; SR1 retail has no grab / human shield at all (no 'melee grab' / 'human shield' in
/// any extracted SR1 .xtbl / .tbl). Old: stick 0 only, the body still turned to the camera (face_cam39 aim) mid-clip and the
/// pair spun. #291: while a grab clip owns the pose the female body (fem157) takes the full arm IK onto the SR1 hands.
pub(crate) fn grab159() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    on() && *ON.get_or_init(|| !std::env::var("STILWATER_GRAB159").is_ok_and(|v| v.trim() == "0"))
}
/// grab159: a blocking grab clip plays now (no move, no turn).
pub(crate) fn rooted159() -> bool {
    if !grab159() { return false; }
    if *WHIFF113.lock().unwrap() > 0.0 { return true; }
    held().is_some_and(|h| match h.phase {
        Phase::Grab | Phase::Execute { .. } | Phase::Dying => true,
        Phase::Throw => h.t < h.qt113.map_or(THROW_FREE, |q| q.free),
        Phase::Release => h.t < RLEASE_FREE55,
        Phase::Hold => false,
    })
}
/// grab159: facing held while rooted (taken on the first rooted frame).
static FACE159: Mutex<Option<f32>> = Mutex::new(None);
pub(crate) fn hold_face159(rooted: bool, cur: f32) -> Option<f32> {
    let mut f = FACE159.lock().unwrap();
    if !rooted { *f = None; return None; }
    Some(*f.get_or_insert(cur))
}
/// grab159: a grab / human-shield clip owns the holder's pose (fem157 hands go onto the SR1 grab contact).
pub(crate) fn pose159() -> bool {
    grab159() && hsanim38() && (held().is_some() || TAIL55.lock().unwrap().is_some())
}

/// Ped yaw (forward = (sin, 0, cos)) from the player's facing (forward = (-sin, 0, -cos)).
fn ped_yaw(player_facing: f32) -> f32 {
    player_facing + std::f32::consts::PI
}

fn slot(feet: Vec3, facing: f32) -> (Vec3, f32) {
    let yaw = ped_yaw(facing);
    (feet + Quat::from_rotation_y(yaw) * mx54(hs_offset55()), yaw)
}

/// hostage55: hold slot fitted to the SR1 holder rig. Retail Grab_Offsets HS_Stand (0.53 ahead) is for SR2
/// bodies; on the SR1 holder job scene12_6510 (STILWATER_HS55_DIAG) measured the nearest hand -> victim
/// neck/spine gap in HS_SD at 0.22 m, victim-minus-hand (0.068, -0.02, 0.213) rig axes, steady over 3 s.
/// Pull the victim in by that minus ~0.07 m (neck radius / hand thickness): (0.047, 0, 0.147).
/// STILWATER_HS55_FIT="x z" overrides; STILWATER_HOSTAGE55=0 = retail slot (old).
pub(crate) fn hs_offset55() -> Vec3 {
    static FIT: std::sync::OnceLock<Vec3> = std::sync::OnceLock::new();
    if !hostage55() {
        return HS_OFFSET;
    }
    let f = *FIT.get_or_init(|| {
        let v: Vec<f32> = std::env::var("STILWATER_HS55_FIT").ok().map(|s| s.split_whitespace().filter_map(|t| t.parse().ok()).collect()).unwrap_or_default();
        if v.len() == 2 { Vec3::new(v[0], 0.0, v[1]) } else { Vec3::new(0.047, 0.0, 0.147) }
    });
    HS_OFFSET - f
}

/// c54: SR2 clip / rig-space offsets (HS_OFFSET, Melee_Grab, root motion) use the rig's X
/// (L-bones at -X). SR1 bodies are drawn X-mirrored (mesh_skinning_matrices s*m*s), so poses
/// end up mirrored but the s36-s40 placement offsets were not: the hostage stood on the holder's
/// RIGHT while the SR2 clip wraps the LEFT arm round them. Mirror X here. STILWATER_HSFIX54=0 = old.
pub(crate) fn hsfix54() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_HSFIX54").is_ok_and(|v| v.trim() == "0"))
}
fn mx54(v: Vec3) -> Vec3 {
    if hsfix54() { Vec3::new(-v.x, v.y, v.z) } else { v }
}

fn lerp_angle(a: f32, b: f32, t: f32) -> f32 {
    let mut d = (b - a) % std::f32::consts::TAU;
    if d > std::f32::consts::PI { d -= std::f32::consts::TAU; }
    if d < -std::f32::consts::PI { d += std::f32::consts::TAU; }
    a + d * t
}

/// peds.rs hook: the held ped's feet, yaw and rig-space pose this frame (None = not held).
/// `clip` = placeholder SR1 clip (held at its first third).
pub(crate) fn victim_pose(id: u64, player_feet: Vec3, player_facing: f32, rig: &sr_anim::Rig, clip: Option<&sr_anim::Anim>) -> Option<(Vec3, f32, Vec<Mat4>)> {
    if !on() {
        return None;
    }
    let mut g = HELD.lock().unwrap();
    let h = g.as_mut().filter(|h| h.id == id)?;
    let (mut to, to_yaw) = slot(player_feet, player_facing);
    // sr2grab38: slot collision pull-back + the victim's action root motion (wall-clamped).
    let fwd38 = Quat::from_rotation_y(to_yaw) * Vec3::Z;
    to -= fwd38 * h.pull;
    if hsanim38() {
        let rm = rm_offset38(&h.anim);
        let len = rm.length();
        if len > 1e-4 {
            to += Quat::from_rotation_y(to_yaw) * (rm * (len.min(h.rm_cap) / len));
        }
    }
    let (feet, yaw) = if let Some(q) = h.qt113.filter(|_| grab113() && h.phase == Phase::Throw) {
        // grab113: quick throw flight (linear to 'thrown end', wall-capped; as sr2_combat fly_tick67)
        let k = (h.t / q.end).min(1.0);
        let total = Quat::from_rotation_y(q.yaw) * mx54(q.rm);
        let frac = if total.length() > 1e-3 { (q.cap / total.length()).min(1.0) } else { 1.0 };
        (q.from + total * (k * frac), q.yaw - q.rot.to_radians() * k)
    } else if h.phase == Phase::Grab && h.away113 && grab113() {
        // grab113: from behind - Melee_Grab_Away -> HS slot over the clip, no spin (sr2_combat place_hostages63)
        let k = h.t / dur38(h.anim.cur.files().0).max(0.05);
        let spot = player_feet + Quat::from_rotation_y(to_yaw) * mx54(MELEE_AWAY113.lerp(hs_offset55(), smooth113(k)));
        if h.t < REACH_T113 {
            let a = smooth113(h.t / REACH_T113);
            (h.from.lerp(spot, a), lerp_angle(h.from_yaw, to_yaw, a))
        } else {
            (spot, to_yaw)
        }
    } else if h.phase == Phase::Grab && entry40() {
        // sr2_40: Melee_Grab -> spin -> HS slot (pull-back applied to the slot end only)
        let (f, y) = entry_place40(h.t, h.from, h.from_yaw, player_feet, to_yaw);
        let u = (h.t / dur38(Hs38::Grab.files().0)).clamp(0.0, 1.0);
        (f - fwd38 * h.pull * u, y)
    } else if h.phase == Phase::Grab {
        let k = (h.t / GRAB_SECONDS).clamp(0.0, 1.0);
        let k = k * k * (3.0 - 2.0 * k);
        (h.from.lerp(to, k), lerp_angle(h.from_yaw, to_yaw, k))
    } else {
        (to, to_yaw)
    };
    h.feet = feet;
    h.yaw = yaw; // grab113
    let sr2 = if hsanim38() { pose38(&h.anim, true, rig) } else { None }; // sr2grab38: SR2 B clip
    if let Some(g) = &sr2 {
        // hostage55: victim neck / head / upper spine (model space) for the hand-contact diag in player_pose38.
        let pts: Vec<Vec3> = rig.bones.iter().enumerate().filter(|(_, b)| { let n = b.name.to_lowercase(); n.contains("neck") || n.contains("head") || n.contains("spine") }).filter_map(|(i, _)| g.get(i).map(|m| m.w_axis.truncate())).collect();
        *VIC55.lock().unwrap() = Some((feet, yaw, pts));
        // polish56: victim neck (model space) for the holder arm-wrap IK
        let neck = rig.bones.iter().position(|b| b.name.to_lowercase().contains("neck")).and_then(|i| g.get(i)).map(|m| m.w_axis.truncate());
        *VIC56.lock().unwrap() = neck.map(|n| (feet, yaw, n));
        // gun165 WRAP165: victim upper chest (Spine2) + head (model space) for the wrap-arm target / face clearance
        let bone165 = |k: &str| rig.bones.iter().position(|b| b.name.eq_ignore_ascii_case(k)).and_then(|i| g.get(i)).map(|m| m.w_axis.truncate());
        *VIC165.lock().unwrap() = match (bone165("Spine2").or_else(|| bone165("Spine1")), bone165("Head")) { (Some(c), Some(hd)) => Some((c, hd)), _ => None };
    }
    let pose = match clip {
        _ if sr2.is_some() => sr2.unwrap_or_default(),
        Some(a) => a.sample(rig, (a.duration() * 0.33).min(0.3)),
        None => sr_anim::to_global(rig, &vec![Mat4::IDENTITY; rig.bones.len()]),
    };
    Some((feet, yaw, pose))
}

/// Shot code hook: a shot from `from` at the player (`to` = point hit on the player) passes
/// the hostage's body -> true (the hostage takes it, the player not).
pub(crate) fn absorb(from: Vec3, to: Vec3) -> bool {
    if !on() {
        return false;
    }
    let Some(h) = held() else { return false };
    if !matches!(h.phase, Phase::Hold | Phase::Execute { .. }) {
        return false;
    }
    let d = to - from;
    let len = d.length();
    if len < 0.05 {
        return false;
    }
    let cap = crate::combat::Capsule::standing(h.feet);
    // Only a hit before the shot reaches the player (shots from behind / the side pass).
    match crate::combat::ray_capsule(from, d / len, cap, len).filter(|(dist, _)| *dist < len - 0.15) {
        Some((dist, _)) => {
            ABSORBED.lock().unwrap().push((from, from + d / len * dist));
            true
        }
        None => false,
    }
}

/// Combat input while holding: RMB is the execute button (no melee secondary), fists do not
/// punch; guns fire normally with the aim up.
pub(crate) fn filter_input(i: &mut crate::combat::CombatInput, armed: bool) {
    if !holding() {
        return;
    }
    i.alt_pressed = false;
    i.special_pressed = false;
    if armed {
        i.aim = true;
    } else {
        i.fire_pressed = false;
        i.fire_held = false;
    }
}

#[derive(Default)]
pub(crate) struct Grab36 {
    ctrl_last: bool,
    rmb_last: bool,
    hp: f32,
    absorbed: u32,
    diag: f32,
    live: Live,
    react_t: f32, // sr2grab37
    ctrl_t55: Option<f32>, // hostage55: Ctrl press time while holding
    idle_t55: f32,         // hostage55: time standing still in the hold
    live_hold113: f32,     // grab113: harness grab press held this long
    qt_pending113: bool,   // grab113: Ctrl still down since the grab press (release before the cutoff = quick throw)
}

/// sr2grab37: player.rs hook - while a hostage is held, drop the stick's forward part when a
/// wall is closer than the hostage's body in front (the slot is 0.53 m ahead, ped radius ~0.3),
/// so the hostage is not pushed into walls. GUESSED (SR2 collision of the pair not decoded).
/// STILWATER_HSWALL37=0 = off.
pub(crate) fn wall_stick37(stick: Vec3, feet: Vec3, facing: f32, phys: &sr_physics::PhysicsWorld) -> Vec3 {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !holding() || !*ON.get_or_init(|| !std::env::var("STILWATER_HSWALL37").is_ok_and(|v| v.trim() == "0")) {
        return stick;
    }
    let f = Vec3::new(-facing.sin(), 0.0, -facing.cos());
    let ahead = stick.dot(f);
    // Hostage front edge = slot 0.53 + body 0.3. The SR1 walk decelerates over ~0.4 m after the
    // stick drops, so forward input stops 0.45 m earlier; closer than the edge the player backs
    // off slowly (SR2 has HS_Walk_Bck clips).
    let edge = hs_offset55().z + 0.3; // hostage55
    let hit = [0.6f32, 1.2].iter().filter_map(|h| phys.raycast_no_soft(feet + Vec3::Y * *h + f * 0.35, f, edge + 0.45 - 0.35).filter(|hit| hit.normal.y.abs() < 0.6)).min_by(|a, b| a.distance.total_cmp(&b.distance));
    let Some(h) = hit else { return stick };
    let d = h.distance + 0.35;
    let n = WALL37.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if n % 60 == 0 {
        log::info!("sr2grab37: hostage wall stop - wall {d:.2} m ahead of the player at {:.2}", h.point);
    }
    let s2 = if ahead > 0.0 { stick - f * ahead } else { stick };
    if d < edge - 0.05 { s2 - f * 0.35 } else { s2 }
}
static WALL37: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// sr2grab37: police notoriety level this frame (set by Grab36::frame).
static POLICE_LEVEL37: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// sr2grab37: highest police level at which cops hold fire when a civilian hostage is in the
/// line of fire. Community evidence (saintsrow.fandom.com Human_Shield): police hold fire at
/// the lowest notoriety levels and shoot at higher ones; SR2_pc.exe script fn
/// set_police_never_fire_at_civilian_human_shields confirms a per-shield fire policy exists.
/// Threshold 2 GUESSED. Gangs keep firing (they only stop for their own member: not modelled).
const POLICE_HOLD_MAX_LEVEL: u8 = 2;

/// sr2grab37: mission/actors.rs hook - an actor of `group` about to shoot from `from` at the
/// player's chest `to`: true = hold fire (the shot would go through the hostage and policy says
/// do not shoot). STILWATER_HSHOLD37=0 = always fire (s36 behaviour).
pub(crate) fn hold_fire(group: &str, from: Vec3, to: Vec3) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !on() || !*ON.get_or_init(|| !std::env::var("STILWATER_HSHOLD37").is_ok_and(|v| v.trim() == "0")) {
        return false;
    }
    if group != "police" || POLICE_LEVEL37.load(std::sync::atomic::Ordering::Relaxed) > POLICE_HOLD_MAX_LEVEL {
        return false;
    }
    let Some(h) = held() else { return false };
    if !matches!(h.phase, Phase::Hold | Phase::Execute { .. }) {
        return false;
    }
    let d = to - from;
    let len = d.length();
    if len < 0.05 {
        return false;
    }
    let blocked = crate::combat::ray_capsule(from, d / len, crate::combat::Capsule::standing(h.feet), len).is_some_and(|(dist, _)| dist < len - 0.15);
    if blocked {
        HELD_FIRE37.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    blocked
}
static HELD_FIRE37: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// sr2grab37: harness camera yaw (deg) for app.rs (cops mode looks at the nearest cop).
static CAM37: Mutex<Option<f32>> = Mutex::new(None);
pub(crate) fn take_cam37() -> Option<f32> {
    CAM37.lock().unwrap().take()
}

/// sr2grab37: bystander reaction while a hostage is held (default on).
fn hs_react37() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_HSREACT37").is_ok_and(|v| v.trim() == "0"))
}

impl Grab36 {
    /// Per frame, before the player / peds move. `rmb` = right mouse held, `blocked` = menus,
    /// cutscenes. Returns a screenshot label for the live harness.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn frame(&mut self, dt: f32, blocked: bool, keys: &mut HashSet<KeyCode>, rmb: bool, player: &mut crate::player::Player, peds: &mut crate::peds::Peds, combat: &mut crate::combat::Combat) -> Option<String> {
        if !on() {
            return None;
        }
        let dt = dt.clamp(0.0, 0.1);
        POLICE_LEVEL37.store(combat.ctl.notoriety.state(sr_gameplay::Faction::Police).level, std::sync::atomic::Ordering::Relaxed); // sr2grab37
        let (cap, mut live_ctrl, live_rmb) = self.live.frame(dt, blocked, keys, player, peds);
        // grab113: the older one-frame-press harnesses (1 / cops / wall / hs38 / hs55) meant 'grab into a shield': keep their
        // grab press down 0.6 s so it is not an SR2 tap = quick throw (g113 drives the key itself).
        if grab113() && !std::env::var("STILWATER_GRAB36_LIVE").is_ok_and(|v| v.trim() == "g113") {
            if live_ctrl && held().is_none() { self.live_hold113 = 0.6; }
            if self.live_hold113 > 0.0 { self.live_hold113 -= dt.clamp(0.0, 0.1); live_ctrl = true; }
        }
        let ctrl = keys.contains(&KeyCode::ControlLeft) || live_ctrl;
        let rmb = rmb || live_rmb;
        let ctrl_press = ctrl && !self.ctrl_last;
        let rmb_press = rmb && !self.rmb_last;
        self.ctrl_last = ctrl;
        self.rmb_last = rmb;
        let on_foot = player.active && !player.in_vehicle() && !player.swimming() && !combat.ctl.health.health.is_dead();
        let feet = player.position();
        let fwd = { let f = player.facing(); Vec3::new(-f.sin(), 0.0, -f.cos()) };
        let armed = combat.ctl.inventory.current().is_some();
        let mut views = peds.combat_view();
        if grab113() { views.extend(ACTORS113.lock().unwrap().iter().cloned()); } // grab113: + mission / police actors
        let mut st = held();
        // The hostage died / vanished, or the player left the walk mode -> let go.
        if let Some(h) = st {
            let alive = views.iter().any(|v| v.id == h.id && v.alive);
            if !alive || !on_foot || blocked {
                log::info!("sr2grab36: release ped {} (alive {alive} on_foot {on_foot} blocked {blocked})", h.id);
                peds.freeze(h.id, false);
                st = None;
            }
        }
        // Shots the hostage took for the player.
        let mut shots = std::mem::take(&mut *ABSORBED.lock().unwrap());
        if KILL55.swap(false, std::sync::atomic::Ordering::Relaxed) && let Some(h) = st {
            // hostage55 harness: a burst from 8 m in front kills the hostage.
            let from = h.feet + fwd * 8.0 + Vec3::Y * 1.4;
            self.hp = self.hp.min(crate::mission::actors::DAMAGE * VICTIM_DAMAGE_MULT * 0.5);
            shots.push((from, h.feet + Vec3::Y * 1.3));
        }
        if let Some(h) = st.as_mut() && !shots.is_empty() { // sr2grab38: as_mut (flinch)
            for (from, at) in &shots {
                combat.fx.blood(*at, (*at - *from).normalize_or_zero());
                self.hp -= crate::mission::actors::DAMAGE * VICTIM_DAMAGE_MULT;
                self.absorbed += 1;
            }
            flinch38(h, shots[shots.len() - 1].0, fwd); // sr2grab38: victim flinch clip
            log::info!("sr2grab36: hostage {} took {} shot(s) (total {}), hp {:.0}", h.id, shots.len(), self.absorbed, self.hp);
            if self.hp <= 0.0 && hostage55() && h.phase == Phase::Hold {
                // hostage55: SR2 slump in the holder's arms, the ragdoll takes over at HS_Dead_B f10.
                h.phase = Phase::Dying;
                h.t = 0.0;
                h.anim.flinch = None;
                h.anim.go(Hs38::Dead);
                log::info!("hostage55: hostage {} killed by fire -> GML1_HS_Dead / HS_Dead_B slump", h.id);
            } else if self.hp <= 0.0 && h.phase != Phase::Dying {
                let from = shots[0].0;
                log::info!("sr2grab36: hostage {} killed by fire, dropped", h.id);
                peds.freeze(h.id, false);
                hit113(peds, h.id, crate::ped_react::PedHit { from, dir: (h.feet - from).normalize_or_zero(), damage: 0.0, kind: crate::ped_react::PedHitKind::Bullet, knockdown: false, killed: true });
                st = None;
            }
        }
        match st.as_mut() {
            None => {
                if ctrl_press && on_foot && !blocked {
                    // Nearest eligible living ped within reach, front preferred (no angle limit).
                    let pick = views
                        .iter()
                        .filter(|v| v.alive && !peds.homies.has(v.id) && !peds.react_state(v.id).is_some_and(|s| s.0))
                        .filter_map(|v| {
                            let d = v.feet - feet;
                            let h = Vec3::new(d.x, 0.0, d.z);
                            let dist = h.length();
                            let reach = if grab113() { if fwd.dot(h) >= 0.0 { REACH113 } else { GRAB_DISTANCE } } else { GRAB_DISTANCE }; // grab113: SR2 front-half reach
                            (dist <= reach && d.y.abs() < 1.0).then(|| (v, dist - 0.3 * fwd.dot(h.normalize_or_zero())))
                        })
                        .min_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(v, _)| v.clone());
                    match pick {
                        Some(v) => {
                            let from_yaw = peds.yaw36(v.id).or_else(|| ACTOR_YAW113.lock().unwrap().iter().find(|a| a.0 == v.id).map(|a| a.1)).unwrap_or(ped_yaw(player.facing())); // grab113: + actor yaw
                            // grab113: the holder turns to the victim (sr2_combat try_grab67); victim facing away = Away pair
                            let mut away113 = false;
                            if grab113() {
                                let d = v.feet - feet;
                                if Vec3::new(d.x, 0.0, d.z).length() > 1e-3 { player.set_facing((-d.x).atan2(-d.z)); }
                                let gy = ped_yaw(player.facing());
                                let mut dy = (from_yaw - gy) % std::f32::consts::TAU;
                                if dy > std::f32::consts::PI { dy -= std::f32::consts::TAU; }
                                if dy < -std::f32::consts::PI { dy += std::f32::consts::TAU; }
                                away113 = dy.abs() < std::f32::consts::FRAC_PI_2 && lib38().and_then(|l| clip38(Hs38::GrabAway.files().0, &l.rig2)).is_some();
                                self.qt_pending113 = true;
                            }
                            peds.freeze(v.id, true);
                            self.hp = if combat.target_hp(v.id) > 0.0 { combat.target_hp(v.id) } else { HOSTAGE_HP };
                            self.absorbed = 0;
                            self.ctrl_t55 = None; // hostage55
                            self.idle_t55 = 0.0;
                            *TAIL55.lock().unwrap() = None;
                            st = Some(Shared { id: v.id, phase: Phase::Grab, t: 0.0, from: v.feet, from_yaw, feet: v.feet, anim: Anim38::start(if away113 { Hs38::GrabAway } else if hostage55() && !armed && lib38().and_then(|l| clip38(Hs38::GrabUnarmd.files().0, &l.rig2)).is_some() { Hs38::GrabUnarmd } else { Hs38::Grab }), pull: 0.0, rm_cap: 99.0, yaw: from_yaw, away113, qt113: None }); // sr2grab38: anim // grab113
                            // Grabbing is an assault (same notoriety as a punch). GUESSED event.
                            let now = combat.ctl.now;
                            if crate::gang175::notor175_on() { combat.ctl.note175(v.id, None, false, true, 1.0, now, &mut Default::default()); } else { // gang175: assault, not a shooting
                            let (f, ev) = crate::combat::notoriety_event(None, false);
                            let _ = combat.ctl.notoriety.add_event(f, ev, now); }
                            peds.scare(v.feet, 15.0, 8.0);
                            crate::sfx::play_one_of(&["MELEE_GRAB", "IMP_PUNCH_co"], v.feet + Vec3::Y, 1.0, 0.0);
                            log::info!("sr2grab36: GRAB ped {} ({}) at {:.2} m, hp {:.0}, armed {armed}{}", v.id, v.preset, (v.feet - feet).length(), self.hp, if away113 { ", from behind (grab113 MG_Grab_Unarmd_Away)" } else { "" });
                            GANG38.store(crate::peds::gang_tag(&v.preset).unwrap_or(0), std::sync::atomic::Ordering::Relaxed); // sr2grab38: hostage's gang
                        }
                        None if grab113() => {
                            // grab113: SR2 whiff clip GML1_MG_Grab_Fail_A (sr2_combat C_GRAB_FAIL)
                            *TAIL55.lock().unwrap() = Some((Hs38::Fail, 0.0));
                            *WHIFF113.lock().unwrap() = whiff_lock141(); // play141: whole clip with WHIFF141
                            log::info!("grab113: grab whiffed (nobody within {REACH113:.2} m front / {GRAB_DISTANCE} m around) -> {} ({:.2} s, locked {:.2} s, whiff141 {})", Hs38::Fail.files().0, dur38(Hs38::Fail.files().0), whiff_lock141(), whiff141());
                        }
                        None => log::info!("sr2grab36: grab pressed, nobody within {GRAB_DISTANCE} m"),
                    }
                }
            }
            Some(h) => {
                h.t += dt;
                match h.phase {
                    Phase::Grab if grab113() => {
                        // grab113: SR2 Anim_Files 'grab throw cutoff' (VERIFIED): MG_Grab_Unarmd_A f13, _Away_A f12 (MG_Grab_A has
                        // none: f13 GUESSED). Ctrl let go before it = quick throw in the stick direction (sr2_combat grab_tick67).
                        let cut = if h.away113 { 12.0 / 30.0 } else { 13.0 / 30.0 };
                        if self.qt_pending113 && !ctrl && h.t <= cut {
                            self.qt_pending113 = false;
                            let f = keys.contains(&KeyCode::KeyW) as i32 - keys.contains(&KeyCode::KeyS) as i32;
                            let l = keys.contains(&KeyCode::KeyA) as i32 - keys.contains(&KeyCode::KeyD) as i32;
                            let dir = if (f == 0 && l == 0) || f >= l.abs() { 0 } else if -f >= l.abs() { 1 } else if l > 0 { 2 } else { 3 };
                            let (c, free, end, rm, rot) = thrw113(h.away113, dir);
                            let end_s = (end / 30.0).min(dur38(c.files().1)).max(0.05);
                            let total = Quat::from_rotation_y(h.yaw) * mx54(rm);
                            let len = total.length();
                            let cap = player.physics().raycast_no_soft(h.feet + Vec3::Y * 1.1, total.normalize_or_zero(), len + 0.4).map_or(len, |hit| (hit.distance - 0.4).max(0.0));
                            h.qt113 = Some(Qt113 { from: h.feet, yaw: h.yaw, rm, rot, cap, end: end_s, free: free / 30.0 });
                            let t_rel = h.t;
                            h.phase = Phase::Throw;
                            h.t = 0.0;
                            h.anim.go(c);
                            crate::sfx::play_one_of(&["MELEE_GRAB", "IMP_PUNCH_co"], h.feet + Vec3::Y, 1.0, 0.0);
                            log::info!("grab113: QUICK THROW ped {} {:?} (Ctrl released at {t_rel:.2} s < cutoff {cut:.2}), flies {cap:.2} of {len:.2} m", h.id, c);
                        } else {
                            if h.t > cut || !ctrl { self.qt_pending113 = false; }
                            let end = dur38(h.anim.cur.files().0); // grab113: straight into HS_SD at the grab clip end (no MG_ToHS)
                            if h.t >= end {
                                h.phase = Phase::Hold;
                                h.t = 0.0;
                                log::info!("sr2grab36: HOLD ped {} (human shield) after {:?} {end:.2} s", h.id, h.anim.cur);
                            }
                        }
                    }
                    Phase::Grab => {
                        if h.t >= grab_seconds38() { // sr2grab38: the SR2 grab clip length
                            h.phase = Phase::Hold;
                            h.t = 0.0;
                            log::info!("sr2grab36: HOLD ped {} (human shield)", h.id);
                        }
                    }
                    Phase::Hold => {
                        // sr2grab37: bystanders keep reacting to the human shield (SR2 persona situation
                        // 'observe - human shield', re-armed every few s). Civilians within 15 m run
                        // (peds.scare skips gang fighters: they keep shooting, like SR2 where only
                        // set_police_never_fire_at_civilian_human_shields makes cops hold fire).
                        // Period 2 s / radius 15 m GUESSED. STILWATER_HSREACT37=0 = only the grab scare.
                        self.react_t += dt;
                        if self.react_t >= 2.0 && hs_react37() {
                            self.react_t = 0.0;
                            let n = views.iter().filter(|v| v.alive && v.id != h.id && (v.feet - h.feet).length() <= 15.0).count();
                            peds.scare(h.feet, 15.0, 8.0);
                            log::info!("sr2grab37: hostage react - {n} ped(s) within 15 m scared");
                        }
                        // hostage55: Ctrl tap = throw (on key-up), Ctrl held RELEASE_HOLD55 = release.
                        let (throw55, release55) = if hostage55() {
                            if ctrl_press { self.ctrl_t55 = Some(0.0); }
                            match self.ctrl_t55.as_mut() {
                                Some(ct) if ctrl => { *ct += dt; if *ct >= RELEASE_HOLD55 { self.ctrl_t55 = None; (false, true) } else { (false, false) } }
                                Some(_) => { self.ctrl_t55 = None; (true, false) }
                                None => (false, false),
                            }
                        } else {
                            (ctrl_press, false)
                        };
                        if release55 {
                            h.phase = Phase::Release;
                            h.t = 0.0;
                            h.anim.flinch = None;
                            h.anim.go(Hs38::Rlease);
                            log::info!("hostage55: RELEASE ped {} (GML1_HS_Rlease_A/B)", h.id);
                        } else if throw55 {
                            h.phase = Phase::Throw;
                            h.t = 0.0;
                            h.anim.go(Hs38::Toss); // sr2grab38
                            log::info!("sr2grab36: THROW ped {}", h.id);
                        } else if rmb_press {
                            h.phase = Phase::Execute { armed, fired: false };
                            h.t = 0.0;
                            let ak54 = hsfix54() && combat.ctl.inventory.current().is_some_and(|w| weapon_class54(&w.state.weapon.name) == 1) && lib38().and_then(|l| clip38("GML1_HS_AK_Killd_A", &l.rig2)).is_some(); // c54
                            h.anim.go(if armed && ak54 { Hs38::KilldAk } else if armed { Hs38::Killd } else { Hs38::NckSnp }); // sr2grab38 // c54: rifle execute
                            log::info!("sr2grab36: EXECUTE ped {} ({})", h.id, if armed { "head shot" } else { "neck snap" });
                        }
                    }
                    Phase::Throw => {
                        if h.t >= h.qt113.filter(|_| grab113()).map_or_else(throw_release38, |q| dur38(h.anim.cur.files().1).max(q.end)) { // sr2grab38 // grab113: quick throw = B clip end: B 'human shield thrown end' f34 with the SR2 clips
                            let id = h.id;
                            peds.freeze(id, false);
                            let landed54 = hsanim38() && hsfix54(); // c54: clip already landed the body -> soft settle, no launch
                            let out = hit113(peds, id, crate::ped_react::PedHit { from: feet, dir: fwd, damage: if landed54 { 0.0 } else { THROW_DAMAGE }, kind: if landed54 { crate::ped_react::PedHitKind::Bullet } else { crate::ped_react::PedHitKind::Vehicle }, knockdown: true, killed: false });
                            log::info!("sr2grab36: thrown ped {id} -> {out:?} (ragdoll {})", peds.ragdoll_on());
                            st = None;
                            self.live.thrown = Some(id);
                        }
                    }
                    Phase::Dying => {
                        if h.t >= DEAD_RELEASE55 {
                            let id = h.id;
                            peds.freeze(id, false);
                            let out = hit113(peds, id, crate::ped_react::PedHit { from: h.feet + fwd * 5.0, dir: -fwd, damage: 0.0, kind: crate::ped_react::PedHitKind::Bullet, knockdown: false, killed: true });
                            log::info!("hostage55: dead hostage {id} let go at HS_Dead_B f10 -> {out:?}");
                            *TAIL55.lock().unwrap() = Some((Hs38::Dead, h.anim.t));
                            st = None;
                        }
                    }
                    Phase::Release => {
                        let end = dur38(Hs38::Rlease.files().1).max(RLEASE_FREE55);
                        if h.t >= end {
                            let id = h.id;
                            peds.freeze(id, false);
                            peds.scare(h.feet, 10.0, 8.0);
                            if grab113() && ACTORS113.lock().unwrap().iter().any(|v| v.id == id) { ACTOR_HITS113.lock().unwrap().push((id, false, feet)); } // grab113: a released actor turns on the player
                            log::info!("hostage55: released ped {id} after {end:.2} s (runs off)");
                            self.live.thrown = Some(id);
                            *TAIL55.lock().unwrap() = Some((Hs38::Rlease, h.anim.t));
                            st = None;
                        }
                    }
                    Phase::Execute { armed, fired } => {
                        let head = h.feet + Vec3::Y * 1.65;
                        if !fired && h.t >= if armed { EXEC_GUN_FIRE } else { EXEC_SNAP_SOUND } {
                            h.phase = Phase::Execute { armed, fired: true };
                            if armed {
                                combat.fx.muzzle_flash(head - fwd * 0.3, fwd);
                                combat.fx.blood(head, fwd);
                                crate::sfx::weapon("GLOCK_FIRE_NPC", head);
                            } else {
                                crate::sfx::play_one_of(&["ANI_GML1_MC_RD_ATKFL_C_2_BACKPOP", "IMP_PUNCH_co"], head, 1.0, 0.0);
                            }
                        }
                        if h.t >= if armed { EXEC_GUN_DROP } else { EXEC_SNAP_DROP } {
                            let id = h.id;
                            peds.freeze(id, false);
                            let out = hit113(peds, id, crate::ped_react::PedHit { from: feet, dir: fwd, damage: 0.0, kind: if armed { crate::ped_react::PedHitKind::Bullet } else { crate::ped_react::PedHitKind::Punch }, knockdown: false, killed: true });
                            let (f, ev) = crate::combat::notoriety_event(None, true);
                            let now = combat.ctl.now;
                            let _ = combat.ctl.notoriety.add_event(f, ev, now);
                            combat.kills += 1;
                            log::info!("sr2grab36: executed ped {id} -> {out:?}");
                            self.live.free_t = EXEC_FREE - h.t;
                            st = None;
                        }
                    }
                }
            }
        }
        if let Some(h) = st.as_mut() && hsanim38() {
            // sr2grab38: hold loops follow the player's motion; actions run on their own clock.
            let rate = if h.phase == Phase::Hold {
                let v39 = vel39(player.velocity(), dt); // sr2_39: smoothed (s38 Walk<->Sd flicker)
                let (mut c, rate) = loco38(v39, player.facing(), if h.anim.cur == Hs38::Idle { Hs38::Sd } else { h.anim.cur });
                if hostage55() {
                    // hostage55: standing still -> a HS_SD_Idle_A/B fidget now and then, back to HS_SD after it.
                    if c == Hs38::Sd {
                        self.idle_t55 += dt;
                        let playing = h.anim.cur == Hs38::Idle && h.anim.t < dur38(Hs38::Idle.files().0);
                        if playing {
                            c = Hs38::Idle;
                        } else if self.idle_t55 >= IDLE_FIRST55 && lib38().and_then(|l| clip38(Hs38::Idle.files().0, &l.rig2)).is_some() {
                            self.idle_t55 = -2.0 - 4.0 * ((h.id % 7) as f32 / 7.0); // next one 5-9 s later (GUESSED)
                            c = Hs38::Idle;
                            log::info!("hostage55: idle fidget GML1_HS_SD_Idle_A/B");
                        }
                    } else {
                        self.idle_t55 = 0.0;
                    }
                }
                if c != h.anim.cur {
                    log::info!("sr2grab38: hold clip {:?} -> {c:?} (speed {:.2} raw {:.2} rate {rate:.2})", h.anim.cur, Vec3::new(v39.x, 0.0, v39.z).length(), Vec3::new(player.velocity().x, 0.0, player.velocity().z).length());
                }
                h.anim.go(c);
                rate
            } else {
                if h.phase == Phase::Grab && entry40() && !grab113() && matches!(h.anim.cur, Hs38::Grab | Hs38::GrabUnarmd) && h.t >= dur38(Hs38::Grab.files().0) { // hostage55: + unarmed (same 43 f / root motion, probe 6508)
                    h.anim.go(Hs38::ToHs); // sr2_40
                    log::info!("sr2_40: grab -> MG_ToHS at {:.2} s", h.t);
                }
                vel39_reset(); // sr2_39: the next hold starts from rest (3853: 2nd hold began in WalkRgt)
                1.0
            };
            h.anim.step(dt, rate);
        }
        if let Some(h) = st.as_mut() {
            // sr2grab38: slot collision (fast in, 1 m/s out) and the root-motion wall clamp.
            let want = slot_pull38(feet, player.facing(), player.physics());
            h.pull = if want > h.pull { want } else { (h.pull - dt).max(want) };
            h.rm_cap = rm_cap38(h, feet, player.facing(), player.physics());
        }
        if let Some(h) = st {
            self.diag += dt;
            if self.diag >= 0.25 {
                self.diag = 0.0;
                log::info!("sr2grab36 diag: ped {} {:?} t {:.2} victim {:.2} player {:.2} facing {:.0} absorbed {} hostage hp {:.0} player hp {:.0} cop shots held {} wall frames {}", h.id, h.phase, h.t, h.feet, feet, player.facing().to_degrees(), self.absorbed, self.hp, combat.ctl.health.health.current, HELD_FIRE37.load(std::sync::atomic::Ordering::Relaxed), WALL37.load(std::sync::atomic::Ordering::Relaxed)); // sr2grab37: hp counters
                log::info!("sr2grab38 diag: clip {:?} t {:.2} w {:.2} flinch {:?} slot pull {:.2} rm cap {:.2} sr2 {}", h.anim.cur, h.anim.t, h.anim.w, h.anim.flinch, h.pull, h.rm_cap, hsanim38());
            }
        }
        *HELD.lock().unwrap() = st;
        if hostage55() {
            // hostage55: the holder finishes HS_Dead / HS_Rlease_A (until its end or 'free move', or he moves).
            let mut tail = TAIL55.lock().unwrap();
            if let Some((c, t)) = tail.as_mut() {
                *t += dt;
                let end = dur38(c.files().0);
                let moving = Vec3::new(player.velocity().x, 0.0, player.velocity().z).length() > 0.6 && !(*c == Hs38::Fail && *t < whiff_lock141()); // grab113: whiff plays out its lock; play141: whole clip
                if *t >= end || moving || held().is_some() {
                    *tail = None;
                }
            }
        }
        { let mut w = WHIFF113.lock().unwrap(); *w = (*w - dt).max(0.0); } // grab113
        let _ = THROW_FREE;
        cap
    }
}

/// STILWATER_GRAB36_LIVE=1: scripted in-game check (run with STILWATER_QA_LIVE + ROUTE=stand
/// so frames are captured). Timeline (s after the player is ready): 6 put the player behind
/// the nearest ped, 6.3 grab, 8 walk 2 s, 10.5 fire x3, 11.5 test shots from the front
/// (absorb), 13 throw, 16 next ped, 16.3 grab, 18 execute.
#[derive(Default)]
#[allow(dead_code)]
struct Live {
    on: Option<bool>,
    t: f32,
    target: Option<u64>,
    pub thrown: Option<u64>,
    pub free_t: f32,
    shots: u32,
    yaw38: f32, // sr2grab38: harness camera base yaw (deg)
    open38: Option<f32>, // sr2grab38: most open direction (deg)
    prev64: f32, // fix64: last facing (deg) for the facing-jump diag
    r113: u8, s113: u8, c113: f32, yaw113: f32, tgt113: Option<u64>, done113: Vec<u64>, prev113: Option<Vec3>, // grab113: g113 harness state
}

impl Live {
    fn frame(&mut self, dt: f32, blocked: bool, keys: &mut HashSet<KeyCode>, player: &mut crate::player::Player, peds: &mut crate::peds::Peds) -> (Option<String>, bool, bool) {
        let on = *self.on.get_or_insert_with(|| std::env::var("STILWATER_GRAB36_LIVE").is_ok_and(|v| v.trim() == "1" || v.trim() == "cops" || v.trim() == "wall" || v.trim() == "hs38" || v.trim() == "hs55" || v.trim() == "g113" || v.trim() == "whiff141" || v.trim() == "g159")); // grab113: + g113; play141: + whiff141; grab159: + g159
        if !on || blocked || !player.active || !player.ready() || peds.count() == 0 {
            return (None, false, false);
        }
        let t0 = self.t;
        self.t += dt;
        let t = self.t;
        let at = |s: f32| t0 < s && t >= s;
        let mut cap = None;
        let (mut ctrl, mut rmb) = (false, false);
        // sr2grab37: STILWATER_GRAB36_LIVE=cops (with STILWATER_POLICE33_QA=5:3 + POLICE35_HOLD=1):
        // grab at 4 s, then hold the hostage and face the nearest cop / mission NPC every frame;
        // a shot every 2 s; the diag line counts hostage hits vs player hp.
        // sr2grab37: STILWATER_GRAB36_LIVE=wall: grab at 4 s, then walk (W) 5-10 s with the camera
        // at yaw 72 (a shop wall at 718,-4,62 start) - the hostage must stop at the wall.
        // sr2grab38: STILWATER_GRAB36_LIVE=hs38 - SR2 clip check: grab, hold, walk (Alt+W), run (W),
        // strafe (A), throw, 2nd grab, execute (RMB). Shots out/g38/<STILWATER_HS38_TAG or x>_*.
        // hostage55: STILWATER_GRAB36_LIVE=hs55 - grab (unarmed without --give), hold, idle fidget, release
        // (Ctrl held), 2nd grab, killed by fire (slump). Side camera STILWATER_HS38_SIDE (deg, default 75).
        // Shots out/g55/<STILWATER_HS38_TAG or x>_*.
        if std::env::var("STILWATER_GRAB36_LIVE").is_ok_and(|v| v.trim() == "g113") {
            return self.g113(dt, keys, player, peds); // grab113
        }
        // play141 #212: STILWATER_GRAB36_LIVE=whiff141 - Ctrl with nobody in reach, side camera (STILWATER_HS38_SIDE, default 75):
        // 4.5 s whiff standing (shots a1..a6 over the clip), 8.0 s whiff again with W held 8.05-9.6 s (shots b1..b4; the log
        // gives how far the player moved during the clip). Shots out/w141/<STILWATER_HS38_TAG>_*.
        if std::env::var("STILWATER_GRAB36_LIVE").is_ok_and(|v| v.trim() == "whiff141") {
            let tag = std::env::var("STILWATER_HS38_TAG").unwrap_or_else(|_| "x".into());
            let side = std::env::var("STILWATER_HS38_SIDE").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(75.0);
            if at(4.0) { self.yaw38 = player.facing().to_degrees(); }
            if t > 4.0 { *CAM37.lock().unwrap() = Some(self.yaw38 + side); }
            if at(4.5) || at(8.0) { ctrl = true; self.prev113 = Some(player.position()); log::info!("whiff141 live: Ctrl at t {t:.2} player {:.2}", player.position()); }
            if (8.05..9.6).contains(&t) { keys.insert(KeyCode::KeyW); }
            if at(9.6) { keys.remove(&KeyCode::KeyW); }
            for (s, n) in [(4.55f32, "a1"), (4.75, "a2"), (4.95, "a3"), (5.2, "a4"), (5.5, "a5"), (5.9, "a6"), (6.6, "a7"), (8.3, "b1"), (8.6, "b2"), (9.0, "b3"), (9.5, "b4")] {
                if at(s) {
                    cap = Some(format!("w141/{tag}_{n}"));
                    let moved = self.prev113.map_or(0.0, |p| Vec3::new(player.position().x - p.x, 0.0, player.position().z - p.z).length());
                    log::info!("whiff141 live: shot {n} t {t:.2} tail {:?} lock {:.2} moved {moved:.2} m since Ctrl", *TAIL55.lock().unwrap(), *WHIFF113.lock().unwrap());
                }
            }
            return (cap, ctrl, false);
        }
        // grab159: STILWATER_GRAB36_LIVE=g159 - #292 + #291 check: grab at 4.4 s with W + D held and the camera at a side yaw
        // (STILWATER_HS38_SIDE, default 75) through the grab-in (old: the body turned to the camera + the pair spun), log
        // facing / feet every 0.2 s; hold, walk (W 7-9 s), stand, release (Ctrl held 10.0-10.7). Shots out/g159/<TAG>_*.
        if std::env::var("STILWATER_GRAB36_LIVE").is_ok_and(|v| v.trim() == "g159") {
            let tag = std::env::var("STILWATER_HS38_TAG").unwrap_or_else(|_| "x".into());
            let side = std::env::var("STILWATER_HS38_SIDE").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(75.0);
            if at(4.0) { self.place(t, player, peds, None); }
            if at(4.4) { self.replace(player, peds); ctrl = true; self.yaw38 = player.facing().to_degrees(); self.prev113 = Some(player.position()); }
            if t > 4.4 { *CAM37.lock().unwrap() = Some(self.yaw38 + if t < 6.8 { side } else { 0.0 }); }
            // grab159: STILWATER_GRAB159_CAM="yaw,pitch,dist": render camera on the pair (centre between the holder and the hostage
            // 1.3 m up), yaw from the holder's front (0 = in front looking back at her, 180 = behind), pitch up (deg).
            if let Some(h) = held() && let Some(v) = std::env::var("STILWATER_GRAB159_CAM").ok().map(|s| s.split(',').filter_map(|x| x.trim().parse::<f32>().ok()).collect::<Vec<_>>()).filter(|v| v.len() == 3) {
                let f = player.facing();
                let fwd = Vec3::new(-f.sin(), 0.0, -f.cos());
                let c = (player.position() + h.feet) * 0.5 + Vec3::Y * 1.3;
                let (yw, pt) = (v[0].to_radians(), v[1].to_radians());
                let dir = Quat::from_rotation_y(yw) * fwd;
                let cam = c + dir * v[2] * pt.cos() + Vec3::Y * v[2] * pt.sin();
                let l = c - cam;
                if let Ok(mut q) = crate::mission::actors::VQA_CAM124.lock() { *q = Some((cam, (-l.x).atan2(-l.z).to_degrees(), (l.y / l.length().max(1e-3)).asin().to_degrees())); }
            }
            if (4.45..6.0).contains(&t) { keys.insert(KeyCode::KeyW); keys.insert(KeyCode::KeyD); }
            if at(6.0) { keys.remove(&KeyCode::KeyW); keys.remove(&KeyCode::KeyD); }
            if (7.0..9.0).contains(&t) { keys.insert(KeyCode::KeyW); }
            if at(9.0) { keys.remove(&KeyCode::KeyW); }
            if (10.0..10.7).contains(&t) { ctrl = true; }
            let k = |x: f32| (x / 0.2).floor() as i32;
            if (4.4..7.0).contains(&t) && k(t) != k(t0) {
                let moved = self.prev113.map_or(0.0, |p| Vec3::new(player.position().x - p.x, 0.0, player.position().z - p.z).length());
                log::info!("grab159 live: t {t:.2} facing {:.1} deg (grab at {:.1}) moved {moved:.2} m held {:?} rooted {}", player.facing().to_degrees(), self.yaw38, held().map(|h| (h.phase, h.anim.cur, (h.anim.t * 100.0).round() / 100.0)), rooted159());
            }
            for (s, n) in [(4.6f32, "a1"), (4.9, "a2"), (5.2, "a3"), (5.5, "a4"), (5.85, "a5"), (6.5, "b_hold"), (8.0, "c_walk"), (9.6, "d_stand"), (10.8, "e_rel1"), (11.1, "e_rel2"), (11.5, "e_rel3")] {
                if at(s) { cap = Some(format!("g159/{tag}_{n}")); log::info!("grab159 live: shot {n} t {t:.2} held {:?} tail {:?}", held().map(|h| (h.phase, h.anim.cur, (h.anim.t * 100.0).round() / 100.0)), *TAIL55.lock().unwrap()); }
            }
            return (cap, ctrl, rmb);
        }
        if std::env::var("STILWATER_GRAB36_LIVE").is_ok_and(|v| v.trim() == "hs55") {
            let tag = std::env::var("STILWATER_HS38_TAG").unwrap_or_else(|_| "x".into());
            let shot = |n: &str| Some(format!("g55/{tag}_{n}"));
            let side = std::env::var("STILWATER_HS38_SIDE").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(75.0);
            if at(4.0) { self.place(t, player, peds, None); }
            if at(4.4) { self.replace(player, peds); ctrl = true; self.yaw38 = player.facing().to_degrees(); }
            if at(17.0) { let skip = self.thrown; self.place(t, player, peds, skip); }
            if at(17.4) { self.replace(player, peds); ctrl = true; self.yaw38 = player.facing().to_degrees(); }
            if t > 4.4 { *CAM37.lock().unwrap() = Some(self.yaw38 + side); }
            if (13.0..13.6).contains(&t) { ctrl = true; }
            if at(21.0) { KILL55.store(true, std::sync::atomic::Ordering::Relaxed); }
            for (s, n) in [(4.8f32, "a_grab1"), (5.5, "a_grab2"), (6.3, "a_grab3"), (7.0, "a_grab4"), (8.0, "b_hold"), (10.3, "c_idle1"), (10.9, "c_idle2"), (11.5, "c_idle3"), (12.4, "c_idle4"), (13.7, "d_rel1"), (14.1, "d_rel2"), (14.6, "d_rel3"), (15.3, "d_rel4"), (20.5, "e_hold2"), (21.1, "e_dead1"), (21.25, "e_dead2"), (21.45, "e_dead3"), (21.8, "e_dead4"), (22.6, "e_dead5")] {
                if at(s) { cap = shot(n); log::info!("hostage55 live: shot {n} t {t:.2} held {:?} tail {:?}", held().map(|h| (h.phase, h.anim.cur, (h.anim.t * 100.0).round() / 100.0)), *TAIL55.lock().unwrap()); }
            }
            return (cap, ctrl, rmb);
        }
        if std::env::var("STILWATER_GRAB36_LIVE").is_ok_and(|v| v.trim() == "hs38") {
            { // fix64 diag: facing jumps (> 20 deg in one frame) + camera distance from the pivot, every frame of the harness
                let f = player.facing().to_degrees();
                let d = (f - self.prev64 + 540.0).rem_euclid(360.0) - 180.0;
                if t > 4.0 && d.abs() > 20.0 { log::info!("fix64 diag: t {t:.2} facing jump {d:.0} deg ({:.0} -> {f:.0}) holding {} held {:?}", self.prev64, holding(), held().map(|h| h.phase)); }
                self.prev64 = f;
            }
            let tag = std::env::var("STILWATER_HS38_TAG").unwrap_or_else(|_| "x".into());
            let shot = |n: &str| Some(format!("g38/{tag}_{n}"));
            if at(4.0) { self.place(t, player, peds, None); }
            if at(4.4) { self.replace(player, peds); ctrl = true; self.yaw38 = player.facing().to_degrees(); }
            let side = std::env::var("STILWATER_HS38_SIDE").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(60.0);
            if t > 4.4 {
                if at(7.4) {
                    // Walk / run toward the most open direction (longest free ray of 16).
                    let me = player.position() + Vec3::Y * 1.0;
                    let best = (0..16).map(|i| i as f32 * 22.5).map(|y| {
                        let r = y.to_radians();
                        let d = Vec3::new(-r.sin(), 0.0, -r.cos());
                        (y, player.physics().raycast_no_soft(me, d, 25.0).map_or(25.0, |h| h.distance))
                    }).max_by(|a, b| a.1.total_cmp(&b.1));
                    if let Some((y, d)) = best { self.open38 = Some(y); log::info!("sr2grab38 live: open direction {y:.0} deg ({d:.1} m free)"); }
                }
                let mv = std::env::var("STILWATER_HS38_YAW").ok().and_then(|v| v.trim().parse::<f32>().ok()).or(self.open38);
                let y = match mv {
                    Some(y) if (7.5..13.6).contains(&t) => y,
                    _ => self.yaw38 + if (8.0..13.6).contains(&t) { 30.0 } else { side },
                };
                *CAM37.lock().unwrap() = Some(y);
                if let Some(y) = mv && at(7.5) { player.set_facing(y.to_radians()); }
            }
            // sr2_40: with the MG_ToHS entry the 2nd hold starts 1.27 s later -> shift its shots + the execute.
            let sh40 = if entry40() { dur38(Hs38::ToHs.files().0) } else { 0.0 };
            let g0 = 4.4 + 1.0 / 60.0;
            let gd = dur38(Hs38::Grab.files().0);
            for (k, n) in [(0.05f32, "a40_k05"), (0.12, "a40_k12"), (0.2, "a40_k20"), (0.27, "a40_k27"), (0.4, "a40_k40"), (1.3, "a40_tohs")] {
                if at(g0 + k * gd) { cap = shot(n); log::info!("sr2_40 live: shot {n} t {t:.2} victim {:?}", held().map(|h| (h.feet, h.phase))); }
            }
            for (s, n) in [(4.8f32, "a_grab1"), (5.3, "a_grab2"), (5.75, "a_grab3"), (7.0 + sh40 * 0.3, "b_hold"), (9.5, "c_walk"), (11.5, "d_run"), (13.2, "e_left"), (14.3, "f_toss1"), (14.7, "f_toss2"), (15.15, "f_toss3"), (16.0, "g_thrown"), (19.2 + sh40, "h_hold2"), (19.8 + sh40, "i_exec1"), (20.2 + sh40, "i_exec2"), (20.6 + sh40, "i_exec3"), (21.6 + sh40, "j_dead")] {
                if at(s) { cap = shot(n); log::info!("sr2grab38 live: shot {n} t {t:.2} holding {} player {:.2} facing {:.0}", holding(), player.position(), player.facing().to_degrees()); }
            }
            if gang_live38() {
                // STILWATER_HS38_GANG=1: grab a gang member and just hold him (gang turf, e.g. Chinatown).
                let k = |x: f32| (x / 2.0).floor() as i32;
                if t > 6.0 && k(t) != k(t0) {
                    log::info!("sr2grab38 gang live: t {t:.1} holding {} gang shots held {}", holding(), GANG_HELD38.load(std::sync::atomic::Ordering::Relaxed));
                }
                return (cap, ctrl, rmb);
            }
            if at(7.45) && holding() { QA_FIRE54.store(true, std::sync::atomic::Ordering::Relaxed); } // c54: one click while holding (HS fire layer)
            if at(7.55) { cap = shot("b_fire54"); log::info!("c54 live: shot b_fire54 t {t:.2} holding {}", holding()); }
            if (8.0..10.0).contains(&t) { keys.insert(KeyCode::KeyW); keys.insert(KeyCode::AltLeft); }
            if at(10.0) { keys.remove(&KeyCode::AltLeft); }
            if (10.0..12.0).contains(&t) { keys.insert(KeyCode::KeyW); }
            if at(12.0) { keys.remove(&KeyCode::KeyW); }
            if (12.0..13.5).contains(&t) { keys.insert(KeyCode::KeyA); }
            if at(13.5) { keys.remove(&KeyCode::KeyA); }
            if at(14.0) { ctrl = true; }
            if at(17.0) { let skip = self.thrown; self.place(t, player, peds, skip); }
            if at(17.4) { self.replace(player, peds); ctrl = true; self.yaw38 = player.facing().to_degrees(); }
            if at(19.5 + sh40) { rmb = true; } // sr2_40: + ToHS
            return (cap, ctrl, rmb);
        }
        if std::env::var("STILWATER_GRAB36_LIVE").is_ok_and(|v| v.trim() == "wall") {
            if at(4.0) { self.place(t, player, peds, None); }
            if at(4.4) { self.replace(player, peds); ctrl = true; }
            if (5.0..10.0).contains(&t) && holding() {
                *CAM37.lock().unwrap() = Some(72.0);
                keys.insert(KeyCode::KeyW);
            }
            if (10.0..12.5).contains(&t) && holding() {
                *CAM37.lock().unwrap() = Some(72.0 + 70.0 * ((t - 10.0) / 1.5).min(1.0)); // side view of the pair at the wall
            }
            if at(12.4) { cap = Some("g37/wall_side".to_string()); }
            if at(10.2) { keys.remove(&KeyCode::KeyW); }
            for (s, n) in [(6.0f32, "g37/wall_a"), (8.0, "g37/wall_b"), (9.9, "g37/wall_c")] {
                if at(s) { cap = Some(n.to_string()); }
            }
            return (cap, ctrl, rmb);
        }
        if std::env::var("STILWATER_GRAB36_LIVE").is_ok_and(|v| v.trim() == "cops") {
            if at(4.0) { self.place(t, player, peds, None); }
            if at(4.4) { self.replace(player, peds); ctrl = true; cap = Some("g37/cops_grab".to_string()); }
            if t > 5.0 && holding() {
                let me = player.position();
                let near = crate::peds::QA_NPC35.lock().map(|v| v.iter().copied().filter(|q| q.distance(me) < 60.0 && q.distance(me) > 1.5).min_by(|a, b| a.distance(me).total_cmp(&b.distance(me)))).ok().flatten();
                if let Some(q) = near {
                    let d = q - me;
                    let y = (-d.x).atan2(-d.z);
                    player.set_facing(y);
                    *CAM37.lock().unwrap() = Some(y.to_degrees()); // the camera (= aim) looks at the cop too
                }
                let k = |x: f32| ((x - 5.0) / 2.0).floor() as i32;
                if k(t) != k(t0) {
                    cap = Some(format!("g37/cops_{:02}", k(t)));
                    log::info!("sr2grab37 cops: t {t:.1} nearest npc {:?} m", near.map(|q| (q.distance(me) * 10.0).round() / 10.0));
                }
            }
            return (cap, ctrl, rmb);
        }
        // sr2grab37: harness flake fix - the target is frozen when picked and the player is
        // re-placed next to its current feet in the press frame (qa36: ped walked off in 0.4 s).
        if at(6.0) { self.place(t, player, peds, None); }
        if at(6.4) { self.replace(player, peds); ctrl = true; cap = Some("g36/a_grab".to_string()); }
        if at(6.8) { cap = Some("g36/b_grabbing".to_string()); }
        if at(7.5) { cap = Some("g36/c_hold".to_string()); log::info!("sr2grab36 live: holding {} target {:?}", holding(), self.target); }
        if (8.0..10.0).contains(&t) { keys.insert(KeyCode::KeyW); }
        if at(9.0) { cap = Some("g36/d_walk".to_string()); }
        for s in [10.5f32, 10.9, 11.3] {
            if at(s) { crate::combat::QA_FIRE33.store(true, std::sync::atomic::Ordering::Relaxed); self.shots += 1; }
        }
        if at(10.6) { cap = Some("g36/e_fire".to_string()); }
        if at(11.6) {
            // Test shots at the player: 10 m in front (hostage must take it) and from behind (not).
            let p = player.position();
            let f = { let f = player.facing(); Vec3::new(-f.sin(), 0.0, -f.cos()) };
            let chest = p + Vec3::Y * 1.3;
            let front = absorb(p + f * 10.0 + Vec3::Y * 1.4, chest);
            let back = absorb(p - f * 10.0 + Vec3::Y * 1.4, chest);
            log::info!("sr2grab36 live: ABSORB test front {front} back {back}");
        }
        if at(12.5) { cap = Some("g36/e2_prethrow".to_string()); }
        if at(13.0) { ctrl = true; }
        if at(13.25) { cap = Some("g36/f_throw".to_string()); }
        if at(14.0) { cap = Some("g36/g_thrown".to_string()); log::info!("sr2grab36 live: thrown {:?}, holding {}", self.thrown, holding()); }
        if at(16.0) { let skip = self.thrown; self.place(t, player, peds, skip); }
        if at(16.4) { self.replace(player, peds); ctrl = true; }
        if at(17.5) { cap = Some("g36/h_hold2".to_string()); }
        if at(18.0) { rmb = true; }
        if at(18.7) { cap = Some("g36/i_exec".to_string()); }
        if at(19.6) { cap = Some("g36/j_dead".to_string()); log::info!("sr2grab36 live: after execute holding {}", holding()); }
        (cap, ctrl, rmb)
    }

    /// grab113: STILWATER_GRAB36_LIVE=g113 - play like the user: the player is put 3.5 m from the nearest WALKING street
    /// ped (not frozen), walks at it (W, camera behind) and presses Ctrl at STILWATER_G113_PRESS m (default 1.4).
    /// Round 0: Ctrl held 0.6 s (SR2 hold = human shield), walk 2 s, one shot, Ctrl tap = toss.
    /// Round 1: Ctrl TAP 0.12 s (SR2: quick throw), RMB 3 s later if still holding (execute).
    /// Round 2: Ctrl held (shield), Ctrl held 0.6 s again = release. Shots out/g113/<STILWATER_HS38_TAG>_r<round>_*.
    fn g113(&mut self, dt: f32, keys: &mut HashSet<KeyCode>, player: &mut crate::player::Player, peds: &mut crate::peds::Peds) -> (Option<String>, bool, bool) {
        let tag = std::env::var("STILWATER_HS38_TAG").unwrap_or_else(|_| "x".into());
        let (mut cap, mut ctrl, mut rmb) = (None, false, false);
        if self.t < 4.0 || self.r113 >= 5 {
            return (None, false, false);
        }
        let c0 = self.c113;
        self.c113 += dt;
        let c = self.c113;
        let at = |s: f32| c0 < s && c >= s;
        let r = self.r113;
        let me = player.position();
        let shot = |n: &str| Some(format!("g113/{tag}_r{r}_{n}"));
        let view = |id: u64| peds.combat_view().into_iter().chain(ACTORS113.lock().unwrap().iter().cloned()).find(|v| v.id == id && v.alive);
        let st = || held().map(|h| (h.phase, h.anim.cur));
        match self.s113 {
            0 => {
                let done = self.done113.clone();
                // STILWATER_G113_ACTORS=1: approach mission / police actors (cops with STILWATER_POLICE33_QA) instead of street peds
                let pool = if std::env::var("STILWATER_G113_ACTORS").is_ok_and(|v| v.trim() == "1") { ACTORS113.lock().unwrap().clone() } else { peds.combat_view() };
                let pick = pool.into_iter().filter(|v| v.alive && !done.contains(&v.id) && !peds.homies.has(v.id) && !peds.react_state(v.id).is_some_and(|s| s.0) && (v.feet.y - me.y).abs() < 1.5 && (v.feet - me).length() < 60.0).min_by(|a, b| (a.feet - me).length().total_cmp(&(b.feet - me).length()));
                if let Some(v) = pick {
                    let mut d = Vec3::new(v.feet.x - me.x, 0.0, v.feet.z - me.z).try_normalize().unwrap_or(Vec3::Z);
                    if r == 3 && let Some(y) = peds.yaw36(v.id) { d = Vec3::new(y.sin(), 0.0, y.cos()); } // round 3: walk up from behind
                    let p = v.feet - d * 3.5;
                    player.place(Vec3::new(p.x, v.feet.y + 0.05, p.z), (-d.x).atan2(-d.z));
                    self.tgt113 = Some(v.id);
                    self.prev113 = None;
                    self.s113 = 1;
                    self.c113 = 0.0;
                    log::info!("grab113 live: r{r} approach ped {} ({}) at {:.2}, 3.5 m away", v.id, v.preset, v.feet);
                } else if at(0.5) {
                    log::info!("grab113 live: r{r} no ped to approach");
                }
            }
            1 => {
                let Some(v) = self.tgt113.and_then(view) else {
                    log::info!("grab113 live: r{r} target gone during the approach");
                    keys.remove(&KeyCode::KeyW);
                    self.s113 = 0;
                    self.c113 = 0.0;
                    return (None, false, false);
                };
                let d = v.feet - me;
                let hd = Vec3::new(d.x, 0.0, d.z).length();
                let spd = self.prev113.map_or(0.0, |p| Vec3::new(v.feet.x - p.x, 0.0, v.feet.z - p.z).length() / dt.max(1e-3));
                self.prev113 = Some(v.feet);
                let yaw = (-d.x).atan2(-d.z);
                player.set_facing(yaw);
                *CAM37.lock().unwrap() = Some(yaw.to_degrees());
                let press = if r == 4 { 3.0 } else { std::env::var("STILWATER_G113_PRESS").ok().and_then(|x| x.trim().parse::<f32>().ok()).unwrap_or(1.4) }; // round 4: press too far = whiff
                if hd <= press || c > 8.0 {
                    keys.remove(&KeyCode::KeyW);
                    self.s113 = 2;
                    self.c113 = 0.0;
                    ctrl = true;
                    self.yaw113 = yaw.to_degrees();
                    cap = shot("a_press");
                    log::info!("grab113 live: r{r} PRESS Ctrl at {hd:.2} m (ped {} speed {spd:.2} m/s, approach {c:.1} s)", v.id);
                } else {
                    keys.insert(KeyCode::KeyW);
                }
            }
            _ => {
                let hold = if r == 1 || r == 4 { 0.12 } else { 0.6 };
                ctrl = c < hold;
                let face = self.yaw113; // fixed base: the holder's body follows the camera (face_cam39)
                let walk = r == 0 && (2.5..4.5).contains(&c);
                *CAM37.lock().unwrap() = Some(if walk { face } else { face + 60.0 });
                if r == 0 {
                    if walk { keys.insert(KeyCode::KeyW); } // every frame (the key set is rebuilt from input)
                    if at(4.5) { keys.remove(&KeyCode::KeyW); }
                    if at(5.0) && holding() { QA_FIRE54.store(true, std::sync::atomic::Ordering::Relaxed); }
                    if (6.0..6.12).contains(&c) { ctrl = true; }
                }
                if r == 1 && at(3.0) && holding() { rmb = true; }
                if r == 2 && (3.0..3.6).contains(&c) { ctrl = true; }
                if r == 3 && (3.0..3.1).contains(&c) { ctrl = true; }
                let shots: &[(f32, &str)] = match r {
                    0 => &[(0.3, "b_grab1"), (0.8, "b_grab2"), (1.6, "b_grab3"), (2.3, "c_hold"), (3.8, "d_walk"), (5.1, "e_fire"), (6.4, "f_toss1"), (7.0, "f_toss2"), (8.0, "f_toss3"), (8.6, "g_kd1"), (9.2, "g_kd2"), (9.8, "g_kd3"), (10.4, "g_kd4"), (11.2, "g_kd5"), (12.2, "g_kd6")], // kd114: g_* = lie + get-up after the toss
                    1 => &[(0.3, "b_tap1"), (0.7, "b_tap2"), (1.2, "b_tap3"), (2.0, "b_tap4"), (3.5, "c_exec1"), (4.3, "c_exec2")],
                    2 => &[(0.8, "b_grab2"), (2.0, "c_hold"), (3.4, "d_rel1"), (3.9, "d_rel2"), (4.6, "d_rel3")],
                    3 => &[(0.2, "b_away1"), (0.5, "b_away2"), (0.9, "b_away3"), (1.6, "b_away4"), (2.5, "c_hold"), (3.5, "d_toss1"), (4.5, "d_toss2")],
                    _ => &[(0.15, "b_whiff1"), (0.4, "b_whiff2"), (0.8, "b_whiff3")],
                };
                for (s, n) in shots {
                    if at(*s) {
                        cap = shot(n);
                        log::info!("grab113 live: r{r} shot {n} c {c:.2} holding {} held {:?} player {:.2}", holding(), st(), me);
                    }
                }
                let end = match r { 0 => 12.5, 1 => 5.5, 4 => 2.0, _ => 6.0 }; // kd114: r0 9.0 -> 12.5 (get-up shots)
                if at(end) {
                    log::info!("grab113 live: r{r} END holding {} held {:?}", holding(), st());
                    keys.remove(&KeyCode::KeyW);
                    if let Some(id) = self.tgt113 { self.done113.push(id); }
                    self.r113 += 1;
                    self.s113 = 0;
                    self.c113 = 0.0;
                }
            }
        }
        (cap, ctrl, rmb)
    }

    /// sr2grab37: pick the nearest grabbable ped, freeze it (sr1polish58: STILWATER_HS58_PRESET=<substring> e.g. _F_ = only those presets) and stand 0.8 m from it facing it.
    fn place(&mut self, t: f32, player: &mut crate::player::Player, peds: &mut crate::peds::Peds, skip: Option<u64>) {
        let me_p = player.position();
        let v = peds.combat_view().into_iter().filter(|v| v.alive && Some(v.id) != skip && !peds.homies.has(v.id) && !peds.react_state(v.id).is_some_and(|s| s.0) && (v.feet.y - me_p.y).abs() < 1.5 && (!gang_live38() || crate::peds::gang_tag(&v.preset).is_some()) && std::env::var("STILWATER_HS58_PRESET").map_or(true, |f| v.preset.contains(f.trim()))).min_by(|a, b| (a.feet - me_p).length().total_cmp(&(b.feet - me_p).length()));
        match v {
            Some(v) => {
                peds.freeze(v.id, true);
                self.target = Some(v.id);
                self.stand_at(player, v.feet, me_p);
                log::info!("sr2grab36 live: t {t:.1} placed facing ped {} at {:.2} (frozen)", v.id, v.feet);
            }
            None => log::info!("sr2grab36 live: t {t:.1} no ped to grab"),
        }
    }

    /// sr2grab37: re-place the player next to the target's current feet (press frame).
    fn replace(&mut self, player: &mut crate::player::Player, peds: &mut crate::peds::Peds) {
        let Some(id) = self.target else { return };
        let me_p = player.position();
        if let Some(v) = peds.combat_view().into_iter().find(|v| v.id == id && v.alive) {
            self.stand_at(player, v.feet, me_p);
            log::info!("sr2grab36 live: re-placed at {:.2} m from ped {id}", (v.feet - player.position()).length());
        } else {
            log::info!("sr2grab36 live: target {id} gone before the press");
        }
    }

    fn stand_at(&self, player: &mut crate::player::Player, feet: Vec3, me_p: Vec3) {
        let d = Vec3::new(feet.x - me_p.x, 0.0, feet.z - me_p.z).try_normalize().unwrap_or(Vec3::Z);
        let p = feet - d * 0.8;
        player.place(Vec3::new(p.x, feet.y + 0.05, p.z), (-d.x).atan2(-d.z));
    }
}

// ============================================================================================
// sr2grab38: the retail SR2 human-shield clips (GML1_HS_* / GML1_MG_Grab_*, anims.vpp_pc)
// decoded by sr_anim::sr2_anim (sr2fmt37) and retargeted onto the SR1 bodies by bone name
// hash. A = holder (player), B = victim. Event frames (30 fps) from hs/Anim_Files.xtbl.common
// (codex cx5_sr2grab37_sr2_hs_blend). Cross-fade times are GUESSED (no retail blend time is
// serialized). STILWATER_HSANIM38=0 = the s36 SR1 placeholder poses.
// Data: extracted copies in _engine_scratch/s36/sr2/anims_all + s37/sr2/sr2_main_rig.rig_pc
// ($STILWATER_SR2_SCRATCH, ../_engine_scratch or $SR1_PACKFILES/../../_engine_scratch).
// ============================================================================================

/// sr2grab38: SR2 clips on (default) when the files are found.
pub(crate) fn hsanim38() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    on() && *ON.get_or_init(|| !std::env::var("STILWATER_HSANIM38").is_ok_and(|v| v.trim() == "0")) && lib38().is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub(crate) enum Hs38 {
    Grab,
    ToHs, // sr2_40: GML1_MG_ToHS (grab -> human-shield transition)
    #[default]
    Sd,
    Walk,
    WalkBck,
    WalkLft,
    WalkRgt,
    Run,
    RunBck,
    RunLft,
    RunRgt,
    Toss,
    Killd,
    KilldAk, // c54: GML1_HS_AK_Killd (rifles / SMGs)
    NckSnp,
    Dead,       // hostage55: GML1_HS_Dead (holder) / GML1_HS_Dead_B (victim)
    Rlease,     // hostage55: GML1_HS_Rlease_A / B
    Idle,       // hostage55: GML1_HS_SD_Idle_A / B (fidget while standing)
    GrabUnarmd, // hostage55: GML1_MG_Grab_Unarmd_A / B
    // grab113: SR2 grab whiff, grab from behind, quick throws (names VERIFIED in _engine_scratch/s36/sr2/anims_all)
    Fail,
    GrabAway,
    ThrwFrn,
    ThrwBck,
    ThrwLft,
    ThrwRgt,
    ThrwFrnAwy,
    ThrwBckAwy,
    ThrwLftAwy,
    ThrwRgtAwy,
}

impl Hs38 {
    /// (holder A, victim B) clip names.
    fn files(self) -> (&'static str, &'static str) {
        match self {
            Hs38::Grab => ("GML1_MG_Grab_A", "GML1_MG_Grab_B"),
            Hs38::ToHs => ("GML1_MG_ToHS_A", "GML1_MG_ToHS_B"), // sr2_40
            Hs38::Sd => ("GML1_HS_SD_A", "GML1_HS_SD_B"),
            Hs38::Walk => ("GML1_HS_Walk_A", "GML1_HS_Walk_B"),
            Hs38::WalkBck => ("GML1_HS_Walk_Bck_A", "GML1_HS_Walk_Bck_B"),
            Hs38::WalkLft => ("GML1_HS_Walk_Lft_A", "GML1_HS_Walk_Lft_B"),
            Hs38::WalkRgt => ("GML1_HS_Walk_Rgt_A", "GML1_HS_Walk_Rgt_B"),
            Hs38::Run => ("GML1_HS_Run_A", "GML1_HS_Run_B"),
            Hs38::RunBck => ("GML1_HS_Run_Bck_A", "GML1_HS_Run_Bck_B"),
            Hs38::RunLft => ("GML1_HS_Run_Lft_A", "GML1_HS_Run_Lft_B"),
            Hs38::RunRgt => ("GML1_HS_Run_Rgt_A", "GML1_HS_Run_Rgt_B"),
            Hs38::Toss => ("GML1_HS_Toss_A", "GML1_HS_Toss_B"),
            Hs38::Killd => ("GML1_HS_Killd_A", "GML1_HS_Killd_B"),
            Hs38::KilldAk => ("GML1_HS_AK_Killd_A", "GML1_HS_AK_Killd_B"), // c54
            Hs38::NckSnp => ("GML1_HS_NckSnp_A", "GML1_HS_NckSnp_B"),
            Hs38::Dead => ("GML1_HS_Dead", "GML1_HS_Dead_B"),
            Hs38::Rlease => ("GML1_HS_Rlease_A", "GML1_HS_Rlease_B"),
            Hs38::Idle => ("GML1_HS_SD_Idle_A", "GML1_HS_SD_Idle_B"),
            Hs38::GrabUnarmd => ("GML1_MG_Grab_Unarmd_A", "GML1_MG_Grab_Unarmd_B"),
            Hs38::Fail => if whiff141() { ("GML1_MG_Grab_Fail_B", "GML1_MG_Grab_Fail_A") } else { ("GML1_MG_Grab_Fail_A", "GML1_MG_Grab_Fail_B") }, // grab113; play141: attacker = _B (VERIFIED state table)
            Hs38::GrabAway => ("GML1_MG_Grab_Unarmd_Away_A", "GML1_MG_Grab_Unarmd_Away_B"),
            Hs38::ThrwFrn => ("GML1_MG_Thrw_Frn_A", "GML1_MG_Thrw_Frn_B"),
            Hs38::ThrwBck => ("GML1_MG_Thrw_Bck_A", "GML1_MG_Thrw_Bck_B"),
            Hs38::ThrwLft => ("GML1_MG_Thrw_Lft_A", "GML1_MG_Thrw_Lft_B"),
            Hs38::ThrwRgt => ("gml1_mg_thrw_rgt_a", "GML1_MG_Thrw_Rgt_B"),
            Hs38::ThrwFrnAwy => ("GML1_MG_Thrw_FrtAwy_A", "GML1_MG_Thrw_FrtAwy_B"),
            Hs38::ThrwBckAwy => ("GML1_MG_Thrw_BckAwy_A", "GML1_MG_Thrw_BckAwy_B"),
            Hs38::ThrwLftAwy => ("GML1_MG_Thrw_Lft_A", "GML1_MG_Thrw_LftAwy_B"),
            Hs38::ThrwRgtAwy => ("gml1_mg_thrw_rgt_a", "GML1_MG_Thrw_RgtAwy_B"),
        }
    }
    fn looping(self) -> bool {
        !matches!(self, Hs38::Grab | Hs38::ToHs | Hs38::Toss | Hs38::Killd | Hs38::KilldAk | Hs38::NckSnp | Hs38::Dead | Hs38::Rlease | Hs38::Idle | Hs38::GrabUnarmd) && self.loops113()
    }
    /// grab113: the new SR2 clips are all one-shot actions.
    fn loops113(self) -> bool {
        !matches!(self, Hs38::Fail | Hs38::GrabAway | Hs38::ThrwFrn | Hs38::ThrwBck | Hs38::ThrwLft | Hs38::ThrwRgt | Hs38::ThrwFrnAwy | Hs38::ThrwBckAwy | Hs38::ThrwLftAwy | Hs38::ThrwRgtAwy)
    }
}

/// hostage55: STILWATER_HOSTAGE55=0 = old (instant drop when shot dead, no release / fidgets).
pub(crate) fn hostage55() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    hsanim38() && *ON.get_or_init(|| !std::env::var("STILWATER_HOSTAGE55").is_ok_and(|v| v.trim() == "0"))
}
/// hostage55: SR2 Anim_Files.xtbl (VERIFIED): gml1_hs_dead_b 'human shield thrown end' frame 10 (victim goes
/// to the ragdoll), gml1_hs_rlease_a 'free move' frame 22 (30 fps).
const DEAD_RELEASE55: f32 = 10.0 / 30.0;
const RLEASE_FREE55: f32 = 22.0 / 30.0;
/// hostage55: Ctrl held this long while holding = release (a tap still throws). GUESSED (SR2 PC binding unknown).
const RELEASE_HOLD55: f32 = 0.4;
/// hostage55: seconds standing still before a HS_SD_Idle fidget (GUESSED, re-armed 5-9 s).
const IDLE_FIRST55: f32 = 3.0;
/// hostage55: victim (feet, yaw, neck/head/spine model-space points) this frame (contact diag).
static VIC55: Mutex<Option<(Vec3, f32, Vec<Vec3>)>> = Mutex::new(None);
static DIAG55: Mutex<f32> = Mutex::new(0.0);

/// polish56: STILWATER_HSARM56 - the holder's wrapping arm (the hand nearest the hostage's neck) is bent by 2-bone IK
/// (UpperArmTwist1 -> ForeTwist -> Hand, the chain bike55 RIDERIK55 uses on the SR1 rig) so the forearm lies across
/// the front of the hostage's throat with the wrist past the far side of the neck (SR2 HS clips wrap the arm round an
/// SR2 body; on the SR1 holder the arm pointed straight ahead). Weight 1 in the hold loops / idle, ramps in over
/// MG_ToHS, 0 in actions (toss, execute, dead, release), cross-faded with the clip blend. =0 = old.
pub(crate) fn hsarm56() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    hostage55() && *ON.get_or_init(|| !std::env::var("STILWATER_HSARM56").is_ok_and(|v| v.trim() == "0")) // polish57: DEFAULT ON (jobs 6701/6703 front A/B LOOKED), =0 old
}
/// polish56: victim (feet, yaw, neck model-space) this frame.
static VIC56: Mutex<Option<(Vec3, f32, Vec3)>> = Mutex::new(None);
/// gun165 WRAP165: victim (upper chest = Spine2, head) model-space points this frame.
static VIC165: Mutex<Option<(Vec3, Vec3)>> = Mutex::new(None);
/// gun165 WRAP165 (USER s165: the wrap-arm wrist landed at the hostage's chin, forearm through the face from some angles):
/// the wrist target is on the FRONT of the hostage's upper chest, past the far side of the sternum (forearm across the
/// chest / under the collarbones, hand at the far shoulder) instead of neck + 0.10 up. Offsets GUESSED (STILWATER_WRAP165_T
/// = "across fwd up" from the victim chest point, holder rig axes). =0 = old (polish57 neck target).
pub(crate) fn wrap165() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_WRAP165").is_ok_and(|v| v.trim() == "0"))
}
fn wrap165_off() -> Vec3 {
    static V: std::sync::OnceLock<Vec3> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        let v: Vec<f32> = std::env::var("STILWATER_WRAP165_T").ok().map(|s| s.split_whitespace().filter_map(|t| t.parse().ok()).collect()).unwrap_or_default();
        if v.len() == 3 { Vec3::new(v[0], v[1], v[2]) } else { Vec3::new(0.13, 0.16, 0.06) } // gun165: GUESSED, see wrap165()
    })
}
/// gun165: distance from point p to segment a-b.
fn seg_dist165(a: Vec3, b: Vec3, p: Vec3) -> f32 {
    let ab = b - a;
    let k = if ab.length_squared() > 1e-8 { ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
    (a + ab * k).distance(p)
}
/// polish56: chosen wrap arm (true = L chain) for the current hold.
static ARM56: Mutex<Option<bool>> = Mutex::new(None);

/// polish56: wrist target offset from the hostage's neck in holder rig axes: across the neck (towards the far
/// side), forward (in front of the throat), up. GUESSED, STILWATER_HSARM56_T="across fwd up" overrides.
fn arm56_off() -> Vec3 {
    static V: std::sync::OnceLock<Vec3> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        let v: Vec<f32> = std::env::var("STILWATER_HSARM56_T").ok().map(|s| s.split_whitespace().filter_map(|t| t.parse().ok()).collect()).unwrap_or_default();
        if v.len() == 3 { Vec3::new(v[0], v[1], v[2]) } else { Vec3::new(0.10, 0.09, 0.10) } // polish57: up -0.06 -> +0.10 (hand was on the chest/armpit, now on the throat; 0.18 = on the face)
    })
}

fn arm56_weight(c: Hs38, t: f32) -> f32 {
    match c {
        Hs38::Sd | Hs38::Walk | Hs38::WalkBck | Hs38::WalkLft | Hs38::WalkRgt | Hs38::Run | Hs38::RunBck | Hs38::RunLft | Hs38::RunRgt | Hs38::Idle => 1.0,
        Hs38::ToHs => { let u = (t / dur38(c.files().0)).clamp(0.0, 1.0); u * u * (3.0 - 2.0 * u) }
        _ => 0.0,
    }
}

/// polish56: rotate bone `root`'s subtree about `pivot` by `q` (global matrices).
fn rot_subtree56(rig: &sr_anim::Rig, g: &mut [Mat4], root: usize, pivot: Vec3, q: Quat) {
    let m = Mat4::from_translation(pivot) * Mat4::from_quat(q) * Mat4::from_translation(-pivot);
    for i in 0..g.len().min(rig.bones.len()) {
        let mut j = Some(i);
        while let Some(k) = j {
            if k == root { g[i] = m * g[i]; break; }
            j = rig.bones[k].parent;
        }
    }
}

/// polish56: arm-wrap IK. Returns (weight, wrist->target before, after, target distance from the shoulder).
fn arm_wrap56(player: &crate::player::Player, rig: &sr_anim::Rig, g: &mut [Mat4], an: &Anim38) -> Option<(f32, f32, f32, f32)> {
    let (vf, vy, neck) = (*VIC56.lock().unwrap())?;
    let wc = arm56_weight(an.cur, an.t);
    let w = if an.w < 1.0 { let k = an.w.clamp(0.0, 1.0); let k = k * k * (3.0 - 2.0 * k); arm56_weight(an.prev, an.prev_t) * (1.0 - k) + wc * k } else { wc };
    if w <= 1e-3 { return None; }
    let feet = player.position();
    let rh = Quat::from_rotation_y(ped_yaw(player.facing()));
    // victim neck -> world -> holder rig space (same mapping as contact55)
    let nw = vf + Quat::from_rotation_y(vy) * mx54(neck);
    let n = mx54(rh.inverse() * (nw - feet));
    let chain = |l: bool| { let p = if l { "L-" } else { "R-" }; Some((rig.find(&format!("{p}UpperArmTwist1"))?, rig.find(&format!("{p}ForeTwist"))?, rig.find(&format!("{p}Hand"))?)) };
    let left = {
        let mut a = ARM56.lock().unwrap();
        *a.get_or_insert_with(|| {
            let d = |l: bool| chain(l).and_then(|(_, _, c)| g.get(c)).map_or(f32::MAX, |m| m.w_axis.truncate().distance(n));
            let l = d(true) <= d(false);
            log::info!("polish56 arm: wrap arm {} (hand->neck L {:.3} R {:.3})", if l { "L" } else { "R" }, d(true), d(false));
            l
        })
    };
    let (ia, ib, ic) = chain(left)?;
    let (pa, pb, pc) = (g[ia].w_axis.truncate(), g[ib].w_axis.truncate(), g[ic].w_axis.truncate());
    let o = arm56_off();
    let across = if pa.x < n.x { 1.0 } else { -1.0 }; // from the arm's shoulder side across the neck
    let to_holder = |p: Vec3| mx54(rh.inverse() * (vf + Quat::from_rotation_y(vy) * mx54(p) - feet)); // gun165: victim model -> holder rig
    let vic165 = *VIC165.lock().unwrap();
    let t_full = match vic165.filter(|_| wrap165()) {
        Some((c, _)) => { let c = to_holder(c); let o = wrap165_off(); c + Vec3::new(across * o.x, o.z, o.y) } // gun165 WRAP165: across the upper chest
        None => n + Vec3::new(across * o.x, o.z, o.y),
    };
    let t = pc.lerp(t_full, w);
    let pre = pc.distance(t_full);
    let (la, lb) = ((pb - pa).length(), (pc - pb).length());
    if la < 1e-3 || lb < 1e-3 { return None; }
    let d = (t - pa).length().clamp((la - lb).abs() + 1e-3, la + lb - 1e-3);
    let (u, v) = ((pa - pb) / la, (pc - pb) / lb);
    let cur = u.dot(v).clamp(-1.0, 1.0).acos();
    let want = ((la * la + lb * lb - d * d) / (2.0 * la * lb)).clamp(-1.0, 1.0).acos();
    let axis = u.cross(v);
    let qb = if axis.length() > 1e-4 { Quat::from_axis_angle(axis.normalize(), want - cur) } else { Quat::IDENTITY };
    rot_subtree56(rig, g, ib, pb, qb);
    let pc2 = g[ic].w_axis.truncate();
    let (from, to) = ((pc2 - pa).normalize_or_zero(), (t - pa).normalize_or_zero());
    let qa = if from.length() > 0.5 && to.length() > 0.5 { Quat::from_rotation_arc(from, to) } else { Quat::IDENTITY };
    rot_subtree56(rig, g, ia, pa, qa);
    if std::env::var("STILWATER_WRAP165_LOG").is_ok_and(|v| v.trim() == "1") && let Some((c, hd)) = vic165 { // gun165: forearm vs hostage face
        thread_local! { static K: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; }
        if K.with(|k| { let n = k.get() + 1; k.set(n % 20); n % 20 == 0 }) {
            let (e, wr) = (g[ib].w_axis.truncate(), g[ic].w_axis.truncate());
            let (hd, c) = (to_holder(hd), to_holder(c));
            log::info!("wrap165: on {} {:?} w {w:.2} forearm->head centre {:.3} m, wrist->head {:.3} m, wrist->chest {:.3} m, wrist-target {:.3} m, elbow y-chest {:.3} wrist y-chest {:.3}",
                wrap165(), an.cur, seg_dist165(e, wr, hd), wr.distance(hd), wr.distance(c), wr.distance(t_full), e.y - c.y, wr.y - c.y);
        }
    }
    Some((w, pre, g[ic].w_axis.truncate().distance(t_full), pa.distance(t_full)))
}

/// hostage55: holder hand -> victim neck/head/spine gap (m) and its holder-local offset (rig axes).
fn contact55(player: &crate::player::Player, rig: &sr_anim::Rig, g: &[Mat4]) -> Option<(f32, Vec3)> {
    let (vf, vy, pts) = VIC55.lock().unwrap().clone()?;
    let feet = player.position();
    let hy = ped_yaw(player.facing());
    let rh = Quat::from_rotation_y(hy);
    let rv = Quat::from_rotation_y(vy);
    let hands: Vec<Vec3> = rig.bones.iter().enumerate().filter(|(_, b)| b.name.to_lowercase().contains("hand")).filter_map(|(i, _)| g.get(i).map(|m| feet + rh * mx54(m.w_axis.truncate()))).collect();
    let mut best: Option<(f32, Vec3)> = None;
    for h in &hands {
        for p in &pts {
            let w = vf + rv * mx54(*p);
            let d = w - *h;
            if best.is_none_or(|b| d.length() < b.0) {
                best = Some((d.length(), mx54(rh.inverse() * d)));
            }
        }
    }
    best
}

/// hostage55: holder clip still playing after the victim was let go (clip, time).
static TAIL55: Mutex<Option<(Hs38, f32)>> = Mutex::new(None);
/// hostage55: harness: kill the hostage by gunfire now.
static KILL55: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Victim-only flinch clips (front, back, left, right of the incoming shot, holder space).
const FLINCH38: [&str; 4] = ["GML1_HS_Flnch_Frn", "GML1_HS_Flnch_Bck", "GML1_HS_Flnch_Lft", "GML1_HS_Flnch_Rgt"];
/// GUESSED engine cross-fade between hold loops / into and out of actions (s).
const FADE38: f32 = 0.15;
/// GUESSED flinch fade in/out (s).
const FLINCH_FADE38: f32 = 0.08;

struct Lib38 {
    rig2: sr_anim::Rig,
    anims: std::path::PathBuf,
    vpp53: Option<std::path::PathBuf>, // inst53: Some = clips from the SR2 install's anims.vpp_pc (no dev scratch)
    cache: Mutex<std::collections::HashMap<(u64, &'static str), Option<std::sync::Arc<sr_anim::Anim>>>>,
}

fn lib38() -> Option<&'static Lib38> {
    static LIB: std::sync::OnceLock<Option<Lib38>> = std::sync::OnceLock::new();
    LIB.get_or_init(|| {
        let mut roots: Vec<std::path::PathBuf> = Vec::new();
        if let Some(d) = std::env::var_os("STILWATER_SR2_SCRATCH") {
            roots.push(d.into());
        }
        roots.push("../_engine_scratch".into());
        roots.push("_engine_scratch".into());
        if let Some(p) = std::env::var_os("SR1_PACKFILES") {
            roots.push(std::path::PathBuf::from(p).join("../../_engine_scratch"));
        }
        if let Ok(exe) = std::env::current_exe() {
            for up in exe.ancestors().skip(1).take(5) {
                roots.push(up.join("_engine_scratch"));
            }
        }
        for r in roots {
            let anims = r.join("s36/sr2/anims_all");
            let rig = r.join("s37/sr2/sr2_main_rig.rig_pc");
            if !anims.join("GML1_HS_SD_A.anim_pc").is_file() {
                continue;
            }
            match std::fs::read(&rig).map_err(|e| e.to_string()).and_then(|d| sr_anim::sr2_anim::parse_sr2_rig(&d).map_err(|e| e.to_string())) {
                Ok(rig2) => {
                    log::info!("sr2grab38: SR2 human-shield clips from {} ({} SR2 bones)", anims.display(), rig2.bones.len());
                    return Some(Lib38 { rig2, anims, vpp53: None, cache: Mutex::new(Default::default()) });
                }
                Err(e) => log::warn!("sr2grab38: SR2 rig {}: {e}", rig.display()),
            }
        }
        // inst53: installed game (no _engine_scratch): clips from the SR2 install's anims.vpp_pc, rig via sr2_peds::load_rig2
        if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install()
            && let Some(rig2) = crate::sr2_peds::load_rig2()
        {
            let vpp = dir.join("anims.vpp_pc");
            if sr_formats::sr2_vpp::Sr2Vpp::open(&vpp).is_ok_and(|v| v.find("GML1_HS_SD_A.anim_pc").or_else(|| v.find("gml1_hs_sd_a.anim_pc")).is_some()) {
                log::info!("sr2grab38: SR2 human-shield clips from install {} ({} SR2 bones)", vpp.display(), rig2.bones.len());
                return Some(Lib38 { rig2, anims: std::path::PathBuf::new(), vpp53: Some(vpp), cache: Mutex::new(Default::default()) });
            }
        }
        log::warn!("sr2grab38: SR2 clips not found - SR1 placeholder poses");
        None
    })
    .as_ref()
}

fn rig_key38(rig: &sr_anim::Rig) -> u64 {
    rig.bones.iter().fold(rig.bones.len() as u64, |h, b| h.wrapping_mul(0x100000001b3) ^ b.name_hash as u64)
}

/// The SR2 clip `name` retargeted onto `rig` (cached per rig).
pub(crate) fn clip38(name: &'static str, rig: &sr_anim::Rig) -> Option<std::sync::Arc<sr_anim::Anim>> {
    let lib = lib38()?;
    let key = (rig_key38(rig), name);
    if let Some(c) = lib.cache.lock().unwrap().get(&key) {
        return c.clone();
    }
    let path = lib.anims.join(format!("{name}.anim_pc"));
    let bytes = match &lib.vpp53 { // inst53: install archive source
        Some(vpp) => sr_formats::sr2_vpp::Sr2Vpp::open(vpp).map_err(|e| e.to_string()).and_then(|v| {
            let f = format!("{name}.anim_pc");
            let e = v.find(&f).or_else(|| v.find(&f.to_ascii_lowercase())).ok_or_else(|| format!("{f} not in anims.vpp_pc"))?;
            v.read(e).map_err(|e| e.to_string())
        }),
        None => std::fs::read(&path).map_err(|e| e.to_string()),
    };
    let clip = match bytes.and_then(|d| sr_anim::sr2_anim::Sr2Anim::parse(&d).map_err(|e| e.to_string())) {
        Ok(a) => {
            let (c, mapped) = a.to_sr1(&lib.rig2, rig);
            log::info!("sr2grab38: clip {name}: {} ticks, {mapped}/{} tracks on the SR1 rig ({} bones), root motion {:.2} rot {:.3}", a.ticks, a.tracks.len(), rig.bones.len(), a.root_motion_translation, a.root_motion_rotation);
            Some(std::sync::Arc::new(c))
        }
        Err(e) => {
            log::warn!("sr2grab38: clip {name}: {e}");
            None
        }
    };
    lib.cache.lock().unwrap().insert(key, clip.clone());
    clip
}

/// Animation clock of the held pair (shared by holder and victim).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Anim38 {
    cur: Hs38,
    /// Clip time (s) of `cur`; loops wrap.
    t: f32,
    prev: Hs38,
    prev_t: f32,
    /// Weight of `cur` (1 = no fade running).
    w: f32,
    /// Victim flinch (FLINCH38 index, time).
    flinch: Option<(usize, f32)>,
}

fn dur38(name: &'static str) -> f32 {
    lib38().and_then(|l| clip38(name, &l.rig2)).map(|c| c.duration()).unwrap_or(1.0).max(0.05)
}

/// Grab phase length: the whole SR2 'hs grab front' clip GML1_MG_Grab_A (86 ticks) with the
/// clips, else the s36 0.45 s.
fn grab_seconds38() -> f32 {
    if hsanim38() { dur38(Hs38::Grab.files().0) + if entry40() { dur38(Hs38::ToHs.files().0) } else { 0.0 } } else { GRAB_SECONDS }
}

/// sr2_40: SR2 entry sequence. MG_Grab_A/B (1.433 s) then MG_ToHS_A/B (1.267 s, codex s25-sr2_hs_blend:
/// 'on entry select MG_Grab_A/B followed by MG_ToHS_A/B'); the victim starts at Grab_Offsets.Melee_Grab
/// (-0.021,0,0.864) facing the holder and spins (+180 deg yaw) into HS_Stand. Placement curve MEASURED by
/// hand-neck contact fit (test hs40_entry_probe, job motion12_4055: u=0 at k 0.075-0.15, u 0->1 over
/// k 0.15-0.325, mean hand-neck 0.10-0.16 m; the other spin direction 0.23-0.32 m) and VERIFIED by the
/// clip root motions: Grab_A rm (0.145,0,0.116) - R(180) Grab_B rm (-0.080,0,0.218) = (0.065,0,0.334) =
/// Melee_Grab - HS_Stand exactly. ToHS: best contact at the HS slot all through (0.04-0.25 m).
/// STILWATER_HSENTRY40=0 = old (0.45 s lerp from where the ped stood, no ToHS).
pub(crate) fn entry40() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    hsanim38() && *ON.get_or_init(|| !std::env::var("STILWATER_HSENTRY40").is_ok_and(|v| v.trim() == "0"))
}
/// Grab_Offsets.Melee_Grab (SR2 gameplay_constants.xtbl).
const MELEE_OFFSET40: Vec3 = Vec3::new(-0.021, 0.0, 0.864);

/// sr2_40: victim (feet, yaw) during Phase::Grab at time `t` (see entry40).
fn entry_place40(t: f32, from: Vec3, from_yaw: f32, feet: Vec3, to_yaw: f32) -> (Vec3, f32) {
    let k = t / dur38(Hs38::Grab.files().0);
    let rot = Quat::from_rotation_y(to_yaw);
    let melee = (feet + rot * mx54(MELEE_OFFSET40), to_yaw + std::f32::consts::PI); // c54
    if k < 0.075 {
        // reach: from where the ped stood to the Melee_Grab spot (GUESSED smoothstep; retail snap unknown)
        let a = (k / 0.075).clamp(0.0, 1.0);
        let a = a * a * (3.0 - 2.0 * a);
        return (from.lerp(melee.0, a), lerp_angle(from_yaw, melee.1, a));
    }
    let u = ((k - 0.15) / 0.175).clamp(0.0, 1.0);
    let u = u * u * (3.0 - 2.0 * u);
    (feet + rot * mx54(MELEE_OFFSET40.lerp(hs_offset55(), u)), to_yaw + std::f32::consts::PI * (1.0 - u)) // c54
}

/// Throw: the victim is let go into the ragdoll at GML1_HS_Toss_B 'human shield thrown end'
/// (frame 34 at 30 fps) with the clips, else the s36 0.35 s.
fn throw_release38() -> f32 {
    // c54: GML1_HS_Toss_B carries the whole throw (pelvis up to 1.86 m at mid-clip, lands flat at
    // 0.03 m at the end, 9.18 m root motion): let it play out, then the ragdoll only settles.
    // Releasing at f34 + a car-hit launch made the hostage fly twice (s38-s53).
    if hsanim38() && hsfix54() { dur38(Hs38::Toss.files().1).max(34.0 / 30.0) } else if hsanim38() { 34.0 / 30.0 } else { THROW_RELEASE }
}

/// Victim flinch for a shot from `from` (direction in holder space, Hold only).
fn flinch38(h: &mut Shared, from: Vec3, fwd: Vec3) {
    if !hsanim38() || h.phase != Phase::Hold {
        return;
    }
    let right = Vec3::new(-fwd.z, 0.0, fwd.x);
    let d = from - h.feet;
    let (f, r) = (d.dot(fwd), d.dot(right));
    let i = if f.abs() >= r.abs() { if f >= 0.0 { 0 } else { 1 } } else if r >= 0.0 { 3 } else { 2 };
    h.anim.flinch = Some((i, 0.0));
}

/// Blend two model-space poses (per bone TRS, w = weight of `b`).
fn blend38(a: &[Mat4], b: &[Mat4], w: f32) -> Vec<Mat4> {
    if a.len() != b.len() || w >= 1.0 {
        return b.to_vec();
    }
    a.iter()
        .zip(b)
        .map(|(x, y)| {
            let (sx, rx, tx) = x.to_scale_rotation_translation();
            let (sy, ry, ty) = y.to_scale_rotation_translation();
            Mat4::from_scale_rotation_translation(sx.lerp(sy, w), rx.slerp(ry, w), tx.lerp(ty, w))
        })
        .collect()
}

fn sample38(c: Hs38, t: f32, victim: bool, rig: &sr_anim::Rig) -> Option<Vec<Mat4>> {
    let (a, b) = c.files();
    let clip = clip38(if victim { b } else { a }, rig)?;
    let d = clip.duration().max(0.05);
    let t = if c.looping() { t.rem_euclid(d) } else { t.min(d) };
    Some(clip.sample(rig, t))
}

/// The pair's pose for one side this frame (None = clips missing).
fn pose38(an: &Anim38, victim: bool, rig: &sr_anim::Rig) -> Option<Vec<Mat4>> {
    let mut g = sample38(an.cur, an.t, victim, rig)?;
    if an.w < 1.0 && let Some(p) = sample38(an.prev, an.prev_t, victim, rig) {
        let w = an.w.clamp(0.0, 1.0);
        g = blend38(&p, &g, w * w * (3.0 - 2.0 * w));
    }
    if victim && let Some((i, t)) = an.flinch && let Some(c) = clip38(FLINCH38[i], rig) {
        let d = c.duration().max(0.05);
        let w = (t / FLINCH_FADE38).min((d - t) / FLINCH_FADE38).clamp(0.0, 1.0);
        if w > 0.0 {
            g = blend38(&g, &c.sample(rig, t.min(d)), w);
        }
    }
    Some(g)
}

impl Anim38 {
    fn start(c: Hs38) -> Self {
        Anim38 { cur: c, t: 0.0, prev: c, prev_t: 0.0, w: 1.0, flinch: None }
    }
    /// Switch to `c` (from 0 for actions; loops keep the normalised phase).
    fn go(&mut self, c: Hs38) {
        if c == self.cur {
            return;
        }
        let ph = self.t / dur38(self.cur.files().0);
        self.prev = self.cur;
        self.prev_t = self.t;
        self.cur = c;
        self.t = if c.looping() && self.prev.looping() { ph.fract() * dur38(c.files().0) } else { 0.0 };
        self.w = 0.0;
    }
    fn step(&mut self, dt: f32, rate: f32) {
        self.t += dt * rate;
        self.prev_t += dt * rate;
        self.w = (self.w + dt / FADE38).min(1.0);
        if let Some((i, t)) = self.flinch.as_mut() {
            *t += dt;
            if *t >= dur38(FLINCH38[*i]) {
                self.flinch = None;
            }
        }
    }
}

/// Hold-loop choice from the player's horizontal velocity in his own frame. Speeds: SR2
/// GML1_HS_Walk_A 1.09 m/s, GML1_HS_Run_A 3.5 m/s (header root motion); threshold GUESSED.
fn loco38(vel: Vec3, facing: f32, cur: Hs38) -> (Hs38, f32) {
    let fwd = Vec3::new(-facing.sin(), 0.0, -facing.cos());
    let right = Vec3::new(facing.cos(), 0.0, -facing.sin());
    let v = Vec3::new(vel.x, 0.0, vel.z);
    let s = v.length();
    if s < if cur == Hs38::Sd { 0.3 } else { 0.2 } {
        return (Hs38::Sd, 1.0);
    }
    let (f, r) = (v.dot(fwd), v.dot(right));
    // Hysteresis: keep the current axis / gait unless the other one clearly wins (GUESSED 25%, 0.3 m/s).
    let side_now = matches!(cur, Hs38::WalkLft | Hs38::WalkRgt | Hs38::RunLft | Hs38::RunRgt);
    let run_now = matches!(cur, Hs38::Run | Hs38::RunBck | Hs38::RunLft | Hs38::RunRgt);
    let run = if run_now { s > 1.9 } else { s > 2.5 };
    let fore = if side_now { f.abs() > r.abs() * 1.25 } else { f.abs() * 1.25 >= r.abs() };
    let c = if fore {
        match (f >= 0.0, run) {
            (true, false) => Hs38::Walk,
            (true, true) => Hs38::Run,
            (false, false) => Hs38::WalkBck,
            (false, true) => Hs38::RunBck,
        }
    } else {
        match (r >= 0.0, run) {
            (true, false) => Hs38::WalkRgt,
            (true, true) => Hs38::RunRgt,
            (false, false) => Hs38::WalkLft,
            (false, true) => Hs38::RunLft,
        }
    };
    // Play rate follows the ground speed so the feet do not slide (GUESSED clamp).
    let clip_speed = if run { 3.5 } else { 1.09 };
    (c, (s / clip_speed).clamp(0.6, 1.4))
}

/// c54: hs38 harness trigger pull (app.rs ORs it into LMB).
pub(crate) static QA_FIRE54: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// c54: SR2 weapon group of the held gun for the HS fire / reload clips:
/// 0 pistol (PS), 1 rifle / SMG (AK), 2 shotgun (SG), 3 sawed-off (SO), 4 rocket launcher (RL).
pub(crate) fn weapon_class54(name: &str) -> u8 {
    let n = name.to_ascii_lowercase();
    let has = |k: &[&str]| k.iter().any(|x| n.contains(x));
    if has(&["sawed", "sawn", "sawoff"]) { 3 }
    else if has(&["shotgun", "spas", "12g", "gauge"]) { 2 }
    else if has(&["rpg", "rocket", "launcher", "grenade_l"]) { 4 }
    else if has(&["ak", "m16", "rifle", "mp5", "tec", "mac", "uzi", "smg", "k6", "sniper", "mini", "assault", "vice", "ar15", "ar50"]) && !has(&["glock", "pistol", "magnum", "revolver", "desert"]) { 1 }
    else { 0 }
}
fn fire_clip54(c: u8) -> &'static str {
    match c { 1 => "GML1_HS_AK_Fire", 2 => "GML1_HS_SG_Fire", 3 => "GML1_HS_SO_Fire", 4 => "GML1_HS_RL_Fire", _ => "GML1_HS_PS_Fire" }
}
fn reload_clip54(c: u8) -> &'static str {
    match c { 1 => "GML1_HS_AK_Rload", 2 | 3 => "GML1_HS_SG_Rload", _ => "GML1_HS_PS_Rload" }
}
#[derive(Clone, Copy, Default)]
struct Layer54 { class: u8, fire_t: f32, fire_w: f32, reload_t: f32, reload_w: f32, reload_k: f32 }
static LAYER54: Mutex<Layer54> = Mutex::new(Layer54 { class: 0, fire_t: 0.0, fire_w: 0.0, reload_t: 0.0, reload_w: 0.0, reload_k: 0.0 });

/// c54 app.rs hook (after combat.update, before player_pose38): firing / reloading state of the
/// held gun -> SR2 GML1_HS_<group>_Fire / _Rload upper-body layer on the holder (fade GUESSED).
pub(crate) fn note_combat54(c: &crate::combat::Combat, dt: f32) {
    if !hsfix54() { return; }
    let mut l = LAYER54.lock().unwrap();
    if held_id().is_none() { *l = Layer54::default(); return; }
    let ctl = &c.ctl;
    l.class = ctl.inventory.current().map_or(0, |w| weapon_class54(&w.state.weapon.name));
    let firing = ctl.action == crate::combat::ActionState::Fire;
    let reloading = ctl.action == crate::combat::ActionState::Reload;
    if firing { l.fire_t = ctl.action_time; }
    l.fire_w = if firing { (l.fire_w + dt / 0.05).min(1.0) } else { (l.fire_w - dt / 0.12).max(0.0) };
    if reloading { l.reload_k = (ctl.action_time / ctl.reload_seconds.max(0.05)).clamp(0.0, 1.0); }
    l.reload_w = if reloading { (l.reload_w + dt / 0.12).min(1.0) } else { (l.reload_w - dt / 0.15).max(0.0) };
}

/// app.rs hook (after combat.update): the holder's body plays the A side of the pair.
pub(crate) fn player_pose38(player: &crate::player::Player, entities: &mut crate::entities::Entities) {
    // The player can enter water after the grab state updated this frame.
    if player.swimming() || !hsanim38() {
        return;
    }
    let Some(body) = entities.player_body() else { return };
    let rig = &body.ch.rig;
    let Some(h) = held() else {
        // hostage55: holder tail clip after the victim was let go
        if hostage55() && let Some((c, t)) = *TAIL55.lock().unwrap() && let Some(mut g) = sample38(c, t, false, rig) {
            // play141: whiff fades in from / out to the locomotion pose (was a hard snap both ways)
            if whiff141() && c == Hs38::Fail && let Some(base) = entities.player_global() && base.len() == g.len() {
                let end = dur38(c.files().0);
                let w = (t / WHIFF_FADE_IN141).min((end - t) / WHIFF_FADE_OUT141).clamp(0.0, 1.0);
                if w < 1.0 { let base = base.to_vec(); g = blend38(&base, &g, w * w * (3.0 - 2.0 * w)); }
            }
            let model = entities.player_model();
            entities.override_player_pose(&g, model);
        }
        return;
    };
    if let Some(mut g) = pose38(&h.anim, false, rig) {
        // c54: fire / reload layer only during the hold loops (actions own the whole body)
        if hsfix54() && h.phase == Phase::Hold && !matches!(h.anim.cur, Hs38::Toss | Hs38::Killd | Hs38::KilldAk | Hs38::NckSnp) {
            let l = *LAYER54.lock().unwrap();
            let mask = crate::combat::upper_mask33(rig);
            if l.reload_w > 0.0 && let Some(a) = clip38(reload_clip54(l.class), rig) {
                g = crate::combat::layer_upper33(rig, &g, &a, l.reload_k * a.duration(), &mask, l.reload_w);
            } else if l.fire_w > 0.0 && let Some(a) = clip38(fire_clip54(l.class), rig).or_else(|| clip38("GML1_HS_PS_Fire", rig)) {
                g = crate::combat::layer_upper33(rig, &g, &a, l.fire_t.min(a.duration()), &mask, l.fire_w);
            }
        }
        let mut arm56 = None;
        if hsarm56() && h.phase == Phase::Hold {
            arm56 = arm_wrap56(player, rig, &mut g, &h.anim);
        } else {
            *ARM56.lock().unwrap() = None;
        }
        if hostage55() && std::env::var("STILWATER_HS55_DIAG").is_ok_and(|v| v.trim() == "1") {
            let mut t = DIAG55.lock().unwrap();
            *t += 1.0;
            if *t >= 15.0 {
                *t = 0.0;
                if let Some((d, off)) = contact55(player, rig, &g) {
                    log::info!("hostage55 contact: {:?} t {:.2} hand->victim neck/head/spine {d:.3} m, holder-rig offset {off:.3?}", h.anim.cur, h.anim.t);
                    if let Some((w, pre, post, reach)) = arm56 { log::info!("polish56 arm: {:?} w {w:.2} wrist->target before {pre:.3} m after {post:.3} m (target {reach:.3} m from the shoulder)", h.anim.cur); }
                }
            }
        }
        let model = entities.player_model();
        entities.override_player_pose(&g, model);
    }
}

#[cfg(test)]
mod tests38 {
    use super::*;
    /// sr2grab38: data probe - where the A / B roots and pelvis are over each clip.
    #[test]
    #[ignore = "needs Saints Row 2 animations unpacked into _engine_scratch"]
    fn hs38_clip_probe() {
        unsafe { std::env::set_var("STILWATER_SR2_SCRATCH", concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch")) };
        let root = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch"));
        let sr1 = sr_anim::Rig::parse(&std::fs::read(root.join("s37/sr2/gml1.rig_xbox2")).unwrap()).unwrap();
        assert!(lib38().is_some());
        let pel = sr1.find("Pelvis").or_else(|| sr1.find("pelvis")).unwrap_or(1);
        let head = sr1.find("Head").or_else(|| sr1.find("head")).unwrap_or(0);
        eprintln!("sr2grab38 probe: sr1 bones {} pelvis {pel} head {head} root off {:?} pelvis off {:?}", sr1.bones.len(), sr1.bones[0].local_offset, sr1.bones[pel].local_offset);
        let l = lib38().unwrap();
        for b in [0usize, 1] { eprintln!("sr2grab38 probe: sr2 bone {b} {} off {:?}", l.rig2.bones[b].name, l.rig2.bones[b].local_offset); }
        for c in [Hs38::Grab, Hs38::Sd, Hs38::Walk, Hs38::Run, Hs38::WalkLft, Hs38::Toss, Hs38::Killd, Hs38::NckSnp] {
            for (side, name) in [("A", c.files().0), ("B", c.files().1)] {
                let clip = clip38(name, &sr1).unwrap();
                let d = clip.duration();
                let mut line = format!("{name} {side} dur {d:.3} rm {:?}:", clip.root_motion_translation);
                for k in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
                    let g = clip.sample(&sr1, d * k);
                    let r = g[0].w_axis.truncate();
                    let p = g[pel].w_axis.truncate();
                    let hd = g[head].w_axis.truncate();
                    line += &format!(" | {k}: root {:.2} {:.2} {:.2} pel {:.2} {:.2} {:.2} head {:.2} {:.2} {:.2}", r.x, r.y, r.z, p.x, p.y, p.z, hd.x, hd.y, hd.z);
                }
                eprintln!("sr2grab38 probe: {line}");
            }
        }
        for f in FLINCH38 { assert!(clip38(f, &sr1).is_some(), "{f}"); }
    }

    /// sr2grab38: gangs hold fire only for their own member (and not once he is thrown).
    /// grab113: every new SR2 clip loads on the SR1 rig, B root motion = the thrw113 table (sr2_combat Throw67).
    #[test]
    #[ignore = "needs Saints Row 2 animations unpacked into _engine_scratch"]
    fn grab113_clips() {
        unsafe { std::env::set_var("STILWATER_SR2_SCRATCH", concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch")) };
        let root = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch"));
        let sr1 = sr_anim::Rig::parse(&std::fs::read(root.join("s37/sr2/gml1.rig_xbox2")).unwrap()).unwrap();
        assert!(lib38().is_some());
        for c in [Hs38::Fail, Hs38::GrabAway] {
            for n in [c.files().0, c.files().1] {
                let a = clip38(n, &sr1).unwrap_or_else(|| panic!("{n} missing"));
                eprintln!("grab113 clip {n}: {:.3} s rm {:.3}", a.duration(), a.root_motion_translation);
            }
        }
        for away in [false, true] {
            for dir in 0..4u8 {
                let (c, free, end, rm, _rot) = thrw113(away, dir);
                let a = clip38(c.files().0, &sr1).unwrap_or_else(|| panic!("{} missing", c.files().0));
                let b = clip38(c.files().1, &sr1).unwrap_or_else(|| panic!("{} missing", c.files().1));
                eprintln!("grab113 {c:?}: A {:.3} s (free {:.3}) B {:.3} s (end {:.3}) B rm {:.3} table {rm:.3}", a.duration(), free / 30.0, b.duration(), end / 30.0, b.root_motion_translation);
                assert!((b.root_motion_translation - rm).length() < 0.05, "{c:?} rm");
                assert!(!c.looping());
            }
        }
    }

    #[test]
    fn hs38_gang_hold_only_own_member() {
        let sh = |phase| Shared { id: 7, phase, t: 0.0, from: Vec3::ZERO, from_yaw: 0.0, feet: Vec3::ZERO, anim: Anim38::default(), pull: 0.0, rm_cap: 99.0, yaw: 0.0, away113: false, qt113: None };
        *HELD.lock().unwrap() = Some(sh(Phase::Hold));
        GANG38.store(crate::peds::gang_tag("VK_X_M_Thug1-01").unwrap(), std::sync::atomic::Ordering::Relaxed);
        assert!(gang_hold38("VK_X_M_Thug2-02@123"));
        assert!(!gang_hold38("LC_X_M_Thug1-01"));
        assert!(!gang_hold38("PD_X_M_Construction-01"));
        *HELD.lock().unwrap() = Some(sh(Phase::Throw));
        assert!(!gang_hold38("VK_X_M_Thug2-02"));
        GANG38.store(0, std::sync::atomic::Ordering::Relaxed);
        *HELD.lock().unwrap() = Some(sh(Phase::Hold));
        assert!(!gang_hold38("VK_X_M_Thug2-02"));
        *HELD.lock().unwrap() = None;
    }

    /// sr2_39: retarget probe - the same pair contact on the SR1 64-bone rig (gml1) + rig diff.
    #[test]
    #[ignore = "needs Saints Row 2 animations unpacked into _engine_scratch"]
    fn hs39_retarget_probe() {
        unsafe { std::env::set_var("STILWATER_SR2_SCRATCH", concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch")) };
        let root = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch"));
        let r1 = sr_anim::Rig::parse(&std::fs::read(root.join("s37/sr2/gml1.rig_xbox2")).unwrap()).unwrap();
        let l = lib38().unwrap();
        let r2 = &l.rig2;
        let pn = |r: &sr_anim::Rig, i: usize| r.bones[i].parent.map(|p| r.bones[p].name.clone()).unwrap_or_default();
        for (i, b) in r1.bones.iter().enumerate() {
            let j = r2.bones.iter().position(|c| c.name_hash == b.name_hash);
            let same_parent = j.map(|j| pn(r2, j) == pn(&r1, i));
            eprintln!("sr2_39 rig: sr1 {i} {} parent {} off {:.3?} | sr2 {:?} parent {} off {:.3?} same_parent {:?}", b.name, pn(&r1, i), b.local_offset, j, j.map(|j| pn(r2, j)).unwrap_or_default(), j.map(|j| r2.bones[j].local_offset), same_parent);
        }
        let names: Vec<String> = r1.bones.iter().map(|b| b.name.to_lowercase()).collect();
        let find = |pat: &str| names.iter().enumerate().filter(|(_, n)| n.contains(pat)).map(|(i, _)| i).collect::<Vec<_>>();
        let hands = find("hand");
        let mut tgt = find("head"); tgt.extend(find("neck")); tgt.extend(find("spine"));
        for c in [Hs38::Sd, Hs38::Walk, Hs38::NckSnp, Hs38::Killd] {
            let (a, b) = (clip38(c.files().0, &r1).unwrap(), clip38(c.files().1, &r1).unwrap());
            for k in [0.0f32, 0.25] {
                let ga = a.sample(&r1, a.duration() * k);
                let gb = b.sample(&r1, b.duration() * k);
                let best = hands.iter().flat_map(|&h| tgt.iter().map(move |&t| (h, t))).map(|(h, t)| (((ga[h].w_axis.truncate()) - (HS_OFFSET + gb[t].w_axis.truncate())).length(), h, t)).min_by(|x, y| x.0.total_cmp(&y.0)).unwrap();
                let hd = find("head")[0];
                let (ah, bh) = (ga[hd].w_axis.truncate(), HS_OFFSET + gb[hd].w_axis.truncate());
                let lh = ga[find("hand")[0]].w_axis.truncate();
                eprintln!("sr2_39 retarget: {c:?} k {k}: best {:.2} {}-{} | headA {:.2?} headB {:.2?} hand0 {:.2?}", best.0, names[best.1], names[best.2], ah, bh, lh);
            }
        }
    }

    /// sr2_39: pair contact probe on the native SR2 rig (both bodies sr2_main_rig): where the
    /// holder's hands are vs the victim's head / neck / spine with the victim root at the
    /// Grab_Offsets slot (and variants), per clip and time. Proves the slot convention.
    #[test]
    fn hs39_contact_probe() {
        unsafe { std::env::set_var("STILWATER_SR2_SCRATCH", concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch")) };
        let Some(l) = lib38() else { panic!("no sr2 lib") };
        let r = &l.rig2;
        let names: Vec<String> = r.bones.iter().map(|b| b.name.to_string()).collect();
        eprintln!("sr2_39 probe bones: {}", names.join(","));
        let find = |pat: &str| names.iter().enumerate().filter(|(_, n)| n.to_lowercase().contains(pat)).map(|(i, _)| i).collect::<Vec<_>>();
        let hands = find("hand");
        let mut tgt = find("head"); tgt.extend(find("neck")); tgt.extend(find("spine"));
        eprintln!("sr2_39 probe hands {:?} targets {:?}", hands.iter().map(|&i| &names[i]).collect::<Vec<_>>(), tgt.iter().map(|&i| &names[i]).collect::<Vec<_>>());
        for c in [Hs38::Grab, Hs38::Walk, Hs38::Run, Hs38::WalkLft, Hs38::Toss, Hs38::Killd, Hs38::NckSnp] {
            for n in [c.files().0, c.files().1] {
                let cl = clip38(n, r).unwrap();
                let p = |k: f32| { let g = cl.sample(r, cl.duration() * k); (g[0].w_axis.truncate(), g[1].w_axis.truncate()) };
                let (r0, p0) = p(0.0); let (r1, p1) = p(1.0);
                eprintln!("sr2_39 rmprobe: {n} rm {:.2?} root {:.2?}->{:.2?} pelvis {:.2?}->{:.2?} d_pel {:.2?}", cl.root_motion_translation, r0, r1, p0, p1, p1 - p0);
            }
        }
        for c in [Hs38::Grab, Hs38::Sd, Hs38::Walk, Hs38::NckSnp, Hs38::Killd] {
            let (a, b) = (clip38(c.files().0, r).unwrap(), clip38(c.files().1, r).unwrap());
            for k in [0.0f32, 0.25, 0.5, 0.75] {
                let ga = a.sample(r, a.duration() * k);
                let gb = b.sample(r, b.duration() * k);
                let mut line = format!("{c:?} k {k}:");
                for (lbl, off, rot) in [("slot", HS_OFFSET, 0.0f32), ("zero", Vec3::ZERO, 0.0), ("melee", Vec3::new(-0.021, 0.0, 0.864), std::f32::consts::PI), ("negz", Vec3::new(0.086, 0.0, -0.53), 0.0)] {
                    let q = Quat::from_rotation_y(rot);
                    let best = hands.iter().flat_map(|&h| tgt.iter().map(move |&t| (h, t))).map(|(h, t)| {
                        let ph = ga[h].w_axis.truncate();
                        let pt = off + q * gb[t].w_axis.truncate();
                        ((ph - pt).length(), h, t)
                    }).min_by(|x, y| x.0.total_cmp(&y.0));
                    if let Some((d, h, t)) = best { line += &format!(" | {lbl} {d:.2} {}-{}", names[h], names[t]); }
                }
                let ah = ga[find("head")[0]].w_axis.truncate();
                let bh = HS_OFFSET + gb[find("head")[0]].w_axis.truncate();
                line += &format!(" | headA {:.2} {:.2} {:.2} headB(slot) {:.2} {:.2} {:.2}", ah.x, ah.y, ah.z, bh.x, bh.y, bh.z);
                eprintln!("sr2_39 probe: {line}");
            }
        }
    }

    /// hostage55: data probe of the clips used for dying / release / idle / unarmed grab.
    #[test]
    fn hostage55_probe() {
        unsafe { std::env::set_var("STILWATER_SR2_SCRATCH", concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch")) };
        let Some(l) = lib38() else { panic!("no sr2 lib") };
        let r = &l.rig2;
        let pelvis = r.bones.iter().position(|b| b.name.to_lowercase().contains("pelvis")).unwrap_or(1);
        let sd_a = clip38("GML1_HS_SD_A", r).unwrap().sample(r, 0.0);
        let sd_b = clip38("GML1_HS_SD_B", r).unwrap().sample(r, 0.0);
        for n in ["GML1_HS_Dead", "GML1_HS_Dead_B", "GML1_HS_Rlease_A", "GML1_HS_Rlease_B", "GML1_HS_SD_Idle_A", "GML1_HS_SD_Idle_B", "GML1_MG_Grab_Unarmd_A", "GML1_MG_Grab_Unarmd_B", "GML1_MG_Grab_A", "GML1_MG_Grab_B", "GML1_MG_ToHS_A", "GML1_MG_ToHS_B"] {
            let Some(c) = clip38(n, r) else { eprintln!("hostage55 probe: {n} MISSING"); continue };
            let d = c.duration();
            let ys: Vec<String> = (0..=4).map(|k| { let g = c.sample(r, d * k as f32 / 4.0); format!("{:.2}", g[pelvis].w_axis.y) }).collect();
            let end = c.sample(r, d);
            let start = c.sample(r, 0.0);
            let refp = if n.ends_with("_B") || n.ends_with("Dead_B") { &sd_b } else { &sd_a };
            let diff = |g: &Vec<Mat4>| g.iter().zip(refp.iter()).map(|(x, y)| (x.w_axis.truncate() - y.w_axis.truncate()).length()).sum::<f32>() / g.len().max(1) as f32;
            eprintln!("hostage55 probe: {n} dur {d:.3} ({:.0} f) rmT {:.3?} rmR {:.3?} pelvis y {ys:?} start-vs-HS_SD {:.3} end-vs-HS_SD {:.3}", d * 30.0, c.root_motion_translation, c.root_motion_rotation, diff(&start), diff(&end));
        }
    }

    /// sr2_40: entry probe - MG_Grab and MG_ToHS pairs: hand contact for victim root at the
    /// Grab_Offsets Melee_Grab / HS_Stand (yaw same or facing the holder), per 10% of the clip.
    #[test]
    fn hs40_entry_probe() {
        unsafe { std::env::set_var("STILWATER_SR2_SCRATCH", concat!(env!("CARGO_MANIFEST_DIR"), "/../../../_engine_scratch")) };
        let Some(l) = lib38() else { panic!("no sr2 lib") };
        let r = &l.rig2;
        let names: Vec<String> = r.bones.iter().map(|b| b.name.to_string()).collect();
        let find = |pat: &str| names.iter().enumerate().filter(|(_, n)| n.to_lowercase().contains(pat)).map(|(i, _)| i).collect::<Vec<_>>();
        let hands = find("hand");
        let mut tgt = find("head"); tgt.extend(find("neck")); tgt.extend(find("spine"));
        let melee = Vec3::new(-0.021, 0.0, 0.864);
        for n in ["GML1_HS_SD_A", "GML1_HS_SD_B", "GML1_HS_Walk_B", "GML1_HS_Toss_B", "GML1_HS_Killd_B", "GML1_HS_NckSnp_B", "GML1_HS_Rlease_B", "GML1_MG_Escape_B", "GML1_MG_Grab_away_A", "GML1_MG_Grab_away_B", "GML1_MG_ToHS_away_A", "GML1_MG_ToHS_away_B"] {
            if let Some(c) = clip38(n, r) {
                eprintln!("sr2_40 rm: {n} dur {:.3} rmT {:.3?} rmR {:.3?}", c.duration(), c.root_motion_translation, c.root_motion_rotation);
            }
        }
        // sr2_40: best victim placement u (0 = Melee_Grab facing the holder, 1 = HS_Stand) per time, both spin directions.
        {
            let (a, b) = (clip38("GML1_MG_Grab_A", r).unwrap(), clip38("GML1_MG_Grab_B", r).unwrap());
            let neck: Vec<usize> = find("neck"); let headb = find("head");
            for i in 0..=40 {
                let k = i as f32 / 40.0;
                let ga = a.sample(r, a.duration() * k);
                let gb = b.sample(r, b.duration() * k);
                let mut line = format!("k {k:.3}:");
                for dir in [1.0f32, -1.0] {
                    let mut best = (9.0f32, 0.0f32);
                    for j in 0..=20 {
                        let u = j as f32 / 20.0;
                        let off = melee.lerp(HS_OFFSET, u);
                        let q = Quat::from_rotation_y(dir * std::f32::consts::PI * (1.0 - u));
                        // mean of the two hands' nearest neck/head distance
                        let mut sum = 0.0;
                        for &h in &hands[..hands.len().min(2)] {
                            sum += neck.iter().chain(headb.iter()).map(|&t| (ga[h].w_axis.truncate() - (off + q * gb[t].w_axis.truncate())).length()).fold(9.0f32, f32::min);
                        }
                        let d = sum / hands.len().min(2) as f32;
                        if d < best.0 { best = (d, u); }
                    }
                    line += &format!(" | dir {dir:+.0} u {:.2} d {:.2}", best.1, best.0);
                }
                eprintln!("sr2_40 ufit: {line}");
            }
            eprintln!("sr2_40 ufit hands {:?}", hands.iter().map(|&h| &names[h]).collect::<Vec<_>>());
        }
        for (an, bn) in [("GML1_MG_Grab_A", "GML1_MG_Grab_B"), ("GML1_MG_ToHS_A", "GML1_MG_ToHS_B")] {
            let (a, b) = (clip38(an, r).unwrap(), clip38(bn, r).unwrap());
            eprintln!("sr2_40 entry: {an} dur {:.3} rmT {:.3?} rmR {:.3?} | {bn} dur {:.3} rmT {:.3?} rmR {:.3?}", a.duration(), a.root_motion_translation, a.root_motion_rotation, b.duration(), b.root_motion_translation, b.root_motion_rotation);
            for i in 0..=10 {
                let k = i as f32 / 10.0;
                let ga = a.sample(r, a.duration() * k);
                let gb = b.sample(r, b.duration() * k);
                let fwd = |g: &Vec<Mat4>, j: usize| { let z = g[j].z_axis.truncate(); z.x.atan2(z.z).to_degrees() };
                let mut line = format!("{an} k {k:.1}: A root {:.2?} pel {:.2?} yawP {:.0} | B root {:.2?} pel {:.2?} yawP {:.0}", ga[0].w_axis.truncate(), ga[1].w_axis.truncate(), fwd(&ga, 1), gb[0].w_axis.truncate(), gb[1].w_axis.truncate(), fwd(&gb, 1));
                for (lbl, off, rot) in [("hs0", HS_OFFSET, 0.0f32), ("mg0", melee, 0.0), ("mgPI", melee, std::f32::consts::PI), ("z0", Vec3::ZERO, 0.0), ("zPI", Vec3::ZERO, std::f32::consts::PI)] {
                    let q = Quat::from_rotation_y(rot);
                    let best = hands.iter().flat_map(|&h| tgt.iter().map(move |&t| (h, t))).map(|(h, t)| {
                        ((ga[h].w_axis.truncate() - (off + q * gb[t].w_axis.truncate())).length(), h, t)
                    }).min_by(|x, y| x.0.total_cmp(&y.0));
                    if let Some((d, h, t)) = best { line += &format!(" | {lbl} {d:.2} {}-{}", names[h], names[t]); }
                }
                eprintln!("sr2_40 entry: {line}");
            }
        }
    }
}

/// sr2grab38: the victim's root-motion offset (B clip header translation per cycle, B frame)
/// for the running action. The per-tick root curve is not decoded: spread linearly (GUESSED).
fn rm_offset38(an: &Anim38) -> Vec3 {
    if !matches!(an.cur, Hs38::Toss | Hs38::Killd | Hs38::KilldAk | Hs38::NckSnp) && !(hostage55() && matches!(an.cur, Hs38::Dead | Hs38::Rlease)) { // hostage55: Dead_B 0.26 m, Rlease_B 1.29 m
        return Vec3::ZERO;
    }
    let Some(l) = lib38() else { return Vec3::ZERO };
    let Some(c) = clip38(an.cur.files().1, &l.rig2) else { return Vec3::ZERO };
    let d = c.duration().max(0.05);
    let k = (an.t / d).clamp(0.0, 1.0);
    mx54(c.root_motion_translation) * (k * k * (3.0 - 2.0 * k)) // ease in/out (curve not decoded, GUESSED) // c54: mirrored X
}

/// sr2grab38: hostage slot collision. Rays from the holder's hip / chest along the slot and
/// +-35 deg; the victim disc (radius 0.3 at the slot) must stay out of walls -> pull-back (m,
/// max 0.4; beyond that the bodies overlap instead of the hostage entering the wall).
/// Radius 0.3 = SR1 ped capsule; GUESSED (SR2 pair collision not decoded). STILWATER_HSSLOT38=0 = off.
pub(crate) fn slot_pull38(feet: Vec3, facing: f32, phys: &sr_physics::PhysicsWorld) -> f32 {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| !std::env::var("STILWATER_HSSLOT38").is_ok_and(|v| v.trim() == "0")) {
        return 0.0;
    }
    let yaw = ped_yaw(facing);
    let q = Quat::from_rotation_y(yaw);
    let c = q * mx54(hs_offset55()); // hostage55: fitted slot centre relative to the feet (horizontal) // c54
    let r = 0.3;
    let mut pull = 0.0f32;
    for a in [-35.0f32, 0.0, 35.0] {
        let dir = Quat::from_rotation_y(a.to_radians()) * (q * Vec3::Z);
        // Where the ray leaves the victim disc.
        let along = c.dot(dir);
        let perp2 = (c - dir * along).length_squared();
        if perp2 >= r * r {
            continue;
        }
        let exit = along + (r * r - perp2).sqrt();
        for h in [0.6f32, 1.2] {
            if let Some(hit) = phys.raycast_no_soft(feet + Vec3::Y * h, dir, exit + 0.05).filter(|hit| hit.normal.y.abs() < 0.6) {
                let p = exit + 0.05 - hit.distance;
                pull = pull.max(p / dir.dot(q * Vec3::Z).max(0.5));
            }
        }
    }
    pull.min(0.4)
}

/// sr2grab38: free distance along the victim's root motion (from the slot; wall clamp).
fn rm_cap38(h: &Shared, feet: Vec3, facing: f32, phys: &sr_physics::PhysicsWorld) -> f32 {
    let Some(l) = lib38() else { return 99.0 };
    if !matches!(h.anim.cur, Hs38::Toss | Hs38::Killd | Hs38::KilldAk | Hs38::NckSnp) {
        return 99.0;
    }
    let Some(c) = clip38(h.anim.cur.files().1, &l.rig2) else { return 99.0 };
    let rm = mx54(c.root_motion_translation); // c54
    let len = rm.length();
    if len < 0.05 {
        return 99.0;
    }
    let (s, yaw) = slot(feet, facing);
    let dir = Quat::from_rotation_y(yaw) * (rm / len);
    [0.5f32, 1.0]
        .iter()
        .filter_map(|y| phys.raycast_no_soft(s + Vec3::Y * *y, dir, len + 0.35))
        .map(|hit| (hit.distance - 0.35).max(0.0))
        .fold(len, f32::min)
}

/// sr2grab38: gang (peds::gang_tag, 0 = none) of the ped in the player's hands.
static GANG38: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static GANG_HELD38: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// sr2grab38: peds.rs gang-gun hook - a gang shooter (`preset`) holds fire while the player
/// holds a member of the SAME gang as a human shield (saintsrow.fandom.com Human_Shield: gangs
/// stop shooting only for their own member). They keep aiming. Line-of-fire independent:
/// GUESSED. STILWATER_HSGANG38=0 = they fire (s37 behaviour).
pub(crate) fn gang_hold38(preset: &str) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !on() || !*ON.get_or_init(|| !std::env::var("STILWATER_HSGANG38").is_ok_and(|v| v.trim() == "0")) {
        return false;
    }
    let Some(h) = held() else { return false };
    if matches!(h.phase, Phase::Throw) {
        return false;
    }
    let g = GANG38.load(std::sync::atomic::Ordering::Relaxed);
    let hold = g != 0 && crate::peds::gang_tag(preset) == Some(g);
    if hold {
        let n = GANG_HELD38.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if n % 20 == 0 {
            log::info!("sr2grab38: gang {g} shooter ({preset}) holds fire - their member is the shield ({} held)", n + 1);
        }
    }
    hold
}

fn gang_live38() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(gang_live38_raw146); } gang_live38_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn gang_live38_raw146() -> bool {
    std::env::var("STILWATER_HS38_GANG").is_ok_and(|v| v.trim() == "1")
}
