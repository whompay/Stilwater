// SPDX-License-Identifier: Apache-2.0
//! col33 (user s32 item 7 / s33: "some roads have no collider when I arrive, esp. driving fast"):
//! the static city collision of a chunk was built by ONE thread in FIFO order (264-497 ms per city
//! chunk) with no look-ahead, so at freeway speed the chunk ahead was not built when the car got
//! there; the vehicle sim then found the street 7 m under a freeway deck (60 m ground ray) and
//! dropped, or froze with nothing below. Now:
//! 1. N workers (available_parallelism - 2, clamped 1..3; `STILWATER_COL33_WORKERS=n`) pop the
//!    best job of one shared queue; plan() re-ranks it every call.
//! 2. Priority = nearest distance from the chunk box to the player/car now or where it will be in
//!    0.5..3 s (velocity from successive positions; plan every 0.25 s above 10 m/s), so the chunks
//!    along the road ahead are built first and up to 3 s of travel beyond the 200 m radius.
//! 3. HOLD: while a chunk near the player is still Pending and no real ground is under the feet /
//!    car (3 m), a temporary 30 x 30 m static slab sits at the last real ground height (follows the
//!    car), removed once real ground is there or nothing near is pending (max 4 s).
//! `STILWATER_COL33=0` = old (one thread, no look-ahead, no hold). GUESSED (no retail evidence
//! checked): retail streams collision with the chunk before its render data.

use glam::Vec3;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Instant;

pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_COL33").map_or(true, |v| v.trim() != "0"))
}

pub fn workers() -> usize {
    std::env::var("STILWATER_COL33_WORKERS").ok().and_then(|v| v.trim().parse::<usize>().ok()).map(|n| n.clamp(1, 8)).unwrap_or_else(|| {
        std::thread::available_parallelism().map(|n| n.get().saturating_sub(2).clamp(1, 3)).unwrap_or(1)
    })
}

/// Name of the temporary hold slab in the physics world.
pub const HOLD: &str = "__col33_hold";

pub struct Job {
    pub prio: f32,
    pub name: String,
    pub queued: Instant,
}

pub type Queue = Arc<(Mutex<Vec<Job>>, Condvar)>;

pub fn new_queue() -> Queue {
    Arc::new((Mutex::new(Vec::new()), Condvar::new()))
}

/// Worker side: block until a job is queued, take the best (lowest priority value).
pub fn pop(q: &Queue) -> Job {
    let (lock, wake) = &**q;
    let mut v = lock.lock().unwrap_or_else(|e| e.into_inner());
    while v.is_empty() {
        v = wake.wait(v).unwrap_or_else(|e| e.into_inner());
    }
    let i = v.iter().enumerate().min_by(|a, b| a.1.prio.total_cmp(&b.1.prio)).map_or(0, |(i, _)| i);
    v.swap_remove(i)
}

pub fn push(q: &Queue, jobs: Vec<(f32, String)>) {
    if jobs.is_empty() {
        return;
    }
    let (lock, wake) = &**q;
    let mut v = lock.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    for (prio, name) in jobs {
        v.push(Job { prio, name, queued: now });
    }
    wake.notify_all();
}

/// Re-rank every queued job (one lock per plan).
pub fn rerank(q: &Queue, prio: &std::collections::HashMap<String, f32>) {
    let (lock, _) = &**q;
    let mut v = lock.lock().unwrap_or_else(|e| e.into_inner());
    for j in v.iter_mut() {
        if let Some(p) = prio.get(&j.name) {
            j.prio = *p;
        }
    }
}

/// Horizontal distance from `p` to the box.
pub fn box_dist(p: Vec3, mn: Vec3, mx: Vec3) -> f32 {
    let c = Vec3::new(p.x.clamp(mn.x, mx.x), 0.0, p.z.clamp(mn.z, mx.z));
    (c - Vec3::new(p.x, 0.0, p.z)).length()
}

/// Look-ahead priority: nearest distance over the next 3 s of travel (+2 m per second ahead so the
/// chunk reached first wins a tie).
pub fn prio(p: Vec3, v: Vec3, mn: Vec3, mx: Vec3) -> f32 {
    let mut best = box_dist(p, mn, mx);
    if v.length_squared() > 1.0 {
        for t in [0.5f32, 1.0, 1.5, 2.0, 2.5, 3.0] {
            best = best.min(box_dist(p + v * t, mn, mx) + t * 2.0);
        }
    }
    best
}

/// Per-player streaming + hold state.
#[derive(Default)]
pub struct State {
    pub last: Option<(Instant, Vec3)>,
    pub vel: Vec3,
    /// A Pending chunk box (grown by 25 m) contains the player or where it is in 0.5 s.
    pub pend_near: bool,
    /// Last real ground under the player / car: (height, when).
    pub ground: Option<(f32, Instant)>,
    /// Centre of the hold slab while it is in the physics world.
    pub hold_at: Option<Vec3>,
    pub hold_since: Option<Instant>,
    pub holds: u32,
    pub hold_secs: f32,
    pub hold_expired: u32,
    /// Chunk under the player that is still Pending: (name, since).
    pub under: Option<(String, Instant)>,
    pub under_events: u32,
    pub under_max_ms: u128,
    pub under_sum_ms: u128,
    pub built: u32,
    pub build_ms_sum: u128,
    pub wait_ms_max: u128,
}

impl State {
    pub fn summary(&self) -> String {
        format!(
            "under-pending events {} max {} ms avg {} ms; holds {} ({:.2} s, expired {}); built {} avg build {} ms, max queue wait {} ms",
            self.under_events,
            self.under_max_ms,
            if self.under_events > 0 { self.under_sum_ms / self.under_events as u128 } else { 0 },
            self.holds,
            self.hold_secs,
            self.hold_expired,
            self.built,
            if self.built > 0 { self.build_ms_sum / self.built as u128 } else { 0 },
            self.wait_ms_max
        )
    }
}

/// The hold slab: 30 x 30 m, top at `y`, 0.4 m thick.
pub fn hold_shape(c: Vec3, y: f32) -> Option<sr_physics::StaticShape> {
    let h = 15.0;
    let (b, t) = (y - 0.4, y);
    let v = [
        [c.x - h, b, c.z - h], [c.x + h, b, c.z - h], [c.x + h, b, c.z + h], [c.x - h, b, c.z + h],
        [c.x - h, t, c.z - h], [c.x + h, t, c.z - h], [c.x + h, t, c.z + h], [c.x - h, t, c.z + h],
    ];
    let tri = [[4, 6, 5], [4, 7, 6], [0, 1, 2], [0, 2, 3], [0, 4, 5], [0, 5, 1], [1, 5, 6], [1, 6, 2], [2, 6, 7], [2, 7, 3], [3, 7, 4], [3, 4, 0]];
    sr_physics::StaticShape::build(&v, &tri).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lookahead_prefers_chunk_ahead() {
        let (p, v) = (Vec3::ZERO, Vec3::new(40.0, 0.0, 0.0));
        let ahead = prio(p, v, Vec3::new(100.0, -10.0, -50.0), Vec3::new(200.0, 10.0, 50.0));
        let behind = prio(p, v, Vec3::new(-200.0, -10.0, -50.0), Vec3::new(-60.0, 10.0, 50.0));
        assert!(ahead < behind, "{ahead} {behind}");
        assert!(hold_shape(Vec3::new(1.0, 0.0, 2.0), 5.0).is_some());
    }
}
