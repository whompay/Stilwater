// SPDX-License-Identifier: Apache-2.0
//! pers159 (session 159, SR1_ISSUES #293): SR2 player-creator PERSONALITY options in the SR1 creator.
//! USER s158: "SR2 personality options in the SR1 creator, start with walking styles".
//!
//! WALK STYLE
//! * Retail SR2 list = customizable_walk.xtbl (23 rows, VERIFIED s60 dump): Name / display_name / Animation_State;
//!   SR2 GML1.xtbl maps each state to one clip (VERIFIED s65 dump): custom walk male 1..6 -> gml1_bs_walk, _b, _d, _e,
//!   _f, _g; extra 1..10 -> gml1_bs_ewalk_a..j; female 1..7 -> gfl1_bs_walk_a..g.
//! * SR1 retail ships every one of those clips under the SAME file name for the SR1 rig (SR1 GML1.xtbl 'walk' +
//!   'walk variant 1..17', GFL1.xtbl 'walk' + 'walk variant 1..6', VERIFIED research/interiors/xtbl) -> the style
//!   plays the retail SR1-rig clip directly (no SR2 -> SR1 retarget). The fem157 female body follows through its
//!   per-frame retarget of the SR1 pose.
//! * Retail SR2 only swaps the WALK state (customizable_walk has one Animation_State per row, VERIFIED); run / sprint /
//!   stop / turn clips stay the SR1 ones. Same here: the controller's 'gml1_bs_walk' pick becomes the style clip
//!   (MoveClips plays it at the ground speed like the stock walk).
//! * Lists per gender like retail pcr01 (male: rows without 'female', female: rows without ' male '; split by row
//!   name GUESSED as in sr2pcrui60). Entry 0 'Default' = the old SR1 walk (old saves, =0 switch).
//! * Saved in the look: slider.sr2 walk style = row / 32 (0 = default). 'sr2 ' prefix = kept by apply_preset (fem157::keep).
//! * Creator: tab PERSONALITY (new game + plastic surgeon), row Walk Style; while the tab is open the preview body
//!   walks the chosen style in place.
//! Labels: retail SR2 English strings (display_name tag -> *_US.le_strings, crc sr2_name_crc), loaded on a thread;
//!   fallback 'Walk N' (GUESSED) until they are in.
//! Switch: STILWATER_PERS159=0 = old (no PERSONALITY tab, stock walk for every look).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PERS159").map_or(true, |v| v.trim() != "0"))
}

/// look slider (0..1): walk row / 32
pub(crate) const WALK: &str = "sr2 walk style";
const STEP: f32 = 1.0 / 32.0;
/// the SR1 player's stock walk clip (stilwater-move clip::WALK on the gml1 set)
const STOCK_WALK: &str = "gml1_bs_walk";

/// Retail SR2 customizable_walk rows in table order: (Name, display_name, SR1/SR2 clip).
pub(crate) const WALKS: [(&str, &str, &str); 23] = [
    ("custom walk female 2", "CUSTOM_WALK_FEMALE", "gfl1_bs_walk_b"),
    ("custom walk female 1", "CUSTOM_WALK_FEMALE_02", "gfl1_bs_walk_a"),
    ("custom walk female 3", "CUSTOM_WALK_FEMALE_3", "gfl1_bs_walk_c"),
    ("custom walk female 4", "CUSTOM_WALK_FEMALE_4", "gfl1_bs_walk_d"),
    ("custom walk female 5", "CUSTOM_WALK_FEMALE_5", "gfl1_bs_walk_e"),
    ("custom walk female 6", "CUSTOM_WALK_FEMALE_6", "gfl1_bs_walk_f"),
    ("custom walk female 7", "CUSTOM_WALK_FEMALE_7", "gfl1_bs_walk_g"),
    ("custom walk male 1", "CUSTOM_WALK_MALE", "gml1_bs_walk"),
    ("custom walk male 2", "CUSTOM_WALK_6", "gml1_bs_walk_b"),
    ("custom walk male 5", "CUSTOM_WALK_4", "gml1_bs_walk_f"),
    ("custom walk male 6", "CUSTOM_WALK_5", "gml1_bs_walk_g"),
    ("custom walk extra 7", "CUSTOM_WALK_2", "gml1_bs_ewalk_g"),
    ("custom walk extra 8", "CUSTOM_WALK_12", "gml1_bs_ewalk_h"),
    ("custom walk extra 10", "CUSTOM_WALK_1", "gml1_bs_ewalk_j"),
    ("custom walk extra 1", "CUSTOM_WALK_3", "gml1_bs_ewalk_a"),
    ("custom walk extra 2", "CUSTOM_WALK_7", "gml1_bs_ewalk_b"),
    ("custom walk extra 3", "CUSTOM_WALK_8", "gml1_bs_ewalk_c"),
    ("custom walk extra 4", "CUSTOM_WALK_9", "gml1_bs_ewalk_d"),
    ("custom walk extra 5", "CUSTOM_WALK_10", "gml1_bs_ewalk_e"),
    ("custom walk extra 6", "CUSTOM_WALK_11", "gml1_bs_ewalk_f"),
    ("custom walk extra 9", "CUSTOM_WALK_13", "gml1_bs_ewalk_i"),
    ("custom walk male 4", "CUSTOM_WALK_14", "gml1_bs_walk_e"),
    ("custom walk male 3", "CUSTOM_WALK_15", "gml1_bs_walk_d"),
];

/// Every style clip (MoveClips loads them with the SR1 move clips).
pub(crate) fn clips() -> Vec<&'static str> {
    WALKS.iter().map(|w| w.2).collect()
}

/// Walk row of a look: 0 = default SR1 walk, n = WALKS[n - 1].
pub(crate) fn walk_of(look: &crate::creator::PlayerLook) -> usize {
    if !on() { return 0; }
    let v = look.get(WALK).unwrap_or(0.0);
    let i = (v / STEP).round() as usize;
    if i > WALKS.len() { 0 } else { i }
}

pub(crate) fn set_walk(look: &mut crate::creator::PlayerLook, i: usize) {
    look.set(WALK, i.min(WALKS.len()) as f32 * STEP);
}

/// Rows offered for a body (retail pcr01 split by row name, GUESSED as sr2pcrui60): 0 first.
pub(crate) fn options(female: bool) -> Vec<usize> {
    let mut v = vec![0];
    v.extend(WALKS.iter().enumerate().filter(|(_, w)| if female { !w.0.contains(" male ") } else { !w.0.contains("female") }).map(|(i, _)| i + 1));
    v
}

/// Creator Left / Right on the Walk Style row.
pub(crate) fn cycle(look: &mut crate::creator::PlayerLook, female: bool, d: i32) {
    let opts = options(female);
    let cur = walk_of(look);
    let i = opts.iter().position(|&o| o == cur).map_or(0, |p| (p as i32 + d).rem_euclid(opts.len() as i32) as usize);
    set_walk(look, opts[i]);
}

static STRINGS: OnceLock<HashMap<u32, String>> = OnceLock::new();
static STR_LOADING: AtomicBool = AtomicBool::new(false);

fn load_strings() {
    if STR_LOADING.swap(true, Ordering::Relaxed) { return; }
    let _ = std::thread::Builder::new().name("pers159-str".into()).spawn(|| {
        let t0 = std::time::Instant::now();
        let mut m = HashMap::new();
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
            let want: Vec<u32> = WALKS.iter().map(|w| w.1).chain(TAUNTS.iter().chain(COMPLIMENTS.iter()).map(|a| a.1)).map(sr_formats::sr2_charmesh::sr2_name_crc).collect();
            'files: for v in &inst.vpps {
                for e in &v.entries {
                    let l = e.name.to_ascii_lowercase();
                    if !l.ends_with("_us.le_strings") || l.contains("voice") { continue; }
                    let Ok(d) = v.read(e) else { continue };
                    let mut s = HashMap::new();
                    crate::sr2_cutscene::load_le_strings(&d, &mut s);
                    let hit = want.iter().filter(|h| s.contains_key(h)).count();
                    if hit > 0 {
                        log::info!("pers159: labels from {} ({hit}/{} found)", e.name, want.len());
                        m.extend(s.into_iter().filter(|(k, _)| want.contains(k)));
                        if m.len() >= want.len() { break 'files; }
                    }
                }
            }
        }
        log::info!("pers159: {} labels in {:.0} ms: {:?}", m.len(), t0.elapsed().as_secs_f32() * 1000.0,
            WALKS.iter().map(|w| (w.0, w.1)).chain(TAUNTS.iter().chain(COMPLIMENTS.iter()).map(|a| (a.0, a.1)))
                .map(|(n, k)| (n, m.get(&sr_formats::sr2_charmesh::sr2_name_crc(k)).cloned().unwrap_or_default())).collect::<Vec<_>>());
        let _ = STRINGS.set(m);
    });
}

/// Label of a walk row (retail SR2 string; 'Walk N' GUESSED fallback).
pub(crate) fn label(i: usize) -> String {
    if i == 0 { return "Default".into(); }
    load_strings();
    let Some(w) = WALKS.get(i - 1) else { return "Default".into() };
    let num = i; // stable fallback
    STRINGS.get().and_then(|m| m.get(&sr_formats::sr2_charmesh::sr2_name_crc(w.1)).cloned()).filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("Walk {num}"))
}

/// Row label + position text for the creator ("Swagger  3/17").
pub(crate) fn row_value(look: &crate::creator::PlayerLook, female: bool) -> String {
    let cur = walk_of(look);
    let opts = options(female);
    match opts.iter().position(|&o| o == cur) {
        Some(p) => format!("{}  {}/{}", label(cur), p + 1, opts.len()),
        None => label(cur),
    }
}

// ------------------------------------------------------------------ game side

/// Walk row of the look the player body was last built from (Entities::load_player_look).
static CURRENT: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn set_look(look: &crate::creator::PlayerLook) {
    set_look_actions(look);
    let w = walk_of(look);
    if CURRENT.swap(w, Ordering::Relaxed) != w {
        log::info!("pers159: player walk style {w} ({})", if w == 0 { STOCK_WALK } else { WALKS[w - 1].2 });
    }
}

/// QA: STILWATER_PERS159_QA=<row> forces a walk row over the look.
fn qa_row() -> Option<usize> {
    static Q: OnceLock<Option<usize>> = OnceLock::new();
    *Q.get_or_init(|| std::env::var("STILWATER_PERS159_QA").ok().and_then(|v| v.trim().parse().ok()).filter(|&i: &usize| i <= WALKS.len()))
}

fn current_clip() -> Option<&'static str> {
    if !on() { return None; }
    let w = qa_row().unwrap_or_else(|| CURRENT.load(Ordering::Relaxed));
    (w > 0).then(|| WALKS[w - 1].2)
}

/// The controller's animation with the stock walk swapped for the style clip (None = unchanged).
pub(crate) fn swap(anim: &stilwater_move::Animation) -> Option<stilwater_move::Animation> {
    let clip = current_clip()?;
    if !anim.name.eq_ignore_ascii_case(STOCK_WALK) || clip == STOCK_WALK { return None; }
    let mut a = anim.clone();
    a.name = clip.to_string();
    Some(a)
}

/// Creator preview: the clip to walk in place while the PERSONALITY tab is open (refreshed every creator frame).
static PREVIEW: Mutex<Option<(String, std::time::Instant)>> = Mutex::new(None);

/// `row`: None = PERSONALITY tab not open, 0 = Walk Style, 1 = Taunt, 2 = Compliment (the selected row).
pub(crate) fn creator_frame(row: Option<u8>, look: &crate::creator::PlayerLook) {
    let mut g = PREVIEW.lock().unwrap_or_else(|e| e.into_inner());
    let mut a = PREVIEW_ACT.lock().unwrap_or_else(|e| e.into_inner());
    let Some(row) = row.filter(|_| on()) else { *g = None; *a = None; return; };
    // QA: STILWATER_PERS159_ROW=0|1|2 previews that PERSONALITY row (screenshots cannot move the selection)
    let row = std::env::var("STILWATER_PERS159_ROW").ok().and_then(|v| v.trim().parse::<u8>().ok()).filter(|r| *r <= 2).unwrap_or(row);
    load_strings(); // labels ready before the row is drawn
    if row == 0 {
        *a = None;
        let w = qa_row().unwrap_or_else(|| walk_of(look));
        let clip = if w == 0 { STOCK_WALK } else { WALKS[w - 1].2 };
        *g = Some((clip.to_string(), std::time::Instant::now()));
    } else {
        *g = None;
        let comp = row == 2;
        let sel = Some((comp, action_of(look, comp)));
        if *a != sel { *PREVIEW_T.lock().unwrap_or_else(|e| e.into_inner()) = 0.0; }
        *a = sel;
        let _ = bank();
    }
}

pub(crate) fn preview_clip() -> Option<String> {
    let g = PREVIEW.lock().unwrap_or_else(|e| e.into_inner());
    g.as_ref().filter(|(_, t)| t.elapsed().as_secs_f32() < 2.0).map(|(c, _)| c.clone())
}

// ------------------------------------------------------------------ taunt / compliment (pers159 step 3)
// Retail SR2 customizable_action.xtbl 'Default:Insults' (20) + 'Default:Compliments' (11) rows (VERIFIED s60 dump);
// Action -> SR2 GML1.xtbl action clip (VERIFIED s65 dump; SR2 GFL1 has none, the female uses the GML1 clip as
// pose90 clip_for). These clips exist only in SR2 (not in SR1 GML1) -> SR2 clip on the SR2 rig, retargeted onto
// the SR1 rig (to_sr1: both rigs translation-only binds, global rotations copy over by bone name, positions from
// the SR1 bind offsets; the inverse of sr2_peds::retarget). Voice: the row's <Situation> line <WM..HF>PLAYER_* via
// sr2_sfx61 (pose90 spelling; voice by SR1 race + body, GUESSED Asian -> WM/WF).
// Keys (GUESSED, SR1 PC has no taunt key; SR1 retail MP taunts sat on the d-pad): B = taunt, N = compliment, on foot.
// Saved: slider.sr2 taunt / slider.sr2 compliment = row / 32 within its list (0 = first retail row).

pub(crate) const TAUNT: &str = "sr2 taunt";
pub(crate) const COMPLIMENT: &str = "sr2 compliment";

/// (Name, LocalizedTag, SR2 GML1 clip, Situation)
pub(crate) const TAUNTS: [(&str, &str, &str, &str); 20] = [
    ("Middle Finger", "CUST_INSULT_A", "gml1_bs_sd_insult_a", "player taunt - flip off"),
    ("Neck Slice", "CUST_INSULT_B", "gml1_bs_sd_insult_b", "player taunt - throat slit"),
    ("Chest Bump", "CUST_INSULT_C", "gml1_bs_sd_insult_c", "player taunt - chest bump"),
    ("You Crazy?", "CUST_INSULT_D", "gml1_bs_sd_insult_d", "player taunt - you crazy"),
    ("Vomit", "CUST_INSULT_E", "gml1_bs_sd_insult_e", "player taunt - vomit"),
    ("The Dumper", "CUST_INSULT_F", "gml1_bs_sd_insult_f", "player taunt - poop"),
    ("Dog Pissing", "CUST_INSULT_G", "gml1_bs_sd_insult_g", "player taunt - pee"),
    ("Spit 'n Flick", "CUST_INSULT_H", "gml1_bs_sd_insult_h", "player taunt - spit and flick"),
    ("Ride that Donkey", "CUST_INSULT_I", "gml1_bs_sd_insult_i", "player taunt - ride the donkey"),
    ("Na-na-na-nana-na", "CUST_INSULT_J", "gml1_bs_sd_insult_j", "player taunt - na na"),
    ("Roar", "CUST_INSULT_K", "gml1_bs_sd_insult_k", "player taunt - roar"),
    ("I Can't Hear You!", "CUST_INSULT_L", "gml1_bs_sd_insult_l", "player taunt - hulkster"),
    ("Flex", "CUST_INSULT_M", "gml1_bs_sd_insult_m", "player taunt - arm flex"),
    ("YEAH!", "CUST_INSULT_N", "gml1_bs_sd_insult_n", "player taunt - oh yeah"),
    ("Hot 'n Juicy", "CUST_INSULT_O", "gml1_bs_sd_insult_o", "player taunt - ass slap"),
    ("Smooth Criminal", "CUST_INSULT_P", "gml1_bs_sd_insult_p", "player taunt - smooth criminal"),
    ("Come Get Some", "CUST_INSULT_Q", "gml1_bs_sd_insult_q", "player taunt - matrix"),
    ("Oh No You Di-in't", "CUST_INSULT_R", "gml1_bs_sd_insult_r", "player taunt - no you didnt"),
    ("The Wanker", "CUST_INSULT_S", "gml1_bs_sd_insult_s", "player taunt - wanker"),
    ("Teabag", "CUST_INSULT_T", "gml1_bs_sd_insult_t", "player taunt - teabag"),
];
pub(crate) const COMPLIMENTS: [(&str, &str, &str, &str); 11] = [
    ("Compliment A", "CUST_COMPLIMENT_A", "gml1_bs_sd_comp_a", "player compliment - thumbs up"),
    ("Compliment B", "CUST_COMPLIMENT_B", "gml1_bs_sd_comp_b", "player compliment - laugh"),
    ("Compliment C", "CUST_COMPLIMENT_C", "gml1_bs_sd_comp_c", "player compliment - salute"),
    ("Compliment D", "CUST_COMPLIMENT_D", "gml1_bs_sd_comp_d", "player compliment - bow"),
    ("Compliment E", "CUST_COMPLIMENT_E", "gml1_bs_sd_comp_e", "player compliment - arsenio"),
    ("Compliment F", "CUST_COMPLIMENT_F", "gml1_bs_sd_comp_f", "player compliment - jig"),
    ("Compliment G", "CUST_COMPLIMENT_G", "gml1_bs_sd_comp_g", "player compliment - fonz collar"),
    ("Compliment H", "CUST_COMPLIMENT_H", "gml1_bs_sd_comp_h", "player compliment - fonz point"),
    ("Compliment I", "CUST_COMPLIMENT_I", "gml1_bs_sd_comp_i", "player compliment - ok"),
    ("Compliment J", "CUST_COMPLIMENT_J", "gml1_bs_sd_comp_j", "player compliment - number one"),
    ("Compliment K", "CUST_COMPLIMENT_K", "gml1_bs_sd_comp_k", "player compliment - blow kiss"),
];

fn list(comp: bool) -> &'static [(&'static str, &'static str, &'static str, &'static str)] { if comp { &COMPLIMENTS } else { &TAUNTS } }

pub(crate) fn action_of(look: &crate::creator::PlayerLook, comp: bool) -> usize {
    let n = list(comp).len();
    let i = (look.get(if comp { COMPLIMENT } else { TAUNT }).unwrap_or(0.0) / STEP).round() as usize;
    if i >= n { 0 } else { i }
}

pub(crate) fn cycle_action(look: &mut crate::creator::PlayerLook, comp: bool, d: i32) {
    let n = list(comp).len() as i32;
    let i = (action_of(look, comp) as i32 + d).rem_euclid(n);
    look.set(if comp { COMPLIMENT } else { TAUNT }, i as f32 * STEP);
}

pub(crate) fn action_label(comp: bool, i: usize) -> String {
    let Some(r) = list(comp).get(i) else { return String::new() };
    load_strings();
    STRINGS.get().and_then(|m| m.get(&sr_formats::sr2_charmesh::sr2_name_crc(r.1)).cloned()).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| r.0.to_string())
}

pub(crate) fn action_value(look: &crate::creator::PlayerLook, comp: bool) -> String {
    let i = action_of(look, comp);
    format!("{}  {}/{}", action_label(comp, i), i + 1, list(comp).len())
}

/// SR2 rig + every action clip (background thread, first use).
struct Bank { rig2: sr_anim::Rig, clips: HashMap<String, sr_anim::sr2_pose::Sr2Clip> }
static BANK: OnceLock<Option<Bank>> = OnceLock::new();
static BANK_LOADING: AtomicBool = AtomicBool::new(false);

fn bank() -> Option<&'static Bank> {
    if let Some(b) = BANK.get() { return b.as_ref(); }
    if !BANK_LOADING.swap(true, Ordering::Relaxed) {
        let _ = std::thread::Builder::new().name("pers159-act".into()).spawn(|| {
            let t0 = std::time::Instant::now();
            let mut out = None;
            if let Some(rig2) = crate::sr2_peds::load_rig2()
                && let Some(dir) = sr_formats::sr2_vpp::find_sr2_install()
                && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc"))
            {
                let mut clips = HashMap::new();
                for r in TAUNTS.iter().chain(COMPLIMENTS.iter()) {
                    match v.find(&format!("{}.anim_pc", r.2)).and_then(|e| v.read(e).ok()).and_then(|d| sr_anim::sr2_pose::Sr2Clip::parse(r.2, &d, &rig2).ok()) {
                        Some(c) if c.anim.ticks > 0 => { clips.insert(r.2.to_string(), c); }
                        _ => log::warn!("pers159: SR2 clip {} missing", r.2),
                    }
                }
                log::info!("pers159: {} / {} SR2 taunt + compliment clips in {:.0} ms", clips.len(), TAUNTS.len() + COMPLIMENTS.len(), t0.elapsed().as_secs_f32() * 1000.0);
                out = Some(Bank { rig2, clips });
            } else {
                log::warn!("pers159: no SR2 rig / anims.vpp_pc: no taunts / compliments");
                if emote188_on() { BANK_LOADING.store(false, Ordering::Relaxed); return; } // emote188: a failed load is tried again at the next press
            }
            let _ = BANK.set(out);
        });
    }
    None
}

/// SR1 bone -> SR2 bone by name hash (cached per SR1 rig size).
static MAP1: Mutex<Option<(usize, Vec<Option<usize>>, f32)>> = Mutex::new(None);

/// SR2 rig-space globals -> SR1 rig-space globals (inverse of sr2_peds::retarget).
fn to_sr1(rig1: &sr_anim::Rig, rig2: &sr_anim::Rig, g2: &[glam::Mat4]) -> Vec<glam::Mat4> {
    use glam::{Mat4, Quat, Vec3};
    let mut mg = MAP1.lock().unwrap_or_else(|e| e.into_inner());
    if mg.as_ref().is_none_or(|m| m.0 != rig1.bones.len()) {
        let map: Vec<Option<usize>> = rig1.bones.iter().map(|b| rig2.bones.iter().position(|x| x.name_hash == b.name_hash)).collect();
        // hip height ratio SR1 / SR2 (first mapped child of the root), GUESSED scale for the root-child positions
        let mut ratio = 1.0;
        for (j, b) in rig1.bones.iter().enumerate() {
            if let (Some(p), Some(i)) = (b.parent, map[j]) && rig1.bones[p].parent.is_none() {
                let (y1, y2) = (-b.inv_bind_translation.y, -rig2.bones[i].inv_bind_translation.y);
                if y1 > 0.2 && y2 > 0.2 { ratio = y1 / y2; break; }
            }
        }
        log::info!("pers159: SR1 rig {} bones, {} matched to SR2, hip ratio {ratio:.3}", rig1.bones.len(), map.iter().filter(|m| m.is_some()).count());
        *mg = Some((rig1.bones.len(), map, ratio));
    }
    let (_, map, ratio) = mg.as_ref().unwrap();
    let d2: Vec<(Quat, Vec3)> = g2.iter().map(|m| { let (_, r, t) = m.to_scale_rotation_translation(); (r, t) }).collect();
    let n = rig1.bones.len();
    let mut rot = vec![Quat::IDENTITY; n];
    let mut pos = vec![Vec3::ZERO; n];
    let mut done = vec![false; n];
    for _ in 0..4 {
        let mut all = true;
        for j in 0..n {
            if done[j] { continue; }
            let b = &rig1.bones[j];
            let m = map[j].and_then(|i| d2.get(i).copied());
            match b.parent {
                None => {
                    let (r, t) = m.unwrap_or((Quat::IDENTITY, -b.inv_bind_translation));
                    rot[j] = r;
                    pos[j] = t * *ratio;
                    done[j] = true;
                }
                Some(p) if p < n && done[p] => {
                    let root_child = rig1.bones[p].parent.is_none();
                    rot[j] = m.map_or(rot[p], |x| x.0);
                    pos[j] = match m { Some((_, t)) if root_child => t * *ratio, _ => pos[p] + rot[p] * b.local_offset };
                    done[j] = true;
                }
                Some(p) if p >= n => { done[j] = true; }
                _ => all = false,
            }
        }
        if all { break; }
    }
    (0..n).map(|j| Mat4::from_rotation_translation(rot[j], pos[j])).collect()
}

/// SR1 pose of an action clip at `t` (None = not loaded).
fn action_pose(rig1: &sr_anim::Rig, clip: &str, t: f32) -> Option<(Vec<glam::Mat4>, f32)> {
    let b = bank()?;
    let c = b.clips.get(clip)?;
    let d = c.duration().max(0.05);
    let g2 = c.sample(&b.rig2, t.clamp(0.0, d * 0.999));
    Some((to_sr1(rig1, &b.rig2, &g2), d))
}

fn voice_prefix(look_race: crate::creator::Race, female: bool) -> &'static str {
    use crate::creator::Race;
    match (look_race, female) {
        (Race::Black, false) => "BM", (Race::Hispanic, false) => "HM", (_, false) => "WM",
        (Race::Black, true) => "BF", (Race::Hispanic, true) => "HF", (_, true) => "WF",
    }
}

/// <Situation> -> PLAYER_* line (same spelling rules as sr2_pose90::situation_line, VERIFIED there by audio_boot names).
fn line_of(sit: &str) -> Option<String> {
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

// VOICE (pers159): retail SR2 pcr01 has 6 player voices (MALE/FEMALE x WHITE/BLACK/LATINO, sr2_pose90 VOICE_NAMES, VERIFIED pcr01.lua);
// the SR1 player has no voice. Here the voice only speaks the taunt / compliment lines. slider.sr2 voice = n / 32: 0 = Auto (by SR1
// race + body, GUESSED Asian -> White), 1..6 = WM BM HM WF BF HF. Picking one in the creator plays <P>PLAYER_CONGRAT_SELF (pose90's GUESSED sample).
pub(crate) const VOICE: &str = "sr2 voice";
const VOICES: [(&str, &str); 6] = [("WM", "Male White"), ("BM", "Male Black"), ("HM", "Male Latino"), ("WF", "Female White"), ("BF", "Female Black"), ("HF", "Female Latino")];

pub(crate) fn voice_of(look: &crate::creator::PlayerLook) -> usize {
    let i = (look.get(VOICE).unwrap_or(0.0) / STEP).round() as usize;
    if i > VOICES.len() { 0 } else { i }
}

fn voice_prefix_of(look: &crate::creator::PlayerLook) -> &'static str {
    match voice_of(look) { 0 => voice_prefix(look.race(), crate::fem157::is_female(look)), i => VOICES[i - 1].0 }
}

pub(crate) fn voice_value(look: &crate::creator::PlayerLook) -> String {
    match voice_of(look) {
        0 => format!("Auto ({})", VOICES.iter().find(|v| v.0 == voice_prefix_of(look)).map_or("", |v| v.1)),
        i => format!("{}  {i}/{}", VOICES[i - 1].1, VOICES.len()),
    }
}

pub(crate) fn cycle_voice(look: &mut crate::creator::PlayerLook, d: i32) {
    let i = (voice_of(look) as i32 + d).rem_euclid(VOICES.len() as i32 + 1);
    look.set(VOICE, i as f32 * STEP);
    if cfg!(test) { return; } // no audio in unit tests
    let tag = format!("{}PLAYER_CONGRAT_SELF", voice_prefix_of(look));
    match crate::sr2_sfx61::voice61(&tag, None, true) {
        Some((_, d, line)) => log::info!("pers159: voice sample {line} ({d:.1} s)"),
        None => log::info!("pers159: voice sample {tag}: no line"),
    }
}

/// pers165 VOICE165 (USER s165: 'voices gone from the SR1 player creator'): no Voice row, taunt / compliment = animation only
/// (the SR1 player is silent, VERIFIED pers159 research). Old saves keep 'sr2 voice' in the look text, it is just not used. =0 old.
pub(crate) fn voice165_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_VOICE165").map_or(true, |v| v.trim() != "0"))
}

/// pers165 EMOTEKEY165 (USER s165): taunt = Left arrow / d-pad left, compliment = Right arrow / d-pad right on foot; the arrows no
/// longer strafe on foot and B / N no longer emote (left = taunt GUESSED). =0 old (B / N, arrows strafe, d-pad left/right = radio).
pub(crate) fn emotekey165_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_EMOTEKEY165").map_or(true, |v| v.trim() != "0"))
}

/// pers165 QA only: fake pad buttons (input_device DPAD_*) app_pad::pad_frame ORs in once (the real pad path).
pub(crate) static QA_PAD165: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// pers165 QA only: STILWATER_EMOTEKEY165_QA="1.3:L,5.3:R,9.3:PL,13.3:PR,17.3:HL" on the qa19 live clock (STILWATER_QA_LIVE):
/// L / R = Left / Right arrow press through the window key path, PL / PR = pad d-pad left / right, HL = hold Left arrow 1.5 s
/// (app.rs gets "HL+" / "HL-"). Returns the events due this frame.
pub(crate) fn qa165_due() -> Vec<String> {
    static Q: Mutex<Option<Vec<(f32, String)>>> = Mutex::new(None);
    let mut g = Q.lock().unwrap_or_else(|e| e.into_inner());
    let q = g.get_or_insert_with(|| {
        let mut v: Vec<(f32, String)> = Vec::new();
        for e in std::env::var("STILWATER_EMOTEKEY165_QA").unwrap_or_default().split(',') {
            let Some((t, k)) = e.split_once(':') else { continue };
            let (Ok(t), k) = (t.trim().parse::<f32>(), k.trim().to_ascii_uppercase()) else { continue };
            if k == "HL" { v.push((t, "HL+".into())); v.push((t + 1.5, "HL-".into())); } else { v.push((t, k)); }
        }
        v
    });
    if q.is_empty() { return Vec::new(); }
    let now = crate::qa_live::QA_T145.load(Ordering::Relaxed) as f32 / 1000.0;
    if now <= 0.0 { return Vec::new(); }
    let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(q).into_iter().partition(|(t, _)| *t <= now);
    *q = rest;
    due.into_iter().map(|(_, k)| k).collect()
}

/// look selections + voice of the player body (set_look)
static CUR_ACT: Mutex<(usize, usize, &'static str)> = Mutex::new((0, 0, "WM"));

pub(crate) fn set_look_actions(look: &crate::creator::PlayerLook) {
    // the SR2 voice store loads on its first use: start it now so the first taunt line is not lost (GUESSED warm-up)
    static WARM: AtomicBool = AtomicBool::new(false);
    if on() && !voice165_on() && !cfg!(test) && !WARM.swap(true, Ordering::Relaxed) { let _ = crate::sr2_sfx61::get_id61("PERS159_WARMUP"); } // pers165: no voice = no SR2 voice store
    let fem = crate::fem157::is_female(look);
    let _ = fem;
    *CUR_ACT.lock().unwrap_or_else(|e| e.into_inner()) = (action_of(look, false), action_of(look, true), voice_prefix_of(look));
}

struct Play { clip: &'static str, t: f32, w: f32, out: bool, wait: f32, mv188: f32 }
static PLAY: Mutex<Option<Play>> = Mutex::new(None);
/// blend in / out (s, GUESSED)
const ACT_FADE: f32 = 0.2;

/// Key: play the look's taunt (false) / compliment (true).
pub(crate) fn trigger(comp: bool) {
    if !on() { return; }
    let (ti, ci, vp) = *CUR_ACT.lock().unwrap_or_else(|e| e.into_inner());
    let qa: Option<usize> = std::env::var("STILWATER_PERS159_ACT").ok().and_then(|v| v.trim().parse().ok()); // QA row override
    let (ti, ci) = match qa { Some(q) => (q.min(TAUNTS.len() - 1), q.min(COMPLIMENTS.len() - 1)), None => (ti, ci) };
    let r = list(comp)[if comp { ci } else { ti }];
    let _ = bank();
    log::info!("pers159: {} '{}' ({})", if comp { "compliment" } else { "taunt" }, r.0, r.2);
    *PLAY.lock().unwrap_or_else(|e| e.into_inner()) = Some(Play { clip: r.2, t: 0.0, w: 0.0, out: false, wait: 0.0, mv188: 0.0 });
    if let Some(l) = line_of(r.3).filter(|_| !voice165_on()) { // pers165 VOICE165: animation only
        let tag = format!("{vp}PLAYER_{l}");
        match crate::sr2_sfx61::voice61(&tag, None, true) {
            Some((_, d, line)) => log::info!("pers159: voice {line} ({d:.1} s)"),
            None => log::info!("pers159: voice {tag}: no line"),
        }
    }
}

/// emote188 (STILWATER_EMOTE188, default ON, =0 = old): a taunt / compliment always shows. Old: with a gun out (or just fired)
/// the weapon pose was laid over it, so only the legs moved; walking cancelled it at once; the first press was lost when the clips
/// took longer than 3 s to load, and a failed load was never tried again.
pub(crate) fn emote188_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_EMOTE188").map_or(true, |v| v.trim() != "0"))
}
/// emote188: a taunt / compliment is on the body in the game now.
pub(crate) fn emoting188() -> bool {
    emote188_on() && PLAY.lock().map_or(false, |g| g.as_ref().is_some_and(|p| p.w > 0.0))
}
/// emote188: the player aims / shoots / hits: fade it out.
pub(crate) fn stop188() {
    if let Ok(mut g) = PLAY.lock() && let Some(p) = g.as_mut() { p.out = true; }
}
/// emote188: legs of `base`, from the first spine bone up the (model space) pose of `act`, moved onto the base's waist.
fn upper188(rig: &sr_anim::Rig, base: &[glam::Mat4], act: &[glam::Mat4]) -> Vec<glam::Mat4> {
    let mask = crate::combat::upper_mask33(rig);
    let Some(r) = mask.iter().position(|m| *m).filter(|r| *r < base.len() && *r < act.len()) else { return act.to_vec() };
    let d = glam::Mat4::from_translation((base[r].w_axis - act[r].w_axis).truncate());
    (0..base.len()).map(|i| if mask.get(i) == Some(&true) { d * act[i] } else { base[i] }).collect()
}

/// In-game body pose: the playing taunt / compliment blended over `base`. `cancel` (moving / airborne / in a car)
/// fades it out. None = nothing playing.
pub(crate) fn game_pose(rig1: &sr_anim::Rig, base: &[glam::Mat4], cancel: bool, moving: bool, dt: f32) -> Option<Vec<glam::Mat4>> {
    // QA: STILWATER_PERS159_TRIG=t|c triggers once on the first game frame; STILWATER_PERS159_HOLD=<s> freezes the clip there
    static QA_DONE: AtomicBool = AtomicBool::new(false);
    if on() && !QA_DONE.swap(true, Ordering::Relaxed) && let Ok(v) = std::env::var("STILWATER_PERS159_TRIG") && !v.trim().is_empty() {
        trigger(v.trim().eq_ignore_ascii_case("c"));
    }
    static PRE188: AtomicBool = AtomicBool::new(false);
    if on() && emote188_on() && !PRE188.swap(true, Ordering::Relaxed) { let _ = bank(); } // emote188: clips ready before the first press
    let hold: Option<f32> = std::env::var("STILWATER_PERS159_HOLD").ok().and_then(|v| v.trim().parse().ok());
    let mut g = PLAY.lock().unwrap_or_else(|e| e.into_inner());
    let p = g.as_mut()?;
    if let Some(h) = hold { p.t = h; p.w = 1.0; p.out = false; }
    let Some((pose, d)) = action_pose(rig1, p.clip, p.t) else {
        p.wait += dt;
        if (p.wait > 3.0 && hold.is_none()) || cancel { *g = None; } // clips never came
        return None;
    };
    if hold.is_some() { return Some(pose); }
    p.t += dt;
    if cancel || p.t >= d - ACT_FADE { p.out = true; }
    p.w = if p.out { p.w - dt / ACT_FADE } else { (p.w + dt / ACT_FADE).min(1.0) };
    if p.out && p.w <= 0.0 { *g = None; return None; }
    let w = p.w.clamp(0.0, 1.0);
    if pose.len() != base.len() { return Some(pose); }
    // emote188: on the move the arms and torso act, the legs keep walking (GUESSED)
    p.mv188 = if moving { (p.mv188 + dt / 0.2).min(1.0) } else { (p.mv188 - dt / 0.2).max(0.0) };
    let pose = if p.mv188 > 0.0 { crate::entities::blend_global(&pose, &upper188(rig1, base, &pose), p.mv188) } else { pose };
    Some(crate::entities::blend_global(base, &pose, w * w * (3.0 - 2.0 * w)))
}

/// Creator preview of the selected taunt / compliment: loops with a 1 s stand gap (None in the gap / not loaded).
pub(crate) fn preview_action(rig1: &sr_anim::Rig, dt: f32) -> Option<Vec<glam::Mat4>> {
    let (comp, i) = (*PREVIEW_ACT.lock().unwrap_or_else(|e| e.into_inner()))?;
    let clip = list(comp).get(i)?.2;
    let t = preview_time(dt);
    let b = bank()?;
    let d = b.clips.get(clip)?.duration().max(0.05);
    let hold: Option<f32> = std::env::var("STILWATER_PERS159_HOLD").ok().and_then(|v| v.trim().parse().ok()); // QA still frame
    let tt = hold.unwrap_or_else(|| t.rem_euclid(d + 1.0));
    if tt >= d { return None; }
    static LOGGED: AtomicBool = AtomicBool::new(false);
    if !LOGGED.swap(true, Ordering::Relaxed) { log::info!("pers159: creator preview {clip} t {tt:.2}/{d:.2}"); }
    action_pose(rig1, clip, tt).map(|x| x.0)
}
static PREVIEW_ACT: Mutex<Option<(bool, usize)>> = Mutex::new(None);

/// A taunt / compliment is posing the body now (game) or previewed (creator): body159 female idle must not replace it.
pub(crate) fn acting() -> bool {
    PLAY.lock().map_or(false, |g| g.is_some()) || PREVIEW_ACT.lock().map_or(false, |g| g.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pers159_rows() {
        let mut l = crate::creator::PlayerLook::default();
        assert_eq!(walk_of(&l), 0);
        let m = options(false);
        let f = options(true);
        assert_eq!(m.len(), 1 + 16);
        assert_eq!(f.len(), 1 + 17);
        cycle(&mut l, false, 1);
        assert_eq!(walk_of(&l), m[1]);
        cycle(&mut l, false, -1);
        assert_eq!(walk_of(&l), 0);
        cycle(&mut l, true, -1);
        assert_eq!(walk_of(&l), *f.last().unwrap());
        let t = l.to_text();
        let back = crate::creator::PlayerLook::from_text(&t).unwrap();
        assert_eq!(walk_of(&back), walk_of(&l));
        assert!(clips().iter().all(|c| c.starts_with("gml1_") || c.starts_with("gfl1_")));
        // taunt / compliment / voice rows wrap and survive the save text
        cycle_action(&mut l, false, -1);
        assert_eq!(action_of(&l, false), TAUNTS.len() - 1);
        cycle_action(&mut l, true, 3);
        assert_eq!(action_of(&l, true), 3);
        cycle_voice(&mut l, -1);
        assert_eq!(voice_of(&l), 6);
        let back = crate::creator::PlayerLook::from_text(&l.to_text()).unwrap();
        assert_eq!((action_of(&back, false), action_of(&back, true), voice_of(&back)), (TAUNTS.len() - 1, 3, 6));
        assert_eq!(line_of(TAUNTS[0].3).as_deref(), Some("TAUNT_FLIPOFF"));
    }
}

static PREVIEW_T: Mutex<f32> = Mutex::new(0.0);
/// creator preview clock (s) of the in-place walk.
pub(crate) fn preview_time(dt: f32) -> f32 {
    let mut t = PREVIEW_T.lock().unwrap_or_else(|e| e.into_inner());
    *t = (*t + dt).rem_euclid(1000.0);
    *t
}
