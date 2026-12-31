// SPDX-License-Identifier: Apache-2.0
//! spray118 (SR1_ISSUES #25): opening cutscene tss_intro, the VK with the spray can sprays the ROLLERZ tag but
//! nothing appeared (retail: yellow paint puffs land on the wall while he sprays).
//!
//! RETAIL DATA (VERIFIED byte decode, docs/agent_notes/spray118.md): cutscene.xtbl plays cs_tss_intro_01..04 for
//! the whole scene (shot 1, start 0, end 2359); the timing lives inside the effects. cs_tss_intro_02.effect_xbox2
//! header pair @0x20/0x24 = 15 MESH OBJECTS (0x30-byte records, same layout as tag118):
//!   w[4] pos key (t, x, y, z) slate-local, w[6] rot key (t, qx, qy, qz, qw), w[8] scale key (t, sx, sy, sz),
//!   w[9]/w[10] = (count, offset) of (t, alpha) keys (stride 8; also the cs_tss_intro_03 blast haze 0 -> 1 -> 0),
//!   w[11] mesh def. Each = one flat card (local x +-0.1741, z +-0.1853, scale 0.896 -> ~0.31 x 0.33 m) with
//!   diffuse ds_smk_vol_gray01.tga and material colour (hash 03e0b860) (1.0, 0.91, 0.408) = VK yellow.
//!   Slate x -1.408..-1.443 = the tag plane (tag118: x -1.409), y 0.92-1.74, z -11.83..-12.67 = on the tag.
//!   Alpha keys pop each puff on (0 -> ~0.37 -> 1 in 0.13 s, or 0 -> 0.98) at 22.46 .. 26.13 s and HOLD to the end
//!   = the yellow overspray the VK puts over the Rollerz tag. Soundtrack hiss 22.0-28.0 s (env113) = same time;
//!   the hiss is already in the cutscene soundtrack (no extra cue).
//! Drawn as alpha-blended particle cards (fx.rs cards()), wall-aligned (beam with a fixed world across = along the
//! wall). GUESSED: no per-puff spin (retail spins each card about the wall normal), 3 cm push off the wall, unlit
//! x0.8, alpha gain 1.5 (retail mesh shader/blend not decoded). Texture: always_loaded.peg (VERIFIED, 256x256).
//! STILWATER_SPRAY118=0 = old (no puffs).

use glam::{Quat, Vec3};
use sr_render::ParticleCard;
use std::sync::{Arc, Mutex};

/// spray118: default ON, STILWATER_SPRAY118=0 = old.
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SPRAY118").map_or(true, |v| v.trim() != "0"))
}

/// Held-map key (texture upload only, never drawn as an entity).
pub const KEY: &str = "\0spray118";
pub const TEX: &str = "ds_smk_vol_gray01.tga";
const PUSH: f32 = 0.03; // GUESSED: off the wall toward the VK side (in front of tag118's quad, 1.5 cm)
const ALPHA_GAIN: f32 = 1.5; // GUESSED: ~ texture peak alpha 166/255 -> 1 (job 11801: x1 + lit = a faint grey smudge at night)
const BRIGHT: f32 = 0.8; // GUESSED: unlit yellow (the lit card path turned the retail yellow tint grey at 22:00)

fn be32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn bef(b: &[u8], o: usize) -> Option<f32> {
    be32(b, o).map(f32::from_bits)
}

/// One keyed paint puff (slate-local).
#[derive(Clone, Debug)]
pub struct Puff {
    pub pos: Vec3,
    #[allow(dead_code)] // retail spin about the wall normal (not drawn: wall-aligned cards, GUESSED)
    pub rot: Quat,
    pub half: (f32, f32),
    pub tint: [f32; 3],
    pub keys: Vec<(f32, f32)>,
}

/// Puffs of one effect: mesh objects with a ds_smk_vol_gray01 diffuse and more than one alpha key.
pub fn puffs(effect: &str, b: &[u8]) -> Vec<Puff> {
    let mut out = Vec::new();
    if b.get(0..4) != Some(b"WB17") { return out; }
    let (Some(n), Some(off)) = (be32(b, 0x20), be32(b, 0x24)) else { return out };
    if n > 64 { return out; }
    let recs: Vec<[u32; 12]> = (0..n as usize).filter_map(|i| {
        let o = off as usize + i * 0x30;
        let mut w = [0u32; 12];
        for (k, x) in w.iter_mut().enumerate() { *x = be32(b, o + k * 4)?; }
        Some(w)
    }).collect();
    for (i, w) in recs.iter().enumerate() {
        let def = w[11] as usize;
        let end = recs.get(i + 1).map_or(b.len(), |x| x[4] as usize).min(b.len()).min(def + 0x400); // the last object's block would run into the effect's texture table
        if def >= end { continue; }
        let blk = &b[def..end];
        if !blk.windows(TEX.len()).any(|s| s.eq_ignore_ascii_case(TEX.as_bytes())) { continue; }
        let nk = w[9] as usize;
        if !(2..=64).contains(&nk) { continue; }
        let keys: Vec<(f32, f32)> = (0..nk).filter_map(|k| Some((bef(b, w[10] as usize + k * 8)?, bef(b, w[10] as usize + k * 8 + 4)?))).collect();
        if keys.len() != nk || keys.iter().any(|(t, a)| !t.is_finite() || !a.is_finite()) { continue; }
        let key = |o: u32, k: usize| bef(b, o as usize + 4 + k * 4);
        let (Some(px), Some(py), Some(pz)) = (key(w[4], 0), key(w[4], 1), key(w[4], 2)) else { continue };
        let q = (|| Some(Quat::from_xyzw(key(w[6], 0)?, key(w[6], 1)?, key(w[6], 2)?, key(w[6], 3)?)))().unwrap_or(Quat::IDENTITY);
        let s = key(w[8], 0).filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0);
        // material colour (hash 03e0b860 + 4 bytes, then rgba)
        let tint = blk.windows(4).position(|x| x == [0x03, 0xe0, 0xb8, 0x60])
            .and_then(|p| Some([bef(blk, p + 8)?, bef(blk, p + 12)?, bef(blk, p + 16)?]))
            .filter(|c| c.iter().all(|v| v.is_finite() && (0.0..=4.0).contains(v)))
            .unwrap_or([1.0; 3]);
        let half = (0.1741 * s, 0.1853 * s); // VERIFIED card verts (cs_tss_intro_02, all 15 the same)
        log::info!("spray118: {effect} object {i}: pos ({px:.3},{py:.3},{pz:.3}) scale {s:.3} tint {tint:.3?} alpha keys {keys:.3?}");
        out.push(Puff { pos: Vec3::new(px, py, pz), rot: if q.is_finite() { q } else { Quat::IDENTITY }, half, tint, keys });
    }
    out
}

struct World {
    scene: String,
    /// (centre, up, along-wall yaw, half size, tint, keys)
    puffs: Vec<(Vec3, Vec3, f32, f32, [f32; 3], Vec<(f32, f32)>)>,
}

static WORLD: Mutex<Option<World>> = Mutex::new(None);
static CARDS: Mutex<Option<(std::time::Instant, Vec<ParticleCard>)>> = Mutex::new(None);

/// Loader thread: find the scene's puffs (cs_<scene>_01..09), place them in the world, return the texture to upload.
pub fn load(assets: &sr_character::Assets, scene: &str, map: &dyn Fn(Vec3) -> Vec3, dir: &dyn Fn(Vec3) -> Vec3)
    -> Option<(String, Arc<sr_formats::peg::DecodedTexture>)> {
    if let Ok(mut w) = WORLD.lock() { *w = None; }
    let mut tex = None;
    let mut placed = Vec::new();
    for k in 1..=9 {
        let name = format!("cs_{}_{k:02}.effect_xbox2", scene.to_ascii_lowercase());
        let Ok(b) = assets.read(&name) else { continue };
        let ps = puffs(&name, &b);
        if ps.is_empty() { continue; }
        if tex.is_none() {
            let peg = name.replace(".effect_xbox2", ".peg_xbox2");
            tex = assets.texture(&[peg.clone(), "always_loaded.peg_xbox2".to_owned()], TEX); // VERIFIED: ds_smk_vol_gray01 lives in pegfiles always_loaded.peg
            match &tex {
                Some(t) => {
                    let a: Vec<u8> = t.rgba.chunks_exact(4).map(|p| p[3]).collect();
                    let mean = a.iter().map(|&x| x as f32).sum::<f32>() / a.len().max(1) as f32;
                    log::info!("spray118: texture {TEX} ({peg} / always_loaded): {}x{} alpha mean {mean:.1} max {}", t.width, t.height, a.iter().max().unwrap_or(&0));
                }
                None => log::warn!("spray118: texture {TEX} NOT found in {peg}"),
            }
        }
        for p in ps {
            let up = dir(Vec3::Y).normalize_or(Vec3::Y);
            let along = dir(Vec3::Z).normalize_or(Vec3::X);
            let c = map(p.pos + Vec3::NEG_X * PUSH);
            let half = (p.half.0 + p.half.1) * 0.5;
            placed.push((c, up, along.z.atan2(along.x), half, p.tint, p.keys));
        }
    }
    log::info!("spray118: {scene}: {} paint puffs", placed.len());
    if placed.is_empty() { return None; }
    if let Ok(mut w) = WORLD.lock() { *w = Some(World { scene: scene.to_owned(), puffs: placed }); }
    tex.map(|t| (TEX.to_owned(), t))
}

fn alpha(keys: &[(f32, f32)], t: f32) -> f32 {
    // keys start with (0, 0); hold the last value
    let mut a = 0.0;
    for w in keys.windows(2) {
        let ((t0, a0), (t1, a1)) = (w[0], w[1]);
        if t < t0 { return a; }
        a = if t1 > t0 && t < t1 { a0 + (a1 - a0) * (t - t0) / (t1 - t0) } else { a1 };
        if t < t1 { return a; }
    }
    a
}

/// Per frame while a cutscene plays (app.rs, next to boom118): this frame's puff cards.
pub fn tick(scene: &str, t: f32) {
    if !on() { return; }
    let Ok(w) = WORLD.lock() else { return };
    let Some(w) = w.as_ref().filter(|w| w.scene.eq_ignore_ascii_case(scene)) else { return };
    let mut cards = Vec::new();
    for (c, up, yaw, half, tint, keys) in &w.puffs {
        let a = (alpha(keys, t) * ALPHA_GAIN).clamp(0.0, 1.0);
        if a <= 0.003 { continue; }
        cards.push(ParticleCard {
            pos: *c - *up * *half,
            axis: *up * (2.0 * *half),
            size: *half,
            colour: [tint[0] * BRIGHT, tint[1] * BRIGHT, tint[2] * BRIGHT, a],
            texture: Some(TEX.to_owned()),
            soft: false,
            lit: false,
            world_yaw: Some(*yaw),
            ..Default::default()
        });
    }
    if let Ok(mut s) = CARDS.lock() { *s = Some((std::time::Instant::now(), cards)); }
}

/// fx.rs cards(): the puffs of the last tick (none once the cutscene stops ticking).
pub fn cards() -> Vec<ParticleCard> {
    if !on() { return Vec::new(); }
    let Ok(s) = CARDS.lock() else { return Vec::new() };
    match s.as_ref() {
        Some((at, c)) if at.elapsed().as_secs_f32() < 0.3 => c.clone(),
        _ => Vec::new(),
    }
}

/// Tiny model to carry the texture through the runtime's Msg::Prop upload (never instanced).
pub fn carrier() -> crate::combat::WeaponMesh {
    use sr_render::{EntityDraw, ModelVertex};
    let v = |x: f32| ModelVertex { pos: [x, 0.0, 0.0], normal: [0.0, 1.0, 0.0], uv: [0.0, 0.0], uv1: [0.0, 0.0], uv2: [0.0; 2] }; // car131c: uv2
    crate::combat::WeaponMesh {
        name: "spray118:carrier".into(),
        vertices: vec![v(0.0), v(0.01), v(0.02)],
        indices: vec![0, 1, 2],
        draws: vec![EntityDraw { first: 0, count: 3, texture: Some(TEX.to_owned()), ..Default::default() }],
        min: Vec3::ZERO,
        max: Vec3::new(0.02, 0.0, 0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spray118_alpha() {
        let k = [(0.0, 0.0), (22.461, 0.0), (22.528, 0.375), (22.594, 1.0)];
        assert_eq!(alpha(&k, 10.0), 0.0);
        assert!((alpha(&k, 22.528) - 0.375).abs() < 1e-3);
        assert_eq!(alpha(&k, 50.0), 1.0);
        let k2 = [(0.0, 0.0), (23.661, 0.0), (23.728, 0.978)];
        assert_eq!(alpha(&k2, 23.0), 0.0);
        assert!((alpha(&k2, 30.0) - 0.978).abs() < 1e-4);
    }
}
