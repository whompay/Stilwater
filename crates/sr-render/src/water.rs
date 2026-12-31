// SPDX-License-Identifier: Apache-2.0
//! Retail water material (`bb-water1` shader, hash 0xF49170DF).
//!
//! The chunk material records carry the shader constants as
//! (`volition_crc(name)`, register, vec4) entries; the names below were
//! matched against the parameter names in `bb-water1_s.fxo_xbox2`:
//! `Normal_Map_A..D` (+ `_Amount`), `Reflection_Map`, `TilingU/V`,
//! `Big_Wave_Speed`, `Small_Ripples_Speed`, `Volume_Fog_Color_Day/Night`,
//! `Specular_Color/Power/Alpha`, `Opacity`. How the retail pixel shader
//! combines them is not decoded: `fs_water_mat` in `shader.wgsl` is a
//! GUESSED reconstruction driven by these values.

use crate::GpuTexture;
use std::sync::Arc;

/// Water constants from one chunk material.
#[derive(Clone, Debug, PartialEq)]
pub struct WaterMaterial {
    /// `Normal_Map_A..D` (A/B = ds_water_n_01/02, C/D = cloud_n01/02 in the city).
    pub normal_maps: [Option<String>; 4],
    /// `Reflection_Map` (refGenericInside.tga in the city).
    pub reflection: Option<String>,
    /// `Normal_Map_A..D_Amount`.
    pub amounts: [f32; 4],
    /// `TilingU`, `TilingV` (scale the mesh UVs).
    pub tiling: [f32; 2],
    pub big_wave_speed: f32,
    pub small_ripples_speed: f32,
    /// `Volume_Fog_Color_Day` / `_Night` (linear RGBA).
    pub fog_day: [f32; 4],
    pub fog_night: [f32; 4],
    pub specular_color: [f32; 4],
    pub specular_power: f32,
    pub specular_alpha: f32,
    pub opacity: f32,
    /// fx32: retail `Tint` (white when the material has none).
    pub tint: [f32; 4],
}

impl Default for WaterMaterial {
    /// The city river/lake material (sr_chunk01/17 `3D11E3C7`).
    fn default() -> Self {
        Self {
            normal_maps: [
                Some("ds_water_n_01.tgn".into()),
                Some("ds_water_n_02.tgn".into()),
                Some("cloud_n01.tgn".into()),
                Some("cloud_n02.tgn".into()),
            ],
            reflection: Some("refGenericInside.tga".into()),
            amounts: [1.0; 4],
            tiling: [100.0, 100.0],
            big_wave_speed: 5.0,
            small_ripples_speed: 20.0,
            fog_day: [0.2784, 0.2902, 0.2, 1.0],
            fog_night: [0.1373, 0.1451, 0.098, 1.0],
            specular_color: [1.0; 4],
            specular_power: 100.0,
            specular_alpha: 0.15,
            opacity: 1.0,
            tint: [1.0; 4], // fx32
        }
    }
}

impl WaterMaterial {
    /// Texture names this material samples.
    pub fn textures(&self) -> impl Iterator<Item = &String> {
        self.normal_maps.iter().chain(std::iter::once(&self.reflection)).flatten()
    }
}

/// GPU layout of `WaterMat` in `shader.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct WaterUniform {
    amounts: [f32; 4],
    /// x, y = tiling; z = big wave speed; w = small ripple speed.
    tiling_speed: [f32; 4],
    fog_day: [f32; 4],
    fog_night: [f32; 4],
    /// rgb = specular colour, w = specular power.
    specular: [f32; 4],
    /// x = specular alpha, y = opacity.
    params: [f32; 4],
}

/// A water draw's bind group (group 2 of the water pipeline) and the
/// textures it keeps alive.
pub(crate) struct WaterGpu {
    pub group: wgpu::BindGroup,
    _textures: Vec<Arc<GpuTexture>>,
    _uniform: wgpu::Buffer,
}

const FIRST_BINDING: u32 = 2; // 0/1 are the world shader's normal map

pub(crate) fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let tex = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let b = FIRST_BINDING;
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("water material"),
        entries: &[
            tex(b),
            tex(b + 1),
            tex(b + 2),
            tex(b + 3),
            tex(b + 4),
            wgpu::BindGroupLayoutEntry {
                binding: b + 5,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: b + 6,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(size_of::<WaterUniform>() as u64),
                },
                count: None,
            },
        ],
    })
}

/// `textures` = the 4 normal maps then the reflection map, each already
/// resolved (missing ones replaced by the caller's fallback).
pub(crate) fn create(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    m: &WaterMaterial,
    textures: [Arc<GpuTexture>; 5],
) -> WaterGpu {
    use wgpu::util::DeviceExt;
    let u = WaterUniform {
        amounts: m.amounts,
        tiling_speed: [m.tiling[0], m.tiling[1], m.big_wave_speed, m.small_ripples_speed],
        fog_day: m.fog_day,
        fog_night: m.fog_night,
        specular: [m.specular_color[0], m.specular_color[1], m.specular_color[2], m.specular_power],
        params: [m.specular_alpha, m.opacity, water_debug32(), if crate::water32_on() { 1.0 } else { 0.0 }], // hud32: z = STILWATER_WATER_DEBUG32
    };
    let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("water material"),
        contents: bytemuck::bytes_of(&u),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    let b = FIRST_BINDING;
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("water material"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: b, resource: wgpu::BindingResource::TextureView(&textures[0].view) },
            wgpu::BindGroupEntry { binding: b + 1, resource: wgpu::BindingResource::TextureView(&textures[1].view) },
            wgpu::BindGroupEntry { binding: b + 2, resource: wgpu::BindingResource::TextureView(&textures[2].view) },
            wgpu::BindGroupEntry { binding: b + 3, resource: wgpu::BindingResource::TextureView(&textures[3].view) },
            wgpu::BindGroupEntry { binding: b + 4, resource: wgpu::BindingResource::TextureView(&textures[4].view) },
            wgpu::BindGroupEntry { binding: b + 5, resource: wgpu::BindingResource::Sampler(sampler) },
            wgpu::BindGroupEntry { binding: b + 6, resource: uniform.as_entire_binding() },
        ],
    });
    WaterGpu { group, _textures: textures.into(), _uniform: uniform }
}

/// hud32: STILWATER_WATER_DEBUG32=1 paints water by material (red = opacity < 0.35 (sea),
/// green = opacity >= 0.95, blue = in between), opaque.
fn water_debug32() -> f32 {
    std::env::var("STILWATER_WATER_DEBUG32").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0)
}
