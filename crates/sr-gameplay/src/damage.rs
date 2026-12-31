// SPDX-License-Identifier: Apache-2.0
//! Damage packets and radial damage helpers shared by weapons and actors.

use crate::{
    health::{DeathCause, Health},
    weapon::DamageTarget,
};
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DamageKind {
    Ballistic,
    Explosion,
    Melee,
    Fire,
    Fall,
    Vehicle,
    Scripted,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamagePacket {
    pub amount: f32,
    pub kind: DamageKind,
    pub target: DamageTarget,
    pub impulse: Vec3,
    pub cause: DeathCause,
}
impl DamagePacket {
    pub fn ballistic(amount: f32, target: DamageTarget) -> Self {
        Self {
            amount,
            kind: DamageKind::Ballistic,
            target,
            impulse: Vec3::ZERO,
            cause: DeathCause::Damage,
        }
    }
    pub fn explosion(amount: f32, target: DamageTarget, impulse: Vec3) -> Self {
        Self {
            amount,
            kind: DamageKind::Explosion,
            target,
            impulse,
            cause: DeathCause::Explosion,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageEvent {
    pub packet: DamagePacket,
    pub applied: f32,
    pub killed: bool,
    pub hit_position: Vec3,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DamageReceiver {
    pub health: Health,
    pub ballistic_resistance: f32,
    pub explosion_resistance: f32,
    pub melee_resistance: f32,
    pub fire_resistance: f32,
    pub fall_resistance: f32,
    pub invulnerable: bool,
}
impl DamageReceiver {
    pub fn new(health: Health) -> Self {
        Self {
            health,
            ballistic_resistance: 0.0,
            explosion_resistance: 0.0,
            melee_resistance: 0.0,
            fire_resistance: 0.0,
            fall_resistance: 0.0,
            invulnerable: false,
        }
    }
    pub fn resistance(&self, kind: DamageKind) -> f32 {
        match kind {
            DamageKind::Ballistic => self.ballistic_resistance,
            DamageKind::Explosion => self.explosion_resistance,
            DamageKind::Melee => self.melee_resistance,
            DamageKind::Fire => self.fire_resistance,
            DamageKind::Fall => self.fall_resistance,
            DamageKind::Vehicle | DamageKind::Scripted => 0.0,
        }
    }
    pub fn apply(&mut self, packet: DamagePacket, position: Vec3) -> DamageEvent {
        let mut health = self.health.clone();
        health.invulnerable |= self.invulnerable;
        let amount = packet.amount.max(0.0) * (1.0 - self.resistance(packet.kind).clamp(0.0, 1.0));
        let result = health.damage(amount, packet.cause);
        self.health = health;
        DamageEvent {
            packet,
            applied: result.applied,
            killed: result.killed,
            hit_position: position,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExplosionProfile {
    pub radius_m: f32,
    pub damage_max: f32,
    pub damage_min: f32,
    pub player_damage_max: Option<f32>,
    pub player_damage_min: Option<f32>,
    pub impulse: f32,
}
impl ExplosionProfile {
    pub fn damage_at(&self, distance: f32, target: DamageTarget) -> f32 {
        let radius = self.radius_m.max(0.0);
        let t = if radius <= 0.0 {
            1.0
        } else {
            (distance / radius).clamp(0.0, 1.0)
        };
        let (max, min) = if target == DamageTarget::Player {
            (
                self.player_damage_max.unwrap_or(self.damage_max),
                self.player_damage_min.unwrap_or(self.damage_min),
            )
        } else {
            (self.damage_max, self.damage_min)
        };
        max + (min - max) * t
    }
    pub fn packet_at(
        &self,
        origin: Vec3,
        target_position: Vec3,
        target: DamageTarget,
    ) -> Option<DamagePacket> {
        let delta = target_position - origin;
        let distance = delta.length();
        if distance > self.radius_m.max(0.0) {
            return None;
        }
        let direction = delta.normalize_or_zero();
        Some(DamagePacket::explosion(
            self.damage_at(distance, target),
            target,
            direction
                * self.impulse.max(0.0)
                * (1.0 - (distance / self.radius_m.max(f32::MIN_POSITIVE)).clamp(0.0, 1.0)),
        ))
    }
}

pub fn apply_damage(
    receiver: &mut DamageReceiver,
    packet: DamagePacket,
    hit_position: Vec3,
) -> DamageEvent {
    receiver.apply(packet, hit_position)
}
