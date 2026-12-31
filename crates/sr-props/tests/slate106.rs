// SPDX-License-Identifier: Apache-2.0
//! s106: SR1 #7 tss01_scene01 slate test. For every teleport_to_slate_pos in the scene Lua, the
//! render-geometry ground under the actor (highest surface below actor+0.6 m) with the slate origin
//! = CS_$IngamePos (A) and CS_$IngamePos + slate navpoint position (B). The right one has actors at
//! their authored height. Env SLATE106_LUA (path), SLATE106_ORIGIN "x y z", SLATE106_OFF "x y z".
use glam::Vec3;

fn ground(meshes: &[(Vec3, Vec3, &sr_chunk::ChunkMesh)], p: Vec3) -> Option<f32> {
    let top = p.y + 0.6;
    let mut best: Option<f32> = None;
    for (lo, hi, m) in meshes {
        if p.x < lo.x || p.x > hi.x || p.z < lo.z || p.z > hi.z || lo.y > top { continue; }
        for s in &m.submeshes {
            if s.flags & (sr_chunk::SUBMESH_HELPER | sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_POSITION_ONLY) != 0 { continue; }
            let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
            for t in idx.chunks_exact(3) {
                let a = Vec3::from(m.positions[t[0] as usize]);
                let b = Vec3::from(m.positions[t[1] as usize]);
                let c = Vec3::from(m.positions[t[2] as usize]);
                // barycentric in xz
                let d = (b.z - c.z) * (a.x - c.x) + (c.x - b.x) * (a.z - c.z);
                if d.abs() < 1e-8 { continue; }
                let l1 = ((b.z - c.z) * (p.x - c.x) + (c.x - b.x) * (p.z - c.z)) / d;
                let l2 = ((c.z - a.z) * (p.x - c.x) + (a.x - c.x) * (p.z - c.z)) / d;
                let l3 = 1.0 - l1 - l2;
                if l1 < 0.0 || l2 < 0.0 || l3 < 0.0 { continue; }
                let y = l1 * a.y + l2 * b.y + l3 * c.y;
                if y <= top && best.is_none_or(|g| y > g) { best = Some(y); }
            }
        }
    }
    best
}

fn v3(s: &str) -> Vec3 {
    let v: Vec<f32> = s.split_whitespace().map(|x| x.parse().unwrap()).collect();
    Vec3::new(v[0], v[1], v[2])
}

#[test]
fn slate106_ground() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let lua = std::env::var("SLATE106_LUA").unwrap_or_else(|_| "../../../research/interiors/lua/tss01_scene01.lua".into());
    let Ok(text) = std::fs::read_to_string(&lua) else { println!("no {lua}"); return };
    let origin = v3(&std::env::var("SLATE106_ORIGIN").unwrap_or_else(|_| "-736.3210 -3.8436 102.3981".into()));
    let off = v3(&std::env::var("SLATE106_OFF").unwrap_or_else(|_| "3.008 0 -1.125".into()));
    let chunks: Vec<sr_chunk::Chunk> = ["sr_chunk02", "sr_chunk02_church"].iter().filter_map(|s| sr_chunk::parse(&packs.read(&format!("{s}.bbchunk_xbox2")).ok()?).ok()).collect();
    let meshes: Vec<(Vec3, Vec3, &sr_chunk::ChunkMesh)> = chunks.iter().flat_map(|c| c.meshes.iter()).map(|m| (Vec3::from(m.bounds_min), Vec3::from(m.bounds_max), m)).collect();
    let trees: Vec<Vec3> = ["sr_chunk02", "sr_chunk02_church"].iter().filter_map(|s| packs.read(&format!("{s}.bbchunk_xbox2")).ok()).flat_map(|d| sr_props::tree_placements(&d).unwrap_or_default()).map(|p| p.transform.matrix.w_axis.truncate()).collect();
    let (mut ea, mut eb, mut n) = (0.0f32, 0.0f32, 0);
    for line in text.lines() {
        let l = line.trim();
        let Some(rest) = l.strip_prefix("teleport_to_slate_pos(") else { continue };
        let parts: Vec<&str> = rest.trim_end_matches(')').split(',').map(|s| s.trim().trim_matches('"')).collect();
        if parts.len() < 4 { continue; }
        let local = Vec3::new(parts[1].parse().unwrap_or(0.0), parts[2].parse().unwrap_or(0.0), parts[3].parse().unwrap_or(0.0));
        let mut out = format!("{:10} local {:7.3},{:6.3},{:7.3}", parts[0], local.x, local.y, local.z);
        for (k, o) in [(0, Vec3::ZERO), (1, off)] {
            let g = origin + o + local;
            let e = Vec3::new(-g.x, g.y, g.z);
            let gr = ground(&meshes, e);
            let err = gr.map_or(9.0, |gy| (e.y - gy).abs()).min(9.0);
            let tree = trees.iter().map(|t| Vec3::new(t.x - e.x, 0.0, t.z - e.z).length()).fold(f32::MAX, f32::min);
            if k == 0 { ea += err } else { eb += err }
            out += &format!(" | {} y {:6.2} ground {:>6} err {:4.2} tree {:4.1}", if k == 0 { "A" } else { "B" }, e.y, gr.map_or("-".into(), |v| format!("{v:.2}")), err, tree);
        }
        n += 1;
        println!("S {out}");
    }
    println!("SUM n {n} mean err A {:.3} B {:.3}", ea / n.max(1) as f32, eb / n.max(1) as f32);
}
