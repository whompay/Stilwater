//! phone114 (s114): retail SR1 incoming story phone calls in free roam. Notes: docs/agent_notes/phone114.md.
//!
//! Retail (VERIFIED, research/interiors/lua/mission_global.lua + _engine_scratch/s49/lua/ug_lib.lua:252-283):
//!   audio_play_for_cellphone(ring "SYS_CELL_RING", num_rings, ring_interval s, ring_passive MINUTES (call comes again if
//!   not answered), conv (voice line), speaker (plain English), mission_interrupt false, begin cb, end cb). The end callback
//!   runs after the conversation: tss05_cellcall() = cellphone_receive_call(PHONECALL_TSS05) + mission_unlock("tss05")
//!   (tss05_unlock() is empty: tss05 opens ONLY through Hughes' call after tss04, l.806-822).
//!   US_Strings: HUD_ANSWER_CELL "Press %s to answer cell."; TUT_PAUSE_CELL_RECEIVE "If someone calls you on your cell
//!   phone you'll automatically answer your phone."; voice line text "<text>\n<ms>" (VOC_Hughes_3SS5Phone_1 26700 ms).
//!   Ring cue SYS_CELL_RING (foley.xtbl, Other InMemory bank); voices VOC_SP bank (VOC_<conv>).
//! Here: a free-roam call (no mission / cutscene / end screen, player on foot or driving) rings num_rings x ring_interval
//! with the retail prompt (button = Interact E / pad Y, GUESSED: %s not resolved); answered early by the button or
//! automatically after the last ring (TUT text); then the voice line plays with subtitles + caller name; at its end the
//! call is recorded (pseudo id `phone_<x>` in Saves::missions_done, like fin112's tss_final01: saved, New Game clears it)
//! and, for Hughes, tss05 is armed. A ring interrupted by a mission / cutscene comes back ring_passive later (VERIFIED value,
//! retry rule GUESSED). STILWATER_PHONE117=0 = old (no calls, tss05 armed at once after tss04).
//! STILWATER_PHONE117_EXTRA=0: only the two gating / unlock calls (tss01 Julius 'call your homies', tss05 Hughes).
//! QA: STILWATER_PHONE117_QA=<out label prefix> (calls start 2 s after free roam is ready + screenshots).

use super::Running;
use std::cell::RefCell;
use std::sync::mpsc::{Receiver, channel};
use stilwater_audio::{AudioOutput, AudioOutputConfig, Bus, SoundClip, VoiceId, VoiceOpts};
use winit::keyboard::KeyCode;

pub(crate) fn on() -> bool {
    crate::sr1fix57::phone114_on()
}

fn extra_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(extra_on_raw146); } extra_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn extra_on_raw146() -> bool {
    std::env::var("STILWATER_PHONE117_EXTRA").as_deref() != Ok("0")
}

fn qa_prefix() -> Option<String> {
    std::env::var("STILWATER_PHONE117_QA").ok().filter(|v| !v.trim().is_empty())
}

static QA188_T: std::sync::Mutex<f32> = std::sync::Mutex::new(0.0);
/// phone188 QA: the button test in a car.
fn qa188() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PHONE188_QA").is_ok_and(|v| v.trim() == "1"))
}

/// One retail story call (mission_global.lua audio_play_for_cellphone).
#[derive(Debug)]
pub(crate) struct Call {
    /// Pseudo record in missions_done once the call was taken.
    pub id: &'static str,
    /// Mission that must be done.
    pub after: &'static str,
    /// Missions that make the call pointless (old saves): never rings.
    pub skip_if: &'static [&'static str],
    /// VOC_SP cue.
    pub cue: &'static str,
    /// US_Strings key of the subtitle ("text\nms").
    pub sub: &'static str,
    pub caller: &'static str,
    pub rings: u32,
    pub interval: f32,
    /// ring_passive in minutes.
    pub passive_min: f32,
    /// Seconds of ready free roam before the phone rings.
    pub delay: f32,
    /// Story mission armed by the end callback.
    pub arms: Option<&'static str>,
    /// Flavour call (no gate): STILWATER_PHONE117_EXTRA=0 drops it.
    pub extra: bool,
}

pub(crate) const TSS05_ID: &str = crate::sr1fix57::PHONE114_TSS05;

/// Retail story calls. Values VERIFIED from mission_global.lua unless marked.
pub(crate) const CALLS: &[Call] = &[
    // tss01 'Wheel Woman' unlock (unlockables.xtbl tss01 = homie wheel_man, UNL_DESC_TSS01 '.. you can now call her for help
    // using your cell phone'). No Lua call: VOC_JULIUS_CALLALLY_1 ('.. Anytime you're lookin' for some help, hit us up on
    // your cel phone', 8600 ms) is in VOC_SP + US_Strings but not referenced by any Lua -> engine-side; trigger, rings,
    // delay GUESSED (same shape as the Lua calls).
    Call { id: "phone_tss01", after: "tss01", skip_if: &["tss02"], cue: "VOC_JULIUS_CALLALLY_1", sub: "VOC_JULIUS_CALLALLY_1", caller: "Julius", rings: 4, interval: 1.5, passive_min: 0.75, delay: 5.0, arms: None, extra: false },
    // tss02_main l.637-646: after tss01a, delay(6), 3 rings, JULIUS_3SS1_PHONE -> tss02_activity_cell (activities, already open here).
    Call { id: "phone_tss01a", after: "tss01a", skip_if: &["tss02"], cue: "VOC_JULIUS_3SS1_PHONE", sub: "VOC_JULIUS_3SS1_PHONE", caller: "Julius", rings: 3, interval: 1.5, passive_min: 0.75, delay: 6.0, arms: None, extra: true },
    // tss05_main l.806-822: after tss04 (polled every 10 s: delay 3 s GUESSED), 4 rings, HUGHES_3SS5_PHONE_1 -> tss05_cellcall.
    Call { id: TSS05_ID, after: "tss04", skip_if: &["tss05"], cue: "VOC_HUGHES_3SS5_PHONE_1", sub: "VOC_Hughes_3SS5Phone_1", caller: "Hughes", rings: 4, interval: 1.5, passive_min: 0.75, delay: 3.0, arms: Some("tss05"), extra: false },
    // lc01_main l.164-185 (after tss02 + respect, delay 10, 'LC Intro Phone Call' = VOC_DEX_LCINTRO_PHONE), vk01_main l.832-853
    // (delay 15, 'VK intro phone call' = VOC_GAT_VKINTROCALL), wr01_main l.1080-1103 (delay 20, LIN_WR1_PHONE1_1). The lanes
    // are open after tss02 already (front22 respect waiver): flavour only. Cue match for the two intro conv names GUESSED.
    Call { id: "phone_lc01", after: "tss02", skip_if: &["lc01"], cue: "VOC_DEX_LCINTRO_PHONE", sub: "VOC_DEX_LCINTRO_PHONE", caller: "Dex", rings: 4, interval: 1.5, passive_min: 0.75, delay: 10.0, arms: None, extra: true },
    Call { id: "phone_vk01", after: "tss02", skip_if: &["vk01"], cue: "VOC_GAT_VKINTROCALL", sub: "VOC_GAT_VKINTROCALL", caller: "Gat", rings: 4, interval: 1.5, passive_min: 0.75, delay: 15.0, arms: None, extra: true },
    Call { id: "phone_wr01", after: "tss02", skip_if: &["wr01"], cue: "VOC_LIN_WR1PHONE1_1", sub: "VOC_LIN_WR1PHONE1_1", caller: "Lin", rings: 4, interval: 1.5, passive_min: 0.75, delay: 20.0, arms: None, extra: true },
    // fix117: the other retail free-roam unlock calls (mission_global.lua, VERIFIED: 4 rings x 1.5 s, passive 0.75 min; the end
    // callback = mission_unlock(<m>)). Retail they GATE the mission; here the waived story order already arms it -> flavour only.
    // lc09_main l.302-317: after lc08 (+ respect, not modelled), polled every 10 s (delay 3 s GUESSED), DEX_LC9_PHONE_1.
    Call { id: "phone_lc09", after: "lc08", skip_if: &["lc09"], cue: "VOC_DEX_LC9PHONE_1", sub: "VOC_DEX_LC9PHONE_1", caller: "Dex", rings: 4, interval: 1.5, passive_min: 0.75, delay: 3.0, arms: None, extra: true },
    // wr02_main l.1134-1150: after wr01, delay(20), LIN_WR2_PHONE1_1. wr03_main l.1170-1186 / wr04_main l.1209-1225: after wr02 / wr03, delay(5).
    Call { id: "phone_wr02", after: "wr01", skip_if: &["wr02"], cue: "VOC_LIN_WR2PHONE1_1", sub: "VOC_LIN_WR2PHONE1_1", caller: "Lin", rings: 4, interval: 1.5, passive_min: 0.75, delay: 20.0, arms: None, extra: true },
    Call { id: "phone_wr03", after: "wr02", skip_if: &["wr03"], cue: "VOC_LIN_WR3PHONE1_1", sub: "VOC_LIN_WR3PHONE1_1", caller: "Lin", rings: 4, interval: 1.5, passive_min: 0.75, delay: 5.0, arms: None, extra: true },
    Call { id: "phone_wr04", after: "wr03", skip_if: &["wr04"], cue: "VOC_LIN_WR4PHONE1_1", sub: "VOC_LIN_WR4PHONE1_1", caller: "Lin", rings: 4, interval: 1.5, passive_min: 0.75, delay: 5.0, arms: None, extra: true },
    // wr09_main l.1297-1312: after wr08 + 4 strongholds (strongholds not modelled), polled (delay 3 s GUESSED), PRICE_WR9_PHONE_1.
    Call { id: "phone_wr09", after: "wr08", skip_if: &["wr09"], cue: "VOC_PRICE_WR9PHONE_1", sub: "VOC_PRICE_WR9PHONE_1", caller: "Price", rings: 4, interval: 1.5, passive_min: 0.75, delay: 3.0, arms: None, extra: true },
];

fn has(done: &[String], id: &str) -> bool {
    done.iter().any(|d| d.eq_ignore_ascii_case(id))
}

/// phone114: the call that is due for this missions-done list (first in table order).
pub(crate) fn due(done: &[String], extra: bool) -> Option<usize> {
    due_j(done, extra, julius_on())
}
/// fix117: the tss01 Julius 'call your homies' call has NO retail Lua trigger (GUESSED engine-side) -> opt-in only
/// (STILWATER_PHONE117_JULIUS=1). All other calls are retail mission_global.lua calls.
fn julius_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(julius_on_raw146); } julius_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn julius_on_raw146() -> bool {
    std::env::var("STILWATER_PHONE117_JULIUS").as_deref() == Ok("1")
}
pub(crate) fn due_j(done: &[String], extra: bool, julius: bool) -> Option<usize> {
    CALLS.iter().position(|c| (extra || !c.extra) && (julius || c.id != "phone_tss01") && has(done, c.after) && !has(done, c.id) && !c.skip_if.iter().any(|s| has(done, s)))
}

/// "text\nms" (literal backslash n, cutscene subs.rs) -> (text, seconds).
pub(crate) fn split_sub(v: &str) -> (String, Option<f32>) {
    match v.rsplit_once("\\n") {
        Some((t, ms)) if ms.trim().parse::<f32>().is_ok() => (t.trim().to_owned(), ms.trim().parse::<f32>().ok().map(|m| m / 1000.0)),
        _ => (v.replace("\\n", " ").trim().to_owned(), None),
    }
}

/// Subtitle pages: sentences grouped up to ~`max` chars, time shared by length (GUESSED: retail shows one line per cue).
pub(crate) fn pages(text: &str, dur: f32, max: usize) -> Vec<(f32, String)> {
    let mut sents: Vec<String> = Vec::new();
    let mut cur = String::new();
    let words: Vec<&str> = text.split_whitespace().collect();
    for (i, w) in words.iter().enumerate() {
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(w);
        let end = w.ends_with('.') || w.ends_with('?') || w.ends_with('!');
        if end || i + 1 == words.len() {
            sents.push(std::mem::take(&mut cur));
        }
    }
    let mut out: Vec<String> = Vec::new();
    for s in sents {
        match out.last_mut() {
            Some(l) if l.chars().count() + 1 + s.chars().count() <= max => {
                l.push(' ');
                l.push_str(&s);
            }
            _ => out.push(s),
        }
    }
    let total: usize = out.iter().map(|p| p.chars().count()).sum::<usize>().max(1);
    let mut t = 0.0;
    out.into_iter()
        .map(|p| {
            let s = t;
            t += dur * p.chars().count() as f32 / total as f32;
            (s, p)
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Phase {
    #[default]
    Idle,
    /// Ringing for t s.
    Ring(f32),
    /// Talking for t s.
    Talk(f32),
}

enum Loaded {
    Text(Option<String>),
    Clip(Option<(SoundClip, f32)>),
}

#[derive(Default)]
struct State {
    phase: Phase,
    wait: f32,
    cur: Option<usize>,
    rings_done: u32,
    key_down: bool,
    rx: Option<Receiver<Loaded>>,
    text: Option<String>,
    clip: Option<(SoundClip, f32)>,
    clip_done: bool,
    out: Option<AudioOutput>,
    voice: Option<VoiceId>,
    paused: bool,
    len: f32,
    pages: Vec<(f32, String)>,
    shots: Vec<u32>,
    logged_wait: bool,
}

/// What the HUD draws (hud.rs reads it every frame).
#[derive(Clone, Debug, Default)]
pub(crate) struct View {
    pub prompt: bool,
    pub caller: String,
    pub subtitle: Option<String>,
}

thread_local! {
    static ST: RefCell<State> = RefCell::new(State::default());
}
static VIEW: std::sync::Mutex<Option<View>> = std::sync::Mutex::new(None);

fn set_view(v: Option<View>) {
    if let Ok(mut g) = VIEW.lock() {
        *g = v;
    }
}

/// phone114: HUD quads (hud.rs, after the mission HUD): retail answer prompt while ringing, caller + subtitle while talking.
pub(crate) fn hud_quads(hud: &sr_ui::Hud, w: f32, h: f32, out: &mut Vec<sr_ui::UiQuad>) {
    if !on() {
        return;
    }
    let Some(v) = VIEW.lock().ok().and_then(|g| g.clone()) else { return };
    if v.prompt {
        // US_Strings HUD_ANSWER_CELL "Press %s to answer cell." (VERIFIED text); %s -> Interact button (GUESSED).
        crate::mission::hud::prompt33(out, hud, "Press {Interact} to answer cell.", w, h);
    }
    let Some(f) = hud.font_subtitle.as_ref().or(hud.font_debug.as_ref()).or(hud.font_big.as_ref()) else { return };
    let px = 22.0 * (h / sr_ui::REFERENCE_HEIGHT).max(0.25);
    let mw = |t: &str| f.font.measure(t) * px / f.font.height().max(1) as f32;
    let mut lines: Vec<String> = Vec::new();
    if let Some(s) = &v.subtitle {
        for word in s.split_whitespace() {
            match lines.last_mut() {
                Some(l) if mw(&format!("{l} {word}")) <= w * 0.62 => {
                    l.push(' ');
                    l.push_str(word);
                }
                _ => lines.push(word.to_owned()),
            }
        }
    }
    // bottom centre, above the bottom edge (layout GUESSED, cutscene subtitle style), caller name in gold above.
    let n = lines.len() as f32;
    let base = h * 0.95;
    for (i, l) in lines.iter().enumerate() {
        let tw = mw(l);
        let y = base - px * 1.2 * (n - i as f32);
        sr_ui::text(out, f, l, (w - tw) * 0.5 + 1.5, y + 1.5, px, [0.0, 0.0, 0.0, 0.85], sr_ui::Align::Left);
        sr_ui::text(out, f, l, (w - tw) * 0.5, y, px, [1.0; 4], sr_ui::Align::Left);
    }
    if !v.caller.is_empty() && (v.prompt || !lines.is_empty()) {
        let t = if v.prompt { format!("{} calling", v.caller) } else { format!("{}:", v.caller) };
        let tw = mw(&t);
        let y = base - px * 1.2 * (n + 1.0) - px * 0.2;
        sr_ui::text(out, f, &t, (w - tw) * 0.5 + 1.5, y + 1.5, px, [0.0, 0.0, 0.0, 0.85], sr_ui::Align::Left);
        sr_ui::text(out, f, &t, (w - tw) * 0.5, y, px, [0.96, 0.78, 0.30, 1.0], sr_ui::Align::Left);
    }
}

/// Loader thread: subtitle text first (US_Strings), then the voice clip (VOC_SP bank).
fn load(packs: Option<std::path::PathBuf>, cue: &'static str, sub: &'static str) -> Receiver<Loaded> {
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new().name("phone114".into()).spawn(move || {
        let t0 = std::time::Instant::now();
        let dir = packs.or_else(crate::audio::default_packs_dir);
        let Some(p) = dir.and_then(|d| sr_formats::vpp::PackSet::open_dir(&d).ok()) else {
            let _ = tx.send(Loaded::Text(None));
            let _ = tx.send(Loaded::Clip(None));
            return;
        };
        let strings = p.read("US_Strings.txt").map(|b| crate::mission::defs::Strings::parse(&b)).unwrap_or_default();
        let _ = tx.send(Loaded::Text(strings.get(sub).map(str::to_owned)));
        let clip = if crate::sfx::enabled() {
            match crate::audio::load_bank(&p, "VOC_SP") {
                Ok(mut s) => match s.load_variant("VOC_SP", cue, 0) {
                    Ok(c) => {
                        let g = s.cue_gain("VOC_SP", cue);
                        Some((c, g))
                    }
                    Err(e) => {
                        log::warn!("phone114: VOC_SP/{cue}: {e}");
                        None
                    }
                },
                Err(e) => {
                    log::warn!("phone114: VOC_SP: {e:#}");
                    None
                }
            }
        } else {
            None
        };
        log::info!("phone114: loaded {cue} (clip {}) in {:.2} s", clip.is_some(), t0.elapsed().as_secs_f32());
        let _ = tx.send(Loaded::Clip(clip));
    });
    rx
}

fn clip_secs(c: &SoundClip) -> f32 {
    c.pcm.len() as f32 / c.channels.max(1) as f32 / c.sample_rate.max(1) as f32
}

impl Running {
    fn phone114_has(&self, id: &str) -> bool {
        has(&self.saves.missions_done, id)
    }

    fn phone114_shot(&mut self, st: &mut State, what: &str, n: u32) {
        let Some(p) = qa_prefix() else { return };
        let key = n + match what { "ring" => 1000, "talk" => 2000, _ => 3000 } + 10000 * st.cur.unwrap_or(0) as u32;
        if st.shots.contains(&key) || self.melee_cap.is_some() {
            return;
        }
        st.shots.push(key);
        if let Some(d) = std::path::Path::new("out").join(&p).parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let id = st.cur.map_or("none", |i| CALLS[i].id);
        self.melee_cap = Some(format!("{p}_{id}_{what}_{n:02}"));
        log::info!("phone114 qa: shot {id} {what} {n}");
    }

    /// phone188 QA (STILWATER_PHONE188_QA=1 only): a car beside the player at 6 s, F at 8 s, the phone rings from 15 s on while he sits in it.
    fn phone188_qa(&mut self, dt: f32) {
        let mut t = QA188_T.lock().unwrap_or_else(|e| e.into_inner());
        let b = *t;
        *t += dt;
        let at = |x: f32| b < x && *t >= x;
        if at(6.0) { crate::qa_live::QA_SPAWN62.store(true, std::sync::atomic::Ordering::Relaxed); }
        if at(8.0) { crate::qa_live::QA_ENTER138.store(true, std::sync::atomic::Ordering::Relaxed); }
        if *t as i32 != b as i32 { log::info!("phone188 qa: {:.0} s, in vehicle {}", *t, self.player.in_vehicle()); }
    }

    /// phone114: once per frame (also in menus: pauses the call).
    pub(super) fn phone114_frame(&mut self, dt: f32, menu: bool) {
        if !on() {
            return;
        }
        if qa188() && !menu { self.phone188_qa(dt); }
        let mut st = ST.with(|s| std::mem::take(&mut *s.borrow_mut()));
        self.phone114_step(&mut st, dt, menu);
        crate::phone188::set_ringing(matches!(st.phase, Phase::Ring(_)) && !menu); // phone188: the action button answers and does nothing else
        crate::phone188::set_story(matches!(st.phase, Phase::Talk(_)));
        ST.with(|s| *s.borrow_mut() = st);
    }

    fn phone114_free(&self) -> bool {
        !self.mission.active()
            && !self.mission.end_screen_active()
            && self.cutscene.as_ref().is_none_or(|c| c.finished())
            && self.player.active
            && !self.death33.busy()
            && !self.end112_busy()
    }

    fn phone114_step(&mut self, st: &mut State, dt: f32, menu: bool) {
        if let Some(rx) = st.rx.as_ref() {
            while let Ok(l) = rx.try_recv() {
                match l {
                    Loaded::Text(t) => st.text = t,
                    Loaded::Clip(c) => {
                        st.clip = c;
                        st.clip_done = true;
                    }
                }
            }
        }
        let cs = self.cutscene.as_ref().is_some_and(|c| !c.finished());
        let hold = menu || cs;
        match st.phase {
            Phase::Idle => {
                set_view(None);
                let Some(i) = due(&self.saves.missions_done, extra_on()) else {
                    st.wait = st.wait.min(0.0);
                    return;
                };
                if st.cur != Some(i) {
                    st.cur = Some(i);
                    st.wait = 0.0;
                    st.logged_wait = false;
                }
                let c = &CALLS[i];
                if !st.logged_wait {
                    st.logged_wait = true;
                    log::info!("phone114: call {} ({}) due: {} done, waiting for free roam", c.id, c.caller, c.after);
                }
                if hold || !self.phone114_free() {
                    // missed / interrupted calls keep their negative wait (ring_passive)
                    if st.wait > 0.0 {
                        st.wait = 0.0;
                    }
                    return;
                }
                st.wait += dt;
                let delay = if qa_prefix().is_some() { c.delay.min(2.0) } else { c.delay };
                if st.wait >= delay && (!qa188() || (self.player.in_vehicle() && *QA188_T.lock().unwrap_or_else(|e| e.into_inner()) > 15.0)) {
                    log::info!("phone114: {} calling ({} rings x {:.1} s, conv {})", c.caller, c.rings, c.interval, c.cue);
                    st.phase = Phase::Ring(0.0);
                    st.rings_done = 0;
                    st.text = None;
                    st.clip = None;
                    st.clip_done = false;
                    st.rx = Some(load(self.cs_packs.clone(), c.cue, c.sub));
                    st.key_down = self.keys.contains(&KeyCode::KeyE);
                }
            }
            Phase::Ring(t) => {
                let Some(i) = st.cur else { st.phase = Phase::Idle; return };
                let c = &CALLS[i];
                if menu {
                    return;
                }
                if cs || !self.phone114_free() {
                    // retail mission_interrupt false: a mission / cutscene took over -> the call comes again ring_passive later
                    log::info!("phone114: {} call interrupted while ringing -> again in {:.0} s", c.caller, c.passive_min * 60.0);
                    st.phase = Phase::Idle;
                    st.wait = -c.passive_min * 60.0;
                    st.rx = None;
                    set_view(None);
                    return;
                }
                let t = t + dt;
                while st.rings_done < c.rings && t >= st.rings_done as f32 * c.interval {
                    let pos = self.player.position() + glam::Vec3::Y * 1.6;
                    crate::sfx::play("SYS_CELL_RING", Some(pos), 1.0);
                    st.rings_done += 1;
                }
                set_view(Some(View { prompt: true, caller: c.caller.to_owned(), subtitle: None }));
                let down = self.keys.contains(&KeyCode::KeyE);
                let pressed = (down && !st.key_down) || crate::phone188::take_answer(); // phone188: + pad button / key handler
                st.key_down = down;
                if t > 0.5 {
                    self.phone114_shot(st, "ring", 1);
                }
                if qa188() && t >= 1.5 && t - dt < 1.5 {
                    crate::pers159::QA_PAD165.store(crate::input_device::Y, std::sync::atomic::Ordering::Relaxed);
                    log::info!("phone188 qa: pad Y while ringing, in vehicle {}", self.player.in_vehicle());
                }
                let auto = t >= c.rings as f32 * c.interval;
                if pressed || auto {
                    if pressed {
                        self.keys.remove(&KeyCode::KeyE);
                    }
                    log::info!("phone114: {} call answered at {t:.1} s ({})", c.caller, if pressed { "button" } else { "auto after the rings" });
                    st.phase = Phase::Talk(0.0);
                    st.voice = None;
                    st.paused = false;
                    st.len = 0.0;
                    st.pages.clear();
                } else {
                    st.phase = Phase::Ring(t);
                }
            }
            Phase::Talk(t) => {
                let Some(i) = st.cur else { st.phase = Phase::Idle; return };
                let c = &CALLS[i];
                if hold {
                    if let (Some(v), Some(o)) = (st.voice, st.out.as_ref()) {
                        if !st.paused {
                            o.stop(v);
                            st.paused = true;
                        }
                    }
                    if menu {
                        return;
                    }
                    set_view(None);
                    return;
                }
                // wait for the data (max 4 s), then start the line
                if st.len == 0.0 {
                    let ready = st.clip_done || t > 4.0;
                    if !ready || (st.text.is_none() && !st.clip_done && t < 4.0) {
                        st.phase = Phase::Talk(t + dt);
                        set_view(Some(View { prompt: false, caller: c.caller.to_owned(), subtitle: None }));
                        return;
                    }
                    let (text, ms) = st.text.as_deref().map(split_sub).unwrap_or_default();
                    let clen = st.clip.as_ref().map(|(c, _)| clip_secs(c));
                    st.len = ms.or(clen).unwrap_or(6.0).max(clen.unwrap_or(0.0)).max(1.0);
                    st.pages = pages(&text, ms.or(clen).unwrap_or(st.len), 120);
                    if let Some((clip, gain)) = st.clip.as_ref() {
                        let out = st.out.get_or_insert_with(|| AudioOutput::start(AudioOutputConfig { voices: 4, master_volume: 1.0 }));
                        let vol = gain.clamp(0.2, 2.0) * crate::ped_audio::voice_volume55();
                        st.voice = out.play_ex(crate::audio::voice(clip, vol), VoiceOpts { bus: Bus::Voice, min_dist: 1.0, max_dist: 0.0 }).ok();
                    }
                    log::info!("phone114: {} talks: {} ({:.1} s, voice {}, subtitle {} pages)", c.caller, c.cue, st.len, st.voice.is_some(), st.pages.len());
                    st.phase = Phase::Talk(0.0);
                    return;
                }
                if st.paused {
                    // resume after a pause / cutscene where the line stopped (GUESSED: retail pauses the conversation)
                    st.paused = false;
                    if let (Some((clip, gain)), Some(out)) = (st.clip.as_ref(), st.out.as_mut()) {
                        let vol = gain.clamp(0.2, 2.0) * crate::ped_audio::voice_volume55();
                        st.voice = out.play_ex(crate::audio::voice(clip, vol), VoiceOpts { bus: Bus::Voice, min_dist: 1.0, max_dist: 0.0 }).ok();
                        if let Some(v) = st.voice {
                            out.seek(v, (t * clip.sample_rate as f32) as usize);
                        }
                    }
                }
                let t = t + dt;
                let sub = st.pages.iter().rev().find(|(s, _)| *s <= t).map(|(_, p)| p.clone());
                set_view(Some(View { prompt: false, caller: c.caller.to_owned(), subtitle: sub }));
                if t > 1.0 {
                    self.phone114_shot(st, "talk", 1);
                }
                if t > st.len * 0.5 {
                    self.phone114_shot(st, "talk", 2);
                }
                if t >= st.len {
                    log::info!("phone114: {} call over at {t:.1} s -> record {}", c.caller, c.id);
                    self.saves.missions_done.push(c.id.to_owned());
                    if let Some(m) = c.arms {
                        // retail end callback: cellphone_receive_call + mission_unlock(m)
                        let armed = crate::sr1fix57::arm_after_load(&mut self.mission, self.cs_packs.clone(), &self.saves.missions_done);
                        log::info!("phone114: end callback mission_unlock({m}) -> armed {armed:?}");
                    }
                    st.phase = Phase::Idle;
                    st.wait = 0.0;
                    st.rx = None;
                    st.clip = None;
                    st.voice = None;
                    st.shots.retain(|k| *k < 3000);
                    st.cur = None;
                    set_view(None);
                    // QA: one shot a few seconds later (armed mission icon on the radar)
                    st.phase = Phase::Idle;
                } else {
                    st.phase = Phase::Talk(t);
                }
            }
        }
    }
}

#[cfg(test)]
mod phone114_tests {
    use super::*;
    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn phone114_due_order() {
        assert_eq!(due_j(&v(&[]), true, true), None);
        assert_eq!(due_j(&v(&["tss01"]), true, true).map(|i| CALLS[i].id), Some("phone_tss01"));
        assert_eq!(due_j(&v(&["tss01", "phone_tss01", "tss01a"]), true, true).map(|i| CALLS[i].id), Some("phone_tss01a"));
        assert_eq!(due_j(&v(&["tss01", "phone_tss01", "tss01a"]), false, true), None);
        // old save far into the game: no early calls, only the tss05 one once tss04 is done
        let late = ["tss01", "tss01a", "tss02", "lc01", "vk01", "wr01", "wr02", "wr03", "wr04", "lc10", "vk09", "wr09", "tss03"]; // fix117: + wr02-04 (their calls)
        assert_eq!(due_j(&v(&late), true, true), None);
        let mut d = v(&late);
        d.push("tss04".into());
        assert_eq!(due_j(&d, true, true).map(|i| CALLS[i].id), Some(TSS05_ID));
        d.push("tss05".into());
        assert_eq!(due_j(&d, true, true), None, "tss05 done: no call");
        // after tss02 the three lane calls come in table order
        let mut e = v(&["tss01", "tss01a", "tss02", "phone_tss01"]);
        assert_eq!(due_j(&e, true, true).map(|i| CALLS[i].id), Some("phone_lc01"));
        e.push("phone_lc01".into());
        assert_eq!(due_j(&e, true, true).map(|i| CALLS[i].id), Some("phone_vk01"));
    }

    #[test]
    fn phone114_subs() {
        let (t, s) = split_sub("Hello young man.  Come over.\\n26700");
        assert_eq!(t, "Hello young man.  Come over.");
        assert_eq!(s, Some(26.7));
        let (t, s) = split_sub("Swoop by the church and scoop us.");
        assert_eq!((t.as_str(), s), ("Swoop by the church and scoop us.", None));
        let p = pages("One two. Three four five? Six seven eight nine ten.", 10.0, 20);
        assert_eq!(p.len(), 3);
        assert_eq!(p[0], (0.0, "One two.".to_owned()));
        assert!((p[1].0 - 10.0 * 8.0 / 49.0).abs() < 1e-4); // fix117: 8 + 16 + 25 = 49 chars (wip test said 50)
    }

    /// END111 + phone114: tss05 is armed only after Hughes' call was recorded.
    #[test]
    fn phone114_gate_tss05() {
        let lanes = ["tss01", "tss01a", "tss02", "lc10", "vk09", "wr09", "tss_final01", "tss03", "tss04"];
        let mut d = v(&lanes);
        if crate::sr1fix57::phone114_on() {
            assert_eq!(crate::sr1fix57::endgame_next(&d), None);
            assert_eq!(crate::mission::waived_next("tss04"), None);
            d.push(TSS05_ID.into());
        }
        assert_eq!(crate::sr1fix57::endgame_next(&d), Some("tss05"));
    }

    /// The retail data behind the table (packs next to the repo).
    #[test]
    fn phone114_retail_strings() {
        let dir = std::env::var("STILWATER_PACKS").map(std::path::PathBuf::from).ok().or_else(crate::audio::default_packs_dir);
        let Some(packs) = dir.and_then(|d| sr_formats::vpp::PackSet::open_dir(&d).ok()) else { eprintln!("no packs"); return };
        let s = packs.read("US_Strings.txt").map(|b| crate::mission::defs::Strings::parse(&b)).unwrap_or_default();
        assert_eq!(s.get("HUD_ANSWER_CELL"), Some("Press %s to answer cell."));
        for c in CALLS {
            let t = s.get(c.sub).map(split_sub);
            println!("phone114 {} {} sub {:?}", c.id, c.cue, t.as_ref().map(|(x, ms)| (x.chars().take(50).collect::<String>(), *ms)));
            assert!(t.is_some(), "{} subtitle {}", c.id, c.sub);
        }
    }
}

#[cfg(test)]
mod phone114_probe {
    /// phone114 probe: retail voice.xtbl conversations, US_Strings keys, VOC_SP cue lengths for the phone calls.
    #[test]
    fn phone114_probe_retail() {
        let dir = std::env::var("STILWATER_PACKS").map(std::path::PathBuf::from).ok().or_else(crate::audio::default_packs_dir);
        let Some(packs) = dir.and_then(|d| sr_formats::vpp::PackSet::open_dir(&d).ok()) else { eprintln!("no packs"); return };
        let mut out = String::new();
        for name in ["voice.xtbl", "cell_phone.xtbl", "hud.xtbl"] {
            match packs.read(name) {
                Ok(b) => {
                    let s = String::from_utf8_lossy(&b).replace('\r', "");
                    out += &format!("=== {name} {} bytes\n", s.len());
                    for (i, l) in s.lines().enumerate() {
                        let u = l.to_ascii_uppercase();
                        if ["PHONE", "HUGHES", "WHEEL", "CELL", "BUYCLOTH", "INTRO"].iter().any(|k| u.contains(k)) {
                            out += &format!("{i}: {}\n", l.trim());
                        }
                    }
                    if name == "voice.xtbl" { out += &s.chars().take(6000).collect::<String>(); out += "\n"; }
                }
                Err(e) => out += &format!("=== {name}: {e}\n"),
            }
        }
        if let Ok(b) = packs.read("US_Strings.txt") {
            let t = if b.len() > 1 && b[0] == 0xFF { String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()) } else { String::from_utf8_lossy(&b).into_owned() };
            out += "=== US_Strings\n";
            for l in t.lines() {
                let u = l.to_ascii_uppercase();
                let k = u.split('=').next().unwrap_or("");
                if ["PHONE", "HUGHES", "WHEEL", "ANSWER", "CELL", "BUYCLOTH", "3SS5", "UNL_TSS01", "UNL_DESC_TSS01", "INCOMING", "CALL"].iter().any(|x| k.contains(x)) {
                    out += &format!("{}\n", l.trim_end());
                }
            }
        }
        match crate::audio::load_bank(&packs, "VOC_SP") {
            Ok(mut st) => {
                for c in ["VOC_HUGHES_3SS5_PHONE_1", "VOC_HUGHES_3SS5PHONE_1", "VOC_JULIUS_BUYCLOTH_1", "VOC_JULIUS_3SS1_PHONE", "VOC_TROY_STRONGHOLD_1", "TROY_STRHOLD_COMPLETE_1", "VOC_JULIUS_3SS2PHONE_1", "VOC_DEX_LC9PHONE_1", "VOC_LIN_WR1PHONE1_1"] {
                    match st.load_variant("VOC_SP", c, 0) {
                        Ok(cl) => out += &format!("cue {c}: {:.2} s ({} Hz, gain {:.2})\n", cl.pcm.len() as f32 / cl.sample_rate.max(1) as f32, cl.sample_rate, st.cue_gain("VOC_SP", c)),
                        Err(e) => out += &format!("cue {c}: ERR {e}\n"),
                    }
                }
            }
            Err(e) => out += &format!("VOC_SP: {e}\n"),
        }
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s114/phone114/probe.txt");
        let _ = std::fs::write(&p, &out);
        println!("phone114 probe -> {} ({} bytes)", p.display(), out.len());
    }
}
