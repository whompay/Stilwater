// SPDX-License-Identifier: Apache-2.0
//! play141b (#206/#87): per SR1 car, every hinged part (doors / hood / trunk): hinge pivot vs the part's own geometry
//! under two readings (pivot in PARENT space = current engine, pivot in PART-LOCAL space) and the swing direction at
//! full open (door centroid should move OUT, hood/trunk centroid should move UP). Prints HINGE lines.
use glam::{Affine3A, Quat, Vec3};
use sr_formats::vpp::PackSet;

fn verts(car: &sr_vehicle::Car, root: usize) -> Vec<(Affine3A, Vec3)> {
    // (part world, local vertex) of the part + every child under it
    let mut out = Vec::new();
    for p in &car.parts {
        let mut cur = Some(p.index);
        let mut inside = false;
        for _ in 0..=car.parts.len() {
            match cur { Some(c) if c == root => { inside = true; break } Some(c) => cur = car.parts.get(c).and_then(|q| q.parent), None => break }
        }
        if inside { for v in &p.geometry.positions { out.push((p.world, Vec3::from(*v))); } }
    }
    out
}

#[test]
fn car141_hinge() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let Ok(packs) = PackSet::open_dir(dir) else { return };
    let mut all: Vec<String> = packs.by_extension("car_xbox2").map(|(_, e)| e.name.clone()).collect();
    all.sort();
    all.dedup();
    for f in all {
        let name = f.trim_end_matches(".car_xbox2");
        let Ok(data) = packs.read(&f) else { continue };
        let Ok(car) = sr_vehicle::Car::from_file(name, &data) else { continue };
        for p in &car.parts {
            let Some(h) = p.hinge else { continue };
            let door = car.doors.contains(&p.index);
            let pw = p.parent.and_then(|q| car.parts.get(q)).map_or(Affine3A::IDENTITY, |q| q.world);
            let vs = verts(&car, p.index);
            if vs.is_empty() { continue; }
            let rest: Vec<Vec3> = vs.iter().map(|(w, v)| w.transform_point3(*v)).collect();
            let c0: Vec3 = rest.iter().copied().sum::<Vec3>() / rest.len() as f32;
            let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for r in &rest { lo = lo.min(*r); hi = hi.max(*r); }
            let axis = Vec3::from(h.axis).normalize_or_zero();
            let pv = Vec3::from(h.pivot);
            let a = h.max_angle.clamp(0.3, 1.8);
            // A: pivot/axis in parent space (engine today)
            let piv_a = pw.transform_point3(pv);
            let ax_a = pw.transform_vector3(axis).normalize_or_zero();
            // B: pivot/axis in the part's own space
            let piv_b = p.world.transform_point3(pv);
            let ax_b = p.world.transform_vector3(axis).normalize_or_zero();
            let mut s = format!("HINGE {name} p{} door {door} kind {:?} par {:?} raw pivot ({:.2},{:.2},{:.2}) raw axis ({:.2},{:.2},{:.2}) max {:.2} | t ({:.2},{:.2},{:.2}) | geo ({:.2},{:.2},{:.2})..({:.2},{:.2},{:.2}) c ({:.2},{:.2},{:.2})",
                p.index, p.kind, p.parent, pv.x, pv.y, pv.z, axis.x, axis.y, axis.z, h.max_angle, p.world.translation.x, p.world.translation.y, p.world.translation.z, lo.x, lo.y, lo.z, hi.x, hi.y, hi.z, c0.x, c0.y, c0.z);
            for (tag, piv, ax) in [("A", piv_a, ax_a), ("B", piv_b, ax_b)] {
                // closest geometry point to the hinge line
                let mut dmin = f32::MAX;
                for r in &rest { let d = r - piv; let d = d - ax * d.dot(ax); dmin = dmin.min(d.length()); }
                for sg in [1.0f32, -1.0] {
                    let m = Affine3A::from_translation(piv) * Affine3A::from_quat(Quat::from_axis_angle(ax, sg * a)) * Affine3A::from_translation(-piv);
                    let c1: Vec3 = rest.iter().map(|r| m.transform_point3(*r)).sum::<Vec3>() / rest.len() as f32;
                    let dc = c1 - c0;
                    s += &format!(" | {tag}{} piv ({:.2},{:.2},{:.2}) line-dist {dmin:.2} dc ({:.2},{:.2},{:.2})", if sg > 0.0 { "+" } else { "-" }, piv.x, piv.y, piv.z, dc.x, dc.y, dc.z);
                }
            }
            println!("{s}");
        }
    }
}

/// play141b (#87): per SR1 car: every part (kind, flags, group, parent, hinge, bbox) + the diffuse textures its draws use
/// + body textures, to find damage-only meshes (rusty textures) shown on crashed cars. Prints PARTS / PART lines.
#[test]
fn car141_parts() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let Ok(packs) = PackSet::open_dir(dir) else { return };
    let want = std::env::var("CAR141_ONLY").unwrap_or_default();
    let mut all: Vec<String> = packs.by_extension("car_xbox2").map(|(_, e)| e.name.clone()).collect();
    all.sort();
    all.dedup();
    for f in all {
        let name = f.trim_end_matches(".car_xbox2");
        if !want.is_empty() && !want.split(',').any(|w| name.contains(w)) { continue; }
        let Ok(data) = packs.read(&f) else { continue };
        let Ok(file) = sr_vehicle::car::parse(&data) else { continue };
        let Ok(car) = sr_vehicle::Car::from_car_file(name, &file, &data) else { continue };
        let tex = |g: &sr_vehicle::Geometry| { let mut v: Vec<String> = g.draws.iter().map(|d| car.diffuse_texture(d.2 as usize).unwrap_or("-").to_string()).collect(); v.dedup(); v.join(",") };
        println!("PARTS {name} n {} textures {:?} body tex {}", car.parts.len(), car.texture_names, tex(&car.body));
        for (p, fp) in car.parts.iter().zip(file.parts.iter()) {
            let t = p.world.translation;
            println!("PART {name} p{} kind {:?} raw {} flags {:#x} group {} par {:?} vis {} hinge {} t ({:.2},{:.2},{:.2}) bb ({:.2},{:.2},{:.2})..({:.2},{:.2},{:.2}) tris {} tex {}", p.index, p.kind, fp.kind_raw, p.flags, fp.group, p.parent, p.visible, p.hinge.is_some(),
                t.x, t.y, t.z, p.bbox_min.x, p.bbox_min.y, p.bbox_min.z, p.bbox_max.x, p.bbox_max.y, p.bbox_max.z, p.geometry.indices.len() / 3, tex(&p.geometry));
        }
    }
}
