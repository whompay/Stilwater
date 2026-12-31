// SPDX-License-Identifier: Apache-2.0
//! world14: list triangles of one chunk instance near a point (engine space) with all UV sets.
//! Env TRI_CHUNK=sr_chunk17 TRI_INST=1651 TRI_AT="604 5 572" TRI_R=8.
#[test]
fn tri_dump() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let cn = std::env::var("TRI_CHUNK").unwrap_or_else(|_| "sr_chunk17".into());
    let ii: usize = std::env::var("TRI_INST").ok().and_then(|v| v.parse().ok()).unwrap_or(1651);
    let at: Vec<f32> = std::env::var("TRI_AT").unwrap_or_else(|_| "604 5 572".into()).split_whitespace().map(|v| v.parse().unwrap()).collect();
    let r: f32 = std::env::var("TRI_R").ok().and_then(|v| v.parse().ok()).unwrap_or(8.0);
    let Ok(d) = packs.read(&format!("{cn}.bbchunk_xbox2")) else { return };
    let ch = sr_chunk::parse(&d).unwrap();
    for m in ch.meshes.iter().filter(|m| m.instance == ii) {
        for s in &m.submeshes {
            println!("SUB mat {} flags {:#x} first {} count {}", s.material, s.flags, s.first_index, s.index_count);
            let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
            for (t, tri) in idx.chunks_exact(3).enumerate() {
                let c: Vec<f32> = (0..3).map(|k| tri.iter().map(|&i| m.positions[i as usize][k]).sum::<f32>() / 3.0).collect();
                let dd = ((c[0] - at[0]).powi(2) + (c[2] - at[2]).powi(2)).sqrt();
                if dd > r { continue; }
                println!(" tri {t} centre {:.1},{:.1},{:.1}", c[0], c[1], c[2]);
                for &i in tri {
                    let i = i as usize;
                    println!("   p {:7.2},{:6.2},{:7.2} uv0 {:7.3},{:7.3} uv1 {:7.3},{:7.3} uv2 {:7.3},{:7.3}", m.positions[i][0], m.positions[i][1], m.positions[i][2], m.uvs[i][0], m.uvs[i][1], m.uvs1[i][0], m.uvs1[i][1], m.uvs2[i][0], m.uvs2[i][1]);
                }
            }
        }
    }
}
