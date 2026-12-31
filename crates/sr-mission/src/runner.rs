// SPDX-License-Identifier: Apache-2.0
//! Runtime lifecycle and the boundary used by `sr-script` natives.

use crate::db::MissionDb;
use crate::error::MissionError;
use crate::model::*;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum ScriptArgument { Text(String), Integer(i32), Float(f32), Bool(bool) }

#[derive(Clone, Debug)]
pub struct MissionStartContext<'a> { pub definition: &'a MissionDefinition }

#[derive(Clone, Debug)]
pub struct MissionEndContext<'a> {
    pub definition: &'a MissionDefinition,
    pub success: bool,
    pub failure_help: Option<&'a str>,
    pub reward: Reward,
}

/// Adapter for the Lua host, world/object system, and HUD. All methods have a
/// no-op default so a caller can implement only the parts it owns. The first
/// story mission uses every method marked in the README's native coverage
/// report; lifecycle/resource methods are explicit to keep ownership cleanup
/// deterministic.
pub trait MissionHooks {
    fn load_script(&mut self, _definition: &MissionDefinition) {}
    fn load_cts(&mut self, _definition: &MissionDefinition) {}
    fn call_script(&mut self, _function: &str, _args: &[ScriptArgument]) {}
    fn mission_start(&mut self, _context: &MissionStartContext<'_>) {}
    fn mission_end(&mut self, _context: &MissionEndContext<'_>) {}
    fn objective_text(&mut self, _state: &ObjectiveState) {}
    fn objective_help(&mut self, _request: &HelpRequest) {}
    fn objective_clear(&mut self) {}
    fn waypoint_add(&mut self, _name: &str) {}
    fn waypoint_remove(&mut self, _name: Option<&str>) {}
    fn marker_add(&mut self, _marker: &OwnedMarker) {}
    fn marker_remove(&mut self, _marker: &OwnedMarker) {}
    fn callback_register(&mut self, _callback: &CallbackRegistration) {}
    fn callback_unregister(&mut self, _callback: &CallbackRegistration) {}
    fn trigger_enable(&mut self, _name: &str) {}
    fn trigger_disable(&mut self, _name: &str) {}
    fn teleport(&mut self, _character: &str, _navpoint: &str) {}
    fn cutscene_play(&mut self, _name: &str, _group: Option<&str>) {}
    fn create_group(&mut self, _name: &str, _blocking: bool) {}
    fn destroy_group(&mut self, _name: &str) {}
    fn release_to_world(&mut self, _name: &str) {}
    fn apply_reward(&mut self, _reward: &Reward) {}
    fn apply_activity_reward(&mut self, _activity: &ActivityDefinition, _level: &ActivityLevel) {}
    fn activity_start(&mut self, _activity: &ActivityDefinition, _level: &ActivityLevel) {}
    fn activity_end(&mut self, _activity: &ActivityDefinition, _state: ActivityState) {}
    fn stronghold_start(&mut self, _definition: &StrongholdDefinition) {}
    fn stronghold_success(&mut self, _definition: &StrongholdDefinition) {}
    fn stronghold_failure(&mut self, _definition: &StrongholdDefinition, _help: Option<&str>) {}
    fn stronghold_reset(&mut self, _definition: &StrongholdDefinition) {}
}

impl MissionHooks for () {}

pub struct MissionRunner<'a, H: MissionHooks> {
    db: &'a MissionDb,
    hooks: H,
    progress: Progress,
    active: Option<MissionSnapshot>,
    active_activity: Option<ActiveActivity>,
    activity_progress: HashMap<String, ActivityProgress>,
    last_finished: Option<MissionSnapshot>,
    enabled_triggers: Vec<String>,
}

impl<'a, H: MissionHooks> MissionRunner<'a, H> {
    pub fn new(db: &'a MissionDb, hooks: H, progress: Progress) -> Self {
        Self { db, hooks, progress, active: None, active_activity: None, activity_progress: HashMap::new(), last_finished: None, enabled_triggers: Vec::new() }
    }
    pub fn db(&self) -> &'a MissionDb { self.db }
    pub fn hooks(&self) -> &H { &self.hooks }
    pub fn hooks_mut(&mut self) -> &mut H { &mut self.hooks }
    pub fn progress(&self) -> &Progress { &self.progress }
    pub fn progress_mut(&mut self) -> &mut Progress { &mut self.progress }
    pub fn active(&self) -> Option<&MissionSnapshot> { self.active.as_ref() }
    pub fn active_activity(&self) -> Option<&ActiveActivity> { self.active_activity.as_ref() }
    pub fn last_finished(&self) -> Option<&MissionSnapshot> { self.last_finished.as_ref() }
    pub fn available(&self) -> Vec<MissionId> { self.db.available(&self.progress) }
    pub fn save_decision(&self, point: Option<&SavePoint>) -> SaveDecision {
        if self.active.is_some() { return SaveDecision::ActiveMission; }
        if self.active_activity.is_some() { return SaveDecision::ActiveActivity; }
        if point.is_some_and(|x| !x.unlocked) { return SaveDecision::LockedSavePoint; }
        SaveDecision::Allowed
    }

    pub fn unlock(&mut self, id: &str) -> Result<(), MissionError> {
        self.require_mission(id)?;
        Progress::insert_ci(&mut self.progress.unlocked, id);
        Progress::remove_ci(&mut self.progress.failed, id);
        Ok(())
    }
    pub fn mission_unlock(&mut self, id: &str) -> Result<(), MissionError> { self.unlock(id) }
    pub fn is_unlocked(&self, id: &str) -> bool { Progress::contains_ci(&self.progress.unlocked, id) }
    pub fn is_complete(&self, id: &str) -> bool { Progress::contains_ci(&self.progress.completed, id) }
    pub fn is_active(&self, id: Option<&str>) -> bool { self.active.as_ref().is_some_and(|a| id.map_or(true, |x| a.id.eq_ignore_ascii_case(x))) }

    pub fn start(&mut self, id: &str) -> Result<(), MissionError> {
        if self.active.is_some() || self.active_activity.is_some() { return Err(MissionError::Busy); }
        let definition = self.require_mission(id)?.clone();
        if !self.db.available(&self.progress).iter().any(|x| x.eq_ignore_ascii_case(id)) { return Err(MissionError::NotAvailable(id.to_owned())); }
        let snapshot = MissionSnapshot { id: definition.id.clone(), state: MissionState::Active, script_file: definition.script_file.clone(), cts_file: definition.cts_file.clone(), ..Default::default() };
        self.active = Some(snapshot);
        self.hooks.load_script(&definition);
        self.hooks.load_cts(&definition);
        self.hooks.mission_start(&MissionStartContext { definition: &definition });
        self.hooks.call_script(&definition.start_fn, &[]);
        Ok(())
    }

    /// Start a marker-triggered mission after checking the registered
    /// start-navpoint. Triggerless entries intentionally bypass this method.
    pub fn start_from_trigger(&mut self, navpoint: &str) -> Result<MissionId, MissionError> {
        let id = self.available().into_iter().find(|id| self.db.mission(id).and_then(|m| m.start_navpoint.as_deref()).is_some_and(|x| x.eq_ignore_ascii_case(navpoint)))
            .ok_or_else(|| MissionError::NotAvailable(navpoint.to_owned()))?;
        self.start(&id)?;
        Ok(id)
    }

    pub fn mission_end_success(&mut self, id: &str) -> Result<(), MissionError> { self.finish(id, true, None) }
    pub fn mission_end_failure(&mut self, id: &str, help: Option<&str>) -> Result<(), MissionError> { self.finish(id, false, help) }

    fn finish(&mut self, id: &str, success: bool, failure_help: Option<&str>) -> Result<(), MissionError> {
        let snapshot = self.active.take().ok_or_else(|| MissionError::NotActive(id.to_owned()))?;
        if !snapshot.id.eq_ignore_ascii_case(id) { self.active = Some(snapshot); return Err(MissionError::NotActive(id.to_owned())); }
        let definition = self.require_mission(id)?.clone();
        self.hooks.call_script(&definition.cleanup_fn, &[]);
        self.clear_owned(&snapshot);
        let reward = if success { Reward { cash: definition.cash_reward, respect: definition.respect_reward, props: if definition.reward_semantics == RewardSemantics::Props { definition.respect_reward } else { 0 }, gang: None } } else { Reward::default() };
        if success && !self.reward_applied(&definition.id) {
            self.progress.cash = self.progress.cash.saturating_add(i64::from(reward.cash));
            self.progress.respect = self.progress.respect.saturating_add(reward.respect);
            self.progress.props = self.progress.props.saturating_add(reward.props);
            self.progress.rewards.push(RewardLedgerEntry { id: definition.id.clone(), cash: reward.cash, respect: reward.respect, props: reward.props });
            self.hooks.apply_reward(&reward);
            Progress::insert_ci(&mut self.progress.completed, &definition.id);
            Progress::remove_ci(&mut self.progress.unlocked, &definition.id);
            Progress::remove_ci(&mut self.progress.failed, &definition.id);
        } else if !success { Progress::insert_ci(&mut self.progress.failed, &definition.id); }
        if success { if let Some(function) = &definition.success_fn { self.hooks.call_script(function, &[]); } }
        let mut finished = snapshot;
        finished.state = if success { MissionState::Completed } else { MissionState::Failed };
        finished.failure_help = failure_help.map(ToOwned::to_owned);
        self.hooks.mission_end(&MissionEndContext { definition: &definition, success, failure_help, reward });
        self.last_finished = Some(finished);
        Ok(())
    }

    fn clear_owned(&mut self, snapshot: &MissionSnapshot) {
        self.hooks.objective_clear();
        if snapshot.waypoint.is_some() { self.hooks.waypoint_remove(snapshot.waypoint.as_deref()); }
        for callback in snapshot.callbacks.iter().rev() { self.hooks.callback_unregister(callback); }
        for marker in snapshot.markers.iter().rev() { self.hooks.marker_remove(marker); }
        for group in snapshot.groups.iter().rev() { self.hooks.release_to_world(group); }
    }

    fn reward_applied(&self, id: &str) -> bool { self.progress.rewards.iter().any(|x| x.id.eq_ignore_ascii_case(id)) }
    fn require_mission(&self, id: &str) -> Result<&MissionDefinition, MissionError> { self.db.mission(id).ok_or_else(|| MissionError::UnknownMission(id.to_owned())) }
    fn active_mut(&mut self) -> Result<&mut MissionSnapshot, MissionError> { self.active.as_mut().ok_or_else(|| MissionError::NotActive(String::new())) }

    pub fn objective_text(&mut self, key: &str, values: [ObjectiveValue; 2]) -> Result<(), MissionError> {
        let state = {
            let active = self.active_mut()?;
            for previous in &mut active.objectives { previous.active = false; }
            let state = ObjectiveState { key: key.to_owned(), values, active: true, completed: false, displayed_at: active.start_time };
            active.objectives.push(state.clone());
            state
        };
        self.hooks.objective_text(&state);
        Ok(())
    }
    pub fn objective_text_strings(&mut self, key: &str, values: [String; 2]) -> Result<(), MissionError> { self.objective_text(key, [ObjectiveValue::Text(values[0].clone()), ObjectiveValue::Text(values[1].clone())]) }
    pub fn objective_clear(&mut self) -> Result<(), MissionError> { self.active_mut()?.objectives.iter_mut().for_each(|x| x.active = false); self.hooks.objective_clear(); Ok(()) }
    pub fn mission_help(&mut self, key: &str, nag: bool, values: [ObjectiveValue; 2]) -> Result<(), MissionError> {
        let request = HelpRequest { key: key.to_owned(), nag, values, entry: self.db.help(key).cloned() };
        self.active_mut()?.help.push(request.clone());
        self.hooks.objective_help(&request);
        Ok(())
    }
    pub fn waypoint_add(&mut self, name: &str) -> Result<(), MissionError> { self.active_mut()?.waypoint = Some(name.to_owned()); self.hooks.waypoint_add(name); Ok(()) }
    pub fn waypoint_remove(&mut self, name: Option<&str>) -> Result<(), MissionError> { if let Some(a)=&mut self.active { if name.is_none() || a.waypoint.as_deref()==name { a.waypoint=None; } } self.hooks.waypoint_remove(name); Ok(()) }

    pub fn marker_add(&mut self, kind: MarkerKind, name: &str, minimap_icon: Option<&str>, ingame_icon: Option<&str>) -> Result<(), MissionError> {
        let marker = OwnedMarker { kind, name: name.to_owned(), minimap_icon: minimap_icon.map(ToOwned::to_owned), ingame_icon: ingame_icon.map(ToOwned::to_owned) };
        self.active_mut()?.markers.push(marker.clone());
        self.hooks.marker_add(&marker);
        Ok(())
    }
    pub fn marker_remove(&mut self, kind: MarkerKind, name: &str) -> Result<(), MissionError> {
        if let Some(a)=&mut self.active { a.markers.retain(|m| !(m.kind==kind && m.name.eq_ignore_ascii_case(name))); }
        let marker = OwnedMarker { kind, name: name.to_owned(), ..Default::default() };
        self.hooks.marker_remove(&marker); Ok(())
    }

    pub fn register_callback(&mut self, event: CallbackEvent, function: &str, object: &str) -> Result<(), MissionError> {
        if function.is_empty() { return self.unregister_callback(event, object); }
        let callback = CallbackRegistration { event, function: function.to_owned(), object: object.to_owned(), enabled: true };
        let replaced = {
            let active = self.active_mut()?;
            let (keep, removed): (Vec<_>, Vec<_>) = active.callbacks.drain(..).partition(|x| !(x.event == event && x.object.eq_ignore_ascii_case(object)));
            active.callbacks = keep;
            active.callbacks.push(callback.clone());
            removed
        };
        for old in &replaced { self.hooks.callback_unregister(old); }
        self.hooks.callback_register(&callback);
        Ok(())
    }
    pub fn unregister_callback(&mut self, event: CallbackEvent, object: &str) -> Result<(), MissionError> {
        let removed = if let Some(a)=&mut self.active { let (keep, removed): (Vec<_>,Vec<_>) = a.callbacks.drain(..).partition(|x| !(x.event==event && x.object.eq_ignore_ascii_case(object))); a.callbacks=keep; removed } else { Vec::new() };
        for callback in &removed { self.hooks.callback_unregister(callback); }
        Ok(())
    }
    pub fn dispatch_callback(&self, event: CallbackEvent, object: &str) -> Option<String> { self.active.as_ref()?.callbacks.iter().find(|x| x.event==event && x.enabled && x.object.eq_ignore_ascii_case(object)).map(|x| x.function.clone()) }
    pub fn set_callback_enabled(&mut self, event: CallbackEvent, object: &str, enabled: bool) { if let Some(a)=&mut self.active { for x in &mut a.callbacks { if x.event==event && x.object.eq_ignore_ascii_case(object) { x.enabled=enabled; } } } }

    pub fn trigger_enable(&mut self, name: &str) { if !self.enabled_triggers.iter().any(|x| x.eq_ignore_ascii_case(name)) { self.enabled_triggers.push(name.to_owned()); } self.hooks.trigger_enable(name); }
    pub fn trigger_disable(&mut self, name: &str) { self.enabled_triggers.retain(|x| !x.eq_ignore_ascii_case(name)); self.hooks.trigger_disable(name); }
    pub fn is_trigger_enabled(&self, name: &str) -> bool { self.enabled_triggers.iter().any(|x| x.eq_ignore_ascii_case(name)) }
    pub fn teleport(&mut self, character: &str, navpoint: &str) -> Result<(), MissionError> { self.active_mut()?; self.hooks.teleport(character, navpoint); Ok(()) }
    pub fn cutscene_play(&mut self, name: &str, group: Option<&str>) -> Result<(), MissionError> { self.active_mut()?; self.hooks.cutscene_play(name, group); Ok(()) }
    pub fn create_group(&mut self, name: &str, blocking: bool) -> Result<(), MissionError> { self.active_mut()?.groups.push(name.to_owned()); self.hooks.create_group(name, blocking); Ok(()) }
    pub fn destroy_group(&mut self, name: &str) -> Result<(), MissionError> { if let Some(a)=&mut self.active { a.groups.retain(|x| !x.eq_ignore_ascii_case(name)); } self.hooks.destroy_group(name); Ok(()) }
    pub fn release_to_world(&mut self, name: &str) -> Result<(), MissionError> { if let Some(a)=&mut self.active { a.groups.retain(|x| !x.eq_ignore_ascii_case(name)); } self.hooks.release_to_world(name); Ok(()) }
    pub fn set_mission_author(&mut self, author: &str) -> Result<(), MissionError> { self.active_mut()?; self.hooks.call_script("__mission_author", &[ScriptArgument::Text(author.to_owned())]); Ok(()) }

    pub fn stronghold_available(&self, id: &str) -> Result<bool, MissionError> {
        let definition = self.db.stronghold(id).ok_or_else(|| MissionError::UnknownMission(id.to_owned()))?;
        Ok(self.progress.props >= definition.required_props && !Progress::contains_ci(&self.progress.completed, id))
    }
    pub fn stronghold_start(&mut self, id: &str) -> Result<(), MissionError> {
        if self.active.is_some() || self.active_activity.is_some() { return Err(MissionError::Busy); }
        let definition = self.db.stronghold(id).ok_or_else(|| MissionError::UnknownMission(id.to_owned()))?.clone();
        if !self.stronghold_available(id)? { return Err(MissionError::NotAvailable(id.to_owned())); }
        self.hooks.stronghold_start(&definition);
        Ok(())
    }
    pub fn stronghold_success(&mut self, id: &str) -> Result<(), MissionError> {
        let definition = self.db.stronghold(id).ok_or_else(|| MissionError::UnknownMission(id.to_owned()))?.clone();
        if !Progress::contains_ci(&self.progress.completed, id) {
            self.progress.props = self.progress.props.saturating_add(definition.props_reward);
            self.progress.cash = self.progress.cash.saturating_add(i64::from(definition.cash_reward));
            self.progress.respect = self.progress.respect.saturating_add(definition.respect_reward);
            self.progress.rewards.push(RewardLedgerEntry { id: id.to_owned(), cash: definition.cash_reward, respect: definition.respect_reward, props: definition.props_reward });
            Progress::insert_ci(&mut self.progress.completed, id);
        }
        self.hooks.stronghold_success(&definition);
        Ok(())
    }
    pub fn stronghold_failure(&mut self, id: &str, help: Option<&str>) -> Result<(), MissionError> {
        let definition = self.db.stronghold(id).ok_or_else(|| MissionError::UnknownMission(id.to_owned()))?.clone();
        self.hooks.stronghold_failure(&definition, help);
        Ok(())
    }
    pub fn stronghold_reset(&mut self, id: &str) -> Result<(), MissionError> {
        let definition = self.db.stronghold(id).ok_or_else(|| MissionError::UnknownMission(id.to_owned()))?.clone();
        self.hooks.stronghold_reset(&definition);
        Ok(())
    }

    pub fn tick(&mut self, dt: f32) { if let Some(a)=&mut self.active { a.start_time += dt; for x in &mut a.objectives { if x.active { x.displayed_at += dt; } } } if let Some(a)=&mut self.active_activity { a.elapsed += dt; } }

    pub fn start_activity(&mut self, id: &str, level: usize) -> Result<(), MissionError> {
        if self.active.is_some() || self.active_activity.is_some() { return Err(MissionError::Busy); }
        let activity = self.db.activity(id).ok_or_else(|| MissionError::UnknownActivity(id.to_owned()))?.clone();
        let level_def = activity.levels.get(level).ok_or_else(|| MissionError::ActivityNotAvailable(format!("{id} level {level}")))?.clone();
        self.active_activity = Some(ActiveActivity { id: activity.id.clone(), activity_type: activity.activity_type.clone(), level, state: ActivityState::Active, ..Default::default() });
        self.hooks.activity_start(&activity, &level_def);
        Ok(())
    }
    pub fn activity_start(&mut self, id: &str, level: usize) -> Result<(), MissionError> { self.start_activity(id, level) }
    pub fn activity_cancel(&mut self) -> Result<(), MissionError> { let Some(active)=self.active_activity.take() else { return Err(MissionError::ActivityNotActive(String::new())); }; if let Some(activity)=self.db.activity(&active.id) { self.hooks.activity_end(activity, ActivityState::Cancelled); } Ok(()) }
    pub fn activity_complete(&mut self, score: i32) -> Result<(), MissionError> {
        let Some(mut active)=self.active_activity.take() else { return Err(MissionError::ActivityNotActive(String::new())); };
        active.score=score; active.state=ActivityState::Completed;
        let activity=self.db.activity(&active.id).ok_or_else(|| MissionError::UnknownActivity(active.id.clone()))?.clone();
        let level=activity.levels.get(active.level).ok_or_else(|| MissionError::ActivityNotAvailable(active.id.clone()))?.clone();
        {
            let p=self.activity_progress.entry(active.id.clone()).or_default();
            p.completed_levels.insert(level.id.clone());
            p.cash_earned += i64::from(level.cash_award);
            p.props_earned += level.props_award;
            p.best_level.entry(activity.id.clone()).and_modify(|x| *x=(*x).max((active.level+1) as u8)).or_insert((active.level+1) as u8);
        }
        self.hooks.apply_activity_reward(&activity, &level); self.hooks.activity_end(&activity, ActivityState::Completed); Ok(())
    }
    pub fn activity_progress(&self, id: &str) -> Option<&ActivityProgress> {
        for (key, value) in &self.activity_progress { if key.eq_ignore_ascii_case(id) { return Some(value); } }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)] struct Recorder { events: Vec<String>, rewards: i32 }
    impl MissionHooks for Recorder {
        fn load_script(&mut self, d: &MissionDefinition) { self.events.push(format!("load:{}", d.script_file)); }
        fn call_script(&mut self, f: &str, _: &[ScriptArgument]) { self.events.push(format!("call:{f}")); }
        fn apply_reward(&mut self, r: &Reward) { self.rewards += r.cash; }
    }
    #[test]
    fn lifecycle_is_one_shot_and_calls_cleanup() {
        let db=MissionDb { missions: vec![MissionDefinition { id:"x".into(), start_fn:"x_start".into(), cleanup_fn:"x_cleanup".into(), success_fn:Some("x_success".into()), script_file:"x.lua".into(), ..Default::default() }], ..Default::default() };
        let mut p=Progress::default(); p.unlocked.insert("x".into());
        let mut r=MissionRunner::new(&db, Recorder::default(), p);
        r.start("x").unwrap(); r.objective_text("x_obj", [ObjectiveValue::Integer(1), ObjectiveValue::Empty]).unwrap(); r.mission_end_success("x").unwrap();
        assert!(r.is_complete("x")); assert!(r.active().is_none()); assert_eq!(r.hooks().rewards, 0);
        assert!(r.mission_end_success("x").is_err());
        assert!(r.hooks().events.iter().any(|x| x=="call:x_cleanup"));
    }
}
