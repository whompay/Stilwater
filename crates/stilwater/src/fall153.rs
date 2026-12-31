// SPDX-License-Identifier: Apache-2.0
//! life153 (#281 USER s152: 'a car drove up something and then glitched THROUGH the ground', vk01 area):
//! headless fuzz drives on the real collision around the vk01 warehouses (same chunk collision the game
//! builds: MOPP + col18 extras), many random starts / steering, full throttle. Per frame it checks whether
//! the car is under the ground (tyre bottoms below the first surface found from just above the car) or
//! fell far below where it started, and prints the frames before each event.
//! Env: FALL153_RUNS (default 120), FALL153_AT=x,z (default -50,-140), FALL153_R (150), FALL153_CAR,
//! FALL153_SECS (10), FALL153_SEED (1).

#[cfg(test)]
mod tests {
    use crate::assets::Assets;
    use crate::player::Player;
    use glam::{Quat, Vec3};
    use sr_formats::vpp::PackSet;
    use sr_vehicle::sim::Controls;
    use std::sync::Arc;

    fn envf(n: &str, d: f32) -> f32 {
        std::env::var(n).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d)
    }

    struct Lcg(u64);
    impl Lcg {
        fn f(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 33) as f32) / (1u64 << 31) as f32
        }
    }

    #[test]
    fn fall153_fuzz() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else {
            println!("SR1_PACKFILES not set; skipping");
            return;
        };
        let at = std::env::var("FALL153_AT").ok().map(|v| v.split(',').filter_map(|s| s.trim().parse::<f32>().ok()).collect::<Vec<_>>()).filter(|v| v.len() == 2).unwrap_or(vec![-50.0, -140.0]);
        let centre = Vec3::new(at[0], 0.0, at[1]);
        let radius = envf("FALL153_R", 150.0);
        let runs = envf("FALL153_RUNS", 120.0) as usize;
        let secs = envf("FALL153_SECS", 10.0);
        let car_name = std::env::var("FALL153_CAR").unwrap_or_else(|_| "car_2dr_muscle02".into());
        let assets = Arc::new(Assets::open(Some(std::path::Path::new(&dir)), &[], false).expect("assets"));
        let mut boxes: Vec<(String, Option<(Vec3, Vec3)>)> = Vec::new();
        let extra = std::env::var("FALL153_CHUNKS").unwrap_or_else(|_| "sr_chunk07_vk1".into());
        for n in ["sr_chunk06", "sr_chunk07", "sr_chunk07b", "sr_chunk08", "sr_chunk10", "sr_chunk12", "sr_chunk13"].iter().map(|s| s.to_string()).chain(extra.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty())) {
            let f = format!("{n}.bbchunk_xbox2");
            let Ok(d) = assets.read(&f) else { continue };
            let Ok(c) = sr_chunk::parse(&d) else { continue };
            let (mn, mx) = (Vec3::from(c.bounds_min), Vec3::from(c.bounds_max));
            let cl = Vec3::new(centre.x.clamp(mn.x, mx.x), 0.0, centre.z.clamp(mn.z, mx.z));
            println!("fall153 chunk {f} box {mn:.0?}..{mx:.0?} dist {:.0}", (cl - centre).length());
            boxes.push((f, Some((mn, mx))));
        }
        let mut player = Player::new(assets);
        let t0 = std::time::Instant::now();
        loop {
            player.plan_at(centre, boxes.iter().map(|(n, b)| (n.as_str(), *b)));
            let (l, p) = player.collision_stats();
            if (l > 0 && p == 0) || t0.elapsed().as_secs() > 240 {
                println!("fall153 collision: {l} loaded, {p} pending after {:.1} s", t0.elapsed().as_secs_f32());
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let packs = PackSet::open_dir(&dir).expect("packs");
        let tables = sr_tables::TableSet::from_packset(Arc::new(PackSet::open_dir(&dir).expect("packs")));
        let d = crate::drive::load_car_data(&packs, &tables, &car_name, false).expect("car");
        let w = player.physics_mut();
        let mut rng = Lcg(envf("FALL153_SEED", 1.0) as u64 * 7919 + 13);
        let dt = 1.0 / 60.0;
        let (mut n_runs, mut n_sunk, mut n_fell, mut n_climb) = (0usize, 0usize, 0usize, 0usize);
        let mut tries = 0;
        while n_runs < runs && tries < runs * 40 {
            tries += 1;
            let p = centre + Vec3::new((rng.f() * 2.0 - 1.0) * radius, 0.0, (rng.f() * 2.0 - 1.0) * radius);
            let yaw = rng.f() * std::f32::consts::TAU;
            let Some(g) = w.raycast_static(Vec3::new(p.x, 40.0, p.z), Vec3::NEG_Y, 80.0) else { continue };
            if g.normal.y < 0.95 || g.point.y > 2.0 {
                continue; // roofs / slopes
            }
            let fwd = Vec3::new(yaw.sin(), 0.0, yaw.cos());
            let feet = g.point;
            if w.raycast_static(feet + Vec3::Y * 0.8, fwd, 8.0).is_some() || w.raycast_static(feet + Vec3::Y * 0.8, -fwd, 3.0).is_some() || w.raycast_static(feet + Vec3::Y * 0.3, Vec3::Y, 4.0).is_some() {
                continue;
            }
            n_runs += 1;
            let id = w.spawn_vehicle(&d.car, &d.params, feet + Vec3::Y * 0.3, yaw);
            let mut steer = 0.0f32;
            let mut hist: std::collections::VecDeque<String> = Default::default();
            let (mut sunk_frames, mut fell, mut first_sunk) = (0usize, false, None::<f32>);
            let (mut max_rise, mut max_pitch) = (0.0f32, 0.0f32);
            let frames = (secs / dt) as usize;
            for f in 0..frames {
                if f % 90 == 0 {
                    steer = [-1.0, -0.5, 0.0, 0.0, 0.5, 1.0][(rng.f() * 5.999) as usize];
                }
                w.set_controls(id, Controls { throttle: 1.0, steer, ..Default::default() });
                w.step_vehicles(dt);
                let v = w.vehicle(id).unwrap();
                let s = &v.sim;
                let c = s.position + s.rotation * v.chassis.center;
                let wb = s.wheels.iter().map(|wh| (s.position + s.rotation * (wh.mount + Vec3::Y * (wh.axle.spring_length.max(0.05) * 0.5 - wh.radius))).y).fold(f32::MAX, f32::min);
                let top = w.raycast_static(c + Vec3::Y * 1.6, Vec3::NEG_Y, 6.0);
                let up = s.up();
                let pitch = s.forward().y.asin().to_degrees();
                max_pitch = max_pitch.max(pitch.abs());
                let gy = top.as_ref().map(|h| h.point.y);
                if let Some(gy) = gy {
                    max_rise = max_rise.max(gy - feet.y);
                }
                let is_sunk = top.as_ref().is_some_and(|h| h.normal.y.abs() > 0.7 && wb < h.point.y - 0.35 && c.y < h.point.y + 0.2);
                let contacts = s.wheels.iter().filter(|wh| wh.contact).count();
                let line = format!(
                    "  t {:.2} pos ({:.2},{:.3},{:.2}) c.y {:.3} wb {:.3} gy {} v ({:.1},{:.1},{:.1}) up.y {:.2} pitch {pitch:.0} contacts {contacts} g37 {:?} imp {:?}",
                    f as f32 * dt, s.position.x, s.position.y, s.position.z, c.y, wb, gy.map_or("-".into(), |g| format!("{g:.3}")), s.velocity.x, s.velocity.y, s.velocity.z, up.y,
                    s.wheels.iter().map(|wh| wh.ground37.map(|g| (g * 100.0).round() / 100.0)).collect::<Vec<_>>(),
                    v.impacts.iter().map(|i| (format!("{:.1}", i.speed), format!("{:.2?}", i.normal))).collect::<Vec<_>>()
                );
                hist.push_back(line.clone());
                if hist.len() > 60 {
                    hist.pop_front();
                }
                if is_sunk {
                    sunk_frames += 1;
                    if first_sunk.is_none() {
                        first_sunk = Some(f as f32 * dt);
                        println!("fall153 SUNK run {n_runs} start ({:.1},{:.2},{:.1}) yaw {:.0}: last 1 s:", feet.x, feet.y, feet.z, yaw.to_degrees());
                        for (k, h) in hist.iter().enumerate() {
                            if k % 3 == 0 || k + 4 > hist.len() {
                                println!("{h}");
                            }
                        }
                    } else if sunk_frames < 40 && sunk_frames % 5 == 0 {
                        println!("{line}");
                    }
                }
                if c.y < feet.y - 3.0 && !fell {
                    fell = true;
                    println!("fall153 FELL run {n_runs} start ({:.1},{:.2},{:.1}) at t {:.2}: {line}", feet.x, feet.y, feet.z, f as f32 * dt);
                    if first_sunk.is_none() {
                        for h in hist.iter().step_by(4) {
                            println!("{h}");
                        }
                    }
                }
            }
            let v = w.vehicle(id).unwrap();
            if max_rise > 0.5 {
                n_climb += 1;
            }
            if sunk_frames > 0 {
                n_sunk += 1;
            }
            if fell {
                n_fell += 1;
            }
            println!(
                "fall153 run {n_runs} start ({:.1},{:.2},{:.1}) yaw {:.0} -> end ({:.1},{:.2},{:.1}) max rise {max_rise:.2} max pitch {max_pitch:.0} sunk {sunk_frames} frames{} fell {fell}",
                feet.x, feet.y, feet.z, yaw.to_degrees(), v.sim.position.x, v.sim.position.y, v.sim.position.z, first_sunk.map_or(String::new(), |t| format!(" (first at {t:.2} s)"))
            );
            let _ = Quat::IDENTITY;
            w.remove_vehicle(id);
        }
        println!("fall153 SUMMARY car {car_name}: {n_runs} runs, climbed >0.5 m {n_climb}, sunk {n_sunk}, fell {n_fell}");
    }

    // ---- life153: synthetic course (ramps, stairs, curb, platform edges, obstacle car / pallet / dumpster boxes)
    fn push_box(v: &mut Vec<[f32; 3]>, t: &mut Vec<[u32; 3]>, mn: Vec3, mx: Vec3) {
        let b = v.len() as u32;
        for i in 0..8u32 {
            v.push([if i & 1 == 0 { mn.x } else { mx.x }, if i & 2 == 0 { mn.y } else { mx.y }, if i & 4 == 0 { mn.z } else { mx.z }]);
        }
        for q in [[0, 1, 3, 2], [4, 6, 7, 5], [0, 4, 5, 1], [2, 3, 7, 6], [0, 2, 6, 4], [1, 5, 7, 3]] {
            t.push([b + q[0], b + q[1], b + q[2]]);
            t.push([b + q[0], b + q[2], b + q[3]]);
        }
    }
    /// Wedge: x0..x1 wide, rising from y 0 at z0 to h at z1.
    fn push_wedge(v: &mut Vec<[f32; 3]>, t: &mut Vec<[u32; 3]>, x0: f32, x1: f32, z0: f32, z1: f32, h: f32) {
        let b = v.len() as u32;
        v.extend([[x0, 0.0, z0], [x1, 0.0, z0], [x0, 0.0, z1], [x1, 0.0, z1], [x0, h, z1], [x1, h, z1]]);
        for tri in [[0, 2, 4], [1, 5, 3], [0, 4, 5], [0, 5, 1], [2, 3, 5], [2, 5, 4], [0, 1, 3], [0, 3, 2]] {
            t.push([b + tri[0], b + tri[1], b + tri[2]]);
        }
    }

    #[test]
    fn fall153_course() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else {
            println!("SR1_PACKFILES not set; skipping");
            return;
        };
        let packs = PackSet::open_dir(&dir).expect("packs");
        let tables = sr_tables::TableSet::from_packset(Arc::new(PackSet::open_dir(&dir).expect("packs")));
        let car_name = std::env::var("FALL153_CAR").unwrap_or_else(|_| "car_2dr_muscle02".into());
        let d = crate::drive::load_car_data(&packs, &tables, &car_name, false).expect("car");
        let other = crate::drive::load_car_data(&packs, &tables, "car_4dr_standard08", false).expect("car");
        let (mut v, mut t): (Vec<[f32; 3]>, Vec<[u32; 3]>) = (Vec::new(), Vec::new());
        // floor y 0 (4 big triangles)
        v.extend([[-300.0, 0.0, -300.0], [300.0, 0.0, -300.0], [300.0, 0.0, 300.0], [-300.0, 0.0, 300.0]]);
        t.extend([[0, 2, 1], [0, 3, 2]]);
        // A x 0: ramp 11 deg to a 1.2 m dock, dock to z 40, open drop at the end
        push_wedge(&mut v, &mut t, -4.0, 4.0, 20.0, 26.0, 1.2);
        push_box(&mut v, &mut t, Vec3::new(-4.0, 0.0, 26.0), Vec3::new(4.0, 1.2, 40.0));
        // B x 30: 6 stairs 0.18 x 0.35, landing
        for k in 0..6 {
            push_box(&mut v, &mut t, Vec3::new(26.0, 0.0, 20.0 + k as f32 * 0.35), Vec3::new(34.0, 0.18 * (k + 1) as f32, 40.0));
        }
        // C x 60: 0.35 m curb block (between the RAM37 step 0.3 and the chassis box bottom)
        push_box(&mut v, &mut t, Vec3::new(56.0, 0.0, 20.0), Vec3::new(64.0, 0.35, 40.0));
        // G x 180: 30 deg ramp to 1.5 m, platform
        push_wedge(&mut v, &mut t, 176.0, 184.0, 20.0, 22.6, 1.5);
        push_box(&mut v, &mut t, Vec3::new(176.0, 0.0, 22.6), Vec3::new(184.0, 1.5, 40.0));
        // H x 210: 0.5 m loading-dock edge (no ramp)
        push_box(&mut v, &mut t, Vec3::new(206.0, 0.0, 20.0), Vec3::new(214.0, 0.5, 40.0));
        // I x 240: thin 0.12 m pallet-like slab, 1.2 m long
        push_box(&mut v, &mut t, Vec3::new(237.0, 0.0, 20.0), Vec3::new(243.0, 0.12, 21.2));
        let mut w = sr_physics::PhysicsWorld::new();
        w.insert_static("course", sr_physics::StaticShape::build(&v, &t).expect("course"));
        // obstacles: D x 90 parked traffic car (car shape), E x 120 pallet box, F x 150 dumpster box
        let cb = sr_physics::ChassisBox::from_car(&other.car);
        let lo_y = (other.car.bbox_min.y + 0.25).min(cb.center.y - cb.half.y);
        let hi_y = cb.center.y + cb.half.y;
        let rest = -other.car.wheels.iter().map(|wh| wh.position.y - wh.radius).fold(f32::MAX, f32::min);
        let oc = Vec3::new(90.0 + cb.center.x, rest + (lo_y + hi_y) * 0.5, 25.0 + cb.center.z);
        let oh = Vec3::new(cb.half.x, (hi_y - lo_y) * 0.5, cb.half.z);
        let obs = |rot: Quat| {
            vec![
                sr_physics::ObstacleBox { id: 1, center: oc, rotation: rot, half: oh, velocity: Vec3::ZERO, mass: 1500.0 },
                sr_physics::ObstacleBox { id: crate::props_dyn::ID_BASE + 1, center: Vec3::new(120.0, 0.08, 25.0), rotation: Quat::IDENTITY, half: Vec3::new(0.6, 0.08, 0.5), velocity: Vec3::ZERO, mass: 30.0 },
                sr_physics::ObstacleBox { id: crate::props_dyn::ID_BASE + 2, center: Vec3::new(150.0, 0.7, 25.0), rotation: Quat::IDENTITY, half: Vec3::new(1.0, 0.7, 0.9), velocity: Vec3::ZERO, mass: 999.0 },
            ]
        };
        if let Some(s) = sr_physics::CarShape55::from_car(&other.car, lo_y, Vec3::new(cb.center.x, (lo_y + hi_y) * 0.5, cb.center.z)) {
            w.set_obstacle_shape55(1, &s); // same as traffic.rs: the traffic car collider follows its body
        }
        w.set_obstacles(&obs(Quat::IDENTITY));
        w.sync();
        let dt = 1.0 / 60.0;
        let (mut n, mut bad) = (0usize, 0usize);
        let mut per: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
        for (name, fx) in [("ramp11", 0.0f32), ("stairs", 30.0), ("curb35", 60.0), ("car", 90.0), ("pallet", 120.0), ("dumpster", 150.0), ("ramp30", 180.0), ("dock50", 210.0), ("slab12", 240.0)] {
            for side in [-1.2f32, 0.0, 1.2] {
                for yaw_deg in [-30.0f32, 0.0, 30.0] {
                    for target in [8.0f32, 15.0, 22.0, 30.0] {
                        for car_rot in [0.0f32, 90.0] {
                            if name != "car" && car_rot != 0.0 {
                                continue;
                            }
                            w.set_obstacles(&obs(Quat::from_rotation_y(car_rot.to_radians())));
                            n += 1;
                            let yaw = yaw_deg.to_radians();
                            // start so the car reaches the feature (z 20..25) after a run-up of ~ 18 m along its heading
                            let aim = Vec3::new(fx + side, 0.0, 22.0);
                            let dirv = Vec3::new(yaw.sin(), 0.0, yaw.cos());
                            let start = aim - dirv * 24.0;
                            let id = w.spawn_vehicle(&d.car, &d.params, start + Vec3::Y * 0.3, yaw);
                            let mut hist: std::collections::VecDeque<String> = Default::default();
                            let (mut sunk, mut fell, mut printed) = (0usize, false, false);
                            let (mut max_up, mut min_upy) = (0.0f32, 1.0f32);
                            for f in 0..(6.0 / dt) as usize {
                                let sp = w.vehicle(id).unwrap().sim.forward_speed();
                                w.set_controls(id, Controls { throttle: if sp < target { 1.0 } else { 0.0 }, ..Default::default() });
                                w.step_vehicles(dt);
                                let vv = w.vehicle(id).unwrap();
                                let s = &vv.sim;
                                let c = s.position + s.rotation * vv.chassis.center;
                                let wb = s.wheels.iter().map(|wh| (s.position + s.rotation * (wh.mount + Vec3::Y * (wh.axle.spring_length.max(0.05) * 0.5 - wh.radius))).y).fold(f32::MAX, f32::min);
                                let top = w.raycast_static(c + Vec3::Y * 1.6, Vec3::NEG_Y, 6.0);
                                max_up = max_up.max(c.y);
                                min_upy = min_upy.min(s.up().y);
                                let is_sunk = top.as_ref().is_some_and(|h| h.normal.y.abs() > 0.7 && wb < h.point.y - 0.35 && c.y < h.point.y + 0.2);
                                let line = format!(
                                    "  t {:.2} pos ({:.2},{:.3},{:.2}) c.y {:.3} wb {:.3} gy {} v ({:.1},{:.1},{:.1}) up.y {:.2} pitch {:.0} contacts {} g37 {:?} imp {:?}",
                                    f as f32 * dt, s.position.x, s.position.y, s.position.z, c.y, wb, top.as_ref().map_or("-".into(), |h| format!("{:.3}", h.point.y)), s.velocity.x, s.velocity.y, s.velocity.z, s.up().y,
                                    s.forward().y.asin().to_degrees(), s.wheels.iter().filter(|wh| wh.contact).count(),
                                    s.wheels.iter().map(|wh| wh.ground37.map(|g| (g * 100.0).round() / 100.0)).collect::<Vec<_>>(),
                                    vv.impacts.iter().map(|i| (format!("{:.1}", i.speed), format!("{:.2?}", i.normal))).collect::<Vec<_>>()
                                );
                                hist.push_back(line.clone());
                                if hist.len() > 45 {
                                    hist.pop_front();
                                }
                                if is_sunk {
                                    sunk += 1;
                                }
                                if c.y < -0.3 {
                                    fell = true;
                                }
                                if (is_sunk && sunk == 6 || fell) && !printed {
                                    printed = true;
                                    println!("fall153c EVENT {name} side {side} yaw {yaw_deg} target {target} car_rot {car_rot}: sunk {sunk} fell {fell}");
                                    for (k, h) in hist.iter().enumerate() {
                                        if k % 3 == 0 || k + 3 > hist.len() {
                                            println!("{h}");
                                        }
                                    }
                                }
                            }
                            let e = per.entry(name.to_string()).or_default();
                            e.0 += 1;
                            if sunk >= 6 || fell {
                                e.1 += 1;
                                bad += 1;
                            }
                            let vv = w.vehicle(id).unwrap();
                            println!("fall153c {name} side {side} yaw {yaw_deg} target {target} car_rot {car_rot}: end ({:.1},{:.2},{:.1}) max c.y {max_up:.2} min up.y {min_upy:.2} sunk {sunk} fell {fell}", vv.sim.position.x, vv.sim.position.y, vv.sim.position.z);
                            w.remove_vehicle(id);
                        }
                    }
                }
            }
        }
        println!("fall153c SUMMARY car {car_name}: {n} runs, bad {bad}, per feature {per:?}");
    }
}

