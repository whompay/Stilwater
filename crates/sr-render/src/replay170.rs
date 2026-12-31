// SPDX-License-Identifier: Apache-2.0
//! dir170 (SR1_ISSUES #309 replay editor): renderer side of the replay recorder.
//! - particle tap: while the recorder runs, [`crate::Renderer::set_particles`] keeps a copy of the game's cards
//!   (muzzle flashes, tracers, sparks, smoke, blood, explosions) so a clip can redraw them from any camera.
//! - model shares: [`crate::GpuModel::share170`] / `uid170` (entity.rs).
//! - export: [`crate::Renderer::render_export170`] (lib.rs) = one frame into an own texture + readback, works with the
//!   window surface (the real game) and with the offscreen QA renderer.
//! Idle cost: one relaxed atomic load per set_particles call.
use crate::ParticleCard;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

static TAP: AtomicBool = AtomicBool::new(false);
static CARDS: Mutex<Vec<ParticleCard>> = Mutex::new(Vec::new());

/// dir170: start / stop copying the game's particle cards.
pub fn set_tap(on: bool) {
    TAP.store(on, Ordering::Relaxed);
    if !on { if let Ok(mut c) = CARDS.lock() { c.clear(); c.shrink_to_fit(); } }
}

pub(crate) fn tap(cards: &[ParticleCard]) {
    if !TAP.load(Ordering::Relaxed) { return; }
    if let Ok(mut c) = CARDS.lock() { c.clear(); c.extend_from_slice(cards); }
}

/// dir170: the game's last particle cards (copy).
pub fn cards() -> Vec<ParticleCard> {
    CARDS.lock().map(|c| c.clone()).unwrap_or_default()
}

/// main171 REPLAY171 (#309 v2): fixed export resolution for [`crate::Renderer::render_export170`] (0 = the window size, c170_1).
static EXPORT_SIZE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub fn set_export_size171(size: Option<(u32, u32)>) {
    EXPORT_SIZE.store(size.map_or(0, |(w, h)| ((w as u64) << 32) | h as u64), Ordering::Relaxed);
}
pub fn export_size171() -> Option<(u32, u32)> {
    let v = EXPORT_SIZE.load(Ordering::Relaxed);
    let (w, h) = ((v >> 32) as u32, v as u32);
    (w >= 16 && h >= 16).then_some((w.min(8192), h.min(8192)))
}
