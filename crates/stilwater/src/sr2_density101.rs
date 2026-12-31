//! dens101: SR2 density / draw-distance API (session 101). STILWATER_DENS101 (default ON, =0 = old: scales 1.0, no draw cap,
//! SR2 VISUALS page hides the rows again).
//!
//! Callers (crowd101 sr2_grab89/sr2_crowd101, traffic101 sr2_traffic77/sr2_traffic101, dens101 sr2_life101) only CALL these:
//!   crowd_scale()   -> f32  pedestrian count multiplier, 0.25..1.5 (Graphics > Crowd Density, 100% = retail = 1.0)
//!   traffic_scale() -> f32  car count multiplier,        0.25..1.5 (Graphics > Traffic Density, 100% = retail = 1.0)
//!   ped_draw_m()    -> f32  peds drawn within this many metres of the camera (35 / 60 / 90 m, Max = f32::INFINITY)
//!   car_draw_m()    -> f32  cars drawn within this many metres of the camera (60 / 100 / 160 m, Max = f32::INFINITY)
//! Same DENSITY_VALUES / DRAW_*_VALUES as SR1 (options.rs). INFINITY = no extra cap: use `your_ring.min(ped_draw_m())`.
//! Live: the pause-menu value is read every call (options::gfx() is re-applied every SR2 frame). The two scales EASE toward the
//! menu value at SCALE_RATE per second, so a 25% -> 150% change grows the target counts over ~5 s instead of in one frame
//! (spawn / despawn rate itself stays the caller's job: add / trim a few per second, out of view).
//! `*_target()` = the menu value without easing.

use std::sync::Mutex;
use std::time::Instant;

/// dens101: switch (default ON, =0 = old behaviour).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_DENS101").is_ok_and(|v| v.trim() == "0"))
}

/// Scale units per second the eased scales move (GUESSED feel: 0.25/s -> full 25..150% sweep in 5 s).
const SCALE_RATE: f32 = 0.25;

struct Ease { cur: f32, last: Option<Instant> }
static CROWD: Mutex<Ease> = Mutex::new(Ease { cur: 1.0, last: None });
static TRAFFIC: Mutex<Ease> = Mutex::new(Ease { cur: 1.0, last: None });

fn ease(m: &Mutex<Ease>, target: f32) -> f32 {
    let mut e = m.lock().unwrap_or_else(|p| p.into_inner());
    let now = Instant::now();
    match e.last {
        None => e.cur = target, // first call: start at the saved value (no ramp at game start)
        Some(t) => {
            let dt = now.duration_since(t).as_secs_f32().min(0.5);
            let step = SCALE_RATE * dt;
            e.cur = if (target - e.cur).abs() <= step { target } else { e.cur + step * (target - e.cur).signum() };
        }
    }
    e.last = Some(now);
    e.cur
}

/// Crowd Density menu value (no easing). 1.0 when STILWATER_DENS101=0.
pub fn crowd_target() -> f32 { if on() { crate::options::gfx().crowd_scale() } else { 1.0 } }
/// Traffic Density menu value (no easing). 1.0 when STILWATER_DENS101=0.
pub fn traffic_target() -> f32 { if on() { crate::options::gfx().traffic_scale() } else { 1.0 } }

/// Pedestrian count multiplier (Crowd Density, 1.0 = retail), eased toward the menu value.
pub fn crowd_scale() -> f32 { if on() { ease(&CROWD, crowd_target()) } else { 1.0 } }
/// Car count multiplier (Traffic Density, 1.0 = retail), eased toward the menu value.
pub fn traffic_scale() -> f32 { if on() { ease(&TRAFFIC, traffic_target()) } else { 1.0 } }
/// Pedestrian Draw Distance in metres (f32::INFINITY = Max / switch off = no cap).
pub fn ped_draw_m() -> f32 { if on() { crate::options::gfx().ped_draw_distance() } else { f32::INFINITY } }
/// Vehicle Draw Distance in metres (f32::INFINITY = Max / switch off = no cap).
pub fn car_draw_m() -> f32 { if on() { crate::options::gfx().car_draw_distance() } else { f32::INFINITY } }

/// dens101: SR2 meaning of the four rows (help line under the Graphics panel while Saints Row 2 is running).
pub fn help(label: &str) -> Option<&'static str> {
    if !on() { return None; }
    Some(match label {
        "Traffic Density" => "Cars driving and parked on Stilwater's streets (100% = retail Saints Row 2). Changes blend in over a few seconds.",
        "Crowd Density" => "Pedestrians and street life (benches, bus stops, bum fires) around you (100% = retail Saints Row 2). Blends in over a few seconds.",
        "Vehicle Draw Distance" => "Traffic and parked cars further from the camera than this are not drawn (Max = as far as they spawn).",
        "Pedestrian Draw Distance" => "Pedestrians and street life further from the camera than this are not drawn (Max = as far as they spawn).",
        _ => return None,
    })
}

/// dens101: rows the SR2 VISUALS page shows again (row_live64).
pub fn sr2_row(label: &str) -> bool {
    on() && matches!(label, "Vehicle Draw Distance" | "Pedestrian Draw Distance" | "Traffic Density" | "Crowd Density")
}

/// dens101: one log line when the menu values change (QA evidence).
pub fn log_tick() {
    static LAST: Mutex<(u8, u8, u8, u8)> = Mutex::new((255, 255, 255, 255));
    if !on() { return; }
    let g = crate::options::gfx();
    let k = (g.crowd, g.traffic, g.draw_peds, g.draw_cars);
    let mut l = LAST.lock().unwrap_or_else(|p| p.into_inner());
    if *l != k {
        *l = k;
        log::info!("dens101: crowd {:.2} traffic {:.2} (targets {:.2} {:.2}) ped_draw {} car_draw {}", crowd_scale(), traffic_scale(), crowd_target(), traffic_target(), ped_draw_m(), car_draw_m());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dens101_ease_moves_gradually() {
        let m = std::sync::Mutex::new(super::Ease { cur: 0.25, last: Some(std::time::Instant::now()) });
        let v = super::ease(&m, 1.5);
        assert!(v < 0.5, "one call must not jump to the target: {v}");
    }
}
