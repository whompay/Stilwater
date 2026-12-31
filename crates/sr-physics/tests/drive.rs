// SPDX-License-Identifier: Apache-2.0
//! Headless driving on real city collision (`SR1_PACKFILES`; skips when
//! unset): sr_chunk01 + sr_chunk02 collision, a real car with its table
//! handling. Drives 15 s with steering and checks the car stays on the road
//! (wheels grounded, never under the street), then drives straight into a
//! building wall and checks the chassis stops at it.

use glam::Vec3;
use sr_physics::{PhysicsWorld, VehicleId};
use sr_vehicle::sim::Controls;
use sr_vehicle::{Car, HandlingParams};
use std::sync::Arc;

struct Setup {
    world: PhysicsWorld,
    car: Car,
    params: HandlingParams,
}

fn setup(car_name: &str) -> Option<Setup> {
    let dir = std::env::var("SR1_PACKFILES").ok()?;
    let packs = Arc::new(sr_formats::vpp::PackSet::open_dir(dir).expect("packfiles"));
    let mut world = PhysicsWorld::new();
    for n in ["sr_chunk01", "sr_chunk02"] {
        let data = packs.read(&format!("{n}.bbchunk_xbox2")).expect("chunk");
        let (cm, _) = sr_collision::extract(&data).expect("collision");
        world.add_static_mesh(n, &cm.vertices, &cm.triangles).expect("trimesh");
    }
    world.sync();
    let data = packs.read(&format!("{car_name}.car_xbox2")).expect("car file");
    let car = Car::from_file(car_name, &data).expect("car");
    let ts = sr_tables::TableSet::from_packset(packs);
    let params = HandlingParams::get(&ts, car_name).expect("handling");
    Some(Setup { world, car, params })
}

/// Flat, open street points around `around` (median height first).
fn street_points(world: &PhysicsWorld, around: Vec3) -> Vec<Vec3> {
    let mut found: Vec<Vec3> = Vec::new();
    for i in 0..600 {
        let a = i as f32 * 2.399;
        let r = 2.0 * (i as f32).sqrt();
        let p = around + Vec3::new(a.cos() * r, 0.0, a.sin() * r);
        let Some(h) = world.raycast_static(Vec3::new(p.x, 300.0, p.z), Vec3::NEG_Y, 600.0) else { continue };
        if h.normal.y.abs() < 0.98 {
            continue;
        }
        let flat = [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z].iter().all(|d| {
            world
                .raycast_static(Vec3::new(h.point.x + d.x * 4.0, 300.0, h.point.z + d.z * 4.0), Vec3::NEG_Y, 600.0)
                .is_some_and(|g| (g.point.y - h.point.y).abs() < 0.3)
        });
        if flat {
            found.push(h.point);
        }
    }
    let mut ys: Vec<f32> = found.iter().map(|p| p.y).collect();
    ys.sort_by(f32::total_cmp);
    let median = ys.get(ys.len() / 2).copied().unwrap_or(0.0);
    found.retain(|p| (p.y - median).abs() < 0.5);
    found
}

/// Height of the static surface under `p` (ray from 3 m above).
fn surface(world: &PhysicsWorld, p: Vec3) -> Option<f32> {
    world.raycast_static(p + Vec3::Y * 3.0, Vec3::NEG_Y, 20.0).map(|h| h.point.y)
}

fn wheel_bottoms(world: &PhysicsWorld, id: VehicleId) -> Vec<Vec3> {
    let v = world.vehicle(id).expect("vehicle");
    let s = &v.sim;
    s.wheels
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let centre = s.position + s.rotation * s.wheel_offset(i).transform_point3(w.mount);
            centre - s.up() * w.radius
        })
        .collect()
}

#[test]
fn drive_city_streets() {
    let Some(mut s) = setup("car_2dr_sports05") else {
        println!("SR1_PACKFILES not set; skipping");
        return;
    };
    let dt = 1.0 / 60.0;
    for (k, around) in [Vec3::new(1185.0, 0.0, -132.0), Vec3::new(800.0, 0.0, 150.0)].into_iter().enumerate() {
        let pts = street_points(&s.world, around);
        let start = pts[0];
        // Head along the longest free direction (a street, not into a building).
        let best = (0..16)
            .map(|i| {
                let a = i as f32 / 16.0 * std::f32::consts::TAU;
                let d = Vec3::new(a.sin(), 0.0, a.cos());
                let free = s.world.raycast_static(start + Vec3::Y * 1.2, d, 200.0).map_or(200.0, |h| h.distance);
                // Loaded street under the whole corridor (only two chunks are
                // loaded: do not drive off the collision that exists).
                let side = Vec3::new(d.z, 0.0, -d.x);
                let ground = (1..100)
                    .map(|m| m as f32 * 2.0)
                    .take_while(|&m| {
                        [-6.0f32, 0.0, 6.0].iter().all(|&o| surface(&s.world, start + d * m + side * o).is_some_and(|y| (y - start.y).abs() < 0.4))
                    })
                    .last()
                    .unwrap_or(0.0);
                (free.min(ground), a)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .expect("dirs");
        println!("run {k}: start {start:?}, heading {:.0} deg, free {:.0} m", best.1.to_degrees(), best.0);
        let id = s.world.spawn_vehicle(&s.car, &s.params, start, best.1);
        // Settle.
        for _ in 0..90 {
            s.world.step_vehicles(dt);
        }
        let v = s.world.vehicle(id).unwrap();
        assert!(!v.frozen, "ground under the car");
        assert!(v.sim.wheels.iter().all(|w| w.contact), "settled on four wheels");
        let p0 = v.sim.position;
        let mut grounded_frames = 0;
        let mut worst_sink: f32 = 0.0;
        let mut travelled = 0.0;
        let mut last = p0;
        let mut max_speed: f32 = 0.0;
        let frames = (15.0 / dt) as usize;
        for f in 0..frames {
            let t = f as f32 * dt;
            let c = Controls { throttle: if t < 12.0 { 0.7 } else { 0.0 }, brake: if t >= 12.0 { 1.0 } else { 0.0 }, steer: (t * 0.8).sin() * 0.6, handbrake: false };
            s.world.set_controls(id, c);
            s.world.step_vehicles(dt);
            let v = s.world.vehicle(id).unwrap();
            if v.sim.wheels.iter().filter(|w| w.contact).count() >= 3 {
                grounded_frames += 1;
            }
            for b in wheel_bottoms(&s.world, id) {
                if let Some(y) = surface(&s.world, b) {
                    worst_sink = worst_sink.max(y - b.y);
                }
            }
            travelled += (v.sim.position - last).length();
            last = v.sim.position;
            max_speed = max_speed.max(v.sim.velocity.length());
            assert!(v.sim.position.is_finite());
        }
        let v = s.world.vehicle(id).unwrap();
        let ratio = grounded_frames as f32 / frames as f32;
        println!(
            "run {k}: travelled {travelled:.0} m, max {max_speed:.1} m/s ({:.0} km/h), grounded {:.1}%, worst sink {worst_sink:.3} m, end {:?} up {:.3}, impacts last frame {}",
            max_speed * 3.6,
            ratio * 100.0,
            v.sim.position,
            v.sim.up().y,
            v.impacts.len()
        );
        assert!(travelled > 60.0, "drove somewhere ({travelled})");
        assert!(ratio > 0.95, "wheels on the road ({ratio})");
        assert!(worst_sink < 0.15, "never under the street ({worst_sink})");
        assert!(v.sim.up().y > 0.9, "upright");
        let end_surface = surface(&s.world, v.sim.position + v.sim.rotation * v.chassis.center).expect("ground under the end point");
        assert!(v.sim.position.y > end_surface - 1.0);
        s.world.remove_vehicle(id);
    }
}

#[test]
fn wall_stops_the_car() {
    let Some(mut s) = setup("car_4dr_police01") else {
        println!("SR1_PACKFILES not set; skipping");
        return;
    };
    let dt = 1.0 / 60.0;
    // A street point with a vertical wall 25-60 m ahead across flat ground.
    let mut chosen = None;
    'outer: for around in [Vec3::new(1185.0, 0.0, -132.0), Vec3::new(800.0, 0.0, 150.0)] {
        for p in street_points(&s.world, around).into_iter().step_by(7) {
            for i in 0..24 {
                let a = i as f32 / 24.0 * std::f32::consts::TAU;
                let d = Vec3::new(a.sin(), 0.0, a.cos());
                let Some(h) = s.world.raycast_static(p + Vec3::Y * 1.0, d, 60.0) else { continue };
                if h.distance < 25.0 || h.normal.y.abs() > 0.15 || h.normal.dot(-d) < 0.85 {
                    continue;
                }
                // Same height 1 m and 2.5 m up (a wall, not a curb/ramp), and flat road up to it.
                let high = s.world.raycast_static(p + Vec3::Y * 2.5, d, 60.0);
                if high.is_none_or(|g| (g.distance - h.distance).abs() > 0.5) {
                    continue;
                }
                let flat = (0..((h.distance - 2.0) as i32)).all(|m| surface(&s.world, p + d * m as f32).is_some_and(|y| (y - p.y).abs() < 0.25));
                if flat {
                    chosen = Some((p, a, d, h.distance, h.point));
                    break 'outer;
                }
            }
        }
    }
    let (start, yaw, dir, dist, wall) = chosen.expect("a wall ahead of a street");
    println!("wall {dist:.1} m ahead of {start:?} at {wall:?}");
    let id = s.world.spawn_vehicle(&s.car, &s.params, start, yaw);
    for _ in 0..60 {
        s.world.step_vehicles(dt);
    }
    let front = |w: &PhysicsWorld| {
        let v = w.vehicle(id).unwrap();
        let c = v.sim.position + v.sim.rotation * v.chassis.center;
        (c + v.sim.forward() * v.chassis.half.z).dot(dir)
    };
    let wall_d = wall.dot(dir);
    let mut max_speed: f32 = 0.0;
    let mut hit_speed = 0.0;
    let mut max_front = f32::MIN;
    for _ in 0..(8.0 / dt) as usize {
        s.world.set_controls(id, Controls { throttle: 1.0, ..Default::default() });
        s.world.step_vehicles(dt);
        let v = s.world.vehicle(id).unwrap();
        if std::env::var("DRIVE_DEBUG").is_ok() {
            println!(
                "pos {:.2?} v {:.2} fs {:.2} up {:.3} contacts {:?} comp {:.2?} impacts {:?} asleep {} frozen {} gear {} rpm {:.0}",
                v.sim.position, v.sim.velocity, v.sim.forward_speed(), v.sim.up().y,
                v.sim.wheels.iter().map(|w| w.contact as u8).collect::<Vec<_>>(),
                v.sim.wheels.iter().map(|w| w.compression).collect::<Vec<_>>(),
                v.impacts.iter().map(|i| (i.speed, i.normal)).collect::<Vec<_>>(), v.asleep, v.frozen, v.sim.gear, v.sim.rpm
            );
            let p = v.sim.position;
            println!("  ray static {:?} all {:?} wide {:?}", s.world.raycast_static(p + Vec3::Y, Vec3::NEG_Y, 60.0).map(|h| h.point.y),
                s.world.raycast(p + Vec3::Y, Vec3::NEG_Y, 60.0).map(|h| h.point.y),
                s.world.raycast_static(Vec3::new(p.x, 300.0, p.z), Vec3::NEG_Y, 600.0).map(|h| h.point.y));
        }
        max_speed = max_speed.max(v.sim.forward_speed());
        for i in &v.impacts {
            if i.speed > hit_speed {
                hit_speed = i.speed;
            }
        }
        max_front = max_front.max(front(&s.world));
    }
    let v = s.world.vehicle(id).unwrap();
    println!(
        "max speed {max_speed:.1} m/s, impact {hit_speed:.1} m/s, front stops {:.2} m before the wall (max reached {:.2}), speed now {:.2}",
        wall_d - front(&s.world),
        wall_d - max_front,
        v.sim.velocity.dot(dir)
    );
    assert!(max_speed > 8.0, "got going");
    assert!(hit_speed > 5.0, "hit the wall");
    assert!(max_front < wall_d + 0.05, "chassis never passes the wall");
    assert!(v.sim.velocity.dot(dir).abs() < 1.0, "stopped at the wall");
}
