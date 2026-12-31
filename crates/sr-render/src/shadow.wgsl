// SPDX-License-Identifier: Apache-2.0
// Sun/moon shadow lookup (included after common.wgsl by the world and entity
// shaders). Group 3 is owned by shadow.rs: the colour pipelines bind the depth
// array (0, 1, 2); the depth pipelines bind only the cascade matrix (3).
@group(3) @binding(0) var shadow_depth: texture_depth_2d_array;
@group(3) @binding(1) var shadow_cmp: sampler_comparison;

struct ShadowData {
    matrices: array<mat4x4<f32>, 3>,
    splits: vec4<f32>,
    params: vec4<f32>,
    texel: vec4<f32>,
    depth_range: vec4<f32>,
};
@group(3) @binding(2) var<uniform> shadow: ShadowData;
@group(3) @binding(3) var<uniform> shadow_cascade: mat4x4<f32>;

fn shadow_pcf(world: vec3<f32>, c: u32, normal: vec3<f32>, ndotl: f32) -> f32 {
    // Normal offset in cascade texels (more at grazing light), then a
    // constant bias in metres converted to the cascade's depth units.
    let p = world + normal * (shadow.texel[c] * shadow.params.y * (1.0 - ndotl) + shadow.texel[c] * 0.5);
    let clip = shadow.matrices[c] * vec4<f32>(p, 1.0);
    let uvz = clip.xyz / max(clip.w, 1e-6);
    if (abs(uvz.x) > 0.995 || abs(uvz.y) > 0.995 || uvz.z > 1.0) { return -1.0; }
    let uv = uvz.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
    let z = uvz.z - shadow.params.x / max(shadow.depth_range[c], 1.0);
    let texel = shadow.texel.w / shadow.params.z; // look54: tap spacing (0.5 SHADOW54, 1.0 old)
    var lit = 0.0;
    for (var y: i32 = -1; y <= 1; y++) {
        for (var x: i32 = -1; x <= 1; x++) {
            lit += textureSampleCompareLevel(shadow_depth, shadow_cmp, uv + vec2<f32>(f32(x), f32(y)) * texel, c, z);
        }
    }
    return lit / 9.0;
}

// 1 = fully lit by the sun/moon, 0 = in shadow.
fn shadow_factor(world: vec3<f32>, normal: vec3<f32>) -> f32 {
    if (shadow.params.w < 0.5) { return 1.0; }
    let d = length(g.cam.xyz - world);
    let end = shadow.splits.w;
    if (d >= end) { return 1.0; }
    let n = normalize(normal);
    let ndotl = dot(n, normalize(g.light_dir.xyz));
    // Faces turned away from the light are already unlit by N.L.
    if (ndotl <= 0.0) { return 1.0; }
    var c = 2u;
    if (d <= shadow.splits.x) { c = 0u; } else if (d <= shadow.splits.y) { c = 1u; }
    var s = shadow_pcf(world, c, n, ndotl);
    // Outside the chosen cascade's box (frustum corners): try the next one.
    let nc70 = select(3u, u32(shadow.depth_range.w + 0.5), shadow.depth_range.w > 0.5); // perfgpu70: cascades drawn
    if (s < 0.0 && c + 1u < nc70) { s = shadow_pcf(world, c + 1u, n, ndotl); c = c + 1u; } // shadow149: c = cascade used
    if (s < 0.0) { return 1.0; }
    let mode149 = u32(shadow.params.w + 0.5); // shadow149: 1 old, 2 old+dbg, 3 blend, 4 blend+dbg
    if (mode149 >= 3u && c + 1u < nc70) {
        // shadow149 SHADOW149: blend into the next cascade over the last 25 % of this one (no hard band at the split). GUESSED width.
        var lo = 0.0;
        if (c == 1u) { lo = shadow.splits.x; }
        let hi = shadow.splits[c];
        let w = max((hi - lo) * 0.25, 1.0);
        let t = clamp((d - (hi - w)) / w, 0.0, 1.0);
        if (t > 0.0) {
            let s2 = shadow_pcf(world, c + 1u, n, ndotl);
            if (s2 >= 0.0) { s = mix(s, s2, t); }
        }
    }
    if (mode149 == 2u || mode149 == 4u) { return s * (0.55 + 0.15 * f32(c)); } // shadow149 DBG: cascade bands
    // Fade out over the last 15 % of the shadow distance. GUESSED.
    let fade = clamp((end - d) / (end * 0.15), 0.0, 1.0);
    return mix(1.0, s, fade);
}

// `shade` with the direct sun/moon term shadowed.
fn shade_shadow(albedo: vec3<f32>, n: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    return shade_sun(albedo, n, world, shadow_factor(world, n));
}
