// SPDX-License-Identifier: Apache-2.0
//! Ambient pedestrians around the player (walk mode) or the ground under the
//! free camera.
//!
//! - **Who**: presets come from the game's population tables for the district
//!   the focus stands in: chunk -> `debug_chunk_browser.xtbl` chunk set ->
//!   spawn category (`spawn_info_categories.xtbl`, matched by name, or through
//!   `neighborhoods.xtbl` `District` -> `Default_Spawn_Category`) -> its groups
//!   (day/night chance and cap) -> `spawn_info_groups.xtbl` characters
//!   (`character.xtbl` names, assembled by `sr-character`). Up to
//!   [`MAX_PRESETS`] distinct presets are picked, weighted by group chance; each
//!   preset is assembled and uploaded once and shared by every ped using it.
//!   If nothing resolves, a fixed civilian list ([`FALLBACK_PRESETS`]) is used.
//! - **How many**: 12–20 (scaled by the category's ped day/night multiplier)
//!   within [`SPAWN_MAX`] m; peds beyond [`DESPAWN`] m are removed. The first
//!   fill places peds anywhere around the focus; later spawns prefer points
//!   outside the camera's view cone.
//! - **Movement**: `nav908` sidewalk semantics are not decoded yet (sr-ai only
//!   exposes raw records), so peds wander on the collision world: ground ray
//!   casts keep them on walkable ground (slope, step up/down limits), forward
//!   rays at knee and chest height detect walls, blocked headings are replaced
//!   by the nearest clear one, turns are rate limited. They stop now and then,
//!   step aside when the player comes close and keep apart from each other.
//! - **Animation**: walk clip advanced at `speed / clip_speed` (the clip's
//!   root-motion speed), each ped's cruise speed chosen within ±12 % of it, so
//!   the feet match the ground; idle clip when stopped.
//!
//! Verified on data: the table chain above (all 33 `City - Civilian` groups
//! resolve to `character.xtbl` names; sr_chunk01 -> "Saint's Row" -> category
//! "Saints Row"). Guessed: counts, radii, speeds, idle odds, the rule that
//! vehicle crews (groups with vehicles and at most two characters, e.g. EMTs,
//! garbage men) are not used as walkers.

use crate::entities::{Anim, GpuChar, LoadedChar, advance, load_char, upload_char};
use crate::player::Player;
use crate::world::World;
use glam::{Mat4, Quat, Vec3};
use sr_character::Locomotion;
use sr_physics::PhysicsWorld;
use sr_render::{EntityInstance, FlyCamera, Renderer};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

#[path = "homies.rs"]
pub(crate) mod homies; // homie30: retail followers

/// Fewest / most ambient peds.
// people14: retail busy streets show ~8-15 walkers in view (CTS region caps e.g. +Ped 30 by day);
// 12..20 all around left the street almost empty (out\people14_base_*.png).
pub const MIN_PEDS: usize = 24;
pub const MAX_PEDS: usize = 40;
/// Spawn ring (metres, horizontal) for top-ups; the first fill uses `FIRST_MIN..SPAWN_MAX`.
pub const SPAWN_MIN: f32 = 14.0; // crowd21: was 24 (qa20 r4: 4.6 peds within 25 m at the church; top-ups stay out of the view cone + LOS-checked)
#[allow(dead_code)] const SPAWN_MIN_S20: f32 = 24.0; // npc19: was 32 (only 1.6 peds within 15 m of the player) // npc18: retail spawns at the edge of the populated area, out of view (was 25)
pub const SPAWN_MAX: f32 = 40.0; // crowd21: was 46
#[allow(dead_code)] const SPAWN_MAX_S20: f32 = 46.0; // npc19: was 55 // npc18 (was 50)
/// people14: peds this far away AND outside the camera's view are recycled (respawned nearer),
/// so the population stays around the player instead of drifting off along routes.
const RECYCLE: f32 = 46.0; // crowd21: was 56 (same crowd, kept closer to the player)
#[allow(dead_code)] const RECYCLE_S20: f32 = 56.0; // npc19: was 66 // npc18 (was 62)
/// people14: top-up spawns may appear inside the view cone beyond this distance (was 80 m).
pub(crate) const VIEW_SPAWN_CLEAR: f32 = 40.0; // npc19: was 48 // npc18 (was 42)
const FIRST_MIN: f32 = 6.0; // npc18
const FIRST_MAX: f32 = 40.0; // crowd21: was 48
#[allow(dead_code)] const FIRST_MAX_S20: f32 = 48.0; // npc18: first fill spread over the whole populated disc (was 45)
/// Peds farther than this are removed.
pub const DESPAWN: f32 = 90.0;
/// peds28 (user s28 "peds 1-1 with retail: scattered far down the street, no bubble"): wide population.
/// Peds live out to W_RECYCLE (unseen) / W_DESPAWN m, top-ups go anywhere W_SPAWN_MIN..W_SPAWN_MAX m that
/// the camera cannot see (ped_spawn LOS rule out to 140 m), the count is scaled by W_SCALE so the near
/// density stays. Retail radii are not recovered (s24-peds_wanted: no PPC constant); retail character
/// LOD_Distance 25-60 m (character.xtbl) and SR1 360 footage show walkers ~100 m down a street. GUESSED.
/// STILWATER_PEDS28=0 = old 40 m bubble.
pub(crate) fn peds28_wide() -> bool {
    if cfg!(test) || pedspawn36() { return false; } // peds36: the retail spawn model replaces the wide crowd
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_PEDS28").is_ok_and(|v| v.trim() == "0"))
}
/// peds36: RETAIL ambient spawn model, OPT-IN (STILWATER_PEDSPAWN36=1; default = the wide peds28 crowd the
/// user asked for in s28). Evidence (recomp, peds36 + codex stilwater/incoming/s25-ped_spawn_radius): sub_8240E538
/// intersects every active sidewalk edge with camera frustum plane 0 / 2 (obj+5304, 28-byte plane records) and
/// accepts the point only within SPAWN36_R = 9.8 m (float 0x82089798) x max(1, fov zoom ratio sub_8240DA30) of the
/// camera position 0x827D9778+44; count = PEDS_WANTED (cap 26); sub_8240E448 recycles the ONE ped farthest past
/// frustum plane 5 (obj+5444). Here: top-ups on the sidewalk graph 2..9.8 m from the camera and not visible
/// (retail: on the side planes = just off screen, incl. behind-side), raw retail count (no 26 -> 40 -> 80 scaling),
/// at the cap one ped farther than RECYCLE36 m behind the camera is recycled per SPAWN_INTERVAL.
/// GUESSED: plane 5 = 'behind the camera' and the recycle threshold 12.0 (float compared in sub_8240E448) read as metres.
pub(crate) fn pedspawn36() -> bool {
    if cfg!(test) { return false; }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PEDSPAWN36").is_ok_and(|v| v.trim() == "1"))
}
const SPAWN36_R: f32 = 9.8; // peds36: retail gate (0x82089798)
const SPAWN36_MIN: f32 = 2.0; // peds36: GUESSED (not inside the camera)
const RECYCLE36: f32 = 12.0; // peds36: GUESSED metres (sub_8240E448 compares a plane distance with 12.0)
/// peds37: the RETAIL per-frame ped manager sub_8240FBB0 inside PEDSPAWN36 (STILWATER_PEDSPAWN37=0 = the peds36
/// version that dwindled to 3-5 peds while walking). Decoded (recomp 78.cpp:17247, peds37):
/// * despawn (sub_8240FA90): a ped whose xz distance to the camera focus (0x827D9778+44/+52) is > 90 m x max(1, zoom)
///   (float 0x820897A8 = 90.0) goes (visible ones fade out over 1000 ms via sub_824517A0). No other radial rule.
/// * count per frame = min(1, max(ceil(wanted/2) - visible peds within 90 m, 26 - live)), wanted = PEDS_WANTED.
/// * where: camera turned > 0.02 rad (floats 0x820896E4/0x82089C98) -> the side frustum plane it turns toward;
///   camera moved > 0.02 m: |dot(move, right)| > 0.7071 -> that side plane, dot(move, fwd) > 0.7071 -> FORWARD,
///   < -0.7071 -> a random side; standing -> random side / side / forward (sub_826299C8(0,2)).
///   side = sub_8240E538: sidewalk edge x side plane within 9.8 m x max(1, zoom) of the camera.
///   FORWARD = sub_8240F148 / sub_8240EC88: sidewalk edge x circle of 80 m x max(1, zoom) (0x82089400 = 80.0)
///   around the camera, inside the view cone cos(fov/2) (obj+5608 deg x 0.01745 x 0.5).
/// * at the cap (live >= wanted) a candidate first recycles (sub_8240E448) the ped with the largest
///   plane-5 score >= 0.0 (0x820875EC = 0.0; README s25 said 12.0 = wrong address 0x8208978C); none -> no spawn.
/// GUESSED: plane 5 = 'behind the camera' (score = metres behind the camera), the manager rate = 30 Hz (retail
/// frame rate; FPS-independent here), zoom = 1, the side plane rays = camera forward rotated by +-hfov/2.
/// traffic124 DENS124 (#98): living peds allowed within DENS124_R m of the camera before the spawn manager stops adding
/// spots there (GUESSED: about the crowd a fresh fill gives there, world122 12501 measured 11 within 25 m of the player).
const DENS124_R: f32 = 25.0;
const DENS124_CAP: usize = 12;
pub(crate) fn dens124_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DENS124").map_or(true, |v| v.trim() != "0"))
}
pub(crate) fn pedspawn37() -> bool {
    if !pedspawn36() { return false; }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_PEDSPAWN37").is_ok_and(|v| v.trim() == "0"))
}
const DESPAWN37: f32 = 90.0; // peds37: retail 0x820897A8
/// peds38: retail sub_8240FBB0 -> sub_824517A0(ped, 1000, 1): a ped past the despawn range that the camera SEES fades
/// out over 1000 ms (then goes); an unseen one goes at once (recomp 78.cpp:17345-17366, 24.cpp:18126-18175, codex
/// s25-ped_fade). Applied to every far despawn (retail 90 m mode and the wide default). STILWATER_PEDFADE38=0 = old.
const FADE38: f32 = 1.0;
/// peds38: counters for the 10 s log line: [wall-top spawn rejects, wall ejects, fades started].
pub(crate) static N38: [std::sync::atomic::AtomicU32; 3] = [const { std::sync::atomic::AtomicU32::new(0) }; 3];
/// peds39: crowd-feel counters for the 10 s 'peds39 CROWD' line: [visible pop-in spawns (in the view cone, clear line of
/// sight from the camera), in-view removals without a fade, nearest visible pop-in (dm)].
/// peds39: route-clear diag counters [stall 3 s, stuck, leg off mesh/ground, hold/busy].
/// peds40 NAVEDGE40 diag: [0] walk-back rescues, [1] peds marked lost at a navmesh edge.
pub(crate) static N40: [std::sync::atomic::AtomicU32; 2] = [const { std::sync::atomic::AtomicU32::new(0) }; 2];
/// peds40 NAVEDGE40 (default ON; STILWATER_NAVEDGE40=0 = old: replan every frame forever).
pub(crate) fn navedge40() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NAVEDGE40").map_or(true, |v| v.trim() != "0"))
}
pub(crate) static N39R: [std::sync::atomic::AtomicU32; 4] = [const { std::sync::atomic::AtomicU32::new(0) }; 4];
/// peds39: sidewalk route counters for the CROWD line: [routes planned, U-turns].
pub(crate) static N39F: [std::sync::atomic::AtomicU32; 2] = [const { std::sync::atomic::AtomicU32::new(0) }; 2];
/// peds39: chance a sidewalker that reaches the end of a route stands still 2-8 s (old 0.45). GUESSED.
const ARRIVE_IDLE39: f32 = 0.08;
/// peds39 PEDFLOW39: sidewalk routes continue (no 50% U-turn / side-step every 15-60 m, rare arrival stops).
/// STILWATER_PEDFLOW39=0 = old.
pub(crate) fn flow39() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_PEDFLOW39").is_ok_and(|v| v.trim() == "0"))
}
pub(crate) static N39: [std::sync::atomic::AtomicU32; 3] = [const { std::sync::atomic::AtomicU32::new(0) }, const { std::sync::atomic::AtomicU32::new(0) }, const { std::sync::atomic::AtomicU32::new(u32::MAX) }];
pub(crate) fn pedfade38() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_PEDFADE38").is_ok_and(|v| v.trim() == "0"))
}
const FWD37_R: f32 = 80.0; // peds37: retail 0x82089400
const MOVE37: f32 = 0.02; // peds37: retail m per frame
const TURN37: f32 = 0.02; // peds37: retail rad per frame
const DIR37: f32 = 0.7071; // peds37: retail 0x82089E34
const TICK37: f32 = 1.0 / 30.0; // peds37: GUESSED retail frame
/// peds37: camera horizontal fov (radians, f32 bits), set by Peds::update.
static HFOV37: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3FC90FDB); // pi/2
const W_SPAWN_MIN: f32 = 14.0; // peds28
const W_NEAR_MAX: f32 = 45.0; // peds28: W_NEAR_SHARE of the top-ups stay in the old ring (near density)
const W_NEAR_SHARE: f32 = 0.45; // peds28
const W_SPAWN_MAX: f32 = 115.0; // peds28
const W_RECYCLE: f32 = 125.0; // peds28
const W_DESPAWN: f32 = 140.0; // peds28
const W_SCALE: f32 = 2.0; // peds28: 40 -> 80 peds (Saints Row day)
pub(crate) const W_MAX_PEDS: usize = 80; // peds28
/// peds28: STILWATER_PED_HIST=1 (or the default wide mode) logs a live-ped distance histogram every 10 s.
static PEDS28_HIST: std::sync::Mutex<(f32, [u32; 8], u32)> = std::sync::Mutex::new((0.0, [0; 8], 0));
/// Distinct character presets loaded.
pub const MAX_PRESETS: usize = 6;
/// peds39 PEDVARIETY39: the wide 80-ped crowd loads 12 distinct presets (6 = ~13 copies of every model; the user
/// saw the same woman 3-4 times walking in a file, s39). Retail count GUESSED (retail streams per-district
/// sets; 26 peds over 6 models). peds40: DEFAULT ON (job 3973 interleaved A/B 6/12/6/12 presets: 43/58/67/88 fps,
/// frames>33 ms 268/4/2/1 - no cost; uploads already one preset per frame); STILWATER_PEDVARIETY39=0 = old 6.
pub(crate) fn max_presets39() -> usize {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on = *ON.get_or_init(|| std::env::var("STILWATER_PEDVARIETY39").map_or(true, |v| v.trim() != "0")); // peds40: default ON (was peds39 OPT-IN at wrap (job 3777: frames>33 ms 62 vs 9 with 12 presets - load hitches not yet proven/fixed)
    if on && peds28_wide() { 12 } else { MAX_PRESETS }
}
/// Used when the population tables do not resolve.
pub const FALLBACK_PRESETS: [&str; 6] = [
    "PD_X_M_GenericYoung-01",
    "PD_X_F_GenericYoung-02",
    "PD_X_M_MiddleAge-01",
    "PD_X_F_MiddleAge-01",
    "PD_X_M_Poor-01",
    "PD_X_F_BusinessWoman-01",
];
/// Walk speed when a clip has no root motion (m/s).
const DEFAULT_WALK: f32 = 1.3;
/// Highest step a ped walks up / down (metres).
const STEP_UP: f32 = 0.45;
const STEP_DOWN: f32 = 0.8;
/// Steepest walkable ground (normal.y).
const MIN_NORMAL_Y: f32 = 0.7;
/// Body radius and look-ahead for walls / drops.
const RADIUS: f32 = 0.3;
const PROBE: f32 = 1.5;
/// Max turn rate (rad/s) and acceleration (m/s²).
const TURN_RATE: f32 = 2.4;
const ACCEL: f32 = 2.0;
/// pedai53: U4 acceleration of a fleeing ped (m/s^2, GUESSED; ~1 s to a 4.5 m/s run clip speed).
const FLEE_ACCEL53: f32 = 5.0;
/// Start stepping aside when the player is this close.
const PLAYER_AVOID: f32 = 3.0;
/// Peds keep this far apart.
const PED_AVOID: f32 = 1.2;
/// npc17: look-ahead range and lane width of the passing rule.
const PASS_RANGE: f32 = 3.5;
const PASS_WIDTH: f32 = 0.9;
/// Horizontal half angle of the "in view" cone used for top-up spawns.
const VIEW_COS: f32 = 0.5;
/// Seconds between top-up spawns.
const SPAWN_INTERVAL: f32 = 0.3;
/// crowd21: share of spawns that try a dry grass / sand leisure spot first.
const LEISURE_SHARE: f32 = 0.2;
/// combat: running speed when fleeing (m/s) and seconds a body stays.
const FLEE_SPEED: f32 = 3.6;
pub const DEAD_SECONDS: f32 = 20.0;
/// npc18: spawns avoid places that already hold a ped within this many metres (spread, no clusters).
const SPREAD: f32 = 7.0; // crowd21: was 9
#[allow(dead_code)] const SPREAD_S20: f32 = 9.0;
/// npc18: STILWATER_PED_SPAWNLOG=1 logs every spawn (distance / angle from the player).
/// npc25: narrow sidewalk dodge margin (default ON).
fn npc25_dodge_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NPC25_DODGE").map_or(true, |v| v.trim() != "0"))
}

/// crowd118 (#33 user s117 "world feels empty, peds pop in slowly one by one close to me; want groups, visible further out"):
/// STILWATER_CROWD118 default ON (=0 old). Wide crowd only. (a) refill: retail manager spawns up to 1 ped per 30 Hz frame
/// (sub_8240FBB0, peds37 decode = VERIFIED) -> top-ups every 1/30 s and a burst of 1 + deficit/8 (max 4) per tick when far below
/// target (burst GUESSED); 24 sidewalk candidate checks per frame (was 12). (b) retail keeps ceil(wanted/2) peds VISIBLE within 90 m
/// and spawns FORWARD on sidewalks at 80 m inside the view cone (0x82089400 = VERIFIED): when fewer than C118_VIEW_SHARE of the
/// target stand in the view cone within 110 m, top-ups go 65..125 m ahead in view (visible only past 80 m) and one unseen ped
/// > 40 m behind the camera is recycled per tick at the cap (retail sub_8240E448 recycles behind-camera peds - VERIFIED idea,
/// thresholds GUESSED). (c) groups: retail group spawn sub_8240F270 = first ped + companions, >= 2 (VERIFIED path; size/chance
/// GUESSED): street spawns 30 % / leisure 60 % become chat circles of 2-4 / 2-5. (d) count x1.25 (80 -> 100, GUESSED).
pub(crate) fn crowd118() -> bool {
    if cfg!(test) || !peds28_wide() { return false; }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_CROWD118").is_ok_and(|v| v.trim() == "0"))
}
const C118_SCALE: f32 = 1.25; // crowd118: GUESSED
const C118_MAX: usize = 100; // crowd118: GUESSED
const C118_TICK: f32 = 1.0 / 30.0; // crowd118: retail 1 spawn per frame (30 Hz GUESSED)
const C118_VIEW_SHARE: f32 = 0.4; // crowd118: retail 0.5 of wanted visible (VERIFIED rule), 0.4 GUESSED (view cone vs real visibility)
const C118_STREET_GROUP: f32 = 0.3; // crowd118: GUESSED
const C118_LEISURE_GROUP: f32 = 0.6; // crowd118: GUESSED
/// crowd118: in-view count of the last tick + 2 s log timer.
pub(crate) static N118G: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0); // crowd118: peds spawned in groups (log)
static C118: std::sync::Mutex<(usize, f32)> = std::sync::Mutex::new((usize::MAX, 0.0));
/// crowd141 (#214 USER s140 01:10 "WAY too many people walking around, zombie invasion"): the live crowd was the retail
/// district count (VERIFIED: authored group caps x PedDay/PedNight, native PEDS_WANTED fallback cap 26 at 0x82419208,
/// incoming/s24-peds_wanted) scaled 26 -> 40 (MAX_PEDS) -> x2 (peds28) -> x1.25 (crowd118) = 100, with 45 of them kept
/// within 45 m. Retail keeps <= 26 live within its 90 m despawn radius (peds37 decode). Now: target = raw retail count x
/// C141_K (our live disc is 140 m vs retail 90 m; GUESSED 1.5) capped at C141_MAX, and the near ring (45 m) only wants
/// ceil(raw/2) (retail's visible quota ceil(wanted/2), VERIFIED rule; using it as the near count is GUESSED).
/// STILWATER_CROWD141 default ON (=0 old 100). STILWATER_CROWD141_K overrides the multiplier.
pub(crate) fn crowd141() -> bool {
    if cfg!(test) || !peds28_wide() { return false; }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_CROWD141").is_ok_and(|v| v.trim() == "0"))
}
fn c141_k() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| std::env::var("STILWATER_CROWD141_K").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|k| *k > 0.0 && *k <= 4.0).unwrap_or(1.5))
}
const C141_MAX: usize = 39; // crowd141: 26 x 1.5 GUESSED
/// crowd141: raw retail count of the current plan (for the near-ring want).
static C141_RAW: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn spawn_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PED_SPAWNLOG").is_ok_and(|v| v != "0"))
}
/// npc19: STILWATER_PED_LIFELOG=1 logs life decisions (groups, talks, reactions).
fn life_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PED_LIFELOG").is_ok_and(|v| v != "0"))
}
/// melee17: seconds a hit civilian runs away after its flinch.
const FLEE_SECONDS_REACT: f32 = 8.0;

// ---------------------------------------------------------------- ray world

/// A ray hit (distance along the normalised direction).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hit {
    #[allow(dead_code)] // used by the tests' fake worlds
    pub distance: f32,
    pub point: Vec3,
    pub normal: Vec3,
}

/// Anything peds can cast rays against.
pub(crate) trait RayWorld {
    fn ray(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<Hit>;
    /// world122 (#105 floating ped over the road, #104/#82 ped on the porch rail, #67 peds on cars): GROUND probes (floor
    /// under the feet, spawn snap, unsink, wall-top test). They hit every collider, so a ped a car stopped against was
    /// 'unsunk' onto its roof (unsink: floor <= 1.9 m above, > 1.0 m) and hung in the air when the car drove off; knockable
    /// props / soft fences (porch rails) counted as floor too. Now the static city only (no cars, traffic boxes, soft
    /// props). Walls / obstacle probes (`ray`) unchanged. STILWATER_PEDGND122=0 = old.
    fn ground(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<Hit> {
        self.ray(origin, dir, max)
    }
}

static N122: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0); // world122: DROP log cap
/// car138 SOLID138 (#180 USER s137 shot 01: a ped stands INSIDE a parked SUV, upper body out of the hood): nothing pushed a
/// walker out of a physics car (parked / player / mission) it stood in: a car rolling / parked slower than CAR_KNOCK_SPEED onto a
/// ped (car_hits needs 2.5 m/s), a ped whose probe started inside the box (rays from inside miss), and the traffic-driver
/// run-offs (EXIT136 / sr2_drivers with phys None: straight line through cars). Now every frame a live ambient walker inside a
/// car box (+0.45 m body radius GUESSED, sr2_drivers R86) is moved out through the shallowest side, and the run-offs avoid cars.
/// STILWATER_SOLID138=0 = old.
pub(crate) fn solid138_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SOLID138").map_or(true, |v| v.trim() != "0"))
}
/// coord139 RAG139 (#201 USER s139 22:04 'nobody reacts to being driven into'): SOLID138 shoved every walker out of ANY physics
/// car box (chassis + 0.45 m), moving cars too; the box is bigger than car_hits' generic CAR_HALF_* footprint, so a moving player
/// car shoved peds sideways (normal walk clip) before car_hits saw them. Now a car moving >= CAR_KNOCK_SPEED that reaches a walker
/// = a vehicle hit (knockdown / kill like npc21). STILWATER_RAG139=0 = old.
pub(crate) fn rag139_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_RAG139").map_or(true, |v| v.trim() != "0"))
}
static N138: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0); // car138: SOLID138 log cap

pub(crate) fn pedgnd122() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PEDGND122").map_or(true, |v| v.trim() != "0"))
}

impl RayWorld for PhysicsWorld {
    fn ray(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<Hit> {
        self.raycast(origin, dir, max).map(|h| Hit { distance: h.distance, point: h.point, normal: h.normal })
    }
    fn ground(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<Hit> { // world122
        if !pedgnd122() { return self.ray(origin, dir, max); }
        self.raycast_static(origin, dir, max).map(|h| Hit { distance: h.distance, point: h.point, normal: h.normal })
    }
}

/// Ground under `p` reachable from height `from_y` (within the step limits).
fn ground_near(w: &impl RayWorld, p: Vec3, from_y: f32) -> Option<f32> {
    let top = from_y + STEP_UP + 0.3;
    let h = w.ground(Vec3::new(p.x, top, p.z), Vec3::NEG_Y, STEP_UP + 0.3 + STEP_DOWN)?; // world122 PEDGND122
    // peds39: a bevelled curb edge (normal.y ~0.5-0.7) within a curb height of the feet is ground too: a ped
    // crossing at a curb stood still forever there (job 3775: 'peds39 NOGROUND' 735.8,24.6 every frame, 1000+
    // route clears / 10 s). Steep faces higher than a curb stay walls.
    (h.normal.y.abs() >= MIN_NORMAL_Y || (flow39() && h.normal.y.abs() >= 0.4 && (h.point.y - from_y).abs() < 0.3)).then_some(h.point.y)
}

/// peds38 (qa37 r2_08: a ped standing ON the 1.2 m brick wall beside the sidewalk near 651,-25): a floor found by
/// a ray from above that is only a narrow top (wall / railing / fence top, < ~1.2 m across) is not ground a ped may
/// be snapped onto. Narrow = at least 2 of the 4 probes 0.6 m around it find no floor within 0.4 m of its height.
/// Retail peds never get onto wall tops (they stay on the sidewalk graph). STILWATER_GROUND38=0 = old.
pub(crate) fn ground38() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_GROUND38").is_ok_and(|v| v.trim() == "0"))
}
pub(crate) fn wall_top38(w: &impl RayWorld, p: Vec3, y: f32) -> bool {
    let off = [(0.6f32, 0.0f32), (-0.6, 0.0), (0.0, 0.6), (0.0, -0.6)].iter().filter(|(dx, dz)| {
        !w.ground(Vec3::new(p.x + dx, y + 0.5, p.z + dz), Vec3::NEG_Y, 0.9).is_some_and(|h| (h.point.y - y).abs() < 0.4) // world122 PEDGND122
    }).count();
    if off >= 2 && N38[0].fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 6 { log::info!("peds38 WALLTOP at ({:.1},{:.2},{:.1}) off={off} rejected={}", p.x, y, p.z, ground38()); }
    off >= 2 && ground38() // peds38: GROUND38=0 still counts/logs (A/B evidence) but accepts
}

/// Heading `yaw` -> unit direction (yaw 0 = +Z, the model's facing).
pub(crate) fn heading(yaw: f32) -> Vec3 {
    Vec3::new(yaw.sin(), 0.0, yaw.cos())
}

fn yaw_of(d: Vec3) -> f32 {
    d.x.atan2(d.z)
}

/// Wrap an angle to (-PI, PI].
fn wrap(a: f32) -> f32 {
    let t = std::f32::consts::TAU;
    let a = a.rem_euclid(t);
    if a > std::f32::consts::PI { a - t } else { a }
}

/// Whether walking from `feet` along `yaw` for [`PROBE`] m is blocked by a
/// wall, a drop or steep ground.
pub(crate) fn blocked(w: &impl RayWorld, feet: Vec3, yaw: f32) -> bool {
    let d = heading(yaw);
    for h in [0.5, 1.3] {
        if let Some(hit) = w.ray(feet + Vec3::Y * h, d, PROBE + RADIUS)
            && hit.normal.y.abs() < MIN_NORMAL_Y
        {
            return true;
        }
    }
    for dist in [0.6, PROBE] {
        match ground_near(w, feet + d * dist, feet.y) {
            Some(y) if (y - feet.y) <= STEP_UP && (feet.y - y) <= STEP_DOWN => {}
            _ => return true,
        }
    }
    false
}

// ---------------------------------------------------------------- rng

#[derive(Clone, Copy, Debug)]
pub(crate) struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed ^ 0x9E37_79B9_7F4A_7C15 | 1)
    }
    fn next(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() % n as u64) as usize }
    }
}

// ---------------------------------------------------------------- walker

/// One pedestrian's movement state.
#[derive(Clone, Debug)]
pub(crate) struct Walker {
    /// Feet position.
    pub pos: Vec3,
    /// Facing (0 = +Z).
    pub yaw: f32,
    /// Current horizontal speed (m/s).
    pub speed: f32,
    /// Walking speed (matched to the walk clip).
    pub cruise: f32,
    /// pedai53: running (flee) speed = the shown run clip's root speed (0 = FLEE_SPEED).
    pub run53: f32,
    desired: f32,
    wander: f32,
    /// Seconds left standing still.
    pub idle: f32,
    turn_side: f32,
    /// Side chosen to pass the player (0: not dodging), kept while close.
    dodge: f32,
    rng: Rng,
    /// combat: running away from this point (gunfire).
    pub flee_from: Option<Vec3>,
    /// npc11: waypoints on the ped navmesh still to walk (empty: wander / plan).
    pub route: Vec<Vec3>,
    /// npc11: seconds without progress while following a route.
    stall: f32,
    /// npc11: closest distance to the current waypoint so far.
    best: f32,
    /// npc11: why the last step was refused (0 moved, 1 wall ray, 2 mesh edge, 3 ground, 4 boxed in).
    pub block: u8,
    /// motion13 (s13-fpsaudit): arrival idle decision already rolled for this route.
    arrival_decided: bool,
    /// people15 (perf): seconds to the next obstacle probe (probes run at 15 Hz real time, not per frame).
    probe_t: f32,
    /// people15: heading offset found by the last probe around an obstacle.
    avoid: Option<f32>,
    /// people15: last probe saw the current heading blocked (walk slowly).
    slow: bool,
    /// people15 (perf): far walkers step at 20 Hz real time (accumulated dt).
    pub far_step: f32,
    /// npc19: smoothed wanted direction (no heading flicker between route / avoidance / probes).
    dsm: Vec3,
    /// npc19: curb wait: seconds left (<0: not waiting), seconds waited, allowed to cross this leg.
    curb: f32,
    curb_total: f32,
    cross_ok: bool,
    /// npc19: progress watchdog (seconds, reference point), stuck count, unstick heading + time.
    prog_t: f32,
    prog_at: Vec3,
    pub stuck_n: u8,
    unstick: f32,
    /// npc19: stuck too often - the crowd recycles it once out of view.
    pub lost: bool,
    /// npc19: total stuck events (metric).
    pub stuck_events: u32,
    /// npc20: route searches in a row that found no route (not counting deadline aborts).
    pub route_fail: u8,
    /// peds39: where the last sidewalk route ended (edge, t, forward, lateral s) - the next route continues it.
    pub sw39: Option<(usize, f32, bool, f32)>,
    /// peds40 NAVEDGE40: navmesh-edge refusals in a row without a step, and the strip point it walks back to (target, seconds left).
    edge40: u16,
    rescue40: Option<(Vec3, f32)>,
    /// npc152 CHASE152 (#278): running at the player to punch him (set by the react loop) ...
    pub chase152: bool,
    /// ... and QA: what limited the last step's speed (1 arrival, 2 curb wait, 4 ped ahead, 8 turn, 16 wall ahead, 32 boxed in, 64 wall, 128 nav edge, 256 no ground, 512 unstick, 1024 hold / punch, 2048 avoid detour).
    pub why152: u32,
}

/// What a walker reacts to besides the world.
#[derive(Clone, Copy, Default)]
pub(crate) struct Around<'a> {
    pub player: Option<Vec3>,
    pub others: &'a [Vec3],
    /// npc11: the ped navmesh (keeps walkers on it).
    pub nav: Option<&'a crate::ped_nav::PedNav>,
    /// npc19: moving traffic cars (position, forward) for the curb wait.
    pub cars: &'a [(Vec3, Vec3)],
    /// npc20: water surface height at (x, z) (sea, rivers, ponds): walkers never step into water.
    pub water: Option<&'a dyn Fn(f32, f32) -> Option<f32>>,
}

/// npc20: how deep `p` (feet) stands under water (0 = dry).
/// spawn20 22:06Z: at the beach the ped navmesh / collision lies ON the sea surface, so a ped
/// standing on the water sheet has depth 0 by its feet: then measure from the sea floor under it.
pub(crate) fn wet_depth(w: &impl RayWorld, water: Option<&dyn Fn(f32, f32) -> Option<f32>>, p: Vec3) -> f32 {
    let Some(h) = water.and_then(|f| f(p.x, p.z)) else { return 0.0 };
    if p.y > h + 0.05 {
        return 0.0;
    }
    if p.y < h - 0.05 {
        return h - p.y;
    }
    match w.ray(Vec3::new(p.x, h - 0.03, p.z), Vec3::NEG_Y, 3.0) {
        Some(hit) => (h - hit.point.y).max(0.0),
        None => 3.0,
    }
}

/// npc20: feet deeper than this under the water surface = 'in the water' (ankle-deep shore is fine).
pub(crate) const WET: f32 = 0.25;

impl Walker {
    pub fn new(pos: Vec3, yaw: f32, cruise: f32, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let wander = rng.range(2.0, 7.0);
        Self { pos, yaw, speed: 0.0, cruise, run53: 0.0, desired: yaw, wander, idle: 0.0, turn_side: 1.0, dodge: 0.0, rng, flee_from: None, route: Vec::new(), stall: 0.0, best: f32::MAX, block: 0, arrival_decided: false, probe_t: 0.0, avoid: None, slow: false, far_step: 0.0, dsm: heading(yaw), curb: -1.0, curb_total: 0.0, cross_ok: false, prog_t: 0.0, prog_at: pos, stuck_n: 0, unstick: 0.0, lost: false, stuck_events: 0, route_fail: 0, sw39: None, edge40: 0, rescue40: None, chase152: false, why152: 0 }
    }

    pub fn walking(&self) -> bool {
        self.speed > 0.3
    }

    /// Advance by `dt` seconds.
    pub fn step(&mut self, w: &impl RayWorld, around: Around<'_>, dt: f32) {
        let dt = dt.clamp(0.0, 0.1);
        if dt <= 0.0 {
            return;
        }
        self.why152 = 0; // npc152
        // Wander: new heading now and then, sometimes a stop.
        self.wander -= dt;
        let following = !self.route.is_empty() && self.flee_from.is_none(); // npc11
        if self.idle > 0.0 {
            self.idle -= dt;
        } else if self.wander <= 0.0 && !following {
            self.wander = self.rng.range(3.0, 8.0);
            if self.rng.unit() < 0.18 {
                self.idle = self.rng.range(2.0, 6.0);
            } else {
                self.desired = self.yaw + self.rng.range(-0.9, 0.9);
            }
        }
        let mut target = if self.idle > 0.0 { 0.0 } else { self.cruise };
        let me = Vec3::new(self.pos.x, 0.0, self.pos.z);
        // npc11: follow the navmesh route (waypoint reached within 0.9 m).
        if following && self.idle <= 0.0 {
            while let Some(tp) = self.route.first().copied() {
                // npc17: turn into the next funnel leg 1.4 m before a corner (smooth turns, no overshoot).
                let reach = if self.route.len() > 1 { 1.4 } else { 0.9 };
                if Vec3::new(tp.x - me.x, 0.0, tp.z - me.z).length() < reach {
                    self.route.remove(0);
                    self.best = f32::MAX;
                    self.stall = 0.0;
                    self.cross_ok = false; // npc19
                } else {
                    break;
                }
            }
            match self.route.first().copied() {
                Some(tp) => {
                    let to = Vec3::new(tp.x - me.x, 0.0, tp.z - me.z);
                    self.desired = yaw_of(to);
                    // npc19: arrive gently at the last waypoint.
                    if self.route.len() == 1 && !self.chase152 { // npc152: a chaser runs into the punch
                        if to.length() < 1.5 { self.why152 |= 1; } // npc152
                        target *= (to.length() / 1.5).clamp(0.35, 1.0);
                    }
                    // npc19: CURB WAIT. Before a leg steps from the sidewalk onto the road: stop at
                    // the curb, face across, wait a moment and until no moving car is close, then
                    // cross briskly without stopping (retail peds wait at the kerb, then cross).
                    if let Some(n) = around.nav.filter(|n| n.ready())
                        && self.flee_from.is_none()
                        && !self.chase152 // npc152: no curb wait (up to 10 s) / road speed-up while chasing
                    {
                        use crate::ped_nav::Ground;
                        let dir = to.normalize_or_zero();
                        let here = n.ground_at(self.pos);
                        if !self.cross_ok && matches!(here, Some(Ground::Walk)) && matches!(n.ground_at(self.pos + dir * 1.0), Some(Ground::Road)) {
                            if self.curb < 0.0 {
                                self.curb = self.rng.range(0.6, 2.2);
                                self.curb_total = 0.0;
                            }
                            self.curb -= dt;
                            self.curb_total += dt;
                            let car_near = around.cars.iter().any(|(cp, cf)| {
                                let d = Vec3::new(self.pos.x - cp.x, 0.0, self.pos.z - cp.z);
                                let f = Vec3::new(cf.x, 0.0, cf.z).normalize_or_zero();
                                d.length() < 24.0 && d.dot(f) > -4.0 && (cp.y - self.pos.y).abs() < 4.0
                            });
                            if (self.curb > 0.0 || car_near) && self.curb_total < 10.0 {
                                target = 0.0;
                                self.why152 |= 2; // npc152
                                self.stall = 0.0;
                                self.best = to.length();
                            } else {
                                self.cross_ok = true;
                                self.curb = -1.0;
                            }
                        } else if matches!(here, Some(Ground::Road)) {
                            target *= 1.2; // cross briskly
                            self.curb = -1.0;
                        }
                    }
                    // No progress towards the waypoint for 3 s: plan again.
                    if to.length() < self.best - 0.3 {
                        self.best = to.length();
                        self.stall = 0.0;
                    } else {
                        self.stall += dt;
                    }
                    if self.stall > 3.0 {
                        self.best = f32::MAX;
                        self.route.clear(); // peds39: (stall not counted)
                        self.stall = 0.0;
                        self.cross_ok = false; // npc19
                    }
                }
                None => {
                    // Arrived: sometimes stand around a while.
                    // motion13 (s13-fpsaudit): roll ONCE per arrival, not every render frame.
                    if !self.arrival_decided {
                        self.arrival_decided = true;
                        if self.rng.unit() < if flow39() && self.sw39.is_some() { ARRIVE_IDLE39 } else { 0.45 } { // peds39: sidewalkers keep walking (was 45% stop every 15-60 m)
                            self.idle = self.rng.range(2.0, 8.0);
                            target = 0.0;
                        }
                    }
                }
            }
        }
        let fwd = heading(self.yaw);

        // combat: fleeing overrides wandering and dodging.
        if let Some(threat) = self.flee_from {
            self.idle = 0.0;
            let away = me - Vec3::new(threat.x, 0.0, threat.z);
            if away.length_squared() > 1e-4 {
                self.desired = yaw_of(away);
            }
            target = if self.run53 > 0.0 { self.run53 } else { FLEE_SPEED }; // pedai53
        }
        // Step aside for the player.
        // npc21: steer along the tangent of a CLEAR m circle around the player (keeps progress
        // towards the waypoint: walkers curve around a standing player instead of stopping in
        // front of him and turning back and forth = 'stuck' / frozen groups around the player).
        if let Some(p) = around.player.filter(|_| self.flee_from.is_none()) {
            const CLEAR: f32 = 1.15;
            let to = Vec3::new(p.x, 0.0, p.z) - me;
            let d = to.length();
            let want = heading(self.desired);
            if d < PLAYER_AVOID && d > 1e-3 {
                let n = to / d;
                let rot = |v: Vec3, a: f32| Vec3::new(v.x * a.cos() - v.z * a.sin(), 0.0, v.x * a.sin() + v.z * a.cos());
                if d < CLEAR {
                    // Inside the circle: step out (away + sideways), standing peds too.
                    if self.dodge == 0.0 {
                        let side = fwd.z * n.x - fwd.x * n.z;
                        self.dodge = if side >= 0.0 { -1.0 } else { 1.0 };
                    }
                    let perp = Vec3::new(-n.z, 0.0, n.x) * self.dodge;
                    self.desired = yaw_of(-n + perp * 0.6);
                    if self.idle > 0.0 && d < 0.9 {
                        self.idle = 0.0;
                    }
                    if self.idle <= 0.0 {
                        target = self.cruise * 0.7;
                    }
                } else if target > 0.0 && want.dot(n) > (1.0 - (CLEAR / d).powi(2)).max(0.0).sqrt() - 0.05 {
                    // The wanted line passes the player closer than CLEAR: take the tangent.
                    let beta = (CLEAR / d).min(1.0).asin() + 0.08;
                    if self.dodge == 0.0 {
                        self.dodge = if rot(n, beta).dot(want) >= rot(n, -beta).dot(want) { 1.0 } else { -1.0 };
                    }
                    self.desired = yaw_of(rot(n, beta * self.dodge));
                    if d < 1.6 && n.dot(fwd) > 0.9 {
                        target = target.min(self.cruise * 0.6);
                    }
                } else if want.dot(n) < 0.0 {
                    self.dodge = 0.0;
                }
            } else if d > PLAYER_AVOID + 0.5 {
                self.dodge = 0.0;
            }
        } else {
            self.dodge = 0.0;
        }
        // npc17: local avoidance. Peds ahead within PASS_RANGE that sit in our lane are passed on
        // a consistent side (both of two oncoming walkers veer the same way relative to their own
        // heading -> they pass instead of mirroring), followers slow down instead of pushing, and
        // only very close peds push (was: radial push from 1.2 m = walkers bumped and jittered).
        let mut push = Vec3::ZERO;
        let mut veer = 0.0f32;
        let want = heading(self.desired);
        for o in around.others {
            let to = Vec3::new(o.x, 0.0, o.z) - me;
            let d = to.length();
            if d < 1e-3 || d > PASS_RANGE {
                continue;
            }
            let n = to / d;
            let ahead = n.dot(want);
            if d < PED_AVOID * 0.7 {
                push -= n * (PED_AVOID * 0.7 - d);
            }
            if ahead < 0.35 {
                continue;
            }
            // Lateral offset of the other ped from our wanted line (+ = to our left/CCW).
            let lat = want.x * to.z - want.z * to.x;
            if lat.abs() > PASS_WIDTH {
                continue;
            }
            let side = if lat.abs() > 0.25 { -lat.signum() } else { -1.0 };
            veer += side * (1.0 - d / PASS_RANGE) * 0.8;
            if d < 1.1 && ahead > 0.8 {
                self.why152 |= 4; // npc152
                target = target.min(self.cruise * if self.chase152 { 0.75 } else { 0.35 }); // npc152: a chaser pushes past (GUESSED)
            }
        }
        if target > 0.0 && (veer != 0.0 || push != Vec3::ZERO) {
            let v = veer.clamp(-0.9, 0.9);
            // + veer = rotate the heading towards CCW (left); the sign only has to be the same for everyone.
            let h = Vec3::new(want.x * v.cos() - want.z * v.sin(), 0.0, want.x * v.sin() + want.z * v.cos());
            self.desired = yaw_of(h + push * 2.0);
        }

        // npc19: progress watchdog / unstick. A walker that wants to move but got < 0.4 m in 3 s is
        // stuck: drop its route, walk 1.5 s towards the most open side, then plan again; stuck 4
        // times in a row -> `lost` (the crowd recycles it out of view).
        if self.unstick > 0.0 {
            self.unstick -= dt;
            self.why152 |= 512; // npc152
            target = self.cruise * 0.8;
        } else if target > 0.0 && self.flee_from.is_none() {
            self.prog_t += dt;
            if self.prog_t > 3.0 {
                let moved = Vec3::new(self.pos.x - self.prog_at.x, 0.0, self.pos.z - self.prog_at.z).length();
                if moved < 0.4 {
                    self.stuck_n = self.stuck_n.saturating_add(1);
                    self.stuck_events += 1;
                    self.lost |= self.stuck_n >= 4;
                    self.route.clear(); N39R[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed); // peds39 diag
                    self.best = f32::MAX;
                    self.stall = 0.0;
                    self.cross_ok = false;
                    let open = (0..8).map(|k| self.yaw + std::f32::consts::PI + k as f32 * std::f32::consts::FRAC_PI_4).find(|a| {
                        !blocked(w, self.pos, *a) && around.nav.is_none_or(|n| !n.on_ped(self.pos) || n.on_ped(self.pos + heading(*a) * 1.0))
                    });
                    if let Some(a) = open {
                        self.desired = a;
                        self.dsm = heading(a);
                        self.unstick = 1.5;
                        self.wander = 1.5;
                    }
                } else {
                    self.stuck_n = 0;
                }
                self.prog_t = 0.0;
                self.prog_at = self.pos;
            }
        } else {
            self.prog_t = 0.0;
            self.prog_at = self.pos;
        }
        // people15 (perf): the obstacle probes (4-8 rays each) run at 15 Hz of real time; in
        // between, the last result is reused. The per-step wall/ground rays below still run
        // every step, so a walker never walks into a wall between probes.
        self.probe_t -= dt;
        let probe = self.probe_t <= 0.0;
        if probe {
            self.probe_t = 1.0 / 15.0;
            self.avoid = None;
        }
        // Obstacles: replace a blocked heading by the nearest clear one.
        if target > 0.0 && !probe {
            if let Some(off) = self.avoid {
                self.desired += off;
            }
        } else if target > 0.0 && blocked(w, self.pos, self.desired) {
            let mut found = None;
            'search: for k in 1..=6 {
                for s in [self.turn_side, -self.turn_side] {
                    let a = self.desired + s * k as f32 * 0.5;
                    if !blocked(w, self.pos, a) {
                        found = Some(a);
                        self.turn_side = s;
                        break 'search;
                    }
                }
            }
            match found {
                Some(a) => {
                    self.avoid = Some(wrap(a - self.desired)); // people15
                    self.why152 |= 2048; // npc152
                    self.desired = a;
                }
                None => {
                    // Boxed in: turn around and wait a moment.
                    self.block = 4; // npc11
                    self.why152 |= 32; // npc152
                    self.desired = self.yaw + std::f32::consts::PI;
                    self.idle = self.idle.max(0.5);
                    target = 0.0;
                }
            }
        }
        self.desired = wrap(self.desired);
        // npc19: low-pass the wanted direction (0.15 s) so route / avoidance / probe changes blend
        // instead of flipping the heading frame to frame; a turn-around (boxed in) passes through.
        let want_v = heading(self.desired);
        if self.dsm.dot(want_v) < -0.7 {
            self.dsm = want_v;
        } else {
            let k = 1.0 - (-dt / 0.15).exp();
            let v = (self.dsm + (want_v - self.dsm) * k).normalize_or_zero();
            self.dsm = if v == Vec3::ZERO { want_v } else { v };
        }
        let steer = yaw_of(self.dsm);

        // Turn, slowing down while the heading is far off.
        // npc19: eased turn (critically damped feel, 0.2 s) capped at 1.4x TURN_RATE (was a constant-rate snap).
        let diff = wrap(steer - self.yaw);
        let k = 1.0 - (-dt / if self.chase152 { 0.1 } else { 0.2 }).exp(); // npc152
        let rate = TURN_RATE * if self.chase152 { 3.2 } else { 1.4 }; // npc152: a running chaser turns with the player (7.7 rad/s, GUESSED; was 3.4)
        let turn = (diff * k.max(TURN_RATE * 0.25 * dt / diff.abs().max(1e-3)).min(1.0)).clamp(-rate * dt, rate * dt);
        self.yaw = wrap(self.yaw + turn);
        if diff.abs() > if self.chase152 { 1.9 } else { 1.0 } { // npc152
            self.why152 |= 8; // npc152
            target *= if self.chase152 { 0.6 } else { 0.4 };
        }
        if probe {
            self.slow = target > 0.0 && blocked(w, self.pos, self.yaw); // people15: 15 Hz
        }
        if target > 0.0 && self.slow {
            self.why152 |= 16; // npc152
            target = target.min(if self.chase152 { self.cruise * 0.7 } else { 0.4 }); // npc152: the steps below slide along the wall
        }
        let acc = if (self.flee_from.is_some() || self.cruise > 2.5) && self.run53 > 0.0 { FLEE_ACCEL53 } else { ACCEL }; // pedai53: + chasers (cruise = run speed) // pedai53: a fleeing ped breaks into a run fast
        let acc = if self.chase152 { crate::chase152::ACCEL } else { acc }; // npc152
        self.speed += (target - self.speed).clamp(-acc * dt, acc * dt);
        if self.speed <= 1e-3 {
            self.speed = 0.0;
            self.settle(w);
            return;
        }

        // peds40 NAVEDGE40: the walk-back target expires after its time or once the ped is on a strip / there.
        if let Some((t, left)) = self.rescue40 {
            let left = left - dt;
            let there = Vec3::new(t.x - self.pos.x, 0.0, t.z - self.pos.z).length() < 0.6 || crate::ped_spawn::sidewalk::get().is_some_and(|sw| sw.on_strip(self.pos, 1.0));
            self.rescue40 = if left <= 0.0 || there { None } else { Some((t, left)) };
            if there {
                self.edge40 = 0;
            }
        }
        // Move; refuse steps into walls or off the walkable ground.
        let d = heading(self.yaw);
        let len = self.speed * dt;
        let wall = [0.5, 1.3].iter().any(|h| {
            w.ray(self.pos + Vec3::Y * h, d, len + RADIUS).is_some_and(|hit| hit.normal.y.abs() < MIN_NORMAL_Y)
        });
        // npc152 CHASE152: wall / ledge straight ahead of a chaser -> slide along it (nearest open heading) instead of stopping dead.
        let (d, wall) = if self.chase152 {
            let open = |a: f32| {
                let q = heading(self.yaw + a);
                ![0.5, 1.3].iter().any(|h| w.ray(self.pos + Vec3::Y * h, q, len + RADIUS).is_some_and(|hit| hit.normal.y.abs() < MIN_NORMAL_Y))
                    && ground_near(w, self.pos + q * len, self.pos.y).is_some_and(|y| (y - self.pos.y) <= STEP_UP && (self.pos.y - y) <= STEP_DOWN)
            };
            match if !wall && open(0.0) { Some(0.0) } else { self.why152 |= 64; let t = self.turn_side; [0.5f32, -0.5, 1.0, -1.0, 1.5, -1.5].iter().map(|a| a * t).find(|a| open(*a)) } {
                Some(a) => (heading(self.yaw + a), false),
                None => (d, wall),
            }
        } else { (d, wall) };
        let next = self.pos + d * len;
        // npc11: never step off the ped navmesh (sidewalks/lots) once on it.
        let mut next = next;
        let mut wall = wall;
        if !wall && !self.chase152 /* npc152: a chaser follows the player onto the road / grass like a fleeing ped */ && let Some(n) = around.nav.filter(|n| n.ready() && n.on_ped(self.pos)) {
            // npc17: grass/yard and mid-block road ground act like a mesh edge for a walker that is
            // on good ground (avoidance veers must not push it off the sidewalk); fleeing peds go anywhere.
            let soft = self.flee_from.is_none() && n.cost_at(self.pos) < crate::ped_nav::SOFT_WALL;
            let sw34 = crate::ped_spawn::sidewalk::get(); // peds34: a retail sidewalk strip is always walkable (crossings at junction mouths)
            let calm39 = flow39() && self.flee_from.is_none();
            let strip39 = |p: Vec3| calm39 && sw34.is_some_and(|sw| sw.on_strip(p, 1.0)); // peds39: a retail sidewalk strip point is walkable even where the FPBB navmesh has a hole (route legs were refused -> stop, random turn, replan: 500-700 clears / 10 s)
            let resc40 = self.rescue40.map(|r| r.0); // peds40: walking back to a strip: steps that get closer are allowed
            let here40 = self.pos;
            let back40 = |p: Vec3| resc40.is_some_and(|t| Vec3::new(t.x - p.x, 0.0, t.z - p.z).length() < Vec3::new(t.x - here40.x, 0.0, t.z - here40.z).length() - 1e-4);
            let ok = |p: Vec3| back40(p) || strip39(p) || ((n.on_ped(p) || n.cell_ok(p)) && (!(soft && n.cost_at(p) >= crate::ped_nav::SOFT_WALL) || sw34.is_some_and(|sw| sw.on_strip(p, 2.5)))); // npc21: + router cells (blk 2 replan loops)
            if !ok(next) {
                // Slide along the mesh edge instead of stopping dead.
                let slid = [0.6f32, -0.6, 1.2, -1.2].iter().map(|a| self.pos + heading(self.yaw + a) * len * a.cos().max(0.3)).find(|p| ok(*p));
                match slid {
                    Some(p) => next = p,
                    None => {
                        wall = true;
                        self.block = 2;
                    }
                }
            }
        }
        match ground_near(w, next, self.pos.y) {
            Some(y) if !wall && (y - self.pos.y) <= STEP_UP && (self.pos.y - y) <= STEP_DOWN && {
                // npc20: never wade into the sea / rivers (user s20: peds standing in the sea at the
                // beach -494 2 1251). A ped already in the water may only step towards the shore.
                let dn = wet_depth(w, around.water, Vec3::new(next.x, y, next.z));
                dn <= WET || dn < wet_depth(w, around.water, self.pos) - 1e-3
            } => {
                self.pos = Vec3::new(next.x, y, next.z);
                self.block = 0;
                self.edge40 = 0; // peds40
            }
            _ if !wall && self.unsink(w) => {} // world32: sunk under the floor -> lifted, step next frame
            _ => {
                if self.block != 2 {
                    self.block = if wall { 1 } else { 3 }; // npc11
                }
                self.why152 |= match self.block { 1 => 64, 2 => 128, _ => 256 }; // npc152
                // npc17 (s17-ped_path2): a route leg that runs off the mesh / ground is replanned now.
                if matches!(self.block, 2 | 3) && !self.route.is_empty() {
                    self.route.clear(); N39R[if self.block == 2 { 2 } else { 0 }].fetch_add(1, std::sync::atomic::Ordering::Relaxed); // peds39 diag ([0] = no ground / step, [2] = navmesh edge)
                    if self.block == 2 && N39R[2].load(std::sync::atomic::Ordering::Relaxed) % 61 == 1 { log::info!("peds39 NAVEDGE at ({:.1},{:.2},{:.1}) yaw {:.2} strip {}", self.pos.x, self.pos.y, self.pos.z, self.yaw, crate::ped_spawn::sidewalk::get().is_some_and(|sw| sw.on_strip(self.pos, 1.0))); }
                    if N39R[0].load(std::sync::atomic::Ordering::Relaxed) % 97 == 1 && self.block == 3 { log::info!("peds39 NOGROUND at ({:.1},{:.2},{:.1}) next ({:.1},{:.1}) ground {:?} wet {:.2}", self.pos.x, self.pos.y, self.pos.z, next.x, next.z, ground_near(w, next, self.pos.y), wet_depth(w, around.water, next)); }
                    self.best = f32::MAX;
                    self.stall = 0.0;
                    if self.block == 2 && navedge40() {
                        self.navedge40();
                    }
                }
                self.speed = 0.0;
                self.desired = self.yaw + self.turn_side * self.rng.range(1.0, 2.5);
            }
        }
    }

    /// peds40 NAVEDGE40: a ped boxed in at a navmesh edge replanned + refused every frame (peds39: one ped at
    /// 716,34 = 565 route clears / 10 s). After 6 refusals in a row it walks straight back to the nearest
    /// sidewalk strip centre (steps that get closer are allowed for 4 s); after 30 (rescue failed) or with no
    /// strip within 8 m it is marked lost (recycled once out of view).
    fn navedge40(&mut self) {
        self.edge40 = self.edge40.saturating_add(1);
        if self.edge40 >= 30 {
            if !self.lost {
                N40[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                log::info!("peds40 NAVEDGE lost at ({:.1},{:.2},{:.1})", self.pos.x, self.pos.y, self.pos.z);
            }
            self.lost = true;
            return;
        }
        if self.edge40 >= 6 && self.rescue40.is_none() {
            let to = crate::ped_spawn::sidewalk::get().and_then(|sw| sw.nearest_edge(self.pos, 8.0).map(|(e, t, _)| sw.strip_point(e, t, 0.5)));
            match to {
                Some(p) => {
                    N40[0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    log::info!("peds40 NAVEDGE rescue at ({:.1},{:.2},{:.1}) -> ({:.1},{:.2},{:.1})", self.pos.x, self.pos.y, self.pos.z, p.x, p.y, p.z);
                    self.rescue40 = Some((p, 4.0));
                    self.route = vec![p];
                    self.sw39 = None;
                }
                None => {
                    self.edge40 = 30;
                    self.navedge40();
                }
            }
        }
    }

    /// Snap to the ground under the feet (standing still).
    fn settle(&mut self, w: &impl RayWorld) {
        if let Some(y) = ground_near(w, self.pos, self.pos.y) {
            self.pos.y = y;
        } else if !self.unsink(w) && pedgnd122() {
            // world122 (#105): no floor within a step under a standing ped (got up on a car roof / rail that is not floor,
            // the car drove off) -> it hung in the air for ever. Drop onto the static floor up to 4 m below.
            if let Some(h) = w.ground(self.pos + Vec3::Y * 0.3, Vec3::NEG_Y, 4.3).filter(|h| h.normal.y.abs() >= MIN_NORMAL_Y && h.point.y < self.pos.y - 0.05) {
                if N122.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 20 { log::info!("world122 PEDGND122 DROP ped at ({:.1},{:.2},{:.1}) -> floor {:.2}", self.pos.x, self.pos.y, self.pos.z, h.point.y); }
                self.pos.y = h.point.y;
            }
        }
    }

    /// peds38: inside a wall footprint (pushed by a car / crowd): move to the nearest spot within 1 m with a floor
    /// at the feet height (+-0.5 m) and 1.7 m of free space above it (= outside the wall).
    fn eject38(&mut self, w: &impl RayWorld) -> bool {
        for r in [0.45f32, 0.7, 1.0] {
            for k in 0..8 {
                let d = heading(k as f32 * std::f32::consts::FRAC_PI_4);
                let q = self.pos + d * r;
                let Some(h) = w.ground(Vec3::new(q.x, self.pos.y + 2.0, q.z), Vec3::NEG_Y, 2.5) else { continue }; // from above the wall: a spot still on the wall hits its top // world122 PEDGND122
                if h.normal.y.abs() < MIN_NORMAL_Y || (h.point.y - self.pos.y).abs() > 0.5 || wall_top38(w, h.point, h.point.y) { continue; }
                if w.ray(Vec3::new(q.x, h.point.y + 0.05, q.z), Vec3::Y, 1.7).is_some() { continue; }
                log::info!("peds38 EJECT ped from a wall at ({:.1},{:.2},{:.1}) -> ({:.1},{:.2},{:.1})", self.pos.x, self.pos.y, self.pos.z, q.x, h.point.y, q.z);
                self.pos = Vec3::new(q.x, h.point.y, q.z);
                N38[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                return true;
            }
        }
        false
    }

    /// world32 (u3: ped sunk to the shoulders in the sidewalk): the feet are under a walkable floor
    /// (spawned at a nav mesh height under the curb collision / ragdoll root below the ground) - the
    /// step ray starts inside the slab and never finds it. Lift the ped onto the floor above (<= 1.9 m).
    fn unsink(&mut self, w: &impl RayWorld) -> bool {
        if !crate::ped_spawn::ground32() {
            return false;
        }
        let Some(h) = w.ground(self.pos + Vec3::Y * 2.0, Vec3::NEG_Y, 2.0) else { return false }; // world122 PEDGND122
        let dy = h.point.y - self.pos.y;
        // A ped standing on a real floor under a table / counter top keeps its place: lift only with no
        // floor under the feet, or when the floor above is chest-high or more (u3: ~1.3 m).
        let floor_here = w.ground(self.pos + Vec3::Y * 0.1, Vec3::NEG_Y, 0.4).is_some(); // world122 PEDGND122
        if h.normal.y.abs() >= MIN_NORMAL_Y && dy > 0.2 && dy < 1.9 && (!floor_here || dy > 1.0) && w.ray(h.point + Vec3::Y * 0.05, Vec3::Y, 1.7).is_none() {
            // peds38: a ped pushed into a wall finds the wall TOP above its feet - step out beside the wall instead
            if wall_top38(w, h.point, h.point.y) {
                return self.eject38(w);
            }
            log::info!("world32 UNSINK ped at ({:.1},{:.2},{:.1}) +{dy:.2} m", self.pos.x, self.pos.y, self.pos.z);
            self.pos.y = h.point.y;
            return true;
        }
        false
    }
}

/// A spot to put a new ped: walkable ground at about `center`'s height, head
/// room, no wall within reach, away from `avoid` points, and (with `view`)
/// outside the camera's view cone.
pub(crate) fn find_spawn(
    w: &impl RayWorld,
    center: Vec3,
    rng: &mut Rng,
    (r_min, r_max): (f32, f32),
    view: Option<(Vec3, Vec3)>,
    avoid: &[Vec3],
) -> Option<Vec3> {
    for _ in 0..16 {
        let a = rng.range(0.0, std::f32::consts::TAU);
        let r = rng.range(r_min * r_min, r_max * r_max).sqrt(); // npc18: area-uniform (uniform r piled peds up near the centre)
        let p = center + Vec3::new(a.sin() * r, 0.0, a.cos() * r);
        if let Some((cam, fwd)) = view {
            let to = Vec3::new(p.x - cam.x, 0.0, p.z - cam.z);
            let f = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
            if f != Vec3::ZERO && to.length() < VIEW_SPAWN_CLEAR && to.normalize_or_zero().dot(f) > VIEW_COS { // people14: was 80 m
                continue;
            }
        }
        let Some(h) = w.ground(Vec3::new(p.x, center.y + 4.0, p.z), Vec3::NEG_Y, 12.0) else { continue }; // world122 PEDGND122
        if h.normal.y < MIN_NORMAL_Y || (h.point.y - center.y).abs() > 4.0 {
            continue;
        }
        let feet = h.point;
        if w.ray(feet + Vec3::Y * 0.1, Vec3::Y, 2.3).is_some() {
            continue;
        }
        let walls = (0..4).any(|i| {
            let d = heading(i as f32 * std::f32::consts::FRAC_PI_2);
            w.ray(feet + Vec3::Y * 0.9, d, 0.7).is_some()
        });
        if walls || avoid.iter().any(|o| (Vec3::new(o.x - feet.x, 0.0, o.z - feet.z)).length() < 2.0) {
            continue;
        }
        return Some(feet);
    }
    None
}

// ---------------------------------------------------------------- crowd

/// One ped: movement plus its animation state.
pub(crate) struct Member {
    pub walker: Walker,
    pub preset: usize,
    pub anim: Anim,
    pub palette: Vec<Mat4>,
    /// combat: stable id, seconds of fleeing left, seconds since death.
    pub id: u64,
    pub fear: f32,
    pub dead: Option<f32>,
    pub frozen: bool,
    /// motion13: far peds animate at a fixed 30 Hz of REAL time (was every other render frame).
    pub far_acc: f32,
    /// people14: walk variant already chosen (see `Peds::update`).
    pub styled: bool,
    /// melee17: hit reaction / fight-back state (ped_react.rs).
    pub react: crate::ped_react::React,
    /// npc19: idle life (fidgets, talk pairs, phone, reactions, cower run) - ped_life.rs.
    pub life: crate::ped_life::Life,
    /// peds38: despawn fade-out seconds left (0 = not fading), see [`FADE38`].
    pub fade38: f32,
}

/// peds35: player capsule radius + ped radius (GUESSED 0.35 + 0.30 until cx5_s35_ped_bump).
pub(crate) const PLAYER_PED_R35: f32 = 0.35 + 0.30;

/// peds35: STILWATER_PEDSOLID35=0 = old (only shoved ambient peds are solid; mission NPCs, cops, clerks,
/// homies and pinned peds can be walked through; bump reaction 'react Surprised').
/// play121 #74 BUMP121: bumped peds give way at <= BUMP121_GIVE m/s and are otherwise solid (player slides
/// around them); the bump reaction 'react Avoid Person' always plays (retail persona 'misc - collision with pc'
/// ChanceToPlay 100 for the voice; clip chance not in data). STILWATER_BUMP121=0 = old (shoved aside, 50 % clip).
pub(crate) fn bump121_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BUMP121").map_or(true, |v| v.trim() != "0"))
}
pub(crate) const BUMP121_GIVE: f32 = 1.5;
/// play121b #74 STEP121: the bumped ped's 'react Avoid Person' root motion (gml1 1.1 m side-step over 1.87 s, VERIFIED clip
/// data) moves the walker while the clip plays (before: played in place). Applying it to the walker is GUESSED (retail
/// action code not traced). STILWATER_STEP121=0 = old.
pub(crate) fn step121_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STEP121").map_or(true, |v| v.trim() != "0"))
}
/// play121b #74 CFADE121: retail human_clip_fade (cvar default ON, byte 0x827ACF0B = 1, VERIFIED): every frame the camera
/// code (sub_82109608) collects the humans inside a sphere at the camera of radius camera_collide_multiplier 6.0 x
/// camera_radius 0.08 = 0.48 m (VERIFIED values) and fades them at human_clip_fade_rate 1.333/s (= human_fade_time 750 ms,
/// VERIFIED). Ped body = vertical capsule CFADE121_LO..HI above the feet, radius CFADE121_BODY (GUESSED); fade to fully
/// hidden and back at the same rate (GUESSED target). STILWATER_CFADE121=0 = old (camera can sit inside a ped).
pub(crate) fn cfade121_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CFADE121").map_or(true, |v| v.trim() != "0"))
}
pub(crate) const CFADE121_R: f32 = 6.0 * 0.08;
pub(crate) const CFADE121_RATE: f32 = 1.0 / 0.75;
const CFADE121_BODY: f32 = 0.3;
const CFADE121_LO: f32 = 0.3;
const CFADE121_HI: f32 = 1.55;
pub(crate) static CFADE121_N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub(crate) static STEP121_MM: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0); // play121b: side-step mm applied
/// play121b CFADE121: opacity factor of a ped from its camera clip fade.
pub(crate) fn cfade121_alpha(f: f32) -> f32 { (1.0 - f).clamp(0.0, 1.0) }
pub(crate) static BUMP121_N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub(crate) fn pedsolid35_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PEDSOLID35").map_or(true, |v| v.trim() != "0"))
}

/// peds35 QA: every frame on foot, the nearest live human to the player (crowd + mission NPCs / cops /
/// clerks). Logs 'peds35 METRIC' every 2 s: frames, frames with a human inside the capsule pair
/// (< R - 0.05 m), the minimum distance, and the player push-out / swept-stop counters.
/// peds35 QA: mission NPCs / cops / clerks this frame (qa_live ROUTE=pedchase with STILWATER_QA_CHASE=npc).
pub(crate) static QA_NPC35: std::sync::Mutex<Vec<Vec3>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn metric35(player: Vec3, crowd: &[Vec3], others: &[Vec3], hits: (u64, u64), dt: f32) {
    use std::sync::Mutex;
    static M: Mutex<(f32, u64, u64, u64, f32, f32)> = Mutex::new((0.0, 0, 0, 0, f32::MAX, f32::MAX));
    let Ok(mut m) = M.lock() else { return };
    let near = |v: &[Vec3]| v.iter().filter(|q| (q.y - player.y).abs() < 1.2).map(|q| Vec3::new(q.x - player.x, 0.0, q.z - player.z).length()).fold(f32::MAX, f32::min);
    let (dc, dos) = (near(crowd), near(others));
    if let Ok(mut q) = QA_NPC35.lock() { q.clear(); q.extend_from_slice(others); }
    // peds35: the 'ped floating in the sky' hunt (drive34 dis1 shots near 750,30): any crowd ped standing
    // > 2.5 m above the player within 40 m is logged (once per 2 s window).
    if m.0 + dt >= 2.0 {
        for (k, v) in [("ped", crowd), ("npc", others)] {
            for q in v.iter().filter(|q| q.y > player.y + 1.3 && Vec3::new(q.x - player.x, 0.0, q.z - player.z).length() < 40.0) {
                log::info!("peds35 HIGH {k} at {:.1},{:.2},{:.1} (player y {:.2}, {:.1} m up)", q.x, q.y, q.z, player.y, q.y - player.y);
            }
        }
    }
    m.0 += dt;
    m.1 += 1;
    if dc < PLAYER_PED_R35 - 0.05 { m.2 += 1; }
    if dos < PLAYER_PED_R35 - 0.05 { m.3 += 1; }
    m.4 = m.4.min(dc);
    m.5 = m.5.min(dos);
    if m.0 >= 2.0 {
        log::info!("peds35 METRIC frames {} inside_crowd {} inside_npc {} min_crowd {:.2} min_npc {:.2} | pushouts {} swept {} | at {:.1},{:.1},{:.1} | bump121 capped {} | cfade121 frames {} step121 mm {}", m.1, m.2, m.3, m.4, m.5, hits.0, hits.1, player.x, player.y, player.z, BUMP121_N.load(std::sync::atomic::Ordering::Relaxed), CFADE121_N.load(std::sync::atomic::Ordering::Relaxed), STEP121_MM.load(std::sync::atomic::Ordering::Relaxed)); // play121 // play121b cfade
        *m = (0.0, 0, 0, 0, f32::MAX, f32::MAX);
    }
}

/// s35: STILWATER_PEDCOL35=0 = old (player walks through peds).
fn pedcol35_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PEDCOL35").map_or(true, |v| v.trim() != "0"))
}

/// Where the crowd lives this frame.
#[derive(Clone, Copy)]
pub(crate) struct Focus {
    /// Ground point the crowd is kept around.
    pub center: Vec3,
    /// The player's feet (walk mode), avoided by peds.
    pub player: Option<Vec3>,
    /// Camera position and forward (for out-of-view spawns).
    pub view: Option<(Vec3, Vec3)>,
}

/// The CPU side of the ambient population (spawn, despawn, movement).
pub(crate) struct Crowd {
    pub members: Vec<Member>,
    pub target: usize,
    /// crowd24: new peds use presets `preset_base..` (the current district's set after a re-plan).
    pub preset_base: usize,
    /// gang175 GANGSPOT175: preset ranges loaded for the gang spots only.
    pub only175: Vec<(usize, usize)>,
    filled: bool,
    spawn_timer: f32,
    /// motion13: route-planning credit (decisions), accrues 240/s.
    route_budget: f32,
    rng: Rng,
    serial: u64,
    /// npc19: traffic cars (position, forward) this frame and last frame's positions (speed estimate).
    pub cars: Vec<(Vec3, Vec3)>,
    cars_prev: Vec<Vec3>,
    moving_cars: Vec<(Vec3, Vec3)>,
    metric_t: f32,
    /// npc19: life / reaction events for ped audio (vox19), drained by Peds::take_events.
    pub events: Vec<crate::ped_life::PedEvent>,
    /// npc21: moving cars this frame (traffic + the player's car) with speed, for dodging + knockdown.
    pub threats: Vec<Threat>,
    /// npc21: the player's car (feet/centre position) while driving; previous position + smoothed velocity.
    pub player_car: Option<Vec3>,
    pcar_prev: Option<Vec3>,
    pcar_vel: Vec3,
    /// npc21: seconds spent on the first fill (spread over frames, 2.5 ms per frame).
    first_t: f32,
    /// npc22: resumable grid route searches in flight (ped id, search state).
    jobs: Vec<(u64, crate::ped_nav::GridJob)>,
    /// homie30: ped ids never recycled (the player's homies, alive or down).
    pub keep: Vec<u64>,
    /// peds37: retail manager tick accumulator, last tick camera (pos, forward), spots found this frame.
    s37_acc: f32,
    s37_last: Option<(Vec3, Vec3)>,
    s37_spots: Vec<Vec3>,
    s37_stat: [u32; 7],
}

/// npc21: a moving car peds react to (footprint = CAR_HALF_LEN x CAR_HALF_W around `pos`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Threat {
    pub pos: Vec3,
    /// Horizontal unit direction of travel.
    pub dir: Vec3,
    pub speed: f32,
}

/// play173 TRAF173 (#214): STILWATER_TRAF173=0 = old (traffic brakes only for peds already in its lane corridor).
pub(crate) fn traf173_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TRAF173").map_or(true, |v| v.trim() != "0"))
}
/// car125 PEDHIT125 (#127): STILWATER_PEDHIT125=0 = old (car-hit ped pushed out of the car's side before the ragdoll).
pub(crate) fn pedhit125_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PEDHIT125").map_or(true, |v| v.trim() != "0"))
}

/// car125 QA (#127 look test only): STILWATER_PEDHIT125_QA=<s> - from <s> s on, every 8 s (max 4x) the calm ambient ped
/// nearest the camera view is put 0.6 s ahead of the fastest (> 7 m/s) traffic car in front of the camera within 45 m.
fn pedhit125_qa(crowd: &mut Crowd, phys: &sr_physics::PhysicsWorld, camera: &FlyCamera, dt: f32) {
    static AT: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    thread_local! { static T: std::cell::Cell<(f32, u32)> = const { std::cell::Cell::new((0.0, 0)) }; }
    let Some(at) = *AT.get_or_init(|| std::env::var("STILWATER_PEDHIT125_QA").ok().and_then(|v| v.trim().parse().ok())) else { return };
    let (mut t, n) = T.with(|c| c.get());
    t += dt.clamp(0.0, 0.1);
    T.with(|c| c.set((t, n)));
    if n >= 4 || t < at + n as f32 * 8.0 { return; }
    let cf = camera.forward().with_y(0.0).normalize_or_zero();
    let cp = camera.pos;
    let Some(th) = crowd.threats.iter().filter(|th| th.speed > 7.0 && th.speed < 30.0).map(|th| (th, th.pos + th.dir * th.speed * 0.6))
        .filter(|(_, p)| p.distance(cp) < 22.0 && (*p - cp).with_y(0.0).normalize_or_zero().dot(cf) > 0.75).min_by(|a, b| a.1.distance(cp).total_cmp(&b.1.distance(cp))) else { return };
    let (th, hp) = (*th.0, th.1);
    let Some(gy) = phys.raycast_static(hp + Vec3::Y * 2.0, Vec3::NEG_Y, 6.0).map(|h| h.point.y) else { return };
    let Some(m) = crowd.members.iter_mut().filter(|m| m.dead.is_none() && !m.frozen && !m.react.busy()).min_by(|a, b| a.walker.pos.distance(cp).total_cmp(&b.walker.pos.distance(cp))) else { return };
    m.walker.pos = Vec3::new(hp.x, gy, hp.z);
    m.walker.route.clear();
    m.walker.speed = 0.0;
    T.with(|c| c.set((t, n + 1)));
    log::info!("car125 QA: ped {} put 0.6 s ahead of a car ({:.1} m/s) at {:.1?}", m.id, th.speed, m.walker.pos);
}

/// npc21: car footprint half sizes (GUESSED: SR1 sedan ~4.8 x 2.0 m).
const CAR_HALF_LEN: f32 = 2.4;
const CAR_HALF_W: f32 = 1.0;
/// npc21: knocked down above this car speed (m/s), killed above CAR_KILL_SPEED (GUESSED, ~47 km/h).
const CAR_KNOCK_SPEED: f32 = 2.5;
const CAR_KILL_SPEED: f32 = 13.0;

impl Crowd {
    /// npc25: model variety. Pick the preset (from the current district set `preset_base..n`) with the
    /// fewest live peds within NPC25_VARIETY_R m of `at` (ties random), never `not` (a group partner).
    /// Uniform random picks with ~6 loaded models made 3-4 identical peds walk together (repro 2501
    /// pc_a). STILWATER_NPC25_VARIETY=0 = old uniform pick.
    /// crowd118: the ped just pushed becomes the first of a chat circle of 2-4 (street) / 2-5 (leisure) - retail group spawn
    /// sub_8240F270 (first + companions, >= 2: VERIFIED path; sizes, chances, 0.65-1.25 m circle GUESSED).
    fn group118(&mut self, w: &impl RayWorld, nav: Option<&crate::ped_nav::PedNav>, cruise: &[f32], feet: Vec3, leisure: bool) {
        if self.rng.unit() >= if leisure { C118_LEISURE_GROUP } else { C118_STREET_GROUP } || self.members.len() >= self.target { return; }
        let r = self.rng.unit();
        let extra = if leisure { 1 + (r * 4.0) as usize } else if r < 0.5 { 1 } else if r < 0.85 { 2 } else { 3 };
        let n = extra.min(4).min(self.target - self.members.len()) + 1;
        let rad = if n == 2 { 0.65 } else { 0.75 + 0.12 * n as f32 };
        let a = self.rng.range(0.0, std::f32::consts::TAU);
        let centre = feet + heading(a) * rad;
        let talk_t = if leisure { self.rng.range(14.0, 40.0) } else { self.rng.range(8.0, 22.0) };
        let Some((id1, preset1)) = self.members.last().map(|m| (m.id, m.preset)) else { return };
        let mut placed = 0;
        for k in 1..n {
            let th = a + std::f32::consts::PI + k as f32 * std::f32::consts::TAU / n as f32;
            let p2 = centre + heading(th) * rad;
            let d = p2 - feet;
            let nav_ok = crate::ped_spawn::sidewalk::get().is_none_or(|sw| sw.on_strip(p2, 1.0) || leisure) && nav.is_none_or(|nv| nv.on_ped(p2) && (nv.cost_at(p2) < crate::ped_nav::SOFT_WALL || (leisure && nv.ground_at(p2) == Some(crate::ped_nav::Ground::Yard) && !nv.wet(p2))));
            let clear = w.ray(feet + Vec3::Y * 0.9, d.normalize_or_zero(), d.length() + RADIUS).is_none();
            let Some(y) = ground_near(w, p2, feet.y).filter(|y| (y - feet.y).abs() < 0.3) else { continue };
            if !nav_ok || !clear { continue; }
            self.serial += 1;
            let preset2 = self.npc25_pick_preset(cruise.len(), p2, Some(preset1));
            let sp2 = cruise[preset2] * self.rng.range(0.88, 1.12);
            let at2 = Vec3::new(p2.x, y, p2.z);
            let mut w2 = Walker::new(at2, yaw_of(centre - at2), sp2, self.serial.wrapping_mul(0x5851_F42D_4C95_7F2D) ^ self.rng.next());
            w2.idle = talk_t * self.rng.range(0.75, 1.0);
            let mut l2 = crate::ped_life::Life::new(self.serial ^ 0xA5A5);
            l2.act = crate::ped_life::Act::Talk;
            l2.decided = true;
            l2.face = Some(centre);
            let id2 = self.serial;
            let anim2 = Anim::new(Locomotion::Idle, self.rng.range(0.0, 2.0));
            self.members.push(Member { walker: w2, preset: preset2, anim: anim2, palette: Vec::new(), id: id2, fear: 0.0, dead: None, frozen: false, far_acc: 0.0, fade38: 0.0, styled: false, react: Default::default(), life: l2 });
            use crate::ped_life::{PedEvent, PedEventKind};
            self.events.push(PedEvent { id: id1, pos: feet, kind: PedEventKind::Talk, other: id2 });
            placed += 1;
        }
        if placed > 0 && let Some(m1) = self.members.iter_mut().find(|m| m.id == id1) {
            m1.walker.idle = talk_t;
            m1.walker.yaw = yaw_of(centre - feet);
            m1.walker.desired = m1.walker.yaw;
            m1.life.act = crate::ped_life::Act::Talk;
            m1.life.decided = true;
            m1.life.face = Some(centre);
            m1.life.phone_walk = false;
        }
        N118G.fetch_add(placed + 1, std::sync::atomic::Ordering::Relaxed);
        if life_log() { log::info!("crowd118 GROUP {} peds at ({:.1},{:.1}) leisure={leisure} talk {talk_t:.0}s", placed + 1, feet.x, feet.z); }
    }

    fn npc25_pick_preset(&mut self, n: usize, at: Vec3, not: Option<usize>) -> usize {
        const NPC25_VARIETY_R: f32 = 25.0;
        let b = self.preset_base.min(n.saturating_sub(1));
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("STILWATER_NPC25_VARIETY").map_or(true, |v| v.trim() != "0")) || n <= b + 1 {
            return b + self.rng.below(n - b);
        }
        let mut score = vec![0.0f32; n - b];
        for m in &self.members {
            if m.preset < b || m.preset >= n || m.dead.is_some() { continue; }
            let d = Vec3::new(m.walker.pos.x - at.x, 0.0, m.walker.pos.z - at.z).length();
            if d < NPC25_VARIETY_R { score[m.preset - b] += 1.0 + (NPC25_VARIETY_R - d) / NPC25_VARIETY_R * 2.0; }
        }
        if let Some(x) = not.filter(|x| *x >= b && *x < n) { score[x - b] += 1000.0; }
        for (a, e) in &self.only175 { for i in (*a).max(b)..(*e).min(n) { score[i - b] += 5000.0; } } // gang175: spot models never walk in the civilian crowd
        let best = score.iter().cloned().fold(f32::MAX, f32::min);
        let cands: Vec<usize> = (0..score.len()).filter(|i| score[*i] <= best + 0.5).collect();
        b + cands[self.rng.below(cands.len())]
    }

    /// peds37: the retail per-frame ped manager (sub_8240FBB0, see [`pedspawn37`]) run at TICK37: picks the spawn
    /// spots for this frame (`s37_spots`) and the at-cap recycles (`recycle`).
    fn manager37(&mut self, w: &impl RayWorld, cam: Vec3, fwd: Vec3, dt: f32, recycle: &mut Vec<u64>) {
        let Some(sw) = crate::ped_spawn::sidewalk::get() else { return };
        let f = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
        if f == Vec3::ZERO || dt <= 0.0 { return; }
        self.s37_acc = (self.s37_acc + dt).min(TICK37 * 4.0);
        let right = f.cross(Vec3::Y);
        // camera turn / motion per retail frame (TICK37), from this frame's change (FPS-independent)
        let (lp, lf) = self.s37_last.unwrap_or((cam, f));
        self.s37_last = Some((cam, f));
        let k = TICK37 / dt;
        let turn = f.dot(lf.cross(Vec3::Y)) * k; // ~yaw delta per tick, > 0 = turning right
        let mv = Vec3::new(cam.x - lp.x, 0.0, cam.z - lp.z) * k;
        let half = f32::from_bits(HFOV37.load(std::sync::atomic::Ordering::Relaxed)) * 0.5;
        let cos_half = half.cos();
        let wanted = self.target;
        while self.s37_acc >= TICK37 {
            self.s37_acc -= TICK37;
            // where (sub_8240FBB0): turning beats moving
            // mode: 0 left plane, 1 right plane, 2 forward circle
            let mode = if turn > TURN37 { 1 } else if turn < -TURN37 { 0 } else if mv.length() > MOVE37 {
                let u = mv.normalize_or_zero();
                let (df, dr) = (u.dot(f), u.dot(right));
                if dr < -DIR37 { 0 } else if dr > DIR37 { 1 } else if df > DIR37 { 2 } else { self.rng.below(2) }
            } else { self.rng.below(3) };
            let live: Vec<&Member> = self.members.iter().filter(|m| m.dead.is_none() && !recycle.contains(&m.id)).collect();
            let visible = live.iter().filter(|m| {
                let to = Vec3::new(m.walker.pos.x - cam.x, 0.0, m.walker.pos.z - cam.z);
                to.length() <= DESPAWN37 && to.normalize_or_zero().dot(f) >= cos_half
            }).count();
            let n_live = live.len() + self.s37_spots.len();
            let n = (wanted.div_ceil(2) as i64 - visible as i64).max(wanted as i64 - n_live as i64).min(1);
            if n <= 0 { self.s37_stat[5] += 1; continue; }
            let avoid: Vec<Vec3> = self.members.iter().map(|m| m.walker.pos).chain(self.s37_spots.iter().copied()).collect();
            let spot = if mode == 2 {
                sw.circle_spawn37(cam, glam::Vec2::new(f.x, f.z), FWD37_R, cos_half, &mut self.rng, &avoid)
            } else {
                let side = if mode == 1 { right } else { -right };
                let d = f * half.cos() + side * half.sin();
                sw.plane_spawn37(cam, glam::Vec2::new(d.x, d.z), SPAWN36_R, &mut self.rng, &avoid)
            };
            // stand on the collision floor within 2 m of the graph height (not resident -> no spawn this tick)
            let spot = spot.and_then(|p| w.ground(p + Vec3::Y * 2.0, Vec3::NEG_Y, 4.0).filter(|h| h.normal.y.abs() >= 0.7 && !wall_top38(w, h.point, h.point.y)).map(|h| Vec3::new(p.x, h.point.y, p.z))); // peds38: not a wall top // world122 PEDGND122
            let Some(spot) = spot else { self.s37_stat[3] += 1; continue };
            // traffic124 DENS124 (#98 USER s122 shot 09 'peds pile up when I stand still'): the plane spots sit at the 9.8 m retail
            // gate around the camera and at the cap each one recycles a far ped -> with our 100-ped crowd (retail wanted cap 26) the
            // view never holds wanted/2, so a standing player collects 1 recycled ped per tick around him (world122: 11 -> 16-18
            // within 25 m in 30-60 s). Now no new spot within DENS124_R m of the camera while that disc already holds DENS124_CAP
            // living peds (GUESSED numbers). STILWATER_DENS124=0 = old.
            if dens124_on() && Vec3::new(spot.x - cam.x, 0.0, spot.z - cam.z).length() < DENS124_R
                && live.iter().filter(|m| Vec3::new(m.walker.pos.x - cam.x, 0.0, m.walker.pos.z - cam.z).length() < DENS124_R).count() + self.s37_spots.iter().filter(|p| Vec3::new(p.x - cam.x, 0.0, p.z - cam.z).length() < DENS124_R).count() >= DENS124_CAP {
                self.s37_stat[5] += 1;
                continue;
            }
            if n_live >= wanted {
                // sub_8240E448: the eligible ped with the largest plane-5 score >= 0 (GUESSED: metres behind the camera)
                let worst = self.members.iter()
                    .filter(|m| !self.keep.contains(&m.id) && m.dead.is_none() && m.react.rag.is_none() && !recycle.contains(&m.id))
                    .map(|m| (m.id, -(Vec3::new(m.walker.pos.x - cam.x, 0.0, m.walker.pos.z - cam.z).dot(f))))
                    .filter(|&(_, behind)| behind >= 0.0)
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(id, _)| id);
                let Some(id) = worst else { self.s37_stat[4] += 1; continue };
                recycle.push(id);
                self.s37_stat[6] += 1;
            }
            self.s37_stat[mode as usize] += 1;
            self.s37_spots.push(spot);
        }
    }

    pub fn new(target: usize, seed: u64) -> Self {
        Self { members: Vec::new(), target: target.clamp(MIN_PEDS, MAX_PEDS), preset_base: 0, only175: Vec::new(), filled: false, spawn_timer: 0.0, route_budget: 0.0, rng: Rng::new(seed), serial: 0, cars: Vec::new(), cars_prev: Vec::new(), moving_cars: Vec::new(), metric_t: 0.0, events: Vec::new(), threats: Vec::new(), player_car: None, pcar_prev: None, pcar_vel: Vec3::ZERO, first_t: 0.0, jobs: Vec::new(), keep: Vec::new(), s37_acc: 0.0, s37_last: None, s37_spots: Vec::new(), s37_stat: [0; 7] } // npc21 // npc22: jobs // homie30: keep
    }

    /// Despawn far peds, top up, move everyone. `cruise[i]` = walk speed of
    /// preset `i` (its length is the preset count).
    pub fn tick(&mut self, w: &impl RayWorld, focus: Focus, cruise: &[f32], dt: f32) {
        self.tick_nav(w, focus, cruise, dt, None);
    }

    /// npc11: [`Crowd::tick`] with the ped navmesh (spawn on it, walk routes on it).
    pub fn tick_nav(&mut self, w: &impl RayWorld, focus: Focus, cruise: &[f32], dt: f32, nav: Option<&crate::ped_nav::PedNav>) {
        self.tick_water(w, focus, cruise, dt, nav, None);
    }

    /// npc20: [`Crowd::tick_nav`] with the world's water surface (no walking into the sea).
    pub fn tick_water(&mut self, w: &impl RayWorld, focus: Focus, cruise: &[f32], dt: f32, nav: Option<&crate::ped_nav::PedNav>, water: Option<&dyn Fn(f32, f32) -> Option<f32>>) {
        let nav_wanted = nav.is_some() && crate::ped_nav::enabled(); // spawn20
        let nav = nav.filter(|n| n.ready() && crate::ped_nav::enabled());
        let t_all = std::time::Instant::now(); // npc20: section timings (TICK SLOW)
        let c = focus.center;
        let view = focus.view;
        if let Ok(mut h) = PEDS28_HIST.lock() { // peds28: live distance histogram (20 m bins) + far-in-view count
            h.0 += dt;
            if h.0 >= 10.0 {
                h.0 = 0.0;
                let mut b = [0u32; 8];
                let mut far_view = 0;
                for m in self.members.iter().filter(|m| m.dead.is_none()) {
                    let d = Vec3::new(m.walker.pos.x - c.x, 0.0, m.walker.pos.z - c.z);
                    b[((d.length() / 20.0) as usize).min(7)] += 1;
                    if let Some((cam, fwd)) = view {
                        let to = Vec3::new(m.walker.pos.x - cam.x, 0.0, m.walker.pos.z - cam.z);
                        if to.length() > 50.0 && to.normalize_or_zero().dot(Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero()) > 0.8 { far_view += 1; }
                    }
                }
                log::info!("peds28 HIST wide={} n={} target={} spawns10s={} bins20m={:?} far_in_view(>50m)={far_view}", peds28_wide(), self.members.len(), self.target, h.2, b);
                { use std::sync::atomic::Ordering::Relaxed; log::info!("peds38 GROUND walltop_rejects={} ejects={} FADE started={} live_fading={}", N38[0].swap(0, Relaxed), N38[1].swap(0, Relaxed), N38[2].swap(0, Relaxed), self.members.iter().filter(|m| m.fade38 > 0.0).count()); } // peds38
                { // peds39: crowd spacing / clumps / pop metrics
                    use std::sync::atomic::Ordering::Relaxed;
                    let live: Vec<&Member> = self.members.iter().filter(|m| m.dead.is_none() && m.fade38 <= 0.0).collect();
                    let mut nn: Vec<f32> = Vec::with_capacity(live.len());
                    let (mut close, mut clump) = (0, 0);
                    for (i, a) in live.iter().enumerate() {
                        let mut best = f32::MAX;
                        let mut within5 = 0;
                        for (j, b) in live.iter().enumerate() {
                            if i == j { continue; }
                            let dd = Vec3::new(a.walker.pos.x - b.walker.pos.x, 0.0, a.walker.pos.z - b.walker.pos.z).length();
                            if dd < best { best = dd; }
                            if dd < 5.0 { within5 += 1; }
                        }
                        if best < 2.0 && a.life.act != crate::ped_life::Act::Talk { close += 1; }
                        if within5 >= 3 { clump += 1; }
                        nn.push(best);
                    }
                    nn.sort_by(f32::total_cmp);
                    let q = |f: f32| nn.get(((nn.len() as f32 - 1.0) * f).round().max(0.0) as usize).copied().unwrap_or(0.0);
                    let near: Vec<&&Member> = live.iter().filter(|m| Vec3::new(m.walker.pos.x - c.x, 0.0, m.walker.pos.z - c.z).length() < 45.0).collect();
                    let idle = near.iter().filter(|m| !m.walker.walking()).count();
                    let mind = N39[2].swap(u32::MAX, Relaxed);
                    log::info!("peds39 CROWD n={} nn_p10/p50/p90={:.1}/{:.1}/{:.1} close<2m(not talking)={close} clump(3+ within 5m)={clump} near45={} idle45={idle} | pop_in_visible={} nearest={} pop_out_in_view={} | routes={} uturns={} flow39={} clears noground/stuck/navedge/hold={:?} navedge40 rescue/lost={:?}", live.len(), q(0.1), q(0.5), q(0.9), near.len(), N39[0].swap(0, Relaxed), if mind == u32::MAX { "-".to_string() } else { format!("{:.0}m", mind as f32 / 10.0) }, N39[1].swap(0, Relaxed), N39F[0].swap(0, Relaxed), N39F[1].swap(0, Relaxed), flow39(), [N39R[0].swap(0, Relaxed), N39R[1].swap(0, Relaxed), N39R[2].swap(0, Relaxed), N39R[3].swap(0, Relaxed)], [N40[0].swap(0, Relaxed), N40[1].swap(0, Relaxed)]); // peds40
                }
                if pedspawn37() { log::info!("peds37 MGR left/right/fwd={:?} nospot={} norecycle={} full={} recycled={}", &self.s37_stat[..3], self.s37_stat[3], self.s37_stat[4], self.s37_stat[5], self.s37_stat[6]); self.s37_stat = [0; 7]; }
                h.2 = 0;
            }
        }
        // peds36: retail recycle (sub_8240E448): at the cap, the ped farthest behind the camera goes (one per interval).
        let mut recycle36 = None;
        let mut recycle37: Vec<u64> = Vec::new(); // peds37
        self.s37_spots.clear(); // peds37
        if pedspawn37() && self.filled && let Some((cam, fwd)) = view {
            self.manager37(w, cam, fwd, dt, &mut recycle37);
        } else if pedspawn36() && self.filled && self.members.len() >= self.target && let Some((cam, fwd)) = view {
            let f = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
            if self.spawn_timer <= 0.0 {
                recycle36 = self.members.iter()
                    .filter(|m| !self.keep.contains(&m.id) && m.dead.is_none() && m.react.rag.is_none())
                    .map(|m| (m.id, -(Vec3::new(m.walker.pos.x - cam.x, 0.0, m.walker.pos.z - cam.z).dot(f))))
                    .filter(|&(_, behind)| behind > RECYCLE36)
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(id, _)| id);
                if recycle36.is_some() { self.spawn_timer = SPAWN_INTERVAL; }
            }
        }
        let cos_half38 = (f32::from_bits(HFOV37.load(std::sync::atomic::Ordering::Relaxed)) * 0.5).cos(); // peds38
        // crowd118: peds in the view cone (count + 2 s log with distance bins and clear-line-of-sight count), and the retail
        // behind-camera recycle at the cap while the view holds less than C118_VIEW_SHARE of the target.
        let mut low118 = false;
        if let Some((cam, fwd)) = view {
            let f = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
            let mut bins = [0u32; 4];
            let mut in_view = 0usize;
            for m in self.members.iter().filter(|m| m.dead.is_none() && m.fade38 <= 0.0) {
                let to = Vec3::new(m.walker.pos.x - cam.x, 0.0, m.walker.pos.z - cam.z);
                let d = to.length();
                if d > 0.5 && to.dot(f) / d >= cos_half38 {
                    if d < 110.0 { in_view += 1; }
                    bins[if d < 30.0 { 0 } else if d < 60.0 { 1 } else if d < 100.0 { 2 } else { 3 }] += 1;
                }
            }
            let log_now = if let Ok(mut g) = C118.lock() { g.0 = in_view; g.1 += dt; if g.1 >= 2.0 { g.1 = 0.0; true } else { false } } else { false };
            if log_now {
                let los = self.members.iter().filter(|m| m.dead.is_none()).filter(|m| {
                    let t = m.walker.pos + Vec3::Y * 1.6 - cam;
                    let fl = Vec3::new(t.x, 0.0, t.z);
                    let d = t.length();
                    d > 0.5 && d < 150.0 && fl.normalize_or_zero().dot(f) >= cos_half38 && w.ray(cam, t / d, d - 0.4).is_none()
                }).count();
                log::info!("crowd118 view: on={} live={} target={} in_view_cone bins<30/30-60/60-100/100+={:?} in_view110={in_view} los_visible={los} grouped2s={} cam ({:.1},{:.1},{:.1})", crowd118(), self.members.len(), self.target, bins, N118G.swap(0, std::sync::atomic::Ordering::Relaxed), cam.x, cam.y, cam.z);
            }
            if crowd118() && self.filled {
                low118 = (in_view as f32) < self.target as f32 * C118_VIEW_SHARE;
                if low118 && self.members.len() >= self.target && self.spawn_timer <= 0.0 {
                    if let Some(id) = self.members.iter()
                        .filter(|m| !self.keep.contains(&m.id) && m.dead.is_none() && m.react.rag.is_none() && m.life.act != crate::ped_life::Act::Talk)
                        .map(|m| (m.id, -(Vec3::new(m.walker.pos.x - cam.x, 0.0, m.walker.pos.z - cam.z).dot(f))))
                        .filter(|&(_, behind)| behind > 40.0)
                        .max_by(|a, b| a.1.total_cmp(&b.1))
                        .map(|(id, _)| id) { recycle37.push(id); }
                }
            }
        }
        self.members.retain_mut(|m| { // peds38: retain_mut (fade timer)
            if recycle36 == Some(m.id) || recycle37.contains(&m.id) { return false; } // peds36 // peds37
            if self.keep.contains(&m.id) { return true; } // homie30: homies stay
            let d = m.walker.pos - c;
            let flat = Vec3::new(d.x, 0.0, d.z).length();
            // npc23: a ragdolled ped stays (no lost / water / unseen recycling mid-fall).
            if m.react.rag.is_some() {
                let keep = flat <= if peds28_wide() { W_DESPAWN } else { DESPAWN } && d.y.abs() < 40.0 && m.dead.is_none_or(|t| t < DEAD_SECONDS);
                if !keep {
                    log::info!("npc23 RAGDOLL ped {} removed (flat {flat:.1} dy {:.1})", m.id, d.y);
                }
                return keep;
            }
            // people14: recycle far peds the camera cannot see (dead bodies stay until DEAD_SECONDS).
            let unseen_far = !pedspawn37() && flat > if peds28_wide() { W_RECYCLE } else { RECYCLE } // peds28 // peds37: retail has no unseen recycle
                && m.dead.is_none()
                && view.is_some_and(|(cam, fwd)| {
                    let to = Vec3::new(m.walker.pos.x - cam.x, 0.0, m.walker.pos.z - cam.z).normalize_or_zero();
                    to.dot(Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero()) < 0.4
                });
            // npc19: walkers stuck 4 times in a row are recycled once the camera does not see them.
            let lost = m.walker.lost && m.dead.is_none() && view.is_some_and(|(cam, fwd)| {
                let to = Vec3::new(m.walker.pos.x - cam.x, 0.0, m.walker.pos.z - cam.z);
                to.length() > 20.0 && to.normalize_or_zero().dot(Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero()) < 0.3
            });
            // npc20: a ped standing in the water (spawned on the sea floor / pushed in) leaves:
            // at once when deeper than knee height, else as soon as the camera looks away.
            let depth = if m.dead.is_none() { wet_depth(w, water, m.walker.pos) } else { 0.0 };
            let unseen = view.is_none_or(|(cam, fwd)| {
                let to = Vec3::new(m.walker.pos.x - cam.x, 0.0, m.walker.pos.z - cam.z).normalize_or_zero();
                to.dot(Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero()) < 0.4
            });
            let drowned = depth > 0.6 || (depth > WET + 0.1 && unseen);
            // peds37: retail despawn = > 90 m from the camera focus (sub_8240FA90)
            let flat = if pedspawn37() { view.map_or(flat, |(cam, _)| Vec3::new(m.walker.pos.x - cam.x, 0.0, m.walker.pos.z - cam.z).length().min(DESPAWN37 + 0.1)) } else { flat };
            // peds38: retail 1 s fade-out of a far ped the camera sees (sub_824517A0(ped, 1000, 1))
            let far = flat > if peds28_wide() { W_DESPAWN } else { DESPAWN };
            if pedfade38() && m.dead.is_none() && !unseen_far && !lost && !drowned && d.y.abs() < 40.0 {
                if m.fade38 > 0.0 {
                    m.fade38 -= dt;
                    return m.fade38 > 0.0;
                }
                let seen = view.is_some_and(|(cam, fwd)| {
                    let to = Vec3::new(m.walker.pos.x - cam.x, 0.0, m.walker.pos.z - cam.z).normalize_or_zero();
                    to.dot(Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero()) >= cos_half38
                });
                if far && seen {
                    m.fade38 = FADE38;
                    N38[2].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    return true;
                }
            }
            let keep = !far && !unseen_far && !lost && !drowned && d.y.abs() < 40.0 && m.dead.is_none_or(|t| t < DEAD_SECONDS); // combat
            // peds39: count peds that vanish inside the view cone without a fade (pop-out metric)
            if !keep && m.dead.is_none() && view.is_some_and(|(cam, fwd)| {
                let to = Vec3::new(m.walker.pos.x - cam.x, 0.0, m.walker.pos.z - cam.z);
                to.length() < 150.0 && to.normalize_or_zero().dot(Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero()) >= cos_half38
            }) { N39[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
            keep
        });
        let t_spawn0 = std::time::Instant::now(); // npc20
        if !cruise.is_empty() {
            self.spawn_timer -= dt;
            let first = !self.filled;
            let mut budget = if first { self.target } else { usize::from(self.spawn_timer <= 0.0) };
            if crowd118() && !first && budget > 0 { budget = (1 + self.target.saturating_sub(self.members.len()) / 8).min(4); } // crowd118: burst refill
            let s37 = pedspawn37() && !first; // peds37: the manager found the spots (one per retail tick)
            if s37 { budget = self.s37_spots.len(); }
            let mut tries = 0;
            while self.members.len() < self.target && budget > 0 && tries < self.target * 3 && !(!cfg!(test) && tries > 0 && t_spawn0.elapsed().as_micros() > 2500) { // peds38: no wall-clock cut in unit tests (debug build) // npc18: was *2 // npc21: <= 2.5 ms per frame (first fill took 29.6 ms in one frame)
                tries += 1;
                let avoid: Vec<Vec3> = self.members.iter().map(|m| m.walker.pos).chain(focus.player).collect();
                let (ring, view) = if first { ((FIRST_MIN, FIRST_MAX), None) } else { ((SPAWN_MIN, SPAWN_MAX), focus.view) };
                // npc19: half of the first fill on the streets right around the player (retail: people
                // in sight as soon as the game starts), the rest over the whole populated disc.
                let ring = if first && tries % 2 == 0 { (FIRST_MIN, 24.0) } else { ring };
                // peds28: wide population - first fill / top-ups also spread far down the streets.
                // peds28: the near ring first until it holds the old (bubble) crowd, then far down the streets.
                let near_n = if peds28_wide() { self.members.iter().filter(|m| Vec3::new(m.walker.pos.x - c.x, 0.0, m.walker.pos.z - c.z).length() < W_NEAR_MAX).count() } else { 0 };
                let near_want = if crowd141() { C141_RAW.load(std::sync::atomic::Ordering::Relaxed).div_ceil(2).max(1) } else { (self.target as f32 / W_SCALE * 0.9) as usize }; // crowd141: retail visible quota near
                let ring = if pedspawn36() && !first { (SPAWN36_MIN, SPAWN36_R) } else { ring }; // peds36: retail 9.8 m camera gate
                let ring = if !peds28_wide() || ring.1 <= 24.0 { ring } else if near_n < near_want && (tries % 3 != 0 || self.rng.unit() < W_NEAR_SHARE) { (if first { FIRST_MIN } else { W_SPAWN_MIN }, W_NEAR_MAX) } else { (W_NEAR_MAX, W_SPAWN_MAX) };
                // npc18: the people14 "half of the first fill into a disc 6..24 m ahead of the camera"
                // made the crowd one bunch in front of the player (user s18 church_peds_car.png).
                // Retail ambient spawning spreads the population over the whole streamed area
                // around the player: area-uniform ring + reject spots in crowded places (more
                // than 1 ped within SPREAD m), so the peds end up spread over every street.
                let at = if pedspawn36() && !first { view.map_or(c, |(cam, _)| cam) } else { c }; // peds36: around the camera
                // crowd118: retail FORWARD spawn (sidewalks ~80 m ahead in the view cone), mostly while the view is thin.
                let (at, ring) = match focus.view {
                    Some((cam, fwd)) if crowd118() && !first && self.rng.unit() < if low118 { 0.6 } else { 0.15 } => {
                        let f = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
                        let a = Vec3::new(cam.x, c.y, cam.z) + f * 95.0;
                        if Vec3::new(a.x - c.x, 0.0, a.z - c.z).length() < W_DESPAWN - 35.0 { (a, (0.0, 30.0)) } else { (at, ring) }
                    }
                    _ => (at, ring),
                };
                // spawn20: ped_spawn::pick = navmesh-only (no raycast fallback while the ped mesh loads),
                // rejects water / road / indoor / roof / off-mesh and in-sight pop-in (top-ups).
                // crowd21: LEISURE_SHARE of the spawns (and every failed sidewalk pick on odd tries) look for a
                // dry grass / sand spot instead: people standing / chatting on the beach lawn, sand, church lawn.
                let leisure_first = !s37 && self.rng.unit() < LEISURE_SHARE; // peds37
                let mut leisure = false;
                let mut spot = None;
                if leisure_first {
                    spot = crate::ped_spawn::pick_leisure(w, nav, water, at, &mut self.rng, ring, view, &avoid); // crowd21
                    leisure = spot.is_some();
                }
                if s37 {
                    spot = self.s37_spots.pop(); // peds37
                    if spot.is_none() { break; }
                } else if spot.is_none() {
                    spot = crate::ped_spawn::pick(w, nav, nav_wanted, water, at, &mut self.rng, ring, view, &avoid); // spawn20
                }
                if spot.is_none() && !s37 && !leisure_first && tries % 2 == 1 {
                    spot = crate::ped_spawn::pick_leisure(w, nav, water, at, &mut self.rng, ring, view, &avoid); // crowd21
                    leisure = spot.is_some();
                }
                let Some(feet) = spot else { continue };
                // npc25 (s25-ped_sidewalk): the nav mesh is static - reject a spot a parked / traffic car stands on.
                if !spawn_clear_of_vehicles(w, feet) {
                    continue;
                }
                if wet_depth(w, water, feet) > WET {
                    continue; // npc20: never spawn on the sea floor (spawn20 may move this into the spawn pick)
                }
                // npc18: local density cap (relaxed on later tries so the target is still reached).
                let near = self.members.iter().filter(|m| Vec3::new(m.walker.pos.x - feet.x, 0.0, m.walker.pos.z - feet.z).length() < SPREAD).count();
                if !s37 && near > usize::from(tries > self.target) + usize::from(tries > self.target * 3 / 2) { // peds37: retail has no density cap
                    continue;
                }
                if spawn_log() {
                    let d = Vec3::new(feet.x - c.x, 0.0, feet.z - c.z);
                    log::info!("npc18 SPAWN first={first} d={:.1} ang={:.0} at ({:.1},{:.1},{:.1}) near={near}", d.length(), d.x.atan2(d.z).to_degrees(), feet.x, feet.y, feet.z);
                }
                budget -= 1;
                // peds39: visible pop-in metric (top-up spawned in the view cone with a clear line of sight)
                if !first && let Some((cam, fwd)) = focus.view {
                    let to = feet + Vec3::Y * 1.6 - cam;
                    let fl = Vec3::new(to.x, 0.0, to.z);
                    if fl.normalize_or_zero().dot(Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero()) >= cos_half38 && w.ray(cam, to.normalize_or_zero(), (to.length() - 0.5).max(0.1)).is_none() {
                        N39[0].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        N39[2].fetch_min((fl.length() * 10.0) as u32, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                self.spawn_timer = if crowd118() { C118_TICK } else if peds28_wide() { SPAWN_INTERVAL / W_SCALE } else { SPAWN_INTERVAL }; // peds28 // crowd118
                if let Ok(mut h) = PEDS28_HIST.lock() { h.2 += 1; } // peds28: spawn count
                if peds28_wide() || spawn_log() { log::info!("peds28 SPAWN d={:.0} first={first}", Vec3::new(feet.x - c.x, 0.0, feet.z - c.z).length()); }
                let preset = self.npc25_pick_preset(cruise.len(), feet, None); // npc25: least-seen model nearby (was uniform random = clone clumps) // crowd24: district set
                let speed = cruise[preset] * self.rng.range(0.88, 1.12);
                self.serial += 1;
                let yaw = self.rng.range(-std::f32::consts::PI, std::f32::consts::PI);
                let mut walker = Walker::new(feet, yaw, speed, self.serial.wrapping_mul(0x5851_F42D_4C95_7F2D) ^ self.rng.next());
                if self.rng.unit() < 0.2 {
                    walker.idle = self.rng.range(0.5, 4.0);
                }
                if leisure {
                    walker.idle = self.rng.range(15.0, 40.0); // crowd21: hangs out on the lawn / sand a while (world26: was 25..70 s, ~45% of the church crowd stood still)
                }
                let anim = Anim::new(Locomotion::Idle, self.rng.range(0.0, 2.0));
                self.members.push(Member { walker, preset, anim, palette: Vec::new(), id: self.serial, fear: 0.0, dead: None, frozen: false, far_acc: 0.0, fade38: 0.0, styled: false, react: Default::default(), life: crate::ped_life::Life::new(self.serial ^ 0xA5A5) }); // melee17: react // npc19: life
                // npc19: retail streets have people walking on the phone and small groups
                // standing and chatting (spawned together), not only lone walkers.
                if let Some(m) = self.members.last_mut() {
                    m.life.phone_walk = self.rng.unit() < 0.10;
                }
                if crowd118() { self.group118(w, nav, cruise, feet, leisure); } else // crowd118: chat circles of 2-5
                if self.rng.unit() < if leisure { 0.4 } else { 0.15 } && self.members.len() < self.target { // crowd21: leisure 0.5 (world26: 0.4 / street 0.25 -> 0.15: fewer static pairs)
                    let a = self.rng.range(0.0, std::f32::consts::TAU);
                    let d = heading(a) * self.rng.range(1.1, 1.5);
                    let p2 = feet + d;
                    let nav_ok = crate::ped_spawn::sidewalk::get().is_none_or(|sw| sw.on_strip(p2, 1.0)) && nav.is_none_or(|n| n.on_ped(p2) && (n.cost_at(p2) < crate::ped_nav::SOFT_WALL || (leisure && n.ground_at(p2) == Some(crate::ped_nav::Ground::Yard) && !n.wet(p2)))); // crowd21: leisure on grass
                    let clear = w.ray(feet + Vec3::Y * 0.9, d.normalize_or_zero(), d.length() + RADIUS).is_none();
                    if nav_ok && clear && let Some(y) = ground_near(w, p2, feet.y).filter(|y| (y - feet.y).abs() < 0.3) {
                        let talk_t = if leisure { self.rng.range(14.0, 40.0) } else { self.rng.range(8.0, 22.0) }; // world26: street pairs chat shorter
                        self.serial += 1;
                        let preset2 = self.npc25_pick_preset(cruise.len(), p2, Some(preset)); // npc25: partner never the same model // crowd24
                        let sp2 = cruise[preset2] * self.rng.range(0.88, 1.12);
                        let at2 = Vec3::new(p2.x, y, p2.z);
                        let mut w2 = Walker::new(at2, yaw_of(-d), sp2, self.serial.wrapping_mul(0x5851_F42D_4C95_7F2D) ^ self.rng.next());
                        w2.idle = talk_t * self.rng.range(0.75, 1.0);
                        let mut l2 = crate::ped_life::Life::new(self.serial ^ 0xA5A5);
                        l2.act = crate::ped_life::Act::Talk;
                        l2.decided = true;
                        l2.face = Some(feet);
                        let id2 = self.serial;
                        let anim2 = Anim::new(Locomotion::Idle, self.rng.range(0.0, 2.0));
                        let id1 = {
                            let m1 = self.members.last_mut().expect("just pushed");
                            m1.walker.idle = talk_t;
                            m1.walker.yaw = yaw_of(d);
                            m1.walker.desired = m1.walker.yaw;
                            m1.life.act = crate::ped_life::Act::Talk;
                            m1.life.decided = true;
                            m1.life.face = Some(at2);
                            m1.life.phone_walk = false;
                            m1.id
                        };
                        self.members.push(Member { walker: w2, preset: preset2, anim: anim2, palette: Vec::new(), id: id2, fear: 0.0, dead: None, frozen: false, far_acc: 0.0, fade38: 0.0, styled: false, react: Default::default(), life: l2 });
                        use crate::ped_life::{PedEvent, PedEventKind};
                        self.events.push(PedEvent { id: id1, pos: feet, kind: PedEventKind::Talk, other: id2 });
                        if life_log() {
                            log::info!("npc19 GROUP spawn {id1}+{id2} at ({:.1},{:.1}) talk {talk_t:.0}s", feet.x, feet.z);
                        }
                    }
                }
            }
            // npc21: the first fill now spans a few frames (time cap above): done when full or after 2 s.
            if first {
                self.first_t += dt.max(0.0);
                if self.members.len() >= self.target || (self.first_t > 2.0 && !self.members.is_empty()) {
                    self.filled = true;
                }
            }
            let _ = &mut budget;
        }
        let t_spawn = t_spawn0.elapsed().as_secs_f32() * 1000.0; // npc20
        let t_route0 = std::time::Instant::now(); // npc20
        let positions: Vec<Vec3> = self.members.iter().map(|m| m.walker.pos).collect();
        // npc19: moving traffic cars (speed from last frame's nearest car); parked / waiting cars do not count.
        self.moving_cars = self
            .cars
            .iter()
            .filter(|(p, _)| {
                let d = self.cars_prev.iter().map(|q| (*q - *p).length()).fold(f32::MAX, f32::min);
                dt > 1e-4 && d < 4.0 && d / dt > 1.5
            })
            .copied()
            .collect();
        // npc21: threats = moving traffic cars with speed + the player's car (velocity from its motion).
        self.threats.clear();
        for (p, f) in &self.cars {
            let d = self.cars_prev.iter().map(|q| (*q - *p).length()).fold(f32::MAX, f32::min);
            let dir = Vec3::new(f.x, 0.0, f.z).normalize_or_zero();
            // car125 PEDHIT125: d/dt above 60 m/s = a snapped / recycled / re-matched car, not a speed (USER log c125_dir1:
            // 'npc21 DODGE ... car 169.2 m/s', '205.3 m/s') -> no threat this frame (else: a 3 m/s car 'kills' a ped).
            if dt > 1e-4 && d < 4.0 && d / dt > 1.5 && dir != Vec3::ZERO && !(pedhit125_on() && d / dt > 60.0) {
                self.threats.push(Threat { pos: *p, dir, speed: d / dt });
            }
        }
        match (self.player_car, self.pcar_prev) {
            (Some(p), Some(q)) if dt > 1e-4 && (p - q).length() < 6.0 => {
                let v = Vec3::new(p.x - q.x, 0.0, p.z - q.z) / dt;
                let k = 1.0 - (-dt / 0.08).exp();
                self.pcar_vel += (v - self.pcar_vel) * k;
                let sp = self.pcar_vel.length();
                if sp > 1.5 {
                    self.threats.push(Threat { pos: p, dir: self.pcar_vel / sp, speed: sp });
                }
            }
            _ => self.pcar_vel = Vec3::ZERO,
        }
        self.pcar_prev = self.player_car;
        self.cars_prev = self.cars.iter().map(|(p, _)| *p).collect();
        // npc11: plan routes. motion13 (s13-fpsaudit): 240 decisions per REAL second
        // (= the old 4 per frame at 60 fps), not a per-render-frame quota.
        // peds34: retail sidewalking - routes follow the bbcity sidewalk graph (edge strips, node to node),
        // not 1 m grid searches over the FPBB navmesh (which also covers fenced lots / construction sites).
        let sw34 = crate::ped_spawn::sidewalk::get();
        if let Some(sw) = sw34 {
            let road140 = nav.filter(|n| n.ready()).map(|n| move |p: Vec3| n.ground_at(p).map(|g| matches!(g, crate::ped_nav::Ground::Road))); // car140 XWALK140
            let mut budget34 = 48usize; // cheap (grid lookup + graph walk), capped per frame anyway
            for m in &mut self.members {
                if budget34 == 0 {
                    break;
                }
                let wk = &mut m.walker;
                if m.dead.is_none() && !m.frozen && wk.route.is_empty() && wk.idle <= 0.0 && wk.flee_from.is_none() {
                    budget34 -= 1;
                    // peds39: continue the last route (same direction / lateral offset) when the ped is still where it ended
                    let cont = if flow39() { wk.sw39.filter(|&(e, t, f, s)| e < sw.edges.len() && { let p = sw.strip_point(e, t, if f { s } else { 1.0 - s }); Vec3::new(p.x - wk.pos.x, 0.0, p.z - wk.pos.z).length() < 3.0 }) } else { None };
                    let planned = if flow39() { sw.route39x(wk.pos, cont, &mut self.rng, (15.0, 60.0), road140.as_ref().map(|f| f as &dyn Fn(Vec3) -> Option<bool>)).map(|(r, c)| (r, Some(c))) /* car140 XWALK140: + road test */ } else { sw.route(wk.pos, &mut self.rng, (15.0, 60.0)).map(|r| (r, None)) };
                    if let Some((r, c)) = planned {
                        { // peds39: U-turn metric (a walking ped whose new route starts behind it)
                            use std::sync::atomic::Ordering::Relaxed;
                            N39F[0].fetch_add(1, Relaxed);
                            if let Some(q) = r.get(1).or(r.first()) && wk.speed > 0.3 && Vec3::new(q.x - wk.pos.x, 0.0, q.z - wk.pos.z).normalize_or_zero().dot(heading(wk.yaw)) < -0.3 { N39F[1].fetch_add(1, Relaxed); }
                        }
                        wk.sw39 = c;
                        wk.route = r;
                        wk.arrival_decided = false;
                        wk.route_fail = 0;
                    } else {
                        // > 40 m from any sidewalk (knocked / fled far off): pause, then recycled when unseen
                        wk.idle = 1.0;
                        wk.route_fail = wk.route_fail.saturating_add(1);
                        wk.lost |= wk.route_fail >= 3;
                    }
                }
            }
            if std::env::var("STILWATER_XWALK140_DIAG").is_ok_and(|v| v.trim() == "1") { /* car140 diag (#208): calm walkers on a road-crossing strip (XWALK140 road140 / lane edge) */
                static T: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
                let due = T.lock().map(|mut t| { let d = t.is_none_or(|x| x.elapsed().as_secs_f32() > 5.0); if d { *t = Some(std::time::Instant::now()); } d }).unwrap_or(false);
                if due {
                    let (mut road, mut all) = (0, 0);
                    for m in self.members.iter().filter(|m| m.dead.is_none() && m.walker.flee_from.is_none()) {
                        all += 1;
                        if let Some((e, _, _)) = sw.nearest_edge(m.walker.pos, 1.5) && (sw.edges[e].road140 || sw.edges[e].lane) && sw.on_strip140(e, m.walker.pos) { road += 1; }
                    }
                    log::info!("xwalk140 diag: {road} of {all} calm peds on a road-crossing strip, on {}", crate::ped_spawn::sidewalk::xwalk140_on());
                }
            }
            self.jobs.clear();
        } else if let Some(n) = nav {
            // people15 (perf, s15-rev_people15): at most 2 queued decisions (was 32: one long frame
            // queued 32 Dijkstra searches into the next frame).
            self.route_budget = (self.route_budget + dt.max(0.0) * 240.0).min(2.0);
            let mut budget = self.route_budget.floor() as usize;
            self.route_budget -= budget as f32;
            // nav20: hard 3 ms per frame for all route searches (qa19 PEDS SLOW 500-700 ms).
            n.set_deadline(Some(std::time::Instant::now() + std::time::Duration::from_micros(3000)));
            n.log_route_stats();
            // npc22: resumable grid searches. Each frame all searches in flight share POP_BUDGET
            // heap pops (~1 us each) and continue next frame where they stopped (they used to run
            // to the 3 ms deadline and restart from scratch). STILWATER_NPC22_ASYNC=0 = old path.
            let async_on = npc22_async();
            if async_on {
                let mut pops = NPC22_POP_BUDGET;
                let jobs = std::mem::take(&mut self.jobs);
                let mut keep = Vec::with_capacity(jobs.len());
                for (id, mut job) in jobs {
                    let Some(m) = self.members.iter_mut().find(|m| m.id == id) else { continue };
                    let wk = &mut m.walker;
                    if !(m.dead.is_none() && !m.frozen && wk.route.is_empty() && wk.idle <= 0.0 && wk.flee_from.is_none()) {
                        continue;
                    }
                    if pops == 0 || n.past_deadline() {
                        keep.push((id, job));
                        continue;
                    }
                    let before = job.popped();
                    let st = n.grid_resume(&mut job, pops, false);
                    pops = pops.saturating_sub(job.popped() - before);
                    match st {
                        crate::ped_nav::GridStep::Pending => keep.push((id, job)),
                        crate::ped_nav::GridStep::Done(r) => {
                            wk.route = r;
                            wk.arrival_decided = false;
                            wk.route_fail = 0;
                        }
                        crate::ped_nav::GridStep::Fail => {
                            // Second goal (like PedNav::route_inner), then give up like a failed search.
                            if job.tries < 1 && let Some(mut j2) = n.grid_begin(wk.pos, &mut self.rng, (15.0, 60.0)) {
                                j2.tries = job.tries + 1;
                                keep.push((id, j2));
                            } else if n.cost_at(wk.pos) >= crate::ped_nav::SOFT_WALL || n.wet(wk.pos) {
                                // off good ground: the synchronous route() (triangle fallback) next frame
                                wk.route_fail = wk.route_fail.saturating_add(1);
                                wk.lost |= wk.route_fail >= 5;
                                NPC22_SYNC_NEXT.with(|c| c.borrow_mut().push(id));
                            } else {
                                wk.idle = 1.0;
                                wk.route_fail = wk.route_fail.saturating_add(1);
                                wk.lost |= wk.route_fail >= 5;
                            }
                        }
                    }
                }
                self.jobs = keep;
            }
            let sync_ids: Vec<u64> = NPC22_SYNC_NEXT.with(|c| std::mem::take(&mut *c.borrow_mut()));
            for m in &mut self.members {
                if budget == 0 || n.past_deadline() {
                    break;
                }
                let wk = &mut m.walker;
                if m.dead.is_none() && !m.frozen && wk.route.is_empty() && wk.idle <= 0.0 && wk.flee_from.is_none() {
                    if async_on && self.jobs.iter().any(|(id, _)| *id == m.id) {
                        continue; // npc22: search in flight
                    }
                    budget -= 1;
                    if async_on && !sync_ids.contains(&m.id) {
                        // npc22: start a resumable search (runs from next frame's pop budget)
                        if let Some(j) = n.grid_begin(wk.pos, &mut self.rng, (15.0, 60.0)) {
                            self.jobs.push((m.id, j));
                            continue;
                        }
                    }
                    if let Some(r) = n.route(wk.pos, &mut self.rng, (15.0, 60.0)) {
                        wk.route = r;
                        wk.arrival_decided = false; // motion13
                        wk.route_fail = 0; // npc20
                    } else if !n.past_deadline() {
                        // npc20: a search cut by the frame deadline is retried next frame (it used to
                        // park the ped for 1 s = peds frozen in place). Real failures: short pause,
                        // and a ped that never finds a route (off the mesh, in the sea) is recycled.
                        wk.idle = 1.0;
                        wk.route_fail = wk.route_fail.saturating_add(1);
                        wk.lost |= wk.route_fail >= 5;
                    }
                }
            }
            n.set_deadline(None); // nav20
        }
        let t_route = t_route0.elapsed().as_secs_f32() * 1000.0; // npc20
        let t_step0 = std::time::Instant::now(); // npc20
        let mut step_max = (0.0f32, 0u64); // npc20: slowest single walker step
        for (i, m) in self.members.iter_mut().enumerate() {
            // combat: bodies lie still, fear wears off.
            if let Some(t) = &mut m.dead {
                *t += dt;
                continue;
            }
            if m.frozen || m.react.busy() { // melee17: reaction clips own the body
                continue;
            }
            if m.fear > 0.0 {
                m.fear -= dt;
                if m.fear <= 0.0 {
                    m.walker.flee_from = None;
                }
            }
            // people15 (perf): walkers > 45 m from the camera step at 20 Hz of real time.
            let far = focus.view.is_some_and(|(cam, _)| (m.walker.pos - cam).length_squared() > 45.0 * 45.0) && m.walker.flee_from.is_none();
            let sdt = if far {
                m.walker.far_step += dt.max(0.0);
                if m.walker.far_step < 0.05 {
                    continue;
                }
                std::mem::take(&mut m.walker.far_step)
            } else {
                dt + std::mem::take(&mut m.walker.far_step)
            };
            let others: Vec<Vec3> =
                positions.iter().enumerate().filter(|(j, p)| *j != i && (**p - m.walker.pos).length_squared() < PASS_RANGE * PASS_RANGE).map(|(_, p)| *p).collect(); // npc17: was 2 m
            let player = if m.react.fighting() { None } else { focus.player }; // melee17: fighters do not step aside
            let ts = std::time::Instant::now(); // npc20
            m.walker.step(w, Around { player, others: &others, nav, cars: &self.moving_cars, water }, sdt); // npc19: cars
            let ms = ts.elapsed().as_secs_f32() * 1000.0;
            if ms > step_max.0 {
                step_max = (ms, m.id);
            }
        }
        let t_step = t_step0.elapsed().as_secs_f32() * 1000.0; // npc20
        let t_life0 = std::time::Instant::now();
        self.life_think(focus, dt, nav); // npc19
        let t_life = t_life0.elapsed().as_secs_f32() * 1000.0; // npc20
        crate::perf15::sub("peds.t.spawn", t_spawn);
        crate::perf15::sub("peds.t.route", t_route);
        crate::perf15::sub("peds.t.step", t_step);
        crate::perf15::sub("peds.t.life", t_life);
        let total = t_all.elapsed().as_secs_f32() * 1000.0;
        if total > 15.0 {
            let dbg = self.members.iter().find(|m| m.id == step_max.1).map(|m| format!("pos ({:.1},{:.1},{:.1}) route {} idle {:.1} stuck {} curb {:.1}", m.walker.pos.x, m.walker.pos.y, m.walker.pos.z, m.walker.route.len(), m.walker.idle, m.walker.stuck_n, m.walker.curb)).unwrap_or_default();
            log::warn!("npc20 TICK SLOW {total:.1} ms: spawn {t_spawn:.1} route {t_route:.1} step {t_step:.1} (max one {:.1} id {} {dbg}) life {t_life:.1} peds {}", step_max.0, step_max.1, self.members.len());
        }
    }

    /// npc19: what standing peds do (talk pairs, phone, warm hands, look at the player) and
    /// reactions to the player bumping into them and to cars coming at them.
    fn life_think(&mut self, focus: Focus, dt: f32, nav: Option<&crate::ped_nav::PedNav>) {
        use crate::ped_life::{Act, PedEvent, PedEventKind};
        let dt = dt.clamp(0.0, 0.1);
        let moving = std::mem::take(&mut self.moving_cars);
        let threats = std::mem::take(&mut self.threats); // npc21
        let clear_on = !std::env::var("STILWATER_NPC22_CLEAR").is_ok_and(|v| v.trim() == "0"); // npc22
        let n = self.members.len();
        for i in 0..n {
            let (ok, standing, pos) = {
                let m = &self.members[i];
                (m.dead.is_none() && !m.frozen && !m.react.busy() && !m.react.fighting(), m.walker.idle > 0.0 && m.walker.flee_from.is_none(), m.walker.pos)
            };
            if !ok {
                continue;
            }
            if !standing {
                let m = &mut self.members[i];
                if m.walker.speed > 0.3 {
                    m.life.act = Act::None;
                    m.life.face = None;
                    m.life.decided = false;
                }
            } else if !self.members[i].life.decided {
                // A new stand: chat with someone standing close by, phone, warm hands or just stand.
                self.members[i].life.decided = true;
                let partner = (0..n).filter(|&j| j != i).find(|&j| {
                    let o = &self.members[j];
                    o.dead.is_none() && !o.frozen && o.walker.idle > 0.0 && o.walker.flee_from.is_none() && o.life.act == Act::None && !o.react.busy() && {
                        let d = o.walker.pos - pos;
                        Vec3::new(d.x, 0.0, d.z).length() < 3.2 && d.y.abs() < 0.8
                    }
                });
                let r = self.rng.unit();
                if let Some(j) = partner.filter(|_| r < 0.7) {
                    let t = self.rng.range(10.0, 26.0);
                    let pj = self.members[j].walker.pos;
                    let (idi, idj) = (self.members[i].id, self.members[j].id);
                    for (k, face) in [(i, pj), (j, pos)] {
                        let m = &mut self.members[k];
                        m.walker.idle = m.walker.idle.max(t * self.rng.range(0.8, 1.0));
                        m.walker.route.clear();
                        m.life.act = Act::Talk;
                        m.life.decided = true;
                        m.life.face = Some(face);
                    }
                    self.events.push(PedEvent { id: idi, pos, kind: PedEventKind::Talk, other: idj });
                } else if r < 0.2 {
                    let t = self.rng.range(8.0, 16.0);
                    let m = &mut self.members[i];
                    m.life.act = Act::Phone;
                    m.walker.idle = m.walker.idle.max(t);
                } else if r < 0.25 {
                    let t = self.rng.range(6.0, 12.0);
                    let m = &mut self.members[i];
                    m.life.act = Act::Warm;
                    m.walker.idle = m.walker.idle.max(t);
                }
            }
            let m = &mut self.members[i];
            // npc20: a reaction clip (surprised / avoid car) keeps the ped standing until it ends.
            if m.life.hold > 0.0 && m.walker.flee_from.is_none() {
                m.walker.idle = m.walker.idle.max(m.life.hold);
            }
            // Face the talk partner / the player (curious peds look at a player standing near).
            let look = match (m.life.act, focus.player) {
                (Act::Talk | Act::Forty | Act::Blunt, _) => m.life.face, // gang176
                (_, Some(p)) if m.react.bump178 > 0.0 => Some(p), // fix178 BUMP178: looks at the player who ran into him
                (_, Some(p)) if standing && m.life.curious && Vec3::new(p.x - pos.x, 0.0, p.z - pos.z).length() < 6.0 => Some(p),
                _ => None,
            };
            if standing && let Some(f) = look {
                let to = Vec3::new(f.x - pos.x, 0.0, f.z - pos.z);
                if to.length_squared() > 0.04 {
                    m.walker.desired = yaw_of(to);
                }
            }
            // fix178 BUMP178 (#74): a sprinting player makes him stumble (retail melee flinch 'high' + a startled shout).
            if crate::hit178::bump_on() && crate::hit178::sprinting() && let Some(p) = focus.player && m.dead.is_none() && m.react.bump178 <= 0.0 && m.walker.flee_from.is_none()
                && (p.y - pos.y).abs() < 1.2 && Vec3::new(p.x - pos.x, 0.0, p.z - pos.z).length() < crate::hit178::BUMP_R {
                m.react.clip = Some(crate::ped_react::Clip::Fl(crate::hit178::pick(heading(m.walker.yaw), pos, p, None, false) as u8));
                m.react.t = 0.0;
                m.react.attacker = p;
                m.react.bump178 = crate::hit178::BUMP_LINE + crate::hit178::BUMP_LOOK;
                m.walker.speed = 0.0;
                m.walker.route.clear();
                log::info!("bump178: ped {} stumbles {:?}", m.id, m.react.clip);
                self.events.push(PedEvent { id: m.id, pos, kind: PedEventKind::Startle, other: 0 });
                continue;
            }
            // The player walks into the ped.
            if let Some(p) = focus.player.filter(|_| !crate::hit178::bump_on())
                && m.life.react_cool <= 0.0
                && Vec3::new(p.x - pos.x, 0.0, p.z - pos.z).length() < 0.95
            {
                m.life.react_cool = 8.0;
                if bump121_on() || self.rng.unit() < 0.5 { // play121 BUMP121: always
                    m.life.want_react = if pedsolid35_on() { 5 } else { 2 }; // peds35: retail 'react Avoid Person' (was 'react Surprised')
                    m.walker.idle = m.walker.idle.max(1.2);
                }
                self.events.push(PedEvent { id: m.id, pos, kind: PedEventKind::Bump, other: 0 });
            }
            // npc21: cars (traffic + the player's car) coming at the ped. Time to impact along the
            // car's path: in its path -> run/jump out of it sideways (on the road AND on the sidewalk,
            // the player driving up the kerb); a close pass -> startled flinch (walkers keep walking).
            // npc22: a ped STANDING in a traffic lane right in front of a car (stopped or slow, so no
            // time-to-impact dodge) held that car - and the queue behind it - forever (cars brake for
            // peds in their lane corridor, director.rs). Step out of the lane sideways after ~1 s.
            // npc23: also slow / stuck walkers (speed < 0.6, after 2.5 s) - the lane blockers in the
            // street logs were peds shuffling, not idling; corridor = traffic's ped corridor (1.7 m).
            let slow = !standing && m.walker.speed < 0.6;
            if clear_on && (standing || slow) && m.walker.flee_from.is_none() && nav.is_some_and(|n| n.ready() && n.is_road(pos)) { // STILWATER_NPC22_CLEAR=0 = off (A/B)
                let blocker = self.cars.iter().find(|(cp, f)| {
                    let dir = Vec3::new(f.x, 0.0, f.z).normalize_or_zero();
                    let to = Vec3::new(pos.x - cp.x, 0.0, pos.z - cp.z);
                    let along = to.dot(dir);
                    dir != Vec3::ZERO && along > 0.0 && along < 12.0 && (to - dir * along).length() < 2.0 && (cp.y - pos.y).abs() < 3.0
                });
                if let Some((cp, f)) = blocker.copied() {
                    m.life.block_t += dt;
                    if m.life.block_t > if slow { 2.5 } else { 1.0 } {
                        m.life.block_t = 0.0;
                        let dir = Vec3::new(f.x, 0.0, f.z).normalize_or_zero();
                        let to = Vec3::new(pos.x - cp.x, 0.0, pos.z - cp.z);
                        let lat_v = to - dir * to.dot(dir);
                        let side = if lat_v.length() > 0.2 { lat_v.normalize() } else { let perp = Vec3::new(-dir.z, 0.0, dir.x); if m.id & 1 == 0 { perp } else { -perp } };
                        m.walker.flee_from = Some(Vec3::new(pos.x, pos.y, pos.z) - side * 1.0);
                        m.fear = m.fear.max(0.8);
                        m.walker.idle = 0.0;
                        m.walker.route.clear();
                        m.life.act = Act::None;
                        m.life.decided = false;
                        ROAD_CLEARS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        log::info!("npc22 CLEAR ped {} stood in a lane {:.1} m ahead of a car at ({:.1},{:.1}) -> steps out", m.id, to.dot(dir), pos.x, pos.z);
                    }
                } else {
                    m.life.block_t = 0.0;
                }
            }
            if m.walker.flee_from.is_none() {
                for t in &threats {
                    let to = Vec3::new(pos.x - t.pos.x, 0.0, pos.z - t.pos.z);
                    let along = to.dot(t.dir);
                    let lat_v = to - t.dir * along;
                    let lat = lat_v.length();
                    if along < -CAR_HALF_LEN || t.speed < 2.0 || (t.pos.y - pos.y).abs() > 3.0 {
                        continue;
                    }
                    let tti = (along - CAR_HALF_LEN).max(0.0) / t.speed;
                    // npc25: a ped on the sidewalk only dodges a car that would actually brush it (car off the
                    // road, or <= 0.6 m beside the body); in the road / on a crosswalk keep the wide 1.5 m margin.
                    // Was 1.5 m everywhere: ~20 sprints per 36 s at the church street from cars passing in the
                    // curb lane (repro 2501). STILWATER_NPC25_DODGE=0 = old margin.
                    let margin = if npc25_dodge_on() { 0.45 } else { 1.5 }; // world26: 0.45 m everywhere (2602: 13 of 26 sprints were at exactly the 0.6 m edge = curb-wait peds) (r2 still had lat 2.5 m sprints: the is_road test said 'road' at the curb); peds beside the path only flinch (Startle below)
                    if tti < 2.2 && lat < CAR_HALF_W + margin {
                        // Flee from the point on the car's line beside the ped = straight out sideways.
                        let side = if lat > 0.2 { lat_v / lat } else {
                            let perp = Vec3::new(-t.dir.z, 0.0, t.dir.x);
                            if m.id & 1 == 0 { perp } else { -perp }
                        };
                        m.walker.flee_from = Some(Vec3::new(pos.x, t.pos.y, pos.z) - side * 1.0);
                        m.fear = m.fear.max((1.0 + t.speed * 0.06).min(2.0));
                        m.walker.idle = 0.0;
                        m.walker.speed = m.walker.speed.max(1.5);
                        self.events.push(PedEvent { id: m.id, pos, kind: PedEventKind::Flee, other: 0 });
                        log::info!("npc21 DODGE ped {} car {:.1} m/s tti {tti:.2} s lat {lat:.1} m at ({:.1},{:.1})", m.id, t.speed, pos.x, pos.z);
                        break;
                    }
                    if tti < 3.5 && lat < CAR_HALF_W + 3.0 && m.life.react_cool <= 0.0 {
                        m.life.react_cool = 10.0;
                        // Standing peds flinch (standing reaction clip); walkers just keep walking
                        // (a standing clip on a walker = gliding, npc20 standclip metric).
                        if m.walker.idle > 0.0 {
                            m.life.want_react = 1;
                            m.walker.idle = m.walker.idle.max(1.5);
                        }
                        self.events.push(PedEvent { id: m.id, pos, kind: PedEventKind::Startle, other: 0 });
                        break;
                    }
                }
            }
        }
        self.moving_cars = moving;
        self.threats = threats; // npc21
        // npc19: METRIC line every 10 s (stuck events, overlapping pairs, what the crowd is doing).
        self.metric_t += dt;
        if self.metric_t > 10.0 {
            self.metric_t = 0.0;
            let alive: Vec<&Member> = self.members.iter().filter(|m| m.dead.is_none()).collect();
            let mut overlaps = 0;
            for (a, ma) in alive.iter().enumerate() {
                for mb in alive.iter().skip(a + 1) {
                    let d = ma.walker.pos - mb.walker.pos;
                    if Vec3::new(d.x, 0.0, d.z).length() < 0.5 && d.y.abs() < 1.0 {
                        overlaps += 1;
                    }
                }
            }
            let stuck: u32 = alive.iter().map(|m| m.walker.stuck_events).sum();
            let talk = alive.iter().filter(|m| m.life.act == Act::Talk).count();
            let phone = alive.iter().filter(|m| m.life.act == Act::Phone || (m.life.phone_walk && m.walker.walking())).count();
            let curb = alive.iter().filter(|m| m.walker.curb >= 0.0).count();
            let walking = alive.iter().filter(|m| m.walker.walking()).count();
            let near = focus.player.map_or(0, |p| alive.iter().filter(|m| (m.walker.pos - p).length() < 20.0).count());
            let lost = alive.iter().filter(|m| m.walker.lost).count();
            let bad = crate::ped_life::BAD_WALK.swap(0, std::sync::atomic::Ordering::Relaxed); // npc20
            let still = alive.iter().filter(|m| m.walker.idle <= 0.0 && !m.walker.walking() && m.walker.flee_from.is_none()).count(); // npc20: want to walk but do not move
            // npc21: where live peds stand: road off the crosswalks / crosswalk / yard (ped_nav truth_at).
            let (mut road, mut xw, mut yard) = (0, 0, 0);
            if let Some(n) = nav {
                for m in &alive {
                    match n.truth_at(m.walker.pos) {
                        1 => xw += 1,
                        2 => road += 1,
                        3 => yard += 1,
                        _ => {}
                    }
                }
            }
            let fleeing = alive.iter().filter(|m| m.walker.flee_from.is_some()).count();
            log::info!("npc19 METRIC peds {} walking {walking} talking {talk} phone {phone} curb_wait {curb} within20m {near} overlaps {overlaps} stuck_events {stuck} lost {lost} | npc20 standclip_on_walker_frames {bad} not_idle_not_moving {still} | npc21 road_offxwalk {road} xwalk {xw} yard {yard} fleeing {fleeing} | npc22 road_clears {}", alive.len(), ROAD_CLEARS.load(std::sync::atomic::Ordering::Relaxed));
        }
        // Ped-ped overlap: separate pairs closer than 0.6 m (never into walls / off the ped mesh).
        let pos: Vec<Vec3> = self.members.iter().map(|m| m.walker.pos).collect();
        for i in 0..n {
            if self.members[i].dead.is_some() || self.members[i].frozen || self.members[i].react.busy() {
                continue;
            }
            let mut push = Vec3::ZERO;
            for (j, q) in pos.iter().enumerate() {
                if i == j || self.members[j].dead.is_some() {
                    continue;
                }
                let d = Vec3::new(pos[i].x - q.x, 0.0, pos[i].z - q.z);
                let l = d.length();
                if l < 0.6 && (q.y - pos[i].y).abs() < 1.0 {
                    let dir = if l > 1e-3 { d / l } else { heading(i as f32 * 2.4) };
                    push += dir * (0.6 - l) * 0.5;
                }
            }
            if push != Vec3::ZERO {
                let step = push.clamp_length_max(2.0 * dt.max(1.0 / 120.0));
                let np = pos[i] + step;
                let ok = nav.is_none_or(|n| !n.on_ped(pos[i]) || n.on_ped(np));
                if ok {
                    let m = &mut self.members[i];
                    m.walker.pos.x = np.x;
                    m.walker.pos.z = np.z;
                }
            }
        }
        // s35: the player on foot is solid to peds (user: could run straight through them). Peds were only
        // steered around the player (avoid list); now any ped inside player radius + ped radius is shoved out
        // at once, along the ped mesh (never through walls). STILWATER_PEDCOL35=0 = old.
        for m in self.members.iter_mut() { m.life.pin35 = (m.life.pin35 - dt).max(0.0); } // peds35
        // play121b #74 STEP121: the avoid-person side-step (clip-local root motion -> world by the ped yaw; stays on the ped mesh).
        for m in self.members.iter_mut() {
            let d = std::mem::take(&mut m.life.step121_d);
            if d == Vec3::ZERO || m.dead.is_some() || m.frozen || !step121_on() { continue; }
            let w = Quat::from_rotation_y(m.walker.yaw) * Vec3::new(-d.x, 0.0, d.z); // game (clip) space -> engine: mirror X (sr-character palette convention)
            let np = m.walker.pos + Vec3::new(w.x, 0.0, w.z);
            if nav.is_none_or(|n| !n.on_ped(m.walker.pos) || n.on_ped(np)) {
                m.walker.pos.x = np.x;
                m.walker.pos.z = np.z;
                STEP121_MM.fetch_add((w.length() * 1000.0) as u32, std::sync::atomic::Ordering::Relaxed);
            }
        }
        // play121b #74 CFADE121: retail human_clip_fade (camera sphere 0.48 m vs the ped body).
        if cfade121_on() && let Some((cam, _)) = focus.view {
            for m in self.members.iter_mut() {
                let f = m.walker.pos;
                let y = cam.y.clamp(f.y + CFADE121_LO, f.y + CFADE121_HI);
                let inside = (cam - Vec3::new(f.x, y, f.z)).length() < CFADE121_R + CFADE121_BODY;
                if inside && m.life.cfade121 < 1.0 { CFADE121_N.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
                m.life.cfade121 = (m.life.cfade121 + if inside { CFADE121_RATE } else { -CFADE121_RATE } * dt).clamp(0.0, 1.0);
            }
        }
        // peds35: the player's move this frame (shove peds in front of the player to the side, not ahead of it).
        static PREV35: std::sync::Mutex<Option<Vec3>> = std::sync::Mutex::new(None);
        let fwd = {
            let mut prev = PREV35.lock().unwrap_or_else(|e| e.into_inner());
            let f = match (*prev, focus.player) { (Some(a), Some(b)) => Vec3::new(b.x - a.x, 0.0, b.z - a.z), _ => Vec3::ZERO };
            *prev = focus.player;
            if f.length() > 0.002 && f.length() < 2.0 { f.normalize() } else { Vec3::ZERO }
        };
        if let Some(p) = focus.player.filter(|_| pedcol35_on()) {
            const R: f32 = PLAYER_PED_R35; // player capsule + ped (GUESSED radii)
            for m in self.members.iter_mut() {
                if m.dead.is_some() || m.frozen { continue; }
                let d = Vec3::new(m.walker.pos.x - p.x, 0.0, m.walker.pos.z - p.z);
                let l = d.length();
                if l >= R || (m.walker.pos.y - p.y).abs() > 1.2 { continue; }
                let radial = if l > 1e-3 { d / l } else { heading(m.id as f32 * 2.4) };
                // peds35: a ped the player runs into is shoved aside (to the side it already stands on, a little
                // ahead), so the player brushes past instead of bulldozing it down the street. Radial = old.
                let mut dirs = vec![radial];
                if pedsolid35_on() && fwd != Vec3::ZERO && radial.dot(fwd) > 0.0 {
                    let lat = radial - fwd * radial.dot(fwd);
                    let side = if lat.length() > 0.05 { lat.normalize() } else { Vec3::new(-fwd.z, 0.0, fwd.x) * if m.id % 2 == 0 { 1.0 } else { -1.0 } };
                    dirs.insert(0, (side + fwd * 0.35).normalize());
                }
                let mut moved = false;
                for dir in dirs {
                    // distance along `dir` that puts the ped back on the R circle
                    let b = d.dot(dir);
                    let sdist = -b + (b * b - (l * l - R * R)).max(0.0).sqrt();
                    // play121 #74 BUMP121: a bumped ped gives way at most at a startled side-step pace (GUESSED 1.5 m/s);
                    // the rest is the player's: the ped is solid this frame (pin35 -> Player::push_out35 slides the player
                    // around it). Before: shoved aside at any player speed (sprint = ped flicked sideways).
                    let cap121 = if bump121_on() { BUMP121_GIVE * dt.max(1.0 / 120.0) } else { f32::INFINITY };
                    let sdist = if sdist > cap121 { m.life.pin35 = m.life.pin35.max(0.2); BUMP121_N.fetch_add(1, std::sync::atomic::Ordering::Relaxed); cap121 } else { sdist };
                    let np = m.walker.pos + dir * sdist;
                    if nav.is_none_or(|n| !n.on_ped(m.walker.pos) || n.on_ped(np)) {
                        m.walker.pos.x = np.x;
                        m.walker.pos.z = np.z;
                        moved = true;
                        break;
                    }
                }
                if !moved {
                    m.life.pin35 = 0.5; // peds35: cannot give way (wall / mesh edge) -> solid to the player (Player::push_out35)
                }
            }
        }
    }

    /// Forget everyone (e.g. the focus jumped far away).
    /// npc21: peds inside a moving car's footprint this frame are hit: pushed out of the car to its
    /// side and knocked down (retail GML1_FL_* fall + get-up via ped_react), killed when fast.
    pub(crate) fn car_hits(&mut self) -> Vec<(u64, crate::ped_react::PedHit)> {
        let mut out = Vec::new();
        for t in &self.threats {
            if t.speed < CAR_KNOCK_SPEED {
                continue;
            }
            for m in self.members.iter_mut().filter(|m| m.dead.is_none() && !m.frozen && !m.react.busy()) {
                let to = Vec3::new(m.walker.pos.x - t.pos.x, 0.0, m.walker.pos.z - t.pos.z);
                let along = to.dot(t.dir);
                let lat_v = to - t.dir * along;
                let lat = lat_v.length();
                if along.abs() > CAR_HALF_LEN + 0.3 || lat > CAR_HALF_W + 0.35 || (m.walker.pos.y - t.pos.y).abs() > 2.0 {
                    continue;
                }
                let side = if lat > 1e-3 { lat_v / lat } else { Vec3::new(-t.dir.z, 0.0, t.dir.x) };
                let pos0 = m.walker.pos; // car125: teleport metric
                if pedhit125_on() {
                    // car125 PEDHIT125 (#127 USER s125 'NPC hit by a car teleports a bit to the side, THEN ragdolls'): the old push
                    // always went out of the car's SIDE (up to 1.45 m sideways in one frame for a ped hit by the bumper). Now the
                    // ped only leaves the body through the shallowest face: a front hit (the usual case) = a few cm ahead of the
                    // bumper, so the ragdoll starts where the ped stood, and the car's travel drives the impulse (dir below).
                    let front = CAR_HALF_LEN + 0.35 - along;
                    let lat_d = CAR_HALF_W + 0.4 - lat;
                    if along > 0.0 && front < lat_d { m.walker.pos += t.dir * front.max(0.0); } else { m.walker.pos += side * lat_d.max(0.0); }
                } else {
                // Out of the car body, a little along its travel.
                m.walker.pos += side * (CAR_HALF_W + 0.45 - lat) + t.dir * (t.speed * 0.05).min(0.8);
                }
                { let hd = Vec3::new(m.walker.yaw.sin(), 0.0, m.walker.yaw.cos()); log::info!("traf173 hit: ped {} speed {:.1} heading.car {:.2} heading.side {:.2} flee {} idle {:.1} | car {:.1} m/s along {along:.2} lat {lat:.2}", m.id, m.walker.speed, hd.dot(t.dir), hd.dot(side), m.walker.flee_from.is_some(), m.walker.idle, t.speed); } // play173 #214 diag
                let mv = m.walker.pos - pos0;
                log::info!("car125 PEDHIT125: ped {} moved {:.2} m before the ragdoll (sideways {:.2} m, along the car {:.2} m; lat {:.2} along {:.2})", m.id, mv.length(), mv.dot(side).abs(), mv.dot(t.dir), lat, along);
                m.walker.route.clear();
                let dir = (t.dir * 0.7 + side * 0.3).normalize_or_zero();
                out.push((m.id, crate::ped_react::PedHit { from: t.pos, dir, damage: t.speed * 8.0, kind: crate::ped_react::PedHitKind::Vehicle, knockdown: true, killed: t.speed > CAR_KILL_SPEED }));
            }
        }
        out
    }

    pub fn clear(&mut self) {
        self.members.clear();
        self.filled = false;
        self.first_t = 0.0; // npc21
        self.jobs.clear(); // npc22
    }
}

/// npc25 (s25-ped_sidewalk): eight horizontal body rays (0.85 m up, 0.6 m out from the body centre)
/// must not hit anything: a nav triangle can be valid while a parked car covers it (solid ray queries
/// hit a car box at distance 0 when the start point is inside it; walls closer than 0.6 m reject too).
fn spawn_clear_of_vehicles(w: &impl RayWorld, feet: Vec3) -> bool {
    let center = feet + Vec3::Y * 0.85;
    (0..8).all(|i| {
        let a = i as f32 * std::f32::consts::FRAC_PI_4;
        w.ray(center, Vec3::new(a.sin(), 0.0, a.cos()), 0.6).is_none()
    })
}

// ---------------------------------------------------------------- tables

/// The presets to use where the focus stands.
#[derive(Clone, Debug, Default)]
pub(crate) struct Selection {
    /// Spawn category name (`None`: fixed fallback list).
    pub category: Option<String>,
    pub presets: Vec<String>,
    /// Category ped multiplier for the time of day (0..1).
    pub density: f32,
    /// crowd24: retail live-ped target for this category and hour ([`retail_target`]); None = density rule.
    pub target: Option<usize>,
}

/// crowd24: retail ambient ped count for a category at `hour`. Retail = sum of the category's authored group
/// caps (day/night) x PedDay/PedNight multiplier, clamped by the native PEDS_WANTED cap 26 (0x82419208,
/// s24-peds_wanted; s21-ped_district_tables). Our crowd radius/LOD was tuned with 40 peds, so the retail
/// number is scaled 26 -> MAX_PEDS (keeps the retail district / day-night ratios 1:1). Floor 6.
pub(crate) fn retail_target(pop: &sr_ai::PopulationTables, category: &str, hour: f32) -> Option<usize> {
    let time = sr_ai::TimeOfDay::new(hour);
    let cat = pop.category(category)?;
    let caps: usize = cat.groups.iter().map(|g| g.cap(time)).sum();
    if caps == 0 { return None; }
    let retail = (caps as f32 * cat.multiplier(time, false)).min(26.0);
    Some(((retail / 26.0 * MAX_PEDS as f32).round() as usize).clamp(6, MAX_PEDS))
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

/// `(chunk set name, chunk stems)` from `debug_chunk_browser.xtbl`.
pub(crate) fn chunk_sets(tables: &sr_tables::TableSet) -> Vec<(String, Vec<String>)> {
    let Ok(t) = tables.get("debug_chunk_browser") else { return Vec::new() };
    fn files(e: &sr_tables::Element, out: &mut Vec<String>) {
        if e.name.eq_ignore_ascii_case("Filename") {
            let f = e.text.trim().to_ascii_lowercase();
            out.push(f.split('.').next().unwrap_or("").to_string());
        }
        for c in &e.children {
            files(c, out);
        }
    }
    t.records()
        .iter()
        .filter_map(|r| {
            let name = r.text_at("Name")?.to_string();
            let mut list = Vec::new();
            files(r, &mut list);
            Some((name, list))
        })
        .collect()
}

/// Spawn category for a chunk (`sr_chunk01.bbchunk_xbox2` or `sr_chunk01`).
pub(crate) fn resolve_category(pop: &sr_ai::PopulationTables, sets: &[(String, Vec<String>)], chunk: &str) -> Option<String> {
    let stem = chunk.to_ascii_lowercase();
    let stem = stem.split('.').next().unwrap_or("");
    let has = |name: &str| pop.categories.iter().find(|c| norm(&c.name) == norm(name) && !c.groups.is_empty()).map(|c| c.name.clone());
    for (set, chunks) in sets.iter().filter(|(_, c)| c.iter().any(|c| c == stem)) {
        let key = norm(set);
        if let Some(c) = has(set) {
            return Some(c);
        }
        if let Some(c) = pop.neighborhoods.iter().filter(|h| norm(&h.district) == key).find_map(|h| has(&h.default_category)) {
            return Some(c);
        }
        if let Some(c) = pop
            .categories
            .iter()
            .filter(|c| !c.groups.is_empty() && !norm(&c.name).is_empty())
            .find(|c| key.starts_with(&norm(&c.name)) || norm(&c.name).starts_with(&key))
        {
            return Some(c.name.clone());
        }
        let _ = chunks;
    }
    None
}

/// crowd22: retail faction team models (character.xtbl) for the dynamic gang spawn groups.
fn gang_models(group: &str) -> Option<&'static [&'static str]> {
    let g = group.to_ascii_lowercase();
    if !g.starts_with("city - gang - ") { return None; }
    match g.trim_start_matches("city - gang - ") {
        "lc" => Some(&["LC_X_F_Thug1-01_A", "LC_X_F_Thug1-01_B", "LC_X_M_Killa1-01", "LC_X_M_Killa2-01", "LC_X_M_Thug1-01", "LC_X_M_Thug2-01", "LC_X_M_Thug2-02"]),
        "vk" => Some(&["VK_X_F_Thug1-01", /* coord123 BODY123: "VK_X_M_AK47" = only an AK-47 mesh, no body */ "VK_X_M_killa1-01", "VK_X_M_Killa1-02", "VK_X_M_Killa1-03", "VK_X_M_Killa1-04", "VK_X_M_Thug1-01", "VK_X_M_Thug1-02", "VK_X_M_Thug2-02"]),
        "wr" => Some(&["WR_X_F_Thug1-01", "WR_X_F_Thug1-02", "WR_X_F_Thug1-03", "WR_X_F_Thug1-04", "WR_X_M_Killa2-01", "WR_X_M_Killa2-02", "WR_X_M_Killa2-03", "WR_X_M_Thug1-01", "WR_X_M_Thug1-02", "WR_X_M_Thug2-01", "WR_X_M_Thug2-02"]),
        _ => None,
    }
}

/// Weighted pick of up to `max` distinct presets from a category's groups.
pub(crate) fn pick_presets(pop: &sr_ai::PopulationTables, category: &str, hour: f32, max: usize, rng: &mut Rng) -> Vec<String> {
    // crowd23: retail spawn categories hold NO 'City - Gang - *' rows (spawn_info_categories.xtbl): gang members
    // come from hood ownership (neighborhoods.xtbl, s22-gang_turf2). In a gang-owned category reserve 1 preset
    // slot (2 at night) for that faction's team models. GUESSED share. STILWATER_CROWD22_GANG=0 = off.
    let gang = gang_turf(category).filter(|_| max >= 3 && !std::env::var("STILWATER_CROWD22_GANG").is_ok_and(|v| v == "0"));
    let all = std::env::var("STILWATER_CROWD22_GANG").is_ok_and(|v| v == "all"); // QA close-ups: turf crowd = gang only
    let slots = if gang.is_some() { if all { max - 1 } else if (7.0..20.0).contains(&hour) { 1 } else { 2 } } else { 0 };
    // homie30: Saints wannabes on the Saints' own turf (GUESSED: the player's gang holds the Saints Row
    // district; retail spawns wannabes in Saints-owned hoods). STILWATER_HOMIES30_TS=all: everywhere (QA).
    let ts_all = std::env::var("STILWATER_HOMIES30_TS").is_ok_and(|v| v.trim() == "all");
    let ts = if homies::on() && max >= 4 && (ts_all || norm(category) == "saintsrow") { 2 } else { 0 };
    let mut out = pick_civilians(pop, category, hour, max.saturating_sub(slots + ts), rng);
    if ts > 0 {
        let mut pool: Vec<&str> = homies::WANNABES.to_vec();
        for _ in 0..ts {
            let i = ((rng.unit() * pool.len() as f32) as usize).min(pool.len() - 1);
            out.push(pool.swap_remove(i).to_string());
        }
        log::info!("homie30: category {category} + Saints wannabes -> {out:?}");
    }
    if let Some(models) = gang {
        let mut pool: Vec<&str> = models.to_vec();
        for _ in 0..slots {
            if pool.is_empty() { break; }
            let i = ((rng.unit() * pool.len() as f32) as usize).min(pool.len() - 1);
            out.push(pool.swap_remove(i).to_string());
        }
        log::info!("crowd23 gang: category {category} -> {out:?}");
    }
    out
}

/// npc24: player on foot this close to a rival gang member (m) -> it attacks (GUESSED until the
/// s24-gang_hostile retail numbers land); gang members this close to a fighting one join in.
const GANG_AGGRO: f32 = 12.0;
/// coord123 AGGRO123: the player's gang notoriety levels (1 LC, 2 VK, 3 WR), set by the app every frame from combat.
pub(crate) static GANG_LEVELS123: [std::sync::atomic::AtomicU8; 4] = [const { std::sync::atomic::AtomicU8::new(0) }; 4];
fn gang_level123(g: u8) -> u8 { GANG_LEVELS123.get(g as usize).map_or(0, |a| a.load(std::sync::atomic::Ordering::Relaxed)) }
pub(crate) fn aggro123_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_AGGRO123").map_or(true, |v| v.trim() != "0"))
}
const GANG_JOIN: f32 = 15.0;
/// gang128 REACT128: same-gang members this close to a gang member the player hit / killed attack him (GUESSED, see alert_gang128).
const ALERT128: f32 = 25.0;
fn ped67_qa() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PED67_QA").is_ok_and(|v| v.trim() == "1"))
}
pub(crate) fn react128_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_REACT128").map_or(true, |v| v.trim() != "0"))
}

/// npc24: gang gunshot at the player (see `Peds::take_gun_shots`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct PedShot {
    pub ped: u64,
    pub from: Vec3,
    pub to: Vec3,
    pub hit: bool,
    pub rifle: bool,
}

/// npc24: gang gun profile: seconds between shots, hit chance at mid range, rifle (sound).
#[derive(Clone, Copy, Debug)]
pub(crate) struct GangGun {
    pub gap: f32,
    pub accuracy: f32,
    pub rifle: bool,
}

/// npc24: gang members shoot up to this far (retail AI_Range_Max glock 50 m; shorter here so
/// they close in like retail street fights - GUESSED).
const GUN_RANGE: f32 = 25.0;

/// npc24: gun of a gang member: VK_X_M_AK47 -> AK-47, Killa models -> pistol, other male
/// thugs half of them pistol, female thugs fists (GUESSED split until character loadouts are
/// decoded; weapons.xtbl glock Refire_Delay 0.3 s player / AK 0.125 s).
pub(crate) fn gang_gun(preset: &str, id: u64) -> Option<GangGun> {
    gang_tag(preset)?;
    let p = preset.to_ascii_lowercase();
    if pedqa123() && p.contains("_m_") { return Some(GangGun { gap: if pedqa123_rifle() { 0.3 } else { 1.1 }, accuracy: 0.3, rifle: pedqa123_rifle() }); } // gunai123 QA
    if p.contains("ak47") {
        return Some(GangGun { gap: 0.3, accuracy: 0.18, rifle: true });
    }
    if crate::gang175::gangfight175_on() && !pedqa123() && crate::gang175::player_gun175() { return Some(GangGun { gap: 0.625, accuracy: 0.3, rifle: false }); } // gang175: retail Thug = 100 % beretta (npc_refire 500-750 ms) once the player brought a gun
    let pistol = GangGun { gap: if crate::gang175::gangfight175_on() { 0.625 } else { 1.1 }, accuracy: 0.3, rifle: false };
    if p.contains("killa") {
        return Some(pistol);
    }
    (p.contains("_m_") && (id.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 41) % 2 == 0).then_some(pistol)
}

/// npc24: gang of a ped preset (1 LC, 2 VK, 3 WR team models), None = not a gang member.
/// gunai123 QA: STILWATER_GUNAI123_PEDQA=1 makes every male ambient ped an armed LC gang member (to LOOK at street gunfights).
fn pedqa123() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GUNAI123_PEDQA").is_ok_and(|v| v.trim() == "1" || v.trim() == "2"))
}
/// gunai123 QA: STILWATER_GUNAI123_PEDQA=2 -> the QA gang males carry rifles (AK set).
fn pedqa123_rifle() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GUNAI123_PEDQA").is_ok_and(|v| v.trim() == "2"))
}

pub(crate) fn gang_tag(preset: &str) -> Option<u8> {
    let p = preset.to_ascii_lowercase();
    if pedqa123() && p.contains("_m_") && !p.starts_with("ts_") { return Some(1); } // gunai123 QA: every male ped = armed LC (look test only)
    if p.starts_with("lc_") { Some(1) } else if p.starts_with("vk_") { Some(2) } else if p.starts_with("wr_") { Some(3) } else { None }
}

/// crowd23: gang owning a retail spawn category at story start (neighborhoods.xtbl owners, s22-gang_turf2).
fn gang_turf(category: &str) -> Option<&'static [&'static str]> {
    let g = match norm(category).as_str() {
        "airport" | "barrio" | "docks" | "factory" => "lc",
        "downtown" | "redlight" | "projects" | "museum" | "highendretail" | "vksuburb" => "vk",
        "chinatown" | "truckyard" | "racetrack" | "apartments" | "wrsuburb" => "wr",
        _ => return None,
    };
    gang_models(&format!("city - gang - {g}"))
}

fn pick_civilians(pop: &sr_ai::PopulationTables, category: &str, hour: f32, max: usize, rng: &mut Rng) -> Vec<String> {
    let time = sr_ai::TimeOfDay::new(hour);
    let Some(cat) = pop.category(category) else { return Vec::new() };
    let mut pool: Vec<(String, f32)> = Vec::new();
    for g in &cat.groups {
        // crowd22: 'City - Gang - LC/VK/WR' groups are dynamic in retail (faction team, no character list,
        // null chance/cap): use the faction's character.xtbl team models (s21-ped_district_tables).
        // GUESSED weight: day 0.12 / night 0.2 (gang turf: Barrio/Docks LC, Downtown/VK Suburb VK, Chinatown/WR Suburb WR).
        if let Some(models) = gang_models(&g.name) {
            if gang_turf(category).is_some() || std::env::var("STILWATER_CROWD22_GANG").is_ok_and(|v| v == "0") { continue; } // crowd23: turf slots in pick_presets
            let chance = if (7.0..20.0).contains(&hour) { 0.12 } else { 0.2 };
            let each = chance / models.len() as f32;
            for name in models {
                pool.push((name.to_string(), each));
            }
            continue;
        }
        let chance = g.chance(time);
        if chance <= 0.0 || g.cap(time) == 0 {
            continue;
        }
        let Some(def) = pop
            .groups
            .iter()
            .find(|x| x.name.eq_ignore_ascii_case(&g.name) && x.category.eq_ignore_ascii_case(category) && !x.character_names.is_empty())
            .or_else(|| pop.groups.iter().find(|x| x.name.eq_ignore_ascii_case(&g.name) && !x.character_names.is_empty())) // people12 (s12-npc_variation)
        else {
            continue;
        };
        // Vehicle crews (drivers of ambulances, garbage trucks, ...).
        if !def.vehicle_names.is_empty() && def.character_names.len() <= 2 {
            continue;
        }
        let each = chance / def.character_names.len() as f32;
        for name in &def.character_names {
            match pool.iter_mut().find(|(n, _)| n.eq_ignore_ascii_case(name)) {
                Some((_, w)) => *w += each,
                None => pool.push((name.clone(), each)),
            }
        }
    }
    let mut out = Vec::new();
    while out.len() < max && !pool.is_empty() {
        let total: f32 = pool.iter().map(|(_, w)| *w).sum();
        let mut x = rng.unit() * total;
        let mut idx = pool.len() - 1;
        for (i, (_, w)) in pool.iter().enumerate() {
            if x < *w {
                idx = i;
                break;
            }
            x -= w;
        }
        out.push(pool.swap_remove(idx).0);
    }
    out
}

/// people12 (s12-npc_variation): spawn_info_char_variant_categories.xtbl maps a model to weighted
/// variant names (any category listing the model); returns `model#variant`.
fn choose_spawn_variant(tables: &sr_tables::TableSet, model: &str, rng: &mut Rng) -> Option<String> {
    let table = tables.get("spawn_info_char_variant_categories").ok()?;
    fn walk(e: &sr_tables::Element, model: &str, out: &mut Vec<(String, f32)>) {
        if e.name.eq_ignore_ascii_case("Entry") && e.text_at("character_model").is_some_and(|m| m.eq_ignore_ascii_case(model)) {
            if let Some(variant) = e.text_at("variant_name").filter(|v| !v.trim().is_empty()) {
                let weight = e.text_at("weight").and_then(|v| v.parse::<f32>().ok()).filter(|w| w.is_finite() && *w > 0.0).unwrap_or(0.0);
                if weight > 0.0 && !out.iter().any(|(v, _)| v.eq_ignore_ascii_case(variant)) {
                    out.push((variant.to_string(), weight));
                }
            }
        }
        for child in &e.children {
            walk(child, model, out);
        }
    }
    let mut choices = Vec::new();
    for record in table.records() {
        walk(record, model, &mut choices);
    }
    let total: f32 = choices.iter().map(|(_, w)| *w).sum();
    if total <= 0.0 {
        return None;
    }
    let mut x = rng.unit() * total;
    for (variant, weight) in &choices {
        if x < *weight {
            return Some(format!("{model}#{variant}"));
        }
        x -= weight;
    }
    choices.last().map(|(v, _)| format!("{model}#{v}"))
}

/// Population lookup for a chunk; falls back to [`FALLBACK_PRESETS`].
pub(crate) fn select(tables: &sr_tables::TableSet, chunk: Option<&str>, hour: f32, seed: u64) -> Selection {
    let mut rng = Rng::new(seed);
    let fallback = || Selection { category: None, presets: FALLBACK_PRESETS.iter().map(|s| s.to_string()).collect(), density: 1.0, target: None }; // crowd24: target
    let Ok(pop) = sr_ai::PopulationTables::from_tables(tables) else { return fallback() };
    let sets = chunk_sets(tables);
    let category = chunk
        .and_then(|c| resolve_category(&pop, &sets, c))
        // crowd118: split chunks (sr_chunk04b) are not in debug_chunk_browser (its "Saint's Row" set lists sr_chunk02/04/05 - VERIFIED
        // research/interiors/xtbl) -> fell back to "Default Spawn" (15 retail = 30 peds at the user's #33 spot 673 -66). Retry the stem
        // without the trailing letter (04b -> 04; same area = GUESSED from the name). STILWATER_CROWD118=0 = old.
        .or_else(|| chunk.filter(|_| !std::env::var("STILWATER_CROWD118").is_ok_and(|v| v.trim() == "0")).and_then(|c| {
            let stem = c.to_ascii_lowercase();
            let stem = stem.split('.').next().unwrap_or("").to_string();
            let base = stem.trim_end_matches(|ch: char| ch.is_ascii_alphabetic());
            (base.len() < stem.len() && base.ends_with(|ch: char| ch.is_ascii_digit())).then(|| base.to_string())
                .and_then(|b| resolve_category(&pop, &sets, &b))
                .inspect(|cat| log::info!("crowd118: chunk {c} not in the chunk browser -> {stem} as its base chunk -> category {cat:?}"))
        }))
        .or_else(|| pop.category("Default Spawn").map(|c| c.name.clone()));
    let Some(category) = category else { return fallback() };
    let presets = pick_presets(&pop, &category, hour, max_presets39(), &mut rng); // peds39
    if presets.is_empty() {
        return fallback();
    }
    let time = sr_ai::TimeOfDay::new(hour);
    let density = pop.category(&category).map_or(1.0, |c| c.multiplier(time, false));
    let target = if std::env::var("STILWATER_CROWD24_DENSITY").is_ok_and(|v| v.trim() == "0") { None } else { retail_target(&pop, &category, hour) }; // crowd24
    Selection { category: Some(category), presets, density, target }
}

/// Peds wanted for a category density (0..1).
pub(crate) fn target_for(density: f32) -> usize {
    let d = if density.is_finite() { density.clamp(0.0, 1.0) } else { 1.0 };
    MIN_PEDS + ((MAX_PEDS - MIN_PEDS) as f32 * d).round() as usize
}

/// The city chunk whose streaming box contains `p`.
// npc16: nearest box CENTRE wins (same rule as the HUD's chunk readout). The old "smallest box"
// rule returned sr_chunk04b at the church, on the street east of it AND 250 m south -> every
// district fell back to the generic "Default Spawn" crowd.
pub(crate) fn chunk_at(world: &World, p: Vec3) -> Option<String> {
    let all: Vec<(f32, f32, String)> = world
        .slots
        .iter()
        .filter(|s| s.name.to_ascii_lowercase().starts_with("sr_chunk"))
        .filter_map(|s| {
            let (mn, mx) = s.rect.or(s.bounds)?;
            let inside = p.x >= mn.x && p.x <= mx.x && p.z >= mn.z && p.z <= mx.z;
            let c = (mn + mx) * 0.5;
            inside.then(|| ((p.x - c.x).hypot(p.z - c.z), (mx.x - mn.x) * (mx.z - mn.z), s.name.clone()))
        })
        .collect();
    log::info!("npc16: chunks containing {:?}: {:?}", p, all.iter().map(|(d, a, n)| format!("{n} d{d:.0} a{a:.0}")).collect::<Vec<_>>());
    all.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, _, n)| n)
}

// ---------------------------------------------------------------- manager

enum Msg {
    Plan(Selection),
    Char(Box<LoadedChar>),
    /// npc19: life clips of an anim set (lower-case name).
    Life(String, std::sync::Arc<crate::ped_life::SetClips>),
}

/// Ambient pedestrians in the exe.
/// perf24: a ped preset waiting for its staged texture uploads.
struct Perf24Stage {
    c: Box<LoadedChar>,
    ups: Vec<sr_render::TextureUpload>,
    held: Vec<std::sync::Arc<sr_render::GpuTexture>>,
}

pub struct Peds {
    dir: Option<PathBuf>,
    hour: f32,
    rx: Option<Receiver<Msg>>,
    started: bool,
    presets: Vec<GpuChar>,
    cruise: Vec<f32>,
    crowd: Crowd,
    last_center: Option<Vec3>,
    logged: bool,
    frame: u64,
    /// Seconds since the loader finished.
    since_loaded: f32,
    /// people14: seconds the loader has been running (first fill waits for every preset, max 5 s).
    load_wait: f32,
    /// combat: clip played when a ped dies (held at its end).
    death: Option<sr_anim::Anim>,
    /// melee17: retail reaction / punch clips and the punches that landed this frame.
    react_clips: crate::ped_react::Clips,
    attacks: Vec<crate::ped_react::PedAttack>,
    /// npc24: gang gunshots at the player this frame (Combat::update consumes them).
    gun_shots: Vec<PedShot>,
    /// npc11: the game's pedestrian navmesh around the crowd.
    nav: crate::ped_nav::PedNav,
    /// npc19: retail life clips per anim set (lower-case).
    life_sets: std::collections::HashMap<String, std::sync::Arc<crate::ped_life::SetClips>>,
    /// scene22: retail spawning_peds(false) / spawning_remove_all (cutscenes, mission scripts): no ambient peds at all until spawning is back on.
    pub suspended: bool,
    /// npc23: ragdoll hook (rag23): knockdowns / kills become ragdolls when on.
    rag_on: bool,
    rag_starts: Vec<RagdollStart>,
    /// npc23: STILWATER_NPC23_RAGTEST=1 stand-in ragdoll bodies (start, seconds).
    rag_test: Vec<(RagdollStart, f32)>,
    /// perf24: ped preset whose textures are being uploaded over several frames.
    perf24_stage: Option<Perf24Stage>,
    /// crowd24: district re-plan: chunk / category of the current set, check timer, first preset of a set still loading.
    crowd24_chunk: Option<String>,
    crowd24_cat: Option<String>,
    crowd24_t: f32,
    crowd24_pending: Option<usize>,
    s175: S175, // gang175 GANGSPOT175
    plan178: Option<(u64, crate::ped_nav::ChaseJob178, u32, f32, f32)>, // gang178 PLAN178: gunman, search, frames, ms, worst ms
    /// homie30: the player's followers.
    pub(crate) homies: homies::Homies,
    /// sr2peds41: SR2 NPC bodies on crowd members (STILWATER_SR2PEDS41=1).
    pub(crate) sr2: crate::sr2_peds::Sr2Peds,
}

/// npc22: heap pops per frame shared by all resumable grid route searches (~1 us per pop).
const NPC22_POP_BUDGET: usize = 1500;
thread_local! {
    /// npc22: peds whose resumable grid search failed off good ground -> synchronous route() once.
    static NPC22_SYNC_NEXT: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
}
fn npc22_async() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_NPC22_ASYNC").is_ok_and(|v| v.trim() == "0"))
}

/// npc22: peds that stepped out of a traffic lane because a car waited for them (METRIC road_clears).
pub(crate) static ROAD_CLEARS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// npc22: positions of live peds (last frame), read by the veh21 live drive test (STILWATER_VEH21_TARGET=peds).
pub(crate) static PED_POS: std::sync::Mutex<Vec<Vec3>> = std::sync::Mutex::new(Vec::new());
/// peds34: positions of calm ambient walkers (metric 'peds34 LIVE').
pub(crate) static CALM34: std::sync::Mutex<Vec<Vec3>> = std::sync::Mutex::new(Vec::new());

impl Peds {
    /// `packs_dir`: packfiles folder (None disables peds); `hour`: time of day.
    pub fn new(packs_dir: Option<PathBuf>, hour: f32) -> Self {
        let packs_dir_nav = packs_dir.clone(); // npc11
        crate::ped_spawn::sidewalk::start(packs_dir.clone()); // peds34: retail sidewalk graph loader
        Self {
            dir: packs_dir,
            hour,
            rx: None,
            started: false,
            presets: Vec::new(),
            cruise: Vec::new(),
            crowd: Crowd::new(MAX_PEDS, 0x5EED_0F_9ED5),
            last_center: None,
            logged: false,
            frame: 0,
            since_loaded: 0.0,
            load_wait: 0.0,
            death: None, // combat
            react_clips: Default::default(), // melee17
            attacks: Vec::new(), // melee17
            gun_shots: Vec::new(), // npc24
            nav: crate::ped_nav::PedNav::new(packs_dir_nav), // npc11
            life_sets: Default::default(), // npc19
            suspended: false, // scene22
            rag_on: false, // npc23
            rag_starts: Vec::new(), // npc23
            rag_test: Vec::new(), // npc23
            perf24_stage: None, // perf24
            crowd24_chunk: None, crowd24_cat: None, crowd24_t: 0.0, crowd24_pending: None, s175: Default::default(), plan178: None, // gang178 // crowd24 // gang175
            homies: Default::default(), // homie30
            sr2: Default::default(), // sr2peds41
        }
    }

    /// Loader still running (or not started yet).
    pub fn loading(&self) -> bool {
        self.dir.is_some() && (!self.started || self.rx.is_some())
    }

    /// Number of live peds.
    pub fn count(&self) -> usize {
        self.crowd.members.len()
    }

    /// The presets are loaded and the crowd is placed (or peds are
    /// unavailable, or no room was found for 3 s).
    pub fn settled(&self) -> bool {
        self.dir.is_none()
            || (!self.loading()
                && (self.presets.is_empty() || self.count() >= MIN_PEDS.min(self.crowd.target) || self.since_loaded > 3.0))
    }

    fn start(&mut self, chunk: Option<String>) {
        self.started = true;
        self.crowd24_chunk = chunk.clone(); // crowd24
        let Some(dir) = self.dir.clone() else { return };
        let hour = self.hour;
        let (tx, rx) = channel();
        let skip = self.crowd24_cat.clone(); // crowd24: re-plan into the same category loads nothing
        let ok = std::thread::Builder::new()
            .name("peds".into())
            .spawn(move || load_presets(dir, chunk, hour, skip, |m| tx.send(m).is_ok()))
            .is_ok();
        if ok {
            self.rx = Some(rx);
        }
    }

    fn receive(&mut self, renderer: &mut Renderer) {
        // perf24: finish the staged preset first (1 MB of texture levels per frame,
        // was one whole preset = 8-33 ms in a single frame on the first ped batch).
        if let Some(st) = self.perf24_stage.as_mut() {
            let ts = std::time::Instant::now();
            let mut bytes = 1usize << 20;
            while let Some(up) = st.ups.last_mut() {
                match renderer.step_texture_upload(up, &mut bytes) {
                    Some(t) => {
                        st.held.push(t);
                        st.ups.pop();
                    }
                    None => break,
                }
                if bytes == 0 {
                    break;
                }
            }
            crate::perf15::sub("peds.up.tex", ts.elapsed().as_secs_f32() * 1000.0);
            if !st.ups.is_empty() {
                return;
            }
            let Some(st) = self.perf24_stage.take() else { return };
            let tm = std::time::Instant::now();
            if let Some(g) = upload_char(renderer, *st.c) {
                let walk = g.clips.get(&Locomotion::Walk).map(|(_, s)| *s).filter(|s| *s > 0.3 && *s < 3.0);
                self.cruise.push(walk.unwrap_or(DEFAULT_WALK));
                log::info!("peds: preset {} ({}) ready (walk {:.2} m/s, {} walk / {} idle variants)", g.preset, g.ch.anim_set, self.cruise.last().copied().unwrap_or(0.0), g.walk_variants.len(), g.idle_variants.len()); // people14
                log::info!("pedanim53: preset {} clip root speeds walk {:?} run {:?} sprint {:?} flee {FLEE_SPEED}", g.preset, g.clips.get(&Locomotion::Walk).map(|c| c.1), g.clips.get(&Locomotion::Run).map(|c| c.1), g.clips.get(&Locomotion::Sprint).map(|c| c.1)); // pedai53
                self.presets.push(g);
            }
            drop(st.held);
            crate::perf15::sub("peds.up.model", tm.elapsed().as_secs_f32() * 1000.0);
            return;
        }
        let Some(rx) = &self.rx else { return };
        loop {
            match rx.try_recv() {
                Ok(Msg::Plan(sel)) => {
                    if self.crowd24_cat.is_some() { self.crowd24_pending = Some(self.presets.len()); log::info!("crowd24 replan: district {:?} -> {:?}", self.crowd24_cat, sel.category); } // crowd24
                    self.crowd24_cat = sel.category.clone();
                    self.crowd.target = sel.target.unwrap_or_else(|| target_for(sel.density)); // crowd24: retail district/time target
                    if peds28_wide() { self.crowd.target = ((self.crowd.target as f32 * W_SCALE).round() as usize).min(W_MAX_PEDS); } // peds28
                    if crowd118() { self.crowd.target = ((self.crowd.target as f32 * C118_SCALE).round() as usize).min(C118_MAX); } // crowd118
                    if crowd141() { // crowd141: raw retail count (VERIFIED <= 26) x K, cap C141_MAX
                        let raw = ((sel.target.unwrap_or_else(|| target_for(sel.density)) as f32 * 26.0 / MAX_PEDS as f32).round() as usize).clamp(1, 26);
                        C141_RAW.store(raw, std::sync::atomic::Ordering::Relaxed);
                        self.crowd.target = ((raw as f32 * c141_k()).round() as usize).clamp(4, C141_MAX);
                        log::info!("crowd141: retail count {raw} x {} -> target {}", c141_k(), self.crowd.target);
                    }
                    if pedspawn36() { self.crowd.target = ((self.crowd.target as f32 * 26.0 / MAX_PEDS as f32).round() as usize).max(1); log::info!("peds36 retail spawn model: target {}", self.crowd.target); } // peds36: raw retail count
                    if crate::options::gfx53_on() { let k = crate::options::gfx().crowd_scale(); if k != 1.0 { self.crowd.target = ((self.crowd.target as f32 * k).round() as usize).max(1); log::info!("gfx53 crowd density x{k}: target {}", self.crowd.target); } } // gfx53: menu Crowd Density
                    log::info!(
                        "peds: category {:?}, {} peds, presets {:?}",
                        sel.category.as_deref().unwrap_or("(fallback)"),
                        self.crowd.target,
                        sel.presets
                    );
                }
                Ok(Msg::Life(set, clips)) => {
                    log::info!("npc19: life clips {set}: {}", clips.summary());
                    self.life_sets.insert(set, clips);
                }
                Ok(Msg::Char(mut c)) => {
                    // perf24: textures go through the staged uploader (see top of receive).
                    let pre = c.take_pre();
                    let (mut ups, mut held) = (Vec::new(), Vec::new());
                    for d in pre {
                        match renderer.begin_texture_upload(d) {
                            Ok(t) => held.push(t),
                            Err(u) => ups.push(u),
                        }
                    }
                    if !ups.is_empty() {
                        self.perf24_stage = Some(Perf24Stage { c, ups, held });
                        break;
                    }
                    if let Some(g) = upload_char(renderer, *c) {
                        let walk = g.clips.get(&Locomotion::Walk).map(|(_, s)| *s).filter(|s| *s > 0.3 && *s < 3.0);
                        self.cruise.push(walk.unwrap_or(DEFAULT_WALK));
                        log::info!("peds: preset {} ({}) ready (walk {:.2} m/s, {} walk / {} idle variants)", g.preset, g.ch.anim_set, self.cruise.last().copied().unwrap_or(0.0), g.walk_variants.len(), g.idle_variants.len()); // people14
                log::info!("pedanim53: preset {} clip root speeds walk {:?} run {:?} sprint {:?} flee {FLEE_SPEED}", g.preset, g.clips.get(&Locomotion::Walk).map(|c| c.1), g.clips.get(&Locomotion::Run).map(|c| c.1), g.clips.get(&Locomotion::Sprint).map(|c| c.1)); // pedai53
                        self.presets.push(g);
                    }
                    break; // people15 (perf): one preset upload (8-46 ms each) per frame, not all at once
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.rx = None;
                    log::info!("peds: loading finished ({} presets)", self.presets.len());
                    break;
                }
            }
        }
    }

    /// One frame. Walk mode: around the player; free camera: around the
    /// ground under the camera (needs collision there, see
    /// `Player::plan_at`).
    pub fn update(&mut self, dt: f32, player: &Player, camera: &FlyCamera, world: &World, renderer: &mut Renderer) {
        if self.dir.is_none() {
            return;
        }
        let t0 = std::time::Instant::now(); // people15 (perf): section timings, see PEDS SLOW
        self.receive(renderer);
        let t_recv = t0.elapsed().as_secs_f32() * 1000.0;
        if self.suspended {
            // scene22: ambient spawning off (cutscene / mission script): remove the crowd, spawn nothing.
            if !self.crowd.members.is_empty() {
                self.crowd.clear();
            }
            return;
        }
        self.frame += 1;
        if self.started && self.rx.is_none() {
            self.since_loaded += dt;
        }
        if self.started && self.rx.is_some() {
            self.load_wait += dt.max(0.0);
        }
        let phys = player.physics();
        let focus = if player.active {
            // In a car (drive.rs) the crowd keeps living around the car.
            let driving = player.in_vehicle();
            if !player.ready() && !driving { // curb8a: was on_ground(): any jump / curb wedge froze the crowd
                return;
            }
            let p = player.position();
            Focus { center: p, player: (!driving).then_some(p), view: Some((camera.pos, camera.forward())) }
        } else {
            match phys.raycast(camera.pos, Vec3::NEG_Y, 150.0) {
                Some(h) => Focus { center: h.point, player: None, view: Some((camera.pos, camera.forward())) },
                None => {
                    self.crowd.clear();
                    return;
                }
            }
        };
        if !self.started {
            self.start(chunk_at(world, focus.center));
        }
        if pedspawn37() || pedfade38() { // peds37: horizontal fov for the retail side planes / forward cone // peds38: + fade 'seen' test
            let (sw, sh) = renderer.size();
            let hfov = 2.0 * ((camera.fov_y_deg.to_radians() * 0.5).tan() * sw.max(1) as f32 / sh.max(1) as f32).atan();
            HFOV37.store(hfov.to_bits(), std::sync::atomic::Ordering::Relaxed);
        }
        // peds37: STILWATER_PEDS37_ROUTE=1 logs a long sidewalk route from here once ("x,z;x,z" for STILWATER_QA_PATH).
        static ROUTE37: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if std::env::var("STILWATER_PEDS37_ROUTE").is_ok_and(|v| v.trim() == "1") && !ROUTE37.load(std::sync::atomic::Ordering::Relaxed)
            && let Some(sw) = crate::ped_spawn::sidewalk::graph() {
            ROUTE37.store(true, std::sync::atomic::Ordering::Relaxed);
            let mut rng = Rng::new(37);
            let best = (0..40).filter_map(|_| sw.route(focus.center, &mut rng, (600.0, 900.0))).max_by_key(|r| r.len());
            if let Some(r) = best {
                let txt: Vec<String> = r.iter().step_by(2).map(|p| format!("{:.0},{:.0}", p.x, p.z)).collect();
                log::info!("peds37 ROUTE n={} {}", r.len(), txt.join(";"));
            }
        }
        // crowd24: the crowd follows the district (retail spawn category per chunk): when the focus enters a chunk
        // of another category, load that category's presets (gang turf included); new peds use the new set once
        // 4 of its presets are up, the old ones walk off / recycle (no pop). STILWATER_CROWD24_REPLAN=0 = off.
        if let Some(b) = self.crowd24_pending {
            if self.presets.len() >= b + 4 || (self.rx.is_none() && self.perf24_stage.is_none()) {
                if self.presets.len() > b { self.crowd.preset_base = b; log::info!("crowd24 replan: new peds from presets {b}..{}", self.presets.len()); }
                self.crowd24_pending = None;
            }
        }
        self.crowd24_t += dt;
        if self.crowd24_t > 3.0 && self.started && self.rx.is_none() && self.perf24_stage.is_none() && self.since_loaded > 5.0
            && self.presets.len() < 60 && !std::env::var("STILWATER_CROWD24_REPLAN").is_ok_and(|v| v.trim() == "0") {
            self.crowd24_t = 0.0;
            let c = chunk_at(world, focus.center);
            if c.is_some() && c != self.crowd24_chunk {
                log::info!("crowd24 replan: chunk {:?} -> {:?}", self.crowd24_chunk, c);
                self.since_loaded = 0.0;
                self.start(c);
            }
        }
        // Teleport (or toggled modes far apart): start over.
        if self.last_center.is_some_and(|c| (c - focus.center).length() > DESPAWN) {
            self.crowd.clear();
        }
        self.last_center = Some(focus.center);
        let t1 = std::time::Instant::now();
        self.nav.update(world, focus.center, dt); // npc11
        let t_nav = t1.elapsed().as_secs_f32() * 1000.0;
        // people14: no spawning while the presets are still streaming in (max 5 s), else the
        // whole first fill used the first preset that arrived (a street of clones).
        { // homie30: followers steer before the crowd moves
            let fw = camera.forward();
            let back = -Vec3::new(fw.x, 0.0, fw.z).normalize_or(Vec3::Z);
            let (pp, car) = if player.active { if player.in_vehicle() { (None, Some(player.position())) } else { (Some(player.position()), None) } } else { (None, None) };
            self.homies30_pre(pp, car, back, phys, dt);
            self.crowd.keep = self.homies.ids().collect();
            let t175 = std::time::Instant::now();
            self.spots175(focus.center, focus.view, phys, dt); // gang175 GANGSPOT175 (#84)
            self.qa175(focus.center, phys, dt, t175.elapsed().as_secs_f32() * 1000.0);
            self.qa176(focus.center, dt);
            self.crowd.keep.extend(self.s175.live.iter().map(|x| x.1));
            for m in self.crowd.members.iter_mut().filter(|m| self.homies.has(m.id)) { m.react.fight = 0.0; } // homies never fight back the player
        }
        self.pedanim53(dt); // pedai53: U4 flee speed = shown run clip speed (+ QA scare / stats)
        let cruise: &[f32] = if self.rx.is_some() && self.load_wait < 5.0 { &[] } else { &self.cruise };
        let t1 = std::time::Instant::now();
        let water = |x: f32, z: f32| world.water_height_at(x, z); // npc20
        // npc21: player-car dodge + car knockdown. npc22: VERIFIED live (audio12_2203: player car at 11 m/s, 3 peds knocked down + got up, others dodged) -> default ON; STILWATER_NPC21_CARS=0 turns it off.
        let npc21_cars = !std::env::var("STILWATER_NPC21_CARS").is_ok_and(|v| v.trim() == "0");
        self.crowd.player_car = (npc21_cars && player.active && player.in_vehicle()).then(|| player.position()); // npc21
        self.crowd.tick_water(phys, focus, cruise, dt, Some(&self.nav), Some(&water)); // npc11 // npc20: + water
        pedhit125_qa(&mut self.crowd, phys, camera, dt); // car125 (#127 look test only)
        let hits = if npc21_cars { self.crowd.car_hits() } else { Vec::new() };
        for (id, h) in hits { // npc21: cars knock peds down
            let pre142 = self.crowd.members.iter().find(|m| m.id == id).and_then(|m| self.presets.get(m.preset)).map(|c| c.preset.clone()); // phys142 NOTOR142
            let o = self.hit(id, h);
            if let Some(p) = pre142.filter(|_| matches!(o, crate::ped_react::HitOutcome::Knockdown | crate::ped_react::HitOutcome::Killed) && !self.homies.has(id)) { crate::combat::car_hit142(h.from, &p, o == crate::ped_react::HitOutcome::Killed, Some(self.crowd.player_car.is_some_and(|c| (c - h.from).length() < 6.0))); } // phys142 NOTOR142 (#228)
            if self.crowd.player_car.is_some_and(|c| (c - h.from).length() < 6.0) { crate::persona128::event(crate::persona128::HIT_HUMAN); } // play128 #60
            log::info!("npc21 CAR HIT ped {id} speed {:.1} m/s -> {o:?}", h.damage / 8.0);
        }
        let mut hits139: Vec<(u64, crate::ped_react::PedHit)> = Vec::new(); // coord139 RAG139
        if solid138_on() { // car138 SOLID138 (#180): walkers never stand inside a physics car
            for m in self.crowd.members.iter_mut().filter(|m| m.dead.is_none() && !m.frozen && !m.react.busy()) {
                if self.homies.has(m.id) { continue; } /* followers get in / out of the player's car themselves */
                if rag139_on() { /* coord139 RAG139 (#201): a MOVING car reaching a walker = a car hit (ragdoll), not a sideways shove */
                    if let Some((w, v)) = crate::sr2_drivers::car_push139v(phys, m.walker.pos, 0.45).filter(|(w, _)| w.length() > 0.01) {
                        let hv = Vec3::new(v.x, 0.0, v.z);
                        let sp = hv.length();
                        if sp >= CAR_KNOCK_SPEED {
                            let dir = hv / sp;
                            let side = Vec3::new(w.x, 0.0, w.z).normalize_or_zero();
                            m.walker.pos += w; /* out of the body first (ragdoll starts outside the car) */
                            m.walker.route.clear();
                            let hd = (dir * 0.7 + side * 0.3).normalize_or(dir);
                            hits139.push((m.id, crate::ped_react::PedHit { from: m.walker.pos - dir * 1.5, dir: hd, damage: sp * 8.0, kind: crate::ped_react::PedHitKind::Vehicle, knockdown: true, killed: sp > CAR_KILL_SPEED }));
                            continue;
                        }
                    }
                }
                if let Some(w) = crate::sr2_drivers::car_push86(phys, m.walker.pos, 0.45).filter(|w| w.length() > 0.01) {
                    if N138.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 40 {
                        log::info!("solid138: ped {} at ({:.1},{:.1},{:.1}) inside a car box -> pushed {:.2} m", m.id, m.walker.pos.x, m.walker.pos.y, m.walker.pos.z, w.length());
                    }
                    m.walker.pos += w;
                    if w.length() > 0.3 { m.walker.route.clear(); }
                }
            }
        }
        for (id, h) in hits139 { // coord139 RAG139 (#201)
            let pre142 = self.crowd.members.iter().find(|m| m.id == id).and_then(|m| self.presets.get(m.preset)).map(|c| c.preset.clone()); // phys142 NOTOR142
            let o = self.hit(id, h);
            if let Some(p) = pre142.filter(|_| matches!(o, crate::ped_react::HitOutcome::Knockdown | crate::ped_react::HitOutcome::Killed) && !self.homies.has(id)) { crate::combat::car_hit142(h.from, &p, o == crate::ped_react::HitOutcome::Killed, Some(self.crowd.player_car.is_some_and(|c| (c - h.from).length() < 8.0))); } // phys142 NOTOR142 (#228)
            if self.crowd.player_car.is_some_and(|c| (c - h.from).length() < 8.0) { crate::persona128::event(crate::persona128::HIT_HUMAN); }
            log::info!("rag139 CAR HIT ped {id} speed {:.1} m/s -> {o:?}", h.damage / 8.0);
        }
        if stilwater_traffic2::director::jam138_on() { // car138 JAM138 (#182): walkers inside a traffic car's footprint step out sideways
            let cars = &self.crowd.cars;   /* (sim position, forward); the knock-down of fast cars ran above (car_hits) */
            for m in self.crowd.members.iter_mut().filter(|m| m.dead.is_none() && !m.frozen && !m.react.busy()) {
                if self.homies.has(m.id) { continue; }
                for (cp, cf) in cars {
                    let f = Vec3::new(cf.x, 0.0, cf.z).normalize_or_zero();
                    if f == Vec3::ZERO || (m.walker.pos.y - cp.y).abs() > 2.0 { continue; }
                    let to = Vec3::new(m.walker.pos.x - cp.x, 0.0, m.walker.pos.z - cp.z);
                    let along = to.dot(f);
                    let lat_v = to - f * along;
                    let lat = lat_v.length();
                    if along.abs() > CAR_HALF_LEN + 0.3 || lat > CAR_HALF_W + 0.35 { continue; }
                    let side = if lat > 1e-3 { lat_v / lat } else { Vec3::new(-f.z, 0.0, f.x) };
                    m.walker.pos += side * (CAR_HALF_W + 0.36 - lat).min(2.5 * dt.max(1.0 / 120.0)); /* <= 2.5 m/s side-step, not a teleport (GUESSED) */
                    break;
                }
            }
        }
        let t_tick = t1.elapsed().as_secs_f32() * 1000.0;
        { // spawn20: metrics (spawn20 SPAWNS / spawn20 LIVE)
            let live: Vec<Vec3> = self.crowd.members.iter().filter(|m| m.dead.is_none()).map(|m| m.walker.pos).collect();
            if let Ok(mut g) = PED_POS.lock() { g.clear(); g.extend_from_slice(&live); } // npc22: live-test target list
            if let Ok(mut g) = CALM34.lock() { // peds34: calm ambient walkers (not fleeing / fighting / homies) for the sidewalk metric
                g.clear();
                g.extend(self.crowd.members.iter().filter(|m| m.dead.is_none() && m.walker.flee_from.is_none() && m.fear <= 0.0 && !m.react.busy() && !self.crowd.keep.contains(&m.id)).map(|m| m.walker.pos));
            }
            crate::ped_spawn::audit(dt, phys, Some(&self.nav).filter(|n| n.ready()), Some(&water), &live);
        }
        let t1 = std::time::Instant::now();
        // people14: each new ped picks one of its preset's retail walk variants ("walk variant N"
        // in the skeleton-set table; 0 = main walk) and cruises at that clip's root speed (same
        // +-12 % jitter), so a crowd of one preset no longer marches in lockstep.
        // npc16: costume / mascot presets (e.g. PD_X_M_FoodMascot-01, the soda-cup suit) are rare
        // in retail; equal preset odds made 1 in 6 peds a giant soda cup. At most ONE such ped.
        let rare = |p: &GpuChar| { let l = p.preset.to_ascii_lowercase(); l.contains("mascot") || l.contains("costume") };
        let mut rare_live = self.crowd.members.iter().filter(|m| m.styled && self.presets.get(m.preset).is_some_and(|c| rare(c))).count();
        let np = self.presets.len();
        for m in self.crowd.members.iter_mut().filter(|m| !m.styled) {
            m.styled = true;
            if np > 1 && self.presets.get(m.preset).is_some_and(|c| rare(c)) {
                if rare_live >= 1 {
                    if let Some(k) = (1..np).map(|k| (m.preset + k) % np).find(|&k| !rare(&self.presets[k])) {
                        m.preset = k;
                    }
                } else {
                    rare_live += 1;
                }
            }
            let Some(c) = self.presets.get(m.preset) else { continue };
            let ni = c.idle_variants.len() as u64;
            if ni > 0 {
                m.anim.idle_variant = ((m.id.wrapping_mul(0xD6E8_FEB8_6659_FD93) >> 35) % (ni + 1)) as u8;
            }
            let n = c.walk_variants.len();
            if n == 0 {
                continue;
            }
            let h = m.id.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33;
            let pick = (h % (n as u64 + 1)) as usize;
            if pick == 0 {
                continue;
            }
            let main = self.cruise.get(m.preset).copied().unwrap_or(DEFAULT_WALK).max(0.1);
            let jitter = (m.walker.cruise / main).clamp(0.8, 1.2);
            m.anim.variant = pick as u8;
            m.walker.cruise = c.walk_variants[pick - 1].1 * jitter;
        }
        let mut tq146 = t1; // cpu146 diag
        crate::perf15::lap146("peds.a.style", &mut tq146); // cpu146 diag
        if !self.logged && self.crowd.members.len() >= MIN_PEDS.min(self.crowd.target) {
            self.logged = true;
            log::info!("peds: {} pedestrians around {:?}", self.crowd.members.len(), focus.center);
        }
        let cam = camera.pos;
        // melee17: fighters chase + punch the player, hit peds play retail reaction clips.
        let target = (player.active && !player.in_vehicle()).then(|| player.position());
        // pedai53: STILWATER_CHASE53_QA=<s> = at <s> s (pedanim53 clock) up to 4 living peds 8-25 m from the player start fighting him (fast-chase QA)
        if let (Some(tq), Some(p)) = (std::env::var("STILWATER_CHASE53_QA").ok().and_then(|v| v.trim().parse::<f32>().ok()), target) {
            thread_local! { static D: std::cell::Cell<(f32, bool)> = const { std::cell::Cell::new((0.0, false)) }; }
            let (t, done) = D.with(|c| c.get());
            let t = t + dt;
            if !done && t >= tq {
                let mut n = 0;
                for m in self.crowd.members.iter_mut().filter(|m| m.dead.is_none() && !m.frozen) {
                    let d = (m.walker.pos - p).length();
                    if n < 4 && (8.0..25.0).contains(&d) { m.react.provoke(p); n += 1; }
                }
                log::info!("pedanim53 CHASE QA: {n} peds provoked at {p:.1}");
                D.with(|c| c.set((t, true)));
            } else { D.with(|c| c.set((t, done))); }
        }
        self.chase152_qa(target, dt); // npc152 QA only
        let (c152, pv152) = (crate::chase152::on(), crate::chase152::pvel(0, player.position(), dt)); // npc152 CHASE152
        self.npc24_gang_aggro(target); // npc24: rival gang members in their turf go for the player
        if ped67_qa() { self.ped67_check(phys, dt); } // gang128 #67 QA only (STILWATER_PED67_QA=1): log peds standing on cars
        for m in self.crowd.members.iter_mut().filter(|m| m.dead.is_none() && !m.frozen) {
            if m.react.bump178 > 0.0 { // fix178 BUMP178: 1 s after the stumble he stops, looks (3 s) and says the collision line
                let b0 = m.react.bump178;
                m.react.bump178 = (b0 - dt.clamp(0.0, 0.1)).max(0.0);
                if m.react.fighting() || m.react.rag.is_some() { m.react.bump178 = 0.0; }
                else {
                    m.walker.idle = m.walker.idle.max(m.react.bump178.min(0.5));
                    if b0 > crate::hit178::BUMP_LOOK && m.react.bump178 <= crate::hit178::BUMP_LOOK { let (id, pos) = (m.id, m.walker.pos); self.crowd.events.push(crate::ped_life::PedEvent { id, pos, kind: crate::ped_life::PedEventKind::Bump, other: 0 }); }
                }
            }
            if !m.react.busy() && !m.react.fighting() {
                m.walker.chase152 = false; // npc152
                continue;
            }
            let was_fighting = m.react.fighting();
            m.react.pv152 = pv152; // npc152
            m.react.sp152 = m.walker.speed; // npc152
            let off152 = !c152; // npc152 (gunmen too: npc24_gang_guns below still stops them to shoot)
            m.walker.chase152 = false;
            m.react.yaw178 = m.walker.yaw; // fix178
            let o = crate::ped_react::step(&mut m.react, &self.react_clips, m.id, dt, m.walker.pos, target);
            let s178 = std::mem::take(&mut m.react.step178); // fix178 HIT178: the flinch clip's stagger step, not through walls / off ledges
            if s178.length() > 1e-4 {
                let free = ![0.5f32, 1.3].iter().any(|h| phys.raycast_static(m.walker.pos + Vec3::Y * *h, s178.normalize(), s178.length() + 0.35).is_some());
                if free && let Some(h) = phys.raycast_static(m.walker.pos + s178 + Vec3::Y * 0.6, Vec3::NEG_Y, 1.2).filter(|h| h.distance > 0.1) { m.walker.pos = h.point; }
            }
            if let Some(a) = o.attack {
                self.attacks.push(a);
            }
            if let Some(f) = o.face {
                let to = Vec3::new(f.x - m.walker.pos.x, 0.0, f.z - m.walker.pos.z);
                if to.length_squared() > 1e-4 {
                    // melee18: turn to the attacker over a few frames (was a 1-frame snap)
                    let goal = yaw_of(to);
                    let d = (goal - m.walker.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                    let k = 1.0 - (-dt.clamp(0.0, 0.1) / 0.08).exp();
                    m.walker.yaw += d * k;
                }
            } else if let (Some(p), true) = (o.chase, off152) { // npc152: old (a running chaser turns in Walker::step)
                let to = Vec3::new(p.x - m.walker.pos.x, 0.0, p.z - m.walker.pos.z);
                if to.length_squared() > 1e-4 {
                    let d = (yaw_of(to) - m.walker.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                    m.walker.yaw += d * (1.0 - (-dt.clamp(0.0, 0.1) / 0.08).exp());
                }
            }
            if o.rag_timeout {
                rag_settle(m); // npc23: ragdoll never settled -> get up anyway
            }
            if let Some(p) = o.chase {
                if m.react.cruise0 <= 0.0 {
                    m.react.cruise0 = m.walker.cruise;
                }
                m.walker.flee_from = None;
                m.walker.idle = 0.0;
                m.walker.cruise = if m.walker.run53 > 0.0 { m.walker.run53 } else { FLEE_SPEED }; // pedai53: chase at the run clip's speed
                m.walker.route = vec![p];
                if !off152 { // npc152 CHASE152
                    m.walker.chase152 = true;
                    if let Some(v) = o.pace { m.walker.cruise = v.min(m.walker.cruise); }
                }
            } else if c152 && let (Some(v), Some(p)) = (o.lunge, target) { // npc152 CHASE152: the punch goes on at the run's pace, no dead stop
                m.walker.route.clear();
                m.walker.idle = m.walker.idle.max(0.05);
                let to = Vec3::new(p.x - m.walker.pos.x, 0.0, p.z - m.walker.pos.z);
                let (dir, sdt) = (to.normalize_or_zero(), dt.clamp(0.0, 0.1));
                let v = m.walker.speed + (v - m.walker.speed).clamp(-14.0 * sdt, crate::chase152::ACCEL * sdt);
                let v = if to.length() < 0.8 { 0.0 } else { v.max(0.0) };
                m.walker.speed = v;
                m.walker.why152 = 1024;
                if v > 0.05 {
                    let step = dir * v * sdt;
                    let free = ![0.5f32, 1.3].iter().any(|h| phys.raycast_static(m.walker.pos + Vec3::Y * *h, dir, step.length() + 0.35).is_some());
                    let np = m.walker.pos + step;
                    match phys.raycast_static(np + Vec3::Y * 0.6, Vec3::NEG_Y, 1.4).filter(|h| free && h.distance > 0.1) {
                        Some(h) => m.walker.pos = h.point,
                        None => m.walker.speed = 0.0,
                    }
                }
            } else if o.hold && !off152 && m.react.rag.is_none() && m.react.clip.is_none() { // npc152: waits at punch distance
                m.walker.why152 = 1024;
                m.walker.route.clear();
                m.walker.idle = m.walker.idle.max(0.3);
                m.walker.speed = (m.walker.speed - 14.0 * dt).max(0.0);
            } else if o.hold || m.react.busy() {
                m.walker.why152 = 1024; // npc152
                m.walker.route.clear(); N39R[3].fetch_add(1, std::sync::atomic::Ordering::Relaxed); // peds39 diag
                m.walker.idle = m.walker.idle.max(0.3);
                m.walker.speed = 0.0;
            }
            if let Some(from) = o.flee {
                m.walker.flee_from = Some(from);
                m.fear = m.fear.max(FLEE_SECONDS_REACT);
            }
            if was_fighting && !m.react.fighting() && m.react.cruise0 > 0.0 {
                m.walker.cruise = std::mem::take(&mut m.react.cruise0);
                m.walker.route.clear();
            }
        }
        crate::perf15::lap146("peds.a.react", &mut tq146); // cpu146 diag
        self.npc24_gang_guns(target, phys, dt); // npc24: armed gang members shoot beyond punch reach
        self.gangin176(phys, dt); // gang176 (#155 / #159)
        self.npc23_ragtest(dt);
        crate::perf15::lap146("peds.a.guns", &mut tq146); // cpu146 diag
 // npc23: hook self-test (env only)
        for (i, m) in self.crowd.members.iter_mut().enumerate() {
            let Some(c) = self.presets.get(m.preset) else { continue };
            if let Some((p, y, g)) = crate::grab36::victim_pose(m.id, player.position(), player.facing(), &c.ch.rig, self.react_clips.get(crate::ped_react::Clip::FlinchBack)) { m.walker.pos = p; m.walker.yaw = y; m.palette = c.ch.palette_from_global(&g); continue; } // sr2grab36: held ped in the shield slot
            // npc23: a killed ragdoll lies as the physics left it.
            if m.dead.is_some()
                && let Some(r) = m.react.rag.as_ref().filter(|r| r.posed && r.pose.len() == c.ch.rig.bones.len())
            {
                m.palette = c.ch.palette_from_global(&r.pose);
                continue;
            }
            // combat: dead -> death clip; fleeing -> run.
            if let (Some(t), Some(d)) = (m.dead, &self.death) {
                let g = d.sample(&c.ch.rig, t.min(d.duration()));
                // melee18: a punched ped falls from its reaction pose (no pop).
                let from = m.react.last_pose();
                let g = if t < 0.15 && from.len() == g.len() { crate::entities::blend_global(from, &g, (t / 0.15).clamp(0.0, 1.0)) } else { g };
                m.palette = c.ch.palette_from_global(&g);
                continue;
            }
            // melee17: reaction / punch clip on the body.
            // melee18: blended in/out over locomotion, cross-faded between clips.
            let react_pose = m.react.pose(&self.react_clips, dt, |a, t| a.sample(&c.ch.rig, t));
            if let Some((g, w)) = &react_pose
                && *w >= 0.999
            {
                m.palette = c.ch.palette_from_global(g);
                continue;
            }
            // npc20: walk/stand hysteresis. A ped whose speed hovers around 0.3 m/s (curb wait,
            // stepping aside, arriving) flipped Walk <-> Idle every few frames and restarted the
            // walk cycle each time (user s20: "the animation loops").
            let moving = if matches!(m.anim.state(), Locomotion::Walk | Locomotion::Run) { m.walker.speed > 0.12 } else { m.walker.walking() };
            // pedai53: U4 - a running ped below the walk/run midpoint (sqrt(walk*run) clip speeds, 15 %
            // hysteresis) shows the walk clip: no run cycle at the 0.5x clamp + sliding feet.
            let slow53 = crate::sr2_peds::pedanim53_on() && self.presets.get(m.preset).is_some_and(|c| {
                let (w, r) = (c.clips.get(&Locomotion::Walk).map_or(1.1, |x| x.1.max(0.3)), c.clips.get(&Locomotion::Run).map_or(4.0, |x| x.1.max(0.3)));
                let mid = (w * r).sqrt() * if m.anim.state() == Locomotion::Run { 0.85 } else { 1.0 };
                m.walker.speed < mid
            });
            let chase53 = crate::sr2_peds::pedanim53_on() && m.react.fighting(); // pedai53: fighters closing in run (was a 2x walk at 3.6 m/s)
            if chase53 && moving { // pedai53: chase stats (every 30th chasing frame)
                static C53: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                if C53.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 20 == 0 {
                    let cs = self.presets.get(m.preset).and_then(|c| c.clips.get(&Locomotion::Run)).map_or(0.0, |c| c.1);
                    log::info!("pedanim53 CHASE ped {} speed {:.2} run clip {:.2} slow53 {slow53} -> {}", m.id, m.walker.speed, cs, if slow53 { "Walk" } else { "Run" });
                }
            }
            let state = if (m.walker.flee_from.is_some() || self.homies.runs(m.id) || chase53) && moving && !slow53 { // homie30: running homies
                Locomotion::Run
            } else if moving {
                Locomotion::Walk
            } else {
                Locomotion::Idle
            };
            if m.walker.chase152 { m.anim.keep_phase152(c, state); } // npc152
            // motion13 (s13-fps_audit): far peds animate at 30 Hz of real time, the same at
            // 30 / 60 / 200+ fps (was: every other render frame with 2*dt).
            let far = (m.walker.pos - cam).length() > 45.0;
            let anim_dt = dt.clamp(0.0, 1.0 / 15.0); // people12 (s12-npc_anim): bounded anim step
            let _ = i;
            let step = if far && !m.palette.is_empty() {
                m.far_acc += anim_dt;
                if m.far_acc < 1.0 / 30.0 {
                    continue;
                }
                std::mem::take(&mut m.far_acc).min(1.0 / 15.0)
            } else {
                m.far_acc = 0.0;
                anim_dt
            };
            // npc19: retail life clips (fidgets, talk gestures, phone, warm hands, reactions,
            // cower run when fleeing) over the locomotion pose.
            let life_pose = if react_pose.is_none() {
                self.life_sets.get(&c.ch.anim_set.trim().to_ascii_lowercase()).and_then(|s| m.life.pose_for(s, moving, m.walker.flee_from.is_some(), m.walker.speed, m.walker.idle, step, |a, t| a.sample(&c.ch.rig, t))) // npc20: stand_left
            } else {
                None
            };
            // gunai123 (#113): armed gang members (and armed homies) in a fight hold the retail pistol ready stance, aimed,
            // with a fire clip per shot (was: shooting from the plain idle / run pose, arms down).
            let gun123 = crate::mission::gunai123::on() && self.react_clips.gun123.ready() && m.dead.is_none() && m.react.rag.is_none() && ((m.react.fighting() && gang_gun(&c.preset, m.id).is_some()) || (self.homies.armed(m.id) && (m.react.fighting() || crate::mission::gunai123::ally124_on()))); // gang124 ALLY124: homies with a target hold the stance (they never 'fight' in ped_react)
            let gclips123 = self.react_clips.gun123.for_gun(gang_gun(&c.preset, m.id).is_some_and(|g| g.rifle)); // AK123: rifle gunmen in the AK set
            m.react.g123.engaged = gun123;
            let smv124 = m.react.g123.smv.take(); // gang124 STREET124: strafe / back-off step of this frame
            m.react.g123.mv = smv124.map_or(Vec3::new(m.walker.yaw.sin(), 0.0, m.walker.yaw.cos()), |v| v.normalize_or_zero());
            let gspeed123 = match smv124 { Some(v) => v.length(), None => if moving { m.walker.speed } else { 0.0 } };
            m.palette = match react_pose.as_ref().or(life_pose.as_ref()) {
                // melee18: reaction fading in/out over the locomotion pose
                Some((g, w)) if *w >= 0.999 && life_pose.is_some() && !gun123 => c.ch.palette_from_global(g), // npc19
                Some((g, w)) => {
                    let loco = crate::entities::advance_global(c, &mut m.anim, state, m.walker.speed, step);
                    let loco = crate::mission::gunai123::pose(gclips123, &c.ch.rig, &mut m.react.g123, gspeed123, m.walker.yaw, loco, step); // gunai123
                    if loco.len() == g.len() { c.ch.palette_from_global(&crate::entities::blend_global(&loco, g, *w)) } else { c.ch.palette_from_global(g) }
                }
                None => {
                    let g = crate::entities::advance_global(c, &mut m.anim, state, m.walker.speed, step);
                    let g = crate::mission::gunai123::pose(gclips123, &c.ch.rig, &mut m.react.g123, gspeed123, m.walker.yaw, g, step); // gunai123
                    crate::entities::palette_of(c, &g)
                }
            };
        }
        crate::perf15::lap146("peds.a.loop", &mut tq146); // cpu146 diag
        // npc24: gun in the hand of armed gang members while they fight.
        for m in self.crowd.members.iter_mut() {
            let armed = (m.dead.is_none() && m.react.fighting() && m.react.rag.is_none() && self.presets.get(m.preset).is_some_and(|c| gang_gun(&c.preset, m.id).is_some())) || self.homies.armed(m.id); // homie30: + homies with a target
            m.react.gun = None;
            if armed && let Some(c) = self.presets.get(m.preset) && m.palette.len() == c.ch.rig.bones.len() {
                let global = palette_to_global(&c.ch.rig, &m.palette);
                let model = Mat4::from_rotation_translation(Quat::from_rotation_y(m.walker.yaw), m.walker.pos);
                m.react.gun = crate::combat::hand_transform(&c.ch, &global, model, crate::combat::Hand::Right);
            }
        }
        crate::perf15::lap146("peds.a.hand", &mut tq146); // cpu146 diag
        self.sr2.set_category(self.crowd24_cat.as_deref()); // sr2peds43: district body sets
        self.sr2.update(&self.crowd.members, &self.presets, camera.pos, renderer, dt); // sr2peds41: SR2 bodies (off unless STILWATER_SR2PEDS41=1)
        if crate::chase152::log_on() { self.chase152_log(player.position(), pv152.length()); } // npc152 QA only
        crate::perf15::lap146("peds.a.sr2", &mut tq146); // cpu146 diag
        crate::ped_audio::observe(dt, player, camera.pos, camera.forward(), &self.crowd.members, &self.presets, &self.nav, &std::mem::take(&mut self.crowd.events)); // vox19: ped voices + footsteps (ped_audio.rs)
        crate::perf15::lap146("peds.a.audio", &mut tq146); // cpu146 diag
        // people15 (perf): log any frame where the crowd costs > 4 ms (hunting the 5 s hitch).
        let t_anim = t1.elapsed().as_secs_f32() * 1000.0;
        let total = t0.elapsed().as_secs_f32() * 1000.0;
        crate::perf15::sub("peds.recv", t_recv); // people15: detail for the perf15 HITCH line
        crate::perf15::sub("peds.nav", t_nav);
        crate::perf15::sub("peds.tick", t_tick);
        crate::perf15::sub("peds.anim", t_anim);
        if total > 20.0 || (total > 6.0 && self.frame % 60 == 0) { // rate-limited
            log::warn!("people15 PEDS SLOW {total:.1} ms: recv {t_recv:.1} nav {t_nav:.1} tick {t_tick:.1} anim {t_anim:.1} (peds {}, nav pending {})", self.crowd.members.len(), self.nav.pending());
        }
    }

    /// npc152 QA (#278): STILWATER_CHASE152_QA=<start s>[,<n fighters>]: from then on keep n (default 3) unarmed living peds within
    /// 25 m of the player in a fight with him (fight timer topped up every frame, new ones picked 5-22 m away).
    fn chase152_qa(&mut self, target: Option<Vec3>, dt: f32) {
        static Q: std::sync::OnceLock<Option<(f32, usize, bool)>> = std::sync::OnceLock::new(); // third value 1 = gang members only (armed ones too)
        let Some((at, n, gang)) = *Q.get_or_init(|| { let v = std::env::var("STILWATER_CHASE152_QA").ok()?; let mut i = v.split(','); Some((i.next()?.trim().parse().ok()?, i.next().and_then(|x| x.trim().parse().ok()).unwrap_or(3), i.next().is_some_and(|x| x.trim() == "1"))) }) else { return };
        thread_local! { static T: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) }; }
        let t = T.with(|c| { c.set(c.get() + dt); c.get() });
        let Some(p) = target.filter(|_| t >= at) else { return };
        let presets = &self.presets;
        let gun = |m: &Member| presets.get(m.preset).is_none_or(|c| if gang { gang_tag(&c.preset).is_none() } else { gang_gun(&c.preset, m.id).is_some() });
        let mut have = 0;
        for m in self.crowd.members.iter_mut().filter(|m| m.dead.is_none() && !m.frozen && m.react.fighting()) {
            if gun(m) || (m.walker.pos - p).length() > 24.0 { continue; }
            m.react.fight = m.react.fight.max(5.0);
            have += 1;
        }
        if have < n {
            let pick = self.crowd.members.iter_mut().filter(|m| m.dead.is_none() && !m.frozen && !m.react.fighting() && !m.react.busy() && !gun(m) && (5.0..22.0).contains(&(m.walker.pos - p).length()) && (m.walker.pos.y - p.y).abs() < 3.0)
                .min_by(|a, b| a.walker.pos.distance(p).total_cmp(&b.walker.pos.distance(p)));
            if let Some(m) = pick { m.react.provoke(p); m.walker.flee_from = None; m.fear = 0.0; log::info!("chase152 qa: ped {} fights at {:.1} m", m.id, m.walker.pos.distance(p)); }
        }
        if let Ok(mut f) = crate::chase152::QA_FIGHT.lock() { *f = self.crowd.members.iter().filter(|m| m.dead.is_none() && m.react.fighting() && !gun(m)).map(|m| m.walker.pos).collect(); }
    }

    /// npc152 QA (#278): one CSV line per fighting ped.
    fn chase152_log(&self, p: Vec3, pspeed: f32) {
        for m in self.crowd.members.iter().filter(|m| m.dead.is_none() && (m.react.fighting() || m.react.busy())) {
            let who = self.presets.get(m.preset).map_or("?", |c| c.preset.as_str());
            let (st, t) = m.anim.qa131();
            let anim = self.sr2.dbg152(m.id).unwrap_or_else(|| format!("sr1,{st:?},{t:.3}"));
            let act = if m.react.rag.is_some() { "ragdoll".into() } else { m.react.clip.map_or("-".to_string(), |c| format!("{c:?}")) };
            crate::chase152::row("ped", m.id, who, m.walker.pos, m.walker.yaw, p, pspeed, m.walker.speed, m.walker.run53, m.walker.why152, &act, &anim);
        }
    }

    /// people12: debug line-up for appearance shots (STILWATER_PED_LINEUP=1 after --ped-check):
    /// one ped per loaded preset variant (then repeats) in a row `dist` m ahead of the camera,
    /// frozen and facing it. Peds left over are dropped.
    pub(crate) fn lineup(&mut self, camera: &FlyCamera, world: &impl RayWorld, dist: f32, count: usize) {
        let f = camera.forward();
        let f = Vec3::new(f.x, 0.0, f.z).normalize_or_zero();
        let right = Vec3::new(-f.z, 0.0, f.x);
        let n = count.min(self.crowd.members.len());
        self.crowd.members.truncate(n);
        let presets = self.presets.len().max(1);
        for (i, m) in self.crowd.members.iter_mut().enumerate() {
            let off = (i as f32 - (n as f32 - 1.0) * 0.5) * 1.1;
            let mut p = camera.pos + f * dist + right * off;
            if let Some(y) = ground_near(world, p, camera.pos.y + 2.0) {
                p.y = y;
            }
            m.preset = i % presets;
            m.walker.pos = p;
            m.walker.yaw = yaw_of(camera.pos - p);
            m.walker.speed = 0.0;
            m.walker.route.clear();
            m.frozen = true;
            m.palette.clear();
        }
        log::info!("people12: lineup of {n} peds ({} presets: {})", self.presets.len(), self.presets.iter().map(|c| c.preset.as_str()).collect::<Vec<_>>().join(", "));
    }

    // ---- npc11: navmesh access + --ped-check view

    pub(crate) fn nav(&self) -> &crate::ped_nav::PedNav {
        &self.nav
    }

    pub(crate) fn nav_mut(&mut self) -> &mut crate::ped_nav::PedNav {
        &mut self.nav
    }

    /// One ped's movement state (diagnostics).
    pub(crate) fn debug_ped(&self, id: u64) -> String {
        self.crowd.members.iter().find(|m| m.id == id).map_or(String::new(), |m| {
            let w = &m.walker;
            format!("blk {} spd {:.2} idle {:.1} route {} wp {:?} flee {}", w.block, w.speed, w.idle, w.route.len(), w.route.first().map(|p| (p.x.round(), p.z.round())), w.flee_from.is_some())
        })
    }

    /// Living peds: id, feet, walking, standing on purpose (idle timer).
    /// car138 SOLID138 QA only: move the nearest live ambient walker (not a follower) to `p` (feet), stop its route; returns its id.
    pub(crate) fn qa_place138(&mut self, p: Vec3) -> Option<u64> {
        let keep = &self.crowd.keep;
        let m = self.crowd.members.iter_mut().filter(|m| m.dead.is_none() && !m.frozen && !m.react.busy() && !keep.contains(&m.id))
            .min_by(|a, b| a.walker.pos.distance_squared(p).total_cmp(&b.walker.pos.distance_squared(p)))?;
        m.walker.pos = p;
        m.walker.route.clear();
        Some(m.id)
    }

    /// play173 TRAF173 (#214 'NPC traffic hits peds every few seconds'): traffic braked only for a ped already inside its lane corridor
    /// (traffic16, 1.7 m) - a ped stepping off the curb / crossing / fleeing into the road entered it a few metres in front of a
    /// 10-12 m/s car = too late to stop. Now where each walking ped will be in 0.6 / 1.2 s (his heading x speed) is an obstacle
    /// point too (like CARSEE124 does for the walking player). Look-ahead times GUESSED. STILWATER_TRAF173=0 = old.
    pub(crate) fn walk_ahead173(&self) -> Vec<Vec3> {
        let mut v = Vec::new();
        for m in self.crowd.members.iter().filter(|m| m.dead.is_none() && !m.frozen && m.walker.speed > 0.3) {
            let d = Vec3::new(m.walker.yaw.sin(), 0.0, m.walker.yaw.cos()) * m.walker.speed;
            v.push(m.walker.pos + d * 0.6);
            v.push(m.walker.pos + d * 1.2);
        }
        v
    }

    pub(crate) fn check_view(&self) -> Vec<(u64, Vec3, bool, bool)> {
        self.crowd.members.iter().filter(|m| m.dead.is_none()).map(|m| (m.id, m.walker.pos, m.walker.walking(), m.walker.idle > 0.0)).collect()
    }

    // ---- combat: hooks for combat.rs

    pub(crate) fn set_death_clip(&mut self, clip: sr_anim::Anim) {
        self.death = Some(clip);
    }

    /// melee17: retail flinch / knockdown / get-up / punch clips (combat loader).
    pub(crate) fn set_react_clips(&mut self, clips: crate::ped_react::Clips) {
        if crate::hit178::on() { crate::hit178::set_clips(|i| clips.get(crate::ped_react::Clip::Fl(i as u8)).cloned()); } // fix178
        self.react_clips = clips;
    }

    /// melee17 (COORD16 PedHit API): a confirmed hit on ped `id`. `killed` (combat's
    /// health ledger) plays the death clip; otherwise a directional retail flinch or a
    /// knockdown + get-up, then the ped flees or (gangs, cops, some men) fights back.
    pub(crate) fn hit(&mut self, id: u64, h: crate::ped_react::PedHit) -> crate::ped_react::HitOutcome {
        use crate::ped_react::HitOutcome;
        if h.kind == crate::ped_react::PedHitKind::Vehicle && h.knockdown && let Some(m) = self.crowd.members.iter().find(|m| m.id == id && m.dead.is_none()) { crate::blood176::car_hit(m.walker.pos + Vec3::Y * 0.9, h.dir); } // blood176 (Gore Extra)
        if h.killed {
            let alive = self.crowd.members.iter().any(|m| m.id == id && m.dead.is_none());
            if !alive {
                return HitOutcome::Ignored;
            }
            // npc24: killed while already a ragdoll -> the SAME body goes on (no second body for
            // the ped = two ragdolls fighting over its pose, 04:14Z log) and stays down dead.
            if let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id && m.react.rag.as_ref().is_some_and(|r| !r.settled)) {
                if let Some(r) = m.react.rag.as_mut() {
                    r.killed = true;
                }
                m.dead = Some(0.0);
                m.walker.speed = 0.0;
                m.walker.flee_from = None;
                log::info!("npc24 RAGDOLL ped {id} killed while ragdolled -> same body, stays down");
                return HitOutcome::Killed;
            }
            let mut yaw0 = None; // npc23: a ragdoll starts from the pose as shown (no turn to the shooter)
            if let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id) {
                m.react = Default::default();
                yaw0 = Some(m.walker.yaw);
            }
            self.kill(id, h.from);
            if self.rag_on {
                if let (Some(y), Some(m)) = (yaw0, self.crowd.members.iter_mut().find(|m| m.id == id)) {
                    m.walker.yaw = y;
                }
                self.npc23_rag_begin(id, &h, true);
            }
            return HitOutcome::Killed;
        }
        let presets = &self.presets;
        // play119 #57: a knockdown by a car the PLAYER is not driving (traffic) is no reason to go for the player
        let npc_car119 = carhit119_on() && h.kind == crate::ped_react::PedHitKind::Vehicle && self.crowd.player_car.is_none_or(|c| (c - h.from).length() > 6.0);
        let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id && m.dead.is_none() && !m.frozen) else { return HitOutcome::Ignored };
        let preset = presets.get(m.preset).map_or("", |c| c.preset.as_str());
        let mut fights = crate::ped_react::fighter(preset, m.id) && !npc_car119;
        if npc_car119 { log::info!("play119 carhit: ped {id} ({preset}) knocked down by an NPC car -> does not fight the player"); }
        let mut v53 = None; // pedai53: retail victim rule (2 hits, personality row)
        if crate::ped_react::punchreact53_on() && h.kind == crate::ped_react::PedHitKind::Punch && !m.react.fighting()
            && let Some(f) = crate::ped_react::victim53(&mut m.react, preset, m.id) {
            fights = f;
            v53 = Some(m.react.decided53);
        }
        // play122 #107 SAINTS122: Third Street Saints (ts_ presets = the player's gang) never turn on the player, whatever
        // hit them (USER s122 log 20:53:22: the player's shots at VK thugs hit Saint 2133 -> 'fights true' -> chase).
        // USER: retail Saints never attack the player (retail rule not found in data; GUESSED = USER statement). =0 old.
        let saint122 = saints122_on() && preset.to_ascii_lowercase().starts_with("ts_");
        if saint122 && (fights || v53 == Some(1)) {
            log::info!("play122 saints107: Saints ped {id} ({preset}) hit by {:?} -> would fight the player, suppressed", h.kind);
            fights = false;
        }
        m.react.hit_y178 = crate::hit178::take(id).map(|x| x.0); // fix178
        let out = crate::ped_react::on_hit(&mut m.react, heading(m.walker.yaw), m.walker.pos, &h, fights);
        let out = if let Some(d) = v53.filter(|_| out == HitOutcome::Ignored) {
            // pedai53: hit while down / getting up: keep the decision for after the get-up (fight
            // via provoke, flee via step since calm53 is off), and no combat scare_one.
            if d == 1 && !saint122 { m.react.provoke(h.from); } // play122: not a Saint
            HitOutcome::Flinch
        } else { out };
        if let Some(d) = v53 {
            if d == 3 || d == 4 { m.life.want_react = if d == 3 { 3 } else { 2 }; }
            log::info!("punchreact53: victim {id} ({preset}) hit {} decision {d} (0 calm 1 fight 2 flee 3 watch 4 cheer 5 nothing) -> {out:?}", m.react.hits53);
        }
        if out != HitOutcome::Ignored {
            m.walker.speed = 0.0;
            m.walker.route.clear();
            m.walker.flee_from = None;
            m.fear = 0.0;
            log::info!("melee17: ped {id} ({preset}) {out:?} clip {:?} fights {fights}", m.react.clip);
            let pos = m.walker.pos;
            self.crowd.events.push(crate::ped_life::PedEvent { id, pos, kind: crate::ped_life::PedEventKind::Pain, other: 0 }); // npc19 -> vox19
        }
        if out == HitOutcome::Knockdown && self.rag_on {
            self.npc23_rag_begin(id, &h, false); // npc23: knockdown -> ragdoll (fall clip kept as fallback)
        }
        out
    }

    /// npc24: rival gang members (LC / VK / WR team models, crowd23 turf spawns) attack the player
    /// on foot who comes within GANG_AGGRO m (the player is a Saint; retail research in
    /// incoming/s24-gang_hostile). Gang members near one that is fighting join in.
    /// STILWATER_NPC24_GANG=0 = off.
    fn npc24_gang_aggro(&mut self, target: Option<Vec3>) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| !std::env::var("STILWATER_NPC24_GANG").is_ok_and(|v| v.trim() == "0")) {
            return;
        }
        let Some(p) = target else { return };
        static R: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
        let aggro = *R.get_or_init(|| std::env::var("STILWATER_NPC24_GANG_R").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(GANG_AGGRO));
        let presets = &self.presets;
        let gang_of = |m: &Member| presets.get(m.preset).and_then(|c| gang_tag(&c.preset));
        let mut hot: Vec<(Vec3, u8)> = Vec::new();
        for m in self.crowd.members.iter_mut().filter(|m| m.dead.is_none() && !m.frozen) {
            let Some(g) = gang_of(m) else { continue };
            if m.react.fighting() {
                hot.push((m.walker.pos, g));
                continue;
            }
            if m.react.busy() {
                continue;
            }
            let d = p - m.walker.pos;
            let flat = Vec3::new(d.x, 0.0, d.z).length();
            // coord123 AGGRO123 (#117 USER s123: 'they're not supposed to attack me on sight, they have to be provoked first, just
            // like in the OG game'): on-sight attacks only once the player has notoriety with that gang (level >= 1); at 0 they
            // fight only when provoked (hit / shot at / a fighting friend nearby - the join pass below). STILWATER_AGGRO123=0 = old.
            if aggro123_on() && gang_level123(g) == 0 && !pedqa123() { continue; }
            if flat < aggro && d.y.abs() < 3.0 {
                m.react.provoke(p);
                m.walker.flee_from = None;
                m.fear = 0.0;
                log::info!("npc24 GANG ped {} (gang {g}) sees the player at {flat:.1} m -> attacks", m.id);
                hot.push((m.walker.pos, g));
            }
        }
        if hot.is_empty() {
            return;
        }
        for m in self.crowd.members.iter_mut().filter(|m| m.dead.is_none() && !m.frozen) {
            let Some(g) = gang_of(m) else { continue };
            if m.react.fighting() || m.react.busy() {
                continue;
            }
            let d = p - m.walker.pos;
            let near = Vec3::new(d.x, 0.0, d.z).length() < 22.0 && d.y.abs() < 4.0; // ped_react drops a fight beyond 25 m
            if near && hot.iter().any(|(q, hg)| *hg == g && (*q - m.walker.pos).length() < GANG_JOIN) {
                m.react.provoke(p);
                m.walker.flee_from = None;
                m.fear = 0.0;
                log::info!("npc24 GANG ped {} (gang {g}) joins the fight", m.id);
            }
        }
    }

    /// npc24: armed gang members (see `gang_gun`) that are fighting the player and see him
    /// (static-world LOS chest to chest) between punch reach and GUN_RANGE stop, face him and
    /// fire; Combat::update turns the shots into muzzle flash / tracer / sound / damage.
    /// Out of sight or out of range they keep chasing (ped_react step).
    fn npc24_gang_guns(&mut self, target: Option<Vec3>, phys: &PhysicsWorld, dt: f32) {
        if crate::gang175::gangfight175_on() && crate::mission::gunai123::on() { return self.gang_guns175(target, phys, dt); } // gang175 (#58 / #84)
        let Some(p) = target else { return };
        let dt = dt.clamp(0.0, 0.1);
        let presets = &self.presets;
        for m in self.crowd.members.iter_mut().filter(|m| m.dead.is_none() && !m.frozen && m.react.fighting() && m.react.clip.is_none() && m.react.rag.is_none()) {
            let Some(g) = presets.get(m.preset).and_then(|c| gang_gun(&c.preset, m.id)) else { continue };
            let d = p - m.walker.pos;
            let flat = Vec3::new(d.x, 0.0, d.z).length();
            m.react.gun_cd = (m.react.gun_cd - dt).max(0.0);
            if flat < crate::ped_react::REACH + 1.5 || flat > GUN_RANGE || d.y.abs() > 4.0 {
                continue;
            }
            let from = m.walker.pos + Vec3::Y * 1.35;
            let mut to = p + Vec3::Y * 1.2;
            let ray = to - from;
            let len = ray.length();
            if crate::los188::on() { // los188: the chest or the head has to be free
                let Some(a) = crate::los188::aim(phys, from, p, crate::los188::crouched(), false) else { continue };
                to = a;
            } else if len < 0.1 || phys.raycast_static(from, ray / len, len).is_some_and(|h| h.distance < len - 0.5) {
                continue; // no line of sight: keep chasing
            }
            // Stand and shoot.
            m.walker.route.clear();
            m.walker.speed = 0.0;
            m.walker.idle = m.walker.idle.max(0.3);
            let goal = yaw_of(Vec3::new(d.x, 0.0, d.z));
            let dy = (goal - m.walker.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
            m.walker.yaw += dy * (1.0 - (-dt / 0.1).exp());
            // gang124 STREET124 (#113 a): strafe / hold / crouch / back off while shooting (retail ready walks), walls block the step
            if crate::mission::gunai123::street124_on() && crate::mission::gunai123::on() {
                let rr = ((m.id ^ u64::from(m.react.gun_cd.to_bits()).rotate_left(17) ^ u64::from(m.walker.pos.x.to_bits())).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 40) as f32 / 16_777_216.0;
                let (dir, sp) = crate::mission::gunai123::steer(&mut m.react.g123, "street ped", Vec3::new(d.x, 0.0, d.z), true, true, Vec3::ZERO, rr, dt);
                if sp > 0.0 && dir.length_squared() > 1e-4 {
                    let step = dir * sp * dt;
                    let blocked = [0.5f32, 1.2].iter().any(|h| phys.raycast_static(m.walker.pos + Vec3::Y * *h, dir, step.length() + 0.4).is_some());
                    if blocked { crate::mission::gunai123::blocked(&mut m.react.g123); } else {
                        let np = m.walker.pos + step;
                        match phys.raycast_static(np + Vec3::Y * 1.0, Vec3::NEG_Y, 2.2).filter(|h| h.distance > 0.01) {
                            Some(h) => { m.walker.pos = h.point; m.react.g123.smv = Some(dir * sp); }
                            None => crate::mission::gunai123::blocked(&mut m.react.g123), // no ground there (ledge / water)
                        }
                    }
                }
                crate::mission::gunai123::qa_note(m.walker.pos, p); // QA camera only
            }
            if m.react.gun_cd > 0.0 || !m.react.g123.can_fire(false) || dy.abs() > 0.35 || // gunai123: no shot while reloading
                presets.get(m.preset).is_some_and(|c| crate::grab36::gang_hold38(&c.preset)) { // sr2grab38: no shots while the player holds one of their own
                continue;
            }
            m.react.gun_n = m.react.gun_n.wrapping_add(1);
            let h = (m.id ^ u64::from(m.react.gun_n).wrapping_mul(0x9E37_79B9_7F4A_7C15)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            let r1 = ((h >> 40) & 0xFFFF) as f32 / 65535.0;
            let r2 = ((h >> 20) & 0xFFFF) as f32 / 65535.0;
            m.react.gun_cd = g.gap * (0.75 + 0.5 * r2);
            // Closer = more accurate (GUESSED falloff).
            let acc = g.accuracy * (1.25 - flat / GUN_RANGE).clamp(0.3, 1.2);
            let muzzle = m.react.gun.map_or(from, |t| t.transform_point3(Vec3::new(0.0, 0.0, 0.2)));
            self.gun_shots.push(PedShot { ped: m.id, from: muzzle, to, hit: r1 < acc, rifle: g.rifle });
            if crate::mission::gunai123::on() { crate::mission::gunai123::fired(&mut m.react.g123, self.react_clips.gun123.for_gun(g.rifle), r2); if m.react.gun_n % 4 == 1 { log::info!("gunai123: street ped {} fires at {:.1} m (shot {})", m.id, flat, m.react.gun_n); } } // gunai123: retail fire clip / reload
        }
    }

    /// gang176 GANGIN176 (#155 / #159): fighting street peds do not stand in walls / props.
    fn gangin176(&mut self, phys: &PhysicsWorld, dt: f32) {
        let on = crate::gang175::gangin176_on();
        thread_local! { static L: std::cell::Cell<(f32, u32, u32, f32)> = const { std::cell::Cell::new((0.0, 0, 0, 0.0)) }; }
        let mut l = L.with(|c| c.get());
        for m in self.crowd.members.iter_mut().filter(|m| m.dead.is_none() && !m.frozen && m.react.fighting() && m.react.rag.is_none()) {
            l.1 += 1;
            let p = m.walker.pos;
            let Some((push, depth)) = phys.overlap_push130(p, 0.3, 1.8, 0.35, crate::props_dyn::ID_BASE) else { m.react.b175.ok = p; continue };
            if depth < 0.04 { m.react.b175.ok = p; }
            if depth >= 0.12 { l.2 += 1; }
            l.3 = l.3.max(depth);
            if !on || depth < 0.06 { continue; }
            let ok = m.react.b175.ok;
            if depth >= 0.12 && ok != Vec3::ZERO && (ok - p).length() < 2.5 { m.walker.pos = ok; }
            else if push.is_finite() && push.length() >= 0.01 { m.walker.pos += push.with_y(0.0); }
        }
        l.0 += dt;
        if l.0 >= 2.0 {
            if l.2 > 0 { log::info!("gangin176: fighting street peds inside a wall / prop in {:.0} % of their frames (deepest {:.2} m), push-out {on}", 100.0 * l.2 as f32 / l.1.max(1) as f32, l.3); }
            l = (0.0, 0, 0, 0.0);
        }
        L.with(|c| c.set(l));
    }

    /// gang175 GANGFIGHT175 (#58 / #84): armed street gang members in a fight (gang175::street175 decides): walk round obstacles into
    /// sight, cover, strafe, shoot at the retail beretta cadence. Replaces npc24_gang_guns.
    fn gang_guns175(&mut self, target: Option<Vec3>, phys: &PhysicsWorld, dt: f32) {
        use crate::gang175 as g5;
        let dt = dt.clamp(0.0, 0.1);
        let presets = &self.presets;
        let armed = |m: &Member| presets.get(m.preset).is_some_and(|c| gang_gun(&c.preset, m.id).is_some());
        let mut foes: Vec<(u64, Vec3)> = Vec::new();
        for m in self.crowd.members.iter_mut() {
            if !m.react.fighting() { m.react.armed175 = false; continue; }
            m.react.armed175 = m.dead.is_none() && armed(m);
            if m.react.armed175 { foes.push((m.id, m.react.g123.cover.unwrap_or(m.walker.pos))); }
        }
        let Some(p) = target else { return };
        if foes.is_empty() { return; }
        let v = m_speed175(p, dt);
        let sight = |o: Vec3, d: Vec3, l: f32| if crate::los188::on() { (!crate::los188::clear(phys, o, o + d * l)).then_some(0.0) /* los188: cars / crates hide him too */ } else { phys.raycast_static(o, d, l).map(|h| h.distance) };
        let solid = |o: Vec3, d: Vec3, l: f32| phys.raycast(o, d, l).map(|h| h.distance);
        // homie188: the player's street homies on their feet, outside the car
        let homies188: Vec<(u64, Vec3)> = if crate::mission::actors::homie188::on() {
            self.crowd.members.iter().filter(|m| m.dead.is_none() && !m.frozen && m.react.rag.is_none() && self.homies.has(m.id) && !self.homies.hidden(m.id)).map(|m| (m.id, m.walker.pos)).collect()
        } else { Vec::new() };
        let low188 = crate::los188::crouched();
        let mut marks188: std::collections::HashMap<u64, u64> = Default::default();
        for m in self.crowd.members.iter_mut().filter(|m| m.dead.is_none() && m.react.armed175) {
            let (pos, eye) = (m.walker.pos, m.walker.pos + Vec3::Y * 1.35);
            let roll = ((m.id ^ u64::from(pos.x.to_bits()).rotate_left(13) ^ u64::from(m.react.gun_n)).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as f32 / 16_777_216.0;
            let r = &mut m.react;
            let t = r.b175.target188(&mut r.g123, &homies188, pos, p, || crate::los188::aim(phys, eye, p, low188, false).is_some(), |h| crate::los188::clear(phys, eye, h + Vec3::Y * 1.3), roll, dt);
            r.b175.low188 = t.is_none() && low188;
            if let Some((id, _)) = t { marks188.insert(m.id, id); }
        }
        let mut homie_shots188: Vec<(PedShot, Option<u64>)> = Vec::new();
        let at: Vec<Vec3> = self.crowd.members.iter().filter(|m| m.react.armed175).map(|m| m.walker.pos).collect();
        let _ = &at;
        // gang176: one path plan per frame for a man who has lost sight of the player
        for m in self.crowd.members.iter_mut().filter(|m| m.dead.is_none() && m.react.armed175) {
            let b = &mut m.react.b175;
            if b.los { b.path.clear(); b.plan_t = 0.0; continue; }
            b.plan_t -= dt;
            if b.lost > 20.0 { continue; } // gives up (GUESSED)
            if !b.path.is_empty() { m.react.fight = m.react.fight.max(3.0); }
        }
        if crate::gang178::plan178_on() { self.plan178(); } else // gang178 PLAN178: the search goes on over several frames
        if let Some(m) = self.crowd.members.iter_mut().filter(|m| m.dead.is_none() && m.react.armed175 && !m.react.b175.los && m.react.b175.lost > 0.3 && (m.react.b175.plan_t <= 0.0 || (m.react.b175.plan_t < 2.5 && (m.react.b175.path_to - m.react.b175.goal188).length() > 5.0))).min_by(|a, b| a.react.b175.plan_t.total_cmp(&b.react.b175.plan_t)) {
            let t = std::time::Instant::now();
            let p = m.react.b175.goal188; // homie188
            let (r, ok) = self.nav.chase_route176(m.walker.pos, p).unwrap_or_default();
            if m.id % 3 == 0 || t.elapsed().as_micros() > 1500 { log::info!("gang176: street gunman {} plans his way: {} m (reaches him: {ok}) in {:.2} ms", m.id, r.len(), t.elapsed().as_secs_f32() * 1000.0); }
            let b = &mut m.react.b175;
            b.path = r;
            b.path_to = p;
            b.blocked = !ok;
            b.plan_t = if ok { 4.0 } else { 7.0 };
        }
        let presets = &self.presets; // gang178: borrowed again after the plan
        for m in self.crowd.members.iter_mut().filter(|m| m.dead.is_none() && !m.frozen && m.react.armed175 && m.react.clip.is_none() && m.react.rag.is_none()) {
            let Some(c) = presets.get(m.preset) else { continue };
            let Some(g) = gang_gun(&c.preset, m.id) else { continue };
            let mark188 = marks188.get(&m.id).copied(); // homie188: everything below is about his target `p`
            let p = m.react.b175.goal188;
            let d = p - m.walker.pos;
            let flat = Vec3::new(d.x, 0.0, d.z).length();
            m.react.gun_cd = (m.react.gun_cd - dt).max(0.0);
            if (mark188.is_none() && flat < crate::ped_react::REACH + 0.5) || flat > g5::RANGE175 + 5.0 || d.y.abs() > 8.0 { continue; }
            let rr = ((m.id ^ u64::from(m.react.gun_cd.to_bits()).rotate_left(17) ^ u64::from(m.walker.pos.x.to_bits())).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 40) as f32 / 16_777_216.0;
            let mv = g5::street175(&mut m.react.b175, &mut m.react.g123, m.id, m.walker.pos, p, &sight, &solid, &foes, rr, dt);
            if m.react.b175.los { m.react.fight = m.react.fight.max(12.0); } // keeps fighting while he sees the player
            m.walker.route.clear();
            m.walker.speed = 0.0;
            m.walker.idle = m.walker.idle.max(0.3);
            m.walker.chase152 = false;
            let look = if mv.face || mv.dir == Vec3::ZERO { Vec3::new(d.x, 0.0, d.z) } else { mv.dir };
            let dy = (yaw_of(look) - m.walker.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
            m.walker.yaw += dy * (1.0 - (-dt / 0.1).exp());
            if mv.speed > 0.0 && mv.dir.length_squared() > 1e-4 {
                let np = m.walker.pos + mv.dir * mv.speed * dt;
                if !phys.raycast_static(m.walker.pos + Vec3::Y * 0.9, mv.dir, mv.speed * dt + 0.35).is_some()
                    && let Some(h) = phys.raycast_static(np + Vec3::Y * 1.0, Vec3::NEG_Y, 2.2).filter(|h| h.distance > 0.01) {
                    m.walker.pos = h.point;
                    m.react.g123.smv = Some(mv.dir * mv.speed);
                }
            }
            crate::mission::gunai123::qa_note(m.walker.pos, p); // QA camera only
            let from = m.walker.pos + Vec3::Y * 1.35;
            if m.react.gun_cd > 0.0 || !m.react.b175.los || flat > g5::RANGE175 || !m.react.g123.can_fire(false) || dy.abs() > 0.35 || crate::grab36::gang_hold38(&c.preset) { continue; }
            let to = if crate::los188::on() { // los188: at the chest or the head, whatever is free now
                let Some(a) = crate::los188::aim(phys, from, p, m.react.b175.low188, false) else { m.react.gun_cd = 0.1; continue };
                a
            } else { p + Vec3::Y * 1.2 };
            m.react.gun_n = m.react.gun_n.wrapping_add(1);
            let h = (m.id ^ u64::from(m.react.gun_n).wrapping_mul(0x9E37_79B9_7F4A_7C15)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            let r1 = ((h >> 40) & 0xFFFF) as f32 / 65535.0;
            let r2 = ((h >> 20) & 0xFFFF) as f32 / 65535.0;
            m.react.gun_cd = g.gap * (0.8 + 0.4 * r2); // beretta 500-750 ms
            let muzzle = m.react.gun.map_or(from, |t| t.transform_point3(Vec3::new(0.0, 0.0, 0.2)));
            if let Some(h) = mark188 { // homie188: combat resolves it like the homies' own shots (damage, kill -> 30 s to revive him)
                homie_shots188.push((PedShot { ped: m.id, from: muzzle, to, hit: r1 < g5::hit_chance175(flat, 0.0) * g5::HOMIE_HIT188, rifle: g.rifle }, Some(h)));
            } else {
                self.gun_shots.push(PedShot { ped: m.id, from: muzzle, to, hit: r1 < g5::hit_chance175(flat, v), rifle: g.rifle });
            }
            crate::mission::gunai123::fired(&mut m.react.g123, self.react_clips.gun123.for_gun(g.rifle), r2);
            if m.react.gun_n % 4 == 1 { log::info!("gangfight175: street ped {} fires at {flat:.1} m (shot {}, cover {})", m.id, m.react.gun_n, m.react.g123.cover.is_some()); }
        }
        self.homies.shots.extend(homie_shots188);
        // QA / log: how many gunmen move, see him, are in cover (every 2 s while a fight runs)
        thread_local! { static L: std::cell::Cell<(f32, u32, u32, u32, u32)> = const { std::cell::Cell::new((0.0, 0, 0, 0, 0)) }; }
        let mut l = L.with(|c| c.get());
        l.0 += dt;
        for m in self.crowd.members.iter().filter(|m| m.react.armed175) {
            l.1 += 1;
            l.2 += u32::from(m.react.g123.smv.is_some());
            l.3 += u32::from(m.react.b175.los);
            l.4 += u32::from(m.react.g123.cover.is_some());
        }
        if l.0 >= 2.0 {
            let n = l.1.max(1) as f32;
            log::info!("gangfight175: {} gunmen; last 2 s: moving {:.0} %, see the player {:.0} %, cover {:.0} %", foes.len(), 100.0 * l.2 as f32 / n, 100.0 * l.3 as f32 / n, 100.0 * l.4 as f32 / n);
            l = (0.0, 0, 0, 0, 0);
        }
        L.with(|c| c.set(l));
    }

    /// gang178 PLAN178: one gunman's way to the player at a time, at most SLICE178 per frame (was: the whole search in one frame, 1-3.6 ms).
    fn plan178(&mut self) {
        const SLICE178: std::time::Duration = std::time::Duration::from_micros(250);
        let t = std::time::Instant::now();
        if self.plan178.is_none() {
            let Some(m) = self.crowd.members.iter().filter(|m| m.dead.is_none() && m.react.armed175 && !m.react.b175.los && m.react.b175.lost > 0.3 && (m.react.b175.plan_t <= 0.0 || (m.react.b175.plan_t < 2.5 && (m.react.b175.path_to - m.react.b175.goal188).length() > 5.0))).min_by(|a, b| a.react.b175.plan_t.total_cmp(&b.react.b175.plan_t)) else { return };
            let (id, p) = (m.id, m.react.b175.goal188); // homie188: the way to his own target
            match self.nav.chase_begin178(m.walker.pos, p) {
                Some(j) => self.plan178 = Some((id, j, 0, 0.0, 0.0)),
                None => { if let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id) { let b = &mut m.react.b175; b.path.clear(); b.path_to = p; b.blocked = true; b.plan_t = 7.0; } return; }
            }
        }
        let Some((id, mut j, n, sum, worst)) = self.plan178.take() else { return };
        let done = self.nav.chase_step178(&mut j, SLICE178);
        let ms = t.elapsed().as_secs_f32() * 1000.0;
        let (n, sum, worst) = (n + 1, sum + ms, worst.max(ms));
        let Some((r, ok)) = done else { self.plan178 = Some((id, j, n, sum, worst)); return };
        log::info!("plan178: street gunman {id} plans his way: {} m (reaches him: {ok}), {} cells in {n} frames, worst {worst:.2} ms, sum {sum:.2} ms", r.len(), j.pops);
        if let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id) {
            let b = &mut m.react.b175;
            b.path = r;
            b.path_to = j.to;
            b.blocked = !ok;
            b.plan_t = if ok { 4.0 } else { 7.0 };
        }
    }

    /// gang175 QA only (STILWATER_GANG175_CAM=wide|near|both): camera on the fighting gang members, else 4.5 m from the nearest street gang
    /// member; every 2 s one line with the gang ped count, distances and the cost of spots175.
    fn qa175(&self, center: Vec3, phys: &PhysicsWorld, dt: f32, ms: f32) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("STILWATER_GANG175_CAM").is_ok_and(|v| !v.trim().is_empty())) { return; }
        let sight = |o: Vec3, d: Vec3, l: f32| phys.raycast_static(o, d, l).map(|h| h.distance);
        let gang: Vec<&Member> = self.crowd.members.iter().filter(|m| m.dead.is_none() && self.presets.get(m.preset).is_some_and(|c| gang_tag(&c.preset).is_some())).collect();
        let foes: Vec<Vec3> = gang.iter().filter(|m| m.react.fighting()).map(|m| m.walker.pos).collect();
        if !foes.is_empty() { crate::gang175::qa_cam175(center, &foes, &sight, dt); }
        else if let Some(m) = gang.iter().min_by(|a, b| { let k = |m: &Member| (m.walker.pos - center).length() + if std::env::var("STILWATER_GANG175_CAM").is_ok_and(|v| v.trim() == match m.life.act { crate::ped_life::Act::Forty => "forty", crate::ped_life::Act::Blunt => "blunt", _ => "-" }) { -1000.0 } else { 0.0 }; k(a).total_cmp(&k(b)) }) {
            let c = m.walker.pos + heading(m.walker.yaw) * 0.8 + Vec3::Y * 1.0;
            // the first of 12 directions with 5 m of free sight
            let cam = (0..12).map(|i| c + (heading(i as f32 * std::f32::consts::TAU / 12.0) * if std::env::var("STILWATER_GANG175_CAM").is_ok_and(|v| v.trim() == "forty" || v.trim() == "blunt") { 2.4 } else { 4.6 } + Vec3::Y * 0.6)).find(|q| { let d = *q - c; sight(c, d.normalize(), d.length() + 0.3).is_none() }).unwrap_or(c + Vec3::Y * 3.0 + Vec3::X);
            // gang176: item close-up = in front of the right hand (whole upper body in the picture)
            let hand = (crate::gang175::item_qa176() != 0).then(|| self.presets.get(m.preset).filter(|c| m.palette.len() == c.ch.rig.bones.len()).and_then(|pc| crate::combat::hand_transform(&pc.ch, &palette_to_global(&pc.ch.rig, &m.palette), Mat4::from_rotation_translation(Quat::from_rotation_y(m.walker.yaw), m.walker.pos), crate::combat::Hand::Right))).flatten().map(|t| t.w_axis.truncate());
            let (c, cam) = match hand { Some(h) => { let c = (h + m.walker.pos + Vec3::Y * 1.35) * 0.5; (c, c + heading(m.walker.yaw + 0.5) * 1.5 + Vec3::Y * 0.15) } None => (c, cam) };
            let v = c - cam;
            if let Ok(mut q) = crate::mission::actors::VQA_CAM124.lock() { *q = Some((cam, (-v.x).atan2(-v.z).to_degrees(), (v.y / v.length().max(1e-3)).asin().to_degrees())); }
        }
        thread_local! { static L: std::cell::Cell<(f32, f32, u32, f32)> = const { std::cell::Cell::new((0.0, 0.0, 0, 0.0)) }; }
        let (mut t, mut sum, mut n, mut mx) = L.with(|c| c.get());
        thread_local! { static W176: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) }; } // gang176: worst frame of the 2 s
        W176.with(|w| w.set(w.get().max(dt * 1000.0)));
        t += dt; sum += ms; n += 1; mx = mx.max(ms);
        if t >= 2.0 {
            let mut d: Vec<f32> = gang.iter().map(|m| (m.walker.pos - center).length().round()).collect();
            d.sort_by(f32::total_cmp);
            log::info!("gang175 QA: {} peds (target {}), {} gang {:?} m, {} fighting; spots175 mean {:.3} max {mx:.3} ms; frame {:.1} ms worst {:.1}", self.crowd.members.len(), self.crowd.target, gang.len(), d, foes.len(), sum / n as f32, t * 1000.0 / n as f32, W176.with(|w| w.replace(0.0)));
            t = 0.0; sum = 0.0; n = 0; mx = 0.0;
        }
        L.with(|c| c.set((t, sum, n, mx)));
    }

    /// gang176 QA only (STILWATER_GANG176_FIGHT=<s>): the street gang members within 60 m attack the player from second <s> on.
    fn qa176(&mut self, center: Vec3, dt: f32) {
        let Some(at) = crate::gang175::qa_fight176() else { return };
        thread_local! { static T: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) }; }
        let (a, b) = T.with(|t| { let a = t.get(); if !self.crowd.members.is_empty() { t.set(a + dt); } (a, t.get()) });
        if a < at && b >= at {
            let mut n = 0;
            for m in self.crowd.members.iter_mut().filter(|m| m.dead.is_none() && (m.walker.pos - center).length() < 60.0) {
                if self.presets.get(m.preset).is_some_and(|c| gang_tag(&c.preset).is_some()) { m.react.provoke(center); m.walker.flee_from = None; m.fear = 0.0; n += 1; }
            }
            log::info!("gang176 QA: {n} gang members attack");
        }
    }

    /// gang175 GANGSPOT175 (#84): gang members at the retail street spots of the hood's gang (see gang175.rs).
    fn spots175(&mut self, center: Vec3, view: Option<(Vec3, Vec3)>, phys: &PhysicsWorld, dt: f32) {
        use crate::gang175 as g5;
        if !g5::gangspot175_on() { return; }
        // the crowd target counts civilians only: + the live spot men
        let s = &mut self.s175;
        let used = &mut s.used;
        s.live.retain(|(k, id)| match self.crowd.members.iter().find(|m| m.id == *id) {
            Some(m) => m.dead.is_none(),
            None => { used.retain(|u| u != k); false } // gang176: crowd cleared (cutscene, mission): the corner fills again
        });
        if self.crowd.target != s.last_target { s.base = self.crowd.target; }
        self.crowd.target = s.base + s.live.len();
        s.last_target = self.crowd.target;
        let spots = g5::spots175();
        if spots.is_empty() || self.presets.is_empty() { return; }
        let flat = |a: Vec3| Vec3::new(a.x - center.x, 0.0, a.z - center.z).length();
        // gone far away: remove; the spot can be used again
        let gone: Vec<u64> = s.live.iter().filter(|(k, _)| flat(spots[*k].pos) > 125.0).map(|x| x.1).collect();
        if !gone.is_empty() {
            let far = |m: &Member| gone.contains(&m.id) && flat(m.walker.pos) > 100.0;
            self.crowd.members.retain(|m| !far(m));
        }
        s.used.retain(|k| flat(spots[*k].pos) < 140.0);
        // stay on the spot, talk to the others
        for m in self.crowd.members.iter_mut().filter(|m| m.dead.is_none()) {
            let Some((k, _)) = s.live.iter().find(|x| x.1 == m.id) else { continue };
            if m.react.fighting() || m.walker.flee_from.is_some() { if matches!(m.life.act, crate::ped_life::Act::Forty | crate::ped_life::Act::Blunt) { m.life.act = crate::ped_life::Act::None; } } // gang176: hands free
            if m.react.fighting() || m.react.busy() || m.walker.flee_from.is_some() || m.walker.idle > 1.0 { continue; }
            let sp = &spots[*k];
            if (m.walker.pos - sp.pos).with_y(0.0).length() > 1.5 { if m.walker.route.is_empty() { m.walker.route = vec![sp.pos]; m.walker.idle = 0.0; } continue; }
            m.walker.route.clear();
            m.walker.idle = if act176(sp.item) == crate::ped_life::Act::Talk { 8.0 } else { 40.0 } + (m.id % 7) as f32; // gang176: long enough for a sip / a puff
            m.life.act = act176(sp.item);
            m.life.decided = true;
            m.life.face = Some(sp.pos + heading(sp.yaw) * 1.5);
        }
        s.t -= dt;
        if s.t > 0.0 { return; }
        s.t = 0.4;
        let hour = self.hour;
        if (0.0..1.0).contains(&hour) || !g5::special176() { return; } // special_spawns 01:00-24:00 // gang176: off in some missions
        let mut near: Vec<(f32, usize)> = spots.iter().enumerate().filter(|(k, sp)| flat(sp.pos) < 95.0 && !s.used.contains(k) && (!sp.weed || (10.0..21.0).contains(&hour))).map(|(k, sp)| (flat(sp.pos), k)).collect();
        if near.is_empty() || s.live.len() >= 9 { return; }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (d, k) in near {
            let sp = &spots[k];
            let g = g5::gang_at175(sp.pos);
            let models = g5::models175(g);
            if models.is_empty() { s.used.push(k); continue; }
            let have: Vec<usize> = (0..self.presets.len().min(self.cruise.len())).filter(|i| gang_tag(&self.presets[*i].preset) == Some(g) && self.presets[*i].preset.to_ascii_lowercase().contains("_m_")).collect();
            if have.len() < 3 {
                if s.asked[g as usize & 3] || self.rx.is_some() || self.perf24_stage.is_some() || self.crowd24_pending.is_some() { if have.is_empty() || self.rx.is_some() { return; } } else {
                    let Some(dir) = self.dir.clone() else { return };
                    s.asked[g as usize & 3] = true;
                    let (tx, rx) = channel();
                    if std::thread::Builder::new().name("gang175".into()).spawn(move || load_gang175(dir, models, |m| tx.send(m).is_ok())).is_ok() {
                        self.rx = Some(rx);
                        let n = self.presets.len();
                        self.crowd.only175.push((n, n + models.len()));
                        log::info!("gangspot175: loading the street models of gang {g} (spot {d:.0} m away)");
                    }
                    return;
                }
            }
            if d < 32.0 && self.since_loaded > 3.0 { continue; }
            if d < 75.0 && self.since_loaded > 3.0 && let Some((cam, fwd)) = view {
                let v = sp.pos + Vec3::Y * 1.3 - cam;
                let l = v.length().max(0.1);
                if (v / l).dot(fwd.normalize_or_zero()) > 0.6 && phys.raycast_static(cam, v / l, l - 0.5).is_none() { continue; } // in sight: no pop-in
            }
            let Some(y) = phys.raycast_static(sp.pos + Vec3::Y * 1.0, Vec3::NEG_Y, 3.0).map(|h| h.point.y) else { continue }; // ground not streamed yet
            s.used.push(k);
            if self.crowd.rng.unit() > 0.9 { continue; } // Spawn_chance .90
            // a model the two neighbours do not have
            let mates: Vec<usize> = self.crowd.members.iter().filter(|m| (m.walker.pos - sp.pos).length() < 6.0).map(|m| m.preset).collect();
            let free: Vec<usize> = have.iter().copied().filter(|i| !mates.contains(i)).collect();
            let pool = if free.is_empty() { &have } else { &free };
            let preset = pool[self.crowd.rng.below(pool.len())];
            self.crowd.serial += 1;
            let id = self.crowd.serial;
            let at = Vec3::new(sp.pos.x, y, sp.pos.z);
            let seed = id.wrapping_mul(0x5851_F42D_4C95_7F2D) ^ self.crowd.rng.next();
            let mut w = Walker::new(at, sp.yaw, self.cruise[preset], seed);
            w.idle = 6.0 + self.crowd.rng.range(0.0, 8.0);
            let mut life = crate::ped_life::Life::new(id ^ 0xA5A5);
            life.act = act176(sp.item);
            life.decided = true;
            life.face = Some(at + heading(sp.yaw) * 1.5);
            let anim = Anim::new(Locomotion::Idle, self.crowd.rng.range(0.0, 2.0));
            self.crowd.members.push(Member { walker: w, preset, anim, palette: Vec::new(), id, fear: 0.0, dead: None, frozen: false, far_acc: 0.0, fade38: 0.0, styled: false, react: Default::default(), life });
            s.live.push((k, id));
            log::info!("gangspot175: {} at a retail gang spot ({:.0},{:.0},{:.0}), {d:.0} m away, {} on the street", self.presets[preset].preset, at.x, at.y, at.z, s.live.len());
            return;
        }
    }

    /// npc24: this frame's gang gunshots at the player.
    pub(crate) fn take_gun_shots(&mut self) -> Vec<PedShot> {
        crate::gang178::take_shots178(&mut self.gun_shots); // gang178: + shots out of gang cars
        std::mem::take(&mut self.gun_shots)
    }

    /// gang176 GANGITEM176: 40oz bottle / blunt in the right hand of the street corner gang men (GML1.xtbl Props: Right Hand).
    pub(crate) fn item_instances176<'a>(&'a self, forty: Option<&'a sr_render::GpuModel>, blunt: Option<&'a sr_render::GpuModel>) -> Vec<EntityInstance<'a>> {
        use crate::ped_life::Act;
        if self.s175.live.is_empty() || !crate::gang175::gangitem176_on() { return Vec::new(); }
        self.crowd.members.iter().filter(|m| m.dead.is_none() && !m.react.fighting() && !m.react.busy() && m.react.rag.is_none() && !m.walker.walking() && m.life.cfade121 < 0.5).filter_map(|m| {
            let g = match m.life.act { Act::Forty => forty?, Act::Blunt => blunt?, _ => return None };
            let c = self.presets.get(m.preset)?;
            if m.palette.len() != c.ch.rig.bones.len() { return None; }
            let global = palette_to_global(&c.ch.rig, &m.palette);
            let model = Mat4::from_rotation_translation(Quat::from_rotation_y(m.walker.yaw), m.walker.pos);
            let t = crate::combat::hand_transform(&c.ch, &global, model, crate::combat::Hand::Right)?;
            Some(EntityInstance { model: g, transform: t, palette: None, paint: if crate::cutscene::cine121::gunlit121_on() { sr_render::charlit_paint120() } else { [1.0; 3] } })
        }).collect()
    }

    /// npc24: guns in the hands of armed gang members (`gun` = the NPC pistol model).
    pub(crate) fn gun_instances<'a>(&'a self, gun: Option<&'a sr_render::GpuModel>) -> Vec<EntityInstance<'a>> {
        let Some(g) = gun else { return Vec::new() };
        self.crowd.members.iter().filter_map(|m| m.react.gun.filter(|_| m.life.cfade121 < 0.5 /* play121b CFADE121 */).map(|t| (t, m.fade38))).map(|(t, f)| EntityInstance { model: g, transform: t, palette: None, paint: if f <= 0.0 && crate::cutscene::cine121::gunlit121_on() { sr_render::charlit_paint120() } else { sr_render::fade_paint(if f > 0.0 { f / FADE38 } else { 1.0 }) } }).collect() // peds38: gun fades with its ped // cine121 #73 GUNLIT121: opaque gun lit like its ped
    }

    // ---- npc23: ragdoll hook for rag23 (ragdoll.rs). COORD23 02:34Z.

    /// npc23: turn ragdolls on/off (rag23 turns it on when its ragdoll world is ready).
    /// Off = the old clip knockdown. STILWATER_NPC23_RAGDOLL=0 forces off.
    #[allow(dead_code)]
    pub(crate) fn set_ragdoll(&mut self, on: bool) {
        static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let off = *OFF.get_or_init(|| std::env::var("STILWATER_NPC23_RAGDOLL").is_ok_and(|v| v.trim() == "0"));
        self.rag_on = on && !off;
    }

    #[allow(dead_code)]
    pub(crate) fn ragdoll_on(&self) -> bool {
        self.rag_on
    }

    /// npc23: peds that entered the ragdoll since the last call (build a body for each).
    #[allow(dead_code)]
    pub(crate) fn take_ragdoll_starts(&mut self) -> Vec<RagdollStart> {
        std::mem::take(&mut self.rag_starts)
    }

    /// npc23: rig of preset `preset` (bone names / parents / offsets) for building the body.
    #[allow(dead_code)]
    pub(crate) fn rig(&self, preset: usize) -> Option<&sr_anim::Rig> {
        self.presets.get(preset).map(|c| &c.ch.rig)
    }

    /// npc23: this frame's ragdoll bone matrices (world, one per rig bone, see `rag_world`).
    /// false = the ped is gone or no longer a ragdoll -> drop the body.
    #[allow(dead_code)]
    pub(crate) fn ragdoll_pose(&mut self, id: u64, world: &[Mat4]) -> bool {
        let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id) else {
            log::info!("npc23 RAGDOLL pose ped {id}: ped gone");
            return false;
        };
        let Some(r) = m.react.rag.as_mut() else {
            log::info!("npc23 RAGDOLL pose ped {id}: not a ragdoll any more (clip {:?} dead {:?})", m.react.clip, m.dead);
            return false;
        };
        if world.len() != r.pose.len() || r.settled {
            log::info!("npc23 RAGDOLL pose ped {id}: refused (bones {} vs {}, settled {})", world.len(), r.pose.len(), r.settled);
            return false;
        }
        let pel = world[r.pelvis.min(world.len() - 1)].w_axis.truncate();
        if !r.posed || (r.t * 2.0).fract() < 0.02 {
            log::info!("npc23 RAGDOLL pose ped {id} t {:.2} pelvis {pel:.2?} feet {:.2?}", r.t, m.walker.pos);
        }
        if !pel.is_finite() {
            return true;
        }
        // The ped root follows the pelvis (culling, audio, radar), the pose is relative to it.
        m.walker.pos.x = pel.x;
        m.walker.pos.z = pel.z;
        m.walker.pos.y = m.walker.pos.y.min(pel.y);
        let model = Mat4::from_rotation_translation(Quat::from_rotation_y(m.walker.yaw), m.walker.pos);
        r.pose = rag_global(model, world);
        r.world.clear();
        r.world.extend_from_slice(world);
        r.posed = true;
        true
    }

    /// npc23: the ragdoll came to rest: alive -> get-up (back/front from the pelvis facing,
    /// cross-faded from the ragdoll pose) then flee / fight back; killed -> stays posed.
    #[allow(dead_code)]
    pub(crate) fn ragdoll_settled(&mut self, id: u64) {
        if let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id) {
            rag_settle(m);
        }
    }

    /// car141b CORPSE141 (#201): settled killed ragdolls (posed corpses) whose pelvis `hit` puts inside a moving car's box start a
    /// ragdoll again from the corpse pose, pushed along the car (0.6 x car speed flat + 1 m/s up, GUESSED). Returns (id, pelvis, car vel).
    pub(crate) fn rerag141(&mut self, hit: impl Fn(Vec3) -> Option<Vec3>) -> Vec<(u64, Vec3, Vec3)> { self.rerag150(|_, p| hit(p).map(|v| (v, Vec3::new(v.x, 0.0, v.z) * 0.6 + Vec3::Y * 1.0))) }

    /// life150 FLOAT150 (#223): as rerag141, `hit`(ped, pelvis) gives (car velocity for the log, start impulse).
    pub(crate) fn rerag150(&mut self, mut hit: impl FnMut(u64, Vec3) -> Option<(Vec3, Vec3)>) -> Vec<(u64, Vec3, Vec3)> {
        let mut out = Vec::new();
        if !self.rag_on { return out; }
        for m in self.crowd.members.iter_mut() {
            let Some(r) = m.react.rag.as_ref() else { continue };
            if !(r.settled && r.killed) || r.world.is_empty() || r.pose.len() != r.world.len() { continue; }
            let pel = r.world[r.pelvis.min(r.world.len() - 1)].w_axis.truncate();
            crate::blood176::body(m.id, pel); // blood176: pool under a resting body (Gore Extra)
            let Some((v, impulse)) = hit(m.id, pel) else { continue };
            let (pose, pelvis, head, lf) = (r.pose.clone(), r.pelvis, r.head, r.local_fwd);
            let model = Mat4::from_rotation_translation(Quat::from_rotation_y(m.walker.yaw), m.walker.pos);
            m.react.start_ragdoll(pose.clone(), pelvis, head, lf, true);
            self.rag_starts.push(RagdollStart { id: m.id, preset: m.preset, model, global: pose, impulse, hit_at: pel, kind: crate::ped_react::PedHitKind::Vehicle, killed: true });
            out.push((m.id, pel, v));
        }
        out
    }

    /// life150 ABORT150 (#223): put a ped's feet on the ground height `y` (its ragdoll was dropped in mid-air).
    pub(crate) fn ground150(&mut self, id: u64, y: f32) {
        if let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id) && y.is_finite() && y < m.walker.pos.y { m.walker.pos.y = y; }
    }

    /// npc23: no body could be built -> the old clip knockdown (alive) / death clip.
    #[allow(dead_code)]
    pub(crate) fn ragdoll_cancel(&mut self, id: u64) {
        if let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id) {
            m.react.cancel_ragdoll();
        }
    }

    /// npc23: STILWATER_NPC23_RAGTEST=1 - stand-in for rag23's physics (tests the hook end to
    /// end): the body tips over rigidly about the feet along the impulse, lies, then settles.
    fn npc23_ragtest(&mut self, dt: f32) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("STILWATER_NPC23_RAGTEST").is_ok_and(|v| v.trim() == "1")) {
            return;
        }
        self.rag_on = true;
        for st in std::mem::take(&mut self.rag_starts) {
            self.rag_test.push((st, 0.0));
        }
        let mut keep = Vec::new();
        for (st, mut t) in std::mem::take(&mut self.rag_test) {
            t += dt.clamp(0.0, 0.1);
            let dir = Vec3::new(st.impulse.x, 0.0, st.impulse.z).normalize_or_zero();
            let axis = if dir == Vec3::ZERO { st.model.x_axis.truncate().normalize_or_zero() } else { Vec3::Y.cross(dir).normalize_or_zero() };
            let a = (t / 0.6).min(1.0);
            let ang = std::f32::consts::FRAC_PI_2 * 0.95 * a * a;
            let feet = st.model.w_axis.truncate();
            let r = Mat4::from_translation(feet) * Mat4::from_axis_angle(axis, ang) * Mat4::from_translation(-feet);
            let world: Vec<Mat4> = rag_world(st.model, &st.global).into_iter().map(|w| r * w).collect();
            if !self.ragdoll_pose(st.id, &world) {
                continue;
            }
            if t > 2.2 {
                self.ragdoll_settled(st.id);
                continue;
            }
            keep.push((st, t));
        }
        self.rag_test = keep;
    }

    /// npc23: start a ragdoll on ped `id` from the pose shown right now.
    fn npc23_rag_begin(&mut self, id: u64, h: &crate::ped_react::PedHit, killed: bool) {
        let presets = &self.presets;
        let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id) else { return };
        let Some(c) = presets.get(m.preset) else { return };
        let rig = &c.ch.rig;
        let n = rig.bones.len();
        if n == 0 {
            return;
        }
        let global: Vec<Mat4> = if m.palette.len() == n {
            palette_to_global(rig, &m.palette)
        } else if m.react.last_pose().len() == n {
            m.react.last_pose().to_vec()
        } else {
            return;
        };
        let find = |k: &str| rig.bones.iter().position(|b| b.name.to_ascii_lowercase().contains(k));
        let pelvis = find("pelvis").unwrap_or(0);
        let head = find("head").unwrap_or(n - 1);
        let model = Mat4::from_rotation_translation(Quat::from_rotation_y(m.walker.yaw), m.walker.pos);
        let world = rag_world(model, &global);
        let fwd = heading(m.walker.yaw);
        let local_fwd = world[pelvis].inverse().transform_vector3(fwd).normalize_or_zero();
        use crate::ped_react::PedHitKind as K;
        let mut dir = Vec3::new(h.dir.x, 0.0, h.dir.z).normalize_or_zero();
        if dir == Vec3::ZERO {
            dir = Vec3::new(m.walker.pos.x - h.from.x, 0.0, m.walker.pos.z - h.from.z).normalize_or_zero();
        }
        let (mag, up) = match h.kind {
            K::Punch => (3.0, 0.15),
            K::Kick => (4.0, 0.2),
            K::Heavy => (5.0, 0.25),
            K::Bullet => (2.0, 0.0),
            K::Vehicle => ((h.damage / 8.0).max(4.0), 0.35),
            K::Explosion => (8.0, 0.6),
        };
        let mut impulse = dir * mag + Vec3::Y * mag * up;
        // play128 MHIT128: punches carry the retail ImpactDir (3D, melee.xtbl) and ImpactForce (h.damage, 35 = old strength;
        // scale force/35 GUESSED, clamp 0.7-2.5 GUESSED). Finishers launch up / slam down like retail data says.
        if matches!(h.kind, K::Punch) && crate::melee::mhit128_on() && h.dir.length_squared() > 0.5 {
            let k = (h.damage / 35.0).clamp(0.7, 2.5);
            let d3 = h.dir.normalize_or(dir);
            impulse = d3 * mag * k + Vec3::Y * mag * up;
            impulse.y = impulse.y.min(3.0); // GUESSED cap: uppercut finishers lift, not launch
        }
        let hit_at = m.walker.pos + Vec3::Y * if matches!(h.kind, K::Vehicle) { 0.8 } else { 1.3 };
        m.react.start_ragdoll(global.clone(), pelvis, head, local_fwd, killed);
        m.walker.speed = 0.0;
        m.walker.route.clear();
        log::info!("npc23 RAGDOLL start ped {id} {:?} killed {killed} impulse {impulse:.2?}", h.kind);
        self.rag_starts.push(RagdollStart { id, preset: m.preset, model, global, impulse, hit_at, kind: h.kind, killed });
    }


    /// melee17: punches by fighting peds that landed this frame (combat -> player health).
    pub(crate) fn take_attacks(&mut self) -> Vec<crate::ped_react::PedAttack> {
        std::mem::take(&mut self.attacks)
    }

    /// melee17: would ped `id` fight back when hit (harness target choice)?
    pub(crate) fn would_fight(&self, id: u64) -> bool {
        self.crowd.members.iter().find(|m| m.id == id).is_some_and(|m| crate::ped_react::fighter(self.presets.get(m.preset).map_or("", |c| c.preset.as_str()), m.id))
    }

    /// melee17: is ped `id` down (knocked over) or fighting the player?
    #[allow(dead_code)]
    pub(crate) fn react_state(&self, id: u64) -> Option<(bool, bool)> {
        self.crowd.members.iter().find(|m| m.id == id).map(|m| (m.react.down > 0.0 || (m.react.rag.is_some() && crate::melee::mhit128_on()) /* play128: a ragdolling ped is down too */ || m.react.clip.is_some_and(|c| matches!(c, crate::ped_react::Clip::FallBack | crate::ped_react::Clip::FallFront | crate::ped_react::Clip::GetupBack | crate::ped_react::Clip::GetupFront)), m.react.fighting()))
    }

    /// play128 MHIT128: is the attacker at `from` behind ped `id` (same test as ped_react::side 'back')?
    pub(crate) fn behind128(&self, id: u64, from: Vec3) -> bool {
        self.crowd.members.iter().find(|m| m.id == id).is_some_and(|m| {
            let to = Vec3::new(from.x - m.walker.pos.x, 0.0, from.z - m.walker.pos.z).normalize_or_zero();
            heading(m.walker.yaw).dot(to) < -0.5
        })
    }

    /// play129 #63 QA: flat facing of ped `id` (melee_live STILWATER_MELEE_SIDE129).
    pub(crate) fn fwd129(&self, id: u64) -> Option<Vec3> {
        self.crowd.members.iter().find(|m| m.id == id).map(|m| heading(m.walker.yaw))
    }

    /// npc17: read-only feet positions of the live (not dead) ambient peds, for traffic17 car avoidance.
    #[allow(dead_code)]
    pub(crate) fn positions(&self) -> Vec<Vec3> {
        self.crowd.members.iter().filter(|m| m.dead.is_none()).map(|m| m.walker.pos).collect()
    }

    /// peds53 QA: positions of live SR1 gang crowd members (lc_/vk_/wr_/ts_ presets) for pedcam close-ups.
    pub(crate) fn gang_positions53(&self) -> Vec<Vec3> {
        self.crowd.members.iter().filter(|m| m.dead.is_none() && self.presets.get(m.preset).is_some_and(|c| { let p = c.preset.to_ascii_lowercase(); gang_tag(&p).is_some() || p.starts_with("ts_") })).map(|m| m.walker.pos).collect()
    }

    /// npc19: traffic cars this frame (position, forward), for car reactions + curb waits.
    pub(crate) fn set_cars(&mut self, cars: Vec<(Vec3, Vec3)>) {
        self.crowd.cars = cars;
    }

    /// npc19 -> vox19: life / reaction event edges since the last call.
    #[allow(dead_code)]
    pub(crate) fn take_events(&mut self) -> Vec<crate::ped_life::PedEvent> {
        std::mem::take(&mut self.crowd.events)
    }

    /// peds35: feet of crowd members the player cannot push aside: homies, peds fighting, peds that
    /// could not give way last frame (pinned). Fed to Player::set_solid35 before the player moves.
    pub(crate) fn solid35(&self) -> Vec<Vec3> {
        self.crowd
            .members
            .iter()
            .filter(|m| m.dead.is_none() && !m.frozen && !self.homies.hidden(m.id))
            .filter(|m| self.homies.has(m.id) || m.react.fighting() || m.life.pin35 > 0.0)
            .map(|m| m.walker.pos)
            .collect()
    }

    /// peds35 QA: feet of the live homies on foot.
    pub(crate) fn homie_feet35(&self) -> Vec<Vec3> {
        self.crowd.members.iter().filter(|m| m.dead.is_none() && self.homies.has(m.id) && !self.homies.hidden(m.id)).map(|m| m.walker.pos).collect()
    }

    /// peds35 QA: feet of every live crowd member (for the overlap metric).
    pub(crate) fn alive_feet35(&self) -> Vec<Vec3> {
        self.crowd.members.iter().filter(|m| m.dead.is_none() && !self.homies.hidden(m.id)).map(|m| m.walker.pos).collect()
    }

    /// hud18: feet of live peds fighting the player (red radar dots).
    pub(crate) fn hostile_positions(&self) -> Vec<Vec3> {
        self.crowd.members.iter().filter(|m| m.dead.is_none() && m.react.fighting()).map(|m| m.walker.pos).collect()
    }

    /// Every ped: id, feet, alive, preset name.
    pub(crate) fn combat_view(&self) -> Vec<PedView> {
        self.crowd
            .members
            .iter()
            .map(|m| PedView {
                id: m.id,
                feet: m.walker.pos,
                alive: m.dead.is_none() && !self.homies.hidden(m.id), // homie30: not while inside the car
                preset: self.presets.get(m.preset).map(|c| c.preset.split('@').next().unwrap_or("").split('#').next().unwrap_or("").to_string()).unwrap_or_default(), // people12: drop @seed / #variant
            })
            .collect()
    }

    /// Living peds within `radius` of `at` run away from it for `seconds`.
    pub(crate) fn scare(&mut self, at: Vec3, radius: f32, seconds: f32) {
        crate::traffic::note_danger(at, radius); // traffic24: traffic cars flee too
        let presets = &self.presets; // gang128
        for m in &mut self.crowd.members {
            if react128_on() && presets.get(m.preset).and_then(|c| gang_tag(&c.preset)).is_some() { continue; } // gang128 REACT128: retail gang rows never flee
            if m.dead.is_none() && !m.frozen && !m.react.fighting() && (m.walker.pos - at).length() <= radius { // npc24: fighters (gangs) do not run from gunfire
                m.walker.flee_from = Some(at);
                m.fear = m.fear.max(seconds);
            }
        }
    }

    /// gang128 REACT128 (#83 USER: 'shooting a gang member does NOT make the gang members next to him react'): the player hit or
    /// killed street gang member `victim` -> every living member of the SAME gang within ALERT128 m of him (and of the player)
    /// attacks the player (provoke = the npc24 fight / gun path). Retail ai_personalities.xtbl 'gang normal' / 'gang tough':
    /// RetaliateWhenAttacked 1, MoraleCheck 1, MeleeReaction Flee 0, VehicleDamageResponse Flee 0 (VERIFIED) -> gang members
    /// never run (scare() skips them). The alert radius is GUESSED (ai_rank_attribs far detection cone 40 m VERIFIED, but a
    /// ped_react fight is dropped beyond 25 m). Returns the number of members alerted. STILWATER_REACT128=0 = old.
    pub(crate) fn alert_gang128(&mut self, victim: u64, player: Vec3) -> usize {
        if !react128_on() { return 0; }
        let presets = &self.presets;
        let gang_of = |m: &Member| presets.get(m.preset).and_then(|c| gang_tag(&c.preset));
        let Some((g, at)) = self.crowd.members.iter().find(|m| m.id == victim).and_then(|m| Some((gang_of(m)?, m.walker.pos))) else { return 0 };
        let mut n = 0;
        for m in self.crowd.members.iter_mut().filter(|m| m.id != victim && m.dead.is_none() && !m.frozen) {
            if gang_of(m) != Some(g) || m.react.fighting() { continue; }
            let dv = m.walker.pos - at;
            let dp = player - m.walker.pos;
            if Vec3::new(dv.x, 0.0, dv.z).length() > ALERT128 || dv.y.abs() > 4.0 || Vec3::new(dp.x, 0.0, dp.z).length() > 24.0 { continue; }
            m.react.provoke(player);
            m.walker.flee_from = None;
            m.fear = 0.0;
            n += 1;
            log::info!("react128: gang {g} ped {} ({:.1} m from ped {victim}) sees him hit -> attacks the player", m.id, Vec3::new(dv.x, 0.0, dv.z).length());
        }
        log::info!("react128: ped {victim} (gang {g}) hit by the player at {at:.1} -> {n} gang members attack");
        n
    }

    /// gang128 #67 QA only: every 1 s, each living ped not in a ragdoll whose feet stand on something that is NOT the static
    /// city (a car body / traffic box / soft prop: the all-collider ray finds a floor >= 0.3 m above the static floor at the feet)
    /// or that floats >= 0.5 m above the static floor is logged ('ped67: ON CAR').
    fn ped67_check(&mut self, phys: &PhysicsWorld, dt: f32) {
        thread_local! { static T: std::cell::Cell<(f32, u32, u32)> = const { std::cell::Cell::new((0.0, 0, 0)) }; }
        let (mut t, mut checks, mut bad) = T.with(|c| c.get());
        t += dt;
        if t >= 1.0 {
            t = 0.0;
            for m in self.crowd.members.iter().filter(|m| m.dead.is_none() && m.react.rag.is_none()) {
                let o = m.walker.pos + Vec3::Y * 0.5;
                let all = phys.raycast(o, Vec3::NEG_Y, 3.0).map(|h| h.point.y);
                let st = phys.raycast_static(o, Vec3::NEG_Y, 3.0).map(|h| h.point.y);
                checks += 1;
                let on_thing = matches!((all, st), (Some(a), Some(s)) if a > s + 0.3 && (a - m.walker.pos.y).abs() < 0.35);
                let floating = st.is_none_or(|s| m.walker.pos.y > s + 0.5);
                if on_thing || floating {
                    bad += 1;
                    let pre = self.presets.get(m.preset).map_or("", |c| c.preset.as_str());
                    log::info!("ped67: ON CAR/OBJECT ped {} ({pre}) feet {:.2} at ({:.1},{:.1}) all-ray floor {all:?} static floor {st:?} on_thing {on_thing} floating {floating} flee {} fight {}", m.id, m.walker.pos.y, m.walker.pos.x, m.walker.pos.z, m.walker.flee_from.is_some(), m.react.fighting());
                }
            }
            if checks > 0 && checks % 200 < self.crowd.members.len() as u32 { log::info!("ped67: {checks} ped checks, {bad} on a car/object or floating"); }
        }
        T.with(|c| c.set((t, checks, bad)));
    }

    /// gang128 QA only: living gang members within `r` m of `at`: (id, gang, flat distance to `at`, fighting, fleeing, pos).
    pub(crate) fn gang_states128(&self, at: Vec3, r: f32) -> Vec<(u64, u8, f32, bool, bool, Vec3)> {
        self.crowd.members.iter().filter(|m| m.dead.is_none()).filter_map(|m| {
            let g = self.presets.get(m.preset).and_then(|c| gang_tag(&c.preset))?;
            let d = Vec3::new(m.walker.pos.x - at.x, 0.0, m.walker.pos.z - at.z).length();
            (d <= r).then_some((m.id, g, d, m.react.fighting(), m.walker.flee_from.is_some(), m.walker.pos))
        }).collect()
    }

    /// pedai53: U4 - each member flees at the root speed of the run clip it shows (SR2 body: SR2
    /// run clip; SR1: its preset's Run clip), clamped 1.2..5.5 m/s, so the run cycle plays at ~1x
    /// (was FLEE_SPEED 3.6 for all). STILWATER_PEDANIM53_SCARE=<s> scares all peds within 40 m of
    /// the crowd focus at <s> s (QA). Logs 'pedanim53 RATE' every 3 s while peds run.
    fn pedanim53(&mut self, dt: f32) {
        thread_local! { static T: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((0.0, 0.0)) }; }
        let on = crate::sr2_peds::pedanim53_on();
        for m in self.crowd.members.iter_mut() {
            m.walker.run53 = if !on { 0.0 } else {
                self.sr2.run_speed53(m.id)
                    .or_else(|| self.presets.get(m.preset).and_then(|c| c.clips.get(&Locomotion::Run)).map(|c| c.1))
                    .map_or(0.0, |v| v.clamp(1.2, 5.5))
            };
        }
        let (t0, lt0) = T.with(|c| c.get());
        let (t, mut lt) = (t0 + dt, lt0 + dt);
        if let Some(at) = std::env::var("STILWATER_PEDANIM53_SCARE").ok().and_then(|v| v.trim().parse::<f32>().ok())
            && t0 < at && t >= at
            && let Some(c) = self.crowd.members.iter().map(|m| m.walker.pos).reduce(|a, b| a + b).map(|s| s / self.crowd.members.len() as f32)
        {
            log::info!("pedanim53: QA scare at {c:.1}");
            self.scare(c, 40.0, 10.0);
        }
        // pedai53: STILWATER_GUNFIRE53_QA=<s>:<explosion name> = that blast's hearing scare at the crowd centre at <s> s (QA)
        if let Some((a, n)) = std::env::var("STILWATER_GUNFIRE53_QA").ok().and_then(|v| { let (a, n) = v.split_once(':')?; Some((a.trim().parse::<f32>().ok()?, n.to_string())) })
            && t0 < a && t >= a
            && let Some(c) = self.crowd.members.iter().map(|m| m.walker.pos).reduce(|a, b| a + b).map(|s| s / self.crowd.members.len() as f32)
        {
            let r = if crate::ped_react::gunfire53_on() { crate::ped_react::blast_hearing(&n).unwrap_or(40.0) } else { 40.0 };
            let before = self.crowd.members.iter().filter(|m| m.walker.flee_from.is_some()).count();
            if r > 0.0 { self.scare(c, r, 10.0); }
            let after = self.crowd.members.iter().filter(|m| m.walker.flee_from.is_some()).count();
            let far = self.crowd.members.iter().map(|m| (m.walker.pos - c).length()).fold(0.0f32, f32::max);
            log::info!("gunfire53 QA: blast '{n}' hearing {r:.0} m at {c:.1}: fleeing {before} -> {after} of {} (farthest ped {far:.0} m)", self.crowd.members.len());
        }
        if lt >= 3.0 {
            lt = 0.0;
            let (mut n, mut sp, mut r1, mut n1, mut r2, mut n2) = (0, 0.0, 0.0, 0, 0.0, 0);
            for m in self.crowd.members.iter().filter(|m| m.walker.flee_from.is_some() && m.walker.speed > 0.5 && m.dead.is_none()) {
                n += 1;
                sp += m.walker.speed;
                if let Some(r) = self.sr2.rate53(m.id) { r2 += r; n2 += 1; }
                else if let Some(c) = self.presets.get(m.preset).and_then(|c| c.clips.get(&Locomotion::Run)) { r1 += (m.walker.speed / c.1.max(0.1)).clamp(0.5, 2.0); n1 += 1; }
            }
            // pedai53: SR1 walkers (not on SR2 clips): speed / root speed of the walk clip they show
            let w1: Vec<f32> = self.crowd.members.iter().filter(|m| m.walker.flee_from.is_none() && m.dead.is_none() && m.anim.state() == Locomotion::Walk && self.sr2.rate53(m.id).is_none()).filter_map(|m| {
                let c = self.presets.get(m.preset)?;
                let cs = if m.anim.variant > 0 { c.walk_variants.get(m.anim.variant as usize - 1).map(|v| v.1) } else { c.clips.get(&Locomotion::Walk).map(|v| v.1) }?;
                Some(m.walker.speed / cs.max(0.1))
            }).collect();
            if !w1.is_empty() {
                let b = |lo: f32, hi: f32| w1.iter().filter(|r| **r >= lo && **r < hi).count();
                log::info!("pedanim53 WALK SR1: {} walking, rate <0.5 {} | 0.5-0.8 {} | 0.8-1.25 {} | >1.25 {}", w1.len(), b(0.0, 0.5), b(0.5, 0.8), b(0.8, 1.25), b(1.25, 99.0));
            }
            let w: Vec<f32> = self.crowd.members.iter().filter(|m| m.walker.flee_from.is_none() && m.dead.is_none()).filter_map(|m| self.sr2.rate53(m.id)).collect();
            if !w.is_empty() {
                let b = |lo: f32, hi: f32| w.iter().filter(|r| **r >= lo && **r < hi).count();
                log::info!("pedanim53 WALK SR2 buckets: rate <0.5 {} | 0.5-0.8 {} | 0.8-1.25 {} | >1.25 {}", b(0.0, 0.5), b(0.5, 0.8), b(0.8, 1.25), b(1.25, 99.0));
            }
            if !w.is_empty() {
                let mean = w.iter().sum::<f32>() / w.len() as f32;
                let off = w.iter().filter(|r| !(0.8..=1.25).contains(*r)).count();
                log::info!("pedanim53 WALK SR2: on {on} {} walking, mean rate {mean:.2}, outside 0.8-1.25: {off}", w.len());
            }
            if n > 0 {
                log::info!("pedanim53 RATE: on {on} fleeing {n} mean speed {:.2} m/s | SR1 {n1} mean run-clip rate {:.2} | SR2 {n2} mean run-clip rate {:.2} (1.0 = feet match at natural cadence)", sp / n as f32, r1 / n1.max(1) as f32, r2 / n2.max(1) as f32);
            }
        }
        T.with(|c| c.set((t, lt)));
    }

    /// pedai53: U3 - peds within `radius` of `at` that SEE it (ped_react::sees) react by the retail
    /// civilian personality row (ped_react::witness_roll): flee from `from`, watch (horrified clip),
    /// cheer (surprised clip) or nothing; `skip` (the hit ped) has its own reaction; fighters and gang
    /// members (retail gang row: Cheer 1.0) never flee. `salt` varies the roll per event.
    /// Returns (seen, fled).
    pub(crate) fn scare_witnesses(&mut self, at: Vec3, from: Vec3, radius: f32, seconds: f32, skip: &[u64], salt: u64) -> (usize, usize) {
        let (mut seen, mut fled) = (0, 0);
        for m in &mut self.crowd.members {
            if m.dead.is_some() || m.frozen || m.react.fighting() || skip.contains(&m.id) { continue; }
            if !crate::ped_react::sees(m.walker.pos, heading(m.walker.yaw), at, radius) { continue; }
            seen += 1;
            if m.walker.flee_from.is_some() { fled += 1; continue; }
            let pname = self.presets.get(m.preset).map_or("", |c| c.preset.as_str());
            let gang = gang_tag(pname).is_some();
            use crate::ped_react::Witness;
            match if gang { Witness::Cheer } else { crate::ped_react::witness_roll(m.id, salt, pname) } {
                Witness::Flee => { m.walker.flee_from = Some(from); m.fear = m.fear.max(seconds); fled += 1; }
                Witness::Watch => { if m.life.react_cool <= 0.0 { m.life.want_react = 3; } }
                Witness::Cheer => { if m.life.react_cool <= 0.0 { m.life.want_react = 2; } }
                Witness::Nothing => {}
            }
        }
        (seen, fled)
    }

    pub(crate) fn scare_one(&mut self, id: u64, from: Vec3, seconds: f32) {
        if let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id && m.dead.is_none() && !m.frozen) {
            m.walker.flee_from = Some(from);
            m.fear = m.fear.max(seconds);
        }
    }

    /// Kill a ped: it turns to face `from` (falls away from the shooter),
    /// plays the death clip and lies there for `DEAD_SECONDS`.
    pub(crate) fn kill(&mut self, id: u64, from: Vec3) {
        if let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id && m.dead.is_none()) {
            m.dead = Some(0.0);
            m.walker.speed = 0.0;
            m.walker.flee_from = None;
            let to = from - m.walker.pos;
            if to.x.abs() + to.z.abs() > 1e-3 {
                m.walker.yaw = yaw_of(Vec3::new(to.x, 0.0, to.z));
            }
        }
    }

    /// sr2grab36: a ped's yaw (grab blend start).
    pub(crate) fn yaw36(&self, id: u64) -> Option<f32> { self.crowd.members.iter().find(|m| m.id == id).map(|m| m.walker.yaw) } // sr2grab36

    /// Hold a ped in place (screenshot demo).
    pub(crate) fn freeze(&mut self, id: u64, on: bool) {
        if let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id) {
            m.frozen = on;
            m.walker.speed = 0.0;
        }
    }

    /// traffic23: uploaded preset bodies (drivers in traffic cars reuse them).
    pub(crate) fn driver_presets(&self) -> &[GpuChar] { &self.presets }

    /// Everything to draw this frame.
    pub fn instances(&self) -> Vec<EntityInstance<'_>> {
        let mut out = Vec::new();
        for m in &self.crowd.members {
            let Some(c) = self.presets.get(m.preset) else { continue };
            if m.palette.is_empty() || self.homies.hidden(m.id) { // homie30: homies inside the player's car
                continue;
            }
            let t = Mat4::from_rotation_translation(Quat::from_rotation_y(m.walker.yaw), m.walker.pos);
            let a121 = cfade121_alpha(m.life.cfade121); // play121b CFADE121: camera clip fade
            if a121 < 0.01 { continue; } // play121b: fully faded
            if self.sr2.push(m, t, sr_render::fade_paint(a121 * if m.fade38 > 0.0 { m.fade38 / FADE38 } else { 1.0 }), &mut out) { continue; } // sr2peds41: SR2 body instead of the SR1 preset // play121b a121
            for model in &c.models {
                out.push(EntityInstance { model, transform: t, palette: Some(&m.palette), paint: sr_render::fade_paint(a121 * if m.fade38 > 0.0 { m.fade38 / FADE38 } else { 1.0 }) }); // peds38: fade-out // play121b a121
            }
        }
        out
    }
}

/// npc23 -> rag23: a ped that just entered the ragdoll.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(crate) struct RagdollStart {
    pub id: u64,
    /// Preset index (`Peds::rig`).
    pub preset: usize,
    /// Ped root -> world at the hit.
    pub model: Mat4,
    /// Rig-space bone pose shown at the hit (same space as `Anim::sample`); world = `rag_world`.
    pub global: Vec<Mat4>,
    /// World velocity change for the body (m/s): punch ~3, kick 4, heavy 5, car = car speed, + a little up.
    pub impulse: Vec3,
    /// World point the hit lands (chest; hips for cars).
    pub hit_at: Vec3,
    pub kind: crate::ped_react::PedHitKind,
    pub killed: bool,
}

/// npc23: rig-space pose -> world bone matrices (meshes are X-mirrored vs rigs).
pub(crate) fn rag_world(model: Mat4, global: &[Mat4]) -> Vec<Mat4> {
    let s = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let ms = model * s;
    global.iter().map(|g| ms * *g).collect()
}

/// npc23: world bone matrices -> rig-space pose relative to `model` (inverse of `rag_world`).
pub(crate) fn rag_global(model: Mat4, world: &[Mat4]) -> Vec<Mat4> {
    let s = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let inv = s * model.inverse();
    world.iter().map(|w| inv * *w).collect()
}

/// npc23: skinning palette -> rig-space pose (inverse of `mesh_skinning_matrices`).
fn palette_to_global(rig: &sr_anim::Rig, palette: &[Mat4]) -> Vec<Mat4> {
    let s = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    palette.iter().zip(rig.inverse_bind()).map(|(p, ib)| s * *p * s * ib.inverse()).collect()
}

/// npc23: settle a ragdolled ped (see `Peds::ragdoll_settled`).
fn rag_settle(m: &mut Member) {
    let Some(r) = m.react.rag.as_mut() else { return };
    if r.killed {
        r.settled = true;
        return;
    }
    if r.world.is_empty() {
        m.react.cancel_ragdoll();
        return;
    }
    let n = r.world.len();
    let pel = r.world[r.pelvis.min(n - 1)];
    let p = pel.w_axis.truncate();
    let head = r.world[r.head.min(n - 1)].w_axis.truncate();
    let face_up = pel.transform_vector3(r.local_fwd).y >= 0.0;
    let along = Vec3::new(head.x - p.x, 0.0, head.z - p.z);
    let along = if along.length_squared() > 1e-4 { along.normalize() } else { heading(m.walker.yaw) };
    // Fell on the back = head behind the feet: the get-up ends facing away from the head.
    let fwd = if face_up { -along } else { along };
    m.walker.yaw = yaw_of(fwd);
    m.walker.pos = Vec3::new(p.x, m.walker.pos.y, p.z);
    m.walker.speed = 0.0;
    m.walker.route.clear();
    let model = Mat4::from_rotation_translation(Quat::from_rotation_y(m.walker.yaw), m.walker.pos);
    let pose = rag_global(model, &r.world);
    log::info!("npc23 RAGDOLL settled ped {} face_up {face_up} t {:.1}s -> get-up", m.id, r.t);
    m.react.ragdoll_getup(pose, face_up);
}

/// combat: what combat.rs sees of a ped.
#[derive(Clone, Debug)]
pub(crate) struct PedView {
    pub id: u64,
    pub feet: Vec3,
    pub alive: bool,
    pub preset: String,
}

/// Background thread: choose presets for `chunk`, assemble them one by one.
/// gang175 GANGSPOT175: player's flat speed from his position (for the hit chance).
fn m_speed175(p: Vec3, dt: f32) -> f32 {
    thread_local! { static S: std::cell::Cell<(Vec3, f32)> = const { std::cell::Cell::new((Vec3::ZERO, 0.0)) }; }
    let (l, v) = S.with(|c| c.get());
    let now = if dt > 1e-4 { ((p - l).with_y(0.0).length() / dt).min(12.0) } else { v };
    let v = v + (now - v) * (dt * 6.0).min(1.0);
    S.with(|c| c.set((p, v)));
    v
}
/// gang176: what a street corner man does (gang175 Spot175.item).
fn act176(item: u8) -> crate::ped_life::Act {
    use crate::ped_life::Act;
    let item = match crate::gang175::item_qa176() { 0 => item, q => q }; // QA: every corner man holds it
    match item { 1 if crate::gang175::gangitem176_on() => Act::Forty, 2 if crate::gang175::gangitem176_on() => Act::Blunt, _ => Act::Talk }
}
#[derive(Default)]
struct S175 { live: Vec<(usize, u64)>, used: Vec<usize>, t: f32, base: usize, last_target: usize, asked: [bool; 4] }
/// gang175 GANGSPOT175: loader thread for one gang's street models (Msg::Char only, the district plan stays).
fn load_gang175(dir: PathBuf, models: &'static [&'static str], mut send: impl FnMut(Msg) -> bool) {
    let Ok(packs) = sr_formats::vpp::PackSet::open_dir(&dir) else { return };
    let assets = sr_character::Assets::from_packset(std::sync::Arc::new(packs));
    for (k, p) in models.iter().enumerate() {
        let name = format!("{p}@{}", 7919 * (k as u32 + 1) | 1);
        match load_char(&assets, &name) {
            Ok(mut c) => {
                crate::ped_react::note_personality(&assets.tables, &name);
                c.prebuild_textures();
                if !send(Msg::Char(Box::new(c))) { return; }
            }
            Err(e) => log::warn!("gangspot175: {name}: {e}"),
        }
    }
}

fn load_presets(dir: PathBuf, chunk: Option<String>, hour: f32, skip: Option<String>, mut send: impl FnMut(Msg) -> bool) {
    let t = std::time::Instant::now();
    let packs = match sr_formats::vpp::PackSet::open_dir(&dir) {
        Ok(p) => std::sync::Arc::new(p),
        Err(e) => {
            log::error!("peds: cannot open {}: {e}", dir.display());
            return;
        }
    };
    let assets = sr_character::Assets::from_packset(packs);
    let seed = chunk.as_deref().map_or(7, |c| c.bytes().fold(1469598103934665603u64, |h, b| (h ^ b as u64).wrapping_mul(1099511628211)));
    if crate::gang175::gangspot175_on() { crate::gang175::note_spots175(&assets); } // gang175
    crate::gang178::note_groups178(&assets.tables); // gang178
    let sel = select(&assets.tables, chunk.as_deref(), hour, seed);
    log::info!("peds: chunk {:?}", chunk);
    if skip.is_some() && sel.category == skip { log::info!("crowd24 replan: chunk {chunk:?} same category {skip:?}, keeping the crowd"); return; } // crowd24
    // people12: every preset twice: its most likely look + one seeded random look (variant, VID and
    // material groups, random tints), so a crowd no longer repeats one look per preset.
    // STILWATER_PED_VARIANTS=1 keeps one look per preset.
    let extra: usize = std::env::var("STILWATER_PED_VARIANTS").ok().and_then(|v| v.parse::<usize>().ok()).map_or(1, |v| v.saturating_sub(1));
    // people12 (s12-npc_variation): each copy takes a weighted retail variant from
    // spawn_info_char_variant_categories.xtbl (model#variant, e.g. skin/ethnic looks) when listed.
    let mut vrng = Rng::new(seed ^ 0x9E37_79B9_7F4A_7C15);
    let mut wanted = Vec::new();
    for p in &sel.presets {
        for k in 0..=extra {
            let base = if p.contains('#') { p.clone() } else { choose_spawn_variant(&assets.tables, p, &mut vrng).unwrap_or_else(|| p.clone()) };
            if k == 0 {
                wanted.push(base);
            } else {
                let s = (seed as u32 ^ p.bytes().fold(2_166_136_261u32, |h, b| (h ^ b as u32).wrapping_mul(16_777_619))).wrapping_add(0x9E37_79B9u32.wrapping_mul(k as u32)) | 1;
                wanted.push(format!("{base}@{s}"));
            }
        }
    }
    if !send(Msg::Plan(sel)) {
        return;
    }
    let mut loaded = 0;
    let mut i = 0;
    let mut life_done: Vec<String> = Vec::new(); // npc19
    while i < wanted.len() {
        let preset = wanted[i].clone();
        i += 1;
        match load_char(&assets, &preset) {
            // coord123 BODY123 (#117 USER s123 'invisible AK gang members'): character.xtbl VK_X_M_AK47 assembles to ONLY the AK-47
            // mesh (vk_x_m_ak47.cmesh 984 verts, 0.04 x 0.31 x 0.98 m at hip height) - in the crowd it was a floating rifle that walked
            // and shot. A crowd preset whose body is shorter than 1 m is not a person: not spawned. STILWATER_BODY123=0 = old.
            Ok(c) if body123_on() && body_height123(&c) < 1.0 => {
                log::warn!("body123: crowd preset {preset} is not a body ({:.2} m tall, parts {:?}) -> not spawned", body_height123(&c), c.ch.parts.iter().map(|p| p.mesh.as_str()).collect::<Vec<_>>());
            }
            Ok(c) => {
                loaded += 1;
                crate::ped_react::note_personality(&assets.tables, &preset); // pedai53
                // npc19: the anim set's retail life clips, once per set.
                let set = c.ch.anim_set.trim().to_ascii_lowercase();
                if !life_done.contains(&set) {
                    life_done.push(set.clone());
                    let clips = crate::ped_life::load(&assets, &set);
                    if !send(Msg::Life(set, std::sync::Arc::new(clips))) {
                        return;
                    }
                }
                let mut c = c;
                c.prebuild_textures(); // perf23: mips on this loader thread, not in Peds::receive
                if !send(Msg::Char(Box::new(c))) {
                    return;
                }
            }
            Err(e) => {
                log::warn!("peds: {preset}: {e}");
                // Keep at least a few presets.
                if i == wanted.len() && loaded < 3 {
                    for f in FALLBACK_PRESETS {
                        if !wanted.iter().any(|w| w.eq_ignore_ascii_case(f)) {
                            wanted.push(f.to_string());
                            break;
                        }
                    }
                }
            }
        }
    }
    log::info!("peds: {loaded} presets loaded in {:.1}s", t.elapsed().as_secs_f32());
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    /// Flat ground at y = 0 inside a square, walls (vertical planes) at its
    /// edges, optional box obstacles; outside the square there is no ground.
    struct Yard {
        half: f32,
        boxes: Vec<(Vec3, Vec3)>,
    }

    impl Yard {
        fn slab(origin: Vec3, dir: Vec3, max: f32, lo: Vec3, hi: Vec3) -> Option<Hit> {
            // Ray vs AABB (slab method) with the entry normal.
            let mut t0 = 0.0f32;
            let mut t1 = max;
            let mut n = Vec3::ZERO;
            for a in 0..3 {
                let (o, d, l, h) = (origin[a], dir[a], lo[a], hi[a]);
                if d.abs() < 1e-8 {
                    if o < l || o > h {
                        return None;
                    }
                    continue;
                }
                let (mut ta, mut tb) = ((l - o) / d, (h - o) / d);
                let mut na = Vec3::ZERO;
                na[a] = -d.signum();
                if ta > tb {
                    std::mem::swap(&mut ta, &mut tb);
                }
                if ta > t0 {
                    t0 = ta;
                    n = na;
                }
                t1 = t1.min(tb);
                if t0 > t1 {
                    return None;
                }
            }
            if n == Vec3::ZERO {
                return None; // starts inside
            }
            Some(Hit { distance: t0, point: origin + dir * t0, normal: n })
        }
    }

    impl RayWorld for Yard {
        fn ray(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<Hit> {
            let d = dir.normalize_or_zero();
            let mut best: Option<Hit> = None;
            let mut take = |h: Option<Hit>| {
                if let Some(h) = h
                    && best.is_none_or(|b| h.distance < b.distance)
                {
                    best = Some(h);
                }
            };
            let s = self.half;
            take(Self::slab(origin, d, max, Vec3::new(-s, -1.0, -s), Vec3::new(s, 0.0, s)));
            for (lo, hi) in [
                (Vec3::new(-s - 1.0, -1.0, -s - 1.0), Vec3::new(-s, 5.0, s + 1.0)),
                (Vec3::new(s, -1.0, -s - 1.0), Vec3::new(s + 1.0, 5.0, s + 1.0)),
                (Vec3::new(-s, -1.0, -s - 1.0), Vec3::new(s, 5.0, -s)),
                (Vec3::new(-s, -1.0, s), Vec3::new(s, 5.0, s + 1.0)),
            ] {
                take(Self::slab(origin, d, max, lo, hi));
            }
            for (lo, hi) in &self.boxes {
                take(Self::slab(origin, d, max, *lo, *hi));
            }
            best
        }
    }

    /// peds38: retail sub_824517A0(ped, 1000, 1): a far ped in view fades out over 1 s, an unseen one goes at once.
    /// world122 PEDGND122: a standing ped left 1.4 m above the floor (car roof it got up on drove off) drops to the floor.
    #[test]
    fn world122_hanging_ped_drops() {
        let y = Yard { half: 20.0, boxes: vec![] };
        let mut w = Walker::new(Vec3::new(0.0, 1.4, 0.0), 0.0, 1.3, 7);
        w.settle(&y);
        assert!(w.pos.y.abs() < 0.05, "ped still hangs at {}", w.pos.y);
    }

    #[test]
    fn far_visible_ped_fades_out_for_one_second() {
        let y = Yard { half: 120.0, boxes: vec![] };
        let mut c = Crowd::new(16, 5);
        let focus = Focus { center: Vec3::ZERO, player: Some(Vec3::ZERO), view: Some((Vec3::new(0.0, 2.0, 0.0), Vec3::Z)) };
        c.tick(&y, focus, &[1.3], 1.0 / 60.0);
        assert!(c.members.len() >= 2);
        let (a, b) = (c.members[0].id, c.members[1].id);
        c.members[0].walker.pos = Vec3::new(0.0, 0.0, 95.0); // ahead, in view
        c.members[1].walker.pos = Vec3::new(0.0, 0.0, -95.0); // behind the camera
        c.tick(&y, focus, &[1.3], 1.0 / 60.0);
        let has = |c: &Crowd, id: u64| c.members.iter().any(|m| m.id == id);
        assert!(has(&c, a), "visible far ped removed at once");
        assert!(!has(&c, b), "unseen far ped kept");
        assert!(c.members.iter().find(|m| m.id == a).is_some_and(|m| m.fade38 > 0.9));
        for _ in 0..50 { c.tick(&y, focus, &[1.3], 1.0 / 60.0); }
        assert!(has(&c, a), "gone before 1 s");
        for _ in 0..20 { c.tick(&y, focus, &[1.3], 1.0 / 60.0); }
        assert!(!has(&c, a), "still there after 1.2 s");
        assert_eq!(sr_render::fade_paint(1.0), [1.0; 3]);
        assert!(sr_render::fade_paint(0.5)[0] < -0.5);
    }

    /// peds38: qa37 r2_08 - a ped pushed into a 1.2 m wall must not be lifted onto its top (world32 unsink).
    #[test]
    fn ped_in_a_wall_steps_out_not_onto_its_top() {
        let y = Yard { half: 15.0, boxes: vec![(Vec3::new(3.0, 0.0, -10.0), Vec3::new(3.4, 1.2, 10.0))] };
        assert!(wall_top38(&y, Vec3::new(3.2, 1.2, 0.0), 1.2), "wall top is narrow");
        assert!(!wall_top38(&y, Vec3::new(0.0, 0.0, 0.0), 0.0), "open ground is not");
        assert!(!wall_top38(&y, Vec3::new(2.7, 0.0, 0.0), 0.0), "ground beside the wall is not");
        let mut w = Walker::new(Vec3::new(3.15, 0.0, 0.0), 0.0, 1.3, 7);
        // the world32 unsink (feet under a 'floor' 1.2 m up) must step out beside the wall, not climb onto it
        assert!(w.unsink(&y), "not moved");
        assert!(w.pos.y < 0.1, "lifted onto the wall top: {:?}", w.pos);
        assert!(w.pos.x < 3.0 || w.pos.x > 3.4, "still inside the wall: {:?}", w.pos);
    }

    fn yard() -> Yard {
        Yard { half: 15.0, boxes: vec![(Vec3::new(-2.0, 0.0, 4.0), Vec3::new(2.0, 3.0, 6.0))] }
    }

    fn inside(y: &Yard, p: Vec3) -> bool {
        p.x.abs() < y.half && p.z.abs() < y.half && !y.boxes.iter().any(|(lo, hi)| p.x > lo.x && p.x < hi.x && p.z > lo.z && p.z < hi.z)
    }

    #[test]
    fn wrap_and_heading() {
        assert!((wrap(3.0 * std::f32::consts::PI) - std::f32::consts::PI).abs() < 1e-4);
        assert!(wrap(-0.1) < 0.0);
        let d = heading(0.0);
        assert!((d - Vec3::Z).length() < 1e-6);
        assert!((yaw_of(heading(1.2)) - 1.2).abs() < 1e-5);
        // Model transform agrees with the heading.
        let m = Quat::from_rotation_y(0.7) * Vec3::Z;
        assert!((m - heading(0.7)).length() < 1e-5);
    }

    #[test]
    fn blocked_sees_walls_and_drops() {
        let y = yard();
        // Facing the box 1 m away.
        assert!(blocked(&y, Vec3::new(0.0, 0.0, 3.0), 0.0));
        // Open ground.
        assert!(!blocked(&y, Vec3::new(0.0, 0.0, -3.0), std::f32::consts::PI));
        // Edge wall.
        assert!(blocked(&y, Vec3::new(14.0, 0.0, 0.0), std::f32::consts::FRAC_PI_2));
        // A drop: no ground beyond the edge (no walls).
        let open = Yard { half: 15.0, boxes: vec![] };
        struct NoWalls(Yard);
        impl RayWorld for NoWalls {
            fn ray(&self, o: Vec3, d: Vec3, m: f32) -> Option<Hit> {
                let s = self.0.half;
                Yard::slab(o, d.normalize_or_zero(), m, Vec3::new(-s, -1.0, -s), Vec3::new(s, 0.0, s))
            }
        }
        let nw = NoWalls(open);
        assert!(blocked(&nw, Vec3::new(14.2, 0.0, 0.0), std::f32::consts::FRAC_PI_2));
        assert!(!blocked(&nw, Vec3::new(10.0, 0.0, 0.0), std::f32::consts::FRAC_PI_2));
    }

    #[test]
    fn walker_wanders_without_leaving_the_yard() {
        let y = yard();
        for seed in 0..8u64 {
            let mut w = Walker::new(Vec3::new(0.0, 0.0, 0.0), seed as f32, 1.3, seed + 1);
            let mut travelled = 0.0;
            let mut turn_max: f32 = 0.0;
            for _ in 0..3600 {
                let (p, yaw) = (w.pos, w.yaw);
                w.step(&y, Around::default(), 1.0 / 60.0);
                travelled += (w.pos - p).length();
                turn_max = turn_max.max(wrap(w.yaw - yaw).abs());
                assert!(inside(&y, w.pos), "seed {seed}: left the walkable area at {:?}", w.pos);
                assert!(w.pos.y.abs() < 1e-3);
                assert!(w.speed <= 1.3 + 1e-3);
            }
            assert!(travelled > 20.0, "seed {seed}: only {travelled} m in 60 s");
            assert!(turn_max <= TURN_RATE * 1.4 / 60.0 + 1e-4, "turns are smooth"); // peds38: npc19 eased turn caps at 1.4x TURN_RATE (line ~688)
        }
    }

    #[test]
    fn walker_steps_aside_for_the_player() {
        let y = Yard { half: 30.0, boxes: vec![] };
        let mut w = Walker::new(Vec3::ZERO, 0.0, 1.3, 3);
        w.wander = 100.0;
        // Player standing right in the path.
        let player = Vec3::new(0.1, 0.0, 2.0);
        let mut closest = f32::MAX;
        for _ in 0..600 {
            w.step(&y, Around { player: Some(player), others: &[], nav: None, ..Default::default() }, 1.0 / 60.0);
            closest = closest.min((w.pos - player).length());

        }
        assert!(closest > 1.0, "walked into the player ({closest} m)");
        // An idle ped right next to the player walks off.
        let mut w = Walker::new(Vec3::new(0.5, 0.0, 0.0), 0.0, 1.3, 4);
        w.idle = 10.0;
        for _ in 0..180 {
            w.step(&y, Around { player: Some(Vec3::ZERO), others: &[], nav: None, ..Default::default() }, 1.0 / 60.0);
        }
        assert!(w.pos.length() > 1.5, "idle ped did not step aside: {:?}", w.pos);
    }

    #[test]
    fn walkers_keep_apart() {
        let y = Yard { half: 30.0, boxes: vec![] };
        let mut a = Walker::new(Vec3::new(0.0, 0.0, -3.0), 0.0, 1.3, 1);
        let mut b = Walker::new(Vec3::new(0.05, 0.0, 3.0), std::f32::consts::PI, 1.3, 2);
        a.wander = 100.0;
        b.wander = 100.0;
        let mut closest = f32::MAX;
        for _ in 0..400 {
            let (pa, pb) = (a.pos, b.pos);
            a.step(&y, Around { player: None, others: &[pb], nav: None, ..Default::default() }, 1.0 / 60.0);
            b.step(&y, Around { player: None, others: &[pa], nav: None, ..Default::default() }, 1.0 / 60.0);
            closest = closest.min((a.pos - b.pos).length());
        }
        assert!(closest > 0.5, "peds walked through each other ({closest} m)");
    }

    #[test]
    fn crowd_fills_tops_up_out_of_view_and_despawns() {
        let y = Yard { half: 100.0, boxes: vec![] };
        let mut c = Crowd::new(16, 9);
        let cam = Vec3::new(0.0, 2.0, 0.0);
        let fwd = Vec3::Z;
        let focus = Focus { center: Vec3::ZERO, player: Some(Vec3::ZERO), view: Some((cam, fwd)) };
        c.tick(&y, focus, &[1.2, 1.4], 1.0 / 60.0);
        let n = c.target; // people14: Crowd::new clamps to MIN_PEDS..MAX_PEDS
        assert_eq!(c.members.len(), n, "first fill");
        assert!(c.members.iter().all(|m| m.walker.pos.length() <= FIRST_MAX + 0.5));
        // Move the focus 70 m away: the far half despawns, top-ups appear out of view.
        let centre = Vec3::new(70.0, 0.0, 0.0);
        let focus = Focus { center: centre, player: Some(centre), view: Some((centre + Vec3::Y * 2.0, fwd)) };
        let before: Vec<Vec3> = c.members.iter().map(|m| m.walker.pos).collect();
        for _ in 0..600 {
            c.tick(&y, focus, &[1.2, 1.4], 1.0 / 60.0);
        }
        assert_eq!(c.members.len(), n);
        let mut fresh = 0;
        for m in &c.members {
            let d = m.walker.pos - centre;
            assert!(Vec3::new(d.x, 0.0, d.z).length() <= DESPAWN);
            if !before.iter().any(|b| (*b - m.walker.pos).length() < 15.0) {
                fresh += 1;
            }
        }
        assert!(fresh > 0);
        assert!(c.members.iter().all(|m| m.preset < 2));
    }

    /// combat: scared peds run away; dead ones lie still and go after DEAD_SECONDS.
    #[test]
    fn crowd_flees_from_gunfire_and_bodies_despawn() {
        let y = Yard { half: 100.0, boxes: vec![] };
        let mut c = Crowd::new(12, 4);
        let focus = Focus { center: Vec3::ZERO, player: None, view: None };
        c.tick(&y, focus, &[1.3], 1.0 / 60.0);
        let ids: Vec<u64> = c.members.iter().map(|m| m.id).collect();
        assert_eq!(ids.len(), c.target); // people15: Crowd::new clamps to MIN_PEDS (24) since people14
        assert!(ids.windows(2).all(|w| w[0] != w[1]), "unique ids");
        let shot = Vec3::ZERO;
        let start: Vec<f32> = c.members.iter().map(|m| (m.walker.pos - shot).length()).collect();
        for m in &mut c.members {
            m.walker.flee_from = Some(shot);
            m.fear = 5.0;
        }
        let dead_id = ids[0];
        c.members[0].dead = Some(0.0);
        let dead_pos = c.members[0].walker.pos;
        for _ in 0..180 {
            c.tick(&y, focus, &[1.3], 1.0 / 60.0);
        }
        let mut farther = 0;
        for (m, d0) in c.members.iter().zip(&start).skip(1) {
            if (m.walker.pos - shot).length() > d0 + 3.0 {
                farther += 1;
            }
            assert!(m.walker.speed <= FLEE_SPEED + 1e-3);
        }
        assert!(farther >= 9, "most fled ({farther}/11)");
        assert_eq!(c.members[0].walker.pos, dead_pos, "the body does not move");
        // Fear wears off, the body is removed after DEAD_SECONDS.
        for _ in 0..(DEAD_SECONDS as usize * 10 + 10) {
            c.tick(&y, focus, &[1.3], 0.1);
        }
        assert!(c.members.iter().all(|m| m.walker.flee_from.is_none()));
        assert!(!c.members.iter().any(|m| m.id == dead_id));
    }

    #[test]
    fn find_spawn_rejects_blocked_spots() {
        // A roof over everything: no head room anywhere.
        struct Roofed(Yard);
        impl RayWorld for Roofed {
            fn ray(&self, o: Vec3, d: Vec3, m: f32) -> Option<Hit> {
                let roof = Yard::slab(o, d.normalize_or_zero(), m, Vec3::new(-50.0, 2.0, -50.0), Vec3::new(50.0, 2.2, 50.0));
                match (self.0.ray(o, d, m), roof) {
                    (Some(a), Some(b)) => Some(if a.distance < b.distance { a } else { b }),
                    (a, b) => a.or(b),
                }
            }
        }
        let mut rng = Rng::new(1);
        let open = Yard { half: 40.0, boxes: vec![] };
        assert!(find_spawn(&open, Vec3::ZERO, &mut rng, (5.0, 20.0), None, &[]).is_some());
        let r = Roofed(Yard { half: 40.0, boxes: vec![] });
        // Spawn rays start 4 m up (above the roof): they land on the roof
        // (2.2 m, within 4 m of the centre) or below it without head room.
        if let Some(p) = find_spawn(&r, Vec3::ZERO, &mut rng, (5.0, 20.0), None, &[]) {
            assert!(p.y > 2.0, "spawned under the roof at {p:?}");
        }
        // In-view spots are skipped.
        for _ in 0..50 {
            let p = find_spawn(&open, Vec3::ZERO, &mut rng, (10.0, 30.0), Some((Vec3::ZERO, Vec3::Z)), &[]).unwrap();
            assert!(p.normalize().dot(Vec3::Z) <= VIEW_COS + 1e-3);
        }
    }

    #[test]
    fn target_scales_with_density() {
        assert_eq!(target_for(1.0), MAX_PEDS);
        assert_eq!(target_for(0.0), MIN_PEDS);
        assert_eq!(target_for(f32::NAN), MAX_PEDS);
        assert_eq!(target_for(0.5), 32); // people14: 24..40
    }

    fn real_assets() -> Option<sr_character::Assets> {
        let dir = std::env::var("SR1_PACKFILES").ok()?;
        let packs = sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)).ok()?;
        Some(sr_character::Assets::from_packset(std::sync::Arc::new(packs)))
    }

    /// Population tables -> presets for the church district (`SR1_PACKFILES`).
    #[test]
    fn real_tables_resolve_saints_row() {
        let Some(assets) = real_assets() else {
            println!("SR1_PACKFILES not set; skipping");
            return;
        };
        let pop = sr_ai::PopulationTables::from_tables(&assets.tables).expect("tables");
        let sets = chunk_sets(&assets.tables);
        assert!(!sets.is_empty());
        let cat = resolve_category(&pop, &sets, "sr_chunk01.bbchunk_xbox2");
        println!("sr_chunk01 -> {cat:?}");
        assert_eq!(cat.as_deref(), Some("Saints Row"));
        for (chunk, _) in [("sr_chunk31", ""), ("sr_chunk17", ""), ("sr_chunk25", ""), ("sr_chunk40", "")] {
            println!("{chunk} -> {:?}", resolve_category(&pop, &sets, chunk));
        }
        let sel = select(&assets.tables, Some("sr_chunk01"), 12.0, 1);
        println!("selection {sel:?}");
        assert_eq!(sel.category.as_deref(), Some("Saints Row"));
        assert!(sel.presets.len() >= 3);
        assert!(sel.presets.iter().all(|p| !p.to_ascii_lowercase().contains("emt")));
        // Everything chosen is a character.xtbl name.
        let ch = assets.tables.get("character").expect("character.xtbl");
        for p in &sel.presets {
            assert!(ch.records().iter().any(|r| r.text_at("Name").is_some_and(|n| n.eq_ignore_ascii_case(p))), "{p}");
        }
    }

    /// Loads a few presets, then 600 frames of a crowd around the church
    /// spawn on sr_chunk01/02 collision (`SR1_PACKFILES`).
    #[test]
    fn real_crowd_walks_on_church_collision() {
        let Some(assets) = real_assets() else {
            println!("SR1_PACKFILES not set; skipping");
            return;
        };
        let sel = select(&assets.tables, Some("sr_chunk01"), 12.0, 2);
        let mut cruise = Vec::new();
        for p in sel.presets.iter().take(3) {
            let c = load_char(&assets, p).unwrap_or_else(|e| panic!("{p}: {e}"));
            let ch = sr_character::Character::assemble(&assets, p).expect("assemble");
            let (_, walk) = assets.locomotion_clip(&ch.anim_set, Locomotion::Walk).expect("walk clip");
            let speed = walk.root_motion_translation.length() / walk.duration().max(1e-3);
            println!("{p}: walk clip {speed:.2} m/s");
            assert!(speed > 0.5 && speed < 2.5, "{p}: walk clip speed {speed}");
            drop(c);
            cruise.push(speed);
        }
        let mut phys = PhysicsWorld::new();
        for name in ["sr_chunk01.bbchunk_xbox2", "sr_chunk02.bbchunk_xbox2"] {
            let data = assets.read(name).expect("chunk");
            let (cm, _) = sr_collision::extract(&data).expect("collision");
            phys.insert_static(name, sr_physics::StaticShape::build(&cm.vertices, &cm.triangles).expect("shape"));
        }
        phys.sync();
        let start = Vec3::new(1166.0, 20.0, -110.0);
        let ground = phys.raycast(start, Vec3::NEG_Y, 200.0).expect("ground under the church spawn").point;
        println!("church ground {ground:?}");
        let mut crowd = Crowd::new(16, 11);
        let focus = Focus { center: ground, player: Some(ground), view: Some((ground + Vec3::new(0.0, 2.0, 4.5), Vec3::NEG_Z)) };
        crowd.tick(&phys, focus, &cruise, 1.0 / 60.0);
        println!("spawned {}", crowd.members.len());
        assert!(crowd.members.len() >= MIN_PEDS, "only {} spawned", crowd.members.len());
        let starts: Vec<Vec3> = crowd.members.iter().map(|m| m.walker.pos).collect();
        let mut path = vec![0.0f32; crowd.members.len()];
        for _ in 0..600 {
            let before: Vec<Vec3> = crowd.members.iter().map(|m| m.walker.pos).collect();
            crowd.tick(&phys, focus, &cruise, 1.0 / 60.0);
            assert_eq!(crowd.members.len(), before.len(), "nobody despawns at the focus");
            for (i, m) in crowd.members.iter().enumerate() {
                path[i] += (m.walker.pos - before[i]).length();
                let p = m.walker.pos;
                let h = phys.raycast(p + Vec3::Y * 0.5, Vec3::NEG_Y, 2.0).expect("ground under a ped");
                assert!((h.point.y - p.y).abs() < 0.35, "ped floating/sunk at {p:?} (ground {})", h.point.y);
            }
        }
        let moved = crowd.members.iter().zip(&starts).filter(|(m, s)| (m.walker.pos - **s).length() > 2.0).count();
        for (m, d) in crowd.members.iter().zip(&path) {
            println!("ped preset {} at {:?} walked {d:.1} m", m.preset, m.walker.pos);
        }
        println!("{moved}/{} moved more than 2 m", crowd.members.len());
        assert!(moved * 10 >= crowd.members.len() * 6, "too few peds moved ({moved})");
        // Matched speeds: nobody faster than its clip allows.
        assert!(crowd.members.iter().all(|m| m.walker.speed <= m.walker.cruise + 1e-3));
    }
}

/// play119 #57 (STILWATER_CARHIT119, default ON, =0 old): peds knocked down by a traffic car (not the player's) got up and
/// fought the PLAYER (user s119 log: Saints TS_X_F_Thug-02 ped 4285 hit by a traffic car at 15:19:33 while the player was on
/// foot, then chased and punched him). Now they get up without picking a fight. Retail rule for this case GUESSED.
/// play122 #107: STILWATER_SAINTS122=0 = old (Saints fight back like any gang member).
fn saints122_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SAINTS122").as_deref() != Ok("0"))
}

fn carhit119_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARHIT119").as_deref() != Ok("0"))
}

/// coord123 BODY123 (#117): height (m) of an assembled character's meshes in bind pose (a person ~1.8 m).
fn body_height123(c: &crate::entities::LoadedChar) -> f32 {
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for p in &c.ch.parts { for v in &p.vertices { lo = lo.min(v.position[1]); hi = hi.max(v.position[1]); } }
    if hi > lo { hi - lo } else { 0.0 }
}
fn body123_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BODY123").map_or(true, |v| v.trim() != "0"))
}
