// SPDX-License-Identifier: Apache-2.0
//! A small raycast-vehicle model: one rigid body, one suspension ray per wheel
//! (through the [`Ground`] trait, so a physics engine can answer the ray casts),
//! spring/damper suspension, a slip-free friction-circle tyre, engine + automatic
//! gearbox, brakes, handbrake and speed-dependent steering.
//!
//! This is NOT the game's equation set (that was not recovered); it is a
//! plausible Havok-style model driven by the table values. Scales that are
//! GUESSED and kept tunable in [`SimTuning`]: spring strength / damping are per
//! unit of chassis mass (force = strength * compression * mass), `Maximum_Speed`
//! is read as mph, tyre friction coefficient = `Wheel_Friction` capped by
//! `Wheel_Max_Friction`, `Extra_Gravity` is applied every step (grounded too:
//! about 3 g total), lift/downforce only with a wheel on the ground, table
//! torque factors scale only the tyre friction torques (not the suspension),
//! anti-roll bars are inferred (no table field). Wheel spin is derived from
//! the road speed (no slip-ratio tyre model: drive/brake forces are clipped by
//! the friction circle instead), locked under the handbrake. Coordinates: ENGINE space (Y up, car front +Z, left +X).
//! Steering input > 0 turns left.

use glam::{Quat, Vec2, Vec3};

use crate::assemble::Car;
use crate::handling::{AxleParams, HandlingParams};

pub struct RayHit {
    pub distance: f32,
    pub normal: Vec3,
}

/// Answers suspension ray casts (world space).
pub trait Ground {
    fn raycast(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<RayHit>;
}

/// Infinite horizontal plane at `height`.
pub struct FlatGround {
    pub height: f32,
}

impl Ground for FlatGround {
    fn raycast(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<RayHit> {
        if dir.y >= -1e-6 {
            return None;
        }
        let t = (self.height - origin.y) / dir.y;
        (t >= 0.0 && t <= max_distance).then_some(RayHit { distance: t, normal: Vec3::Y })
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Controls {
    /// -1..1; negative = reverse (brakes first while rolling forward).
    pub throttle: f32,
    /// 0..1
    pub brake: f32,
    /// -1..1, > 0 = left.
    pub steer: f32,
    pub handbrake: bool,
}

#[derive(Clone, Debug)]
pub struct SimTuning {
    pub gravity: f32,
    pub drivetrain_efficiency: f32,
    /// Tyre friction coefficient = clamp(Wheel_Friction * friction_scale,
    /// grip_min, min(Wheel_Max_Friction, grip_max)).
    pub grip_min: f32,
    pub grip_max: f32,
    /// Lateral slip velocity (m/s) at which the full grip force is reached.
    pub lateral_slip_full: f32,
    /// Steering angle at `Max_Speed_Steering` as a fraction of full lock.
    pub high_speed_steer_factor: f32,
    /// Table `Maximum_Speed` units to m/s (mph guess).
    pub max_speed_scale: f32,
    pub rolling_resistance: f32,
    /// Spring/damper force per unit of table value per unit of chassis mass
    /// (Havok-style: force = strength * compression * mass * scale).
    pub spring_mass_scale: f32,
    /// Multiplier on the table `Extra_Gravity` (applied every step).
    pub extra_gravity_scale: f32,
    /// Multiplier on `Wheel_Friction` for the tyre friction coefficient.
    pub friction_scale: f32,
    /// Anti-roll bar stiffness as a fraction of the axle spring rate.
    pub anti_roll: f32,
    /// Brake force = braking torque * scale / radius.
    pub brake_scale: f32,
    /// Reverse speed cap as a fraction of the forward cap.
    pub reverse_speed_factor: f32,
    /// car33: arcade handbrake slide + drift speed conservation (STILWATER_DRIVE33=0 = off).
    pub drive33: bool,
    /// drive34: Havok-style speed steering in table units + engine resistance (STILWATER_DRIVE34=0 = off).
    pub drive34: bool,
    /// drive53: retail-calibrated handling (STILWATER_HANDLING53). Off by default for every sim (traffic AI is
    /// tuned on the old model); stilwater drive.rs switches it on for the player's car.
    pub handling53: bool,
    /// drive178 HANDL178: bit mask of the retail vehicle parts (see [`handl178`]), handling53 cars only.
    pub handl178: u8,
}

/// drive178 HANDL178 (#64 / #122): what the retail exe really does with the vehicle tables (recompiled SR1 code, VERIFIED):
/// * 1 = transmission (sub_82671598 / 826717F8, Havok default transmission): wheel torque = engine torque x gear x diff, NO
///   efficiency loss; every shift opens the clutch for `Clutch_Delay` s (no drive); below `Min_RPM` no engine braking and the
///   clutch slip ramp of sub_826710A8; no rolling resistance.
/// * 2 = angular damping (sub_826719E0): spin x max(0, 1 - dt x damping), `Collision_Spin_Damping` above the threshold.
/// * 4 = tyres (friction solver sub_826806B8): friction = min(Wheel_Friction + Viscosity_Friction x slide speed,
///   Wheel_Max_Friction) x load; a tyre holds sideways fully until that limit (no slip curve).
/// * 8 = handbrake / drift / burnout (vehicle update sub_82585380, 82584288, 82584508, 825846A8, 825873F0, 823BB068):
///   locked wheels slide with full friction; a drift starts with the handbrake at >= 25 mph and >= 30 deg/s, ends below 10 mph
///   or 10 deg/s, and under throttle gives back Drifting_Conserve_Speed_Factor of the speed the tyres took; handbrake + throttle
///   below 5 mph on a `Burnout_Possible` car = burnout (driven tyres 5 % grip, steering turns the car up to 45 deg/s = donut);
///   released after >= 3 s under throttle it launches the car with +30 mph.
/// DEFAULT 7 since s190 (gearbox + spin damping + tyres, measured on 78 cars: handbrake turns are slides that can be held, before most cars spun
/// round). Bit 8 (handbrake / burnout rules) stays OFF: handbrake + gas took 80 km/h down to 11-17 within a second and the donut turned with 15-21
/// instead of the 45 deg/s of the exe. STILWATER_HANDL178=0 = old model, 15 = all.
pub fn handl178() -> u8 {
    static ON: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HANDL178").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(HANDL178_DEFAULT))
}
const HANDL178_DEFAULT: u8 = 7;
/// Retail constants (exe .rdata, VERIFIED): drift end / start speed (10 / 25 mph), end / start yaw rate (10 / 30 deg/s).
const DRIFT178: [f32; 4] = [4.4704, 11.176, 0.17453, 0.52359];
/// Burnout: start below 5 mph; driven tyre friction factor; seconds to full grip after it; hold time for the launch; launch m/s (30 mph);
/// steer yaw rate (45 deg/s) and yaw acceleration (100 deg/s2).
const BURN178: [f32; 7] = [2.2352, 0.05, 1.0, 3.0, 13.4112, 0.785385, 1.7453];

/// drive178: running state of the retail drift / burnout / clutch logic.
#[derive(Clone, Copy, Debug, Default)]
pub struct State178 {
    /// Seconds the clutch stays open after a shift.
    pub clutch_t: f32,
    pub drift: bool,
    /// Yaw rate (rad/s) of the last step while drifting.
    pub drift_rate: f32,
    pub burn: bool,
    pub burn_t: f32,
    /// Seconds until the driven tyres have full grip again after a burnout.
    pub grip_t: f32,
    /// Launches out of a burnout so far (log / tests).
    pub launches: u32,
}

/// drive53: STILWATER_HANDLING53=0 = old player-car handling (default ON).
pub fn handling53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HANDLING53").map_or(true, |v| v.trim() != "0")) // drive53: default ON after qa53 GREEN (render12_6011)
}

/// drive53: STILWATER_HANDLING53_AI=1 = traffic AI cars on the handling53 model too (default OFF).
pub fn handling53_ai_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HANDLING53_AI").map_or(false, |v| v.trim() != "0"))
}

/// drive53: STILWATER_SPIN53=1 = retail Havok angular damping (normal / collision mode) on handling53 cars.
pub fn spin53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SPIN53").map_or(false, |v| v.trim() != "0"))
}

/// drive53: tyre slip angle (deg) at which the full side force is reached. Was a fixed 1.5 m/s slip velocity
/// = 17 deg at 5 m/s (the car crabbed 13-21 deg sideways at walking pace) but 2.9 deg at 30 m/s. GUESSED
/// (road tyres peak at ~6-8 deg; the Havok friction solver has no slip curve at all).
const SLIP53_DEG: f32 = 6.0;
/// drive178: share of the sideways slide a tyre takes out per 240 Hz substep (a one-step full stop as in the retail 60 Hz axle solver
/// rings between the four separate wheels of this model). GUESSED numerics, no effect on the friction limit.
const HOLD178: f32 = 0.35;
/// drive53: lowest full-force slip velocity (m/s) so a car at rest does not jitter. GUESSED.
const SLIP53_MIN: f32 = 0.4;

/// car141 DONUT141 (#216 USER s140 'I can't really drift and I can't do donuts AT ALL'): power oversteer on the driven
/// rear tyres (throttle + steer at low speed / handbrake + throttle = rear tyres spin and lose side grip -> donut; a slide
/// held under throttle keeps sliding = drift) + a yaw assist toward the steer while the rear spins. All values GUESSED
/// (no retail burnout data found). STILWATER_DONUT141=0 = old.
pub fn donut141_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DONUT141").map_or(true, |v| v.trim() != "0"))
}

/// car33: STILWATER_DRIVE33=0 = old handling.
pub fn drive33_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DRIVE33").map_or(true, |v| v.trim() != "0"))
}

/// drive34: STILWATER_DRIVE34=0 = old handling / car collision (drive34 changes).
pub fn drive34_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DRIVE34").map_or(true, |v| v.trim() != "0"))
}

/// drive127 (#122): STILWATER_VEHSPD127=0 = old engine curve (linear torque factor, no clutch slip at launch).
pub fn vehspd127_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_VEHSPD127").is_ok_and(|v| v.trim() == "0"))
}

/// drive135 (#64): STILWATER_DRIVE135=0 = old tyre-torque inertia (box inertia x Unit_Inertia). Default ON: retail
/// Havok friction inertia TF / (Unit_Inertia x mass) on handling53 cars (sub_82670040 VERIFIED).
pub fn drive135_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_DRIVE135").is_ok_and(|v| v.trim() == "0"))
}

/// s35: STILWATER_HILL35=0 = old (extra gravity straight down even on slopes).
/// drive37: max suspension compression speed the damper sees (m/s, GUESSED: hard landings ~5 m/s).
pub const RAM37_COMP_VEL: f32 = 5.0;
/// drive37: highest rise of the ground under one wheel in one substep that the tyre takes as ground
/// (curbs 0.15-0.25 m; GUESSED, retail cars do not climb 0.45 m planters).
pub const RAM37_STEP: f32 = 0.3;

/// drive37: RAM37 switch (damper speed clamp here; horizontal AI push + wall guard in stilwater traffic.rs).
pub fn ram37_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_RAM37").map_or(true, |v| v.trim() != "0"))
}

pub fn hill35_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HILL35").map_or(true, |v| v.trim() != "0"))
}

/// car33: kinetic friction of a handbrake-locked tyre as a fraction of its grip (GUESSED: the
/// locked rear slides out and the car keeps most of its speed, SR1-style powerslide).
const LOCKED_SLIDE: f32 = 0.42;

impl Default for SimTuning {
    fn default() -> Self {
        Self {
            gravity: 9.81,
            drivetrain_efficiency: 0.85,
            grip_min: 0.3,
            grip_max: 1.5,
            lateral_slip_full: 1.5,
            high_speed_steer_factor: 0.35,
            max_speed_scale: 0.44704,
            rolling_resistance: 0.015,
            spring_mass_scale: 1.0,
            extra_gravity_scale: 1.0,
            friction_scale: 1.0,
            anti_roll: 0.6,
            brake_scale: 2.0,
            reverse_speed_factor: 0.35,
            drive33: drive33_on(),
            drive34: drive34_on(),
            handling53: false, // drive53
            handl178: handl178(), // drive178
        }
    }
}

#[derive(Clone, Debug)]
pub struct SimWheel {
    /// Wheel centre of the car mesh (body space). The model treats it as the
    /// centre at half suspension travel (GUESSED).
    pub mount: Vec3,
    pub radius: f32,
    pub left: bool,
    /// Axle number (0 = front), pairs wheels for the anti-roll bars.
    pub axle_index: usize,
    pub axle: AxleParams,
    // state
    pub compression: f32,
    pub prev_compression: f32,
    pub steer_angle: f32,
    pub spin_angle: f32,
    pub spin_speed: f32,
    pub contact: bool,
    pub normal_force: f32,
    /// drive37: world height of the last ground this wheel accepted (None = airborne, take any ground).
    pub ground37: Option<f32>,
    /// car141 SKID141: tyre slide speed over the road this step (m/s; 0 = rolling / airborne) for skid marks + smoke.
    pub slip141: f32,
}

#[derive(Clone, Debug)]
pub struct VehicleSim {
    pub params: HandlingParams,
    pub tuning: SimTuning,
    pub position: Vec3,
    pub rotation: Quat,
    pub velocity: Vec3,
    pub angular_velocity: Vec3,
    pub mass: f32,
    /// Principal inertia (body space x, y, z).
    pub inertia: Vec3,
    /// Centre of mass, body space.
    pub com: Vec3,
    pub wheels: Vec<SimWheel>,
    /// 0 = reverse, 1.. = forward gears.
    pub gear: usize,
    pub rpm: f32,
    pub st178: State178,
}

impl VehicleSim {
    /// Build from an assembled car and its handling parameters; the body
    /// origin starts at `position`.
    pub fn new(car: &Car, params: &HandlingParams, position: Vec3) -> Self {
        let mass = params.mass.max(50.0);
        let size = (car.bbox_max - car.bbox_min).max(Vec3::splat(0.5));
        let box_i = |a: f32, b: f32| mass / 12.0 * (a * a + b * b);
        let inertia = Vec3::new(
            box_i(size.y, size.z) * params.pitch_unit_inertia,
            box_i(size.x, size.z) * params.yaw_unit_inertia,
            box_i(size.x, size.y) * params.roll_unit_inertia,
        );
        let mid = (car.bbox_min + car.bbox_max) * 0.5;
        let wheel_y = car.wheels.iter().map(|w| w.position.y).fold(f32::MAX, f32::min);
        // Sideways: centred between the wheels (car meshes are not exactly
        // symmetric; an off-centre COM makes the car pull to one side).
        let com_x = if car.wheels.is_empty() { 0.0 } else { car.wheels.iter().map(|w| w.position.x).sum::<f32>() / car.wheels.len() as f32 };
        let com = Vec3::new(
            com_x,
            if wheel_y.is_finite() { wheel_y + 0.2 } else { mid.y } + params.center_of_mass_y,
            mid.z + params.center_of_mass_z,
        );
        let wheels = car
            .wheels
            .iter()
            .map(|w| {
                let axle = params.axle(w.axle);
                SimWheel {
                    mount: w.position,
                    radius: w.radius.max(0.1),
                    left: w.left,
                    axle_index: w.axle,
                    axle,
                    compression: 0.0,
                    prev_compression: 0.0,
                    steer_angle: 0.0,
                    spin_angle: 0.0,
                    spin_speed: 0.0,
                    contact: false,
                    normal_force: 0.0,
                    ground37: None, // drive37
                    slip141: 0.0, // car141
                }
            })
            .collect();
        Self {
            params: params.clone(),
            tuning: SimTuning::default(),
            position,
            rotation: Quat::IDENTITY,
            velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
            mass,
            inertia,
            com,
            wheels,
            gear: 1,
            rpm: params.engine.min_rpm,
            st178: State178::default(),
        }
    }

    pub fn forward(&self) -> Vec3 {
        self.rotation * Vec3::Z
    }
    pub fn up(&self) -> Vec3 {
        self.rotation * Vec3::Y
    }
    /// Signed speed along the car's forward axis (m/s).
    pub fn forward_speed(&self) -> f32 {
        self.velocity.dot(self.forward())
    }

    fn engine_factor(&self, rpm: f32) -> f32 {
        let e = &self.params.engine;
        if vehspd127_on() {
            // drive127 VEHSPD127: retail engine (recompiled sub_826710A8, the Havok-style calcEngineInfo built by
            // sub_8252AFA0 from the xtbl engine block) - the torque factor is QUADRATIC in rpm around Opt_RPM:
            // 1 + (Min/Max_RPM_Torque_Factor - 1) * ((rpm - opt) / (min|max - opt))^2 (ours was linear); 0 past Max_RPM.
            if rpm >= e.max_rpm { return 0.0; }
            let (end, f) = if rpm < e.opt_rpm { (e.min_rpm, e.min_rpm_torque_factor) } else { (e.max_rpm, e.max_rpm_torque_factor) };
            let x = ((rpm - e.opt_rpm) / (end - e.opt_rpm).abs().max(1.0)).clamp(-1.0, 1.0);
            return 1.0 + (f - 1.0) * x * x;
        }
        if rpm < e.opt_rpm {
            let t = ((rpm - e.min_rpm) / (e.opt_rpm - e.min_rpm).max(1.0)).clamp(0.0, 1.0);
            e.min_rpm_torque_factor + (1.0 - e.min_rpm_torque_factor) * t
        } else {
            let t = ((rpm - e.opt_rpm) / (e.max_rpm - e.opt_rpm).max(1.0)).clamp(0.0, 1.0);
            1.0 + (e.max_rpm_torque_factor - 1.0) * t
        }
    }

    /// drive34: Havok-style engine resistance factor (min -> opt -> max RPM, linear).
    fn engine_resistance(&self, rpm: f32) -> f32 {
        let e = &self.params.engine;
        if rpm < e.opt_rpm {
            let t = ((rpm - e.min_rpm) / (e.opt_rpm - e.min_rpm).max(1.0)).clamp(0.0, 1.0);
            e.min_rpm_resistance + (e.opt_rpm_resistance - e.min_rpm_resistance) * t
        } else {
            let t = ((rpm - e.opt_rpm) / (e.max_rpm - e.opt_rpm).max(1.0)).clamp(0.0, 1.0);
            e.opt_rpm_resistance + (e.max_rpm_resistance - e.opt_rpm_resistance) * t
        }
        .clamp(0.0, 1.0)
    }

    fn gear_ratio(&self) -> f32 {
        let t = &self.params.transmission;
        let r = if self.gear == 0 {
            -t.reverse_ratio
        } else {
            t.gear_ratios.get(self.gear - 1).copied().unwrap_or(1.0)
        };
        r * t.diff_ratio
    }

    /// Advance by `dt` seconds (use <= 1/60; sub-steps internally at 1/240).
    pub fn step(&mut self, dt: f32, input: Controls, ground: &dyn Ground) {
        let steps = (dt / (1.0 / 240.0)).ceil().max(1.0) as usize;
        let h = dt / steps as f32;
        for _ in 0..steps {
            self.substep(h, input, ground);
        }
    }

    fn substep(&mut self, dt: f32, input: Controls, ground: &dyn Ground) {
        let tun = self.tuning.clone();
        let up = self.up();
        let fwd_speed = self.forward_speed();
        let speed = self.velocity.length();
        let nwheels = self.wheels.len().max(1) as f32;
        // Mass share of one wheel (used to keep per-step force clamps stable).
        let sprung = self.mass / nwheels;
        // Spring / damper scale: table values are per unit of chassis mass.
        let spring_mass = self.mass * tun.spring_mass_scale;

        // Gearbox (automatic).
        let wheel_radius = self.wheels.first().map(|w| w.radius).unwrap_or(0.35);
        let want_reverse = input.throttle < 0.0 && fwd_speed < 1.0;
        let tr = self.params.transmission.clone();
        let m178 = if tun.handling53 { tun.handl178 } else { 0 }; // drive178
        self.st178.clutch_t = (self.st178.clutch_t - dt).max(0.0);
        let gear0 = self.gear;
        if want_reverse {
            self.gear = 0;
        } else if self.gear == 0 && input.throttle > 0.0 {
            self.gear = 1;
        }
        let wheel_rpm = fwd_speed.abs() / wheel_radius * 60.0 / std::f32::consts::TAU;
        self.rpm = (wheel_rpm * self.gear_ratio().abs()).max(self.params.engine.min_rpm);
        if self.gear >= 1 {
            if self.rpm > tr.upshift_rpm && self.gear < tr.gear_ratios.len() {
                self.gear += 1;
            } else if self.gear > 1 {
                let down = tr.downshift_rpms.get(self.gear - 2).copied().unwrap_or(tr.upshift_rpm * 0.45);
                if self.rpm < down {
                    self.gear -= 1;
                }
            }
        }
        if m178 & 1 != 0 && self.gear != gear0 && self.gear >= 1 && gear0 >= 1 { self.st178.clutch_t = tr.clutch_delay.clamp(0.0, 2.0); } // drive178
        let throttle = input.throttle.abs().min(1.0) * (input.throttle >= 0.0 || want_reverse) as u8 as f32;
        // Rolling forward with reverse input = brake.
        let brake = if input.throttle < 0.0 && !want_reverse { 1.0 } else { input.brake.clamp(0.0, 1.0) };
        let cap = self.params.max_speed * tun.max_speed_scale * if self.gear == 0 { tun.reverse_speed_factor } else { 1.0 };
        let over_speed = speed > cap;
        // drive127 VEHSPD127: retail clutch slip (sub_826710A8 VERIFIED: engine +44 = xtbl Clutch_Slip_RPM, read by
        // sub_8256EE50): below Min_RPM the engine runs at Min_RPM + Clutch_Slip_RPM x throttle (launch torque from the
        // middle of the curve instead of the Min_RPM end).
        let wheel_eng = (wheel_rpm * self.gear_ratio().abs()).max(0.0);
        let rpm_t = if vehspd127_on() && self.gear >= 1 && wheel_eng < self.params.engine.min_rpm {
            let slip = tr.clutch_slip_rpm.max(0.0) * throttle;
            let half = self.params.engine.min_rpm * 0.5; // drive178: sub_826710A8 - from half Min_RPM on the slip ramps up from 0 again
            self.params.engine.min_rpm + if m178 & 1 != 0 && wheel_eng >= half { slip * (wheel_eng - half) / half.max(1.0) } else { slip }
        } else {
            self.rpm
        };
        let engine_torque = if over_speed || self.rpm > self.params.engine.max_rpm * 1.02 {
            0.0
        } else {
            self.params.engine.torque * self.engine_factor(rpm_t) * throttle
        };
        let eff = if m178 & 1 != 0 { 1.0 } else { tun.drivetrain_efficiency }; // drive178
        let clutch = m178 & 1 != 0 && self.st178.clutch_t > 0.0; // drive178: shifting = no torque either way
        let drive_total = if clutch { 0.0 } else { engine_torque * self.gear_ratio() * eff };
        // drive34: Havok hkpVehicleDefaultEngine resistance (Min/Opt/Max_RPM_Resistance, retail 0.05/0.05/0.1
        // for sports05, were unused): resistance factor * max torque opposes the engine's rotation - engine
        // braking when the throttle is released, a little less pull at high RPM. Form GUESSED (Havok-style).
        let engine_res = if clutch || (m178 & 1 != 0 && wheel_eng < self.params.engine.min_rpm) {
            0.0 // drive178: retail resistance below Min_RPM = rpm / Min_RPM Nm, i.e. nothing
        } else if tun.drive34 && self.gear >= 1 {
            self.engine_resistance(rpm_t) * self.params.engine.torque * self.gear_ratio().abs() * eff
        } else {
            0.0
        };
        let driven_share: f32 = self.wheels.iter().map(|w| w.axle.engine_torque).sum::<f32>().max(1e-3);

        // Steering, reduced with speed.
        let max_angle = self.params.steering.max_angle.to_radians();
        let k = (fwd_speed.abs() / self.params.steering.max_speed_steering.max(1.0)).clamp(0.0, 1.0);
        let k = k * k * (3.0 - 2.0 * k);
        let mut steer = input.steer.clamp(-1.0, 1.0) * max_angle * (1.0 + (tun.high_speed_steer_factor - 1.0) * k);
        // drive34: the table's Max_Speed_Steering is in the same units as Maximum_Speed (mph, decoded by
        // max_speed_scale; the old code read 45 as m/s = 162 km/h). Havok hkpVehicleDefaultSteering form
        // (the handling fields are the Havok vehicle kit's): full lock up to that speed, above it the
        // angle falls with (v_full / v)^2. Exponent GUESSED.
        if tun.drive34 {
            let v_full = (self.params.steering.max_speed_steering * tun.max_speed_scale).max(1.0);
            let v = fwd_speed.abs();
            let f = if v > v_full { (v_full / v).powi(2) } else { 1.0 };
            steer = input.steer.clamp(-1.0, 1.0) * max_angle * f;
        }

        // Gravity plus the table's extra gravity (always on: it is part of the
        // normal grounded load, roughly 3 g in total for most cars).
        let g_total = tun.gravity - self.params.extra_gravity.min(0.0) * tun.extra_gravity_scale;
        let mut force = Vec3::new(0.0, -g_total * self.mass, 0.0);
        // s35: the table's extra gravity (~2x g on top of real gravity) pulled the car straight down, so on a
        // slope it pulled downhill 3x as hard as real gravity: a standard car stalled at 10 deg and rolled back
        // at 15 deg with full throttle (tests/s35.rs). Grounded, the extra part now presses into the road
        // (along the mean contact normal) - same tyre load, no extra downhill pull. Airborne: world down.
        let extra_g = g_total - tun.gravity;
        if hill35_on() { force = Vec3::new(0.0, -tun.gravity * self.mass, 0.0); }
        // Suspension torque (unscaled) and tyre torque (scaled per axis by the
        // table torque factors).
        let mut torque = Vec3::ZERO;
        let mut tyre_torque = Vec3::ZERO;
        let com_world = self.position + self.rotation * self.com;

        // Pass 1: suspension rays.
        let mut hits: Vec<Option<RayHit>> = Vec::with_capacity(self.wheels.len());
        for w in &mut self.wheels {
            let steer_sign = if w.axle.reverse_steer { -1.0 } else { 1.0 };
            w.steer_angle = if w.axle.steers { steer * steer_sign } else { 0.0 };
            let travel = w.axle.spring_length.max(0.05);
            // Ray from the top of the suspension travel down through the tyre
            // (wheel centre = mount at half travel, GUESSED).
            let top = self.position + self.rotation * (w.mount + Vec3::Y * (travel * 0.5));
            let max = travel + w.radius;
            // The tyre is round: besides the centre ray, probe a little ahead
            // and behind (along the wheel heading) and lift each hit by how
            // far the tyre circle is above its bottom there. A curb ahead is
            // then met by the front of the tyre and the wheel rolls up onto
            // it, instead of the centre ray finding it only once the wheel
            // is already half inside the riser.
            let heading = self.rotation * Quat::from_rotation_y(w.steer_angle) * Vec3::Z;
            let mut hit = ground.raycast(top, -up, max);
            for k in [-0.6f32, 0.6] {
                let d = k * w.radius;
                let lift = w.radius - (w.radius * w.radius - d * d).max(0.0).sqrt();
                if let Some(h) = ground.raycast(top + heading * d, -up, max + lift) {
                    let eff = h.distance + lift;
                    if eff <= max && hit.as_ref().is_none_or(|c| eff < c.distance) {
                        hit = Some(RayHit { distance: eff, normal: h.normal });
                    }
                }
            }
            // drive37: RAM37 step filter. A wheel ray whose origin (top of the suspension travel) ends up just
            // above a wall / planter top hit that top at distance ~0 = full compression + bump stop in one 240 Hz
            // substep, and lost it again when the body dipped: the rammed traffic car was pumped 20-160 m into
            // the air (tests/ram37.rs: 0.45 m step, 4 m/s sideways). Ground more than RAM37_STEP above the
            // ground this wheel stood on in the previous substep is a wall for the tyre: keep riding the old
            // ground height (the chassis box / traffic wall guard stops the car). STILWATER_RAM37=0 = old.
            if ram37_on() {
                if let (Some(h), Some(g0)) = (hit.as_ref(), w.ground37) {
                    let gy = top.y - up.y * h.distance;
                    if gy > g0 + RAM37_STEP {
                        let d = (top.y - g0) / up.y.max(0.2);
                        hit = (d >= 0.0 && d <= max).then_some(RayHit { distance: d, normal: Vec3::Y });
                    }
                }
                w.ground37 = hit.as_ref().map(|h| top.y - up.y * h.distance);
            }
            match &hit {
                Some(h) => {
                    w.contact = true;
                    w.prev_compression = w.compression;
                    w.compression = (max - h.distance).clamp(0.0, travel);
                }
                None => {
                    w.contact = false;
                    w.prev_compression = 0.0;
                    w.compression = 0.0;
                }
            }
            hits.push(hit);
        }
        // Anti-roll bars: per axle, a compression difference between the
        // left and right wheel moves load from the more compressed wheel's
        // opposite side onto it (keeps the body flat in corners). INFERRED;
        // the tables have no anti-roll field.
        let mut roll_bar = vec![0.0f32; self.wheels.len()];
        for i in 0..self.wheels.len() {
            for j in (i + 1)..self.wheels.len() {
                let (a, b) = (&self.wheels[i], &self.wheels[j]);
                if a.axle_index != b.axle_index || a.left == b.left || !(a.contact || b.contact) {
                    continue;
                }
                // drive53: the Havok vehicle kit has no anti-roll bar (per-wheel spring/damper + Roll_Torque_Factor
                // only): handling53 drops the inferred bar so the body leans in corners.
                let ar = if tun.handling53 { 0.0 } else { tun.anti_roll };
                let stiff = ar * 0.5 * (a.axle.spring_strength + b.axle.spring_strength) * spring_mass;
                let f = stiff * (a.compression - b.compression);
                roll_bar[i] += f;
                roll_bar[j] -= f;
            }
        }

        if hill35_on() {
            let mut n_sum = Vec3::ZERO;
            for h in hits.iter().flatten() { if h.normal.y > 0.7 { n_sum += h.normal; } }
            let dir = if n_sum.length_squared() > 1e-6 { -n_sum.normalize() } else { Vec3::NEG_Y };
            force += dir * extra_g * self.mass;
        }
        // drive53: grip calibrated to the retail AI_Max_Radial_Accel (looks measured per car, 18-34 m/s2): the
        // old model reached mean(Wheel_Friction) * (g + Extra_Gravity) = 13 m/s2 for standard08 (retail 23) and
        // the front tyres ploughed at 30-40 deg slip. Scale = target / (mean friction * total gravity), never
        // below 1; front/rear balance from the table. No AI field = 1 (old).
        let grip53 = if tun.handling53 {
            let mean_mu = self.wheels.iter().map(|w| w.axle.friction).sum::<f32>() / nwheels;
            self.params.ai_max_radial_accel.filter(|a| *a > 1.0).map_or(1.0, |a| (a / (mean_mu.max(0.05) * g_total)).clamp(1.0, 3.0))
        } else {
            1.0
        };
        // drive53: brakes = literal Havok torque / radius (brake_scale 1): sum(Wheel_Braking_Torque) / r / mass
        // matches the retail AI_Max_Braking_Decel within ~10 % (sports05 10.9 vs 11.19, police01 13.0 vs 13.93,
        // suv luxury01 11.1 vs 11.5); the old 2.0 stopped cars at 16-22 m/s2.
        let brake_scale = if tun.handling53 { 1.0 } else { tun.brake_scale };
        // drive178: retail handbrake logic (sub_823BB068 -> 825873F0 burnout, 82584288 drift state).
        let brake_pedal = brake > 0.0;
        let ebrake = input.handbrake;
        let (mut handbrake, mut burn178) = (ebrake, false);
        if m178 & 8 != 0 {
            let s = &mut self.st178;
            s.grip_t = (s.grip_t - dt).max(0.0);
            let want = ebrake && throttle > 0.0 && self.gear >= 1 && self.params.burnout_possible && (s.burn || fwd_speed.abs() < BURN178[0]);
            if want {
                if !s.burn { s.burn_t = 0.0; s.grip_t = 0.0; }
                s.burn = true;
                s.burn_t += dt;
                handbrake = false; // the burnout releases the handbrake
            } else if s.burn {
                s.burn = false;
                s.grip_t = BURN178[2];
                if !ebrake && throttle > 0.0 && s.burn_t >= BURN178[3] {
                    s.launches += 1;
                    let f = self.rotation * Vec3::Z;
                    self.velocity += f * BURN178[4];
                }
            }
            burn178 = s.burn;
            let yaw = self.angular_velocity.dot(up);
            let grounded = hits.iter().any(|h| h.is_some());
            if !grounded || !self.params.drifting_possible { s.drift = false; }
            else if s.drift {
                if speed < DRIFT178[0] || yaw.abs() < DRIFT178[2] || (s.drift_rate != 0.0 && s.drift_rate.signum() != yaw.signum()) { s.drift = false; }
            } else if handbrake && speed >= DRIFT178[1] && yaw.abs() >= DRIFT178[3] { s.drift = true; }
            s.drift_rate = if s.drift { yaw } else { 0.0 };
            if burn178 && input.steer != 0.0 {
                // sub_82584508: donut - steering turns the car while the driven tyres spin
                let t = input.steer.clamp(-1.0, 1.0);
                if yaw * t.signum() < t.abs() * BURN178[5] { self.angular_velocity += up * (t * BURN178[6] * dt); }
            }
        }
        // Pass 2: forces.
        let mut any_contact = false;
        let mut drifting = false; // car33
        let mut tyre_sum = Vec3::ZERO; // car33
        let donut141 = donut141_on() && tun.handling53 && m178 & 8 == 0; // car141: player cars only // drive178: retail burnout instead
        let mut spin141 = 0.0f32;
        for (i, w) in self.wheels.iter_mut().enumerate() {
            let Some(hit) = hits[i].as_ref() else {
                w.slip141 = 0.0;
                w.normal_force = 0.0;
                w.spin_speed *= (60.0 * 0.99_f32.ln() * dt).exp(); // motion13: was 0.99 per update (60 Hz)
                w.spin_angle += w.spin_speed * dt;
                continue;
            };
            any_contact = true;
            let travel = w.axle.spring_length.max(0.05);
            let top = self.position + self.rotation * (w.mount + Vec3::Y * (travel * 0.5));
            let mut comp_vel = (w.compression - w.prev_compression) / dt;
            // drive37: RAM37 - a wheel ray that flips between a wall / planter top and the road below changes the
            // compression by the whole travel in one 240 Hz substep (comp_vel ~70 m/s); with the asymmetric
            // compression / expansion damping that pumped the car up (rammed AI car launched 20 m up at 3 m/s,
            // stood on its nose). A damper never sees more than RAM37_COMP_VEL (GUESSED). STILWATER_RAM37=0 = old.
            if ram37_on() { comp_vel = comp_vel.clamp(-RAM37_COMP_VEL, RAM37_COMP_VEL); }
            let damp = if comp_vel >= 0.0 { w.axle.damp_compression } else { w.axle.damp_expansion };
            let spring = w.axle.spring_strength * spring_mass * w.compression + damp * spring_mass * comp_vel + roll_bar[i];
            // Bump stop: past full compression the spring alone cannot hold
            // the car, add a stiff stop over the last 10% of travel.
            let stop_zone = travel * 0.9;
            let bump = if w.compression > stop_zone { (w.compression - stop_zone) * w.axle.spring_strength * spring_mass * 10.0 } else { 0.0 };
            let normal_force = (spring + bump).max(0.0);
            w.normal_force = normal_force;
            let contact = top - up * hit.distance;
            let r = contact - com_world;
            let v = self.velocity + self.angular_velocity.cross(r);
            // Tyre frame on the ground plane. A curb lip / edge can return a
            // near-vertical normal: treat that contact as level ground.
            let n = if hit.normal.y > 0.7 { hit.normal } else { Vec3::Y };
            let heading = self.rotation * Quat::from_rotation_y(w.steer_angle) * Vec3::Z;
            let fwd = (heading - n * heading.dot(n)).normalize_or_zero();
            let side = n.cross(fwd).normalize_or_zero();
            let v_long = v.dot(fwd);
            let v_lat = v.dot(side);
            // Grip: Wheel_Friction is the friction coefficient; Wheel_Max_Friction
            // caps it (GUESSED reading of the Havok-style pair).
            let mu = (w.axle.friction * tun.friction_scale).clamp(tun.grip_min, w.axle.max_friction.min(tun.grip_max).max(tun.grip_min));
            let mu = if tun.handling53 { (w.axle.friction * tun.friction_scale * grip53).clamp(tun.grip_min, w.axle.max_friction.max(tun.grip_min)) } else { mu }; // drive53
            let locked178 = m178 & 8 != 0 && handbrake && w.axle.handbrake; // drive178
            let mu = if m178 & 4 != 0 {
                // drive178 VERIFIED sub_826806B8: friction grows with the slide speed up to Wheel_Max_Friction.
                let slide = if locked178 { Vec2::new(v_long, v_lat).length() } else { v_lat.abs() };
                (w.axle.friction + self.params.viscosity_friction.max(0.0) * slide).min(w.axle.max_friction).max(0.0)
            } else { mu };
            // drive178 VERIFIED sub_825846A8: burnout = 5 % friction on the driven wheels, back to full within a second after it.
            let mu = if m178 & 8 != 0 && w.axle.engine_torque > 0.0 {
                mu * if burn178 { BURN178[1] } else { 1.0 - (1.0 - BURN178[1]) * (self.st178.grip_t / BURN178[2]).clamp(0.0, 1.0) }
            } else { mu };
            let grip = mu * normal_force;
            // Longitudinal: drive, brakes, rolling resistance.
            let share = w.axle.engine_torque / driven_share;
            let mut f_long = drive_total * share / w.radius;
            if engine_res > 0.0 && v_long.abs() > 0.5 && !(handbrake && w.axle.handbrake) {
                f_long -= (engine_res * share / w.radius).min(v_long.abs() * sprung / dt) * v_long.signum(); // drive34
            }
            let mut brake_torque = brake * w.axle.braking_torque;
            // car141 DONUT141: rear driven tyre under throttle at low speed with steer (or the handbrake) = burnout: it spins,
            // keeps pushing forward with kinetic friction and loses most of its side grip; a held slide (> 12 deg) under throttle
            // keeps sliding. s = 0..1.
            let rear_driven = donut141 && share > 0.0 && !w.axle.steers && self.gear >= 1;
            let burn = if rear_driven && throttle > 0.5 {
                let low = (1.0 - v_long.abs() / 13.0).clamp(0.0, 1.0);
                let want = (input.steer.abs() * 1.6).clamp(0.0, 1.0).max(if input.handbrake { 1.0 } else { 0.0 });
                ((throttle - 0.5) * 2.0).min(1.0) * low * want
            } else { 0.0 };
            let held = if rear_driven && throttle > 0.5 && v_long.abs() > 5.0 && (v_lat.abs() / v_long.abs()) > 12f32.to_radians().tan() { 0.45 * throttle } else { 0.0 };
            spin141 = spin141.max(burn);
            let locked = handbrake && w.axle.handbrake && burn < 0.2;
            if locked && !tun.drive33 {
                brake_torque += w.axle.braking_torque.max(2000.0);
            }
            // Brake force opposes rolling, never exceeding what stops the wheel
            // within this step.
            let stop_force = v_long.abs() * sprung / dt;
            let f_brake = (brake_torque * brake_scale / w.radius).min(stop_force) * -v_long.signum();
            // drive178: retail has no rolling resistance; kept below walking pace so a car left alone comes to rest (GUESSED).
            let roll = if m178 & 1 != 0 && v_long.abs() > 1.5 { 0.0 } else { tun.rolling_resistance };
            f_long += f_brake - roll * normal_force * v_long.signum() * (v_long.abs() > 0.05) as u8 as f32;
            // Lateral: proportional to slip velocity up to full grip; a locked
            // handbrake wheel keeps only a third of its side grip.
            let lat_grip = if locked { grip * 0.35 } else { grip };
            let lat_grip = lat_grip * (1.0 - (0.78 * burn).max(held)); // car141 DONUT141
            if burn > 0.0 { f_long = f_long.max(grip * 0.7 * burn); } // car141: spinning tyre pushes with kinetic friction
            let slip_full = if tun.handling53 { (v_long.abs() * SLIP53_DEG.to_radians().tan()).max(SLIP53_MIN) } else { tun.lateral_slip_full }; // drive53
            let mut f_lat = -(v_lat / slip_full).clamp(-1.0, 1.0) * lat_grip;
            if m178 & 4 != 0 { // drive178: the retail solver holds the tyre sideways (no slip curve) up to the friction limit
                f_lat = (-v_lat * sprung * HOLD178 / dt).clamp(-lat_grip, lat_grip);
                if locked178 { f_lat = 0.0; } // replaced by the sliding force below
            }
            // Never more lateral force than cancels the slip this step.
            f_lat = f_lat.clamp(-v_lat.abs() * sprung / dt, v_lat.abs() * sprung / dt);
            // Friction circle.
            let total = (f_long * f_long + f_lat * f_lat).sqrt();
            let wheelspin = total > grip && total > 0.0 && f_long.abs() > f_lat.abs();
            if total > grip && total > 0.0 {
                f_long *= grip / total;
                f_lat *= grip / total;
            }
            // car33: a handbrake-locked tyre slides: kinetic friction against its slip velocity
            // (no brake torque, no separate lateral rule), so the tail steps out and the car
            // keeps its speed instead of stopping as if braked.
            if locked && tun.drive33 {
                let slip = Vec2::new(v_long, v_lat);
                let sl = slip.length();
                let kin = grip * if m178 & 8 != 0 { 1.0 } else { LOCKED_SLIDE }; // drive178: blocked wheel = full friction against the slide
                let f = if sl > 1e-3 { -slip / sl * kin.min(sl * sprung / dt) } else { Vec2::ZERO };
                f_long = f.x;
                f_lat = f.y;
                drifting = true;
            }
            if tun.drive33 && !w.axle.steers && v_lat.abs() > 2.5 && v_long.abs() > 5.0 {
                drifting = true;
            }
            if burn > 0.1 || held > 0.0 { drifting = true; } // car141
            if burn178 && share > 0.0 { drifting = true; } // drive178
            // car141 SKID141: slide speed of the contact patch (locked: whole slip; spinning: burnout spin; sideways beyond the grip slip)
            w.slip141 = if locked { Vec2::new(v_long, v_lat).length() } else { (v_lat.abs() - slip_full * 2.0).max(0.0) + burn * 8.0 };
            if burn178 && share > 0.0 { w.slip141 = 8.0; } // drive178: burnout smoke + skid marks
            else if m178 & 4 != 0 && !locked { w.slip141 = (v_lat.abs() - 1.5).max(0.0); } // drive178: this model only slides past the friction limit
            // Along the contact normal (along the chassis axis, a car at rest
            // with a little pitch was pushed sideways and crept).
            let f_susp = n * normal_force;
            let f_tyre = fwd * f_long + side * f_lat;
            tyre_sum += f_tyre; // car33
            force += f_susp + f_tyre;
            torque += r.cross(f_susp);
            tyre_torque += r.cross(f_tyre);
            // Wheel spin follows the road speed; locked wheels stop, a wheel
            // at its traction limit under power spins a little faster (visual).
            w.spin_speed = if locked {
                0.0
            } else if burn > 0.1 || (burn178 && share > 0.0) {
                v_long / w.radius + 25.0 * if burn178 { 1.0 } else { burn } // car141: burnout spin (visual)
            } else if wheelspin && throttle > 0.5 && share > 0.0 {
                v_long / w.radius + 6.0 * f_long.signum()
            } else {
                v_long / w.radius
            };
            w.spin_angle += w.spin_speed * dt;
        }
        // car33: drifting (handbrake or rear tyres sliding sideways) conserves speed: give back
        // `Drifting_Conserve_Speed_Factor` (vehicles.xtbl, 0.25 for sports05) of the tyre force that
        // slows the car, along the car's heading. GUESSED reading of the retail field.
        if m178 & 8 != 0 {
            // drive178 VERIFIED (end of sub_82585380): while drifting under throttle without the brake, the speed over the ground after
            // the tyre forces = after + (before - after) x Drifting_Conserve_Speed_Factor, along the direction of travel.
            if self.st178.drift && throttle > 0.0 && !brake_pedal {
                let flat = |v: Vec3| v - up * v.dot(up);
                let before = flat(self.velocity).length();
                let a = flat(self.velocity + tyre_sum / self.mass * dt);
                let after = a.length();
                if after > 0.01 {
                    let k = self.params.drifting_conserve_speed.clamp(0.0, 1.0);
                    self.velocity += a / after * ((before - after) * k);
                }
            }
        } else if tun.drive33 && drifting && speed > 4.0 {
            let vhat = self.velocity / speed;
            let slowing = (-tyre_sum.dot(vhat)).max(0.0);
            let fwd = self.forward();
            let fwd = (fwd - up * fwd.dot(up)).normalize_or_zero() * fwd_speed.signum();
            force += fwd * slowing * self.params.drifting_conserve_speed.clamp(0.0, 0.9);
        }
        // car141 DONUT141: yaw assist toward the steer while the rear tyres spin (front tyres alone pivot the car too slowly
        // on our grip model): up to 2.8 rad/s, 6 rad/s2 (GUESSED), only adds, never brakes a faster spin.
        if spin141 > 0.05 && any_contact && input.steer.abs() > 0.1 {
            let target = input.steer.clamp(-1.0, 1.0) * 2.8 * spin141;
            let wy = self.angular_velocity.dot(up);
            let d = target - wy;
            if d * target.signum() > 0.0 { self.angular_velocity += up * d.signum() * (6.0 * dt).min(d.abs()); }
        }
        // Aerodynamic drag + lift (negative lift = downforce, only with
        // wheels on the ground so jumps are not pinned down).
        let q = 0.5 * self.params.air_density * self.params.frontal_area * speed;
        force -= self.velocity * q * self.params.drag_coefficient;
        if any_contact {
            force += up * (q * speed * self.params.lift_coefficient);
        }
        force -= self.velocity * self.params.viscosity_friction * self.mass * 0.02;

        // Tyre torque factors in body space (x = pitch, y = yaw, z = roll).
        let lt = self.rotation.inverse() * tyre_torque;
        let lt = Vec3::new(
            lt.x * self.params.pitch_torque_factor.max(0.05),
            lt.y * self.params.yaw_torque_factor.max(0.05),
            lt.z * self.params.roll_torque_factor.max(0.05),
        );
        // drive135 DRIVE135 (#64): retail SR1 Roll/Pitch/Yaw_Unit_Inertia are Havok hkpVehicleData chassis UNIT inertias
        // (xtbl 'rotation inertia ... for a car of the mass 1 kg'; recomp sub_82529DE0 copies info +736/740/744 into the
        // vehicle data, sub_82670040 = hkpVehicleData::init builds TF / UI x 1/mass per axis = the friction-solver
        // inverse inertia - VERIFIED). The tyre (friction) torques therefore turn the car through UI x mass, not through
        // the body's box inertia x UI (that made yaw ~2.4x too sluggish, roll ~2x too strong). Suspension torques keep
        // the body inertia (shape based in Havok, ours a GUESSED box). Player (handling53) cars only.
        let lt = if tun.handling53 && drive135_on() {
            let p = &self.params;
            let ui = Vec3::new(p.pitch_unit_inertia, p.yaw_unit_inertia, p.roll_unit_inertia).max(Vec3::splat(0.05)) * self.mass;
            lt * self.inertia / ui
        } else {
            lt
        };
        let local_t = self.rotation.inverse() * torque + lt;
        // Integrate.
        self.velocity += force / self.mass * dt;
        let local_w = self.rotation.inverse() * self.angular_velocity;
        let local_w = local_w + local_t / self.inertia * dt;
        let damping = (1.0 - self.params.normal_spin_damping.clamp(0.0, 10.0) * 0.1 * dt).max(0.0);
        // drive53: SPIN53 - retail vehicle_defaults.xtbl documents Normal_Spin_Damping as Havok angular damping
        // ("Havok says good values are between 0.5 and 1.5"; retail cars 2) and Collision_Spin_Damping (5) used when
        // the car spins faster than Collision_Spin_Threshold deg/s (230) = 'collision mode, gamey: more damping,
        // better control'. The old factor 0.1 made it 10x weaker and collision mode did not exist. Havok form
        // w *= 1 / (1 + dt * d).
        let damping = if tun.handling53 && spin53_on() {
            let fast = self.angular_velocity.length().to_degrees() > self.params.collision_spin_threshold.max(1.0);
            let d = if fast { self.params.collision_spin_damping } else { self.params.normal_spin_damping };
            1.0 / (1.0 + dt * d.clamp(0.0, 20.0))
        } else {
            damping
        };
        // drive178 VERIFIED sub_826719E0 (Havok default velocity damper): spin x max(0, 1 - dt x damping).
        let damping = if m178 & 2 != 0 {
            let fast = self.angular_velocity.length().to_degrees() > self.params.collision_spin_threshold.max(1.0);
            (1.0 - dt * if fast { self.params.collision_spin_damping } else { self.params.normal_spin_damping }.max(0.0)).max(0.0)
        } else {
            damping
        };
        self.angular_velocity = self.rotation * (local_w * damping);
        // Keep the centre of mass fixed while rotating about it.
        let com_before = self.position + self.rotation * self.com;
        let com_after = com_before + self.velocity * dt;
        let angle = self.angular_velocity.length() * dt;
        if angle > 1e-9 {
            let dq = Quat::from_axis_angle(self.angular_velocity.normalize(), angle);
            self.rotation = (dq * self.rotation).normalize();
        }
        self.position = com_after - self.rotation * self.com;
    }

    /// Body-space transform of wheel `i` for rendering: suspension travel,
    /// steering and spin applied to the wheel part's rest pose.
    pub fn wheel_offset(&self, i: usize) -> glam::Affine3A {
        let Some(w) = self.wheels.get(i) else { return glam::Affine3A::IDENTITY };
        let travel = w.axle.spring_length.max(0.05);
        let lift = w.compression - 0.5 * travel;
        glam::Affine3A::from_translation(w.mount + Vec3::Y * lift)
            * glam::Affine3A::from_quat(Quat::from_rotation_y(w.steer_angle) * Quat::from_rotation_x(w.spin_angle))
            * glam::Affine3A::from_translation(-w.mount)
    }
}
