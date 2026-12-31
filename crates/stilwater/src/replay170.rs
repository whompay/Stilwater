// SPDX-License-Identifier: Apache-2.0
//! dir170 (SR1_ISSUES #309, USER s170): replay recorder + Replay Editor ("Rockstar Editor" style).
//! Design: docs/agent_notes/dir170.md. Records what the game DREW each frame (the EntityInstance list = every character /
//! car / prop with its final bone palette, the scene lighting incl. local lights, the particle cards and the game camera),
//! so a clip re-renders from ANY camera without re-simulating physics / AI / anim. The static city streams as usual.
//!
//! Keys (SR1, not in menus). Nothing runs until one is pressed; STILWATER_REPLAY170=0 = keys and hooks dead.
//!   F9        start / stop recording (max STILWATER_REPLAY170_MAX s, default 120) -> replays/clip_<unix>.srr next to the exe
//!   Shift+F9  replay BUFFER on / off (keeps the last STILWATER_REPLAY170_SECS s, default 60); F9 while on = save it as a clip
//!   F7        Replay Editor on the last clip (or the newest replays/*.srr); F7 / Esc = back to the game
//! Editor: Space play/pause, Left/Right -/+1 s (Shift 5 s, Ctrl 1 frame), Home/End, Up/Down speed (x0.05 .. x4, reverse),
//!   1 GAME cam, 2 FREE, 3 ORBIT, 4 FOLLOW, 5 TRIPOD, 6 SHOT (keyframes); Z / C prev / next target;
//!   WASD + E/Q (Shift fast, Alt slow) + mouse (Tab = capture) move the camera / orbit; wheel or [ ] FOV;
//!   K add keyframe, Delete remove nearest, PgUp / PgDn jump to keys; F depth of field, L letterbox, H hide editor UI,
//!   T / G time of day, R recorded lighting; I / O export in / out mark; X export (jpg frames + mp4 if ffmpeg is on PATH);
//!   F6 = load the next older clip file (replays/, newest first). Clip files (v2) carry their meshes: they reload in a later
//!   game session too (textures by name from the game's cache).
use glam::{Mat4, Quat, Vec3};
use sr_render::{EntityDraw, EntityInstance, EntityShade, FlyCamera, GpuModel, Lighting, ModelBlob170, ParticleCard};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;
use winit::keyboard::KeyCode;

const MAGIC: &[u8; 4] = b"SRRP";
const VERSION: u32 = 2; // v2: + mesh section (clips reload with characters / cars in another session)
const GAME_SR1: u32 = 1;

pub fn enabled() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_REPLAY170").map_or(true, |v| v.trim() != "0"))
}
fn envf(k: &str, d: f32) -> f32 { std::env::var(k).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d) }

// ------------------------------------------------------------------ clip data

#[derive(Clone)]
struct RInst { uid: u64, xf: [f32; 12], paint: [f32; 3], pal0: u32, nb: u16, sc: [f32; 2] }

#[derive(Clone)]
struct Frame {
    t: f32,
    cam: [f32; 6], // pos xyz, yaw, pitch, fov
    hour: f32,
    light: Lighting,
    inst: Vec<RInst>,
    pal: Vec<[i16; 12]>,
    cards: Vec<ParticleCard>,
}

impl Frame {
    fn bytes(&self) -> usize {
        std::mem::size_of::<Frame>() + self.inst.len() * std::mem::size_of::<RInst>() + self.pal.len() * 24
            + self.cards.iter().map(|c| std::mem::size_of::<ParticleCard>() + c.texture.as_ref().map_or(0, |s| s.len())).sum::<usize>()
    }
}

pub struct Clip {
    hz: f32,
    frames: VecDeque<Frame>,
    models: HashMap<u64, Arc<GpuModel>>,
    nonce: u64,
    pub name: String,
    missing: usize, // instances whose model could not be resolved (load from another session)
    audio: Option<Arc<Audio171>>, // main171 REPLAY171: recorded sound (3 stems + cue events)
}

impl Clip {
    fn new(hz: f32) -> Self { Self { hz, frames: VecDeque::new(), models: HashMap::new(), nonce: session_nonce(), name: String::new(), missing: 0, audio: None } }
    fn t0(&self) -> f32 { self.frames.front().map_or(0.0, |f| f.t) }
    fn t1(&self) -> f32 { self.frames.back().map_or(0.0, |f| f.t) }
    fn len_s(&self) -> f32 { self.t1() - self.t0() }
    fn bytes(&self) -> usize { self.frames.iter().map(Frame::bytes).sum() }
    fn prune_models(&mut self) {
        let used: HashSet<u64> = self.frames.iter().flat_map(|f| f.inst.iter().map(|i| i.uid)).collect();
        self.models.retain(|u, _| used.contains(u));
    }
    /// (a, b, alpha) around clip time t.
    fn span(&self, t: f32) -> Option<(usize, usize, f32)> {
        let n = self.frames.len();
        if n == 0 { return None; }
        let i = self.frames.partition_point(|f| f.t <= t);
        if i == 0 { return Some((0, 0, 0.0)); }
        if i >= n { return Some((n - 1, n - 1, 0.0)); }
        let (a, b) = (&self.frames[i - 1], &self.frames[i]);
        let d = (b.t - a.t).max(1e-6);
        Some((i - 1, i, ((t - a.t) / d).clamp(0.0, 1.0)))
    }
}

fn session_nonce() -> u64 {
    static N: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *N.get_or_init(|| {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
        (t ^ ((std::process::id() as u64) << 32)) | 1
    })
}

/// dir170: GPU model handles of the last 8 clips of this session (their files reload with characters / cars).
static KEEP: Mutex<Vec<HashMap<u64, Arc<GpuModel>>>> = Mutex::new(Vec::new());
/// dir170: clips waiting for their mesh readback + file write (render_frame has the renderer).
static PENDING_SAVE: Mutex<Vec<(Arc<Clip>, std::path::PathBuf)>> = Mutex::new(Vec::new());

fn process_saves(renderer: &sr_render::Renderer) {
    let jobs: Vec<_> = std::mem::take(&mut *PENDING_SAVE.lock().unwrap_or_else(|e| e.into_inner()));
    for (clip, path) in jobs {
        let t = Instant::now();
        let mesh = std::env::var("STILWATER_REPLAY170_MESH").map_or(true, |v| v.trim() != "0");
        let (uids, models): (Vec<u64>, Vec<&GpuModel>) = if mesh { clip.models.iter().map(|(u, m)| (*u, m.as_ref())).unzip() } else { (Vec::new(), Vec::new()) };
        let blobs: Vec<(u64, ModelBlob170)> = uids.into_iter().zip(renderer.read_models170(&models)).filter_map(|(u, b)| Some((u, b?))).collect();
        let rb_ms = t.elapsed().as_secs_f64() * 1000.0;
        let nmod = clip.models.len();
        std::thread::spawn(move || {
            let t = Instant::now();
            match save_clip(&clip, &path, &blobs) {
                Ok(b) => log::info!("replay170: saved {} ({:.1} MB on disk, {} of {} meshes, mesh readback {rb_ms:.0} ms on the main thread, write {:.0} ms)", path.display(), b as f64 / 1048576.0, blobs.len(), nmod, t.elapsed().as_secs_f64() * 1000.0),
                Err(e) => log::error!("replay170: save {}: {e:#}", path.display()),
            }
        });
    }
}

/// dir170: short HUD note after a clip is saved.
static NOTE: Mutex<Option<(Instant, String)>> = Mutex::new(None);
static NOTE_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// uid -> share, for reloading a clip file in the same game session.
static SHARES: Mutex<Option<HashMap<u64, Weak<GpuModel>>>> = Mutex::new(None);

fn quant(pal: &[Mat4], out: &mut Vec<[i16; 12]>) -> [f32; 2] {
    let (mut r, mut t) = (1e-6f32, 1e-6f32);
    for m in pal {
        for c in [m.x_axis, m.y_axis, m.z_axis] { r = r.max(c.x.abs()).max(c.y.abs()).max(c.z.abs()); }
        t = t.max(m.w_axis.x.abs()).max(m.w_axis.y.abs()).max(m.w_axis.z.abs());
    }
    let (kr, kt) = (32767.0 / r, 32767.0 / t);
    for m in pal {
        let q = |v: f32, k: f32| (v * k).round().clamp(-32767.0, 32767.0) as i16;
        out.push([q(m.x_axis.x, kr), q(m.x_axis.y, kr), q(m.x_axis.z, kr), q(m.y_axis.x, kr), q(m.y_axis.y, kr), q(m.y_axis.z, kr),
                  q(m.z_axis.x, kr), q(m.z_axis.y, kr), q(m.z_axis.z, kr), q(m.w_axis.x, kt), q(m.w_axis.y, kt), q(m.w_axis.z, kt)]);
    }
    [r, t]
}

fn dequant(q: &[i16; 12], sc: [f32; 2]) -> Mat4 {
    let (kr, kt) = (sc[0] / 32767.0, sc[1] / 32767.0);
    let f = |i: usize, k: f32| q[i] as f32 * k;
    Mat4::from_cols_array(&[f(0, kr), f(1, kr), f(2, kr), 0.0, f(3, kr), f(4, kr), f(5, kr), 0.0, f(6, kr), f(7, kr), f(8, kr), 0.0, f(9, kt), f(10, kt), f(11, kt), 1.0])
}

fn xf12(m: &Mat4) -> [f32; 12] {
    [m.x_axis.x, m.x_axis.y, m.x_axis.z, m.y_axis.x, m.y_axis.y, m.y_axis.z, m.z_axis.x, m.z_axis.y, m.z_axis.z, m.w_axis.x, m.w_axis.y, m.w_axis.z]
}
fn mat12(a: &[f32; 12]) -> Mat4 {
    Mat4::from_cols_array(&[a[0], a[1], a[2], 0.0, a[3], a[4], a[5], 0.0, a[6], a[7], a[8], 0.0, a[9], a[10], a[11], 1.0])
}

// ------------------------------------------------------------------ recorder

struct Rec {
    clip: Clip,
    ring: bool,
    acc: f32,
    t: f32,
    max_s: f32,
    started: Instant,
    ms_sum: f64,
    ms_max: f64,
    n: u32,
    log_t: f32,
    prune_t: f32,
    amarks: VecDeque<(f32, u64)>, // main171: (clip t, mixer frame) per recorded frame
}

// ------------------------------------------------------------------ editor

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode { Game, Free, Orbit, Follow, Tripod, Shot }
const MODE_NAMES: [&str; 6] = ["GAME", "FREE", "ORBIT", "FOLLOW", "TRIPOD", "SHOT"];
fn mode_ix(m: Mode) -> usize { match m { Mode::Game => 0, Mode::Free => 1, Mode::Orbit => 2, Mode::Follow => 3, Mode::Tripod => 4, Mode::Shot => 5 } }

#[derive(Clone, Copy, Debug)]
struct Key { t: f32, pos: Vec3, yaw: f32, pitch: f32, fov: f32 }

const SPEEDS: [f32; 11] = [-2.0, -1.0, -0.25, 0.05, 0.1, 0.25, 0.5, 1.0, 1.5, 2.0, 4.0];

type ExportMsg = Option<(u32, u32, u32, Vec<u8>)>;

struct Export {
    dir: std::path::PathBuf,
    t_in: f32,
    fps: f32,
    n: u32,
    k: u32,
    tx: Option<std::sync::mpsc::SyncSender<ExportMsg>>,
    worker: Option<std::thread::JoinHandle<String>>,
    started: Instant,
}

struct Ed {
    clip: Arc<Clip>,
    t: f32,
    playing: bool,
    speed_i: usize,
    mode: Mode,
    free: FlyCamera,
    cur: FlyCamera,          // camera used last frame (any mode)
    orbit: (f32, f32, f32),  // yaw, pitch, dist
    follow: (f32, f32, f32), // yaw offset, height, dist
    tripod: Vec3,
    target: Option<(u64, u16)>,
    tgt_fwd: Vec3,
    keys: Vec<Key>,
    fov: f32,
    dof: bool,
    letterbox: bool,
    ui: bool,
    tod: Option<f32>,
    held: HashSet<KeyCode>,
    msg: (String, f32),
    mark_in: Option<f32>,
    mark_out: Option<f32>,
    export: Option<Export>,
    capture: Option<(String, bool)>, // QA shot: (path, with UI)
    saved_hour: f32,
    saved_post: Option<sr_render::PostSettings>,
    play_ms: (f64, f64, u32),
    v2: Ed171, // main171 REPLAY171: audio playback + pad
}

struct St {
    rec: Option<Rec>,
    last: Option<Arc<Clip>>,
    ed: Option<Ed>,
    shift: bool,
    ctrl: bool,
    want_edit: Option<i32>, // -1 = open on the last clip (else the newest file), n >= 0 = the nth newest clip file
    file_i: i32,
    title: Option<String>,
    restore_hour: Option<f32>,
    qa: Option<Qa>,
    clock: f32,
    hour_now: f32,
}

static ST: Mutex<Option<St>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut St) -> R) -> Option<R> {
    if !enabled() { return None; }
    let mut g = ST.lock().unwrap_or_else(|e| e.into_inner());
    let s = g.get_or_insert_with(|| St { rec: None, last: None, ed: None, shift: false, ctrl: false, want_edit: None, file_i: 0, title: None, restore_hour: None, qa: Qa::from_env(), clock: 0.0, hour_now: 12.0 });
    Some(f(s))
}

static SAVE_FLAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static EDITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RECORDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The editor is open (world frozen, keys / mouse go to the editor).
pub fn editing() -> bool { EDITING.load(std::sync::atomic::Ordering::Relaxed) }
/// World freeze while the editor is open (OR-ed into the pause28 `paused`).
pub fn freeze() -> bool { editing() }

fn replays_dir() -> std::path::PathBuf {
    std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("replays"))).unwrap_or_else(|| "replays".into())
}
fn unix() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

fn start_rec(s: &mut St, ring: bool) {
    let hz = envf("STILWATER_REPLAY170_HZ", 30.0).clamp(5.0, 60.0);
    let max_s = if ring { envf("STILWATER_REPLAY170_SECS", 60.0) } else { envf("STILWATER_REPLAY170_MAX", 120.0) }.clamp(2.0, 600.0);
    s.rec = Some(Rec { clip: Clip::new(hz), ring, acc: 1.0, t: 0.0, max_s, started: Instant::now(), ms_sum: 0.0, ms_max: 0.0, n: 0, log_t: 0.0, prune_t: 0.0, amarks: VecDeque::new() });
    sr_render::replay170::set_tap(true);
    if audio171_on() { stilwater_audio::tap171_start(max_s + 5.0); } // main171 REPLAY171: sound tap
    RECORDING.store(true, std::sync::atomic::Ordering::Relaxed);
    log::info!("replay170: {} started ({hz} Hz, max {max_s} s)", if ring { "replay BUFFER" } else { "RECORDING" });
    s.title = Some(format!("Stilwater - {} (F9 = {})", if ring { "REPLAY BUFFER ON" } else { "REC" }, if ring { "save the last seconds" } else { "stop" }));
}

/// Stop / save: the recorded frames become `last` and are written to replays/ (worker thread).
fn finish_rec(s: &mut St, keep_ring: bool) {
    let Some(mut r) = s.rec.take() else { return };
    let ring = r.ring;
    r.clip.prune_models();
    if audio171_on() && r.clip.frames.len() >= 2 { r.clip.audio = build_audio171(&r.amarks); } // main171
    let n = r.clip.frames.len();
    if n < 2 {
        log::warn!("replay170: clip too short ({n} frames), nothing saved");
    } else {
        let secs = r.clip.len_s();
        let path = replays_dir().join(format!("clip_{}.srr", unix()));
        r.clip.name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mb = r.clip.bytes() as f64 / 1048576.0;
        log::info!("replay170: clip {} {:.1} s, {} frames, {} models, {:.1} MB in memory ({:.2} MB per recorded s), record cost avg {:.3} ms max {:.3} ms over {} samples",
            r.clip.name, secs, n, r.clip.models.len(), mb, mb / secs.max(0.01) as f64, r.ms_sum / r.n.max(1) as f64, r.ms_max, r.n);
        let clip = Arc::new(std::mem::replace(&mut r.clip, Clip::new(1.0)));
        {
            let mut g = SHARES.lock().unwrap_or_else(|e| e.into_inner());
            let m = g.get_or_insert_with(HashMap::new);
            m.retain(|_, w| w.strong_count() > 0);
            for (u, a) in &clip.models { m.insert(*u, Arc::downgrade(a)); }
        }
        { let mut k = KEEP.lock().unwrap_or_else(|e| e.into_inner()); k.push(clip.models.clone()); if k.len() > 8 { k.remove(0); } }
        *NOTE.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), format!("CLIP SAVED  {} ({secs:.1} s)   F7 = Replay Editor", clip.name)));
        NOTE_ON.store(true, std::sync::atomic::Ordering::Relaxed);
        PENDING_SAVE.lock().unwrap_or_else(|e| e.into_inner()).push((clip.clone(), path));
        SAVE_FLAG.store(true, std::sync::atomic::Ordering::Relaxed);
        s.title = Some(format!("Stilwater - clip saved {} ({secs:.1} s) - F7 = Replay Editor", clip.name));
        s.last = Some(clip);
    }
    if ring && keep_ring {
        start_rec(s, true);
    } else {
        sr_render::replay170::set_tap(false);
        stilwater_audio::tap171_stop(); // main171
        RECORDING.store(false, std::sync::atomic::Ordering::Relaxed);
        if n < 2 { s.title = Some("Stilwater".into()); }
    }
}

/// Keyboard (all key events, before the director / game). true = eaten.
pub fn key(code: KeyCode, pressed: bool, repeat: bool) -> bool {
    with(|s| {
        match code {
            KeyCode::ShiftLeft | KeyCode::ShiftRight => s.shift = pressed,
            KeyCode::ControlLeft | KeyCode::ControlRight => s.ctrl = pressed,
            _ => {}
        }
        if s.ed.is_none() {
            if !pressed || repeat { return false; }
            match code {
                KeyCode::F9 if s.shift => {
                    if s.rec.as_ref().is_some_and(|r| r.ring) { finish_rec(s, false); s.title = Some("Stilwater".into()); log::info!("replay170: replay buffer OFF"); }
                    else { finish_rec(s, false); start_rec(s, true); }
                    true
                }
                KeyCode::F9 => { match s.rec.as_ref().map(|r| r.ring) { Some(ring) => finish_rec(s, ring), None => start_rec(s, false) } true }
                KeyCode::F7 => { s.want_edit = Some(-1); s.file_i = 0; true }
                _ => false,
            }
        } else {
            if code == KeyCode::Tab { return false; } // the app's mouse capture toggle
            let (shift, ctrl) = (s.shift, s.ctrl);
            let Some(ed) = s.ed.as_mut() else { return false };
            if pressed { ed.held.insert(code); } else { ed.held.remove(&code); }
            if !pressed { return true; }
            if repeat && !matches!(code, KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::BracketLeft | KeyCode::BracketRight) { return true; }
            match code {
                KeyCode::Escape | KeyCode::F7 => close_editor(s),
                KeyCode::F6 => { s.file_i += 1; s.want_edit = Some(s.file_i - 1); }
                KeyCode::F9 => ed.msg = ("recording is off while the editor is open (F7 = back to the game)".into(), 3.0),
                _ => ed_key(ed, code, shift, ctrl),
            }
            true
        }
    }).unwrap_or(false)
}

fn ed_key(ed: &mut Ed, code: KeyCode, shift: bool, ctrl: bool) {
    let dt1 = 1.0 / ed.clip.hz.max(1.0);
    let (t0, t1) = (ed.clip.t0(), ed.clip.t1());
    match code {
        KeyCode::Space => { if !ed.playing && ed.t >= t1 - 1e-3 && SPEEDS[ed.speed_i] > 0.0 { ed.t = t0; } ed.playing = !ed.playing; }
        KeyCode::ArrowLeft => { ed.t = (ed.t - if ctrl { dt1 } else if shift { 5.0 } else { 1.0 }).max(t0); }
        KeyCode::ArrowRight => { ed.t = (ed.t + if ctrl { dt1 } else if shift { 5.0 } else { 1.0 }).min(t1); }
        KeyCode::Home => ed.t = t0,
        KeyCode::End => ed.t = t1,
        KeyCode::ArrowUp => ed.speed_i = (ed.speed_i + 1).min(SPEEDS.len() - 1),
        KeyCode::ArrowDown => ed.speed_i = ed.speed_i.saturating_sub(1),
        KeyCode::Digit1 => set_mode(ed, Mode::Game),
        KeyCode::Digit2 => set_mode(ed, Mode::Free),
        KeyCode::Digit3 => set_mode(ed, Mode::Orbit),
        KeyCode::Digit4 => set_mode(ed, Mode::Follow),
        KeyCode::Digit5 => set_mode(ed, Mode::Tripod),
        KeyCode::Digit6 => { if ed.keys.is_empty() { ed.msg = ("no keyframes yet: K adds one at the playhead".into(), 3.0); } else { set_mode(ed, Mode::Shot); } }
        KeyCode::KeyZ => cycle_target(ed, -1),
        KeyCode::KeyC => cycle_target(ed, 1),
        KeyCode::KeyK => { let (c, t) = (ed.cur, ed.t); add_key(ed, t, c.pos, c.yaw_deg, c.pitch_deg, c.fov_y_deg); }
        KeyCode::Delete | KeyCode::Backspace => {
            let t = ed.t;
            if let Some(i) = ed.keys.iter().enumerate().min_by(|a, b| (a.1.t - t).abs().total_cmp(&(b.1.t - t).abs())).map(|x| x.0) {
                let k = ed.keys.remove(i);
                ed.msg = (format!("keyframe at {:.2} s removed ({} left)", k.t - t0, ed.keys.len()), 2.0);
                if ed.keys.is_empty() && ed.mode == Mode::Shot { set_mode(ed, Mode::Free); }
            }
        }
        KeyCode::PageUp => { if let Some(k) = ed.keys.iter().rev().find(|k| k.t < ed.t - 1e-3) { ed.t = k.t; } }
        KeyCode::PageDown => { if let Some(k) = ed.keys.iter().find(|k| k.t > ed.t + 1e-3) { ed.t = k.t; } }
        KeyCode::BracketLeft => ed.fov = (ed.fov - 2.0).clamp(10.0, 120.0),
        KeyCode::BracketRight => ed.fov = (ed.fov + 2.0).clamp(10.0, 120.0),
        KeyCode::KeyF => { ed.dof = !ed.dof; ed.msg = (format!("depth of field {}", if ed.dof { "ON (focus = target)" } else { "OFF" }), 2.0); }
        KeyCode::KeyL => ed.letterbox = !ed.letterbox,
        KeyCode::KeyH => ed.ui = !ed.ui,
        KeyCode::KeyR => { ed.tod = None; ed.msg = ("recorded lighting".into(), 2.0); }
        KeyCode::KeyI => { ed.mark_in = Some(ed.t); ed.msg = (format!("export IN {:.2} s", ed.t - t0), 2.0); }
        KeyCode::KeyO => { ed.mark_out = Some(ed.t); ed.msg = (format!("export OUT {:.2} s", ed.t - t0), 2.0); }
        KeyCode::KeyX => {
            if let Some(mut e) = ed.export.take() { finish_export(&mut e); ed.msg = ("export stopped".into(), 3.0); }
            else { let a = ed.mark_in.unwrap_or(t0); let b = ed.mark_out.filter(|b| *b > a).unwrap_or(t1); start_export(ed, a, b - a, envf("STILWATER_REPLAY170_FPS", 30.0)); }
        }
        KeyCode::KeyM if v2_on() => audio_mode171(ed), // main171
        _ => {}
    }
}

fn set_mode(ed: &mut Ed, m: Mode) {
    let c = ed.cur;
    match m {
        Mode::Free => { ed.free = c; ed.free.speed = ed.free.speed.max(4.0); }
        Mode::Tripod => ed.tripod = c.pos,
        Mode::Orbit => {
            if let Some(p) = target_point(ed, ed.t) {
                let d = c.pos - p;
                let dist = d.length().clamp(1.0, 200.0);
                ed.orbit = (d.x.atan2(d.z).to_degrees(), (d.y / dist).clamp(-1.0, 1.0).asin().to_degrees().clamp(-80.0, 80.0), dist);
            }
        }
        _ => {}
    }
    if m != Mode::Game && m != Mode::Shot { ed.fov = c.fov_y_deg; }
    ed.mode = m;
    ed.msg = (format!("camera {}", MODE_NAMES[mode_ix(m)]), 1.5);
}

fn add_key(ed: &mut Ed, t: f32, pos: Vec3, yaw: f32, pitch: f32, fov: f32) {
    ed.keys.retain(|k| (k.t - t).abs() > 1e-3);
    ed.keys.push(Key { t, pos, yaw, pitch, fov });
    ed.keys.sort_by(|a, b| a.t.total_cmp(&b.t));
    let i = ed.keys.iter().position(|k| k.t == t).unwrap_or(0) + 1;
    ed.msg = (format!("keyframe {i} at {:.2} s ({} keys, 6 = play the shot)", t - ed.clip.t0(), ed.keys.len()), 2.5);
}

/// Mouse motion while the editor is open (captured).
pub fn mouse(dx: f32, dy: f32, sens: f32, invert: bool) {
    with(|s| if let Some(ed) = s.ed.as_mut() {
        let k = 0.12 * sens;
        let dy = dy * if invert { -1.0 } else { 1.0 };
        match ed.mode {
            Mode::Free => ed.free.rotate(-dx * k, -dy * k),
            Mode::Orbit => { ed.orbit.0 -= dx * k; ed.orbit.1 = (ed.orbit.1 + dy * k).clamp(-80.0, 80.0); }
            Mode::Follow => { ed.follow.0 -= dx * k; ed.follow.1 = (ed.follow.1 + dy * k * 0.05).clamp(-2.0, 20.0); }
            _ => {}
        }
    });
}
/// Mouse wheel while the editor is open = FOV.
pub fn wheel(steps: f32) { with(|s| if let Some(ed) = s.ed.as_mut() { ed.fov = (ed.fov - steps * 3.0).clamp(10.0, 120.0); }); }

/// HUD hook: true while recording or right after a save (the HUD then calls [`rec_quads`]).
pub fn hud_on() -> bool { RECORDING.load(std::sync::atomic::Ordering::Relaxed) || NOTE_ON.load(std::sync::atomic::Ordering::Relaxed) }

/// HUD: red REC marker + seconds (top right) while recording / buffering, 'clip saved' note for 5 s after a save.
pub fn rec_quads(hud: &sr_ui::Hud, w: u32, h: u32, out: &mut Vec<sr_ui::UiQuad>) {
    let Some(f) = hud.font_debug.as_ref().or(hud.font_big.as_ref()) else { return };
    let (wf, hf) = (w as f32, h as f32);
    let px = (14.0 * hf / 540.0).clamp(11.0, 30.0);
    let rec = with(|s| s.rec.as_ref().map(|r| (r.ring, r.clip.len_s(), r.max_s))).flatten();
    let mut y = px * 0.8;
    if let Some((ring, secs, max_s)) = rec {
        let blink = (unix_ms() / 500) % 2 == 0;
        let txt = if ring { format!("REPLAY BUFFER  {:.0} / {:.0} s   F9 = save", secs, max_s) } else { format!("REC  {:.1} s   F9 = stop", secs) };
        let tw = txt.len() as f32 * px * 0.62;
        let x = wf - tw - px * 1.2;
        out.push(sr_ui::UiQuad::solid(x - px * 1.6, y - px * 0.3, tw + px * 2.4, px * 1.6, [0.0, 0.0, 0.0, 0.5]));
        if blink || ring { out.push(sr_ui::UiQuad::solid(x - px * 1.2, y + px * 0.1, px * 0.8, px * 0.8, if ring { [1.0, 0.6, 0.1, 1.0] } else { [0.95, 0.1, 0.1, 1.0] })); }
        sr_ui::text(out, f, &txt, wf - px * 0.6, y, px, [1.0, 1.0, 1.0, 1.0], sr_ui::Align::Right);
        y += px * 1.9;
    }
    let mut g = NOTE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((t, m)) = g.as_ref() {
        if t.elapsed().as_secs_f32() < 5.0 {
            let tw = m.len() as f32 * px * 0.62;
            let x = wf - tw - px * 1.0;
            out.push(sr_ui::UiQuad::solid(x - px * 0.4, y - px * 0.3, tw + px * 0.8, px * 1.6, [0.0, 0.0, 0.0, 0.5]));
            sr_ui::text(out, f, m, wf - px * 0.6, y, px, [0.5, 1.0, 0.5, 1.0], sr_ui::Align::Right);
        } else { *g = None; NOTE_ON.store(false, std::sync::atomic::Ordering::Relaxed); }
    }
}
fn unix_ms() -> u128 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis()) }

/// Window title text when something changed.
pub fn take_title() -> Option<String> { with(|s| s.title.take()).flatten() }

fn open_editor(s: &mut St, clip: Arc<Clip>, game_cam: FlyCamera) {
    if s.rec.is_some() { finish_rec(s, false); }
    crate::director::off();
    let t0 = clip.t0();
    let target = clip.frames.front().and_then(|f| f.inst.iter().find(|i| i.nb > 0).map(|i| (i.uid, 0u16)));
    let cam = clip.frames.front().map_or(game_cam, |f| FlyCamera { pos: Vec3::new(f.cam[0], f.cam[1], f.cam[2]), yaw_deg: f.cam[3], pitch_deg: f.cam[4], fov_y_deg: f.cam[5], speed: 6.0 });
    log::info!("replay170: EDITOR open on {} ({:.1} s, {} frames, {} models{})", clip.name, clip.len_s(), clip.frames.len(), clip.models.len(),
        if clip.missing > 0 { format!(", {} instances without a model (clip from another session)", clip.missing) } else { String::new() });
    s.ed = Some(Ed {
        clip, t: t0, playing: false, speed_i: 7, mode: Mode::Game, free: cam, cur: cam, orbit: (0.0, 15.0, 6.0), follow: (0.0, 2.0, 7.0), tripod: cam.pos,
        target, tgt_fwd: Vec3::NEG_Z, keys: Vec::new(), fov: cam.fov_y_deg, dof: false, letterbox: false, ui: true, tod: None, held: HashSet::new(),
        msg: ("REPLAY EDITOR - Space play, 1-6 cameras, K keyframe, X export, F7 back".into(), 5.0), mark_in: None, mark_out: None, export: None, capture: None,
        saved_hour: s.hour_now, saved_post: None, play_ms: (0.0, 0.0, 0), v2: Ed171::default(),
    });
    if v2_on() { sr_render::replay170::set_export_size171(export_res171()); } // main171: fixed export / shot size
    EDITING.store(true, std::sync::atomic::Ordering::Relaxed);
    s.title = Some("Stilwater - REPLAY EDITOR (F7 / Esc = back to the game)".into());
}

fn close_editor(s: &mut St) {
    if let Some(ed) = s.ed.take() {
        if ed.play_ms.2 > 0 { log::info!("replay170: playback build cost avg {:.3} ms max {:.3} ms over {} frames", ed.play_ms.0 / ed.play_ms.2 as f64, ed.play_ms.1, ed.play_ms.2); }
        s.restore_hour = Some(ed.saved_hour);
        if ed.saved_post.is_some() { *POST_RESTORE.lock().unwrap_or_else(|e| e.into_inner()) = Some(ed.saved_post); }
        if let Some(mut e) = ed.export { finish_export(&mut e); }
    }
    sr_render::post64::set_cinematic(false);
    sr_render::replay170::set_export_size171(None); // main171
    EDITING.store(false, std::sync::atomic::Ordering::Relaxed);
    s.title = Some("Stilwater".into());
    log::info!("replay170: EDITOR closed");
}
static POST_RESTORE: Mutex<Option<Option<sr_render::PostSettings>>> = Mutex::new(None);

/// Once per frame (SR1 path) with the real frame time. Returns an hour for the app's clock (TOD override / restore).
pub fn frame(raw_dt: f32, game_cam: &FlyCamera, hour: f32, renderer: &mut sr_render::Renderer) -> Option<f32> {
    if !enabled() { return None; }
    with(|s| {
        s.hour_now = hour;
        let dt = raw_dt.clamp(0.0, 0.1);
        s.clock += dt;
        if s.rec.is_some() && s.want_edit.is_some() { finish_rec(s, false); } // F7 while recording: edit what was just recorded
        qa_step(s, game_cam, renderer);
        if let Some(which) = s.want_edit.take() {
            let n = which.max(0) as usize;
            let clip = if which < 0 { s.last.clone() } else { None }.or_else(|| match load_nth(n, renderer) { Ok(c) => Some(Arc::new(c)), Err(e) => { log::warn!("replay170: no clip to edit: {e:#}"); if n > 0 { s.file_i = 0; } None } });
            match clip {
                Some(c) => { if s.ed.is_some() { close_editor(s); s.restore_hour = None; } open_editor(s, c, *game_cam); }
                None => s.title = Some("Stilwater - no replay clip yet (F9 = record)".into()),
            }
        }
        let mut out = s.restore_hour.take();
        if let Some(ed) = s.ed.as_mut() {
            ed.msg.1 = (ed.msg.1 - dt).max(0.0);
            if ed.export.is_none() && ed.playing {
                ed.t += dt * SPEEDS[ed.speed_i];
                let (t0, t1) = (ed.clip.t0(), ed.clip.t1());
                if ed.t >= t1 || ed.t <= t0 { ed.t = ed.t.clamp(t0, t1); ed.playing = false; }
            }
            if v2_on() { pad_after171(ed, dt); audio_sync171(ed); } // main171: pad right stick / jog + editor sound
            // camera keys
            let held = &ed.held;
            let k = |c: KeyCode| held.contains(&c);
            let mut mv = Vec3::ZERO;
            if k(KeyCode::KeyW) { mv.z += 1.0; }
            if k(KeyCode::KeyS) { mv.z -= 1.0; }
            if k(KeyCode::KeyD) { mv.x += 1.0; }
            if k(KeyCode::KeyA) { mv.x -= 1.0; }
            if k(KeyCode::KeyE) { mv.y += 1.0; }
            if k(KeyCode::KeyQ) { mv.y -= 1.0; }
            let mut sp = 1.0;
            if k(KeyCode::ShiftLeft) || k(KeyCode::ShiftRight) { sp *= 5.0; }
            if k(KeyCode::AltLeft) || k(KeyCode::AltRight) { sp *= 0.2; }
            let (tod_up, tod_dn) = (k(KeyCode::KeyT), k(KeyCode::KeyG));
            if v2_on() { let p = ed.v2.pad; let m = Vec3::new(p[0], 0.0, p[1]); if mv == Vec3::ZERO && m.length() > 0.05 { sp *= m.length().min(1.0); mv = m; } } // main171: pad left stick = WASD
            if mv != Vec3::ZERO {
                match ed.mode {
                    Mode::Free => { let v = ed.free.speed * sp * dt; ed.free.translate_local(mv.normalize() * v); }
                    Mode::Tripod => { let mut c = ed.cur; c.translate_local(mv.normalize() * 6.0 * sp * dt); ed.tripod = c.pos; }
                    Mode::Orbit => { ed.orbit.0 += mv.x * 60.0 * sp * dt; ed.orbit.2 = (ed.orbit.2 * (1.0 - mv.z * sp * dt)).clamp(0.8, 300.0); ed.orbit.1 = (ed.orbit.1 + mv.y * 40.0 * sp * dt).clamp(-80.0, 80.0); }
                    Mode::Follow => { ed.follow.0 += mv.x * 60.0 * sp * dt; ed.follow.2 = (ed.follow.2 * (1.0 - mv.z * sp * dt)).clamp(1.0, 100.0); ed.follow.1 = (ed.follow.1 + mv.y * 3.0 * sp * dt).clamp(-2.0, 30.0); }
                    _ => {}
                }
            }
            if tod_up { let h = ed.tod.unwrap_or(hour) + 2.0 * dt; ed.tod = Some(h.rem_euclid(24.0)); }
            if tod_dn { let h = ed.tod.unwrap_or(hour) - 2.0 * dt; ed.tod = Some(h.rem_euclid(24.0)); }
            if let Some(h) = ed.tod { out = Some(h); } else if (hour - ed.saved_hour).abs() > 1e-3 { out = Some(ed.saved_hour); } // R / tod cleared: back to the clip's clock
        }
        out
    }).flatten()
}

/// The world streams around the replay camera while the editor is open.
pub fn stream_pos() -> Option<Vec3> {
    if !editing() { return None; }
    with(|s| s.ed.as_ref().map(|e| e.cur.pos)).flatten()
}

// ------------------------------------------------------------------ per-frame hook (record + playback)

type Items = Vec<(Arc<GpuModel>, Mat4, Option<(usize, usize)>, [f32; 3])>;

/// What the app draws this frame while the editor is open.
pub struct PlayBuf {
    pub cam: FlyCamera,
    /// true = the app renders this frame once more with Renderer::render_export170 and calls [`captured`].
    pub capture: bool,
    items: Items,
    pal: Vec<Mat4>,
}

impl PlayBuf {
    pub fn instances(&self) -> Vec<EntityInstance<'_>> {
        self.items.iter().map(|(m, x, p, paint)| EntityInstance { model: m.as_ref(), transform: *x, palette: p.map(|(a, n)| &self.pal[a..a + n]), paint: *paint }).collect()
    }
}

/// Right before the render: records `instances` (recording) or returns the clip frame to draw instead (editor open).
/// `sdt` = simulation dt (0 while paused: nothing recorded).
pub fn render_frame(instances: &[EntityInstance<'_>], cam: &FlyCamera, sdt: f32, renderer: &mut sr_render::Renderer, hud: &sr_ui::Hud) -> Option<PlayBuf> {
    if !enabled() { return None; }
    if let Some(p) = POST_RESTORE.lock().unwrap_or_else(|e| e.into_inner()).take().flatten() { renderer.set_post(p); }
    if RECORDING.load(std::sync::atomic::Ordering::Relaxed) && sdt > 0.0 {
        let light = renderer.lighting;
        with(|s| {
            let hour = s.hour_now;
            let full = if let Some(r) = s.rec.as_mut() { record(r, instances, cam, hour, &light, sdt); !r.ring && r.t >= r.max_s } else { false };
            if full { log::info!("replay170: max clip length reached"); finish_rec(s, false); }
        });
    }
    if SAVE_FLAG.swap(false, std::sync::atomic::Ordering::Relaxed) { process_saves(renderer); }
    if !editing() { return None; }
    with(|s| {
        let ed = s.ed.as_mut()?;
        let t_build = Instant::now();
        let mut exporting = false;
        if let Some(e) = ed.export.as_ref() {
            ed.t = (e.t_in + e.k as f32 / e.fps).min(ed.clip.t1());
            exporting = true;
        }
        let t_now = ed.t;
        let (items, pal, tgt) = build(ed, t_now);
        let cam = camera(ed, tgt);
        ed.cur = cam;
        // lighting: recorded (exact look), or the app's TOD-override lighting with the recorded local lights
        if let Some((a, b, al)) = ed.clip.span(ed.t) {
            let src = if al < 0.5 { &ed.clip.frames[a] } else { &ed.clip.frames[b] };
            if ed.tod.is_none() {
                renderer.lighting = src.light;
            } else {
                renderer.lighting.local_lights = src.light.local_lights;
                renderer.lighting.local_spots = src.light.local_spots;
                renderer.lighting.light_tags60 = src.light.light_tags60;
            }
            renderer.set_particles(cam.pos, &src.cards);
        }
        // depth of field on the target (fx64 cinematic DOF)
        if ed.dof {
            if ed.saved_post.is_none() { ed.saved_post = Some(renderer.post()); }
            let mut p = renderer.post();
            p.fx = true;
            p.dof = 1;
            if p.dof_strength <= 0.0 { p.dof_strength = 0.6; }
            p.dof_focus = tgt.map_or(0.0, |(t, _)| (t - cam.pos).length().max(0.5));
            renderer.set_post(p);
            sr_render::post64::set_cinematic(true);
        } else if let Some(p) = ed.saved_post.take() {
            renderer.set_post(p);
            sr_render::post64::set_cinematic(false);
        }
        let capture_ui = ed.capture.as_ref().is_some_and(|c| c.1);
        let capture = exporting || ed.capture.is_some();
        let (w, h) = renderer.size();
        let mut quads = Vec::new();
        if ed.letterbox {
            let bar = match sr_render::replay170::export_size171().filter(|_| capture && v2_on()) { Some((ew, eh)) => ((1.0 - ew as f32 / 2.39 / eh as f32) * 0.5).max(0.0) * h as f32, None => ((h as f32 - w as f32 / 2.39) * 0.5).max(0.0) }; // main171: export aspect
            quads.push(sr_ui::UiQuad::solid(0.0, 0.0, w as f32, bar, [0.0, 0.0, 0.0, 1.0]));
            quads.push(sr_ui::UiQuad::solid(0.0, h as f32 - bar, w as f32, bar, [0.0, 0.0, 0.0, 1.0]));
        }
        if ed.ui && (!capture || capture_ui) { overlay(ed, hud, w, h, &mut quads); }
        renderer.set_overlay(&quads);
        let ms = t_build.elapsed().as_secs_f64() * 1000.0;
        ed.play_ms.0 += ms;
        ed.play_ms.1 = ed.play_ms.1.max(ms);
        ed.play_ms.2 += 1;
        Some(PlayBuf { cam, capture, items, pal })
    }).flatten()
}

fn record(r: &mut Rec, instances: &[EntityInstance<'_>], cam: &FlyCamera, hour: f32, light: &Lighting, sdt: f32) {
    r.t += sdt;
    r.acc += sdt;
    let step = 1.0 / r.clip.hz;
    if r.acc < step { return; }
    r.acc = (r.acc - step).min(step);
    let t0 = Instant::now();
    let mut f = Frame { t: r.t, cam: [cam.pos.x, cam.pos.y, cam.pos.z, cam.yaw_deg, cam.pitch_deg, cam.fov_y_deg], hour, light: *light, inst: Vec::with_capacity(instances.len()), pal: Vec::new(), cards: sr_render::replay170::cards() };
    for i in instances {
        let uid = i.model.uid170();
        r.clip.models.entry(uid).or_insert_with(|| Arc::new(i.model.share170()));
        let (pal0, nb, sc) = match i.palette.filter(|p| !p.is_empty()) {
            Some(p) => { let p = &p[..p.len().min(sr_render::MAX_BONES)]; let o = f.pal.len() as u32; let sc = quant(p, &mut f.pal); (o, p.len() as u16, sc) }
            None => (0, 0, [0.0; 2]),
        };
        f.inst.push(RInst { uid, xf: xf12(&i.transform), paint: i.paint, pal0, nb, sc });
    }
    r.clip.frames.push_back(f);
    if audio171_on() { r.amarks.push_back((r.t, stilwater_audio::tap171_pos())); } // main171
    if r.ring { while r.clip.len_s() > r.max_s && r.clip.frames.len() > 2 { r.clip.frames.pop_front(); } }
    if r.ring { let t0c = r.clip.t0(); while r.amarks.len() > 2 && r.amarks.front().is_some_and(|m| m.0 < t0c) { r.amarks.pop_front(); } } // main171
    r.prune_t += step;
    if r.ring && r.prune_t > 5.0 { r.prune_t = 0.0; r.clip.prune_models(); }
    let ms = t0.elapsed().as_secs_f64() * 1000.0;
    r.ms_sum += ms;
    r.ms_max = r.ms_max.max(ms);
    r.n += 1;
    r.log_t += step;
    if r.log_t >= 5.0 {
        r.log_t = 0.0;
        let mb = r.clip.bytes() as f64 / 1048576.0;
        let last = r.clip.frames.back();
        log::info!("replay170 rec: {:.1} s {} frames {} models {:.1} MB ({:.2} MB/s) | last frame {} inst {} bones {} cards | cost avg {:.3} ms max {:.3} ms ({} samples, {:.0} s wall)",
            r.clip.len_s(), r.clip.frames.len(), r.clip.models.len(), mb, mb / r.clip.len_s().max(0.01) as f64,
            last.map_or(0, |f| f.inst.len()), last.map_or(0, |f| f.pal.len()), last.map_or(0, |f| f.cards.len()),
            r.ms_sum / r.n.max(1) as f64, r.ms_max, r.n, r.started.elapsed().as_secs_f32());
    }
}

/// Interpolated clip frame at t: draw items, palettes, and the target point if found.
fn build(ed: &mut Ed, t: f32) -> (Items, Vec<Mat4>, Option<(Vec3, Vec3)>) {
    let mut items: Items = Vec::new();
    let mut pal = Vec::new();
    let Some((a, b, al)) = ed.clip.span(t) else { return (items, pal, None) };
    let clip = ed.clip.clone();
    let (fa, fb) = (&clip.frames[a], &clip.frames[b]);
    let mut bix: HashMap<(u64, u16), usize> = HashMap::with_capacity(fb.inst.len());
    {
        let mut occ: HashMap<u64, u16> = HashMap::new();
        for (j, i) in fb.inst.iter().enumerate() { let o = occ.entry(i.uid).or_insert(0); bix.insert((i.uid, *o), j); *o += 1; }
    }
    let mut occ: HashMap<u64, u16> = HashMap::new();
    let mut tgt = None;
    for ia in &fa.inst {
        let o = { let e = occ.entry(ia.uid).or_insert(0); let v = *e; *e += 1; v };
        let Some(model) = clip.models.get(&ia.uid) else { continue };
        let ib = if al > 0.0 { bix.get(&(ia.uid, o)).map(|j| &fb.inst[*j]) } else { None };
        let ma = mat12(&ia.xf);
        let x = match ib {
            Some(ib) if ib.nb == ia.nb => {
                let mb = mat12(&ib.xf);
                if (mb.w_axis - ma.w_axis).truncate().length() > 6.0 { ma } else {
                    let (sa, ra, ta) = ma.to_scale_rotation_translation();
                    let (sb, rb, tb) = mb.to_scale_rotation_translation();
                    Mat4::from_scale_rotation_translation(sa.lerp(sb, al), ra.slerp(rb, al), ta.lerp(tb, al))
                }
            }
            _ => ma,
        };
        let p = if ia.nb > 0 {
            let o0 = pal.len();
            let n = ia.nb as usize;
            for k in 0..n {
                let m = dequant(&fa.pal[ia.pal0 as usize + k], ia.sc);
                let m = match ib {
                    Some(ib) if ib.nb == ia.nb && al > 0.0 => {
                        let mb = dequant(&fb.pal[ib.pal0 as usize + k], ib.sc);
                        Mat4::from_cols(m.x_axis.lerp(mb.x_axis, al), m.y_axis.lerp(mb.y_axis, al), m.z_axis.lerp(mb.z_axis, al), m.w_axis.lerp(mb.w_axis, al))
                    }
                    _ => m,
                };
                pal.push(m);
            }
            Some((o0, n))
        } else { None };
        if ed.target == Some((ia.uid, o)) {
            let c = x.transform_point3((model.min + model.max) * 0.5);
            tgt = Some((c, c));
        }
        items.push((model.clone(), x, p, ia.paint));
    }
    // target heading from its motion over the last 0.3 s (FOLLOW)
    if let (Some(tg), Some((uid, o))) = (tgt, ed.target) {
        if let Some(p0) = inst_point(&clip, uid, o, t - 0.3) {
            let d = (tg.0 - p0).with_y(0.0);
            if d.length() > 0.05 { ed.tgt_fwd = d.normalize(); }
        }
    }
    (items, pal, tgt)
}

fn inst_point(clip: &Clip, uid: u64, occ: u16, t: f32) -> Option<Vec3> {
    let (a, _, _) = clip.span(t)?;
    let f = &clip.frames[a];
    let i = f.inst.iter().filter(|i| i.uid == uid).nth(occ as usize)?;
    let m = clip.models.get(&uid)?;
    Some(mat12(&i.xf).transform_point3((m.min + m.max) * 0.5))
}

/// Target candidates at t: skinned instances (characters) and car-sized rigid ones, in list order.
fn candidates(clip: &Clip, t: f32) -> Vec<(u64, u16, Vec3)> {
    let Some((a, _, _)) = clip.span(t) else { return Vec::new() };
    let f = &clip.frames[a];
    let mut occ: HashMap<u64, u16> = HashMap::new();
    let mut out = Vec::new();
    for i in &f.inst {
        let o = { let e = occ.entry(i.uid).or_insert(0); let v = *e; *e += 1; v };
        let Some(m) = clip.models.get(&i.uid) else { continue };
        let d = (m.max - m.min).length();
        if i.nb > 0 || (!m.skinned && d > 3.0 && d < 14.0) { out.push((i.uid, o, mat12(&i.xf).transform_point3((m.min + m.max) * 0.5))); }
    }
    out
}

fn cycle_target(ed: &mut Ed, dir: i32) {
    let mut c = candidates(&ed.clip, ed.t);
    if c.is_empty() { return; }
    let eye = ed.cur.pos;
    c.sort_by(|a, b| a.2.distance_squared(eye).total_cmp(&b.2.distance_squared(eye)));
    let cur = ed.target.and_then(|t| c.iter().position(|x| (x.0, x.1) == t));
    let n = c.len() as i32;
    let i = match cur { Some(i) => (i as i32 + dir).rem_euclid(n), None => 0 } as usize;
    ed.target = Some((c[i].0, c[i].1));
    ed.msg = (format!("target {} of {} ({:.0} m away)", i + 1, n, c[i].2.distance(eye)), 2.0);
}

fn target_point(ed: &Ed, t: f32) -> Option<Vec3> { ed.target.and_then(|(u, o)| inst_point(&ed.clip, u, o, t)) }

fn look(pos: Vec3, at: Vec3, fov: f32) -> FlyCamera {
    let mut c = FlyCamera { pos, yaw_deg: 0.0, pitch_deg: 0.0, speed: 6.0, fov_y_deg: fov };
    c.look_at(at);
    c
}

fn camera(ed: &mut Ed, tgt: Option<(Vec3, Vec3)>) -> FlyCamera {
    let tp = tgt.map(|t| t.0);
    match ed.mode {
        Mode::Game => {
            let Some((a, b, al)) = ed.clip.span(ed.t) else { return ed.cur };
            let (ca, cb) = (ed.clip.frames[a].cam, ed.clip.frames[b].cam);
            let pa = Vec3::new(ca[0], ca[1], ca[2]);
            let pb = Vec3::new(cb[0], cb[1], cb[2]);
            let pos = if pa.distance(pb) > 8.0 { pa } else { pa.lerp(pb, al) };
            FlyCamera { pos, yaw_deg: lerp_deg(ca[3], cb[3], al), pitch_deg: ca[4] + (cb[4] - ca[4]) * al, fov_y_deg: ca[5] + (cb[5] - ca[5]) * al, speed: 6.0 }
        }
        Mode::Free => { let mut c = ed.free; c.fov_y_deg = ed.fov; c }
        Mode::Orbit => {
            let Some(p) = tp else { return ed.cur };
            let (y, pi) = (ed.orbit.0.to_radians(), ed.orbit.1.to_radians());
            look(p + Vec3::new(y.sin() * pi.cos(), pi.sin(), y.cos() * pi.cos()) * ed.orbit.2, p, ed.fov)
        }
        Mode::Follow => {
            let Some(p) = tp else { return ed.cur };
            let f = ed.tgt_fwd;
            let r = Quat::from_rotation_y(ed.follow.0.to_radians());
            let want = p - r * f * ed.follow.2 + Vec3::Y * ed.follow.1;
            let pos = if ed.cur.pos.distance(want) > 30.0 { want } else { ed.cur.pos.lerp(want, 0.15) };
            look(pos, p + f * 2.0 + Vec3::Y * 0.3, ed.fov)
        }
        Mode::Tripod => match tp { Some(p) => look(ed.tripod, p, ed.fov), None => FlyCamera { pos: ed.tripod, fov_y_deg: ed.fov, ..ed.cur } },
        Mode::Shot => shot_cam(&ed.keys, ed.t).unwrap_or(ed.cur),
    }
}

fn lerp_deg(a: f32, b: f32, t: f32) -> f32 {
    let d = (b - a + 540.0).rem_euclid(360.0) - 180.0;
    (a + d * t).rem_euclid(360.0)
}

fn catmull(p0: f32, p1: f32, p2: f32, p3: f32, u: f32) -> f32 {
    let (u2, u3) = (u * u, u * u * u);
    0.5 * (2.0 * p1 + (-p0 + p2) * u + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * u2 + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * u3)
}

/// Keyframed camera: Catmull-Rom through every key (position, unwrapped yaw, pitch, fov).
fn shot_cam(keys: &[Key], t: f32) -> Option<FlyCamera> {
    let n = keys.len();
    if n == 0 { return None; }
    let mk = |k: &Key| FlyCamera { pos: k.pos, yaw_deg: k.yaw, pitch_deg: k.pitch, fov_y_deg: k.fov, speed: 6.0 };
    if n == 1 || t <= keys[0].t { return Some(mk(&keys[0])); }
    if t >= keys[n - 1].t { return Some(mk(&keys[n - 1])); }
    let i = keys.partition_point(|k| k.t <= t) - 1;
    let g = |j: isize| &keys[j.clamp(0, n as isize - 1) as usize];
    let (k0, k1, k2, k3) = (g(i as isize - 1), g(i as isize), g(i as isize + 1), g(i as isize + 2));
    let u = ((t - k1.t) / (k2.t - k1.t).max(1e-6)).clamp(0.0, 1.0);
    let un = |base: f32, y: f32| base + ((y - base + 540.0).rem_euclid(360.0) - 180.0);
    let y1 = k1.yaw;
    let y0 = un(y1, k0.yaw);
    let y2 = un(y1, k2.yaw);
    let y3 = un(y2, k3.yaw);
    let c = |a: f32, b: f32, cc: f32, d: f32| catmull(a, b, cc, d, u);
    Some(FlyCamera {
        pos: Vec3::new(c(k0.pos.x, k1.pos.x, k2.pos.x, k3.pos.x), c(k0.pos.y, k1.pos.y, k2.pos.y, k3.pos.y), c(k0.pos.z, k1.pos.z, k2.pos.z, k3.pos.z)),
        yaw_deg: c(y0, y1, y2, y3).rem_euclid(360.0),
        pitch_deg: c(k0.pitch, k1.pitch, k2.pitch, k3.pitch).clamp(-89.0, 89.0),
        fov_y_deg: c(k0.fov, k1.fov, k2.fov, k3.fov).clamp(10.0, 120.0),
        speed: 6.0,
    })
}

// ------------------------------------------------------------------ editor UI

fn overlay(ed: &Ed, hud: &sr_ui::Hud, w: u32, h: u32, out: &mut Vec<sr_ui::UiQuad>) {
    let Some(f) = hud.font_debug.as_ref().or(hud.font_big.as_ref()) else { return };
    let (wf, hf) = (w as f32, h as f32);
    let px = (13.0 * hf / 540.0).clamp(11.0, 28.0);
    let lh = px * 1.25;
    let (t0, t1) = (ed.clip.t0(), ed.clip.t1());
    let len = (t1 - t0).max(1e-3);
    // timeline
    let (x0, x1) = (px * 2.0, wf - px * 2.0);
    let y = hf - px * 3.2;
    out.push(sr_ui::UiQuad::solid(px, y - px * 1.6, wf - px * 2.0, px * 4.2, [0.0, 0.0, 0.0, 0.55]));
    out.push(sr_ui::UiQuad::solid(x0, y, x1 - x0, px * 0.5, [0.35, 0.35, 0.35, 0.9]));
    let fx = |t: f32| x0 + (x1 - x0) * ((t - t0) / len).clamp(0.0, 1.0);
    if let Some(a) = ed.mark_in { let b = ed.mark_out.unwrap_or(t1); out.push(sr_ui::UiQuad::solid(fx(a), y, (fx(b) - fx(a)).max(1.0), px * 0.5, [0.2, 0.6, 1.0, 0.9])); }
    out.push(sr_ui::UiQuad::solid(x0, y, fx(ed.t) - x0, px * 0.5, [0.95, 0.75, 0.15, 1.0]));
    for k in &ed.keys { out.push(sr_ui::UiQuad::solid(fx(k.t) - px * 0.2, y - px * 0.6, px * 0.4, px * 1.7, [0.3, 1.0, 0.4, 1.0])); }
    if v2_on() { cue_ticks171(ed, &fx, y, px, out); } // main171: sound cue ticks under the timeline
    out.push(sr_ui::UiQuad::solid(fx(ed.t) - 1.5, y - px * 0.9, 3.0, px * 2.3, [1.0, 1.0, 1.0, 1.0]));
    let sp = SPEEDS[ed.speed_i];
    let hour = ed.tod.map_or("recorded".to_string(), |h| format!("{:02}:{:02}", h as u32, (h.fract() * 60.0) as u32));
    let status = format!("{}  {:6.2} / {:.2} s   x{}   cam {}   fov {:.0}   keys {}   {}{}TOD {}",
        if ed.export.is_some() { "EXPORTING" } else if ed.playing { "PLAY" } else { "PAUSE" }, ed.t - t0, len, sp, MODE_NAMES[mode_ix(ed.mode)], ed.cur.fov_y_deg, ed.keys.len(),
        if ed.dof { "DOF  " } else { "" }, if ed.letterbox { "2.39:1  " } else { "" }, hour);
    sr_ui::text(out, f, &status, x0, y + px * 0.9, px, [1.0, 0.9, 0.4, 1.0], sr_ui::Align::Left);
    // help panel
    let mut lines: Vec<(String, [f32; 4])> = vec![(format!("REPLAY EDITOR  {}", ed.clip.name), [1.0, 0.85, 0.2, 1.0])];
    for l in ["Space play/pause   Left/Right 1 s (Shift 5 s, Ctrl 1 frame)   Up/Down speed   Home/End",
              "1 game  2 free  3 orbit  4 follow  5 tripod  6 shot (keyframes)   Z / C target",
              "WASD E/Q move (Shift fast, Alt slow)  mouse look (Tab)  wheel or [ ] FOV",
              "K keyframe  Del remove  PgUp/PgDn jump   F depth of field  L letterbox  H hide UI",
              "T/G time of day  R recorded light   I/O in/out   X export   F6 older clip file   F7/Esc exit"] {
        lines.push((l.to_string(), [1.0, 1.0, 1.0, 1.0]));
    }
    if v2_on() { lines.push((help171(ed), [0.6, 0.9, 1.0, 1.0])); } // main171
    if let Some(e) = &ed.export { lines.push((format!("exporting frame {} / {} -> {}", e.k, e.n, e.dir.display()), [0.5, 1.0, 0.5, 1.0])); }
    if ed.msg.1 > 0.0 && !ed.msg.0.is_empty() { lines.push((format!("> {}", ed.msg.0), [0.5, 1.0, 0.5, 1.0])); }
    let width = lines.iter().map(|(l, _)| l.len()).max().unwrap_or(10) as f32 * px * 0.52 + px;
    out.push(sr_ui::UiQuad::solid(px * 0.5, px * 0.5, width.min(wf - px), lines.len() as f32 * lh + px * 0.5, [0.0, 0.0, 0.0, 0.55]));
    for (i, (l, col)) in lines.iter().enumerate() { sr_ui::text(out, f, l, px, px * 0.75 + i as f32 * lh, px, *col, sr_ui::Align::Left); }
    if matches!(ed.mode, Mode::Free) {
        let c = [1.0, 1.0, 1.0, 0.7];
        out.push(sr_ui::UiQuad::solid(wf * 0.5 - px * 0.6, hf * 0.5 - 1.0, px * 1.2, 2.0, c));
        out.push(sr_ui::UiQuad::solid(wf * 0.5 - 1.0, hf * 0.5 - px * 0.6, 2.0, px * 1.2, c));
    }
}

// ------------------------------------------------------------------ export

fn quiet(c: &mut std::process::Command) {
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
    let _ = c;
}

fn ffmpeg_present() -> bool {
    let mut c = std::process::Command::new("ffmpeg");
    c.arg("-version").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    quiet(&mut c);
    c.status().is_ok_and(|s| s.success())
}

fn start_export(ed: &mut Ed, t_in: f32, secs: f32, fps: f32) {
    let fps = fps.clamp(1.0, 120.0);
    let n = ((secs * fps).floor() as u32 + 1).max(1);
    let dir = std::env::var("STILWATER_REPLAY170_EXPORT_DIR").map(std::path::PathBuf::from).unwrap_or_else(|_| replays_dir()).join(format!("export_{}", unix()));
    if let Err(e) = std::fs::create_dir_all(&dir) { ed.msg = (format!("export: {e}"), 5.0); return; }
    let jpg = std::env::var("STILWATER_REPLAY170_JPG").map_or(true, |v| v.trim() != "0");
    let mp4 = std::env::var("STILWATER_REPLAY170_MP4").map_or(true, |v| v.trim() != "0") && ffmpeg_present();
    let quality = envf("STILWATER_REPLAY170_Q", 92.0).clamp(1.0, 100.0) as u8;
    let (tx, rx) = std::sync::mpsc::sync_channel::<ExportMsg>(3);
    let d2 = dir.clone();
    let worker = std::thread::spawn(move || {
        let mut ff: Option<std::process::Child> = None;
        let (mut wrote, mut bytes) = (0u32, 0u64);
        let t = Instant::now();
        while let Ok(Some((k, w, h, rgba))) = rx.recv() {
            if mp4 && ff.is_none() {
                let mut c = std::process::Command::new("ffmpeg");
                c.args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{w}x{h}"), "-r", &format!("{fps}"), "-i", "-",
                        "-c:v", "libx264", "-preset", "medium", "-crf", "16", "-pix_fmt", "yuv420p"]).arg(d2.join("replay.mp4"))
                    .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
                quiet(&mut c);
                ff = c.spawn().map_err(|e| log::warn!("replay170: ffmpeg start: {e}")).ok();
            }
            if let Some(c) = ff.as_mut() && let Some(i) = c.stdin.as_mut() {
                use std::io::Write;
                if i.write_all(&rgba).is_err() { log::warn!("replay170: ffmpeg pipe closed"); }
            }
            if jpg {
                let j = jpeg_encode(w, h, &rgba, quality);
                bytes += j.len() as u64;
                if std::fs::write(d2.join(format!("frame_{k:05}.jpg")), &j).is_ok() { wrote += 1; }
            }
        }
        let mut mp4_ok = false;
        if let Some(mut c) = ff { drop(c.stdin.take()); mp4_ok = c.wait().is_ok_and(|s| s.success()); }
        format!("{wrote} jpg frames ({:.1} MB){}, worker {:.1} s", bytes as f64 / 1048576.0,
            if mp4 { if mp4_ok { ", replay.mp4 OK" } else { ", replay.mp4 FAILED" } } else { ", no mp4 (ffmpeg not on PATH or STILWATER_REPLAY170_MP4=0)" }, t.elapsed().as_secs_f32())
    });
    log::info!("replay170: EXPORT {n} frames at {fps} fps from {:.2} s ({secs:.2} s) -> {} (jpg {jpg}, mp4 {mp4})", t_in - ed.clip.t0(), dir.display());
    ed.msg = (format!("export {n} frames -> {}", dir.display()), 4.0);
    if v2_on() { export_audio171(ed, &dir, t_in, n as f32 / fps); } // main171: audio.wav + stems + cue list beside the frames
    ed.playing = false;
    ed.export = Some(Export { dir, t_in, fps, n, k: 0, tx: Some(tx), worker: Some(worker), started: Instant::now() });
}

fn finish_export(e: &mut Export) {
    if let Some(tx) = e.tx.take() { let _ = tx.send(None); }
    if let Some(w) = e.worker.take() {
        let r = w.join().unwrap_or_else(|_| "worker panicked".into());
        log::info!("replay170: EXPORT done {} frames in {:.1} s wall -> {}: {r}", e.k, e.started.elapsed().as_secs_f32(), e.dir.display());
    }
}

/// The frame the app rendered with Renderer::render_export170 for this PlayBuf (export frame or QA shot).
pub fn captured(w: u32, h: u32, rgba: Vec<u8>) {
    with(|s| {
        let Some(ed) = s.ed.as_mut() else { return };
        if let Some((path, _)) = ed.capture.take() {
            let j = jpeg_encode(w, h, &rgba, 90);
            let p = std::path::PathBuf::from(&path);
            if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
            match std::fs::write(&p, &j) {
                Ok(()) => log::info!("replay170: shot {} ({} KB) t {:.2} cam {} pos {:.1?} yaw {:.0} pitch {:.0} fov {:.0}", p.display(), j.len() / 1024, ed.t - ed.clip.t0(), MODE_NAMES[mode_ix(ed.mode)], ed.cur.pos, ed.cur.yaw_deg, ed.cur.pitch_deg, ed.cur.fov_y_deg),
                Err(e) => log::error!("replay170: shot {}: {e}", p.display()),
            }
            return;
        }
        let done = if let Some(e) = ed.export.as_mut() {
            if e.k == 0 { log::info!("replay171: export frame size {w}x{h} (fixed size {:?})", sr_render::replay170::export_size171()); } // main171
            if let Some(tx) = e.tx.as_ref() { let _ = tx.send(Some((e.k, w, h, rgba))); }
            e.k += 1;
            e.k >= e.n
        } else { false };
        if done && let Some(mut e) = ed.export.take() {
            finish_export(&mut e);
            ed.msg = (format!("export done -> {}", e.dir.display()), 6.0);
        }
    });
}

/// Baseline JPEG (4:4:4, standard Annex K tables). No crate needed.
pub fn jpeg_encode(w: u32, h: u32, rgba: &[u8], quality: u8) -> Vec<u8> {
    const ZZ: [usize; 64] = [0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63];
    const QL: [u16; 64] = [16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99];
    const QC: [u16; 64] = [17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99, 47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99];
    const DCL_B: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
    const DCC_B: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
    const DC_V: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
    const ACL_B: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d];
    const ACL_V: [u8; 162] = [0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa];
    const ACC_B: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
    const ACC_V: [u8; 162] = [0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0, 0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa];
    fn codes(bits: &[u8; 16], vals: &[u8]) -> [(u16, u8); 256] {
        let mut out = [(0u16, 0u8); 256];
        let (mut code, mut k) = (0u16, 0usize);
        for (l, &n) in bits.iter().enumerate() {
            for _ in 0..n { out[vals[k] as usize] = (code, l as u8 + 1); code += 1; k += 1; }
            code <<= 1;
        }
        out
    }
    struct Bw { out: Vec<u8>, acc: u32, n: u32 }
    impl Bw {
        fn put(&mut self, code: u16, len: u8) {
            if len == 0 { return; }
            self.acc = (self.acc << len) | (code as u32 & ((1u32 << len) - 1));
            self.n += len as u32;
            while self.n >= 8 {
                let b = ((self.acc >> (self.n - 8)) & 0xff) as u8;
                self.out.push(b);
                if b == 0xff { self.out.push(0); }
                self.n -= 8;
            }
            self.acc &= (1u32 << self.n) - 1;
        }
        fn flush(&mut self) { if self.n > 0 { let pad = 8 - self.n as u8; self.put((1u16 << pad) - 1, pad); } }
    }
    let q = quality.clamp(1, 100) as u32;
    let scale = if q < 50 { 5000 / q } else { 200 - q * 2 };
    let qt = |b: &[u16; 64]| -> [u16; 64] { let mut o = [0u16; 64]; for i in 0..64 { o[i] = ((b[i] as u32 * scale + 50) / 100).clamp(1, 255) as u16; } o };
    let (ql, qc) = (qt(&QL), qt(&QC));
    let mut o: Vec<u8> = Vec::with_capacity((w * h) as usize / 4 + 1024);
    o.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]);
    for (id, t) in [(0u8, &ql), (1u8, &qc)] { o.extend_from_slice(&[0xFF, 0xDB, 0, 67, id]); for &z in &ZZ { o.push(t[z] as u8); } }
    o.extend_from_slice(&[0xFF, 0xC0, 0, 17, 8, (h >> 8) as u8, h as u8, (w >> 8) as u8, w as u8, 3, 1, 0x11, 0, 2, 0x11, 1, 3, 0x11, 1]);
    for (cls, bits, vals) in [(0x00u8, &DCL_B, &DC_V[..]), (0x10, &ACL_B, &ACL_V[..]), (0x01, &DCC_B, &DC_V[..]), (0x11, &ACC_B, &ACC_V[..])] {
        let len = 2 + 1 + 16 + vals.len();
        o.extend_from_slice(&[0xFF, 0xC4, (len >> 8) as u8, len as u8, cls]);
        o.extend_from_slice(bits);
        o.extend_from_slice(vals);
    }
    o.extend_from_slice(&[0xFF, 0xDA, 0, 12, 3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]);
    let (dcl, acl, dcc, acc) = (codes(&DCL_B, &DC_V), codes(&ACL_B, &ACL_V), codes(&DCC_B, &DC_V), codes(&ACC_B, &ACC_V));
    let mut cs = [[0f32; 8]; 8];
    for (u, row) in cs.iter_mut().enumerate() {
        for (x, v) in row.iter_mut().enumerate() {
            let c = if u == 0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
            *v = 0.5 * c * (((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI) / 16.0).cos();
        }
    }
    let mut bw = Bw { out: o, acc: 0, n: 0 };
    let mut pred = [0i32; 3];
    let (wi, hi) = (w as usize, h as usize);
    let mut blk = [[0f32; 64]; 3];
    let cat = |v: i32| -> (u8, u16) {
        let a = v.unsigned_abs();
        let n = 32 - a.leading_zeros();
        let mask = if n == 0 { 0 } else { (1u32 << n) - 1 };
        (n as u8, if v < 0 { ((v - 1) as u32 & mask) as u16 } else { v as u16 })
    };
    for by in (0..hi).step_by(8) {
        for bx in (0..wi).step_by(8) {
            for y in 0..8 {
                for x in 0..8 {
                    let (sx, sy) = ((bx + x).min(wi - 1), (by + y).min(hi - 1));
                    let p = (sy * wi + sx) * 4;
                    let (r, g, b) = (rgba[p] as f32, rgba[p + 1] as f32, rgba[p + 2] as f32);
                    blk[0][y * 8 + x] = 0.299 * r + 0.587 * g + 0.114 * b - 128.0;
                    blk[1][y * 8 + x] = -0.168736 * r - 0.331264 * g + 0.5 * b;
                    blk[2][y * 8 + x] = 0.5 * r - 0.418688 * g - 0.081312 * b;
                }
            }
            for c in 0..3 {
                let s = &blk[c];
                let mut tmp = [0f32; 64];
                for y in 0..8 { for u in 0..8 { let mut a = 0.0; for x in 0..8 { a += cs[u][x] * s[y * 8 + x]; } tmp[y * 8 + u] = a; } }
                let mut co = [0f32; 64];
                for u in 0..8 { for v in 0..8 { let mut a = 0.0; for y in 0..8 { a += cs[v][y] * tmp[y * 8 + u]; } co[v * 8 + u] = a; } }
                let (qtab, dc, ac) = if c == 0 { (&ql, &dcl, &acl) } else { (&qc, &dcc, &acc) };
                let mut zz = [0i32; 64];
                for k in 0..64 { zz[k] = (co[ZZ[k]] / qtab[ZZ[k]] as f32).round() as i32; }
                let d = zz[0] - pred[c];
                pred[c] = zz[0];
                let (n, bits) = cat(d);
                bw.put(dc[n as usize].0, dc[n as usize].1);
                bw.put(bits, n);
                let mut run = 0u8;
                for &v in &zz[1..] {
                    if v == 0 { run += 1; continue; }
                    while run >= 16 { bw.put(ac[0xF0].0, ac[0xF0].1); run -= 16; }
                    let (n, bits) = cat(v);
                    let sym = ((run << 4) | n) as usize;
                    bw.put(ac[sym].0, ac[sym].1);
                    bw.put(bits, n);
                    run = 0;
                }
                if run > 0 { bw.put(ac[0].0, ac[0].1); }
            }
        }
    }
    bw.flush();
    let mut o = bw.out;
    o.extend_from_slice(&[0xFF, 0xD9]);
    o
}

// ------------------------------------------------------------------ clip files (.srr v1)

fn wf32(o: &mut Vec<u8>, v: f32) { o.extend_from_slice(&v.to_le_bytes()); }
fn wu32(o: &mut Vec<u8>, v: u32) { o.extend_from_slice(&v.to_le_bytes()); }
fn wu64(o: &mut Vec<u8>, v: u64) { o.extend_from_slice(&v.to_le_bytes()); }
fn wstr(o: &mut Vec<u8>, v: &str) { wu32(o, v.len() as u32); o.extend_from_slice(v.as_bytes()); }
fn wopt(o: &mut Vec<u8>, v: &Option<String>) { match v { Some(s) => { o.push(1); wstr(o, s); } None => o.push(0) } }
fn wfs(o: &mut Vec<u8>, v: &[f32]) { for x in v { wf32(o, *x); } }
fn wdraw(o: &mut Vec<u8>, d: &EntityDraw) {
    wu32(o, d.first); wu32(o, d.count);
    o.push(match d.shade { EntityShade::Lit => 0, EntityShade::PackedHair => 1, EntityShade::OpacityHair => 2, EntityShade::Glass => 3 });
    wopt(o, &d.texture); wopt(o, &d.second); wfs(o, &d.tint); o.push(d.paint as u8); wf32(o, d.alpha_cutoff);
    wopt(o, &d.normal); wopt(o, &d.spec); wopt(o, &d.dirt); wopt(o, &d.dirt_pattern); wf32(o, d.dirt_amount); wf32(o, d.car);
    wfs(o, &d.car_refl); wfs(o, &d.car_spec); wfs(o, &d.sr2); wfs(o, &d.light60); wfs(o, &d.light60c);
    for r in &d.chmat86 { wfs(o, r); }
}

struct Rd<'a> { b: &'a [u8], p: usize }
impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> anyhow::Result<&'a [u8]> {
        let s = self.b.get(self.p..self.p + n).ok_or_else(|| anyhow::anyhow!("clip file truncated at {}", self.p))?;
        self.p += n;
        Ok(s)
    }
    fn u32(&mut self) -> anyhow::Result<u32> { Ok(u32::from_le_bytes(self.take(4)?.try_into()?)) }
    fn u64(&mut self) -> anyhow::Result<u64> { Ok(u64::from_le_bytes(self.take(8)?.try_into()?)) }
    fn f32(&mut self) -> anyhow::Result<f32> { Ok(f32::from_le_bytes(self.take(4)?.try_into()?)) }
    fn u8(&mut self) -> anyhow::Result<u8> { Ok(self.take(1)?[0]) }
    fn str(&mut self) -> anyhow::Result<String> { let n = self.u32()? as usize; Ok(String::from_utf8_lossy(self.take(n)?).into_owned()) }
    fn opt(&mut self) -> anyhow::Result<Option<String>> { Ok(if self.u8()? != 0 { Some(self.str()?) } else { None }) }
    fn f4(&mut self) -> anyhow::Result<[f32; 4]> { Ok([self.f32()?, self.f32()?, self.f32()?, self.f32()?]) }
    fn draw(&mut self) -> anyhow::Result<EntityDraw> {
        let (first, count) = (self.u32()?, self.u32()?);
        let shade = match self.u8()? { 1 => EntityShade::PackedHair, 2 => EntityShade::OpacityHair, 3 => EntityShade::Glass, _ => EntityShade::Lit };
        let (texture, second) = (self.opt()?, self.opt()?);
        let tint = [self.f32()?, self.f32()?, self.f32()?];
        let paint = self.u8()? != 0;
        let alpha_cutoff = self.f32()?;
        let (normal, spec, dirt, dirt_pattern) = (self.opt()?, self.opt()?, self.opt()?, self.opt()?);
        let (dirt_amount, car) = (self.f32()?, self.f32()?);
        let (car_refl, car_spec, sr2, light60, light60c) = (self.f4()?, self.f4()?, self.f4()?, self.f4()?, self.f4()?);
        let chmat86 = [self.f4()?, self.f4()?, self.f4()?];
        Ok(EntityDraw { first, count, shade, texture, second, tint, paint, alpha_cutoff, normal, spec, dirt, dirt_pattern, dirt_amount, car, car_refl, car_spec, sr2, light60, light60c, chmat86 })
    }
}

fn light_bytes(l: &Lighting) -> Vec<u8> {
    let n = std::mem::size_of::<Lighting>();
    let mut v = vec![0u8; n];
    // SAFETY: Lighting is Copy (plain floats / bools / arrays); bytes copied as-is, read back only by the same layout (size checked).
    unsafe { std::ptr::copy_nonoverlapping(l as *const Lighting as *const u8, v.as_mut_ptr(), n); }
    v
}

/// Writes a clip (worker thread). Returns bytes written.
fn save_clip(c: &Clip, path: &std::path::Path, blobs: &[(u64, ModelBlob170)]) -> anyhow::Result<usize> {
    let mut o = Vec::with_capacity(c.bytes() / 2 + 1024);
    o.extend_from_slice(MAGIC);
    wu32(&mut o, VERSION);
    wu32(&mut o, GAME_SR1);
    wu64(&mut o, c.nonce);
    wf32(&mut o, c.hz);
    wu32(&mut o, std::mem::size_of::<Lighting>() as u32);
    // texture names of the particle cards
    let mut tex: Vec<String> = Vec::new();
    let mut tix: HashMap<String, u32> = HashMap::new();
    for f in &c.frames {
        for k in &f.cards {
            if let Some(t) = &k.texture && !tix.contains_key(t) { tix.insert(t.clone(), tex.len() as u32); tex.push(t.clone()); }
        }
    }
    wu32(&mut o, tex.len() as u32);
    for t in &tex { wu32(&mut o, t.len() as u32); o.extend_from_slice(t.as_bytes()); }
    wu32(&mut o, c.frames.len() as u32);
    for f in &c.frames {
        wf32(&mut o, f.t);
        for v in f.cam { wf32(&mut o, v); }
        wf32(&mut o, f.hour);
        o.extend_from_slice(&light_bytes(&f.light));
        wu32(&mut o, f.inst.len() as u32);
        for i in &f.inst {
            wu64(&mut o, i.uid);
            for v in i.xf { wf32(&mut o, v); }
            for v in i.paint { wf32(&mut o, v); }
            wu32(&mut o, i.pal0);
            wu32(&mut o, i.nb as u32);
            wf32(&mut o, i.sc[0]);
            wf32(&mut o, i.sc[1]);
        }
        wu32(&mut o, f.pal.len() as u32);
        for b in &f.pal { for v in b { o.extend_from_slice(&v.to_le_bytes()); } }
        wu32(&mut o, f.cards.len() as u32);
        for k in &f.cards {
            for v in [k.pos.x, k.pos.y, k.pos.z, k.axis.x, k.axis.y, k.axis.z, k.size, k.rotation] { wf32(&mut o, v); }
            for v in k.colour { wf32(&mut o, v); }
            for v in k.uv { wf32(&mut o, v); }
            wu32(&mut o, k.texture.as_ref().and_then(|t| tix.get(t)).map_or(u32::MAX, |i| *i));
            o.push(k.additive as u8 | (k.soft as u8) << 1 | (k.lit as u8) << 2 | (k.swap_uv as u8) << 3 | (k.world_yaw.is_some() as u8) << 4);
            wf32(&mut o, k.world_yaw.unwrap_or(0.0));
        }
    }
    // v2 mesh section: name, materials, vertex bytes, indices per model uid
    o.extend_from_slice(b"MDLS");
    wu32(&mut o, blobs.len() as u32);
    for (uid, b) in blobs {
        wu64(&mut o, *uid);
        o.push(b.skinned as u8);
        wstr(&mut o, &b.name);
        wu32(&mut o, b.draws.len() as u32);
        for d in &b.draws { wdraw(&mut o, d); }
        wu32(&mut o, b.vertex.len() as u32);
        o.extend_from_slice(&b.vertex);
        wu32(&mut o, b.indices.len() as u32);
        for i in &b.indices { wu32(&mut o, *i); }
    }
    // game block (SR1 = empty in v1; SR2 adds its own tag later)
    o.extend_from_slice(b"SR1 ");
    wu32(&mut o, 0);
    if let Some(a) = c.audio.as_ref() { save_audio171(&mut o, a); } // main171: AUD1 section (older builds stop reading before it)
    if let Some(d) = path.parent() { std::fs::create_dir_all(d)?; }
    std::fs::write(path, &o)?;
    Ok(o.len())
}

fn load_clip(path: &std::path::Path, renderer: &mut sr_render::Renderer) -> anyhow::Result<Clip> {
    let b = std::fs::read(path)?;
    let mut r = Rd { b: &b, p: 0 };
    anyhow::ensure!(r.take(4)? == MAGIC, "not a replay clip");
    let ver = r.u32()?;
    anyhow::ensure!(ver == 1 || ver == VERSION, "clip version {ver} (this build reads 1..{VERSION})");
    let game = r.u32()?;
    anyhow::ensure!(game == GAME_SR1, "clip is for game {game}");
    let nonce = r.u64()?;
    let hz = r.f32()?;
    let lsize = r.u32()? as usize;
    anyhow::ensure!(lsize == std::mem::size_of::<Lighting>(), "clip from a build with another lighting layout ({lsize} B)");
    let nt = r.u32()? as usize;
    let mut tex = Vec::with_capacity(nt);
    for _ in 0..nt { let n = r.u32()? as usize; tex.push(String::from_utf8_lossy(r.take(n)?).into_owned()); }
    let nf = r.u32()? as usize;
    let mut clip = Clip::new(hz);
    clip.nonce = nonce;
    clip.name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let same_session = nonce == session_nonce();
    let shares = SHARES.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
    for _ in 0..nf {
        let t = r.f32()?;
        let mut cam = [0f32; 6];
        for v in cam.iter_mut() { *v = r.f32()?; }
        let hour = r.f32()?;
        let lb = r.take(lsize)?;
        // SAFETY: same struct size, bytes written by save_clip from a valid Lighting.
        let light = unsafe { std::ptr::read_unaligned(lb.as_ptr() as *const Lighting) };
        let ni = r.u32()? as usize;
        let mut inst = Vec::with_capacity(ni);
        for _ in 0..ni {
            let uid = r.u64()?;
            let mut xf = [0f32; 12];
            for v in xf.iter_mut() { *v = r.f32()?; }
            let mut paint = [0f32; 3];
            for v in paint.iter_mut() { *v = r.f32()?; }
            let pal0 = r.u32()?;
            let nb = r.u32()? as u16;
            let sc = [r.f32()?, r.f32()?];
            if !clip.models.contains_key(&uid) && let Some(m) = shares.get(&uid).and_then(Weak::upgrade).filter(|_| same_session) { clip.models.insert(uid, m); }
            inst.push(RInst { uid, xf, paint, pal0, nb, sc });
        }
        let np = r.u32()? as usize;
        let mut pal = Vec::with_capacity(np);
        for _ in 0..np {
            let s = r.take(24)?;
            let mut q = [0i16; 12];
            for (k, v) in q.iter_mut().enumerate() { *v = i16::from_le_bytes([s[k * 2], s[k * 2 + 1]]); }
            pal.push(q);
        }
        let nc = r.u32()? as usize;
        let mut cards = Vec::with_capacity(nc);
        for _ in 0..nc {
            let mut v = [0f32; 16];
            for x in v.iter_mut() { *x = r.f32()?; }
            let ti = r.u32()?;
            let fl = r.take(1)?[0];
            let wy = r.f32()?;
            cards.push(ParticleCard { pos: Vec3::new(v[0], v[1], v[2]), axis: Vec3::new(v[3], v[4], v[5]), size: v[6], rotation: v[7], colour: [v[8], v[9], v[10], v[11]], uv: [v[12], v[13], v[14], v[15]],
                texture: tex.get(ti as usize).cloned(), additive: fl & 1 != 0, soft: fl & 2 != 0, lit: fl & 4 != 0, swap_uv: fl & 8 != 0, world_yaw: (fl & 16 != 0).then_some(wy) });
        }
        clip.frames.push_back(Frame { t, cam, hour, light, inst, pal, cards });
    }
    // v2 mesh section: upload the meshes this session does not have (another session / despawned)
    let (mut up, mut up_fail) = (0usize, 0usize);
    let tu = Instant::now();
    if ver >= 2 && r.b.get(r.p..r.p + 4) == Some(b"MDLS".as_slice()) {
        r.take(4)?;
        let n = r.u32()? as usize;
        for _ in 0..n {
            let uid = r.u64()?;
            let skinned = r.u8()? != 0;
            let name = r.str()?;
            let nd = r.u32()? as usize;
            let mut draws = Vec::with_capacity(nd);
            for _ in 0..nd { draws.push(r.draw()?); }
            let nv = r.u32()? as usize;
            let vertex = r.take(nv)?;
            let ni = r.u32()? as usize;
            let ib = r.take(ni * 4)?;
            if clip.models.contains_key(&uid) { continue; }
            let indices: Vec<u32> = ib.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            let m = if skinned { renderer.upload_skinned(&name, vertex, &indices, &draws) } else if nv % std::mem::size_of::<sr_render::ModelVertex>() == 0 {
                let v: Vec<sr_render::ModelVertex> = vertex.chunks_exact(std::mem::size_of::<sr_render::ModelVertex>()).map(bytemuck::pod_read_unaligned::<sr_render::ModelVertex>).collect();
                renderer.upload_model(&name, &v, &indices, &draws)
            } else { None };
            match m { Some(m) => { clip.models.insert(uid, Arc::new(m)); up += 1; } None => up_fail += 1 }
        }
    }
    if let Some(a) = load_tail171(&mut r) { clip.audio = Some(Arc::new(a)); } // main171
    clip.missing = clip.frames.iter().flat_map(|f| f.inst.iter()).filter(|i| !clip.models.contains_key(&i.uid)).count();
    if up + up_fail > 0 {
        log::info!("replay170: {up} meshes uploaded from the clip ({up_fail} failed) in {:.0} ms", tu.elapsed().as_secs_f64() * 1000.0);
        let mut k = KEEP.lock().unwrap_or_else(|e| e.into_inner());
        k.push(clip.models.clone());
        if k.len() > 8 { k.remove(0); }
        let mut g = SHARES.lock().unwrap_or_else(|e| e.into_inner());
        let sh = g.get_or_insert_with(HashMap::new);
        for (u, a) in &clip.models { sh.insert(*u, Arc::downgrade(a)); }
    }
    log::info!("replay170: loaded {} ({:.1} s, {} frames, {} models resolved, {} instance slots without a model{})", path.display(), clip.len_s(), clip.frames.len(), clip.models.len(), clip.missing,
        if same_session { "" } else { "; clip from another game session (meshes from the file, textures by name)" });
    Ok(clip)
}

fn load_newest(renderer: &mut sr_render::Renderer) -> anyhow::Result<Clip> { load_nth(0, renderer) }

/// The nth newest replays/*.srr (0 = newest).
fn load_nth(n: usize, renderer: &mut sr_render::Renderer) -> anyhow::Result<Clip> {
    let dir = replays_dir();
    let mut v: Vec<(std::time::SystemTime, std::path::PathBuf)> = std::fs::read_dir(&dir)?.filter_map(|e| e.ok()).filter(|e| e.path().extension().is_some_and(|x| x == "srr"))
        .filter_map(|e| Some((e.metadata().and_then(|m| m.modified()).ok()?, e.path()))).collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    let p = v.get(n).ok_or_else(|| anyhow::anyhow!("no clip #{n} in {} ({} clips)", dir.display(), v.len()))?;
    load_clip(&p.1, renderer)
}

// ------------------------------------------------------------------ QA script (STILWATER_REPLAY170_QA)

/// "T action;T action;..." with T = seconds since the QA run started (STILWATER_QA_LIVE clock, else since the first frame).
/// actions: rec | stop | buf | save | edit | load | seek:S (clip s) | play | pause | speed:I | cam:game|free|orbit|follow|tripod|shot |
///   orbit:yaw,pitch,dist | follow:yawoff,height,dist | tripod:dx,dy,dz (from the target) | target:N (Nth nearest to the camera) |
///   kf:S,dx,dy,dz[,fov] (key at clip time S, camera at target(S)+d looking at it) | fov:F | dof:0/1 | lb:0/1 | tod:H | ui:0/1 |
///   shot:LABEL (clean jpg -> out/s170/dir170/LABEL.jpg) | shotui:LABEL | export:FPS,SECS | exit
struct Qa { steps: Vec<(f32, String)>, i: usize, t0: Option<f32> }
impl Qa {
    fn from_env() -> Option<Qa> {
        let v = std::env::var("STILWATER_REPLAY170_QA").ok()?;
        let mut steps: Vec<(f32, String)> = v.split(';').filter_map(|s| { let s = s.trim(); let (t, a) = s.split_once(' ')?; Some((t.trim().parse().ok()?, a.trim().to_string())) }).collect();
        steps.sort_by(|a, b| a.0.total_cmp(&b.0));
        log::info!("replay170 QA: {} steps", steps.len());
        Some(Qa { steps, i: 0, t0: None })
    }
}

fn qa_step(s: &mut St, game_cam: &FlyCamera, renderer: &mut sr_render::Renderer) {
    let Some(mut qa) = s.qa.take() else { return };
    let qt = crate::qa_live::QA_T145.load(std::sync::atomic::Ordering::Relaxed);
    if qa.t0.is_none() && (qt > 0 || std::env::var("STILWATER_QA_LIVE").is_err()) { qa.t0 = Some(s.clock - qt as f32 / 1000.0); }
    if let Some(t0) = qa.t0 {
        let t = s.clock - t0;
        while qa.i < qa.steps.len() && qa.steps[qa.i].0 <= t {
            let a = qa.steps[qa.i].1.clone();
            qa.i += 1;
            log::info!("replay170 QA t {t:.2}: {a}");
            qa_action(s, &a, game_cam, renderer);
        }
    }
    s.qa = Some(qa);
}

fn qa_action(s: &mut St, a: &str, game_cam: &FlyCamera, renderer: &mut sr_render::Renderer) {
    let (cmd, arg) = a.split_once(':').unwrap_or((a, ""));
    let nums: Vec<f32> = arg.split(',').filter_map(|v| v.trim().parse().ok()).collect();
    match cmd {
        "rec" => start_rec(s, false),
        "buf" => { finish_rec(s, false); start_rec(s, true); }
        "stop" | "save" => { let ring = s.rec.as_ref().is_some_and(|r| r.ring); finish_rec(s, ring && cmd == "save"); }
        "edit" => { if let Some(c) = s.last.clone() { open_editor(s, c, *game_cam); } else { log::warn!("replay170 QA: no clip to edit"); } }
        "load" => match load_newest(renderer) {
            Ok(c) => { if s.ed.is_some() { close_editor(s); s.restore_hour = None; } open_editor(s, Arc::new(c), *game_cam); }
            Err(e) => log::error!("replay170 QA load: {e:#}"),
        },
        "exit" => close_editor(s),
        "gameshot" => crate::fps70::request_shot(), // normal game frame (HUD) -> Screenshots/ (png)
        "f6" => { s.file_i += 1; s.want_edit = Some(s.file_i - 1); }
        "pad" => qa_pad_press171(arg), // main171: fake pad button (through app_pad)
        "stick" => qa_stick171(&nums), // main171: fake pad sticks lx,ly,rx,ry,lt,rt (held)
        _ => {
            let Some(ed) = s.ed.as_mut() else { log::warn!("replay170 QA: '{a}' needs the editor"); return };
            let t0 = ed.clip.t0();
            match cmd {
                "seek" => ed.t = (t0 + nums.first().copied().unwrap_or(0.0)).clamp(t0, ed.clip.t1()),
                "play" => ed.playing = true,
                "pause" => ed.playing = false,
                "speed" => ed.speed_i = (nums.first().copied().unwrap_or(7.0) as usize).min(SPEEDS.len() - 1),
                "cam" => {
                    let m = match arg { "game" => Mode::Game, "free" => Mode::Free, "orbit" => Mode::Orbit, "follow" => Mode::Follow, "tripod" => Mode::Tripod, _ => Mode::Shot };
                    set_mode(ed, m);
                }
                "orbit" if nums.len() >= 3 => { ed.orbit = (nums[0], nums[1], nums[2]); ed.mode = Mode::Orbit; }
                "follow" if nums.len() >= 3 => { ed.follow = (nums[0], nums[1], nums[2]); ed.mode = Mode::Follow; }
                "tripod" if nums.len() >= 3 => { if let Some(p) = target_point(ed, ed.t) { ed.tripod = p + Vec3::new(nums[0], nums[1], nums[2]); ed.mode = Mode::Tripod; } }
                "target" => {
                    let mut c = candidates(&ed.clip, ed.t);
                    let eye = ed.cur.pos;
                    c.sort_by(|a, b| a.2.distance_squared(eye).total_cmp(&b.2.distance_squared(eye)));
                    if let Some(x) = c.get(nums.first().copied().unwrap_or(0.0) as usize) { ed.target = Some((x.0, x.1)); log::info!("replay170 QA: target {:?} at {:.1?} ({} candidates)", (x.0, x.1), x.2, c.len()); }
                }
                "kf" if nums.len() >= 4 => {
                    let tk = t0 + nums[0];
                    if let Some(p) = target_point(ed, tk) {
                        let c = look(p + Vec3::new(nums[1], nums[2], nums[3]), p, nums.get(4).copied().unwrap_or(ed.fov));
                        add_key(ed, tk, c.pos, c.yaw_deg, c.pitch_deg, c.fov_y_deg);
                    }
                }
                "fov" => ed.fov = nums.first().copied().unwrap_or(60.0),
                "dof" => ed.dof = nums.first().is_some_and(|v| *v > 0.5),
                "lb" => ed.letterbox = nums.first().is_some_and(|v| *v > 0.5),
                "ui" => ed.ui = nums.first().is_some_and(|v| *v > 0.5),
                "tod" => ed.tod = nums.first().copied(),
                "audio" => { ed.v2.amode = nums.first().map_or(0, |v| *v as u8).min(4); stop_audio171(ed); log::info!("replay171 QA: audio mode {}", AMODES[ed.v2.amode as usize]); } // main171
                "shot" | "shotui" => ed.capture = Some((format!("{}/{arg}.jpg", shot_dir171()), cmd == "shotui")), // main171: shot dir
                "export" => { let fps = nums.first().copied().unwrap_or(30.0); let secs = nums.get(1).copied().unwrap_or(2.0); start_export(ed, ed.t, secs, fps); }
                _ => log::warn!("replay170 QA: unknown '{a}'"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn main171_audio_assemble_skips_pause() {
        let src: [Vec<i16>; 3] = std::array::from_fn(|_| (0..35i16).flat_map(|v| [v, v]).collect());
        let cue = |frame: u64| stilwater_audio::TapCue { frame, bus: 0, pos: None, vol: 1.0, secs: 0.1, looped: false };
        let a = assemble171(&[(0.0, 0), (0.5, 5), (1.0, 35)], 10, &src, &[cue(2), cue(20), cue(33)]);
        let l: Vec<i16> = a.stems[0].iter().step_by(2).copied().collect();
        assert_eq!(l, vec![0, 1, 2, 3, 4, 30, 31, 32, 33, 34]);
        let t: Vec<f32> = a.cues.iter().map(|c| (c.0 * 100.0).round() / 100.0).collect();
        assert_eq!(t, vec![0.2, 0.5, 0.8]);
    }
    #[test]
    fn dir170_quant_roundtrip() {
        let m = Mat4::from_scale_rotation_translation(Vec3::ONE, Quat::from_rotation_y(0.7) * Quat::from_rotation_x(-0.3), Vec3::new(0.3, 1.4, -0.2));
        let mut q = Vec::new();
        let sc = quant(&[m, Mat4::IDENTITY], &mut q);
        let back = dequant(&q[0], sc);
        assert!(m.abs_diff_eq(back, 1e-3), "{m:?} {back:?}");
    }
    #[test]
    fn dir170_shot_passes_keys() {
        let k = |t: f32, x: f32, yaw: f32| Key { t, pos: Vec3::new(x, 2.0, 0.0), yaw, pitch: -5.0, fov: 60.0 };
        let keys = [k(0.0, 0.0, 350.0), k(1.0, 4.0, 10.0), k(2.0, 6.0, 30.0)];
        let c = shot_cam(&keys, 1.0).unwrap();
        assert!((c.pos.x - 4.0).abs() < 1e-4 && (c.yaw_deg - 10.0).abs() < 1e-3, "{c:?}");
        let m = shot_cam(&keys, 0.5).unwrap();
        assert!(m.yaw_deg < 15.0 || m.yaw_deg > 345.0, "yaw wraps the short way: {}", m.yaw_deg);
    }
    #[test]
    fn dir170_jpeg_markers() {
        let (w, h) = (19u32, 11u32);
        let rgba: Vec<u8> = (0..w * h).flat_map(|i| [(i * 7) as u8, (i * 3) as u8, 200u8, 255u8]).collect();
        let j = jpeg_encode(w, h, &rgba, 90);
        assert_eq!(&j[..2], &[0xFF, 0xD8]);
        assert_eq!(&j[j.len() - 2..], &[0xFF, 0xD9]);
        assert!(j.len() > 600);
    }
}

// ------------------------------------------------------------------ main171 REPLAY171 (#309 replay v2)
// STILWATER_REPLAY171 (default ON, =0 = c170_1 editor): fixed export resolution (STILWATER_REPLAY171_RES, default 1920x1080,
// 'window' = old), recorded sound (STILWATER_REPLAY171_AUDIO=0 = none): the final game mix tapped in the mixer as 3 stems
// (sfx = Sfx+Ambient+Ui buses, voice = Voice bus, radio = Radio+Music buses) + one cue event per started sound (bus, 3D
// position, volume, length), aligned to the clip clock per recorded frame (pauses cut out). The editor plays it (M = mode),
// X export writes audio.wav (+ audio_sfx/voice/radio.wav + audio_cues.txt) beside the frames. Game pad drives the editor.
// The sound is what the GAME camera heard (no re-spatialisation from the editor camera: GUESSED good enough for a trailer).

use stilwater_audio::TapCue;

pub(crate) fn v2_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_REPLAY171").map_or(true, |v| v.trim() != "0"))
}
fn audio171_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| v2_on() && std::env::var("STILWATER_REPLAY171_AUDIO").map_or(true, |v| v.trim() != "0"))
}
fn export_res171() -> Option<(u32, u32)> {
    let v = std::env::var("STILWATER_REPLAY171_RES").unwrap_or_else(|_| "1920x1080".into());
    let v = v.trim().to_ascii_lowercase();
    if v == "window" || v == "0" { return None; }
    let (w, h) = v.split_once('x')?;
    Some((w.trim().parse::<u32>().ok()?.clamp(16, 7680), h.trim().parse::<u32>().ok()?.clamp(16, 4320)))
}
fn shot_dir171() -> String {
    std::env::var("STILWATER_REPLAY171_SHOTDIR").unwrap_or_else(|_| if v2_on() { "out/s171/main171".into() } else { "out/s170/dir170".into() })
}

pub struct Audio171 {
    rate: u32,
    t0: f32,               // clip time of stem frame 0
    stems: [Vec<i16>; 3],  // stereo interleaved: sfx, voice, radio
    cues: Vec<(f32, TapCue)>, // (clip time, cue)
}
const STEM_NAMES: [&str; 3] = ["sfx", "voice", "radio"];
const AMODES: [&str; 5] = ["ALL", "SFX", "VOICE", "RADIO", "OFF"];
fn bus_name171(b: u8) -> &'static str { match b { 0 => "sfx", 1 => "music", 2 => "radio", 3 => "ambient", 4 => "ui", 5 => "voice", _ => "?" } }

/// Builds the clip sound track from the per-frame (clip t, mixer frame) marks: each frame span gets the LAST
/// (span length) of mixer audio before its mark, so time the game spent paused (sim dt 0, audio running) is cut out.
fn assemble171(marks: &[(f32, u64)], rate: u32, src: &[Vec<i16>; 3], cues: &[TapCue]) -> Audio171 {
    let (t0, p0) = marks[0];
    let r = rate as f32;
    let tot = ((marks[marks.len() - 1].0 - t0) * r).round().max(0.0) as usize;
    let mut stems: [Vec<i16>; 3] = std::array::from_fn(|_| vec![0i16; tot * 2]);
    let src_frames = src[0].len() / 2;
    for w in marks.windows(2) {
        let ((ta, pa), (tb, pb)) = (w[0], w[1]);
        let d0 = (((ta - t0) * r).round().max(0.0) as usize).min(tot);
        let d1 = (((tb - t0) * r).round().max(0.0) as usize).min(tot);
        let n = d1.saturating_sub(d0);
        let seg = pb.saturating_sub(pa) as usize;
        let (s0, len) = if seg >= n { ((pb - p0) as usize - n, n) } else { ((pa - p0) as usize, seg) };
        let len = len.min(src_frames.saturating_sub(s0));
        if len == 0 { continue; }
        for (o, sv) in stems.iter_mut().zip(src) { o[d0 * 2..(d0 + len) * 2].copy_from_slice(&sv[s0 * 2..(s0 + len) * 2]); }
    }
    let mut cv = Vec::new();
    for c in cues {
        let i = marks.partition_point(|m| m.1 <= c.frame);
        if i == 0 || i >= marks.len() { continue; }
        let ((ta, pa), (tb, pb)) = (marks[i - 1], marks[i]);
        let n = (tb - ta) * r;
        let seg = (pb - pa) as f32;
        let t = if seg >= n { (tb - (pb - c.frame) as f32 / r).max(ta) } else { ta + (c.frame - pa) as f32 / r };
        cv.push((t, *c));
    }
    Audio171 { rate, t0, stems, cues: cv }
}

fn build_audio171(marks: &VecDeque<(f32, u64)>) -> Option<Arc<Audio171>> {
    let m: Vec<(f32, u64)> = marks.iter().copied().collect();
    if m.len() < 2 { return None; }
    let t = Instant::now();
    let (src, cues) = stilwater_audio::tap171_take(m[0].1, m[m.len() - 1].1)?;
    let rate = stilwater_audio::tap171_rate();
    let a = assemble171(&m, rate, &src, &cues);
    let gaps = m.windows(2).filter(|w| (w[1].1 - w[0].1) as f32 > (w[1].0 - w[0].0) * rate as f32 * 1.5 + 480.0).count();
    let mut per = [0usize; 6];
    for (_, c) in &a.cues { if let Some(x) = per.get_mut(c.bus as usize) { *x += 1; } }
    let peak = |v: &Vec<i16>| v.iter().fold(0i32, |m, s| m.max((*s as i32).abs())) as f32 / 32767.0;
    let secs = a.stems[0].len() as f32 / 2.0 / rate as f32;
    log::info!("replay171 audio: clip sound {secs:.2} s at {rate} Hz (frames {:.2} s), {} cues (sfx {} music {} radio {} ambient {} ui {} voice {}), stem peaks sfx {:.2} voice {:.2} radio {:.2}, {:.1} MB, {gaps} paused spans cut, built in {:.1} ms",
        m[m.len() - 1].0 - m[0].0, a.cues.len(), per[0], per[1], per[2], per[3], per[4], per[5], peak(&a.stems[0]), peak(&a.stems[1]), peak(&a.stems[2]),
        (a.stems[0].len() * 6) as f64 / 1048576.0, t.elapsed().as_secs_f64() * 1000.0);
    for (t, c) in a.cues.iter().take(40) { log::info!("replay171 cue: t {:.3} {} vol {:.2} len {:.2} s{} pos {:?}", t - a.t0, bus_name171(c.bus), c.vol, c.secs, if c.looped { " loop" } else { "" }, c.pos.map(|p| (p * 10.0).round() / 10.0)); }
    Some(Arc::new(a))
}

#[derive(Default)]
pub(crate) struct Ed171 {
    out: Option<stilwater_audio::AudioOutput>,
    voices: Vec<stilwater_audio::VoiceId>,
    play: Option<(f32, f32, Instant)>, // (clip t at start, speed, wall start)
    amode: u8,
    pad: [f32; 5], // lx, ly, rx, ry, rt - lt
}

fn stop_audio171(ed: &mut Ed) {
    if let Some(o) = ed.v2.out.as_ref() { for id in ed.v2.voices.drain(..) { o.stop(id); } }
    ed.v2.voices.clear();
    ed.v2.play = None;
}

fn audio_mode171(ed: &mut Ed) {
    ed.v2.amode = (ed.v2.amode + 1) % AMODES.len() as u8;
    stop_audio171(ed);
    let has = ed.clip.audio.is_some();
    ed.msg = (format!("audio {}{}", AMODES[ed.v2.amode as usize], if has { "" } else { " (this clip has no sound)" }), 2.0);
}

/// Editor sound: the clip stems play from the playhead while PLAY runs forward (pitch = speed: slow-mo sounds slow).
fn audio_sync171(ed: &mut Ed) {
    let Some(a) = ed.clip.audio.clone() else { return };
    let sp = SPEEDS[ed.speed_i];
    let want = ed.playing && ed.export.is_none() && sp > 0.0 && ed.v2.amode < 4;
    if !want { if ed.v2.play.is_some() { stop_audio171(ed); } return; }
    if let Some((t, s, at)) = ed.v2.play && (s - sp).abs() < 1e-4 && (t + at.elapsed().as_secs_f32() * s - ed.t).abs() < 0.25 { return; }
    stop_audio171(ed);
    let frame = ((ed.t - a.t0) * a.rate as f32).max(0.0) as usize;
    let amode = ed.v2.amode as usize;
    let out = ed.v2.out.get_or_insert_with(|| stilwater_audio::AudioOutput::start(stilwater_audio::AudioOutputConfig::default()));
    let mut ids = Vec::new();
    for (i, st) in a.stems.iter().enumerate() {
        if !(amode == 0 || amode == i + 1) || frame * 2 + 4 >= st.len() { continue; }
        let spec = stilwater_audio::VoiceSpec { pcm: st[frame * 2..].to_vec(), sample_rate: a.rate, volume: 1.0, pan: 0.0, position: None, loop_start: 0, loop_end: None, pitch: sp };
        match out.play_ex(spec, stilwater_audio::VoiceOpts { bus: stilwater_audio::Bus::Ui, ..Default::default() }) { Ok(id) => ids.push(id), Err(e) => log::warn!("replay171 audio: {e}") }
    }
    log::info!("replay171 audio: editor plays from {:.2} s at x{sp} ({} stems, mode {})", ed.t - ed.clip.t0(), ids.len(), AMODES[amode]);
    ed.v2.voices = ids;
    ed.v2.play = Some((ed.t, sp, Instant::now()));
}

fn cue_ticks171(ed: &Ed, fx: &dyn Fn(f32) -> f32, y: f32, px: f32, out: &mut Vec<sr_ui::UiQuad>) {
    let Some(a) = ed.clip.audio.as_ref() else { return };
    for (t, c) in a.cues.iter().take(4000) {
        let col = match c.bus { 5 => [0.3, 0.9, 1.0, 0.9], 1 | 2 => [1.0, 0.4, 0.9, 0.9], 3 => [0.6, 0.6, 0.6, 0.6], _ => [1.0, 1.0, 1.0, 0.8] };
        out.push(sr_ui::UiQuad::solid(fx(*t) - 0.75, y + px * 0.55, 1.5, px * 0.45, col));
    }
}

fn help171(ed: &Ed) -> String {
    let snd = match ed.clip.audio.as_ref() { Some(a) => format!("sound {} ({} cues)", AMODES[ed.v2.amode as usize], a.cues.len()), None => "no sound in this clip".into() };
    let res = sr_render::replay170::export_size171().map_or("window size".to_string(), |(w, h)| format!("{w}x{h}"));
    if crate::input_device::using_ps() { // pspad179
        return format!("M {snd}   export {res}   PAD: CROSS play  CIRCLE exit  SQUARE key  TRIANGLE camera  L1/R1 target  L2/R2 jog  d-pad scrub/speed  L3 DOF  R3 letterbox  SHARE UI  OPTIONS export");
    }
    format!("M {snd}   export {res}   PAD: A play  B exit  X key  Y camera  LB/RB target  LT/RT jog  d-pad scrub/speed  LS DOF  RS letterbox  BACK UI  START export")
}

fn write_wav171(path: &std::path::Path, pcm: &[i16], rate: u32) -> std::io::Result<()> {
    let data = (pcm.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend_from_slice(b"RIFF"); b.extend_from_slice(&(36 + data).to_le_bytes()); b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes()); b.extend_from_slice(&1u16.to_le_bytes()); b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes()); b.extend_from_slice(&(rate * 4).to_le_bytes()); b.extend_from_slice(&4u16.to_le_bytes()); b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data"); b.extend_from_slice(&data.to_le_bytes());
    for s in pcm { b.extend_from_slice(&s.to_le_bytes()); }
    std::fs::write(path, b)
}

/// X export: the clip sound from t_in for `secs` (= frames / fps) -> audio.wav (the editor's audio mode; OFF = all) + one wav
/// per stem + audio_cues.txt (seconds from the first exported frame). Written on a thread.
fn export_audio171(ed: &Ed, dir: &std::path::Path, t_in: f32, secs: f32) {
    let Some(a) = ed.clip.audio.clone() else { log::info!("replay171: export without sound (this clip has no audio track)"); return };
    let (dir, amode) = (dir.to_path_buf(), ed.v2.amode as usize);
    std::thread::spawn(move || {
        let t = Instant::now();
        let f0 = ((t_in - a.t0) * a.rate as f32).max(0.0) as usize;
        let n = (secs * a.rate as f32).round() as usize;
        let cut = |st: &Vec<i16>| { let mut v = vec![0i16; n * 2]; let a0 = (f0 * 2).min(st.len()); let b0 = ((f0 + n) * 2).min(st.len()); v[..b0 - a0].copy_from_slice(&st[a0..b0]); v };
        let stems: Vec<Vec<i16>> = a.stems.iter().map(cut).collect();
        let on = |k: usize| amode == 0 || amode >= 4 || amode == k + 1;
        let mix: Vec<i16> = (0..n * 2).map(|i| stems.iter().enumerate().filter(|(k, _)| on(*k)).map(|(_, s)| s[i] as i32).sum::<i32>().clamp(-32768, 32767) as i16).collect();
        let mut res = write_wav171(&dir.join("audio.wav"), &mix, a.rate).map_err(|e| e.to_string());
        for (k, nm) in STEM_NAMES.iter().enumerate() { if let Err(e) = write_wav171(&dir.join(format!("audio_{nm}.wav")), &stems[k], a.rate) { res = Err(e.to_string()); } }
        let mut txt = String::from("# t_s (from export frame 0)  bus  vol  len_s  loop  pos\n");
        let mut nc = 0;
        for (tc, c) in &a.cues {
            let te = tc - t_in;
            if te < -0.001 || te > secs { continue; }
            nc += 1;
            txt.push_str(&format!("{te:.3}  {}  {:.2}  {:.2}  {}  {:?}\n", bus_name171(c.bus), c.vol, c.secs, c.looped as u8, c.pos.map(|p| (p * 10.0).round() / 10.0)));
        }
        let _ = std::fs::write(dir.join("audio_cues.txt"), txt);
        let peak = mix.iter().fold(0i32, |m, s| m.max((*s as i32).abs())) as f32 / 32767.0;
        log::info!("replay171: export sound {:.2} s ({} frames @ {} Hz, mode {}) -> {}\\audio.wav + 3 stems, {nc} cues, peak {peak:.2}, {:?}, {:.0} ms",
            n as f32 / a.rate as f32, n, a.rate, AMODES[amode.min(4)], dir.display(), res, t.elapsed().as_secs_f64() * 1000.0);
    });
}

fn save_audio171(o: &mut Vec<u8>, a: &Audio171) {
    o.extend_from_slice(b"AUD1");
    wu32(o, a.rate);
    wf32(o, a.t0);
    wu32(o, (a.stems[0].len() / 2) as u32);
    for st in &a.stems { for v in st { o.extend_from_slice(&v.to_le_bytes()); } }
    wu32(o, a.cues.len() as u32);
    for (t, c) in &a.cues {
        wf32(o, *t);
        o.push(c.bus);
        o.push(c.pos.is_some() as u8 | (c.looped as u8) << 1);
        let p = c.pos.unwrap_or(Vec3::ZERO);
        for v in [p.x, p.y, p.z, c.vol, c.secs] { wf32(o, v); }
        wu64(o, c.frame);
    }
}

fn load_tail171(r: &mut Rd<'_>) -> Option<Audio171> {
    loop {
        let tag = r.b.get(r.p..r.p + 4)?;
        if tag == b"SR1 ".as_slice() { r.take(4).ok()?; let n = r.u32().ok()? as usize; r.take(n).ok()?; continue; }
        if tag != b"AUD1".as_slice() { return None; }
        r.take(4).ok()?;
        let rate = r.u32().ok()?;
        let t0 = r.f32().ok()?;
        let n = r.u32().ok()? as usize;
        let mut stems: [Vec<i16>; 3] = Default::default();
        for st in stems.iter_mut() { *st = r.take(n * 4).ok()?.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect(); }
        let nc = r.u32().ok()? as usize;
        let mut cues = Vec::with_capacity(nc);
        for _ in 0..nc {
            let t = r.f32().ok()?;
            let bus = r.u8().ok()?;
            let fl = r.u8().ok()?;
            let p = Vec3::new(r.f32().ok()?, r.f32().ok()?, r.f32().ok()?);
            let (vol, secs, frame) = (r.f32().ok()?, r.f32().ok()?, r.u64().ok()?);
            cues.push((t, TapCue { frame, bus, pos: (fl & 1 != 0).then_some(p), vol, secs, looped: fl & 2 != 0 }));
        }
        log::info!("replay171: clip sound loaded ({:.2} s at {rate} Hz, {} cues)", n as f32 / rate.max(1) as f32, cues.len());
        return Some(Audio171 { rate, t0, stems, cues });
    }
}

// ---- game pad (app_pad.rs hands the pad here while the editor is open)

#[derive(Clone, Copy, Default)]
struct QaPad171 { held: u32, pressed: u32, ax: [f32; 6], on: bool }
static QA_PAD171: Mutex<QaPad171> = Mutex::new(QaPad171 { held: 0, pressed: 0, ax: [0.0; 6], on: false });

/// QA only (STILWATER_REPLAY170_QA 'pad:' / 'stick:'): a fake pad frame for app_pad (None = use the real pad).
pub fn qa_pad171() -> Option<crate::input_device::PadFrame> {
    let mut g = QA_PAD171.lock().unwrap_or_else(|e| e.into_inner());
    if !g.on { return None; }
    let x = g.ax;
    let f = crate::input_device::PadFrame { connected: true, held: g.held | g.pressed, pressed: g.pressed, lx: x[0], ly: x[1], rx: x[2], ry: x[3], lt: x[4], rt: x[5] };
    g.pressed = 0;
    if x == [0.0; 6] && g.held == 0 { g.on = false; }
    Some(f)
}
fn qa_pad_press171(name: &str) {
    use crate::input_device as p;
    let b = match name.trim().to_ascii_uppercase().as_str() {
        "A" => p::A, "B" => p::B, "X" => p::X, "Y" => p::Y, "LB" => p::LB, "RB" => p::RB, "LS" => p::LS, "RS" => p::RS,
        "BACK" => p::BACK, "START" => p::START, "UP" => p::DPAD_UP, "DOWN" => p::DPAD_DOWN, "LEFT" => p::DPAD_LEFT, "RIGHT" => p::DPAD_RIGHT,
        _ => { log::warn!("replay171 QA: unknown pad button {name}"); return; }
    };
    let mut g = QA_PAD171.lock().unwrap_or_else(|e| e.into_inner());
    g.pressed |= b;
    g.on = true;
}
fn qa_stick171(n: &[f32]) {
    let mut g = QA_PAD171.lock().unwrap_or_else(|e| e.into_inner());
    for (i, v) in g.ax.iter_mut().enumerate() { *v = n.get(i).copied().unwrap_or(0.0).clamp(-1.0, 1.0); }
    g.on = true;
}

/// main171: pad while the editor is open. Layout (GUESSED, Rockstar-Editor-like): A play/pause, B exit, X keyframe, Y next camera,
/// LB / RB previous / next target, d-pad left/right -1 / +1 s, up/down speed, LT / RT jog backward / forward (paused),
/// left stick move (like WASD), right stick look / orbit, LS click depth of field, RS click letterbox, BACK hide UI, START export.
pub fn pad171(f: &crate::input_device::PadFrame) {
    use crate::input_device as p;
    with(|s| {
        let close = {
            let Some(ed) = s.ed.as_mut() else { return };
            let pr = |b: u32| f.pressed & b != 0;
            let mut acts: Vec<&str> = Vec::new();
            let map: [(u32, KeyCode, &str); 12] = [
                (p::A, KeyCode::Space, "A play/pause"), (p::X, KeyCode::KeyK, "X keyframe"), (p::LB, KeyCode::KeyZ, "LB prev target"), (p::RB, KeyCode::KeyC, "RB next target"),
                (p::DPAD_LEFT, KeyCode::ArrowLeft, "d-pad left -1 s"), (p::DPAD_RIGHT, KeyCode::ArrowRight, "d-pad right +1 s"), (p::DPAD_UP, KeyCode::ArrowUp, "d-pad up speed+"),
                (p::DPAD_DOWN, KeyCode::ArrowDown, "d-pad down speed-"), (p::LS, KeyCode::KeyF, "LS depth of field"), (p::RS, KeyCode::KeyL, "RS letterbox"),
                (p::BACK, KeyCode::KeyH, "BACK hide UI"), (p::START, KeyCode::KeyX, "START export")];
            for (b, k, n) in map { if pr(b) { ed_key(ed, k, false, false); acts.push(n); } }
            if pr(p::Y) {
                let next = match ed.mode { Mode::Game => Mode::Free, Mode::Free => Mode::Orbit, Mode::Orbit => Mode::Follow, Mode::Follow => Mode::Tripod, Mode::Tripod => if ed.keys.is_empty() { Mode::Game } else { Mode::Shot }, Mode::Shot => Mode::Game };
                set_mode(ed, next);
                acts.push("Y next camera");
            }
            let dz = |v: f32| if v.abs() < 0.12 { 0.0 } else { v };
            ed.v2.pad = [dz(f.lx), dz(f.ly), dz(f.rx), dz(f.ry), dz(f.rt) - dz(f.lt)];
            if !acts.is_empty() {
                log::info!("replay171 pad: {} -> t {:.2} cam {} speed x{} keys {} playing {} dof {} letterbox {}", acts.join(", "), ed.t - ed.clip.t0(), MODE_NAMES[mode_ix(ed.mode)], SPEEDS[ed.speed_i], ed.keys.len(), ed.playing, ed.dof, ed.letterbox);
            }
            pr(p::B)
        };
        if close { log::info!("replay171 pad: B -> editor closed"); close_editor(s); }
    });
}

/// Right stick look / orbit + trigger jog (paused), once per frame.
fn pad_after171(ed: &mut Ed, dt: f32) {
    let p = ed.v2.pad;
    if p[2] != 0.0 || p[3] != 0.0 {
        let (yaw, pitch) = (-p[2] * 120.0 * dt, p[3] * 80.0 * dt);
        match ed.mode {
            Mode::Free => ed.free.rotate(yaw, pitch),
            Mode::Orbit => { ed.orbit.0 += yaw; ed.orbit.1 = (ed.orbit.1 - pitch).clamp(-80.0, 80.0); }
            Mode::Follow => { ed.follow.0 += yaw; ed.follow.1 = (ed.follow.1 - pitch * 0.05).clamp(-2.0, 20.0); }
            _ => {}
        }
    }
    if p[4] != 0.0 && !ed.playing && ed.export.is_none() {
        ed.t = (ed.t + p[4] * 2.0 * dt).clamp(ed.clip.t0(), ed.clip.t1());
    }
}
