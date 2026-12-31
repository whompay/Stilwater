// SPDX-License-Identifier: Apache-2.0
//! people13: per-part triangle winding vs vertex-normal agreement (black patches on cloth).
//! Run: `cargo test -p sr-character --test people13_dump -- --ignored --nocapture` (P13_PRESET=name).

use sr_character::{Assets, Character};

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }

#[test]
#[ignore]
fn people13_winding() {
    if std::env::var("SR1_PACKFILES").is_err() { return; }
    let Ok(a) = Assets::open_default() else { return };
    let presets = std::env::var("P13_PRESET").unwrap_or_else(|_| "player".into());
    for preset in presets.split(',') {
        let Ok(c) = Character::assemble(&a, preset) else { println!("preset {preset}: assemble failed"); continue };
        println!("#### preset {preset} anim_set {} rig {} bones {} main {} sec {}", c.anim_set, c.rig_name, c.rig.bones.len(), c.rig.main_bone_count, c.rig.secondary_bone_count);
        for p in &c.parts {
            let (mut flip, mut zero, mut tot) = (0usize, 0usize, 0usize);
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            let mut sides = [0usize; 2];
            for t in p.indices.chunks_exact(3) {
                let v: Vec<_> = t.iter().map(|&i| &p.vertices[i as usize]).collect();
                let f = cross(sub(v[1].position, v[0].position), sub(v[2].position, v[0].position));
                let n = [0, 1, 2].map(|k| v[0].normal[k] + v[1].normal[k] + v[2].normal[k]);
                tot += 1;
                if dot(n, n) < 1e-8 { zero += 1; continue; }
                if dot(f, n) < 0.0 {
                    flip += 1;
                    for k in 0..3 { for vv in &v { lo[k] = lo[k].min(vv.position[k]); hi[k] = hi[k].max(vv.position[k]); } }
                    sides[(v[0].position[0] > 0.0) as usize] += 1;
                }
            }
            let mut used = std::collections::BTreeMap::<u8, (usize, f32)>::new();
            for v in &p.vertices { for k in 0..4 { if v.weights[k] > 0.0 { let e = used.entry(v.joints[k]).or_insert((0, 0.0)); e.0 += 1; e.1 += v.weights[k]; } } }
            let names: Vec<String> = used.iter().map(|(j, (n, w))| format!("{}:{}({n},{w:.0})", j, c.rig.bones.get(*j as usize).map(|b| b.name.as_str()).unwrap_or("?"))).collect();
            println!("  bones remapped {} unmatched {} used {}", p.remapped_bones, p.unmatched_bones, names.join(" "));
            // outwardness: vertex normal vs direction from the body axis (x=0, z=mean z) in the A-pose
            let zc = p.vertices.iter().map(|v| v.position[2]).sum::<f32>() / p.vertices.len().max(1) as f32;
            let mut inward = [0usize; 2]; let mut ylo = [f32::MAX; 2]; let mut yhi = [f32::MIN; 2];
            for v in &p.vertices {
                let d = [v.position[0], 0.0, v.position[2] - zc];
                if dot(d, d) > 1e-4 && dot(v.normal, d) / dot(d, d).sqrt() < -0.3 {
                    let s = (v.position[0] > 0.0) as usize; inward[s] += 1; ylo[s] = ylo[s].min(v.position[1]); yhi[s] = yhi[s].max(v.position[1]);
                }
            }
            let nlen: f32 = p.vertices.iter().map(|v| dot(v.normal, v.normal).sqrt()).sum::<f32>() / p.vertices.len().max(1) as f32;
            println!("  inward-normal verts x<0 {} (y {:.2}..{:.2}) x>0 {} (y {:.2}..{:.2}) of {} avg|n| {nlen:.3}", inward[0], ylo[0], yhi[0], inward[1], ylo[1], yhi[1], p.vertices.len());
            println!("part {} tris {tot} flipped {flip} zero_n {zero} flipped x<0/x>0 {:?} bbox {:?}..{:?}", p.mesh, sides, lo, hi);
        }
    }
}

/// people13: CPU-skin each part with the idle/walk clip and compare skinned vertex normals with
/// skinned face normals (a wrong normal transform shows up as disagreement on one side).
#[test]
#[ignore]
fn people13_skinned_normals() {
    use sr_character::Locomotion;
    if std::env::var("SR1_PACKFILES").is_err() { return; }
    let Ok(a) = Assets::open_default() else { return };
    let preset = std::env::var("P13_PRESET").unwrap_or_else(|_| "player".into());
    let Ok(c) = Character::assemble(&a, &preset) else { return };
    for st in [Locomotion::Idle, Locomotion::Walk] {
        let Ok((name, clip)) = a.locomotion_clip(&c.anim_set, st) else { println!("no clip {st:?}"); continue };
        let global = clip.sample(&c.rig, 0.4);
        let pal = c.palette_from_global(&global);
        println!("#### {st:?} clip {name} bones {} palette {}", global.len(), pal.len());
        for (bi, m) in pal.iter().enumerate() {
            let d = m.determinant();
            let sx = m.x_axis.truncate().length();
            if (d.abs() - 1.0).abs() > 0.05 || (sx - 1.0).abs() > 0.05 {
                println!("  bone {bi} {} det {d:.3} |x| {sx:.3}", c.rig.bones.get(bi).map(|b| b.name.as_str()).unwrap_or("?"));
            }
        }
        for p in &c.parts {
            let sk: Vec<([f32; 3], [f32; 3])> = p.vertices.iter().map(|v| {
                let mut m = glam::Mat4::ZERO;
                for k in 0..4 { if v.weights[k] > 0.0 { m += *pal.get(v.joints[k] as usize).unwrap_or(&glam::Mat4::IDENTITY) * v.weights[k]; } }
                let pp = m.transform_point3(glam::Vec3::from(v.position));
                let nn = m.transform_vector3(glam::Vec3::from(v.normal)).normalize_or_zero();
                (pp.into(), nn.into())
            }).collect();
            let mut bad = [0usize; 2]; let mut tot = 0usize; let mut bones = std::collections::BTreeMap::<u8, usize>::new();
            for t in p.indices.chunks_exact(3) {
                let v: Vec<_> = t.iter().map(|&i| sk[i as usize]).collect();
                let f = cross(sub(v[1].0, v[0].0), sub(v[2].0, v[0].0));
                let fl = dot(f, f).sqrt(); if fl < 1e-9 { continue; }
                let n = [0, 1, 2].map(|k| v[0].1[k] + v[1].1[k] + v[2].1[k]);
                let nl = dot(n, n).sqrt(); if nl < 1e-6 { continue; }
                tot += 1;
                if dot(f, n) / (fl * nl) < 0.2 {
                    let rest = &p.vertices[t[0] as usize];
                    bad[(rest.position[0] > 0.0) as usize] += 1;
                    let j = (0..4).max_by(|&x, &y| rest.weights[x].total_cmp(&rest.weights[y])).unwrap_or(0);
                    *bones.entry(rest.joints[j]).or_default() += 1;
                }
            }
            // also the original (bind) disagreement for reference
            println!("  part {} tris {tot} skinned-normal disagree x<0 {} x>0 {} by main bone {:?}", p.mesh, bad[0], bad[1], bones);
        }
    }
}
