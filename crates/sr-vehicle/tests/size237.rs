//! play145 (#237 'the car is too big next to the player'): mesh size of SR1 cars vs the wheel positions / radius (file units = metres?).
use sr_formats::vpp::PackSet;

#[test]
fn size237() {
    let Some(packs) = std::env::var("SR1_PACKFILES").ok().and_then(|d| PackSet::open_dir(d).ok()) else { return };
    for n in ["car_2dr_sports05", "car_2dr_sports01", "car_2dr_sports02", "car_2dr_sports04", "car_2dr_compact01", "car_2dr_muscle01", "car_4dr_std01", "car_4dr_std02", "car_4dr_police01", "car_4dr_taxi", "truck_2dr_pickup01", "suv_4dr_01"] {
        let Ok(data) = packs.read(&format!("{n}.car_xbox2")) else { println!("size237 {n}: no file"); continue };
        let Ok(car) = sr_vehicle::Car::from_file(n, &data) else { println!("size237 {n}: parse"); continue };
        let g = car.merged();
        let (mut lo, mut hi) = (glam::Vec3::splat(9e9), glam::Vec3::splat(-9e9));
        for p in &g.positions { let p = glam::Vec3::from(*p); lo = lo.min(p); hi = hi.max(p); }
        let d = hi - lo;
        let w: Vec<String> = car.wheels.iter().map(|w| format!("r{:.3} w{:.2} @({:.2},{:.2},{:.2})", w.radius, w.width, w.position.x, w.position.y, w.position.z)).collect(); // mem148
        println!("size237 {n}: size x {:.2} y {:.2} z {:.2} (min {lo:.2} max {hi:.2}) file bbox {:.2?}..{:.2?} wheels {}", d.x, d.y, d.z, car.bbox_min, car.bbox_max, w.join(" "));
    }
}
