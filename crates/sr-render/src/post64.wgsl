// SPDX-License-Identifier: Apache-2.0
// fx64: s64 shader pack passes (post64.rs). post64_common.wgsl is prepended; DEPTH_T is replaced
// at load time (texture_depth_multisampled_2d / texture_depth_2d, sample 0 / level 0 via textureLoad).
//  fs_lum    HDR scene -> 64x64 log2 luminance            (auto exposure)
//  fs_adapt  64x64 -> 1x1 adapted log2 luminance          (eye adaptation over time)
//  fs_godray HDR scene + depth -> half-res light shafts   (radial march towards the sun, sky-masked)
//  fs_dof    HDR scene + depth -> half-res bokeh gather   (rgb blurred, a = centre CoC)
//  fs_scene  HDR scene -> HDR B: motion blur, DOF mix, screen-space reflections, fog, + god rays
//  fs_fxaa   LDR (alpha = gamma luma) -> LDR             (FXAA 3.11 quality)
//  fs_final  LDR -> target: CA, CAS sharpen, retro modes, grain, vignette, letterbox, dither

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> x: U64;
@group(0) @binding(3) var depth: DEPTH_T;
@group(0) @binding(4) var aux_a: texture_2d<f32>;
@group(0) @binding(5) var aux_b: texture_2d<f32>;

struct VO {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_full(@builtin(vertex_index) vi: u32) -> VO {
    let xx = f32((vi << 1u) & 2u);
    let yy = f32(vi & 2u);
    var o: VO;
    o.pos = vec4<f32>(xx * 2.0 - 1.0, 1.0 - yy * 2.0, 0.0, 1.0);
    o.uv = vec2<f32>(xx, yy);
    return o;
}

fn S(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(src, samp, uv, 0.0).rgb;
}

fn ddims() -> vec2<i32> {
    return vec2<i32>(textureDimensions(depth));
}

fn depth_uv(uv: vec2<f32>) -> f32 {
    let d = ddims();
    let px = clamp(vec2<i32>(uv * vec2<f32>(d)), vec2<i32>(0), d - vec2<i32>(1));
    return textureLoad(depth, px, 0);
}

fn depth_px(px: vec2<i32>) -> f32 {
    return textureLoad(depth, clamp(px, vec2<i32>(0), ddims() - vec2<i32>(1)), 0);
}

fn world_at(uv: vec2<f32>, d: f32) -> vec3<f32> {
    let h = x.ivp * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    return h.xyz / h.w;
}

fn view_dir(uv: vec2<f32>) -> vec3<f32> {
    return normalize(world_at(uv, 1.0) - x.eye.xyz);
}

fn dist_uv(uv: vec2<f32>) -> f32 {
    let d = depth_uv(uv);
    if (d <= 0.0) {
        return 1.0e5;
    }
    return length(world_at(uv, d) - x.eye.xyz);
}

fn to_uv(clip: vec4<f32>) -> vec2<f32> {
    let n = clip.xy / clip.w;
    return vec2<f32>(n.x * 0.5 + 0.5, 0.5 - n.y * 0.5);
}

// ---------------------------------------------------------------- auto exposure
@fragment
fn fs_lum(i: VO) -> @location(0) vec4<f32> {
    let t = 0.25 / 64.0;
    var l = 0.0;
    l += log2(max(x_luma(S(i.uv + vec2<f32>(-t, -t))), 1.0e-4));
    l += log2(max(x_luma(S(i.uv + vec2<f32>(t, -t))), 1.0e-4));
    l += log2(max(x_luma(S(i.uv + vec2<f32>(-t, t))), 1.0e-4));
    l += log2(max(x_luma(S(i.uv + vec2<f32>(t, t))), 1.0e-4));
    return vec4<f32>(clamp(l * 0.25, -14.0, 14.0), 0.0, 0.0, 1.0);
}

@fragment
fn fs_adapt(i: VO) -> @location(0) vec4<f32> {
    var s = 0.0;
    var w = 0.0;
    for (var yy = 0; yy < 64; yy += 2) {
        for (var xx = 0; xx < 64; xx += 2) {
            let uv = (vec2<f32>(f32(xx), f32(yy)) + vec2<f32>(1.0)) / 64.0;
            // centre-weighted metering
            let wt = 1.0 - 0.8 * smoothstep(0.1, 0.65, length((uv - vec2<f32>(0.5)) * vec2<f32>(1.0, 1.3)));
            s += textureLoad(src, vec2<i32>(xx, yy), 0).r * wt;
            w += wt;
        }
    }
    let cur = s / max(w, 1.0e-4);
    let prev = textureLoad(aux_a, vec2<i32>(0, 0), 0).r;
    var o = mix(prev, cur, clamp(x.ae.x, 0.0, 1.0));
    if (!(o == o)) {
        o = cur; // NaN guard
    }
    return vec4<f32>(o, 0.0, 0.0, 1.0);
}

// ---------------------------------------------------------------- god rays
@fragment
fn fs_godray(i: VO) -> @location(0) vec4<f32> {
    if (x.sun.w <= 0.0 || x.sun_col.w <= 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let su = x.sun_uv.xy;
    let asp = x.px.z;
    let n = 40;
    let delta = (su - i.uv) / f32(n);
    var uv = i.uv + delta * x_hash(i.pos.xy + vec2<f32>(x.sun_uv.w * 0.37, 0.0));
    var acc = 0.0;
    var decay = 1.0;
    for (var k = 0; k < n; k++) {
        uv += delta;
        if (all(uv >= vec2<f32>(0.0)) && all(uv <= vec2<f32>(1.0))) {
            if (depth_uv(uv) <= 0.0) {
                let r = length((uv - su) * vec2<f32>(asp, 1.0));
                // bright core around the sun + wide faint skirt; bright sky adds a little
                let sky = min(x_luma(S(uv)), 4.0);
                acc += (exp(-r * r * 22.0) * 1.0 + exp(-r * 3.5) * 0.12) * (0.6 + 0.4 * sky) * decay;
            }
        }
        decay *= 0.975;
    }
    let g = acc / f32(n) * x.sun_col.w * x.sun.w * 1.6;
    return vec4<f32>(x.sun_col.rgb * g, 1.0);
}

// ---------------------------------------------------------------- depth of field
fn coc_of(dist: f32, focus: f32) -> f32 {
    let mode = u32(x.dof.z + 0.5);
    if (mode == 1u) {
        // cinematic: near + far around the focus distance
        return clamp((abs(1.0 - focus / max(dist, 0.05)) - 0.06) * 1.3, 0.0, 1.0);
    }
    if (mode == 2u) {
        // gameplay distance blur: starts at x.dof.x, full at 3x
        return clamp((dist - focus) / (focus * 2.0), 0.0, 1.0);
    }
    return 0.0;
}

fn focus_dist() -> f32 {
    if (x.dof.w < 0.5) {
        return max(x.dof.x, 0.3);
    }
    // auto focus: nearest of 5 centre taps
    var f = dist_uv(vec2<f32>(0.5, 0.5));
    f = min(f, dist_uv(vec2<f32>(0.47, 0.5)));
    f = min(f, dist_uv(vec2<f32>(0.53, 0.5)));
    f = min(f, dist_uv(vec2<f32>(0.5, 0.46)));
    f = min(f, dist_uv(vec2<f32>(0.5, 0.54)));
    return clamp(f, 0.5, 400.0);
}

@fragment
fn fs_dof(i: VO) -> @location(0) vec4<f32> {
    let focus = focus_dist();
    let dc = dist_uv(i.uv);
    let cc = coc_of(dc, focus);
    let rmax = x.dof.y;
    let hp = 2.0 * x.px.xy; // half-res texel in uv
    var sum = S(i.uv);
    var wsum = 1.0;
    let rot = x_hash(i.pos.xy) * 6.2831853;
    for (var k = 0; k < 32; k++) {
        let fk = (f32(k) + 0.5) / 32.0;
        let r = sqrt(fk) * rmax;
        let a = f32(k) * 2.3999632 + rot;
        let o = vec2<f32>(cos(a), sin(a)) * r;
        let suv = i.uv + o * hp;
        let ds = dist_uv(suv);
        var sc = coc_of(ds, focus);
        if (ds > dc) {
            sc = min(sc, cc); // background does not bleed over a sharper foreground
        }
        let w = clamp(sc * rmax - r + 1.0, 0.0, 1.0);
        sum += S(suv) * w;
        wsum += w;
    }
    return vec4<f32>(sum / wsum, cc);
}

// ---------------------------------------------------------------- scene (HDR) pass
fn world_px(px: vec2<i32>) -> vec3<f32> {
    let uv = (vec2<f32>(px) + vec2<f32>(0.5)) / vec2<f32>(ddims());
    return world_at(uv, depth_px(px));
}

fn ssr(c: vec3<f32>, uv: vec2<f32>, p: vec3<f32>, dist: f32) -> vec3<f32> {
    let px = vec2<i32>(uv * vec2<f32>(ddims()));
    let x1 = world_px(px + vec2<i32>(1, 0));
    let x0 = world_px(px - vec2<i32>(1, 0));
    let y1 = world_px(px + vec2<i32>(0, 1));
    let y0 = world_px(px - vec2<i32>(0, 1));
    let dx = select(x1 - p, p - x0, length(p - x0) < length(x1 - p));
    let dy = select(y1 - p, p - y0, length(p - y0) < length(y1 - p));
    var n = cross(dx, dy);
    if (dot(n, n) < 1.0e-12) {
        return c;
    }
    n = normalize(n);
    if (n.y < 0.0) {
        n = -n;
    }
    if (n.y < 0.8) {
        return c; // only (near) horizontal surfaces: roads, pavements, floors, roofs
    }
    n = normalize(vec3<f32>(n.x * 0.3, n.y, n.z * 0.3)); // flatten depth-derived noise
    let v = normalize(p - x.eye.xyz);
    let r = reflect(v, n);
    let fres = 0.04 + 0.96 * pow(1.0 - clamp(dot(-v, n), 0.0, 1.0), 5.0);
    let k = x.mb.y * fres * (1.0 - smoothstep(60.0, 140.0, dist));
    if (k < 0.004) {
        return c;
    }
    var t = 0.4 + 0.3 * x_hash(uv * 977.0 + x.sun_uv.w);
    var t0 = 0.0;
    var hit = false;
    var huv = uv;
    for (var s = 0; s < 24; s++) {
        let q = p + r * t;
        let cl = x.vp * vec4<f32>(q, 1.0);
        if (cl.w <= 0.01) {
            break;
        }
        let suv = to_uv(cl);
        if (any(suv < vec2<f32>(0.0)) || any(suv > vec2<f32>(1.0))) {
            break;
        }
        let sd = depth_uv(suv);
        let qd = cl.z / cl.w;
        if (sd > qd) {
            // ray went behind the depth buffer: refine, then thickness check
            var a = t0;
            var b = t;
            for (var j = 0; j < 5; j++) {
                let m = (a + b) * 0.5;
                let cm = x.vp * vec4<f32>(p + r * m, 1.0);
                let um = to_uv(cm);
                if (depth_uv(um) > cm.z / cm.w) {
                    b = m;
                } else {
                    a = m;
                }
            }
            let cb = x.vp * vec4<f32>(p + r * b, 1.0);
            huv = to_uv(cb);
            let hd = depth_uv(huv);
            let sp = world_at(huv, hd);
            let thick = length(sp - x.eye.xyz) - length(p + r * b - x.eye.xyz);
            if (abs(thick) < max(0.6, b * 0.12)) {
                hit = true;
            }
            break;
        }
        t0 = t;
        t = t * 1.22 + 0.25;
    }
    if (hit) {
        let e = min(min(huv.x, 1.0 - huv.x), min(huv.y, 1.0 - huv.y));
        let fade = smoothstep(0.0, 0.08, e) * (1.0 - smoothstep(20.0, 60.0, t));
        let hc = min(S(huv), vec3<f32>(16.0));
        return mix(c, hc, k * fade);
    }
    // missed: upward rays pick up the horizon/sky colour
    let sky = smoothstep(0.0, 0.25, r.y);
    return mix(c, x.fog_col.rgb, k * sky * 0.5);
}

fn fog(c: vec3<f32>, dist: f32, ray: vec3<f32>, sky: bool) -> vec3<f32> {
    let fd = x.fog_col.w;
    let fh = x.sun_uv.z;
    if (fd <= 0.0 && fh <= 0.0) {
        return c;
    }
    var amt = 0.0;
    if (sky) {
        // horizon haze only on the sky
        amt = (fd * 0.75 + fh * 0.6) * (1.0 - smoothstep(0.0, 0.25, ray.y));
    } else {
        let dens = fd * 0.0032;
        let hgt = 14.0;
        let a = fh * 0.035;
        let y0 = 1.7; // camera height above the ground it stands on
        let ry = ray.y;
        var hi = a * exp(-y0 / hgt) * dist;
        if (abs(ry) > 1.0e-3) {
            hi = a * exp(-y0 / hgt) * hgt * (1.0 - exp(-dist * ry / hgt)) / ry;
        }
        amt = 1.0 - exp(-(dist * dens + max(hi, 0.0)));
    }
    let sun = pow(max(dot(ray, x.sun.xyz), 0.0), 8.0) * max(x.sun.w, 0.0);
    let fc = x.fog_col.rgb + x.sun_col.rgb * sun * 0.35;
    return mix(c, fc, clamp(amt, 0.0, 0.97));
}

@fragment
fn fs_scene(i: VO) -> @location(0) vec4<f32> {
    let uv = i.uv;
    let d = depth_uv(uv);
    let sky = d <= 0.0;
    var p = x.eye.xyz;
    var dist = 1.0e5;
    let ray = view_dir(uv);
    if (!sky) {
        p = world_at(uv, d);
        dist = length(p - x.eye.xyz);
    }
    var c = min(S(uv), vec3<f32>(256.0));
    // camera motion blur: reproject with last frame's view-projection
    if (x.mb.x > 0.0) {
        var wp = p;
        if (sky) {
            wp = x.eye.xyz + ray * 5000.0;
        }
        let pc = x.pvp * vec4<f32>(wp, 1.0);
        if (pc.w > 0.01) {
            var v = (uv - to_uv(pc)) * x.mb.x * 0.5;
            let l = length(v);
            if (l > 0.04) {
                v = v * (0.04 / l);
            }
            if (length(v / x.px.xy) > 0.75) {
                var acc = c;
                let jit = x_hash(i.pos.xy) - 0.5;
                for (var k = 1; k <= 10; k++) {
                    let f = (f32(k) + jit) / 10.0 - 0.5;
                    acc += min(S(uv + v * f * 2.0), vec3<f32>(256.0));
                }
                c = acc / 11.0;
            }
        }
    }
    // depth of field (half-res gather in aux_a)
    if (x.dof.z > 0.5) {
        let b = textureSampleLevel(aux_a, samp, uv, 0.0);
        let focus = focus_dist();
        let cc = coc_of(dist, focus);
        if (x.dbg.x == 1.0) {
            return vec4<f32>(cc, 1.0 - cc, 0.0, 1.0);
        }
        c = mix(c, b.rgb, smoothstep(0.03, 0.4, max(cc, b.a * 0.8)));
    }
    if (!sky && x.mb.y > 0.0) {
        c = ssr(c, uv, p, dist);
    }
    c = fog(c, dist, ray, sky);
    if (x.sun_col.w > 0.0 && x.sun.w > 0.0) {
        let g = textureSampleLevel(aux_b, samp, uv, 0.0).rgb;
        if (x.dbg.x == 2.0) {
            return vec4<f32>(g, 1.0);
        }
        c += g;
    }
    return vec4<f32>(c, 1.0);
}

// ---------------------------------------------------------------- FXAA 3.11 (quality)
fn L(uv: vec2<f32>) -> f32 {
    return textureSampleLevel(src, samp, uv, 0.0).a;
}

@fragment
fn fs_fxaa(i: VO) -> @location(0) vec4<f32> {
    let rcp = x.px.xy;
    let uv = i.uv;
    let high = x.fx2.z > 1.5;
    let m = textureSampleLevel(src, samp, uv, 0.0);
    let lM = m.a;
    let lN = L(uv + vec2<f32>(0.0, -rcp.y));
    let lS = L(uv + vec2<f32>(0.0, rcp.y));
    let lE = L(uv + vec2<f32>(rcp.x, 0.0));
    let lW = L(uv + vec2<f32>(-rcp.x, 0.0));
    let mx = max(max(max(lN, lS), max(lE, lW)), lM);
    let mn = min(min(min(lN, lS), min(lE, lW)), lM);
    let range = mx - mn;
    let thr = select(0.166, 0.125, high);
    let thr_min = select(0.0833, 0.0312, high);
    if (range < max(thr_min, mx * thr)) {
        return m;
    }
    let lNW = L(uv + vec2<f32>(-rcp.x, -rcp.y));
    let lNE = L(uv + vec2<f32>(rcp.x, -rcp.y));
    let lSW = L(uv + vec2<f32>(-rcp.x, rcp.y));
    let lSE = L(uv + vec2<f32>(rcp.x, rcp.y));
    let eh = abs(-2.0 * lW + lNW + lSW) + 2.0 * abs(-2.0 * lM + lN + lS) + abs(-2.0 * lE + lNE + lSE);
    let ev = abs(-2.0 * lN + lNW + lNE) + 2.0 * abs(-2.0 * lM + lW + lE) + abs(-2.0 * lS + lSW + lSE);
    let horz = eh >= ev;
    let la = (2.0 * (lN + lS + lE + lW) + lNW + lNE + lSW + lSE) / 12.0;
    let sa = clamp(abs(la - lM) / range, 0.0, 1.0);
    let sb = (-2.0 * sa + 3.0) * sa * sa;
    let subpix = sb * sb * select(0.75, 1.0, high);
    let l1 = select(lW, lN, horz);
    let l2 = select(lE, lS, horz);
    let g1 = l1 - lM;
    let g2 = l2 - lM;
    let steep1 = abs(g1) >= abs(g2);
    let gscaled = 0.25 * max(abs(g1), abs(g2));
    var step_len = select(rcp.x, rcp.y, horz);
    var llocal = 0.0;
    if (steep1) {
        step_len = -step_len;
        llocal = 0.5 * (l1 + lM);
    } else {
        llocal = 0.5 * (l2 + lM);
    }
    var cur = uv;
    if (horz) {
        cur.y += step_len * 0.5;
    } else {
        cur.x += step_len * 0.5;
    }
    let off = select(vec2<f32>(0.0, rcp.y), vec2<f32>(rcp.x, 0.0), horz);
    var u1 = cur - off;
    var u2 = cur + off;
    var e1 = L(u1) - llocal;
    var e2 = L(u2) - llocal;
    var r1 = abs(e1) >= gscaled;
    var r2 = abs(e2) >= gscaled;
    let steps = select(8, 12, high);
    var q = array<f32, 12>(1.0, 1.0, 1.0, 1.0, 1.0, 1.5, 2.0, 2.0, 2.0, 2.0, 4.0, 8.0);
    if (!high) {
        q = array<f32, 12>(1.0, 1.5, 2.0, 2.0, 2.0, 2.0, 4.0, 8.0, 8.0, 8.0, 8.0, 8.0);
    }
    if (!r1) {
        u1 -= off;
    }
    if (!r2) {
        u2 += off;
    }
    for (var k = 1; k < steps; k++) {
        if (r1 && r2) {
            break;
        }
        if (!r1) {
            e1 = L(u1) - llocal;
            r1 = abs(e1) >= gscaled;
            if (!r1) {
                u1 -= off * q[k];
            }
        }
        if (!r2) {
            e2 = L(u2) - llocal;
            r2 = abs(e2) >= gscaled;
            if (!r2) {
                u2 += off * q[k];
            }
        }
    }
    let d1 = select(uv.y - u1.y, uv.x - u1.x, horz);
    let d2 = select(u2.y - uv.y, u2.x - uv.x, horz);
    let dir1 = d1 < d2;
    let dmin = min(d1, d2);
    let span = d1 + d2;
    let lm_lt = (lM - llocal) < 0.0;
    let good = (select(e2, e1, dir1) < 0.0) != lm_lt;
    var po = select(0.0, -dmin / span + 0.5, good);
    po = max(po, subpix);
    var fuv = uv;
    if (horz) {
        fuv.y += po * step_len;
    } else {
        fuv.x += po * step_len;
    }
    return textureSampleLevel(src, samp, fuv, 0.0);
}

// ---------------------------------------------------------------- final
fn bayer4(p: vec2<i32>) -> f32 {
    var m = array<f32, 16>(0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0);
    return (m[(p.y & 3) * 4 + (p.x & 3)] + 0.5) / 16.0;
}

@fragment
fn fs_final(i: VO) -> @location(0) vec4<f32> {
    var uv = i.uv;
    let mode = u32(x.retro.x + 0.5);
    let rs = x.retro.y;
    let t = x.eye.w;
    let asp = x.px.z;
    var outside = false;
    if (mode == 1u) {
        // CRT barrel
        var cc = uv * 2.0 - 1.0;
        let k = 0.07 * rs;
        cc = cc * (1.0 + k * dot(cc, cc)) / (1.0 + k * 1.2);
        uv = cc * 0.5 + 0.5;
        outside = any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0));
    } else if (mode == 4u) {
        // VHS wobble + tracking jitter
        let line = floor(uv.y * 240.0);
        uv.x += (sin(uv.y * 90.0 + t * 2.7) * 0.0007 + (x_hash(vec2<f32>(line, floor(t * 24.0))) - 0.5) * 0.0012) * rs;
    } else if (mode == 2u) {
        // PS2-era internal resolution (640x448 field)
        let pr = mix(x.retro.zw, vec2<f32>(640.0, 448.0), rs);
        uv = (floor(uv * pr) + vec2<f32>(0.5)) / pr;
    }
    var c: vec3<f32>;
    let ca = x.fx1.z;
    if (ca > 0.0) {
        let off = (uv - vec2<f32>(0.5)) * ca * 0.012;
        c = vec3<f32>(S(uv + off).r, S(uv).g, S(uv - off * 1.1).b);
    } else {
        c = S(uv);
    }
    // contrast-adaptive sharpening (AMD CAS, 5 taps)
    let sh = x.fx2.y;
    if (sh > 0.0 && mode != 2u) {
        let p = x.px.xy;
        let b = S(uv + vec2<f32>(0.0, -p.y));
        let d = S(uv + vec2<f32>(-p.x, 0.0));
        let f = S(uv + vec2<f32>(p.x, 0.0));
        let h = S(uv + vec2<f32>(0.0, p.y));
        let mn = min(min(min(b, d), min(f, h)), c);
        let mx = max(max(max(b, d), max(f, h)), c);
        let amp = sqrt(clamp(min(mn, vec3<f32>(1.0) - mx) / max(mx, vec3<f32>(1.0e-4)), vec3<f32>(0.0), vec3<f32>(1.0)));
        var w = amp * (-1.0 / mix(8.0, 4.5, clamp(sh, 0.0, 1.0)));
        // road149 (#267): grain limiter. Asphalt / concrete texture grain has a 5-tap linear local contrast of
        // 0.2..0.5 (p50 0.25..0.31, p90 0.47, job 15251), paint / geometry edges ~0.9: sharpen the grain at 15 %
        // only (CAS at full strength doubled the road speckle). Thresholds GUESSED. ROAD149_ON = 0 -> old.
        let lc149 = (x_luma(mx) - x_luma(mn)) / max(x_luma(mx), 1.0e-4);
        w *= mix(1.0, mix(0.15, 1.0, smoothstep(0.4, 0.75, lc149)), ROAD149_ON);
        c = clamp((c + (b + d + f + h) * w) / (vec3<f32>(1.0) + 4.0 * w), vec3<f32>(0.0), vec3<f32>(1.0));
    }
    var g = pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2)); // display gamma domain from here
    if (mode == 4u) {
        // VHS chroma bleed + softness
        var acc = vec3<f32>(0.0);
        for (var k = 1; k <= 4; k++) {
            acc += pow(max(S(uv - vec2<f32>(f32(k) * 2.0 * x.px.x, 0.0)), vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
        }
        acc *= 0.25;
        let y = x_luma(g);
        let chroma = acc - vec3<f32>(x_luma(acc));
        g = mix(g, vec3<f32>(y) + chroma * 0.85, rs);
        g = mix(g, mix(vec3<f32>(x_luma(g)), g, 0.8) * vec3<f32>(1.02, 1.0, 0.96) + vec3<f32>(0.02), rs);
        let band = smoothstep(0.995, 1.0, x_hash(vec2<f32>(floor(uv.y * 180.0), floor(t * 12.0))));
        g += vec3<f32>(band * 0.25 * rs);
    } else if (mode == 3u) {
        // "360 look": crushed blacks, punchy contrast + saturation
        let s3 = x_scurve(g, 0.45 * rs);
        g = mix(vec3<f32>(x_luma(s3)), s3, 1.0 + 0.18 * rs);
        g = max(g - vec3<f32>(0.02 * rs), vec3<f32>(0.0)) / (1.0 - 0.02 * rs);
    } else if (mode == 2u) {
        // 15-bit colour with ordered dither
        let px = vec2<i32>(i.uv * mix(x.retro.zw, vec2<f32>(640.0, 448.0), rs));
        let q = floor(g * 31.0 + vec3<f32>(bayer4(px))) / 31.0;
        g = mix(g, q, rs);
    }
    // film grain (mid-tone weighted, animated)
    let gr = x.fx1.y;
    if (gr > 0.0) {
        let fr = x.sun_uv.w;
        let n = x_hash(i.pos.xy + vec2<f32>(fr * 61.37, fr * 17.71)) + x_hash(i.pos.xy * 1.31 + vec2<f32>(fr * 23.13, fr * 5.3)) - 1.0;
        let y = x_luma(g);
        g += vec3<f32>(n * gr * 0.11 * (0.35 + 0.65 * (1.0 - abs(y * 2.0 - 1.0))));
    }
    // vignette (natural fall-off, aspect aware)
    let vg = x.fx1.x;
    if (vg > 0.0) {
        let d = (i.uv - vec2<f32>(0.5)) * vec2<f32>(asp, 1.0) / (0.5 * sqrt(asp * asp + 1.0));
        let f = smoothstep(0.35, 1.25, length(d));
        g *= 1.0 - vg * f * f * 1.4;
    }
    if (mode == 1u) {
        // scanlines + aperture grille
        let lines = max(x.retro.w / 3.0, 240.0);
        let sl = 0.5 + 0.5 * cos(uv.y * lines * 6.2831853);
        let y = x_luma(g);
        g *= mix(1.0, mix(0.55, 1.0, sl) + 0.3 * y * (1.0 - sl), rs);
        let col = u32(i.pos.x) % 3u;
        var mask = vec3<f32>(0.8);
        if (col == 0u) {
            mask.r = 1.15;
        } else if (col == 1u) {
            mask.g = 1.15;
        } else {
            mask.b = 1.15;
        }
        g *= mix(vec3<f32>(1.0), mask, 0.45 * rs);
        g *= 1.0 + 0.22 * rs;
        let cc = i.uv * 2.0 - 1.0;
        g *= 1.0 - 0.35 * rs * smoothstep(0.4, 1.4, dot(cc * cc, vec2<f32>(0.6, 0.9)));
    }
    if (outside) {
        g = vec3<f32>(0.0);
    }
    // letterbox bars (cinematic fade in x.fx2.w)
    let bar = x.fx2.w;
    if (bar > 0.0) {
        let e = min(i.uv.y, 1.0 - i.uv.y);
        g *= smoothstep(bar - 0.5 * x.px.y, bar + 0.5 * x.px.y, e);
    }
    // dither to 8 bit
    g += vec3<f32>((x_hash(i.pos.xy + vec2<f32>(0.37, 0.11)) - 0.5) / 255.0);
    let o = pow(clamp(g, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2));
    return vec4<f32>(o, 1.0);
}
