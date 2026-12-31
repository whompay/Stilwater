// SPDX-License-Identifier: Apache-2.0
//! tag118 (SR1_ISSUES #24, USER s117 shot 01): opening cutscene tss_intro, the Vice Kings at the brick wall
//! (~572 -3 280): retail shows the ROLLERZ graffiti tag on the wall, ours was plain brick.
//!
//! RETAIL DATA (VERIFIED byte decode, docs/agent_notes/tag118.md): cs_tss_intro.vpp_xbox2 ->
//! cs_tss_intro_01.effect_xbox2 (WB17 v5). Header pair @0x20/0x24 = 4 MESH OBJECTS, 0x30-byte records from 0x4c:
//!   w[4] pos channel  -> key (t, x, y, z)            slate-local game coords
//!   w[6] rot channel  -> key (t, qx, qy, qz, qw)     (rec2 = (0, 0.708, 0, 0.706) = 90 deg yaw)
//!   w[8] scale channel-> key (t, sx, sy, sz)
//!   w[10] 4th channel -> key (t, 1, 0)               (meaning unknown, constant)
//!   w[11] mesh def offset; the def's string table names the textures.
//! Every channel of every object has ONE key at t 0 = the objects are static for the whole scene (VERIFIED).
//! Object 3 = diffuse Cut_RollerzTag.tga: pos (-1.409, 1.480, -12.650), rot identity, scale 1, mesh = one quad,
//! bbox @def+0x264 x +-0.0013, y +-0.739, z +-1.417 (2.83 m wide x 1.48 m tall, normal along local x), 4 verts
//! @0xa240 stride 0x18 with uv s16/1023: z-min/top (1,-1), z-min/bottom (1,0), z-max/top (0,-1), z-max/bottom (0,0).
//! tss_intro.lua teleports the VKs to slate (-3.07,0,-11.46) (-3.47,0,-13.56) (-3.34,0,-12.57): the quad hangs
//! 1.7-2 m in front of them, 1.48 m up = the wall they spray. Texture: cs_tss_intro_01.peg_xbox2 (same vpp).
//! The data has no second texture and no keyed change, so there is no 'VK spray-over' state change to model:
//! the tag is on the wall from the first frame to the last.
//! Not drawn (set dressing, not part of #24): object 0 A05_Wall02_B, 1 A04_BrownDcl, 2 A18_brick/A03_graffiti02.
//! GUESSED: 1.5 cm push off the wall toward the VK side (-x, against z-fighting), alpha cutoff 0.35; one-sided (drawn only when the camera is on the
//! front side, see visible()).
//! STILWATER_TAG118=0 = old (no tag).

use crate::combat::WeaponMesh;
use glam::{Quat, Vec3};
use sr_render::{EntityDraw, ModelVertex};
use std::sync::Arc;

/// tag118: default ON, STILWATER_TAG118=0 = old.
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TAG118").map_or(true, |v| v.trim() != "0"))
}

/// Instance key in the runtime's held-model map.
pub const KEY: &str = "\0tag118";

const PUSH: f32 = 0.015; // GUESSED
const CUTOFF: f32 = 0.35; // GUESSED

fn be32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn bef(b: &[u8], o: usize) -> Option<f32> {
    be32(b, o).map(f32::from_bits)
}

/// One cutscene-authored decal object of a scene effect (slate-local).
#[derive(Clone, Debug)]
pub struct Decal {
    pub effect: String,
    pub texture: String,
    pub pos: Vec3,
    pub rot: Quat,
    pub scale: Vec3,
    pub lo: Vec3,
    pub hi: Vec3,
}

/// Parse the mesh objects of one effect and return the `cut_*` textured flat quads (tss_intro: the ROLLERZ tag).
pub fn decals(effect: &str, b: &[u8]) -> Vec<Decal> {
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
        let end = recs.get(i + 1).map_or(b.len().min(def + 0x400), |x| x[4] as usize).min(b.len()).min(def + 0x400);
        if def >= end { continue; }
        // texture names in the def (first that is not a missing / normal map = diffuse)
        let mut names = Vec::new();
        let mut cur = Vec::new();
        for &c in &b[def..end] {
            if (0x20..0x7f).contains(&c) { cur.push(c); continue; }
            if cur.len() >= 5 { let s = String::from_utf8_lossy(&cur).to_ascii_lowercase(); if s.ends_with(".tga") { names.push(s); } }
            cur.clear();
        }
        let Some(diffuse) = names.into_iter().find(|t| !t.starts_with("missing") && !t.contains("normal")) else { continue };
        if !diffuse.starts_with("cut_") { continue; }
        let key = |o: u32, k: usize| bef(b, o as usize + 4 + k * 4);
        let (Some(px), Some(py), Some(pz)) = (key(w[4], 0), key(w[4], 1), key(w[4], 2)) else { continue };
        let q = (|| Some(Quat::from_xyzw(key(w[6], 0)?, key(w[6], 1)?, key(w[6], 2)?, key(w[6], 3)?)))().unwrap_or(Quat::IDENTITY);
        let s = (|| Some(Vec3::new(key(w[8], 0)?, key(w[8], 1)?, key(w[8], 2)?)))().unwrap_or(Vec3::ONE);
        let f = |k: usize| bef(b, def + 0x264 + k * 4).unwrap_or(f32::NAN);
        let (lo, hi) = (Vec3::new(f(0), f(1), f(2)), Vec3::new(f(3), f(4), f(5)));
        let ext = hi - lo;
        let ok = lo.is_finite() && hi.is_finite() && ext.min_element() >= 0.0 && ext.x < 0.05 && ext.y > 0.1 && ext.z > 0.1 && ext.max_element() < 20.0;
        log::info!("tag118: {effect} object {i}: diffuse {diffuse} pos ({px:.3},{py:.3},{pz:.3}) rot {q:.3?} scale {s:.2?} bbox {lo:.4?}..{hi:.4?} keys {}/{}/{} -> {}",
            w[3], w[5], w[7], if ok { "quad decal" } else { "SKIPPED (not a thin x quad)" });
        if !ok { continue; }
        let rot = if q.is_finite() && (q.length() - 1.0).abs() < 0.01 { q } else { Quat::IDENTITY };
        out.push(Decal { effect: effect.to_owned(), texture: diffuse, pos: Vec3::new(px, py, pz), rot, scale: s, lo, hi });
    }
    out
}

/// Every cut_* decal of the scene's effects (cs_<scene>_01.. cs_<scene>_09).
pub fn scene_decals(assets: &sr_character::Assets, scene: &str) -> Vec<Decal> {
    let mut out = Vec::new();
    if let Ok(mut p) = PLANES.lock() { p.clear(); }
    for k in 1..=9 {
        let name = format!("cs_{}_{k:02}.effect_xbox2", scene.to_ascii_lowercase());
        let Ok(b) = assets.read(&name) else { continue };
        out.extend(decals(&name, &b));
    }
    out
}

/// Build the world-space quad model (baked vertices, identity transform). `map` = slate-local game point -> engine,
/// `dir` = slate-local game direction -> engine.
pub fn model(d: &Decal, map: &dyn Fn(Vec3) -> Vec3, dir: &dyn Fn(Vec3) -> Vec3) -> WeaponMesh {
    let xm = (d.lo.x + d.hi.x) * 0.5 - PUSH; // toward the VK side (-x)
    let lp = |y: f32, z: f32| map(d.pos + d.rot * (d.scale * Vec3::new(xm, y, z)));
    let n = dir(d.rot * Vec3::NEG_X).normalize_or_zero();
    // corners: (y, z, u, v) - retail uv (VERIFIED quad verts): u 1 at z-min, v -1 (= 0 wrapped) at the top
    let c = [(d.hi.y, d.lo.z, 1.0, 0.0), (d.lo.y, d.lo.z, 1.0, 1.0), (d.hi.y, d.hi.z, 0.0, 0.0), (d.lo.y, d.hi.z, 0.0, 1.0)];
    let vertices: Vec<ModelVertex> = c.iter().map(|&(y, z, u, v)| ModelVertex { pos: lp(y, z).to_array(), normal: n.to_array(), uv: [u, v], uv1: [u, v], uv2: [0.0; 2] }).collect(); // car131c: uv2
    let indices = vec![0, 1, 2, 2, 1, 3]; // entity pipeline has no culling: back side hidden by visible() instead
    if let Ok(mut p) = PLANES.lock() { p.push((d.texture.clone(), lp(0.0, 0.0), n)); }
    let mut min = Vec3::splat(f32::MAX);
    let mut max = Vec3::splat(f32::MIN);
    for v in &vertices { min = min.min(Vec3::from(v.pos)); max = max.max(Vec3::from(v.pos)); }
    let draws = vec![EntityDraw { first: 0, count: indices.len() as u32, texture: Some(d.texture.clone()), alpha_cutoff: CUTOFF, ..Default::default() }];
    log::info!("tag118: {} {} world quad {:.2?}..{:.2?} normal {n:.2?}", d.effect, d.texture, min, max);
    WeaponMesh { name: format!("tag118:{}", d.texture), vertices, indices, draws, min, max }
}

/// (texture, a point on the quad, front normal) of every built decal.
static PLANES: std::sync::Mutex<Vec<(String, Vec3, Vec3)>> = std::sync::Mutex::new(Vec::new());

/// tag118: a decal is one-sided (retail draws it on the wall face only). tss_intro shot 3 (t 20.3) puts the
/// camera INSIDE the wall right behind the tag (old build: looks out through the culled wall); without this the
/// back of the quad filled the screen (VERIFIED job 11751 n2_0205). `held_key` = the runtime's held-map key.
pub fn visible(held_key: &str, cam: Option<Vec3>) -> bool {
    let Some(cam) = cam else { return true };
    let Ok(p) = PLANES.lock() else { return true };
    p.iter().find(|(t, _, _)| held_key.ends_with(t.as_str())).is_none_or(|(_, q, n)| (cam - *q).dot(*n) > 0.0)
}

/// Texture of a decal from the effect's own peg (cs_<scene>_NN.peg_xbox2), keyed by the draw's texture name.
pub fn texture(assets: &sr_character::Assets, d: &Decal) -> Option<(String, Arc<sr_formats::peg::DecodedTexture>)> {
    let peg = d.effect.replace(".effect_xbox2", ".peg_xbox2");
    let t = assets.texture(&[peg.clone()], &d.texture);
    match &t {
        Some(x) => log::info!("tag118: texture {} from {peg}: {}x{}", d.texture, x.width, x.height),
        None => log::warn!("tag118: texture {} NOT found in {peg}", d.texture),
    }
    Some((d.texture.clone(), t?))
}
