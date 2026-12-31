// SPDX-License-Identifier: Apache-2.0
//! List diffuse textures of a chunk by triangle count and whether the chunk's PEG has them.
//! usage: chunk_tex <file.bbchunk_xbox2> [more .peg_xbox2 to search]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let c = sr_chunk::parse(&std::fs::read(&a[1]).unwrap()).unwrap();
    let mut pegs = vec![std::path::Path::new(&a[1]).with_extension("peg_xbox2").display().to_string()];
    pegs.extend(a[2..].iter().cloned());
    let mut names: Vec<(String, String, u16, usize, usize)> = Vec::new();
    for p in &pegs {
        if let Ok(d) = std::fs::read(p) {
            for e in sr_formats::peg::entries(&d).unwrap_or_default() {
                names.push((e.name.to_ascii_lowercase(), p.clone(), e.format, e.width, e.height));
            }
        }
    }
    let m = c.merged();
    let mut v: Vec<_> = m.submeshes.iter().map(|s| (s.index_count / 3, s.texture, s.material, s.flags)).collect();
    v.sort_by(|x, y| y.0.cmp(&x.0));
    for (tris, t, mat, fl) in v.iter().take(100000) {
        let name = t.map(|t| c.textures[t].clone()).unwrap_or("-".into());
        let hit = names.iter().find(|n| n.0 == name.to_ascii_lowercase());
        let mm = &c.materials[*mat];
        let refs: Vec<String> = mm.textures.iter().map(|(s, i)| format!("{s:08x}:{}", c.textures[*i])).collect();
        println!("{tris:7} {name:30} fl{fl} {:?} shader {:08x} {}", hit.map(|h| (h.1.rsplit('/').next().unwrap(), h.2, h.3, h.4)), mm.shader, refs.join(" "));
    }
}
