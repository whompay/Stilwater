//! director70 (SR1_ISSUES #70, USER s125 go): GTA-style director / photo mode, v1 start.
//! Shift+F10 turns it on (trainer184: F10 alone is the trainer), F10 / Shift+F10 / Esc leave it (SR1 free roam, not in menus). OFF = no gameplay code path changes (every hook
//! checks `on()` first and returns the old value). Own free camera; the game camera, player and
//! world keep their state underneath.
//!
//! Keys while ON:
//!   WASD move, Space/E up, Ctrl/Q down, Shift fast, Alt slow, mouse look (Tab = capture)
//!   mouse wheel or [ ] = FOV, - / = = camera speed
//!   P = pause world, N = step one frame (while paused), , / . = slow-mo slower / faster
//!   T / G (hold) = time of day forward / back, H = hide HUD, F12 = screenshot
//!   J = write repro (camera, player, hour, mission) to director_repro.txt next to the exe
//!   Esc / F10 = back to the game camera
//! dev144 (#70 #147 v1 finish): on-screen overlay (state + keys, O = hide it), L = load the LAST block of
//!   director_repro.txt (camera, player, hour, mission), Y / U = weather slider down / up (haze .. fog + overcast),
//!   C = spawn a car / V = spawn a ped at the crosshair, M = mission creator (mission_creator.rs, keys 1-6).
//!   The actions that need the game state run in app/dir144.rs (take_actions).
use glam::Vec3;
use sr_render::FlyCamera;
use std::collections::HashSet;
use std::sync::Mutex;
use winit::keyboard::KeyCode;

const SCALES: [f32; 6] = [1.0, 0.5, 0.25, 0.1, 0.05, 0.02];
const MOUSE_DEG_PER_PIXEL: f32 = 0.12;

struct State {
    cam: FlyCamera,
    keys: HashSet<KeyCode>,
    paused: bool,
    step: bool,
    scale_i: usize,
    hour_delta: f32,
    repro: bool,
    title_dirty: bool,
    weather: f32,        // dev144: 0 = as the game (no change) .. 1 = thick fog + overcast
    overlay: bool,       // dev144: on-screen panel (O)
    msg: (String, f32),  // dev144: last action result + seconds left on screen
    creator: bool,       // dev144: mission creator keys 1-6 (M)
    actions: Vec<Action>, // dev144: for app/dir144.rs
    hour: f32,           // dev144: shown in the overlay (set by dir144)
}

/// dev144: director actions that need the game (run by app/dir144.rs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action { LoadRepro, SpawnCar, SpawnPed, Creator(u8) }

static ST: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    ST.lock().unwrap_or_else(|e| e.into_inner()).as_mut().map(f)
}

pub fn on() -> bool { ST.lock().unwrap_or_else(|e| e.into_inner()).is_some() }

/// Shift+F10: enter from the current game camera / leave.
pub fn toggle(game_cam: &FlyCamera) {
    let mut g = ST.lock().unwrap_or_else(|e| e.into_inner());
    if g.take().is_some() {
        log::info!("director70: OFF");
    } else {
        let mut cam = *game_cam;
        cam.speed = 8.0;
        *g = Some(State { cam, keys: HashSet::new(), paused: false, step: false, scale_i: 0, hour_delta: 0.0, repro: false, title_dirty: true, weather: WEATHER144.with_mut_get(), overlay: true, msg: (String::new(), 0.0), creator: false, actions: Vec::new(), hour: 12.0 }); // dev144
        log::info!("director70: ON at {:?} yaw {:.1} pitch {:.1}", cam.pos, cam.yaw_deg, cam.pitch_deg);
    }
}

pub fn off() { if ST.lock().unwrap_or_else(|e| e.into_inner()).take().is_some() { log::info!("director70: OFF"); } }

/// Keyboard while ON. Returns true = the key was eaten (the game never sees it).
/// Keys the app should still handle (Tab, H, F1, F12, F10, Esc) return false.
pub fn key(code: KeyCode, pressed: bool, repeat: bool) -> bool {
    with(|s| {
        if matches!(code, KeyCode::Tab | KeyCode::KeyH | KeyCode::F1 | KeyCode::F12 | KeyCode::F10 | KeyCode::Escape) { return false; }
        if pressed { s.keys.insert(code); } else { s.keys.remove(&code); }
        if pressed && !repeat {
            match code {
                KeyCode::KeyP => { s.paused = !s.paused; s.title_dirty = true; log::info!("director70: paused {}", s.paused); }
                KeyCode::KeyN if s.paused => s.step = true,
                KeyCode::Comma => { s.scale_i = (s.scale_i + 1).min(SCALES.len() - 1); s.title_dirty = true; }
                KeyCode::Period => { s.scale_i = s.scale_i.saturating_sub(1); s.title_dirty = true; }
                KeyCode::BracketLeft => fov(s, -5.0),
                KeyCode::BracketRight => fov(s, 5.0),
                KeyCode::Minus => { s.cam.speed = (s.cam.speed / 1.5).max(0.5); s.title_dirty = true; }
                KeyCode::Equal => { s.cam.speed = (s.cam.speed * 1.5).min(200.0); s.title_dirty = true; }
                KeyCode::KeyJ => s.repro = true,
                KeyCode::KeyL => s.actions.push(Action::LoadRepro), // dev144
                KeyCode::KeyC => s.actions.push(Action::SpawnCar), // dev144
                KeyCode::KeyV => s.actions.push(Action::SpawnPed), // dev144
                KeyCode::KeyY => { s.weather = ((s.weather - 0.1) * 10.0).round().max(0.0) / 10.0; WEATHER144.set(s.weather); } // dev144
                KeyCode::KeyU => { s.weather = ((s.weather + 0.1) * 10.0).round().min(10.0) / 10.0; WEATHER144.set(s.weather); } // dev144
                KeyCode::KeyO => s.overlay = !s.overlay, // dev144
                KeyCode::KeyM => { s.creator = !s.creator; s.msg = (format!("mission creator {}", if s.creator { "ON: keys 1-6" } else { "OFF" }), 4.0); } // dev144
                KeyCode::Digit1 | KeyCode::Digit2 | KeyCode::Digit3 | KeyCode::Digit4 | KeyCode::Digit5 | KeyCode::Digit6 | KeyCode::Digit7 | KeyCode::Digit8 if s.creator => { // dev144
                    let n = match code { KeyCode::Digit1 => 1, KeyCode::Digit2 => 2, KeyCode::Digit3 => 3, KeyCode::Digit4 => 4, KeyCode::Digit5 => 5, KeyCode::Digit6 => 6, KeyCode::Digit7 => 7, _ => 8 };
                    s.actions.push(Action::Creator(n));
                }
                _ => {}
            }
        }
        true
    }).unwrap_or(false)
}

fn fov(s: &mut State, d: f32) { s.cam.fov_y_deg = (s.cam.fov_y_deg + d).clamp(10.0, 120.0); s.title_dirty = true; }

pub fn wheel(steps: f32) { with(|s| fov(s, -steps * 3.0)); }

pub fn mouse(dx: f32, dy: f32, sens: f32, invert: bool) {
    with(|s| { let k = MOUSE_DEG_PER_PIXEL * sens; s.cam.rotate(-dx * k, -dy * k * if invert { -1.0 } else { 1.0 }); });
}

/// Once per frame with the REAL frame time (camera moves while the world is paused / slowed).
pub fn frame(raw_dt: f32) {
    with(|s| {
        let dt = raw_dt.clamp(0.0, 0.1);
        let k = |c: KeyCode| s.keys.contains(&c);
        let mut mv = Vec3::ZERO;
        if k(KeyCode::KeyW) || k(KeyCode::ArrowUp) { mv.z += 1.0; }
        if k(KeyCode::KeyS) || k(KeyCode::ArrowDown) { mv.z -= 1.0; }
        if k(KeyCode::KeyD) || k(KeyCode::ArrowRight) { mv.x += 1.0; }
        if k(KeyCode::KeyA) || k(KeyCode::ArrowLeft) { mv.x -= 1.0; }
        if k(KeyCode::Space) || k(KeyCode::KeyE) { mv.y += 1.0; }
        if k(KeyCode::ControlLeft) || k(KeyCode::ControlRight) || k(KeyCode::KeyQ) { mv.y -= 1.0; }
        let mut speed = s.cam.speed;
        if k(KeyCode::ShiftLeft) || k(KeyCode::ShiftRight) { speed *= 5.0; }
        if k(KeyCode::AltLeft) || k(KeyCode::AltRight) { speed *= 0.2; }
        if mv != Vec3::ZERO { s.cam.translate_local(mv.normalize() * speed * dt); }
        // 2 game hours per real second while held
        if k(KeyCode::KeyT) { s.hour_delta += 2.0 * dt; }
        if k(KeyCode::KeyG) { s.hour_delta -= 2.0 * dt; }
        s.msg.1 = (s.msg.1 - dt).max(0.0); // dev144
    });
}

/// Render camera override (None = OFF).
pub fn cam() -> Option<FlyCamera> { with(|s| s.cam) }

/// World freeze (OR-ed into the pause28 `paused`). A pending N step lets exactly one frame through.
pub fn freeze() -> bool {
    with(|s| if s.paused { if s.step { s.step = false; false } else { true } } else { false }).unwrap_or(false)
}

/// Slow motion: scales the frame dt (1.0 when OFF).
pub fn scale_dt(dt: f32) -> f32 { with(|s| dt * SCALES[s.scale_i]).unwrap_or(dt) }

pub fn take_hour_delta() -> Option<f32> {
    with(|s| { let d = std::mem::take(&mut s.hour_delta); (d != 0.0).then_some(d) }).flatten()
}

pub fn take_repro() -> bool { with(|s| std::mem::take(&mut s.repro)).unwrap_or(false) }

/// Window title text when something changed (None = no change / OFF).
pub fn take_title() -> Option<String> {
    with(|s| {
        if !std::mem::take(&mut s.title_dirty) { return None; }
        Some(format!("Stilwater - DIRECTOR  {}  x{}  fov {:.0}  speed {:.1}  (F10 exit, P pause, N step, ,/. slow-mo, T/G time, J repro, F12 shot)",
            if s.paused { "PAUSED" } else { "LIVE" }, SCALES[s.scale_i], s.cam.fov_y_deg, s.cam.speed))
    }).flatten()
}

/// J: append a repro block agents can load (--pos/--look like the P key log line).
pub fn write_repro(player: Option<Vec3>, hour: f32, mission: &str, mission_active: bool) {
    let Some(c) = cam() else { return };
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let text = format!(
        "--- director70 repro unix {secs}\ncamera: --pos {:.2} {:.2} {:.2} --look {:.1} {:.1}  fov {:.0}\nplayer: {}\nhour: {:.2}\nmission: {} (active {})\n",
        c.pos.x, c.pos.y, c.pos.z, c.yaw_deg, c.pitch_deg, c.fov_y_deg,
        player.map_or("none".into(), |p| format!("{:.2} {:.2} {:.2}", p.x, p.y, p.z)), hour, if mission.is_empty() { "-" } else { mission }, mission_active);
    let path = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("director_repro.txt"))).unwrap_or_else(|| "director_repro.txt".into());
    use std::io::Write;
    match std::fs::OpenOptions::new().create(true).append(true).open(&path).and_then(|mut f| f.write_all(text.as_bytes())) {
        Ok(()) => log::info!("director70: repro written to {}\n{text}", path.display()),
        Err(e) => log::error!("director70: repro {}: {e}", path.display()),
    }
}

// ---------------------------------------------------------------- dev144 (#70 #147 v1 finish)

/// dev144: the weather slider value survives F10 off/on (applied only while director is ON).
struct W144(std::sync::atomic::AtomicU32);
impl W144 {
    fn with_mut_get(&self) -> f32 { f32::from_bits(self.0.load(std::sync::atomic::Ordering::Relaxed)) }
    fn set(&self, v: f32) { self.0.store(v.to_bits(), std::sync::atomic::Ordering::Relaxed); }
}
static WEATHER144: W144 = W144(std::sync::atomic::AtomicU32::new(0));

/// dev144: queued actions (LoadRepro, spawns, creator keys) for app/dir144.rs.
pub fn take_actions() -> Vec<Action> { with(|s| std::mem::take(&mut s.actions)).unwrap_or_default() }
/// dev144: QA / dir144 can queue an action too.
pub fn push_action(a: Action) { with(|s| s.actions.push(a)); }
/// dev144: weather slider (None = director OFF -> the game look is untouched).
pub fn weather() -> Option<f32> { with(|s| s.weather) }
/// dev144: one line of feedback on the overlay (and in the log).
pub fn set_msg(m: impl Into<String>) { let m = m.into(); log::info!("dev144 director: {m}"); with(|s| s.msg = (m, 6.0)); }
pub fn set_hour(h: f32) { with(|s| s.hour = h); }
pub fn creator_on() -> bool { with(|s| s.creator).unwrap_or(false) }
/// dev144: L (load repro) puts the director camera there.
pub fn set_cam(pos: Vec3, yaw: f32, pitch: f32, fov: Option<f32>) {
    with(|s| { s.cam.pos = pos; s.cam.yaw_deg = yaw; s.cam.pitch_deg = pitch; if let Some(f) = fov { s.cam.fov_y_deg = f.clamp(10.0, 120.0); } s.title_dirty = true; });
}

/// dev144: the on-screen director panel (top left) + crosshair. Called from HudLayer::update (only while ON,
/// so a hidden HUD (H) hides it too = clean photos).
pub fn quads(hud: &sr_ui::Hud, w: u32, h: u32, out: &mut Vec<sr_ui::UiQuad>) {
    let Some(f) = hud.font_debug.as_ref().or(hud.font_big.as_ref()) else { return };
    let Some((paused, scale, fov, speed, weather, overlay, msg, creator, hour)) = with(|s| (s.paused, SCALES[s.scale_i], s.cam.fov_y_deg, s.cam.speed, s.weather, s.overlay, s.msg.clone(), s.creator, s.hour)) else { return };
    let (wf, hf) = (w as f32, h as f32);
    let px = (13.0 * hf / 540.0).clamp(11.0, 28.0);
    let lh = px * 1.25;
    // crosshair (spawn / place point)
    let c = [1.0, 1.0, 1.0, 0.85];
    out.push(sr_ui::UiQuad::solid(wf * 0.5 - px * 0.6, hf * 0.5 - 1.0, px * 1.2, 2.0, c));
    out.push(sr_ui::UiQuad::solid(wf * 0.5 - 1.0, hf * 0.5 - px * 0.6, 2.0, px * 1.2, c));
    let clock = format!("{:02}:{:02}", hour.rem_euclid(24.0) as u32, (hour.rem_euclid(24.0).fract() * 60.0) as u32);
    let mut lines: Vec<(String, [f32; 4])> = vec![(format!("DIRECTOR  {}  x{}  fov {:.0}  cam {:.1} m/s  {}  weather {:.0}%",
        if paused { "PAUSED" } else { "LIVE" }, scale, fov, speed, clock, weather * 100.0), [1.0, 0.85, 0.2, 1.0])];
    if overlay {
        for l in ["WASD move  Space/E up  Ctrl/Q down  Shift fast  Alt slow  Tab mouse",
                  "wheel or [ ] fov   - = cam speed   P pause   N step   , . slow-mo",
                  "T/G time   Y/U weather   H hide all   F12 screenshot",
                  "J save repro   L load repro   C car / V ped at the crosshair",
                  "M mission creator   O hide keys   F10 / Esc exit"] {
            lines.push((l.to_string(), [1.0, 1.0, 1.0, 1.0]));
        }
    } else {
        lines.push(("O = show keys".to_string(), [0.8, 0.8, 0.8, 1.0]));
    }
    if creator { for l in crate::mission_creator::overlay_lines() { lines.push((l, [0.55, 0.9, 1.0, 1.0])); } }
    if msg.1 > 0.0 && !msg.0.is_empty() {
        let mut cur = String::from(">");
        for word in msg.0.split(' ') { if cur.len() + word.len() > 66 { lines.push((std::mem::take(&mut cur), [0.5, 1.0, 0.5, 1.0])); cur.push(' '); } cur.push(' '); cur.push_str(word); }
        lines.push((cur, [0.5, 1.0, 0.5, 1.0]));
    }
    let width = lines.iter().map(|(l, _)| l.len()).max().unwrap_or(10) as f32 * px * 0.52 + px;
    out.push(sr_ui::UiQuad::solid(px * 0.5, px * 0.5, width.min(wf - px), lines.len() as f32 * lh + px * 0.5, [0.0, 0.0, 0.0, 0.55]));
    for (i, (l, col)) in lines.iter().enumerate() {
        sr_ui::text(out, f, l, px, px * 0.75 + i as f32 * lh, px, *col, sr_ui::Align::Left);
    }
}

/// dev144: weather slider on the scene lighting (call after the time-of-day sample, every frame while ON).
/// 0 = no change. GUESSED look: haze denser + fog closer, sun dimmed, sky / ambient towards overcast grey.
pub fn apply_weather(l: &mut sr_render::Lighting, base_density: f32, base_start: f32) {
    sr_render::clouds146::set_weather(weather().unwrap_or(0.0)); // sky146: Y/U slider -> Enhanced cloud coverage
    let Some(w) = weather() else { return };
    if w <= 0.0 { return; }
    let grey = |v: Vec3, k: f32| { let g = (v.x + v.y + v.z) / 3.0; v.lerp(Vec3::splat(g * 0.9 + 0.08), k) };
    let t = &mut l.tod;
    for s in t.sky.iter_mut() { *s = grey(*s, w); }
    for s in t.sky_blend.iter_mut() { *s = grey(*s, w); }
    t.light *= 1.0 - 0.8 * w;
    t.fill *= 1.0 - 0.5 * w;
    t.ambient = grey(t.ambient, w * 0.6) * (1.0 + 0.25 * w);
    t.haze = grey(t.haze, w);
    t.fog_color = grey(t.fog_color, w);
    t.fog_strength = t.fog_strength + (1.0 - t.fog_strength) * w;
    if t.fog_end_d > 0.0 { t.fog_end_d = t.fog_end_d * (1.0 - 0.9 * w) + 30.0 * w; t.fog_start_d *= 1.0 - 0.95 * w; }
    l.fog_density = base_density * (1.0 + 30.0 * w * w);
    l.fog_start = base_start * (1.0 - 0.9 * w);
}
