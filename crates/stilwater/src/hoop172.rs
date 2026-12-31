// SPDX-License-Identifier: Apache-2.0
//! hoop172 (USER s172 #310 "upgrade that shit"): streetball upgrade on top of hoop171 (child module of hoop171.rs).
//! STILWATER_HOOP172 (default ON, =0 = the s171 P1 shootaround exactly):
//!  - presentation: radar / health / weapon / crosshair HUD hidden in a game (scorebug only, hud.rs asks bare172()), closer 2K
//!    broadcast camera (player ~1/4..1/3 of the screen height, leads the run, keeps the hoop in frame), ball drawn IN the hand(s)
//!    (the rendered ball follows where the arm IK really put the wrist: dribble top + two-hand set point).
//!  - moves: F = spin move, C = step-back, layup from > 2 m = hop step (all keyed / procedural on the retail jump clips: GUESSED).
//! STILWATER_HOOP172_1V1 (default ON): 1v1 to 21 vs ONE CPU player (retail ped preset PD_X_M_GenericYoung-01, VERIFIED loads in
//! alley163) at the east hoop: guards (spot between you and the rim, reaction lag), contests (jump + hands up, adds shot error),
//! blocks (close + not green), steals vs the dribble (crossover / spin protect, ball on the far side is safer), rebound race,
//! offence (clear past the arc after a turnover / defensive rebound, size up, drive away from you -> layup / dunk, or pull-up
//! jumper), body collision. Possession after a basket: ALTERNATE (the side that was scored on gets the check ball, GUESSED).
//! Every rule / number here is GUESSED (no retail basketball exists in SR1).
use super::*;
use crate::entities::{Anim, GpuChar, LoadedChar, advance_global, blend_global, load_char, palette_of, upload_char};
use sr_character::Locomotion;
use std::sync::mpsc::{Receiver, channel};

pub(in crate::app) fn on172() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HOOP172").map_or(true, |v| v.trim() != "0"))
}
pub(in crate::app) fn v1on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    on172() && *ON.get_or_init(|| std::env::var("STILWATER_HOOP172_1V1").map_or(true, |v| v.trim() != "0"))
}
/// A game runs with HOOP172: hud.rs draws no radar / health / weapon / crosshair / cash (scorebug only).
pub(in crate::app) fn bare172() -> bool {
    on() && on172() && (playing() || super::hoop174_team::menu_open()) // team174: also while the mode menu is up
}

/// The 1v1 hoop (east, PRbbBoardA03).
pub(super) const HOOP: usize = 0;
const PRESET: &str = "PD_X_M_GenericYoung-01";
const BODY_R: f32 = 0.40; // GUESSED body radius (each); hoop176: was 0.36, two crouched men stood inside each other
const DEF_V: f32 = 5.0; // GUESSED CPU top speed (m/s)
const DEF_A: f32 = 15.0; // GUESSED accel (m/s^2)
pub(super) const CLOCK172: f32 = 300.0; // GUESSED 5:00 for 1v1

// ---------------------------------------------------------------- CPU body (GPU side, lives in Running.hoop172)
#[derive(Default)]
pub(in crate::app) struct Gfx172 {
    ch: Option<GpuChar>,
    rx: Option<Receiver<Option<Box<LoadedChar>>>>,
    asked: bool,
    failed: bool,
    up175: Option<super::hoop175_load::CharUp>, // world175: textures going up staged
    palette: Vec<Mat4>,
    transform: Mat4,
    show: bool,
}

impl Gfx172 {
    fn poll(&mut self, renderer: &mut sr_render::Renderer, packs: &Option<std::path::PathBuf>) {
        if self.ch.is_some() || self.failed {
            return;
        }
        if !self.asked {
            self.asked = true;
            let Some(dir) = packs.clone().or_else(|| std::env::var_os("SR1_PACKFILES").map(Into::into)) else {
                self.failed = true;
                return;
            };
            let (tx, rx) = channel();
            self.rx = Some(rx);
            let _ = std::thread::Builder::new().name("hoop172".into()).spawn(move || {
                let load = || -> Option<Box<LoadedChar>> {
                    let packs = sr_formats::vpp::PackSet::open_dir(&dir).ok()?;
                    let assets = sr_character::Assets::from_packset(std::sync::Arc::new(packs));
                    match load_char(&assets, PRESET) {
                        Ok(mut c) => {
                            c.prebuild_textures();
                            Some(Box::new(c))
                        }
                        Err(e) => {
                            log::warn!("hoop172: {PRESET}: {e}");
                            None
                        }
                    }
                };
                let _ = tx.send(load());
            });
            return;
        }
        if let Some(u) = self.up175.as_mut() { // world175: textures over several frames, then the models
            if u.step(renderer) && let Some(u) = self.up175.take() {
                self.ch = u.finish(renderer, PRESET);
                self.failed = self.ch.is_none();
            }
            return;
        }
        if let Some(rx) = &self.rx
            && let Ok(mut m) = rx.try_recv()
        {
            if super::hoop175_load::on175() && let Some(c) = m.take() { // world175
                self.up175 = Some(super::hoop175_load::CharUp::new(c));
                return;
            }
            match m.and_then(|c| upload_char(renderer, *c)) {
                Some(c) => {
                    log::info!("hoop172: CPU player {PRESET} ready ({} bones, {} locomotion clips)", c.ch.rig.bones.len(), c.clips.len());
                    self.ch = Some(c);
                }
                None => {
                    log::warn!("hoop172: CPU player model failed");
                    self.failed = true;
                }
            }
        }
    }

    /// The CPU player's body (call next to hoop171_instances).
    pub(in crate::app) fn instances(&self) -> Vec<sr_render::EntityInstance<'_>> {
        let mut out = Vec::new();
        if !self.show || self.palette.is_empty() || !playing() {
            return out;
        }
        if let Some(c) = &self.ch {
            for model in &c.models {
                out.push(sr_render::EntityInstance { model, transform: self.transform, palette: Some(&self.palette), paint: [1.0; 3] });
            }
        }
        out
    }
}

// ---------------------------------------------------------------- moves (spin / step-back)
#[derive(Clone, Copy, Debug)]
pub(super) struct Mv {
    /// 1 = step-back, 2 = spin
    pub(super) kind: u8,
    pub(super) t: f32,
    pub(super) f0: f32,
    pub(super) dir: Vec3,
    pub(super) done_k: f32,
}
pub(super) fn mv_dur(kind: u8) -> f32 {
    if kind == 1 { 0.36 } else { 0.5 }
}
/// Body lift (m) of a move (step-back hop).
pub(super) fn mv_lift(m: &Mv) -> f32 {
    if m.kind == 1 { 0.13 * (std::f32::consts::PI * (m.t / mv_dur(1)).clamp(0.0, 1.0)).sin() } else { 0.0 }
}

// ---------------------------------------------------------------- 1v1 state
#[derive(Clone, Copy, Debug, PartialEq)]
enum Plan {
    Clear,
    Size,
    Drive,
}

pub(super) struct V1 {
    pub(super) cpu: u32,
    pub(super) cpu_ball: bool,
    pub(super) cleared: bool,
    pub(super) last_cpu: bool,
    pub(super) feet: Vec3,
    pub(super) facing: f32,
    vel: Vec3,
    anim: Anim,
    pub(super) act: Option<Act>,
    pub(super) hands: [Vec3; 2],
    lag: Vec3,
    react: Option<f32>,
    steal_cd: f32,
    pub(super) you_steal_cd: f32, // move176: read by the pose (your own swipe)
    stumble: f32,
    swipe: f32,
    cross176: Option<f32>, // move176: crossover running (s), one per drive, step-back running
    crossed: bool,
    mv176: Option<Mv>,
    /// move176: rebound jump running (s), cooldown
    reb176: Option<f32>,
    reb_cd: f32,
    plan: Plan,
    plan_t: f32,
    drive_side: f32,
    blocked_t: f32,
    phase: f32,
    side: f32,
    seed: u32,
    /// check ball pending: (delay, true = CPU gets it)
    pub(super) check: Option<(f32, bool)>,
    freeze: bool,
    dt: f32,
    pub(super) cpu_makes: u32,
    pub(super) cpu_shots: u32,
    force_meter: Option<f32>,
    force_drive: bool,
    force_steal: bool,
    force_dunk: bool,
    force_you_steal: bool,
    log_t: f32,
    sk: hoop174_shot::Skill, // shot175
}

/// shot175: the user pump fakes (`you` = his feet): a CPU defender close by may leave his feet (GUESSED 45%).
pub(super) fn bite175(v: &mut V1, you: Vec3) {
    if v.act.is_none() && v.react.is_none() && !v.freeze && flat(you - v.feet).length() < 2.0 && rnd(&mut v.seed) < 0.45 {
        v.react = Some(0.16);
        log::info!("shot175: CPU bites on the fake");
    }
}

fn rnd(s: &mut u32) -> f32 {
    *s ^= *s << 13;
    *s ^= *s >> 17;
    *s ^= *s << 5;
    *s as f32 / u32::MAX as f32
}

fn floor_at(p: Vec3) -> Vec3 {
    Vec3::new(p.x, FLOOR, p.z)
}

pub(super) fn new_v1() -> V1 {
    let p = floor_at(rim(HOOP) + out_dir(HOOP) * 4.6);
    V1 {
        cpu: 0,
        cpu_ball: false,
        cleared: true,
        last_cpu: false,
        feet: p,
        facing: face(p, p + out_dir(HOOP)),
        vel: Vec3::ZERO,
        anim: Anim::new(Locomotion::Idle, 0.0),
        act: None,
        hands: [p + Vec3::Y; 2],
        lag: p,
        react: None,
        steal_cd: 3.0,
        you_steal_cd: 0.0,
        stumble: 0.0,
        swipe: 0.0,
        cross176: None,
        crossed: false,
        mv176: None,
        reb176: None,
        reb_cd: 0.0,
        plan: Plan::Size,
        plan_t: 0.0,
        drive_side: 1.0,
        blocked_t: 0.0,
        phase: 0.5,
        side: 1.0,
        seed: 0x9e37_79b9,
        check: None,
        freeze: false,
        dt: 0.0,
        cpu_makes: 0,
        cpu_shots: 0,
        force_meter: None,
        force_drive: false,
        force_steal: false,
        force_dunk: false,
        force_you_steal: false,
        log_t: 0.0,
        sk: Default::default(),
    }
}

/// play177 (#310): the 1v1 CPU goes to where the ball will be at hand height and jumps with the right lead (default ON, LOOKED out/s177/play177/s_r2.jpg; =0 = s176 rule).
fn reb177_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_REB177").map_or(true, |v| v.trim() != "0"))
}
/// play177: the real ball physics run ahead: (seconds, floor point) of the first moment the ball is inside the height band while it is not
/// going up. `lead` = the times that count, `hi` = top of the band `t` seconds from now. None = it goes in, hits the floor or passes too high.
fn ball_ahead177(ball: &Ball, lead: (f32, f32), hi: impl Fn(f32) -> f32) -> Option<(f32, Vec3)> {
    let h = 1.0 / 240.0;
    let mut b = *ball;
    let mut hits = Hits::default();
    for i in 1..=(lead.1 / h) as u32 {
        if b.step(h, &mut hits) || hits.floor > 0 {
            return None;
        }
        let t = i as f32 * h;
        if t >= lead.0 && b.v.y < 0.6 && b.p.y > FLOOR + 2.15 && b.p.y < FLOOR + hi(t) {
            return Some((t, floor_at(b.p)));
        }
    }
    None
}

fn steer(v: &mut V1, target: Vec3, speed: f32, dt: f32) {
    let d = flat(target - v.feet);
    let len = d.length();
    let want = if len < 0.04 || speed <= 0.0 { Vec3::ZERO } else { d / len * speed.min(len * 4.0) };
    v.vel += (want - v.vel).clamp_length_max(DEF_A * dt);
    v.feet += v.vel * dt;
}

/// Shot error -> launch velocity (same tuning as the player's hoop171_release: GUESSED).
fn aim(p0: Vec3, r: Vec3, kind: Kind, e: f32, k_seed: f32) -> Vec3 {
    let d = flat(r - p0).length();
    let dir = flat(r - p0).normalize_or(Vec3::X);
    let side = Vec3::new(-dir.z, 0.0, dir.x);
    let scale = 0.6 + d / 7.0;
    let long = if e == 0.0 { 0.0 } else { e.signum() * (0.10 + 1.3 * e.abs()) * scale };
    let k = ((k_seed * 2.399 + 1.3).sin() + (d * 3.1).cos() * 0.5).clamp(-1.0, 1.0);
    let lat = k * 0.9 * e.abs() * scale;
    let t = r + dir * long + side * lat;
    let ang = match kind {
        Kind::Layup => 62f32.to_radians(),
        _ if d < 2.0 => 58f32.to_radians(),
        _ => 52f32.to_radians(),
    };
    launch(p0, t, ang).unwrap_or(dir * 4.0 + Vec3::Y * 4.0)
}

/// Contest of a shot released at `from` toward the 1v1 hoop by a defender at `def` (true = jumping): (0..1, in front).
fn contest(def: Vec3, from: Vec3, jumping: bool) -> (f32, bool) {
    let dir = flat(rim(HOOP) - from).normalize_or(-out_dir(HOOP));
    let d = flat(def - from).length();
    let front = flat(def - from).dot(dir) > 0.0;
    let c = if front { ((2.3 - d) / 1.3).clamp(0.0, 1.0) * if jumping { 1.0 } else { 0.55 } } else { 0.0 };
    (c, front)
}

/// Player shot hook (hoop171_release): extra error from the CPU contest + a planned block. Returns (error, block time, contested).
pub(super) fn player_contest(g: &mut Game, from: Vec3, kind: Kind, e: f32) -> (f32, Option<f32>, bool) {
    let Some(v) = g.v1.as_mut() else { return (e, None, false) };
    let jumping = v.act.is_some_and(|a| a.kind == Kind::Contest) || v.react.is_some();
    let (c, front) = contest(v.feet, from, jumping);
    let mut e2 = e;
    let extra = c * 0.08;
    if extra > 0.01 {
        let sg = if rnd(&mut v.seed) < 0.5 { -1.0 } else { 1.0 };
        e2 = if e == 0.0 { sg * extra } else { e + e.signum() * extra };
    }
    let d = flat(v.feet - from).length();
    let block = (jumping && front && !v.freeze && ((e != 0.0 && d < 1.35) || (kind == Kind::Layup && d < 1.0 && rnd(&mut v.seed) < 0.3))).then_some(0.11);
    if c > 0.0 || block.is_some() {
        log::info!("hoop172: player shot contested c {c:.2} d {d:.2} e {e:.3} -> {e2:.3} block {block:?}");
    }
    (e2, block, c > 0.35)
}

fn cpu_meter(v: &mut V1, kind: Kind) -> f32 {
    let x = rnd(&mut v.seed);
    let s = if rnd(&mut v.seed) < 0.5 { -1.0 } else { 1.0 };
    let m: f32 = if kind == Kind::Layup {
        if x < 0.7 { 0.85 } else { 0.85 + s * 0.1 }
    } else if x < 0.45 {
        0.85
    } else if x < 0.75 {
        0.85 + s * 0.085
    } else {
        0.85 + s * 0.16
    };
    m.min(0.99)
}

fn cpu_begin(v: &mut V1, kind: Kind, meter: f32) {
    let c = CLIPS.get();
    let (j0, air, lift) = match kind {
        Kind::Jump => (c.and_then(|c| c.jm_jump.as_ref()).map_or(0.3, |a| a.duration().clamp(0.15, 0.6)), 0.62, 0.42),
        Kind::Layup => (0.3, 0.72, 0.55),
        Kind::Dunk => (0.32, 0.95, 0.85),
        Kind::Contest => (0.14, 0.62, 0.5),
    };
    let facing = if kind == Kind::Contest { v.facing } else { face(v.feet, rim(HOOP)) };
    let turn = hoop174_shot::turn(v.facing, facing); // shot175
    let j0 = if kind == Kind::Jump { hoop174_shot::jump_j0(j0) } else { j0 };
    v.facing = facing;
    if matches!(kind, Kind::Jump | Kind::Contest) {
        v.vel = Vec3::ZERO;
    }
    v.act = Some(Act { kind, t: 0.0, hoop: HOOP, from: v.feet, qa_meter: Some(meter), released: kind == Kind::Contest, rel_t: 0.0, facing, j0, air, lift, hop: 0.0, b0: None, turn });
    log::info!("hoop172: CPU {kind:?} from {:.2?} ({:.1} m) meter {meter:.2}", v.feet.to_array(), flat(rim(HOOP) - v.feet).length());
}

/// Wrist world position of the hand bone after the pose (rig convention: world = model * mirrorX * g).
pub(super) fn hand_world(rig: &sr_anim::Rig, g: &[Mat4], model: Mat4, right: bool) -> Option<Vec3> {
    let c = rig.find(if right { "R-Hand" } else { "L-Hand" })?;
    let m = g.get(c)?;
    Some((model * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0))).transform_point3(m.w_axis.truncate()))
}

impl crate::app::Running {
    /// The CPU player + 1v1 rules, once per frame from hoop171_play (after the player's own actions, before the camera).
    pub(super) fn hoop172_update(&mut self, st: &mut State, g: &mut Game, steal_press: bool, dt: f32) {
        self.hoop172.poll(&mut self.renderer, &self.cs_packs);
        let Some(mut v) = g.v1.take() else { return };
        v.dt = dt;
        let you = self.player.position();
        let r = rim(HOOP);
        let o = out_dir(HOOP);
        v.steal_cd -= dt;
        v.you_steal_cd -= dt;
        v.stumble -= dt;
        v.swipe -= dt;
        // ---- check ball after a basket
        if g.over.is_some() {
            v.check = None;
        }
        if let Some((t, cpu)) = v.check.as_mut() {
            *t -= dt;
            if *t <= 0.0 {
                let cpu = *cpu;
                let top = floor_at(r + o * 7.4);
                let low = floor_at(r + o * 5.4);
                g.shot = None;
                g.catch = None;
                g.act = None;
                v.act = None;
                v.react = None;
                v.reb176 = None;
                v.mv176 = None;
                v.cross176 = None;
                v.vel = Vec3::ZERO;
                if cpu {
                    v.feet = top;
                    v.cpu_ball = true;
                    v.sk = hoop174_shot::Skill::check(); // shot175
                    g.has_ball = false;
                    self.player.place(low, face(low, top));
                    v.facing = face(top, r);
                } else {
                    v.feet = low;
                    v.cpu_ball = false;
                    g.has_ball = true;
                    g.sk = hoop174_shot::Skill::check(); // shot175
                    g.phase = 0.5;
                    self.player.place(top, face(top, r));
                    v.facing = face(low, top);
                }
                v.lag = v.feet;
                v.cleared = true;
                v.plan = Plan::Size;
                v.plan_t = 0.0;
                v.check = None;
                st.note = Some((if cpu { "CPU'S BALL - CHECK".into() } else { "YOUR BALL - CHECK".into() }, 1.4));
                log::info!("hoop172: check ball -> {} (YOU {} - {} CPU)", if cpu { "CPU" } else { "YOU" }, g.points, v.cpu);
            }
        }
        let you = if v.check.is_none() { self.player.position() } else { you };
        let over = g.over.is_some();
        // ---- ankle breakers (crossover / spin / step-back started this frame)
        if let Some(k) = g.move_start172.take()
            && !v.freeze
            && v.act.is_none()
            && flat(you - v.feet).length() < 1.9
        {
            let p = match k { 2 => 0.4, 1 => 0.3, _ => 0.28 };
            if rnd(&mut v.seed) < p {
                v.stumble = 0.85;
                st.note = Some(("ANKLES!".into(), 1.4));
                log::info!("hoop172: ankle breaker (move {k})");
            }
        }
        // ---- the CPU's move in progress (shot / contest)
        if let Some(mut a) = v.act.take() {
            a.t += dt;
            hoop174_shot::note_start(&mut a, g.ball.p, v.feet); // shot175
            if matches!(a.kind, Kind::Layup | Kind::Dunk) {
                let ofs = flat(a.from - r).normalize_or(o);
                let end = floor_at(r + ofs * if a.kind == Kind::Dunk { 0.7 } else { 1.0 });
                let k = hoop174_shot::carry(&a); // shot175
                v.feet = a.from.lerp(end, k);
            }
            match a.kind {
                Kind::Jump | Kind::Layup => {
                    let t_apex = a.j0 + a.air * 0.5;
                    let m = (0.85 * a.t / t_apex).min(1.0);
                    if !a.released && m >= a.qa_meter.unwrap_or(0.85) {
                        self.hoop172_cpu_release(st, g, &mut v, &mut a, m);
                    }
                }
                Kind::Dunk => {
                    if !a.released && a.t >= a.j0 + a.air * 0.62 {
                        a.released = true;
                        a.rel_t = a.t;
                        v.cpu_ball = false;
                        g.ball.p = r + Vec3::Y * 0.05 - flat(r - v.feet).normalize_or_zero() * 0.03;
                        g.ball.v = Vec3::new(0.0, -5.5, 0.0);
                        g.ball.w = Vec3::ZERO;
                        v.cpu_shots += 1;
                        v.last_cpu = true;
                        g.shot = Some(ShotRec { from: a.from, pts: 2, kind: Kind::Dunk, hits: Hits::default(), t: 0.0, grade: 0.0, cpu: true, valid: v.cleared, block: None, blocked: false });
                        g.cut = Some((0.0, HOOP));
                        log::info!("hoop172: CPU DUNK released");
                    }
                }
                Kind::Contest => {}
            }
            if a.kind != Kind::Contest && !a.released {
                g.ball.p = self.hoop171_ball_in_move(&a, v.feet);
                g.ball.v = Vec3::ZERO;
            }
            if a.t < a.j0 + a.air + 0.4 {
                v.act = Some(a);
            }
        }
        // ---- contest reaction to the player's shot
        if let Some(a) = g.act
            && matches!(a.kind, Kind::Jump | Kind::Layup | Kind::Dunk)
            && !a.released
            && v.act.is_none()
            && v.react.is_none()
            && !v.freeze
            && flat(you - v.feet).length() < 2.6
        {
            v.react = Some(0.1 + rnd(&mut v.seed) * 0.12);
        }
        if let Some(t) = v.react.as_mut() {
            *t -= dt;
            if *t <= 0.0 {
                v.react = None;
                if v.act.is_none() {
                    v.facing = face(v.feet, you);
                    cpu_begin(&mut v, Kind::Contest, 0.0);
                }
            }
        }
        // ---- possession logic (on the floor)
        if v.act.is_none() && !over && v.check.is_none() {
            v.reb_cd -= dt;
            if !v.cpu_ball {
                v.mv176 = None;
                v.cross176 = None;
            }
            if let Some(mut m) = v.mv176.take() {
                // move176: the step-back carries the body, then the jumper goes up
                m.t += dt;
                let k = smooth(m.t / mv_dur(1));
                v.feet += m.dir * (k - m.done_k) * 1.15;
                m.done_k = k;
                v.vel = Vec3::ZERO;
                v.facing = m.f0;
                v.sk.step_back(m.t);
                if m.t < mv_dur(1) {
                    v.mv176 = Some(m);
                } else {
                    let mt = cpu_meter(&mut v, Kind::Jump);
                    cpu_begin(&mut v, Kind::Jump, mt);
                }
            } else if let Some(t) = v.reb176 {
                // move176: the jump carries the body, the landing kills the speed
                if t > hoop174_team::REB_T0 + hoop174_team::REB_AIR {
                    v.vel *= (-9.0 * dt).exp();
                }
                v.feet += v.vel * dt;
                v.reb176 = (t + dt < hoop174_team::REB_END).then_some(t + dt);
                if v.reb176.is_none() && v.cpu_ball {
                    v.sk.recv(Some(g.ball.p - v.feet)); // the ball is in both hands at the chest: triple threat from here
                }
            } else if v.cpu_ball {
                self.hoop172_offence(st, g, &mut v, you, dt);
            } else if g.has_ball {
                self.hoop172_defence(st, g, &mut v, you, dt);
            } else {
                // loose ball / shot in the air: chase the rebound
                let b = g.ball.p;
                let bv = g.ball.v;
                let target = if bv.y < 0.0 && b.y > FLOOR + 1.2 {
                    let t = ((b.y - (FLOOR + 1.0)) / (-bv.y).max(1.0)).min(1.0);
                    b + flat(bv) * t
                } else if b.y > RIM_Y - 0.3 {
                    r + flat(b - r).normalize_or(o) * 1.4
                } else {
                    b
                };
                // play177: he reads the shot once it comes down, and stands where the hands meet the ball, not where it lands
                let live = reb177_on() && g.shot.as_ref().is_some_and(|s| s.t > 0.35 && !s.hits.made && !s.blocked && (s.hits.rim + s.hits.board > 0 || bv.y < 0.0));
                let target = if live { ball_ahead177(&g.ball, (0.0, 1.2), |_| 2.75).map_or(target, |q| q.1) } else { target };
                if !v.freeze {
                    steer(&mut v, floor_at(target), DEF_V, dt);
                }
                v.facing = face(v.feet, b);
                if super::hoop174_loco::move176_on() && !v.freeze && v.reb_cd <= 0.0 && v.stumble <= 0.0 && g.shot.as_ref().is_some_and(|s| s.t > 0.35 && !s.hits.made && !s.blocked) {
                    // move176: goes up for the ball that will be at hand height near him (same rule as the 3v3)
                    let (bp, lead) = if reb177_on() {
                        ball_ahead177(&g.ball, (0.27, 0.42), |t| 2.38 + hoop174_team::reb_lift(t)).map_or((None, 0.42), |q| (Some(q.1), q.0)) // play177
                    } else {
                        (hoop174_team::reb_at176(&g.ball), 0.42) // hoop176
                    };
                    let d = bp.map_or(9.0, |p| flat(p - v.feet).length());
                    // play177: off a running start the leap carries further
                    let reach = if reb177_on() { v.vel.dot(bp.map_or(Vec3::ZERO, |p| flat(p - v.feet).normalize_or_zero())).clamp(3.4, 4.8) } else { 3.4 };
                    if let Some(bp) = bp && d < if reb177_on() { reach * lead + 0.25 } else { 1.5 } {
                        v.reb176 = Some(0.0);
                        v.reb_cd = 1.6;
                        v.vel = (flat(bp - v.feet) / lead).clamp_length_max(if reb177_on() { reach + 0.2 } else { 3.4 });
                        log::info!("move176: CPU goes up for the rebound ({d:.2} m away, lead {lead:.2} s)");
                    }
                }
            }
        } else if v.act.is_none() {
            v.reb176 = v.reb176.map(|t| t + dt).filter(|t| *t < hoop174_team::REB_END); // move176: never hang in the air
            { let p = v.feet; steer(&mut v, p, 0.0, dt); }
        }
        // ---- player's steal try (E on defence)
        if steal_press && v.cpu_ball && v.act.is_none() && v.you_steal_cd <= 0.0 && !over {
            v.you_steal_cd = 0.9;
            let d = flat(g.ball.p - you).length();
            let near = flat(g.ball.p - v.feet).dot(flat(you - v.feet)) > 0.0;
            let p = if d > 1.35 { 0.0 } else if v.force_you_steal { 1.0 } else if near { 0.5 } else { 0.22 };
            v.force_you_steal = false;
            if rnd(&mut v.seed) < p {
                v.cpu_ball = false;
                g.has_ball = true;
                g.catch = Some((g.ball.p, 0.0));
                g.phase = 0.6;
                v.cleared = false;
                v.last_cpu = true;
                v.stumble = 0.5;
                st.note = Some(("STEAL! - CLEAR IT".into(), 1.6));
                log::info!("hoop172: player STEAL (d {d:.2} near {near})");
            } else {
                st.note = Some((if d > 1.35 { "TOO FAR".into() } else { "REACH...".into() }, 0.8));
                log::info!("hoop172: player steal missed (d {d:.2} near {near} p {p:.2})");
            }
        }
        // ---- player clears the ball past the arc
        if g.has_ball && !v.cleared && flat(you - r).length() > r3() + 0.3 {
            v.cleared = true;
            st.note = Some(("CLEARED".into(), 0.9));
        }
        // ---- the CPU's dribble
        {
            let (sp, h, b) = (flat(v.vel).length(), v.cpu_ball, v.act.is_some());
            v.sk.tick(dt, sp, h, b); // shot175
        }
        if v.cpu_ball && v.act.is_none() {
            let speed = flat(v.vel).length();
            let period = 0.62 - 0.22 * (speed / 6.0).clamp(0.0, 1.0);
            let before = v.phase;
            v.phase = (v.phase + dt / period).rem_euclid(1.0);
            if v.sk.holding() {
                v.phase = 0.0; // shot175
            }
            if before < 0.45 && v.phase >= 0.45 {
                play(Snd::Bounce, floor_at(g.ball.p), 0.5);
            }
            // keep the ball on the side away from the defender (GUESSED)
            let rr = right_of(v.facing);
            let want_side = if flat(you - v.feet).dot(rr) > 0.0 { -1.0 } else { 1.0 };
            if want_side != v.side && v.phase > 0.9 && v.cross176.is_none() {
                v.side = want_side;
            }
            let mut side = v.side;
            if let Some(c) = v.cross176.as_mut() {
                // move176: low and in front of the body to the other hand
                *c += dt;
                side = v.side * (1.0 - 2.0 * smooth(*c / 0.42));
                if *c >= 0.42 {
                    v.side = -v.side;
                    v.cross176 = None;
                    v.phase = 0.45;
                    side = v.side;
                }
            }
            let now = g.ball.p;
            if let Some(t) = v.reb176 {
                // move176: caught in the air: both hands bring it down to the chest
                g.ball.p = now;
                let to = hoop174_team::reb_hands(v.feet, v.facing, t);
                g.ball.p += (to - now) * (1.0 - (-22.0 * dt).exp());
                v.phase = 0.0;
            } else {
                g.ball.p = dribble_pos(v.feet, v.facing, side, v.phase, speed);
            }
            if hoop174_shot::on() && v.reb176.is_none() {
                g.ball.p = v.sk.ball(v.feet, v.facing, g.ball.p, now); // shot175
            }
            g.ball.v = v.vel;
        }
        // ---- CPU picks up a loose ball
        if !g.has_ball && !v.cpu_ball && v.act.is_none() && v.check.is_none() && !over && g.catch.is_none() {
            let shot_old = g.shot.as_ref().is_none_or(|s| s.t > 0.45);
            let high = v.reb176.is_some_and(|t| t > 0.24 && t < 0.72 && g.ball.p.y < FLOOR + 2.45 + hoop174_team::reb_lift(t)); // move176
            if shot_old && flat(g.ball.p - v.feet).length() < 0.75 && (high || g.ball.p.y < FLOOR + 2.0) {
                let reb = g.shot.is_some();
                v.cpu_ball = true;
                if v.reb176.is_some() {
                    v.sk = Default::default(); // hoop176: see gain() in hoop174_team
                } else {
                    v.sk.recv(Some(g.ball.p - v.feet)); // shot175
                }
                v.cleared = v.last_cpu && reb;
                v.plan = if v.cleared { Plan::Size } else { Plan::Clear };
                v.plan_t = 0.0;
                v.phase = 0.5;
                g.shot = None;
                st.note = Some((if reb { "CPU REBOUND".into() } else { "CPU BALL".into() }, 1.2));
                log::info!("hoop172: CPU picked up the ball (rebound {reb}, cleared {}, in the air {}, {:.2} m high)", v.cleared, v.reb176.is_some(), g.ball.p.y - FLOOR);
            }
        }
        // ---- bodies: solid
        let d = flat(you - v.feet);
        let len = d.length();
        if len < BODY_R * 2.0 && len > 1e-4 && v.check.is_none() {
            let n = d / len;
            let push = BODY_R * 2.0 - len;
            v.feet -= n * push * 0.6;
            self.player.shove124(n * push * 0.4);
        }
        v.feet.x = v.feet.x.clamp(FX[0] + 0.4, FX[1] - 0.4);
        v.feet.z = v.feet.z.clamp(FZ[0] + 0.4, FZ[1] - 0.4);
        v.feet.y = FLOOR;
        v.log_t += dt;
        if v.log_t > 2.0 {
            v.log_t = 0.0;
            log::info!("hoop172: t {:.1} YOU {} - {} CPU, cpu_ball {} you_ball {} plan {:?} cleared {} cpu at {:.1?} dist {:.2}", g.started, g.points, v.cpu, v.cpu_ball, g.has_ball, v.plan, v.cleared, v.feet.to_array(), flat(you - v.feet).length());
        }
        g.v1 = Some(v);
    }

    fn hoop172_offence(&mut self, st: &mut State, g: &mut Game, v: &mut V1, you: Vec3, dt: f32) {
        let r = rim(HOOP);
        let dr = flat(r - v.feet).length();
        let to_rim = flat(r - v.feet).normalize_or(-out_dir(HOOP));
        let yd = flat(you - v.feet).length();
        let between = flat(you - v.feet).dot(to_rim) > 0.0 && yd < 2.2;
        v.plan_t += dt;
        if v.freeze {
            { let p = v.feet; steer(v, p, 0.0, dt); }
            v.facing = face(v.feet, r);
            return;
        }
        let _ = g;
        match v.plan {
            Plan::Clear => {
                if v.cleared {
                    v.plan = Plan::Size;
                    v.plan_t = 0.0;
                    return;
                }
                let out = flat(v.feet - r).normalize_or(out_dir(HOOP));
                let spot = floor_at(r + out * (r3() + 1.0));
                steer(v, spot, 4.2, dt);
                if flat(v.vel).length() > 0.5 {
                    v.facing = face(v.feet, v.feet + v.vel);
                }
                if dr > r3() + 0.35 {
                    v.cleared = true;
                    v.plan = Plan::Size;
                    v.plan_t = 0.0;
                    st.note = Some(("CPU CLEARS IT".into(), 1.0));
                }
            }
            Plan::Size => {
                { let p = v.feet; steer(v, p, 0.0, dt); }
                v.facing = face(v.feet, r);
                let wait = 0.45 + (v.seed % 9) as f32 * 0.09;
                if v.plan_t > wait {
                    v.plan_t = 0.0;
                    v.blocked_t = 0.0;
                    let x = rnd(&mut v.seed);
                    if let Some(m) = v.force_meter.take() {
                        cpu_begin(v, Kind::Jump, m);
                        return;
                    }
                    let side = Vec3::new(-to_rim.z, 0.0, to_rim.x);
                    v.drive_side = if flat(you - v.feet).dot(side) > 0.0 { -1.0 } else { 1.0 };
                    v.crossed = false; // move176
                    if !v.force_drive && (!between || yd > 2.0) && dr <= 7.6 && x < 0.6 {
                        let m = cpu_meter(v, Kind::Jump);
                        cpu_begin(v, Kind::Jump, m);
                    } else {
                        v.force_drive = false;
                        v.plan = Plan::Drive;
                    }
                }
            }
            Plan::Drive => {
                let side = Vec3::new(-to_rim.z, 0.0, to_rim.x);
                let target = floor_at(r + flat(v.feet - r).normalize_or(out_dir(HOOP)) * 0.8 + side * v.drive_side * 0.5);
                steer(v, target, 5.6, dt);
                if flat(v.vel).length() > 0.5 {
                    v.facing = face(v.feet, v.feet + v.vel);
                }
                if between && yd < 1.0 {
                    v.blocked_t += dt;
                }
                if super::hoop174_loco::move176_on() && between && yd < 1.45 && dr > 2.9 && v.cross176.is_none() {
                    // move176: you cut him off -> cross to the other hand and go the other way; still cut off -> step-back jumper (GUESSED odds)
                    if !v.crossed && v.blocked_t > 0.12 {
                        v.crossed = true;
                        v.cross176 = Some(0.0);
                        v.drive_side = -v.drive_side;
                        log::info!("move176: CPU crossover");
                    } else if v.crossed && v.blocked_t > 0.5 && dr < 7.2 {
                        v.blocked_t = 0.0;
                        v.plan = Plan::Size;
                        v.plan_t = 0.0;
                        let f0 = face(v.feet, r);
                        v.mv176 = Some(Mv { kind: 1, t: 0.0, f0, dir: -fwd_of(f0), done_k: 0.0 });
                        log::info!("move176: CPU step-back");
                        return;
                    }
                }
                if dr < 2.9 {
                    let dunk = flat(v.vel).length() > 4.0 && (v.force_dunk || rnd(&mut v.seed) < 0.35);
                    v.force_dunk = false;
                    let m = cpu_meter(v, Kind::Layup);
                    cpu_begin(v, if dunk { Kind::Dunk } else { Kind::Layup }, m);
                    v.plan = Plan::Size;
                } else if v.blocked_t > 0.7 || v.plan_t > 3.5 {
                    v.plan_t = 0.0;
                    if dr <= 7.6 {
                        let m = cpu_meter(v, Kind::Jump);
                        cpu_begin(v, Kind::Jump, m);
                        st.note = Some(("CPU PULL-UP".into(), 0.8));
                    }
                    v.plan = Plan::Size;
                }
            }
        }
    }

    fn hoop172_defence(&mut self, st: &mut State, g: &mut Game, v: &mut V1, you: Vec3, dt: f32) {
        let r = rim(HOOP);
        let to_rim = flat(r - you).normalize_or(-out_dir(HOOP));
        let dr = flat(r - you).length();
        let gap = if dr > r3() + 1.6 { 1.8 } else if dr > 4.0 { 1.15 } else { 0.85 };
        let target = floor_at(you + to_rim * gap);
        if v.stumble <= 0.0 {
            v.lag += (target - v.lag) * (1.0 - (-7.0 * dt).exp());
        }
        if v.freeze {
            { let p = v.feet; steer(v, p, 0.0, dt); }
        } else {
            { let p = v.lag; let sp = if v.stumble > 0.0 { 0.6 } else { DEF_V }; steer(v, p, sp, dt); }
        }
        v.facing = face(v.feet, you);
        let yd = flat(you - v.feet).length();
        if !v.freeze && v.steal_cd <= 0.0 && yd < 1.25 && g.cross.is_none() && g.mv.is_none() && g.catch.is_none() && g.act.is_none() && v.stumble <= 0.0 {
            v.steal_cd = 2.2 + rnd(&mut v.seed) * 2.6;
            v.swipe = if super::hoop174_loco::legs175_on() { super::hoop174_loco::SWIPE_T } else { 0.35 }; // move176
            let near = flat(g.ball.p - you).dot(flat(v.feet - you)) > 0.0;
            let low = g.ball.p.y < you.y + 0.55;
            let p = if near { if low { 0.34 } else { 0.22 } } else { 0.07 };
            if v.force_steal || rnd(&mut v.seed) < p {
                v.force_steal = false;
                g.has_ball = false;
                v.cpu_ball = true;
                v.cleared = false;
                v.last_cpu = false;
                v.plan = Plan::Clear;
                v.plan_t = 0.0;
                v.phase = 0.5;
                st.note = Some(("STOLEN! CPU PICKS YOUR POCKET".into(), 1.8));
                play(Snd::Bounce, floor_at(g.ball.p), 0.6);
                log::info!("hoop172: CPU STEAL (near {near} low {low} p {p:.2})");
            } else {
                log::info!("hoop172: CPU steal try missed (near {near} low {low} p {p:.2})");
            }
        }
    }

    fn hoop172_cpu_release(&mut self, st: &mut State, g: &mut Game, v: &mut V1, a: &mut Act, m: f32) {
        let _ = st;
        a.released = true;
        a.rel_t = a.t;
        v.cpu_ball = false;
        let p0 = self.hoop171_ball_in_move(a, v.feet);
        let r = rim(a.hoop);
        let you = self.player.position();
        let jumping = g.act.is_some_and(|x| x.kind == Kind::Contest);
        let (c, front) = contest(you, a.from, jumping);
        let mut e = meter_err(m);
        let extra = c * 0.08;
        if extra > 0.01 {
            let sg = if rnd(&mut v.seed) < 0.5 { -1.0 } else { 1.0 };
            e = if e == 0.0 { sg * extra } else { e + e.signum() * extra };
        }
        let vel = aim(p0, r, a.kind, e, v.cpu_shots as f32 + 0.5);
        let dir = flat(r - p0).normalize_or(Vec3::X);
        g.ball.p = p0;
        g.ball.v = vel;
        g.ball.w = Vec3::new(-dir.z, 0.0, dir.x) * -12.0;
        v.cpu_shots += 1;
        v.last_cpu = true;
        let pts = if a.kind == Kind::Jump && flat(a.from - r).length() >= r3() { 3 } else { 2 };
        let yd = flat(you - a.from).length();
        let block = (jumping && front && yd < 1.45 && rnd(&mut v.seed) < if meter_err(m) == 0.0 { 0.3 } else { 0.65 }).then_some(0.10);
        g.shot = Some(ShotRec { from: a.from, pts, kind: a.kind, hits: Hits::default(), t: 0.0, grade: e, cpu: true, valid: v.cleared, block, blocked: false });
        log::info!("hoop172: CPU {:?} released meter {m:.2} e {e:.3} (contest {c:.2}) from {:.1} m -> {pts} pt try, block {block:?}", a.kind, flat(a.from - r).length());
    }

    /// 2K-style broadcast camera (HOOP172): closer, leads the run, keeps the hoop in frame. QA close-up override g.qa_cam.
    pub(super) fn hoop172_camera(&mut self, g: &mut Game, feet: Vec3, dt: f32) {
        if let Some([d, yaw, h, lh, rimc]) = g.qa_cam {
            let ang = yaw.to_radians();
            let at = if rimc > 0.5 { rim(HOOP) - Vec3::Y * lh } else { feet + Vec3::Y * lh };
            g.cam.pos = Vec3::new(at.x, if rimc > 0.5 { at.y } else { feet.y }, at.z) + Vec3::new(ang.sin(), 0.0, ang.cos()) * d + Vec3::Y * h;
            g.cam.pos.x = g.cam.pos.x.clamp(FX[0] + 0.25, FX[1] - 0.25); // move176: QA cam stays inside the fence
            g.cam.pos.z = g.cam.pos.z.clamp(FZ[0] + 0.25, FZ[1] - 0.25);
            g.cam.fov_y_deg = 40.0;
            g.cam.look_at(at);
            self.camera = g.cam;
            return;
        }
        let c = centre();
        let ax = flat(rim(0) - rim(1)).normalize_or(Vec3::X);
        let n = Vec3::new(ax.z, 0.0, -ax.x);
        let hoop = if g.v1.is_some() { HOOP } else { nearest_hoop(feet) };
        let vel = super::hoop174_loco::user_vel().unwrap_or_else(|| flat(self.player.velocity())); // move175
        let lead_w = (vel * 0.45).clamp_length_max(2.2);
        g.lead += (lead_w - g.lead) * (1.0 - (-2.0 * dt).exp());
        // focus on the ball handler (you or the CPU) / the loose ball, pulled towards the hoop so it stays in frame
        let cpu_has = g.v1.as_ref().is_some_and(|v| v.cpu_ball);
        let loose = !g.has_ball && !cpu_has;
        let handler = match g.v1.as_ref() {
            Some(v) if cpu_has => flat(v.feet),
            _ => flat(feet),
        };
        let mut focus = if loose { flat(g.ball.p) * 0.45 + flat(feet) * 0.25 + flat(rim(hoop)) * 0.3 } else { handler * 0.5 + flat(g.ball.p) * 0.15 + flat(rim(hoop)) * 0.35 } + g.lead;
        if let Some(v) = g.v1.as_ref() {
            let other = if cpu_has { flat(feet) } else { flat(v.feet) };
            focus = focus * 0.9 + other * 0.1;
        }
        let rel = focus - flat(c);
        let along = rel.dot(ax);
        let across = rel.dot(n);
        // stay at most 2.6 m outside the south fence (no fence posts filling the frame): closer = higher, looking down over it
        let fence_across = (Vec3::new(c.x, 0.0, FZ[0]) - flat(c)).dot(n);
        let back = (across + 8.6).min(fence_across + 2.6);
        let dh = (back - across).max(2.5);
        let hgt = 3.4 + (8.6 - dh).max(0.0) * 0.5;
        let want = c + ax * along + n * (across + dh) + Vec3::Y * hgt;
        let look = c + ax * along + n * across + Vec3::Y * 1.1;
        if g.started < 0.05 || g.snap172 {
            g.snap172 = false;
            g.cam.pos = want;
            g.cam_look = look;
        }
        let k = 1.0 - (-3.2 * dt).exp();
        let kl = 1.0 - (-5.0 * dt).exp();
        g.cam.pos += (want - g.cam.pos) * k;
        g.cam_look += (look - g.cam_look) * kl;
        g.cam.fov_y_deg = 38.0;
        g.cam.look_at(g.cam_look);
        self.camera = g.cam;
    }

    /// The CPU player's pose (after hoop171_pose): locomotion + retail jump clips + arm IK (dribble / shot / contest / guard / swipe).
    pub(super) fn hoop172_pose(&mut self) {
        let shown = ST.with(|s| {
            let mut st = s.borrow_mut();
            let st = &mut *st;
            let g = st.game.as_mut()?;
            let v = g.v1.as_mut()?;
            let c = self.hoop172.ch.as_ref()?;
            let rig = &c.ch.rig;
            let dt = std::mem::take(&mut v.dt);
            let speed = flat(v.vel).length();
            let guard175 = !v.cpu_ball && v.act.is_none() && g.has_ball; // move175
            let legs175 = super::hoop174_loco::legs175_on();
            let base = if legs175 { super::hoop174_loco::base175(11, c, &mut v.anim, v.feet, v.facing, guard175, dt) } else { super::hoop174_loco::advance174(c, &mut v.anim, speed, dt) }; // look174 LOCO174 // move175
            if base.len() != rig.bones.len() {
                return None;
            }
            let mut pose = base.clone();
            let mut lift = 0.0;
            let mocap = super::hoop173::on173(); // anim173: mocap body (dribble / guard stance / shots), IK on top
            if mocap {
                let guard = !v.cpu_ball && v.act.is_none() && g.has_ball;
                super::hoop174_move::note(11, v.feet, v.facing); // move174
                pose = super::hoop173::cpu_pose(rig, &base, v.act, (v.cpu_ball && v.act.is_none()).then_some((v.phase, v.side, v.cross176)), guard, speed, dt, v.sk, v.reb176.unwrap_or(0.0)); // shot175: sk
            }
            if let Some(a) = v.act.as_ref() {
                lift = body_lift(a);
                if let Some(cl) = CLIPS.get().filter(|_| !mocap)
                    && let Some(p) = move_pose(rig, cl, a)
                {
                    let w = smooth(a.t / 0.12) * (1.0 - smooth((a.t - (a.j0 + a.air + 0.2)) / 0.2));
                    pose = blend_global(&base, &p, w);
                }
            }
            let facing = v.act.map_or(v.facing, |a| hoop174_shot::act_face(&a)); // shot175
            let feet = v.feet;
            let lift = lift + v.mv176.as_ref().map_or(0.0, mv_lift) + v.reb176.map_or(0.0, hoop174_team::reb_lift); // move176
            let h175 = match v.act.as_ref() {
                Some(a) => hoop174_shot::shot_hands(a, feet),
                None if v.reb176.is_some() => None, // hoop176
                None => v.sk.hands(feet, facing, v.cpu_ball),
            };
            let model = Mat4::from_rotation_translation(Quat::from_rotation_y(facing + std::f32::consts::PI), feet + Vec3::Y * lift);
            if legs175 {
                super::hoop174_loco::legs175(rig, &mut pose, model, &super::hoop174_loco::LegIn { id: 11, feet, facing, lift, busy: v.act.is_some() || v.mv176.is_some() || v.reb176.is_some(), guard: guard175, dt }); // move175
            }
            super::hoop174_loco::log175(11, rig, &pose, model, feet, facing, dt, v.act.is_some() as u32); // move175 QA
            let f = fwd_of(facing);
            let r = right_of(facing);
            let up = Vec3::Y;
            let b = g.ball.p;
            let base_y = feet.y + lift;
            let mut targets: Vec<(bool, Vec3, Vec3, f32)> = Vec::new();
            let mut on_ball = false;
            match v.act {
                Some(a) if a.kind == Kind::Contest => {
                    let top = Vec3::new(feet.x, base_y + 2.3, feet.z) + f * 0.28;
                    targets.push((true, top + r * 0.2, r * 0.6 - f * 0.2, 1.0));
                    targets.push((false, top - r * 0.2, -r * 0.6 - f * 0.2, 1.0));
                }
                Some(a) if !a.released => {
                    on_ball = true;
                    targets.push((true, b - f * 0.09 - up * 0.07 + r * 0.02, f * 0.5 + r * 0.6 - up * 0.3, 1.0));
                    targets.push((false, b - r * 0.13 - up * 0.02, -r * 0.7 + f * 0.2 - up * 0.3, 1.0));
                }
                Some(a) if a.t - a.rel_t < 0.45 => {
                    let top = Vec3::new(feet.x, base_y + 2.15, feet.z) + f * 0.35;
                    targets.push((true, top, r * 0.6 + f * 0.2 - up * 0.3, 1.0));
                }
                Some(_) => {}
                None if v.reb176.is_some() => {
                    // move176: both hands up to the ball, down to the chest with it
                    let t = v.reb176.unwrap();
                    let c0 = if v.cpu_ball { b } else { hoop174_team::reb_hands(feet, facing, t.min(0.62)) };
                    let w = if v.cpu_ball { 1.0 } else { smooth((t - 0.1) / 0.14) * (1.0 - smooth((t - 0.62) / 0.25)) };
                    on_ball = v.cpu_ball;
                    targets.push((true, c0 + r * 0.13 - up * 0.02, r * 0.7 - f * 0.1 - up * 0.4, w));
                    targets.push((false, c0 - r * 0.13 - up * 0.02, -r * 0.7 - f * 0.1 - up * 0.4, w));
                }
                None if v.cpu_ball => {
                    let top_y = b.y + BALL_R + 0.045;
                    let hy = top_y.clamp(feet.y + 0.74, feet.y + 1.02);
                    on_ball = (top_y - hy).abs() < 0.06;
                    let side = if v.cross176.is_some_and(|c| c > 0.21) { -v.side } else { v.side }; // move176
                    targets.push((side > 0.0, Vec3::new(b.x, hy, b.z) - f * 0.035, r * side * 0.6 - f * 0.4 - up * 0.4, 1.0));
                }
                None if v.swipe > 0.0 && legs175 => {
                    let s = super::hoop174_loco::swipe176(super::hoop174_loco::SWIPE_T - v.swipe, feet, facing, b); // move176
                    super::hoop174_loco::swipe_body176(rig, &mut pose, s.0, s.3);
                    targets.push(s);
                }
                None if v.swipe > 0.0 => {
                    let k = (v.swipe / 0.35).clamp(0.0, 1.0);
                    let reach = Vec3::new(feet.x, feet.y + 0.95, feet.z) + f * (0.45 + 0.3 * (1.0 - k)) + r * 0.15;
                    targets.push((true, reach, r * 0.6 - up * 0.4, 1.0));
                }
                None => {
                    // guard stance: hands wide and active (GUESSED)
                    let wob = (v.anim_t172() * 6.0).sin() * 0.06;
                    let gw = if mocap { 0.0 } else { 1.0 }; // anim173: the defence clip has the guard arms
                    targets.push((true, Vec3::new(feet.x, feet.y + 1.0 + wob, feet.z) + f * 0.22 + r * 0.55, r * 0.7 - up * 0.4, 0.8 * gw));
                    targets.push((false, Vec3::new(feet.x, feet.y + 1.25 - wob, feet.z) + f * 0.3 - r * 0.5, -r * 0.7 - up * 0.4, 0.8 * gw));
                }
            }
            if legs175
                && !v.cpu_ball
                && let Some(h) = super::hoop174_loco::guard_hands176(11, guard175, feet, facing, b, dt)
            {
                targets.splice(0..0, h); // move176: active hands under everything else
            }
            if let Some(h) = h175.as_ref() {
                h.mix(v.act.is_some(), &mut targets, &mut on_ball); // shot175
            }
            let tgt: Vec<(bool, Vec3)> = targets.iter().map(|t| (t.0, t.1)).collect();
            for (right, t, pole, w) in targets {
                arm_ik(rig, &mut pose, model, right, t, pole, w);
            }
            if let (Some(hr), Some(hl)) = (hand_world(rig, &pose, model, true), hand_world(rig, &pose, model, false)) {
                v.hands = [hr, hl];
                if on_ball {
                    // the rendered ball sits where the hands really are
                    let mut dsum = Vec3::ZERO;
                    for (right, t) in &tgt {
                        dsum += if *right { hr } else { hl } - *t;
                    }
                    let delta = dsum / tgt.len().max(1) as f32;
                    st.ball_xf = Some(Mat4::from_rotation_translation(g.ball.rot, b + delta.clamp_length_max(0.35)));
                    if v.act.is_none() && !tgt.is_empty() {
                        hoop174_shot::dribble_palm(rig, &mut pose, model, tgt[0].0, b + delta.clamp_length_max(0.35), 1.0); // shot175
                    }
                }
                if let Some(h) = h175.as_ref()
                    && let Some(p) = hoop174_shot::finish(rig, &mut pose, model, b, h)
                {
                    st.ball_xf = Some(Mat4::from_rotation_translation(g.ball.rot, p)); // shot175
                }
            }
            hoop174_shot::eyes(rig, &mut pose, model, 11, if v.cpu_ball { rim(HOOP) } else { b }, 0.85, hoop174_loco::pose_dt()); // shot176
            self.hoop172.palette = palette_of(c, &pose);
            self.hoop172.transform = model;
            Some(())
        });
        self.hoop172.show = shown.is_some();
    }

    /// QA verbs (STILWATER_HOOP171_QA, hoop172 part). false = unknown verb.
    pub(super) fn hoop172_qa(&mut self, game: &mut Option<Game>, verb: &str, arg: &str, nums: &[f32], forced: &mut Option<(std::collections::HashSet<KeyCode>, bool)>) -> bool {
        let g = game.as_mut();
        match verb {
            "give" => {
                if let Some(v) = g.and_then(|g| g.v1.as_mut()) {
                    v.check = Some((0.0, arg.trim() == "cpu"));
                }
            }
            "defspot" => {
                if let Some(v) = g.and_then(|g| g.v1.as_mut()) {
                    let d = nums.first().copied().unwrap_or(1.5);
                    let ang = nums.get(1).copied().unwrap_or(0.0).to_radians();
                    let o = out_dir(HOOP);
                    let s = Vec3::new(-o.z, 0.0, o.x);
                    v.feet = floor_at(rim(HOOP) + (o * ang.cos() + s * ang.sin()) * d);
                    v.lag = v.feet;
                    v.vel = Vec3::ZERO;
                }
            }
            "infront" => {
                // CPU between the player and the rim, `d` m away
                let you = self.player.position();
                if let Some(v) = g.and_then(|g| g.v1.as_mut()) {
                    let d = nums.first().copied().unwrap_or(1.2);
                    v.feet = floor_at(you + flat(rim(HOOP) - you).normalize_or(Vec3::X) * d);
                    v.lag = v.feet;
                    v.vel = Vec3::ZERO;
                    v.facing = face(v.feet, you);
                }
            }
            "cpushot" => {
                if let Some(v) = g.and_then(|g| g.v1.as_mut()) {
                    v.force_meter = Some(nums.first().copied().unwrap_or(0.85));
                    v.plan = Plan::Size;
                    v.plan_t = 10.0;
                    v.freeze = false;
                }
            }
            "cpudrive" => {
                if let Some(v) = g.and_then(|g| g.v1.as_mut()) {
                    v.force_drive = true;
                    v.force_dunk = nums.first().is_some_and(|x| *x > 0.5);
                    v.plan = Plan::Size;
                    v.plan_t = 10.0;
                    v.freeze = false;
                }
            }
            "youat" => {
                // the player between the CPU and the rim, `d` m from the CPU, facing it (no ball)
                if let Some(g) = g
                    && let Some(v) = g.v1.as_ref()
                {
                    let d = nums.first().copied().unwrap_or(1.0);
                    let p = floor_at(v.feet + flat(rim(HOOP) - v.feet).normalize_or(Vec3::X) * d) + Vec3::Y * 0.05;
                    let f = face(p, v.feet);
                    self.player.place(p, f);
                }
            }
            "yousteal" => {
                if let Some(v) = g.and_then(|g| g.v1.as_mut()) {
                    v.force_you_steal = true;
                }
            }
            "cpusteal" => {
                if let Some(v) = g.and_then(|g| g.v1.as_mut()) {
                    v.force_steal = true;
                    v.steal_cd = 0.0;
                    v.freeze = false;
                }
            }
            "freeze" => {
                if let Some(v) = g.and_then(|g| g.v1.as_mut()) {
                    v.freeze = nums.first().is_none_or(|x| *x > 0.5);
                }
            }
            "cpupts" => {
                if let Some(v) = g.and_then(|g| g.v1.as_mut()) {
                    v.cpu = nums.first().map_or(0, |x| *x as u32);
                }
            }
            "cam" | "rimcam" => {
                // cam:<dist>,<yaw deg>,<height>[,<look height>] around the player; rimcam: the same around the 1v1 rim (look below it)
                if let Some(g) = g {
                    g.qa_cam = (nums.len() >= 3).then(|| [nums[0], nums[1], nums[2], nums.get(3).copied().unwrap_or(if verb == "cam" { 1.05 } else { 0.3 }), if verb == "rimcam" { 1.0 } else { 0.0 }]);
                    g.snap172 = true;
                }
            }
            "key" => {
                let mut k = std::collections::HashSet::new();
                let mut lmb = false;
                for w in arg.split(',') {
                    match w.trim() {
                        "space" => lmb = true,
                        "e" => { k.insert(KeyCode::KeyE); }
                        "q" => { k.insert(KeyCode::KeyQ); }
                        "f" => { k.insert(KeyCode::KeyF); }
                        "c" => { k.insert(KeyCode::KeyC); }
                        _ => {}
                    }
                }
                *forced = Some((k, lmb));
            }
            _ => return false,
        }
        true
    }
}

impl V1 {
    fn anim_t172(&self) -> f32 {
        self.plan_t + self.steal_cd
    }
}

/// hoop172 net swish (GUESSED: the retail chain net is static world geometry, it stays drawn): 12 chain strands round the ring kick
/// out and swing for 1 s after a make (drawn over the retail net only while they move). Returns strand transforms (strand model hangs
/// along -Y from its origin).
pub(super) fn swish_xf(hoop: usize, t: f32, seed: f32) -> Vec<Mat4> {
    let c = rim(hoop);
    let amp = 0.55 * (-t / 0.32).exp();
    (0..12)
        .map(|i| {
            let a = i as f32 / 12.0 * std::f32::consts::TAU;
            let radial = Vec3::new(a.cos(), 0.0, a.sin());
            let tangent = Vec3::new(-a.sin(), 0.0, a.cos());
            let sway = amp * (std::f32::consts::TAU * 2.4 * t + i as f32 * 0.55 + seed).sin() + amp * 0.6;
            Mat4::from_translation(c + radial * RING_R) * Mat4::from_quat(Quat::from_axis_angle(tangent, -0.16 + sway))
        })
        .collect()
}

#[cfg(test)]
mod tests_reb177 {
    use super::*;
    /// A short shot that never touches the rim (job 18354, 1v1): there is a moment 0.27-0.42 s ahead to go up for it.
    #[test]
    fn reb177_short_shot() {
        let mut b = Ball { p: Vec3::new(-257.0, -2.05, 5.71), v: Vec3::new(4.92, 6.30, 0.24), w: Vec3::ZERO, rot: Quat::IDENTITY };
        let mut hits = Hits::default();
        let far = ball_ahead177(&b, (0.0, 1.4), |_| 2.75).expect("hand height point");
        let mut up = None;
        for i in 0..320 {
            if up.is_none() && let Some(q) = ball_ahead177(&b, (0.27, 0.42), |t| 2.38 + hoop174_team::reb_lift(t)) {
                up = Some((i as f32 / 240.0, q));
            }
            b.step(1.0 / 240.0, &mut hits);
        }
        let (t, q) = up.expect("a jump moment");
        assert!((t + q.0 - far.0).abs() < 0.12 && (q.1 - far.1).length() < 0.7, "{t} {q:?} {far:?}");
    }
}
