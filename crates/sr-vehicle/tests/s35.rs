// SPDX-License-Identifier: Apache-2.0
//! s35: hill climb on a slope (user: no grip on steep roads) + turning circle at low speed (user: turning too hard).
use std::sync::Arc;
use glam::{Quat, Vec3};
use sr_formats::vpp::PackSet;
use sr_tables::TableSet;
use sr_vehicle::sim::{Controls, Ground, RayHit, VehicleSim};
use sr_vehicle::{Car, HandlingParams};

/// Plane through the origin rising along +Z at `deg` degrees.
struct Slope { n: Vec3 }
impl Slope { fn new(deg: f32) -> Self { let a = deg.to_radians(); Slope { n: Vec3::new(0.0, a.cos(), -a.sin()) } } }
impl Ground for Slope {
    fn raycast(&self, o: Vec3, d: Vec3, max: f32) -> Option<RayHit> {
        let den = self.n.dot(d);
        if den >= -1e-6 { return None; }
        let t = -self.n.dot(o) / den;
        (t >= 0.0 && t <= max).then_some(RayHit { distance: t, normal: self.n })
    }
}

fn setup(name: &str, deg: f32) -> Option<VehicleSim> {
    let dir = std::env::var("SR1_PACKFILES").ok()?;
    let packs = Arc::new(PackSet::open_dir(dir).ok()?);
    let car = Car::from_file(name, &packs.read(&format!("{name}.car_xbox2")).ok()?).expect("car");
    let params = HandlingParams::get(&TableSet::from_packset(packs), name).expect("handling");
    let low = car.wheels.iter().map(|w| w.position.y - w.radius).fold(f32::MAX, f32::min);
    let mut s = VehicleSim::new(&car, &params, Vec3::new(0.0, -low + 0.05, 0.0));
    // Pitch the car onto the slope (nose up toward +Z: rotate about -X).
    s.rotation = Quat::from_rotation_x(-deg.to_radians());
    let g = Slope::new(deg);
    for _ in 0..60 { s.step(1.0 / 60.0, Controls { brake: 1.0, ..Default::default() }, &g); }
    Some(s)
}

const DT: f32 = 1.0 / 60.0;

#[test]
fn hills_and_turning() {
    for name in ["car_4dr_standard08", "car_2dr_sports05", "suv_4dr_luxury01"] {
        let mut line = format!("{name}:");
        for deg in [0.0f32, 5.0, 10.0, 15.0, 20.0] {
            let Some(mut s) = setup(name, deg) else { eprintln!("SR1_PACKFILES not set"); return; };
            let g = Slope::new(deg);
            let z0 = s.position.z;
            let mut vmax = 0.0f32;
            for _ in 0..(8.0 / DT) as usize {
                s.step(DT, Controls { throttle: 1.0, ..Default::default() }, &g);
                vmax = vmax.max(s.forward_speed());
            }
            line += &format!(" | {deg:.0}deg: climbed {:.0} m in 8 s, top {:.0} km/h", s.position.z - z0, vmax * 3.6);
        }
        // Turning circle: full lock from rest with light throttle at 5 / 10 / 15 m/s on flat.
        for v0 in [5.0f32, 10.0, 15.0] {
            let mut s = setup(name, 0.0).unwrap();
            let g = Slope::new(0.0);
            let mut t = 0.0;
            while s.forward_speed() < v0 && t < 20.0 { s.step(DT, Controls { throttle: 1.0, ..Default::default() }, &g); t += DT; }
            let mut yaw = 0.0f32; let mut sp = 0.0f32;
            for i in 0..(3.0 / DT) as usize {
                let thr = if s.forward_speed() < v0 { 0.6 } else { 0.0 };
                s.step(DT, Controls { throttle: thr, steer: 1.0, ..Default::default() }, &g);
                if i as f32 * DT >= 2.0 { yaw += s.angular_velocity.y.abs() / 60.0; sp += s.velocity.length() / 60.0; }
            }
            line += &format!(" | lock @{v0:.0} m/s: radius {:.1} m ({:.0} deg/s)", sp / yaw.max(1e-3), yaw.to_degrees());
        }
        println!("S35 {line}");
    }
}
