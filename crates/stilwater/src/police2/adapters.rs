// SPDX-License-Identifier: Apache-2.0
//! Explicit seams for adopting police response into the executable.
//!
//! Nothing in this file reaches into the executable's private structs. The
//! coordinator can implement these small records beside `peds.rs` and
//! `drive.rs`, then translate the requests to the existing public methods.

use super::police::{PoliceHost, SpawnRequest, UnitId};
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnKind {
    Foot,
    PoliceCar,
    RoadblockVan,
    Helicopter,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PedSpawn {
    pub id: UnitId,
    pub position: Vec3,
    pub yaw: f32,
    pub character: String,
    pub weapon: String,
    pub kind: SpawnKind,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VehicleSpawn {
    pub id: UnitId,
    pub position: Vec3,
    pub yaw: f32,
    pub model: String,
    pub occupants: u8,
    pub kind: SpawnKind,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpawnBatch {
    pub peds: Vec<PedSpawn>,
    pub vehicles: Vec<VehicleSpawn>,
}

impl SpawnBatch {
    pub fn clear(&mut self) {
        self.peds.clear();
        self.vehicles.clear();
    }

    pub fn len(&self) -> usize {
        self.peds.len() + self.vehicles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.peds.is_empty() && self.vehicles.is_empty()
    }

    pub fn push_request(&mut self, request: &SpawnRequest, occupants: u8) {
        let kind = match request.vehicle {
            Some(name) if name.contains("heli") => SpawnKind::Helicopter,
            Some(name) if name.contains("van") => SpawnKind::RoadblockVan,
            Some(_) => SpawnKind::PoliceCar,
            None => SpawnKind::Foot,
        };
        if let Some(model) = request.vehicle {
            self.vehicles.push(VehicleSpawn {
                id: request.unit_id,
                position: request.position,
                yaw: request.yaw,
                model: model.to_owned(),
                occupants,
                kind,
            });
        }
        self.peds.push(PedSpawn {
            id: request.unit_id,
            position: request.position,
            yaw: request.yaw,
            character: request.character.to_owned(),
            weapon: format!("{:?}", request.weapon),
            kind,
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpawnRing {
    pub inner_radius: f32,
    pub outer_radius: f32,
    pub behind_bias: f32,
    pub road_snap_distance: f32,
}

impl Default for SpawnRing {
    fn default() -> Self {
        Self {
            inner_radius: 35.0,
            outer_radius: 75.0,
            behind_bias: 0.75,
            road_snap_distance: 18.0,
        }
    }
}

impl SpawnRing {
    pub fn valid(self) -> bool {
        self.inner_radius.is_finite()
            && self.outer_radius.is_finite()
            && self.road_snap_distance.is_finite()
            && self.inner_radius >= 0.0
            && self.outer_radius >= self.inner_radius
            && self.road_snap_distance > 0.0
    }

    pub fn candidate(self, player: Vec3, behind: Vec3, angle: f32, radius: f32) -> Vec3 {
        let forward = (behind - player).with_y(0.0).normalize_or_zero();
        let side = Vec3::new(-forward.z, 0.0, forward.x);
        let direction = (forward * angle.cos() + side * angle.sin()).normalize_or_zero();
        player + direction * radius
    }

    pub fn candidates(self, player: Vec3, behind: Vec3, count: usize) -> Vec<Vec3> {
        if !self.valid() || count == 0 {
            return Vec::new();
        }
        let mut result = Vec::with_capacity(count);
        let n = count.max(1) as f32;
        for i in 0..count {
            let phase = (i as f32 / n - 0.5) * std::f32::consts::PI;
            let radius = self.inner_radius
                + (self.outer_radius - self.inner_radius) * ((i as f32 + 0.5) / n);
            result.push(self.candidate(player, behind, phase, radius));
        }
        result
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OfficerAim {
    pub origin: Vec3,
    pub target: Vec3,
    pub spread: f32,
    pub maximum_range: f32,
}

impl OfficerAim {
    pub fn direction(self) -> Vec3 {
        (self.target - self.origin).normalize_or_zero()
    }

    pub fn valid(self) -> bool {
        self.origin.is_finite()
            && self.target.is_finite()
            && self.spread.is_finite()
            && self.maximum_range.is_finite()
            && self.maximum_range > 0.0
    }

    pub fn with_height(self, height: f32) -> Self {
        Self {
            target: self.target + Vec3::Y * height,
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PursuitCommand {
    Follow { target: Vec3, speed: f32 },
    Search { target: Vec3 },
    Arrest { target: Vec3 },
    Shoot(OfficerAim),
    Leave,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommandBuffer {
    pub commands: Vec<(UnitId, PursuitCommand)>,
}

impl CommandBuffer {
    pub fn clear(&mut self) {
        self.commands.clear();
    }

    pub fn push(&mut self, id: UnitId, command: PursuitCommand) {
        self.commands.push((id, command));
    }

    pub fn for_unit(&self, id: UnitId) -> impl Iterator<Item = &PursuitCommand> {
        self.commands
            .iter()
            .filter(move |(unit, _)| *unit == id)
            .map(|(_, command)| command)
    }
}

pub trait PolicePedApi {
    fn spawn_ped(&mut self, spawn: PedSpawn) -> bool;
    fn despawn_ped(&mut self, id: UnitId);
    fn set_ped_target(&mut self, id: UnitId, target: Vec3);
    fn set_ped_weapon(&mut self, id: UnitId, weapon: &str);
    fn set_ped_animation(&mut self, id: UnitId, animation: &str);
    fn ped_position(&self, id: UnitId) -> Option<Vec3>;
    fn ped_alive(&self, id: UnitId) -> bool;
}

pub trait PoliceDriveApi {
    fn spawn_vehicle(&mut self, spawn: VehicleSpawn) -> bool;
    fn despawn_vehicle(&mut self, id: UnitId);
    fn set_pursuit_target(&mut self, id: UnitId, target: Vec3);
    fn set_siren(&mut self, id: UnitId, enabled: bool);
    fn vehicle_position(&self, id: UnitId) -> Option<Vec3>;
    fn vehicle_speed(&self, id: UnitId) -> f32;
}

pub trait PoliceRespawnApi {
    fn hospital_position(&self) -> Option<Vec3>;
    fn police_station_position(&self) -> Option<Vec3>;
    fn choose_respawn(&self, wanted_level: u8) -> Option<Vec3> {
        if wanted_level >= 3 {
            self.police_station_position()
                .or_else(|| self.hospital_position())
        } else {
            self.hospital_position()
                .or_else(|| self.police_station_position())
        }
    }
}

pub trait PoliceCollisionApi {
    fn ray_clear(&self, from: Vec3, to: Vec3) -> bool;
    fn project_to_road(&self, position: Vec3, max_distance: f32) -> Option<(Vec3, f32)>;
    fn ground_height(&self, position: Vec3) -> Option<f32>;
}

pub struct AdapterHost<'a, P, D, C, R> {
    pub peds: &'a mut P,
    pub drive: &'a mut D,
    pub collision: &'a C,
    pub respawn: &'a R,
    pub cash: &'a mut i64,
    pub health: &'a mut f32,
    pub player_position: Vec3,
    pub spawn_ring: SpawnRing,
    pub level: u8,
}

impl<'a, P, D, C, R> AdapterHost<'a, P, D, C, R>
where
    P: PolicePedApi,
    D: PoliceDriveApi,
    C: PoliceCollisionApi,
    R: PoliceRespawnApi,
{
    pub fn new(
        peds: &'a mut P,
        drive: &'a mut D,
        collision: &'a C,
        respawn: &'a R,
        cash: &'a mut i64,
        health: &'a mut f32,
        player_position: Vec3,
        level: u8,
    ) -> Self {
        Self {
            peds,
            drive,
            collision,
            respawn,
            cash,
            health,
            player_position,
            spawn_ring: SpawnRing::default(),
            level,
        }
    }

    fn valid_position(&self, position: Vec3) -> bool {
        position.is_finite()
            && self
                .collision
                .ground_height(position)
                .is_some_and(|height| height.is_finite())
    }

    fn spawn_position(&self, near: Vec3, behind: Vec3, vehicle: bool) -> Option<(Vec3, f32)> {
        let candidates = self.spawn_ring.candidates(near, behind, 8);
        candidates.into_iter().find_map(|candidate| {
            let projected = self
                .collision
                .project_to_road(candidate, self.spawn_ring.road_snap_distance)
                .or_else(|| {
                    self.collision
                        .ground_height(candidate)
                        .map(|h| (candidate.with_y(h), 0.0))
                })?;
            if !self.valid_position(projected.0) {
                return None;
            }
            if vehicle && projected.0.distance(near) < self.spawn_ring.inner_radius {
                return None;
            }
            if !self
                .collision
                .ray_clear(projected.0 + Vec3::Y, near + Vec3::Y)
            {
                return Some(projected);
            }
            None
        })
    }
}

impl<'a, P, D, C, R> PoliceHost for AdapterHost<'a, P, D, C, R>
where
    P: PolicePedApi,
    D: PoliceDriveApi,
    C: PoliceCollisionApi,
    R: PoliceRespawnApi,
{
    fn spawn_cop(&mut self, request: SpawnRequest) -> bool {
        let kind = match request.vehicle {
            Some(name) if name.contains("heli") => SpawnKind::Helicopter,
            Some(name) if name.contains("van") => SpawnKind::RoadblockVan,
            Some(_) => SpawnKind::PoliceCar,
            None => SpawnKind::Foot,
        };
        let ped = PedSpawn {
            id: request.unit_id,
            position: request.position,
            yaw: request.yaw,
            character: request.character.to_owned(),
            weapon: format!("{:?}", request.weapon),
            kind,
        };
        if !self.peds.spawn_ped(ped) {
            return false;
        }
        if let Some(model) = request.vehicle {
            let vehicle = VehicleSpawn {
                id: request.unit_id,
                position: request.position,
                yaw: request.yaw,
                model: model.to_owned(),
                occupants: 2,
                kind,
            };
            if !self.drive.spawn_vehicle(vehicle) {
                self.peds.despawn_ped(request.unit_id);
                return false;
            }
            self.drive.set_siren(request.unit_id, true);
        }
        self.peds
            .set_ped_weapon(request.unit_id, &format!("{:?}", request.weapon));
        true
    }

    fn remove_cop(&mut self, id: UnitId) {
        self.peds.despawn_ped(id);
        self.drive.despawn_vehicle(id);
    }

    fn cop_position(&self, id: UnitId) -> Option<Vec3> {
        self.peds
            .ped_position(id)
            .or_else(|| self.drive.vehicle_position(id))
    }

    fn line_of_sight(&self, from: Vec3, to: Vec3) -> bool {
        self.collision.ray_clear(from, to)
    }

    fn road_spawn(&self, near: Vec3, behind: Vec3, vehicle: bool) -> Option<(Vec3, f32)> {
        self.spawn_position(near, behind, vehicle)
    }

    fn apply_player_damage(&mut self, amount: f32) {
        if amount.is_finite() && amount > 0.0 {
            *self.health = (*self.health - amount).max(0.0);
        }
    }

    fn apply_cash_penalty(&mut self, amount: i64) {
        if amount > 0 {
            *self.cash = (*self.cash - amount).max(0);
        }
    }

    fn respawn_player(&mut self, position: Vec3) {
        let chosen = if position.is_finite() {
            Some(position)
        } else {
            self.respawn.choose_respawn(self.level)
        };
        if let Some(position) = chosen {
            let _ = self.respawn.choose_respawn(self.level);
            *self.health = 1000.0;
            self.player_position = position;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spawn_ring_is_outside_player() {
        let ring = SpawnRing::default();
        assert!(
            ring.candidates(Vec3::ZERO, Vec3::NEG_Z, 4)
                .iter()
                .all(|p| p.length() >= ring.inner_radius)
        );
    }
    #[test]
    fn command_buffer_filters_units() {
        let mut b = CommandBuffer::default();
        b.push(1, PursuitCommand::Leave);
        b.push(2, PursuitCommand::Search { target: Vec3::X });
        assert_eq!(b.for_unit(1).count(), 1);
    }
}
