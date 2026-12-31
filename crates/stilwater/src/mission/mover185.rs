// SPDX-License-Identifier: Apache-2.0
//! mover185: the moving world objects ("mesh movers") of the SR1 story missions.
//!
//! The motion (key-framed actions `start1` / `start2`) comes from the chunk file at run time (`sr_chunk::movers`, format notes
//! there). chunk.rs cuts the listed movers' meshes out of the static world ([`extract`]), sr_collision gives them no static
//! collider; this file draws them, plays the actions the mission Lua asks for, and gives them collision:
//! - at rest: their own triangles (static mesh, near the player), put in only once neither the player nor a car stands inside;
//! - moving: kinematic boxes; a box the player is inside of is left out (never shuts him in). The train and the jet push / knock him.
//! State lives here per mover (not per chunk), so it survives streaming. A mission start puts every mover back to its city state
//! (the retail `sr_city_main`: lot gate played open, train hidden); after a mission end that happens once the player is far away.
//! Sounds: retail level_objects.xtbl `Action_Emitter_Set` of the object's type (start + loop emitter), read from the user's files.
//! `STILWATER_MOVER185=0` = old (objects baked into the world, never move). `all` = also the ones not looked at yet.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use glam::{Mat4, Quat, Vec3};
use sr_chunk::movers::{Mover, SPECS, enabled, key_at};
use sr_render::{EntityDraw, EntityInstance, EntityShade, GpuModel, ModelVertex, Renderer};

/// Box ids: top nibble of the El train (`train176::is_train` = heavy vehicle rules for a hit player).
const ID: u32 = 0xA800_0000;
const DRAW: f32 = 700.0;
const COLLIDE: f32 = 80.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind { Door, Train, Jet }

fn kind(i: usize) -> Kind {
    match SPECS[i].names[0] { "sr_city_train1" => Kind::Train, "sr_city_lc10_learjet" => Kind::Jet, _ => Kind::Door }
}

struct Draw { first: u32, count: u32, tex: Option<String>, glass: bool, decal: Option<String>, normal: Option<String> }

struct ItemDef {
    name: String,
    lo_type: Option<String>,
    /// engine local -> world as placed
    rest: Mat4,
    verts: Vec<ModelVertex>,
    idx: Vec<u32>,
    draws: Vec<Draw>,
    /// local boxes (centre, half)
    boxes: Vec<(Vec3, Vec3)>,
}

struct Def { spec: usize, mover: Mover, items: Vec<ItemDef> }

static REG: Mutex<Vec<Arc<Def>>> = Mutex::new(Vec::new());
#[derive(Clone, Default, Debug)]
struct LoType { hp: f32, sounds: Vec<(String, String, String)> }
/// level_objects.xtbl rows with an action emitter or used hit points, lower-case type name.
static TYPES: Mutex<Option<HashMap<String, LoType>>> = Mutex::new(None);

/// activity145.rs: the user's level_objects.xtbl.
pub fn level_objects(x: &str) {
    let tag = |b: &str, t: &str| b.split(&format!("<{t}>")).nth(1).and_then(|r| r.split("</").next()).map(|s| s.trim().to_owned()).unwrap_or_default();
    let mut m = HashMap::new();
    for b in x.split("<Level_Object>").skip(1) {
        let sounds: Vec<_> = b.split("<Action_Emitter_Set>").skip(1).map(|s| (tag(s, "Action").to_ascii_lowercase(), tag(s, "Start_Emitter"), tag(s, "Loop_Emitter"))).filter(|s| !s.0.is_empty()).collect();
        m.insert(tag(b, "Name").to_ascii_lowercase(), LoType { hp: tag(b, "Hitpoints").parse().unwrap_or(0.0), sounds });
    }
    log::info!("mover185: {} level object types", m.len());
    if let Ok(mut t) = TYPES.lock() { *t = Some(m); }
}

fn lo(t: Option<&str>) -> LoType {
    let Some(t) = t else { return LoType::default() };
    TYPES.lock().ok().and_then(|m| m.as_ref()?.get(&t.to_ascii_lowercase()).cloned()).unwrap_or_default()
}

/// Worker thread (chunk.rs build): cut the switched-on movers out of the chunk mesh. Returns the textures they need.
pub fn extract(chunk: &mut sr_chunk::Chunk, data: &[u8], name: &str) -> Vec<String> {
    let mut texs = Vec::new();
    if !(0..SPECS.len()).any(|i| enabled(i) && SPECS[i].chunk == sr_chunk::movers::stem(name)) { return texs; }
    let Ok(l) = sr_chunk::layout::walk(data) else { return texs };
    for (spec, mover) in sr_chunk::movers::listed(data, &l, name) {
        let mut items = Vec::new();
        for it in &mover.items {
            // an item without a mesh keeps its place (index = mover.items)
            let mut d = ItemDef { name: it.name.clone(), lo_type: chunk.objects.get(it.object).and_then(|o| o.lo_type.clone()), rest: Mat4::IDENTITY, verts: vec![], idx: vec![], draws: vec![], boxes: vec![] };
            if let Some(inst) = it.instance && let Some(place) = chunk.instances.get(inst) {
                d.rest = Mat4::from_cols_array_2d(&place.world_matrix());
                cut(chunk, inst, &mut d);
                d.boxes = boxes_of(&d, if kind(spec) == Kind::Jet { 12 } else { 1 });
            }
            texs.extend(d.draws.iter().flat_map(|x| [&x.tex, &x.decal, &x.normal]).flatten().cloned());
            items.push(d);
        }
        log::info!("mover185: {name} '{}' = {:?}: {} actions {:?}, items {:?}", mover.name, SPECS[spec].names, mover.actions.len(),
            mover.actions.iter().map(|a| format!("{} {:.2}-{:.2}", a.name, a.start, a.end)).collect::<Vec<_>>(),
            items.iter().map(|d| format!("{} ({:?}, {} tris, at {:.1})", d.name, d.lo_type, d.idx.len() / 3, d.rest.w_axis.truncate())).collect::<Vec<_>>());
        if let Ok(mut r) = REG.lock() { r.push(Arc::new(Def { spec, mover, items })); }
    }
    texs
}

fn cut(chunk: &mut sr_chunk::Chunk, inst: usize, d: &mut ItemDef) {
    let inv = d.rest.inverse();
    let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut chunk.meshes).into_iter().partition(|m| m.instance == inst);
    chunk.meshes = rest;
    for m in &mine {
        let subs: Vec<_> = m.submeshes.iter().filter(|s| s.flags & (sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_POSITION_ONLY) == 0).collect();
        if subs.is_empty() { continue; }
        let base = d.verts.len() as u32;
        for (k, p) in m.positions.iter().enumerate() {
            d.verts.push(ModelVertex {
                pos: inv.transform_point3(Vec3::from(*p)).to_array(),
                normal: m.normals.get(k).map_or(Vec3::Y, |n| inv.transform_vector3(Vec3::from(*n)).normalize_or_zero()).to_array(),
                uv: m.uvs.get(k).copied().unwrap_or_default(),
                uv1: m.uvs1.get(k).copied().unwrap_or_default(),
                uv2: [0.0; 2],
            });
        }
        for s in subs {
            let a = s.first_index as usize;
            let Some(src) = m.indices.get(a..a + s.index_count as usize) else { continue };
            let first = d.idx.len() as u32;
            d.idx.extend(src.iter().map(|i| i + base));
            let tex = s.texture.and_then(|t| chunk.texture_name(t)).map(str::to_owned);
            if std::env::var("STILWATER_MOVER185_QA").is_ok() && let Some(m) = chunk.materials.get(s.material) {
                log::info!("mover185 qa mat: {} {} tris {tex:?} shader {:08X} slots {:?} consts {:?}", d.name, s.index_count / 3, m.shader,
                    m.textures.iter().map(|(h, i)| format!("{h:08X}={}", chunk.texture_name(*i).unwrap_or("?"))).collect::<Vec<_>>(), m.consts.iter().map(|(h, v)| format!("{h:08X}={v:.2?}")).collect::<Vec<_>>());
            }
            let glass = tex.as_deref().is_some_and(|t| t.to_ascii_lowercase().contains("glass"));
            // the decal layer (uv1, inside 0..1 only) and the normal map, as on the static world mesh
            let mat = chunk.materials.get(s.material);
            let decal = mat.and_then(|mt| mt.textures.iter().find(|t| t.0 == sr_chunk::SLOT_DECAL1)).and_then(|t| chunk.texture_name(t.1))
                .filter(|t| tex.as_deref().is_none_or(|b| !b.eq_ignore_ascii_case(t)) && crate::chunk::layer_uvs_vary(&m.uvs1, &m.indices, s.first_index, s.index_count)).map(str::to_owned);
            let normal = mat.and_then(|mt| crate::chunk::normal_map(chunk, mt));
            d.draws.push(Draw { first, count: s.index_count, tex, glass, decal, normal });
        }
    }
}

/// `n` boxes around the mesh, sliced along its longest axis.
fn boxes_of(d: &ItemDef, n: usize) -> Vec<(Vec3, Vec3)> {
    let p = |i: u32| Vec3::from(d.verts[i as usize].pos);
    let bounds = |it: &mut dyn Iterator<Item = Vec3>| it.fold((Vec3::MAX, Vec3::MIN), |(a, b), v| (a.min(v), b.max(v)));
    if d.idx.is_empty() { return vec![]; }
    let (lo, hi) = bounds(&mut d.idx.iter().map(|&i| p(i)));
    let ax = (0..3).max_by(|&a, &b| (hi - lo)[a].total_cmp(&(hi - lo)[b])).unwrap_or(0);
    let mut b = vec![(Vec3::MAX, Vec3::MIN); n];
    for t in d.idx.chunks_exact(3) {
        let (a, u, v) = (p(t[0]), p(t[1]) - p(t[0]), p(t[2]) - p(t[0]));
        let m = if n == 1 { 1 } else { 12 };
        for i in 0..=m {
            for j in 0..=m - i {
                let q = a + u * (i as f32 / m as f32) + v * (j as f32 / m as f32);
                let k = (((q[ax] - lo[ax]) / (hi[ax] - lo[ax]).max(1e-3) * n as f32) as usize).min(n - 1);
                b[k] = (b[k].0.min(q), b[k].1.max(q));
            }
        }
    }
    b.into_iter().filter(|x| x.0.x <= x.1.x).map(|(a, b)| ((a + b) * 0.5, ((b - a) * 0.5).max(Vec3::splat(0.05)))).collect()
}

#[derive(Clone, PartialEq, Debug)]
enum Pose { Rest, Start(String), End(String), Play(String) }

struct Item { model: Option<&'static GpuModel>, tried: u32, tf: Mat4, vel: Vec3, col: Option<Mat4> }

struct State {
    pose: Pose,
    /// seconds into the action
    t: f32,
    stopped: bool,
    hidden: bool,
    hp: Option<(f32, f32)>,
    /// mission over: back to the city state when nobody is near
    later: bool,
    def: Option<Arc<Def>>,
    items: Vec<Item>,
    loop_until: Option<(String, f32)>,
    /// last played (start emitter pending)
    fresh: bool,
}

struct World {
    st: Vec<State>,
    clock: f32,
    /// cars the train hit: (centre, speed)
    hits: Vec<(Vec3, f32)>,
    blasts: Vec<(Vec3, sr_gameplay::ExplosionProfile)>,
    log_t: f32,
    looping: bool,
}

fn city(i: usize) -> (Pose, bool) {
    // VERIFIED sr_city.lua sr_city_main: mesh_hide("sr_city_train1"), mesh_mover_play_action("sr_city_LotGateMover0", "start1")
    match SPECS[i].names[0] {
        "sr_city_train1" => (Pose::Rest, true),
        "sr_city_lotgatemover0" => (Pose::End("start1".into()), false),
        _ => (Pose::Rest, false),
    }
}

impl State {
    fn new(i: usize) -> Self {
        let (pose, hidden) = city(i);
        State { pose, t: 0.0, stopped: false, hidden, hp: None, later: false, def: None, items: vec![], loop_until: None, fresh: false }
    }
    fn reset(&mut self, i: usize) {
        (self.pose, self.hidden) = city(i);
        (self.t, self.stopped, self.hp, self.later, self.loop_until, self.fresh) = (0.0, false, None, false, None, false);
    }
    fn action(&self, name: &str) -> Option<(f32, f32)> {
        self.def.as_ref()?.mover.actions.iter().find(|a| a.name.eq_ignore_ascii_case(name)).map(|a| (a.start, a.end))
    }
    /// (time on the mover's clock, still moving)
    fn time(&self) -> (Option<f32>, bool) {
        match &self.pose {
            Pose::Rest => (None, false),
            Pose::Start(a) => (self.action(a).map(|a| a.0), false),
            Pose::End(a) => (self.action(a).map(|a| a.1), false),
            Pose::Play(a) => match self.action(a) {
                Some((s, e)) => (Some((s + self.t).min(e)), !self.stopped && s + self.t < e),
                None => (None, false),
            },
        }
    }
    fn matrix(&self, k: usize, t: Option<f32>) -> Mat4 {
        let Some(def) = &self.def else { return Mat4::IDENTITY };
        let (rest, it) = (def.items[k].rest, &def.mover.items[k]);
        let Some(t) = t else { return rest };
        let p = key_at(&it.pos, t).map_or(Vec3::ZERO, |(i, f)| { let a = Vec3::from(it.pos[i].1); if f > 0.0 { a.lerp(Vec3::from(it.pos[i + 1].1), f) } else { a } });
        let q = key_at(&it.rot, t).map_or(Quat::IDENTITY, |(i, f)| { let g = |j: usize| Quat::from_array(it.rot[j].1).normalize(); if f > 0.0 { g(i).slerp(g(i + 1), f) } else { g(i) } });
        Mat4::from_translation(p) * rest * Mat4::from_quat(q)
    }
    fn pos(&self) -> Option<Vec3> {
        let def = self.def.as_ref()?;
        // the drawn centre of the first item with a mesh
        let k = def.items.iter().position(|d| !d.boxes.is_empty())?;
        let (a, b) = def.items[k].boxes.iter().fold((Vec3::MAX, Vec3::MIN), |(a, b), (c, h)| (a.min(*c - *h), b.max(*c + *h)));
        Some(self.items[k].tf.transform_point3((a + b) * 0.5))
    }
    fn near(&self, p: Vec3) -> f32 { self.items.iter().map(|i| i.tf.w_axis.truncate().distance(p)).fold(f32::MAX, f32::min) }
    fn solid(&self) -> bool { !self.hidden }
}

thread_local! {
    static W: RefCell<World> = RefCell::new(World { st: (0..SPECS.len()).map(State::new).collect(), clock: 0.0, hits: vec![], blasts: vec![], log_t: 0.0, looping: false });
}

fn find(name: &str) -> Option<usize> {
    let n = name.trim().to_ascii_lowercase();
    SPECS.iter().position(|s| s.names.contains(&n.as_str())).filter(|&i| enabled(i))
}

/// Runs `f` on the mover the script calls `name`; None = not one of ours (switch off, not listed).
fn with<R>(name: &str, f: impl FnOnce(&mut State) -> R) -> Option<R> {
    let i = find(name)?;
    W.with(|w| { let s = &mut w.borrow_mut().st[i]; s.later = false; Some(f(s)) })
}

// ---- mission script natives ----

/// mesh_mover_play_action. True = the real mover plays it.
pub fn play(name: &str, action: &str) -> bool {
    let door = find(name).is_some_and(|i| kind(i) == Kind::Door);
    with(name, |s| {
        // already standing at the end of this action (lot gate opened twice) or on the way there: go on, as the pose would jump back
        let there = matches!(&s.pose, Pose::End(a) if a.eq_ignore_ascii_case(action)) || matches!(&s.pose, Pose::Play(a) if a.eq_ignore_ascii_case(action)) && !s.stopped && s.def.is_some();
        if there { log::info!("mover185: {name} {action}: already there / on the way"); return s.def.is_some(); }
        log::info!("mover185: {name} plays {action} (loaded {})", s.def.is_some());
        // a door turned round half way goes on from where it is (GUESSED; retail keys start at the other end)
        let back = match (&s.pose, s.time()) {
            (Pose::Play(a), (_, true)) if !a.eq_ignore_ascii_case(action) => match (s.action(a), s.action(action)) {
                (Some((b, e)), Some((c, f))) if door => (1.0 - s.t / (e - b).max(1e-3)).clamp(0.0, 1.0) * (f - c),
                _ => 0.0,
            },
            _ => 0.0,
        };
        (s.pose, s.t, s.stopped, s.fresh) = (Pose::Play(action.to_ascii_lowercase()), back, false, true);
        s.def.is_some()
    }).unwrap_or(false)
}
pub fn stop(name: &str) { with(name, |s| s.stopped = true); }
pub fn reset(name: &str) { with(name, |s| (s.pose, s.t, s.stopped, s.hp) = (Pose::Rest, 0.0, false, None)); }
/// mesh_mover_reset_to_action_start / _end
pub fn reset_to(name: &str, action: &str, end: bool) {
    with(name, |s| (s.pose, s.t, s.stopped) = (if end { Pose::End(action.to_ascii_lowercase()) } else { Pose::Start(action.to_ascii_lowercase()) }, 0.0, false));
}
pub fn show(name: &str, on: bool) { with(name, |s| { log::info!("mover185: {name} {}", if on { "shown" } else { "hidden" }); s.hidden = !on; }); }
/// mesh_mover_action_is_done: true for a mover we do not have (old behaviour).
pub fn is_done(name: &str) -> bool { with(name, |s| s.stopped || !s.time().1).unwrap_or(true) }
/// Where the mover is now (engine space).
pub fn pos(name: &str) -> Option<Vec3> { with(name, |s| s.pos()).flatten() }
/// audio_play_for_mover: a sound that rides on the mover. True = taken.
pub fn sound(cue: &str, name: &str) -> bool {
    if !crate::sfx::enabled() { return false; }
    let clock = W.with(|w| w.borrow().clock);
    with(name, |s| {
        let Some(p) = s.pos() else { return false };
        // the scripts repeat their engine loops every play time (2.5 s here)
        if cue.to_ascii_uppercase().contains("LOOP") || cue.to_ascii_uppercase().contains("ENGINE") { s.loop_until = Some((cue.to_owned(), clock + 3.0)); } else { crate::sfx::play(cue, Some(p), 1.0); }
        true
    }).unwrap_or(false)
}
/// Cars the train ran into since the last call.
pub fn take_hits() -> Vec<(Vec3, f32)> { W.with(|w| std::mem::take(&mut w.borrow_mut().hits)) }

/// A mission starts: everything back to how sr_city_main left it.
pub fn mission_start() { W.with(|w| for (i, s) in w.borrow_mut().st.iter_mut().enumerate() { s.reset(i); }) }
/// A mission ended (after its cleanup ran): the same, but not in front of the player.
pub fn mission_end() {
    W.with(|w| for (i, s) in w.borrow_mut().st.iter_mut().enumerate() { let c = city(i); s.later = s.pose != c.0 || s.hidden != c.1 || s.hp.is_some(); s.loop_until = None; })
}

/// combat.rs: a projectile went off.
pub fn blast(at: Vec3, e: &sr_gameplay::ExplosionProfile) { if enabled(3) { W.with(|w| w.borrow_mut().blasts.push((at, *e))); } }

pub fn on() -> bool { (0..SPECS.len()).any(enabled) }
pub fn is_jet(name: &str) -> bool { find(name).is_some_and(|i| kind(i) == Kind::Jet) }
thread_local! { static GUNS: RefCell<Option<crate::combat::WeaponInventory>> = const { RefCell::new(None) }; }
/// lc10: the player is the gunner of the jet hunt (turret_start + inv_item_add ak47 / rpg_launcher in the script).
pub fn gunner() -> bool { GUNS.with(|g| g.borrow().is_some()) }
/// Hands out the script's two guns with ammo_infinite while the jet has to be shot, and gives his own weapons back after.
pub fn guns(combat: &mut crate::combat::Combat, live: bool) {
    GUNS.with(|g| {
        let mut g = g.borrow_mut();
        if live && g.is_none() {
            *g = Some(combat.ctl.inventory.clone());
            if !combat.ctl.inventory.listing().iter().any(|l| l.1.eq_ignore_ascii_case("m16")) { combat.give_weapon("ak47", 200, true); }
            combat.give_weapon("rpg_launcher", 20, true);
            let rifle = combat.ctl.inventory.listing().into_iter().find(|l| ["ak47", "m16"].contains(&l.1.to_ascii_lowercase().as_str())).map(|l| l.0);
            combat.ctl.inventory.selected = rifle;
            log::info!("mover185: jet hunt: the script's guns {:?}", combat.ctl.inventory.listing());
        } else if live {
            for s in combat.ctl.inventory.slots.iter_mut().flatten() { s.state.reserve = s.state.reserve.max(20); }
        } else if let Some(old) = g.take() {
            combat.ctl.inventory = old;
            log::info!("mover185: jet hunt over: own weapons back");
        }
    });
}

/// What bullets and blasts did to the jet: (damaged, destroyed, where, hit points now / full).
pub struct Damage { pub name: &'static str, pub hurt: bool, pub dead: bool, pub at: Vec3, pub hp: (f32, f32) }

/// Once a frame with this frame's bullet hits, while a script waits for the mover's destruction.
pub fn damage(name: &str, bullets: &[(Vec3, f32)]) -> Option<Damage> {
    let i = find(name).filter(|&i| kind(i) == Kind::Jet)?;
    W.with(|w| {
        let w = &mut *w.borrow_mut();
        let blasts = std::mem::take(&mut w.blasts);
        let s = &mut w.st[i];
        let def = s.def.clone()?;
        let at = s.pos()?;
        let full = def.items.iter().map(|d| lo(d.lo_type.as_deref()).hp).fold(0.0, f32::max);
        if full <= 0.0 || s.hidden { return None; }
        let hp = s.hp.get_or_insert((full, full));
        let gap = |p: Vec3| def.items.iter().zip(&s.items).flat_map(|(d, it)| { let l = it.tf.inverse().transform_point3(p); d.boxes.iter().map(move |(c, h)| ((l - *c).abs() - *h).max(Vec3::ZERO).length()) }).fold(f32::MAX, f32::min);
        let mut dmg: f32 = bullets.iter().filter(|b| gap(b.0) < 0.35).map(|b| b.1).sum();
        for (p, e) in &blasts {
            let g = gap(*p);
            if g < e.radius_m { dmg += e.damage_at(g, sr_gameplay::DamageTarget::Object); }
        }
        if dmg > 0.0 { log::info!("mover185: {name} takes {dmg:.0} ({:.0} -> {:.0})", hp.0, (hp.0 - dmg).max(0.0)); }
        let was = hp.0;
        hp.0 = (hp.0 - dmg).max(0.0);
        let hp = *hp;
        let dead = was > 0.0 && hp.0 <= 0.0;
        if dead { s.hidden = true; } // retail flag disappear_on_death
        Some(Damage { name: SPECS[i].names[0], hurt: dmg > 0.0, dead, at, hp })
    })
}

// ---- world ----

/// Is `p` within `m` metres of the item's boxes at `tf`?
fn inside(d: &ItemDef, tf: &Mat4, p: Vec3, m: f32) -> bool {
    let l = tf.inverse().transform_point3(p);
    d.boxes.iter().any(|(c, h)| ((l - *c).abs() - *h).max_element() < m)
}
fn body_in(d: &ItemDef, tf: &Mat4, feet: Option<Vec3>, cars: &[(Vec3, Quat, Vec3)]) -> bool {
    if feet.is_some_and(|f| [0.25, 0.9, 1.6].iter().any(|y| inside(d, tf, f + Vec3::Y * *y, 0.32))) { return true; }
    cars.iter().any(|(c, q, h)| {
        (0..75).any(|i| { let u = Vec3::new((i % 3) as f32 - 1.0, (i / 3 % 5) as f32 * 0.5 - 1.0, (i / 15) as f32 * 0.5 - 1.0); inside(d, tf, *c + *q * (Vec3::new(u.x, u.y, u.z) * *h), 0.05) })
    })
}

/// Per frame (app.rs, before sync_colliders). `p` = player (or camera).
pub(crate) fn frame(dt: f32, p: Vec3, player: &mut crate::player::Player, traffic: &mut crate::traffic::TrafficRuntime, renderer: &mut Renderer) {
    let dt = dt.clamp(0.0, 0.1);
    qa(dt, player);
    if !(0..SPECS.len()).any(enabled) { return; }
    W.with(|w| {
        let w = &mut *w.borrow_mut();
        w.clock += dt;
        w.log_t += dt;
        let say = w.log_t > 1.0;
        if say { w.log_t = 0.0; }
        if let Ok(mut r) = REG.try_lock() {
            for def in r.drain(..) {
                let s = &mut w.st[def.spec];
                // the chunk came back: same data, keep what is on the graphics card
                if s.def.as_ref().is_some_and(|d| d.items.len() == def.items.len() && d.items.iter().zip(&def.items).all(|(a, b)| a.idx.len() == b.idx.len() && a.rest == b.rest)) { continue; }
                s.items = def.items.iter().map(|d| Item { model: None, tried: 0, tf: d.rest, vel: Vec3::ZERO, col: None }).collect();
                s.def = Some(def);
            }
        }
        let onfoot = player.active && !player.in_vehicle();
        let mut loops: Vec<(u32, String, Vec3)> = Vec::new();
        let mut dirty = false;
        let cars: Vec<(Vec3, Quat, Vec3)> = player.physics().vehicle_boxes();
        for (i, s) in w.st.iter_mut().enumerate() {
            if s.later && (s.def.is_none() || s.near(p) > 150.0) { log::info!("mover185: {} back to its city state", SPECS[i].names[0]); s.reset(i); }
            if matches!(s.pose, Pose::Play(_)) && !s.stopped { s.t += dt; }
            let Some(def) = s.def.clone() else { continue };
            let (t, moving) = s.time();
            for k in 0..s.items.len() { let m = s.matrix(k, t); let it = &mut s.items[k]; if dt > 0.0 { it.vel = (m.w_axis.truncate() - it.tf.w_axis.truncate()) / dt; } it.tf = m; }
            // sounds of the object type's action
            if let Pose::Play(a) = &s.pose && !s.hidden && (moving || s.fresh) && let Some(at) = s.pos() {
                let e = def.items.iter().flat_map(|d| lo(d.lo_type.as_deref()).sounds).find(|e| e.0 == *a);
                if let Some((_, start, lp)) = e {
                    if s.fresh && !start.is_empty() { crate::sfx::play(&start, Some(at), 1.0); log::info!("mover185: {} {a} sound {start}", SPECS[i].names[0]); }
                    if moving && s.t > 0.5 && !lp.is_empty() { loops.push((i as u32 * 2, lp, at)); }
                }
            }
            s.fresh = false;
            if let Some((c, until)) = &s.loop_until { if *until > w.clock && !s.hidden { if let Some(at) = s.pos() { loops.push((i as u32 * 2 + 1, c.clone(), at)); } } else { s.loop_until = None; } }
            // graphics
            for (d, it) in def.items.iter().zip(&mut s.items) {
                let dist = it.tf.w_axis.truncate().distance(p);
                if dist > DRAW * 1.2 { it.tried = 0; }
                if it.model.is_none() && dist < DRAW && !d.idx.is_empty() && it.tried < 900 {
                    it.tried += 1;
                    if it.tried >= 900 || d.draws.iter().flat_map(|x| [&x.tex, &x.decal, &x.normal]).flatten().all(|t| renderer.has_texture(t)) {
                        let draws: Vec<EntityDraw> = d.draws.iter().map(|x| EntityDraw {
                            first: x.first,
                            count: x.count,
                            texture: x.tex.clone(),
                            second: x.decal.as_ref().map(|t| format!("{}{t}", sr_render::entity::CLAMP122)),
                            normal: x.normal.clone(),
                            shade: if x.glass { EntityShade::Glass } else { EntityShade::Lit },
                            alpha_cutoff: if x.tex.as_deref().is_some_and(|t| t.to_ascii_lowercase().contains("fence")) { 0.5 } else { 0.0 },
                            ..Default::default()
                        }).collect();
                        // kept for the whole run (a handful of objects)
                        it.model = renderer.upload_model(&format!("mover185 {} {}", SPECS[i].names[0], d.name), &d.verts, &d.idx, &draws).map(|m| &*Box::leak(Box::new(m)));
                    }
                }
            }
            // collision at rest
            let feet = onfoot.then(|| player.position());
            for (k, d) in def.items.iter().enumerate() {
                let it = &s.items[k];
                let want = !s.hidden && !moving && !d.idx.is_empty() && it.tf.w_axis.truncate().distance(p) < COLLIDE;
                let name = format!("mover185 {i} {k}");
                if it.col.is_some_and(|c| !want || c != it.tf) { player.physics_mut().remove_static(&name); s.items[k].col = None; dirty = true; }
                let it = &s.items[k];
                if want && it.col.is_none() && !body_in(d, &it.tf, feet, &cars) {
                    let v: Vec<[f32; 3]> = d.verts.iter().map(|v| it.tf.transform_point3(Vec3::from(v.pos)).to_array()).collect();
                    let tr: Vec<[u32; 3]> = d.idx.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
                    if let Err(e) = player.physics_mut().add_static_mesh(&name, &v, &tr) { log::warn!("mover185: {}: collider: {e}", d.name); }
                    s.items[k].col = Some(it.tf);
                    dirty = true;
                }
            }
            if moving && !s.hidden && kind(i) == Kind::Train { train(def.as_ref(), s, player, traffic, &mut w.hits); }
            if say && moving { log::info!("mover185: {} t {:.1} at {:.1?} ({:.0} m from the player, hidden {})", SPECS[i].names[0], s.t, s.pos(), s.near(p), s.hidden); }
        }
        if dirty { player.physics_mut().sync(); }
        if !loops.is_empty() || w.looping {
            let l: Vec<(u32, &str, Vec3, f32)> = loops.iter().map(|(a, b, c)| (*a, b.as_str(), *c, 1.0)).collect();
            crate::sfx::loops35("mover185", &l);
            w.looping = !l.is_empty();
        }
    });
}

/// The runaway train throws cars aside (rules of the El train, train176) and reports them (tss03: the bus on the crossing).
fn train(def: &Def, s: &State, player: &mut crate::player::Player, traffic: &mut crate::traffic::TrafficRuntime, hits: &mut Vec<(Vec3, f32)>) {
    for (d, it) in def.items.iter().zip(&s.items) {
        let vel = it.vel;
        let speed = vel.length();
        if speed < 1.0 { continue; }
        let side = vel.normalize().cross(Vec3::Y);
        let push = |c: Vec3| vel + side * if (c - it.tf.w_axis.truncate()).dot(side) >= 0.0 { 5.0 } else { -5.0 } + Vec3::Y * 1.5;
        let ids: Vec<_> = player.physics().vehicle_ids().collect();
        for id in ids {
            let Some(v) = player.physics_mut().vehicle_mut(id) else { continue };
            let b = [(v.sim.position + v.sim.rotation * v.chassis.center, v.sim.rotation, v.chassis.half)];
            if v.sim.velocity.dot(vel) > speed * speed * 0.6 || !body_in(d, &it.tf, None, &b) { continue; }
            hits.push((v.sim.position, speed));
            v.sim.velocity = push(v.sim.position);
            v.sim.angular_velocity += Vec3::Y * 1.2;
            v.asleep = false;
            log::info!("mover185: the train hits a car at {:.1} ({speed:.0} m/s)", v.sim.position);
        }
        for v in traffic.director.cars.iter_mut() {
            if v.sim.velocity.dot(vel) > speed * speed * 0.6 || !inside(d, &it.tf, v.sim.position, 1.2) { continue; }
            v.sim.velocity = push(v.sim.position);
            v.sim.angular_velocity += Vec3::Y * 1.2;
            v.panic_t = v.panic_t.max(7.0);
            crate::sfx::play("IMP TRAIN HARD", Some(v.sim.position), 1.0);
        }
    }
}

/// (id, centre, rotation, half, velocity) of the moving movers' boxes.
fn moving_boxes(near: Vec3) -> Vec<(usize, sr_physics::ObstacleBox)> {
    W.with(|w| {
        let w = w.borrow();
        let mut out = Vec::new();
        for (i, s) in w.st.iter().enumerate() {
            let (Some(def), true) = (&s.def, s.solid() && s.time().1) else { continue };
            for (k, (d, it)) in def.items.iter().zip(&s.items).enumerate() {
                if it.tf.w_axis.truncate().distance(near) > 110.0 { continue; }
                let (_, q, _) = it.tf.to_scale_rotation_translation();
                let vel = it.vel;
                for (n, (c, h)) in d.boxes.iter().enumerate() {
                    out.push((i, sr_physics::ObstacleBox { id: ID + (i * 4096 + k * 64 + n) as u32, center: it.tf.transform_point3(*c), rotation: q, half: *h, velocity: vel.clamp_length_max(60.0), mass: 60_000.0 }));
                }
            }
        }
        out
    })
}

/// Kinematic boxes for sync_colliders.
pub(crate) fn boxes(focus: Vec3, feet: Option<Vec3>, cars: &[(Vec3, Quat, Vec3)]) -> Vec<sr_physics::ObstacleBox> {
    let near = |b: &sr_physics::ObstacleBox, p: Vec3, m: f32| ((b.rotation.inverse() * (p - b.center)).abs() - b.half).max_element() < m;
    moving_boxes(focus).into_iter().filter(|(i, b)| {
        kind(*i) != Kind::Door || !(feet.is_some_and(|f| [0.25, 0.9, 1.6].iter().any(|y| near(b, f + Vec3::Y * *y, 0.4))) || cars.iter().any(|(c, _, h)| near(b, *c, h.z + 0.2)))
    }).map(|x| x.1).collect()
}

/// The train / taxiing jet touching the on-foot player (traffic.rs player_frame124).
pub(crate) fn foot_hit(feet: Vec3) -> Option<crate::traffic::FootHit124> {
    if !enabled(2) && !enabled(3) { return None; }
    for (_, b) in moving_boxes(feet).into_iter().filter(|(i, b)| kind(*i) != Kind::Door && b.velocity.length() > 0.3) {
        let l = b.rotation.inverse() * (feet + Vec3::Y * 0.9 - b.center);
        let m = b.half + Vec3::new(0.35, 0.9, 0.35) - l.abs();
        if m.min_element() <= 0.0 { continue; }
        let n = b.rotation * if m.x < m.z { Vec3::X * l.x.signum() } else { Vec3::Z * l.z.signum() };
        let n = n.with_y(0.0).normalize_or_zero();
        return Some(crate::traffic::FootHit124 { id: b.id, push: n * (m.x.min(m.z) + 0.02), impact: b.velocity.dot(n).max(0.0), vel: b.velocity, speed: b.velocity.length() });
    }
    None
}

/// Movers to draw.
pub(crate) fn instances(eye: Vec3) -> Vec<EntityInstance<'static>> {
    W.with(|w| {
        let w = w.borrow();
        let mut out = Vec::new();
        for s in w.st.iter().filter(|s| !s.hidden) {
            for it in &s.items {
                let Some(model) = it.model else { continue };
                if it.tf.w_axis.truncate().distance(eye) > DRAW { continue; }
                out.push(EntityInstance { model, transform: it.tf, palette: None, paint: [1.0; 3] });
            }
        }
        out
    })
}

/// QA only: STILWATER_MOVER185_QA = "sec:cmd=args ..." (engine coordinates): at=x,y,z,yaw (put the player), cam=x,y,z,tx,ty,tz /
/// cam=off, ride=mover,dx,dy,dz (camera beside a mover, looking at it), play / rstart / rend=mover,action, reset / show / hide /
/// stop=mover, begin (mission_start), end (mission_end), ray=x,y,z,tx,ty,tz (what is solid between two points).
fn qa(dt: f32, player: &mut crate::player::Player) {
    type Step = (f32, String, Vec<String>);
    thread_local! { static Q: RefCell<Option<(f32, Vec<Step>, Option<(String, Vec3)>)>> = const { RefCell::new(None) }; }
    Q.with(|q| {
        let mut q = q.borrow_mut();
        let q = q.get_or_insert_with(|| (0.0, std::env::var("STILWATER_MOVER185_QA").unwrap_or_default().split_whitespace().filter_map(|s| {
            let (t, c) = s.split_once(':')?;
            let (c, a) = c.split_once('=').unwrap_or((c, ""));
            Some((t.parse().ok()?, c.to_owned(), a.split(',').map(str::to_owned).collect()))
        }).collect(), None));
        if q.1.is_empty() && q.2.is_none() { return; }
        q.0 += dt;
        let look = |c: Vec3, t: Vec3| { let l = t - c; if let Ok(mut v) = super::actors::VQA_CAM124.lock() { *v = Some((c, (-l.x).atan2(-l.z).to_degrees(), (l.y / l.length().max(1e-3)).asin().to_degrees())); } };
        while q.1.first().is_some_and(|s| s.0 <= q.0) {
            let (t, c, a) = q.1.remove(0);
            let f = |i: usize| a.get(i).and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
            let v = |i: usize| Vec3::new(f(i), f(i + 1), f(i + 2));
            let n = a[0].as_str();
            let act = a.get(1).map_or("start1", String::as_str);
            log::info!("mover185 qa {t}: {c} {a:?}");
            match c.as_str() {
                "at" => player.place(v(0), f(3)),
                "cam" if n == "off" => { q.2 = None; if let Ok(mut v) = super::actors::VQA_CAM124.lock() { *v = None; } }
                "cam" => { q.2 = None; look(v(0), v(3)); }
                "ride" => q.2 = Some((n.to_owned(), v(1))),
                "play" => { play(n, act); }
                "rstart" => reset_to(n, act, false),
                "rend" => reset_to(n, act, true),
                "reset" => reset(n),
                "show" => show(n, true),
                "hide" => show(n, false),
                "stop" => stop(n),
                "begin" => mission_start(),
                "end" => mission_end(),
                "ray" => {
                    let d = v(3) - v(0);
                    let l = d.length().max(1e-3);
                    log::info!("mover185 qa ray: {l:.1} m: static {:?} any {:?}", player.physics().raycast_static(v(0), d / l, l).map(|h| h.distance), player.physics().raycast(v(0), d / l, l).map(|h| h.distance));
                }
                _ => log::warn!("mover185 qa: {c}?"),
            }
        }
        if let Some((n, d)) = &q.2 && let Some(p) = pos(n) { look(p + *d, p); }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The user's own chunk files: every listed mover is there, has the actions the Lua plays and ends where it should.
    #[test]
    fn mover185_retail_data() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let packs = sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)).expect("packs");
        for (i, s) in SPECS.iter().enumerate() {
            let data = packs.read(&format!("{}.bbchunk_xbox2", s.chunk)).expect(s.chunk);
            let l = sr_chunk::layout::walk(&data).expect("layout");
            let all = sr_chunk::movers::parse(&data, &l).expect("movers");
            let m = all.iter().find(|m| m.name.eq_ignore_ascii_case(s.mover)).expect(s.mover);
            assert!(m.actions.iter().any(|a| a.name == "start1" && a.end > a.start), "{}", s.mover);
            assert!(m.items.iter().any(|i| i.instance.is_some() && (i.pos.len() > 1 || i.rot.len() > 1)), "{}", s.mover);
            for it in &m.items { for (_, q) in &it.rot { let n: f32 = q.iter().map(|x| x * x).sum(); assert!((n - 1.0).abs() < 0.02, "{} {n}", s.mover); } }
            if kind(i) == Kind::Train {
                // from the west onto the crossing of tss03_$train_trigger
                let p = &m.items[0].pos;
                assert!((p.last().unwrap().1[0] + 240.0).abs() < 5.0 && p[0].1[0].abs() < 0.5, "{:?}", p.last());
            }
        }
    }

    #[test]
    fn mover185_state() {
        // without the chunk: a script never hangs on a mover, the state is remembered
        mission_start();
        let n = "sr_city_train1";
        if find(n).is_none() { return; }
        assert!(!play(n, "start1"));
        assert!(is_done(n) && is_done("nobody"));
        show(n, true);
        W.with(|w| assert!(!w.borrow().st[2].hidden && matches!(w.borrow().st[2].pose, Pose::Play(_))));
        mission_end();
        W.with(|w| assert!(w.borrow().st[2].later && !w.borrow().st[0].later));
        mission_start();
        W.with(|w| assert!(w.borrow().st[2].hidden && w.borrow().st[2].pose == Pose::Rest));
    }
}
