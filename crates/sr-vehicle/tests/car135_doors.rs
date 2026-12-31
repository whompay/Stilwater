// SPDX-License-Identifier: Apache-2.0
//! car135 (#176): retail door list (.car_xbox2 header +0x04, CarFile.doors) per SR1 vehicle: door count + each door's rest position
//! (car space, engine axes) and the seat locators, to replace the *_2dr_* name test with retail data.
use sr_formats::vpp::PackSet;
#[test]
fn car135_doors() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let Ok(packs) = PackSet::open_dir(dir) else { return };
    let mut all: Vec<String> = packs.by_extension("car_xbox2").map(|(_, e)| e.name.clone()).collect();
    all.sort();
    all.dedup();
    for f in all {
        let name = f.trim_end_matches(".car_xbox2");
        let Ok(data) = packs.read(&f) else { continue };
        let Ok(car) = sr_vehicle::Car::from_file(name, &data) else { println!("DOORS {name} parse fail"); continue };
        let doors: Vec<String> = car.doors.iter().filter_map(|&i| car.parts.iter().find(|p| p.index == i)).map(|p| {
            let t = p.world.translation;
            format!("p{}({:.2},{:.2},{:.2})", p.index, t.x, t.y, t.z)
        }).collect();
        let rear = car.locators.iter().filter(|l| l.name.starts_with("rear_") && l.name.ends_with("_passenger")).count();
        let seats: Vec<String> = car.locators.iter().filter(|l| l.name.ends_with("passenger") || l.name == "driver")
            .map(|l| format!("{}({:.2},{:.2},{:.2})", l.name, l.position[0], l.position[1], l.position[2])).collect();
        println!("DOORS {name} n={} rear_locs={rear} doors={doors:?} seats={seats:?} bbox z {:.2}..{:.2}", car.doors.len(), car.bbox_min.z, car.bbox_max.z);
    }
}
