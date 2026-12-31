//! fin112 (s112, SR1_ISSUES #12 follow-up): the retail ending before the final story missions.
//! Retail mission_global.lua tss03_main (VERIFIED, _engine_scratch/s49/lua/mission_global.lua l.765):
//!   wait wr09 complete + get_hood_owned_percentage() >= 1.0, cutscene_play("tss_final01"),
//!   teleport("#PLAYER#", "mission_start_tss03"), credits_abbr_roll(), yacht_set_state(1), mission_unlock("tss03").
//! Here: when lc10 + vk09 + wr09 are done (END111 rule; the hood-100% gate is NOT applied, USER wants the game
//! completable) and the ending was not shown yet, tss_final01 plays (cs_tss_final01.vpp_xbox2), the player is put
//! at mission_start_tss03 (3 m off the marker, like the F9 warp, so tss03 does not start by itself - GUESSED), tss03
//! is armed and the abbreviated credits roll (retail credits_full.xtbl in misc.vpp_xbox2, each heading's
//! FormatShort column: Omit / Role - Name / Columns / Music; "abbr" = FormatShort is GUESSED). Space / Enter skips.
//! Shown-once flag = pseudo record "tss_final01" in Saves::missions_done (saved as a completed MissionRecord, so it
//! survives save / load and New Game clears it); a save with tss03 already done never plays it.
//! STILWATER_FIN112=0 = old (END111: tss03 armed at once, no cutscene, no credits).
//! QA: STILWATER_FIN112_QA=<label prefix> takes screenshots (cutscene, credits, after) through the live-shot path;
//! STILWATER_FIN112_SPEED=<px per s at 720p> credits scroll speed (default 70, GUESSED).

use super::Running;
use std::cell::RefCell;
use std::sync::mpsc::Receiver;
use winit::keyboard::KeyCode;

pub(crate) fn on() -> bool {
    crate::sr1fix57::fin112_on()
}

/// fin112: missions_done pseudo id that remembers the ending was shown.
pub(crate) const SEEN_ID: &str = crate::sr1fix57::FIN112_SEEN;
const CUTSCENE: &str = "tss_final01";

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Phase {
    #[default]
    Idle,
    Cutscene,
    Credits(f32),
    After(f32),
}

#[derive(Default)]
struct State {
    phase: Phase,
    wait: f32,
    credits: Option<Credits>,
    rx: Option<Receiver<Option<Credits>>>,
    skip_down: bool,
    shots: Vec<f32>,
}

thread_local! {
    static ST: RefCell<State> = RefCell::new(State::default());
}

// ---------------------------------------------------------------- credits data

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Section(String),
    Heading(String),
    /// Role - Name: (role / desc, name)
    Pair(String, String),
    One(String),
    Small(String),
    Two(String, String),
}

#[derive(Clone, Debug)]
struct Line {
    y: f32,
    kind: Kind,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Credits {
    lines: Vec<Line>,
    height: f32,
}

fn unescape(s: &str) -> String {
    s.trim().replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// Inner text of each `<tag>...</tag>` (not nested in itself).
fn blocks<'a>(s: &'a str, tag: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(a) = rest.find(&open) {
        let body = &rest[a + open.len()..];
        let Some(b) = body.find(&close) else { break };
        out.push(&body[..b]);
        rest = &body[b + close.len()..];
    }
    out
}

fn tag(s: &str, t: &str) -> Option<String> {
    blocks(s, t).first().map(|v| unescape(v)).filter(|v| !v.is_empty())
}

/// Word wrap by character count (no font at parse time; ~0.5 em per char GUESSED).
fn wrap(s: &str, max: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for w in s.split_whitespace() {
        if !cur.is_empty() && cur.chars().count() + 1 + w.chars().count() > max {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(w);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

// layout units: pixels at 720p
const SEC_PX: f32 = 34.0;
const HEAD_PX: f32 = 26.0;
const BODY_PX: f32 = 21.0;
const SMALL_PX: f32 = 17.0;

fn size(k: &Kind) -> f32 {
    match k {
        Kind::Section(_) => SEC_PX,
        Kind::Heading(_) => HEAD_PX,
        Kind::Small(_) => SMALL_PX,
        _ => BODY_PX,
    }
}

/// Retail credits_full.xtbl -> abbreviated roll (each heading's FormatShort).
pub(crate) fn parse(xml: &str) -> Credits {
    let table = blocks(xml, "Table").first().copied().unwrap_or(xml);
    let mut kinds: Vec<(f32, Kind)> = Vec::new(); // (gap before, kind)
    for sec in blocks(table, "Section") {
        let head_at = sec.find("<Headings>").unwrap_or(sec.len());
        let title = tag(&sec[..head_at], "SectionTitle1");
        let mut lines: Vec<(f32, Kind)> = Vec::new();
        for h in blocks(sec, "Heading") {
            let fmt = tag(h, "FormatShort").unwrap_or_else(|| "Omit".into());
            if fmt.eq_ignore_ascii_case("Omit") {
                continue;
            }
            let els: Vec<(String, Option<String>)> = blocks(h, "Element").iter().filter_map(|e| Some((tag(e, "Name")?, tag(e, "Desc")))).collect();
            if els.is_empty() {
                continue;
            }
            let mut first_gap = 36.0;
            for t in [tag(h, "HeadingTitle1"), tag(h, "HeadingTitle2")].into_iter().flatten() {
                lines.push((first_gap, Kind::Heading(t)));
                first_gap = 4.0;
            }
            let mut gap = if first_gap > 4.0 { 24.0 } else { 14.0 };
            match fmt.as_str() {
                "Role - Name" => {
                    for (n, d) in els {
                        lines.push((gap, Kind::Pair(d.unwrap_or_default(), n)));
                        gap = 6.0;
                    }
                }
                "Music" => {
                    for (n, d) in els {
                        lines.push((gap, Kind::One(n)));
                        for l in wrap(&d.unwrap_or_default(), 90) {
                            lines.push((2.0, Kind::Small(l)));
                        }
                        gap = 14.0;
                    }
                }
                _ => {
                    // Columns: two names per row; long entries (RADIO MUSIC song credits) wrapped on their own.
                    let mut pend: Option<String> = None;
                    for (n, _) in els {
                        if n.chars().count() > 34 {
                            if let Some(p) = pend.take() { lines.push((gap, Kind::One(p))); gap = 6.0; }
                            for (i, l) in wrap(&n, 90).into_iter().enumerate() {
                                lines.push((if i == 0 { gap.max(12.0) } else { 2.0 }, Kind::Small(l)));
                            }
                            gap = 12.0;
                        } else if let Some(p) = pend.take() {
                            lines.push((gap, Kind::Two(p, n)));
                            gap = 6.0;
                        } else {
                            pend = Some(n);
                        }
                    }
                    if let Some(p) = pend { lines.push((gap, Kind::One(p))); }
                }
            }
        }
        if lines.is_empty() {
            continue;
        }
        if let Some(t) = title {
            kinds.push((90.0, Kind::Section(t)));
        } else if let Some(l) = lines.first_mut() {
            l.0 = l.0.max(70.0);
        }
        kinds.extend(lines);
    }
    let mut y = 0.0;
    let mut out = Vec::new();
    for (gap, k) in kinds {
        y += gap;
        out.push(Line { y, kind: k.clone() });
        y += size(&k) * 1.2;
    }
    Credits { lines: out, height: y }
}

fn load_credits(dir: Option<std::path::PathBuf>) -> Receiver<Option<Credits>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new().name("fin112-credits".into()).spawn(move || {
        let c = (|| {
            let packs = sr_formats::vpp::PackSet::open_dir(&dir?).ok()?;
            let b = packs.read("credits_full.xtbl").ok()?;
            Some(parse(&String::from_utf8_lossy(&b)))
        })();
        match &c {
            Some(c) => log::info!("fin112: credits_full.xtbl -> {} lines (abbr = FormatShort), {:.0} px at 720p", c.lines.len(), c.height),
            None => log::warn!("fin112: credits_full.xtbl not read - no credits roll"),
        }
        let _ = tx.send(c);
    });
    rx
}

fn speed() -> f32 { if crate::envc146::on() { static C146: std::sync::OnceLock<f32> = std::sync::OnceLock::new(); return *C146.get_or_init(speed_raw146); } speed_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn speed_raw146() -> f32 {
    std::env::var("STILWATER_FIN112_SPEED").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(70.0)
}

/// Credits quads for time `t` (black screen, text rolls up). None once finished.
fn credits_quads(hud: &sr_ui::Hud, c: &Credits, t: f32, w: f32, h: f32) -> Vec<sr_ui::UiQuad> {
    use sr_ui::{Align, UiQuad};
    let mut q = vec![UiQuad::solid(0.0, 0.0, w, h, [0.0, 0.0, 0.0, (t / 0.6).clamp(0.0, 1.0)])];
    let Some(f) = hud.font_subtitle.as_ref().or(hud.font_big.as_ref()).or(hud.font_debug.as_ref()) else { return q };
    let s = h / 720.0;
    let cx = w * 0.5;
    let y0 = h - (t - 0.6).max(0.0) * speed() * s;
    let gold = [0.96, 0.78, 0.30, 1.0];
    let white = [1.0, 1.0, 1.0, 1.0];
    let grey = [0.72, 0.72, 0.72, 1.0];
    for l in &c.lines {
        let px = size(&l.kind) * s;
        let y = y0 + l.y * s;
        if y < -px * 2.0 || y > h + px {
            continue;
        }
        match &l.kind {
            Kind::Section(t) => sr_ui::text(&mut q, f, t, cx, y, px, gold, Align::Center),
            Kind::Heading(t) => sr_ui::text(&mut q, f, t, cx, y, px, gold, Align::Center),
            Kind::Pair(d, n) => {
                if d.is_empty() {
                    sr_ui::text(&mut q, f, n, cx, y, px, white, Align::Center);
                } else {
                    sr_ui::text(&mut q, f, d, cx - 14.0 * s, y, px, grey, Align::Right);
                    sr_ui::text(&mut q, f, n, cx + 14.0 * s, y, px, white, Align::Left);
                }
            }
            Kind::One(n) => sr_ui::text(&mut q, f, n, cx, y, px, white, Align::Center),
            Kind::Small(n) => sr_ui::text(&mut q, f, n, cx, y, px, grey, Align::Center),
            Kind::Two(a, b) => {
                sr_ui::text(&mut q, f, a, cx - 200.0 * s, y, px, white, Align::Center);
                sr_ui::text(&mut q, f, b, cx + 200.0 * s, y, px, white, Align::Center);
            }
        }
    }
    sr_ui::text(&mut q, f, "Space / Enter: skip", w - 24.0 * s, h - 40.0 * s, 16.0 * s, [0.6, 0.6, 0.6, 0.8], Align::Right);
    q
}

fn credits_len(c: &Credits) -> f32 {
    0.6 + (720.0 + c.height + 40.0) / speed().max(1.0)
}

fn qa_prefix() -> Option<String> {
    std::env::var("STILWATER_FIN112_QA").ok().filter(|v| !v.trim().is_empty())
}

impl Running {
    fn fin112_done(&self, id: &str) -> bool {
        self.saves.missions_done.iter().any(|d| d.eq_ignore_ascii_case(id))
    }

    /// fin112: credits on screen (no player control, the world is hidden behind them).
    pub(super) fn end112_busy(&self) -> bool {
        on() && ST.with(|s| matches!(s.borrow().phase, Phase::Credits(_)))
    }

    /// fin112: the credits overlay while they roll.
    pub(super) fn end112_overlay(&self) -> Option<Vec<sr_ui::UiQuad>> {
        if !on() {
            return None;
        }
        ST.with(|s| {
            let s = s.borrow();
            let Phase::Credits(t) = s.phase else { return None };
            let (w, h) = self.renderer.size();
            let empty = Credits::default();
            Some(credits_quads(&self.hud.hud, s.credits.as_ref().unwrap_or(&empty), t, w as f32, h as f32))
        })
    }

    fn end112_shot(&mut self, st: &mut State, t: f32, marks: &[f32], what: &str) {
        let Some(p) = qa_prefix() else { return };
        if let Some(&m) = marks.iter().find(|&&m| t >= m && !st.shots.contains(&(m + phase_key(what)))) {
            st.shots.push(m + phase_key(what));
            if self.melee_cap.is_none() {
                if let Some(d) = std::path::Path::new("out").join(&p).parent() { let _ = std::fs::create_dir_all(d); }
                self.melee_cap = Some(format!("{p}_{what}_{:03}", m as u32));
                log::info!("fin112 qa: shot {what} t {t:.1}");
            }
        }
    }

    /// fin112: once per frame (not in menus), after cutscene9_frame.
    pub(super) fn end112_frame(&mut self, dt: f32) {
        if !on() || !crate::sr1fix57::endgame111_on() {
            return;
        }
        let mut st = ST.with(|s| std::mem::take(&mut *s.borrow_mut()));
        self.end112_step(&mut st, dt);
        ST.with(|s| *s.borrow_mut() = st);
    }

    fn end112_step(&mut self, st: &mut State, dt: f32) {
        match st.phase {
            Phase::Idle => {
                let lanes = ["lc10", "vk09", "wr09"].iter().all(|m| self.fin112_done(m));
                let ready = lanes
                    && !self.fin112_done(SEEN_ID)
                    && !self.fin112_done("tss03")
                    && !self.mission.active()
                    && !self.mission.end_screen_active()
                    && self.cutscene.as_ref().is_none_or(|c| c.finished())
                    && self.player.active
                    && !self.death33.busy();
                st.wait = if ready { st.wait + dt } else { 0.0 };
                if st.wait > 2.0 {
                    st.wait = 0.0;
                    log::info!("fin112: lc10 + vk09 + wr09 done, ending not seen -> {CUTSCENE} + credits (hood-100% gate waived)");
                    self.cs_return_camera = Some((self.camera.pos, self.camera.yaw_deg, self.camera.pitch_deg, self.camera.fov_y_deg));
                    self.cutscene = Some(crate::cutscene::Cutscene::new(self.cs_packs.clone(), CUTSCENE));
                    st.rx = Some(load_credits(self.cs_packs.clone()));
                    st.phase = Phase::Cutscene;
                    st.shots.clear();
                }
            }
            Phase::Cutscene => {
                let (t, done, err) = match self.cutscene.as_ref().filter(|c| c.name.eq_ignore_ascii_case(CUTSCENE)) {
                    Some(c) => ((!c.finished() && !c.loading()).then_some(c.t), c.finished(), c.error.clone()),
                    None => (None, true, None),
                };
                if let Some(t) = t {
                    self.end112_shot(st, t, &[4.0, 20.0, 45.0, 80.0, 120.0], "cs");
                }
                if done {
                    if let Some(e) = err {
                        log::warn!("fin112: {CUTSCENE} failed: {e}");
                    }
                    // retail: teleport("#PLAYER#", "mission_start_tss03"), then credits, then mission_unlock("tss03")
                    self.saves.missions_done.push(SEEN_ID.to_owned());
                    let armed = crate::sr1fix57::arm_after_load(&mut self.mission, self.cs_packs.clone(), &self.saves.missions_done);
                    match self.mission.marker().filter(|_| armed.is_some()) {
                        Some((p, yaw)) => {
                            // 3 m off the start marker (F9 warp offset): the player must walk in to start tss03 (GUESSED).
                            crate::mission::Mission::teleport(&mut self.player, &mut self.camera, p + glam::Vec3::new(3.0, 0.0, 0.0), yaw);
                            log::info!("fin112: player at mission_start_tss03 {p:.1?}, armed {armed:?}");
                        }
                        None => log::warn!("fin112: no tss03 start marker (armed {armed:?})"),
                    }
                    st.phase = Phase::Credits(0.0);
                    st.skip_down = true;
                }
            }
            Phase::Credits(t) => {
                let got = st.rx.as_ref().and_then(|rx| rx.try_recv().ok());
                if let Some(c) = got {
                    st.credits = c;
                    st.rx = None;
                    if st.credits.is_none() {
                        st.phase = Phase::After(0.0); // no retail data: no roll
                        return;
                    }
                }
                let t = t + dt;
                self.end112_shot(st, t, &[2.0, 12.0, 30.0], "credits");
                let skip = self.keys.contains(&KeyCode::Space) || self.keys.contains(&KeyCode::Enter);
                let edge = skip && !st.skip_down;
                st.skip_down = skip;
                let len = st.credits.as_ref().map_or(f32::INFINITY, credits_len);
                if edge || t > len || (st.rx.is_none() && st.credits.is_none()) {
                    log::info!("fin112: credits end at {t:.1} s ({})", if edge { "skipped" } else { "rolled" });
                    self.keys.remove(&KeyCode::Space);
                    self.keys.remove(&KeyCode::Enter);
                    st.phase = Phase::After(0.0);
                } else {
                    st.phase = Phase::Credits(t);
                }
            }
            Phase::After(t) => {
                let t = t + dt;
                self.end112_shot(st, t, &[3.0, 8.0], "after");
                st.phase = if t > 10.0 { Phase::Idle } else { Phase::After(t) };
            }
        }
    }
}

fn phase_key(what: &str) -> f32 {
    match what {
        "cs" => 1000.0,
        "credits" => 2000.0,
        _ => 3000.0,
    }
}

#[cfg(test)]
mod fin112_tests {
    use super::*;

    #[test]
    fn fin112_parse() {
        let x = "<root><Table><Section><Name>CAST</Name><SectionTitle1>CAST</SectionTitle1><Headings>\
            <Heading><HeadingTitle1>STORY CHARACTERS</HeadingTitle1><FormatShort>Role - Name</FormatShort><Elements>\
            <Element><Name>Keith David</Name><Desc>Julius Little</Desc></Element></Elements></Heading>\
            <Heading><HeadingTitle1>DESIGN</HeadingTitle1><FormatShort>Omit</FormatShort><Elements>\
            <Element><Name>X</Name></Element></Elements></Heading>\
            <Heading><HeadingTitle1>RES</HeadingTitle1><FormatShort>Columns</FormatShort><Elements>\
            <Element><Name>A</Name></Element><Element><Name>B</Name></Element><Element><Name>C &amp; D</Name></Element></Elements></Heading>\
            </Headings></Section></Table><TableDescription><Element><Name>Name</Name></Element></TableDescription></root>";
        let c = parse(x);
        let k: Vec<Kind> = c.lines.iter().map(|l| l.kind.clone()).collect();
        assert_eq!(k, vec![
            Kind::Section("CAST".into()),
            Kind::Heading("STORY CHARACTERS".into()),
            Kind::Pair("Julius Little".into(), "Keith David".into()),
            Kind::Heading("RES".into()),
            Kind::Two("A".into(), "B".into()),
            Kind::One("C & D".into()),
        ]);
        assert!(c.height > 0.0);
    }

    /// Real retail table when the packfiles are there (extracted/packfiles next to the repo).
    #[test]
    fn fin112_retail_credits() {
        let dir = std::env::var("STILWATER_PACKS").map(std::path::PathBuf::from).ok().or_else(crate::audio::default_packs_dir);
        let Some(packs) = dir.and_then(|d| sr_formats::vpp::PackSet::open_dir(&d).ok()) else { eprintln!("no packs"); return };
        let Ok(b) = packs.read("credits_full.xtbl") else { eprintln!("no credits_full.xtbl"); return };
        let c = parse(&String::from_utf8_lossy(&b));
        let heads: Vec<&str> = c.lines.iter().filter_map(|l| if let Kind::Heading(h) | Kind::Section(h) = &l.kind { Some(h.as_str()) } else { None }).collect();
        println!("fin112 credits: {} lines, height {:.0} px, {:.0} s at speed {}; heads {heads:?}", c.lines.len(), c.height, credits_len(&c), speed());
        assert!(heads.contains(&"STORY CHARACTERS"));
        assert!(!heads.contains(&"PROGRAMMING"), "FormatShort Omit");
    }
}
