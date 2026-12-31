// SPDX-License-Identifier: Apache-2.0
//! perf15: frame-time diagnostics for the periodic hitch.
//!
//! * `Hitch` times named sections of `Running::frame`. Any frame whose CPU time
//!   or wall time (begin to begin) is over 33 ms logs one `HITCH` line with the
//!   sections that cost more than 0.5 ms. Every 5 s a `perf15 stat` line gives
//!   fps, the worst frame and the number of frames over 33 / 50 ms.
//! * `sub(name, ms)` lets deeper code (world streaming, far layer) add detail
//!   to the current frame's HITCH line.
//! * `STILWATER_PERF_LIVE=<secs>`: a scripted live run (walk mode, stand, walk,
//!   turn, stand) that ends the game after <secs> of gameplay.

use std::cell::RefCell;
use std::collections::HashSet;
use std::time::Instant;
use winit::keyboard::KeyCode;

thread_local! { static SUB: RefCell<Vec<(&'static str, f32)>> = const { RefCell::new(Vec::new()) }; }

/// Add a detail timing (ms) to the current frame's HITCH line.
pub fn sub(name: &'static str, ms: f32) {
    if ms >= 0.02 { // perf21: keep small ones too (window averages); HITCH line still prints >= 0.5
        SUB.with(|s| s.borrow_mut().push((name, ms)));
    }
}

/// cpu146: detail lap - adds the time since `*t` to `name` (see `sub`) and restarts `*t`.
#[inline]
pub fn lap146(name: &'static str, t: &mut Instant) { let n = Instant::now(); sub(name, (n - *t).as_secs_f32() * 1000.0); *t = n; }

/// perf21: add `ms` to a (name, sum) accumulator list.
fn acc_add(acc: &mut Vec<(&'static str, f64)>, name: &'static str, ms: f32) {
    if let Some(e) = acc.iter_mut().find(|e| e.0 == name) { e.1 += ms as f64; } else { acc.push((name, ms as f64)); }
}

pub struct Hitch {
    t0: Instant,
    last: Instant,
    prev_begin: Option<Instant>,
    secs: Vec<(&'static str, f32)>,
    frame: u64,
    win: Instant,
    win_frames: u32,
    win_max: f32,
    win_33: u32,
    win_50: u32,
    total_frames: u64,
    total_33: u64,
    total_50: u64,
    total_max: f32,
    started: Instant,
    acc: Vec<(&'static str, f64)>, // perf21: per-section ms sums over the stat window
    win_ft: Vec<f32>, // perf38: frame times (worst of cpu/wall) of the stat window
    run_ft: Vec<f32>, // perf38: frame times of the whole run (warm frames)
    run_acc: Vec<(&'static str, f64)>, // perf38: per-section sums over the whole run
}

/// perf38: (p50, p99) of a frame-time list.
fn pct(v: &mut [f32]) -> (f32, f32) {
    if v.is_empty() { return (0.0, 0.0); }
    v.sort_unstable_by(|a, b| a.total_cmp(b));
    let at = |q: f32| v[((v.len() - 1) as f32 * q).round() as usize];
    (at(0.5), at(0.99))
}

/// world175 QA (#314): STILWATER_FT175=<csv file under out/>: every frame as 'epoch ms, frame ms, build slots held (0..2)', written every ~2 s.
fn ft175(ms: f32) {
    struct F { path: std::path::PathBuf, buf: String, last: Instant, slot_t: Instant, slots: u8 }
    static P: std::sync::OnceLock<Option<std::sync::Mutex<F>>> = std::sync::OnceLock::new();
    let Some(p) = P.get_or_init(|| {
        let v = std::env::var("STILWATER_FT175").ok().filter(|v| !v.trim().is_empty())?;
        let path = std::path::Path::new("out").join(v.trim());
        let _ = std::fs::write(&path, "");
        Some(std::sync::Mutex::new(F { path, buf: String::new(), last: Instant::now(), slot_t: Instant::now() - std::time::Duration::from_secs(1), slots: 0 }))
    }) else { return };
    let Ok(mut f) = p.lock() else { return };
    if f.slot_t.elapsed().as_secs_f32() > 0.5 {
        f.slot_t = Instant::now();
        f.slots = ["../claude_ipc/build.slot1", "../claude_ipc/build.slot2"].iter().filter(|d| std::path::Path::new(d).exists()).count() as u8;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let s = f.slots;
    f.buf += &format!("{now},{ms:.2},{s}\n");
    if f.last.elapsed().as_secs_f32() > 2.0 {
        f.last = Instant::now();
        let b = std::mem::take(&mut f.buf);
        let path = f.path.clone();
        std::thread::spawn(move || { use std::io::Write; if let Ok(mut o) = std::fs::OpenOptions::new().append(true).open(path) { let _ = o.write_all(b.as_bytes()); } });
    }
}

impl Default for Hitch {
    fn default() -> Self {
        let now = Instant::now();
        Self { t0: now, last: now, prev_begin: None, secs: Vec::with_capacity(32), frame: 0, win: now, win_frames: 0, win_max: 0.0, win_33: 0, win_50: 0, total_frames: 0, total_33: 0, total_50: 0, total_max: 0.0, started: now, acc: Vec::with_capacity(64), win_ft: Vec::with_capacity(4096), run_ft: Vec::with_capacity(1 << 16), run_acc: Vec::with_capacity(64) }
    }
}

impl Hitch {
    pub fn begin(&mut self) {
        let now = Instant::now();
        // time spent outside frame() (event loop, window messages) since the last end
        let outside = (now - self.last).as_secs_f32() * 1000.0;
        self.secs.clear();
        if self.prev_begin.is_some() && outside >= 0.5 {
            self.secs.push(("outside", outside));
        }
        self.t0 = now;
        self.last = now;
    }

    /// Close the section that started at the previous lap / begin.
    pub fn lap(&mut self, name: &'static str) {
        let now = Instant::now();
        let ms = (now - self.last).as_secs_f32() * 1000.0;
        self.last = now;
        if crate::mem147::pf_on() { crate::mem147::pf_lap(name); } // perf147 MEM147=2 diag
        crate::heap148::lap(name); // mem148 HEAP148 diag
        acc_add(&mut self.acc, name, ms); // perf21
        if ms >= 0.5 {
            self.secs.push((name, ms));
        }
    }

    pub fn end(&mut self, loaded: usize, queue: usize) {
        let now = Instant::now();
        let cpu = (now - self.t0).as_secs_f32() * 1000.0;
        let wall = self.prev_begin.map_or(cpu, |p| (self.t0 - p).as_secs_f32() * 1000.0 + 0.0);
        self.prev_begin = Some(self.t0);
        self.last = now;
        if crate::mem147::pf_on() { crate::mem147::pf_frame(); } // perf147 MEM147=2 diag
        self.frame += 1;
        ft175(cpu.max(wall)); // world175 QA: STILWATER_FT175
        let mut subs = SUB.with(|s| std::mem::take(&mut *s.borrow_mut()));
        // perf21: renderer split (prepare/acquire/encode/submit/present) of this frame
        let r = sr_render::last_cpu_ms();
        for (n, v) in [("r.prep", r[0]), ("r.acquire", r[1]), ("r.encode", r[2]), ("r.submit", r[3]), ("r.present", r[4])] { if v >= 0.02 { subs.push((n, v)); } }
        let e = sr_render::last_enc_ms(); // perf38: encode split
        for (n, v) in [("e.shadow", e[0]), ("e.main", e[1]), ("e.overlay", e[2]), ("e.finish", e[3]), ("e.join", e[4])] { if v >= 0.02 { subs.push((n, v)); } } // perf39: + overlay
        let c = sr_render::last_cmds(); // perf39: command counts (per frame averages in the stat lines)
        for (n, v) in [("c.wmesh", c[0]), ("c.wtex", c[1]), ("c.wnrm", c[2]), ("c.wdraw", c[3]), ("c.einst", c[4]), ("c.etex", c[5]), ("c.edraw", c[6]), ("c.shdraw", c[7])] { if v > 0 { subs.push((n, v as f32)); } }
        acc_add(&mut self.acc, "CPU", cpu);
        for (n, ms) in &subs { acc_add(&mut self.acc, n, *ms); }
        subs.retain(|e| e.1 >= 0.5);
        let worst = cpu.max(wall);
        let warm = self.started.elapsed().as_secs_f32() > 2.0;
        if warm {
            self.total_frames += 1;
            self.win_frames += 1;
            self.win_max = self.win_max.max(worst);
            self.total_max = self.total_max.max(worst);
            if worst > 33.0 { self.win_33 += 1; self.total_33 += 1; }
            if worst > 50.0 { self.win_50 += 1; self.total_50 += 1; }
            self.win_ft.push(worst); // perf38
            self.run_ft.push(worst);
        }
        if worst > 33.0 {
            let mut s = String::new();
            for (n, ms) in &self.secs { s += &format!(" {n}={ms:.1}"); }
            if !subs.is_empty() {
                s += " |";
                for (n, ms) in &subs { s += &format!(" {n}={ms:.1}"); }
            }
            log::warn!("HITCH frame {} cpu {cpu:.1} ms (prev wall {wall:.1}) chunks {loaded} queue {queue}:{s}", self.frame);
            if worst > 150.0 && crate::mem147::on() { log::warn!("{}", crate::mem147::line("hitch")); } // perf147 MEM147 diag
        }
        let el = self.win.elapsed().as_secs_f32();
        if el >= 5.0 {
            if crate::mem147::on() { log::info!("{}", crate::mem147::line("5s")); } // perf147 MEM147 diag
            if crate::mem147::pf_on() { log::info!("{}", crate::mem147::pf_report()); } // perf147 MEM147=2 diag
            if crate::heap148::on() { log::info!("{}", crate::heap148::report()); } // mem148 HEAP148 diag
            log::info!("perf15 stat: {:.0} fps over {el:.1} s, max {:.1} ms, >33ms {}, >50ms {} (run total: {} frames, max {:.1}, >33 {}, >50 {})",
                self.win_frames as f32 / el, self.win_max, self.win_33, self.win_50, self.total_frames, self.total_max, self.total_33, self.total_50);
            // perf21: average ms per frame of every section / sub over the window (>= 0.05 ms)
            let nf = self.win_frames.max(1) as f64;
            let mut line = String::new();
            for (n, v) in &self.acc { let a = v / nf; if a >= 0.05 { line += &format!(" {n}={a:.2}"); } }
            log::info!("perf21 avg ms/frame:{line}");
            // perf38: window + run percentiles, run-average sections (frame time = max(cpu, wall))
            let (p50, p99) = pct(&mut self.win_ft);
            let mut rf = self.run_ft.clone();
            let (r50, r99) = pct(&mut rf);
            let ravg = if rf.is_empty() { 0.0 } else { rf.iter().map(|&x| x as f64).sum::<f64>() / rf.len() as f64 };
            for (n, v) in &self.acc { acc_add(&mut self.run_acc, n, *v as f32); }
            let rn = rf.len().max(1) as f64;
            let mut rl = String::new();
            for (n, v) in &self.run_acc { let a = v / rn; if a >= 0.05 { rl += &format!(" {n}={a:.2}"); } }
            log::info!("perf38 win p50 {p50:.2} p99 {p99:.2} | run n {} avg {ravg:.2} p50 {r50:.2} p99 {r99:.2} max {:.1} |{rl}", rf.len(), self.total_max);
            self.win_ft.clear();
            self.acc.clear();
            self.win = Instant::now();
            self.win_frames = 0;
            self.win_max = 0.0;
            self.win_33 = 0;
            self.win_50 = 0;
        }
    }
}

/// `STILWATER_PERF_LIVE=<secs>` scripted live run.
#[derive(Default)]
pub struct Live {
    secs: Option<f32>,
    init: bool,
    fly: f32,
    t: f32,
    toggled: u32,
    logged: i32,
}

const MANAGED: [KeyCode; 4] = [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyD, KeyCode::ShiftLeft];

impl Live {
    /// Returns true when the run is over. `blocked` = menu / cutscene.
    pub fn frame(&mut self, dt: f32, blocked: bool, keys: &mut HashSet<KeyCode>, player: &mut crate::player::Player, camera: &mut sr_render::FlyCamera) -> bool {
        if !self.init {
            self.init = true;
            self.secs = std::env::var("STILWATER_PERF_LIVE").ok().and_then(|v| v.trim().parse().ok());
            if let Some(s) = self.secs {
                log::info!("perf15: live run for {s} s of gameplay");
                let hard = s as u64 + 60;
                std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_secs(hard)); log::error!("perf15: watchdog exit"); crate::exit147(4); });
            }
        }
        let Some(end) = self.secs else { return false };
        let walk = std::env::var("STILWATER_PERF_FLY").is_err();
        if walk && !blocked && !player.active && self.toggled < 3 {
            self.fly += dt;
            if self.fly > 2.0 { player.toggle(camera); self.toggled += 1; self.fly = 0.0; log::info!("perf15: walk mode on ({})", player.active); }
        }
        if blocked { return false; }
        self.t += dt;
        let t = self.t;
        for k in MANAGED { keys.remove(&k); }
        // 0-25% stand, 25-55% walk (+ turns), 55-70% run, rest stand
        let f = t / end;
        // perf24: STILWATER_PERF_FLY + STILWATER_PERF_FLYSPEED=<m/s>: glide the camera along the
        // start look (flat) from 15% to 90% of the run = streaming at driving speed.
        if !walk && let Some(v) = std::env::var("STILWATER_PERF_FLYSPEED").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
            if (0.15..0.90).contains(&f) {
                let mut d = camera.forward();
                d.y = 0.0;
                camera.pos += d.normalize_or_zero() * v * dt.min(0.1);
            }
        } else if (0.25..0.70).contains(&f) {
            keys.insert(KeyCode::KeyW);
            if (0.35..0.38).contains(&f) { keys.insert(KeyCode::KeyA); }
            if (0.45..0.48).contains(&f) { keys.insert(KeyCode::KeyD); }
            if f >= 0.55 { keys.insert(KeyCode::ShiftLeft); }
        }
        if t as i32 / 10 != self.logged { self.logged = t as i32 / 10; log::info!("perf15: live t={t:.0} pos {:?}", if player.active { player.position() } else { camera.pos }); }
        if t >= end { for k in MANAGED { keys.remove(&k); } log::info!("perf15: live run done"); return true; }
        false
    }
}
