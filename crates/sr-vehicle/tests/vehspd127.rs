// SPDX-License-Identifier: Apache-2.0
//! drive127 (#122): straight-line acceleration + hill climb harness for the player car (handling53 on) and the SR2 bikes.
//! Flat: 0-60 / 0-100 km/h, speed after 10 / 20 s. Slopes 4..15 deg (7..27 % grade): speed after 10 / 25 s from rest.
//! Variants isolate the force terms (engine resistance under throttle, rolling resistance, efficiency).
//! Run: cargo test --release -p sr-vehicle --test vehspd127 -- --nocapture
use std::sync::Arc;
use glam::{Quat, Vec3};
use sr_formats::vpp::PackSet;
use sr_tables::TableSet;
use sr_vehicle::bike::{BikeControls, BikeParams, BikeSim};
use sr_vehicle::sim::{Controls, Ground, RayHit, VehicleSim};
use sr_vehicle::{Car, HandlingParams};

const DT: f32 = 1.0 / 60.0;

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

fn car(packs: &PackSet, ts: &TableSet, name: &str, deg: f32, tweak: &dyn Fn(&mut VehicleSim)) -> Option<VehicleSim> {
    let c = Car::from_file(name, &packs.read(&format!("{name}.car_xbox2")).ok()?).ok()?;
    let params = HandlingParams::get(ts, name).ok()?;
    let low = c.wheels.iter().map(|w| w.position.y - w.radius).fold(f32::MAX, f32::min);
    let mut s = VehicleSim::new(&c, &params, Vec3::new(0.0, -low + 0.05, 0.0));
    s.tuning.handling53 = true;
    tweak(&mut s);
    s.rotation = Quat::from_rotation_x(-deg.to_radians());
    let g = Slope::new(deg);
    for _ in 0..90 { s.step(DT, Controls { brake: 1.0, ..Default::default() }, &g); }
    Some(s)
}

fn car_line(packs: &PackSet, ts: &TableSet, name: &str, label: &str, tweak: &dyn Fn(&mut VehicleSim)) {
    let Some(mut s) = car(packs, ts, name, 0.0, tweak) else { println!("{name}: no car"); return };
    let g = Slope::new(0.0);
    let (mut t, mut t60, mut t100, mut v10, mut v20) = (0.0f32, -1.0f32, -1.0f32, 0.0, 0.0);
    let mut shifts = String::new();
    let mut gear = s.gear;
    while t < 20.0 {
        s.step(DT, Controls { throttle: 1.0, ..Default::default() }, &g);
        t += DT;
        let v = s.forward_speed() * 3.6;
        if t60 < 0.0 && v >= 60.0 { t60 = t; }
        if t100 < 0.0 && v >= 100.0 { t100 = t; }
        if s.gear != gear { shifts += &format!(" {}->{}@{:.0}", gear, s.gear, v); gear = s.gear; }
        if (t - 10.0).abs() < DT * 0.5 { v10 = v; }
        v20 = v;
    }
    let p = &s.params;
    println!("VS127 {label} {name}: m {:.0} T {:.0} gears {:?} diff {:.2} r {:.3} up {:.0} | 0-60 {t60:.1} s 0-100 {t100:.1} s | v10 {v10:.0} v20 {v20:.0} km/h (cap {:.0}) | shifts{shifts}",
        p.mass, p.engine.torque, p.transmission.gear_ratios, p.transmission.diff_ratio, s.wheels[0].radius, p.transmission.upshift_rpm, p.max_speed * 0.44704 * 3.6);
    let mut hl = String::new();
    for deg in [4.0f32, 6.0, 8.0, 10.0, 12.0, 15.0] {
        let Some(mut s) = car(packs, ts, name, deg, tweak) else { return };
        let g = Slope::new(deg);
        let (mut t, mut v10, mut v25, mut t60) = (0.0f32, 0.0, 0.0, -1.0f32);
        while t < 25.0 {
            s.step(DT, Controls { throttle: 1.0, ..Default::default() }, &g);
            t += DT;
            let v = s.forward_speed() * 3.6;
            if t60 < 0.0 && v >= 60.0 { t60 = t; }
            if (t - 10.0).abs() < DT * 0.5 { v10 = v; }
            v25 = v;
        }
        hl += &format!(" | {deg:.0}deg({:.0}%) v10 {v10:.0} v25 {v25:.0} g{} 0-60 {t60:.1}", deg.to_radians().tan() * 100.0, s.gear);
    }
    println!("VS127 {label} {name} hills:{hl}");
}

fn bike_line(p: &BikeParams, label: &str) {
    let mut out = format!("VS127 {label} {}: m {:.0} accel {:.2} top {:.0} km/h drag {:.3} |", p.name, p.mass, p.accel, p.max_speed * 3.6, p.drag);
    for deg in [0.0f32, 4.0, 8.0, 12.0, 15.0] {
        let g = Slope::new(deg);
        let mut b = BikeSim::new(p.clone(), Vec3::new(0.0, 0.0, 0.0), 0.0);
        b.mount();
        for _ in 0..30 { b.step(DT, BikeControls::default(), &g); }
        let (mut t, mut t60, mut t100, mut v10, mut v25) = (0.0f32, -1.0f32, -1.0f32, 0.0, 0.0);
        while t < 25.0 {
            b.step(DT, BikeControls { throttle: 1.0, brake: 0.0, steer: 0.0 }, &g);
            t += DT;
            let v = b.speed * 3.6;
            if t60 < 0.0 && v >= 60.0 { t60 = t; }
            if t100 < 0.0 && v >= 100.0 { t100 = t; }
            if (t - 10.0).abs() < DT * 0.5 { v10 = v; }
            v25 = v;
        }
        out += &format!(" {deg:.0}deg: 0-60 {t60:.1} 0-100 {t100:.1} v10 {v10:.0} v25 {v25:.0} pitch {:.1} |", b.pitch.to_degrees());
    }
    println!("{out}");
}

#[test]
fn vehspd127() {
    let Some(dir) = std::env::var("SR1_PACKFILES").ok() else { eprintln!("SR1_PACKFILES not set"); return };
    let Ok(packs) = PackSet::open_dir(dir) else { return };
    let packs = Arc::new(packs);
    let ts = TableSet::from_packset(packs.clone());
    for name in ["car_4dr_lowrider01", "car_2dr_sports05", "car_4dr_standard08", "car_2dr_muscle03"] {
        car_line(&packs, &ts, name, "CUR", &|_| {});
        car_line(&packs, &ts, name, "NORES", &|s| { s.params.engine.min_rpm_resistance = 0.0; s.params.engine.opt_rpm_resistance = 0.0; s.params.engine.max_rpm_resistance = 0.0; });
        car_line(&packs, &ts, name, "NOROLL", &|s| s.tuning.rolling_resistance = 0.0);
        car_line(&packs, &ts, name, "EFF1", &|s| s.tuning.drivetrain_efficiency = 1.0);
        let e = HandlingParams::get(&ts, name).map(|p| p.engine).ok();
        println!("VS127 engine {name}: {e:?}");
    }
    if let Some(t) = sr_formats::sr2_tables::Sr2Tables::load_default() {
        for v in t.vehicles.iter().filter(|v| v.is_bike()) {
            let h = &v.handling;
            println!("VS127 sr2 {}: mass {:?} max_speed {:?} torque {:?} gears {:?} diff {:?} visc {:?}", v.name, h.mass, h.max_speed, h.torque, h.gear_ratios, h.diff_gear_ratio, h.viscosity_friction);
            bike_line(&BikeParams::from_sr2(v), "BIKE");
        }
    } else {
        println!("VS127 no SR2 tables");
    }
}
