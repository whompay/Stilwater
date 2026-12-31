// SPDX-License-Identifier: Apache-2.0
//! bike42: arcade two-wheel motorcycle model (Saints Row 2 bikes).
//!
//! NOT the retail equation set (not recovered). A kinematic "bicycle" model tuned from the retail
//! `<name>_veh.xtbl` values (VERIFIED present: Mass, Maximum_Speed, Engine/Torque, gear ratios,
//! Steering/Max_Steering_Angle, Max_Speed_Steering, Vehicle_Type/Motorcycle/Leaning/*,
//! Turn_Speed_Multiplier, Motorcycle/Max_Steering_Angle). How each value is USED is GUESSED:
//! - `Maximum_Speed` mph (same reading as the car sim).
//! - steering angle = input x lerp(Steering/Max_Steering_Angle, Motorcycle/Max_Steering_Angle,
//!   speed / Max_Speed_Steering mph); yaw rate = v tan(angle) / wheelbase, lateral accel capped at
//!   `0.4 * Turn_Speed_Multiplier * mean(Wheel_Friction) * g`.
//! - lean = Max_Lean_Angle x (lateral accel / cap), moved at Max_Lean_Speed (deg/s) outwards and
//!   Max_Return_Speed (deg/s) back, slowed inside Lean_Damp_Angle / Return_Damp_Angle.
//! - ridden: always upright-stable (no tip-over at rest, like SR2). Abandoned: below
//!   [`KICKSTAND_SPEED`] it stands on a kickstand lean; faster it rolls on, then tips over as an
//!   inverted pendulum and slides on its side to a stop (all GUESSED).
//! - a forward wall ray stops the bike; above [`CRASH_SPEED`] the step reports [`BikeEvent::Crash`]
//!   (the game throws the rider off - GUESSED threshold).
//!
//! FPS independent: `step` sub-steps at <= 1/120 s. Coordinates: ENGINE space (Y up, bike front +Z,
//! left +X); yaw 0 = facing +Z, yaw > 0 turns left (towards +X). Steering input > 0 = left, lean > 0 = left.
//! The body origin is on the ground, midway between the wheel contact points.

use glam::{Mat4, Quat, Vec3};

use crate::sim::Ground;

const G: f32 = 9.81;
const MPH: f32 = 0.44704;
/// Abandoned slower than this (m/s) -> kickstand; faster -> it falls (GUESSED).
pub const KICKSTAND_SPEED: f32 = 2.0;
/// Hitting a wall faster than this (m/s) throws the rider off (GUESSED, ~29 km/h).
pub const CRASH_SPEED: f32 = 8.0;
/// Kickstand lean (rad, > 0 = left side, GUESSED 8 deg).
pub const KICKSTAND_LEAN: f32 = 0.14;
/// A bike lying on its side rests at this lean (rad, GUESSED 78 deg: bars and pegs hold it up).
pub const DOWN_LEAN: f32 = 1.36;
const MAX_SUBSTEP: f32 = 1.0 / 120.0;

// bike55 steer55 model (STILWATER_BIKESTEER55, default ON, =0 = bike42 model). Measured (test bike55_measure) why the
// bike42 model was hard to ride: yaw rate = v tan(steer)/wb hit the lateral cap at ~20 % input above 10 m/s, so every
// key tap / stick nudge turned at FULL rate (bang-bang), and the lean (60 deg/s) trailed the turn by ~0.5 s.
// steer55: input is proportional over its whole range (yaw target = input x yaw_max55(v)), the yaw rate follows with a
// first-order lag STEER55_TAU, the lean follows the real lateral accel at STEER55_LEAN_GAIN x retail Max_Lean_Speed.
/// Turn-in time constant (s, GUESSED).
pub const STEER55_TAU: f32 = 0.05; // job 6502 variants: 0.12 left 13 deg of turn after letting go at 15 m/s, 0.05 = 4 deg
/// bike55: lean (rad, > 0 = left) of a ridden bike at a standstill, onto the rider's down foot (GUESSED 5 deg).
pub const STOP_LEAN55: f32 = 0.087;
/// bike55: stoppie (endo) angle cap (rad, GUESSED 25 deg): the retail Wheelie Balance angle (45 deg) as a stoppie put the
/// rear wheel 1 m up (job 6516 w1_20-22); retail endo angle NOT FOUND.
pub const STOPPIE55: f32 = 0.436;
/// Absolute yaw-rate cap (rad/s, GUESSED ~92 deg/s): the 50 deg front-wheel geometry alone spun the bike at 145-170 deg/s
/// at 5 m/s (twitchy at walking pace).
pub const STEER55_WCAP: f32 = 1.6;
/// Multiplier on retail Max_Lean_Speed / Max_Return_Speed (deg/s) for the steer55 lean (GUESSED: x1 lagged the turn).
pub const STEER55_LEAN_GAIN: f32 = 2.0;
/// Fraction of AI_Max_Radial_Accel used as the player's lateral cap (GUESSED).
pub const STEER55_RADIAL: f32 = 0.8;
static STEER55: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// bike55: choose the steering model for bikes created from now on (game: STILWATER_BIKESTEER55, default ON).
pub fn set_steer55(on: bool) {
    STEER55.store(on, std::sync::atomic::Ordering::Relaxed);
}
pub fn steer55_default() -> bool {
    STEER55.load(std::sync::atomic::Ordering::Relaxed)
}

/// bike55: digital (keyboard / d-pad) steer ramp, shared by the game and the tests. `want` -1/0/1, returns the new
/// steer value. bike42 (`new55` false): 3/s towards a key, 6/s back / across. steer55: 5/s towards, 20/s back (GUESSED, job 6502: crisp release).
pub fn key_steer55(cur: f32, want: f32, dt: f32, new55: bool) -> f32 {
    let back = want == 0.0 || want * cur < 0.0;
    let rate = match (new55, back) {
        (false, true) => 6.0,
        (false, false) => 3.0,
        (true, true) => 20.0,
        (true, false) => 5.0,
    };
    cur + (want - cur).clamp(-rate * dt, rate * dt)
}

/// bike55: analog stick x (> 0 = left) -> steer input: 0.10 dead zone, then |x|^1.5 for fine control near centre (GUESSED).
pub fn pad_steer55(x: f32) -> f32 {
    let a = ((x.abs() - 0.10) / 0.90).clamp(0.0, 1.0);
    a.powf(1.5).copysign(x)
}

/// Tuning of one bike, SI units (radians, m/s, m).
#[derive(Clone, Debug, PartialEq)]
pub struct BikeParams {
    pub name: String,
    pub mass: f32,
    /// Top speed (m/s).
    pub max_speed: f32,
    /// Throttle acceleration from rest (m/s^2).
    pub accel: f32,
    /// Full brake deceleration (m/s^2).
    pub brake: f32,
    /// Steering angle at low speed / at high speed (rad).
    pub steer_low: f32,
    pub steer_high: f32,
    /// Speed where steering reaches `steer_high` (m/s).
    pub steer_speed: f32,
    /// Lateral acceleration cap (m/s^2).
    pub max_lateral: f32,
    pub max_lean: f32,
    /// rad/s
    pub lean_speed: f32,
    pub return_speed: f32,
    pub lean_damp: f32,
    pub return_damp: f32,
    pub wheelbase: f32,
    pub wheel_radius: f32,
    /// Centre of mass height above the ground (pendulum length when falling).
    pub com_height: f32,
    /// Speed-proportional drag (1/s), from Viscosity_Friction.
    pub drag: f32,
    /// Retail rider clip set (`Character_Animation_Set`), e.g. anim_moto_rocket.
    pub anim_set: Option<String>,
    /// bike55: retail `AI_Max_Radial_Accel` (m/s^2, 20..28.9 on the 9 bikes) - the turn cap of the steer55 model.
    pub radial: Option<f32>,
}

impl Default for BikeParams {
    /// bike_standard01 (Shard) retail values run through the GUESSED conversions.
    fn default() -> Self {
        Self::from_values("bike_standard01", None, None, None, None, &[], None, None, None, None, None, None, None, None, None, None, &[])
    }
}

impl BikeParams {
    /// Build from the retail fields (None = bike_standard01 value). Angles in degrees, speeds mph,
    /// lean speeds deg/s, as written in the table.
    #[allow(clippy::too_many_arguments)]
    pub fn from_values(
        name: &str,
        mass: Option<f32>,
        max_speed_mph: Option<f32>,
        torque: Option<f32>,
        diff_ratio: Option<f32>,
        gears: &[f32],
        steer_deg: Option<f32>,
        steer_speed_mph: Option<f32>,
        moto_steer_deg: Option<f32>,
        lean_deg: Option<f32>,
        lean_speed: Option<f32>,
        return_speed: Option<f32>,
        lean_damp: Option<f32>,
        return_damp: Option<f32>,
        turn_mult: Option<f32>,
        viscosity: Option<f32>,
        friction: &[f32],
    ) -> Self {
        let mass = mass.unwrap_or(350.0).max(50.0);
        let wheel_radius = 0.33;
        let first = gears.first().copied().unwrap_or(3.5);
        // Wheel force of first gear, 70 % driveline efficiency (GUESSED), capped to 9 m/s^2 (arcade).
        let accel = (torque.unwrap_or(75.0) * first * diff_ratio.unwrap_or(4.5) * 0.7 / wheel_radius / mass).clamp(2.0, 9.0);
        let mu = if friction.is_empty() { 0.6 } else { friction.iter().sum::<f32>() / friction.len() as f32 };
        Self {
            name: name.to_string(),
            mass,
            max_speed: max_speed_mph.unwrap_or(70.0).max(5.0) * MPH,
            accel,
            brake: 10.0,
            steer_low: steer_deg.unwrap_or(50.0).to_radians(),
            steer_high: moto_steer_deg.unwrap_or(12.0).to_radians(),
            steer_speed: steer_speed_mph.unwrap_or(50.0).max(1.0) * MPH,
            max_lateral: (0.4 * turn_mult.unwrap_or(3.8) * mu * G).clamp(3.0, 15.0),
            max_lean: lean_deg.unwrap_or(30.0).clamp(5.0, 60.0).to_radians(),
            lean_speed: lean_speed.unwrap_or(50.0).max(1.0).to_radians(),
            return_speed: return_speed.unwrap_or(55.0).max(1.0).to_radians(),
            lean_damp: lean_damp.unwrap_or(1.0).max(0.01).to_radians(),
            return_damp: return_damp.unwrap_or(1.0).max(0.01).to_radians(),
            wheelbase: 1.5,
            wheel_radius,
            com_height: 0.6,
            drag: viscosity.unwrap_or(0.075).max(0.0) * 0.5,
            anim_set: None,
            radial: None, // bike55
        }
    }

    /// From the SR2 tables (merged handling + the `_veh.xtbl` motorcycle block).
    pub fn from_sr2(v: &sr_formats::sr2_tables::Sr2Vehicle) -> Self {
        let h = &v.handling;
        let m = v.motorcycle().unwrap_or_default();
        let friction: Vec<f32> = h.axles.iter().filter_map(|a| a.friction).collect();
        let mut p = Self::from_values(
            &v.name,
            h.mass,
            h.max_speed,
            h.torque,
            h.diff_gear_ratio,
            &h.gear_ratios,
            h.max_steering_angle,
            h.max_speed_steering,
            m.max_steering_angle,
            m.max_lean_angle,
            m.max_lean_speed,
            m.max_return_speed,
            m.lean_damp_angle,
            m.return_damp_angle,
            m.turn_speed_multiplier,
            h.viscosity_friction,
            &friction,
        );
        p.anim_set = m.anim_set;
        p.radial = h.ai_max_radial_accel; // bike55
        p
    }

    /// bike55: lateral acceleration cap of the steer55 model (m/s^2): STEER55_RADIAL x retail AI_Max_Radial_Accel
    /// (the AI corners at that value, so the player bike may too - use GUESSED), else the bike42 cap.
    pub fn lat55(&self) -> f32 {
        self.radial.map_or(self.max_lateral, |r| (r * STEER55_RADIAL).clamp(6.0, 30.0)).max(self.max_lateral)
    }

    /// bike55: steer input that turns like a front-wheel angle `delta` (rad) at `speed` (AI pure pursuit). bike42 model:
    /// delta / steer_limit; steer55: the geometric yaw rate over yaw_max55.
    pub fn steer_for_angle(&self, delta: f32, speed: f32) -> f32 {
        if steer55_default() {
            let v = speed.abs();
            let w = v * delta.tan() / self.wheelbase.max(0.5);
            (w / self.yaw_max55(v).max(1e-3)).clamp(-1.0, 1.0)
        } else {
            (delta / self.steer_limit(speed).max(0.05)).clamp(-1.0, 1.0)
        }
    }

    /// bike55: yaw rate (rad/s) of full steering at `speed`: the front-wheel geometry v tan(steer_limit) / wheelbase at low
    /// speed, the lateral cap lat55 / v above it.
    pub fn yaw_max55(&self, speed: f32) -> f32 {
        let v = speed.abs();
        let geo = v * self.steer_limit(v).tan() / self.wheelbase.max(0.5);
        geo.min(self.lat55() / v.max(0.1)).min(STEER55_WCAP)
    }

    /// Steering angle at `speed` for full input.
    pub fn steer_limit(&self, speed: f32) -> f32 {
        let t = (speed.abs() / self.steer_speed).clamp(0.0, 1.0);
        self.steer_low + (self.steer_high - self.steer_low) * t
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BikeControls {
    /// -1..1 (< 0 = brake, then reverse when stopped).
    pub throttle: f32,
    /// 0..1
    pub brake: f32,
    /// -1..1, > 0 = left.
    pub steer: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BikeState {
    /// Rider on board: balanced.
    Ridden,
    /// No rider, standing on the kickstand.
    Parked,
    /// No rider, rolling and tipping over.
    Falling,
    /// Lying on its side.
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BikeEvent {
    /// Hit a wall at this speed (m/s) above [`CRASH_SPEED`] while ridden.
    Crash(f32),
    /// Fell over (no rider).
    FellOver,
    /// bike53: touched down after being airborne: (downward speed m/s, ground speed along the bike m/s).
    Landed(f32, f32),
}

#[derive(Clone, Debug)]
pub struct BikeSim {
    /// bike124 WHEELIE124: seconds the current wheelie has been held; lock = held past the decay, wait for the key release.
    pub trick_t124: f32,
    pub trick_lock124: bool,
    pub params: BikeParams,
    pub state: BikeState,
    /// Ground point midway between the contact patches.
    pub position: Vec3,
    pub yaw: f32,
    /// Nose-up pitch (rad), follows the ground.
    pub pitch: f32,
    /// > 0 = left.
    pub lean: f32,
    lean_rate: f32,
    /// Signed forward speed (m/s).
    pub speed: f32,
    pub vertical_speed: f32,
    /// Horizontal velocity while airborne / sliding.
    pub air_velocity: Vec3,
    pub grounded: bool,
    /// Current front wheel steer angle (rad, > 0 = left).
    pub steer_angle: f32,
    pub wheel_spin: f32,
    /// Yaw rate of the last sub-step (rad/s).
    pub yaw_rate: f32,
    /// bike53: rider's fore/aft lean input this frame (+1 = lean back -> wheelie, -1 = lean forward -> stoppie).
    pub trick_input: f32,
    /// bike53: wheelie (> 0, about the rear contact) / stoppie (< 0, about the front contact) angle (rad).
    pub trick_pitch: f32,
    /// bike53: retail Wheelie/Endo parameters of this bike.
    pub wheelie: WheelieParams,
    /// bike55: steer55 model on (set from [`set_steer55`] at creation).
    pub steer55: bool,
    /// bike55: smoothed yaw rate of the steer55 model (rad/s).
    w55: f32,
    /// bike55: turn-in time constant (s), default STEER55_TAU.
    pub tau55: f32,
    /// bike55 STOPLEAN55: lean (rad, > 0 = left) a ridden bike rests at when stopped; the game sets it per bike so the
    /// stopped clip's down foot reaches the road (tall dirt bike seat 0.99 m). Default STOP_LEAN55.
    pub stop_lean55: f32,
}

/// bike53: SR2 `Wheelie` block (vehicle_defaults.xtbl Motorcycle_Defaults / bike_*_veh.xtbl, cx5_bike53_bike_wheelie53).
/// How the game USES them is GUESSED (see [`BikeSim::trick`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelieParams {
    /// Balance_Angle (rad).
    pub balance: f32,
    /// Balance_Range (input fraction beyond the balance point).
    pub range: f32,
    /// Max_Wheelie_Speed (rad/s).
    pub max_speed: f32,
    /// Wheelie_Damp_Angle (rad).
    pub damp: f32,
    /// Unbalancing_Accel (rad/s^2).
    pub unbalance: f32,
}

impl Default for WheelieParams {
    /// Motorcycle_Defaults/Wheelie: 45 deg, 0.25, 360 deg/s, 2 deg, 360 deg/s^2 (decay 20 s not used).
    fn default() -> Self {
        WheelieParams { balance: 45f32.to_radians(), range: 0.25, max_speed: 360f32.to_radians(), damp: 2f32.to_radians(), unbalance: 360f32.to_radians() }
    }
}

impl WheelieParams {
    /// Retail per-bike rows (bike_<name>_veh.xtbl Wheelie: angle / range / deg/s / damp / deg/s^2); chopper01 has none.
    pub fn for_bike(name: &str) -> WheelieParams {
        let r = |a: f32, rg: f32, s: f32, d: f32, u: f32| WheelieParams { balance: a.to_radians(), range: rg, max_speed: s.to_radians(), damp: d.to_radians(), unbalance: u.to_radians() };
        match name.to_ascii_lowercase().trim_end_matches("_veh") {
            "bike_dirt01" => r(45.0, 0.55, 150.0, 7.5, 125.0),
            "bike_exotic01" => r(45.0, 0.55, 150.0, 7.5, 130.0),
            "bike_moped01" => r(40.0, 0.35, 200.0, 7.5, 150.0),
            "bike_pocket01" => r(40.0, 0.35, 130.0, 7.5, 150.0),
            "bike_rocket01" => r(45.0, 0.55, 150.0, 7.5, 150.0),
            "bike_rocket02" => r(45.0, 0.55, 130.0, 7.5, 100.0),
            "bike_standard01" | "bike_standard02" => r(45.0, 0.55, 130.0, 7.5, 125.0),
            _ => WheelieParams::default(),
        }
    }
}

/// bike53 (GUESSED gates, cx5 bike_wheelie53 first-pass): wheelie needs >= 3 m/s, stoppie >= 6 m/s, input >= 0.35.
const TRICK_WHEELIE_MPS: f32 = 3.0;
/// bike124: retail Wheelie Range_Decay (5 on every bike, VERIFIED) used as the max wheelie hold (s, GUESSED meaning).
pub const WHEELIE124_DECAY_S: f32 = 5.0;
/// drive127 (#122): STILWATER_VEHSPD127=0 = old bike drive (taper (1 - (v/vmax)^2), no pull while rolling back).
pub fn vehspd127_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_VEHSPD127").is_ok_and(|v| v.trim() == "0"))
}

/// bike124: STILWATER_WHEELIE124=0 = old (a wheelie lasts as long as the key is held).
pub fn wheelie124_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_WHEELIE124").is_ok_and(|v| v.trim() == "0"))
}
const TRICK_ENDO_MPS: f32 = 6.0;
const TRICK_ENTER: f32 = 0.35;
/// Past this angle the bike loops out / goes over the bars -> Crash (GUESSED).
const TRICK_LOOP_OUT: f32 = 1.22; // 70 deg

impl BikeSim {
    /// A parked bike (on its kickstand) at `position` (ground), facing `yaw`.
    pub fn new(params: BikeParams, position: Vec3, yaw: f32) -> Self {
        Self {
            params,
            state: BikeState::Parked,
            position,
            yaw,
            pitch: 0.0,
            lean: KICKSTAND_LEAN,
            lean_rate: 0.0,
            speed: 0.0,
            vertical_speed: 0.0,
            air_velocity: Vec3::ZERO,
            grounded: true,
            steer_angle: 0.0,
            wheel_spin: 0.0,
            yaw_rate: 0.0,
            trick_input: 0.0,
            trick_pitch: 0.0,
            wheelie: WheelieParams::default(),
            steer55: steer55_default(),
            w55: 0.0,
            tau55: STEER55_TAU,
            stop_lean55: STOP_LEAN55,
            trick_t124: 0.0,
            trick_lock124: false,
        }
    }

    pub fn forward(&self) -> Vec3 {
        Vec3::new(self.yaw.sin(), 0.0, self.yaw.cos())
    }

    /// Body rotation: yaw, then ground pitch, then lean about the bike's long axis.
    pub fn rotation(&self) -> Quat {
        Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(-self.pitch) * Quat::from_rotation_z(-self.lean)
    }

    /// Model -> world (origin on the ground between the wheels).
    pub fn transform(&self) -> Mat4 {
        let m = Mat4::from_rotation_translation(self.rotation(), self.position);
        if self.trick_pitch.abs() < 1e-4 {
            return m;
        }
        // bike53: wheelie pivots on the rear contact, stoppie on the front one (model +Z = forward)
        let pivot = Vec3::new(0.0, 0.0, self.params.wheelbase * 0.5 * if self.trick_pitch > 0.0 { -1.0 } else { 1.0 });
        m * Mat4::from_translation(pivot) * Mat4::from_rotation_x(-self.trick_pitch) * Mat4::from_translation(-pivot)
    }

    /// bike53: wheelie / stoppie angle for one sub-step (GUESSED use of the retail Wheelie block): input past
    /// TRICK_ENTER at enough speed -> head for the balance angle at up to Max_Wheelie_Speed, slowing inside the damp
    /// angle. Past TRICK_LOOP_OUT (not reachable yet) = Crash.
    fn trick(&mut self, h: f32, brake: f32, ev: &mut Vec<BikeEvent>) {
        let w = self.wheelie;
        let u = if self.ridden() && self.grounded { self.trick_input.clamp(-1.0, 1.0) } else { 0.0 };
        // bike124 WHEELIE124 (#115 'controls not good'): USER log c123_5 10:34:11-25 = one held 45 deg wheelie for 14 s at 5-28 m/s
        // (LShift held). Retail Wheelie Range_Decay = 5 on all 8 bikes (VERIFIED _veh.xtbl; meaning GUESSED: the balance range
        // decays to 0 in 5 s) -> after 5 s the front comes down and the key must be released before the next wheelie.
        let wh124 = wheelie124_on();
        if u < TRICK_ENTER { self.trick_t124 = 0.0; self.trick_lock124 = false; }
        let u = if wh124 && self.trick_lock124 && u > 0.0 { 0.0 } else { u };
        let sign = if u >= TRICK_ENTER && self.speed > TRICK_WHEELIE_MPS {
            1.0
        } else if u <= -TRICK_ENTER && self.speed > TRICK_ENDO_MPS && brake > 0.0 {
            -1.0
        } else {
            0.0
        };
        // job 6034: mapping 'input beyond 1 - range = over-rotate' looped out at once on keys (input is 0 / 1) -> the
        // balance range / unbalancing accel are NOT used yet (needs an analog stick and retail curve); hold = balance angle.
        if wh124 && sign > 0.0 {
            self.trick_t124 += h;
            if self.trick_t124 > WHEELIE124_DECAY_S { self.trick_lock124 = true; }
        }
        let target = if sign < 0.0 && self.steer55 { -w.balance.min(STOPPIE55) } else { sign * w.balance }; // bike55: stoppie capped (BIKESTEER55=0 = old 45 deg)
        let d = target - self.trick_pitch;
        let speed = w.max_speed * (d.abs() / w.damp.max(1e-3)).min(1.0);
        self.trick_pitch += d.clamp(-speed * h, speed * h);
        if self.trick_pitch.abs() > TRICK_LOOP_OUT && self.ridden() {
            ev.push(BikeEvent::Crash(self.speed.abs().max(CRASH_SPEED + 0.1)));
            self.trick_pitch = 0.0;
        }
        if !self.grounded && self.trick_pitch != 0.0 {
            self.trick_pitch *= (-h / 0.3).exp();
        }
    }

    /// Rider gets on: the bike is picked up (lean returns at the return speed) and balanced.
    pub fn mount(&mut self) {
        self.state = BikeState::Ridden;
        self.lean_rate = 0.0;
        if !self.grounded {
            return;
        }
        if self.speed.abs() < 0.5 {
            self.speed = 0.0;
        }
    }

    /// Rider gets off (or is thrown off).
    pub fn dismount(&mut self) {
        self.trick_input = 0.0; // bike53
        self.trick_pitch = 0.0;
        if self.speed.abs() < KICKSTAND_SPEED && self.grounded {
            self.state = BikeState::Parked;
        } else {
            self.state = BikeState::Falling;
            if self.lean.abs() < 0.03 {
                self.lean = 0.03_f32.copysign(if self.lean == 0.0 { 1.0 } else { self.lean });
            }
            self.lean_rate = 0.0;
        }
    }

    pub fn ridden(&self) -> bool {
        self.state == BikeState::Ridden
    }

    /// Advance by `dt` seconds (any frame rate). Returns events of this frame.
    pub fn step(&mut self, dt: f32, input: BikeControls, ground: &dyn Ground) -> Vec<BikeEvent> {
        let mut ev = Vec::new();
        if !(dt > 0.0) || !dt.is_finite() {
            return ev;
        }
        let dt = dt.min(0.25);
        let n = (dt / MAX_SUBSTEP).ceil().max(1.0) as usize;
        let h = dt / n as f32;
        let p = self.params.clone();
        for _ in 0..n {
            self.substep(&p, h, input, ground, &mut ev);
        }
        ev
    }

    fn substep(&mut self, p: &BikeParams, h: f32, input: BikeControls, ground: &dyn Ground, ev: &mut Vec<BikeEvent>) {
        let ridden = self.ridden();
        let input = if ridden { input } else { BikeControls::default() };
        self.trick(h, input.brake, ev); // bike53
        // --- longitudinal ---
        if self.grounded {
            let mut a = 0.0;
            let thr = input.throttle.clamp(-1.0, 1.0);
            if vehspd127_on() && thr > 0.0 {
                // drive127 VEHSPD127 (#122): no taper toward the top speed (retail clamps the velocity hard at Maximum_Speed,
                // sub_8253DE30 VERIFIED; the engine force does not fade to 0 there, sub_826710A8), and the throttle also
                // pulls when the bike rolls back on a hill (the old 'speed >= -0.5' lock let a bike roll down a steep road
                // with W held). Force = the existing first-gear accel (GUESSED; a gear-stepped force made the rocket
                // bikes slower to 100 km/h, harness 14101, so not used).
                a += p.accel * thr;
            } else if thr > 0.0 && self.speed >= -0.5 {
                let r = (self.speed.max(0.0) / p.max_speed).min(1.0);
                a += p.accel * thr * (1.0 - r * r);
            } else if thr < 0.0 {
                if self.speed > 0.5 {
                    a -= p.brake * -thr;
                } else if self.speed > -5.0 {
                    a += 3.0 * thr; // reverse (GUESSED 3 m/s^2, 5 m/s)
                }
            }
            let brake = input.brake.clamp(0.0, 1.0) * p.brake;
            // Rolling resistance + drag; an abandoned falling/down bike scrapes harder (GUESSED).
            let roll = match self.state {
                BikeState::Ridden => 0.3,
                BikeState::Parked => 4.0,
                BikeState::Falling => 1.5,
                BikeState::Down => 6.0,
            };
            let resist = brake + roll + p.drag * self.speed.abs();
            // Slope: gravity along the bike.
            a -= G * self.pitch.sin();
            self.speed += a * h;
            let dv = resist * h;
            if self.speed.abs() <= dv && a.abs() < resist { self.speed = 0.0 } else { self.speed -= dv.copysign(self.speed) }
            if vehspd127_on() && self.speed > p.max_speed { self.speed = p.max_speed; } // drive127: retail hard velocity clamp
        }
        // --- steering + yaw ---
        let mut lat = 0.0;
        self.yaw_rate = 0.0;
        if self.steer55 && self.state == BikeState::Ridden {
            // bike55: proportional yaw target, first-order turn-in; front wheel drawn at the matching geometric angle.
            let u = input.steer.clamp(-1.0, 1.0);
            let mut target = u * p.yaw_max55(self.speed) * if self.speed < 0.0 { -1.0 } else { 1.0 };
            if self.trick_pitch > 0.17 {
                target *= 0.3; // bike53: front wheel up - little steering (GUESSED)
            }
            if !self.grounded {
                target = 0.0;
            }
            self.w55 += (target - self.w55) * (1.0 - (-h / self.tau55.max(1e-3)).exp());
            let v = self.speed.abs();
            let lim = p.steer_limit(v);
            let want = if v > 0.3 { (self.w55 * p.wheelbase / self.speed).atan().clamp(-lim, lim) } else { u * lim };
            let srate = 18.8 * h; // retail Steering_Wheel_Max_Speed 1080 deg/s
            self.steer_angle += (want - self.steer_angle).clamp(-srate, srate);
            if self.grounded {
                self.yaw_rate = self.w55;
                self.yaw += self.w55 * h;
                lat = self.w55 * self.speed;
            }
        }
        let target_steer = if ridden { input.steer.clamp(-1.0, 1.0) * p.steer_limit(self.speed) } else { 0.0 };
        let srate = 4.0 * h; // rad/s steer slew (GUESSED)
        if !(self.steer55 && ridden) {
            self.steer_angle += (target_steer - self.steer_angle).clamp(-srate, srate);
            self.w55 = 0.0;
        }
        if !(self.steer55 && ridden) && self.grounded && matches!(self.state, BikeState::Ridden | BikeState::Falling) {
            let mut w = self.speed * self.steer_angle.tan() / p.wheelbase;
            if self.trick_pitch > 0.17 {
                w *= 0.3; // bike53: front wheel up - little steering (GUESSED)
            }
            let v = self.speed.abs().max(0.1);
            let cap = p.max_lateral / v;
            w = w.clamp(-cap, cap);
            self.yaw_rate = w;
            self.yaw += w * h;
            lat = w * self.speed; // > 0 = accelerating to the left
        }
        // --- lean ---
        match self.state {
            BikeState::Ridden => {
                let cap = if self.steer55 { p.lat55() } else { p.max_lateral }; // bike55
                let mut target = (p.max_lean * lat / cap).clamp(-p.max_lean, p.max_lean);
                if self.steer55 && self.grounded {
                    // bike55: stopped, the rider puts the LEFT foot down (retail *_drv_stopped clips: left foot on the road)
                    // and the bike rests a little on that side instead of standing bolt upright (GUESSED angle).
                    let still = 1.0 - (self.speed.abs() / 1.5).clamp(0.0, 1.0);
                    target += self.stop_lean55 * still * still; // bike55 STOPLEAN55: per bike (caller), default STOP_LEAN55
                }
                let outward = target.abs() > self.lean.abs() && target * self.lean >= 0.0;
                let (rate, damp) = if outward { (p.lean_speed, p.lean_damp) } else { (p.return_speed, p.return_damp) };
                let rate = if self.steer55 { rate * STEER55_LEAN_GAIN } else { rate }; // bike55
                let d = target - self.lean;
                let r = rate * (d.abs() / damp).min(1.0);
                self.lean += d.clamp(-r * h, r * h);
                self.lean_rate = 0.0;
            }
            BikeState::Parked => {
                let d = KICKSTAND_LEAN - self.lean;
                let r = p.return_speed * h;
                self.lean += d.clamp(-r, r);
            }
            BikeState::Falling => {
                // Inverted pendulum about the contact line; the turn's lateral accel pushes it upright.
                let acc = (G * self.lean.sin() - lat * self.lean.cos()) / p.com_height;
                self.lean_rate += acc * h;
                self.lean += self.lean_rate * h;
                if self.lean.abs() >= DOWN_LEAN {
                    self.lean = DOWN_LEAN.copysign(self.lean);
                    self.lean_rate = 0.0;
                    self.state = BikeState::Down;
                    ev.push(BikeEvent::FellOver);
                }
            }
            BikeState::Down => {}
        }
        // --- wall ahead ---
        let fwd = self.forward();
        if self.speed.abs() > 0.05 {
            let dir = fwd * self.speed.signum();
            let origin = self.position + Vec3::Y * 0.6;
            let reach = p.wheelbase * 0.5 + p.wheel_radius + self.speed.abs() * h;
            if let Some(hit) = ground.raycast(origin, dir, reach)
                && hit.normal.y.abs() < 0.6
            {
                let s = self.speed.abs();
                if ridden && s > CRASH_SPEED {
                    ev.push(BikeEvent::Crash(s));
                }
                self.speed = 0.0;
            }
        }
        // --- move + ground ---
        if self.grounded {
            self.position += fwd * self.speed * h;
        } else {
            self.position += self.air_velocity * h;
        }
        self.wheel_spin = (self.wheel_spin + self.speed / p.wheel_radius * h).rem_euclid(std::f32::consts::TAU);
        let half = p.wheelbase * 0.5;
        let probe = |at: Vec3| ground.raycast(at + Vec3::Y * 1.0, Vec3::NEG_Y, 3.0).map(|r| at.y + 1.0 - r.distance);
        let front = probe(self.position + fwd * half);
        let rear = probe(self.position - fwd * half);
        let gy = match (front, rear) {
            (Some(f), Some(r)) => Some((f + r) * 0.5),
            (Some(y), None) | (None, Some(y)) => Some(y),
            _ => None,
        };
        let was = self.grounded;
        if was {
            match gy {
                // Follow the ground down a step or up a kerb (<= 0.5 m) - GUESSED snap range.
                Some(y) if y >= self.position.y - 0.5 && y <= self.position.y + 0.5 => {
                    self.position.y = y;
                    if let (Some(f), Some(r)) = (front, rear) {
                        let target = (f - r).atan2(p.wheelbase);
                        self.pitch += (target - self.pitch) * (1.0 - (-h / 0.05).exp());
                    }
                    self.vertical_speed = 0.0;
                }
                _ => {
                    // Off a ledge: keep the momentum.
                    self.grounded = false;
                    self.air_velocity = fwd * self.speed;
                    self.vertical_speed = self.speed * self.pitch.sin();
                }
            }
        } else {
            self.vertical_speed -= G * 1.5 * h; // GUESSED extra gravity (retail Extra_Gravity -20)
            self.position.y += self.vertical_speed * h;
            if let Some(y) = gy
                && self.position.y <= y
            {
                self.position.y = y;
                self.grounded = true;
                self.speed = self.air_velocity.dot(fwd);
                ev.push(BikeEvent::Landed(-self.vertical_speed, self.speed)); // bike53
                self.vertical_speed = 0.0;
            }
            // Air control: ease the nose level (GUESSED).
            self.pitch *= (-h / 0.5).exp();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{FlatGround, RayHit};

    fn run(b: &mut BikeSim, secs: f32, fps: f32, c: BikeControls, g: &dyn Ground) -> Vec<BikeEvent> {
        let n = (secs * fps).round() as usize;
        let mut ev = Vec::new();
        for _ in 0..n {
            ev.extend(b.step(1.0 / fps, c, g));
        }
        ev
    }

    fn ridden() -> BikeSim {
        let mut b = BikeSim::new(BikeParams::default(), Vec3::ZERO, 0.0);
        b.mount();
        b
    }

    /// bike124 WHEELIE124: a held wheelie comes down after the retail Range_Decay (5 s) and needs a key release.
    #[test]
    fn bike124_wheelie_decays() {
        let g = FlatGround { height: 0.0 };
        let mut b = ridden();
        b.wheelie = WheelieParams::for_bike("bike_standard01");
        run(&mut b, 3.0, 60.0, BikeControls { throttle: 0.6, brake: 0.0, steer: 0.0 }, &g);
        b.trick_input = 1.0;
        let mut at = Vec::new();
        for k in 0..9 {
            run(&mut b, 1.0, 60.0, BikeControls { throttle: 0.4, brake: 0.0, steer: 0.0 }, &g);
            at.push((k + 1, b.speed, b.trick_pitch.to_degrees()));
        }
        eprintln!("bike124 wheelie held: {at:?}");
        assert!(at[2].2 > 30.0, "wheelie up at 3 s {at:?}");
        assert!(at[8].2 < 5.0, "down after the decay {at:?}");
        b.trick_input = 0.0;
        run(&mut b, 0.5, 60.0, BikeControls { throttle: 0.4, brake: 0.0, steer: 0.0 }, &g);
        b.trick_input = 1.0;
        run(&mut b, 1.5, 60.0, BikeControls { throttle: 0.4, brake: 0.0, steer: 0.0 }, &g);
        assert!(b.trick_pitch.to_degrees() > 30.0, "re-press lifts again {}", b.trick_pitch.to_degrees());
    }

    #[test]
    fn stands_still_when_ridden() {
        let g = FlatGround { height: 0.0 };
        let mut b = ridden();
        run(&mut b, 10.0, 60.0, BikeControls::default(), &g);
        assert_eq!(b.state, BikeState::Ridden);
        let rest = if b.steer55 { STOP_LEAN55 } else { 0.0 }; // bike55: rests on the down foot
        assert!((b.lean - rest).abs() < 0.01, "lean {}", b.lean);
        assert!(b.position.length() < 0.01);
    }

    #[test]
    fn reaches_top_speed() {
        let g = FlatGround { height: 0.0 };
        let mut b = ridden();
        run(&mut b, 25.0, 60.0, BikeControls { throttle: 1.0, ..Default::default() }, &g);
        let vmax = b.params.max_speed;
        assert!(b.speed > 0.8 * vmax && b.speed <= vmax, "speed {} vmax {vmax}", b.speed);
        assert!((b.position.z - b.position.length()).abs() < 1e-3, "drove straight");
    }

    #[test]
    fn leans_into_left_turn() {
        let g = FlatGround { height: 0.0 };
        let mut b = ridden();
        run(&mut b, 4.0, 60.0, BikeControls { throttle: 1.0, ..Default::default() }, &g);
        let yaw0 = b.yaw;
        run(&mut b, 2.0, 60.0, BikeControls { throttle: 0.5, steer: 1.0, ..Default::default() }, &g);
        assert!(b.yaw > yaw0 + 0.3, "turned left: yaw {} -> {}", yaw0, b.yaw);
        assert!(b.lean > 0.5 * b.params.max_lean, "leans left {}", b.lean);
        assert!(b.lean <= b.params.max_lean + 1e-4);
        // and back upright after letting go
        run(&mut b, 2.0, 60.0, BikeControls { throttle: 0.5, ..Default::default() }, &g);
        assert!(b.lean.abs() < 0.02, "upright again {}", b.lean);
        run(&mut b, 2.0, 60.0, BikeControls { throttle: 0.5, steer: -1.0, ..Default::default() }, &g);
        assert!(b.lean < -0.5 * b.params.max_lean, "leans right {}", b.lean);
    }

    #[test]
    fn falls_when_abandoned_at_speed() {
        let g = FlatGround { height: 0.0 };
        let mut b = ridden();
        run(&mut b, 3.0, 60.0, BikeControls { throttle: 1.0, ..Default::default() }, &g);
        b.dismount();
        assert_eq!(b.state, BikeState::Falling);
        let ev = run(&mut b, 6.0, 60.0, BikeControls { throttle: 1.0, steer: 1.0, ..Default::default() }, &g);
        assert!(ev.contains(&BikeEvent::FellOver));
        assert_eq!(b.state, BikeState::Down);
        assert!(b.speed.abs() < 0.01, "stopped {}", b.speed);
        assert!((b.lean.abs() - DOWN_LEAN).abs() < 1e-4);
        // pick it up again
        b.mount();
        run(&mut b, 3.0, 60.0, BikeControls::default(), &g);
        assert!((b.lean - if b.steer55 { STOP_LEAN55 } else { 0.0 }).abs() < 0.01, "picked up {}", b.lean); // bike55
    }

    #[test]
    fn kickstand_when_abandoned_at_rest() {
        let g = FlatGround { height: 0.0 };
        let mut b = ridden();
        run(&mut b, 1.0, 60.0, BikeControls::default(), &g);
        b.dismount();
        run(&mut b, 5.0, 60.0, BikeControls::default(), &g);
        assert_eq!(b.state, BikeState::Parked);
        assert!((b.lean - KICKSTAND_LEAN).abs() < 1e-3);
    }

    #[test]
    fn fps_independent() {
        let g = FlatGround { height: 0.0 };
        let script = |fps: f32| {
            let mut b = ridden();
            run(&mut b, 3.0, fps, BikeControls { throttle: 1.0, ..Default::default() }, &g);
            run(&mut b, 2.0, fps, BikeControls { throttle: 1.0, steer: 0.7, ..Default::default() }, &g);
            run(&mut b, 1.0, fps, BikeControls { brake: 1.0, steer: -0.5, ..Default::default() }, &g);
            b
        };
        let a = script(30.0);
        let b = script(240.0);
        let c = script(144.0);
        for o in [&b, &c] {
            assert!((a.position - o.position).length() < 0.3, "{:?} vs {:?}", a.position, o.position);
            assert!((a.yaw - o.yaw).abs() < 0.02 && (a.lean - o.lean).abs() < 0.02);
        }
    }

    struct Wall;
    impl Ground for Wall {
        fn raycast(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<RayHit> {
            if let Some(h) = (FlatGround { height: 0.0 }).raycast(origin, dir, max) {
                return Some(h);
            }
            // wall plane z = 40 facing -Z
            if dir.z > 1e-6 {
                let t = (40.0 - origin.z) / dir.z;
                if t >= 0.0 && t <= max {
                    return Some(RayHit { distance: t, normal: Vec3::NEG_Z });
                }
            }
            None
        }
    }

    #[test]
    fn crash_into_wall() {
        let mut b = ridden();
        let ev = run(&mut b, 8.0, 60.0, BikeControls { throttle: 1.0, ..Default::default() }, &Wall);
        assert!(ev.iter().any(|e| matches!(e, BikeEvent::Crash(s) if *s > CRASH_SPEED)), "{ev:?}");
        assert!(b.position.z < 40.0);
    }

    struct Step;
    impl Ground for Step {
        fn raycast(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<RayHit> {
            let h = if origin.z > 30.0 { -3.0 } else { 0.0 };
            (FlatGround { height: h }).raycast(origin, dir, max)
        }
    }

    #[test]
    fn ledge_jump_lands() {
        let mut b = ridden();
        let mut air = false;
        for _ in 0..600 {
            b.step(1.0 / 60.0, BikeControls { throttle: 1.0, ..Default::default() }, &Step);
            air |= !b.grounded;
        }
        assert!(air && b.grounded && (b.position.y + 3.0).abs() < 1e-3, "y {}", b.position.y);
        assert_eq!(b.state, BikeState::Ridden);
    }

    #[test]
    fn retail_lean_params() {
        // Kenshin (bike_rocket02): Max_Lean_Angle 40, Max_Lean_Speed 60.
        let p = BikeParams::from_values("bike_rocket02", Some(400.0), Some(80.0), Some(90.0), None, &[], Some(55.0), Some(50.0), Some(12.0), Some(40.0), Some(60.0), Some(55.0), Some(1.0), Some(1.0), Some(4.0), None, &[0.9, 1.25]);
        assert!((p.max_lean.to_degrees() - 40.0).abs() < 1e-3);
        assert!((p.lean_speed.to_degrees() - 60.0).abs() < 1e-3);
        assert!((p.max_speed - 80.0 * MPH).abs() < 1e-3);
        assert!(p.steer_limit(0.0) > p.steer_limit(40.0));
    }

    // ---------------------------------------------------------------- bike55 handling harness
    /// Retail rows (bike_*_veh.xtbl, _engine_scratch/s41/sr2/sr2tbl41/xtbl): mass, mph, steer deg, moto steer deg,
    /// lean deg, lean deg/s, return deg/s, Turn_Speed_Multiplier, friction front/rear, AI_Max_Radial_Accel.
    fn retail55(name: &str) -> BikeParams {
        let r = |m: f32, mph: f32, st: f32, ms: f32, l: f32, ls: f32, rs: f32, tsm: f32, f: [f32; 2], rad: f32| {
            let mut p = BikeParams::from_values(name, Some(m), Some(mph), None, None, &[], Some(st), Some(50.0), Some(ms), Some(l), Some(ls), Some(rs), Some(1.0), Some(1.0), Some(tsm), Some(0.075), &f);
            p.radial = Some(rad);
            p
        };
        match name {
            "bike_rocket01" => r(400.0, 80.0, 50.0, 12.0, 35.0, 60.0, 55.0, 3.8, [0.75, 0.95], 28.1),
            "bike_standard01" => r(350.0, 70.0, 50.0, 12.0, 30.0, 50.0, 55.0, 3.8, [0.5, 0.7], 20.0),
            "bike_chopper01" => r(350.0, 75.0, 50.0, 12.0, 20.0, 20.0, 40.0, 3.75, [0.65, 0.7], 20.0),
            "bike_moped01" => r(300.0, 60.0, 45.0, 10.0, 20.0, 45.0, 45.0, 3.75, [0.8, 0.9], 20.0),
            _ => r(320.0, 70.0, 50.0, 12.0, 30.0, 50.0, 55.0, 3.75, [0.6, 0.7], 20.0), // dirt01
        }
    }

    /// One run at held speed `v` with a steer program (fn of time, state -> want -1/0/1 key or analog value).
    /// Returns per-frame (t, yaw deg, yaw rate deg/s, lean deg).
    thread_local! { static VAR55: std::cell::Cell<Option<(f32, f32, f32)>> = const { std::cell::Cell::new(None) }; }
    fn ride55(p: &BikeParams, new55: bool, v: f32, secs: f32, keys: bool, mut prog: impl FnMut(f32, f32) -> f32) -> Vec<(f32, f32, f32, f32)> {
        let var = VAR55.with(|c| c.get());
        let g = FlatGround { height: 0.0 };
        let mut b = BikeSim::new(p.clone(), Vec3::ZERO, 0.0);
        b.steer55 = new55;
        if let Some((tau, _, _)) = var { b.tau55 = tau; }
        b.mount();
        let dt = 1.0 / 60.0;
        let mut st = 0.0;
        let mut out = Vec::new();
        // human reaction delay 0.12 s on what the program sees (GUESSED)
        let mut hist: std::collections::VecDeque<f32> = std::collections::VecDeque::new();
        for i in 0..(secs / dt) as usize {
            let t = i as f32 * dt;
            hist.push_back(b.yaw.to_degrees());
            let seen = if hist.len() > 7 { hist.pop_front().unwrap() } else { hist[0] };
            let want = prog(t, seen);
            st = match (keys, var) {
                (true, Some((_, on, off))) => { let r = if want == 0.0 || want * st < 0.0 { off } else { on }; st + (want - st).clamp(-r * dt, r * dt) }
                (true, None) => key_steer55(st, want, dt, new55),
                _ => want,
            };
            b.speed = v;
            b.step(dt, BikeControls { throttle: 0.0, brake: 0.0, steer: st }, &g);
            out.push((t, b.yaw.to_degrees(), b.yaw_rate.to_degrees(), b.lean.to_degrees()));
        }
        out
    }

    fn t_reach(tr: &[(f32, f32, f32, f32)], f: impl Fn(&(f32, f32, f32, f32)) -> f32, from: f32, frac: f32) -> f32 {
        let tail = tr.iter().filter(|x| x.0 >= from).map(|x| f(x).abs()).fold(0.0, f32::max);
        tr.iter().find(|x| x.0 >= from && f(x).abs() >= frac * tail).map_or(f32::NAN, |x| x.0 - from)
    }

    /// Heading-hold driver: press toward the target heading when |err| > 2 deg (keyboard bang-bang, 0.12 s reaction).
    /// Returns (overshoot deg, wobble deg = RMS err 2.5..6 s, key flips).
    fn hold55(p: &BikeParams, new55: bool, v: f32, keys: bool, target: f32) -> (f32, f32, usize) {
        let mut flips = 0;
        let mut last = 0.0;
        let tr = ride55(p, new55, v, 6.0, keys, |_, yaw| {
            let e = target - yaw;
            let w = if keys {
                if e > 2.0 { 1.0 } else if e < -2.0 { -1.0 } else { 0.0 }
            } else {
                (e / 25.0).clamp(-1.0, 1.0) // pad: proportional thumb
            };
            if w != 0.0 && w != last { flips += 1; }
            if w != 0.0 { last = w; }
            w
        });
        let over = tr.iter().map(|x| (x.1 - target) * target.signum()).fold(0.0, f32::max);
        let late: Vec<f32> = tr.iter().filter(|x| x.0 > 2.5).map(|x| x.1 - target).collect();
        let rms = (late.iter().map(|e| e * e).sum::<f32>() / late.len() as f32).sqrt();
        (over, rms, flips)
    }

    #[test]
    fn bike55_measure() {
        for name in ["bike_rocket01", "bike_standard01", "bike_chopper01", "bike_moped01", "bike_dirt01"] {
            let p = retail55(name);
            for new55 in [false, true] {
                println!("bike55 {name} model {}", if new55 { "steer55" } else { "bike42" });
                for v in [5.0f32, 15.0, 30.0] {
                    // full key 1.5 s then release 1.5 s
                    let tr = ride55(&p, new55, v, 3.0, true, |t, _| if t < 1.5 { 1.0 } else { 0.0 });
                    let at = |tt: f32| tr.iter().find(|x| x.0 >= tt).copied().unwrap();
                    let w_ss = at(1.45).2;
                    let ty = t_reach(&tr, |x| x.2, 0.0, 0.9);
                    let tl = t_reach(&tr, |x| x.3, 0.0, 0.9);
                    let drift = at(2.95).1 - at(1.5).1; // heading change after letting go
                    let lean_ss = at(1.45).3;
                    let settle = tr.iter().filter(|x| x.0 > 1.5 && x.3.abs() > 1.0).map(|x| x.0 - 1.5).fold(0.0, f32::max);
                    // 0.10 s tap
                    let tap = ride55(&p, new55, v, 2.0, true, |t, _| if t < 0.10 { 1.0 } else { 0.0 });
                    let tap_deg = tap.last().unwrap().1;
                    let (ok, wk, fk) = hold55(&p, new55, v, true, 30.0);
                    let (op, wp, _) = hold55(&p, new55, v, false, 30.0);
                    println!(
                        "  v {v:>4.0}: yaw {w_ss:>6.1} deg/s t90 {ty:.2}s | lean {lean_ss:>5.1} t90 {tl:.2}s lag {:.2}s | after-release turn {drift:>5.1} deg lean<1deg in {settle:.2}s | 0.1s tap {tap_deg:>5.1} deg | 30deg hold keys over {ok:>5.1} wobble {wk:>4.1} flips {fk} / pad over {op:>4.1} wobble {wp:>4.1}",
                        tl - ty
                    );
                }
                // slalom: heading target +-20 deg alternating every 1.5 s at 15 m/s, keys
                let tgt = |t: f32| if ((t / 1.5) as i32) % 2 == 0 { 20.0 } else { -20.0 };
                let tr = ride55(&p, new55, 15.0, 9.0, true, |t, yaw| { let e = tgt(t) - yaw; if e > 2.0 { 1.0 } else if e < -2.0 { -1.0 } else { 0.0 } });
                let errs: Vec<f32> = tr.iter().filter(|x| x.0 > 1.5).map(|x| x.1 - tgt(x.0)).collect();
                let rms = (errs.iter().map(|e| e * e).sum::<f32>() / errs.len() as f32).sqrt();
                let peak = tr.iter().filter(|x| x.0 > 1.5).map(|x| x.1.abs()).fold(0.0, f32::max);
                println!("  slalom +-20 deg / 1.5 s @15 m/s keys: heading err RMS {rms:.1} deg, peak heading {peak:.1} deg");
            }
        }
    }

    #[test]
    fn bike55_variants() {
        for name in ["bike_rocket01", "bike_standard01"] {
            let p = retail55(name);
            for var in [(0.12, 5.0, 8.0), (0.08, 6.0, 12.0), (0.06, 7.0, 15.0), (0.05, 5.0, 20.0), (0.10, 4.0, 20.0)] {
                VAR55.with(|c| c.set(Some(var)));
                let mut line = format!("bike55var {name} tau {} on {} off {}:", var.0, var.1, var.2);
                for v in [5.0f32, 15.0, 30.0] {
                    let tr = ride55(&p, true, v, 3.0, true, |t, _| if t < 1.5 { 1.0 } else { 0.0 });
                    let at = |tt: f32| tr.iter().find(|x| x.0 >= tt).copied().unwrap();
                    let ty = t_reach(&tr, |x| x.2, 0.0, 0.9);
                    let drift = at(2.95).1 - at(1.5).1;
                    let tap = ride55(&p, true, v, 2.0, true, |t, _| if t < 0.10 { 1.0 } else { 0.0 }).last().unwrap().1;
                    let (ok, wk, fk) = hold55(&p, true, v, true, 30.0);
                    line += &format!(" | v{v:.0} yaw {:.0} t90 {ty:.2} rel {drift:.1} tap {tap:.1} over {ok:.1} wob {wk:.1} fl {fk}", at(1.45).2);
                }
                let tgt = |t: f32| if ((t / 1.5) as i32) % 2 == 0 { 20.0 } else { -20.0 };
                let tr = ride55(&p, true, 15.0, 9.0, true, |t, yaw| { let e = tgt(t) - yaw; if e > 2.0 { 1.0 } else if e < -2.0 { -1.0 } else { 0.0 } });
                let errs: Vec<f32> = tr.iter().filter(|x| x.0 > 1.5).map(|x| x.1 - tgt(x.0)).collect();
                let rms = (errs.iter().map(|e| e * e).sum::<f32>() / errs.len() as f32).sqrt();
                let peak = tr.iter().filter(|x| x.0 > 1.5).map(|x| x.1.abs()).fold(0.0, f32::max);
                println!("{line} | slalom rms {rms:.1} peak {peak:.1}");
                VAR55.with(|c| c.set(None));
            }
        }
    }

    #[test]
    fn bike55_steer55_proportional() {
        let p = retail55("bike_rocket01");
        // half input = about half the full-input yaw rate at 15 m/s (bike42: both hit the cap)
        let w = |u: f32| ride55(&p, true, 15.0, 1.5, false, |_, _| u).last().unwrap().2;
        let (h, f) = (w(0.5), w(1.0));
        assert!(f > 20.0 && (h / f - 0.5).abs() < 0.05, "half {h} full {f}");
        // lets go -> straight again (no residual turn / wobble)
        let tr = ride55(&p, true, 15.0, 3.0, true, |t, _| if t < 1.0 { 1.0 } else { 0.0 });
        let last = tr.last().unwrap();
        assert!(last.2.abs() < 0.5 && last.3.abs() < 0.5, "{last:?}");
    }

}
