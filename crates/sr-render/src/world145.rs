// SPDX-License-Identifier: Apache-2.0
//! world145 (SR1_ISSUES #249 shore waves, #250 see-through shadows).
//!
//! SHORE145 (#249): retail `bb-shorewaves1/2/3_s` (shaders.vpp_xbox2, microcode read s145, VERIFIED): the foam strips scroll
//! their V with time and fade by UV set 1 .y (0 at every edge, 1 in the middle). They were drawn as static lit quads with no
//! fade = hard-edged rectangles. STILWATER_SHORE145=0 = old.
//! FENCESH145 (#250): see-through props (chain-link, barb wire) are entities; the entity sun-shadow pass had no texture = solid
//! shadow. Now alpha-tested; where the pattern is finer than a shadow texel the threshold is a per-texel dither, so the shadow
//! keeps the texture's average coverage (GUESSED design). STILWATER_FENCESH145=0 = old.

use std::sync::OnceLock;

pub fn shore_on() -> bool {
    static V: OnceLock<bool> = OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_SHORE145").as_deref() != Ok("0"))
}
pub fn fencesh_on() -> bool {
    static V: OnceLock<bool> = OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_FENCESH145").as_deref() != Ok("0"))
}

/// Keep / discard rule of the cut-out shadow passes (dither on the texture's own mip texel grid, so it never crawls).
const COV145: &str = r#"
fn cov145_cut(a: f32, uv: vec2<f32>, dims: vec2<f32>, cut: f32, frag: vec2<f32>) -> bool {
    let px = uv * dims;
    let dx = dpdx(px);
    let dy = dpdy(px);
    let lod = max(0.5 * log2(max(max(dot(dx, dx), dot(dy, dy)), 1e-8)), 0.0);
    let cell = floor(px / exp2(floor(lod)));
    var ign = fract(52.9829189 * fract(dot(cell, vec2<f32>(0.06711056, 0.00583715))));
    if (EVEN176) {
        // fix176 FENCESH176 (#250 'fence shadow blotchy'): ordered 4 x 4 pattern on the shadow map's own texels = the shadow filter turns
        // the mesh into one even light shadow instead of random blotches
        let q = vec2<u32>(frag) & vec2<u32>(3u, 3u);
        let x = q.x ^ q.y;
        let b = ((x & 1u) << 3u) | ((q.y & 1u) << 2u) | ((x & 2u) >> 0u) | ((q.y & 2u) >> 1u);
        ign = (f32(b) + 0.5) / 16.0;
    }
    return a < mix(cut, clamp(ign, 0.03, 0.97), smoothstep(1.0, 2.5, lod));
}
"#;

/// STILWATER_FENCESH176=0 = the old random dither.
fn cov() -> String {
    let even = std::env::var("STILWATER_FENCESH176").map_or(true, |v| v.trim() != "0");
    COV145.replace("EVEN176", if even { "true" } else { "false" })
}

/// Appended to the main world shader module only (the bindless / pair variants rewrite the texture bindings by text).
pub(crate) fn world_extra() -> String {
    format!("\n{}\n{}", cov(), r#"
@fragment
fn fs_shadow_cov145(i: ShadowOut) {
    let a = textureSample(tex, samp, i.uv).a;
    if (cov145_cut(a, i.uv, vec2<f32>(textureDimensions(tex)), g.fill_dir.w, i.pos.xy)) { discard; }
}

// SHORE145: uv2 = (V scroll rate per second, Wave_Time_Offset); rate < 0 = bb-shorewaves1 (the wave runs up and back).
@vertex
fn vs_shore145(v: VIn) -> VOut {
    let t = g.cam.w + v.uv2.y;
    var uv = v.uv;
    if (v.uv2.x >= 0.0) {
        uv.y += fract(t * v.uv2.x);
    } else {
        uv.y += 0.5 * (1.0 + sin(6.28318531 * fract(t * 0.14717 + 0.5) - 3.14159265));
    }
    return vout(v, uv, v.uv1);
}

@fragment
fn fs_shore145(i: VOut) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv);
    let rgb = shade_shadow(c.rgb, vec3<f32>(0.0, 1.0, 0.0), i.world);
    return vec4<f32>(rgb, c.a * clamp(i.uv_b.y, 0.0, 1.0));
}
"#)
}

/// Appended to the instanced entity shader (perf47): rigid props with an alpha-tested diffuse map.
pub(crate) fn entity_inst_extra() -> String {
    format!("\n{}\n{}", cov(), r#"
struct SCut145 {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};
@vertex
fn vs_shadow_cut145(@builtin(instance_index) ii_: u32, @location(0) p: vec3<f32>, @location(2) uv: vec2<f32>) -> SCut145 {
    var o: SCut145;
    o.pos = shadow_cascade * objs[ii_].model * vec4<f32>(p, 1.0);
    o.uv = uv;
    return o;
}
@fragment
fn fs_shadow_cut145(i: SCut145) {
    let a = textureSample(etex, esamp, i.uv).a;
    if (cov145_cut(a, i.uv, vec2<f32>(textureDimensions(etex)), mat.params.z, i.pos.xy)) { discard; }
}
"#)
}
