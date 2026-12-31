// SPDX-License-Identifier: Apache-2.0
// Particle cards (muzzle flashes, impact sparks/dust, blood, tracers),
// appended to common.wgsl (globals, fog, lighting). One instance = one card:
// camera-facing billboards, or beams stretched along an axis and turned
// towards the camera. Reverse-Z depth test, no depth writes.

@group(1) @binding(0) var ptex: texture_2d<f32>;
@group(1) @binding(1) var psamp: sampler;

struct PIn {
    // xyz centre (billboard) or start (beam), w half size / half width
    @location(0) pos_size: vec4<f32>,
    // xyz beam axis (start -> end; zero = billboard), w rotation (radians)
    @location(1) axis_rot: vec4<f32>,
    // linear rgb multiplier, alpha
    @location(2) colour: vec4<f32>,
    // texture sub-rectangle u0 v0 u1 v1
    @location(3) uv: vec4<f32>,
    // x: 1 = multiply by a soft round mask, y: 1 = lit (alpha cards),
    // z: 1 = swap texture u/v (u along a beam), w: 1 = beam with a fixed world across (marker33)
    @location(4) params: vec4<f32>,
};

struct POut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) colour: vec4<f32>,
    @location(2) card: vec2<f32>,
    @location(3) world: vec3<f32>,
    @location(4) params: vec4<f32>,
};

// Triangle strip corners: (-1,-1) (1,-1) (-1,1) (1,1).
fn corner(vi: u32) -> vec2<f32> {
    return vec2<f32>(f32(vi & 1u) * 2.0 - 1.0, f32((vi >> 1u) & 1u) * 2.0 - 1.0);
}

@vertex
fn vs_particle(@builtin(vertex_index) vi: u32, p: PIn) -> POut {
    let c = corner(vi);
    let base = p.pos_size.xyz;
    let size = p.pos_size.w;
    let axis = p.axis_rot.xyz;
    var to_eye = g.cam.xyz - base;
    to_eye = to_eye / max(length(to_eye), 1e-4);
    var world: vec3<f32>;
    if (dot(axis, axis) > 1e-8) {
        // Beam: across = perpendicular to the axis and the view direction.
        let mid = base + axis * 0.5;
        var e = g.cam.xyz - mid;
        e = e / max(length(e), 1e-4);
        var across = cross(axis, e);
        let l = length(across);
        across = select(vec3<f32>(1.0, 0.0, 0.0), across / max(l, 1e-6), l > 1e-6);
        // marker33: params.w = 1: fixed world across direction (yaw in axis_rot.w).
        if (p.params.w > 0.5) {
            across = vec3<f32>(cos(p.axis_rot.w), 0.0, sin(p.axis_rot.w));
        }
        world = base + axis * (c.y * 0.5 + 0.5) + across * (c.x * size);
        // look67: triangle mode (axis_rot.w = TRI67 sentinel): corners p0, p0 + uv.xyz, p0 + axis (4th degenerate)
        if (p.params.w > 0.5 && p.axis_rot.w > 9000.0) {
            let a = c.y * 0.5 + 0.5;
            let b = (c.x * 0.5 + 0.5) * (1.0 - a);
            world = base + axis * a + p.uv.xyz * b;
        }
    } else {
        var right = cross(vec3<f32>(0.0, 1.0, 0.0), to_eye);
        let l = length(right);
        right = select(vec3<f32>(1.0, 0.0, 0.0), right / max(l, 1e-6), l > 1e-6);
        let up = cross(to_eye, right);
        let s = sin(p.axis_rot.w);
        let co = cos(p.axis_rot.w);
        let r = vec2<f32>(c.x * co - c.y * s, c.x * s + c.y * co);
        world = base + (right * r.x + up * r.y) * size;
    }
    var o: POut;
    o.pos = g.view_proj * vec4<f32>(world, 1.0);
    let t0 = c * 0.5 + vec2<f32>(0.5, 0.5);
    // params.z: swap the texture axes (u runs along a beam).
    let t = select(t0, t0.yx, p.params.z > 0.5);
    o.uv = vec2<f32>(mix(p.uv.x, p.uv.z, t.x), mix(p.uv.w, p.uv.y, t.y));
    if (p.params.w > 0.5 && p.axis_rot.w > 9000.0) { o.uv = vec2<f32>(0.5, 0.5); } // look67: triangle = flat colour
    o.colour = p.colour;
    o.card = c;
    o.world = world;
    o.params = p.params;
    return o;
}

fn card_texel(i: POut) -> vec4<f32> {
    var t = textureSample(ptex, psamp, i.uv) * i.colour;
    // Soft round mask (procedural puffs and the edges of square textures).
    let m = 1.0 - smoothstep(0.35, 1.0, length(i.card));
    t.a = t.a * select(1.0, m, i.params.x > 0.5);
    return t;
}

@fragment
fn fs_particle_alpha(i: POut) -> @location(0) vec4<f32> {
    let t = card_texel(i);
    if (t.a <= 0.002) {
        discard;
    }
    // Lit like a surface facing up-ish (hemispheric ambient + some sun).
    let lg = (g.amb_sky.rgb + g.light_col.rgb * 0.45) * g.light_col.w;
    let light = pow(max(lg, vec3<f32>(0.0)), vec3<f32>(2.2));
    let rgb = select(t.rgb, t.rgb * light, i.params.y > 0.5);
    return vec4<f32>(apply_fog(rgb, i.world), t.a);
}

@fragment
fn fs_particle_add(i: POut) -> @location(0) vec4<f32> {
    let t = card_texel(i);
    let k = t.a * (1.0 - fog_amount(i.world));
    if (k <= 0.002) {
        discard;
    }
    return vec4<f32>(t.rgb * k, 0.0);
}
