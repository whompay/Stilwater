// SPDX-License-Identifier: Apache-2.0
//! Parses every `.car_xbox2` in `$SR1_PACKFILES` (skipped when unset).

use sr_formats::vpp::{Archive, PackSet};
use sr_vehicle::{Car, PartKind};

fn packs() -> Option<PackSet> {
    let dir = std::env::var("SR1_PACKFILES").ok()?;
    PackSet::open_dir(dir).ok()
}

#[test]
fn parse_all_cars() {
    let Some(packs) = packs() else {
        eprintln!("SR1_PACKFILES not set, skipping");
        return;
    };
    let mut total = 0;
    let mut ok = 0;
    let mut wheel_counts = std::collections::BTreeMap::new();
    let mut kinds = std::collections::BTreeMap::new();
    let mut tri_agree = (0usize, 0usize);
    for archive in &packs.archives {
        let archive: &Archive = archive;
        for entry in archive.entries.iter().filter(|e| e.extension().eq_ignore_ascii_case("car_xbox2")) {
            total += 1;
            let data = archive.read(entry).expect("read");
            match Car::from_file(&entry.name, &data) {
                Ok(car) => {
                    ok += 1;
                    *wheel_counts.entry(car.wheels.len()).or_insert(0) += 1;
                    if car.wheels.len() > 6 || car.wheels.len() < 4 {
                        println!("{}: {} wheels", entry.name, car.wheels.len());
                    }
                    for p in &car.parts {
                        *kinds.entry(format!("{:?}", p.kind)).or_insert(0) += 1;
                    }
                    // Winding vs stored normals.
                    let g = car.merged();
                    for t in g.indices.chunks_exact(3) {
                        let [a, b, c] = [t[0], t[1], t[2]].map(|i| glam::Vec3::from(g.positions[i as usize]));
                        let n = (b - a).cross(c - a);
                        let vn = glam::Vec3::from(g.normals[t[0] as usize])
                            + glam::Vec3::from(g.normals[t[1] as usize])
                            + glam::Vec3::from(g.normals[t[2] as usize]);
                        if n.length() > 1e-9 && vn.length() > 1e-6 {
                            if n.dot(vn) > 0.0 {
                                tri_agree.0 += 1;
                            } else {
                                tri_agree.1 += 1;
                            }
                        }
                    }
                    let _ = PartKind::Rigid;
                }
                Err(e) => println!("FAIL {}: {e}", entry.name),
            }
        }
    }
    println!("car_xbox2: {ok}/{total} parse");
    println!("wheel counts: {wheel_counts:?}");
    println!("part kinds: {kinds:?}");
    println!("triangles agreeing with stored normals: {} vs {}", tri_agree.0, tri_agree.1);
    assert_eq!(ok, total);
}

#[test]
fn handling_and_spawn_list() {
    let Some(packs) = packs() else {
        return;
    };
    let packs = std::sync::Arc::new(packs);
    let ts = sr_tables::TableSet::from_packset(packs.clone());
    let all = sr_vehicle::HandlingParams::all(&ts).expect("vehicles.xtbl");
    let with_axles = all.iter().filter(|h| !h.axles.is_empty()).count();
    let steering = all.iter().filter(|h| h.axles.iter().any(|a| a.steers)).count();
    println!("vehicles: {} ({} with axles, {} with a steering axle)", all.len(), with_axles, steering);
    let s05 = all.iter().find(|h| h.name == "car_2dr_sports05").expect("sports05");
    println!("{s05:#?}");
    assert_eq!(s05.mass, 1500.0);
    assert_eq!(s05.transmission.gear_ratios, vec![3.38, 2.25, 1.5, 1.1]);
    assert!(s05.axles[0].steers && !s05.axles[1].steers);
    let spawn = sr_vehicle::spawn_list(&ts, |n| packs.contains(n)).expect("spawn list");
    println!("drivable: {} {:?}", spawn.len(), spawn.iter().map(|s| s.name.as_str()).collect::<Vec<_>>());
    assert!(spawn.len() > 50);
    // Every drivable car parses and has >= 3 wheels.
    for e in &spawn {
        let data = packs.read(&e.car_file).expect("read");
        let car = sr_vehicle::Car::from_file(&e.name, &data).expect("parse");
        assert!(car.wheels.len() >= 3, "{}: {} wheels", e.name, car.wheels.len());
    }
}
