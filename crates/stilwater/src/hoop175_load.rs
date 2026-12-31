// SPDX-License-Identifier: Apache-2.0
//! world175 HOOPLOAD175 (USER s175: 125-170 ms hitch when the player first gets near the basketball court; DEFAULT OFF until measured in game, STILWATER_HOOPLOAD175=1 = on).
//! Child of hoop171.rs. Everything the court / game needs goes to the GPU in small steps over many frames instead of whole
//! textures (the 2048x1024 court paint = 11 MB in one queue.write_texture) in one frame, and the synth sounds + mocap bank are
//! built on a worker thread. Nothing here runs when basketball is off (hoop171::on() gates every caller).
use sr_render::{GpuTexture, Renderer, TextureData};
use std::sync::Arc;

pub(super) fn on175() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HOOPLOAD175").is_ok_and(|v| v.trim() == "1"))
}
/// Distance (m) at which the court paint + floodlights start to load (old: the draw distance, 140 m).
pub(super) const START_M: f32 = 300.0;
/// Texture bytes per frame.
const STEP: usize = 256 << 10;

/// Textures going up a few hundred KB per frame.
pub(super) struct Staged {
    todo: std::collections::VecDeque<TextureData>,
    cur: Option<sr_render::TextureUpload>,
    pub(super) held: Vec<Arc<GpuTexture>>,
    pub(super) frames: u32,
    pub(super) max_ms: f32,
}
impl Staged {
    pub(super) fn new(tex: Vec<TextureData>) -> Self {
        Self { todo: tex.into(), cur: None, held: Vec::new(), frames: 0, max_ms: 0.0 }
    }
    /// One frame's share. True = every texture is resident (and held).
    pub(super) fn step(&mut self, renderer: &mut Renderer) -> bool {
        let t0 = std::time::Instant::now();
        let mut left = STEP;
        while left > 0 {
            if self.cur.is_none() {
                let Some(d) = self.todo.pop_front() else { break };
                match renderer.begin_texture_upload(d) {
                    Ok(t) => {
                        self.held.push(t);
                        continue;
                    }
                    Err(up) => self.cur = Some(up),
                }
            }
            let Some(up) = self.cur.as_mut() else { break };
            match renderer.step_texture_upload(up, &mut left) {
                Some(t) => {
                    self.held.push(t);
                    self.cur = None;
                }
                None => break,
            }
        }
        self.frames += 1;
        self.max_ms = self.max_ms.max(t0.elapsed().as_secs_f32() * 1000.0);
        self.cur.is_none() && self.todo.is_empty()
    }
}

/// A character whose textures go up staged; finish() = models only.
pub(super) struct CharUp {
    c: Box<crate::entities::LoadedChar>,
    up: Staged,
}
impl CharUp {
    pub(super) fn new(mut c: Box<crate::entities::LoadedChar>) -> Self {
        let tex = c.take_pre();
        Self { c, up: Staged::new(tex) }
    }
    pub(super) fn step(&mut self, renderer: &mut Renderer) -> bool {
        self.up.step(renderer)
    }
    pub(super) fn finish(self, renderer: &mut Renderer, name: &str) -> Option<crate::entities::GpuChar> {
        let t0 = std::time::Instant::now();
        let out = crate::entities::upload_char(renderer, *self.c);
        log::info!("hoopload175: body {name}: {} textures over {} frames (worst {:.1} ms), models {:.1} ms", self.up.held.len(), self.up.frames, self.up.max_ms, t0.elapsed().as_secs_f32() * 1000.0);
        out
    }
}

/// Worker thread: the CPU-side one-time builds the first game frame / first bounce used to pay for.
pub(super) fn prewarm_cpu() {
    let t0 = std::time::Instant::now();
    let _ = super::snds();
    super::hoop174_look::prewarm_squeaks();
    let clips = super::hoop173::bank().is_some();
    log::info!("hoopload175: sounds + mocap bank ({clips}) built on the worker in {:.0} ms", t0.elapsed().as_secs_f32() * 1000.0);
}
