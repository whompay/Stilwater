// SPDX-License-Identifier: Apache-2.0
// sky146 (#253): Enhanced clouds sky (Options > Graphics > Clouds = Enhanced). Prepended: common.wgsl (globals g, sky_gradient,
// sky_look, display_raw, hash2). Same sky as fs_sky (shader.wgsl) without its flat noise clouds, then a thin cirrus sheet
// (8 km) and a raymarched cumulus slab (1.4 - 3.4 km): perlin-worley coverage map + 3D worley erosion, 3-tap sun shadowing,
// sun / moon colour from the time of day, sky-coloured ambient, city glow on the bases at night, aerial haze to the horizon.

struct Cloud146 {
    // x coverage 0..1, y density scale, z weather 0..1, w primary steps
    p0: vec4<f32>,
    // xy cumulus wind offset (m), zw cirrus wind offset (m)
    p1: vec4<f32>,
    // x time (s, wraps at 4096)
    p2: vec4<f32>,
};
@group(1) @binding(0) var<uniform> c146: Cloud146;
@group(1) @binding(1) var shape146: texture_2d<f32>;
@group(1) @binding(2) var detail146: texture_3d<f32>;
@group(1) @binding(3) var samp146: sampler;

const H0_146: f32 = 1400.0;
const H1_146: f32 = 3400.0;
const SHAPE_TILE_146: f32 = 16384.0;
const DETAIL_TILE_146: f32 = 1024.0;
const SIGMA_146: f32 = 0.008;

struct SkyOut146 {
    @builtin(position) @invariant pos: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_sky146(@builtin(vertex_index) vi: u32) -> SkyOut146 {
    let x = f32((vi << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(vi & 2u) * 2.0 - 1.0;
    var o: SkyOut146;
    o.pos = vec4<f32>(x, y, 0.0, 1.0);
    o.ndc = vec2<f32>(x, y);
    return o;
}

fn remap146(v: f32, lo: f32, hi: f32) -> f32 {
    return clamp((v - lo) / max(hi - lo, 1e-4), 0.0, 1.0);
}

// Cloud density 0..1 at world point p (cumulus slab). lod = shape map mip, ero = 3D erosion strength 0..1.
// coord146 v4: the 2D shape map is warped by a slow 3D noise that changes with height and time -> no extruded
// vertical walls / flat cut edges, clouds slowly evolve; every cloud gets its own base height + a soft underside.
fn warp146(p: vec3<f32>) -> vec4<f32> {
    let q0 = p.xz + c146.p1.xy;
    return textureSampleLevel(detail146, samp146, vec3<f32>(q0.x, p.y * 1.3 + c146.p2.x * 6.0, q0.y) / 6144.0, 0.0);
}

// wv = warp146() of the primary sample (reused by the shadow taps: the warp noise barely changes over < 1 km).
fn dens146(p: vec3<f32>, lod: f32, ero: f32, wv: vec4<f32>) -> f32 {
    let h0 = (p.y - H0_146) / (H1_146 - H0_146);
    if (h0 <= 0.0 || h0 >= 1.0) { return 0.0; }
    let q0 = p.xz + c146.p1.xy;
    let q = q0 + (wv.rg - 0.5) * 700.0;
    let s = textureSampleLevel(shape146, samp146, q / SHAPE_TILE_146, lod);
    // Large-scale coverage variation: clear patches and dense fields instead of a uniform carpet.
    let cov = clamp(c146.p0.x + (s.a - 0.5) * 1.4, 0.0, 1.0);
    // shape R/G mix spans ~0.38..0.76 (5-95 %): stretch to 0..1 first.
    let base = remap146(s.r * 0.55 + s.g * 0.45, 0.40, 0.74);
    var d = remap146(base, 1.0 - cov, 1.0);
    if (d <= 0.001) { return 0.0; }
    // Own base height per cloud (0 - ~380 m above the slab floor), soft rounded underside.
    let hb = clamp(0.02 + wv.b * 0.17, 0.0, 0.3);
    let h = (h0 - hb) / (1.0 - hb);
    if (h <= 0.0) { return 0.0; }
    // Cumulus profile: rounded tops; denser cells tower higher, tops vary per cloud.
    let top = min((0.25 + 0.75 * sqrt(d)) * (0.75 + 0.5 * wv.a), 1.0);
    d *= smoothstep(0.0, 0.16, h) * (1.0 - smoothstep(top * 0.35, top, h));
    if (d <= 0.001) { return 0.0; }
    if (ero > 0.001) {
        let dq = vec3<f32>(q.x, p.y - c146.p2.x * 3.0, q.y) / DETAIL_TILE_146;
        let n = textureSampleLevel(detail146, samp146, dq, 0.0);
        let er = n.r * 0.625 + n.g * 0.25 + n.b * 0.125;
        // Wispy bottoms, billowy tops.
        let e = mix(1.0 - er, er, clamp(h * 3.0, 0.0, 1.0));
        d = remap146(d, e * 0.55 * ero, 1.0);
    }
    return d;
}

fn ign146(px: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(px, vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs_sky146(i: SkyOut146) -> @location(0) vec4<f32> {
    let pw = g.inv_view_proj * vec4<f32>(i.ndc, 1.0, 1.0);
    let dir = normalize(pw.xyz / pw.w - g.cam.xyz);
    return vec4<f32>(display_raw(sky146(dir, i.pos.xy, false)), 1.0); // fix173: body moved to sky146()
}

// fix173 WREFL173 (#253): the same sky + clouds into a 256^2 upper-hemisphere map (hemi-octahedral: square ndc q ->
// diamond p = ((q.x + q.y) / 2, (q.x - q.y) / 2) -> dir = normalize(p.x, 1 - |p.x| - |p.y|, p.y)) for the Enhanced water
// reflection (water118.wgsl w173_env). No sun disc (the water draws its own GGX glint). Stored before display_raw, a = 1.
@fragment
fn fs_env146(i: SkyOut146) -> @location(0) vec4<f32> {
    let q = i.ndc;
    let p = vec2<f32>(q.x + q.y, q.x - q.y) * 0.5;
    let dir = normalize(vec3<f32>(p.x, max(1.0 - abs(p.x) - abs(p.y), 0.0), p.y));
    return vec4<f32>(sky146(vec3<f32>(dir.x, max(dir.y, 0.005), dir.z), i.pos.xy, true), 1.0);
}

// fix173: the fs_sky146 body (unchanged), as a function of the view direction; env = reflection map (no sun disc).
fn sky146(dir: vec3<f32>, px: vec2<f32>, env: bool) -> vec3<f32> {
    // ---- background: the retail sky without its noise clouds (fs_sky)
    var c = sky_gradient(dir);
    let sd = max(dot(dir, g.sun_dir.xyz), 0.0);
    let sun_up = smoothstep(-0.05, 0.05, g.sun_dir.y);
    let up = max(dir.y, 0.0);
    let disc = select(smoothstep(0.99955, 0.99975, sd) * 4.0 + pow(sd, 900.0) * 0.6, 0.0, env); // fix173: no disc in the env map
    c += g.sun_col.rgb * disc * sun_up;
    let star_cell = floor(dir.xz / (up + 0.3) * 300.0);
    let sky54 = g.sky_noise.w >= 0.0;
    let star = step(select(0.997, 0.9997, sky54), hash2(star_cell)) * g.sun_glow.w * select(1.0, 0.3, sky54) * smoothstep(0.05, 0.3, up);
    c += vec3<f32>(star);
    var bg = sky_look(c);
    if (dir.y <= 0.004) { return bg; }

    let weather = c146.p0.z;
    let day = smoothstep(-0.10, 0.12, g.sun_dir.y);
    let night = 1.0 - smoothstep(-0.18, 0.02, g.sun_dir.y);
    // Light: the sun by day, the directional (moon) light at night.
    var ldir = g.sun_dir.xyz;
    if (g.sun_dir.y < 0.02) { ldir = g.light_dir.xyz; }
    ldir = normalize(vec3<f32>(ldir.x, max(ldir.y, 0.04), ldir.z));
    let lgam = max(g.light_col.rgb, vec3<f32>(0.0));
    // Low sun = warm, saturated light (retail Cloud_Sun_Color tints it), white-ish at noon.
    let low = 1.0 - smoothstep(0.05, 0.45, g.sun_dir.y);
    var lcol = pow(lgam, vec3<f32>(2.2)) * 1.8;
    lcol = mix(lcol, lcol * 0.55 + max(g.cloud_sun.rgb, vec3<f32>(0.0)) * 1.1, low * day * 0.6);
    lcol = lcol * mix(0.10, 1.0, day) * (1.0 - weather * 0.55);
    // Ambient: the sky dome above (tops) and the haze / ground below (bases).
    let zen = sky_look(sky_gradient(vec3<f32>(0.0, 1.0, 0.0)));
    let hor = sky_look(sky_gradient(normalize(vec3<f32>(dir.x, 0.05, dir.z))));
    let city = vec3<f32>(0.030, 0.020, 0.013) * night; // sodium glow under the bases at night
    let amb_top = zen * 0.78 + hor * 0.22;
    let amb_bot = (hor * 0.26 + zen * 0.06) * (1.0 - weather * 0.3) + city;

    // ---- cirrus: thin streaks at 8 km, behind the cumulus
    let tc = (8000.0 - g.cam.y) / dir.y;
    if (tc < 90000.0) {
        let pc = g.cam.xz + dir.xz * tc + c146.p1.zw;
        let uv = vec2<f32>(pc.x * 0.8 + pc.y * 0.35, pc.y) / (SHAPE_TILE_146 * 2.0);
        let lod = clamp(log2(tc / 9000.0) + 1.0, 0.0, 7.0);
        let s1 = textureSampleLevel(shape146, samp146, uv * vec2<f32>(1.0, 3.0), lod).b;
        let s2 = textureSampleLevel(shape146, samp146, uv * 0.37 + vec2<f32>(0.31, 0.77), lod).a;
        let cir = smoothstep(0.50, 0.80, s1) * smoothstep(0.35, 0.65, s2) * 0.55 * (1.0 - weather * 0.7) * smoothstep(0.02, 0.15, dir.y);
        let ph = 0.8 + 1.2 * pow(max(dot(dir, ldir), 0.0), 6.0);
        let ccol = lcol * ph * 0.9 + amb_top * 0.6;
        bg = mix(bg, ccol, cir * mix(0.35, 1.0, day));
    }

    // ---- cumulus slab
    let t0 = max((H0_146 - g.cam.y) / dir.y, 0.0);
    if (t0 > 70000.0) { return bg; }
    let t1 = min((H1_146 - g.cam.y) / dir.y, t0 + 7000.0);
    // coord146: more steps on long paths (no visible slicing), capped.
    let steps = clamp(i32(ceil((t1 - t0) / 150.0)), i32(c146.p0.w), 28);
    let dt = (t1 - t0) / f32(steps);
    let jit = ign146(px);
    let cos_l = dot(dir, ldir);
    // Phase: forward scattering (silver lining towards the sun) + soft back scatter.
    let phase = 0.62 + 1.9 * pow(max(cos_l, 0.0), 7.0) + 0.5 * pow(max(cos_l, 0.0), 2.0);
    let sig = SIGMA_146 * c146.p0.y;
    let lod = clamp(log2(t0 / 30000.0) + 0.5, 0.0, 4.0);
    // coord146: erosion fades out with distance (was a hard on/off ring at 26 km).
    let ero_k = 1.0 - smoothstep(16000.0, 34000.0, t0);
    var tr = 1.0;
    var lum = vec3<f32>(0.0);
    var tw = 0.0;
    var wsum = 0.0;
    for (var k = 0; k < 28; k++) {
        if (k >= steps) { break; }
        let t = t0 + (f32(k) + jit) * dt;
        let p = g.cam.xyz + dir * t;
        let wv = warp146(p);
        let den = dens146(p, lod, ero_k, wv);
        if (den > 0.002) {
            // Shadowing towards the light: 3 taps (120 m, 420 m, 950 m).
            var ld = dens146(p + ldir * 120.0, lod + 0.5, 0.0, wv) * 120.0;
            ld += dens146(p + ldir * 420.0, lod + 1.0, 0.0, wv) * 300.0;
            ld += dens146(p + ldir * 950.0, lod + 1.5, 0.0, wv) * 530.0;
            let tl = ld * sig;
            let beer = exp(-tl);
            // Powder: dark sun-facing edges of thick puffs read as volume.
            let powder = 1.0 - exp(-den * sig * 900.0);
            let hh = clamp((p.y - H0_146) / (H1_146 - H0_146), 0.0, 1.0);
            let sunl = lcol * phase * (beer * mix(1.0, powder * 1.6, 0.45) + 0.14 * exp(-tl * 0.25));
            let amb = mix(amb_bot, amb_top, pow(hh, 0.6)) * (0.55 + 0.45 * (1.0 - den));
            let sstep = exp(-den * sig * dt);
            let a = tr * (1.0 - sstep);
            lum += a * (sunl + amb);
            tw += a * t;
            wsum += a;
            tr *= sstep;
            if (tr < 0.015) { break; }
        }
    }
    let alpha = 1.0 - tr;
    if (alpha <= 0.001) { return bg; }
    // Aerial perspective: distant clouds sink into the horizon haze.
    let dist = tw / max(wsum, 1e-4);
    let fogk = 1.0 - exp(-dist / 30000.0);
    let hz = sky_look(sky_gradient(normalize(vec3<f32>(dir.x, max(dir.y * 0.5, 0.01), dir.z))));
    let ccol = mix(lum / max(alpha, 1e-4), hz, fogk * 0.85);
    let a2 = alpha * (1.0 - fogk * 0.35) * smoothstep(0.004, 0.03, dir.y);
    let outc = mix(bg, ccol, a2);
    return outc;
}
