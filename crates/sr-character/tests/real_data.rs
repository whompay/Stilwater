// SPDX-License-Identifier: Apache-2.0
//! Runs over the real game files when `SR1_PACKFILES` is set (skipped otherwise).

use sr_character::{Assets, Character, cmesh};

fn assets() -> Option<Assets> {
    std::env::var("SR1_PACKFILES").ok()?;
    Assets::open_default().ok()
}

#[test]
fn every_cmesh_parses_exactly() {
    let Some(a) = assets() else { return };
    let mut seen = std::collections::HashSet::new();
    let (mut total, mut ok, mut exact, mut skinned) = (0, 0, 0, 0);
    let mut fails = Vec::new();
    let mut foreign = Vec::new();
    for (arc, e) in a.packs.by_extension("cmesh_xbox2") {
        if !seen.insert(e.name.to_ascii_lowercase()) {
            continue;
        }
        total += 1;
        let Ok(bytes) = arc.read(e) else {
            fails.push(format!("{}: read", e.name));
            continue;
        };
        // Three leftovers are little-endian version-26 meshes (magic bytes
        // D0 0D 4B 42); no character.xtbl entry uses them.
        if bytes.starts_with(&[0xd0, 0x0d, 0x4b, 0x42]) {
            foreign.push(e.name.clone());
            continue;
        }
        match cmesh::parse(&bytes) {
            Ok(m) => {
                ok += 1;
                if m.end == bytes.len() {
                    exact += 1;
                } else {
                    fails.push(format!("{}: end {} != {}", e.name, m.end, bytes.len()));
                }
                if m.submeshes.first().is_some_and(|s| s.is_skinned()) {
                    skinned += 1;
                }
                for s in 0..m.submeshes.len() {
                    if m.submeshes[s].vertex_offset.is_some() && m.vertices(&bytes, s).is_err() {
                        fails.push(format!("{}: vertices of submesh {s}", e.name));
                    }
                }
            }
            Err(err) => fails.push(format!("{}: {err}", e.name)),
        }
    }
    for f in fails.iter().take(20) {
        println!("  {f}");
    }
    let v28 = total - foreign.len();
    println!(
        "sr-character: {ok}/{v28} v28 cmesh parse, {exact}/{v28} end exactly at EOF, {skinned} skinned; {} little-endian v26 skipped {foreign:?}",
        foreign.len()
    );
    assert_eq!(ok, v28);
    assert_eq!(exact, v28);
}

#[test]
fn presets_assemble() {
    let Some(a) = assets() else { return };
    for preset in ["player", "VK_X_M_Thug1-01", "TS_X_M_Thug1-01", "LC_X_M_Thug1-01", "WR_X_M_Thug1-01", "PD_X_M_GenericYoung-01"] {
        let ch = Character::assemble(&a, preset).unwrap_or_else(|e| panic!("{preset}: {e}"));
        let tex = ch.load_textures(&a);
        let names = ch.texture_names();
        let bones = ch.rig.bones.len();
        let mut tris = 0;
        for p in &ch.parts {
            tris += p.indices.len() / 3;
            assert!(p.indices.iter().all(|&i| (i as usize) < p.vertices.len()));
            assert!(p.vertices.iter().all(|v| v.joints.iter().zip(v.weights).all(|(&j, w)| w == 0.0 || (j as usize) < bones)));
        }
        println!("{preset}: {} parts, {tris} tris, textures {}/{}", ch.parts.len(), tex.len(), names.len());
        assert!(tris > 1000);
    }
}

#[test]
fn body_slider_morph_names() {
    let Some(a) = assets() else { return };
    let Ok(bytes) = a.read("pc_body_pc.morph_xbox2") else { return };
    let m = sr_morph::MorphFile::parse(&bytes).expect("morph");
    let hashes: Vec<u32> = m.sections[0].targets.iter().map(|t| t.name_hash).collect();
    for name in ["muscle", "fat", "Muscle", "Fat", "body_muscle", "body_fat", "length"] {
        let crc = sr_hash::volition_crc(name.as_bytes());
        let vh = sr_hash::volition_hash(name.as_bytes());
        println!("{name}: crc {} hash {}", hashes.contains(&crc), hashes.contains(&vh));
    }
    println!("pc_body_pc: {} targets, first hashes {:08x?}", hashes.len(), &hashes[..hashes.len().min(6)]);
}

// people12: dump the regions of the player body and default outfit (centroid, bbox, top bones).
#[test]
#[ignore]
fn people12_dump_regions() {
    let Some(a) = assets() else { return };
    let rig = a.rig("pc.rig_xbox2").or_else(|_| a.rig("PC.rig_xbox2")).ok();
    for name in ["cunds_tshirt_th", "pd_x_m_genericyoung-01", "cbotm_casbagypant_nh", "cundw_boxers", "csock_low", "cshoe_sneakers"] {
        let file = format!("{name}.cmesh_xbox2");
        let Ok(bytes) = a.read(&file) else { println!("{file}: missing"); continue };
        let m = cmesh::parse(&bytes).unwrap();
        let sub = &m.submeshes[0];
        let verts = m.vertices(&bytes, 0).unwrap();
        let strip = m.strip(&bytes, 0).unwrap();
        println!("== {name}: {} verts, {} regions, {} batches, materials {:?}", verts.len(), sub.regions.len(), sub.batches.len(),
            m.materials.iter().map(|x| format!("{:08x}", x.id)).collect::<Vec<_>>());
        for mm in &m.materials {
            println!("  mat {:08x} shader {:08x} tint {:?} tex {:?}", mm.id, mm.shader, mm.constant(cmesh::TINT_HASH),
                mm.textures.iter().map(|(h, i)| format!("{h:08x}:{}", m.texture_names.get(*i).cloned().unwrap_or_default())).collect::<Vec<_>>());
        }
        for vr in &m.variant_records {
            println!("  variant_record mat {:08x} param {:08x} values {:?}", vr.material_id, vr.param, vr.values);
        }
        for r in &sub.regions {
            let mut tri = Vec::new();
            for it in &r.items { cmesh::strip_to_list(&strip, it.first_index as usize, it.index_count as usize, &mut tri); }
            let (mut lo, mut hi, mut sum, mut n) = ([9f32; 3], [-9f32; 3], [0f32; 3], 0usize);
            let mut bones: std::collections::HashMap<u8, f32> = Default::default();
            for &i in &tri {
                let Some(v) = verts.get(i as usize) else { continue };
                for k in 0..3 { lo[k] = lo[k].min(v.position[k]); hi[k] = hi[k].max(v.position[k]); sum[k] += v.position[k]; }
                n += 1;
                for k in 0..4 { *bones.entry(v.bones[k]).or_default() += v.weights[k] as f32; }
            }
            let mut b: Vec<_> = bones.into_iter().collect();
            b.sort_by(|x, y| y.1.partial_cmp(&x.1).unwrap());
            let bn = |i: u8| rig.as_ref().and_then(|r| r.bones.get(i as usize)).map(|b| b.name.clone()).unwrap_or(format!("#{i}"));
            let top: Vec<String> = b.iter().take(4).map(|(i, w)| format!("{}:{:.0}%", bn(*i), 100.0 * w / (n as f32 * 255.0))).collect();
            let n1 = n.max(1) as f32;
            println!("  region id {:>3} unk {:>3} items {:>2} tris {:>5} c ({:.2},{:.2},{:.2}) x[{:.2},{:.2}] y[{:.2},{:.2}] z[{:.2},{:.2}] mats {:?} bones {}",
                r.id, r.unknown, r.items.len(), tri.len() / 3, sum[0] / n1, sum[1] / n1, sum[2] / n1, lo[0], hi[0], lo[1], hi[1], lo[2], hi[2],
                r.items.iter().map(|i| i.material).collect::<Vec<_>>(), top.join(" "));
        }
    }
}

// look25: dump every material (shader, id, all textures + constants) of the eye / head / hair meshes.
#[test]
#[ignore]
fn look25_dump_materials() {
    let Some(a) = assets() else { return };
    let names = std::env::var("LOOK25_MESHES").unwrap_or_else(|_| "pc_eyeballs,pc_body,htop_ponytail,htop_fuzzymohawk,htop_fuzzymowhawkb,htop_forward,htop_shortclippered".into());
    for name in names.split(',') {
        let file = format!("{name}.cmesh_xbox2");
        let Ok(bytes) = a.read(&file) else { println!("LOOK25 {file}: missing"); continue };
        let m = cmesh::parse(&bytes).unwrap();
        println!("LOOK25 == {name}: textures {:?}", m.texture_names);
        for mm in &m.materials {
            println!("LOOK25   mat {:08x} shader {:08x}", mm.id, mm.shader);
            for (h, i) in &mm.textures { println!("LOOK25     tex {h:08x} {}", m.texture_names.get(*i).cloned().unwrap_or_default()); }
            for (h, v) in &mm.constants { println!("LOOK25     const {h:08x} {v:?}"); }
        }
        for vr in &m.variant_records { println!("LOOK25   variant_record mat {:08x} param {:08x} values {:?}", vr.material_id, vr.param, vr.values); }
        for (si, sub) in m.submeshes.iter().enumerate().take(1) {
            for r in &sub.regions { println!("LOOK25   sub{si} region id {} items mats {:?}", r.id, r.items.iter().map(|i| i.material).collect::<Vec<_>>()); }
        }
    }
    for v in ["eyes_blue","eyes_brown","eyes_darkblue","eyes_darkbrown","eyes_green","eyes_gray","eyes_hazel","eyes_lightblue"] { println!("LOOK25 crc {v} {:08x}", sr_hash::volition_crc(v.as_bytes())); }
}

// look25: LOOK25_TEX="peg:texture,peg:texture" -> out/look25/tex_<texture>.ppm (rgb) + _a.pgm (alpha) for inspection.
#[test]
#[ignore]
fn look25_dump_textures() {
    let Some(a) = assets() else { return };
    let list = std::env::var("LOOK25_TEX").unwrap_or_default();
    let dir = std::env::var("LOOK25_OUT").unwrap_or_else(|_| "out/look25".into());
    let _ = std::fs::create_dir_all(&dir);
    for item in list.split(',').filter(|s| !s.is_empty()) {
        let Some((peg, tex)) = item.split_once(':') else { continue };
        let Some(t) = a.texture(&[peg.to_string()], tex) else { println!("LOOK25T {item}: missing"); continue };
        let (w, h) = (t.width as usize, t.height as usize);
        let mut rgb = format!("P6\n{w} {h}\n255\n").into_bytes();
        let mut al = format!("P5\n{w} {h}\n255\n").into_bytes();
        let mut sum = [0u64; 4];
        for p in t.rgba.chunks_exact(4) {
            rgb.extend_from_slice(&p[..3]);
            al.push(p[3]);
            for k in 0..4 { sum[k] += p[k] as u64; }
        }
        let n = (w * h).max(1) as u64;
        println!("LOOK25T {item}: {w}x{h} mean rgba {:?}", sum.map(|s| s / n));
        let stem = tex.trim_end_matches(".tga").to_ascii_lowercase();
        std::fs::write(format!("{dir}/tex_{stem}.ppm"), rgb).unwrap();
        std::fs::write(format!("{dir}/tex_{stem}_a.pgm"), al).unwrap();
    }
}

// look26: raw attribute dwords (as s16/1024 pairs) of submesh 0 of hair meshes ->
// out/look26/uv_<mesh>.txt, to test which dword is the hair texture UV.
#[test]
#[ignore]
fn look26_hair_uv() {
    let Some(a) = assets() else { return };
    let _ = std::fs::create_dir_all("out/look26");
    for name in ["htop_ponytail", "htop_shortclippered", "htop_forward"] {
        let Ok(bytes) = a.read(&format!("{name}.cmesh_xbox2")) else { continue };
        let m = cmesh::parse(&bytes).unwrap();
        let s = &m.submeshes[0];
        println!("LOOK26 {name} stride {} attributes {} uv_sets {} verts {} skinned {} batches {:?}", s.stride, s.attributes, s.uv_sets, s.vertex_count, s.is_skinned(), s.batches.iter().map(|b| b.material).collect::<Vec<_>>());
        let Some(base) = s.vertex_offset else { continue };
        let mut out = String::new();
        for v in 0..s.vertex_count {
            let b = base + v * s.stride;
            let words: Vec<String> = (0..s.stride / 2).map(|k| { let o = b + k * 2; format!("{}", i16::from_be_bytes([bytes[o], bytes[o + 1]])) }).collect();
            out += &words.join(" ");
            out += "\n";
        }
        std::fs::write(format!("out/look26/uv_{name}.txt"), out).unwrap();
    }
}
