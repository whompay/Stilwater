// SPDX-License-Identifier: Apache-2.0
//! Thin names-and-arguments adapter for the native names used by `ug_lib.lua`.
//! It contains no Lua types, so `sr-script` can translate mlua values at its
//! boundary and keep all mission state in [`MissionRunner`].

use crate::{CallbackEvent, MarkerKind, MissionError, MissionRunner, MissionHooks, ObjectiveValue};

pub struct MissionNativeBridge<'runner, 'db, H: MissionHooks> {
    runner: &'runner mut MissionRunner<'db, H>,
}

impl<'runner, 'db, H: MissionHooks> MissionNativeBridge<'runner, 'db, H> {
    pub fn new(runner: &'runner mut MissionRunner<'db, H>) -> Self { Self { runner } }
    pub fn runner(&mut self) -> &mut MissionRunner<'db, H> { self.runner }

    pub fn mission_start(&mut self, id: &str) -> Result<(), MissionError> { self.runner.start(id) }
    pub fn mission_start_from_trigger(&mut self, navpoint: &str) -> Result<String, MissionError> { self.runner.start_from_trigger(navpoint) }
    pub fn mission_end_success(&mut self, id: &str) -> Result<(), MissionError> { self.runner.mission_end_success(id) }
    pub fn mission_end_failure(&mut self, id: &str, help: Option<&str>) -> Result<(), MissionError> { self.runner.mission_end_failure(id, help) }
    pub fn mission_unlock(&mut self, id: &str) -> Result<(), MissionError> { self.runner.mission_unlock(id) }
    pub fn is_mission_unlocked(&self, id: &str) -> bool { self.runner.is_unlocked(id) }
    pub fn is_mission_complete(&self, id: &str) -> bool { self.runner.is_complete(id) }
    pub fn is_mission_active(&self, id: Option<&str>) -> bool { self.runner.is_active(id) }

    /// Implements `objective_text_do(tag, value_1, value_2)`. The Lua wrapper
    /// passes empty strings for omitted optional parameters.
    pub fn objective_text_do(&mut self, key: &str, first: Option<&str>, second: Option<&str>) -> Result<(), MissionError> {
        self.runner.objective_text(key, [value(first), value(second)])
    }
    pub fn objective_text_clear(&mut self) -> Result<(), MissionError> { self.runner.objective_clear() }
    pub fn mission_help_table_do(&mut self, key: &str, nag: bool, first: Option<&str>, second: Option<&str>) -> Result<(), MissionError> {
        self.runner.mission_help(key, nag, [value(first), value(second)])
    }

    pub fn waypoint_add(&mut self, name: &str) -> Result<(), MissionError> { self.runner.waypoint_add(name) }
    pub fn waypoint_remove(&mut self, name: Option<&str>) -> Result<(), MissionError> { self.runner.waypoint_remove(name) }
    pub fn trigger_enable(&mut self, name: &str) { self.runner.trigger_enable(name) }
    pub fn trigger_disable(&mut self, name: &str) { self.runner.trigger_disable(name) }

    pub fn on_trigger(&mut self, function: &str, object: &str) -> Result<(), MissionError> { self.runner.register_callback(CallbackEvent::TriggerEnter, function, object) }
    pub fn on_trigger_exit(&mut self, function: &str, object: &str) -> Result<(), MissionError> { self.runner.register_callback(CallbackEvent::TriggerExit, function, object) }
    pub fn on_death(&mut self, function: &str, object: &str) -> Result<(), MissionError> { self.runner.register_callback(CallbackEvent::Death, function, object) }
    pub fn on_take_damage(&mut self, function: &str, object: &str) -> Result<(), MissionError> { self.runner.register_callback(CallbackEvent::TakeDamage, function, object) }
    pub fn on_detection(&mut self, function: &str, object: &str) -> Result<(), MissionError> { self.runner.register_callback(CallbackEvent::Detection, function, object) }
    pub fn on_dismiss(&mut self, function: &str, object: &str) -> Result<(), MissionError> { self.runner.register_callback(CallbackEvent::Dismiss, function, object) }
    pub fn on_door_opened(&mut self, function: &str, object: &str) -> Result<(), MissionError> { self.runner.register_callback(CallbackEvent::DoorOpened, function, object) }
    pub fn on_vehicle_enter(&mut self, function: &str, object: &str) -> Result<(), MissionError> { self.runner.register_callback(CallbackEvent::VehicleEnter, function, object) }
    pub fn on_vehicle_exit(&mut self, function: &str, object: &str) -> Result<(), MissionError> { self.runner.register_callback(CallbackEvent::VehicleExit, function, object) }
    pub fn on_vehicle_destroyed(&mut self, function: &str, object: &str) -> Result<(), MissionError> { self.runner.register_callback(CallbackEvent::VehicleDestroyed, function, object) }
    pub fn on_mover_destroyed(&mut self, function: &str, object: &str) -> Result<(), MissionError> { self.runner.register_callback(CallbackEvent::MoverDestroyed, function, object) }
    pub fn callback_for_event(&self, event: CallbackEvent, object: &str) -> Option<String> { self.runner.dispatch_callback(event, object) }

    pub fn marker_navpoint_add(&mut self, name: &str, minimap: &str, ingame: Option<&str>) -> Result<(), MissionError> { self.runner.marker_add(MarkerKind::Navpoint, name, non_empty(minimap), ingame) }
    pub fn marker_navpoint_remove(&mut self, name: &str) -> Result<(), MissionError> { self.runner.marker_remove(MarkerKind::Navpoint, name) }
    pub fn marker_npc_add(&mut self, name: &str, minimap: &str, ingame: Option<&str>) -> Result<(), MissionError> { self.runner.marker_add(MarkerKind::Npc, name, non_empty(minimap), ingame) }
    pub fn marker_npc_remove(&mut self, name: &str) -> Result<(), MissionError> { self.runner.marker_remove(MarkerKind::Npc, name) }
    pub fn marker_vehicle_add(&mut self, name: &str, minimap: &str, ingame: Option<&str>) -> Result<(), MissionError> { self.runner.marker_add(MarkerKind::Vehicle, name, non_empty(minimap), ingame) }
    pub fn marker_vehicle_remove(&mut self, name: &str) -> Result<(), MissionError> { self.runner.marker_remove(MarkerKind::Vehicle, name) }
    pub fn marker_trigger_add(&mut self, name: &str, minimap: &str, ingame: Option<&str>) -> Result<(), MissionError> { self.runner.marker_add(MarkerKind::Trigger, name, non_empty(minimap), ingame) }
    pub fn marker_trigger_remove(&mut self, name: &str) -> Result<(), MissionError> { self.runner.marker_remove(MarkerKind::Trigger, name) }

    pub fn teleport(&mut self, character: &str, navpoint: &str) -> Result<(), MissionError> { self.runner.teleport(character, navpoint) }
    pub fn cutscene_play(&mut self, name: &str, group: Option<&str>) -> Result<(), MissionError> { self.runner.cutscene_play(name, group) }
    pub fn group_create(&mut self, name: &str, blocking: bool) -> Result<(), MissionError> { self.runner.create_group(name, blocking) }
    pub fn group_destroy(&mut self, name: &str) -> Result<(), MissionError> { self.runner.destroy_group(name) }
    pub fn release_to_world(&mut self, name: &str) -> Result<(), MissionError> { self.runner.release_to_world(name) }
    pub fn tick(&mut self, dt: f32) { self.runner.tick(dt) }

    pub fn activity_start(&mut self, id: &str, level: usize) -> Result<(), MissionError> { self.runner.start_activity(id, level) }
    pub fn activity_cancel(&mut self) -> Result<(), MissionError> { self.runner.activity_cancel() }
    pub fn activity_complete(&mut self, score: i32) -> Result<(), MissionError> { self.runner.activity_complete(score) }
}

fn value(input: Option<&str>) -> ObjectiveValue { input.filter(|x| !x.is_empty()).map(|x| ObjectiveValue::Text(x.to_owned())).unwrap_or(ObjectiveValue::Empty) }
fn non_empty(input: &str) -> Option<&str> { (!input.is_empty()).then_some(input) }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MissionDb, MissionDefinition, Progress};
    #[test]
    fn bridge_requires_active_mission_for_objectives() {
        let db = MissionDb { missions: vec![MissionDefinition { id: "x".into(), ..Default::default() }], ..Default::default() };
        let mut runner = MissionRunner::new(&db, (), Progress::default());
        let mut bridge = MissionNativeBridge::new(&mut runner);
        assert!(bridge.objective_text_do("x", None, None).is_err());
    }
}
