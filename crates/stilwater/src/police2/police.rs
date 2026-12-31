// SPDX-License-Identifier: Apache-2.0
//! Table-driven police director. This module owns wanted response state; the
//! executable supplies rendering, peds, vehicles, collision and wallet seams.

use super::rules::{self, ResourceTier, ResponseRow, WeaponKind};
use glam::Vec3;

pub type UnitId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitMode {
    Spawning,
    FootPursuit,
    VehiclePursuit,
    Searching,
    Arresting,
    Dead,
    Leaving,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Visible,
    Hidden,
    TooFar,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeathCause {
    Bullet,
    Vehicle,
    World,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerState {
    pub position: Vec3,
    pub velocity: Vec3,
    pub alive: bool,
    pub in_vehicle: bool,
    pub vehicle_speed: f32,
    pub health: f32,
    pub cash: i64,
}
impl Default for PlayerState {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            velocity: Vec3::ZERO,
            alive: true,
            in_vehicle: false,
            vehicle_speed: 0.0,
            health: 1000.0,
            cash: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CopUnit {
    pub id: UnitId,
    pub tier: ResourceTier,
    pub mode: UnitMode,
    pub position: Vec3,
    pub velocity: Vec3,
    pub weapon: WeaponKind,
    pub character: &'static str,
    pub vehicle: Option<&'static str>,
    pub last_known_player: Vec3,
    pub last_seen: f32,
    pub search_started: f32,
    pub arrest_elapsed: f32,
    pub fire_cooldown: f32,
    pub health: f32,
}
impl CopUnit {
    pub fn foot(&self) -> bool {
        self.vehicle.is_none()
    }
    pub fn can_shoot(&self) -> bool {
        matches!(
            self.mode,
            UnitMode::FootPursuit | UnitMode::VehiclePursuit | UnitMode::Arresting
        ) && self.health > 0.0
    }
}

/// police39: STILWATER_LVL1_39=0 = old (units dropped when the level falls under 2).
pub fn lvl1_39_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LVL1_39").map_or(true, |v| v.trim() != "0"))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PursuitPolicy {
    pub sight_radius: f32,
    pub search_seconds: f32,
    pub despawn_radius: f32,
    pub arrest_distance: f32,
    pub arrest_hold_seconds: f32,
    pub arrest_speed_limit: f32,
    pub minimum_arresting_officers: u8,
    pub cop_damage: f32,
    pub cop_shot_interval: f32,
}
impl Default for PursuitPolicy {
    fn default() -> Self {
        Self {
            sight_radius: 60.0,
            search_seconds: 18.0,
            despawn_radius: 180.0,
            arrest_distance: 1.35,
            arrest_hold_seconds: 1.0,
            arrest_speed_limit: 1.0,
            minimum_arresting_officers: 1,
            cop_damage: 35.0,
            cop_shot_interval: 0.85,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    ShotFired,
    CivilianShot,
    CivilianKilled,
    OfficerKilled,
    OfficerHit,
    VehicleStolen,
    PoliceVehicleDestroyed,
    PlayerDamaged,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WantedEvent {
    pub kind: EventKind,
    pub points: f32,
    pub detected: bool,
    pub at: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PoliceEvent {
    LevelChanged { from: u8, to: u8 },
    WaveRequested { tier: ResourceTier, count: u8 },
    UnitSpawned(UnitId),
    UnitLeft(UnitId),
    UnitSearching(UnitId),
    UnitShooting { id: UnitId, damage: f32 },
    ArrestStarted(UnitId),
    Busted { by: UnitId },
    PlayerKilled,
    PlayerRespawned { position: Vec3, cash_lost: i64 },
    Decayed { points: f32 },
    HidingChanged(bool),
}

#[derive(Clone, Debug, Default)]
pub struct PoliceFrame {
    pub events: Vec<PoliceEvent>,
    pub shots: Vec<(UnitId, Vec3, Vec3, WeaponKind)>,
    pub level: u8,
    pub points: f32,
    pub busted: bool,
    pub player_damage: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpawnRequest {
    pub tier: ResourceTier,
    pub character: &'static str,
    pub vehicle: Option<&'static str>,
    pub position: Vec3,
    pub yaw: f32,
    pub weapon: WeaponKind,
    pub unit_id: UnitId,
}

/// The adopter uses this to connect the director to `peds.rs`, `drive.rs`,
/// `combat.rs`, and the traffic module without coupling this incoming folder
/// to private executable structs.
pub trait PoliceHost {
    fn spawn_cop(&mut self, request: SpawnRequest) -> bool;
    fn remove_cop(&mut self, id: UnitId);
    fn cop_position(&self, id: UnitId) -> Option<Vec3>;
    fn line_of_sight(&self, from: Vec3, to: Vec3) -> bool;
    fn road_spawn(&self, near: Vec3, behind: Vec3, vehicle: bool) -> Option<(Vec3, f32)>;
    fn apply_player_damage(&mut self, amount: f32);
    fn apply_cash_penalty(&mut self, amount: i64);
    fn respawn_player(&mut self, position: Vec3);
}

pub trait TrafficPolice {
    fn request_vehicle_pursuit(&mut self, unit: UnitId, vehicle: &str, target: Vec3);
    fn update_vehicle_pursuit(&mut self, unit: UnitId, target: Vec3, dt: f32);
    fn release_vehicle(&mut self, unit: UnitId);
}

pub struct PoliceDirector {
    pub points: f32,
    pub level: u8,
    pub units: Vec<CopUnit>,
    pub next_ordinary: f32,
    pub next_roadblock: f32,
    pub next_helicopter: f32,
    pub last_positive_event: f32,
    pub hiding: bool,
    pub busted: bool,
    pub rng: u32,
    pub next_id: UnitId,
    pub policy: PursuitPolicy,
    pub respawn_position: Vec3,
    /// police38: units riding in a police car that is chasing / driving to the player. Their car decides when
    /// they are lost (police35 redispatch); the on-foot sight / search / 180 m rules do not drop them.
    pub held38: Vec<UnitId>,
}
impl Default for PoliceDirector {
    fn default() -> Self {
        Self::new(PursuitPolicy::default())
    }
}
impl PoliceDirector {
    pub fn new(policy: PursuitPolicy) -> Self {
        Self {
            points: 0.0,
            level: 0,
            units: Vec::new(),
            next_ordinary: 0.0,
            next_roadblock: f32::INFINITY,
            next_helicopter: f32::INFINITY,
            last_positive_event: f32::NEG_INFINITY,
            hiding: false,
            busted: false,
            rng: 0x51A7_2006,
            next_id: 1,
            policy,
            respawn_position: Vec3::ZERO,
            held38: Vec::new(), // police38
        }
    }
    pub fn level_for_points(&self) -> u8 {
        rules::level_for_points(self.points)
    }
    pub fn ingest(&mut self, event: WantedEvent) -> bool {
        if !event.points.is_finite() || event.points <= 0.0 || !event.detected {
            return false;
        }
        self.points = (self.points + event.points).clamp(0.0, 100_000.0);
        self.last_positive_event = event.at;
        self.hiding = false;
        true
    }
    pub fn ingest_many(&mut self, events: &[WantedEvent]) -> usize {
        events.iter().filter(|e| self.ingest(**e)).count()
    }
    fn rand(&mut self) -> f32 {
        self.rng = self.rng.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.rng as f32) / (u32::MAX as f32)
    }
    fn range(&mut self, min: f32, max: f32) -> f32 {
        min + (max - min).max(0.0) * self.rand()
    }
    fn row_for(&self, tier: ResourceTier) -> Option<&'static ResponseRow> {
        rules::row_for(tier, self.level)
    }
    fn active(&self, tier: ResourceTier) -> usize {
        self.units
            .iter()
            .filter(|u| u.tier == tier && !matches!(u.mode, UnitMode::Dead | UnitMode::Leaving))
            .count()
    }
    fn transition_level(&mut self, frame: &mut PoliceFrame) {
        let old = self.level;
        self.level = self.level_for_points();
        if old != self.level {
            frame.events.push(PoliceEvent::LevelChanged {
                from: old,
                to: self.level,
            });
            // police39: qa38 (stand at lvl 2, 301 pts): the retail decay (notoriety_levels.xtbl lvl 2: 8 s, 5/s)
            // took the points under 300 -> level 1 -> every unit dropped at once while the officers 26-52 m away kept
            // shooting (actors re-acquire). notoriety_spawn.xtbl has no dispatch at level 1 (no new waves), but the
            // officers already on the scene stay in the pursuit until the level is 0 (GUESSED: SR1 one-star cops
            // attack). STILWATER_LVL1_39=0 = old (drop all at level < 2).
            if self.level < if lvl1_39_on() { 1 } else { 2 } {
                self.clear_units(frame);
            }
        }
    }
    fn clear_units(&mut self, frame: &mut PoliceFrame) {
        for u in &mut self.units {
            if !matches!(u.mode, UnitMode::Dead | UnitMode::Leaving) {
                u.mode = UnitMode::Leaving;
                frame.events.push(PoliceEvent::UnitLeft(u.id));
            }
        }
    }
    fn decay(
        &mut self,
        now: f32,
        dt: f32,
        player: PlayerState,
        host: &impl PoliceHost,
        frame: &mut PoliceFrame,
    ) {
        let rule = rules::RETAIL_LEVELS[usize::from(self.level.min(5))];
        if rule.decay_points_per_second <= 0.0
            || now < self.last_positive_event + rule.first_decay_seconds
        {
            self.hiding = false;
            return;
        }
        let visible = self
            .units
            .iter()
            .any(|u| matches!(self.visibility(u, player, host), Visibility::Visible));
        if visible {
            self.hiding = false;
            return;
        }
        self.hiding = true;
        let before = self.points;
        self.points = (self.points - rule.decay_points_per_second * dt.max(0.0)).max(0.0);
        if self.points < before {
            frame.events.push(PoliceEvent::Decayed {
                points: self.points,
            });
        }
    }
    fn visibility(
        &self,
        unit: &CopUnit,
        player: PlayerState,
        host: &impl PoliceHost,
    ) -> Visibility {
        let d = unit.position.distance(player.position);
        if !d.is_finite() || d > self.policy.despawn_radius {
            Visibility::TooFar
        } else if host.line_of_sight(unit.position + Vec3::Y, player.position + Vec3::Y)
            && d <= self.policy.sight_radius
        {
            Visibility::Visible
        } else {
            Visibility::Hidden
        }
    }
    fn schedule(&mut self, now: f32) {
        if self.next_ordinary == 0.0 {
            self.next_ordinary = now;
        }
        if self.level >= 3 && self.next_roadblock.is_infinite() {
            let r = rules::RETAIL_LEVELS[usize::from(self.level)];
            self.next_roadblock = now
                + self.range(
                    r.roadblock_min_seconds.unwrap_or(20.0),
                    r.roadblock_max_seconds.unwrap_or(30.0),
                );
        }
        if self.level < 3 {
            self.next_roadblock = f32::INFINITY;
        }
        if self.level >= 4 && self.next_helicopter.is_infinite() {
            self.next_helicopter = now + self.range(8.0, 15.0);
        }
        if self.level < 4 {
            self.next_helicopter = f32::INFINITY;
        }
    }
    fn request_wave(
        &mut self,
        tier: ResourceTier,
        now: f32,
        player: PlayerState,
        host: &mut impl PoliceHost,
        frame: &mut PoliceFrame,
    ) {
        let Some(row) = self.row_for(tier).copied() else {
            return;
        };
        let existing = self.active(tier) as u8;
        if existing >= row.npc_cap {
            return;
        }
        let remaining = row.npc_cap - existing;
        let count = remaining.min(row.occupants.max(1));
        frame
            .events
            .push(PoliceEvent::WaveRequested { tier, count });
        for _ in 0..count {
            let behind = (player.position - player.velocity.normalize_or_zero() * 30.0).with_y(0.0);
            let Some((p, yaw)) =
                host.road_spawn(player.position, behind, row.vehicle.is_empty() == false)
            else {
                break;
            };
            let weapon = rules::weighted_weapon(&row, self.rand());
            let vehicle = if row.vehicle.is_empty() {
                None
            } else {
                Some(row.vehicle)
            };
            let id = self.next_id;
            self.next_id = self.next_id.wrapping_add(1).max(1);
            let req = SpawnRequest {
                tier,
                character: row.character,
                vehicle,
                position: p,
                yaw,
                weapon,
                unit_id: id,
            };
            if host.spawn_cop(req) {
                let fire_cooldown = self.range(0.2, 0.8); // coord7: borrow fix
                self.units.push(CopUnit {
                    id,
                    tier,
                    mode: if vehicle.is_some() {
                        UnitMode::VehiclePursuit
                    } else {
                        UnitMode::FootPursuit
                    },
                    position: p,
                    velocity: Vec3::ZERO,
                    weapon,
                    character: row.character,
                    vehicle,
                    last_known_player: player.position,
                    last_seen: now,
                    search_started: now,
                    arrest_elapsed: 0.0,
                    fire_cooldown,
                    health: 350.0,
                });
                frame.events.push(PoliceEvent::UnitSpawned(id));
            }
        }
    }
    /// gang178 PATROL178: the officer in a patrol car joins the pursuit (as if dispatched in it).
    pub fn adopt178(&mut self, now: f32, position: Vec3, player: Vec3) -> Option<SpawnRequest> {
        let row = rules::row_for(ResourceTier::Officer, self.level.max(2)).copied()?;
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let weapon = rules::weighted_weapon(&row, self.rand());
        let fire_cooldown = self.range(0.2, 0.8);
        self.units.push(CopUnit { id, tier: ResourceTier::Officer, mode: UnitMode::VehiclePursuit, position, velocity: Vec3::ZERO, weapon, character: row.character, vehicle: Some(row.vehicle), last_known_player: player, last_seen: now, search_started: now, arrest_elapsed: 0.0, fire_cooldown, health: 350.0 });
        Some(SpawnRequest { tier: ResourceTier::Officer, character: row.character, vehicle: Some(row.vehicle), position, yaw: 0.0, weapon, unit_id: id })
    }
    fn update_unit(
        &mut self,
        unit: &mut CopUnit,
        now: f32,
        dt: f32,
        player: PlayerState,
        host: &mut impl PoliceHost,
        frame: &mut PoliceFrame,
    ) {
        if unit.health <= 0.0 {
            unit.mode = UnitMode::Dead;
            return;
        }
        let mut vis = self.visibility(unit, player, host);
        // police38: a unit inside its pursuing police car stays in the pursuit (qa37: 6 units -> 0 at once when
        // every car was > 60 m behind / out of sight for 18 s; retail notoriety_despawn.xtbl only despawns
        // abandoned cars, never the crews of chasing cars).
        if self.held38.contains(&unit.id) && vis != Visibility::Visible {
            unit.last_seen = now;
            vis = Visibility::Hidden;
        }
        match vis {
            Visibility::Visible => {
                unit.last_known_player = player.position;
                unit.last_seen = now;
                unit.search_started = now;
                if unit.mode == UnitMode::Searching {
                    unit.mode = if unit.vehicle.is_some() {
                        UnitMode::VehiclePursuit
                    } else {
                        UnitMode::FootPursuit
                    };
                }
            }
            Visibility::Hidden => {
                if now - unit.last_seen > self.policy.search_seconds {
                    unit.mode = UnitMode::Leaving;
                    frame.events.push(PoliceEvent::UnitLeft(unit.id));
                } else if unit.mode != UnitMode::Searching {
                    unit.mode = UnitMode::Searching;
                    unit.search_started = now;
                    frame.events.push(PoliceEvent::UnitSearching(unit.id));
                }
            }
            Visibility::TooFar => {
                unit.mode = UnitMode::Leaving;
                frame.events.push(PoliceEvent::UnitLeft(unit.id));
            }
        }
        if matches!(unit.mode, UnitMode::Leaving | UnitMode::Dead) {
            return;
        }
        let target = if unit.mode == UnitMode::Searching {
            unit.last_known_player
        } else {
            player.position
        };
        let delta = (target - unit.position).with_y(0.0);
        let dist = delta.length();
        if dist > 0.1 {
            let speed = if unit.vehicle.is_some() { 9.0 } else { 3.8 };
            unit.velocity = delta.normalize_or_zero() * speed;
            unit.position += unit.velocity * dt;
        }
        if unit.foot()
            && !player.in_vehicle
            && dist <= self.policy.arrest_distance
            && player.velocity.length() <= self.policy.arrest_speed_limit
            && vis == Visibility::Visible
        {
            unit.mode = UnitMode::Arresting;
            unit.arrest_elapsed += dt;
            if unit.arrest_elapsed >= self.policy.arrest_hold_seconds {
                frame.busted = true;
                frame.events.push(PoliceEvent::Busted { by: unit.id });
                self.busted = true;
            }
        } else {
            unit.arrest_elapsed = 0.0;
        }
        unit.fire_cooldown -= dt;
        if unit.can_shoot()
            && vis == Visibility::Visible
            && dist > self.policy.arrest_distance * 1.5
            && unit.fire_cooldown <= 0.0
        {
            let from = unit.position + Vec3::Y * 1.3;
            let to = player.position + Vec3::Y * 1.0;
            let dir = (to - from).normalize_or_zero();
            if host.line_of_sight(from, to) {
                unit.fire_cooldown = self.policy.cop_shot_interval;
                frame.shots.push((unit.id, from, dir, unit.weapon));
                frame.player_damage += self.policy.cop_damage;
                frame.events.push(PoliceEvent::UnitShooting {
                    id: unit.id,
                    damage: self.policy.cop_damage,
                });
            }
        }
    }
    pub fn update(
        &mut self,
        now: f32,
        dt: f32,
        player: PlayerState,
        host: &mut impl PoliceHost,
    ) -> PoliceFrame {
        let mut frame = PoliceFrame::default();
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.25)
        } else {
            0.0
        };
        self.transition_level(&mut frame);
        self.decay(now, dt, player, host, &mut frame);
        self.transition_level(&mut frame);
        self.schedule(now);
        if self.level >= 2 && now >= self.next_ordinary {
            let tier = if self.level == 5 && self.rand() >= 0.2 {
                ResourceTier::Fbi
            } else {
                ResourceTier::Officer
            };
            self.request_wave(tier, now, player, host, &mut frame);
            if let Some(r) = self.row_for(tier) {
                self.next_ordinary = now + self.range(r.min_seconds, r.max_seconds);
            }
        }
        if self.level >= 3 && now >= self.next_roadblock {
            self.request_wave(ResourceTier::Swat, now, player, host, &mut frame);
            self.next_roadblock = now + self.range(10.0, 20.0);
        }
        if self.level >= 4 && now >= self.next_helicopter {
            self.request_wave(ResourceTier::Helicopter, now, player, host, &mut frame);
            self.next_helicopter = now + self.range(8.0, 15.0);
        }
        let mut busted = self.busted;
        let mut units = std::mem::take(&mut self.units);
        for unit in &mut units {
            self.update_unit(unit, now, dt, player, host, &mut frame);
            busted |= frame.busted;
        }
        self.busted = busted;
        self.units = units;
        if frame.player_damage > 0.0 {
            host.apply_player_damage(frame.player_damage);
        }
        if self.busted {
            self.resolve_bust(player, host, &mut frame);
        }
        self.units.retain(|u| {
            if matches!(u.mode, UnitMode::Leaving | UnitMode::Dead) {
                host.remove_cop(u.id);
                false
            } else {
                true
            }
        });
        frame.level = self.level;
        frame.points = self.points;
        frame
    }
    fn resolve_bust(
        &mut self,
        player: PlayerState,
        host: &mut impl PoliceHost,
        frame: &mut PoliceFrame,
    ) {
        let penalty = (player.cash.max(0) / 10).max(100).min(10_000);
        host.apply_cash_penalty(penalty);
        host.respawn_player(self.respawn_position);
        self.points = 0.0;
        self.level = 0;
        self.busted = false;
        self.hiding = false;
        self.clear_units(frame);
        frame.events.push(PoliceEvent::PlayerRespawned {
            position: self.respawn_position,
            cash_lost: penalty,
        });
    }
    pub fn notify_player_death(&mut self, host: &mut impl PoliceHost, frame: &mut PoliceFrame) {
        self.points = 0.0;
        self.level = 0;
        self.clear_units(frame);
        self.busted = false;
        host.respawn_player(self.respawn_position);
        frame.events.push(PoliceEvent::PlayerKilled);
        frame.events.push(PoliceEvent::PlayerRespawned {
            position: self.respawn_position,
            cash_lost: 0,
        });
    }
    pub fn set_respawn_position(&mut self, position: Vec3) {
        if position.is_finite() {
            self.respawn_position = position;
        }
    }
    pub fn mark_unit_hit(
        &mut self,
        id: UnitId,
        damage: f32,
        cause: DeathCause,
    ) -> Option<WantedEvent> {
        let u = self.units.iter_mut().find(|u| u.id == id)?;
        if !damage.is_finite() || damage <= 0.0 {
            return None;
        }
        u.health = (u.health - damage).max(0.0);
        if u.health == 0.0 {
            u.mode = UnitMode::Dead;
            return Some(WantedEvent {
                kind: EventKind::OfficerKilled,
                points: if matches!(cause, DeathCause::Vehicle) {
                    75.0
                } else {
                    50.0
                },
                detected: true,
                at: self.last_positive_event,
            });
        }
        Some(WantedEvent {
            kind: EventKind::OfficerHit,
            points: 0.0,
            detected: true,
            at: self.last_positive_event,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct H;
    impl PoliceHost for H {
        fn spawn_cop(&mut self, _: SpawnRequest) -> bool {
            true
        }
        fn remove_cop(&mut self, _: UnitId) {}
        fn cop_position(&self, _: UnitId) -> Option<Vec3> {
            None
        }
        fn line_of_sight(&self, _: Vec3, _: Vec3) -> bool {
            true
        }
        fn road_spawn(&self, n: Vec3, _: Vec3, _: bool) -> Option<(Vec3, f32)> {
            Some((n + Vec3::X * 20.0, 0.0))
        }
        fn apply_player_damage(&mut self, _: f32) {}
        fn apply_cash_penalty(&mut self, _: i64) {}
        fn respawn_player(&mut self, _: Vec3) {}
    }
    #[test]
    fn response_starts_at_two_stars() {
        let mut p = PoliceDirector::default();
        p.ingest(WantedEvent {
            kind: EventKind::CivilianKilled,
            points: 300.0,
            detected: true,
            at: 0.0,
        });
        let mut h = H;
        let f = p.update(0.0, 0.016, PlayerState::default(), &mut h);
        assert_eq!(f.level, 2);
        assert!(!p.units.is_empty());
    }
    // police39: qa38 - the level falling 2 -> 1 keeps the officers on the scene; level 0 clears them.
    #[test]
    fn police39_level1_keeps_units() {
        let mut p = PoliceDirector::default();
        p.points = 301.0;
        let mut h = H;
        let f = p.update(0.0, 0.016, PlayerState::default(), &mut h);
        assert_eq!(f.level, 2);
        let n = p.units.len();
        assert!(n > 0);
        p.points = 295.0;
        let f = p.update(0.1, 0.016, PlayerState::default(), &mut h);
        assert_eq!(f.level, 1);
        assert_eq!(p.units.len(), n, "level 1 keeps the officers already there");
        p.points = 0.0;
        let f = p.update(0.2, 0.016, PlayerState::default(), &mut h);
        assert_eq!(f.level, 0);
        assert!(p.units.is_empty());
    }
    #[test]
    fn invalid_event_is_ignored() {
        let mut p = PoliceDirector::default();
        assert!(!p.ingest(WantedEvent {
            kind: EventKind::ShotFired,
            points: f32::NAN,
            detected: true,
            at: 0.0
        }));
    }
}
