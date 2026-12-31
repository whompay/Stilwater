// SPDX-License-Identifier: Apache-2.0
//! Vehicle damage gameplay for Saints Row 1.
//!
//! This crate owns damage state and gameplay events, not rendering or physics.
//! Table bytes are parsed through `sr-tables`; all malformed input is reported
//! as an error.  The exe can feed the returned effect requests into `fx.rs` and
//! apply the returned impulse to its vehicle simulation.

use glam::Vec3;
use sr_tables::{Table, table::TableError};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("table: {0}")]
    Table(#[from] TableError),
    #[error("missing vehicle name")]
    MissingVehicleName,
    #[error("missing explosion name")]
    MissingExplosionName,
    #[error("invalid {field}: {value}")]
    InvalidNumber { field: &'static str, value: String },
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DamageStage {
    Intact,
    Smoke,
    Fire,
    Wreck,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectKind {
    Smoke,
    Fire,
    Explosion,
    Impact,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EffectRequest {
    pub kind: EffectKind,
    pub effect: String,
    pub position: Vec3,
    pub scale: f32,
    pub looping: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderDamageState {
    pub stage: DamageStage,
    pub smoke: bool,
    pub fire: bool,
    pub destroyed: bool,
    /// No stock SR1 part mapping has been recovered; the exe should retain all
    /// parts until a model-specific component map is supplied.
    pub detached_parts: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VehicleDefinition {
    pub name: String,
    pub max_hitpoints: f32,
    pub table_hitpoints: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExplosionDefinition {
    pub name: String,
    pub radius: f32,
    pub fire_radius: f32,
    pub damage_max: f32,
    pub damage_min: f32,
    pub impulse: f32,
    pub effect: String,
}

#[derive(Clone, Debug, Default)]
pub struct DamageCatalog {
    pub vehicles: Vec<VehicleDefinition>,
    pub explosions: Vec<ExplosionDefinition>,
}

impl DamageCatalog {
    /// Parse `vehicles.xtbl` and `explosions.xtbl` directly from their bytes.
    /// `vehicle_groups` is optional; pass it when group inheritance is needed.
    pub fn from_xtbl_bytes(
        vehicles: &[u8],
        vehicle_groups: Option<&[u8]>,
        explosions: &[u8],
    ) -> Result<Self> {
        let vt = Table::parse("vehicles.xtbl", vehicles)?;
        let gt = vehicle_groups
            .map(|b| Table::parse("vehicle_groups.xtbl", b))
            .transpose()?;
        let mut out = Self::default();
        for record in vt.records() {
            let name = record
                .text_at("Name")
                .ok_or(Error::MissingVehicleName)?
                .to_owned();
            let group = gt
                .as_ref()
                .and_then(|_| record.text_at("Group"))
                .and_then(|n| gt.as_ref()?.get(n));
            let table_hp = record
                .f32_at("Max_Hitpoints")
                .or_else(|| group.and_then(|g| g.f32_at("Max_Hitpoints")));
            let hp = table_hp.unwrap_or(DEFAULT_HITPOINTS);
            if !hp.is_finite() || hp <= 0.0 {
                return Err(Error::InvalidNumber {
                    field: "Max_Hitpoints",
                    value: hp.to_string(),
                });
            }
            out.vehicles.push(VehicleDefinition {
                name,
                max_hitpoints: hp,
                table_hitpoints: table_hp,
            });
        }
        let et = Table::parse("explosions.xtbl", explosions)?;
        for record in et.records() {
            let Some(name) = record.text_at("Name") else {
                continue;
            };
            let f = |path: &'static str, default: f32| -> Result<f32> {
                let v = record.f32_at(path).unwrap_or(default);
                if v.is_finite() && v >= 0.0 {
                    Ok(v)
                } else {
                    Err(Error::InvalidNumber {
                        field: path,
                        value: v.to_string(),
                    })
                }
            };
            out.explosions.push(ExplosionDefinition {
                name: name.to_owned(),
                radius: f("Radius", 0.0)?,
                fire_radius: f("FireRadius", 0.0)?,
                damage_max: f("Damage_Max", 0.0)?,
                damage_min: f("Damage_Min", 0.0)?,
                impulse: f("Impulse", 0.0)?,
                effect: record.text_at("Effect").unwrap_or_default().to_owned(),
            });
        }
        Ok(out)
    }

    pub fn vehicle(&self, name: &str) -> Option<&VehicleDefinition> {
        self.vehicles
            .iter()
            .find(|v| v.name.eq_ignore_ascii_case(name))
    }

    pub fn explosion(&self, name: &str) -> Option<&ExplosionDefinition> {
        self.explosions
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
    }
}

const DEFAULT_HITPOINTS: f32 = 1000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageTuning {
    pub smoke_fraction: f32,
    pub fire_fraction: f32,
    pub collision_min_impulse: f32,
    pub collision_impulse_per_damage: f32,
}

impl Default for DamageTuning {
    fn default() -> Self {
        Self {
            smoke_fraction: 0.66,
            fire_fraction: 0.33,
            collision_min_impulse: 1000.0,
            collision_impulse_per_damage: 100.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DamageOutcome {
    pub damage: f32,
    pub remaining_hitpoints: f32,
    pub stage: DamageStage,
    pub effects: Vec<EffectRequest>,
}

#[derive(Clone, Debug)]
pub struct VehicleDamage {
    pub max_hitpoints: f32,
    pub hitpoints: f32,
    pub tuning: DamageTuning,
    stage: DamageStage,
    smoke_emitted: bool,
    fire_emitted: bool,
    explosion_emitted: bool,
}

impl VehicleDamage {
    pub fn new(max_hitpoints: f32) -> Result<Self> {
        if !max_hitpoints.is_finite() || max_hitpoints <= 0.0 {
            return Err(Error::InvalidNumber {
                field: "max_hitpoints",
                value: max_hitpoints.to_string(),
            });
        }
        Ok(Self {
            max_hitpoints,
            hitpoints: max_hitpoints,
            tuning: DamageTuning::default(),
            stage: DamageStage::Intact,
            smoke_emitted: false,
            fire_emitted: false,
            explosion_emitted: false,
        })
    }

    pub fn stage(&self) -> DamageStage {
        self.stage
    }

    pub fn render_state(&self) -> RenderDamageState {
        RenderDamageState {
            stage: self.stage,
            smoke: self.stage as u8 >= DamageStage::Smoke as u8,
            fire: self.stage as u8 >= DamageStage::Fire as u8,
            destroyed: self.stage == DamageStage::Wreck,
            detached_parts: 0,
        }
    }

    pub fn on_bullet_hit(&mut self, damage: f32, position: Vec3) -> DamageOutcome {
        self.apply_damage(damage, position, None)
    }

    pub fn on_collision_impulse(&mut self, impulse: f32, position: Vec3) -> DamageOutcome {
        let d = if impulse.is_finite() && impulse >= self.tuning.collision_min_impulse {
            (impulse - self.tuning.collision_min_impulse) / self.tuning.collision_impulse_per_damage
        } else {
            0.0
        };
        self.apply_damage(d, position, None)
    }

    pub fn on_explosion(
        &mut self,
        explosion: &ExplosionDefinition,
        distance: f32,
        direction: Vec3,
        position: Vec3,
    ) -> (DamageOutcome, Vec3) {
        self.on_explosion_mult(explosion, distance, direction, position, 1.0)
    }

    /// mission51b: on_explosion with the damage x `mult` (retail vehicle_set_explosion_damage_multiplier).
    pub fn on_explosion_mult(
        &mut self,
        explosion: &ExplosionDefinition,
        distance: f32,
        direction: Vec3,
        position: Vec3,
        mult: f32,
    ) -> (DamageOutcome, Vec3) {
        let d = explosion_damage(explosion, distance) * mult;
        let outcome = self.apply_damage(d, position, Some(explosion.effect.as_str()));
        let impulse = if explosion.impulse > 0.0 {
            direction.normalize_or_zero()
                * explosion.impulse
                * explosion_falloff(explosion, distance)
        } else {
            Vec3::ZERO
        };
        (outcome, impulse)
    }

    pub fn update(&mut self, _dt: f32, position: Vec3) -> Vec<EffectRequest> {
        let mut effects = Vec::new();
        if self.stage == DamageStage::Smoke && !self.smoke_emitted {
            effects.push(smoke(position));
            self.smoke_emitted = true;
        }
        if self.stage == DamageStage::Fire && !self.fire_emitted {
            effects.push(fire(position));
            self.fire_emitted = true;
        }
        effects
    }

    fn apply_damage(
        &mut self,
        damage: f32,
        position: Vec3,
        explosion_effect: Option<&str>,
    ) -> DamageOutcome {
        let damage = if damage.is_finite() {
            damage.max(0.0)
        } else {
            0.0
        };
        let old = self.stage;
        self.hitpoints = (self.hitpoints - damage).max(0.0);
        self.stage = if self.hitpoints <= 0.0 {
            DamageStage::Wreck
        } else if self.hitpoints <= self.max_hitpoints * self.tuning.fire_fraction {
            DamageStage::Fire
        } else if self.hitpoints <= self.max_hitpoints * self.tuning.smoke_fraction {
            DamageStage::Smoke
        } else {
            DamageStage::Intact
        };
        let mut effects = Vec::new();
        if self.stage as u8 >= DamageStage::Smoke as u8 && (old as u8) < DamageStage::Smoke as u8 {
            effects.push(smoke(position));
            self.smoke_emitted = true;
        }
        if self.stage as u8 >= DamageStage::Fire as u8 && (old as u8) < DamageStage::Fire as u8 {
            effects.push(fire(position));
            self.fire_emitted = true;
        }
        if self.stage == DamageStage::Wreck && !self.explosion_emitted {
            effects.push(EffectRequest {
                kind: EffectKind::Explosion,
                effect: explosion_effect.unwrap_or("CarDamage-Explosion").to_owned(),
                position,
                scale: 1.0,
                looping: false,
            });
            self.explosion_emitted = true;
        }
        DamageOutcome {
            damage,
            remaining_hitpoints: self.hitpoints,
            stage: self.stage,
            effects,
        }
    }
}

fn smoke(position: Vec3) -> EffectRequest {
    EffectRequest {
        kind: EffectKind::Smoke,
        effect: "vehicle_smoke".into(),
        position,
        scale: 1.0,
        looping: true,
    }
}
fn fire(position: Vec3) -> EffectRequest {
    EffectRequest {
        kind: EffectKind::Fire,
        effect: "vehicle_fire".into(),
        position,
        scale: 1.0,
        looping: true,
    }
}
fn explosion_falloff(e: &ExplosionDefinition, distance: f32) -> f32 {
    if e.radius <= 0.0 || !distance.is_finite() || distance >= e.radius {
        0.0
    } else {
        1.0 - (distance / e.radius).clamp(0.0, 1.0)
    }
}
pub fn explosion_damage(e: &ExplosionDefinition, distance: f32) -> f32 {
    if explosion_falloff(e, distance) == 0.0 {
        0.0
    } else {
        e.damage_min + (e.damage_max - e.damage_min) * explosion_falloff(e, distance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glock_shots_match_table_hitpoints() {
        let mut car = VehicleDamage::new(3000.0).unwrap();
        for _ in 0..19 {
            car.on_bullet_hit(150.0, Vec3::ZERO);
        }
        assert_eq!(car.hitpoints, 150.0);
        assert_eq!(car.stage(), DamageStage::Fire);
        let out = car.on_bullet_hit(150.0, Vec3::ZERO);
        assert_eq!(out.stage, DamageStage::Wreck);
        assert_eq!(
            out.effects
                .iter()
                .filter(|e| e.kind == EffectKind::Explosion)
                .count(),
            1
        );
    }

    #[test]
    fn explosion_damage_falls_off_to_edge() {
        let e = ExplosionDefinition {
            name: "Vehicle".into(),
            radius: 7.0,
            fire_radius: 7.0,
            damage_max: 1500.0,
            damage_min: 25.0,
            impulse: 10000.0,
            effect: "CarDamage-Explosion".into(),
        };
        assert_eq!(explosion_damage(&e, 0.0), 1500.0);
        assert_eq!(explosion_damage(&e, 7.0), 0.0);
        assert!((explosion_damage(&e, 3.5) - 762.5).abs() < 0.01);
    }

    #[test]
    fn bad_table_bytes_return_error() {
        assert!(DamageCatalog::from_xtbl_bytes(b"bad", None, b"bad").is_err());
    }

    #[test]
    fn real_tables_when_packfiles_are_configured() {
        if std::env::var_os("SR1_PACKFILES").is_none() {
            return;
        }
        let packs = sr_formats::vpp::PackSet::open_default().expect("SR1_PACKFILES packset");
        let vehicles = packs.read("vehicles.xtbl").expect("vehicles.xtbl");
        let groups = packs.read("vehicle_groups.xtbl").ok();
        let explosions = packs.read("explosions.xtbl").expect("explosions.xtbl");
        let catalog = DamageCatalog::from_xtbl_bytes(&vehicles, groups.as_deref(), &explosions)
            .expect("damage tables");
        assert!(catalog.vehicle("car_2dr_sports05").is_some());
        assert!(catalog.explosion("Vehicle").is_some());
    }
}
