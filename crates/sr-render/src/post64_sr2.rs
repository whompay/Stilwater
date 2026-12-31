// SPDX-License-Identifier: Apache-2.0
//! sr2look64: Saints Row 2 retail post (bright pass + "tint_desat" grade), owner sr2look64.
//! Retail evidence (SR2 PC patch.vpp_pc shaders, disassembled with tools/dis.py):
//!  - reduce_texture_hdr ps0: bright pass in YCbCr: Y' = Y * c31.x + c31.y, pixel kept only if Y' >= 0,
//!    chroma (Cb,Cr) kept -> bloom colour = rgb + (Y' - Y). Fed by time_of_day.xtbl <HDR> Cutoff/Amp.
//!  - glow_blur: separable 5-tap blur (Bloom_Radius), hdr_bloom_glow_composite: base + bloom + max(glow, base_glow).
//!  - hdr_tint_desat / tint_desat (c7 = BCS, c4 = Tint, c24 = Bleach_bypass_strength), luma (0.3,0.59,0.11):
//!      bleach = lerp(2 c L, 1 - 2 (1-c)(1-L), sat((L-0.45)*10));  c = lerp(c, bleach, bb)   [tint_desat only]
//!      c = S c + (1-S) L;  c = C c + (1-C)/2;  c += B;  out = c * Tint
//!    The xtbl -> constant mapping (B = Brightness-1, Tint = Tint_Color/255 * Tint_Multiplier) is GUESSED.
//! The game (stilwater sr2look64.rs) calls [`set`] every frame while SR2 is on screen; Post53 uses the
//! SR2 pipelines while a look is current (stale after 0.5 s -> SR1 / old look).

use std::sync::Mutex;
use std::time::Instant;

/// sr2look64: one frame's SR2 retail look (already interpolated for the time of day + user sliders).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sr2Look64 {
    /// Tint_Color / 255 * Tint_Multiplier (blended toward 1 by `strength`).
    pub tint: [f32; 3],
    /// Additive brightness after contrast (retail Brightness - 1, GUESSED mapping).
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    /// Bleach bypass amount (retail tint_desat; the HDR path has none).
    pub bleach: f32,
    /// Scene exposure multiplier before the grade.
    pub exposure: f32,
    /// Bright-pass threshold in scene units (retail Cutoff_Value 1.0 maps here).
    pub threshold: f32,
    /// Bright-pass gain (retail Amp_Value * our GUESSED scale).
    pub amp: f32,
    /// Bloom add-back gain.
    pub bloom: f32,
    /// 0 = retail hard clip, >0 = soft highlight shoulder start (0.6..0.95).
    pub shoulder: f32,
    /// Vignette 0..1 (retail none).
    pub vignette: f32,
}

impl Default for Sr2Look64 {
    fn default() -> Self {
        Self { tint: [1.0; 3], brightness: 0.0, contrast: 1.0, saturation: 1.0, bleach: 0.0, exposure: 1.0, threshold: 1.0, amp: 1.0, bloom: 0.0, shoulder: 0.0, vignette: 0.0 }
    }
}

static LOOK: Mutex<Option<(Sr2Look64, Instant)>> = Mutex::new(None);

static ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// sr2look64: user switch (menu row "SR2 Retail Look", fxmenu64). false = SR2 uses the normal post settings.
pub fn set_enabled(on: bool) {
    ENABLED.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// sr2look64: the user switch (default true).
pub fn enabled() -> bool {
    ENABLED.load(std::sync::atomic::Ordering::Relaxed)
}

/// sr2look64: set this frame's SR2 look (None = off). Call every frame while SR2 is on screen.
pub fn set(l: Option<Sr2Look64>) {
    if let Ok(mut g) = LOOK.lock() { *g = l.map(|l| (l, Instant::now())); }
}

/// sr2look64: the current SR2 look (None when off or not refreshed for 0.5 s).
pub fn current() -> Option<Sr2Look64> {
    if !enabled() { return None; }
    let g = LOOK.lock().ok()?;
    let (l, t) = (*g)?;
    (t.elapsed().as_secs_f32() < 0.5).then_some(l)
}

impl Sr2Look64 {
    /// The post53 uniform block re-used with the SR2 meaning (see post64_sr2.wgsl).
    /// `levels` = bloom mip count, `ssao` / `ao_view` as post53.
    pub(crate) fn uniform(&self, norm: f32, bloom_on: bool, ssao: bool, ao_view: bool) -> [f32; 20] {
        // `norm` = the bloom chain's level normaliser (post64::radius_norm or the level count).
        let k = if bloom_on && norm > 0.0 { self.bloom / norm } else { 0.0 };
        [
            self.exposure, k, self.shoulder, self.threshold,
            self.saturation, self.contrast, self.vignette, self.bleach,
            self.tint[0], self.tint[1], self.tint[2], 1.0,
            self.brightness, self.amp, 0.0, 0.0,
            ssao as u8 as f32, ao_view as u8 as f32, 1.0, 0.0,
        ]
    }
}

/// sr2look64: the two SR2 pipelines (bright pass + composite), same bind group layout as post53.
pub(crate) struct Sr2Pass64 {
    pub(crate) down_first: wgpu::RenderPipeline,
    pub(crate) composite: wgpu::RenderPipeline,
}

impl Sr2Pass64 {
    pub(crate) fn new(device: &wgpu::Device, pl: &wgpu::PipelineLayout, target_format: wgpu::TextureFormat) -> Self {
        let src = format!("{}\n{}", include_str!("post53.wgsl"), include_str!("post64_sr2.wgsl"));
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("post64 sr2"), source: wgpu::ShaderSource::Wgsl(src.into()) });
        let make = |label: &str, fs: &str, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(pl),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_full"), compilation_options: Default::default(), buffers: &[] },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        Self { down_first: make("post64 sr2 bright", "fs_down_first_sr2", crate::post53::HDR_FORMAT), composite: make("post64 sr2 composite", "fs_composite_sr2", target_format) }
    }
}
