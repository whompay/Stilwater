// SPDX-License-Identifier: Apache-2.0
//! Headless drive on a flat plane with a real car + table (skipped without data).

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
    // Start with the wheels just above the ground.
    let low = car.wheels.iter().map(|w| w.position.y - w.radius).fold(f32::MAX, f32::min);
    Some(VehicleSim::new(&car, &params, Vec3::new(0.0, -low + 0.05, 0.0)))
}

fn run(sim: &mut VehicleSim, ground: &FlatGround, secs: f32, c: Controls) {
    let dt = 1.0 / 60.0;
    for _ in 0..(secs / dt) as usize {
        sim.step(dt, c, ground);
        assert!(sim.position.is_finite() && sim.velocity.is_finite(), "state blew up");
    }
}

#[test]
fn drive_on_plane() {
    for name in ["car_2dr_sports05", "suv_4dr_luxury01", "car_4dr_police01", "truck_2dr_semi01"] {
        let Some(mut sim) = setup(name) else {
            eprintln!("SR1_PACKFILES not set, skipping");
            return;
        };
        let ground = FlatGround { height: 0.0 };
        run(&mut sim, &ground, 3.0, Controls::default());
        let rest_y = sim.position.y;
        let comps: Vec<f32> = sim.wheels.iter().map(|w| w.compression).collect();
        println!("{name}: rest y {rest_y:.3}, compression {comps:.3?}, drift {:.3?} {:.3?}", sim.velocity, sim.angular_velocity);
        assert!(sim.wheels.iter().all(|w| w.contact), "{name}: all wheels on the ground at rest");
        assert!(sim.velocity.length() < 0.05, "{name}: settles");
        assert!(sim.up().y > 0.99, "{name}: level at rest");

        // Full throttle for 6 s.
        let start_z = sim.position.z;
        run(&mut sim, &ground, 6.0, Controls { throttle: 1.0, ..Default::default() });
        let v = sim.forward_speed();
        println!(
            "{name}: after 6 s throttle {:.1} m/s ({:.0} km/h), gear {}, rpm {:.0}, dist {:.1} m",
            v,
            v * 3.6,
            sim.gear,
            sim.rpm,
            sim.position.z - start_z
        );
        assert!(v > 8.0 && v < 60.0, "{name}: plausible acceleration ({v})");
        assert!(sim.position.x.abs() < 1.0, "{name}: drives straight");
        assert!(sim.up().y > 0.95, "{name}: upright");

        // Slow to ~15 m/s, then steer left for 2 s: heading turns towards +X.
        while sim.forward_speed() > 15.0 {
            run(&mut sim, &ground, 0.05, Controls { brake: 1.0, ..Default::default() });
        }
        let h0 = sim.forward();
        run(&mut sim, &ground, 2.0, Controls { throttle: 0.3, steer: 1.0, ..Default::default() });
        let h1 = sim.forward();
        let yaw = h0.cross(h1).y.asin().to_degrees();
        println!("{name}: turned {yaw:.0} deg left in 2 s at {:.1} m/s", sim.forward_speed());
        assert!(yaw > 20.0, "{name}: steering turns left ({yaw})");
        assert!(sim.up().y > 0.9, "{name}: no rollover");

        // Brake to a stop.
        run(&mut sim, &ground, 1.0, Controls { steer: 0.0, ..Default::default() });
        let v0 = sim.velocity.length();
        let p0 = sim.position;
        let mut t = 0.0;
        while sim.velocity.length() > 0.3 && t < 15.0 {
            run(&mut sim, &ground, 0.1, Controls { brake: 1.0, ..Default::default() });
            t += 0.1;
        }
        let d = (sim.position - p0).length();
        println!("{name}: braked from {v0:.1} m/s in {t:.1} s over {d:.1} m");
        assert!(t < 8.0, "{name}: brakes stop the car");
        assert!(sim.up().y > 0.95, "{name}: upright after braking");

        // Reverse.
        run(&mut sim, &ground, 2.0, Controls { throttle: -1.0, ..Default::default() });
        println!("{name}: reverse speed {:.1} m/s (gear {})", sim.forward_speed(), sim.gear);
        assert!(sim.forward_speed() < -1.0, "{name}: reverses");
    }
}

const CARS: [&str; 4] = ["car_2dr_sports05", "car_4dr_standard08", "car_4dr_police01", "suv_4dr_luxury01"];

/// Settle, then accelerate straight to `speed` (m/s).
fn get_to(sim: &mut VehicleSim, ground: &FlatGround, speed: f32) {
    run(sim, ground, 2.0, Controls::default());
    let mut t = 0.0;
    while sim.forward_speed() < speed && t < 20.0 {
        run(sim, ground, 0.05, Controls { throttle: 1.0, ..Default::default() });
        t += 0.05;
    }
}

#[test]
fn turn_90_degrees_at_15_upright() {
    for name in CARS {
        let Some(mut sim) = setup(name) else { return };
        let ground = FlatGround { height: 0.0 };
        get_to(&mut sim, &ground, 15.0);
        let h0 = sim.forward();
        let dt = 1.0 / 60.0;
        let mut t = 0.0;
        let mut min_up: f32 = 1.0;
        let mut min_wheels = usize::MAX;
        let mut turned = 0.0f32;
        while t < 8.0 {
            // Hold about 15 m/s with full lock.
            let throttle = if sim.forward_speed() < 15.0 { 0.6 } else { 0.0 };
            sim.step(dt, Controls { throttle, steer: 1.0, ..Default::default() }, &ground);
            t += dt;
            min_up = min_up.min(sim.up().y);
            min_wheels = min_wheels.min(sim.wheels.iter().filter(|w| w.contact).count());
            let h = sim.forward();
            turned = h0.dot(h).clamp(-1.0, 1.0).acos().to_degrees();
            if turned >= 90.0 {
                break;
            }
        }
        println!("{name}: 90 deg in {t:.2} s at {:.1} m/s, min up {min_up:.3}, min wheels down {min_wheels}", sim.forward_speed());
        assert!(turned >= 90.0, "{name}: completes the turn ({turned:.0} deg)");
        assert!(min_up > 0.9, "{name}: stays upright ({min_up})");
        assert!(min_wheels >= 3, "{name}: keeps its wheels on the road");
        // And keeps going straight afterwards.
        run(&mut sim, &ground, 2.0, Controls { throttle: 0.5, ..Default::default() });
        assert!(sim.up().y > 0.98, "{name}: level after the turn");
    }
}

#[test]
fn brakes_to_a_stop() {
    for name in CARS {
        let Some(mut sim) = setup(name) else { return };
        let ground = FlatGround { height: 0.0 };
        get_to(&mut sim, &ground, 25.0);
        let v0 = sim.forward_speed();
        let p0 = sim.position;
        let dir = sim.forward();
        let mut t = 0.0;
        while sim.velocity.length() > 0.1 && t < 10.0 {
            run(&mut sim, &ground, 0.05, Controls { brake: 1.0, ..Default::default() });
            t += 0.05;
        }
        let d = sim.position - p0;
        let lateral = (d - dir * d.dot(dir)).length();
        println!("{name}: {v0:.1} m/s -> stop in {t:.2} s over {:.1} m (lateral {lateral:.2} m)", d.length());
        assert!(t < 5.0, "{name}: stops in time ({t})");
        assert!(d.length() > 10.0 && d.length() < 60.0, "{name}: plausible braking distance");
        assert!(lateral < 1.0, "{name}: brakes in a straight line");
        assert!(sim.up().y > 0.98, "{name}: upright");
        // Stays stopped.
        run(&mut sim, &ground, 1.0, Controls { brake: 1.0, ..Default::default() });
        assert!(sim.velocity.length() < 0.1, "{name}: stays stopped");
    }
}

#[test]
fn reaches_a_plausible_top_speed() {
    for name in CARS {
        let Some(mut sim) = setup(name) else { return };
        let ground = FlatGround { height: 0.0 };
        run(&mut sim, &ground, 2.0, Controls::default());
        run(&mut sim, &ground, 30.0, Controls { throttle: 1.0, ..Default::default() });
        let v = sim.forward_speed();
        let cap = sim.params.max_speed * sim.tuning.max_speed_scale;
        println!("{name}: top speed {v:.1} m/s ({:.0} km/h), cap {cap:.1}, gear {}", v * 3.6, sim.gear);
        assert!(v > 25.0 && v < 70.0, "{name}: plausible top speed ({v})");
        assert!(v < cap * 1.05, "{name}: respects Maximum_Speed");
        // Within 0.3 degrees of the start heading.
        assert!(sim.position.x.abs() < 0.005 * sim.position.z.abs().max(1.0), "{name}: straight ({:.2} m off over {:.0} m)", sim.position.x, sim.position.z);
        assert!(sim.up().y > 0.98, "{name}: level at speed");
    }
}

#[test]
fn no_rollover_full_lock_at_speed() {
    for name in CARS {
        let Some(mut sim) = setup(name) else { return };
        let ground = FlatGround { height: 0.0 };
        get_to(&mut sim, &ground, 28.0);
        let dt = 1.0 / 60.0;
        let mut min_up: f32 = 1.0;
        for f in 0..(4.0 / dt) as usize {
            // Full lock, then flick the other way.
            let steer = if f < 120 { 1.0 } else { -1.0 };
            sim.step(dt, Controls { throttle: 1.0, steer, ..Default::default() }, &ground);
            min_up = min_up.min(sim.up().y);
        }
        println!("{name}: full lock + flick at 28 m/s, min up {min_up:.3}, end speed {:.1}", sim.forward_speed());
        assert!(min_up > 0.85, "{name}: no rollover ({min_up})");
    }
}
