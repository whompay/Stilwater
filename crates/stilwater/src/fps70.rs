// SPDX-License-Identifier: Apache-2.0
//! settings70: FPS overlay (F1 cycles Off -> FPS -> Detailed; = Graphics > FPS Counter, saved as gfx_fps_counter).
//! Detailed: fps, frame ms (avg / worst), 1% low, update + render/present ms, frame-time graph (last ~2 s).
//! Position / size / graph / colours = tweak70 INTERFACE rows. Drawn by app.rs in SR2 mode (dev_frame);
//! SR1 keeps the sr-ui hud counter (FPS) + debug line (Detailed).

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Instant;

const N: usize = 240;

struct Stats {
    last: Option<Instant>,
    ms: [f32; N],
    head: usize,
    filled: usize,
    upd: f32,
    rnd: f32,
    // 0.5 s refreshed display values (readable numbers)
    shown: [f32; 6], // fps, avg ms, worst ms, 1% low fps, update ms, render ms
    acc: f32,
}

static S: Mutex<Stats> = Mutex::new(Stats { last: None, ms: [0.0; N], head: 0, filled: 0, upd: 0.0, rnd: 0.0, shown: [0.0; 6], acc: 0.0 });
/// settings71: short on-screen note (F12 screenshot saved), drawn by draw() for 2.5 s.
static TOAST71: Mutex<Option<(Instant, String)>> = Mutex::new(None);
/// mods176: the same short note for other messages.
pub fn toast176(msg: &str) { *TOAST71.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), msg.to_owned())); }
static CYCLE: AtomicBool = AtomicBool::new(false);
static SHOT: AtomicBool = AtomicBool::new(false);

/// F12 (SR2 mode): save the next frame to Screenshots/ next to the exe.
pub fn request_shot() { SHOT.store(true, Relaxed); }
pub fn take_shot() -> bool { SHOT.swap(false, Relaxed) }

/// Write a screenshot (PNG) on a worker thread.
pub fn save_shot(w: u32, h: u32, mut rgba: Vec<u8>) {
    if crate::bugrep176::take_frame(w, h, &mut rgba) { return; } // fix176 #149
    let dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("Screenshots"))).unwrap_or_else(|| "Screenshots".into());
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let path = dir.join(format!("stilwater_sr2_{secs}.png"));
    let _ = std::fs::create_dir_all(&dir);
    std::thread::spawn(move || match sr_render::save_png(&path, w, h, &rgba) {
        Ok(()) => { log::info!("settings70: screenshot {}", path.display()); *TOAST71.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), format!("Screenshot saved: Screenshots/{}", path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())))); } // settings71: on-screen note
        Err(e) => log::error!("settings70: screenshot {e:#}"),
    });
}

/// F1 pressed somewhere (sr2_map key / app): the app cycles Options.gfx.fps_counter next frame.
pub fn request_cycle() { CYCLE.store(true, Relaxed); }
pub fn take_cycle() -> bool { CYCLE.swap(false, Relaxed) }

fn lock() -> std::sync::MutexGuard<'static, Stats> { S.lock().unwrap_or_else(|e| e.into_inner()) }

/// Once per presented frame (real wall-clock frame time).
pub fn tick() {
    let now = Instant::now();
    let mut s = lock();
    if let Some(l) = s.last {
        let ms = (now - l).as_secs_f32() * 1000.0;
        let h = s.head;
        s.ms[h] = ms;
        s.head = (h + 1) % N;
        s.filled = (s.filled + 1).min(N);
        s.acc += ms;
        if s.acc >= 500.0 || s.shown[0] == 0.0 {
            s.acc = 0.0;
            let n = s.filled;
            let mut v: Vec<f32> = (0..n).map(|k| s.ms[(s.head + N - 1 - k) % N]).collect();
            // last ~1 s for fps / avg
            let mut t = 0.0;
            let mut k1 = 0;
            for x in &v { if t >= 1000.0 { break; } t += x; k1 += 1; }
            let avg = if k1 > 0 { t / k1 as f32 } else { 0.0 };
            let worst = v.iter().take(k1).cloned().fold(0.0f32, f32::max);
            v.sort_by(|a, b| b.total_cmp(a));
            let p99 = v.get((n / 100).min(n.saturating_sub(1))).copied().unwrap_or(avg);
            let (u, r) = (s.upd, s.rnd);
            s.shown = [if avg > 0.0 { 1000.0 / avg } else { 0.0 }, avg, worst, if p99 > 0.0 { 1000.0 / p99 } else { 0.0 }, u, r];
        }
    }
    s.last = Some(now);
}

/// Update (simulation) and render+present CPU ms of this frame (smoothed).
pub fn note(update_ms: f32, render_ms: f32) {
    let mut s = lock();
    s.upd += (update_ms - s.upd) * 0.1;
    s.rnd += (render_ms - s.rnd) * 0.1;
}

fn fps_colour(fps: f32) -> [f32; 4] {
    if !crate::tweak70::b("fps_colour") { return [1.0; 4]; }
    if fps >= 59.0 { [0.45, 1.0, 0.45, 1.0] } else if fps >= 30.0 { [1.0, 0.9, 0.3, 1.0] } else { [1.0, 0.4, 0.35, 1.0] }
}

/// Draw the overlay (`mode` 1 = FPS, 2 = Detailed; 0 = nothing).
pub fn draw(out: &mut Vec<sr_ui::UiQuad>, font: &sr_ui::FontAtlas, w: f32, h: f32, mode: u8) {
    { // settings71: screenshot toast (top centre, fades out)
        let mut t = TOAST71.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((at, msg)) = t.as_ref() {
            let age = at.elapsed().as_secs_f32();
            if age > 2.5 { *t = None; } else {
                let a = (2.5 - age).min(0.5) * 2.0;
                let px = ((h / 720.0).max(0.5) * 16.0).round();
                let n = out.len();
                sr_ui::text(out, font, msg, w * 0.5, h * 0.06, px, [1.0, 1.0, 1.0, a], sr_ui::Align::Center);
                let (l, r) = out[n..].iter().fold((f32::MAX, 0.0f32), |(l, r), q| (l.min(q.pos[0]), r.max(q.pos[0] + q.size[0])));
                if l < r { out.insert(n, sr_ui::UiQuad::solid(l - 10.0, h * 0.06 - 6.0, r - l + 20.0, px * 1.15 + 12.0, [0.0, 0.0, 0.0, 0.55 * a])); }
            }
        }
    }
    if mode == 0 { return; }
    let (shown, graph): ([f32; 6], Vec<f32>) = {
        let s = lock();
        let g = (0..s.filled.min(120)).rev().map(|k| s.ms[(s.head + N - 1 - k) % N]).collect();
        (s.shown, g)
    };
    let sc = (h / 720.0).max(0.5) * crate::tweak70::f("fps_size");
    let px = (18.0 * sc).round().max(9.0);
    let small = (14.0 * sc).round().max(8.0);
    let mut lines: Vec<(String, f32, [f32; 4])> = vec![(format!("{:.0} FPS", shown[0]), px, fps_colour(shown[0]))];
    if mode >= 2 {
        let grey = [0.86, 0.86, 0.86, 1.0];
        lines.push((format!("{:.2} ms  (worst {:.1})", shown[1], shown[2]), small, grey));
        lines.push((format!("1% low {:.0} FPS", shown[3]), small, fps_colour(shown[3])));
        lines.push((format!("update {:.1} ms  render {:.1} ms", shown[4], shown[5]), small, grey));
    }
    let gw = 200.0 * sc;
    let gh = if mode >= 2 && crate::tweak70::b("fps_graph") { 48.0 * sc } else { 0.0 };
    // measure: lay the text out at 0,0 then shift
    let mut tmp = Vec::new();
    let mut y = 0.0;
    let mut bw: f32 = if gh > 0.0 { gw } else { 0.0 };
    let mut spans = Vec::new();
    for (t, size, c) in &lines {
        let a = tmp.len();
        sr_ui::text(&mut tmp, font, t, 0.0, y, *size, *c, sr_ui::Align::Left);
        let right = tmp[a..].iter().map(|q| q.pos[0] + q.size[0]).fold(0.0f32, f32::max);
        bw = bw.max(right);
        spans.push((a, tmp.len()));
        y += size * 1.15;
    }
    let pad = 6.0 * sc;
    let bh = y + if gh > 0.0 { gh + pad } else { 0.0 };
    let m = 10.0 * sc;
    let pos = crate::tweak70::i("fps_pos");
    let x0 = if pos == 1 || pos == 3 { w - m - bw - 2.0 * pad } else { m };
    let y0 = if pos >= 2 { h - m - bh - 2.0 * pad } else { m };
    out.push(sr_ui::UiQuad::solid(x0, y0, bw + 2.0 * pad, bh + 2.0 * pad, [0.0, 0.0, 0.0, 0.5]));
    for mut q in tmp {
        q.pos[0] += x0 + pad;
        q.pos[1] += y0 + pad;
        out.push(q);
    }
    if gh > 0.0 && !graph.is_empty() {
        let (gx, gy) = (x0 + pad, y0 + pad + y + pad * 0.5);
        out.push(sr_ui::UiQuad::solid(gx, gy, gw, gh, [0.1, 0.1, 0.1, 0.6]));
        let top = 50.0f32; // ms at the top of the graph
        for (ms_line, c) in [(16.67f32, [0.45, 1.0, 0.45, 0.5]), (33.3, [1.0, 0.9, 0.3, 0.5])] {
            let ly = gy + gh - gh * (ms_line / top).min(1.0);
            out.push(sr_ui::UiQuad::solid(gx, ly, gw, 1.0, c));
        }
        let bwid = gw / 120.0;
        let off = 120 - graph.len();
        for (k, ms) in graph.iter().enumerate() {
            let bhh = (gh * (ms / top)).clamp(1.0, gh);
            let c = if *ms <= 17.5 { [0.45, 1.0, 0.45, 0.9] } else if *ms <= 34.0 { [1.0, 0.9, 0.3, 0.9] } else { [1.0, 0.4, 0.35, 0.95] };
            out.push(sr_ui::UiQuad::solid(gx + (off + k) as f32 * bwid, gy + gh - bhh, bwid.max(1.0), bhh, c));
        }
    }
    let _ = spans;
}
