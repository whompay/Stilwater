// SPDX-License-Identifier: Apache-2.0
//! world176 SAMP176 (#314, USER: the game stutters while the city streams in). STILWATER_SAMP176: see `on()`.
//!
//! ROOT CAUSE, MEASURED (scene12 18450) + read in wgpu-hal 29 dx12/device.rs create_bind_group: every bind group with a SAMPLER in it owns a
//! small 'sampler index' buffer in the upload heap, and a placed DX12 buffer takes 64 KB. We made one bind group with the same one sampler
//! per texture, per diffuse + normal pair and per model material: ~13000 of them in a loaded street = 830 MB of system memory, and every
//! ~2000 new textures the allocator had to make another 128 MB heap on the main thread (17-363 ms).
//! All of them use the one 'repeat' sampler, so it now sits in group 0 (globals) once and those groups hold textures only.
use wgpu::{BindGroupEntry, BindGroupLayoutEntry};

pub(crate) fn on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_SAMP176").map_or(true, |v| v.trim() != "0")) // DEFAULT ON, =0 = old: pictures identical day / night / sea (18452 k_samp176.jpg)
}
/// Binding of the shared sampler in group 0.
pub(crate) const BINDING: u32 = 1;

pub(crate) fn layout_entry(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None }
}
/// The per-texture sampler: None when the shared one is used.
pub(crate) fn own(s: &wgpu::Sampler) -> Option<&wgpu::Sampler> {
    (!on()).then_some(s)
}
/// Layout entries of a texture group without the bindings in `samplers` (old: unchanged).
pub(crate) fn layout(entries: &[BindGroupLayoutEntry]) -> Vec<BindGroupLayoutEntry> {
    entries.iter().filter(|e| !on() || !matches!(e.ty, wgpu::BindingType::Sampler(_))).cloned().collect()
}
pub(crate) fn group<'a>(entries: &[BindGroupEntry<'a>]) -> Vec<BindGroupEntry<'a>> {
    entries.iter().filter(|e| !on() || !matches!(e.resource, wgpu::BindingResource::Sampler(_))).cloned().collect()
}
/// Shader text with the texture samplers read from group 0.
pub(crate) fn source(s: String) -> String {
    if on() { patch(s) } else { s }
}
fn patch(mut s: String) -> String {
    for n in ["samp", "esamp", "psamp"] {
        s = s.replace(&format!("@group(1) @binding(1) var {n}: sampler;"), &format!("@group(0) @binding({BINDING}) var {n}: sampler;"));
    }
    // the normal map sampler is the same one: a second variable on the same binding is not allowed, so the name goes
    if s.contains("var nsamp: sampler;") {
        for d in ["@group(2) @binding(1) var nsamp: sampler;", "@group(1) @binding(3) var nsamp: sampler;"] { s = s.replace(d, ""); }
        s = s.replace("nsamp", "samp");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Every shader that is patched stays valid and has no texture-group sampler left.
    #[test]
    fn samp176_shaders_valid() {
        let v = [
            ("world", crate::water118::patch_source(crate::world_source() + &crate::world145::world_extra(), 4)),
            ("pair", crate::world_pair_source().expect("pair")),
            ("entity", crate::entity::entity_source()),
            ("particles", crate::particles::particle_source()),
        ];
        for (n, src) in v {
            let p = patch(src);
            assert!(p.contains("@group(0) @binding(1) var "), "{n}: shared sampler missing");
            assert!(!p.contains("nsamp"), "{n}");
            for l in p.lines().filter(|l| l.contains(": sampler;") && !l.trim_start().starts_with("//")) {
                assert!(l.contains("@group(0)") || l.contains("wsamp") || l.contains("w173_samp"), "{n}: {l}");
            }
            let m = naga::front::wgsl::parse_str(&p).unwrap_or_else(|e| panic!("{n}: {}", e.emit_to_string(&p)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all()).validate(&m).unwrap_or_else(|e| panic!("{n}: {e:?}"));
        }
    }
}
