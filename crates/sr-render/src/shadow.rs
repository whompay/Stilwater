// SPDX-License-Identifier: Apache-2.0
//! Cascaded sun/moon shadow maps.
//!
//! Three orthographic depth cascades fitted around the camera frustum up to
//! [`ShadowConfig::max_distance`], texel-snapped so the image does not shimmer
//! while the camera moves. The renderer draws opaque and alpha-tested world
//! geometry plus entities into each layer before the colour pass; the world
//! and entity shaders then attenuate only the direct sun/moon term
//! (`shadow.wgsl`). Ambient, fill and fog are untouched.
//!
//! Map size, distance, split and bias values are GUESSED (tuned by eye against
//! the retail captures); SR1's own shadow parameters are not decoded yet.

use glam::{Mat4, Vec3};

pub const CASCADE_COUNT: usize = 3;

#[derive(Clone, Copy, Debug)]
pub struct ShadowConfig {
    /// Width/height of each cascade layer in texels.
    pub map_size: u32,
    /// Mix of logarithmic (1) and uniform (0) cascade splits.
    pub split_lambda: f32,
    /// Shadows end (fade out) at this view distance in metres.
    pub max_distance: f32,
    /// Extra light-space depth behind the slice (receivers) in metres.
    pub z_margin: f32,
    /// Extra light-space depth towards the light for casters outside the slice.
    pub caster_reach: f32,
    /// Constant depth bias in metres.
    pub bias: f32,
    /// Normal offset in cascade texels (scaled by 1 - N.L).
    pub normal_bias: f32,
    pub enabled: bool,
}

impl Default for ShadowConfig {
    fn default() -> Self {
        // GUESSED: tuned by eye.
        Self {
            map_size: 2048,
            split_lambda: shadow54_lambda(), // look54: was 0.72 (STILWATER_SHADOW54_LAMBDA)
            max_distance: 420.0,
            z_margin: 20.0,
            caster_reach: 400.0,
            bias: 0.12,
            normal_bias: 1.5,
            enabled: true,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ShadowCamera {
    pub eye: Vec3,
    pub forward: Vec3,
    pub fov_y_radians: f32,
    pub aspect: f32,
    pub near: f32,
    pub far: f32,
    /// Unit vector from a receiver towards the sun/moon.
    pub light_direction: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub struct Cascade {
    pub near: f32,
    pub far: f32,
    pub view: Mat4,
    pub view_proj: Mat4,
    pub world_center: Vec3,
    pub extent: f32,
    pub texel_world: f32,
    /// Light-space depth range (z_far - z_near) in metres.
    pub depth_range: f32,
}

impl Cascade {
    /// Conservative test: may a box with these world bounds touch this
    /// cascade's light volume?
    pub fn touches_aabb(&self, min: Vec3, max: Vec3) -> bool {
        let c = (min + max) * 0.5;
        let r = (max - min).length() * 0.5;
        let p = self.view_proj.transform_point3(c);
        // Clip-space units: x/y span 2 over 2*extent metres, z spans 1 over depth_range.
        let rx = r / self.extent.max(1e-3);
        let rz = r / self.depth_range.max(1e-3);
        p.x.abs() <= 1.0 + rx && p.y.abs() <= 1.0 + rx && p.z >= -rz && p.z <= 1.0 + rz
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ShadowFrame {
    pub cascades: [Cascade; CASCADE_COUNT],
}

/// GPU layout of `ShadowData` in `shadow.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ShadowUniform {
    pub matrices: [f32; 48],
    /// x/y/z = cascade far distances, w = fade-out end distance.
    pub splits: [f32; 4],
    /// x = bias (m), y = normal offset (texels), z = map size, w = enabled.
    pub params: [f32; 4],
    /// Per-cascade texel size in metres.
    pub texel: [f32; 4],
    /// Per-cascade light-space depth range in metres.
    pub depth_range: [f32; 4],
}

impl ShadowFrame {
    pub fn uniform(self, config: ShadowConfig) -> ShadowUniform {
        let mut matrices = [0.0; 48];
        let mut texel = [1.0; 4];
        texel[3] = shadow54_pcf_step() * crate::gfx70::shadow_soft(); // look54: PCF tap spacing in texels (w slot was unused); perfgpu70: x tweak 'Shadow Softness'
        let mut depth_range = [1.0; 4];
        for (i, c) in self.cascades.iter().enumerate() {
            matrices[i * 16..i * 16 + 16].copy_from_slice(&c.view_proj.to_cols_array());
            texel[i] = c.texel_world;
            depth_range[i] = c.depth_range;
        }
        depth_range[3] = crate::gfx70::shadow_cascades().round().clamp(1.0, 3.0); // perfgpu70: cascades drawn (shadow.wgsl fallback guard)
        ShadowUniform {
            matrices,
            splits: [self.cascades[0].far, self.cascades[1].far, self.cascades[2].far, self.cascades[2].far],
            params: [config.bias, config.normal_bias, config.map_size.max(1) as f32, config.enabled as u8 as f32 * (1.0 + if crate::entity::shadow149_on() { 2.0 } else { 0.0 } + if shadow149_dbg() { 1.0 } else { 0.0 })], // shadow149: w = 1 old, 3 cascade blend, +1 debug tint
            texel,
            depth_range,
        }
    }
}

fn corners(camera: ShadowCamera, near: f32, far: f32) -> [Vec3; 8] {
    let f = camera.forward.normalize_or(Vec3::NEG_Z);
    let r = f.cross(Vec3::Y).normalize_or(Vec3::X);
    let u = r.cross(f).normalize_or(Vec3::Y);
    let hn = (camera.fov_y_radians * 0.5).tan().abs() * near;
    let hf = (camera.fov_y_radians * 0.5).tan().abs() * far;
    let wn = hn * camera.aspect.max(0.01);
    let wf = hf * camera.aspect.max(0.01);
    let cn = camera.eye + f * near;
    let cf = camera.eye + f * far;
    [
        cn - r * wn - u * hn,
        cn + r * wn - u * hn,
        cn - r * wn + u * hn,
        cn + r * wn + u * hn,
        cf - r * wf - u * hf,
        cf + r * wf - u * hf,
        cf - r * wf + u * hf,
        cf + r * wf + u * hf,
    ]
}

/// Fits three orthographic projections around slices of the camera frustum.
/// Each slice is enclosed in a sphere (rotation invariant extent) and its
/// centre is snapped to light-space texels. Returns `None` for invalid input.
pub fn fit_cascades(camera: ShadowCamera, config: ShadowConfig) -> Option<ShadowFrame> {
    if !camera.eye.is_finite()
        || !camera.forward.is_finite()
        || !camera.light_direction.is_finite()
        || !camera.fov_y_radians.is_finite()
        || !camera.aspect.is_finite()
        || !camera.near.is_finite()
        || !camera.far.is_finite()
        || camera.far <= camera.near
    {
        return None;
    }
    let near = camera.near.max(0.01);
    let far = camera.far.min(config.max_distance.max(near + 1.0)).max(near + 0.01);
    let lambda = config.split_lambda.clamp(0.0, 1.0);
    let light = camera.light_direction.normalize_or(Vec3::Y);
    let up = if light.dot(Vec3::Y).abs() > 0.95 { Vec3::X } else { Vec3::Y };
    let reach = config.caster_reach.max(1.0);
    let margin = config.z_margin.max(1.0);
    let blank = Cascade {
        near,
        far: near,
        view: Mat4::IDENTITY,
        view_proj: Mat4::IDENTITY,
        world_center: camera.eye,
        extent: 1.0,
        texel_world: 1.0,
        depth_range: 1.0,
    };
    let mut out = [blank; CASCADE_COUNT];
    let mut previous = near;
    let nc70 = (crate::gfx70::shadow_cascades().round() as usize).clamp(1, CASCADE_COUNT); // perfgpu70: fewer cascades cover the same distance
    for (i, c) in out.iter_mut().enumerate().take(nc70) {
        let t = (i + 1) as f32 / nc70 as f32;
        let log_split = near * (far / near).powf(t);
        let uni_split = near + (far - near) * t;
        let split = (log_split * lambda + uni_split * (1.0 - lambda)).clamp(previous, far);
        let pts = corners(camera, previous, split);
        let mut center = pts.iter().copied().sum::<Vec3>() / pts.len() as f32;
        let radius = pts.iter().map(|p| (*p - center).length()).fold(1.0_f32, f32::max).ceil();
        let extent = radius.max(1.0);
        let texel = (extent * 2.0) / config.map_size.max(1) as f32;
        // Snap the centre in a light basis that does not depend on the centre.
        let basis = Mat4::look_at_rh(Vec3::ZERO, -light, up);
        let mut lc = basis.transform_point3(center);
        lc.x = (lc.x / texel).round() * texel;
        lc.y = (lc.y / texel).round() * texel;
        center = basis.inverse().transform_point3(lc);
        let dist = radius + reach;
        let view = Mat4::look_at_rh(center + light * dist, center, up);
        let mut z_far = f32::MIN;
        for p in pts {
            z_far = z_far.max(-view.transform_point3(p).z);
        }
        let z_near = 0.5_f32;
        let z_far = (z_far + margin).max(z_near + 1.0);
        c.near = previous;
        c.far = split;
        c.view = view;
        c.view_proj = Mat4::orthographic_rh(-extent, extent, -extent, extent, z_near, z_far) * view;
        c.world_center = center;
        c.extent = extent;
        c.texel_world = texel;
        c.depth_range = z_far - z_near;
        previous = split;
    }
    for i in nc70..CASCADE_COUNT { out[i] = out[nc70 - 1]; out[i].near = out[i].far; } // perfgpu70: unused (not drawn, shader skips)
    Some(ShadowFrame { cascades: out })
}

/// The depth array and the bind groups that read and write it.
pub struct ShadowMap {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    layers: [wgpu::TextureView; CASCADE_COUNT],
    pub sampler: wgpu::Sampler,
    pub uniform: wgpu::Buffer,
    cascade_uniforms: [wgpu::Buffer; CASCADE_COUNT],
    /// Depth-pass group 3: only the cascade matrix (the array itself is the
    /// attachment, so it must not be bound for sampling in that pass).
    cascade_groups: [wgpu::BindGroup; CASCADE_COUNT],
    /// Group 3 layout of the lit colour pipelines.
    pub layout: wgpu::BindGroupLayout,
    /// Group 3 layout of the depth pipelines.
    pub depth_layout: wgpu::BindGroupLayout,
    pub bind_group: wgpu::BindGroup,
    pub config: ShadowConfig,
}

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages, size: u64) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: wgpu::BufferSize::new(size),
        },
        count: None,
    }
}

impl ShadowMap {
    pub fn new(device: &wgpu::Device, config: ShadowConfig) -> Self {
        let size = config.map_size.max(256);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sun shadow cascades"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: CASCADE_COUNT as u32 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("shadow array"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            array_layer_count: Some(CASCADE_COUNT as u32),
            ..Default::default()
        });
        let layers = std::array::from_fn(|i| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("shadow cascade"),
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: i as u32,
                array_layer_count: Some(1),
                ..Default::default()
            })
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow pcf"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let usize_bytes = std::mem::size_of::<ShadowUniform>() as u64;
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow cascades"),
            size: usize_bytes,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cascade_uniforms = std::array::from_fn(|_| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("shadow cascade matrix"),
                size: 64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow sampling"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
                uniform_entry(2, wgpu::ShaderStages::FRAGMENT, usize_bytes),
            ],
        });
        let depth_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow depth"),
            entries: &[uniform_entry(3, wgpu::ShaderStages::VERTEX, 64)],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow sampling"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: uniform.as_entire_binding() },
            ],
        });
        let cascade_groups = std::array::from_fn(|i| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("shadow depth cascade"),
                layout: &depth_layout,
                entries: &[wgpu::BindGroupEntry { binding: 3, resource: cascade_uniforms[i].as_entire_binding() }],
            })
        });
        Self { texture, view, layers, sampler, uniform, cascade_uniforms, cascade_groups, layout, depth_layout, bind_group, config }
    }

    pub fn upload(&self, queue: &wgpu::Queue, frame: &ShadowFrame) {
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&frame.uniform(self.config)));
        for (c, buffer) in frame.cascades.iter().zip(&self.cascade_uniforms) {
            queue.write_buffer(buffer, 0, bytemuck::cast_slice(&c.view_proj.to_cols_array()));
        }
    }

    /// Writes `enabled = 0` so lit shaders skip the lookup (map not drawn).
    pub fn upload_disabled(&self, queue: &wgpu::Queue) {
        let mut u: ShadowUniform = bytemuck::Zeroable::zeroed();
        u.params = [0.0, 0.0, 1.0, 0.0];
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&u));
    }

    pub fn cascade_bind_group(&self, index: usize) -> Option<&wgpu::BindGroup> {
        self.cascade_groups.get(index)
    }

    /// Opens one depth-only pass on cascade `index` (cleared to far = 1).
    pub fn begin<'a>(&'a self, encoder: &'a mut wgpu::CommandEncoder, index: usize) -> Option<wgpu::RenderPass<'a>> {
        let view = self.layers.get(index)?;
        Some(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sun shadow cascade"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> ShadowCamera {
        ShadowCamera {
            eye: Vec3::new(3.0, 4.0, 5.0),
            forward: Vec3::new(0.0, -0.1, -1.0),
            fov_y_radians: 60f32.to_radians(),
            aspect: 16.0 / 9.0,
            near: 0.25,
            far: 2500.0,
            light_direction: Vec3::new(-0.4, 0.8, 0.2),
        }
    }

    #[test]
    fn splits_are_monotonic_and_finite() {
        let f = fit_cascades(camera(), ShadowConfig::default()).unwrap();
        assert!(f.cascades.windows(2).all(|w| w[0].far <= w[1].near));
        assert!(f.cascades.iter().all(|c| c.view_proj.to_cols_array().iter().all(|x| x.is_finite())));
        assert!((f.cascades[2].far - ShadowConfig::default().max_distance).abs() < 1e-3);
    }

    #[test]
    fn slice_points_land_inside_their_cascade() {
        let cam = camera();
        let f = fit_cascades(cam, ShadowConfig::default()).unwrap();
        for c in &f.cascades {
            for p in corners(cam, c.near, c.far) {
                let q = c.view_proj.transform_point3(p);
                assert!(q.x.abs() <= 1.0 && q.y.abs() <= 1.0 && (0.0..=1.0).contains(&q.z), "{q:?}");
            }
        }
    }

    #[test]
    fn snap_is_stable_below_a_texel() {
        let cfg = ShadowConfig { map_size: 1024, ..Default::default() };
        let a = fit_cascades(camera(), cfg).unwrap();
        let mut c = camera();
        c.eye += Vec3::splat(0.00001);
        let b = fit_cascades(c, cfg).unwrap();
        assert!((a.cascades[0].world_center - b.cascades[0].world_center).length() < 0.01);
    }

    #[test]
    fn invalid_input_is_rejected() {
        let mut c = camera();
        c.far = c.near;
        assert!(fit_cascades(c, ShadowConfig::default()).is_none());
    }
}

/// look54: retail SR1 sun shadows are sharp-edged (bench l54r_j14: loader/player shadows crisp,
/// 21/23/28 vs lit 84/76/77); ours were 3x3 PCF at 1-texel spacing (~3 texel blur). SHADOW54 =
/// 0.5-texel spacing (with the bilinear compare ~1.5 texel edge). STILWATER_SHADOW54=0 = old 1.0;
/// STILWATER_SHADOW54_STEP=<f> custom.
pub fn shadow54_pcf_step() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| {
        if std::env::var("STILWATER_SHADOW54").as_deref() == Ok("0") { return 1.0; }
        std::env::var("STILWATER_SHADOW54_STEP").ok().and_then(|v| v.parse().ok()).unwrap_or(0.5)
    })
}

/// shadow149: log the cascades (near/far/extent/texel) at most every 2 s.
pub fn log149(f: &ShadowFrame, cfg: ShadowConfig, near: f32, far: f32, fwd: Vec3, light: Vec3) {
    static T: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    let Ok(mut t) = T.lock() else { return };
    if t.is_some_and(|t| t.elapsed().as_secs_f32() < 2.0) { return; }
    *t = Some(std::time::Instant::now());
    let c = &f.cascades;
    log::info!("shadow149 cascades: view near {:.2} far {:.0} max {:.0} map {} | c0 {:.1}-{:.1} ext {:.1} tex {:.3} | c1 {:.1}-{:.1} ext {:.1} tex {:.3} | c2 {:.1}-{:.1} ext {:.1} tex {:.3} | n {} soft {:.2}",
        near, far, cfg.max_distance, cfg.map_size, c[0].near, c[0].far, c[0].extent, c[0].texel_world, c[1].near, c[1].far, c[1].extent, c[1].texel_world,
        c[2].near, c[2].far, c[2].extent, c[2].texel_world, crate::gfx70::shadow_cascades(), crate::gfx70::shadow_soft());
    log::info!("shadow149 dirs: cam fwd ({:.2},{:.2},{:.2}) to-sun ({:.2},{:.2},{:.2})", fwd.x, fwd.y, fwd.z, light.x, light.y, light.z);
    log::info!("shadow149 casters: entities main {} shadow-only {} (SHADOW149 {})", crate::entity::ENT_MAIN149.load(std::sync::atomic::Ordering::Relaxed), crate::entity::SHONLY149.load(std::sync::atomic::Ordering::Relaxed), crate::entity::shadow149_on());
}

/// shadow149: STILWATER_SHADOW149_DBG=1 = lit pixels darkened per cascade (c0 0.55, c1 0.7, c2 0.85, none 1.0) to see the cascade bands (diag only).
pub fn shadow149_dbg() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_SHADOW149_DBG").as_deref() == Ok("1"))
}

/// look54: cascade split mix (log vs uniform). A/B knob STILWATER_SHADOW54_LAMBDA (default 0.72 = old).
pub fn shadow54_lambda() -> f32 {
    std::env::var("STILWATER_SHADOW54_LAMBDA").ok().and_then(|v| v.parse().ok()).unwrap_or(0.72)
}
