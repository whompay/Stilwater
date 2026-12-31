// SPDX-License-Identifier: Apache-2.0
//! combat: particle cards drawn inside the world pass (muzzle flashes,
//! bullet impacts, blood, tracers).
//!
//! The CPU side (spawning, motion, fading) lives in the caller; each frame it
//! hands the renderer a list of [`ParticleCard`]s with
//! [`crate::Renderer::set_particles`] (kept until replaced). Cards are drawn
//! after the transparent world draws and the entity glass, before the world's
//! additive `fx` draws: reverse-Z depth test against the scene, no depth
//! writes, alpha-blended cards first (back to front), then additive ones.
//!
//! A card is either a camera-facing billboard (`axis` = zero) or a beam from
//! `pos` to `pos + axis`, turned around its axis towards the camera
//! (tracers). Textures come from the renderer's texture cache by name
//! (upload them with `Renderer::upload_texture` and keep the `Arc`); a
//! missing or absent texture draws plain white, usually with `soft = true`
//! so the card becomes a round puff.

use crate::{DEPTH_FORMAT, GpuTexture};
use glam::Vec3;
use std::sync::Arc;

/// One particle card for this frame.
#[derive(Clone, Debug, PartialEq)]
pub struct ParticleCard {
    /// Billboard centre, or beam start.
    pub pos: Vec3,
    /// Beam vector (start -> end); `Vec3::ZERO` = billboard.
    pub axis: Vec3,
    /// Half size of a billboard, half width of a beam (metres).
    pub size: f32,
    /// Billboard rotation in the screen plane (radians).
    pub rotation: f32,
    /// Linear RGB multiplier and alpha.
    pub colour: [f32; 4],
    /// Texture in the renderer cache (`None` = white).
    pub texture: Option<String>,
    /// Texture sub-rectangle `[u0, v0, u1, v1]`.
    pub uv: [f32; 4],
    /// Additive (flashes, sparks, tracers) instead of alpha blending.
    pub additive: bool,
    /// Multiply by a soft round mask.
    pub soft: bool,
    /// Alpha cards only: lit by the scene's ambient/sun (dust, blood).
    pub lit: bool,
    /// Texture u runs along the beam instead of across it.
    pub swap_uv: bool,
    /// marker33: beams only: a fixed world "across" direction (x = cos, z = sin of this yaw)
    /// instead of turning towards the camera, so the card is a real world-space quad
    /// (cylinder walls, spinning flat meshes). `None` = camera-facing (old behaviour).
    pub world_yaw: Option<f32>,
}

impl Default for ParticleCard {
    fn default() -> Self {
        Self {
            pos: Vec3::ZERO,
            axis: Vec3::ZERO,
            size: 0.1,
            rotation: 0.0,
            colour: [1.0; 4],
            texture: None,
            uv: [0.0, 0.0, 1.0, 1.0],
            additive: false,
            soft: true,
            lit: false,
            swap_uv: false,
            world_yaw: None, // marker33
        }
    }
}

impl ParticleCard {
    /// look67: world-space triangle mode (retail effect meshes drawn as flat triangles, e.g. the SR2 icon_red
    /// kill arrow). `world_yaw` carries the sentinel TRI67, the third corner rides in `uv` (p2 - p0).
    pub const TRI67: f32 = 9999.0;
    pub fn tri67(p0: Vec3, p1: Vec3, p2: Vec3, colour: [f32; 4], additive: bool) -> Self {
        let e = p2 - p0;
        Self { pos: p0, axis: p1 - p0, size: 1.0, colour, texture: None, uv: [e.x, e.y, e.z, 0.0], additive, soft: false, lit: false, swap_uv: false, world_yaw: Some(Self::TRI67), rotation: 0.0 }
    }
    /// Every number is finite and the card has a size.
    pub fn is_valid(&self) -> bool {
        self.pos.is_finite()
            && self.axis.is_finite()
            && self.size.is_finite()
            && self.size > 0.0
            && self.size < 1.0e4
            && self.rotation.is_finite()
            && self.colour.iter().all(|c| c.is_finite())
            && self.uv.iter().all(|c| c.is_finite())
            && self.axis.length_squared() < 1.0e8
            && self.world_yaw.is_none_or(f32::is_finite) // marker33
    }

    pub(crate) fn instance(&self) -> ParticleInstance {
        let flag = |b: bool| if b { 1.0 } else { 0.0 };
        ParticleInstance {
            pos_size: [self.pos.x, self.pos.y, self.pos.z, self.size],
            axis_rot: [self.axis.x, self.axis.y, self.axis.z, self.world_yaw.unwrap_or(self.rotation)], // marker33
            colour: self.colour.map(|c| c.clamp(0.0, 64.0)),
            uv: self.uv,
            params: [
                flag(self.soft),
                flag(self.lit && !self.additive),
                flag(self.swap_uv),
                flag(self.world_yaw.is_some()), // marker33
            ],
        }
    }
}

/// Per-instance vertex data (`particles.wgsl` `PIn`), 80 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct ParticleInstance {
    pos_size: [f32; 4],
    axis_rot: [f32; 4],
    colour: [f32; 4],
    uv: [f32; 4],
    params: [f32; 4],
}

/// The particle shader source (common part + particle part).
pub(crate) fn particle_source() -> String {
    format!(
        "{}\n{}",
        include_str!("common.wgsl"),
        include_str!("particles.wgsl")
    )
}

/// A run of instances drawn with one pipeline and texture.
struct Batch {
    additive: bool,
    texture: Arc<GpuTexture>,
    first: u32,
    count: u32,
}

pub(crate) struct ParticleGpu {
    alpha: wgpu::RenderPipeline,
    additive: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
    capacity: usize,
    batches: Vec<Batch>,
    white: Arc<GpuTexture>,
}

/// Most cards drawn per frame (extra cards are dropped, nearest kept).
pub const MAX_PARTICLES: usize = 8192;

impl ParticleGpu {
    pub(crate) fn new(
        device: &wgpu::Device,
        globals_layout: &wgpu::BindGroupLayout,
        texture_layout: &wgpu::BindGroupLayout,
        color_format: wgpu::TextureFormat,
        samples: u32,
        white: Arc<GpuTexture>,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("particles"),
            source: wgpu::ShaderSource::Wgsl(crate::samp176::source(particle_source()).into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("particles"),
            bind_group_layouts: &[Some(globals_layout), Some(texture_layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4
        ];
        let buffers = [wgpu::VertexBufferLayout {
            array_stride: size_of::<ParticleInstance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &attributes,
        }];
        let make = |label: &str, fs: &str, blend: wgpu::BlendState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_particle"),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: samples,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let add = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let capacity = 256;
        Self {
            alpha: make(
                "particles alpha",
                "fs_particle_alpha",
                wgpu::BlendState::ALPHA_BLENDING,
            ),
            additive: make("particles additive", "fs_particle_add", add),
            buffer: make_buffer(device, capacity),
            capacity,
            batches: Vec::new(),
            white,
        }
    }

    /// Replace this frame's cards. `lookup` resolves texture names.
    pub(crate) fn set(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        eye: Vec3,
        cards: &[ParticleCard],
        lookup: impl Fn(&str) -> Option<Arc<GpuTexture>>,
    ) {
        self.batches.clear();
        let mut list: Vec<(&ParticleCard, f32)> = cards
            .iter()
            .filter(|c| c.is_valid())
            .map(|c| (c, (c.pos + c.axis * 0.5 - eye).length_squared()))
            .collect();
        if list.len() > MAX_PARTICLES {
            list.sort_by(|a, b| a.1.total_cmp(&b.1));
            list.truncate(MAX_PARTICLES);
        }
        // Alpha cards back to front, then additive ones (order-free), each
        // grouped by texture where that does not break the order.
        list.sort_by(|a, b| a.0.additive.cmp(&b.0.additive).then(b.1.total_cmp(&a.1)));
        let mut textures: Vec<(String, Arc<GpuTexture>)> = Vec::new();
        let mut instances = Vec::with_capacity(list.len());
        for (card, _) in &list {
            let tex = match card.texture.as_deref() {
                Some(name) => match textures.iter().find(|(n, _)| n == name) {
                    Some((_, t)) => t.clone(),
                    None => {
                        let t = lookup(name).unwrap_or_else(|| self.white.clone());
                        textures.push((name.to_owned(), t.clone()));
                        t
                    }
                },
                None => self.white.clone(),
            };
            let i = instances.len() as u32;
            match self.batches.last_mut() {
                Some(b) if b.additive == card.additive && Arc::ptr_eq(&b.texture, &tex) => {
                    b.count += 1
                }
                _ => self.batches.push(Batch {
                    additive: card.additive,
                    texture: tex,
                    first: i,
                    count: 1,
                }),
            }
            instances.push(card.instance());
        }
        if instances.is_empty() {
            return;
        }
        if instances.len() > self.capacity {
            self.capacity = instances.len().next_power_of_two();
            self.buffer = make_buffer(device, self.capacity);
        }
        queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&instances));
    }

    pub(crate) fn clear(&mut self) {
        self.batches.clear();
    }

    /// Draw into the open world pass (group 0 = globals must be bound).
    /// Returns the number of draw calls.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) -> usize {
        if self.batches.is_empty() {
            return 0;
        }
        pass.set_vertex_buffer(0, self.buffer.slice(..));
        let mut current = None;
        for b in &self.batches {
            if current != Some(b.additive) {
                pass.set_pipeline(if b.additive {
                    &self.additive
                } else {
                    &self.alpha
                });
                current = Some(b.additive);
            }
            pass.set_bind_group(1, &b.texture.bind_group, &[]);
            pass.draw(0..4, b.first..b.first + b.count);
        }
        self.batches.len()
    }
}

fn make_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("particles"),
        size: (capacity.max(1) * size_of::<ParticleInstance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn particle_shader_validates() {
        let src = particle_source();
        let module = match naga::front::wgsl::parse_str(&src) {
            Ok(m) => m,
            Err(e) => panic!("WGSL parse error:\n{}", e.emit_to_string(&src)),
        };
        let mut v = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        );
        if let Err(e) = v.validate(&module) {
            panic!("WGSL validation error:\n{}", e.emit_to_string(&src));
        }
        for ep in ["vs_particle", "fs_particle_alpha", "fs_particle_add"] {
            assert!(
                module.entry_points.iter().any(|e| e.name == ep),
                "missing entry point {ep}"
            );
        }
        // Five vec4 attributes in `ParticleGpu::new`.
        assert_eq!(size_of::<ParticleInstance>(), 80);
    }

    #[test]
    fn invalid_cards_are_rejected() {
        let ok = ParticleCard {
            pos: Vec3::ONE,
            size: 0.2,
            ..Default::default()
        };
        assert!(ok.is_valid());
        assert!(
            !ParticleCard {
                size: 0.0,
                ..ok.clone()
            }
            .is_valid()
        );
        assert!(
            !ParticleCard {
                pos: Vec3::NAN,
                ..ok.clone()
            }
            .is_valid()
        );
        assert!(
            !ParticleCard {
                colour: [f32::INFINITY, 0.0, 0.0, 1.0],
                ..ok.clone()
            }
            .is_valid()
        );
        let i = ParticleCard {
            additive: true,
            lit: true,
            ..ok
        }
        .instance();
        assert_eq!(i.params[1], 0.0, "additive cards are never lit");
    }
}
