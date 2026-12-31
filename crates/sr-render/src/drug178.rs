// SPDX-License-Identifier: Apache-2.0
//! drug178 (SR1_ISSUES #44): the retail SR1 drunk / high screen effect, one pass after the tonemap and before the HUD.
//!
//! VERIFIED (exe sub_8245B680 + its cvars, values from the image): `drunk` and `high` (0..1) are the running drug points x 0.01;
//! - drunk: blur radius 10 x drunk, feedback strength 0.9 x sqrt(drunk);
//! - high: distortion range 15 x high with a sliding map (0.07, 0.08 uv per second, texture mf_test_weed_fx.tga of the player's own
//!   files), haze 0.8 x high, feedback strength 0.8 x sqrt(high);
//! - both: feedback = mix of the two by share drunk / (drunk + high).
//! GUESSED (the retail pixel shader was not decoded): the kernel, ranges = pixels at 720p, haze = soft glow of the blurred picture,
//! feedback = share of the last shown frame, made frame-rate independent from the retail 30 fps step.
//! Idle cost: one relaxed atomic load per frame; the textures are made at the first use and dropped 2 s after the last.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Level {
    pub drunk: f32,
    pub high: f32,
}

static ACTIVE: AtomicBool = AtomicBool::new(false);
static LEVEL: Mutex<Level> = Mutex::new(Level { drunk: 0.0, high: 0.0 });
static MAP: Mutex<Option<(u32, u32, Vec<u8>)>> = Mutex::new(None);

/// Per frame from the game: 0 / 0 = off.
pub fn set_level(l: Level) {
    let l = Level { drunk: l.drunk.clamp(0.0, 1.0), high: l.high.clamp(0.0, 1.0) };
    let on = l.drunk > 1e-4 || l.high > 1e-4; // retail threshold
    if on || ACTIVE.load(Ordering::Relaxed) {
        if let Ok(mut g) = LEVEL.lock() { *g = l; }
        ACTIVE.store(on, Ordering::Relaxed);
    }
}

/// The distortion map (RGBA8) from the player's game files, once.
pub fn set_map(w: u32, h: u32, rgba: Vec<u8>) {
    if w == 0 || h == 0 || rgba.len() != (w * h * 4) as usize { return; }
    if let Ok(mut m) = MAP.lock() { *m = Some((w, h, rgba)); }
}

/// Retail numbers for a level: (blur radius, distortion range, haze, feedback at 30 fps).
pub fn numbers(l: Level) -> [f32; 4] {
    let (fd, fh) = (0.9 * l.drunk.sqrt(), 0.8 * l.high.sqrt());
    let fb = match (l.drunk > 1e-4, l.high > 1e-4) {
        (true, true) => { let k = l.drunk / (l.drunk + l.high); fd * k + fh * (1.0 - k) }
        (true, false) => fd,
        (false, true) => fh,
        _ => 0.0,
    };
    [10.0 * l.drunk, 15.0 * l.high, 0.8 * l.high, fb]
}

struct Gpu {
    size: (u32, u32),
    scene: wgpu::TextureView,
    hist: [wgpu::TextureView; 2],
    g_fx: [wgpu::BindGroup; 2],
    g_copy: [wgpu::BindGroup; 2],
    uniform: wgpu::Buffer,
    fx: wgpu::RenderPipeline,
    copy: wgpu::RenderPipeline,
    flip: usize,
    fresh: bool,
    last: std::time::Instant,
    slide: [f32; 2],
}

pub(crate) struct State {
    format: wgpu::TextureFormat,
    gpu: Mutex<Option<Gpu>>,
}

const HIST: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

fn tex(device: &wgpu::Device, label: &str, w: u32, h: u32, format: wgpu::TextureFormat, extra: wgpu::TextureUsages) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | extra,
        view_formats: &[],
    })
}

fn build(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat, w: u32, h: u32) -> Gpu {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("drug178"), source: wgpu::ShaderSource::Wgsl(include_str!("drug178.wgsl").into()) });
    let t = |b: u32| wgpu::BindGroupLayoutEntry {
        binding: b,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    };
    let s = |b: u32| wgpu::BindGroupLayoutEntry { binding: b, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None };
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("drug178"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            },
            t(1), t(2), t(3), s(4), s(5),
        ],
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("drug178"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
    let pipe = |fs: &str, format: wgpu::TextureFormat| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("drug178"),
        layout: Some(&pl),
        vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_full"), compilation_options: Default::default(), buffers: &[] },
        primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some(fs),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
        }),
        multiview_mask: None,
        cache: None,
    });
    let uniform = device.create_buffer(&wgpu::BufferDescriptor { label: Some("drug178"), size: 48, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    let (mw, mh, map) = MAP.lock().ok().and_then(|m| m.clone()).unwrap_or((1, 1, vec![128, 128, 255, 255]));
    let mt = tex(device, "drug178 map", mw, mh, wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::COPY_DST);
    queue.write_texture(
        wgpu::TexelCopyTextureInfo { texture: &mt, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
        &map,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(mw * 4), rows_per_image: Some(mh) },
        wgpu::Extent3d { width: mw, height: mh, depth_or_array_layers: 1 },
    );
    let mv = mt.create_view(&Default::default());
    let ra = wgpu::TextureUsages::RENDER_ATTACHMENT;
    let scene = tex(device, "drug178 scene", w, h, format, ra).create_view(&Default::default());
    let hist = [0, 1].map(|_| tex(device, "drug178 history", w, h, HIST, ra).create_view(&Default::default()));
    let samp = |mode: wgpu::AddressMode| device.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: mode,
        address_mode_v: mode,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let (clamp, rep) = (samp(wgpu::AddressMode::ClampToEdge), samp(wgpu::AddressMode::Repeat));
    let group = |a: &wgpu::TextureView, b: &wgpu::TextureView| device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("drug178"),
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(a) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(b) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&mv) },
            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&clamp) },
            wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&rep) },
        ],
    });
    // fx pass i draws into hist[i] and reads hist[1 - i]; copy i shows hist[i]
    let g_fx = [group(&scene, &hist[1]), group(&scene, &hist[0])];
    let g_copy = [group(&hist[0], &scene), group(&hist[1], &scene)];
    log::info!("drug178: screen effect targets {w}x{h}, map {mw}x{mh}");
    Gpu { size: (w, h), fx: pipe("fs_fx", HIST), copy: pipe("fs_copy", format), scene, hist, g_fx, g_copy, uniform, flip: 0, fresh: true, last: std::time::Instant::now(), slide: [0.0; 2] }
}

impl State {
    pub(crate) fn new(format: wgpu::TextureFormat) -> Self {
        Self { format, gpu: Mutex::new(None) }
    }

    /// The view the scene must be composited into this frame (then call [`State::encode`]); None = no effect, draw to the target.
    pub(crate) fn begin(&self, device: &wgpu::Device, queue: &wgpu::Queue, w: u32, h: u32) -> Option<wgpu::TextureView> {
        let mut g = self.gpu.lock().ok()?;
        if !ACTIVE.load(Ordering::Relaxed) {
            if g.as_ref().is_some_and(|x| x.last.elapsed().as_secs_f32() > 2.0) { *g = None; }
            return None;
        }
        if g.as_ref().is_none_or(|x| x.size != (w, h)) { *g = Some(build(device, queue, self.format, w, h)); }
        let x = g.as_mut()?;
        if x.last.elapsed().as_secs_f32() > 0.5 { x.fresh = true; } // a gap: no old picture in the feedback
        Some(x.scene.clone())
    }

    pub(crate) fn encode(&self, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
        let Ok(mut g) = self.gpu.lock() else { return };
        let Some(x) = g.as_mut() else { return };
        let l = LEVEL.lock().map(|l| *l).unwrap_or_default();
        let dt = x.last.elapsed().as_secs_f32().clamp(0.001, 0.1);
        x.last = std::time::Instant::now();
        x.slide = [(x.slide[0] + 0.07 * dt).fract(), (x.slide[1] + 0.08 * dt).fract()];
        let [blur, dist, haze, fb] = numbers(l);
        let k = x.size.1 as f32 / 720.0;
        let px = [k / x.size.0 as f32, k / x.size.1 as f32];
        let fb = if x.fresh { 0.0 } else { fb.clamp(0.0, 0.98).powf(dt * 30.0) };
        x.fresh = false;
        let u: [f32; 12] = [x.slide[0], x.slide[1], dist * px[0], dist * px[1], blur * px[0], blur * px[1], haze, fb, 6.0 * px[0], 6.0 * px[1], 0.0, 0.0];
        queue.write_buffer(&x.uniform, 0, bytemuck::cast_slice(&u));
        let i = x.flip;
        x.flip = 1 - i;
        for (view, pipe, group) in [(&x.hist[i], &x.fx, &x.g_fx[i]), (target, &x.copy, &x.g_copy[i])] {
            let mut p = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("drug178"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            p.set_pipeline(pipe);
            p.set_bind_group(0, group, &[]);
            p.draw(0..3, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drug178_retail_numbers() {
        assert_eq!(numbers(Level::default()), [0.0; 4]);
        let n = numbers(Level { drunk: 1.0, high: 0.0 });
        assert!((n[0] - 10.0).abs() < 1e-5 && n[1] == 0.0 && n[2] == 0.0 && (n[3] - 0.9).abs() < 1e-5);
        let n = numbers(Level { drunk: 0.0, high: 0.25 });
        assert!(n[0] == 0.0 && (n[1] - 3.75).abs() < 1e-5 && (n[2] - 0.2).abs() < 1e-5 && (n[3] - 0.4).abs() < 1e-5);
        let n = numbers(Level { drunk: 1.0, high: 1.0 });
        assert!((n[3] - 0.85).abs() < 1e-5);
    }
}
