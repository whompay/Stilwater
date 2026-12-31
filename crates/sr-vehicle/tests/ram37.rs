// SPDX-License-Identifier: Apache-2.0
//! drive37: a car shoved sideways into a 1 m planter (wheel rays only, like a traffic car) must not be
//! launched by its suspension (damper pump when a wheel ray flips between the planter top and the road).
//! Run with STILWATER_RAM37=0 for the old behaviour.
use std::sync::Arc;
use glam::Vec3;
use sr_formats::vpp::PackSet;
use sr_tables::TableSet;
use sr_vehicle::sim::{Controls, Ground, RayHit, VehicleSim};
use sr_vehicle::{Car, HandlingParams};

/// Road at y 0; a `h` m high planter / curb block for x > 1 (a ray starting inside it sees the road).
struct Planter(f32);
impl Ground for Planter {
    fn raycast(&self, o: Vec3, d: Vec3, max: f32) -> Option<RayHit> {
        if d.y >= -1e-4 { return None; }
        let top = if o.x > 1.0 && o.y > self.0 { self.0 } else { 0.0 };
        let t = (o.y - top) / -d.y;
        (t <= max).then_some(RayHit { distance: t, normal: Vec3::Y })
    }
}

#[test]
fn ram37_planter() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { eprintln!("SR1_PACKFILES not set"); return; };
    let packs = Arc::new(PackSet::open_dir(dir).expect("packs"));
    let tables = TableSet::from_packset(packs.clone());
    for name in ["car_2dr_compact01", "car_4dr_standard08"] {
        let car = Car::from_file(name, &packs.read(&format!("{name}.car_xbox2")).expect("car")).expect("car");
        let params = HandlingParams::get(&tables, name).expect("handling");
        let low = car.wheels.iter().map(|w| w.position.y - w.radius).fold(f32::MAX, f32::min);
        for (h, v0, x0) in [(0.2f32, 4.0f32, 0.0f32), (0.3, 4.0, 0.0), (0.45, 4.0, 0.0), (0.3, 8.0, -0.5), (0.45, 8.0, -0.5), (0.6, 8.0, -0.5), (0.45, 12.0, -1.0), (1.0, 6.0, 0.0)] {
            let g = Planter(h);
            let mut s = VehicleSim::new(&car, &params, Vec3::new(x0, -low + 0.05, 0.0));
            for _ in 0..60 { s.step(1.0 / 60.0, Controls { brake: 1.0, ..Default::default() }, &g); }
            s.velocity = Vec3::new(v0, 0.0, 0.0); // pushed sideways toward +X (the planter)
            let (mut ymax, mut upmin, mut vymax) = (f32::MIN, 1.0f32, 0.0f32);
            for _ in 0..240 {
                s.step(1.0 / 60.0, Controls { brake: 1.0, ..Default::default() }, &g);
                ymax = ymax.max(s.position.y);
                upmin = upmin.min(s.up().y);
                vymax = vymax.max(s.velocity.y);
            }
            eprintln!("ram37 {name} step {h} v0 {v0}: max y {ymax:.2} (start {:.2}) max vy {vymax:.1} min up.y {upmin:.2} end x {:.1} up.y {:.2}", -low + 0.05, s.position.x, s.up().y);
            if sr_vehicle::sim::ram37_on() {
                assert!(vymax < 6.0 && ymax < h + 2.0 && upmin > 0.0, "{name} step {h} v0 {v0} launched / flipped: max y {ymax} vy {vymax}");
            }
        }
    }
}
