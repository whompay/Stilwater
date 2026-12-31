// SPDX-License-Identifier: Apache-2.0
//! Vehicle entry/exit animation phase bookkeeping.

use glam::Vec3;
use crate::player_move::{VehicleAction, VehicleRequest, VehicleSeat};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VehiclePhase { None, Aligning, Playing, Committed, Cancelled }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleAnimation { pub request: VehicleRequest, pub phase: VehiclePhase, pub time: f32, pub duration: f32 }
impl VehicleAnimation {
    pub fn begin(request: VehicleRequest) -> Self { Self { request, phase: VehiclePhase::Aligning, time: 0.0, duration: 0.80 } }
    pub fn tick(&mut self, dt: f32, aligned: bool, blocked: bool) -> VehiclePhase {
        if blocked { self.phase=VehiclePhase::Cancelled; return self.phase; }
        if self.phase==VehiclePhase::Aligning && aligned { self.phase=VehiclePhase::Playing; }
        if self.phase==VehiclePhase::Playing { self.time=(self.time+dt.max(0.0)).min(self.duration); if self.time>=self.duration { self.phase=VehiclePhase::Committed; } }
        self.phase
    }
    pub fn progress(&self)->f32 { (self.time/self.duration.max(0.001)).clamp(0.,1.) }
    pub fn is_done(&self)->bool { matches!(self.phase,VehiclePhase::Committed|VehiclePhase::Cancelled) }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeatTransform { pub position: Vec3, pub facing: f32, pub seat: VehicleSeat, pub left_side: bool }
impl SeatTransform {
    pub fn request(self, action: VehicleAction)->VehicleRequest { VehicleRequest { action, seat:self.seat, left_side:self.left_side, anchor:self.position, facing:self.facing } }
    pub fn distance(self, p:Vec3)->f32 {(self.position-p).length()}
    pub fn finite(self)->bool {self.position.is_finite()&&self.facing.is_finite()}
}

pub fn choose_seat(driver:SeatTransform, passenger:Option<SeatTransform>, wants_driver:bool, player:Vec3)->Option<SeatTransform> {
    let candidate=if wants_driver {Some(driver)} else {passenger.or(Some(driver))}; candidate.filter(|x|x.finite()&&x.distance(player)<4.)
}

pub fn entry_clip(request: VehicleRequest) -> &'static str {
    match (request.action, request.seat, request.left_side) {
        (VehicleAction::Enter, VehicleSeat::Driver, true) => "gml1_dr_climb_dr",
        (VehicleAction::Enter, VehicleSeat::Driver, false) => "gml1_dr_climb_nodr",
        (VehicleAction::Enter, VehicleSeat::Passenger, true) => "gml1_pa_climb_dr",
        (VehicleAction::Enter, VehicleSeat::Passenger, false) => "gml1_pa_climb_nodr",
        (VehicleAction::Exit, VehicleSeat::Driver, true) => "gml1_dr_climb_dr",
        (VehicleAction::Exit, VehicleSeat::Driver, false) => "gml1_dr_climb_nodr",
        (VehicleAction::Exit, VehicleSeat::Passenger, true) => "gml1_pa_climb_dr",
        (VehicleAction::Exit, VehicleSeat::Passenger, false) => "gml1_pa_climb_nodr",
    }
}

pub fn align_error(player: Vec3, facing: f32, seat: SeatTransform) -> (f32, f32) {
    let delta = seat.position - player;
    let angle = (facing - seat.facing + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    (delta.length(), angle)
}

pub fn aligned(player: Vec3, facing: f32, seat: SeatTransform, radius: f32, angle: f32) -> bool {
    let (distance, heading) = align_error(player, facing, seat);
    distance <= radius.max(0.01) && heading.abs() <= angle.abs()
}

pub fn exit_transform(vehicle_origin: Vec3, vehicle_facing: f32, side_offset: f32, forward_offset: f32, seat: VehicleSeat, left_side: bool) -> SeatTransform {
    let (s,c)=vehicle_facing.sin_cos();
    let right=Vec3::new(c,0.,-s);
    let forward=Vec3::new(-s,0.,-c);
    let side=if left_side {-1.} else {1.};
    SeatTransform { position: vehicle_origin + right*(side_offset*side) + forward*forward_offset, facing: vehicle_facing, seat, left_side }
}

pub fn request_is_enter(request: VehicleRequest) -> bool { request.action == VehicleAction::Enter }
pub fn request_is_exit(request: VehicleRequest) -> bool { request.action == VehicleAction::Exit }

pub fn phase_accepts_input(phase: VehiclePhase) -> bool { matches!(phase, VehiclePhase::None|VehiclePhase::Cancelled|VehiclePhase::Committed) }

pub fn animation_duration(request: VehicleRequest) -> f32 {
    match (request.action, request.seat) {
        (VehicleAction::Enter, VehicleSeat::Driver) => 0.80,
        (VehicleAction::Enter, VehicleSeat::Passenger) => 0.80,
        (VehicleAction::Exit, _) => 0.75,
    }
}

#[cfg(test)]
mod tests { use super::*; #[test] fn vehicle_phases_commit(){let s=SeatTransform{position:Vec3::ZERO,facing:0.,seat:VehicleSeat::Driver,left_side:true};let mut a=VehicleAnimation::begin(s.request(VehicleAction::Enter));assert_eq!(a.tick(0.1,true,false),VehiclePhase::Playing);assert_eq!(a.tick(1.,true,false),VehiclePhase::Committed);} #[test] fn blocked_entry_cancels(){let s=SeatTransform{position:Vec3::ZERO,facing:0.,seat:VehicleSeat::Driver,left_side:true};let mut a=VehicleAnimation::begin(s.request(VehicleAction::Enter));assert_eq!(a.tick(0.1,false,true),VehiclePhase::Cancelled);} #[test] fn clips_match_retail_stems(){let s=SeatTransform{position:Vec3::ZERO,facing:0.,seat:VehicleSeat::Driver,left_side:true};assert_eq!(entry_clip(s.request(VehicleAction::Enter)),"gml1_dr_climb_dr");assert!(aligned(Vec3::ZERO,0.,s,0.1,0.1));} }
