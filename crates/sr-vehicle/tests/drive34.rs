// SPDX-License-Identifier: Apache-2.0
//! drive34: handling metrics on a flat plane (old vs `SimTuning::drive34`), real car + table.
//! 0-100 km/h, top speed, coast-down, braking distance, cornering (lateral g / yaw rate), steer response.

use std::sync::Arc;

use glam::Vec3;
use sr_formats::vpp::PackSet;
use sr_tables::TableSet;
use sr_vehicle::sim::{Controls, FlatGround, VehicleSim};
use sr_vehicle::{Car, HandlingParams};

fn setup(name: &str, on: bool) -> Option<VehicleSim> {
    let dir = std::env::var("SR1_PACKFILES").ok()?;
    let packs = Arc::new(PackSet::open_dir(dir).ok()?);
    let data = packs.read(&format!("{name}.car_xbox2")).ok()?;
    let car = Car::from_file(name, &data).expect("car");
    let ts = TableSet::from_packset(packs);
    let params = HandlingParams::get(&ts, name).expect("handling");
    let low = car.wheels.iter().map(|w| w.position.y - w.radius).fold(f32::MAX, f32::min);
    let mut s = VehicleSim::new(&car, &params, Vec3::new(0.0, -low + 0.05, 0.0));
    s.tuning.drive34 = on;
    let g = FlatGround { height: 0.0 };
    for _ in 0..120 {
        s.step(1.0 / 60.0, Controls::default(), &g);
    }
    Some(s)
}

const DT: f32 = 1.0 / 60.0;

fn up_to(s: &mut VehicleSim, v: f32) -> f32 {
    let g = FlatGround { height: 0.0 };
    let mut t = 0.0;
    while s.forward_speed() < v && t < 40.0 {
        s.step(DT, Controls { throttle: 1.0, ..Default::default() }, &g);
        t += DT;
    }
    t
}

#[test]
fn metrics() {
    for name in ["car_2dr_sports05", "car_4dr_standard02", "suv_4dr_luxury01", "car_4dr_police01"] {
        for on in [false, true] {
            let Some(mut s) = setup(name, on) else {
                eprintln!("SR1_PACKFILES not set, skipping");
                return;
            };
            let g = FlatGround { height: 0.0 };
            let t100 = up_to(&mut s, 100.0 / 3.6);
            let mut top = 0.0f32;
            for _ in 0..(20.0 / DT) as usize {
                s.step(DT, Controls { throttle: 1.0, ..Default::default() }, &g);
                top = top.max(s.forward_speed());
            }
            // Coast 100 -> 60 km/h.
            let mut c = setup(name, on).unwrap();
            up_to(&mut c, 100.0 / 3.6);
            let mut tc = 0.0;
            while c.forward_speed() > 60.0 / 3.6 && tc < 60.0 {
                c.step(DT, Controls::default(), &g);
                tc += DT;
            }
            // Brake 100 -> 0.
            let mut b = setup(name, on).unwrap();
            up_to(&mut b, 100.0 / 3.6);
            let z0 = b.position;
            let mut tb = 0.0;
            while b.forward_speed() > 0.3 && tb < 20.0 {
                b.step(DT, Controls { brake: 1.0, ..Default::default() }, &g);
                tb += DT;
            }
            let db = (b.position - z0).length();
            // Cornering: full lock with throttle holding speed, from 10 / 20 / 30 m/s, 3 s; measure the last 1 s.
            let mut corner = String::new();
            for v0 in [10.0f32, 20.0, 30.0] {
                let mut k = setup(name, on).unwrap();
                up_to(&mut k, v0);
                let mut yaw_rate = 0.0;
                let mut speed = 0.0;
                let mut first63 = None;
                let mut rates = Vec::new();
                for i in 0..(3.0 / DT) as usize {
                    let thr = if k.forward_speed() < v0 { 0.6 } else { 0.0 };
                    k.step(DT, Controls { throttle: thr, steer: 1.0, ..Default::default() }, &g);
                    rates.push(k.angular_velocity.y);
                    if i as f32 * DT >= 2.0 {
                        yaw_rate += k.angular_velocity.y / 60.0;
                        speed += k.velocity.length() / 60.0;
                    }
                }
                for (i, r) in rates.iter().enumerate() {
                    if first63.is_none() && r.abs() >= 0.63 * yaw_rate.abs() {
                        first63 = Some(i as f32 * DT);
                    }
                }
                let lat_g = (yaw_rate * speed).abs() / 9.81;
                corner += &format!(" | full lock @{v0:.0}: {:.0} deg/s {:.1} m/s {lat_g:.2} g resp63 {:.2} s up.y {:.2}", yaw_rate.to_degrees(), speed, first63.unwrap_or(-1.0), k.up().y);
            }
            println!(
                "drive34={on} {name}: 0-100 {t100:.1} s, top {:.0} km/h, coast 100->60 {tc:.1} s, brake 100->0 {db:.1} m {tb:.2} s{corner}",
                top * 3.6
            );
        }
    }
}
