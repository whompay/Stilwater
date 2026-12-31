// SPDX-License-Identifier: Apache-2.0
//! Per `.spt_xbox2`: names, textures, bounds and mesh streams; with `--png <dir>`
//! also a CPU side view of each tree (stream colours) for checking geometry.

use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let png = args.iter().position(|a| a == "--png").and_then(|i| args.get(i + 1)).cloned();
    let packs = sr_formats::vpp::PackSet::open_default().expect("open $SR1_PACKFILES");
    let mut list: Vec<_> = packs.by_extension("spt_xbox2").collect();
    list.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    for (archive, entry) in list {
        let Ok(data) = archive.read(entry) else { continue };
        let Ok(t) = sr_tree::parse(&data) else {
            println!("{}: parse error", entry.name);
            continue;
        };
        println!(
            "{} src {:?} tree {:?} bark {:?} leaf {:?} bounds {:?}..{:?}",
            entry.name, t.source_name, t.tree_name, t.bark_texture, t.leaf_texture, t.bounds.min, t.bounds.max
        );
        for m in &t.meshes {
            let (mut lo, mut hi) = (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN));
            let (mut ulo, mut uhi) = (glam::Vec2::splat(f32::MAX), glam::Vec2::splat(f32::MIN));
            for v in &m.vertices {
                lo = lo.min(v.position);
                hi = hi.max(v.position);
                ulo = ulo.min(v.uv);
                uhi = uhi.max(v.uv);
            }
            println!(
                "    {:?} {:?} stride {} verts {} indices {} pos {lo:.2}..{hi:.2} uv {ulo:.2}..{uhi:.2}",
                m.kind, m.primitive, m.vertex_stride, m.vertices.len(), m.indices.len()
            );
        }
        if let Some(dir) = &png {
            // Side view (X right, Y up), orthographic, colour per stream.
            let (w, h) = (256usize, 256usize);
            let mut img = vec![30u8; w * h * 3];
            let ext = (t.bounds.max - t.bounds.min).max_element().max(1e-3);
            let colours = [[150u8, 100, 60], [60, 160, 60], [100, 220, 100], [220, 220, 80]];
            for (mi, m) in t.meshes.iter().enumerate() {
                let tris: Vec<[u32; 3]> = match m.primitive {
                    sr_tree::Primitive::TriangleStrip => m
                        .indices
                        .windows(3)
                        .enumerate()
                        .map(|(i, w)| if i % 2 == 0 { [w[0], w[1], w[2]] } else { [w[0], w[2], w[1]] })
                        .collect(),
                    _ => m.indices.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect(),
                };
                for tri in tris {
                    let Some(p) = tri.iter().map(|&i| m.vertices.get(i as usize).map(|v| v.position)).collect::<Option<Vec<_>>>() else {
                        continue;
                    };
                    let sp: Vec<(f32, f32)> = p
                        .iter()
                        .map(|q| (((q.x - t.bounds.min.x) / ext) * (w - 1) as f32, (1.0 - (q.y - t.bounds.min.y) / ext) * (h - 1) as f32))
                        .collect();
                    let (x0, x1) = (sp.iter().map(|s| s.0).fold(f32::MAX, f32::min), sp.iter().map(|s| s.0).fold(f32::MIN, f32::max));
                    let (y0, y1) = (sp.iter().map(|s| s.1).fold(f32::MAX, f32::min), sp.iter().map(|s| s.1).fold(f32::MIN, f32::max));
                    if x1 - x0 > w as f32 || y1 - y0 > h as f32 {
                        continue;
                    }
                    let area = (sp[1].0 - sp[0].0) * (sp[2].1 - sp[0].1) - (sp[2].0 - sp[0].0) * (sp[1].1 - sp[0].1);
                    if area.abs() < 1e-6 {
                        continue;
                    }
                    for y in (y0.max(0.0) as usize)..=(y1.min((h - 1) as f32) as usize) {
                        for x in (x0.max(0.0) as usize)..=(x1.min((w - 1) as f32) as usize) {
                            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                            let e = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0) * (py - a.1) - (b.1 - a.1) * (px - a.0);
                            let (e0, e1, e2) = (e(sp[0], sp[1]), e(sp[1], sp[2]), e(sp[2], sp[0]));
                            if (e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0) || (e0 <= 0.0 && e1 <= 0.0 && e2 <= 0.0) {
                                img[(y * w + x) * 3..][..3].copy_from_slice(&colours[mi.min(3)]);
                            }
                        }
                    }
                }
            }
            let path = format!("{dir}/{}.ppm", entry.name.trim_end_matches(".spt_xbox2"));
            if let Ok(mut f) = std::fs::File::create(&path) {
                let _ = write!(f, "P6 {w} {h} 255\n");
                let _ = f.write_all(&img);
            }
        }
    }
}
