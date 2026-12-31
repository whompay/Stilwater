// SPDX-License-Identifier: Apache-2.0
//! sky146 (SR1_ISSUES #253): Options > Graphics > Clouds. Retail (default) = the sky pipeline in shader.wgsl (fs_sky,
//! today's look, unchanged). Enhanced = this pipeline (clouds146.wgsl): the same sky gradient / sun / stars, plus a
//! raymarched cumulus slab (1.4-3.4 km, perlin-worley shape map + 3D worley detail, 3-tap sun shadowing, TOD lit) and
//! a thin cirrus sheet at 8 km, both drifting with the wind. Drawn INSTEAD of fs_sky at the same place (after the
//! opaque world, depth Equal at the far plane) so clouds never draw over geometry.
//! STILWATER_CLOUDS146=1 forces Enhanced, =0 forces Retail (QA); unset = the menu value.
//! STILWATER_CLOUDS146_STEPS = primary march steps (default 16), STILWATER_CLOUDS146_COVER = base coverage (default 0.55),
//! STILWATER_CLOUDS146_WIND = wind speed m/s (default 45, coord146). Director weather slider (#70 Y/U) raises coverage -> overcast.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

static ENHANCED: AtomicBool = AtomicBool::new(false);
static WEATHER: AtomicU32 = AtomicU32::new(0);

/// sky146: env override: Some(true/false) = forced, None = menu.
fn env_force() -> Option<bool> {
    static V: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *V.get_or_init(|| match std::env::var("STILWATER_CLOUDS146").as_deref().map(str::trim) {
        Ok("1") => Some(true),
        Ok("0") => Some(false),
        _ => None,
    })
}

fn env_f(name: &str, def: f32) -> f32 {
    std::env::var(name).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(def)
}

/// Menu value (true = Enhanced). Called by the app's options apply.
pub fn set_enhanced(on: bool) {
    ENHANCED.store(on, Ordering::Relaxed);
}

/// Director weather slider 0 (normal) .. 1 (overcast).
pub fn set_weather(w: f32) {
    WEATHER.store(w.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
}

/// Draw the Enhanced cloud sky this frame?
pub fn enhanced() -> bool {
    env_force().unwrap_or_else(|| ENHANCED.load(Ordering::Relaxed))
}

pub(crate) fn shader_source() -> String {
    format!("{}\n{}", include_str!("common.wgsl"), include_str!("clouds146.wgsl"))
}

/// fix173 WREFL173: format of the water reflection sky map (water118.rs owns the texture).
pub(crate) const ENV173_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// fix173 WREFL173 (#253): STILWATER_WREFL173=0 = old (Enhanced water reflects its own fbm clouds, not CLOUDS146).
pub fn wrefl173_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_WREFL173").map_or(true, |v| v.trim() != "0"))
}

const SHAPE_N: usize = 256;
const DETAIL_N: usize = 32;
/// World size of one shape / detail tile (m); the wind offset wraps at SHAPE_TILE (a multiple of DETAIL_TILE).
const SHAPE_TILE: f32 = 16384.0;

pub(crate) struct State {
    pipe: wgpu::RenderPipeline,
    env_pipe: wgpu::RenderPipeline, // fix173 WREFL173: fs_env146 into the water reflection sky map
    layout: wgpu::BindGroupLayout,
    ubuf: wgpu::Buffer,
    bg: std::sync::OnceLock<wgpu::BindGroup>,
    t0: std::time::Instant,
    steps: f32,
    cover: f32,
    wind: f32,
}

impl State {
    pub(crate) fn new(device: &wgpu::Device, globals_layout: &wgpu::BindGroupLayout, color_format: wgpu::TextureFormat, depth_format: wgpu::TextureFormat, samples: u32) -> Self {
        let f = wgpu::ShaderStages::FRAGMENT;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("clouds146"),
            entries: &[
                wgpu::BindGroupLayoutEntry { binding: 0, visibility: f, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: f, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 2, visibility: f, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D3, multisampled: false }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 3, visibility: f, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("clouds146"),
            bind_group_layouts: &[Some(globals_layout), Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("clouds146"),
            source: wgpu::ShaderSource::Wgsl(shader_source().into()),
        });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("clouds146"),
            layout: Some(&pl),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_sky146"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
            // Same as the retail sky: far plane (reverse-Z depth 0), Equal = only where nothing was drawn.
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Equal),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_sky146"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: color_format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        // fix173 WREFL173 (#253): same sky/clouds shader into the 256^2 hemisphere map the Enhanced water reflects.
        let env_pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("clouds146 env173"),
            layout: Some(&pl),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_sky146"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_env146"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: ENV173_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("clouds146"),
            size: 48,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipe, env_pipe, layout, ubuf, bg: std::sync::OnceLock::new(), t0: std::time::Instant::now(),
            steps: env_f("STILWATER_CLOUDS146_STEPS", 16.0).clamp(4.0, 64.0),
            cover: env_f("STILWATER_CLOUDS146_COVER", 0.55).clamp(0.0, 1.0),
            wind: env_f("STILWATER_CLOUDS146_WIND", 45.0) /* coord146: was 22 = looked frozen */,
        }
    }

    pub(crate) fn pipeline(&self) -> &wgpu::RenderPipeline {
        &self.pipe
    }

    /// fix173 WREFL173 (#253): render this frame's sky + Enhanced clouds into the water reflection map `env`
    /// (hemi-octahedral upper hemisphere, see fs_env146). Call after prepare() wrote this frame's uniforms.
    pub(crate) fn draw_env173(&self, encoder: &mut wgpu::CommandEncoder, globals: &wgpu::BindGroup, group: &wgpu::BindGroup, env: &wgpu::TextureView) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clouds146 env173"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: env,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.env_pipe);
        pass.set_bind_group(0, globals, &[]);
        pass.set_bind_group(1, group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Uniforms for this frame + the bind group (noise maps built on first use, ~tens of ms once).
    pub(crate) fn prepare(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> &wgpu::BindGroup {
        let t = self.t0.elapsed().as_secs_f64();
        let w = f32::from_bits(WEATHER.load(Ordering::Relaxed));
        // Wind from the south-west; offsets wrap at the shape tile so f32 stays exact.
        let (wx, wz) = (0.83f64, 0.56f64);
        let tile = SHAPE_TILE as f64;
        let ox = (t * self.wind as f64 * wx).rem_euclid(tile) as f32;
        let oz = (t * self.wind as f64 * wz).rem_euclid(tile) as f32;
        let ox2 = (t * self.wind as f64 * 1.7 * wx).rem_euclid(tile * 2.0) as f32;
        let oz2 = (t * self.wind as f64 * 1.7 * wz).rem_euclid(tile * 2.0) as f32;
        let cover = (self.cover + w * 0.45).min(1.0);
        let u: [f32; 12] = [
            cover, 1.0 + w * 0.8, w, self.steps,
            ox, oz, ox2, oz2,
            (t.rem_euclid(4096.0)) as f32, 0.0, 0.0, 0.0,
        ];
        let mut bytes = [0u8; 48];
        for (i, v) in u.iter().enumerate() { bytes[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes()); }
        queue.write_buffer(&self.ubuf, 0, &bytes);
        self.bg.get_or_init(|| self.make_group(device, queue))
    }

    fn make_group(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::BindGroup {
        let t0 = std::time::Instant::now();
        let (shape_levels, detail) = noise_maps();
        let mips = shape_levels.len() as u32;
        let shape = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("clouds146 shape"),
            size: wgpu::Extent3d { width: SHAPE_N as u32, height: SHAPE_N as u32, depth_or_array_layers: 1 },
            mip_level_count: mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (l, data) in shape_levels.iter().enumerate() {
            let n = (SHAPE_N >> l) as u32;
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &shape, mip_level: l as u32, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                data,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(n * 4), rows_per_image: None },
                wgpu::Extent3d { width: n, height: n, depth_or_array_layers: 1 },
            );
        }
        let dn = DETAIL_N as u32;
        let det = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("clouds146 detail"),
            size: wgpu::Extent3d { width: dn, height: dn, depth_or_array_layers: dn },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &det, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &detail,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(dn * 4), rows_per_image: Some(dn) },
            wgpu::Extent3d { width: dn, height: dn, depth_or_array_layers: dn },
        );
        let samp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("clouds146"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let sv = shape.create_view(&Default::default());
        let dv = det.create_view(&Default::default());
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clouds146"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.ubuf.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&sv) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&dv) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&samp) },
            ],
        });
        log::info!("sky146: cloud noise maps built in {:.1} ms (shape {}^2 x{} mips, detail {}^3)", t0.elapsed().as_secs_f32() * 1000.0, SHAPE_N, mips, DETAIL_N);
        bg
    }
}

// ------------------------------------------------------------------ tileable noise (CPU, once)

fn hash3(x: i32, y: i32, z: i32, s: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ (z as u32).wrapping_mul(0xcb1a_b31f) ^ s.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^ (h >> 15)
}

fn rnd(x: i32, y: i32, z: i32, s: u32) -> f32 {
    (hash3(x, y, z, s) & 0xff_ffff) as f32 / 16_777_215.0
}

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Periodic 2D value noise, p in cells, period `per` cells.
fn vnoise2(px: f32, py: f32, per: i32, s: u32) -> f32 {
    let (ix, iy) = (px.floor() as i32, py.floor() as i32);
    let (fx, fy) = (fade(px - ix as f32), fade(py - iy as f32));
    let w = |a: i32| a.rem_euclid(per);
    let a = rnd(w(ix), w(iy), 0, s);
    let b = rnd(w(ix + 1), w(iy), 0, s);
    let c = rnd(w(ix), w(iy + 1), 0, s);
    let d = rnd(w(ix + 1), w(iy + 1), 0, s);
    let ab = a + (b - a) * fx;
    let cd = c + (d - c) * fx;
    ab + (cd - ab) * fy
}

/// Periodic 2D worley F1 distance (0..~1), p in cells.
fn worley2(px: f32, py: f32, per: i32, s: u32) -> f32 {
    let (ix, iy) = (px.floor() as i32, py.floor() as i32);
    let mut best = 9.0f32;
    for oy in -1..=1 {
        for ox in -1..=1 {
            let (cx, cy) = (ix + ox, iy + oy);
            let (wx, wy) = (cx.rem_euclid(per), cy.rem_euclid(per));
            let fx = cx as f32 + rnd(wx, wy, 1, s);
            let fy = cy as f32 + rnd(wx, wy, 2, s);
            let d = (fx - px).powi(2) + (fy - py).powi(2);
            best = best.min(d);
        }
    }
    best.sqrt().min(1.0)
}

fn worley3(px: f32, py: f32, pz: f32, per: i32, s: u32) -> f32 {
    let (ix, iy, iz) = (px.floor() as i32, py.floor() as i32, pz.floor() as i32);
    let mut best = 9.0f32;
    for oz in -1..=1 {
        for oy in -1..=1 {
            for ox in -1..=1 {
                let (cx, cy, cz) = (ix + ox, iy + oy, iz + oz);
                let (wx, wy, wz) = (cx.rem_euclid(per), cy.rem_euclid(per), cz.rem_euclid(per));
                let fx = cx as f32 + rnd(wx, wy, wz, s);
                let fy = cy as f32 + rnd(wx, wy, wz, s ^ 0x55);
                let fz = cz as f32 + rnd(wx, wy, wz, s ^ 0xaa);
                let d = (fx - px).powi(2) + (fy - py).powi(2) + (fz - pz).powi(2);
                best = best.min(d);
            }
        }
    }
    best.sqrt().min(1.0)
}

/// Shape map RGBA (R value fbm, G inverted worley fbm, B fine fbm for cirrus, A very low frequency coverage
/// variation) with box-filtered mips, and the 3D detail map (R/G/B worley fbm at 3 frequencies).
pub(crate) fn noise_maps() -> (Vec<Vec<u8>>, Vec<u8>) {
    let n = SHAPE_N;
    let mut base = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let (u, v) = (x as f32 / n as f32, y as f32 / n as f32);
            let mut r = 0.0;
            let mut amp = 0.5;
            let mut per = 6;
            for o in 0..6 {
                r += amp * vnoise2(u * per as f32, v * per as f32, per, 11 + o);
                amp *= 0.5;
                per *= 2;
            }
            let r = r / 0.984;
            let wf = |per: i32, s: u32| 1.0 - worley2(u * per as f32, v * per as f32, per, s);
            let g = wf(5, 21) * 0.625 + wf(11, 22) * 0.25 + wf(23, 23) * 0.125;
            let mut b = 0.0;
            let mut amp = 0.5;
            let mut per = 16;
            for o in 0..4 {
                b += amp * vnoise2(u * per as f32, v * per as f32 * 0.5, per, 31 + o);
                amp *= 0.5;
                per *= 2;
            }
            let b = b / 0.9375;
            let a = vnoise2(u * 2.0, v * 2.0, 2, 41) * 0.65 + vnoise2(u * 4.0, v * 4.0, 4, 42) * 0.35;
            let i = (y * n + x) * 4;
            for (k, val) in [r, g, b, a].iter().enumerate() {
                base[i + k] = (val.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        }
    }
    let mut levels = vec![base];
    let mut sz = n;
    while sz > 1 {
        let prev = levels.last().unwrap();
        let h = sz / 2;
        let mut next = vec![0u8; h * h * 4];
        for y in 0..h {
            for x in 0..h {
                for k in 0..4 {
                    let s = |xx: usize, yy: usize| prev[(yy * sz + xx) * 4 + k] as u32;
                    next[(y * h + x) * 4 + k] = ((s(2 * x, 2 * y) + s(2 * x + 1, 2 * y) + s(2 * x, 2 * y + 1) + s(2 * x + 1, 2 * y + 1) + 2) / 4) as u8;
                }
            }
        }
        levels.push(next);
        sz = h;
    }
    let d = DETAIL_N;
    let mut det = vec![0u8; d * d * d * 4];
    for z in 0..d {
        for y in 0..d {
            for x in 0..d {
                let (u, v, w) = (x as f32 / d as f32, y as f32 / d as f32, z as f32 / d as f32);
                let wf = |per: i32, s: u32| 1.0 - worley3(u * per as f32, v * per as f32, w * per as f32, per, s);
                let (a, b, c) = (wf(3, 51), wf(6, 52), wf(12, 53));
                let i = ((z * d + y) * d + x) * 4;
                det[i] = (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                det[i + 1] = (b.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                det[i + 2] = (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                det[i + 3] = 255;
            }
        }
    }
    (levels, det)
}

#[cfg(test)]
mod tests {
    #[test]
    fn clouds146_shader_validates() {
        let src = super::shader_source();
        let m = naga::front::wgsl::parse_str(&src).expect("clouds146 wgsl parse");
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&m).expect("clouds146 wgsl valid");
    }

    #[test]
    fn clouds146_noise_tiles() {
        let (levels, det) = super::noise_maps();
        assert_eq!(levels.len(), 9);
        assert_eq!(det.len(), 32 * 32 * 32 * 4);
        let l0 = &levels[0];
        let avg: f32 = l0.chunks(4).map(|p| p[0] as f32).sum::<f32>() / (256.0 * 256.0);
        assert!(avg > 60.0 && avg < 190.0, "shape R mean {avg}");
    }
}
