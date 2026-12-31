// SPDX-License-Identifier: Apache-2.0
//! interior54: shop / crib interiors look like retail SR1.
//!
//! SHELL (STILWATER_INT54_SHELL=0 = old): interior variant chunks carry one big mesh that wraps the
//! whole room (sr_chunk04_cs instance 15: 290 tris, 1372 m2 over the full 26x15 m store, floor to
//! ceiling). Instance flag 0x80000, no static object record, UV1/UV2
//! absent or all zero, UV0 a plain 0..1 square, a placeholder material (material #9 in both,
//! `sto_hshirt1_ca.tga` / `cubiclecarpet_ca.tga`). Drawn, it z-fights the real floor/counters and
//! paints them with a stretched, blurry shirt texture ("the floor is fucked up"). Not drawn here.
//! Meaning of the mesh in retail GUESSED (shadow/occlusion shell, like the 0x10000 shadow proxies
//! whose UVs are all zero too); evidence: tests/int54_dump.rs int54_mat / int54_shell_census.
//!
//! LIGHT (STILWATER_INT54_LIGHT=0 = old): retail bb-standard_s is a multi-pass shader (ambient pass
//! with V_ambient_render, then one additive pass per light with V_light_color / lightPos /
//! Spotlight_info), and every interior chunk carries its ceiling lights as level lights
//! (sr_chunk04_cs: 7 omnis `RETRL1D_Light0x` 0.8 x (0.97,0.97,0.95), atten 2.2 -> 5.1 m, + 2 alarm
//! spots). night38 only switched level lights on 19:00-07:00 and ranked non-street lights low, so
//! shops were unlit by day. Interior lights are now always on and win the light slots while the
//! camera is inside the room. GUESSED: always-on (retail time_of_day_objects only lists street lights).
use std::sync::OnceLock;

fn env_on(name: &str) -> bool {
    std::env::var(name).as_deref() != Ok("0")
}

pub fn shell_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| env_on("STILWATER_INT54_SHELL"))
}

pub fn light_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| env_on("STILWATER_INT54_LIGHT"))
}

/// Interior variant chunk (shops, cribs, clubs ...: the interiors table).
pub fn is_interior(lname: &str) -> bool {
    crate::interiors::find(lname.trim_end_matches(".bbchunk_xbox2")).is_some()
}

/// The room-wrapping placeholder shell (see module doc).
pub fn is_shell(chunk: &sr_chunk::Chunk, m: &sr_chunk::ChunkMesh) -> bool {
    let inst = m.instance;
    let Some(i) = chunk.instances.get(inst) else { return false };
    if i.flags & 0x80000 == 0 || chunk.objects.iter().any(|o| o.instance == Some(inst)) {
        return false;
    }
    if m.submeshes.is_empty() {
        return false;
    }
    // Spans most of the chunk box (census over all 113 interior chunks: only sr_chunk04_cs instance 15
    // matches every condition; 1496 smaller 0x80000/plain-UV meshes are real props and stay).
    let span = |k: usize| (m.bounds_max[k] - m.bounds_min[k]) / (chunk.bounds_max[k] - chunk.bounds_min[k]).abs().max(1e-3);
    if span(0) < 0.5 || span(2) < 0.5 {
        return false;
    }
    m.uvs1.iter().chain(m.uvs2.iter()).all(|u| u[0] == 0.0 && u[1] == 0.0)
        && m.uvs.iter().all(|u| (0.0..=1.0).contains(&u[0]) && (-1.0..=0.0).contains(&u[1]))
}

/// world121 (#54, STILWATER_BOX121, default ON; =0 old): Friendly Fire (sr_chunk02_gunshop) draws a grey 12-tri box
/// (Liq_DDLight02_me / Liq_DDGlass02_gl / Liq_DDWhtPnt01_co, instance flags exactly 0x80000, no static object record)
/// around each of its 9 named hanging lamps GSaLtHang01-09 (LampShadeA01_tm + BulbAA01_gl, real objects with UV1):
/// the lamps are hidden inside opaque cubes (job render12 12401 W119 dump, VERIFIED data). Two fixtures in one spot
/// cannot both be retail; the unnamed 0x80000 one is not drawn here (same family as the s106 rust sheets / int54 shell,
/// GUESSED). Rule: interior chunk, flags == 0x80000, no object, 36 indices, and the box encloses the centre of a mesh
/// that HAS a static object record.
pub fn box121_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BOX121").map(|v| v == "1").unwrap_or(false) /* coord121: default OFF until church/liquor LOOKED */)
}

fn box121_cut(chunk: &sr_chunk::Chunk) -> Vec<bool> {
    let named: Vec<bool> = chunk.meshes.iter().map(|m| chunk.objects.iter().any(|o| o.instance == Some(m.instance))).collect();
    chunk.meshes.iter().enumerate().map(|(k, m)| {
        let Some(i) = chunk.instances.get(m.instance) else { return false };
        if i.flags != 0x80000 || named[k] || m.indices.len() != 36 {
            return false;
        }
        let (lo, hi) = (m.bounds_min, m.bounds_max);
        chunk.meshes.iter().enumerate().any(|(j, n)| {
            j != k && named[j] && n.instance != m.instance && (0..3).all(|a| {
                let c = (n.bounds_min[a] + n.bounds_max[a]) * 0.5;
                c > lo[a] - 0.05 && c < hi[a] + 0.05
            })
        })
    }).collect()
}

/// int165 LAMP165 (#54 USER s119 'no lights inside the shop', STILWATER_LAMP165, default ON; =0 old): Friendly Fire
/// (sr_chunk02_gunshop) has 9 hanging lamps GSaLtHang01-09 (LampShadeA01 + BulbAA01_gl) but its only level lights are 2
/// red alarm spots (world121 / world128 dump, VERIFIED data), so the room has no light source. Interior chunks whose
/// level lights contain NO omni get one omni at every named lamp bulb (submesh texture *bulb*), with the retail values of
/// the sr_chunk04_cs ceiling omnis RETRL1D_Light0x (0.8 x (0.97,0.97,0.95), linear 2.2 -> 5.1 m, VERIFIED there;
/// using them for bulbs is GUESSED). Chunks with real ceiling omnis are unchanged (night38::apply skips the extras).
pub fn lamp165_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| env_on("STILWATER_LAMP165"))
}

fn lamps165(chunk: &sr_chunk::Chunk, name: &str) { // int165
    let lname = name.to_ascii_lowercase();
    if !lamp165_on() || !is_interior(&lname) {
        return;
    }
    let mut at: Vec<glam::Vec3> = Vec::new();
    for m in &chunk.meshes {
        if !chunk.objects.iter().any(|o| o.instance == Some(m.instance)) {
            continue;
        }
        for s in &m.submeshes {
            let bulb = s.texture.and_then(|t| chunk.texture_name(t)).is_some_and(|n| n.to_ascii_lowercase().contains("bulb"));
            if !bulb {
                continue;
            }
            let a = s.first_index as usize;
            let b = (a + s.index_count as usize).min(m.indices.len());
            let (mut lo, mut hi) = (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN));
            for &q in &m.indices[a..b] {
                if let Some(v) = m.positions.get(q as usize) {
                    lo = lo.min(glam::Vec3::from(*v));
                    hi = hi.max(glam::Vec3::from(*v));
                }
            }
            if lo.x > hi.x || (hi - lo).length() > 1.5 {
                continue; // no tris / not a single bulb
            }
            let c = (lo + hi) * 0.5;
            if !at.iter().any(|p| p.distance(c) < 0.5) {
                at.push(c);
            }
        }
    }
    at.truncate(24);
    if at.is_empty() {
        return;
    }
    let stem = lname.trim_end_matches(".bbchunk_xbox2");
    log::info!("lamp165: {stem}: {} bulb lamp(s) {:.1?}", at.len(), at.iter().take(12).map(|p| [p.x, p.y, p.z]).collect::<Vec<_>>());
    let v = at.into_iter().map(|p| crate::night38::Lamp {
        pos: p - glam::Vec3::Y * 0.1,
        dir: glam::Vec3::NEG_Y,
        color: glam::Vec3::new(0.97, 0.97, 0.95) * 0.8,
        spot: false,
        cos_inner: 0.0,
        cos_outer: 0.0,
        start: 2.2,
        end: 5.1,
        street: false,
        offset: 0.0,
        interior: true,
        street169: false, // night169
    }).collect();
    crate::night38::set_extra165(&format!("{stem}.bbchunk_xbox2"), v);
}

/// chunk.rs hook: drop the shell meshes of interior chunks.
pub fn extract(chunk: &mut sr_chunk::Chunk, name: &str) {
    lamps165(chunk, name); // int165 LAMP165 (#54)
    if box121_on() && is_interior(&name.to_ascii_lowercase()) { // world121 (#54)
        let cut = box121_cut(chunk);
        let n = cut.iter().filter(|c| **c).count();
        if n > 0 {
            let mut k = 0;
            chunk.meshes.retain(|_| { k += 1; !cut[k - 1] });
            log::info!("box121: {name}: {n} unnamed 0x80000 box(es) around named objects not drawn");
        }
    }
    if !shell_on() || !is_interior(&name.to_ascii_lowercase()) {
        return;
    }
    let before = chunk.meshes.len();
    let cut: Vec<bool> = chunk.meshes.iter().map(|m| is_shell(chunk, m)).collect();
    let mut k = 0;
    chunk.meshes.retain(|_| {
        k += 1;
        !cut[k - 1]
    });
    if chunk.meshes.len() != before {
        log::info!("int54: {name}: {} room shell mesh(es) not drawn", before - chunk.meshes.len());
    }
}
