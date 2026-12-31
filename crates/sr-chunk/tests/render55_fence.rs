// SPDX-License-Identifier: Apache-2.0
//! render55: census of fence / wall meshes in the city chunks (object stem, textures + slots, shader, UV span,
//! instance flags, water nearby) -> out/render55/fences.txt. Finds fences drawn as flat colour.
//! Run: test -p sr-chunk --test render55_fence -- --ignored --nocapture
use std::collections::BTreeMap;

#[test]
#[ignore]
fn render55_fence_census() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { eprintln!("render55: no packs"); return };
    let pat: Vec<String> = std::env::var("RENDER55_PAT").unwrap_or_else(|_| "fence,wall,fnc,rail,barrier,seawall,pier,dock".into()).split(',').map(|s| s.to_string()).collect();
    let mut groups: BTreeMap<String, (usize, String, f32)> = BTreeMap::new();
    let mut nchunks = 0;
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if !n.starts_with("sr_chunk") || n.contains("_al") { continue; }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(c) = sr_chunk::parse(&d) else { continue };
        nchunks += 1;
        let waters: Vec<[f32; 3]> = c.meshes.iter().filter(|m| m.submeshes.iter().any(|s| s.flags & sr_chunk::SUBMESH_WATER != 0)).map(|m| [(m.bounds_min[0] + m.bounds_max[0]) / 2.0, m.bounds_min[1], (m.bounds_min[2] + m.bounds_max[2]) / 2.0]).collect();
        let wbox: Vec<([f32; 3], [f32; 3])> = c.meshes.iter().filter(|m| m.submeshes.iter().any(|s| s.flags & sr_chunk::SUBMESH_WATER != 0)).map(|m| (m.bounds_min, m.bounds_max)).collect();
        let _ = waters;
        for m in &c.meshes {
            if m.instance == usize::MAX { continue; }
            let obj = c.objects.iter().find(|o| o.instance == Some(m.instance)).map(|o| o.name.to_ascii_lowercase()).unwrap_or_default();
            if !pat.iter().any(|p| obj.contains(p.as_str())) { continue; }
            let inst = &c.instances[m.instance];
            let ctr = [(m.bounds_min[0] + m.bounds_max[0]) / 2.0, (m.bounds_min[1] + m.bounds_max[1]) / 2.0, (m.bounds_min[2] + m.bounds_max[2]) / 2.0];
            let wd = wbox.iter().map(|(lo, hi)| { let dx = (lo[0] - ctr[0]).max(ctr[0] - hi[0]).max(0.0); let dz = (lo[2] - ctr[2]).max(ctr[2] - hi[2]).max(0.0); dx.hypot(dz) }).fold(f32::MAX, f32::min);
            let mut subs = String::new();
            for s in &m.submeshes {
                let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
                for &i in idx { if let Some(v) = m.uvs.get(i as usize) { for k in 0..2 { lo[k] = lo[k].min(v[k]); hi[k] = hi[k].max(v[k]); } } }
                let mat = c.materials.get(s.material);
                let sl: Vec<String> = mat.map(|mt| mt.textures.iter().map(|(h, t)| format!("{:08x}={}", h, c.texture_name(*t).unwrap_or("?"))).collect()).unwrap_or_default();
                subs += &format!("\n    sub fl {:#x} sh {:08X} tris {} uvspan {:.3},{:.3} tex [{}] consts {}", s.flags, mat.map_or(0, |mt| mt.shader), idx.len() / 3, hi[0] - lo[0], hi[1] - lo[1], sl.join(" "), mat.map_or(0, |mt| mt.consts.len()));
            }
            let stem = obj.trim_end_matches(|ch: char| ch.is_ascii_digit()).to_string();
            let key = format!("{stem} | inst fl {:#x}{subs}", inst.flags);
            let e = groups.entry(key).or_insert((0, String::new(), f32::MAX));
            e.0 += 1;
            if wd < e.2 { e.2 = wd; e.1 = format!("{n} {obj} at ({:.0},{:.0},{:.0}) ext ({:.1},{:.1},{:.1})", ctr[0], ctr[1], ctr[2], m.bounds_max[0] - m.bounds_min[0], m.bounds_max[1] - m.bounds_min[1], m.bounds_max[2] - m.bounds_min[2]); }
        }
    }
    let mut out = format!("render55 fence census: {nchunks} chunks, {} groups\n", groups.len());
    let mut v: Vec<_> = groups.into_iter().collect();
    v.sort_by(|a, b| a.1.2.total_cmp(&b.1.2));
    for (k, (n, ex, wd)) in v {
        out += &format!("[{n}x water {wd:.0} m] {k}\n  e.g. {ex}\n");
    }
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/render55");
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(dir.join("fences.txt"), out).unwrap();
    eprintln!("render55 fence census written");
}
