// SPDX-License-Identifier: Apache-2.0
//! render12: dump the assembled player's parts/materials and write each diffuse texture as PPM
//! (out/render12_tex_<name>.ppm). Run: `cargo test -p sr-character --test render12_dump -- --ignored --nocapture`.

use sr_character::{Assets, Character};

#[test]
#[ignore]
fn render12_dump_player() {
    if std::env::var("SR1_PACKFILES").is_err() { return; }
    let Ok(a) = Assets::open_default() else { return };
    let preset = std::env::var("R12_PRESET").unwrap_or_else(|_| "player".into());
    let c = Character::assemble(&a, &preset).unwrap();
    let tex = c.load_textures(&a);
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out");
    for p in &c.parts {
        println!("== part {} verts {} tris {}", p.mesh, p.vertices.len(), p.indices.len() / 3);
        for d in &p.draws {
            let m = &p.materials[d.material];
            println!("   draw first {} tris {} mat#{} id {:08x} shader {:08x} kind {:?} diffuse {:?} opacity {:?} tint {:?}",
                d.first, d.count / 3, d.material, m.id, m.shader, m.kind, m.diffuse, m.opacity, m.tint);
        }
    }
    for (name, t) in &tex {
        let (mut s, n) = ([0u64; 4], (t.width * t.height) as u64);
        for px in t.rgba.chunks_exact(4) { for k in 0..4 { s[k] += px[k] as u64; } }
        println!("tex {name} {}x{} fmt {:#x} avg rgba {:?}", t.width, t.height, t.format, s.map(|v| v / n.max(1)));
        let mut ppm = format!("P6 {} {} 255\n", t.width, t.height).into_bytes();
        for px in t.rgba.chunks_exact(4) { ppm.extend_from_slice(&px[..3]); }
        let _ = std::fs::write(out.join(format!("render12_tex_{}.ppm", name.replace(['.', '/', '\\'], "_"))), ppm);
    }
}
