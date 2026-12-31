// SPDX-License-Identifier: Apache-2.0
// sr2look64: SR2 retail post entry points, appended to post53.wgsl (same bindings / PostU block).
// PostU meaning while the SR2 look is active (post64_sr2.rs Sr2Look64::uniform):
//  a: x exposure, y bloom add-back per level, z shoulder (0 = hard clip), w bright-pass threshold
//  b: x saturation, y contrast, z vignette, w bleach bypass
//  lift: rgb tint, w dither
//  gain: x brightness (additive), y bright-pass amp
//  e: x ssao, y ao view, z 1 = SR2 look active (post64_comp.wgsl branch)

// Retail reduce_texture_hdr bright pass: Y' = (Y - threshold) * amp, chroma kept (bloom = rgb + Y' - Y), 0 below.
fn sr2_bright(c_in: vec3<f32>) -> vec3<f32> {
    let c = min(max(c_in, vec3<f32>(0.0)), vec3<f32>(32.0));
    let y = dot(c, vec3<f32>(0.299, 0.587, 0.114));
    let yp = (y - u.a.w) * u.gain.y;
    if (yp <= 0.0) {
        return vec3<f32>(0.0);
    }
    return max(c + vec3<f32>(yp - y), vec3<f32>(0.0));
}

@fragment
fn fs_down_first_sr2(i: VO) -> @location(0) vec4<f32> {
    return vec4<f32>(sr2_bright(down13(i.uv) * u.a.x), 1.0);
}

// Retail tint_desat / hdr_tint_desat (gamma space, luma 0.3/0.59/0.11).
fn sr2_grade(c_in: vec3<f32>) -> vec3<f32> {
    let lw = vec3<f32>(0.3, 0.59, 0.11);
    var c = c_in;
    let bb = u.b.w;
    if (bb > 0.0) {
        let l = dot(c, lw);
        let mul2 = 2.0 * c * l;
        let scr = vec3<f32>(1.0) - 2.0 * (1.0 - l) * (vec3<f32>(1.0) - c);
        let w = clamp((l - 0.45) * 10.0, 0.0, 1.0);
        c = mix(c, mix(mul2, scr, w), bb);
    }
    let l2 = dot(c, lw);
    let s = u.b.x;
    let k = u.b.y;
    c = s * c + (1.0 - s) * l2;
    c = c * k + (1.0 - k) * 0.5;
    c = c + u.gain.x;
    return c * u.lift.rgb;
}

// Exposed scene colour (bloom already added) -> display-linear 0..1: optional soft shoulder (retail = hard
// clip), then the retail grade in gamma space + vignette. Used by fs_composite_sr2 (old chain) and by the
// fx64 composite (post64_comp.wgsl, u.e.z = 1 while the SR2 look is current).
fn sr2_tonegrade(c_in: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    var c = c_in;
    let sh = u.a.z;
    if (sh > 0.0) {
        let over = max(c - vec3<f32>(sh), vec3<f32>(0.0));
        c = min(c, vec3<f32>(sh)) + (1.0 - sh) * (vec3<f32>(1.0) - exp(-over / max(1.0 - sh, 1e-3)));
    }
    var p = pow(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
    p = clamp(sr2_grade(p), vec3<f32>(0.0), vec3<f32>(1.0));
    let d = (uv - vec2<f32>(0.5)) * vec2<f32>(1.0, 0.8);
    p = p * (1.0 - u.b.z * smoothstep(0.25, 0.75, length(d)));
    return pow(clamp(p, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2));
}

@fragment
fn fs_composite_sr2(i: VO) -> @location(0) vec4<f32> {
    var c = max(textureSampleLevel(src, samp, i.uv, 0.0).rgb, vec3<f32>(0.0));
    c = min(c, vec3<f32>(256.0));
    if (u.e.x > 0.5) {
        let ao = textureSampleLevel(ao_tex, samp, i.uv, 0.0).r;
        if (u.e.y > 0.5) {
            return vec4<f32>(vec3<f32>(ao), 1.0);
        }
        c *= ao;
    }
    c = c * u.a.x;
    if (u.a.y > 0.0) {
        c += textureSampleLevel(bloom, samp, i.uv, 0.0).rgb * u.a.y;
    }
    var p = pow(sr2_tonegrade(c, i.uv), vec3<f32>(1.0 / 2.2));
    if (u.lift.w > 0.5) {
        p = p + vec3<f32>((hash12(i.pos.xy) - 0.5) / 255.0);
    }
    return vec4<f32>(pow(clamp(p, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2)), 1.0);
}
