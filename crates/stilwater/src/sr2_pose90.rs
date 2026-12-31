// SPDX-License-Identifier: Apache-2.0
//! pose90 (session 90): the SR2 character creator preview body (retail pcr01 creator).
//!
//! (1) STANCE: the creator used the free-roam player update, whose sr2_combat overlay blends the
//!     'gml1_mc_rd' melee READY loop while a fighter stance is > 0. The combat world only steps in
//!     sr2_combat::player_input57, which the creator never calls, so a stance / attack alive when the
//!     creator opened stayed frozen = the wide-legged fists-up pose. The creator body is now posed here
//!     (no locomotion / combat / gun layers): a relaxed retail stand loop.
//! (2) PREVIEWS (retail pcr01.lua natives): pcr_preview_anim(grp) turns the preview of a movement group on,
//!     pcr_preview_anim() / pcr_stop_anim() off, pcr_set_anim(grp, id) picks the entry (menu nav).
//!     walk_style  -> customizable_walk.xtbl Animation_State -> GML1/GFL1.xtbl state clip, walked in place;
//!     taunt_style / compliment_style -> customizable_action.xtbl <Action> -> GML1.xtbl action clip (one-shot)
//!       + the <Situation> voice line '<WM..HF>PLAYER_TAUNT_*' / 'PLAYER_COMP_*' (SR2_VOC_SP);
//!     pcr_set_voice(voice[, play]) -> a voice sample of that player voice.
//!
//! VERIFIED retail data: pcr01.lua movement / voice handlers, customizable_walk + customizable_action rows,
//! GML1/GFL1 skeleton-set clip names, WMPLAYER_TAUNT_* / WMPLAYER_COMP_* / WMPLAYER_CONGRAT_SELF line names in
//! audio_boot.idx_map. GUESSED: the creator stand clip (default 'gml1_bs_sd', the retail 'stand' state;
//! STILWATER_POSE90_IDLE=<clip> to try e.g. cust_cs_stnd = retail 'Cust Stand'), walks in place (no root
//! travel), the one-shot replay gap, situation -> line spelling for 5 rows, the voice sample line
//! (PLAYER_CONGRAT_SELF), melee / facial previews = stand.
//! Switch: STILWATER_POSE90=0 = old (free-roam player update in the creator, no previews).

use glam::{Quat, Vec3};
use sr_anim::sr2_pose::Sr2Clip;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_POSE90").map_or(true, |v| v.trim() != "0"))
}

/// player voice prefixes in pcr01 voice order MALE_WHITE, MALE_BLACK, MALE_LATINO, FEMALE_WHITE, FEMALE_BLACK, FEMALE_LATINO
const VOICE_PREFIX: [&str; 6] = ["WM", "BM", "HM", "WF", "BF", "HF"];
const VOICE_NAMES: [&str; 6] = ["MALE_WHITE", "MALE_BLACK", "MALE_LATINO", "FEMALE_WHITE", "FEMALE_BLACK", "FEMALE_LATINO"];
/// cross-fade between preview clips (s, GUESSED)
const FADE: f32 = 0.25;
/// idle gap before a taunt / compliment preview plays again (s, GUESSED)
const REPLAY_GAP: f32 = 1.5;

#[derive(Default)]
struct Tables {
    /// skeleton set GML1 / GFL1: state or action id (lower case) -> clip name (lower case, no extension)
    gml: HashMap<String, String>,
    gfl: HashMap<String, String>,
    /// customizable_walk Name (lower) -> Animation_State
    walk: HashMap<String, String>,
    /// customizable_action Name (lower) -> (Action, Situation)
    action: HashMap<String, (String, String)>,
}

fn idle_clip() -> String {
    std::env::var("STILWATER_POSE90_IDLE").ok().map(|v| v.trim().to_ascii_lowercase()).filter(|v| !v.is_empty()).unwrap_or_else(|| "gml1_bs_sd".into())
}

fn skel_map(text: &str) -> HashMap<String, String> {
    // '<ID>x</ID><Animation><Filename>clip.animx</Filename>' (States and Actions; first group = Default wins)
    let mut m = HashMap::new();
    for part in text.split("<ID>").skip(1) {
        let Some((id, rest)) = part.split_once("</ID>") else { continue };
        let Some(f) = rest.split("<Filename>").nth(1).and_then(|r| r.split("</Filename>").next()) else { continue };
        if rest.find("<ID>").is_some_and(|k| k < rest.find("<Filename>").unwrap_or(usize::MAX)) { continue; }
        let clip = f.trim().trim_end_matches(".animx").to_ascii_lowercase();
        m.entry(id.trim().to_ascii_lowercase()).or_insert(clip);
    }
    m
}

fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let mut t = Tables::default();
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return t };
        if let Some(b) = inst.read("GML1.xtbl") { t.gml = skel_map(&String::from_utf8_lossy(&b)); }
        if let Some(b) = inst.read("GFL1.xtbl") { t.gfl = skel_map(&String::from_utf8_lossy(&b)); }
        if let Ok(x) = inst.xtbl("customizable_walk") {
            for r in x.records() { if let Some(n) = r.str("Name") { t.walk.insert(n.to_ascii_lowercase(), r.str("Animation_State").unwrap_or(n).to_string()); } }
        }
        if let Ok(x) = inst.xtbl("customizable_action") {
            for r in x.records() { if let (Some(n), Some(a)) = (r.str("Name"), r.str("Action")) { t.action.insert(n.to_ascii_lowercase(), (a.to_string(), r.str("Situation").unwrap_or_default().to_string())); } }
        }
        log::info!("pose90: tables GML1 {} GFL1 {} ids, {} walks, {} actions", t.gml.len(), t.gfl.len(), t.walk.len(), t.action.len());
        t
    })
}

/// clip for a skeleton-set state / action id (female: GFL1 first, then GML1; male the other way)
fn clip_for(id: &str, female: bool) -> Option<String> {
    let t = tables();
    let k = id.to_ascii_lowercase();
    let (a, b) = if female { (&t.gfl, &t.gml) } else { (&t.gml, &t.gfl) };
    a.get(&k).or_else(|| b.get(&k)).cloned()
}

struct Bank { rig_bones: usize, clips: HashMap<String, Sr2Clip> }
static BANK: OnceLock<Bank> = OnceLock::new();
static LOADING: AtomicBool = AtomicBool::new(false);

/// Load every creator clip once (background thread): stand + all walk styles + all taunts / compliments.
fn start_load() {
    if LOADING.swap(true, Ordering::Relaxed) { return; }
    let _ = std::thread::Builder::new().name("pose90".into()).spawn(|| {
        let t0 = std::time::Instant::now();
        let t = tables();
        let mut names: Vec<String> = vec![idle_clip(), "gml1_bs_sd".into()];
        for st in t.walk.values() { for f in [false, true] { if let Some(c) = clip_for(st, f) { names.push(c); } } }
        for (a, _) in t.action.values() { for f in [false, true] { if let Some(c) = clip_for(a, f) { names.push(c); } } }
        names.sort();
        names.dedup();
        let mut clips = HashMap::new();
        let mut bones = 0;
        if let Some(rig) = crate::sr2_peds::load_rig2()
            && let Some(dir) = sr_formats::sr2_vpp::find_sr2_install()
            && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc"))
        {
            bones = rig.bones.len();
            for n in &names {
                match v.find(&format!("{n}.anim_pc")).and_then(|e| v.read(e).ok()).and_then(|d| Sr2Clip::parse(n, &d, &rig).ok()) {
                    Some(c) if c.anim.ticks > 0 => { clips.insert(n.clone(), c); }
                    _ => log::warn!("pose90: clip {n} missing"),
                }
            }
        }
        log::info!("pose90: {} / {} creator clips loaded in {:.0} ms", clips.len(), names.len(), t0.elapsed().as_secs_f32() * 1000.0);
        let _ = BANK.set(Bank { rig_bones: bones, clips });
    });
}

#[derive(Default)]
struct St {
    /// movement group being previewed (pcr_preview_anim(grp)), None = stand
    grp: Option<String>,
    /// last pcr_set_anim per group
    anims: HashMap<String, String>,
    /// clip playing, its time, (previous clip, its time) fading out, fade 0..1
    cur: Option<String>,
    t: f32,
    prev: Option<(String, f32)>,
    fade: f32,
    /// creator clock (s); one-shot preview finished at this clock time (replay after REPLAY_GAP)
    clock: f32,
    done_at: Option<f32>,
    /// entry whose voice line was spoken (once per entry)
    spoke: Option<String>,
    /// restart the preview clip (new entry picked)
    restart: bool,
    voice_idx: usize,
    voice_h: i64,
    log_t: f32,
}
static ST: Mutex<Option<St>> = Mutex::new(None);
fn with<R>(f: impl FnOnce(&mut St) -> R) -> R { let mut g = ST.lock().unwrap_or_else(|e| e.into_inner()); f(g.get_or_insert_with(St::default)) }

/// Creator opened: fresh preview state, clips start loading.
pub(crate) fn open90(voice_idx: i64) {
    if !on() { return; }
    stop_voice();
    with(|s| { *s = St { voice_idx: voice_idx.clamp(0, 5) as usize, ..St::default() }; });
    start_load();
    crate::sr2_lip91::start_load(); // lip91
}

fn stop_voice() { let h = with(|s| std::mem::take(&mut s.voice_h)); if h > 0 { crate::sr2_sfx61::stop61(h); } }

fn say(tag: &str) -> bool {
    stop_voice();
    match crate::sr2_sfx61::voice61(tag, None, true) {
        Some((h, d, line)) => { log::info!("pose90: voice {line} ({d:.1} s)"); with(|s| s.voice_h = h); crate::sr2_lip91::speak91(&line, h); true } // lip91: mouth follows the line
        None => { log::info!("pose90: voice {tag}: no line"); false }
    }
}

/// pcr_set_voice(voice, play): `name` = MALE_WHITE.. or "play_current"; play a sample unless play == false.
pub(crate) fn voice90(name: &str, play: bool) {
    if !on() { return; }
    let idx = VOICE_NAMES.iter().position(|v| v.eq_ignore_ascii_case(name));
    let i = with(|s| { if let Some(i) = idx { s.voice_idx = i; } s.voice_idx });
    if !play || (idx.is_none() && !name.eq_ignore_ascii_case("play_current")) { return; }
    // lip91: retail creator sample = one of the 4 creation_lipsync_animations lines of this voice (VERIFIED table); old GUESS as fallback
    if let Some(l) = crate::sr2_lip91::sample91(i) && say(&l) { return; }
    say(&format!("{}PLAYER_CONGRAT_SELF", VOICE_PREFIX[i])); // GUESSED sample line
}

/// pcr_preview_anim(grp) (None = preview off) / pcr_stop_anim.
pub(crate) fn preview90(grp: Option<&str>) {
    if !on() { return; }
    log::info!("pose90: preview {grp:?}");
    with(|s| { s.grp = grp.filter(|g| !g.is_empty()).map(str::to_string); s.restart = true; s.done_at = None; });
    if grp.is_none() { stop_voice(); }
}

/// pcr_set_anim(grp, id).
pub(crate) fn set_anim90(grp: &str, id: &str) {
    if !on() { return; }
    with(|s| { if s.anims.get(grp).map(String::as_str) != Some(id) { s.anims.insert(grp.to_string(), id.to_string()); if s.grp.as_deref() == Some(grp) { s.restart = true; s.done_at = None; } } });
}

/// retail situation 'player taunt - flip off' -> line 'TAUNT_FLIPOFF' (5 spellings GUESSED from the idx names)
fn situation_line(sit: &str) -> Option<String> {
    let (kind, what) = if let Some(w) = sit.strip_prefix("player taunt - ") { ("TAUNT", w) } else if let Some(w) = sit.strip_prefix("player compliment - ") { ("COMP", w) } else { return None };
    let w: String = what.to_ascii_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    Some(match w.as_str() {
        "NUMBERONE" => "COMP_NUMBERS".into(),
        "RIDETHEDONKEY" => "TAUNT_RIDEDONKEY".into(),
        "SMOOTHCRIMINAL" => "TAUNT_SMOOTH".into(),
        "SPITANDFLICK" => "TAUNT_SPITFLICK".into(),
        "TEABAG" => "COMP_TEABAG".into(),
        _ => format!("{kind}_{w}"),
    })
}

/// The creator body pose this frame (None = clips not loaded yet -> caller uses the old update).
pub(crate) fn pose90(rig: &sr_anim::Rig, female: bool, dt: f32) -> Option<Vec<(Quat, Vec3)>> {
    if !on() { return None; }
    start_load();
    let bank = BANK.get()?;
    if bank.rig_bones != rig.bones.len() || bank.clips.is_empty() { return None; }
    let dt = dt.clamp(0.0, 1.0 / 15.0);
    let idle = if bank.clips.contains_key(&idle_clip()) { idle_clip() } else { "gml1_bs_sd".to_string() };
    let mut speak: Option<String> = None;
    let out = with(|s| {
        s.clock += dt;
        let t = tables();
        let entry = s.grp.as_ref().and_then(|g| s.anims.get(g).map(|id| (g.clone(), id.clone())));
        let (want, one_shot, line) = match entry.as_ref().map(|(g, id)| (g.as_str(), id)) {
            Some(("walk_style", id)) => (t.walk.get(&id.to_ascii_lowercase()).and_then(|st| clip_for(st, female)), false, None),
            Some(("taunt_style" | "compliment_style", id)) => match t.action.get(&id.to_ascii_lowercase()) {
                Some((a, sit)) => (clip_for(a, female), true, situation_line(sit)),
                None => (None, false, None),
            },
            _ => (None, false, None),
        };
        let mut want = want.filter(|c| bank.clips.contains_key(c));
        if one_shot && want.is_some() && let Some(da) = s.done_at {
            // one-shot finished: stand for REPLAY_GAP, then play it again
            if s.clock - da < REPLAY_GAP { want = None; } else { s.done_at = None; s.restart = true; }
        }
        let want = want.unwrap_or_else(|| idle.clone());
        if s.cur.as_deref() != Some(want.as_str()) || (s.restart && want != idle) {
            if let Some(c) = s.cur.take() { s.prev = Some((c, s.t)); s.fade = 0.0; }
            s.cur = Some(want.clone());
            s.t = 0.0;
            let key = entry.as_ref().map(|e| e.1.clone());
            if one_shot && want != idle && s.spoke != key && let Some(l) = &line { speak = Some(l.clone()); s.spoke = key; }
            log::info!("pose90: creator clip {want} (group {:?} entry {:?})", s.grp, entry.as_ref().map(|e| &e.1));
        }
        s.restart = false;
        s.t += dt;
        s.fade = (s.fade + dt / FADE).min(1.0);
        let mut cur = s.cur.clone().unwrap_or_else(|| idle.clone());
        let is_shot = one_shot && cur != idle;
        if is_shot && let Some(c) = bank.clips.get(&cur) && s.t >= c.duration() {
            s.done_at = Some(s.clock);
            s.prev = Some((cur.clone(), c.duration() * 0.999));
            s.fade = 0.0;
            s.cur = Some(idle.clone());
            s.t = 0.0;
            cur = idle.clone();
        }
        let c = bank.clips.get(&cur)?;
        let d = c.duration().max(0.05);
        let tt = s.t.rem_euclid(d);
        let mut pose = c.sample_local_trs(rig, tt);
        if s.fade < 1.0 && let Some((p, pt)) = s.prev.as_ref() && let Some(pc) = bank.clips.get(p) {
            let old = pc.sample_local_trs(rig, pt.min(pc.duration() * 0.999));
            pose = sr_anim::sr2_pose::blend_local(&old, &pose, s.fade);
        }
        if s.fade >= 1.0 { s.prev = None; }
        s.log_t += dt;
        if s.log_t >= 2.0 { s.log_t = 0.0; log::info!("pose90: creator pose {cur} t {tt:.2}/{d:.2} group {:?}", s.grp); }
        Some(pose)
    });
    if let Some(l) = speak { let p = with(|s| VOICE_PREFIX[s.voice_idx.min(5)]); let _ = say(&format!("{p}PLAYER_{l}")); }
    out
}
