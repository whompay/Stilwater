// SPDX-License-Identifier: Apache-2.0
// fx64: composite of the s64 shader pack. Loaded as post53.wgsl + post64_common.wgsl + this file,
// so the look53 bindings (group 0: scene, sampler, PostU, bloom, AO) and tonemap curves are shared.
// Output: display-linear colour 0..1 in an Rgba16Float LDR target, alpha = gamma luma (FXAA input).

@group(1) @binding(0) var<uniform> x: U64;
@group(1) @binding(1) var adapted: texture_2d<f32>;
@group(1) @binding(2) var flare_src: texture_2d<f32>;
@group(1) @binding(3) var cdepth: DEPTH_T;
@group(1) @binding(4) var dirt: texture_2d<f32>;

// Lens ghosts (mirrored bloom taps along the axis through the centre) + halo ring.
fn ghosts(uv: vec2<f32>) -> vec3<f32> {
    let g = vec2<f32>(1.0) - uv;
    let dir = (vec2<f32>(0.5) - g) * 0.32;
    var acc = vec3<f32>(0.0);
    var tints = array<vec3<f32>, 5>(
        vec3<f32>(1.0, 0.8, 0.6), vec3<f32>(0.6, 0.9, 1.0), vec3<f32>(0.9, 0.6, 1.0),
        vec3<f32>(0.7, 1.0, 0.7), vec3<f32>(1.0, 0.7, 0.8));
    for (var k = 0; k < 5; k++) {
        let o = g + dir * f32(k + 1) * 0.9;
        let w = pow(max(1.0 - length(vec2<f32>(0.5) - o) / 0.7, 0.0), 6.0);
        acc += textureSampleLevel(flare_src, samp, o, 0.0).rgb * w * tints[k];
    }
    let hd = normalize(dir + vec2<f32>(1.0e-5)) * 0.45;
    let ho = g + hd;
    let hw = pow(max(1.0 - length(vec2<f32>(0.5) - ho) / 0.7, 0.0), 5.0);
    acc += textureSampleLevel(flare_src, samp, ho, 0.0).rgb * hw * vec3<f32>(0.8, 0.9, 1.0) * 0.6;
    return acc;
}

// Sun glare: core + halo + anamorphic streak + 6-point starburst, faded by sky visibility at the sun.
fn sun_glare(uv: vec2<f32>) -> vec3<f32> {
    if (x.sun.w <= 0.0) {
        return vec3<f32>(0.0);
    }
    let su = x.sun_uv.xy;
    let dd = vec2<i32>(textureDimensions(cdepth));
    var vis = 0.0;
    for (var k = 0; k < 9; k++) {
        let o = vec2<f32>(f32(k % 3) - 1.0, f32(k / 3) - 1.0) * vec2<f32>(0.006, 0.01);
        let q = su + o;
        if (all(q >= vec2<f32>(0.0)) && all(q <= vec2<f32>(1.0))) {
            let px = clamp(vec2<i32>(q * vec2<f32>(dd)), vec2<i32>(0), dd - vec2<i32>(1));
            if (textureLoad(cdepth, px, 0) <= 0.0) {
                vis += 1.0 / 9.0;
            }
        }
    }
    if (vis <= 0.0) {
        return vec3<f32>(0.0);
    }
    let d = (uv - su) * vec2<f32>(x.px.z, 1.0);
    let r = length(d);
    let core = exp(-r * r * 1400.0) * 3.0;
    let halo = exp(-r * 9.0) * 0.12;
    let streak = exp(-abs(d.y) * 260.0) * exp(-abs(d.x) * 2.5) * 0.35;
    let a = atan2(d.y, d.x);
    let star = pow(abs(cos(a * 3.0 + 0.3)), 60.0) * exp(-r * 7.0) * 0.4;
    return x.sun_col.rgb * (core + halo + streak + star) * vis * x.sun.w;
}

fn film_look(i: u32, c: vec3<f32>) -> vec3<f32> {
    var p = pow(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
    let y = dot(p, vec3<f32>(0.2126, 0.7152, 0.0722));
    switch i {
        case 1u: { // Warm Film: soft S, warm highlights, lifted blacks
            p = x_scurve(p, 0.35);
            p = p * vec3<f32>(1.05, 1.0, 0.9) + vec3<f32>(0.03, 0.02, 0.0) * (vec3<f32>(1.0) - p);
            p = mix(vec3<f32>(0.035, 0.03, 0.03), vec3<f32>(0.98, 0.97, 0.95), p);
        }
        case 2u: { // Teal & Orange
            let t = smoothstep(0.1, 0.8, y);
            p += mix(vec3<f32>(-0.05, 0.015, 0.06), vec3<f32>(0.07, 0.01, -0.07), t);
            p = x_scurve(p, 0.3);
            p = mix(vec3<f32>(dot(p, vec3<f32>(0.2126, 0.7152, 0.0722))), p, 1.1);
        }
        case 3u: { // Bleach Bypass
            let l = vec3<f32>(y);
            let ov = select(2.0 * p * l, vec3<f32>(1.0) - 2.0 * (vec3<f32>(1.0) - p) * (vec3<f32>(1.0) - l), l > vec3<f32>(0.5));
            p = mix(p, ov, 0.75);
            p = mix(vec3<f32>(dot(p, vec3<f32>(0.2126, 0.7152, 0.0722))), p, 0.55);
        }
        case 4u: { // Noir: red-filter B&W, hard contrast, cool blacks
            var m = dot(p, vec3<f32>(0.45, 0.45, 0.1));
            m = x_scurve(vec3<f32>(m), 0.9).x;
            m = x_scurve(vec3<f32>(m), 0.4).x;
            p = vec3<f32>(m) * vec3<f32>(0.98, 1.0, 1.04);
        }
        case 5u: { // Sepia
            p = vec3<f32>(y) * vec3<f32>(1.08, 0.95, 0.76) + vec3<f32>(0.035, 0.02, 0.0);
            p = x_scurve(p, 0.25);
        }
        case 6u: { // Cross Process
            p = vec3<f32>(x_scurve(vec3<f32>(p.r), 0.7).x * 1.02, x_scurve(vec3<f32>(p.g), 0.35).x * 1.04, p.b * 0.72 + 0.12);
        }
        case 7u: { // Miami Sunset: cyan shadows, hot pink/orange highs, rich saturation
            let t = smoothstep(0.05, 0.85, y);
            p += mix(vec3<f32>(-0.03, 0.03, 0.07), vec3<f32>(0.09, -0.015, 0.04), t);
            p = mix(vec3<f32>(dot(p, vec3<f32>(0.2126, 0.7152, 0.0722))), p, 1.25);
            p = x_scurve(p, 0.2);
        }
        case 8u: { // Cold Steel
            p = mix(vec3<f32>(y), p, 0.65) * vec3<f32>(0.93, 1.0, 1.1);
            p = x_scurve(p, 0.3);
        }
        case 9u: { // Kodachrome: deep reds/blues, strong S
            p = x_scurve(p, 0.45);
            let sat = mix(vec3<f32>(dot(p, vec3<f32>(0.2126, 0.7152, 0.0722))), p, 1.3);
            p = mix(p, sat, vec3<f32>(1.0, 0.6, 0.9));
            p *= vec3<f32>(1.03, 1.0, 0.96);
        }
        case 10u: { // Sin City: B&W, reds kept
            let red = clamp((p.r - max(p.g, p.b)) * 3.0, 0.0, 1.0);
            let m = x_scurve(vec3<f32>(y), 1.0);
            p = mix(m, vec3<f32>(p.r * 1.2, p.g * 0.5, p.b * 0.5), red);
        }
        case 11u: { // Next-Gen: gentle S, clean whites, cool shadows / warm highs
            p = x_scurve(p, 0.22);
            p += mix(vec3<f32>(-0.01, 0.0, 0.015), vec3<f32>(0.015, 0.005, -0.012), smoothstep(0.1, 0.8, y));
            p = mix(vec3<f32>(dot(p, vec3<f32>(0.2126, 0.7152, 0.0722))), p, 1.08);
        }
        case 12u: { // SR2 PC tone mapping (time_of_day.xtbl Noon: tint 202/175/149 x1.1, contrast 1.3, sat 0.5, bleach 0.5)
            var lc = pow(p, vec3<f32>(2.2)) * vec3<f32>(0.871, 0.755, 0.643) * 1.1 / 0.958;
            var q = pow(max(lc, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
            q = (q - vec3<f32>(0.5)) * 1.3 + vec3<f32>(0.5);
            let l = vec3<f32>(dot(q, vec3<f32>(0.2126, 0.7152, 0.0722)));
            q = mix(l, q, 0.5);
            let ov = select(2.0 * q * l, vec3<f32>(1.0) - 2.0 * (vec3<f32>(1.0) - q) * (vec3<f32>(1.0) - l), l > vec3<f32>(0.5));
            p = mix(q, ov, 0.5);
        }
        default: {}
    }
    return pow(clamp(p, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2));
}

fn grade64(c_in: vec3<f32>) -> vec3<f32> {
    var c = c_in * x.wb.rgb;
    var p = pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    p = p * x.gain.rgb + x.lift.rgb * (vec3<f32>(1.0) - p);
    p = pow(max(p, vec3<f32>(0.0)), vec3<f32>(1.0) / max(x.gamma.rgb, vec3<f32>(0.05)));
    p = (p - vec3<f32>(0.5)) * x.grade.y + vec3<f32>(0.5);
    c = pow(clamp(p, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2));
    c = max(mix(vec3<f32>(x_luma(c)), c, x.grade.x), vec3<f32>(0.0));
    let mx = max(c.r, max(c.g, c.b));
    let mn = min(c.r, min(c.g, c.b));
    let sat = (mx - mn) / max(mx, 1.0e-4);
    c = max(mix(vec3<f32>(x_luma(c)), c, 1.0 + x.grade.z * (1.0 - sat)), vec3<f32>(0.0));
    let li = u32(x.wb.w + 0.5);
    if (li > 0u && x.grade.w > 0.0 && !(li == 12u && u.e.z > 0.5)) { // sr2look64: no double SR2 grade while the retail SR2 look runs
        c = mix(c, film_look(li, clamp(c, vec3<f32>(0.0), vec3<f32>(1.0))), x.grade.w);
    }
    return clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_comp64(i: VO) -> @location(0) vec4<f32> {
    var c = max(textureSampleLevel(src, samp, i.uv, 0.0).rgb, vec3<f32>(0.0));
    c = min(c, vec3<f32>(256.0));
    let mode = u32(u.a.z + 0.5);
    if (u.e.x > 0.5) {
        let ao = textureSampleLevel(ao_tex, samp, i.uv, 0.0).r;
        if (u.e.y > 0.5) {
            return vec4<f32>(vec3<f32>(ao), ao);
        }
        c *= ao;
    }
    let bl = textureSampleLevel(bloom, samp, i.uv, 0.0).rgb;
    if (u.a.y > 0.0) {
        c += bl * u.a.y;
    }
    if (x.fx1.w > 0.0) {
        let dm = textureSampleLevel(dirt, samp, i.uv, 0.0).r;
        c += bl * dm * x.fx1.w * 0.25;
    }
    if (x.fx2.x > 0.0) {
        c += (ghosts(i.uv) * 0.06 + sun_glare(i.uv)) * x.fx2.x;
    }
    var ex = u.a.x;
    if (x.mb.z > 0.5) {
        let al = textureLoad(adapted, vec2<i32>(0, 0), 0).r;
        let ev = clamp(log2(x.ae.y) - al, x.ae.z, x.ae.w) * x.mb.w;
        ex *= exp2(ev);
        if (x.dbg.x == 3.0 && i.uv.x < 0.1 && i.uv.y < 0.1) {
            return vec4<f32>(vec3<f32>(exp2(al)), 1.0);
        }
    }
    if (u.e.z > 0.5) { // sr2look64: SR2 retail tone mapping (post64_sr2.wgsl) instead of the look53 tonemap + grade
        c = sr2_tonegrade(c * ex, i.uv);
    } else { // sr2look64
    if (mode == 1u) {
        c = retail_shoulder(c * ex);
    } else if (mode == 2u) {
        c = filmic(c * ex);
    } else if (mode == 3u) {
        c = aces(c * ex);
    } else if (mode == 4u) {
        c = agx(c * ex);
    } else {
        c = c * (ex / max(u.a.x, 1.0e-4)); // tonemap off: only the auto-exposure part
    }
    c = clamp(c, vec3<f32>(0.0), vec3<f32>(1.0));
    // look53 grade preset (unchanged maths, vignette moved to the final pass when the pack is on)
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
    } // sr2look64
    c = grade64(c);
    return vec4<f32>(c, sqrt(x_luma(c)));
}
