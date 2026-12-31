// SPDX-License-Identifier: Apache-2.0
//! The cutscene player in the exe: loads a [`CutsceneDef`] plus its actors
//! (shared character code) and clips on a worker thread, then plays it on one
//! clock: camera from the CSC track, actors at their per-shot slate positions
//! with their per-shot clips (clip time = cutscene time - start of the shot
//! that started the clip), fades, letterbox, skip.

use super::def::{self, CutsceneDef};
use crate::arsenal;
use crate::combat::{self, Hand, WeaponMesh};
use crate::entities::{GpuChar, LoadedChar, load_char, upload_char};
use glam::{Mat4, Vec3};
use sr_render::{EntityInstance, FlyCamera, GpuModel, Renderer, TextureData};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

/// Letterbox bar height (fraction of the screen height per bar). GUESSED.
pub const LETTERBOX: f32 = 0.11;
/// cutscene10: saintsrow.lua fades in over 1 s after tss_intro (fade_in(1)).
const OUTRO_FADE: f32 = 1.0;
/// Letterbox slide time (s). GUESSED.
const LETTERBOX_FADE: f32 = 0.5;

enum Msg {
    Def(Result<CutsceneDef, String>),
    Char(String, Box<LoadedChar>),
    Clip(String, sr_anim::Anim),
    Idle105(String, String), // idle105: (preset, its anim set's retail 'stand' clip)
    ActSeq112(String, Vec<super::actseq112::Event>), // actseq112: (actor key, resolved play_action_sequence events)
    Face(String, Box<super::faces::FaceRig>), // face16
    // s10-tss_props: decoded rigid mesh for a CTS +Item / Lua equip.
    Prop(String, String, WeaponMesh, Vec<(String, Arc<sr_formats::peg::DecodedTexture>)>, bool), // hand104: retail weapons.xtbl 'left hand' flag
    Done,
}

/// What the overlay shows this frame.
#[derive(Clone, Debug, Default)]
pub struct Cinema {
    /// Bar height, fraction of the screen height (each bar).
    pub letterbox: f32,
    /// Black alpha.
    pub fade: f32,
    pub subtitle: Option<String>,
    pub hint: Option<String>,
}

pub struct Cutscene {
    pub name: String,
    rx: Option<Receiver<Msg>>,
    pub def: Option<CutsceneDef>,
    chars: HashMap<String, GpuChar>,
    clips: HashMap<String, sr_anim::Anim>,
    idle105: HashMap<String, String>, // idle105: preset key -> stand clip (no clip = loop this, not the T-pose)
    actseq112: HashMap<String, Vec<super::actseq112::Event>>, // actseq112: actor key -> action-sequence events
    pub error: Option<String>,
    loaded: bool,
    pub t: f32,
    finished: bool,
    /// coord13: wall-clock anchor (Instant, t at that instant). t = anchor_t + real elapsed time, independent of
    /// frame rate and frame hitches; reset by seek/pause so playback resumes from the current t.
    wall: Option<(std::time::Instant, f32)>,
    /// Per actor: model transform + palette (None = not shown).
    poses: Vec<Option<(Mat4, Vec<Mat4>, Vec<Mat4>)>>,
    // s10-tss_props: actor/item -> uploaded rigid held prop.
    held: HashMap<String, (GpuModel, Hand)>,
    /// front26: actor/item -> muzzle point (mesh space) of a held firearm.
    held_muzzle: HashMap<String, Vec3>,
    /// front26: cutscene t up to which soundtrack gunshots were turned into effects, round-robin shooter index.
    fx_t: f32,
    fx_rr: usize,
    /// feet120 (cine120 #71/#78): per actor (authored segment key, latched lift m); cleared by seek.
    feet120: Vec<Option<(usize, f32)>>,
    // cutscene11: keep held-prop textures alive (the renderer only holds weak refs, as combat.rs _textures)
    held_tex: Vec<Arc<sr_render::GpuTexture>>,
    logged_shot: Option<usize>,
    /// cutscene10: time of day handed to the app once (start / end).
    tod_sent: (bool, bool),
    /// cutscene10: black after the end (saintsrow_main fade_in(1)), seconds left.
    outro: f32,
    /// coord13: wall-clock start of the post-cutscene fade (frame-rate independent).
    outro_wall: Option<std::time::Instant>,
    /// cutscene10: soundtrack (STILWATER_CS_AUDIO=1).
    audio: Option<super::audio_cs::CsAudio>,
    packs_dir: Option<PathBuf>,
    /// scene15: warm-up after loading: the clock stays at 0 (screen black) until the soundtrack is decoded and
    /// frame times settle (first-use GPU uploads / streaming around the scene camera), so the opening second
    /// is not played as a slideshow and the first line of dialogue is not cut. (start instant, stable frames, done)
    warm: (Option<std::time::Instant>, u32, bool),
    /// face16: morph banks + per-actor curve state (lip sync).
    faces: super::faces::FaceState,
    /// scene24: set by the app each frame: the scene's interior chunks are resident (warm-up waits for it).
    pub world_ready: bool,
    /// load30: loader messages taken out early by `prefetch_tick` (handled by the first `receive`).
    stash: Vec<Msg>,
    warm_max: f32, // load30
}

/// scene15: warm-up release: this many consecutive frames under WARM_DT, soundtrack ready, or WARM_MAX seconds.
const WARM_FRAMES: u32 = 8;
const WARM_DT: f32 = 0.075;
const WARM_MAX: f32 = 4.0; // scene24: 3 -> 4 s (interior chunk streaming)

fn key(s: &str) -> String {
    s.to_ascii_lowercase()
}

/// scene17: chars key of an actor's OWN body (presets shared by several actors with face curves get one
/// body per actor, else they share one vertex buffer and steal / flicker each other's lip sync).
fn actor_key(name: &str) -> String {
    format!("@{}", name.to_ascii_lowercase())
}

/// scene17: the body an actor is drawn with (own body if it has one, else the shared preset body).
fn body_for<'a>(chars: &'a HashMap<String, GpuChar>, a: &def::ActorDef) -> Option<&'a GpuChar> {
    chars.get(&actor_key(&a.name)).or_else(|| chars.get(&key(&a.preset)))
}

impl Cutscene {
    /// scene25: ambient peds/traffic within this distance of the cutscene camera or any actor are hidden while the
    /// cutscene plays (0 = off). STILWATER_CS_CLEAR=0 off, STILWATER_CS_CLEAR_R=<m> radius (default 40, GUESSED).
    pub fn clear_radius() -> f32 {
        static R: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
        *R.get_or_init(|| {
            if std::env::var("STILWATER_CS_CLEAR").as_deref() == Ok("0") { return 0.0; }
            std::env::var("STILWATER_CS_CLEAR_R").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(40.0)
        })
    }

    /// Start loading `name` (e.g. `lc01_scene01`) from the packfiles folder.
    pub fn new(packs_dir: Option<PathBuf>, name: &str) -> Self {
        let mut c = Self {
            name: name.to_owned(),
            rx: None,
            def: None,
            chars: HashMap::new(),
            clips: HashMap::new(),
            idle105: HashMap::new(),
            actseq112: HashMap::new(), // actseq112
            error: None,
            loaded: false,
            t: 0.0,
            finished: false,
            wall: None, // coord13
            poses: Vec::new(),
            held: HashMap::new(),
            held_muzzle: HashMap::new(),
            fx_t: 0.0,
            fx_rr: 0,
            feet120: Vec::new(), // cine120
            held_tex: Vec::new(),
            logged_shot: None,
            tod_sent: (false, false),
            outro: OUTRO_FADE,
            outro_wall: None, // coord13
            audio: None,
            packs_dir: packs_dir.clone(),
            warm: (None, 0, false), // scene15
            faces: Default::default(), // face16
            world_ready: true, // scene24
            stash: Vec::new(), // load30
            warm_max: WARM_MAX, // load30
        };
        let Some(dir) = packs_dir else {
            c.error = Some("no packfiles".into());
            return c;
        };
        let (tx, rx) = channel();
        let n = name.to_owned();
        let ok = std::thread::Builder::new()
            .name("cutscene".into())
            .spawn(move || {
                let packs = match sr_formats::vpp::PackSet::open_dir(&dir) {
                    Ok(p) => Arc::new(p),
                    Err(e) => {
                        let _ = tx.send(Msg::Def(Err(format!("packfiles: {e}"))));
                        return;
                    }
                };
                let mut d = def::load(&packs, &n);
                if let Ok(d) = &mut d { def::cast143(&sr_character::Assets::from_packset(packs.clone()), d); } // bugs143 CAST143 (#220)
                let todo = d.as_ref().ok().cloned();
                if tx.send(Msg::Def(d)).is_err() {
                    return;
                }
                let Some(d) = todo else { return };
                let assets = sr_character::Assets::from_packset(packs);
                let mut presets: Vec<String> = d.actors.iter().map(|a| a.preset.clone()).collect();
                presets.sort();
                presets.dedup();
                let mut rigged: std::collections::HashSet<String> = Default::default(); // scene17: presets with a face rig
                let mut sets105: Vec<(String, String)> = Vec::new(); // idle105: (preset, anim set)
                for p in presets {
                    match load_char(&assets, &p) {
                        Ok(mut c) => {
                            if !d.actors.iter().filter(|a| a.preset.eq_ignore_ascii_case(&p)).all(|a| a.rigid_prop) { sets105.push((p.clone(), c.ch.anim_set.clone())); } // idle105
                            prop_paint(&assets, &p, &mut c); // cutscene10
                            if super::faces::enabled() && let Some(r) = super::faces::build(&assets, &c.ch) {
                                rigged.insert(key(&p)); // scene17
                                let _ = tx.send(Msg::Face(p.clone(), Box::new(r))); // face16
                            }
                            let _ = tx.send(Msg::Char(p, Box::new(c)));
                        }
                        Err(e) => log::warn!("cutscene: actor preset {p}: {e:#}"),
                    }
                }
                let mut curved: std::collections::HashSet<String> = Default::default(); // scene17
                for a in &d.actors {
                    for clip in a.clips() {
                        match assets.anim(clip) {
                            Ok(anim) => {
                                if anim.aux.as_ref().is_some_and(|x| x.records.iter().any(|r| r.keys.iter().any(|k| k.1 != 0.0))) {
                                    curved.insert(key(clip));
                                }
                                let _ = tx.send(Msg::Clip(clip.to_owned(), anim));
                            }
                            Err(e) => log::warn!("cutscene: clip {clip}: {e}"),
                        }
                    }
                }
                // idle105 (s105, USER SR1 #6/#7): extras animated only by scripted_eventN play_action_sequence (tss01
                // CS_stander01..04 'stand', not executed by our Lua parse) had no clip -> bind pose = T-pose (and a lone
                // T-pose hand sticking out beside the tree). Load each anim set's retail 'stand' state (Anim_Set table,
                // GML1 stand = gml1_bs_sd VERIFIED) and loop it wherever an actor has no clip yet.
                if idle105_on() {
                    let mut done: HashMap<String, Option<String>> = HashMap::new();
                    for (p, set) in &sets105 {
                        let k = set.to_ascii_lowercase();
                        if !done.contains_key(&k) {
                            let got = match assets.locomotion_clip(set, sr_character::Locomotion::Idle) {
                                Ok((name, anim)) => { let _ = tx.send(Msg::Clip(name.clone(), anim)); Some(name) }
                                Err(e) => { log::warn!("idle105: {set}: {e}"); None }
                            };
                            done.insert(k.clone(), got);
                        }
                        if let Some(Some(name)) = done.get(&k) { let _ = tx.send(Msg::Idle105(p.clone(), name.clone())); }
                    }
                    log::info!("idle105: stand clips {:?}", done);
                }
                // actseq112: scripted_eventN play_action_sequence names -> the actor's anim-set clips (retail table).
                if super::actseq112::on() {
                    let mut sent: std::collections::HashSet<String> = Default::default();
                    for a in d.actors.iter().filter(|a| !a.actseq.is_empty() && !a.rigid_prop && a.ambient.is_none() && a.shots.iter().all(|(_, _, c)| c.is_none())) {
                        let Some((_, set)) = sets105.iter().find(|(p, _)| p.eq_ignore_ascii_case(&a.preset)) else { continue };
                        let mut events = Vec::new();
                        for (t, entries) in &a.actseq {
                            let mut steps = Vec::new();
                            for e in entries {
                                match e {
                                    Err(w) => steps.push(super::actseq112::Step::Wait(*w)),
                                    Ok(n) => match super::actseq112::resolve(&assets.tables, set, n) {
                                        Some((clip, state)) => {
                                            if sent.insert(key(&clip)) {
                                                match assets.anim(&clip) {
                                                    Ok(anim) => { let _ = tx.send(Msg::Clip(clip.clone(), anim)); }
                                                    Err(e) => log::warn!("actseq112: {} {n:?} clip {clip}: {e}", a.name),
                                                }
                                            }
                                            log::info!("actseq112: {} at {t:.2} s {n:?} -> {clip} ({})", a.name, if state { "state" } else { "action" });
                                            steps.push(super::actseq112::Step::Clip(clip, state));
                                        }
                                        None => log::warn!("actseq112: {} ({set}): no state/action {n:?}", a.name),
                                    },
                                }
                            }
                            events.push(super::actseq112::Event { t: *t, steps });
                        }
                        let _ = tx.send(Msg::ActSeq112(key(&a.name), events));
                    }
                }
                // scene17: presets shared by several actors where any of them has face curves: every actor
                // after the first gets its own body (own vertex buffer) so mouths are per actor.
                if super::faces::enabled() {
                    let group_curved = |pk: &str| d.actors.iter().any(|b| key(&b.preset) == pk && b.clips().any(|c| curved.contains(&key(c))));
                    let mut first: std::collections::HashSet<String> = Default::default();
                    for a in d.actors.iter().filter(|a| !a.is_player() && !a.rigid_prop) {
                        let pk = key(&a.preset);
                        if first.insert(pk.clone()) || !rigged.contains(&pk) || !group_curved(&pk) {
                            continue;
                        }
                        match load_char(&assets, &a.preset) {
                            Ok(mut c) => {
                                prop_paint(&assets, &a.preset, &mut c);
                                log::info!("scene17: {} gets its own {} body (shared preset with face curves)", a.name, a.preset);
                                let _ = tx.send(Msg::Char(actor_key(&a.name), Box::new(c)));
                            }
                            Err(e) => log::warn!("scene17: own body {} {}: {e:#}", a.name, a.preset),
                        }
                    }
                }
                // s10-tss_props: the CTS owns the initial items; Lua adds
                // shot-specific equips. Resolve only meshes present in data.
                let mut wanted: Vec<(String, String)> = Vec::new();
                for a in &d.actors {
                    for (_, item) in a.items.iter().filter(|(_, i)| !i.trim().is_empty()) { // csp112: set_human_cutscene_weapon("") = empty hands
                        if !wanted.iter().any(|(actor, x)| actor.eq_ignore_ascii_case(&a.name) && x.eq_ignore_ascii_case(item)) {
                            wanted.push((a.name.clone(), item.clone()));
                        }
                    }
                }
                // cut32 (user s32 item 2): retail items_inventory.xtbl Mesh/Filename first, as combat.rs does for the
                // player (VERIFIED: beretta = cut_pistol, desert eagle = saharafalcon, ak47 = cut_ak47); the old
                // name table used p_glock21c as a stand-in for both pistols. STILWATER_CUT32=0 = old table only.
                let inv_items = if super::cut32_on() { arsenal::inventory_items(&assets.tables) } else { Default::default() };
                // hand104 (user s104: SR1 intro hustler holds the watchcase in the wrong hand): retail weapons.xtbl Flags 'left hand'
                // (VERIFIED: watchcase + pimpcup have it without an L suffix; ak47L briefcaseL cellphone1l cellphoneL glockL knifel
                // lighterL mac10L magnumL also have it). STILWATER_HAND104=0 = old name rule only (ends with l).
                let left104: Vec<String> = if super::hand104_on() { sr_gameplay::Weapon::load_all(&assets.tables).map(|w| w.into_iter().filter(|w| w.flags.iter().any(|f| f.trim().eq_ignore_ascii_case("left hand"))).map(|w| w.name.trim().to_ascii_lowercase()).collect()).unwrap_or_default() } else { Vec::new() };
                for (actor, item) in wanted {
                    let mut candidates: Vec<String> = inv_items.get(&item.trim().to_ascii_lowercase()).and_then(|i| i.0.clone()).into_iter().collect();
                    candidates.extend(arsenal::mesh_names(&item).iter().map(|x| (*x).to_owned()));
                    let direct = format!("{}.smesh_xbox2", item.to_ascii_lowercase().replace(' ', "_"));
                    if !candidates.iter().any(|x| x.eq_ignore_ascii_case(&direct)) { candidates.push(direct); }
                    let Some(file) = candidates.into_iter().find(|x| assets.exists(x)) else {
                        log::warn!("cutscene: held item {item:?} for {actor} has no mesh");
                        continue;
                    };
                    let Ok(bytes) = assets.read(&file) else { continue };
                    let Ok(mesh) = WeaponMesh::parse(&file, &bytes) else { continue };
                    let stem = file.trim_end_matches(".smesh_xbox2");
                    let pegs = vec![format!("{stem}.peg_xbox2"), "always_loaded.peg_xbox2".to_owned(), "pc_body.peg_xbox2".to_owned()];
                    let textures: Vec<_> = mesh.draws.iter().flat_map(|d| [d.texture.as_deref(), d.spec.as_deref()]).flatten().filter_map(|n| Some((n.to_owned(), assets.texture(&pegs, n)?))).collect(); // cine121 WPN121: + spec maps
                    // cutscene11: draw texture name is the upload key (as combat.rs)
                    log::info!("cutscene11: held {item:?} for {actor}: {file} ({} draws, {} textures) bbox {:.3?}..{:.3?}", mesh.draws.len(), textures.len(), mesh.min, mesh.max); // cut32: bbox
                    let left = left104.iter().any(|n| n.eq_ignore_ascii_case(item.trim())); // hand104
                    if left { log::info!("hand104: {actor} holds {item:?} in the LEFT hand (weapons.xtbl left hand)"); }
                    let _ = tx.send(Msg::Prop(actor, item, mesh, textures, left));
                }
                // tag118: SR1 #24 cutscene-authored decals (tss_intro ROLLERZ tag) = mesh objects of the scene effects.
                if super::tag118::on() {
                    let slate = d.slate_at_shot(0).map(str::to_owned).or_else(|| d.slates.first().map(|s| s.name.clone())).unwrap_or_default();
                    for dc in super::tag118::scene_decals(&assets, &d.name) {
                        let mesh = super::tag118::model(&dc, &|p| d.world_slate(&slate, p), &|v| d.world_dir_slate(&slate, v));
                        let textures: Vec<_> = super::tag118::texture(&assets, &dc).into_iter().collect();
                        let _ = tx.send(Msg::Prop(super::tag118::KEY.to_owned(), dc.texture.clone(), mesh, textures, false));
                    }
                }
                // spray118: SR1 #25 retail paint puffs (cs_tss_intro_02 alpha-keyed cards on the tag) -> particle cards; texture via Msg::Prop.
                if super::spray118::on() {
                    let slate = d.slate_at_shot(0).map(str::to_owned).or_else(|| d.slates.first().map(|s| s.name.clone())).unwrap_or_default();
                    if let Some(t) = super::spray118::load(&assets, &d.name, &|p| d.world_slate(&slate, p), &|v| d.world_dir_slate(&slate, v)) {
                        let _ = tx.send(Msg::Prop(super::spray118::KEY.to_owned(), super::spray118::TEX.to_owned(), super::spray118::carrier(), vec![t], false));
                    }
                }
                // flash118: SR1 #26 retail muzzle flashes (cs_tss_intro_0N emitter groups, rate-keyed) -> shot times + positions.
                // csfx118: the scene's cutscene.xtbl custom_vfx list (keys + shot start, slate of that shot); =0: tss_intro only
                let vfx118 = if super::flash118::on() || super::fx118::on() { super::csfx118::list(&assets, &d.name, &|i| d.camera.shots.get(i).map(|s| s.start)) } else { Vec::new() };
                let slate118 = |shot: usize| d.slate_at_shot(shot).map(str::to_owned).or_else(|| d.slates.first().map(|s| s.name.clone())).unwrap_or_default();
                if super::flash118::on() {
                    super::flash118::load(&assets, &d.name, &vfx118, &|shot, p| d.world_slate(&slate118(shot), p));
                }
                // fx118: SR1 #36 remaining retail scene effects (cs_tss_intro_0N emitter groups: blood, debris, glass, fire, mist).
                if super::fx118::on() {
                    super::fx118::load(&assets, &d.name, &vfx118, &|shot, p| d.world_slate(&slate118(shot), p), &|shot, v| d.world_dir_slate(&slate118(shot), v));
                }
                let _ = tx.send(Msg::Done);
            })
            .is_ok();
        if ok {
            c.rx = Some(rx);
        } else {
            c.error = Some("cannot start loader".into());
        }
        c
    }

    fn receive(&mut self, renderer: &mut Renderer) {
        let stash = std::mem::take(&mut self.stash); // load30
        let Some(rx) = &self.rx else { return };
        for m in stash.into_iter().chain(std::iter::from_fn(|| rx.try_recv().ok())) {
            match m {
                Msg::Def(Ok(d)) => {
                    super::intro113::set_scene(&d.name); // intro113
                    log::info!(
                        "cutscene {}: {:.2} s, {} shots {:?}, actors {:?}, slate {:?}, audio {:?}, chunks {:?}",
                        d.name,
                        d.duration(),
                        d.camera.shots.len(),
                        d.camera.shots.iter().map(|s| (s.start * 100.0).round() / 100.0).collect::<Vec<_>>(),
                        d.actors.iter().map(|a| format!("{}={}", a.name, a.preset)).collect::<Vec<_>>(),
                        d.slate_origin,
                        d.audio,
                        d.chunks
                    );
                    if !d.other_calls.is_empty() {
                        log::info!("cutscene {}: ignored Lua calls {:?}", d.name, d.other_calls);
                    }
                    self.poses = vec![None; d.actors.len()];
                    self.faces.actor_clip = vec![None; d.actors.len()]; // face16
                    if let Some(cue) = d.audio.as_deref().filter(|_| super::audio_cs::enabled()) {
                        self.audio = Some(super::audio_cs::CsAudio::new(self.packs_dir.clone(), cue)); // cutscene10
                    }
                    self.def = Some(d);
                }
                Msg::Def(Err(e)) => {
                    log::error!("cutscene {}: {e}", self.name);
                    self.error = Some(e);
                }
                Msg::Char(p, c) => {
                    // cutscene9: texture coverage per actor (props looked untextured).
                    let names = c.ch.texture_names();
                    let have: Vec<String> = c.textures.iter().map(|t| t.name.to_ascii_lowercase()).collect();
                    let miss: Vec<String> = names.iter().filter(|n| !have.contains(&n.to_ascii_lowercase())).cloned().collect();
                    log::info!("cutscene: actor {p} textures {}/{} missing {:?}", have.len(), names.len(), miss);
                    if p.to_ascii_lowercase().starts_with("cs_") {
                        // cutscene10: prop materials (car paint lookup)
                        for part in &c.ch.parts {
                            for m in &part.materials {
                                log::info!("cutscene10: prop {p} {} mat {:08x} shader {:08x} {:?} diffuse {:?} tint {:.2?}", part.mesh, m.id, m.shader, m.kind, m.diffuse, &m.tint[..3]);
                            }
                        }
                    }
                    if let Some(g) = upload_char(renderer, *c) {
                        // s13-cs_lc01: rigid cmesh props deliberately use
                        // load_char/upload_char, so their material table and
                        // authored animation clip follow the normal path.
                        if let Some(d) = &self.def
                            && d.actors.iter().any(|a| a.preset.eq_ignore_ascii_case(&p) && a.rigid_prop)
                        {
                            log::info!("cutscene: rigid prop {p} loaded textured and will use its CTS clip");
                        }
                        log::info!("cutscene: actor {p} ready ({} bones)", g.ch.rig.bones.len());
                        self.chars.insert(key(&p), g);
                    }
                }
                Msg::Face(p, r) => {
                    self.faces.rigs.insert(key(&p), *r); // face16
                }
                Msg::Clip(n, a) => {
                    self.clips.insert(key(&n), a);
                }
                Msg::Idle105(p, n) => {
                    self.idle105.insert(key(&p), n);
                }
                Msg::ActSeq112(a, ev) => {
                    self.actseq112.insert(a, ev); // actseq112
                }
                Msg::Prop(actor, item, mesh, textures, left104) => {
                    for (n, t) in textures {
                        self.held_tex.push(renderer.upload_texture(&TextureData::from_rgba(&n, t.width as u32, t.height as u32, t.rgba.clone())));
                    }
                    let hand = if left104 || item.to_ascii_lowercase().ends_with('l') { Hand::Left } else { Hand::Right }; // hand104
                    if let Some(model) = renderer.upload_model(&mesh.name, &mesh.vertices, &mesh.indices, &mesh.draws) {
                        if is_firearm(&item) {
                            self.held_muzzle.insert(format!("{}\0{}", key(&actor), key(&item)), mesh.muzzle()); // front26
                        }
                        self.held.insert(format!("{}\0{}", key(&actor), key(&item)), (model, hand));
                    }
                }
                Msg::Done => {
                    self.loaded = true;
                    // scene14: ambient clip check (missing = bind pose) + mover speeds.
                    if let Some(d) = &self.def {
                        for a in &d.actors {
                            let Some(x) = &a.ambient else { continue };
                            let info: Vec<String> = x.clips.iter().chain(std::iter::once(&x.idle)).map(|c| match self.clips.get(&key(c)) {
                                Some(an) => format!("{c} {:.2}s root {:.2}m", an.duration(), an.root_motion_translation.length()),
                                None => format!("{c} MISSING"),
                            }).collect();
                            log::info!("scene14 ambient {} mode {:?}: {:?}", a.name, x.speed, info);
                        }
                    }
                    if std::env::var_os("STILWATER_CS_ANALYZE").is_some() && let Some(d) = &self.def {
                        analyze_continuity(d, &self.chars, &self.clips); // scene13
                    }
                    if std::env::var_os("STILWATER_FACE_DEBUG").is_some() && let Some(d) = &self.def {
                        face_coverage(d, &self.faces.rigs, &self.chars, &self.clips); // scene17
                    }
                    if let Some(d) = &self.def {
                        for a in &d.actors {
                            for (shot, _, clip) in &a.shots {
                                if let (Some(c), Some(s)) = (clip, d.camera.shots.get(*shot)) {
                                    let clip = self.clips.get(&key(c));
                                    let dur = clip.map(|x| x.duration());
                                    log::info!("cutscene: {} shot {} [{:.2}..{:.2}] {c} clip {:?} s", a.name, shot + 1, s.start, s.end, dur);
                                    if let Some(x) = clip {
                                        // scene16: which root path does this clip take, and how far is the linear fallback off the track?
                                        let total = x.root_motion_translation;
                                        let mo = x.motion.as_ref().and_then(|m| Some((m.position_at(0.0)?, m.position_at(x.ticks as f32)?, m.pos_times.len())));
                                        let mut lag = 0.0f32;
                                        if let Some((m0, _, _)) = mo && let Some(m) = &x.motion {
                                            for i in 0..=40 { let u = i as f32 / 40.0; if let Some(p) = m.position_at(u * x.ticks as f32) { lag = lag.max(((p - m0) - total * u).length()); } }
                                        }
                                        let path = if total.length() < 1e-4 { "none" } else if mo.is_some_and(|(a0, b0, _)| ((b0 - a0) - total).length() < 0.05 + 0.1 * total.length()) { "track" } else { "LINEAR" };
                                        if path == "LINEAR" { log::warn!("scene16 root {} shot {} {c}: path {path} total {:?} ({:.2} m) motion {:?} lin-vs-track max {:.2} m bone0 track {}", a.name, shot + 1, total, total.length(), mo, lag, x.tracks.first().is_some_and(|t| t.is_some())); }
                                    }
                                    if let (Some(x), Some(body)) = (clip, body_for(&self.chars, a)) {
                                        let end = x.ticks as f32;
                                        let mo = x.motion.as_ref().map(|m| (m.position_at(0.0), m.position_at(end)));
                                        let g0 = x.sample(&body.ch.rig, 0.0);
                                        let g1 = x.sample(&body.ch.rig, x.duration());
                                        let r = |g: &[Mat4]| g.first().map(|m| m.w_axis.truncate());
                                        let tr = x.tracks.first().and_then(|t| t.as_ref()).map(|t| (t.position_at(0.0), t.position_at(end)));
                                        log::debug!("cutscene:   root motion T {:?} R {:?} motion {:?} bone0 track {:?} bone0 global {:?} -> {:?}", x.root_motion_translation, x.root_motion_rotation, mo, tr, r(&g0), r(&g1));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if self.loaded || self.error.is_some() {
            self.rx = None;
        }
    }

    /// load30: preloaded cutscene that is not playing yet (player walking up to the mission marker): takes the
    /// definition early so the soundtrack decode starts; actors/clips stay queued (CPU work done on the loader
    /// thread) and are uploaded by the first `update`, under the black.
    pub fn prefetch_tick(&mut self) {
        if self.def.is_some() || self.error.is_some() {
            return;
        }
        let Some(rx) = &self.rx else { return };
        let Ok(m) = rx.try_recv() else { return };
        match m {
            Msg::Def(Ok(d)) => {
                log::info!("preload30: cutscene {} definition ready early ({:.2} s, audio {:?}, chunks {:?})", d.name, d.duration(), d.audio, d.chunks);
                self.poses = vec![None; d.actors.len()];
                self.faces.actor_clip = vec![None; d.actors.len()];
                if let Some(cue) = d.audio.as_deref().filter(|_| super::audio_cs::enabled()) {
                    self.audio = Some(super::audio_cs::CsAudio::new(self.packs_dir.clone(), cue));
                }
                self.def = Some(d);
            }
            Msg::Def(Err(e)) => {
                log::error!("cutscene {}: {e}", self.name);
                self.error = Some(e);
            }
            other => self.stash.push(other),
        }
    }

    /// load30: the warm-up limit (black screen at most this long) when preloading is on.
    pub fn set_warm_max(&mut self, secs: f32) {
        self.warm_max = secs;
    }

    /// Still loading (the screen stays black, the clock does not run).
    pub fn loading(&self) -> bool {
        (!self.loaded || !self.warm.2) && self.error.is_none() // scene15: warm-up counts as loading (black, no skip)
    }

    pub fn finished(&self) -> bool {
        self.finished || self.error.is_some()
    }

    pub fn skip(&mut self) {
        if !self.finished {
            log::info!("cutscene {}: skipped at {:.1} s", self.name, self.t);
        }
        self.finished = true;
        if let Some(a) = &mut self.audio {
            a.stop(); // cutscene10
        }
    }

    /// cutscene10: the game is paused over the cutscene (audio pauses; resumes on the next update).
    pub fn pause_audio(&mut self) {
        self.wall = None; // coord13: resume from the current t, not from the wall time spent paused
        if let Some(a) = &mut self.audio {
            a.pause();
        }
    }

    /// Jump to `t` seconds (screenshots).
    pub fn seek(&mut self, t: f32) {
        self.pause_audio(); // motion12: restart the stems at the new t (coord13: also re-anchors the wall clock)
        self.t = t.max(0.0);
        if super::cut32_on() { self.fx_t = self.t; } // cut32: a seek never replays the skipped gunshots
        self.feet120.clear(); // cine120: re-latch the feet lift after a jump
    }

    pub fn duration(&self) -> f32 {
        self.def.as_ref().map_or(0.0, |d| d.duration())
    }

    /// One frame. `player_body`: the player's own (creator) body, used for
    /// `#PLAYER#` when present.
    pub fn update(&mut self, dt: f32, player_body: Option<&GpuChar>, renderer: &mut Renderer) {
        self.receive(renderer);
        if (!self.loaded && self.error.is_none()) || self.finished() {
            if self.finished() { self.apply_faces(renderer, player_body); } // face16: skip -> faces back to base (player body is shared)
            return;
        }
        if !self.warm.2 {
            // scene15: warm-up (see `warm`). dt == 0 = offline screenshots: no wait.
            let now = std::time::Instant::now();
            let start = *self.warm.0.get_or_insert(now);
            let audio_ok = self.audio.as_mut().is_none_or(|a| a.poll_ready());
            if dt > 0.0 && dt < WARM_DT { self.warm.1 += 1 } else { self.warm.1 = 0 }
            let waited = (now - start).as_secs_f32();
            if dt <= 0.0 || !dt.is_finite() || (audio_ok && self.world_ready && self.warm.1 >= WARM_FRAMES) || waited > self.warm_max { // load30: was WARM_MAX // scene24: + world_ready
                self.warm.2 = true;
                self.wall = None; // anchor the clock on the first real frame
                log::info!("scene15 cs warm-up: {} ready after {:.2} s (audio ready {audio_ok}, world ready {}, stable frames {})", self.name, waited, self.world_ready, self.warm.1);
            } else {
                self.pose(player_body); // actors drawn under the black: their first-use cost is paid now
                return;
            }
        }
        let Some(d) = &self.def else { return };
        let t_prev = self.t; // motion12
        // coord13: the cutscene clock is REAL elapsed time since an anchor, never a sum of frame dts. Frame rate
        // (30, 60, 180, uncapped) and frame hitches cannot change where an actor is at a given moment, and the
        // soundtrack (started at the same t, played by the device in real time) stays locked to the picture.
        // The old audio-master clock is gone: it read stilwater_audio::frames_written(), a GLOBAL counter that every
        // open output (cutscene stems + gameplay sfx + music) adds to, so with 2 outputs it ran at 2x and kept
        // snapping the picture ahead (user log 21:15Z: audio clock +1.56 s in 0.78 s real time).
        // dt == 0 (offline screenshots, seek+pose) never advances.
        if dt.is_finite() && dt > 0.0 {
            let now = std::time::Instant::now();
            match self.wall {
                Some((i0, t0)) => self.t = t0 + (now - i0).as_secs_f32(),
                None => self.wall = Some((now, self.t)),
            }
        }
        if self.t.floor() != t_prev.floor() {
            log::info!("coord13 cs-clock: t {:.3} dt {:.2} ms", self.t, dt * 1000.0);
        }
        if self.t >= d.duration() {
            self.t = d.duration();
            self.finished = true;
            log::info!("cutscene {}: done ({:.1} s)", d.name, d.duration());
        }
        if let Some(a) = &mut self.audio {
            // cutscene10: soundtrack on the cutscene clock
            if self.finished { a.stop() } else { a.update(self.t, true) }
        }
        self.pose(player_body);
        self.apply_faces(renderer, player_body); // face16
    }

    /// face16: write this frame's facial morph weights (call after `pose`). The gameplay player body is
    /// shared with gameplay: it is reset to its base face when the cutscene finishes or is skipped.
    pub fn apply_faces(&mut self, renderer: &Renderer, player_body: Option<&GpuChar>) {
        let cam = self.camera().map(|c| c.0);
        let Some(d) = &self.def else { return };
        let actors: Vec<(String, Option<&GpuChar>, bool, bool)> = d
            .actors
            .iter()
            .zip(&self.poses)
            .map(|(a, p)| {
                // Faces further than FACE_CULL_M from the cutscene camera are not visible: no vertex writes.
                let far = match (cam, p) {
                    (Some(c), Some((t, _, _))) => t.w_axis.truncate().distance(c) > super::faces::FACE_CULL_M,
                    _ => false,
                };
                {
                    // The player is drawn with the gameplay body when there is one: lip sync re-bases on it.
                    let pb = a.is_player() && player_body.is_some();
                    let body = if pb { player_body } else { body_for(&self.chars, a) };
                    (key(&a.preset), body, far || self.finished, pb)
                }
            })
            .collect();
        self.faces.apply(renderer, &self.clips, &actors);
    }

    /// Recompute the actor poses at the current time.
    pub fn pose(&mut self, player_body: Option<&GpuChar>) {
        let Some(d) = &self.def else { return };
        let Some(shot) = d.camera.shot_at(self.t) else { return };
        if self.logged_shot != Some(shot) {
            self.logged_shot = Some(shot);
            log::info!("cutscene {}: shot {} at {:.2} s", d.name, shot + 1, self.t);
        }
        for (i, a) in d.actors.iter().enumerate() {
            if let Some(f) = self.faces.actor_clip.get_mut(i) { *f = None; } // face16
            let body = if a.is_player() { player_body.or_else(|| body_for(&self.chars, a)) } else { body_for(&self.chars, a) };
            // s11-walkers: scripted_eventN is outside the parsed per-shot
            // table. Start from the CTS nav and advance its event state.
            let (mut pos, _) = a.state(shot);
            let ambient = a.ambient.as_ref().filter(|x| shot >= x.start_shot);
            let ambient_elapsed = ambient.and_then(|x| d.camera.shots.get(x.start_shot).map(|s| (self.t - s.start).max(0.0)));
            // scene14: retail move_to/play_action_sequence as a pure function of cutscene time.
            // Movers travel at the locomotion clip's own root-motion speed (feet do not slide),
            // then loop the idle state at the target; others play the sequence once, then idle.
            let mut amb_clip: Option<(&sr_anim::Anim, f32)> = None;
            let mut amb_name: Option<&str> = None; // scene17: ambient clip key for faces (s16-face_review #1)
            if let (Some(x), Some(start)) = (ambient, pos) {
                let elapsed = ambient_elapsed.unwrap_or(0.0);
                let get = |n: &str| self.clips.get(&key(n));
                let idle = get(&x.idle);
                let looped = |a: &sr_anim::Anim, t: f32| if a.duration() > 1.0e-4 { t.rem_euclid(a.duration()) } else { 0.0 };
                if let Some(mode) = x.speed {
                    let loco = x.clips.first().and_then(|c| get(c));
                    let fallback = if mode >= 2.0 { 4.5 } else { 1.4 }; // GUESSED if the clip has no root motion
                    let speed = loco
                        .map(|a| a.root_motion_translation.length() / a.duration().max(1.0e-3))
                        .filter(|v| v.is_finite() && *v > 0.2)
                        .unwrap_or(fallback);
                    let distance = (x.target - start).length();
                    let travel = distance / speed;
                    if elapsed < travel {
                        pos = Some(start.lerp(x.target, elapsed / travel));
                        amb_clip = loco.map(|a| (a, looped(a, elapsed)));
                        amb_name = x.clips.first().map(String::as_str);
                    } else {
                        pos = Some(x.target);
                        amb_clip = idle.or(loco).map(|a| (a, looped(a, elapsed - travel)));
                        amb_name = if idle.is_some() { Some(x.idle.as_str()) } else { x.clips.first().map(String::as_str) };
                    }
                } else {
                    pos = Some(x.target);
                    let mut t0 = 0.0;
                    for c in &x.clips {
                        let Some(a) = get(c) else { continue };
                        if elapsed < t0 + a.duration() {
                            amb_clip = Some((a, elapsed - t0));
                            amb_name = Some(c.as_str());
                            break;
                        }
                        t0 += a.duration();
                    }
                    if amb_clip.is_none() {
                        amb_clip = idle.map(|a| (a, looped(a, elapsed - t0)));
                        amb_name = Some(x.idle.as_str());
                    }
                }
            }
            // Latest clip started at or before this shot that loaded (a clip that
            // failed to parse holds the previous one instead of the bind pose).
            let clip = a
                .shots
                .iter()
                .filter(|(s, _, c)| *s <= shot && c.as_deref().is_some_and(|c| self.clips.contains_key(&key(c))))
                .max_by_key(|(s, _, _)| *s) // scene24 (s24-lip_all): by authored shot, not Lua record order
                .and_then(|(s, _, c)| c.as_deref().map(|c| (c, *s)));
            let (Some(body), Some(pos), true) = (body, pos, a.visible_at_t(shot, self.t, |s| d.camera.shots.get(s).map_or(0.0, |x| x.start))) else { // cutscene10: character_hide (scene12: + delayed)
                self.poses[i] = None;
                continue;
            };
            // s13-cs_lc01: a teleport's slate is authoritative for this actor.
            let slate = a.slate_at(shot);
            let mut root = Vec3::ZERO;
            // s11-walkers: ambient actions are sampled as looping clips. The
            // final action in a sequence is the steady retail pose; this keeps
            // the actor animated instead of falling back to the bind palette.
            // actseq112: clip-less extras play their scripted_eventN action sequence (taunts, gang signs), else idle105.
            let act112: Option<(&sr_anim::Anim, f32)> = if a.rigid_prop || a.ambient.is_some() { None } else {
                self.actseq112.get(&key(&a.name))
                    .and_then(|ev| super::actseq112::sample(ev, |c| self.clips.get(&key(c)).map(|x| x.duration()), self.t))
                    .and_then(|(c, lt)| Some((self.clips.get(&key(c))?, lt)))
            };
            let (global, palette) = match amb_clip {
                Some((anim, lt)) => {
                    if let (Some(f), Some(n)) = (self.faces.actor_clip.get_mut(i), amb_name) { *f = Some((key(n), lt)); } // scene17
                    let global = anim.sample(&body.ch.rig, lt);
                    let palette = body.ch.palette_from_global(&global);
                    (global, palette)
                }
                None if ambient.is_some() => (Vec::new(), body.ch.bind_palette()),
                None => match clip.and_then(|(c, s)| Some((self.clips.get(&key(c))?, d.camera.shots.get(s)?.start))) {
                Some((anim, start)) => {
                    let lt = (self.t - start).clamp(0.0, anim.duration());
                    if let (Some(f), Some((c, _))) = (self.faces.actor_clip.get_mut(i), clip) { *f = Some((key(c), lt)); } // face16
                    root = root_motion(anim, lt);
                    cut32_log_clip(&a.name, clip.map_or("", |c| c.0), anim, &body.ch.rig); // cut32
                    let global = anim.sample(&body.ch.rig, lt);
                    let palette = body.ch.palette_from_global(&global);
                    (global, palette)
                }
                None if act112.is_some() => {
                    let (anim, lt) = act112.unwrap_or_else(|| unreachable!());
                    let global = anim.sample(&body.ch.rig, lt);
                    let palette = body.ch.palette_from_global(&global);
                    (global, palette)
                }
                None => match self.idle105.get(&key(&a.preset)).and_then(|n| self.clips.get(&key(n))).filter(|_| !a.rigid_prop) {
                    // idle105: no clip (yet) -> the anim set's stand loop instead of the bind (T) pose
                    Some(anim) => {
                        let lt = if anim.duration() > 1.0e-4 { self.t.rem_euclid(anim.duration()) } else { 0.0 };
                        let global = anim.sample(&body.ch.rig, lt);
                        let palette = body.ch.palette_from_global(&global);
                        (global, palette)
                    }
                    None => (Vec::new(), body.ch.bind_palette()),
                },
                },
            };
            // GUESSED: actors face the slate's identity orientation (yaw 0); the
            // clips carry the body turn. Root motion is slate-local game space
            // (VERIFIED: lc01 dex_3/4/5 totals equal the next shot's teleport delta).
            let yaw = ambient.and_then(|x| {
                x.speed.map(|_| {
                    let raw = d.world_dir(x.target - a.state(shot).0.unwrap_or(x.target));
                    Vec3::new(raw.x, 0.0, raw.z).normalize_or_zero().x.atan2(Vec3::new(raw.x, 0.0, raw.z).normalize_or_zero().z)
                }).or(Some(-x.start_yaw))
            }).unwrap_or_else(|| {
                let base = slate
                    .and_then(|name| d.slates.iter().find(|s| s.name.eq_ignore_ascii_case(name)).map(|s| -s.yaw))
                    .unwrap_or(-d.slate_yaw);
                // face107 (USER SR1 #6/#7: tss01 standers faced away from everyone): an actor with no cutscene
                // clip (idle105 'stand' loop / bind pose) has no body turn baked into a clip, so it faces its CTS
                // start navpoint $Orient on top of the slate (same rule as tss_intro ambient: yaw = -orient).
                match (face107_on() && clip.is_none(), a.start_yaw) {
                    (true, Some(o)) => base - o,
                    _ => base,
                }
            });
            let world_pos = slate.map_or_else(|| d.world(pos + root), |name| d.world_slate(name, pos + root));
            self.poses[i] = Some((Mat4::from_rotation_translation(glam::Quat::from_rotation_y(yaw), world_pos), global, palette));
        }
    }

    /// cutscene10: the scene's time of day (hours, set_time_of_day), if any.
    pub fn time_of_day(&self) -> Option<f32> {
        self.def.as_ref()?.time_of_day
    }

    /// s13-cs_lc01: authored state of the level light pool at the current
    /// shot. `None` means the cutscene did not issue a level-light command.
    /// scene15: (world peds visible, traffic visible) at the current scene time (spawning_* Lua calls).
    pub fn ambient_spawning(&self) -> (bool, bool) {
        self.ambient_spawning_from((true, true))
    }

    /// scene22: like `ambient_spawning`, starting from the state before the scene (retail spawning
    /// state is global: a mission that turned peds off keeps them off through its later cutscenes).
    /// scene22: state after the whole scene (all spawning_* calls applied, also when skipped early).
    pub fn ambient_spawning_final(&self, base: (bool, bool)) -> (bool, bool) {
        let (mut peds, mut cars) = base;
        if let Some(d) = &self.def {
            for (_, p, c) in &d.spawning {
                if let Some(p) = p { peds = *p; }
                if let Some(c) = c { cars = *c; }
            }
        }
        (peds, cars)
    }

    pub fn ambient_spawning_from(&self, base: (bool, bool)) -> (bool, bool) {
        let (mut peds, mut cars) = base;
        if let Some(d) = &self.def {
            for (at, p, c) in &d.spawning {
                if *at <= self.t {
                    if let Some(p) = p { peds = *p; }
                    if let Some(c) = c { cars = *c; }
                }
            }
        }
        (peds, cars)
    }

    pub fn level_lights_enabled(&self) -> Option<bool> {
        let d = self.def.as_ref()?;
        let shot = d.camera.shot_at(self.t)?;
        d.level_lights.iter().filter(|(s, _)| *s <= shot).last().map(|(_, enabled)| *enabled)
    }

    /// cutscene10: time of day to set now (once at the start, once at the end).
    pub fn take_time_of_day(&mut self) -> Option<f32> {
        let d = self.def.as_ref()?;
        if !self.tod_sent.0 && !self.loading() {
            self.tod_sent.0 = true;
            return d.time_of_day;
        }
        if self.finished && !self.tod_sent.1 {
            self.tod_sent.1 = true;
            return d.end_time_of_day;
        }
        None
    }

    /// cutscene10: after the end, black fading out over 1 s (alpha), None when over.
    pub fn outro_fade(&mut self, _dt: f32) -> Option<f32> {
        if !self.finished() || self.outro <= 0.0 || self.error.is_some() {
            return None;
        }
        // coord13: real elapsed time since the fade started, not a sum of clamped dts.
        let now = std::time::Instant::now();
        let start = *self.outro_wall.get_or_insert(now);
        self.outro = (OUTRO_FADE - (now - start).as_secs_f32()).max(0.0);
        let a = (self.outro / OUTRO_FADE).clamp(0.0, 1.0);
        Some(1.0 - (1.0 - a).powf(2.2)) // scene12: gamma-space fade on the linear overlay (see overlay())
    }

    /// cutscene10: (actor, engine position) of every shown actor (debug logs).
    /// face16: world position of an actor's Head bone + its model transform (debug face close-ups).
    pub fn actor_head(&self, name: &str, player_body: Option<&GpuChar>) -> Option<(Vec3, Mat4)> {
        let d = self.def.as_ref()?;
        let (i, a) = d.actors.iter().enumerate().find(|(_, a)| a.name.eq_ignore_ascii_case(name))?;
        let (t, global, _) = self.poses.get(i)?.as_ref()?;
        let body = if a.is_player() { player_body.or_else(|| body_for(&self.chars, a)) } else { body_for(&self.chars, a) }?;
        let g = *global.get(body.ch.rig.find("Head")?)?;
        let m = *t * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)) * g;
        Some((m.w_axis.truncate(), *t))
    }

    /// boom118: world positions of every bone of a posed (shown) actor, e.g. the parts of the CS_car prop.
    pub fn actor_bones_world(&self, name: &str) -> Option<Vec<(String, Vec3)>> {
        let d = self.def.as_ref()?;
        let (i, a) = d.actors.iter().enumerate().find(|(_, a)| a.name.eq_ignore_ascii_case(name))?;
        let (t, global, _) = self.poses.get(i)?.as_ref()?;
        let body = body_for(&self.chars, a)?;
        let m = *t * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)); // rig space is mirrored in x (as actor_head)
        Some(body.ch.rig.bones.iter().zip(global).map(|(b, g)| (b.name.clone(), m.transform_point3(g.w_axis.truncate()))).collect())
    }

    pub fn actor_positions(&self) -> Vec<(String, Vec3)> {
        let Some(d) = &self.def else { return Vec::new() };
        d.actors.iter().zip(&self.poses).filter_map(|(a, p)| p.as_ref().map(|(t, _, _)| (a.name.clone(), t.w_axis.truncate()))).collect()
    }

    /// cutscene10: far clip of the current shot (set_far_clip), if any.
    pub fn far_clip(&self) -> Option<f32> {
        let d = self.def.as_ref()?;
        d.far_clip_at(d.camera.shot_at(self.t)?)
    }

    /// s11-lights: resolve the current Lua include/exclude set into renderer lights.
    pub fn point_lights(&self) -> [sr_render::PointLight; sr_render::PointLight::MAX] {
        let mut out = [sr_render::PointLight::default(); sr_render::PointLight::MAX];
        let Some(d) = &self.def else { return out };
        let Some(shot) = d.camera.shot_at(self.t) else { return out };
        let Some(set) = d.light_sets.get(shot) else { return out };
        let mut n = 0;
        for name in &set.enabled {
            if set.disabled.iter().any(|x| x.eq_ignore_ascii_case(name)) { continue; }
            let Some(r) = d.light_records.iter().find(|x| x.name.eq_ignore_ascii_case(name)) else { continue; };
            if n == out.len() { break; }
            // scene24: retail omni = flat to attenuation start, fades to end; our shader falls off (1-d/r)^2 from 0.
            // scene24: tried the creator mapping (r, I x1.6): lc01 walls washed out; raw retail values (x1.0) look right
            // (out/scene24/ab.jpg). STILWATER_CS_LR / STILWATER_CS_LI scale them (tuning).
            let (lr, li) = cs_light_scale();
            let radius = r.attenuation.1.max(r.attenuation.0).max(0.01) * lr;
            let slate = d.slate_at_shot(shot).unwrap_or("");
            out[n] = sr_render::PointLight { position: d.world_slate(slate, r.position), color: r.color, radius, intensity: r.multiplier.max(0.0) * li };
            n += 1;
        }
        out
    }

    /// scene24: the light set's ambient grid (level, character; 0..1) while the current shot has light-set
    /// lights on (lc01_scene01 Dex room 65/80). None = keep the time-of-day ambient. STILWATER_CS_AMB=0 off.
    pub fn light_ambient(&self) -> Option<(Vec3, Vec3)> {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("STILWATER_CS_AMB").map_or(true, |v| v != "0")) { return None; }
        let d = self.def.as_ref()?;
        let amb = d.light_ambient?;
        // Gate: scenes that switch the level light pool off (set_level_lights(false)). Every scene checked does
        // (lc01/lc02/tss_intro/tss01/vk01), so all of them get their authored ambient: tss_intro night went from
        // near-black (out/scene23/isheet) to readable, outdoor day scenes unchanged-looking (out/scene24/v2.jpg).
        if !d.level_lights.iter().any(|(_, on)| !on) { return None; }
        let set = d.light_sets.get(d.camera.shot_at(self.t)?)?;
        set.enabled.iter().any(|n| d.light_records.iter().any(|r| r.name.eq_ignore_ascii_case(n))).then_some(amb)
    }

    /// scene24: write the light-set ambient into `l.tod.ambient` (night scaling + render21 amb divided out like the
    /// creator set; GUESSED: mean of level + character ambient). False = no light-set ambient this frame.
    pub fn apply_light_ambient(&self, l: &mut sr_render::Lighting) -> bool {
        let Some((lvl, chr)) = self.light_ambient() else { return false };
        let h = l.tod.hour;
        let day = ((h - 6.0) / 2.0).clamp(0.0, 1.0) * ((20.0 - h) / 2.0).clamp(0.0, 1.0);
        let amb_k = if std::env::var("STILWATER_NIGHT").as_deref() != Ok("0") { 0.40 + 0.60 * day } else { 1.0 };
        let k = 1.12 * amb_k * sr_render::render21_knobs().amb.max(0.05);
        l.tod.ambient = (lvl + chr) * 0.5 / k;
        true
    }

    /// Camera at the current time: engine position, forward, vertical FOV (deg).
    pub fn camera(&self) -> Option<(Vec3, Vec3, f32)> {
        let d = self.def.as_ref()?;
        let s = d.camera.sample(self.t)?;
        // cutscene10: forward = INVERSE(rot) * local +Z, game space (VERIFIED by aim:
        // tss_intro 38/54 shots point at the shot's Lua-teleported actors, dot ~0.95-1.0,
        // vs 9/54 with rot * Z); engine mirrors X.
        let shot = d.camera.shot_at(self.t).unwrap_or(0);
        let slate = d.slate_at_shot(shot);
        let f = slate.map_or_else(|| d.world_dir(s.rot.inverse() * Vec3::Z), |name| d.world_dir_slate(name, s.rot.inverse() * Vec3::Z)).normalize_or(Vec3::NEG_Z);
        // GUESSED: the CSC FOV is vertical.
        let p = slate.map_or_else(|| d.world(s.pos), |name| d.world_slate(name, s.pos));
        Some((p, f, s.fov.to_degrees().clamp(5.0, 120.0)))
    }

    /// scene23: the CSC vertical FOV spans the picture BETWEEN the letterbox bars (full-frame FOV widened so the
    /// visible area keeps the authored FOV). DEFAULT ON (STILWATER_CS_FOVFIT=0 = old full-frame FOV). Evidence: with the
    /// full-frame FOV heads touch/cross the top bar in tss01_scene01 (crane shot 1, 16 s, 30 s), tss_intro (0, 85, 120 s),
    /// vk01_scene01 (15, 35 s); fitted, every shot gets normal headroom (out/scene23/fsheet, isheet, vsheet). GUESSED: no
    /// retail frame or recomp constant (s23-cs_fov answer 'horizontal FOV' rejected: makes every shot tighter).
    pub fn fov_fit(fov: f32) -> f32 {
        // scene25 (user s25 item 3: retail cutscenes are MUCH tighter): the CSC fov channel is the HORIZONTAL FOV of
        // the 16:9 frame (s23-cs_fov), so the vertical FOV is 2*atan(tan(h/2) / (16/9)) (45 deg -> 25.9 deg) and the
        // letterbox bars simply cover the full-frame image. DEFAULT ON; STILWATER_CS_FOVMODE=v = old vertical + fit.
        static HMODE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *HMODE.get_or_init(|| std::env::var("STILWATER_CS_FOVMODE").map_or(true, |v| v != "v")) {
            let v = 2.0 * ((fov.to_radians() * 0.5).tan() / (16.0 / 9.0)).atan();
            return v.to_degrees().clamp(5.0, 120.0);
        }
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("STILWATER_CS_FOVFIT").map_or(true, |v| v != "0")) { return fov; }
        let h = (fov.to_radians() * 0.5).tan() / (1.0 - 2.0 * LETTERBOX);
        (2.0 * h.atan()).to_degrees().clamp(5.0, 120.0)
    }

    /// Put the cutscene camera into `cam`.
    pub fn apply_camera(&self, cam: &mut FlyCamera) {
        if let Some((p, f, fov)) = self.camera() {
            cam.pos = p;
            cam.look_at(p + f);
            cam.fov_y_deg = Self::fov_fit(fov); // scene23
        }
        sr_render::set_view_up(self.camera_up()); // cutscene10: camera roll
    }

    /// cutscene10: the cutscene camera's up vector (engine space): roll.
    pub fn camera_up(&self) -> Option<Vec3> {
        let d = self.def.as_ref()?;
        let s = d.camera.sample(self.t)?;
        let shot = d.camera.shot_at(self.t).unwrap_or(0);
        Some(d.slate_at_shot(shot).map_or_else(|| d.world_dir(s.rot.inverse() * Vec3::Y), |name| d.world_dir_slate(name, s.rot.inverse() * Vec3::Y)))
    }

    pub fn cinema(&self) -> Cinema {
        let Some(d) = &self.def else {
            return Cinema { letterbox: LETTERBOX, fade: 1.0, subtitle: None, hint: None };
        };
        let t = self.t;
        let dur = d.duration();
        let mut fade = 0.0f32;
        if self.loading() {
            fade = 1.0;
        } else if let Some(f) = d.fade_at(t) {
            fade = f; // scene12: Lua fade timeline incl. delay() (tss_intro shot 46 black 90.2-93.4 s)
        } else {
            if d.fade_in > 0.0 && t < d.fade_in {
                fade = 1.0 - t / d.fade_in;
            }
            if d.fade_out > 0.0 && dur - t < d.fade_out {
                fade = fade.max(1.0 - (dur - t) / d.fade_out);
            }
        }
        // scene12: retail keeps the bars for the whole scene; letterbox_fade_out runs in cutscene_end
        // (after the final fade_out(0.5) to black), so no shrinking during the last 0.5 s.
        let _ = LETTERBOX_FADE;
        let lb = if t < dur { 1.0 } else { 0.0 };
        let subtitle = super::subs::at(&d.subtitles, t).map(str::to_owned); // cutscene9: subtitles
        Cinema { letterbox: LETTERBOX * if self.loading() { 1.0 } else { lb }, fade: fade.clamp(0.0, 1.0), subtitle, hint: None }
    }

    pub fn instances<'a>(&'a self, player_body: Option<&'a GpuChar>) -> Vec<EntityInstance<'a>> {
        self.instances_with_hair(player_body, None)
    }

    pub(crate) fn instances_with_hair<'a>(&'a self, player_body: Option<&'a GpuChar>, hair: Option<&'a crate::sr2_wear::Wear50>) -> Vec<EntityInstance<'a>> {
        self.instances158(player_body, hair, None)
    }

    /// arm158: (model, palette) of the player actor this frame (palette of the gameplay player rig).
    pub(crate) fn player_pose158(&self) -> Option<(Mat4, &[Mat4])> {
        let d = self.def.as_ref()?;
        d.actors.iter().zip(&self.poses).find(|(a, _)| a.is_player()).and_then(|(_, p)| p.as_ref()).map(|(t, _, pal)| (*t, pal.as_slice()))
    }

    /// arm158: `fem` = Some(left / right hand offsets, rig space) = the player actor's SR1 body is not drawn (the female
    /// SR2 body is drawn instead by the caller); its held items still are, moved onto her drawn hand.
    pub(crate) fn instances158<'a>(&'a self, player_body: Option<&'a GpuChar>, hair: Option<&'a crate::sr2_wear::Wear50>, fem: Option<[Vec3; 2]>) -> Vec<EntityInstance<'a>> {
        let mut out = Vec::new();
        let Some(d) = &self.def else { return out };
        for (a, p) in d.actors.iter().zip(&self.poses) {
            let Some((t, global, pal)) = p else { continue };
            let body = if a.is_player() { player_body.or_else(|| body_for(&self.chars, a)) } else { body_for(&self.chars, a) };
            let Some(body) = body else { continue };
            if pal.len() != body.ch.rig.bones.len() {
                continue;
            }
            if !(fem.is_some() && a.is_player()) { // arm158
                body.push_instances(hair.filter(|_| a.is_player() && player_body.is_some()), *t, pal, &mut out);
            }
            // s10-tss_props: an equipped item follows the actor's authored
            // hand tag, using the same mirror/tag transform as combat.rs.
            if !global.is_empty() {
                let shot = d.camera.shot_at(self.t).unwrap_or(0);
                // cut32 (user s32 item 2, u1): a firearm the scene unholsters later (npc_unholster_best_weapon / a
                // later inv_item_equip) is holstered until then = not in the hand. tss_intro: the WR berettas and the
                // VK desert eagle came out only at the drive-by (shot 17), the relaxed open hands of shot 9 hold nothing.
                let holstered = |item: &str| super::cut32_on() && is_firearm(item) && (a.armed.is_some_and(|s| shot < s) || super::csgun110::never_armed(a.armed)); // csgun110
                if let Some((_, item)) = a.items.iter().filter(|(s, _)| *s <= shot).last().filter(|(_, i)| !holstered(i))
                    && let Some((model, hand)) = self.held.get(&format!("{}\0{}", key(&a.name), key(item)))
                    && let Some(transform) = cs_hand_transform(&body.ch, global, *t, *hand, item)
                {
                    let transform = match fem.filter(|_| a.is_player()) { // arm158: onto her drawn hand
                        Some(o) => Mat4::from_translation(t.transform_vector3(o[if *hand == Hand::Left { 0 } else { 1 }])) * transform,
                        None => transform,
                    };
                    cut32_log_hand(&a.name, item, &body.ch, global, transform); // cut32
                    let paint = if super::cine119::charlit120_on() { sr_render::charlit_paint120() } else { [1.0; 3] }; // cine120 #73
                    out.push(EntityInstance { model, transform, palette: None, paint });
                }
            }
        }
        if super::tag118::on() { // tag118: static scene decals (world-space vertices)
            let cam = self.camera().map(|c| c.0);
            for (_, (model, _)) in self.held.iter().filter(|(k, _)| k.starts_with(super::tag118::KEY) && super::tag118::visible(k, cam)) {
                out.push(EntityInstance { model, transform: Mat4::IDENTITY, palette: None, paint: [1.0; 3] });
            }
        }
        out
    }
}

/// front26: held cutscene items that fire (CTS +Item / inv_item_equip names, e.g. magnuml, desert eagle, mac10,
/// ak47, tec9, ak47l, beretta); melee / props (baseball_bat, spraycancut, watchcase) do not.
pub fn is_firearm(item: &str) -> bool {
    let i = item.to_ascii_lowercase();
    ["magnum", "eagle", "mac10", "ak47", "tec9", "beretta", "glock", "uzi", "shotgun", "pistol", "rifle", "smg", "colt", "kobra", "vice9", "mp5", "sniper", "m16", "t3k", "ar50"]
        .iter()
        .any(|k| i.contains(k))
}

impl Cutscene {
    /// front26 (user s25 item 5: no muzzle flashes / tracers in cutscenes): retail cutscene data has no effect
    /// events; the gunshots are in the soundtrack (audio_cs::gun_onsets). For each gunshot heard since the last
    /// call, one actor holding a firearm in front of the camera fires: (muzzle, barrel direction). Shooters in view
    /// take turns (GUESSED which one fires). STILWATER_CS_GUNFX=0 = off.
    pub fn take_gun_fx(&mut self, player_body: Option<&GpuChar>) -> Vec<(Vec3, Vec3)> {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let t = self.t;
        let t0 = std::mem::replace(&mut self.fx_t, t);
        if !*ON.get_or_init(|| std::env::var("STILWATER_CS_GUNFX").map_or(true, |v| v != "0")) || t <= t0 || (!super::cut32_on() && t - t0 > 0.5) {
            return Vec::new(); // seek / skip: do not replay a burst (cut32: a slow frame keeps its gunshots; seek() resets fx_t)
        }
        if super::flash118::covers(&self.name, t) || super::flash118::owns_scene(&self.name) { // cine120 shot120 #72
            return self.flash118_fx(player_body, t0, t); // flash118: retail effect flashes replace the inferred onsets here
        }
        let Some(a) = &self.audio else { return Vec::new() };
        let n = a.onsets.iter().filter(|&&o| o > t0 && o <= t).count();
        if n == 0 {
            return Vec::new();
        }
        let Some(d) = &self.def else { return Vec::new() };
        let cam = self.camera();
        let shot = d.camera.shot_at(t).unwrap_or(0);
        let mut guns: Vec<(Vec3, Vec3)> = Vec::new();
        // intro113: chests of the posed actors (aim targets; rigid props / hidden actors excluded)
        let i113 = super::intro113::active();
        let targets: Vec<(String, Vec3)> = if !i113 { Vec::new() } else { d.actors.iter().zip(&self.poses).filter(|(ad, _)| !ad.rigid_prop && super::intro113::present(ad, shot)).filter_map(|(ad, p)| {
            let (tr, global, _) = p.as_ref()?;
            let body = if ad.is_player() { player_body.or_else(|| body_for(&self.chars, ad)) } else { body_for(&self.chars, ad) }?;
            Some((ad.name.clone(), super::intro113::chest(&body.ch, global, *tr)?))
        }).collect() };
        let mut log113: Vec<String> = Vec::new(); // intro113
        for (ad, p) in d.actors.iter().zip(&self.poses) {
            let Some((tr, global, _)) = p else { continue };
            if global.is_empty() {
                continue;
            }
            let body = if ad.is_player() { player_body.or_else(|| body_for(&self.chars, ad)) } else { body_for(&self.chars, ad) };
            let Some(body) = body else { continue };
            if ad.armed.is_none_or(|s| shot < s) {
                continue; // gun still holstered (retail: npc_unholster_best_weapon / equip later)
            }
            let Some((_, item)) = ad.items.iter().filter(|(s, _)| *s <= shot).last() else { continue };
            let k = format!("{}\0{}", key(&ad.name), key(item));
            let (Some(muzzle), Some((_, hand))) = (self.held_muzzle.get(&k), self.held.get(&k)) else { continue };
            let Some(m) = cs_hand_transform(&body.ch, global, *tr, *hand, item) else { continue };
            let pos = m.transform_point3(*muzzle);
            let dir = m.transform_vector3(combat::BARREL_AXIS).normalize_or_zero();
            if dir == Vec3::ZERO || dir.y < -0.6 {
                continue; // a gun held pointing at the ground is not the one firing
            }
            if i113 {
                if !super::intro113::present(ad, shot) { continue; } // intro113: not in the scene yet
                if !super::intro113::upright(&body.ch, global, *tr) { log113.push(format!("{} lying {:.2}", ad.name, super::intro113::chest_height(&body.ch, global, *tr).unwrap_or(0.0))); continue; } // intro113
                // intro113: a dropped gun does not fire; a gun fires only when it points at another gang's actor
                if super::intro113::hand_prop_released(&body.ch, global, *hand) { log113.push(format!("{} dropped", ad.name)); continue; }
                match super::intro113::aim(pos, dir, &ad.name, &targets) {
                    Some((a, n)) if a <= super::intro113::aim_deg() => log113.push(format!("{} aims {n} {a:.0}deg h {:.2}", ad.name, super::intro113::chest_height(&body.ch, global, *tr).unwrap_or(0.0))),
                    x => { log113.push(format!("{} no aim {:?}", ad.name, x.map(|(a, n)| format!("{n} {a:.0}")))); continue; }
                }
            }
            if let Some((cp, cf, fov)) = cam {
                let v = pos - cp;
                let dist = v.length();
                // in front of the camera, inside the (horizontal) picture, not across the city
                if dist > 60.0 || dist < 0.2 || v.dot(cf) / dist < (fov.to_radians() * 0.5).cos().min(0.9) {
                    continue;
                }
            }
            guns.push((pos, dir));
        }
        if i113 { log::info!("intro113: t {t:.2} {n} gunshot(s) shot {}: {:?} -> {} gun(s)", shot + 1, log113, guns.len()); }
        if guns.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        if super::cut32_on() {
            // cut32 (user s32 item 3): the nearest visible gun fires (the shot the camera is framing),
            // not round-robin over every armed actor in view (s29 cutscene_sync analysis; still GUESSED which actor
            // fires: retail tss_intro has no fx events, the shots are in the soundtrack).
            if let Some((cp, _, _)) = cam {
                // the most prominent (nearest) gun in the picture: tss_intro 57.50 the VK aiming at the lens, 58.47 the
                // LC shooter in the foreground of the car shot (out/cut32/y5_gun_*). GUESSED rule.
                guns.sort_by(|a, b| a.0.distance(cp).total_cmp(&b.0.distance(cp)));
            }
            for k in 0..n {
                out.push(guns[k % guns.len().min(2)]); // a burst alternates between the two best-framed guns at most
            }
            return out;
        }
        for _ in 0..n {
            self.fx_rr = self.fx_rr.wrapping_add(1);
            out.push(guns[self.fx_rr % guns.len()]);
        }
        out
    }
}

impl Cutscene {
    /// feet119 (USER #50, shot incoming_user_s119/15: tss01 player + most NPCs stand with their feet in the ground):
    /// the clips keep the soles at 0 +-3 cm (test cine119_feet, VERIFIED), but the authored slate height is up to
    /// 0.14 m under the collision ground (live log job scene12 12204: tss01_scene01 slate -3.844 vs ground -3.760 for
    /// the player + 8 Saints). Retail humans stand on the collision (GUESSED: they are physical characters). Each posed
    /// human below the ground by 2 cm .. MAX_M is lifted onto it (never lowered: actors in cars / on props keep the
    /// authored height). STILWATER_FEET119=0 = old.
    pub fn ground119(&mut self, player_body: Option<&GpuChar>, ground: impl Fn(Vec3) -> Option<f32>) {
        let (feet, edge) = (super::cine119::feet_on(), super::cine119::edge_on() || super::cine121::edge121_on()); // cine121 #51 EDGE121
        if !feet && !edge { return; }
        let Some(d) = &self.def else { return };
        let shot = d.camera.shot_at(self.t).unwrap_or(0);
        let latch = super::cine119::feet120_on(); // cine120
        if self.feet120.len() != d.actors.len() { self.feet120 = vec![None; d.actors.len()]; }
        for (ai, (a, p)) in d.actors.iter().zip(self.poses.iter_mut()).enumerate() {
            if a.rigid_prop { continue; }
            let Some((tr, global, _)) = p.as_mut() else { continue };
            let pos = tr.w_axis.truncate();
            let Some(g) = ground(pos) else { continue };
            let dy = g - pos.y;
            if feet && latch {
                // feet120 (USER #71 tss_intro hustler pops on the stoop stairs, #78 tss01 gang members jump): FEET119
                // re-snapped the ROOT onto the ground under it every frame, so a root swaying over a step edge / uneven
                // grass changed the lift frame to frame. Now the lift is measured from the SOLES (each foot's lowest of
                // heel/toe vs the collision ground under that foot; the foot standing highest decides, so an actor with a
                // foot already on a step is not lifted) once when an authored segment (last shot entry with a slate
                // position or clip) starts, and kept for the whole segment. STILWATER_FEET120=0 = FEET119 per frame.
                let seg = a.shots.iter().filter(|(s, p, c)| *s <= shot && (p.is_some() || c.is_some())).map(|x| x.0).max().unwrap_or(usize::MAX);
                let cur = self.feet120[ai];
                let lift = match cur {
                    Some((k, l)) if k == seg => l,
                    _ => {
                        let body = if a.is_player() { player_body.or_else(|| body_for(&self.chars, a)) } else { body_for(&self.chars, a) };
                        let sink = body.and_then(|b| feet120_sink(&b.ch.rig, global, tr, &ground)).unwrap_or(dy);
                        let l = if sink > 0.02 && sink <= super::cine119::FEET_MAX_M { sink } else { 0.0 };
                        log::info!("feet120: {} {} seg {} t {:.2} root dy {:+.3} sole sink {:+.3} -> lift {:.3}", self.name, a.name, seg as i64, self.t, dy, sink, l);
                        self.feet120[ai] = Some((seg, l));
                        l
                    }
                };
                tr.w_axis.y += lift;
                super::cine119::pop_log(&self.name, ai, &a.name, self.t, lift);
            } else if feet {
                let l = if dy > 0.02 && dy <= super::cine119::FEET_MAX_M { dy } else { 0.0 };
                tr.w_axis.y += l;
                super::cine119::pop_log(&self.name, ai, &a.name, self.t, l); // cine120: evidence for the FEET119 pops
            }
            // cs140 LIE140 (#198): a lying body over a ground lower than the authored floor is lowered onto it.
            if !global.is_empty() {
                let body = if a.is_player() { player_body.or_else(|| body_for(&self.chars, a)) } else { body_for(&self.chars, a) };
                if let Some(body) = body && let Some((dn, h, minc, clear)) = super::cs140::lie_drop(&body.ch.rig, global, tr, &ground) {
                    if super::cs140::lie_on() && dn > 0.0 { tr.w_axis.y -= dn; }
                    super::cs140::lie_log(&self.name, &a.name, self.t, dn, h, minc, clear);
                }
            }
            // edge119 (USER #51, shot incoming_user_s119/16: Troy on the tss01 church landing with his toes out over the
            // step edge): a toe that the clip puts at floor level (< 6 cm above the root) with the collision ground under
            // it > 10 cm below the ground under the root hangs in the air. Move the actor back (toe -> root direction)
            // until that toe is over the floor again + 3 cm; the largest shift in a shot is kept (no jitter). Max 0.3 m.
            // GUESSED rule (retail authored positions are used as-is; no retail shot of this moment). STILWATER_EDGE119=0 = old.
            if !edge || global.is_empty() { continue; }
            // cine121 #51 EDGE121: measured once per authored segment, stricter step rule (cine121.rs edge121_on).
            let e121 = super::cine121::edge121_on();
            let seg121 = a.shots.iter().filter(|(s, p, c)| *s <= shot && (p.is_some() || c.is_some())).map(|x| x.0).max().unwrap_or(usize::MAX);
            if e121 && let Some(v) = super::cine121::edge121_get(&self.name, &a.name, seg121) {
                if v != Vec3::ZERO { tr.w_axis.x += v.x; tr.w_axis.z += v.z; }
                continue;
            }
            let drop = if e121 { super::cine121::EDGE_DROP_M } else { 0.10 };
            // cine121: only actors standing ON the floor (authored root within ROOT_ON_M of the collision ground: a landing /
            // step); yard actors on uneven grass (job 12403: CS_snta root 0.134 m under the ground, CS_stander01 0.052) are left alone.
            if e121 && dy.abs() > super::cine121::ROOT_ON_M { super::cine121::edge121_put(&self.name, &a.name, seg121, self.t, Vec3::ZERO); continue; }
            let body = if a.is_player() { player_body.or_else(|| body_for(&self.chars, a)) } else { body_for(&self.chars, a) };
            let Some(body) = body else { if e121 { super::cine121::edge121_put(&self.name, &a.name, seg121, self.t, Vec3::ZERO); } continue };
            let m = *tr * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
            let root = tr.w_axis.truncate();
            let toe_best = |gl: &[Mat4]| -> Vec3 {
                let mut best = Vec3::ZERO;
                for (bn, fb) in [("L-Toe0", "L-Foot"), ("R-Toe0", "R-Foot")] {
                    let Some(bi) = body.ch.rig.find(bn) else { continue };
                    let Some(gb) = gl.get(bi) else { continue };
                    let toe = m.transform_point3(gb.w_axis.truncate());
                    // cine121 EDGE121: the shoe tip, not the toe joint (ball of the foot), is what hangs over the edge
                    // (tss01 Troy: joint still over the landing, shoe tip out) -> test a point TIP_M past the toe joint.
                    let toe = if e121 && let Some(fp) = body.ch.rig.find(fb).and_then(|f| gl.get(f)).map(|f| m.transform_point3(f.w_axis.truncate())) {
                        let fwd = Vec3::new(toe.x - fp.x, 0.0, toe.z - fp.z).normalize_or_zero();
                        toe + fwd * super::cine121::TIP_M
                    } else { toe };
                    if toe.y - root.y > 0.06 { continue; }
                    if ground(toe).is_some_and(|gt| gt >= g - drop) { continue; } // cine121: drop (EDGE121 0.12, EDGE119 0.10)
                    let back = Vec3::new(root.x - toe.x, 0.0, root.z - toe.z);
                    let len = back.length();
                    if len < 1.0e-3 { continue; }
                    let dir = back / len;
                    let mut k = 0.02;
                    let kmax = if e121 { super::cine121::EDGE_NEAR_M } else { 0.4 }; // cine121: the floor must be close behind the tip
                    while k <= kmax && !ground(toe + dir * k).is_some_and(|gt| gt >= g - 0.03) { k += 0.02; }
                    if k > kmax { continue; }
                    let v = dir * (k + 0.03).min(0.3);
                    if v.length() > best.length() { best = v; }
                }
                best
            };
            let mut best = toe_best(global);
            // cine121 EDGE121: a standing actor (clip root motion < 0.3 m in the segment) shifts its weight during the
            // segment (tss01 Troy: toe over the edge at 3-4 s, not at 0 s) -> also check the clip every 0.25 s up to the
            // next authored segment and keep the largest shift (once, at the segment start: no sliding).
            if e121 && a.ambient.is_none()
                && let Some((anim, start)) = a.shots.iter()
                    .filter(|(s, _, c)| *s <= shot && c.as_deref().is_some_and(|c| self.clips.contains_key(&key(c))))
                    .max_by_key(|(s, _, _)| *s)
                    .and_then(|(s, _, c)| Some((self.clips.get(&key(c.as_deref()?))?, d.camera.shots.get(*s)?.start)))
            {
                let seg_end = a.shots.iter().filter(|(s, p, c)| *s > shot && (p.is_some() || c.is_some())).filter_map(|x| d.camera.shots.get(x.0).map(|q| q.start)).fold(f32::INFINITY, f32::min);
                let l0 = (self.t - start).clamp(0.0, anim.duration());
                let l1 = (seg_end - start).min(anim.duration());
                if (root_motion(anim, l1) - root_motion(anim, l0)).length() < 0.3 {
                    let mut lt = l0 + 0.25;
                    let mut n = 0;
                    while lt <= l1 && n < 80 {
                        let v = toe_best(&anim.sample(&body.ch.rig, lt));
                        if v.length() > best.length() { best = v; }
                        lt += 0.25;
                        n += 1;
                    }
                }
            }
            let shift = if e121 { super::cine121::edge121_put(&self.name, &a.name, seg121, self.t, best); best } else { super::cine119::edge_keep(&self.name, &a.name, shot, best) }; // cine121
            if shift != Vec3::ZERO { tr.w_axis.x += shift.x; tr.w_axis.z += shift.z; }
        }
    }
}

/// feet120: how far the soles are under the collision ground: per foot, sole = min(foot bone - bind foot height,
/// toe bone - bind toe height) (as test cine119_feet), sink = ground under that foot bone - sole; the result is the
/// smaller of the two feet (the foot standing highest decides). None = no foot bones / no ground.
fn feet120_sink(rig: &sr_anim::Rig, global: &[Mat4], tr: &Mat4, ground: &impl Fn(Vec3) -> Option<f32>) -> Option<f32> {
    let ids: Vec<usize> = ["L-Foot", "L-Toe0", "R-Foot", "R-Toe0"].iter().filter_map(|n| rig.find(n)).collect();
    if ids.len() < 4 || ids.iter().any(|i| *i >= global.len()) { return None; }
    let bind = sr_anim::to_global(rig, &rig.bones.iter().map(|b| Mat4::from_translation(b.local_offset)).collect::<Vec<_>>());
    let m = *tr * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let mut best: Option<f32> = None;
    for f in [&ids[0..2], &ids[2..4]] {
        let (fp, tp) = (m.transform_point3(global[f[0]].w_axis.truncate()), m.transform_point3(global[f[1]].w_axis.truncate()));
        let sole = (fp.y - bind[f[0]].w_axis.y).min(tp.y - bind[f[1]].w_axis.y);
        let g = ground(fp)?;
        let sink = g - sole;
        best = Some(best.map_or(sink, |b: f32| b.min(sink)));
    }
    best
}

impl Cutscene {
    /// flash118 (SR1 #26): retail muzzle flashes of (t0, t] (cs_tss_intro_0N emitter groups). Each fires from the
    /// nearest held gun muzzle within MATCH_M (flash + tracer, returned like take_gun_fx), else a flash at the retail
    /// position (flash118::push_free, no tracer).
    fn flash118_fx(&mut self, player_body: Option<&GpuChar>, t0: f32, t: f32) -> Vec<(Vec3, Vec3)> {
        let ev = super::flash118::fires(&self.name, t0, t);
        if ev.is_empty() { return Vec::new(); }
        let Some(d) = &self.def else { return Vec::new() };
        let shot = d.camera.shot_at(t).unwrap_or(0);
        let mut guns: Vec<(String, Vec3, Vec3)> = Vec::new();
        for (ad, p) in d.actors.iter().zip(&self.poses) {
            let Some((tr, global, _)) = p else { continue };
            if global.is_empty() { continue; }
            let body = if ad.is_player() { player_body.or_else(|| body_for(&self.chars, ad)) } else { body_for(&self.chars, ad) };
            let Some(body) = body else { continue };
            let Some((_, item)) = ad.items.iter().filter(|(s, _)| *s <= shot).last() else { continue };
            let k = format!("{}\0{}", key(&ad.name), key(item));
            let (Some(muzzle), Some((_, hand))) = (self.held_muzzle.get(&k), self.held.get(&k)) else { continue };
            let Some(m) = cs_hand_transform(&body.ch, global, *tr, *hand, item) else { continue };
            let dir = m.transform_vector3(combat::BARREL_AXIS).normalize_or_zero();
            if dir == Vec3::ZERO { continue; }
            guns.push((ad.name.clone(), m.transform_point3(*muzzle), dir));
        }
        let cam = self.camera();
        let car_bones: Vec<Vec3> = self.actor_bones_world(super::boom118::CAR).unwrap_or_default().into_iter().map(|b| b.1).collect();
        let mut out = Vec::new();
        for (te, p, label) in ev {
            let best = guns.iter().map(|g| (g.1.distance(p), g)).min_by(|a, b| a.0.total_cmp(&b.0));
            match best {
                Some((dist, (name, gp, gd))) if dist <= super::flash118::MATCH_M && !super::flash118::is_spark(&label) => {
                    log::info!("flash118: t {te:.3} shot {} retail {label} at {p:.2?} -> {name} gun {dist:.2} m", shot + 1);
                    out.push((*gp, *gd));
                }
                x => {
                    let dir = cam.map_or(Vec3::NEG_Z, |(cp, _, _)| (cp - p).normalize_or(Vec3::NEG_Z));
                    // on the car body (sparks03 group, no gun near) = a bullet hitting the car: impact sparks (GUESSED)
                    let car = car_bones.iter().map(|b| b.distance(p)).fold(f32::INFINITY, f32::min);
                    let hit = super::flash118::is_spark(&label); // data: no fire_a.mov flash sprite in the group (log: on the car 0.1-0.4 m)
                    log::info!("flash118: t {te:.3} shot {} retail {label} at {p:.2?} -> no gun near (nearest {:?}), car {car:.2} m -> {}", shot + 1, x.map(|(dd, g)| format!("{} {dd:.2}", g.0)), if hit { "bullet sparks" } else { "flash at the retail position" });
                    super::flash118::push_free(p, dir, hit);
                }
            }
        }
        out
    }
}

/// cutscene10 (s10-cspaint): cmesh prop paint. Shader 0x1468d022 materials carry
/// their paint RGB in constant 0x6d36ce11 (VERIFIED in cs_lc_gangcar /
/// cs_car_2dr_muscle_saints: CarPaint_Body_LC = 66,9,9 / 255). Applied as the
/// material tint (sRGB -> linear, GUESSED). Without it the cars draw white.
const PROP_PAINT_SHADER: u32 = 0x1468_d022;
const PROP_PAINT_COLOUR: u32 = 0x6d36_ce11;

/// vis154 #283: STILWATER_CSPAINT154=0 = old (paint only for presets named "cs_...").
fn cspaint154_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CSPAINT154").map_or(true, |v| v.trim() != "0"))
}

fn prop_paint(assets: &sr_character::Assets, preset: &str, c: &mut LoadedChar) {
    // vis154 #283 CSPAINT154: cs4drStd_vk (vk01_kidnapper, paint 0.745 0.608 0.129 = material CarPaint_VK, VERIFIED) and
    // csCopCar have no underscore after "cs" -> their paint was skipped and the body drew white.
    if !preset.to_ascii_lowercase().starts_with(if cspaint154_on() { "cs" } else { "cs_" }) {
        return;
    }
    for part in &mut c.ch.parts {
        let Ok(bytes) = assets.read(&part.mesh) else { continue };
        let Ok(mesh) = sr_character::cmesh::parse(&bytes) else { continue };
        for m in mesh.materials.iter().filter(|m| m.shader == PROP_PAINT_SHADER) {
            let Some(k) = m.constant(PROP_PAINT_COLOUR) else { continue };
            if k.len() < 3 || !k[..3].iter().all(|v| v.is_finite() && (0.0..=4.0).contains(v)) {
                continue;
            }
            for pm in part.materials.iter_mut().filter(|pm| pm.id == m.id) {
                // render21: sr-render now sRGB-decodes skinned tints itself (no double decode).
                let r21 = sr_render::look23_tint_srgb(); // look23: same switch as the character tints
                pm.tint = if r21 { [k[0], k[1], k[2], 1.0] } else { [k[0].powf(2.2), k[1].powf(2.2), k[2].powf(2.2), 1.0] };
                log::info!("cutscene10: prop {preset} {} paint {:08x} = {:.3?}", part.mesh, m.id, &k[..3]);
            }
        }
    }
}

/// Root displacement of a cutscene clip at `t` seconds (game space): the
/// motion track when it adds up to the clip's root motion total, else linear.
pub fn root_motion(anim: &sr_anim::Anim, t: f32) -> Vec3 {
    let total = anim.root_motion_translation;
    if !total.is_finite() || total.length() < 1e-4 {
        return Vec3::ZERO;
    }
    let end = anim.ticks as f32;
    let u = if anim.duration() > 1e-3 { (t / anim.duration()).clamp(0.0, 1.0) } else { 1.0 };
    // scene16: follow the retail per-tick motion curve (where the actor really is at t). A small header/track end
    // mismatch is spread linearly so the clip still ends exactly on the header total (= next shot's teleport delta).
    if let Some(m) = &anim.motion
        && m.pos_times.windows(2).all(|w| w[0] <= w[1])
        && m.pos_times.last().is_none_or(|&x| x <= anim.ticks) // scene17 (s16-cs_rootmotion): times past the clip = legacy layout, use the header
        && let (Some(a), Some(b)) = (m.position_at(0.0), m.position_at(end))
        && ((b - a) - total).length() < 0.05 + 0.1 * total.length()
        && let Some(p) = m.position_at(t * sr_anim::TICKS_PER_SECOND)
    {
        return (p - a) + (total - (b - a)) * u;
    }
    total * u
}

/// Overlay quads for a playing cutscene (letterbox, fade, subtitle).
pub fn overlay(hud: &sr_ui::Hud, c: &Cinema, w: u32, h: u32) -> Vec<sr_ui::UiQuad> {
    let mut out = Vec::new();
    let (w, h) = (w as f32, h as f32);
    let bar = h * c.letterbox;
    if bar > 0.5 {
        out.push(sr_ui::UiQuad::solid(0.0, 0.0, w, bar, [0.0, 0.0, 0.0, 1.0]));
        out.push(sr_ui::UiQuad::solid(0.0, h - bar, w, bar, [0.0, 0.0, 0.0, 1.0]));
    }
    if let (Some(s), Some(f)) = (&c.subtitle, hud.font_subtitle.as_ref().or(hud.font_debug.as_ref()).or(hud.font_big.as_ref())) {
        let px = 22.0 * (h / sr_ui::REFERENCE_HEIGHT).max(0.25);
        // cutscene9: word-wrap to 80% of the width, bottom-centred (layout GUESSED).
        let mw = |t: &str| f.font.measure(t) * px / f.font.height().max(1) as f32;
        let mut lines: Vec<String> = Vec::new();
        for word in s.split_whitespace() {
            match lines.last_mut() {
                Some(l) if mw(&format!("{l} {word}")) <= w * 0.8 => {
                    l.push(' ');
                    l.push_str(word);
                }
                _ => lines.push(word.to_owned()),
            }
        }
        let n = lines.len() as f32;
        for (i, l) in lines.iter().enumerate() {
            let tw = mw(l);
            let y = h - bar - px * (0.4 + 1.2 * (n - i as f32));
            sr_ui::text(&mut out, f, l, (w - tw) * 0.5 + 1.5, y + 1.5, px, [0.0, 0.0, 0.0, 0.85], sr_ui::Align::Left);
            sr_ui::text(&mut out, f, l, (w - tw) * 0.5, y, px, [1.0; 4], sr_ui::Align::Left);
        }
    }
    if c.fade > 0.001 {
        // scene12: the overlay blends in LINEAR space on an sRGB target; retail (Xbox) fades in gamma
        // space. Black at gamma alpha a = linear factor (1-a)^2.2 (else a 50% fade looked ~25% dark).
        let a = 1.0 - (1.0 - c.fade.clamp(0.0, 1.0)).powf(2.2);
        out.push(sr_ui::UiQuad::solid(0.0, 0.0, w, h, [0.0, 0.0, 0.0, a]));
    }
    out
}

/// scene17: lip-sync coverage (STILWATER_FACE_DEBUG): per actor + clip, the animated face curves, how many the
/// actor's morph bank has, and the cutscene time of the strongest mouth motion (for close-up checks).
fn face_coverage(d: &CutsceneDef, rigs: &HashMap<String, super::faces::FaceRig>, chars: &HashMap<String, GpuChar>, clips: &HashMap<String, sr_anim::Anim>) {
    let mut w = Vec::new();
    for a in &d.actors {
        let rig = rigs.get(&key(&a.preset));
        let own = chars.contains_key(&actor_key(&a.name));
        for (shot, _, c) in &a.shots {
            let (Some(c), Some(s)) = (c, d.camera.shots.get(*shot)) else { continue };
            let Some(anim) = clips.get(&key(c)) else { continue };
            let (mut best, mut best_t, mut curves, mut hit) = (0.0f32, 0.0f32, 0usize, 0usize);
            let mut lt = 0.0;
            while lt <= anim.duration() {
                super::faces::curve_weights(anim, lt, &mut w);
                if lt == 0.0 || w.len() > curves {
                    curves = curves.max(w.len());
                    hit = hit.max(w.iter().filter(|(h, _)| rig.is_some_and(|r| r.has_target(*h))).count());
                }
                let tot: f32 = w.iter().filter(|(h, _)| rig.is_some_and(|r| r.has_target(*h))).map(|x| x.1).sum();
                if tot > best { best = tot; best_t = s.start + lt; }
                lt += 1.0 / 30.0;
            }
            // avs18: per-clip lip-sync timeline (active windows in cutscene time) + clip/shot spans + key tick range.
            {
                let mut wins: Vec<(f32, f32)> = Vec::new();
                let mut lt2 = 0.0f32;
                while lt2 <= anim.duration() {
                    super::faces::curve_weights(anim, lt2, &mut w);
                    let tot: f32 = w.iter().map(|x| x.1).sum();
                    if tot > 0.12 {
                        let t = s.start + lt2;
                        match wins.last_mut() { Some(l) if t - l.1 < 0.5 => l.1 = t, _ => wins.push((t, t)) }
                    }
                    lt2 += 1.0 / 30.0;
                }
                let last_key = anim.aux.as_ref().map_or(0, |x| x.records.iter().filter_map(|r| r.keys.last().map(|k| k.0)).max().unwrap_or(0));
                let nrec = anim.aux.as_ref().map_or(0, |x| x.records.len());
                let next = a.shots.iter().map(|x| x.0).filter(|x| *x > *shot).min().and_then(|n| d.camera.shots.get(n)).map_or(-1.0, |x| x.start);
                let ws: Vec<String> = wins.iter().map(|(a, b)| format!("{a:.1}-{b:.1}")).collect();
                log::info!("avs18 facetl: {} {c} start {:.2} dur {:.2} next_clip_at {next:.2} flags {:#x} aux_err {:?} aux_recs {nrec} last_key_tick {last_key} ({:.2} s) active [{}]", a.name, s.start, anim.duration(), anim.flags, anim.aux_error, last_key as f32 / sr_anim::TICKS_PER_SECOND, ws.join(" "));
            }
            if curves > 0 || a.is_player() {
                log::info!("scene17 faces: {} ({}{}) shot {} {c}: {curves} curves, {hit} in bank (rig {}), peak sum {best:.2} at t {best_t:.2}",
                    a.name, a.preset, if own { ", own body" } else { "" }, shot + 1, rig.map_or(0, |r| r.target_count()));
            }
        }
    }
}

/// scene13: pose-continuity test across shot cuts (STILWATER_CS_ANALYZE=1). For each actor whose clip changes
/// at a cut, the pelvis world position just before the cut (old clip) and just after (new clip) is compared
/// for candidate clip-time mappings (offset into the clip = k * (clip - shot) excess) and model yaws. The
/// mapping retail uses should make the cuts continuous (the scene is animated as one timeline in Max).
fn analyze_continuity(d: &CutsceneDef, chars: &HashMap<String, GpuChar>, clips: &HashMap<String, sr_anim::Anim>) {
    let ks = [0.0f32, 0.25, 0.5, 0.75, 1.0];
    let yaws: [(&str, f32); 4] = [("-slate", -d.slate_yaw), ("+slate", d.slate_yaw), ("zero", 0.0), ("pi-slate", std::f32::consts::PI - d.slate_yaw)];
    let mut tot = vec![vec![(0.0f32, 0usize); yaws.len()]; ks.len()];
    for a in &d.actors {
        let Some(body) = body_for(chars, a) else { continue };
        let rig = &body.ch.rig;
        let bone = rig.bones.iter().position(|b| b.name.to_ascii_lowercase().contains("pelvis")).unwrap_or(0);
        // (shot, clip) entries in shot order
        let entries: Vec<(usize, &str)> = a.shots.iter().filter_map(|(s, _, c)| c.as_deref().map(|c| (*s, c))).collect();
        for w in entries.windows(2) {
            let ((sa, ca), (sb, cb)) = (w[0], w[1]);
            let (Some(xa), Some(xb)) = (clips.get(&key(ca)), clips.get(&key(cb))) else { continue };
            let (Some(sha), Some(shb)) = (d.camera.shots.get(sa), d.camera.shots.get(sb)) else { continue };
            let cut = shb.start;
            if sb != sa + 1 { continue; } // only direct cuts
            let (pa, _) = a.state(sa);
            let (pb, _) = a.state(sb);
            let (Some(pa), Some(pb)) = (pa, pb) else { continue };
            let la = xa.duration() - (sha.end - sha.start);
            let lb = xb.duration() - (shb.end - shb.start);
            let mut line = format!("scene13 cont {} shot {}->{} excess {:.2}/{:.2}:", a.name, sa + 1, sb + 1, la, lb);
            for (ki, k) in ks.iter().enumerate() {
                let ta = (cut - sha.start + k * la).clamp(0.0, xa.duration());
                let tb = (k * lb).clamp(0.0, xb.duration());
                let ga = xa.sample(rig, ta);
                let gb = xb.sample(rig, tb);
                for (yi, (_, yaw)) in yaws.iter().enumerate() {
                    let q = glam::Quat::from_rotation_y(*yaw);
                    let wa = Mat4::from_rotation_translation(q, d.world(pa + root_motion(xa, ta))).transform_point3(ga.get(bone).map_or(Vec3::ZERO, |m| m.w_axis.truncate()));
                    let wb = Mat4::from_rotation_translation(q, d.world(pb + root_motion(xb, tb))).transform_point3(gb.get(bone).map_or(Vec3::ZERO, |m| m.w_axis.truncate()));
                    let e = (wa - wb).length();
                    tot[ki][yi].0 += e.min(3.0);
                    tot[ki][yi].1 += 1;
                    if yi == 0 { line.push_str(&format!(" k{k}={e:.2}")); }
                }
            }
            log::info!("{line}");
            // scene13: details for every pair (teleport delta, root motion, pelvis offsets in model space)
            let ta = (cut - sha.start).clamp(0.0, xa.duration());
            let ga = xa.sample(rig, ta);
            let gb = xb.sample(rig, 0.0);
            let bo = |g: &[Mat4]| g.get(bone).map_or(Vec3::ZERO, |m| m.w_axis.truncate());
            let mo = |x: &sr_anim::Anim| x.motion.as_ref().map(|m| (m.pos_times.len(), m.position_at(0.0), m.position_at(x.ticks as f32)));
            log::info!("scene13 detail {} {}->{}: tele {:?}->{:?} d {:?} | A rmT {:?} rmR {:?} rm(ta) {:?} motion {:?} pelvisA {:?} | B rmT {:?} pelvisB0 {:?} motionB {:?}",
                a.name, sa + 1, sb + 1, pa, pb, pb - pa, xa.root_motion_translation, xa.root_motion_rotation, root_motion(xa, ta), mo(xa), bo(&ga), xb.root_motion_translation, bo(&gb), mo(xb));
        }
    }
    for (ki, k) in ks.iter().enumerate() {
        let row: Vec<String> = yaws.iter().enumerate().map(|(yi, (n, _))| format!("{n}={:.3}", tot[ki][yi].0 / tot[ki][yi].1.max(1) as f32)).collect();
        log::info!("scene13 cont TOTAL k={k} (n={}) mean err m: {}", tot[ki][0].1, row.join(" "));
    }
}

/// face107: STILWATER_FACE107=0 = old (clip-less actors face the slate's yaw, ignoring their start navpoint).
fn face107_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FACE107").as_deref() != Ok("0"))
}

/// idle105: STILWATER_IDLE105=0 = old (actors without a clip stand in the bind pose).
fn idle105_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_IDLE105").as_deref() != Ok("0"))
}

/// scene24: cutscene light-set radius / intensity scale (STILWATER_CS_LR / STILWATER_CS_LI, default 1.0).
fn cs_light_scale() -> (f32, f32) {
    static V: std::sync::OnceLock<(f32, f32)> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        let f = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<f32>().ok()).filter(|x| x.is_finite() && *x >= 0.0).unwrap_or(1.0);
        (f("STILWATER_CS_LR"), f("STILWATER_CS_LI"))
    })
}

/// cut32: once per (actor, item): which rig tag / bone the held item uses, the tag offset, and where the hand
/// bone and the item origin end up (evidence for user s32 item 2, guns beside the hands).
fn cut32_log_hand(actor: &str, item: &str, ch: &sr_character::Character, global: &[Mat4], m: Mat4) {
    static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let k = format!("{actor}/{item}");
    { let mut g = SEEN.lock().unwrap(); if g.contains(&k) { return; } g.push(k); }
    let tags: Vec<String> = ch.rig.tags.iter().map(|t| format!("{}@{}({:.3},{:.3},{:.3})", t.name, ch.rig.bones.get(t.bone).map_or("?", |b| b.name.as_str()), t.translation.x, t.translation.y, t.translation.z)).collect();
    let hb = ["bip01 r hand", "bip01 l hand"].iter().map(|n| ch.rig.find(n).and_then(|b| global.get(b)).map(|g| g.w_axis.truncate())).collect::<Vec<_>>();
    if let Some(t) = ch.rig.tags.iter().find(|t| t.name.eq_ignore_ascii_case("r-hand")) {
        let b = &ch.rig.bones[t.bone];
        let local = b.parent.and_then(|p| Some(global.get(p)?.inverse() * *global.get(t.bone)?));
        log::info!("cut32 rhand: {actor}: tag rot {:.3?} bone {} parent {:?} bind local {:.3?} posed local {:.3?}", t.rotation, b.name, b.parent.map(|p| ch.rig.bones[p].name.clone()), b.local_offset, local.map(|m| (m.w_axis.truncate(), glam::Quat::from_mat4(&m))));
    }
    log::info!("cut32 hand: {actor} {item}: item origin {:.3?} hand bones(rig space) r {:.3?} l {:.3?} tags {:?}", m.w_axis.truncate(), hb[0], hb[1], tags);
}

/// cut32: held-item transform for cutscene actors. STILWATER_CUT32_HV=<n> picks a convention (evidence runs):
/// 0 = combat::hand_transform (tag rotation transposed), 1 = tag rotation as stored, 2 = tag bone's parent,
/// 3 = bone only (no tag rotation), 4 = prop key as absolute offset, 5 = prop bone at its bind offset (DEFAULT with cut32).
pub fn cs_hand_transform(ch: &sr_character::Character, global: &[Mat4], model: Mat4, hand: Hand, item: &str) -> Option<Mat4> {
    static HV: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    // cut32 default (STILWATER_CUT32 on): 5 = the prop bone at its bind offset under the animated hand. Verified by
    // shots (out/cut32/hv_cmp2, x_cmp, de_zoom): the retail clips' own R-/L-HandProp keys put the item 10-18 cm off
    // the palm in relaxed poses (u1: guns beside the hands, spray can on the fingers); with the bind offset the items
    // sit in the palm and the aiming poses are unchanged. WHY retail's prop keys decode off is not known (GUESSED).
    // Long two-handed items keep the clip's prop keys: tss_intro 82.5 the WR AK47 grip sits in the hand only with them
    // (the key carries the ~18 cm from the mesh centre to its grip; out/cut32/v_ab.jpg voc vs vnc). GUESSED split.
    let long = ["ak47", "shotgun", "m16", "rifle", "sniper", "rpg", "spas", "ar50", "t3k", "baseball_bat", "12_gauge", "twelve_gauge"].iter().any(|k| item.to_ascii_lowercase().contains(k));
    let hv = match std::env::var("STILWATER_CUT32_HV").ok().and_then(|v| v.trim().parse::<u32>().ok()) {
        Some(v) => v,
        None => *HV.get_or_init(|| if super::cut32_on() { 5 } else { 0 }),
    };
    let hv = if hv == 5 && long && std::env::var_os("STILWATER_CUT32_HV").is_none() { 0 } else { hv };
    // hand104b (user s104: the SR1 intro watchcase lay sideways on the palm; retail = upright open case facing the camera):
    // non-firearm props keep the clip's ANIMATED prop-bone rotation (retail turns the prop with it) at the bind position.
    // VERIFIED tss_intro t 4-6 out/s104/hand104b v5 vs v6 (+ YouTube retail frame). Firearms stay 5. STILWATER_HAND104=0 = old.
    let hv = if hv == 5 && !is_firearm(item) && super::hand104_on() && std::env::var_os("STILWATER_CUT32_HV").is_none() { 6 } else { hv };
    if hv == 0 { return combat::hand_transform(ch, global, model, hand); }
    let names: &[&str] = if hand == Hand::Left { &["left hand", "l-hand", "bip01 l hand"] } else { &["right hand", "r-hand", "bip01 r hand"] };
    let tag = ch.rig.tags.iter().find(|t| names.iter().any(|n| t.name.eq_ignore_ascii_case(n)))?;
    let bone = if hv == 2 { ch.rig.bones.get(tag.bone)?.parent? } else { tag.bone };
    let mut g = *global.get(bone)?;
    if hv >= 4 && let Some(p) = ch.rig.bones.get(bone).and_then(|b| b.parent) {
        // 4: an animated prop bone's position key is the absolute local offset (not bind + key)
        // 5: the prop bone's animated rotation is dropped (bind-local prop bone)
        let gp = *global.get(p)?;
        let local = gp.inverse() * g;
        let bind = ch.rig.bones[bone].local_offset;
        let (_, q, tr) = local.to_scale_rotation_translation();
        let moved = (tr - bind).length() > 1.0e-4;
        let released = super::intro113::released(tr, bind); // intro113: thrown / dropped prop follows its clip bone
        g = match hv {
            5 | 6 if released => g, // intro113
            4 if moved => gp * Mat4::from_rotation_translation(q, tr - bind),
            5 => gp * Mat4::from_translation(bind),
            6 => gp * Mat4::from_rotation_translation(q, bind), // hand104b: animated prop-bone rotation, bind position
            7 => g, // cine115 (#14 probe): the clip's full animated prop bone (rotation + position key)
            _ => g,
        };
    }
    let rot = match hv { 1 => tag.rotation, 3 => glam::Mat3::IDENTITY, _ => tag.rotation.transpose() }; // 4/5 keep the transposed tag
    let tag_m = Mat4::from_translation(tag.translation) * Mat4::from_mat3(rot);
    let mirror = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    // STILWATER_CUT32_HR (evidence): a = current, b = tag as stored, c = tag^T outside the mirror, d = tag outside,
    // e / f = current rolled +-90 deg about the barrel
    static HR: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let hr = HR.get_or_init(|| std::env::var("STILWATER_CUT32_HR").unwrap_or_else(|_| "a".into()));
    let tag_s = Mat4::from_translation(tag.translation) * Mat4::from_mat3(tag.rotation);
    let roll = |a: f32| Mat4::from_rotation_z(a.to_radians());
    let out = match hr.as_str() {
        "b" => model * mirror * g * tag_s * mirror,
        "c" => model * mirror * g * mirror * tag_m,
        "d" => model * mirror * g * mirror * tag_s,
        "e" => model * mirror * g * tag_m * mirror * roll(90.0),
        "f" => model * mirror * g * tag_m * mirror * roll(-90.0),
        _ => model * mirror * g * tag_m * mirror,
    };
    // hand115 (USER #14, shot incoming_user_s115/02): the tss_intro hustler's fingers came up THROUGH the open watchcase's
    // bottom tray (out/s115/cine115/h67_crops3.jpg: hv 6 and the full clip bone hv 7 both). Retail holds the open case
    // on the palm (tray resting on the fingers, hand104b retail frame) -> lift the case by the finger depth along world up.
    // 0.08 m GUESSED (fingers ~6 cm above the tray at t 6 / 8 measured on the shot + ~2 cm finger thickness).
    // STILWATER_HAND115=0 = old (c104_2); STILWATER_HAND115_UP=<m> tuning.
    // grip119 (USER #39, shot incoming_user_s119/01: retail HOLDS the case, its edge in the hand and the fingers wrapped
    // round it; hand115 left it floating above a flat hand). Test cine119_grip_geo (job scene12 12201): in the case frame
    // the clip's own finger joints (tss_intro_hustler_1, curled 43-57 deg at the middle joint, VERIFIED data) sit under the
    // case centre: Finger11 joint (0.074,-0.001), tip (0.068,0.031); tray plate y -0.04..0.02, +x edge 0.179 (VERIFIED mesh).
    // Shift the case in its own frame so its +x edge lies inside the finger curl and the tray rests on the fingers:
    // (-0.115, 0.035, 0) GUESSED from that geometry. STILWATER_GRIP119=0 = hand115 lift; STILWATER_GRIP119_OFF="x y z" tuning.
    if super::cine119::grip_on() && item.to_ascii_lowercase().contains("watchcase") && !matches!(hv, 0..=4) {
        let out = out * Mat4::from_translation(super::cine119::grip_off());
        return out.is_finite().then_some(out);
    }
    let out = if hand115_on() && item.to_ascii_lowercase().contains("watchcase") && !matches!(hv, 0..=4) {
        static UP: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
        let up = *UP.get_or_init(|| std::env::var("STILWATER_HAND115_UP").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.08));
        Mat4::from_translation(Vec3::Y * up) * out
    } else { out };
    out.is_finite().then_some(out)
}

/// hand115: see cs_hand_transform. STILWATER_HAND115=0 = old.
pub fn hand115_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HAND115").map_or(true, |v| v.trim() != "0"))
}

/// cut32: once per (actor, clip): clip bone-map length vs the actor rig, and the prop bones' tracks.
fn cut32_log_clip(actor: &str, clip: &str, anim: &sr_anim::Anim, rig: &sr_anim::Rig) {
    static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let k = format!("{actor}/{clip}");
    { let mut g = SEEN.lock().unwrap(); if g.contains(&k) || g.len() > 400 { return; } g.push(k); }
    let props: Vec<String> = rig.bones.iter().enumerate().filter(|(_, b)| b.name.to_ascii_lowercase().contains("prop")).map(|(i, b)| format!("{}#{} track {}", b.name, i, anim.tracks.get(i).is_some_and(|t| t.is_some()))).collect();
    log::info!("cut32 clip: {actor} {clip}: anim bones {} rig bones {} (main {}) props {:?}", anim.bone_count, rig.bones.len(), rig.main_bone_count, props);
}
