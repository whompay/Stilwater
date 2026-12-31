// SPDX-License-Identifier: Apache-2.0
//! drive178 (#64 / #122): HANDL178 old (mask 0) vs new (all) on every drivable SR1 car, flat ground and slopes, plus the retail
//! handbrake / drift / burnout rules. cargo test --release -p sr-vehicle --test drive178 -- --ignored --nocapture
use glam::{Quat, Vec3};
use sr_formats::vpp::PackSet;
use sr_tables::TableSet;
use sr_vehicle::sim::{Controls, FlatGround, Ground, RayHit, VehicleSim};
use sr_vehicle::{Car, HandlingParams};
use std::sync::Arc;

const DT: f32 = 1.0 / 60.0;
struct Slope(f32); // rises along +Z, degrees
impl Ground for Slope {
    fn raycast(&self, o: Vec3, d: Vec3, max: f32) -> Option<RayHit> {
        let a = self.0.to_radians();
        let n = Vec3::new(0.0, a.cos(), -a.sin());
        let den = d.dot(n);
        if den >= -1e-6 { return None; }
        let t = -o.dot(n) / den;
        (t >= 0.0 && t <= max).then_some(RayHit { distance: t, normal: n })
    }
}
struct Rig { car: Car, p: HandlingParams }
fn rig(packs: &PackSet, all: &[HandlingParams], name: &str) -> Option<Rig> {
    let car = Car::from_file(name, &packs.read(&format!("{name}.car_xbox2")).ok()?).ok()?;
    let p = all.iter().find(|h| h.name.eq_ignore_ascii_case(name))?.clone();
    (!car.wheels.is_empty()).then_some(Rig { car, p })
}
impl Rig {
    fn sim(&self, mask: u8, g: &dyn Ground, deg: f32) -> VehicleSim {
        let low = self.car.wheels.iter().map(|w| w.position.y - w.radius).fold(f32::MAX, f32::min);
        let mut s = VehicleSim::new(&self.car, &self.p, Vec3::new(0.0, -low + 0.05, 0.0));
        s.rotation = Quat::from_rotation_x(-deg.to_radians());
        s.tuning.handling53 = true;
        s.tuning.handl178 = mask;
        for _ in 0..90 { s.step(DT, Controls { brake: 1.0, ..Default::default() }, g); }
        s
    }
}
fn kmh(s: &VehicleSim) -> f32 { s.forward_speed() * 3.6 }

/// (0-100 s, top, 100-0 s, 100-0 m)
fn line(r: &Rig, m: u8) -> [f32; 4] {
    let g = FlatGround { height: 0.0 };
    let mut s = r.sim(m, &g, 0.0);
    let (mut t, mut t100, mut top) = (0.0, f32::NAN, 0.0f32);
    while t < 40.0 { s.step(DT, Controls { throttle: 1.0, ..Default::default() }, &g); t += DT; if t100.is_nan() && kmh(&s) >= 100.0 { t100 = t; } top = top.max(kmh(&s)); }
    let v = s.forward_speed().min(100.0 / 3.6);
    s.velocity = s.forward() * v;
    let (p0, mut b) = (s.position, 0.0);
    while s.forward_speed() > 0.3 && b < 15.0 { s.step(DT, Controls { brake: 1.0, ..Default::default() }, &g); b += DT; }
    [t100, top, b, (s.position - p0).length()]
}
/// highest cornering acceleration (yaw rate x speed, 0.5 s mean) with full steer from 60 / 90 % of the top speed
fn radial(r: &Rig, m: u8) -> f32 {
    let g = FlatGround { height: 0.0 };
    let mut best = 0.0f32;
    for f in [0.45, 0.6, 0.9] {
        let mut s = r.sim(m, &g, 0.0);
        s.velocity = s.forward() * r.p.max_speed * 0.44704 * f;
        let mut st = 0.0f32;
        let mut win = std::collections::VecDeque::new();
        for i in 0..240 {
            st = (st + 2.0 * DT).min(1.0);
            let v0 = s.velocity;
            s.step(DT, Controls { throttle: 0.5, steer: st, ..Default::default() }, &g);
            let dv = (s.velocity - v0) / DT;
            let dir = s.velocity.with_y(0.0).normalize_or_zero();
            let lat = (dv - dir * dv.dot(dir)).with_y(0.0).length();
            win.push_back(lat); if win.len() > 30 { win.pop_front(); }
            if i > 30 && s.up().y > 0.8 { best = best.max(win.iter().sum::<f32>() / win.len() as f32); }
        }
    }
    best
}
/// 90 deg turn at 50 km/h, full steer: (s, radius, slip deg)
fn turn(r: &Rig, m: u8) -> [f32; 3] {
    let g = FlatGround { height: 0.0 };
    let mut s = r.sim(m, &g, 0.0);
    let v = 50.0 / 3.6;
    s.velocity = s.forward() * v;
    let (p0, mut st, mut t, mut a, mut slip) = (s.position, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
    while a.abs() < 90.0 && t < 8.0 {
        st = (st + 2.0 * DT).min(1.0);
        let e = v - s.forward_speed();
        s.step(DT, Controls { throttle: (e * 0.8).clamp(0.0, 1.0), brake: (-e * 0.5).clamp(0.0, 1.0), steer: st, handbrake: false }, &g);
        a += s.angular_velocity.y.to_degrees() * DT; t += DT;
        slip = slip.max(s.velocity.normalize_or_zero().dot(s.forward()).clamp(-1.0, 1.0).acos().to_degrees());
    }
    let d = s.position - p0;
    [t, (d.x.abs() + d.z.abs()) * 0.5, slip]
}
/// handbrake turn from 80 km/h: 1 s handbrake + full steer + throttle, then 2 s throttle: (heading after 1 s, heading after 3 s, speed after 1 s, after 3 s, max slip, up.y min)
fn ebrake(r: &Rig, m: u8, throttle: f32) -> [f32; 6] {
    let g = FlatGround { height: 0.0 };
    let mut s = r.sim(m, &g, 0.0);
    s.velocity = s.forward() * 80.0 / 3.6;
    let (mut a, mut o) = (0.0f32, [0.0f32; 6]); o[5] = 1.0;
    for i in 0..180 {
        let hb = i < 60;
        s.step(DT, Controls { throttle, steer: if i < 90 { 1.0 } else { 0.0 }, handbrake: hb, brake: 0.0 }, &g);
        a += s.angular_velocity.y.to_degrees() * DT;
        o[4] = o[4].max(s.velocity.normalize_or_zero().dot(s.forward()).clamp(-1.0, 1.0).acos().to_degrees());
        o[5] = o[5].min(s.up().y);
        if i == 59 { o[0] = a; o[2] = s.velocity.length() * 3.6; }
    }
    o[1] = a; o[3] = s.velocity.length() * 3.6;
    o
}
fn climb(r: &Rig, m: u8, deg: f32) -> f32 {
    let g = Slope(deg);
    let mut s = r.sim(m, &g, deg);
    s.velocity = Vec3::ZERO;
    for _ in 0..600 { s.step(DT, Controls { throttle: 1.0, ..Default::default() }, &g); }
    kmh(&s)
}

#[test]
#[ignore = "drive178 s178: written, never run; run with --ignored before HANDL178 is switched on"]
fn drive178() {
    let Some(dir) = std::env::var("SR1_PACKFILES").ok() else { return };
    let Ok(packs) = PackSet::open_dir(dir) else { return };
    let packs = Arc::new(packs);
    let ts = TableSet::from_packset(packs.clone());
    let all = HandlingParams::all(&ts).unwrap();
    let names = ["car_4dr_standard08", "car_2dr_muscle01", "car_2dr_sports05", "car_2dr_compact03", "suv_4dr_04", "truck_2dr_pickup02", "car_4dr_police01", "car_4dr_lowrider01", "truck_2dr_mover01", "car_2dr_exoticsports02", "minivan_4dr_02"];
    for n in names {
        let Some(r) = rig(&packs, &all, n) else { println!("D178 {n}: no car"); continue };
        println!("D178 {n}: cap {:.0} km/h clutch {:.2} fr {:?} max {:?} visc {} spin {} cons {} drift {} burn {} aiR {:?} aiB {:?}", r.p.max_speed * 0.44704 * 3.6, r.p.transmission.clutch_delay,
            r.p.axles.iter().map(|a| a.friction).collect::<Vec<_>>(), r.p.axles.iter().map(|a| a.max_friction).collect::<Vec<_>>(), r.p.viscosity_friction, r.p.normal_spin_damping, r.p.drifting_conserve_speed,
            r.p.drifting_possible, r.p.burnout_possible, r.p.ai_max_radial_accel, r.p.ai_max_braking_decel);
        for (tag, m) in [("OLD", 0u8), ("TRANS", 1), ("+SPIN", 3), ("+TYRE", 7), ("NEW", 15)] {
            let (l, t) = (line(&r, m), turn(&r, m));
            let e = ebrake(&r, m, 1.0);
            let e0 = ebrake(&r, m, 0.0);
            println!("D178   {tag:5} 0-100 {:.2} s top {:.0} brake {:.2} s {:.1} m | radial {:.1} | 90deg@50 {:.2} s R {:.1} slip {:.0} | ebrake+gas 80: turn {:.0}/{:.0} deg {:.0}/{:.0} km/h slip {:.0} up {:.2} | ebrake: turn {:.0}/{:.0} {:.0}/{:.0} km/h slip {:.0} | climb 10s 10deg {:.0} 15deg {:.0} 20deg {:.0} 25deg {:.0}",
                l[0], l[1], l[2], l[3], radial(&r, m), t[0], t[1], t[2], e[0], e[1], e[2], e[3], e[4], e[5], e0[0], e0[1], e0[2], e0[3], e0[4], climb(&r, m, 10.0), climb(&r, m, 15.0), climb(&r, m, 20.0), climb(&r, m, 25.0));
        }
    }
    // every car: our cornering / braking against the retail AI_Max_Radial_Accel / AI_Max_Braking_Decel
    let mut st = [[0.0f32; 4]; 2];
    let mut n = 0.0f32;
    for p in &all {
        let (Some(ra), Some(ba)) = (p.ai_max_radial_accel, p.ai_max_braking_decel) else { continue };
        if ["trailer", "eltrain", "heli"].iter().any(|k| p.name.to_ascii_lowercase().contains(k)) || ra < 5.0 { continue; }
        let Some(r) = rig(&packs, &all, &p.name) else { continue };
        n += 1.0;
        let mut l = format!("D178 ai {:24} radial retail {ra:.1}", p.name);
        for (k, m) in [0u8, 15].into_iter().enumerate() {
            let a = radial(&r, m);
            let b = line(&r, m);
            let v = (100.0f32 / 3.6).min(b[1] / 3.6);
            let dec = v / b[2].max(0.1);
            l += &format!(" | {} {a:.1} brake {dec:.1} (retail {ba:.1}) 0-100 {:.2}", ["old", "new"][k], b[0]);
            let (e1, e2) = (a / ra, dec / ba);
            st[k][0] += e1; st[k][1] += (e1 - 1.0).abs(); st[k][2] += e2; st[k][3] += (e2 - 1.0).abs();
        }
        println!("{l}");
    }
    for k in 0..2 { println!("D178 AI SUMMARY {} cars {n}: radial ours/retail mean {:.2} mean abs err {:.2} | braking mean {:.2} err {:.2}", ["OLD", "NEW"][k], st[k][0] / n, st[k][1] / n, st[k][2] / n, st[k][3] / n); }
}

/// The retail burnout / launch / donut / clutch rules on a car that allows them.
#[test]
#[ignore = "drive178 s178: written, never run; run with --ignored before HANDL178 is switched on"]
fn burnout178() {
    let Some(dir) = std::env::var("SR1_PACKFILES").ok() else { return };
    let Ok(packs) = PackSet::open_dir(dir) else { return };
    let packs = Arc::new(packs);
    let ts = TableSet::from_packset(packs.clone());
    let all = HandlingParams::all(&ts).unwrap();
    let g = FlatGround { height: 0.0 };
    for n in ["car_2dr_muscle01", "car_2dr_sports05"] {
        let Some(r) = rig(&packs, &all, n) else { continue };
        for (hold, steer) in [(1.0f32, 0.0f32), (3.5, 0.0), (6.0, 1.0)] {
            let mut s = r.sim(15, &g, 0.0);
            let (mut t, mut a, mut wmax, mut vmax) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            while t < hold { s.step(DT, Controls { throttle: 1.0, steer, handbrake: true, brake: 0.0 }, &g); t += DT; a += s.angular_velocity.y.to_degrees() * DT; wmax = wmax.max(s.angular_velocity.y.to_degrees()); vmax = vmax.max(s.velocity.length()); }
            assert!(s.st178.burn, "{n}: burnout runs");
            let before = s.velocity.length();
            s.step(DT, Controls { throttle: 1.0, ..Default::default() }, &g);
            println!("D178 burnout {n} hold {hold} steer {steer}: turned {a:.0} deg (max {wmax:.0} deg/s), max {vmax:.1} m/s, before release {before:.1} -> {:.1} m/s, launches {}", s.velocity.length(), s.st178.launches);
            assert_eq!(s.st178.launches, (hold >= 3.0) as u32);
        }
        let mut s = r.sim(15, &g, 0.0); // rolling at 30 km/h: handbrake, no burnout
        s.velocity = s.forward() * 30.0 / 3.6;
        s.step(DT, Controls { throttle: 1.0, handbrake: true, ..Default::default() }, &g);
        assert!(!s.st178.burn);
    }
    let Some(r) = rig(&packs, &all, "car_4dr_standard08") else { return };
    let mut s = r.sim(15, &g, 0.0);
    s.step(DT, Controls { throttle: 1.0, handbrake: true, ..Default::default() }, &g);
    assert!(!s.st178.burn, "Burnout_Possible No");
}
