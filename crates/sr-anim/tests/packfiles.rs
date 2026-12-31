// SPDX-License-Identifier: Apache-2.0
//! Parses every rig / anim / cmesh in `$SR1_PACKFILES` (skipped when unset).

use sr_anim::{Anim, Rig, skin};
use sr_formats::vpp::PackSet;

fn packs() -> Option<PackSet> {
    std::env::var_os("SR1_PACKFILES")?;
    PackSet::open_default().ok()
}

#[test]
fn all_rigs() {
    let Some(packs) = packs() else { return };
    let (mut ok, mut total, mut worst_inv) = (0, 0, 0f32);
    let mut tags = 0;
    for (a, e) in packs.by_extension("rig_xbox2") {
        total += 1;
        let data = a.read(e).unwrap();
        match Rig::parse(&data) {
            Ok(rig) => {
                ok += 1;
                tags += rig.tags.len();
                assert_eq!(rig.main_bone_count + rig.secondary_bone_count, rig.bones.len(), "{}", e.name);
                for (p, b) in rig.bind_positions().iter().zip(&rig.bones) {
                    worst_inv = worst_inv.max((*p + b.inv_bind_translation).abs().max_element());
                }
            }
            Err(err) => eprintln!("rig {}: {err}", e.name),
        }
    }
    println!("rigs: {ok}/{total} parsed, {tags} tags, max |bind + inv_bind| = {worst_inv:.2e}");
    assert_eq!(ok, total);
    assert!(worst_inv < 1e-3);
}

#[test]
fn all_anims() {
    let Some(packs) = packs() else { return };
    let (mut ok, mut total, mut tracks, mut layout_ok, mut motion, mut weights) = (0, 0, 0, 0, 0, 0);
    let mut max_norm_err = 0f32;
    let mut versions = std::collections::BTreeMap::new();
    for (a, e) in packs.by_extension("anim_xbox2") {
        total += 1;
        let data = a.read(e).unwrap();
        let anim = match Anim::parse(&data) {
            Ok(x) => x,
            Err(err) => {
                eprintln!("anim {}: {err}", e.name);
                continue;
            }
        };
        ok += 1;
        *versions.entry(anim.version).or_insert(0) += 1;
        motion += anim.motion.is_some() as usize;
        // Track layout check: every track must end where the next one starts
        // (or at the motion track / end of file).
        let mut starts: Vec<usize> = Vec::new();
        let r = sr_formats::bytes::Reader::new(&data);
        let base = 0x48 + if anim.flags & 16 != 0 { 8 } else { 0 } + 4 * anim.bone_count;
        for s in 0..=anim.slot_count {
            starts.push(r.peek_u32(base + 4 * s).unwrap() as usize);
        }
        starts.push(data.len());
        if let Some(aux) = &anim.aux {
            starts.push(aux.offset as usize); // face16: AuxBlock
        }
        starts.sort();
        for (b, t) in anim.tracks.iter().enumerate() {
            let Some(t) = t else { continue };
            tracks += 1;
            weights += !t.weights.is_empty() as usize;
            let off = r.peek_u32(base + 4 * b).unwrap() as usize;
            let next = starts.iter().copied().find(|&s| s > off).unwrap_or(data.len());
            if t.end == next {
                layout_ok += 1;
            } else if layout_ok < 5 {
                eprintln!("{} bone {b}: end {:#x} next {next:#x}", e.name, t.end);
            }
            for q in &t.rotations {
                max_norm_err = max_norm_err.max((q.length() - 1.0).abs());
            }
            assert!(t.rot_times.windows(2).all(|w| w[0] <= w[1]), "{} bone {b}", e.name);
        }
    }
    println!(
        "anims: {ok}/{total} parsed {versions:?}; {tracks} tracks, {layout_ok} end exactly at the next \
         track; {weights} with weight keys; {motion} with motion track; max |q|-1 = {max_norm_err:.4}"
    );
    assert_eq!(ok, total);
}

#[test]
fn cmesh_skin() {
    let Some(packs) = packs() else { return };
    let (mut total, mut skinned, mut sum_ok, mut verts) = (0, 0, 0, 0);
    for (a, e) in packs.by_extension("cmesh_xbox2") {
        total += 1;
        let data = a.read(e).unwrap();
        let Ok(mesh) = sr_formats::mesh::parse(&data) else { continue };
        let Some(lod) = mesh.lods.first() else { continue };
        if let Some(sv) = skin::skin_vertices(&data, lod) {
            skinned += 1;
            verts += sv.len();
            let good = sv.iter().filter(|v| v.weights.iter().map(|&w| w as u32).sum::<u32>() == 255).count();
            let maxb = sv.iter().flat_map(|v| v.bones).max().unwrap_or(0);
            let mut hist = std::collections::BTreeMap::new();
            for v in &sv {
                *hist.entry(v.weights.iter().map(|&w| w as u32).sum::<u32>()).or_insert(0) += 1;
            }
            println!("    weight sums {hist:?} e.g. {:?}", &sv[..3.min(sv.len())]);
            println!("  {} stride {} attrs {} verts {} sum255 {good} max bone {maxb}", e.name, lod.stride, lod.attributes, sv.len());
            sum_ok += (good == sv.len()) as usize;
        } else {
            println!("  {} stride {} attrs {} not skinned", e.name, lod.stride, lod.attributes);
        }
    }
    println!("cmesh: {total} files, {skinned} skinned LOD0, {sum_ok} with all weights summing to 255, {verts} vertices");
}
