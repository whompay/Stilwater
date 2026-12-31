// SPDX-License-Identifier: Apache-2.0
use crate::tables::{DamageSource, LevelObjectDef};

/// Runtime state for a breakable or movable level object.  This is intentionally
/// independent from a physics backend: the renderer, Rapier adapter, and script
/// host can all consume the same transition result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BreakableState { Alive, Dislodged, Dead, Hidden, Expired }

impl Default for BreakableState { fn default() -> Self { Self::Alive } }

#[derive(Clone, Debug, PartialEq)]
pub enum PropEvent {
    None,
    Dislodged { effect: Option<String>, coins: Option<i64> },
    Died { effect: Option<String>, explosion: Option<String> },
    Hidden,
    Expired,
}

#[derive(Clone, Debug)]
pub struct BreakableRuntime {
    pub state: BreakableState,
    pub hitpoints: f32,
    pub dislodge_damage: f32,
    pub lifetime_remaining: Option<f32>,
    pub damage_total: f32,
}

impl BreakableRuntime {
    pub fn from_definition(def: &LevelObjectDef) -> Self {
        let hitpoints = def.hitpoints.unwrap_or(f32::INFINITY).max(0.0);
        let dislodge_damage = def.anchored.as_ref().and_then(|a| a.dislodge_hitpoints).unwrap_or(f32::INFINITY).max(0.0);
        Self { state: BreakableState::Alive, hitpoints, dislodge_damage, lifetime_remaining: None, damage_total: 0.0 }
    }

    pub fn apply_damage(&mut self, def: &LevelObjectDef, source: DamageSource, amount: f32) -> PropEvent {
        if !matches!(self.state, BreakableState::Alive | BreakableState::Dislodged) || amount <= 0.0 || !amount.is_finite() || !def.damaged_by.accepts(source) { return PropEvent::None; }
        self.damage_total += amount;
        self.hitpoints = (self.hitpoints - amount).max(0.0);
        if matches!(self.state, BreakableState::Alive) && self.hitpoints <= self.dislodge_damage && self.can_dislodge(def, source) {
            self.state = BreakableState::Dislodged;
            return PropEvent::Dislodged { effect: def.anchored.as_ref().and_then(|a| a.dislodge_effect.clone()), coins: def.anchored.as_ref().and_then(|a| a.coins_released) };
        }
        if self.hitpoints <= 0.0 {
            self.state = BreakableState::Dead;
            self.lifetime_remaining = def.lifetime_seconds.filter(|v| v.is_finite() && *v >= 0.0);
            let event = PropEvent::Died { effect: def.death_effect.clone(), explosion: def.death_explosion.clone() };
            if def.flags.disappears_on_death() { self.state = BreakableState::Hidden; return PropEvent::Hidden; }
            return event;
        }
        PropEvent::None
    }

    fn can_dislodge(&self, def: &LevelObjectDef, source: DamageSource) -> bool {
        let Some(anchor) = &def.anchored else { return false };
        anchor.dislodged_by.accepts(source) || (anchor.dislodge_on_death && self.hitpoints <= 0.0)
    }

    pub fn tick(&mut self, dt: f32) -> PropEvent {
        let Some(left) = &mut self.lifetime_remaining else { return PropEvent::None };
        *left = (*left - dt.max(0.0)).max(0.0);
        if *left == 0.0 { self.state = BreakableState::Expired; self.lifetime_remaining = None; PropEvent::Expired } else { PropEvent::None }
    }

    pub fn is_collidable(&self, def: &LevelObjectDef) -> bool {
        !matches!(self.state, BreakableState::Hidden | BreakableState::Expired) && !def.flags.ignore_human_collision()
    }

    pub fn is_rendered(&self) -> bool { !matches!(self.state, BreakableState::Hidden | BreakableState::Expired) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tables::{AnchorDef, DamageMask, ObjectFlags};

    fn def() -> LevelObjectDef {
        LevelObjectDef { hitpoints: Some(10.0), damaged_by: DamageMask { all: true, ..Default::default() }, anchored: Some(AnchorDef { dislodge_on_death: true, dislodge_hitpoints: Some(5.0), dislodged_by: DamageMask { all: true, ..Default::default() }, ..Default::default() }), flags: ObjectFlags::default(), ..Default::default() }
    }

    #[test]
    fn dislodges_then_dies() {
        let d = def(); let mut r = BreakableRuntime::from_definition(&d);
        assert!(matches!(r.apply_damage(&d, DamageSource::Bullet, 5.0), PropEvent::Dislodged { .. }));
        assert!(matches!(r.apply_damage(&d, DamageSource::Bullet, 5.0), PropEvent::Died { .. }));
    }
}

