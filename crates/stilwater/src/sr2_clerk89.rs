// SPDX-License-Identifier: Apache-2.0
//! clerk89 (session 89): retail SR2 store clerks (shopkeepers) standing behind the store counters in free roam.
//! New file, owner clerk89. STILWATER_CLERK89=0 = old behaviour (no clerks).
//!
//! RETAIL (VERIFIED, shops_sr2_city.cts dump _engine_scratch/s87/shop87):
//! - 84 `$Human "shops_sr2_city_$<DIST>_<key>_clerk"` records, `$Char type` = character preset `npc_clerk_<chain><n>`
//!   (RL_Slop_clerk = npc_clerk_sloppy2, AP_gun_clerk = npc_clerk_fire1, RL_liq_clerk = npc_clerk_brown2 ...),
//!   `$Start nav` = the `_clerk` navpoint behind the counter (`$Orient [yaw]`, retail forward = (sin yaw, 0, cos yaw):
//!   faces the `_store` customer nav), `+RespawnAfterDeath`, group `shops_sr2_city_shopkeepers`.
//! - `npc_clerk_*_pre.xtbl` <Character> + <Filters><CharacterType> (variant of that character).
//! - voice: SR2_VOC_* personas `*STORE` (WMHIP2STORE, HFBIZSTORE ...) lines `<P>_SPE_STO_OWN_GREET/BROWSE/BUY/FAREWELL`,
//!   fast food `<P>_FAST_GREET/BUY/FAREWELL` (audio_boot.idx_map).
//! GUESSED (marked): spawn / despawn radius, greet radius + cooldown, which persona line is used when, idle clip.
//! Engine space = retail with X mirrored (same as sr2_mission Sr2Npcs).

use glam::{Mat4, Quat, Vec3};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use sr_anim::sr2_pose::Sr2Clip;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CLERK89").map_or(true, |v| v.trim() != "0"))
}

/// pose95 (s95): retail clerk anims. action_node_npcs.xtbl <Name>Clerk = <Animation_State>stand + 'Retail Sell' synced with the
/// 'Shopper' node (Retail Buy); persona situation 'special - store owner greet'. Ours: stand loop + PML1/PFL1 Default group
/// stand actions ('idle', 'idle variant 1..8') as ambient fidgets, 'idle Greet' (pml1/pfl1_bs_sd_idle_grf) with the greet voice,
/// Retail Sell when the store screen opens (player = synced shopper) and on purchase. GUESSED: when each plays, delays, blends.
/// STILWATER_POSE95=0 = old clerk89 (stand loop + Retail Sell on purchase only).
pub(crate) fn pose95_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_POSE95").map_or(true, |v| v.trim() != "0"))
}

/// GUESSED: clerks exist within this distance of the player (m), dropped beyond DESPAWN_R.
const SPAWN_R: f32 = 45.0;
const DESPAWN_R: f32 = 60.0;
/// GUESSED: greeting when the player comes this close (m) to the clerk; farewell when leaving beyond BYE_R.
const GREET_R: f32 = 4.5;
const BYE_R: f32 = 8.0;
/// GUESSED: seconds between two greetings of the same clerk.
const GREET_COOLDOWN: f32 = 45.0;

#[derive(Clone, Debug)]
struct Spec { name: String, preset: String, pos: Vec3, yaw: f32, front: Vec3 }

struct Look { character: String, variant: String, persona: String, voices: Vec<String>, female: bool }

type Clips2 = (Option<Arc<Sr2Clip>>, Option<Arc<Sr2Clip>>);

enum Msg {
    Rig(Box<sr_anim::Rig>, Box<sr_anim::sr2_pose::Sr2PedClips>, Box<sr_anim::sr2_pose::Sr2PedClips>),
    Specs(Vec<Spec>),
    Body(String, Option<Box<crate::sr2_peds::CpuBody>>, Look),
    Clip(Clips2),
    Sell(Clips2),
    Act95(Vec<Clips2>, Clips2), // pose95: retail stand idle actions + 'idle Greet'
}

struct Body { gpu: crate::sr2_peds::GpuBody, look: Look }

struct Live {
    spec: usize,
    pals: Vec<Vec<Mat4>>,
    transform: Mat4,
    anim: sr_anim::sr2_pose::Sr2Player,
    t: f32,
    greeted: bool,
    cool: f32,
    /// retail 'Retail Sell' action playing: clip time
    sell: Option<f32>,
    /// pose95: retail one-shot action playing (0 = 'idle Greet', k >= 1 = idle action k - 1) + clip time; seconds to the next idle action
    act95: Option<(usize, f32)>,
    next95: f32,
}

/// clerk89: all store clerks of the SR2 free-roam map (field of sr2_map::WalkMap).
#[derive(Default)]
pub(crate) struct Clerks89 {
    tx: Option<std::sync::mpsc::Sender<String>>,
    rx: Option<std::sync::mpsc::Receiver<Msg>>,
    rig: Option<Box<sr_anim::Rig>>,
    clips: Option<(Box<sr_anim::sr2_pose::Sr2PedClips>, Box<sr_anim::sr2_pose::Sr2PedClips>)>,
    idle89: Option<Clips2>,
    sell89: Option<Clips2>,
    act95: Option<(Vec<Clips2>, Clips2)>, // pose95
    specs: Vec<Spec>,
    asked: HashSet<String>,
    bodies: HashMap<String, Option<Body>>,
    live: Vec<Live>,
    log_t: f32,
    qa_t: f32,
    qa_done: Vec<usize>,
    cash: Option<i64>,
    modal: bool,
}

/// retail action_node_npcs.xtbl <Name>Clerk: <Animation_State>stand + action "Retail Sell" (PML_Life pml1_vndr_sell).
/// STILWATER_CLERK89_IDLE=<state id or clip> overrides the idle, "-" = the generic Sr2PedClips idle variants (old 11390 look).
fn idle_state() -> String { std::env::var("STILWATER_CLERK89_IDLE").unwrap_or_else(|_| "stand".into()) }

fn loader(rx: std::sync::mpsc::Receiver<String>, tx: std::sync::mpsc::Sender<Msg>) {
    let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { log::warn!("clerk89: no SR2 install"); return };
    dump89(&inst);
    // specs: $Human clerks of shops_sr2_city.cts at their start nav
    let mut specs = Vec::new();
    if let Some(d) = inst.read("shops_sr2_city.cts") && let Ok(c) = sr_cutscene::parse(&d) {
        let sc = c.scene();
        let navs: HashMap<String, (Vec3, f32)> = sc.navpoints.iter().filter_map(|n| Some((n.name.to_ascii_lowercase(), (n.position?, n.orientation.as_ref().and_then(|o| o.angle).unwrap_or(0.0))))).collect();
        for h in &sc.characters {
            let Some(pre) = h.character_type.clone() else { continue };
            let nav = h.start_nav.clone().unwrap_or_else(|| h.name.clone()).to_ascii_lowercase();
            let Some(&(pos, yaw)) = navs.get(&nav) else { log::warn!("clerk89: {} start nav {nav} missing", h.name); continue };
            // customer spot: the store's `_store` nav (where the store trigger is), else 1.8 m in front of the clerk (GUESSED)
            let front = nav.strip_suffix("_clerk").and_then(|k| navs.get(&format!("{k}_store"))).map(|v| v.0).unwrap_or(pos + Vec3::new(yaw.sin(), 0.0, yaw.cos()) * 1.8);
            specs.push(Spec { name: h.name.clone(), preset: pre, pos, yaw, front });
        }
    } else { log::warn!("clerk89: shops_sr2_city.cts missing / parse failed"); }
    log::info!("clerk89: {} store clerks from shops_sr2_city.cts", specs.len());
    if std::env::var("STILWATER_CLERK89_NODES").is_ok_and(|v| v.trim() == "1") { scan_nodes(&inst, &specs); }
    if tx.send(Msg::Specs(specs)).is_err() { return; }
    let Some(rig) = crate::sr2_peds::load_rig2() else { log::warn!("clerk89: no SR2 rig"); return };
    let anims = sr_formats::sr2_vpp::find_sr2_install().and_then(|d| sr_formats::sr2_vpp::Sr2Vpp::open(d.join("anims.vpp_pc")).ok());
    let (mut male, mut female) = (None, None);
    if let Some(v) = anims.as_ref() {
        let mut get = |n: &str| v.find(&format!("{n}.anim_pc")).and_then(|e| v.read(e).ok());
        male = Some(sr_anim::sr2_pose::Sr2PedClips::load(&rig, false, &mut get));
        female = Some(sr_anim::sr2_pose::Sr2PedClips::load(&rig, true, &mut get));
    }
    if tx.send(Msg::Rig(Box::new(rig.clone()), Box::new(male.unwrap_or_default()), Box::new(female.unwrap_or_default()))).is_err() { return; }
    // optional retail anim state for the idle (skeleton set state id or clip file -> clip)
    let st = idle_state();
    if pose95_on() { // pose95: retail PML1 / PFL1 Default group stand actions 'idle', 'idle variant 1..8' (ambient fidgets) + 'idle Greet'
        let mut idles: Vec<Clips2> = Vec::new();
        let mut seen = HashSet::new();
        for id in ["idle", "idle variant 1", "idle variant 2", "idle variant 3", "idle variant 4", "idle variant 5", "idle variant 6", "idle variant 7", "idle variant 8"] {
            let c = state_clips(&inst, anims.as_ref(), &rig, id);
            let key = (c.0.as_ref().map(|x| x.name.clone()), c.1.as_ref().map(|x| x.name.clone()));
            if (c.0.is_some() || c.1.is_some()) && seen.insert(key) { idles.push(c); }
        }
        let greet = state_clips(&inst, anims.as_ref(), &rig, "idle greet");
        log::info!("pose95 clerk: {} retail idle actions {:?}, greet male {:?} female {:?}", idles.len(), idles.iter().map(|c| (c.0.as_ref().map(|x| x.name.clone()), c.1.as_ref().map(|x| x.name.clone()))).collect::<Vec<_>>(), greet.0.as_ref().map(|x| x.name.clone()), greet.1.as_ref().map(|x| x.name.clone()));
        if tx.send(Msg::Act95(idles, greet)).is_err() { return; }
    }
    let sell = state_clips(&inst, anims.as_ref(), &rig, "retail sell");
    log::info!("clerk89: action 'Retail Sell' male {} female {}", sell.0.is_some(), sell.1.is_some());
    if tx.send(Msg::Sell(sell)).is_err() { return; }
    if !st.is_empty() && st != "-" {
        let c = state_clips(&inst, anims.as_ref(), &rig, &st);
        log::info!("clerk89: idle state '{st}' male {} female {}", c.0.is_some(), c.1.is_some());
        if tx.send(Msg::Clip(c)).is_err() { return; }
    }
    let personas = inst.xtbl("persona").ok();
    while let Ok(preset) = rx.recv() {
        let t0 = std::time::Instant::now();
        let x = inst.xtbl(&format!("{preset}_pre")).ok();
        let rec = x.as_ref().and_then(|x| x.records().first());
        let character = rec.and_then(|r| r.str("Character").map(str::to_string)).unwrap_or_else(|| preset.clone());
        let filt = |k: &str| -> Vec<String> { rec.and_then(|r| r.at("Filters").map(|f| f.children_named(k).map(|c| c.text().to_ascii_lowercase()).filter(|t| !t.is_empty()).collect())).unwrap_or_default() };
        let (types, races) = (filt("CharacterType"), filt("Race"));
        let vars = sr_formats::sr2_tables::load_variants(&inst, &character).unwrap_or_default();
        // retail preset <Filters>: <CharacterType> and <Race> of the character's variants (both when given)
        let ok_t = |v: &&sr_formats::sr2_tables::Sr2Variant| types.is_empty() || types.iter().any(|t| v.character_type.trim().eq_ignore_ascii_case(t));
        let ok_r = |v: &&sr_formats::sr2_tables::Sr2Variant| races.is_empty() || races.iter().any(|t| v.race.trim().eq_ignore_ascii_case(t));
        let pick = vars.iter().find(|v| ok_t(v) && ok_r(v)).or_else(|| vars.iter().find(|v| ok_r(v))).or_else(|| vars.iter().find(|v| ok_t(v))).or(vars.first());
        let variant = pick.map(|v| v.name.clone()).unwrap_or_default();
        // retail <Persona_Override> (HF_PORSTORE ...) wins over the variant's persona
        let persona = rec.and_then(|r| r.str("Persona_Override").map(str::to_string)).or_else(|| pick.and_then(|v| v.personas.first().cloned())).unwrap_or_default();
        let voices = voice_names(personas.as_ref(), &persona);
        let fem = pick.is_some_and(|v| v.gender.trim().eq_ignore_ascii_case("female"));
        let b = crate::sr2_peds::load_named_body(&rig, &character, &variant, sr_formats::sr2_charmesh::sr2_name_crc(&preset) as u64);
        log::info!("clerk89: {preset} -> character {character} filter {types:?} race {races:?} voices {voices:?} variant '{variant}' of {} {:?} personas {:?} female {fem}: {} in {:.0} ms",
            vars.len(), vars.iter().map(|v| (v.name.as_str(), v.character_type.as_str())).collect::<Vec<_>>(), pick.map(|v| v.personas.clone()), b.as_ref().map_or("MISSING".to_string(), |b| b.name.clone()), t0.elapsed().as_secs_f32() * 1000.0);
        let female = b.as_ref().and_then(|b| b.female).unwrap_or(fem);
        if tx.send(Msg::Body(preset, b.map(Box::new), Look { character, variant, persona, voices, female })).is_err() { return; }
    }
}

/// Voice line prefixes of a persona: persona.xtbl record texts (logged once) + GUESSED spellings seen in audio_boot.idx_map
/// (HF_PORSTORE -> HFPORSTORE, WF_SOR1STORE -> WF_SOR1STORE, BF_SORSTORE -> BFSOR, BM_BIZSTORE -> BMBIZSTORE(SPE typo)).
fn voice_names(px: Option<&sr_formats::sr2_tables::Xtbl>, persona: &str) -> Vec<String> {
    let p = persona.trim().to_ascii_uppercase();
    if p.is_empty() { return Vec::new(); }
    let mut v: Vec<String> = Vec::new();
    if let Some(x) = px && let Some(r) = x.records().iter().find(|r| r.str("Name").is_some_and(|n| n.eq_ignore_ascii_case(&p))) {
        let mut t = Vec::new();
        r.walk(&mut |e, _| { let s = e.text().trim(); if !s.is_empty() && s.len() < 40 && !s.contains(' ') { t.push(format!("{}={s}", e.name)); } });
        log::info!("clerk89: persona.xtbl {p}: {t:?}");
        for s in t { let s = s.split_once('=').map(|x| x.1.to_ascii_uppercase()).unwrap_or_default(); if s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !v.contains(&s) { v.push(s); } }
    }
    let nound = p.replacen('_', "", 1);
    let base = [p.clone(), nound.clone(), nound.trim_end_matches("STORE").to_string(), nound.trim_end_matches(|c: char| c.is_ascii_digit()).to_string(), nound.trim_end_matches(|c: char| c.is_ascii_digit()).to_string() + "1"];
    for b in base { if !b.is_empty() && !v.contains(&b) { v.push(b); } }
    v
}

/// skeleton-set state id (or a raw clip name) -> (male, female) clip (same lookup as npc65).
fn state_clips(inst: &sr_formats::sr2_tables::Sr2Install, anims: Option<&sr_formats::sr2_vpp::Sr2Vpp>, rig: &sr_anim::Rig, state: &str) -> Clips2 {
    let want = state.to_ascii_lowercase();
    let find = |sets: &[&str]| -> String {
        for n in sets {
            let Some(b) = inst.read(&format!("{n}.xtbl")) else { continue };
            let Ok(x) = sr_formats::sr2_tables::parse_xml(&b) else { continue };
            let mut hit: Option<String> = None;
            x.walk(&mut |e, _| {
                if hit.is_none() && (e.name.eq_ignore_ascii_case("State") || (crate::sr2_shop87::store90_on() && e.name.eq_ignore_ascii_case("Action"))) && let (Some(id), Some(f)) = (e.str("ID"), e.str("Animation/Filename")) && id.eq_ignore_ascii_case(&want) { hit = Some(f.to_ascii_lowercase().replace(".animx", "")); } // store90: Retail Sell is an <Action>
            });
            if let Some(h) = hit { return h; }
        }
        want.clone()
    };
    let Some(v) = anims else { return (None, None) };
    let get = |f: String| -> Option<Arc<Sr2Clip>> {
        let e = v.find(&format!("{f}.anim_pc"))?;
        let d = v.read(e).ok()?;
        Sr2Clip::parse(&f, &d, rig).ok().filter(|c| c.anim.ticks > 0).map(Arc::new)
    };
    (get(find(&["PML1", "PML_Life", "GML1", "GML_Life"])), get(find(&["PFL1", "PFL_Life", "GFL1", "GFL_Life", "PML_Life"])))
}

/// research (STILWATER_CLERK89_NODES=1): retail action_nodes.xtbl object 'RetailSales' (crc 3962918836: Shopper node at +1.75 m z,
/// Clerk node at 0) placed in chunk instance tables (same walk as npc65). Logs every hit with the nearest cts clerk.
fn scan_nodes(inst: &sr_formats::sr2_tables::Sr2Install, specs: &[Spec]) {
    let t0 = std::time::Instant::now();
    let rd = |d: &[u8], o: usize| d.get(o..o + 4).map_or(0, |b| u32::from_le_bytes(b.try_into().unwrap()));
    let rf = |d: &[u8], o: usize| d.get(o..o + 4).map_or(f32::NAN, |b| f32::from_le_bytes(b.try_into().unwrap()));
    let want: u32 = 3962918836;
    let names: Vec<String> = inst.vpps.iter().flat_map(|v| v.entries.iter().map(|e| e.name.clone())).filter(|n| { let l = n.to_ascii_lowercase(); l.ends_with(".chunk_pc") && l.starts_with("sr2_") }).collect();
    let (mut files, mut hits) = (0, 0);
    for n in &names {
        let Some(d) = inst.read(n) else { continue };
        files += 1;
        let mut pos = 256;
        let k = rd(&d, pos) as usize;
        if k > 100_000 { continue; }
        pos += 4 + k * 4;
        let mut ok = true;
        for _ in 0..k { match d.get(pos..).and_then(|r| r.iter().position(|&c| c == 0)) { Some(e) => pos += e + 1, None => { ok = false; break } } }
        if !ok { continue; }
        pos = (pos + 15) & !15;
        let (models, ni) = (rd(&d, pos) as usize, rd(&d, pos + 4) as usize);
        let mt = pos + 32;
        pos = (mt + models * 24 + 15) & !15;
        if models > 1_000_000 || pos + ni * 96 > d.len() { continue; }
        for j in 0..ni {
            let o = pos + j * 96;
            let m = rd(&d, o + 88) as usize;
            if m >= models || rd(&d, mt + m * 24 + 20) != want { continue; }
            let p = Vec3::new(rf(&d, o), rf(&d, o + 4), rf(&d, o + 8));
            let c2 = Vec3::new(rf(&d, o + 36), rf(&d, o + 40), rf(&d, o + 44));
            let near = specs.iter().map(|s| ((s.pos - p).length(), s.name.as_str())).min_by(|a, b| a.0.total_cmp(&b.0));
            hits += 1;
            log::info!("clerk89 nodes: RetailSales in {n} at {:.2} {:.2} {:.2} fwd {:.2} {:.2} {:.2}, nearest cts clerk {:?}", p.x, p.y, p.z, c2.x, c2.y, c2.z, near);
        }
    }
    log::info!("clerk89 nodes: {hits} RetailSales in {files}/{} chunk files, {:.1} s", names.len(), t0.elapsed().as_secs_f32());
}

/// research: STILWATER_CLERK89_DUMP=1 writes the clerk presets / characters / skeleton sets / personas + name lists
/// to ../_engine_scratch/s89/clerk89/x (cwd = stilwater).
fn dump89(inst: &sr_formats::sr2_tables::Sr2Install) {
    if std::env::var("STILWATER_CLERK89_DUMP").map_or(true, |v| v.trim() != "1") { return; }
    let out = std::path::PathBuf::from("../_engine_scratch/s89/clerk89/x");
    let _ = std::fs::create_dir_all(&out);
    let mut names: Vec<String> = Vec::new();
    for v in &inst.vpps { for e in &v.entries { names.push(e.name.clone()); } }
    let w = |f: &str| match inst.read(f) { Some(d) => { let _ = std::fs::write(out.join(f), &d); true } None => false };
    let mut chars = HashSet::new();
    for n in names.iter().filter(|n| n.to_ascii_lowercase().starts_with("npc_clerk_")) {
        w(n);
        if let Some(d) = inst.read(n) { let s = String::from_utf8_lossy(&d).to_string(); if let Some(c) = s.split("<Character>").nth(1).and_then(|r| r.split("</Character>").next()) { chars.insert(c.trim().to_string()); } }
    }
    for c in &chars { w(&format!("{c}.xtbl")); w(&format!("{c}_cha.xtbl")); }
    for f in ["personas.xtbl", "action_node_npcs.xtbl", "action_nodes.xtbl", "persona.xtbl", "persona_voice.xtbl", "voice.xtbl", "PML1.xtbl", "PML_Life.xtbl", "PFL1.xtbl", "PFL_Life.xtbl", "GML1.xtbl", "GFL1.xtbl", "GML_Life.xtbl", "GFL_Life.xtbl", "characters.xtbl", "persona_situations.xtbl", "voice_personas.xtbl", "anim_sets.xtbl", "skeleton_sets.xtbl"] { w(f); }
    let _ = std::fs::write(out.join("list_xtbl.txt"), names.iter().filter(|n| n.to_ascii_lowercase().ends_with(".xtbl")).cloned().collect::<Vec<_>>().join("\n"));
    let mut an = Vec::new();
    if let Some(d) = sr_formats::sr2_vpp::find_sr2_install() && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(d.join("anims.vpp_pc")) { for e in &v.entries { an.push(e.name.clone()); } }
    let _ = std::fs::write(out.join("list_anims.txt"), an.join("\n"));
    log::info!("clerk89 dump: characters {chars:?}, {} anims -> {}", an.len(), out.display());
}

impl Clerks89 {
    fn start(&mut self) {
        if self.rx.is_some() { return; }
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let (bt, br) = std::sync::mpsc::channel();
        self.tx = Some(tx);
        self.rx = Some(br);
        let _ = std::thread::Builder::new().name("clerk89".into()).spawn(move || loader(rx, bt));
    }

    /// Per SR2 frame (sr2_map update): spawn / despawn clerks around `feet` (engine), idle anims, voice.
    /// `active` = free-roam walk (no cutscene / creator).
    /// Returns a QA teleport (engine feet, engine point the camera looks at) for STILWATER_CLERK89_QA="t:goto=<clerk key>[@front];..." (t = s since the first SR2 frame;
    /// goto = stand at the store's customer spot `_store` nav, @front = at the `_front` nav outside / dist 'xN' m back from the clerk).
    pub(crate) fn frame89(&mut self, renderer: &mut sr_render::Renderer, feet: Vec3, active: bool, dt: f32) -> Option<(Vec3, Vec3)> {
        if !on() { return None; }
        self.start();
        if let Some(rx) = &self.rx {
            while let Ok(m) = rx.try_recv() {
                match m {
                    Msg::Specs(s) => self.specs = s,
                    Msg::Rig(r, a, b) => { self.rig = Some(r); self.clips = Some((a, b)); }
                    Msg::Clip(c) => self.idle89 = Some(c),
                    Msg::Sell(c) => self.sell89 = Some(c),
                    Msg::Act95(i, g) => self.act95 = Some((i, g)), // pose95
                    Msg::Body(p, b, look) => {
                        let g = b.and_then(|b| crate::sr2_peds::upload_body(renderer, *b));
                        log::info!("clerk89: body {p} ready {}", g.is_some());
                        self.bodies.insert(p, g.map(|gpu| Body { gpu, look }));
                    }
                }
            }
        }
        let rp = Vec3::new(-feet.x, feet.y, feet.z); // engine -> retail
        let mut tp = None;
        self.qa_t += dt;
        if let Ok(spec) = std::env::var("STILWATER_CLERK89_QA") && !self.specs.is_empty() {
            for (i, it) in spec.split(';').enumerate() {
                let Some((t, cmd)) = it.split_once(':') else { continue };
                let Ok(t) = t.trim().parse::<f32>() else { continue };
                if self.qa_t < t || self.qa_done.contains(&i) { continue; }
                self.qa_done.push(i);
                let Some(k) = cmd.trim().strip_prefix("goto=") else { continue };
                let (k, back) = match k.rsplit_once('x') { Some((a, b)) if b.parse::<f32>().is_ok() => (a, b.parse::<f32>().ok()), _ => (k, None) };
                let k = k.to_ascii_lowercase();
                match self.specs.iter().find(|s| s.name.to_ascii_lowercase().ends_with(&format!("${k}_clerk")) || s.name.to_ascii_lowercase().ends_with(&k)) {
                    Some(s) => {
                        let p = match back { Some(b) => s.pos + Vec3::new(s.yaw.sin(), 0.0, s.yaw.cos()) * b, None => s.front };
                        log::info!("clerk89 QA: goto {} spot retail {:.2} {:.2} {:.2} (clerk at {:.2} {:.2} {:.2}) -> aim engine {:.2};{:.2};{:.2}", s.name, p.x, p.y, p.z, s.pos.x, s.pos.y, s.pos.z, -s.pos.x, s.pos.y + 1.5, s.pos.z);
                        tp = Some((Vec3::new(-p.x, p.y + 0.1, p.z), Vec3::new(-s.pos.x, s.pos.y + 1.5, s.pos.z)));
                    }
                    None => log::info!("clerk89 QA: clerk {k} not found"),
                }
            }
        }
        let dt = dt.clamp(0.0, 1.0 / 15.0);
        let specs = &self.specs;
        self.live.retain(|l| active && (specs[l.spec].pos - rp).length() < DESPAWN_R);
        if active {
            for (i, s) in self.specs.iter().enumerate() {
                if (s.pos - rp).length() > SPAWN_R || self.live.iter().any(|l| l.spec == i) { continue; }
                if !self.asked.contains(&s.preset) {
                    self.asked.insert(s.preset.clone());
                    if let Some(t) = &self.tx { let _ = t.send(s.preset.clone()); }
                    continue;
                }
                let Some(Some(b)) = self.bodies.get(&s.preset) else { continue };
                let e = Vec3::new(-s.pos.x, s.pos.y, s.pos.z);
                let transform = Mat4::from_rotation_translation(Quat::from_rotation_y(-s.yaw), e); // same as Sr2Npcs: cts yaw, X mirrored
                let pals = b.gpu.lods[0].iter().map(|p| vec![Mat4::IDENTITY; p.slots.len()]).collect();
                let h = sr_formats::sr2_charmesh::sr2_name_crc(&s.name);
                log::info!("clerk89: spawn {} ({} -> {} '{}' persona '{}') at retail {:.2} {:.2} {:.2} yaw {:.2}", s.name, s.preset, b.look.character, b.look.variant, b.look.persona, s.pos.x, s.pos.y, s.pos.z, s.yaw);
                self.live.push(Live { spec: i, pals, transform, anim: sr_anim::sr2_pose::Sr2Player::new(sr_anim::sr2_pose::Sr2PedState::Idle, (h % 4) as u8, (h % 97) as f32 / 97.0), t: (h % 89) as f32 / 10.0, greeted: false, cool: 0.0, sell: None, act95: None, next95: 4.0 + (h % 50) as f32 / 10.0 });
            }
        }
        if let (Some(rig), Some((male, female))) = (self.rig.as_deref(), self.clips.as_ref()) {
            let mirror = crate::sr2_peds::mirror51();
            for l in &mut self.live {
                let Some(Some(b)) = self.bodies.get(&self.specs[l.spec].preset) else { continue };
                let fem = b.look.female;
                l.t += dt;
                let set = if fem && !female.clips.is_empty() { &**female } else { &**male };
                let base = l.anim.advance(set, rig, sr_anim::sr2_pose::Sr2PedState::Idle, 0.0, dt);
                let clip = self.idle89.as_ref().and_then(|(m, f)| if fem { f.as_ref().or(m.as_ref()) } else { m.as_ref().or(f.as_ref()) });
                let mut local = match clip { Some(c) => c.sample_local_trs(rig, l.t % c.duration().max(1e-3)), None => base };
                // retail 'Retail Sell' action (one shot, 0.25 s blend in / out GUESSED) over the stand idle
                let sell = self.sell89.as_ref().and_then(|(m, f)| if fem { f.as_ref().or(m.as_ref()) } else { m.as_ref().or(f.as_ref()) });
                if let (Some(c), Some(st)) = (sell, l.sell.as_mut()) {
                    *st += dt;
                    let d = c.duration().max(1e-3);
                    if *st >= d { l.sell = None; } else {
                        let w = (*st / 0.25).min((d - *st) / 0.25).clamp(0.0, 1.0);
                        local = sr_anim::sr2_pose::blend_local(&local, &c.sample_local_trs(rig, *st), w);
                    }
                }
                // pose95: retail stand actions over the stand loop: 'idle Greet' when the player walks up, ambient 'idle' variants every
                // 6-12 s (GUESSED delay) while no Retail Sell plays; 0.25 s blend in / out GUESSED
                if let Some((idles, greet)) = self.act95.as_ref() {
                    let pick = |c: &Clips2| if fem { c.1.clone().or(c.0.clone()) } else { c.0.clone().or(c.1.clone()) };
                    if l.sell.is_some() { l.act95 = None; }
                    if l.act95.is_none() && l.sell.is_none() && !idles.is_empty() {
                        l.next95 -= dt;
                        if l.next95 <= 0.0 { let k = ((l.t * 7.31) as usize) % idles.len(); l.act95 = Some((k + 1, 0.0)); l.next95 = 6.0 + ((l.t * 3.7) % 6.0); log::info!("pose95 clerk: {} idle action {:?}", self.specs[l.spec].name, pick(&idles[k]).map(|c| c.name.clone())); }
                    }
                    if let Some((k, st)) = l.act95.as_mut() {
                        *st += dt;
                        match if *k == 0 { pick(greet) } else { idles.get(*k - 1).and_then(pick) } {
                            Some(c) => { let d = c.duration().max(1e-3); if *st >= d { l.act95 = None; } else { let w = (*st / 0.25).min((d - *st) / 0.25).clamp(0.0, 1.0); local = sr_anim::sr2_pose::blend_local(&local, &c.sample_local_trs(rig, *st), w); } }
                            None => l.act95 = None,
                        }
                    }
                }
                let g = sr_anim::sr2_pose::global_from_local(rig, &local);
                let skin = if mirror { sr_anim::sr2_pose::skin_matrices_mirror_x(rig, &g) } else { sr_anim::sr2_pose::skin_matrices(rig, &g) };
                for (pal, p) in l.pals.iter_mut().zip(&b.gpu.lods[0]) {
                    for (m, &bi) in pal.iter_mut().zip(&p.slots) { *m = skin.get(bi as usize).copied().unwrap_or(Mat4::IDENTITY); }
                }
            }
        }
        // voice (GUESSED triggers): greet on approach, browse when a store menu opens, buy when cash goes down, farewell on leaving
        let modal = crate::sr2_shop87::modal87() || (crate::sr2_shop87::store90_on() && crate::sr2_store89::open89()); // store90: + retail vint store screens
        let cash = crate::sr2_shop87::cash87();
        let nearest = self.live.iter().enumerate().map(|(k, l)| (k, (self.specs[l.spec].pos - rp).length())).min_by(|a, b| a.1.total_cmp(&b.1));
        let mut say: Vec<(usize, &str)> = Vec::new();
        for (k, l) in self.live.iter_mut().enumerate() {
            l.cool = (l.cool - dt).max(0.0);
            let d = (self.specs[l.spec].pos - rp).length();
            let greet_r = if pose95_on() { GREET_R.max((self.specs[l.spec].front - self.specs[l.spec].pos).length() + 1.0) } else { GREET_R }; // pose95: the customer spot (_store nav) is 4.8 m from the Sloppy RL clerk -> greet when the player reaches it (GUESSED)
            if !l.greeted && d < greet_r && l.cool <= 0.0 { l.greeted = true; l.cool = GREET_COOLDOWN; say.push((k, "GREET")); if pose95_on() && l.sell.is_none() { l.act95 = Some((0, 0.0)); log::info!("pose95 clerk: {} plays retail 'idle Greet' (player {d:.1} m)", self.specs[l.spec].name); } }
            else if l.greeted && d > BYE_R { l.greeted = false; say.push((k, "FAREWELL")); }
        }
        if let Some((k, d)) = nearest && d < 6.0 {
            if modal && !self.modal { say.push((k, "BROWSE")); if pose95_on() && self.sell89.as_ref().is_some_and(|c| c.0.is_some() || c.1.is_some()) { self.live[k].sell = Some(0.0); log::info!("pose95 clerk: {} plays Retail Sell (store screen opened = synced shopper, GUESSED)", self.specs[self.live[k].spec].name); } }
            if modal && self.cash.is_some_and(|c| cash < c) { say.push((k, "BUY")); if self.sell89.as_ref().is_some_and(|c| c.0.is_some() || c.1.is_some()) { self.live[k].sell = Some(0.0); log::info!("clerk89: {} plays Retail Sell (purchase)", self.specs[self.live[k].spec].name); } }
        }
        self.modal = modal;
        self.cash = Some(cash);
        if active { for (k, what) in say { self.bark(k, what); } }
        self.log_t -= dt;
        if self.log_t <= 0.0 {
            self.log_t = 5.0;
            let n = self.specs.iter().map(|s| ((s.pos - rp).length(), &s.name)).min_by(|a, b| a.0.total_cmp(&b.0));
            log::info!("clerk89: {} live, {} bodies, nearest clerk {:?}", self.live.len(), self.bodies.len(), n.map(|(d, n)| format!("{n} {d:.1} m")));
        }
        tp
    }

    fn bark(&self, k: usize, what: &str) {
        let s = &self.specs[self.live[k].spec];
        let Some(Some(b)) = self.bodies.get(&s.preset) else { return };
        let p = b.look.persona.trim().to_ascii_uppercase();
        if b.look.voices.is_empty() { log::info!("clerk89: {} {what}: no persona", s.name); return; }
        let food = ["freckle", "gryos", "phuc", "tonic", "jove"].iter().any(|f| s.preset.to_ascii_lowercase().contains(f)); // GUESSED: food chains use _FAST_ lines first
        let mut tags = Vec::new();
        for v in &b.look.voices {
            if food { tags.push(format!("{v}_FAST_{what}")); }
            tags.push(format!("{v}_SPE_STO_OWN_{what}"));
            tags.push(format!("{v}SPE_STO_OWN_{what}")); // retail spelling BMBIZSTORESPE_STO_OWN_*
        }
        if !food { for v in &b.look.voices { tags.push(format!("{v}_FAST_{what}")); } }
        let head = Vec3::new(s.pos.x, s.pos.y + 1.6, s.pos.z); // game coords
        for t in tags {
            if let Some((_, d, line)) = crate::sr2_sfx61::voice61(&t, Some(head), false) { log::info!("clerk89: {} says {line} ({d:.1} s)", s.name); return; }
        }
        log::info!("clerk89: {} {what}: no voice line for persona {p}", s.name);
    }

    pub(crate) fn push<'a>(&'a self, out: &mut Vec<sr_render::EntityInstance<'a>>) {
        if !on() { return; }
        for l in &self.live {
            let Some(Some(b)) = self.bodies.get(&self.specs[l.spec].preset) else { continue };
            for (p, pal) in b.gpu.lods[0].iter().zip(&l.pals) {
                out.push(sr_render::EntityInstance { model: &p.model, transform: l.transform, palette: Some(pal), paint: [1.0; 3] });
            }
        }
    }
}
