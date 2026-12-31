// SPDX-License-Identifier: Apache-2.0
//! look66 MARKER66: retail SR2 in-world objective markers (user s66 item 8: "the blue ground marker that shows
//! where to go is not drawn"). STILWATER_MARKER66=0 = old (no in-world marker, minimap only).
//!
//! Retail (tss01.lua): marker_add_trigger(t, MINIMAP_ICON_LOCATION, INGAME_EFFECT_LOCATION) / marker_add_npc(n,
//! MINIMAP_ICON_KILL, INGAME_EFFECT_KILL). effects.xtbl category Mission_icons: mission_complete (Fade_Distance 100,
//! Radius 5, Near_Fade 0, Alpha_Z_Write No) = the location cylinder (same effect name as SR1's teal location marker,
//! marker33); Icon Effects icon_red (Fade 1000) = the kill marker over a target (mapping GUESSED from the names).
//! Geometry: the SR2 effect mesh is not decoded; the cylinder uses the SR1 mission_complete dims (r 0.742, h 2.857,
//! scale 1.2; marker33 VERIFIED for SR1) = GUESSED for SR2. Texture: the first bitmap named inside the retail
//! mission_complete.effect_pc / g_effect_pc that loads from the SR2 pegs (logged once). Colour GUESSED (SR2 blue).
use glam::Vec3;
use sr_render::ParticleCard;
use std::cell::RefCell;

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MARKER66").map_or(true, |v| v.trim() != "0"))
}

/// look67 MARKER67 (default ON, =0 = the look66 stand-ins): markers built from the decoded retail SR2 effects.
/// EVIDENCE (job 7920 dump _engine_scratch/s67/look67/fx, docs/agent_notes/look67.md):
/// - icon_red.g_effect_pc: 70 verts x 20 B (pos f32x3, nrm u8x4, uv i16x2) + u16 strip = a solid 3D DOWN-ARROW
///   0.24 x 0.39 m (shaft y 0.014..0.247, head to the tip at y -0.147). icon_red.effect_pc: texture misc-white,
///   colour (1, 0, 0, 1) @0x400 (icon_green (0, 0.749, 0.035)), loop 1.0 s, pos track 14 keys @0x7c (bob y
///   0.152..0.194), quat track 17 keys @0x15c (spin about Y, ~355 deg per 1.0 s).
/// - mission_complete.effect_pc: 2 meshes + 1 emitter. Mesh 1 = flat ground quad 11.1 x 11.5 m (g_effect_pc @0),
///   glare_glow_white, colour (0.482, 0.855, 1.0) @0x1d4, at y 0.15. Mesh 2 = open cylinder r 0.742 h 2.857, 19
///   ring pairs, u 0..2 around, v -0.006 (ground) .. 0.952 (top), ds_grad_ornate, colour (0.071, 0.780, 1.0) @0x500.
///   Both textures are opaque-black-background glows -> additive. Emitter (ds_smoke_light_haze puffs bobbing at
///   1.29..1.51 m) NOT drawn yet.
/// GUESSED: arrow origin height above the target's feet (2.0 m), arrow shading (fixed key light), arrow alpha blend
/// (solid), which colour slot of the cylinder is the visible one.
pub fn marker67() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MARKER67").map_or(true, |v| v.trim() != "0"))
}

/// look67: retail icon mesh triangles (engine space: x negated) with their vertex-normal average.
struct Icon67 {
    tris: Vec<([Vec3; 3], Vec3)>,
    colour: [f32; 4],
    bob: Vec<(f32, f32)>,  // (t, y)
    spin: Vec<(f32, f32)>, // (t, yaw rad, unwrapped)
    period: f32,
}

fn f32le(d: &[u8], o: usize) -> Option<f32> { d.get(o..o + 4).map(|b| f32::from_le_bytes(b.try_into().unwrap())) }

fn icon67(stem: &str) -> Option<Icon67> {
    let g = crate::sr2_assets::mesh_file(&format!("{stem}.g_effect_pc"))?;
    let e = crate::sr2_assets::mesh_file(&format!("{stem}.effect_pc"))?;
    if g.len() != 1728 || e.len() != 1448 { log::info!("marker67: {stem}: unexpected sizes {} / {}", g.len(), e.len()); return None; }
    const NV: usize = 70;
    let vs: Vec<(Vec3, Vec3)> = (0..NV).map(|k| {
        let o = k * 20;
        let p = Vec3::new(-f32le(&g, o).unwrap_or(0.0), f32le(&g, o + 4).unwrap_or(0.0), f32le(&g, o + 8).unwrap_or(0.0));
        let n = |i: usize| (g[o + 12 + i] as f32 - 127.0) / 127.0;
        (p, Vec3::new(-n(0), n(1), n(2)))
    }).collect();
    let idx: Vec<usize> = g[0x580..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]]) as usize).collect();
    let mut tris = Vec::new();
    for w in idx.windows(3) {
        let (a, b, c) = (w[0], w[1], w[2]);
        if a == b || b == c || a == c || a >= NV || b >= NV || c >= NV { continue; }
        let (pa, pb, pc) = (vs[a].0, vs[b].0, vs[c].0);
        let mut n = (pb - pa).cross(pc - pa);
        if n.length_squared() < 1e-12 { continue; }
        let vn = vs[a].1 + vs[b].1 + vs[c].1;
        n = n.normalize();
        if n.dot(vn) < 0.0 { n = -n; }
        tris.push(([pa, pb, pc], n));
    }
    let colour = [f32le(&e, 0x400)?, f32le(&e, 0x404)?, f32le(&e, 0x408)?, f32le(&e, 0x40c)?];
    let bob: Vec<(f32, f32)> = (0..14).filter_map(|k| Some((f32le(&e, 0x7c + 16 * k)?, f32le(&e, 0x7c + 16 * k + 8)?))).collect();
    let mut spin: Vec<(f32, f32)> = Vec::new();
    for k in 0..17 {
        let o = 0x15c + 20 * k;
        let (t, qy, qw) = (f32le(&e, o)?, f32le(&e, o + 8)?, f32le(&e, o + 16)?);
        let mut a = -2.0 * qy.atan2(qw); // engine x negated -> yaw sense flips
        if let Some(&(_, p)) = spin.last() { while a - p > std::f32::consts::PI { a -= std::f32::consts::TAU; } while p - a > std::f32::consts::PI { a += std::f32::consts::TAU; } }
        spin.push((t, a));
    }
    let period = f32le(&e, 0x10).filter(|p| *p > 0.1 && *p < 30.0).unwrap_or(1.0);
    log::info!("marker67: {stem}: {} triangles, colour {colour:?}, bob {} keys, spin {} keys ({:.0} deg / {period:.2} s)", tris.len(), bob.len(), spin.len(), spin.last().map_or(0.0, |l| (l.1 - spin[0].1).to_degrees()));
    Some(Icon67 { tris, colour, bob, spin, period })
}

thread_local! { static FWD67: std::cell::Cell<Vec3> = const { std::cell::Cell::new(Vec3::NEG_Z) }; }
/// look67: camera forward (engine space) from the HUD frame; the camera sits ~3.5 m behind the player eye (GUESSED).
pub(crate) fn cam67(fwd: Vec3) { FWD67.with(|c| c.set(if fwd.length_squared() > 1e-6 { fwd.normalize() } else { Vec3::NEG_Z })); }

fn track67(keys: &[(f32, f32)], t: f32) -> f32 {
    let Some(first) = keys.first() else { return 0.0 };
    if t <= first.0 { return first.1; }
    for w in keys.windows(2) {
        if t <= w[1].0 { let k = (t - w[0].0) / (w[1].0 - w[0].0).max(1e-4); return w[0].1 + (w[1].1 - w[0].1) * k; }
    }
    keys.last().map_or(0.0, |l| l.1)
}

fn env_f(n: &str, d: f32) -> f32 { std::env::var(n).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d) }

/// Bitmap names (".tga"/".tgn" strings) inside a retail effect member pair `<stem>.effect_pc` + `.g_effect_pc`.
fn effect_bitmaps(stem: &str) -> Vec<String> {
    let mut out = Vec::new();
    for ext in ["effect_pc", "g_effect_pc"] {
        let n = format!("{stem}.{ext}");
        let Some(d) = crate::sr2_assets::mesh_file(&n) else { log::info!("marker66: {n} not in meshes.vpp_pc"); continue };
        if std::env::var("STILWATER_MARKER66_DUMP").is_ok_and(|v| v.trim() == "1") {
            let dir = std::path::Path::new("../../_engine_scratch/s66/look66/fx");
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(dir.join(&n), &d);
        }
        let mut cur = Vec::new();
        for &b in d.iter().chain(std::iter::once(&0u8)) {
            if (0x20..0x7f).contains(&b) { cur.push(b); continue; }
            if cur.len() >= 5 {
                let s = String::from_utf8_lossy(&cur).to_string();
                let l = s.to_ascii_lowercase();
                if (l.ends_with(".tga") || l.ends_with(".tgn") || l.ends_with(".dds")) && !out.contains(&s) { out.push(s); }
            }
            cur.clear();
        }
        log::info!("marker66: {n} {} bytes, bitmaps so far {out:?}", d.len());
    }
    out
}

struct St {
    loaded: bool,
    loc_tex: Option<String>,
    kill_tex: Option<String>,
    t0: std::time::Instant,
    was: usize,
    icon67: Option<Icon67>, // look67
    glow67: Option<String>, // look67: glare_glow_white (mission_complete ground quad)
}

thread_local! {
    static ST: RefCell<St> = RefCell::new(St { loaded: false, loc_tex: None, kill_tex: None, t0: std::time::Instant::now(), was: usize::MAX, icon67: None, glow67: None });
}

fn load_tex(renderer: &mut sr_render::Renderer, stem: &str) -> Option<String> {
    let mut bs = effect_bitmaps(stem);
    // the cylinder wall bitmap: ds_grad_ornate (SR1 mission_complete cylinder, marker33 VERIFIED) when the effect names it
    if let Some(i) = bs.iter().position(|b| b.eq_ignore_ascii_case("ds_grad_ornate.tga")) { let x = bs.remove(i); bs.insert(0, x); }
    for b in bs {
        if b.to_ascii_lowercase().ends_with(".tgn") { continue; }
        if crate::sr2_assets::ensure_gpu(renderer, &b, &[stem]).is_some() {
            log::info!("marker66: {stem} texture {b}");
            return Some(crate::sr2_assets::key(&b));
        }
    }
    log::info!("marker66: {stem}: no loadable bitmap (white card)");
    None
}

/// Per HUD frame: `blips` = active mission markers (engine space, kill flag), `eye` = camera position.
pub(crate) fn frame(renderer: &mut sr_render::Renderer, eye: Vec3, blips: &[(Vec3, bool)]) {
    if !on() { return; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let mut extra67 = crate::sr2_esc67::cards(); // esc67: police light bars
        crate::sr2_shoot86::tint86(&mut extra67, 0); // aim86b QA tint (STILWATER_AIM86_TINT=1 only)
        { let n0 = extra67.len(); extra67.extend(crate::sr2_police66::cards67()); crate::sr2_shoot86::tint86(&mut extra67[n0..], 1); } // aim86b QA tint // npc67: police muzzle flashes + tracers
        { let n0 = extra67.len(); extra67.extend(crate::sr2_shoot86::cards86(renderer, eye)); crate::sr2_shoot86::tint86(&mut extra67[n0..], 2); } // aim86b QA tint // shoot86: enemy boat / heli m16 muzzle flashes
        { let n0 = extra67.len(); extra67.extend(crate::sr2_gun70::cards70()); crate::sr2_shoot86::tint86(&mut extra67[n0..], 3); } // aim86b QA tint // combat70: player muzzle flash + tracers
        { let n0 = extra67.len(); extra67.extend(crate::sr2_carfx73::cards73()); crate::sr2_shoot86::tint86(&mut extra67[n0..], 4); } // aim86b QA tint // carfx73: exhaust / damage smoke / fire / sparks
        { let n0 = extra67.len(); extra67.extend(crate::sr2_smoke80::cards80(renderer, eye)); crate::sr2_shoot86::tint86(&mut extra67[n0..], 5); } // aim86b QA tint // smoke80: SR2 flow62 vehicle damage smoke / fire
        { let n0 = extra67.len(); extra67.extend(crate::sr2_sea79::cards79()); crate::sr2_shoot86::tint86(&mut extra67[n0..], 6); } // aim86b QA tint // sea79: boat wakes + bow spray
        extra67.extend(crate::sr2_cutscene::cards97()); // bottle97: cutscene effect cards
        { let n0 = extra67.len(); extra67.extend(crate::sr2_wreck80::cards80w()); crate::sr2_shoot86::tint86(&mut extra67[n0..], 7); } // aim86b QA tint // wreck80: burning wreck fire / smoke (when SMOKE80 off)
        if blips.is_empty() && extra67.is_empty() {
            if s.was != 0 { renderer.set_particles(eye, &[]); s.was = 0; }
            return;
        }
        if !s.loaded {
            s.loaded = true;
            s.loc_tex = load_tex(renderer, "mission_complete");
            s.kill_tex = load_tex(renderer, "icon_red");
            if marker67() {
                s.icon67 = icon67("icon_red");
                s.glow67 = crate::sr2_assets::ensure_gpu(renderer, "glare_glow_white.tga", &["mission_complete"]).map(|_| crate::sr2_assets::key("glare_glow_white.tga"));
                log::info!("marker67: ground glow texture {:?}, cylinder texture {:?}", s.glow67, s.loc_tex);
            }
        }
        let time = s.t0.elapsed().as_secs_f32();
        let mut cards = extra67; // esc67
        for &(p, kill) in blips {
            let d = (p - eye).length();
            if kill && marker67() && let Some(ic) = s.icon67.as_ref() {
                // look67: retail icon_red mesh, spin + bob tracks, Fade_Distance 300 (effects.xtbl), Near_Fade 2
                let fade = ((300.0 - d) / 30.0).clamp(0.0, 1.0) * ((d - 1.0) / 1.0).clamp(0.0, 1.0);
                if fade <= 0.0 { continue; }
                let lt = time % ic.period;
                let yaw = track67(&ic.spin, lt);
                let origin = p + Vec3::Y * (env_f("STILWATER_MARKER67_Y", 2.0) + track67(&ic.bob, lt));
                let sc = env_f("STILWATER_MARKER67_S", 1.0);
                let q = glam::Quat::from_rotation_y(yaw);
                let key = Vec3::new(0.35, 0.8, 0.5).normalize();
                let cam = eye - FWD67.with(|c| c.get()) * 3.5;
                for (v, n) in &ic.tris {
                    let w = [origin + q * (v[0] * sc), origin + q * (v[1] * sc), origin + q * (v[2] * sc)];
                    let nw = q * *n;
                    let cen = (w[0] + w[1] + w[2]) / 3.0;
                    if nw.dot(cam - cen) <= 0.0 { continue; } // back face
                    let l = 0.55 + 0.45 * nw.dot(key).max(0.0); // GUESSED shading
                    cards.push(ParticleCard::tri67(w[0], w[1], w[2], [ic.colour[0] * l, ic.colour[1] * l, ic.colour[2] * l, ic.colour[3] * fade], false));
                }
                continue;
            }
            if kill {
                // icon_red: Fade_Distance 1000 (retail); floating marker above the target's head (GUESSED shape: a
                // camera-facing card bobbing at ~2.3 m)
                let fade = ((1000.0 - d) / 100.0).clamp(0.0, 1.0);
                if fade <= 0.0 { continue; }
                let sz = env_f("STILWATER_MARKER66_KS", 0.22) * (1.0 + d * 0.02).min(3.0);
                let k = env_f("STILWATER_MARKER66_KK", 1.6);
                cards.push(ParticleCard {
                    pos: p + Vec3::Y * (2.25 + 0.08 * (time * 3.0).sin()),
                    size: sz,
                    colour: [1.0 * k, 0.08 * k, 0.05 * k, 0.9 * fade],
                    texture: s.kill_tex.clone(),
                    uv: [0.0, 0.0, 1.0, 1.0],
                    additive: true,
                    soft: s.kill_tex.is_none(),
                    ..Default::default()
                });
                continue;
            }
            // mission_complete: Fade_Distance 100, Near_Fade 0 (retail); fade-out curve GUESSED (last 25 m)
            let fade = ((100.0 - d) / 25.0).clamp(0.0, 1.0);
            if fade <= 0.0 { continue; }
            if marker67() {
                // look67: retail mission_complete: open cylinder r 0.742 h 2.857 (scale 1), ds_grad_ornate u 0..2 around,
                // v -0.006 ground .. 0.952 top, colour (0.071, 0.780, 1.0), additive; ground quad 11.1 x 11.5 m glare_glow_white
                // colour (0.482, 0.855, 1.0) at +0.15 m. Fade_Distance 100 (fade curve GUESSED, last 25 m).
                let (r, h) = (0.742f32, 2.857f32);
                let k = env_f("STILWATER_MARKER67_K", 1.0);
                let rgb = [0.0706 * k, 0.780 * k, 1.0 * k];
                const SEG: usize = 18;
                for i in 0..SEG {
                    let a0 = i as f32 / SEG as f32 * std::f32::consts::TAU;
                    let a1 = (i + 1) as f32 / SEG as f32 * std::f32::consts::TAU;
                    let p0 = p + Vec3::new(a0.cos() * r, 0.0, a0.sin() * r);
                    let p1 = p + Vec3::new(a1.cos() * r, 0.0, a1.sin() * r);
                    let t = p1 - p0;
                    cards.push(ParticleCard {
                        pos: (p0 + p1) * 0.5,
                        axis: Vec3::Y * h,
                        size: 0.5 * t.length(),
                        colour: [rgb[0], rgb[1], rgb[2], fade],
                        texture: s.loc_tex.clone(),
                        uv: [2.0 * i as f32 / SEG as f32, 0.952, 2.0 * (i + 1) as f32 / SEG as f32, -0.006],
                        additive: true,
                        soft: s.loc_tex.is_none(),
                        world_yaw: Some(t.z.atan2(t.x)),
                        ..Default::default()
                    });
                }
                let g = env_f("STILWATER_MARKER67_G", 1.0);
                cards.push(ParticleCard {
                    pos: p + Vec3::new(0.0, 0.15, -5.742),
                    axis: Vec3::Z * 11.484,
                    size: 5.543,
                    colour: [0.482 * g, 0.855 * g, 1.0 * g, fade],
                    texture: s.glow67.clone(),
                    uv: [0.0, 0.0, 1.0, 1.0],
                    additive: true,
                    soft: s.glow67.is_none(),
                    world_yaw: Some(0.0),
                    ..Default::default()
                });
                continue;
            }
            let sc = 1.2 * env_f("STILWATER_MARKER66_S", 1.0);
            let (r, h) = (0.742 * sc, 2.857 * sc);
            let k = env_f("STILWATER_MARKER66_K", 1.7);
            let rgb = [0.06 * k, 0.32 * k, 1.0 * k]; // GUESSED SR2 objective blue
            let a = env_f("STILWATER_MARKER66_A", 0.8) * fade;
            const SEG: usize = 18;
            for i in 0..SEG {
                let a0 = i as f32 / SEG as f32 * std::f32::consts::TAU;
                let a1 = (i + 1) as f32 / SEG as f32 * std::f32::consts::TAU;
                let p0 = p + Vec3::new(a0.cos() * r, 0.0, a0.sin() * r);
                let p1 = p + Vec3::new(a1.cos() * r, 0.0, a1.sin() * r);
                let t = p1 - p0;
                cards.push(ParticleCard {
                    pos: (p0 + p1) * 0.5,
                    axis: Vec3::Y * h,
                    size: 0.5 * t.length(),
                    colour: [rgb[0], rgb[1], rgb[2], a],
                    texture: s.loc_tex.clone(),
                    // bright at the ground, fading to the top (no texture: white card x alpha; texture rows like marker33)
                    uv: [i as f32 / SEG as f32, 1.0, (i + 1) as f32 / SEG as f32, 0.0],
                    additive: true,
                    world_yaw: Some(t.z.atan2(t.x)),
                    ..Default::default()
                });
            }
            // ground ring glow (GUESSED): flat soft disc
            cards.push(ParticleCard {
                pos: p + Vec3::new(0.0, 0.05, -r),
                axis: Vec3::Z * (2.0 * r),
                size: r,
                colour: [rgb[0] * 0.6, rgb[1] * 0.6, rgb[2] * 0.6, a * 0.6],
                uv: [0.0, 0.0, 1.0, 1.0],
                additive: true,
                soft: true,
                world_yaw: Some(0.0),
                ..Default::default()
            });
        }
        if s.was != cards.len() { log::info!("marker66: {} markers -> {} cards", blips.len(), cards.len()); s.was = cards.len(); }
        renderer.set_particles(eye, &cards);
    });
}

// look67: retail dump of the SR2 marker effects (effect_pc + g_effect_pc) + their bitmaps (TGA) for decoding.
#[cfg(test)]
mod look67_tests {
    #[test]
    #[ignore]
    fn look67_fx_dump() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s67/look67/fx");
        std::fs::create_dir_all(&dir).unwrap();
        for stem in ["icon_red", "icon_green", "icon_blue", "mission_complete", "icon_lg_d", "mission_car_a"] {
            for ext in ["effect_pc", "g_effect_pc"] {
                let n = format!("{stem}.{ext}");
                match crate::sr2_assets::mesh_file(&n) { Some(d) => { std::fs::write(dir.join(&n), &d).unwrap(); eprintln!("look67: {n} {}", d.len()); } None => eprintln!("look67: {n} missing") }
            }
        }
        for b in ["misc-white.tga", "ds_grad_ornate.tga", "glare_glow_white.tga", "ds_grad_blk02.tga", "ds_smoke_light_haze.tga", "missing-black.tga"] {
            let Some((w, h, px)) = crate::sr2_assets::rgba(b, &["mission_complete", "icon_red"]) else { eprintln!("look67: {b} not found"); continue };
            let mut t = vec![0u8; 18];
            t[2] = 2; t[12] = w as u8; t[13] = (w >> 8) as u8; t[14] = h as u8; t[15] = (h >> 8) as u8; t[16] = 32; t[17] = 0x28;
            for p in px.chunks(4) { t.extend_from_slice(&[p[2], p[1], p[0], p[3]]); }
            std::fs::write(dir.join(b), &t).unwrap();
            eprintln!("look67: {b} {w}x{h}");
        }
    }
}
