// SPDX-License-Identifier: Apache-2.0
// look53: post-process for the HDR scene target (STILWATER_HDR53):
// bloom chain (13-tap downsample with soft threshold, tent upsample, additive)
// and the final composite (bloom + exposure + tonemap + colour grade + dither)
// into the swapchain / offscreen target. The HUD overlay is drawn after this.

struct PostU {
    // x exposure, y bloom strength (0 = off), z tonemap mode (0 clamp/old, 1 retail shoulder, 2 filmic, 3 ACES, 4 AgX), w bloom threshold
    a: vec4<f32>,
    // x saturation, y contrast, z vignette, w split-tone amount
    b: vec4<f32>,
    // rgb lift (shadows offset), w dither (1 = on)
    lift: vec4<f32>,
    // rgb gain (white balance), w bloom knee
    gain: vec4<f32>,
    // x 1 = multiply by the SSAO term (binding 4)
    e: vec4<f32>,
};

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> u: PostU;
@group(0) @binding(3) var bloom: texture_2d<f32>;
@group(0) @binding(4) var ao_tex: texture_2d<f32>;

struct VO {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) vi: u32) -> VO {
    let x = f32((vi << 1u) & 2u);
    let y = f32(vi & 2u);
    var o: VO;
    o.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    o.uv = vec2<f32>(x, y);
    return o;
}

fn tap(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(src, samp, uv, 0.0).rgb;
}

// CoD:AW 13-tap downsample (bilinear taps, weights sum to 1).
fn down13(uv: vec2<f32>) -> vec3<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(src));
    let a = tap(uv + t * vec2<f32>(-2.0, -2.0));
    let b = tap(uv + t * vec2<f32>(0.0, -2.0));
    let c = tap(uv + t * vec2<f32>(2.0, -2.0));
    let d = tap(uv + t * vec2<f32>(-2.0, 0.0));
    let e = tap(uv);
    let f = tap(uv + t * vec2<f32>(2.0, 0.0));
    let g = tap(uv + t * vec2<f32>(-2.0, 2.0));
    let h = tap(uv + t * vec2<f32>(0.0, 2.0));
    let i = tap(uv + t * vec2<f32>(2.0, 2.0));
    let j = tap(uv + t * vec2<f32>(-1.0, -1.0));
    let k = tap(uv + t * vec2<f32>(1.0, -1.0));
    let l = tap(uv + t * vec2<f32>(-1.0, 1.0));
    let m = tap(uv + t * vec2<f32>(1.0, 1.0));
    return e * 0.125 + (a + c + g + i) * 0.03125 + (b + d + f + h) * 0.0625 + (j + k + l + m) * 0.125;
}

// Soft-knee threshold on the brightest channel (keeps hue).
fn prefilter(c_in: vec3<f32>) -> vec3<f32> {
    let c = min(max(c_in, vec3<f32>(0.0)), vec3<f32>(32.0)); // fireflies / NaN guard
    let br = max(c.r, max(c.g, c.b));
    let thr = u.a.w;
    let knee = max(thr * u.gain.w, 1e-4);
    var soft = clamp(br - thr + knee, 0.0, 2.0 * knee);
    soft = soft * soft / (4.0 * knee + 1e-4);
    let w = max(soft, br - thr) / max(br, 1e-4);
    return c * w;
}

@fragment
fn fs_down_first(i: VO) -> @location(0) vec4<f32> {
    return vec4<f32>(prefilter(down13(i.uv)), 1.0);
}

@fragment
fn fs_down(i: VO) -> @location(0) vec4<f32> {
    return vec4<f32>(down13(i.uv), 1.0);
}

// 3x3 tent upsample of the smaller level, blended additively onto the larger one.
@fragment
fn fs_up(i: VO) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(src));
    var s = tap(i.uv) * 4.0;
    s += (tap(i.uv + vec2<f32>(t.x, 0.0)) + tap(i.uv - vec2<f32>(t.x, 0.0)) + tap(i.uv + vec2<f32>(0.0, t.y)) + tap(i.uv - vec2<f32>(0.0, t.y))) * 2.0;
    s += tap(i.uv + t) + tap(i.uv - t) + tap(i.uv + vec2<f32>(t.x, -t.y)) + tap(i.uv + vec2<f32>(-t.x, t.y));
    return vec4<f32>(s / 16.0, 1.0);
}

// SSAO blur: 4 bilinear taps = 4x4 box on the half-res AO.
@fragment
fn fs_aoblur(i: VO) -> @location(0) vec4<f32> {
    let t = 1.0 / vec2<f32>(textureDimensions(src));
    let a = tap(i.uv + t * vec2<f32>(-1.0, -1.0)).r + tap(i.uv + t * vec2<f32>(1.0, -1.0)).r
        + tap(i.uv + t * vec2<f32>(-1.0, 1.0)).r + tap(i.uv + t * vec2<f32>(1.0, 1.0)).r;
    return vec4<f32>(vec3<f32>(a * 0.25), 1.0);
}

// The old in-shader shoulder (common.wgsl), applied here to the unclipped scene.
fn retail_shoulder(c: vec3<f32>) -> vec3<f32> {
    let over = max(c - vec3<f32>(0.8), vec3<f32>(0.0));
    return min(c, vec3<f32>(0.8)) + 0.2 * (vec3<f32>(1.0) - exp(-over * 5.0));
}

// Filmic: identity below 0.6 (keeps the retail mid-tones), long exponential shoulder to 1
// (C1 at the knee) = highlight detail instead of the retail hard roll-off at 0.8..1.4.
fn filmic(c: vec3<f32>) -> vec3<f32> {
    let k = 0.6;
    let over = max(c - vec3<f32>(k), vec3<f32>(0.0));
    return min(c, vec3<f32>(k)) + (1.0 - k) * (vec3<f32>(1.0) - exp(-over / (1.0 - k)));
}

// Narkowicz ACES fit.
fn aces(x: vec3<f32>) -> vec3<f32> {
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
}

// Minimal AgX (Wrensch polynomial fit), base look.
fn agx_curve(x: vec3<f32>) -> vec3<f32> {
    let x2 = x * x;
    let x4 = x2 * x2;
    return 15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2 + 0.1191 * x - 0.00232;
}

fn agx(c: vec3<f32>) -> vec3<f32> {
    let m = mat3x3<f32>(0.842479062253094, 0.0423282422610123, 0.0423756549057051,
                        0.0784335999999992, 0.878468636469772, 0.0784336,
                        0.0792237451477643, 0.0791661274605434, 0.879142973793104);
    let mi = mat3x3<f32>(1.19687900512017, -0.0528968517574562, -0.0529716355144438,
                         -0.0980208811401368, 1.15190312990417, -0.0980434501171241,
                         -0.0990297440797205, -0.0989611768448433, 1.15107367264116);
    let lo = -12.47393;
    let hi = 4.026069;
    var v = m * max(c, vec3<f32>(0.0));
    v = clamp(log2(max(v, vec3<f32>(1e-10))), vec3<f32>(lo), vec3<f32>(hi));
    v = (v - lo) / (hi - lo);
    v = agx_curve(v);
    v = mi * v;
    return pow(max(v, vec3<f32>(0.0)), vec3<f32>(2.2));
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

@fragment
fn fs_composite(i: VO) -> @location(0) vec4<f32> {
    var c = max(textureSampleLevel(src, samp, i.uv, 0.0).rgb, vec3<f32>(0.0));
    c = min(c, vec3<f32>(256.0)); // NaN/inf guard
    let mode = u32(u.a.z + 0.5);
    if (u.e.x > 0.5) {
        let ao = textureSampleLevel(ao_tex, samp, i.uv, 0.0).r;
        if (u.e.y > 0.5) {
            return vec4<f32>(vec3<f32>(ao), 1.0); // STILWATER_SSAO53_VIEW=1
        }
        c *= ao;
    }
    if (u.a.y > 0.0) {
        c += textureSampleLevel(bloom, samp, i.uv, 0.0).rgb * u.a.y;
    }
    if (mode == 1u) {
        c = retail_shoulder(c * u.a.x);
    } else if (mode == 2u) {
        c = filmic(c * u.a.x);
    } else if (mode == 3u) {
        c = aces(c * u.a.x);
    } else if (mode == 4u) {
        c = agx(c * u.a.x);
    }
    c = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    // Colour grade (display-referred): white balance gain, lift, contrast in a gamma-2.2 domain,
    // split tone (cool shadows / warm highlights), saturation, vignette.
    c = c * u.gain.rgb;
    var p = pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    p = (p - 0.5) * u.b.y + 0.5;
    p = p + u.lift.rgb * (1.0 - p);
    p = clamp(p, vec3<f32>(0.0), vec3<f32>(1.0));
    c = pow(p, vec3<f32>(2.2));
    let y = luma(c);
    let st = u.b.w;
    c = c * mix(vec3<f32>(1.0 - 0.04 * st, 1.0, 1.0 + 0.06 * st), vec3<f32>(1.0 + 0.06 * st, 1.0, 1.0 - 0.07 * st), smoothstep(0.05, 0.5, y));
    c = max(mix(vec3<f32>(luma(c)), c, u.b.x), vec3<f32>(0.0));
    let d = (i.uv - vec2<f32>(0.5)) * vec2<f32>(1.0, 0.8);
    c = c * (1.0 - u.b.z * smoothstep(0.25, 0.75, length(d)));
    // Dither +-0.5 LSB of 8-bit sRGB (removes banding from the float target).
    if (u.lift.w > 0.5) {
        let n = hash12(i.pos.xy) - 0.5;
        let s = pow(max(c, vec3<f32>(1e-6)), vec3<f32>(1.0 / 2.2)) + vec3<f32>(n / 255.0);
        c = pow(max(s, vec3<f32>(0.0)), vec3<f32>(2.2));
    }
    return vec4<f32>(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
