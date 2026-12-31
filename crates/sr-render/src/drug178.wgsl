// SPDX-License-Identifier: Apache-2.0
// drug178 (SR1_ISSUES #44): drunk / high screen effect, see drug178.rs for what is retail and what is GUESSED.
struct U {
    slide: vec2<f32>,
    dist: vec2<f32>,
    blur: vec2<f32>,
    haze: f32,
    feedback: f32,
    glow: vec2<f32>,
    pad: vec2<f32>,
};
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var a: texture_2d<f32>;
@group(0) @binding(2) var b: texture_2d<f32>;
@group(0) @binding(3) var map: texture_2d<f32>;
@group(0) @binding(4) var s_clamp: sampler;
@group(0) @binding(5) var s_rep: sampler;

struct V { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };

@vertex
fn vs_full(@builtin(vertex_index) i: u32) -> V {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    var o: V;
    o.pos = vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2<f32>(p.x, 1.0 - p.y);
    return o;
}

// 12 taps on a spiral + the centre
fn disc(uv: vec2<f32>, r: vec2<f32>) -> vec3<f32> {
    var c = textureSampleLevel(a, s_clamp, uv, 0.0).rgb;
    for (var i = 1; i <= 12; i++) {
        let t = f32(i);
        let d = sqrt(t / 12.0);
        let w = t * 2.39996;
        c += textureSampleLevel(a, s_clamp, uv + vec2<f32>(cos(w), sin(w)) * d * r, 0.0).rgb;
    }
    return c / 13.0;
}

@fragment
fn fs_fx(v: V) -> @location(0) vec4<f32> {
    var uv = v.uv;
    if (u.dist.x > 0.0) {
        let m = textureSampleLevel(map, s_rep, v.uv + u.slide, 0.0).rg * 2.0 - 1.0;
        uv += m * u.dist;
    }
    var c = textureSampleLevel(a, s_clamp, uv, 0.0).rgb;
    if (u.blur.x > 0.0) { c = disc(uv, u.blur); }
    if (u.haze > 0.0) {
        let g = disc(uv, u.glow);
        c = mix(c, 1.0 - (1.0 - clamp(c, vec3<f32>(0.0), vec3<f32>(1.0))) * (1.0 - clamp(g, vec3<f32>(0.0), vec3<f32>(1.0)) * 0.6), u.haze);
    }
    let h = textureSampleLevel(b, s_clamp, v.uv, 0.0).rgb;
    return vec4<f32>(mix(c, h, u.feedback), 1.0);
}

@fragment
fn fs_copy(v: V) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSampleLevel(a, s_clamp, v.uv, 0.0).rgb, 1.0);
}
