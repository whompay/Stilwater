// SPDX-License-Identifier: Apache-2.0
//! bowl161 (USER s161: "The goal is to get a fully working bowling alley where the player can play"): ten-pin bowling at
//! Gutter Ball Lanes (the s160 custom building, bowl_src/interior.py + furn.py). Child module of app.rs (reaches `Running`).
//!
//! Walk onto the approach of any of the 8 lanes, press E: $3 a game (marquee: "2 GAMES $5", GUESSED single price).
//! Keys (GUESSED, keyboard only): A / D move along the foul line, Q / E or Left / Right aim, Z / C or Down / Up hook,
//! hold Space = power meter (swings), release = bowl, Backspace = quit the game.
//! The ball and the pins are a small 2D simulation on the lane (u = across, + = local +X = engine -x, v = down the lane):
//! ball speed / aim / hook, gutters, impulse collisions ball-pin and pin-pin, a pin that gets moving faster than KNOCK
//! falls over (and keeps sliding and knocking others), pins off the deck fall into the pit. Pinsetter: fallen pins are
//! swept after the first ball, a full rack after the frame (10th frame: after a strike / spare). Standard scoring.
//! Every lane shows a standing rack (bowl_pin.swpm, `dyn pin` in bowling_furn.bld); the static pins of s160 are gone.
//! Layout numbers = interior.py (CX/CZ/Y0, lanes, pin spots). STILWATER_BOWL161=0 = off (no prompt, no racks drawn).
//! QA: STILWATER_BOWL161_QA=<lane 1..12>[:frames] = teleport there, start, auto-bowl, screenshots (labels via melee_cap).
//! bowl162 (USER s162): HUD = scorecard + meters top-left (mission/hud.rs bowl162_panel); the bowler carries the ball in the right
//! hand, walks up (retail gml1_bs_walk) and rolls it with the retail underhand toss (gml1_1h_rd_toss): the ball leaves the hand at
//! the clip's fastest forward hand speed (measured on the rig) and drops onto the lane; generated sounds (ball roll loop, release
//! thud, pin clacks, pins falling, gutter, pit, pinsetter sweep: no SR1 bowling audio exists, GUESSED synthesis); camera right of
//! the bowler, turned toward the lane. STILWATER_BOWL162=0 = s161 behaviour (centre bars, ball on the lane, no body clips, no sound).
use glam::{Mat4, Quat, Vec3};
use std::cell::RefCell;
#[path = "alley163.rs"]
pub(super) mod alley163; // alley163 (USER s163): bowlers, guests and staff in the alley
use std::sync::atomic::{AtomicBool, Ordering};
use winit::keyboard::KeyCode;

pub(super) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BOWL161").map_or(true, |v| v.trim() != "0")) && crate::mods175::feature("bowling") // mods175: MODS menu
}
/// mods175: bowling was turned off in the MODS menu: leave any game behind.
pub(super) fn reset175() {
    BUSY.store(false, Ordering::Relaxed);
    ST.with(|s| {
        let mut s = s.borrow_mut();
        s.game = None;
        s.near = None;
        s.xf.clear();
        s.hand_xf = None;
    });
}
/// bowl162 switch (default ON).
pub(super) fn on162() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BOWL162").map_or(true, |v| v.trim() != "0"))
}
pub(super) fn qa_on() -> bool {
    std::env::var("STILWATER_BOWL161_QA").is_ok_and(|v| !v.trim().is_empty())
}
static BUSY: AtomicBool = AtomicBool::new(false);
/// A game is running: the player stands still (app.rs steps the player with no keys, like an open store).
pub(super) fn busy() -> bool {
    BUSY.load(Ordering::Relaxed)
}

// ---------------------------------------------------------------- layout (interior.py)
const CX: f32 = -479.0; // b161b: was -480.5 (wider building)
const CZ: f32 = -32.5;
const Y0: f32 = -4.05;
const NL: usize = 8; // b161b: was 12
/// b161b: local X of the left edge of the lane block (interior.py LXA)
const LXA: f32 = -3.4;
const PITCH: f32 = 1.85;
const LW: f32 = 1.07;
const GW: f32 = 0.24;
const LANE_Y0: f32 = -2.5;
const LANE_Y1: f32 = 17.6; // b161b: was 14.0
const FOUL_Y: f32 = 1.5;
const HEAD_Y: f32 = 16.6; // b161b: was 13.2
const ZL: f32 = 0.25 + 0.015 + 0.01;
const PRICE: i64 = 3;

fn xc(i: usize) -> f32 {
    LXA + PITCH / 2.0 + i as f32 * PITCH
}
/// lane coordinates -> engine
fn eng(lane: usize, u: f32, v: f32, z: f32) -> Vec3 {
    Vec3::new(CX - (xc(lane) + u), Y0 + z, CZ + v)
}
fn spots() -> [(f32, f32); 10] {
    let s = 0.305;
    let mut o = [(0.0, 0.0); 10];
    let mut k = 0;
    for row in 0..4 {
        for j in 0..=row {
            o[k] = ((j as f32 - row as f32 / 2.0) * s, HEAD_Y + row as f32 * s * 0.866);
            k += 1;
        }
    }
    o
}

// ---------------------------------------------------------------- simulation
const BALL_R: f32 = 0.109;
const PIN_R: f32 = 0.06;
const PIN_H: f32 = 0.381;
const M_BALL: f32 = 6.5;
const M_PIN: f32 = 1.6;
/// A standing pin pushed faster than this falls over (GUESSED).
const KNOCK: f32 = 0.35;

#[derive(Clone, Copy, PartialEq, Debug)]
enum PinSt {
    Standing,
    Falling(f32),
    Down,
    Gone,
}
#[derive(Clone, Copy, Debug)]
struct Pin {
    u: f32,
    v: f32,
    vu: f32,
    vv: f32,
    st: PinSt,
    /// fall direction (lane u, v), unit
    dir: (f32, f32),
    /// standing at the start of this ball
    up0: bool,
}
impl Pin {
    fn new(u: f32, v: f32) -> Self {
        Pin { u, v, vu: 0.0, vv: 0.0, st: PinSt::Standing, dir: (0.0, 1.0), up0: true }
    }
    fn up(&self) -> bool {
        self.st == PinSt::Standing
    }
    /// collision centre: a lying pin's body centre is half a pin along its fall direction
    fn centre(&self) -> (f32, f32) {
        match self.st {
            PinSt::Down => (self.u + self.dir.0 * PIN_H * 0.45, self.v + self.dir.1 * PIN_H * 0.45),
            PinSt::Falling(t) => {
                let k = (t / 0.25).min(1.0) * 0.45;
                (self.u + self.dir.0 * PIN_H * k, self.v + self.dir.1 * PIN_H * k)
            }
            _ => (self.u, self.v),
        }
    }
    fn radius(&self) -> f32 {
        if self.st == PinSt::Down { 0.075 } else { PIN_R }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Ball {
    u: f32,
    v: f32,
    vu: f32,
    vv: f32,
    hook: f32,
    gutter: bool,
    live: bool,
    /// rolling rotation (visual)
    rot: Quat,
    /// bowl162: height above the lane (dropped from the hand) and its vertical speed
    h: f32,
    vh: f32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Phase {
    Aim,
    /// bowl162: walk-up + toss clip, the ball still in the hand
    Approach,
    Roll,
    Result,
    Over,
}

struct Game {
    lane: usize,
    frames: Vec<Vec<u8>>,
    phase: Phase,
    u0: f32,
    aim: f32,
    spin: f32,
    power: f32,
    charge: Option<f32>,
    ball: Ball,
    pins: [Pin; 10],
    t: f32,
    msg: String,
    saved_cam: sr_render::FlyCamera,
    cam: sr_render::FlyCamera,
    /// bowl162: seconds since the walk-up started (None = standing, aiming)
    anim_t: Option<f32>,
    /// bowl162: sound events of the last simulation steps
    snd: Vec<Snd>,
    /// bowl162d: sidestep blend (-1 left .. 1 right) and clip time
    side_w: f32,
    side_t: f32,
    /// QA: held A (-1) / D (1)
    qa_side: f32,
}

/// bowl162: simulation sound events (lane u, v, strength 0..1).
#[derive(Clone, Copy, Debug)]
enum Snd {
    Clack(f32, f32, f32),
    Heavy(f32, f32, f32),
    Down(f32, f32),
    Thud(f32, f32, f32),
    Gutter(f32, f32),
    Pit(f32, f32),
}

impl Game {
    fn new(lane: usize, cam: sr_render::FlyCamera) -> Self {
        let mut g = Game { lane, frames: vec![Vec::new()], phase: Phase::Aim, u0: 0.0, aim: 0.0, spin: 0.0, power: 0.0, charge: None, ball: Ball::default(), pins: [Pin::new(0.0, 0.0); 10], t: 0.0, msg: String::new(), saved_cam: cam, cam, anim_t: None, snd: Vec::new(), side_w: 0.0, side_t: 0.0, qa_side: 0.0 };
        g.rack();
        g
    }
    fn rack(&mut self) {
        for (k, (u, v)) in spots().iter().enumerate() {
            self.pins[k] = Pin::new(*u, *v);
        }
    }
    fn frame_no(&self) -> usize {
        self.frames.len()
    }
    fn ball_no(&self) -> usize {
        self.frames.last().map_or(0, |f| f.len())
    }
    fn throw(&mut self) {
        self.throw_from(None);
    }
    /// bowl162: `at` = (u, v, height above the lane) where the hand lets go.
    fn throw_from(&mut self, at: Option<(f32, f32, f32)>) {
        let speed = 5.2 + 4.6 * self.power;
        let (u, v, h) = at.unwrap_or((self.u0, FOUL_Y - 0.25, 0.0));
        let u = u.clamp(-(LW / 2.0 - BALL_R - 0.01), LW / 2.0 - BALL_R - 0.01);
        self.ball = Ball { u, v, vu: speed * self.aim.sin(), vv: speed * self.aim.cos(), hook: self.spin, gutter: false, live: true, rot: Quat::IDENTITY, h: h.clamp(0.0, 0.8), vh: 0.0 };
        for p in self.pins.iter_mut() {
            p.up0 = p.up();
            p.vu = 0.0;
            p.vv = 0.0;
        }
        self.phase = Phase::Roll;
        self.t = 0.0;
        log::info!("bowl161: lane {} frame {} ball {}: u {:.2} aim {:.3} spin {:.2} power {:.2} -> {:.1} m/s", self.lane + 1, self.frame_no(), self.ball_no() + 1, self.u0, self.aim, self.spin, self.power, speed);
    }

    /// One fixed simulation step.
    fn step(&mut self, h: f32) {
        // ball
        let b = &mut self.ball;
        if b.live && b.h > 0.0 {
            // bowl162: falls from the hand onto the lane
            b.vh -= 9.81 * h;
            b.h += b.vh * h;
            if b.h <= 0.0 {
                let s = (-b.vh / 3.0).clamp(0.25, 1.0);
                self.snd.push(Snd::Thud(b.u, b.v, s));
                b.h = 0.0;
                b.vh = 0.0;
            }
        }
        if b.live {
            if !b.gutter {
                // hook: the ball grabs the dry back end (GUESSED oil pattern: 9 m)
                let grab = ((b.v - (HEAD_Y - 5.5)) / 3.5).clamp(0.0, 1.0); // b161b: dry back end of the longer lane
                b.vu += b.hook * 1.7 * grab * h;
                if b.u.abs() > LW / 2.0 {
                    self.snd.push(Snd::Gutter(b.u, b.v));
                    b.gutter = true;
                    b.u = b.u.signum() * (LW / 2.0 + GW / 2.0);
                    b.vu = 0.0;
                }
            }
            let sp = (b.vu * b.vu + b.vv * b.vv).sqrt();
            let k = ((sp - 0.12 * h) / sp.max(1e-4)).max(0.0);
            b.vu *= k;
            b.vv *= k;
            b.u += b.vu * h;
            b.v += b.vv * h;
            let ax = Vec3::new(b.vv, 0.0, b.vu).normalize_or_zero(); // engine: roll axis (lane v -> engine +z, u -> -x)
            let ang = sp * h / BALL_R;
            if ang > 0.0 && ax != Vec3::ZERO {
                b.rot = Quat::from_axis_angle(ax, ang) * b.rot;
            }
            if b.v > LANE_Y1 + 0.3 || sp < 0.05 {
                if b.v > LANE_Y1 + 0.3 {
                    self.snd.push(Snd::Pit(b.u, b.v));
                }
                b.live = false;
            }
        }
        let ball = self.ball;
        // ball -> pins
        if ball.live && !ball.gutter && ball.v > HEAD_Y - 0.6 {
            for p in self.pins.iter_mut().filter(|p| p.st != PinSt::Gone) {
                let (cu, cv) = p.centre();
                let (du, dv) = (cu - ball.u, cv - ball.v);
                let d = (du * du + dv * dv).sqrt();
                let r = BALL_R + p.radius();
                if d < r && d > 1e-5 {
                    let (nu, nv) = (du / d, dv / d);
                    let rel = (self.ball.vu - p.vu) * nu + (self.ball.vv - p.vv) * nv;
                    if rel > 0.0 {
                        let j = (1.0 + 0.55) * rel / (1.0 / M_BALL + 1.0 / M_PIN);
                        self.snd.push(Snd::Heavy(p.u, p.v, (j / 12.0).min(1.0)));
                        self.ball.vu -= j / M_BALL * nu;
                        self.ball.vv -= j / M_BALL * nv;
                        p.vu += j / M_PIN * nu;
                        p.vv += j / M_PIN * nv;
                        // a little scatter so racks do not fall the same way every time
                        let s = ((p.u * 91.7 + p.v * 13.3).sin() * 0.12) * (p.vu * p.vu + p.vv * p.vv).sqrt();
                        p.vu += s;
                    }
                    let push = r - d;
                    p.u += nu * push;
                    p.v += nv * push;
                }
            }
        }
        // pin <-> pin
        for a in 0..10 {
            for c in (a + 1)..10 {
                if self.pins[a].st == PinSt::Gone || self.pins[c].st == PinSt::Gone {
                    continue;
                }
                let (pa, pc) = (self.pins[a], self.pins[c]);
                let (ua, va) = pa.centre();
                let (uc, vc) = pc.centre();
                let (du, dv) = (uc - ua, vc - va);
                let d = (du * du + dv * dv).sqrt();
                let r = pa.radius() + pc.radius();
                if d < r && d > 1e-5 {
                    let (nu, nv) = (du / d, dv / d);
                    let rel = (pa.vu - pc.vu) * nu + (pa.vv - pc.vv) * nv;
                    if rel > 0.0 {
                        let j = (1.0 + 0.45) * rel / 2.0 * M_PIN;
                        self.snd.push(Snd::Clack(ua, va, (j / 5.0).min(1.0)));
                        self.pins[a].vu -= j / M_PIN * nu;
                        self.pins[a].vv -= j / M_PIN * nv;
                        self.pins[c].vu += j / M_PIN * nu;
                        self.pins[c].vv += j / M_PIN * nv;
                    }
                    let push = (r - d) * 0.5;
                    self.pins[a].u -= nu * push;
                    self.pins[a].v -= nv * push;
                    self.pins[c].u += nu * push;
                    self.pins[c].v += nv * push;
                }
            }
        }
        // pins: knock over, slide, leave the deck
        for p in self.pins.iter_mut() {
            let sp = (p.vu * p.vu + p.vv * p.vv).sqrt();
            match p.st {
                PinSt::Standing if sp > KNOCK => {
                    p.st = PinSt::Falling(0.0);
                    p.dir = (p.vu / sp, p.vv / sp);
                }
                PinSt::Falling(t) => {
                    p.st = if t + h > 0.25 { PinSt::Down } else { PinSt::Falling(t + h) };
                    if p.st == PinSt::Down {
                        self.snd.push(Snd::Down(p.u, p.v));
                    }
                }
                _ => {}
            }
            if p.st == PinSt::Gone {
                continue;
            }
            let fr = if p.up() { 6.0 } else { 2.2 };
            let k = ((sp - fr * h) / sp.max(1e-4)).max(0.0);
            p.vu *= k;
            p.vv *= k;
            p.u += p.vu * h;
            p.v += p.vv * h;
            let (cu, cv) = p.centre();
            if cv > LANE_Y1 + 0.05 || cu.abs() > LW / 2.0 + 0.02 {
                p.st = PinSt::Gone; // pit / gutter
            }
        }
    }

    /// bowl162: scorecard marks per frame (same rules as `sheet`).
    fn marks(&self) -> Vec<Vec<String>> {
        let mut out = Vec::new();
        for (k, f) in self.frames.iter().enumerate() {
            let mut m = Vec::new();
            let mut prev: Option<u8> = None;
            for (j, &x) in f.iter().enumerate() {
                let fresh = prev.is_none() || prev == Some(10) || (k == 9 && j == 2 && f[0] + f[1] == 10 && f[0] != 10);
                m.push(if x == 10 && fresh {
                    "X".to_string()
                } else if !fresh && prev.is_some_and(|p| p + x == 10) {
                    "/".to_string()
                } else if x == 0 {
                    "-".to_string()
                } else {
                    x.to_string()
                });
                prev = if fresh { Some(x) } else { None };
            }
            // frames 1-9: a strike is drawn in the second box (classic sheet)
            if k < 9 && m.len() == 1 && m[0] == "X" {
                m = vec![String::new(), "X".into()];
            }
            out.push(m);
        }
        out
    }

    fn moving(&self) -> bool {
        self.ball.live || self.pins.iter().any(|p| p.st != PinSt::Gone && (p.vu * p.vu + p.vv * p.vv) > 0.0025 || matches!(p.st, PinSt::Falling(_)))
    }

    /// The ball is done: count, score, pinsetter. Returns the result text.
    fn finish_ball(&mut self) -> String {
        let down = self.pins.iter().filter(|p| p.up0 && !p.up()).count() as u8;
        let fno = self.frame_no();
        let f = self.frames.last_mut().unwrap();
        f.push(down);
        let f = f.clone();
        let standing = self.pins.iter().filter(|p| p.up()).count();
        let text = if f.len() == 1 && down == 10 || (fno == 10 && down == 10 && (f.len() == 1 || f[f.len() - 2] == 10 || f.len() == 3 && f[0] + f[1] >= 10 && f[1] != 10 && f[0] != 10)) {
            "STRIKE!".to_string()
        } else if standing == 0 && f.len() >= 2 {
            "SPARE!".to_string()
        } else if self.ball.gutter && down == 0 {
            "GUTTER BALL".to_string()
        } else if down == 0 {
            "MISS".to_string()
        } else if self.is_split() {
            format!("{down} - SPLIT!")
        } else {
            format!("{down} PIN{}", if down == 1 { "" } else { "S" })
        };
        // frame over?
        let done = if fno < 10 {
            f.len() == 2 || f[0] == 10
        } else {
            f.len() == 3 || (f.len() == 2 && f[0] + f[1] < 10)
        };
        if done {
            if fno == 10 {
                self.phase = Phase::Over;
            } else {
                self.frames.push(Vec::new());
                self.rack();
            }
        } else if standing == 0 {
            self.rack(); // 10th frame: strike / spare -> fresh rack
        } else {
            for p in self.pins.iter_mut() {
                if !p.up() {
                    p.st = PinSt::Gone; // sweep
                }
                p.vu = 0.0;
                p.vv = 0.0;
            }
        }
        log::info!("bowl161: lane {} frame {fno}: {:?} -> {text}, score {:?}", self.lane + 1, f, self.total());
        text
    }

    fn is_split(&self) -> bool {
        // head pin down and two standing groups with an empty column between them (simplified)
        if self.pins[0].up() {
            return false;
        }
        let mut cols: Vec<i32> = self.pins.iter().filter(|p| p.up()).map(|p| (p.u / 0.1525).round() as i32).collect();
        cols.sort();
        cols.dedup();
        cols.windows(2).any(|w| w[1] - w[0] >= 3)
    }

    fn rolls(&self) -> Vec<u8> {
        self.frames.iter().flatten().copied().collect()
    }
    /// Cumulative score per frame (None = not known yet).
    fn scores(&self) -> Vec<Option<u32>> {
        let r = self.rolls();
        let mut out = Vec::new();
        let (mut i, mut tot) = (0usize, 0u32);
        for fi in 0..10 {
            let Some(&a) = r.get(i) else { break };
            if a == 10 {
                match (r.get(i + 1), r.get(i + 2)) {
                    (Some(&b), Some(&c)) => {
                        tot += 10 + b as u32 + c as u32;
                        out.push(Some(tot));
                    }
                    _ => out.push(None),
                }
                i += 1;
            } else {
                let Some(&b) = r.get(i + 1) else { out.push(None); break };
                if a + b >= 10 {
                    match r.get(i + 2) {
                        Some(&c) => {
                            tot += 10 + c as u32;
                            out.push(Some(tot));
                        }
                        None => out.push(None),
                    }
                } else {
                    tot += (a + b) as u32;
                    out.push(Some(tot));
                }
                i += 2;
            }
            let _ = fi;
        }
        out
    }
    fn total(&self) -> u32 {
        self.scores().iter().flatten().copied().max().unwrap_or(0)
    }
    /// "X | 7/ | 9- | ..." marks per frame
    fn sheet(&self) -> String {
        let sc = self.scores();
        let mut parts = Vec::new();
        for (k, f) in self.frames.iter().enumerate() {
            if f.is_empty() {
                continue;
            }
            let mut m = String::new();
            let mut prev: Option<u8> = None;
            for (j, &x) in f.iter().enumerate() {
                let fresh = prev.is_none() || prev == Some(10) || (k == 9 && j == 2 && f[0] + f[1] == 10 && f[0] != 10);
                let c = if x == 10 && fresh {
                    "X".to_string()
                } else if !fresh && prev.is_some_and(|p| p + x == 10) {
                    "/".to_string()
                } else if x == 0 {
                    "-".to_string()
                } else {
                    x.to_string()
                };
                m.push_str(&c);
                prev = if fresh { Some(x) } else { None };
                if k < 9 && x == 10 {
                    break;
                }
            }
            parts.push(match sc.get(k).copied().flatten() {
                Some(s) => format!("{}:{m}={s}", k + 1),
                None => format!("{}:{m}", k + 1),
            });
        }
        parts.join("  ")
    }
}

#[derive(Default)]
struct State {
    game: Option<Game>,
    near: Option<usize>,
    prev: std::collections::HashSet<KeyCode>,
    xf: Vec<(bool, Mat4)>,
    note: Option<(String, f32)>,
    best: u32,
    qa: Option<Qa>,
    /// bowl162: hand calibration of the toss clip on the player rig
    calib: Option<Calib>,
    /// bowl162: the ball's world position in the hand (last pose)
    hand_ball: Option<Vec3>,
    /// bowl162: idle clip time
    idle_t: f32,
    /// bowl162: ball roll loop voice
    roll: Option<stilwater_audio::VoiceId>,
    /// bowl162: clips load started
    loading: bool,
    /// bowl162: the ball drawn in the hand this frame
    hand_xf: Option<Mat4>,
    /// alley163: the lane at `near` has a crowd bowler
    near_taken: bool,
}

// ---------------------------------------------------------------- bowl162: body clips
/// Walk-up time (s) and speed (m/s), GUESSED (a short 3-step approach fits the 4 m approach).
const WALK_T: f32 = 1.0;
const WALK_V: f32 = 1.3;
/// The ball centre under the hand-prop tag (m), GUESSED.
const BALL_IN_HAND: Vec3 = Vec3::new(0.0, -0.08, 0.02);

struct Clips162 {
    idle: sr_anim::Anim,
    walk: sr_anim::Anim,
    toss: sr_anim::Anim,
    /// bowl162d: sidestep left / right (legs; the upper body keeps the ball-carrying idle)
    side: Option<(sr_anim::Anim, sr_anim::Anim)>,
}
/// bowl162d: sidestep speed (m/s) = the A / D speed along the foul line.
const SIDE_V: f32 = 0.7;
static CLIPS162: std::sync::OnceLock<Clips162> = std::sync::OnceLock::new();

#[derive(Clone, Copy, Debug)]
struct Calib {
    /// toss clip time where the ball leaves the hand
    release_t: f32,
    /// model-space hand-held ball centre at release (incl. the clip's forward root motion), +z = forward
    hand: Vec3,
    /// walk clip playback rate for WALK_V
    walk_rate: f32,
}

fn load162(dir: Option<std::path::PathBuf>) {
    std::thread::spawn(move || {
        let dir = dir.or_else(|| std::env::var_os("SR1_PACKFILES").map(Into::into));
        let Some(dir) = dir else { log::warn!("bowl162: no packfiles folder, no bowling clips"); return };
        let Ok(packs) = sr_formats::vpp::PackSet::open_dir(&dir) else { log::warn!("bowl162: packs {dir:?} not readable"); return };
        let assets = sr_character::Assets::from_packset(std::sync::Arc::new(packs));
        let get = |n: &str| match assets.anim(n) {
            Ok(a) => Some(a),
            Err(e) => { log::warn!("bowl162: clip {n}: {e}"); None }
        };
        let (Some(idle), Some(walk), Some(toss)) = (get("gml1_bs_sd"), get("gml1_bs_walk"), get("gml1_1h_rd_toss")) else { return };
        let side = get("gml1_ps_walk_lft").zip(get("gml1_ps_walk_rgt"));
        if let Some((l, r)) = side.as_ref() {
            log::info!("bowl162d: sidestep clips lft {:.2} s root {:.2?}, rgt {:.2} s root {:.2?}", l.duration(), l.root_motion_translation.to_array(), r.duration(), r.root_motion_translation.to_array());
        }
        log::info!("bowl162: clips idle {:.2} s, walk {:.2} s (root {:.2} m), toss {:.2} s (root {:.2} m)", idle.duration(), walk.duration(), walk.root_motion_translation.length(), toss.duration(), toss.root_motion_translation.length());
        let _ = CLIPS162.set(Clips162 { idle, walk, toss, side });
    });
}

/// Forward root motion of a clip at `t` (horizontal length, m; VERIFIED clip motion track / header total as ped_life STEP121).
fn root_fwd(c: &sr_anim::Anim, t: f32) -> f32 {
    let end = c.duration().max(1e-3);
    let t = t.clamp(0.0, end);
    let p = c.motion.as_ref().filter(|m| m.pos_times.len() >= 2).and_then(|m| m.position_at(t * sr_anim::TICKS_PER_SECOND)).unwrap_or_else(|| c.root_motion_translation * (t / end));
    let d = Vec3::new(p.x, 0.0, p.z).length();
    if d.is_finite() { d.min(1.0) } else { 0.0 }
}

fn ball_at(ch: &sr_character::Character, g: &[Mat4], model: Mat4) -> Option<Vec3> {
    let t = crate::combat::hand_transform(ch, g, model, crate::combat::Hand::Right)?;
    Some(t.w_axis.truncate() + BALL_IN_HAND)
}

fn calibrate(ch: &sr_character::Character, c: &Clips162) -> Calib {
    let d = c.toss.duration().max(0.1);
    let n = 90;
    let mut pts = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let t = d * i as f32 / n as f32;
        let g = c.toss.sample(&ch.rig, t);
        let p = ball_at(ch, &g, Mat4::IDENTITY).unwrap_or(Vec3::ZERO) + Vec3::Z * root_fwd(&c.toss, t);
        pts.push((t, p));
    }
    // fastest forward hand speed in the middle of the clip = the ball leaves the hand
    let mut best = (0.0f32, d * 0.5);
    for w in pts.windows(2) {
        let ((t0, p0), (t1, p1)) = (w[0], w[1]);
        if t0 < d * 0.15 || t1 > d * 0.9 {
            continue;
        }
        let vz = (p1.z - p0.z) / (t1 - t0);
        if vz > best.0 {
            best = (vz, t1);
        }
    }
    let release_t = best.1;
    let hand = pts.iter().find(|(t, _)| *t >= release_t).map_or(Vec3::new(0.2, 0.4, 0.4), |x| x.1);
    let wspeed = c.walk.root_motion_translation.length() / c.walk.duration().max(1e-3);
    let walk_rate = if wspeed > 0.4 { (WALK_V / wspeed).clamp(0.5, 2.0) } else { 1.0 };
    let low = pts.iter().map(|p| p.1.y).fold(f32::MAX, f32::min);
    log::info!("bowl162: toss calibration: release at {release_t:.3} s of {d:.3} (hand speed {:.2} m/s fwd), ball at {:.2?} (lowest {low:.2}), walk rate {walk_rate:.2}", best.0, hand.to_array());
    Calib { release_t, hand, walk_rate }
}

/// Where the body stands (lane u, v) at bowl time `t` (None = aiming); the ball leaves the hand at u0, just behind the foul line.
fn body_uv(c: &Clips162, k: &Calib, u0: f32, t: Option<f32>) -> (f32, f32) {
    let u = u0 + k.hand.x;
    let v_toss = FOUL_Y - 0.2 - k.hand.z;
    let v_start = v_toss - WALK_V * WALK_T;
    let v = match t {
        None => v_start,
        Some(t) if t < WALK_T => {
            // ease in over the first step
            let e = if t < 0.3 { t * t / 0.6 } else { t - 0.15 };
            v_start + WALK_V * e * (WALK_T / (WALK_T - 0.15))
        }
        Some(t) => v_toss + root_fwd(&c.toss, t - WALK_T),
    };
    (u, v)
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Body pose (rig space) at bowl time `t` (None = idle at `idle_t`); `side` = (weight -1 left .. 1 right, sidestep clip time).
fn pose162(rig: &sr_anim::Rig, c: &Clips162, k: &Calib, t: Option<f32>, idle_t: f32, side: (f32, f32)) -> Vec<Mat4> {
    let idle = || c.idle.sample(rig, idle_t.rem_euclid(c.idle.duration().max(1e-3)));
    let walk = |t: f32| c.walk.sample(rig, (t * k.walk_rate).rem_euclid(c.walk.duration().max(1e-3)));
    match t {
        None if side.0.abs() > 0.01 && c.side.is_some() => {
            // bowl162d: legs from the sidestep clip, spine + arms from the idle (ball stays in the hand)
            let (l, r) = c.side.as_ref().unwrap();
            let a = if side.0 < 0.0 { l } else { r };
            let speed = a.root_motion_translation.length() / a.duration().max(1e-3);
            let rate = if speed > 0.2 { (SIDE_V / speed).clamp(0.4, 2.0) } else { 1.0 };
            let legs = a.sample(rig, (side.1 * rate).rem_euclid(a.duration().max(1e-3)));
            let mask = crate::combat::upper_mask33(rig);
            let it = idle_t.rem_euclid(c.idle.duration().max(1e-3));
            let step = crate::combat::layer_upper33(rig, &legs, &c.idle, it, &mask, 1.0);
            crate::entities::blend_global(&idle(), &step, smooth(side.0.abs()))
        }
        None => idle(),
        Some(t) if t < WALK_T => {
            let w = walk(t);
            if t < 0.2 { crate::entities::blend_global(&idle(), &w, smooth(t / 0.2)) } else { w }
        }
        Some(t) => {
            let tt = (t - WALK_T).min(c.toss.duration());
            let p = c.toss.sample(rig, tt);
            if tt < 0.15 { crate::entities::blend_global(&walk(WALK_T), &p, smooth(tt / 0.15)) } else { p }
        }
    }
}
struct Qa {
    lane: usize,
    frames: usize,
    t: f32,
    step: usize,
    st_t: f32,
    n: usize,
}

thread_local! { static ST: RefCell<State> = RefCell::new(State::default()); }

fn hit(st: &State, keys: &std::collections::HashSet<KeyCode>, k: KeyCode) -> bool {
    keys.contains(&k) && !st.prev.contains(&k)
}

impl super::Running {
    /// Once per unpaused frame (after the player / camera update). Some(label) = QA screenshot.
    pub(super) fn bowl161_frame(&mut self, dt: f32, cinematic: bool) -> Option<String> {
        if !on() {
            return None;
        }
        ST.with(|s| {
            let mut st = std::mem::take(&mut *s.borrow_mut());
            let shot = self.bowl161_inner(&mut st, dt.clamp(0.0, 0.1), cinematic);
            *s.borrow_mut() = st;
            shot
        })
    }

    fn bowl161_inner(&mut self, st: &mut State, dt: f32, cinematic: bool) -> Option<String> {
        let mut shot = None;
        if on162() && !st.loading {
            st.loading = true;
            load162(self.cs_packs.clone());
        }
        st.idle_t += dt;
        if qa_on() {
            shot = self.bowl161_qa(st, dt);
        }
        if let Some((_, t)) = st.note.as_mut() {
            *t -= dt;
            if *t <= 0.0 {
                st.note = None;
            }
        }
        let keys = self.keys.clone();
        st.near = None;
        st.near_taken = false;
        if let Some(mut g) = st.game.take() {
            let keep = !cinematic && self.player.active && !self.combat.ctl.health.health.is_dead() && self.bowl161_play(st, &mut g, &keys, dt);
            if keep {
                st.game = Some(g);
            } else {
                self.camera = g.saved_cam;
                BUSY.store(false, Ordering::Relaxed);
                if let Some(v) = st.roll.take() {
                    crate::sfx::heli47_stop(v);
                }
                log::info!("bowl161: game on lane {} left (score {})", g.lane + 1, g.total());
            }
        } else if !cinematic && self.player.active && !self.player.in_vehicle() && !self.bikes.riding() && !self.mission.active() {
            // on an approach?
            let p = self.player.position();
            let (lu, lv) = (CX - p.x, p.z - CZ);
            if lv > LANE_Y0 - 0.6 && lv < FOUL_Y && (p.y - (Y0 + ZL)).abs() < 1.5 {
                if let Some(i) = (0..NL).find(|&i| (lu - xc(i)).abs() < PITCH / 2.0) {
                    st.near = Some(i);
                    st.near_taken = alley163::on() && self.alley163.taken(i); // alley163: a bowler plays there
                    if st.near_taken {
                    } else if hit(st, &keys, KeyCode::KeyE) || (qa_on() && st.qa.as_ref().is_some_and(|q| q.step == 1 && q.st_t > 1.0)) {
                        if self.combat.ctl.wallet.cash < PRICE {
                            st.note = Some((format!("A game costs ${PRICE}."), 3.0));
                        } else {
                            self.combat.ctl.wallet.remove(PRICE);
                            let mut g = Game::new(i, self.camera);
                            // stand the player on the approach, facing the pins
                            let v0 = match (CLIPS162.get(), st.calib.as_ref()) {
                                (Some(c), Some(k)) if on162() => body_uv(c, k, 0.0, None).1,
                                _ => FOUL_Y - 1.6,
                            };
                            let at = eng(i, 0.0, v0, ZL + 0.05);
                            crate::mission::Mission::teleport(&mut self.player, &mut self.camera, at, -std::f32::consts::PI);
                            g.cam = self.camera;
                            g.cam.pos = eng(i, 0.0, FOUL_Y - 4.1, 2.65);
                            g.cam.pitch_deg = -17.0;
                            if on162() {
                                let (p, yaw, pitch) = cam162(&g, st.calib);
                                g.cam.pos = p;
                                g.cam.yaw_deg = yaw;
                                g.cam.pitch_deg = pitch;
                            }
                            BUSY.store(true, Ordering::Relaxed);
                            log::info!("bowl161: game started on lane {} (${PRICE})", i + 1);
                            st.game = Some(g);
                        }
                    }
                }
            }
        }
        st.prev = keys;
        // transforms of every rack (and the ball) for bowl161_instances
        st.xf.clear();
        let pin_at = |lane: usize, p: &Pin| -> Mat4 {
            let base = eng(lane, p.u, p.v, ZL);
            let (du, dv) = p.dir;
            let d = Vec3::new(-du, 0.0, dv);
            let axis = Vec3::new(d.z, 0.0, -d.x).normalize_or_zero();
            let tilt = match p.st {
                PinSt::Falling(t) => (t / 0.25).min(1.0) * std::f32::consts::FRAC_PI_2,
                PinSt::Down => std::f32::consts::FRAC_PI_2 * 0.97,
                _ => 0.0,
            };
            // a lying pin rests on its belly: lift it by the belly radius
            let lift = Vec3::Y * (tilt / std::f32::consts::FRAC_PI_2) * 0.055;
            if axis == Vec3::ZERO || tilt == 0.0 { Mat4::from_translation(base) } else { Mat4::from_translation(base + lift) * Mat4::from_axis_angle(axis, tilt) }
        };
        let near_cam = self.camera.pos;
        for lane in 0..NL {
            if eng(lane, 0.0, HEAD_Y, ZL).distance(near_cam) > 120.0 {
                continue;
            }
            match st.game.as_ref().filter(|g| g.lane == lane) {
                Some(g) => {
                    for p in g.pins.iter().filter(|p| p.st != PinSt::Gone) {
                        st.xf.push((false, pin_at(lane, p)));
                    }
                    let b = g.ball;
                    let in_hand = on162() && CLIPS162.get().is_some() && st.calib.is_some() && matches!(g.phase, Phase::Aim | Phase::Approach);
                    let show = (b.live || g.phase == Phase::Aim) && !in_hand;
                    if show {
                        let (u, v, z) = if b.live { (b.u, b.v, ZL + BALL_R + b.h - if b.gutter { 0.06 } else { 0.0 }) } else { (g.u0, FOUL_Y - 0.25, ZL + BALL_R) };
                        st.xf.push((true, Mat4::from_rotation_translation(b.rot, eng(lane, u, v, z))));
                    }
                }
                None => match self.alley163.game_on(lane).filter(|_| alley163::on()) {
                    // alley163: a crowd bowler's lane
                    Some(g) => {
                        for p in g.pins.iter().filter(|p| p.st != PinSt::Gone) {
                            st.xf.push((false, pin_at(lane, p)));
                        }
                        let b = g.ball;
                        if b.live {
                            st.xf.push((true, Mat4::from_rotation_translation(b.rot, eng(lane, b.u, b.v, ZL + BALL_R + b.h - if b.gutter { 0.06 } else { 0.0 }))));
                        }
                    }
                    None => {
                        for (u, v) in spots() {
                            st.xf.push((false, Mat4::from_translation(eng(lane, u, v, ZL))));
                        }
                    }
                },
            }
        }
        shot
    }

    /// The running game; false = it ended.
    fn bowl161_play(&mut self, st: &mut State, g: &mut Game, keys: &std::collections::HashSet<KeyCode>, dt: f32) -> bool {
        if hit(st, keys, KeyCode::Backspace) {
            st.note = Some(("Game abandoned.".into(), 2.5));
            return false;
        }
        g.t += dt;
        let l = keys.contains(&KeyCode::KeyA) || g.qa_side < 0.0;
        let r = keys.contains(&KeyCode::KeyD) || g.qa_side > 0.0;
        match g.phase {
            Phase::Aim => {
                let max_u = LW / 2.0 - BALL_R - 0.02;
                let before = g.u0;
                if l { g.u0 -= SIDE_V * dt; }
                if r { g.u0 += SIDE_V * dt; }
                g.u0 = g.u0.clamp(-max_u, max_u);
                // bowl162d: sidestep while the body actually moves (A = left on screen = the bowler's left)
                let want = if dt > 0.0 { ((g.u0 - before) / (SIDE_V * dt)).clamp(-1.0, 1.0) } else { 0.0 };
                let kk = 1.0 - (-10.0 * dt).exp();
                g.side_w += (want - g.side_w) * kk;
                if g.side_w.abs() > 0.01 { g.side_t += dt; } else { g.side_t = 0.0; }
                if keys.contains(&KeyCode::KeyQ) || keys.contains(&KeyCode::ArrowLeft) { g.aim -= 0.05 * dt; }
                if keys.contains(&KeyCode::KeyE) || keys.contains(&KeyCode::ArrowRight) { g.aim += 0.05 * dt; }
                g.aim = g.aim.clamp(-0.06, 0.06);
                if keys.contains(&KeyCode::KeyZ) || keys.contains(&KeyCode::ArrowDown) { g.spin -= 1.0 * dt; }
                if keys.contains(&KeyCode::KeyC) || keys.contains(&KeyCode::ArrowUp) { g.spin += 1.0 * dt; }
                g.spin = g.spin.clamp(-1.0, 1.0);
                let space = keys.contains(&KeyCode::Space);
                match (space, g.charge) {
                    (true, None) => g.charge = Some(0.0),
                    (true, Some(t)) => {
                        let t = t + dt;
                        g.charge = Some(t);
                        g.power = 0.5 - 0.5 * (t * std::f32::consts::PI / 0.9).cos(); // swings 0 -> 1 -> 0 every 1.8 s
                    }
                    (false, Some(_)) => {
                        g.charge = None;
                        start_bowl(g, anim_ready(&st.calib));
                    }
                    (false, None) => {}
                }
            }
            Phase::Approach => {
                let t = g.anim_t.unwrap_or(0.0) + dt;
                g.anim_t = Some(t);
                let rel = st.calib.map_or(0.0, |k| k.release_t);
                if t >= WALK_T + rel {
                    // the hand lets go: the ball starts where the hand is
                    let at = st.hand_ball.map(|p| (CX - p.x - xc(g.lane), p.z - CZ, (p.y - (Y0 + ZL + BALL_R)).max(0.0)));
                    g.throw_from(at);
                    g.anim_t = Some(t);
                }
            }
            Phase::Roll => {
                if let Some(t) = g.anim_t.as_mut() {
                    *t += dt;
                }
                let n = ((dt / (1.0 / 240.0)).ceil() as usize).clamp(1, 40);
                let h = dt / n as f32;
                for _ in 0..n {
                    g.step(h);
                }
                if (!g.moving() && g.t > 1.0) || g.t > 9.0 {
                    g.msg = g.finish_ball();
                    st.note = Some((g.msg.clone(), 2.2));
                    if on162() {
                        play162(Snd162::Sweep, eng(g.lane, 0.0, HEAD_Y + 0.5, 0.6), 0.8);
                    }
                    if g.phase != Phase::Over {
                        g.phase = Phase::Result;
                    }
                    g.t = 0.0;
                }
            }
            Phase::Result => {
                if let Some(t) = g.anim_t.as_mut() {
                    *t += dt;
                }
                if g.t > 1.8 {
                    g.side_w = 0.0;
                    g.phase = Phase::Aim;
                    g.power = 0.0;
                    g.ball.live = false;
                    g.anim_t = None;
                }
            }
            Phase::Over => {
                if g.t > 6.0 || (g.t > 1.0 && hit(st, keys, KeyCode::KeyE)) {
                    let s = g.total();
                    st.best = st.best.max(s);
                    st.note = Some((format!("Final score {s}  (best today {})", st.best), 4.0));
                    return false;
                }
            }
        }
        if on162() {
            sounds162(st, g);
        } else {
            g.snd.clear();
        }
        if on162() {
            let (want, yaw, pitch) = cam162(g, st.calib);
            let snap = g.phase == Phase::Aim && g.anim_t.is_none() && (g.cam.pos - want).length() > 3.0; // back to the bowler: cut
            let k = if snap { 1.0 } else { 1.0 - (-4.0 * dt).exp() };
            g.cam.pos += (want - g.cam.pos) * k;
            g.cam.pitch_deg += (pitch - g.cam.pitch_deg) * k;
            g.cam.yaw_deg += (yaw - g.cam.yaw_deg) * k;
            self.camera = g.cam;
            return true;
        }
        // camera (own state in g.cam: the follow camera overwrites self.camera every frame before this runs):
        // high behind the bowler (sees over the head) while aiming, then down the lane with the ball, back for the next ball
        let (tv, tz, tp) = match g.phase {
            Phase::Aim => (FOUL_Y - 4.1, 2.65, -17.0),
            _ if g.ball.live => ((g.ball.v - 3.4).clamp(FOUL_Y - 4.1, HEAD_Y - 5.2), if g.ball.v > 5.0 { 1.75 } else { 2.4 }, if g.ball.v > 5.0 { -12.0 } else { -16.0 }),
            _ => (HEAD_Y - 5.2, 1.75, -12.0),
        };
        let side = if g.phase == Phase::Aim { g.u0 * 0.6 } else { 0.0 };
        let want = Vec3::new(CX - (xc(g.lane) + side), Y0 + tz, CZ + tv);
        let snap = g.phase == Phase::Aim && g.cam.pos.z - CZ > FOUL_Y; // back to the bowler: cut
        let k = if snap { 1.0 } else { 1.0 - (-4.0 * dt).exp() };
        g.cam.pos += (want - g.cam.pos) * k;
        g.cam.pitch_deg += (tp - g.cam.pitch_deg) * k;
        g.cam.yaw_deg = 180.0;
        self.camera = g.cam;
        true
    }

    /// bowl162: after every other player pose override of the frame: the bowler's body clip + the ball in the hand.
    pub(super) fn bowl162_pose(&mut self) {
        if !on() || !on162() || !busy() {
            return;
        }
        let Some(c) = CLIPS162.get() else { return };
        ST.with(|s| {
            let mut st = s.borrow_mut();
            st.hand_xf = None;
            let Some(body) = self.entities.player_body() else { return };
            if st.calib.is_none() {
                st.calib = Some(calibrate(&body.ch, c));
            }
            let Some(k) = st.calib else { return };
            let Some(g) = st.game.as_ref() else { return };
            let (phase, lane, u0, t) = (g.phase, g.lane, g.u0, g.anim_t);
            let (u, v) = body_uv(c, &k, u0, t);
            let floor = self.player.body_pose().0.y;
            let p = eng(lane, u, v, 0.0);
            let model = Mat4::from_translation(Vec3::new(p.x, floor, p.z)); // facing +z (down the lane) = identity
            let pose = pose162(&body.ch.rig, c, &k, t, st.idle_t, (g.side_w, g.side_t));
            let ball = ball_at(&body.ch, &pose, model);
            let ball = ball.map(|b| b + self.entities.grip158(false)); // arm158: onto her drawn hand
            self.entities.override_player_pose(&pose, model);
            self.combat.hide_weapon162();
            st.hand_ball = ball;
            if matches!(phase, Phase::Aim | Phase::Approach) {
                st.hand_xf = ball.map(Mat4::from_translation);
            }
        });
    }

    /// QA: auto-play (STILWATER_BOWL161_QA=<lane>[:frames]).
    fn bowl161_qa(&mut self, st: &mut State, dt: f32) -> Option<String> {
        let spec = std::env::var("STILWATER_BOWL161_QA").unwrap_or_default();
        let q = st.qa.get_or_insert_with(|| {
            let mut p = spec.split(':');
            Qa { lane: p.next().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(6).clamp(1, NL) - 1, frames: p.next().and_then(|v| v.trim().parse().ok()).unwrap_or(10), t: 0.0, step: 0, st_t: 0.0, n: 0 }
        });
        q.t += dt;
        q.st_t += dt;
        let tag = std::env::var("STILWATER_QA_TAG").unwrap_or_else(|_| "s161/bowl/qa".into());
        if q.t > 400.0 {
            log::error!("bowl161 qa: TIMEOUT in step {}", q.step);
            self.flow_done = true;
            return None;
        }
        match q.step {
            0 => {
                if q.t > 6.0 {
                    let at = eng(q.lane, 0.0, FOUL_Y - 1.2, ZL + 0.3);
                    crate::mission::Mission::teleport(&mut self.player, &mut self.camera, at, -std::f32::consts::PI);
                    self.combat.ctl.wallet.add(10);
                    q.step = 1;
                    q.st_t = 0.0;
                }
                None
            }
            1 => {
                if st.game.is_some() {
                    q.step = 2;
                    q.st_t = 0.0;
                    q.n += 1;
                    return Some(format!("{tag}_{:02}_start", q.n));
                }
                if q.st_t > 12.0 {
                    log::error!("bowl161 qa: the game did not start (near {:?})", st.near);
                    self.flow_done = true;
                }
                None
            }
            2 => {
                // aim phase: pick a throw, charge, release
                let ready = anim_ready(&st.calib);
                let rel = st.calib.map_or(0.0, |k| k.release_t);
                let Some(g) = st.game.as_mut() else { q.step = 9; return None };
                // bowl162d QA: first ball: sidestep left 1.4 s, then right 1.4 s (shots mid-step)
                if g.phase == Phase::Aim && g.rolls().is_empty() && q.st_t < 3.8 {
                    g.qa_side = if q.st_t < 0.8 { 0.0 } else if q.st_t < 2.2 { -1.0 } else if q.st_t < 3.6 { 1.0 } else { 0.0 };
                    for (at, lab) in [(1.6, "sideL"), (3.0, "sideR")] {
                        if q.st_t >= at && q.st_t - dt < at {
                            q.n += 1;
                            return Some(format!("{tag}_{:02}_{lab}", q.n));
                        }
                    }
                    return None;
                }
                match g.phase {
                    Phase::Aim if g.charge.is_none() && q.st_t > 0.8 => {
                        let k = (g.rolls().len() as f32 * 1.37).sin();
                        g.u0 = 0.12 + 0.05 * k;
                        g.aim = -0.012 + 0.004 * k;
                        g.spin = -0.35;
                        g.power = 0.82 + 0.08 * k;
                        start_bowl(g, ready);
                        q.st_t = 0.0;
                        q.n += 1;
                        return Some(format!("{tag}_{:02}_throw", q.n));
                    }
                    // bowl162: the walk-up and the release
                    Phase::Approach if g.frame_no() <= 1 && g.anim_t.is_some_and(|t| t >= 0.5 && t - dt < 0.5) => {
                        q.n += 1;
                        return Some(format!("{tag}_{:02}_walk", q.n));
                    }
                    Phase::Approach if g.frame_no() <= 2 && g.anim_t.is_some_and(|t| t >= WALK_T + rel - 0.04 && t - dt < WALK_T + rel - 0.04) => {
                        q.n += 1;
                        return Some(format!("{tag}_{:02}_release", q.n));
                    }
                    Phase::Roll if (q.st_t - 1.4).abs() < dt * 0.6 && g.frame_no() <= 2 => {
                        q.n += 1;
                        return Some(format!("{tag}_{:02}_roll", q.n));
                    }
                    Phase::Result if q.st_t > 0.0 && g.t < dt * 1.5 => {
                        q.n += 1;
                        let lab = g.msg.replace([' ', '!', '-'], "");
                        if g.frame_no() > q.frames {
                            q.step = 3;
                        }
                        return Some(format!("{tag}_{:02}_f{}_{lab}", q.n, g.frame_no()));
                    }
                    Phase::Over => {
                        q.step = 3;
                        q.st_t = 0.0;
                        q.n += 1;
                        return Some(format!("{tag}_{:02}_over_{}", q.n, g.total()));
                    }
                    _ => {}
                }
                None
            }
            3 => {
                if q.st_t > 2.0 {
                    log::info!("bowl161 qa: done, score {:?}", st.game.as_ref().map(|g| (g.sheet(), g.total())));
                    self.flow_done = true;
                    q.step = 9;
                }
                None
            }
            _ => None,
        }
    }
}

/// Instances of the racks / ball (call where the other bldmod instances are added).
pub(super) fn bowl161_instances(blds: &crate::bldmod::Blds) -> Vec<sr_render::EntityInstance<'_>> {
    if !on() {
        return Vec::new();
    }
    let (Some((pin, paint)), ball) = (blds.dyn161("pin"), blds.dyn161("ball")) else { return Vec::new() };
    ST.with(|s| {
        s.borrow()
            .xf
            .iter()
            .filter_map(|(is_ball, m)| {
                if *is_ball {
                    ball.map(|(bm, bp)| sr_render::EntityInstance { model: bm, transform: *m, palette: None, paint: bp })
                } else {
                    Some(sr_render::EntityInstance { model: pin, transform: *m, palette: None, paint })
                }
            })
            .chain(s.borrow().hand_xf.filter(|_| busy() && on162()).and_then(|m| ball.map(|(bm, bp)| sr_render::EntityInstance { model: bm, transform: m, palette: None, paint: bp })))
            .collect()
    })
}

// ---------------------------------------------------------------- bowl162: bowl / camera / sound helpers
fn anim_ready(calib: &Option<Calib>) -> bool {
    on162() && CLIPS162.get().is_some() && calib.is_some()
}

/// Space released: walk up + toss (ball leaves the hand later), or roll at once (s161 / clips missing).
fn start_bowl(g: &mut Game, anim: bool) {
    g.side_w = 0.0;
    g.qa_side = 0.0;
    if anim {
        g.phase = Phase::Approach;
        g.anim_t = Some(0.0);
        g.t = 0.0;
        log::info!("bowl162: lane {} frame {} ball {}: walk-up (power {:.2} aim {:.3} hook {:.2})", g.lane + 1, g.frame_no(), g.ball_no() + 1, g.power, g.aim, g.spin);
    } else {
        g.throw();
    }
}

/// Camera: behind the bowler and right of him (on screen), turned toward the lane centre / the ball (GUESSED framing).
fn cam162(g: &Game, calib: Option<Calib>) -> (Vec3, f32, f32) {
    let start_v = match (CLIPS162.get(), calib) {
        (Some(c), Some(k)) => body_uv(c, &k, 0.0, None).1,
        _ => FOUL_Y - 1.6,
    };
    let (u, v, z, look_u, look_v, pitch) = match g.phase {
        Phase::Aim | Phase::Approach => (g.u0 * 0.5 + 0.75, start_v - 2.6, 2.25, g.u0 * 0.5, HEAD_Y * 0.6, -13.0),
        _ if g.ball.live => {
            let v = (g.ball.v - 3.6).clamp(start_v - 2.6, HEAD_Y - 5.2);
            let far = g.ball.v > 5.0;
            (0.55, v, if far { 1.75 } else { 2.2 }, g.ball.u * 0.6, (g.ball.v + 4.0).min(HEAD_Y + 0.5), if far { -11.0 } else { -13.0 })
        }
        _ => (0.4, HEAD_Y - 5.2, 1.75, 0.0, HEAD_Y + 0.5, -11.0),
    };
    let p = eng(g.lane, u, v, z);
    let t = eng(g.lane, look_u, look_v, 0.0);
    let yaw = 180.0 + (t.x - p.x).atan2(t.z - p.z).to_degrees(); // QA cam: yaw 180 = +z, 270 = +x
    (p, yaw, pitch)
}

/// Play the simulation's sound events + keep the ball roll loop going.
fn sounds162(st: &mut State, g: &mut Game) {
    sounds163(&mut st.roll, g, 1.0);
}

/// alley163: sounds of any lane's game (`gain` < 1 for the crowd's lanes).
fn sounds163(roll: &mut Option<stilwater_audio::VoiceId>, g: &mut Game, gain: f32) {
    let mut ev = std::mem::take(&mut g.snd);
    let lane = g.lane;
    let at = |u: f32, v: f32| eng(lane, u, v, ZL + 0.15);
    let strength = |e: &Snd| match *e {
        Snd::Heavy(_, _, s) => 2.0 + s,
        Snd::Thud(_, _, s) => 2.0 + s,
        Snd::Pit(..) | Snd::Gutter(..) => 2.5,
        Snd::Clack(_, _, s) => s,
        Snd::Down(..) => 0.45,
    };
    ev.retain(|e| strength(e) > 0.06);
    ev.sort_by(|a, b| strength(b).total_cmp(&strength(a)));
    for e in ev.iter().take(6) {
        match *e {
            Snd::Heavy(u, v, s) => play162(Snd162::Heavy, at(u, v), (0.45 + 0.55 * s) * gain),
            Snd::Clack(u, v, s) => play162(Snd162::Clack, at(u, v), (0.25 + 0.6 * s) * gain),
            Snd::Down(u, v) => play162(Snd162::Down, at(u, v), 0.45 * gain),
            Snd::Thud(u, v, s) => play162(Snd162::Thud, at(u, v), (0.8 + 0.2 * s) * gain),
            Snd::Gutter(u, v) => play162(Snd162::Gutter, at(u, v), 0.9 * gain),
            Snd::Pit(u, v) => play162(Snd162::Pit, at(u, v), gain),
        }
    }
    // roll loop: louder / higher with speed, hollow in the gutter
    let b = g.ball;
    let sp = (b.vu * b.vu + b.vv * b.vv).sqrt();
    let rolling = b.live && b.h <= 0.0 && sp > 0.2;
    if rolling {
        let pos = eng(lane, b.u, b.v, ZL + BALL_R);
        let vol = (0.55 + 0.45 * (sp / 9.0).clamp(0.0, 1.0)) * if b.gutter { 1.0 } else { 0.95 } * gain;
        let pitch = if b.gutter { 0.72 + 0.02 * sp } else { 0.82 + 0.035 * sp };
        match *roll {
            Some(v) => crate::sfx::heli47_update(v, pos, vol, pitch),
            None => {
                let snd = snd162::get();
                let n = snd.roll.len();
                *roll = crate::sfx::heli47_start(snd.roll.clone(), snd162::RATE, pos, vol, 0, n);
                log::info!("bowl162: roll loop lane {} {:?} ({} one-shots so far)", lane + 1, *roll, snd.var.load(Ordering::Relaxed));
            }
        }
    } else if let Some(v) = roll.take() {
        crate::sfx::heli47_stop(v);
    }
}

#[derive(Clone, Copy)]
enum Snd162 {
    Clack,
    Heavy,
    Down,
    Thud,
    Gutter,
    Pit,
    Sweep,
}

fn play162(k: Snd162, pos: Vec3, vol: f32) {
    let s = snd162::get();
    let n = s.var.fetch_add(1, Ordering::Relaxed);
    let pick = |v: &Vec<Vec<i16>>| v[n % v.len()].clone();
    let pcm = match k {
        Snd162::Clack => pick(&s.clack),
        Snd162::Heavy => pick(&s.heavy),
        Snd162::Down => pick(&s.down),
        Snd162::Thud => s.thud.clone(),
        Snd162::Gutter => s.gutter.clone(),
        Snd162::Pit => s.pit.clone(),
        Snd162::Sweep => s.sweep.clone(),
    };
    let _ = crate::sfx::bike124_once(pcm, snd162::RATE, pos, vol.clamp(0.0, 1.0));
}

/// bowl162: generated bowling sounds (SR1 has no bowling audio; all GUESSED synthesis: damped modes + filtered noise).
mod snd162 {
    use std::f32::consts::PI;
    pub const RATE: u32 = 22050;
    pub struct Snds {
        pub roll: Vec<i16>,
        pub clack: Vec<Vec<i16>>,
        pub heavy: Vec<Vec<i16>>,
        pub down: Vec<Vec<i16>>,
        pub thud: Vec<i16>,
        pub gutter: Vec<i16>,
        pub pit: Vec<i16>,
        pub sweep: Vec<i16>,
        pub var: std::sync::atomic::AtomicUsize,
    }
    struct Rng(u32);
    impl Rng {
        fn f(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            (self.0 as f32 / u32::MAX as f32) * 2.0 - 1.0
        }
    }
    fn pcm(v: &[f32], peak: f32) -> Vec<i16> {
        let m = v.iter().fold(1e-6f32, |a, x| a.max(x.abs()));
        v.iter().map(|x| (x / m * peak * 32767.0) as i16).collect()
    }
    /// damped sine modes (freq, amp, decay s) + a lowpassed noise burst
    fn hit(r: &mut Rng, dur: f32, modes: &[(f32, f32, f32)], noise: f32, ntau: f32, lp: f32) -> Vec<f32> {
        let n = (dur * RATE as f32) as usize;
        let mut out = vec![0.0f32; n];
        for &(f, a, tau) in modes {
            let ph = r.f() * PI;
            for (i, o) in out.iter_mut().enumerate() {
                let t = i as f32 / RATE as f32;
                *o += a * (-t / tau).exp() * (2.0 * PI * f * t + ph).sin();
            }
        }
        let mut y = 0.0;
        for (i, o) in out.iter_mut().enumerate() {
            let t = i as f32 / RATE as f32;
            y += lp * (r.f() - y);
            *o += noise * y * (-t / ntau).exp();
        }
        let att = (0.0015 * RATE as f32) as usize;
        for (i, o) in out.iter_mut().enumerate().take(att) {
            *o *= i as f32 / att as f32;
        }
        out
    }
    /// bowl162c: narrow resonator (RBJ band-pass biquad, peak gain 1) - noise through it = a smooth tonal rumble, not grit
    fn reso(x: &[f32], f: f32, q: f32) -> Vec<f32> {
        let w = 2.0 * PI * f / RATE as f32;
        let al = w.sin() / (2.0 * q);
        let a0 = 1.0 + al;
        let (b0, b2, a1, a2) = (al / a0, -al / a0, -2.0 * w.cos() / a0, (1.0 - al) / a0);
        let (mut x1, mut x2, mut y1, mut y2) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        x.iter()
            .map(|&x0| {
                let y = b0 * x0 + b2 * x2 - a1 * y1 - a2 * y2;
                x2 = x1;
                x1 = x0;
                y2 = y1;
                y1 = y;
                y
            })
            .collect()
    }
    fn mix(a: &mut [f32], b: &[f32], at: usize, g: f32) {
        for (i, x) in b.iter().enumerate() {
            if let Some(o) = a.get_mut(at + i) {
                *o += x * g;
            }
        }
    }
    fn build() -> Snds {
        let mut r = Rng(0x2545_f491);
        let clack = (0..6)
            .map(|k| {
                // bowl162d (USER: "a bit darker for the pins"): lower modes, faster-dying overtones, duller noise
                let f = 640.0 + 80.0 * k as f32 + 40.0 * r.f();
                pcm(&hit(&mut r, 0.32, &[(f, 1.0, 0.055), (f * 1.62, 0.6, 0.032), (f * 2.45, 0.28, 0.018), (f * 3.6, 0.1, 0.008)], 0.45, 0.005, 0.22), 0.85)
            })
            .collect();
        let heavy = (0..4)
            .map(|k| {
                let f = 560.0 + 70.0 * k as f32 + 30.0 * r.f();
                let lo = 250.0 + 25.0 * r.f();
                let mut a = hit(&mut r, 0.5, &[(lo, 1.0, 0.1), (410.0, 0.7, 0.06), (f, 0.9, 0.05), (f * 1.58, 0.45, 0.03), (f * 2.5, 0.18, 0.015)], 0.7, 0.01, 0.16);
                // the rack scattering right after the hit
                for j in 0..5 {
                    let b = hit(&mut r, 0.25, &[(f * (1.1 + 0.15 * j as f32), 0.6, 0.04), (f * 1.9, 0.25, 0.018)], 0.3, 0.005, 0.2);
                    let at = ((0.02 + 0.03 * j as f32 + 0.01 * r.f()) * RATE as f32) as usize;
                    mix(&mut a, &b, at, 0.45 / (1.0 + j as f32 * 0.4));
                }
                pcm(&a, 0.9)
            })
            .collect();
        let down = (0..3)
            .map(|k| {
                let f = 190.0 + 45.0 * k as f32;
                let hi = 850.0 + 80.0 * r.f();
                let mut a = hit(&mut r, 0.4, &[(f, 1.0, 0.07), (f * 2.3, 0.5, 0.04), (hi, 0.2, 0.015)], 0.35, 0.006, 0.14);
                let b = hit(&mut r, 0.2, &[(f * 1.1, 0.6, 0.045), (900.0, 0.15, 0.012)], 0.2, 0.004, 0.14);
                mix(&mut a, &b, (0.075 * RATE as f32) as usize, 0.45);
                pcm(&a, 0.8)
            })
            .collect();
        // bowl162b (USER: only the pin hits were audible): every sound now has most of its energy at 200-2000 Hz (small speakers)
        // bowl162c (USER: "sounds like hitting sand in minecraft"): tonal knocks, the noise only a soft attack
        let thud = pcm(&hit(&mut r, 0.55, &[(88.0, 0.7, 0.14), (176.0, 1.0, 0.1), (300.0, 0.75, 0.07), (510.0, 0.45, 0.045), (870.0, 0.2, 0.02)], 0.12, 0.004, 0.08), 0.95);
        let gutter = pcm(&hit(&mut r, 0.5, &[(140.0, 0.8, 0.1), (265.0, 1.0, 0.07), (455.0, 0.6, 0.045), (780.0, 0.3, 0.025)], 0.1, 0.004, 0.08), 0.9);
        let mut pit = hit(&mut r, 0.9, &[(80.0, 0.8, 0.25), (150.0, 1.0, 0.16), (260.0, 0.7, 0.1), (430.0, 0.4, 0.06)], 0.12, 0.01, 0.06);
        for j in 0..3 {
            let b = hit(&mut r, 0.3, &[(650.0 + 120.0 * j as f32, 0.5, 0.035), (1050.0, 0.2, 0.015)], 0.25, 0.005, 0.2);
            mix(&mut pit, &b, ((0.05 + 0.07 * j as f32) * RATE as f32) as usize, 0.25);
        }
        let pit = pcm(&pit, 0.9);
        // roll: two-pole lowpassed noise (rumble) + a little mid band, seamless loop (end crossfaded into the start)
        let (n, x) = ((2.4 * RATE as f32) as usize, (0.3 * RATE as f32) as usize);
        // bowl162c: noise through narrow lane / ball resonances = a smooth hum-like roar (no hiss), slow wobble from the rotation
        let mut ex = vec![0.0f32; n + x];
        let mut l = 0.0f32;
        for e in ex.iter_mut() {
            l += 0.15 * (r.f() - l);
            *e = l;
        }
        let mut a = vec![0.0f32; n + x];
        for (f, q, g) in [(92.0, 10.0, 1.0), (184.0, 14.0, 0.9), (290.0, 18.0, 0.6), (430.0, 22.0, 0.35), (640.0, 26.0, 0.15)] {
            let y = reso(&ex, f, q);
            for (o, v) in a.iter_mut().zip(y) {
                *o += g * v;
            }
        }
        for (i, o) in a.iter_mut().enumerate() {
            let t = i as f32 / RATE as f32;
            *o *= 1.0 + 0.2 * (2.0 * PI * 2.5 * t).sin();
        }
        let mut roll = a[..n].to_vec();
        for i in 0..x {
            let k = i as f32 / x as f32;
            roll[i] = a[i] * k + a[n + i] * (1.0 - k);
        }
        let roll = pcm(&roll, 0.9);
        // pinsetter: sweep bar + rattling pins + motor hum
        let sn = (1.5 * RATE as f32) as usize;
        let mut sw = vec![0.0f32; sn];
        let (mut b1, mut b2) = (0.0f32, 0.0f32);
        for (i, o) in sw.iter_mut().enumerate() {
            let t = i as f32 / RATE as f32;
            let w = r.f();
            b1 += 0.1 * (w - b1);
            b2 += 0.03 * (w - b2);
            let env = (t / 0.15).min(1.0) * ((1.5 - t) / 0.4).clamp(0.0, 1.0);
            *o = env * ((b1 - b2) * 0.5 + 0.12 * (2.0 * PI * 118.0 * t).sin() + 0.05 * (2.0 * PI * 236.0 * t).sin());
        }
        for _ in 0..10 {
            let f = 650.0 + 300.0 * r.f().abs();
            let b = hit(&mut r, 0.2, &[(f, 0.5, 0.035), (f * 1.7, 0.2, 0.012)], 0.15, 0.004, 0.2);
            let at = ((0.2 + 0.9 * r.f().abs()) * RATE as f32) as usize;
            mix(&mut sw, &b, at, 0.25);
        }
        let sweep = pcm(&sw, 0.7);
        Snds { roll, clack, heavy, down, thud, gutter, pit, sweep, var: std::sync::atomic::AtomicUsize::new(0) }
    }
    pub fn get() -> &'static Snds {
        static S: std::sync::OnceLock<Snds> = std::sync::OnceLock::new();
        S.get_or_init(build)
    }
}

/// HUD lines of the game / the lane prompt.
pub(super) fn bowl161_hud(h: &mut crate::mission::hud::MissionHud) {
    if !on() {
        return;
    }
    ST.with(|s| {
        let st = s.borrow();
        if let Some(g) = st.game.as_ref().filter(|_| on162()) {
            // bowl162: scorecard + meters top-left, only the key help at the bottom while aiming
            h.objective = None;
            h.objective_rich = None;
            h.help = None;
            h.help_rich = None;
            h.help_alpha = None;
            let sc = g.scores();
            h.bowl162 = Some(crate::mission::hud::Bowl162 {
                lane: format!("LANE {}", g.lane + 1),
                marks: g.marks(),
                scores: sc,
                total: g.total(),
                cur: (g.phase != Phase::Over).then(|| g.frame_no().clamp(1, 10) - 1),
                meters: matches!(g.phase, Phase::Aim | Phase::Approach).then(|| [g.power, g.aim / 0.06, g.spin]),
                best: st.best,
            });
            if g.phase == Phase::Aim {
                h.prompt = Some("A/D: move   Q/E: aim   Z/C: hook   hold SPACE: power, release to bowl   BACKSPACE: quit".into());
            }
            if g.phase == Phase::Over {
                h.end = Some(("GAME OVER".into(), format!("Final score {}", g.total()), vec![g.sheet()], 1.0));
            }
        } else if let Some(g) = st.game.as_ref() {
            h.objective = Some(format!("GUTTER BALL LANES - lane {}   frame {}   ball {}   score {}", g.lane + 1, g.frame_no().min(10), g.ball_no() + 1, g.total()));
            h.objective_rich = None;
            h.help = Some(g.sheet());
            h.help_rich = None;
            h.help_alpha = None;
            if g.phase == Phase::Aim {
                h.bars35.push(("POWER".into(), g.power));
                h.bars35.push(("AIM".into(), 0.5 + g.aim / 0.12));
                h.bars35.push(("HOOK".into(), 0.5 + g.spin * 0.5));
                h.prompt = Some("A/D: move   Q/E: aim   Z/C: hook   hold SPACE: power, release to bowl   BACKSPACE: quit".into());
            }
            if g.phase == Phase::Over {
                h.end = Some(("GAME OVER".into(), format!("Final score {}", g.total()), vec![g.sheet()], 1.0));
            }
        } else if let Some(i) = st.near {
            h.prompt = Some(if st.near_taken { format!("Lane {} is taken - try another lane", i + 1) } else { format!("Press E to bowl on lane {} (${PRICE} a game)", i + 1) });
        }
        if let Some((m, _)) = st.note.as_ref() {
            if st.game.as_ref().is_some_and(|g| g.phase != Phase::Over) || st.game.is_none() {
                h.cutscene = None;
                h.timer34 = None;
                h.help = Some(match &h.help { Some(x) if st.game.is_some() => format!("{m}      {x}"), _ => m.clone() });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn game_with(rolls: &[&[u8]]) -> Game {
        let mut g = Game::new(0, sr_render::FlyCamera::default());
        g.frames = rolls.iter().map(|f| f.to_vec()).collect();
        g
    }
    #[test]
    fn bowl161_scoring() {
        let mut perfect: Vec<&[u8]> = vec![&[10u8][..]; 9];
        perfect.push(&[10u8, 10, 10][..]);
        assert_eq!(game_with(&perfect).total(), 300);
        let mut spares: Vec<&[u8]> = vec![&[5u8, 5][..]; 9];
        spares.push(&[5u8, 5, 5][..]);
        assert_eq!(game_with(&spares).total(), 150);
        let open: Vec<&[u8]> = vec![&[9u8, 0][..]; 10];
        assert_eq!(game_with(&open).total(), 90);
        let g = game_with(&[&[10u8][..], &[7u8, 3][..], &[9u8, 0][..]]);
        assert_eq!(g.scores(), vec![Some(20), Some(39), Some(48)]);
        assert!(g.sheet().starts_with("1:X=20  2:7/=39  3:9-=48"), "{}", g.sheet());
    }
    #[test]
    fn bowl161_full_rack_strike_possible() {
        // a pocket shot with hook knocks most of the rack (simulation sanity)
        let mut best = 0;
        for k in 0..12 {
            let mut g = Game::new(0, sr_render::FlyCamera::default());
            g.u0 = 0.10 + k as f32 * 0.01;
            g.aim = -0.012;
            g.spin = -0.35;
            g.power = 0.85;
            g.throw();
            let mut t = 0.0;
            while (g.moving() || t < 1.0) && t < 9.0 {
                g.step(1.0 / 240.0);
                t += 1.0 / 240.0;
            }
            let down = g.pins.iter().filter(|p| !p.up()).count();
            best = best.max(down);
        }
        assert!(best >= 7, "best {best} pins");
    }
    #[test]
    fn bowl162_sounds() {
        let s = snd162::get();
        let all: Vec<&Vec<i16>> = [&s.roll, &s.thud, &s.gutter, &s.pit, &s.sweep].into_iter().chain(s.clack.iter()).chain(s.heavy.iter()).chain(s.down.iter()).collect();
        for p in all {
            let peak = p.iter().map(|x| (*x as i32).abs()).max().unwrap_or(0);
            assert!(p.len() > 1000 && peak > 8000 && peak < 32767, "len {} peak {peak}", p.len());
        }
        if let Ok(dir) = std::env::var("STILWATER_B162_WAV") {
            let wav = |name: &str, p: &[i16]| {
                let mut b = Vec::new();
                let n = (p.len() * 2) as u32;
                b.extend_from_slice(b"RIFF");
                b.extend_from_slice(&(36 + n).to_le_bytes());
                b.extend_from_slice(b"WAVEfmt ");
                for v in [16u32] { b.extend_from_slice(&v.to_le_bytes()); }
                for v in [1u16, 1] { b.extend_from_slice(&v.to_le_bytes()); }
                for v in [snd162::RATE, snd162::RATE * 2] { b.extend_from_slice(&v.to_le_bytes()); }
                for v in [2u16, 16] { b.extend_from_slice(&v.to_le_bytes()); }
                b.extend_from_slice(b"data");
                b.extend_from_slice(&n.to_le_bytes());
                for x in p { b.extend_from_slice(&x.to_le_bytes()); }
                std::fs::write(format!("{dir}/{name}.wav"), b).unwrap();
            };
            wav("roll", &s.roll); wav("thud", &s.thud); wav("gutter", &s.gutter); wav("pit", &s.pit); wav("sweep", &s.sweep);
            wav("clack", &s.clack[0]); wav("heavy", &s.heavy[0]); wav("down", &s.down[0]);
        }
        // the roll loop has no click at the seam
        let (a, b) = (s.roll[0] as i32, *s.roll.last().unwrap() as i32);
        assert!((a - b).abs() < 3000, "seam {a} {b}");
    }
    #[test]
    fn bowl161_gutter() {
        let mut g = Game::new(0, sr_render::FlyCamera::default());
        g.u0 = 0.4;
        g.aim = 0.06;
        g.power = 0.5;
        g.throw();
        for _ in 0..(240 * 6) {
            g.step(1.0 / 240.0);
        }
        assert!(g.ball.gutter);
        assert_eq!(g.pins.iter().filter(|p| !p.up()).count(), 0);
    }
}
