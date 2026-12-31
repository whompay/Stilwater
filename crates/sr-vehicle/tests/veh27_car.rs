// SPDX-License-Identifier: Apache-2.0
//! veh27: door parts / hinges / locators of the cars the player enters.
//! Run: `cargo test -p sr-vehicle --test veh27_car -- --ignored --nocapture`.

use sr_formats::vpp::PackSet;
use sr_vehicle::Car;

#[test]
#[ignore]
fn veh27_doors_locators() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let Ok(packs) = PackSet::open_dir(dir) else { return };
    for name in ["car_2dr_sports05", "car_4dr_standard08", "car_2dr_compact01", "car_4dr_luxury01", "car_4dr_police01", "suv_4dr_01", "truck_2dr_pickup01"] {
        let Ok(data) = packs.read(&format!("{name}.car_xbox2")) else { println!("VEH27 {name}: not found"); continue };
        let Ok(car) = Car::from_file(name, &data) else { println!("VEH27 {name}: parse error"); continue };
        println!("VEH27 {name}: bbox {:?}..{:?} doors {:?}", car.bbox_min, car.bbox_max, car.doors);
        for &d in &car.doors {
            let p = &car.parts[d];
            let kids: Vec<usize> = car.parts.iter().filter(|c| c.parent == Some(d)).map(|c| c.index).collect();
            println!("   door {d}: kind {:?} parent {:?} visible {} hinge {:?} bbox {:?}..{:?} world_t {:?} kids {kids:?}", p.kind, p.parent, p.visible, p.hinge, p.bbox_min, p.bbox_max, p.world.translation);
        }
        for l in &car.locators { println!("   loc {} flags {:#x} pos {:?} rot {:?}", l.name, l.flags, l.position, l.rotation); }
    }
}
