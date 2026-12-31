// SPDX-License-Identifier: Apache-2.0
//! cutscene9: in-engine mission cutscenes (`.cts` + `.csc_xbox2` + per-actor
//! `.anim_xbox2` + the generated Lua). See docs/agent_notes/cutscene9.md.

pub mod audio_cs; // cutscene10: soundtrack playback (STILWATER_CS_AUDIO=1)
pub mod csc;
pub mod actseq112; // actseq112: scripted_eventN play_action_sequence (taunts, gang signs) in cutscenes
pub mod csgun110; // csgun110: SR1_ISSUES #10 never-unholstered +Item guns stay holstered
pub mod cine114; // cine114: s114 hand props outside tss_intro + tod105 light set pick
pub mod intro113; // intro113: tss_intro spray can throw + gunshot sync (STILWATER_INTRO113)
pub mod boom118; // boom118: SR1 #27 tss_intro LC car explosion at the soundtrack blast (STILWATER_BOOM118)
pub mod spray118; // spray118: SR1 #25 tss_intro spray paint puffs = cs_tss_intro_02 keyed effect cards (STILWATER_SPRAY118)
pub mod flash118; // flash118: SR1 #26 tss_intro retail muzzle flashes = cs_tss_intro_0N emitter groups (STILWATER_FLASH118)
pub mod csfx118; // csfx118: SR1 #36 follow-up: cutscene.xtbl custom_vfx list for every cutscene (STILWATER_CSFX118)
pub mod fx118; // fx118: SR1 #36 tss_intro remaining retail scene effects (blood, debris, crash glass, car fire, spray mist) (STILWATER_FX118)
pub mod cine119; // cine119: s119 #39 #50 #51 #40 #42 #41 cutscene fixes
pub mod cs140; // cs140: s140 #198 LIE140 lying actors on the ground, #207, #197
pub mod cine121; // cine121: s121 #73 weapon material / gameplay gun lighting, #41, #51
pub mod tag118; // tag118: SR1 #24 tss_intro ROLLERZ graffiti = cs_tss_intro_01 effect mesh decal (STILWATER_TAG118)
pub mod def;
pub mod slate150; // play150: world transforms (with yaw) of the cutscene slates from the bbchunk slate lists (STILWATER_SLATE150)
pub mod faces; // face16: lip sync from retail morph curves
pub mod lua;
pub mod lights;
pub mod runtime;

pub use runtime::{Cinema, Cutscene, LETTERBOX, overlay};
pub mod shot;
pub mod subs;

/// cut32 (session 32, user items 1-3): cutscene fixes (no ambient peds/traffic in cutscenes, held props on the
/// retail hand, gun fx at the muzzle at the shot). DEFAULT ON; STILWATER_CUT32=0 = old behaviour.
/// hand104: cutscene held items use the retail weapons.xtbl 'left hand' flag. STILWATER_HAND104=0 = old name rule.
pub fn hand104_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HAND104").map_or(true, |v| v.trim() != "0"))
}

/// csp112 (s112): cutscene Lua set_human_cutscene_weapon(item, actor) is a held-item equip like inv_item_equip
/// ("" = empty hands). lc02_scene02 / lc03_scene01 / vk01_scene01 cellphones, lc03 berettas, tss_final01 props.
/// STILWATER_CSP112=0 = old (call ignored, no props in those scenes).
pub fn csp112_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CSP112").map_or(true, |v| v.trim() != "0"))
}

pub fn cut32_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CUT32").map_or(true, |v| v.trim() != "0"))
}
