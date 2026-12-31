// SPDX-License-Identifier: Apache-2.0
//! club96 (session 96): retail action-node population of SR2 interiors (first: Tee'N'Ay strip club, sr2_chunk103_sc).
//! New file, owner club96. STILWATER_CLUB96=0 = old behaviour (club empty except mission characters).
//!
//! RETAIL (VERIFIED, dumps _engine_scratch/s96/club96x, script _engine_scratch/s96/club96_nodes.py):
//! - sr2_chunk103_sc.chunk_pc (Tee'N'Ay interior) places action-node objects (action_nodes.xtbl): 6 'Stripper' nodes on
//!   Crib_PimpPole01 (the poles), 29 'StoolSitter' on StoolBarA01 (bar stools), 7 'LapDancer' + 7 'LapDanceRecive' pairs on
//!   CouchBarA01, 1 'NormalSit' on ChairExecA01. No Bartender / Bouncer / Dancing* node in the club chunks (103_sc, 103, 135, 136).
//! - action_node_npcs.xtbl: Stripper = <Model>npc_stripper_female, female, state 'pole stand' + actions 'pole dance a/b',
//!   delay 2-5 s, Spawn_Only, Never_Exit, Required_NPC, Spawn_Priority 'Action Node (high)'; LapDancer = npc_stripper_female
//!   'Lapdance Stand Give' (Required_NPC, synced); LapDanceRecive = male 'Lapdance Sit Get' (Required_NPC); StoolSitter = no model
//!   list, states 'Stool Sit'/'Stool Beer'/'Stool Cig' + actions 'Stool Sit LookAround'/'Stool Beer Drink'/'Stool Cig Smoke',
//!   delay 2-5.1 s, Never_Exit, startle 'Stool Sit Startled'; NormalSit = 'Chair Sit'.
//! - tss02.lua: no action_nodes_restrict_spawning(true) until the courthouse (tss02_go_to_the_courtroom), so retail action-node
//!   spawning is live in Tee'N'Ay during the brawl; the mission itself only adds the Brotherhood brawl group (c000 c001 c006 c007).
//! GUESSED (marked): spawn / despawn radius, share of non-required nodes filled, patron models (nodes without a model list =
//! retail ambient district population, not reproduced), action timing / blends, startle trigger.
//! Engine space = retail with X mirrored (same as sr2_npc65).

use glam::{Mat4, Quat, Vec3};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use sr_anim::sr2_pose::Sr2Clip;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CLUB96").map_or(true, |v| v.trim() != "0"))
}

/// club97 (session 97): startle / cower when a fight or gunfire starts near the actors, player collision with the actors,
/// lap-dance pair sync (Synced_Animation). STILWATER_CLUB97=0 = club96 behaviour.
pub(crate) fn on97() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_CLUB97").map_or(true, |v| v.trim() != "0"))
}
/// club97 GUESSED: danger (brawl fighter attacking / gunshot) within this distance (m) of an actor startles it; scared for SCARED_S s.
const STARTLE_R: f32 = 20.0;
const SCARED_S: f32 = 8.0;
/// club97 GUESSED: actor collision cylinder radius (m) + player radius.
const BODY_R: f32 = 0.35;
const PLAYER_R: f32 = 0.3;
static SHOTS97: std::sync::Mutex<Vec<Vec3>> = std::sync::Mutex::new(Vec::new());
/// club97: a gunshot at an engine-space point (called from sr2_civ67::gunshot67).
pub(crate) fn gunshot97(at_engine: Vec3) { if on97() && let Ok(mut v) = SHOTS97.lock() && v.len() < 32 { v.push(at_engine); } }

/// GUESSED: actors exist while the player is within this distance (m) of their node, dropped beyond DESPAWN_R.
const SPAWN_R: f32 = 45.0;
const DESPAWN_R: f32 = 60.0;
/// GUESSED: share of non-required nodes (stool sitters, chair) that get an actor. STILWATER_CLUB96_FILL overrides.
fn fill() -> f32 { if crate::envc146::on() { static C146: std::sync::OnceLock<f32> = std::sync::OnceLock::new(); return *C146.get_or_init(fill_raw146); } fill_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn fill_raw146() -> f32 { std::env::var("STILWATER_CLUB96_FILL").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.6f32).clamp(0.0, 1.0) }
/// interior chunks whose action nodes are populated (STILWATER_CLUB96_CHUNKS=a,b overrides)
fn chunks() -> Vec<String> {
    std::env::var("STILWATER_CLUB96_CHUNKS").map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_else(|_| vec!["sr2_chunk103_sc".into()])
}
/// GUESSED patron bodies for nodes without a retail <Model_List> (retail fills them from the district's ambient spawn set):
/// the DancingMale / DancingFemale model lists of action_node_npcs.xtbl.
const PATRON_M: &[&str] = &["npc_young_male_generic", "npc_young_male_generic_2", "npc_rich_male", "npc_athlete_male"];
const PATRON_F: &[&str] = &["npc_young_female_generic", "npc_rich_female"];

type Clips2 = (Option<Arc<Sr2Clip>>, Option<Arc<Sr2Clip>>);

#[derive(Clone, Debug)]
struct Spec { typ: String, pos: Vec3, yaw: f32, character: String, female: bool, obj: u32 /* club97: chunk instance (node group) */, ipos: Vec3 /* stool97: retail instance origin */ }

#[derive(Clone, Default)]
struct Type96 { states: Vec<(Clips2, Vec<Clips2>)>, startle: Clips2, delay: (f32, f32), cower: Vec<(Clips2, Clips2)> /* club97: (sit-to-cower action, cower loop state) */, synced: bool /* club97 */, flee: bool /* flee98: retail Never_Exit ('can be caused to flee'), not Can_Not_Exit */ }

enum Msg {
    Rig(Box<sr_anim::Rig>),
    Specs(Vec<Spec>, HashMap<String, Type96>),
    Body(String, Option<Box<crate::sr2_peds::CpuBody>>),
    Flee98(Box<FleeClips>), // flee98
}

struct Live { spec: usize, pals: Vec<Vec<Mat4>>, transform: Mat4, state: usize, t: f32, act: Option<(usize, f32)>, next: f32, startle: Option<f32>, scared: f32 /* club97 */, cower: Option<(usize, f32, f32)> /* club97: (anim, time, out-blend) */, body: Option<Vec3> /* club97: engine pos of the root bone (collision) */, bones97: Vec<Vec3> /* club97: engine bone positions while the player is near */, last97: f32 /* club97: s since the last startle */, slide99: Vec3 /* body99b: eased engine-space shift of the drawn body (stool startle legs off the seat) */, home98: Mat4 /* flee98: node transform */, flee98: Option<Flee98> /* flee98 */ }

/// club96: interior action-node actors (field of sr2_map::WalkMap).
#[derive(Default)]
pub(crate) struct Club96 {
    tx: Option<std::sync::mpsc::Sender<String>>,
    rx: Option<std::sync::mpsc::Receiver<Msg>>,
    rig: Option<Box<sr_anim::Rig>>,
    specs: Vec<Spec>,
    types: HashMap<String, Type96>,
    asked: HashSet<String>,
    bodies: HashMap<String, Option<crate::sr2_peds::GpuBody>>,
    live: Vec<Live>,
    log_t: f32,
    danger_log97: f32, // club97
    fc98: Option<Box<FleeClips>>, // flee98
    gone98: HashMap<usize, f32>, // flee98: spec -> s since its actor fled and despawned
    calm98: f32, // flee98: s since the last danger
    t98: f32, // flee98: active clock (QA shot)
    log98: f32, // flee98
}

fn h32(s: &str) -> u32 { sr_formats::sr2_charmesh::sr2_name_crc(s) }

/// skeleton-set state / action id -> (male, female) clip (same lookup as clerk89 state_clips, <State> and <Action>).
fn state_clips(sets: &[(bool, sr_formats::sr2_tables::XElem)], anims: Option<&sr_formats::sr2_vpp::Sr2Vpp>, rig: &sr_anim::Rig, state: &str) -> Clips2 {
    let want = state.to_ascii_lowercase();
    let find = |fem: bool| -> Option<String> {
        for (f, x) in sets {
            if *f != fem { continue; }
            let mut hit: Option<String> = None;
            x.walk(&mut |e, _| {
                if hit.is_none() && (e.name.eq_ignore_ascii_case("State") || e.name.eq_ignore_ascii_case("Action")) && let (Some(id), Some(fl)) = (e.str("ID"), e.str("Animation/Filename")) && id.eq_ignore_ascii_case(&want) { hit = Some(fl.to_ascii_lowercase().replace(".animx", "")); }
            });
            if hit.is_some() { return hit; }
        }
        None
    };
    let Some(v) = anims else { return (None, None) };
    let get = |f: Option<String>| -> Option<Arc<Sr2Clip>> {
        let f = f?;
        let e = v.find(&format!("{f}.anim_pc"))?;
        let d = v.read(e).ok()?;
        Sr2Clip::parse(&f, &d, rig).ok().filter(|c| c.anim.ticks > 0).map(Arc::new)
    };
    (get(find(false)), get(find(true)))
}

fn loader(rx: std::sync::mpsc::Receiver<String>, tx: std::sync::mpsc::Sender<Msg>) {
    let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { log::warn!("club96: no SR2 install"); return };
    let t0 = std::time::Instant::now();
    let rd = |d: &[u8], o: usize| d.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
    let rf = |d: &[u8], o: usize| d.get(o..o + 4).map_or(f32::NAN, |b| f32::from_le_bytes(b.try_into().unwrap()));
    // action node objects: checksum -> [(npc type, local pos, quat yaw)] (as npc65)
    let mut objs: HashMap<u32, Vec<(String, Vec3, f32)>> = HashMap::new();
    if let Ok(x) = inst.xtbl("action_nodes") {
        let recs: Vec<&sr_formats::sr2_tables::XElem> = if x.records().is_empty() { x.root.children_named("object").collect() } else { x.records().iter().collect() };
        for o in recs {
            let Some(ck) = o.str("checksum").and_then(|c| c.parse::<u32>().ok()) else { continue };
            let mut v = Vec::new();
            for an in o.children_named("action_node") {
                let (Some(npc), Some(t)) = (an.str("npc"), an.str("transform")) else { continue };
                let f: Vec<f32> = t.split_whitespace().filter_map(|s| s.parse().ok()).collect();
                if f.len() < 7 { continue; }
                v.push((npc.to_string(), Vec3::new(f[0], f[1], f[2]), 2.0 * f[4].atan2(f[6])));
            }
            objs.insert(ck, v);
        }
    }
    // retail node npc types
    struct Raw { models: Vec<String>, female: Option<bool>, required: bool, states: Vec<(String, Vec<String>)>, startle: Option<String>, delay: (f32, f32), cower: Vec<String>, synced: bool, flee: bool }
    let mut raw: HashMap<String, Raw> = HashMap::new();
    if let Ok(x) = inst.xtbl("action_node_npcs") {
        for r in x.records() {
            let Some(name) = r.str("Name") else { continue };
            let models = r.child("Model_List").map(|m| m.children_named("Model").map(|c| c.text().trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
            let female = r.str("Sex").map(|s| s.trim().eq_ignore_ascii_case("female"));
            let required = r.str("Required_NPC").is_some_and(|s| s.trim().eq_ignore_ascii_case("true"));
            let mut states = Vec::new();
            if let Some(a) = r.child("Animations") {
                for s in a.children_named("State") {
                    let Some(st) = s.str("Animation_State") else { continue };
                    let acts = s.child("Actions").map(|x| x.children_named("Animation_action").map(|c| c.text().trim().to_string()).filter(|c| !c.is_empty()).collect()).unwrap_or_default();
                    states.push((st.to_string(), acts));
                }
            }
            let cower = r.child("CowerAnims").map(|c| c.children_named("CowerAnim").map(|c| c.text().trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default(); // club97: retail CowerAnims (NormalSit: Chair Cower A/B/C)
            let synced = r.str("Synced_Animation").is_some_and(|s| s.trim().eq_ignore_ascii_case("true")); // club97
            raw.insert(name.to_ascii_lowercase(), Raw { models, female, required, states, startle: r.str("Startle_anim").map(str::to_string), delay: (r.f32("Min_anim_delay").unwrap_or(3.0), r.f32("Max_anim_delay").unwrap_or(6.0)), cower, synced, flee: r.str("Never_Exit").is_some_and(|s| s.trim().eq_ignore_ascii_case("true")) && !r.str("Can_Not_Exit").is_some_and(|s| s.trim().eq_ignore_ascii_case("true")) /* flee98 */ });
        }
    }
    let fill = fill();
    let mut specs = Vec::new();
    for ch in chunks() {
        let Some(d) = inst.read(&format!("{ch}.chunk_pc")) else { log::warn!("club96: {ch}.chunk_pc missing"); continue };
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
        let mut counts: HashMap<String, (usize, usize)> = HashMap::new();
        for k in 0..ni {
            let o = pos + k * 96;
            let m = rd(&d, o + 88) as usize;
            if m >= models { continue; }
            let Some(ans) = objs.get(&rd(&d, mt + m * 24 + 20)) else { continue };
            let p = Vec3::new(rf(&d, o), rf(&d, o + 4), rf(&d, o + 8));
            let c: Vec<Vec3> = (0..3).map(|j| Vec3::new(rf(&d, o + 12 + 12 * j), rf(&d, o + 16 + 12 * j), rf(&d, o + 20 + 12 * j))).collect();
            let iy = c[2].x.atan2(c[2].z);
            if on98() && ans.iter().any(|(t, _, _)| t.eq_ignore_ascii_case("StoolSitter")) { let e = counts.entry("#probe98c".into()).or_default(); e.0 += 1; if e.0 <= 6 { log::info!("flee98c: stool inst {ch} #{k} model {m} p {:.2} {:.2} {:.2} c0 {:.2} {:.2} {:.2} c1 {:.2} {:.2} {:.2} c2 {:.2} {:.2} {:.2} det {:.2} nodes {:?}", p.x, p.y, p.z, c[0].x, c[0].y, c[0].z, c[1].x, c[1].y, c[1].z, c[2].x, c[2].y, c[2].z, c[0].dot(c[1].cross(c[2])), ans.iter().map(|(t, l, q)| format!("{t} {:.2} {:.2} {:.2} q{:.0}", l.x, l.y, l.z, q.to_degrees())).collect::<Vec<_>>()); } } // flee98c probe
            for (typ, l, qy) in ans {
                let Some(r) = raw.get(&typ.to_ascii_lowercase()) else { continue };
                let g = p + c[0] * l.x + c[1] * l.y + c[2] * l.z;
                let hh = h32(&format!("{ch}:{typ}:{:.2}:{:.2}", g.x, g.z));
                let e = counts.entry(typ.clone()).or_default();
                e.0 += 1;
                // retail Required_NPC nodes always get their npc; the others: GUESSED share
                if !r.required && (hh % 1000) as f32 / 1000.0 >= fill { continue; }
                e.1 += 1;
                let (character, female) = if !r.models.is_empty() {
                    (r.models[(hh as usize / 7) % r.models.len()].clone(), r.female.unwrap_or(false))
                } else {
                    let fem = r.female.unwrap_or((hh / 13) % 5 == 0); // GUESSED: 1 in 5 patrons female when the node has no sex
                    let l = if fem { PATRON_F } else { PATRON_M };
                    (l[(hh as usize / 31) % l.len()].to_string(), fem)
                };
                specs.push(Spec { typ: typ.to_ascii_lowercase(), pos: g, yaw: iy + qy, character, female, obj: h32(&format!("{ch}#{k}")), ipos: p });
            }
        }
        log::info!("club96: {ch}: action nodes {:?} (type: (retail nodes, populated))", counts);
    }
    let used: HashSet<String> = specs.iter().map(|s| s.typ.clone()).collect();
    let Some(rig) = crate::sr2_peds::load_rig2() else { log::warn!("club96: no SR2 rig"); return };
    let anims = sr_formats::sr2_vpp::find_sr2_install().and_then(|d| sr_formats::sr2_vpp::Sr2Vpp::open(d.join("anims.vpp_pc")).ok());
    let mut sets: Vec<(bool, sr_formats::sr2_tables::XElem)> = Vec::new();
    for (f, n) in [(false, "PML1"), (false, "PML_Life"), (false, "GML1"), (false, "GML_Life"), (true, "PFL1"), (true, "PFL_Life"), (true, "GFL1"), (true, "GFL_Life"), (true, "PML_Life")] {
        if let Some(b) = inst.read(&format!("{n}.xtbl")) && let Ok(x) = sr_formats::sr2_tables::parse_xml(&b) { sets.push((f, x)); }
    }
    let mut types = HashMap::new();
    for u in &used {
        let Some(r) = raw.get(u) else { continue };
        let mut t = Type96 { delay: r.delay, synced: r.synced, flee: r.flee, ..Default::default() };
        // club97: retail CowerAnims 'X Cower Y' (state loop) entered through action 'X Sit to Cower Y' (PML_Life, name pattern GUESSED)
        for c in &r.cower {
            let lp = state_clips(&sets, anims.as_ref(), &rig, c);
            let into = state_clips(&sets, anims.as_ref(), &rig, &c.replacen("Cower", "Sit to Cower", 1));
            log::info!("club97: type {u} cower '{c}' loop {:?} into {:?}", lp.0.as_ref().or(lp.1.as_ref()).map(|c| c.name.clone()), into.0.as_ref().or(into.1.as_ref()).map(|c| c.name.clone()));
            if lp.0.is_some() || lp.1.is_some() { t.cower.push((into, lp)); }
        }
        for (s, acts) in &r.states {
            let sc = state_clips(&sets, anims.as_ref(), &rig, s);
            let ac: Vec<Clips2> = acts.iter().map(|a| state_clips(&sets, anims.as_ref(), &rig, a)).filter(|c| c.0.is_some() || c.1.is_some()).collect();
            log::info!("club96: type {u} state '{s}' male {:?} female {:?}, actions {:?}", sc.0.as_ref().map(|c| c.name.clone()), sc.1.as_ref().map(|c| c.name.clone()), ac.iter().map(|c| c.0.as_ref().or(c.1.as_ref()).map(|c| c.name.clone())).collect::<Vec<_>>());
            if sc.0.is_some() || sc.1.is_some() { t.states.push((sc, ac)); }
        }
        if let Some(s) = &r.startle { t.startle = state_clips(&sets, anims.as_ref(), &rig, s); log::info!("club97: type {u} startle '{s}' -> {:?}", t.startle.0.as_ref().or(t.startle.1.as_ref()).map(|c| c.name.clone())); }
        // stool97: probe: root-ish bones of each state loop clip at t 0 (rig space)
        for (sc, _) in &t.states { if let Some(c) = sc.0.as_ref().or(sc.1.as_ref()) { let g = sr_anim::sr2_pose::global_from_local(&rig, &c.sample_local_trs(&rig, 0.0)); log::info!("stool97: {u} clip {} dur {:.2} bones0-3 {:?} names {:?}", c.name, c.duration(), g.iter().take(4).map(|m| m.w_axis.truncate()).collect::<Vec<_>>(), rig.bones.iter().take(4).map(|b| b.name.clone()).collect::<Vec<_>>()); } }
        // flee98b probe: knee direction (mid calves - pelvis, rig xz yaw deg, 0 = +Z) through every clip of the type (loops, actions, startle)
        {
            let ib = |k: &str| rig.bones.iter().position(|b| b.name.to_ascii_lowercase().contains(k));
            if let (Some(pv), Some(lc), Some(rc)) = (ib("pelvis"), rig.bones.iter().position(|b| b.name.eq_ignore_ascii_case("L-Calf")).or(ib("l-calf")), rig.bones.iter().position(|b| b.name.eq_ignore_ascii_case("R-Calf")).or(ib("r-calf"))) {
                let mut all: Vec<(&str, &Arc<Sr2Clip>)> = Vec::new();
                for (sc, ac) in &t.states { if let Some(c) = sc.0.as_ref() { all.push(("state", c)); } for a in ac { if let Some(c) = a.0.as_ref() { all.push(("action", c)); } } }
                if let Some(c) = t.startle.0.as_ref() { all.push(("startle", c)); }
                for (k, c) in all { let v: Vec<String> = (0..6).map(|i| { let tt = c.duration() * i as f32 / 5.0 * 0.999; let g = sr_anim::sr2_pose::global_from_local(&rig, &c.sample_local_trs(&rig, tt)); let d = (g[lc].w_axis + g[rc].w_axis) * 0.5 - g[pv].w_axis; format!("{tt:.1}s {:.0}", d.x.atan2(d.z).to_degrees()) }).collect(); log::info!("flee98b: knees {u} {k} {} {:?}", c.name, v); }
            }
        }
        // club97: lap-dance alignment probe: root-ish bone positions of the loop clip at t 0 (rig space)
        if r.synced && let Some((sc, _)) = t.states.first() && let Some(c) = sc.0.as_ref().or(sc.1.as_ref()) {
            let g = sr_anim::sr2_pose::global_from_local(&rig, &c.sample_local_trs(&rig, 0.0));
            log::info!("club97: synced {u} clip {} dur {:.2} bones0-3 {:?}", c.name, c.duration(), g.iter().take(4).map(|m| m.w_axis.truncate()).collect::<Vec<_>>());
        }
        types.insert(u.clone(), t);
    }
    log::info!("club96: {} actors planned, {} types, loaded in {:.0} ms", specs.len(), types.len(), t0.elapsed().as_secs_f32() * 1000.0);
    if tx.send(Msg::Rig(Box::new(rig.clone()))).is_err() { return; }
    if tx.send(Msg::Specs(specs, types)).is_err() { return; }
    if on98() && tx.send(Msg::Flee98(Box::new(load98(anims.as_ref(), &rig)))).is_err() { return; } // flee98
    while let Ok(character) = rx.recv() {
        let t1 = std::time::Instant::now();
        let vars = sr_formats::sr2_tables::load_variants(&inst, &character).unwrap_or_default();
        let variant = vars.get((h32(&character) as usize) % vars.len().max(1)).map(|v| v.name.clone()).unwrap_or_default();
        let b = crate::sr2_peds::load_named_body(&rig, &character, &variant, h32(&character) as u64);
        log::info!("club96: body {character} variant '{variant}' of {}: {} in {:.0} ms", vars.len(), b.as_ref().map_or("MISSING".to_string(), |b| b.name.clone()), t1.elapsed().as_secs_f32() * 1000.0);
        if tx.send(Msg::Body(character, b.map(Box::new))).is_err() { return; }
    }
}

/// stool97 (session 97): STILWATER_STOOL97=0 = club96/97 placement (node frame = instance yaw + node yaw for every type).
pub(crate) fn on_st97() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_STOOL97").map_or(true, |v| v.trim() != "0"))
}

/// stool97: horizontal shift (retail xz) of an actor so its loop clip seats it on the object that carries its node.
/// RETAIL (VERIFIED bytes, test stool97_mesh 12361/12362 + probe log 12360): StoolBarA01 (29 instances, all drawn) mesh is centred on
/// its instance origin (local aabb +-0.21 x -0.42..0.38 x +-0.21, seat top 0.81 m above the floor); its StoolSitter node is at local
/// (-0.17, -0.42, 0.45) = floor, 0.45 m on the stool's +Z side; pml1_stool_st/br/cig put Root/Pelvis at rig (-0.163, 0.869, 0.307) at
/// t 0. With node + clip the pelvis lands 0.83 m from the stool centre on its +Z side = the user's 'invisible chair' (LOOKED 12344
/// c_03, 12363 b_03/d_03: sitters face the bar counter / stage correctly but sit in the air in front of their stools).
/// 12363 (tried node frame +180 deg): on the stool but facing away from the stage/counter (LOOKED a_03/c_03) -> facing must stay.
/// CouchBarA01 lap-dance receivers (clip root ~2.2 m back) sit on their couch with the plain placement (LOOKED 12344 a_08), chair and
/// pole roots are at their node -> unchanged.
/// Rule (GUESSED as the retail mechanism; fits the data above): keep the node frame; if the clip's t-0 pelvis is >= 0.25 m closer to
/// the object origin with the clip's root xz offset applied the other way round (node - R*root), use that (stools: 0.83 -> 0.14 m).
fn seat_shift97(rig: &sr_anim::Rig, clip: &Sr2Clip, s: &Spec) -> glam::Vec2 {
    let g = sr_anim::sr2_pose::global_from_local(rig, &clip.sample_local_trs(rig, 0.0));
    let Some(r) = g.first().map(|m| m.w_axis.truncate()) else { return glam::Vec2::ZERO };
    let (sn, cs) = s.yaw.sin_cos();
    let rr = glam::Vec2::new(r.x * cs + r.z * sn, -r.x * sn + r.z * cs); // retail: R(yaw) * root xz
    let (n, o) = (glam::Vec2::new(s.pos.x, s.pos.z), glam::Vec2::new(s.ipos.x, s.ipos.z));
    let (d0, d1) = ((n + rr - o).length(), (n - rr - o).length());
    let fit = d1 + 0.25 < d0;
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 60 { log::info!("stool97: {} {:08x} clip {} pelvis-to-object {:.2} m (node + root) vs {:.2} m (node - root) -> {}", s.typ, s.obj, clip.name, d0, d1, if fit { "shift" } else { "plain" }); }
    if fit { -2.0 * rr } else { glam::Vec2::ZERO }
}

/// flee98 (session 98): club node actors flee. STILWATER_FLEE98=0 = club97 behaviour (startle on the node, never leave).
/// RETAIL (VERIFIED text, action_node_npcs.xtbl TableDescription): Never_Exit 'Npcs should never choose to leave this node. They can be
/// caused to flee it however' (StoolSitter, Stripper); Can_Not_Exit 'The only way the ped can leave this node is ragdoll, death, or
/// despawn' (LapDancer / LapDanceRecive / NormalSit -> stay, club97 startle/cower); Spawn_Only 'No one can walk up and use this node'
/// (StoolSitter, Stripper) -> a fled ped does NOT walk back to its node; the node is only refilled by a new spawn.
/// Retail bystander panic clips (anims.vpp_pc, same set as civ69): PML1_BS_CW_Run_A-F (cower run), PML1_BS_Run_To_CW_A-D,
/// PML1_BS_CW_A-D (cower loop), PML1_BS_CW_To_SD_A-D (stand up); walk gml1_bs_walk / gfl1_bs_walk_a. No stool / pole get-up clip
/// exists in anims.vpp_pc (StoolSitter has no Exit_anim) -> the rise is a GUESSED 0.45 s blend from the seated pose to the run.
/// Sequence: startle (club97, retail Startle_anim) -> rise -> cower-run away from the danger (walls probed) 3-6 s -> run-to-cower ->
/// cower while scared -> calm 4 s -> despawn if out of view, else stand up + walk away until out of view (max 25 s) -> despawn;
/// node refilled 20 s after the danger ended, out of view, player > 6 m. GUESSED: trigger (gunshot within 20 m or a brawl attacker
/// within 10 m), all timings / speeds, run direction rule, refill rule, the cower set for female bodies (no PFL cower clips).
pub(crate) fn on98() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on97() && std::env::var("STILWATER_FLEE98").map_or(true, |v| v.trim() != "0"))
}
const FLEE_MELEE_R: f32 = 10.0; // GUESSED
const RISE98: f32 = 0.45; // GUESSED
const CALM98: f32 = 4.0; // GUESSED
const REFILL98: f32 = 20.0; // GUESSED
const LEAVE98: f32 = 25.0; // GUESSED
const CLIMB98: f32 = 0.3; // flee98b GUESSED: a fleeing ped never ends up higher than its start floor + this (12441: sitters climbed a stage / the bar rail in 0.45 m steps)
const SEP98: f32 = 0.7; // flee98b GUESSED: fleeing peds keep this xz distance (12441: 3 sitters cowered on one spot)

#[derive(Default)]
struct FleeClips { run: Vec<Arc<Sr2Clip>>, to_cw: Vec<Arc<Sr2Clip>>, cw: Vec<Arc<Sr2Clip>>, cw_to_sd: Vec<Arc<Sr2Clip>>, walk_m: Option<Arc<Sr2Clip>>, walk_f: Option<Arc<Sr2Clip>> }

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ph98 { Wait, Rise, Run, ToCw, Cower, Stand, Leave }

struct Flee98 { ph: Ph98, t: f32, pos: Vec3, yaw: f32, var: usize, run_t: f32, from: Vec3, calm: f32, stuck: f32, hit: bool, despawn: bool, y0: f32 /* flee98b: floor at the start (no climbing above y0 + CLIMB98) */, seat0: Vec<(Quat, Vec3)> /* flee98b: seat pose frozen at the rise start (the turned startle pose) */ }

fn load98(anims: Option<&sr_formats::sr2_vpp::Sr2Vpp>, rig: &sr_anim::Rig) -> FleeClips {
    let get = |n: &str| -> Option<Arc<Sr2Clip>> {
        let v = anims?;
        let e = v.find(&format!("{n}.anim_pc"))?;
        let d = v.read(e).ok()?;
        Sr2Clip::parse(n, &d, rig).ok().filter(|c| c.anim.ticks > 0).map(Arc::new)
    };
    let many = |p: &str, k: &[&str]| -> Vec<Arc<Sr2Clip>> { k.iter().filter_map(|x| get(&format!("{p}{x}"))).collect() };
    let f = FleeClips { run: many("pml1_bs_cw_run_", &["a", "b", "c", "d", "e", "f"]), to_cw: many("pml1_bs_run_to_cw_", &["a", "b", "c", "d"]), cw: many("pml1_bs_cw_", &["a", "b", "c", "d"]), cw_to_sd: many("pml1_bs_cw_to_sd_", &["a", "b", "c", "d"]), walk_m: get("gml1_bs_walk"), walk_f: get("gfl1_bs_walk_a") };
    for c in f.run.iter().chain(&f.to_cw).chain(&f.cw).chain(&f.cw_to_sd).chain(f.walk_m.iter()).chain(f.walk_f.iter()) { log::info!("flee98: clip {} dur {:.2} root_speed {:.2}", c.name, c.duration(), c.root_speed); }
    if on99() { let bi = |k: &str| rig.bones.iter().position(|b| b.name.to_ascii_lowercase().contains(k)).unwrap_or(0); let (pv, hd) = (bi("pelvis"), bi("head"));
        for c in f.to_cw.iter().chain(&f.cw).chain(&f.cw_to_sd) { let v: Vec<String> = (0..5).map(|i| { let t = c.duration() * i as f32 / 4.0 * 0.999; let g = sr_anim::sr2_pose::global_from_local(rig, &c.sample_local_trs(rig, t)); let lo = g.iter().map(|m| m.w_axis.y).fold(f32::MAX, f32::min); format!("{t:.1}s root {:.2} {:.2} pelvis y {:.2} head y {:.2} low {:.2}", g[0].w_axis.x, g[0].w_axis.z, g[pv].w_axis.y, g[hd].w_axis.y, lo) }).collect(); log::info!("body99: clip {} {:?}", c.name, v); } } // body99 probe
    f
}

fn qa_shot98() -> Option<(f32, Vec3)> {
    static Q: std::sync::OnceLock<Option<(f32, Vec3)>> = std::sync::OnceLock::new();
    *Q.get_or_init(|| { let v: Vec<f32> = std::env::var("STILWATER_FLEE98_QA_SHOT").ok()?.split(';').filter_map(|x| x.trim().parse().ok()).collect(); (v.len() == 4).then(|| (v[0], Vec3::new(v[1], v[2], v[3]))) })
}

/// flee98: is engine point `p` on screen (60 deg cone around the camera forward, no static geometry in between)?
fn seen98(phys: Option<&sr_physics::PhysicsWorld>, cam: (Vec3, Vec3), p: Vec3) -> bool {
    let d = p - cam.0;
    let l = d.length();
    if l < 0.5 { return true; }
    if l > 70.0 || d.dot(cam.1) / l < 0.5 { return false; }
    phys.and_then(|ph| ph.raycast_static(cam.0, d / l, l - 0.3)).is_none()
}

/// flee98: can a ped at engine feet `pos` go 0.9 m along `dir` (no wall at knee / chest height, floor below, step <= 0.45 m, drop <= 1.6 m)?
fn free98(phys: Option<&sr_physics::PhysicsWorld>, pos: Vec3, dir: Vec3) -> bool {
    let Some(ph) = phys else { return true };
    for h in [0.4f32, 1.0] { if ph.raycast_static(pos + Vec3::Y * h, dir, 0.9).is_some_and(|r| r.distance > 0.02) { return false; } }
    ph.raycast_static(pos + dir * 0.7 + Vec3::Y * 0.45, Vec3::NEG_Y, 2.05).is_some()
}

/// flee98c: separation nudge check: no wall within `len` + 0.25 m at knee / chest height, floor y under the new spot (not above `max_y`; short range, unlike free98's 0.9 m).
fn nudge_ok98c(phys: Option<&sr_physics::PhysicsWorld>, pos: Vec3, dir: Vec3, len: f32, max_y: f32) -> Option<f32> {
    let Some(ph) = phys else { return Some(pos.y) };
    for h in [0.4f32, 0.75 /* body99: stool seats / counter edge */, 1.0] { if (h != 0.75 || on99()) && ph.raycast_static(pos + Vec3::Y * h, dir, len + 0.25).is_some_and(|r| r.distance > 0.02) { return None; } }
    ph.raycast_static(pos + dir * len + Vec3::Y * 0.45, Vec3::NEG_Y, 2.05).map(|h| h.point.y).filter(|y| *y <= max_y && *y > pos.y - 0.5)
}
/// flee98c: STILWATER_FLEE98C=0 = flee98b separation (push only when 0.9 m free straight ahead).
fn sep_on98c() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var("STILWATER_FLEE98C").map_or(true, |v| v.trim() != "0")) }
/// body99 (s99): STILWATER_BODY99=0 = flee98c. Runners see stools / counter edges at hip height (12454 c_04: a runner's leg went through its own stool,
/// a runner's hip slid inside the bar front: free98 only cast centre rays at 0.4 / 1.0 m, which pass between stool legs and over the 0.8 m seat),
/// keep a body radius from static geometry, and the 0.45 s rise moves the root off the seat before the legs come down (GUESSED timings).
pub(crate) fn on99() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| on98() && std::env::var("STILWATER_BODY99").map_or(true, |v| v.trim() != "0")) }
const BODY_R99: f32 = 0.28; // body99 GUESSED hip radius kept from walls / counters / stools
/// body99: free98 + a hip-height (0.75 m) centre ray and two shoulder-width side rays (+-0.2 m) at 0.4 / 0.75 m.
fn free99(phys: Option<&sr_physics::PhysicsWorld>, pos: Vec3, dir: Vec3) -> bool {
    let Some(ph) = phys else { return true };
    let side = Vec3::new(dir.z, 0.0, -dir.x).normalize_or_zero() * 0.2;
    for (h, o) in [(0.4f32, 0.0f32), (0.75, 0.0), (1.0, 0.0), (0.4, 1.0), (0.4, -1.0), (0.75, 1.0), (0.75, -1.0)] {
        if ph.raycast_static(pos + Vec3::Y * h + side * o, dir, 0.9).is_some_and(|r| r.distance > 0.02) { return false; }
    }
    ph.raycast_static(pos + dir * 0.7 + Vec3::Y * 0.45, Vec3::NEG_Y, 2.05).is_some()
}
/// body99: push `pos` out of static geometry closer than BODY_R99 at 0.45 / 0.75 / 1.0 m (8 directions); floor must stay below max_y.
fn depen99(phys: Option<&sr_physics::PhysicsWorld>, pos: &mut Vec3, max_y: f32) {
    let Some(ph) = phys else { return };
    let mut push = Vec3::ZERO;
    for k in 0..8 { let d = Quat::from_rotation_y(k as f32 * 0.7854) * Vec3::Z; let mut best = BODY_R99; for h in [0.45f32, 0.75, 1.0] { if let Some(r) = ph.raycast_static(*pos + Vec3::Y * h, d, BODY_R99) && r.distance > 0.02 { best = best.min(r.distance); } } if best < BODY_R99 { push -= d * (BODY_R99 - best); } }
    if push.length() < 1e-4 { return; }
    let np = *pos + push.clamp_length_max(0.1);
    if let Some(h) = ph.raycast_static(np + Vec3::Y * 0.45, Vec3::NEG_Y, 2.05) && h.point.y <= max_y && h.point.y > pos.y - 0.5 { *pos = Vec3::new(np.x, h.point.y, np.z); }
}

/// flee98: move `pos` along the first free direction near `want` (xz unit), 30 deg steps; turns `yaw` toward it. false = boxed in.
fn walk98(phys: Option<&sr_physics::PhysicsWorld>, pos: &mut Vec3, yaw: &mut f32, want: Vec3, speed: f32, dt: f32, max_y: f32 /* flee98b */) -> bool {
    for k in [0i32, 1, -1, 2, -2, 3, -3, 4, -4, 5, -5, 6] {
        let d = Quat::from_rotation_y(k as f32 * 0.5236) * want;
        if !(if on99() { free99(phys, *pos, d) } else { free98(phys, *pos, d) }) { continue; } // body99
        if let Some(ph) = phys && let Some(h) = ph.raycast_static(*pos + d * 0.7 + Vec3::Y * 0.45, Vec3::NEG_Y, 2.05) && h.point.y > max_y { continue; } // flee98b: no climbing
        let mut np = *pos + d * speed * dt;
        if let Some(ph) = phys && let Some(h) = ph.raycast_static(np + Vec3::Y * 0.45, Vec3::NEG_Y, 2.05) { if sep_on98c() && h.point.y > max_y { continue; } np.y = h.point.y; } // flee98c: never step up onto a stool top (12453: 127_ph sitter ran in place on its own stool, 0.8 m up)
        *pos = np;
        if on99() { depen99(phys, pos, max_y); } // body99: hip radius off the bar front / stools
        let a = d.x.atan2(d.z);
        let dy = (a - *yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        *yaw += dy * (dt * 8.0).min(1.0); // GUESSED turn rate
        return true;
    }
    false
}

/// flee98: bone 0 (root) of a local pose drawn with model `from` re-expressed for model `to` (same world pose).
fn reframe98(local: &mut [(Quat, Vec3)], from: Mat4, to: Mat4, mirror: bool) {
    let Some(b0) = local.first_mut() else { return };
    let s = if mirror { Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)) } else { Mat4::IDENTITY };
    let (_, r, t) = (s * to.inverse() * from * s * Mat4::from_rotation_translation(b0.0, b0.1)).to_scale_rotation_translation();
    *b0 = (r.normalize(), t);
}

fn pv98(v: &[Arc<Sr2Clip>], k: usize) -> Option<&Arc<Sr2Clip>> { if v.is_empty() { None } else { v.get(k % v.len()) } }
fn at98(c: &Sr2Clip, rig: &sr_anim::Rig, t: f32, looping: bool) -> Vec<(Quat, Vec3)> { let d = c.duration().max(1e-3); c.sample_local_trs(rig, if looping { t.rem_euclid(d) } else { t.clamp(0.0, d * 0.999) }) }

/// flee98: one frame of a fleeing actor: phase logic + movement, returns the pose (None = keep the node pose) and sets `tf`.
#[allow(clippy::too_many_arguments)]
fn flee_step98(f: &mut Flee98, seat: &[(Quat, Vec3)], home: Mat4, tf: &mut Mat4, startle_left: Option<f32> /* flee98b: s left of the startle clip */, scared: f32, fc: &FleeClips, rig: &sr_anim::Rig, phys: Option<&sr_physics::PhysicsWorld>, cam: (Vec3, Vec3), mirror: bool, fem: bool, dt: f32, typ: &str, obj: u32) -> Option<Vec<(Quat, Vec3)>> {
    f.t += dt;
    let go = |f: &mut Flee98, ph: Ph98| { log::info!("flee98: {typ} {obj:08x} {:?} -> {ph:?} after {:.2} s at engine {:.2} {:.2} {:.2} yaw {:.0} from {:.1} {:.1}", f.ph, f.t, f.pos.x, f.pos.y, f.pos.z, f.yaw.to_degrees(), f.from.x, f.from.z); f.ph = ph; f.t = 0.0; f.stuck = 0.0; };
    let away = |f: &Flee98, p: Vec3| { let a = Vec3::new(f.pos.x - p.x, 0.0, f.pos.z - p.z); if a.length() > 0.05 { a.normalize() } else { Vec3::new(f.yaw.sin(), 0.0, f.yaw.cos()) } };
    let run = pv98(&fc.run, f.var)?;
    let walk = if fem { fc.walk_f.as_ref().or(fc.walk_m.as_ref()) } else { fc.walk_m.as_ref().or(fc.walk_f.as_ref()) };
    if f.hit && matches!(f.ph, Ph98::Stand | Ph98::Leave) { go(f, Ph98::Run); f.run_t = 2.5; } // danger again: run again (GUESSED)
    f.hit = false;
    match f.ph {
        Ph98::Wait => {
            if (f.t > 0.0 && startle_left.is_none_or(|r| r < 0.3)) || f.t > 3.0 {
                f.seat0 = seat.to_vec();
                let a = away(f, f.from);
                f.yaw = a.x.atan2(a.z);
                // flee98b: get off the seat on a free side (node fwd / back / left / right, no counter or neighbour within 0.9 m), the one closest to 'away'
                // (12445 a_05: sitters stepped straight through their own stool). GUESSED: 0.5 m step, done during the rise blend.
                let fw = { let v = home.transform_vector3(Vec3::Z); Vec3::new(v.x, 0.0, v.z).normalize_or_zero() };
                let sc99 = |d: &Vec3| d.dot(a) - if on99() && typ == "stoolsitter" && d.dot(fw) > 0.9 { 1.5 } else { 0.0 }; // body99: a sitter faces -fw; stepping off backwards (+fw) drags its shins through the seat -> sides / front first
                let best = [fw, -fw, Vec3::new(fw.z, 0.0, -fw.x), Vec3::new(-fw.z, 0.0, fw.x)].into_iter().filter(|d| d.length() > 0.5 && free98(phys, f.pos, *d)).max_by(|x, y| sc99(x).total_cmp(&sc99(y)));
                // flee98c: no side with 0.9 m free (12453: sitter turned to the counter is boxed in by counter + own stool) -> a 0.5 m step to any side that is free for 0.75 m
                let best = if best.is_none() && sep_on98c() { [fw, -fw, Vec3::new(fw.z, 0.0, -fw.x), Vec3::new(-fw.z, 0.0, fw.x)].into_iter().filter(|d| d.length() > 0.5 && nudge_ok98c(phys, f.pos, *d, 0.5, f.y0 + CLIMB98).is_some()).max_by(|x, y| sc99(x).total_cmp(&sc99(y))) } else { best };
                if typ == "stoolsitter" && let Some(d) = best { let mut np = f.pos + d * 0.5; if let Some(ph) = phys && let Some(h) = ph.raycast_static(np + Vec3::Y * 0.45, Vec3::NEG_Y, 2.05) { np.y = h.point.y; } log::info!("flee98b: {typ} {obj:08x} gets off its seat towards {:.2} {:.2} (away {:.2} {:.2})", d.x, d.z, a.x, a.z); f.pos = np; }
                go(f, Ph98::Rise);
            } else { return None; }
        }
        Ph98::Rise => if f.t >= RISE98 { go(f, Ph98::Run); },
        Ph98::Run => {
            let sp = if run.root_speed > 0.5 { run.root_speed.clamp(2.5, 5.5) } else { 4.0 }; // GUESSED fallback
            let w = away(f, f.from);
            if walk98(phys, &mut f.pos, &mut f.yaw, w, sp, dt, f.y0 + CLIMB98) { f.stuck = 0.0; } else { f.stuck += dt; }
            if f.t > f.run_t || f.stuck > 0.4 { go(f, Ph98::ToCw); }
        }
        Ph98::ToCw => if pv98(&fc.to_cw, f.var).is_none_or(|c| f.t >= c.duration()) { go(f, Ph98::Cower); },
        Ph98::Cower => {
            if scared > 0.0 { f.calm = 0.0; } else { f.calm += dt; }
            if f.calm > CALM98 {
                if !seen98(phys, cam, f.pos + Vec3::Y) { f.despawn = true; log::info!("flee98: {typ} {obj:08x} calm, out of view -> despawn"); return None; }
                go(f, Ph98::Stand);
            }
        }
        Ph98::Stand => if pv98(&fc.cw_to_sd, f.var).is_none_or(|c| f.t >= c.duration()) { go(f, Ph98::Leave); },
        Ph98::Leave => {
            let w = away(f, cam.0);
            let sp = walk.map_or(1.4, |c| c.root_speed.clamp(0.8, 2.0));
            if !walk98(phys, &mut f.pos, &mut f.yaw, w, sp, dt, f.y0 + CLIMB98) { f.stuck += dt; }
            if !seen98(phys, cam, f.pos + Vec3::Y) || f.t > LEAVE98 { f.despawn = true; log::info!("flee98: {typ} {obj:08x} walked away {:.1} s -> despawn ({})", f.t, if f.t > LEAVE98 { "time" } else { "out of view" }); return None; }
        }
    }
    let ftf = Mat4::from_rotation_translation(Quat::from_rotation_y(f.yaw), f.pos);
    *tf = ftf;
    let pose = match f.ph {
        Ph98::Wait => return None,
        Ph98::Rise => { let mut st = if f.seat0.is_empty() { seat.to_vec() } else { f.seat0.clone() }; reframe98(&mut st, home, ftf, mirror); let rn = at98(run, rig, f.t, true);
            if on99() { // body99: root (pelvis carrier) slides off the seat in the first 0.25 s, the limbs follow 0.1-0.45 s (12454 zc_04: legs cut through the seat in a linear blend). GUESSED.
                let ss = |x: f32| { let x = x.clamp(0.0, 1.0); x * x * (3.0 - 2.0 * x) };
                let mut p = sr_anim::sr2_pose::blend_local(&st, &rn, ss((f.t - 0.1) / (RISE98 - 0.1)));
                let wr = ss(f.t / 0.25);
                if let (Some(p0), Some(a0), Some(b0)) = (p.first_mut(), st.first(), rn.first()) { *p0 = (a0.0.slerp(b0.0, wr).normalize(), a0.1.lerp(b0.1, wr)); }
                p
            } else { sr_anim::sr2_pose::blend_local(&st, &rn, (f.t / RISE98).clamp(0.0, 1.0)) } }
        Ph98::Run => at98(run, rig, f.t + RISE98, true),
        Ph98::ToCw => match pv98(&fc.to_cw, f.var) { Some(c) => sr_anim::sr2_pose::blend_local(&at98(run, rig, f.t, true), &at98(c, rig, f.t, false), (f.t / 0.2).min(1.0)), None => at98(run, rig, f.t, true) },
        Ph98::Cower => match pv98(&fc.cw, f.var) { Some(c) => at98(c, rig, f.t, true), None => at98(run, rig, 0.0, false) },
        Ph98::Stand => match pv98(&fc.cw_to_sd, f.var) { Some(c) => at98(c, rig, f.t, false), None => at98(run, rig, 0.0, false) },
        Ph98::Leave => match walk { Some(c) => { let p = at98(c, rig, f.t, true); match pv98(&fc.cw_to_sd, f.var) { Some(s) => sr_anim::sr2_pose::blend_local(&at98(s, rig, 99.0, false), &p, (f.t / 0.3).min(1.0)), None => p } } None => at98(run, rig, f.t, true) },
    };
    if on99() && (f.t == 0.0 || (matches!(f.ph, Ph98::Cower | Ph98::Stand | Ph98::ToCw) && (f.t % 1.0) < dt)) { // body99 probe: where is the drawn body vs f.pos / the floor under it
        let g = sr_anim::sr2_pose::global_from_local(rig, &pose);
        let w = |i: usize| { let r = g.get(i).map_or(Vec3::ZERO, |m| m.w_axis.truncate()); ftf.transform_point3(if mirror { Vec3::new(-r.x, r.y, r.z) } else { r }) };
        let bi = |k: &str| rig.bones.iter().position(|b| b.name.to_ascii_lowercase().contains(k)).unwrap_or(0);
        let (pv, hd) = (w(bi("pelvis")), w(bi("head")));
        let lo = (0..g.len()).map(|i| w(i).y).fold(f32::MAX, f32::min);
        let under = phys.and_then(|ph| ph.raycast_static(Vec3::new(pv.x, f.pos.y + 1.6, pv.z), Vec3::NEG_Y, 3.0)).map_or(f32::NAN, |h| h.point.y);
        log::info!("body99: {typ} {obj:08x} {:?} {:.2}s var {} pelvis {:.2} {:.2} {:.2} (xz off {:.2}) head y {:.2} lowest bone y {:.2} pos y {:.2} floor under pelvis {:.2}", f.ph, f.t, f.var, pv.x, pv.y, pv.z, glam::Vec2::new(pv.x - f.pos.x, pv.z - f.pos.z).length(), hd.y, lo, f.pos.y, under);
    }
    Some(pose)
}

fn pick(c: &Clips2, fem: bool) -> Option<&Arc<Sr2Clip>> { if fem { c.1.as_ref().or(c.0.as_ref()) } else { c.0.as_ref().or(c.1.as_ref()) } }

impl Club96 {
    fn start(&mut self) {
        if self.rx.is_some() { return; }
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let (bt, br) = std::sync::mpsc::channel();
        self.tx = Some(tx);
        self.rx = Some(br);
        let _ = std::thread::Builder::new().name("club96".into()).spawn(move || loader(rx, bt));
    }

    /// Per SR2 frame (sr2_map update): spawn / despawn node actors around `feet` (engine), state loops + actions.
    /// `active` = no cutscene / creator.
    pub(crate) fn frame96(&mut self, renderer: &mut sr_render::Renderer, feet: Vec3, active: bool, dt: f32, phys: Option<&sr_physics::PhysicsWorld> /* flee98 */, cam: (Vec3, Vec3) /* flee98: camera pos, forward (engine) */) {
        if !on() { return; }
        self.start();
        if let Some(rx) = &self.rx {
            while let Ok(m) = rx.try_recv() {
                match m {
                    Msg::Rig(r) => self.rig = Some(r),
                    Msg::Specs(s, t) => { self.specs = s; self.types = t; }
                    Msg::Flee98(f) => { log::info!("flee98: clips run {} to_cw {} cw {} cw_to_sd {} walk m {} f {}", f.run.len(), f.to_cw.len(), f.cw.len(), f.cw_to_sd.len(), f.walk_m.is_some(), f.walk_f.is_some()); self.fc98 = Some(f); }
                    Msg::Body(c, b) => {
                        let g = b.and_then(|b| crate::sr2_peds::upload_body(renderer, *b));
                        log::info!("club96: body {c} ready {}", g.is_some());
                        self.bodies.insert(c, g);
                    }
                }
            }
        }
        let rp = Vec3::new(-feet.x, feet.y, feet.z); // engine -> retail
        if on98() && active { let t0 = self.t98; self.t98 += dt; if let Some((qt, p)) = qa_shot98() && t0 < qt && self.t98 >= qt { log::info!("flee98: QA gunshot at engine {:.2} {:.2} {:.2} (t {:.1})", p.x, p.y, p.z, self.t98); gunshot97(p); } } // flee98
        let dt = dt.clamp(0.0, 1.0 / 15.0);
        let specs = &self.specs;
        self.live.retain(|l| active && (specs[l.spec].pos - rp).length() < DESPAWN_R);
        if active {
            for (i, s) in self.specs.iter().enumerate() {
                if (s.pos - rp).length() > SPAWN_R || self.live.iter().any(|l| l.spec == i) { continue; }
                if let Some(g) = self.gone98.get(&i) { let e = Vec3::new(-s.pos.x, s.pos.y + 1.0, s.pos.z); if *g < REFILL98 || self.calm98 < REFILL98 || (e - feet).length() < 6.0 || seen98(phys, cam, e) { continue; } self.gone98.remove(&i); log::info!("flee98: node {} {:08x} refilled ({:.0} s calm, not in view)", s.typ, s.obj, self.calm98); } // flee98: Spawn_Only node refilled out of view
                if !self.asked.contains(&s.character) {
                    self.asked.insert(s.character.clone());
                    if let Some(t) = &self.tx { let _ = t.send(s.character.clone()); }
                    continue;
                }
                let Some(Some(b)) = self.bodies.get(&s.character) else { continue };
                let Some(ty) = self.types.get(&s.typ) else { continue };
                if ty.states.is_empty() { continue; }
                // club97: Synced_Animation pairs (LapDancer + LapDanceRecive on one couch): retail Required_NPC = nobody spawns unless all
                // of the group can -> wait until every partner body is loaded, and share one clock (same clip time)
                if on97() && ty.synced && self.specs.iter().any(|o| o.obj == s.obj && !matches!(self.bodies.get(&o.character), Some(Some(_)))) {
                    for o in self.specs.iter().filter(|o| o.obj == s.obj) { if !self.asked.contains(&o.character) { self.asked.insert(o.character.clone()); if let Some(t) = &self.tx { let _ = t.send(o.character.clone()); } } }
                    continue;
                }
                let h = if on97() && ty.synced { s.obj } else { h32(&format!("{}:{:.2}:{:.2}", s.typ, s.pos.x, s.pos.z)) };
                let e = Vec3::new(-s.pos.x, s.pos.y, s.pos.z);
                let state = (h as usize / 3) % ty.states.len();
                let sh = if on_st97() && let Some(rig) = self.rig.as_deref() && let Some(c) = pick(&ty.states[state].0, s.female) { seat_shift97(rig, c, s) } else { glam::Vec2::ZERO }; // stool97
                let e = e + Vec3::new(-sh.x, 0.0, sh.y); // stool97: retail -> engine (X mirrored)
                let mut transform = Mat4::from_rotation_translation(Quat::from_rotation_y(-s.yaw), e); // as npc65: engine yaw = -(instance yaw + node yaw)
                // flee98c GUESSED rule: a stool sitter faces -fw (knee probe 12444). In sr2_chunk127_ph the counter is on the +fw side (0.36-0.5 m from the stool,
                // probe 12443) and the patrons sat with their backs to it (12443 ze02); Tee'N'Ay / 170_sc have it on -fw.
                // When a counter stands within 1.6 m behind (+fw, at 0.5 and 0.75 m, 12452: 0.36-1.49 m; -fw >= 0.5 m further), turn the sitter 180 deg about the stool centre (pelvis stays on the seat).
                if sep_on98c() && s.typ == "stoolsitter" && let Some(ph) = phys {
                    let fw = Vec3::new(-s.yaw.sin(), 0.0, s.yaw.cos());
                    let c = Vec3::new(-s.ipos.x, s.pos.y, s.ipos.z);
                    let hd = |d: Vec3, y: f32| ph.raycast_static(c + d * 0.3 + Vec3::Y * y, d, 1.5).map_or(9.9, |r| r.distance + 0.3);
                    if hd(fw, 0.5) < 1.6 && hd(fw, 0.75) < 1.6 && hd(-fw, 0.75) > hd(fw, 0.75) + 0.5 {
                        let e2 = Vec3::new(2.0 * c.x - e.x, e.y, 2.0 * c.z - e.z);
                        transform = Mat4::from_rotation_translation(Quat::from_rotation_y(-s.yaw + std::f32::consts::PI), e2);
                        log::info!("flee98c: {} {:08x} counter behind the seat (+fw {:.2}/{:.2} m at 0.5/0.75 m, -fw {:.2}) -> turned 180 about the stool", s.typ, s.obj, hd(fw, 0.5), hd(fw, 0.75), hd(-fw, 0.75));
                    }
                }
                let pals = b.lods[0].iter().map(|p| vec![Mat4::IDENTITY; p.slots.len()]).collect();
                log::info!("club96: spawn {} ({}{}) at retail {:.2} {:.2} {:.2} yaw {:.0} state {state} obj {:08x} t0 {:.1}", s.typ, s.character, if s.female { " F" } else { "" }, s.pos.x, s.pos.y, s.pos.z, s.yaw.to_degrees(), s.obj, (h % 97) as f32 / 10.0);
                // flee98b probe: static hits from the carrier object (stool) centre, 0.3 m out, along the node forward / back, at 0.5 / 0.75 / 1.0 m above the node floor (1.5 m)
                if on98() && let Some(ph) = phys { let fw = Vec3::new(-s.yaw.sin(), 0.0, s.yaw.cos()); let c = Vec3::new(-s.ipos.x, s.pos.y, s.ipos.z); let hd = |d: Vec3, y: f32| ph.raycast_static(c + d * 0.3 + Vec3::Y * y, d, 1.5).map_or(9.9, |r| r.distance + 0.3); log::info!("flee98b: facing {} {:08x} node {:.2} {:.2} inst {:.2} {:.2} yaw {:.0} front {:.2} {:.2} {:.2} back {:.2} {:.2} {:.2}", s.typ, s.obj, e.x, e.z, c.x, c.z, s.yaw.to_degrees(), hd(fw, 0.5), hd(fw, 0.75), hd(fw, 1.0), hd(-fw, 0.5), hd(-fw, 0.75), hd(-fw, 1.0)); }
                self.live.push(Live { spec: i, pals, transform, state, t: (h % 97) as f32 / 10.0, act: None, next: ty.delay.0 + (h % 50) as f32 / 50.0 * (ty.delay.1 - ty.delay.0).max(0.0), startle: None, scared: 0.0, cower: None, body: None, bones97: Vec::new(), last97: 99.0, slide99: Vec3::ZERO, home98: transform, flee98: None });
            }
        }
        // club97: danger near the actors = a mission/street fighter with an Attack order (tss02 bar brawl) or a gunshot
        if on97() {
            let mut danger: Vec<(Vec3, bool)> = SHOTS97.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default().into_iter().map(|e| (Vec3::new(-e.x, e.y, e.z), true)).collect();
            if active && !self.live.is_empty() {
                for (n, p, friend) in crate::sr2_combat::targets70() {
                    if friend { continue; }
                    if matches!(crate::sr2_combat::state66(&n), Some((crate::sr2_combat::Order::Attack(_), _))) { danger.push((Vec3::new(-p.x, p.y, p.z), false)); }
                }
            }
            let mut n_new = 0;
            let mut n_flee = 0; // flee98
            if danger.is_empty() { self.calm98 += dt; } else { self.calm98 = 0.0; } // flee98
            for l in &mut self.live {
                let sp = &self.specs[l.spec];
                let here = l.flee98.as_ref().map_or(sp.pos, |f| Vec3::new(-f.pos.x, f.pos.y, f.pos.z)); // flee98: a fleeing actor is no longer at its node
                let hit = danger.iter().find(|(d, _)| (here - *d).length() < STARTLE_R);
                let was = l.scared;
                l.scared = (l.scared - dt).max(0.0);
                l.last97 += dt;
                if let Some((_, shot)) = hit {
                    // onset (or a new gunshot after the last startle ended): retail Startle_anim overrides the action
                    let hh = h32(&format!("{}:{:.2}", sp.typ, sp.pos.x));
                    // GUESSED: a fight goes on = repeated startles every 5-9 s (stands for the retail per-event startle: punches, shots)
                    let once98 = on98() && self.types.get(&sp.typ).is_some_and(|t| t.flee); // flee98b: retail Startle_anim turns a stool sitter ~130 deg (knees 178 -> 50 deg, probe 12444); a flee type startles once per scare (+ gunshots), no club97 repeat every 5-9 s (the 'aisle sitter faces away from the stage')
                    if l.flee98.is_none() && l.startle.is_none() && (was <= 0.0 || (*shot && l.last97 > 1.5) || (!once98 && l.last97 > 5.0 + (hh % 400) as f32 / 100.0)) { l.startle = Some(-((hh % 60) as f32) / 100.0); l.last97 = 0.0; l.act = None; n_new += 1; } // GUESSED reaction delay 0-0.6 s
                    l.scared = SCARED_S;
                    // flee98: retail Never_Exit types 'can be caused to flee' (GUESSED trigger: any gunshot, a brawl attacker within FLEE_MELEE_R)
                    let near = danger.iter().filter(|(d, s)| *s || (here - *d).length() < FLEE_MELEE_R).map(|(d, _)| *d).min_by(|a, b| (here - *a).length().total_cmp(&(here - *b).length()));
                    if let Some(f) = l.flee98.as_mut() { f.hit = true; if let Some(d) = near { f.from = Vec3::new(-d.x, d.y, d.z); } }
                    else if on98() && self.fc98.is_some() && self.types.get(&sp.typ).is_some_and(|t| t.flee) && let Some(d) = near {
                        let delay = if l.startle.is_some() { 0.0 } else { (hh % 60) as f32 / 100.0 }; // no startle clip (stripper): GUESSED 0-0.6 s reaction
                        l.flee98 = Some(Flee98 { ph: Ph98::Wait, t: -delay, pos: Vec3::new(l.transform.w_axis.x, sp.pos.y, l.transform.w_axis.z) /* flee98b: from the seated root, not the node */, yaw: 0.0, var: hh as usize / 11, run_t: 3.0 + (hh % 300) as f32 / 100.0, from: Vec3::new(-d.x, d.y, d.z), calm: 0.0, stuck: 0.0, hit: false, despawn: false, y0: sp.pos.y, seat0: Vec::new() });
                        l.cower = None;
                        n_flee += 1;
                        log::info!("flee98: {} {:08x} startled by {} {:.1} m away -> flees", sp.typ, sp.obj, if *shot { "gunshot" } else { "brawl" }, (here - d).length());
                    }
                    if l.flee98.is_none() && l.cower.is_none() && let Some(ty) = self.types.get(&sp.typ) && !ty.cower.is_empty() { l.cower = Some(((hh as usize / 7) % ty.cower.len(), -((hh % 40) as f32) / 100.0, 0.0)); n_new += 1; }
                }
            }
            if n_flee > 0 { log::info!("flee98: {n_flee} actors start fleeing ({} fleeing of {} live)", self.live.iter().filter(|l| l.flee98.is_some()).count(), self.live.len()); }
            self.danger_log97 -= dt;
            if n_new > 3 || ((n_new > 0 || !danger.is_empty()) && self.danger_log97 <= 0.0) {
                self.danger_log97 = 2.0;
                log::info!("club97: danger {} (shots {}) -> {n_new} newly startled/cowering, scared {} startle {} cower {} of {} live", danger.len(), danger.iter().filter(|d| d.1).count(), self.live.iter().filter(|l| l.scared > 0.0).count(), self.live.iter().filter(|l| l.startle.is_some()).count(), self.live.iter().filter(|l| l.cower.is_some()).count(), self.live.len());
            }
        }
        // flee98b: fleeing peds (past the rise) push each other apart in xz (12441: 3 sitters / 2 strippers cowered on one spot), never into a wall
        if on98() {
            let ps: Vec<(usize, Vec3)> = self.live.iter().enumerate().filter_map(|(i, l)| l.flee98.as_ref().filter(|f| !matches!(f.ph, Ph98::Wait | Ph98::Rise)).map(|f| (i, f.pos))).collect();
            let mut push: Vec<(usize, Vec3)> = Vec::new();
            for (a, pa) in &ps { for (b, pb) in &ps { if a == b || (pa.y - pb.y).abs() > 1.2 { continue; } let d = Vec3::new(pa.x - pb.x, 0.0, pa.z - pb.z); let l = d.length(); if l < SEP98 { let n = if l > 1e-3 { d / l } else { Vec3::new(((*a as f32) * 2.4).sin(), 0.0, ((*a as f32) * 2.4).cos()) }; push.push((*a, n * (SEP98 - l) * 0.5 * (dt * 10.0).min(1.0))); } } }
            for (i, v) in push { if let Some(f) = self.live[i].flee98.as_mut() { let l = v.length(); if l > 1e-5 { if sep_on98c() { // flee98c: slide along a wall / into a corner gap (12448: pairs cowered 0.36-0.41 m apart, pushes into a wall were dropped)
                for k in [0i32, 1, -1, 2, -2] { let d = Quat::from_rotation_y(k as f32 * 0.7854) * (v / l); let m = l * (1.0 - 0.25 * k.unsigned_abs() as f32); if let Some(y) = nudge_ok98c(phys, f.pos, d, m, f.y0 + CLIMB98) { f.pos += d * m; f.pos.y = y; break; } }
            } else if free98(phys, f.pos, v / l) { f.pos += v; } } } }
        }
        let rig = match self.rig.as_deref() { Some(r) => r, None => return };
        let mirror = crate::sr2_peds::mirror51();
        let fc98 = self.fc98.as_deref(); // flee98
        for l in &mut self.live {
            let s = &self.specs[l.spec];
            let (Some(Some(b)), Some(ty)) = (self.bodies.get(&s.character), self.types.get(&s.typ)) else { continue };
            let fem = s.female;
            l.t += dt;
            let (sc, acts) = &ty.states[l.state.min(ty.states.len() - 1)];
            let Some(loop_clip) = pick(sc, fem) else { continue };
            let mut local = loop_clip.sample_local_trs(rig, l.t % loop_clip.duration().max(1e-3));
            // retail Actions of the state, one every Min..Max_anim_delay s (blend 0.3 s GUESSED)
            if l.act.is_none() && !acts.is_empty() {
                l.next -= dt;
                if l.next <= 0.0 { let k = ((l.t * 7.31) as usize) % acts.len(); l.act = Some((k, 0.0)); }
            }
            if let Some((k, st)) = l.act.as_mut() {
                *st += dt;
                match acts.get(*k).and_then(|c| pick(c, fem)) {
                    Some(c) => {
                        let d = c.duration().max(1e-3);
                        if *st >= d { l.act = None; l.next = ty.delay.0 + ((l.t * 3.7) % 1.0) * (ty.delay.1 - ty.delay.0).max(0.0); }
                        else { let w = (*st / 0.3).min((d - *st) / 0.3).clamp(0.0, 1.0); local = sr_anim::sr2_pose::blend_local(&local, &c.sample_local_trs(rig, *st), w); }
                    }
                    None => l.act = None,
                }
            }
            if let (Some(st), Some(c)) = (l.startle.as_mut(), pick(&ty.startle, fem)) {
                *st += dt;
                let d = c.duration().max(1e-3);
                if *st >= d { l.startle = None; } else if *st > 0.0 { let w = (*st / 0.2).min((d - *st) / 0.3).clamp(0.0, 1.0); local = sr_anim::sr2_pose::blend_local(&local, &c.sample_local_trs(rig, *st), w); }
            } else if l.startle.is_some() { l.startle = None; } // club97: type without a retail Startle_anim
            // club97: retail CowerAnims: sit-to-cower action, then the cower loop while scared, blend back 0.5 s after (GUESSED)
            if let Some((k, ct, out)) = l.cower.as_mut() && let Some((into, lp)) = ty.cower.get(*k) {
                *ct += dt;
                if l.scared <= 0.0 { *out += dt; }
                let into_c = pick(into, fem);
                let di = into_c.map_or(0.0, |c| c.duration());
                if *ct > 0.0 {
                    let pose = match into_c { Some(c) if *ct < di => Some(c.sample_local_trs(rig, *ct)), _ => pick(lp, fem).map(|c| c.sample_local_trs(rig, (*ct - di) % c.duration().max(1e-3))) };
                    let w = (*ct / 0.25).min(1.0 - *out / 0.5).clamp(0.0, 1.0);
                    if let Some(p) = pose { local = sr_anim::sr2_pose::blend_local(&local, &p, w); }
                }
                if *out >= 0.5 { l.cower = None; }
            } else if l.cower.is_some() { l.cower = None; }
            // flee98: a fleeing actor replaces the node pose (rise / run / cower / stand / walk) and moves its own transform
            if let Some(f) = l.flee98.as_mut() && let Some(fc) = fc98 && let Some(p) = flee_step98(f, &local, l.home98, &mut l.transform, l.startle.and_then(|st| pick(&ty.startle, fem).map(|c| c.duration() - st)), l.scared, fc, rig, phys, cam, mirror, fem, dt, &s.typ, s.obj) { local = p; }
            #[allow(unused_mut)] let mut g = sr_anim::sr2_pose::global_from_local(rig, &local);
            // body99b: the retail stool startle (pml1_stool_st_strtl) lifts the pelvis 0.07 -> 0.21 m and swings the right thigh down through the seat top
            // (probe 12543: R-Thigh>R-Calf crosses y seat at 0.44-0.64 s in ~every sitter, both builds). Slide the drawn body along that thigh (or +-45 deg)
            // by the smallest 0.05-0.30 m that clears both legs (hip->knee->foot rays), eased 1.5 m/s; back to 0 afterwards. GUESSED (retail registration unknown).
            if on99() && s.typ == "stoolsitter" {
                let mut tgt = Vec3::ZERO;
                let act = l.startle.is_some() || l.flee98.as_ref().is_some_and(|f| matches!(f.ph, Ph98::Wait) || (matches!(f.ph, Ph98::Rise) && f.t < 0.3));
                if act && let Some(ph) = phys {
                    let bi = |n: &str| rig.bones.iter().position(|b| b.name.eq_ignore_ascii_case(n)).filter(|&i| i < g.len());
                    let w = |i: usize| { let r = g[i].w_axis.truncate(); l.transform.transform_point3(if mirror { Vec3::new(-r.x, r.y, r.z) } else { r }) };
                    let legs: Vec<[Vec3; 3]> = [("R-Thigh", "R-Calf", "R-Foot"), ("L-Thigh", "L-Calf", "L-Foot")].iter().filter_map(|(a, b, c)| Some([w(bi(a)?), w(bi(b)?), w(bi(c)?)])).collect();
                    let sh0 = Vec3::NEG_Y * 0.06; // body99b (12544): anticipate - legs tested 6 cm lower so the slide starts before the thigh reaches the seat
                    let hit = |sh: Vec3, leg: &[Vec3; 3]| (0..2).any(|k| { let d = leg[k + 1] - leg[k]; let n = d.length(); n > 0.02 && ph.raycast_static(leg[k] + sh + sh0, d, n).is_some() });
                    if let Some(bad) = legs.iter().find(|leg| hit(Vec3::ZERO, leg)) {
                        let d0 = Vec3::new(bad[1].x - bad[0].x, 0.0, bad[1].z - bad[0].z).normalize_or_zero();
                        'search: for k in 1..=8 { let sm = k as f32 * 0.05; for a in [0.0f32, 0.785, -0.785, 1.571, -1.571, 3.1416] { let sh = Quat::from_rotation_y(a) * d0 * sm; if !legs.iter().any(|leg| hit(sh, leg)) { tgt = sh; break 'search; } } }
                        if tgt == Vec3::ZERO { tgt = d0 * 0.3; }
                    }
                }
                if act && tgt == Vec3::ZERO { tgt = l.slide99; } // body99b: hold the slide while the startle lasts (12544: eased back, crossed again)
                let dd = tgt - l.slide99; l.slide99 += dd.clamp_length_max(4.0 * dt);
                if l.slide99.length_squared() > 1e-8 { let mut v = l.transform.inverse().transform_vector3(l.slide99); if mirror { v.x = -v.x; } for m in g.iter_mut() { m.w_axis += v.extend(0.0); } }
            }
            // body99b probe: limb segments (parent -> bone) of pelvis/spine/thigh/calf/foot that cross static geometry, and pelvis/thigh clearance < 0.1 m,
            // while startled / rising / first 1.5 s of the run (screens cannot show depth: stool / bar between camera and actor)
            if std::env::var("STILWATER_BODY99B_PROBE").is_ok_and(|v| v.trim() == "1") && let Some(ph) = phys && (l.t % 0.1) < dt.max(1e-3)
                && (l.startle.is_some() || l.flee98.as_ref().is_some_and(|f| matches!(f.ph, Ph98::Wait | Ph98::Rise) || (matches!(f.ph, Ph98::Run) && f.t < 1.5)) || (l.flee98.is_none() && s.typ == "stoolsitter" && (l.t % 2.0) < dt.max(1e-3))) {
                let w = |i: usize| { let r = g[i].w_axis.truncate(); l.transform.transform_point3(if mirror { Vec3::new(-r.x, r.y, r.z) } else { r }) };
                let mut xs = Vec::new(); let mut near = Vec::new();
                for (i, bn) in rig.bones.iter().enumerate().take(g.len()) {
                    let n = bn.name.to_ascii_lowercase();
                    if !["pelvis", "spine", "thigh", "calf", "foot"].iter().any(|k| n.contains(k)) { continue; }
                    let b1 = w(i);
                    if let Some(pi) = bn.parent && pi < g.len() { let a0 = w(pi); let d = b1 - a0; let len = d.length(); if len > 0.02 && let Some(h) = ph.raycast_static(a0, d, len) { xs.push(format!("{}>{} {:.2}/{:.2} y{:.2}", rig.bones[pi].name, bn.name, h.distance, len, h.point.y)); } }
                    if n.contains("pelvis") || n.contains("thigh") { let mut m = 9.0f32; for k in 0..8 { let dd = Quat::from_rotation_y(k as f32 * 0.7854) * Vec3::Z; if let Some(h) = ph.raycast_static(b1, dd, 0.1) { m = m.min(h.distance); } } if m < 0.1 { near.push(format!("{} {:.2}", bn.name, m)); } }
                }
                let pv = rig.bones.iter().position(|b| b.name.to_ascii_lowercase().contains("pelvis")).filter(|&i| i < g.len()).map(w);
                let under = pv.and_then(|p| ph.raycast_static(p, Vec3::NEG_Y, 2.0)).map_or(f32::NAN, |h| h.distance);
                let tag = l.flee98.as_ref().map_or(if l.startle.is_some() { "startle".to_string() } else { "seated".to_string() }, |f| format!("{:?} {:.2}", f.ph, f.t));
                if !xs.is_empty() || !near.is_empty() || tag == "seated" || tag.starts_with("Wait") { log::info!("body99b: geo {} {:08x} {} {:.2}s cross {:?} near {:?} pelvis_above {:.3}", s.typ, s.obj, tag, l.t, xs, near, under); }
            }
            if let Some(r0) = g.first() { let r = r0.w_axis.truncate(); l.body = Some(l.transform.transform_point3(if mirror { Vec3::new(-r.x, r.y, r.z) } else { r })); } // club97
            // club97: all bone positions while the player is within 4 m (bent-over / leaning poses reach past the root cylinder)
            l.bones97.clear();
            if on97() && l.body.is_some_and(|b| glam::Vec2::new(b.x - feet.x, b.z - feet.z).length() < 4.0) {
                l.bones97.extend(g.iter().map(|m| { let r = m.w_axis.truncate(); l.transform.transform_point3(if mirror { Vec3::new(-r.x, r.y, r.z) } else { r }) }));
            }
            let skin = if mirror { sr_anim::sr2_pose::skin_matrices_mirror_x(rig, &g) } else { sr_anim::sr2_pose::skin_matrices(rig, &g) };
            for (pal, p) in l.pals.iter_mut().zip(&b.lods[0]) {
                for (m, &bi) in pal.iter_mut().zip(&p.slots) { *m = skin.get(bi as usize).copied().unwrap_or(Mat4::IDENTITY); }
            }
        }
        // flee98: fled actors that went out of view are despawned; their Spawn_Only node is refilled later (spawn loop)
        if on98() {
            let mut gone = Vec::new();
            self.live.retain(|l| { let d = l.flee98.as_ref().is_some_and(|f| f.despawn); if d { gone.push(l.spec); } !d });
            for g in self.gone98.values_mut() { *g += dt; }
            for i in gone { self.gone98.insert(i, 0.0); }
            self.log98 -= dt;
            if self.log98 <= 0.0 && self.live.iter().any(|l| l.flee98.is_some()) || (self.log98 <= -4.0 && !self.gone98.is_empty()) {
                self.log98 = 1.0;
                let v: Vec<String> = self.live.iter().filter_map(|l| l.flee98.as_ref().map(|f| format!("{} {:08x} {:?} {:.1}s at {:.1} {:.1} {:.1}", self.specs[l.spec].typ, self.specs[l.spec].obj, f.ph, f.t, f.pos.x, f.pos.y, f.pos.z))).collect();
                log::info!("flee98: fleeing {:?}, gone {} (calm {:.0} s)", v, self.gone98.len(), self.calm98);
            }
        }
        self.log_t -= dt;
        if self.log_t <= 0.0 {
            self.log_t = if on_st97() && !self.live.is_empty() { 2.0 } else { 5.0 }; // stool97: 2 s while actors live
            let n = self.specs.iter().map(|s| (s.pos - rp).length()).fold(f32::INFINITY, f32::min);
            if n < 120.0 || !self.live.is_empty() { log::info!("club96: {} live of {} nodes, {} bodies, nearest node {n:.1} m", self.live.len(), self.specs.len(), self.bodies.len()); }
            if on97() && !self.live.is_empty() { let fe = Vec3::new(-rp.x, rp.y, rp.z); let mut v: Vec<(f32, String)> = self.live.iter().filter_map(|l| l.body.map(|b| ((b - fe).length(), format!("{} {:08x} body(engine) {:.2} {:.2} {:.2} t {:.2}", self.specs[l.spec].typ, self.specs[l.spec].obj, b.x, b.y, b.z, l.t)))).collect(); v.sort_by(|a, b| a.0.total_cmp(&b.0)); log::info!("club97: nearest bodies {:?}", v.iter().take(6).map(|x| format!("{:.1} m {}", x.0, x.1)).collect::<Vec<_>>()); log::info!("club97: lapdance bodies {:?}", v.iter().filter(|x| x.1.starts_with("lapdance")).map(|x| format!("{:.1} m {}", x.0, x.1)).collect::<Vec<_>>()); }
            // stool97: probe - every seated actor's root bone vs its chunk instance (stool / couch / chair) origin, engine space
            if !self.live.is_empty() { let v: Vec<String> = self.live.iter().filter_map(|l| { let s = &self.specs[l.spec]; let b = l.body?; let i = Vec3::new(-s.ipos.x, s.ipos.y, s.ipos.z); Some(format!("{} {:08x} root {:.2} {:.2} {:.2} inst {:.2} {:.2} {:.2} d {:.2} dy {:.2}", s.typ, s.obj, b.x, b.y, b.z, i.x, i.y, i.z, glam::Vec2::new(b.x - i.x, b.z - i.z).length(), b.y - i.y)) }).collect(); log::info!("stool97: seats {:?}", v); }
        }
    }

    /// startle the actors near a retail-space point (retail Startle_anim); NOT wired to combat yet (no caller).
    #[allow(dead_code)]
    pub(crate) fn startle96(&mut self, at_retail: Vec3, r: f32) {
        for l in &mut self.live {
            if l.startle.is_none() && (self.specs[l.spec].pos - at_retail).length() < r { l.startle = Some(0.0); }
        }
    }

    /// club97: keep the player (engine feet) out of the club actors (retail peds are solid; GUESSED cylinder radius BODY_R).
    pub(crate) fn block97(&self, feet: &mut Vec3) {
        if !on97() { return; }
        for l in &self.live {
            let s = &self.specs[l.spec];
            if !matches!(self.bodies.get(&s.character), Some(Some(_))) { continue; }
            let Some(root) = l.body else { continue }; // root bone (lap-dance clips carry a ~2 m root offset from their node)
            // root cylinder + 0.15 m spheres-as-cylinders on every bone in the player's height range (GUESSED radii)
            for (k, c) in std::iter::once(root).chain(l.bones97.iter().copied()).enumerate() {
            if (feet.y - c.y).abs() > 1.8 || c.y < feet.y - 0.2 || c.y > feet.y + 1.9 { continue; }
            let d = glam::Vec2::new(feet.x - c.x, feet.z - c.z);
            let r = if k == 0 { BODY_R } else { 0.15 } + PLAYER_R;
            let len = d.length();
            if len < r {
                let n = if len > 1e-4 { d / len } else { glam::Vec2::X };
                feet.x = c.x + n.x * r;
                feet.z = c.z + n.y * r;
                static N97: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                if N97.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 30 == 0 { log::info!("club97: player blocked by {} {:08x} at {:.2} {:.2} {:.2} (was {len:.2} m from its root, pushed to {:.2} {:.2})", s.typ, s.obj, c.x, c.y, c.z, feet.x, feet.z); }
            }
            }
        }
    }

    pub(crate) fn push<'a>(&'a self, out: &mut Vec<sr_render::EntityInstance<'a>>) {
        if !on() { return; }
        for l in &self.live {
            let Some(Some(b)) = self.bodies.get(&self.specs[l.spec].character) else { continue };
            for (p, pal) in b.lods[0].iter().zip(&l.pals) {
                out.push(sr_render::EntityInstance { model: &p.model, transform: l.transform, palette: Some(pal), paint: [1.0; 3] });
            }
        }
    }
}

#[cfg(test)]
mod tests97 {
    use glam::Vec3;
    /// stool97: local-space extents of the retail StoolBarA01 / CouchBarA01 / ChairExecA01 meshes around their instance origin in
    /// sr2_chunk103_sc (are the drawn stools where the action nodes expect them?).
    #[test]
    #[ignore]
    fn stool97_mesh() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let ch = "sr2_chunk103_sc";
        let (Some(cpu), Some(gpu)) = (inst.read(&format!("{ch}.chunk_pc")), inst.read(&format!("{ch}.g_chunk_pc"))) else { println!("stool97 no chunk"); return };
        let rf = |o: usize| f32::from_le_bytes(cpu[o..o + 4].try_into().unwrap());
        let w = |o: usize| u32::from_le_bytes(cpu[o..o + 4].try_into().unwrap()) as usize;
        let ip0 = { let mut pos = 256; let n = w(pos); pos += 4 + n * 4; for _ in 0..n { pos += cpu[pos..].iter().position(|&c| c == 0).unwrap() + 1; } pos = (pos + 15) & !15; let m = w(pos); pos += 32 + m * 24; (pos + 15) & !15 };
        let ni = { let mut pos = 256; let n = w(pos); pos += 4 + n * 4; for _ in 0..n { pos += cpu[pos..].iter().position(|&c| c == 0).unwrap() + 1; } pos = (pos + 15) & !15; w(pos + 4) };
        for k in 0..ni {
            let o = ip0 + k * 96;
            let p = Vec3::new(rf(o), rf(o + 4), rf(o + 8));
            let c: Vec<Vec3> = (0..3).map(|j| Vec3::new(rf(o + 12 + 12 * j), rf(o + 16 + 12 * j), rf(o + 20 + 12 * j))).collect();
            let only: std::collections::HashSet<usize> = [k].into_iter().collect();
            let Ok(d) = crate::sr2_chunk::decode_only(&cpu, &gpu, ch, &only) else { println!("stool97 inst {k} decode failed"); continue };
            let (mut a, mut b) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            let (mut wa, mut wb) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for q in &d.mesh.positions {
                let e = Vec3::from(*q);
                wa = wa.min(e); wb = wb.max(e);
                let r = Vec3::new(-e.x, e.y, e.z) - p;
                let l = Vec3::new(r.dot(c[0]), r.dot(c[1]), r.dot(c[2]));
                a = a.min(l); b = b.max(l);
            }
            println!("stool97 inst {k} model {} retail origin {:.2} {:.2} {:.2} fwd {:.2} {:.2} verts {} local aabb {:.2}..{:.2} engine aabb {:.2}..{:.2}", w(o + 88), p.x, p.y, p.z, c[2].x, c[2].z, d.mesh.positions.len(), a, b, wa, wb);
        }
    }
}

#[cfg(test)]
mod tests98 {
    use glam::Vec3;
    use std::collections::{BTreeMap, HashMap};
    /// flee98b: retail action_nodes.xtbl node transforms (local pos + quat) of the seat objects (stool facing convention per model).
    #[test]
    #[ignore]
    fn flee98b_nodes() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let Ok(x) = inst.xtbl("action_nodes") else { println!("no action_nodes"); return };
        let recs: Vec<&sr_formats::sr2_tables::XElem> = if x.records().is_empty() { x.root.children_named("object").collect() } else { x.records().iter().collect() };
        for o in recs {
            let n = o.str("name").unwrap_or("?").to_string();
            let l = n.to_ascii_lowercase();
            if !(l.contains("stool") || l.contains("chairbar") || l.contains("barchair") || l.contains("chairexec") || l.contains("couchbar")) { continue; }
            for an in o.children_named("action_node") { println!("flee98b node {n}: npc {:?} transform {:?}", an.str("npc"), an.str("transform")); }
        }
    }
    /// flee98: which retail chunks place action nodes (StoolSitter / NormalSit / RestarauntSit / Stripper ...)? -> other interiors for
    /// the STOOL97 seat check (STILWATER_CLUB96_CHUNKS). Prints per chunk: node type counts, carrier object names, centre (retail).
    #[test]
    #[ignore]
    fn flee98_scan() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let rd = |d: &[u8], o: usize| d.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
        let rf = |d: &[u8], o: usize| d.get(o..o + 4).map_or(f32::NAN, |b| f32::from_le_bytes(b.try_into().unwrap()));
        let mut objs: HashMap<u32, (String, Vec<String>)> = HashMap::new();
        let Ok(x) = inst.xtbl("action_nodes") else { println!("no action_nodes"); return };
        let recs: Vec<&sr_formats::sr2_tables::XElem> = if x.records().is_empty() { x.root.children_named("object").collect() } else { x.records().iter().collect() };
        for o in recs {
            let Some(ck) = o.str("checksum").and_then(|c| c.parse::<u32>().ok()) else { continue };
            let v: Vec<String> = o.children_named("action_node").filter_map(|an| an.str("npc").map(str::to_string)).collect();
            objs.insert(ck, (o.str("name").unwrap_or("?").to_string(), v));
        }
        println!("flee98 scan: {} action-node objects", objs.len());
        let mut names: Vec<String> = inst.vpps.iter().flat_map(|v| v.entries.iter().map(|e| e.name.clone())).filter(|n| n.to_ascii_lowercase().ends_with(".chunk_pc")).collect();
        names.sort(); names.dedup();
        for n in names {
            let Some(d) = inst.read(&n) else { continue };
            let mut pos = 256;
            let k = rd(&d, pos) as usize;
            if k > 100000 { continue; }
            pos += 4 + k * 4;
            let mut ok = true;
            for _ in 0..k { match d.get(pos..).and_then(|r| r.iter().position(|&c| c == 0)) { Some(e) => pos += e + 1, None => { ok = false; break } } }
            if !ok { continue; }
            pos = (pos + 15) & !15;
            let (models, ni) = (rd(&d, pos) as usize, rd(&d, pos + 4) as usize);
            let mt = pos + 32;
            pos = (mt + models * 24 + 15) & !15;
            if models > 100000 || pos + ni * 96 > d.len() { continue; }
            let mut cnt: BTreeMap<String, usize> = BTreeMap::new();
            let mut carriers: BTreeMap<String, usize> = BTreeMap::new();
            let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for i in 0..ni {
                let o = pos + i * 96;
                let m = rd(&d, o + 88) as usize;
                if m >= models { continue; }
                let Some((on, ns)) = objs.get(&rd(&d, mt + m * 24 + 20)) else { continue };
                let p = Vec3::new(rf(&d, o), rf(&d, o + 4), rf(&d, o + 8));
                lo = lo.min(p); hi = hi.max(p);
                *carriers.entry(on.clone()).or_default() += 1;
                for t in ns { *cnt.entry(t.clone()).or_default() += 1; }
            }
            if !cnt.is_empty() { println!("flee98 scan: {n}: {:?} carriers {:?} retail box {:.0}..{:.0}", cnt, carriers, lo, hi); }
        }
    }
}
