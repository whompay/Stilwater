// SPDX-License-Identifier: Apache-2.0
// World shader.
// Lit surfaces: albedo * (hemispheric ambient + sun/moon * N.L + fill * N.F),
// light summed in gamma space (like the original hardware) and converted to
// linear with pow 2.2; tangent-space normal maps with a derivative-based
// tangent frame; exponential height fog that fades into the sky's horizon.
// Sky: 4-colour vertical gradient + horizon haze + sun glow/disc + value-noise
// clouds, drawn as a full-screen triangle where the depth buffer is empty.

// Prepended at build time: common.wgsl (globals, fog, shade).

@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;
@group(2) @binding(0) var ntex: texture_2d<f32>;
@group(2) @binding(1) var nsamp: sampler;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    // Second UV for terrain layers (the mask); equals `uv` elsewhere.
    @location(3) uv_b: vec2<f32>,
};

struct VIn {
    @location(0) p: vec3<f32>,
    @location(1) n: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) uv1: vec2<f32>,
    @location(4) uv2: vec2<f32>,
};

fn vout(v: VIn, uv: vec2<f32>, uv_b: vec2<f32>) -> VOut {
    var o: VOut;
    o.pos = g.view_proj * vec4<f32>(v.p, 1.0);
    o.world = v.p;
    o.normal = v.n;
    o.uv = uv;
    o.uv_b = uv_b;
    return o;
}

@vertex
fn vs_main(v: VIn) -> VOut {
    return vout(v, v.uv, v.uv);
}

// Material layers drawn over the base draw: decals on UV set 1 / 2, terrain
// second layer on UV set 1 with its blend mask on UV set 2.
@vertex
fn vs_layer1(v: VIn) -> VOut {
    return vout(v, v.uv1, v.uv1);
}

@vertex
fn vs_layer2(v: VIn) -> VOut {
    return vout(v, v.uv2, v.uv2);
}

// sky85: night layer: uv = UV set 0, uv_b = UV set 1 (fs_night picks by the tint alpha).
@vertex
fn vs_night85(v: VIn) -> VOut {
    return vout(v, v.uv, v.uv1);
}

@vertex
fn vs_terrain(v: VIn) -> VOut {
    return vout(v, v.uv1, v.uv2);
}

@vertex
fn vs_terrain0(v: VIn) -> VOut {
    return vout(v, v.uv, v.uv2);
}

// ---------------------------------------------------------------- normals

// Geometric normal facing the viewer side of the triangle, perturbed by a
// tangent-space normal map (rg = X/Y in 0..1) using a cotangent frame built
// from screen-space derivatives (no tangents needed in the vertex data).
fn surface_normal(i: VOut, front: bool, nm: vec2<f32>) -> vec3<f32> {
    let len = length(i.normal);
    var n = select(vec3<f32>(0.0, 1.0, 0.0), i.normal / max(len, 1e-6), len > 1e-4);
    // look20: length-2 normals (tree leaf cards) keep their outward normal on back faces.
    n = select(-n, n, front || (len > 1.5 && len < 3.0)); // sr1look64: 3+ = SELF64 marker, not a leaf
    leaf64 = len > 1.5 && len < 3.0; // sr1look64: TREE64
    si64 = select(0.0, clamp(len - 4.0, 0.0, 2.0), len > 3.5); // sr1look64: SELF64 (chunk.rs normal length 4 + si)
    let dp1 = dpdx(i.world);
    let dp2 = dpdy(i.world);
    let duv1 = dpdx(i.uv);
    let duv2 = dpdy(i.uv);
    let dp2perp = cross(dp2, n);
    let dp1perp = cross(n, dp1);
    let t = dp2perp * duv1.x + dp1perp * duv2.x;
    let b = dp2perp * duv1.y + dp1perp * duv2.y;
    let m = max(dot(t, t), dot(b, b));
    let inv = inverseSqrt(max(m, 1e-30));
    let xy = (nm * 2.0 - 1.0) * g.light_dir.w;
    let z = sqrt(max(1.0 - dot(xy, xy), 0.0));
    let p = normalize(t * inv * xy.x + b * inv * xy.y + n * z);
    // Degenerate UVs (no derivative) or a broken frame: keep the plain normal.
    let ok = m > 1e-24 && dot(p, n) > 0.05;
    return select(n, p, ok);
}



@fragment
fn fs_opaque(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv);
    let nm = textureSample(ntex, nsamp, i.uv).rg;
    let n = surface_normal(i, front, nm);
    return vec4<f32>(shade_shadow(c.rgb, n, i.world), 1.0);
}

// Alpha test without MSAA.
@fragment
fn fs_cutout(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv);
    let nm = textureSample(ntex, nsamp, i.uv).rg;
    let n = surface_normal(i, front, nm);
    let rgb = shade_shadow(c.rgb, n, i.world);
    if (c.a < g.fill_dir.w) {
        discard;
    }
    return vec4<f32>(rgb, 1.0);
}

// Alpha to coverage (MSAA): alpha sharpened around the threshold so edges
// stay crisp but anti-aliased.
@fragment
fn fs_cutout_a2c(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv);
    let nm = textureSample(ntex, nsamp, i.uv).rg;
    let n = surface_normal(i, front, nm);
    let rgb = shade_shadow(c.rgb, n, i.world);
    let a = (c.a - g.fill_dir.w) / max(fwidth(c.a), 1e-4) + 0.5;
    return vec4<f32>(rgb, clamp(a, 0.0, 1.0));
}

// Glass, decals, stains: lit, blended over what is behind.
@fragment
fn fs_blend(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv);
    let nm = textureSample(ntex, nsamp, i.uv).rg;
    let n = surface_normal(i, front, nm);
    return vec4<f32>(shade_shadow(c.rgb, n, i.world), c.a);
}

// Decal layer: the decal's colour lit with the geometric normal, blended over
// the base by its alpha (lerp(base, decal, a) in the game's layer shaders).
@fragment
fn fs_layer(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    // deco90: parameter map g = 0 wrap, 64 / 128 / 192 = clamp U / V / both to the edge (retail sampler ADDRESSU/V CLAMP), 255 = transparent outside.
    let prm = textureSample(ntex, nsamp, vec2<f32>(0.5, 0.5)).rg;
    let gm = u32(round(prm.g * 4.0));
    var uv = i.uv;
    if (gm == 1u || gm == 3u) { uv.x = clamp(uv.x, 1.0 / 64.0, 63.0 / 64.0); }
    if (gm == 2u || gm == 3u) { uv.y = clamp(uv.y, 1.0 / 64.0, 63.0 / 64.0); }
    let c = textureSample(tex, samp, uv);
    let n = surface_normal(i, front, vec2<f32>(0.5, 0.5));
    // render15: decal UVs outside [0,1] = clamp to a transparent border
    // ("parked" decal triangles; g.display.w = 1 enables, STILWATER_DECAL_CLAMP).
    let outside = any(i.uv < vec2<f32>(0.0)) || any(i.uv > vec2<f32>(1.0));
    // tex17: per-draw decal parameters in the normal slot (1x1 map): r = opacity
    // (Decal_Map_N_Opacity), g = clamp (retail parks unused decal UVs outside [0,1]).
    // wall172 PARK172 (#313, g.display.w = 0.25): a PARKED decal triangle = UV outside [0,1] AND the texture blown up to more than
    // 30 m per uv unit (retail parks unused decal tris off the unit square with collapsed UVs, e.g. the Ter_Xwalk01_co tris on the
    // Ter_prj08_47 lot: uv 1.29..1.42 over 13 m = 92 m/uv -> a white blob). Real tiling decals outside [0,1] are 0.1-6 m/uv.
    let wa = length(cross(dpdx(i.world), dpdy(i.world)));
    let ua = abs(dpdx(i.uv).x * dpdy(i.uv).y - dpdx(i.uv).y * dpdy(i.uv).x);
    let parked = g.display.w > 0.1 && g.display.w < 0.5 && wa > 900.0 * ua; // (m/uv)^2 > 30^2
    let a = select(c.a, 0.0, outside && (g.display.w > 0.5 || gm == 4u || parked)) * prm.r; // deco90: gm == 4 (was prm.g > 0.5); wall172: parked
    return vec4<f32>(shade_shadow(c.rgb, n, i.world), a);
}

// Terrain blend: second layer colour (group 1, UV1) over the base by the mask's
// red channel (group 2, UV2). Masks are colour textures (sRGB decoded): undo the
// curve so a mid-grey mask blends half.
@fragment
fn fs_terrain(i: VOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv);
    let m = textureSample(ntex, nsamp, i.uv_b).r;
    let n = surface_normal(i, front, vec2<f32>(0.5, 0.5));
    return vec4<f32>(shade_shadow(c.rgb, n, i.world), pow(clamp(m, 0.0, 1.0), 1.0 / 2.2));
}

// Water: two scrolling samples of the material's normal map (flat when it
// has none) plus small procedural swell, sky reflection with fresnel, sun glint.
@fragment
fn fs_water(i: VOut) -> @location(0) vec4<f32> {
    let t = g.cam.w;
    let wp = i.world.xz;
    let s1 = textureSample(ntex, nsamp, wp * 0.045 + vec2<f32>(t * 0.012, t * 0.007)).rg;
    let s2 = textureSample(ntex, nsamp, wp * 0.11 + vec2<f32>(-t * 0.017, t * 0.021)).rg;
    var xy = ((s1 - 0.5) + (s2 - 0.5)) * 0.6;
    xy += vec2<f32>(
        sin(wp.x * 0.35 + t * 1.3) + sin(wp.y * 0.23 - t * 0.9),
        cos(wp.y * 0.31 + t * 1.1) + cos((wp.x + wp.y) * 0.18 - t * 0.7),
    ) * 0.025;
    let n = normalize(vec3<f32>(xy.x, 1.0, xy.y));
    let to_cam = g.cam.xyz - i.world;
    let d = length(to_cam);
    let v = to_cam / max(d, 1e-3);
    let ndv = clamp(dot(n, v), 0.0, 1.0);
    let fresnel = 0.02 + 0.98 * pow(1.0 - ndv, 5.0);
    var r = reflect(-v, n);
    r = normalize(vec3<f32>(r.x, max(r.y, 0.01), r.z));
    let sun_up = smoothstep(-0.05, 0.1, g.sun_dir.y);
    let spec = pow(max(dot(r, g.sun_dir.xyz), 0.0), 400.0) * 6.0 * sun_up;
    // world2: SR1's city water is a murky grey-brown (retail captures
    // bench_results/a_on1: ~(80,75,66) sRGB near the camera) that turns into
    // the lavender sky reflection at grazing angles. GUESSED colour/weights.
    let deep = vec3<f32>(0.060, 0.054, 0.044) + g.haze.rgb * 0.025;
    var rgb = mix(deep, sky_look(sky_gradient(r)), clamp(fresnel * 0.95 + 0.05, 0.0, 1.0)) + g.sun_col.rgb * spec * 0.6; // render21: sky_look
    rgb = apply_fog(rgb, i.world);
    if (g.local_count.w > 0.5) { rgb = display_transfer(rgb); } // render21: same grade as the opaque pass
    let a = mix(0.82, 1.0, fresnel);
    return vec4<f32>(rgb, a);
}

// FX glow cards: additive, faded by fog.
@fragment
fn fs_fx(i: VOut) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv);
    let k = c.a * (1.0 - fog_amount(i.world));
    return vec4<f32>(c.rgb * k, 0.0);
}

// perf48: night40 lit-window layer (retail bb-tod-window Night_Additive_Map on UV0).
// The pipeline 'night40' named fs_night but the entry point was never written
// (wgpu validation error every run since s40). Additive: map * Night_Additive_Color
// (1x1 map in the normal slot) * night weight (g.sky_noise.z), faded by fog.
// No producer emits DrawKind::Night yet (chunk.rs/trees.rs night: None) -> no picture change.
// sky85: SR2 retail tod-window layers: tint alpha 0 = map on UV set 1 (uv_b from vs_night85); weight g.sky84c.y (retail
// time-of-day ramp) x gain g.sky84c.w when g.sky84c.z > 0.5; retail lit texels push the fog back (fog *= 1 - glow): fog85.
// drive127 WINSPEC127 (#118): retail bb-tod-window1_s main PS (ps_78FB3B5BB37F5D83 + fxo ctab VERIFIED: tf5 Specular_Map,
// c37 Specular_Color, c38 Specular_Map_Amount, c39 Specular_Power, c40 Specular_Alpha, c2 V_light_color) adds
// shadow x V_light_color x lerp(1, spec map, amount) x Specular_Color x Specular_Alpha x pow(N.H, Specular_Power) before fog.
// Here an additive layer: spec map on UV0, 2x1 parameter map in the normal slot (lib.rs spec127). Geometric normal (retail
// also bends it by the tod-window normal map: not done), gamma -> linear like sr2light60 s60 (GUESSED mapping).
fn spec127(i: VOut) -> vec4<f32> {
    let p0 = textureLoad(ntex, vec2<i32>(0, 0), 0);
    let p1 = textureLoad(ntex, vec2<i32>(1, 0), 0);
    let sm = pow(max(textureSample(tex, samp, i.uv).rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    let sc = pow(max(p0.rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    let amt = pow(max(p1.r, 0.0), 1.0 / 2.2);
    let spec = mix(vec3<f32>(1.0), sm, amt) * sc;
    let len = length(i.normal);
    if (len < 1e-4) { return vec4<f32>(0.0); }
    let n = i.normal / len;
    let l = g.light_dir.xyz;
    if (dot(n, l) <= 0.0) { return vec4<f32>(0.0); }
    let v = normalize(g.cam.xyz - i.world);
    let h = normalize(v + l);
    let sun = shadow_factor(i.world, n);
    let s = spec * g.light_col.rgb * (p0.a * pow(max(dot(n, h), 0.0), max(p1.a * 255.0, 1.0)) * sun * g.light_col.w);
    let lin = pow(max(s, vec3<f32>(0.0)), vec3<f32>(2.2)) * (1.0 - fog_amount(i.world));
    return vec4<f32>(display_transfer(lin) - display_transfer(vec3<f32>(0.0)), 0.0);
}

@fragment
fn fs_night(i: VOut) -> @location(0) vec4<f32> {
    if (textureDimensions(ntex).x == 2u && textureDimensions(ntex).y == 1u) { return spec127(i); } // drive127 WINSPEC127
    let tint4 = textureSample(ntex, nsamp, vec2<f32>(0.5, 0.5));
    let c0 = textureSample(tex, samp, select(i.uv_b, i.uv, tint4.a > 0.5));
    let c = vec4<f32>(c0.rgb * select(1.0, c0.a, abs(tint4.a - 0.502) < 0.1), c0.a); // world86e ARCH86: tint alpha 128 = x texture alpha
    let tint = tint4.rgb;
    // sky85 A: ntex = tod map (baked x c25.x, UV1): retail light -> 2 on lit texels: diffuse x (2 w lum)^2.2
    let todk = textureSample(ntex, nsamp, i.uv_b).rgb;
    if (g.sky84c.z > 0.5 && textureDimensions(ntex).x > 1u) {
        let l = pow(max(dot(todk, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0), 1.0 / 2.2);
        let boost = pow(clamp(2.0 * clamp(g.sky84c.y, 0.0, 1.0) * l, 0.0, 2.0), 2.2);
        return vec4<f32>(c.rgb * boost * g.sky84c.w * fog85(i.world), 0.0);
    }
    if (g.sky84c.z > 0.5) {
        return vec4<f32>(c.rgb * tint * clamp(g.sky84c.y, 0.0, 1.0) * g.sky84c.w * fog85(i.world), 0.0);
    }
    let k = clamp(g.sky_noise.z, 0.0, 1.0) * (1.0 - fog_amount(i.world));
    return vec4<f32>(c.rgb * tint * k, 0.0);
}

// ---------------------------------------------------------------- sky pass

struct SkyOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

// Full-screen triangle at the far plane (reverse-Z: depth 0).
@vertex
fn vs_sky(@builtin(vertex_index) vi: u32) -> SkyOut {
    let x = f32((vi << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(vi & 2u) * 2.0 - 1.0;
    var o: SkyOut;
    o.pos = vec4<f32>(x, y, 0.0, 1.0);
    o.ndc = vec2<f32>(x, y);
    return o;
}

@fragment
fn fs_sky(i: SkyOut) -> @location(0) vec4<f32> {
    let p = g.inv_view_proj * vec4<f32>(i.ndc, 1.0, 1.0);
    let dir = normalize(p.xyz / p.w - g.cam.xyz);
    var c = sky_gradient(dir);
    let sd = max(dot(dir, g.sun_dir.xyz), 0.0);
    let sun_up = smoothstep(-0.05, 0.05, g.sun_dir.y);
    // Clouds on a plane ~1 km up.
    let up = max(dir.y, 0.0);
    let cuv = dir.xz / (up + 0.08) * 0.9 + vec2<f32>(g.cam.w * 0.004, g.cam.w * 0.0015);
    // s10-menu_clouds: two retail cloud passes. `cloud_new*` are the warm
    // lit layers; the *_2 values provide the violet underside seen at dusk.
    let n1 = fbm(cuv * (1.05 + g.sky_noise.x * 0.55));
    let n2 = fbm(cuv * 2.35 + vec2<f32>(11.7, -4.3));
    let cover = smoothstep(0.50 - g.sky_noise.x * 0.12, 0.82, n1) * smoothstep(0.015, 0.18, up);
    let detail = smoothstep(0.42, 0.78, n2) * cover;
    let sun_mix = pow(sd, 5.0) * sun_up;
    let lit = mix(mix(g.cloud2.rgb, g.cloud.rgb, 0.55), mix(g.cloud_new2.rgb, g.cloud_new.rgb, 0.55), sun_mix);
    let warm = mix(lit, g.cloud_sun.rgb, sun_mix * 0.82);
    // menu11: s10 two-pass clouds reverted to the pre-merge single pass (unverified at other TODs).
    let n = fbm(cuv * 1.3);
    let cover0 = smoothstep(0.52, 0.85, n) * smoothstep(0.015, 0.18, up);
    let lit0 = mix(g.cloud.rgb, g.cloud_sun.rgb, pow(sd, 6.0) * sun_up);
    c = mix(c, lit0 * 0.85 + g.haze.rgb * 0.15, cover0 * 0.7);
    // Sun disc + corona (hidden by thick clouds).
    let disc = smoothstep(0.99955, 0.99975, sd) * 4.0 + pow(sd, 900.0) * 0.6;
    c += g.sun_col.rgb * disc * sun_up * (1.0 - cover * 0.8);
    // Stars at night.
    let star_cell = floor(dir.xz / (up + 0.3) * 300.0);
    // look54: retail night sky shows only a rare faint star (bench l54r_j22); ours was a dense
    // field of white dots. SKY54 on (sky_noise.w >= 0): 1/10 of the stars at 30% brightness.
    let sky54 = g.sky_noise.w >= 0.0;
    let star = step(select(0.997, 0.9997, sky54), hash2(star_cell)) * g.sun_glow.w * select(1.0, 0.3, sky54) * smoothstep(0.05, 0.3, up);
    c += vec3<f32>(star);
    return vec4<f32>(display_raw(sky_look(c)), 1.0); // s7-options; render21: sky_look, no grade
}

// world2: sun shadow depth passes (no fragment stage for opaque draws).
@vertex
fn vs_shadow_world(v: VIn) -> @builtin(position) vec4<f32> {
    return shadow_cascade * vec4<f32>(v.p, 1.0);
}

struct ShadowOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_shadow_cutout(v: VIn) -> ShadowOut {
    var o: ShadowOut;
    o.pos = shadow_cascade * vec4<f32>(v.p, 1.0);
    o.uv = v.uv;
    return o;
}

// Alpha-tested casters (foliage, fences) keep their cut-out silhouettes.
@fragment
fn fs_shadow_cutout(i: ShadowOut) {
    if (textureSample(tex, samp, i.uv).a < g.fill_dir.w) {
        discard;
    }
}

// world2: retail water material (bb-water1). Group 2 = water.rs: the four
// normal maps, the reflection map and the material constants from the chunk.
// The combination below is GUESSED (the retail pixel shader is not decoded);
// the inputs are the material's own values.
struct WaterMat {
    amounts: vec4<f32>,
    tiling_speed: vec4<f32>,
    fog_day: vec4<f32>,
    fog_night: vec4<f32>,
    specular: vec4<f32>,
    params: vec4<f32>,
};
@group(2) @binding(2) var wn_a: texture_2d<f32>;
@group(2) @binding(3) var wn_b: texture_2d<f32>;
@group(2) @binding(4) var wn_c: texture_2d<f32>;
@group(2) @binding(5) var wn_d: texture_2d<f32>;
@group(2) @binding(6) var wrefl: texture_2d<f32>;
@group(2) @binding(7) var wsamp: sampler;
@group(2) @binding(8) var<uniform> wm: WaterMat;

fn water_xy(t: texture_2d<f32>, uv: vec2<f32>) -> vec2<f32> {
    return textureSample(t, wsamp, uv).rg - 0.5;
}

@fragment
fn fs_water_mat(i: VOut) -> @location(0) vec4<f32> {
    let t = g.cam.w;
    let open_water = wm.tiling_speed.x >= 50.0;
    let to_cam = g.cam.xyz - i.world;
    let distance_to_cam = length(to_cam);
    let v = to_cam / max(distance_to_cam, 1e-3);
    // Match the scale of the sea mesh's UVs in metres, and keep the phase
    // continuous where it meets a streamed water mesh with different UVs.
    let uv = select(i.uv, i.world.xz * 0.0029, open_water) * wm.tiling_speed.xy;
    // Speeds in tiled-UV repeats per 100 s. GUESSED unit.
    let big = wm.tiling_speed.z * 0.01;
    let small = wm.tiling_speed.w * 0.01;
    // Cross the two ripple fields and vary their strength with a slower
    // swell. Fine waves fade towards the horizon, where subpixel glints alias.
    let turn = mat2x2<f32>(vec2<f32>(0.6, 0.8), vec2<f32>(-0.8, 0.6));
    let a = water_xy(wn_a, uv * 0.57 + vec2<f32>(t * big, t * big * 0.35));
    let b = transpose(turn) * water_xy(wn_b, turn * uv * 1.41 + vec2<f32>(-t * small * 0.7, t * small));
    let c = water_xy(wn_c, uv * 0.097 + vec2<f32>(t * big * 0.3, -t * big * 0.2));
    let d = transpose(turn) * water_xy(wn_d, turn * uv * 0.163 + vec2<f32>(-t * big * 0.25, -t * big * 0.35));
    let ripple_fade = 1.0 - smoothstep(18.0, 95.0, distance_to_cam);
    let swell_fade = 1.0 - smoothstep(90.0, 340.0, distance_to_cam);
    let swell = c * wm.amounts.z + d * wm.amounts.w;
    let ripples = a * wm.amounts.x * 0.80 + b * wm.amounts.y * 0.55 * ripple_fade;
    let wind = clamp(0.85 + swell.x * 0.6, 0.55, 1.15);
    let xy = (swell * 0.33 + ripples * wind) * swell_fade;
    let n = normalize(vec3<f32>(xy.x, 1.0, xy.y));
    // Use a gentler normal for Fresnel so a single ripple cannot turn a
    // front-facing patch into a bright, fully reflective streak.
    let ndv = clamp(dot(normalize(vec3<f32>(xy.x * 0.6, 1.0, xy.y * 0.6)), v), 0.0, 1.0);
    let fresnel = 0.075 + 0.925 * pow(1.0 - ndv, 4.0);
    let r = reflect(-v, n);

    // Keep the material's day/night volume colors. Filter the open water's
    // body color as red light is absorbed more strongly than blue and green.
    let day = smoothstep(-0.05, 0.25, g.sun_dir.y);
    let haze_l = dot(g.haze.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let volume = max(mix(wm.fog_night.rgb, wm.fog_day.rgb, day), vec3<f32>(0.0));
    let absorption = select(vec3<f32>(1.0), vec3<f32>(0.33, 0.73, 1.22), open_water);
    let wave_light = clamp(0.94 + dot(xy, vec2<f32>(0.55, 0.40)), 0.68, 1.25);
    let body = volume * absorption * clamp(haze_l * 1.35, 0.09, 0.9) * wave_light;

    // The same horizon colors as the visible sky, with a soft reflected
    // cloud layer. Limit the static map's contribution to preserve the
    // scene's lighting and sky palette.
    let env = textureSample(wrefl, wsamp, r.xz * 0.5 + vec2<f32>(0.5)).rgb;
    let cloud_uv = r.xz / (max(r.y, 0.0) + 0.08) * 1.17 + vec2<f32>(t * 0.0052, t * 0.00195);
    let cloud = smoothstep(0.52, 0.85, vnoise(cloud_uv)) * smoothstep(0.015, 0.18, r.y);
    let sun_up = smoothstep(-0.05, 0.1, g.sun_dir.y);
    let sun_alignment = max(dot(r, g.sun_dir.xyz), 0.0);
    let cloud_light = mix(g.cloud.rgb, g.cloud_sun.rgb, pow(sun_alignment, 6.0) * sun_up);
    let sky = mix(sky_gradient(r), cloud_light * 0.85 + g.haze.rgb * 0.15, cloud * 0.43);
    let refl = sky_look(sky) * (0.81 + 0.19 * env);

    // Broad sun sheen punctuated by moving glints on individual ripples.
    let highlight = pow(sun_alignment, max(wm.specular.w, 1.0)) * 3.2
        + pow(sun_alignment, 20.0) * 0.65;
    var spec = highlight * max(wm.params.x, 0.0) * sun_up;
    if (spec > 0.005) {
        spec *= shadow_factor(i.world, vec3<f32>(0.0, 1.0, 0.0));
    }
    var rgb = mix(body, refl, fresnel) + wm.specular.rgb * g.sun_col.rgb * spec;
    rgb = apply_fog(rgb, i.world);
    var alpha = mix(0.75 + 0.25 * clamp(wm.params.y, 0.0, 1.0), 1.0, fresnel);
    // hud32: open water (TilingU >= 50: the sea / river / bay sheets) is opaque: retail darkens what is
    // under it with Volume_Fog (depth based); without the scene depth here the riverbed, piers and the
    // deep -16 m water sheets showed through as dark hard-edged shapes. Pools/fountains keep the blend.
    // params.w = 1 when STILWATER_WATER32 is on.
    if (wm.params.w > 0.5 && open_water) { alpha = 1.0; }
    if (wm.params.z > 0.5) { // hud32: material debug colours
        let o = wm.params.y;
        var dc = vec3<f32>(0.0, 0.0, 1.0);
        if (o < 0.35) { dc = vec3<f32>(1.0, 0.0, 0.0); } else if (o >= 0.95) { dc = vec3<f32>(0.0, 1.0, 0.0); }
        return vec4<f32>(dc * (0.6 + 0.4 * fract(i.world.y * 0.1)), 1.0);
    }
    return vec4<f32>(display_transfer(rgb), alpha); // s7-options
}
