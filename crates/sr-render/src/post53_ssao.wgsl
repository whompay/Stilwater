// SPDX-License-Identifier: Apache-2.0
// look53: screen-space ambient occlusion (STILWATER_SSAO53 / PostSettings::ssao) from the
// scene depth (reverse-Z, MSAA sample 0). Half resolution, 12 cosine-weighted hemisphere
// samples around the depth-derived normal, range-checked; blurred + applied in post53.wgsl.
// DEPTH_T is replaced at load time (texture_depth_multisampled_2d / texture_depth_2d).

struct SU {
    vp: mat4x4<f32>,
    ivp: mat4x4<f32>,
    // x radius (m), y strength, z max distance (m), w samples (fx64; 0 = 12)
    p: vec4<f32>,
    cam: vec4<f32>,
};

@group(0) @binding(0) var depth: DEPTH_T;
@group(0) @binding(1) var<uniform> su: SU;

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

fn dims() -> vec2<i32> {
    return vec2<i32>(textureDimensions(depth));
}

fn depth_at(px: vec2<i32>) -> f32 {
    return textureLoad(depth, clamp(px, vec2<i32>(0), dims() - vec2<i32>(1)), 0);
}

fn world_at(uv: vec2<f32>, d: f32) -> vec3<f32> {
    let h = su.ivp * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, d, 1.0);
    return h.xyz / h.w;
}

fn world_px(px: vec2<i32>) -> vec3<f32> {
    let uv = (vec2<f32>(px) + vec2<f32>(0.5)) / vec2<f32>(dims());
    return world_at(uv, depth_at(px));
}

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

@fragment
fn fs_ssao(i: VO) -> @location(0) vec4<f32> {
    let fd = vec2<f32>(dims());
    let px = vec2<i32>(i.uv * fd);
    let d = depth_at(px);
    if (d <= 0.0) {
        return vec4<f32>(1.0); // sky / far plane
    }
    let p = world_px(px);
    let cam = su.cam.xyz;
    let dist = length(p - cam);
    if (dist > su.p.z) {
        return vec4<f32>(1.0);
    }
    // Normal from the neighbour with the smaller step (keeps silhouettes clean).
    let x1 = world_px(px + vec2<i32>(1, 0));
    let x0 = world_px(px - vec2<i32>(1, 0));
    let y1 = world_px(px + vec2<i32>(0, 1));
    let y0 = world_px(px - vec2<i32>(0, 1));
    let dx = select(x1 - p, p - x0, length(p - x0) < length(x1 - p));
    let dy = select(y1 - p, p - y0, length(p - y0) < length(y1 - p));
    var n = cross(dx, dy);
    if (dot(n, n) < 1e-12) {
        return vec4<f32>(1.0);
    }
    n = normalize(n);
    if (dot(n, cam - p) < 0.0) {
        n = -n;
    }
    let up = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(n.y) > 0.9);
    let t0 = normalize(cross(up, n));
    let b0 = cross(n, t0);
    let a = hash12(i.pos.xy) * 6.2831853;
    let t = t0 * cos(a) + b0 * sin(a);
    let b = cross(n, t);
    let r = su.p.x * clamp(dist / 12.0, 0.6, 2.5); // wider at distance (stable on screen)
    var occ = 0.0;
    let ns = select(12u, u32(su.p.w + 0.5), su.p.w > 0.5); // fx64: samples per quality level (0 = 12, look53)
    let nf = f32(ns);
    for (var k = 0u; k < ns; k++) {
        let fk = (f32(k) + 0.5) / nf;
        let phi = f32(k) * 2.3999632;
        let rr = sqrt(fk);
        let h = vec3<f32>(rr * cos(phi), rr * sin(phi), sqrt(max(1.0 - fk, 0.0)));
        let s = p + (t * h.x + b * h.y + n * h.z) * r * mix(0.2, 1.0, fk * fk);
        let clip = su.vp * vec4<f32>(s, 1.0);
        if (clip.w <= 0.01) {
            continue;
        }
        let ndc = clip.xy / clip.w;
        let suv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if (any(suv < vec2<f32>(0.0)) || any(suv > vec2<f32>(1.0))) {
            continue;
        }
        let sd = depth_at(vec2<i32>(suv * fd));
        if (sd <= 0.0) {
            continue;
        }
        let q = world_at(suv, sd);
        let dq = length(q - cam);
        let ds = length(s - cam);
        if (dq < ds - 0.03 * r) {
            occ += smoothstep(0.0, 1.0, r / max(length(q - p), 1e-3) * 0.5);
        }
    }
    var ao = clamp(1.0 - occ / nf * su.p.y, 0.0, 1.0);
    ao = mix(ao, 1.0, smoothstep(su.p.z * 0.6, su.p.z, dist));
    return vec4<f32>(ao, ao, ao, 1.0);
}
