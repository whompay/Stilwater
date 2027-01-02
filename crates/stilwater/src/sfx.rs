// SPDX-License-Identifier: Apache-2.0
//! audio12: the game's sound runtime (everything except cutscene soundtracks).
//!
//! One mixer (`stilwater-audio`) for the whole session. A loader thread opens
//! the packfiles, indexes every foley XSB cue (cue name == retail foley name),
//! parses foley.xtbl (bank, 3D MinDist/MaxDist/Vol), foley_engine.xtbl (RPM
//! layers), vehicles.xtbl (per-car engine/start/off/horn/doors),
//! vehicle_horns.xtbl and music.xtbl (SYS_FE_MUSIC), and decodes cues on
//! request (all wave variations, FFmpeg XMA2). The main thread calls
//! [`frame`] once per frame with what is going on, plus edge hooks
//! ([`menu_key`], [`weapon`], [`play`]); everything else (footsteps, engine,
//! tyres, crashes, horn, ambience, menu music) is derived here.
//! STILWATER_AUDIO=0 = no audio at all; STILWATER_SFX=0 = cutscene audio only.

use glam::Vec3;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;
use stilwater_audio::{AudioOutput, AudioOutputConfig, Bus, Listener, SoundClip, VoiceId, VoiceOpts, VoiceSpec, VoiceUpdate};

#[path = "radio.rs"]
pub mod radio; // audio14: retail radio tables + director (adopted from incoming/s13-radio)
#[path = "sfx_mp3_180.rs"]
mod sfx_mp3_180; // play180: SR1 audio player voices
#[path = "sfx_radio.rs"]
mod sfx_radio; // audio14: car radio runtime
#[path = "sfx_amb.rs"]
pub(crate) mod sfx_amb; // amb19: retail amb_<district>.cts world emitters (sound62: pub(crate) for SR2 ambience)
#[path = "sfx_traffic.rs"]
mod sfx_traffic; // audio20: AI traffic engine loops
#[path = "sfx_car230.rs"]
mod sfx_car230; // hud142 SND142 (#230): engine sets for SR2 / unknown cars (SR1 donor + retail SR2 engine)
#[path = "sfx_loops35.rs"]
mod sfx_loops35; // police35: keyed looping 3D voices (police siren)
pub use sfx_loops35::loops35; // police35

#[derive(Clone, Copy, Debug)]
pub struct FoleyParams { pub vol: f32, pub min: f32, pub max: f32 }
impl Default for FoleyParams { fn default() -> Self { Self { vol: 1.0, min: 2.0, max: 40.0 } } }

struct Loaded { clips: Vec<SoundClip>, gain: f32, params: FoleyParams }

#[derive(Clone, Debug, Default)]
pub struct VehFoley { pub engine: String, pub start: String, pub off: String, pub horn: String, pub door_open: String, pub door_close: String, pub radio_switch: String, pub radio_onoff: String /* audio33 */ }

/// (foley cue, [(rpm, volume, rate)])
type EngineLayers = Vec<(String, Vec<(f32, f32, f32)>)>;

#[derive(Default)]
struct Tables {
    engines: HashMap<String, EngineLayers>,
    vehicles: HashMap<String, VehFoley>,
    horns: HashMap<String, String>,
    fe_music: Vec<String>,
}

enum Res { Ready(String, Option<Loaded>), Tables(Tables), Amb(Box<sfx_amb::AmbWorld>) /* amb19 */ }

/// What the game is doing this frame (built by app.rs).
pub struct Ctx {
    pub dt: f32,
    pub cam_pos: Vec3,
    pub cam_right: Vec3,
    /// A frontend screen (title/main/options/pause...) is up.
    pub menu: bool,
    pub pause: bool,
    pub creator: bool,
    pub cinematic: bool,
    pub hour: f32,
    /// Player on foot: (feet, horizontal speed m/s, grounded).
    pub on_foot: Option<(Vec3, f32, bool)>,
    pub car: Option<CarAudio>,
    pub horn: bool,
    /// Options > Audio (0..1).
    pub vol_sfx: f32,
    pub vol_music: f32,
    pub vol_ambience: f32,
    /// audio14: Options "Vehicle Radio On Entry".
    pub radio_on_entry: bool,
    /// audio15: frontend stage name for the log (boot/legal/title/main/.../creator/pause/game).
    pub stage: &'static str,
    /// audio15: the retail SYS_FE_MUSIC playlist belongs here (title/main menu and its
    /// sub-screens before a game starts). False during boot logos (they carry their own
    /// Bink audio), the legal screen, the creator, pause and gameplay.
    pub fe_music: bool,
}

/// audio15: frontend stage name for the audio log.
pub fn fe_stage(booting: bool, screen: crate::frontend::Screen, in_game: bool, cinematic: bool) -> &'static str {
    use crate::frontend::Screen as S;
    if booting { return "boot_logos"; }
    if cinematic { return "cutscene"; }
    match screen {
        S::Legal => "legal",
        S::Title => "title",
        S::Main => "main_menu",
        S::Creator => "creator",
        S::Pause => "pause",
        S::InGame => "game",
        _ if in_game => "pause_sub",
        _ => "menu_sub",
    }
}

/// audio15: retail plays the SYS_FE_MUSIC playlist on the title / main menu and the menu
/// screens reached from it (load, options, extras, credits) before a game is running.
/// Boot logos play their own Bink track; the legal screen, creator, pause and gameplay
/// get no FE playlist (s15-menu_audio; legal/creator silence GUESSED until retail trace).
pub fn fe_music_wanted(booting: bool, screen: crate::frontend::Screen, in_game: bool, cinematic: bool) -> bool {
    use crate::frontend::Screen as S;
    !booting && !cinematic && !in_game && !matches!(screen, S::Legal | S::Creator | S::Pause | S::InGame)
}

/// sr2audio58: STILWATER_MENUMUS58 (default ON, =0 = old). User bug "the main menu music keeps playing
/// after NEW GAME > SAINTS ROW 2": SR2 mode runs app.rs dev_frame and never calls `frame`, so the FE
/// playlist voice was never faded. Retail stops the FE music when a game loads.
pub fn menumus58_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_MENUMUS58").is_ok_and(|v| v.trim() == "0"))
}

/// sr2audio58: fade the FE playlist out now (SR2 load / SR2 frames). Cheap when already silent.
/// audio69 (user c69_2: "I can hear cars driving around in the editor"): SR2 mode never runs `frame`, so the SR1
/// menu world's traffic engine loops / ambience / ped sounds kept playing frozen under the SR2 creator and game.
/// Mute the SR1 world buses (Sfx, Ambient) + ped audio while SR2 runs; `frame` restores the buses every frame.
static SR2_SEEN71: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn ms71() -> u64 { static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new(); T0.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1 }
/// audio71: an SR2 frame ran in the last second (SR2 game + its pause menu / Advanced pages / dialogs).
fn sr2_ui71() -> bool { crate::sr2_audio67::audio71_on() && { let t = SR2_SEEN71.load(std::sync::atomic::Ordering::Relaxed); t != 0 && ms71().saturating_sub(t) < 1000 } }

/// audio71: menu sound by meaning, for frontend paths without a key (mouse hover / click / slider step / tab click).
/// SR2 = retail vint_lib.lua Menu_sound_*: "item" SYS_MENU_CLICK_UD (current row changes), "value" SYS_MENU_CLICK_LR
/// (slider / choice value changes), "tab" SYS_MENU_TRIGGER_LR (horizontal menu), "select" SYS_MENU_SELECT, "back" SYS_MENU_BACK,
/// "open" / "close" SYS_MENU_OPEN / _CLOSE, "confirm" SYS_HUD_CONF_SERIOUS (warning dialog); anything else = a cue name.
/// SR1 (main menu before a game / SR1 game) = the audio12 SR1 cues (SYS_MENU_SCROLL / _LR / _SELECT / _BACK).
pub fn menu_cue71(what: &str) {
    if sr2_ui71() {
        let cue = match what { "item" => "SYS_MENU_CLICK_UD", "value" => "SYS_MENU_CLICK_LR", "tab" => "SYS_MENU_TRIGGER_LR", "select" => "SYS_MENU_SELECT", "back" => "SYS_MENU_BACK", "open" => "SYS_MENU_OPEN", "close" => "SYS_MENU_CLOSE", "confirm" => "SYS_HUD_CONF_SERIOUS", c => c };
        let h = crate::sr2_sfx61::ui71(cue);
        log::info!("audio71: menu {what} -> {cue} #{h}");
        return;
    }
    play_ui(match what { "item" | "value" => "SYS_MENU_SCROLL", "tab" => "SYS_MENU_LR", "select" | "open" => "SYS_MENU_SELECT", "back" | "close" => "SYS_MENU_BACK", "confirm" => "SYS_MENU_SELECT", c => c });
}

pub fn sr2_mute69(why: &str) {
    SR2_SEEN71.store(ms71(), std::sync::atomic::Ordering::Relaxed); // audio71
    if !crate::sr2_audio67::mix69_on() { return; }
    with(|s| {
        // audio70: was set_bus_volume(Sfx/Ambient, 0) = the SHARED mixer buses -> it also muted every SR2 sfx / emitter
        // (sr2_sfx61::app61 sets the same buses one line earlier). Now only this module's own voices are muted.
        s.out.set_world_gain(0.0);
        if !s.paused29 { s.paused29 = true; log::info!("mix69: SR1 world audio muted ({why}): traffic cars {}, amb voices {}", s.traffic_rt.cars.len(), s.amb.len()); }
    });
    crate::ped_audio::set_live(false);
}

pub fn fe_music_off58(why: &str) {
    if !menumus58_on() { return; }
    with(|s| {
        s.music.want = false;
        if crate::mp3player180::on() { s.mp3.frame(&mut s.out, 0.0, true, true); } // play180
        if let Some(v) = s.music.voice.take() { s.out.fade_out(v, 1.0); log::info!("sr2audio58: menu music faded out ({why})"); } // fade length GUESSED (audio15 uses 1.5 s)
    });
}

/// audio15: engine loop gain over the foley_engine.xtbl RPM volume (was 1.4: engine peaked 0.6-0.9
/// over the radio's 0.45 in the s15 live run; retail keeps the radio on top - GUESSED level).
const ENGINE_GAIN: f32 = 1.0; // scene22 (s21-audio_mix): foley_engine.xtbl/XSB volume is the retail gain

/// The car being driven (drive.rs `audio_state`).
#[derive(Clone, Debug, Default)]
pub struct CarAudio { pub name: String, pub pos: Vec3, pub vel: Vec3, pub fwd: Vec3, pub rpm: f32, pub min_rpm: f32, pub throttle: f32, pub handbrake: bool, pub impact: f32, pub wheels_down: usize }

thread_local! { static SFX: RefCell<Option<Sfx>> = const { RefCell::new(None) }; }

pub fn enabled() -> bool { if crate::audio::disabled() { return false; } if std::env::var("STILWATER_SFX").is_ok_and(|v| v == "1") || std::env::args().any(|a| a == "--sfx") { return true; } /* audio13: --sfx */ !crate::audio::disabled() && !std::env::var("STILWATER_SFX").is_ok_and(|v| v == "0") && !std::env::args().any(|a| a == "--flow-test" || a == "--screenshot" || a == "--mission-headless") }

/// Start the runtime (once, main thread). No-op when disabled or without packfiles.
pub fn init(packs_dir: Option<PathBuf>) {
    if !enabled() { log::info!("audio12: game audio disabled"); return; }
    let Some(dir) = packs_dir.or_else(crate::audio::default_packs_dir) else { log::warn!("audio12: no packfiles, no game audio"); return; };
    let (req_tx, req_rx) = channel::<String>();
    let (res_tx, res_rx) = channel::<Res>();
    let dir2 = dir.clone(); // audio14: radio-loader opens its own packs
    if std::thread::Builder::new().name("sfx-loader".into()).spawn(move || loader(dir, req_rx, res_tx)).is_err() { return; }
    let out = AudioOutput::start(AudioOutputConfig { voices: 96, master_volume: 1.0 });
    let s = Sfx::new(out, req_tx, res_rx, Some(dir2));
    SFX.with(|c| *c.borrow_mut() = Some(s));
    log::info!("audio12: game audio runtime started");
}

/// cs140 (#207 diag): a cutscene is playing (gameplay one-shots started now are logged).
static CINE140: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn with<R>(f: impl FnOnce(&mut Sfx) -> R) -> Option<R> { SFX.with(|c| c.borrow_mut().as_mut().map(f)) }

/// One-shot sound by retail foley/cue name at `pos` (None = 2D).
pub fn play(cue: &str, pos: Option<Vec3>, vol: f32) { with(|s| s.play(cue, pos, vol, Bus::Sfx)); }
/// 2D frontend sound.
pub fn play_ui(cue: &str) { with(|s| s.play(cue, None, 1.0, Bus::Ui)); }

/// Frontend key edge (call before/after `Frontend::key`).
pub fn menu_key(k: crate::frontend::MenuKey) {
    use crate::frontend::MenuKey as K;
    if matches!(k, K::Alt | K::StickUp | K::StickDown) { return; } // play180: only the audio players use these
    if sr2_ui71() { // audio71: SR2 game running -> the retail SR2 interface cues (vint_lib.lua Menu_sound_*)
        menu_cue71(match k { K::Up | K::Down => "item", K::Left | K::Right => "value", K::PageLeft | K::PageRight => "tab", K::Accept | K::Start => "select", K::Back | K::Alt | K::StickUp | K::StickDown => "back" });
        return;
    }
    let cue = match k {
        K::Up | K::Down | K::Left | K::Right | K::PageLeft | K::PageRight => "SYS_MENU_SCROLL",
        K::Accept | K::Start => "SYS_MENU_SELECT",
        K::Back | K::Alt | K::StickUp | K::StickDown => "SYS_MENU_BACK",
    };
    play_ui(cue);
}

/// Weapon events from combat.rs: `kind` 0 = fire, 1 = reload, 2 = dry fire, 3 = melee swing.
pub fn weapon(cue: &str, pos: Vec3) { if !cue.is_empty() { play(cue, Some(pos), 1.0); } }

/// Bullet impact on the world (material suffix unknown -> concrete).
pub fn impact(pos: Vec3, rifle: bool) { play(if rifle { "IMP_RF_HIT_co" } else { "IMP_HG_HIT_co" }, Some(pos), 1.0); }

// audio33: retail melee sounds (melee.xtbl ImpactFoleyFlesh per move group, weapons.xtbl Fire_Sound = swing).
/// audio33: STILWATER_AUDIO33=0 = the s32 sounds (punch = bullet-on-concrete IMP_HG_HIT_co, horn on Q, radio on ./,).
pub fn audio33_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_AUDIO33").is_ok_and(|v| v == "0"))
}
/// audio33: flesh-impact cues of a melee weapon's moves (melee.xtbl groups: knife 1hm_a Knife Slash / 1hm_b Knife Stab,
/// bat 2hm + nightstick nstick IMP_WOOD_HIT_FLESH, tire iron IMP_METAL_HIT_FLESH, pimp slap IMP_BITCHSLAP).
pub fn melee_weapon_flesh(name: &str, class_name: &str) -> &'static [&'static str] {
    let n = name.to_ascii_lowercase();
    if n.starts_with("tire") { return &["IMP_METAL_HIT_FLESH"]; }
    if n.contains("slap") { return &["IMP_BITCHSLAP"]; }
    match class_name.to_ascii_lowercase().as_str() {
        "knife" => &["Knife Slash", "Knife Stab"],
        "bat" | "nightstick" => &["IMP_WOOD_HIT_FLESH"],
        _ => &["IMP_FLESH_HIT_FLESH"],
    }
}
/// audio33: one of `cues` (random) at `pos`, after `delay` seconds (0 = now).
pub fn play_one_of(cues: &[&str], pos: Vec3, vol: f32, delay: f32) {
    if cues.is_empty() { return; }
    with(|s| {
        let c = cues[(s.rand() % cues.len() as u64) as usize].to_owned();
        log::info!("audio33: melee sfx {c} at {pos:.1} delay {delay:.2}");
        if delay <= 0.0 { s.play(&c, Some(pos), vol, Bus::Sfx); } else { s.request(&c); s.later33.push((Instant::now() + std::time::Duration::from_secs_f32(delay), c, pos, vol)); }
    });
}

pub fn frame(ctx: &Ctx) { with(|s| s.frame(ctx)); if enabled() { sfx_car230::frame(ctx); /* hud142 SND142 */ } }

/// audio20: AI traffic cars this frame (id, vehicle name, position, velocity, sim rpm, seconds blocked) for their engine loops.
pub fn set_traffic(cars: impl Iterator<Item = (u32, String, Vec3, Vec3, f32, f32)>) { with(|s| s.traffic_rt.cars = cars.map(|(id, name, pos, vel, rpm, blocked)| sfx_traffic::AiCar { id, name, pos, vel, rpm, blocked }).collect()); }

/// audio14: radio station key edge (next = `.`, previous = `,`), only acts in a car.
pub fn radio_key(next: bool) {
    with(|s| {
        // play180: on foot the same keys change the audio player's track (retail CONTROL_DESC_FOOT_NXT_TRK / _PRV_TRK)
        if crate::mp3player180::on() && s.radio.station_name().is_none() { crate::mp3player180::with(|p| if next { p.next(false) } else { p.prev() }); } else { s.radio.key(next) }
    });
}
/// audio14: the tuned station while in a car (for the HUD), None on foot.
#[allow(dead_code)]
pub fn radio_station() -> Option<String> { with(|s| s.radio.station_name()).flatten() }
/// audio33: the station-name HUD line (text, alpha) while it is showing.
pub fn radio_hud33() -> Option<(String, f32)> { if !audio33_on() { return None; } with(|s| s.radio.hud_line()).flatten() }

/// theme189: GUESSED: music.xtbl volume 0.25 -> about as loud as SR1's menu songs.
const SR2_MENU_GAIN189: f32 = 2.2;

struct Music { list: Vec<String>, idx: usize, voice: Option<VoiceId>, want: bool, next: Option<usize>, sr2: bool, songs189: Option<Option<crate::menu_theme189::Songs>> } // theme189

struct EngineState { car: String, layers: Vec<(String, Vec<(f32, f32, f32)>, Option<VoiceId>)>, rpm: f32, started: bool }
struct AmbBed { cue: String, voice: Option<VoiceId> }

struct Sfx {
    out: AudioOutput,
    tx: Sender<String>,
    rx: Receiver<Res>,
    cache: HashMap<String, Loaded>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    queued: Vec<(String, Option<Vec3>, f32, Bus, Instant)>,
    tables: Option<Tables>,
    rng: u64,
    triggered: u64,
    last_log: Instant,
    last_counts: (u64, u64, u64, u64),
    music: Music,
    engine: Option<EngineState>,
    skid: Option<(String, VoiceId)>,
    horn: Option<VoiceId>,
    paused29: bool, // pause29: world audio held while the pause menu freezes the world
    amb: Vec<AmbBed>,
    amb_t: f32,
    step_dist: f32,
    step_left: bool,
    was_grounded: bool,
    air_time: f32,
    last_car: Option<CarAudio>,
    last_play: HashMap<String, Instant>,
    state: String, // audio13: what the game reported last frame (for the 1s log)
    radio: sfx_radio::RadioRt, // audio14
    mp3: sfx_mp3_180::Mp3Rt, // play180
    /// audio14: delayed one-shots (time, cue, at the car) and when the engine loops may start
    later: Vec<(Instant, String, bool)>,
    engine_at: Option<Instant>,
    stage: &'static str, // audio15: last frontend stage (logged on change)
    amb_rt: sfx_amb::AmbRt, // amb19: retail world emitters
    focus: [f32; 3], // scene23: cutscene focused-audio mix (sfx, music, ambient) multipliers, ramped
    traffic_rt: sfx_traffic::TrafficRt, // audio20
    later33: Vec<(Instant, String, Vec3, f32)>, // audio33: delayed positional one-shots (knockdown body fall)
    listener173: Vec3, // fix173 #165 log proof: the ear position of the last frame
}

impl Sfx {
    fn new(out: AudioOutput, tx: Sender<String>, rx: Receiver<Res>, dir: Option<PathBuf>) -> Self {
        let mut s = Self {
            out, tx, rx, cache: HashMap::new(), pending: HashSet::new(), failed: HashSet::new(), queued: Vec::new(), tables: None,
            rng: 0x9E37_79B9_7F4A_7C15 ^ std::process::id() as u64, triggered: 0, last_log: Instant::now(), last_counts: (0, 0, 0, 0),
            music: Music { list: Vec::new(), idx: 0, voice: None, want: false, next: None, sr2: false, songs189: None }, stage: "", engine: None, skid: None, horn: None, paused29: false, amb: Vec::new(), amb_t: 0.0,
            step_dist: 0.0, step_left: false, was_grounded: true, air_time: 0.0, last_car: None, last_play: HashMap::new(), state: String::new(), mp3: sfx_mp3_180::Mp3Rt::new(dir.clone()), radio: sfx_radio::RadioRt::new(dir), later: Vec::new(), engine_at: None,
            amb_rt: sfx_amb::AmbRt::default(), // amb19
            focus: [1.0; 3], // scene23
            traffic_rt: sfx_traffic::TrafficRt::default(), // audio20
            later33: Vec::new(), // audio33
            listener173: Vec3::ZERO, // fix173
        };
        // Preload what the first minutes need (menu, footsteps, guns).
        for c in ["SYS_MENU_SCROLL", "SYS_MENU_SELECT", "SYS_MENU_BACK", "SYS_MENU_LR", "SYS_MENU_YES", "SYS_MENU_NO", "SYS_MENU_OKAY", "SYS_STORE_PURCHASE", "SYS_STORE_NO_PURCHASE", "SYS_ERROR_BEEP", "PC_WALK_LEFT_co", "PC_WALK_RIGHT_co", "PC_RUN_LEFT_co", "PC_RUN_RIGHT_co", "PC_JUMP_co", "PC_LAND_co", "IMP CAR LITE", "IMP CAR HARD", "SKID_co", "CAR_DOOR_OPEN", "CAR_DOOR_CLOSE"] {
            s.request(c);
        }
        // fix173 EXPSND173 (#165): the retail explosion cues are preloaded too. Before, the first blast requested its
        // 'Other InMemory' cue at the moment it happened; a 3D one-shot only waits 0.35 s for its decode (receive()),
        // so the first explosion of a session (and any one whose decode took longer) was silent.
        if expsnd173_on() && expsnd130_on() {
            for c in EXP_CUES173 { s.request(c); }
            log::info!("expsnd173: preloading {} retail explosion cues", EXP_CUES173.len());
        }
        s
    }

    fn rand(&mut self) -> u64 { self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17; self.rng }

    fn request(&mut self, cue: &str) {
        let k = cue.to_ascii_uppercase();
        if self.cache.contains_key(&k) || self.pending.contains(&k) || self.failed.contains(&k) { return; }
        self.pending.insert(k.clone());
        let _ = self.tx.send(k);
    }

    fn ready(&self, cue: &str) -> Option<&Loaded> { self.cache.get(&cue.to_ascii_uppercase()) }

    fn spec(&mut self, cue: &str, pos: Option<Vec3>, vol: f32, looping: bool) -> Option<(VoiceSpec, VoiceOpts)> {
        let k = cue.to_ascii_uppercase();
        let n = self.cache.get(&k)?.clips.len();
        if n == 0 { return None; }
        let i = (self.rand() % n as u64) as usize;
        let l = self.cache.get(&k)?;
        let c = &l.clips[i];
        let loop_end = if looping { Some(c.loop_end.unwrap_or(c.pcm.len() / 2)) } else { None };
        let loop_start = if looping { c.loop_start.min(loop_end.unwrap_or(0).saturating_sub(1)) } else { 0 };
        let spec = VoiceSpec { pcm: c.pcm.clone(), sample_rate: c.sample_rate, volume: vol * l.gain * l.params.vol, pan: 0.0, position: pos, loop_start, loop_end, pitch: 1.0 };
        Some((spec, VoiceOpts { bus: Bus::Sfx, min_dist: l.params.min, max_dist: l.params.max }))
    }

    fn start(&mut self, cue: &str, pos: Option<Vec3>, vol: f32, bus: Bus, looping: bool) -> Option<VoiceId> {
        self.request(cue);
        let (spec, mut opts) = self.spec(cue, pos, vol, looping)?;
        opts.bus = bus;
        if pos.is_none() { opts.max_dist = 0.0; }
        let id = self.out.play_ex(spec, opts).ok()?;
        self.triggered += 1;
        log::debug!("audio12: play {cue} {pos:?} vol {vol:.2} bus {bus:?}");
        if CINE140.load(std::sync::atomic::Ordering::Relaxed) { log::info!("cs140 sfx in cutscene: {cue} pos {pos:.1?} vol {vol:.2} bus {bus:?}"); } // cs140 #207 diag
        Some(id)
    }

    fn play(&mut self, cue: &str, pos: Option<Vec3>, vol: f32, bus: Bus) {
        // retrigger guard (dry fire / crash contacts repeat every frame)
        let gap = if cue.contains("DRY") { 0.3 } else if cue.starts_with("IMP CAR") { 0.4 } else { 0.035 };
        let now = Instant::now();
        if self.last_play.get(cue).is_some_and(|t| now.duration_since(*t).as_secs_f32() < gap) { return; }
        self.last_play.insert(cue.to_owned(), now);
        if self.ready(cue).is_some() { let _ = self.start(cue, pos, vol, bus, false); } else {
            self.request(cue);
            if !self.failed.contains(&cue.to_ascii_uppercase()) && self.queued.len() < 32 { self.queued.push((cue.to_owned(), pos, vol, bus, Instant::now())); }
        }
    }

    fn receive(&mut self) {
        while let Ok(r) = self.rx.try_recv() {
            match r {
                Res::Amb(w) => { log::info!("amb19: {} retail ambients, {} negative regions", w.ambients.len(), w.negatives.len()); self.amb_rt.set_world(*w); } // amb19
                Res::Tables(t) => {
                    log::info!("audio12: tables: {} engines, {} vehicles, {} horns, fe music {}", t.engines.len(), t.vehicles.len(), t.horns.len(), t.fe_music.len());
                    self.music.list = t.fe_music.clone();
                    // audio15: retail SYS_FE_MUSIC Play_Order=Random (music.xtbl): random first track, prefetched now
                    if !self.music.list.is_empty() {
                        self.music.idx = (self.rand() % self.music.list.len() as u64) as usize;
                        let first = self.music.list[self.music.idx].clone();
                        self.request(&first);
                    }
                    self.tables = Some(t);
                }
                Res::Ready(k, l) => {
                    self.pending.remove(&k);
                    match l { Some(l) => { self.cache.insert(k, l); } None => { self.failed.insert(k); } }
                }
            }
        }
        // Deferred one-shots (UI may wait for the first decode; 3D sounds only briefly).
        let q = std::mem::take(&mut self.queued);
        for (cue, pos, vol, bus, t) in q {
            let k = cue.to_ascii_uppercase();
            let age = t.elapsed().as_secs_f32();
            if self.cache.contains_key(&k) {
                if age < if bus == Bus::Ui { 1.0 } else { 0.35 } { let _ = self.start(&cue, pos, vol, bus, false); if k.contains("_EXP") { log::info!("expsnd173: {cue} played late ({:.2} s after the blast, decode wait)", age); } } // fix173
                else if k.contains("_EXP") { log::info!("expsnd173: {cue} DROPPED (decoded {:.2} s after the blast, > 0.35 s)", age); } // fix173 #165 diag
            } else if !self.failed.contains(&k) && age < 2.0 { self.queued.push((cue, pos, vol, bus, t)); }
            else if k.contains("_EXP") { log::info!("expsnd173: {cue} DROPPED (failed {} / not decoded in 2 s)", self.failed.contains(&k)); } // fix173 #165 diag
        }
    }

    fn frame(&mut self, c: &Ctx) {
        CINE140.store(c.cinematic, std::sync::atomic::Ordering::Relaxed); // cs140 #207 diag
        self.receive();
        if !self.later33.is_empty() { // audio33
            let now = Instant::now();
            let (due, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.later33).into_iter().partition(|l| l.0 <= now);
            self.later33 = keep;
            for (_, c, p, v) in due { self.play(&c, Some(p), v, Bus::Sfx); }
        }
        // listener: at the player / car (retail foley distances are short, e.g. footsteps 0.5..5 m), panned by the camera
        let ear = c.car.as_ref().map(|v| v.pos + Vec3::Y).or(c.on_foot.map(|f| f.0 + Vec3::Y * 1.6)).filter(|_| !c.menu && !c.creator && !c.cinematic).unwrap_or(c.cam_pos);
        self.out.set_listener(Listener { position: ear, right: c.cam_right });
        self.listener173 = ear; // fix173
        // scene23: retail focused_audio.xtbl Focus_Cutscenes_NoAMB (VERIFIED table: SFX/Voice/Music 0.3, Ambient 0) while a
        // cutscene plays; NoFocus (1) otherwise. Cutscene dialogue stems play on their own output (audio_cs.rs), not ducked.
        // Ramp 0.5 s GUESSED (no retail focus fade time found). STILWATER_CS_FOCUS=0 off.
        let want = if c.cinematic && !c.creator && focus_on() { [0.3, 0.3, 0.0] } else { [1.0; 3] };
        let step = (c.dt / 0.5).clamp(0.0, 1.0);
        for (f, w) in self.focus.iter_mut().zip(want) { *f += (w - *f).clamp(-step, step); }
        // pause29 (user item B, codex cx5_s29_pause_freeze): retail pause freezes world audio. While app.rs freezes the
        // world the gameplay buses (sfx, ambient, ped voice) are silent and the car / foot / ambience / traffic voices are
        // HELD (not stopped: no engine-off / door sounds, engine + skid + horn loops come back as they were on resume).
        // UI clicks stay audible; no pause music (retail). STILWATER_PAUSE_WORLD=0 = old.
        let frozen = c.pause && crate::app::world_paused();
        if frozen != self.paused29 {
            self.paused29 = frozen;
            // play141 #203d PAUSESND141 (default on, =0 old): retail foley SYS_MENU_PAUSE / SYS_MENU_UNPAUSE (foley.xtbl 'Other InMemory',
            // VERIFIED names; played on the pause toggle = GUESSED use). No retail pause-menu music found (foley / audio_banks).
            if std::env::var("STILWATER_PAUSESND141").map_or(true, |v| v.trim() != "0") { self.play(if frozen { "SYS_MENU_PAUSE" } else { "SYS_MENU_UNPAUSE" }, None, 1.0, Bus::Ui); log::info!("pausesnd141: {}", if frozen { "SYS_MENU_PAUSE" } else { "SYS_MENU_UNPAUSE" }); }
            log::info!("pause29 audio: world {} (engine layers live {}, skid {}, horn {}, amb voices {})", if frozen { "PAUSED: sfx/ambient buses 0 (ped voices off, radio muted), world voices held" } else { "RESUMED: buses restored, voices continue" },
                self.engine.as_ref().map_or(0, |e| e.layers.iter().filter(|l| l.2.is_some()).count()), self.skid.is_some(), self.horn.is_some(), self.amb.len());
        }
        if frozen {
            for b in [Bus::Sfx, Bus::Ambient] { self.out.set_bus_volume(b, 0.0); }
            self.out.set_bus_volume(Bus::Ui, c.vol_sfx);
            self.music_frame(c);
            crate::ped_audio::set_live(false);
            let audible = false;
            let in_car = c.car.is_some();
            if crate::mp3player180::on() { self.out.set_bus_volume(Bus::Music, c.vol_music); self.mp3.frame(&mut self.out, c.dt, false, false); } // play180: the player goes on in the pause menu (VERIFIED: it only pauses with an option)
            if let Some(f) = self.radio.frame(&mut self.out, 0.0, in_car, audible, c.radio_on_entry, c.vol_music) { self.play(&f, None, 0.8, Bus::Sfx); }
            self.stats();
            return;
        }
        self.out.set_world_gain(1.0); // audio70: undo sr2_mute69 (SR1 world back)
        self.out.set_bus_volume(Bus::Sfx, c.vol_sfx * self.focus[0]);
        self.out.set_bus_volume(Bus::Ui, c.vol_sfx);
        self.out.set_bus_volume(Bus::Music, c.vol_music * self.focus[1]);
        self.out.set_bus_volume(Bus::Ambient, c.vol_ambience * self.focus[2]);
        self.music_frame(c);
        let live = !c.menu && !c.creator && !c.cinematic;
        crate::ped_audio::set_live(live && !c.pause); // vox19: ped voices only in live gameplay; audio20: also under the free camera (--no-menu start: listener = camera)
        self.foot_frame(c, live);
        self.car_frame(c, live);
        // audio14: car radio (muted in menus/pause, stopped in cutscenes/creator)
        let in_car = (c.car.is_some() || bike_radio124()) && !c.cinematic && !c.creator; // bike124: + riding a motorbike
        let audible = !c.menu && !c.pause && !c.cinematic && !c.creator;
        if let Some(v) = c.car.as_ref() { // audio33: this car's RadioSwitch / RadioOnOff foley
            let f = self.tables.as_ref().and_then(|t| sfx_car230::resolve_cached(t, &v.name)).map(|f| (f.radio_switch.clone(), f.radio_onoff.clone())).unwrap_or_default(); // hud142 SND142
            if self.radio.a33.car_foley != f { self.radio.a33.car_foley = f; }
        }
        if let Some(f) = self.radio.frame(&mut self.out, c.dt, in_car, audible, c.radio_on_entry, c.vol_music) { self.play(&f, None, 0.8, Bus::Sfx); }
        if crate::mp3player180::on() { // play180: held while the car radio is on (one of the retail pause-counter users, which way round GUESSED) and in cutscenes
            let radio_on = in_car && self.radio.station_name().is_some_and(|s| !s.eq_ignore_ascii_case("OFF"));
            self.mp3.frame(&mut self.out, c.dt, radio_on || c.cinematic || c.creator, matches!(c.stage, "boot_logos" | "legal" | "title" | "main_menu" | "menu_sub"));
        }
        self.ambient_frame(c, live);
        self.amb_frame(ear, c.hour, c.dt, live && !c.pause); // amb19: retail positioned emitters
        self.traffic_frame(ear, c.dt, live && !c.pause); // audio20: AI traffic engines
        // audio13: game state seen by the audio runtime (diagnoses "silent" live runs)
        self.state = format!("stage={} fe_music={} menu={} pause={} creator={} cine={} foot={:?} car={:?} vol sfx/mus/amb {:.2}/{:.2}/{:.2}", c.stage, c.fe_music, c.menu, c.pause, c.creator, c.cinematic,
            c.on_foot.map(|f| ((f.1 * 10.0).round() / 10.0, f.2)), c.car.as_ref().map(|v| (v.name.clone(), v.rpm.round())), c.vol_sfx, c.vol_music, c.vol_ambience);
        self.stats();
    }

    // ---- menu music: SYS_FE_MUSIC (Music Other), 11 tracks in order ----
    fn music_frame(&mut self, c: &Ctx) {
        // audio15: user bug "boot + creator play the main-menu music": the playlist now runs only
        // where app.rs says the FE music belongs (Ctx::fe_music), never during logos/creator.
        let want = c.fe_music;
        if c.stage != self.stage {
            log::info!("audio15: stage {} -> {} fe_music={want}", self.stage, c.stage);
            self.stage = c.stage;
        }
        if want != self.music.want {
            self.music.want = want;
            if !want { if let Some(v) = self.music.voice.take() { self.out.fade_out(v, 1.5); } }
        }
        let sr2 = crate::menu_theme189::on(); // theme189: the theme's own songs
        if sr2 != self.music.sr2 {
            self.music.sr2 = sr2;
            if let Some(v) = self.music.voice.take() { self.out.fade_out(v, 1.0); }
        }
        if want && sr2 && self.music_sr2_189() { return; }
        if !want || self.music.list.is_empty() { return; }
        if let Some(v) = self.music.voice { if self.out.is_active(v) { return; } self.music.voice = None; self.music.idx = self.music.next.take().unwrap_or((self.music.idx + 1) % self.music.list.len()); }
        let cue = self.music.list[self.music.idx].clone();
        self.request(&cue);
        if self.ready(&cue).is_some() {
            // audio15: move the decoded track into the voice (no 40 MB copy on the main thread, no cache growth)
            self.music.voice = self.cache.remove(&cue.to_ascii_uppercase()).and_then(|l| {
                let vol = 0.8 * l.gain * l.params.vol;
                let c = l.clips.into_iter().next()?;
                log::info!("theme189: SR1 menu song level {:.3}", vol * (c.pcm.iter().step_by(64).map(|&v| (f64::from(v) / 32768.0).powi(2)).sum::<f64>() / (c.pcm.len() / 64).max(1) as f64).sqrt() as f32);
                let spec = VoiceSpec { pcm: c.pcm, sample_rate: c.sample_rate, volume: vol, pan: 0.0, position: None, loop_start: 0, loop_end: None, pitch: 1.0 };
                self.out.play_ex(spec, VoiceOpts { bus: Bus::Music, min_dist: 0.0, max_dist: 0.0 }).ok()
            });
            if self.music.voice.is_some() { self.triggered += 1; }
            log::info!("audio12: menu music track {} {cue} -> {:?}", self.music.idx, self.music.voice);
            // prefetch the next track (audio15: random, never the same one twice in a row)
            let n = self.music.list.len();
            let ni = if n > 1 { (self.music.idx + 1 + (self.rand() % (n as u64 - 1)) as usize) % n } else { 0 };
            self.music.next = Some(ni);
            let next = self.music.list[ni].clone();
            self.request(&next);
        }
    }

    /// theme189: SR2's SYS_FE_MUSIC. False = it cannot be played (then SR1's list goes on).
    fn music_sr2_189(&mut self) -> bool {
        let r = self.rand();
        let Some(songs) = self.music.songs189.get_or_insert_with(crate::menu_theme189::Songs::open) else { return false };
        if songs.broken() { return false; }
        if let Some(v) = self.music.voice { if self.out.is_active(v) { return true; } self.music.voice = None; }
        if let Some((name, c)) = songs.next(r) {
            let volume = (songs.volume * SR2_MENU_GAIN189).min(1.0);
            let rms = (c.pcm.iter().step_by(64).map(|&v| (f64::from(v) / 32768.0).powi(2)).sum::<f64>() / (c.pcm.len() / 64).max(1) as f64).sqrt();
            let spec = VoiceSpec { pcm: c.pcm, sample_rate: c.sample_rate, volume, pan: 0.0, position: None, loop_start: 0, loop_end: None, pitch: 1.0 };
            self.music.voice = self.out.play_ex(spec, VoiceOpts { bus: Bus::Music, min_dist: 0.0, max_dist: 0.0 }).ok();
            log::info!("theme189: menu song {name} -> {:?}, volume {volume:.2}, level {:.3}", self.music.voice, rms as f32 * volume);
        }
        true
    }

    // ---- footsteps / jump / land (Movement bank) ----
    fn foot_frame(&mut self, c: &Ctx, live: bool) {
        let Some((feet, speed, grounded)) = c.on_foot.filter(|_| live) else { self.step_dist = 0.0; self.was_grounded = true; return; };
        if !grounded { self.air_time += c.dt; } else {
            if !self.was_grounded && self.air_time > 0.35 { self.play("PC_LAND_co", Some(feet), 1.0, Bus::Sfx); self.step_dist = 0.0; }
            self.air_time = 0.0;
        }
        if self.was_grounded && !grounded && speed > 0.0 { /* jump detection is done on land; a jump start cue: */ }
        self.was_grounded = grounded;
        // foot115 (#20): footsteps on the player's locomotion clip foot strikes (movement.rs), not a distance timer.
        if crate::movement::foot115_on() {
            if let Some(steps) = crate::movement::take_steps115() {
                self.step_dist = 0.0;
                if !grounded { return; }
                for (left, gait) in steps {
                    self.step_left = left;
                    let cue = format!("PC_{gait}_{}_co", if left { "LEFT" } else { "RIGHT" });
                    self.play(&cue, Some(feet), 1.0, Bus::Sfx);
                    note_step115(speed);
                }
                return;
            }
        }
        if !grounded || speed < 0.4 { self.step_dist = self.step_dist.min(0.3); return; }
        // stride (GUESSED from retail walk/run cycles): ~0.7 m walking, ~1.3 m sprinting
        let stride = (0.45 + speed * 0.16).clamp(0.6, 1.5);
        self.step_dist += speed * c.dt;
        if self.step_dist >= stride {
            self.step_dist -= stride;
            self.step_left = !self.step_left;
            let gait = if speed > 4.2 { "RUN" } else { "WALK" };
            let side = if self.step_left { "LEFT" } else { "RIGHT" };
            let cue = format!("PC_{gait}_{side}_co");
            self.play(&cue, Some(feet), 1.0, Bus::Sfx);
            note_step115(speed);
        }
    }

    // ---- driving: engine layers by RPM, start/off, tyres, crashes, horn ----
    fn car_frame(&mut self, c: &Ctx, live: bool) {
        let car = c.car.as_ref().filter(|_| live);
        let name = car.map(|v| v.name.to_ascii_lowercase());
        let foley = name.as_ref().and_then(|n| self.tables.as_ref().and_then(|t| sfx_car230::resolve_cached(t, n))); // hud142 SND142: + SR2 / unknown cars
        // enter / exit edges
        if self.engine.as_ref().map(|e| &e.car) != name.as_ref() {
            if let Some(e) = self.engine.take() {
                for (_, _, v) in &e.layers { if let Some(v) = v { self.out.fade_out(*v, 0.25); } }
                let off = self.tables.as_ref().and_then(|t| sfx_car230::resolve_cached(t, &e.car)).filter(|_| sfx_car230::sr1_start(&e.car)).map(|f| f.off.clone()).unwrap_or_default(); // hud142 SND142
                let at = self.last_car.as_ref().map(|l| l.pos);
                if !off.is_empty() { self.play(&off, at, 1.0, Bus::Sfx); }
                let close = self.tables.as_ref().and_then(|t| sfx_car230::resolve_cached(t, &e.car)).map(|f| f.door_close.clone()).filter(|c| !c.is_empty()).unwrap_or_else(|| "CAR_DOOR_CLOSE".into()); // audio14: the car's own door
                self.play(&close, at, 1.0, Bus::Sfx);
            }
            if let Some(h) = self.horn.take() { self.out.stop(h); }
            self.later.clear(); // audio14
            if let Some((_, s)) = self.skid.take() { self.out.fade_out(s, 0.1); }
            if let (Some(n), Some(v)) = (name.clone(), car) {
                let f = foley.clone().unwrap_or_default();
                let layers = self.tables.as_ref().and_then(|t| t.engines.get(&f.engine.to_ascii_uppercase()).cloned()).unwrap_or_default();
                for (cue, _) in &layers { self.request(cue); }
                // audio14: door open -> door close -> engine start (crank), then the RPM loops (GUESSED timing of the get-in clip)
                let (open, close) = (if f.door_open.is_empty() { "CAR_DOOR_OPEN".to_owned() } else { f.door_open.clone() }, if f.door_close.is_empty() { "CAR_DOOR_CLOSE".to_owned() } else { f.door_close.clone() });
                self.play(&open, Some(v.pos), 1.0, Bus::Sfx);
                self.request(&close);
                if !f.start.is_empty() { self.request(&f.start); }
                let now = Instant::now();
                self.later.push((now + std::time::Duration::from_millis(850), close, true));
                if !f.start.is_empty() { self.later.push((now + std::time::Duration::from_millis(1100), f.start.clone(), true)); }
                self.engine_at = Some(now + std::time::Duration::from_millis(1700));
                log::info!("audio12: car {n}: engine {} ({} layers), start {}, horn {}", f.engine, layers.len(), f.start, f.horn);
                self.engine = Some(EngineState { car: n, layers: layers.into_iter().map(|(a, b)| (a, b, None)).collect(), rpm: v.min_rpm.max(800.0), started: false });
            }
        }
        let Some(v) = car else { self.last_car = None; return; };
        // engine: audible RPM = sim RPM, revved up by throttle when the wheels can't follow (GUESSED blend)
        let speed = v.vel.length();
        if let Some(e) = self.engine.as_mut() {
            let idle = v.min_rpm.max(700.0);
            let target = v.rpm.max(idle + v.throttle.abs() * 2200.0 * (1.0 - (speed / 12.0).min(1.0)));
            let k = (c.dt * if target > e.rpm { 6.0 } else { 3.0 }).min(1.0);
            e.rpm += (target - e.rpm) * k;
            e.started = true;
        }
        let rpm = self.engine.as_ref().map_or(0.0, |e| e.rpm);
        let mut starts: Vec<(usize, String)> = Vec::new();
        if let Some(e) = self.engine.as_mut() {
            let g142 = sfx_car230::sr1_gain(&e.car); // hud142 SND142: 0 while the retail SR2 engine owns this ride
            for (i, (cue, table, voice)) in e.layers.iter_mut().enumerate() {
                let (vol, rate) = interp(table, rpm);
                match voice {
                    Some(id) => self.out.update(*id, VoiceUpdate { volume: Some(vol * ENGINE_GAIN * g142), pitch: Some((1.0 + rate).max(0.3)), position: Some(v.pos) }),
                    None => starts.push((i, cue.clone())),
                }
            }
        }
        if self.engine_at.is_some_and(|t| Instant::now() < t) { starts.clear(); }
        // audio14: due delayed one-shots (door close / engine start) at the car
        let now = Instant::now();
        let due: Vec<(Instant, String, bool)> = { let (d, k): (Vec<_>, Vec<_>) = std::mem::take(&mut self.later).into_iter().partition(|l| l.0 <= now); self.later = k; d };
        for (_, cue, _) in due {
            if foley.as_ref().is_some_and(|f| !f.start.is_empty() && f.start == cue) && name.as_ref().is_some_and(|n| !sfx_car230::sr1_start(n)) { continue; } // hud142 SND142: SR2 engine plays its own start
            self.play(&cue, Some(v.pos), 1.0, Bus::Sfx);
        }
        for (i, cue) in starts {
            if self.ready(&cue).is_some() {
                let (vol, rate) = self.engine.as_ref().map(|e| interp(&e.layers[i].1, rpm)).unwrap_or((0.0, 0.0));
                let g142 = self.engine.as_ref().map_or(1.0, |e| sfx_car230::sr1_gain(&e.car)); // hud142 SND142
                let id = self.start(&cue, Some(v.pos), vol * ENGINE_GAIN * g142, Bus::Sfx, true);
                if let Some(id) = id { self.out.update(id, VoiceUpdate { pitch: Some((1.0 + rate).max(0.3)), ..Default::default() }); }
                if let Some(e) = self.engine.as_mut() { e.layers[i].2 = id; }
            }
        }
        // tyres: skid loop on lateral slip / handbrake (SKID_co, retail Vol 0.7 at 5..25 m)
        let lateral = (v.vel - v.fwd * v.vel.dot(v.fwd)).length();
        let skidding = v.wheels_down >= 2 && speed > 4.0 && (lateral > 3.5 || (v.handbrake && speed > 6.0));
        match (&self.skid, skidding) {
            (None, true) => { if let Some(id) = self.start("SKID_co", Some(v.pos), 1.0, Bus::Sfx, true) { self.skid = Some(("SKID_co".into(), id)); } }
            (Some((_, id)), true) => self.out.update(*id, VoiceUpdate { volume: Some(((lateral.max(if v.handbrake { 5.0 } else { 0.0 }) - 2.0) / 6.0).clamp(0.3, 1.0)), position: Some(v.pos), ..Default::default() }),
            (Some((_, id)), false) => { self.out.fade_out(*id, 0.15); self.skid = None; }
            (None, false) => {}
        }
        // crashes (vehicle_defaults: Low_Impact IMP CAR LITE / High_Impact IMP CAR HARD)
        if v.impact > 3.0 {
            let hard = v.impact > 9.0;
            self.play(if hard { "IMP CAR HARD" } else { "IMP CAR LITE" }, Some(v.pos), (v.impact / 12.0).clamp(0.4, 1.0), Bus::Sfx);
        }
        // horn (vehicles.xtbl Horn -> vehicle_horns.xtbl HornLoop), held = looping
        let horn_cue = foley.as_ref().and_then(|f| self.tables.as_ref().and_then(|t| t.horns.get(&f.horn.to_ascii_lowercase()).cloned())).unwrap_or_else(|| "CAR_OLD_HORN_1".into());
        self.request(&horn_cue);
        match (self.horn, c.horn) {
            (None, true) => self.horn = self.start(&horn_cue, Some(v.pos), 1.0, Bus::Sfx, true),
            (Some(id), true) => self.out.update(id, VoiceUpdate { position: Some(v.pos), ..Default::default() }),
            (Some(id), false) => { self.out.stop(id); self.horn = None; }
            (None, false) => {}
        }
        self.last_car = Some(v.clone());
    }

    // ---- city ambience: 2D beds (GUESSED: retail places emitters from zone data) ----
    fn ambient_frame(&mut self, c: &Ctx, live: bool) {
        let night = !(6.0..20.0).contains(&c.hour);
        // audio15: creator = retail plastic-surgeon room tone (amb_saintsrow.cts amb_saintsrow_plasticsurgery ->
        // AMB_INT_ROOM_SMALL_2, emitter vol 0.2; s15-creator_audio_ref), no music.
        let wanted: Vec<&str> = if c.creator && !c.cinematic { vec!["AMB_INT_ROOM_SMALL_2"] } else if !live || c.on_foot.is_none() && c.car.is_none() { Vec::new() } else if self.amb_rt.loaded { Vec::new() /* amb19: retail walla/overhead emitters replace the guessed 2D bed */ } else if night { vec!["AMB_EXT_CRICKETS_1", "AMB_EXT_WALLA_QUIET_LOW"] } else { vec!["AMB_EXT_WALLA_CITY1_1"] };
        // stop beds no longer wanted
        let mut keep = Vec::new();
        for b in std::mem::take(&mut self.amb) {
            if wanted.contains(&b.cue.as_str()) { keep.push(b); } else if let Some(v) = b.voice { self.out.fade_out(v, 2.0); }
        }
        self.amb = keep;
        for w in wanted {
            if !self.amb.iter().any(|b| b.cue == w) { self.amb.push(AmbBed { cue: w.to_owned(), voice: None }); }
        }
        for i in 0..self.amb.len() {
            if self.amb[i].voice.is_none() {
                let cue = self.amb[i].cue.clone();
                let vol = if cue == "AMB_INT_ROOM_SMALL_2" { 0.2 } else { 0.45 }; // audio15: retail emitter volume
                self.amb[i].voice = self.start(&cue, None, vol, Bus::Ambient, true);
                if self.amb[i].voice.is_some() { log::info!("audio15: ambient bed {cue} vol {vol}"); self.amb_rt.bed_sent = -1.0; /* amb19 */ }
            }
        }
        // occasional birds by day / dogs at night, placed around the listener
        // amb19: the 2D city bed ducks inside retail negative regions (church / store interiors)
        if self.amb_rt.loaded && (self.amb_rt.neg_scale - self.amb_rt.bed_sent).abs() > 0.01 {
            self.amb_rt.bed_sent = self.amb_rt.neg_scale;
            for b in &self.amb {
                let Some(v) = b.voice else { continue };
                let Some(l) = self.cache.get(&b.cue.to_ascii_uppercase()) else { continue };
                let vol = if b.cue == "AMB_INT_ROOM_SMALL_2" { 0.2 } else { 0.45 * self.amb_rt.neg_scale };
                self.out.update(v, VoiceUpdate { volume: Some(vol * l.gain * l.params.vol), pitch: None, position: None });
            }
        }
        // amb19: retail emitters carry the birds/gulls/dogs once loaded (random ones only as fallback)
        if live && (c.on_foot.is_some()) && !self.amb_rt.loaded {
            self.amb_t -= c.dt;
            if self.amb_t <= 0.0 {
                self.amb_t = 6.0 + (self.rand() % 9000) as f32 / 1000.0;
                let r = self.rand();
                let cue = if night { format!("AMB_EXT_ANIMAL_DOG_{}_{}", ["A", "B", "C"][(r % 3) as usize], 1 + (r >> 8) % 4) } else { format!("AMB_EXT_ANIMAL_BIRD_{}_{}", ["A", "B", "C", "D"][(r % 4) as usize], 1 + (r >> 8) % 3) };
                let ang = (r >> 16) as f32 / 65536.0 * std::f32::consts::TAU;
                let p = c.cam_pos + Vec3::new(ang.cos() * 18.0, 4.0, ang.sin() * 18.0);
                self.play(&cue, Some(p), 0.5, Bus::Ambient);
            }
        }
    }

    fn stats(&mut self) {
        if self.last_log.elapsed().as_secs_f32() < 1.0 { return; }
        self.last_log = Instant::now();
        let started = stilwater_audio::VOICES_STARTED.load(std::sync::atomic::Ordering::Relaxed);
        let blocks = stilwater_audio::VOICE_BLOCKS.load(std::sync::atomic::Ordering::Relaxed);
        let decoded = stilwater_audio::DECODED.load(std::sync::atomic::Ordering::Relaxed);
        let frames = self.out.frames_written(); // audio13: per-output counter
        let peak = stilwater_audio::take_peak(); // audio13: loudest mixed sample this second
        let (t0, s0, d0, f0) = self.last_counts;
        // audio14: per-bus peaks + the car audio state (engine rpm, live layers, skid, horn)
        let bp = stilwater_audio::take_bus_peaks();
        let eng = self.engine.as_ref().map(|e| format!(" engine {} rpm {:.0} layers {}/{}", e.car, e.rpm, e.layers.iter().filter(|l| l.2.is_some()).count(), e.layers.len())).unwrap_or_default();
        let extra = format!("bus sfx/mus/radio/amb/ui/voice {:.2}/{:.2}/{:.2}/{:.2}/{:.2}/{:.2}{eng}{}{}", bp[0], bp[1], bp[2], bp[3], bp[4], bp[5], if self.skid.is_some() { " SKID" } else { "" }, if self.horn.is_some() { " HORN" } else { "" });
        let extra = if self.radio.status.is_empty() { extra } else { format!("{extra} radio [{}]", self.radio.status) };
        let extra = format!("{extra} amb [{}]", self.amb.iter().map(|b| format!("{}{}", b.cue, if b.voice.is_some() { "" } else { "(pending)" })).collect::<Vec<_>>().join(",")); // avs18
        let extra = if self.amb_rt.loaded { format!("{extra} amb19 [{}]", self.amb_rt.status) } else { extra }; // amb19
        let extra = format!("{extra} traffic20 [{}]", self.traffic_rt.status); // audio20
        let extra = format!("{extra} csmute152 {}", csmuted152()); // recover152 #279: world-loop updates muted during cutscenes this second
        if true { // audio13: always log (silent seconds matter too)
            log::info!("audio12: 1s triggered={} started={} decoded={} active={} voice_blocks={} device_frames={} @{} Hz peak={peak:.3} dev={:?} (cached cues {}, failed {:?}) [{}] {extra}",
                self.triggered - t0, started - s0, decoded - d0, stilwater_audio::ACTIVE_VOICES.load(std::sync::atomic::Ordering::Relaxed), blocks, frames - f0, self.out.device_rate(), stilwater_audio::status().map(|r| r.is_ok()), self.cache.len(), self.failed.iter().take(6).collect::<Vec<_>>(), self.state);
        }
        self.last_counts = (self.triggered, started, decoded, frames);
    }
}

fn interp(t: &[(f32, f32, f32)], rpm: f32) -> (f32, f32) {
    if t.is_empty() { return (0.0, 0.0); }
    if rpm <= t[0].0 { return (t[0].1, t[0].2); }
    for w in t.windows(2) {
        if rpm <= w[1].0 { let k = (rpm - w[0].0) / (w[1].0 - w[0].0).max(1.0); return (w[0].1 + (w[1].1 - w[0].1) * k, w[0].2 + (w[1].2 - w[0].2) * k); }
    }
    let l = t[t.len() - 1];
    (l.1, l.2)
}

// ---------------- loader thread ----------------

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
fn fields(block: &str, tag: &str) -> Vec<f32> {
    let open = format!("<{tag}>");
    block.match_indices(&open).filter_map(|(i, _)| { let s = i + open.len(); block[s..].find('<').and_then(|e| block[s..s + e].trim().parse().ok()) }).collect()
}

fn parse_foley(text: &str) -> HashMap<String, (String, FoleyParams)> {
    let mut m = HashMap::new();
    for b in blocks(text, "Foley") {
        let Some(name) = field(b, "Name") else { continue };
        let bank = field(b, "AudioBanks").unwrap_or("").to_owned();
        let vols = fields(b, "Vol");
        let mins = fields(b, "MinDist");
        let maxs = fields(b, "MaxDist");
        let p = FoleyParams {
            vol: vols.last().copied().filter(|v| *v > 0.0).unwrap_or(1.0).clamp(0.05, 2.0),
            min: mins.last().copied().unwrap_or(2.0).max(0.5),
            max: maxs.iter().copied().fold(0.0, f32::max).max(10.0),
        };
        // audio14: per-material sets (PC_WALK_LEFT -> PC_WALK_LEFT_CO from the "mov_co_walk_l_1.wav" set):
        // each Material_Sound_Set has its own MinDist/MaxDist/Vol (footsteps 0.5..5 m, Vol 0.3)
        for ms in blocks(b, "Material_Sound_Set") {
            let Some(file) = field(ms, "Filename") else { continue };
            let Some(sfx) = file.split('_').nth(1).filter(|t| t.len() == 2) else { continue };
            let (v, mn, mx) = (fields(ms, "Vol"), fields(ms, "MinDist"), fields(ms, "MaxDist"));
            if v.is_empty() && mn.is_empty() { continue; }
            let mp = FoleyParams { vol: v.first().copied().filter(|v| *v > 0.0).unwrap_or(p.vol).clamp(0.05, 2.0), min: mn.first().copied().unwrap_or(p.min).max(0.3), max: mx.first().copied().unwrap_or(p.max).max(1.0) };
            m.entry(format!("{}_{}", name.to_ascii_uppercase(), sfx.to_ascii_uppercase())).or_insert((bank.clone(), mp));
        }
        m.insert(name.to_ascii_uppercase(), (bank, p));
    }
    m
}

fn parse_tables(packs: &sr_formats::vpp::PackSet) -> Tables {
    let read = |n: &str| packs.read(n).ok().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let mut t = Tables::default();
    for e in blocks(&read("foley_engine.xtbl"), "Engine") {
        let Some(name) = field(e, "Name") else { continue };
        let mut layers = Vec::new();
        for f in blocks(e, "Engine_Foley") {
            let Some(cue) = field(f, "Foley_Name") else { continue };
            let sets: Vec<(f32, f32, f32)> = blocks(f, "Foley_Set").iter().filter_map(|s| Some((field(s, "RPM")?.parse().ok()?, field(s, "Volume")?.parse().ok()?, field(s, "Rate")?.parse().ok()?))).collect();
            if !sets.is_empty() { layers.push((cue.to_owned(), sets)); }
        }
        t.engines.insert(name.to_ascii_uppercase(), layers);
    }
    for v in blocks(&read("vehicles.xtbl"), "Vehicle") {
        let Some(name) = field(v, "Name") else { continue };
        let Some(f) = blocks(v, "Foley").into_iter().next() else { continue };
        let g = |k: &str| field(f, k).unwrap_or("").to_owned();
        t.vehicles.insert(name.to_ascii_lowercase(), VehFoley { engine: g("Engine"), start: g("Engine_Start"), off: g("Engine_Off"), horn: g("Horn"), door_open: g("Door_Open"), door_close: g("Door_Close"), radio_switch: g("RadioSwitch"), radio_onoff: g("RadioOnOff") });
    }
    for h in blocks(&read("vehicle_horns.xtbl"), "Horns") {
        if let (Some(n), Some(l)) = (field(h, "Name"), field(h, "HornLoop")) { t.horns.insert(n.to_ascii_lowercase(), l.to_owned()); }
    }
    // music.xtbl: the SYS_FE_MUSIC set's filenames are the Music Other cue names (VERIFIED s10-menu_audio)
    let music = read("music.xtbl");
    if let Some(i) = music.find("<Name>SYS_FE_MUSIC</Name>") {
        let end = music[i..].find("</Tracks>").map_or(music.len(), |e| i + e);
        for f in blocks(&music[i..end], "Filename") { let n = f.trim(); let n = if n.to_ascii_lowercase().ends_with(".wav") { &n[..n.len() - 4] } else { n }; t.fe_music.push(n.to_owned()); }
    }
    if t.fe_music.is_empty() {
        t.fe_music = ["CLIPSE_GRINDIN", "ERICBANDRAKIM_PAIDINFULL", "BIZMARKIE_PICKINBOOGERS", "BLACKSHEEP_FLAVOROFTHEMONTH", "GHOSTFACE_MILKEM", "LIKWITJUNKIES_KEEPDOINIT 1", "MASTA_KILLA_DIGI WARFARE", "BLACKMILK_DANGER", "MASTAACE_TAKEAWALK", "ALGATOR_GOODWITHTHE", "MATHEMATICS_SPOTLITE"].iter().map(|s| s.to_string()).collect();
    }
    t
}

fn loader(dir: PathBuf, rx: Receiver<String>, tx: Sender<Res>) {
    let t0 = Instant::now();
    let packs = match sr_formats::vpp::PackSet::open_dir(&dir) { Ok(p) => p, Err(e) => { log::warn!("audio12: packfiles: {e}"); return; } };
    // cue -> bank over the foley + Music Other banks (voice banks / radio banks excluded)
    let mut index: HashMap<String, String> = HashMap::new();
    let names: Vec<String> = packs.by_extension("xsb").map(|(_, e)| e.name.clone()).collect();
    for n in &names {
        let bank = n.trim_end_matches(".xsb").to_owned();
        if bank.starts_with("VOC_") || bank == "CUTSCENES" || (bank.starts_with("Music ") && bank != "Music Other") { continue; }
        let Ok(b) = packs.read(n) else { continue };
        let Ok(x) = sr_xact::SoundBank::parse(&b) else { log::warn!("audio12: {n}: parse failed"); continue };
        for c in x.list_cues() { index.entry(c.name.to_ascii_uppercase()).or_insert_with(|| bank.clone()); }
    }
    let foley = parse_foley(&packs.read("foley.xtbl").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default());
    let tables = parse_tables(&packs);
    log::info!("audio12: loader: {} cues indexed, {} foley entries, in {:.2} s", index.len(), foley.len(), t0.elapsed().as_secs_f32());
    let _ = tx.send(Res::Tables(tables));
    { // amb19: retail world ambience = amb_<district>.cts #Ambients (city files; MP maps skipped)
        let t = Instant::now();
        let mut w = sfx_amb::AmbWorld::default();
        let names: Vec<String> = packs.by_extension("cts").map(|(_, e)| e.name.clone()).filter(|n| { let l = n.to_ascii_lowercase(); l.starts_with("amb_") && !l.starts_with("amb_mp") }).collect();
        let mut seen = HashSet::new();
        let names: Vec<String> = names.into_iter().filter(|n| seen.insert(n.to_ascii_lowercase())).collect(); // the same file sits in several packs
        for n in &names { if let Ok(b) = packs.read(n) { sfx_amb::parse_into(&mut w, n, &String::from_utf8_lossy(&b)); } }
        log::info!("amb19: {} amb_*.cts files -> {} ambients, {} negatives in {:.2} s", names.len(), w.ambients.len(), w.negatives.len(), t.elapsed().as_secs_f32());
        if !w.ambients.is_empty() { let _ = tx.send(Res::Amb(Box::new(w))); }
    }
    let mut stores: HashMap<String, stilwater_audio::SoundStore> = HashMap::new();
    while let Ok(cue) = rx.recv() {
        let r = (|| -> Option<Loaded> {
            let bank = index.get(&cue)?.clone();
            if !stores.contains_key(&bank) {
                let t = Instant::now();
                match crate::audio::load_bank(&packs, &bank) {
                    Ok(s) => { log::info!("audio12: bank {bank} loaded in {:.2} s", t.elapsed().as_secs_f32()); stores.insert(bank.clone(), s); }
                    Err(e) => { log::warn!("audio12: bank {bank}: {e:#}"); return None; }
                }
            }
            let store = stores.get_mut(&bank)?;
            let real = store.cue_names(&bank).into_iter().find(|n| n.eq_ignore_ascii_case(&cue))?;
            let n = store.variant_count(&bank, &real).min(if bank.starts_with("Music") { 1 } else { 6 });
            let gain = store.cue_gain(&bank, &real);
            let mut clips = Vec::new();
            for i in 0..n {
                match store.load_variant(&bank, &real, i) { Ok(c) => clips.push(c), Err(e) => log::warn!("audio12: {bank}/{real}#{i}: {e}") }
            }
            if bank.starts_with("Music") { store.clear_cache(); }
            if clips.is_empty() { return None; }
            // foley params: exact name, else the base name without the material suffix (SKID_co -> SKID)
            let base = real.rsplit_once('_').map(|(b, _)| b.to_ascii_uppercase()).unwrap_or_default();
            let params = foley.get(&cue).or_else(|| foley.get(&base)).map(|f| f.1).unwrap_or_default();
            let secs = clips[0].pcm.len() as f32 / 2.0 / 48_000.0;
            log::info!("audio12: cue {real} ({bank}) {} variants, {secs:.2} s, gain {gain:.2}, foley vol {:.2} dist {:.1}..{:.1}", clips.len(), params.vol, params.min, params.max);
            if bank == "Weapons" { // play119 #59: per-variant length + loudness envelope (10 windows) to tell shots from mech/reload waves
                for (i, c) in clips.iter().enumerate() {
                    let n = c.pcm.len().max(1);
                    let env: Vec<String> = (0..10).map(|k| { let w = &c.pcm[k * n / 10..((k + 1) * n / 10).min(n)]; format!("{:.2}", w.iter().map(|v| (*v as f32).abs()).fold(0.0f32, f32::max) / i16::MAX as f32) }).collect();
                    log::info!("play119 sfx: {real}#{i} {:.2} s peak/10 [{}]", c.pcm.len() as f32 / 2.0 / 48_000.0, env.join(" "));
                }
            }
            Some(Loaded { clips, gain, params })
        })();
        if r.is_none() { log::warn!("audio12: cue {cue} unavailable (bank {:?})", index.get(&cue)); }
        if tx.send(Res::Ready(cue, r)).is_err() { return; }
    }
}

/// `--audio-sim`: headless walk-through of the first minutes (menu clicks + music,
/// footsteps, a car with engine/horn/skid/crash, a gunshot), logging what was
/// triggered / decoded / mixed. Audible on the PC speakers.
pub fn audio_sim() {
    init(None);
    let t0 = Instant::now();
    let mut last = 0.0f32;
    let mut clicked = 0;
    while t0.elapsed().as_secs_f32() < 26.0 {
        std::thread::sleep(std::time::Duration::from_millis(16));
        let t = t0.elapsed().as_secs_f32();
        let dt = t - last; last = t;
        let menu = t < 8.0;
        if menu && t > 2.0 && (t * 2.0) as i32 > clicked { clicked = (t * 2.0) as i32; menu_key(if clicked % 5 == 0 { crate::frontend::MenuKey::Accept } else { crate::frontend::MenuKey::Down }); }
        let walking = (8.0..14.0).contains(&t);
        let driving = t >= 14.0 && t < 24.0;
        let walk_pos = Vec3::new(0.0, 0.0, (t - 8.0).max(0.0) * if t > 11.0 { 5.5 } else { 1.6 });
        let dtime = (t - 14.0).max(0.0);
        let speed = if dtime < 6.0 { dtime * 4.0 } else { (24.0 - dtime * 2.0).max(0.0) };
        let car = driving.then(|| CarAudio { name: "car_4dr_std01".into(), pos: Vec3::new(0.0, 0.0, 30.0 + dtime * 10.0), vel: Vec3::new(if (19.0..20.5).contains(&t) { 6.0 } else { 0.0 }, 0.0, speed), fwd: Vec3::Z,
            rpm: 900.0 + (speed * 140.0) % 3200.0, min_rpm: 900.0, throttle: if dtime < 6.0 { 1.0 } else { 0.0 }, handbrake: false, impact: if (22.0..22.05).contains(&t) { 11.0 } else { 0.0 }, wheels_down: 4 });
        if walking && (t - 9.0).abs() < 0.02 { weapon("COLT_FIRE", walk_pos + Vec3::Y); }
        frame(&Ctx { dt, cam_pos: walk_pos + Vec3::new(0.0, 2.0, -4.0), cam_right: Vec3::X, menu, pause: false, creator: false, cinematic: false, hour: 14.0, radio_on_entry: true, stage: if menu { "main" } else { "game" }, fe_music: menu,
            on_foot: walking.then_some((walk_pos, if t > 11.0 { 5.5 } else { 1.6 }, true)), car, horn: (17.0..18.0).contains(&t), vol_sfx: 0.8, vol_music: 0.8, vol_ambience: 0.8 });
    }
    log::info!("audio-sim: done, voices started {}, decoded {}, device frames {}", stilwater_audio::VOICES_STARTED.load(std::sync::atomic::Ordering::Relaxed), stilwater_audio::DECODED.load(std::sync::atomic::Ordering::Relaxed), with(|s| s.out.frames_written()).unwrap_or(0)); // audio13
    SFX.with(|c| *c.borrow_mut() = None);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn interp_rpm() { let t = [(1000.0, 0.4, -0.06), (2000.0, 0.2, 0.14)]; let (v, r) = interp(&t, 1500.0); assert!((v - 0.3).abs() < 1e-4 && (r - 0.04).abs() < 1e-4); assert_eq!(interp(&t, 5000.0), (0.2, 0.14)); }
    #[test] fn xtbl_helpers() {
        let x = "<Foley><Name>SHOTGUN_FIRE</Name><Sphere><MinDist>1</MinDist><MaxDist>80</MaxDist><Vol>0.6</Vol></Sphere><MinDist>5.0</MinDist><MaxDist>20.0</MaxDist><Vol>0.75</Vol><AudioBanks>Weapons</AudioBanks></Foley>";
        let m = parse_foley(x); let (b, p) = &m["SHOTGUN_FIRE"]; assert_eq!(b, "Weapons"); assert_eq!(p.max, 80.0); assert_eq!(p.vol, 0.75);
    }
    #[test] fn foley_material_sets() { // audio14
        let x = "<Foley><Name>PC_WALK_LEFT</Name><Material_Sounds><Material_Sound_Set><Name>Carpet</Name><Variations><Variation><Var><Filename>mov_ca_walk_l_1.wav</Filename></Var></Variation></Variations><BoundRegion><Sphere><MinDist>0.5</MinDist><MaxDist>5.0</MaxDist><Vol>0.3</Vol></Sphere></BoundRegion></Material_Sound_Set><Material_Sound_Set><Name>Metal</Name><Variations><Variation><Var><Filename>mov_me_walk_l_1.wav</Filename></Var></Variation></Variations><BoundRegion><Sphere><MinDist>1</MinDist><MaxDist>10.0</MaxDist><Vol>0.5</Vol></Sphere></BoundRegion></Material_Sound_Set></Material_Sounds><AudioBanks>Movement</AudioBanks></Foley>";
        let m = parse_foley(x); assert_eq!(m["PC_WALK_LEFT_CA"].1.max, 5.0); assert_eq!(m["PC_WALK_LEFT_ME"].1.vol, 0.5); assert_eq!(m["PC_WALK_LEFT_ME"].1.max, 10.0);
    }
}

#[cfg(test)]
mod audio15_tests {
    use super::fe_music_wanted;
    use crate::frontend::Screen as S;
    /// audio15: user bug "boot + creator play the main-menu music" - stage matrix.
    #[test]
    fn fe_music_stage_matrix() {
        assert!(!fe_music_wanted(true, S::Legal, false, false)); // boot logos: own Bink audio
        assert!(!fe_music_wanted(false, S::Legal, false, false));
        assert!(fe_music_wanted(false, S::Title, false, false));
        assert!(fe_music_wanted(false, S::Main, false, false));
        assert!(fe_music_wanted(false, S::Options, false, false));
        assert!(!fe_music_wanted(false, S::Creator, false, false));
        assert!(!fe_music_wanted(false, S::Pause, true, false));
        assert!(!fe_music_wanted(false, S::Options, true, false)); // options from pause
        assert!(!fe_music_wanted(false, S::InGame, true, false));
        assert!(!fe_music_wanted(false, S::Main, false, true)); // cutscene
    }
}

/// scene23: cutscene focused-audio mix on unless STILWATER_CS_FOCUS=0.
fn focus_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CS_FOCUS").map_or(true, |v| v != "0"))
}

// heli47: raw-PCM looping 3D voices for the SR2 helicopter engine (crate::heli decodes the SR2 PC xwb).
/// heli47: start a looping voice from interleaved stereo i16 PCM; loop range in frames.
/// recover152 CSMUTE152 (#279, default ON, STILWATER_CSMUTE152=0 = old): world vehicle loops (traffic bikes, helicopters, SR2 car
/// engines through bike_snd124) are silent while a cutscene plays. They ran on the Sfx bus, which the retail cutscene focus mix
/// (Focus_Cutscenes_NoAMB, sfx 0.3) only turns down, so traffic was audible behind cutscene dialogue (USER s152).
pub(crate) fn csmute152() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_CSMUTE152").is_ok_and(|v| v.trim() == "0")) && CINE140.load(std::sync::atomic::Ordering::Relaxed)
}
static CSMUTED152: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// recover152: (muted world-loop updates since the last call) for the 1 s audio log.
pub(crate) fn csmuted152() -> u32 { CSMUTED152.swap(0, std::sync::atomic::Ordering::Relaxed) }
pub fn heli47_start(pcm: Vec<i16>, rate: u32, pos: Vec3, vol: f32, loop_start: usize, loop_end: usize) -> Option<VoiceId> {
    with(|s| s.out.play_ex(VoiceSpec { pcm, sample_rate: rate, volume: if csmute152() { 0.0 } else { vol }, pan: 0.0, position: Some(pos), loop_start, loop_end: Some(loop_end), pitch: 1.0 }, VoiceOpts { bus: Bus::Sfx, min_dist: 8.0, max_dist: 200.0 }).ok()).flatten()
}
/// heli47: follow position / volume / pitch.
pub fn heli47_update(id: VoiceId, pos: Vec3, vol: f32, pitch: f32) { let m = csmute152(); if m { CSMUTED152.fetch_add(1, std::sync::atomic::Ordering::Relaxed); } with(|s| s.out.update(id, VoiceUpdate { volume: Some(if m { 0.0 } else { vol }), pitch: Some(pitch), position: Some(pos) })); } // recover152 CSMUTE152
/// heli47: fade a voice out.
pub fn heli47_stop(id: VoiceId) { with(|s| s.out.fade_out(id, 0.3)); }
/// bike124 (#115): one-shot (engine start / off) on the Sfx bus at `pos`.
pub fn bike124_once(pcm: Vec<i16>, rate: u32, pos: Vec3, vol: f32) -> Option<VoiceId> {
    if csmute152() { return None; } // recover152 CSMUTE152
    with(|s| s.out.play_ex(VoiceSpec { pcm, sample_rate: rate, volume: vol, pan: 0.0, position: Some(pos), loop_start: 0, loop_end: None, pitch: 1.0 }, VoiceOpts { bus: Bus::Sfx, min_dist: 8.0, max_dist: 200.0 }).ok()).flatten()
}
/// bike124 (#115): the player rides a motorbike -> the car radio runs (retail SR2 bike_*_veh RadioTuner True, VERIFIED all 9).
static BIKE_RADIO124: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn set_bike_radio124(on: bool) { BIKE_RADIO124.store(on, std::sync::atomic::Ordering::Relaxed); }
/// STILWATER_BIKERADIO124=0 = old (no radio on bikes).
pub fn bike_radio124() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_BIKERADIO124").is_ok_and(|v| v.trim() == "0")) && BIKE_RADIO124.load(std::sync::atomic::Ordering::Relaxed)
}

/// foot115: steps per second log (every 3 s of walking): old timer and new clip strikes both report here.
fn note_step115(speed: f32) {
    static G: std::sync::Mutex<(Option<Instant>, u32, f32)> = std::sync::Mutex::new((None, 0, 0.0));
    static LAST: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
    static QA: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *QA.get_or_init(|| std::env::var("STILWATER_QA_LIVE").is_ok()) { log::info!("foot115 step: speed {speed:.2} ({})", if crate::movement::foot115_on() { "clip" } else { "timer" }); }
    let Ok(mut g) = G.lock() else { return };
    if let Ok(mut l) = LAST.lock() { if l.is_some_and(|t| t.elapsed().as_secs_f32() > 0.7) { *g = (None, 0, 0.0); } *l = Some(Instant::now()); }
    let t0 = *g.0.get_or_insert_with(Instant::now);
    g.1 += 1;
    g.2 += speed;
    let el = t0.elapsed().as_secs_f32();
    if el >= 3.0 {
        log::info!("foot115 steps: {:.2} steps/s at avg speed {:.2} m/s ({} steps / {:.1} s, {})", g.1 as f32 / el, g.2 / g.1 as f32, g.1, el, if crate::movement::foot115_on() { "clip strikes" } else { "old distance timer" });
        *g = (None, 0, 0.0);
    }
}

/// phys130 EXPSND130 (#165 USER s129 'explosions play no sound'): retail explosion sound = explosions.xtbl <Effect> -> effects.xtbl
/// <Sound> (foley.xtbl cue, all 'Other InMemory'), VERIFIED from the xtbls: RPG exp_rpg SFX_RPG_EXP, Grenade exp_grenade
/// SFX_GRENADE_EXP, Pipe bomb exp_pipebomb SFX_PIPEBOMB_EXP, Molotov exp_molotov SFX_MOLOTOV_EXP, Vehicle CarDamage-Explosion
/// SFX_CAR_EXP_SM, Gas Pump dth_gaspump SFX_EXP_GPUMP, Barrel / Propane SFX_EXP_BARREL, Tanker / learjet / charterbus
/// SFX_TANKER_EXP_1, Mailtruck / CTD / Bangs SFX_CAR_EXP_SM, Underwater SFX_EXP_UNDRWTR. STILWATER_EXPSND130=0 = old (silent).
pub fn expsnd130_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_EXPSND130").map_or(true, |v| v.trim() != "0"))
}
pub fn explosion_cue130(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if n.contains("rpg") { "SFX_RPG_EXP" }
    else if n.contains("grenade") { "SFX_GRENADE_EXP" }
    else if n.contains("pipe") { "SFX_PIPEBOMB_EXP" }
    else if n.contains("molotov") { "SFX_MOLOTOV_EXP" }
    else if n.contains("gas pump") { "SFX_EXP_GPUMP" }
    else if n.contains("barrel") || n.contains("propane") { "SFX_EXP_BARREL" }
    else if n.contains("tanker") || n.contains("learjet") || n.contains("charterbus") { "SFX_TANKER_EXP_1" }
    else if n.contains("underwater") { "SFX_EXP_UNDRWTR" }
    else { "SFX_CAR_EXP_SM" }
}
/// phys130 EXPSND130: play the retail explosion cue for explosions.xtbl entry `name` at `pos`.
pub fn explosion130(name: &str, pos: Vec3) {
    if !expsnd130_on() { return; }
    let cue = explosion_cue130(name);
    let st = with(|s| (s.ready(cue).map(|l| (l.clips.len(), l.params.min, l.params.max, l.params.vol)), s.failed.contains(&cue.to_ascii_uppercase()), s.listener173)); // fix173 #165 log proof
    log::info!("phys130 expsnd130: explosion '{name}' -> {cue} at {pos:.1} | expsnd173: cached {:?} (clips, min, max, vol) failed {:?} ear dist {:.1} m", st.and_then(|s| s.0), st.map(|s| s.1), st.map_or(-1.0, |s| s.2.distance(pos)));
    play(cue, Some(pos), 1.0);
}
/// fix173 EXPSND173 (#165): STILWATER_EXPSND173=0 = old (explosion cues loaded on the first blast, may miss it).
pub fn expsnd173_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_EXPSND173").map_or(true, |v| v.trim() != "0"))
}
/// fix173: every cue explosion_cue130() can return (retail explosions.xtbl -> effects.xtbl -> foley.xtbl, VERIFIED by phys130).
const EXP_CUES173: [&str; 8] = ["SFX_RPG_EXP", "SFX_GRENADE_EXP", "SFX_PIPEBOMB_EXP", "SFX_MOLOTOV_EXP", "SFX_EXP_GPUMP", "SFX_EXP_BARREL", "SFX_TANKER_EXP_1", "SFX_CAR_EXP_SM"];
