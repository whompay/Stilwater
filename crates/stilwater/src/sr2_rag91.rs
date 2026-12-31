// SPDX-License-Identifier: Apache-2.0
//! rag91 (session 91): SR2 ped deaths become PHYSICS RAGDOLLS.
//! USER s91: "I am preeeeeeeeetty sure there's a ragdoll system for when they die, right now it's just the same animation all the time".
//! Before: every SR2 fighter death (sr2_combat Act::Fall { dead }) played one fall clip (gunfire = always GML1 fall back) and froze on its
//! last frame. Now (STILWATER_RAG91, default ON, =0 = old clip only): a dead fighter plays the first RAG_DELAY91 s of its death clip, then
//! its bones are handed to a joint-constrained rigid-body chain (ragdoll.rs / sr-physics: 12 capsule bodies, ball + hinge joints, own
//! small physics world with a ground/wall patch ray-sampled from the SR2 map collision), pushed by the hit; when it lies still it is
//! frozen (bodies removed = no cost) and the corpse keeps that pose.
//! RETAIL DATA (VERIFIED, dumps _engine_scratch/s35/sr2): weapons.xtbl Ragdoll_Force_Shoot per gun (glock 150, magnum 300, deagle 250,
//!   tec9 60, 12 gauge 600, pump 450, AS14 300, ak47 90, m16 120, AR50 125, AR200 140, AR200_ss03 200, ...);
//!   gameplay_constants Ragdoll_Melee_Impulse_Multiplier 10 (x melee.xtbl ImpactForce), hit_by_car ragdoll_vel_threshold_mph_npc 5;
//!   melee.xtbl 'ragdoll victim' flags, anim_reactions 'ragdoll front/back/left/right', explosions.xtbl Impulse (polish57 push rule).
//! GUESSED: the body recipe (masses, capsule sizes, joint limits = rag23 adult human values; retail Havok ragdoll file not found in the
//!   SR2 data), impulse unit (kg*m/s on a 77 kg body), RAG_DELAY91, settle thresholds, car-explosion impulse / radius / kill radius.
use glam::{Mat4, Quat, Vec3};
use std::cell::RefCell;
use std::collections::HashMap;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let v = std::env::var("STILWATER_RAG91").map_or(true, |v| v.trim() != "0");
        log::info!("rag91: SR2 death ragdolls {} (STILWATER_RAG91=0 = old death clip)", if v { "ON" } else { "OFF" });
        v
    })
}

/// seconds of the death clip before the ragdoll takes over (GUESSED; retail clips carry 'ragdoll start' triggers, f25-f38 in finishers)
const RAG_DELAY91: f32 = 0.12;
pub(crate) fn delay91() -> f32 { RAG_DELAY91 }
/// simulated bodies at once (older ones freeze early)
const MAX_LIVE91: usize = 6;
/// settle (GUESSED, as rag23): slower than this for STILL91 s after at least MIN91 s
const STILL_LIN91: f32 = 0.3;
const STILL_ANG91: f32 = 1.0;
const STILL91: f32 = 0.4;
const MIN91: f32 = 1.2;
const MAX91: f32 = 7.0;
/// retail gameplay_constants Ragdoll_Melee_Impulse_Multiplier
const MELEE_MULT91: f32 = 10.0;
/// body mass the retail impulses push (GUESSED, = RAG55)
const BODY_KG91: f32 = 77.0;
/// car explosion (GUESSED: SR1 grenade explosions.xtbl Impulse 20000; radius 7 m, kill inside 4 m)
const BLAST_IMP91: f32 = 20000.0;
const BLAST_R91: f32 = 7.0;
const BLAST_KILL91: f32 = 4.0;

/// retail weapons.xtbl Ragdoll_Force_Shoot (VERIFIED dump), by lower-case weapon name substring
const SHOOT91: &[(&str, f32)] = &[("ar200_ss03", 200.), ("glock", 150.), ("beretta", 150.), ("magnum", 300.), ("desert", 250.), ("holt", 250.),
    ("tec9", 60.), ("skr", 60.), ("gal43", 60.), ("twelve", 600.), ("12_gauge", 600.), ("pump", 450.), ("bean", 1200.), ("as14", 300.),
    ("ak47", 90.), ("m16", 120.), ("ar50", 125.), ("ar200", 140.), ("minigun", 120.), ("stun", 250.), ("flame", 100.), ("mcmanus", 900.),
    ("xs-2", 450.), ("pimpcane", 600.)];

#[derive(Clone, Copy, PartialEq, Debug)]
enum St { Pend, Live, Frozen, Failed }

struct Body {
    key: u64,
    st: St,
    rig: Option<sr_anim::Rig>,
    model: Mat4,
    local: Vec<(Quat, Vec3)>,
    global: Vec<Mat4>,
    imp: Vec3,
    kind: crate::ped_react::PedHitKind,
    t: f32,
    still: f32,
    seen: f32,
    start: Vec3,
    /// rag92: alive car-hit ragdoll (knockdown: settle -> get up where the body lies)
    knock: bool,
    /// rag92: last ragdoll world bone matrices (get-up blend, settle facing)
    world: Vec<Mat4>,
    /// rag92: bones (pelvis, head, L-Thigh, R-Thigh) and the chest-normal sign at the hit
    bones: Option<[usize; 4]>,
    sign: f32,
    /// rag92: settle info for the fighter (pelvis ground pos, on back) - sent once; then aligned once; get-up blend start
    rest: Option<(Vec3, bool)>,
    rest_sent: bool,
    aligned: bool,
    blend0: Option<f32>,
}

#[derive(Default)]
struct Rag {
    rd: crate::ragdoll::Ragdolls,
    bodies: HashMap<String, Body>,
    /// name -> (kind, velocity m/s or blast impulse, clock)
    notes: HashMap<String, (crate::ped_react::PedHitKind, Vec3, f32)>,
    clock: f32,
    next_key: u64,
    log_t: f32,
    built: u32,
    failed: u32,
    qa_done: usize,
    /// rag92: the player's car (ride91 every frame): car, clock seen, previous rotation (angular velocity)
    car92: Option<(crate::sr2_combat::Car91, f32)>,
    car_rot92: Option<Quat>,
    car_on92: bool,
    qa92: Qa92,
}

thread_local! { static R: RefCell<Rag> = RefCell::new(Rag::default()); }
fn with<T>(f: impl FnOnce(&mut Rag) -> T) -> T { R.with(|r| f(&mut r.borrow_mut())) }

fn note(name: &str, kind: crate::ped_react::PedHitKind, v: Vec3) {
    if !on() { return; }
    with(|r| { let c = r.clock; r.notes.insert(name.to_string(), (kind, v, c)); });
}

/// npc102: the death ragdoll of `name` could not be built (no bones / pose / collision patch) -> sr2_npc102 stops holding the last pose.
pub(crate) fn failed102(name: &str) -> bool { on() && with(|r| r.bodies.get(name).is_some_and(|b| b.st == St::Failed)) }

/// sr2_gun70: a player bullet hit `victim` along `dir` with weapon `weapon` (before damage66).
pub(crate) fn shot91(victim: &str, weapon: &str, dir: Vec3) {
    let w = weapon.to_ascii_lowercase();
    let force = SHOOT91.iter().find(|(k, _)| w.contains(k)).map_or(150., |x| x.1);
    let d = Vec3::new(dir.x, 0., dir.z).normalize_or_zero();
    let dv = (force / BODY_KG91).clamp(1.2, 9.0);
    note(victim, crate::ped_react::PedHitKind::Bullet, d * dv + Vec3::Y * dv * 0.12);
}

/// sr2_combat::hit: melee move with retail ImpactForce `force` landed, `away` = attacker -> victim (horizontal).
pub(crate) fn melee91(victim: &str, away: Vec3, force: f32) {
    let dv = (force * MELEE_MULT91 / BODY_KG91).clamp(1.5, 7.0);
    note(victim, crate::ped_react::PedHitKind::Heavy, away.normalize_or_zero() * dv + Vec3::Y * 0.8);
}

/// sr2_gun79::explode79: blast at `at` (combat/engine space): fighters inside BLAST_R91 are pushed (ragdoll), inside BLAST_KILL91 killed.
pub(crate) fn blast91(at: Vec3) {
    if !on() { return; }
    for (n, p, _friend) in crate::sr2_combat::targets70() {
        let d = p + Vec3::Y * 0.9 - at;
        let l = d.length();
        if l > BLAST_R91 { continue; }
        let k = (1.0 - l / BLAST_R91).clamp(0.1, 1.0);
        let dir = if l > 1e-3 { d / l } else { Vec3::Y };
        note(&n, crate::ped_react::PedHitKind::Explosion, dir * BLAST_IMP91 * k);
        let dmg = if l < BLAST_KILL91 { 1.0e6 } else { 400.0 * k };
        log::info!("rag91: blast at {at:.1} hits {n} at {l:.1} m (dmg {dmg:.0})");
        crate::sr2_combat::damage66(&n, dmg, crate::sr2_combat::PLAYER);
    }
}

/// rig-space pose from the ragdoll's world bone matrices R_i = model * S * G_i.
fn to_local(rig: &sr_anim::Rig, model: Mat4, world: &[Mat4]) -> Option<Vec<(Quat, Vec3)>> {
    let s = Mat4::from_scale(Vec3::new(-1., 1., 1.));
    let mi = s * model.inverse();
    let g: Vec<Mat4> = world.iter().map(|r| mi * *r).collect();
    if g.len() != rig.bones.len() { return None; }
    let mut out = Vec::with_capacity(g.len());
    for (i, b) in rig.bones.iter().enumerate() {
        let l = match b.parent { Some(p) => g[p].inverse() * g[i], None => g[i] };
        let (_, q, t) = l.to_scale_rotation_translation();
        if !(q.is_finite() && t.is_finite()) { return None; }
        out.push((q.normalize(), t));
    }
    Some(out)
}

/// sr2_combat::npc_frame hook (inside the combat world borrow): the pose of a dead fighter. None = keep the clip pose.
/// `ready` = the death clip ran long enough; `apos` = attacker position; `push` = the fighter's knockback velocity (car hits).
#[allow(clippy::too_many_arguments)]
pub(crate) fn pose91(name: &str, rig: &sr_anim::Rig, dead: bool, ready: bool, pos: Vec3, apos: Option<Vec3>, push: Vec3, pose: &[(Quat, Vec3)], model: Mat4) -> Option<(Vec<(Quat, Vec3)>, Mat4)> {
    if !on() { return None; }
    with(|r| {
        if !dead {
            if let Some(b) = r.bodies.remove(name) { r.rd.extra_stop(b.key); log::info!("rag91: {name} alive again -> ragdoll dropped"); }
            return None;
        }
        let clock = r.clock;
        if let Some(b) = r.bodies.get_mut(name) {
            b.seen = clock;
            return match b.st { St::Live | St::Frozen => Some((b.local.clone(), b.model)), St::Pend | St::Failed => None };
        }
        if !ready { return None; }
        // hit -> start velocity
        let n = r.notes.remove(name).filter(|n| clock - n.2 < 1.5);
        let away = apos.map(|a| Vec3::new(pos.x - a.x, 0., pos.z - a.z).normalize_or_zero()).unwrap_or(Vec3::ZERO);
        let (kind, imp) = match n {
            Some((k, v, _)) => (k, v),
            None if Vec3::new(push.x, 0., push.z).length() > 2.5 => (crate::ped_react::PedHitKind::Vehicle, Vec3::new(push.x, 0., push.z) * 1.3 + Vec3::Y * 1.5), // enter91 car knock (f.push = 0.6 car velocity + away)
            None => (crate::ped_react::PedHitKind::Punch, away * 2.0 + Vec3::Y * 0.3),
        };
        let g = sr_anim::sr2_pose::global_from_local(rig, pose);
        r.next_key += 1;
        let key = 0x5291_0000_0000 + r.next_key;
        log::info!("rag91: {name} died -> ragdoll queued ({kind:?} start vel/impulse {imp:.2?}, attacker {apos:.1?})");
        r.bodies.insert(name.to_string(), Body { key, st: St::Pend, rig: Some(rig.clone()), model, local: pose.to_vec(), global: g, imp, kind, t: 0., still: 0., seen: clock, start: model.w_axis.truncate(), knock: false, world: Vec::new(), bones: bones92(rig), sign: 1.0, rest: None, rest_sent: false, aligned: false, blend0: None });
        None
    })
}

/// QA: STILWATER_RAG91_QA="t:kind,t:kind" (free-roam clock s; kind pistol|shotgun|melee|car|expl): kill the fighter nearest `feet`
/// (<= 12 m) the way `kind` would (pistol/shotgun/melee = that retail impulse from the player; car = enter91-style 12 m/s hit from the
/// player's side; expl = a real explode79 + blast91 2.5 m on the player side of the ped).
fn qa91(r: &mut Rag, feet: Vec3) -> Option<(String, String)> {
    static CFG: std::sync::OnceLock<Vec<(f32, String)>> = std::sync::OnceLock::new();
    let cfg = CFG.get_or_init(|| std::env::var("STILWATER_RAG91_QA").ok().map(|v| v.split(',').filter_map(|p| { let (t, k) = p.split_once(':')?; Some((t.trim().parse().ok()?, k.trim().to_string())) }).collect()).unwrap_or_default());
    let (t, k) = cfg.get(r.qa_done)?;
    if r.clock < *t { return None; }
    r.qa_done += 1;
    let tgt = crate::sr2_combat::targets70().into_iter().filter(|(n, p, _)| !r.bodies.contains_key(n) && p.distance(feet) < 12.).min_by(|a, b| a.1.distance(feet).total_cmp(&b.1.distance(feet)));
    let Some((n, _, _)) = tgt else { log::info!("rag91 QA {t} {k}: no live fighter within 12 m"); return None };
    Some((n, k.clone()))
}

/// sr2_map per frame (SR2 walk mode): build queued ragdolls in the map physics, step, freeze settled bodies, drop vanished fighters.
pub(crate) fn frame91(phys: &sr_physics::PhysicsWorld, feet: Vec3, dt: f32) {
    if !on() { return; }
    let qa = with(|r| { r.clock += dt; qa91(r, feet) });
    if let Some((n, k)) = qa {
        let p = crate::sr2_combat::pos(&n).map(|x| x.0).unwrap_or(feet);
        let d = Vec3::new(p.x - feet.x, 0., p.z - feet.z).normalize_or(Vec3::Z);
        log::info!("rag91 QA: {k} kill on {n} at {:.1} m", p.distance(feet));
        match k.as_str() {
            "pistol" => { shot91(&n, "glock", d); crate::sr2_combat::damage66(&n, 1.0e6, crate::sr2_combat::PLAYER); }
            "shotgun" => { shot91(&n, "pump_action_shotgun", d); crate::sr2_combat::damage66(&n, 1.0e6, crate::sr2_combat::PLAYER); }
            "melee" => { melee91(&n, d, 60.); crate::sr2_combat::damage66(&n, 1.0e6, crate::sr2_combat::PLAYER); }
            "car" => { note(&n, crate::ped_react::PedHitKind::Vehicle, d * 12.0 * 0.6 * 1.3 + Vec3::Y * 1.5); crate::sr2_combat::damage66(&n, 1.0e6, crate::sr2_combat::PLAYER); }
            _ => { let at = p - d * 2.5 + Vec3::Y * 0.5; crate::sr2_gun79::explode79(at, false); }
        }
    }
    if on92() { frame92(phys, dt); } // rag92: kinematic player car in the ragdoll world + QA
    with(|r| {
        let clock = r.clock;
        // drop bodies of fighters that are gone (despawned / cleared)
        let gone: Vec<String> = r.bodies.iter().filter(|(_, b)| clock - b.seen > 2.0).map(|(n, _)| n.clone()).collect();
        for n in gone { if let Some(b) = r.bodies.remove(&n) { r.rd.extra_stop(b.key); } }
        // build
        let live = r.bodies.values().filter(|b| b.st == St::Live).count();
        let pend: Vec<String> = r.bodies.iter().filter(|(_, b)| b.st == St::Pend).map(|(n, _)| n.clone()).collect();
        if live + pend.len() > MAX_LIVE91 {
            // freeze the oldest live bodies early (bounded cost)
            let mut l: Vec<(f32, String)> = r.bodies.iter().filter(|(_, b)| b.st == St::Live).map(|(n, b)| (b.t, n.clone())).collect();
            l.sort_by(|a, b| b.0.total_cmp(&a.0));
            for (_, n) in l.into_iter().take(live + pend.len() - MAX_LIVE91) { if let Some(b) = r.bodies.get_mut(&n) { b.st = St::Frozen; let k = b.key; r.rd.extra_stop(k); if b.knock { b.rest = rest92(b, phys); } /* rag92 */ log::info!("rag91: {n} frozen early (cap {MAX_LIVE91})"); } }
        }
        for n in pend.into_iter().take(2) {
            let Rag { rd, bodies, built, failed, .. } = &mut *r;
            let Some(b) = bodies.get_mut(&n) else { continue };
            let t0 = std::time::Instant::now();
            let ok = if on92() && b.kind == crate::ped_react::PedHitKind::Vehicle {
                // rag92: start velocity = part of the car's (the kinematic car box does the rest); patch along the throw
                let v = b.imp;
                let sp = Vec3::new(v.x, 0., v.z).length();
                let dir = Vec3::new(v.x, 0., v.z).normalize_or_zero();
                let half = (6.0 + 1.0 * sp).clamp(8.0, 26.0);
                let centre = b.start + dir * (half - 6.0);
                let start = Vec3::new(v.x, 0., v.z) * START_K92 + Vec3::Y * (sp * 0.05).min(1.0);
                b.sign = b.bones.map_or(1.0, |k| chest_sign92(&b.global, b.model, k));
                b.rig.as_ref().is_some_and(|rig| rd.extra_start92(b.key, rig, phys, b.model, &b.global, start, HIT_H92, centre, half, MAX_LIVE91))
            } else { b.rig.as_ref().is_some_and(|rig| rd.extra_start91(b.key, rig, phys, b.model, &b.global, b.imp, b.kind, MAX_LIVE91)) };
            let ms = t0.elapsed().as_secs_f32() * 1000.;
            if ok { b.st = St::Live; *built += 1; log::info!("rag91 RAGDOLL build {n} {:?} imp {:.2?} ({ms:.2} ms)", b.kind, b.imp); }
            else { b.st = St::Failed; *failed += 1; log::warn!("rag91: no ragdoll for {n} (bones / pose / collision patch) -> death clip"); }
        }
        let t0 = std::time::Instant::now();
        let any = r.bodies.values().any(|b| b.st == St::Live);
        r.rd.step91(if any { dt } else { 0.0 });
        let names: Vec<String> = r.bodies.iter().filter(|(_, b)| b.st == St::Live).map(|(n, _)| n.clone()).collect();
        for n in names {
            let Rag { rd, bodies, .. } = &mut *r;
            let Some(b) = bodies.get_mut(&n) else { continue };
            let world = rd.extra_pose(b.key, dt);
            let conv = world.as_ref().and_then(|w| b.rig.as_ref().and_then(|rig| to_local(rig, b.model, w)));
            let Some(local) = conv else {
                // torn / NaN: early = back to the death clip, later = keep the last good pose
                if b.t < 0.25 { b.st = St::Failed; log::warn!("rag91: {n} ragdoll torn at {:.2} s -> death clip", b.t); } else { b.st = St::Frozen; if b.knock { b.rest = rest92(b, phys); } /* rag92 */ log::warn!("rag91: {n} ragdoll torn at {:.2} s -> frozen", b.t); }
                rd.extra_stop(b.key);
                continue;
            };
            // rag92: a body that fell through / off its collision patch is frozen at its last pose above the ground
            if on92() && world.as_ref().is_some_and(|w| w[0].w_axis.y < b.start.y - 1.5) {
                log::warn!("rag92: {n} fell below the ground patch at {:.2} s -> frozen at the last pose", b.t);
                b.st = St::Frozen;
                if b.knock { b.rest = rest92(b, phys); }
                rd.extra_stop(b.key);
                continue;
            }
            b.local = local;
            if let Some(w) = world.as_ref() { b.world.clone_from(w); } // rag92
            let pelvis = world.as_ref().map_or(Vec3::ZERO, |w| w[0].w_axis.truncate());
            if b.t < 2.0 && ((b.t * 2.0) as i32 != ((b.t + dt) * 2.0) as i32 || b.t == 0.0) { log::info!("rag91 trace {n} t {:.2} root {pelvis:.2?}", b.t); }
            b.t += dt.clamp(0., 0.1);
            let (lin, ang, asleep) = rd.extra_motion91(b.key).unwrap_or((0., 0., true));
            if (lin < STILL_LIN91 && ang < STILL_ANG91) || asleep { b.still += dt; } else { b.still = 0.; }
            if b.t >= MAX91 || (b.t >= MIN91 && b.still >= STILL91) {
                let d = Vec3::new(pelvis.x - b.start.x, 0., pelvis.z - b.start.z).length();
                log::info!("rag91 RAGDOLL settled {n} after {:.2} s ({:?}) travel {d:.2} m drop {:.2} m -> frozen corpse", b.t, b.kind, b.start.y - pelvis.y);
                b.st = St::Frozen;
                rd.extra_stop(b.key);
                if b.knock { b.rest = rest92(b, phys); log::info!("rag92: {n} knocked down, lies at {:.2?} -> gets up", b.rest); } // rag92
            }
        }
        let ms = t0.elapsed().as_secs_f32() * 1000.;
        r.log_t += dt;
        if r.log_t > 5.0 && !r.bodies.is_empty() {
            r.log_t = 0.;
            let (_, worst) = r.rd.step_ms91();
            log::info!("rag91 METRIC bodies {} live {} frozen {} built {} failed {} step {ms:.2} ms (worst substep {worst:.2})", r.bodies.len(), r.bodies.values().filter(|b| b.st == St::Live).count(), r.bodies.values().filter(|b| b.st == St::Frozen).count(), r.built, r.failed);
        }
    });
}

// ---------------------------------------------------------------------------------------------------------------------------
// rag92 (session 92): the player's car knocks every SR2 fighter (grab89 street peds, mission NPCs) into a physics ragdoll.
// USER s92: "the NPC's don't ragdoll when driving into them". CAUSE: sr2_combat::ride91 (enter91) only played the Act::Fall clip
// (4 hp per m/s GUESSED vs 300 hp -> never dead) and rag91 only ragdolled DEAD fighters after 0.12 s of death clip.
// NOW (STILWATER_RAG92, default ON, =0 old): retail gameplay_constants hit_by_car (VERIFIED dump s35/sr2/gt): a fighter struck at
// >= ragdoll_vel_threshold_mph_npc 5 mph ragdolls; < high_vel_threshold_mph 40 = medium_vel_damage_pct 0.15 of its health, then it
// gets up where the body came to rest; >= 40 mph = dead ("NPCs die instantly when struck at high velocity", xtbl doc).
// The player's car is a kinematic box pair (body to hood height + cabin, GUESSED proportions) in the ragdoll world, so the car
// itself throws the body / rolls it over the hood. GUESSED: start velocity share, hit height, box proportions, get-up blend.
// ---------------------------------------------------------------------------------------------------------------------------

pub(crate) fn on92() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let v = on() && std::env::var("STILWATER_RAG92").map_or(true, |v| v.trim() != "0");
        log::info!("rag92: car hits ragdoll SR2 peds {} (STILWATER_RAG92=0 = old enter91 knock clip)", if v { "ON" } else { "OFF" });
        v
    })
}

/// retail gameplay_constants hit_by_car (VERIFIED)
const NPC_MPH92: f32 = 5.0;
const HIGH_MPH92: f32 = 40.0;
const MED_PCT92: f32 = 0.15;
const MPH92: f32 = 0.44704;
/// GUESSED: share of the car velocity the body has at the start (the kinematic car does the rest), hit height over the feet
const START_K92: f32 = 0.35;
const HIT_H92: f32 = 0.55;
/// GUESSED: hit test looks this far ahead (s) - the ragdoll is built one frame after the hit test, before the car reaches it
const LEAD92: f32 = 0.1;
/// GUESSED: hood height share of the chassis box, ragdoll speed clamp in the rag world (cars reach 30+ m/s), get-up blend
const HOOD_K92: f32 = 0.55;
const MAX_LIN92: f32 = 32.0;
const BLEND92: f32 = 0.45;

pub(crate) fn knock_speed92() -> f32 { NPC_MPH92 * MPH92 }
pub(crate) fn lead92() -> f32 { LEAD92 }
/// (damage, dead) for a car hit at `speed` m/s on a fighter with `max_hp` (retail hit_by_car)
pub(crate) fn car_damage92(speed: f32, max_hp: f32) -> (f32, bool) {
    if speed >= HIGH_MPH92 * MPH92 { (max_hp.max(1.0) * 1.0e3, true) } else { (MED_PCT92 * max_hp, false) }
}
/// sr2_combat::ride91: the player's car (velocity `vel`) struck fighter `name`
pub(crate) fn car_hit92(name: &str, vel: Vec3) {
    if !on92() { return; }
    with(|r| { let c = r.clock; r.notes.insert(name.to_ascii_lowercase(), (crate::ped_react::PedHitKind::Vehicle, vel, c)); });
}
/// sr2_combat::ride91 every frame while the player rides a car
pub(crate) fn car92(c: crate::sr2_combat::Car91) {
    if !on92() { return; }
    with(|r| { let t = r.clock; r.car92 = Some((c, t)); });
}

fn bones92(rig: &sr_anim::Rig) -> Option<[usize; 4]> { Some([rig.find("Pelvis")?, rig.find("Head")?, rig.find("L-Thigh")?, rig.find("R-Thigh")?]) }
fn chest92(w: &[Mat4], k: [usize; 4]) -> Vec3 {
    let p = |i: usize| w.get(i).map_or(Vec3::ZERO, |m| m.w_axis.truncate());
    (p(k[1]) - p(k[0])).cross(p(k[2]) - p(k[3]))
}
/// sign that turns chest92 of the standing hit pose into the fighter's forward
fn chest_sign92(global: &[Mat4], model: Mat4, k: [usize; 4]) -> f32 {
    let s = Mat4::from_scale(Vec3::new(-1., 1., 1.));
    let w: Vec<Mat4> = global.iter().map(|g| model * s * *g).collect();
    if chest92(&w, k).dot(model.z_axis.truncate()) >= 0. { 1. } else { -1. }
}
/// settled knock body: (pelvis xz on the ground, lies on its back)
fn rest92(b: &Body, phys: &sr_physics::PhysicsWorld) -> Option<(Vec3, bool)> {
    let k = b.bones?;
    let pel = b.world.get(k[0])?.w_axis.truncate();
    let back = (chest92(&b.world, k) * b.sign).y > 0.;
    let gy = phys.raycast_static(pel + Vec3::Y * 0.6, Vec3::NEG_Y, 3.0).map_or(pel.y - 0.15, |h| h.point.y);
    Some((Vec3::new(pel.x, gy, pel.z), back))
}
fn yaw_of(v: Vec3) -> f32 { v.x.atan2(v.z) }
/// fighter (shift, dyaw) that lays the lying clip pose `pose` (rig local, fighter `model`) onto the settled ragdoll (head direction + pelvis)
fn align92(b: &Body, rig: &sr_anim::Rig, pose: &[(Quat, Vec3)], model: Mat4) -> Option<(Vec3, f32)> {
    let k = b.bones?;
    let s = Mat4::from_scale(Vec3::new(-1., 1., 1.));
    let g = sr_anim::sr2_pose::global_from_local(rig, pose);
    let wc = |i: usize| -> Option<Vec3> { Some((model * s * *g.get(i)?).w_axis.truncate()) };
    let (cp, ch) = (wc(k[0])?, wc(k[1])?);
    let (rp, rh) = (b.world.get(k[0])?.w_axis.truncate(), b.world.get(k[1])?.w_axis.truncate());
    let cd = Vec3::new(ch.x - cp.x, 0., ch.z - cp.z);
    let rd = Vec3::new(rh.x - rp.x, 0., rh.z - rp.z);
    if cd.length() < 0.1 || rd.length() < 0.1 { return None; }
    let dyaw = yaw_of(rd) - yaw_of(cd);
    let pos = model.w_axis.truncate();
    let cp2 = pos + Quat::from_rotation_y(dyaw) * (cp - pos);
    Some((Vec3::new(rp.x - cp2.x, 0., rp.z - cp2.z), dyaw))
}
fn boxes92(c: &crate::sr2_combat::Car91) -> [(Vec3, Vec3); 2] {
    let (cc, h) = (c.center, c.half);
    let bottom = cc.y - h.y;
    let hood = (2.0 * h.y * HOOD_K92).max(0.45);
    let cab = (2.0 * h.y - hood).max(0.2);
    [(Vec3::new(cc.x, bottom + hood * 0.5, cc.z), Vec3::new(h.x, hood * 0.5, h.z)),
     (Vec3::new(cc.x, bottom + hood + cab * 0.5, cc.z - 0.15 * h.z), Vec3::new(h.x * 0.92, cab * 0.5, h.z * 0.5))]
}

/// sr2_combat::npc_frame (rag92 on): what the fighter does this frame.
#[derive(Default)]
pub(crate) struct Out92 {
    /// pose to draw (None = clip pose)
    pub pose: Option<(Vec<(Quat, Vec3)>, Mat4)>,
    /// alive ragdoll in flight: keep the fighter down, its position follows the pelvis
    pub hold: bool,
    pub track: Option<Vec3>,
    /// settled: lie down (on back?) now
    pub down: Option<bool>,
    /// move / turn the fighter (rest point, then the lying clip aligned to the body)
    pub shift: Option<(Vec3, f32)>,
}

/// npc_frame hook (rag92 on; replaces pose91). `phase` 0 = up, 1 = Fall/Down, 2 = GetUp.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pose92(name: &str, rig: &sr_anim::Rig, dead: bool, phase: u8, ready: bool, pos: Vec3, apos: Option<Vec3>, push: Vec3, pose: &[(Quat, Vec3)], model: Mat4) -> Out92 {
    let mut o = Out92::default();
    let fallback = with(|r| {
        let clock = r.clock;
        if let Some(b) = r.bodies.get_mut(name) {
            b.seen = clock;
            if !dead && !b.knock {
                if let Some(b) = r.bodies.remove(name) { r.rd.extra_stop(b.key); log::info!("rag91: {name} alive again -> ragdoll dropped"); }
                return false;
            }
            match b.st {
                St::Live => {
                    o.pose = Some((b.local.clone(), b.model));
                    if !dead { o.hold = true; o.track = b.bones.and_then(|k| b.world.get(k[0])).map(|m| m.w_axis.truncate()); }
                }
                St::Frozen if dead => o.pose = Some((b.local.clone(), b.model)),
                St::Frozen if phase == 1 => {
                    o.pose = Some((b.local.clone(), b.model));
                    if !b.rest_sent {
                        b.rest_sent = true;
                        let rest = b.rest.unwrap_or((Vec3::new(pos.x, pos.y, pos.z), false));
                        o.down = Some(rest.1);
                        o.shift = Some((rest.0 - pos, 0.));
                    } else if !b.aligned {
                        b.aligned = true;
                        o.shift = align92(b, rig, pose, model);
                        log::info!("rag92: {name} lying clip aligned to the body {:.2?}", o.shift);
                    }
                }
                St::Frozen if phase == 2 => {
                    let b0 = *b.blend0.get_or_insert(clock);
                    let w = ((clock - b0) / BLEND92).clamp(0., 1.);
                    let rl = if w < 1. { to_local(rig, model, &b.world) } else { None };
                    match rl {
                        Some(rl) if rl.len() == pose.len() => {
                            let s = w * w * (3. - 2. * w);
                            o.pose = Some((rl.iter().zip(pose).map(|(a, c)| (a.0.slerp(c.0, s), a.1.lerp(c.1, s))).collect(), model));
                        }
                        _ => { if let Some(b) = r.bodies.remove(name) { r.rd.extra_stop(b.key); log::info!("rag92: {name} got up"); } }
                    }
                }
                St::Frozen | St::Failed if phase == 0 => { if let Some(b) = r.bodies.remove(name) { r.rd.extra_stop(b.key); } }
                _ => {}
            }
            return false;
        }
        let key = name.to_ascii_lowercase();
        let note = r.notes.get(&key).copied().filter(|n| clock - n.2 < 1.5 && n.0 == crate::ped_react::PedHitKind::Vehicle);
        if let Some(n) = note && (dead || phase == 1) {
            r.notes.remove(&key);
            let g = sr_anim::sr2_pose::global_from_local(rig, pose);
            r.next_key += 1;
            let k = 0x5292_0000_0000 + r.next_key;
            log::info!("rag92: {name} hit by the player's car {:.1} m/s ({:.0} km/h) -> ragdoll queued (dead {dead})", n.1.length(), n.1.length() * 3.6);
            r.bodies.insert(name.to_string(), Body { key: k, st: St::Pend, rig: Some(rig.clone()), model, local: pose.to_vec(), global: g, imp: n.1, kind: n.0, t: 0., still: 0., seen: clock, start: model.w_axis.truncate(), knock: !dead, world: Vec::new(), bones: bones92(rig), sign: 1.0, rest: None, rest_sent: false, aligned: false, blend0: None });
            return false;
        }
        dead
    });
    if fallback && let Some(p) = pose91(name, rig, dead, ready, pos, apos, push, pose, model) { o.pose = Some(p); }
    o
}

#[derive(Default)]
struct Qa92 {
    plan: Option<Vec<(f32, f32)>>,
    idx: usize,
    /// cruise speed m/s until clock; brake until clock; car start pose to restore
    cruise: Option<(f32, f32)>,
    brake_until: f32,
    reset: bool,
    start: Option<(Vec3, Quat)>,
    pins: Vec<(String, Vec3, f32)>,
    pin_until: f32,
    spot: Option<(Vec3, Vec3, f32)>,
    /// test armed (km/h): waits for qa_cruise92 to put the car on the start pose
    arm: Option<(f32, f32)>,
}

/// rag92 per frame (from frame91): QA + the player's car as a kinematic body in the ragdoll world.
fn frame92(phys: &sr_physics::PhysicsWorld, dt: f32) {
    with(|r| {
        let clock = r.clock;
        qa92(r, phys);
        let car = r.car92.filter(|(c, t)| clock - *t < 0.25 && Vec3::new(c.vel.x, 0., c.vel.z).length() > knock_speed92()).map(|x| x.0); // a slow / parked car never shoves bodies
        let Rag { rd, car_rot92, car_on92, .. } = &mut *r;
        let w = rd.world92();
        match car {
            Some(c) => {
                let (_, rot, pos) = c.w.to_scale_rotation_translation();
                let ang = car_rot92.map_or(Vec3::ZERO, |q0| {
                    let (ax, an) = (rot * q0.inverse()).normalize().to_axis_angle();
                    let an = if an > std::f32::consts::PI { an - std::f32::consts::TAU } else { an };
                    ax * an / dt.max(1e-3)
                });
                *car_rot92 = Some(rot);
                if !*car_on92 { w.set_rag_max_lin92(MAX_LIN92); log::info!("rag92: player's car in the ragdoll world (centre {:.2?} half {:.2?})", c.center, c.half); }
                w.rag_car92(92, &boxes92(&c), pos, rot, c.vel, if ang.is_finite() { ang.clamp_length_max(4.0) } else { Vec3::ZERO });
                *car_on92 = true;
            }
            None => if *car_on92 { w.rag_car_remove92(92); *car_on92 = false; *car_rot92 = None; log::info!("rag92: player's car left the ragdoll world"); },
        }
    });
}

/// QA only: STILWATER_RAG92_QA="t:kmh,t:kmh" (rag clock s): when the player drives, the car goes back to the pose of the first test,
/// is held at kmh straight ahead, and 3 living fighters are pinned on its path ~1.4 s ahead (walking across). Unset = nothing.
fn qa92(r: &mut Rag, phys: &sr_physics::PhysicsWorld) {
    let clock = r.clock;
    let plan = r.qa92.plan.get_or_insert_with(|| std::env::var("STILWATER_RAG92_QA").ok().map(|v| v.split(',').filter_map(|p| { let (t, k) = p.split_once(':')?; Some((t.trim().parse().ok()?, k.trim().parse().ok()?)) }).collect()).unwrap_or_default()).clone();
    // pins
    if clock < r.qa92.pin_until {
        let pins = r.qa92.pins.clone();
        for (n, p, y) in pins {
            if r.bodies.contains_key(&n) || crate::sr2_combat::is_dead(&n) || crate::sr2_combat::state66(&n).is_some_and(|s| s.1) { continue; }
            crate::sr2_combat::add(&n, p, y, false, "");
        }
    }
    let Some((c, _)) = r.car92.filter(|(_, ts)| clock - *ts < 0.25) else { return };
    if let Some(&(t, kmh)) = plan.get(r.qa92.idx) && clock >= t {
        r.qa92.idx += 1;
        r.qa92.reset = true;
        r.qa92.arm = Some((t, kmh));
        r.qa92.cruise = Some((kmh / 3.6, clock + 0.5));
        return;
    }
    let Some((t, kmh)) = r.qa92.arm else { return };
    let Some((pos, rot)) = r.qa92.start else { return };
    if r.qa92.reset { return; }
    r.qa92.arm = None;
    let f = rot * Vec3::Z;
    let fwd = Vec3::new(f.x, 0., f.z).normalize_or(Vec3::Z);
    let right = Vec3::Y.cross(fwd).normalize_or(Vec3::X);
    let v = kmh / 3.6;
    let front = c.center.z + c.half.z;
    let d = front + v * 1.4 + 1.5;
    let spot = pos + fwd * d;
    r.qa92.cruise = Some((v, clock + 1.4 + 1.6));
    r.qa92.brake_until = clock + 1.4 + 1.6 + 2.5;
    r.qa92.pin_until = clock + 1.4 + 1.5;
    r.qa92.spot = Some((spot, fwd, clock + 7.0));
    let busy: Vec<String> = r.bodies.keys().cloned().collect();
    let mut cand: Vec<(String, f32)> = crate::sr2_combat::targets70().into_iter().filter(|(n, _, _)| !busy.contains(n) && !crate::sr2_combat::state66(n).is_some_and(|s| s.1)).map(|(n, p, _)| (n, p.distance(spot))).filter(|x| x.1 < 150.).collect();
    cand.sort_by(|a, b| a.1.total_cmp(&b.1));
    let lats = [(-0.7f32, 0.0f32), (0.5, 1.2), (-0.1, 2.6)];
    r.qa92.pins.clear();
    for ((n, _), (lx, lz)) in cand.into_iter().zip(lats) {
        let mut p = spot + right * lx + fwd * lz;
        if let Some(h) = phys.raycast_static(p + Vec3::Y * 2.0, Vec3::NEG_Y, 5.0) { p.y = h.point.y; }
        let yaw = yaw_of(right);
        crate::sr2_combat::add(&n, p, yaw, false, "");
        crate::sr2_combat::go_idle(&n);
        r.qa92.pins.push((n, p, yaw));
    }
    log::info!("rag92 QA {t} s: {kmh} km/h test, car back to {pos:.1?}, spot {spot:.1?} ({d:.1} m ahead), pinned {:?}", r.qa92.pins.iter().map(|p| p.0.as_str()).collect::<Vec<_>>());
}

/// sr2_traffic77 Role::Player (QA only, after the controls): restore the car pose / hold the QA cruise speed / brake.
/// `lane(p)` = nearest retail road lane (point on it, flat direction): the first test snaps the car onto it (straight road ahead).
pub(crate) fn qa_cruise92(physics: &mut sr_physics::PhysicsWorld, id: sr_physics::VehicleId, lane: &dyn Fn(Vec3) -> Option<(Vec3, Vec3)>) {
    if !on92() || std::env::var("STILWATER_RAG92_QA").is_err() { return; }
    let first = with(|r| r.qa92.reset && r.qa92.start.is_none());
    if first && let Some(x) = physics.vehicle(id) {
        let p = x.sim.position;
        let off = physics.raycast_static(p + Vec3::Y * 1.0, Vec3::NEG_Y, 4.0).map_or(0.6, |h| p.y - h.point.y);
        let (q, dir) = lane(p).unwrap_or((p, Vec3::new(x.sim.forward().x, 0., x.sim.forward().z).normalize_or(Vec3::Z)));
        let a = Vec3::new(q.x, 0., q.z);
        let on = a + dir * Vec3::new(p.x - q.x, 0., p.z - q.z).dot(dir);
        let gy = physics.raycast_static(Vec3::new(on.x, q.y + 2.0, on.z), Vec3::NEG_Y, 6.0).map_or(q.y, |h| h.point.y);
        let start = (Vec3::new(on.x, gy + off, on.z), Quat::from_rotation_y(yaw_of(dir)));
        log::info!("rag92 QA: start pose on the road lane {:.1?} dir {dir:.2?} (car was at {p:.1?})", start.0);
        with(|r| r.qa92.start = Some(start));
    }
    let (reset, cruise, brake) = with(|r| {
        let q = &mut r.qa92;
        let reset = if std::mem::take(&mut q.reset) { q.start } else { None };
        (reset, q.cruise.filter(|c| r.clock < c.1).map(|c| c.0), r.clock < q.brake_until)
    });
    if (reset.is_some() || cruise.is_some()) && let Some((p0, q0)) = with(|r| r.qa92.start) {
        // QA: other cars on the test road (start .. 70 m ahead, 5 m either side) are moved far away (traffic despawns them)
        let f = q0 * Vec3::Z;
        let others: Vec<sr_physics::VehicleId> = physics.vehicle_ids().filter(|o| *o != id).filter(|o| physics.vehicle(*o).is_some_and(|v| { let d = v.sim.position - p0; let a = d.dot(f); let l = (d - f * a).length(); a > -12. && a < 70. && l < 5.5 })).collect();
        for o in others { if let Some(v) = physics.vehicle_mut(o) { log::info!("rag92 QA: car on the test road moved away"); v.sim.position += Vec3::new(600., 0., 600.); v.sim.velocity = Vec3::ZERO; } }
    }
    let Some(x) = physics.vehicle_mut(id) else { return };
    if let Some((p, q)) = reset { x.sim.position = p; x.sim.rotation = q; x.sim.angular_velocity = Vec3::ZERO; x.asleep = false; x.frozen = false; }
    if let Some(v) = cruise {
        x.asleep = false; // a parked car sleeps (step skipped) until woken
        let f = x.sim.forward();
        let f = Vec3::new(f.x, 0., f.z).normalize_or_zero();
        x.sim.velocity = f * v + Vec3::Y * x.sim.velocity.y.min(0.);
        x.sim.angular_velocity = Vec3::new(x.sim.angular_velocity.x, 0., x.sim.angular_velocity.z);
    } else if brake {
        x.sim.velocity *= 0.94;
    }
}

/// sr2_map camera (QA only): STILWATER_RAG92_QA_EYE="right up fwd" = fixed eye at the QA hit spot (spot frame), looking along the path.
pub(crate) fn qa_eye92() -> Option<(Vec3, Vec3)> {
    let e = std::env::var("STILWATER_RAG92_QA_EYE").ok()?;
    let v: Vec<f32> = e.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    if v.len() < 3 { return None; }
    with(|r| {
        let (spot, fwd, until) = r.qa92.spot?;
        if r.clock > until { return None; }
        let right = Vec3::Y.cross(fwd).normalize_or(Vec3::X);
        Some((spot + right * v[0] + Vec3::Y * v[1] + fwd * v[2], spot + fwd * 3.0 + Vec3::Y * 0.7))
    })
}
