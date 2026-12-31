// SPDX-License-Identifier: Apache-2.0
//! npc152 CHASE152 (#278 USER s151: "while a ped is chasing the player to punch them, the ped kinda stops up and its animation
//! has to refresh"). Shared helpers of the crowd chase (peds.rs / ped_react.rs) and the unarmed mission fighters (actors.rs):
//! the switch, the player's velocity, the pace rule and the QA per-frame CSV log. STILWATER_CHASE152=0 = old chase.

use glam::Vec3;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CHASE152").map_or(true, |v| v.trim() != "0"))
}

/// Speed change of a chaser (m/s^2). GUESSED (run in half a second, retail runs start from a 0.4 s run-start clip).
pub(crate) const ACCEL: f32 = 9.0;
/// Distance a fighter keeps while his next punch is not ready and the player moves away. GUESSED (inside the 1.5 m reach).
pub(crate) const PACE_DIST: f32 = 1.2;
/// The player counts as walking / running away above this speed. GUESSED.
pub(crate) const AWAY: f32 = 1.0;
/// Running away from the fighter faster than this: the retail running punch (its root runs 4.1 - 4.6 m/s, VERIFIED clip data), else the
/// standing punch (it steps 1 m). GUESSED.
pub(crate) const FLEES: f32 = 2.0;

thread_local! { static PV: [Cell<(Vec3, Vec3, bool)>; 2] = const { [const { Cell::new((Vec3::ZERO, Vec3::ZERO, false)) }; 2] }; }

/// The player's smoothed horizontal velocity (caller `k`: 0 crowd, 1 mission actors; one call per frame each).
pub(crate) fn pvel(k: usize, pos: Vec3, dt: f32) -> Vec3 {
    PV.with(|c| {
        let (last, v, has) = c[k].get();
        if dt <= 1e-5 { return v; }
        let mut raw = Vec3::new(pos.x - last.x, 0.0, pos.z - last.z) / dt;
        if !has || raw.length() > 20.0 { raw = Vec3::ZERO; } // first frame / teleport
        let v = v + (raw - v) * (1.0 - (-dt / 0.12).exp());
        c[k].set((pos, v, true));
        v
    })
}

/// Speed that keeps `dist` to a target moving with `pv` (the part away from us), at most `run`.
pub(crate) fn pace(d: f32, dist: f32, pv_away: f32, run: f32) -> f32 {
    (pv_away.max(0.0) + 3.0 * (d - dist)).clamp(0.0, run)
}

/// Distance at which a running fighter starts the moving punch, so that it lands in reach (impact after ~0.37 s = retail
/// GML1 'punch move r' impact start frame 11 at 30 Hz, VERIFIED frame; the rule is GUESSED).
pub(crate) fn punch_start(closing: f32) -> f32 {
    (PACE_DIST + closing.max(0.0) * 0.3).min(2.6)
}

thread_local! { static NEAR: RefCell<HashMap<u64, f32>> = RefCell::new(HashMap::new()); }
/// Mission fighters: eased speed (no instant 0 <-> run jumps).
pub(crate) fn ease(id: u64, want: f32, dt: f32) -> f32 {
    NEAR.with(|m| {
        let mut m = m.borrow_mut();
        if m.len() > 256 { m.clear(); }
        let v = m.entry(id).or_insert(0.0);
        *v += (want - *v).clamp(-ACCEL * 1.5 * dt, ACCEL * dt);
        *v
    })
}
pub(crate) fn eased(id: u64) -> f32 { NEAR.with(|m| m.borrow().get(&id).copied().unwrap_or(0.0)) }

// ---------------------------------------------------------------- QA log

/// STILWATER_CHASE152_LOG=<file.csv>: one line per fighter per frame (old and new code alike).
pub(crate) fn log_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CHASE152_LOG").is_ok_and(|v| !v.trim().is_empty()))
}

thread_local! { static OUT: RefCell<Option<std::io::BufWriter<std::fs::File>>> = const { RefCell::new(None) }; }

/// Seconds since the first logged frame (wall clock: the crowd does not tick during mission intros).
fn now() -> f32 { static S: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new(); S.get_or_init(std::time::Instant::now).elapsed().as_secs_f32() }

/// One fighter this frame. `why` = Walker::why152 bits (see peds.rs), `anim` = shown body: source, state, clip phase / time.
#[allow(clippy::too_many_arguments)]
pub(crate) fn row(kind: &str, id: u64, who: &str, me: Vec3, yaw: f32, p: Vec3, pspeed: f32, speed: f32, run: f32, why: u32, act: &str, anim: &str) {
    use std::io::Write;
    if !log_on() { return; }
    OUT.with(|o| {
        let mut o = o.borrow_mut();
        if o.is_none() {
            let f = std::env::var("STILWATER_CHASE152_LOG").unwrap_or_default();
            match std::fs::File::create(f.trim()) {
                Ok(h) => { let mut h = std::io::BufWriter::new(h); let _ = writeln!(h, "t,kind,id,who,d,pspeed,speed,run,why,act,src,state,clipt,x,y,z,yaw,px,pz"); *o = Some(h); }
                Err(e) => { log::warn!("chase152 log: {e}"); return; }
            }
        }
        if let Some(h) = o.as_mut() {
            let d = Vec3::new(p.x - me.x, 0.0, p.z - me.z).length();
            let _ = writeln!(h, "{:.3},{kind},{id},{},{d:.2},{pspeed:.2},{speed:.2},{run:.2},{why},{act},{anim},{:.2},{:.2},{:.2},{yaw:.2},{:.2},{:.2}", now(), who.replace(',', ";"), me.x, me.y, me.z, p.x, p.z);
            let _ = h.flush();
        }
    });
}

/// QA: feet of the fighters in the crowd (qa_live ROUTE=flee152).
pub(crate) static QA_FIGHT: std::sync::Mutex<Vec<Vec3>> = std::sync::Mutex::new(Vec::new());

#[cfg(test)]
mod tests {
    #[test]
    fn pace_follows_a_running_target_without_stopping() {
        // 1.2 m behind a target running away at 4.5: same speed, no stop; far behind: full run; standing target: stops at the distance.
        assert!((super::pace(1.2, 1.2, 4.5, 4.7) - 4.5).abs() < 1e-3);
        assert_eq!(super::pace(6.0, 1.2, 4.5, 4.7), 4.7);
        assert_eq!(super::pace(1.2, 1.2, 0.0, 4.7), 0.0);
    }
}
