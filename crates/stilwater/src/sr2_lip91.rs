// SPDX-License-Identifier: Apache-2.0
//! lip91 (session 91): the player's mouth moves while a creator preview voice line plays
//! (USER s91: "He doesn't move his mouth when playing the samples in the creator").
//!
//! VERIFIED retail data (common xtbls, _engine_scratch/s41/sr2/sr2tbl41/xtbl):
//!  * creation_lipsync_animations.xtbl: per creator voice (MALE_WHITE..FEMALE_LATINO) 4 Chances
//!    = (Trigger, Variant, Animation lipsync_<WM|BM|HM|WF|BF|HF><1..4>);
//!  * GML1.xtbl Actions lipsync_WM3 -> wmplayer_congrat_self_15.animx etc. = one face clip PER VOICE LINE,
//!    named like the voice line (WMPLAYER_CONGRAT_SELF_15 in audio_boot.idx_map; Variant 14 = _15).
//!  * VERIFIED (11782 log): those per-line clips are FACE BONE animations (no morph tracks): wmplayer_timeout_12 =
//!    tracks Blink, Cheeks, Eyebrow-L/R, Jaw, MouthLower-L/R, MouthUpper-L/R (rig bones 119..123 = Jaw/Mouth*).
//!    Other '<x>player_*' clips (crowd control lines) carry flag-0x10 morph tracks (cmbod_human_pc_fac targets, sr2lips60).
//! So the creator voice sample = one of the 4 retail (line, lipsync clip) pairs; the clip's face bones are laid
//! over the creator body pose (and its morph tracks, if any, on the sr2_lips60::FaceRig) in sync with the line.
//! Lines without a retail face clip (taunts / compliments, any other bark): GUESSED fallback = the retail
//! talking curves of a lipsync clip of the same voice, looped and gated by the line's real loudness
//! (sr2_sfx61::env91 RMS) -> mouth moves only while sound is heard. Idle: retail blinks (sr2_lips60::MissionFace).
//! Switch: STILWATER_LIP91=0 = old (frozen face). STILWATER_LIP91_DEBUG=1 logs weights.

use sr_anim::sr2_anim::Sr2Morph;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LIP91").map_or(true, |v| v.trim() != "0"))
}
fn dbg() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(dbg_raw146); } dbg_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn dbg_raw146() -> bool { std::env::var("STILWATER_LIP91_DEBUG").is_ok_and(|v| v.trim() != "0") }

/// player voice prefixes in pcr01 voice order (same as sr2_pose90)
pub(crate) const PREFIX: [&str; 6] = ["WM", "BM", "HM", "WF", "BF", "HF"];
const VOICE_NAMES: [&str; 6] = ["MALE_WHITE", "MALE_BLACK", "MALE_LATINO", "FEMALE_WHITE", "FEMALE_BLACK", "FEMALE_LATINO"];

/// retail GML1.xtbl Actions lipsync_<X><n> -> clip (VERIFIED, _engine_scratch/s41/sr2/sr2tbl41/xtbl/GML1.xtbl.common)
const LIPSYNC_ACTIONS: [(&str, &str); 24] = [
    ("lipsync_WM1", "wmplayer_timeout_12"), ("lipsync_WM2", "wmplayer_timeout_04"), ("lipsync_WM3", "wmplayer_congrat_self_15"), ("lipsync_WM4", "wmplayer_collide_npc_14"),
    ("lipsync_WF1", "wfplayer_dismiss_13"), ("lipsync_WF2", "wfplayer_congrat_self_07"), ("lipsync_WF3", "wfplayer_congrat_self_03"), ("lipsync_WF4", "wfplayer_congrat_self_01"),
    ("lipsync_HM1", "hmplayer_timeout_12"), ("lipsync_HM2", "hmplayer_thr_driver_extract_27"), ("lipsync_HM3", "hmplayer_congrat_self_21"), ("lipsync_HM4", "hmplayer_collide_npc_01"),
    ("lipsync_HF1", "hfplayer_timeout_10"), ("lipsync_HF2", "hfplayer_timeout_09"), ("lipsync_HF3", "hfplayer_congrat_self_18"), ("lipsync_HF4", "hfplayer_congrat_self_04"),
    ("lipsync_BM1", "bmplayer_timeout_11"), ("lipsync_BM2", "bmplayer_spe_arrested_02"), ("lipsync_BM3", "bmplayer_dismiss_14"), ("lipsync_BM4", "bmplayer_dismiss_11"),
    ("lipsync_BF1", "bfplayer_timeout_12"), ("lipsync_BF2", "bfplayer_timeout_11"), ("lipsync_BF3", "bfplayer_timeout_07"), ("lipsync_BF4", "bfplayer_timeout_04"),
];
/// face bones a lipsync clip may drive (retail rig names, VERIFIED in wmplayer_timeout_12)
const FACE_BONES: [&str; 9] = ["Jaw", "MouthLower-L", "MouthLower-R", "MouthUpper-L", "MouthUpper-R", "Blink", "Cheeks", "Eyebrow-L", "Eyebrow-R"];

// ---- retail data
struct Data {
    /// voice idx -> [(voice line name upper, clip name lower)] from creation_lipsync_animations + GML1/GFL1 lipsync_ actions
    samples: Vec<Vec<(String, String)>>,
    /// clip / line name (lower, no ext) -> (morph tracks, ticks)
    clips: HashMap<String, (Vec<Sr2Morph>, f32)>,
    /// clip name -> (face bone clip, rig bone indices of its face tracks); rig bone count
    bones: HashMap<String, (sr_anim::sr2_pose::Sr2Clip, Vec<usize>)>,
    rig_bones: usize,
}
static DATA: OnceLock<Data> = OnceLock::new();
static LOADING: AtomicBool = AtomicBool::new(false);

fn xml_all<'a>(s: &'a str, tag: &str) -> Vec<&'a str> {
    let (o, c) = (format!("<{tag}>"), format!("</{tag}>"));
    s.split(o.as_str()).skip(1).filter_map(|p| p.split(c.as_str()).next()).map(str::trim).collect()
}

/// Load the retail lipsync table + every '<x>player_*' face clip of anims.vpp_pc once (background thread).
pub(crate) fn start_load() {
    if !on() || LOADING.swap(true, Ordering::Relaxed) { return; }
    let _ = std::thread::Builder::new().name("lip91".into()).spawn(|| {
        let t0 = std::time::Instant::now();
        let mut d = Data { samples: vec![Vec::new(); 6], clips: HashMap::new(), bones: HashMap::new(), rig_bones: 0 };
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
            // lipsync_<X><n> -> clip file (GML1 / GFL1 Actions)
            let mut act: HashMap<String, String> = HashMap::new();
            for t in ["GML1.xtbl", "GFL1.xtbl"] {
                let Some(b) = inst.read(t) else { continue };
                let s = String::from_utf8_lossy(&b);
                for part in s.split("<ID>").skip(1) {
                    let Some((id, rest)) = part.split_once("</ID>") else { continue };
                    if !id.trim().to_ascii_lowercase().starts_with("lipsync_") { continue; }
                    if let Some(f) = rest.split("<Filename>").nth(1).and_then(|r| r.split("</Filename>").next()) {
                        act.entry(id.trim().to_ascii_lowercase()).or_insert_with(|| f.trim().trim_end_matches(".animx").to_ascii_lowercase());
                    }
                }
            }
            if act.is_empty() {
                // GML1/GFL1 read from the install held no lipsync_ actions: the retail rows (VERIFIED, s41 dump GML1.xtbl Actions)
                for (k, v) in LIPSYNC_ACTIONS { act.insert(k.to_ascii_lowercase(), v.to_string()); }
            }
            if let Some(b) = inst.read("creation_lipsync_animations.xtbl") {
                let s = String::from_utf8_lossy(&b);
                for e in s.split("<Entry>").skip(1) {
                    let Some(name) = xml_all(e, "Name").first().map(|x| x.to_ascii_uppercase()) else { continue };
                    let Some(vi) = VOICE_NAMES.iter().position(|v| *v == name) else { continue };
                    for a in xml_all(e, "Animation") {
                        if let Some(clip) = act.get(&a.to_ascii_lowercase()) { d.samples[vi].push((clip.to_ascii_uppercase(), clip.clone())); }
                    }
                }
            }
            log::info!("lip91: retail creator samples {:?} (lipsync actions {}, table {})", d.samples, act.len(), inst.read("creation_lipsync_animations.xtbl").map_or(0, |b| b.len()));
        }
        let rig = crate::sr2_peds::load_rig2();
        let face_idx: Vec<usize> = rig.as_ref().map(|r| r.bones.iter().enumerate().filter(|(_, b)| FACE_BONES.iter().any(|f| f.eq_ignore_ascii_case(&b.name))).map(|(i, _)| i).collect()).unwrap_or_default();
        d.rig_bones = rig.as_ref().map_or(0, |r| r.bones.len());
        if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install()
            && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc"))
        {
            let mut n = 0;
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                let Some(stem) = l.strip_suffix(".anim_pc") else { continue };
                if !(stem.len() > 8 && &stem[2..8] == "player" && PREFIX.iter().any(|p| stem.starts_with(&p.to_ascii_lowercase()))) { continue; }
                n += 1;
                let Ok(b) = v.read(e) else { continue };
                let Ok(a) = sr_anim::sr2_anim::Sr2Anim::parse(&b) else { continue };
                if let Some(r) = rig.as_ref() {
                    let fb: Vec<usize> = a.tracks.iter().map(|(i, _)| *i).filter(|i| face_idx.contains(i)).collect();
                    if !fb.is_empty() { d.bones.insert(stem.to_string(), (sr_anim::sr2_pose::Sr2Clip::new(stem, &a, r), fb)); }
                }
                d.clips.insert(stem.to_string(), (a.morphs, a.ticks as f32));
            }
            log::info!("lip91: {n} '<x>player_*' clips in anims.vpp_pc, {} with face morph tracks, {} with face bone tracks: {:?}", d.clips.values().filter(|c| !c.0.is_empty()).count(), d.bones.len(), { let mut k: Vec<&String> = d.bones.keys().collect(); k.sort(); k });
        }
        // which bones do the retail per-line clips move (jaw?) - diagnostic
        if let Some(rig) = rig.as_ref() {
            let face: Vec<String> = rig.bones.iter().enumerate().filter(|(_, b)| { let l = b.name.to_ascii_lowercase(); ["jaw", "lip", "mouth", "head", "tongue"].iter().any(|k| l.contains(k)) }).map(|(i, b)| format!("{i}:{}", b.name)).collect();
            log::info!("lip91: rig face-ish bones {face:?}");
            if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) {
                for c in ["wmplayer_congrat_self_15", "wmplayer_timeout_12", "wmplayer_congrat_self_01", "wmplayer_taunt_flipoff_01"] {
                    match v.find(&format!("{c}.anim_pc")).and_then(|e| v.read(e).ok()).and_then(|b| sr_anim::sr2_anim::Sr2Anim::parse(&b).ok()) {
                        Some(a) => log::info!("lip91: clip {c}: ticks {} morphs {} bone tracks {:?}", a.ticks, a.morphs.len(), a.tracks.iter().map(|(i, _)| rig.bones.get(*i).map_or("?", |b| b.name.as_str())).collect::<Vec<_>>()),
                        None => log::info!("lip91: clip {c}: not in anims.vpp_pc"),
                    }
                }
            }
        }
        log::info!("lip91: data loaded in {:.0} ms", t0.elapsed().as_secs_f32() * 1000.0);
        let _ = DATA.set(d);
    });
}

/// Creator voice sample for voice `vi`: a retail (line, lipsync clip) pair (random of the 4), None = not loaded.
pub(crate) fn sample91(vi: usize) -> Option<String> {
    if !on() { return None; }
    start_load();
    let s = DATA.get()?.samples.get(vi)?;
    if s.is_empty() { return None; }
    static K: AtomicU64 = AtomicU64::new(0);
    let k = (K.fetch_add(1, Ordering::Relaxed) as usize + (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as usize) >> 10)) % s.len();
    Some(s[k].0.clone())
}

// ---- player face rig
static GEN: AtomicU64 = AtomicU64::new(0);
static FACE: Mutex<Option<(u64, Box<crate::sr2_lips60::FaceRig>)>> = Mutex::new(None);

/// sr2_player: `b` is about to be uploaded as the player body -> build its face rig (background, LOD0 copy).
pub(crate) fn body91(b: &crate::sr2_peds::CpuBody) {
    if !on() { return; }
    let g = GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let Some(l0) = b.lods.first() else { return };
    let parts: Vec<crate::sr2_peds::CpuPart> = l0.iter().map(|p| crate::sr2_peds::CpuPart { name: p.name.clone(), verts: p.verts.clone(), indices: p.indices.clone(), draws: p.draws.clone(), uv1: p.uv1.clone(), uvd: p.uvd.clone() }).collect();
    let copy = crate::sr2_peds::CpuBody { name: b.name.clone(), lods: vec![parts], textures: Vec::new(), weight: b.weight, female: b.female, cats: Vec::new(), role: None };
    let _ = std::thread::Builder::new().name("lip91face".into()).spawn(move || {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return };
        let banks = crate::sr2_lips60::bank_names(&copy, "");
        let f = crate::sr2_lips60::prepare(&inst, &copy, &banks, crate::sr2_peds::mirror51());
        log::info!("lip91: player face rig gen {g} banks {banks:?} -> {}", if f.is_some() { "ok" } else { "none" });
        if let Some(f) = f && GEN.load(Ordering::SeqCst) == g { *FACE.lock().unwrap_or_else(|e| e.into_inner()) = Some((g, Box::new(f))); }
    });
}

// ---- speaking
enum Mode { Retail, Env }
struct Speak { h: i64, line: String, clip: String, mode: Mode, t: f32, started: bool, gate: f32, log_t: f32, fade: f32 }
static SPEAK: Mutex<Option<Speak>> = Mutex::new(None);
static IDLE: Mutex<Option<crate::sr2_lips60::MissionFace>> = Mutex::new(None);

/// A player voice line `line` (e.g. WMPLAYER_CONGRAT_SELF_15) started playing as sfx handle `h`.
pub(crate) fn speak91(line: &str, h: i64) {
    if !on() || h <= 0 { return; }
    start_load();
    let l = line.to_ascii_lowercase();
    let Some(d) = DATA.get() else { log::info!("lip91: {line}: data not loaded yet"); return };
    let has = |c: &String| d.bones.contains_key(c) || d.clips.get(c).is_some_and(|m| !m.0.is_empty());
    let (clip, mode) = if has(&l) { (l.clone(), Mode::Retail) } else {
        // GUESSED fallback: a retail lipsync clip of the same voice (prefix), else any
        let p = &l[..2.min(l.len())];
        let mut ks: Vec<&String> = d.bones.keys().filter(|k| k.starts_with(p)).collect();
        if ks.is_empty() { ks = d.bones.keys().collect(); }
        if ks.is_empty() { ks = d.clips.keys().filter(|k| has(k)).collect(); }
        ks.sort();
        // prefer the creator sample clips of this voice (retail face bone lipsync)
        let pref = d.samples.iter().flatten().map(|x| &x.1).find(|c| c.starts_with(p) && d.bones.contains_key(*c));
        match pref.or(ks.first().copied()) { Some(c) => (c.clone(), Mode::Env), None => { log::info!("lip91: {line}: no face clip"); return } }
    };
    log::info!("lip91: speak {line} handle {h}: {} face clip {clip}", if matches!(mode, Mode::Retail) { "RETAIL" } else { "GUESSED loudness-gated" });
    *SPEAK.lock().unwrap_or_else(|e| e.into_inner()) = Some(Speak { h, line: line.to_string(), clip, mode, t: 0.0, started: false, gate: 0.0, log_t: 0.0, fade: 0.0 });
}

/// Weights for this frame (talking or idle blinks).
fn weights(dt: f32) -> Vec<(u32, f32)> {
    let mut g = SPEAK.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = g.as_mut() && let Some(d) = DATA.get() && let Some((m, ticks)) = d.clips.get(&s.clip) {
        let env = crate::sr2_sfx61::env91(s.h);
        let playing = crate::sr2_sfx61::is_playing61(s.h);
        if env.is_some() { s.started = true; }
        if s.started { s.t += dt; s.fade = (s.fade + dt / 0.1).min(1.0); }
        let done = match s.mode { Mode::Retail => s.started && !playing && s.t * 60.0 >= *ticks, Mode::Env => s.started && !playing } || (!s.started && !playing);
        if done || s.t > 30.0 {
            log::info!("lip91: speak {} done after {:.2} s", s.line, s.t);
            *g = None;
            return Vec::new();
        }
        let w = match s.mode {
            Mode::Retail => crate::sr2_lips60::weights_at(m, (s.t * 60.0).min(*ticks)),
            Mode::Env => {
                let rms = if playing { env.map_or(0.0, |e| e.1) } else { 0.0 };
                let target = ((rms - 0.01) / 0.06).clamp(0.0, 1.0); // GUESSED gate
                let k = if target > s.gate { 1.0 - (-dt / 0.03).exp() } else { 1.0 - (-dt / 0.08).exp() };
                s.gate += (target - s.gate) * k;
                let span = (*ticks).max(30.0);
                let gate = s.gate;
                crate::sr2_lips60::weights_at(m, (s.t * 60.0) % span).into_iter().map(|(h, w)| (h, w * gate)).collect()
            }
        };
        s.log_t += dt;
        if dbg() || s.log_t >= 0.25 {
            s.log_t = 0.0;
            log::info!("lip91: talk {} t {:.2} rms {:.3} gate {:.2} active {} max {:.2}", s.line, s.t, env.map_or(0.0, |e| e.1), s.gate, w.len(), w.iter().fold(0.0f32, |a, x| a.max(x.1)));
        }
        return w;
    }
    drop(g);
    let mut i = IDLE.lock().unwrap_or_else(|e| e.into_inner());
    i.get_or_insert_with(Default::default).weights("lip91_player_face", dt)
}

/// Per frame (after the player body palette): morph the player face. `models` = the player body LOD0 chunk models.
pub(crate) fn frame91(renderer: &sr_render::Renderer, models: &[&sr_render::GpuModel], dt: f32) {
    if !on() { return; }
    start_load();
    let w = weights(dt);
    let mut f = FACE.lock().unwrap_or_else(|e| e.into_inner());
    let Some((g, face)) = f.as_mut() else { return };
    if *g != GEN.load(Ordering::SeqCst) { return; }
    face.set(w);
    face.upload(renderer, models);
}

/// Lay the speaking line's retail face bones (Jaw / Mouth* / Blink / Cheeks / Eyebrow*) over the body pose `local`.
/// Retail mode: the line's own clip at the line time (weight 1, 0.1 s fade in); GUESSED mode: a lipsync clip of the
/// same voice looped, weighted by the line's loudness gate.
pub(crate) fn face_pose91(rig: &sr_anim::Rig, local: &mut [(glam::Quat, glam::Vec3)]) {
    if !on() { return; }
    let Some(d) = DATA.get() else { return };
    if d.rig_bones != rig.bones.len() || local.len() != rig.bones.len() { return; }
    let g = SPEAK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = g.as_ref() else { return };
    let Some((c, fb)) = d.bones.get(&s.clip) else { return };
    let dur = c.duration().max(0.05);
    let (t, w) = match s.mode { Mode::Retail => (s.t.min(dur * 0.999), s.fade), Mode::Env => (s.t.rem_euclid(dur), s.gate * s.fade) };
    if w <= 0.001 || !s.started { return; }
    let p = c.sample_local_trs(rig, t);
    for &i in fb {
        let (Some(a), Some(b)) = (local.get(i).copied(), p.get(i).copied()) else { continue };
        let qb = if a.0.dot(b.0) < 0.0 { -b.0 } else { b.0 };
        local[i] = (a.0.slerp(qb, w).normalize(), a.1.lerp(b.1, w));
    }
}

#[cfg(test)]
mod tests {
    /// lip91: retail per-line face clips: which '<x>player_*' anims carry morph tracks, and do they hit the player fac bank.
    #[test]
    fn lip91_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("lip91: no SR2 install"); return };
        let fac: std::collections::HashSet<u32> = inst.read("cmbod_human_pc_fac.morph_pc").and_then(|d| sr_formats::sr2_morph::parse_sr2_morph(&d).ok()).map(|m| m.hashes().into_iter().collect()).unwrap_or_default();
        println!("lip91 fac bank {} targets", fac.len());
        let dir = sr_formats::sr2_vpp::find_sr2_install().unwrap();
        let v = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).unwrap();
        let mut n = 0;
        let mut with = Vec::new();
        for e in &v.entries {
            let l = e.name.to_ascii_lowercase();
            if !l.contains("player_") && !l.contains("lipsync") { continue; }
            n += 1;
            let Ok(b) = v.read(e) else { continue };
            let Ok(a) = sr_anim::sr2_anim::Sr2Anim::parse(&b) else { println!("lip91 {l}: parse fail"); continue };
            let act: Vec<_> = a.morphs.iter().filter(|m| m.weights.iter().any(|&w| w > 0)).collect();
            let hit = act.iter().filter(|m| fac.contains(&m.name_hash)).count();
            with.push(format!("{l} ticks {} morphs {} active {} fac-hit {} bones {}", a.ticks, a.morphs.len(), act.len(), hit, a.tracks.len()));
        }
        println!("lip91 {n} player/lipsync anims in anims.vpp_pc");
        for w in &with { println!("lip91 clip {w}"); }
        // creator taunt / compliment action clips: morph tracks?
        for c in ["gml1_taunt_flipoff", "cust_cs_stnd", "gml1_bs_sd"] {
            if let Some(e) = v.find(&format!("{c}.anim_pc")) && let Ok(b) = v.read(e) && let Ok(a) = sr_anim::sr2_anim::Sr2Anim::parse(&b) { println!("lip91 action {c}: morphs {}", a.morphs.len()); }
        }
        // other vpps
        for vp in &inst.vpps { for e in &vp.entries { let l = e.name.to_ascii_lowercase(); if l.contains("player_congrat_self_15") || l.contains("lipsync") { println!("lip91 vpp {:?} has {}", vp.path.as_ref().and_then(|p| p.file_name()), e.name); } } }
    }
}
