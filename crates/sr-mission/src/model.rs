// SPDX-License-Identifier: Apache-2.0
//! Engine-owned mission data.  These are not claims about retail memory
//! offsets; retail registration is recovered from Lua calls and XTBL fields.

use std::collections::{HashMap, HashSet};

pub type MissionId = String;
pub type ActivityId = String;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MissionDefinition {
    pub id: MissionId,
    pub unlock_fn: String,
    pub cleanup_fn: String,
    pub start_fn: String,
    pub success_fn: Option<String>,
    pub start_navpoint: Option<String>,
    pub icon: Option<String>,
    pub cash_reward: i32,
    /// The Lua ABI calls this respect.  Stock story scripts use the same slot
    /// for their Props reward; the distinction is intentionally retained in
    /// [`Reward`] rather than silently collapsed by the runner.
    pub respect_reward: i32,
    pub respect_required: i32,
    pub optional_callbacks: [Option<String>; 2],
    pub triggerless: bool,
    pub script_file: String,
    pub cts_file: Option<String>,
    pub source_line: Option<u32>,
    pub reward_semantics: RewardSemantics,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RewardSemantics {
    #[default]
    RetailRespectSlot,
    Props,
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reward {
    pub cash: i32,
    pub respect: i32,
    pub props: i32,
    pub gang: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActivityDefinition {
    pub id: ActivityId,
    pub activity_type: String,
    pub data_table: String,
    pub start_location: Option<String>,
    pub end_location: Option<String>,
    pub warp_location: Option<String>,
    pub cutscene: Option<String>,
    pub display_name: Option<String>,
    pub max_cash: i32,
    pub max_props: i32,
    pub unlockable: Option<String>,
    pub unlockables: Vec<String>,
    pub levels: Vec<ActivityLevel>,
    /// Unknown activity-specific fields are kept as flattened path/value
    /// pairs. This covers the shipped Racing, Escort, Fraud, Hijacking,
    /// Pimping, Trafficking, Vandalism, and Derby schemas without guessing a
    /// single union layout for all of them.
    pub fields: Vec<ActivityField>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActivityField {
    pub path: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActivityLevel {
    pub id: String,
    pub display_name: Option<String>,
    pub cash_award: i32,
    pub props_award: i32,
    pub start_point: Option<String>,
    pub end_point: Option<String>,
    pub duration_seconds: Option<f32>,
    pub fields: Vec<ActivityField>,
    pub opponents: Vec<ActivityOpponent>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActivityOpponent {
    pub character: Option<String>,
    pub display_name: Option<String>,
    pub vehicle: Option<String>,
    pub skill: Option<i32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActivityTypeDefinition {
    pub name: String,
    pub unlockables: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActivityProgress {
    pub completed_levels: HashSet<String>,
    pub best_level: HashMap<String, u8>,
    pub cash_earned: i64,
    pub props_earned: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StrongholdDefinition {
    pub id: String,
    pub gang: Option<String>,
    pub required_props: i32,
    pub props_reward: i32,
    pub cash_reward: i32,
    pub respect_reward: i32,
    pub start_fn: Option<String>,
    pub success_fn: Option<String>,
    pub reset_fn: Option<String>,
    pub save_trigger: Option<String>,
    pub source_line: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PropsEntry {
    pub id: String,
    pub props: i32,
    pub category: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RespectLevel {
    pub minimum: i32,
    pub bonus: i32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MissionHelpEntry {
    pub group: String,
    pub key: String,
    pub display_text: Option<String>,
    pub duration_seconds: f32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MissionTextEntry {
    pub key: String,
    pub display_text: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MissionState {
    #[default]
    Locked,
    Available,
    Active,
    Completed,
    Failed,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// IDs are normalized to lowercase by the runner, but public sets remain
    /// ordinary HashSets so save/load code can serialize them directly.
    pub completed: HashSet<MissionId>,
    pub unlocked: HashSet<MissionId>,
    pub failed: HashSet<MissionId>,
    pub respect: i32,
    pub props: i32,
    pub cash: i64,
    pub rewards: Vec<RewardLedgerEntry>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RewardLedgerEntry {
    pub id: String,
    pub cash: i32,
    pub respect: i32,
    pub props: i32,
}

impl Progress {
    pub fn contains_ci(set: &HashSet<String>, id: &str) -> bool {
        set.iter().any(|x| x.eq_ignore_ascii_case(id))
    }
    pub fn insert_ci(set: &mut HashSet<String>, id: &str) {
        set.retain(|x| !x.eq_ignore_ascii_case(id));
        set.insert(id.to_string());
    }
    pub fn remove_ci(set: &mut HashSet<String>, id: &str) {
        set.retain(|x| !x.eq_ignore_ascii_case(id));
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ObjectiveValue {
    Text(String),
    Integer(i32),
    Float(f32),
    Bool(bool),
    Empty,
}

impl Default for ObjectiveValue {
    fn default() -> Self { Self::Empty }
}

impl ObjectiveValue {
    pub fn as_text(&self) -> String {
        match self {
            Self::Text(v) => v.clone(),
            Self::Integer(v) => v.to_string(),
            Self::Float(v) => v.to_string(),
            Self::Bool(v) => v.to_string(),
            Self::Empty => String::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObjectiveState {
    pub key: String,
    pub values: [ObjectiveValue; 2],
    pub active: bool,
    pub completed: bool,
    pub displayed_at: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HelpRequest {
    pub key: String,
    pub nag: bool,
    pub values: [ObjectiveValue; 2],
    pub entry: Option<MissionHelpEntry>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CallbackEvent {
    TriggerEnter,
    TriggerExit,
    Death,
    TakeDamage,
    Detection,
    Dismiss,
    DoorOpened,
    VehicleEnter,
    VehicleExit,
    VehicleDestroyed,
    MoverDestroyed,
    StrongholdTakeoverStart,
    StrongholdTakeoverSuccess,
    StrongholdReset,
}

impl CallbackEvent {
    pub const ALL: [Self; 14] = [
        Self::TriggerEnter, Self::TriggerExit, Self::Death, Self::TakeDamage,
        Self::Detection, Self::Dismiss, Self::DoorOpened, Self::VehicleEnter,
        Self::VehicleExit, Self::VehicleDestroyed, Self::MoverDestroyed,
        Self::StrongholdTakeoverStart, Self::StrongholdTakeoverSuccess,
        Self::StrongholdReset,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::TriggerEnter => "on_trigger",
            Self::TriggerExit => "on_trigger_exit",
            Self::Death => "on_death",
            Self::TakeDamage => "on_take_damage",
            Self::Detection => "on_detection",
            Self::Dismiss => "on_dismiss",
            Self::DoorOpened => "on_door_opened",
            Self::VehicleEnter => "on_vehicle_enter",
            Self::VehicleExit => "on_vehicle_exit",
            Self::VehicleDestroyed => "on_vehicle_destroyed",
            Self::MoverDestroyed => "on_mover_destroyed",
            Self::StrongholdTakeoverStart => "on_stronghold_takeover_start",
            Self::StrongholdTakeoverSuccess => "on_stronghold_takeover_success",
            Self::StrongholdReset => "on_stronghold_reset",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallbackRegistration {
    pub event: CallbackEvent,
    pub function: String,
    pub object: String,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MarkerKind { Navpoint, Npc, Vehicle, Trigger, Mover, Item }

impl Default for MarkerKind {
    fn default() -> Self { Self::Navpoint }
}

impl MarkerKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Navpoint => "navpoint",
            Self::Npc => "npc",
            Self::Vehicle => "vehicle",
            Self::Trigger => "trigger",
            Self::Mover => "mover",
            Self::Item => "item",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnedMarker {
    pub kind: MarkerKind,
    pub name: String,
    pub minimap_icon: Option<String>,
    pub ingame_icon: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MissionSnapshot {
    pub id: MissionId,
    pub state: MissionState,
    pub start_time: f32,
    pub script_file: String,
    pub cts_file: Option<String>,
    pub objectives: Vec<ObjectiveState>,
    pub help: Vec<HelpRequest>,
    pub waypoint: Option<String>,
    pub callbacks: Vec<CallbackRegistration>,
    pub markers: Vec<OwnedMarker>,
    pub groups: Vec<String>,
    pub failure_help: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActiveActivity {
    pub id: ActivityId,
    pub activity_type: String,
    pub level: usize,
    pub score: i32,
    pub elapsed: f32,
    pub state: ActivityState,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavePoint {
    pub id: String,
    pub navpoint: String,
    pub kind: SavePointKind,
    pub unlocked: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SavePointKind {
    #[default]
    Crib,
    SaintsRowChurch,
    CapturedStronghold,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveDecision {
    Allowed,
    ActiveMission,
    ActiveActivity,
    LockedSavePoint,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgressionSave {
    pub completed_missions: HashSet<String>,
    pub unlocked_missions: HashSet<String>,
    pub failed_missions: HashSet<String>,
    pub cash: i64,
    pub props: i32,
    pub total_respect: i32,
    pub unlocked_save_points: HashSet<String>,
    pub last_save_point_id: Option<String>,
}

impl From<&Progress> for ProgressionSave {
    fn from(p: &Progress) -> Self {
        Self { completed_missions: p.completed.clone(), unlocked_missions: p.unlocked.clone(), failed_missions: p.failed.clone(), cash: p.cash, props: p.props, total_respect: p.respect, ..Default::default() }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActivityState { #[default] Active, Completed, Failed, Cancelled }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissionOrActivity<'a> {
    Mission(&'a str),
    Activity(&'a str),
}

