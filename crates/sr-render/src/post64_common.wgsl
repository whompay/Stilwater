// SPDX-License-Identifier: Apache-2.0
// fx64: shared uniform of the s64 shader pack (post64.rs `U64`, 30 x vec4). Prepended to
// post64.wgsl and to post53.wgsl + post64_comp.wgsl. Only x_* names here (no clashes).

struct U64 {
    vp: mat4x4<f32>,
    ivp: mat4x4<f32>,
    pvp: mat4x4<f32>,     // previous frame view-projection (motion blur)
    eye: vec4<f32>,       // xyz camera, w time (s)
    sun: vec4<f32>,       // xyz direction to the sun, w visibility (above horizon, in front)
    sun_col: vec4<f32>,   // rgb linear sun colour, w god-ray strength
    fog_col: vec4<f32>,   // rgb linear haze colour, w distance fog amount
    sun_uv: vec4<f32>,    // xy sun screen uv, z height fog amount, w frame index
    px: vec4<f32>,        // xy 1/full size, z aspect (w/h), w cinematic fade 0..1
    dof: vec4<f32>,       // x focus (m) or blur start, y max radius (half-res px), z mode (0 off, 1 cinematic near+far, 2 distance), w auto focus
    mb: vec4<f32>,        // x motion blur, y ssr, z auto exposure on, w ae strength
    ae: vec4<f32>,        // x adapt blend (1 = snap), y key, z min ev, w max ev
    grade: vec4<f32>,     // x saturation, y contrast, z vibrance, w film look strength
    wb: vec4<f32>,        // rgb white balance gain, w film look index
    lift: vec4<f32>,      // rgb lift
    gamma: vec4<f32>,     // rgb gamma
    gain: vec4<f32>,      // rgb gain
    fx1: vec4<f32>,       // x vignette, y grain, z chromatic aberration, w lens dirt
    fx2: vec4<f32>,       // x lens flare, y sharpen, z aa (1 fxaa, 2 high), w letterbox bar (share of height)
    retro: vec4<f32>,     // x mode (1 CRT 2 PS2 3 360 4 VHS), y strength, zw target size px
    dbg: vec4<f32>,       // x debug view (1 coc, 2 godrays, 3 ae)
};

fn x_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn x_hash(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn x_scurve(p: vec3<f32>, k: f32) -> vec3<f32> {
    let q = clamp(p, vec3<f32>(0.0), vec3<f32>(1.0));
    return mix(p, q * q * (3.0 - 2.0 * q), k);
}
