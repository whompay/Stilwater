// SPDX-License-Identifier: Apache-2.0
//! Find stretched or misplaced geometry: per instance, triangles with very long
//! edges and vertices far outside the chunk bounds, plus chunks whose bounds
//! contain a given point.
//!
//! usage: chunk_outliers [--edge <m>] [--margin <m>] [--at x,y,z] [--high <y>] [name-substr]
//!   --high: list every instance mesh whose top is above y (any submesh flags)
//!   reads every `.bbchunk_xbox2` in `$SR1_PACKFILES` whose name contains the
//!   substring; uses `merged()` visibility rules (helper geometry skipped).

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let edge: f32 = opt("--edge").and_then(|v| v.parse().ok()).unwrap_or(150.0);
    let margin: f32 = opt("--margin").and_then(|v| v.parse().ok()).unwrap_or(50.0);
    let high: Option<f32> = opt("--high").and_then(|v| v.parse().ok());
    let at: Option<Vec<f32>> = opt("--at").map(|s| s.split(',').filter_map(|v| v.parse().ok()).collect());
    let filter = args
        .iter()
        .enumerate()
        .skip(1)
        .find(|(i, a)| !a.starts_with("--") && !args[i - 1].starts_with("--"))
        .map(|(_, a)| a.to_ascii_lowercase())
        .unwrap_or_default();
    let packs = sr_formats::vpp::PackSet::open_default().expect("open $SR1_PACKFILES");
    let mut files: Vec<_> = packs
        .by_extension("bbchunk_xbox2")
        .filter(|(_, e)| e.name.to_ascii_lowercase().contains(&filter))
        .collect();
    files.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    let (mut total_long, mut total_out) = (0usize, 0usize);
    for (archive, entry) in files {
        let Ok(data) = archive.read(entry) else { continue };
        let Ok(c) = sr_chunk::parse(&data) else {
            println!("{}: parse error", entry.name);
            continue;
        };
        if let Some(p) = &at {
            if p.len() == 3 && (0..3).all(|k| p[k] >= c.bounds_min[k] - margin && p[k] <= c.bounds_max[k] + margin) {
                println!("{} contains {:?} (bounds {:?} .. {:?})", entry.name, p, c.bounds_min, c.bounds_max);
            }
        }
        for m in &c.meshes {
            let inst = &c.instances[m.instance];
            if let Some(y) = high {
                if m.bounds_max[1] > y {
                    let tex: Vec<&str> = m.submeshes.iter().map(|s| s.texture.map(|t| c.textures[t].as_str()).unwrap_or("-")).collect();
                    let obj = c.objects.iter().find(|o| o.instance == Some(m.instance)).map(|o| o.name.as_str()).unwrap_or("");
                    println!(
                        "HIGH {} inst {} mesh {} flags 0x{:X} obj '{obj}' bounds {:?}..{:?} sub flags {:?} {tex:?}",
                        entry.name, m.instance, inst.mesh, inst.flags, m.bounds_min, m.bounds_max,
                        m.submeshes.iter().map(|s| s.flags).collect::<Vec<_>>()
                    );
                }
            }
            for s in &m.submeshes {
                if s.flags & (sr_chunk::SUBMESH_POSITION_ONLY | sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER) != 0 {
                    continue;
                }
                let (mut long, mut out, mut tris, mut max_edge) = (0, 0, 0, 0f32);
                let a = s.first_index as usize;
                for t in m.indices[a..a + s.index_count as usize].chunks_exact(3) {
                    tris += 1;
                    let p = [m.positions[t[0] as usize], m.positions[t[1] as usize], m.positions[t[2] as usize]];
                    let mut e = 0f32;
                    for i in 0..3 {
                        let (u, v) = (p[i], p[(i + 1) % 3]);
                        e = e.max(((u[0] - v[0]).powi(2) + (u[1] - v[1]).powi(2) + (u[2] - v[2]).powi(2)).sqrt());
                    }
                    max_edge = max_edge.max(e);
                    if e > edge {
                        long += 1;
                    }
                    if p.iter().any(|v| (0..3).any(|k| v[k] < c.bounds_min[k] - margin || v[k] > c.bounds_max[k] + margin)) {
                        out += 1;
                    }
                }
                if long + out > 0 {
                    total_long += long;
                    total_out += out;
                    let tex = s.texture.map(|t| c.textures[t].as_str()).unwrap_or("-");
                    println!(
                        "{} inst {} mesh {} flags 0x{:X} pos {:?} {tex} mat {} shader {:08X}: {tris} tris, {long} long (max edge {max_edge:.0}), {out} outside; bounds {:?}..{:?}",
                        entry.name,
                        m.instance,
                        inst.mesh,
                        inst.flags,
                        inst.position,
                        s.material,
                        c.materials[s.material].shader,
                        m.bounds_min,
                        m.bounds_max
                    );
                }
            }
        }
    }
    println!("total: {total_long} long triangles, {total_out} triangles outside bounds");
}
