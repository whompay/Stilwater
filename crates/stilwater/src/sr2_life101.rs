// SPDX-License-Identifier: Apache-2.0
//! life101 (session 101): outdoor ambient street life from retail action nodes on SR2 city chunks. New file, owner dens101.
//! STILWATER_LIFE101 (default ON, =0 = old: no outdoor action-node actors).
//!
//! RETAIL (VERIFIED, tests life101_dump / life101_scan, job 12741 -> _agents/motion12/out_12741.txt; flee98_scan 12441):
//! - 476 outdoor chunks sr2_chunkNNN.chunk_pc place 18806 action nodes on carrier objects (action_nodes.xtbl): benches (benchGreenA01,
//!   BenchPerfMtlA01, benchCementA01, BusStopA01 ...: Sitting / Sitting2 / LoverBottom+LoverTop), patio chairs (PatioChairSitter/2),
//!   picnic tables (PicnicTableSit), BarrelFireA01 (4 x Bum_Fire), BusStopA01 (WallLeaner), HotDogStandA01 (HotDogVendor + HotDogCustomer),
//!   ATMA01 (ATM_User), BinocularsA01 (BinocularLooker), lawn chairs, recliners, beach towels ...
//! - action_node_npcs.xtbl per type: Sitting states sitting / Bench Beverage / Bench Newspaper / Bench Cellphone (+ action Bench Beverage
//!   Drink), Sitting2 Bench Laptop / Cellphone / Newspaper / Bench Lean, Startle_anim 'Sitting Startled', Exit_anim 'trans Sitting to Stand';
//!   Bum_Fire = npc_bum 'Warmhands Stand' + 'Warmhands'; WallLeaner 'Lean'; HotDogVendor = npc_hotdog 'stand' + 'Hotdog Vendor Sell'
//!   (Required_NPC); PatioChairSitter Can_Not_Exit + CowerAnims Chair Cower A/B/C; LoverBottom (male) / LoverTop (female) synced pair.
//! - There are NO retail smoker / phone-walker action node types outdoors (phone = 'Bench Cellphone' / 'Chair Cellphone' states).
//! GUESSED (marked): fill share per type, spawn / despawn radius, max live, refill time, flee trigger radius / run time, body pool
//! (retail fills node NPCs from the district ambient population: here the 'Default Spawn' category bodies), seat rule.
//! Engine space = retail with X mirrored (as sr2_club96 / sr2_npc65).

use glam::{Mat4, Quat, Vec3};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use sr_anim::sr2_pose::Sr2Clip;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LIFE101").map_or(true, |v| v.trim() != "0"))
}

/// GUESSED: actors exist within this radius (m, x Pedestrian Draw Distance cap) of the player, dropped beyond + DESPAWN_PAD.
const SPAWN_R: f32 = 60.0;
const DESPAWN_PAD: f32 = 15.0;
/// GUESSED: a node in view spawns only beyond this distance (no pop-in close to the camera).
const VIEW_SPAWN_R: f32 = 45.0;
/// GUESSED: most live actors at 100% Crowd Density.
const MAX_LIVE: f32 = 36.0;
/// GUESSED: gunshot within this distance startles / scares node actors.
const STARTLE_R: f32 = 25.0;
const SCARED_S: f32 = 8.0;
/// GUESSED: fled node refilled after this many calm seconds (out of view).
const REFILL_S: f32 = 30.0;
const RISE_S: f32 = 0.45;
/// GUESSED: generic bodies loaded for node actors without a retail model list.
const POOL_N: usize = 12;

/// GUESSED share of a type's nodes that get an actor at 100% Crowd Density (benches carry 4-6 overlapping alternatives, one seat set picked first).
fn fill(typ: &str) -> f32 {
    if let Some(v) = std::env::var("STILWATER_LIFE101_FILL").ok().and_then(|v| v.trim().parse::<f32>().ok()) { return v.clamp(0.0, 1.0); }
    match typ {
        "hotdogvendor" => 1.0,
        "bum_fire" => 0.6,
        "hotdogcustomer" | "wallleaner" => 0.5,
        "loverbottom" | "lovertop" => 0.12,
        "sitting" | "sitting2" => 0.3,
        "atm_user" | "binocularlooker" => 0.35,
        _ => 0.25,
    }
}

type Clips2 = (Option<Arc<Sr2Clip>>, Option<Arc<Sr2Clip>>);
fn pick(c: &Clips2, fem: bool) -> Option<&Arc<Sr2Clip>> { if fem { c.1.as_ref().or(c.0.as_ref()) } else { c.0.as_ref().or(c.1.as_ref()) } }
fn h32(s: &str) -> u32 { sr_formats::sr2_charmesh::sr2_name_crc(s) }

#[derive(Clone, Debug)]
struct Spec { typ: String, pos: Vec3 /* retail */, yaw: f32 /* retail */, obj: u32, roll: f32, body: String /* "pool" or a retail model */, sex: Option<bool>, pair: bool, shift: Vec3 /* engine-space seat shift (GUESSED rule) */ }

#[derive(Clone, Default)]
struct Type101 { states: Vec<(Clips2, Vec<Clips2>)>, startle: Clips2, exit: Clips2, cower: Vec<Clips2>, delay: (f32, f32), flee: bool }

enum Msg {
    Rig(Box<sr_anim::Rig>, Vec<Arc<Sr2Clip>>),
    Specs(Vec<Spec>, HashMap<String, Type101>),
    Body(String, Option<Box<crate::sr2_peds::CpuBody>>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ph { Wait, Rise, Run }
struct Flee { ph: Ph, t: f32, pos: Vec3, yaw: f32, var: usize, run_t: f32, from: Vec3, seat0: Vec<(Quat, Vec3)> }

struct Live { spec: usize, body: String, fem: bool, pals: Vec<Vec<Mat4>>, lod: usize, transform: Mat4, home: Mat4, state: usize, t: f32, act: Option<(usize, f32)>, next: f32, startle: Option<f32>, scared: f32, cower: Option<(usize, f32)>, flee: Option<Flee>, skip: u8, gone: bool }

/// life101: outdoor node actors (field of sr2_map::WalkMap).
#[derive(Default)]
pub(crate) struct Life101 {
    tx: Option<std::sync::mpsc::Sender<String>>,
    rx: Option<std::sync::mpsc::Receiver<Msg>>,
    rig: Option<Box<sr_anim::Rig>>,
    run: Vec<Arc<Sr2Clip>>,
    specs: Vec<Spec>,
    types: HashMap<String, Type101>,
    asked: HashSet<String>,
    bodies: HashMap<String, Option<(crate::sr2_peds::GpuBody, bool)>>,
    pool: Vec<String>,
    near: Vec<usize>,
    near_t: f32,
    live: Vec<Live>,
    gone: HashMap<usize, f32>,
    calm: f32,
    ready_t: f32,
    log_t: f32,
    stat: (f32, u32, f32),
}

static SHOTS: std::sync::Mutex<Vec<Vec3>> = std::sync::Mutex::new(Vec::new());
/// life101: a gunshot at an engine-space point (called from sr2_civ67::gunshot67).
pub(crate) fn gunshot101(at_engine: Vec3) { if on() && let Ok(mut v) = SHOTS.lock() && v.len() < 32 { v.push(at_engine); } }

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

/// engine-space point of rig bone `bi` of the pose `local` drawn with `tf`.
fn bone_at(rig: &sr_anim::Rig, local: &[(Quat, Vec3)], tf: Mat4, bi: usize, mirror: bool) -> Vec3 {
    let g = sr_anim::sr2_pose::global_from_local(rig, local);
    let r = g.get(bi).map_or(Vec3::ZERO, |m| m.w_axis.truncate());
    tf.transform_point3(if mirror { Vec3::new(-r.x, r.y, r.z) } else { r })
}

fn loader(rx: std::sync::mpsc::Receiver<String>, tx: std::sync::mpsc::Sender<Msg>) {
    use sr_formats::sr2_tables::{SR2_DEFAULT_CATEGORY, Sr2Install, Sr2Tables};
    let Some(inst) = Sr2Install::find_default() else { log::warn!("life101: no SR2 install"); return };
    let t0 = std::time::Instant::now();
    let rd = |d: &[u8], o: usize| d.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
    let rf = |d: &[u8], o: usize| d.get(o..o + 4).map_or(f32::NAN, |b| f32::from_le_bytes(b.try_into().unwrap()));
    // retail node types
    struct Raw { models: Vec<String>, sex: Option<bool>, required: bool, synced: bool, states: Vec<(String, Vec<String>)>, startle: Option<String>, exit: Option<String>, cower: Vec<String>, delay: (f32, f32), flee: bool }
    let mut raw: HashMap<String, Raw> = HashMap::new();
    if let Ok(x) = inst.xtbl("action_node_npcs") {
        for r in x.records() {
            let Some(name) = r.str("Name") else { continue };
            let models = r.child("Model_List").map(|m| m.children_named("Model").map(|c| c.text().trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
            let mut states = Vec::new();
            if let Some(a) = r.child("Animations") {
                for s in a.children_named("State") {
                    let Some(st) = s.str("Animation_State") else { continue };
                    let acts = s.child("Actions").map(|x| x.children_named("Animation_action").map(|c| c.text().trim().to_string()).filter(|c| !c.is_empty()).collect()).unwrap_or_default();
                    states.push((st.to_string(), acts));
                }
            }
            let tb = |k: &str| r.str(k).is_some_and(|s| s.trim().eq_ignore_ascii_case("true"));
            raw.insert(name.to_ascii_lowercase(), Raw {
                models, sex: r.str("Sex").map(|s| s.trim().eq_ignore_ascii_case("female")), required: tb("Required_NPC"), synced: tb("Synced_Animation"), states,
                startle: r.str("Startle_anim").map(str::to_string), exit: r.str("Exit_anim").map(str::to_string),
                cower: r.child("CowerAnims").map(|c| c.children_named("CowerAnim").map(|c| c.text().trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default(),
                delay: (r.f32("Min_anim_delay").unwrap_or(3.0), r.f32("Max_anim_delay").unwrap_or(6.0)), flee: !tb("Can_Not_Exit"),
            });
        }
    }
    // carrier objects: checksum -> [(type, local pos, quat yaw)]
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
                v.push((npc.to_ascii_lowercase(), Vec3::new(f[0], f[1], f[2]), 2.0 * f[4].atan2(f[6])));
            }
            objs.insert(ck, v);
        }
    }
    let Some(rig) = crate::sr2_peds::load_rig2() else { log::warn!("life101: no SR2 rig"); return };
    let anims = sr_formats::sr2_vpp::find_sr2_install().and_then(|d| sr_formats::sr2_vpp::Sr2Vpp::open(d.join("anims.vpp_pc")).ok());
    let mut sets: Vec<(bool, sr_formats::sr2_tables::XElem)> = Vec::new();
    for (f, n) in [(false, "PML1"), (false, "PML_Life"), (false, "GML1"), (false, "GML_Life"), (true, "PFL1"), (true, "PFL_Life"), (true, "GFL1"), (true, "GFL_Life"), (true, "PML_Life"), (true, "GML_Life")] {
        if let Some(b) = inst.read(&format!("{n}.xtbl")) && let Ok(x) = sr_formats::sr2_tables::parse_xml(&b) { sets.push((f, x)); }
    }
    // outdoor chunks: sr2_chunkNNN.chunk_pc (digits only = city streets; _sc / _int / shop suffixes are interiors, club96's job)
    let mut names: Vec<String> = inst.vpps.iter().flat_map(|v| v.entries.iter().map(|e| e.name.clone())).filter(|n| { let l = n.to_ascii_lowercase(); l.starts_with("sr2_chunk") && l.ends_with(".chunk_pc") && l.len() > 18 && l["sr2_chunk".len()..l.len() - 9].chars().all(|c| c.is_ascii_digit()) }).collect();
    names.sort(); names.dedup();
    // per carrier instance: (chunk instance id, carrier pos, axes, nodes)
    struct Inst { id: u32, p: Vec3, c: [Vec3; 3], nodes: Vec<(String, Vec3, f32)> }
    let mut insts: Vec<Inst> = Vec::new();
    let mut bytes = 0usize;
    for n in &names {
        let Some(d) = inst.read(n) else { continue };
        bytes += d.len();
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
        for i in 0..ni {
            let o = pos + i * 96;
            let m = rd(&d, o + 88) as usize;
            if m >= models { continue; }
            let Some(ns) = objs.get(&rd(&d, mt + m * 24 + 20)) else { continue };
            let p = Vec3::new(rf(&d, o), rf(&d, o + 4), rf(&d, o + 8));
            let c = [0, 1, 2].map(|j| Vec3::new(rf(&d, o + 12 + 12 * j), rf(&d, o + 16 + 12 * j), rf(&d, o + 20 + 12 * j)));
            if !p.is_finite() { continue; }
            insts.push(Inst { id: h32(&format!("{n}#{i}")), p, c, nodes: ns.clone() });
        }
    }
    log::info!("life101: {} outdoor chunks ({:.0} MB), {} carrier instances in {:.0} ms", names.len(), bytes as f64 / 1e6, insts.len(), t0.elapsed().as_secs_f32() * 1000.0);
    // clips of the types that occur
    let used: HashSet<String> = insts.iter().flat_map(|i| i.nodes.iter().map(|n| n.0.clone())).collect();
    let mut types: HashMap<String, Type101> = HashMap::new();
    for u in &used {
        let Some(r) = raw.get(u) else { continue };
        let mut t = Type101 { delay: r.delay, flee: r.flee, ..Default::default() };
        for (s, acts) in &r.states {
            let sc = state_clips(&sets, anims.as_ref(), &rig, s);
            let ac: Vec<Clips2> = acts.iter().map(|a| state_clips(&sets, anims.as_ref(), &rig, a)).filter(|c| c.0.is_some() || c.1.is_some()).collect();
            log::info!("life101: type {u} state '{s}' -> {:?} / {:?}, actions {:?}", sc.0.as_ref().map(|c| c.name.clone()), sc.1.as_ref().map(|c| c.name.clone()), ac.iter().map(|c| c.0.as_ref().or(c.1.as_ref()).map(|c| c.name.clone())).collect::<Vec<_>>());
            if sc.0.is_some() || sc.1.is_some() { t.states.push((sc, ac)); }
        }
        if let Some(s) = &r.startle { t.startle = state_clips(&sets, anims.as_ref(), &rig, s); }
        if let Some(s) = &r.exit { t.exit = state_clips(&sets, anims.as_ref(), &rig, s); }
        for c in &r.cower { let lp = state_clips(&sets, anims.as_ref(), &rig, c); if lp.0.is_some() || lp.1.is_some() { t.cower.push(lp); } }
        log::info!("life101: type {u}: {} states, startle {:?}, exit {:?}, cower {}, flee {}, required {}, synced {}, models {:?}", t.states.len(), pick(&t.startle, false).map(|c| c.name.clone()), pick(&t.exit, false).map(|c| c.name.clone()), t.cower.len(), t.flee, r.required, r.synced, r.models);
        if !t.states.is_empty() { types.insert(u.clone(), t); }
    }
    // specs: per carrier instance pick a non-overlapping seat set (bench alternatives overlap: 2-3 Sitting/Sitting2 rows + a lover pair)
    let mirror = crate::sr2_peds::mirror51();
    let pelvis = rig.bones.iter().position(|b| b.name.to_ascii_lowercase().contains("pelvis")).unwrap_or(0);
    let mut specs: Vec<Spec> = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut seat_log = 0;
    for it in &insts {
        let iy = it.c[2].x.atan2(it.c[2].z);
        let lovers = it.nodes.iter().any(|n| n.0 == "loverbottom") && it.nodes.iter().any(|n| n.0 == "lovertop") && (it.id % 1000) as f32 / 1000.0 < 0.15; // GUESSED: 15% of benches hold a couple
        let mut seats: Vec<Vec3> = Vec::new();
        let mut order: Vec<usize> = (0..it.nodes.len()).collect();
        order.sort_by_key(|&k| h32(&format!("{}:{k}", it.id)));
        for k in order {
            let (typ, l, qy) = &it.nodes[k];
            let is_lover = typ == "loverbottom" || typ == "lovertop";
            if is_lover != lovers && it.nodes.iter().any(|n| n.0 == "loverbottom") { continue; }
            let Some(ty) = types.get(typ) else { continue };
            let Some(r) = raw.get(typ) else { continue };
            let g = it.p + it.c[0] * l.x + it.c[1] * l.y + it.c[2] * l.z;
            let yaw = iy + qy;
            // seat point = pelvis of the first state loop at t 0 (engine), node placement as club96
            let e = Vec3::new(-g.x, g.y, g.z);
            let tf = Mat4::from_rotation_translation(Quat::from_rotation_y(-yaw), e);
            let fem = r.sex.unwrap_or(false);
            let Some(c) = pick(&ty.states[0].0, fem) else { continue };
            let pv = bone_at(&rig, &c.sample_local_trs(&rig, 0.0), tf, pelvis, mirror);
            if seats.iter().any(|s| glam::Vec2::new(s.x - pv.x, s.z - pv.z).length() < 0.55) { continue; } // GUESSED: one body per 0.55 m of seat
            // carrier-frame pelvis (retail) for the seat probe
            let rp = Vec3::new(-pv.x, pv.y, pv.z) - it.p;
            let loc = Vec3::new(rp.dot(it.c[0]), rp.dot(it.c[1]), rp.dot(it.c[2]));
            if seat_log < 40 && (typ.contains("sit") || is_lover || typ.contains("picnic") || typ.contains("chair")) { seat_log += 1; log::info!("life101: seat probe {typ} on inst {:08x}: node local {:.2} {:.2} {:.2} -> pelvis carrier-local {:.2} {:.2} {:.2}", it.id, l.x, l.y, l.z, loc.x, loc.y, loc.z); }
            seats.push(pv);
            let hh = h32(&format!("{}:{typ}:{k}", it.id));
            let body = if r.models.is_empty() { "pool".to_string() } else { r.models[(hh as usize / 7) % r.models.len()].to_ascii_lowercase() };
            *counts.entry(typ.clone()).or_default() += 1;
            specs.push(Spec { typ: typ.clone(), pos: g, yaw, obj: it.id, roll: if is_lover { (it.id / 1000 % 1000) as f32 / 1000.0 } else { (hh % 1000) as f32 / 1000.0 }, body, sex: r.sex, pair: is_lover, shift: Vec3::ZERO });
        }
    }
    log::info!("life101: {} node specs (one seat set per carrier) {:?}, ready in {:.0} ms", specs.len(), counts, t0.elapsed().as_secs_f32() * 1000.0);
    let many = |p: &str, k: &[&str]| -> Vec<Arc<Sr2Clip>> {
        k.iter().filter_map(|x| { let n = format!("{p}{x}"); let v = anims.as_ref()?; let e = v.find(&format!("{n}.anim_pc"))?; let d = v.read(e).ok()?; Sr2Clip::parse(&n, &d, &rig).ok().filter(|c| c.anim.ticks > 0).map(Arc::new) }).collect()
    };
    let run = many("pml1_bs_cw_run_", &["a", "b", "c", "d", "e", "f"]); // retail PML1 'cower run' (flee run)
    if tx.send(Msg::Rig(Box::new(rig.clone()), run)).is_err() { return; }
    if tx.send(Msg::Specs(specs, types)).is_err() { return; }
    // generic body pool: retail 'Default Spawn' ambient presets (no gangs), heaviest first
    if let Ok(t) = Sr2Tables::load(&inst) {
        let mut peds = t.ambient_peds(SR2_DEFAULT_CATEGORY, false);
        peds.sort_by(|a, b| b.weight.partial_cmp(&a.weight).unwrap_or(std::cmp::Ordering::Equal));
        let mut chars: Vec<String> = Vec::new();
        let mut n = 0;
        for (i, p) in peds.iter().enumerate() {
            if n >= POOL_N { break; }
            if crate::sr2_peds::sr2_gang_char53(&p.preset) || crate::sr2_peds::sr2_gang_char53(&p.character) || chars.contains(&p.character) { continue; }
            chars.push(p.character.clone());
            if let Some(b) = crate::sr2_peds::load_one_body(&rig, &p.preset, 101 + i as u64 * 17) { n += 1; if tx.send(Msg::Body(format!("pool:{}", p.preset), Some(Box::new(b)))).is_err() { return; } }
        }
        log::info!("life101: {n} pool bodies {:?}", chars);
    }
    while let Ok(character) = rx.recv() {
        let vars = sr_formats::sr2_tables::load_variants(&inst, &character).unwrap_or_default();
        let variant = vars.get((h32(&character) as usize) % vars.len().max(1)).map(|v| v.name.clone()).unwrap_or_default();
        let b = crate::sr2_peds::load_named_body(&rig, &character, &variant, h32(&character) as u64);
        log::info!("life101: body {character} variant '{variant}': {}", b.as_ref().map_or("MISSING".to_string(), |b| b.name.clone()));
        if tx.send(Msg::Body(character, b.map(Box::new))).is_err() { return; }
    }
}

/// engine point on screen (60 deg cone, no static geometry between) - as club96 seen98.
fn seen(phys: Option<&sr_physics::PhysicsWorld>, cam: (Vec3, Vec3), p: Vec3) -> bool {
    let d = p - cam.0;
    let l = d.length();
    if l < 0.5 { return true; }
    if l > 120.0 || d.dot(cam.1) / l < 0.5 { return false; }
    phys.and_then(|ph| ph.raycast_static(cam.0, d / l, l - 0.3)).is_none()
}

fn qa_shot() -> Option<(f32, Vec3)> {
    static Q: std::sync::OnceLock<Option<(f32, Vec3)>> = std::sync::OnceLock::new();
    *Q.get_or_init(|| { let v: Vec<f32> = std::env::var("STILWATER_LIFE101_QA_SHOT").ok()?.split(';').filter_map(|x| x.trim().parse().ok()).collect(); (v.len() == 4).then(|| (v[0], Vec3::new(v[1], v[2], v[3]))) })
}

fn reframe(local: &mut [(Quat, Vec3)], from: Mat4, to: Mat4, mirror: bool) {
    let Some(b0) = local.first_mut() else { return };
    let s = if mirror { Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)) } else { Mat4::IDENTITY };
    let (_, r, t) = (s * to.inverse() * from * s * Mat4::from_rotation_translation(b0.0, b0.1)).to_scale_rotation_translation();
    *b0 = (r.normalize(), t);
}

impl Life101 {
    fn start(&mut self) {
        if self.rx.is_some() { return; }
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let (bt, br) = std::sync::mpsc::channel();
        self.tx = Some(tx);
        self.rx = Some(br);
        let _ = std::thread::Builder::new().name("life101".into()).spawn(move || loader(rx, bt));
    }

    fn body_key(&self, s: &Spec) -> Option<String> {
        if s.body != "pool" { return Some(s.body.clone()); }
        let fit: Vec<&String> = self.pool.iter().filter(|k| s.sex.is_none_or(|f| matches!(self.bodies.get(*k), Some(Some((_, bf))) if *bf == f))).collect();
        if fit.is_empty() { return None; }
        Some(fit[(h32(&format!("{}:{:.1}", s.obj, s.pos.x)) as usize / 3) % fit.len()].clone())
    }

    /// Per SR2 frame: spawn / despawn node actors around `feet` (engine) x Crowd Density, animate, startle / flee on gunfire.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn frame101(&mut self, renderer: &mut sr_render::Renderer, feet: Vec3, active: bool, dt: f32, phys: Option<&sr_physics::PhysicsWorld>, cam: (Vec3, Vec3)) {
        if !on() { return; }
        let t_frame = std::time::Instant::now();
        self.start();
        if let Some(rx) = &self.rx {
            while let Ok(m) = rx.try_recv() {
                match m {
                    Msg::Rig(r, run) => { self.rig = Some(r); self.run = run; }
                    Msg::Specs(s, t) => { self.specs = s; self.types = t; self.near_t = 0.0; }
                    Msg::Body(k, b) => {
                        let fem = b.as_ref().and_then(|b| b.female).unwrap_or(false);
                        let g = b.and_then(|b| crate::sr2_peds::upload_body(renderer, *b));
                        log::info!("life101: body {k} ready {} female {fem}", g.is_some());
                        if k.starts_with("pool:") && g.is_some() { self.pool.push(k.clone()); }
                        self.bodies.insert(k, g.map(|g| (g, fem)));
                    }
                }
            }
        }
        if self.specs.is_empty() || self.rig.is_none() { return; }
        let dt = dt.clamp(0.0, 1.0 / 15.0);
        { let t0 = self.ready_t; if let Some((qt, p)) = qa_shot() && t0 < qt && t0 + dt >= qt { log::info!("life101: QA gunshot at engine {:.2} {:.2} {:.2} (t {:.1})", p.x, p.y, p.z, qt); crate::sr2_civ67::gunshot67(p); } } // QA: STILWATER_LIFE101_QA_SHOT=t;x;y;z (s after the node list arrived, engine)
        self.ready_t += dt;
        let scale = crate::sr2_density101::crowd_scale();
        let r_spawn = SPAWN_R.min(crate::sr2_density101::ped_draw_m());
        let rp = Vec3::new(-feet.x, feet.y, feet.z); // engine -> retail
        // candidates within spawn range + pad (re-gathered 4x a second)
        self.near_t -= dt;
        if self.near_t <= 0.0 {
            self.near_t = 0.25;
            let rr = r_spawn + DESPAWN_PAD + 10.0;
            self.near = self.specs.iter().enumerate().filter(|(_, s)| (s.pos - rp).length_squared() < rr * rr).map(|(i, _)| i).collect();
        }
        for g in self.gone.values_mut() { *g += dt; }
        // despawn: out of range, inactive, or trimmed by a lower Crowd Density (only out of view / far = gradual)
        let mut n_trim = 0;
        {
            let specs = &self.specs;
            let live_n = self.live.len() as f32;
            let cap = (MAX_LIVE * scale).round();
            self.live.retain_mut(|l| {
                let s = &specs[l.spec];
                let d = (s.pos - rp).length();
                let e = l.transform.w_axis.truncate();
                let flee_gone = l.gone;
                let trim = l.flee.is_none() && (s.roll >= fill(&s.typ) * scale || live_n > cap + 2.0) && n_trim < 1 && ((e - cam.0).length() > VIEW_SPAWN_R || !seen(phys, cam, e + Vec3::Y));
                if trim { n_trim += 1; }
                active && !flee_gone && !trim && d < r_spawn + DESPAWN_PAD
            });
        }
        // spawn (2 per frame at most: gradual)
        if active {
            let cap = (MAX_LIVE * scale).round() as usize;
            let mut budget = 2;
            let mut cand: Vec<(f32, usize)> = self.near.iter().filter_map(|&i| { let s = &self.specs[i]; let d = (s.pos - rp).length(); (d < r_spawn && s.roll < fill(&s.typ) * scale).then_some((d, i)) }).collect();
            cand.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, i) in cand {
                if budget == 0 || self.live.len() >= cap { break; }
                if self.live.iter().any(|l| l.spec == i) { continue; }
                let s = self.specs[i].clone();
                if let Some(g) = self.gone.get(&i) { if *g < REFILL_S || self.calm < REFILL_S { continue; } }
                let Some((nst, delay)) = self.types.get(&s.typ).map(|t| (t.states.len(), t.delay)) else { continue };
                let e = Vec3::new(-s.pos.x, s.pos.y, s.pos.z) + s.shift;
                // no pop-in: in view only beyond VIEW_SPAWN_R (first 3 s after the node list arrives = initial fill under the load fade, GUESSED)
                if self.ready_t > 3.0 && (e - cam.0).length() < VIEW_SPAWN_R && seen(phys, cam, e + Vec3::Y) { continue; }
                if s.body != "pool" && !self.asked.contains(&s.body) { self.asked.insert(s.body.clone()); if let Some(t) = &self.tx { let _ = t.send(s.body.clone()); } continue; }
                let Some(key) = self.body_key(&s) else { continue };
                let Some(Some((b, bf))) = self.bodies.get(&key) else { continue };
                let fem = s.sex.unwrap_or(*bf);
                // synced pair (LoverBottom + LoverTop): both or none, same clock
                if s.pair && !self.specs.iter().enumerate().filter(|(j, o)| *j != i && o.obj == s.obj && o.pair).all(|(_, o)| self.body_key(o).is_some_and(|k| matches!(self.bodies.get(&k), Some(Some(_))))) { continue; }
                let h = if s.pair { s.obj } else { h32(&format!("{}:{:.2}:{:.2}", s.typ, s.pos.x, s.pos.z)) };
                let state = (h as usize / 3) % nst.max(1);
                let transform = Mat4::from_rotation_translation(Quat::from_rotation_y(-s.yaw), e);
                let lod = if b.lods.len() > 1 && (e - cam.0).length() > 25.0 { 1 } else { 0 }; // GUESSED LOD switch distance
                let pals = b.lods[lod].iter().map(|p| vec![Mat4::IDENTITY; p.slots.len()]).collect();
                log::info!("life101: spawn {} ({key}{}) at engine {:.2} {:.2} {:.2} yaw {:.0} state {state} obj {:08x} ({:.0} m)", s.typ, if fem { " F" } else { "" }, e.x, e.y, e.z, s.yaw.to_degrees(), s.obj, (e - feet).length());
                self.live.push(Live { spec: i, body: key, fem, pals, lod, transform, home: transform, state, t: (h % 97) as f32 / 10.0, act: None, next: delay.0 + (h % 50) as f32 / 50.0 * (delay.1 - delay.0).max(0.0), startle: None, scared: 0.0, cower: None, flee: None, skip: (h % 3) as u8, gone: false });
                budget -= 1;
            }
        }
        // gunfire: startle (retail Startle_anim), exit-able types flee (rise + run away), Can_Not_Exit chairs cower (retail CowerAnims)
        let shots: Vec<Vec3> = SHOTS.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
        if shots.is_empty() { self.calm += dt; } else { self.calm = 0.0; }
        let mut n_flee = 0;
        for l in &mut self.live {
            l.scared = (l.scared - dt).max(0.0);
            let here = l.flee.as_ref().map_or(l.transform.w_axis.truncate(), |f| f.pos);
            let Some(shot) = shots.iter().copied().filter(|p| (*p - here).length() < STARTLE_R).min_by(|a, b| (*a - here).length().total_cmp(&(*b - here).length())) else { continue };
            let s = &self.specs[l.spec];
            let Some(ty) = self.types.get(&s.typ) else { continue };
            let hh = h32(&format!("{}:{:.2}", s.typ, s.pos.x));
            let first = l.scared <= 0.0;
            l.scared = SCARED_S;
            if let Some(f) = l.flee.as_mut() { f.from = shot; continue; }
            if first && pick(&ty.startle, l.fem).is_some() { l.startle = Some(-((hh % 50) as f32) / 100.0); l.act = None; } // GUESSED reaction delay 0-0.5 s
            if ty.flee && !self.run.is_empty() {
                let p = l.transform.w_axis.truncate();
                l.flee = Some(Flee { ph: Ph::Wait, t: -((hh % 40) as f32) / 100.0, pos: Vec3::new(p.x, p.y, p.z), yaw: 0.0, var: hh as usize / 11, run_t: 5.0 + (hh % 300) as f32 / 100.0, from: shot, seat0: Vec::new() });
                n_flee += 1;
            } else if !ty.cower.is_empty() && l.cower.is_none() { l.cower = Some(((hh as usize / 7) % ty.cower.len(), -((hh % 40) as f32) / 100.0)); }
        }
        if n_flee > 0 { log::info!("life101: gunfire -> {n_flee} node actors flee ({} live)", self.live.len()); }
        // animate
        let rig = self.rig.as_deref().unwrap();
        let mirror = crate::sr2_peds::mirror51();
        let draw_m = crate::sr2_density101::ped_draw_m();
        for l in &mut self.live {
            let s = &self.specs[l.spec];
            let (Some(Some((b, _))), Some(ty)) = (self.bodies.get(&l.body), self.types.get(&s.typ)) else { continue };
            let fem = l.fem;
            l.t += dt;
            let ep = l.transform.w_axis.truncate();
            let dist = (ep - cam.0).length();
            // far / not drawn actors: pose every 3rd frame (cheap far update, GUESSED 30 m)
            l.skip = l.skip.wrapping_add(1);
            let busy = l.flee.is_some() || l.startle.is_some() || l.cower.is_some();
            if !busy && (dist > draw_m || (dist > 30.0 && l.skip % 3 != 0)) { continue; }
            let want_lod = if b.lods.len() > 1 && dist > 25.0 { 1 } else { 0 };
            if want_lod != l.lod { l.lod = want_lod; l.pals = b.lods[want_lod].iter().map(|p| vec![Mat4::IDENTITY; p.slots.len()]).collect(); }
            let (sc, acts) = &ty.states[l.state.min(ty.states.len() - 1)];
            let Some(loop_clip) = pick(sc, fem) else { continue };
            let mut local = loop_clip.sample_local_trs(rig, l.t % loop_clip.duration().max(1e-3));
            if l.act.is_none() && !acts.is_empty() && l.scared <= 0.0 {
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
            let mut startle_left = None;
            if let (Some(st), Some(c)) = (l.startle.as_mut(), pick(&ty.startle, fem)) {
                *st += dt;
                let d = c.duration().max(1e-3);
                startle_left = Some(d - *st);
                if *st >= d { l.startle = None; } else if *st > 0.0 { let w = (*st / 0.2).min((d - *st) / 0.3).clamp(0.0, 1.0); local = sr_anim::sr2_pose::blend_local(&local, &c.sample_local_trs(rig, *st), w); }
            } else if l.startle.is_some() { l.startle = None; }
            if let Some((k, ct)) = l.cower.as_mut() && let Some(c) = ty.cower.get(*k).and_then(|c| pick(c, fem)) {
                *ct += dt;
                let w = if l.scared > 0.0 { (*ct / 0.3).clamp(0.0, 1.0) } else { (l.scared + 0.5).clamp(0.0, 1.0) };
                if *ct > 0.0 { local = sr_anim::sr2_pose::blend_local(&local, &c.sample_local_trs(rig, *ct % c.duration().max(1e-3)), w); }
                if l.scared <= 0.0 { l.cower = None; }
            } else if l.cower.is_some() { l.cower = None; }
            // flee: wait for the startle, rise (retail Exit_anim when the type has one, else a blend into the run), run away from the shot, then leave
            if let Some(f) = l.flee.as_mut() {
                f.t += dt;
                let away = { let a = Vec3::new(f.pos.x - f.from.x, 0.0, f.pos.z - f.from.z); if a.length() > 0.05 { a.normalize() } else { Vec3::new(f.yaw.sin(), 0.0, f.yaw.cos()) } };
                let run = &self.run[f.var % self.run.len()];
                let exit = pick(&ty.exit, fem);
                let rise_s = exit.map_or(RISE_S, |c| c.duration().min(1.5));
                match f.ph {
                    Ph::Wait => if f.t > 0.0 && startle_left.is_none_or(|r| r < 0.3) || f.t > 3.0 {
                        f.seat0 = local.clone(); f.yaw = away.x.atan2(away.z); f.ph = Ph::Rise; f.t = 0.0;
                        // start the run where the body is (pelvis xz), on the ground
                        let pv = bone_at(rig, &local, l.transform, rig.bones.iter().position(|b| b.name.to_ascii_lowercase().contains("pelvis")).unwrap_or(0), mirror);
                        f.pos = Vec3::new(pv.x, f.pos.y, pv.z);
                        if let Some(ph) = phys && let Some(h) = ph.raycast_static(f.pos + Vec3::Y * 1.0, Vec3::NEG_Y, 3.0) { f.pos.y = h.point.y; }
                    },
                    Ph::Rise => if f.t >= rise_s { f.ph = Ph::Run; f.t = 0.0; },
                    Ph::Run => {
                        let sp = if run.root_speed > 0.5 { run.root_speed.clamp(2.5, 5.5) } else { 4.0 };
                        let mut moved = false;
                        for k in [0i32, 1, -1, 2, -2, 3, -3, 4, -4, 6] {
                            let d = Quat::from_rotation_y(k as f32 * 0.5236) * away;
                            if let Some(ph) = phys && [0.4f32, 1.0].iter().any(|hgt| ph.raycast_static(f.pos + Vec3::Y * *hgt, d, 0.9).is_some_and(|r| r.distance > 0.02)) { continue; }
                            let mut np = f.pos + d * sp * dt;
                            if let Some(ph) = phys { match ph.raycast_static(np + Vec3::Y * 0.6, Vec3::NEG_Y, 2.5) { Some(h) if h.point.y < f.pos.y + 0.5 => np.y = h.point.y, _ => continue } }
                            f.pos = np;
                            let a = d.x.atan2(d.z);
                            let dy = (a - f.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                            f.yaw += dy * (dt * 8.0).min(1.0);
                            moved = true;
                            break;
                        }
                        let _ = moved;
                        if f.t > f.run_t && (!seen(phys, cam, f.pos + Vec3::Y) || f.t > f.run_t + 10.0) { l.gone = true; }
                    }
                }
                if f.ph != Ph::Wait {
                    let ftf = Mat4::from_rotation_translation(Quat::from_rotation_y(f.yaw), f.pos);
                    local = match f.ph {
                        Ph::Rise => match exit {
                            Some(c) => { let mut p = c.sample_local_trs(rig, f.t.min(c.duration() * 0.999)); reframe(&mut p, l.home, ftf, mirror); let w = ((f.t - (rise_s - 0.25)) / 0.25).clamp(0.0, 1.0); sr_anim::sr2_pose::blend_local(&p, &run.sample_local_trs(rig, f.t % run.duration().max(1e-3)), w) }
                            None => { let mut st = f.seat0.clone(); reframe(&mut st, l.home, ftf, mirror); sr_anim::sr2_pose::blend_local(&st, &run.sample_local_trs(rig, f.t % run.duration().max(1e-3)), (f.t / rise_s).clamp(0.0, 1.0)) }
                        },
                        _ => run.sample_local_trs(rig, (f.t + 0.3) % run.duration().max(1e-3)),
                    };
                    l.transform = ftf;
                }
            }
            let g = sr_anim::sr2_pose::global_from_local(rig, &local);
            let skin = if mirror { sr_anim::sr2_pose::skin_matrices_mirror_x(rig, &g) } else { sr_anim::sr2_pose::skin_matrices(rig, &g) };
            for (pal, p) in l.pals.iter_mut().zip(&b.lods[l.lod]) {
                for (m, &bi) in pal.iter_mut().zip(&p.slots) { *m = skin.get(bi as usize).copied().unwrap_or(Mat4::IDENTITY); }
            }
        }
        // fled actors left: node refilled later (REFILL_S calm, out of view)
        for l in &self.live { if l.gone { self.gone.insert(l.spec, 0.0); } }
        let ms = t_frame.elapsed().as_secs_f32() * 1000.0;
        self.stat.0 += ms; self.stat.1 += 1; self.stat.2 = self.stat.2.max(ms);
        self.log_t -= dt;
        if self.log_t <= 0.0 {
            self.log_t = 3.0;
            let mut by: HashMap<&str, usize> = HashMap::new();
            for l in &self.live { *by.entry(self.specs[l.spec].typ.as_str()).or_default() += 1; }
            log::info!("life101: {} live (cap {:.0}, crowd x{scale:.2}, r {r_spawn:.0} m) of {} near / {} nodes, {} bodies, {:.3} ms/frame (max {:.2}) {:?}", self.live.len(), (MAX_LIVE * scale).round(), self.near.len(), self.specs.len(), self.bodies.len(), self.stat.0 / self.stat.1.max(1) as f32, self.stat.2, by);
            self.stat = (0.0, 0, 0.0);
        }
    }

    pub(crate) fn push<'a>(&'a self, out: &mut Vec<sr_render::EntityInstance<'a>>, cam: Vec3) {
        if !on() { return; }
        let draw_m = crate::sr2_density101::ped_draw_m();
        for l in &self.live {
            if (l.transform.w_axis.truncate() - cam).length() > draw_m { continue; }
            let Some(Some((b, _))) = self.bodies.get(&l.body) else { continue };
            let Some(parts) = b.lods.get(l.lod) else { continue };
            for (p, pal) in parts.iter().zip(&l.pals) {
                out.push(sr_render::EntityInstance { model: &p.model, transform: l.transform, palette: Some(pal), paint: [1.0; 3] });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    /// life101: dump retail action_node_npcs.xtbl records of the outdoor node types + action_nodes.xtbl carrier nodes.
    #[test]
    #[ignore]
    fn life101_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let want = ["sitting", "sitting2", "loverbottom", "lovertop", "patiochairsitter", "patiochairsitter2", "picnictablesit", "bum_fire",
            "wallleaner", "binocularlooker", "hotdogvendor", "hotdogcustomer", "atm_user", "lawndrinker", "recliner", "painter", "leftsitter", "rightsitter"];
        if let Ok(x) = inst.xtbl("action_node_npcs") {
            for r in x.records() {
                let n = r.str("Name").unwrap_or("?").to_ascii_lowercase();
                if !want.contains(&n.as_str()) { continue; }
                let mut s = String::new();
                r.walk(&mut |e, d| { if !e.text().is_empty() { s.push_str(&format!(" {}{}={}", "/".repeat(d), e.name, e.text())); } });
                println!("life101 npc {n}:{s}");
            }
        }
        if let Ok(x) = inst.xtbl("action_nodes") {
            let recs: Vec<&sr_formats::sr2_tables::XElem> = if x.records().is_empty() { x.root.children_named("object").collect() } else { x.records().iter().collect() };
            for o in recs {
                let nm = o.str("name").unwrap_or("?");
                let nodes: Vec<String> = o.children_named("action_node").map(|an| format!("{}@{}", an.str("npc").unwrap_or("?"), an.str("transform").unwrap_or("?"))).collect();
                if nodes.iter().any(|n| want.iter().any(|w| n.to_ascii_lowercase().starts_with(&format!("{w}@")))) { println!("life101 obj {nm} ck {:?}: {:?}", o.str("checksum"), nodes); }
            }
        }
        // skeleton-set state ids that look like street life (smoke / phone / lean / bench / bum / vendor)
        for n in ["PML1", "PML_Life", "PFL1", "PFL_Life", "GML1", "GML_Life", "GFL1", "GFL_Life"] {
            let Some(b) = inst.read(&format!("{n}.xtbl")) else { continue };
            let Ok(x) = sr_formats::sr2_tables::parse_xml(&b) else { continue };
            let mut v = Vec::new();
            x.walk(&mut |e, _| {
                if (e.name.eq_ignore_ascii_case("State") || e.name.eq_ignore_ascii_case("Action")) && let (Some(id), Some(f)) = (e.str("ID"), e.str("Animation/Filename")) {
                    let l = id.to_ascii_lowercase();
                    if ["smok", "phone", "lean", "bench", "bum", "hotdog", "vendor", "atm", "binoc", "fire", "sit", "startl", "cower", "drink", "lover", "picnic"].iter().any(|k| l.contains(k)) { v.push(format!("{id}={f}")); }
                }
            });
            println!("life101 set {n}: {} ids: {:?}", v.len(), v);
        }
    }

    /// life101: time a full scan of the outdoor city chunks (sr2_chunkNNN.chunk_pc) for action-node instances; list nodes near a spot.
    #[test]
    #[ignore]
    fn life101_scan() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let t0 = std::time::Instant::now();
        let rd = |d: &[u8], o: usize| d.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
        let rf = |d: &[u8], o: usize| d.get(o..o + 4).map_or(f32::NAN, |b| f32::from_le_bytes(b.try_into().unwrap()));
        let mut objs: std::collections::HashMap<u32, (String, Vec<String>)> = Default::default();
        let Ok(x) = inst.xtbl("action_nodes") else { println!("no action_nodes"); return };
        let recs: Vec<&sr_formats::sr2_tables::XElem> = if x.records().is_empty() { x.root.children_named("object").collect() } else { x.records().iter().collect() };
        for o in recs {
            let Some(ck) = o.str("checksum").and_then(|c| c.parse::<u32>().ok()) else { continue };
            objs.insert(ck, (o.str("name").unwrap_or("?").to_string(), o.children_named("action_node").filter_map(|an| an.str("npc").map(str::to_string)).collect()));
        }
        let mut names: Vec<String> = inst.vpps.iter().flat_map(|v| v.entries.iter().map(|e| e.name.clone())).filter(|n| { let l = n.to_ascii_lowercase(); l.starts_with("sr2_chunk") && l.ends_with(".chunk_pc") && l["sr2_chunk".len()..l.len() - 9].chars().all(|c| c.is_ascii_digit()) }).collect();
        names.sort(); names.dedup();
        let (mut bytes, mut nodes) = (0usize, 0usize);
        let spot = glam::Vec3::new(-606.0, 23.0, -960.0); // engine 606 23 -960 (downtown QA spot) in retail space (x mirrored)
        for n in &names {
            let Some(d) = inst.read(n) else { continue };
            bytes += d.len();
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
            for i in 0..ni {
                let o = pos + i * 96;
                let m = rd(&d, o + 88) as usize;
                if m >= models { continue; }
                let Some((on, ns)) = objs.get(&rd(&d, mt + m * 24 + 20)) else { continue };
                let p = glam::Vec3::new(rf(&d, o), rf(&d, o + 4), rf(&d, o + 8));
                nodes += ns.len();
                if (p - spot).length() < 200.0 { println!("life101 near spot: {n} {on} {:?} at retail {:.1} {:.1} {:.1} ({:.0} m)", ns, p.x, p.y, p.z, (p - spot).length()); }
            }
        }
        println!("life101 scan: {} outdoor chunks, {:.0} MB read, {nodes} nodes, {:.0} ms", names.len(), bytes as f64 / 1e6, t0.elapsed().as_secs_f64() * 1000.0);
    }
}
