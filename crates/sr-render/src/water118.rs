// SPDX-License-Identifier: Apache-2.0
//! water118 (SR1_ISSUES #30): water look switch. Options > Graphics > Water: Retail (fs_water_mat, today's
//! look, unchanged) or Enhanced (fs_water_enh118 in water118.wgsl, default). STILWATER_WATER118=0 forces Retail.

use std::sync::atomic::{AtomicBool, Ordering};

static ENHANCED: AtomicBool = AtomicBool::new(true);

/// STILWATER_WATER118=0 = always Retail (old look), whatever the menu says.
pub fn env_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_WATER118").map_or(true, |v| v.trim() != "0"))
}

/// ssr118: STILWATER_SSR118=0 = no screen-space reflections on the Enhanced water (= c118_4 look). Needs MSAA (the
/// opaque colour is taken by resolving the MSAA buffer into `ssr118 scene colour`); without MSAA SSR is off.
pub fn ssr_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_SSR118").map_or(true, |v| v.trim() != "0"))
}

/// Menu value (true = Enhanced). Called by the app's options apply.
pub fn set_enhanced(on: bool) {
    ENHANCED.store(on, Ordering::Relaxed);
}

/// Draw water with the Enhanced pipeline this frame?
pub fn enhanced() -> bool {
    env_on() && ENHANCED.load(Ordering::Relaxed)
}

// ---------------------------------------------------------------------------
// water118: scene depth for the Enhanced water (shore fade, depth tint, contact foam). The world pass is split
// before the water draws (only when Enhanced water is visible): the opaque scene depth is copied into `copy`
// and bound as group 3 binding 4 next to the shadow bindings (group 3 of the water118 pipeline).
// ---------------------------------------------------------------------------

static SCENE_DEPTH: std::sync::Mutex<Option<wgpu::Texture>> = std::sync::Mutex::new(None);

/// make_depth: remember the scene depth texture (copy source).
pub(crate) fn note_depth(t: &wgpu::Texture) {
    *SCENE_DEPTH.lock().unwrap_or_else(|e| e.into_inner()) = Some(t.clone());
}

/// Scene depth usage: + COPY_SRC for the water118 copy.
pub(crate) fn depth_usage(base: wgpu::TextureUsages) -> wgpu::TextureUsages {
    base | wgpu::TextureUsages::COPY_SRC
}

/// World shader text: the depth binding is multisampled in water118.wgsl; single-sample renderers get texture_depth_2d.
pub(crate) fn patch_source(s: String, samples: u32) -> String {
    // ssr118: STILWATER_SSR118=dbg = debug view of the water (r hit weight, g fresnel, b hit luma)
    let s = if std::env::var("STILWATER_SSR118").is_ok_and(|v| v.trim() == "dbg") { s.replace("let ssr118_dbg = 0;", "let ssr118_dbg = 1;") } else { s };
    let s = if std::env::var("STILWATER_SSR118").is_ok_and(|v| v.trim() == "dbg2") { s.replace("let ssr118_dbg = 0;", "let ssr118_dbg = 2;") } else { s }; // ssr118: raw hit colour, magenta = miss
    let s = if std::env::var("STILWATER_WREFL173_DBG").is_ok_and(|v| v.trim() == "1") { s.replace("let w173_dbg = 0;", "let w173_dbg = 1;") } else { s }; // fix173 QA
    // vis166 SSR166 (#300): STILWATER_SSR166=0 = old ssr118 march (first-behind-sample thickness gate)
    let s = if std::env::var("STILWATER_SSR166").is_ok_and(|v| v.trim() == "0") { s.replace("let ssr166 = 1;", "let ssr166 = 0;") } else { s };
    // world120 (#76): STILWATER_TILE120=0 = old 5-wave set + single normal-map samples; dbgw / dbgn = waves / maps only
    let t120 = std::env::var("STILWATER_TILE120").map(|v| v.trim().to_string()).unwrap_or_default();
    let s = if t120 == "0" { s.replace("let tile120 = 1;", "let tile120 = 0;") } else { s };
    let s = if t120 == "dbgw" { s.replace("let w120_dbg = 0;", "let w120_dbg = 1;") } else if t120 == "dbgn" { s.replace("let w120_dbg = 0;", "let w120_dbg = 2;") } else { s };
    if samples > 1 { s } else { s.replace("var w118_depth: texture_depth_multisampled_2d;", "var w118_depth: texture_depth_2d;") }
}

pub(crate) struct State {
    pub layout: wgpu::BindGroupLayout,
    copy: std::sync::Mutex<Option<(wgpu::Texture, wgpu::BindGroup, Option<wgpu::TextureView>)>>, // ssr118: + scene colour view
    samples: u32, // ssr118
    env_view: wgpu::TextureView, // fix173 WREFL173
    env_samp: wgpu::Sampler, // fix173 WREFL173
    env_live: AtomicBool, // fix173 WREFL173: the map holds this session's clouds
    env_tick: std::sync::atomic::AtomicU32, // fix173 WREFL173: redraw every 2nd frame
}

/// fix173 WREFL173: sky map size (hemi-octahedral, 256^2 = ~65k cloud rays per frame, ~3 % of a 1080p sky).
const ENV173_N: u32 = 256;

impl State {
    pub(crate) fn new(device: &wgpu::Device, samples: u32) -> Self {
        let f = wgpu::ShaderStages::FRAGMENT;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water118 shadow+depth"),
            entries: &[
                wgpu::BindGroupLayoutEntry { binding: 0, visibility: f, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2Array, multisampled: false }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: f, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison), count: None },
                wgpu::BindGroupLayoutEntry { binding: 2, visibility: f, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 4, visibility: f, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: samples > 1 }, count: None },
                // ssr118: opaque scene colour (resolved before the water); 1x1 dummy = SSR off
                wgpu::BindGroupLayoutEntry { binding: 5, visibility: f, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None },
                // fix173 WREFL173 (#253): CLOUDS146 sky hemisphere map (a = 0: not drawn -> the old fbm sky) + its sampler
                wgpu::BindGroupLayoutEntry { binding: 6, visibility: f, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 7, visibility: f, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
            ],
        });
        // fix173 WREFL173: 256^2 sky map (zero-initialised = alpha 0 = unused until clouds146 draws it)
        let env = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("water118 env173 sky"),
            size: wgpu::Extent3d { width: ENV173_N, height: ENV173_N, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: crate::clouds146::ENV173_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let env_view = env.create_view(&Default::default());
        let env_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("water118 env173"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self { layout, copy: std::sync::Mutex::new(None), samples, env_view, env_samp, env_live: AtomicBool::new(false), env_tick: std::sync::atomic::AtomicU32::new(0) }
    }

    /// fix173 WREFL173: clear the sky map to alpha 0 (Clouds switched back to Retail / WREFL173 off at runtime).
    pub(crate) fn clear_env173(&self, encoder: &mut wgpu::CommandEncoder) {
        let _ = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("water118 env173 clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.env_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    }

    /// fix173 WREFL173: the sky map view (render target of clouds146::draw_env173).
    pub(crate) fn env173_view(&self) -> &wgpu::TextureView {
        &self.env_view
    }

    /// fix173 WREFL173: this frame draws the map (true) or not; returns true when the map must be cleared now
    /// (it was drawn before and is not any more -> alpha 0 = the water falls back to its old fbm sky).
    pub(crate) fn env173_frame(&self, drawn: bool) -> bool {
        let was = self.env_live.swap(drawn, Ordering::Relaxed);
        was && !drawn
    }

    /// fix173 WREFL173: redraw the map this frame? Every 2nd frame once it holds clouds (slow drift; halves the ~0.1 ms cost).
    pub(crate) fn env173_due(&self) -> bool {
        let n = self.env_tick.fetch_add(1, Ordering::Relaxed);
        !self.env_live.load(Ordering::Relaxed) || n % 2 == 0
    }

    /// (scene depth, copy target, group 3 bind group, ssr118 scene colour resolve view) for this frame; None = no scene depth known.
    pub(crate) fn prepare(&self, device: &wgpu::Device, shadow: &crate::shadow::ShadowMap, color_format: wgpu::TextureFormat) -> Option<(wgpu::Texture, wgpu::Texture, wgpu::BindGroup, Option<wgpu::TextureView>)> {
        let src = SCENE_DEPTH.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
        let mut c = self.copy.lock().unwrap_or_else(|e| e.into_inner());
        let ok = c.as_ref().is_some_and(|(t, _, _)| t.size() == src.size() && t.sample_count() == src.sample_count());
        if !ok {
            let t = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("water118 scene depth"),
                size: src.size(),
                mip_level_count: 1,
                sample_count: src.sample_count(),
                dimension: wgpu::TextureDimension::D2,
                format: src.format(),
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::RENDER_ATTACHMENT, // wgpu: multisampled textures need RENDER_ATTACHMENT
                view_formats: &[],
            });
            let v = t.create_view(&Default::default());
            // ssr118: single-sample colour = resolve target of the opaque half (MSAA only); else a 1x1 dummy (shader: SSR off)
            let ssr = ssr_on() && self.samples > 1;
            let csize = if ssr { wgpu::Extent3d { width: src.size().width, height: src.size().height, depth_or_array_layers: 1 } } else { wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 } };
            let ct = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("ssr118 scene colour"),
                size: csize,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: color_format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let cv = ct.create_view(&Default::default());
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("water118 shadow+depth"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&shadow.view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&shadow.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: shadow.uniform.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&v) },
                    wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&cv) }, // ssr118
                    wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&self.env_view) }, // fix173 WREFL173
                    wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::Sampler(&self.env_samp) }, // fix173 WREFL173
                ],
            });
            *c = Some((t, bg, if ssr { Some(cv) } else { None }));
        }
        let (t, bg, cv) = c.as_ref()?;
        Some((src, t.clone(), bg.clone(), cv.clone()))
    }
}
