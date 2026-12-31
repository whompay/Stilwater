// SPDX-License-Identifier: Apache-2.0
//! recruit167 (SR1_ISSUES #305, USER s167 vk01 'press Y to recruit the girls: no whistle, wrong faces top right, 1 at a time,
//! no empty slot circles'). STILWATER_RECRUIT167=0 = old (c166_1) behaviour.
//!
//! Retail (VERIFIED in generated/saintsrow_recomp.*.cpp + project/build/saintsrow_loaded_image.bin, s167):
//! - recruit press sub_82483DB8 (called from the player input sub_8216A038): free = max_followers - party count; every
//!   recruitable human near the player goes into a list (<= 10, sorted by distance, sub_8247D138); if the list is longer
//!   than `free`, dismissable followers (not story, human+3617 bit 4) are dismissed to make room (sub_82449030); then every
//!   listed human is recruited nearest first (sub_8247CC48) = ONE press recruits the whole group. No room at all ->
//!   the nearest candidate says persona situation 11 'group - recruit denied attempt' (sub_8221AC00).
//! - sub_8247CC48 (recruit one): the recruited human says persona situation 10 'group - recruit confirmed attempt'
//!   (persona_situations order VERIFIED: pointer table 0x827D5288; vk01 overrides it with <persona>_VK1_RECRUIT).
//! - max followers sub_824836E8: single player: party_allow_max_followers(true) (lua sub_824D81F0 sets player+3592 bit 0x80)
//!   -> 3; else 0 until mission 'tss01' is done, then 1 + city-share thresholds (unlockables 00/25/50_city; rew112 slots()).
//! - HUD sub_822DEA08: after the live followers it draws one EMPTY slot for every remaining max_followers slot.
//! - portrait sub_822DE800: follower_heads.xtbl (misc.vpp) [human persona] -> hud_sheet_11 bitmap; a persona with no row
//!   -> 'recruit_wb_f_asian' (first portrait of the HUD bitmap list 0x827AF2F8). The persona of a ped comes from its
//!   character.xtbl Association (model variant -> persona), so a 'White Ho' (PD_W_F_HO-01 variant 0) = WF_HO1 = recruit_ho_white.
//! - SFX_RECRUIT_WHISTLE: cue id cached by the party module init sub_8247DDF0 (foley.xtbl: Other InMemory, SFX_WHISTLE_3.wav,
//!   vol 0.5, 1-50 m). The exact caller was not traced (index global read indirectly): played on every recruit press while
//!   recruiting is unlocked = GUESSED trigger. No recruit / beckon animation exists in the packfiles (no anim name with
//!   recruit / whistle / beckon) and sub_82483DB8 / sub_8247CC48 start no player action -> none played (VERIFIED absent).
//! GUESSED: recruit range 6 m (homie30 RECRUIT_RANGE; retail pimp_recruit_distance is a ho cvar, value not read),
//! empty slot art = recruit_circle + recruit_bar_empty (the HUD draws 2 sheet bitmaps + arc there; which ones not traced).

use glam::Vec3;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::OnceLock;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_RECRUIT167").map_or(true, |v| v.trim() != "0"))
}

/// follower_heads.xtbl (misc.vpp_xbox2, VERIFIED): persona -> hud_sheet_11 portrait.
const HEADS: [(&str, &str); 54] = [
    ("AF_3SS1", "recruit_wb_f_asian"),
    ("AF_3SS2", "recruit_wb_f_asian"),
    ("AF_3SS3", "recruit_wb_f_asian"),
    ("BF_3SS1", "recruit_wb_f_black"),
    ("BF_3SS2", "recruit_wb_f_black"),
    ("BF_3SS3", "recruit_wb_f_black"),
    ("HF_3SS1", "recruit_wb_f_hispanic"),
    ("HF_3SS2", "recruit_wb_f_hispanic"),
    ("HF_3SS3", "recruit_wb_f_hispanic"),
    ("WF_3SS1", "recruit_wb_f_white"),
    ("WF_3SS2", "recruit_wb_f_white"),
    ("WF_3SS3", "recruit_wb_f_white"),
    ("AM_3SS1", "recruit_wb_m_asian"),
    ("AM_3SS2", "recruit_wb_m_asian"),
    ("AM_3SS3", "recruit_wb_m_asian"),
    ("BM_3SS1", "recruit_wb_m_black"),
    ("BM_3SS2", "recruit_wb_m_black"),
    ("BM_3SS3", "recruit_wb_m_black"),
    ("HM_3SS1", "recruit_wb_m_hispanic"),
    ("HM_3SS2", "recruit_wb_m_hispanic"),
    ("HM_3SS3", "recruit_wb_m_hispanic"),
    ("WM_3SS1", "recruit_wb_m_white"),
    ("WM_3SS2", "recruit_wb_m_white"),
    ("WM_3SS3", "recruit_wb_m_white"),
    ("WF_HO1", "recruit_ho_white"),
    ("WF_HO2", "recruit_ho_white"),
    ("BF_HO1", "recruit_ho_black"),
    ("BF_HO2", "recruit_ho_black"),
    ("AF_HO1", "recruit_ho_asian"),
    ("AF_HO2", "recruit_ho_asian"),
    ("HF_HO1", "recruit_ho_hispanic"),
    ("HF_HO2", "recruit_ho_hispanic"),
    ("SP_KING", "recruit_story_bking"),
    ("SP_DEX", "recruit_story_dex"),
    ("SP_GAT", "recruit_story_jgat"),
    ("SP_JULIUS", "recruit_story_julius"),
    ("SP_TROY", "recruit_story_troy"),
    ("SP_LAURA", "recruit_homie_laura"),
    ("SP_ZOMBIE", "recruit_homie_lin"),
    ("SP_RES", "recruit_homie_mascot"),
    ("SP_SAMANTHA", "recruit_homie_sam"),
    ("SP_WILL", "recruit_homie_will"),
    ("SP_WONG", "recruit_homie_wong"),
    ("SP_TOBIAS", "recruit_drug_tobias"),
    ("SP_MARVIN", "recruit_drug_marvin"),
    ("SP_AISHA", "recruit_story_aisha"),
    ("HF_HO3", "recruit_ho_hispanic"),
    ("BF_HO3", "recruit_ho_black"),
    ("WF_HO3", "recruit_ho_white"),
    ("WF_HO4", "recruit_ho_white"),
    ("SP_AMPLAYER", "recruit_wb_m_asian"),
    ("SP_BMPLAYER", "recruit_wb_m_black"),
    ("SP_HMPLAYER", "recruit_wb_m_hispanic"),
    ("SP_WMPLAYER", "recruit_wb_m_white"),
];
/// sub_822DE800 fallback (VERIFIED): persona without a follower_heads row.
pub(crate) const HEAD_DEFAULT: &str = "recruit_wb_f_asian";

fn norm(s: &str) -> String { s.chars().filter(|c| *c != '_' && *c != ' ').collect::<String>().to_ascii_uppercase() }

/// Portrait of a persona (`HF_HO1` or cue prefix `HFHO1`), None = no row.
pub(crate) fn head_of_persona(p: &str) -> Option<&'static str> {
    let n = norm(p);
    HEADS.iter().find(|h| norm(h.0) == n).map(|h| h.1)
}

static CHARS: OnceLock<HashMap<String, crate::ped_audio::CharVoice>> = OnceLock::new();
static LOADING: AtomicBool = AtomicBool::new(false);

/// character.xtbl personas (loaded once on a thread; None until ready).
fn chars() -> Option<&'static HashMap<String, crate::ped_audio::CharVoice>> {
    if let Some(c) = CHARS.get() { return Some(c); }
    if !LOADING.swap(true, Ordering::Relaxed) {
        std::thread::spawn(|| {
            let t0 = std::time::Instant::now();
            let m = crate::audio::default_packs_dir().and_then(|d| sr_formats::vpp::PackSet::open_dir(&d).ok())
                .and_then(|p| p.read("character.xtbl").ok()).map(|b| crate::ped_audio::parse_characters(&String::from_utf8_lossy(&b))).unwrap_or_default();
            log::info!("recruit167: character.xtbl {} characters with personas in {:.0} ms", m.len(), t0.elapsed().as_secs_f32() * 1000.0);
            let _ = CHARS.set(m);
        });
    }
    None
}

/// fix168b VARIANT168: the character.xtbl VariantAssociations variant names (lower case, table order) of `char_type`;
/// None while the table loads or for an unknown type.
pub(crate) fn variants168(char_type: &str) -> Option<Vec<String>> {
    let c = chars()?.get(&char_type.trim().to_ascii_lowercase())?;
    let mut v: Vec<String> = Vec::new();
    for (var, _) in &c.by_variant { if !v.contains(var) { v.push(var.clone()); } }
    Some(v)
}

/// Persona of character `preset` (`name#variant@seed` ok) drawn with model variant `variant`; `id` picks among several.
pub(crate) fn persona_of(preset: &str, variant: Option<&str>, id: u64) -> Option<String> {
    let name = preset.split(['#', '@']).next().unwrap_or("").trim().to_ascii_lowercase();
    let c = chars()?.get(&name)?;
    let v = variant.map(str::to_owned).or_else(|| preset.split('@').next().unwrap_or("").split_once('#').map(|(_, v)| v.to_owned()));
    if let Some(v) = v.map(|v| v.to_ascii_lowercase()) {
        let m: Vec<&String> = c.by_variant.iter().filter(|(a, _)| *a == v).map(|(_, p)| p).collect();
        if !m.is_empty() { return Some(m[(id % m.len() as u64) as usize].clone()); }
    }
    if !c.personas.is_empty() { return Some(c.personas[(id % c.personas.len() as u64) as usize].clone()); }
    c.by_variant.get((id % c.by_variant.len().max(1) as u64) as usize).map(|p| p.1.clone())
}

/// Retail HUD portrait for a follower: Some(bitmap) once character.xtbl is loaded (unknown character / persona -> the
/// retail default), None while loading (caller keeps its old guess).
pub(crate) fn head(preset: &str, variant: Option<&str>, id: u64) -> Option<&'static str> {
    if !on() { return None; }
    chars()?;
    Some(persona_of(preset, variant, id).and_then(|p| head_of_persona(&p)).unwrap_or(HEAD_DEFAULT))
}

/// Like [`head`] but None inside = the persona has no follower_heads row (caller picks its fallback); outer None = off / loading.
pub(crate) fn head_row(preset: &str, variant: Option<&str>, id: u64) -> Option<Option<&'static str>> {
    if !on() { return None; }
    chars()?;
    Some(persona_of(preset, variant, id).and_then(|p| head_of_persona(&p)))
}

static ALLOW_MAX: AtomicBool = AtomicBool::new(false);
static MISSION_N: AtomicUsize = AtomicUsize::new(0);

/// lua party_allow_max_followers(bool) (VERIFIED sub_824D81F0).
pub(crate) fn set_allow_max(b: bool) {
    if ALLOW_MAX.swap(b, Ordering::Relaxed) != b { log::info!("recruit167: party_allow_max_followers({b}) -> max followers {}", max_followers()); }
}
pub(crate) fn allow_max() -> bool { ALLOW_MAX.load(Ordering::Relaxed) }

/// Retail max followers (sub_824836E8): 3 when the mission allows the max, else the free-roam slots (rew112).
pub(crate) fn max_followers() -> usize {
    if allow_max() { 3 } else { crate::peds::homies::slots().min(3) }
}

/// Mission party members (story / recruited mission NPCs) this frame, set by the app.
pub(crate) fn set_mission_count(n: usize) { MISSION_N.store(n, Ordering::Relaxed); }
pub(crate) fn mission_count() -> usize { MISSION_N.load(Ordering::Relaxed) }

/// HUD: slots to draw (live + empty); 0 = old behaviour (only live followers).
pub(crate) fn hud_max(live: usize) -> usize {
    if !on() { return 0; }
    max_followers().max(live).min(3)
}

/// Rising edge of the recruit button (Y / pad D-pad up).
pub(crate) fn press_edge(down: bool) -> bool {
    static HELD: AtomicBool = AtomicBool::new(false);
    let was = HELD.swap(down, Ordering::Relaxed);
    down && !was
}

/// The player's recruit whistle (retail cue SFX_RECRUIT_WHISTLE).
pub(crate) fn whistle(at: Vec3) {
    crate::sfx::play("SFX_RECRUIT_WHISTLE", Some(at), 1.0);
    log::info!("recruit167: whistle SFX_RECRUIT_WHISTLE at ({:.1},{:.1},{:.1}), max followers {} (allow max {}), mission party {}", at.x, at.y, at.z, max_followers(), allow_max(), mission_count());
}

/// Retail recruit reply (persona situation 10 'group - recruit confirmed attempt', sub_8247CC48; vk01 overrides it with
/// <persona>_VK1_RECRUIT) or the 'denied' line (situation 11), via voice167's persona line player.
pub(crate) fn reply(persona: &str, preset: &str, id: u64, denied: bool) {
    let sit = if denied { "group - recruit denied attempt" } else { "group - recruit confirmed attempt" };
    log::info!("recruit167: {persona} ({preset}) says '{sit}'");
    crate::mvoice119::play_persona167(&crate::ped_audio::cue_prefix(persona), preset, id, sit, 1.0);
}

/// Per frame (app, Y / pad D-pad up): retail recruit press (sub_82483DB8). On the press: whistle, then every mission NPC
/// waiting for on_recruit within range is recruited nearest first up to the free slots (wannabes are dismissed to make
/// room when the group is bigger, retail overflow rule); the wannabes in range join on the tap release (homies30 input).
pub(crate) fn press(mission: &mut crate::mission::Mission, peds: &mut crate::peds::Peds, down: bool, at: Option<Vec3>) {
    if !mission.active() { set_allow_max(false); }
    let _ = chars(); // character.xtbl personas loaded before the first press (16830: the first press found them still loading)
    set_mission_count(mission.followers110().len());
    if !press_edge(down) { return; }
    let Some(p) = at else { return };
    let max = max_followers();
    if max == 0 { log::info!("recruit167: recruit pressed, recruiting not unlocked yet (max followers 0)"); return; }
    whistle(p);
    let cands = mission.recruitable167(p);
    if cands.is_empty() { return; }
    let used_m = mission_count();
    let mut free = max.saturating_sub(used_m + peds.homies167_count());
    let want = cands.len().min(max.saturating_sub(used_m));
    if want > free {
        peds.homies167_dismiss_n(want - free);
        free = max.saturating_sub(used_m + peds.homies167_count());
    }
    if free == 0 {
        log::info!("recruit167: {} mission NPC(s) in range, party full (max {max}, mission party {used_m}) -> denied", cands.len());
        if let Some((per, pre, id)) = mission.persona167(&cands[0].0) { reply(&per, &pre, id, true); }
        return;
    }
    let mut got = Vec::new();
    for (name, _) in cands.iter().take(free) {
        if mission.recruit_bot44(name) { got.push(name.clone()); }
    }
    // GUESSED: one reply (the nearest); retail persona_situations delays keep the others quiet.
    // fix168b VARIANT168: the first recruited ped whose persona HAS a recruit line (mission override) answers: retail WF_HO1 has
    // no 'group - recruit confirmed attempt' line at all (vk01.lua:551-555 overrides only AF/BF2/HF hos; voice_xbox2 has no
    // such persona situation), a ped that says nothing does not take the 250 ms Global_Delay turn (GUESSED).
    let sit = "group - recruit confirmed attempt";
    let who: Vec<(String, String, u64)> = got.iter().filter_map(|n| mission.persona167(n)).collect();
    let pick = who.iter().find(|w| crate::voice167::override_for(&w.0, &[sit]).is_some_and(|c| !c.is_empty())).or(who.first());
    if let Some((per, pre, id)) = pick { reply(per, pre, *id, false); }
    set_mission_count(used_m + got.len());
    log::info!("recruit167: ONE press recruited {} of {} mission NPC(s) in range {:?} (max {max}, free {free}, allow max {})", got.len(), cands.len(), got, allow_max());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recruit167_heads_table() {
        assert_eq!(head_of_persona("WF_HO1"), Some("recruit_ho_white"));
        assert_eq!(head_of_persona("HFHO1"), Some("recruit_ho_hispanic"));
        assert_eq!(head_of_persona("SP_TROY"), Some("recruit_story_troy"));
        assert_eq!(head_of_persona("BM_3SS2"), Some("recruit_wb_m_black"));
        assert_eq!(head_of_persona("WF_YNG"), None);
        for h in HEADS { assert!(sr_ui::follower_sprite(h.1).is_some(), "{} has no hud_sheet_11 cell", h.1); }
    }
    /// SR1_PACKFILES: the vk01 hos and wannabes get the portrait of the variant they are drawn with.
    #[test]
    #[ignore]
    fn recruit167_portraits() {
        while chars().is_none() { std::thread::sleep(std::time::Duration::from_millis(50)); }
        for (p, v, want) in [("PD_W_F_HO-01", Some("White Ho"), "recruit_ho_white"), ("PD_W_F_HO-01", Some("Hispanic Ho"), "recruit_ho_hispanic"),
            ("PD_X_F_GenericYoung-03", Some("whiteTube"), HEAD_DEFAULT), ("TS_X_M_Thug1-01", Some("black"), "recruit_wb_m_black"),
            ("TS_X_M_Thug1-01", Some("white"), "recruit_wb_m_white"), ("TS_X_F_Thug-02", Some("hispanic"), "recruit_wb_f_hispanic"),
            ("TS_W_M_Troy-01", None, "recruit_story_troy"), ("TS_B_M_Julius", None, "recruit_story_julius")] {
            let h = head(p, v, 1);
            println!("recruit167 portrait {p} {v:?} -> {:?} (persona {:?})", h, persona_of(p, v, 1));
            assert_eq!(h, Some(want), "{p} {v:?}");
        }
    }
}
