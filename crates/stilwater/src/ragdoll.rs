// SPDX-License-Identifier: Apache-2.0
//! rag23: physics ragdolls for knocked-down / run-over / killed peds.
//!
//! USER s23: "in the original game, if you sucker punch an NPC they just get dropped to
//! the ground in a RAGDOLL state". Retail SR1 runs a Havok ragdoll on the ped (knockdown
//! native 0x824497F0, `Ragdoll_Force` weapon field; incoming/s23-ragdoll_retail). The
//! retail body recipe (shapes / masses / limits) was NOT recovered, so the values below are
//! engine defaults for an adult human (~77 kg), not retail data.
//!
//! Flow (npc23 hook, COORD23 02:34Z): `Peds::hit` puts a ped into its ragdoll state and
//! queues a [`crate::peds::RagdollStart`] (pose shown at the hit + world impulse). Each
//! frame [`Ragdolls::frame`] builds bodies for new starts in the player's `PhysicsWorld`
//! (so they land on the streamed city collision), steps them (fixed 1/60 s), and hands the
//! world bone matrices back with `Peds::ragdoll_pose`. Once the body is at rest,
//! `Peds::ragdoll_settled` re-roots the ped and blends into the retail get-up clip
//! (GML1_FL_BK/FR_Getup) - or leaves a killed ped lying where it fell.
//!
//! Bodies (12): pelvis, lower + upper spine, head, upper arms, forearms (+hands), thighs,
//! calves (+feet). Every other bone rides its nearest simulated ancestor (fingers, hair,
//! coat flaps, Root/Spine ride the pelvis). Knees + elbows are one-way hinges, the rest
//! cone-limited ball joints. Ragdoll colliders never touch each other, the player or cars'
//! queries (sr-physics groups / exclude_dynamic).
//!
//! STILWATER_RAGDOLL=0 = off (old clip knockdown). rag24: default ON; ragdolls live in their own
//! small physics world with a raycast collision patch (see `Ragdolls::world`).

use glam::{Mat4, Quat, Vec3};
use sr_physics::{PhysicsWorld, RagBody, RagJoint, RagJointKind, RagdollId};

/// Most ragdolls at once; a new one settles the oldest (perf budget <= 0.5 ms for 4).
const MAX_ACTIVE: usize = 6;
/// Rest test: every body slower than this (m/s, rad/s) for `STILL_SECONDS`.
const STILL_LIN: f32 = 0.35;
const STILL_ANG: f32 = 1.2;
const STILL_SECONDS: f32 = 0.35;
/// Lie at least this long before getting up (retail-like limp beat), at most `MAX_SECONDS`.
const MIN_SECONDS: f32 = 1.4;
const MAX_SECONDS: f32 = 6.0;

/// npc103: build_rig is building an SR2 rag91 death ragdoll (elbow limits relative to the straight arm).
static LIMP103: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_RAGDOLL").map_or(true, |v| v.trim() != "0")) // rag24: DEFAULT ON (verify strips out/rag24/sheet_[abcd]2402.jpg: 0 blow-ups, step 0.2 ms); STILWATER_RAGDOLL=0 = off
}

/// feedback55: RAG55 (playtester: "ragdolls should feel like SR1's"). Retail data used: weapons.xtbl
/// Ragdoll_Force_Shoot per weapon (mac10/tec9 60, ak47 90, m16 120, glock 150, deagle 250, magnum 300,
/// pump 450, spas12/12-gauge/sniper 600) applied as an impulse on the ~77 kg body (dv = force / 77 m/s,
/// unit GUESSED: retail Havok impulse in kg*m/s) instead of a flat 2 m/s for every gun. Limper bodies
/// (angular damping 0.8 -> RAG55_ANG_DAMP, spine / neck limits x1.4) are GUESSED looks (no retail ragdoll recipe recovered). STILWATER_RAG55=0 = old.
pub(crate) fn rag55_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_RAG55").map_or(true, |v| v.trim() != "0"))
}
/// phys130 RAGCOL130 (#166 #155 USER s129 'bodies thrown THROUGH objects or STUCK inside them', dead gang member half inside a
/// container wall): the ragdoll collides with the REAL local static triangles + prop boxes (crates, barrels, fence panels) instead
/// of a raycast ground grid + 32 wall boxes (walls between the pelvis and the shifted patch centre, rails, crates were missed);
/// a start pose with limbs through a wall is pushed out first; soft CCD 0.25 m (GUESSED) on the bodies. =0 old.
/// phys131 JIT131 (#155 USER s129 'dead gang members started tweaking'): a ragdoll whose pelvis has moved < 8 cm (GUESSED) over a
/// 0.4 s window after `min_t` is at rest even when the speed test (lin < 0.35 m/s, ang < 1.2 rad/s) never passes: a body wedged
/// against a wall / crate / rail jitters in place (contacts fight the joints) and used to shake until the 6 s cap. =0 old.
/// phys131: JIT131 only after 2 s (normal falls rest by 1.4-4.2 s on the speed test, tss02 run world12 14320 VERIFIED log; 2 s GUESSED).
pub(crate) const JIT131_MIN_T: f32 = 2.0;
pub(crate) fn jit131_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let v = std::env::var("STILWATER_JIT131").map_or(true, |v| v.trim() != "0"); log::info!("phys131: JIT131 {}", if v { "ON (jittering ragdolls come to rest)" } else { "OFF" }); v })
}
/// phys131 JIT131: rest-window test, true = at rest. `anchor` = (pelvis, t) at the window start.
pub(crate) fn jit131_rest(anchor: &mut Option<(Vec3, f32)>, pel: Vec3, t: f32, min_t: f32) -> bool {
    if !jit131_on() { return false; }
    match *anchor {
        Some((p, t0)) if t - t0 >= 0.4 => { *anchor = Some((pel, t)); t >= min_t && (pel - p).length() < 0.08 }
        Some(_) => false,
        None => { *anchor = Some((pel, t)); false }
    }
}
/// phys131 PROPBOX131 (#155 #166, LOOKED world12 14322 w22_new: with RAGCOL130 a body shot against a dock crate still sank INTO it):
/// prop obstacle boxes go into the ragdoll world as solid cuboids (contacts push a limb out) instead of 12 hollow triangles. =0 old.
pub(crate) fn propbox131_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let v = std::env::var("STILWATER_PROPBOX131").map_or(true, |v| v.trim() != "0"); log::info!("phys131: PROPBOX131 {}", if v { "ON (solid prop boxes for ragdolls)" } else { "OFF" }); v })
}
pub(crate) fn ragcol130_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let v = std::env::var("STILWATER_RAGCOL130").map_or(true, |v| v.trim() != "0"); log::info!("phys130: RAGCOL130 {}", if v { "ON (ragdolls vs real local triangles + prop boxes)" } else { "OFF (old raycast patch)" }); v })
}
/// phys130: prop obstacle ids (props_dyn::ID_BASE) - traffic car boxes below it are not copied into the ragdoll patch.
const PROP_ID_MIN130: u32 = 0xC000_0000;
const RAGCOL130_MAX_TRIS: usize = 6000;
const RAG55_BODY_KG: f32 = 77.0;
const RAG55_ANG_DAMP: f32 = 0.3;
/// feedback55: Ragdoll_Force_Shoot of the last bullet that hit a ped (f32 bits), set by combat.rs.
static SHOT_FORCE55: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub(crate) fn shot_force55(force: f32) {
    SHOT_FORCE55.store(force.max(0.0).to_bits(), std::sync::atomic::Ordering::Relaxed);
}

/// polish57: STILWATER_EXPLRAG57 (default ON, =0 old) - grenade / RPG / car blast ragdolls get the retail blast push.
/// Retail data: weapons.xtbl <Explosion> (grenade -> 'Grenade', rpg -> 'RPG', pipebomb -> 'Pipe bomb'), explosions.xtbl
/// Impulse 20000 (Radius 5) with the engine's linear falloff (ExplosionProfile::packet_at: impulse * (1 - d / R), from the
/// blast point to the body centre). Applied like RAG55 (dv = impulse / 77 kg, unit GUESSED) along the blast direction with
/// 45-60 % of it upward, capped at EXPL57_DV (the old patch / launch limit). Old: explosion kills reached the
/// ragdoll as a 2 m/s 'bullet' shove away from the PLAYER (not from the blast).
pub(crate) fn explrag57_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_EXPLRAG57").map_or(true, |v| v.trim() != "0"))
}
const EXPL57_DV: f32 = 9.0;
const EXPL57_UP_MAX: f32 = 4.5;
/// polish57: (ped id, blast impulse vector) waiting for that ped's ragdoll start.
static BLAST57: std::sync::Mutex<Vec<(u64, Vec3)>> = std::sync::Mutex::new(Vec::new());
/// polish57: combat.rs hook - an explosion damage event on ped `target` turns its Peds::hit into an Explosion hit
/// along the blast and stores the retail impulse for the ragdoll.
pub(crate) fn blast_hit57(target: u64, packet: &sr_gameplay::DamagePacket, h: &mut crate::ped_react::PedHit) {
    if !explrag57_on() || packet.kind != sr_gameplay::DamageKind::Explosion || !packet.impulse.is_finite() { return; }
    h.kind = crate::ped_react::PedHitKind::Explosion;
    let d = Vec3::new(packet.impulse.x, 0.0, packet.impulse.z).normalize_or_zero();
    if d != Vec3::ZERO { h.dir = d; }
    let mut b = BLAST57.lock().unwrap_or_else(|e| e.into_inner());
    b.retain(|(id, _)| *id != target);
    if b.len() > 64 { b.remove(0); }
    b.push((target, packet.impulse));
    log::info!("polish57 explrag: ped {target} blast impulse {:.0} (dir {d:.2?})", packet.impulse.length());
}

struct Active {
    ped: u64,
    id: RagdollId,
    /// Per rig bone: (body index, bone frame relative to that body frame).
    ride: Vec<(usize, Mat4)>,
    t: f32,
    still: f32,
    killed: bool,
    logged_land: bool,
    /// rag24: name of this ragdoll's local collision patch in the ragdoll world + its centre.
    patch: String,
    centre: Vec3,
    half: f32,
    /// feedback55: pelvis at the start + fastest body spin seen (RAG55 metrics).
    start55: Vec3,
    peak_ang55: f32,
    /// phys131 JIT131: pelvis + time at the start of the current rest window
    anchor131: Option<(Vec3, f32)>,
    /// phys142 RAGEDGE142: patch regrows done, last pelvis, patch bottom height, ground fixes done.
    regrow142: u32,
    prev142: Vec3,
    ylo142: f32,
    lift142: u32,
    /// corpse188: bones for the wall test + last pelvis on the free side.
    bones188: Vec<crate::corpse188::Bone>,
    home188: Vec3,
    /// corpse188: ground height where he stood.
    floor188: f32,
}

#[derive(Default)]
pub(crate) struct Ragdolls {
    started: bool,
    active: Vec<Active>,
    built: u64,
    failed: u64,
    /// Seconds since the last stats line.
    log_t: f32,
    /// rag24: SEPARATE tiny physics world for the ragdolls. The s23 ragdolls lived in the
    /// player's city world: every step solved them against the whole streamed trimesh set and
    /// traffic's per-frame sync (1e-4 s steps) warm-started their contacts/joints with huge
    /// impulses = the 130 -> 8278 ms freeze spiral / instant blow-ups. Now each ragdoll gets a
    /// small collision patch (ground grid + wall boxes) sampled from the city by raycasts.
    world: PhysicsWorld,
    /// rag24: slow-step aborts (a substep > 3 ms drops every ragdoll to the clip knockdown).
    aborted: u64,
    /// rag24: STILWATER_RAGTEST clock + hits done.
    test_t: f32,
    test_n: u32,
    /// rag24: consecutive frames with a slow substep.
    slow: u32,
    /// death33: the dead player's ragdoll (same ragdoll world, stepped with the peds' ones).
    player: Option<Active>,
    /// bike53: keyed extra ragdolls (traffic motorbike riders thrown off), same world, stepped with the rest.
    extra: Vec<(u64, Active)>,
    /// rag92: collision patch override (centre, half size) for the next build (car hits throw bodies far).
    patch92: Option<(Vec3, f32)>,
    /// car141 CARBODY141: car-local tyre bottom height (lowest wheel mount.y - radius, set by app before car140) + the car's state while it is in this world.
    pub(crate) ground141: Option<f32>,
    car141: Option<(Vec3, Quat, Vec3, f32)>,
    diag141_t: f32,
    diagcar141: Option<(Vec3, Quat, Vec3, f32)>,
    boxes141: Vec<(Vec3, Vec3)>,
    /// car141 CARBODY141: NPC traffic car ids currently in this world as kinematic bodies.
    traffic141: Vec<u32>,
    /// car141b CORPSE141: every moving car this frame (pos, rot, vel, car-local box centre, half) - player's car + AI traffic.
    cars141b: Vec<(Vec3, Quat, Vec3, Vec3, Vec3)>,
    /// world147 RAGCARS147 (#247): physics vehicles (parked, mission, police, wrecks) currently in this world as kinematic bodies.
    cars147: Vec<usize>,
    /// world147: STILWATER_RAGTEST147 test clock, hits done, current (ped, vehicle, time since hit).
    test147: (f32, u32, Option<(u64, usize, f32)>),
    /// life150 FLOAT150 (#223): check clock, re-drops done per corpse.
    float150: (f32, std::collections::HashMap<u64, u32>),
    /// life150 ABORT150: consecutive frames with a substep > 8 ms.
    hard150: u32,
    /// life150: diag clock + last pelvis per ragdoll (STILWATER_RAGDIAG150=1).
    diag150: (f32, std::collections::HashMap<u64, Vec3>),
    /// car141b CORPSE141: corpses re-ragdolled (log).
    corpse141b: u64,
}

/// world147 RAGCARS147 (#247): vehicles near a ragdoll's predicted path become ragdoll-world bodies. =0 old.
pub(crate) fn ragcars147_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_RAGCARS147").map_or(true, |v| v.trim() != "0"))
}

/// life150 FLOAT150 (#223 'ragdolls freeze in the air'): a dead body is POSED (no physics) once it rests. When it rested on something
/// that later goes away (roof / hood of a parked, police or traffic car that drives off or is rammed, a crate that is knocked over),
/// or was settled early while still falling (7th ragdoll -> the oldest one was settled wherever it was), it hung in the air for good.
/// Now (1) a settled corpse with nothing (ground, car, prop) within 0.75 m under its pelvis (5 rays, checked 3x/s, ground must
/// exist below) becomes a ragdoll again and falls (at most 4 times per body), (2) the 7th ragdoll settles the body that lies
/// still longest, not simply the oldest. Distances GUESSED. STILWATER_FLOAT150=0 = old.
pub(crate) fn float150_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FLOAT150").map_or(true, |v| v.trim() != "0"))
}

/// life150 FLOAT150: nothing at all under this pelvis within 0.75 m although there is ground further down.
fn floating150(phys: &PhysicsWorld, pel: Vec3) -> bool {
    if !pel.is_finite() { return false; }
    let from = pel + Vec3::Y * 0.15;
    for o in [Vec3::ZERO, Vec3::new(0.25, 0.0, 0.0), Vec3::new(-0.25, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.25), Vec3::new(0.0, 0.0, -0.25)] {
        if phys.raycast(from + o, Vec3::NEG_Y, 0.9).is_some() { return false; }
    }
    phys.raycast_static(from, Vec3::NEG_Y, 60.0).is_some()
}

/// world147: smallest distance from `p` to any of the segments.
fn path_dist147(paths: &[(Vec3, Vec3)], p: Vec3) -> f32 {
    paths.iter().map(|(a, b)| {
        let ab = *b - *a;
        let t = if ab.length_squared() > 1e-6 { ((p - *a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
        (*a + ab * t - p).length()
    }).fold(f32::MAX, f32::min)
}

/// car141b CORPSE141 (#201 USER s141 'they should still have a collider when they are in that state'): a dead body that has come
/// to rest (posed corpse, no physics body) is turned back into a ragdoll when a moving car (player's or AI traffic, > 1.5 m/s)
/// reaches it, so the car pushes / drives over it instead of passing through. STILWATER_CORPSE141=0 = old.
pub(crate) fn corpse141_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CORPSE141").map_or(true, |v| v.trim() != "0"))
}

/// death33: ragdoll id used for the player body.
const PLAYER_RAG_ID: u64 = u64::MAX - 33;

/// rag24: a single substep this slow aborts at once.
const ABORT_HARD_MS: f32 = 8.0;
/// rag24: launch speed cap per body (a 16 m/s car flung the body 6 m up and away in 0.5 s).
const LAUNCH_MAX: f32 = 9.0;

/// rag24: a ragdoll substep slower than this = abort to the clip knockdown (never a hitch).
const ABORT_SUB_MS: f32 = 3.0;
/// rag24: collision patch half size / grid cell (m).
const PATCH_HALF: f32 = 3.5;
const PATCH_CELL: f32 = 0.5;

/// phys142 RAGEDGE142 (#223 USER s141 'ragdolls freeze in mid-air / clip into objects / fall through the ground'). USER log
/// c141_2 VERIFIED: car-hit bodies (pushed by the CARBODY141 car box) travelled 12-14 m in 0.4-0.7 s, left their local
/// collision patch and were 'settled' on the spot = frozen in the air (drop -1.46 m = 1.5 m ABOVE the start), then CORPSE141
/// re-ragdolled them when the car arrived (ped 1630 five times). New: (1) a body nearing its patch edge / bottom gets a new
/// patch round the pelvis + 0.4 s of its travel (<= 10 regrows), so it keeps colliding; (2) ground fail-safe: a pelvis found
/// under the city ground (static surface right above it, nothing below) is lifted back on top, downward speed cleared;
/// (3) no 'settle' while airborne (no ground within 0.8 m under the pelvis) for up to 3 s past MAX_SECONDS.
/// STILWATER_RAGEDGE142=0 = old.
pub(crate) fn ragedge142_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_RAGEDGE142").map_or(true, |v| v.trim() != "0"))
}
const REGROW142_MAX: u32 = 10;
/// life150 UNDER150 (#223 'ragdolls fall straight through the ground'): the car boxes in the ragdoll world reached down to 0.12 m over the
/// road everywhere, a lying body is 0.28 m thick: a car that rolled onto a body pressed it THROUGH the road (15301 log, traffic car over a
/// corpse: limbs 0.45 m, pelvis 0.16 m under the ground). Now the underside is 0.36 m up (GUESSED sill height + body), only a 0.3 m thick
/// lip at the front and the rear bumper still reaches 0.12 m (pushes lying bodies). And a limb found under the ground is lifted out
/// (edge142). STILWATER_UNDER150=0 = old.
pub(crate) fn under150_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_UNDER150").map_or(true, |v| v.trim() != "0"))
}
/// life150 UNDER150: `boxes[0]` = the hood box reaching down to 0.12 m -> raised underside + front / rear lips.
fn lips150(boxes: &[(Vec3, Vec3); 2]) -> Vec<(Vec3, Vec3)> {
    let mut out = boxes.to_vec();
    let (c, e) = boxes[0];
    let (lo, hi) = (c.y - e.y, c.y + e.y);
    let mid = lo + 0.24;
    if !under150_on() || mid > hi - 0.2 || e.z < 0.8 { return out; }
    out[0] = (Vec3::new(c.x, (mid + hi) * 0.5, c.z), Vec3::new(e.x, (hi - mid) * 0.5, e.z));
    for s in [1.0f32, -1.0] { out.push((Vec3::new(c.x, (lo + mid) * 0.5 + 0.02, c.z + s * (e.z - 0.15)), Vec3::new(e.x * 0.95, 0.14, 0.15))); }
    out
}
/// phys142 RAGEDGE142: patch regrow + ground fail-safe for one body (pelvis `pel` this frame). Returns true if airborne.
fn edge142(rw: &mut PhysicsWorld, phys: &PhysicsWorld, a: &mut Active, pel: Vec3, dt: f32, who: u64) -> bool {
    let dt = dt.clamp(1e-3, 0.1);
    let vel = (pel - a.prev142) / dt;
    a.prev142 = pel;
    let dxz = (pel - a.centre).with_y(0.0).length();
    if ragcol130_on() && a.regrow142 < REGROW142_MAX && (dxz > a.half - 1.3 || pel.y < a.ylo142 + 0.8) {
        let mut lead = Vec3::new(vel.x, 0.0, vel.z) * 0.4;
        if !lead.is_finite() { lead = Vec3::ZERO; }
        if lead.length() > 4.0 { lead = lead.normalize() * 4.0; }
        let c = pel + lead;
        let h = a.half.clamp(5.0, 9.0);
        if let Some((v, t)) = phys.ragdoll_patch130(c, h, pel.y - 3.0, pel.y + 3.0, PROP_ID_MIN130, RAGCOL130_MAX_TRIS) {
            rw.remove_static(&a.patch);
            if rw.add_static_mesh(&a.patch, &v, &t).is_ok() {
                if propbox131_on() {
                    let bx = phys.ragdoll_prop_boxes131(c, h, pel.y - 3.0, pel.y + 3.0, PROP_ID_MIN130);
                    for (k, (bc, q, e)) in bx.iter().enumerate() { rw.add_static_box131(&a.patch, k, *bc, *q, *e); }
                }
                a.regrow142 += 1;
                log::info!("ragedge142: ped {who} t {:.2} pelvis {:.2?} speed {:.1} m/s off {:.1} of {:.1} m -> patch regrown #{} ({} tris) centre {:.2?} half {:.1}", a.t, pel, vel.length(), dxz, a.half, a.regrow142, t.len(), c, h);
                a.centre = c; a.half = h; a.ylo142 = pel.y - 3.0;
            }
        }
    }
    let below = phys.raycast_static(pel + Vec3::Y * 0.1, Vec3::NEG_Y, 0.8);
    if below.is_none() && a.t > 0.1 && a.lift142 < 6 {
        // under the ground? a static surface just above the pelvis and nothing under it
        if let Some(top) = phys.raycast_static(pel + Vec3::Y * 2.0, Vec3::NEG_Y, 2.0).filter(|h| h.normal.y > 0.6 && h.point.y > pel.y + 0.05 && !crate::corpse188::overhang(phys, pel, h.point.y, a.floor188)) {
            let up = top.point.y + 0.2 - pel.y;
            rw.ragdoll_shift142(a.id, Vec3::Y * up, true);
            a.lift142 += 1;
            a.prev142 = pel + Vec3::Y * up;
            log::info!("ragedge142: ped {who} t {:.2} pelvis {:.2?} UNDER the ground ({:.2}) -> lifted {up:.2} m", a.t, pel, top.point.y);
            return false;
        }
    }
    if under150_on() && let Some(g) = below && let Some(poses) = rw.ragdoll_poses(a.id) {
        // life150 UNDER150: limbs pressed through the ground (two-sided mesh: they stay stuck below) come back on top
        for (i, (p, _)) in poses.iter().enumerate().skip(1) {
            if p.y > g.point.y - 0.02 { continue; }
            if let Some(top) = phys.raycast_static(*p + Vec3::Y * 0.5, Vec3::NEG_Y, 0.5).filter(|h| h.normal.y > 0.6 && h.point.y > p.y + 0.02 && !crate::corpse188::overhang(phys, *p, h.point.y, a.floor188)) {
                rw.ragdoll_body_lift150(a.id, i, top.point.y + 0.06 - p.y);
                static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if n < 40 || n % 200 == 0 { log::info!("under150: ped {who} body {i} {:.2} m under the ground -> lifted (total {})", top.point.y - p.y, n + 1); }
            }
        }
    }
    below.is_none()
}

/// corpse188: the free side at the start = where the body stood (pelvis height, at least waist height for the test).
fn home188(model: Mat4, pelvis: Vec3) -> Vec3 {
    let b = model.w_axis;
    Vec3::new(b.x, pelvis.y.max(b.y + 0.5), b.z)
}

/// Mirror between rig space and the mesh (npc23 `rag_world`: world = model * S * global).
fn mirror() -> Mat4 {
    Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0))
}

/// The bones a body hangs on, by retail rig name (pc.rig and all ped rigs).
struct Skel {
    pelvis: usize,
    spine1: usize,
    spine2: usize,
    neck: usize,
    head: usize,
    arm: [usize; 2],
    fore: [usize; 2],
    fore1: [usize; 2],
    hand: [usize; 2],
    thigh: [usize; 2],
    calf: [usize; 2],
    foot: [usize; 2],
    toe: [usize; 2],
}

impl Skel {
    fn find(rig: &sr_anim::Rig) -> Option<Self> {
        let f = |n: &str| rig.find(n);
        let lr = |n: &str| Some([f(&format!("L-{n}"))?, f(&format!("R-{n}"))?]);
        Some(Self {
            pelvis: f("Pelvis")?,
            spine1: f("Spine1")?,
            spine2: f("Spine2")?,
            neck: f("Neck")?,
            head: f("Head")?,
            arm: lr("UpperArmTwist1")?,
            fore: lr("ForeTwist")?,
            fore1: lr("ForeTwist1").or_else(|| lr("ForeTwist"))?,
            hand: lr("Hand")?,
            thigh: lr("Thigh")?,
            calf: lr("Calf")?,
            foot: lr("Foot")?,
            toe: lr("Toe0").or_else(|| lr("Foot"))?,
        })
    }
}

/// Body spec before placement: bone, mass, capsules (bone frame, proper/mirrored space).
struct Spec {
    bone: usize,
    mass: f32,
    caps: Vec<(Vec3, Vec3, f32)>,
}

fn seg(a: Vec3, b: Vec3, r: f32) -> (Vec3, Vec3, f32) {
    // Pull the ends in by half a radius so limbs do not poke through the floor at rest.
    let d = (b - a).normalize_or_zero();
    (a + d * r * 0.5, b - d * r * 0.5, r)
}

impl Ragdolls {
    /// One frame: build new ragdolls, step, hand poses to the peds, settle.
    /// car140 CARBODY140 (#201a USER s139 'the car drives straight THROUGH police officers although they ragdoll', 'nobody reacts'):
    /// the SR1 ragdoll world had no body for the player's car (the SR2 rag92 kinematic car only lived in sr2_rag91's own world),
    /// so every car-hit ragdoll (mission actors, foot cops, ambient peds, death ragdolls) was passed straight through by the car
    /// and could not leave faster than RAG_MAX_LIN 14 m/s. Now, as rag92: the player's car = a kinematic hood + cab box pair in
    /// this world while it moves faster than 5 mph (SR2 rag92 NPC knock speed, a parked car never shoves bodies), body clamp
    /// 32 m/s meanwhile. `car` = (pos, rot, vel, angvel, chassis centre, chassis half). STILWATER_CARBODY140=0 = old.
    pub(crate) fn car140(&mut self, car: Option<(Vec3, glam::Quat, Vec3, Vec3, Vec3, Vec3)>) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        static IN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        use std::sync::atomic::Ordering::Relaxed;
        self.diagcar141 = car.map(|c| (c.0, c.1, c.2, 0.0)); // car141 diag: the car whatever the switches
        self.cars141b.clear(); // car141b CORPSE141: rebuilt here (player's car) + traffic141 (AI cars) every frame
        if let Some((p, q, v, _, cc, h)) = car && Vec3::new(v.x, 0.0, v.z).length() > 1.5 { self.cars141b.push((p, q, v, cc, h)); } // car141b
        if !*ON.get_or_init(|| std::env::var("STILWATER_CARBODY140").map_or(true, |v| v.trim() != "0")) { return; }
        const ID140: u32 = 140;
        /* car141 CARBODY141 (USER s141 'as soon as they ragdoll I drive directly through them, they should still have a collider'):
           13656 LOOKED old == new - the car box only existed above 5 mph (braking onto / creeping over a body = through it) and its
           bottom sat ~0.35 m over the road (chassis box), so a lying body passed under the hood. Now: in the world from 0.3 m/s, the
           hood box reaches down to 0.12 m over the ground (GUESSED sill height), bodies near the car do not settle (see frame). */
        let on141 = { static ON141: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON141.get_or_init(|| std::env::var("STILWATER_CARBODY141").map_or(true, |v| v.trim() != "0")) };
        let min_v = if on141 { 0.3 } else { 5.0 * 0.44704 };
        self.car141 = None;
        let stay141 = on141 && IN.load(Relaxed); /* car141: once in, the driven car stays a body at any speed (13701: in/out flicker at 0.3 m/s re-made the boxes every frame) */
        match car.filter(|c| stay141 || Vec3::new(c.2.x, 0.0, c.2.z).length() > min_v) {
            Some((pos, rot, vel, ang, cc, h)) => {
                if on141 { self.car141 = Some((pos, rot, vel, h.z.max(h.x))); }
                let bottom0 = cc.y - h.y;
                let bottom = match (on141, self.ground141) { (true, Some(g)) if g.is_finite() => bottom0.min((g + 0.12).max(bottom0 - 0.6)), _ => bottom0 };
                if on141 && !IN.load(Relaxed) { log::info!("carbody141: car box bottom {bottom:.2} (chassis {bottom0:.2}) tyre bottom {:?} (car local)", self.ground141); }
                let hood = (2.0 * h.y * 0.55).max(0.45); /* rag92 HOOD_K92 0.55 */
                let cab = (2.0 * h.y - hood).max(0.2);
                /* car141 v3: only the hood box's BOTTOM moves down (13702 v2 also lowered its top 0.18 m = bodies thrown onto the hood sank into it) */
                let hood_top = bottom0 + hood;
                let boxes = [(Vec3::new(cc.x, 0.5 * (bottom + hood_top), cc.z), Vec3::new(h.x, 0.5 * (hood_top - bottom), h.z)),
                    (Vec3::new(cc.x, hood_top + cab * 0.5, cc.z - 0.15 * h.z), Vec3::new(h.x * 0.92, cab * 0.5, h.z * 0.5))];
                self.boxes141 = boxes.to_vec();
                if !IN.swap(true, Relaxed) { self.world.set_rag_max_lin92(32.0); log::info!("carbody140: player's car in the ragdoll world (centre {cc:.2?} half {h:.2?})"); }
                self.world.rag_car92(ID140, &lips150(&boxes), pos, rot, vel, if ang.is_finite() { ang.clamp_length_max(4.0) } else { Vec3::ZERO });
            }
            None => if IN.swap(false, Relaxed) { self.world.rag_car_remove92(ID140); self.world.set_rag_max_lin92(0.0); log::info!("carbody140: player's car left the ragdoll world"); },
        }
    }

    /// car141 CARBODY141 (USER s141 ragdolls must stay solid vs the car - NPC traffic cars too): AI traffic cars within 12 m
    /// of a live ragdoll (at most 6) are kinematic boxes in this world (mesh bbox, hood box from 0.12 m over the tyre bottom
    /// + cab box), so bodies thrown in front of / lying under them are pushed instead of passed through. None near = removed.
    pub(crate) fn traffic141(&mut self, cars: &[stilwater_traffic2::TrafficCar]) {
        static ON141: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON141.get_or_init(|| std::env::var("STILWATER_CARBODY141").map_or(true, |v| v.trim() != "0")) { return; }
        if corpse141_on() { for c in cars.iter().filter(|c| !c.hijacked && c.sim.position.is_finite() && Vec3::new(c.sim.velocity.x, 0.0, c.sim.velocity.z).length() > 1.5) { // car141b CORPSE141: AI cars for the corpse test
            let (mn, mx) = (c.model.bbox_min, c.model.bbox_max);
            if (mn + mx).is_finite() && (mx - mn).min_element() > 0.1 { self.cars141b.push((c.sim.position, c.sim.rotation, c.sim.velocity, (mn + mx) * 0.5, (mx - mn) * 0.5)); }
        } }
        let pels: Vec<Vec3> = self.active.iter().map(|a| a.id).chain(self.extra.iter().map(|(_, a)| a.id))
            .filter_map(|id| self.world.ragdoll_poses(id).and_then(|p| p.first().map(|x| x.0))).collect();
        let mut near: Vec<(f32, &stilwater_traffic2::TrafficCar)> = if ragcars147_on() {
            // world147 RAGCARS147 (#247): distance to the ragdoll's PREDICTED path (0.8 s), cap 16 by distance (was 12 m from the pelvis, 6 cars)
            let paths = self.paths147();
            cars.iter().filter(|c| !c.hijacked && c.sim.position.is_finite())
                .filter_map(|c| { let r = 0.5 * (c.model.bbox_max - c.model.bbox_min).length(); let d = path_dist147(&paths, c.sim.position); (d < r + 3.0).then_some((d, c)) }).collect()
        } else {
            cars.iter().filter(|c| !c.hijacked && c.sim.position.is_finite())
            .filter_map(|c| pels.iter().map(|p| (c.sim.position - *p).length()).fold(None, |m: Option<f32>, d| Some(m.map_or(d, |m| m.min(d)))).filter(|d| *d < 12.0).map(|d| (d, c))).collect()
        };
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.truncate(if ragcars147_on() { 16 } else { 6 });
        let ids: Vec<u32> = near.iter().map(|(_, c)| c.id).collect();
        let prev = std::mem::take(&mut self.traffic141);
        for &old in &prev {
            if !ids.contains(&old) { self.world.rag_car_remove92(10_000 + old); log::info!("carbody141: traffic car {old} left the ragdoll world"); }
        }
        for (_, c) in &near {
            let (mn, mx) = (c.model.bbox_min, c.model.bbox_max);
            let (cc, h) = ((mn + mx) * 0.5, (mx - mn) * 0.5);
            if !(cc.is_finite() && h.is_finite()) || h.min_element() <= 0.05 { continue; }
            let bottom = mn.y + 0.12;
            let height = (mx.y - bottom).max(0.4);
            let hood = (height * 0.55).max(0.45).min(height);
            let cab = (height - hood).max(0.2);
            let boxes = [(Vec3::new(cc.x, bottom + hood * 0.5, cc.z), Vec3::new(h.x * 0.95, hood * 0.5, h.z * 0.97)),
                (Vec3::new(cc.x, bottom + hood + cab * 0.5, cc.z - 0.15 * h.z), Vec3::new(h.x * 0.85, cab * 0.5, h.z * 0.5))];
            let ang = c.sim.angular_velocity;
            if !prev.contains(&c.id) { log::info!("carbody141: traffic car {} {} in the ragdoll world (speed {:.1})", c.id, c.resource, c.sim.velocity.length()); }
            self.world.rag_car92(10_000 + c.id, &lips150(&boxes), c.sim.position, c.sim.rotation, c.sim.velocity, if ang.is_finite() { ang.clamp_length_max(4.0) } else { Vec3::ZERO });
            self.traffic141.push(c.id);
        }
    }

    /// world147 RAGCARS147 (#247): every live ragdoll's pelvis + its path over the next 0.8 s (velocity clamped to 32 m/s).
    fn paths147(&self) -> Vec<(Vec3, Vec3)> {
        self.active.iter().map(|a| a.id).chain(self.extra.iter().map(|(_, a)| a.id)).chain(self.player.iter().map(|a| a.id))
            .filter_map(|id| {
                let p = self.world.ragdoll_poses(id).and_then(|p| p.first().map(|x| x.0))?;
                let v = self.world.ragdoll_vel145(id).filter(|v| v.is_finite()).unwrap_or(Vec3::ZERO).clamp_length_max(32.0);
                p.is_finite().then_some((p, p + v * 0.8))
            }).collect()
    }

    /// world147 RAGCARS147 (#247 USER s144 'the ragdoll flies straight THROUGH another car'): only the driven car (CARBODY140) and up
    /// to 6 AI traffic cars within 12 m (CARBODY141) were bodies in the ragdoll world; parked cars, mission / police cars and wrecks
    /// (all physics vehicles) were missing. Now every physics vehicle except the driven one whose bbox comes within 3 m of a ragdoll's
    /// predicted 0.8 s path is a kinematic hood + cab box pair (same shape as CARBODY141, from 0.12 m over the tyre bottom), refreshed
    /// every frame (cap 24 by distance). STILWATER_RAGCARS147=0 = old.
    pub(crate) fn cars147(&mut self, phys: &PhysicsWorld, driven: Option<sr_physics::VehicleId>) {
        if !ragcars147_on() {
            return;
        }
        let paths = self.paths147();
        let mut near: Vec<(f32, usize)> = Vec::new();
        if !paths.is_empty() {
            for id in phys.vehicle_ids() {
                if Some(id) == driven { continue; }
                let Some(v) = phys.vehicle(id) else { continue };
                if !v.sim.position.is_finite() { continue; }
                let d = path_dist147(&paths, v.sim.position);
                if d < v.chassis.half.length() + 3.0 { near.push((d, id.0)); }
            }
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        near.truncate(24);
        let prev = std::mem::take(&mut self.cars147);
        for &old in &prev {
            if !near.iter().any(|n| n.1 == old) { self.world.rag_car_remove92(30_000 + old as u32); }
        }
        for &(_, i) in &near {
            let Some(v) = phys.vehicle(sr_physics::VehicleId(i)) else { continue };
            let (cc, h) = (v.chassis.center, v.chassis.half);
            if !(cc.is_finite() && h.is_finite()) || h.min_element() <= 0.05 { continue; }
            let tyre = v.sim.wheels.iter().map(|w| w.mount.y - w.radius).fold(f32::MAX, f32::min);
            let bottom0 = cc.y - h.y;
            let bottom = if tyre.is_finite() && tyre < 10.0 { bottom0.min((tyre + 0.12).max(bottom0 - 0.6)) } else { bottom0 };
            let top = cc.y + h.y;
            let height = (top - bottom).max(0.4);
            let hood = (height * 0.55).max(0.45).min(height);
            let cab = (height - hood).max(0.2);
            let boxes = [(Vec3::new(cc.x, bottom + hood * 0.5, cc.z), Vec3::new(h.x * 0.95, hood * 0.5, h.z * 0.97)),
                (Vec3::new(cc.x, bottom + hood + cab * 0.5, cc.z - 0.15 * h.z), Vec3::new(h.x * 0.85, cab * 0.5, h.z * 0.5))];
            let ang = v.sim.angular_velocity;
            if !prev.contains(&i) { log::info!("ragcars147: vehicle {i} in the ragdoll world (speed {:.1}, at {:.1?})", v.sim.velocity.length(), v.sim.position); }
            self.world.rag_car92(30_000 + i as u32, &lips150(&boxes), v.sim.position, v.sim.rotation, v.sim.velocity, if ang.is_finite() { ang.clamp_length_max(4.0) } else { Vec3::ZERO });
            self.cars147.push(i);
        }
    }

    /// car141b CORPSE141: velocity of a moving car (player's or AI traffic) whose body box (+0.35 m sides, +0.25 m + 0.06 s of travel
    /// ahead, from 0.8 m under the chassis to its top) holds this corpse pelvis right now. Margins GUESSED.
    pub(crate) fn corpse_hit141(&self, pel: Vec3) -> Option<Vec3> {
        if !corpse141_on() || !pel.is_finite() { return None; }
        self.cars141b.iter().find(|(p, q, v, cc, h)| {
            if (pel - *p).length() > h.length() + 3.0 { return false; }
            let inv = q.inverse();
            let l = inv * (pel - *p) - *cc;
            let lv = inv * *v;
            let lead = 0.25 + lv.z.abs() * 0.06;
            let (zlo, zhi) = if lv.z >= 0.0 { (-h.z - 0.25, h.z + lead) } else { (-h.z - lead, h.z + 0.25) };
            l.x.abs() < h.x + 0.35 && l.z > zlo && l.z < zhi && l.y > -h.y - 0.8 && l.y < h.y
        }).map(|c| c.2)
    }

    /// life150 FLOAT150: a resting mission / police corpse `id` hangs in the air -> true (counted, at most 4 drops per body).
    pub(crate) fn corpse_float150(&mut self, id: u64, phys: &PhysicsWorld, pel: Vec3) -> bool {
        if !float150_on() || self.float150.0 > 0.0 || self.float150.1.get(&id).is_some_and(|n| *n >= 4) || !floating150(phys, pel) { return false; }
        *self.float150.1.entry(id).or_insert(0) += 1;
        log::info!("float150: corpse {id} hangs in the air at {pel:.2?} -> falls again");
        true
    }

    /// car141b CORPSE141: count + log one corpse turned back into a ragdoll.
    pub(crate) fn note_corpse141(&mut self, who: &str, pel: Vec3, v: Vec3) {
        self.corpse141b += 1;
        log::info!("corpse141: {who} corpse at ({:.1},{:.1},{:.1}) hit by a car at {:.1} m/s -> ragdoll again (total {})", pel.x, pel.y, pel.z, v.length(), self.corpse141b);
    }

    /// car141 CARBODY141: a moving player car is on / right at this pelvis (ragdoll must stay a body, no settle / get-up).
    pub(crate) fn car_near141(&self, pel: Vec3) -> bool {
        self.car141.is_some_and(|(cp, _, cv, r)| cv.length() > 0.3 && (pel - cp).length() < r + 1.5)
    }

    /// car141 diag (STILWATER_CARBODY141_DIAG=1): ragdoll body centres inside the player's car (car frame, chassis half extents) 4x/s.
    fn diag141(&mut self, dt: f32) {
        static D: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*D.get_or_init(|| std::env::var("STILWATER_CARBODY141_DIAG").is_ok_and(|v| v.trim() == "1")) { return; }
        self.diag141_t += dt;
        if self.diag141_t < 0.25 { return; }
        let Some((cp, cr, cv, _)) = self.diagcar141 else { return };
        self.diag141_t = 0.0;
        let inv = cr.inverse();
        let ids: Vec<(u64, RagdollId)> = self.active.iter().map(|a| (a.ped, a.id)).chain(self.extra.iter().map(|(k, a)| (*k, a.id))).collect();
        for (ped, id) in ids {
            let Some(poses) = self.world.ragdoll_poses(id) else { continue };
            let loc: Vec<Vec3> = poses.iter().map(|(p, _)| inv * (*p - cp)).collect();
            let inside = loc.iter().filter(|l| l.x.abs() < 0.95 && l.z.abs() < 2.3 && l.y > -0.45 && l.y < 0.6).count();
            /* bodies whose centre is deeper than 0.08 m inside one of the car boxes (= the car really passes through them) */
            let deep = loc.iter().filter(|l| self.boxes141.iter().any(|(c, e)| { let d = (**l - *c).abs() - *e; d.x < -0.08 && d.y < -0.08 && d.z < -0.08 })).count();
            let d = (poses[0].0 - cp).length();
            if d < 6.0 { log::info!("carbody141 DIAG: ped {ped} pelvis {:.2} m from car (local {:.2?}) bodies inside car {inside}/{} in boxes {deep} car speed {:.1}", d, loc[0], loc.len(), cv.length()); }
        }
    }

    pub(crate) fn frame(&mut self, peds: &mut crate::peds::Peds, phys: &mut PhysicsWorld, dt: f32) {
        if !self.started {
            self.started = true;
            /* life150 RAGFRIC150 (#223): painted sheet metal is slippery: with 0.75 friction a body stayed plastered on the front of a fast car
               in mid-air for seconds (USER log s148: 75 m in 6 s). 0.15 GUESSED. STILWATER_RAGFRIC150=0 = old, =x sets it. */
            let fr150 = std::env::var("STILWATER_RAGFRIC150").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.15);
            sr_physics::ragdoll::RAG_CAR_FRICTION150.store(fr150.max(0.0).to_bits(), std::sync::atomic::Ordering::Relaxed);
            peds.set_ragdoll(enabled());
            log::info!("rag23: ragdolls {} (STILWATER_RAGDOLL=0 = off)", if enabled() { "ON" } else { "OFF" });
        }
        self.diag141(dt); // car141
        if corpse141_on() && !self.cars141b.is_empty() { // car141b CORPSE141: ambient corpses a car reaches -> ragdoll again (built below)
            for (id, pel, v) in peds.rerag141(|p| self.corpse_hit141(p)) { self.note_corpse141(&format!("ped {id}"), pel, v); }
        }
        self.float150.0 = if self.float150.0 <= 0.0 { 0.33 } else { self.float150.0 - dt }; // life150 FLOAT150: <= 0 = check this frame
        if float150_on() && self.float150.0 <= 0.0 && self.active.len() < MAX_ACTIVE { // life150 FLOAT150 (#223)
            let mut room = MAX_ACTIVE - self.active.len();
            let cnt = &mut self.float150.1;
            if cnt.len() > 512 { cnt.clear(); }
            let ph: &PhysicsWorld = phys;
            for (id, pel, _) in peds.rerag150(|id, p| {
                if room == 0 || cnt.get(&id).is_some_and(|n| *n >= 4) || !floating150(ph, p) { return None; }
                room -= 1; *cnt.entry(id).or_insert(0) += 1;
                Some((Vec3::ZERO, Vec3::ZERO))
            }) { log::info!("float150: ped {id} corpse hangs in the air at {pel:.2?} -> falls again"); }
        }
        for s in peds.take_ragdoll_starts() {
            let tb = std::time::Instant::now();
            let built = self.build(peds, phys, &s);
            let build_ms = tb.elapsed().as_secs_f32() * 1000.0;
            if build_ms > 2.0 {
                log::warn!("rag24: ragdoll build ped {} took {build_ms:.2} ms", s.id);
            }
            match built {
                Some(a) => {
                    self.built += 1;
                    log::info!("rag23 RAGDOLL build ped {} {:?} killed {} impulse {:.2?} (active {})", s.id, s.kind, s.killed, s.impulse, self.active.len() + 1);
                    self.active.push(a);
                }
                None => {
                    self.failed += 1;
                    log::warn!("rag23: no ragdoll for ped {} (rig bones missing / bad pose) -> clip knockdown", s.id);
                    peds.ragdoll_cancel(s.id);
                }
            }
        }
        while self.active.len() > MAX_ACTIVE {
            /* life150 FLOAT150 (#223): the body lying still longest goes first (was: the oldest, also in mid-flight) */
            let i = if float150_on() { let n = self.active.len() - 1; self.active[..n].iter().enumerate().max_by(|a, b| a.1.still.total_cmp(&b.1.still).then(b.0.cmp(&a.0))).map_or(0, |x| x.0) } else { 0 };
            let a = self.active.remove(i);
            self.drop_body(&a);
            peds.ragdoll_settled(a.ped);
        }
        if ragedge142_on() { // phys142 RAGEDGE142 (#223): mission actor / cop / rider ragdolls + the player's: patch regrow + ground fail-safe
            self.edges_extra142(phys, dt);
            if let Some(a) = self.player.as_mut() && let Some(pel) = self.world.ragdoll_poses(a.id).and_then(|p| p.first().map(|x| x.0)) { let _ = edge142(&mut self.world, phys, a, pel, dt, PLAYER_RAG_ID); }
        }
        if self.active.is_empty() {
            self.world.step_ragdolls(dt); // resets the accumulator
            self.unwall188(phys);
            return;
        }
        let t0 = std::time::Instant::now();
        let steps = self.world.step_ragdolls(dt);
        self.unwall188(phys);
        let t_step = t0.elapsed().as_secs_f32() * 1000.0;
        let (_, worst_sub) = self.world.ragdoll_step_ms();
        // life151 QA (#223 ABORT150 proof): STILWATER_ABORT150_QA=<n> = the n-th frame with a live ragdoll gets one 14.8 ms substep (the hitch seen in 15302)
        let worst_sub = { static QA: std::sync::OnceLock<u32> = std::sync::OnceLock::new(); static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let q = *QA.get_or_init(|| std::env::var("STILWATER_ABORT150_QA").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0));
            if q > 0 && N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1 == q { log::info!("abort150 qa: injected 14.8 ms substep ({} active)", self.active.len()); worst_sub.max(14.8) } else { worst_sub } };
        // rag24 (13:10Z): one slow substep can be an OS scheduling blip (car-hit test 2407: 5.2 ms
        // once, 0.1 ms otherwise) - abort on 2 slow frames in a row or one very slow one.
        self.slow = if worst_sub > ABORT_SUB_MS { self.slow + 1 } else { 0 };
        /* life150 ABORT150 (#223 'ragdolls freeze in mid-air', cause VERIFIED in 15302 f2_new: one 14.8 ms substep while a chunk streamed in
           threw EVERY live ragdoll out of the physics; the body killed on a car roof played the standing death clip up there and hung in
           the air): one hitch is over when it is noticed, so drop the ragdolls only when the steps stay slow (>= 10 frames > 3 ms, or
           >= 3 in a row > 8 ms, or one > 60 ms = a real blow-up). STILWATER_ABORT150=0 = old. */
        static ON150: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let new150 = *ON150.get_or_init(|| std::env::var("STILWATER_ABORT150").map_or(true, |v| v.trim() != "0"));
        self.hard150 = if worst_sub > ABORT_HARD_MS { self.hard150 + 1 } else { 0 };
        let abort = if new150 { self.slow >= 10 || self.hard150 >= 3 || worst_sub > 60.0 } else { self.slow >= 2 || worst_sub > ABORT_HARD_MS };
        if new150 && !abort && worst_sub > ABORT_HARD_MS { log::info!("abort150: ragdoll substep {worst_sub:.1} ms (hitch, {} active) -> ragdolls kept", self.active.len()); }
        if abort {
            // rag24: bounded cost - never let a ragdoll turn into a hitch.
            self.aborted += 1;
            log::warn!("rag24: ragdoll substep {worst_sub:.2} ms > {ABORT_SUB_MS} ms ({} active) -> all to clip knockdown", self.active.len());
            for a in std::mem::take(&mut self.active) {
                if new150 && let Some(g) = phys.raycast_static(a.prev142 + Vec3::Y * 0.3, Vec3::NEG_Y, 40.0) { peds.ground150(a.ped, g.point.y); } // not left standing in the air
                self.drop_body(&a);
                peds.ragdoll_cancel(a.ped);
            }
            return;
        }
        let car141 = self.car141;
        let rw = &mut self.world;
        let s = mirror();
        let mut world: Vec<Mat4> = Vec::new();
        self.active.retain_mut(|a| {
            let Some(poses) = rw.ragdoll_poses(a.id) else {
                rw.remove_static(&a.patch);
                peds.ragdoll_cancel(a.ped);
                return false;
            };
            let bodies: Vec<Mat4> = poses.iter().map(|(p, q)| Mat4::from_rotation_translation(*q, *p)).collect();
            world.clear();
            world.extend(a.ride.iter().map(|(b, rel)| bodies[*b] * *rel * s));
            if a.t < 2.0 && ((a.t * 4.0) as i32 != ((a.t + dt) * 4.0) as i32 || a.t == 0.0) {
                let (l, g, _) = rw.ragdoll_motion(a.id).unwrap_or((0.0, 0.0, true));
                log::info!("rag23 trace ped {} t {:.2} pelvis {:.2?} head {:.2?} model-root {:.2?} lin {l:.1} ang {g:.1}", a.ped, a.t, poses[0].0, poses[3].0, world[0].w_axis.truncate());
            }
            if !peds.ragdoll_pose(a.ped, &world) {
                log::info!("rag23: ped {} left the ragdoll after {:.2} s (despawned / state cleared)", a.ped, a.t);
                rw.remove_ragdoll(a.id); rw.remove_static(&a.patch);
                return false;
            }
            a.t += dt.clamp(0.0, 0.1);
            let (lin, ang, asleep) = rw.ragdoll_motion(a.id).unwrap_or((0.0, 0.0, true));
            a.peak_ang55 = a.peak_ang55.max(ang); // feedback55
            // rag23: blow-up guard - a body flying off / spinning wildly / a slow step = drop the
            // ragdoll (the ped falls with the old clip knockdown) instead of hanging the game.
            let spread = poses.iter().map(|(p, _)| (*p - poses[0].0).length()).fold(0.0f32, f32::max);
            // rag24: velocities are clamped in sr-physics (14 m/s, 22 rad/s) so the guard only
            // catches torn joints (spread) / NaN; slow steps are handled above (3 ms abort).
            let air142 = if ragedge142_on() { edge142(rw, phys, a, poses[0].0, dt, a.ped) } else { false }; // phys142 RAGEDGE142 (#223)
            let off_patch = { let d = poses[0].0 - a.centre; (d.x * d.x + d.z * d.z).sqrt() > a.half - 0.3 };
            if !(lin.is_finite() && ang.is_finite()) || spread > 2.5 {
                log::warn!("rag23: ragdoll ped {} BLOW-UP guard at {:.2} s (lin {lin:.1} ang {ang:.1} spread {spread:.2} step {t_step:.1} ms) -> clip knockdown", a.ped, a.t);
                rw.remove_ragdoll(a.id); rw.remove_static(&a.patch);
                peds.ragdoll_cancel(a.ped);
                return false;
            }
            if lin < STILL_LIN && ang < STILL_ANG || asleep {
                a.still += dt;
            } else {
                a.still = 0.0;
            }
            if !a.logged_land && a.t > 0.5 && a.still > 0.0 {
                a.logged_land = true;
                log::info!("rag23 RAGDOLL landed ped {} after {:.2} s pelvis {:.2?}", a.ped, a.t, poses[0].0);
            }
            let jit131 = jit131_rest(&mut a.anchor131, poses[0].0, a.t, JIT131_MIN_T); // phys131 JIT131
            if jit131 && !(a.t >= MIN_SECONDS && a.still >= STILL_SECONDS) { log::info!("phys131 jit131: ped {} pelvis still but bodies moving (lin {lin:.2} ang {ang:.2}) -> at rest after {:.2} s", a.ped, a.t); }
            let car_near141 = car141.is_some_and(|(cp, _, cv, r)| cv.length() > 0.3 && (poses[0].0 - cp).length() < r + 1.5); /* car141: a moving car on / at the body: keep it a body */
            if car_near141 { a.still = 0.0; }
            let max142 = a.t >= MAX_SECONDS && !(air142 && a.t < MAX_SECONDS + 3.0 && lin > STILL_LIN); // phys142 RAGEDGE142: no freeze while airborne
            if max142 || off_patch || (!car_near141 && ((a.t >= MIN_SECONDS && a.still >= STILL_SECONDS) || jit131)) {
                log::info!("rag23 RAGDOLL settled ped {} after {:.2} s (killed {}) pelvis {:.2?} lin {lin:.2} ang {ang:.2}", a.ped, a.t, a.killed, poses[0].0);
                log::info!("feedback55 rag55: settled ped {} travel {:.2} m drop {:.2} m peak ang {:.1} rad/s after {:.2} s (RAG55 {})", a.ped, { let d = poses[0].0 - a.start55; (d.x * d.x + d.z * d.z).sqrt() }, a.start55.y - poses[0].0.y, a.peak_ang55, a.t, rag55_on());
                rw.remove_ragdoll(a.id); rw.remove_static(&a.patch);
                peds.ragdoll_settled(a.ped);
                return false;
            }
            true
        });
        crate::perf15::sub("ragdoll", t0.elapsed().as_secs_f32() * 1000.0);
        self.log_t += dt;
        if self.log_t > 2.0 {
            self.log_t = 0.0;
            log::info!("rag23 METRIC active {} built {} failed {} aborted {} steps {steps} step {t_step:.2} ms (worst substep {worst_sub:.2}) total {:.2} ms", self.active.len(), self.built, self.failed, self.aborted, t0.elapsed().as_secs_f32() * 1000.0);
        }
    }

    /// rag24: STILWATER_RAGTEST=car:<speed>:<delay s> - a car hit (PedHitKind::Vehicle, killed when
    /// speed > 13 like npc21 car_hits) on the ped nearest `me` (within 12 m) after <delay> s, a
    /// second one at half speed (knockdown, not killed) on the next ped 4 s later. Test only.
    pub(crate) fn test_hook(&mut self, peds: &mut crate::peds::Peds, me: Vec3, dt: f32) {
        static CFG: std::sync::OnceLock<Option<(f32, f32)>> = std::sync::OnceLock::new();
        let Some((speed, delay)) = *CFG.get_or_init(|| {
            let v = std::env::var("STILWATER_RAGTEST").ok()?;
            let mut it = v.split(':');
            if it.next()? != "car" {
                return None;
            }
            Some((it.next()?.parse().ok()?, it.next().and_then(|d| d.parse().ok()).unwrap_or(4.0)))
        }) else {
            return;
        };
        if self.test_n >= 2 {
            return;
        }
        self.test_t += dt.clamp(0.0, 0.1);
        let due = delay + 4.0 * self.test_n as f32;
        if self.test_t < due {
            return;
        }
        let sp = if self.test_n == 0 { speed } else { speed * 0.5 };
        let best = peds
            .combat_view()
            .into_iter()
            .filter(|v| v.alive && !self.active.iter().any(|a| a.ped == v.id))
            .map(|v| (v.id, v.feet, (v.feet - me).length()))
            .filter(|(_, _, d)| *d < 12.0)
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let Some((id, feet, _)) = best else {
            log::info!("rag24 RAGTEST: no ped within 12 m of {me:.1?}");
            self.test_t = due - 1.0;
            return;
        };
        let dir = Vec3::new(feet.x - me.x, 0.0, feet.z - me.z).normalize_or(Vec3::Z);
        let killed = sp > 13.0;
        let h = crate::ped_react::PedHit { from: feet - dir * 1.5, dir, damage: sp * 8.0, kind: crate::ped_react::PedHitKind::Vehicle, knockdown: true, killed };
        let r = peds.hit(id, h);
        log::info!("rag24 RAGTEST car hit #{} ped {id} speed {sp:.1} killed {killed} dir {dir:.2?} -> {r:?}", self.test_n + 1);
        self.test_n += 1;
    }

    /// life150 QA (#247 #223, STILWATER_RAGDIAG150=1): every 0.05 s per ragdoll: pelvis, gap to the static ground, body centres deeper
    /// than 0.08 m inside the hood / cab boxes of each vehicle within 6 m (driven car = 'me'), and a static wall between the last and
    /// this pelvis position ('THROUGH').
    pub(crate) fn diag150(&mut self, phys: &PhysicsWorld, driven: Option<sr_physics::VehicleId>, dt: f32) {
        static D: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*D.get_or_init(|| std::env::var("STILWATER_RAGDIAG150").is_ok_and(|v| v.trim() == "1")) { return; }
        self.diag150.0 += dt;
        if self.diag150.0 < 0.05 { return; }
        self.diag150.0 = 0.0;
        let ids: Vec<(u64, f32, RagdollId)> = self.active.iter().map(|a| (a.ped, a.t, a.id)).chain(self.extra.iter().map(|(k, a)| (*k, a.t, a.id))).collect();
        self.diag150.1.retain(|k, _| ids.iter().any(|i| i.0 == *k));
        for (ped, t, id) in ids {
            let Some(poses) = self.world.ragdoll_poses(id) else { continue };
            let pel = poses[0].0;
            let vel = self.world.ragdoll_vel145(id).unwrap_or(Vec3::ZERO);
            let gap = phys.raycast_static(pel + Vec3::Y * 0.1, Vec3::NEG_Y, 10.0).map_or(-99.0, |h| pel.y - h.point.y);
            let low = poses.iter().map(|p| p.0.y).fold(f32::MAX, f32::min);
            let mut s = String::new();
            if let Some(last) = self.diag150.1.insert(ped, pel) {
                let d = pel - last;
                if d.length() > 0.02 && let Some(h) = phys.raycast_static(last, d.normalize(), d.length()) { s += &format!(" THROUGH a static at {:.2?} n {:.1?}", h.point, h.normal); }
            }
            for vid in phys.vehicle_ids() {
                let Some(v) = phys.vehicle(vid) else { continue };
                if (v.sim.position - pel).length() > 6.0 { continue; }
                let inv = v.sim.rotation.inverse();
                let (cc, h) = (v.chassis.center, v.chassis.half);
                let hood = (2.0 * h.y * 0.55).max(0.45);
                let boxes = [(Vec3::new(cc.x, cc.y - h.y + hood * 0.5, cc.z), Vec3::new(h.x, hood * 0.5, h.z)), (Vec3::new(cc.x, cc.y - h.y + hood + (h.y - hood * 0.5), cc.z - 0.15 * h.z), Vec3::new(h.x * 0.85, h.y - hood * 0.5, h.z * 0.5))];
                let deep = poses.iter().filter(|(p, _)| { let l = inv * (*p - v.sim.position); boxes.iter().any(|(c, e)| { let d = (l - *c).abs() - *e; d.x < -0.08 && d.y < -0.08 && d.z < -0.08 }) }).count();
                s += &format!(" | car {}{} local {:.2?} deep {deep} v {:.1}", vid.0, if Some(vid) == driven { " me" } else { "" }, inv * (pel - v.sim.position) - cc, v.sim.velocity.length());
            }
            log::info!("ragdiag150 ped {ped} t {t:.2} pelvis {pel:.2?} v {vel:.1?} gap {gap:.2} low {low:.2}{s}");
        }
    }

    /// npc152 QA (#223 b / c): STILWATER_RAGTEST152=<speed>:<delay s>:<n> - every 4.5 s a car-style hit on a standing ped within 30 m, thrown
    /// at the nearest static wall / solid prop 1-6 m from him. Every frame the 12 body centres are tested: under the static ground (a floor
    /// within 1.2 m above, none in between), cut off from the pelvis by a wall ('limb in wall', the last 0.15 m ignored), and the pelvis path
    /// against walls ('tunnel'). One RESULT line per body (worst + last state). STILWATER_RAGCAM152=1: render camera on the body, shot at the end.
    pub(crate) fn test152(&mut self, peds: &mut crate::peds::Peds, phys: &PhysicsWorld, me: Vec3, dt: f32) {
        static CFG: std::sync::OnceLock<Option<(f32, f32, u32)>> = std::sync::OnceLock::new();
        let Some((speed, delay, n)) = *CFG.get_or_init(|| {
            let v = std::env::var("STILWATER_RAGTEST152").ok()?;
            let mut it = v.split(':');
            Some((it.next()?.trim().parse().ok()?, it.next().and_then(|d| d.trim().parse().ok()).unwrap_or(6.0), it.next().and_then(|d| d.trim().parse().ok()).unwrap_or(10)))
        }) else { return };
        #[derive(Default)]
        struct S { t: f32, k: u32, cur: Option<(u64, Vec3, Vec3, f32)>, last: Vec3, under: f32, wall: f32, tunnel: u32, lu: u32, lw: u32, used: Vec<u64>, seen: bool }
        static ST: std::sync::Mutex<Option<S>> = std::sync::Mutex::new(None);
        let Ok(mut g) = ST.lock() else { return };
        let q = g.get_or_insert_with(S::default);
        q.t += dt.clamp(0.0, 0.1);
        if let Some((ped, wall, dir, t0)) = q.cur {
            let poses = self.active.iter().find(|a| a.ped == ped).and_then(|a| self.world.ragdoll_poses(a.id));
            if let Some(ps) = &poses {
                let pel = ps[0].0;
                if q.seen { let d = pel - q.last; if d.length() > 0.01 && phys.raycast_static(q.last, d, d.length()).is_some_and(|h| h.normal.y.abs() < 0.5) { q.tunnel += 1; } }
                q.seen = true;
                q.last = pel;
                let (mut lu, mut lw) = (0, 0);
                for (p, _) in ps.iter() {
                    if let Some(h) = phys.raycast_static(*p + Vec3::Y * 1.2, Vec3::NEG_Y, 1.2).filter(|h| h.normal.y > 0.6 && h.point.y > p.y + 0.03) { // a floor above the body centre: under it unless a lower floor holds him (stairs / table)
                        if phys.raycast_static(*p, Vec3::NEG_Y, 0.5).is_none() { lu += 1; q.under = q.under.max(h.point.y - p.y); }
                    }
                    let d = *p - pel; let l = d.length();
                    if l > 0.2 && phys.raycast_static(pel, d, l - 0.15).is_some_and(|h| h.normal.y.abs() < 0.5) { lw += 1; q.wall = q.wall.max(l); }
                }
                q.lu = lu; q.lw = lw;
            }
            if std::env::var("STILWATER_RAGCAM152").is_ok_and(|v| v.trim() == "1") && q.seen && let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() {
                let side = Vec3::new(dir.z, 0.0, -dir.x);
                let m = q.last + Vec3::Y * 0.2;
                let d = (side * 0.8 - dir * 0.5 + Vec3::Y * 0.45).normalize();
                let r = phys.raycast_static(m, d, 3.6).map_or(3.4, |h| (h.distance - 0.2).max(0.6));
                let cam = m + d * r; let l = m - cam;
                *c = Some((cam, (-l.x).atan2(-l.z).to_degrees(), (l.y / l.length().max(1e-3)).asin().to_degrees()));
            }
            if q.t - t0 > 4.0 {
                let into = (q.last - wall).dot(dir);
                log::info!("ragtest152 RESULT #{} ped {ped} pelvis {:.2?} past the wall plane {into:.2} m | under ground worst {:.2} m, last {} bodies | limb in wall worst {:.2} m, last {} bodies | pelvis tunnel frames {} | ragdoll {}", q.k, q.last, q.under, q.lu, q.wall, q.lw, q.tunnel, if poses.is_some() { "live" } else { "ended" });
                q.cur = None;
            }
            return;
        }
        if q.k >= n || q.t < delay + 4.5 * q.k as f32 { return; }
        let mut best: Option<(f32, u64, Vec3, Vec3, Vec3)> = None;
        for v in peds.combat_view().into_iter().filter(|v| v.alive && (v.feet - me).length() < 30.0 && !q.used.contains(&v.id) && !self.active.iter().any(|a| a.ped == v.id)) {
            for a in 0..12 {
                let an = a as f32 * std::f32::consts::TAU / 12.0;
                let d = Vec3::new(an.sin(), 0.0, an.cos());
                if let Some(h) = phys.raycast_static(v.feet + Vec3::Y * 0.8, d, 6.0).filter(|h| h.distance > 1.0 && h.normal.y.abs() < 0.3 && h.normal.dot(d).abs() > 0.7) {
                    if best.is_none_or(|b| h.distance < b.0) { best = Some((h.distance, v.id, v.feet, h.point, d)); }
                }
            }
        }
        let Some((dist, id, feet, wall, dir)) = best else { q.t -= 0.5; return };
        let h = crate::ped_react::PedHit { from: feet - dir * 1.5, dir, damage: speed * 8.0, kind: crate::ped_react::PedHitKind::Vehicle, knockdown: true, killed: speed > 13.0 };
        let r = peds.hit(id, h);
        q.k += 1;
        log::info!("ragtest152 hit #{} ped {id} at {feet:.1?} toward a wall {dist:.1} m away at {wall:.1?} speed {speed:.1} -> {r:?}", q.k);
        q.used.push(id);
        let k = q.k; let t = q.t;
        *q = S { t, k, cur: Some((id, wall, dir, t)), used: std::mem::take(&mut q.used), ..Default::default() };
    }

    /// world147 (#247 QA): STILWATER_RAGTEST147=<speed>:<delay s> - 3 car-style hits (every 6 s) on the ped 3-9 m from a non-driven
    /// physics vehicle (parked car), thrown TOWARD that vehicle; logs the pelvis in car-local coordinates for 3 s ('inside' = in the
    /// car's chassis box). Test only.
    pub(crate) fn test147(&mut self, peds: &mut crate::peds::Peds, phys: &PhysicsWorld, me: Vec3, driven: Option<sr_physics::VehicleId>, dt: f32) {
        static CFG: std::sync::OnceLock<Option<(f32, f32)>> = std::sync::OnceLock::new();
        let Some((speed, delay)) = *CFG.get_or_init(|| {
            let v = std::env::var("STILWATER_RAGTEST147").ok()?;
            let mut it = v.split(':');
            Some((it.next()?.parse().ok()?, it.next().and_then(|d| d.parse().ok()).unwrap_or(6.0)))
        }) else { return };
        self.test147.0 += dt.clamp(0.0, 0.1);
        if let Some((ped, vi, t)) = self.test147.2 {
            let t2 = t + dt.clamp(0.0, 0.1);
            self.test147.2 = (t2 < 3.0).then_some((ped, vi, t2));
            if (t2 * 10.0).floor() != (t * 10.0).floor() {
                let pel = self.active.iter().find(|a| a.ped == ped).and_then(|a| self.world.ragdoll_poses(a.id)).and_then(|p| p.first().map(|x| x.0));
                if let (Some(pel), Some(v)) = (pel, phys.vehicle(sr_physics::VehicleId(vi))) {
                    let l = v.sim.rotation.inverse() * (pel - v.sim.position) - v.chassis.center;
                    let h = v.chassis.half;
                    let inside = l.x.abs() < h.x - 0.1 && l.z.abs() < h.z - 0.1 && l.y.abs() < h.y - 0.05;
                    log::info!("ragtest147 t {t2:.1} ped {ped} pelvis {pel:.2?} car {vi} local {l:.2?} half {h:.2?} inside {inside} in_world {}", self.cars147.contains(&vi));
                } else if pel.is_none() {
                    log::info!("ragtest147 t {t2:.1} ped {ped}: no ragdoll");
                }
            }
            return;
        }
        if self.test147.1 >= 3 || self.test147.0 < delay + 6.0 * self.test147.1 as f32 { return; }
        // look148 (#247 QA): STILWATER_RAGTEST148_D = wanted ped-to-car distance (default 5 m = old); closer peds make a real contact.
        let d148: f32 = std::env::var("STILWATER_RAGTEST148_D").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(5.0);
        let cars: Vec<(usize, Vec3)> = phys.vehicle_ids().filter(|id| Some(*id) != driven).filter_map(|id| phys.vehicle(id).map(|v| (id.0, v.sim.position))).filter(|(_, p)| p.is_finite() && (*p - me).length() < 40.0).collect();
        let best = peds.combat_view().into_iter().filter(|v| v.alive && !self.active.iter().any(|a| a.ped == v.id) && (v.feet - me).length() < 40.0)
            .flat_map(|v| cars.iter().map(move |(i, p)| (v.id, v.feet, *i, *p, Vec3::new(p.x - v.feet.x, 0.0, p.z - v.feet.z).length())))
            .filter(|c| c.4 > d148.min(2.5) && c.4 < 12.0).min_by(|a, b| (a.4 - d148).abs().total_cmp(&(b.4 - d148).abs()));
        let Some((id, feet, vi, cp, d)) = best else { log::info!("ragtest147: no ped 3-9 m from a parked vehicle near {me:.1?}"); self.test147.0 -= 1.0; return };
        let dir = Vec3::new(cp.x - feet.x, 0.0, cp.z - feet.z).normalize_or(Vec3::Z);
        let killed = speed > 13.0;
        let h = crate::ped_react::PedHit { from: feet - dir * 1.5, dir, damage: speed * 8.0, kind: crate::ped_react::PedHitKind::Vehicle, knockdown: true, killed };
        let r = peds.hit(id, h);
        log::info!("ragtest147 hit #{} ped {id} at {feet:.1?} toward car {vi} at {cp:.1?} ({d:.1} m) speed {speed:.1} -> {r:?}", self.test147.1 + 1);
        self.test147.1 += 1;
        self.test147.2 = Some((id, vi, 0.0));
    }

    /// corpse188: all slots taken -> the longest running ragdoll (> 1 s) stops where it lies.
    fn room188(&mut self) {
        if !crate::corpse188::on() || self.extra.len() < crate::corpse188::slots() { return; }
        if let Some(k) = self.extra.iter().filter(|e| e.1.t > 1.0).max_by(|a, b| a.1.t.total_cmp(&b.1.t)).map(|e| e.0) { self.extra_stop(k); }
    }

    /// corpse188: after a step, limbs that crossed a wall come back to the body's side.
    fn unwall188(&mut self, phys: &PhysicsWorld) {
        if !crate::corpse188::on() { return; }
        for (who, a) in self.active.iter_mut().map(|a| (a.ped, a)).chain(self.extra.iter_mut().map(|(k, a)| (*k, a))).chain(self.player.iter_mut().map(|a| (PLAYER_RAG_ID, a))) {
            let n = crate::corpse188::unwall(&mut self.world, phys, a.id, &a.bones188, &mut a.home188);
            if n > 0 { log::info!("corpse188: body {who} t {:.2}: {n} limb(s) through a wall -> brought back, pelvis {:.2?}", a.t, a.home188); }
        }
    }

    /// phys142 RAGEDGE142 for the mission actor / cop / rider ragdolls.
    fn edges_extra142(&mut self, phys: &PhysicsWorld, dt: f32) {
        for (k, a) in self.extra.iter_mut() {
            if let Some(pel) = self.world.ragdoll_poses(a.id).and_then(|p| p.first().map(|x| x.0)) { let _ = edge142(&mut self.world, phys, a, pel, dt, *k); }
        }
    }

    /// corpse188 tests: one physics step without peds; limbs of body `key` beyond a wall, farthest joint stretch (m from the pelvis).
    #[cfg(test)]
    pub(crate) fn step_test188(&mut self, phys: &PhysicsWorld, dt: f32) {
        for (_, a) in self.extra.iter_mut() { a.t += dt; }
        self.edges_extra142(phys, dt);
        self.world.step_ragdolls(dt);
        self.unwall188(phys);
    }
    #[cfg(test)]
    pub(crate) fn walled188(&self, phys: &PhysicsWorld, key: u64) -> Option<(usize, Vec<(Vec3, Quat)>)> {
        let a = &self.extra.iter().find(|e| e.0 == key)?.1;
        Some((crate::corpse188::walled(&self.world, phys, a.id, &a.bones188), self.world.ragdoll_poses(a.id)?))
    }

    fn drop_body(&mut self, a: &Active) {
        self.world.remove_ragdoll(a.id);
        self.world.remove_static(&a.patch);
    }

    fn build(&mut self, peds: &crate::peds::Peds, phys: &mut PhysicsWorld, st: &crate::peds::RagdollStart) -> Option<Active> {
        let rig = peds.rig(st.preset)?;
        self.build_rig(rig, phys, st)
    }

    /// death33: the player died -> physics ragdoll from the pose shown (model = body model
    /// matrix, global = rig-space pose, same convention as the peds). false = no ragdoll.
    pub(crate) fn player_start(&mut self, rig: &sr_anim::Rig, phys: &mut PhysicsWorld, model: Mat4, global: &[Mat4], impulse: Vec3) -> bool {
        self.player_stop();
        if !enabled() {
            return false;
        }
        let st = crate::peds::RagdollStart {
            id: PLAYER_RAG_ID,
            preset: 0,
            model,
            global: global.to_vec(),
            impulse,
            hit_at: model.w_axis.truncate() + Vec3::Y * 1.2,
            kind: crate::ped_react::PedHitKind::Bullet,
            killed: true,
        };
        self.player = self.build_rig(rig, phys, &st);
        log::info!("death33: player ragdoll {} impulse {impulse:.2?}", if self.player.is_some() { "built" } else { "FAILED" });
        self.player.is_some()
    }

    /// death33: world bone matrices of the player ragdoll this frame (None = no ragdoll / torn).
    pub(crate) fn player_pose(&mut self, dt: f32) -> Option<Vec<Mat4>> {
        let a = self.player.as_mut()?;
        let poses = self.world.ragdoll_poses(a.id);
        let ok = poses.as_ref().is_some_and(|p| !p.is_empty() && p.iter().all(|(x, q)| x.is_finite() && q.is_finite()) && p.iter().map(|(x, _)| (*x - p[0].0).length()).fold(0.0f32, f32::max) < 2.5);
        if !ok {
            log::warn!("death33: player ragdoll torn / gone after {:.2} s -> pose frozen", a.t);
            self.player_stop();
            return None;
        }
        let poses = poses?;
        a.t += dt.clamp(0.0, 0.1);
        let bodies: Vec<Mat4> = poses.iter().map(|(p, q)| Mat4::from_rotation_translation(*q, *p)).collect();
        let s = mirror();
        Some(a.ride.iter().map(|(b, rel)| bodies[*b] * *rel * s).collect())
    }

    /// bike53: start a keyed ragdoll for a non-ped body (thrown motorbike rider). Same conventions as
    /// `player_start` (model = body model matrix, global = rig-space pose). false = no ragdoll.
    pub(crate) fn extra_start(&mut self, key: u64, rig: &sr_anim::Rig, phys: &mut PhysicsWorld, model: Mat4, global: &[Mat4], impulse: Vec3) -> bool {
        self.extra_stop(key);
        self.room188();
        if !enabled() || self.extra.len() >= crate::corpse188::slots() {
            return false;
        }
        let st = crate::peds::RagdollStart { id: key, preset: 0, model, global: global.to_vec(), impulse, hit_at: model.w_axis.truncate() + Vec3::Y * 1.2, kind: crate::ped_react::PedHitKind::Bullet, killed: false };
        match self.build_rig(rig, phys, &st) {
            Some(a) => {
                self.extra.push((key, a));
                true
            }
            None => false,
        }
    }

    /// bike53: world bone matrices of keyed ragdoll `key` (None = none / torn -> dropped).
    pub(crate) fn extra_pose(&mut self, key: u64, dt: f32) -> Option<Vec<Mat4>> {
        let i = self.extra.iter().position(|e| e.0 == key)?;
        let poses = self.world.ragdoll_poses(self.extra[i].1.id);
        let ok = poses.as_ref().is_some_and(|p| !p.is_empty() && p.iter().all(|(x, q)| x.is_finite() && q.is_finite()) && p.iter().map(|(x, _)| (*x - p[0].0).length()).fold(0.0f32, f32::max) < 2.5);
        if !ok {
            log::info!("rag123: extra ragdoll {key} rejected: poses {:?}, spread {:?}", poses.as_ref().map(|p| p.len()), poses.as_ref().map(|p| p.iter().map(|(x, _)| (*x - p[0].0).length()).fold(0.0f32, f32::max))); // coord123 diag
            self.extra_stop(key);
            return None;
        }
        let poses = poses?;
        let a = &mut self.extra[i].1;
        a.t += dt.clamp(0.0, 0.1);
        let bodies: Vec<Mat4> = poses.iter().map(|(p, q)| Mat4::from_rotation_translation(*q, *p)).collect();
        let s = mirror();
        Some(a.ride.iter().map(|(b, rel)| bodies[*b] * *rel * s).collect())
    }

    /// bike53: drop keyed ragdoll `key`.
    pub(crate) fn extra_stop(&mut self, key: u64) {
        if let Some(i) = self.extra.iter().position(|e| e.0 == key) {
            let (_, a) = self.extra.remove(i);
            self.drop_body(&a);
        }
    }

    /// bike53: keys of the live extra ragdolls.
    pub(crate) fn extra_keys(&self) -> Vec<u64> {
        self.extra.iter().map(|e| e.0).collect()
    }

    /// death33: drop the player ragdoll (respawn).
    /// act145 (#254): push the player's running ragdoll by `dv` m/s (a car hits the limp player).
    pub(crate) fn player_kick145(&mut self, dv: Vec3) {
        if let Some(id) = self.player.as_ref().map(|a| a.id) { self.world.ragdoll_add_vel145(id, dv); }
    }

    /// act145 (#254): pelvis velocity of the player's ragdoll.
    pub(crate) fn player_vel145(&self) -> Option<Vec3> { self.world.ragdoll_vel145(self.player.as_ref()?.id) }

    pub(crate) fn player_stop(&mut self) {
        if let Some(a) = self.player.take() {
            self.drop_body(&a);
        }
    }

    /// rag91: keyed ragdoll for an SR2 fighter (sr2_rag91.rs). Like `extra_start`, but its own cap, the hit kind
    /// (Explosion = polish57 blast push from `impulse` in kg*m/s; others = `impulse` is a velocity m/s) and the SR2 map physics (read only).
    pub(crate) fn extra_start91(&mut self, key: u64, rig: &sr_anim::Rig, phys: &PhysicsWorld, model: Mat4, global: &[Mat4], impulse: Vec3, kind: crate::ped_react::PedHitKind, cap: usize) -> bool { // rag91
        self.extra_stop(key);
        if !enabled() || self.extra.len() >= cap {
            return false;
        }
        let imp = if kind == crate::ped_react::PedHitKind::Explosion {
            let mut b = BLAST57.lock().unwrap_or_else(|e| e.into_inner());
            b.retain(|(id, _)| *id != key);
            b.push((key, impulse));
            Vec3::new(impulse.x, 0.0, impulse.z).normalize_or_zero() * 2.0
        } else { impulse };
        let st = crate::peds::RagdollStart { id: key, preset: 0, model, global: global.to_vec(), impulse: imp, hit_at: model.w_axis.truncate() + Vec3::Y * 1.2, kind, killed: true };
        LIMP103.store(crate::sr2_npc102::on103(), std::sync::atomic::Ordering::Relaxed); // npc103: limp elbows for SR2 deaths
        let built = self.build_rig(rig, phys, &st);
        LIMP103.store(false, std::sync::atomic::Ordering::Relaxed);
        match built {
            Some(a) => { self.extra.push((key, a)); true }
            None => false,
        }
    }

    /// rag92: car hit ragdoll for an SR2 fighter: like `extra_start91` (kind Vehicle, `impulse` = start velocity m/s), but the
    /// hit height `hit_h` (m over the feet: bodies near it get the most of the start velocity) and a big collision patch
    /// (`centre`, `half` m) along the throw.
    pub(crate) fn extra_start92(&mut self, key: u64, rig: &sr_anim::Rig, phys: &PhysicsWorld, model: Mat4, global: &[Mat4], impulse: Vec3, hit_h: f32, centre: Vec3, half: f32, cap: usize) -> bool { // rag92
        self.extra_stop(key);
        if cap == crate::corpse188::slots() { self.room188(); }
        if !enabled() || self.extra.len() >= cap {
            return false;
        }
        self.patch92 = Some((centre, half));
        let st = crate::peds::RagdollStart { id: key, preset: 0, model, global: global.to_vec(), impulse, hit_at: model.w_axis.truncate() + Vec3::Y * hit_h, kind: crate::ped_react::PedHitKind::Vehicle, killed: true };
        let r = self.build_rig(rig, phys, &st);
        self.patch92 = None;
        match r {
            Some(a) => { self.extra.push((key, a)); true }
            None => false,
        }
    }

    /// rag92: the ragdoll world (kinematic player car box, velocity clamp).
    pub(crate) fn world92(&mut self) -> &mut PhysicsWorld { &mut self.world } // rag92

    /// rag91: step the ragdoll world (owners that do not call `frame`, e.g. sr2_rag91's own instance).
    pub(crate) fn step91(&mut self, dt: f32) -> usize { self.world.step_ragdolls(dt) } // rag91

    /// rag91: (linear m/s, angular rad/s, asleep) of keyed ragdoll `key`.
    pub(crate) fn extra_motion91(&self, key: u64) -> Option<(f32, f32, bool)> { let a = &self.extra.iter().find(|e| e.0 == key)?.1; self.world.ragdoll_motion(a.id) } // rag91

    /// rag91: substep cost (last, worst) ms of the ragdoll world.
    pub(crate) fn step_ms91(&self) -> (f32, f32) { self.world.ragdoll_step_ms() } // rag91

    fn build_rig(&mut self, rig: &sr_anim::Rig, phys: &PhysicsWorld, st: &crate::peds::RagdollStart) -> Option<Active> { // rag91: phys read only (was &mut)
        let k = Skel::find(rig)?;
        let n = rig.bones.len();
        if st.global.len() != n || !st.model.is_finite() {
            return None;
        }
        let s = mirror();
        // Proper (non-mirrored) world bone frames: P = model * S * G * S.
        let mut pw: Vec<Mat4> = st.global.iter().map(|g| st.model * s * *g * s).collect();
        if pw.iter().any(|m| !m.is_finite()) {
            return None;
        }
        if ragcol130_on() {
            // phys130 RAGCOL130: start-pose push-out - a limb / head through a wall or rail (seen from the pelvis) moves the whole
            // pose back out along the hit normal (else the solver shoves the capsules out the far side = body stuck in the wall / jitter).
            let pel = pw[k.pelvis].w_axis.truncate();
            let mut push = Vec3::ZERO;
            for b in [k.head, k.neck, k.hand[0], k.hand[1], k.fore[0], k.fore[1], k.foot[0], k.foot[1], k.calf[0], k.calf[1]] {
                let p = pw[b].w_axis.truncate();
                let d = p - pel;
                let l = d.length();
                if l < 0.05 { continue; }
                if let Some(h) = phys.raycast(pel, d / l, l + 0.1) {
                    let n = Vec3::new(h.normal.x, 0.0, h.normal.z).normalize_or_zero();
                    if n == Vec3::ZERO || h.normal.y.abs() > 0.6 { continue; }
                    let need = (l + 0.1 - h.distance) * (d / l).dot(-n).max(0.0);
                    if need > push.length() { push = n * need.min(0.8); }
                }
            }
            if push.length() > 0.01 {
                log::info!("phys130 ragcol: ped {} start pose through a wall -> pushed out {:.2?} m", st.id, push);
                for m in pw.iter_mut() { m.w_axis += push.extend(0.0); }
            }
        }
        // Bind positions in the same proper (mirrored-X) space, bind rotations are identity.
        let bp: Vec<Vec3> = rig.bind_positions().into_iter().map(|p| Vec3::new(-p.x, p.y, p.z)).collect();
        let rel = |from: usize, to: usize| bp[to] - bp[from];
        let mut specs: Vec<Spec> = Vec::with_capacity(12);
        // 0 pelvis, 1 spine1, 2 spine2, 3 head
        specs.push(Spec { bone: k.pelvis, mass: 11.0, caps: vec![(Vec3::new(-0.08, 0.03, 0.0), Vec3::new(0.08, 0.03, 0.0), 0.12)] });
        specs.push(Spec { bone: k.spine1, mass: 10.0, caps: vec![seg(Vec3::ZERO, rel(k.spine1, k.spine2), 0.12)] });
        let neck = rel(k.spine2, k.neck);
        specs.push(Spec { bone: k.spine2, mass: 14.0, caps: vec![(Vec3::new(-0.08, neck.y * 0.55, neck.z * 0.5), Vec3::new(0.08, neck.y * 0.55, neck.z * 0.5), 0.14)] });
        specs.push(Spec { bone: k.head, mass: 5.0, caps: vec![(Vec3::new(0.0, 0.05, 0.02), Vec3::new(0.0, 0.12, 0.02), 0.1)] });
        // 4,5 upper arms, 6,7 forearms
        for i in 0..2 {
            specs.push(Spec { bone: k.arm[i], mass: 2.5, caps: vec![seg(Vec3::ZERO, rel(k.arm[i], k.fore[i]), 0.05)] });
        }
        for i in 0..2 {
            let h = rel(k.fore[i], k.hand[i]);
            let ext = (bp[k.hand[i]] - bp[k.fore1[i]]).normalize_or_zero() * 0.09;
            specs.push(Spec { bone: k.fore[i], mass: 2.0, caps: vec![seg(Vec3::ZERO, h + ext, 0.045)] });
        }
        // 8,9 thighs, 10,11 calves (+ foot)
        for i in 0..2 {
            specs.push(Spec { bone: k.thigh[i], mass: 9.0, caps: vec![seg(Vec3::ZERO, rel(k.thigh[i], k.calf[i]), 0.075)] });
        }
        for i in 0..2 {
            let f = rel(k.calf[i], k.foot[i]);
            let toe = rel(k.calf[i], k.toe[i]);
            specs.push(Spec { bone: k.calf[i], mass: 5.0, caps: vec![seg(Vec3::ZERO, f, 0.055), (f + Vec3::Y * 0.02, toe + Vec3::new(0.0, 0.03, 0.0), 0.045)] });
        }
        let body_of_bone = |b: usize| specs.iter().position(|s| s.bone == b);
        // Hit response: whole-body shove + more on the bodies near the hit point (a punch to
        // the chest snaps the torso back over planted feet; a car takes the legs away).
        let imp = if st.impulse.is_finite() { st.impulse.clamp_length_max(25.0) } else { Vec3::ZERO };
        // feedback55: RAG55 bullet push from the weapon's retail Ragdoll_Force_Shoot (see rag55_on).
        let force55 = f32::from_bits(SHOT_FORCE55.swap(0, std::sync::atomic::Ordering::Relaxed));
        let blast57 = if explrag57_on() && st.kind == crate::ped_react::PedHitKind::Explosion {
            let mut b = BLAST57.lock().unwrap_or_else(|e| e.into_inner());
            b.iter().position(|(id, _)| *id == st.id).map(|i| b.remove(i).1)
        } else { None };
        let imp = if let Some(bi) = blast57 {
            // polish57: EXPLRAG57 retail blast push (see explrag57_on)
            let dv = (bi.length() / RAG55_BODY_KG).min(EXPL57_DV);
            let mut d = bi.normalize_or_zero();
            if Vec3::new(d.x, 0.0, d.z).length() < 1e-3 { d = Vec3::new(imp.x, 0.0, imp.z).normalize_or_zero(); }
            let h = Vec3::new(d.x, 0.0, d.z).normalize_or_zero();
            let up = d.y.clamp(0.45, 0.6); // polish57: a body right over the blast went straight up (6704 ped 15: 0.92 m travel) -> keep >= 80 % sideways
            let v = (h * (1.0 - up * up).max(0.0).sqrt() + Vec3::Y * up) * dv;
            log::info!("polish57 explrag: blast ragdoll ped {} impulse {:.0} -> dv {dv:.2} m/s up {:.2} (old {:.2})", st.id, bi.length(), v.y, imp.length());
            v
        } else if rag55_on() && st.kind == crate::ped_react::PedHitKind::Bullet && force55 > 0.0 {
            let d = Vec3::new(imp.x, 0.0, imp.z).normalize_or_zero();
            let dv = (force55 / RAG55_BODY_KG).min(12.0);
            log::info!("feedback55 rag55: bullet ragdoll ped {} Ragdoll_Force_Shoot {force55} -> dv {dv:.2} m/s (old {:.2})", st.id, imp.length());
            d * dv + Vec3::Y * dv * 0.12
        } else {
            imp
        };
        let launch_max = LAUNCH_MAX; // feedback55: 13 m/s tried (job 6504): car-hit bodies left the 8 m collision patch mid-air -> kept 9
        let spin = {
            let h = st.id.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            ((h >> 33) % 1000) as f32 / 1000.0 * 2.0 - 1.0
        };
        let bodies: Vec<RagBody> = specs
            .iter()
            .map(|sp| {
                let (_, q, p) = pw[sp.bone].to_scale_rotation_translation();
                let d = (p.y - st.hit_at.y).abs();
                let w = (1.0 - d / 0.9).clamp(0.15, 1.0);
                RagBody {
                    position: p,
                    rotation: q.normalize(),
                    mass: sp.mass,
                    capsules: sp.caps.clone(),
                    linvel: {
                        let v = imp * (0.25 + 0.9 * w);
                        Vec3::new(v.x, v.y.min(if blast57.is_some() { EXPL57_UP_MAX } else { 2.5 }), v.z).clamp_length_max(launch_max) // polish57: blasts lift higher
                    },
                    angvel: Vec3::Y * spin * 1.2 * imp.length().min(6.0) / 6.0,
                }
            })
            .collect();
        // Joints: pivot = the child's bind pivot (or the neck for the head); frames from the
        // bind pose, where every bone frame is unrotated (rig bind = translations only).
        let mut joints = Vec::with_capacity(11);
        // rag23 (03:50Z): anchors + frames are made consistent with the HIT pose (zero joint
        // error at spawn - a bind-relative frame made the solver snap twisted forearms / bent
        // knees in one step and the bodies exploded into the city trimesh = 0.5-8 s steps).
        // The parent side uses the bind direction (hinge axis / pivot), the child side is
        // derived from the real pose, so limits are relative to the pose at the hit.
        let mut add = |parent: usize, child: usize, pivot: Vec3, frame: Quat, kind: RagJointKind| {
            let (bpq, bpp) = (bodies[parent].rotation, bodies[parent].position);
            let (bcq, bcp) = (bodies[child].rotation, bodies[child].position);
            let anchor_parent = pivot - bp[specs[parent].bone];
            let world_pivot = bpp + bpq * anchor_parent;
            let anchor_child = bcq.inverse() * (world_pivot - bcp);
            let frame_child = (bcq.inverse() * bpq * frame).normalize();
            joints.push(RagJoint { parent, child, anchor_parent, anchor_child, frame_parent: frame, frame_child, kind });
        };
        let ball = |x: [f32; 2], y: [f32; 2], z: [f32; 2]| RagJointKind::Ball { limits: [x, y, z] };
        // X = bend forward (+) / back, Y = twist, Z = side bend.
        let w55 = if rag55_on() { 1.4 } else { 1.0 }; // feedback55: looser spine / neck
        let sc = |a: [f32; 2]| [a[0] * w55, a[1] * w55];
        add(0, 1, bp[k.spine1], Quat::IDENTITY, ball(sc([-0.35, 0.7]), sc([-0.4, 0.4]), sc([-0.35, 0.35])));
        add(1, 2, bp[k.spine2], Quat::IDENTITY, ball(sc([-0.3, 0.6]), sc([-0.4, 0.4]), sc([-0.3, 0.3])));
        add(2, 3, bp[k.neck], Quat::IDENTITY, ball(sc([-0.6, 0.9]), sc([-1.0, 1.0]), sc([-0.5, 0.5])));
        for i in 0..2 {
            add(2, 4 + i, bp[k.arm[i]], Quat::IDENTITY, ball([-1.6, 1.6], [-0.9, 0.9], [-1.6, 1.6]));
            // Elbow: hinge so the hand swings forward (+Z) from the hanging bind arm.
            let d = (bp[k.hand[i]] - bp[k.fore[i]]).normalize_or_zero();
            let axis = d.cross(Vec3::Z).normalize_or(Vec3::X);
            // npc103: SR2 fighter ragdolls (rag91): the hinge limits were relative to the HIT pose, so an aiming (bent) elbow could
            // never straighten (arms stayed forward / bent after a gunfire death). Limits = the same range relative to the straight
            // bind arm (current bend subtracted; 0 kept inside = no joint error at spawn).
            let el = if LIMP103.load(std::sync::atomic::Ordering::Relaxed) {
                let r = (bodies[4 + i].rotation.inverse() * bodies[6 + i].rotation).normalize();
                let pr = Vec3::new(r.x, r.y, r.z).dot(axis);
                let th = 2.0 * pr.atan2(r.w);
                let th = if th > std::f32::consts::PI { th - std::f32::consts::TAU } else if th < -std::f32::consts::PI { th + std::f32::consts::TAU } else { th };
                log::info!("npc103: ragdoll {} elbow {i} bend {:.2} rad -> limits [{:.2}, {:.2}]", st.id, th, (-0.15 - th).min(-0.05), (2.2 - th).max(0.05));
                [(-0.15 - th).min(-0.05), (2.2 - th).max(0.05)]
            } else { [-0.15, 2.2] };
            add(4 + i, 6 + i, bp[k.fore[i]], Quat::from_rotation_arc(Vec3::X, axis), RagJointKind::Hinge { limits: el });
            // Hip: thigh swings forward (X < 0 moves the knee to +Z), a little back / out.
            add(0, 8 + i, bp[k.thigh[i]], Quat::IDENTITY, ball([-1.9, 0.45], [-0.5, 0.5], [-0.7, 0.7]));
            // Knee: hinge so the shin folds backwards (-Z).
            let d = (bp[k.foot[i]] - bp[k.calf[i]]).normalize_or_zero();
            let axis = d.cross(Vec3::NEG_Z).normalize_or(Vec3::X);
            add(8 + i, 10 + i, bp[k.calf[i]], Quat::from_rotation_arc(Vec3::X, axis), RagJointKind::Hinge { limits: [-0.15, 2.2] });
        }
        // Every bone rides its nearest simulated ancestor (or the pelvis: Root, Spine).
        let mut ride = Vec::with_capacity(n);
        for i in 0..n {
            let mut b = Some(i);
            let mut found = None;
            while let Some(j) = b {
                if let Some(x) = body_of_bone(j) {
                    found = Some(x);
                    break;
                }
                b = rig.bones[j].parent;
            }
            let body = found.unwrap_or(0);
            let bf = Mat4::from_rotation_translation(bodies[body].rotation, bodies[body].position);
            ride.push((body, bf.inverse() * pw[i]));
        }
        // rag24: local collision patch from the city (ground grid + walls), centred a little
        // towards where the body is pushed, into the separate ragdoll world.
        let pelvis = bodies[0].position;
        let push = Vec3::new(imp.x, 0.0, imp.z).normalize_or_zero();
        // Car hits throw the body further: bigger patch, centred along the throw (<= 17x17 rays).
        let ih = Vec3::new(imp.x, 0.0, imp.z).length();
        let half = (PATCH_HALF + 0.35 * ih).min(8.0);
        let cell = (2.0 * half / 14.0).max(PATCH_CELL);
        let centre = pelvis + push * (0.8 + 0.25 * ih).min(half - 2.0);
        let (half, cell, centre) = match self.patch92 { Some((c, h)) => (h, (2.0 * h / 18.0).max(PATCH_CELL), c), None => (half, cell, centre) }; // rag92: car hit patch
        let new130 = if ragcol130_on() {
            // phys130 RAGCOL130: real triangles round the pelvis AND the throw (box covers both), 3 m below / above.
            let c = (pelvis + centre) * 0.5;
            let h = half + (Vec3::new(centre.x - pelvis.x, 0.0, centre.z - pelvis.z).length() * 0.5) + 0.5;
            sr_physics::ragdoll::PATCH_SKIP_BOX131.store(propbox131_on(), std::sync::atomic::Ordering::Relaxed); // phys131
            phys.ragdoll_patch130(c, h, pelvis.y - 3.0, pelvis.y + 3.0, PROP_ID_MIN130, RAGCOL130_MAX_TRIS).map(|p| (p, c, h))
        } else { None };
        let (verts, tris, centre, half) = match new130 {
            Some(((v, t), c, h)) => { log::info!("phys130 ragcol: ped {} patch {} tris (real statics + props) centre {:.2?} half {:.1}", st.id, t.len(), c, h); (v, t, c, h) }
            None => { let (v, t) = phys.ragdoll_patch(centre, pelvis.y + 1.0, half, cell)?; (v, t, centre, half) }
        };
        sr_physics::ragdoll::RAG_SOFTCCD130.store(if ragcol130_on() { 0.25f32 } else { 0.0 }.to_bits(), std::sync::atomic::Ordering::Relaxed); // phys130
        let patch = format!("rag24_patch_{}", st.id);
        if let Err(e) = self.world.add_static_mesh(&patch, &verts, &tris) {
            log::warn!("rag24: ragdoll patch for ped {} failed: {e:?}", st.id);
            return None;
        }
        if ragcol130_on() && propbox131_on() { /* phys131 PROPBOX131: crates / barrels / fence panels = SOLID boxes (were hollow trimesh boxes: a limb inside stayed inside) */
            let bx = phys.ragdoll_prop_boxes131(centre, half, pelvis.y - 3.0, pelvis.y + 3.0, PROP_ID_MIN130);
            for (k, (c, q, e)) in bx.iter().enumerate() { self.world.add_static_box131(&patch, k, *c, *q, *e); }
            if !bx.is_empty() { log::info!("phys131 propbox131: ped {} + {} solid prop boxes", st.id, bx.len()); }
        }
        sr_physics::ragdoll::RAG_ANG_DAMPING.store(if rag55_on() { RAG55_ANG_DAMP } else { 0.8f32 }.to_bits(), std::sync::atomic::Ordering::Relaxed); // feedback55
        let Some(id) = self.world.spawn_ragdoll(&bodies, &joints) else {
            self.world.remove_static(&patch);
            return None;
        };
        log::info!("rag24 patch ped {}: {} verts {} tris centre {:.2?}", st.id, verts.len(), tris.len(), centre);
        Some(Active { ped: st.id, id, ride, t: 0.0, still: 0.0, killed: st.killed, logged_land: false, patch, centre, half, start55: pelvis, peak_ang55: 0.0, anchor131: None, regrow142: 0, prev142: pelvis, ylo142: pelvis.y - 3.0, lift142: 0,
            bones188: specs.iter().enumerate().map(|(i, s)| {
                let (a, b, r) = if i == 0 { (Vec3::ZERO, Vec3::ZERO, 0.12) } else { s.caps[0] };
                crate::corpse188::Bone { parent: joints.iter().find(|j| j.child == i).map(|j| j.parent), a, b: s.caps.get(1).map_or(b, |c| c.1), r }
            }).collect(),
            home188: home188(st.model, pelvis),
            floor188: phys.raycast_static(home188(st.model, pelvis), Vec3::NEG_Y, 4.0).map_or(st.model.w_axis.y, |h| h.point.y) })
    }

}
