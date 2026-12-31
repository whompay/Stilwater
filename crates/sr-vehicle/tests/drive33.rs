// SPDX-License-Identifier: Apache-2.0
//! car33: handbrake / drift A/B on a flat plane (old vs `SimTuning::drive33`), real car + table.

use std::sync::Arc;

use glam::Vec3;
use sr_formats::vpp::PackSet;
use sr_tables::TableSet;
use sr_vehicle::sim::{Controls, FlatGround, VehicleSim};
use sr_vehicle::{Car, HandlingParams};

fn setup(name: &str) -> Option<VehicleSim> {
    let dir = std::env::var("SR1_PACKFILES").ok()?;
    let packs = Arc::new(PackSet::open_dir(dir).ok()?);
    let data = packs.read(&format!("{name}.car_xbox2")).ok()?;
    let car = Car::from_file(name, &data).expect("car");
    let ts = TableSet::from_packset(packs);
    let params = HandlingParams::get(&ts, name).expect("handling");
    let low = car.wheels.iter().map(|w| w.position.y - w.radius).fold(f32::MAX, f32::min);
    Some(VehicleSim::new(&car, &params, Vec3::new(0.0, -low + 0.05, 0.0)))
}

fn heading(s: &VehicleSim) -> f32 {
    let f = s.forward();
    f.x.atan2(f.z).to_degrees()
}

fn run(sim: &mut VehicleSim, g: &FlatGround, secs: f32, c: Controls) {
    let dt = 1.0 / 60.0;
    for _ in 0..(secs / dt) as usize {
        sim.step(dt, c, g);
        assert!(sim.position.is_finite() && sim.velocity.is_finite());
    }
}

#[test]
fn handbrake_ab() {
    for name in ["car_2dr_sports05", "car_4dr_standard02", "suv_4dr_luxury01"] {
        for on in [false, true] {
            let Some(mut sim) = setup(name) else {
                eprintln!("SR1_PACKFILES not set, skipping");
                return;
            };
            sim.tuning.drive33 = on;
            let g = FlatGround { height: 0.0 };
            run(&mut sim, &g, 2.0, Controls::default());
            // Up to ~20 m/s.
            for _ in 0..600 {
                if sim.forward_speed() >= 20.0 {
                    break;
                }
                run(&mut sim, &g, 1.0 / 60.0, Controls { throttle: 1.0, ..Default::default() });
            }
            let v0 = sim.velocity.length();
            let h0 = heading(&sim);
            // Handbrake turn: handbrake + full left, no throttle, 1.5 s.
            run(&mut sim, &g, 1.5, Controls { steer: 1.0, handbrake: true, ..Default::default() });
            let v1 = sim.velocity.length();
            let turned = (heading(&sim) - h0 + 540.0) % 360.0 - 180.0;
            let slip = (sim.rotation.inverse() * sim.velocity).x;
            // Let go and drive on 1 s.
            run(&mut sim, &g, 1.0, Controls { throttle: 1.0, ..Default::default() });
            let v2 = sim.velocity.length();
            // Straight handbrake stop from ~20 m/s.
            let Some(mut s2) = setup(name) else { return };
            s2.tuning.drive33 = on;
            run(&mut s2, &g, 2.0, Controls::default());
            for _ in 0..600 {
                if s2.forward_speed() >= 20.0 {
                    break;
                }
                run(&mut s2, &g, 1.0 / 60.0, Controls { throttle: 1.0, ..Default::default() });
            }
            run(&mut s2, &g, 1.0, Controls { handbrake: true, ..Default::default() });
            let vs = s2.velocity.length();
            // Steady cornering at ~20 m/s (no handbrake): yaw after 1.5 s full steer with throttle.
            let Some(mut s3) = setup(name) else { return };
            s3.tuning.drive33 = on;
            run(&mut s3, &g, 2.0, Controls::default());
            for _ in 0..600 {
                if s3.forward_speed() >= 20.0 {
                    break;
                }
                run(&mut s3, &g, 1.0 / 60.0, Controls { throttle: 1.0, ..Default::default() });
            }
            let hc = heading(&s3);
            run(&mut s3, &g, 1.5, Controls { steer: 1.0, throttle: 0.5, ..Default::default() });
            let tc = (heading(&s3) - hc + 540.0) % 360.0 - 180.0;
            println!(
                "car33 drive33={on} {name}: handbrake turn {v0:.1} -> {v1:.1} m/s, turned {turned:+.0} deg, slip {slip:+.1} m/s, +1 s throttle {v2:.1} | straight handbrake 1 s: 20 -> {vs:.1} m/s | corner 1.5 s: turned {tc:+.0} deg, {:.1} m/s, up.y {:.2}",
                s3.velocity.length(),
                s3.up().y
            );
            assert!(sim.up().y > 0.5 && s3.up().y > 0.5, "{name}: stays on its wheels");
        }
    }
}
