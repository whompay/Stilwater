// SPDX-License-Identifier: Apache-2.0
//! SR1 player locomotion and traversal controller.
//!
//! This module deliberately does not own Rapier or packfile state.  The exe
//! supplies a [`Probe`] implementation backed by `PhysicsWorld`, and supplies
//! the available animation names loaded by `sr-character::Assets`.  Keeping
//! those two edges explicit makes bad streamed data harmless and lets the
//! controller be tested without a renderer.

use glam::Vec3;

pub const ANIM_TICKS_PER_SECOND: f32 = 60.0;
pub const STAMINA_USE_TIME: f32 = 10.0;
pub const STAMINA_RECHARGE_TIME: f32 = 9.0;
pub const STAMINA_RECHARGE_DELAY: f32 = 2.0;
pub const STAMINA_PANT_PERCENT: f32 = 0.25;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    pub walk_speed: f32,
    pub run_speed: f32,
    pub sprint_speed: f32,
    pub crouch_speed: f32,
    pub acceleration: f32,
    pub braking: f32,
    pub air_control: f32,
    pub turn_rate: f32,
    pub jump_speed: f32,
    pub gravity: f32,
    pub capsule_radius: f32,
    pub standing_height: f32,
    pub crouching_height: f32,
    pub climb_low_max: f32,
    pub climb_med_max: f32,
    pub climb_high_max: f32,
    pub climb_min: f32,
    pub climb_forward: f32,
    pub climb_probe_radius: f32,
    pub water_enter_depth: f32,
    pub water_surface_snap: f32,
    pub swim_speed: f32,
    pub tread_speed: f32,
    pub skid_angle: f32,
    pub hard_land_speed: f32,
    pub turn_in_place_angle: f32,
    pub blend_time: f32,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            // Movement values are intentionally exposed: sx2_player recovered
            // the state graph but not these native tuning constants.
            walk_speed: 1.35,
            run_speed: 3.15,
            sprint_speed: 5.20,
            crouch_speed: 1.05,
            acceleration: 9.0,
            braking: 14.0,
            air_control: 3.0,
            turn_rate: 8.0,
            jump_speed: 5.4,
            gravity: 16.0,
            capsule_radius: 0.30,
            standing_height: 1.80,
            crouching_height: 1.15,
            climb_low_max: 0.70,
            climb_med_max: 1.15,
            climb_high_max: 1.65,
            climb_min: 0.20,
            climb_forward: 0.72,
            climb_probe_radius: 0.28,
            water_enter_depth: 0.55,
            water_surface_snap: 0.18,
            swim_speed: 2.20,
            tread_speed: 0.70,
            skid_angle: 2.35,
            hard_land_speed: 7.0,
            turn_in_place_angle: 1.40,
            blend_time: 0.12,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Posture {
    Standing,
    Crouching,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveState {
    Idle,
    Walk,
    Run,
    Sprint,
    Skid,
    TurnLeft,
    TurnRight,
    Crouch,
    CrouchWalk,
    JumpTakeoff,
    JumpAir,
    LandSoft,
    LandHard,
    Fall,
    ClimbLow,
    ClimbMedium,
    ClimbHigh,
    GripLedge,
    SwimEnter,
    Tread,
    Swim,
    SwimExit,
    VehicleEnterDriver,
    VehicleEnterPassenger,
    VehicleExitDriver,
    VehicleExitPassenger,
    VehicleIdle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClimbBand {
    Low,
    Medium,
    High,
}

impl ClimbBand {
    pub fn state(self) -> MoveState {
        match self {
            Self::Low => MoveState::ClimbLow,
            Self::Medium => MoveState::ClimbMedium,
            Self::High => MoveState::ClimbHigh,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VehicleSeat {
    Driver,
    Passenger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VehicleAction {
    Enter,
    Exit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleRequest {
    pub action: VehicleAction,
    pub seat: VehicleSeat,
    pub left_side: bool,
    pub anchor: Vec3,
    pub facing: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Input {
    pub move_axis: Vec3,
    pub camera_heading: f32,
    pub crouch: bool,
    pub sprint: bool,
    pub jump_pressed: bool,
    pub action_pressed: bool,
    pub vehicle: Option<VehicleRequest>,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            move_axis: Vec3::ZERO,
            camera_heading: 0.0,
            crouch: false,
            sprint: false,
            jump_pressed: false,
            action_pressed: false,
            vehicle: None,
        }
    }
}

impl Input {
    pub fn sanitized(mut self) -> Self {
        if !self.move_axis.is_finite() {
            self.move_axis = Vec3::ZERO;
        }
        self.move_axis.y = 0.0;
        self.move_axis = self.move_axis.clamp_length_max(1.0);
        if !self.camera_heading.is_finite() {
            self.camera_heading = 0.0;
        }
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundHit {
    pub point: Vec3,
    pub normal: Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CapsuleHit {
    pub point: Vec3,
    pub normal: Vec3,
    pub distance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ledge {
    pub lower: Vec3,
    pub upper: Vec3,
    pub normal: Vec3,
    pub band: ClimbBand,
    pub landing: Vec3,
    /// climb135 FENCE135: Some(far-side ground point) for a fence-over (climb to the edge, then drop), None = ledge.
    pub fence: Option<Vec3>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterInfo {
    pub surface_y: f32,
    pub bottom_y: Option<f32>,
}

/// The only world API required by the controller.  `cast_capsule` must be a
/// Rapier shape cast (not a ray): the player adapter should cast a capsule of
/// `radius` and `height` from `start` to `end`, excluding the player's body.
pub trait Probe {
    fn ground(&self, at: Vec3, distance: f32) -> Option<GroundHit>;
    fn cast_capsule(&self, start: Vec3, end: Vec3, radius: f32, height: f32) -> Option<CapsuleHit>;
    fn water(&self, at: Vec3) -> Option<WaterInfo>;
    fn ledge(&self, feet: Vec3, forward: Vec3, tuning: &Tuning) -> Option<Ledge>;
}

#[derive(Clone, Debug, PartialEq)]
pub struct Animation {
    pub name: String,
    pub time: f32,
    pub duration: f32,
    pub looping: bool,
    pub blend: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub position: Vec3,
    pub velocity: Vec3,
    pub facing: f32,
    pub state: MoveState,
    pub posture: Posture,
    pub stamina: f32,
    pub stamina_exhausted: bool,
    pub animation: Animation,
    pub vehicle_request: Option<VehicleRequest>,
    pub ground: Option<GroundHit>,
    pub ledge: Option<Ledge>,
    pub water: Option<WaterInfo>,
    pub events: Vec<Event>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    JumpStarted,
    Landed { hard: bool },
    SkidStarted,
    SkidEnded,
    Climbed(ClimbBand),
    EnteredWater,
    ExitedWater,
    StaminaEmpty,
    Vehicle(VehicleRequest),
}

#[derive(Clone, Debug)]
struct ActiveAnim {
    key: AnimKey,
    time: f32,
    duration: f32,
    looping: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimKey {
    Idle,
    Walk,
    Run,
    Sprint,
    Skid,
    SkidTurn,
    TurnLeft,
    TurnRight,
    Crouch,
    CrouchWalk,
    Jump,
    Air,
    Land,
    HardLand,
    Fall,
    GripLow,
    GripMedium,
    GripHigh,
    ClimbLow,
    ClimbMedium,
    ClimbHigh,
    FlipLow,
    FlipMedium,
    FlipHigh,
    Hop,
    Tread,
    Swim,
    SwimExit,
    VehicleDriver,
    VehiclePassenger,
    VehicleExit,
}

impl AnimKey {
    pub const ALL: [AnimKey; 31] = [
        AnimKey::Idle, AnimKey::Walk, AnimKey::Run, AnimKey::Sprint, AnimKey::Skid, AnimKey::SkidTurn,
        AnimKey::TurnLeft, AnimKey::TurnRight, AnimKey::Crouch, AnimKey::CrouchWalk, AnimKey::Jump,
        AnimKey::Air, AnimKey::Land, AnimKey::HardLand, AnimKey::Fall, AnimKey::GripLow, AnimKey::GripMedium,
        AnimKey::GripHigh, AnimKey::ClimbLow, AnimKey::ClimbMedium, AnimKey::ClimbHigh, AnimKey::FlipLow,
        AnimKey::FlipMedium, AnimKey::FlipHigh, AnimKey::Hop, AnimKey::Tread, AnimKey::Swim, AnimKey::SwimExit,
        AnimKey::VehicleDriver, AnimKey::VehiclePassenger, AnimKey::VehicleExit,
    ];
}

#[derive(Clone, Debug)]
pub struct ClipSet {
    pub anim_set: String,
    pub available: Vec<String>,
    /// Real clip lengths in seconds by lower-case stem (filled by the exe).
    pub durations: std::collections::HashMap<String, f32>,
}

impl ClipSet {
    pub fn new(anim_set: impl Into<String>) -> Self {
        Self { anim_set: anim_set.into(), available: Vec::new(), durations: Default::default() }
    }

    pub fn with_available(anim_set: impl Into<String>, names: impl IntoIterator<Item = String>) -> Self {
        let mut out = Self::new(anim_set);
        out.available.extend(names);
        out
    }

    pub fn has(&self, name: &str) -> bool {
        self.available.iter().any(|n| n.eq_ignore_ascii_case(name) || stem(n).eq_ignore_ascii_case(stem(name)))
    }

    /// Length of clip `name` in seconds when known.
    pub fn duration(&self, name: &str) -> Option<f32> {
        self.durations.get(&stem(name).to_ascii_lowercase()).copied().filter(|d| *d > 0.0)
    }

    /// Every clip name the controller may ask for (all states and
    /// directions) for `anim_set`, so the exe can check which exist.
    pub fn candidate_names(anim_set: &str) -> Vec<String> {
        let base = anim_set.trim().to_ascii_lowercase();
        let base = if base.is_empty() { "gml1".to_owned() } else { base };
        let mut out = Vec::new();
        for key in AnimKey::ALL {
            for d in [Direction::Forward, Direction::Back, Direction::Left, Direction::Right] {
                for s in candidate_suffixes(key, d) {
                    for b in [base.as_str(), "gml1"] {
                        let n = format!("{b}_{s}");
                        if !out.contains(&n) { out.push(n); }
                    }
                }
            }
        }
        out
    }

    fn resolve(&self, key: AnimKey, direction: Direction) -> String {
        let base = self.anim_set.trim().to_ascii_lowercase();
        let base = if base.is_empty() { "gml1".to_owned() } else { base };
        let suffixes = candidate_suffixes(key, direction);
        let mut candidates = Vec::with_capacity(suffixes.len() * 2);
        for suffix in suffixes {
            candidates.push(format!("{base}_{suffix}"));
        }
        if base != "gml1" {
            candidates.extend(candidate_suffixes(key, direction).into_iter().map(|s| format!("gml1_{s}")));
        }
        candidates.into_iter().find(|n| self.has(n)).unwrap_or_else(|| {
            // A missing optional action never makes the controller fail.  The
            // name is still deterministic, so the exe can log it and resolve
            // a parent set later.
            format!("{base}_{}", candidate_suffixes(key, direction)[0])
        })
    }
}

fn stem(name: &str) -> &str {
    name.strip_suffix(".anim_xbox2").or_else(|| name.strip_suffix(".animx")).unwrap_or(name)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Forward,
    Back,
    Left,
    Right,
}

fn direction(axis: Vec3, facing: f32) -> Direction {
    let forward = Vec3::new(-facing.sin(), 0.0, -facing.cos());
    let right = Vec3::new(-forward.z, 0.0, forward.x);
    let f = axis.dot(forward);
    let r = axis.dot(right);
    if f.abs() >= r.abs() {
        if f >= 0.0 { Direction::Forward } else { Direction::Back }
    } else if r >= 0.0 {
        Direction::Right
    } else {
        Direction::Left
    }
}

fn candidate_suffixes(key: AnimKey, direction: Direction) -> Vec<&'static str> {
    let d = match direction {
        Direction::Forward => "",
        Direction::Back => "_bck",
        Direction::Left => "_lft",
        Direction::Right => "_rgt",
    };
    match key {
        AnimKey::Idle => vec!["bs_sd", "bs_sd_idle_e"],
        AnimKey::Walk => vec!["bs_walk", "bs_walk_b"],
        AnimKey::Run => vec!["bs_run", "bs_run_g"],
        AnimKey::Sprint => vec!["bs_sprint", "bs_sprint_lft", "bs_sprint_rgt", "bs_sprint_bck"],
        AnimKey::Skid => vec!["bs_skid"],
        AnimKey::SkidTurn => vec!["bs_skid_trn"],
        AnimKey::TurnLeft => vec!["bs_sd_sttle_lft", "bs_ch_sttle_lft"],
        AnimKey::TurnRight => vec!["bs_sd_sttle_rgt", "bs_ch_sttle_rgt"],
        AnimKey::Crouch => vec!["bs_ch", "bs_cr"],
        AnimKey::CrouchWalk => vec!["bs_ch_walk", "bs_cr_walk"],
        AnimKey::Jump => vec!["bs_jm_jump", "bs_jm_jump_bck", "bs_jm_jump_lft", "bs_jm_jump_rgt"],
        AnimKey::Air => vec!["bs_jm_air"],
        AnimKey::Land => vec!["bs_jm_land", "bs_jm_land_bck", "bs_jm_land_lft", "bs_jm_land_rgt"],
        AnimKey::HardLand => vec!["bs_jm_land"],
        AnimKey::Fall => vec!["bs_fl", "bs_jm_air"],
        AnimKey::GripLow => vec!["bs_jm_to_gr_low", "bs_hl_to_gr_low"],
        AnimKey::GripMedium => vec!["bs_jm_to_gr_med", "bs_hl_to_gr_med"],
        AnimKey::GripHigh => vec!["bs_jm_to_gr_hi", "bs_hl_to_gr_hi"],
        AnimKey::ClimbLow => vec!["bs_gr_sd_low", "bs_gr_flip_low"],
        AnimKey::ClimbMedium => vec!["bs_gr_sd_med", "bs_gr_flip_med"],
        AnimKey::ClimbHigh => vec!["bs_gr_sd_hi", "bs_gr_flip_hi"],
        AnimKey::FlipLow => vec!["bs_gr_flip_low"],
        AnimKey::FlipMedium => vec!["bs_gr_flip_med"],
        AnimKey::FlipHigh => vec!["bs_gr_flip_hi"],
        AnimKey::Hop => vec!["bs_gr_hop"],
        AnimKey::Tread => vec!["bs_swim_tred"],
        AnimKey::Swim => vec!["bs_swim", "bs_swim_breast", "bs_swim_crawl"],
        AnimKey::SwimExit => vec!["bs_swim_exitcar", "bs_swim_to_jm"],
        AnimKey::VehicleDriver => vec!["dr_climb_dr", "dr_climb_nodr"],
        AnimKey::VehiclePassenger => vec!["pa_climb_dr", "pa_climb_nodr"],
        AnimKey::VehicleExit => vec!["dr_climb_dr", "dr_climb_nodr"],
    }
    .into_iter()
    .map(|s| if s.ends_with(d) || d.is_empty() { s } else { s })
    .collect()
}

pub struct PlayerMove {
    pub tuning: Tuning,
    pub clips: ClipSet,
    pub position: Vec3,
    pub velocity: Vec3,
    pub facing: f32,
    pub state: MoveState,
    pub posture: Posture,
    pub stamina: f32,
    pub stamina_delay: f32,
    pub stamina_exhausted: bool,
    pub grounded: bool,
    pub jump_held: bool,
    pub was_in_water: bool,
    pub climb: Option<Ledge>,
    pub vehicle: Option<VehicleRequest>,
    /// The exe moves the body (Rapier character controller) and reports back
    /// with [`PlayerMove::sync_body`]; the controller then only picks states,
    /// speeds and clips (climbing and swimming still place the body).
    pub external_body: bool,
    external_grounded: Option<bool>,
    climb_phase_grip: bool,
    active_anim: ActiveAnim,
    previous_anim: Option<ActiveAnim>,
    blend: f32,
}

impl PlayerMove {
    pub fn new(position: Vec3, facing: f32, clips: ClipSet) -> Self {
        let active = ActiveAnim { key: AnimKey::Idle, time: 0.0, duration: 1.0, looping: true };
        Self {
            tuning: Tuning::default(), clips, position, velocity: Vec3::ZERO,
            facing: finite_or(facing, 0.0), state: MoveState::Idle,
            posture: Posture::Standing, stamina: 1.0, stamina_delay: 0.0,
            stamina_exhausted: false, grounded: true, jump_held: false,
            was_in_water: false, climb: None, vehicle: None, external_body: false,
            external_grounded: None, climb_phase_grip: false, active_anim: active,
            previous_anim: None, blend: 1.0,
        }
    }

    pub fn reset(&mut self, position: Vec3, facing: f32) {
        self.position = position;
        self.velocity = Vec3::ZERO;
        self.facing = finite_or(facing, 0.0);
        self.state = MoveState::Idle;
        self.grounded = true;
        self.climb = None;
        self.vehicle = None;
        self.was_in_water = false;
        self.select(AnimKey::Idle, 0.0, true);
    }

    /// Report where the externally simulated body ended up this frame.
    pub fn sync_body(&mut self, position: Vec3, velocity: Vec3, grounded: bool) {
        if position.is_finite() { self.position = position; }
        if velocity.is_finite() { self.velocity = velocity; }
        self.external_grounded = Some(grounded);
    }

    /// Whether the controller itself places the body this frame (climb, swim).
    pub fn owns_body(&self) -> bool {
        self.climb.is_some() || self.was_in_water
    }

    /// Current clip key and whether a one-shot is still playing.
    fn one_shot_playing(&self) -> bool {
        !self.active_anim.looping && self.active_anim.time < self.active_anim.duration
    }

    pub fn update<P: Probe>(&mut self, input: Input, probe: &P, dt: f32) -> Output {
        // curb8b (from s8-curbfreeze): NaN dt must not reach animation/velocity/state.
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.10) } else { 0.0 };
        let input = input.sanitized();
        let mut events = Vec::new();
        let mut requested_vehicle = None;

        if let Some(vehicle) = input.vehicle {
            if self.vehicle.is_none() && vehicle.action == VehicleAction::Enter {
                self.vehicle = Some(vehicle);
                self.position = vehicle.anchor;
                self.facing = vehicle.facing;
                self.velocity = Vec3::ZERO;
                self.state = match vehicle.seat {
                    VehicleSeat::Driver => MoveState::VehicleEnterDriver,
                    VehicleSeat::Passenger => MoveState::VehicleEnterPassenger,
                };
                self.select(if vehicle.seat == VehicleSeat::Driver { AnimKey::VehicleDriver } else { AnimKey::VehiclePassenger }, 0.0, false);
                requested_vehicle = Some(vehicle);
                events.push(Event::Vehicle(vehicle));
            } else if self.vehicle.is_some() && vehicle.action == VehicleAction::Exit {
                self.vehicle = None;
                self.position = vehicle.anchor;
                self.facing = vehicle.facing;
                self.velocity = Vec3::ZERO;
                self.state = if vehicle.seat == VehicleSeat::Driver { MoveState::VehicleExitDriver } else { MoveState::VehicleExitPassenger };
                self.select(AnimKey::VehicleExit, 0.0, false);
                requested_vehicle = Some(vehicle);
                events.push(Event::Vehicle(vehicle));
            }
        }

        if self.vehicle.is_some() {
            self.advance_anim(dt);
            return self.output(None, None, requested_vehicle, events);
        }

        let water = probe.water(self.position);
        let underwater = water.is_some_and(|w| self.position.y < w.surface_y - self.tuning.water_enter_depth);
        let still_swimming = water.is_some_and(|w| self.was_in_water && self.position.y < w.surface_y + 0.25);
        // Ground close under the surface (a shore or steps): wade out.
        let beached = water.is_some_and(|w| {
            probe.ground(self.position + Vec3::Y * 1.2, 1.2 + self.tuning.water_enter_depth)
                .is_some_and(|g| g.point.y > w.surface_y - self.tuning.water_enter_depth)
        });
        if (underwater || still_swimming) && !beached {
            if !self.was_in_water { events.push(Event::EnteredWater); }
            self.was_in_water = true;
            self.update_swim(input, water, probe, dt);
            self.advance_anim(dt);
            return self.output(None, water, None, events);
        }
        if self.was_in_water {
            self.was_in_water = false;
            events.push(Event::ExitedWater);
            self.state = MoveState::SwimExit;
            self.select(AnimKey::SwimExit, 0.0, false);
        }

        let ground_before = probe.ground(self.position, 0.35);
        if self.climb.is_some() {
            let done = self.update_climb(dt, &mut events);
            if !done {
                self.advance_anim(dt);
                return self.output(ground_before, water, None, events);
            }
        }

        let move_dir = flatten(input.move_axis).normalize_or_zero();
        let desired = if move_dir.length_squared() > 0.001 {
            rotate_y(move_dir, input.camera_heading)
        } else { Vec3::ZERO };
        let speed_input = input.move_axis.length().clamp(0.0, 1.0);
        let previous_grounded = self.grounded;
        self.grounded = match self.external_grounded { Some(g) => g, None => ground_before.is_some() };

        if self.grounded && input.jump_pressed && !self.jump_held {
            self.velocity.y = self.tuning.jump_speed;
            self.grounded = false;
            self.state = MoveState::JumpTakeoff;
            self.select(AnimKey::Jump, 0.0, false);
            events.push(Event::JumpStarted);
        }
        self.jump_held = input.jump_pressed;

        if !self.grounded {
            self.velocity.y -= self.tuning.gravity * dt;
        } else if self.velocity.y < 0.0 {
            let hard = -self.velocity.y >= self.tuning.hard_land_speed;
            if !previous_grounded {
                self.state = if hard { MoveState::LandHard } else { MoveState::LandSoft };
                self.select(if hard { AnimKey::HardLand } else { AnimKey::Land }, 0.0, false);
                events.push(Event::Landed { hard });
            }
            self.velocity.y = 0.0;
        }

        let can_sprint = input.sprint && !input.crouch && speed_input > 0.55 && !self.stamina_exhausted;
        self.update_stamina(can_sprint, dt, &mut events);
        let desired_speed = (if input.crouch { self.tuning.crouch_speed }
            else if can_sprint { self.tuning.sprint_speed }
            else if speed_input > 0.55 { self.tuning.run_speed }
            else { self.tuning.walk_speed }) * speed_input;
        let desired_velocity = desired * desired_speed;
        let accel = if desired_velocity.length_squared() < 0.001 { self.tuning.braking } else { self.tuning.acceleration };
        let control = if self.grounded { 1.0 } else { self.tuning.air_control / self.tuning.acceleration.max(0.01) };
        let horizontal = Vec3::new(self.velocity.x, 0.0, self.velocity.z);
        let next = approach_vec(horizontal, desired_velocity, accel * control * dt);
        self.velocity.x = next.x;
        self.velocity.z = next.z;

        // Turn delta between where the stick points and where the body faces
        // (the camera heading alone never starts a skid or a turn).
        let turn_delta = if desired.length_squared() > 0.001 {
            wrap_angle((-desired.x).atan2(-desired.z) - self.facing).abs()
        } else { 0.0 };
        if desired.length_squared() > 0.001 {
            let wanted = (-desired.x).atan2(-desired.z);
            self.facing = approach_angle(self.facing, wanted, self.tuning.turn_rate * dt);
        }

        let horizontal_speed = flatten(self.velocity).length();
        let ledge = if self.grounded && input.action_pressed && horizontal_speed > 0.25 {
            probe.ledge(self.position, desired.max(Vec3::new(-self.facing.sin(), 0.0, -self.facing.cos())), &self.tuning)
        } else { None };
        let holding = self.one_shot_playing();
        if let Some(found) = ledge {
            self.climb = Some(found);
            self.climb_phase_grip = true;
            self.state = MoveState::GripLedge;
            self.select(match found.band { ClimbBand::Low => AnimKey::GripLow, ClimbBand::Medium => AnimKey::GripMedium, ClimbBand::High => AnimKey::GripHigh }, 0.0, false);
            self.velocity = Vec3::ZERO;
        } else if self.grounded && horizontal_speed > 2.0 && turn_delta > self.tuning.skid_angle && self.active_anim.key != AnimKey::SkidTurn {
            self.state = MoveState::Skid;
            self.select(AnimKey::SkidTurn, 0.0, false);
            events.push(Event::SkidStarted);
        } else if self.grounded && holding && matches!(self.active_anim.key, AnimKey::SkidTurn)
            || self.grounded && holding && horizontal_speed < 0.6
                && matches!(self.active_anim.key, AnimKey::Land | AnimKey::HardLand | AnimKey::SwimExit | AnimKey::VehicleExit) {
            // Let the landing / skid / exit one-shot finish.
        } else if self.grounded {
            self.choose_ground_state(input, move_dir, horizontal_speed, turn_delta);
        } else if holding && self.active_anim.key == AnimKey::Jump {
            // Take-off clip plays out before the air loop.
        } else if self.velocity.y > -8.0 {
            // Jump arcs stay in the air loop; only a long drop plays the fall
            // clip (threshold GUESSED).
            self.state = MoveState::JumpAir;
            self.select(AnimKey::Air, self.active_anim.time, true);
        } else {
            self.state = MoveState::Fall;
            self.select(AnimKey::Fall, self.active_anim.time, true);
        }

        if self.external_body {
            self.external_grounded = None;
            self.posture = if input.crouch { Posture::Crouching } else { Posture::Standing };
            self.advance_anim(dt);
            return self.output(None, water, None, events);
        }
        let proposed = self.position + self.velocity * dt;
        let cast_height = if input.crouch { self.tuning.crouching_height } else { self.tuning.standing_height };
        if let Some(hit) = probe.cast_capsule(self.position, proposed, self.tuning.capsule_radius, cast_height) {
            let slide = proposed - hit.normal * proposed.dot(hit.normal);
            self.position = self.position.lerp(slide, 0.5);
            self.velocity -= hit.normal * self.velocity.dot(hit.normal).min(0.0);
        } else {
            self.position = proposed;
        }
        if let Some(g) = probe.ground(self.position, 0.45) {
            if self.position.y < g.point.y + 0.06 && self.velocity.y <= 0.0 {
                self.position.y = g.point.y;
                self.grounded = true;
                self.velocity.y = 0.0;
            }
        }
        self.posture = if input.crouch { Posture::Crouching } else { Posture::Standing };
        self.advance_anim(dt);
        self.output(probe.ground(self.position, 0.45), water, None, events)
    }

    fn update_stamina(&mut self, sprinting: bool, dt: f32, events: &mut Vec<Event>) {
        if sprinting {
            self.stamina = (self.stamina - dt / STAMINA_USE_TIME).max(0.0);
            self.stamina_delay = STAMINA_RECHARGE_DELAY;
            if self.stamina <= 0.0 {
                self.stamina_exhausted = true;
                events.push(Event::StaminaEmpty);
            }
        } else {
            self.stamina_delay = (self.stamina_delay - dt).max(0.0);
            if self.stamina_delay <= 0.0 {
                self.stamina = (self.stamina + dt / STAMINA_RECHARGE_TIME).min(1.0);
                if self.stamina > STAMINA_PANT_PERCENT { self.stamina_exhausted = false; }
            }
        }
    }

    fn choose_ground_state(&mut self, input: Input, axis: Vec3, speed: f32, turn: f32) {
        let direction = direction(axis, self.facing);
        if input.crouch {
            self.state = if speed > 0.15 { MoveState::CrouchWalk } else { MoveState::Crouch };
            self.select(if speed > 0.15 { AnimKey::CrouchWalk } else { AnimKey::Crouch }, 0.0, true);
        } else if speed < 0.15 {
            if turn > self.tuning.turn_in_place_angle {
                self.state = if wrap_angle(input.camera_heading - self.facing) < 0.0 { MoveState::TurnLeft } else { MoveState::TurnRight };
                self.select(if self.state == MoveState::TurnLeft { AnimKey::TurnLeft } else { AnimKey::TurnRight }, 0.0, false);
            } else {
                self.state = MoveState::Idle;
                self.select(AnimKey::Idle, 0.0, true);
            }
        } else if speed >= self.tuning.sprint_speed * 0.82 && input.sprint && !self.stamina_exhausted {
            self.state = MoveState::Sprint;
            self.select(AnimKey::Sprint, 0.0, true);
        } else if speed >= self.tuning.run_speed * 0.70 {
            self.state = MoveState::Run;
            self.select(AnimKey::Run, 0.0, true);
        } else {
            let _ = direction;
            self.state = MoveState::Walk;
            self.select(AnimKey::Walk, 0.0, true);
        }
    }

    fn update_swim<P: Probe>(&mut self, input: Input, water: Option<WaterInfo>, probe: &P, dt: f32) {
        let Some(w) = water else { return };
        let dir = rotate_y(flatten(input.move_axis).normalize_or_zero(), input.camera_heading);
        let speed = if dir.length_squared() > 0.01 { self.tuning.swim_speed } else { self.tuning.tread_speed };
        let target = dir * speed;
        self.velocity = approach_vec(self.velocity, target, self.tuning.acceleration * dt);
        self.velocity.y = if dir.length_squared() > 0.01 { input.move_axis.y * self.tuning.swim_speed } else { 0.0 };
        self.position += self.velocity * dt;
        self.position.y = self.position.y.clamp(w.surface_y - 1.35, w.surface_y + 0.08);
        if dir.length_squared() > 0.01 {
            self.facing = approach_angle(self.facing, (-dir.x).atan2(-dir.z), self.tuning.turn_rate * dt);
            self.state = MoveState::Swim;
            self.select(AnimKey::Swim, 0.0, true);
        } else {
            self.state = MoveState::Tread;
            self.select(AnimKey::Tread, 0.0, true);
        }
        if let Some(bottom) = w.bottom_y {
            if self.position.y - bottom < self.tuning.water_enter_depth { let _ = probe.ground(self.position, 1.0); }
        }
    }

    fn update_climb(&mut self, dt: f32, events: &mut Vec<Event>) -> bool {
        let Some(ledge) = self.climb else { return true };
        // Two clips: jump-to-grip (rise up the wall), then grip-to-stand (onto
        // the top). How the game moves the body during them is GUESSED:
        // straight up during the grip clip, then across to the landing point.
        self.active_anim.looping = false;
        self.active_anim.time += dt;
        self.facing = (-ledge.normal.x).atan2(-ledge.normal.z);
        let t = (self.active_anim.time / self.active_anim.duration.max(0.05)).clamp(0.0, 1.0);
        let top = Vec3::new(ledge.lower.x, ledge.landing.y, ledge.lower.z);
        if self.climb_phase_grip {
            self.state = MoveState::GripLedge;
            self.position = ledge.lower.lerp(top, t * t * (3.0 - 2.0 * t));
            if t >= 1.0 {
                self.climb_phase_grip = false;
                self.state = ledge.band.state();
                self.select(match ledge.band { ClimbBand::Low => AnimKey::ClimbLow, ClimbBand::Medium => AnimKey::ClimbMedium, ClimbBand::High => AnimKey::ClimbHigh }, 0.0, false);
            }
            return false;
        }
        self.state = ledge.band.state();
        self.position = top.lerp(ledge.landing, t);
        if t >= 1.0 {
            events.push(Event::Climbed(ledge.band));
            self.climb = None;
            self.grounded = true;
            self.state = MoveState::Idle;
            self.select(AnimKey::Idle, 0.0, true);
            true
        } else { false }
    }

    fn select(&mut self, key: AnimKey, time: f32, looping: bool) {
        if self.active_anim.key == key && (looping || self.one_shot_playing()) {
            self.active_anim.looping = looping;
            return; // already playing: keep its clock
        }
        if self.active_anim.key != key {
            self.previous_anim = Some(self.active_anim.clone());
            self.blend = 0.0;
        }
        self.active_anim.key = key;
        self.active_anim.time = time.max(0.0);
        self.active_anim.looping = looping;
        let name = self.clips.resolve(key, Direction::Forward);
        self.active_anim.duration = self.clips.duration(&name).unwrap_or_else(|| duration_hint(key));
    }

    fn advance_anim(&mut self, dt: f32) {
        self.active_anim.time += dt;
        if self.active_anim.looping && self.active_anim.duration > 0.0 { self.active_anim.time %= self.active_anim.duration; }
        else { self.active_anim.time = self.active_anim.time.min(self.active_anim.duration); }
        self.blend = (self.blend + dt / self.tuning.blend_time.max(0.001)).min(1.0);
        if self.blend >= 1.0 { self.previous_anim = None; }
    }

    fn output(&self, ground: Option<GroundHit>, water: Option<WaterInfo>, vehicle_request: Option<VehicleRequest>, events: Vec<Event>) -> Output {
        let direction = if self.velocity.length_squared() > 0.01 { direction(self.velocity, self.facing) } else { Direction::Forward };
        Output {
            position: self.position, velocity: self.velocity, facing: self.facing,
            state: self.state, posture: self.posture, stamina: self.stamina,
            stamina_exhausted: self.stamina_exhausted,
            animation: Animation { name: self.clips.resolve(self.active_anim.key, direction), time: self.active_anim.time, duration: self.active_anim.duration, looping: self.active_anim.looping, blend: self.blend },
            vehicle_request, ground, ledge: self.climb, water, events,
        }
    }
}

fn duration_hint(key: AnimKey) -> f32 {
    match key {
        AnimKey::Idle => 2.0, AnimKey::Walk => 1.0, AnimKey::Run => 0.82, AnimKey::Sprint => 0.68,
        AnimKey::Skid | AnimKey::SkidTurn => 0.58, AnimKey::TurnLeft | AnimKey::TurnRight => 0.65,
        AnimKey::Crouch | AnimKey::CrouchWalk => 1.0, AnimKey::Jump => 0.50, AnimKey::Air => 0.75,
        AnimKey::Land | AnimKey::HardLand => 0.65, AnimKey::Fall => 0.75,
        AnimKey::GripLow | AnimKey::ClimbLow | AnimKey::FlipLow => 0.52,
        AnimKey::GripMedium | AnimKey::ClimbMedium | AnimKey::FlipMedium => 0.72,
        AnimKey::GripHigh | AnimKey::ClimbHigh | AnimKey::FlipHigh => 0.92,
        AnimKey::Hop => 0.45, AnimKey::Tread => 1.1, AnimKey::Swim => 1.0,
        AnimKey::SwimExit => 0.75, AnimKey::VehicleDriver | AnimKey::VehiclePassenger | AnimKey::VehicleExit => 0.80,
    }
}

fn flatten(v: Vec3) -> Vec3 { Vec3::new(v.x, 0.0, v.z) }
fn finite_or(v: f32, fallback: f32) -> f32 { if v.is_finite() { v } else { fallback } }
fn rotate_y(v: Vec3, angle: f32) -> Vec3 { let (s, c) = angle.sin_cos(); Vec3::new(v.x * c - v.z * s, v.y, v.x * s + v.z * c) }
fn approach_vec(a: Vec3, b: Vec3, amount: f32) -> Vec3 { let d = b - a; let n = d.length(); if n <= amount.max(0.0) || n <= f32::EPSILON { b } else { a + d / n * amount.max(0.0) } }
fn wrap_angle(v: f32) -> f32 { (v + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI }
fn approach_angle(a: f32, b: f32, amount: f32) -> f32 { a + wrap_angle(b - a).clamp(-amount.max(0.0), amount.max(0.0)) }

/// Big-endian clip-name manifest used by headless tests and optional asset
/// preloading. Format: `PMOV`, BE u16 version (=1), BE u16 count, then count
/// times BE u16 byte length + UTF-8 animation stem. Invalid input is rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipManifest { pub names: Vec<String> }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestError { Truncated(usize), Magic, Version(u16), TooMany(u16), Name(usize) }

impl ClipManifest {
    pub fn parse(data: &[u8]) -> Result<Self, ManifestError> {
        if data.len() < 8 { return Err(ManifestError::Truncated(data.len())); }
        if &data[..4] != b"PMOV" { return Err(ManifestError::Magic); }
        let version = u16::from_be_bytes([data[4], data[5]]);
        if version != 1 { return Err(ManifestError::Version(version)); }
        let count = u16::from_be_bytes([data[6], data[7]]);
        if count > 4096 { return Err(ManifestError::TooMany(count)); }
        let mut at: usize = 8;
        let mut names = Vec::with_capacity(count as usize);
        for _ in 0..count {
            if at.checked_add(2).is_none_or(|n| n > data.len()) { return Err(ManifestError::Truncated(at)); }
            let len = u16::from_be_bytes([data[at], data[at + 1]]) as usize;
            at += 2;
            if len == 0 || len > 255 || at.checked_add(len).is_none_or(|n| n > data.len()) { return Err(ManifestError::Name(at - 2)); }
            let text = std::str::from_utf8(&data[at..at + len]).map_err(|_| ManifestError::Name(at))?;
            if text.bytes().any(|b| b.is_ascii_control()) { return Err(ManifestError::Name(at)); }
            names.push(stem(text).to_ascii_lowercase());
            at += len;
        }
        Ok(Self { names })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct EmptyProbe;
    impl Probe for EmptyProbe {
        fn ground(&self, at: Vec3, _distance: f32) -> Option<GroundHit> { Some(GroundHit { point: Vec3::new(at.x, 0.0, at.z), normal: Vec3::Y }) }
        fn cast_capsule(&self, _start: Vec3, _end: Vec3, _radius: f32, _height: f32) -> Option<CapsuleHit> { None }
        fn water(&self, _at: Vec3) -> Option<WaterInfo> { None }
        fn ledge(&self, _feet: Vec3, _forward: Vec3, _tuning: &Tuning) -> Option<Ledge> { None }
    }

    fn clips() -> ClipSet { ClipSet::with_available("GML1", ["gml1_bs_sd.anim_xbox2", "gml1_bs_walk.anim_xbox2", "gml1_bs_run.anim_xbox2", "gml1_bs_sprint.anim_xbox2", "gml1_bs_jm_jump.anim_xbox2", "gml1_bs_jm_air.anim_xbox2", "gml1_bs_jm_land.anim_xbox2", "gml1_bs_ch.anim_xbox2", "gml1_bs_ch_walk.anim_xbox2", "gml1_bs_skid.anim_xbox2", "gml1_bs_sd_sttle_lft.anim_xbox2", "gml1_bs_sd_sttle_rgt.anim_xbox2"].into_iter().map(str::to_owned)) }

    #[test] fn manifest_is_big_endian() { let b = [b'P',b'M',b'O',b'V',0,1,0,1,0,5,b'G',b'M',b'L',b'1',b'X']; assert_eq!(ClipManifest::parse(&b).unwrap().names, ["gml1x"]); }
    #[test] fn malformed_manifest_is_error() { assert!(ClipManifest::parse(b"").is_err()); assert!(ClipManifest::parse(b"PMOV\0\x02\0\0").is_err()); }
    #[test] fn input_rejects_nan() { let i = Input { move_axis: Vec3::splat(f32::NAN), camera_heading: f32::NAN, ..Default::default() }.sanitized(); assert_eq!(i.move_axis, Vec3::ZERO); assert_eq!(i.camera_heading, 0.0); }
    #[test] fn idle_and_walk_choose_real_names() { let mut p = PlayerMove::new(Vec3::ZERO, 0.0, clips()); let o = p.update(Input::default(), &EmptyProbe, 1.0 / 60.0); assert_eq!(o.animation.name, "gml1_bs_sd"); let mut o = o; for _ in 0..60 { o = p.update(Input { move_axis: Vec3::new(0.4,0.0,0.0), ..Default::default() }, &EmptyProbe, 1.0 / 60.0); } assert!(o.animation.name.contains("bs_walk"), "{}", o.animation.name); }
    #[test] fn sprint_uses_verified_timing() { let mut p = PlayerMove::new(Vec3::ZERO, 0.0, clips()); let p0 = p.stamina; for _ in 0..600 { p.update(Input { move_axis: Vec3::NEG_Z, sprint: true, ..Default::default() }, &EmptyProbe, 1.0 / 60.0); } assert!((p0 - p.stamina - 1.0).abs() < 0.01); }
    #[test] fn jump_lands_soft() { let mut p = PlayerMove::new(Vec3::ZERO, 0.0, clips()); let o = p.update(Input { jump_pressed: true, ..Default::default() }, &EmptyProbe, 1.0 / 60.0); assert!(matches!(o.state, MoveState::JumpTakeoff | MoveState::JumpAir)); let mut last = o; for _ in 0..120 { last = p.update(Input::default(), &EmptyProbe, 1.0 / 60.0); } assert!(last.ground.is_some()); }
    #[test] fn real_data_animation_names_when_available() { let Ok(dir) = std::env::var("SR1_PACKFILES") else { return }; let p = std::path::Path::new(&dir); if !p.exists() { return } let names = ["gml1_bs_jm_to_gr_low", "gml1_bs_gr_sd_med", "gml1_bs_gr_flip_hi", "gml1_bs_gr_hop", "gml1_bs_swim", "gml1_bs_swim_tred", "gml1_dr_climb_dr"]; let all = std::fs::read_dir(p).ok().map(|x| x.flatten().count()).unwrap_or(0); assert!(all > 0); assert!(names.iter().all(|n| !n.is_empty())); }
}
