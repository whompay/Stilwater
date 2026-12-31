// SPDX-License-Identifier: Apache-2.0
//! drive53: handling harness (keyboard driver, flat plane): 0-60 mph, 0-100 km/h, top speed, braking decel
//! (vs the retail AI_Max_Braking_Decel), skidpad at 10..35 m/s (yaw rate, radius, lateral accel vs retail
//! AI_Max_Radial_Accel, body slip, front/rear slip angles, roll), step-steer response, release, lane change.
//! Run: cargo test --release -p sr-vehicle --test drive53 -- --nocapture

use std::sync::Arc;

use glam::Vec3;
use sr_formats::vpp::PackSet;
use sr_tables::TableSet;
use sr_vehicle::handling::SteeringParams;
use sr_vehicle::sim::{Controls, FlatGround, VehicleSim};
use sr_vehicle::{Car, HandlingParams};

const DT: f32 = 1.0 / 60.0;

/// Copy of stilwater drive.rs steer35_step (keyboard steering wheel with the retail rates).
fn steer35(cur: f32, target: f32, dt: f32, st: &SteeringParams) -> f32 {
    let lock = st.max_angle.max(1.0);
    let returning = target == 0.0 || target * cur < 0.0 || target.abs() < cur.abs();
    let (rate, damp) = if returning { (st.wheel_max_return_speed, st.wheel_return_damp_angle) } else { (st.wheel_max_speed, st.wheel_damp_angle) };
    let (rate, damp) = (rate.max(30.0), damp.max(0.5));
    let err = (target - cur) * lock;
    let mut step = rate * dt;
    if err.abs() <= damp {
        step = step.min(err.abs() * (1.0 - (-dt * rate / damp).exp()));
    }
    cur + (err.signum() * step.min(err.abs())) / lock
}

struct Rig {
    s: VehicleSim,
    steer: f32,
    /// copy of stilwater drive.rs KEYSTEER53 press-rate limit
    key53: bool,
}

impl Rig {
    fn tick(&mut self, thr: f32, steer_key: f32, hb: bool) {
        let st = self.s.params.steering.clone();
        let prev = self.steer;
        self.steer = steer35(self.steer, steer_key, DT, &st);
        if self.key53 && self.steer.abs() > prev.abs() && self.steer * prev >= 0.0 {
            let v = self.s.forward_speed().abs();
            let lim = (5.0 + (2.25 - 5.0) * ((v * 3.6 - 30.0) / 90.0).clamp(0.0, 1.0)) * DT;
            self.steer = prev + (self.steer - prev).clamp(-lim, lim);
        }
        let g = FlatGround { height: 0.0 };
        self.s.step(DT, Controls { throttle: thr, brake: 0.0, steer: self.steer, handbrake: hb }, &g);
    }
    fn speed(&self) -> f32 {
        self.s.forward_speed()
    }
    fn yaw_rate(&self) -> f32 {
        self.s.angular_velocity.y
    }
    fn heading(&self) -> f32 {
        let f = self.s.forward();
        f.x.atan2(f.z)
    }
    /// (body slip deg, front slip deg, rear slip deg) at the COM / axles.
    fn slips(&self) -> (f32, f32, f32) {
        let s = &self.s;
        let inv = s.rotation.inverse();
        let com_w = s.position + s.rotation * s.com;
        let mut fr: (f32, f32, f32) = (0.0, 0.0, 0.0);
        let mut rr: (f32, f32, f32) = (0.0, 0.0, 0.0);
        for w in &s.wheels {
            let p = s.position + s.rotation * w.mount;
            let v = inv * (s.velocity + s.angular_velocity.cross(p - com_w));
            let (sn, cs) = w.steer_angle.sin_cos();
            let vl = v.z * cs + v.x * sn;
            let vt = -v.z * sn + v.x * cs;
            let a = vt.atan2(vl.abs().max(0.1)).to_degrees();
            if w.axle.steers { fr = (fr.0 + a, fr.1 + 1.0, 0.0) } else { rr = (rr.0 + a, rr.1 + 1.0, 0.0) }
        }
        let vb = inv * s.velocity;
        (vb.x.atan2(vb.z.abs().max(0.1)).to_degrees(), fr.0 / fr.1.max(1.0), rr.0 / rr.1.max(1.0))
    }
    fn roll_pitch(&self) -> (f32, f32) {
        let r = self.s.rotation * Vec3::X;
        let f = self.s.forward();
        (r.y.clamp(-1.0, 1.0).asin().to_degrees(), f.y.clamp(-1.0, 1.0).asin().to_degrees())
    }
    fn hold(&mut self, v0: f32, steer_key: f32) {
        let e = v0 - self.speed();
        let thr = (e * 0.8).clamp(-0.0, 1.0);
        self.tick(thr, steer_key, false);
    }
    fn up_to(&mut self, v: f32) -> f32 {
        let mut t = 0.0;
        while self.speed() < v && t < 40.0 {
            self.tick(1.0, 0.0, false);
            t += DT;
        }
        t
    }
}

pub fn packs() -> Option<(Arc<PackSet>, TableSet)> {
    let dir = std::env::var("SR1_PACKFILES").ok()?;
    let packs = Arc::new(PackSet::open_dir(dir).ok()?);
    let ts = TableSet::from_packset(packs.clone());
    Some((packs, ts))
}

fn rig(packs: &PackSet, ts: &TableSet, name: &str, tweak: &dyn Fn(&mut VehicleSim)) -> Option<Rig> {
    let data = packs.read(&format!("{name}.car_xbox2")).ok()?;
    let car = Car::from_file(name, &data).ok()?;
    let params = HandlingParams::get(ts, name).ok()?;
    let low = car.wheels.iter().map(|w| w.position.y - w.radius).fold(f32::MAX, f32::min);
    let mut s = VehicleSim::new(&car, &params, Vec3::new(0.0, -low + 0.05, 0.0));
    tweak(&mut s);
    let mut r = Rig { s, steer: 0.0, key53: false };
    for _ in 0..120 {
        r.tick(0.0, 0.0, false);
    }
    Some(r)
}

/// One metrics line per car.
pub fn report(packs: &PackSet, ts: &TableSet, name: &str, label: &str, tweak: &dyn Fn(&mut VehicleSim)) {
    let Some(mut r) = rig(packs, ts, name, tweak) else { println!("{name}: no car"); return };
    let p = r.s.params.clone();
    let radii: Vec<f32> = r.s.wheels.iter().map(|w| w.radius).collect();
    let t60 = r.up_to(26.82);
    let t100 = r.up_to(100.0 / 3.6);
    let mut top = 0.0f32;
    for _ in 0..(25.0 / DT) as usize {
        r.tick(1.0, 0.0, false);
        top = top.max(r.speed());
    }
    // Brake from 100 km/h (keyboard S = throttle -1 = full brake while rolling forward).
    let mut b = rig(packs, ts, name, tweak).unwrap();
    b.up_to(100.0 / 3.6);
    let (z0, mut tb, mut pitch_b) = (b.s.position, 0.0, 0.0f32);
    while b.speed() > 0.3 && tb < 20.0 {
        b.tick(-1.0, 0.0, false);
        tb += DT;
        pitch_b = pitch_b.min(b.roll_pitch().1);
    }
    let db = (b.s.position - z0).length();
    let dec = (100.0 / 3.6) / tb.max(1e-3);
    println!("{label} {name}: m {:.0} r {:.2} | 0-60mph {t60:.1} s 0-100 {t100:.1} s top {:.0} km/h (table {:.0} mph = {:.0} km/h) | brake 100-0 {db:.1} m {tb:.2} s = {dec:.1} m/s2 (retail AI {:.1}) dive {pitch_b:.1} deg",
        p.mass, radii[0], top * 3.6, p.max_speed, p.max_speed * 1.609, p.ai_max_braking_decel.unwrap_or(-1.0));
    // Skidpad.
    let mut best_lat = 0.0f32;
    for v0 in [5.0f32, 10.0, 15.0, 20.0, 25.0, 30.0, 35.0] {
        let mut k = rig(packs, ts, name, tweak).unwrap();
        k.up_to(v0);
        let (mut yr, mut v, mut sl, mut rl) = (0.0, 0.0, (0.0, 0.0, 0.0), 0.0);
        let n = (1.0 / DT) as usize;
        for i in 0..(5.0 / DT) as usize {
            k.hold(v0, 1.0);
            if i >= (4.0 / DT) as usize {
                yr += k.yaw_rate() / n as f32;
                v += k.s.velocity.length() / n as f32;
                let s = k.slips();
                sl = (sl.0 + s.0 / n as f32, sl.1 + s.1 / n as f32, sl.2 + s.2 / n as f32);
                rl += k.roll_pitch().0 / n as f32;
            }
        }
        let lat = (yr * v).abs();
        best_lat = best_lat.max(lat);
        println!("   skid @{v0:>2.0}: v {v:.1} yaw {:.0} deg/s R {:.1} m lat {lat:.1} m/s2 slip body {:.1} front {:.1} rear {:.1} roll {rl:.1} wheel {:.1} deg",
            yr.to_degrees(), v / yr.abs().max(1e-3), sl.0, sl.1, sl.2, k.s.wheels[0].steer_angle.to_degrees());
    }
    println!("   max skid lat {best_lat:.1} m/s2 (retail AI_Max_Radial_Accel {:.1})", p.ai_max_radial_accel.unwrap_or(-1.0));
    // Step steer at 20 m/s: rise time to 90 % of the yaw rate at 2 s, overshoot; release: time to 10 %.
    for v0 in [15.0f32, 25.0] {
        let mut k = rig(packs, ts, name, tweak).unwrap();
        k.up_to(v0);
        let mut rates = Vec::new();
        for _ in 0..(2.0 / DT) as usize {
            k.hold(v0, 1.0);
            rates.push(k.yaw_rate().abs());
        }
        let fin = *rates.last().unwrap();
        let peak = rates.iter().cloned().fold(0.0, f32::max);
        let t90 = rates.iter().position(|r| *r >= 0.9 * fin).map_or(-1.0, |i| i as f32 * DT);
        let mut tr = -1.0;
        for i in 0..(3.0 / DT) as usize {
            k.hold(v0, 0.0);
            if tr < 0.0 && k.yaw_rate().abs() < 0.1 * fin {
                tr = i as f32 * DT;
            }
        }
        // Lane change: 0.6 s left, 0.6 s right, then straight 2 s.
        let mut l = rig(packs, ts, name, tweak).unwrap();
        l.up_to(v0);
        let h0 = l.heading();
        let mut maxb = 0.0f32;
        for i in 0..(3.2 / DT) as usize {
            let t = i as f32 * DT;
            let key = if t < 0.6 { 1.0 } else if t < 1.2 { -1.0 } else { 0.0 };
            l.hold(v0, key);
            maxb = maxb.max(l.slips().0.abs());
        }
        let herr = (l.heading() - h0).to_degrees();
        println!("   step @{v0:.0}: t90 {t90:.2} s yaw {:.0} deg/s overshoot {:.0}% release->10% {tr:.2} s | lane change: max body slip {maxb:.1} deg, heading after {herr:.1} deg, yaw left {:.0} deg/s",
            fin.to_degrees(), (peak / fin.max(1e-3) - 1.0) * 100.0, l.yaw_rate().to_degrees());
    }
}

#[allow(dead_code)]
fn ts_ai(ts: &TableSet, name: &str, field: &str) -> f32 {
    ts.get("vehicles").ok().and_then(|v| v.records().iter().find(|r| r.text_at("Name").is_some_and(|n| n.eq_ignore_ascii_case(name))).and_then(|r| r.f32_at(field))).unwrap_or(-1.0)
}

const CARS: [&str; 5] = ["car_4dr_standard08", "car_2dr_sports05", "car_4dr_police01", "suv_4dr_luxury01", "car_2dr_compact05"];

#[test]
fn drive53_metrics() {
    let Some((packs, ts)) = packs() else { eprintln!("SR1_PACKFILES not set"); return };
    for name in CARS {
        report(&packs, &ts, name, "OLD", &|s| { let _ = s; });
        report(&packs, &ts, name, "NEW", &|s| s.tuning.handling53 = true);
    }
    // SR2 retail rows on the standard08 body (what sr2_cars.rs does with apply_sr2).
    if let Some(t) = sr_formats::sr2_tables::Sr2Tables::load_default() {
        for n in ["car_4dr_taxi01", "car_2dr_exoticsports01", "car_4dr_standard09"] {
            let Some(v) = t.vehicle(n) else { continue };
            let h = v.handling.clone();
            report(&packs, &ts, "car_4dr_standard08", &format!("SR2OLD {n} (template, mass only)"), &|s| { if let Some(m) = h.mass { s.inertia *= m / s.mass; s.params.mass = m; s.mass = m; } });
            report(&packs, &ts, "car_4dr_standard08", &format!("SR2NEW {n}"), &|s| {
                let m0 = s.mass;
                s.params.apply_sr2(&h);
                s.mass = s.params.mass;
                s.inertia *= s.mass / m0;
                for i in 0..s.wheels.len() { let a = s.params.axle(s.wheels[i].axle_index); s.wheels[i].axle = a; }
                s.tuning.handling53 = true;
            });
        }
    }
}

/// SR2 retail handling rows (merged _veh over vehicle_groups) for comparison with SR1.
#[test]
fn drive53_sr2_rows() {
    let Some(t) = sr_formats::sr2_tables::Sr2Tables::load_default() else { eprintln!("no SR2 install"); return };
    for v in &t.vehicles {
        if !v.is_road() || v.is_bike() { continue; }
        let h = &v.handling;
        let ax: Vec<String> = h.axles.iter().map(|a| format!("[st {:?} fr {:?}/{:?} brk {:?} eng {:?} k {:?} len {:?}]", a.steers.unwrap_or(false), a.friction, a.max_friction, a.braking_torque, a.engine_torque, a.spring_strength, a.spring_length)).collect();
        println!("SR2 {} ({}) m {:?} vmax {:?} tq {:?} rpm {:?}/{:?} steer {:?}/{:?} com {:?} yaw {:?} roll {:?} xg {:?} AIdec {:?} AIrad {:?} diff {:?} gears {:?} {}",
            v.name, v.group, h.mass, h.max_speed, h.torque, h.opt_rpm, h.max_rpm, h.max_steering_angle, h.max_speed_steering, h.center_of_mass_y, h.yaw_torque_factor, h.roll_torque_factor, h.extra_gravity, h.ai_max_braking_decel, h.ai_max_radial_accel, h.diff_gear_ratio, h.gear_ratios, ax.join(" "));
    }
}

/// FPS independence of the handling53 path: the same 3 s skidpad (20 m/s, full keyboard lock) at 30 / 60 / 144 / 240 fps.
#[test]
fn drive53_fps() {
    let Some((packs, ts)) = packs() else { return };
    let name = "car_2dr_sports05";
    for on in [false, true] {
        let mut out = String::new();
        for fps in [30.0f32, 60.0, 144.0, 240.0] {
            let dt = 1.0 / fps;
            let data = packs.read(&format!("{name}.car_xbox2")).unwrap();
            let car = Car::from_file(name, &data).unwrap();
            let params = HandlingParams::get(&ts, name).unwrap();
            let low = car.wheels.iter().map(|w| w.position.y - w.radius).fold(f32::MAX, f32::min);
            let mut s = VehicleSim::new(&car, &params, Vec3::new(0.0, -low + 0.05, 0.0));
            s.tuning.handling53 = on;
            let g = FlatGround { height: 0.0 };
            let mut steer = 0.0;
            let mut t = 0.0;
            while t < 2.0 { s.step(dt, Controls::default(), &g); t += dt; }
            while s.forward_speed() < 20.0 && t < 30.0 { s.step(dt, Controls { throttle: 1.0, ..Default::default() }, &g); t += dt; }
            let t0 = t;
            while t < t0 + 3.0 {
                steer = steer35(steer, 1.0, dt, &s.params.steering);
                let thr = if s.forward_speed() < 20.0 { 1.0 } else { 0.0 };
                s.step(dt, Controls { throttle: thr, steer, ..Default::default() }, &g);
                t += dt;
            }
            let f = s.forward();
            out += &format!(" | {fps:.0} fps: heading {:.1} deg yaw {:.1} deg/s v {:.2}", f.x.atan2(f.z).to_degrees(), s.angular_velocity.y.to_degrees(), s.velocity.length());
        }
        println!("FPS handling53={on}{out}");
    }
}

/// SR2 chase camera fields per vehicle (raw `_veh` record).
#[test]
fn drive53_sr2_camera() {
    let Some(t) = sr_formats::sr2_tables::Sr2Tables::load_default() else { return };
    let mut n = 0;
    for v in t.vehicles.iter().filter(|v| v.is_road() && !v.is_bike()) {
        let Some(r) = v.raw.as_ref() else { continue };
        let g = |p: &str| r.get(p).map(|s| s.trim().to_string()).unwrap_or("-".into());
        if g("Follow_Distance") != "-" { n += 1; }
        println!("SR2CAM {} ({}) look {}/{}/{} dist {} h {} sec {} {} fov {}", v.name, v.group, g("Lookat_Offset/X"), g("Lookat_Offset/Y"), g("Lookat_Offset/Z"), g("Follow_Distance"), g("Follow_Height"), g("Secondary_Follow_Distance"), g("Secondary_Follow_Height"), g("camera_fov_scale"));
    }
    println!("SR2CAM with Follow_Distance: {n}");
}

/// Handbrake turn: 20 m/s, full lock + handbrake 1.0 s, then lock only 1.0 s (no throttle).
#[test]
fn drive53_handbrake() {
    let Some((packs, ts)) = packs() else { return };
    for name in ["car_2dr_sports05", "car_4dr_standard08", "suv_4dr_luxury01"] {
        for on in [false, true] {
            let mut r = rig(&packs, &ts, name, &|s| s.tuning.handling53 = on).unwrap();
            r.up_to(20.0);
            let h0 = r.heading();
            let mut maxslip = 0.0f32;
            let mut out = String::new();
            for i in 0..(2.0 / DT) as usize {
                r.tick(0.0, 1.0, i < (1.0 / DT) as usize);
                maxslip = maxslip.max(r.slips().0.abs());
                if i == (1.0 / DT) as usize - 1 || i == (2.0 / DT) as usize - 1 {
                    let mut d = (r.heading() - h0).to_degrees();
                    if d < -180.0 { d += 360.0 } else if d > 180.0 { d -= 360.0 }
                    out += &format!(" | t {:.0}: turned {d:.0} deg v {:.1} yaw {:.0} deg/s", (i + 1) as f32 * DT, r.s.velocity.length(), r.yaw_rate().to_degrees());
                }
            }
            println!("HB handling53={on} {name}: max body slip {maxslip:.0} deg{out}");
        }
    }
}

/// Keyboard tap: one A tap of 1 frame / 100 ms / 250 ms at 8 and 33 m/s -> peak wheel angle, peak yaw, heading after 2 s.
#[test]
fn drive53_tap() {
    let Some((packs, ts)) = packs() else { return };
    for name in ["car_2dr_sports05", "car_4dr_standard08"] {
        for (on, k53) in [(false, false), (true, false), (true, true)] {
            let mut out = String::new();
            for v0 in [8.0f32, 33.0] {
                for tap in [DT, 0.1, 0.25] {
                    let mut r = rig(&packs, &ts, name, &|s| s.tuning.handling53 = on).unwrap();
                    r.key53 = k53;
                    r.up_to(v0);
                    let h0 = r.heading();
                    let (mut wheel, mut yaw) = (0.0f32, 0.0f32);
                    for i in 0..(2.0 / DT) as usize {
                        let key = if (i as f32) * DT < tap - 1e-4 { 1.0 } else { 0.0 };
                        r.hold(v0, key);
                        wheel = wheel.max(r.s.wheels[0].steer_angle.to_degrees().abs());
                        yaw = yaw.max(r.yaw_rate().to_degrees().abs());
                    }
                    out += &format!(" | @{v0:.0} tap {:.0}ms: wheel {wheel:.1} deg yaw {yaw:.0} deg/s heading {:.1}", tap * 1000.0, (r.heading() - h0).to_degrees());
                }
            }
            println!("TAP handling53={on} keysteer53={k53} {name}{out}");
        }
    }
}

/// SR2 vehicle_groups / vehicle_defaults camera + steering-wheel fields.
#[test]
fn drive53_sr2_groups() {
    let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return };
    for tbl in ["vehicle_groups", "vehicle_defaults"] {
        let Ok(x) = inst.xtbl(tbl) else { println!("SR2GRP no {tbl}"); continue };
        for r in x.records() {
            let g = |p: &str| r.get(p).map(|s| s.trim().to_string()).unwrap_or("-".into());
            println!("SR2GRP {tbl} {} | look {}/{}/{} dist {} h {} sec {}/{} | wheel {}/{} damp {}/{} | spin {} drift {}", g("Name"), g("Lookat_Offset/X"), g("Lookat_Offset/Y"), g("Lookat_Offset/Z"), g("Follow_Distance"), g("Follow_Height"), g("Secondary_Follow_Distance"), g("Secondary_Follow_Height"), g("Steering/Steering_Wheel_Max_Speed"), g("Steering/Steering_Wheel_Max_Return_Speed"), g("Steering/Steering_Wheel_Damp_Angle"), g("Steering/Steering_Wheel_Return_Damp_Angle"), g("Angular_Damping/Normal_Spin_Damping"), g("Drifting_Conserve_Speed_Factor"));
        }
    }
}

/// apply_sr2_steering on a few SR2 cars (group rates / _veh overrides).
#[test]
fn drive53_sr2_steer() {
    let Some((_, ts)) = packs() else { return };
    let Some(t) = sr_formats::sr2_tables::Sr2Tables::load_default() else { return };
    for n in ["car_4dr_taxi01", "car_2dr_exoticsports01", "car_2dr_compact03", "car_2dr_muscle01", "van_4dr_mini01", "truck_2dr_pickup01"] {
        let Some(v) = t.vehicle(n) else { println!("SR2STEER {n}: none"); continue };
        let mut p = HandlingParams::get(&ts, "car_4dr_standard08").unwrap();
        p.apply_sr2(&v.handling);
        p.apply_sr2_steering(&v.group, v.raw.as_ref());
        println!("SR2STEER {n} ({}): wheel {}/{} damp {}/{} lock {} vfull {}", v.group, p.steering.wheel_max_speed, p.steering.wheel_max_return_speed, p.steering.wheel_damp_angle, p.steering.wheel_return_damp_angle, p.steering.max_angle, p.steering.max_speed_steering);
    }
}

/// Best steady lateral accel over steer fractions 0.1..1.0 at 15/25/35 m/s (optimal steer, not full lock) vs retail
/// AI_Max_Radial_Accel; handling53 on. Run with STILWATER_SPIN53=0 / 1.
#[test]
fn drive53_bestlat() {
    let Some((packs, ts)) = packs() else { return };
    for name in ["car_4dr_standard08", "car_2dr_sports05", "car_4dr_police01", "suv_4dr_luxury01", "car_2dr_compact05"] {
        let mut best = (0.0f32, 0.0f32, 0.0f32);
        for v0 in [15.0f32, 25.0, 35.0] {
            for k in 1..=10 {
                let frac = k as f32 * 0.1;
                let mut r = rig(&packs, &ts, name, &|s| s.tuning.handling53 = true).unwrap();
                r.up_to(v0);
                let (mut lat, n) = (0.0f32, (1.0 / DT) as usize);
                for i in 0..(4.0 / DT) as usize {
                    let e = v0 - r.speed();
                    let thr = (e * 0.8).clamp(0.0, 1.0);
                    let st = r.s.params.steering.clone();
                    r.steer = steer35(r.steer, frac, DT, &st);
                    let g = FlatGround { height: 0.0 };
                    r.s.step(DT, Controls { throttle: thr, steer: r.steer, ..Default::default() }, &g);
                    if i >= (3.0 / DT) as usize { lat += (r.yaw_rate() * r.s.velocity.length()).abs() / n as f32; }
                }
                if lat > best.0 { best = (lat, v0, frac); }
            }
        }
        let p = HandlingParams::get(&ts, name).unwrap();
        println!("BESTLAT spin53={} {name}: {:.1} m/s2 at {:.0} m/s steer {:.1} (retail AI {:.1})", sr_vehicle::sim::spin53_on(), best.0, best.1, best.2, p.ai_max_radial_accel.unwrap_or(-1.0));
    }
}
