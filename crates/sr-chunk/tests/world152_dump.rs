// SPDX-License-Identifier: Apache-2.0
//! world152 (#17): dump every triangle of the church chunks in a box as text for offline looking.
//! Env W152_OUT (dir, unset = skipped), W152_CHUNKS=a,b, W152_BOX=x0,z0,x1,z1.
use std::io::Write;

#[test]
fn world152_dump() {
    let Ok(out) = std::env::var("W152_OUT") else { return };
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let names = std::env::var("W152_CHUNKS").unwrap_or_else(|_| "sr_chunk02_church,sr_chunk02".into());
    let b: Vec<f32> = std::env::var("W152_BOX").unwrap_or_else(|_| "740,70,785,110".into()).split(',').filter_map(|v| v.parse().ok()).collect();
    for stem in names.split(',') {
        let n = format!("{stem}.bbchunk_xbox2");
        let Ok(d) = packs.read(&n) else { println!("no {n}"); continue };
        let Ok(ch) = sr_chunk::parse(&d) else { println!("parse fail {n}"); continue };
        println!("== {n} bounds {:?}..{:?} meshes {}", ch.bounds_min, ch.bounds_max, ch.meshes.len());
        let mut f = std::io::BufWriter::new(std::fs::File::create(format!("{out}/{stem}.tris.txt")).unwrap());
        for (mi, m) in ch.meshes.iter().enumerate() {
            let obj = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map_or("-", |o| o.name.as_str()).replace(' ', "_");
            let fl = ch.instances.get(m.instance).map_or(0, |i| i.flags);
            for (si, s) in m.submeshes.iter().enumerate() {
                let tex = s.texture.and_then(|t| ch.texture_name(t)).unwrap_or("-").replace(' ', "_");
                let sh = ch.materials.get(s.material).map_or(0, |x| x.shader);
                let mut head = false;
                let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                for t in idx.chunks_exact(3) {
                    let p = [0, 1, 2].map(|k| m.positions[t[k] as usize]);
                    let cx = (p[0][0] + p[1][0] + p[2][0]) / 3.0;
                    let cz = (p[0][2] + p[1][2] + p[2][2]) / 3.0;
                    if cx < b[0] || cx > b[2] || cz < b[1] || cz > b[3] { continue; }
                    if !head { writeln!(f, "S {mi} {si} {} {fl:x} {obj} {tex} {sh:08X} {:x}", m.instance, s.flags).unwrap(); head = true; }
                    let q: Vec<String> = t.iter().map(|&i| { let v = m.positions[i as usize]; let u = m.uvs.get(i as usize).copied().unwrap_or([0.0; 2]); format!("{} {} {} {:.4} {:.4} {i}", v[0], v[1], v[2], u[0], u[1]) }).collect();
                    writeln!(f, "T {}", q.join(" ")).unwrap();
                }
            }
        }
    }
}
