// SPDX-License-Identifier: Apache-2.0
//! doors25: openable world doors (user s25 item 13).
//!
//! RETAIL (verified from data): store doors are chunk static objects with object flag 0x2000
//! (dynamic / level object; the same bit marks garage doors, alarms, safe doors). Their level
//! object type (static record +64) is a retail level_objects.xtbl door (DoorMetal / DoorWood /
//! DoorGlass / DoorPlastic: Anchored, actions start1 / start2 = swing one way / the other,
//! SFX_DOOR_OPEN). The mesh origin is ON THE HINGE (mid height), the leaf runs along local +X
//! or -X (1.2-1.3 m), local +Y up, ~0.27 m thick. They have no static (MOPP) collision.
//! GUESSED: swing dynamics (kinematic "pushed" leaf that keeps ahead of whoever walks / drives
//! into it from either side, max 100 deg, damped spring back to closed).
//!
//! Wiring: chunk.rs `build` calls [`extract`] (worker thread): door meshes are cut out of the
//! merged chunk mesh and registered; app.rs owns a [`WorldDoors`]: `update` per frame with the
//! pushers (player, peds, cars), `instances` into the entity list. STILWATER_DOORS=0 = off
//! (doors stay baked into the chunk, closed, as before).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use glam::{Mat4, Vec3};
use sr_render::{EntityDraw, EntityInstance, EntityShade, GpuModel, ModelVertex, Renderer};

/// Object flag: dynamic level object (doors, garage doors, alarms...).
const OBJ_DYNAMIC: u32 = 0x2000;
const MAX_ANGLE: f32 = 1.75; // ~100 deg
const DRAW_DIST: f32 = 90.0;

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DOORS").map_or(true, |v| v != "0"))
}

/// One door leaf, in hinge space (origin on the hinge, +Y up, leaf along `dir` * X).
pub struct DoorDef {
    pub key: String,
    pub name: String,
    /// Hinge-space model -> world (engine space).
    pub hinge: Mat4,
    pub dir: f32,
    pub width: f32,
    pub half_height: f32,
    pub vertices: Vec<ModelVertex>,
    pub indices: Vec<u32>,
    /// (first, count, texture, glass)
    pub draws: Vec<(u32, u32, Option<String>, bool)>,
}

fn registry() -> &'static Mutex<Vec<Arc<DoorDef>>> {
    static R: OnceLock<Mutex<Vec<Arc<DoorDef>>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

/// int160 BOWL160: doors of a custom building (bldmod .bld `door` lines) join the chunk swing doors (same swing / door115 rules).
/// The leaf name must contain "door" (door152 locks other names). Same key again = replaces the def (chunk reload).
pub fn register160(defs: Vec<DoorDef>) {
    if !enabled() || defs.is_empty() {
        return;
    }
    if let Ok(mut r) = registry().lock() {
        r.extend(defs.into_iter().map(Arc::new));
    }
}

fn door_candidate(o: &sr_chunk::StaticObject) -> bool {
    let n = o.name.to_ascii_lowercase();
    // door152: or the retail level-object type is a door (WH_BckDr = vk01 warehouse back door, *Dr / *DR names). STILWATER_DOORDR152=0 = old.
    let typed152 = sr_collision::doordr152_on() && o.lo_type.as_deref().is_some_and(sr_collision::door_type152);
    o.flags & OBJ_DYNAMIC != 0 && (n.contains("door") || typed152) && !n.contains("garage") && !n.contains("safe") && o.instance.is_some()
}

/// Worker thread: cut the chunk's swing doors out of its static mesh and register them.
pub fn extract(chunk: &mut sr_chunk::Chunk, name: &str) {
    if !enabled() {
        return;
    }
    let mut cands: Vec<(usize, String)> =
        chunk.objects.iter().filter(|o| door_candidate(o)).filter_map(|o| Some((o.instance?, o.name.clone()))).collect();
    // phys131c DOOR131 (#47): baked chunk-border copies of a swing door are cut too and merged into the owner door (same key).
    let mut owner131: HashMap<usize, &'static str> = HashMap::new();
    for o in chunk.objects.iter().filter(|o| o.flags & OBJ_DYNAMIC == 0) {
        let Some(inst) = o.instance else { continue };
        if let Some(k) = sr_collision::door_copy131(&o.name, inst) {
            log::info!("door131: {name} '{}' inst {inst} = copy of swing door {k} (cut, merged)", o.name);
            owner131.insert(inst, k);
            cands.push((inst, o.name.clone()));
        }
    }
    if cands.is_empty() {
        return;
    }
    let mut found = Vec::new();
    let mut cut = Vec::new();
    for (inst, oname) in cands {
        let Some(instance) = chunk.instances.get(inst) else { continue };
        let hinge = Mat4::from_cols_array_2d(&instance.world_matrix());
        if !hinge.is_finite() || hinge.determinant().abs() < 1e-4 {
            continue;
        }
        let inv = hinge.inverse();
        let mut verts = Vec::new();
        let mut idx = Vec::new();
        let mut draws = Vec::new();
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for (mi, m) in chunk.meshes.iter().enumerate().filter(|(_, m)| m.instance == inst) {
            cut.push(mi);
            let base = verts.len() as u32;
            for (k, p) in m.positions.iter().enumerate() {
                let lp = inv.transform_point3(Vec3::from(*p));
                lo = lo.min(lp);
                hi = hi.max(lp);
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
                idx.extend(src.iter().map(|i| i + base));
                let tex = s.texture.and_then(|t| chunk.texture_name(t)).map(str::to_owned);
                let glass = tex.as_deref().is_some_and(|t| t.to_ascii_lowercase().contains("glass"));
                draws.push((first, s.index_count, tex, glass));
            }
        }
        // Plausible leaf: 0.5-2.0 m wide, 1.6-3.4 m tall, thin, hinge (origin) at one end.
        let leaf = |lo: Vec3, hi: Vec3| {
            let (w, h, t) = (hi.x - lo.x, hi.y - lo.y, hi.z - lo.z);
            let dir = if hi.x.abs() > lo.x.abs() { 1.0 } else { -1.0 };
            let hinge_end = if dir > 0.0 { lo.x } else { hi.x };
            (w, h, t, dir, hinge_end, (0.5..2.0).contains(&w) && (1.6..3.4).contains(&h) && t < 0.45 && hinge_end.abs() < 0.2 && !idx.is_empty())
        };
        let mut hinge = hinge;
        if !leaf(lo, hi).5 && let Some((h2, lo2, hi2)) = upright156(hinge, &mut verts, lo, hi) {
            // only where the retail door table has an openable door at the turned leaf's centre (else: skipped as before)
            let (w2, _, _, d2, _, ok2) = leaf(lo2, hi2);
            let mid2 = h2.transform_point3(Vec3::new(w2 * 0.5 * d2, 0.0, 0.0));
            let retail = ok2 && crate::doors150::find(mid2).is_some();
            log::info!("cribdoor156: {name} '{oname}' inst {inst} leaf modelled on its side: turned upright, local lo {lo2:.2} hi {hi2:.2} mid {mid2:.2} leaf {ok2} retail door {retail} -> {}", if retail { "DOOR" } else { "skip" });
            if retail {
                (hinge, lo, hi) = (h2, lo2, hi2);
            }
        }
        let (w, h, t, dir, hinge_end, ok) = leaf(lo, hi);
        log::info!(
            "doors25: {name} '{oname}' inst {inst} w {w:.2} h {h:.2} t {t:.2} dir {dir} hinge_end {hinge_end:.2} at {:.1?} -> {}",
            hinge.w_axis.truncate(),
            if ok { "DOOR" } else { "skip" }
        );
        if !ok {
            cut.retain(|&mi| chunk.meshes[mi].instance != inst);
            continue;
        }
        found.push(Arc::new(DoorDef {
            key: owner131.get(&inst).map_or_else(|| format!("{}#{inst}", name.to_ascii_lowercase()), |k| k.to_string()), // phys131c DOOR131
            name: oname,
            hinge,
            dir,
            width: w.max(0.5),
            half_height: (h * 0.5).max(0.8),
            vertices: verts,
            indices: idx,
            draws,
        }));
    }
    if found.is_empty() {
        return;
    }
    let mut keep = 0usize;
    let meshes = std::mem::take(&mut chunk.meshes);
    for (mi, m) in meshes.into_iter().enumerate() {
        if !cut.contains(&mi) {
            chunk.meshes.push(m);
            keep += 1;
        }
    }
    let _ = keep;
    if let Ok(mut r) = registry().lock() {
        r.extend(found);
    }
}

/// int156 CRIBDOOR156 (life153 door152 leftover, the crib front door sr_chunk04b 'CribDoorF', retail door table hand door 645.2,-2.3,-156.0):
/// its mesh is modelled on its side (local X = world up: w 2.57 = height, h 1.35 = width), so the leaf rule skipped it and the door
/// stayed a solid part of the wall. Turns the hinge frame so local +Y is the instance axis nearest world up, +X the longer of the two
/// others, then the same leaf rule; the origin moves to mid height on the hinge line. Only for a leaf the plain rule rejects.
/// STILWATER_CRIBDOOR156=0 = old.
fn upright156(hinge: Mat4, verts: &mut [ModelVertex], lo: Vec3, hi: Vec3) -> Option<(Mat4, Vec3, Vec3)> {
    static ON: OnceLock<bool> = OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_CRIBDOOR156").as_deref() != Ok("0")) || verts.is_empty() {
        return None;
    }
    let cols = [hinge.x_axis.truncate().normalize_or_zero(), hinge.y_axis.truncate().normalize_or_zero(), hinge.z_axis.truncate().normalize_or_zero()];
    let up = (0..3).max_by(|&a, &b| cols[a].y.abs().total_cmp(&cols[b].y.abs()))?;
    if up == 1 || cols[up].y.abs() < 0.9 {
        return None;
    }
    let unit = [Vec3::X, Vec3::Y, Vec3::Z];
    let ext = hi - lo;
    let ny = unit[up] * cols[up].y.signum();
    let (i, j) = match up { 0 => (1, 2), _ => (0, 1) };
    let nx = if ext[i] >= ext[j] { unit[i] } else { unit[j] };
    let nz = nx.cross(ny);
    let m = glam::Mat3::from_cols(nx, ny, nz); // new local -> old local
    let r = m.transpose(); // old local -> new local
    let (mut lo2, mut hi2) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for v in verts.iter_mut() {
        let p = r * Vec3::from(v.pos);
        v.normal = (r * Vec3::from(v.normal)).to_array();
        v.pos = p.to_array();
        lo2 = lo2.min(p);
        hi2 = hi2.max(p);
    }
    let c = (lo2.y + hi2.y) * 0.5;
    for v in verts.iter_mut() {
        v.pos[1] -= c;
    }
    lo2.y -= c;
    hi2.y -= c;
    Some((hinge * Mat4::from_mat3(m) * Mat4::from_translation(Vec3::new(0.0, c, 0.0)), lo2, hi2))
}

struct Door {
    def: Arc<DoorDef>,
    model: Option<GpuModel>,
    tried: u32,
    angle: f32,
    vel: f32,
    side: f32,
    pushed: bool,
    /// door115: seconds the leaf stays open after the player opened it with the action key (counts down once he left).
    open115: f32,
    /// door115: the closed leaf's static collider is in the physics world.
    col115: bool,
    /// play150 DOORTAB150: retail icon (position, foot = kick door); None = not an openable door in retail.
    tab150: Option<(Vec3, bool)>,
    /// door152: scripted locked door (retail type Door*, name without "door", not in the retail door table): no prompt, not pushed,
    /// solid until a mission mesh mover of its chunk plays (vk01 hostage room 'WH_BckDr01' = mover vk01_locked_door).
    locked152: bool,
}

/// door152: chunks whose locked doors a mission mesh mover opened (mesh_mover_play_action), drained by `WorldDoors::update`.
static UNLOCK152: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// door152: mission script mesh_mover_play_action on a mover placed in `chunk` (cts $Chunk): its locked doors open.
pub fn unlock152(chunk: &str) {
    if let Ok(mut u) = UNLOCK152.lock() { u.push(chunk.trim().to_ascii_lowercase()); }
}

/// A body that pushes doors: position (feet or centre) and radius.
#[derive(Clone, Copy)]
pub struct Pusher {
    pub pos: Vec3,
    pub radius: f32,
}

#[derive(Default)]
pub struct WorldDoors {
    doors: Vec<Door>,
    by_key: HashMap<String, usize>,
    pub swings: u32,
    log_t: f32,
    /// door115: door the player faces now (prompt shown), index into `doors`.
    prompt115: Option<usize>,
}

/// door115 (SR1_ISSUES #21): retail SR1 doors open on the ACTION key, not by walking into them: US_Strings
/// HUD_OPEN_DOOR_MESSAGE = "Press %s to open the door." and HELP_TEXT_ON_FOOT_CONTROLS "You can open any door that is
/// marked with a hand or foot icon by walking up to it and pressing <btn action>" (both VERIFIED text). The action key is
/// our SR1 {Interact} (E, same key as the store / mission prompts). A closed leaf is solid (static collider) for the player;
/// peds and cars still push leaves open (GUESSED, as before). Reach 1.6 m + facing, open 80 deg, closes 4 s after the player
/// left 3 m (GUESSED). Hand / foot door icons and kick doors (HUD_KICK_DOOR_MESSAGE) not done. STILWATER_DOOR115=0 = old.
/// play140 #200 DOOR140 (default ON, STILWATER_DOOR140=0 = old): the closing leaf blocks once nearly shut (CLOSE140 rad), the
/// action-key door stays open HOLD140 s after the player left 3 m (was 4 s; USER: closes too fast) and swings shut with a
/// critically damped spring (no overshoot through the frame). Retail values not found (GUESSED).
/// play141 #200c: door icon textures (VERIFIED names in preload_lower icon_hand.peg / icon_kickdoor.peg).
pub const TEX_HAND141: &str = "icon_hand.tga";
pub const TEX_KICK141: &str = "shoe_icon.tga";
/// effects.xtbl icon_hand Fade_Distance (VERIFIED).
const ICON_FADE141: f32 = 50.0;
/// play141 #200c: STILWATER_DOORICON141 (default on, =0 old = no door icons).
pub fn doorico141_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DOORICON141").map_or(true, |v| v.trim() != "0"))
}

pub fn door140_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| door115_on() && std::env::var("STILWATER_DOOR140").map_or(true, |v| v.trim() != "0"))
}
const CLOSE140: f32 = 0.25;
const HOLD140: f32 = 8.0;

pub fn door115_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| enabled() && std::env::var("STILWATER_DOOR115").map_or(true, |v| v.trim() != "0"))
}
/// door115 QA (door32 live tour): press the action key this frame.
pub static QA_PRESS115: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// fix117 PADDOOR117 QA (door32 live tour, STILWATER_PADDOOR117_QA=1): a fake pad Y press next frame (app_pad.rs).
pub static QA_PAD117: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// fix117 PADDOOR117 (#21): pad Y opens a prompted door (eng116 PADDOOR116) is ON by default. STILWATER_PADDOOR116=1/0
/// still forces it; else STILWATER_PADDOOR117=0 = old s116 default (off).
pub fn paddoor116_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| match std::env::var("STILWATER_PADDOOR116").as_deref().map(str::trim) {
        Ok("1") => true,
        Ok("0") => false,
        _ => std::env::var("STILWATER_PADDOOR117").as_deref() != Ok("0"),
    })
}
const DOOR115_TEXT: &str = "Press %s to open the door."; // US_Strings HUD_OPEN_DOOR_MESSAGE (VERIFIED)
const DOOR150_KICK: &str = "Press %s to kick the door down."; // play150: US_Strings HUD_KICK_DOOR_MESSAGE (VERIFIED)
const DOOR115_OPEN: f32 = 1.4; // ~80 deg (GUESSED)

impl WorldDoors {
    pub fn new() -> Self {
        Self::default()
    }

    /// Doors within `r` of `p` (to skip collecting pushers when none are near).
    pub fn any_near(&self, p: Vec3, r: f32) -> bool {
        self.doors.iter().any(|d| d.def.hinge.w_axis.truncate().distance_squared(p) < r * r)
    }

    /// door115: per frame after `update`: colliders of closed leaves near the player, the facing prompt.
    /// `player` = (feet, forward) on foot, None otherwise. Returns the prompt text ({Interact} token) or None.
    pub fn frame115(&mut self, physics: &mut sr_physics::PhysicsWorld, player: Option<(Vec3, Vec3)>) -> Option<String> {
        self.prompt115 = None;
        if !door115_on() { return None; }
        let mut dirty = false;
        let mut best: Option<(f32, usize)> = None;
        for (i, d) in self.doors.iter_mut().enumerate() {
            let hp = d.def.hinge.w_axis.truncate();
            let near = player.is_some_and(|(p, _)| hp.distance(p) < 25.0);
            // play140 #200 DOOR140: a closing leaf is solid again once it is nearly shut (was: only after the spring had settled
            // below 0.02 rad = ~3 s of a visibly closed door the player walked through), unless the player stands in the leaf's box.
            let in_leaf140 = player.is_some_and(|(p, _)| { let l = d.def.hinge.inverse().transform_point3(p); let span = d.def.dir.signum() * l.x; l.z.abs() < 0.3 && (-0.3..d.def.width + 0.3).contains(&span) });
            let shut140 = door140_on() && d.angle.abs() < CLOSE140 && (d.col115 || !in_leaf140); // an existing collider stays (the player leaning on the leaf is not inside it)
            let want_col = near && (d.angle.abs() < 0.02 || shut140) && d.open115 <= 0.0;
            if want_col != d.col115 {
                let name = format!("door115 {}", d.def.key);
                if want_col {
                    let (w, hh, t) = (d.def.width * d.def.dir.signum(), d.def.half_height, 0.06);
                    let mut v: Vec<[f32; 3]> = Vec::new();
                    for x in [0.0, w] { for y in [-hh, hh] { for z in [-t, t] { v.push(d.def.hinge.transform_point3(Vec3::new(x, y, z)).to_array()); } } }
                    // box faces (index = xi*4 + yi*2 + zi)
                    let tris: [[u32; 3]; 12] = [[0, 1, 3], [0, 3, 2], [4, 6, 7], [4, 7, 5], [0, 4, 5], [0, 5, 1], [2, 3, 7], [2, 7, 6], [0, 2, 6], [0, 6, 4], [1, 5, 7], [1, 7, 3]];
                    if let Err(e) = physics.add_static_mesh(&name, &v, &tris) { log::warn!("door115: {} collider: {e}", d.def.name); }
                } else {
                    physics.remove_static(&name);
                }
                d.col115 = want_col;
                dirty = true;
                if std::env::var("STILWATER_DOOR140_QA").is_ok_and(|v| !v.trim().is_empty()) { log::info!("door140: {} collider {} (angle {:.3} open115 {:.2})", d.def.name, if want_col { "ON" } else { "OFF" }, d.angle, d.open115); } // play140 QA log
            }
            let Some((p, fwd)) = player else { continue };
            if d.angle.abs() > 0.05 || d.open115 > 0.0 || d.locked152 { continue; } // door152: no prompt on a locked door
            let mid = d.def.hinge.transform_point3(Vec3::new(d.def.width * 0.5 * d.def.dir.signum(), 0.0, 0.0));
            let to = Vec3::new(mid.x - p.x, 0.0, mid.z - p.z);
            let dist = to.length();
            if dist > 1.6 || (mid.y - p.y).abs() > d.def.half_height + 1.0 { continue; }
            let f = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
            if dist > 0.3 && f.dot(to / dist) < 0.35 { continue; }
            if best.is_none_or(|b| dist < b.0) { best = Some((dist, i)); }
        }
        if dirty { physics.sync(); }
        self.prompt115 = best.map(|b| b.1);
        self.prompt115.map(|i| (if crate::doors150::on() && self.doors[i].tab150.is_some_and(|t| t.1) { DOOR150_KICK } else { DOOR115_TEXT }).replacen("%s", "{Interact}", 1))
    }

    /// door115: the action key: open the door the prompt is on (swings away from the player). True = used.
    pub fn open115(&mut self, player: Vec3) -> bool {
        let Some(i) = self.prompt115.take() else { return false };
        let Some(d) = self.doors.get_mut(i) else { return false };
        let l = d.def.hinge.inverse().transform_point3(player);
        let psi = polar(d.def.dir, l.x, l.z);
        d.side = if psi.abs() > 0.01 { -psi.signum() } else { 1.0 };
        d.open115 = if door140_on() { HOLD140 } else { 4.0 }; // play140 #200 DOOR140
        self.swings += 1;
        log::info!("door115: {} opened by the action key (side {})", d.def.name, d.side);
        true
    }

    /// door115: the player (feet) - keyed doors stay open while he is within 3 m.
    pub fn player115(&mut self, dt: f32, player: Option<Vec3>) {
        for d in &mut self.doors {
            if d.open115 <= 0.0 { continue; }
            // play150 DOORHOLD150 (#200a 'doors close too fast'): retail has no close timer: sub_823F54D8 lets a door shut only after the
            // player has left its region (the room / shop volume) and nothing stands in the leaf. Region volumes not decoded -> stays
            // open while he is within 12 m (GUESSED, about a shop), then the old 8 s. STILWATER_DOORHOLD150=0 = 3 m.
            static R: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
            let r = *R.get_or_init(|| if std::env::var("STILWATER_DOORHOLD150").map_or(true, |v| v.trim() != "0") { 12.0 } else { 3.0 });
            let close = player.is_some_and(|p| d.def.hinge.w_axis.truncate().distance(p) < r);
            if !close { d.open115 -= dt; }
        }
    }

    pub fn update(&mut self, dt: f32, focus: Vec3, renderer: &mut Renderer, pushers: &[Pusher]) {
        if let Ok(mut r) = registry().try_lock() {
            for def in r.drain(..) {
                if !crate::bldmod::door_ok175(&def.key) { continue; } // mods175: door of a building that is switched off
                match self.by_key.get(&def.key) {
                    Some(&i) => {
                        let d = &mut self.doors[i];
                        d.def = def;
                        d.model = None;
                        d.tried = 0;
                    }
                    None => {
                        self.by_key.insert(def.key.clone(), self.doors.len());
                        let mid = def.hinge.transform_point3(Vec3::new(def.dir * def.width * 0.5, 0.0, 0.0));
                        let tab150 = crate::doors150::find(mid); // play150
                        log::info!("doortab150: {} '{}' mid {mid:.2?} -> {}", def.key, def.name, tab150.map_or("no retail door".into(), |t| format!("{} at {:.2?}", if t.1 { "FOOT" } else { "HAND" }, t.0)));
                        let locked152 = sr_collision::doordr152_on() && !def.name.to_ascii_lowercase().contains("door") && tab150.is_none(); // door152
                        if locked152 { log::info!("door152: {} '{}' locked (retail door type, not in the retail door table = scripted mover door)", def.key, def.name); }
                        self.doors.push(Door { def, tab150, model: None, tried: 0, angle: 0.0, vel: 0.0, side: 0.0, pushed: false, open115: 0.0, col115: false, locked152 });
                    }
                }
            }
        }
        // door152: a mission mesh mover of this chunk played (vk01 key door) -> its locked doors unlock and swing open
        if let Ok(mut u) = UNLOCK152.try_lock() && !u.is_empty() {
            for c in u.drain(..) {
                let pre = format!("{c}.");
                for d in self.doors.iter_mut().filter(|d| d.locked152 && d.def.key.starts_with(&pre)) {
                    d.locked152 = false;
                    d.side = 1.0;
                    d.open115 = HOLD140;
                    self.swings += 1;
                    log::info!("door152: {} '{}' unlocked + opened by a mission mesh mover of {c}", d.def.key, d.def.name);
                }
            }
        }
        let dt = dt.clamp(0.0, 0.05);
        let mut uploads = 0;
        for d in &mut self.doors {
            let hp = d.def.hinge.w_axis.truncate();
            let dist = hp.distance(focus);
            if dist > DRAW_DIST * 1.5 {
                d.model = None;
                d.tried = 0;
                d.angle = 0.0;
                d.vel = 0.0;
                continue;
            }
            if d.model.is_none() && dist < DRAW_DIST && uploads < 2 && d.tried < 600 {
                // The chunk's textures arrive over a few frames: wait for them (at most ~10 s).
                let ready = d.def.draws.iter().all(|(_, _, t, _)| t.as_deref().map_or(true, |t| renderer.has_texture(t)));
                d.tried += 1;
                if ready || d.tried >= 600 {
                    let draws: Vec<EntityDraw> = d
                        .def
                        .draws
                        .iter()
                        .map(|(first, count, tex, glass)| EntityDraw {
                            first: *first,
                            count: *count,
                            texture: tex.clone(),
                            shade: if *glass { EntityShade::Glass } else { EntityShade::Lit },
                            ..Default::default()
                        })
                        .collect();
                    d.model = renderer.upload_model(&format!("door25 {}", d.def.key), &d.def.vertices, &d.def.indices, &draws);
                    uploads += 1;
                }
            }
            step_door(d, dt, if d.locked152 { &[] } else { pushers }, &mut self.swings); // door152: locked = nobody pushes it
        }
        self.log_t += dt;
        if self.log_t > 5.0 {
            self.log_t = 0.0;
            let open = self.doors.iter().filter(|d| d.angle.abs() > 0.05).count();
            let drawn = self.doors.iter().filter(|d| d.model.is_some()).count();
            log::info!("doors25: {} doors known, {drawn} drawn, {open} open, swings {}", self.doors.len(), self.swings);
        }
    }

    /// mods175: the buildings changed: forget every custom building door and its collider.
    pub fn drop_custom175(&mut self, physics: &mut sr_physics::PhysicsWorld) {
        for d in self.doors.iter().filter(|d| d.col115 && d.def.key.starts_with("bld160.")) {
            physics.remove_static(&format!("door115 {}", d.def.key));
        }
        self.doors.retain(|d| !d.def.key.starts_with("bld160."));
        self.by_key = self.doors.iter().enumerate().map(|(i, d)| (d.def.key.clone(), i)).collect();
        self.prompt115 = None;
    }

    /// door32: QA tour list (key, name, hinge, dir, width, half height).
    pub fn qa_list(&self) -> Vec<(String, String, Mat4, f32, f32, f32)> {
        self.doors.iter().map(|d| (d.def.key.clone(), d.def.name.clone(), d.def.hinge, d.def.dir, d.def.width, d.def.half_height)).collect()
    }

    /// door32: current swing angle of a door (radians).
    pub fn angle_of(&self, key: &str) -> Option<f32> {
        self.by_key.get(key).and_then(|&i| self.doors.get(i)).map(|d| d.angle)
    }

    /// play141 #200c DOORICON141: the retail door icon (effects.xtbl icon_hand = icon_hand.peg 'icon_hand.tga', Fade_Distance
    /// 50 VERIFIED) as a camera-facing card on every action-key door, on the camera's side of the shut leaf. Retail places the
    /// icon per door in level data we have not decoded (not found by name / hash in the bbchunks) -> every door, hand only,
    /// centre of the leaf, 0.22 m half size, faded over the last 10 m (GUESSED). Hidden while the leaf is open.
    pub fn icons141(&self, cam: Vec3) -> Vec<sr_render::ParticleCard> {
        if !doorico141_on() || !door115_on() { return Vec::new(); }
        let mut out = Vec::new();
        for d in &self.doors {
            if d.angle.abs() > 0.25 || d.open115 > 0.0 { continue; }
            let m = d.def.hinge * Mat4::from_rotation_y(d.angle);
            let inv = m.inverse();
            let lc = inv.transform_point3(cam);
            let side = if lc.z >= 0.0 { 1.0 } else { -1.0 };
            // hud142 DOORICON142 (#218): icon_hand.peg is DXT1 (format 0x190, VERIFIED header) = no alpha, black background ->
            // drawn ADDITIVE (black = transparent, the glowing blue hand like retail) and floated 0.45 m in front of the leaf
            // (was 0.22 m, read as flat on the door; distance GUESSED). STILWATER_DOORICON142=0 = old (alpha blend, 0.22 m).
            let new142 = std::env::var("STILWATER_DOORICON142").map_or(true, |v| v.trim() != "0");
            let p = m.transform_point3(Vec3::new(d.def.dir * d.def.width * 0.5, 0.0, side * if new142 { 0.45 } else { 0.22 }));
            // play150 DOORTAB150: icon at the retail position (one spot per door, seen from both sides), hand or foot; none without a record.
            let (p, tex) = match (crate::doors150::on(), d.tab150) { (true, Some((q, kick))) => (q + if doorico151_on() { m.transform_vector3(Vec3::Z).normalize_or_zero() * side * 0.2 } else { Vec3::ZERO }, if kick { TEX_KICK141 } else { TEX_HAND141 }), (true, None) if bldico166_on() && d.def.key.starts_with("bld160.") => (p, TEX_HAND141), /* alley166 #297: custom building doors (bowling alley) have no retail record -> hand on the leaf like the old icon */ (true, None) => continue, _ => (p, TEX_HAND141) }; // play151 DOORICO151: the retail spot is ON the leaf (handle) -> the camera-facing card was cut by the leaf (only a sliver showed, out/s151/play151/sh_door2.jpg); 0.2 m off the leaf on the camera side (GUESSED)
            let dist = p.distance(cam);
            if dist > ICON_FADE141 { continue; }
            let a = ((ICON_FADE141 - dist) / 10.0).clamp(0.0, 1.0);
            if tex == TEX_KICK141 && icondir154_on() { // vis154 #286: upright sole, toe up
                out.push(foot154(p, a, new142));
                continue;
            }
            out.push(sr_render::ParticleCard { pos: p, size: 0.22, colour: [1.0, 1.0, 1.0, a], texture: Some(tex.to_owned()), additive: new142, soft: false, ..Default::default() });
        }
        out
    }

    pub fn instances(&self) -> Vec<EntityInstance<'_>> {
        self.doors
            .iter()
            .filter_map(|d| {
                let model = d.model.as_ref()?;
                Some(EntityInstance { model, transform: d.def.hinge * Mat4::from_rotation_y(d.angle), palette: None, paint: [1.0; 3] })
            })
            .collect()
    }
}

/// alley166 #297: STILWATER_BLDICO166=0 = old (no hand icon on bldmod doors such as the bowling alley entrance).
fn bldico166_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BLDICO166").map_or(true, |v| v.trim() != "0"))
}

/// vis154 #286 ICONDIR154: STILWATER_ICONDIR154=0 = old (foot icon lies on its side, squashed into a square).
fn icondir154_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ICONDIR154").map_or(true, |v| v.trim() != "0"))
}

/// vis154 #286: kick-door card. VERIFIED in icon_kickdoor.effect_xbox2 (vertices at 0x1240: xyz f32 + uv s16): a quad
/// 0.2646 m wide and 0.4294 m high with texture u running UP (u = 1 at +y) and the texture's top row at +x, i.e. the 256x128
/// shoe_icon.tga is turned a quarter: sole upright, toe up. (icon_hand.effect_xbox2 maps its texture upright, as drawn.)
/// Drawn as a vertical beam card turned to the camera (retail: flat quad with the door's matrix, then mirrored from behind).
fn foot154(p: Vec3, a: f32, additive: bool) -> sr_render::ParticleCard {
    const W: f32 = 0.2646;
    const H: f32 = 0.4294;
    sr_render::ParticleCard { pos: p - Vec3::Y * (H * 0.5), axis: Vec3::Y * H, size: W * 0.5, uv: [0.0, 1.0, 1.0, 0.0], swap_uv: true, colour: [1.0, 1.0, 1.0, a], texture: Some(TEX_KICK141.to_owned()), additive, soft: false, ..Default::default() }
}

/// play151 DOORICO151: STILWATER_DOORICO151=0 = old (DOORTAB150 icon exactly on the leaf).
fn doorico151_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DOORICO151").map_or(true, |v| v.trim() != "0"))
}

/// Angle (same sense as the door angle) of a hinge-space point around the hinge.
fn polar(dir: f32, x: f32, z: f32) -> f32 {
    // Mat4::from_rotation_y(a) maps (1,0,0) to (cos a, 0, -sin a).
    if dir > 0.0 { (-z).atan2(x) } else { z.atan2(-x) }
}

fn step_door(d: &mut Door, dt: f32, pushers: &[Pusher], swings: &mut u32) {
    if d.open115 > 0.0 { // door115: opened by the action key: swing to DOOR115_OPEN, hold
        let target = d.side * DOOR115_OPEN;
        let step = (target - d.angle).clamp(-3.0 * dt, 3.0 * dt);
        d.angle += step;
        d.vel = step / dt.max(1e-4);
        return;
    }
    let inv = d.def.hinge.inverse();
    let reach = d.def.width;
    // Closed and someone arrives: swing away from them.
    let mut constraint: Option<f32> = None;
    for p in pushers {
        let l = inv.transform_point3(p.pos);
        if l.y.abs() > d.def.half_height + 1.2 {
            continue;
        }
        let r = l.x.hypot(l.z);
        if r > reach + p.radius || r < 1e-3 {
            continue;
        }
        let psi = polar(d.def.dir, l.x, l.z);
        if d.side == 0.0 || d.angle.abs() < 0.03 && !d.pushed {
            if psi.abs() > 0.05 {
                d.side = -psi.signum();
            }
        }
        if d.side == 0.0 {
            continue;
        }
        let a = (p.radius / r).min(1.0).asin();
        let need = d.side * psi + a;
        if need <= 0.0 || need > MAX_ANGLE + 0.9 {
            continue;
        }
        let need = need.min(MAX_ANGLE);
        constraint = Some(constraint.map_or(need, |c: f32| c.max(need)));
    }
    let was = d.pushed;
    d.pushed = false;
    if let Some(need) = constraint {
        let cur = d.side * d.angle;
        if need > cur {
            // Pushed: keep the leaf ahead of the body (rate limited, no snapping).
            let step = (need - cur).min(9.0 * dt);
            d.angle += d.side * step;
            d.vel = d.side * step / dt.max(1e-4);
            d.pushed = true;
            if !was && cur < 0.05 {
                *swings += 1;
            }
            return;
        }
    }
    // Free: damped spring back to closed (slight overshoot, like a sprung shop door).
    let (k, c) = if door140_on() && d.side != 0.0 && !d.pushed { (5.0, 4.5) } else { (5.0, 2.6) }; // play140 DOOR140: ~critically damped (2*sqrt(5)=4.47)
    d.vel += (-k * d.angle - c * d.vel) * dt;
    d.angle += d.vel * dt;
    if let Some(need) = constraint {
        // Never swing back into a body.
        if d.side * d.angle < need {
            d.angle = d.side * need;
            d.vel = 0.0;
        }
    }
    if d.angle.abs() > MAX_ANGLE {
        d.angle = d.angle.signum() * MAX_ANGLE;
        d.vel = 0.0;
    }
    if d.angle.abs() < 0.002 && d.vel.abs() < 0.01 {
        d.angle = 0.0;
        d.vel = 0.0;
        d.side = 0.0;
    }
}

/// doors25: `--probe-doors25`: list door-like chunk objects (all base chunks), details near
/// the user spots. Logs D25 lines, then the caller exits.
pub fn probe() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else {
        eprintln!("SR1_PACKFILES not set");
        return;
    };
    let Ok(packs) = sr_formats::vpp::PackSet::open_dir(dir) else { return };
    let spots = [[712.0f32, -2.0, 100.0], [710.0, -2.0, 73.0], [747.0, 3.0, 36.0]];
    let names: Vec<String> = packs
        .by_extension("bbchunk_xbox2")
        .map(|(_, e)| e.name.clone())
        .filter(|n| n.to_ascii_lowercase().starts_with("sr_chunk"))
        .collect();
    let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
    for name in names {
        let Ok(data) = packs.read(&name) else { continue };
        let Ok(l) = sr_chunk::layout::walk(&data) else { continue };
        let Ok(locals) = sr_chunk::local_meshes(&data, &l) else { continue };
        let Ok(c) = sr_chunk::build(&data, &l, &locals) else { continue };
        let lname = name.to_ascii_lowercase();
        if lname.starts_with("sr_chunk02.") || lname.starts_with("sr_chunk02_liquor") || lname.starts_with("sr_chunk04.") {
            let mut hist: std::collections::BTreeMap<String, usize> = Default::default();
            for (oi, o) in c.objects.iter().enumerate() {
                if o.flags & 0x2000 == 0 {
                    continue;
                }
                let base: String = o.name.trim_end_matches(|ch: char| ch.is_ascii_digit()).to_owned();
                *hist.entry(base).or_default() += 1;
                let n = o.name.to_ascii_lowercase();
                if n.contains("door") || n.contains("gate") {
                    if let Some(r) = l.static_records.get(oi) {
                        let raw = data.get(r.at..r.at + 80).unwrap_or(&[]);
                        let hex: String = raw.chunks(4).map(|w| w.iter().map(|b| format!("{b:02x}")).collect::<String>()).collect::<Vec<_>>().join(" ");
                        eprintln!("D25RAW {name} '{}' {hex}", o.name);
                    }
                }
            }
            eprintln!("D25FLAG2000 {name} {hist:?}");
        }
        for o in &c.objects {
            let n = o.name.to_ascii_lowercase();
            let door = door_candidate(o);
            if !(door || n.contains("door") || n.contains("gate")) {
                continue;
            }
            *counts.entry(format!("{}{}", if door { "LEVELOBJ " } else { "" }, o.name)).or_default() += 1;
            let ctr = [0, 1, 2].map(|k| (o.bounds_min[k] + o.bounds_max[k]) * 0.5);
            let near = spots.iter().any(|s| (0..3).all(|k| (ctr[k] - s[k]).abs() < 70.0));
            if !(near || (door && n != "doorplastic" && counts.len() < 400)) {
                continue;
            }
            let inst = o.instance.and_then(|i| c.instances.get(i));
            let (mesh, lb) = inst
                .and_then(|i| locals.get(i.mesh).map(|m| (i.mesh, m)))
                .map(|(mi, m)| {
                    let mut lo = [f32::MAX; 3];
                    let mut hi = [f32::MIN; 3];
                    for p in &m.positions {
                        let q = [-p[0], p[1], p[2]];
                        for k in 0..3 {
                            lo[k] = lo[k].min(q[k]);
                            hi[k] = hi[k].max(q[k]);
                        }
                    }
                    (mi as i64, format!("{lo:.2?}..{hi:.2?} tris {}", m.indices.len() / 3))
                })
                .unwrap_or((-1, String::new()));
            let wm = inst.map(|i| i.world_matrix());
            eprintln!(
                "D25 {name} obj '{}' door {door} near {near} inst {:?} mesh {mesh} flags {:#x} world {:.2?}..{:.2?} pos {:.2?} axes {:.2?} local {lb}",
                o.name,
                o.instance,
                o.flags,
                o.bounds_min,
                o.bounds_max,
                wm.map(|m| m[3]),
                wm.map(|m| [m[0], m[1], m[2]]),
            );
        }
    }
    for (k, v) in counts {
        eprintln!("D25COUNT {v} {k}");
    }
}
