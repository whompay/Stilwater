// SPDX-License-Identifier: Apache-2.0
//! Skins a cmesh (LOD 0) with an anim pose and prints vertex positions as CSV:
//! `t,x,y,z,bone0`. usage: skin_dump <cmesh> <rig> <anim> <t0> [t1 ...]
//! (t = "bind" prints the undeformed mesh).

use glam::{Mat4, Vec3};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data = std::fs::read(&args[0])?;
    let mesh = sr_formats::mesh::parse(&data)?;
    let lod = &mesh.lods[0];
    let geo = sr_formats::mesh::lod_geometry(&data, lod);
    let skin = sr_anim::skin_vertices(&data, lod).ok_or("LOD 0 is not skinned")?;
    let rig = sr_anim::Rig::parse(&std::fs::read(&args[1])?)?;
    let anim = sr_anim::Anim::parse(&std::fs::read(&args[2])?)?;
    for t in &args[3..] {
        let pose = match t.parse::<f32>() {
            Ok(tv) => anim.sample(&rig, tv),
            Err(_) => rig.bind_global(),
        };
        let palette = sr_anim::mesh_skinning_matrices(&rig, &pose);
        for (p, s) in geo.positions.iter().zip(&skin) {
            let w = s.weights_f32();
            let mut m = Mat4::ZERO;
            for k in 0..4 {
                if w[k] > 0.0 {
                    m += palette.get(s.bones[k] as usize).copied().unwrap_or(Mat4::IDENTITY) * w[k];
                }
            }
            let q = m.transform_point3(Vec3::from(*p));
            println!("{t},{:.4},{:.4},{:.4},{}", q.x, q.y, q.z, s.bones[0]);
        }
    }
    Ok(())
}
