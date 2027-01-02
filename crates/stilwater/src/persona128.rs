// SPDX-License-Identifier: Apache-2.0
//! play128 #60 (STILWATER_PERSONA128, default ON, =0 old = no-op): retail mission persona overrides for the companion in the
//! player's car. Retail scripts (VERIFIED tss01a.lua:159-160, tss02.lua:653, lc02.lua:136, vk02/vk06a/vk06b/vk08/vk09) call
//!   persona_override_persona_start("SP_TROY", "escort - stripper reacts to hitting human", "TROY_HITPEDTUTORIAL", 3)
//!   persona_override_persona_start("SP_TROY", "escort - stripper reacts to hitting vehicle", "TROY_HITOBJTUTORIAL", 3)
//! (persona_override_human_start(<character>, ...) for one character). The engine treated them as no-ops, so the companion
//! never said a word when the player ran someone over or crashed (US_Strings VOC_TROY_HITPEDTUTORIAL_1..3 / HITOBJTUTORIAL_1..3
//! = "What the hell do you think you're doing?" ...). Timing = persona_situations.xtbl (VERIFIED): both situations
//! Global_Delay 5000 ms, Local_Delay 5000 ms, ChanceToPlay 50 %.
//! GUESSED: the 4th script argument (3 / 2 / 5) is not used (variant count or priority - not traced); persona SP_X matches a
//! party member whose script name contains x (tss01a_troy); the line plays through mvoice119 (not positioned, Voice bus);
//! 'hitting vehicle' = a crash that damages the player's car (drive36), 'hitting human' = the player's car knocks a ped down.

use std::sync::Mutex;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PERSONA128").map_or(true, |v| v.trim() != "0"))
}

pub(crate) const HIT_HUMAN: usize = 0;
pub(crate) const HIT_VEHICLE: usize = 1;
const SITUATIONS: [&str; 2] = ["escort - stripper reacts to hitting human", "escort - stripper reacts to hitting vehicle"];
/// persona_situations.xtbl (VERIFIED): Global_Delay / Local_Delay seconds, ChanceToPlay %.
const GLOBAL_S: f32 = 5.0;
const LOCAL_S: f32 = 5.0;
const CHANCE: u32 = 50;

#[derive(Default)]
struct St {
    /// (persona or character name lower case, is_persona, situation index, cue)
    ov: Vec<(String, bool, usize, String)>,
    events: [u32; 2],
    t: f32,
    last: [f32; 2],
    roll: u64,
    last_n188: u64,
}
static ST: Mutex<Option<St>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut St) -> R) -> R {
    let mut g = ST.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(|| St { last: [-1e9; 2], roll: 0x9E37_79B9_7F4A_7C15, ..Default::default() }))
}

/// persona_override_persona_start / persona_override_human_start.
pub(crate) fn start(who: &str, persona: bool, situation: &str, cue: &str) {
    crate::voice167::ov_start(who, persona, situation, cue); // voice167: every situation (gang attack / recruit / dismiss lines)
    if !on() { return; }
    let Some(k) = SITUATIONS.iter().position(|s| s.eq_ignore_ascii_case(situation.trim())) else {
        log::info!("persona128: override '{situation}' -> {cue} for {who} (situation not handled)");
        return;
    };
    let w = who.trim().to_ascii_lowercase();
    with(|s| {
        s.ov.retain(|o| !(o.0 == w && o.2 == k));
        s.ov.push((w.clone(), persona, k, cue.trim().to_owned()));
    });
    log::info!("persona128: override {} {who} '{situation}' -> {cue}", if persona { "persona" } else { "human" });
}

/// persona_override_*_stop(who, situation) / *_stop_all(who) (situation empty) / persona_override_remove_all.
pub(crate) fn stop(who: Option<&str>, situation: &str) {
    crate::voice167::ov_stop(who, true, situation); // voice167
    crate::voice167::ov_stop(who, false, situation);
    if !on() { return; }
    let k = SITUATIONS.iter().position(|s| s.eq_ignore_ascii_case(situation.trim()));
    with(|s| match who.map(|w| w.trim().to_ascii_lowercase()) {
        None => s.ov.clear(),
        Some(w) => s.ov.retain(|o| !(o.0 == w && (situation.trim().is_empty() || Some(o.2) == k))),
    });
}

/// The player's car knocked a ped down (HIT_HUMAN) or crashed hard enough to take damage (HIT_VEHICLE).
pub(crate) fn event(k: usize) {
    if !on() || k > 1 { return; }
    with(|s| s.events[k] += 1);
}

/// Mission end: drop every override (retail scripts remove them in their cleanup).
pub(crate) fn clear() { crate::voice167::ov_stop(None, true, ""); crate::voice167::clear_sub(); crate::mvoice119::flush188(); crate::phone188::set_script(false); /* talk188 */ with(|s| { s.ov.clear(); s.events = [0; 2]; }); } // voice167: + all-situation store

/// QA only (STILWATER_PERSONA128_QA=1): every party member counts as riding and a hit-human / hit-vehicle event is
/// injected every 6 s while an override exists (log proof that the retail cue resolves and plays).
pub(crate) fn qa() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PERSONA128_QA").is_ok_and(|v| v.trim() == "1"))
}

/// Per frame (mission running): `riders` = script names of the party members riding with the player.
pub(crate) fn frame(dt: f32, riders: &[String]) {
    if !on() { return; }
    let mut play: Option<(String, String)> = None;
    with(|s| {
        s.t += dt;
        if qa() && !s.ov.is_empty() && !riders.is_empty() && (s.t / 6.0) as i64 != ((s.t - dt) / 6.0) as i64 {
            let k = ((s.t / 6.0) as usize) % 2;
            s.events[k] += 1;
            log::info!("persona128 QA: inject {} (riders {riders:?})", SITUATIONS[k]);
        }
        for k in 0..2 {
            if s.events[k] == 0 { continue; }
            s.events[k] = 0;
            let Some((who, cue)) = s.ov.iter().filter(|o| o.2 == k).find_map(|o| {
                let r = riders.iter().find(|r| { let r = r.to_ascii_lowercase(); if o.1 { r.contains(o.0.trim_start_matches("sp_")) } else { r == o.0 } })?;
                Some((r.clone(), o.3.clone()))
            }) else { continue };
            if s.t - s.last[k] < GLOBAL_S.max(LOCAL_S) { log::info!("persona128: {} by {who}: delay", SITUATIONS[k]); continue; }
            s.roll = s.roll.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407 ^ (s.t.to_bits() as u64));
            let r = (s.roll >> 33) % 100;
            s.last[k] = s.t; // retail: the situation's turn is used by the roll too (GUESSED)
            if r as u32 >= CHANCE { log::info!("persona128: {} by {who}: chance roll {r} >= {CHANCE}", SITUATIONS[k]); continue; }
            let mut n = 1 + (s.roll >> 20) % 3;
            if crate::mvoice119::talk188() && n == s.last_n188 { n = n % 3 + 1; } // talk188: not the same line twice in a row
            s.last_n188 = n;
            play = Some((format!("{cue}|{cue}_{n}|{cue}_1"), who));
            break;
        }
    });
    if let Some((cue, who)) = play {
        log::info!("persona128: plays {cue} ({who})");
        // talk188: it cuts the line being said, which is not taken up again (GUESSED: no retail rule found)
        if crate::mvoice119::talk188() { crate::mvoice119::play_comment188(&cue, &who); } else { crate::mvoice119::play(&cue, &who); }
    }
}
