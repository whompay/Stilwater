// SPDX-License-Identifier: Apache-2.0
// water118 (SR1_ISSUES #30): 'Enhanced' water, Options > Graphics > Water = Enhanced (default).
// 'Retail' = fs_water_mat in shader.wgsl, untouched. Same inputs (group 2 = water.rs material maps +
// constants). This is a look design, NOT retail: every weight below is GUESSED.
// Waves: 5 directional deep-water waves (analytic slopes, faded by pixel footprint = no shimmer) + the
// material's 4 normal maps in world metres; GGX sun glint with the sun shadow; Schlick fresnel (F0 0.02)
// on a softened normal; smooth sky + soft cloud reflection (no blotches) with a darker low band where a
// city/shore would be reflected; absorption-tinted body colour with a little sun-side scattering.

// Opaque scene depth (copied before the water draws; lib.rs splits the world pass). Single-sample renderers
// get texture_depth_2d (water118.rs patch_source); textureLoad(t, px, 0) reads both.
@group(3) @binding(4) var w118_depth: texture_depth_multisampled_2d;
// ssr118: opaque scene colour (MSAA resolve of the first half of the world pass, before the water). 1x1 = SSR off
// (STILWATER_SSR118=0 or no MSAA) -> the shader keeps the c118_4 sky/env reflection exactly.
@group(3) @binding(5) var w118_col: texture_2d<f32>;
// fix173 WREFL173 (#253): the CLOUDS146 sky (same clouds as the sky pass) as a hemi-octahedral upper-hemisphere map,
// drawn each frame by clouds146 fs_env146 when Clouds = Enhanced; a = 0 = not drawn -> the old fbm sky below.
@group(3) @binding(6) var w173_env: texture_2d<f32>;
@group(3) @binding(7) var w173_samp: sampler;

// fix173: reflected direction (y > 0) -> map uv (inverse of fs_env146: p = d.xz / (|x|+|y|+|z|), q = (p.x+p.y, p.x-p.y)).
fn w173_uv(d: vec3<f32>) -> vec2<f32> {
    let p = d.xz / (abs(d.x) + abs(d.y) + abs(d.z));
    let q = vec2<f32>(p.x + p.y, p.x - p.y);
    return vec2<f32>(q.x * 0.5 + 0.5, 0.5 - q.y * 0.5);
}

// ssr118: scene depth at a pixel -> distance from the camera (1e9 = sky / nothing, or the surface is under the
// water plane wy: river bed + the retail mirrored under-water meshes are in the depth copy and must not occlude).
fn ssr118_dist(px: vec2<i32>, dims: vec2<f32>, wy: f32) -> f32 {
    let zd = textureLoad(w118_depth, px, 0);
    if (zd <= 1e-7) { return 1e9; }
    let ndc = vec2<f32>((f32(px.x) + 0.5) / dims.x * 2.0 - 1.0, 1.0 - (f32(px.y) + 0.5) / dims.y * 2.0);
    let sp4 = g.inv_view_proj * vec4<f32>(ndc, zd, 1.0);
    if (abs(sp4.w) < 1e-6) { return 1e9; }
    let sp = sp4.xyz / sp4.w;
    if (sp.y < wy - 0.05) { return 1e9; }
    return length(sp - g.cam.xyz);
}

// ssr118: march the reflected ray r from the water point o through the scene depth copy (geometric steps up to
// ~250 m, binary refine on the first crossing). Returns (scene colour at the hit, weight); weight 0 = miss.
// GUESSED: step count/growth, thickness tolerance, edge + distance fades.
fn ssr118_trace(o: vec3<f32>, r: vec3<f32>, dims: vec2<f32>) -> vec4<f32> {
    var t_prev = 0.0;
    var t = 0.35;
    var hit = false;
    var uv = vec2<f32>(0.0);
    for (var k = 0; k < 30; k++) {
        let c = g.view_proj * vec4<f32>(o + r * t, 1.0);
        if (c.w <= 0.05) { break; }
        let ndc = c.xy / c.w;
        uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if (any(uv < vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0))) { break; }
        let ds = ssr118_dist(vec2<i32>(uv * dims), dims, o.y);
        let dr = length(o + r * t - g.cam.xyz);
        if (dr > ds && dr - ds < (t - t_prev) * 1.2 + 0.6) { hit = true; break; }
        t_prev = t;
        t = t * 1.22 + 0.25;
    }
    if (!hit) { return vec4<f32>(0.0); }
    // binary refine between the last point in front and the first behind
    var a = t_prev;
    var b = t;
    for (var j = 0; j < 6; j++) {
        let m = 0.5 * (a + b);
        let c = g.view_proj * vec4<f32>(o + r * m, 1.0);
        let u = vec2<f32>(c.x / c.w * 0.5 + 0.5, 0.5 - c.y / c.w * 0.5);
        let ds = ssr118_dist(vec2<i32>(clamp(u, vec2<f32>(0.0), vec2<f32>(0.9999)) * dims), dims, o.y);
        if (length(o + r * m - g.cam.xyz) > ds) { b = m; } else { a = m; }
    }
    let c = g.view_proj * vec4<f32>(o + r * b, 1.0);
    uv = clamp(vec2<f32>(c.x / c.w * 0.5 + 0.5, 0.5 - c.y / c.w * 0.5), vec2<f32>(0.0), vec2<f32>(0.9999));
    let px = vec2<i32>(uv * dims);
    // reject thin false hits (ray passing behind a foreground object)
    let ds = ssr118_dist(px, dims, o.y);
    if (length(o + r * b - g.cam.xyz) - ds > 0.8 + b * 0.06) { return vec4<f32>(0.0); }
    let col = textureLoad(w118_col, px, 0).rgb;
    let edge = smoothstep(0.0, 0.07, min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y)));
    let far = 1.0 - smoothstep(150.0, 250.0, b);
    return vec4<f32>(col, edge * far);
}

// vis166 SSR166 (#300, USER s165 clip: the bank / wall reflection pops on and off between single frames while swimming):
// ssr118 accepted a crossing only when the FIRST march sample behind the scene was within (step * 1.2 + 0.6) m of it. On a
// bank / wall seen at a grazing angle that first behind-sample lands either just behind (hit) or metres behind (gate fails,
// every later sample is deeper = miss) depending on the step phase, and every pixel uses the same step schedule, so a small
// camera bob flips the whole reflected bank at once. SSR166: on every crossing refine first (binary search), then judge the
// refined point (a continuous surface converges to ~0 error, a foreground occluder edge does not); rejected -> keep marching
// (max 3 refines per ray). Step phase no longer decides. Numbers GUESSED (same tolerances as ssr118). STILWATER_SSR166=0 = old.
fn ssr166_refine(o: vec3<f32>, r: vec3<f32>, dims: vec2<f32>, a0: f32, b0: f32) -> f32 {
    var a = a0;
    var b = b0;
    for (var j = 0; j < 6; j++) {
        let m = 0.5 * (a + b);
        let c = g.view_proj * vec4<f32>(o + r * m, 1.0);
        let u = vec2<f32>(c.x / c.w * 0.5 + 0.5, 0.5 - c.y / c.w * 0.5);
        let ds = ssr118_dist(vec2<i32>(clamp(u, vec2<f32>(0.0), vec2<f32>(0.9999)) * dims), dims, o.y);
        if (length(o + r * m - g.cam.xyz) > ds) { b = m; } else { a = m; }
    }
    return b;
}

fn ssr166_trace(o: vec3<f32>, r: vec3<f32>, dims: vec2<f32>) -> vec4<f32> {
    var t_prev = 0.0;
    var t = 0.35;
    var refines = 0;
    for (var k = 0; k < 30; k++) {
        let c = g.view_proj * vec4<f32>(o + r * t, 1.0);
        if (c.w <= 0.05) { break; }
        let ndc = c.xy / c.w;
        let uv0 = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if (any(uv0 < vec2<f32>(0.0)) || any(uv0 >= vec2<f32>(1.0))) { break; }
        let ds0 = ssr118_dist(vec2<i32>(uv0 * dims), dims, o.y);
        if (length(o + r * t - g.cam.xyz) > ds0) {
            let b = ssr166_refine(o, r, dims, t_prev, t);
            let cb = g.view_proj * vec4<f32>(o + r * b, 1.0);
            let uv = clamp(vec2<f32>(cb.x / cb.w * 0.5 + 0.5, 0.5 - cb.y / cb.w * 0.5), vec2<f32>(0.0), vec2<f32>(0.9999));
            let px = vec2<i32>(uv * dims);
            let ds = ssr118_dist(px, dims, o.y);
            if (length(o + r * b - g.cam.xyz) - ds <= 0.8 + b * 0.06) {
                let col = textureLoad(w118_col, px, 0).rgb;
                let edge = smoothstep(0.0, 0.07, min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y)));
                let far = 1.0 - smoothstep(150.0, 250.0, b);
                return vec4<f32>(col, edge * far);
            }
            refines += 1;
            if (refines >= 3) { break; }
        }
        t_prev = t;
        t = t * 1.22 + 0.25;
    }
    return vec4<f32>(0.0);
}

fn w118_n(t: texture_2d<f32>, uv: vec2<f32>) -> vec2<f32> {
    return textureSample(t, wsamp, uv).rg * 2.0 - 1.0;
}

// Slopes (dh/dx, dh/dz) of a sum of directional waves; fw = metres per pixel.
fn w118_waves(p: vec2<f32>, t: f32, fw: f32) -> vec2<f32> {
    var dirs = array<vec2<f32>, 5>(
        vec2<f32>(0.80, 0.60), vec2<f32>(-0.45, 0.89), vec2<f32>(0.97, -0.24), vec2<f32>(-0.70, -0.71), vec2<f32>(0.20, 0.98));
    var lens = array<f32, 5>(11.0, 6.3, 3.7, 2.1, 1.25);
    var s = vec2<f32>(0.0);
    for (var k = 0; k < 5; k++) {
        let d = dirs[k];
        let wl = lens[k];
        let kk = 6.2831853 / wl;
        let c = sqrt(9.81 / kk);
        let amp = wl * 0.013;
        let ph = kk * dot(d, p) - kk * c * t * 0.55 + f32(k) * 1.7;
        let aa = 1.0 - smoothstep(wl * 0.08, wl * 0.35, fw);
        s += d * (kk * amp * cos(ph) * aa);
    }
    return s;
}

// world120 (#76, STILWATER_TILE120, default ON; =0 = the 5-wave set above): the 5 equal-slope sines + fixed normal-map
// tiles read as a regular diamond lattice / square blocks. Here: 9 waves with non-commensurate lengths + spread
// directions, phases bent by a low-frequency warp field (crests curve, no lattice), and per-wave amplitude patches
// (calmer / rougher areas). Every number GUESSED (look design, no retail counterpart).
fn w120_warp(p: vec2<f32>) -> vec2<f32> {
    let q = p * 0.021;
    return vec2<f32>(vnoise(q), vnoise(q + vec2<f32>(31.7, 11.3))) * 2.0 - 1.0;
}

fn w120_waves(p: vec2<f32>, t: f32, fw: f32, warp: vec2<f32>) -> vec2<f32> {
    var angs = array<f32, 9>(0.64, -0.19, 1.24, 0.21, 2.06, -0.84, 0.96, 2.79, 0.40);
    var lens = array<f32, 9>(13.7, 9.3, 6.7, 4.9, 3.55, 2.62, 1.93, 1.41, 1.03);
    let e1 = vnoise(p * 0.012 + vec2<f32>(5.1, 2.7));
    let e2 = vnoise(p * 0.031 + vec2<f32>(-3.3, 8.9));
    var s = vec2<f32>(0.0);
    for (var k = 0; k < 9; k++) {
        let d = vec2<f32>(cos(angs[k]), sin(angs[k]));
        let wl = lens[k];
        let kk = 6.2831853 / wl;
        let c = sqrt(9.81 / kk);
        let fk = f32(k);
        let env = mix(e1, e2, fk / 8.0);
        let amp = wl * 0.0095 * mix(0.45, 1.45, fract(env + fk * 0.37));
        let bend = dot(warp, vec2<f32>(cos(fk * 2.4), sin(fk * 2.4))) * (1.6 + 0.25 * fk);
        let ph = kk * dot(d, p) - kk * c * t * 0.55 + fk * 1.7 + bend;
        let aa = 1.0 - smoothstep(wl * 0.08, wl * 0.35, fw);
        s += d * (kk * amp * cos(ph) * aa);
    }
    return s;
}

// world120: one normal-map layer sampled twice (second copy rotated + rescaled + warped) and blended by a noise mask,
// so the texture's own tile never repeats on a visible grid.
fn w120_layer(tx: texture_2d<f32>, p: vec2<f32>, sc: f32, ofs: vec2<f32>, warp: vec2<f32>, m: f32) -> vec2<f32> {
    let r = mat2x2<f32>(vec2<f32>(0.28, 0.96), vec2<f32>(-0.96, 0.28));
    let n0 = w118_n(tx, p * sc + ofs + warp * 0.23);
    let n1 = transpose(r) * w118_n(tx, r * p * (sc * 0.79) - ofs * 0.9 + vec2<f32>(0.37, 0.61) - warp * 0.19);
    return (n0 * (1.0 - m) + n1 * m) / sqrt(max((1.0 - m) * (1.0 - m) + m * m, 0.5));
}

fn w118_ggx(ndh: f32, a: f32) -> f32 {
    let a2 = a * a;
    let d = ndh * ndh * (a2 - 1.0) + 1.0;
    return a2 / (3.14159265 * d * d);
}

@fragment
fn fs_water_enh118(i: VOut) -> @location(0) vec4<f32> {
    let t = g.cam.w;
    let p = i.world.xz;
    let fw = max(length(fwidth(p)), 1e-4);
    let open_water = wm.tiling_speed.x >= 50.0;
    let to_cam = g.cam.xyz - i.world;
    let dist = length(to_cam);
    let v = to_cam / max(dist, 1e-3);

    // --- surface normal
    let big = max(wm.tiling_speed.z, 1.0) * 0.004;
    let small = max(wm.tiling_speed.w, 1.0) * 0.0025;
    let turn = mat2x2<f32>(vec2<f32>(0.6, 0.8), vec2<f32>(-0.8, 0.6));
    let a = w118_n(wn_a, p * 0.16 + vec2<f32>(t * small, t * small * 0.4));
    let b = transpose(turn) * w118_n(wn_b, turn * p * 0.31 + vec2<f32>(-t * small * 0.8, t * small * 1.1));
    let c = w118_n(wn_c, p * 0.043 + vec2<f32>(t * big, -t * big * 0.6));
    let d = transpose(turn) * w118_n(wn_d, turn * p * 0.027 + vec2<f32>(-t * big * 0.7, -t * big));
    let detail = 1.0 - smoothstep(30.0, 180.0, dist);
    let amt = clamp(wm.amounts, vec4<f32>(0.0), vec4<f32>(2.0));
    let tile120 = 1; // world120: STILWATER_TILE120=0 -> 0 (water118.rs patch_source)
    let w120_dbg = 0; // world120: STILWATER_TILE120=dbgw -> 1 (waves only), dbgn -> 2 (normal maps only)
    var wv = w118_waves(p, t, fw) * 0.85;
    var mp = (a * amt.x * 0.30 + b * amt.y * 0.22) * detail + c * amt.z * 0.10 + d * amt.w * 0.08;
    if (tile120 == 1) {
        let warp = w120_warp(p);
        let m = smoothstep(0.30, 0.70, vnoise(p * 0.045 + vec2<f32>(7.7, 1.9)));
        wv = w120_waves(p, t, fw, warp) * 0.85;
        let a2 = w120_layer(wn_a, p, 0.16, vec2<f32>(t * small, t * small * 0.4), warp, m);
        let b2 = transpose(turn) * w120_layer(wn_b, turn * p, 0.31, vec2<f32>(-t * small * 0.8, t * small * 1.1), warp, 1.0 - m);
        let c2 = w120_layer(wn_c, p, 0.043, vec2<f32>(t * big, -t * big * 0.6), warp * 2.0, m);
        let d2 = transpose(turn) * w120_layer(wn_d, turn * p, 0.027, vec2<f32>(-t * big * 0.7, -t * big), warp * 2.0, 1.0 - m);
        mp = (a2 * amt.x * 0.30 + b2 * amt.y * 0.22) * detail + c2 * amt.z * 0.10 + d2 * amt.w * 0.08;
    }
    if (w120_dbg == 1) { mp = vec2<f32>(0.0); }
    if (w120_dbg == 2) { wv = vec2<f32>(0.0); }
    var slope = wv + mp;
    let n = normalize(vec3<f32>(-slope.x, 1.0, -slope.y));
    let rough = mix(0.05, 0.20, smoothstep(40.0, 450.0, dist));

    // --- fresnel (softened normal: no single ripple flips a patch to a mirror)
    let nf = normalize(vec3<f32>(-slope.x * 0.8, 1.0, -slope.y * 0.8));
    let ndv = clamp(dot(nf, v), 0.0, 1.0);
    let fresnel = 0.02 + 0.98 * pow(1.0 - ndv, 5.0);

    // --- reflection: smooth sky + soft clouds, darker low band (reflected shore / city)
    var r = reflect(-v, n);
    r = normalize(vec3<f32>(r.x, max(r.y, 0.004), r.z));
    let sun_up = smoothstep(-0.05, 0.1, g.sun_dir.y);
    let sun_al = max(dot(r, g.sun_dir.xyz), 0.0);
    let cuv = r.xz / (r.y + 0.12) * 0.55 + vec2<f32>(t * 0.004, t * 0.0015);
    let cloud = smoothstep(0.42, 0.78, fbm(cuv)) * smoothstep(0.02, 0.25, r.y);
    let cloud_light = mix(g.cloud.rgb, g.cloud_sun.rgb, pow(sun_al, 6.0) * sun_up);
    var sky = mix(sky_gradient(r), cloud_light * 0.8 + g.haze.rgb * 0.2, cloud * 0.22);
    sky = sky_look(sky);
    let e173 = textureSampleLevel(w173_env, w173_samp, w173_uv(r), 0.0); // fix173 WREFL173
    if (e173.a > 0.5) { sky = e173.rgb; }
    let haze_l = dot(g.haze.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let amb_g = pow(max(g.amb_ground.rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
    let shore = mix(amb_g * 0.55 + g.haze.rgb * 0.18, g.haze.rgb * 0.55, 0.35);
    let low = (1.0 - smoothstep(0.015, 0.20, r.y)) * select(0.30, 0.55, open_water);
    let env = textureSample(wrefl, wsamp, r.xz * 0.5 + vec2<f32>(0.5)).rgb;
    let refl = mix(sky, shore, low) * (0.88 + 0.12 * env);

    // --- body: material volume colour, absorbed (red first), lit by the day
    let day = smoothstep(-0.05, 0.25, g.sun_dir.y);
    let volume = max(mix(wm.fog_night.rgb, wm.fog_day.rgb, day), vec3<f32>(0.0));
    let light = clamp(haze_l * 1.35, 0.09, 0.9);
    let tint = vec3<f32>(0.30, 0.62, 0.95);
    var body = volume * tint * light * 0.85;
    // sun-side scattering through wave faces (lighter, greener crests)
    let sv = clamp(dot(normalize(vec3<f32>(-g.sun_dir.x, 0.0, -g.sun_dir.z) + vec3<f32>(0.0, 0.001, 0.0)), -v), 0.0, 1.0);
    let crest = clamp(0.5 + dot(slope, g.sun_dir.xz) * 1.5, 0.0, 1.0);
    body += volume * vec3<f32>(0.25, 0.55, 0.50) * light * (0.15 + 0.35 * sv) * crest * day;

    // --- sun glint (GGX), shadowed
    let ldir = g.sun_dir.xyz;
    let h = normalize(ldir + v);
    let ndl = max(dot(n, ldir), 0.0);
    let ndh = max(dot(n, h), 0.0);
    let fh = 0.02 + 0.98 * pow(1.0 - max(dot(h, v), 0.0), 5.0);
    var spec = w118_ggx(ndh, rough) * fh * ndl / max(4.0 * max(dot(n, v), 0.05), 1e-3);
    spec = min(spec, 3.0) * sun_up * max(wm.params.x, 0.15) * 5.0;
    if (spec > 0.004) {
        spec *= shadow_factor(i.world, vec3<f32>(0.0, 1.0, 0.0));
    }

    // --- scene depth: water thickness along the view ray + vertical depth to the bed
    let dims = vec2<f32>(textureDimensions(w118_depth));
    let px = vec2<i32>(clamp(i.pos.xy, vec2<f32>(0.0), dims - vec2<f32>(1.0)));
    let zd = textureLoad(w118_depth, px, 0);
    var thick = 1000.0;
    var vdepth = 1000.0;
    if (zd > 1e-7) {
        let ndc = vec2<f32>(i.pos.x / dims.x * 2.0 - 1.0, 1.0 - i.pos.y / dims.y * 2.0);
        let sp4 = g.inv_view_proj * vec4<f32>(ndc, zd, 1.0);
        if (abs(sp4.w) > 1e-6) {
            let sp = sp4.xyz / sp4.w;
            thick = max(length(sp - g.cam.xyz) - dist, 0.0);
            vdepth = max(i.world.y - sp.y, 0.0);
        }
    }
    // shallow water: lighter, greener body (bed light coming back up)
    let shallow = exp(-vdepth * 0.30);
    body = mix(body, body * 1.6 + volume * vec3<f32>(0.10, 0.16, 0.10) * light, shallow * 0.7);

    var rgb = mix(body, refl, fresnel) + wm.specular.rgb * g.sun_col.rgb * spec;
    // contact foam where the water meets walls / shores (thin water along the view ray)
    let foam_n = smoothstep(0.38, 0.75, fbm(p * 1.6 + vec2<f32>(t * 0.13, -t * 0.09)));
    let foam = (1.0 - smoothstep(0.03, 0.40, thick)) * (0.25 + 0.75 * foam_n) * (1.0 - smoothstep(25.0, 90.0, dist));
    rgb = mix(rgb, vec3<f32>(0.75, 0.78, 0.80) * max(light, 0.15), foam * 0.38);
    // ssr118: reflected scene (buildings, quay walls, trees) where the reflected ray hits on screen; miss = sky above.
    var ssr = vec4<f32>(0.0);
    var hit_rgb = vec3<f32>(0.0);
    let cdims = vec2<f32>(textureDimensions(w118_col));
    if (cdims.x > 1.5 && fresnel * (1.0 - foam * 0.38) > 0.01) {
        // softer normal than the glint (no sparkle noise in the mirrored city), never pointing down
        let ns = normalize(vec3<f32>(-slope.x * 0.18, 1.0, -slope.y * 0.18));
        var rs = reflect(-v, ns);
        rs = normalize(vec3<f32>(rs.x, max(rs.y, 0.01), rs.z));
        let ssr166 = 1; // vis166 SSR166 (water118.rs patch_source: STILWATER_SSR166=0 -> 0 = old ssr118 march)
        if (ssr166 == 1) { ssr = ssr166_trace(i.world, rs, cdims); } else { ssr = ssr118_trace(i.world, rs, cdims); }
        // body (+ foam) without the sky reflection or sun glint (a reflected wall hides both)
        hit_rgb = mix(body, vec3<f32>(0.75, 0.78, 0.80) * max(light, 0.15), foam * 0.38);
        hit_rgb = apply_fog(hit_rgb, i.world);
    }
    rgb = apply_fog(rgb, i.world);
    var alpha = mix(0.80 + 0.20 * clamp(wm.params.y, 0.0, 1.0), 1.0, fresnel);
    if (wm.params.w > 0.5 && open_water) { alpha = 1.0; }
    // soft shore edge: thin water lets the bed / wall through, deep water stays opaque
    let a_depth = 1.0 - exp(-thick * 0.55);
    alpha = min(alpha, max(a_depth, max(fresnel, foam * 0.6)));
    var out_rgb = display_transfer(rgb);
    if (ssr.w > 0.0) { // ssr118: blended in output space (the scene copy holds display-space colours)
        // GUESSED: stronger than the sky fresnel - the bright teal body otherwise swamps dark mirrored walls
        let kf = min(0.25 + fresnel * 1.4, 0.92) * (1.0 - foam * 0.38);
        let o_hit = mix(display_transfer(hit_rgb), ssr.rgb, kf);
        out_rgb = mix(out_rgb, o_hit, ssr.w);
    }
    let w173_dbg = 0; // fix173: STILWATER_WREFL173_DBG=1 -> 1 (water118.rs patch_source): show only the reflected sky (QA LOOK)
    if (w173_dbg == 1) { return vec4<f32>(display_transfer(refl), 1.0); }
    let ssr118_dbg = 0; // ssr118: STILWATER_SSR118=dbg -> 1 (water118.rs patch_source): r = hit weight, g = fresnel, b = hit luma
    if (ssr118_dbg == 2) { return vec4<f32>(select(vec3<f32>(1.0, 0.0, 1.0), ssr.rgb, ssr.w > 0.0), 1.0); }
    if (ssr118_dbg == 1) { return vec4<f32>(ssr.w, fresnel, dot(ssr.rgb, vec3<f32>(0.3, 0.6, 0.1)), 1.0); }
    return vec4<f32>(out_rgb, alpha);
}
