// SPDX-License-Identifier: Apache-2.0
//! Stream structure on a real tree (`SR1_SPT_DIR` = folder with loose
//! `.spt_xbox2` files, e.g. _engine_scratch\spt; skipped when unset):
//! 5 streams (branches, fronds, 3 leaf LODs), leaf quads share their centre,
//! corner indices 0..47 into the 48-entry corner table at 0x140.

use sr_tree::MeshKind;

#[test]
fn black_gum_streams() {
    let Ok(dir) = std::env::var("SR1_SPT_DIR") else {
        println!("SR1_SPT_DIR not set; skipping");
        return;
    };
    let data = std::fs::read(std::path::Path::new(&dir).join("black_gum_1.spt_xbox2")).expect("black_gum_1");
    let t = sr_tree::parse(&data).expect("parse");
    let kinds: Vec<MeshKind> = t.meshes.iter().map(|m| m.kind).collect();
    assert_eq!(kinds, [MeshKind::Branches, MeshKind::Fronds, MeshKind::Leaves, MeshKind::LeafLod, MeshKind::LeafLod]);
    assert_eq!(t.leaf_corners.len(), 48);
    // Card 0: (+x,+y) (-x,+y) (-x,-y) (+x,-y).
    let c = &t.leaf_corners;
    assert!((c[0].x - 0.051).abs() < 0.002 && (c[0].y - 0.029).abs() < 0.002, "{:?}", &c[..4]);
    assert!(c[1].x < 0.0 && c[1].y > 0.0 && c[2].x < 0.0 && c[2].y < 0.0 && c[3].x > 0.0 && c[3].y < 0.0);
    let leaves = &t.meshes[2];
    assert_eq!(leaves.vertices.len() % 4, 0);
    for q in leaves.vertices.chunks_exact(4) {
        assert!(q.iter().all(|v| v.position == q[0].position), "leaf quad corners share the centre");
        let corner = q[0].extra[3] as usize;
        assert!(corner < 48 && corner % 4 == 0 && q[3].extra[3] as usize == corner + 3);
        assert_eq!(q[0].extra[4], 1.0, "LOD 0 card size");
    }
    let lod_sizes: Vec<f32> = t.meshes[3..].iter().map(|m| m.vertices[0].extra[4]).collect();
    assert_eq!(lod_sizes, [1.45, 1.9]);
    // Fronds: a strip of 3-vertex rows; no degenerate / long triangles left.
    let f = &t.meshes[1];
    assert_eq!(f.vertex_stride, 36);
    let longest = f
        .indices
        .chunks_exact(3)
        .map(|tr| {
            let p = |i: u32| f.vertices[i as usize].position;
            (p(tr[0]) - p(tr[1])).length().max((p(tr[1]) - p(tr[2])).length()).max((p(tr[0]) - p(tr[2])).length())
        })
        .fold(0.0f32, f32::max);
    println!("fronds: {} triangles, longest edge {longest:.3} (tree height {:.2})", f.indices.len() / 3, t.bounds.max.y);
    assert!(longest < 0.25, "frond triangles span across fronds: {longest}");
}
