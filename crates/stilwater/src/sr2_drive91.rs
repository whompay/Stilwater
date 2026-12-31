// SPDX-License-Identifier: Apache-2.0
//! drive91: SR2 player-car driving feel (user s91: "Driving feels a bit off").
//! FINDING (code read): the SR2 free-roam player car (sr2_traffic77 Role::Player = a taken traffic / parked car, and
//! sr2_missionveh65 mission cars) was driven with RAW keys (DriveKeys::controls: A/D = full steering lock in ONE frame)
//! and with sim.tuning.handling53 = false, although its HandlingParams are the SR2 retail row (sr2_cars::car_data
//! apply_sr2 + apply_sr2_steering) that drive53 calibrated FOR handling53. All the retail work of drive35 (vehicles.xtbl
//! Steering_Wheel_Max_Speed / Return_Speed / Damp angles), drive53 (retail-calibrated grip, brake torque scale 1,
//! no inferred anti-roll bar) and KEYSTEER53 only ran on the SR1 drive.rs player car.
//! STILWATER_DRIVE91 (default ON, =0 old raw keys + old model): shape() puts the SR2 driven car on the same pipeline as
//! drive.rs: steer35_step (retail wheel rates) -> keysteer53 press-rate limit (GUESSED, drive53) -> handling53 on.
//! Telemetry (STILWATER_QA_LIVE or STILWATER_DRIVE91_LOG=1): 'drive91 f:' 4x/s (speed, steer in/out, wheel angle,
//! yaw rate, turn radius, gear, rpm) + 'drive91: 0-100 km/h ..' and 'drive91: brake ..' events.
//! QA: STILWATER_DRIVE91_QA="secs,thr,steer,hb;..." scripted input segments (start 1 s after seated; replaces the keys).

use sr_physics::{PhysicsWorld, VehicleId};
use sr_vehicle::sim::Controls;
use std::cell::RefCell;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DRIVE91").map_or(true, |v| v.trim() != "0"))
}

fn log_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_QA_LIVE").is_ok() || std::env::var("STILWATER_DRIVE91_LOG").is_ok_and(|v| v.trim() == "1"))
}

/// (secs, throttle, steer, handbrake) segments.
fn qa_plan() -> &'static [(f32, f32, f32, bool)] {
    static P: std::sync::OnceLock<Vec<(f32, f32, f32, bool)>> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        std::env::var("STILWATER_DRIVE91_QA")
            .ok()
            .map(|v| {
                v.split(';')
                    .filter_map(|s| {
                        let p: Vec<f32> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                        (p.len() == 4).then(|| (p[0], p[1], p[2], p[3] != 0.0))
                    })
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// key for a car name (veh65 cars are keyed by name, traffic77 by uid).
pub(crate) fn key_of(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3)) | (1 << 63)
}

#[derive(Default)]
struct St {
    key: u64,
    steer: f32,
    t: f32,
    log_t: f32,
    seated_t: Option<f32>,
    launch: Option<f32>,
    launch_done: bool,
    brake: Option<(f32, f32, glam::Vec3)>,
    prev_thr: f32,
}

thread_local! { static S: RefCell<St> = RefCell::new(St::default()); }

/// Retail steering pipeline for the SR2 driven car. `seated` = the player has the wheel (not get-in / out / bail / QA autopilot).
pub(crate) fn shape(key: u64, want: Controls, seated: bool, physics: &mut PhysicsWorld, id: VehicleId, dt: f32) -> Controls {
    if !on() && !log_on() {
        return want;
    }
    let Some(x) = physics.vehicle_mut(id) else { return want };
    if on() {
        x.sim.tuning.handling53 = sr_vehicle::sim::handling53_on(); // drive53 retail-calibrated model (as the SR1 player car)
    }
    S.with(|s| {
        let mut s = s.borrow_mut();
        if s.key != key {
            *s = St { key, ..Default::default() };
        }
        s.t += dt;
        let mut want = want;
        if seated {
            let t = s.t;
            let t0 = *s.seated_t.get_or_insert(t);
            let mut e = s.t - t0 - 1.0;
            if e >= 0.0 {
                for &(d, thr, st, hb) in qa_plan() {
                    if e < d {
                        want = Controls { throttle: thr, brake: 0.0, steer: st, handbrake: hb };
                        break;
                    }
                    e -= d;
                }
            }
        } else {
            s.seated_t = None;
        }
        let v = x.sim.forward_speed();
        let st = x.sim.params.steering.clone();
        let prev = s.steer;
        let mut steer = if crate::drive::steer35_on() { crate::drive::steer35_step(prev, want.steer, dt, &st) } else { prev + (want.steer - prev).clamp(-5.0 * dt, 5.0 * dt) };
        if crate::drive::keysteer53_on() && steer.abs() > prev.abs() && steer * prev >= 0.0 {
            let lim = crate::drive::keysteer53_rate(v.abs()) * dt;
            steer = prev + (steer - prev).clamp(-lim, lim);
        }
        if !on() {
            steer = want.steer; // =0: old raw keys (telemetry only)
        }
        s.steer = steer;
        let out = Controls { steer, ..want };
        if log_on() && seated {
            telemetry(&mut s, &x.sim, &out, want.steer);
        }
        out
    })
}

fn telemetry(s: &mut St, sim: &sr_vehicle::sim::VehicleSim, c: &Controls, steer_in: f32) {
    let v = sim.forward_speed();
    let kmh = v * 3.6;
    // 0-100 launch: throttle from (almost) standstill
    if c.throttle > 0.5 && v.abs() < 0.5 && !s.launch_done && s.launch.is_none() {
        s.launch = Some(s.t);
    }
    if c.throttle <= 0.5 && v.abs() < 0.5 {
        s.launch = None;
        s.launch_done = false;
    }
    if let Some(t0) = s.launch
        && kmh >= 100.0
    {
        log::info!("drive91: 0-100 km/h {:.2} s ({} h53 {})", s.t - t0, sim.params.name, sim.tuning.handling53);
        s.launch = None;
        s.launch_done = true;
    }
    // brake: S (throttle < 0 = brakes while rolling forward) from > 20 km/h
    if c.throttle < -0.5 && s.prev_thr >= -0.5 && kmh > 20.0 {
        s.brake = Some((s.t, kmh, sim.position));
    }
    if let Some((t0, k0, p0)) = s.brake {
        if c.throttle >= -0.5 {
            s.brake = None;
        } else if v < 0.3 {
            let d = (sim.position - p0).length();
            log::info!(
                "drive91: brake {k0:.1} km/h -> 0 in {:.2} s {d:.1} m (avg {:.1} m/s2, retail AI_Max_Braking_Decel {:?})",
                s.t - t0,
                (k0 / 3.6) / (s.t - t0).max(0.01),
                sim.params.ai_max_braking_decel
            );
            s.brake = None;
        }
    }
    s.prev_thr = c.throttle;
    if s.t - s.log_t >= 0.25 {
        s.log_t = s.t;
        let yaw = sim.angular_velocity.y;
        let wheel = sim.wheels.iter().find(|w| w.axle.steers).map_or(0.0, |w| w.steer_angle.to_degrees());
        let r = if yaw.abs() > 0.02 { v / yaw } else { f32::INFINITY };
        log::info!(
            "drive91 f: t {:.2} v {kmh:.1} km/h thr {:.1} hb {} steer in {steer_in:.0} out {:.2} wheel {wheel:.1} deg yaw {:.1} deg/s R {r:.1} m lat {:.1} m/s2 gear {} rpm {:.0} h53 {} pos ({:.1} {:.1} {:.1})",
            s.t,
            c.throttle,
            c.handbrake as u8,
            c.steer,
            yaw.to_degrees(),
            v * yaw,
            sim.gear,
            sim.rpm,
            sim.tuning.handling53,
            sim.position.x,
            sim.position.y,
            sim.position.z
        );
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use sr_vehicle::sim::{Controls, FlatGround, VehicleSim};

    const DT: f32 = 1.0 / 60.0;

    struct Rig {
        s: VehicleSim,
        steer: f32,
        new: bool,
    }
    impl Rig {
        fn tick(&mut self, thr: f32, key: f32, hb: bool) {
            let steer = if self.new {
                let st = self.s.params.steering.clone();
                let prev = self.steer;
                let mut n = crate::drive::steer35_step(prev, key, DT, &st);
                if n.abs() > prev.abs() && n * prev >= 0.0 {
                    let lim = crate::drive::keysteer53_rate(self.s.forward_speed().abs()) * DT;
                    n = prev + (n - prev).clamp(-lim, lim);
                }
                n
            } else {
                key
            };
            self.steer = steer;
            self.s.step(DT, Controls { throttle: thr, brake: 0.0, steer, handbrake: hb }, &FlatGround { height: 0.0 });
        }
        fn v(&self) -> f32 {
            self.s.forward_speed()
        }
        fn hold(&mut self, v0: f32, key: f32) {
            let thr = ((v0 - self.v()) * 0.8).clamp(0.0, 1.0);
            self.tick(thr, key, false);
        }
        fn up_to(&mut self, v0: f32) {
            let mut g = 0.0;
            while self.v() < v0 && g < 40.0 {
                self.tick(1.0, 0.0, false);
                g += DT;
            }
        }
    }

    fn rig(d: &crate::drive::CarData, new: bool) -> Rig {
        let low = d.car.wheels.iter().map(|w| w.position.y - w.radius).fold(f32::MAX, f32::min);
        let mut s = VehicleSim::new(&d.car, &d.params, Vec3::new(0.0, -low + 0.05, 0.0));
        s.tuning.handling53 = new;
        let mut r = Rig { s, steer: 0.0, new };
        for _ in 0..120 {
            r.tick(0.0, 0.0, false);
        }
        r
    }

    fn heading(s: &VehicleSim) -> f32 {
        let f = s.forward();
        f.x.atan2(f.z)
    }

    fn metrics(d: &crate::drive::CarData, new: bool) -> String {
        let mut o = String::new();
        // launch
        let mut r = rig(d, new);
        let (mut t, mut t60, mut t100) = (0.0f32, None, None);
        while t < 40.0 {
            r.tick(1.0, 0.0, false);
            t += DT;
            let k = r.v() * 3.6;
            if t60.is_none() && k >= 96.56 {
                t60 = Some(t);
            }
            if t100.is_none() && k >= 100.0 {
                t100 = Some(t);
            }
        }
        let f = |x: Option<f32>| x.map_or("-".to_string(), |v| format!("{v:.2}"));
        o += &format!("0-60mph {} 0-100 {} top40s {:.1} km/h | ", f(t60), f(t100), r.v() * 3.6);
        // brake from 100 km/h (S key = throttle -1 while rolling forward)
        let mut r = rig(d, new);
        r.up_to(100.0 / 3.6);
        let (v0, p0) = (r.v(), r.s.position);
        let mut t = 0.0;
        while r.v() > 0.3 && t < 15.0 {
            r.tick(-1.0, 0.0, false);
            t += DT;
        }
        o += &format!("brake {:.0}-0 {t:.2} s {:.1} m avg {:.1} m/s2 (retail AI {:?}) | ", v0 * 3.6, (r.s.position - p0).length(), v0 / t.max(0.01), d.params.ai_max_braking_decel);
        // skidpad: full key left held 4 s at 10 / 20 / 30 m/s (throttle holds the speed)
        for v0 in [10.0f32, 20.0, 30.0] {
            let mut r = rig(d, new);
            r.up_to(v0);
            let mut t = 0.0;
            let mut t90 = None;
            while t < 4.0 {
                r.hold(v0, 1.0);
                t += DT;
                if t90.is_none() && r.steer.abs() >= 0.9 {
                    t90 = Some(t);
                }
            }
            let (v, yaw) = (r.v(), r.s.angular_velocity.y);
            let wheel = r.s.wheels.iter().find(|w| w.axle.steers).map_or(0.0, |w| w.steer_angle.to_degrees());
            o += &format!(
                "skid{v0:.0}: v {v:.1} yaw {:.0} deg/s R {:.1} m lat {:.1} (AI {:?}) wheel {wheel:.1} deg t90key {:.2} s | ",
                yaw.to_degrees(),
                v / yaw.abs().max(1e-3),
                v * yaw.abs(),
                d.params.ai_max_radial_accel,
                t90.unwrap_or(9.0)
            );
        }
        // tap: 0.1 s key at 30 m/s -> heading change after 1.6 s
        let mut r = rig(d, new);
        r.up_to(30.0);
        let h0 = heading(&r.s);
        let mut t = 0.0;
        while t < 1.6 {
            r.hold(30.0, if t < 0.1 { 1.0 } else { 0.0 });
            t += DT;
        }
        o += &format!("tap0.1s@108kmh: {:.1} deg", (heading(&r.s) - h0).to_degrees());
        o
    }

    /// drive91 harness (#[ignore]): retail SR2 ambient cars, OLD (raw keys + old model = what the SR2 player car had)
    /// vs NEW (drive91: retail wheel rate + keysteer53 + handling53). Needs SR1 packfiles (handling template) + SR2 install.
    #[test]
    #[ignore]
    fn drive91_metrics() {
        let Some(dir) = crate::find_packfiles(None) else {
            eprintln!("drive91: no SR1 packfiles");
            return;
        };
        let t = sr_tables::TableSet::from_packset(std::sync::Arc::new(sr_formats::vpp::PackSet::open_dir(&dir).unwrap()));
        let mut names = crate::sr2_cars::ambient_names();
        names.retain(|n| !n.starts_with("stub_"));
        let n: usize = std::env::var("DRIVE91_N").ok().and_then(|v| v.parse().ok()).unwrap_or(8);
        names.truncate(n);
        for name in names {
            let Ok(d) = crate::sr2_cars::car_data(&t, &name) else {
                eprintln!("drive91 {name}: load failed");
                continue;
            };
            let p = &d.params;
            eprintln!(
                "drive91 CAR {name}: mass {:.0} torque {:.0} max_speed {:.1} gears {:?} diff {:.2} lock {:.0} vsteer {:.0} wheel {:.0}/{:.0} damp {:.0}/{:.0} axles(fric,maxfric,brake,eng,hb) {:?}",
                p.mass,
                p.engine.torque,
                p.max_speed,
                p.transmission.gear_ratios,
                p.transmission.diff_ratio,
                p.steering.max_angle,
                p.steering.max_speed_steering,
                p.steering.wheel_max_speed,
                p.steering.wheel_max_return_speed,
                p.steering.wheel_damp_angle,
                p.steering.wheel_return_damp_angle,
                p.axles.iter().map(|a| (a.friction, a.max_friction, a.braking_torque, a.engine_torque, a.handbrake)).collect::<Vec<_>>()
            );
            eprintln!("drive91 OLD {name}: {}", metrics(&d, false));
            eprintln!("drive91 NEW {name}: {}", metrics(&d, true));
        }
    }
}
