// SPDX-License-Identifier: Apache-2.0
//! sr2peds41: Saints Row 2 NPC models on the ambient crowd (opt-in `STILWATER_SR2PEDS41=1`).
//!
//! The crowd logic in `peds.rs` is unchanged: every member still has its SR1 preset, walk logic
//! and SR1 pose (palette). For members that wear an SR2 body this module
//! - loads SR2 bodies on a background thread (`load_body`; stub mannequin until the
//!   sr2_charmesh reader is wired) plus `sr2_main_rig` (127 bones),
//! - uploads them on the main thread (one body per frame), splitting every part into
//!   chunks of at most `MAX_BONES` palette slots (SR2 meshes may reference all 127 bones),
//! - retargets the member's SR1 pose onto the SR2 rig every frame it is animated
//!   (bones matched by name hash, SR1 and SR2 share them; bind poses are translation-only
//!   in both rigs so global rotations copy over and positions come from the SR2 bind offsets),
//! - picks a LOD by camera distance and keeps the SR1 fade-out (`paint`).
//!
//! Env: STILWATER_SR2PEDS41=1 on; _SHARE=0..1 share of members in SR2 bodies (default 1);
//! _STUB=1 force the stub mannequin; _LOD=a,b,c metres (GUESSED 15,35,70);
//! _ANIM=sr2 play SR2's own ambient clips (sr2rig41 sr2_pose) while a ped just walks/stands
//! (reactions, life clips, death, ragdoll keep the retargeted SR1 pose); _MIRROR=0 = mesh not
//! X-mirrored against the rig (default 1 = SR1 cmesh convention, GUESSED for SR2).

use crate::peds::Member;
use glam::{Mat4, Quat, Vec3};
use sr_character::SkinnedVertex;
use sr_render::{EntityDraw, EntityInstance, EntityShade, GpuModel, Renderer};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, channel};

/// sr2peds41: on/off switch. sr2peds42: default ON after qa42 green (COORD42 00:12Z); =0 turns it off
/// (no SR2 install -> loader falls back to SR1 peds).
pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2PEDS41").map_or(true, |v| v.trim() != "0") // sr2peds42
        && (std::env::var("STILWATER_SR2PEDS41_STUB").is_ok_and(|v| v.trim() == "1") || sr_formats::sr2_vpp::find_sr2_install().is_some())) // inst53: no SR2 install -> SR1 crowd only (was: stub mannequins)
}

fn share() -> f32 {
    static S: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("STILWATER_SR2PEDS41_SHARE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(if pedmix53() { 0.5f32 } else { 1.0 }).clamp(0.0, 1.0)) // peds53: mix default 0.5 GUESSED
}

/// peds53 (U1): SR1 + SR2 NPC mix and NO SR2 gang members anywhere ambient. STILWATER_PEDMIX53=0 = old
/// (every crowd member SR2, SR1 gang presets in SR2 gang bodies). On: SR2 share default 0.5 (GUESSED, no retail
/// evidence for a mix; STILWATER_SR2PEDS41_SHARE still overrides), SR1 gang presets (lc_/vk_/wr_/ts_) keep their
/// SR1 bodies, SR2 gang role bodies (retail teams Brotherhood/Ronin/Samedi/Playas = npc_tribal_*/npc_ronin_*/
/// npc_samedi_*/npc_saint_*) are never loaded; SR2 police bodies stay (not a gang).
/// hold63: STILWATER_HOLD63=0 = old (SR2-bodied hostages kept playing their ambient SR2 clip while held).
pub(crate) fn hold63_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HOLD63").map_or(true, |v| v.trim() != "0"))
}

pub(crate) fn pedmix53() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PEDMIX53").map_or(true, |v| v.trim() != "0")) // peds53: default ON (qa53 GREEN 12:41Z), =0 old
}

/// peds53: district polish switch (Race Track -> Arena). STILWATER_DISTRICT53=0 = old.
fn district53_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(district53_on_raw146); } district53_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn district53_on_raw146() -> bool {
    std::env::var("STILWATER_DISTRICT53").map_or(true, |v| v.trim() != "0")
}

/// peds53: SR2 gang teams (retail spawn_info_groups 'City - Gang - *' teams; Playas = SR2 Saints).
pub(crate) const SR2_GANG_TEAMS53: [&str; 4] = ["Brotherhood", "Ronin", "Samedi", "Playas"];
/// peds53: SR2 gang characters by name (retail gang group character lists) - belt and braces for any loader.
pub(crate) fn sr2_gang_char53(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    // peds53: + npc_s_gangster gang customization archetypes (cx5 s53-sr2_gang_npcs53)
    ["npc_tribal_", "npc_ronin_", "npc_samedi_", "npc_saint_", "npc_s_gangster"].iter().any(|p| n.starts_with(p))
}
/// peds53: SR1 gang preset (Los Carnales / Vice Kings / Westside Rollerz / Saints) - stays an SR1 body under the mix.
fn sr1_gang53(preset: &str) -> bool {
    crate::peds::gang_tag(preset).is_some() || preset.to_ascii_lowercase().starts_with("ts_")
}

fn native_anim() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // sr2peds42: SR2's own ambient clips are the default with SR2 bodies; _ANIM=sr1 = retargeted SR1 pose
    *ON.get_or_init(|| std::env::var("STILWATER_SR2PEDS41_ANIM").map_or(true, |v| !v.trim().eq_ignore_ascii_case("sr1")))
}

pub(crate) fn mirror() -> bool { // fem157: pub(crate)
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2PEDS41_MIRROR").map_or(true, |v| v.trim() != "0"))
}

fn lod_dists() -> [f32; 3] {
    static D: std::sync::OnceLock<[f32; 3]> = std::sync::OnceLock::new();
    *D.get_or_init(|| {
        let mut d = [15.0, 35.0, 70.0]; // GUESSED until the SR2 character LOD distances are known
        if let Ok(v) = std::env::var("STILWATER_SR2PEDS41_LOD") {
            for (i, x) in v.split(',').take(3).enumerate() {
                if let Ok(f) = x.trim().parse() { d[i] = f; }
            }
        }
        d
    })
}

/// One draw range of a CPU part.
#[derive(Clone, Debug)]
pub(crate) struct CpuDraw {
    pub first: u32,
    pub count: u32,
    pub texture: Option<String>,
    pub tint: [f32; 3],
    pub shade: EntityShade,
    pub alpha_cutoff: f32,
    /// sr2peds42: SR2 material draw (sr2tex42 sr2_assets) - textures/normal/spec; None = tint only.
    pub sr2: Option<crate::sr2_assets::Sr2Draw>,
}

/// A skinned mesh part; `SkinnedVertex::joints` are SR2 RIG bone indices (`sr2_main_rig`).
pub(crate) struct CpuPart {
    pub name: String,
    pub verts: Vec<SkinnedVertex>,
    pub indices: Vec<u32>,
    pub draws: Vec<CpuDraw>,
    /// sr2peds45: SR2 TEXCOORD1 per vertex (parallel to verts; empty = none). split_part packs it (sr2_pack_uv1).
    pub uv1: Vec<[f32; 2]>,
    /// chmat86e: SR2 decal UV sets per vertex (TEXCOORD2, TEXCOORD3 = bb-cloth2 Decal_Map_2 / _3; -8 = absent; empty = none).
    /// split_part packs ONE of them (TEXCOORD2 when a draw of the part has an active Decal_Map_2, e.g. an outfit logo,
    /// else TEXCOORD3) into the spare high bits of the packed weights (sr2_pack_uv3).
    pub uvd: Vec<[f32; 4]>,
}

/// sr2peds45: pack SR2 uv1 (cloth pattern mask UV set) into uploaded vertices. STILWATER_SR2PEDS45_UV1=0 = old (masks on uv0).
pub(crate) fn uv1_45_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(uv1_45_on_raw146); } uv1_45_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn uv1_45_on_raw146() -> bool {
    std::env::var("STILWATER_SR2PEDS45_UV1").map_or(true, |v| v.trim() != "0")
}

/// A decoded SR2 body: LOD 0 first.
pub(crate) struct CpuBody {
    pub name: String,
    pub lods: Vec<Vec<CpuPart>>,
    pub textures: Vec<std::sync::Arc<sr_render::TextureData>>, // sr2peds42: Arc (sr2_assets cache)
    /// Table spawn weight (sr2tbl41), 1 when unknown.
    pub weight: f32,
    /// Some(true) = female body (matched to female SR1 presets when known).
    pub female: Option<bool>,
    /// sr2peds43: (lower-case SR2 spawn category, day weight) of this body's preset.
    pub cats: Vec<(String, f32)>,
    /// sr2peds44: SR2 role team (Police / Brotherhood / Samedi / Ronin) - never an ambient pick.
    pub role: Option<&'static str>,
}

enum Msg {
    Rig(sr_anim::Rig),
    Body(Box<CpuBody>),
    /// SR2 ambient clips (male, female).
    Clips(Box<(sr_anim::sr2_pose::Sr2PedClips, sr_anim::sr2_pose::Sr2PedClips)>),
    Done,
}

pub(crate) struct GpuPart { // sr2peds43: pub(crate) for bike43
    pub(crate) model: GpuModel,
    /// SR2 rig bone of every palette slot.
    pub(crate) slots: Vec<u16>,
}

pub(crate) struct GpuBody {
    pub(crate) name: String,
    pub(crate) lods: Vec<Vec<GpuPart>>,
    weight: f32,
    female: Option<bool>,
    cats: Vec<(String, f32)>, // sr2peds43
    role: Option<&'static str>, // sr2peds44
    _tex: Vec<std::sync::Arc<sr_render::GpuTexture>>,
}

#[derive(Default)]
struct PedState {
    body: usize,
    lod: usize,
    /// Per part of the current LOD, its palette.
    pals: Vec<Vec<Mat4>>,
    seen: u64,
    player: Option<sr_anim::sr2_pose::Sr2Player>,
    /// npc152 CHASE152 (#278): shown body source (SR2 clips / SR1 pose), last skin, skin to fade from + seconds faded.
    nat152: Option<bool>,
    skin152: Vec<Mat4>,
    from152: Vec<Mat4>,
    fade152: f32,
    /// pedai53: root speed (m/s) of this body's SR2 run clip (0 = not on SR2 clips).
    run53: f32,
    /// pedai53: last locomotion playback rate (speed / clip root speed; 0 = idle / not native).
    rate53: f32,
}

/// pedai53: U4 STILWATER_PEDANIM53=0 = old SR2 clip pick (fleeing = sprint clip at any speed: a ped
/// fleeing at 3.6 m/s played gml1_bs_sprint, root 9.94 m/s, at 0.36x = slow motion).
pub(crate) fn pedanim53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PEDANIM53").map_or(true, |v| v.trim() != "0"))
}

/// pedai53: locomotion state whose clip root speed is nearest (log ratio) to `speed`, so the
/// playback rate speed/root stays near 1 (feet on the ground, natural cadence). Fleeing does
/// not force the sprint clip any more.
pub(crate) fn state53(set: &sr_anim::sr2_pose::Sr2PedClips, variant: usize, speed: f32) -> sr_anim::sr2_pose::Sr2PedState {
    use sr_anim::sr2_pose::Sr2PedState as S;
    if speed < 0.15 { return S::Idle; }
    let mut best = (S::Walk, f32::MAX);
    for s in [S::Walk, S::Run, S::Sprint] {
        let Some(c) = set.clips.get(&s).filter(|l| !l.is_empty()).map(|l| &l[variant % l.len()]) else { continue };
        if c.root_speed < 0.3 { continue; }
        let e = (speed / c.root_speed).ln().abs();
        if e < best.1 { best = (s, e); }
    }
    best.0
}

/// pedai53: SR2 walk variant whose root speed is near `cruise` (within 25 %, picked by hash `h`
/// among those; nearest if none) - a 1.1 m/s ped no longer plays a 0.52 m/s walk at 2x.
pub(crate) fn walk_variant53(set: &sr_anim::sr2_pose::Sr2PedClips, cruise: f32, h: u64) -> u8 {
    let Some(l) = set.clips.get(&sr_anim::sr2_pose::Sr2PedState::Walk).filter(|l| !l.is_empty()) else { return (h % 4) as u8 };
    let err = |i: usize| (cruise.max(0.3) / l[i].root_speed.max(0.3)).ln().abs();
    let ok: Vec<usize> = (0..l.len()).filter(|&i| err(i) < 0.223).collect();
    if ok.is_empty() { (0..l.len()).min_by(|a, b| err(*a).total_cmp(&err(*b))).unwrap_or(0) as u8 } else { ok[(h as usize) % ok.len()] as u8 }
}

/// sr2peds41: SR2 bodies and the per-member state.
#[derive(Default)]
pub(crate) struct Sr2Peds {
    started: bool,
    rx: Option<Receiver<Msg>>,
    rig2: Option<sr_anim::Rig>,
    bodies: Vec<GpuBody>,
    state: HashMap<u64, PedState>,
    /// SR1 rig key -> SR2 bone -> SR1 bone.
    maps: HashMap<u64, Vec<Option<usize>>>,
    frame: u64,
    log_t: f32,
    clips: Option<Box<(sr_anim::sr2_pose::Sr2PedClips, sr_anim::sr2_pose::Sr2PedClips)>>,
    native_n: usize,
    /// sr2peds43: current SR2 spawn category (lower case) from the SR1 district (peds.rs hook).
    category: Option<String>,
    /// sr2peds43: district loads (categories requested, receivers).
    district_req: std::collections::HashSet<String>,
    district_rx: Vec<Receiver<Msg>>,
    /// sr2peds44: police actors (mission::actors ids) drawn as SR2 role bodies: id -> state.
    actors44: HashMap<u64, PedState>,
}

fn rig_key(rig: &sr_anim::Rig) -> u64 {
    rig.bones.iter().fold(rig.bones.len() as u64, |h, b| h.wrapping_mul(0x100000001b3) ^ b.name_hash as u64)
}

fn mix(mut x: u64) -> u64 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51afd7ed558ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ceb9fe1a85ec53);
    x ^ (x >> 33)
}

/// cpu146 PEDTHR146: helper threads for the SR2 ped skinning (default 0 = old serial loop since job 15153; STILWATER_PEDTHR146=N = N helpers).
fn pedthr146_threads() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| match std::env::var("STILWATER_PEDTHR146").ok().and_then(|v| v.trim().parse::<usize>().ok()) {
        Some(n) => n.min(8),
        None => 0, // 15153 ABBA: threads made peds.a.sr2 WORSE (B1 0.98/1.38 -> 2.55/2.33 ms, one 5 s frame on B2) -> default OFF

    })
}

impl Sr2Peds {
    /// sr2peds43: SR1 district category (peds.rs crowd24_cat) -> SR2 category name used to pick
    /// bodies for NEW peds (same names in both games; aliases as sr2_tables::category_for_sr1).
    pub(crate) fn set_category(&mut self, sr1: Option<&str>) {
        // peds53 QA: STILWATER_QA_SR2CAT53=<SR1 category> forces the district name fed to the SR2 body sets
        let qa53 = std::env::var("STILWATER_QA_SR2CAT53").ok().filter(|v| !v.trim().is_empty());
        let sr1 = if qa53.is_some() { qa53.as_deref() } else { sr1 };
        let c = sr1.map(|c| match c.trim().to_ascii_lowercase().as_str() {
            "vk suburb" => "suburbs expansion".to_string(),
            "train yard" => "truck yard".to_string(),
            // peds53: no SR2 'Race Track'; SR1 Race Track's top group is 'Arena' (.30) and SR2 'Arena' has
            // 'City - Civilian - Arena' (.50) -> GUESSED nearest match (cx5 s53-district_variety53). =0 -> old.
            "race track" if district53_on() => "arena".to_string(),
            x => x.to_string(),
        });
        if c != self.category {
            log::info!("sr2peds43: district category {:?} -> {:?}", self.category, c);
            self.category = c;
        }
        // load this district's own characters once (after the start set; body cap _MAXTOTAL)
        if let Some(cat) = self.category.clone()
            && district_sets_on()
            && self.rx.is_none()
            && self.started
            && !self.district_req.contains(&cat)
            && self.bodies.iter().filter(|b| b.role.is_none()).count() < max_total() // sr2peds44: role bodies not counted
        {
            self.district_req.insert(cat.clone());
            let have: std::collections::HashSet<String> = self.bodies.iter().map(|b| b.name.split('#').next().unwrap_or("").to_ascii_lowercase()).collect();
            let (tx, rx) = channel();
            self.district_rx.push(rx);
            let n = district_chars();
            let _ = std::thread::Builder::new().name("sr2peds43d".into()).spawn(move || load_district(&cat, &have, n, |m| tx.send(m).is_ok()));
        }
    }

    #[allow(dead_code)]
    pub(crate) fn active(&self) -> bool {
        enabled() && self.rig2.is_some() && !self.bodies.is_empty()
    }

    /// Per frame, after `peds.rs` computed the SR1 palettes.
    pub(crate) fn update(&mut self, members: &[Member], presets: &[crate::entities::GpuChar], cam: Vec3, renderer: &mut Renderer, dt: f32) {
        frozen141(members, presets, cam, dt, None); // crowd141 #211 diag: SR1 palettes frozen > 2 s
        if !enabled() {
            return;
        }
        self.frame += 1;
        if !self.started {
            self.started = true;
            let (tx, rx) = channel();
            self.rx = Some(rx);
            let _ = std::thread::Builder::new().name("sr2peds41".into()).spawn(move || load_all(|m| tx.send(m).is_ok()));
        }
        self.receive(renderer);
        let Some(rig2) = self.rig2.as_ref() else { return };
        if self.bodies.is_empty() {
            return;
        }
        let lods = lod_dists();
        // cpu146 PEDTHR146: the per-ped SR2 skinning (clip sample + blend + palette per body part) runs on worker threads
        // (independent per ped; the same math in the same order per ped = the same matrices). Serial bookkeeping (state,
        // bone maps, frozen141 diag, write-back) stays on the main thread in member order. STILWATER_PEDTHR146=0 = old serial loop.
        if pedthr146_threads() > 0 {
        enum Work146<'a> { Native(sr_anim::sr2_pose::Sr2Player, bool, sr_anim::sr2_pose::Sr2PedState, f32), Retarget(u64, &'a sr_anim::Rig, &'a [Mat4]) }
        struct Job146<'a> { slots: Vec<&'a [u16]>, lod: usize, work: Work146<'a>, from152: Option<(Vec<Mat4>, f32)> }
        let mut jobs146: Vec<Job146> = Vec::with_capacity(members.len());
        let mut ms146: Vec<&Member> = Vec::with_capacity(members.len());
        let mut native_n = 0;
        for m in members {
            let Some(c) = presets.get(m.preset) else { continue };
            if m.palette.len() != c.ch.rig.bones.len() {
                continue;
            }
            let h = mix(m.id ^ 0x5352_3250_4544);
            // peds53: SR1 gang members keep SR1 bodies; police role members bypass the share (SR2 cops as before)
            let mix53 = pedmix53();
            if mix53 && sr1_gang53(&c.preset) {
                continue;
            }
            let cop53 = mix53 && roles44_on() && sr1_role(&c.preset).is_some_and(|r| r.0 == "Police");
            if !cop53 && (h & 0xFFFF) as f32 / 65535.0 >= share() {
                continue;
            }
            let female = sr1_female(&c.preset);
            let bodies = &self.bodies;
            let cat = self.category.as_deref();
            let st = self.state.entry(m.id).or_insert_with(|| PedState { body: pick_body(bodies, h >> 16, female, cat), ..Default::default() });
            // sr2peds44: SR1 gang / law preset -> SR2 role body of the stand-in team (STILWATER_SR2ROLES44=1)
            if roles44_on()
                && let Some((team, want)) = sr1_role(&c.preset)
                && bodies.get(st.body).is_none_or(|b| b.role != Some(team))
                && let Some(rb) = pick_role(bodies, team, want, female, h >> 16)
            {
                st.body = rb;
                st.player = None;
            }
            st.seen = self.frame;
            let body = &self.bodies[st.body.min(self.bodies.len() - 1)];
            let d = (m.walker.pos - cam).length();
            let lod = lods.iter().filter(|x| d > **x).count().min(body.lods.len().saturating_sub(1));
            let key = rig_key(&c.ch.rig);
            let _ = self.maps.entry(key).or_insert_with(|| { let m = bone_map(rig2, &c.ch.rig); log::info!("sr2peds41: SR1 rig {} bones ({}) -> SR2 {} bones, {} matched by name", c.ch.rig.bones.len(), c.preset, rig2.bones.len(), m.iter().flatten().count()); m });
            let body_female = body.female.or(female).unwrap_or(false);
            let held63 = hold63_on() && crate::grab36::held_id() == Some(m.id); // hold63: a grabbed hostage takes the grab pose (SR1 rig palette), not its SR2 ambient clip
            let native = if native_anim() && !held63 && m.dead.is_none() && !m.react.busy() && m.react.rag.is_none() { self.clips.as_deref() } else { None };
            let work146 = match native {
                Some(cl) => {
                    let set = if body_female { &cl.1 } else { &cl.0 };
                    let a53 = pedanim53_on(); // pedai53
                    let v53 = if a53 { walk_variant53(set, m.walker.cruise, h >> 40) } else { (h >> 40) as u8 % 4 };
                    let want = if a53 { state53(set, st.player.map_or(v53, |p| p.variant) as usize, m.walker.speed) } else { set.state_for_speed(m.walker.speed, m.walker.flee_from.is_some()) };
                    let pl = st.player.get_or_insert_with(|| sr_anim::sr2_pose::Sr2Player::new(want, v53, ((h >> 48) & 0xFF) as f32 / 255.0));
                    st.run53 = set.get(sr_anim::sr2_pose::Sr2PedState::Run, pl.variant as usize).map_or(0.0, |c| c.root_speed); // pedai53
                    st.rate53 = match want { sr_anim::sr2_pose::Sr2PedState::Idle | sr_anim::sr2_pose::Sr2PedState::React => 0.0, w => set.get(w, pl.variant as usize).map_or(0.0, |c| m.walker.speed / c.root_speed.max(0.05)) }; // pedai53
                    native_n += 1;
                    Work146::Native(*pl, body_female, want, m.walker.speed)
                }
                None => {
                    st.player = None;
                    st.run53 = 0.0; // pedai53 st.rate53 = 0.0;
                    Work146::Retarget(key, &c.ch.rig, &m.palette)
                }
            };
            // npc152 CHASE152: SR2 clip <-> SR1 reaction / punch pose switched in one frame (the body popped, the run started at a fixed
            // phase again after every punch) -> cross-fade the two skins over 0.15 s (GUESSED). Not into a ragdoll (root moves).
            let from152 = if crate::chase152::on() {
                let nat = matches!(work146, Work146::Native(..));
                if st.nat152.is_some_and(|o| o != nat) && m.react.rag.is_none() && m.dead.is_none() && !st.skin152.is_empty() { st.from152 = std::mem::take(&mut st.skin152); st.fade152 = 0.0; }
                st.nat152 = Some(nat);
                if st.from152.is_empty() { None } else {
                    st.fade152 += dt.clamp(0.0, 1.0 / 15.0) / 0.15;
                    if st.fade152 >= 1.0 || m.react.rag.is_some() { st.from152.clear(); None } else { Some((st.from152.clone(), st.fade152)) }
                }
            } else { None };
            jobs146.push(Job146 { slots: body.lods[lod].iter().map(|p| &p.slots[..]).collect(), lod, work: work146, from152 });
            ms146.push(m);
        }
        let (maps146, clips146, mir146, dtc146) = (&self.maps, self.clips.as_deref(), mirror(), dt.clamp(0.0, 1.0 / 15.0));
        let run146 = |j: &Job146| -> (Option<sr_anim::sr2_pose::Sr2Player>, Vec<Mat4>, Vec<Vec<Mat4>>) {
            let (pl, skin) = match &j.work {
                Work146::Native(pl, fem, want, speed) => {
                    let mut pl = *pl;
                    let skin = match clips146 { Some(cl) => pl.advance_palette(if *fem { &cl.1 } else { &cl.0 }, rig2, *want, *speed, dtc146, mir146), None => Vec::new() };
                    (Some(pl), skin)
                }
                Work146::Retarget(key, rig1, pal1) => (None, maps146.get(key).map_or_else(Vec::new, |map| retarget(rig1, pal1, rig2, map, mir146))),
            };
            let mut skin = skin;
            if let Some((f, w)) = &j.from152 && f.len() == skin.len() { let w = w * w * (3.0 - 2.0 * w); for (a, b) in skin.iter_mut().zip(f) { *a = *b * (1.0 - w) + *a * w; } } // npc152
            let pals = j.slots.iter().map(|sl| sl.iter().map(|&b| skin.get(b as usize).copied().unwrap_or(Mat4::IDENTITY)).collect()).collect();
            (pl, skin, pals)
        };
        let mut outs146: Vec<Option<(Option<sr_anim::sr2_pose::Sr2Player>, Vec<Mat4>, Vec<Vec<Mat4>>)>> = (0..jobs146.len()).map(|_| None).collect();
        let nt146 = (pedthr146_threads() + 1).min(jobs146.len() / 4).max(1);
        if nt146 <= 1 {
            for (o, j) in outs146.iter_mut().zip(&jobs146) { *o = Some(run146(j)); }
        } else {
            let per = jobs146.len().div_ceil(nt146);
            let run146 = &run146;
            std::thread::scope(|sc| {
                let mut it = outs146.chunks_mut(per).zip(jobs146.chunks(per));
                let first = it.next();
                for (oc, jc) in it { sc.spawn(move || for (o, j) in oc.iter_mut().zip(jc) { *o = Some(run146(j)); }); }
                if let Some((oc, jc)) = first { for (o, j) in oc.iter_mut().zip(jc) { *o = Some(run146(j)); } }
            });
        }
        for ((m, j), o) in ms146.iter().zip(&jobs146).zip(outs146) {
            let Some((pl, skin, pals)) = o else { continue };
            frozen141(std::slice::from_ref(*m), presets, cam, dt, Some((&skin[..], matches!(j.work, Work146::Native(..)), j.lod))); // crowd141 #211 diag
            if let Some(st) = self.state.get_mut(&m.id) { if pl.is_some() { st.player = pl; } st.lod = j.lod; st.pals = pals; if crate::chase152::on() { st.skin152 = skin; } /* npc152 */ }
        }
        self.native_n = native_n;
        } else { // cpu146 PEDTHR146=0: old serial loop
        let mut native_n = 0;
        for m in members {
            let Some(c) = presets.get(m.preset) else { continue };
            if m.palette.len() != c.ch.rig.bones.len() {
                continue;
            }
            let h = mix(m.id ^ 0x5352_3250_4544);
            // peds53: SR1 gang members keep SR1 bodies; police role members bypass the share (SR2 cops as before)
            let mix53 = pedmix53();
            if mix53 && sr1_gang53(&c.preset) {
                continue;
            }
            let cop53 = mix53 && roles44_on() && sr1_role(&c.preset).is_some_and(|r| r.0 == "Police");
            if !cop53 && (h & 0xFFFF) as f32 / 65535.0 >= share() {
                continue;
            }
            let female = sr1_female(&c.preset);
            let bodies = &self.bodies;
            let cat = self.category.as_deref();
            let st = self.state.entry(m.id).or_insert_with(|| PedState { body: pick_body(bodies, h >> 16, female, cat), ..Default::default() });
            // sr2peds44: SR1 gang / law preset -> SR2 role body of the stand-in team (STILWATER_SR2ROLES44=1)
            if roles44_on()
                && let Some((team, want)) = sr1_role(&c.preset)
                && bodies.get(st.body).is_none_or(|b| b.role != Some(team))
                && let Some(rb) = pick_role(bodies, team, want, female, h >> 16)
            {
                st.body = rb;
                st.player = None;
            }
            st.seen = self.frame;
            let body = &self.bodies[st.body.min(self.bodies.len() - 1)];
            let d = (m.walker.pos - cam).length();
            let lod = lods.iter().filter(|x| d > **x).count().min(body.lods.len().saturating_sub(1));
            let key = rig_key(&c.ch.rig);
            let map = self.maps.entry(key).or_insert_with(|| { let m = bone_map(rig2, &c.ch.rig); log::info!("sr2peds41: SR1 rig {} bones ({}) -> SR2 {} bones, {} matched by name", c.ch.rig.bones.len(), c.preset, rig2.bones.len(), m.iter().flatten().count()); m });
            let body_female = body.female.or(female).unwrap_or(false);
            let held63 = hold63_on() && crate::grab36::held_id() == Some(m.id); // hold63: a grabbed hostage takes the grab pose (SR1 rig palette), not its SR2 ambient clip
            let native = if native_anim() && !held63 && m.dead.is_none() && !m.react.busy() && m.react.rag.is_none() { self.clips.as_deref() } else { None };
            let skin = match native {
                Some(cl) => {
                    let set = if body_female { &cl.1 } else { &cl.0 };
                    let a53 = pedanim53_on(); // pedai53
                    let v53 = if a53 { walk_variant53(set, m.walker.cruise, h >> 40) } else { (h >> 40) as u8 % 4 };
                    let want = if a53 { state53(set, st.player.map_or(v53, |p| p.variant) as usize, m.walker.speed) } else { set.state_for_speed(m.walker.speed, m.walker.flee_from.is_some()) };
                    let pl = st.player.get_or_insert_with(|| sr_anim::sr2_pose::Sr2Player::new(want, v53, ((h >> 48) & 0xFF) as f32 / 255.0));
                    st.run53 = set.get(sr_anim::sr2_pose::Sr2PedState::Run, pl.variant as usize).map_or(0.0, |c| c.root_speed); // pedai53
                    st.rate53 = match want { sr_anim::sr2_pose::Sr2PedState::Idle | sr_anim::sr2_pose::Sr2PedState::React => 0.0, w => set.get(w, pl.variant as usize).map_or(0.0, |c| m.walker.speed / c.root_speed.max(0.05)) }; // pedai53
                    native_n += 1;
                    pl.advance_palette(set, rig2, want, m.walker.speed, dt.clamp(0.0, 1.0 / 15.0), mirror())
                }
                None => {
                    st.player = None;
                    st.run53 = 0.0; // pedai53 st.rate53 = 0.0;
                    retarget(&c.ch.rig, &m.palette, rig2, map, mirror())
                }
            };
            frozen141(std::slice::from_ref(m), presets, cam, dt, Some((&skin[..], native.is_some(), lod))); // crowd141 #211 diag
            st.lod = lod;
            st.pals.clear();
            for p in &body.lods[lod] {
                st.pals.push(p.slots.iter().map(|&b| skin.get(b as usize).copied().unwrap_or(Mat4::IDENTITY)).collect());
            }
        }
        self.native_n = native_n;
        } // cpu146 PEDTHR146
        let f = self.frame;
        self.state.retain(|_, s| f.saturating_sub(s.seen) < 120);
        self.log_t += dt;
        if self.log_t >= 5.0 {
            self.log_t = 0.0;
            let mut per: Vec<usize> = vec![0; self.bodies.len()];
            for s in self.state.values() { if let Some(x) = per.get_mut(s.body) { *x += 1; } }
            let names: Vec<String> = self.bodies.iter().zip(&per).map(|(b, n)| format!("{}={n}", b.name)).collect();
            let gang53 = self.state.values().filter(|s| self.bodies.get(s.body).is_some_and(|b| b.role.is_some_and(|r| SR2_GANG_TEAMS53.contains(&r)) || sr2_gang_char53(&b.name))).count();
            let cops53 = self.state.values().filter(|s| self.bodies.get(s.body).is_some_and(|b| b.role == Some("Police"))).count();
            let sr1g53 = members.iter().filter(|m| presets.get(m.preset).is_some_and(|c| sr1_gang53(&c.preset))).count();
            log::info!("peds53 MIX: members {} SR1 {} (SR1 gang {sr1g53}) SR2 {} (SR2 civil {} SR2 police {} SR2 GANG {gang53}) pedmix53={} share={:.2}", members.len(), members.len().saturating_sub(self.state.len()), self.state.len(), self.state.len() - gang53 - cops53, cops53, pedmix53(), share());
            log::info!("sr2peds41 LIVE: {} SR2 peds of {} members ({} on SR2 clips), {} bodies [{}]", self.state.len(), members.len(), self.native_n, self.bodies.len(), names.join(" "));
        }
    }

    /// npc152 QA: 'source,state,phase' of the shown SR2 body (None = SR1 body).
    pub(crate) fn dbg152(&self, id: u64) -> Option<String> {
        let s = self.state.get(&id).filter(|s| self.frame.saturating_sub(s.seen) < 2)?;
        Some(s.player.map_or_else(|| "sr2sr1pose,-,0".to_string(), |p| format!("sr2,{:?},{:.3}", p.state, p.phase)))
    }

    /// pedai53: U4 - root speed of the SR2 run clip this member plays (None = SR1 clips).
    pub(crate) fn rate53(&self, id: u64) -> Option<f32> {
        self.state.get(&id).map(|s| s.rate53).filter(|v| *v > 0.0)
    }

    /// pedai53: U4 - root speed of the SR2 run clip this member plays (None = SR1 clips).
    pub(crate) fn run_speed53(&self, id: u64) -> Option<f32> {
        self.state.get(&id).map(|s| s.run53).filter(|v| *v > 0.3)
    }

    fn receive(&mut self, renderer: &mut Renderer) {
        // sr2peds43: district bodies, one per frame
        if self.rx.is_none() {
            let (mut b, mut i) = (None, 0);
            while i < self.district_rx.len() && b.is_none() {
                match self.district_rx[i].try_recv() {
                    Ok(Msg::Body(x)) => b = Some(x),
                    Ok(_) | Err(std::sync::mpsc::TryRecvError::Empty) => i += 1,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => { self.district_rx.remove(i); }
                }
            }
            if let Some(x) = b && let Some(g) = upload_body(renderer, *x) {
                log::info!("sr2peds43: district body {} uploaded ({} bodies)", g.name, self.bodies.len() + 1);
                self.bodies.push(g);
            }
        }
        let Some(rx) = self.rx.as_ref() else { return };
        // one body per frame (upload cost)
        loop {
            match rx.try_recv() {
                Ok(Msg::Rig(r)) => { log::info!("sr2peds41: SR2 rig {} bones", r.bones.len()); self.rig2 = Some(r); }
                Ok(Msg::Clips(c)) => { log::info!("sr2peds41: SR2 ambient clips male {:?} female {:?}", c.0.clips.iter().map(|(k, v)| (*k, v.len())).collect::<Vec<_>>(), c.1.clips.iter().map(|(k, v)| (*k, v.len())).collect::<Vec<_>>()); self.clips = Some(c); }
                Ok(Msg::Body(b)) => { if let Some(g) = upload_body(renderer, *b) { self.bodies.push(g); } break; }
                Ok(Msg::Done) | Err(std::sync::mpsc::TryRecvError::Disconnected) => { log::info!("sr2peds41: loader done, {} bodies", self.bodies.len()); self.rx = None; break; }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
            }
        }
    }

    /// sr2peds44: police actors (mission::actors) -> SR2 Police role bodies, SR1 pose retargeted
    /// (`it` = (actor id, SR1 preset, SR1 rig, SR1 palette, position)). Call once per frame before `push_actor`.
    pub(crate) fn update_actors<'r>(&mut self, it: impl Iterator<Item = (u64, &'r str, &'r sr_anim::Rig, &'r [Mat4], Vec3)>, cam: Vec3) {
        if !enabled() || !roles44_on() {
            return;
        }
        let Some(rig2) = self.rig2.as_ref() else { return };
        let lods = lod_dists();
        let f = self.frame;
        for (id, preset, rig1, pal1, pos) in it {
            if pal1.len() != rig1.bones.len() { continue; }
            let Some((team, want)) = sr1_role(preset) else { continue };
            if pedmix53() && SR2_GANG_TEAMS53.contains(&team) { continue; } // peds53: no SR2 gang bodies
            let h = mix(id ^ 0x5352_3250_4f4c);
            let Some(rb) = pick_role(&self.bodies, team, want, sr1_female(preset), h >> 16) else { continue };
            let body = &self.bodies[rb];
            let key = rig_key(rig1);
            let map = self.maps.entry(key).or_insert_with(|| bone_map(rig2, rig1));
            let skin = retarget(rig1, pal1, rig2, map, mirror());
            let lod = lods.iter().filter(|x| (pos - cam).length() > **x).count().min(body.lods.len().saturating_sub(1));
            let st = self.actors44.entry(id).or_default();
            st.body = rb;
            st.lod = lod;
            st.seen = f;
            st.pals.clear();
            for p in &body.lods[lod] {
                st.pals.push(p.slots.iter().map(|&b| skin.get(b as usize).copied().unwrap_or(Mat4::IDENTITY)).collect());
            }
        }
        self.actors44.retain(|_, s| s.seen == f);
        if f % 300 == 0 && !self.actors44.is_empty() {
            let names: Vec<&str> = self.actors44.values().map(|s| self.bodies[s.body].name.as_str()).collect();
            log::info!("sr2peds44 roles LIVE: {} police actors in SR2 bodies {names:?}", names.len());
        }
    }

    /// sr2peds44: instances of police actor `id` in its SR2 role body; false = draw the SR1 preset.
    pub(crate) fn push_actor<'a>(&'a self, id: u64, transform: Mat4, out: &mut Vec<EntityInstance<'a>>) -> bool {
        let Some(st) = self.actors44.get(&id) else { return false };
        let Some(parts) = self.bodies.get(st.body).and_then(|b| b.lods.get(st.lod)) else { return false };
        if st.pals.len() != parts.len() { return false; }
        for (p, pal) in parts.iter().zip(&st.pals) {
            out.push(EntityInstance { model: &p.model, transform, palette: Some(pal), paint: [1.0; 3] });
        }
        true
    }

    /// Instances of member `m` in its SR2 body; false = draw the SR1 preset.
    pub(crate) fn push<'a>(&'a self, m: &Member, transform: Mat4, paint: [f32; 3], out: &mut Vec<EntityInstance<'a>>) -> bool {
        if !enabled() {
            return false;
        }
        let Some(st) = self.state.get(&m.id) else { return false };
        let Some(body) = self.bodies.get(st.body) else { return false };
        let Some(parts) = body.lods.get(st.lod) else { return false };
        if st.pals.len() != parts.len() {
            return false;
        }
        for (p, pal) in parts.iter().zip(&st.pals) {
            out.push(EntityInstance { model: &p.model, transform, palette: Some(pal), paint });
        }
        true
    }
}

/// GUESSED: SR1 preset names carry _F_ / _M_ (e.g. PD_X_F_Young-01).
fn sr1_female(preset: &str) -> Option<bool> {
    let p = preset.to_ascii_uppercase();
    if p.contains("_F_") { Some(true) } else if p.contains("_M_") { Some(false) } else { None }
}

/// sr2peds43: weighted by the body's weight in `cat` (district set) when any body has one, else
/// by its Default Spawn weight.
fn pick_body(bodies: &[GpuBody], h: u64, female: Option<bool>, cat: Option<&str>) -> usize {
    let cw = |b: &GpuBody, c: &str| b.cats.iter().find(|(n, _)| n == c).map_or(0.0, |x| x.1);
    let cat = cat.filter(|c| bodies.iter().any(|b| cw(b, c) > 0.0));
    let w = |b: &GpuBody| match cat { Some(c) => cw(b, c), None => b.weight };
    let ok = |b: &GpuBody| b.role.is_none() && (female.is_none() || b.female.is_none() || b.female == female) && w(b) > 0.0;
    let total: f32 = bodies.iter().filter(|b| ok(b)).map(|b| w(b).max(0.0)).sum();
    if total <= 0.0 {
        // peds53: fallback never lands on a role (cop/gang) body when an ambient one exists
        let amb: Vec<usize> = (0..bodies.len()).filter(|&i| bodies[i].role.is_none()).collect();
        if pedmix53() && !amb.is_empty() { return amb[(h as usize) % amb.len()]; }
        return (h as usize) % bodies.len().max(1);
    }
    let mut r = (h & 0xFF_FFFF) as f32 / 16_777_215.0 * total;
    for (i, b) in bodies.iter().enumerate() {
        if !ok(b) { continue; }
        r -= w(b).max(0.0);
        if r <= 0.0 { return i; }
    }
    bodies.len() - 1
}

/// SR2 bone -> SR1 bone with the same name hash.
pub(crate) fn bone_map(rig2: &sr_anim::Rig, rig1: &sr_anim::Rig) -> Vec<Option<usize>> {
    rig2.bones.iter().map(|b| rig1.bones.iter().position(|x| x.name_hash == b.name_hash)).collect()
}

/// SR1 mesh palette -> SR2 mesh palette (one matrix per SR2 rig bone).
/// Both rigs have translation-only bind poses, so a bone's global rotation copies over and its
/// position follows from the SR2 parent and the SR2 bind offset (keeps SR2 proportions).
/// Root and its direct children take the SR1 position (hip bob / root motion).
pub(crate) fn retarget(rig1: &sr_anim::Rig, pal1: &[Mat4], rig2: &sr_anim::Rig, map: &[Option<usize>], mirror2: bool) -> Vec<Mat4> {
    let s = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    // SR1 rig-space globals (inverse of mesh_skinning_matrices).
    let g1: Vec<(Quat, Vec3)> = pal1
        .iter()
        .zip(&rig1.bones)
        .map(|(p, b)| {
            let g = s * *p * s * Mat4::from_translation(-b.inv_bind_translation);
            let (_, r, t) = g.to_scale_rotation_translation();
            (r, t)
        })
        .collect();
    let n = rig2.bones.len();
    let mut rot = vec![Quat::IDENTITY; n];
    let mut pos = vec![Vec3::ZERO; n];
    let mut done = vec![false; n];
    // parents may come after children in a rig: resolve with a small fixed-point loop
    for _ in 0..4 {
        let mut all = true;
        for i in 0..n {
            if done[i] { continue; }
            let b = &rig2.bones[i];
            let m = map.get(i).copied().flatten().and_then(|j| g1.get(j).copied());
            match b.parent {
                None => {
                    let (r, t) = m.unwrap_or((Quat::IDENTITY, -b.inv_bind_translation));
                    rot[i] = r;
                    pos[i] = t;
                    done[i] = true;
                }
                Some(p) if p < n && done[p] => {
                    let root_child = rig2.bones[p].parent.is_none();
                    rot[i] = m.map_or(rot[p], |x| x.0);
                    pos[i] = match m {
                        Some((_, t)) if root_child => t,
                        _ => pos[p] + rot[p] * b.local_offset,
                    };
                    done[i] = true;
                }
                Some(p) if p >= n => { done[i] = true; }
                _ => all = false,
            }
        }
        if all { break; }
    }
    (0..n)
        .map(|i| {
            let k = Mat4::from_rotation_translation(rot[i], pos[i]) * Mat4::from_translation(rig2.bones[i].inv_bind_translation);
            if mirror2 { s * k * s } else { k }
        })
        .collect()
}

/// Split a part into chunks of at most `MAX_BONES` palette slots (triangle granularity).
// cpu146 PRESPLIT146 (load hitch: upload_body cost 15-27 ms per frame for ~1 s at start and on every district body load,
// 60 % of it split_part = pure CPU): the ambient SR2 body loaders (load_all / load_role_bodies / load_district) run
// split_part on their own thread before sending the body; upload_body takes the result (same function, same input =
// same chunks) and only uploads. Key = the part's vertex / index buffers (address + length) + a sampled content hash.
// STILWATER_PRESPLIT146=0 = old (split on the main thread).
type Split146 = Vec<(Vec<SkinnedVertex>, Vec<u32>, Vec<CpuDraw>, Vec<u16>)>;
static SPLITS146: std::sync::Mutex<Vec<((usize, usize, usize, usize, u64), Split146)>> = std::sync::Mutex::new(Vec::new());
fn presplit146_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PRESPLIT146").map_or(true, |v| v.trim() != "0"))
}
fn split_key146(p: &CpuPart) -> (usize, usize, usize, usize, u64) {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: &[u8]| { for &x in b { h = (h ^ x as u64).wrapping_mul(0x100_0000_01b3); } };
    let vb: &[u8] = bytemuck::cast_slice(&p.verts);
    let vs = std::mem::size_of::<SkinnedVertex>().max(1);
    let nv = p.verts.len();
    for k in 0..nv.min(32) { let i = k * nv / nv.min(32).max(1); eat(&vb[i * vs..(i + 1) * vs]); }
    let ni = p.indices.len();
    for k in 0..ni.min(64) { let i = k * ni / ni.min(64).max(1); eat(&p.indices[i].to_le_bytes()); }
    eat(&(p.draws.len() as u64).to_le_bytes());
    (p.verts.as_ptr() as usize, nv, p.indices.as_ptr() as usize, ni, h)
}
fn presplit146(b: &CpuBody) {
    if !presplit146_on() { return; }
    let mut done = Vec::new();
    for parts in &b.lods { for p in parts { done.push((split_key146(p), split_part(p, sr_render::MAX_BONES))); } }
    if let Ok(mut g) = SPLITS146.lock() { if g.len() > 1024 { g.clear(); } g.extend(done); }
}
fn take_split146(p: &CpuPart) -> Option<Split146> {
    if !presplit146_on() { return None; }
    let k = split_key146(p);
    let mut g = SPLITS146.lock().ok()?;
    let i = g.iter().position(|e| e.0 == k)?;
    Some(g.swap_remove(i).1)
}
fn forget_split146(b: &CpuBody) {
    if !presplit146_on() { return; }
    let keys: Vec<_> = b.lods.iter().flatten().map(split_key146).collect();
    if let Ok(mut g) = SPLITS146.lock() { g.retain(|e| !keys.contains(&e.0)); }
}

pub(crate) fn split_part(p: &CpuPart, max: usize) -> Vec<(Vec<SkinnedVertex>, Vec<u32>, Vec<CpuDraw>, Vec<u16>)> {
    struct Chunk { verts: Vec<SkinnedVertex>, idx: Vec<u32>, draws: Vec<CpuDraw>, slots: Vec<u16>, remap: HashMap<u32, u32> }
    let mut chunks: Vec<Chunk> = Vec::new();
    // chmat86e: pack TEXCOORD2 when the part draws an active Decal_Map_2 (outfit logo), else TEXCOORD3
    let use_uv2 = p.draws.iter().any(|d| d.sr2.as_ref().is_some_and(|s| s.decal2.is_some() && s.chmat86[1][3] > 0.0));
    let bones_of = |v: &SkinnedVertex| -> Vec<u16> {
        (0..4).filter(|k| v.weights[*k] > 0.0).map(|k| v.joints[k] as u16).collect()
    };
    for d in &p.draws {
        let end = (d.first + d.count).min(p.indices.len() as u32) as usize;
        let mut t = d.first as usize;
        while t + 3 <= end {
            let tri = [p.indices[t], p.indices[t + 1], p.indices[t + 2]];
            t += 3;
            if tri.iter().any(|&i| i as usize >= p.verts.len()) { continue; }
            let mut need: Vec<u16> = tri.iter().flat_map(|&i| bones_of(&p.verts[i as usize])).collect();
            need.sort();
            need.dedup();
            let fits = |c: &Chunk| need.iter().filter(|b| !c.slots.contains(b)).count() + c.slots.len() <= max;
            let ci = match chunks.iter().rposition(|c| fits(c)) {
                Some(ci) => ci,
                None => { chunks.push(Chunk { verts: Vec::new(), idx: Vec::new(), draws: Vec::new(), slots: Vec::new(), remap: HashMap::new() }); chunks.len() - 1 }
            };
            let c = &mut chunks[ci];
            for b in &need { if !c.slots.contains(b) { c.slots.push(*b); } }
            // draw range in this chunk (same material as the last one = extend)
            let same = c.draws.last().is_some_and(|l| l.first + l.count == c.idx.len() as u32 && l.texture == d.texture && l.tint == d.tint && l.sr2 == d.sr2); // sr2peds44: + same SR2 material (pattern colours)
            if !same {
                c.draws.push(CpuDraw { first: c.idx.len() as u32, count: 0, ..d.clone() });
            }
            for &i in &tri {
                let ni = match c.remap.get(&i) {
                    Some(&n) => n,
                    None => {
                        let mut v = p.verts[i as usize];
                        for k in 0..4 {
                            v.joints[k] = if v.weights[k] > 0.0 { c.slots.iter().position(|s| *s == v.joints[k] as u16).unwrap_or(0) as u8 } else { 0 };
                        }
                        // sr2peds45: uv1 packed after the joint remap (joints < 64), right before upload
                        if let Some(u) = p.uv1.get(i as usize).filter(|_| uv1_45_on()) {
                            sr_render::entity::sr2_pack_uv1(&mut v.joints, &mut v.weights, *u);
                            // chmat86e: decal UV set (Decal_Map_3) in the spare high bits
                            if let Some(d) = p.uvd.get(i as usize).filter(|_| crate::sr2_assets::chmat86_on()) { sr_render::entity::sr2_pack_uv3(&mut v.joints, &mut v.weights, if use_uv2 { [d[0], d[1]] } else { [d[2], d[3]] }); }
                        }
                        c.verts.push(v);
                        let n = (c.verts.len() - 1) as u32;
                        c.remap.insert(i, n);
                        n
                    }
                };
                c.idx.push(ni);
            }
            if let Some(l) = c.draws.last_mut() { l.count += 3; }
        }
    }
    chunks.into_iter().map(|c| (c.verts, c.idx, c.draws, c.slots)).collect()
}

pub(crate) fn upload_body(renderer: &mut Renderer, b: CpuBody) -> Option<GpuBody> {
    let tq146 = std::time::Instant::now(); // cpu146 diag
    crate::sr2_assets::ensure_gpu_data(renderer, &b.textures); // sr2peds42: shared cache, kept alive there
    crate::perf15::sub("sr2p.tex", tq146.elapsed().as_secs_f32() * 1000.0); // cpu146 diag
    let (mut split146, mut up146) = (0.0f32, 0.0f32); // cpu146 diag
    let tex: Vec<std::sync::Arc<sr_render::GpuTexture>> = Vec::new();
    let mut lods = Vec::new();
    for (li, parts) in b.lods.iter().enumerate() {
        let mut out = Vec::new();
        for p in parts {
            let ts146 = std::time::Instant::now(); // cpu146 diag
            let sp146 = take_split146(p).unwrap_or_else(|| split_part(p, sr_render::MAX_BONES)); // cpu146 PRESPLIT146: done on the loader thread
            split146 += ts146.elapsed().as_secs_f32() * 1000.0; // cpu146 diag
            for (k, (verts, idx, draws, slots)) in sp146.into_iter().enumerate() {
                let draws: Vec<EntityDraw> = draws
                    .iter()
                    .map(|d| match d.sr2.as_ref().and_then(|s| crate::sr2_assets::entity_draw(s, d.first, d.count)) {
                        // sr2peds43: tint = Sr2Draw.tint (+ variant colour, mesh_to_lods)
                        // sr2peds44: pattern draws keep entity_draw's channel colour in e.tint
                        Some(mut e) => { if !(pat44_on() && e.car < -0.5) { e.tint = d.tint; } e }
                        None => EntityDraw { first: d.first, count: d.count, shade: d.shade, texture: d.texture.clone(), tint: d.tint, alpha_cutoff: d.alpha_cutoff, ..Default::default() },
                    })
                    .collect();
                if li == 0 && k == 0 {
                    // sr2peds44: log pattern draws + their channel colours (sRGB)
                    for e in draws.iter().filter(|e| e.car < -0.5) {
                        log::info!("sr2peds44 pat {}: B={:.2?} G={:.2?} R={:.2?}", b.name, e.tint, &e.car_refl[..3], &e.car_spec[..3]);
                    }
                }
                let name = format!("sr2peds41:{}:{}:{li}:{k}", b.name, p.name);
                let tu146 = std::time::Instant::now(); // cpu146 diag
                if let Some(model) = renderer.upload_skinned(&name, bytemuck::cast_slice(&verts), &idx, &draws) {
                    out.push(GpuPart { model, slots });
                }
                up146 += tu146.elapsed().as_secs_f32() * 1000.0; // cpu146 diag
            }
        }
        if out.is_empty() { break; }
        lods.push(out);
    }
    crate::perf15::sub("sr2p.split", split146); crate::perf15::sub("sr2p.up", up146); // cpu146 diag
    forget_split146(&b); // cpu146 PRESPLIT146: drop splits of parts that were not uploaded
    if lods.is_empty() {
        log::warn!("sr2peds41: {}: nothing to draw", b.name);
        return None;
    }
    log::info!("sr2peds41: uploaded {} ({} LODs, {} chunks LOD0)", b.name, lods.len(), lods[0].len());
    Some(GpuBody { name: b.name, lods, weight: b.weight, female: b.female, cats: b.cats, role: b.role, _tex: tex })
}

// ------------------------------------------------------------------ loading (background thread)

/// The SR2 main rig: the install's anims.vpp_pc, else the extracted copy in _engine_scratch.
pub(crate) fn load_rig2() -> Option<sr_anim::Rig> {
    // inst53: retail keeps sr2_main_rig.rig_pc in meshes.vpp_pc (asset index s41: 'sr2_main_rig.rig_pc meshes.vpp_pc 8274');
    // the anims.vpp_pc lookup never hit, so a fresh install (no _engine_scratch) had no SR2 rig -> no SR2 peds/player/riders.
    if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() {
        for vpp in ["meshes.vpp_pc", "anims.vpp_pc"] {
            if let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join(vpp))
                && let Some(e) = v.find("sr2_main_rig.rig_pc")
                && let Ok(d) = v.read(e)
                && let Ok(r) = sr_anim::sr2_anim::parse_sr2_rig(&d)
            {
                log::info!("sr2peds41: SR2 rig from install {vpp} ({} bones)", r.bones.len()); // inst53
                return Some(r);
            }
        }
    }
    let mut roots: Vec<std::path::PathBuf> = vec!["../_engine_scratch".into(), "_engine_scratch".into()];
    if let Ok(exe) = std::env::current_exe() {
        for up in exe.ancestors().skip(1).take(5) { roots.push(up.join("_engine_scratch")); }
    }
    for r in roots {
        if let Ok(d) = std::fs::read(r.join("s37/sr2/sr2_main_rig.rig_pc"))
            && let Ok(rig) = sr_anim::sr2_anim::parse_sr2_rig(&d)
        {
            return Some(rig);
        }
    }
    None
}

fn load_all(mut send: impl FnMut(Msg) -> bool) {
    let t = std::time::Instant::now();
    let Some(rig) = load_rig2() else {
        log::warn!("sr2peds41: SR2 rig not found (SR2 install / _engine_scratch/s37/sr2) - SR1 peds");
        let _ = send(Msg::Done);
        return;
    };
    let stub_only = std::env::var("STILWATER_SR2PEDS41_STUB").is_ok_and(|v| v.trim() == "1");
    let mut bodies: Vec<CpuBody> = Vec::new();
    if !stub_only {
        bodies = load_real_bodies(&rig);
    }
    if bodies.is_empty() {
        log::info!("sr2peds41: STUB mannequins (no SR2 character meshes yet)");
        for (k, tint) in [[0.9, 0.3, 0.2], [0.2, 0.6, 0.9], [0.3, 0.8, 0.3], [0.9, 0.8, 0.2]].into_iter().enumerate() {
            bodies.push(stub_body(&rig, &format!("stub{k}"), tint));
        }
    }
    if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install()
        && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc"))
    {
        let mut get = |n: &str| v.find(&format!("{n}.anim_pc")).and_then(|e| v.read(e).ok());
        let male = sr_anim::sr2_pose::Sr2PedClips::load(&rig, false, &mut get);
        let female = sr_anim::sr2_pose::Sr2PedClips::load(&rig, true, &mut get);
        if !send(Msg::Clips(Box::new((male, female)))) { return; }
    } else {
        log::warn!("sr2peds41: SR2 anims.vpp_pc not found - SR1 poses only");
    }
    if !send(Msg::Rig(rig)) { return; }
    for b in bodies {
        presplit146(&b); // cpu146 PRESPLIT146
        if !send(Msg::Body(Box::new(b))) { return; }
    }
    if roles44_on() && !stub_only {
        for b in load_role_bodies() {
            presplit146(&b); // cpu146 PRESPLIT146
            if !send(Msg::Body(Box::new(b))) { return; }
        }
    }
    log::info!("sr2peds41: loader {:.1}s", t.elapsed().as_secs_f32());
    let _ = send(Msg::Done);
}

fn max_bodies() -> usize {
    std::env::var("STILWATER_SR2PEDS41_N").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(if variety47() { 18 } else { 12 }) // sr2peds47
}

/// sr2peds47: more outfit bodies per character (ambient 3 instead of 2 within 18 instead of 12 bodies;
/// each gang role character 2 instead of 1) - every body = its own retail variant + colour-scheme roll.
/// STILWATER_SR2PEDS47_VARIETY=0 = old counts.
fn variety47() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2PEDS47_VARIETY").map_or(true, |v| v.trim() != "0"))
}

/// sr2peds43: body cap incl. district loads (_MAXTOTAL, default 36) / characters per district (_DCHARS, 3).
fn max_total() -> usize { if crate::envc146::on() { static C146: std::sync::OnceLock<usize> = std::sync::OnceLock::new(); return *C146.get_or_init(max_total_raw146); } max_total_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn max_total_raw146() -> usize {
    std::env::var("STILWATER_SR2PEDS43_MAXTOTAL").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(36)
}
fn district_chars() -> usize { if crate::envc146::on() { static C146: std::sync::OnceLock<usize> = std::sync::OnceLock::new(); return *C146.get_or_init(district_chars_raw146); } district_chars_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn district_chars_raw146() -> usize {
    std::env::var("STILWATER_SR2PEDS43_DCHARS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(3)
}

/// sr2peds43: STILWATER_SR2PEDS43_DISTRICTS=0 -> Default Spawn set only (s42 behaviour).
fn district_sets_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(district_sets_on_raw146); } district_sets_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn district_sets_on_raw146() -> bool {
    std::env::var("STILWATER_SR2PEDS43_DISTRICTS").map_or(true, |v| v.trim() != "0")
}

/// Real SR2 NPC bodies: sr2tbl41 ambient set (Default Spawn, day; weights GUESSED by sr2tbl41),
/// meshes via `decode_mesh` (sr2chr41 reader), textures via sr2tex41.
fn load_real_bodies(_rig: &sr_anim::Rig) -> Vec<CpuBody> {
    use sr_formats::sr2_tables::{SR2_DEFAULT_CATEGORY, Sr2Install, Sr2Tables};
    let Some(inst) = Sr2Install::find_default() else { log::warn!("sr2peds41: no SR2 install"); return Vec::new() };
    let t = match Sr2Tables::load(&inst) {
        Ok(t) => t,
        Err(e) => { log::warn!("sr2peds41: SR2 tables: {e}"); return Vec::new(); }
    };
    let peds = t.ambient_peds(SR2_DEFAULT_CATEGORY, false);
    log::info!("sr2peds41: SR2 ambient set '{SR2_DEFAULT_CATEGORY}' day: {} presets: {}", peds.len(), peds.iter().take(24).map(|p| format!("{}({}) {:.3}", p.preset, p.character, p.weight)).collect::<Vec<_>>().join(", "));
    let pools = sr_formats::sr2_charmesh::Sr2ColorPools::load(&inst); // sr2peds43: sr2chr42 colour pools
    log::info!("sr2peds43: {} colour pool entries", pools.colors.len());
    // sr2peds43: every live SR2 category's day ambient list gives each character a weight per
    // category (district sets); the start set = Default Spawn top; districts load on demand
    // (Sr2Peds::set_category -> load_district).
    let mut cw: HashMap<String, Vec<(String, f32)>> = HashMap::new();
    let mut lists: Vec<Vec<sr_formats::sr2_tables::AmbientPed>> = Vec::new(); // sr2peds43: count only
    for c in &t.categories {
        let l = t.ambient_peds(&c.name, false);
        if l.is_empty() { continue; }
        for p in &l { cw.entry(p.preset.to_ascii_lowercase()).or_default().push((c.name.to_ascii_lowercase(), p.weight)); }
        lists.push(l);
    }
    let max_chars = max_bodies().div_ceil(n_outfits());
    let mut order: Vec<(String, f32)> = peds.iter().take(max_chars).map(|p| (p.preset.clone(), p.weight)).collect();
    // sr2peds45 QA: STILWATER_SR2PEDS45_ONLY=<character> = every SR2 ambient body is that character (A/B close-ups)
    if let Ok(c) = std::env::var("STILWATER_SR2PEDS45_ONLY") && !c.trim().is_empty() { order = vec![(c.trim().to_string(), 1.0)]; }
    log::info!("sr2peds43: {} live categories, loading {} characters: {}", lists.len(), order.len(), order.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>().join(", "));
    let mut out = Vec::new();
    for (preset, w) in &order {
        if out.len() >= max_bodies() { break; }
        if pedmix53() && t.character(preset).is_some_and(|c| sr2_gang_char53(&c.name)) || pedmix53() && sr2_gang_char53(preset) { log::warn!("peds53: SR2 gang character {preset} skipped"); continue; }
        let room = max_bodies() - out.len();
        let mut bs = character_outfits(&inst, &t, &pools, preset, *w, room, None);
        let n = bs.len().max(1) as f32;
        let cats: Vec<(String, f32)> = cw.get(&preset.to_ascii_lowercase()).map(|v| v.iter().map(|(c, x)| (c.clone(), x / n)).collect()).unwrap_or_default();
        for b in &mut bs { b.cats = cats.clone(); }
        out.extend(bs);
    }
    out
}

/// sr2peds43: bodies for district category `cat` (lower case): its top day presets whose
/// character is not loaded yet (`have` = loaded character names, lower case), `n_chars` at most.
fn load_district(cat: &str, have: &std::collections::HashSet<String>, n_chars: usize, mut send: impl FnMut(Msg) -> bool) {
    use sr_formats::sr2_tables::{Sr2Install, Sr2Tables};
    let t0 = std::time::Instant::now();
    let Some(inst) = Sr2Install::find_default() else { return };
    let Ok(t) = Sr2Tables::load(&inst) else { return };
    let Some(c) = t.categories.iter().find(|c| c.name.eq_ignore_ascii_case(cat)) else { log::info!("sr2peds43: district {cat:?}: no SR2 category of that name"); return };
    let peds = t.ambient_peds(&c.name, false);
    let pools = sr_formats::sr2_charmesh::Sr2ColorPools::load(&inst);
    let mut got = 0;
    let mut names = Vec::new();
    for p in &peds {
        if got >= n_chars { break; }
        let Some(ch) = t.character(&p.preset) else { continue };
        if pedmix53() && (sr2_gang_char53(&ch.name) || sr2_gang_char53(&p.preset)) { log::warn!("peds53: SR2 gang character {} skipped (district)", ch.name); continue; }
        if have.contains(&ch.name.to_ascii_lowercase()) || names.contains(&ch.name.to_ascii_lowercase()) { continue; }
        names.push(ch.name.to_ascii_lowercase());
        let mut bs = character_outfits(&inst, &t, &pools, &p.preset, 0.0, n_outfits(), None);
        if bs.is_empty() { continue; }
        got += 1;
        let n = bs.len() as f32;
        for b in &mut bs { b.cats = vec![(cat.to_string(), p.weight / n)]; }
        for b in bs { presplit146(&b); if !send(Msg::Body(Box::new(b))) { return; } } // cpu146 PRESPLIT146
    }
    log::info!("sr2peds43: district {cat:?} ({} presets): loaded {got} new characters {names:?} in {:.1} s", peds.len(), t0.elapsed().as_secs_f32());
}

/// sr2peds43 (for bike43 rider): ONE SR2 character body (cmesh + one VID outfit + real colours +
/// textures). `character` = preset or character name (e.g. "npc_business_male"); `seed` picks the
/// outfit/colours. Loads install/tables/pools each call (meant for a handful of calls).
pub(crate) fn load_one_body(_rig: &sr_anim::Rig, character: &str, seed: u64) -> Option<CpuBody> {
    use sr_formats::sr2_tables::{Sr2Install, Sr2Tables};
    let inst = Sr2Install::find_default()?;
    let t = Sr2Tables::load(&inst).ok()?;
    let pools = sr_formats::sr2_charmesh::Sr2ColorPools::load(&inst);
    character_outfits(&inst, &t, &pools, character, 1.0, 1, Some(seed)).into_iter().next()
}

/// crowd101: like [`load_one_body`] with the install / tables / colour pools loaded once by the caller (many bodies in a row). // crowd101
pub(crate) fn load_body_with101(inst: &sr_formats::sr2_tables::Sr2Install, t: &sr_formats::sr2_tables::Sr2Tables, pools: &sr_formats::sr2_charmesh::Sr2ColorPools, character: &str, seed: u64) -> Option<CpuBody> { // crowd101
    character_outfits(inst, t, pools, character, 1.0, 1, Some(seed)).into_iter().next()
}

thread_local! { static FORCE_VARIANT55: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) }; } // sr2story55

/// sr2story55: body of `character` wearing the xtbl variant named `variant` (cutscene actors, e.g. snpc_guards / Fred).
pub(crate) fn load_named_body(rig: &sr_anim::Rig, character: &str, variant: &str, seed: u64) -> Option<CpuBody> {
    use sr_formats::sr2_tables::{Sr2Install, Sr2Tables, Sr2Character};
    let _ = rig;
    let inst = Sr2Install::find_default()?;
    let mut t = Sr2Tables::load(&inst).ok()?;
    let key = character.to_ascii_lowercase();
    // story characters (snpc_*) are in no spawn group: add their <name>_cha record
    if t.character(&key).is_none() && let Ok(x) = inst.xtbl(&format!("{character}_cha")) && let Some(r) = x.records().first() {
        t.characters.insert(key.clone(), Sr2Character { name: r.get("Name").unwrap_or(character).to_string(), model: r.get("Model/Filename").unwrap_or("").to_string(), rig: r.get("Rig/Filename").unwrap_or("").to_string(), morph: r.get("Morph/Filename").unwrap_or("").to_string(), anim_set: r.get("Anim_Set").unwrap_or("").to_string(), height: r.f32("Height"), height_class: r.get("Height_Class").unwrap_or("").to_string() });
    }
    if t.character(&key).is_none() { log::warn!("sr2story55: no character record {character}_cha"); return None; }
    let pools = sr_formats::sr2_charmesh::Sr2ColorPools::load(&inst);
    FORCE_VARIANT55.with(|f| *f.borrow_mut() = Some(variant.to_string()));
    let b = character_outfits(&inst, &t, &pools, &key, 1.0, 1, Some(seed)).into_iter().next();
    FORCE_VARIANT55.with(|f| *f.borrow_mut() = None);
    b
}

/// sr2peds43: up to `budget` outfit bodies (n_outfits()) of one preset/character.
fn character_outfits(inst: &sr_formats::sr2_tables::Sr2Install, t: &sr_formats::sr2_tables::Sr2Tables, pools: &sr_formats::sr2_charmesh::Sr2ColorPools, preset: &str, weight: f32, budget: usize, seed0: Option<u64>) -> Vec<CpuBody> {
    use sr_formats::sr2_tables::load_variants;
    let mut out = Vec::new();
    // sr2peds44: npc_swat / npc_fbi have meshes but no character row (sr2chr43 SR2_LAW_EXTRAS) -> by name
    struct Ch { name: String, cm: String, gm: String, mo: String } // body72: mo = morph bank stem
    let ch = match t.character(preset) {
        Some(c) => Ch { name: c.name.clone(), cm: c.cmesh_pc(), gm: c.g_cmesh_pc(), mo: if c.morph.is_empty() { c.name.clone() } else { c.morph_pc() } },
        None if sr_formats::sr2_charmesh::SR2_LAW_EXTRAS.iter().any(|x| x.eq_ignore_ascii_case(preset)) => Ch { name: preset.to_ascii_lowercase(), cm: format!("{}.cmesh_pc", preset.to_ascii_lowercase()), gm: format!("{}.g_cmesh_pc", preset.to_ascii_lowercase()), mo: preset.to_ascii_lowercase() },
        None => return out,
    };
    let variants = load_variants(inst, &ch.name).unwrap_or_default();
    // sr2peds47: retail preset <Filters><CharacterType> (npc_cop_pre = beat_cop, npc_swat_pre = swat,
    // generic NPCs = generic): only variants of that Character_Type spawn from this preset.
    let filt = preset_filter47(inst, preset, &variants);
    let filt = FORCE_VARIANT55.with(|f| f.borrow().as_ref().map(|n| variants.iter().map(|v| v.name.trim().eq_ignore_ascii_case(n.trim())).collect::<Vec<bool>>())).filter(|m| m.iter().any(|&b| b)).or(filt); // sr2story55
    let female = variants.iter().enumerate().find(|(i, _)| filt.as_ref().is_none_or(|f| f[*i])).map(|(_, v)| v.gender.trim().eq_ignore_ascii_case("female"));
    let (Some(cpu), Some(gpu)) = (inst.read(&ch.cm.clone()), inst.read(&ch.gm.clone())) else {
        log::warn!("sr2peds41: {}: {} / {} not found", preset, ch.cm.clone(), ch.gm.clone());
        return out;
    };
    let mesh = match sr_formats::sr2_charmesh::parse_sr2_charmesh(&cpu, &gpu) {
        Ok(m) => m,
        Err(e) => { log::warn!("sr2peds42: {}: cmesh parse: {e}", ch.name); return out; }
    };
    let cvtf = inst.read(&format!("{}.cvtf", ch.name)).and_then(|d| parse_cvtf(&d));
    let (mdraws, textures) = match crate::sr2_assets::cmesh_draws(&cpu) {
        Some((_, d)) => { let t = crate::sr2_assets::textures_for(&d, &[ch.name.as_str()]); (d, t) }
        None => (Vec::new(), Vec::new()),
    };
    let bank72 = if body72_on() && !body73_on() { sr_formats::sr2_morph::load_sr2_morph(inst, &ch.mo).ok() } else { None }; // body72 (body73: replaced by the .pcm_pc sets)
    let pcm73 = if body73_on() { inst.read(&format!("{}.pcm_pc", ch.name)).map(|d| pcm73_parse(&d)).unwrap_or_default() } else { Vec::new() }; // body73
    let k_n = if seed0.is_some() { 1 } else { n_outfits() };
    for k in 0..k_n.min(budget) {
        let seed = mix(seed0.unwrap_or_else(|| rig_name_hash(&ch.name)) ^ (k as u64 + 1));
        let (label, fem, keep, vi) = outfit_keep(&variants, filt.as_deref(), cvtf.as_deref(), seed); // sr2peds47: filt
        let schemes = vi.map(|i| variant_schemes(&variants[i], pools, seed)).unwrap_or_default();
        let cols = vid_colours(cvtf.as_deref(), &label, seed);
        let kf = |v: u16| keep.as_ref().is_none_or(|s| s.contains(&v));
        let shaped72 = if body73_on() { vi.and_then(|i| body73_shape(&mesh, &pcm73, &variants[i], seed, &ch.name)) } else { vi.zip(bank72.as_ref()).and_then(|(i, b)| body72_shape(&mesh, b, &variants[i], seed, &ch.name)) }; // body72 / body73
        let lods = mesh_to_lods(shaped72.as_ref().unwrap_or(&mesh), &kf, &|v| cols.get(&v).copied(), &mdraws, &schemes, mirror());
        let tris: usize = lods.first().map_or(0, |l| l.iter().map(|p| p.indices.len() / 3).sum());
        let ltris: Vec<usize> = lods.iter().map(|l| l.iter().map(|p| p.indices.len() / 3).sum()).collect();
        // sr2peds43: how many drawn batches got a retail variant colour
        let (mut nb, mut nc) = (0, 0);
        if let Some(l0) = mesh.lods.first() {
            for sm in l0.submeshes.iter().filter(|sm| sm.vids.is_empty() || sm.vids.iter().any(|&v| kf(v as u16))) {
                nb += 1;
                if std::iter::once(sm.material).chain(sm.alt_materials.iter().copied()).any(|m| mesh.materials.get(m as usize).is_some_and(|x| schemes.contains_key(&x.name_crc))) { nc += 1; }
            }
        }
        log::info!("sr2peds43: {}#{k}: {}/{} LODs (lod submeshes {:?}), {tris} tris LOD0, outfit: {label}, variant colours {nc}/{nb} batches, {} schemes, tris per LOD {ltris:?}", ch.name, lods.len(), mesh.lods.len(), mesh.lods.iter().map(|l| l.submeshes.len()).collect::<Vec<_>>(), schemes.len());
        if tris == 0 { continue; }
        let mut textures = textures.clone();
        if crate::sr2_assets::chmat86_on() {
            // chmat86e: variant logo textures (not in the cmesh material slots)
            for l in &lods { for p in l { for d in &p.draws { if let Some(k) = d.sr2.as_ref().and_then(|s| s.decal2.as_ref()) && !textures.iter().any(|t| &t.name == k) && let Some(t) = crate::sr2_assets::texture(k, &[ch.name.as_str()]) { textures.push(t); } } } }
        }
        out.push(CpuBody { name: format!("{}#{k}", ch.name), lods, textures, weight: (weight / k_n as f32).max(0.001), female: fem.or(female), cats: Vec::new(), role: None });
    }
    out
}

/// body73: STILWATER_BODY73=1 = retail body builds from `<character>.pcm_pc` (default OFF until shot-verified; unset/0 = old body72 path).
fn body73_on() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var("STILWATER_BODY73").map_or(true, |v| v.trim() != "0") /* coord74: default ON, A/B job 9020 */) }

/// body73: one retail morph set of a `.pcm_pc` (compiled from the character's .pcmx).
struct Pcm73Set { hash: u32, name: String, f: f32, nmap: String, dpos: Vec<[i16; 3]>, dnrm: Vec<[u8; 3]> }

/// body73: `.pcm_pc` = the character's BODY-SHAPE morph sets (the names the variant xtbl `<Morph_Sets>` use).
/// Layout VERIFIED on retail bytes (snpc_guards / npc_cop / npc_prisoner / snpc_doctor / snpc_carlos_jail, body73_raw dumps in
/// _engine_scratch/s73/body73/raw): 0x00 magic 0xFEEB7331, 0x04 version 4, 0x08 header size 0x18, 0x0C set count,
/// 0x10 data size, 0x14 1; then per set 156 B: char name[64], u32 sr2_name_crc(name) (VERIFIED: 'Barney' 534228eb,
/// 'morphs' 5ee73d76, 'all races female slender' 86ee4d27), u32 LOD0 block offset, u32 1, u32 second block offset
/// (2nd vertex set = morph bank section 1, 8 B rows, unused), u32 1, f32 (fat 0.88 / buff 0.5 / average 0.57 / slender
/// 0.28 / Fred 0.7 / Barney 0.39: a build factor, unused), char nmap[68] ('Barney_nmap.tga', unused).
/// LOD0 block: u32 data offset, u32 count (= cmesh LOD0 vertex count), u32 0; count x 12 B: i16[3] position delta,
/// u16 0, u8[3] normal delta (biased 128), u8 127. Scale: position = q / 8192 m - FITTED (normal deltas recomputed from
/// the morphed triangles match the stored ones best, corr 0.94-0.97, slope 0.91-0.94 at 1/8192 over all 6 sets;
/// fat cop max 8.3 cm, deltas point outward for fat/buff and inward for 'female slender').
fn pcm73_parse(d: &[u8]) -> Vec<Pcm73Set> {
    let u = |a: usize| -> Option<u32> { Some(u32::from_le_bytes(d.get(a..a + 4)?.try_into().ok()?)) };
    let mut out = Vec::new();
    if u(0) != Some(0xFEEB_7331) { return out; }
    let n = u(12).unwrap_or(0).min(64) as usize;
    for i in 0..n {
        let o = 0x18 + 156 * i;
        let Some(rec) = d.get(o..o + 156) else { break };
        let cstr = |b: &[u8]| String::from_utf8_lossy(b.split(|&c| c == 0).next().unwrap_or(&[])).to_string();
        let (Some(hash), Some(a)) = (u(o + 64), u(o + 68)) else { break };
        let f = f32::from_le_bytes(rec[84..88].try_into().unwrap());
        let (Some(pa), Some(cnt)) = (u(a as usize), u(a as usize + 4)) else { continue };
        let (pa, cnt) = (pa as usize, cnt as usize);
        let Some(blk) = d.get(pa..pa + 12 * cnt) else { continue };
        let dpos = blk.chunks_exact(12).map(|r| [i16::from_le_bytes([r[0], r[1]]), i16::from_le_bytes([r[2], r[3]]), i16::from_le_bytes([r[4], r[5]])]).collect();
        let dnrm = blk.chunks_exact(12).map(|r| [r[8], r[9], r[10]]).collect();
        out.push(Pcm73Set { hash, name: cstr(&rec[..64]), f, nmap: cstr(&rec[88..156]), dpos, dnrm });
    }
    out
}

/// body73: pick the variant's `<Morph_Sets>` entry by Weight (= pick chance; snpc_guards Fred 'morphs' 100, Barney
/// 'Barney' 100; npc_cop men fat 50 / buff 50) and apply that .pcm_pc set at full weight to LOD0.
/// STILWATER_BODY73_SCALE (default 1.0) scales the deltas for A/B shots.
fn body73_shape(mesh: &sr_formats::sr2_charmesh::Sr2CharMesh, pcm: &[Pcm73Set], v: &sr_formats::sr2_tables::Sr2Variant, seed: u64, who: &str) -> Option<sr_formats::sr2_charmesh::Sr2CharMesh> {
    let sets: Vec<(String, f32)> = v.raw.at("Morph_Sets").map(|m| m.children_named("Morph_Set").filter_map(|s| Some((s.str("Name")?.to_string(), s.f32("Weight").unwrap_or(100.0).max(0.0)))).collect()).unwrap_or_default();
    if sets.is_empty() || pcm.is_empty() { return None; }
    let tw: f32 = sets.iter().map(|x| x.1).sum();
    if tw <= 0.0 { return None; }
    let mut r = (mix(seed ^ 0xB0D7_0072) >> 11) as f32 / (1u64 << 53) as f32 * tw;
    let mut pick = &sets[sets.len() - 1];
    for s in sets.iter().filter(|s| s.1 > 0.0) { r -= s.1; if r <= 0.0 { pick = s; break; } }
    let h = sr_formats::sr2_charmesh::sr2_name_crc(pick.0.trim());
    let Some(set) = pcm.iter().find(|s| s.hash == h || s.name.trim().eq_ignore_ascii_case(pick.0.trim())) else {
        log::warn!("body73: {who} variant '{}' morph set '{}' ({h:08x}) not in .pcm_pc ({:?})", v.name, pick.0, pcm.iter().map(|s| s.name.as_str()).collect::<Vec<_>>());
        return None;
    };
    let mut m = mesh.clone();
    let l = m.lods.first_mut()?;
    if l.vertices.len() != set.dpos.len() {
        log::warn!("body73: {who} set '{}': {} deltas vs {} LOD0 vertices - skipped", set.name, set.dpos.len(), l.vertices.len());
        return None;
    }
    static SC: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    let sc = *SC.get_or_init(|| std::env::var("STILWATER_BODY73_SCALE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.0f32));
    let mut mx = 0f32;
    for (x, (dp, dn)) in l.vertices.iter_mut().zip(set.dpos.iter().zip(&set.dnrm)) {
        let d = [dp[0] as f32 / 8192.0 * sc, dp[1] as f32 / 8192.0 * sc, dp[2] as f32 / 8192.0 * sc];
        mx = mx.max((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt());
        for k in 0..3 { x.pos[k] += d[k]; }
        let q = [x.normal[0] + (dn[0] as f32 - 128.0) / 127.0 * sc, x.normal[1] + (dn[1] as f32 - 128.0) / 127.0 * sc, x.normal[2] + (dn[2] as f32 - 128.0) / 127.0 * sc];
        let k = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt();
        if k > 1e-4 { x.normal = [q[0] / k, q[1] / k, q[2] / k]; }
    }
    log::info!("body73: {who} variant '{}' morph set '{}' ({h:08x}, f {:.2}, nmap '{}'): {} vertices, max {:.3} m", v.name, set.name, set.f, set.nmap, set.dpos.len(), mx);
    Some(m)
}

/// body72: STILWATER_BODY72=0 = old (every NPC on the bare base mesh = same build).
fn body72_on() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var("STILWATER_BODY72").map_or(true, |v| v.trim() != "0")) }

/// body72: retail variant `<Morph_Sets><Morph_Set>` (Name, Weight = pick chance) names a body-shape target of the
/// character's morph bank (npc_cop: 'black/white male buff' / 'black/white male fat' / 'all races female slender';
/// snpc_guards: 'morphs' (Fred) / 'Barney'). Pick one by weight, apply it at full weight to LOD0 (bank vertex count =
/// LOD0, as sr2_wear). Target hash = sr2_name_crc(set name) GUESSED (logged: found / not in bank). Other LODs stay base.
fn body72_shape(mesh: &sr_formats::sr2_charmesh::Sr2CharMesh, bank: &sr_formats::sr2_morph::Sr2Morph, v: &sr_formats::sr2_tables::Sr2Variant, seed: u64, who: &str) -> Option<sr_formats::sr2_charmesh::Sr2CharMesh> {
    let sets: Vec<(String, f32)> = v.raw.at("Morph_Sets").map(|m| m.children_named("Morph_Set").filter_map(|s| Some((s.str("Name")?.to_string(), s.f32("Weight").unwrap_or(100.0).max(0.0)))).collect()).unwrap_or_default();
    if sets.is_empty() { return None; }
    let tw: f32 = sets.iter().map(|x| x.1).sum();
    let mut r = (mix(seed ^ 0xB0D7_0072) >> 11) as f32 / (1u64 << 53) as f32 * tw.max(1e-6);
    let mut pick = &sets[sets.len() - 1];
    for s in &sets { r -= s.1; if r <= 0.0 { pick = s; break; } }
    let h = sr_formats::sr2_charmesh::sr2_name_crc(pick.0.trim());
    let mut m = mesh.clone();
    let l = m.lods.first_mut()?;
    let mut pos: Vec<[f32; 3]> = l.vertices.iter().map(|x| x.pos).collect();
    let mut nrm: Vec<[f32; 3]> = l.vertices.iter().map(|x| x.normal).collect();
    let n = bank.apply(h, 1.0, &mut pos, Some(&mut nrm));
    log::info!("body72: {who} variant '{}' morph set '{}' ({h:08x}): {n} deltas{}", v.name, pick.0, if n == 0 { " - NOT IN BANK" } else { "" });
    if n == 0 { return None; }
    for (x, (p, q)) in l.vertices.iter_mut().zip(pos.iter().zip(&nrm)) {
        x.pos = *p;
        let k = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt().max(1e-6);
        x.normal = [q[0] / k, q[1] / k, q[2] / k];
    }
    Some(m)
}

/// sr2peds47: retail `<preset>_pre.xtbl` `<Filters><CharacterType>` -> per-variant allow mask
/// (variant `<Character_Type>` matches any filter, case-insensitive). None = no filter, no variant
/// matches (keep all), or STILWATER_SR2PEDS47_FILTER=0 (old: all variants by weight).
fn preset_filter47(inst: &sr_formats::sr2_tables::Sr2Install, preset: &str, vars: &[sr_formats::sr2_tables::Sr2Variant]) -> Option<Vec<bool>> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_SR2PEDS47_FILTER").map_or(true, |v| v.trim() != "0")) || vars.is_empty() { return None; }
    let x = inst.xtbl(&format!("{preset}_pre")).ok()?;
    let rec = x.records().first()?.clone();
    let types: Vec<String> = rec.at("Filters").map(|f| f.children_named("CharacterType").map(|c| c.text().to_ascii_lowercase()).filter(|t| !t.is_empty()).collect()).unwrap_or_default();
    if types.is_empty() { return None; }
    let mask: Vec<bool> = vars.iter().map(|v| types.iter().any(|t| v.character_type.trim().eq_ignore_ascii_case(t))).collect();
    let n = mask.iter().filter(|&&b| b).count();
    log::info!("sr2peds47: {preset}: preset filter {types:?} -> {n}/{} variants", vars.len());
    if n == 0 { None } else { Some(mask) }
}

fn n_outfits() -> usize {
    std::env::var("STILWATER_SR2PEDS41_OUTFITS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(if variety47() { 3usize } else { 2 }).clamp(1, 8) // sr2peds47
}

fn rig_name_hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

/// sr2peds42: one outfit = the set of batch VIDs drawn. xtbl `<Variant>` VID groups (sr2tbl41
/// pick_vids; variant by weight) first, else the `.cvtf`, else everything. VIDs no group/item
/// mentions stay visible (GUESSED: base head/hands). Returns (label, female, keep set).
#[allow(clippy::type_complexity)]
fn outfit_keep(vars: &[sr_formats::sr2_tables::Sr2Variant], allow: Option<&[bool]>, cvtf: Option<&[CvtfVariant]>, seed: u64) -> (String, Option<bool>, Option<std::collections::HashSet<u16>>, Option<usize>) {
    use std::collections::HashSet;
    let mut h = seed;
    let mut rnd = move || { h = mix(h); (h >> 11) as f32 / (1u64 << 53) as f32 };
    if !vars.is_empty() {
        // sr2peds47: variants the preset filter drops get weight 0 (their VIDs stay 'mentioned' = hidden)
        let w = |i: usize, v: &sr_formats::sr2_tables::Sr2Variant| if allow.is_none_or(|a| a.get(i).copied().unwrap_or(true)) { v.weight.max(0.0) } else { 0.0 };
        let tw: f32 = vars.iter().enumerate().map(|(i, v)| w(i, v)).sum();
        let mut r = rnd() * tw.max(1e-6);
        let mut vi = (0..vars.len()).rev().find(|&i| w(i, &vars[i]) > 0.0).unwrap_or(vars.len() - 1);
        for (i, v) in vars.iter().enumerate() { if w(i, v) <= 0.0 { continue; } r -= w(i, v); if r <= 0.0 { vi = i; break; } }
        let v = &vars[vi];
        let mut mentioned: HashSet<u16> = HashSet::new();
        for w in vars { for g in &w.vid_groups { for c in &g.chances { mentioned.extend(c.vids.iter().chain(&c.obscured).map(|&x| x as u16)); } } }
        let picked = v.pick_vids(|_| rnd() * 100.0);
        let mut keep: HashSet<u16> = picked.iter().map(|&x| x as u16).collect();
        for m in 0..=u16::MAX.min(255) { if !mentioned.contains(&m) { keep.insert(m); } }
        let fem = Some(v.gender.trim().eq_ignore_ascii_case("female"));
        return (format!("xtbl '{}' vids {:?}", v.name, picked), fem, Some(keep), Some(vi));
    }
    if let Some(c) = cvtf && !c.is_empty() {
        let (label, shown, all) = pick_outfit(c, seed);
        let mut keep = shown;
        for m in 0..=255u16 { if !all.contains(&m) { keep.insert(m); } }
        return (format!("cvtf {label}"), None, Some(keep), None);
    }
    ("all".into(), None, None, None)
}

/// sr2peds42: untextured colours per batch VID until the batch->material rule is known (Codex
/// sr2_npcbatchmat42): the `.cvtf` slot that names the VID decides (skin by race word in the outfit
/// label, hair, shoes, clothes from a muted palette); VIDs no slot names = skin (head/hands).
/// ALL colours GUESSED.
fn vid_colours(cvtf: Option<&[CvtfVariant]>, label: &str, seed: u64) -> HashMap<u16, [f32; 3]> {
    let l = label.to_ascii_lowercase();
    let skin = if l.contains("black") { [0.36, 0.24, 0.17] } else if l.contains("hispanic") { [0.66, 0.48, 0.35] } else if l.contains("asian") { [0.82, 0.67, 0.52] } else { [0.85, 0.66, 0.54] };
    const HAIR: [[f32; 3]; 4] = [[0.10, 0.07, 0.05], [0.22, 0.14, 0.08], [0.05, 0.05, 0.05], [0.55, 0.42, 0.25]];
    const CLOTH: [[f32; 3]; 10] = [[0.15, 0.17, 0.22], [0.35, 0.36, 0.38], [0.55, 0.12, 0.10], [0.20, 0.30, 0.50], [0.75, 0.73, 0.68], [0.25, 0.35, 0.22], [0.45, 0.33, 0.22], [0.08, 0.08, 0.09], [0.60, 0.55, 0.40], [0.30, 0.20, 0.40]];
    let mut h = mix(seed ^ 0xC0105);
    let mut next = move |n: u64| { h = mix(h); (h % n) as usize };
    let hair = HAIR[next(4)];
    let mut out: HashMap<u16, [f32; 3]> = (0..=255u16).map(|m| (m, skin)).collect();
    let Some(c) = cvtf else { return out };
    let mut slot_col: HashMap<String, [f32; 3]> = HashMap::new();
    for v in c {
        for s in &v.slots {
            let sn = s.name.to_ascii_lowercase();
            let col = *slot_col.entry(sn.clone()).or_insert_with(|| {
                if sn.contains("body") || sn.contains("head") && !sn.contains("hair") || sn.contains("skin") || sn.contains("face") { skin }
                else if sn.contains("hair") || sn.contains("brow") || sn.contains("beard") || sn.contains("facial") || sn.contains("goatee") || sn.contains("mustache") { hair }
                else if sn.contains("eye") { [0.85, 0.85, 0.82] }
                else if sn.contains("shoe") || sn.contains("boot") || sn.contains("sock") { [0.12, 0.10, 0.09] }
                else if sn.contains("glass") || sn.contains("belt") { [0.10, 0.08, 0.07] }
                else { CLOTH[next(10)] }
            });
            for it in &s.items { for &m in &it.show { out.insert(m, col); } }
        }
    }
    out
}

/// sr2peds42: sr2chr42 `Sr2CharMesh` -> LOD parts (one draw per kept submesh). Joints are SR2 rig
/// ids already; X mirrored (winding flipped) like `stub_body` when `mirror_x`.
fn mesh_to_lods(mesh: &sr_formats::sr2_charmesh::Sr2CharMesh, keep: &dyn Fn(u16) -> bool, colour: &dyn Fn(u16) -> Option<[f32; 3]>, mdraws: &[crate::sr2_assets::Sr2Draw], schemes: &HashMap<u32, HashMap<String, [f32; 3]>>, mirror_x: bool) -> Vec<Vec<CpuPart>> {
    let sx = if mirror_x { -1.0 } else { 1.0 };
    let mut lods = Vec::new();
    for (li, l) in mesh.lods.iter().enumerate() {
        let verts: Vec<SkinnedVertex> = l
            .vertices
            .iter()
            .map(|v| {
                let mut w = v.weights;
                let s: f32 = w.iter().sum();
                if s > 1e-6 { for x in &mut w { *x /= s; } } else { w = [1.0, 0.0, 0.0, 0.0]; }
                let j = v.joints.map(|x| x.min(255) as u8);
                SkinnedVertex { position: [v.pos[0] * sx, v.pos[1], v.pos[2]], normal: [v.normal[0] * sx, v.normal[1], v.normal[2]], uv: v.uv, joints: j, weights: w }
            })
            .collect();
        let nv = verts.len() as u32;
        let uv1: Vec<[f32; 2]> = l.vertices.iter().map(|v| v.uv1).collect(); // sr2peds45
        // chmat86e: decal UV set (TEXCOORD3 default; STILWATER_CHMAT86_UVD=2 -> TEXCOORD2), only when the mesh has it
        let uvd: Vec<[f32; 4]> = if crate::sr2_assets::chmat86_on() && l.vertices.iter().any(|v| v.uv2[0] > -7.9 || v.uv3[0] > -7.9) { l.vertices.iter().map(|v| [v.uv2[0], v.uv2[1], v.uv3[0], v.uv3[1]]).collect() } else { Vec::new() };
        if crate::sr2_assets::chmat86_on() && li == 0 {
            // chmat86e diag: uv sets per mesh (stride, uv2/uv3 ranges) for the retail decal layers
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 80 {
                let rg = |f: &dyn Fn(&sr_formats::sr2_charmesh::Sr2CharVertex) -> [f32; 2]| l.vertices.iter().map(f).fold([f32::MAX, f32::MIN, f32::MAX, f32::MIN], |r, u| [r[0].min(u[0]), r[1].max(u[0]), r[2].min(u[1]), r[3].max(u[1])]);
                let mats: Vec<String> = l.submeshes.iter().filter_map(|sm| mdraws.get(sm.material as usize).map(|d| format!("{}:{:?}", d.shader_name, d.diffuse))).collect();
                log::info!("chmat86 uvsets: stride {} verts {} uv1 {:.2?} uv2 {:.2?} uv3 {:.2?} decal-uv {} mats {:?}", l.stride, l.vertices.len(), rg(&|v| v.uv1), rg(&|v| v.uv2), rg(&|v| v.uv3), !uvd.is_empty(), mats);
            }
        }
        let mut indices = Vec::new();
        let mut draws = Vec::new();
        for sm in &l.submeshes {
            // sr2peds42: batch on if in no VID or any of its VIDs is in the outfit (sr2chr42 VID table)
            if !sm.vids.is_empty() && !sm.vids.iter().any(|&v| keep(v as u16)) { continue; }
            // sr2peds42: the variant's Material_chance may pick an alternative material for this batch
            let mat = std::iter::once(sm.material).chain(sm.alt_materials.iter().copied()).find(|&m| mesh.materials.get(m as usize).is_some_and(|x| schemes.contains_key(&x.name_crc))).unwrap_or(sm.material);
            // sr2peds43: real outfit colour -> Sr2Draw.tint (no 'pat' special case any more)
            let mut md = mdraws.get(mat as usize).cloned();
            if let Some(mm) = mesh.materials.get(mat as usize)
                && let Some(vals) = schemes.get(&mm.name_crc)
            {
                let pat = mm.textures.first().and_then(|&t| mesh.texture_names.get(t as usize)).map(|n| n.to_ascii_lowercase()).unwrap_or_default();
                if let (Some(d), Some(t)) = (md.as_mut(), scheme_tint(vals, &pat)) { d.tint = t; }
                // render55: hair gradient A..D from the variant scheme (hair_color_pool, sRGB)
                if let Some(d) = md.as_mut().filter(|d| d.hair55) {
                    for (k, n) in ["primary_gradient_color_a", "primary_gradient_color_b", "primary_gradient_color_c", "primary_gradient_color_d"].iter().enumerate() {
                        if let Some(c) = vals.get(*n) { d.hair_grad[k] = [c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)]; }
                    }
                }
                // render55: makeup (bb-makeup1) scheme Primary_Color / Secondary_Color (makeup_color_pool, sRGB)
                if let Some(d) = md.as_mut().filter(|d| d.makeup) {
                    let cl = |c: &[f32; 3]| [c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)];
                    if let Some(c) = vals.get("primary_color") { d.tint = cl(c); }
                    if let Some(c) = vals.get("secondary_color") { d.makeup2 = cl(c); }
                }
                // sr2peds44: pattern draws (stripes/plaid/2-tone) get the scheme's Diffuse_Color_R/_G/_B (sRGB,
                // sr-render decodes) per mask channel instead of the material placeholder consts.
                if let Some(d) = md.as_mut().filter(|d| (d.pattern.is_some() || d.mask86.is_some()) && pat44_on()) { // chmat86e: + filler-mask cloth
                    for (k, n) in ["diffuse_color_r", "diffuse_color_g", "diffuse_color_b"].iter().enumerate() {
                        if let Some(c) = vals.get(*n) { d.pat_colors[k] = [c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)]; }
                    }
                }
            }
            // chmat86e: variant Decal_Map_2_Color / Decal_Map_3_Color (C28 / C29) + texture overrides (logos)
            if let (Some(d), Some(mm)) = (md.as_mut().filter(|d| d.shader_name == "bb-cloth2" && crate::sr2_assets::chmat86_on()), mesh.materials.get(mat as usize))
                && let Some(vals) = schemes.get(&mm.name_crc)
            {
                let cl = |c: &[f32; 3]| [c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)];
                if let Some(c) = vals.get("decal_map_2_color") { let c = cl(c); d.chmat86[1][..3].copy_from_slice(&c); }
                if let Some(c) = vals.get("decal_map_3_color") { let c = cl(c); d.chmat86[0][..3].copy_from_slice(&c); }
                for k in vals.keys() {
                    if let Some(f) = k.strip_prefix("tex86:decal_map_2=") { let c = [d.chmat86[1][0], d.chmat86[1][1], d.chmat86[1][2]]; d.chmat86[1][3] = 0.0; crate::sr2_assets::chmat86_apply_logo(d, f, c); }
                }
            }
            // chmat86e: retail bb-cloth2 with a filler Decal_Map_1 (missing-black/-white): P = lerp(lerp(lerp(1, C24, m.b), C25, m.g), C26, m.r)
            if let Some(d) = md.as_mut() { crate::sr2_assets::chmat86_mask_tint(d); }
            if md.as_ref().is_some_and(|m| m.skip) { continue; }
            let (f, e) = (sm.first_index as usize, (sm.first_index + sm.index_count) as usize);
            let Some(src) = l.indices.get(f..e) else { continue };
            let first = indices.len() as u32;
            for t in src.chunks_exact(3) {
                if t.iter().any(|&x| x >= nv) { continue; }
                if mirror_x { indices.extend_from_slice(&[t[0], t[2], t[1]]); } else { indices.extend_from_slice(t); }
            }
            let count = indices.len() as u32 - first;
            if count == 0 { continue; }
            // sr2peds43: no SR2 material draw -> stable light tint per VID (GUESSED colours)
            let h = mix(sm.vid as u64 + 1);
            let vt = colour(sm.vid).unwrap_or([0.45 + (h & 63) as f32 / 180.0, 0.45 + ((h >> 6) & 63) as f32 / 180.0, 0.45 + ((h >> 12) & 63) as f32 / 180.0]);
            let tint = md.as_ref().map_or(vt, |m| m.tint);
            draws.push(CpuDraw { first, count, texture: md.as_ref().and_then(|m| m.diffuse.clone()), tint, shade: EntityShade::Lit, alpha_cutoff: if md.as_ref().is_some_and(|m| m.hair) { 0.5 } else { 0.0 }, sr2: md });
        }
        if draws.is_empty() { break; }
        lods.push(vec![CpuPart { name: format!("lod{li}"), verts, indices, draws, uv1, uvd }]);
    }
    // sr2peds43: retail ambient npc cmeshes have ONE LOD -> cheap far LODs by vertex clustering
    if lods.len() == 1 && far_lod_on() {
        for cell in [0.035f32, 0.09] {
            let l: Vec<CpuPart> = lods[0].iter().map(|p| decimate_part(p, cell)).collect();
            lods.push(l);
        }
    }
    lods
}

fn far_lod_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(far_lod_on_raw146); } far_lod_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn far_lod_on_raw146() -> bool {
    std::env::var("STILWATER_SR2PEDS43_FARLOD").map_or(true, |v| v.trim() != "0")
}

/// sr2peds43: vertex-clustering decimation (cell metres; uv bucket 1/8 so seams keep their
/// texture side). Representative = first vertex of a cell (its skin weights). Per draw, degenerate
/// triangles dropped, draw ranges kept.
pub(crate) fn decimate_part(p: &CpuPart, cell: f32) -> CpuPart {
    let mut map: HashMap<(i32, i32, i32, i16, i16), u32> = HashMap::new();
    let mut verts = Vec::new();
    let mut uv1 = Vec::new(); // sr2peds45
    let mut uvd = Vec::new(); // chmat86e
    let remap: Vec<u32> = p.verts.iter().enumerate().map(|(vi, v)| {
        let k = ((v.position[0] / cell).floor() as i32, (v.position[1] / cell).floor() as i32, (v.position[2] / cell).floor() as i32, (v.uv[0] * 8.0).floor() as i16, (v.uv[1] * 8.0).floor() as i16);
        *map.entry(k).or_insert_with(|| { verts.push(*v); if let Some(u) = p.uv1.get(vi) { uv1.push(*u); } if let Some(u) = p.uvd.get(vi) { uvd.push(*u); } verts.len() as u32 - 1 }) // chmat86e: + uvd
    }).collect();
    let mut indices = Vec::new();
    let mut draws = Vec::new();
    for d in &p.draws {
        let first = indices.len() as u32;
        let (f, e) = (d.first as usize, (d.first + d.count) as usize);
        for t in p.indices.get(f..e).unwrap_or(&[]).chunks_exact(3) {
            let (a, b, c) = (remap[t[0] as usize], remap[t[1] as usize], remap[t[2] as usize]);
            if a != b && b != c && a != c { indices.extend_from_slice(&[a, b, c]); }
        }
        let count = indices.len() as u32 - first;
        if count > 0 { draws.push(CpuDraw { first, count, ..d.clone() }); }
    }
    CpuPart { name: format!("{}_c{}", p.name, (cell * 1000.0) as u32), verts, indices, draws, uv1, uvd }
}


// ------------------------------------------------------------------ sr2peds42: .cvtf outfit variants

/// sr2peds42: one clothing item of a `.cvtf` slot. `show` / `hide` = batch variant ids ('m').
#[derive(Clone, Debug)]
pub(crate) struct CvtfItem { pub name: String, pub prob: f32, pub show: Vec<u16>, pub hide: Vec<u16> }
#[derive(Clone, Debug)]
pub(crate) struct CvtfSlot { pub name: String, pub items: Vec<CvtfItem> }
#[derive(Clone, Debug)]
pub(crate) struct CvtfVariant { pub race: String, pub kind: String, pub weight: f32, pub slots: Vec<CvtfSlot> }

/// sr2peds42: SR2 PC `.cvtf` (little-endian; VERIFIED 447/466 npc_/snpc_/cnpc_ retail files parse,
/// the 19 others are big-endian test leftovers). Header u32 variant count, u32 hash, u32 table
/// offset (0x10). Variant 44 B: +0 race name ptr, +8 f32 weight, +12 kind name ptr, +24 slot table
/// ptr, +28 u8 slot count. Slot 12 B: items ptr, name ptr, u8 flags, u8 item count. Item 36 B:
/// show-list ptr, hide-list ptr, f32 probability, name ptr, u8 show count, u8 hide count; lists = u32 m ids.
/// All pointers are file offsets.
pub(crate) fn parse_cvtf(d: &[u8]) -> Option<Vec<CvtfVariant>> {
    let u32_at = |a: usize| d.get(a..a + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let f32_at = |a: usize| u32_at(a).map(f32::from_bits);
    let cstr = |a: usize| -> Option<String> {
        let s = d.get(a..)?;
        let e = s.iter().position(|&c| c == 0)?;
        Some(String::from_utf8_lossy(&s[..e]).into_owned())
    };
    let list = |p: usize, n: usize| -> Option<Vec<u16>> { (0..n).map(|k| u32_at(p + 4 * k).and_then(|v| u16::try_from(v).ok())).collect() };
    let n = u32_at(0)? as usize;
    let off = u32_at(8)? as usize;
    if n == 0 || n > 256 { return None; }
    let mut out = Vec::with_capacity(n);
    for v in 0..n {
        let a = off + 44 * v;
        let st = u32_at(a + 24)? as usize;
        let ns = *d.get(a + 28)? as usize;
        let mut slots = Vec::with_capacity(ns);
        for s in 0..ns {
            let e = st + 12 * s;
            let (ip, np, fl) = (u32_at(e)? as usize, u32_at(e + 4)? as usize, u32_at(e + 8)?);
            let ni = ((fl >> 8) & 255) as usize;
            let mut items = Vec::with_capacity(ni);
            for i in 0..ni {
                let b = ip + 36 * i;
                let (na, nb) = (*d.get(b + 16)? as usize, *d.get(b + 17)? as usize);
                let show = if na > 0 { list(u32_at(b)? as usize, na)? } else { Vec::new() };
                let hide = if nb > 0 { list(u32_at(b + 4)? as usize, nb)? } else { Vec::new() };
                items.push(CvtfItem { name: cstr(u32_at(b + 12)? as usize)?, prob: f32_at(b + 8)?, show, hide });
            }
            slots.push(CvtfSlot { name: cstr(np)?, items });
        }
        out.push(CvtfVariant { race: cstr(u32_at(a)? as usize)?, kind: cstr(u32_at(a + 12)? as usize)?, weight: f32_at(a + 8)?, slots });
    }
    Some(out)
}

/// sr2peds42: one outfit from a seed: variant by weight, per slot one item by probability
/// (items with prob <= 0 never; slot empty if all are). Returns (label, keep(m)): shown = items'
/// show ids minus their hide ids; m ids no item of the file mentions stay visible (GUESSED: m 0 = head/hands).
pub(crate) fn pick_outfit(vars: &[CvtfVariant], seed: u64) -> (String, std::collections::HashSet<u16>, std::collections::HashSet<u16>) {
    use std::collections::HashSet;
    let mut all: HashSet<u16> = HashSet::new();
    for v in vars { for s in &v.slots { for it in &s.items { all.extend(&it.show); all.extend(&it.hide); } } }
    let mut h = mix(seed ^ 0x5352_3250);
    let mut rnd = || { h = mix(h); (h >> 11) as f32 / (1u64 << 53) as f32 };
    let tw: f32 = vars.iter().map(|v| v.weight.max(0.0)).sum();
    let mut r = rnd() * tw;
    let mut vi = 0;
    for (i, v) in vars.iter().enumerate() { r -= v.weight.max(0.0); vi = i; if r <= 0.0 { break; } }
    let Some(v) = vars.get(vi) else { return (String::new(), HashSet::new(), all) };
    let (mut show, mut hide) = (HashSet::new(), HashSet::new());
    let mut label = format!("{} {}", v.race, v.kind);
    for s in &v.slots {
        let tp: f32 = s.items.iter().map(|i| i.prob.max(0.0)).sum();
        if tp <= 0.0 { continue; }
        let mut r = rnd() * tp;
        for it in &s.items {
            if it.prob <= 0.0 { continue; }
            r -= it.prob;
            if r <= 0.0 { show.extend(&it.show); hide.extend(&it.hide); label.push_str(&format!(" | {}", it.name)); break; }
        }
    }
    let shown: HashSet<u16> = show.difference(&hide).copied().collect();
    (label, shown, all)
}

// ------------------------------------------------------------------ sr2peds42: xtbl colour schemes

#[allow(dead_code)] // sr2peds43: kept for tests/debug
fn vcrc(s: &str) -> u32 {
    // Volition material-name hash (CRC32 reflected, init 0, no final xor, lower case) - VERIFIED:
    // vcrc("skin_1") = 0x0bce2631 = npc_business_male material 0 name hash.
    s.bytes().fold(0u32, |mut h, b| {
        h ^= b.to_ascii_lowercase() as u32;
        for _ in 0..8 { h = if h & 1 != 0 { (h >> 1) ^ 0xEDB8_8320 } else { h >> 1 }; }
        h
    })
}

/// sr2peds43: one picked colour scheme per `<Material_group>` of the variant via sr2chr42
/// `variant_colors` (Material_chance + Color_Scheme_Chance by `<Chance>`, names from the retail
/// colour pools): material name crc -> (lower-case variable name -> sRGB 0..1).
fn variant_schemes(v: &sr_formats::sr2_tables::Sr2Variant, pools: &sr_formats::sr2_charmesh::Sr2ColorPools, seed: u64) -> HashMap<u32, HashMap<String, [f32; 3]>> {
    let mut h = mix(seed ^ 0x5C4E_3E);
    let roll = move |_k: usize| { h = mix(h); (h >> 11) as f32 / (1u64 << 53) as f32 };
    let mut out: HashMap<u32, HashMap<String, [f32; 3]>> = HashMap::new();
    if crate::sr2_assets::chmat86_on() && std::env::var("STILWATER_CHMAT86_DUMP").is_ok() {
        // chmat86e diag: raw variant record (logos / decals of NPC outfits, e.g. guard cap 'GUARD')
        let mut t = String::new();
        v.raw.walk(&mut |e, d| { t += &format!("{}{} = {}\n", "  ".repeat(d), e.name, e.text()); });
        let dir = std::path::Path::new("../_engine_scratch/s86/chmat86e");
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(dir.join(format!("variant_{}.txt", v.name.replace(['/', '\\', ' '], "_"))), t);
    }
    for mc in sr_formats::sr2_charmesh::variant_colors(&v.raw, pools, roll) {
        let e = out.entry(mc.material_crc).or_default();
        for (var, rgb) in mc.values { e.entry(var.to_ascii_lowercase()).or_insert(rgb); }
    }
    if crate::sr2_assets::chmat86_on() {
        // chmat86e: retail per-variant texture overrides (Material_group/Texture_Chances/Texture_Entry: Texture_Name Decal_Map_2,
        // Texture_Filename LOG_128x128_Guard1.tga = the guard cap 'GUARD' logo). Carried as a scheme key "tex86:<slot>=<file>"
        // (value unused) for every material of the group; highest-chance texture chance (GUESSED pick).
        if let Some(ms) = v.raw.at("Materials") {
            for g in ms.children.iter().filter(|c| c.name == "Material_group") {
                let Some(tc) = g.at("Texture_Chances") else { continue };
                let best = tc.children.iter().filter(|c| c.name == "Texture_Chance").max_by(|a, b| a.f32("Chance").unwrap_or(0.0).total_cmp(&b.f32("Chance").unwrap_or(0.0)));
                let Some(es) = best.and_then(|b| b.at("Texture_Entries")) else { continue };
                let mats: Vec<u32> = g.at("Material_chances").map(|c| c.children.iter().filter_map(|m| m.get("Name")).map(sr_formats::sr2_charmesh::sr2_name_crc).collect()).unwrap_or_default();
                for te in es.children.iter().filter(|c| c.name == "Texture_Entry") {
                    let (Some(tn), Some(tf)) = (te.get("Texture_Name"), te.get("Texture_Filename")) else { continue };
                    for m in &mats { out.entry(*m).or_default().insert(format!("tex86:{}={}", tn.trim().to_ascii_lowercase(), tf.trim()), [1.0; 3]); }
                    log::info!("chmat86 variant '{}' group '{}': {tn} = {tf} ({} materials)", v.name, g.get("Name").unwrap_or(""), mats.len());
                }
            }
        }
    }
    out
}

/// sr2peds43: LINEAR tint (multiplies the greyscale `_D` / hair / skin diffuse) from the picked
/// scheme. Cloth: `pat` = slot-0 pattern texture name; PAT_secondOnly -> Diffuse_Color_G,
/// PAT_tertiaryOnly -> _B, everything else (primaryOnly, stripes, plaid) -> _R = primary (GUESSED
/// order, Codex npccolour42; mask mixing = sr2tex43 shader). Hair: Primary_Gradient_Color_B.
/// Skin: Pigment_Color x1.4 (GUESSED scale; the skin diffuse already carries tone).
fn scheme_tint(vals: &HashMap<String, [f32; 3]>, pat: &str) -> Option<[f32; 3]> {
    let lin = |c: [f32; 3], k: f32| [(c[0] * k).clamp(0.0, 1.0).powf(2.2), (c[1] * k).clamp(0.0, 1.0).powf(2.2), (c[2] * k).clamp(0.0, 1.0).powf(2.2)];
    if vals.contains_key("diffuse_color_r") {
        let key = if pat.contains("secondonly") { "diffuse_color_g" } else if pat.contains("tertiaryonly") { "diffuse_color_b" } else { "diffuse_color_r" };
        // chmat86e: outfit colours are gamma (sRGB) like the material consts; sr-render decodes skinned tints itself
        // (look23) -> passing linear here decoded twice (saturated dark red-orange prison jumpsuit). =0 old.
        if crate::sr2_assets::chmat86_on() { return vals.get(key).or(vals.get("diffuse_color_r")).map(|c| [c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)]); }
        return vals.get(key).or(vals.get("diffuse_color_r")).map(|c| lin(*c, 1.0));
    }
    if let Some(c) = vals.get("primary_gradient_color_b").or(vals.get("primary_gradient_color_a")) { return Some(lin(*c, 1.0)); }
    // render55: sr2-skin1 PS (bytecode VERIFIED) uses Pigment_Color as c24 in gamma space: S = D (C + (1 - C) pgm);
    // sr-render decodes skinned tints itself -> pass the pool colour as is (was x1.4 + linear = decoded twice: near-black skin).
    if let Some(c) = vals.get("pigment_color") { return Some(if crate::sr2_assets::skin55_on() { [c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)] } else { lin(*c, skin_k()) }); }
    None
}

/// sr2peds44: STILWATER_SR2ROLES44=1 = SR2 cop + gang bodies for SR1 police actors and gang / law crowd
/// members (sr2chr43 sr2_role_characters; SR1 gang -> SR2 team map GUESSED: VK -> Brotherhood,
/// LC -> Samedi, WR -> Ronin, LW_ law -> Police). Opt-in while unproven.
pub(crate) fn roles44_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2ROLES44").map_or(true, |v| v.trim() != "0")) // qa47: default ON (qa47 GREEN 17:43Z), =0 off
}

/// sr2peds44: (SR2 team, wanted character prefix) for an SR1 preset; None = ambient.
fn sr1_role(preset: &str) -> Option<(&'static str, Option<&'static str>)> {
    // QA close-ups: STILWATER_SR2ROLES44_QA=<team> -> every crowd member uses that team's bodies
    static QA: std::sync::OnceLock<Option<&'static str>> = std::sync::OnceLock::new();
    if let Some(t) = *QA.get_or_init(|| std::env::var("STILWATER_SR2ROLES44_QA").ok().and_then(|v| ["Police", "Brotherhood", "Samedi", "Ronin", "Playas"].into_iter().find(|t| t.eq_ignore_ascii_case(v.trim())))) {
        return Some((t, None));
    }
    let p = preset.to_ascii_lowercase();
    if p.starts_with("lw_") {
        return Some(("Police", Some(if p.contains("swat") { "npc_swat" } else if p.contains("fbi") { "npc_fbi" } else { "npc_cop" })));
    }
    if p.starts_with("ts_") {
        return Some(("Playas", None)); // sr2peds44: SR1 Saints wannabes (homie30 TS_*) -> SR2 Saints
    }
    match crate::peds::gang_tag(preset)? {
        1 => Some(("Samedi", None)),
        2 => Some(("Brotherhood", None)),
        _ => Some(("Ronin", None)),
    }
}

/// sr2peds44: role body index of `team` (prefer names starting with `want`, then gender), by hash.
fn pick_role(bodies: &[GpuBody], team: &str, want: Option<&str>, female: Option<bool>, h: u64) -> Option<usize> {
    let team_ix: Vec<usize> = (0..bodies.len()).filter(|&i| bodies[i].role == Some(team)).collect();
    if team_ix.is_empty() { return None; }
    let by_name: Vec<usize> = team_ix.iter().copied().filter(|&i| want.is_none_or(|w| bodies[i].name.to_ascii_lowercase().starts_with(w))).collect();
    let pool = if by_name.is_empty() { team_ix } else { by_name };
    let by_sex: Vec<usize> = pool.iter().copied().filter(|&i| female.is_none() || bodies[i].female.is_none() || bodies[i].female == female).collect();
    let pool = if by_sex.is_empty() { pool } else { by_sex };
    Some(pool[(h as usize) % pool.len()])
}

/// sr2peds45: police CAR drivers (traffic cop_drivers34, SR1 officer pose) as update_actors items. Ids 0xC0D0 << 40 | car id.
pub(crate) fn cop_drivers_posed45<'a>(d: &'a crate::traffic_drivers::Drivers, officer: Option<&'a crate::entities::GpuChar>) -> impl Iterator<Item = (u64, &'a str, &'a sr_anim::Rig, &'a [Mat4], Vec3)> + 'a {
    d.posed45().filter_map(move |(id, t, _, pal)| officer.map(|o| ((0xC0D0u64 << 40) | id as u64, o.preset.as_str(), &o.ch.rig, pal, t.w_axis.truncate())))
}

impl Sr2Peds {
    /// sr2peds45: police car drivers in SR2 police bodies where update_actors placed one, else the SR1 officer.
    pub(crate) fn cop_driver_instances45<'a>(&'a self, d: &'a crate::traffic_drivers::Drivers, officer: Option<&'a crate::entities::GpuChar>, out: &mut Vec<EntityInstance<'a>>) {
        let Some(o) = officer else { return };
        let mut n = 0;
        for (id, t, _, pal) in d.posed45() {
            if self.push_actor((0xC0D0u64 << 40) | id as u64, t, out) { n += 1; continue; }
            for model in &o.models { out.push(EntityInstance { model, transform: t, palette: Some(pal), paint: [1.0; 3] }); }
        }
        if n > 0 && self.frame % 300 == 0 { log::info!("sr2peds45: {n} police car drivers in SR2 bodies"); }
    }
}

/// sr2peds44: SR2 role bodies: Police = npc_cop x STILWATER_SR2ROLES44_COPS (3) outfits + npc_swat + npc_fbi;
/// each gang team = its sr2_role_characters, 1 outfit each (STILWATER_SR2ROLES44_GANG).
fn load_role_bodies() -> Vec<CpuBody> {
    use sr_formats::sr2_tables::{Sr2Install, Sr2Tables};
    let t0 = std::time::Instant::now();
    let Some(inst) = Sr2Install::find_default() else { return Vec::new() };
    let Ok(t) = Sr2Tables::load(&inst) else { return Vec::new() };
    let pools = sr_formats::sr2_charmesh::Sr2ColorPools::load(&inst);
    let env_n = |k: &str, d: usize| std::env::var(k).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d);
    let (cops, gang_n) = (env_n("STILWATER_SR2ROLES44_COPS", 3), env_n("STILWATER_SR2ROLES44_GANG", if variety47() { 2 } else { 1 })); // sr2peds47
    let mut out = Vec::new();
    for team in ["Police", "Brotherhood", "Samedi", "Ronin", "Playas"] { // sr2peds44: Playas = SR2 Saints (npc_saint_*)
        if pedmix53() && SR2_GANG_TEAMS53.contains(&team) { log::info!("peds53: SR2 gang team {team}: NOT loaded (PEDMIX53)"); continue; }
        let mut chars = sr_formats::sr2_charmesh::sr2_role_characters(&t, team);
        if team == "Police" {
            if chars.is_empty() { chars.push("npc_cop".into()); }
            chars.extend(sr_formats::sr2_charmesh::SR2_LAW_EXTRAS.iter().map(|s| s.to_string()));
        }
        let mut names = Vec::new();
        for (ci, ch) in chars.iter().enumerate() {
            let n = if team == "Police" && ch.eq_ignore_ascii_case("npc_cop") { cops } else { gang_n };
            for k in 0..n {
                for mut b in character_outfits(&inst, &t, &pools, ch, 1.0, 1, Some(mix(0x5244_4C45 ^ ((ci as u64) << 8) ^ k as u64))) {
                    b.role = Some(team);
                    b.name = format!("{}@{team}{k}", b.name);
                    names.push(b.name.clone());
                    out.push(b);
                }
            }
        }
        log::info!("sr2peds44 roles: {team}: characters {chars:?} -> bodies {names:?}");
    }
    log::info!("sr2peds44 roles: {} bodies in {:.1} s", out.len(), t0.elapsed().as_secs_f32());
    out
}

/// sr2peds44: STILWATER_SR2PEDS44_PAT=0 = old (pattern draws use material placeholder colours, tint overwritten).
pub(crate) fn pat44_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2PEDS44_PAT").map_or(true, |v| v.trim() != "0"))
}

fn skin_k() -> f32 { if crate::envc146::on() { static C146: std::sync::OnceLock<f32> = std::sync::OnceLock::new(); return *C146.get_or_init(skin_k_raw146); } skin_k_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn skin_k_raw146() -> f32 {
    std::env::var("STILWATER_SR2PEDS43_SKINK").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.4f32)
}

/// Stub: a box per SR2 bone segment (bone -> parent), rigid to the bone, in mesh space
/// (X-mirrored like SR1 meshes). Shows the retargeted SR2 skeleton walking.
pub(crate) fn stub_body(rig: &sr_anim::Rig, name: &str, tint: [f32; 3]) -> CpuBody {
    let mut verts = Vec::new();
    let mut indices = Vec::new();
    let bind = |i: usize| -rig.bones[i].inv_bind_translation;
    let mirror = |v: Vec3| Vec3::new(-v.x, v.y, v.z);
    for (i, b) in rig.bones.iter().enumerate() {
        let Some(p) = b.parent else { continue };
        if p >= rig.bones.len() || rig.bones[p].parent.is_none() { continue; }
        let (a, c) = (mirror(bind(p)), mirror(bind(i)));
        let len = (c - a).length();
        if !(0.02..0.6).contains(&len) { continue; } // skip helper bones far from their parent
        let r = if len > 0.25 { 0.05 } else { 0.03 };
        let dir = (c - a) / len;
        let side = if dir.y.abs() > 0.9 { Vec3::X } else { Vec3::Y };
        let u = dir.cross(side).normalize() * r;
        let w = dir.cross(u).normalize() * r;
        let base = verts.len() as u32;
        for (end, at) in [(a, 0), (c, 1)] {
            let _ = at;
            for (su, sw) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let pos = end + u * su + w * sw;
                let n = (u * su + w * sw).normalize();
                verts.push(SkinnedVertex { position: pos.into(), normal: n.into(), uv: [0.0, 0.0], joints: [p as u8, 0, 0, 0], weights: [1.0, 0.0, 0.0, 0.0] });
            }
        }
        for k in 0..4u32 {
            let (a0, a1, b0, b1) = (base + k, base + (k + 1) % 4, base + 4 + k, base + 4 + (k + 1) % 4);
            indices.extend_from_slice(&[a0, b0, a1, a1, b0, b1]);
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        indices.extend_from_slice(&[base + 4, base + 6, base + 5, base + 4, base + 7, base + 6]);
    }
    let n = indices.len() as u32;
    let part = CpuPart { name: "stub".into(), verts, indices, draws: vec![CpuDraw { first: 0, count: n, texture: None, tint, shade: EntityShade::Lit, alpha_cutoff: 0.0, sr2: None }], uv1: Vec::new(), uvd: Vec::new() };
    CpuBody { name: name.into(), lods: vec![vec![part]], textures: Vec::new(), weight: 1.0, female: None, cats: Vec::new(), role: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_respects_palette_limit() {
        // 100 bones, one triangle per bone pair
        let mut verts = Vec::new();
        let mut indices = Vec::new();
        for b in 0..100u32 {
            for _ in 0..3 {
                verts.push(SkinnedVertex { joints: [b as u8, ((b + 1) % 100) as u8, 0, 0], weights: [0.5, 0.5, 0.0, 0.0], ..Default::default() });
            }
            indices.extend_from_slice(&[b * 3, b * 3 + 1, b * 3 + 2]);
        }
        let n = indices.len() as u32;
        let p = CpuPart { name: "t".into(), verts, indices, draws: vec![CpuDraw { first: 0, count: n, texture: None, tint: [1.0; 3], shade: EntityShade::Lit, alpha_cutoff: 0.0, sr2: None }], uv1: Vec::new(), uvd: Vec::new() };
        let ch = split_part(&p, 64);
        assert!(ch.len() >= 2);
        let tris: usize = ch.iter().map(|c| c.1.len() / 3).sum();
        assert_eq!(tris, 100);
        for (v, i, d, s) in &ch {
            assert!(s.len() <= 64);
            assert!(i.iter().all(|x| (*x as usize) < v.len()));
            assert!(v.iter().all(|x| (x.joints[0] as usize) < s.len()));
            assert_eq!(d.iter().map(|d| d.count).sum::<u32>() as usize, i.len());
        }
    }

    /// sr2peds45: retail body -> CpuPart.uv1 differs from uv on cloth, split_part packs it exactly (sr2_pack_uv1 inverse).
    #[test]
    fn sr2peds45_uv1_packed() {
        let Some(rig2) = load_rig2() else { eprintln!("no SR2 rig, skipped"); return };
        let Some(b) = load_one_body(&rig2, "npc_business_male", 7) else { eprintln!("no body, skipped"); return };
        let p = &b.lods[0][0];
        assert_eq!(p.uv1.len(), p.verts.len());
        let diff = p.verts.iter().zip(&p.uv1).filter(|(v, u)| (v.uv[0] - u[0]).abs() + (v.uv[1] - u[1]).abs() > 1e-3).count();
        let (mut packed, mut total, mut maxerr) = (0usize, 0usize, 0f32);
        let mut umin = [f32::MAX; 2];
        let mut umax = [f32::MIN; 2];
        for (v, _, _, _) in split_part(p, sr_render::MAX_BONES) {
            for x in &v {
                total += 1;
                if x.joints[0] & 0x80 != 0 {
                    packed += 1;
                    // play150: as entity.wgsl skin_unpack: low 16 bits; since chmat86e bits 16..23 carry the decal UV set (joints[1] bit 7)
                    let wi = x.weights.map(|w| w as u32 & 0xffff);
                    let u = [(wi[2] as f32 - 32768.0) / 1024.0, (wi[3] as f32 - 32768.0) / 1024.0];
                    // nearest source vertex with the same position + uv -> check uv1 exact
                    let e = p.verts.iter().zip(&p.uv1).filter(|(s, _)| s.position == x.position && s.uv == x.uv).map(|(_, w)| (u[0] - w[0]).abs().max((u[1] - w[1]).abs())).fold(f32::MAX, f32::min);
                    if e < f32::MAX { maxerr = maxerr.max(e); }
                    for c in 0..2 { umin[c] = umin[c].min(u[c]); umax[c] = umax[c].max(u[c]); }
                    let w0 = wi[0] % 256 + wi[0] / 256 + wi[1] % 256 + wi[1] / 256;
                    assert!((250..=260).contains(&w0), "weight sum {w0}");
                }
            }
        }
        eprintln!("sr2peds45 TEST: {} verts, uv1!=uv on {diff}, packed {packed}/{total}, uv1 range {umin:?}..{umax:?}, max err {maxerr}", p.verts.len());
        assert!(diff > 0);
        assert!(uv1_45_on() && packed == total || !uv1_45_on() && packed == 0);
        assert!(maxerr < 2.0 / 1024.0);
    }

    /// sr2peds42: retail npc_business_male.cvtf (extracted copy) -> 14 variants, one outfit.
    #[test]
    fn cvtf_business_male() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s41/sr2/people12/meshes/npc_business_male.cvtf");
        let Ok(d) = std::fs::read(&p) else { eprintln!("no {p:?}, skipped"); return };
        let v = parse_cvtf(&d).expect("cvtf");
        assert_eq!(v.len(), 14);
        assert_eq!(v[0].slots.len(), 9);
        assert_eq!(v[0].slots[0].items[0].show, vec![1, 2, 9]);
        let (label, shown, all) = pick_outfit(&v, 7);
        eprintln!("sr2peds42 TEST: {label} shown {:?} mentioned {}", { let mut s: Vec<_> = shown.iter().collect(); s.sort(); s }, all.len());
        assert!(!shown.is_empty());
    }

    /// Real rigs: SR2 main rig vs SR1 ped rig name matches; bind pose retargets to the SR2 bind pose.
    #[test]
    fn retarget_bind_pose_is_identity() {
        let Some(rig2) = load_rig2() else { eprintln!("no SR2 rig, skipped"); return };
        // identity retarget on itself: bind palette -> bind palette
        let map: Vec<Option<usize>> = (0..rig2.bones.len()).map(Some).collect();
        let pal = vec![Mat4::IDENTITY; rig2.bones.len()];
        let out = retarget(&rig2, &pal, &rig2, &map, true);
        for m in &out {
            assert!(m.abs_diff_eq(Mat4::IDENTITY, 1e-3), "{m:?}");
        }
        let stub = stub_body(&rig2, "s", [1.0; 3]);
        let ch = split_part(&stub.lods[0][0], 64);
        eprintln!("sr2peds41 TEST: SR2 rig {} bones, stub {} verts -> {} chunks", rig2.bones.len(), stub.lods[0][0].verts.len(), ch.len());
    }
}

/// wear51: SR2 player body (sr2_wear.rs) builds its parts with the NPC path (same materials / colours).
pub(crate) fn mesh_to_lods51(mesh: &sr_formats::sr2_charmesh::Sr2CharMesh, keep: &dyn Fn(u16) -> bool, mdraws: &[crate::sr2_assets::Sr2Draw], schemes: &HashMap<u32, HashMap<String, [f32; 3]>>) -> Vec<Vec<CpuPart>> {
    mesh_to_lods(mesh, keep, &|_| None, mdraws, schemes, mirror())
}

/// wear51: the NPC mirror flag (STILWATER_SR2PEDS41_MIRROR) for the player retarget.
pub(crate) fn mirror51() -> bool {
    mirror()
}

// coord72b body72: dump retail character / variant xtbl records (morph sets) + morph banks of the tss01 cast.
#[cfg(test)]
mod body72 {
    #[test]
    #[ignore]
    fn body72_dump() {
        use sr_formats::sr2_tables::Sr2Install;
        let inst = Sr2Install::find_default().expect("install");
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s72/body72");
        let _ = std::fs::create_dir_all(&out);
        let dump = |e: &sr_formats::sr2_tables::XElem| { let mut s = String::new(); e.walk(&mut |x, d| { s.push_str(&format!("{}{} = {}\n", "  ".repeat(d), x.name, x.text())); }); s };
        for n in ["snpc_guards", "snpc_guards_cha", "npc_prison", "npc_prison_cha", "npc_prison_pre", "snpc_doctor", "snpc_doctor_cha", "npc_cop", "npc_cop_cha", "npc_cop_pre", "snpc_carlos_jail_cha", "npc_prisoner", "npc_prisoner_cha", "player_creation", "characters"] {
            match inst.xtbl(n) {
                Ok(x) => { let s: String = x.records().iter().map(|r| dump(r)).collect(); println!("body72 xtbl {n}: {} records {} bytes", x.records().len(), s.len()); let _ = std::fs::write(out.join(format!("{n}.txt")), s); }
                Err(e) => println!("body72 xtbl {n}: {e}"),
            }
        }
        for m in ["snpc_guards", "npc_prison", "npc_cop", "snpc_doctor", "cmbod_human", "npc_prisoner"] {
            for cand in [format!("{m}_pc"), m.to_string()] {
                if let Ok(mo) = sr_formats::sr2_morph::load_sr2_morph(&inst, &cand) { println!("body72 morph {cand}: {} hashes {:08x?}", mo.hashes().len(), &mo.hashes()[..mo.hashes().len().min(40)]); break; }
            }
        }
        let names = ["body fat +", "body fat -", "body fat", "body muscle", "body muscle +", "body muscle -", "body gender male", "body gender female", "body height", "fat", "muscle", "thin", "skinny", "big"];
        for n in names { println!("body72 crc '{n}' = {:08x}", sr_formats::sr2_charmesh::sr2_name_crc(n)); }
        for bank in ["npc_cop", "npc_prisoner", "snpc_guards", "snpc_doctor"] {
            let Ok(mo) = sr_formats::sr2_morph::load_sr2_morph(&inst, bank) else { continue };
            for (si, sec) in mo.sections.iter().enumerate() { for t in sec { let mx = t.deltas.iter().map(|d| (d.dpos[0]*d.dpos[0]+d.dpos[1]*d.dpos[1]+d.dpos[2]*d.dpos[2]).sqrt()).fold(0f32, f32::max); let ymin = t.deltas.iter().map(|d| d.vertex).min().unwrap_or(0); if t.deltas.len() > 300 || si == 0 && bank != "snpc_doctor" && bank != "snpc_guards" { println!("body72 tgt {bank} s{si} {:08x}: {} deltas max {mx:.4} m pos_scale {:?} vmin {ymin}", t.hash, t.deltas.len(), t.pos_scale); } } }
            println!("body72 bank {bank} part_counts {:?}", mo.part_counts);
        }
        for (bank, sets) in [("snpc_guards", &["morphs", "barney", "fred"][..]), ("npc_cop", &["black/white male buff", "black/white male fat", "all races female slender", "asian/hispanic male average"][..]), ("npc_prisoner", &["black man", "white man", "black 2", "white 2"][..]), ("snpc_doctor", &["white male", "black male", "female"][..])] {
            let Ok(mo) = sr_formats::sr2_morph::load_sr2_morph(&inst, bank) else { continue };
            for s in sets { let h = sr_formats::sr2_charmesh::sr2_name_crc(s); let t = mo.sections[0].iter().find(|t| t.hash == h); println!("body72 set {bank} '{s}' {h:08x}: {}", t.map_or("NOT IN BANK".to_string(), |t| { let mx = t.deltas.iter().map(|d| (d.dpos[0]*d.dpos[0]+d.dpos[1]*d.dpos[1]+d.dpos[2]*d.dpos[2]).sqrt()).fold(0f32, f32::max); format!("{} deltas, max {:.3} m", t.deltas.len(), mx) })); }
        }
    }
}

// body73: raw retail files of the tss01 cast (pcm_pc = per-character morph sets?) for offline analysis.
#[cfg(test)]
mod body73t {
    #[test]
    #[ignore]
    fn body73_raw() {
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().expect("install");
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s73/body73/raw");
        let _ = std::fs::create_dir_all(&out);
        for c in ["snpc_guards", "npc_cop", "npc_prisoner", "snpc_doctor", "snpc_cop", "npc_prison", "cmbod_human_pc", "cmbod_human", "snpc_carlos_jail"] {
            for ext in ["pcm_pc", "morph_pc", "cmesh_pc", "sim_pc"] {
                let n = format!("{c}.{ext}");
                match inst.read(&n) { Some(d) => { println!("body73 raw {n}: {} bytes", d.len()); let _ = std::fs::write(out.join(&n), &d); } None => println!("body73 raw {n}: none") }
            }
        }
        for c in ["snpc_guards", "npc_cop", "npc_prisoner", "snpc_doctor"] {
            let (Some(cpu), Some(gpu)) = (inst.read(&format!("{c}.cmesh_pc")), inst.read(&format!("{c}.g_cmesh_pc"))) else { continue };
            let Ok(m) = sr_formats::sr2_charmesh::parse_sr2_charmesh(&cpu, &gpu) else { continue };
            for (li, l) in m.lods.iter().enumerate().take(2) {
                let mut b = Vec::new();
                for v in &l.vertices { for k in 0..3 { b.extend_from_slice(&v.pos[k].to_le_bytes()); } for k in 0..3 { b.extend_from_slice(&v.normal[k].to_le_bytes()); } }
                println!("body73 lod {c} {li}: {} verts", l.vertices.len());
                let _ = std::fs::write(out.join(format!("{c}.lod{li}.f32")), &b);
                let ib: Vec<u8> = l.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
                let _ = std::fs::write(out.join(format!("{c}.lod{li}.idx")), &ib);
            }
        }
        if let Ok(mo) = sr_formats::sr2_morph::load_sr2_morph(&inst, "cmbod_human_pc") {
            for n in ["body fat +", "body fat -", "body muscle", "body gender female"] {
                let h = sr_formats::sr2_charmesh::sr2_name_crc(n);
                for t in mo.sections[0].iter().filter(|t| t.hash == h) { let mx = t.deltas.iter().map(|d| (d.dpos[0]*d.dpos[0]+d.dpos[1]*d.dpos[1]+d.dpos[2]*d.dpos[2]).sqrt()).fold(0f32, f32::max); println!("body73 cmbod '{n}': {} deltas max {mx:.4} m ps {:?}", t.deltas.len(), t.pos_scale); }
            }
        }
    }
}

/// crowd141 #211 FROZEN141 diag (USER s140: two ambient peds standing stiff in a T-pose on the road, animate again when
/// the player comes close): logs once per ped and body kind when its pose has not changed for 2 s while it is alive (an
/// animated ped never holds a bit-identical pose). sr2 = None: the SR1 palette; Some(skin, native clip, lod): the SR2 body.
/// Log only. STILWATER_FROZEN141=0 = off.
fn frozen141(members: &[Member], presets: &[crate::entities::GpuChar], cam: Vec3, dt: f32, sr2: Option<(&[Mat4], bool, usize)>) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| !std::env::var("STILWATER_FROZEN141").is_ok_and(|v| v.trim() == "0")) { return; }
    static ST: std::sync::Mutex<Option<HashMap<(u64, bool), (f32, f32, bool)>>> = std::sync::Mutex::new(None);
    let Ok(mut g) = ST.lock() else { return };
    let map = g.get_or_insert_with(HashMap::new);
    for m in members {
        let pal: &[Mat4] = match sr2 { Some((s, _, _)) => s, None => &m.palette };
        if pal.is_empty() || m.dead.is_some() { continue; }
        let h: f32 = pal.iter().map(|x| x.w_axis.x + x.w_axis.y * 1.3 + x.w_axis.z * 1.7 + x.x_axis.y * 0.7 + x.z_axis.x * 0.3).sum();
        let e = map.entry((m.id, sr2.is_some())).or_insert((h, 0.0, false));
        if (e.0 - h).abs() > 1e-6 { *e = (h, 0.0, false); continue; }
        e.1 += dt;
        if e.1 > 2.0 && !e.2 {
            e.2 = true;
            let preset = presets.get(m.preset).map_or("?", |c| c.preset.as_str());
            let rest = presets.get(m.preset).is_some_and(|c| c.ch.rig.bones.len() == m.palette.len() && m.palette.iter().all(|x| x.abs_diff_eq(Mat4::IDENTITY, 1e-4)));
            log::info!("crowd141 FROZEN {} ped {} ({preset}) still {:.1} s at ({:.1},{:.1},{:.1}) d {:.0} m | native {:?} lod {:?} | speed {:.2} idle {:.1} route {} flee {} | clip {:?} t {:.2} rag {} busy {} frozen {} fade {:.2} | life {:?} | sr1 identity {rest}",
                if sr2.is_some() { "SR2" } else { "SR1" }, m.id, e.1, m.walker.pos.x, m.walker.pos.y, m.walker.pos.z, (m.walker.pos - cam).length(),
                sr2.map(|x| x.1), sr2.map(|x| x.2), m.walker.speed, m.walker.idle, m.walker.route.len(), m.walker.flee_from.is_some(),
                m.react.clip, m.react.t, m.react.rag.is_some(), m.react.busy(), m.frozen, m.fade38, m.life.act);
        }
    }
    if map.len() > 4000 { map.clear(); }
}
