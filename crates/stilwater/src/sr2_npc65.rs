//! npc65 (session 65): SR2 mission NPC life on top of sr2_combat - retail action nodes, wander, melee
//! reactions of bystanders (ai_personalities.xtbl MeleeReaction) and police alert on the player's crimes.
//!
//! RETAIL DATA (VERIFIED, dumps _engine_scratch/s65/npc65/x):
//! - action_nodes.xtbl <object name checksum> <action_node npc transform(pos3 + quat xyzw)>: nodes hang off level
//!   meshes. Chunk model table (24 B entries, u32 crc(name) at +20) -> instances (96 B: pos, 3 cols, model idx @88).
//!   sr2_intsrmisprison02: 12 picnicTablePrisA01 x 6 PicnicTableSit nodes; tss01 c055-c057 start 0.3-1.1 m from one.
//! - action_node_npcs.xtbl <Action_node_npc>: Animations/State (Animation_State + Actions/Animation_action),
//!   Enter_anim / Exit_anim / Startle_anim, CowerAnims, Min/Max_anim_delay, Never_Exit.
//! - skeleton sets PML1/PML_Life/GML1/GML_Life (PFL.. for women): <State><ID>name</ID><Animation><Filename>x.animx
//!   e.g. 'Inmate Scrub Kneel' = pml1_inmate_scrub, 'PicnicTable Sit' = pml1_ptable_st, 'Clipboard Stand' = pml1_clipbd_sd.
//! - <preset>_pre.xtbl Team + AI_Personality; ai_personalities.xtbl MeleeReaction weights:
//!   npc_prisoner = 'gang normal' (Cheer 1.0), npc_doctor = 'civilian normal' (Attack .02 Flee .40 Watch .35 Cheer .13
//!   Nothing .10), npc_prison (guards) = Team Police, 'police normal' (melee: DoNothing 1.0).
//! GUESSED (marked): reaction radius, police sight radius / delay, wander cadence, nodes only from the prison chunks,
//! 'fallback' node at the npc's own spot when the type has no retail node (InmateScrubFloor / Doctor_Clipboard are
//! not in sr2_intsrmisprison/02), the hit -> attacker attribution (nearest fighter to the victim).
//! STILWATER_NPC65=0 = old behaviour (natives stay logged stubs, no pose override).
use glam::{Mat4, Quat, Vec3};
use mlua::{MultiValue, Value};
use sr_anim::sr2_pose::Sr2Clip;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NPC65").map_or(true, |v| v.trim() != "0"))
}

/// GUESSED: bystanders within this distance of a melee hit react.
const REACT_R: f32 = 12.0;
/// GUESSED: police see a player crime within this distance (same floor: |dy| < 2.5 m).
const SIGHT_R: f32 = 20.0;
/// GUESSED: a fight is over when nobody was hit for this long.
const CALM_T: f32 = 6.0;
const BLEND: f32 = 0.25;
/// prison chunks scanned for action nodes (STILWATER_NPC65_CHUNKS=a,b overrides)
const CHUNKS: &[&str] = &["sr2_intsrmisprison", "sr2_intsrmisprison02"];

#[derive(Clone, Debug)]
struct Node { typ: String, pos: Vec3, yaw: f32, user: Option<String>, obj: String }

#[derive(Clone, Debug, Default)]
struct NpcType {
    states: Vec<(String, Vec<String>)>,
    enter: Option<String>,
    exit: Option<String>,
    startle: Option<String>,
    cower: Vec<String>,
    delay: (f32, f32),
    sitting: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ph { Walk, Enter, Loop, Action, Startle, Exit, React }

#[derive(Clone, Debug)]
struct User {
    typ: String,
    node: Option<usize>,
    at: Vec3,
    yaw: f32,
    ph: Ph,
    clip: String,
    t: f32,
    state: usize,
    wait: f32,
    walk_t: f32,
    blend: f32,
    /// melee reaction: (kind, face point engine)
    react: Option<(&'static str, Vec3)>,
}

#[derive(Clone, Debug, Default)]
struct Melee { attack: f32, flee: f32, watch: f32, cheer: f32, nothing: f32 }

struct Loaded {
    nodes: Vec<Node>,
    types: HashMap<String, NpcType>,
    /// lowercase state id -> (male clip, female clip)
    clips: HashMap<String, (Option<Arc<Sr2Clip>>, Option<Arc<Sr2Clip>>)>,
    /// lowercase preset -> (team, personality)
    presets: HashMap<String, (String, String)>,
    melee: HashMap<String, Melee>,
}

#[derive(Default)]
struct World {
    rx: Option<std::sync::mpsc::Receiver<Loaded>>,
    data: Option<Loaded>,
    requests: Vec<(String, String, Option<f32>)>,
    users: HashMap<String, User>,
    wander: HashMap<String, (Vec3, f32, f32)>,
    hp: HashMap<String, f32>,
    last_hit: f32,
    fight_at: Option<Vec3>,
    reacted: HashSet<String>,
    alert: HashMap<String, f32>,
    alerted: HashSet<String>,
    rng: u64,
    t: f32,
    log_t: f32,
    stats: HashMap<&'static str, u32>,
}

thread_local! { static W: RefCell<World> = RefCell::new(World { rng: 0x9e3779b97f4a7c15, last_hit: 99., ..Default::default() }); }

fn with<R>(f: impl FnOnce(&mut World) -> R) -> R { W.with(|w| f(&mut w.borrow_mut())) }

impl World {
    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17;
        (self.rng >> 11) as f32 / (1u64 << 53) as f32
    }
    fn bump(&mut self, k: &'static str) { *self.stats.entry(k).or_default() += 1; }
}

// ---------------------------------------------------------------------------------------------
// loading (thread)
// ---------------------------------------------------------------------------------------------

fn load(rig: sr_anim::Rig, presets: Vec<String>) -> Option<Loaded> {
    let inst = sr_formats::sr2_tables::Sr2Install::find_default()?;
    let rd = |d: &[u8], o: usize| d.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
    let rf = |d: &[u8], o: usize| d.get(o..o + 4).map_or(f32::NAN, |b| f32::from_le_bytes(b.try_into().unwrap()));
    // action node objects: checksum -> (name, [(npc type, local pos, quat yaw)])
    let mut objs: HashMap<u32, (String, Vec<(String, Vec3, f32)>)> = HashMap::new();
    if let Ok(x) = inst.xtbl("action_nodes") {
        // npc66: action_nodes.xtbl is <root><object>.. (no <Table>): records() was empty -> 'loaded 0 nodes' on every path
        let recs: Vec<&sr_formats::sr2_tables::XElem> = if x.records().is_empty() { x.root.children_named("object").collect() } else { x.records().iter().collect() };
        log::info!("npc66: action_nodes.xtbl {} objects", recs.len());
        for o in recs {
            let (Some(name), Some(ck)) = (o.str("name"), o.str("checksum").and_then(|c| c.parse::<u32>().ok())) else { continue };
            let mut v = Vec::new();
            for an in o.children_named("action_node") {
                let (Some(npc), Some(t)) = (an.str("npc"), an.str("transform")) else { continue };
                let f: Vec<f32> = t.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                if f.len() < 7 { continue; }
                v.push((npc.to_ascii_lowercase(), Vec3::new(f[0], f[1], f[2]), 2.0 * f[4].atan2(f[6])));
            }
            objs.insert(ck, (name.to_string(), v));
        }
    }
    let chunks: Vec<String> = std::env::var("STILWATER_NPC65_CHUNKS").map(|v| v.split(',').map(|s| s.trim().to_string()).collect()).unwrap_or_else(|_| CHUNKS.iter().map(|s| s.to_string()).collect());
    let mut nodes = Vec::new();
    for ch in &chunks {
        let Some(d) = inst.read(&format!("{ch}.chunk_pc")) else { continue };
        // same walk as sr2_cutscene::chunk_instance_positions
        let mut pos = 256;
        let n = rd(&d, pos) as usize;
        pos += 4 + n * 4;
        let mut ok = true;
        for _ in 0..n { match d.get(pos..).and_then(|r| r.iter().position(|&c| c == 0)) { Some(e) => pos += e + 1, None => { ok = false; break } } }
        if !ok { continue; }
        pos = (pos + 15) & !15;
        let (models, ni) = (rd(&d, pos) as usize, rd(&d, pos + 4) as usize);
        let mt = pos + 32;
        pos = (mt + models * 24 + 15) & !15;
        if pos + ni * 96 > d.len() { continue; }
        let before = nodes.len();
        for k in 0..ni {
            let o = pos + k * 96;
            let m = rd(&d, o + 88) as usize;
            if m >= models { continue; }
            let Some((oname, ans)) = objs.get(&rd(&d, mt + m * 24 + 20)) else { continue };
            let p = Vec3::new(rf(&d, o), rf(&d, o + 4), rf(&d, o + 8));
            let c: Vec<Vec3> = (0..3).map(|j| Vec3::new(rf(&d, o + 12 + 12 * j), rf(&d, o + 16 + 12 * j), rf(&d, o + 20 + 12 * j))).collect();
            let iy = c[2].x.atan2(c[2].z);
            for (typ, l, qy) in ans {
                let g = p + c[0] * l.x + c[1] * l.y + c[2] * l.z;
                // engine space mirrors X (sr2_map): pos (-x, y, z), yaw -> -yaw
                nodes.push(Node { typ: typ.clone(), pos: Vec3::new(-g.x, g.y, g.z), yaw: -(iy + qy), user: None, obj: oname.clone() });
            }
        }
        log::info!("npc65: {ch}: {} action nodes ({} instances, {} models)", nodes.len() - before, ni, models);
    }
    // action node npc types
    let mut types = HashMap::new();
    if let Ok(x) = inst.xtbl("action_node_npcs") {
        for r in x.records() {
            let Some(name) = r.str("Name") else { continue };
            let mut t = NpcType { delay: (r.f32("Min_anim_delay").unwrap_or(3.0), r.f32("Max_anim_delay").unwrap_or(6.0)), ..Default::default() };
            if let Some(a) = r.child("Animations") {
                for s in a.children_named("State") {
                    let Some(st) = s.str("Animation_State") else { continue };
                    let acts = s.child("Actions").map(|x| x.children_named("Animation_action").map(|c| c.text().to_ascii_lowercase()).filter(|c| !c.is_empty()).collect()).unwrap_or_default();
                    t.states.push((st.to_ascii_lowercase(), acts));
                }
            }
            t.enter = r.str("Enter_anim").map(|s| s.to_ascii_lowercase());
            t.exit = r.str("Exit_anim").map(|s| s.to_ascii_lowercase());
            t.startle = r.str("Startle_anim").map(|s| s.to_ascii_lowercase());
            t.cower = r.child("CowerAnims").map(|x| x.children_named("CowerAnim").map(|c| c.text().to_ascii_lowercase()).collect()).unwrap_or_default();
            types.insert(name.to_ascii_lowercase(), t);
        }
    }
    // anim state id -> file per skeleton set chain
    let sets = |names: &[&str]| -> HashMap<String, String> {
        let mut m = HashMap::new();
        for n in names {
            let Some(b) = inst.read(&format!("{n}.xtbl")) else { continue };
            let Ok(x) = sr_formats::sr2_tables::parse_xml(&b) else { continue };
            x.walk(&mut |e, _| {
                if e.name.eq_ignore_ascii_case("State") && let (Some(id), Some(f)) = (e.str("ID"), e.str("Animation/Filename")) {
                    m.entry(id.to_ascii_lowercase()).or_insert_with(|| f.to_ascii_lowercase().replace(".animx", ""));
                }
            });
        }
        m
    };
    let male = sets(&["PML1", "PML_Life", "GML1", "GML_Life"]);
    let female = sets(&["PFL1", "PFL_Life", "GFL1", "GFL_Life", "PML_Life"]);
    let mut want: HashSet<String> = HashSet::new();
    for t in types.values() {
        for (s, a) in &t.states { want.insert(s.clone()); want.extend(a.iter().cloned()); }
        want.extend(t.enter.iter().chain(t.exit.iter()).chain(t.startle.iter()).cloned());
        want.extend(t.cower.iter().cloned());
    }
    for s in ["react cheer", "react cheer 2", "react startle", "stand"] { want.insert(s.into()); }
    // only the types the prison uses are worth parsing (all 300+ types = thousands of clips): types with a node here + the tss01 ones
    let used: HashSet<String> = nodes.iter().map(|n| n.typ.clone()).chain(["inmatescrubfloor", "picnictablesit", "doctor_clipboard"].iter().map(|s| s.to_string())).collect();
    want.retain(|s| types.iter().any(|(k, t)| used.contains(k) && (t.states.iter().any(|(a, b)| a == s || b.contains(s)) || t.enter.as_deref() == Some(s) || t.exit.as_deref() == Some(s) || t.startle.as_deref() == Some(s) || t.cower.contains(s))) || s.starts_with("react") || s == "stand");
    let mut clips = HashMap::new();
    if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) {
        let get = |f: &str| -> Option<Arc<Sr2Clip>> {
            let e = v.find(&format!("{f}.anim_pc"))?;
            let d = v.read(e).ok()?;
            Sr2Clip::parse(f, &d, &rig).ok().filter(|c| c.anim.ticks > 0).map(Arc::new)
        };
        let mut miss = Vec::new();
        for s in &want {
            let m = male.get(s).and_then(|f| get(f));
            let f = female.get(s).and_then(|f| get(f));
            if m.is_none() && f.is_none() { miss.push(s.clone()); continue; }
            clips.insert(s.clone(), (m, f));
        }
        log::info!("npc65: {} anim states loaded, missing {:?}", clips.len(), miss);
    }
    // presets -> team / personality, personality -> melee reaction
    let mut pmap = HashMap::new();
    for p in presets {
        if let Ok(x) = inst.xtbl(&format!("{p}_pre")) && let Some(r) = x.records().first() {
            pmap.insert(p.to_ascii_lowercase(), (r.str("Team").unwrap_or("").to_ascii_lowercase(), r.str("AI_Personality").unwrap_or("").to_ascii_lowercase()));
        }
    }
    let mut melee = HashMap::new();
    if let Ok(x) = inst.xtbl("ai_personalities") {
        for r in x.records() {
            let (Some(n), Some(m)) = (r.str("Name"), r.child("MeleeReaction")) else { continue };
            melee.insert(n.to_ascii_lowercase(), Melee { attack: m.f32("Attack").unwrap_or(0.), flee: m.f32("Flee").unwrap_or(0.), watch: m.f32("Watch").unwrap_or(0.), cheer: m.f32("Cheer").unwrap_or(0.), nothing: m.f32("DoNothing").unwrap_or(0.) });
        }
    }
    log::info!("npc65: loaded {} nodes, {} npc types, presets {:?}", nodes.len(), types.len(), pmap);
    Some(Loaded { nodes, types, clips, presets: pmap, melee })
}

// ---------------------------------------------------------------------------------------------
// natives (sr2_mission natives57 hook)
// ---------------------------------------------------------------------------------------------

type Reg<'a> = &'a dyn Fn(&str, Box<dyn Fn(&mlua::Lua, MultiValue) -> mlua::Result<MultiValue>>) -> mlua::Result<()>;

fn s(a: &MultiValue, i: usize) -> Option<String> { match a.get(i)? { Value::String(s) => Some(s.to_string_lossy().to_string()), _ => None } }
fn n(a: &MultiValue, i: usize) -> Option<f32> { match a.get(i)? { Value::Number(n) => Some(*n as f32), Value::Integer(n) => Some(*n as f32), _ => None } }

pub(crate) fn natives(reg: Reg) -> mlua::Result<()> {
    with(|w| { w.users.clear(); w.requests.clear(); w.wander.clear(); w.alerted.clear(); w.alert.clear(); w.reacted.clear(); w.hp.clear(); if let Some(d) = w.data.as_mut() { for nd in &mut d.nodes { nd.user = None; } } });
    // npc_use_closest_action_node_of_type(npc, type [, max dist])
    reg("npc_use_closest_action_node_of_type", Box::new(|_, a| {
        if let (Some(who), Some(t)) = (s(&a, 0), s(&a, 1)) { with(|w| w.requests.push((who.to_ascii_lowercase(), t.to_ascii_lowercase(), n(&a, 2)))); }
        Ok(MultiValue::new())
    }))?;
    // wander_start(npc, nav, radius): engine resolves the nav as the npc's spot when the body exists (GUESSED: nav = its start nav)
    reg("wander_start", Box::new(|_, a| {
        if let Some(who) = s(&a, 0) { let r = n(&a, 2).unwrap_or(2.0); with(|w| { w.wander.insert(who.to_ascii_lowercase(), (Vec3::NAN, r, 1.0)); }); }
        Ok(MultiValue::new())
    }))?;
    reg("wander_stop", Box::new(|_, a| { if let Some(who) = s(&a, 0) { with(|w| { w.wander.remove(&who.to_ascii_lowercase()); }); } Ok(MultiValue::new()) }))?;
    reg("npc_stop_using_action_node", Box::new(|_, a| { if let Some(who) = s(&a, 0) { with(|w| leave(w, &who.to_ascii_lowercase(), "script")); } Ok(MultiValue::new()) }))?;
    for nm in ["action_nodes_restrict_spawning", "action_nodes_enable"] { reg(nm, Box::new(|_, _| Ok(MultiValue::new())))?; }
    crate::sr2_police66::natives(reg)?; // npc66
    crate::sr2_civ67::reset(); // civ67
    Ok(())
}

fn leave(w: &mut World, name: &str, why: &str) {
    if let Some(u) = w.users.remove(name) {
        if let (Some(i), Some(d)) = (u.node, w.data.as_mut()) && let Some(nd) = d.nodes.get_mut(i) { nd.user = None; }
        log::info!("npc65: {name} leaves {} ({why})", u.typ);
    }
}

/// civ67: the npc leaves its action node (its reaction / attack drives it now).
pub(crate) fn release67(name: &str) { with(|w| leave(w, name, "civ67 reaction")); } // civ67

/// Gunfire / explosion panic (no SR2 guns yet; for fight65 / later weapons): civilians within 25 m flee.
#[allow(dead_code)]
pub(crate) fn gunfire65(at_engine: Vec3, shooter: &str) {
    with(|w| { w.fight_at = Some(at_engine); w.last_hit = 0.; w.stats.insert("gunfire", 1); let _ = shooter; });
}

// ---------------------------------------------------------------------------------------------
// per frame (Sr2Npcs::update)
// ---------------------------------------------------------------------------------------------

/// Once per frame before the npc poses: loading, node requests, walk-to-node, wander, melee reactions, police alert.
pub(crate) fn frame(io: Option<&crate::sr2_mission::Io>, rig: &sr_anim::Rig, dt: f32) {
    if let Some(io) = io { let _p70 = crate::prof70::scope("ai.police66"); crate::sr2_police66::frame(io, rig, dt); } // npc66: police / guard AI // perfcpu70 scope
    if let Some(io) = io { let _p70 = crate::prof70::scope("ai.civ67"); crate::sr2_civ67::frame(io, rig, dt); } // civ67 (npc69: + rig for the cower clips): civilian perception / reactions
    if !on() { return; }
    let Some(io) = io else { return };
    with(|w| {
        w.t += dt;
        if w.data.is_none() && w.rx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let rig = rig.clone();
            let presets: Vec<String> = io.chars.values().map(|c| c.0.clone()).collect::<HashSet<_>>().into_iter().collect();
            let _ = std::thread::Builder::new().name("npc65load".into()).spawn(move || { if let Some(l) = load(rig, presets) { let _ = tx.send(l); } });
            w.rx = Some(rx);
        }
        if let Some(rx) = &w.rx && let Ok(l) = rx.try_recv() { w.data = Some(l); w.rx = None; }
        if w.data.is_none() { return; }
        step(w, io, dt);
    });
}

fn alive(io: &crate::sr2_mission::Io, n: &str) -> bool { io.actors.get(n).is_some_and(|a| !a.dead && !a.removed) && crate::sr2_combat::exists(n) }

fn step(w: &mut World, io: &crate::sr2_mission::Io, dt: f32) {
    // 1) node requests -> users
    let reqs = std::mem::take(&mut w.requests);
    for (who, typ, maxd) in reqs {
        let Some((p, yaw)) = crate::sr2_combat::pos(&who) else { w.requests.push((who, typ, maxd)); continue };
        if !alive(io, &who) { continue; }
        leave(w, &who, "new request");
        let d = w.data.as_mut().unwrap();
        let best = d.nodes.iter().enumerate().filter(|(_, nd)| nd.typ == typ && nd.user.is_none() && (nd.pos.y - p.y).abs() < 2.0)
            .map(|(i, nd)| (i, nd.pos.distance(p))).filter(|(_, dd)| maxd.is_none_or(|m| *dd <= m.max(3.0)) && *dd < 15.0)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let (node, at, ny, how) = match best {
            Some((i, dd)) => { d.nodes[i].user = Some(who.clone()); (Some(i), d.nodes[i].pos, d.nodes[i].yaw, format!("retail node #{i} on {} d {dd:.2} m", d.nodes[i].obj)) }
            None => (None, p, yaw, "fallback: own spot (GUESSED: no retail node of this type in the prison chunks)".to_string()),
        };
        if !d.types.contains_key(&typ) { log::warn!("npc65: {who}: unknown action node npc type {typ}"); continue; }
        log::info!("npc65: {who} uses {typ}: {how} at {at:.2} yaw {:.0}", ny.to_degrees());
        w.users.insert(who.clone(), User { typ, node, at, yaw: ny, ph: Ph::Walk, clip: String::new(), t: 0., state: 0, wait: 0., walk_t: 0., blend: 0., react: None });
        w.bump("node_users");
    }
    // 2) health watch -> melee hits (victim, attacker = nearest other fighter, GUESSED)
    let mut names: Vec<String> = io.actors.iter().filter(|(_, a)| !a.removed).map(|(n, _)| n.clone()).collect();
    names.push(crate::sr2_combat::PLAYER.to_string());
    let mut hits = Vec::new();
    for nme in &names {
        let Some(h) = crate::sr2_combat::health(nme) else { continue };
        let old = w.hp.insert(nme.clone(), h);
        if let Some(o) = old && h < o - 0.5 { hits.push(nme.clone()); }
    }
    w.last_hit += dt;
    for v in hits {
        let Some((vp, _)) = crate::sr2_combat::pos(&v) else { continue };
        let att = names.iter().filter(|n| **n != v).filter_map(|n| crate::sr2_combat::pos(n).map(|(p, _)| (n.clone(), p.distance(vp)))).filter(|(_, d)| *d < 2.6).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0);
        w.last_hit = 0.;
        w.fight_at = Some(vp);
        w.bump("hits");
        // the victim leaves its node (combat drives it now: fights back / flinches)
        if w.users.contains_key(&v) { leave(w, &v, "hit"); }
        // police: the player's crime in sight -> alert, then attack (leash stays: chase only within it)
        if att.as_deref() == Some(crate::sr2_combat::PLAYER) {
            let pp = crate::sr2_combat::pos(crate::sr2_combat::PLAYER).map(|x| x.0).unwrap_or(vp);
            for g in &names {
                if w.alerted.contains(g) || w.alert.contains_key(g) || g == &v || !alive(io, g) { continue; }
                let police = io.chars.get(g).and_then(|c| w.data.as_ref().unwrap().presets.get(&c.0.to_ascii_lowercase())).is_some_and(|(t, _)| t == "police");
                let Some((gp, _)) = crate::sr2_combat::pos(g) else { continue };
                let a = io.actors.get(g);
                if !police || a.is_some_and(|a| a.ignore_ai || a.attack.is_some()) || gp.distance(pp) > SIGHT_R || (gp.y - pp.y).abs() > 2.5 { continue; }
                if crate::sr2_police66::on() { crate::sr2_police66::crime(g); w.alerted.insert(g.clone()); log::info!("npc65: police {g} sees the player hit {v} -> npc66 crime"); continue; } // npc66
                log::info!("npc65: police {g} sees the player hit {v} (d {:.1} m) -> alert", gp.distance(pp));
                crate::sr2_sfx61::persona61(g, "threat - alert (solo attack)", Some(Vec3::new(-gp.x, gp.y, gp.z)));
                w.alert.insert(g.clone(), 0.6); // GUESSED alert -> attack delay
                w.bump("police_alert");
            }
        }
        // bystanders: ai_personalities MeleeReaction of their preset
        for b in names.clone() {
            if b == v || att.as_deref() == Some(b.as_str()) || b == crate::sr2_combat::PLAYER || w.reacted.contains(&b) || !alive(io, &b) { continue; }
            let Some((bp, _)) = crate::sr2_combat::pos(&b) else { continue };
            if bp.distance(vp) > REACT_R || (bp.y - vp.y).abs() > 2.5 { continue; }
            let a = io.actors.get(&b);
            if a.is_some_and(|a| a.ignore_ai || a.attack.is_some() || a.follow) { continue; }
            let (team, pers) = io.chars.get(&b).and_then(|c| w.data.as_ref().unwrap().presets.get(&c.0.to_ascii_lowercase()).cloned()).unwrap_or_default();
            if team == "police" { continue; }
            let m = w.data.as_ref().unwrap().melee.get(&pers).cloned().unwrap_or(Melee { nothing: 1.0, ..Default::default() });
            let tot = (m.attack + m.flee + m.watch + m.cheer + m.nothing).max(1e-3);
            let mut r = w.rand() * tot;
            let kind = [("attack", m.attack), ("flee", m.flee), ("watch", m.watch), ("cheer", m.cheer), ("nothing", m.nothing)].into_iter().find(|(_, p)| { r -= p; r < 0. }).map_or("nothing", |k| k.0);
            w.reacted.insert(b.clone());
            log::info!("npc65: {b} ({pers}) melee reaction {kind} to {v} hit by {att:?} d {:.1} m", bp.distance(vp));
            w.bump(kind);
            match kind {
                "attack" => { if let Some(x) = &att { leave(w, &b, "attack"); crate::sr2_combat::attack(&b, Some(x)); } }
                "flee" => { leave(w, &b, "flee"); crate::sr2_sfx61::persona61(&b, "flee", Some(Vec3::new(-bp.x, bp.y, bp.z))); crate::sr2_combat::flee(&b, att.as_deref().unwrap_or(&v)); }
                "watch" | "cheer" => {
                    let kind: &'static str = if kind == "watch" { "watch" } else { "cheer" };
                    let d = w.data.as_ref().unwrap();
                    match w.users.get_mut(&b) {
                        // on a node: startle (seated) or stand up (exit) then react; Never_Exit seats keep sitting
                        Some(u) => {
                            let t = d.types.get(&u.typ);
                            if let Some(e) = t.and_then(|t| t.exit.clone()) && matches!(u.ph, Ph::Loop | Ph::Action | Ph::Enter) { u.ph = Ph::Exit; u.clip = e; u.t = 0.; u.blend = 0.; u.react = Some((kind, vp)); }
                            else if let Some(s) = t.and_then(|t| t.startle.clone()) && matches!(u.ph, Ph::Loop | Ph::Action) { u.ph = Ph::Startle; u.clip = s; u.t = 0.; u.blend = 0.; }
                        }
                        None => { w.users.insert(b.clone(), User { typ: String::new(), node: None, at: bp, yaw: 0., ph: Ph::React, clip: if kind == "cheer" { "react cheer".into() } else { String::new() }, t: 0., state: 0, wait: 0., walk_t: 0., blend: 0., react: Some((kind, vp)) }); }
                    }
                }
                _ => {}
            }
        }
    }
    // fight over: reactors go back to their nodes / idle
    if w.last_hit > CALM_T && !w.reacted.is_empty() {
        log::info!("npc65: fight over ({} reacted)", w.reacted.len());
        w.reacted.clear();
        w.fight_at = None;
        let back: Vec<String> = w.users.iter().filter(|(_, u)| u.react.is_some()).map(|(n, _)| n.clone()).collect();
        for b in back {
            let u = w.users.get_mut(&b).unwrap();
            u.react = None;
            if u.typ.is_empty() { w.users.remove(&b); } else { u.ph = Ph::Walk; u.walk_t = 0.; }
        }
    }
    // police alert timers -> attack
    let due: Vec<String> = w.alert.iter_mut().filter_map(|(g, t)| { *t -= dt; (*t <= 0.).then(|| g.clone()) }).collect();
    for g in due {
        w.alert.remove(&g);
        w.alerted.insert(g.clone());
        w.wander.remove(&g);
        leave(w, &g, "alert");
        crate::sr2_combat::attack(&g, Some(crate::sr2_combat::PLAYER));
        log::info!("npc65: police {g} attacks the player (leash kept)");
    }
    // 3) users: walk to node / animate
    let ks: Vec<String> = w.users.keys().cloned().collect();
    for k in ks {
        if !alive(io, &k) || io.actors.get(&k).is_some_and(|a| a.attack.is_some()) { leave(w, &k, "dead/removed/attacking"); continue; }
        let r = w.rand();
        let d = w.data.as_ref().unwrap();
        let u = w.users.get_mut(&k).unwrap();
        let ty = d.types.get(&u.typ).cloned().unwrap_or_default();
        let dur = |c: &str| d.clips.get(c).and_then(|x| x.0.as_ref().or(x.1.as_ref())).map_or(0., |c| c.duration());
        u.t += dt;
        u.blend = (u.blend + dt / BLEND).min(1.0);
        match u.ph {
            Ph::Walk => {
                let Some((p, _)) = crate::sr2_combat::pos(&k) else { continue };
                let dd = Vec3::new(u.at.x - p.x, 0., u.at.z - p.z).length();
                u.walk_t += dt;
                if dd > 0.35 && u.walk_t < 10.0 {
                    if u.walk_t <= dt * 1.5 || (u.walk_t % 1.0) < dt { crate::sr2_combat::order(&k, crate::sr2_combat::Order::MoveTo { at: u.at, speed: 1.3 }); }
                } else {
                    crate::sr2_combat::go_idle(&k);
                    u.ph = if let Some(e) = ty.enter.clone().filter(|e| d.clips.contains_key(e)) { u.clip = e; Ph::Enter } else { Ph::Loop };
                    if u.ph == Ph::Loop { u.state = 0; u.clip = ty.states.first().map(|s| s.0.clone()).unwrap_or_default(); u.wait = ty.delay.0 + r * (ty.delay.1 - ty.delay.0); }
                    u.t = 0.; u.blend = 0.;
                }
            }
            Ph::Enter | Ph::Action | Ph::Startle => {
                if u.t >= dur(&u.clip) {
                    u.ph = Ph::Loop; u.clip = ty.states.get(u.state).map(|s| s.0.clone()).unwrap_or_default(); u.t = 0.;
                    u.wait = ty.delay.0 + r * (ty.delay.1 - ty.delay.0);
                }
            }
            Ph::Loop => {
                u.wait -= dt;
                if u.wait <= 0. && !ty.states.is_empty() {
                    // retail Min/Max_anim_delay: pick a state, play one of its actions (if any)
                    u.state = ((r * ty.states.len() as f32) as usize).min(ty.states.len() - 1);
                    let (st, acts) = ty.states[u.state].clone();
                    let act = acts.iter().find(|a| d.clips.contains_key(*a)).cloned();
                    if let Some(a) = act { u.ph = Ph::Action; u.clip = a; } else { u.clip = st; }
                    u.t = 0.; u.blend = 0.;
                    u.wait = ty.delay.0 + r * (ty.delay.1 - ty.delay.0);
                }
            }
            Ph::Exit => {
                if u.t >= dur(&u.clip) {
                    if let Some((kind, _)) = u.react { u.ph = Ph::React; u.clip = if kind == "cheer" { "react cheer".into() } else { String::new() }; u.t = 0.; u.blend = 0.; } else { u.ph = Ph::Walk; }
                }
            }
            Ph::React => {
                if !u.clip.is_empty() && u.t >= dur(&u.clip) { u.t = 0.; u.clip = if r < 0.5 { "react cheer".into() } else { "react cheer 2".into() }; }
            }
        }
    }
    // 4) wander (cafe guards: wander_start r 2.0) - only idle, unalerted, not on orders
    let wk: Vec<String> = w.wander.keys().cloned().collect();
    for g in wk {
        if !alive(io, &g) || w.alerted.contains(&g) || crate::sr2_police66::engaged(&g) || io.actors.get(&g).is_some_and(|a| a.attack.is_some() || a.ignore_ai) { continue; }
        let Some((p, _)) = crate::sr2_combat::pos(&g) else { continue };
        let r1 = w.rand(); let r2 = w.rand(); let r3 = w.rand();
        let e = w.wander.get_mut(&g).unwrap();
        if !e.0.is_finite() { e.0 = p; log::info!("npc65: {g} wanders r {:.1} around {p:.2}", e.1); }
        e.2 -= dt;
        if e.2 <= 0. {
            // GUESSED cadence: a new point every 4-8 s at walk speed
            e.2 = 4.0 + 4.0 * r1;
            let a = r2 * std::f32::consts::TAU;
            let to = e.0 + Vec3::new(a.sin(), 0., a.cos()) * e.1 * r3.sqrt();
            crate::sr2_combat::order(&g, crate::sr2_combat::Order::MoveTo { at: to, speed: 1.1 });
        }
    }
    w.log_t += dt;
    if w.log_t > 5.0 {
        w.log_t = 0.;
        let ph: Vec<String> = w.users.iter().map(|(n, u)| format!("{n}:{:?}:{}", u.ph, u.clip)).collect();
        log::info!("npc65: t {:.0} users {ph:?} wander {} alerted {:?} stats {:?}", w.t, w.wander.len(), w.alerted, w.stats);
    }
}

/// Per npc after sr2_combat's pose: the action-node / reaction clip over it + the node transform.
pub(crate) fn pose(name: &str, rig: &sr_anim::Rig, female: bool, base: Vec<(Quat, Vec3)>, transform: &mut Mat4) -> Vec<(Quat, Vec3)> {
    let base = crate::sr2_police66::pose(name, rig, base, transform); // npc66: gun aim / fire / reload
    let base = crate::sr2_civ67::pose69(name, rig, base); // npc69: civilians cower at gunfire
    if !on() { return base; }
    with(|w| {
        let (Some(d), Some(u)) = (w.data.as_ref(), w.users.get(name)) else { return base };
        if u.ph == Ph::Walk { return base; }
        let clip = d.clips.get(&u.clip).and_then(|c| if female { c.1.as_ref().or(c.0.as_ref()) } else { c.0.as_ref().or(c.1.as_ref()) });
        let at_node = !matches!(u.ph, Ph::React);
        if at_node {
            *transform = Mat4::from_rotation_translation(Quat::from_rotation_y(u.yaw), u.at);
        } else if let Some((_, f)) = u.react {
            let p = transform.w_axis.truncate();
            let to = f - p;
            if to.length_squared() > 0.01 { *transform = Mat4::from_rotation_translation(Quat::from_rotation_y(to.x.atan2(to.z)), p); }
        }
        let Some(c) = clip else { return base };
        let looping = matches!(u.ph, Ph::Loop | Ph::React);
        let t = if looping { u.t % c.duration().max(1e-3) } else { u.t.min(c.duration() * 0.999) };
        let p = c.sample_local_trs(rig, t);
        if u.blend >= 1.0 { p } else { sr_anim::sr2_pose::blend_local(&base, &p, u.blend) }
    })
}
