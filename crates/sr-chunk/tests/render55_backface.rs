// render55: TEXFLIP55 census: how many chunk triangles have a back-to-back twin (same 3 positions, opposite
// winding). Retail draws single-sided (culled) if artists model back faces explicitly.
// Run: test -p sr-chunk --test render55_backface -- --ignored --nocapture
use std::collections::{BTreeMap, HashMap};

#[test]
#[ignore]
fn render55_backface() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { eprintln!("render55: no packs"); return };
    // texture -> (tris, twin_any, twin_other_material, alpha_hint)
    let mut per: BTreeMap<String, [usize; 4]> = BTreeMap::new();
    let mut tot = [[0usize; 3]; 2];
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if !n.starts_with("sr_chunk") || n.contains("_al") { continue; }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(c) = sr_chunk::parse(&d) else { continue };
        for m in &c.meshes {
            let q = |i: u32| { let p = m.positions[i as usize]; [(p[0] * 100.0).round() as i64, (p[1] * 100.0).round() as i64, (p[2] * 100.0).round() as i64] };
            // key -> list of (winding parity, submesh index)
            let mut map: HashMap<[[i64; 3]; 3], Vec<(bool, usize)>> = HashMap::new();
            let mut tris = Vec::new();
            for (si, s) in m.submeshes.iter().enumerate() {
                let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                for t in idx.chunks_exact(3) {
                    let mut v = [q(t[0]), q(t[1]), q(t[2])];
                    if v[0] == v[1] || v[1] == v[2] || v[0] == v[2] { continue; }
                    // parity of the sort permutation
                    let mut par = false;
                    for a in 0..3 { for b in 0..2 { if v[b] > v[b + 1] { v.swap(b, b + 1); par = !par; } } let _ = a; }
                    map.entry(v).or_default().push((par, si));
                    tris.push((v, par, si));
                }
            }
            for (v, par, si) in tris {
                let s = &m.submeshes[si];
                let name = s.texture.and_then(|t| c.texture_name(t)).unwrap_or("?").to_string();
                let alpha = s.flags & sr_chunk::SUBMESH_ALPHA_HINT != 0;
                let l = &map[&v];
                let twin = l.iter().any(|&(p, _)| p != par);
                let twin_other = l.iter().any(|&(p, o)| p != par && m.submeshes[o].material != s.material);
                let e = per.entry(name).or_default();
                e[0] += 1; e[1] += twin as usize; e[2] += twin_other as usize; e[3] = alpha as usize;
                let a = alpha as usize;
                tot[a][0] += 1; tot[a][1] += twin as usize; tot[a][2] += twin_other as usize;
            }
        }
    }
    let mut out = format!("render55 backface census: opaque tris {} twin {} twin_other_mat {} | alpha-hint tris {} twin {} twin_other_mat {}\n", tot[0][0], tot[0][1], tot[0][2], tot[1][0], tot[1][1], tot[1][2]);
    let mut v: Vec<_> = per.iter().collect();
    v.sort_by_key(|(_, e)| std::cmp::Reverse(e[1]));
    for (k, e) in v { out += &format!("{k} tris {} twin {} twin_other {} alpha {}\n", e[0], e[1], e[2], e[3]); }
    let _ = std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../../out/render55/backface.txt"), &out);
    eprintln!("{}", out.lines().next().unwrap_or(""));
}
