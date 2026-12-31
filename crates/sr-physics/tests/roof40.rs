// SPDX-License-Identifier: Apache-2.0
//! drive40: a car resting on its roof must go to sleep (needs SR1_PACKFILES; skips when unset).
use glam::{Quat, Vec3};
use sr_physics::PhysicsWorld;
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
fn roof40() {
    let Some((mut w, car, params)) = setup("car_4dr_standard08", 50.0, 1.0) else { return };
    let dt = 1.0 / 60.0;
    let id = w.spawn_vehicle(&car, &params, Vec3::new(0.0, 0.0, 0.0), 0.3);
    {
        let v = w.vehicle_mut(id).unwrap();
        v.sim.rotation = Quat::from_rotation_y(0.3) * Quat::from_rotation_z(std::f32::consts::PI);
        v.sim.position.y += 1.2;
    }
    let mut slept_at = None;
    for k in 0..(6.0 / dt) as usize {
        w.step_vehicles(dt);
        let v = w.vehicle(id).unwrap();
        if k % 30 == 0 {
            println!("roof40 t {:.2} pos {:.2?} up {:.2} speed {:.2} asleep {}", k as f32 * dt, v.sim.position, v.sim.up().y, v.sim.velocity.length(), v.asleep);
        }
        if v.asleep && slept_at.is_none() { slept_at = Some(k as f32 * dt); }
    }
    let v = w.vehicle(id).unwrap();
    println!("roof40 RESULT up {:.2} asleep {} slept_at {:?} roofsleep40 {}", v.sim.up().y, v.asleep, slept_at, sr_physics::vehicle::roofsleep40_on());
    assert!(v.sim.up().y < -0.5, "car should still be on its roof");
    if sr_physics::vehicle::roofsleep40_on() { assert!(v.asleep, "roof car never slept"); }
}
