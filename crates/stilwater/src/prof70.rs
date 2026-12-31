// SPDX-License-Identifier: Apache-2.0
//! perfcpu70: cheap per-subsystem CPU frame breakdown.
//!
//! `STILWATER_PROF70=1` (or `set_enabled(true)`, e.g. from the F1 detailed overlay) turns it on.
//! Code marks a subsystem with `let _p = crate::prof70::scope("npc.anim");` - the guard measures
//! SELF time (nested scopes are subtracted from their parent), so all rows add up to the tracked
//! frame time and `untracked` is the rest (present / vsync wait / unmarked code).
//! `frame()` is called once per frame by the app (frame boundary); once per second it logs
//! `prof70: fps F frame avg/max | name avg/max ...` (rows >= 0.02 ms avg, sorted) and counters.
//! `top3()` gives the three most expensive rows of the last second for the FPS overlay.
//! Off: one relaxed atomic load per scope, no clock reads.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

static ENABLED: AtomicBool = AtomicBool::new(false);
static INIT: OnceLock<()> = OnceLock::new();

/// Is the profiler on (env STILWATER_PROF70=1 or set_enabled)?
#[inline]
pub fn on() -> bool {
    INIT.get_or_init(|| { if std::env::var("STILWATER_PROF70").is_ok_and(|v| { let v = v.trim(); !v.is_empty() && v != "0" }) { ENABLED.store(true, Ordering::Relaxed); } });
    ENABLED.load(Ordering::Relaxed)
}
/// Turn the profiler on/off at runtime (F1 detailed overlay).
pub fn set_enabled(b: bool) { let _ = on(); ENABLED.store(b, Ordering::Relaxed); }

struct Slot { name: &'static str, cur: f32, sum: f64, max: f32 }
struct St {
    slots: Vec<Slot>,
    stack: Vec<(usize, Instant, f32)>,
    counters: Vec<(&'static str, u64)>,
    last: Option<Instant>,
    win: Option<Instant>,
    frames: u32,
    fsum: f64,
    fmax: f32,
    top: [(&'static str, f32); 3],
    line: String,
}
thread_local! {
    static ST: RefCell<St> = const { RefCell::new(St { slots: Vec::new(), stack: Vec::new(), counters: Vec::new(), last: None, win: None, frames: 0, fsum: 0.0, fmax: 0.0, top: [("", 0.0); 3], line: String::new() }) };
}

fn slot(s: &mut St, name: &'static str) -> usize {
    if let Some(i) = s.slots.iter().position(|x| std::ptr::eq(x.name, name) || x.name == name) { return i; }
    s.slots.push(Slot { name, cur: 0.0, sum: 0.0, max: 0.0 });
    s.slots.len() - 1
}

/// Scope guard: self time goes to `name` while it lives.
pub struct Scope(bool);
#[inline]
pub fn scope(name: &'static str) -> Scope {
    if !on() { return Scope(false); }
    ST.with(|s| { let mut s = s.borrow_mut(); let i = slot(&mut s, name); s.stack.push((i, Instant::now(), 0.0)); });
    Scope(true)
}
impl Drop for Scope {
    fn drop(&mut self) {
        if !self.0 { return; }
        ST.with(|s| {
            let mut s = s.borrow_mut();
            let Some((i, t, child)) = s.stack.pop() else { return };
            let el = t.elapsed().as_secs_f32() * 1000.0;
            s.slots[i].cur += (el - child).max(0.0);
            if let Some(p) = s.stack.last_mut() { p.2 += el; }
        });
    }
}
/// Add a measured time (ms) to `name` (self time; not subtracted from an open parent).
pub fn add(name: &'static str, ms: f32) {
    if !on() { return; }
    ST.with(|s| { let mut s = s.borrow_mut(); let i = slot(&mut s, name); s.slots[i].cur += ms; });
}
/// Count events per second (e.g. nav paths) - shown on the summary line.
pub fn count(name: &'static str, n: u64) {
    if !on() { return; }
    ST.with(|s| { let mut s = s.borrow_mut(); if let Some(c) = s.counters.iter_mut().find(|c| c.0 == name) { c.1 += n; } else { s.counters.push((name, n)); } });
}

/// Frame boundary (once per frame, main thread). Logs the per-second summary.
pub fn frame() {
    if !on() { return; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let now = Instant::now();
        let Some(last) = s.last.replace(now) else { s.win = Some(now); return };
        let ft = (now - last).as_secs_f32() * 1000.0;
        let mut tracked = 0.0;
        for x in s.slots.iter_mut() { tracked += x.cur; x.sum += x.cur as f64; x.max = x.max.max(x.cur); x.cur = 0.0; }
        let un = (ft - tracked).max(0.0);
        let i = slot(&mut s, "untracked"); s.slots[i].sum += un as f64; s.slots[i].max = s.slots[i].max.max(un);
        s.frames += 1; s.fsum += ft as f64; s.fmax = s.fmax.max(ft);
        let win = *s.win.get_or_insert(now);
        if (now - win).as_secs_f32() < 1.0 { return; }
        let n = s.frames.max(1) as f64;
        let mut rows: Vec<(&'static str, f32, f32)> = s.slots.iter().map(|x| (x.name, (x.sum / n) as f32, x.max)).filter(|r| r.1 >= 0.02).collect();
        rows.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut top = [("", 0.0f32); 3];
        for (k, r) in rows.iter().filter(|r| r.0 != "untracked").take(3).enumerate() { top[k] = (r.0, r.1); }
        s.top = top;
        let fps = s.frames as f32 / (now - win).as_secs_f32();
        let mut line = format!("prof70: fps {fps:.1} frame avg {:.2} max {:.2} ms |", s.fsum / n, s.fmax);
        for r in &rows { line.push_str(&format!(" {} {:.2}/{:.2}", r.0, r.1, r.2)); }
        if !s.counters.is_empty() { line.push_str(" | per s:"); for c in &s.counters { line.push_str(&format!(" {} {}", c.0, c.1)); } }
        log::info!("{line}");
        s.line = line;
        for x in s.slots.iter_mut() { x.sum = 0.0; x.max = 0.0; }
        s.counters.clear();
        s.frames = 0; s.fsum = 0.0; s.fmax = 0.0; s.win = Some(now);
    });
}

/// Three most expensive subsystems of the last second: (name, avg ms/frame). Empty names when off / no data yet.
pub fn top3() -> [(&'static str, f32); 3] { ST.with(|s| s.borrow().top) }
/// The last summary line (for an overlay / console).
pub fn last_line() -> String { ST.with(|s| s.borrow().line.clone()) }

#[cfg(test)]
mod tests {
    #[test]
    fn prof70_self_time() {
        super::set_enabled(true);
        super::frame();
        { let _a = super::scope("t.outer"); std::thread::sleep(std::time::Duration::from_millis(3)); { let _b = super::scope("t.inner"); std::thread::sleep(std::time::Duration::from_millis(5)); } }
        super::ST.with(|s| { let s = s.borrow(); let o = s.slots.iter().find(|x| x.name == "t.outer").unwrap().cur; let i = s.slots.iter().find(|x| x.name == "t.inner").unwrap().cur; assert!(i >= 4.5 && o >= 2.5 && o < 5.0, "outer {o} inner {i}"); });
    }
}
