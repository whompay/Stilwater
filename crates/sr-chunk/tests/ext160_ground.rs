// SPDX-License-Identifier: Apache-2.0
//! ext160: dump every render triangle of a chunk inside an XZ box (engine space) with object + texture names,
//! for the bowling alley ground overlay (heights of the stock terrain / sidewalks / roads around the lot).
//! Env G_CHUNK=sr_chunk10 G_BOX="-530 -420 -100 30" (x0 x1 z0 z1) G_OUT=<file>.
#[test]
fn ext160_ground() {
    let Ok(out) = std::env::var("G_OUT") else { return };
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { println!("no packs"); return };
    let cn = std::env::var("G_CHUNK").unwrap_or_else(|_| "sr_chunk10".into());
    let b: Vec<f32> = std::env::var("G_BOX").unwrap_or_else(|_| "-530 -420 -100 30".into()).split_whitespace().map(|v| v.parse().unwrap()).collect();
    let d = packs.read(&format!("{cn}.bbchunk_xbox2")).expect("chunk");
    let ch = sr_chunk::parse(&d).unwrap();
    let mut lines = Vec::new();
    for m in &ch.meshes {
        let oname = ch.objects.iter().position(|o| o.instance == Some(m.instance)).map(|i| ch.objects[i].name.clone()).unwrap_or_else(|| format!("#{}", m.instance));
        for s in &m.submeshes {
            let tex = s.texture.and_then(|t| ch.textures.get(t)).cloned().unwrap_or_else(|| "-".into());
            let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
            for tri in idx.chunks_exact(3) {
                let p: Vec<[f32; 3]> = tri.iter().map(|&i| m.positions[i as usize]).collect();
                let cx = (p[0][0] + p[1][0] + p[2][0]) / 3.0;
                let cz = (p[0][2] + p[1][2] + p[2][2]) / 3.0;
                if cx < b[0] || cx > b[1] || cz < b[2] || cz > b[3] { continue; }
                let uv: Vec<[f32; 2]> = tri.iter().map(|&i| m.uvs[i as usize]).collect();
                lines.push(format!("{oname}\t{tex}\t{:.3} {:.3} {:.3}\t{:.3} {:.3} {:.3}\t{:.3} {:.3} {:.3}\t{:.3} {:.3} {:.3} {:.3} {:.3} {:.3}",
                    p[0][0], p[0][1], p[0][2], p[1][0], p[1][1], p[1][2], p[2][0], p[2][1], p[2][2], uv[0][0], uv[0][1], uv[1][0], uv[1][1], uv[2][0], uv[2][1]));
            }
        }
    }
    println!("ext160_ground: {} tris", lines.len());
    std::fs::write(out, lines.join("\n")).unwrap();
}
