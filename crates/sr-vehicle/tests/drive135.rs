// SPDX-License-Identifier: Apache-2.0
//! drive135 (#64): handling values + feel metrics for 3 common SR1 traffic cars (sedan standard08, muscle01, suv04),
//! player model (handling53 on). Run twice: STILWATER_DRIVE135=0 (old) and default (new).
//! Prints the resolved HandlingParams, 0-100 km/h, top speed (60 s), 100-0 brake, and a 90 deg turn entered at 50 km/h
//! (speed held by a throttle/brake controller, steer ramped at the retail wheel rate): time to 90 deg, radius, peak yaw
//! rate, peak body slip, peak roll, heading overshoot 1 s after the wheel is centred at 90 deg. Trace CSV per car.
//! cargo test --release -p sr-vehicle --test drive135 -- --nocapture
use std::sync::Arc;
use glam::{Quat, Vec3};
use sr_formats::vpp::PackSet;
use sr_tables::TableSet;
use sr_vehicle::sim::{Controls, FlatGround, VehicleSim};
use sr_vehicle::{Car, HandlingParams};

const DT: f32 = 1.0 / 60.0;

fn car(packs: &PackSet, ts: &TableSet, name: &str) -> Option<VehicleSim> {
    let c = Car::from_file(name, &packs.read(&format!("{name}.car_xbox2")).ok()?).ok()?;
    let params = HandlingParams::get(ts, name).ok()?;
    let low = c.wheels.iter().map(|w| w.position.y - w.radius).fold(f32::MAX, f32::min);
    let mut s = VehicleSim::new(&c, &params, Vec3::new(0.0, -low + 0.05, 0.0));
    s.tuning.handling53 = true;
    let g = FlatGround { height: 0.0 };
    for _ in 0..90 { s.step(DT, Controls { brake: 1.0, ..Default::default() }, &g); }
    Some(s)
}

fn heading(s: &VehicleSim) -> f32 { let f = s.forward(); f.x.atan2(f.z).to_degrees() }
fn roll(s: &VehicleSim) -> f32 { let r = s.rotation * Vec3::X; r.y.asin().to_degrees() }

/// Hold `target` m/s with throttle/brake.
fn hold(s: &VehicleSim, target: f32) -> (f32, f32) {
    let e = target - s.forward_speed();
    if e > 0.0 { ((e * 0.8).min(1.0), 0.0) } else { (0.0, (-e * 0.5).min(1.0)) }
}

fn run(packs: &PackSet, ts: &TableSet, name: &str, tag: &str, steer_full: f32) {
    let Some(mut s) = car(packs, ts, name) else { println!("D135 {name}: no car"); return };
    let g = FlatGround { height: 0.0 };
    // straight line: 0-100, top speed after 60 s
    let (mut t, mut t100, mut t95) = (0.0f32, -1.0f32, -1.0f32);
    let cap = s.params.max_speed * 0.44704 * 3.6;
    let mut vmax = 0.0f32;
    while t < 60.0 {
        s.step(DT, Controls { throttle: 1.0, ..Default::default() }, &g);
        t += DT;
        let v = s.forward_speed() * 3.6;
        vmax = vmax.max(v);
        if t100 < 0.0 && v >= 100.0 { t100 = t; }
        if t95 < 0.0 && v >= 0.95 * cap { t95 = t; }
    }
    // brake 100 -> 0 (from whatever speed >= 100)
    let mut s2 = car(packs, ts, name).unwrap();
    let mut bt = 0.0f32;
    while s2.forward_speed() * 3.6 < 100.0 && bt < 30.0 { s2.step(DT, Controls { throttle: 1.0, ..Default::default() }, &g); bt += DT; }
    let p0 = s2.position;
    let (mut tb, mut db) = (0.0f32, 0.0f32);
    while s2.forward_speed() > 0.3 && tb < 15.0 { s2.step(DT, Controls { brake: 1.0, ..Default::default() }, &g); tb += DT; db = (s2.position - p0).length(); }
    // 90 deg turn entered at 50 km/h
    let mut c = car(packs, ts, name).unwrap();
    let target = 50.0 / 3.6;
    let mut tt = 0.0f32;
    while (c.forward_speed() - target).abs() > 0.2 || tt < 6.0 {
        let (th, br) = hold(&c, target);
        c.step(DT, Controls { throttle: th, brake: br, ..Default::default() }, &g);
        tt += DT;
        if tt > 30.0 { break; }
    }
    let h0 = heading(&c);
    let p_in = c.position;
    let v_in = c.forward_speed() * 3.6;
    let (mut st, mut t90, mut pk_yaw, mut pk_slip, mut pk_roll, mut v90) = (0.0f32, -1.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut p90 = p_in;
    let mut ts_ = 0.0f32;
    let mut trace = String::from("t,x,z,heading,kmh,yawrate,slip,roll,steer\n");
    let mut h_rel = 0.0f32;
    let mut after = -1.0f32;
    let mut h_after_max = 0.0f32;
    while ts_ < 12.0 {
        let want = if t90 < 0.0 { steer_full } else { 0.0 };
        st += (want - st).clamp(-2.0 * DT, 2.0 * DT); /* full lock in 0.5 s (GUESSED, ~keyboard + retail wheel rate) */
        let (th, br) = hold(&c, target);
        c.step(DT, Controls { throttle: th, brake: br, steer: st, ..Default::default() }, &g);
        ts_ += DT;
        let mut d = heading(&c) - h0;
        while d > 180.0 { d -= 360.0; }
        while d < -180.0 { d += 360.0; }
        h_rel = d.abs();
        let yaw = c.angular_velocity.y.to_degrees().abs();
        let vel = c.velocity;
        let slip = if vel.length() > 1.0 { let f = c.forward(); (vel.normalize().dot(f).clamp(-1.0, 1.0)).acos().to_degrees() } else { 0.0 };
        if t90 < 0.0 { pk_yaw = pk_yaw.max(yaw); pk_slip = pk_slip.max(slip); pk_roll = pk_roll.max(roll(&c).abs()); }
        if t90 < 0.0 && h_rel >= 90.0 { t90 = ts_; p90 = c.position; v90 = c.forward_speed() * 3.6; after = 0.0; }
        if after >= 0.0 { after += DT; if after <= 1.5 { h_after_max = h_after_max.max(h_rel); } }
        trace += &format!("{:.3},{:.2},{:.2},{:.1},{:.1},{:.1},{:.1},{:.2},{:.2}\n", ts_, c.position.x - p_in.x, c.position.z - p_in.z, d, c.forward_speed() * 3.6, yaw, slip, roll(&c), st);
        if after > 3.0 { break; }
    }
    let _ = h_rel;
    // radius from entry -> 90 deg point (quarter circle: both legs ~R)
    let dv = p90 - p_in;
    let r = (dv.x.abs() + dv.z.abs()) * 0.5;
    let p = &s.params;
    println!("D135 {tag} {name} steer {steer_full:.2}: 0-100 {t100:.2} s | top {vmax:.1} km/h (cap {cap:.1}, 95% at {t95:.1} s) | 100-0 {tb:.2} s {db:.1} m | turn in {v_in:.1} km/h: 90deg in {t90:.2} s R {r:.1} m exit {v90:.1} km/h peak yaw {pk_yaw:.1} deg/s slip {pk_slip:.1} roll {pk_roll:.2} overshoot {:.1} deg | m {:.0} I {:.0?} TF r{:.2} p{:.2} y{:.2} UI r{:.2} p{:.2} y{:.2}",
        (h_after_max - 90.0).max(0.0), p.mass, c.inertia, p.roll_torque_factor, p.pitch_torque_factor, p.yaw_torque_factor, p.roll_unit_inertia, p.pitch_unit_inertia, p.yaw_unit_inertia);
    if let Ok(dir) = std::env::var("D135_TRACE_DIR") { let _ = std::fs::write(format!("{dir}/{tag}_{name}_{:.0}.csv", steer_full * 100.0), trace); }
    let _ = Quat::IDENTITY;
}

#[test]
fn drive135() {
    let Some(dir) = std::env::var("SR1_PACKFILES").ok() else { eprintln!("SR1_PACKFILES not set"); return };
    let Ok(packs) = PackSet::open_dir(dir) else { return };
    let packs = Arc::new(packs);
    let ts = TableSet::from_packset(packs.clone());
    let tag = if sr_vehicle::sim::drive135_on() { "NEW" } else { "OLD" };
    for name in ["car_4dr_standard08", "car_2dr_muscle01", "suv_4dr_04"] {
        if let Ok(p) = HandlingParams::get(&ts, name) {
            println!("D135 params {name}: group {} mass {} maxspd {} torque {} opt {} max {} diff {} up {} comY {} comZ {} TF r{} p{} y{} UI r{} p{} y{} xsteer {} visc {} steer {} mss {} wheel {} xg {} lift {} drag {} spin {} ai_brk {:?} ai_rad {:?} axles {:?}",
                p.group, p.mass, p.max_speed, p.engine.torque, p.engine.opt_rpm, p.engine.max_rpm, p.transmission.diff_ratio, p.transmission.upshift_rpm,
                p.center_of_mass_y, p.center_of_mass_z, p.roll_torque_factor, p.pitch_torque_factor, p.yaw_torque_factor, p.roll_unit_inertia, p.pitch_unit_inertia, p.yaw_unit_inertia,
                p.extra_steering_torque, p.viscosity_friction, p.steering.max_angle, p.steering.max_speed_steering, p.steering.wheel_max_speed, p.extra_gravity, p.lift_coefficient, p.drag_coefficient,
                p.normal_spin_damping, p.ai_max_braking_decel, p.ai_max_radial_accel,
                p.axles.iter().map(|a| (a.friction, a.max_friction, a.braking_torque, a.engine_torque, a.steers)).collect::<Vec<_>>());
        }
        run(&packs, &ts, name, tag, 1.0);
        run(&packs, &ts, name, tag, 0.5);
    }
}
