// SPDX-License-Identifier: Apache-2.0
use crate::math::Transform;

/// An opaque action name from `mesh_mover_actions.xtbl`.  The stock table has
/// `start1`, `start2`, and `start3`; their meaning varies by mover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionId(pub String);

impl From<&str> for ActionId { fn from(value: &str) -> Self { Self(value.to_owned()) } }

#[derive(Clone, Debug, PartialEq)]
pub enum ActionState {
    AtStart,
    Playing { action: ActionId, elapsed: f32 },
    AtEnd,
    Stopped { action: ActionId, elapsed: f32 },
}

impl Default for ActionState { fn default() -> Self { Self::AtStart } }

#[derive(Clone, Debug, Default)]
pub struct DoorState {
    pub mover_index: usize,
    pub locked: bool,
    pub open: bool,
    pub action: Option<ActionId>,
}

/// Script-facing state holder for one mesh mover.  It does not fabricate a
/// keyframe curve: retail action keyframes are in the opaque mover/HKCM data.
/// Callers can provide a transform evaluator once that data is decoded.
#[derive(Clone, Debug)]
pub struct MoverController {
    pub mover_index: usize,
    pub transform: Transform,
    pub state: ActionState,
    pub door: Option<DoorState>,
    pub enabled: bool,
    pub action_duration: f32,
}

impl MoverController {
    pub fn new(mover_index: usize, transform: Transform) -> Self {
        Self { mover_index, transform, state: ActionState::AtStart, door: None, enabled: true, action_duration: 1.0 }
    }

    pub fn play_action(&mut self, action: impl Into<ActionId>) {
        self.state = ActionState::Playing { action: action.into(), elapsed: 0.0 };
    }

    pub fn stop_action(&mut self) {
        let state = std::mem::take(&mut self.state);
        self.state = match state {
            ActionState::Playing { action, elapsed } => ActionState::Stopped { action, elapsed },
            other => other,
        };
    }

    pub fn reset(&mut self) { self.state = ActionState::AtStart; }

    pub fn reset_to_action_start(&mut self, action: impl Into<ActionId>) {
        self.state = ActionState::Playing { action: action.into(), elapsed: 0.0 };
        self.state = match std::mem::take(&mut self.state) {
            ActionState::Playing { action, .. } => ActionState::Stopped { action, elapsed: 0.0 },
            other => other,
        };
    }

    pub fn reset_to_action_end(&mut self, action: impl Into<ActionId>) {
        let action = action.into();
        self.state = ActionState::Stopped { action, elapsed: self.action_duration.max(0.0) };
    }

    pub fn action_is_done(&self) -> bool {
        match self.state { ActionState::Playing { elapsed, .. } => elapsed >= self.action_duration.max(0.0), ActionState::AtEnd | ActionState::Stopped { .. } => true, ActionState::AtStart => false }
    }

    pub fn tick(&mut self, dt: f32) -> bool {
        let ActionState::Playing { action, elapsed } = &mut self.state else { return false };
        *elapsed = (*elapsed + dt.max(0.0)).min(self.action_duration.max(0.0));
        if *elapsed >= self.action_duration.max(0.0) {
            let action = action.clone();
            self.state = ActionState::AtEnd;
            if let Some(door) = &mut self.door { door.open = true; door.action = Some(action); }
            true
        } else { false }
    }

    pub fn door_lock(&mut self, locked: bool) {
        if self.door.is_none() { self.door = Some(DoorState { mover_index: self.mover_index, ..Default::default() }); }
        if let Some(door) = &mut self.door { door.locked = locked; }
    }

    pub fn door_open(&mut self, action: impl Into<ActionId>) -> bool {
        if self.door.as_ref().is_some_and(|d| d.locked) { return false; }
        self.play_action(action);
        if let Some(door) = &mut self.door { door.open = true; }
        true
    }

    pub fn door_close(&mut self, action: impl Into<ActionId>) -> bool {
        if self.door.as_ref().is_some_and(|d| d.locked) { return false; }
        self.play_action(action);
        if let Some(door) = &mut self.door { door.open = false; }
        true
    }
}

