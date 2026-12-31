// SPDX-License-Identifier: Apache-2.0
//! hoop171 (USER s171 #310 "get our basketball idea implemented"): P1 SHOOTAROUND streetball on the retail Projects court
//! (sr_chunk08: full court, two hoops PRbbBoardA03 / A04 with chain nets, fence 27.5 x 15.3 m; research docs/agent_notes/hoop171.md).
//! Child module of app.rs (reaches `Running`), like bowl161_app.
//!
//! Walk onto the court, press E: shootaround, first to 21 points or the 3:00 clock (GUESSED rules). WASD moves (screen-relative to
//! the broadcast camera), Shift sprints, hold Space / LMB (pad X / RT) = shot meter, release = shoot; sprinting at the rim = dunk,
//! running close to the rim = layup; Q = crossover; E = rebounder passes the ball back; Backspace = quit.
//! Ball: own sphere (no ball mesh in the SR1 packs), 240 Hz substeps, gravity, court bounce, rim torus + backboard + pole + fence.
//! Shot: launch solved to the rim centre (high 2K arc), meter error moves the aim long / short / sideways -> the physics decides.
//! 2 / 3 points by the release spot vs R3. 2K-style broadcast camera on the south sideline, dunk = zoom cut.
//! Anims: retail locomotion untouched, retail gml1_bs_jm_* (jump shot) / gml1_bs_jr_* (layup, dunk) body clips, arms = our 2-bone IK
//! onto the ball (dribble / set / release / follow-through / dunk): all timing / IK targets GUESSED.
//! STILWATER_HOOP171=0 = off (no prompt, nothing drawn). QA: STILWATER_HOOP171_QA="<t> <action>;..." (see qa()).
use glam::{Mat4, Quat, Vec3};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use winit::keyboard::KeyCode;
#[path = "hoop172.rs"]
mod hoop172; // hoop172 (USER s172 #310 'upgrade'): 1v1 CPU, moves, 2K cam, bare HUD, ball in hand
#[path = "hoop173.rs"]
mod hoop173; // anim173 (USER s173 #310): CMU mocap bodies for dribble / moves / shots / defence
#[path = "hoop174_loco.rs"]
mod hoop174_loco; // look174 LOCO174: locomotion state hysteresis + phase-kept walk/run changes for the basketball bodies
#[path = "hoop174_look.rs"]
mod hoop174_look; // look174 (USER s174 #310 "make it sexy"): court art, floodlights, grade, broadcast cam + intro, HUD view
pub(super) use hoop172::{Gfx172, bare172};
pub(super) use hoop174_look::{look174_instances, look174_timescale}; // look174
#[path = "hoop174_move.rs"]
mod hoop174_move; // move174 (USER s174 'ugly ass animations'): defence stance + slides, off-ball idles, reactions (mocap)
#[path = "hoop175_load.rs"]
mod hoop175_load; // world175: staged loading of the hoop assets
#[path = "hoop174_shot.rs"]
mod hoop174_shot; // shot175 (USER 'ugly ass animations'): mocap jump shot / layup / dunk / pass / catch / fake, palms on the ball
#[path = "hoop174_team.rs"]
mod hoop174_team; // team174 (USER s174 #310 'bitter teams, 3v3'): mode menu, SR1 gang rosters, 3v3 rules, passing, team AI, stats
pub(super) use hoop174_team::Gfx174; // team174
#[allow(unused_imports)]
pub(crate) use hoop174_team::{EventView174, HoopView174, MenuView174, PlayerView174, TeamView174, hoop174_view}; // team174: read-only view for look174

pub(super) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HOOP171").map_or(true, |v| v.trim() != "0")) && crate::mods175::feature("basketball") // mods175: MODS menu
}
/// mods175: basketball was turned off in the MODS menu: leave any game / menu behind (nothing here runs while it is off).
pub(super) fn reset175() {
    BUSY.store(false, Ordering::Relaxed);
    AIR.store(false, Ordering::Relaxed);
    ST.with(|s| {
        let mut s = s.borrow_mut();
        s.game = None;
        s.view = None;
        s.ball_xf = None;
        s.near = false;
    });
    hoop174_team::idle(false);
}
fn qa_spec() -> Option<String> {
    std::env::var("STILWATER_HOOP171_QA").ok().filter(|v| !v.trim().is_empty())
}
static BUSY: AtomicBool = AtomicBool::new(false);
static AIR: AtomicBool = AtomicBool::new(false);
/// A game is running (no shots / weapon wheel; the player keys are filtered).
pub(super) fn playing() -> bool {
    BUSY.load(Ordering::Relaxed)
}
/// The keys the player controller gets during a game (None = no game: all keys): no jump / crouch, no movement mid shot.
pub(super) fn filter_keys(keys: &std::collections::HashSet<KeyCode>) -> Option<std::collections::HashSet<KeyCode>> {
    if hoop174_team::blocks_keys() {
        return Some(std::collections::HashSet::new()); // team174: 3v3 moves the player's body itself / mode menu open
    }
    if !playing() {
        return None;
    }
    if AIR.load(Ordering::Relaxed) || hoop174_loco::driving() || hoop174_look::holding() { // move175: the 1v1 moves the user's body itself // look174: no keys while the intro runs
        return Some(std::collections::HashSet::new());
    }
    Some(keys.iter().copied().filter(|k| !matches!(k, KeyCode::Space | KeyCode::KeyC | KeyCode::KeyE | KeyCode::KeyQ | KeyCode::KeyF)).collect())
}

// ---------------------------------------------------------------- court (VERIFIED retail mesh boxes, sr_chunk08, jobs 17380/17381)
const FLOOR: f32 = -3.84; // court surface = the player's feet on the court (job 17383: -3.83 at 4 spots; terrain box -4.00..-3.85)
const RIM_Y: f32 = -0.86; // chain net top -0.85 (PRbbBoardNetChainA01/A02): 2.98 m above the court (real 3.05)
const RIMS: [[f32; 2]; 2] = [[-250.96, 5.72], [-273.09, 5.46]]; // east (A03) / west (A04) net box centres
/// Inside of the fence (PRfenceChainB* lines x -275.8 / -248.3, z -2.1 / 13.2) minus the mesh thickness.
const FX: [f32; 2] = [-275.62, -248.48];
const FZ: [f32; 2] = [-1.92, 13.02];
const BALL_R: f32 = 0.12; // real 0.24 m dia
const RING_R: f32 = 0.237; // ring centreline: real inner radius 0.225 + tube
const RING_T: f32 = 0.012;
const BOARD_D: f32 = 0.375; // ring centre -> board face (FIBA 0.15 + 0.225; retail box agrees)
const BOARD_W: f32 = 0.915; // half width (box 1.83 m)
const BOARD_LO: f32 = -0.14; // below the ring
const BOARD_HI: f32 = 0.92; // board top y 0.06 VERIFIED
const POLE_D: f32 = 1.2; // ring centre -> pole (box back edge ~1.3 m behind the ring: GUESSED pole spot)
const G: f32 = 9.81;
const E_FLOOR: f32 = 0.84; // FIBA: dropped from 1.80 m it bounces 1.20-1.40 m (e 0.82-0.88)
const E_RIM: f32 = 0.55; // GUESSED
const E_BOARD: f32 = 0.62; // GUESSED
const E_FENCE: f32 = 0.25; // chain link soaks it up (GUESSED)
/// 3-pt distance (m, from the rim centre on the floor). FIBA 6.75 scaled by this short court (rim-to-rim 22.13 vs 24.85) = 6.0 GUESSED,
/// STILWATER_HOOP171_R3 overrides.
fn r3() -> f32 {
    static R: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *R.get_or_init(|| std::env::var("STILWATER_HOOP171_R3").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(6.0))
}
const TARGET: u32 = 21;
/// broadcast camera: metres south of the court centre line, height above the court, vertical FOV (GUESSED 2K framing)
const CAM_SIDE: f32 = 10.0;
const CAM_UP: f32 = 4.6;
const CAM_FOV: f32 = 40.0;
const CLOCK: f32 = 180.0; // GUESSED 3:00
/// shot meter: fill = 0.85 at the jump apex; green window
const GREEN: (f32, f32) = (0.80, 0.90);

fn rim(i: usize) -> Vec3 {
    Vec3::new(RIMS[i][0], RIM_Y, RIMS[i][1])
}
/// Unit vector (horizontal) from hoop i towards the court centre.
fn out_dir(i: usize) -> Vec3 {
    let o = rim(1 - i) - rim(i);
    Vec3::new(o.x, 0.0, o.z).normalize_or(Vec3::X)
}
fn centre() -> Vec3 {
    let c = (rim(0) + rim(1)) * 0.5;
    Vec3::new(c.x, FLOOR, c.z)
}
fn on_court(p: Vec3) -> bool {
    p.x > FX[0] && p.x < FX[1] && p.z > FZ[0] && p.z < FZ[1] && (p.y - FLOOR).abs() < 1.2
}
fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}
fn nearest_hoop(p: Vec3) -> usize {
    if flat(p - rim(0)).length() <= flat(p - rim(1)).length() { 0 } else { 1 }
}
fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}
/// Facing (0 = -Z, camera yaw convention) that looks from `a` to `b`.
fn face(a: Vec3, b: Vec3) -> f32 {
    let d = b - a;
    (-d.x).atan2(-d.z)
}
fn fwd_of(f: f32) -> Vec3 {
    Vec3::new(-f.sin(), 0.0, -f.cos())
}
fn right_of(f: f32) -> Vec3 {
    Vec3::new(f.cos(), 0.0, -f.sin())
}

// ---------------------------------------------------------------- ball physics
#[derive(Clone, Copy, Debug, Default)]
struct Hits {
    rim: u32,
    board: u32,
    floor: u32,
    made: bool,
}

#[derive(Clone, Copy, Debug)]
struct Ball {
    p: Vec3,
    v: Vec3,
    /// spin (rad/s, world axis * rate)
    w: Vec3,
    rot: Quat,
}

impl Ball {
    fn new(p: Vec3) -> Self {
        Self { p, v: Vec3::ZERO, w: Vec3::ZERO, rot: Quat::IDENTITY }
    }
    /// One substep; returns true when the ball dropped through a ring (top -> bottom, inside) this step.
    fn step(&mut self, h: f32, hits: &mut Hits) -> bool {
        let prev = self.p;
        self.v.y -= G * h;
        // no air drag (a 0.02/s drag made the solved launches fall ~0.2 m short: test hoop171_launch_hits_the_rim_centre)
        self.p += self.v * h;
        let mut through = false;
        for i in 0..2 {
            let c = rim(i);
            let o = out_dir(i);
            // ring (torus around +Y)
            let q = self.p - c;
            let qh = flat(q);
            if q.length() < RING_R + BALL_R + 0.1 {
                let rp = c + if qh.length() > 1e-5 { qh.normalize() * RING_R } else { o * RING_R };
                let d = self.p - rp;
                let dist = d.length();
                if dist < BALL_R + RING_T && dist > 1e-6 {
                    let n = d / dist;
                    self.p = rp + n * (BALL_R + RING_T);
                    let vn = self.v.dot(n);
                    if vn < 0.0 {
                        let vt = self.v - n * vn;
                        self.v = vt * 0.82 - n * vn * E_RIM;
                        self.w = self.w * 0.5 + n.cross(vt) * 2.0;
                        hits.rim += 1;
                    }
                }
            }
            // drop through the ring
            if prev.y > c.y && self.p.y <= c.y && flat(self.p - c).length() < RING_R - BALL_R * 0.35 && self.v.y < 0.0 {
                through = true;
            }
            // backboard: a slab facing `o`, its face BOARD_D behind the ring
            let face_p = c - o * BOARD_D;
            let s = (self.p - face_p).dot(o); // + = in front
            let side = Vec3::new(-o.z, 0.0, o.x);
            let lat = (self.p - face_p).dot(side);
            let dy = self.p.y - c.y;
            if lat.abs() < BOARD_W + BALL_R * 0.5 && dy > BOARD_LO - BALL_R * 0.5 && dy < BOARD_HI + BALL_R * 0.5 {
                if s < BALL_R && s > -0.06 {
                    self.p += o * (BALL_R - s);
                    let vn = self.v.dot(o);
                    if vn < 0.0 {
                        self.v -= o * vn * (1.0 + E_BOARD);
                        self.v *= 0.92;
                        hits.board += 1;
                    }
                } else if s <= -0.06 && s > -0.06 - BALL_R {
                    // from behind
                    self.p -= o * (BALL_R + 0.06 + s);
                    let vn = self.v.dot(o);
                    if vn > 0.0 {
                        self.v -= o * vn * (1.0 + E_BOARD);
                    }
                }
            }
            // pole: vertical cylinder behind the board, floor .. board bottom
            let pc = c - o * POLE_D;
            let ph = flat(self.p - pc);
            if self.p.y < c.y + BOARD_LO && ph.length() < 0.08 + BALL_R && ph.length() > 1e-5 {
                let n = ph.normalize();
                self.p = Vec3::new(pc.x, self.p.y, pc.z) + n * (0.08 + BALL_R);
                let vn = self.v.dot(n);
                if vn < 0.0 {
                    self.v -= n * vn * (1.0 + 0.5);
                }
            }
        }
        // fence (walls up to any height: a cage, GUESSED - the retail fence is 2.4 m)
        for (k, lim) in [(0usize, FX), (2usize, FZ)] {
            let x = self.p[k];
            if x < lim[0] + BALL_R {
                self.p[k] = lim[0] + BALL_R;
                if self.v[k] < 0.0 { self.v[k] = -self.v[k] * E_FENCE; }
            } else if x > lim[1] - BALL_R {
                self.p[k] = lim[1] - BALL_R;
                if self.v[k] > 0.0 { self.v[k] = -self.v[k] * E_FENCE; }
            }
        }
        // floor
        if self.p.y < FLOOR + BALL_R {
            self.p.y = FLOOR + BALL_R;
            if self.v.y < 0.0 {
                if self.v.y < -0.6 {
                    hits.floor += 1;
                }
                self.v.y = if self.v.y < -0.35 { -self.v.y * E_FLOOR } else { 0.0 };
                // spin <-> slide: backspin bites the floor
                let slip = flat(self.v) + self.w.cross(Vec3::Y * -BALL_R);
                self.v -= flat(slip) * 0.25;
                self.w *= 0.7;
            }
            if self.v.y == 0.0 {
                self.v.x *= (-0.9 * h).exp(); // rolling friction GUESSED
                self.v.z *= (-0.9 * h).exp();
                // roll
                let vh = flat(self.v);
                if vh.length() > 1e-3 {
                    self.w = Vec3::Y.cross(vh) / BALL_R;
                }
            }
        }
        let wl = self.w.length();
        if wl > 1e-4 {
            self.rot = (Quat::from_axis_angle(self.w / wl, wl * h) * self.rot).normalize();
        }
        through
    }
}

/// Launch velocity from `p0` to `t` with launch angle `ang` (rad); None = no solution.
fn launch(p0: Vec3, t: Vec3, ang: f32) -> Option<Vec3> {
    let d = flat(t - p0);
    let dist = d.length();
    if dist < 0.05 {
        return None;
    }
    let hgt = t.y - p0.y;
    let den = 2.0 * ang.cos().powi(2) * (dist * ang.tan() - hgt);
    if den <= 0.0 {
        return None;
    }
    let v = (G * dist * dist / den).sqrt();
    let dir = d / dist;
    Some(dir * v * ang.cos() + Vec3::Y * v * ang.sin())
}

// ---------------------------------------------------------------- sounds (SR1 has no basketball audio: all GUESSED synthesis)
#[derive(Clone, Copy)]
enum Snd {
    Bounce,
    Rim,
    Board,
    Net,
}
const RATE: u32 = 22050;
struct Snds {
    bounce: Vec<i16>,
    rim: Vec<i16>,
    board: Vec<i16>,
    net: Vec<i16>,
}
fn snds() -> &'static Snds {
    static S: std::sync::OnceLock<Snds> = std::sync::OnceLock::new();
    S.get_or_init(|| {
        let sr = RATE as f32;
        let mut seed = 0x1234_5678u32;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed as f32 / u32::MAX as f32) * 2.0 - 1.0
        };
        let modes = |dur: f32, m: &[(f32, f32, f32)], noise: f32, ntau: f32, rnd: &mut dyn FnMut() -> f32| -> Vec<f32> {
            let n = (dur * sr) as usize;
            (0..n)
                .map(|i| {
                    let t = i as f32 / sr;
                    let mut v = 0.0;
                    for &(f, a, tau) in m {
                        v += a * (std::f32::consts::TAU * f * t).sin() * (-t / tau).exp();
                    }
                    v + noise * rnd() * (-t / ntau).exp()
                })
                .collect()
        };
        let pcm = |v: Vec<f32>, peak: f32| -> Vec<i16> {
            let m = v.iter().fold(1e-6f32, |a, b| a.max(b.abs()));
            v.iter().map(|x| (x / m * peak * 32767.0) as i16).collect()
        };
        // rubber ball on asphalt: low hollow thump + short slap
        let bounce = modes(0.16, &[(95.0, 1.0, 0.035), (190.0, 0.5, 0.025), (620.0, 0.25, 0.012)], 0.35, 0.006, &mut rnd);
        // steel ring: inharmonic partials, long decay
        let rim = modes(0.7, &[(560.0, 1.0, 0.25), (1385.0, 0.6, 0.18), (2490.0, 0.4, 0.12), (3870.0, 0.25, 0.08)], 0.3, 0.004, &mut rnd);
        // wooden / steel board: dull knock
        let board = modes(0.25, &[(140.0, 1.0, 0.05), (310.0, 0.6, 0.04), (900.0, 0.3, 0.02)], 0.4, 0.01, &mut rnd);
        // chain net: a run of small metal pings over 0.5 s
        let n = (0.55 * sr) as usize;
        let mut net = vec![0.0f32; n];
        for k in 0..22 {
            let at = ((k as f32 / 22.0).powf(1.4) * 0.42 * sr) as usize + (rnd().abs() * 400.0) as usize;
            let f = 2600.0 + rnd().abs() * 3400.0;
            let amp = 1.0 - k as f32 / 26.0;
            for i in 0..(0.09 * sr) as usize {
                if at + i >= n {
                    break;
                }
                let t = i as f32 / sr;
                net[at + i] += amp * (std::f32::consts::TAU * f * t).sin() * (-t / 0.02).exp();
            }
        }
        Snds { bounce: pcm(bounce, 0.8), rim: pcm(rim, 0.6), board: pcm(board, 0.7), net: pcm(net, 0.5) }
    })
}
fn play(k: Snd, pos: Vec3, vol: f32) {
    // hoop172: retail SR1 foley cues where one fits (VERIFIED names in foley.xtbl; the mapping is GUESSED): rim = IMP METAL LITE,
    // backboard = IMP METAL HOLLOW, chain net = SFX_CHAIN_DROP (pawn-shop chain). The bounce keeps the synth (no ball sound in SR1).
    // STILWATER_HOOP172_SFX=0 = synth only.
    if hoop172::on172() && std::env::var("STILWATER_HOOP172_SFX").map_or(true, |v| v.trim() != "0") {
        let cue = match k {
            Snd::Rim => Some("IMP METAL LITE"),
            Snd::Board => Some("IMP METAL HOLLOW"),
            Snd::Net => Some("SFX_CHAIN_DROP"),
            Snd::Bounce => None,
        };
        if let Some(c) = cue {
            log::info!("hoop172: sfx {c} vol {vol:.2}");
            crate::sfx::play(c, Some(pos), vol.clamp(0.0, 1.0));
            return;
        }
    }
    let s = snds();
    let pcm = match k {
        Snd::Bounce => s.bounce.clone(),
        Snd::Rim => s.rim.clone(),
        Snd::Board => s.board.clone(),
        Snd::Net => s.net.clone(),
    };
    let _ = crate::sfx::bike124_once(pcm, RATE, pos, vol.clamp(0.0, 1.0));
}

// ---------------------------------------------------------------- game state
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Jump,
    Layup,
    Dunk,
    /// hoop172: defensive jump, hands up (no ball)
    Contest,
}

#[derive(Clone, Copy, Debug)]
struct Act {
    kind: Kind,
    t: f32,
    hoop: usize,
    /// feet where the move started
    from: Vec3,
    /// forced release meter value (QA)
    qa_meter: Option<f32>,
    released: bool,
    /// shot clock time when the ball left the hands
    rel_t: f32,
    /// facing during the move
    facing: f32,
    /// takeoff time / airtime / apex height of the body (s, s, m)
    j0: f32,
    air: f32,
    lift: f32,
    /// hoop172: hop-step gather time before the layup takeoff (0 = none)
    hop: f32,
    /// shot175: ball - feet when the move started / turn from the old facing to `facing`
    b0: Option<Vec3>,
    turn: f32,
}

#[derive(Clone, Debug)]
struct ShotRec {
    from: Vec3,
    pts: u32,
    kind: Kind,
    hits: Hits,
    t: f32,
    grade: f32,
    /// hoop172: shot by the CPU / counts (cleared) / planned block time after release / was blocked
    cpu: bool,
    valid: bool,
    block: Option<f32>,
    blocked: bool,
}

struct Game {
    saved_cam: sr_render::FlyCamera,
    cam: sr_render::FlyCamera,
    cam_look: Vec3,
    cut: Option<(f32, usize)>,
    points: u32,
    makes: u32,
    shots: u32,
    threes: u32,
    clock: f32,
    over: Option<f32>,
    ball: Ball,
    has_ball: bool,
    /// +1 = right hand, -1 = left hand
    side: f32,
    phase: f32,
    cross: Option<f32>,
    catch: Option<(Vec3, f32)>,
    act: Option<Act>,
    meter: Option<f32>,
    flash: Option<([f32; 4], f32, f32)>,
    shot: Option<ShotRec>,
    loose_t: f32,
    out_t: f32,
    /// last world hand targets (pose): right, left
    started: f32,
    /// hoop172: 1v1 vs the CPU (STILWATER_HOOP172_1V1), spin / step-back in progress, move started this frame (for ankle
    /// breakers: 0 cross, 1 step-back, 2 spin), QA close-up camera [dist, yaw deg, height], camera snap, camera lead
    v1: Option<hoop172::V1>,
    mv: Option<hoop172::Mv>,
    move_start172: Option<u8>,
    qa_cam: Option<[f32; 5]>,
    snap172: bool,
    lead: Vec3,
    sk: hoop174_shot::Skill, // shot175
}

#[derive(Default)]
struct Clips {
    jm_jump: Option<sr_anim::Anim>,
    jm_air: Option<sr_anim::Anim>,
    jm_land: Option<sr_anim::Anim>,
    jr_jump: Option<sr_anim::Anim>,
    jr_air: Option<sr_anim::Anim>,
    jr_land: Option<sr_anim::Anim>,
}
static CLIPS: std::sync::OnceLock<Clips> = std::sync::OnceLock::new();

fn load_clips(dir: Option<std::path::PathBuf>) {
    std::thread::spawn(move || {
        let dir = dir.or_else(|| std::env::var_os("SR1_PACKFILES").map(Into::into));
        let Some(dir) = dir else { log::warn!("hoop171: no packfiles folder, no body clips"); return };
        let Ok(packs) = sr_formats::vpp::PackSet::open_dir(&dir) else { log::warn!("hoop171: packs {dir:?} not readable"); return };
        let assets = sr_character::Assets::from_packset(std::sync::Arc::new(packs));
        let get = |n: &str| match assets.anim(n) {
            Ok(a) => {
                log::info!("hoop171: clip {n} {:.2} s root {:.2?}", a.duration(), a.root_motion_translation.to_array());
                Some(a)
            }
            Err(e) => {
                log::warn!("hoop171: clip {n}: {e}");
                None
            }
        };
        let c = Clips {
            jm_jump: get("gml1_bs_jm_jump"),
            jm_air: get("gml1_bs_jm_air"),
            jm_land: get("gml1_bs_jm_land"),
            jr_jump: get("gml1_bs_jr_jump"),
            jr_air: get("gml1_bs_jr_air"),
            jr_land: get("gml1_bs_jr_land"),
        };
        let _ = CLIPS.set(c);
    });
}

struct Gpu {
    model: sr_render::GpuModel,
    /// hoop172: one chain strand of the net (swish)
    strand: Option<sr_render::GpuModel>,
    /// our painted 3-pt arcs (the retail court has only the key + circles: no 3-pt line)
    arcs: Option<sr_render::GpuModel>,
    _tex: std::sync::Arc<sr_render::GpuTexture>,
    _tex2: std::sync::Arc<sr_render::GpuTexture>,
    _tex3: std::sync::Arc<sr_render::GpuTexture>,
}

#[derive(Default)]
struct State {
    game: Option<Game>,
    near: bool,
    prev: std::collections::HashSet<KeyCode>,
    prev_lmb: bool,
    note: Option<(String, f32)>,
    best: u32,
    loading: bool,
    gpu: Option<&'static Gpu>,
    ball_xf: Option<Mat4>,
    qa: Option<Qa>,
    view: Option<crate::mission::hud::Hoop171View>,
    /// arms: debug log once per kind
    logged: u32,
    /// hoop172: the player's wrists (world) after the pose
    hands172: [Vec3; 2],
    /// hoop172: net swish (hoop, time since the make)
    swish172: Option<(usize, f32)>,
}

struct Qa {
    steps: Vec<(f32, String)>,
    next: usize,
    t: f32,
    tag: String,
}

thread_local! { static ST: RefCell<State> = RefCell::new(State::default()); }

fn hit(st: &State, keys: &std::collections::HashSet<KeyCode>, k: KeyCode) -> bool {
    keys.contains(&k) && !st.prev.contains(&k)
}

/// Ball mesh: UV sphere r = BALL_R + an orange texture with the 8 black channels (GUESSED art; no ball mesh in SR1).
fn ball_gpu(renderer: &mut sr_render::Renderer) -> Option<&'static Gpu> {
    use sr_render::texture::{AlphaMode, TexFormat, TextureData};
    let (tw, th) = (256u32, 128u32);
    let mut px = vec![0u8; (tw * th * 4) as usize];
    for y in 0..th {
        for x in 0..tw {
            let u = x as f32 / tw as f32 * std::f32::consts::TAU;
            let v = (y as f32 + 0.5) / th as f32 * std::f32::consts::PI;
            let n = Vec3::new(v.sin() * u.cos(), v.cos(), v.sin() * u.sin());
            // seams: equator, one meridian circle, two curved side channels
            let a = n.y.abs();
            let b = n.x.abs();
            let c = ((n.z.abs() - 0.62).abs()).min(1.0) * if n.z.abs() > 0.2 { 1.0 } else { 9.0 };
            let seam = a.min(b).min(c) < 0.022;
            let pebble = ((x * 7 + y * 13) % 5) as f32 * 0.012;
            let (r, g, bb) = if seam { (0.06, 0.04, 0.03) } else { (0.80 - pebble, 0.33 - pebble * 0.5, 0.10) };
            let i = ((y * tw + x) * 4) as usize;
            px[i] = (r * 255.0) as u8;
            px[i + 1] = (g * 255.0) as u8;
            px[i + 2] = (bb * 255.0) as u8;
            px[i + 3] = 255;
        }
    }
    let name = "hoop171_ball.tga".to_string();
    let data = TextureData { name: name.clone(), width: tw, height: th, format: TexFormat::Rgba8, levels: vec![px], alpha: AlphaMode::Opaque, border_clear: false };
    let tex = renderer.upload_texture(&data);
    let (nu, nv) = (24u32, 14u32);
    let mut verts = Vec::new();
    let mut idx = Vec::new();
    for j in 0..=nv {
        for i in 0..=nu {
            let (u, v) = (i as f32 / nu as f32, j as f32 / nv as f32);
            let (a, b) = (u * std::f32::consts::TAU, v * std::f32::consts::PI);
            let n = Vec3::new(b.sin() * a.cos(), b.cos(), b.sin() * a.sin());
            verts.push(sr_render::ModelVertex { pos: (n * BALL_R).to_array(), normal: n.to_array(), uv: [u, v], uv1: [u, v], uv2: [0.0, 0.0] });
        }
    }
    for j in 0..nv {
        for i in 0..nu {
            let a = j * (nu + 1) + i;
            let b = a + nu + 1;
            idx.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    let draws = [sr_render::EntityDraw { first: 0, count: idx.len() as u32, texture: Some(name), ..Default::default() }];
    let model = renderer.upload_model("hoop171 ball", &verts, &idx, &draws)?;
    // 3-pt arcs: 6 cm white strips at R3 round each rim, from baseline to baseline (model space = relative to centre())
    let lname = "hoop171_line.tga".to_string();
    let ltex = renderer.upload_texture(&TextureData { name: lname.clone(), width: 4, height: 4, format: TexFormat::Rgba8, levels: vec![[218u8, 216, 208, 255].repeat(16)], alpha: AlphaMode::Opaque, border_clear: false });
    let mut av = Vec::new();
    let mut ai = Vec::new();
    let c0 = centre();
    for h in 0..2 {
        let c = rim(h);
        let o = out_dir(h);
        let sd = Vec3::new(-o.z, 0.0, o.x);
        // baseline (fence) behind the rim along -o
        let back = if o.x > 0.0 { c.x - FX[0] } else { FX[1] - c.x };
        let max = (-(back - 0.05) / r3()).clamp(-1.0, 1.0).acos();
        let n = 64;
        for k in 0..=n {
            let a = -max + 2.0 * max * k as f32 / n as f32;
            let d = o * a.cos() + sd * a.sin();
            for (j, rr) in [r3() - 0.03, r3() + 0.03].into_iter().enumerate() {
                let p = Vec3::new(c.x, FLOOR + 0.02, c.z) + d * rr - c0;
                av.push(sr_render::ModelVertex { pos: p.to_array(), normal: [0.0, 1.0, 0.0], uv: [j as f32, 0.5], uv1: [0.0, 0.0], uv2: [0.0, 0.0] });
            }
            if k < n {
                let b = (av.len() - 2) as u32;
                ai.extend_from_slice(&[b, b + 1, b + 2, b + 1, b + 3, b + 2, b, b + 2, b + 1, b + 1, b + 2, b + 3]); // both windings
            }
        }
    }
    let adraw = [sr_render::EntityDraw { first: 0, count: ai.len() as u32, texture: Some(lname), ..Default::default() }];
    let arcs = renderer.upload_model("hoop171 arcs", &av, &ai, &adraw);
    // hoop172: chain strand 0.55 m (box 1.4 cm, dark steel; GUESSED art)
    let sname = "hoop172_chain.tga".to_string();
    let stex = renderer.upload_texture(&TextureData { name: sname.clone(), width: 4, height: 4, format: TexFormat::Rgba8, levels: vec![[150u8, 150, 158, 255].repeat(16)], alpha: AlphaMode::Opaque, border_clear: false });
    let mut sv = Vec::new();
    let mut si = Vec::new();
    let w = 0.011;
    for (k, (dx, dz)) in [(1.0f32, 0.0f32), (0.0, 1.0)].into_iter().enumerate() {
        let _ = k;
        let b = sv.len() as u32;
        for (x, y) in [(-w, 0.0), (w, 0.0), (-w, -0.55), (w, -0.55)] {
            let n = [dz, 0.0, -dx];
            sv.push(sr_render::ModelVertex { pos: [x * dx, y, x * dz], normal: n, uv: [0.5, 0.5], uv1: [0.0, 0.0], uv2: [0.0, 0.0] });
        }
        si.extend_from_slice(&[b, b + 1, b + 2, b + 1, b + 3, b + 2, b, b + 2, b + 1, b + 1, b + 2, b + 3]);
    }
    let sdraw = [sr_render::EntityDraw { first: 0, count: si.len() as u32, texture: Some(sname), ..Default::default() }];
    let strand = renderer.upload_model("hoop172 strand", &sv, &si, &sdraw);
    Some(Box::leak(Box::new(Gpu { model, strand, arcs, _tex: tex, _tex2: ltex, _tex3: stex })))
}

/// CPU cost log (frame + pose, ms per frame) every ~5 s of game time while a game runs.
fn cost(t0: std::time::Instant, dt: f32) {
    thread_local! { static C: std::cell::Cell<(f64, u32, f32)> = const { std::cell::Cell::new((0.0, 0, 0.0)) }; }
    if !playing() {
        return;
    }
    C.with(|c| {
        let (mut ms, mut n, mut t) = c.get();
        ms += t0.elapsed().as_secs_f64() * 1000.0;
        if dt > 0.0 {
            n += 1;
            t += dt;
        }
        if t > 5.0 && n > 0 {
            log::info!("hoop171: cpu {:.3} ms/frame over {n} frames", ms / n as f64);
            ms = 0.0;
            n = 0;
            t = 0.0;
        }
        c.set((ms, n, t));
    });
}

fn grade_colour(m: f32) -> [f32; 4] {
    if m >= GREEN.0 && m <= GREEN.1 {
        [0.2, 1.0, 0.35, 1.0]
    } else if m >= GREEN.0 - 0.08 && m <= GREEN.1 + 0.06 {
        [1.0, 0.85, 0.2, 1.0]
    } else {
        [1.0, 0.3, 0.25, 1.0]
    }
}
/// Signed release error: 0 in the green window, < 0 early, > 0 late.
fn meter_err(m: f32) -> f32 {
    if m < GREEN.0 { m - GREEN.0 } else if m > GREEN.1 { m - GREEN.1 } else { 0.0 }
}

impl super::Running {
    /// Once per unpaused frame (after the player / camera update, next to bowl161_frame). Some(label) = QA screenshot.
    pub(super) fn hoop171_frame(&mut self, dt: f32, cinematic: bool) -> Option<String> {
        if !on() {
            return None;
        }
        let t0 = std::time::Instant::now();
        let shot = ST.with(|s| {
            let mut st = std::mem::take(&mut *s.borrow_mut());
            let shot = self.hoop171_inner(&mut st, dt.clamp(0.0, 0.1), cinematic);
            *s.borrow_mut() = st;
            shot
        });
        cost(t0, dt);
        shot
    }

    fn hoop171_inner(&mut self, st: &mut State, dt: f32, cinematic: bool) -> Option<String> {
        let mut shot = None;
        if !st.loading {
            st.loading = true;
            load_clips(self.cs_packs.clone());
        }
        if let Some((_, t)) = st.note.as_mut() {
            *t -= dt;
            if *t <= 0.0 {
                st.note = None;
            }
        }
        let mut keys = self.keys.clone();
        let mut lmb = self.lmb;
        if qa_spec().is_some() {
            let (s, forced) = self.hoop171_qa(st, dt);
            shot = s;
            if let Some(f) = forced {
                keys = f.0;
                lmb = f.1;
            }
        }
        st.near = false;
        if let Some(mut g) = st.game.take() {
            let keep = !cinematic && self.player.active && !self.player.in_vehicle() && !self.combat.ctl.health.health.is_dead() && self.hoop171_play(st, &mut g, &keys, lmb, dt);
            if keep {
                st.game = Some(g);
            } else {
                self.camera = sr_render::FlyCamera { pos: self.camera.pos, yaw_deg: g.cam.yaw_deg, pitch_deg: -8.0, ..g.saved_cam };
                BUSY.store(false, Ordering::Relaxed);
                AIR.store(false, Ordering::Relaxed);
                log::info!("hoop171: game left: {} points, FG {}/{}, 3PT {}", g.points, g.makes, g.shots, g.threes);
            }
        } else if !cinematic && self.player.active && !self.player.in_vehicle() && !self.bikes.riding() && !self.mission.active() && on_court(self.player.position()) {
            st.near = true;
            if hoop174_team::on174() {
                if let Some(g) = self.hoop174_menu(st, &keys) { st.game = Some(g); } // team174: mode menu (3v3 vs a gang / 1v1)
            } else if hit(st, &keys, KeyCode::KeyE) {
                let g = self.hoop171_start();
                st.game = Some(g);
            }
        }
        if st.game.is_none() { hoop174_team::idle(st.near); } // team174
        if shot.is_none() { shot = hoop174_team::take_shot(); } // team174: QA event shots
        st.prev = keys;
        st.prev_lmb = lmb;
        // ball upload + transform for the instance list
        if (st.game.is_some() || hoop174_look::ready175()) && st.gpu.is_none() { // world175: + ahead of the game, once the court is up
            st.gpu = ball_gpu(&mut self.renderer);
            log::info!("hoop171: ball model uploaded: {}", st.gpu.is_some());
        }
        st.ball_xf = st.game.as_ref().map(|g| Mat4::from_rotation_translation(g.ball.rot, g.ball.p));
        if let Some((_, t)) = st.swish172.as_mut() {
            *t += dt;
            if *t > 1.1 || st.game.is_none() {
                st.swish172 = None;
            }
        }
        self.hoop174_view_1v1(st); // team174: 1v1 into the shared view
        self.look174_frame(st, dt); // look174: court art / rings / broadcast cam / grade / HUD view
        // HUD view
        st.view = st.game.as_ref().map(|g| {
            let cam = self.camera;
            let tanh = (cam.fov_y_deg.to_radians() * 0.5).tan().max(1e-3);
            let f = cam.forward();
            let r = cam.right();
            let u = r.cross(f);
            let p = self.player.position() + Vec3::Y * 1.1;
            let d = p - cam.pos;
            let zf = d.dot(f);
            let anchor = (zf > 0.3).then(|| [d.dot(r) / zf / tanh, d.dot(u) / zf / tanh]);
            let meter = match (g.act, g.meter) {
                (Some(a), Some(m)) if !a.released => Some((m, GREEN.0, GREEN.1, None)),
                _ => g.flash.map(|(c, m, _)| (m, GREEN.0, GREEN.1, Some(c))),
            };
            let call = st.note.as_ref().map(|(t, left)| {
                let c = if t.contains("BRICK") || t.contains("AIRBALL") || t.contains("MISS") { [1.0, 0.45, 0.35, 1.0] } else { [1.0, 0.85, 0.25, 1.0] };
                (t.clone(), c, (*left / 0.4).min(1.0))
            });
            let pp = self.player.position();
            let zone = (g.has_ball && g.act.is_none()).then(|| if flat(pp - rim(nearest_hoop(pp))).length() >= r3() { 3 } else { 2 });
            let cpu = g.v1.as_ref().map(|v| v.cpu); // hoop172
            let poss = if g.has_ball { 1 } else if g.v1.as_ref().is_some_and(|v| v.cpu_ball) { 2 } else { 0 };
            let title = if g.v1.is_some() { "PROJECTS 1v1".into() } else { "STILWATER PROJECTS".into() };
            crate::mission::hud::Hoop171View { title, points: g.points, target: TARGET, clock: g.clock, makes: g.makes, shots: g.shots, threes: g.threes, call, meter, anchor, zone, cpu, poss }
        });
        shot
    }

    fn hoop171_start(&mut self) -> Game {
        let p = self.player.position();
        let hoop = nearest_hoop(p);
        let g = Game {
            saved_cam: self.camera,
            cam: self.camera,
            cam_look: p,
            cut: None,
            points: 0,
            makes: 0,
            shots: 0,
            threes: 0,
            clock: if hoop172::v1on() { hoop172::CLOCK172 } else { CLOCK },
            over: None,
            ball: Ball::new(p + Vec3::Y * 0.9),
            has_ball: true,
            side: 1.0,
            phase: 0.5,
            cross: None,
            catch: None,
            act: None,
            meter: None,
            flash: None,
            shot: None,
            loose_t: 0.0,
            out_t: 0.0,
            started: 0.0,
            v1: hoop172::v1on().then(hoop172::new_v1),
            mv: None,
            move_start172: None,
            qa_cam: None,
            snap172: true,
            lead: Vec3::ZERO,
            sk: hoop174_shot::Skill::check(), // shot175
        };
        BUSY.store(true, Ordering::Relaxed);
        if hoop172::on172() {
            // hoop172: ask the sfx loader for the retail cues now (the first play of a cue only starts its bank load)
            for c in ["IMP METAL LITE", "IMP METAL HOLLOW", "SFX_CHAIN_DROP"] {
                crate::sfx::play(c, Some(p + Vec3::Y * 40.0), 0.0);
            }
        }
        log::info!("hoop171: game started at {:.2?} (floor {FLOOR}, feet y {:.2}), nearest hoop {hoop}, R3 {:.2}", p.to_array(), p.y, r3());
        g
    }

    /// The running game; false = it ended.
    fn hoop171_play(&mut self, st: &mut State, g: &mut Game, keys: &std::collections::HashSet<KeyCode>, lmb: bool, dt: f32) -> bool {
        if hit(st, keys, KeyCode::Backspace) {
            st.note = Some(("GAME ABANDONED".into(), 2.0));
            return false;
        }
        g.started += dt;
        if hoop174_look::hold(g.started) {
            return true; // look174: pre-tip broadcast intro (camera + matchup card in hoop174_look), the game waits
        }
        if hoop174_team::team_active() {
            return self.hoop174_play(st, g, keys, lmb, dt); // team174: the 3v3
        }
        let own = self.hoop175_drive(g, keys, dt); // move175: 1v1 = the user slides on defence, squares up, same feel as the 3v3
        let feet = self.player.position();
        let facing = self.player.body_pose().1;
        let vel = own.unwrap_or_else(|| flat(self.player.velocity()));
        let speed = vel.length();
        hoop173::note_player(speed, dt); // anim173
        // left the court (walked out) for a second = game over
        if on_court(feet) { g.out_t = 0.0 } else { g.out_t += dt };
        if g.out_t > 1.0 {
            st.note = Some(("LEFT THE COURT".into(), 2.0));
            return false;
        }
        if let Some(t) = g.over.as_mut() {
            *t += dt;
            if *t > if hoop174_look::on174() { 9.0 } else { 6.0 } || (*t > 1.0 && hit(st, keys, KeyCode::KeyE)) { // look174: 9 s for the hero shot + box score
                st.best = st.best.max(g.points);
                st.note = Some((format!("FINAL {} POINTS  (BEST {})", g.points, st.best), 3.0));
                return false;
            }
        } else {
            g.clock -= dt;
            let cpu_pts = g.v1.as_ref().map_or(0, |v| v.cpu); // hoop172
            if g.clock <= 0.0 || g.points >= TARGET || cpu_pts >= TARGET {
                g.clock = g.clock.max(0.0);
                g.over = Some(0.0);
                st.note = Some((if g.v1.is_some() { if g.points > cpu_pts { format!("YOU WIN {}-{}", g.points, cpu_pts) } else if g.points < cpu_pts { format!("CPU WINS {}-{}", cpu_pts, g.points) } else { "TIE GAME".to_string() } } else if g.points >= TARGET { "GAME! 21".to_string() } else { "TIME!".to_string() }, 4.0));
                log::info!("hoop171: game over: {} points FG {}/{} 3PT {}", g.points, g.makes, g.shots, g.threes);
            }
        }
        if let Some((c, m, t)) = g.flash.as_mut() {
            *t -= dt;
            if *t <= 0.0 {
                g.flash = None;
            } else {
                let _ = (c, m);
            }
        }
        let shoot_held = keys.contains(&KeyCode::Space) || lmb;
        let shoot_down = shoot_held && !(st.prev.contains(&KeyCode::Space) || st.prev_lmb);
        let e_hit = hit(st, keys, KeyCode::KeyE); // hoop172: steal on defence
        // ---------------- actions
        if hoop172::on172() && g.has_ball && g.act.is_none() && g.mv.is_none() && g.cross.is_none() && g.over.is_none() && !shoot_down {
            // hoop172: C = step-back, F = spin move (GUESSED moves)
            let hoop = if g.v1.is_some() { hoop172::HOOP } else { nearest_hoop(feet) };
            if hit(st, keys, KeyCode::KeyC) {
                let f0 = face(feet, rim(hoop));
                g.mv = Some(hoop172::Mv { kind: 1, t: 0.0, f0, dir: -fwd_of(f0), done_k: 0.0 });
                g.move_start172 = Some(1);
                log::info!("hoop172: step-back");
            } else if hit(st, keys, KeyCode::KeyF) {
                let dir = if speed > 0.6 { vel / speed } else { fwd_of(facing) };
                g.mv = Some(hoop172::Mv { kind: 2, t: 0.0, f0: facing, dir, done_k: 0.0 });
                g.move_start172 = Some(2);
                log::info!("hoop172: spin move");
            }
        }
        if g.v1.is_some() && !g.has_ball && g.act.is_none() && g.over.is_none() && shoot_down {
            // hoop172: defence = contest / block jump
            self.hoop171_begin(g, Kind::Contest, hoop172::HOOP, feet, None);
        }
        if g.has_ball && g.act.is_none() && g.mv.is_none() && g.over.is_none() {
            if shoot_down {
                let hoop = if g.v1.is_some() { hoop172::HOOP } else { nearest_hoop(feet) }; // hoop172
                let d = flat(rim(hoop) - feet).length();
                let run = keys.contains(&KeyCode::ShiftLeft) || keys.contains(&KeyCode::ShiftRight);
                let kind = if d < 3.6 && speed > 4.2 && run { Kind::Dunk } else if d < 3.4 && speed > 1.2 { Kind::Layup } else { Kind::Jump };
                self.hoop171_begin(g, kind, hoop, feet, None);
            } else if hit(st, keys, KeyCode::KeyQ) && g.cross.is_none() {
                g.cross = Some(0.0);
                g.sk.start_legs(g.side, speed); // shot176
                g.phase = 0.0;
                g.move_start172 = Some(0); // hoop172
            }
        }
        if !g.has_ball && g.act.is_none() && g.v1.is_none() && hit(st, keys, KeyCode::KeyE) { // hoop172: no ball-back in 1v1
            // the rebounder passes it back (GUESSED shootaround convenience)
            g.catch = Some((g.ball.p, 0.0));
            g.has_ball = true;
            g.phase = 0.6;
        }
        // ---------------- the move in progress
        if let Some(mut a) = g.act.take() {
            a.t += dt;
            AIR.store(true, Ordering::Relaxed);
            hoop174_shot::note_start(&mut a, g.ball.p, feet); // shot175
            self.player.set_facing(hoop174_shot::act_face(&a)); // shot175
            let r = rim(a.hoop);
            // layup / dunk: carry the body to the rim
            if matches!(a.kind, Kind::Layup | Kind::Dunk) { // hoop172: not the contest jump
                let o = flat(a.from - r).normalize_or(out_dir(a.hoop));
                let end = r + o * if a.kind == Kind::Dunk { 0.7 } else { 1.0 };
                let end = Vec3::new(end.x, feet.y, end.z);
                let k = hoop174_shot::carry(&a); // shot175
                let want = a.from.lerp(end, k);
                let step = flat(want - feet);
                let step = step.clamp_length_max(9.0 * dt);
                if step.length() > 1e-4 {
                    self.player.shove124(step);
                }
            }
            match a.kind {
                Kind::Jump | Kind::Layup => {
                    let t_apex = a.j0 + a.air * 0.5;
                    let m = a.qa_meter.map_or_else(|| 0.85 * a.t / t_apex, |_| 0.85 * a.t / t_apex).min(1.0);
                    if !a.released {
                        g.meter = Some(m);
                        let release = match a.qa_meter {
                            Some(q) => m >= q,
                            None => !shoot_held || m >= 1.0,
                        };
                        if release {
                            self.hoop171_release(st, g, &mut a, m);
                        }
                    }
                }
                Kind::Dunk => {
                    let t_rel = a.j0 + a.air * 0.62;
                    if !a.released && a.t >= t_rel {
                        a.released = true;
                        a.rel_t = a.t;
                        g.has_ball = false;
                        g.ball.p = r + Vec3::Y * 0.05 - flat(r - feet).normalize_or_zero() * 0.03;
                        g.ball.v = Vec3::new(0.0, -5.5, 0.0);
                        g.ball.w = Vec3::ZERO;
                        g.shots += 1;
                        let valid = g.v1.as_ref().is_none_or(|v| v.cleared); // hoop172
                        g.shot = Some(ShotRec { from: a.from, pts: 2, kind: Kind::Dunk, hits: Hits::default(), t: 0.0, grade: 0.0, cpu: false, valid, block: None, blocked: false });
                        log::info!("hoop171: DUNK released at {:.2?}", g.ball.p.to_array());
                    }
                }
                Kind::Contest => {}
            }
            // ball in the hands while the move runs
            if !a.released {
                g.ball.p = self.hoop171_ball_in_move(&a, feet);
                g.ball.v = Vec3::ZERO;
            }
            let end = a.j0 + a.air + 0.45;
            if a.t < end {
                g.act = Some(a);
            } else {
                g.meter = None;
                AIR.store(false, Ordering::Relaxed);
            }
        } else {
            AIR.store(false, Ordering::Relaxed);
        }
        // ---------------- hoop172: spin / step-back in progress (keys blocked, the move carries the body)
        if let Some(mut m) = g.mv.take() {
            m.t += dt;
            let dur = hoop172::mv_dur(m.kind);
            let k = smooth(m.t / dur);
            let step = m.dir * (k - m.done_k) * if m.kind == 1 { 1.25 } else { 1.35 };
            m.done_k = k;
            if step.length() > 1e-4 {
                self.player.shove124(step);
            }
            if m.kind == 1 {
                self.player.set_facing(m.f0);
            } else {
                self.player.set_facing(m.f0 - g.side * std::f32::consts::TAU * k);
            }
            if m.t < dur && g.has_ball && g.act.is_none() {
                AIR.store(true, Ordering::Relaxed);
                g.mv = Some(m);
            } else {
                if m.kind == 2 {
                    g.side = -g.side;
                    self.player.set_facing(m.f0);
                }
                AIR.store(false, Ordering::Relaxed);
            }
        }
        // ---------------- shot175: catch / triple threat / shot fake
        if hoop174_shot::on() {
            if let Some((from, _)) = g.catch.take() {
                g.sk.recv(Some(from - feet));
                g.side = 1.0;
            }
            if e_hit && g.has_ball && g.act.is_none() && g.mv.is_none() && g.cross.is_none() && g.over.is_none() && g.sk.start_fake() {
                if let Some(v) = g.v1.as_mut() {
                    hoop172::bite175(v, feet);
                }
                log::info!("shot175: shot fake");
            }
            let busy = g.act.is_some() || g.mv.is_some() || g.cross.is_some();
            if let Some(m) = g.mv.as_ref().filter(|m| m.kind == 1) {
                g.sk.step_back(m.t); // shot176
            }
            g.sk.tick(dt, speed, g.has_ball, busy);
            if g.sk.faking() {
                AIR.store(true, Ordering::Relaxed); // planted during the fake
            }
        }
        // ---------------- dribble / loose ball
        if g.has_ball && g.act.is_none() {
            let period = 0.62 - 0.22 * (speed / 6.0).clamp(0.0, 1.0);
            let before = g.phase;
            g.phase += dt / period;
            if g.sk.holding() {
                g.phase = 0.0; // shot175: held in two hands, the first dribble starts from the hand
            }
            if before < 0.45 && g.phase >= 0.45 && g.catch.is_none() {
                play(Snd::Bounce, Vec3::new(g.ball.p.x, FLOOR, g.ball.p.z), 0.55);
            }
            let mut side = g.side;
            if let Some(c) = g.cross.as_mut() {
                *c += dt;
                let k = smooth(*c / 0.42);
                side = g.side * (1.0 - 2.0 * k);
                if *c >= 0.42 {
                    g.side = -g.side;
                    g.cross = None;
                    g.phase = 0.45;
                }
            }
            if g.sk.legging() {
                g.phase = 0.0; // shot176: the other hand has it, the next dribble starts there
            }
            g.phase = g.phase.rem_euclid(1.0);
            let want = dribble_pos(feet, facing, side, g.phase, speed);
            g.ball.p = match g.catch.as_mut() {
                Some((from, t)) => {
                    *t += dt;
                    let k = smooth(*t / 0.25);
                    let p = from.lerp(want, k) + Vec3::Y * (k * (1.0 - k) * 1.2);
                    if *t >= 0.25 {
                        g.catch = None;
                    }
                    p
                }
                None => want,
            };
            if hoop174_shot::on() {
                let now = g.ball.p;
                g.ball.p = g.sk.ball(feet, facing, want, now); // shot175
            }
            // spin: dribble backspin about the body's right axis
            g.ball.w = right_of(facing) * if g.sk.holding() { 0.001 } else if g.phase < 0.45 { -14.0 } else { 14.0 };
            let wl = g.ball.w.length();
            g.ball.rot = (Quat::from_axis_angle(g.ball.w / wl, wl * dt) * g.ball.rot).normalize();
            g.ball.v = vel;
        } else if !g.has_ball && !g.v1.as_ref().is_some_and(|v| v.cpu_ball) { // hoop172: the CPU dribbles it itself
            // hoop172: a planned block swats the ball at the blocker's hand
            if let Some(s) = g.shot.as_mut()
                && !s.blocked
                && let Some(bt) = s.block
                && s.t >= bt
            {
                s.blocked = true;
                let hand = if s.cpu { st.hands172[0] } else { g.v1.as_ref().map_or(g.ball.p, |v| v.hands[0]) };
                g.ball.p = g.ball.p.lerp(hand + Vec3::Y * 0.1, 0.6);
                let away = flat(g.ball.p - rim(hoop172::HOOP)).normalize_or(out_dir(hoop172::HOOP));
                let sd = Vec3::new(-away.z, 0.0, away.x) * if g.shots % 2 == 0 { 1.2 } else { -1.2 };
                g.ball.v = away * 3.4 + sd + Vec3::Y * 1.2;
                g.ball.w = Vec3::ZERO;
                st.note = Some((if s.cpu { "YOU BLOCKED IT!".into() } else { "BLOCKED BY CPU!".into() }, 1.8));
                play(Snd::Board, g.ball.p, 1.0);
                log::info!("hoop172: BLOCK ({} shot) at {:.2?}", if s.cpu { "CPU" } else { "your" }, g.ball.p.to_array());
            }
            let n = ((dt / (1.0 / 240.0)).ceil() as usize).clamp(1, 40);
            let h = dt / n as f32;
            let mut hits = g.shot.as_ref().map(|s| s.hits).unwrap_or_default();
            let h0 = hits;
            let vy0 = g.ball.v.y;
            let mut through = false;
            for _ in 0..n {
                through |= g.ball.step(h, &mut hits);
            }
            if hits.rim > h0.rim {
                play(Snd::Rim, g.ball.p, 0.9);
            }
            if hits.board > h0.board {
                play(Snd::Board, g.ball.p, 0.9);
            }
            if hits.floor > h0.floor || (g.shot.is_none() && vy0 < -1.0 && g.ball.v.y > 0.3) {
                play(Snd::Bounce, g.ball.p, (-vy0 / 6.0).clamp(0.2, 1.0));
            }
            if through {
                play(Snd::Net, rim(nearest_hoop(g.ball.p)), 1.0);
            }
            if let Some(s) = g.shot.as_mut() {
                s.hits = hits;
                s.t += dt;
                if through && !s.hits.made && !s.blocked {
                    s.hits.made = true;
                    if hoop172::on172() {
                        st.swish172 = Some((nearest_hoop(g.ball.p), 0.0)); // hoop172: net swish
                    }
                    // net drag (GUESSED): the ball slows in the net
                    g.ball.v *= 0.45;
                    if s.cpu {
                        if let Some(v) = g.v1.as_mut() && s.valid {
                            v.cpu += s.pts;
                            v.cpu_makes += 1;
                        }
                    } else if s.valid {
                        g.points += s.pts;
                        g.makes += 1;
                        if s.pts == 3 {
                            g.threes += 1;
                        }
                    }
                    // hoop172: alternate possession - the side that was scored on checks it up
                    if let Some(v) = g.v1.as_mut() {
                        v.check = Some((1.4, !s.cpu));
                    }
                    let call = match s.kind {
                        Kind::Dunk => "DUNK!".to_string(),
                        Kind::Layup => "LAYUP - 2".to_string(),
                        Kind::Jump if s.pts == 3 && s.hits.rim == 0 && s.hits.board == 0 => "SWISH! 3 POINTER".to_string(),
                        Kind::Jump if s.pts == 3 => "3 POINTER!".to_string(),
                        Kind::Jump if s.hits.rim == 0 && s.hits.board == 0 => "SWISH! 2".to_string(),
                        Kind::Jump if s.hits.board > 0 && s.hits.rim == 0 => "OFF THE GLASS - 2".to_string(),
                        Kind::Jump => "GOOD - 2".to_string(),
                        Kind::Contest => "GOOD - 2".to_string(),
                    };
                    let call = if !s.valid { "NO CLEAR - NO POINTS".to_string() } else if s.cpu { format!("CPU {}", call) } else { call }; // hoop172
                    log::info!("hoop171: MADE {:?} {} pts from {:.1} m (rim {} board {}), score {} cpu {} (by cpu {} valid {})", s.kind, s.pts, flat(s.from - rim(nearest_hoop(s.from))).length(), s.hits.rim, s.hits.board, g.points, g.v1.as_ref().map_or(0, |v| v.cpu), s.cpu, s.valid);
                    st.note = Some((call, 2.2));
                }
                let done = s.hits.made && s.t > 1.2 || (!s.hits.made && (s.hits.floor >= 1 || s.t > 4.0));
                if done {
                    if !s.hits.made && !s.blocked {
                        let call = if s.hits.rim == 0 && s.hits.board == 0 { "AIRBALL" } else if s.hits.rim > 0 { "BRICK" } else { "MISS" };
                        log::info!("hoop171: MISSED {:?} {} pts try (rim {} board {} grade {:.2})", s.kind, s.pts, s.hits.rim, s.hits.board, s.grade);
                        st.note = Some((call.into(), 1.6));
                    }
                    g.shot = None;
                }
            }
            // pick up a loose ball in reach
            g.loose_t += dt;
            let reach = feet + fwd_of(facing) * 0.25;
            let near = flat(g.ball.p - reach).length() < 0.8 && g.ball.p.y < feet.y + 1.9;
            let check172 = g.v1.as_ref().is_some_and(|v| v.check.is_some()); // hoop172: no pickup while the check ball is pending
            if g.act.is_none() && g.loose_t > 0.4 && near && !check172 {
                if let Some(v) = g.v1.as_mut() {
                    // hoop172: defensive rebound / loose ball = clear it first; your own offensive rebound keeps it live
                    if v.last_cpu || g.shot.is_none() {
                        v.cleared = false;
                        st.note = Some((if g.shot.is_some() { "REBOUND - CLEAR IT".into() } else { "LOOSE BALL - CLEAR IT".into() }, 1.2));
                    } else {
                        st.note = Some(("OFFENSIVE REBOUND".into(), 1.0));
                    }
                    v.last_cpu = false;
                }
                g.catch = Some((g.ball.p, 0.0));
                g.has_ball = true;
                g.phase = 0.6;
                g.shot = None;
            }
        }
        if g.has_ball {
            g.loose_t = 0.0;
        }
        if g.v1.is_some() {
            self.hoop172_update(st, g, e_hit, dt); // hoop172: the CPU player + 1v1 rules
        }
        // ---------------- broadcast camera
        self.hoop171_camera(g, feet, dt);
        true
    }

    fn hoop171_begin(&mut self, g: &mut Game, kind: Kind, hoop: usize, feet: Vec3, qa_meter: Option<f32>) {
        let c = CLIPS.get();
        let (j0, air, lift) = match kind {
            Kind::Jump => (c.and_then(|c| c.jm_jump.as_ref()).map_or(0.3, |a| a.duration().clamp(0.15, 0.6)), 0.62, 0.42),
            Kind::Layup => (0.3, 0.72, 0.55),
            Kind::Dunk => (0.32, 0.95, 0.85),
            Kind::Contest => (0.14, 0.62, 0.5),
        };
        // hoop172: hop step (two-foot gather) into a layup from > 2.2 m
        let hop = if hoop172::on172() && kind == Kind::Layup && flat(rim(hoop) - feet).length() > 2.2 { 0.26 } else { 0.0 };
        let j0 = if kind == Kind::Jump { hoop174_shot::jump_j0(j0) } else { j0 } + hop; // shot175
        let facing = match (kind, g.v1.as_ref()) {
            (Kind::Contest, Some(v)) => face(feet, v.feet),
            _ => face(feet, rim(hoop)),
        };
        let turn = hoop174_shot::turn(self.player.body_pose().1, facing); // shot175
        if !hoop174_shot::on() {
            self.player.set_facing(facing);
        }
        g.cross = None;
        g.catch = None;
        g.meter = matches!(kind, Kind::Jump | Kind::Layup).then_some(0.0);
        g.flash = None;
        g.mv = None;
        g.act = Some(Act { kind, t: 0.0, hoop, from: feet, qa_meter, released: kind == Kind::Contest, rel_t: 0.0, facing, j0, air, lift, hop, b0: None, turn });
        if kind == Kind::Dunk {
            g.cut = Some((0.0, hoop));
        }
        log::info!("hoop171: {kind:?} at hoop {hoop} from {:.2?} ({:.1} m), takeoff {j0:.2} s air {air:.2} s", feet.to_array(), flat(rim(hoop) - feet).length());
    }

    /// The ball leaves the hands (jump shot / layup) with the meter value `m`.
    fn hoop171_release(&mut self, st: &mut State, g: &mut Game, a: &mut Act, m: f32) {
        a.released = true;
        a.rel_t = a.t;
        g.has_ball = false;
        let feet = self.player.position();
        let p0 = self.hoop171_ball_in_move(a, feet);
        let r = rim(a.hoop);
        let d = flat(r - p0).length();
        let dir = flat(r - p0).normalize_or(-out_dir(a.hoop));
        let side = Vec3::new(-dir.z, 0.0, dir.x);
        let e = meter_err(m);
        let (e, block172, contested) = hoop172::player_contest(g, a.from, a.kind, e); // hoop172: CPU contest / block
        // error -> aim offset (GUESSED tuning): green = dead centre; early = short, late = long; sideways grows with the error
        let scale = 0.6 + d / 7.0;
        let long = if e == 0.0 { 0.0 } else { e.signum() * (0.10 + 1.3 * e.abs()) * scale };
        let k = ((g.shots as f32 * 2.399).sin() + (d * 3.1).cos() * 0.5).clamp(-1.0, 1.0);
        let lat = k * 0.9 * e.abs() * scale;
        let t = r + dir * long + side * lat;
        let ang = match a.kind {
            Kind::Layup => 62f32.to_radians(),
            _ if d < 2.0 => 58f32.to_radians(),
            _ => 52f32.to_radians(),
        };
        let v = launch(p0, t, ang).unwrap_or(dir * 4.0 + Vec3::Y * 4.0);
        g.ball.p = p0;
        g.ball.v = v + flat(self.player.velocity()) * 0.0;
        g.ball.w = side * -12.0; // backspin ~2 rev/s
        g.shots += 1;
        let from = a.from;
        let pts = if a.kind == Kind::Jump && flat(from - r).length() >= r3() { 3 } else { 2 };
        let valid = g.v1.as_ref().is_none_or(|v| v.cleared); // hoop172
        if let Some(v) = g.v1.as_mut() {
            v.last_cpu = false;
        }
        g.shot = Some(ShotRec { from, pts, kind: a.kind, hits: Hits::default(), t: 0.0, grade: e, cpu: false, valid, block: block172, blocked: false });
        g.flash = Some((grade_colour(m), m, 1.2));
        let call = if e == 0.0 { "PERFECT RELEASE" } else if e < -0.08 { "VERY EARLY" } else if e < 0.0 { "SLIGHTLY EARLY" } else if e > 0.06 { "VERY LATE" } else { "SLIGHTLY LATE" };
        st.note = Some((if contested { format!("{call} - CONTESTED") } else { call.to_string() }, 0.9));
        log::info!("hoop171: {:?} released meter {m:.2} ({call}) from {:.2?} d {d:.2} m -> {pts} pt try, v {:.2?} aim off long {long:.2} lat {lat:.2}", a.kind, p0.to_array(), v.to_array());
    }

    /// Where the ball is during a move (before the release): world space, scripted from the feet / facing (GUESSED path).
    fn hoop171_ball_in_move(&self, a: &Act, feet: Vec3) -> Vec3 {
        if let Some(p) = hoop174_shot::ball_at(a, feet) {
            return p; // shot175: the mocap hands
        }
        let f = fwd_of(a.facing);
        let r = right_of(a.facing);
        let lift = body_lift(a);
        let base = Vec3::new(feet.x, feet.y + lift, feet.z);
        match a.kind {
            Kind::Jump => {
                let t_apex = a.j0 + a.air * 0.5;
                let set = base + r * 0.06 + f * 0.30 + Vec3::Y * 1.35;
                let top = base + r * 0.08 + f * 0.20 + Vec3::Y * 2.05;
                let k1 = smooth(a.t / 0.22);
                let k2 = smooth((a.t - 0.15) / (t_apex - 0.15).max(0.1));
                let low = base + r * 0.28 + f * 0.35 + Vec3::Y * 0.9;
                low.lerp(set, k1).lerp(top, k2)
            }
            Kind::Layup => {
                let up = smooth((a.t - a.j0 * 0.5) / (a.j0 + a.air * 0.4));
                let low = base + r * 0.25 + f * 0.35 + Vec3::Y * 1.0;
                let top = base + r * 0.15 + f * 0.30 + Vec3::Y * 2.25;
                low.lerp(top, up)
            }
            Kind::Dunk => {
                let up = smooth((a.t - a.j0 * 0.5) / (a.j0 + a.air * 0.45));
                let low = base + r * 0.25 + f * 0.35 + Vec3::Y * 1.0;
                let top = base + r * 0.10 + f * 0.35 + Vec3::Y * 2.45;
                low.lerp(top, up)
            }
            Kind::Contest => base + f * 0.3 + Vec3::Y * 2.2,
        }
    }

    /// 2K-style broadcast camera: high on the south sideline, slides along the court with the ball, looks at the play; dunk = cut to
    /// a low zoomed baseline angle for 1.6 s (GUESSED framing).
    fn hoop171_camera(&mut self, g: &mut Game, feet: Vec3, dt: f32) {
        let c = centre();
        let ax = (rim(0) - rim(1)).normalize();
        let ax = flat(ax).normalize_or(Vec3::X);
        let n = Vec3::new(ax.z, 0.0, -ax.x); // south (towards -z)
        let focus = g.ball.p * 0.6 + feet * 0.4;
        let along = (focus - c).dot(ax);
        let across = (focus - c).dot(n);
        if let Some((t, hoop)) = g.cut.as_mut() {
            *t += dt;
            if *t < 1.9 {
                let r = rim(*hoop);
                let o = out_dir(*hoop);
                let pos = r + o * 3.4 + n * 3.0 + Vec3::Y * (FLOOR + 1.0 - r.y);
                g.cam.pos = pos;
                g.cam.fov_y_deg = 48.0;
                g.cam.look_at(r - Vec3::Y * 0.9);
                g.cam_look = r;
                self.camera = g.cam;
                return;
            }
            g.cut = None;
            g.snap172 = true; // hoop172
            // cut back: snap
            g.cam.pos = c + ax * along.clamp(-6.5, 6.5) * 0.8 + n * CAM_SIDE + Vec3::Y * CAM_UP;
            g.cam_look = Vec3::new(focus.x, FLOOR + 1.3, focus.z);
        }
        if hoop172::on172() {
            self.hoop172_camera(g, feet, dt); // hoop172: closer 2K broadcast cam
            return;
        }
        let want = c + ax * along.clamp(-6.5, 6.5) * 0.8 + n * CAM_SIDE + Vec3::Y * CAM_UP;
        let look = c + ax * along + n * across * 0.5 + Vec3::Y * 1.3;
        if g.started < 0.05 {
            g.cam.pos = want;
            g.cam_look = look;
        }
        let k = 1.0 - (-2.5 * dt).exp();
        let kl = 1.0 - (-4.0 * dt).exp();
        g.cam.pos += (want - g.cam.pos) * k;
        g.cam_look += (look - g.cam_look) * kl;
        g.cam.fov_y_deg = CAM_FOV;
        g.cam.look_at(g.cam_look);
        self.camera = g.cam;
    }

    /// After every other player pose override of the frame (next to bowl162_pose): body clips for the moves, lift, arm IK onto the ball.
    pub(super) fn hoop171_pose(&mut self) {
        if !on() || !playing() {
            return;
        }
        let t0 = std::time::Instant::now();
        if hoop174_team::team_active() {
            self.hoop174_pose(); // team174: the 6 bodies of a 3v3
            cost(t0, 0.0);
            return;
        }
        let out = ST.with(|s| {
            let mut st = s.borrow_mut();
            let st = &mut *st;
            let g = st.game.as_ref()?;
            if g.over.is_some() && !g.has_ball && g.act.is_none() && g.v1.is_none() {
                return None;
            }
            let body = self.entities.player_body()?;
            let rig = &body.ch.rig;
            let mut base = self.entities.player_global()?.to_vec();
            if base.len() != rig.bones.len() {
                return None;
            }
            let pose_dt = hoop174_loco::pose_dt(); // move175
            let legs175 = hoop174_loco::legs175_on();
            let guard175 = g.v1.as_ref().is_some_and(|v| v.cpu_ball) && g.act.is_none();
            if legs175 {
                let f = self.player.body_pose().1;
                if g.v1.is_some() && hoop174_loco::slide175_on() {
                    base = hoop174_loco::user_base(body, self.player.position(), f, guard175, pose_dt);
                } else {
                    hoop174_loco::track175(10, self.player.position(), f, false, pose_dt);
                }
            }
            let model0 = self.entities.player_model();
            let mut pose = base.clone();
            let mut lift = 0.0;
            let feet = self.player.position();
            let mocap = hoop173::on173(); // anim173: mocap body (the IK below still puts the hands on the ball)
            if mocap {
                hoop174_move::note(10, feet, self.player.body_pose().1); // move174
                pose = hoop173::player_pose(rig, &base, g);
            }
            if let Some(a) = g.act.as_ref() {
                lift = body_lift(a);
                if let Some(c) = CLIPS.get().filter(|_| !mocap) {
                    if let Some(p) = move_pose(rig, c, a) {
                        let w = smooth(a.t / 0.12) * (1.0 - smooth((a.t - (a.j0 + a.air + 0.25)) / 0.2));
                        pose = crate::entities::blend_global(&base, &p, w);
                    }
                }
            }
            if let Some(m) = g.mv.as_ref() {
                lift += hoop172::mv_lift(m); // hoop172: step-back hop
            }
            let model = Mat4::from_translation(Vec3::Y * lift) * model0;
            if legs175 {
                let busy = g.act.is_some() || g.mv.is_some() || g.sk.legging(); // shot176
                hoop174_loco::legs175(rig, &mut pose, model, &hoop174_loco::LegIn { id: 10, feet, facing: 0.0, lift, busy, guard: guard175, dt: pose_dt }); // move175
            }
            hoop174_loco::log175(10, rig, &pose, model, feet, self.player.body_pose().1, pose_dt, g.act.is_some() as u32); // move175 QA
            let mut on_ball = false; // hoop172: the hands hold the ball this frame (ball drawn where the wrists ended up)
            // arm IK targets (world)
            let facing = g.act.map_or(self.player.body_pose().1, |a| hoop174_shot::act_face(&a)); // shot175
            let h175 = match g.act.as_ref() {
                Some(a) => hoop174_shot::shot_hands(a, feet),
                None => g.sk.hands(feet, facing, g.has_ball),
            };
            let f = fwd_of(facing);
            let r = right_of(facing);
            let up = Vec3::Y;
            let b = g.ball.p;
            let mut targets: Vec<(bool, Vec3, Vec3, f32)> = Vec::new(); // (right arm, hand target, elbow pole dir, weight)
            match g.act {
                Some(a) if a.kind == Kind::Contest => {
                    // hoop172: both hands straight up
                    let top = Vec3::new(feet.x, feet.y + lift + 2.3, feet.z) + f * 0.28;
                    targets.push((true, top + r * 0.2, r * 0.6 - f * 0.2, 1.0));
                    targets.push((false, top - r * 0.2, -r * 0.6 - f * 0.2, 1.0));
                }
                Some(a) if !a.released || a.t - a.rel_t < 0.45 => {
                    on_ball = !a.released;
                    let follow = a.released;
                    let hb = if follow {
                        // follow-through: the shooting hand stays up and snaps forward (gooseneck)
                        let top = self.hoop171_ball_in_move(&Act { released: false, t: a.rel_t, ..a }, feet);
                        top + f * 0.18 + up * 0.04
                    } else {
                        b
                    };
                    match a.kind {
                        Kind::Jump => {
                            targets.push((true, hb - f * 0.09 - up * 0.07 + r * 0.02, f * 0.5 + r * 0.6 - up * 0.3, 1.0));
                            if !follow {
                                targets.push((false, b - r * 0.13 - up * 0.02, -r * 0.7 + f * 0.2 - up * 0.3, 1.0));
                            }
                        }
                        Kind::Layup | Kind::Dunk | Kind::Contest => {
                            targets.push((true, hb - up * 0.10 - f * 0.04, r * 0.6 + f * 0.2 - up * 0.3, 1.0));
                            if !follow && a.t < a.j0 {
                                targets.push((false, b - r * 0.13, -r * 0.7 - up * 0.3, 1.0 - smooth(a.t / a.j0)));
                            }
                        }
                    }
                }
                Some(_) => {}
                None if g.has_ball => {
                    // dribble: the hand on top of the ball while it is high, waits at hip height while it bounces
                    let side = if g.cross.is_some_and(|c| c > 0.21) { -g.side } else { g.side };
                    if hoop172::on172() {
                        // hoop172: palm on top of the ball at the top of each bounce (wrist just above the ball top)
                        let top_y = b.y + BALL_R + 0.045;
                        let hy = top_y.clamp(feet.y + 0.74, feet.y + 1.02);
                        on_ball = (top_y - hy).abs() < 0.06 && g.catch.is_none();
                        targets.push((side > 0.0, Vec3::new(b.x, hy, b.z) - f * 0.035, r * side * 0.6 - f * 0.4 - up * 0.4, 1.0));
                    } else {
                    let hip = feet.y + 0.92;
                    let top = b.y + BALL_R + 0.07;
                    let hy = top.max(hip - 0.08).min(hip + 0.06);
                    let reach = 1.0 - smooth((hy - top) / 0.35);
                    let h = Vec3::new(b.x, hy, b.z) - f * 0.03;
                    targets.push((side > 0.0, h, r * side * 0.6 - f * 0.4 - up * 0.4, 0.75 + 0.25 * reach));
                    }
                }
                None if legs175 && g.v1.as_ref().is_some_and(|v| 0.9 - v.you_steal_cd < hoop174_loco::SWIPE_T && v.you_steal_cd < 0.9) => {
                    // move176: your own steal try (there was no move at all)
                    let t = 0.9 - g.v1.as_ref().map_or(0.0, |v| v.you_steal_cd);
                    let s = hoop174_loco::swipe176(t, feet, facing, b);
                    hoop174_loco::swipe_body176(rig, &mut pose, s.0, s.3);
                    targets.push(s);
                }
                None => {}
            }
            if legs175
                && !g.has_ball
                && let Some(h) = hoop174_loco::guard_hands176(10, guard175 && g.act.is_none() && g.v1.is_some(), feet, facing, b, pose_dt)
            {
                targets.splice(0..0, h); // move176: active hands under everything else
            }
            let mut g2 = pose;
            if let Some(h) = h175.as_ref() {
                h.mix(g.act.is_some(), &mut targets, &mut on_ball); // shot175
            }
            let tgt: Vec<(bool, Vec3)> = targets.iter().map(|t| (t.0, t.1)).collect();
            for (right, t, pole, w) in targets {
                arm_ik(rig, &mut g2, model, right, t, pole, w);
            }
            if hoop172::on172()
                && let (Some(hr), Some(hl)) = (hoop172::hand_world(rig, &g2, model, true), hoop172::hand_world(rig, &g2, model, false))
            {
                st.hands172 = [hr, hl];
                if on_ball && !tgt.is_empty() {
                    let mut dsum = Vec3::ZERO;
                    for (right, t) in &tgt {
                        dsum += if *right { hr } else { hl } - *t;
                    }
                    let delta = (dsum / tgt.len() as f32).clamp_length_max(0.35);
                    st.ball_xf = Some(Mat4::from_rotation_translation(g.ball.rot, b + delta));
                    if g.act.is_none() {
                        hoop174_shot::dribble_palm(rig, &mut g2, model, tgt[0].0, b + delta, 1.0); // shot175
                    }
                }
                if let Some(h) = h175.as_ref()
                    && let Some(p) = hoop174_shot::finish(rig, &mut g2, model, b, h)
                {
                    st.ball_xf = Some(Mat4::from_rotation_translation(g.ball.rot, p)); // shot175
                }
            }
            let see = if g.has_ball { rim(g.act.map_or_else(|| if g.v1.is_some() { hoop172::HOOP } else { nearest_hoop(feet) }, |a| a.hoop)) } else { b };
            hoop174_shot::eyes(rig, &mut g2, model, 10, see, if g.mv.as_ref().is_some_and(|m| m.kind == 2) { 0.3 } else { 0.85 }, pose_dt); // shot176
            if st.logged < 3 && g.act.is_some() {
                st.logged += 1;
                log::info!("hoop171: pose lift {lift:.2} model y {:.2} ball {:.2?}", model.w_axis.y, b.to_array());
            }
            Some((g2, model))
        });
        if let Some((pose, model)) = out {
            self.entities.override_player_pose(&pose, model);
            self.combat.hide_weapon162();
        }
        if hoop172::v1on() {
            self.hoop172_pose(); // hoop172: the CPU player's body
        }
        cost(t0, 0.0);
    }

    /// QA driver: STILWATER_HOOP171_QA = "t action;t action;..." (absolute seconds from the first frame). Actions:
    /// start | spot:<hoop 0/1>,<dist m>,<angle deg> (feet there, facing the hoop, ball in hand) | jump:<meter> | layup:<meter> | dunk |
    /// cross | shot:<label> | exit. Returns (screenshot, forced keys / lmb).
    fn hoop171_qa(&mut self, st: &mut State, dt: f32) -> (Option<String>, Option<(std::collections::HashSet<KeyCode>, bool)>) {
        let q = st.qa.get_or_insert_with(|| {
            let spec = qa_spec().unwrap_or_default();
            let steps = spec
                .split(';')
                .filter_map(|s| {
                    let s = s.trim();
                    let (t, a) = s.split_once(' ')?;
                    Some((t.trim().parse::<f32>().ok()?, a.trim().to_string()))
                })
                .collect();
            Qa { steps, next: 0, t: 0.0, tag: std::env::var("STILWATER_QA_TAG").unwrap_or_else(|_| "s171/hoop171/qa".into()) }
        });
        q.t += dt;
        let mut shot = None;
        let mut forced = None;
        while q.next < q.steps.len() && q.t >= q.steps[q.next].0 {
            let (_, a) = q.steps[q.next].clone();
            q.next += 1;
            let tag = q.tag.clone();
            log::info!("hoop171 qa: t {:.2} {a}", q.t);
            let (verb, arg) = a.split_once(':').unwrap_or((a.as_str(), ""));
            let nums: Vec<f32> = arg.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            match verb {
                "start" => {
                    let p = centre() + Vec3::Y * 0.3;
                    self.player.place(p, face(p, rim(0)));
                    st.game = Some(self.hoop171_start());
                }
                "spot" => {
                    let hoop = nums.first().map_or(0, |h| (*h as usize).min(1));
                    let d = nums.get(1).copied().unwrap_or(4.0);
                    let ang = nums.get(2).copied().unwrap_or(0.0).to_radians();
                    let o = out_dir(hoop);
                    let s = Vec3::new(-o.z, 0.0, o.x);
                    let p = rim(hoop) + (o * ang.cos() + s * ang.sin()) * d;
                    let p = Vec3::new(p.x, FLOOR + 0.05, p.z);
                    self.player.place(p, face(p, rim(hoop)));
                    if let Some(g) = st.game.as_mut() {
                        g.has_ball = true;
                        g.act = None;
                        g.catch = None;
                        g.shot = None;
                        g.ball.p = p + Vec3::Y * 0.9;
                        g.mv = None;
                        if let Some(v) = g.v1.as_mut() {
                            // hoop172: the player has the ball, CPU on defence
                            v.cpu_ball = false;
                            v.act = None;
                            v.check = None;
                            v.cleared = true;
                        }
                    }
                }
                "jump" | "layup" | "dunk" => {
                    let kind = match verb { "jump" => Kind::Jump, "layup" => Kind::Layup, _ => Kind::Dunk };
                    let feet = self.player.position();
                    let hoop = nearest_hoop(feet);
                    if let Some(mut g) = st.game.take() {
                        if g.has_ball && g.act.is_none() {
                            self.hoop171_begin(&mut g, kind, hoop, feet, Some(nums.first().copied().unwrap_or(0.85)));
                        } else {
                            log::warn!("hoop171 qa: {verb} without the ball / mid move");
                        }
                        st.game = Some(g);
                    }
                }
                "cross" | "press" => {
                    let mut k = std::collections::HashSet::new();
                    k.insert(if verb == "cross" { KeyCode::KeyQ } else {
                        // coord174: press:s etc. = one real key edge (QA_ROUTE clears walk: keys)
                        match arg { "w" => KeyCode::KeyW, "s" => KeyCode::KeyS, "back" => KeyCode::Backspace, "space" => KeyCode::Space, _ => KeyCode::KeyE }
                    });
                    forced = Some((k, false));
                }
                "walk" => {
                    // keys held until the next step: e.g. walk:w or walk:wd
                    let mut k = std::collections::HashSet::new();
                    for ch in arg.chars() {
                        match ch {
                            'w' => { k.insert(KeyCode::KeyW); }
                            'a' => { k.insert(KeyCode::KeyA); }
                            's' => { k.insert(KeyCode::KeyS); }
                            'd' => { k.insert(KeyCode::KeyD); }
                            'r' => { k.insert(KeyCode::ShiftLeft); }
                            _ => {}
                        }
                    }
                    self.keys = k;
                }
                "place" => {
                    // on the court, no game (the prompt)
                    let p = centre() + Vec3::new(nums.first().copied().unwrap_or(0.0), 0.3, nums.get(1).copied().unwrap_or(0.0));
                    self.player.place(p, face(p, rim(0)));
                }
                "points" => {
                    if let Some(g) = st.game.as_mut() {
                        g.points = nums.first().map_or(0, |v| *v as u32);
                    }
                }
                "shot" => shot = Some(format!("{tag}_{arg}")),
                "exit" => {
                    self.flow_done = true;
                }
                _ => {
                    if !self.hoop172_qa(&mut st.game, verb, arg, &nums, &mut forced) && !self.hoop174_qa(&mut st.game, verb, arg, &nums) { // team174
                        log::warn!("hoop171 qa: unknown action {a}");
                    }
                }
            }
        }
        (shot, forced)
    }
}

/// Body lift (m) of a move at its time (parabola over the airtime).
fn body_lift(a: &Act) -> f32 {
    if a.hop > 0.0 && a.t < a.hop {
        return 0.12 * (std::f32::consts::PI * a.t / a.hop).sin(); // hoop172: hop step
    }
    let u = (a.t - a.j0) / a.air;
    if !(0.0..=1.0).contains(&u) {
        return 0.0;
    }
    // dunk: hang a little at the rim (flatter top)
    let p = 4.0 * u * (1.0 - u);
    a.lift * if a.kind == Kind::Dunk { p.powf(0.6) } else { p }
}

/// Retail jump clips for a move (rig space), None = no clips.
fn move_pose(rig: &sr_anim::Rig, c: &Clips, a: &Act) -> Option<Vec<Mat4>> {
    let (jump, air, land) = if matches!(a.kind, Kind::Jump | Kind::Contest) { (c.jm_jump.as_ref()?, c.jm_air.as_ref()?, c.jm_land.as_ref()?) } else { (c.jr_jump.as_ref()?, c.jr_air.as_ref()?, c.jr_land.as_ref()?) };
    let t = a.t;
    let land_t = a.j0 + a.air;
    Some(if t < a.j0 {
        jump.sample(rig, (t / a.j0 * jump.duration()).min(jump.duration()))
    } else if t < land_t {
        let p = air.sample(rig, (t - a.j0).rem_euclid(air.duration().max(1e-3)));
        if t - a.j0 < 0.1 { crate::entities::blend_global(&jump.sample(rig, jump.duration()), &p, smooth((t - a.j0) / 0.1)) } else { p }
    } else {
        land.sample(rig, (t - land_t).min(land.duration()))
    })
}

/// Dribble ball position (world): bounces between the hand (hip height) and the floor beside / ahead of the body.
fn dribble_pos(feet: Vec3, facing: f32, side: f32, phase: f32, speed: f32) -> Vec3 {
    let f = fwd_of(facing);
    let r = right_of(facing);
    let h172 = hoop172::on172(); // hoop172: lower + closer dribble so the hand reaches the ball top
    let hand = if h172 { 0.76 + 0.06 * (speed / 6.0).clamp(0.0, 1.0) } else { 0.86 + 0.06 * (speed / 6.0).clamp(0.0, 1.0) };
    let y = if phase < 0.45 {
        let x = phase / 0.45;
        hand - (hand - BALL_R) * x.powf(1.6)
    } else {
        let x = (phase - 0.45) / 0.55;
        BALL_R + (hand - BALL_R) * (1.0 - (1.0 - x).powf(1.8))
    };
    let ahead = if h172 { 0.28 } else { 0.34 } + 0.12 * (speed / 6.0).clamp(0.0, 1.0);
    let floor_y = feet.y;
    Vec3::new(feet.x, floor_y + y, feet.z) + r * side * if h172 { 0.27 } else { 0.30 } + f * ahead
}

/// Two-bone IK of one arm (UpperArmTwist1 -> ForeTwist -> Hand, like fem157 arm158) onto a WORLD target, elbow towards `pole`
/// (world direction), blended by `w`. `g` = model-space globals in rig convention (world = model * mirrorX * g).
fn arm_ik(rig: &sr_anim::Rig, g: &mut [Mat4], model: Mat4, right: bool, target: Vec3, pole: Vec3, w: f32) {
    let p = if right { "R-" } else { "L-" };
    let (Some(a), Some(b), Some(c)) = (rig.find(&format!("{p}UpperArmTwist1")), rig.find(&format!("{p}ForeTwist")), rig.find(&format!("{p}Hand"))) else { return };
    if w <= 0.001 || a >= g.len() || b >= g.len() || c >= g.len() {
        return;
    }
    let mirror = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let to_rig = mirror * model.inverse();
    let t = to_rig.transform_point3(target);
    let pole = to_rig.transform_vector3(pole).normalize_or(Vec3::NEG_Y);
    let pa = g[a].w_axis.truncate();
    let pb = g[b].w_axis.truncate();
    let pc = g[c].w_axis.truncate();
    let (la, lb) = ((pb - pa).length(), (pc - pb).length());
    if la < 1e-3 || lb < 1e-3 {
        return;
    }
    // blend the target from the current hand
    let t = pc.lerp(t, w.clamp(0.0, 1.0));
    let dvec = t - pa;
    let d = dvec.length().clamp((la - lb).abs() + 1e-3, la + lb - 1e-3);
    let dir = dvec.normalize_or(Vec3::NEG_Y);
    let cos_a = ((la * la + d * d - lb * lb) / (2.0 * la * d)).clamp(-1.0, 1.0);
    let sin_a = (1.0 - cos_a * cos_a).sqrt();
    let pdir = (pole - dir * pole.dot(dir)).normalize_or((pb - pa - dir * (pb - pa).dot(dir)).normalize_or(Vec3::Y));
    let pb2 = pa + dir * cos_a * la + pdir * sin_a * la;
    let pc2 = pa + dir * d;
    let under = |k: usize, j: usize| {
        let mut i = Some(k);
        let mut n = 0;
        while let Some(x) = i {
            if x == j {
                return true;
            }
            n += 1;
            if n > 64 {
                break;
            }
            i = rig.bones.get(x).and_then(|bb| bb.parent);
        }
        false
    };
    let rot_about = |g: &mut [Mat4], root: usize, pivot: Vec3, q: Quat| {
        let m = Mat4::from_translation(pivot) * Mat4::from_quat(q) * Mat4::from_translation(-pivot);
        for k in 0..g.len() {
            if under(k, root) {
                g[k] = m * g[k];
            }
        }
    };
    let q1 = Quat::from_rotation_arc((pb - pa).normalize_or(Vec3::Y), (pb2 - pa).normalize_or(Vec3::Y));
    rot_about(g, a, pa, q1);
    let pb_n = g[b].w_axis.truncate();
    let pc_n = g[c].w_axis.truncate();
    let q2 = Quat::from_rotation_arc((pc_n - pb_n).normalize_or(Vec3::Y), (pc2 - pb_n).normalize_or(Vec3::Y));
    rot_about(g, b, pb_n, q2);
}

/// Ball instance (call where bowl161_instances is added).
pub(super) fn hoop171_instances() -> Vec<sr_render::EntityInstance<'static>> {
    if !on() || !playing() {
        return Vec::new();
    }
    ST.with(|s| {
        let st = s.borrow();
        match (st.gpu, st.ball_xf) {
            (Some(gpu), Some(m)) => {
                let mut v = vec![sr_render::EntityInstance { model: &gpu.model, transform: m, palette: None, paint: [1.0; 3] }];
                if let Some(a) = gpu.arcs.as_ref() {
                    v.push(sr_render::EntityInstance { model: a, transform: Mat4::from_translation(centre()), palette: None, paint: [1.0; 3] });
                }
                if let (Some(sm), Some((hoop, t))) = (gpu.strand.as_ref(), st.swish172) {
                    for x in hoop172::swish_xf(hoop, t, 0.0) {
                        v.push(sr_render::EntityInstance { model: sm, transform: x, palette: None, paint: [1.0; 3] });
                    }
                }
                v
            }
            _ => Vec::new(),
        }
    })
}

/// HUD: scorebug + meter during a game, the court prompt outside one.
pub(super) fn hoop171_hud(h: &mut crate::mission::hud::MissionHud) {
    if !on() {
        return;
    }
    if hoop174_team::hud174(h) {
        if let Some(m) = hoop174_look::look174_menu() {
            h.end = None; // look174: the mode menu in the broadcast style
            h.prompt = None;
            h.look174 = Some(m);
        }
        return; // team174: mode menu / 3v3 fallback HUD (look174's package wins when it is on)
    }
    ST.with(|s| {
        let st = s.borrow();
        if let Some(lv) = st.view.as_ref().and(hoop174_look::look174_hud()) {
            // look174: broadcast HUD package replaces the scorebug / meter / call-outs / end screen
            h.objective = None;
            h.objective_rich = None;
            h.help = None;
            h.help_rich = None;
            h.help_alpha = None;
            h.look174 = Some(lv); // control chips are drawn by the look174 HUD
        } else if let Some(v) = st.view.clone() {
            h.objective = None;
            h.objective_rich = None;
            h.help = None;
            h.help_rich = None;
            h.help_alpha = None;
            let g = st.game.as_ref();
            if g.is_some_and(|g| g.over.is_some()) {
                let g = g.unwrap();
                if let Some(v) = g.v1.as_ref() {
                    // hoop172
                    let head = if g.points > v.cpu { "YOU WIN" } else if g.points < v.cpu { "CPU WINS" } else { "TIE GAME" };
                    h.end = Some((head.into(), format!("YOU {} - {} CPU", g.points, v.cpu), vec![format!("FG {}/{}   3PT {}      CPU FG {}/{}", g.makes, g.shots, g.threes, v.cpu_makes, v.cpu_shots)], 1.0));
                } else {
                h.end = Some(("GAME OVER".into(), format!("{} points", g.points), vec![format!("FG {}/{}   3PT {}   best today {}", g.makes, g.shots, g.threes, st.best.max(g.points))], 1.0));
                }
            } else if g.is_some_and(|g| g.started < 6.0 && g.v1.is_some()) {
                h.prompt = Some("WASD move  SHIFT sprint  hold SPACE shoot  Q cross  F spin  C step-back   DEFENCE: SPACE contest/block  E steal   BACKSPACE quit".into());
            } else if g.is_some_and(|g| g.started < 6.0) {
                h.prompt = Some("WASD move  SHIFT sprint  hold SPACE / LMB shoot (release in the green)  Q crossover  E ball back  BACKSPACE quit".into());
            }
            h.hoop171 = Some(v);
        } else if st.near {
            h.prompt = Some(if hoop174_team::on174() { "Press E to play basketball".into() } else if hoop172::v1on() { "Press E to play basketball (1v1 vs CPU - first to 21)".into() } else { "Press E to play basketball (shootaround - first to 21)".into() });
        } else if let Some((m, _)) = st.note.as_ref() {
            h.help = Some(m.clone());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hoop171_launch_hits_the_rim_centre() {
        let p0 = rim(0) + out_dir(0) * 6.5 + Vec3::new(0.0, -1.0, 0.0);
        let v = launch(p0, rim(0), 52f32.to_radians()).unwrap();
        let mut b = Ball::new(p0);
        b.v = v;
        let mut hits = Hits::default();
        let mut made = false;
        for _ in 0..(240 * 3) {
            made |= b.step(1.0 / 240.0, &mut hits);
        }
        assert!(made, "perfect jump shot must go in (hits {hits:?})");
        assert_eq!(hits.rim, 0, "perfect = swish");
    }

    #[test]
    fn hoop171_short_shot_misses() {
        let p0 = rim(0) + out_dir(0) * 6.5 + Vec3::new(0.0, -1.0, 0.0);
        let t = rim(0) + out_dir(0) * 0.7;
        let v = launch(p0, t, 52f32.to_radians()).unwrap();
        let mut b = Ball::new(p0);
        b.v = v;
        let mut hits = Hits::default();
        let mut made = false;
        for _ in 0..(240 * 3) {
            made |= b.step(1.0 / 240.0, &mut hits);
        }
        assert!(!made, "0.7 m short must miss");
        assert!(hits.rim > 0 || hits.floor > 0);
    }

    #[test]
    fn hoop171_floor_bounce() {
        let mut b = Ball::new(Vec3::new(-262.0, FLOOR + 1.8 + BALL_R, 5.5));
        let mut hits = Hits::default();
        let mut top = 0.0f32;
        let mut bounced = false;
        for _ in 0..(240 * 2) {
            b.step(1.0 / 240.0, &mut hits);
            if hits.floor > 0 {
                bounced = true;
            }
            if bounced {
                top = top.max(b.p.y - FLOOR - BALL_R);
            }
        }
        assert!(top > 1.1 && top < 1.45, "bounce from 1.8 m = {top:.2} (FIBA 1.2-1.4)");
    }

    /// Research: are there basketball / ball clips in the SR2 anims (SR2 install outside the project folder)?
    #[test]
    #[ignore]
    fn hoop171_sr2_anim_names() {
        let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { eprintln!("HOOP171 no SR2 install"); return };
        let mut n = 0;
        for f in ["anims.vpp_pc", "anims_2.vpp_pc"] {
            let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join(f)) else { continue };
            for e in &v.entries {
                n += 1;
                let l = e.name.to_ascii_lowercase();
                if ["bball", "basket", "hoop", "dribb", "dunk", "layup", "ball", "shoot_", "catch", "throw", "pass"].iter().any(|k| l.contains(k)) {
                    println!("HOOP171 SR2 {f} {}", e.name);
                }
            }
        }
        println!("HOOP171 SR2 anim entries {n}");
    }
}
