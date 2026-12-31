// SPDX-License-Identifier: Apache-2.0
//! Dump the strip batches of one mesh entry and flag sliver triangles (long edge,
//! tiny area), for debugging stretched geometry.
//!
//! usage: chunk_strip_dump <file.bbchunk_xbox2> <mesh index> [min edge m]

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let data = std::fs::read(&a[1]).expect("read chunk");
    let mesh: usize = a[2].parse().expect("mesh index");
    let min_edge: f32 = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(20.0);
    let l = sr_chunk::layout::walk(&data).expect("layout");
    let m = &l.meshes[mesh];
    println!("mesh {mesh}: bbox {:?}..{:?}", m.bbox_min, m.bbox_max);
    let r = sr_formats::bytes::Reader::new(&data);
    for s in &m.submeshes {
        let vb = &l.vbs[s.vb as usize];
        println!(
            "  vb {} verts {} indices {} stride {} fmt {} batches {}",
            s.vb, vb.vertex_count, vb.index_count, vb.stride, vb.format, s.batches.len()
        );
        let (Some(vo), Some(io)) = (vb.vertex_offset, vb.index_offset) else { continue };
        let pos = |i: u16| -> [f32; 3] {
            let b = vo + i as usize * vb.stride;
            [r.peek_f32(b).unwrap_or(0.0), r.peek_f32(b + 4).unwrap_or(0.0), r.peek_f32(b + 8).unwrap_or(0.0)]
        };
        for &(first, count, mat) in &s.batches {
            let ib: Vec<u16> = (0..count as usize).filter_map(|i| r.peek_u16(io + 2 * (first as usize + i)).ok()).collect();
            let (lo, hi) = (ib.iter().min().copied().unwrap_or(0), ib.iter().max().copied().unwrap_or(0));
            let tex = l.materials.get(mat as usize).and_then(|mm| mm.textures.first()).map(|t| l.strings[t.1 as usize].as_str()).unwrap_or("-");
            println!("    batch first {first} count {count} mat {mat} ({tex}) index range {lo}..{hi}");
            for p in 0..ib.len().saturating_sub(2) {
                let (i0, i1, i2) = (ib[p], ib[p + 1], ib[p + 2]);
                if i0 == i1 || i1 == i2 || i0 == i2 {
                    continue;
                }
                let v = [pos(i0), pos(i1), pos(i2)];
                let d = |x: [f32; 3], y: [f32; 3]| ((x[0] - y[0]).powi(2) + (x[1] - y[1]).powi(2) + (x[2] - y[2]).powi(2)).sqrt();
                let e = d(v[0], v[1]).max(d(v[1], v[2])).max(d(v[0], v[2]));
                let u = [v[1][0] - v[0][0], v[1][1] - v[0][1], v[1][2] - v[0][2]];
                let w = [v[2][0] - v[0][0], v[2][1] - v[0][1], v[2][2] - v[0][2]];
                let c = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
                let area2 = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
                if e > min_edge {
                    println!(
                        "      tri at strip pos {p}: idx {i0} {i1} {i2} edge {e:.1} width {:.2} pos {:?} {:?} {:?}",
                        area2 / e,
                        v[0],
                        v[1],
                        v[2]
                    );
                }
            }
        }
    }
}
