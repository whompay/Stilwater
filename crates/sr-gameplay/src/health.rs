// SPDX-License-Identifier: Apache-2.0
//! Health, regeneration, cash, sprint meter, and respawn value logic.
//!
//! No player health, hospital placement, or death-cash constants were found
//! in the shipped `player.xtbl`; those are therefore explicit configuration,
//! not hidden claims about retail data.

use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HealthConfig {
    pub maximum: f32,
    pub regen_delay_seconds: f32,
    pub regen_per_second: f32,
}
impl Default for HealthConfig {
    fn default() -> Self {
        Self {
            maximum: 100.0,
            regen_delay_seconds: 3.0,
            regen_per_second: 10.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeathCause {
    Damage,
    Explosion,
    Fall,
    Drowning,
    Scripted,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DamageResult {
    pub requested: f32,
    pub applied: f32,
    pub remaining: f32,
    pub killed: bool,
    pub cause: Option<DeathCause>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Health {
    pub current: f32,
    pub maximum: f32,
    pub regen_delay_seconds: f32,
    pub regen_per_second: f32,
    pub seconds_since_damage: f32,
    pub invulnerable: bool,
    /// wheel168 (#307): incoming damage multiplier (retail weed Damage_Reduction: 1 - DR / 100 while active), 1 = normal.
    pub damage_scale: f32,
}
impl Health {
    pub fn new(config: HealthConfig) -> Self {
        let maximum = config.maximum.max(0.0);
        Self {
            current: maximum,
            maximum,
            regen_delay_seconds: config.regen_delay_seconds.max(0.0),
            regen_per_second: config.regen_per_second.max(0.0),
            seconds_since_damage: 0.0,
            invulnerable: false,
            damage_scale: 1.0, // wheel168
        }
    }
    pub fn with_maximum(maximum: f32) -> Self {
        Self::new(HealthConfig {
            maximum,
            ..HealthConfig::default()
        })
    }
    pub fn is_dead(&self) -> bool {
        self.current <= 0.0
    }
    pub fn fraction(&self) -> f32 {
        if self.maximum <= 0.0 {
            0.0
        } else {
            (self.current / self.maximum).clamp(0.0, 1.0)
        }
    }
    pub fn set_current(&mut self, value: f32) {
        self.current = value.clamp(0.0, self.maximum);
    }
    pub fn heal(&mut self, amount: f32) -> f32 {
        let amount = amount.max(0.0).min((self.maximum - self.current).max(0.0));
        self.current += amount;
        amount
    }
    pub fn damage(&mut self, amount: f32, cause: DeathCause) -> DamageResult {
        let requested = amount.max(0.0);
        if self.invulnerable || self.is_dead() {
            return DamageResult {
                requested,
                applied: 0.0,
                remaining: self.current,
                killed: self.is_dead(),
                cause: None,
            };
        }
        let applied = (requested * self.damage_scale.clamp(0.0, 1.0)).min(self.current); // wheel168: weed Damage_Reduction
        self.current -= applied;
        self.seconds_since_damage = 0.0;
        DamageResult {
            requested,
            applied,
            remaining: self.current,
            killed: self.is_dead(),
            cause: self.is_dead().then_some(cause),
        }
    }
    pub fn tick(&mut self, dt_seconds: f32) -> f32 {
        let dt = dt_seconds.max(0.0);
        self.seconds_since_damage += dt;
        if self.is_dead() || self.seconds_since_damage < self.regen_delay_seconds {
            0.0
        } else {
            self.heal(self.regen_per_second * dt)
        }
    }
    pub fn revive_full(&mut self) {
        self.current = self.maximum;
        self.seconds_since_damage = 0.0;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RespawnKind {
    Hospital,
    Checkpoint,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CashPolicy {
    Keep,
    LoseFraction(f32),
    LoseFixed(i64),
    Set(i64),
}
impl CashPolicy {
    pub fn apply(self, wallet: &mut Wallet) {
        match self {
            Self::Keep => {}
            Self::LoseFraction(f) => wallet.lose_fraction(f),
            Self::LoseFixed(n) => wallet.remove(n),
            Self::Set(n) => wallet.cash = n.max(0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RespawnRule {
    pub kind: RespawnKind,
    pub delay_seconds: f32,
    pub cash_policy: CashPolicy,
    pub restore_health_fraction: f32,
}
impl Default for RespawnRule {
    fn default() -> Self {
        Self {
            kind: RespawnKind::Checkpoint,
            delay_seconds: 0.0,
            cash_policy: CashPolicy::Keep,
            restore_health_fraction: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RespawnPoint {
    pub id: String,
    pub kind: RespawnKind,
    pub position: Vec3,
    pub yaw_radians: f32,
    pub priority: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RespawnState {
    pub dead: bool,
    pub cause: Option<DeathCause>,
    pub death_seconds: Option<f32>,
    pub rule: RespawnRule,
}
impl Default for RespawnState {
    fn default() -> Self {
        Self {
            dead: false,
            cause: None,
            death_seconds: None,
            rule: RespawnRule::default(),
        }
    }
}
impl RespawnState {
    pub fn on_damage(&mut self, result: DamageResult, now: f32, rule: RespawnRule) {
        if result.killed {
            self.dead = true;
            self.cause = result.cause;
            self.death_seconds = Some(now);
            self.rule = rule;
        }
    }
    pub fn ready(&self, now: f32) -> bool {
        self.dead
            && self
                .death_seconds
                .is_some_and(|t| now >= t + self.rule.delay_seconds.max(0.0))
    }
    pub fn choose_point<'a>(&self, points: &'a [RespawnPoint]) -> Option<&'a RespawnPoint> {
        points
            .iter()
            .filter(|p| p.kind == self.rule.kind)
            .max_by_key(|p| p.priority)
    }
    pub fn commit(&mut self) {
        self.dead = false;
        self.cause = None;
        self.death_seconds = None;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wallet {
    pub cash: i64,
}
impl Wallet {
    pub fn new(cash: i64) -> Self {
        Self { cash: cash.max(0) }
    }
    pub fn add(&mut self, amount: i64) {
        self.cash = self.cash.saturating_add(amount).max(0);
    }
    pub fn remove(&mut self, amount: i64) {
        self.cash = self.cash.saturating_sub(amount.max(0));
    }
    pub fn lose_fraction(&mut self, fraction: f32) {
        let keep = 1.0 - fraction.clamp(0.0, 1.0);
        self.cash = ((self.cash as f64) * keep as f64)
            .round()
            .clamp(0.0, i64::MAX as f64) as i64;
    }
}

/// Metered sprint values from `metered_sprint.xtbl`. Linear integration is a
/// deterministic policy; the table verifies the durations, not the native
/// interpolation implementation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SprintMeter {
    pub value: f32,
    pub use_seconds: f32,
    pub recharge_seconds: f32,
    pub delay_seconds: f32,
    pub delay_remaining: f32,
    pub sprinting: bool,
}
impl SprintMeter {
    pub fn single_player() -> Self {
        Self {
            value: 1.0,
            use_seconds: 10.0,
            recharge_seconds: 9.0,
            delay_seconds: 2.0,
            delay_remaining: 0.0,
            sprinting: false,
        }
    }
    pub fn multiplayer() -> Self {
        Self {
            value: 1.0,
            use_seconds: 3.0,
            recharge_seconds: 6.0,
            delay_seconds: 2.0,
            delay_remaining: 0.0,
            sprinting: false,
        }
    }
    pub fn set_sprinting(&mut self, enabled: bool) {
        if self.sprinting && !enabled {
            self.delay_remaining = self.delay_seconds;
        }
        self.sprinting = enabled && self.value > 0.0;
    }
    pub fn tick(&mut self, dt_seconds: f32) {
        let dt = dt_seconds.max(0.0);
        if self.sprinting {
            self.value = (self.value - dt / self.use_seconds.max(f32::MIN_POSITIVE)).max(0.0);
            if self.value == 0.0 {
                self.sprinting = false;
                self.delay_remaining = self.delay_seconds;
            }
        } else if self.delay_remaining > 0.0 {
            self.delay_remaining = (self.delay_remaining - dt).max(0.0);
        } else {
            self.value = (self.value + dt / self.recharge_seconds.max(f32::MIN_POSITIVE)).min(1.0);
        }
    }
}
