// SPDX-License-Identifier: Apache-2.0
//! story67: SR2 chunk mesh movers (script-driven moving objects, e.g. tss01 courtyard gate). STILWATER_MOVER67.

#[cfg(test)]
mod tests {
    use glam::Vec3;
    #[test]
    #[ignore]
    fn story67_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let gate = Vec3::new(-1600.3, 26.0, -1025.5); // engine space
        let mut chs: Vec<String> = (0..400).map(|i| format!("sr2_chunk{i:03}")).collect();
        for x in ["sr2_intsrmisprison", "sr2_intsrmisprison02", "sr2_chunk151_al"] { chs.push(x.to_string()); }
        for ch in chs.iter().map(|s| s.as_str()) {
            let Some(cpu) = inst.read(&format!("{ch}.chunk_pc")) else { continue };
            let ipos = crate::sr2_cutscene::chunk_instance_positions(&cpu);
            let close = ipos.iter().filter(|p| (glam::Vec2::new(p.x, p.z) - glam::Vec2::new(1600.3, -1025.5)).length() < 60.0).count();
            if close == 0 || ch != "sr2_chunk140" { continue; }
            let ip0 = { let w = |o: usize| u32::from_le_bytes(cpu[o..o + 4].try_into().unwrap()) as usize; let mut pos = 256; let n = w(pos); pos += 4 + n * 4; for _ in 0..n { pos += cpu[pos..].iter().position(|&c| c == 0).unwrap() + 1; } pos = (pos + 15) & !15; let m = w(pos); pos += 32 + m * 24; (pos + 15) & !15 };
            for k in [2438usize, 2440, 2441, 2442, 1716] { let o = ip0 + k * 96; println!("story67 inst {k} flags@92 {:08x} model {} words48.. {:?}", u32::from_le_bytes(cpu[o + 92..o + 96].try_into().unwrap()), u32::from_le_bytes(cpu[o + 88..o + 92].try_into().unwrap()), (48..88).step_by(4).map(|j| format!("{:x}", u32::from_le_bytes(cpu[o + j..o + j + 4].try_into().unwrap()))).collect::<Vec<_>>()); }
            println!("story67 {ch}: {close} instances within 60 m of the gate");
            let Some(gpu) = inst.read(&format!("{ch}.g_chunk_pc")) else { println!("no {ch} gpu"); continue };
            println!("story67 {ch}: cpu {} gpu {}", cpu.len(), gpu.len());
            let ip = crate::sr2_cutscene::chunk_instance_positions(&cpu);
            for i in 0..ip.len() {
                let only: std::collections::HashSet<usize> = [i].into_iter().collect();
                let Ok(c) = crate::sr2_chunk::decode_only(&cpu, &gpu, ch, &only) else { continue };
                if i == 0 {
                    let n = c.collision_triangles.iter().filter(|t| t.iter().any(|&v| (Vec3::from(c.collision_vertices[v as usize]) - gate).abs().cmple(Vec3::new(4.0, 3.0, 4.0)).all())).count();
                    println!("story67 {ch}: static collision tris near gate: {n}");
                    let (glo, ghi) = (Vec3::new(-1603.4, 24.9, -1027.15), Vec3::new(-1597.0, 29.9, -1026.75));
                    let inbox = |v: u32| { let q = Vec3::from(c.collision_vertices[v as usize]); q.cmpge(glo).all() && q.cmple(ghi).all() };
                    let g: Vec<_> = c.collision_triangles.iter().filter(|t| t.iter().all(|&v| inbox(v))).collect();
                    println!("story67 {ch}: static collision tris inside the gate plane box: {} {:?}", g.len(), g.iter().take(6).map(|t| t.map(|v| c.collision_vertices[v as usize])).collect::<Vec<_>>());
                }
                let near: Vec<Vec3> = c.mesh.positions.iter().map(|q| Vec3::from(*q)).filter(|q| (*q - gate).abs().cmple(Vec3::new(3.5, 3.0, 3.0)).all()).collect();
                if near.is_empty() { continue; }
                let (mut a, mut b) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                for q in &c.mesh.positions { a = a.min(Vec3::from(*q)); b = b.max(Vec3::from(*q)); }
                println!("story67 {ch} inst {i} origin {:.2} verts {} near {} aabb {a:.2}..{b:.2}", ip[i], c.mesh.positions.len(), near.len());
            }
        }
    }

    /// s68: what blocks the player at engine (-1597.3, 25, -1018) north of the courtyard gate (2nd gate before the docks)?
    #[test]
    #[ignore]
    fn story68_gate2() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let at = Vec3::new(-1597.5, 26.5, -1016.5); // engine space
        for ch in ["sr2_chunk140", "sr2_chunk151", "sr2_chunk139", "sr2_chunk141", "sr2_intsrmisprison", "sr2_intsrmisprison02"] {
            let Some(cpu) = inst.read(&format!("{ch}.chunk_pc")) else { println!("story68 {ch}: missing"); continue };
            let Some(gpu) = inst.read(&format!("{ch}.g_chunk_pc")) else { println!("story68 {ch}: no gpu"); continue };
            let ip = crate::sr2_cutscene::chunk_instance_positions(&cpu);
            let ip0 = { let w = |o: usize| u32::from_le_bytes(cpu[o..o + 4].try_into().unwrap()) as usize; let mut pos = 256; let n = w(pos); pos += 4 + n * 4; for _ in 0..n { pos += cpu[pos..].iter().position(|&c| c == 0).unwrap() + 1; } pos = (pos + 15) & !15; let m = w(pos); pos += 32 + m * 24; (pos + 15) & !15 };
            let mut hits = 0;
            for i in 0..ip.len() {
                let only: std::collections::HashSet<usize> = [i].into_iter().collect();
                let Ok(c) = crate::sr2_chunk::decode_only(&cpu, &gpu, ch, &only) else { continue };
                if i == 0 {
                    let n = c.collision_triangles.iter().filter(|t| t.iter().any(|&v| (Vec3::from(c.collision_vertices[v as usize]) - at).abs().cmple(Vec3::new(4.0, 2.5, 2.5)).all())).count();
                    println!("story68 {ch}: static collision tris within 4x2.5x2.5 m: {n}");
                }
                let near = c.mesh.positions.iter().map(|q| Vec3::from(*q)).filter(|q| (*q - at).abs().cmple(Vec3::new(5.0, 3.0, 3.0)).all()).count();
                if near == 0 { continue; }
                hits += 1;
                let (mut a, mut b) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                for q in &c.mesh.positions { a = a.min(Vec3::from(*q)); b = b.max(Vec3::from(*q)); }
                let o = ip0 + i * 96;
                let fl = if o + 96 <= cpu.len() { u32::from_le_bytes(cpu[o + 92..o + 96].try_into().unwrap()) } else { 0 };
                println!("story68 {ch} inst {i} flags {fl:08x} origin {:.2} verts {} near {near} aabb {a:.2}..{b:.2}", ip[i], c.mesh.positions.len());
            }
            println!("story68 {ch}: {hits} instances with verts near");
        }
    }

    /// story69: the way from the hill road (n029) down to the docks (wp12). Loads the retail collision of every chunk near the
    /// docks, dumps tss01.lua/.cts, a top-down height map (PPM, engine x -1660..-1420, z -1140..-880, 0.5 m cells) and runs a
    /// height-field A* (step <= 0.45 m per 0.5 m cell, knee/chest wall rays) n029 -> dg13 / wp12. Output _engine_scratch/s69/story69.
    #[test]
    #[ignore]
    fn story69_docks() {
        use std::collections::{BinaryHeap, HashMap};
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s69/story69");
        let _ = std::fs::create_dir_all(&out);
        for f in ["tss01.lua", "tss01.cts", "tss01_checkpoints.lua"] { if let Some(d) = inst.read(f) { let _ = std::fs::write(out.join(f), &d); println!("story69 dumped {f} {} B", d.len()); } }
        let (x0, x1, z0, z1) = (-1660.0f32, -1420.0f32, -1140.0f32, -880.0f32);
        let mut phys = sr_physics::PhysicsWorld::new();
        let mut chs: Vec<String> = (0..400).map(|i| format!("sr2_chunk{i:03}")).collect();
        for x in ["sr2_intsrmisprison", "sr2_intsrmisprison02"] { chs.push(x.to_string()); }
        for ch in &chs {
            let Some(cpu) = inst.read(&format!("{ch}.chunk_pc")) else { continue };
            let ip = crate::sr2_cutscene::chunk_instance_positions(&cpu);
            let n = ip.iter().filter(|p| -p.x > x0 - 40.0 && -p.x < x1 + 40.0 && p.z > z0 - 40.0 && p.z < z1 + 40.0).count();
            if n == 0 { continue; }
            let Some(gpu) = inst.read(&format!("{ch}.g_chunk_pc")) else { continue };
            let Ok(c) = crate::sr2_chunk::decode_skip(&cpu, &gpu, ch, &Default::default()) else { println!("story69 {ch}: decode failed"); continue };
            let (v, t) = if !c.collision_triangles.is_empty() { crate::sr2_col65::add_props(ch, Some(&cpu), &Default::default(), &c.collision_vertices, &c.collision_triangles) } else { (c.mesh.positions.clone(), c.mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect()) };
            println!("story69 {ch}: {n} instances in box, {} col tris (static {})", t.len(), c.collision_triangles.len());
            let _ = phys.add_static_mesh(ch, &v, &t);
        }
        phys.sync();
        // story69 8103: what does the bot hit at the road edge (job 8102: guardrail at x ~-1563, z -1045..-1060)?
        for z in [-1045.0f32, -1050.0, -1055.0, -1058.0, -1060.0, -1063.0] {
            let mut prof = String::new();
            for i in 0..30 { let x = -1572.0 + i as f32 * 0.6; if let Some(h) = phys.raycast_static(Vec3::new(x, 60.0, z), Vec3::NEG_Y, 100.0) { prof += &format!(" {:.1}:{:.2}", x, h.point.y); } }
            println!("story69 profile z {z}:{prof}");
            for dy in [0.3f32, 0.6, 0.9, 1.2] {
                let a = Vec3::new(-1568.0, 0.0, z);
                let fy = phys.raycast_static(a + Vec3::Y * 60.0, Vec3::NEG_Y, 100.0).map(|h| h.point.y).unwrap_or(0.0);
                let o = Vec3::new(-1568.0, fy + dy, z);
                println!("story69 ray z {z} +{dy}: east {:?} west-from-x-1552 {:?}", phys.raycast_static(o, Vec3::X, 16.0).map(|h| (h.point.x, h.point.y, h.normal)), phys.raycast_static(Vec3::new(-1552.0, fy + dy, z), Vec3::NEG_X, 16.0).map(|h| (h.point.x, h.point.y, h.normal)));
            }
        }
        let C: f32 = std::env::var("STORY69_CELL").ok().and_then(|v| v.parse().ok()).unwrap_or(0.25); // 8107: 0.25 m + capsule clearance
        let (nx, nz) = (((x1 - x0) / C) as i32, ((z1 - z0) / C) as i32);
        let top = |x: i32, z: i32| -> Option<f32> { phys.raycast_static(Vec3::new(x0 + (x as f32 + 0.5) * C, 90.0, z0 + (z as f32 + 0.5) * C), Vec3::NEG_Y, 140.0).map(|h| h.point.y) };
        let mut hm = vec![f32::NAN; (nx * nz) as usize];
        for z in 0..nz { for x in 0..nx { if let Some(y) = top(x, z) { hm[(z * nx + x) as usize] = y; } } }
        let mut ppm = format!("P6 {nx} {nz} 255\n").into_bytes();
        for z in 0..nz { for x in 0..nx {
            let y = hm[(z * nx + x) as usize];
            let px = if y.is_nan() { [0u8, 0, 60] } else {
                let mut edge = false;
                for (dx, dz) in [(1, 0), (0, 1), (-1, 0), (0, -1)] { let (a, b) = (x + dx, z + dz); if a >= 0 && b >= 0 && a < nx && b < nz { let o = hm[(b * nx + a) as usize]; if o.is_nan() || (o - y).abs() > 0.6 { edge = true; } } }
                let t = ((y + 10.0) / 55.0).clamp(0.0, 1.0);
                let g = (60.0 + 190.0 * t) as u8;
                if edge { [20, 20, 20] } else if y < 0.5 { [g / 3, g / 2, g] } else { [g, g, (g as f32 * 0.7) as u8] }
            };
            ppm.extend_from_slice(&px);
        } }
        let _ = std::fs::write(out.join("hmap.ppm"), &ppm);
        println!("story69 hmap {nx}x{nz} written");
        // A* on the height field
        let wall = |a: Vec3, b: Vec3| -> bool {
            let d = Vec3::new(b.x - a.x, 0.0, b.z - a.z); let l = d.length(); let n = d / l.max(1e-4); let side = Vec3::new(-n.z, 0.0, n.x) * 0.35;
            [0.6f32, 1.0, 1.3].iter().any(|&h| [Vec3::ZERO, side, -side].iter().any(|&o| phys.raycast_static(a + o + Vec3::Y * h, d, l + 0.35).is_some()))
        };
        let to_c = |v: Vec3| (((v.x - x0) / C) as i32, ((v.z - z0) / C) as i32);
        let cp = |c: (i32, i32)| Vec3::new(x0 + (c.0 as f32 + 0.5) * C, hm[(c.1 * nx + c.0) as usize], z0 + (c.1 as f32 + 0.5) * C);
        let start = Vec3::new(-1566.1, 22.9, -1023.9);
        let mut lines = String::new();
        for (gname, goal) in [("c022", Vec3::new(-1526.2, 16.3, -1022.9)), ("dg13", Vec3::new(-1536.0, -1.3, -1027.0)), ("wp12", Vec3::new(-1466.9, -5.4, -925.0)), ("n030", Vec3::new(-1584.0, 16.0, -1073.0)), ("dg13>wp12", Vec3::new(-1466.9, -5.4, -925.0))] {
            let start = if gname == "dg13>wp12" { Vec3::new(-1540.2, 0.0, -1038.8) } else { start };
            let (s, g) = (to_c(start), to_c(goal));
            #[derive(PartialEq)] struct N(f32, (i32, i32));
            impl Eq for N {}
            impl PartialOrd for N { fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> { Some(self.cmp(o)) } }
            impl Ord for N { fn cmp(&self, o: &Self) -> std::cmp::Ordering { o.0.total_cmp(&self.0) } }
            let h = |c: (i32, i32)| (((c.0 - g.0) as f32).hypot((c.1 - g.1) as f32)) * C;
            let (mut open, mut cost, mut from) = (BinaryHeap::new(), HashMap::new(), HashMap::new());
            cost.insert(s, 0.0f32); open.push(N(h(s), s));
            let (mut seen, mut best, mut near) = (0, None, (f32::MAX, s));
            while let Some(N(_, c)) = open.pop() {
                seen += 1; if seen > 2000000 { break; }
                if h(c) < near.0 { near = (h(c), c); }
                if (c.0 - g.0).abs() <= 2 && (c.1 - g.1).abs() <= 2 { best = Some(c); break; }
                let cc = cost[&c]; let pa = cp(c);
                if pa.y.is_nan() { continue; }
                for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
                    let n = (c.0 + dx, c.1 + dz);
                    if n.0 < 0 || n.1 < 0 || n.0 >= nx || n.1 >= nz { continue; }
                    let pb = cp(n);
                    if pb.y.is_nan() || (pb.y - pa.y).abs() > 0.45 * if dx != 0 && dz != 0 { 1.414 } else { 1.0 } || pb.y < -3.0 && goal.y > -3.0 { continue; }
                    let nc = cc + C * if dx != 0 && dz != 0 { 1.414 } else { 1.0 };
                    if cost.get(&n).is_some_and(|&o| nc >= o) { continue; }
                    if wall(pa, pb) { continue; }
                    cost.insert(n, nc); from.insert(n, c); open.push(N(nc + h(n), n));
                }
            }
            let Some(mut c) = best else { let line = format!("story69 A* {gname}: NO path ({seen} cells, closest {:.1} m at {:.1})\n", near.0, cp(near.1)); print!("{line}"); lines += &line; continue };
            let mut pts = vec![cp(c)];
            while let Some(&pr) = from.get(&c) { pts.push(cp(pr)); c = pr; }
            pts.reverse();
            let corners: Vec<String> = pts.iter().step_by((6.0 / C) as usize).chain(pts.last()).map(|p| format!("({:.1} {:.1} {:.1})", p.x, p.y, p.z)).collect();
            let line = format!("story69 A* {gname}: path {} cells len {:.0} m ({seen} searched): {}\n", pts.len(), pts.len() as f32 * C, corners.join(" "));
            print!("{line}"); lines += &line;
        }
        let _ = std::fs::write(out.join("astar.txt"), lines);
    }
}
