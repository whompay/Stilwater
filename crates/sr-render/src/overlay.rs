// SPDX-License-Identifier: Apache-2.0
//! 2D overlay (HUD): screen-space quads drawn after the 3D pass.
//!
//! - Textures: [`Renderer::upload_overlay_texture`] keeps its own name ->
//!   texture table (strong references, so HUD atlases stay resident) with a
//!   clamp-to-edge sampler (atlases must not wrap).
//! - Per frame: [`Renderer::set_overlay`] takes `sr_ui::UiQuad`s (pixels,
//!   top-left origin), expands them to vertices on the CPU (rotation
//!   included), and batches consecutive quads with the same texture. The
//!   quads stay until the next `set_overlay` / [`Renderer::clear_overlay`].
//! - Drawing: one extra render pass on the resolved colour target
//!   (`LoadOp::Load`, no depth, one sample), straight-alpha blending, in
//!   both `render*` (window) and `render_to_image*` (screenshots).
//! - Shader (`overlay.wgsl`): vertex colours are sRGB and converted to
//!   linear (the targets are sRGB formats); mask modes: circle (minimap)
//!   and pie slice (health arc). Quads without a texture sample a white texel.

use crate::{GpuTexture, Renderer, TextureData};
use sr_ui::UiQuad;
use std::collections::HashMap;
use std::sync::Arc;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct OverlayVertex {
    pos: [f32; 2],
    uv: [f32; 2],
    colour: [f32; 4],
    local: [f32; 2],
    mask: [f32; 4],
}

struct Batch {
    first: u32,
    count: u32,
    texture: Arc<GpuTexture>,
}

pub(crate) struct OverlayGpu {
    pipeline: wgpu::RenderPipeline,
    /// sr2pcrui60: gamma-space blending pipeline (non-sRGB view of the sRGB target), used for a
    /// frame after `Renderer::set_overlay_gamma(true)`. None when the target is not sRGB.
    pipeline_gamma: Option<(wgpu::RenderPipeline, wgpu::TextureFormat)>,
    pub(crate) gamma: std::sync::atomic::AtomicBool,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    vertex: wgpu::Buffer,
    vertex_cap: usize,
    batches: Vec<Batch>,
    textures: HashMap<String, Arc<GpuTexture>>,
    white: Arc<GpuTexture>,
    viewport: [f32; 2],
}

pub(crate) fn overlay_source() -> &'static str {
    include_str!("overlay.wgsl")
}

fn make_vertex_buffer(device: &wgpu::Device, vertices: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("overlay vertices"),
        size: (vertices * size_of::<OverlayVertex>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl OverlayGpu {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, color_format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("overlay"),
            source: wgpu::ShaderSource::Wgsl(overlay_source().into()),
        });
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("overlay globals"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("overlay texture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("overlay clamp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("overlay"),
            bind_group_layouts: &[Some(&globals_layout), Some(&layout)],
            immediate_size: 0,
        });
        let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x2, 4 => Float32x4];
        let make = |vs: &str, fs: &str, format: wgpu::TextureFormat| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("overlay"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some(vs),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: size_of::<OverlayVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attrs,
                }],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(fs),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING /* theme189: the shader multiplies, so additive quads share the pipeline */),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let pipeline = make("vs_overlay", "fs_overlay", color_format);
        // sr2pcrui60: retail-style gamma-space blending on the non-sRGB view of the target
        let gfmt = color_format.remove_srgb_suffix();
        let pipeline_gamma = (gfmt != color_format && crate::overlay_gamma_on()).then(|| (make("vs_overlay_g", "fs_overlay_g", gfmt), gfmt));
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("overlay globals"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("overlay globals"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: globals.as_entire_binding() }],
        });
        let white = crate::create_texture(
            device,
            queue,
            &layout,
            Some(&sampler),
            false,
            &TextureData::from_rgba("<overlay white>", 4, 4, vec![255; 64]),
        );
        let vertex_cap = 6 * 256;
        Self {
            pipeline,
            pipeline_gamma,
            gamma: std::sync::atomic::AtomicBool::new(false),
            vertex: make_vertex_buffer(device, vertex_cap),
            layout,
            sampler,
            globals,
            globals_group,
            vertex_cap,
            batches: Vec::new(),
            textures: HashMap::new(),
            white,
            viewport: [1.0, 1.0],
        }
    }

    /// Record the overlay pass onto `target` (the resolved colour view).
    /// sr2pcrui60: `texture` = the target texture (for the gamma-space non-sRGB view).
    pub(crate) fn encode(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, texture: Option<&wgpu::Texture>) {
        let gamma = self.gamma.swap(false, std::sync::atomic::Ordering::Relaxed);
        if self.batches.is_empty() {
            return;
        }
        let gview = match (&self.pipeline_gamma, texture) {
            (Some((_, f)), Some(t)) if gamma => Some(t.create_view(&wgpu::TextureViewDescriptor { format: Some(*f), ..Default::default() })),
            _ => None,
        };
        let target = gview.as_ref().unwrap_or(target);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("overlay"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        match (&gview, &self.pipeline_gamma) {
            (Some(_), Some((p, _))) => pass.set_pipeline(p),
            _ => pass.set_pipeline(&self.pipeline),
        }
        pass.set_bind_group(0, &self.globals_group, &[]);
        pass.set_vertex_buffer(0, self.vertex.slice(..));
        for b in &self.batches {
            pass.set_bind_group(1, &b.texture.bind_group, &[]);
            pass.draw(b.first..b.first + b.count, 0..1);
        }
    }
}

/// Expand quads into triangle-list vertices; consecutive quads with the same
/// texture share a batch. Invalid quads (NaN, negative size) are skipped.
fn build_vertices(
    quads: &[UiQuad],
    mut texture_of: impl FnMut(&UiQuad) -> Arc<GpuTexture>,
) -> (Vec<OverlayVertex>, Vec<Batch>) {
    let mut vertices = Vec::with_capacity(quads.len() * 6);
    let mut batches: Vec<Batch> = Vec::new();
    for q in quads {
        if !q.is_valid() || q.colour[3] <= 0.0 {
            continue;
        }
        let tex = texture_of(q);
        let v = q.vertices().map(|v| OverlayVertex { pos: v.pos, uv: v.uv, colour: v.colour, local: v.local, mask: v.mask });
        let first = vertices.len() as u32;
        vertices.extend_from_slice(&[v[0], v[1], v[2], v[0], v[2], v[3]]);
        match batches.last_mut() {
            Some(last) if Arc::ptr_eq(&last.texture, &tex) => last.count += 6,
            _ => batches.push(Batch { first, count: 6, texture: tex }),
        }
    }
    (vertices, batches)
}

impl Renderer {
    /// Upload (or replace) an overlay texture under `data.name`
    /// (case-insensitive). Overlay textures are separate from the world
    /// texture cache and stay resident until [`Renderer::remove_overlay_texture`].
    pub fn upload_overlay_texture(&mut self, data: &TextureData) {
        let o = &self.overlay;
        let t = crate::create_texture(&self.device, &self.queue, &o.layout, Some(&o.sampler), self.bc_supported, data);
        self.overlay.textures.insert(data.name.to_ascii_lowercase(), t);
    }

    /// world176 #314: put a texture written piece by piece into the overlay (staged.rs step_overlay_upload176).
    pub(crate) fn finish_overlay176(&mut self, texture: wgpu::Texture, data: &TextureData) {
        let t = crate::finish_texture(&self.device, &self.overlay.layout, Some(&self.overlay.sampler), texture, data);
        self.overlay.textures.insert(data.name.to_ascii_lowercase(), t);
    }

    /// sr2pcrui60: blend the NEXT frame's overlay in gamma space (retail D3D9 UI look) instead of
    /// linear space. One-shot: call it every frame the retail SR2 UI is on screen.
    pub fn set_overlay_gamma(&self, on: bool) {
        self.overlay.gamma.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn has_overlay_texture(&self, name: &str) -> bool {
        self.overlay.textures.contains_key(&name.to_ascii_lowercase())
    }

    pub fn remove_overlay_texture(&mut self, name: &str) {
        self.overlay.textures.remove(&name.to_ascii_lowercase());
    }

    /// Replace the overlay drawn on top of every following frame. Quads are
    /// in output pixels; unknown texture names draw as plain colour.
    pub fn set_overlay(&mut self, quads: &[UiQuad]) {
        let o = &self.overlay;
        let (vertices, batches) = build_vertices(quads, |q| {
            q.texture
                .as_deref()
                .and_then(|n| o.textures.get(&n.to_ascii_lowercase()))
                .unwrap_or(&o.white)
                .clone()
        });
        if vertices.len() > self.overlay.vertex_cap {
            self.overlay.vertex_cap = vertices.len().next_power_of_two();
            self.overlay.vertex = make_vertex_buffer(&self.device, self.overlay.vertex_cap);
        }
        if !vertices.is_empty() {
            self.queue.write_buffer(&self.overlay.vertex, 0, bytemuck::cast_slice(&vertices));
        }
        self.overlay.batches = batches;
        self.write_overlay_viewport();
    }

    /// Draw no overlay.
    pub fn clear_overlay(&mut self) {
        self.overlay.batches.clear();
    }

    /// Keep the shader's viewport in step with the target size.
    pub(crate) fn write_overlay_viewport(&mut self) {
        let vp = [self.width as f32, self.height as f32];
        if vp != self.overlay.viewport {
            self.overlay.viewport = vp;
            self.queue.write_buffer(&self.overlay.globals, 0, bytemuck::cast_slice(&[vp[0], vp[1], 0.0, 0.0]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_shader_validates() {
        let src = overlay_source();
        let module = match naga::front::wgsl::parse_str(src) {
            Ok(m) => m,
            Err(e) => panic!("WGSL parse error:\n{}", e.emit_to_string(src)),
        };
        let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty());
        if let Err(e) = v.validate(&module) {
            panic!("WGSL validation error:\n{}", e.emit_to_string(src));
        }
        for ep in ["vs_overlay", "fs_overlay"] {
            assert!(module.entry_points.iter().any(|e| e.name == ep), "missing entry point {ep}");
        }
        // The vertex layout in `OverlayGpu::new` (2+2+4+2+4 floats).
        assert_eq!(size_of::<OverlayVertex>(), 56);
    }
}
