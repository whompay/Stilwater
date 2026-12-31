// SPDX-License-Identifier: Apache-2.0
//! s10-newgame_e2e + flow11: deterministic end-to-end New Game smoke driver.
//! Legal -> Title -> Main (NEW GAME via Accept) -> Creator (default + changed look) -> BEGIN GAME ->
//! tss_intro (captures at several scene times via seek) -> skip -> prologue gameplay.
//! Each stage dwells long enough for streaming to settle before its capture (flow11).

use crate::cutscene::Cutscene;
use crate::frontend::{MenuKey, Screen};

/// flow11: last stage reached, read by the wall-clock watchdog in app.rs.
pub static LAST_STAGE: std::sync::Mutex<&'static str> = std::sync::Mutex::new("startup");

pub fn last_stage() -> &'static str { LAST_STAGE.lock().map(|g| *g).unwrap_or("?") }

#[derive(Debug, Clone)]
pub enum Command {
    Menu(MenuKey),
    /// Keep the creator's current look (after the real PRESETS key path) and change hair + one slider.
    TweakCreatorLook { hair: &'static str, slider: &'static str, value: f32 },
    CreatorStart,
    SeekIntro(f32),
    SkipIntro,
    /// play16: put the player on the tss01 start marker (the mission starts on contact).
    WarpToMission,
    /// play16: the nearest kill-marked mission NPC takes a fatal hit through the combat hit path.
    MissionKill,
    /// play17: STILWATER_FLOW_TSS01=human: real input on the nearest kill-marked thug
    /// (face it, hold W until in reach, LMB through the melee path). `engage` false = release W.
    Fight { press: bool, engage: bool },
    /// perf147 (#255 QA): STILWATER_FLOW147=load: main menu -> load the quicksave (menu6_load path).
    Load147,
}

/// play16: what the flow test sees of the story mission each frame.
#[derive(Debug, Clone, Default)]
pub struct MissionProbe {
    pub name: String,
    pub active: bool,
    pub cutscene: Option<String>,
    pub markers: usize,
    pub objective: String,
    pub success: bool,
    pub failure: Option<String>,
    pub completed: bool,
    pub health: f32,
}

/// play16: STILWATER_FLOW_TSS01=win|lose continues the flow test into the first mission.
fn tss01_mode() -> Option<String> {
    std::env::var("STILWATER_FLOW_TSS01").ok().map(|v| v.to_ascii_lowercase()).filter(|v| v == "win" || v == "lose" || v == "human")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Legal,
    Title,
    Main,
    Creator,
    Intro,
    Gameplay,
    Mission1, // play16
    Done,
}

/// Scene times (s) captured in tss_intro: out/flow_tss_<t>.png. Override with STILWATER_FLOW_INTRO="5,15,...".
const INTRO_TIMES: [(f32, &str); 8] = [
    (5.0, "tss_005"), (15.0, "tss_015"), (18.0, "tss_018"), (32.0, "tss_032"),
    (49.0, "tss_049"), (65.6, "tss_066"), (100.0, "tss_100"), (120.0, "tss_120"),
];

/// Seconds to dwell in each stage before acting (lets world streaming / fades settle).
const DWELL_MENU: f32 = 1.5;

/// perf147 (#255 QA): STILWATER_FLOW147=1 = extra captures 0.1-2.5 s after the creator opens (set 0) / gameplay starts (set 1).
fn early147(set: usize, t: f32) -> Option<&'static str> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_FLOW147").is_ok_and(|v| v.trim() == "1" || v.trim() == "load")) { return None; }
    static K: [std::sync::atomic::AtomicUsize; 2] = [std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0)];
    const T: [f32; 5] = [0.1, 0.5, 1.0, 2.0, 2.9];
    const L: [[&str; 5]; 2] = [["c147_01", "c147_05", "c147_10", "c147_20", "c147_29"], ["g147_01", "g147_05", "g147_10", "g147_20", "g147_29"]];
    let k = K[set].load(std::sync::atomic::Ordering::Relaxed);
    if k < T.len() && t >= T[k] {
        K[set].store(k + 1, std::sync::atomic::Ordering::Relaxed);
        return Some(L[set][k]);
    }
    None
}
const DWELL_MAIN: f32 = 4.0;
const DWELL_CREATOR: f32 = 3.0;
const STAGE_TIMEOUT: f32 = 60.0;

/// Drives the same public frontend/cutscene actions used by keyboard input.
pub struct FlowTest {
    stage: Stage,
    stage_seconds: f32,
    total_seconds: f32,
    step: u32,
    intro_loaded_at: Option<f32>,
    capture: Option<&'static str>,
    failed: Option<String>,
    /// front14: boot logo movies are playing (set by the app each frame).
    pub booting: bool,
    boot_shots: u8,
    m_cs: Vec<String>, // play16: mission cutscenes seen
    m_cs_t: f32,
    m_fight_t: f32,
    m_kill_t: f32,
    m_shots: u32,
    m_press_t: f32, // play17
    m_done_t: f32, // play17
    m_next_t: f32, // play17
    gamesel105: bool, // flow105: NEW GAME > SAINTS ROW choice confirmed
}

impl Default for FlowTest {
    fn default() -> Self { Self::new() }
}

impl FlowTest {
    pub fn new() -> Self {
        Self { stage: Stage::Legal, stage_seconds: 0.0, total_seconds: 0.0, step: 0, intro_loaded_at: None, capture: None, failed: None, booting: false, boot_shots: 0, m_cs: Vec::new(), m_cs_t: 0.0, m_fight_t: 0.0, m_kill_t: 0.0, m_shots: 0, m_press_t: 0.0, m_done_t: 0.0, m_next_t: 0.0, gamesel105: false }
    }

    pub fn take_capture(&mut self) -> Option<&'static str> { self.capture.take() }
    pub fn failed(&self) -> Option<&str> { self.failed.as_deref() }
    pub fn done(&self) -> bool { self.stage == Stage::Done }

    fn transition(&mut self, next: Stage, label: &'static str) {
        log::info!("flow-test transition: {:?} -> {:?} at {:.2}s (stage took {:.2}s)", self.stage, next, self.total_seconds, self.stage_seconds);
        self.stage = next;
        self.stage_seconds = 0.0;
        self.step = 0;
        if let Ok(mut g) = LAST_STAGE.lock() { *g = label; }
    }

    fn shot(&mut self, label: &'static str) {
        self.capture = Some(label);
        self.step += 1;
    }

    fn fail(&mut self, msg: String) {
        log::error!("flow-test FAILED: {msg}");
        self.failed = Some(msg);
    }

    /// Returns at most one input/action per frame. A capture requested here is written by the same frame's render.
    pub fn tick(&mut self, dt: f32, screen: Screen, intro: Option<&Cutscene>) -> Option<Command> {
        if self.failed.is_some() || self.done() { return None; }
        let dt = dt.clamp(0.0, 0.25);
        self.stage_seconds += dt;
        self.total_seconds += dt;
        // motion12: a full live intro (STILWATER_FLOW_FULL_INTRO) is 134 s long.
        let limit = if self.stage == Stage::Intro && std::env::var_os("STILWATER_FLOW_FULL_INTRO").is_some() { 200.0 } else if self.stage == Stage::Mission1 { if tss01_mode().as_deref() == Some("human") { 220.0 } else { 100.0 } } else { STAGE_TIMEOUT };
        if self.stage_seconds > limit {
            self.fail(format!("stuck in {:?} (screen {:?}) for {:.1}s", self.stage, screen, self.stage_seconds));
            return None;
        }
        let t = self.stage_seconds;
        match self.stage {
            // front14: boot logos (THQ ~5 s, Volition ~7.6 s) play before the legal art: capture both, no keys.
            Stage::Legal if screen == Screen::Legal && self.booting => {
                if self.boot_shots == 0 && t >= 1.5 { self.boot_shots = 1; self.capture = Some("boot_thq"); }
                if self.boot_shots == 1 && t >= 8.5 { self.boot_shots = 2; self.capture = Some("boot_volition"); }
                self.stage_seconds = self.stage_seconds.min(30.0);
                None
            }
            // s27: retail boot skips legal/title -> main menu directly.
            Stage::Legal | Stage::Title if screen == Screen::Main => {
                self.transition(Stage::Main, "main");
                None
            }
            Stage::Legal if screen == Screen::Legal => {
                if self.boot_shots > 0 && self.step == 0 && self.boot_shots < 3 { self.boot_shots = 3; self.stage_seconds = 0.0; return None; }
                if self.step == 0 && t >= 1.0 { self.shot("legal"); return None; }
                if self.step == 1 && t >= DWELL_MENU { self.transition(Stage::Title, "title"); return Some(Command::Menu(MenuKey::Accept)); }
                None
            }
            Stage::Title if screen == Screen::Title => {
                if self.step == 0 && t >= 1.0 { self.shot("title"); return None; }
                if self.step == 1 && t >= DWELL_MENU { self.transition(Stage::Main, "main"); return Some(Command::Menu(MenuKey::Accept)); }
                None
            }
            Stage::Main if screen == Screen::Main => {
                if self.step == 0 && t >= DWELL_MAIN { self.shot("main"); return None; }
                if self.step == 1 && t >= DWELL_MAIN + 0.3 && std::env::var("STILWATER_FLOW147").is_ok_and(|v| v.trim() == "load") {
                    self.transition(Stage::Gameplay, "gameplay"); // perf147: quickload instead of NEW GAME
                    return Some(Command::Load147);
                }
                if self.step == 1 && t >= DWELL_MAIN + 0.3 {
                    // Row 0 = NEW GAME: the real Accept path (not a synthetic action).
                    self.transition(Stage::Creator, "creator");
                    return Some(Command::Menu(MenuKey::Accept));
                }
                None
            }
            Stage::Main if screen != Screen::Main && self.stage_seconds > 1.0 => {
                self.fail(format!("main menu left to {screen:?} unexpectedly")); None
            }
            // flow105: since gamesel56 NEW GAME opens the SAINTS ROW / SAINTS ROW 2 choice (still screen Main);
            // the old script never confirmed it -> 'stuck in Creator (screen Main)'. Accept row 0 = SAINTS ROW.
            Stage::Creator if screen == Screen::Main && !self.gamesel105 && t >= 0.5 => {
                self.gamesel105 = true;
                log::info!("flow-test: game choice -> SAINTS ROW (flow105)");
                Some(Command::Menu(MenuKey::Accept))
            }
            Stage::Creator if screen == Screen::Creator => {
                if let Some(l) = early147(0, t) { self.capture = Some(l); return None; } // perf147 LODWAIT147 QA
                if self.step == 0 && t >= DWELL_CREATOR { self.shot("creator_default"); return None; }
                // Real key path: Down -> "African American", Accept applies preset black1.
                if self.step == 1 && t >= DWELL_CREATOR + 0.3 { self.step += 1; return Some(Command::Menu(MenuKey::Down)); }
                if self.step == 2 && t >= DWELL_CREATOR + 0.6 { self.step += 1; return Some(Command::Menu(MenuKey::Accept)); }
                if self.step == 3 && t >= DWELL_CREATOR + 0.9 {
                    self.step += 1;
                    log::info!("flow-test creator: preset via Down+Accept, then hair=afro slider.fat=0.72");
                    return Some(Command::TweakCreatorLook { hair: "afro", slider: "fat", value: 0.72 });
                }
                if self.step == 4 && t >= DWELL_CREATOR + 2.5 { self.shot("creator"); return None; }
                if self.step == 5 && t >= DWELL_CREATOR + 2.8 {
                    self.transition(Stage::Intro, "tss_intro");
                    return Some(Command::CreatorStart);
                }
                None
            }
            Stage::Intro if screen == Screen::InGame => {
                let Some(c) = intro else {
                    if t > 1.0 {
                        log::warn!("flow-test: no intro cutscene running (STILWATER_NO_INTRO?)");
                        self.transition(Stage::Gameplay, "gameplay");
                    }
                    return None;
                };
                if self.step == 0 && t >= 0.1 { self.shot("tss_loading"); return None; }
                if let Some(e) = c.error.as_ref() { self.fail(format!("tss_intro loader error: {e}")); return None; } // s11-rev_flow P6
                if c.loading() { return None; }
                let loaded_at = *self.intro_loaded_at.get_or_insert_with(|| {
                    log::info!("flow-test timing: tss_intro loaded {:.2}s after BEGIN GAME", t);
                    t
                });
                // flow11: first let it PLAY live for 10 s (user OOM was 2 s into live playback), captures at 2 and 10 s.
                let since = t - loaded_at;
                if self.step == 1 { if since >= 2.0 { self.shot("tss_live_02"); } return None; }
                if self.step == 2 { if since >= 10.0 { self.shot("tss_live_10"); } return None; }
                // motion12: STILWATER_FLOW_FULL_INTRO=1 plays the whole intro live (60 FPS + audio-sync check), no seeks.
                if std::env::var_os("STILWATER_FLOW_FULL_INTRO").is_some() {
                    if !c.finished() { return None; }
                    self.transition(Stage::Gameplay, "gameplay");
                    return None;
                }
                // step 3..: odd = seek, even = capture (after 0.4 s so poses/fades settle)
                let times = intro_times();
                let k = (self.step as usize).saturating_sub(3) / 2;
                if k < times.len() {
                    let (when, label) = times[k];
                    let since = since - 10.0;
                    if self.step % 2 == 1 && since >= 0.5 + k as f32 * 0.8 {
                        self.step += 1;
                        return Some(Command::SeekIntro(when));
                    }
                    if self.step % 2 == 0 && since >= 0.9 + k as f32 * 0.8 {
                        self.shot(label);
                    }
                    return None;
                }
                if !c.finished() {
                    if self.step as usize == 3 + 2 * times.len() {
                        self.step += 1;
                        log::info!("flow-test: tss_intro skip");
                        return Some(Command::SkipIntro);
                    }
                    return None;
                }
                self.transition(Stage::Gameplay, "gameplay");
                None
            }
            Stage::Gameplay if screen == Screen::InGame => {
                if let Some(l) = early147(1, t) { self.capture = Some(l); return None; } // perf147 LODWAIT147 QA
                if self.step == 0 { self.shot("gameplay_first"); return None; }
                if self.step == 1 && t >= 2.5 { self.shot("gameplay"); return None; }
                // front15: retail objective "go to the church" appears 9 s after the handoff (fade 1 + save tutorial 3 + delay 5).
                if self.step == 2 && t >= 11.0 { self.shot("gameplay_obj"); return None; }
                // hud33: STILWATER_FLOW_OBJ33=1 keeps watching the retail help line fade (7 s) + stay gone.
                if std::env::var_os("STILWATER_FLOW_OBJ33").is_some() && (3..9).contains(&self.step) {
                    let k = self.step - 3;
                    const L: [&str; 6] = ["gameplay_obj33_0", "gameplay_obj33_1", "gameplay_obj33_2", "gameplay_obj33_3", "gameplay_obj33_4", "gameplay_obj33_5"];
                    if t >= 13.0 + k as f32 * 2.5 { self.shot(L[k as usize]); }
                    return None;
                }
                if self.step >= 3 && t >= 11.1 {
                    if tss01_mode().is_some() { self.transition(Stage::Mission1, "tss01"); } else { self.transition(Stage::Done, "done"); }
                }
                None
            }
            _ => None,
        }
    }
}

impl FlowTest {
    /// play16: the tss01 stage (call every frame after `tick`). Warp to the start marker, capture + skip
    /// each mission cutscene, then win (kill the marked thugs one by one through the combat hit path)
    /// or lose (stand and take the punches: retail on_damage 25% -> scene02 -> success).
    pub fn tick_mission(&mut self, dt: f32, p: &MissionProbe) -> Option<Command> {
        if self.stage != Stage::Mission1 || self.failed.is_some() { return None; }
        let mode = tss01_mode().unwrap_or_default();
        let t = self.stage_seconds;
        let dt = dt.clamp(0.0, 0.25);
        if let Some(f) = &p.failure {
            let f = f.clone();
            log::error!("E2E tss01 FAIL mission failure {f}");
            self.fail(format!("tss01 failed: {f}"));
            return None;
        }
        if self.step > 0 && p.name != "tss01" {
            // play16: tss01_success -> mission_start(tss01a) replaced the mission: the chain worked.
            // play17: watch the next mission (tss01a) start and show its first objective.
            self.m_next_t += dt;
            if self.m_next_t <= dt + 1e-6 {
                log::info!("E2E tss01 chain: next mission {} armed (active {}) at {t:.1}s", p.name, p.active);
            }
            if self.m_next_t >= 15.0 || (p.active && !p.objective.is_empty() && self.m_next_t >= 2.0) { // front24: was 5 s - tss01a's first objective comes ~5 s in
                log::info!("E2E next mission {}: active {} objective '{}' markers {} cutscene {:?}", p.name, p.active, p.objective, p.markers, p.cutscene);
                self.capture = Some("m1_next");
                self.transition(Stage::Done, "done");
            }
            return None;
        }
        if p.success || p.completed {
            // play17: capture 2.5 s after success (past the fade: MISSION COMPLETE on screen).
            self.m_done_t += dt;
            if self.m_shots < 100 && self.m_done_t >= 2.5 {
                self.m_shots = 100;
                self.capture = Some("m1_done");
                log::info!("E2E tss01 PASS ({mode}) at {t:.1}s: cutscenes {:?}, health {:.0}%", self.m_cs, p.health * 100.0);
                return None;
            }
            if p.completed { self.transition(Stage::Done, "done"); }
            return None;
        }
        if self.step == 0 {
            self.step = 1;
            if p.name != "tss01" { self.fail(format!("tss01: armed mission is {}", p.name)); return None; }
            log::info!("flow-test tss01: warp to start marker");
            return Some(Command::WarpToMission);
        }
        if !p.active {
            if t > 15.0 { self.fail("tss01 did not start 15 s after the warp".into()); }
            return None;
        }
        if let Some(cs) = &p.cutscene {
            if mode == "human" && self.m_cs.last() != Some(cs) {
                // play17: let go of W before the cutscene owns the screen.
                self.m_cs.push(cs.clone());
                log::info!("flow-test tss01: cutscene {cs} at {t:.1}s");
                self.m_cs_t = dt;
                return Some(Command::Fight { press: false, engage: false });
            }
            if self.m_cs.last() != Some(cs) {
                log::info!("flow-test tss01: cutscene {cs} at {t:.1}s");
                self.m_cs.push(cs.clone());
                self.m_cs_t = 0.0;
            }
            self.m_cs_t += dt;
            // Capture 4 s in, skip at 5 s (real Space path).
            if self.m_cs_t >= 4.0 && self.m_cs_t - dt < 4.0 {
                self.capture = Some(match self.m_cs.len() { 1 => "m1_cs1", 2 => "m1_cs2", _ => "m1_cs3" });
                return None;
            }
            if self.m_cs_t >= 5.0 && self.m_cs_t - dt < 5.0 { return Some(Command::SkipIntro); }
            return None;
        }
        if p.markers == 0 {
            if mode == "human" { return Some(Command::Fight { press: false, engage: false }); }
            return None;
        }
        self.m_fight_t += dt;
        let ft = self.m_fight_t;
        if ft >= 2.0 && ft - dt < 2.0 {
            log::info!("flow-test tss01: fight, objective '{}', {} marked, health {:.0}%", p.objective, p.markers, p.health * 100.0);
            self.capture = Some("m1_fight");
            return None;
        }
        if ft >= 4.0 && ft - dt < 4.0 {
            self.capture = Some("m1_fight4"); // play17: mid exchange
            return None;
        }
        if ft >= 8.0 && ft - dt < 8.0 {
            log::info!("flow-test tss01: fight 8 s, {} marked, health {:.0}%", p.markers, p.health * 100.0);
            self.capture = Some("m1_fight8");
            return None;
        }
        if mode == "human" && ft >= 1.0 {
            // play17: mash LMB every 0.25 s once in reach (the app decides reach).
            self.m_press_t += dt;
            let press = self.m_press_t >= 0.25;
            if press { self.m_press_t = 0.0; }
            if (ft * 2.0) as i32 != ((ft - dt) * 2.0) as i32 {
                log::info!("E2E tss01 human: fight {ft:.1}s, {} marked, health {:.0}%", p.markers, p.health * 100.0);
            }
            return Some(Command::Fight { press, engage: true });
        }
        if mode == "win" && ft >= 9.0 && t - self.m_kill_t > 1.5 {
            self.m_kill_t = t;
            return Some(Command::MissionKill);
        }
        None
    }
}

fn intro_times() -> Vec<(f32, &'static str)> {
    let Ok(v) = std::env::var("STILWATER_FLOW_INTRO") else { return INTRO_TIMES.to_vec() };
    v.split(',')
        .filter_map(|s| s.trim().parse::<f32>().ok())
        .map(|t| (t, &*Box::leak(format!("tss_{:03}", t.round() as i32).into_boxed_str())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_in_legal_without_capture() {
        let mut f = FlowTest::new();
        assert_eq!(f.take_capture(), None);
        assert!(!f.done());
        for _ in 0..5 { assert!(f.tick(0.25, Screen::Legal, None).is_none()); }
        assert_eq!(f.take_capture(), Some("legal"));
    }
}
