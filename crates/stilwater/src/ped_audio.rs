// SPDX-License-Identifier: Apache-2.0
//! vox19: ambient pedestrian audio - retail voice barks per persona + ped footsteps.
//!
//! Data (all retail): `character.xtbl` gives every character its voice persona
//! (`<Personas>` list or `<VariantAssociations>` variant -> persona, e.g. PD_X_M_MiddleAge-01#white
//! -> WM_MID). The voice banks VOC_WM/WF/BM/BF/HM/HF/AM/AF/SP hold the lines, named
//! `<persona without '_'>_<SITUATION CODE>_<n>` (WMMID_MIS_WALKBY_3, BFYNG_VOC_PAIN_2). Timing
//! is `persona_situations.xtbl` (Global_Delay = per situation over all peds, Local_Delay = per ped,
//! ChanceToPlay) and the audible range `voice_distances.xtbl` (Short 15 / Normal 40 / Long 65 m).
//! peds.rs calls [`observe`] once per frame with the crowd; everything is derived here by
//! edge detection (bumped, walked past, fleeing, hit, killed, fighting, gun drawn, car close)
//! and played 3D on the shared mixer from its own loader thread (voice banks are big: at most two
//! are resident, decoded lines are cached). Footsteps: retail Movement-bank PC_WALK/RUN_<side>_<mat>
//! cues (concrete / grass from the ped-navmesh ground class) for the nearest walking peds.
//! sfx.rs tells us when the game is live ([`set_live`]); nothing plays in menus/cutscenes/pause.
//! STILWATER_PED_AUDIO=0 turns it off.

use glam::Vec3;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use stilwater_audio::{AudioOutput, AudioOutputConfig, Bus, SoundClip, VoiceId, VoiceOpts, VoiceSpec, VoiceUpdate};

/// Voice banks (one per race + gender, SP = story characters).
const BANKS: &[&str] = &["VOC_WM", "VOC_WF", "VOC_BM", "VOC_BF", "VOC_HM", "VOC_HF", "VOC_AM", "VOC_AF", "VOC_SP"];
/// Resident voice banks on the loader thread (each holds its whole wave bank in memory).
const MAX_BANKS: usize = 2;
/// Decoded lines kept per situation key (variety) and in total.
const LINES_PER_KEY: usize = 3;
const MAX_CLIPS: usize = 260;
/// Simultaneous ped voice lines (GUESSED: retail keeps the street readable; one line per ped).
const MAX_VOICES: usize = 4;
/// Ambient chatter (walk-by, catcalls) only while fewer lines than this play.
const MAX_AMBIENT_VOICES: usize = 2;
/// Peds farther than this from the listener are ignored.
const HEAR: f32 = 40.0; // scene22 (s21-audio_mix): retail voice_distances.xtbl Normal = 40 m
/// Prefetch the core lines of a persona when one of its peds is this close.
const PREFETCH: f32 = 40.0; // scene22 (s21-audio_mix)
/// Footsteps: nearest walking peds within this range, at most this many.
const STEP_RANGE: f32 = 9.0;
const STEP_PEDS: usize = 6;
const VOICE_GAIN: f32 = 1.0;
const STEP_GAIN: f32 = 0.85;

/// What a ped reacts to (each maps to a retail persona_situations.xtbl row).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Ev { WalkBy, Bump, Startled, Shout, Chat, Phone, Scream, Pain, Death, Flee, Cower, Alert, DamMel, Female, MeleeSeen, CarNear, DamFire, AllyKilled, AlertGrp, Reload }

/// (cue codes in fallback order, Global_Delay s, Local_Delay s, ChanceToPlay %, range m, ambient chatter)
struct Sit { codes: &'static [&'static str], global: f32, local: f32, chance: u32, range: f32, ambient: bool }

fn sit(e: Ev) -> Sit {
    const N: f32 = 40.0; // voice_distances Normal
    match e {
        // misc - walk by ambient 5000/7000/60 Normal (gangs: observe - PC insult gang lines first)
        Ev::WalkBy => Sit { codes: &["MIS_WALKBY"], global: 5.0, local: 7.0, chance: 60, range: N, ambient: true },
        // misc - collision with pc 5000/30000/100
        Ev::Bump => Sit { codes: &["MIS_COLLISION", "VOC_STARTLED"], global: 5.0, local: 30.0, chance: 100, range: N, ambient: false },
        // voice - startled line 1000/3000/100
        Ev::Startled => Sit { codes: &["VOC_STARTLED", "VOC_STARTSHOUT"], global: 1.0, local: 3.0, chance: 100, range: N, ambient: false },
        // voice - startled shout 1000/3000/100 (npc19 'react Avoid Car' jump-back)
        Ev::Shout => Sit { codes: &["VOC_STARTSHOUT", "VOC_STARTLED"], global: 1.0, local: 3.0, chance: 100, range: N, ambient: false },
        // GUESSED: two peds standing in a conversation (npc19 Talk pairs). Retail has no civilian
        // conversation table (ambient_conversation.xtbl only Pimping): civilians trade walk-by lines,
        // gang hangouts murmur / laugh. Short-ish range so far groups stay quiet.
        Ev::Chat => Sit { codes: &["MIS_WALKBY"], global: 4.0, local: 8.0, chance: 100, range: 25.0, ambient: true },
        // audio20: a ped starting a phone call (ped_life Act::Phone / phone_walk edge) says a persona line
        // (no civilian PHONE/CELL persona cue exists, s20-ped_ambient_voice; GUESSED use of MIS_WALKBY).
        Ev::Phone => Sit { codes: &["MIS_WALKBY"], global: 5.0, local: 15.0, chance: 70, range: 25.0, ambient: true },
        // voice - panicked scream 1000/3000/100
        Ev::Scream => Sit { codes: &["VOC_SCREAM", "FLE_DANGER"], global: 1.0, local: 3.0, chance: 100, range: N, ambient: false },
        // voice - pain shout 1000/3000/100
        Ev::Pain => Sit { codes: &["VOC_PAIN"], global: 1.0, local: 3.0, chance: 100, range: N, ambient: false },
        // voice - death scream 0/750/100
        Ev::Death => Sit { codes: &["VOC_DEATH", "VOC_PAIN"], global: 0.0, local: 0.75, chance: 100, range: N, ambient: false },
        // flee - danger 6000/10000/70
        Ev::Flee => Sit { codes: &["FLE_DANGER", "VOC_SCREAM"], global: 6.0, local: 10.0, chance: 70, range: N, ambient: false },
        // cower - danger 5000/15000/100
        Ev::Cower => Sit { codes: &["COW_DANGER", "VOC_SCREAM", "FLE_DANGER"], global: 5.0, local: 15.0, chance: 100, range: N, ambient: false },
        // threat - alert (solo attack) 250/2000/100
        Ev::Alert => Sit { codes: &["THR_ALERTSOLO", "THR_ALERTGRP", "OBS_PCINSULT"], global: 0.25, local: 2.0, chance: 100, range: N, ambient: false },
        // gang178 BARK178: threat - alert (group attack) 250/2000/100: another man of his team within 10 m (VERIFIED sub_8221BC80)
        Ev::AlertGrp => Sit { codes: &["THR_ALERTGRP", "THR_ALERTSOLO", "OBS_PCINSULT"], global: 0.25, local: 2.0, chance: 100, range: N, ambient: false },
        // gang178 BARK178: combat - reload required 3000/4000/60 (VERIFIED table + sub_82474AB0), cue COM_RELOAD (91 personas, VERIFIED log)
        Ev::Reload => Sit { codes: &["COM_RELOAD"], global: 3.0, local: 4.0, chance: 60, range: N, ambient: false },
        // threat - damage received (melee) 500/30000/100
        Ev::DamMel => Sit { codes: &["THR_DAMMEL", "VOC_PAIN"], global: 0.5, local: 30.0, chance: 100, range: N, ambient: false },
        // observe - female 30000/30000/100 Short (15 m)
        Ev::Female => Sit { codes: &["OBS_FEMALE"], global: 30.0, local: 30.0, chance: 100, range: 15.0, ambient: true },
        // observe - melee combat 5000/7000/100
        Ev::MeleeSeen => Sit { codes: &["OBS_MELCOM", "VOC_STARTLED"], global: 5.0, local: 7.0, chance: 100, range: N, ambient: false },
        // gang128 BARK128: threat - damage received (firearm) 500/30000/100 (VERIFIED persona_situations.xtbl); cue THR_DAMFIRE (203 personas in the VOC banks, VERIFIED bark128 log job 14202)
        Ev::DamFire => Sit { codes: &["THR_DAMFIRE", "THR_DAMMEL", "VOC_PAIN"], global: 0.5, local: 30.0, chance: 100, range: N, ambient: false },
        // gang128 BARK128: observe - ally killed 2000/7000/80 (VERIFIED persona_situations.xtbl), cue OBS_ALLYKILLED (84 personas, VERIFIED)
        Ev::AllyKilled => Sit { codes: &["OBS_ALLYKILLED", "THR_ALERTGRP", "THR_ALERTSOLO"], global: 2.0, local: 7.0, chance: 80, range: N, ambient: false },
        // GUESSED: the player's car racing past = flee (car) lines, timing like flee - danger
        Ev::CarNear => Sit { codes: &["FLE_CAR", "VOC_STARTSHOUT", "VOC_STARTLED"], global: 4.0, local: 10.0, chance: 80, range: N, ambient: false },
    }
}

/// voice167: retail persona_situations.xtbl names of an event (VERIFIED names; mapping as in sit()), for mission overrides.
fn sit_names167(e: Ev) -> &'static [&'static str] {
    match e {
        Ev::Alert => &["threat - alert (solo attack)", "threat - alert (group attack)"],
        Ev::AlertGrp => &["threat - alert (group attack)", "threat - alert (solo attack)"],
        Ev::Reload => &["combat - reload required"],
        Ev::DamFire => &["threat - damage received (firearm)"],
        Ev::DamMel => &["threat - damage received (melee)"],
        Ev::Death => &["voice - death scream"],
        Ev::Pain => &["voice - pain shout"],
        Ev::AllyKilled => &["observe - ally killed"],
        Ev::Startled => &["voice - startled line"],
        Ev::Flee => &["flee - danger"],
        Ev::Cower => &["cower - danger"],
        _ => &[],
    }
}

/// Situation codes prefetched for every persona near the player (no delay on the first bark).
const CORE: &[&str] = &["MIS_WALKBY", "MIS_COLLISION", "VOC_PAIN", "VOC_SCREAM", "VOC_STARTLED", "FLE_DANGER", "VOC_DEATH"];

/// `WM_MID` -> `WMMID`.
pub(crate) fn cue_prefix(persona: &str) -> String {
    persona.chars().filter(|c| *c != '_' && *c != ' ').collect::<String>().to_ascii_uppercase()
}

/// `WMMID_MIS_WALKBY_3` / `VOC_BF3SS3_LC8DRUGSTART_1` -> `WMMID_MIS_WALKBY` / `BF3SS3_LC8DRUGSTART`.
pub(crate) fn cue_key(cue: &str) -> String {
    let u = cue.to_ascii_uppercase();
    let u = u.strip_prefix("VOC_").unwrap_or(&u);
    match u.rsplit_once('_') {
        Some((a, b)) if !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit()) => a.to_owned(),
        _ => u.to_owned(),
    }
}

/// Voice data of one character.xtbl entry.
#[derive(Clone, Debug, Default)]
pub(crate) struct CharVoice { pub personas: Vec<String>, pub by_variant: Vec<(String, String)> }

fn blocks<'a>(text: &'a str, tag: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(s) = text[at..].find(&open) {
        let s = at + s + open.len();
        let Some(e) = text[s..].find(&close) else { break };
        out.push(&text[s..s + e]);
        at = s + e + close.len();
    }
    out
}
fn field<'a>(block: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let s = block.find(&open)? + open.len();
    let e = block[s..].find('<')?;
    Some(block[s..s + e].trim()).filter(|v| !v.is_empty())
}

/// character.xtbl -> lowercase name -> personas.
pub(crate) fn parse_characters(text: &str) -> HashMap<String, CharVoice> {
    let mut m = HashMap::new();
    for c in blocks(text, "Character") {
        let Some(name) = field(c, "Name") else { continue };
        let mut v = CharVoice::default();
        for p in blocks(c, "Personas") {
            for q in blocks(p, "Persona") { let q = q.trim(); if !q.is_empty() { v.personas.push(q.to_owned()); } }
        }
        for a in blocks(c, "Association") {
            if let (Some(var), Some(p)) = (field(a, "Variant"), field(a, "Persona")) { v.by_variant.push((var.to_ascii_lowercase(), p.to_owned())); }
        }
        if !v.personas.is_empty() || !v.by_variant.is_empty() { m.insert(name.to_ascii_lowercase(), v); }
    }
    m
}

/// Persona cue prefix for a ped preset (`name#variant@seed`), `id` picks among several personas.
/// Fallback: race from the variant name + gender from the character name, middle class.
pub(crate) fn persona_of(chars: &HashMap<String, CharVoice>, preset: &str, id: u64) -> String {
    let name = preset.split(['#', '@']).next().unwrap_or("").to_ascii_lowercase();
    let variant = preset.split('@').next().unwrap_or("").split_once('#').map(|(_, v)| v.to_ascii_lowercase()).unwrap_or_default();
    if let Some(c) = chars.get(&name) {
        if !variant.is_empty() {
            if let Some((_, p)) = c.by_variant.iter().find(|(v, _)| *v == variant).or_else(|| c.by_variant.iter().find(|(v, _)| variant.starts_with(v.as_str()) || v.starts_with(variant.as_str()))) { return cue_prefix(p); }
        }
        if !c.personas.is_empty() { return cue_prefix(&c.personas[(id % c.personas.len() as u64) as usize]); }
        if let Some((_, p)) = c.by_variant.get((id % c.by_variant.len().max(1) as u64) as usize) { return cue_prefix(p); }
    }
    let race = if variant.starts_with("black") { 'B' } else if variant.starts_with("hisp") || variant.starts_with("latin") { 'H' } else if variant.starts_with("asian") { 'A' } else { 'W' };
    let fem = name.contains("_f_");
    format!("{race}{}MID", if fem { 'F' } else { 'M' })
}

fn is_gang(prefix: &str) -> bool { let p = prefix.get(2..).unwrap_or(""); p.starts_with("WR") || p.starts_with("VK") || p.starts_with("LC") || p.starts_with("3SS") }
fn is_female(prefix: &str) -> bool { prefix.as_bytes().get(1) == Some(&b'F') }

// ---------------- runtime ----------------

enum Res { Tables(HashMap<String, CharVoice>, HashSet<String>), Clip(String, Option<(SoundClip, f32)>) }

#[derive(Default)]
struct PedMem {
    prefix: String,
    preset: String,
    dead: bool,
    hurt: bool,
    fighting: bool,
    fleeing: bool,
    phone: bool, // audio20: phone-call rising edge
    walkby_armed: bool,
    near_armed: bool,
    last: HashMap<&'static str, f32>,
    step: f32,
    left: bool,
    seen: f32,
    pos: Vec3,
}

struct Pending { id: u64, ev: Ev, key: String, until: f32 }

/// npc19 Talk pair: lines alternate between `a` and `b`, `left` turns to go.
struct Conv { a: u64, b: u64, turn: u8, left: u8, next: f32 }

struct Rt {
    out: AudioOutput,
    tx: Sender<String>,
    rx: Receiver<Res>,
    chars: Option<HashMap<String, CharVoice>>,
    keys: HashSet<String>,
    cache: HashMap<String, Vec<(SoundClip, f32)>>,
    used: HashMap<String, f32>,
    asked: HashSet<String>,
    prefetched: HashSet<String>,
    peds: HashMap<u64, PedMem>,
    global: HashMap<&'static str, f32>,
    voices: Vec<(VoiceId, u64)>,
    pending: Vec<Pending>,
    t: f32,
    rng: u64,
    live: bool,
    last_player: Option<Vec3>,
    stat_t: f32,
    said: u32,
    steps: u32,
    dropped: u32,
    female_t: f32,
    convs: Vec<Conv>,
    vol55: f32, // feedback55: voice bus volume applied
    panic55: [u32; 2], // feedback55: flee/scream (events, lines said)
}

thread_local! {
    static RT: RefCell<Option<Rt>> = const { RefCell::new(None) };
    /// (gameplay audible, runtime unavailable)
    static STATE: RefCell<(bool, bool)> = const { RefCell::new((false, false)) };
}

fn enabled() -> bool { !std::env::var("STILWATER_PED_AUDIO").is_ok_and(|v| v == "0") && crate::sfx::enabled() }

/// feedback55: VOX55 - flee starts use only retail `flee - danger` (6 s global / 10 s local / 70 %) instead of a
/// coin flip with `voice - panicked scream` (1 s / 3 s / 100 %, which made a fleeing crowd scream every second),
/// and the options Voice slider drives the ped voice bus. STILWATER_VOX55=0 = old.
pub(crate) fn vox55_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_VOX55").map_or(true, |v| v.trim() != "0"))
}

/// feedback55: options Voice volume (0..1, f32 bits), set by app.rs every frame.
static VOICE_VOL55: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3F80_0000);
pub(crate) fn set_voice_volume(v: f32) { VOICE_VOL55.store(v.clamp(0.0, 1.0).to_bits(), std::sync::atomic::Ordering::Relaxed); }
pub(crate) fn voice_volume55() -> f32 { // sr2audio57: pub(crate) (cutscene voice bus)
    if let Some(v) = std::env::var("STILWATER_QA_VOICE55").ok().and_then(|v| v.trim().parse::<f32>().ok()) { return v.clamp(0.0, 1.0); } if vox55_on() { f32::from_bits(VOICE_VOL55.load(std::sync::atomic::Ordering::Relaxed)) } else { 1.0 } }

/// sfx.rs, once per frame: gameplay is audible (not menu / pause / cutscene / creator).
pub(crate) fn set_live(live: bool) { STATE.with(|s| s.borrow_mut().0 = live); }

fn start() -> Option<Rt> {
    if !enabled() { return None; }
    let dir = crate::audio::default_packs_dir()?;
    let (req_tx, req_rx) = channel::<String>();
    let (res_tx, res_rx) = channel::<Res>();
    std::thread::Builder::new().name("ped-voice".into()).spawn(move || loader(dir, req_rx, res_tx)).ok()?;
    let out = AudioOutput::start(AudioOutputConfig { voices: 96, master_volume: 1.0 });
    log::info!("vox19: ped audio runtime started (voices max {MAX_VOICES}, footsteps {STEP_PEDS} peds within {STEP_RANGE} m)");
    Some(Rt {
        out, tx: req_tx, rx: res_rx, chars: None, keys: HashSet::new(), cache: HashMap::new(), used: HashMap::new(), asked: HashSet::new(), prefetched: HashSet::new(),
        peds: HashMap::new(), global: HashMap::new(), voices: Vec::new(), pending: Vec::new(), t: 0.0, rng: 0x51A7_E5ED ^ std::process::id() as u64, live: false,
        last_player: None, stat_t: 0.0, said: 0, steps: 0, dropped: 0, female_t: 0.0, convs: Vec::new(), vol55: 1.0, panic55: [0; 2],
    })
}

/// One frame of the crowd (peds.rs `Peds::update`, after movement + reactions).
pub(crate) fn observe(dt: f32, player: &crate::player::Player, cam_pos: Vec3, cam_fwd: Vec3, members: &[crate::peds::Member], presets: &[crate::entities::GpuChar], nav: &crate::ped_nav::PedNav, life: &[crate::ped_life::PedEvent]) {
    let live = STATE.with(|s| { let s = s.borrow(); if s.1 { None } else { Some(s.0) } });
    let Some(live) = live else { return };
    RT.with(|c| {
        let mut c = c.borrow_mut();
        if c.is_none() {
            if !live { return; } // start with the first gameplay frame
            match start() { Some(r) => *c = Some(r), None => { STATE.with(|s| s.borrow_mut().1 = true); return; } }
        }
        if let Some(rt) = c.as_mut() { rt.frame(dt, live, player, cam_pos, cam_fwd, members, presets, nav, life); }
    });
}

// gang128 BARK128 (#79 USER: 'gang members are missing combat dialogue - they should yell / taunt while fighting'): mission actors
// (mission gunmen / fist fighters, foot cops) were never voiced (observe() = ambient crowd only, and the crowd is suspended in most
// missions). They now bark with their character.xtbl persona: threat - alert when they start attacking (and again every
// TAUNT128 s while they fight, GUESSED period), threat - damage received (firearm) when hit, voice - death scream, observe - ally
// killed for the hostiles near a dying one. Situation timing VERIFIED persona_situations.xtbl. STILWATER_BARK128=0 = old (silent).
pub(crate) fn bark128_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BARK128").map_or(true, |v| v.trim() != "0"))
}
const TAUNT128: (f32, f32) = (6.0, 11.0);
/// gang178 BARK178 (#79): retail's attack line is said ONCE per man (sub_8221BC80 sets a flag on him when it was said and returns at once
/// while it is set; VERIFIED), the 'group' line when another of his team is within 10 m, else the 'solo' line; plus the reload line. Ours
/// repeated it every 6-11 s per man (GUESSED, too chatty). Default ON since s190 (heard in the log of a street attack), STILWATER_BARK178=0 = old.
pub(crate) fn bark178_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BARK178").map_or(true, |v| v.trim() != "0"))
}
thread_local! {
    /// gang178: actors that reload now; the ones that did last frame
    static RELOAD178: RefCell<(Vec<u64>, HashSet<u64>)> = RefCell::new((Vec::new(), HashSet::new()));
}
pub(crate) fn reloading178(ids: impl Iterator<Item = u64>) { if bark178_on() { RELOAD178.with(|r| r.borrow_mut().0.extend(ids)); } }
thread_local! {
    static FRAMED128: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HITS128: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    /// id -> (alive, aware, next taunt time)
    static ACT128: RefCell<HashMap<u64, (bool, bool, f32)>> = RefCell::new(HashMap::new());
}
/// gang128: a hostile mission actor was hit (not killed) this frame.
pub(crate) fn actor_hit128(id: u64) { if bark128_on() { HITS128.with(|h| h.borrow_mut().push(id)); } }
/// gang128: one frame of the hostile mission actors: (id, preset, feet, alive, attacking the player).
pub(crate) fn actors_frame128(dt: f32, listener: Vec3, actors: &[(u64, String, Vec3, bool, bool)]) {
    if !bark128_on() { return; }
    let live = STATE.with(|s| { let s = s.borrow(); if s.1 { None } else { Some(s.0) } });
    let Some(live) = live else { return };
    RT.with(|c| {
        let mut c = c.borrow_mut();
        if c.is_none() {
            if !live || actors.is_empty() { return; }
            match start() { Some(r) => *c = Some(r), None => { STATE.with(|s| s.borrow_mut().1 = true); return; } }
        }
        if let Some(rt) = c.as_mut() { rt.actors128(dt, live, listener, actors); }
    });
}

// fix168b COMP168 (#304 leftover, default ON, STILWATER_COMP168=0 = c167_1): the player's mission companions (party
// followers, friendly / Playas allies) were never voiced by bark128 (hostiles only), so the missions' persona overrides
// for them never played: tss02 SP_JULIUS / SP_TROY 'combat - congratulate player' (JULIUS_3SS2_CONGRAT / TROY_3SS2_GRATPC),
// vk04a / vk06b / vk08 Gat + King, vk09 / lc07 'combat - congratulate self', lc06 / lc07 / lc09 'threat - damage received
// (firearm)' + 'threat - alert (group attack)' (VERIFIED lua). Situation timing VERIFIED persona_situations.xtbl
// (congratulate player 2000/2000 ms 90 %, congratulate self 2000/2000 80 %, alert 250/2000 100 %, damage (firearm)
// 500/30000 100 %). Only MISSION OVERRIDE lines play here (the companions' own persona banks stay silent as before).
// GUESSED triggers: a hostile mission actor dying within 30 m of the companion = congratulate player if the player fired
// in the last 1.5 s else congratulate self; the companion's gunfight start = alert; its hit points dropping = damage.
pub(crate) fn comp168_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_COMP168").map_or(true, |v| v.trim() != "0"))
}
#[derive(Default)]
struct Comp168 { t: f32, fired: f32, deaths: Vec<Vec3>, global: HashMap<&'static str, f32>, local: HashMap<(u64, &'static str), f32>, host: HashMap<u64, bool>, engaged: HashMap<u64, bool>, roll: u64, fight188: Option<f32>, alert188: f32 }
/// talk188: quiet seconds a companion keeps after the last bark, per COMP168_SIT row; a fight is over after this long without
/// anybody engaged; the alert is given up after this long (all GUESSED: retail's 0.25-2 s delays alone chain line after line).
const GAP188: [f32; 4] = [12.0, 12.0, 4.0, 5.0];
const FIGHT_OVER188: f32 = 20.0;
const ALERT188: f32 = 4.0;
/// talk188: one alert per fight: a new fight starts when nobody was engaged for FIGHT_OVER188.
fn new_fight188(last: &mut Option<f32>, engaged: bool, t: f32) -> bool {
    if !engaged { return false; }
    let new = last.is_none_or(|l| t - l > FIGHT_OVER188);
    *last = Some(t);
    new
}
thread_local! { static COMP168: RefCell<Comp168> = RefCell::new(Comp168 { fired: -1e9, roll: 0x2545_F491_4F6C_DD1D, ..Default::default() }); }
/// (situation, Global_Delay s, Local_Delay s, ChanceToPlay %) - persona_situations.xtbl VERIFIED.
const COMP168_SIT: [(&str, f32, f32, u64); 4] = [
    ("combat - congratulate player", 2.0, 2.0, 90),
    ("combat - congratulate self", 2.0, 2.0, 80),
    ("threat - alert (group attack)", 0.25, 2.0, 100),
    ("threat - damage received (firearm)", 0.5, 30.0, 100),
];
/// fix168b COMP168: hostile (attacking) mission / police actors of one Actors instance: (id, feet, alive); deaths are kept
/// for the next companions168 call.
pub(crate) fn hostiles168(hostiles: &[(u64, Vec3, bool)]) {
    if !comp168_on() || hostiles.is_empty() { return; }
    COMP168.with(|c| {
        let mut c = c.borrow_mut();
        for (id, pos, alive) in hostiles {
            let was = c.host.insert(*id, *alive);
            if was == Some(true) && !*alive && c.deaths.len() < 32 { c.deaths.push(*pos); }
        }
    });
}
/// fix168b COMP168: one frame. `comps` = (id, script name, preset, feet (riders: the player), in a gunfight, hit this frame);
/// `live` = no cutscene / hold.
pub(crate) fn companions168(dt: f32, listener: Vec3, player_fired: bool, live: bool, comps: &[(u64, String, String, Vec3, bool, bool)]) {
    if !comp168_on() { return; }
    let mut say: Vec<(u64, usize)> = Vec::new();
    COMP168.with(|c| {
        let mut c = c.borrow_mut();
        c.t += dt.clamp(0.0, 0.1);
        if player_fired { c.fired = c.t; }
        let deaths = std::mem::take(&mut c.deaths);
        if !live { return; }
        for d in deaths {
            if let Some(cm) = comps.iter().filter(|x| (x.3 - d).length() < 30.0).min_by(|a, b| (a.3 - d).length().total_cmp(&(b.3 - d).length())) {
                say.push((cm.0, if c.t - c.fired < 1.5 { 0 } else { 1 }));
            }
        }
        let talk188 = crate::mvoice119::talk188();
        if talk188 {
            let t = c.t;
            if new_fight188(&mut c.fight188, comps.iter().any(|x| x.4), t) { c.alert188 = t + ALERT188; }
            if t < c.alert188 && let Some(cm) = comps.iter().find(|x| x.4) { say.push((cm.0, 2)); }
        }
        for cm in comps {
            let was = c.engaged.insert(cm.0, cm.4).unwrap_or(false);
            if cm.4 && !was && !talk188 { say.push((cm.0, 2)); }
            if cm.5 { say.push((cm.0, 3)); }
        }
    });
    for (id, k) in say {
        let Some(cm) = comps.iter().find(|x| x.0 == id) else { continue };
        let (sit, gd, ld, chance) = COMP168_SIT[k];
        let persona = crate::recruit167::persona_of(&cm.2, None, cm.0).unwrap_or_default();
        let cue = crate::voice167::override_for_human(&cm.1, &[sit]).or_else(|| crate::voice167::override_for(&persona, &[sit]));
        let Some(cue) = cue else { continue };
        let d = (cm.3 - listener).length();
        if crate::mvoice119::talk188() && (d > HEAR || !crate::mvoice119::bark_ok188(GAP188[k])) { continue; } // talk188: somebody speaks / too soon: the situation keeps its turn
        let ok = COMP168.with(|c| {
            let mut c = c.borrow_mut();
            let t = c.t;
            if c.global.get(sit).is_some_and(|x| t - x < gd) || c.local.get(&(id, sit)).is_some_and(|x| t - x < ld) { return false; }
            c.global.insert(sit, t);
            c.local.insert((id, sit), t);
            if k == 2 { c.alert188 = -1e9; } // talk188: said
            c.roll ^= c.roll << 13; c.roll ^= c.roll >> 7; c.roll ^= c.roll << 17;
            c.roll % 100 < chance
        });
        log::info!("comp168: {} ({persona}) '{sit}' -> override {cue:?} d {d:.1} m: {}", cm.1, if ok { "plays" } else { "delay / chance" });
        if !ok || cue.is_empty() || d > HEAR { continue; }
        let g = (1.0 - (d - 3.0).max(0.0) / (HEAR - 3.0).max(1.0)).clamp(0.2, 1.0);
        crate::mvoice119::play_companion188(&cue, &cm.1, g);
    }
}

impl Rt {
    fn actors128(&mut self, dt: f32, live: bool, listener: Vec3, actors: &[(u64, String, Vec3, bool, bool)]) {
        let hits: Vec<u64> = HITS128.with(|h| std::mem::take(&mut *h.borrow_mut()));
        let framed = FRAMED128.with(|f| f.replace(false));
        if !live { return; }
        if !framed { // no crowd tick this frame (mission: ambient peds suspended): run the clock, loads, waiting lines here
            self.receive();
            self.live = true;
            self.t += dt.clamp(0.0, 0.1);
        }
        let Some(chars) = self.chars.as_ref() else { return };
        let fresh: Vec<(u64, String)> = actors.iter().filter(|a| !self.peds.contains_key(&a.0)).map(|a| (a.0, persona_of(chars, &a.1, a.0))).collect();
        let t = self.t;
        let mut events: Vec<(u64, Ev)> = Vec::new();
        let mut new_prefixes = Vec::new();
        for (id, preset, pos, alive, aware) in actors {
            if let Some((_, prefix)) = fresh.iter().find(|f| f.0 == *id) {
                let prefix = prefix.clone();
                log::info!("bark128: actor {id} {preset} -> persona '{prefix}'");
                if !prefix.is_empty() { new_prefixes.push(prefix.clone()); }
                self.peds.insert(*id, PedMem { prefix, preset: preset.split('@').next().unwrap_or(preset).to_owned(), dead: !alive, ..Default::default() });
            }
            if let Some(e) = self.peds.get_mut(id) { e.pos = *pos; e.seen = t; }
            let d = (*pos - listener).length();
            let prev = ACT128.with(|m| m.borrow().get(id).copied());
            let (was_alive, was_aware, next) = prev.unwrap_or((*alive, false, 0.0));
            let mut next = next;
            if was_alive && !alive && d < HEAR {
                events.push((*id, Ev::Death));
                // observe - ally killed: the nearest other attacking actor within 20 m (GUESSED radius)
                if let Some(w) = actors.iter().filter(|x| x.0 != *id && x.3 && x.4 && (x.2 - *pos).length() < 20.0).min_by(|a, b| (a.2 - *pos).length().total_cmp(&(b.2 - *pos).length())) { events.push((w.0, Ev::AllyKilled)); }
            }
            if *alive && *aware && d < HEAR {
                if bark178_on() { // gang178: once per man; tried again while no voice was free (up to 3 s)
                    if next >= 0.0 {
                        let start = if next == 0.0 { t } else { next };
                        let team = preset.get(..2).unwrap_or("");
                        let grp = actors.iter().any(|o| o.0 != *id && o.3 && o.1.get(..2).is_some_and(|x| x.eq_ignore_ascii_case(team)) && (o.2 - *pos).length() < 10.0);
                        let ev = if grp { Ev::AlertGrp } else { Ev::Alert };
                        let said = self.say(*id, ev, listener) || self.pending.iter().any(|p| p.id == *id);
                        next = if said || t - start > 3.0 { -1.0 } else { start.max(1e-3) };
                        if said { log::info!("bark178: actor {id} {preset} says {ev:?}"); }
                    }
                } else if !was_aware || t >= next {
                    events.push((*id, Ev::Alert));
                    let r = (self.rand() % 1000) as f32 / 1000.0;
                    next = t + TAUNT128.0 + (TAUNT128.1 - TAUNT128.0) * r;
                }
            }
            if *alive && hits.contains(id) && d < HEAR { events.push((*id, Ev::DamFire)); }
            if !*aware && bark178_on() { next = 0.0; } // gang178: a new fight, a new line
            ACT128.with(|m| { m.borrow_mut().insert(*id, (*alive, *aware, next)); });
        }
        if bark178_on() { // gang178: reload line on the edge
            let now: HashSet<u64> = RELOAD178.with(|r| r.borrow_mut().0.drain(..).collect());
            let fresh: Vec<u64> = RELOAD178.with(|r| now.iter().filter(|i| !r.borrow().1.contains(i)).copied().collect());
            for id in fresh { if actors.iter().any(|a| a.0 == id && a.3 && a.4) { events.push((id, Ev::Reload)); } }
            RELOAD178.with(|r| { let mut r = r.borrow_mut(); r.1.retain(|i| now.contains(i) || !actors.iter().any(|a| a.0 == *i)); r.1.extend(now); });
        }
        for p in new_prefixes {
            if !self.prefetched.insert(p.clone()) { continue; }
            for code in CORE.iter().chain(["COM_RELOAD", "THR_ALERTSOLO", "THR_ALERTGRP", "THR_DAMMEL", "THR_DAMFIRE", "OBS_ALLYKILLED"].iter()) { if let Some(k) = self.resolve_code(&p, code) { self.request(&k); } }
        }
        for (id, ev) in events {
            let ok = self.say(id, ev, listener);
            log::info!("bark128: actor {id} {ev:?} -> {}", if ok { "said" } else { "queued/refused (delay, chance, voices or decode)" });
        }
        if !framed {
            for p in std::mem::take(&mut self.pending) {
                if self.cache.get(&p.key).is_some_and(|v| !v.is_empty()) { self.play(p.id, p.ev, &p.key, listener); } else if self.t < p.until { self.pending.push(p); }
            }
            self.voices_live();
            for &(v, id) in &self.voices {
                if let Some(m) = self.peds.get(&id) { self.out.update(v, VoiceUpdate { position: Some(m.pos + Vec3::Y * 1.6), ..Default::default() }); }
            }
        }
    }
}

impl Rt {
    fn rand(&mut self) -> u64 { self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17; self.rng }

    fn request(&mut self, key: &str) {
        if !self.keys.contains(key) { return; }
        if self.cache.get(key).is_some_and(|v| v.len() >= LINES_PER_KEY) || self.asked.contains(key) { return; }
        self.asked.insert(key.to_owned());
        let _ = self.tx.send(key.to_owned());
    }

    fn receive(&mut self) {
        while let Ok(r) = self.rx.try_recv() {
            match r {
                Res::Tables(ch, keys) => {
                    log::info!("vox19: tables: {} characters with personas, {} voice line keys", ch.len(), keys.len());
                    { // gang128 #79: which combat / threat / taunt codes exist (one line per code family, VERIFIED inventory of the banks)
                        let mut codes: std::collections::BTreeMap<String, usize> = Default::default();
                        for k in &keys { if let Some((_, c)) = k.split_once('_') && ["THR_", "COM_", "TAU_", "OBS_", "FLE_", "COW_"].iter().any(|f| c.starts_with(f)) { *codes.entry(c.to_owned()).or_default() += 1; } }
                        log::info!("bark128: combat codes (code=personas): {}", codes.iter().map(|(c, n)| format!("{c}={n}")).collect::<Vec<_>>().join(" "));
                        let gang: Vec<&String> = keys.iter().filter(|k| k.split_once('_').is_some_and(|(p, c)| is_gang(p) && (c.starts_with("THR_") || c.starts_with("COM_") || c.starts_with("TAU_")))).collect();
                        let mut gp: Vec<&str> = gang.iter().filter_map(|k| k.split_once('_').map(|x| x.0)).collect(); gp.sort_unstable(); gp.dedup();
                        log::info!("bark128: gang personas with THR/COM/TAU lines: {}", gp.join(","));
                    }
                    self.chars = Some(ch); self.keys = keys;
                }
                Res::Clip(k, c) => {
                    self.asked.remove(&k);
                    if let Some(c) = c { self.cache.entry(k.clone()).or_default().push(c); self.used.insert(k, self.t); }
                }
            }
        }
        // bound the decoded cache: drop the least recently used keys
        let total: usize = self.cache.values().map(|v| v.len()).sum();
        if total > MAX_CLIPS {
            let mut ks: Vec<(f32, String)> = self.used.iter().map(|(k, t)| (*t, k.clone())).collect();
            ks.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut n = total;
            for (_, k) in ks { if n <= MAX_CLIPS * 3 / 4 { break; } if let Some(v) = self.cache.remove(&k) { n -= v.len(); } self.used.remove(&k); }
        }
    }

    /// Line key for `code`: the persona's own lines, else its race+gender MID / YNG / POR lines.
    fn resolve_code(&self, prefix: &str, code: &str) -> Option<String> {
        let rg = prefix.get(..2).unwrap_or("WM");
        [prefix.to_owned(), format!("{rg}MID"), format!("{rg}YNG"), format!("{rg}POR")].into_iter().map(|p| format!("{p}_{code}")).find(|k| self.keys.contains(k))
    }

    /// First situation code of `ev` this persona has lines for.
    fn resolve(&self, prefix: &str, ev: Ev) -> Option<String> {
        let s = sit(ev);
        if ev == Ev::WalkBy && is_gang(prefix) {
            // gang members insult the player instead of a neutral walk-by line
            if let Some(k) = ["OBS_PCINSULTG", "OBS_PCINSULT"].iter().find_map(|c| self.keys.contains(&format!("{prefix}_{c}")).then(|| format!("{prefix}_{c}"))) { return Some(k); }
        }
        if matches!(ev, Ev::Chat | Ev::Phone) && is_gang(prefix) {
            let pick = if self.rng % 3 == 0 { "VOC_LAUGHTER" } else { "VOC_MURMUR" };
            if let Some(k) = [pick, "VOC_MURMUR", "VOC_LAUGHTER"].iter().find_map(|c| self.keys.contains(&format!("{prefix}_{c}")).then(|| format!("{prefix}_{c}"))) { return Some(k); }
        }
        s.codes.iter().find_map(|c| self.resolve_code(prefix, c))
    }

    fn voices_live(&mut self) -> usize {
        let out = &self.out;
        self.voices.retain(|(v, _)| out.is_active(*v));
        self.voices.len()
    }

    /// A ped wants to say something: timing, chance, voice limits, then play (or wait for the decode).
    fn say(&mut self, id: u64, ev: Ev, listener: Vec3) -> bool {
        let s = sit(ev);
        let Some(m) = self.peds.get(&id) else { return false };
        if (m.pos - listener).length() > s.range { return false; }
        let code = s.codes[0];
        if self.global.get(code).is_some_and(|t| self.t - t < s.global) { return false; }
        if m.last.get(code).is_some_and(|t| self.t - t < s.local) { return false; }
        if self.voices.iter().any(|(_, p)| *p == id) || self.pending.iter().any(|p| p.id == id) { return false; }
        let prefix = m.prefix.clone();
        let live = self.voices_live();
        if live >= MAX_VOICES || (s.ambient && live >= MAX_AMBIENT_VOICES) { self.dropped += 1; return false; }
        // voice167 #304: a mission persona override (persona_override_persona_start, VERIFIED vk01.lua:413-443 BF_VK1
        // 'threat - damage received (firearm)' -> BFVK1_VK1_ATTACK) replaces this persona's own line for that situation; the
        // cue resolves through the retail voice table (mvoice119), distance gain linear 3 m .. range (GUESSED falloff).
        if let Some(cue) = crate::voice167::override_for(&prefix, sit_names167(ev)) {
            if !crate::mvoice119::quiet188() { return false; } // talk188: not over a mission line
            self.global.insert(code, self.t);
            if let Some(m) = self.peds.get_mut(&id) { m.last.insert(code, self.t); }
            if (self.rand() % 100) as u32 >= s.chance { return false; }
            let d = self.peds.get(&id).map_or(0.0, |m| (m.pos - listener).length());
            let g = (1.0 - (d - 3.0).max(0.0) / (s.range - 3.0).max(1.0)).clamp(0.0, 1.0);
            log::info!("voice167: ped {id} ({prefix}) {ev:?} -> mission override {cue} d {d:.1} m");
            crate::mvoice119::play_at167(&cue, &prefix, g);
            return true;
        }
        let Some(key) = self.resolve(&prefix, ev) else { return false };
        // the roll uses the situation's turn (retail: ChanceToPlay per trigger)
        self.global.insert(code, self.t);
        if let Some(m) = self.peds.get_mut(&id) { m.last.insert(code, self.t); }
        if (self.rand() % 100) as u32 >= s.chance { return false; }
        if self.cache.get(&key).is_some_and(|v| !v.is_empty()) { return self.play(id, ev, &key, listener); }
        self.request(&key);
        self.pending.push(Pending { id, ev, key, until: self.t + 0.6 });
        false
    }

    fn play(&mut self, id: u64, ev: Ev, key: &str, listener: Vec3) -> bool {
        let n = self.cache.get(key).map_or(0, |v| v.len());
        if n == 0 { return false; }
        let i = (self.rand() % n as u64) as usize;
        let Some((clip, gain)) = self.cache.get(key).and_then(|v| v.get(i)).cloned() else { return false };
        self.used.insert(key.to_owned(), self.t);
        if n < LINES_PER_KEY { self.request(key); } // more variety next time
        let Some(m) = self.peds.get(&id) else { return false };
        let pos = m.pos + Vec3::Y * 1.6;
        let range = sit(ev).range;
        let spec = VoiceSpec { pcm: clip.pcm, sample_rate: clip.sample_rate, volume: VOICE_GAIN * gain.clamp(0.2, 2.0), pan: 0.0, position: Some(pos), loop_start: 0, loop_end: None, pitch: 1.0 };
        match self.out.play_ex(spec, VoiceOpts { bus: Bus::Voice, /* scene22: VOC_* banks are XACT Voice category */ min_dist: 3.0, max_dist: range }) {
            Ok(v) => {
                self.voices.push((v, id));
                self.said += 1;
                log::info!("vox19: say {key} ped {id} ({}) {ev:?} d {:.1} m", m.preset, (m.pos - listener).length());
                true
            }
            Err(_) => false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn frame(&mut self, dt: f32, live: bool, player: &crate::player::Player, cam_pos: Vec3, cam_fwd: Vec3, members: &[crate::peds::Member], presets: &[crate::entities::GpuChar], nav: &crate::ped_nav::PedNav, life: &[crate::ped_life::PedEvent]) {
        self.receive();
        let dt = dt.clamp(0.0, 0.1);
        let vv = voice_volume55(); // feedback55
        if (vv - self.vol55).abs() > 1e-3 { log::info!("feedback55 vox: voice bus volume {:.2} -> {vv:.2}", self.vol55); self.vol55 = vv; self.out.set_bus_volume(Bus::Voice, vv); }
        if !live {
            if self.live { for (v, _) in self.voices.drain(..) { self.out.fade_out(v, 0.2); } self.pending.clear(); self.convs.clear(); }
            self.live = false;
            return;
        }
        self.live = true;
        self.t += dt;
        FRAMED128.with(|f| f.set(true)); // gang128: the crowd tick advanced the clock this frame
        if self.chars.is_none() { return; }
        let on_foot = player.active && !player.in_vehicle();
        let listener = if player.active { player.position() } else { cam_pos };
        let ppos = if player.active { player.position() } else { cam_pos }; // audio20: free camera = listener
        let pspeed = if on_foot { player.horizontal_speed() } else { self.last_player.map_or(0.0, |l| Vec3::new(ppos.x - l.x, 0.0, ppos.z - l.z).length() / dt.max(1e-3)) };
        self.last_player = player.active.then_some(ppos);
        let (_ready, aiming) = player.combat_state();
        let fwd = Vec3::new(cam_fwd.x, 0.0, cam_fwd.z).normalize_or_zero();
        // new peds: persona + prefetch of the persona's core lines
        let mut new_prefixes = Vec::new();
        for m in members {
            let first = !self.peds.contains_key(&m.id);
            if first {
                let preset = presets.get(m.preset).map_or("", |c| c.preset.as_str());
                if preset.is_empty() { continue; }
                let Some(chars) = self.chars.as_ref() else { return };
                let prefix = persona_of(chars, preset, m.id);
                log::debug!("vox19: ped {} {preset} -> {prefix}", m.id);
                self.peds.insert(m.id, PedMem { prefix, preset: preset.split('@').next().unwrap_or(preset).to_owned(), dead: m.dead.is_some(), walkby_armed: true, near_armed: true, ..Default::default() });
            }
            let t = self.t;
            let Some(e) = self.peds.get_mut(&m.id) else { continue };
            e.pos = m.walker.pos;
            e.seen = t;
            if (m.walker.pos - listener).length() < PREFETCH && !self.prefetched.contains(&e.prefix) { new_prefixes.push(e.prefix.clone()); }
        }
        for p in new_prefixes {
            if !self.prefetched.insert(p.clone()) { continue; }
            for code in CORE { if let Some(k) = self.resolve_code(&p, code) { self.request(&k); } }
            if is_gang(&p) { for code in ["OBS_PCINSULTG", "THR_ALERTSOLO", "THR_DAMMEL"] { if let Some(k) = self.resolve_code(&p, code) { self.request(&k); } } }
        }
        let melee_near = members.iter().any(|m| m.dead.is_none() && m.react.fighting() && (m.walker.pos - listener).length() < 20.0);
        let coin = self.rand() % 2 == 0;
        let mut events: Vec<(u64, Ev)> = Vec::new();
        for m in members {
            let d = (m.walker.pos - listener).length();
            let Some(e) = self.peds.get_mut(&m.id) else { continue };
            let dead = m.dead.is_some();
            if dead && !e.dead { e.dead = true; if d < HEAR { events.push((m.id, Ev::Death)); } }
            if dead || d > HEAR { continue; }
            let hurt = m.react.clip.is_some_and(|c| !matches!(c, crate::ped_react::Clip::AttackR | crate::ped_react::Clip::AttackL | crate::ped_react::Clip::AttackMR | crate::ped_react::Clip::AttackML /* npc152 */));
            if hurt && !e.hurt { events.push((m.id, if m.react.fighting() { Ev::DamMel } else { Ev::Pain })); }
            e.hurt = hurt;
            let fighting = m.react.fighting();
            if fighting && !e.fighting { events.push((m.id, Ev::Alert)); }
            e.fighting = fighting;
            let fleeing = m.walker.flee_from.is_some() && m.fear > 0.0;
            if fleeing && !e.fleeing && !hurt { events.push((m.id, if coin && !vox55_on() { Ev::Scream } else { Ev::Flee })); }
            e.fleeing = fleeing;
            // audio20: phone call starts (standing Act::Phone or walking with the phone) within 25 m
            let phone = m.life.act == crate::ped_life::Act::Phone || m.life.phone_walk;
            if phone && !e.phone && d < 25.0 && !fighting && !fleeing { events.push((m.id, Ev::Phone)); }
            e.phone = phone;
            if m.frozen { continue; }
            let to = Vec3::new(m.walker.pos.x - ppos.x, 0.0, m.walker.pos.z - ppos.z);
            let hd = to.length();
            if on_foot || !player.active {
                // bumped: the player walks / runs into the ped; sprinting close past startles
                if crate::hit178::bump_on() { /* fix178 BUMP178: lines come from the retail contact rule (peds.rs events) */ } else if hd < 0.85 && pspeed > 0.8 && !fighting { events.push((m.id, Ev::Bump)); } else if hd < 1.6 && pspeed > 4.6 && !fighting { events.push((m.id, Ev::Startled)); }
                // walked past: once per approach (re-armed beyond 8 m)
                // audio20: walk-by within 7 m (was 3.2 m: with sparse crowds nobody ever spoke; GUESSED radius,
                // retail timing 5 s global / 7 s local / 60 % + 2 ambient voices keep it from spamming)
                if hd > 12.0 { e.walkby_armed = true; }
                if hd < 7.0 && e.walkby_armed && !fleeing && !fighting { e.walkby_armed = false; events.push((m.id, Ev::WalkBy)); }
                // a gun drawn and pointed at the ped
                if aiming && hd < 15.0 && hd > 0.5 && fwd.dot(to / hd) > 0.85 && !fighting { events.push((m.id, Ev::Cower)); }
                if melee_near && !fighting && hd < 15.0 { events.push((m.id, Ev::MeleeSeen)); }
            } else {
                // the player's car racing close past the ped
                if hd > 12.0 { e.near_armed = true; }
                if hd < 6.5 && pspeed > 7.0 && e.near_armed { e.near_armed = false; events.push((m.id, Ev::CarNear)); }
            }
        }
        // a man noticing a woman walking close by (observe - female, Short range)
        self.female_t -= dt;
        if self.female_t <= 0.0 {
            self.female_t = 0.5;
            let near: Vec<(u64, Vec3, bool)> = members.iter().filter(|m| m.dead.is_none() && (m.walker.pos - listener).length() < 15.0).filter_map(|m| self.peds.get(&m.id).map(|e| (m.id, m.walker.pos, is_female(&e.prefix)))).collect();
            'f: for a in near.iter().filter(|a| !a.2) {
                for b in near.iter().filter(|b| b.2) {
                    if (a.1 - b.1).length() < 4.0 { events.push((a.0, Ev::Female)); break 'f; }
                }
            }
        }
        // npc19 life / reaction edges (ped_life.rs)
        for e in life {
            use crate::ped_life::PedEventKind as K;
            match e.kind {
                K::Bump => events.push((e.id, Ev::Bump)),
                K::Pain => events.push((e.id, Ev::Pain)),
                K::Flee => events.push((e.id, if coin && !vox55_on() { Ev::Scream } else { Ev::Flee })), // feedback55
                K::Startle => events.push((e.id, Ev::Shout)),
                K::Talk => {
                    if e.other != 0 && (e.pos - listener).length() < 25.0 && !self.convs.iter().any(|c| c.a == e.id || c.b == e.id || c.a == e.other || c.b == e.other) {
                        let left = 2 + (self.rand() % 3) as u8;
                        self.convs.push(Conv { a: e.id, b: e.other, turn: 0, left, next: self.t + 0.5 });
                    }
                }
            }
        }
        for (id, ev) in events {
            let panic = matches!(ev, Ev::Flee | Ev::Scream); // feedback55: VOX55 stats
            if panic { self.panic55[0] += 1; }
            if self.say(id, ev, listener) && panic { self.panic55[1] += 1; }
        }
        // conversations: the next speaker answers 0.4-1.2 s after the last line ended
        let mut convs = std::mem::take(&mut self.convs);
        convs.retain(|c| c.left > 0 && self.peds.get(&c.a).is_some_and(|m| !m.dead && self.t - m.seen < 0.5) && self.peds.get(&c.b).is_some_and(|m| !m.dead && self.t - m.seen < 0.5));
        for c in convs.iter_mut() {
            let talking = self.voices.iter().any(|(_, p)| *p == c.a || *p == c.b) || self.pending.iter().any(|p| p.id == c.a || p.id == c.b);
            if talking { c.next = self.t + 0.4 + (self.rand() % 800) as f32 / 1000.0; continue; }
            if self.t < c.next { continue; }
            let who = if c.turn % 2 == 0 { c.a } else { c.b };
            if c.turn > 0 { self.global.remove("MIS_WALKBY"); if let Some(m) = self.peds.get_mut(&who) { m.last.remove("MIS_WALKBY"); } } // replies follow the first line
            let spoke = self.say(who, Ev::Chat, listener) || self.pending.iter().any(|p| p.id == who);
            if spoke || c.turn > 0 { c.turn += 1; c.left = c.left.saturating_sub(1); }
            if !spoke && c.turn == 0 { c.left = 0; } // the opener was refused (delays / voices): no conversation
            c.next = self.t + 1.0;
        }
        self.convs = convs;
        // decodes that were not ready yet
        for p in std::mem::take(&mut self.pending) {
            if self.cache.get(&p.key).is_some_and(|v| !v.is_empty()) { self.play(p.id, p.ev, &p.key, listener); } else if self.t < p.until { self.pending.push(p); }
        }
        // lines follow their ped
        self.voices_live();
        for &(v, id) in &self.voices {
            if let Some(m) = self.peds.get(&id) { self.out.update(v, VoiceUpdate { position: Some(m.pos + Vec3::Y * 1.6), ..Default::default() }); }
        }
        // footsteps of the nearest walking peds (retail Movement bank, concrete / grass)
        let mut walkers: Vec<(f32, usize)> = members.iter().enumerate().filter(|(_, m)| m.dead.is_none() && m.walker.walking() && !m.frozen).map(|(i, m)| ((m.walker.pos - listener).length(), i)).filter(|(d, _)| *d < STEP_RANGE).collect();
        walkers.sort_by(|a, b| a.0.total_cmp(&b.0));
        walkers.truncate(STEP_PEDS);
        for (_, i) in walkers {
            let m = &members[i];
            let Some(e) = self.peds.get_mut(&m.id) else { continue };
            let speed = m.walker.speed;
            let stride = (0.45 + speed * 0.16).clamp(0.6, 1.5);
            e.step += speed * dt;
            if e.step >= stride {
                e.step -= stride;
                e.left = !e.left;
                let mat = match nav.ground_at(m.walker.pos) { Some(crate::ped_nav::Ground::Yard) => "gs", _ => "co" };
                let gait = if speed > 3.5 { "RUN" } else { "WALK" };
                let side = if e.left { "LEFT" } else { "RIGHT" };
                crate::sfx::play(&format!("PC_{gait}_{side}_{mat}"), Some(m.walker.pos), STEP_GAIN);
                self.steps += 1;
            }
        }
        // forget peds gone for a while
        let t = self.t;
        if self.peds.len() > 200 { self.peds.retain(|_, m| t - m.seen < 5.0); }
        self.stat_t += dt;
        if self.stat_t >= 5.0 {
            self.stat_t = 0.0;
            let mut ps: Vec<&str> = self.peds.values().filter(|m| t - m.seen < 1.0 && !m.prefix.is_empty()).map(|m| m.prefix.as_str()).collect();
            ps.sort_unstable();
            ps.dedup();
            log::info!("feedback55 vox: flee/scream events {} lines {} (total)", self.panic55[0], self.panic55[1]);
            log::info!("vox19: 5s lines {} steps {} dropped {} voices {} cached {} keys, personas [{}]", self.said, self.steps, self.dropped, self.voices.len(), self.cache.len(), ps.join(","));
            self.said = 0;
            self.steps = 0;
            self.dropped = 0;
        }
    }
}

// ---------------- loader thread ----------------

fn loader(dir: std::path::PathBuf, rx: Receiver<String>, tx: Sender<Res>) {
    let t0 = std::time::Instant::now();
    let packs = match sr_formats::vpp::PackSet::open_dir(&dir) { Ok(p) => p, Err(e) => { log::warn!("vox19: packfiles: {e}"); return; } };
    let chars = packs.read("character.xtbl").map(|b| parse_characters(&String::from_utf8_lossy(&b))).unwrap_or_default();
    let mut index: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    for (bi, bank) in BANKS.iter().enumerate() {
        let Ok(b) = packs.read(&format!("{bank}.xsb")) else { log::warn!("vox19: {bank}.xsb missing"); continue };
        let Ok(x) = sr_xact::SoundBank::parse(&b) else { log::warn!("vox19: {bank}.xsb parse failed"); continue };
        for c in x.list_cues() { index.entry(cue_key(&c.name)).or_default().push((bi, c.name.clone())); }
    }
    log::info!("vox19: loader: {} characters, {} line keys from {} voice banks in {:.2} s", chars.len(), index.len(), BANKS.len(), t0.elapsed().as_secs_f32());
    if tx.send(Res::Tables(chars, index.keys().cloned().collect())).is_err() { return; }
    let mut stores: Vec<(usize, stilwater_audio::SoundStore)> = Vec::new();
    let mut sent: HashMap<String, HashSet<usize>> = HashMap::new();
    let mut rng: u64 = 0x2545_F491_4F6C_DD1D ^ std::process::id() as u64;
    while let Ok(key) = rx.recv() {
        let r = (|| -> Option<(SoundClip, f32)> {
            let list = index.get(&key)?;
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            let used = sent.entry(key.clone()).or_default();
            if used.len() >= list.len() { used.clear(); }
            let free: Vec<usize> = (0..list.len()).filter(|i| !used.contains(i)).collect();
            let pick = *free.get((rng % free.len().max(1) as u64) as usize)?;
            used.insert(pick);
            let (bi, cue) = &list[pick];
            if let Some(i) = stores.iter().position(|s| s.0 == *bi) {
                let s = stores.remove(i);
                stores.push(s);
            } else {
                let t = std::time::Instant::now();
                match crate::audio::load_bank(&packs, BANKS[*bi]) {
                    Ok(s) => { log::info!("vox19: bank {} loaded in {:.2} s", BANKS[*bi], t.elapsed().as_secs_f32()); stores.push((*bi, s)); }
                    Err(e) => { log::warn!("vox19: bank {}: {e:#}", BANKS[*bi]); return None; }
                }
                while stores.len() > MAX_BANKS { stores.remove(0); }
            }
            let bank = BANKS[*bi];
            let store = &mut stores.last_mut()?.1;
            let clip = store.load_variant(bank, cue, 0).map_err(|e| log::warn!("vox19: {bank}/{cue}: {e}")).ok()?;
            let gain = store.cue_gain(bank, cue);
            store.clear_cache();
            Some((clip, gain))
        })();
        if tx.send(Res::Clip(key, r)).is_err() { return; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn talk188_one_alert_per_fight() {
        let mut last = None;
        assert!(!new_fight188(&mut last, false, 1.0));
        assert!(new_fight188(&mut last, true, 2.0));
        assert!(!new_fight188(&mut last, false, 3.0));
        assert!(!new_fight188(&mut last, true, 10.0), "the same fight goes on");
        assert!(new_fight188(&mut last, true, 40.0));
    }
    #[test]
    fn keys_and_prefixes() {
        assert_eq!(cue_key("WMMID_MIS_WALKBY_3"), "WMMID_MIS_WALKBY");
        assert_eq!(cue_key("VOC_BF3SS3_LC8DRUGSTART_1"), "BF3SS3_LC8DRUGSTART");
        assert_eq!(cue_key("WMMID_OBS_PCCOMP2_4"), "WMMID_OBS_PCCOMP2");
        assert_eq!(cue_prefix("WM_MID"), "WMMID");
    }
    #[test]
    fn personas_from_character_table() {
        let x = "<Character><Name>PD_X_M_MiddleAge-01</Name><VariantAssociations><Association><Variant>white</Variant><Persona>WM_MID</Persona></Association><Association><Variant>black</Variant><Persona>BM_MID</Persona></Association></VariantAssociations></Character><Character><Name>LC_H_M_Pimp</Name><Personas><Persona>HM_PMP1</Persona><Persona>HM_PMP2</Persona></Personas></Character>";
        let m = parse_characters(x);
        assert_eq!(persona_of(&m, "PD_X_M_MiddleAge-01#black@7", 1), "BMMID");
        assert_eq!(persona_of(&m, "PD_X_M_MiddleAge-01#White", 1), "WMMID");
        assert_eq!(persona_of(&m, "LC_H_M_Pimp", 1), "HMPMP2");
        assert_eq!(persona_of(&m, "PD_X_F_Poor-01#hispanic", 1), "HFMID");
        assert!(is_gang("WMWR2") && !is_gang("WMMID") && is_female("BFYNG"));
    }
}
