// SPDX-License-Identifier: Apache-2.0
// Entity shader (characters and cars). Prepended at build time: common.wgsl
// (globals, fog, shade), so entities get the same time-of-day lighting and
// fog as the world.
//
// Group 1 = material (static per draw): diffuse, second texture (car decal on
// UV1 / hair opacity), material constants. Group 2 = object (dynamic offsets
// per instance): model matrix + paint colour, and the 64-bone skinning
// palette (only read by vs_skinned).

struct Material {
    // rgb tint (linear), a unused
    tint: vec4<f32>,
    // x mode (0 lit, 1 channel-packed hair, 2 hair + opacity map, 3 glass),
    // y decal amount (second texture on UV1, 0 = none),
    // z alpha cut-off (0 = keep everything), w 1 = multiply by the paint colour
    params: vec4<f32>,
    // cars25: x normal map on, y dirt amount, z spec map on, w car kind
    // (0 none, 1 body paint, 2 trim with spec map, 3 plain trim)
    extra: vec4<f32>,
    // look26: retail carpaint constants: extra2 = (Reflection_Map_Opacity, Fresnel_Falloff
    // brightness, contrast, Specular_Alpha), extra3 = (Specular_Power, Dirt_Reveal_Contrast, 0, valid)
    extra2: vec4<f32>,
    extra3: vec4<f32>,
    // sr2light60: extra4 = (spec power, spec alpha, normal map strength, kind 0 off / 1 skin / 2 cloth / 3 hair),
    // extra5 = (spec colour rgb (gamma), spec map lerp). kind > 0 = SR2 character light receiver.
    extra4: vec4<f32>,
    extra5: vec4<f32>,
    // chmat86e: retail bb-cloth2 decal layers (car = -3, extra.w): extra6 = (C29 rgb gamma, d3 opacity c29.w * c27.z),
    // extra7 = (C28 rgb gamma, d2 opacity c27.y), extra8 = (Decal_Map_2 tiling u, v, Decal_Map_3 tiling u, v) on the decal UV set.
    extra6: vec4<f32>,
    extra7: vec4<f32>,
    extra8: vec4<f32>,
};

struct Object {
    model: mat4x4<f32>,
    // rgb paint colour (linear), a = opacity (peds38: 1 = opaque, < 1 = fading ped, dithered)
    paint: vec4<f32>,
    // x specular amount, yzw unused
    misc: vec4<f32>,
};

struct Palette {
    bones: array<mat4x4<f32>, 64>,
};

@group(1) @binding(0) var etex: texture_2d<f32>;
@group(1) @binding(1) var esamp: sampler;
@group(1) @binding(2) var etex2: texture_2d<f32>;
@group(1) @binding(3) var<uniform> mat: Material;
@group(1) @binding(4) var etex_n: texture_2d<f32>; // cars25: normal map (Rg8 linear)
@group(1) @binding(5) var etex_s: texture_2d<f32>; // cars25: spec mask
@group(1) @binding(6) var etex_d: texture_2d<f32>; // cars25: dirt mask
@group(1) @binding(7) var etex_p: texture_2d<f32>; // cars25: dirt pattern
@group(2) @binding(0) var<uniform> obj: Object;
@group(2) @binding(1) var<uniform> pal: Palette;

struct EOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) uv1: vec2<f32>,
    // render14: 1 when the vertex transform mirrors (negative determinant, e.g.
    // mirrored skeleton bones): screen winding is then reversed, so the
    // front_facing flip must be inverted or that half of the mesh is lit from behind.
    @location(4) @interpolate(flat) mirror: f32,
    // sr2tex44: 1 = SR2 packed vertex (uv1 = TEXCOORD1)
    @location(5) @interpolate(flat) packed: f32,
    // chmat86e: SR2 decal UV set (TEXCOORD3) packed by sr2_pack_uv3; (-8, -8) = none
    @location(6) uvd: vec2<f32>,
    // light118: 1 = skinned character vertex (vs_skinned / vs_skinned_hair) -> SR1 Char_Ambient in shade_sun
    @location(7) @interpolate(flat) skin: f32,
};

fn mirror_of(m: mat4x4<f32>) -> f32 {
    let d = determinant(mat3x3<f32>(m[0].xyz, m[1].xyz, m[2].xyz));
    return select(0.0, 1.0, d < 0.0);
}

fn finish(world: vec4<f32>, n: vec3<f32>, uv: vec2<f32>, uv1: vec2<f32>) -> EOut {
    var o: EOut;
    o.pos = g.view_proj * world;
    o.world = world.xyz;
    o.normal = n;
    o.uv = uv;
    o.uv1 = uv1;
    o.mirror = 0.0;
    o.packed = 0.0;
    o.uvd = vec2<f32>(-8.0); // chmat86e
    o.skin = 0.0; // light118
    return o;
}

// Skinned character vertex (52 bytes): position, normal, uv, joints, weights.
// hair22: `lift` (metres) moves the vertex toward the camera (hair shells only).
// sr2tex44: SR2 character vertices packed by sr2_pack_uv1 (entity.rs): joints.x bit 7 set, weights =
// (w0 + 256 w1, w2 + 256 w3 as u8, uv1.u * 1024 + 32768, uv1.v * 1024 + 32768). Unpacked verts unchanged.
struct SkinIn {
    j: vec4<u32>,
    w: vec4<f32>,
    uv1: vec2<f32>,
    packed: bool,
    uvd: vec2<f32>, // chmat86e
};

fn skin_unpack(j: vec4<u32>, w: vec4<f32>) -> SkinIn {
    var o: SkinIn;
    o.j = j;
    o.w = w;
    o.uv1 = vec2<f32>(0.0);
    o.packed = false;
    o.uvd = vec2<f32>(-8.0);
    // chmat86e r8: exact integers up to 2^24; '+ 0.5' rounded half-to-even above 2^23 (decal byte >= 128) -> +1 carry
    // into the packed joint weights = torn/shredded jumpsuit legs. round() of an exact integer is exact.
    if (j.x >= 128u) {
        let a = u32(round(max(w.x, 0.0)));
        let b = u32(round(max(w.y, 0.0)));
        let q = vec4<f32>(f32(a & 255u), f32((a >> 8u) & 255u), f32(b & 255u), f32((b >> 8u) & 255u));
        o.w = q / max(q.x + q.y + q.z + q.w, 1.0);
        o.j = vec4<u32>(j.x - 128u, j.y, j.z, j.w);
        // chmat86e: uv1 = low 16 bits of z/w; j.y bit 7 = decal UV set in bits 16..23 of x..w (lo/hi bytes of u, v)
        let zc = u32(round(max(w.z, 0.0)));
        let wc = u32(round(max(w.w, 0.0)));
        o.uv1 = (vec2<f32>(f32(zc & 65535u), f32(wc & 65535u)) - vec2<f32>(32768.0)) / 1024.0;
        o.packed = true;
        if (j.y >= 128u) {
            o.j = vec4<u32>(j.x - 128u, j.y - 128u, j.z, j.w);
            let eu = ((a >> 16u) & 255u) | (((b >> 16u) & 255u) << 8u);
            let ev = ((zc >> 16u) & 255u) | (((wc >> 16u) & 255u) << 8u);
            o.uvd = (vec2<f32>(f32(eu), f32(ev)) - vec2<f32>(32768.0)) / 1024.0;
        }
    }
    return o;
}

fn skinned_out(p: vec3<f32>, n: vec3<f32>, uv: vec2<f32>, j0: vec4<u32>, w0: vec4<f32>, lift: f32) -> EOut {
    let su = skin_unpack(j0, w0); // sr2tex44
    let j = su.j;
    let w = su.w;
    let jc = min(j, vec4<u32>(63u));
    let skin = pal.bones[jc.x] * w.x + pal.bones[jc.y] * w.y + pal.bones[jc.z] * w.z + pal.bones[jc.w] * w.w;
    let m = obj.model * skin;
    var world = m * vec4<f32>(p, 1.0);
    let nw = (m * vec4<f32>(n, 0.0)).xyz;
    if (lift != 0.0) {
        let to_cam = g.cam.xyz - world.xyz;
        world = vec4<f32>(world.xyz + to_cam / max(length(to_cam), 1e-3) * lift, 1.0);
    }
    var o = finish(world, nw, uv, select(uv, su.uv1, su.packed)); // sr2tex44: uv1 = SR2 TEXCOORD1 when packed
    o.mirror = mirror_of(m);
    o.packed = select(0.0, 1.0, su.packed);
    o.uvd = su.uvd; // chmat86e
    o.skin = 1.0; // light118
    return o;
}

@vertex
fn vs_skinned(
    @location(0) p: vec3<f32>,
    @location(1) n: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) j: vec4<u32>,
    @location(4) w: vec4<f32>,
) -> EOut {
    return skinned_out(p, n, uv, j, w, 0.0);
}

// hair22: head hair shells sit ~2 mm over the scalp (measured, tests/hair22_dump.rs) and dip
// under it in places; lift them toward the camera by mat.tint.a metres so the scalp never
// pokes through (no effect on the silhouette).
@vertex
fn vs_skinned_hair(
    @location(0) p: vec3<f32>,
    @location(1) n: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) j: vec4<u32>,
    @location(4) w: vec4<f32>,
) -> EOut {
    return skinned_out(p, n, uv, j, w, mat.tint.a);
}

// Rigid model vertex (48 bytes): position, normal, uv0, uv1, uv2 (car131c: SR1 car Decal_Map_2 UV set -> uvd).
@vertex
fn vs_model(
    @location(0) p: vec3<f32>,
    @location(1) n: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) uv1: vec2<f32>,
    @location(4) uv2: vec2<f32>,
) -> EOut {
    let world = obj.model * vec4<f32>(p, 1.0);
    let nw = (obj.model * vec4<f32>(n, 0.0)).xyz;
    var o = finish(world, nw, uv, uv1);
    o.uvd = select(vec2<f32>(-8.0), uv2, mat.extra8.w > 0.5 && mat.extra.w > 0.5); // car131c DCL2131 (rigid car draws only)
    o.mirror = mirror_of(obj.model);
    return o;
}

fn entity_normal(i: EOut, front: bool) -> vec3<f32> {
    let len = length(i.normal);
    let n = select(vec3<f32>(0.0, 1.0, 0.0), i.normal / max(len, 1e-6), len > 1e-4);
    let f = front != (i.mirror > 0.5); // render14
    return select(-n, n, f);
}

// Sun highlight (gamma-space light colour), faded with the sun height.
fn sun_spec(n: vec3<f32>, world: vec3<f32>, power: f32) -> vec3<f32> {
    let v = normalize(g.cam.xyz - world);
    let h = normalize(v + g.light_dir.xyz);
    let s = pow(max(dot(n, h), 0.0), power);
    return g.light_col.rgb * s;
}

// cars25: tangent-space normal map on uv0 with a derivative-based cotangent frame
// (same as the world shader's surface_normal; car vertices carry no tangents).
fn car_normal(i: EOut, n: vec3<f32>) -> vec3<f32> {
    let nm = textureSample(etex_n, esamp, i.uv).rg;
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
    let xy = nm * 2.0 - 1.0;
    let z = sqrt(max(1.0 - dot(xy, xy), 0.0));
    let p = normalize(t * inv * xy.x + b * inv * xy.y + n * z);
    let ok = m > 1e-24 && dot(p, n) > 0.05 && mat.extra.x > 0.5;
    return select(n, p, ok);
}

// sr2light60: retail SR2 character normal map (sr2-skin1 / bb-cloth2 / sr2-hair2 PS: N = lerp((0,0,1), map, k)),
// same derivative cotangent frame as car_normal (SR2 vertices carry no tangents here: frame GUESSED).
fn sr2_normal60(i: EOut, n: vec3<f32>) -> vec3<f32> {
    let nm = textureSample(etex_n, esamp, i.uv).rg;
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
    let xy = (nm * 2.0 - 1.0) * clamp(mat.extra4.z, 0.0, 2.0);
    let z = sqrt(max(1.0 - dot(xy, xy), 0.0));
    let p = normalize(t * inv * xy.x + b * inv * xy.y + n * z);
    let ok = m > 1e-24 && dot(p, n) > 0.05 && mat.extra4.z > 0.001;
    return select(n, p, ok);
}

// cars25: what the car paint / chrome reflects (stand-in for retail's car cube map):
// the sky above the horizon, the dark street below, linear.
fn car_env(r: vec3<f32>) -> vec3<f32> {
    let sky = sky_look(sky_gradient(normalize(vec3<f32>(r.x, max(r.y, 0.0), r.z)))) * 0.6;
    let street = pow(max(g.amb_ground.rgb, vec3<f32>(0.0)), vec3<f32>(2.2)) * 0.12;
    return mix(street, sky, smoothstep(-0.12, 0.06, r.y));
}

// Albedo (rgb) and coverage (a) for the current material.
fn material_color(i: EOut) -> vec4<f32> {
    let c = textureSample(etex, esamp, i.uv);
    let c2 = textureSample(etex2, esamp, i.uv);
    let dcl131 = textureSample(etex_s, esamp, i.uvd); // car131c DCL2131 (used below only when extra8.w = 1)
    let decal = textureSample(etex2, esamp, select(i.uv1, clamp(i.uv1, vec2<f32>(0.0), vec2<f32>(1.0)), mat.params.y > 1.5 && mat.params.y < 2.5)); // boat79: decal amount 2 = clamped uv1 // world122: 3 = unclamped, border transparent
    let mode = mat.params.x;
    var albedo = c.rgb * mat.tint.rgb;
    var a = c.a;
    // look24: fract(mode) = 0.25 -> the hair texture is sampled through an sRGB view, so the
    // packed coverage (blue) / strand luminance (red) arrive decoded: re-encode the coverage
    // (raw fuzz 0.1-0.4 became 0.01-0.13 = bald shaved sides / crown holes) and use the
    // (linear) strand luminance as a plain multiply (was 0.4 + 0.8 r = ginger, too bright).
    let look24 = fract(mode) > 0.1;
    if (mode > 0.5 && mode < 1.5) {
        // Channel-packed head hair: blue = coverage, red = strand detail.
        if (look24) {
            albedo = mat.tint.rgb * c.r;
            a = pow(clamp(c.b, 0.0, 1.0), 1.0 / 2.2);
        } else {
            albedo = mat.tint.rgb * (0.4 + 0.8 * c.r);
            a = c.b;
        }
    } else if (mode > 1.5 && mode < 2.5) {
        // Hair cards: opacity texture brightness.
        a = dot(c2.rgb, vec3<f32>(0.333, 0.334, 0.333));
        if (look24) {
            a = pow(clamp(a, 0.0, 1.0), 1.0 / 2.2);
        }
    }
    // sr2tex43: SR2 cloth pattern mask (extra.w = -1): layered colour from the PAT_* mask
    // (decoded B = base/primary = tint, G -> extra2.rgb, R -> extra3.rgb). Layer rule GUESSED.
    let pm = textureSample(etex_p, esamp, i.uv * max(mat.extra2.w, 0.001));
    // sr2tex44: retail bb-cloth2 PS (Codex clothvs43 token listing, VERIFIED): extra.w = -3.
    // pattern Decal_Map_1 on TEXCOORD1 x tiling (extra2.w, extra3.w); P = lerp(lerp(lerp(1, C24, b), C25, g), C26, r);
    // P *= Diffuse_Map (TEXCOORD0); Detail_Map (TEXCOORD0 x extra.yz) OVERLAY with q = 0.5 + c27.w (extra.x) * (DT - 0.5).
    // Retail runs in gamma space: masks/colours/textures re-encoded (pow 1/2.2) and decoded at the end.
    // extra.w = -2: sr2-skin1 PS (VERIFIED): S = D * (C + (1 - C) * (1 + k (G - 1))), G = Pigment_Map (etex_d), k = extra.x.
    let pt44 = vec2<f32>(max(mat.extra2.w, 0.001), select(max(mat.extra2.w, 0.001), mat.extra3.w, mat.extra3.w > 0.0));
    let pm44 = pow(clamp(textureSample(etex_p, esamp, select(i.uv * pt44.x, i.uv1 * pt44, i.packed > 0.5)).rgb, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
    let dt44 = pow(clamp(textureSample(etex_d, esamp, i.uv * max(mat.extra.yz, vec2<f32>(0.001))).rgb, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
    if (mat.extra.w < -4.5) {
        // render55: SR2 sr2-hair2/3 primary gradient (retail PS bytecode): D = hair map red (gamma), smoothstep ramp
        // A (tint) -> B (extra.rgb) at y (extra2.w) -> C (extra2.rgb) at z (extra3.w) -> D (extra3.rgb) at 1, gamma space.
        let ig = vec3<f32>(1.0 / 2.2);
        let dv = pow(clamp(c.r, 0.0, 1.0), 1.0 / 2.2);
        let y = clamp(mat.extra2.w, 0.01, 0.98);
        let z = clamp(mat.extra3.w, y + 0.01, 0.99);
        let ga = pow(max(mat.tint.rgb, vec3<f32>(0.0)), ig);
        let gb = pow(max(mat.extra.rgb, vec3<f32>(0.0)), ig);
        let gc = pow(max(mat.extra2.rgb, vec3<f32>(0.0)), ig);
        let gd = pow(max(mat.extra3.rgb, vec3<f32>(0.0)), ig);
        var col = mix(ga, gb, smoothstep(0.0, y, dv));
        col = select(col, mix(gb, gc, smoothstep(y, z, dv)), dv > y);
        col = select(col, mix(gc, gd, smoothstep(z, 1.0, dv)), dv > z);
        albedo = pow(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2));
    } else if (mat.extra.w < -3.5) {
        // render55: SR2 bb-makeup1 (retail PS bytecode): colour = lerp(c24, c25, mask.r) in gamma space,
        // alpha = mask.g * c28.x (extra.x); tint = c24, extra2.rgb = c25 (decoded), etex = mask (sRGB view -> re-encode).
        let ig = vec3<f32>(1.0 / 2.2);
        // face66: retail Decal_Map_1 uses TEXCOORD1 (i.uv1 = packed SR2 uv1); uv0 put opaque mask texels on the lip corners / inner strips
        let cm = select(c, textureSample(etex, esamp, i.uv1), mat.extra.z > 0.5);
        let mk = pow(clamp(cm.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), ig);
        let col = mix(pow(max(mat.tint.rgb, vec3<f32>(0.0)), ig), pow(max(mat.extra2.rgb, vec3<f32>(0.0)), ig), mk.r);
        albedo = pow(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2));
        a = mk.g * mat.extra.x;
        if (mat.extra.y > 0.5) {
            // render55: bb-tattoo1 (retail PS): multiply M = 1 - k (1 - mask.rgb)(1 - ink) over the skin. As an alpha
            // blend: a = 1 - min(M) (exact for grey ink), colour = skin estimate 0.55 x (M - min M) / a (GUESSED for coloured ink).
            let ink = pow(max(mat.tint.rgb, vec3<f32>(0.0)), ig);
            let m = vec3<f32>(1.0) - mat.extra.x * (vec3<f32>(1.0) - mk) * (vec3<f32>(1.0) - ink);
            let mn = min(m.r, min(m.g, m.b));
            a = 1.0 - mn;
            let tc = 0.55 * (m - vec3<f32>(mn)) / max(a, 1e-3);
            // look71: keep the whole tattoo in the blended pass (hair_blend outputs a / cut): no opaque pure-black core,
            // so ink = skin x (1 - k) like the retail multiply (k = 0.75 -> 25 % skin shows through).
            if (mat.extra.y > 1.5) { a = a * max(mat.params.z, 1e-3) * 0.999; } // look71: extra.y = 2 (sr2_assets tattoo71_blend)
            albedo = pow(clamp(tc, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2));
        }
    } else if (mat.extra.w < -2.5) {
        let ig = vec3<f32>(1.0 / 2.2);
        var p = mix(vec3<f32>(1.0), pow(max(mat.tint.rgb, vec3<f32>(0.0)), ig), pm44.b);
        p = mix(p, pow(max(mat.extra2.rgb, vec3<f32>(0.0)), ig), pm44.g);
        p = mix(p, pow(max(mat.extra3.rgb, vec3<f32>(0.0)), ig), pm44.r);
        p = p * pow(clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), ig);
        let q = vec3<f32>(0.5) + mat.extra.x * (dt44 - vec3<f32>(0.5));
        let lo = 2.0 * p * q;
        let hi = vec3<f32>(1.0) - 2.0 * (vec3<f32>(1.0) - p) * (vec3<f32>(1.0) - q);
        p = select(hi, lo, p < vec3<f32>(0.5));
        // chmat86e: retail order (cloth2_ms ps #0, VERIFIED): Decal_Map_2 BEFORE the detail overlay, Decal_Map_3 after it.
        // Decal_Map_2: P2 = lerp(P, d2.g * lerp(C28, 1, d2.b), d2.r * c27.y); Decal_Map_3: lerp(R, d3.rgb * C29, d3.a * c29.w * c27.z).
        // Both on the packed decal UV set (absent -> skipped); outside 0..1 = no decal (GUESSED clamp/border sampler).
        if (mat.extra7.w > 0.0 || mat.extra6.w > 0.0) {
            let pa = pow(clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), ig);
            var p0 = mix(vec3<f32>(1.0), pow(max(mat.tint.rgb, vec3<f32>(0.0)), ig), pm44.b);
            p0 = mix(p0, pow(max(mat.extra2.rgb, vec3<f32>(0.0)), ig), pm44.g);
            p0 = mix(p0, pow(max(mat.extra3.rgb, vec3<f32>(0.0)), ig), pm44.r);
            p0 = p0 * pa;
            let in2 = all(i.uvd * mat.extra8.xy >= vec2<f32>(0.0)) && all(i.uvd * mat.extra8.xy <= vec2<f32>(1.0)) && i.uvd.x > -7.9;
            let in3 = all(i.uvd * mat.extra8.zw >= vec2<f32>(0.0)) && all(i.uvd * mat.extra8.zw <= vec2<f32>(1.0)) && i.uvd.x > -7.9;
            let d2 = pow(clamp(textureSampleLevel(etex_s, esamp, i.uvd * mat.extra8.xy, 0.0).rgb, vec3<f32>(0.0), vec3<f32>(1.0)), ig);
            let d3s = textureSampleLevel(etex2, esamp, i.uvd * mat.extra8.zw, 0.0);
            let d3 = vec4<f32>(pow(clamp(d3s.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), ig), d3s.a);
            let c28 = mat.extra7.rgb;
            let k2 = select(0.0, d2.r * mat.extra7.w, in2);
            p0 = mix(p0, vec3<f32>(d2.g) * mix(c28, vec3<f32>(1.0), d2.b), k2);
            let lo2 = 2.0 * p0 * q;
            let hi2 = vec3<f32>(1.0) - 2.0 * (vec3<f32>(1.0) - p0) * (vec3<f32>(1.0) - q);
            var r = select(hi2, lo2, p0 < vec3<f32>(0.5));
            let k3 = select(0.0, clamp(d3.a * mat.extra6.w, 0.0, 1.0), in3);
            r = mix(r, d3.rgb * mat.extra6.rgb, k3);
            p = r;
        }
        albedo = pow(clamp(p, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2));
    } else if (mat.extra.w < -1.5) {
        let ig = vec3<f32>(1.0 / 2.2);
        let cg = pow(max(mat.tint.rgb, vec3<f32>(0.0)), ig);
        let gp = vec3<f32>(1.0) + mat.extra.x * (dt44 - vec3<f32>(1.0));
        let dg = pow(clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), ig);
        albedo = pow(clamp(dg * (cg + (vec3<f32>(1.0) - cg) * gp), vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2));
    } else if (mat.extra.w < -0.5) {
        var pc = mat.tint.rgb * pm.b;
        pc = mix(pc, mat.extra2.rgb, pm.g);
        pc = mix(pc, mat.extra3.rgb, pm.r);
        albedo = c.rgb * pc;
    }
    albedo = mix(albedo, albedo * obj.paint.rgb, mat.params.w);
    // world122 (#91/#106): decal amount 3 = props cut from the chunk (props_dyn): uv1 outside 0..1 = no decal, the same
    // transparent-border rule as the static chunk decal layer (shader.wgsl fs_layer tex17 clamp). Wrap tiled the logo / dirt art.
    let out122 = mat.params.y > 2.5 && (any(i.uv1 < vec2<f32>(0.0)) || any(i.uv1 > vec2<f32>(1.0)));
    albedo = mix(albedo, decal.rgb, select(decal.a, 0.0, out122) * min(mat.params.y, 1.0)); // boat79: min (2 = clamped decal)
    // car131c DCL2131 (#170): SR1 car Decal_Map_2 (slot 5c9ff0a8: 2nd cop digit, badge, taxi call number) in etex_s on uv2 (vertex
    // +0x1C, GUESSED), drawn like Decal_Map_1 (alpha over, outside 0..1 transparent = clamp border); extra8.w = 1 set by entity.rs.
    let in131 = all(i.uvd >= vec2<f32>(0.0)) && all(i.uvd <= vec2<f32>(1.0));
    let k131 = select(0.0, dcl131.a, in131 && mat.extra8.w > 0.5 && mat.extra.w > 0.5);
    albedo = mix(albedo, dcl131.rgb, k131);
    return vec4<f32>(albedo, a);
}

// hair22: shaded colour (rgb) + coverage (a) shared by the opaque and the hair blend pass.
fn entity_lit(i: EOut, front: bool) -> vec4<f32> {
    var m = material_color(i);
    let n0 = entity_normal(i, front);
    // cars25: car layers. Samples run for every entity (uniform control flow for the
    // derivatives); the material flags pick the result.
    var n = select(n0, car_normal(i, n0), mat.extra.w > 0.5);
    // sr2light60: SR2 character receiver: normal map + retail specular (per-material power/alpha/colour/mask).
    if (mat.extra4.w > 0.5 && mat.extra4.w < 3.5) { // face117: kind 4 = SR1 skin (below)
        n = sr2_normal60(i, n0);
        rx60 = vec2<f32>(1.0, abs(obj.misc.z)); // light86e: abs (negative = forced receiver, below)
        var smask = vec3<f32>(1.0);
        let kind = mat.extra4.w;
        if (kind < 1.5) {
            // skin: lerp(1, Specular_Map, c25.y); the map arrives sRGB-decoded -> re-encode (GUESSED view)
            let sm = pow(clamp(textureSample(etex_s, esamp, i.uv).rgb, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
            smask = mix(vec3<f32>(1.0), sm, mat.extra5.w);
        } else if (kind > 2.5) {
            // hair: DOS spec channel (swizzled -> green), re-encoded like the coverage (look24)
            smask = vec3<f32>(pow(clamp(textureSample(etex, esamp, i.uv).g, 0.0, 1.0), 1.0 / 2.2));
        }
        spec60 = vec4<f32>(mat.extra5.rgb * mat.extra4.y * smask, max(mat.extra4.x, 1.0) * select(0.0, 1.0, mat.extra4.y > 0.0));
    }
    // face117: SR1 skin (retail pc_head/pc_body _specular + _subsurf maps): Blinn spec scaled by the spec map
    // luminance, subsurface map = colour of the wrapped light past the terminator (shade_sun). Level receiver, no
    // normal map (retail SR1 skin uses flat-normalmap.tgn). Constants GUESSED: extra4 = (power, alpha, wrap, 4).
    if (mat.extra4.w > 3.5 && mat.extra4.w < 4.5) {
        let sm117 = pow(clamp(textureSample(etex_s, esamp, i.uv).rgb, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
        let sl117 = dot(sm117, vec3<f32>(0.333, 0.334, 0.333));
        spec60 = vec4<f32>(mat.extra5.rgb * mat.extra4.y * sl117, select(0.0, max(mat.extra4.x, 1.0), mat.extra4.y > 0.0));
        let ss117 = textureSample(etex_d, esamp, i.uv).rgb;
        if (mat.extra5.w > 0.5) { wrap117 = vec4<f32>(ss117, clamp(mat.extra4.z, 0.0, 1.0)); }
    }
    // light86e: every material of a cutscene actor in the retail Characters list (curtain CURTN, BED props) receives the
    // character light set + Char_Ambient_Color like retail (misc.z = -(slot + 1)), not only skinned SR2-family materials.
    if (obj.misc.z < -0.5 && rx60.x < 0.5) { rx60 = vec2<f32>(1.0, -obj.misc.z); }
    let dmask = textureSample(etex_d, esamp, i.uv).r;
    let dpat = textureSample(etex_p, esamp, i.uv * 3.0);
    let smask = textureSample(etex_s, esamp, i.uv).rgb;
    var dirt = select(0.0, clamp(dmask * mat.extra.y, 0.0, 1.0), mat.extra.w > -0.5); // sr2tex44: not for SR2 cloth/skin
    let retail = mat.extra3.w > 0.5 && mat.extra.w > -0.5; // sr2tex44: extra3.w = pattern tiling v on SR2 cloth
    if (retail) {
        // look26: Dirt_Reveal_Map is a threshold map: Dirt_Reveal_Brightness (0 = clean
        // car, 1 = filthy) reveals the darkest mask areas (wheel arches, sills) first,
        // Dirt_Reveal_Contrast sharpens the edge; the revealed area shows the dirt map.
        dirt = clamp((mat.extra.y - dmask) * (1.0 + 2.0 * mat.extra3.y), 0.0, 1.0) * select(0.0, 1.0, mat.extra.y > 0.001);
        m = vec4<f32>(mix(m.rgb, m.rgb * dpat.rgb * 1.1, dirt * 0.7), m.a);
    } else {
        m = vec4<f32>(mix(m.rgb, m.rgb * dpat.rgb * 0.8, dirt), m.a);
    }
    skin118 = i.skin > 0.5 || (obj.misc.w < -0.5 && obj.misc.w > -1.5); // light118; cine120 charlit120: held rigid props lit like their character
    if (obj.misc.w < -2.5) { si64 = -obj.misc.w - 3.0; } // int160 BOWL160: self-lit rigid model (selflit_paint160)
    var rgb = shade_shadow(m.rgb, n, i.world); // world2
    // render14: debug views (STILWATER_ENT_DEBUG).
    let dbg = g.display.z;
    if (dbg > 0.5) {
        var d = n * 0.5 + 0.5;
        if (dbg > 1.5 && dbg < 2.5) { d = m.rgb; }
        if (dbg > 2.5 && dbg < 3.5) { d = vec3<f32>(select(0.0, 1.0, front), i.mirror, 0.0); }
        if (dbg > 3.5 && dbg < 4.5) { d = vec3<f32>(max(dot(n, g.light_dir.xyz), 0.0)); }
        if (dbg > 4.5 && dbg < 5.5) { d = mat.tint.rgb; }
        if (dbg > 5.5 && dbg < 6.5) { d = textureSample(etex, esamp, i.uv).rgb; }
        if (dbg > 6.5 && dbg < 7.5) { d = vec3<f32>(fract(i.uv), mat.params.w + mat.params.y); }
        if (dbg > 7.5) { d = obj.paint.rgb; }
        return vec4<f32>(d, 1.0);
    }
    // Glossy paint: a sun highlight on top (faded by fog like the surface).
    if (g.local_count.w > 0.5 && (mat.params.w > 0.5 || (retail && mat.extra.w > 0.5 && mat.extra.w < 1.5))) { // look26: + unpainted paint-family trims
        // render21: clear-coat car paint: fresnel-weighted sky/street reflection
        // (sky_gradient stands in for retail's env map) + tight sun glint.
        let v = normalize(g.cam.xyz - i.world);
        let ndv = clamp(dot(n, v), 0.0, 1.0);
        let fr = 0.05 + 0.95 * pow(1.0 - ndv, 5.0);
        let r = reflect(-v, n);
        // city env is darker than the open sky (retail car cube map): 0.6
        let sky = sky_look(sky_gradient(normalize(vec3<f32>(r.x, max(r.y, 0.0), r.z)))) * 0.6;
        // below the horizon the paint mirrors the dark street, lit by the ambient.
        let street = pow(max(g.amb_ground.rgb, vec3<f32>(0.0)), vec3<f32>(2.2)) * 0.12;
        let env = mix(street, sky, smoothstep(-0.12, 0.06, r.y));
        let sh = shadow_factor(i.world, n);
        let glint = pow(max(dot(r, g.light_dir.xyz), 0.0), 400.0) * 6.0 * sh;
        let fog = 1.0 - fog_amount(i.world);
        // cars25: retail paint reads clearly glossy even face-on; dirt kills the gloss.
        let base_r = select(0.0, 0.10, mat.extra.w > 0.5);
        let gloss = select(1.0, 1.0 - 0.8 * dirt, mat.extra.w > 0.5);
        // carlook118 (#28): in the SR1 world (g.char118c.w = SR1 TOD + STILWATER_CARLOOK118) SR2 paint (extra3.z = 1) skips the
        // PAINT73 additive branch and takes the SR1 look26 composition below, with its constants remapped the way sr2tex45's
        // carpaint45_consts maps them for look26 (opacity = mean(face c27.x, grazing c26.w), no Fresnel darkening, c27.w spec).
        let sr1car118 = mat.extra3.z > 0.5 && g.char118c.w > 0.5;
        if (retail && mat.extra3.z > 0.5 && !sr1car118) {
            // car73 PAINT73: SR2 sr2-carpaint1_s PS (retail bytecode): out = albedo * light + Reflection_Map * lerp(face c27.x,
            // grazing c26.w, (1 - N.V)^2.8) - additive, full strength. Our env stands in for the retail LDR city cube (x0.55 GUESSED).
            let fr2 = pow(1.0 - ndv, 2.8);
            let k2 = clamp(mix(mat.extra2.x, mat.extra2.y, fr2), 0.0, 2.0);
            let env_s = env * mix(0.45, 1.0, sh);
            rgb += display_raw(env_s) * k2 * 0.55 * fog * gloss;
            let sg = pow(max(dot(r, g.light_dir.xyz), 0.0), max(mat.extra3.x * 4.0, 8.0)) * mat.extra2.w * 1.5 * sh;
            rgb += pow(max(g.light_col.rgb, vec3<f32>(0.0)), vec3<f32>(2.2)) * sg * fog * gloss;
        } else if (retail) {
            // look26: retail per-material reflection: Reflection_Map_Opacity x fresnel falloff
            // (brightness = face-on share, contrast = falloff exponent); sun highlight from
            // Specular_Power / Specular_Alpha. Trims with opacity 0 stay matte (black rubber).
            // Fresnel_Falloff (brightness, contrast): paint darkens toward Fresnel_Color (~black
            // in most records) at grazing angles; Reflection_Falloff (1.2 / 0.9 in every record).
            var x2 = mat.extra2; // carlook118: SR2 paint constants -> look26 slots
            // spec: retail sr2-carpaint1_s ps#1 strength = saturate(c27.w + flecks) (VERIFIED bytecode 'mad r0.w_sat ... c27.w'),
            // x pow(N.H, c27.z) x Specular_Color c28 (taken as white, GUESSED); /1.5 undoes look26's SR1 x1.5 below.
            if (sr1car118) { x2 = vec4<f32>(clamp(0.5 * (mat.extra2.x + mat.extra2.y), 0.0, 1.0), 0.0, 1.0, clamp(mat.extra2.w, 0.0, 1.0) / 1.5); }
            let edge = clamp(x2.y * pow(1.0 - ndv, max(x2.z, 0.5)), 0.0, 1.0);
            rgb = rgb * (1.0 - 0.6 * edge);
            // s27: user 'weird glow on cars': the lavender sky mixed in up to 85 %, unshadowed, so
            // cars read white-lavender and self-lit. Lower cap + fresnel-weighted + dimmed in shadow.
            let ff = clamp(0.15 + 0.85 * pow(1.0 - ndv, 2.0), 0.0, 1.0);
            let k = clamp(x2.x * 0.9 * ff, 0.0, 0.45); // carlook118: x2
            let env_s = env * mix(0.45, 1.0, sh);
            rgb = mix(rgb, display_raw(env_s), k * fog * gloss);
            let sg = pow(max(dot(r, g.light_dir.xyz), 0.0), max(mat.extra3.x * 4.0, 8.0)) * x2.w * 1.5 * sh; // carlook118: x2.w
            rgb += pow(max(g.light_col.rgb, vec3<f32>(0.0)), vec3<f32>(2.2)) * sg * fog * gloss;
        } else {
        rgb = mix(rgb, display_raw(env), (base_r + (1.0 - base_r) * fr) * 0.85 * fog * gloss);
        rgb += pow(max(g.light_col.rgb, vec3<f32>(0.0)), vec3<f32>(2.2)) * glint * fog * gloss;
        }
    } else if (g.local_count.w > 0.5 && mat.extra.w > 1.5) {
        // cars25: trim / wheels / lights: spec-mapped parts (chrome hubcaps, grilles) mirror
        // the environment by their spec mask; plain trim gets a soft sun highlight.
        let v = normalize(g.cam.xyz - i.world);
        let ndv = clamp(dot(n, v), 0.0, 1.0);
        let r = reflect(-v, n);
        let s = select(0.12, dot(smask, vec3<f32>(0.333, 0.334, 0.333)), mat.extra.z > 0.5) * (1.0 - dirt);
        let fr = 0.25 + 0.75 * pow(1.0 - ndv, 5.0);
        let fog = 1.0 - fog_amount(i.world);
        let sh = shadow_factor(i.world, n);
        rgb = mix(rgb, display_raw(car_env(r)), clamp(s * fr, 0.0, 1.0) * fog);
        let glint = pow(max(dot(r, g.light_dir.xyz), 0.0), 120.0) * 3.0 * sh * s;
        rgb += pow(max(g.light_col.rgb, vec3<f32>(0.0)), vec3<f32>(2.2)) * glint * fog;
    } else {
        let spec = sun_spec(n, i.world, 48.0) * obj.misc.x * mat.params.w;
        rgb += pow(max(spec, vec3<f32>(0.0)), vec3<f32>(2.2)) * (1.0 - fog_amount(i.world));
    }
    rgb = mix(rgb, rgb * vec3<f32>(0.11, 0.10, 0.09), max(obj.misc.w, 0.0)); // cine120: misc.w -1 = charlit120; wreck80: charred wreck (Object.misc.w)
    return vec4<f32>(rgb, m.a);
}

// peds38: screen-door fade (4x4 Bayer) for instances with obj.paint.a < 1 (retail 1 s despawn fade of a visible ped).
fn fade_dither(px: vec2<f32>) {
    if (obj.paint.a < 0.999) {
        let x = u32(px.x) & 3u;
        let y = u32(px.y) & 3u;
        var b = array<f32, 16>(0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0);
        if ((b[y * 4u + x] + 0.5) / 16.0 >= obj.paint.a) {
            discard;
        }
    }
}

@fragment
fn fs_entity(i: EOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    fade_dither(i.pos.xy);
    let c = entity_lit(i, front);
    if (c.a < mat.params.z) {
        discard;
    }
    // play145 GLOW145 (#242): pickup glow = flat tint added to the item mesh in gamma space (retail bb-weaponglow pass)
    if (obj.misc.w < -1.5 && obj.misc.w > -2.5) { // int160: -3.. = BOWL160 self-lit, not the glow
        let lit = pow(clamp(c.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2)) + obj.paint.rgb * (1.0 - fog_amount(i.world));
        return vec4<f32>(pow(min(lit, vec3<f32>(1.0)), vec3<f32>(2.2)), 1.0);
    }
    return vec4<f32>(c.rgb, 1.0);
}

// hair22: hair coverage below the opaque cut-off, alpha blended after the opaque pass
// (soft hairline / shaved-side fuzz instead of alpha-test patches). Alpha is remapped
// so it reaches 1 at the cut-off (no seam against the opaque core).
@fragment
fn fs_entity_hair(i: EOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    fade_dither(i.pos.xy);
    let c = entity_lit(i, front);
    let cut = max(mat.params.z, 1e-3);
    if (c.a >= cut || c.a < 0.01) {
        discard;
    }
    return vec4<f32>(c.rgb, clamp(c.a / cut, 0.0, 1.0));
}

// Car windows and mirrors: dark tinted glass reflecting the sky, blended.
@fragment
fn fs_entity_glass(i: EOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let n = entity_normal(i, front);
    let v = normalize(g.cam.xyz - i.world);
    let ndv = clamp(dot(n, v), 0.0, 1.0);
    let fresnel = 0.06 + 0.94 * pow(1.0 - ndv, 5.0);
    var r = reflect(-v, n);
    r = normalize(vec3<f32>(r.x, max(r.y, 0.02), r.z));
    let base = shade(vec3<f32>(0.05, 0.065, 0.08), n, i.world);
    let spec = pow(max(sun_spec(n, i.world, 200.0), vec3<f32>(0.0)), vec3<f32>(2.2)) * 2.0;
    if (mat.extra.w > 3.5 && mat.extra3.w > 3.5) {
        // rend151 LENS151 (#277 Gat's sunglasses = flat lavender rectangle + hard white stripe): retail env-glass shader
        // 0xfcae7df7 (glass colour extra3.rgb + reflection amount extra2.x, VERIFIED cmesh constants; its env cube
        // NClubCube is not loaded). The old generic branch faced an inward normal (fresnel 1 = full open sky, alpha 0.95)
        // and clamped the reflection at the horizon (white stripe) - cause GUESSED. Here: two-sided normal, dark tinted lens,
        // soft env (street below, sky above, wide blend), fresnel-weighted, soft sun highlight. Weights GUESSED (Enhanced).
        let vn = dot(n, v);
        let n2 = select(-n, n, vn >= 0.0);
        let ndv2 = clamp(abs(vn), 0.0, 1.0);
        let r2 = reflect(-v, n2);
        let sh = shadow_factor(i.world, n2);
        let sky = sky_look(sky_gradient(normalize(vec3<f32>(r2.x, max(r2.y, 0.05), r2.z)))) * 0.55;
        let street = pow(max(g.amb_ground.rgb, vec3<f32>(0.0)), vec3<f32>(2.2)) * 0.15;
        let env = mix(street, sky, smoothstep(-0.4, 0.45, r2.y)) * mix(0.55, 1.0, sh);
        let fr = 0.2 + 0.8 * pow(1.0 - ndv2, 3.0);
        let refl = env * clamp(mat.extra2.x, 0.0, 1.0) * fr;
        let tintc = pow(max(mat.extra3.rgb, vec3<f32>(0.0)), vec3<f32>(2.2));
        let col = shade(tintc, n2, i.world) * 0.7;
        let hl = pow(max(sun_spec(n2, i.world, 48.0), vec3<f32>(0.0)), vec3<f32>(2.2)) * 0.6 * sh;
        var o = col + refl + hl;
        o = apply_fog(o, i.world);
        if (g.local_count.w > 0.5) { o = display_transfer(o); }
        return vec4<f32>(o, 0.9);
    }
    if (mat.extra.w > 3.5 && mat.extra3.w > 0.5) {
        // sr2tex47: SR2 bb-glass3 (retail PS bytecode): reflection * lerp(face c25.z, grazing c25.w, (1-N.V)^0.7),
        // alpha = lerp(base opacity c25.x, 1, luminance(reflection + spec)) -> clear where the reflection is dark;
        // glass colour c24 (gamma) lit, weighted by that alpha. Blending ALPHA_BLENDING -> rgb divided by alpha
        // so the reflection adds like retail's premultiplied output (mapping GUESSED).
        let k = mix(mat.extra2.x, mat.extra2.y, pow(1.0 - ndv, 0.7));
        // no SR2 env cube: sky above the horizon, dim street (sky * 0.25, GUESSED) below it - side windows mostly see the street
        let r0 = reflect(-v, n);
        // retail Reflection_Map is an LDR city cube (dimmer than our open sky): sky * 0.45 (GUESSED, A/B tex16_5353: x1.0 = opaque blue windows)
        var env = mix(sky_look(sky_gradient(normalize(vec3<f32>(r0.x, 0.02, r0.z)))) * 0.2, sky_look(sky_gradient(r)) * 0.45, smoothstep(-0.05, 0.35, r0.y));
        var refl = env * k;
        var add = refl + spec;
        if (mat.extra3.w > 1.5 && g.char118c.w > 0.5) {
            // world119 GLASS119 (#43 milky windows): in the SR1 world the open-sky stand-in for retail's LDR city cube washed
            // shaded side windows lavender-white (alpha = luminance -> most of the pane became sky). Same treatment as
            // carlook118 paint: car_env (dark street below the horizon), dimmed in shadow, fresnel-weighted, capped 0.45;
            // sun spec only where the sun reaches. Numbers GUESSED (look26/carlook118 caps); SR2 map unchanged.
            let sh = shadow_factor(i.world, n);
            env = car_env(r0) * mix(0.45, 1.0, sh);
            let kk = clamp(k * (0.15 + 0.85 * pow(1.0 - ndv, 2.0)), 0.0, 0.45);
            // rend150 GLASS150 (#204 'windscreens a bright lavender-white sheen'): our car_env is the bright open sky, retail reflects an
            // LDR city cube -> reflection x 0.35 (GUESSED by eye), flag car_spec.w = 3.
            refl = env * kk * select(1.0, 0.35, mat.extra3.w > 2.5);
            add = refl + spec * sh;
        }
        let a = clamp(mix(mat.extra2.z, 1.0, clamp(max(dot(add, vec3<f32>(0.3, 0.59, 0.11)), max(add.r, max(add.g, add.b)) * 0.8), 0.0, 1.0)), 0.04, 1.0); // max term: keep add/a <= ~1.25 (unorm target)
        let col = shade(pow(max(mat.extra3.rgb, vec3<f32>(0.0)), vec3<f32>(2.2)), n, i.world);
        var o = (col * a * (1.0 - k * 0.5) + add) / a;
        o = apply_fog(o, i.world);
        if (g.local_count.w > 0.5) { o = display_transfer(o); }
        return vec4<f32>(o, a);
    }
    var rgb = mix(base, sky_look(sky_gradient(r)) * 0.8, fresnel) + spec; // render21: sky_look
    rgb = apply_fog(rgb, i.world);
    if (g.local_count.w > 0.5) { rgb = display_transfer(rgb); } // render21: same grade as the opaque pass
    return vec4<f32>(rgb, mix(0.55, 0.95, fresnel));
}

// world2: sun shadow depth passes (same transforms as the colour path).
@vertex
fn vs_shadow_skinned(
    @location(0) p: vec3<f32>,
    @location(1) _n: vec3<f32>,
    @location(2) _uv: vec2<f32>,
    @location(3) j0: vec4<u32>,
    @location(4) w0: vec4<f32>,
) -> @builtin(position) vec4<f32> {
    let su = skin_unpack(j0, w0); // sr2tex44
    let w = su.w;
    let jc = min(su.j, vec4<u32>(63u));
    let skin = pal.bones[jc.x] * w.x + pal.bones[jc.y] * w.y + pal.bones[jc.z] * w.z + pal.bones[jc.w] * w.w;
    return shadow_cascade * obj.model * skin * vec4<f32>(p, 1.0);
}

@vertex
fn vs_shadow_model(
    @location(0) p: vec3<f32>,
    @location(1) _n: vec3<f32>,
    @location(2) _uv: vec2<f32>,
    @location(3) _uv1: vec2<f32>,
) -> @builtin(position) vec4<f32> {
    return shadow_cascade * obj.model * vec4<f32>(p, 1.0);
}
