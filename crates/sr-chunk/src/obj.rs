// SPDX-License-Identifier: Apache-2.0
//! Wavefront OBJ/MTL export for inspection. OBJ is right-handed Y-up with CCW
//! fronts like the engine convention; V is flipped (`1 - v`) because OBJ puts
//! v = 0 at the bottom of the image.

use crate::ChunkMesh;
use std::fmt::Write as _;

/// Write `mesh` as OBJ text (`mtllib` = `mtl_name`), materials named after the
/// diffuse texture (`tex_<name>` / `untextured`).
pub fn to_obj(mesh: &ChunkMesh, textures: &[String], mtl_name: &str) -> String {
    let mut s = String::with_capacity(mesh.positions.len() * 80);
    let _ = writeln!(s, "mtllib {mtl_name}");
    for p in &mesh.positions {
        let _ = writeln!(s, "v {} {} {}", p[0], p[1], p[2]);
    }
    for t in &mesh.uvs {
        let _ = writeln!(s, "vt {} {}", t[0], 1.0 - t[1]);
    }
    for n in &mesh.normals {
        let _ = writeln!(s, "vn {} {} {}", n[0], n[1], n[2]);
    }
    for sm in &mesh.submeshes {
        let _ = writeln!(s, "usemtl {}", material_name(sm.texture, textures));
        let a = sm.first_index as usize;
        for t in mesh.indices[a..a + sm.index_count as usize].chunks_exact(3) {
            let (x, y, z) = (t[0] + 1, t[1] + 1, t[2] + 1);
            let _ = writeln!(s, "f {x}/{x}/{x} {y}/{y}/{y} {z}/{z}/{z}");
        }
    }
    s
}

fn material_name(texture: Option<usize>, textures: &[String]) -> String {
    match texture.and_then(|t| textures.get(t)) {
        Some(n) => format!("tex_{}", n.replace(['.', ' '], "_")),
        None => "untextured".into(),
    }
}

/// MTL text for every texture referenced by `mesh` (`map_Kd <name>.png`).
pub fn to_mtl(mesh: &ChunkMesh, textures: &[String]) -> String {
    let mut seen = std::collections::BTreeSet::new();
    for sm in &mesh.submeshes {
        seen.insert(sm.texture);
    }
    let mut s = String::new();
    for t in seen {
        let _ = writeln!(s, "newmtl {}\nKd 1 1 1", material_name(t, textures));
        if let Some(n) = t.and_then(|t| textures.get(t)) {
            let base = n.rsplit_once('.').map(|x| x.0).unwrap_or(n);
            let _ = writeln!(s, "map_Kd {base}.png");
        }
        s.push('\n');
    }
    s
}
