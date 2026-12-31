// SPDX-License-Identifier: Apache-2.0
//! Curbs on real city collision: find curb steps around the church in
//! sr_chunk02, walk the character up them and drive a car over them, and
//! report heights / climb times / bumps. Data: `SR1_PACKFILES` (everything)
//! or `SR1_LOOSE` = folder with loose `sr_chunkNN.bbchunk_xbox2` (walking
//! only). Skips when neither is set.

use glam::Vec3;
use sr_physics::{Character, CharacterConfig, MoveInput, PhysicsWorld};
use sr_vehicle::sim::Controls;
use sr_vehicle::{Car, HandlingParams};
use std::sync::Arc;

const AROUND: Vec3 = Vec3::new(734.0, 0.0, 103.0);

struct Data {
    packs: Option<Arc<sr_formats::vpp::PackSet>>,
    loose: Option<std::path::PathBuf>,
}

impl Data {
    fn open() -> Option<Self> {
        let packs = std::env::var("SR1_PACKFILES").ok().map(|d| Arc::new(sr_formats::vpp::PackSet::open_dir(d).expect("packfiles")));
        let loose = std::env::var("SR1_LOOSE").ok().map(std::path::PathBuf::from);
        (packs.is_some() || loose.is_some()).then_some(Self { packs, loose })
    }
    fn read(&self, f: &str) -> Option<Vec<u8>> {
        if let Some(p) = &self.packs {
            return p.read(f).ok();
        }
        std::fs::read(self.loose.as_ref()?.join(f)).ok()
    }
}

/// A curb: the low-side point just before the riser, the direction up the
/// step (unit, XZ) and the height of the step.
#[derive(Clone, Copy, Debug)]
struct Curb {
    low: Vec3,
    up: Vec3,
    height: f32,
}

fn ground(w: &PhysicsWorld, x: f32, z: f32, from: f32) -> Option<(f32, Vec3)> {
    w.raycast_static(Vec3::new(x, from, z), Vec3::NEG_Y, 30.0).map(|h| (h.point.y, h.normal))
}

/// Curb steps along X and Z scan lines: flat low ground, a rise of
/// 0.06..0.45 m within 0.3 m, flat high ground behind it.
fn find_curbs(w: &PhysicsWorld, around: Vec3, radius: f32) -> Vec<Curb> {
    let mut out: Vec<Curb> = Vec::new();
    let step = 0.1;
    let from = around.y + 20.0;
    for axis in [Vec3::X, Vec3::Z] {
        let side = Vec3::new(axis.z, 0.0, axis.x);
        let mut line = -radius;
        while line <= radius {
            let base = around + side * line;
            let mut prev: Option<(f32, f32)> = None; // (t, y)
            let mut t = -radius;
            while t <= radius {
                let p = base + axis * t;
                let g = ground(w, p.x, p.z, from);
                if let (Some((y, n)), Some((pt, py))) = (g, prev) {
                    let dh = y - py;
                    for (dir, rise) in [(axis, dh), (-axis, -dh)] {
                        if !(0.06..=0.45).contains(&rise) || n.y < 0.9 {
                            continue;
                        }
                        // Flat 1 m on both sides.
                        let low_t = if dir == axis { pt } else { t };
                        let high_t = if dir == axis { t } else { pt };
                        let low_y = if dir == axis { py } else { y };
                        let high_y = if dir == axis { y } else { py };
                        let flat = |tt: f32, yy: f32| {
                            (1..=5).all(|k| {
                                let q = base + axis * tt;
                                ground(w, q.x + (dir * 0.2 * k as f32).x, q.z + (dir * 0.2 * k as f32).z, from).is_some_and(|(y2, _)| (y2 - yy).abs() < 0.05)
                            })
                        };
                        let low_ok = (1..=5).all(|k| {
                            let q = base + axis * low_t - dir * 0.2 * k as f32;
                            ground(w, q.x, q.z, from).is_some_and(|(y2, _)| (y2 - low_y).abs() < 0.05)
                        });
                        if !low_ok || !flat(high_t, high_y) {
                            continue;
                        }
                        let low = base + axis * low_t;
                        let low = Vec3::new(low.x, low_y, low.z);
                        if out.iter().all(|c| (c.low - low).length() > 6.0) {
                            out.push(Curb { low, up: dir, height: high_y - low_y });
                        }
                    }
                }
                prev = g.map(|(y, _)| (t, y));
                t += step;
            }
            line += 7.0;
        }
    }
    out
}

fn load(w: &mut PhysicsWorld, d: &Data) {
    for n in ["sr_chunk01", "sr_chunk02"] {
        let Some(data) = d.read(&format!("{n}.bbchunk_xbox2")) else { continue };
        let (cm, _) = sr_collision::extract(&data).expect("collision");
        w.add_static_mesh(n, &cm.vertices, &cm.triangles).expect("trimesh");
    }
    w.sync();
}

#[test]
fn curbs_walk_and_drive() {
    let Some(d) = Data::open() else {
        println!("SR1_PACKFILES / SR1_LOOSE not set; skipping");
        return;
    };
    let mut w = PhysicsWorld::new();
    load(&mut w, &d);
    let street = ground(&w, AROUND.x, AROUND.z, 50.0).map(|g| g.0).unwrap_or(-3.9);
    let curbs = find_curbs(&w, Vec3::new(AROUND.x, street, AROUND.z), 60.0);
    let mut hs: Vec<f32> = curbs.iter().map(|c| c.height).collect();
    hs.sort_by(f32::total_cmp);
    println!("{} curbs found, heights {:.2?}", curbs.len(), hs);
    assert!(!curbs.is_empty(), "no curbs found around the church");

    // Walking: 3 s towards the curb from 1.5 m before it, at walk and run.
    let mut climbed = 0;
    let mut tries = 0;
    for c in curbs.iter().take(24) {
        for run in [false, true] {
            tries += 1;
            let start = c.low - c.up * 1.5;
            let mut ch = Character::new(start + Vec3::Y * 0.05, CharacterConfig::default());
            let input = MoveInput { direction: c.up, run, jump: false };
            let dt = 1.0 / 60.0;
            let mut t_up = None;
            let mut max_vy: f32 = 0.0;
            let mut last = ch.position;
            for f in 0..180 {
                ch.update(&w, &input, dt);
                max_vy = max_vy.max((ch.position.y - last.y) / dt);
                last = ch.position;
                if t_up.is_none() && (ch.position - c.low).dot(c.up) > 0.6 && ch.position.y > c.low.y + c.height * 0.7 {
                    t_up = Some(f as f32 * dt);
                }
            }
            let along = (ch.position - c.low).dot(c.up);
            if t_up.is_some() {
                climbed += 1;
            }
            println!(
                "walk{} curb {:.2} m at {:.1?}: {} along {along:.1} m, y {:.2} -> {:.2}, max up-speed {max_vy:.1} m/s",
                if run { " (run)" } else { "" },
                c.height,
                c.low,
                t_up.map_or("STUCK".to_string(), |t| format!("up after {t:.2}s")),
                c.low.y,
                ch.position.y
            );
        }
    }
    println!("walking: climbed {climbed} of {tries}");

    // Driving (needs the car file and tables).
    let Some(packs) = d.packs.clone() else {
        println!("no SR1_PACKFILES: driving part skipped");
        assert!(climbed * 10 >= tries * 9, "character fails to climb curbs: {climbed}/{tries}");
        return;
    };
    let name = "car_4dr_standard08";
    let car = Car::from_file(name, &packs.read(&format!("{name}.car_xbox2")).expect("car")).expect("car");
    let params = HandlingParams::get(&sr_tables::TableSet::from_packset(packs), name).expect("handling");
    let mut crossed = 0;
    let mut runs = 0;
    let mut bad_starts = 0;
    for c in curbs.iter().take(12) {
        for speed_kmh in [15.0f32, 40.0] {
            // Car 12 m before the curb on the low side, square to it.
            let start = c.low - c.up * 12.0;
            if ground(&w, start.x, start.z, c.low.y + 5.0).is_none_or(|(y, _)| (y - c.low.y).abs() > 0.3) {
                continue;
            }
            // Only the curb in the way: a clear car-wide corridor from the
            // start to 8 m past the curb (no posts, walls, steps).
            let side = Vec3::new(-c.up.z, 0.0, c.up.x);
            let mut clear = true;
            let mut tt = -12.0f32;
            while tt <= 8.0 && clear {
                for s in [-1.1f32, 0.0, 1.1] {
                    let q = c.low + c.up * tt + side * s;
                    let want = if tt < -0.3 { c.low.y } else if tt > 0.5 { c.low.y + c.height } else { f32::NAN };
                    let ok = ground(&w, q.x, q.z, c.low.y + 5.0).is_some_and(|(y, _)| want.is_nan() || (y - want).abs() < 0.25);
                    clear &= ok;
                }
                tt += 0.25;
            }
            if !clear {
                continue;
            }
            runs += 1;
            let yaw = c.up.x.atan2(c.up.z);
            let id = w.spawn_vehicle(&car, &params, start + Vec3::Y * 0.6, yaw);
            let dt = 1.0 / 60.0;
            let target = speed_kmh / 3.6;
            let (mut max_pitch, mut max_vy, mut min_speed_after, mut airborne) = (0.0f32, 0.0f32, f32::MAX, 0usize);
            let mut reached = false;
            let mut stopped_at = None;
            for f in 0..600 {
                let v = w.vehicle(id).unwrap();
                let sp = v.sim.forward_speed();
                let throttle = if sp < target { 1.0 } else { 0.0 };
                w.set_controls(id, Controls { throttle, ..Default::default() });
                w.step_vehicles(dt);
                let v = w.vehicle(id).unwrap();
                let fwd = v.sim.forward();
                let pitch = fwd.y.asin().to_degrees();
                let along = (v.sim.position - c.low).dot(c.up);
                if (-3.0..4.0).contains(&along) {
                    max_pitch = max_pitch.max(pitch.abs());
                    max_vy = max_vy.max(v.sim.velocity.y.abs());
                    if v.sim.wheels.iter().all(|wh| !wh.contact) {
                        airborne += 1;
                    }
                    if along > -1.0 {
                        min_speed_after = min_speed_after.min(v.sim.forward_speed());
                    }
                }
                if along > 6.0 {
                    reached = true;
                    break;
                }
                if f > 120 && v.sim.forward_speed().abs() < 0.2 && stopped_at.is_none() {
                    stopped_at = Some(along);
                    // What holds it: impacts, wheels, rays ahead at bumper heights.
                    let front = v.sim.position + fwd * (v.chassis.half.z + v.chassis.center.z + 0.05);
                    let ground_y = ground(&w, v.sim.position.x, v.sim.position.z, v.sim.position.y + 2.0).map_or(f32::NAN, |g| g.0);
                    let rays: Vec<String> = [0.05f32, 0.15, 0.3, 0.5, 0.8]
                        .iter()
                        .map(|h| {
                            let o = Vec3::new(front.x, ground_y + h, front.z) - fwd * 0.6;
                            format!("{h}:{}", w.raycast_static(o, fwd, 3.0).map_or("-".into(), |r| format!("{:.2}@n{:.1?}", r.distance - 0.6, r.normal)))
                        })
                        .collect();
                    println!(
                        "   STOP: frozen {} asleep {} pos {:.2?} ground {ground_y:.2} chassis c {:.2?} half {:.2?} wheels {:?} impacts {:?} rays {rays:?}",
                        v.frozen,
                        v.asleep,
                        v.sim.position,
                        v.chassis.center,
                        v.chassis.half,
                        v.sim.wheels.iter().map(|wh| wh.contact).collect::<Vec<_>>(),
                        v.impacts.iter().map(|i| (i.speed, i.normal, i.point)).collect::<Vec<_>>()
                    );
                }
            }
            let moved = w.vehicle(id).is_some_and(|v| (v.sim.position - start).length() > 3.0);
            if !moved {
                // Spawned against / on top of something: not a curb result.
                runs -= 1;
                bad_starts += 1;
                w.remove_vehicle(id);
                continue;
            }
            if reached {
                crossed += 1;
            }
            println!(
                "drive {speed_kmh:.0} km/h over {:.2} m curb at {:.1?}: {} max pitch {max_pitch:.1} deg, max |vy| {max_vy:.2} m/s, all-wheels-off {airborne} frames, min speed near curb {:.1} m/s{}",
                c.height,
                c.low,
                if reached { "crossed," } else { "DID NOT CROSS," },
                min_speed_after,
                stopped_at.map_or(String::new(), |a| format!(", stopped {a:.1} m from the curb"))
            );
            w.remove_vehicle(id);
        }
    }
    println!("driving: crossed {crossed} of {runs} ({bad_starts} bad start spots skipped)");
    assert!(climbed * 10 >= tries * 9, "character fails to climb curbs: {climbed}/{tries}");
    assert!(crossed * 10 >= runs * 9, "cars fail to cross curbs: {crossed}/{runs}");
}

/// `CURB_PROFILE=x,z,dx,dz`: height profile along (dx, dz) from -4 to +10 m
/// at lateral offsets -0.9 / 0 / +0.9 m (debugging a curb a car cannot cross).
#[test]
fn curb_profile() {
    let (Some(d), Ok(spec)) = (Data::open(), std::env::var("CURB_PROFILE")) else { return };
    let v: Vec<f32> = spec.split(',').filter_map(|t| t.trim().parse().ok()).collect();
    let (p, dir) = (Vec3::new(v[0], 0.0, v[1]), Vec3::new(v[2], 0.0, v[3]).normalize());
    let side = Vec3::new(-dir.z, 0.0, dir.x);
    let mut w = PhysicsWorld::new();
    load(&mut w, &d);
    let mut t = -4.0;
    while t <= 10.0 {
        let row: Vec<String> = [-0.9f32, 0.0, 0.9]
            .iter()
            .map(|s| {
                let q = p + dir * t + side * *s;
                ground(&w, q.x, q.z, 10.0).map_or("   -   ".into(), |(y, n)| format!("{y:6.2}/{:.2}", n.y))
            })
            .collect();
        println!("{t:5.2}  {}", row.join("  "));
        t += 0.2;
    }
}
