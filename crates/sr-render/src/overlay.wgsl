// SPDX-License-Identifier: Apache-2.0
// Screen-space HUD quads (overlay.rs): pixel positions, straight-alpha
// blending, sRGB vertex colours, optional circle / pie-slice mask.

struct OverlayGlobals {
    // x, y = target size in pixels.
    viewport: vec4<f32>,
};

@group(0) @binding(0) var<uniform> og: OverlayGlobals;
@group(1) @binding(0) var ui_tex: texture_2d<f32>;
@group(1) @binding(1) var ui_samp: sampler;

struct VsIn {
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) colour: vec4<f32>,
    @location(3) local: vec2<f32>,
    @location(4) mask: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) colour: vec4<f32>,
    @location(2) local: vec2<f32>,
    @location(3) mask: vec4<f32>,
};

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

fn vs_common(v: VsIn) -> VsOut {
    let size = max(og.viewport.xy, vec2<f32>(1.0));
    var o: VsOut;
    o.clip = vec4<f32>(v.pos.x / size.x * 2.0 - 1.0, 1.0 - v.pos.y / size.y * 2.0, 0.0, 1.0);
    o.uv = v.uv;
    // Colours are given in sRGB; the target is an sRGB format (blending in linear).
    o.colour = vec4<f32>(srgb_to_linear(clamp(v.colour.rgb, vec3<f32>(0.0), vec3<f32>(1.0))), v.colour.a);
    o.local = v.local;
    o.mask = v.mask;
    return o;
}

@vertex
fn vs_overlay(v: VsIn) -> VsOut {
    return vs_common(v);
}

const TAU: f32 = 6.2831853;

fn shade(i: VsOut, texel: vec4<f32>) -> vec4<f32> {
    var c = texel * i.colour;
    let mode = i.mask.x;
    if mode > 0.5 && mode < 1.5 {
        // Circle: anti-aliased edge one pixel wide.
        let d = length(i.local);
        let w = max(fwidth(d), 1e-4);
        c.a = c.a * clamp((1.0 - d) / w, 0.0, 1.0);
    } else if mode > 1.5 && mode < 2.5 {
        // Pie slice, angles clockwise from up (y grows downwards).
        var a = atan2(i.local.x, -i.local.y);
        if a < 0.0 {
            a = a + TAU;
        }
        let inside = (a >= i.mask.y && a <= i.mask.z) || (a + TAU >= i.mask.y && a + TAU <= i.mask.z);
        if !inside {
            c.a = 0.0;
        }
    }
    return c;
}

// theme189: the blend unit does `colour + target * (1 - alpha)`. Straight alpha = colour * alpha; an additive quad
// (mask mode 3) leaves the target as it is and only adds its light.
fn blended(i: VsOut, c: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(c.rgb * c.a, select(c.a, 0.0, i.mask.x > 2.5));
}

@fragment
fn fs_overlay(i: VsOut) -> @location(0) vec4<f32> {
    let c = shade(i, textureSample(ui_tex, ui_samp, i.uv));
    if c.a <= 0.002 {
        discard;
    }
    return blended(i, c);
}

// sr2pcrui60: gamma-space variant (retail D3D9 UI blending). Drawn on a NON-sRGB view of the
// same target: vertex colours stay sRGB, the (sRGB-format, so linearised) texel is re-encoded
// to sRGB, and the blend unit mixes the stored sRGB values like the retail game does.
fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let lo = c * 12.92;
    let hi = 1.055 * pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, lo, c <= vec3<f32>(0.0031308));
}

@vertex
fn vs_overlay_g(v: VsIn) -> VsOut {
    var o = vs_common(v);
    o.colour = vec4<f32>(clamp(v.colour.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), v.colour.a);
    return o;
}

@fragment
fn fs_overlay_g(i: VsOut) -> @location(0) vec4<f32> {
    let t = textureSample(ui_tex, ui_samp, i.uv);
    let c = shade(i, vec4<f32>(linear_to_srgb(t.rgb), t.a));
    if c.a <= 0.002 {
        discard;
    }
    return blended(i, c);
}
