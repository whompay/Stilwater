// SPDX-License-Identifier: Apache-2.0
//! mission49: retail locators/parts of the wr09 car carrier (sp_trailer_carri01), the semis and the carried car,
//! to derive carrier slot positions from retail data instead of GUESSED offsets.
//! Run: `cargo test -p sr-vehicle --test veh49_carrier -- --ignored --nocapture`.

use sr_formats::vpp::PackSet;
use sr_vehicle::Car;

#[test]
#[ignore]
fn veh49_carrier_dump() {
    let dir = std::env::var("SR1_PACKFILES").unwrap_or_else(|_| "../../../extracted/packfiles".into());
    let Ok(packs) = PackSet::open_dir(&dir) else { println!("VEH49 no packs at {dir}"); return };
    let mut names: Vec<String> = Vec::new();
    for a in &packs.archives { for e in &a.entries { let n = e.name.to_ascii_lowercase(); if n.contains("carri") || n.contains("trailer") { names.push(n); } } }
    names.sort(); names.dedup();
    println!("VEH49 files: {names:?}");
    for name in ["sp_trailer_carri01", "truck_2dr_semi01", "truck_2dr_semi02", "car_4dr_sports01"] {
        let Ok(data) = packs.read(&format!("{name}.car_xbox2")) else { println!("VEH49 {name}: not found"); continue };
        let car = match Car::from_file(name, &data) { Ok(c) => c, Err(e) => { println!("VEH49 {name}: parse error {e}"); continue } };
        println!("VEH49 {name}: bbox {:?}..{:?} parts {} wheels {}", car.bbox_min, car.bbox_max, car.parts.len(), car.wheels.len());
        for w in &car.wheels { println!("   wheel axle {} left {} pos {:?} r {}", w.axle, w.left, w.position, w.radius); }
        for p in &car.parts { println!("   part {} kind {:?} parent {:?} flags {:#x} vis {} t {:?} bbox {:?}..{:?}", p.index, p.kind, p.parent, p.flags, p.visible, p.world.translation, p.bbox_min, p.bbox_max); }
        for l in &car.locators { println!("   loc {} flags {:#x} pos {:?} rot {:?}", l.name, l.flags, l.position, l.rotation); }
    }
}

/// mission49: copy mission scripts out of the packs (read-only) for reading in bash.
#[test]
#[ignore]
fn veh49_lua_dump() {
    let dir = std::env::var("SR1_PACKFILES").unwrap_or_else(|_| "../../../extracted/packfiles".into());
    let Ok(packs) = PackSet::open_dir(&dir) else { println!("VEH49 no packs at {dir}"); return };
    let out = std::path::Path::new("../../../_engine_scratch/s49/lua");
    let _ = std::fs::create_dir_all(out);
    // mission50: STILWATER_LUA_LIST=a,b,c dumps those instead (comma list of script base names).
    let list50: Vec<String> = std::env::var("STILWATER_LUA_LIST").map(|v| v.split(',').map(|x| x.trim().to_string()).collect()).unwrap_or_default();
    let def: Vec<String> = ["wr09", "vk08", "wr02", "vk05", "vk07", "tss03", "lc05", "mission_global", "wr_racing01", "ug_lib"].iter().map(|x| x.to_string()).collect();
    for m in if list50.is_empty() { def } else { list50 } {
        for ext in ["lua", "cts"] {
            let n = format!("{m}.{ext}");
            match packs.read(&n) { Ok(d) => { let _ = std::fs::write(out.join(&n), &d); println!("VEH49 lua {n} {} bytes", d.len()); } Err(_) => {} }
        }
    }
}
