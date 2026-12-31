// SPDX-License-Identifier: Apache-2.0
//! app143: facts for SR1 clothing / tattoos (pc_body decal slots, tattoo textures, variant material names).
//! Run: `cargo test --release -p sr-character --test app143_dump -- --ignored --nocapture`.
use sr_character::{Assets, cmesh, xbox_name};
use std::collections::{BTreeMap, BTreeSet};

fn crc(s: &str) -> u32 {
    sr_hash::volition_crc(s.to_ascii_lowercase().as_bytes())
}

fn png(path: &std::path::Path, w: usize, h: usize, rgba: &[u8]) {
    let file = std::fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().and_then(|mut w| w.write_image_data(rgba)).unwrap();
}

#[test]
#[ignore]
fn app143_body() {
    let Ok(a) = Assets::open_default() else { return };
    let mut names: BTreeMap<u32, String> = BTreeMap::new();
    for base in ["back", "chest", "left_shoulder", "left_forearm", "left_leg", "right_shoulder", "right_forearm", "right_leg", "body", "head", "hands", "torso", "pc_body", "pc_head", "skin"] {
        names.insert(crc(base), base.into());
    }
    for m in ["Decal_Map", "Decal_Map_1", "Decal_Map_2", "Decal_Map_3", "Diffuse_Map", "Normal_Map", "Specular_Map", "Detail_Map"] {
        names.insert(crc(m), m.into());
        for s in ["TilingU", "TilingV", "OffsetU", "OffsetV", "Tiling_U", "Tiling_V", "Offset_U", "Offset_V", "Opacity", "Tiling", "Offset", "Saturation", "Luminosity", "Alpha", "Color", "Amount"] {
            names.insert(crc(&format!("{m}_{s}")), format!("{m}_{s}"));
        }
    }
    for s in ["Diffuse_Color", "Specular_Color", "Specular_Alpha", "Specular_Power", "Decal_Opacity", "Tattoo_Opacity"] {
        names.insert(crc(s), s.into());
    }
    let nm = |h: u32| names.get(&h).cloned().unwrap_or_else(|| format!("{h:08x}"));
    let bytes = a.read("pc_body.cmesh_xbox2").unwrap();
    let m = cmesh::parse(&bytes).unwrap();
    println!("textures {:?}", m.texture_names);
    for (i, mat) in m.materials.iter().enumerate() {
        println!("mat {i} {} shader {:08x}", nm(mat.id), mat.shader);
        for (h, t) in &mat.textures {
            println!("    tex {} = {:?}", nm(*h), m.texture_names.get(*t));
        }
        for (h, v) in &mat.constants {
            println!("    const {} = {v:?}", nm(*h));
        }
    }
    let s = &m.submeshes[0];
    println!("sub0 stride {} attrs {} uv_sets {}", s.stride, s.attributes, s.uv_sets);
    let base = s.vertex_offset.unwrap();
    let uv_at = s.stride - 4 * s.attributes as usize;
    let vs = m.vertices(&bytes, 0).unwrap();
    let strip = m.strip(&bytes, 0).unwrap();
    for r in &s.regions {
        for it in &r.items {
            let idx: BTreeSet<u16> = strip[it.first_index as usize..(it.first_index + it.index_count) as usize].iter().copied().collect();
            let mut lo = [f32::MAX; 3];
            let mut hi = [f32::MIN; 3];
            let mut u = vec![[f32::MAX, f32::MAX, f32::MIN, f32::MIN]; s.attributes as usize];
            for &i in &idx {
                let v = &vs[i as usize];
                for k in 0..3 {
                    lo[k] = lo[k].min(v.position[k]);
                    hi[k] = hi[k].max(v.position[k]);
                }
                for (k, e) in u.iter_mut().enumerate() {
                    let o = base + i as usize * s.stride + uv_at + 4 * k;
                    let x = i16::from_be_bytes([bytes[o], bytes[o + 1]]) as f32 / 1024.0;
                    let y = i16::from_be_bytes([bytes[o + 2], bytes[o + 3]]) as f32 / 1024.0;
                    *e = [e[0].min(x), e[1].min(y), e[2].max(x), e[3].max(y)];
                }
            }
            println!("region {} mat {} ({}) n {} lo {lo:.2?} hi {hi:.2?} uv {u:.3?}", r.id, it.material, nm(m.materials[it.material as usize].id), it.index_count);
        }
    }
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out/s143/app143/tex");
    let _ = std::fs::create_dir_all(&out);
    let pegs = vec!["pc_body.peg_xbox2".to_string()];
    for t in &m.texture_names {
        if let Some(d) = a.texture(&pegs, t) {
            png(&out.join(format!("{}.png", t.replace('.', "_"))), d.width, d.height, &d.rgba);
        } else {
            println!("no tex {t}");
        }
    }
    for t in ["pctat_dragon1", "pctat_8ball", "pctat_8ball_left", "pctat_tribal10", "pctat_dragon3", "pctat_b_aztbird1", "pctat_count", "pctat_cherry1"] {
        let peg = format!("{t}.peg_xbox2");
        let Ok(b) = a.read(&peg) else { println!("no peg {peg}"); continue };
        for e in sr_formats::peg::entries(&b).unwrap() {
            let d = sr_formats::peg::decode(&b, &e).unwrap();
            let mut mm = [[255u8, 0u8]; 4];
            for p in d.rgba.chunks(4) {
                for k in 0..4 {
                    mm[k] = [mm[k][0].min(p[k]), mm[k][1].max(p[k])];
                }
            }
            println!("{peg}: {} {}x{} fmt {} minmax {mm:?} corner {:?}", e.name, d.width, d.height, e.format, &d.rgba[..4]);
            png(&out.join(format!("{t}.png")), d.width, d.height, &d.rgba);
        }
    }
}

/// Which variant strings are material names as written, which are lists of names.
#[test]
#[ignore]
fn app143_variants() {
    let Ok(a) = Assets::open_default() else { return };
    let t = a.tables.get("customization_items").unwrap();
    let mut cache: BTreeMap<String, Option<(Vec<u32>, Vec<u32>, Vec<String>, usize)>> = BTreeMap::new();
    let (mut full, mut split, mut bad, mut nomesh) = (0, 0, BTreeMap::<String, usize>::new(), BTreeSet::new());
    let mut notex: BTreeSet<String> = BTreeSet::new();
    let mut pegs = vec!["always_loaded.peg_xbox2".to_string()];
    let _ = &mut pegs;
    for r in t.records() {
        let cat = r.text_at("Category").unwrap_or("").to_string();
        if cat == "Tattoo" { continue; }
        let vars: Vec<String> = r.child("Variants").map(|v| v.children_named("Variant").filter_map(|x| x.text_at("Variant_Name")).map(str::to_string).collect()).unwrap_or_default();
        for w in r.child("Wear_Options").map(|v| v.children_named("Wear_Option").collect::<Vec<_>>()).unwrap_or_default() {
            let mesh = w.text_at("Mesh_Name").unwrap_or("").to_ascii_lowercase();
            if mesh.ends_with("peg_pc") { continue; }
            let file = xbox_name(&mesh, "cmesh_xbox2");
            let e = cache.entry(file.clone()).or_insert_with(|| {
                let b = a.read(&file).ok()?;
                let m = cmesh::parse(&b).ok()?;
                let used: BTreeSet<u16> = m.submeshes[0].regions.iter().flat_map(|r| r.items.iter().map(|i| i.material)).chain(m.submeshes[0].batches.iter().map(|b| b.material)).collect();
                let hashes: BTreeSet<u32> = used.iter().flat_map(|&i| m.materials[i as usize].textures.iter().map(|t| t.0)).collect();
                for &i in &used {
                    let mat = &m.materials[i as usize];
                    if ![0x69b4_8f91u32, 0x12cb_5c0b, 0x3a86_3498, 0xe0a9_5c45].iter().any(|h| mat.texture(*h).is_some()) {
                        notex.insert(format!("{file} {:08x} shader {:08x} {:?}", mat.id, mat.shader, mat.textures.iter().map(|t| format!("{:08x}={}", t.0, m.texture_names[t.1])).collect::<Vec<_>>()));
                    }
                }
                Some((m.materials.iter().map(|m| m.id).collect(), hashes.into_iter().collect(), m.texture_names.clone(), m.submeshes.len()))
            });
            let Some((ids, ..)) = e else { nomesh.insert(format!("{cat}: {file}")); continue };
            for v in &vars {
                if ids.contains(&crc(v)) { full += 1; continue; }
                let toks: Vec<&str> = v.split(' ').collect();
                let hit = toks.iter().filter(|t| ids.contains(&crc(t))).count();
                if toks.len() > 1 && hit == toks.len() { split += 1; } else { *bad.entry(format!("{cat} {file} '{v}' {hit}/{}", toks.len())).or_default() += 1; }
            }
        }
    }
    println!("full {full} split {split} bad {} nomesh {nomesh:?}", bad.len());
    for b in bad.keys().take(80) { println!("BAD {b}"); }
    for b in notex.iter().take(120) { println!("NODIFF {b}"); }
}

/// Writes the retail string table next to the shots (read by the notes / python tools).
#[test]
#[ignore]
fn app143_strings() {
    let Ok(a) = Assets::open_default() else { return };
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out/s143/app143");
    if let Ok(b) = a.read("US_Strings.txt") {
        std::fs::write(out.join("US_Strings.txt"), b).unwrap();
    }
}

/// fix144b (app143 open bug: every baseball cap style shows PURPLE): the cap records, their variant strings and the cap
/// meshes' materials / regions (which range holds which colour, which VIDs).
#[test]
fn caps144() {
    let Ok(a) = Assets::open_default() else { println!("caps144: no assets"); return };
    let t = a.tables.get("customization_items").unwrap();
    fn dump(e: &sr_tables::Element, d: usize, out: &mut String) {
        if d > 5 { return; }
        out.push_str(&format!("{}{}={}\n", "  ".repeat(d), e.name, e.text.trim()));
        for c in &e.children { dump(c, d + 1, out); }
    }
    let mut meshes = BTreeSet::new();
    for r in t.records() {
        let nm = r.text_at("Name").unwrap_or("").to_ascii_lowercase();
        if !(nm.contains("baseball") || nm.contains("cap")) { continue; }
        let mut s = String::new();
        dump(r, 0, &mut s);
        println!("caps144 RECORD {nm}\n{s}");
        for w in r.child("Wear_Options").map(|v| v.children_named("Wear_Option").collect::<Vec<_>>()).unwrap_or_default() {
            if let Some(m) = w.text_at("Mesh_Name") { meshes.insert(m.to_ascii_lowercase()); }
        }
    }
    for mesh in meshes.iter().take(6) {
        let file = xbox_name(mesh, "cmesh_xbox2");
        let Ok(b) = a.read(&file) else { println!("caps144 {file}: not read"); continue };
        let Ok(m) = cmesh::parse(&b) else { println!("caps144 {file}: not parsed"); continue };
        println!("caps144 MESH {file}: {} materials, {} submeshes, {} variant records", m.materials.len(), m.submeshes.len(), m.variant_records.len());
        for (i, mat) in m.materials.iter().enumerate() {
            println!("  mat {i} id {:08x} tint {:?} tex {:?}", mat.id, mat.constant(cmesh::TINT_HASH), mat.textures.iter().map(|t| m.texture_names[t.1].clone()).collect::<Vec<_>>());
            if i < 3 || i == 6 { println!("    consts {:?}", mat.constants.iter().map(|(h, v)| format!("{h:08x}={v:.3?}")).collect::<Vec<_>>()); }
        }
        for r in &m.submeshes[0].regions { println!("  region vid {} items {:?}", r.id, r.items.iter().map(|b| (b.first_index, b.index_count, b.material)).collect::<Vec<_>>()); }
        println!("  batches {:?}", m.submeshes[0].batches.iter().map(|b| (b.first_index, b.index_count, b.material)).collect::<Vec<_>>());
        for v in &m.variant_records { println!("  vrec mat {:08x} param {:08x} values {:?}", v.material_id, v.param, v.values); }
    }
    // fix144b CAPS144: which clothing meshes the rule touches (one 03e0b860 value on all materials, 51bafab3 differs)
    let mut hit = Vec::new();
    let mut seen = BTreeSet::new();
    for r in t.records() {
        for w in r.child("Wear_Options").map(|v| v.children_named("Wear_Option").collect::<Vec<_>>()).unwrap_or_default() {
            let Some(mn) = w.text_at("Mesh_Name") else { continue };
            let file = xbox_name(&mn.to_ascii_lowercase(), "cmesh_xbox2");
            if !seen.insert(file.clone()) { continue; }
            let Ok(b) = a.read(&file) else { continue };
            let Ok(m) = cmesh::parse(&b) else { continue };
            let key = |h: u32| { let mut v: Vec<[u32; 3]> = m.materials.iter().filter_map(|x| x.constant(h)).map(|c| [c[0].to_bits(), c[1].to_bits(), c[2].to_bits()]).collect(); v.sort_unstable(); v.dedup(); v.len() };
            if key(cmesh::TINT_HASH) == 1 && key(0x51ba_fab3) > 1 { hit.push(file); }
        }
    }
    println!("caps144 RULE meshes {} of {}: {:?}", hit.len(), seen.len(), hit);
    for n in ["cap_black", "cap_green", "cap_purple", "cap_gray", "bill_gray", "bill_black", "default"] { println!("caps144 crc {n} {:08x}", crc(n)); }
}
