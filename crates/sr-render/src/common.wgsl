// SPDX-License-Identifier: Apache-2.0
// Shared by the world and entity shaders: globals (camera, time of day,
// fog), noise, sky gradient, fog and the lighting model.
// Lit surfaces: albedo * (hemispheric ambient + sun/moon * N.L + fill * N.F),
// light summed in gamma space (like the original hardware) and converted to
// linear with pow 2.2; exponential height fog that fades into the sky horizon.

struct Globals {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    // xyz camera position, w time in seconds
    cam: vec4<f32>,
    // xyz towards the directional light, w normal map strength
    light_dir: vec4<f32>,
    // rgb light colour (gamma space), w exposure
    light_col: vec4<f32>,
    // xyz towards the fill light, w alpha-test threshold
    fill_dir: vec4<f32>,
    fill_col: vec4<f32>,
    // hemispheric ambient (gamma space): up-facing / down-facing
    amb_sky: vec4<f32>,
    amb_ground: vec4<f32>,
    // xyz towards the visible sun, w glow power
    sun_dir: vec4<f32>,
    // rgb sun colour (linear), w glow strength
    sun_col: vec4<f32>,
    // rgb sun glow colour (linear), w stars amount
    sun_glow: vec4<f32>,
    // sky gradient, horizon (sky0) to zenith (sky3), linear
    sky0: vec4<f32>,
    sky1: vec4<f32>,
    sky2: vec4<f32>,
    sky3: vec4<f32>,
    // Retail skydome blend palette (the secondary sunset/dusk ramp).
    skyb0: vec4<f32>,
    skyb1: vec4<f32>,
    skyb2: vec4<f32>,
    skyb3: vec4<f32>,
    // x/y = Sky_Noise_1 / Sky_Noise_2 from time_of_day.xtbl.
    sky_noise: vec4<f32>,
    // rgb haze colour (linear), w haze band height as sin(elevation)
    haze: vec4<f32>,
    // x fog start, y fog end (fully fogged), z density per metre, w height falloff per metre
    fog: vec4<f32>,
    // x fog base height, y time-of-day fog strength
    fog2: vec4<f32>,
    cloud: vec4<f32>,
    cloud_sun: vec4<f32>,
    cloud_new: vec4<f32>,
    cloud2: vec4<f32>,
    cloud_new2: vec4<f32>,
    // look: rgb table Fog_Color (linear), w its share in the fog colour
    fog_col: vec4<f32>,
    // s7-options: normalized brightness and gamma sliders
    display: vec4<f32>,
    // s11-lights (cutscene11): bounded transient local-light arrays.
    local_pos: array<vec4<f32>, 48>,
    local_col: array<vec4<f32>, 48>,
    local_count: vec4<f32>,
    // night38: spot cones (xyz dir, w cos outer; zero dir = omni) + (x cos inner, y atten start)
    local_spot: array<vec4<f32>, 48>,
    local_spot2: array<vec4<f32>, 48>,
    // look53: x = 1 HDR lighting (skip the shoulder; post53 tonemaps)
    post: vec4<f32>,
    // sky84: SR2 retail fog (x start, y mid, z end m, w on) + (rgb mid colour, w mid strength); end = fog_col.rgb / fog2.y
    sky84a: vec4<f32>,
    sky84b: vec4<f32>,
    sky84c: vec4<f32>,
    // world86e: retail SR2 half-Lambert sun: rgb Level_Ambient (gamma), w = 1 + Shadow_Hardness (0 = old model)
    world86: vec4<f32>,
    // light118: SR1 retail Char_Ambient (time_of_day.xtbl, gamma): char118a = Light rgb + w on (0 = old hemi ambient),
    // char118b = Mid rgb + w ambient scale, char118c = Dark rgb.
    char118a: vec4<f32>,
    char118b: vec4<f32>,
    char118c: vec4<f32>,
    // night169: x = scale of the TOD ambient + sun/moon + fill terms (1 = off)
    night169: vec4<f32>,
};
@group(0) @binding(0) var<uniform> g: Globals;

// sr2light60: receiver of the current fragment (set by entity.wgsl for SR2 character materials, default = level):
// x 1 = SR2 character, y = actor slot + 1 (0 = no slot). Local lights with local_spot2.z = group (bit 1 level,
// bit 2 character, 0 = untagged = everyone) and local_spot2.w = per-actor exclusion bits.
var<private> rx60: vec2<f32> = vec2<f32>(0.0, 0.0);
// sr2light60: specular of the current fragment: rgb = spec colour x alpha x mask (gamma), w = Blinn power (0 = off).
var<private> spec60: vec4<f32> = vec4<f32>(0.0, 0.0, 0.0, 0.0);
// face117: SR1 skin subsurface of the current fragment: rgb = subsurface map colour (linear), w = wrap (0 = off).
var<private> wrap117: vec4<f32> = vec4<f32>(0.0, 0.0, 0.0, 0.0);
// sr1look64: TREE64 - current fragment is a tree leaf card (shader.wgsl surface_normal, length-2 normal).
var<private> leaf64: bool = false;
// light118: current fragment is a skinned character (set by entity.wgsl).
var<private> skin118: bool = false;
// sr1look64: SELF64 - retail Self_Illumination of the current fragment (0 = lit normally).
var<private> si64: f32 = 0.0;

// sr2light60: does local light i reach the current receiver?
fn light_reaches60(i: u32) -> bool {
    let grp = u32(g.local_spot2[i].z + 0.5);
    if (grp == 0u) { return true; }
    if ((grp & 4u) != 0u) { return skin118; } // cam143: retail LightCharacter 1 / LightLevel 0 on SR1 characters (store light sets)
    let ch = rx60.x > 0.5;
    if (ch && (grp & 2u) == 0u) { return false; }
    if (!ch && (grp & 1u) == 0u) { return false; }
    if (ch && rx60.y > 0.5) {
        let ex = u32(g.local_spot2[i].w + 0.5);
        let slot = u32(rx60.y + 0.5) - 1u;
        if (slot < 24u && ((ex >> slot) & 1u) != 0u) { return false; }
    }
    return true;
}

// ---------------------------------------------------------------- noise

fn hash2(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(0.1031, 0.1030));
    let r = q + dot(q, q.yx + 33.33);
    return fract((r.x + r.y) * r.x);
}

fn vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash2(i);
    let b = hash2(i + vec2<f32>(1.0, 0.0));
    let c = hash2(i + vec2<f32>(0.0, 1.0));
    let d = hash2(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn fbm(p: vec2<f32>) -> f32 {
    var s = 0.0;
    var a = 0.5;
    var q = p;
    for (var k = 0; k < 5; k++) {
        s += a * vnoise(q);
        q = q * 2.03 + vec2<f32>(17.1, 9.2);
        a *= 0.5;
    }
    return s;
}

// ---------------------------------------------------------------- sky + fog

// Sky colour in direction `dir` (normalised), without sun disc or clouds.
fn sky_gradient(dir: vec3<f32>) -> vec3<f32> {
    let e = clamp(dir.y, 0.0, 1.0);
    let t = sqrt(e);
    let c01 = mix(g.sky0.rgb, g.sky1.rgb, clamp(t * 3.0, 0.0, 1.0));
    let c12 = mix(g.sky1.rgb, g.sky2.rgb, clamp(t * 3.0 - 1.0, 0.0, 1.0));
    let c23 = mix(g.sky2.rgb, g.sky3.rgb, clamp(t * 3.0 - 2.0, 0.0, 1.0));
    var c = select(select(c23, c12, t < 0.6667), c01, t < 0.3333);
    // s10-menu_clouds: retail's secondary dusk skydome ramp. The palette is
    // verified from time_of_day.xtbl; this camera-centred mask approximates
    // the unrecovered retail dome topology/UV projection.
    let duv = dir.xz / (max(dir.y, 0.0) + 0.16);
    let dome = smoothstep(0.18, 0.82, fbm(duv * (0.18 + g.sky_noise.y * 0.15)));
    let b01 = mix(g.skyb0.rgb, g.skyb1.rgb, clamp(t * 3.0, 0.0, 1.0));
    let b12 = mix(g.skyb1.rgb, g.skyb2.rgb, clamp(t * 3.0 - 1.0, 0.0, 1.0));
    let b23 = mix(g.skyb2.rgb, g.skyb3.rgb, clamp(t * 3.0 - 2.0, 0.0, 1.0));
    let blend = select(select(b23, b12, t < 0.6667), b01, t < 0.3333);
    // menu11: s10 dome ramp disabled (unverified, applied at every TOD; retail menu = Bink movie).
    c = mix(c, blend, dome * clamp(g.sky_noise.y, 0.0, 1.0) * 0.0);
    // Horizon haze band, and haze below the horizon.
    let band = max(g.haze.w, 0.02);
    let hf = 1.0 - smoothstep(0.0, band * 2.5, e);
    c = mix(c, g.haze.rgb, hf * 0.85);
    c = mix(c, g.haze.rgb, 1.0 - smoothstep(-0.12, 0.0, dir.y));
    // Broad glow around the sun (strong at dawn/dusk, faint at midday).
    let sd = max(dot(dir, g.sun_dir.xyz), 0.0);
    let above = smoothstep(-0.25, 0.05, g.sun_dir.y);
    let glow = pow(sd, g.sun_dir.w) * g.sun_col.w + pow(sd, 3.0) * 0.35;
    c += g.sun_glow.rgb * glow * above;
    return c;
}

// Colour distant geometry fades into: the sky just above the horizon.
fn fog_color(dir: vec3<f32>) -> vec3<f32> {
    let d = normalize(vec3<f32>(dir.x, clamp(dir.y, -0.05, 1.0) * 0.25 + 0.01, dir.z));
    // look: SR1's haze is the table fog colour (pinkish lavender), not the sky.
    return mix(sky_look(sky_gradient(d)), g.fog_col.rgb, g.fog_col.w); // render21: sky_look
}

// 0 = clear, 1 = fully fogged.
fn fog_amount(world: vec3<f32>) -> f32 {
    let v = world - g.cam.xyz;
    let d = length(v);
    let dd = max(d - g.fog.x, 0.0);
    // Exponential height fog integrated along the ray.
    let fall = g.fog.w;
    let h0 = clamp(g.cam.y - g.fog2.x, -200.0, 5000.0);
    let k = clamp(fall * v.y * (dd / max(d, 1e-3)), -30.0, 30.0);
    let integ = select((1.0 - exp(-k)) / k, 1.0, abs(k) < 1e-4);
    let optical = g.fog.z * dd * exp(-fall * h0) * integ;
    let haze = (1.0 - exp(-max(optical, 0.0))) * mix(0.55, 1.0, g.fog2.y);
    // Fully fogged at the streaming edge, so chunks pop in invisibly.
    let edge = smoothstep(g.fog.y * 0.6, g.fog.y, d);
    return clamp(max(haze, edge), 0.0, 1.0);
}

// sky85: how much of an additive lit-window texel survives the fog: retail scales the fog by (1 - glow) on lit texels
// (GUESSED: half the active fog), and the far-plane / streaming edge still fades it out.
fn fog85(world: vec3<f32>) -> f32 {
    let d = length(world - g.cam.xyz);
    var f = 0.0;
    var e0 = 0.6;
    if (g.sky84a.w > 0.5) {
        e0 = 0.85;
        if (d < g.sky84a.y) { f = clamp((d - g.sky84a.x) / max(g.sky84a.y - g.sky84a.x, 1.0), 0.0, 1.0) * g.sky84b.w; }
        else { f = mix(g.sky84b.w, g.sky84c.x, clamp((d - g.sky84a.y) / max(g.sky84a.z - g.sky84a.y, 1.0), 0.0, 1.0)); }
    } else if (g.sky2.w > 0.0) {
        var t54 = clamp((d - g.sky0.w) / max(g.sky1.w - g.sky0.w, 1.0), 0.0, 1.0);
        if (g.sky3.w > 0.0) { t54 = pow(t54, g.sky3.w); }
        f = t54 * clamp(g.fog2.y * g.sky2.w, 0.0, 1.0);
    } else {
        return 1.0 - fog_amount(world);
    }
    return (1.0 - 0.5 * f) * (1.0 - smoothstep(g.fog.y * e0, g.fog.y, d));
}

fn apply_fog(rgb: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    let v = world - g.cam.xyz;
    let dir = v / max(length(v), 1e-3);
    // sky84: SR2 retail time_of_day fog: linear start -> mid (Fog_Strength_Mid, Fog_Color_Mid) -> end (Fog_Strength_End,
    // Fog_Color_End), held at the end strength beyond (retail never fogs to 100%, the far skyline stays a silhouette).
    // Mixed in gamma space like sr1look64 (DX9 retail, GUESSED). Only the far-plane edge fades to the sky.
    if (g.sky84a.w > 0.5) {
        let d = length(v);
        var f: f32;
        var col: vec3<f32>;
        if (d < g.sky84a.y) {
            f = clamp((d - g.sky84a.x) / max(g.sky84a.y - g.sky84a.x, 1.0), 0.0, 1.0) * g.sky84b.w;
            col = g.sky84b.rgb;
        } else {
            let t = clamp((d - g.sky84a.y) / max(g.sky84a.z - g.sky84a.y, 1.0), 0.0, 1.0);
            f = mix(g.sky84b.w, g.sky84c.x, t);
            col = mix(g.sky84b.rgb, g.fog_col.rgb, t);
        }
        let ig = vec3<f32>(1.0 / 2.2);
        let c = pow(mix(pow(max(rgb, vec3<f32>(0.0)), ig), pow(max(col, vec3<f32>(0.0)), ig), f), vec3<f32>(2.2));
        return mix(c, fog_color(dir), smoothstep(g.fog.y * 0.85, g.fog.y, d));
    }
    // look54: FOG54 retail linear fog to the table Fog_Color (g.sky0.w start, g.sky1.w end,
    // g.fog2.y strength, g.sky2.w amount); the streaming-edge fade stays.
    if (g.sky2.w > 0.0) {
        let d = length(v);
        var t54 = clamp((d - g.sky0.w) / max(g.sky1.w - g.sky0.w, 1.0), 0.0, 1.0);
        // sr1look64: FOG64 (g.sky3.w > 0 = curve exponent): retail 360 fogs in gamma space (no sRGB
        // targets), so mix there (linear mix lifted dark near surfaces far too much) + t^p ramp so
        // near stuff stays clear. GUESSED exponent, tuned by shots vs retail bench l54r_f14.
        if (g.sky3.w > 0.0) { t54 = pow(t54, g.sky3.w); }
        let f = t54 * clamp(g.fog2.y * g.sky2.w, 0.0, 1.0);
        var c = mix(rgb, g.fog_col.rgb, f);
        if (g.sky3.w > 0.0) {
            let ig = vec3<f32>(1.0 / 2.2);
            c = pow(mix(pow(max(rgb, vec3<f32>(0.0)), ig), pow(g.fog_col.rgb, ig), f), vec3<f32>(2.2)); // sr1look64
        }
        return mix(c, fog_color(dir), smoothstep(g.fog.y * 0.6, g.fog.y, d));
    }
    return mix(rgb, fog_color(dir), fog_amount(world));
}

// ---------------------------------------------------------------- lighting

// Soft shoulder above 0.8 instead of a hard clip.
fn shoulder(c: vec3<f32>) -> vec3<f32> {
    let over = max(c - vec3<f32>(0.8), vec3<f32>(0.0));
    return min(c, vec3<f32>(0.8)) + 0.2 * (vec3<f32>(1.0) - exp(-over * 5.0));
}

fn shade(albedo: vec3<f32>, n: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    return shade_sun(albedo, n, world, 1.0);
}

// world2: `sun` scales the direct sun/moon term (shadow map lookup).
// render21: retail-matching colour grade (linear): contrast around mid-grey
// 0.18 + saturation. g.local_count.y = contrast (1 = off), .z = saturation
// (1 = off). Set from STILWATER_R21_CON / _SAT; STILWATER_R21=0 = old look.
fn grade(rgb: vec3<f32>) -> vec3<f32> {
    let k = max(g.local_count.y, 0.01);
    let sat = g.local_count.z;
    let c = 0.18 * pow(max(rgb, vec3<f32>(0.0)) / 0.18, vec3<f32>(k));
    let y = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    return max(mix(vec3<f32>(y), c, sat), vec3<f32>(0.0));
}

// render21: retail sky is a pale lavender-grey (retail recomp top sky ~(146,152,180)
// sRGB); the table gradient renders saturated blue. g.fog2.z = sky saturation,
// g.fog2.w = sky brightness (both 1 = off).
fn sky_look(c_in: vec3<f32>) -> vec3<f32> {
    // look54: retail daytime sky is the table gradient washed toward the haze colour:
    // retail bench l54r_j14 (recomp, post off) zenith 157/163/209 sRGB; table zenith 86/123/243
    // mixed 65% (linear) with Haze_Color 182/182/204 = 155/162/220. Night keeps the table
    // gradient (retail j22 28/28/40 vs ours 29/29/47). g.sky_noise.w = amount (sun ramp
    // x STILWATER_SKY54, default 0.65), < 0 = off (old saturated sky).
    let c = mix(c_in, g.haze.rgb, clamp(g.sky_noise.w, 0.0, 1.0));
    let y = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
    return max(mix(vec3<f32>(y), c, g.fog2.z), vec3<f32>(0.0)) * g.fog2.w;
}

fn display_transfer(rgb_in: vec3<f32>) -> vec3<f32> {
    return display_raw(grade(rgb_in)); // render21
}

// s7-options brightness/gamma sliders only (render21: the sky skips grade()).
fn display_raw(rgb: vec3<f32>) -> vec3<f32> {
    let brightness = (g.display.x - 0.5) * 0.8;
    let gamma = mix(1.20, 0.80, g.display.y);
    return pow(max(rgb + vec3<f32>(brightness), vec3<f32>(0.0)), vec3<f32>(gamma));
}

fn shade_sun(albedo: vec3<f32>, n: vec3<f32>, world: vec3<f32>, sun: f32) -> vec3<f32> {
    let ndl = max(dot(n, g.light_dir.xyz), 0.0) * sun;
    var hemi = mix(g.amb_ground.rgb, g.amb_sky.rgb, n.y * 0.5 + 0.5);
    // sr2light60: retail Char_Ambient_Color replaces the outdoor TOD ambient on SR2 characters while a light set is live.
    let cha60 = rx60.x > 0.5 && max(g.post.y, max(g.post.z, g.post.w)) > 0.0;
    if (cha60) { hemi = g.post.yzw; }
    // facade118: retail SR1 world main pass (city_main PS D21BBFA6, bb-*_s ctab) = albedo * ONE flat V_ambient_render + shadow * sun N.L:
    // no hemisphere. SR1 non-character, non-leaf surfaces get the up-facing (asphalt-calibrated) ambient on every face, so shaded
    // facades are no longer x0.78 (undersides x0.55) of the ground. g.fill_col.w = 1 on (STILWATER_FACADE118, SR1 tables only).
    if (g.fill_col.w > 0.5 && !skin118 && !leaf64 && !cha60 && g.amb_sky.w <= 0.0) { hemi = g.amb_sky.rgb; }
    // light118: SR1 characters get the retail per-TOD Char_Ambient instead of the level hemi ambient. Spread over the body
    // by N.L to the sun (GUESSED mapping): facing the sun -> Char_Ambient_Light, side-on -> _Mid, facing away -> _Dark
    // (retail Dark is the bright cool fill, e.g. midday 213/224/225, so the back of a backlit character is not black).
    // Not in the creator (far ambient on), not under a cutscene light set (cha60), SR1 tables only (char118a.w).
    if (skin118 && g.char118a.w > 0.5 && !cha60 && g.amb_sky.w <= 0.0) {
        let nl118 = clamp(dot(n, g.light_dir.xyz), -1.0, 1.0);
        hemi = select(mix(g.char118b.rgb, g.char118c.rgb, -nl118), mix(g.char118b.rgb, g.char118a.rgb, nl118), nl118 >= 0.0) * g.char118b.w;
    }
    if (leaf64 && g.skyb3.w > 2.5) { hemi *= vec3<f32>(g.skyb0.w, g.skyb1.w, g.skyb2.w); } // sr1look64: TREE64 retail Tree_Ambient_Light_Color
    // front24: creator backdrop - far, raised world (park trees) gets extra ambient; 0 = off.
    if (g.amb_sky.w > 0.0 && !cha60) {
        let fd = smoothstep(g.amb_ground.w, g.amb_ground.w + 3.0, distance(world, g.cam.xyz));
        let fh = smoothstep(g.fog2.x + 1.0, g.fog2.x + 3.0, world.y);
        hemi += g.amb_sky.rgb * (g.amb_sky.w * fd * fh);
    }
    let fill = g.fill_col.rgb * max(dot(n, g.fill_dir.xyz), 0.0);
    // s11-lights (cutscene11): cutscene named lights (zero radius = off).
    var local = vec3<f32>(0.0);
    // sr2light60: Blinn specular sum (gamma, light colour x atten), only when spec60.w > 0.
    var sacc = vec3<f32>(0.0);
    let v60 = normalize(g.cam.xyz - world);
    if (spec60.w > 0.0 && dot(n, g.light_dir.xyz) > 0.0) {
        sacc += g.light_col.rgb * sun * pow(max(dot(n, normalize(v60 + g.light_dir.xyz)), 0.0), spec60.w);
    }
    // night39: 48 slots (street-lamp rows); skip lights out of range before any other math.
    let n70 = min(u32(g.local_count.x + 0.5), 48u); // perfgpu70: loop ends after the last active light
    for (var i = 0u; i < n70; i++) {
        let lp = g.local_pos[i].xyz;
        let delta = lp - world;
        let d = length(delta);
        let radius = g.local_pos[i].w;
        if (d >= radius || g.local_col[i].w <= 0.0) { continue; } // night39
        if (!light_reaches60(i)) { continue; } // sr2light60
        // ride76 SELF76: police light-bar cast (carfx73 lights73): linear omni (spot2.x > 1.5) with a tiny DOWN spot vector
        // (y = -R/20, |v| < 0.5 so the spot test below ignores it) and spot.w = drop to the ground = self-occluder: no shadows,
        // so the light reached its own car's body / up-facing rim barrels (pink rims). Non-character fragments within R m
        // (horizontal) of the light and above (light y - drop + 0.08) skip it; the ground around the car stays lit.
        let so76 = g.local_spot[i];
        if (g.local_spot2[i].x > 1.5 && so76.y < -0.001 && dot(so76.xyz, so76.xyz) < 0.25 && rx60.x < 0.5) {
            if (length(world.xz - lp.xz) < -so76.y * 20.0 && world.y > lp.y - so76.w + 0.08) { continue; }
        }
        var q = clamp(1.0 - d / max(radius, 1e-3), 0.0, 1.0);
        q = q * q;
        if (g.local_spot2[i].x > 1.5) { q = clamp((radius - d) / max(radius - g.local_spot2[i].y, 1e-3), 0.0, 1.0); } // interior54: interior level omni (flag x=2): retail linear atten start..end
        // night38: retail level-light spot (street lamps): cone inner..outer, linear atten start..end.
        let sd = g.local_spot[i];
        if (dot(sd.xyz, sd.xyz) > 0.25) {
            let st = g.local_spot2[i].y;
            q = clamp((radius - d) / max(radius - st, 1e-3), 0.0, 1.0);
            let cd = dot(-delta / max(d, 1e-3), sd.xyz);
            q *= smoothstep(sd.w, max(g.local_spot2[i].x, sd.w + 1e-3), cd);
        }
        let ldir = delta / max(d, 1e-3);
        local += g.local_col[i].rgb * g.local_col[i].w * q * max(dot(n, ldir), 0.0);
        if (spec60.w > 0.0 && dot(n, ldir) > 0.0) {
            sacc += g.local_col[i].rgb * g.local_col[i].w * q * pow(max(dot(n, normalize(v60 + ldir)), 0.0), spec60.w); // sr2light60
        }
    }
    let a169 = g.night169.x; // night169: NIGHTLIGHT169 dims the night ambient so the real lights read (1 = off)
    var lg = ((hemi + g.light_col.rgb * ndl + fill) * a169 + local) * g.light_col.w;
    // world86e: retail SR2 bb-simple1_s ps#2: lerp(back, light, w) + ambient, w = (1 + N.L - 2 (1 - lit) max(N.L, 0)) / 2,
    // lit = light-buffer alpha (sun shadow term; Shadow_Hardness scales how dark the shadow gets, GUESSED mapping).
    // Faces away from the sun / in shadow get Tod_Back_Color (sky fill), not a near-black ambient. Gameplay only (cha60 off).
    if (g.world86.w > 0.5 && !cha60) {
        let nl86 = dot(n, g.light_dir.xyz);
        let lit86 = 1.0 - (g.world86.w - 1.0) * (1.0 - clamp(sun, 0.0, 1.0));
        let w86 = clamp((1.0 + nl86 - 2.0 * (1.0 - lit86) * max(nl86, 0.0)) * 0.5, 0.0, 1.0);
        lg = ((g.world86.rgb + mix(g.fill_col.rgb, g.light_col.rgb, w86)) * a169 + local) * g.light_col.w; // night169: a169
    }
    // face117: SR1 skin subsurface - light wrapped past the terminator ((N.L + w) / (1 + w) minus plain N.L) in the
    // subsurface map colour; half strength in sun shadow (GUESSED) so the shadow edge goes warm instead of hard grey.
    if (wrap117.w > 0.0) {
        let nl117 = dot(n, g.light_dir.xyz);
        let wl117 = clamp((nl117 + wrap117.w) / (1.0 + wrap117.w), 0.0, 1.0);
        lg += g.light_col.rgb * wrap117.rgb * max(wl117 - max(nl117, 0.0), 0.0) * mix(0.5, 1.0, sun) * g.light_col.w;
    }
    // sr1look64: SELF64 - self-illuminated texels ignore the light (GUESSED: lerp to white x exposure, si > 1 adds on top).
    if (si64 > 0.0 && g.skyb3.w > 1.5) { lg = mix(lg, vec3<f32>(g.light_col.w), min(si64, 1.0)) + vec3<f32>(g.light_col.w * max(si64 - 1.0, 0.0)); }
    let light = pow(max(lg, vec3<f32>(0.0)), vec3<f32>(2.2));
    let s60 = pow(max(sacc * spec60.rgb * g.light_col.w, vec3<f32>(0.0)), vec3<f32>(2.2)); // sr2light60 (GUESSED gamma->linear mapping)
    let rgb = select(shoulder(albedo * light + s60), min(albedo * light + s60, vec3<f32>(64.0)), g.post.x > 0.5); // look53
    // s7-options: final scene transfer before the HUD overlay is composited.
    return display_transfer(apply_fog(rgb, world));
}
