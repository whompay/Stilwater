// SPDX-License-Identifier: Apache-2.0
//! world27: knockable street props (user s27 item 13: "cars can't really collide with props").
//!
//! RETAIL (from object names / play, flag 0x002 level objects): trash cans, barrels, dumpsters, junk
//! furniture are Havok props that cars knock over or shove. Anchored props (hydrants, lamp posts, signs,
//! newsstands, benches) are solid for cars too (sr-collision `car_prop` puts them in the solid soup).
//! GUESSED: masses (sr_collision::car_prop), the arcade tumble (spin from the hit, settle on the
//! nearest box face), friction.
//!
//! Each knockable prop is cut out of the chunk's static mesh at build time (chunk.rs, like doors25),
//! drawn as an entity, and near the focus it is a moving obstacle box in the physics world (the same
//! veh21 path as traffic cars): the player's car sweep hits it and exchanges momentum (light props
//! fly, a dumpster slows the car hard), the walking player and ped rays collide with it. Traffic cars
//! and the walking player shove props by overlap here. STILWATER_PROP_PUSH=0 = off (props stay
//! static soft collision: people collide, cars pass, as before).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use glam::{Mat4, Quat, Vec3};
use sr_physics::{ObstacleBox, PhysicsWorld};
use sr_render::{EntityDraw, EntityInstance, EntityShade, GpuModel, ModelVertex, Renderer};

/// Obstacle box ids of props (traffic car ids count up from 1).
pub const ID_BASE: u32 = 0xC000_0000;
const DRAW_DIST: f32 = 150.0;
/// Props within this distance of the focus become physics obstacle boxes.
const BOX_DIST: f32 = 45.0;
const GRAVITY: f32 = 9.81;

/// world27 (test harness): rest positions of the props near the focus (veh21_live TARGET=props).
pub static PROP_POS: Mutex<Vec<Vec3>> = Mutex::new(Vec::new());
/// render55 (test harness): rest positions of the knockable FENCE panels near the focus (veh21_live TARGET=fences).
pub static FENCE_POS: Mutex<Vec<Vec3>> = Mutex::new(Vec::new());

/// props29: draw the props' decal-1 layer + normal map (default on).
fn layers_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PROP29_LAYERS").map_or(true, |v| v.trim() != "0"))
}

/// render55: cut-out fence textures (sr-chunk alpha_hint names).
fn fence55_alpha(t: &str) -> bool {
    let n = t.to_ascii_lowercase();
    ["alpha", "chainlink", "barbwire", "fence", "_fm."].iter().any(|k| n.contains(k))
}

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PROP_PUSH").map_or(true, |v| v.trim() != "0"))
}

pub struct PropDef {
    pub key: String,
    pub name: String,
    pub mass: f32,
    /// Instance world matrix (engine space) at rest.
    pub base: Mat4,
    /// Local-space box (mesh space).
    pub lo: Vec3,
    pub hi: Vec3,
    /// Shared model key (same geometry + textures = one GPU model).
    pub model_key: u64,
    pub vertices: Vec<ModelVertex>,
    pub indices: Vec<u32>,
    /// (first, count, texture, glass)
    pub draws: Vec<(u32, u32, Option<String>, bool)>,
    /// props29: per draw (decal-1 layer on UV1, normal map) as the static chunk mesh drew them.
    pub extra: Vec<(Option<String>, Option<String>)>,
    /// drive38: retail Streetlight (lamp post): a tall anchored pole. Collision box = the shaft (col_lo..col_hi),
    /// 100 HP, breaks loose at 20 HP left (level_objects.xtbl), then falls over about its base.
    pub pole38: bool,
    pub col_lo: Vec3,
    pub col_hi: Vec3,
    /// world119 LOTYPE119: retail Movable_By_Humans of the object's level_objects row (false = a walking person
    /// does not move it; absent tag = true, GUESSED).
    pub human119: bool,
    /// phys130 SIGN130: a small traffic sign on the breakable-pole path (retail Traffic Sign numbers, see sign130_on).
    pub sign130: bool,
    /// phys130 PROP130: a dock shipping crate (retail friction 1).
    pub crate130: bool,
    /// play150: level_objects.xtbl row name of the object (chunk static record), for its Mayhem value.
    pub lo150: Option<String>,
}

/// drive38: lamp posts (retail Streetlight) are extracted as breakable props. STILWATER_LAMP38=0 = old (lamp posts
/// are taller than the 3.5 m prop limit, so they were neither props nor solid: cars drove through them).
pub fn lamp38_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LAMP38").map_or(true, |v| v.trim() != "0"))
}
/// drive38: level_objects.xtbl Streetlight: Hitpoints 100, Dislodge_Hitpoints 20, Lifetime_seconds 5.
/// drive40: traffic signal poles are breakable poles too. STILWATER_SIG40=0 = old (ghosts).
pub fn sig40_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SIG40").map_or(true, |v| v.trim() != "0"))
}
/// phys130 PROP130 (#164 USER s129 shot 08: dock crates thrown very far + all stuck in mid-air on the fence at the water): a prop
/// with no ground within 6 m under it (over the water) FROZE where it was (= the 'invisible wall'); props also slid through walls.
/// Now: the ground ray reaches 80 m (falls into the water to the bed), a prop with nothing under it keeps falling and is hidden
/// 12 m down; a moving prop stops / bounces (0.2, GUESSED) on static walls (ray along its move); dock shipping crates slide with
/// the retail friction 1 (level_objects.xtbl 'Wood Object 6x6x6' Weight 100 Friction 1 VERIFIED; name mapping GUESSED, was 0.55)
/// and get at most the car's closing speed (no restitution bonus: wood, GUESSED). STILWATER_PROP130=0 = old.
/// phys131 QA only (STILWATER_BOXDIST131_QA=<m>): obstacle boxes of props this far from the focus (default BOX_DIST 45 m), so a QA
/// death far from the player still has the crates round it.
fn boxdist131() -> f32 {
    static D: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *D.get_or_init(|| std::env::var("STILWATER_BOXDIST131_QA").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| *v > 0.0).unwrap_or(BOX_DIST))
}
/// phys131b QA-only: STILWATER_FLING131_LOG=1 logs every frame of a moving dock crate + every push (#164).
/// phys131b FLING131 (#164 USER s129: a car throws dock crates very far / over the fence): the player's car pushes come from
/// the physics step one frame late (the obstacle box still had the old prop velocity) -> every contact frame ADDED another
/// ~11 m/s (log 14330: 10.2 -> 19.7 m/s), and a crate pinned between the car and a wall was bounced back into the car and
/// pumped upward by the per-hit hop (+2 m/s each) until it flew 7 m high over the water fence. Now a push sets the speed
/// along the push to at least the one-hit result (no stacking), a push into a wall the prop touches is dropped, and the
/// light-prop hop / tumble only comes from the new part of the speed. STILWATER_FLING131=0 = old.
pub fn fling131_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FLING131").map_or(true, |v| v.trim() != "0"))
}

/// phys131b POLE131 (#167 USER s129 'light poles fall weirdly'; log 14332 3lampPostStA03): a broken-off lamp post's base slid
/// ~13 m along the street while it fell (every late car push ADDED half the hit again: 3.3 -> 4.9 m/s) and the base jumped
/// 0.7 m up onto the curb / fence foot (ground snap at the shaft middle) -> base flying up in the frames. Now the late pushes do not
/// stack (base speed along the push = at least half the one hit, drive38 rule) and while it topples the base does not climb
/// more than 0.3 m: it stops there and the pole falls over about it. STILWATER_POLE131=0 = old.
pub fn pole131_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_POLE131").map_or(true, |v| v.trim() != "0"))
}

fn fling131_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FLING131_LOG").is_ok_and(|v| v.trim() == "1"))
}
pub fn prop130_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PROP130").map_or(true, |v| v.trim() != "0"))
}
/// phys130 SIGN130 (#167 USER s129 shot 09: a stop sign hit by a car only slid a little and stayed standing): small traffic /
/// street signs (chunk names *trfcsign* *trfcsgn* *trafficsig* *stopsign*, 1.8-3.5 m tall) are breakable poles like the lamp
/// posts (drive38 path: anchored until the hit damage dislodges it, then it falls over about its base away from the car).
/// Retail level_objects.xtbl 'Traffic Sign' VERIFIED: Hitpoints 40, Anchored Dislodge_Hitpoints 5, Dislodged_By cars / level
/// objects / explosions / melee, Weight 1000, Lifetime_seconds 10. STILWATER_SIGN130=0 = old (a 1000 kg slide-only prop).
pub fn sign130_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SIGN130").map_or(true, |v| v.trim() != "0"))
}
fn sign130_name(n: &str) -> bool {
    let n = n.to_ascii_lowercase();
    ["trfcsign", "trfcsgn", "trafficsig", "stopsign", "streetsign"].iter().any(|k| n.contains(k))
}
/// phys130: (hit points, dislodge hp, lifetime s) of a breakable pole: retail Traffic Sign 40 / 5 / 10 for SIGN130 signs, else Streetlight.
fn pole_hp130(def: &PropDef) -> (f32, f32, f32) {
    if def.sign130 { (40.0, 5.0, 10.0) } else { (LAMP38_HP, LAMP38_DISLODGE_HP, LAMP38_LIFETIME) }
}
const LAMP38_HP: f32 = 100.0;
const LAMP38_DISLODGE_HP: f32 = 20.0;
const LAMP38_LIFETIME: f32 = 5.0;

// props29: texture names of the props cut from each chunk (lowercase chunk name). The chunk loader
// (world.rs) decodes + keeps them resident: the cut props' submeshes are gone from the chunk mesh, so
// without this their textures were never loaded and the props drew WHITE.
fn chunk_tex() -> &'static Mutex<std::collections::HashMap<String, Vec<String>>> {
    static T: OnceLock<Mutex<std::collections::HashMap<String, Vec<String>>>> = OnceLock::new();
    T.get_or_init(Default::default)
}

/// props29: textures the knockable props of chunk `name` need (empty when none were cut).
pub fn chunk_textures(name: &str) -> Vec<String> {
    chunk_tex().lock().ok().and_then(|m| m.get(&name.to_ascii_lowercase()).cloned()).unwrap_or_default()
}

/// mover185: the same for the moving objects cut from chunk `name` (after `extract`, which replaces the chunk's list).
pub fn add_textures185(name: &str, t: Vec<String>) {
    if !t.is_empty() && let Ok(mut m) = chunk_tex().lock() { let v = m.entry(name.to_ascii_lowercase()).or_default(); for x in t { if !v.contains(&x) { v.push(x); } } }
}

/// props29: the renderer's texture cache is weak and a chunk's GpuMesh only holds the textures of its
/// own draws, so the cut props' textures died right after the chunk upload. Called by the chunk
/// uploader (world.rs) while the freshly uploaded textures are still held: pins every prop texture
/// that is resident. Kept for the session (a few dozen small prop textures).
pub fn pin_textures(renderer: &Renderer) {
    static PINNED: OnceLock<Mutex<std::collections::HashMap<String, Arc<sr_render::GpuTexture>>>> = OnceLock::new();
    let Ok(want) = chunk_tex().lock() else { return };
    let Ok(mut pinned) = PINNED.get_or_init(Default::default).lock() else { return };
    for t in want.values().flatten() {
        let k = t.to_ascii_lowercase();
        if !pinned.contains_key(&k) {
            if let Some(g) = renderer.texture(t) {
                pinned.insert(k, g);
            }
        }
    }
}

/// crowd141 #217 PROPGAP141: true when any KNOWN movable prop (registry, spawned as a body or not; rest pose) has its
/// world box within `r` m (xz) of `p` and overlapping the height band p.y-1..p.y+3. The parked-car bay test uses it
/// (wrecks / rubble are props, invisible to raycast_static -> a car spawned inside a wreck flipped onto its end).
pub fn near_prop141(p: Vec3, r: f32) -> bool {
    let Ok(g) = registry().lock() else { return false };
    g.iter().any(|d| {
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for k in 0..8 {
            let c = Vec3::new(if k & 1 == 0 { d.lo.x } else { d.hi.x }, if k & 2 == 0 { d.lo.y } else { d.hi.y }, if k & 4 == 0 { d.lo.z } else { d.hi.z });
            let w = d.base.transform_point3(c);
            lo = lo.min(w); hi = hi.max(w);
        }
        if hi.y < p.y - 1.0 || lo.y > p.y + 3.0 { return false; }
        let dx = (lo.x - p.x).max(p.x - hi.x).max(0.0);
        let dz = (lo.z - p.z).max(p.z - hi.z).max(0.0);
        dx * dx + dz * dz < r * r
    })
}

/// car142 #231 LOTFOOT142: name of a known prop (registry, spawned or not; rest pose) whose world box overlaps the parked-car
/// footprint: oriented box centre `c` (floor point), unit forward `fwd` (xz), half length / half width, height band
/// `y0..y1` above the floor. 2D SAT (prop world AABB vs the car OBB). Props larger than 20 m are ignored (not lot clutter).
pub fn footprint142(c: Vec3, fwd: Vec3, hl: f32, hw: f32, y0: f32, y1: f32) -> Option<String> {
    let Ok(g) = registry().lock() else { return None };
    let f = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
    let r = Vec3::new(-f.z, 0.0, f.x);
    for d in g.iter() {
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for k in 0..8 {
            let q = Vec3::new(if k & 1 == 0 { d.lo.x } else { d.hi.x }, if k & 2 == 0 { d.lo.y } else { d.hi.y }, if k & 4 == 0 { d.lo.z } else { d.hi.z });
            let w = d.base.transform_point3(q);
            lo = lo.min(w); hi = hi.max(w);
        }
        if hi.y < c.y + y0 || lo.y > c.y + y1 { continue; }
        if (hi.x - lo.x).max(hi.z - lo.z) > 20.0 { continue; }
        let (bc, be) = ((lo + hi) * 0.5, (hi - lo) * 0.5);
        let t = Vec3::new(bc.x - c.x, 0.0, bc.z - c.z);
        // axes x, z (box) and f, r (car)
        let ex = hl * f.x.abs() + hw * r.x.abs();
        let ez = hl * f.z.abs() + hw * r.z.abs();
        if t.x.abs() > be.x + ex || t.z.abs() > be.z + ez { continue; }
        let pf = be.x * f.x.abs() + be.z * f.z.abs();
        let pr = be.x * r.x.abs() + be.z * r.z.abs();
        if t.dot(f).abs() > hl + pf || t.dot(r).abs() > hw + pr { continue; }
        return Some(d.name.clone());
    }
    None
}

fn registry() -> &'static Mutex<Vec<Arc<PropDef>>> {
    static R: OnceLock<Mutex<Vec<Arc<PropDef>>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

/// world119 LOTYPE119: (mass, movable by humans) from the retail level-object type of the static record.
fn lo119_mass(o: &sr_chunk::StaticObject, old: f32) -> (f32, bool) {
    if !crate::lo119::on() || sr_collision::fence55_mass(&o.name.to_ascii_lowercase()).is_some() {
        return (old, true);
    }
    let Some(t) = o.lo_type.as_deref().filter(|t| !t.eq_ignore_ascii_case("default")) else { return (old, true) };
    match crate::lo119::row(t) {
        Some((w, mbh)) => {
            if (w - old).abs() > 0.5 || mbh == Some(false) {
                log::debug!("lotype119: '{}' type '{t}' mass {old:.0} -> {w:.0} kg, movable by humans {mbh:?}", o.name);
            }
            (w, mbh != Some(false))
        }
        None => (old, true),
    }
}

/// world122: switches STILWATER_PROPDECAL122 / STILWATER_TWIN122 (default on, =0 old).
fn on122(k: &str) -> bool {
    std::env::var(k).map_or(true, |v| v.trim() != "0")
}
static TWIN122: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Instance flags of a col18 prop (flag 0x002, no other no-collision bit) - same rule as sr-collision extras.
fn prop_instance(flags: u32) -> bool {
    let bits = flags & sr_collision::INSTANCE_NO_COLLISION_MASK;
    bits & 0x2 != 0 && bits & !0x3 == 0 && flags & sr_chunk::skip_instance_flags() == 0
}

/// Worker thread: cut the chunk's knockable props out of its static mesh and register them.
pub fn extract(chunk: &mut sr_chunk::Chunk, name: &str) {
    crate::parked::harvest141(chunk, name); // crowd141 BAY141: retail parking bays (wheel-stop meshes) for the parked cars
    if !enabled() {
        return;
    }
    let mut cands: Vec<(usize, String, f32, bool)> = Vec::new(); // world119: + Movable_By_Humans
    // drive35 (debug): STILWATER_COL35_NEAR=x,z[,r] lists the chunk objects (with instance) within r m.
    if let Ok(v) = std::env::var("STILWATER_COL35_NEAR") {
        let q: Vec<f32> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect();
        if q.len() >= 2 {
            for o in &chunk.objects {
                let iflags = o.instance.and_then(|k| chunk.instances.get(k)).map_or(0, |i| i.flags);
                let c = [(o.bounds_min[0] + o.bounds_max[0]) * 0.5, (o.bounds_min[1] + o.bounds_max[1]) * 0.5, (o.bounds_min[2] + o.bounds_max[2]) * 0.5];
                let r = q.get(2).copied().unwrap_or(4.0);
                let inside = q[0] > o.bounds_min[0] - r && q[0] < o.bounds_max[0] + r && q[1] > o.bounds_min[2] - r && q[1] < o.bounds_max[2] + r;
                let small = (o.bounds_max[0] - o.bounds_min[0]).max(o.bounds_max[2] - o.bounds_min[2]) < 30.0;
                if inside && small {
                    log::info!("drive35 obj near: {name} '{}' inst {:?} oflags {:#x} iflags {iflags:#x} centre ({:.1},{:.1},{:.1}) size ({:.1},{:.1},{:.1}) car_prop {:?}", o.name, o.instance, o.flags, c[0], c[1], c[2], o.bounds_max[0] - o.bounds_min[0], o.bounds_max[1] - o.bounds_min[1], o.bounds_max[2] - o.bounds_min[2], sr_collision::car_prop(&o.name));
                }
            }
        }
    }
    // cine122 (debug #90): STILWATER_MESH122_NEAR=x,z[,r] lists the chunk MESHES (any instance, named or not) with a vertex within r m.
    if let Ok(v) = std::env::var("STILWATER_MESH122_NEAR") {
        let q: Vec<f32> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect();
        if q.len() >= 2 {
            let r = q.get(2).copied().unwrap_or(2.0);
            for (mi, m) in chunk.meshes.iter().enumerate() {
                let near = m.positions.iter().filter(|p| (p[0] - q[0]).hypot(p[2] - q[1]) < r).count();
                if near == 0 { continue; }
                let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                for p in &m.positions { for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
                let iflags = chunk.instances.get(m.instance).map_or(0, |i| i.flags);
                let oname = chunk.objects.iter().find(|o| o.instance == Some(m.instance)).map(|o| o.name.clone());
                let texs: Vec<String> = m.submeshes.iter().map(|s| { let mat = chunk.materials.get(s.material); let t = mat.and_then(|mt| mt.textures.first()).and_then(|(_, i)| chunk.texture_name(*i)).unwrap_or("-"); format!("{}:{:#x}:{}", t, s.flags, s.index_count) }).collect();
                log::info!("mesh122 near: {name} mesh {mi} inst {} iflags {iflags:#x} obj {:?} verts {} near {near} lo {:.1?} hi {:.1?} subs {:?}", m.instance, oname, m.positions.len(), lo, hi, texs);
            }
        }
    }
    let mut pole138: HashMap<usize, String> = HashMap::new(); // world138 POLE138: inst -> retail type
    for o in &chunk.objects {
        let Some(inst) = o.instance else { continue };
        let Some(i) = chunk.instances.get(inst) else { continue };
        if !prop_instance(i.flags) {
            continue;
        }
        if let Some(sr_collision::CarProp::Push { mass }) = sr_collision::car_prop(&o.name) {
            if !cands.iter().any(|c| c.0 == inst) {
                // world119 LOTYPE119 (#48): the retail level_objects row named by the static record (+64) gives the real
                // Weight / Movable_By_Humans (VERIFIED: sr_chunk02 2BarrelA* = 'Barrel Flammable' 300 kg, keyword table
                // said 75; JunkFridge = 'Iron Object 6x6x6' 500). 'Default' rows and fence panels (render55) keep the old mass.
                let (mass, human) = lo119_mass(o, mass);
                cands.push((inst, o.name.clone(), mass, human));
            }
        } else if sr_collision::pole138_on() && o.lo_type.as_deref().is_some_and(|t| ["streetlight", "chainlink fence post", "fencewood post"].contains(&t.trim().to_ascii_lowercase().as_str())) {
            /* world138 POLE138 (#181): retail Streetlight / fence-post types (the name rules missed them); size checked below */
            if !cands.iter().any(|c| c.0 == inst) {
                let (mass, human) = lo119_mass(o, 100.0);
                pole138.insert(inst, o.lo_type.clone().unwrap_or_default());
                cands.push((inst, o.name.clone(), mass, human));
            }
        }
    }
    if cands.is_empty() {
        return;
    }
    let mut found = Vec::new();
    let mut cut: std::collections::HashSet<usize> = std::collections::HashSet::new();
    // world122: candidate twins = unnamed 0x80000 meshes (indices), checked against each cut prop's bbox.
    let named122: std::collections::HashSet<usize> = chunk.objects.iter().filter_map(|o| o.instance).collect();
    let twins122: Vec<usize> = chunk.meshes.iter().enumerate()
        .filter(|(_, m)| !named122.contains(&m.instance) && chunk.instances.get(m.instance).is_some_and(|i| i.flags & 0x8_0000 != 0))
        .map(|(j, _)| j).collect();
    for (inst, oname, mass, human119) in cands {
        let Some(instance) = chunk.instances.get(inst) else { continue };
        let base = Mat4::from_cols_array_2d(&instance.world_matrix());
        if !base.is_finite() || base.determinant().abs() < 1e-4 {
            continue;
        }
        let inv = base.inverse();
        let mut verts = Vec::new();
        let mut idx = Vec::new();
        let mut draws = Vec::new();
        let mut extra = Vec::new(); // props29
        let mut mine = Vec::new();
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |v: u64| {
            h ^= v;
            h = h.wrapping_mul(0x0100_0000_01b3);
        };
        for (mi, m) in chunk.meshes.iter().enumerate().filter(|(_, m)| m.instance == inst) {
            mine.push(mi);
            let vbase = verts.len() as u32;
            for (k, p) in m.positions.iter().enumerate() {
                let lp = inv.transform_point3(Vec3::from(*p));
                lo = lo.min(lp);
                hi = hi.max(lp);
                if k < 16 {
                    mix((lp.x * 256.0) as i64 as u64);
                    mix((lp.y * 256.0) as i64 as u64);
                    mix((lp.z * 256.0) as i64 as u64);
                }
                let n = m.normals.get(k).map_or(Vec3::Y, |n| inv.transform_vector3(Vec3::from(*n)).normalize_or_zero());
                verts.push(ModelVertex {
                    pos: lp.to_array(),
                    normal: n.to_array(),
                    uv: m.uvs.get(k).copied().unwrap_or_default(),
                    uv1: m.uvs1.get(k).copied().unwrap_or_default(),
                    uv2: [0.0; 2], // car131c
                });
            }
            for s in m.submeshes.iter().filter(|s| s.flags & (sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_POSITION_ONLY) == 0) {
                let a = s.first_index as usize;
                let Some(src) = m.indices.get(a..a + s.index_count as usize) else { continue };
                let first = idx.len() as u32;
                idx.extend(src.iter().map(|i| i + vbase));
                let tex = s.texture.and_then(|t| chunk.texture_name(t)).map(str::to_owned);
                let glass = tex.as_deref().is_some_and(|t| t.to_ascii_lowercase().contains("glass"));
                for b in tex.as_deref().unwrap_or("-").bytes() {
                    mix(b as u64);
                }
                mix(s.index_count as u64);
                // props29: same decal-1 layer + normal map rule as chunk.rs (the static mesh look).
                let mat = chunk.materials.get(s.material);
                let d1 = mat
                    .and_then(|mt| mt.textures.iter().find(|(sl, _)| *sl == sr_chunk::SLOT_DECAL1))
                    .and_then(|(_, i)| chunk.texture_name(*i))
                    .filter(|n| !n.to_ascii_lowercase().starts_with("missing") && !tex.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(n)))
                    .filter(|_| s.flags & sr_chunk::SUBMESH_UV1 != 0 && crate::chunk::layer_uvs_vary(&m.uvs1, &m.indices, s.first_index, s.index_count))
                    .map(str::to_owned);
                let nm = mat.and_then(|mt| crate::chunk::normal_map(chunk, mt));
                for b in d1.as_deref().unwrap_or("-").bytes().chain(nm.as_deref().unwrap_or("-").bytes()) {
                    mix(b as u64);
                }
                extra.push((d1, nm));
                draws.push((first, s.index_count, tex, glass));
            }
        }
        mix(verts.len() as u64);
        let size = hi - lo;
        // drive38: a lamp post (retail Streetlight) is ~13.5 m tall with a 3 m arm: allowed, collision = its shaft.
        let pole38 = lamp38_on() && oname.to_ascii_lowercase().contains("lamppost") && size.is_finite() && size.y >= 3.5 && size.y < 16.0 && size.x.max(size.z) < 5.0;
        // drive40: traffic signal poles (3trafficSigD/4trafficSigB/RLtrafficSig*, 5.5-6.1 m tall, mast arm up to 10 m) were
        // rejected by the size rule -> ghosts, cars drove through them. Retail level_objects.xtbl TrafficSignal: 100 HP,
        // damaged by all, Lifetime 5 s = the same breakable-pole path as the lamp post (shaft = bottom 2 m).
        // STILWATER_SIG40=0 = old.
        let pole38 = pole38 || (sig40_on() && oname.to_ascii_lowercase().contains("trafficsig") && size.is_finite() && size.y >= 3.5 && size.y < 16.0 && size.x.max(size.z) < 12.0);
        // phys130 SIGN130 (#167): small traffic signs (1.8-3.5 m) = breakable poles with the retail Traffic Sign numbers.
        let oname_lc130 = oname.to_ascii_lowercase();
        let sign130 = !pole38 && sign130_on() && sign130_name(&oname) && size.is_finite() && size.y >= 1.8 && size.y < 3.5 && size.x.max(size.z) < 2.5;
        if sign130 { log::info!("phys130 sign130: '{oname}' inst {inst} in {name}: size ({:.1},{:.1},{:.1}) at {:.1?} -> breakable pole (retail Traffic Sign hp 40 / dislodge 5)", size.x, size.y, size.z, base.transform_point3((lo + hi) * 0.5)); }
        if oname_lc130.contains("crateshipping") { log::info!("phys130 crate130: '{oname}' at {:.1?} size ({:.1},{:.1},{:.1}) mass {mass:.0}", base.transform_point3((lo + hi) * 0.5), size.x, size.y, size.z); }
        let pole38 = pole38 || sign130;
        // world138 POLE138: retail-type poles / posts (same rule as the static collider skip in sr-collision extract_extras)
        let kind138 = pole138.get(&inst).and_then(|t| sr_collision::pole138_kind(Some(t), size.to_array()));
        if pole138.contains_key(&inst) {
            if kind138.is_none() { log::info!("world138 pole138 reject: '{oname}' type '{}' in {name}: size ({:.1},{:.1},{:.1})", pole138[&inst], size.x, size.y, size.z); continue; }
            log::debug!("world138 pole138: '{oname}' type '{}' in {name}: size ({:.1},{:.1},{:.1}) pole {:?}", pole138[&inst], size.x, size.y, size.z, kind138);
        }
        let pole38 = pole38 || kind138 == Some(true);
        // Plausible street prop: 0.1..4 m footprint, under 3.5 m tall.
        let fence55 = sr_collision::fence55_mass(&oname.to_ascii_lowercase()).is_some() && sr_collision::fence55_fits(size.to_array()); // render55: fence panels up to 7 m
        let ok = !idx.is_empty() && size.is_finite() && size.x > 0.05 && size.z > 0.05 && (pole38 || fence55 || (size.max_element() < 5.0 && size.y < 3.5));
        if !ok {
            if sr_collision::fence55_mass(&oname.to_ascii_lowercase()).is_some() {
                log::info!("render55 fence reject: '{oname}' inst {inst} in {name}: size ({:.1},{:.1},{:.1})", size.x, size.y, size.z); // render55
            }
            // drive40: survey of Push props that stay ghosts (cars drive through them).
            log::debug!("drive40 reject: '{oname}' inst {inst} in {name}: size ({:.1},{:.1},{:.1}) mass {mass:.0} at {:.1?}", size.x, size.y, size.z, base.transform_point3((lo + hi) * 0.5));
            continue;
        }
        // drive38: the shaft = the vertices in the bottom 2 m (the base of the pole), full height.
        let (mut col_lo, mut col_hi) = (lo, hi);
        if pole38 {
            let (mut a, mut b) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for v in &verts {
                let p = Vec3::from(v.pos);
                if p.y < lo.y + 2.0 {
                    a = a.min(p);
                    b = b.max(p);
                }
            }
            if a.x < b.x && a.z < b.z {
                col_lo = Vec3::new(a.x, lo.y, a.z);
                col_hi = Vec3::new(b.x, hi.y, b.z);
            }
            log::info!("drive38 lamp: '{oname}' inst {inst} in {name}: size ({:.1},{:.1},{:.1}) shaft ({:.2}x{:.2}) at {:.1?}", size.x, size.y, size.z, col_hi.x - col_lo.x, col_hi.z - col_lo.z, base.transform_point3((col_lo + col_hi) * 0.5));
        }
        // world122 (#92): an unnamed 0x80000 twin mesh at the same spot (no static record, bbox within 5 cm, e.g. every
        // NewsStand: named 148 tris + twin 178 tris, job render12 12500 world122_props) stayed in the static mesh -> two coplanar
        // copies flickered, and the twin stayed behind when the prop was knocked over. Cut (not drawn) with the prop.
        // Which copy retail draws = GUESSED (the movable object must be the one that moves). STILWATER_TWIN122=0 = old.
        if on122("STILWATER_TWIN122") {
            let (wlo, whi) = mine.iter().fold(([f32::MAX; 3], [f32::MIN; 3]), |(a, b), &mi| {
                let m = &chunk.meshes[mi];
                (std::array::from_fn(|k| a[k].min(m.bounds_min[k])), std::array::from_fn(|k| b[k].max(m.bounds_max[k])))
            });
            for &mj in &twins122 {
                let m = &chunk.meshes[mj];
                if mine.contains(&mj) || cut.contains(&mj) { continue; }
                if (0..3).all(|k| (m.bounds_min[k] - wlo[k]).abs() < 0.05 && (m.bounds_max[k] - whi[k]).abs() < 0.05) {
                    cut.insert(mj);
                    TWIN122.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            }
        }
        cut.extend(mine);
        // propmod (USER s160): replacement mesh from propmods/<match>.swpm (custom hydrant). STILWATER_PROPMOD=0 = old.
        let (verts, idx, draws, extra, h) = match crate::propmod::swap(&oname, lo, hi) {
            Some((v, i, d, k)) => { let n = d.len(); (v, i, d, vec![(None, None); n], k) }
            None => (verts, idx, draws, extra, h),
        };
        found.push(Arc::new(PropDef {
            key: format!("{}#{inst}", name.to_ascii_lowercase()),
            name: oname,
            mass,
            base,
            lo,
            hi,
            model_key: h,
            vertices: verts,
            indices: idx,
            draws,
            extra,
            pole38,
            col_lo,
            col_hi,
            human119, // world119
            sign130, // phys130
            crate130: oname_lc130.contains("crateshipping"), // phys130
            lo150: chunk.objects.iter().find(|o| o.instance == Some(inst)).and_then(|o| o.lo_type.clone()), // play150
        }));
    }
    if found.is_empty() {
        return;
    }
    let meshes = std::mem::take(&mut chunk.meshes);
    for (mi, m) in meshes.into_iter().enumerate() {
        if !cut.contains(&mi) {
            chunk.meshes.push(m);
        }
    }
    log::info!("world27 props: {name}: {} knockable props cut from the static mesh (world122 twins cut so far {})", found.len(), TWIN122.load(std::sync::atomic::Ordering::Relaxed));
    // props29: remember their textures for the chunk loader.
    let mut texs: Vec<String> = found.iter().flat_map(|d| d.draws.iter().filter_map(|(_, _, t, _)| t.clone()).chain(d.extra.iter().flat_map(|e| [e.0.clone(), e.1.clone()]).flatten())).collect();
    texs.sort_by_key(|t| t.to_ascii_lowercase());
    texs.dedup_by_key(|t| t.to_ascii_lowercase());
    if let Ok(mut m) = chunk_tex().lock() {
        m.insert(name.to_ascii_lowercase(), texs);
    }
    if let Ok(mut r) = registry().lock() {
        r.extend(found);
    }
}

struct Prop {
    def: Arc<PropDef>,
    scale: Vec3,
    pos: Vec3,
    rot: Quat,
    vel: Vec3,
    spin: Vec3,
    awake: bool,
    moved: bool,
    tip: Option<(Vec3, f32, f32)>, // world30: tipping over (world axis, rad/s, rad left)
    hp38: f32,           // drive38: lamp post hit points (retail Streetlight 100)
    dislodged38: bool,   // drive38: broke loose from its base
    life38: Option<f32>, // drive38: seconds left before a dead lamp post goes (Lifetime_seconds 5)
    hidden38: bool,      // drive38: gone (lifetime over) until the prop resets far away
    late131: bool, // phys131b FLING131: this knock is a (one frame late) physics-car push
    wall131: Option<(Vec3, f32)>, // phys131b FLING131: static wall normal it hit + seconds the contact stays remembered
}

impl Prop {
    fn new(def: Arc<PropDef>) -> Self {
        let (scale, rot, pos) = def.base.to_scale_rotation_translation();
        let scale = if scale.is_finite() { scale.abs().max(Vec3::splat(0.01)) } else { Vec3::ONE };
        let hp130 = pole_hp130(&def).0; // phys130
        Self { def, scale, pos, rot, vel: Vec3::ZERO, spin: Vec3::ZERO, awake: false, moved: false, tip: None, hp38: hp130, dislodged38: false, life38: None, hidden38: false, late131: false, wall131: None }
    }

    fn half(&self) -> Vec3 {
        ((self.def.col_hi - self.def.col_lo) * 0.5 * self.scale).max(Vec3::splat(0.05)) // drive38: col box (= lo..hi except lamp posts)
    }

    fn center(&self) -> Vec3 {
        self.pos + self.rot * ((self.def.col_lo + self.def.col_hi) * 0.5 * self.scale) // drive38
    }

    fn transform(&self) -> Mat4 {
        if self.moved { Mat4::from_scale_rotation_translation(self.scale, self.rot, self.pos) } else { self.def.base }
    }

    /// Half height of the rotated box along world Y.
    fn extent_y(&self) -> f32 {
        let h = self.half();
        (self.rot * Vec3::X).y.abs() * h.x + (self.rot * Vec3::Y).y.abs() * h.y + (self.rot * Vec3::Z).y.abs() * h.z
    }

    fn knock(&mut self, dv: Vec3, seed: u32) {
        if !dv.is_finite() {
            return;
        }
        let light = self.def.mass < 200.0;
        let dvh = dv.with_y(0.0);
        let s = dvh.length();
        if self.def.pole38 {
            // drive38: a lamp post only moves once broken loose; then it falls over away from the hit, about its base.
            // Initial fall rate from the hit GUESSED (s / height); gravity speeds it up in step().
            if !self.dislodged38 {
                return;
            }
            if pole131_on() && self.late131 && s > 1e-3 {
                // phys131b POLE131: a late physics push does not stack on the base speed it already gave
                let u = dvh / s;
                let cur = self.vel.dot(u).max(0.0);
                if s * 0.5 > cur { self.vel += u * (s * 0.5 - cur); }
            } else {
            self.vel += dvh * 0.5; // GUESSED: the base is shoved, most of the hit goes into the fall
            }
            if self.tip.is_none() && s > 0.3 && self.extent_y() > 0.8 * self.half().y {
                let hgt = (self.def.col_hi.y - self.def.col_lo.y).max(1.0);
                self.tip = Some((Vec3::Y.cross(dvh / s).normalize_or_zero(), (s / hgt).clamp(0.3, 3.0), std::f32::consts::FRAC_PI_2));
            }
            self.awake = true;
            self.moved = true;
            return;
        }
        // phys130 PROP130: a wooden shipping crate takes the car's speed, no restitution bonus (obstacle_push used 1 + 0.15).
        let dv = if prop130_on() && self.def.crate130 { dv / 1.15 } else { dv };
        let s = if fling131_on() && self.late131 {
            // phys131b FLING131: no stacking of late pushes, nothing into a touched wall, no upward fling from the contact normal.
            let mut dv = Vec3::new(dv.x, dv.y.min(0.5), dv.z);
            if let Some((n, _)) = self.wall131 {
                let d = dv.dot(n);
                if d < 0.0 {
                    dv -= n * d;
                }
            }
            let dh = dv.with_y(0.0);
            let sh = dh.length();
            let mut add = 0.0;
            if sh > 1e-3 {
                let u = dh / sh;
                add = (sh - self.vel.dot(u).max(0.0)).max(0.0);
                self.vel += u * add;
            }
            self.vel.y += dv.y;
            add
        } else {
            self.vel += dv;
            s
        };
        if sr_collision::propmass30_on() {
            // world30: no arcade fling. A tall light prop (trash can, barrel) pushed hard enough tips over away from
            // the push (quarter turn, then it lies on its side); a slow push only slides/nudges it. Car hits (> 6 m/s)
            // keep a small hop + tumble. GUESSED thresholds (retail = Havok rigid bodies, no table).
            let h = self.half();
            let tall = h.y > 1.15 * h.x.min(h.z);
            if light && s > 1.6 && tall && self.tip.is_none() && self.extent_y() > 0.8 * h.y {
                let dir = dvh.normalize_or_zero(); /* phys131b: s may be the added part */
                self.tip = Some((Vec3::Y.cross(dir).normalize_or_zero(), (s * 1.5).clamp(3.0, 9.0), std::f32::consts::FRAC_PI_2));
            }
            if light && s > 6.0 {
                let dir = dvh.normalize_or_zero(); /* phys131b: s may be the added part */
                let jitter = ((seed.wrapping_mul(2_654_435_761) >> 16) as f32 / 65535.0 - 0.5) * 2.0;
                self.spin += Vec3::Y.cross(dir) * ((s - 6.0) * 0.8).min(6.0) + Vec3::Y * jitter * (s * 0.2).min(2.5);
                self.vel.y += ((s - 6.0) * 0.15).min(2.0);
            }
            self.awake = true;
            self.moved = true;
            return;
        }
        if light && s > 1.2 {
            let dir = dvh.normalize_or_zero(); /* phys131b: s may be the added part */
            // Tip over away from the hit, a little random yaw; light things hop.
            let jitter = ((seed.wrapping_mul(2_654_435_761) >> 16) as f32 / 65535.0 - 0.5) * 2.0;
            self.spin += Vec3::Y.cross(dir) * (s * 1.4).min(14.0) + Vec3::Y * jitter * (s * 0.4).min(5.0);
            self.vel.y += (s * 0.25).min(4.0) * (30.0 / self.def.mass.max(1.0)).sqrt().min(1.5);
        }
        self.awake = true;
        self.moved = true;
    }

    fn step(&mut self, dt: f32, physics: &PhysicsWorld) {
        if !self.awake {
            return;
        }
        let light = self.def.mass < 200.0;
        self.vel.y -= GRAVITY * dt;
        if let Some((n, t)) = self.wall131 { self.wall131 = (t > dt).then_some((n, t - dt)); } // phys131b FLING131
        if prop130_on() {
            // phys130 PROP130: a moving prop stops on static walls / fences (ray from its centre along the move, half width ahead).
            let vh = self.vel.with_y(0.0);
            let sp = vh.length();
            if sp > 0.2 {
                let d = vh / sp;
                let h = self.half();
                let reach = h.x.min(h.z) * 0.9 + sp * dt;
                let c = self.center();
                let hit = [0.0f32, 0.5].iter().find_map(|&up| physics.raycast_static(c + Vec3::Y * (up * self.extent_y()).min(0.6), d, reach).filter(|x| x.normal.y.abs() < 0.5));
                if let Some(x) = hit {
                    let n = x.normal.with_y(0.0).normalize_or_zero();
                    if fling131_on() { self.wall131 = Some((n, 0.3)); } // phys131b: remember the wall (pushes into it are dropped)
                    let vn = self.vel.dot(n);
                    if vn < 0.0 {
                        self.vel -= n * vn * 1.2; /* restitution 0.2 GUESSED */
                        self.vel.x *= 0.7;
                        self.vel.z *= 0.7;
                        self.spin *= 0.5;
                        log::debug!("phys130 prop130: '{}' hit a wall at {:.1?} (was {sp:.1} m/s)", self.def.name, x.point);
                    }
                }
            }
        }
        self.pos += self.vel * dt;
        let w = self.spin.length();
        if w > 1e-4 {
            self.rot = (Quat::from_axis_angle(self.spin / w, w * dt) * self.rot).normalize();
        }
        // world30: tipping over about the bottom edge (pivot = the low edge on the push side; the centre swings down).
        let mut tipping = false;
        if let Some((axis, rate, left)) = self.tip {
            let a = (rate * dt).min(left);
            if axis != Vec3::ZERO && a > 0.0 {
                let c0 = self.center();
                let dir = axis.cross(Vec3::Y).normalize_or_zero(); // push direction
                let h = self.half();
                let pivot = if pole131_on() && self.def.pole38 {
                    // phys131b POLE131: the pivot is the shaft's bottom end (was under the box centre: once tilted that point
                    // lies under the pole's middle, so the base swung up into the air)
                    c0 - (self.rot * Vec3::Y) * h.y + dir * h.x.min(h.z)
                } else { Vec3::new(c0.x, c0.y - self.extent_y(), c0.z) + dir * h.x.min(h.z) };
                let q = Quat::from_axis_angle(axis, a);
                let c1 = pivot + q * (c0 - pivot);
                self.rot = (q * self.rot).normalize();
                self.pos += c1 - self.center();
                tipping = true;
            }
            // drive38: a falling pole: angular acceleration of a rod about its end, 3 g sin(fallen) / (2 L).
            let rate = if self.def.pole38 {
                let hgt = (self.def.col_hi.y - self.def.col_lo.y).max(1.0);
                let fallen = std::f32::consts::FRAC_PI_2 - (left - a) + 0.05;
                rate + 1.5 * GRAVITY / hgt * fallen.sin() * dt
            } else {
                rate * (1.0 + 2.5 * dt)
            };
            self.tip = if left - a > 1e-3 { Some((axis, rate, left - a)) } else { None };
        }
        let c = self.center();
        // drive38: from the bottom of the box (a lamp post's centre is ~7 m up: the ray from the centre found no ground and
        // the pole froze upright).
        let ray_from = if self.def.pole38 && pole131_on() && self.tip.is_some() {
            let b = c - (self.rot * Vec3::Y) * self.half().y; /* phys131b POLE131: ground under the base end while it topples */
            Vec3::new(b.x, c.y - self.extent_y(), b.z)
        } else if self.def.pole38 { Vec3::new(c.x, c.y - self.extent_y(), c.z) } else { c };
        let ground = physics.raycast_static(ray_from + Vec3::Y * 1.5, Vec3::NEG_Y, 6.0).map(|g| g.point.y);
        // phys130 PROP130: nothing within 6 m below (over the water / a drop) -> look 80 m down; nothing at all -> keep falling
        // (hidden 12 m under its rest height) instead of freezing in the air.
        let ground = if ground.is_none() && prop130_on() && self.moved { physics.raycast_static(ray_from + Vec3::Y * 1.5, Vec3::NEG_Y, 80.0).map(|g| g.point.y) } else { ground };
        if ground.is_none() && prop130_on() && self.moved {
            if self.pos.y < self.def.base.w_axis.y - 12.0 {
                self.vel = Vec3::ZERO;
                self.spin = Vec3::ZERO;
                self.awake = false;
                self.hidden38 = true;
                log::info!("phys130 prop130: '{}' fell away (no ground) -> hidden", self.def.name);
            }
            return;
        }
        let Some(ground) = ground else {
            // No collision under it (not streamed / fell off): rest where it is.
            self.vel = Vec3::ZERO;
            self.spin = Vec3::ZERO;
            self.awake = false;
            return;
        };
        let low = c.y - self.extent_y();
        // phys131b POLE131: a toppling pole's base does not climb a curb / fence foot (> 0.3 m up): it stops there.
        let ground = if pole131_on() && self.def.pole38 && self.tip.is_some() && ground > low + 0.3 { self.vel = Vec3::ZERO; low } else { ground };
        let on_ground = low <= ground + 0.02;
        if (self.def.crate130 || self.def.pole38) && fling131_log() { log::info!("phys131b fling131: '{}' pos {:.2?} vel {:.2?} spin {:.1} ground {ground:.2} low {low:.2} on {on_ground} up {:.2?} tip {:?}", self.def.name, self.pos, self.vel, self.spin.length(), self.rot * Vec3::Y, self.tip.map(|t| (t.1, t.2))); } // phys131b QA log
        if low < ground {
            self.pos.y += ground - low;
            if self.vel.y < 0.0 {
                self.vel.y = if self.vel.y < -2.0 && light { -self.vel.y * 0.25 } else { 0.0 };
            }
        }
        if on_ground {
            // Sliding friction (a dumpster on its wheels stops fast too) and spin damping.
            let mu = if prop130_on() && self.def.crate130 { 1.0 } else if light { 0.55 } else { 0.9 }; // phys130: retail crate Friction 1
            let vh = self.vel.with_y(0.0);
            let sp = vh.length();
            let dec = mu * GRAVITY * dt;
            self.vel = if sp > dec { self.vel - vh / sp * dec } else { Vec3::new(0.0, self.vel.y, 0.0) };
            self.spin *= (-5.0 * dt).exp();
            if tipping {
                // world30: the tip rotation owns the pose this frame.
            } else if self.def.pole38 {
                // drive38: a fallen lamp post rolls about its shaft until the arm lies flat (not sticking up into the air).
                let shaft = self.rot * Vec3::Y;
                let arm_l = ((self.def.lo + self.def.hi) - (self.def.col_lo + self.def.col_hi)) * 0.5 * self.scale;
                let arm = self.rot * Vec3::new(arm_l.x, 0.0, arm_l.z);
                let u = (arm - shaft * arm.dot(shaft)).normalize_or_zero();
                let side = shaft.cross(Vec3::Y).normalize_or_zero();
                let mut rolled = true;
                if u != Vec3::ZERO && side != Vec3::ZERO && shaft.y.abs() < 0.5 {
                    let h = if u.dot(side) >= 0.0 { side } else { -side };
                    let fix = Quat::from_rotation_arc(u, h);
                    let k = (4.0 * dt).min(1.0);
                    self.rot = (Quat::IDENTITY.slerp(fix, k) * self.rot).normalize();
                    rolled = u.dot(h) > 0.995;
                }
                if sp < 0.05 && rolled && self.vel.y.abs() < 0.1 {
                    self.vel = Vec3::ZERO;
                    self.spin = Vec3::ZERO;
                    self.awake = false;
                }
            } else {
            // Settle on the box face nearest to the ground.
            let axes = [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z];
            let down = axes.iter().copied().max_by(|a, b| (self.rot * *a).y.total_cmp(&(self.rot * *b).y).reverse()).unwrap_or(Vec3::NEG_Y);
            let cur = self.rot * down;
            let fix = Quat::from_rotation_arc(cur.normalize_or(Vec3::NEG_Y), Vec3::NEG_Y);
            let k = (8.0 * dt).min(1.0);
            self.rot = (Quat::IDENTITY.slerp(fix, k) * self.rot).normalize();
            if sp < 0.05 && self.spin.length() < 0.1 && cur.y < -0.995 && self.vel.y.abs() < 0.1 {
                self.vel = Vec3::ZERO;
                self.spin = Vec3::ZERO;
                self.awake = false;
                if self.def.crate130 { let r = self.def.base.w_axis.truncate(); log::info!("phys130 prop130: '{}' at rest {:.1?} = {:.1} m from its spot (ground {ground:.1})", self.def.name, self.pos, (self.pos - r).with_y(0.0).length()); }
            }
            } // world30
        }
        if !self.pos.is_finite() || !self.rot.is_finite() {
            *self = Prop::new(self.def.clone());
        }
    }
}

/// A body that shoves props by overlap: box centre, rotation, half extents, velocity.
#[derive(Clone, Copy)]
pub struct Shover {
    pub center: Vec3,
    pub rotation: Quat,
    pub half: Vec3,
    pub velocity: Vec3,
    /// A car (shoves heavy props too); false = a person (light props only).
    pub strong: bool,
}

impl DynProps {
    /// mods176 QA: nearest prop whose object name contains `n`.
    pub fn nearest176(&self, n: &str, p: Vec3) -> Option<(String, Vec3)> {
        let n = n.to_ascii_lowercase();
        self.props.iter().filter(|x| x.def.name.to_ascii_lowercase().contains(&n)).map(|x| (x.def.name.clone(), x.def.base.w_axis.truncate())).min_by(|a, b| a.1.distance(p).total_cmp(&b.1.distance(p)))
    }
}
#[derive(Default)]
pub struct DynProps {
    props: Vec<Prop>,
    by_key: HashMap<String, usize>,
    twin138: std::collections::HashSet<(i32, i32, i32, u64)>, // world138 TWIN138: rest spot (5 cm) + model of the props taken
    twins138: u32,
    models: HashMap<u64, Option<GpuModel>>,
    tries: HashMap<u64, std::time::Instant>, // props29: first time the model was wanted (was a per-PROP counter: 600 hit in a few frames)
    pub knocks: u32,
    /// play150 MAYVAL150: level-object rows of the props knocked since the last look (act145_app.rs Mayhem takes them; capped).
    pub knocked150: Vec<String>,
    log_t: f32,
    /// world147 HYDRANT147: broken hydrants spraying water (prop index, base point, age s, emit accumulator).
    water147: Vec<(usize, Vec3, f32, f32)>,
    /// world147: water to emit this frame (base, drop count, strength 0..1), taken by app.rs into fx.
    pub water_out147: Vec<(Vec3, u32, f32)>,
    /// world147: STILWATER_HYDRANT147_TEST clock (QA only, -1 = done).
    test147: f32,
}

/// world147 HYDRANT147 (#260 USER s146 'fire hydrant stays upright when hit, retail sprays water'): VERIFIED retail data
/// (level_objects.xtbl 'Fire Hydrant': Weight 300, Anchored, Dislodge_Hitpoints 20 Dislodged_By cars / level objects / explosions,
/// Dislodge_Effect hydrant_wtr; effects.xtbl hydrant_wtr = hydrant_wtr.effectx, Ambient SFX_HYDRANT, Radius 5, Stop_Under_Car).
/// Ours: the 300 kg hydrant was not 'light' (< 200 kg) so a car hit only slid it, upright, no water. Now a car hit (> 3 m/s, GUESSED
/// mapping of the 20 hp) breaks it off: it tips over away from the hit and a water column sprays from the base for 30 s (GUESSED;
/// hydrant_wtr.effectx not decoded, look = drops + mist). Sound not done. STILWATER_HYDRANT147=0 = old.
pub fn hydrant147_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HYDRANT147").map_or(true, |v| v.trim() != "0"))
}

impl DynProps {
    pub fn new() -> Self {
        Self::default()
    }

    /// Obstacle boxes for the physics world (props near `focus`).
    pub fn obstacle_boxes(&self, focus: Vec3) -> Vec<ObstacleBox> {
        let mut out = Vec::new();
        for (i, p) in self.props.iter().enumerate() {
            let c = p.center();
            if c.distance_squared(focus) > boxdist131() * boxdist131() || p.hidden38 { // phys131: QA override
                continue;
            }
            out.push(ObstacleBox { id: ID_BASE + i as u32, center: c, rotation: p.rot, half: p.half(), velocity: p.vel, mass: if p.def.pole38 { p.def.mass } else if sr_collision::propmass30_on() { p.def.mass.min(999.0) } else { p.def.mass } }); // drive38: lamp post = retail Weight (obstacle_push uses a quarter: rod hit at its end) // world30: 2500 kg dumpster stays a light obstacle for cars (unchanged car feel)
        }
        out
    }

    /// drive38: (obstacle id, damage left before it dislodges) of the lamp posts near `focus` still on their base.
    pub fn breakables(&self, focus: Vec3) -> Vec<(u32, f32)> {
        self.props
            .iter()
            .enumerate()
            .filter(|(_, p)| p.def.pole38 && !p.dislodged38 && !p.hidden38 && p.center().distance_squared(focus) < BOX_DIST * BOX_DIST)
            .map(|(i, p)| (ID_BASE + i as u32, (p.hp38 - pole_hp130(&p.def).1).max(0.0)))
            .collect()
    }

    /// drive38: car hits on breakable props from the physics world: (id, damage, dislodged). Call before apply_pushes.
    pub fn apply_hits(&mut self, hits: &[(u32, f32, bool)]) {
        for &(id, dmg, broke) in hits {
            let Some(i) = id.checked_sub(ID_BASE).map(|i| i as usize) else { continue };
            let Some(p) = self.props.get_mut(i) else { continue };
            if !p.def.pole38 {
                continue;
            }
            p.hp38 = (p.hp38 - dmg).max(0.0);
            if broke || p.hp38 <= pole_hp130(&p.def).1 {
                p.dislodged38 = true;
            }
            if p.hp38 <= 0.0 && p.life38.is_none() {
                p.life38 = Some(pole_hp130(&p.def).2);
            }
            log::info!("drive38 lamp: '{}' hit dmg {dmg:.0} -> hp {:.0}{}{}", p.def.name, p.hp38, if p.dislodged38 { " DISLODGED" } else { "" }, if p.life38.is_some() { " dead (gone after its lifetime)" } else { "" });
        }
    }

    /// Velocity changes the physics cars gave prop boxes (ids >= ID_BASE).
    pub fn apply_pushes(&mut self, pushes: &[(u32, Vec3)]) {
        for &(id, dv) in pushes {
            let Some(i) = id.checked_sub(ID_BASE).map(|i| i as usize) else { continue };
            if let Some(p) = self.props.get_mut(i) { p.late131 = true; } // phys131b FLING131
            self.knock(i, dv);
            if let Some(p) = self.props.get_mut(i) { p.late131 = false; }
        }
    }

    fn knock(&mut self, i: usize, dv: Vec3) {
        let Some(p) = self.props.get_mut(i) else { return };
        let was = p.awake || p.moved;
        p.knock(dv, i as u32);
        if p.def.crate130 && fling131_log() { log::info!("phys131b fling131: '{}' push dv {:.2?} -> vel {:.2?}", p.def.name, dv, p.vel); } // phys131b QA log
        if !was && dv.length() > 1.0 {
            self.knocks += 1;
            if self.knocked150.len() < 256 { self.knocked150.push(p.def.lo150.clone().unwrap_or_default()); } // play150
            log::info!("world27 props: knocked '{}' ({:.0} kg) dv {:.1} m/s at {:.1?}", p.def.name, p.def.mass, dv.length(), p.pos);
        }
        // world147 HYDRANT147 (#260): a hydrant hit by a car breaks off, falls over, water sprays from the base
        let dvh = dv.with_y(0.0);
        if hydrant147_on() && dvh.length() > 3.0 && p.def.name.to_ascii_lowercase().contains("hydrant") && !self.water147.iter().any(|w| w.0 == i) {
            let s = dvh.length();
            let base = p.center() - Vec3::Y * p.extent_y();
            if p.tip.is_none() { p.tip = Some((Vec3::Y.cross(dvh / s).normalize_or_zero(), (s * 0.5).clamp(2.0, 8.0), std::f32::consts::FRAC_PI_2)); }
            p.vel.y += (s * 0.08).min(1.5);
            p.awake = true;
            p.moved = true;
            log::info!("hydrant147: '{}' broken off at {:.1?} (dv {s:.1} m/s) -> falls over, water", p.def.name, base);
            self.water147.push((i, base, 0.0, 0.0));
        }
        let Some(p) = self.props.get(i) else { return };
        // Whatever sits on it (trash can lids) goes with it.
        let (c, top, r) = (p.center(), p.center().y + p.extent_y(), p.half().x.max(p.half().z));
        if dv.length() > 1.0 {
            let ride: Vec<usize> = self
                .props
                .iter()
                .enumerate()
                .filter(|(j, q)| *j != i && !q.awake && (q.center() - c).with_y(0.0).length() < r + 0.1 && (q.center().y - q.extent_y() - top).abs() < 0.35)
                .map(|(j, _)| j)
                .collect();
            for j in ride {
                self.props[j].knock(dv * 1.1 + Vec3::Y * 1.0, j as u32);
            }
        }
    }

    /// Per frame: take new props from the chunk builder, upload models near `focus`, shove props with
    /// `shovers` (traffic cars, the walking player), step the awake ones.
    pub fn update(&mut self, dt: f32, focus: Vec3, renderer: &mut Renderer, physics: &PhysicsWorld, shovers: &[Shover]) {
        crate::propmod::upload_textures(renderer); // propmod (USER s160)
        if let Ok(mut r) = registry().try_lock() {
            for def in r.drain(..) {
                match self.by_key.get(&def.key) {
                    Some(&i) => {
                        if !self.props[i].moved {
                            self.props[i] = Prop::new(def);
                        }
                    }
                    None => {
                        /* world138 TWIN138 (#181): the same prop is in two resident chunks (FenceCnstrA85 sr_chunk02 == 3gFenceCnstrA85
                           sr_chunk03, job world12 14752: both knocked = car hit 1400 kg, one copy could stay standing) -> keep the first. */
                        if sr_collision::pole138_on() {
                            let w = def.base.w_axis.truncate();
                            let q = ((w.x * 20.0).round() as i32, (w.y * 20.0).round() as i32, (w.z * 20.0).round() as i32, def.model_key);
                            if self.twin138.contains(&q) { self.twins138 += 1; if self.twins138 % 100 == 1 { log::info!("world138 twin138: '{}' already a prop at {:.1?} ({} twins skipped)", def.name, w, self.twins138); } continue; }
                            self.twin138.insert(q);
                        }
                        if std::env::var("STILWATER_PROP_LOG").is_ok() { log::info!("props29 prop {} at {:?}", def.name, def.base.w_axis.truncate()); } // props29 debug
                        self.by_key.insert(def.key.clone(), self.props.len());
                        self.props.push(Prop::new(def));
                    }
                }
            }
        }
        let dt = dt.clamp(0.0, 0.05);
        // Models: shared per geometry, uploaded near the focus (wait for the chunk textures, max ~10 s).
        let mut uploads = 0;
        let mut checked: std::collections::HashSet<u64> = std::collections::HashSet::new(); // props29: one check per model per frame
        for p in &self.props {
            if uploads >= 6 || self.models.get(&p.def.model_key).is_some_and(|m| m.is_some()) {
                continue;
            }
            if p.pos.distance_squared(focus) > DRAW_DIST * DRAW_DIST || !checked.insert(p.def.model_key) {
                continue;
            }
            // props29: wait for the textures up to 20 s of wall time since the model was first wanted.
            let tries = *self.tries.entry(p.def.model_key).or_insert_with(std::time::Instant::now);
            let ready = p.def.draws.iter().all(|(_, _, t, _)| t.as_deref().map_or(true, |t| renderer.has_texture(t)))
                && p.def.extra.iter().flat_map(|e| [&e.0, &e.1]).all(|t| t.as_deref().map_or(true, |t| renderer.has_texture(t))); // props29
            if !ready && tries.elapsed().as_secs_f32() < 20.0 {
                continue;
            }
            if std::env::var("STILWATER_PROP_LOG").is_ok() { log::info!("props29 upload {} ready {ready} waited {:.1}s texs {:?}", p.def.name, tries.elapsed().as_secs_f32(), p.def.draws.iter().map(|d| (d.2.clone(), d.2.as_deref().is_some_and(|t| renderer.has_texture(t)))).collect::<Vec<_>>()); } // props29 debug
            let draws: Vec<EntityDraw> = p
                .def
                .draws
                .iter()
                .enumerate()
                .map(|(k, (first, count, tex, glass))| {
                    // props29: decal-1 layer + normal map like the static chunk mesh (STILWATER_PROP29_LAYERS=0 = without).
                    let (second, normal) = if layers_on() { p.def.extra.get(k).cloned().unwrap_or_default() } else { (None, None) };
                    // world122 (#91/#106): the decal-1 layer on uv1 only inside 0..1 (static chunk rule); wrapped, it tiled the
                    // newspaper logos over every face of the news boxes and dirt bands over the junk fridges. STILWATER_PROPDECAL122=0 = old.
                    let second = if on122("STILWATER_PROPDECAL122") { second.map(|t| format!("{}{t}", sr_render::entity::CLAMP122)) } else { second };
                    EntityDraw {
                        first: *first,
                        count: *count,
                        texture: tex.clone(),
                        second,
                        normal,
                        shade: if *glass { EntityShade::Glass } else { EntityShade::Lit },
                        // render55: chain-link / barbed / picket fence panels are cut-outs (same alpha hint as the static chunk)
                        alpha_cutoff: if sr_collision::fence55_on() && tex.as_deref().is_some_and(fence55_alpha) { 0.5 } else { 0.0 },
                        ..Default::default()
                    }
                })
                .collect();
            let m = renderer.upload_model(&format!("prop27 {}", p.def.name), &p.def.vertices, &p.def.indices, &draws);
            self.models.insert(p.def.model_key, m);
            uploads += 1;
        }
        // Shoves by overlap (traffic cars have no physics sweep; the walking player kicks light props).
        let mut kicks: Vec<(usize, Vec3, Vec3)> = Vec::new();
        let mut pole_breaks: Vec<(usize, f32)> = Vec::new(); // drive38
        for (i, p) in self.props.iter().enumerate() {
            let c = p.center();
            if c.distance_squared(focus) > BOX_DIST * BOX_DIST {
                continue;
            }
            let r = p.half().x.min(p.half().z);
            for s in shovers {
                let l = s.rotation.inverse() * (c - s.center);
                if l.y.abs() > s.half.y + p.half().y + 0.3 {
                    continue;
                }
                let (ex, ez) = (s.half.x + r, s.half.z + r);
                if l.x.abs() >= ex || l.z.abs() >= ez {
                    continue;
                }
                let (dx, dz) = (ex - l.x.abs(), ez - l.z.abs());
                let n_local = if dx < dz { Vec3::X * l.x.signum() } else { Vec3::Z * l.z.signum() };
                let n = (s.rotation * n_local).with_y(0.0).normalize_or_zero();
                let depth = dx.min(dz);
                let closing = (s.velocity - p.vel).dot(n);
                if closing <= 0.3 {
                    continue;
                }
                if p.def.mass > push105_heavy() && !s.strong {
                    continue; // a person does not shove a dumpster (push105: nor a couch / table / barber chair)
                }
                if p.def.pole38 && !p.dislodged38 {
                    // drive38: a traffic car (GUESSED 1500 kg) breaks a lamp post loose only with the same damage rule as the
                    // player's car (sr-physics obstacle_push); weaker contacts leave it standing.
                    let dmg = ((1500.0 * closing - 1000.0) / 100.0).max(0.0);
                    if !s.strong || dmg < p.hp38 - pole_hp130(&p.def).1 {
                        continue;
                    }
                    pole_breaks.push((i, dmg));
                }
                if sr_collision::propmass30_on() {
                    // world30 (user s30 item 6): momentum exchange with the retail prop mass (level_objects.xtbl Weight)
                    // instead of 'prop takes 1.15x the shover's speed' (a 15 kg can flew ~13 m off a sprint).
                    // Shover mass GUESSED: person 80 kg, car 1500 kg; restitution 0.1. Newspaper machines / mattresses:
                    // Movable_By_Humans false in retail.
                    let pn = p.def.name.to_ascii_lowercase();
                    // drive34: anchored props cars dislodge (hydrants, signs, benches, newspaper stands, lamp posts...)
                    // are Movable_By_Humans false too: a person leaning on them does not move them.
                    let anchored34 = ["newsstand", "hydrant", "trafficsig", "trfcsign", "trfcsgn", "mailbox", "parkingmeter", "bench", "phonebooth", "lamppost", "busstop"].iter().any(|k| pn.contains(k));
                    if !s.strong && (pn.contains("newsbox") || pn.contains("mattress") || anchored34) {
                        continue;
                    }
                    if !s.strong && !p.def.human119 {
                        continue; // world119: retail Movable_By_Humans false
                    }
                    let ms = if s.strong { 1500.0 } else { 80.0 };
                    let share = ms / (ms + p.def.mass.max(1.0));
                    // a person leans in: overlap resolved by at most what the share allows (heavy props barely move)
                    // a person's push is a lean, not a hit: at most 3 m/s into the prop (GUESSED, Havok character
                    // proxy strength; job 3027 sprint 10 m/s gave 6.1 m/s = can slid ~7 m)
                    let dvn = if s.strong { closing * 1.1 * share } else { (closing * 1.1 * share).min(push119_cap() - p.vel.dot(n)).max(0.0) }; // world119: cap // human: prop speed along the push <= 3 m/s over the whole contact
                    kicks.push((i, n * dvn, n * depth * share.max(0.2)));
                    continue;
                }
                kicks.push((i, n * closing * 1.15, n * depth));
            }
        }
        for (i, dmg) in pole_breaks {
            self.apply_hits(&[(ID_BASE + i as u32, dmg, true)]); // drive38
        }
        // world147 QA: STILWATER_HYDRANT147_TEST=1 - 12 s after a hydrant is within 25 m of the focus, one car-style hit (8 m/s, +x) on it.
        if hydrant147_on() && self.test147 >= 0.0 && std::env::var("STILWATER_HYDRANT147_TEST").is_ok() {
            if let Some(i) = self.props.iter().position(|p| p.def.name.to_ascii_lowercase().contains("hydrant") && p.pos.distance(focus) < 25.0) {
                self.test147 += dt;
                if self.test147 > 12.0 { self.test147 = -1.0; log::info!("hydrant147 TEST: hit '{}' at {:.1?}", self.props[i].def.name, self.props[i].pos); self.knock(i, Vec3::new(8.0, 0.0, 0.0)); }
            }
        }
        for (i, dv, push) in kicks {
            self.props[i].pos += push;
            self.knock(i, dv);
        }
        for p in &mut self.props {
            if p.awake && p.pos.distance_squared(focus) < DRAW_DIST * DRAW_DIST {
                p.step(dt, physics);
            }
        }
        // world147 HYDRANT147: water columns of broken hydrants (50 drops/s, last 5 s weaken; GUESSED)
        self.water_out147.clear();
        for w in &mut self.water147 {
            if (w.2 + dt).floor() != w.2.floor() && let Some(p) = self.props.get(w.0) { log::info!("hydrant148: '{}' t {:.0} pos {:.2?} vel {:.2?} awake {} hidden {} tip {}", p.def.name, w.2 + dt, p.pos, p.vel, p.awake, p.hidden38, p.tip.is_some()); } // look148 diag (#260)
            w.2 += dt;
            w.3 += 50.0 * dt;
            let n = w.3.floor();
            w.3 -= n;
            let k = ((30.0 - w.2) / 5.0).clamp(0.0, 1.0);
            if n > 0.0 && w.1.distance_squared(focus) < 120.0 * 120.0 { self.water_out147.push((w.1, n as u32, k)); }
        }
        self.water147.retain(|w| w.2 < 30.0);
        { // play150 HYDRSND150 (#260): retail effects.xtbl hydrant_wtr <Ambient> SFX_HYDRANT = looping water sound at the base
          // (foley.xtbl: bank 'Other Streaming', 4 variants, sphere 1..30 m, Vol 0.55, VERIFIED) while the water runs. STILWATER_HYDRSND150=0 = silent.
            static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            static WAS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if *ON.get_or_init(|| std::env::var("STILWATER_HYDRSND150").map_or(true, |v| v.trim() != "0")) {
                let want: Vec<(u32, &str, Vec3, f32)> = self.water147.iter().filter(|w| w.1.distance_squared(focus) < 35.0 * 35.0).map(|w| (w.0 as u32, "SFX_HYDRANT", w.1 + Vec3::Y * 0.5, 1.0)).collect();
                if WAS.swap(!want.is_empty(), std::sync::atomic::Ordering::Relaxed) || !want.is_empty() { crate::sfx::loops35("hydrant150", &want); }
            }
        }
        // drive38: a dead lamp post goes after its retail Lifetime_seconds (5 s).
        for p in &mut self.props {
            if let Some(t) = p.life38.as_mut() {
                *t -= dt;
                if *t <= 0.0 && !p.hidden38 {
                    p.hidden38 = true;
                    log::info!("drive38 lamp: '{}' gone (lifetime) at {:.1?}", p.def.name, p.center());
                }
            }
        }
        // Far away: back to the rest pose (retail respawns props), free nothing (models are shared).
        for p in &mut self.props {
            if p.moved && p.pos.distance_squared(focus) > (DRAW_DIST * 1.5).powi(2) {
                *p = Prop::new(p.def.clone());
            }
        }
        if let Ok(mut g) = PROP_POS.try_lock() {
            g.clear();
            g.extend(self.props.iter().filter(|p| !p.moved && p.pos.distance_squared(focus) < 50.0 * 50.0).map(|p| p.center()));
        }
        if let Ok(mut g) = FENCE_POS.try_lock() {
            g.clear(); // render55
            g.extend(self.props.iter().filter(|p| !p.moved && p.pos.distance_squared(focus) < 50.0 * 50.0 && sr_collision::fence55_mass(&p.def.name.to_ascii_lowercase()).is_some()).map(|p| p.center()));
        }
        self.log_t += dt;
        if self.log_t > 5.0 {
            self.log_t = 0.0;
            let near = self.props.iter().filter(|p| p.pos.distance_squared(focus) < DRAW_DIST * DRAW_DIST).count();
            let moved = self.props.iter().filter(|p| p.moved).count();
            log::info!("world27 props: {} known, {near} near, {} models, {moved} moved, knocks {}", self.props.len(), self.models.values().filter(|m| m.is_some()).count(), self.knocks);
        }
    }

    /// cine122 (SR1 #90): cutscene draw - like `instances`, minus the props on the cutscene hide list (`CS_PROPS122`);
    /// QA STILWATER_PROPS122_QA=1 logs the props within 4 m of the cutscene camera (every 0.5 s of cutscene time).
    pub fn instances_cs122(&self, focus: Vec3, cs: &str, t: f32, cam: Vec3) -> Vec<EntityInstance<'_>> {
        if std::env::var("STILWATER_PROPS122_QA").is_ok() {
            static LAST: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
            let slot = (t * 2.0) as i32;
            if LAST.swap(slot, std::sync::atomic::Ordering::Relaxed) != slot {
                for p in self.props.iter().filter(|p| p.pos.distance(cam) < 4.0 || p.def.base.w_axis.truncate().distance(cam) < 4.0) {
                    let rest = p.def.base.w_axis.truncate();
                    log::info!("props122 qa: {cs} t {t:.2} cam ({:.2},{:.2},{:.2}) prop {} '{}' rest ({:.2},{:.2},{:.2}) pos ({:.2},{:.2},{:.2}) pole38 {} moved {} dislodged {} hidden {} hp {:.0} box {:?}..{:?} scale {:?}",
                        cam.x, cam.y, cam.z, p.def.key, p.def.name, rest.x, rest.y, rest.z, p.pos.x, p.pos.y, p.pos.z, p.def.pole38, p.moved, p.dislodged38, p.hidden38, p.hp38, p.def.lo, p.def.hi, p.scale);
                }
            }
        }
        self.props
            .iter()
            .filter(|p| p.pos.distance_squared(focus) < DRAW_DIST * DRAW_DIST && !p.hidden38 && !cs_hidden122(cs, p.def.base.w_axis.truncate()))
            .filter_map(|p| {
                let model = self.models.get(&p.def.model_key)?.as_ref()?;
                Some(EntityInstance { model, transform: p.transform(), palette: None, paint: [1.0; 3] })
            })
            .collect()
    }

    pub fn instances(&self, focus: Vec3) -> Vec<EntityInstance<'_>> {
        self.props
            .iter()
            .filter(|p| p.pos.distance_squared(focus) < DRAW_DIST * DRAW_DIST && !p.hidden38) // drive38
            .filter_map(|p| {
                let model = self.models.get(&p.def.model_key)?.as_ref()?;
                Some(EntityInstance { model, transform: p.transform(), palette: None, paint: [1.0; 3] })
            })
            .collect()
    }
}

/// world119 PUSH119 (SR1_ISSUES #48 'barrels and the TV get flung when walked into'): a walking person's push moves a
/// prop at most 1.2 m/s along the push (was 3 m/s; below the 1.6 m/s tip-over threshold, so a person no longer topples
/// or flings props - he slides them). GUESSED (retail = Havok character proxy, no number in the data).
/// STILWATER_PUSH119=0 = old 3 m/s.
fn push119_cap() -> f32 {
    static V: OnceLock<f32> = OnceLock::new();
    *V.get_or_init(|| if std::env::var("STILWATER_PUSH119").as_deref() == Ok("0") { 3.0 } else { 1.2 })
}

/// push105 (s105, USER SR1 #5 'props too light, walking into a couch pushes it'): a walking person (no car) does
/// not slide props heavier than this. Old: > 200 kg, and the retail Couch is exactly 200 kg (level_objects.xtbl
/// Weight, VERIFIED) -> it slid ~1.5 m/s. GUESSED: person push ~600 N vs floor friction mu 0.5 -> ~120 kg (couch 200,
/// Table 150, ChairBarber 200 stay; ChairWood 35, Trashcan 50, Barrel 75, stove 110 still move).
/// STILWATER_PUSH105=0 = old 200 kg limit.
fn push105_heavy() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| if std::env::var("STILWATER_PUSH105").as_deref() == Ok("0") { 200.0 } else { 120.0 })
}

/// cine122 (SR1 #90, follow-up #41): world props a cutscene's own set runs through (filled from the props122 QA log).
/// (cutscene, prop rest position). Like tree107's CS_TREES107: retail cannot show them there (an actor walks through,
/// the camera sits inside) - mechanism GUESSED (the scene's $Cutscene area box). STILWATER_CSPROP122=0 = old (drawn).
const CS_PROPS122: &[(&str, [f32; 3])] = &[];

pub fn csprop122_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CSPROP122").as_deref() != Ok("0"))
}

fn cs_hidden122(cs: &str, rest: Vec3) -> bool {
    csprop122_on() && CS_PROPS122.iter().any(|(n, q)| n.eq_ignore_ascii_case(cs) && Vec3::from_array(*q).distance(rest) < 0.5)
}
