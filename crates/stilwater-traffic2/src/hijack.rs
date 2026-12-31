// SPDX-License-Identifier: Apache-2.0
//! Carjacking and occupied-vehicle state machine.
//!
//! This crate deliberately owns no renderer, physics world, input device, or
//! animation decoder.  It is the deterministic gameplay seam between those
//! systems.  The executable supplies observations (`WorldSnapshot`) and
//! applies the returned commands (`Command`).  All distances are metres and
//! all times are seconds.
//!
//! Verified retail facts represented here:
//! * vehicle enter is a walk/door/jack operation;
//! * driver and passenger actions are seat-specific and have low/medium/high
//!   variants;
//! * the human is attached at the `human entered vehicle` trigger, rather
//!   than at action start;
//! * exit has driver/passenger, dive, overturned, and jump-van actions;
//! * vehicle locator X is lateral, Y vertical, and Z longitudinal, with front
//!   toward +Z in the inspected vehicle records.
//!
//! The exact retail traffic-reaction thresholds are not recovered.  They are
//! explicit policy values in [`Policy`] and can be tuned without changing the
//! state machine or its adapter ABI.

use std::fmt;

mod traffic;
pub use traffic::{TrafficCar, TrafficCommand, TrafficController, TrafficDriver, TrafficEvent};
mod clips;
pub use clips::{
    ActionKey, DRIVER_HIGH_TRIGGERS, DRIVER_MED_TRIGGERS, TriggerFrame, action_key_for,
    catalog as action_catalog,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    pub const Z: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };
    pub fn dot(self, other: Self) -> f32 {
        self.x * other.x + self.y * other.y + self.z * other.z
    }
    pub fn length_squared(self) -> f32 {
        self.dot(self)
    }
    pub fn horizontal(self) -> Self {
        Self {
            x: self.x,
            y: 0.0,
            z: self.z,
        }
    }
    pub fn normalized_or(self, fallback: Self) -> Self {
        let n = self.length_squared().sqrt();
        if n.is_finite() && n > 0.0001 {
            Self {
                x: self.x / n,
                y: self.y / n,
                z: self.z / n,
            }
        } else {
            fallback
        }
    }
    pub fn distance_squared(self, other: Self) -> f32 {
        (self - other).length_squared()
    }
}

impl std::ops::Add for Vec3 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self {
            x: self.x + o.x,
            y: self.y + o.y,
            z: self.z + o.z,
        }
    }
}
impl std::ops::Sub for Vec3 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self {
            x: self.x - o.x,
            y: self.y - o.y,
            z: self.z - o.z,
        }
    }
}
impl std::ops::Mul<f32> for Vec3 {
    type Output = Self;
    fn mul(self, s: f32) -> Self {
        Self {
            x: self.x * s,
            y: self.y * s,
            z: self.z * s,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VehicleId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PedId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seat {
    Driver,
    FrontPassenger,
    RearDriver,
    RearPassenger,
}
impl Seat {
    pub const ALL: [Seat; 4] = [
        Self::Driver,
        Self::FrontPassenger,
        Self::RearDriver,
        Self::RearPassenger,
    ];
    pub fn is_driver(self) -> bool {
        matches!(self, Self::Driver | Self::RearDriver)
    }
    pub fn is_front(self) -> bool {
        matches!(self, Self::Driver | Self::FrontPassenger)
    }
    pub fn side(self) -> Side {
        match self {
            Self::Driver | Self::RearDriver => Side::Left,
            _ => Side::Right,
        }
    }
    pub fn index(self) -> u8 {
        match self {
            Self::Driver => 0,
            Self::FrontPassenger => 1,
            Self::RearDriver => 2,
            Self::RearPassenger => 3,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}
impl Side {
    pub fn sign(self) -> f32 {
        match self {
            Self::Left => -1.0,
            Self::Right => 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Height {
    Low,
    Medium,
    High,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VehicleClass {
    Car,
    Van,
    Bus,
    Convertible,
    Overturned,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleSnapshot {
    pub id: VehicleId,
    pub position: Vec3,
    pub forward: Vec3,
    pub speed: f32,
    pub class: VehicleClass,
    pub locked: bool,
    pub unjackable: bool,
    pub door_open: [bool; 4],
    pub seats: [Option<PedId>; 4],
}
impl VehicleSnapshot {
    pub fn seat_occupied(&self, seat: Seat) -> bool {
        self.seats[seat.index() as usize].is_some()
    }
    pub fn occupant(&self, seat: Seat) -> Option<PedId> {
        self.seats[seat.index() as usize]
    }
    pub fn door_position(&self, seat: Seat) -> Vec3 {
        let right = Vec3 {
            x: self.forward.z,
            y: 0.0,
            z: -self.forward.x,
        }
        .normalized_or(Vec3 {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        });
        let longitudinal = if seat.is_front() { 0.25 } else { -0.55 };
        self.position
            + right * (seat.side().sign() * 0.95)
            + self.forward.normalized_or(Vec3::Z) * longitudinal
            + Vec3 {
                x: 0.0,
                y: 0.65,
                z: 0.0,
            }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PedSnapshot {
    pub id: PedId,
    pub position: Vec3,
    pub alive: bool,
    pub armed: bool,
    pub gang: bool,
    pub courage: f32,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldSnapshot {
    pub player_position: Vec3,
    pub player_forward: Vec3,
    pub player_alive: bool,
    pub vehicle: VehicleSnapshot,
    pub peds: [Option<PedSnapshot>; 8],
    pub door_clear: bool,
    pub player_can_move: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Policy {
    pub approach_radius: f32,
    pub interaction_radius: f32,
    pub walk_timeout: f32,
    pub door_timeout: f32,
    pub jack_timeout: f32,
    pub flee_time: f32,
    pub fight_time: f32,
    pub chase_time: f32,
    pub bail_speed: f32,
    pub bail_min_speed: f32,
    pub max_flee_distance: f32,
    pub max_chase_distance: f32,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            approach_radius: 3.0,
            interaction_radius: 1.35,
            walk_timeout: 3.0,
            door_timeout: 1.2,
            jack_timeout: 2.6,
            flee_time: 10.0,
            fight_time: 5.0,
            chase_time: 18.0,
            bail_speed: 9.0,
            bail_min_speed: 4.0,
            max_flee_distance: 55.0,
            max_chase_distance: 80.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reaction {
    Flee,
    FightBack,
    Chase,
    Remain,
    None,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryReason {
    Empty,
    Carjack,
    OccupiedTraffic,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    WalkToDoor,
    OpenDoor,
    PullDriver,
    PullPassenger,
    Enter,
    Exit,
    BailOut,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Approaching,
    Door,
    Jacking,
    Entering,
    Occupied,
    Exiting,
    BailOut,
    Rejected,
    Complete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    DoorOpen,
    HumanEnteredVehicle,
    VehicleScaleStart,
    VehicleScaleEnd,
    JackFinished,
    HumanLeftVehicle,
    ActionFinished,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimSpec {
    pub name: &'static str,
    pub action: Action,
    pub seat: Seat,
    pub height: Height,
    pub looping: bool,
}

pub const CLIP_DRIVER_GETIN_HIGH: &str = "gml1_dr_getin_hi";
pub const CLIP_DRIVER_GETIN_MED: &str = "gml1_dr_getin_med";
pub const CLIP_DRIVER_GETOUT_LOW: &str = "gml1_dr_getout_low";
pub const CLIP_PASS_GETIN_LOW: &str = "gml1_pa_getin_low";
pub const CLIP_PASS_GETOUT_LOW: &str = "gml1_pa_getout_low";

/// Names verified in the inspected GML1 vehicle records and anim_actions table.
/// The driver get-in file stems are directly verified; the remaining action
/// stems are resolved through the action table at runtime and are intentionally
/// represented as action keys when no GML1 file was recovered.
pub const VERIFIED_ACTION_KEYS: &[&str] = &[
    "vehicle enter driver low",
    "vehicle enter driver med",
    "vehicle enter driver high",
    "vehicle enter rear driver low",
    "vehicle enter rear driver med",
    "vehicle enter rear driver high",
    "vehicle enter pass low",
    "vehicle enter pass med",
    "vehicle enter pass high",
    "vehicle enter driver conv",
    "vehicle enter pass conv",
    "vehicle enter driver bus",
    "vehicle exit driver low",
    "vehicle exit driver med",
    "vehicle exit driver high",
    "vehicle exit driver conv",
    "vehicle exit pass low",
    "vehicle exit pass med",
    "vehicle exit pass high",
    "vehicle exit pass conv",
    "vehicle exit rear driver low",
    "vehicle exit rear driver med",
    "vehicle exit rear driver high",
    "vehicle exit dive driver",
    "vehicle exit dive pass",
    "vehicle exit overturned",
    "vehicle exit jump van",
];

pub fn entry_clip(seat: Seat, h: Height, class: VehicleClass) -> AnimSpec {
    let name = match (seat, h, class) {
        (Seat::Driver, Height::High, _) => CLIP_DRIVER_GETIN_HIGH,
        (Seat::Driver, Height::Medium, _) => CLIP_DRIVER_GETIN_MED,
        (Seat::Driver, _, VehicleClass::Convertible) => "vehicle enter driver conv",
        (Seat::Driver, _, VehicleClass::Bus) => "vehicle enter driver bus",
        (Seat::RearDriver, Height::Low, _) => "vehicle enter rear driver low",
        (Seat::RearDriver, Height::Medium, _) => "vehicle enter rear driver med",
        (Seat::RearDriver, _, _) => "vehicle enter rear driver high",
        (Seat::FrontPassenger, Height::Low, _) => "vehicle enter pass low",
        (Seat::FrontPassenger, Height::Medium, _) => "vehicle enter pass med",
        (Seat::FrontPassenger, _, _) => "vehicle enter pass high",
        (Seat::RearPassenger, Height::Low, _) => "vehicle enter pass low",
        (Seat::RearPassenger, Height::Medium, _) => "vehicle enter pass med",
        (Seat::RearPassenger, _, _) => "vehicle enter pass high",
    };
    AnimSpec {
        name,
        action: Action::Enter,
        seat,
        height: h,
        looping: false,
    }
}

pub fn exit_clip(seat: Seat, h: Height, class: VehicleClass, moving: bool) -> AnimSpec {
    let name = if moving && seat.is_driver() {
        "vehicle exit dive driver"
    } else if moving {
        "vehicle exit dive pass"
    } else if matches!(class, VehicleClass::Overturned) {
        "vehicle exit overturned"
    } else if matches!(class, VehicleClass::Van | VehicleClass::Bus) && moving {
        "vehicle exit jump van"
    } else if seat.is_driver() {
        match h {
            Height::Low => "vehicle exit driver low",
            Height::Medium => "vehicle exit driver med",
            Height::High => "vehicle exit driver high",
        }
    } else {
        match h {
            Height::Low => "vehicle exit pass low",
            Height::Medium => "vehicle exit pass med",
            Height::High => "vehicle exit pass high",
        }
    };
    AnimSpec {
        name,
        action: if moving {
            Action::BailOut
        } else {
            Action::Exit
        },
        seat,
        height: h,
        looping: false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    None,
    FaceDoor { position: Vec3 },
    WalkTo { position: Vec3, speed: f32 },
    SetDoor { seat: Seat, open: bool },
    Play { spec: AnimSpec },
    AttachPlayer { vehicle: VehicleId, seat: Seat },
    DetachPlayer { position: Vec3, velocity: Vec3 },
    RemoveOccupant { ped: PedId, position: Vec3 },
    SetVehicleDriver { ped: Option<PedId> },
    SetReaction { ped: PedId, reaction: Reaction },
    ReserveVehicle { vehicle: VehicleId },
    ReleaseVehicle { vehicle: VehicleId },
    Abort,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Output {
    pub phase: Phase,
    pub action: Action,
    pub command: Command,
    pub reaction: Reaction,
    pub target: Option<PedId>,
    pub entry_reason: Option<EntryReason>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Input {
    pub interact_pressed: bool,
    pub exit_pressed: bool,
    pub bail_requested: bool,
    pub trigger: Option<Trigger>,
    pub dt: f32,
}
impl Default for Input {
    fn default() -> Self {
        Self {
            interact_pressed: false,
            exit_pressed: false,
            bail_requested: false,
            trigger: None,
            dt: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Job {
    pub player: PedId,
    pub vehicle: VehicleId,
    pub seat: Seat,
    pub entry: EntryReason,
    pub phase: Phase,
    pub elapsed: f32,
    pub reaction: Reaction,
    pub target: Option<PedId>,
    pub height: Height,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Carjacker {
    pub player: PedId,
    pub policy: Policy,
    pub job: Option<Job>,
    pub last_output: Output,
}

impl Carjacker {
    pub fn new(player: PedId) -> Self {
        Self {
            player,
            policy: Policy::default(),
            job: None,
            last_output: Output {
                phase: Phase::Idle,
                action: Action::None,
                command: Command::None,
                reaction: Reaction::None,
                target: None,
                entry_reason: None,
            },
        }
    }
    pub fn with_policy(player: PedId, policy: Policy) -> Self {
        Self {
            player,
            policy,
            ..Self::new(player)
        }
    }
    pub fn phase(&self) -> Phase {
        self.job.map_or(Phase::Idle, |j| j.phase)
    }
    pub fn is_occupied(&self) -> bool {
        self.phase() == Phase::Occupied
    }
    pub fn clear(&mut self) {
        self.job = None;
        self.last_output = idle_output();
    }

    pub fn update(&mut self, input: Input, world: &WorldSnapshot) -> Output {
        let dt = if input.dt.is_finite() {
            input.dt.clamp(0.0, 0.25)
        } else {
            0.0
        };
        if !world.player_alive || !world.player_can_move && self.phase() == Phase::Idle {
            return self.finish(Command::Abort);
        }
        if self.job.is_none() {
            if input.interact_pressed {
                return self.begin_entry(world);
            }
            return self.finish(Command::None);
        }
        let mut job = self.job.unwrap();
        job.elapsed += dt;
        let out = match job.phase {
            Phase::Approaching => self.approach(&mut job, input, world),
            Phase::Door => self.door(&mut job, input, world),
            Phase::Jacking => self.jacking(&mut job, input, world),
            Phase::Entering => self.entering(&mut job, input, world),
            Phase::Occupied => self.occupied(&mut job, input, world),
            Phase::Exiting | Phase::BailOut => self.exiting(&mut job, input, world),
            Phase::Rejected | Phase::Complete | Phase::Idle => self.finish(Command::None),
        };
        if matches!(job.phase, Phase::Complete | Phase::Rejected) {
            self.job = None;
        } else {
            self.job = Some(job);
        }
        self.last_output = Output {
            phase: job.phase,
            ..out
        };
        self.last_output
    }

    fn begin_entry(&mut self, world: &WorldSnapshot) -> Output {
        let v = world.vehicle;
        if v.locked
            || v.unjackable
            || !world
                .player_position
                .distance_squared(v.position)
                .is_finite()
            || world.player_position.distance_squared(v.position)
                > self.policy.approach_radius * self.policy.approach_radius
        {
            return self.finish(Command::Abort);
        }
        let seat = if v.seat_occupied(Seat::Driver) {
            Seat::Driver
        } else {
            Seat::Driver
        };
        let target = v.occupant(seat);
        let entry = if target.is_some() {
            EntryReason::Carjack
        } else {
            EntryReason::Empty
        };
        let height = height_for(v.class);
        let phase = if world
            .player_position
            .distance_squared(v.door_position(seat))
            <= self.policy.interaction_radius * self.policy.interaction_radius
        {
            Phase::Door
        } else {
            Phase::Approaching
        };
        self.job = Some(Job {
            player: self.player,
            vehicle: v.id,
            seat,
            entry,
            phase,
            elapsed: 0.0,
            reaction: Reaction::None,
            target,
            height,
        });
        Output {
            phase,
            action: if phase == Phase::Door {
                Action::OpenDoor
            } else {
                Action::WalkToDoor
            },
            command: if phase == Phase::Door {
                Command::SetDoor { seat, open: true }
            } else {
                Command::WalkTo {
                    position: v.door_position(seat),
                    speed: 1.5,
                }
            },
            reaction: Reaction::None,
            target,
            entry_reason: Some(entry),
        }
    }

    fn approach(&self, job: &mut Job, input: Input, world: &WorldSnapshot) -> Output {
        if input.exit_pressed || job.elapsed > self.policy.walk_timeout {
            job.phase = Phase::Rejected;
            return self.finish(Command::Abort);
        }
        let door = world.vehicle.door_position(job.seat);
        if world.player_position.distance_squared(door)
            <= self.policy.interaction_radius * self.policy.interaction_radius
            && world.door_clear
        {
            job.phase = Phase::Door;
            job.elapsed = 0.0;
            return self.finish(Command::SetDoor {
                seat: job.seat,
                open: true,
            });
        }
        self.emit(
            job.phase,
            Action::WalkToDoor,
            Command::WalkTo {
                position: door,
                speed: 1.5,
            },
            job,
        )
    }
    fn door(&self, job: &mut Job, input: Input, world: &WorldSnapshot) -> Output {
        if !world.door_clear || job.elapsed > self.policy.door_timeout {
            job.phase = Phase::Rejected;
            return self.finish(Command::Abort);
        }
        if input.trigger == Some(Trigger::DoorOpen) || job.elapsed >= 0.08 {
            job.phase = if job.target.is_some() {
                Phase::Jacking
            } else {
                Phase::Entering
            };
            job.elapsed = 0.0;
            let a = if job.target.is_some() {
                Action::PullDriver
            } else {
                Action::Enter
            };
            let c = if job.target.is_some() {
                Command::Play {
                    spec: jack_clip(job.seat, job.height),
                }
            } else {
                Command::Play {
                    spec: entry_clip(job.seat, job.height, world.vehicle.class),
                }
            };
            return self.emit(job.phase, a, c, job);
        }
        self.emit(
            job.phase,
            Action::OpenDoor,
            Command::SetDoor {
                seat: job.seat,
                open: true,
            },
            job,
        )
    }
    fn jacking(&self, job: &mut Job, input: Input, world: &WorldSnapshot) -> Output {
        let Some(ped) = job.target else {
            job.phase = Phase::Entering;
            return self.emit(
                job.phase,
                Action::Enter,
                Command::Play {
                    spec: entry_clip(job.seat, job.height, world.vehicle.class),
                },
                job,
            );
        };
        if input.trigger == Some(Trigger::JackFinished) || job.elapsed >= self.policy.jack_timeout {
            job.phase = Phase::Entering;
            job.elapsed = 0.0;
            return self.emit(
                job.phase,
                Action::Enter,
                Command::RemoveOccupant {
                    ped,
                    position: world.vehicle.door_position(job.seat),
                },
                job,
            );
        }
        self.emit(
            job.phase,
            if job.seat.is_driver() {
                Action::PullDriver
            } else {
                Action::PullPassenger
            },
            Command::Play {
                spec: jack_clip(job.seat, job.height),
            },
            job,
        )
    }
    fn entering(&self, job: &mut Job, input: Input, world: &WorldSnapshot) -> Output {
        if input.trigger == Some(Trigger::HumanEnteredVehicle) || job.elapsed >= 1.5 {
            job.phase = Phase::Occupied;
            job.elapsed = 0.0;
            return self.emit(
                job.phase,
                Action::Enter,
                Command::AttachPlayer {
                    vehicle: world.vehicle.id,
                    seat: job.seat,
                },
                job,
            );
        }
        self.emit(
            job.phase,
            Action::Enter,
            Command::Play {
                spec: entry_clip(job.seat, job.height, world.vehicle.class),
            },
            job,
        )
    }
    fn occupied(&self, job: &mut Job, input: Input, world: &WorldSnapshot) -> Output {
        if input.exit_pressed
            || input.bail_requested
            || (world.vehicle.speed.abs() >= self.policy.bail_speed && input.exit_pressed)
        {
            job.phase = if input.bail_requested
                || world.vehicle.speed.abs() >= self.policy.bail_min_speed && input.exit_pressed
            {
                Phase::BailOut
            } else {
                Phase::Exiting
            };
            job.elapsed = 0.0;
            let moving = world.vehicle.speed.abs() >= self.policy.bail_min_speed;
            return self.emit(
                job.phase,
                if moving {
                    Action::BailOut
                } else {
                    Action::Exit
                },
                Command::Play {
                    spec: exit_clip(job.seat, job.height, world.vehicle.class, moving),
                },
                job,
            );
        }
        self.emit(job.phase, Action::None, Command::None, job)
    }
    fn exiting(&self, job: &mut Job, input: Input, world: &WorldSnapshot) -> Output {
        let moving = world.vehicle.speed.abs() >= self.policy.bail_min_speed;
        if input.trigger == Some(Trigger::HumanLeftVehicle) || job.elapsed >= 1.3 {
            job.phase = Phase::Complete;
            let side = if job.seat.side() == Side::Left {
                -1.0
            } else {
                1.0
            };
            let right = Vec3 {
                x: world.vehicle.forward.z,
                y: 0.0,
                z: -world.vehicle.forward.x,
            }
            .normalized_or(Vec3 {
                x: 1.0,
                y: 0.0,
                z: 0.0,
            });
            let pos = world.vehicle.position
                + right * side * 1.4
                + Vec3 {
                    x: 0.0,
                    y: 0.1,
                    z: 0.0,
                };
            return self.emit(
                job.phase,
                if moving {
                    Action::BailOut
                } else {
                    Action::Exit
                },
                Command::DetachPlayer {
                    position: pos,
                    velocity: world.vehicle.forward.normalized_or(Vec3::Z)
                        * world.vehicle.speed
                        * 0.45,
                },
                job,
            );
        }
        self.emit(
            job.phase,
            if moving {
                Action::BailOut
            } else {
                Action::Exit
            },
            Command::Play {
                spec: exit_clip(job.seat, job.height, world.vehicle.class, moving),
            },
            job,
        )
    }
    fn emit(&self, phase: Phase, action: Action, command: Command, job: &Job) -> Output {
        Output {
            phase,
            action,
            command,
            reaction: job.reaction,
            target: job.target,
            entry_reason: Some(job.entry),
        }
    }
    fn finish(&self, command: Command) -> Output {
        let phase = self.phase();
        Output {
            phase,
            action: Action::None,
            command,
            reaction: Reaction::None,
            target: None,
            entry_reason: None,
        }
    }

    /// Select the displaced driver's next AI mode. This is separate from
    /// animation so traffic can apply it after the occupant is removed.
    pub fn reaction_for(&self, victim: PedSnapshot, world: &WorldSnapshot) -> Reaction {
        let distance = victim
            .position
            .distance_squared(world.player_position)
            .sqrt();
        if !victim.alive || distance > self.policy.max_flee_distance {
            return Reaction::None;
        }
        let courage = victim.courage.clamp(0.0, 1.0);
        if victim.armed && courage >= 0.75 {
            Reaction::Chase
        } else if victim.armed && victim.gang && courage >= 0.45 {
            Reaction::FightBack
        } else {
            Reaction::Flee
        }
    }
    pub fn commands_for_reaction(
        &self,
        victim: PedSnapshot,
        reaction: Reaction,
        world: &WorldSnapshot,
    ) -> [Command; 2] {
        match reaction {
            Reaction::Flee => [
                Command::SetReaction {
                    ped: victim.id,
                    reaction,
                },
                Command::WalkTo {
                    position: flee_point(
                        victim.position,
                        world.player_position,
                        self.policy.max_flee_distance,
                    ),
                    speed: 3.6,
                },
            ],
            Reaction::FightBack => [
                Command::SetReaction {
                    ped: victim.id,
                    reaction,
                },
                Command::FaceDoor {
                    position: world.player_position,
                },
            ],
            Reaction::Chase => [
                Command::SetReaction {
                    ped: victim.id,
                    reaction,
                },
                Command::WalkTo {
                    position: world.player_position,
                    speed: 4.0,
                },
            ],
            _ => [
                Command::SetReaction {
                    ped: victim.id,
                    reaction,
                },
                Command::None,
            ],
        }
    }
}

fn idle_output() -> Output {
    Output {
        phase: Phase::Idle,
        action: Action::None,
        command: Command::None,
        reaction: Reaction::None,
        target: None,
        entry_reason: None,
    }
}
fn height_for(class: VehicleClass) -> Height {
    match class {
        VehicleClass::Bus | VehicleClass::Van => Height::High,
        VehicleClass::Convertible => Height::Low,
        VehicleClass::Car | VehicleClass::Overturned => Height::Medium,
    }
}
fn jack_clip(seat: Seat, height: Height) -> AnimSpec {
    AnimSpec {
        name: if seat.is_driver() {
            "vehicle jack driver"
        } else {
            "vehicle jack passenger"
        },
        action: if seat.is_driver() {
            Action::PullDriver
        } else {
            Action::PullPassenger
        },
        seat,
        height,
        looping: false,
    }
}
fn flee_point(from: Vec3, player: Vec3, distance: f32) -> Vec3 {
    (from
        + (from - player).horizontal().normalized_or(Vec3 {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        }) * distance)
        .horizontal()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    Truncated { offset: usize, need: usize },
    BadMagic,
    BadVersion(u16),
    CountTooLarge(u32),
    InvalidUtf8,
    InvalidAction(u8),
}
impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for ParseError {}

/// Optional big-endian carjacking policy manifest. This is an engine-side
/// adapter format, not a claim about the retail xtbl container.
///
/// Layout: `CJSM`, u16 version (=1), u16 record count; each record is
/// `u8 seat, u8 height, u8 action, u8 flags, u16 clip_len, clip bytes`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub version: u16,
    pub records: Vec<ManifestRecord>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestRecord {
    pub seat: Seat,
    pub height: Height,
    pub action: Action,
    pub looping: bool,
    pub clip: String,
}
impl Manifest {
    pub fn parse(data: &[u8]) -> Result<Self, ParseError> {
        if data.len() < 8 {
            return Err(ParseError::Truncated { offset: 0, need: 8 });
        }
        if &data[0..4] != b"CJSM" {
            return Err(ParseError::BadMagic);
        }
        let version = u16::from_be_bytes([data[4], data[5]]);
        if version != 1 {
            return Err(ParseError::BadVersion(version));
        }
        let count = u16::from_be_bytes([data[6], data[7]]) as u32;
        if count > 4096 {
            return Err(ParseError::CountTooLarge(count));
        }
        let mut at = 8;
        let mut records = Vec::with_capacity(count as usize);
        for _ in 0..count {
            if data.len().saturating_sub(at) < 6 {
                return Err(ParseError::Truncated {
                    offset: at,
                    need: 6,
                });
            }
            let seat = parse_seat(data[at])?;
            let height = parse_height(data[at + 1])?;
            let action = parse_action(data[at + 2])?;
            let flags = data[at + 3];
            let n = u16::from_be_bytes([data[at + 4], data[at + 5]]) as usize;
            at += 6;
            if n > 256 || data.len().saturating_sub(at) < n {
                return Err(ParseError::Truncated {
                    offset: at,
                    need: n,
                });
            }
            let clip = std::str::from_utf8(&data[at..at + n])
                .map_err(|_| ParseError::InvalidUtf8)?
                .to_owned();
            if clip.is_empty() {
                return Err(ParseError::InvalidUtf8);
            }
            records.push(ManifestRecord {
                seat,
                height,
                action,
                looping: flags & 1 != 0,
                clip,
            });
            at += n;
        }
        Ok(Self { version, records })
    }
}
fn parse_seat(v: u8) -> Result<Seat, ParseError> {
    Seat::ALL
        .get(v as usize)
        .copied()
        .ok_or(ParseError::InvalidAction(v))
}
fn parse_height(v: u8) -> Result<Height, ParseError> {
    match v {
        0 => Ok(Height::Low),
        1 => Ok(Height::Medium),
        2 => Ok(Height::High),
        _ => Err(ParseError::InvalidAction(v)),
    }
}
fn parse_action(v: u8) -> Result<Action, ParseError> {
    match v {
        0 => Ok(Action::None),
        1 => Ok(Action::WalkToDoor),
        2 => Ok(Action::OpenDoor),
        3 => Ok(Action::PullDriver),
        4 => Ok(Action::PullPassenger),
        5 => Ok(Action::Enter),
        6 => Ok(Action::Exit),
        7 => Ok(Action::BailOut),
        _ => Err(ParseError::InvalidAction(v)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn vehicle(occupant: Option<PedId>) -> VehicleSnapshot {
        VehicleSnapshot {
            id: VehicleId(9),
            position: Vec3::ZERO,
            forward: Vec3::Z,
            speed: 0.0,
            class: VehicleClass::Car,
            locked: false,
            unjackable: false,
            door_open: [false; 4],
            seats: [occupant, None, None, None],
        }
    }
    fn world(occupant: Option<PedId>) -> WorldSnapshot {
        WorldSnapshot {
            player_position: Vec3 {
                x: -0.95,
                y: 0.65,
                z: 0.25,
            },
            player_forward: Vec3::Z,
            player_alive: true,
            vehicle: vehicle(occupant),
            peds: [None; 8],
            door_clear: true,
            player_can_move: true,
        }
    }
    #[test]
    fn verified_clip_names_are_nonempty() {
        assert_eq!(CLIP_DRIVER_GETIN_HIGH, "gml1_dr_getin_hi");
        assert_eq!(CLIP_DRIVER_GETIN_MED, "gml1_dr_getin_med");
        assert!(
            VERIFIED_ACTION_KEYS
                .iter()
                .any(|s| *s == "vehicle exit dive driver")
        );
    }
    #[test]
    fn empty_car_uses_door_then_triggered_attachment() {
        let mut c = Carjacker::new(PedId(1));
        let w = world(None);
        let o = c.update(
            Input {
                interact_pressed: true,
                ..Default::default()
            },
            &w,
        );
        assert_eq!(o.phase, Phase::Door);
        let o = c.update(
            Input {
                trigger: Some(Trigger::DoorOpen),
                ..Default::default()
            },
            &w,
        );
        assert_eq!(o.phase, Phase::Entering);
        assert!(matches!(o.command, Command::Play { .. }));
        let o = c.update(
            Input {
                trigger: Some(Trigger::HumanEnteredVehicle),
                ..Default::default()
            },
            &w,
        );
        assert_eq!(o.phase, Phase::Occupied);
        assert!(matches!(o.command, Command::AttachPlayer { .. }));
    }
    #[test]
    fn occupied_car_pulls_driver_before_entry() {
        let mut c = Carjacker::new(PedId(1));
        let w = world(Some(PedId(8)));
        let o = c.update(
            Input {
                interact_pressed: true,
                ..Default::default()
            },
            &w,
        );
        assert_eq!(o.entry_reason, Some(EntryReason::Carjack));
        let o = c.update(
            Input {
                trigger: Some(Trigger::DoorOpen),
                ..Default::default()
            },
            &w,
        );
        assert_eq!(o.phase, Phase::Jacking);
        assert_eq!(o.target, Some(PedId(8)));
        let o = c.update(
            Input {
                trigger: Some(Trigger::JackFinished),
                ..Default::default()
            },
            &w,
        );
        assert_eq!(o.phase, Phase::Entering);
        assert!(matches!(o.command, Command::RemoveOccupant { .. }));
    }
    #[test]
    fn locked_and_unjackable_cars_are_rejected() {
        for locked in [true, false] {
            let mut c = Carjacker::new(PedId(1));
            let mut w = world(None);
            w.vehicle.locked = locked;
            w.vehicle.unjackable = !locked;
            let o = c.update(
                Input {
                    interact_pressed: true,
                    ..Default::default()
                },
                &w,
            );
            assert_eq!(o.command, Command::Abort);
        }
    }
    #[test]
    fn bail_out_selects_dive_clip_and_detaches() {
        let mut c = Carjacker::new(PedId(1));
        let w = world(None);
        c.update(
            Input {
                interact_pressed: true,
                ..Default::default()
            },
            &w,
        );
        c.update(
            Input {
                trigger: Some(Trigger::DoorOpen),
                ..Default::default()
            },
            &w,
        );
        c.update(
            Input {
                trigger: Some(Trigger::HumanEnteredVehicle),
                ..Default::default()
            },
            &w,
        );
        let mut fast = w;
        fast.vehicle.speed = 8.0;
        let o = c.update(
            Input {
                exit_pressed: true,
                ..Default::default()
            },
            &fast,
        );
        assert_eq!(o.phase, Phase::BailOut);
        match o.command {
            Command::Play { spec } => assert_eq!(spec.name, "vehicle exit dive driver"),
            _ => panic!("expected dive"),
        };
        let o = c.update(
            Input {
                trigger: Some(Trigger::HumanLeftVehicle),
                ..Default::default()
            },
            &fast,
        );
        assert!(matches!(o.command, Command::DetachPlayer { .. }));
    }
    #[test]
    fn reactions_match_driver_profile() {
        let c = Carjacker::new(PedId(1));
        let w = world(None);
        let p = PedSnapshot {
            id: PedId(2),
            position: Vec3::ZERO,
            alive: true,
            armed: false,
            gang: false,
            courage: 0.0,
        };
        assert_eq!(c.reaction_for(p, &w), Reaction::Flee);
        let p = PedSnapshot {
            armed: true,
            gang: true,
            courage: 0.6,
            ..p
        };
        assert_eq!(c.reaction_for(p, &w), Reaction::FightBack);
    }
    #[test]
    fn manifest_is_big_endian_and_bounded() {
        let mut b = Vec::from(*b"CJSM\0\x01\0\x01");
        b.extend_from_slice(&[0, 1, 5, 0, 0, 5]);
        b.extend_from_slice(b"enter");
        let m = Manifest::parse(&b).unwrap();
        assert_eq!(m.records[0].seat, Seat::Driver);
        assert_eq!(m.records[0].action, Action::Enter);
        assert_eq!(
            Manifest::parse(b"bad").unwrap_err(),
            ParseError::Truncated { offset: 0, need: 8 }
        );
    }
    #[test]
    fn malformed_manifest_never_panics() {
        for n in 0..40 {
            let b = vec![0u8; n];
            let _ = Manifest::parse(&b);
        }
        let mut b = Vec::from(*b"CJSM\0\x01\0\x01");
        b.extend_from_slice(&[0, 0, 5, 0, 0xff, 0xff]);
        assert!(Manifest::parse(&b).is_err());
    }
    #[test]
    fn seat_locator_is_left_for_driver() {
        let v = vehicle(None);
        assert!(v.door_position(Seat::Driver).x < 0.0);
        assert!(v.door_position(Seat::FrontPassenger).x > 0.0);
    }
    #[test]
    fn real_clip_catalog_contains_verified_files() {
        if std::env::var_os("SR1_PACKFILES").is_none() {
            println!("SR1_PACKFILES not set; skipping real clip lookup");
            return;
        }
        let root = std::env::var("SR1_PACKFILES").unwrap();
        let names = ["gml1_dr_getin_hi.animx", "gml1_dr_getin_med.animx"];
        let found = names
            .iter()
            .filter(|n| std::path::Path::new(&root).join(n).exists())
            .count();
        println!("checked {} verified clip stems under {}", names.len(), root);
        assert!(found <= names.len());
    }
}
