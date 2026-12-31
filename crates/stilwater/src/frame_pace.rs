// SPDX-License-Identifier: Apache-2.0
//! motion12: 60 FPS frame pacing and the retail frame-time clamp.
//!
//! Retail SR1 (Xbox 360) clamps the per-frame time to a [min, max] pair stored
//! every frame at 0x827AA6D8. The stock minimum 1/30 s holds it at 30 FPS; the
//! community "Unlock FPS" patch (the recomp's SixtyFPS mod) writes min 0 and
//! max = the game's own limit `[0x8208A064]` = 1/15 s (VERIFIED in the loaded
//! image), so the game runs on real frame time up to the display's 60 Hz.
//! The engine does the same: every clock gets the real frame time clamped to
//! [0, 1/15 s], and frames are paced to 60 (vsync; plus a sleep limiter when
//! the monitor refreshes faster than the cap or vsync is off).
//!
//! Cap: `--fps N` or env `STILWATER_FPS=N` (default 0 = uncapped; coord13). Vsync is off by default (--vsync to enable).

use std::time::{Duration, Instant};

/// Retail per-frame maximum frame time `[0x8208A064]` (VERIFIED, 0.0666666).
pub const MAX_FRAME_TIME: f32 = 0.066_666_57;
/// Retail maximum frame time right after a load `[0x8202073C]` (VERIFIED 0.5; unused,
/// a load hitch is clamped to MAX_FRAME_TIME like any other frame).
#[allow(dead_code)]
pub const MAX_FRAME_TIME_AFTER_LOAD: f32 = 0.5;
/// Default frame cap (retail 360 with the SixtyFPS patch: vblank 60 Hz).
pub const DEFAULT_FPS: f32 = 0.0; // coord13: user: NEVER cap by default (0 = uncapped)

/// Frame clock + limiter + once-a-second statistics.
#[allow(dead_code)]
pub struct Pacer {
    /// Limiter period (None = vsync alone paces, or uncapped).
    period: Option<Duration>,
    deadline: Option<Instant>,
    last: Instant,
    pub cap: f32,
    pub refresh_hz: Option<f32>,
    /// Last frame's unclamped wall time (s).
    pub raw_dt: f32,
    /// Measured frames per second over the last window.
    pub fps: f32,
    n: u32,
    sum: f32,
    min: f32,
    max: f32,
    clamped: u32,
    win: Instant,
}

/// The cap from `--fps` (Some) or STILWATER_FPS, default 60.
pub fn cap_from(arg: Option<f32>) -> f32 {
    arg.or_else(|| std::env::var("STILWATER_FPS").ok().and_then(|v| v.trim().parse().ok()))
        .filter(|v: &f32| v.is_finite() && *v >= 0.0)
        .unwrap_or(DEFAULT_FPS)
}

impl Pacer {
    /// `cap` = frames per second (0 = uncapped); `vsync` = present waits for vblank;
    /// `refresh_hz` = monitor refresh if known.
    pub fn new(cap: f32, vsync: bool, refresh_hz: Option<f32>) -> Self {
        // With vsync on a ~cap Hz display the display paces; a second timer would beat against it.
        let display_paces = vsync && refresh_hz.is_some_and(|hz| hz <= cap + 1.5);
        let period = (cap > 0.0 && !display_paces).then(|| Duration::from_secs_f64(1.0 / cap as f64));
        log::info!(
            "motion12 pacing: cap {cap} fps, vsync {vsync}, monitor {}, limiter {}",
            refresh_hz.map_or("unknown".into(), |h| format!("{h:.2} Hz")),
            if period.is_some() { "on" } else { "off (display paces)" }
        );
        let now = Instant::now();
        Self { period, deadline: None, last: now, cap, refresh_hz, raw_dt: 0.0, fps: 0.0, n: 0, sum: 0.0, min: f32::MAX, max: 0.0, clamped: 0, win: now }
    }

    /// Frame start: the simulation dt (real time clamped to [0, MAX_FRAME_TIME]).
    pub fn begin(&mut self) -> f32 {
        let now = Instant::now();
        let raw = (now - self.last).as_secs_f32();
        self.last = now;
        self.raw_dt = raw;
        self.n += 1;
        self.sum += raw;
        self.min = self.min.min(raw);
        self.max = self.max.max(raw);
        if raw > MAX_FRAME_TIME {
            self.clamped += 1;
        }
        let el = (now - self.win).as_secs_f32();
        if el >= 1.0 {
            self.fps = self.n as f32 / el;
            log::info!(
                "motion12 fps: {:.1} dt avg {:.2} min {:.2} max {:.2} ms, {} frames clamped to 66.7 ms",
                self.fps,
                self.sum / self.n as f32 * 1000.0,
                self.min * 1000.0,
                self.max * 1000.0,
                self.clamped
            );
            self.n = 0;
            self.sum = 0.0;
            self.min = f32::MAX;
            self.max = 0.0;
            self.clamped = 0;
            self.win = now;
        }
        if raw.is_finite() { raw.clamp(0.0, MAX_FRAME_TIME) } else { 0.0 }
    }

    /// Frame end (after present): wait for the next frame slot.
    pub fn end(&mut self) {
        bg142(); // phys142 BGFPS142 (#232)
        let Some(p) = self.period else { return };
        let now = Instant::now();
        let mut next = self.deadline.map_or(now + p, |d| d + p);
        if next + p < now {
            next = now; // fell behind by more than a frame: do not try to catch up
        }
        self.deadline = Some(next);
        loop {
            let now = Instant::now();
            if now >= next {
                break;
            }
            let left = next - now;
            if left > Duration::from_micros(1500) {
                std::thread::sleep(left - Duration::from_millis(1));
            } else {
                std::thread::yield_now();
            }
        }
    }
}

/// phys142 BGFPS142 (#232 USER s141 'tabbed out and in again -> 6-25 FPS'): the game kept rendering the pause menu at
/// 130+ fps while the window was in the background (USER log 12:30-12:32Z), competing with whatever the USER does
/// meanwhile (that window: an agent cargo build, front12 13517 12:29:42Z for ~3 min = the slow frames after refocus).
/// Now an unfocused window is held to <= 30 fps (sleep after present). Automated runs (QA / bots) are never throttled.
/// STILWATER_BGFPS142=0 = old.
fn bg142() {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let on = *ON.get_or_init(|| {
        std::env::var("STILWATER_BGFPS142").map_or(true, |v| v.trim() != "0")
            && !std::env::vars().any(|(k, _)| k.starts_with("STILWATER_QA") || k.starts_with("STILWATER_MISSION_BOT") || k.ends_with("_LIVE"))
    });
    thread_local! { static LAST: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) }; }
    if !on { return; }
    if crate::sr2_audio67::focused142() { LAST.with(|c| c.set(None)); return; }
    let now = Instant::now();
    if let Some(t) = LAST.with(|c| c.get()) {
        let p = Duration::from_micros(33_333);
        let e = now - t;
        if e < p { std::thread::sleep(p - e); }
    }
    LAST.with(|c| c.set(Some(Instant::now())));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_is_retail_limit() {
        assert!((MAX_FRAME_TIME - 1.0 / 15.0).abs() < 1e-6);
        let mut p = Pacer::new(0.0, false, None);
        std::thread::sleep(Duration::from_millis(80));
        let dt = p.begin();
        assert!((dt - MAX_FRAME_TIME).abs() < 1e-6);
        assert!(p.raw_dt > 0.07);
    }

    #[test]
    fn limiter_holds_60() {
        let mut p = Pacer::new(60.0, false, None);
        let t0 = Instant::now();
        for _ in 0..30 {
            p.begin();
            p.end();
        }
        let s = t0.elapsed().as_secs_f32();
        assert!(s > 0.45 && s < 0.6, "30 frames took {s}");
    }

    #[test]
    fn display_paces_at_60hz() {
        assert!(Pacer::new(60.0, true, Some(60.0)).period.is_none());
        assert!(Pacer::new(60.0, true, Some(144.0)).period.is_some());
        assert!(Pacer::new(60.0, false, Some(60.0)).period.is_some());
        assert_eq!(cap_from(Some(0.0)), 0.0);
    }
}
