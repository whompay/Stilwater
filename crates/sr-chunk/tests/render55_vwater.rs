// render55: item 8 census: water-flagged submeshes that are vertical (walls drawn with the water shader?).
// Run: test -p sr-chunk --test render55_vwater -- --ignored --nocapture
#[test]
#[ignore]
fn render55_vwater() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { eprintln!("render55: no packs"); return };
    let mut out = String::new();
    let (mut nw, mut nv) = (0, 0);
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if !n.starts_with("sr_chunk") || n.contains("_al") { continue; }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(c) = sr_chunk::parse(&d) else { continue };
        for m in &c.meshes {
            for s in &m.submeshes {
                if s.flags & (sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER) == 0 && s.texture.is_some() { continue; }
                let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                let (mut area, mut vert) = (0.0f32, 0.0f32);
                let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                for t in idx.chunks_exact(3) {
                    let p = |i: u32| glam::Vec3::from(m.positions[i as usize]);
                    let (a, b, cc) = (p(t[0]), p(t[1]), p(t[2]));
                    for q in [a, b, cc] { for k in 0..3 { lo[k] = lo[k].min(q[k]); hi[k] = hi[k].max(q[k]); } }
                    let nn = (b - a).cross(cc - a);
                    let ar = nn.length() * 0.5;
                    if ar <= 0.0 { continue; }
                    area += ar;
                    if (nn.y / nn.length()).abs() < 0.3 { vert += ar; }
                }
                let water = s.flags & sr_chunk::SUBMESH_WATER != 0;
                if water { nw += 1; }
                if area > 1.0 && vert / area > 0.5 {
                    nv += 1;
                    let mat = c.materials.get(s.material);
                    let obj = c.objects.iter().find(|o| o.instance == Some(m.instance)).map(|o| o.name.clone()).unwrap_or_default();
                    let tex: Vec<String> = mat.map(|mt| mt.textures.iter().map(|(h, t)| format!("{:08x}={}", h, c.texture_name(*t).unwrap_or("?"))).collect()).unwrap_or_default();
                    out += &format!("{n} obj {obj} fl {:#x} sh {:08X} area {:.0} vert {:.2} box ({:.0},{:.0},{:.0})-({:.0},{:.0},{:.0}) tex [{}]\n", s.flags, mat.map_or(0, |mt| mt.shader), area, vert / area, lo[0], lo[1], lo[2], hi[0], hi[1], hi[2], tex.join(" "));
                }
            }
        }
    }
    out = format!("render55 vwater: water/notex submeshes {nw}, vertical {nv}\n") + &out;
    let _ = std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../../out/render55/vwater.txt"), &out);
    eprintln!("{}", out.lines().next().unwrap_or(""));
}
