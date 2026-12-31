// SPDX-License-Identifier: Apache-2.0
//! Export one or more chunks (merged, world space) to OBJ + MTL, plus each
//! referenced diffuse texture decoded from the matching `.peg_xbox2` as
//! `<name>.rgba` (u32 LE width, u32 LE height, RGBA8 rows).
//!
//! usage: chunk_obj <out_dir> <out_name> <file.bbchunk_xbox2>...

use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("usage: chunk_obj <out_dir> <out_name> <file.bbchunk_xbox2>...");
        std::process::exit(2);
    }
    let out = Path::new(&args[1]);
    std::fs::create_dir_all(out).unwrap();
    let mut all = sr_chunk::ChunkMesh::default();
    let mut textures: Vec<String> = Vec::new();
    for file in &args[3..] {
        let data = std::fs::read(file).unwrap();
        let chunk = sr_chunk::parse(&data).unwrap();
        let m = chunk.merged();
        println!(
            "{}: {} instances, {} meshes, {} verts, {} tris, {} submeshes, bounds {:?}..{:?}",
            chunk.name,
            chunk.instances.len(),
            chunk.meshes.len(),
            m.positions.len(),
            m.indices.len() / 3,
            m.submeshes.len(),
            chunk.bounds_min,
            chunk.bounds_max
        );
        // Decode the diffuse textures from the chunk's own PEG.
        let peg_path = Path::new(file).with_extension("peg_xbox2");
        let peg = std::fs::read(&peg_path).ok();
        let entries = peg.as_ref().and_then(|p| sr_formats::peg::entries(p).ok()).unwrap_or_default();
        let mut found = 0;
        let mut missing = 0;
        let used: std::collections::BTreeSet<usize> = m.submeshes.iter().filter_map(|s| s.texture).collect();
        for &t in &used {
            let name = &chunk.textures[t];
            let base = name.rsplit_once('.').map(|x| x.0).unwrap_or(name);
            let Some(e) = entries.iter().find(|e| e.name.eq_ignore_ascii_case(name) || e.name.eq_ignore_ascii_case(base)) else {
                missing += 1;
                continue;
            };
            found += 1;
            let dst = out.join(format!("{base}.rgba"));
            if dst.exists() {
                continue;
            }
            if let Ok(tex) = sr_formats::peg::decode(peg.as_ref().unwrap(), e) {
                let mut buf = Vec::with_capacity(8 + tex.rgba.len());
                buf.extend_from_slice(&(tex.width as u32).to_le_bytes());
                buf.extend_from_slice(&(tex.height as u32).to_le_bytes());
                buf.extend_from_slice(&tex.rgba);
                std::fs::write(dst, buf).unwrap();
            }
        }
        println!("  diffuse textures used {} found in peg {} missing {}", used.len(), found, missing);
        if missing > 0 {
            let names: Vec<_> = entries.iter().take(5).map(|e| e.name.clone()).collect();
            println!("  peg sample names {names:?}");
        }
        // Append with texture indices remapped into one shared table.
        let base = all.positions.len() as u32;
        all.positions.extend_from_slice(&m.positions);
        all.normals.extend_from_slice(&m.normals);
        all.uvs.extend_from_slice(&m.uvs);
        for s in &m.submeshes {
            let tex = s.texture.map(|t| {
                let n = &chunk.textures[t];
                textures.iter().position(|x| x == n).unwrap_or_else(|| {
                    textures.push(n.clone());
                    textures.len() - 1
                })
            });
            let first = all.indices.len() as u32;
            let a = s.first_index as usize;
            all.indices.extend(m.indices[a..a + s.index_count as usize].iter().map(|i| i + base));
            all.submeshes.push(sr_chunk::SubMesh { first_index: first, texture: tex, ..s.clone() });
        }
    }
    let name = &args[2];
    std::fs::write(out.join(format!("{name}.obj")), sr_chunk::obj::to_obj(&all, &textures, &format!("{name}.mtl"))).unwrap();
    std::fs::write(out.join(format!("{name}.mtl")), sr_chunk::obj::to_mtl(&all, &textures)).unwrap();
}
