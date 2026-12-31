// SPDX-License-Identifier: Apache-2.0
//! Small deterministic combat controller seam.
//!
//! The original runtime AI object is not recovered. These types are an engine
//! owned representation of the verified script controls and table semantics.

use glam::Vec3;
use std::cmp::Ordering;

pub type ActorId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Team {
    Neutral,
    Playas,
    Police,
    LosCarnales,
    ViceKings,
    Rollers,
    Civilian,
    Custom(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition {
    Friendly,
    Neutral,
    Suspicious,
    Hostile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CombatMode {
    Ambient,
    Suspicious,
    InvestigateSound,
    SeekTarget,
    SeekCover,
    Attack,
    Suppress,
    Flee,
    Pursue,
    Arrest,
    Disabled,
    Scripted,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisionConfig {
    pub far_distance_m: f32,
    pub far_cone_degrees: f32,
    pub near_distance_m: f32,
    pub near_cone_degrees: f32,
}
impl Default for VisionConfig {
    fn default() -> Self {
        Self {
            far_distance_m: 40.0,
            far_cone_degrees: 120.0,
            near_distance_m: 8.0,
            near_cone_degrees: 240.0,
        }
    }
}
impl VisionConfig {
    pub fn sees(&self, forward: Vec3, to_target: Vec3) -> bool {
        let distance = to_target.length();
        if !distance.is_finite() || distance <= 0.0 {
            return false;
        }
        let limit = if distance <= self.near_distance_m.max(0.0) {
            self.near_cone_degrees
        } else if distance <= self.far_distance_m.max(0.0) {
            self.far_cone_degrees
        } else {
            return false;
        };
        let f = forward.normalize_or_zero();
        let t = to_target / distance;
        if f.length_squared() < 0.5 {
            return false;
        }
        f.dot(t) >= (limit.to_radians() * 0.5).cos()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Personality {
    pub attack_player: f32,
    pub attack_non_player: f32,
    pub retaliate_when_attacked: f32,
    pub use_cover: f32,
    pub flee: f32,
    pub hearing_enabled: bool,
}
impl Default for Personality {
    fn default() -> Self {
        Self {
            attack_player: 1.0,
            attack_non_player: 0.1,
            retaliate_when_attacked: 1.0,
            use_cover: 0.5,
            flee: 0.0,
            hearing_enabled: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RankAttributes {
    pub detection: VisionConfig,
    pub weapon_lock_angle_degrees: f32,
    pub weapon_lock_time_seconds: f32,
    pub melee_reaction_seconds: f32,
    pub combo_delay_seconds: f32,
}
impl Default for RankAttributes {
    fn default() -> Self {
        Self {
            detection: VisionConfig::default(),
            weapon_lock_angle_degrees: 0.0,
            weapon_lock_time_seconds: 0.0,
            melee_reaction_seconds: 0.0,
            combo_delay_seconds: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundKind {
    Gunshot,
    Explosion,
    Melee,
    Vehicle,
    Scripted,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeardEvent {
    pub source: Option<ActorId>,
    pub position: Vec3,
    pub loudness: f32,
    pub kind: SoundKind,
    pub timestamp: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetObservation {
    pub id: ActorId,
    pub team: Team,
    pub position: Vec3,
    pub distance_m: f32,
    pub disposition: Disposition,
    pub visible: bool,
    pub threat: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LastKnownTarget {
    pub id: ActorId,
    pub position: Vec3,
    pub timestamp: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoverState {
    pub desired: bool,
    pub position: Option<Vec3>,
    pub normal: Option<Vec3>,
    pub occupied: bool,
}
impl Default for CoverState {
    fn default() -> Self {
        Self {
            desired: false,
            position: None,
            normal: None,
            occupied: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CombatState {
    pub mode: CombatMode,
    pub target: Option<ActorId>,
    pub lock_on_seconds: f32,
    pub time_since_seen: f32,
    pub time_since_damaged: f32,
    pub hits_received: u32,
    pub next_attack_seconds: f32,
}
impl Default for CombatState {
    fn default() -> Self {
        Self {
            mode: CombatMode::Ambient,
            target: None,
            lock_on_seconds: 0.0,
            time_since_seen: f32::INFINITY,
            time_since_damaged: f32::INFINITY,
            hits_received: 0,
            next_attack_seconds: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CombatActor {
    pub id: ActorId,
    pub team: Team,
    pub rank: u8,
    pub personality: Personality,
    pub rank_attributes: RankAttributes,
    pub position: Vec3,
    pub forward: Vec3,
    pub health: f32,
    pub combat_enabled: bool,
    pub attack_player: bool,
    pub attack_peds: bool,
    pub attack_enemies: bool,
    pub dont_attack_on_sight: bool,
    pub hearing_enabled: bool,
    pub forced_target: Option<ActorId>,
    pub priority_target: Option<ActorId>,
    pub state: CombatState,
    pub cover: CoverState,
    pub last_known_target: Option<LastKnownTarget>,
}
impl CombatActor {
    pub fn new(id: ActorId, team: Team, position: Vec3) -> Self {
        Self {
            id,
            team,
            rank: 1,
            personality: Personality::default(),
            rank_attributes: RankAttributes::default(),
            position,
            forward: Vec3::Z,
            health: 100.0,
            combat_enabled: true,
            attack_player: true,
            attack_peds: true,
            attack_enemies: true,
            dont_attack_on_sight: false,
            hearing_enabled: true,
            forced_target: None,
            priority_target: None,
            state: CombatState::default(),
            cover: CoverState::default(),
            last_known_target: None,
        }
    }
    pub fn disposition(&self, other: Team, is_player: bool) -> Disposition {
        if is_player {
            return if self.attack_player {
                Disposition::Hostile
            } else {
                Disposition::Neutral
            };
        }
        if other == self.team {
            return Disposition::Friendly;
        }
        if self.attack_enemies {
            Disposition::Hostile
        } else if self.attack_peds {
            Disposition::Suspicious
        } else {
            Disposition::Neutral
        }
    }
    pub fn can_see(&self, position: Vec3, line_of_sight: bool) -> bool {
        line_of_sight
            && self
                .rank_attributes
                .detection
                .sees(self.forward, position - self.position)
    }
    pub fn hear(&mut self, event: HeardEvent) -> bool {
        if !self.hearing_enabled || !self.personality.hearing_enabled || event.loudness <= 0.0 {
            return false;
        }
        let distance = event.position.distance(self.position).max(1.0);
        if event.loudness / (distance * distance) < 0.001 {
            return false;
        }
        self.last_known_target = event.source.map(|id| LastKnownTarget {
            id,
            position: event.position,
            timestamp: event.timestamp,
        });
        if self.state.mode == CombatMode::Ambient {
            self.state.mode = CombatMode::InvestigateSound;
        }
        true
    }
    pub fn set_forced_target(&mut self, target: Option<ActorId>) {
        self.forced_target = target;
        if target.is_some() && self.combat_enabled {
            self.state.mode = CombatMode::Scripted;
        } else if target.is_none() && self.state.mode == CombatMode::Scripted {
            self.state.mode = CombatMode::Ambient;
        }
    }
    pub fn set_priority_target(&mut self, target: Option<ActorId>) {
        self.priority_target = target;
    }
    pub fn set_combat_enabled(&mut self, enabled: bool) {
        self.combat_enabled = enabled;
        if !enabled {
            self.state.mode = CombatMode::Disabled;
            self.state.target = None;
        } else if self.state.mode == CombatMode::Disabled {
            self.state.mode = CombatMode::Ambient;
        }
    }
    pub fn choose_target(&self, observations: &[TargetObservation]) -> Option<TargetObservation> {
        if !self.combat_enabled {
            return None;
        }
        if let Some(id) = self.forced_target {
            return observations.iter().copied().find(|o| o.id == id);
        }
        if let Some(id) = self.priority_target {
            if let Some(o) = observations
                .iter()
                .copied()
                .find(|o| o.id == id && o.disposition == Disposition::Hostile)
            {
                return Some(o);
            }
        }
        observations
            .iter()
            .copied()
            .filter(|o| {
                o.visible && o.disposition == Disposition::Hostile && !self.dont_attack_on_sight
            })
            .max_by(|a, b| {
                a.threat
                    .partial_cmp(&b.threat)
                    .unwrap_or(Ordering::Equal)
                    .then_with(|| {
                        b.distance_m
                            .partial_cmp(&a.distance_m)
                            .unwrap_or(Ordering::Equal)
                    })
            })
    }
    pub fn update(&mut self, dt_seconds: f32, observations: &[TargetObservation]) {
        let dt = dt_seconds.max(0.0);
        if !self.combat_enabled {
            self.state.mode = CombatMode::Disabled;
            return;
        }
        self.state.time_since_seen += dt;
        self.state.time_since_damaged += dt;
        if let Some(target) = self.choose_target(observations) {
            self.state.target = Some(target.id);
            self.state.time_since_seen = 0.0;
            self.last_known_target = Some(LastKnownTarget {
                id: target.id,
                position: target.position,
                timestamp: 0.0,
            });
            self.state.mode = if self.forced_target.is_some() {
                CombatMode::Scripted
            } else if self.team == Team::Police && target.disposition == Disposition::Hostile {
                CombatMode::Pursue
            } else {
                CombatMode::Attack
            };
            self.cover.desired = self.personality.use_cover > 0.0;
        } else if self.state.mode == CombatMode::Attack || self.state.mode == CombatMode::Pursue {
            self.state.mode = CombatMode::InvestigateSound;
        }
    }
    pub fn took_damage(&mut self) {
        self.state.hits_received = self.state.hits_received.saturating_add(1);
        self.state.time_since_damaged = 0.0;
        if self.state.mode == CombatMode::Ambient && self.personality.retaliate_when_attacked > 0.0
        {
            self.state.mode = CombatMode::SeekTarget;
        }
    }
}
