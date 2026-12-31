// SPDX-License-Identifier: Apache-2.0
//! drive36: synthetic wall tests (needs SR1_PACKFILES for a real car; skips when unset).
//! scrape: car at 10 m/s glancing along a long wall -> how many impact frames / closing speeds.
//! climb: car head-on into a 3.5 m wall with the throttle held -> must not climb it or roll over.
use glam::Vec3;
use sr_physics::PhysicsWorld;
use sr_vehicle::sim::Controls;
use sr_vehicle::{Car, HandlingParams};
use std::sync::Arc;

fn setup(car_name: &str, wall_x: f32, wall_h: f32) -> Option<(PhysicsWorld, Car, HandlingParams)> {
    let dir = std::env::var("SR1_PACKFILES").ok()?;
    let packs = Arc::new(sr_formats::vpp::PackSet::open_dir(dir).expect("packfiles"));
    let mut world = PhysicsWorld::new();
    let quad = |v: &mut Vec<[f32; 3]>, t: &mut Vec<[u32; 3]>, a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3]| {
        let n = v.len() as u32;
        v.extend_from_slice(&[a, b, c, d]);
        t.push([n, n + 1, n + 2]);
        t.push([n, n + 2, n + 3]);
    };
    let (mut v, mut t) = (Vec::new(), Vec::new());
    quad(&mut v, &mut t, [-100.0, 0.0, -100.0], [-100.0, 0.0, 200.0], [100.0, 0.0, 200.0], [100.0, 0.0, -100.0]);
    // Wall face at x = wall_x (normal -X), top at wall_h, solid block to x = wall_x + 4.
    let (x, h) = (wall_x, wall_h);
    quad(&mut v, &mut t, [x, 0.0, -100.0], [x, h, -100.0], [x, h, 200.0], [x, 0.0, 200.0]);
    quad(&mut v, &mut t, [x, h, -100.0], [x + 4.0, h, -100.0], [x + 4.0, h, 200.0], [x, h, 200.0]);
    world.add_static_mesh("test36", &v, &t).unwrap();
    world.sync();
    let data = packs.read(&format!("{car_name}.car_xbox2")).expect("car file");
    let car = Car::from_file(car_name, &data).expect("car");
    let ts = sr_tables::TableSet::from_packset(packs);
    let params = HandlingParams::get(&ts, car_name).expect("handling");
    Some((world, car, params))
}

#[test]
fn scrape36() {
    let Some((mut w, car, params)) = setup("car_2dr_sports05", 3.0, 3.5) else { return };
    let dt = 1.0 / 60.0;
    // Along +Z, 10 deg towards the wall (+X).
    let yaw = 10f32.to_radians();
    let id = w.spawn_vehicle(&car, &params, Vec3::new(-2.0, 0.0, -60.0), yaw);
    let mass = w.vehicle(id).unwrap().sim.mass;
    let (mut frames, mut old_dmg, mut first) = (0, 0.0f32, None);
    for k in 0..(8.0 / dt) as usize {
        let steer = if first.is_some() { -0.15 } else { 0.0 }; // keep pressing into the wall a little
        w.set_controls(id, Controls { throttle: 1.0, steer, ..Default::default() });
        w.step_vehicles(dt);
        let v = w.vehicle(id).unwrap();
        let wall: Vec<_> = v.impacts.iter().filter(|i| i.normal.y.abs() < 0.6 && i.speed > 3.0).collect();
        if let Some(i) = wall.iter().max_by(|a, b| a.speed.total_cmp(&b.speed)) {
            frames += 1;
            old_dmg += ((i.speed * mass - 1000.0) / 100.0).max(0.0);
            first.get_or_insert(k);
        }
        if k % 10 == 0 || !v.impacts.is_empty() && k % 2 == 0 {
            println!("scrape36 t {:.2} pos {:.2?} fs {:.1} up {:.2} impacts {:?}", k as f32 * dt, v.sim.position, v.sim.forward_speed(), v.sim.up().y,
                v.impacts.iter().map(|i| (format!("{:.1}", i.speed), format!("{:.2?}", i.normal))).collect::<Vec<_>>());
        }
    }
    println!("scrape36 RESULT impact frames > 3 m/s: {frames}, old per-frame damage {old_dmg:.0} hp (mass {mass:.0})");
}

#[test]
fn climb36() {
    let Some((mut w, car, params)) = setup("car_2dr_sports05", 15.0, 3.5) else { return };
    let dt = 1.0 / 60.0;
    let id = w.spawn_vehicle(&car, &params, Vec3::new(0.0, 0.0, 0.0), 90f32.to_radians()); // facing +X
    let y0 = w.vehicle(id).unwrap().sim.position.y;
    let (mut max_y, mut min_up) = (f32::MIN, 1.0f32);
    for k in 0..(12.0 / dt) as usize {
        w.set_controls(id, Controls { throttle: 1.0, ..Default::default() });
        w.step_vehicles(dt);
        let v = w.vehicle(id).unwrap();
        max_y = max_y.max(v.sim.position.y);
        min_up = min_up.min(v.sim.up().y);
        if k % 15 == 0 {
            println!("climb36 t {:.2} pos {:.2?} fs {:.1} up {:.2} pitch_fwd_y {:.2} contacts {:?} impacts {:?}", k as f32 * dt, v.sim.position, v.sim.forward_speed(), v.sim.up().y, v.sim.forward().y,
                v.sim.wheels.iter().map(|w| w.contact as u8).collect::<Vec<_>>(),
                v.impacts.iter().map(|i| (format!("{:.1}", i.speed), format!("{:.2?}", i.normal))).collect::<Vec<_>>());
        }
    }
    println!("climb36 RESULT rise {:.2} m, min up.y {min_up:.2}", max_y - y0);
}

#[test]
fn roof36() {
    // drive36: a car dropped on its roof stays there (retail, FLIP36); STILWATER_FLIP36=0 = old auto-right.
    let Some((mut w, car, params)) = setup("car_2dr_sports05", 50.0, 1.0) else { return };
    let dt = 1.0 / 60.0;
    let id = w.spawn_vehicle(&car, &params, Vec3::new(0.0, 0.0, 0.0), 0.0);
    {
        let v = w.vehicle_mut(id).unwrap();
        v.sim.rotation = glam::Quat::from_rotation_z(std::f32::consts::PI);
        v.sim.position.y += 1.0;
    }
    let mut last_up = -1.0;
    for k in 0..(6.0 / dt) as usize {
        w.set_controls(id, Controls { throttle: 1.0, ..Default::default() });
        w.step_vehicles(dt);
        let v = w.vehicle(id).unwrap();
        last_up = v.sim.up().y;
        if k % 60 == 0 {
            println!("roof36 t {:.1} pos {:.2?} up {:.2} speed {:.2}", k as f32 * dt, v.sim.position, last_up, v.sim.velocity.length());
        }
    }
    println!("roof36 RESULT up.y after 6 s {last_up:.2} (flip36 {})", sr_physics::vehicle::flip36_on());
    if sr_physics::vehicle::flip36_on() {
        assert!(last_up < -0.5, "car on its roof was put back on its wheels");
    }
}
