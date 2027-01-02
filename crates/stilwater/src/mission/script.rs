// SPDX-License-Identifier: Apache-2.0
//! Mission script runtime: runs a mission's original Lua (`ug_lib.lua`,
//! `mission_global.lua`, `<mission>.lua`) on an [`sr_script::ScriptHost`]
//! with the natives a story mission needs, backed by a small logical world
//! state. The exe (or a test) feeds it the player / NPC state each frame and
//! applies the [`Command`]s it emits; it never touches the renderer.
//!
//! Semantics (inferred from `ug_lib.lua` + `lc01.lua`; see
//! docs/agent_notes/lc01.md for the real call trace):
//! - `mission_add_do` (from `<mission>_init` in mission_global.lua) gives the
//!   start navpoint, start / cleanup / success functions and rewards.
//! - Triggers come from the `.cts`; `trigger_enable/disable` gate them,
//!   `on_trigger(fn, trig)` / `on_trigger_exit` run `fn` as a new thread when
//!   the player enters / leaves an enabled trigger (also when it is enabled
//!   while the player is already inside).
//! - `on_mover_destroyed(fn, mover)`: `fn` runs when the exe reports that mover
//!   destroyed.
//! - `create_group_do` spawns the `.cts` humans of the group; `patrol(fn, npc)`
//!   starts `fn(npc)` as a thread; `move_to_do` / `move_to_check_done` drive
//!   NPCs to navpoints; `attack_do` makes an NPC attack.
//! - `cutscene_play_do` starts a placeholder cutscene (title card) of
//!   [`CUTSCENE_SECONDS`] (skippable); the screen fades in when it ends.
//! - `mission_end_success` / player death end the mission: the cleanup (and
//!   success) functions run, the reward is granted once.

#[path = "nat178_script.rs"]
pub mod nat178_script; // mis178 NAT178: natives that were silent stubs
use super::defs::MissionDefs;
use glam::Vec3;
use mlua::{Lua, MultiValue, Value};
use sr_script::ScriptHost;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet}; // mission37: HashSet
use std::rc::Rc;

/// Placeholder cutscene length (seconds).
pub const CUTSCENE_SECONDS: f32 = 8.0;
/// Seconds a `mission_help_table` message stays on screen.
pub const HELP_SECONDS: f32 = 7.0;
/// An NPC is "at" a navpoint within this distance (metres, horizontal).
pub const ARRIVE_DIST: f32 = 1.5;
/// Fade in after a cutscene (seconds).
const POST_CUTSCENE_FADE: f32 = 1.0;

/// What the exe must do.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Spawn the `.cts` humans of a group.
    SpawnGroup(String),
    /// Remove a group's NPCs now.
    DestroyGroup(String),
    /// The script lets go of a group (NPCs stay as world NPCs).
    ReleaseGroup(String),
    TeleportPlayer { pos: Vec3, yaw: f32 },
    /// mission34: take the player out of his vehicle (character_remove_vehicle / vehicle_exit #PLAYER#).
    PlayerExitVehicle34,
    TeleportActor { actor: String, pos: Vec3, yaw: f32 },
    MoveTo { actor: String, target: Vec3, speed: f32, fire: bool },
    Attack { actor: String, target: String },
    /// Notoriety bounds for a team (script names, e.g. `los_carnales`).
    NotorietyMin { team: String, level: u8 },
    NotorietyMax { team: String, level: u8 },
    NotorietyReset { team: String },
    /// heli51: notoriety_set(team, decimal level) (retail lc08 defense ramp 2->5, vk09 chase). Opt-in HELI47.
    NotorietySet51 { team: String, value: f32 },
    Reward { cash: i64, respect: i64 },
    /// mission21: retail party_add / party_dismiss (tss01a Troy follows the player).
    PartyAdd(String),
    PartyDismiss(String),
    /// scene22: retail spawning_on / spawning_remove_all / spawning_peds / spawning_cars (None = unchanged).
    Spawning { peds: Option<bool>, cars: Option<bool> },
    /// mission36: the script protects this NPC (set_dont_attack_me_on_sight_flag / icon_green marker): an ally.
    Friendly36(String),
    /// vk154 CIV154: the script gives this NPC a weapon (inv_item_add(item, n, npc): vk05 Tanya's ak47).
    Arm154(String),
    /// mission37: retail turn_invulnerable(name, on): the NPC cannot be killed (vk05 Troy's ambush crew).
    Invuln37(String, bool),
    /// mis178 NAT178: see nat178_script.rs.
    Nat178(nat178_script::Cmd178),
}

#[cfg(test)]
mod play17_tests {
    use super::k;

    #[test]
    fn play17_native_keys_are_case_insensitive() {
        assert_eq!(k("Beretta"), "beretta");
        assert_eq!(k("Vice Kings"), "vice kings");
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Success,
    Failure(String),
}

/// `mission_add_do` arguments.
#[derive(Clone, Debug, Default)]
pub struct MissionInfo {
    pub name: String,
    pub unlock_fn: String,
    pub cleanup_fn: String,
    pub start_nav: String,
    pub start_fn: String,
    pub icon: String,
    pub cash: i64,
    pub respect: i64,
    pub success_fn: String,
}

#[derive(Clone, Debug, Default)]
pub struct ActorState {
    pub pos: Vec3,
    pub alive: bool,
    pub attacking: bool,
    pub released: bool,
    pub group: String,
}

#[derive(Clone, Debug, Default)]
struct TrigState {
    enabled: bool,
    inside: bool,
    just_enabled: bool,
    enter_cb: Option<String>,
    exit_cb: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Cutscene {
    pub name: String,
    pub t: f32,
    pub duration: f32,
}

#[derive(Default)]
struct St {
    defs: Rc<MissionDefs>,
    info: Option<MissionInfo>,
    player: Vec3,
    player_dead: bool,
    actors: HashMap<String, ActorState>,
    triggers: HashMap<String, TrigState>,
    mover_cbs: HashMap<String, String>,
    destroyed: BTreeSet<String>,
    pending_movers: Vec<String>,
    commands: Vec<Command>,
    /// comp110: retail unlockable_unlock(name) calls, in order (the end screen shows one UNLOCKED page each).
    unlocks110: Vec<String>,
    objective: Option<(String, Vec<String>)>,
    objective_from_help: bool, // front23: objective mirrors the latest mission_help_table line
    help: Option<(String, Vec<String>, f32)>,
    waypoint: Option<(i64, String)>,
    next_waypoint: i64,
    minimap: BTreeSet<String>,
    ingame: BTreeSet<String>,
    fade: f32,
    fade_target: f32,
    fade_rate: f32,
    cutscene: Option<Cutscene>,
    outcome: Option<Outcome>,
    /// Functions to start as threads after this tick.
    spawn_queue: Vec<(String, Vec<String>)>,
    /// s15-tss01_live: retail `on_death` callbacks, keyed by logical actor name.
    death_cbs: HashMap<String, String>,
    /// s15-tss01_live: retail `on_damage` callbacks. The exe can feed damage events through
    /// `report_damage`; player death remains handled by `tick`.
    damage_cbs: HashMap<String, String>,
    /// play16: `on_damage` health-fraction thresholds (retail 3rd arg), per actor.
    damage_thresh: HashMap<String, f32>,
    /// play16: `mission_start(name)` from a success function (tss01 -> tss01a).
    next_mission: Option<String>,
    npc_markers: BTreeSet<String>, // s15-tss01_live
    npc_icon126: HashMap<String, String>, // mission126 M3FIX126: minimap bitmap per marked NPC (map_act_kill ...)
    minimap_icon130: HashMap<String, String>, // play130 MAPICON130: retail minimap bitmap per navpoint (map_act_location ...)
    /// mission44: retail set_mission_item_callback(cb): the item (vk01 key) drops where the last mission NPC died;
    /// walking over it runs cb once. GUESSED: drop = position of the most recent mission NPC death, pick-up r 1.5 m.
    item44: Option<(String, Vec3)>,
    last_death44: Option<Vec3>,
    /// mission44: retail on_recruit / on_dismiss(cb, npc) (vk01 hos): recruiting a mission NPC (recruit key near it)
    /// adds it to the party and runs cb(name). Were nil auto-stubs (vk01 stalled after the warehouse door, job 4833).
    recruit_cbs44: HashMap<String, (String, String)>, // key -> (cb, actor name as the script spelled it)
    dismiss_cbs44: HashMap<String, String>,
    /// markers27: retail in-world effect name per marker (ingame_effect_add_* 2nd arg; "" = none).
    ingame_fx: HashMap<String, String>,
    npc_fx: HashMap<String, String>, // markers27: actor (lower case) -> effect
    hidden119: HashSet<String>, // play119 #52: character_hide'd actors (lower case)
    navmesh37: HashSet<String>, // mission37: vehicles whose current scripted drive is a navmesh (off-road) path
    invuln37: HashSet<String>, // mission37: turn_invulnerable actors / vehicles (lower case)
    trace: Vec<String>,
    debug: Vec<String>,
    // play17: state consumed by tss01a's inventory, store, vehicle and notoriety natives.
    inventory: BTreeSet<String>,
    strip140: bool, // play140 #199 STRIP140: inv_item_remove_all(#PLAYER#) ran (player weapons taken until the mission ends)
    /// mission34: hud_timer_set countdown (ms left, expiry callback, paused).
    timer34: Option<(f64, String, bool)>,
    /// mission34: on_collision callbacks (vehicle -> cb) and delayed callback spawns (seconds left, cb, args).
    collision_cbs34: HashMap<String, String>,
    delayed34: Vec<(f32, String, Vec<String>)>,
    party34: BTreeSet<String>, // mission34: party members (party_get_count / is_in_party)
    player_in_vehicle: bool,
    /// s21-mission_stalls: logical vehicle occupancy and destruction state.
    vehicle_occupants: HashMap<String, String>,
    /// mission53: npc_revive'd actors the exe must bring back to life (live actor list).
    revive53: Vec<String>,
    /// mission35: NPC seats: actor key -> (actor name, vehicle key, seat) from character_add_vehicle / vehicle_enter.
    seats35: HashMap<String, (String, String, usize)>,
    vehicle_destroyed: BTreeSet<String>,
    vehicle_enter_cbs: HashMap<String, String>,
    vehicle_exit_cbs: HashMap<String, String>,
    vehicle_destroy_cbs: HashMap<String, String>,
    notoriety: HashMap<String, u8>,
    /// mission21: the store menu is open (is_store_interface_open).
    store_open: bool,
    /// avs18: voice/sfx lines requested by audio_play*_do natives: (cue, character or "", type).
    voice_lines: Vec<(String, String, String)>,
    next_audio_handle: i64,
    /// mission33: live mission vehicles: engine positions fed by the exe, script vehicle_show/hide, marked vehicles.
    veh_pos: HashMap<String, Vec3>,
    /// mission47: actors whose distance to the player the script polls (get_dist_char_to_char) -> last poll time.
    dist_poll47: HashMap<String, std::time::Instant>,
    /// sr1mis76: live mission car hit points (current, max) fed by the exe; script max override (set_max_hit_points);
    /// cars whose hit points the script polls -> last poll time (wr01 truck_evade: below 96 % it pulls over).
    veh_hp76: HashMap<String, (f32, f32)>,
    veh_max76: HashMap<String, f32>,
    hp_poll76: HashMap<String, std::time::Instant>,
    /// sr1mis77: script set_max_hit_points / set_current_hit_points on live mission cars, applied by the exe (vehicles33).
    hp77: Vec<(String, Option<f32>, Option<f32>)>,
    /// hp108: cars whose get_*_hit_points answered the 1000 fallback (no damage tables yet): a following set_* is a multiple of
    /// that fallback -> queued as a negative scale of the live max (wr01 semi x1.5, carrier x10).
    hp_fb108: HashSet<String>,
    /// hp108: damage_indicator_on target car (wr01 semi, 0.96) for the test bot; None after damage_indicator_off.
    dmg_ind108: Option<String>,
    /// dmg118: retail damage_indicator_on_do(obj, min_percent, label) for the HUD misc bar; None after damage_indicator_off.
    dmg118: Option<(String, f32, String)>,
    /// sweep47 p4: pending teleport_vehicle (vehicle -> navpoint position, yaw) until the exe places the live car.
    tp47: HashMap<String, (Vec3, f32)>,
    /// sweep47 p5: distance_display_on target + warn distance (retail fails past it: wr03_monitor, vk07_check_dist).
    dist47: Option<(String, f32)>,
    /// vk154 TAIL154 (#284): retail distance_display_on state + the on_tailing_* callbacks, index = retail state
    /// (0 too close, 1 close, 2 good, 3 far, 4 too far).
    tail154: Option<Tail154>,
    tail_cbs154: [String; 5],
    /// sweep47 p3: character_add_vehicle("#PLAYER#", car, 0) - the exe must really seat the player in that car.
    seat47: Option<String>,
    /// mission47: the player rides a mission car as passenger / gunner (character_add_vehicle #PLAYER# seat >= 1: wr08,
    /// lc09, lc10 turret rides). No passenger mode in the exe yet: the script sees him in that seat, the bot stays by the car.
    ride47: Option<(String, usize)>,
    /// sweep47 p6: vehicle_attach_trailer / vehicle_attach_to_carrier: child -> (parent, slot; -1 = trailer hitch).
    attach47: HashMap<String, (String, i32)>,
    /// mission51b: retail vehicle_infinite_mass / vehicle_set_explosion_damage_multiplier per mission car (vk06b chariot).
    mods51: HashMap<String, (bool, f32)>,
    /// mission35: vehicle marker icon (minimap bitmap, or the in-game effect when no minimap icon).
    veh_icon35: HashMap<String, String>,
    /// mission35: on_take_damage(callback, object) registrations (object lower case -> callback).
    take_damage_cbs35: HashMap<String, String>,
    detect_cbs48: HashMap<String, String>, // mission48: on_detection(cb, npc) registrations
    race49: Vec<String>, // mission49: racing opponents' cars (RACE49_LUA)
    /// mission35: retail hud bars (vk06a 'Media', vk09 'Fear'/'Health', projects homie health): (on, type, label key, min, max, value).
    bars35: [(bool, String, String, f32, f32, f32); 2],
    bar_cur35: usize,
    veh_speed34: HashMap<String, f32>, // mission34: live speed m/s (key '#player#' = the player's car)
    stop137: bool, // stop137: vehicle_stop_do('#PLAYER#') pending -> vehicles33 brakes the player's car to 0
    /// mission36: scripted drive per vehicle (vehicle_pathfind_*_do): remaining nav positions, stop at goal, state 0 busy / 1 done / 2 failed.
    paths36: HashMap<String, (Vec<Vec3>, bool, u8)>,
    veh_vis: HashMap<String, bool>,
    veh_marked: BTreeSet<String>,
    /// mission38: vehicle_chase_do per vehicle (lower case) -> (target name, allow ram).
    chase38: HashMap<String, (String, bool)>,
    /// mission38: vehicle_flee vehicles (drive away from the player).
    flee38: HashSet<String>,
    /// mission38: vehicle_speed_override (m/s; the script passes mph like get_vehicle_speed).
    speed38: HashMap<String, f32>,
    /// mission38: teleport_vehicle_notoriety_pos requests the exe has not placed yet.
    noto38: HashSet<String>,
    /// fix171 NOTO171 (#157): first request time per car + cars the exe has placed (answer true once).
    noto171: HashMap<String, std::time::Instant>,
    noto171_done: HashSet<String>,
}

/// vk154 TAIL154 (#284): retail tailing (exe VERIFIED: native 824CBBF0 -> setup 822E1B30, per-frame state 822E00E0).
/// distance_display_on(target, too_close, too_far, close, far); the state starts 'good' and the setup clears all five
/// callbacks; a callback runs only when the state changes. 3D distance player -> target.
#[derive(Clone, Debug)]
struct Tail154 { target: String, too_close: f32, too_far: f32, close: f32, far: f32, state: usize }

/// TAIL154: the retail state for distance `d` (822E00E0: 'too far' is tested before 'too close').
fn tail154_state(t: &Tail154, d: f32) -> usize {
    if d > t.too_far { 4 } else if d < t.too_close { 0 } else if d > t.far { 3 } else if d < t.close { 1 } else { 2 }
}

/// TAIL154 switch: STILWATER_TAIL154=0 = old (no tailing state, no radar rings).
pub fn tail154_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TAIL154").map_or(true, |v| v.trim() != "0"))
}

#[cfg(test)]
mod tail154_tests {
    use super::{tail154_state, Tail154};
    fn t(a: f32, b: f32, c: f32, d: f32) -> Tail154 { Tail154 { target: String::new(), too_close: a, too_far: b, close: c, far: d, state: 2 } }

    #[test]
    fn tail154_bands_vk01_downtown_lc02() {
        let s = |t: &Tail154, v: &[f32]| v.iter().map(|d| tail154_state(t, *d)).collect::<Vec<_>>();
        assert_eq!(s(&t(10.0, 10000.0, 25.0, 75.0), &[5.0, 9.9, 10.0, 24.9, 25.0, 50.0, 75.0, 75.1, 900.0]), [0, 0, 1, 1, 2, 2, 2, 3, 3]);
        assert_eq!(s(&t(0.1, 10000.0, 0.15, 150.0), &[3.0, 149.0, 151.0]), [2, 2, 3]);
        assert_eq!(s(&t(0.0, 100.0, 0.0, 100.0), &[3.0, 99.0, 101.0]), [2, 2, 4]);
    }
}

impl St {
    /// TAIL154: where a distance_display_on target is: character (its car when seated), vehicle, navpoint or trigger.
    fn tail_where154(&self, name: &str) -> Option<Vec3> {
        if name.is_empty() { return None; }
        self.char_where(name).or_else(|| self.veh_where(name)).or_else(|| self.nav_pos(name).map(|p| p.0))
            .or_else(|| self.defs.trigger(name).and_then(|t| self.nav_pos(&t.start_nav)).map(|p| p.0))
    }
    /// Record a native call; per-frame polls are left out and repeats of
    /// the previous line are counted instead of repeated.
    fn trace(&mut self, name: &str, args: &MultiValue) {
        let poll = name.ends_with("_check_done")
            || matches!(name, "fade_get_percent" | "human_is_ready" | "human_check_resource_loaded");
        if poll || self.trace.len() >= 20_000 {
            return;
        }
        let a: Vec<String> = args.iter().map(sr_script::host::show).collect();
        let line = format!("{name}({})", a.join(", "));
        if let Some(last) = self.trace.last_mut() {
            let (base, n) = match last.rsplit_once(" x") {
                Some((b, n)) if n.parse::<u32>().is_ok() => (b.to_owned(), n.parse::<u32>().unwrap_or(1)),
                _ => (last.clone(), 1),
            };
            if base == line {
                *last = format!("{line} x{}", n + 1);
                return;
            }
        }
        self.trace.push(line);
    }
    /// mission33: a mission vehicle's position: live engine position, else its .cts start nav.
    fn veh_where(&self, name: &str) -> Option<Vec3> {
        let key = k(name);
        if let Some(p) = self.veh_pos.get(&key) { return Some(*p); }
        let d = self.defs.vehicles.iter().find(|v| k(&v.name) == key)?;
        self.defs.nav(&d.start_nav).or_else(|| self.defs.nav(&d.name)).map(|n| n.pos)
    }
    /// mission33: a character's position (#PLAYER# or a mission actor).
    fn char_where(&self, name: &str) -> Option<Vec3> {
        if name.eq_ignore_ascii_case("#PLAYER#") { return Some(self.player); }
        // mission35: a seated NPC is where its vehicle is.
        if on35() && let Some((_, v, _)) = self.seats35.get(&k(name)) && let Some(p) = self.veh_where(v) { return Some(p); }
        self.actors.get(&k(name)).map(|a| a.pos)
    }
    fn nav_pos(&self, name: &str) -> Option<(Vec3, f32)> {
        self.defs.nav(name).map(|n| (n.pos, n.engine_yaw()))
    }
    fn ended(&self) -> bool {
        self.outcome.is_some()
    }
}

/// Snapshot for the HUD.
#[derive(Clone, Debug, Default)]
pub struct MissionView {
    pub objective: Option<(String, Vec<String>)>,
    pub help: Option<(String, Vec<String>)>,
    /// hud33: seconds left on the timed `mission_help_table` line (retail 7 s).
    pub help_left: f32,
    /// hud33: the objective only mirrors a help line (front23), not a real `objective_text`.
    pub objective_from_help: bool,
    /// Waypoint navpoint name and engine position.
    pub waypoint: Option<(String, Vec3)>,
    /// Minimap icons (navpoint, engine position).
    pub minimap: Vec<(String, Vec3)>,
    /// In-world markers (navpoint, engine position).
    pub ingame: Vec<(String, Vec3)>,
    /// play16: `add_marker_npc` kill targets (actor, last reported position), alive only.
    pub npc_markers: Vec<(String, Vec3)>,
    /// mission126 M3FIX126: radar icons of marked NPCs (position, retail minimap bitmap lower case), alive + shown only.
    pub npc_icons126: Vec<(Vec3, String)>,
    /// play130 MAPICON130: retail minimap bitmap (lower case, "" = not given) of each `minimap` entry, same order.
    pub minimap_icon130: Vec<String>,
    /// markers27: in-world markers with their retail effect name (lower case; "" = no world effect,
    /// "?" = not given). Same entries as `ingame`.
    pub ingame_fx: Vec<(Vec3, String)>,
    /// markers27: `ingame_effect_add_npc` (actor position, effect), alive actors only.
    pub npc_fx: Vec<(Vec3, String)>,
    /// Black-screen alpha 0..1.
    pub fade: f32,
    pub cutscene: Option<Cutscene>,
    pub outcome: Option<Outcome>,
    /// mission33: vehicles with a script minimap/in-world marker (name, position) - live mission vehicles.
    pub veh_markers: Vec<(String, Vec3)>,
}

fn s_arg(a: &MultiValue, i: usize) -> String {
    match a.get(i) {
        Some(Value::String(s)) => s.to_string_lossy().to_string(),
        Some(Value::Integer(n)) => n.to_string(),
        Some(Value::Number(n)) => {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                format!("{}", *n as i64)
            } else {
                n.to_string()
            }
        }
        Some(Value::Boolean(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn n_arg(a: &MultiValue, i: usize) -> Option<f64> {
    match a.get(i)? {
        Value::Integer(n) => Some(*n as f64),
        Value::Number(n) => Some(*n),
        Value::String(s) => s.to_str().ok()?.trim().parse().ok(),
        _ => None,
    }
}

fn b_arg(a: &MultiValue, i: usize) -> bool {
    matches!(a.get(i), Some(Value::Boolean(true)))
}

fn ret(v: Value) -> mlua::Result<MultiValue> {
    Ok(MultiValue::from_iter([v]))
}

/// vk154 CIV154: inv_item_add(item, n, npc) on an NPC = the script arms him.
fn arm154(s: &mut St, a: &MultiValue) {
    let who = s_arg(a, 2);
    if !who.is_empty() && !who.starts_with('#') { s.commands.push(Command::Arm154(who)); }
}

fn none() -> mlua::Result<MultiValue> {
    Ok(MultiValue::new())
}

/// markers27: the effect-name argument (2nd) of `ingame_effect_add_*`, lower case; "?" when absent.
fn fx_arg(a: &MultiValue) -> String {
    match a.get(1) {
        Some(Value::String(v)) => v.to_string_lossy().to_ascii_lowercase(),
        _ => "?".into(),
    }
}

/// mission35: retail SR1 scripts are Lua 5.0: `for k, v in some_table do` iterates the table (5.1: "attempt to
/// call a table value" - wr01 line 151 after the hijack, wr02/wr04/wr05/wr08 races/waves, vk02 stalker lines).
/// Rewrite `in <dotted name> do` to `in __sr50iter(<name>) do` (pairs for tables, the value itself otherwise);
/// the helper goes on line 1 so line numbers stay.
pub fn lua50_for35(b: Vec<u8>) -> Vec<u8> {
    let text = String::from_utf8_lossy(&b).into_owned();
    let mut out = String::with_capacity(text.len() + 128);
    let mut changed = 0;
    for (li, line) in text.split_inclusive('\n').enumerate() {
        let _ = li;
        let code_end = line.find("--").unwrap_or(line.len());
        let code = &line[..code_end];
        let t = code.trim_start();
        let mut done = false;
        if t.starts_with("for") && t[3..].starts_with(|c: char| c.is_whitespace()) && let Some(i) = code.find(" in ").or_else(|| code.find("\tin ")).or_else(|| code.find(" in\t")) {
            let rest = &code[i + 4..];
            if let Some(d) = rest.find(" do").or_else(|| rest.find("\tdo")) {
                let expr = rest[..d].trim();
                let after = &rest[d + 3..];
                let simple = !expr.is_empty() && expr.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '[' || c == ']')
                    && !expr.chars().next().is_some_and(|c| c.is_ascii_digit()) && !code[..i].contains('=');
                if simple && (after.is_empty() || after.starts_with(|c: char| c.is_whitespace())) {
                    out.push_str(&code[..i + 4]);
                    out.push_str(&format!("__sr50iter({expr})"));
                    out.push_str(&rest[d..]);
                    out.push_str(&line[code_end..]);
                    changed += 1;
                    done = true;
                }
            }
        }
        if !done { out.push_str(line); }
    }
    if changed == 0 { return b; }
    log::info!("mission35: Lua 5.0 table for-loops rewritten: {changed}");
    format!("function __sr50iter(t) if type(t) == \"table\" then return pairs(t) end return t end {out}").into_bytes()
}

/// mission35: session-35 script fixes (STILWATER_MISSION35=0 = old).
/// mission36: STILWATER_MISSION36=0 = session-35 behaviour.
pub fn on36() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(on36_raw146); } on36_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn on36_raw146() -> bool {
    std::env::var("STILWATER_MISSION36").map_or(true, |v| v != "0")
}

/// mission126 #146: STILWATER_M3FIX126=0 = old (trigger radar icons never removed, marked NPCs not on the radar).
/// play130 #168: GPS130 = global (saintsrow.cts) navpoints + vehicle / character waypoints (wr01 wr04 wr09 tss03), MAPICON130 =
/// retail minimap icon per trigger / navpoint (map_act_location = location blip, not the kill square). =0 = old.
pub fn gps130_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GPS130").map_or(true, |v| v.trim() != "0"))
}
pub fn mapicon130_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MAPICON130").map_or(true, |v| v.trim() != "0"))
}
pub fn m3fix126_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_M3FIX126").map_or(true, |v| v.trim() != "0"))
}

/// mission37: STILWATER_MISSION37=0 = session-36 behaviour.
pub fn on37() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(on37_raw146); } on37_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn on37_raw146() -> bool {
    std::env::var("STILWATER_MISSION37").map_or(true, |v| v != "0")
}

/// mission38: live vehicle_chase / vehicle_flee / vehicle_speed_override / teleport_vehicle_notoriety_pos.
/// STILWATER_MISSION38=0 = the old no-op natives.
/// fix171 NOTO171 (#157): teleport_vehicle_notoriety_pos answers false until the car is placed. =0 = c170_1 (true at once).
pub fn noto171_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NOTO171").map_or(true, |v| v.trim() != "0"))
}
pub fn on38() -> bool {
    on37() && std::env::var("STILWATER_MISSION38").map_or(true, |v| v != "0")
}

/// mission39: STILWATER_MISSION39=0 = session-38 behaviour (vehicle_flee_do not registered, bot back-off always).
pub fn on39() -> bool {
    on38() && std::env::var("STILWATER_MISSION39").map_or(true, |v| v != "0")
}

// mission40: session-40 mission fixes (STILWATER_MISSION40=0 = session-39 behaviour).
pub fn on40() -> bool {
    on39() && std::env::var("STILWATER_MISSION40").map_or(true, |v| v != "0")
}
/// mission44: session-44 mission fixes (SR1 types for mission cars with SR2 cars default ...). STILWATER_MISSION44=0 = off.
pub fn on44() -> bool {
    on40() && std::env::var("STILWATER_MISSION44").map_or(true, |v| v != "0")
}

pub fn on35() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(on35_raw146); } on35_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn on35_raw146() -> bool {
    std::env::var("STILWATER_MISSION35").map_or(true, |v| v != "0")
}

/// mission45: session-45 mission fixes. STILWATER_MISSION45=0 = session-44 behaviour.
pub fn on45() -> bool {
    on44() && std::env::var("STILWATER_MISSION45").map_or(true, |v| v != "0")
}

/// mission47: session-47 mission fixes (SR1 mission car wait, get_char_in_vehicle on live mission cars, dead seated
/// driver ends a path in any seat). STILWATER_MISSION47=0 = session-45 behaviour. // mission47
pub fn on47() -> bool {
    on45() && std::env::var("STILWATER_MISSION47").map_or(true, |v| v != "0")
}

/// mission48: session-48 mission fixes (hidden / destroyed mission cars read speed 0 so ug_lib vehicle_stop() returns,
/// wr08 success branch). STILWATER_MISSION48=0 = session-47 behaviour. // mission48
/// mission48: on_detection range (GUESSED).
const DETECT48_M: f32 = 30.0; // 15 m missed vk08 hideout 2 (guards 24 m from the trigger, job 5454)

/// stop137 (USER s137 13:54: tss02 church drop-off never finished): retail ug_lib vehicle_stop('#PLAYER#') = vehicle_stop_do +
/// wait until get_vehicle_speed('#PLAYER#') is 0. Ours never braked the player's car and only reported its speed WHILE
/// driving -> the player got out while it still rolled, the last speed (> 0.3 m/s) stuck, tss02_drop_off hung before
/// player_controls_disable / the outro cutscene / mission_end_success (log: 'hp108: vehicle_stop_do #player#' then nothing).
/// Now: on foot = speed 0; vehicle_stop_do('#PLAYER#') brakes the real car to a stop. STILWATER_STOP137=0 = old.
pub fn stop137_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STOP137").map_or(true, |v| v.trim() != "0"))
}

pub fn on48() -> bool {
    on47() && std::env::var("STILWATER_MISSION48").map_or(true, |v| v != "0")
}

/// mission49: minimal SR1 racing activity for story missions (wr02 'Rollerz' race). Retail racing (opponent AI, laps,
/// finish line, positions) is not decoded - GUESSED model: the opponents are the mission's racer cars (wr02.cts
/// wr02_$v000..2, +Variant Racer_*, group wr02_$G_cutscene1, re-created after wr02_begin_phase2 destroyed it) with their
/// drivers, driven (road pathing) along the race's checkpoints in the wr_racing01.cts $Race order (IncludeRace
/// segments skipped) to its finish line. on_racing_end never fires (no finish detection): wr02 ends by destroying them.
/// Driver -> car pairing GUESSED.
const RACE49_LUA: &str = r#"
M49_RACES = {}
M49_RACES["wr_racing01_race007"] = { group = "wr02_$G_cutscene1", n = 3,
  cars = {"wr02_$v000", "wr02_$v001", "wr02_$v002"},
  drivers = {"wr02_$c000", "wr02_$c000 (0)", "wr02_$c000 (1)"},
  path = {"wr_racing01_race007check002", "wr_racing01_race007check003", "wr_racing01_race007check004", "wr_racing01_race007check005",
    "wr_racing01_race007check012", "wr_racing01_race007check013", "wr_racing01_race007check014", "wr_racing01_race007check015",
    "wr_racing01_race007check006", "wr_racing01_race007check008", "wr_racing01_race007check010", "wr_racing01_race007check011",
    "wr_racing01_race007check009", "wr_racing01_$finish007"} }
M49_RACE = nil
function activity_start(kind, inst) return true end
function activity_cancel() M49_RACE = nil mission49_race_clear() end
function race_load(file, race) M49_RACE = M49_RACES[race] end
function on_racing_start(cb, race) if M49_RACE ~= nil and cb ~= "" then thread_new("mission49_race_start", cb) end end
function on_racing_end(cb, race) end
function on_racing_player_passed_opponent(cb, race) end
function on_racing_opponent_passed_player(cb, race) end
function racing_get_num_opponents() if M49_RACE == nil then return 0 end return M49_RACE.n end
function racing_get_opponent_vehicle_name(i) return M49_RACE.cars[i + 1] end
function racing_get_opponent_driver_name(i) return M49_RACE.drivers[i + 1] end
function mission49_race_start(cb)
  local r = M49_RACE
  create_group(r.group, true)
  for i = 1, r.n do
    vehicle_show(r.cars[i])
    character_add_vehicle(r.drivers[i], r.cars[i], 0)
    mission49_race_opponent(r.cars[i])
  end
  delay(1)
  for i = 1, r.n do thread_new("mission49_race_drive", r.cars[i]) end
  _G[cb]()
end
function mission49_race_drive(car)
  if M49_RACE ~= nil then vehicle_pathfind_to(car, M49_RACE.path, false, true) end
end
"#;

/// mission50: retail $Race block order (wr_racing01.cts #Racing): race007 = $start007, IncludeRace race000, own
/// checkpoints 002..015, IncludeRace race002, 006..009, IncludeRace race004, $finish007. Evidence an IncludeRace is the
/// sub-race's checkpoints + its finish line: race000's start = start007 (411,22,-1867); race002's start (337,12,-1447) =
/// race007check015 (338,11,-1439); race004's start (769,-4,276) ~ race007check009 (751,-4,275); race004's finish
/// (330,-4,374) ~ finish007 (331,-4,353). The s49 shim skipped the includes: racers started at check002, 260 m away.
pub fn race_route50(cts: &str, race: &str) -> Vec<String> {
    fn body<'a>(cts: &'a str, race: &str) -> Option<&'a str> {
        let key = format!("$Race:");
        let mut rest = cts;
        while let Some(i) = rest.find(&key) {
            let after = &rest[i + key.len()..];
            let name = after.split('"').nth(1).unwrap_or("");
            let end = after.find("$End Race").unwrap_or(after.len());
            if name.eq_ignore_ascii_case(race) { return Some(&after[..end]); }
            rest = &after[end.min(after.len())..];
        }
        None
    }
    fn walk(cts: &str, race: &str, depth: u32, out: &mut Vec<String>) {
        let Some(b) = body(cts, race) else { return };
        let q = |l: &str| l.split('"').nth(1).unwrap_or("").to_string();
        let mut finish = None;
        for l in b.lines().map(str::trim) {
            if l.starts_with("$Checkpoint:") { out.push(q(l)); }
            else if l.starts_with("$Finishline:") { finish = Some(q(l)); }
            else if l.starts_with("$IncludeRace:") && depth < 4 { walk(cts, &q(l), depth + 1, out); }
        }
        if let Some(f) = finish.filter(|f| !f.is_empty()) { out.push(f); }
    }
    let mut out = Vec::new();
    walk(cts, race, 0, &mut out);
    out
}

/// mission50: racing end: retail wr02.lua:356 on_racing_end -> wr02_race_won_or_lost -> 'wr02_lost_race' (a racer got
/// to the finish line before all were blown up). GUESSED: the end fires when the first live opponent car reaches the
/// last route point (no lap / position model).
const RACE50_LUA: &str = r#"
M50_END_CB = ""
function on_racing_end(cb, race) M50_END_CB = cb end
function mission49_race_drive(car)
  if M49_RACE == nil then return end
  local ok = vehicle_pathfind_to(car, M49_RACE.path, false, true)
  if ok and M49_RACE ~= nil and not is_vehicle_destroyed(car) and M50_END_CB ~= "" then
    local cb = M50_END_CB
    M50_END_CB = ""
    mission_debug("mission50: racer " .. car .. " finished the race")
    _G[cb]()
  end
end
"#;

/// mission49: session-49 mission fixes (carrier slots from retail locators, ...). STILWATER_MISSION49=0 = s48 behaviour.
pub fn on49() -> bool {
    on48() && std::env::var("STILWATER_MISSION49").map_or(true, |v| v != "0")
}

/// mission50: session-50 mission fixes (retail turn_invulnerable semantics, ...). STILWATER_MISSION50=0 = s49 behaviour.
pub fn on50() -> bool {
    on49() && std::env::var("STILWATER_MISSION50").map_or(true, |v| v != "0")
}

/// mission51: session-51 mission fixes (STILWATER_MISSION51=0 = session-50 behaviour).
pub fn on51() -> bool { // mission51
    on50() && std::env::var("STILWATER_MISSION51").map_or(true, |v| v != "0")
}

/// mission52: session-52 mission fixes (STILWATER_MISSION52=0 = session-51 behaviour). Cached.
pub fn on52() -> bool { // mission52
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on51() && std::env::var("STILWATER_MISSION52").map_or(true, |v| v != "0"))
}

/// mission53: session-53 mission fixes (STILWATER_MISSION53=0 = session-52 behaviour). Cached.
/// sr1mis76: session-76 mission fixes: mission car hit points are the live vehdamage ones (get_current_hit_points /
/// get_max_hit_points were a constant 1000: wr01's truck never pulled over). s111: DEFAULT ON (35/35 SR1 missions COMPLETE by
/// bot with it, job world12 11100 + scene12 1115x); STILWATER_MISSION76=0 = old (wr01 cannot be finished).
pub fn on76() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on53() && std::env::var("STILWATER_MISSION76").map_or(true, |v| v.trim() != "0"))
}

/// sr1mis76: STILWATER_MIS76_TRACE=1 logs every change of a get_char_in_vehicle / get_dist_char_to_char answer
/// (per argument list) - debug of the vk07 church drop-off condition. Default off.
/// sr1mis77: STILWATER_MISSION77 (default ON, =0 old): a party member riding in the player's car is reported at the
/// player's position this frame (was: last frame's actor position - after a teleport of the car the drop-off trigger
/// callback measured King 30+ m away and vk07 never ended).
pub fn on77() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on53() && std::env::var("STILWATER_MISSION77").map_or(true, |v| v.trim() != "0")) // default ON: vk07 Success 178.9 s (job 9642)
}

/// hp108 (SR1 wr01, trailer kept 10000 hp): script hit point writes on a mission car that has no damage tables yet stay
/// queued until it has (were dropped), and a value made from the 1000 fallback read applies as the same multiple of the
/// live max (retail semi x1.5, carrier x10). Only with on76(). STILWATER_HP108=0 = old.
/// dmg118: retail damage indicator HUD meter (user_interface.xtbl XBox2 'Misc Bar' + ui_bar_misc_fill / ui_bar_misc_hl) fed by
/// damage_indicator_on_do's target health. STILWATER_DMG118=0 = old (target only remembered for the bot, nothing drawn).
pub fn dmg118_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DMG118").map_or(true, |v| v.trim() != "0"))
}

pub fn hp108_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HP108").map_or(true, |v| v.trim() != "0"))
}

pub fn trace76(call: &str, args: String, ans: String) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_MIS76_TRACE").is_ok_and(|v| v.trim() == "1")) { return; }
    static LAST: std::sync::Mutex<Option<HashMap<String, String>>> = std::sync::Mutex::new(None);
    let mut g = LAST.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    let key = format!("{call}({args})");
    if m.get(&key) != Some(&ans) { log::info!("trace76 {key} = {ans}"); m.insert(key, ans); }
}

pub fn on53() -> bool { // mission53
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on52() && std::env::var("STILWATER_MISSION53").map_or(true, |v| v != "0"))
}

/// mission45: inside a retail `function *chatter*` (vk04a_gat_idle_chatter: a dialogue thread that waits for the player
/// to sit in a car, vk04a.lua:204-245) `is_player_in_vehicle()` becomes `is_player_in_vehicle_q45()` - same value, but
/// not counted as the script polling for a car (the test bot spawned a car inside the police station, died in it).
pub fn chatter_q45(b: Vec<u8>) -> Vec<u8> {
    let text = String::from_utf8_lossy(&b).into_owned();
    if !text.contains("chatter") || !text.contains("is_player_in_vehicle(") { return b; }
    let mut out = String::with_capacity(text.len() + 64);
    let (mut inside, mut changed) = (false, 0);
    for line in text.split_inclusive('\n') {
        if line.starts_with("function ") { inside = line[9..].split('(').next().is_some_and(|n| n.contains("chatter")); }
        else if line.starts_with("end") { out.push_str(line); inside = false; continue; }
        if inside && line.contains("is_player_in_vehicle(") {
            out.push_str(&line.replace("is_player_in_vehicle(", "is_player_in_vehicle_q45("));
            changed += 1;
        } else { out.push_str(line); }
    }
    if changed == 0 { return b; }
    log::info!("mission45: chatter-thread vehicle polls renamed: {changed}");
    out.into_bytes()
}

/// mission34: story-mission fixes (STILWATER_MISSION34=0 = old behaviour).

/// heli51: notoriety_set native on (STILWATER_HELI47=1, off with STILWATER_HELI51_NOTOSET=0).
pub fn heli51_notoset() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(heli51_notoset_raw146); } heli51_notoset_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn heli51_notoset_raw146() -> bool {
    std::env::var("STILWATER_HELI47").map(|v| v == "1").unwrap_or(false)
        && std::env::var("STILWATER_HELI51_NOTOSET").map(|v| v != "0").unwrap_or(true)
}

pub fn on34() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(on34_raw146); } on34_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn on34_raw146() -> bool {
    std::env::var("STILWATER_MISSION34").map_or(true, |v| v != "0")
}

fn k(s: &str) -> String {
    s.to_ascii_lowercase()
}

/// One mission's script runtime.
pub struct MissionScript {
    host: Rc<ScriptHost>,
    st: Rc<RefCell<St>>,
    pub info: MissionInfo,
    started: bool,
    end_handled: bool,
    err_seen: usize, // mission34: script errors already logged
}

/// Script source provider (file name -> bytes).
pub type Source = Rc<dyn Fn(&str) -> Option<Vec<u8>>>;

impl Drop for MissionScript {
    /// mis178: which natives the mission asked for and did not get (auto-stubs), and nothing a script set outlives it.
    fn drop(&mut self) {
        if self.started {
            let (n, c) = (self.host.stubbed(), self.host.call_counts());
            let v: Vec<String> = n.iter().filter_map(|x| c.get(x).map(|k| format!("{x} x{k}"))).collect();
            if !v.is_empty() { log::info!("nat178: {} natives without an implementation: {}", self.info.name, v.join(", ")); }
        }
        super::nat178::reset();
        if self.started { super::mover185::mission_end(); } // mover185
    }
}

impl MissionScript {
    /// Load `ug_lib.lua`, `mission_global.lua` and `<mission>.lua`, run
    /// `<mission>_init` to learn the `mission_add` record.
    pub fn load(source: Source, defs: Rc<MissionDefs>, mission: &str) -> anyhow::Result<Self> {
        let src = source.clone();
        let host = Rc::new(ScriptHost::new(Box::new(move |n| src(n).map(|b| if on35() { lua50_for35(b) } else { b }).map(|b| if on45() { chatter_q45(b) } else { b }) /* mission45 */)).map_err(|e| anyhow::anyhow!("lua: {e}"))?); // mission35
        host.install_include().map_err(|e| anyhow::anyhow!("lua: {e}"))?;
        let st = Rc::new(RefCell::new(St { defs, ..Default::default() }));
        install_natives(&host, &st).map_err(|e| anyhow::anyhow!("natives: {e}"))?;
        let mut reg112: Option<(i64, i64)> = None; // rew112
        for f in ["ug_lib.lua", "mission_global.lua", &format!("{mission}.lua")] {
            // rew112: retail registers every mission at boot from mission_global.lua, before any <mission>.lua is loaded
            // (tss03.lua's own stale tss03_init says cash 0; vk03a.lua sets VK3a_PROPS_REWARD = 1000 too late).
            if super::comp110::rew112_on() && f.eq_ignore_ascii_case(&format!("{mission}.lua")) {
                let _ = host.call_now(&format!("{mission}_init"));
                if st.borrow().info.as_ref().is_none_or(|i| !i.name.eq_ignore_ascii_case(mission)) { let _ = host.call_now(&format!("{mission}a_init")); }
                reg112 = st.borrow_mut().info.take().filter(|i| i.name.eq_ignore_ascii_case(mission)).map(|i| (i.cash, i.respect));
            }
            host.load_script(f).map_err(|e| anyhow::anyhow!("{f}: {e}"))?;
        }
        // mission49: a story mission that runs a race (wr02 race_load, wr02.lua:318) gets the minimal racing shim.
        if on49() && source(&format!("{mission}.lua")).is_some_and(|b| b.windows(10).any(|w| w == b"race_load(")) {
            host.load_source("mission49_race.lua", RACE49_LUA).map_err(|e| anyhow::anyhow!("mission49_race.lua: {e}"))?;
            log::info!("mission49: racing shim loaded for {mission}");
            // mission50: the race route from the retail cts (IncludeRace expanded) + on_racing_end when a racer finishes.
            if on50() && let Some(cts) = source("wr_racing01.cts") {
                let route = race_route50(&String::from_utf8_lossy(&cts), "wr_racing01_race007");
                if route.len() > 2 {
                    let list = route.iter().map(|n| format!("{n:?}")).collect::<Vec<_>>().join(", ");
                    host.load_source("mission50_race.lua", &format!("{RACE50_LUA}\nM49_RACES[\"wr_racing01_race007\"].path = {{ {list} }}\n"))
                        .map_err(|e| anyhow::anyhow!("mission50_race.lua: {e}"))?;
                    log::info!("mission50: race007 route {} checkpoints (IncludeRace expanded): first {} last {}", route.len(), route[0], route[route.len() - 1]);
                }
            }
        }
        host.call_now(&format!("{mission}_init")).map_err(|e| anyhow::anyhow!("{mission}_init: {e}"))?;
        // sweep47 p1 (applied by mission47): retail sr_city.lua:69 registers lc09 via lc09a_init() (mission_global.lua:285);
        // there is no lc09_init -> 'lc09_init did not call mission_add' (s46 job 5110).
        if on47() && st.borrow().info.as_ref().is_none_or(|i| !i.name.eq_ignore_ascii_case(mission)) {
            let _ = host.call_now(&format!("{mission}a_init"));
        }
        let mut info = st
            .borrow()
            .info
            .clone()
            .filter(|i| i.name.eq_ignore_ascii_case(mission))
            .ok_or_else(|| anyhow::anyhow!("{mission}_init did not call mission_add"))?;
        if let Some((c, r)) = reg112 { // rew112: the boot-time mission_global registration owns the reward
            if (c, r) != (info.cash, info.respect) { log::info!("rew112: {mission} reward from mission_global.lua: cash {c} respect {r} (<mission>.lua re-registered cash {} respect {})", info.cash, info.respect); }
            (info.cash, info.respect) = (c, r);
            if let Some(i) = st.borrow_mut().info.as_mut() { (i.cash, i.respect) = (c, r); }
        }
        log::info!(
            "mission: {} loaded (start nav {}, start {}, cleanup {}, success {}, cash {}, respect {})",
            info.name,
            info.start_nav,
            info.start_fn,
            info.cleanup_fn,
            info.success_fn,
            info.cash,
            info.respect
        );
        st.borrow_mut().trace.clear();
        Ok(Self { host, st, info, started: false, end_handled: false, err_seen: 0 })
    }

    /// Run the start function (as the engine does when the player enters the marker).
    pub fn start(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        crate::gang175::special_enable176(true); // gang176
        let f = self.info.start_fn.clone();
        log::info!("mission: {} start ({f})", self.info.name);
        if let Err(e) = self.host.spawn(&f, vec![]) {
            log::error!("mission: start {f}: {e}");
        }
    }

    /// s14-missions: `tss01_start` relies on the retail cutscene/group loader
    /// to materialize `tss01_fighters`; the exe owns that loader, so seed the
    /// logical actors before the retail death callbacks are registered.
    pub fn bootstrap_group(&mut self, group: &str) {
        let group_key = k(group);
        let members: Vec<(String, Vec3)> = {
            let s = self.st.borrow();
            if s.actors.values().any(|a| a.group == group_key) {
                return;
            }
            s.defs
                .group_members(group)
                .into_iter()
                .map(|h| (h.name.clone(), s.defs.nav(&h.start_nav).map(|n| n.pos).unwrap_or_default()))
                .collect()
        };
        let mut s = self.st.borrow_mut();
        for (name, pos) in members {
            if crate::tss139::hide139_on() && group_key == "tss01_fighters" { s.hidden119.insert(k(&name)); } // tss139 HIDE139 (#195): hidden until character_show
            s.actors.insert(
                k(&name),
                ActorState { pos, alive: true, attacking: false, released: false, group: group_key.clone() },
            );
        }
        s.commands.push(Command::SpawnGroup(group.to_owned()));
    }

    // play17: the app calls these when the real inventory/vehicle systems change.
    pub fn set_inventory_item(&mut self, item: &str, present: bool) {
        let mut s = self.st.borrow_mut();
        let item = k(item);
        if present { s.inventory.insert(item); } else { s.inventory.remove(&item); }
    }

    /// mission21: the exe's live notoriety level for a team (script name, e.g. `vice_kings`).
    pub fn set_notoriety(&mut self, team: &str, level: u8) {
        self.st.borrow_mut().notoriety.insert(k(team), level);
    }

    /// mission21: the store menu is open.
    pub fn set_store_open(&mut self, open: bool) {
        self.st.borrow_mut().store_open = open;
    }

    pub fn set_player_in_vehicle(&mut self, inside: bool) {
        let mut s = self.st.borrow_mut();
        let inside = inside || (on47() && s.ride47.is_some()); // mission47: riding as passenger / gunner
        let changed = s.player_in_vehicle != inside;
        s.player_in_vehicle = inside;
        // s23-mission_stall23: wake registered callbacks on the boolean edge;
        // exact vehicle events should still use report_vehicle_* below.
        if changed {
            let callbacks = if inside {
                s.vehicle_enter_cbs.values().cloned().collect::<Vec<_>>()
            } else {
                s.vehicle_exit_cbs.values().cloned().collect::<Vec<_>>()
            };
            for cb in callbacks.into_iter().filter(|name| !name.is_empty()) {
                s.spawn_queue.push((cb, vec!["#PLAYER#".to_owned(), "#PLAYER#".to_owned()]));
            }
        }
    }

    /// s21-mission_stalls: feed vehicle events from the exe and wake Lua callbacks.
    pub fn report_vehicle_enter(&mut self, vehicle: &str, actor: &str) {
        let mut s = self.st.borrow_mut();
        let key = k(vehicle);
        s.vehicle_occupants.insert(key.clone(), actor.to_owned());
        if actor.eq_ignore_ascii_case("#PLAYER#") { s.player_in_vehicle = true; }
        // mission35: the player takes the driver seat (a seated NPC driver is jacked out).
        if actor.eq_ignore_ascii_case("#PLAYER#") { s.seats35.retain(|_, (_, v, seat)| !(*v == key && *seat == 0)); }
        if let Some(cb) = s.vehicle_enter_cbs.get(&key).cloned().filter(|x| !x.is_empty()) {
            s.spawn_queue.push((cb, vec![vehicle.to_owned(), actor.to_owned()]));
        }
    }

    /// s21-mission_stalls: feed vehicle exits from the exe.
    pub fn report_vehicle_exit(&mut self, vehicle: &str, actor: &str) {
        let mut s = self.st.borrow_mut();
        let key = k(vehicle);
        if s.vehicle_occupants.get(&key).is_some_and(|x| x.eq_ignore_ascii_case(actor)) {
            s.vehicle_occupants.remove(&key);
        }
        if actor.eq_ignore_ascii_case("#PLAYER#") { s.player_in_vehicle = false; }
        if let Some(cb) = s.vehicle_exit_cbs.get(&key).cloned().filter(|x| !x.is_empty()) {
            s.spawn_queue.push((cb, vec![vehicle.to_owned(), actor.to_owned()]));
        }
    }

    /// s21-mission_stalls: feed vehicle destruction from the exe.
    pub fn report_vehicle_destroyed(&mut self, vehicle: &str) {
        let mut s = self.st.borrow_mut();
        let key = k(vehicle);
        s.vehicle_destroyed.insert(key.clone());
        s.vehicle_occupants.remove(&key);
        if let Some(cb) = s.vehicle_destroy_cbs.get(&key).cloned().filter(|x| !x.is_empty()) {
            s.spawn_queue.push((cb, vec![vehicle.to_owned()]));
        }
    }

    pub fn started(&self) -> bool {
        self.started
    }

    /// Feed the player state (engine position, dead).
    pub fn set_player(&mut self, pos: Vec3, dead: bool) {
        let mut s = self.st.borrow_mut();
        s.player = pos;
        s.player_dead = dead;
        // mission44: mission item pick-up (vk01 key).
        if on44() && !dead && let Some((cb, at)) = s.item44.clone() && (at - pos).length() < 1.5 {
            log::info!("mission44: mission item at ({:.1},{:.1},{:.1}) picked up -> {cb}", at.x, at.y, at.z);
            s.item44 = None;
            s.spawn_queue.push((cb, Vec::new()));
        }
    }
    /// mission44: alive mission NPCs the script waits to be recruited (on_recruit set, not in the party yet).
    pub fn recruitable44(&self) -> Vec<(String, Vec3)> {
        let s = self.st.borrow();
        s.recruit_cbs44.iter().filter(|(key, _)| !s.party34.contains(*key))
            .filter_map(|(key, (_, name))| s.actors.get(key).filter(|a| a.alive).map(|a| (name.clone(), a.pos))).collect()
    }
    /// mission44: recruit a mission NPC (player recruit key / bot): party add + the script's on_recruit callback.
    pub fn recruit44(&mut self, name: &str) -> bool {
        let mut s = self.st.borrow_mut();
        let key = k(name);
        if s.party34.contains(&key) { return false; }
        let Some((cb, who)) = s.recruit_cbs44.get(&key).cloned() else { return false };
        log::info!("mission44: recruited {who} -> {cb}");
        s.party34.insert(key);
        s.commands.push(Command::PartyAdd(who.clone()));
        if !cb.is_empty() { s.spawn_queue.push((cb, vec![who])); }
        true
    }
    /// mission44: where the live mission item lies (bot target / marker), if any.
    pub fn mission_item44(&self) -> Option<Vec3> {
        self.st.borrow().item44.as_ref().map(|i| i.1)
    }

    /// mission53: actors npc_revive'd since the last call (mod.rs revives the live actor before report_actor).
    pub fn take_revive53(&self) -> Vec<String> { std::mem::take(&mut self.st.borrow_mut().revive53) }
    /// Feed one NPC's state (unknown names are ignored).
    pub fn report_actor(&mut self, name: &str, pos: Vec3, alive: bool) { // s15-tss01_live
        let mut s = self.st.borrow_mut();
        let name_key = k(name);
        let was_alive = s.actors.get(&name_key).is_some_and(|a| a.alive);
        if let Some(a) = s.actors.get_mut(&name_key) {
            a.pos = pos;
            a.alive = alive;
        }
        if was_alive && !alive {
            s.last_death44 = Some(pos); // mission44
            if let Some(cb) = s.death_cbs.get(&name_key).cloned().filter(|cb| !cb.is_empty()) {
                log::info!("m3fix126: {name} died -> on_death {cb}"); // mission126: kill credit trace
                s.spawn_queue.push((cb, vec![name.to_owned()]));
            }
        }
    }

    /// Feed a retail damage notification. This is intentionally separate from
    /// `report_actor`, because `on_damage` fires before an actor is dead.
    pub fn report_damage(&mut self, name: &str) { // s15-tss01_live
        let mut s = self.st.borrow_mut();
        let key = k(name);
        // play16: one-shot (retail callbacks re-register themselves if needed).
        if let Some(cb) = s.damage_cbs.remove(&key).filter(|cb| !cb.is_empty()) {
            s.damage_thresh.remove(&key);
            s.spawn_queue.push((cb, vec![name.to_owned()]));
        }
    }

    /// play16: feed the player's health fraction; fires a registered
    /// `on_damage(cb, "#PLAYER#", threshold)` once health drops below it
    /// (tss01: < 25% -> tss01_lose -> scene02 -> mission success).
    pub fn report_player_health(&mut self, fraction: f32) -> bool {
        let th = self.st.borrow().damage_thresh.get("#player#").copied();
        if let Some(th) = th
            && fraction < th
        {
            log::info!("mission: player health {:.0}% < {:.0}% -> on_damage callback", fraction * 100.0, th * 100.0);
            self.report_damage("#PLAYER#");
            return true;
        }
        false
    }

    /// The exe destroyed a mover (equipment, ...).
    pub fn mover_destroyed(&mut self, name: &str) {
        let mut s = self.st.borrow_mut();
        if s.destroyed.insert(k(name)) {
            s.pending_movers.push(k(name));
        }
    }

    /// Movers with a destroy callback that are still standing.
    pub fn live_movers(&self) -> Vec<String> {
        let s = self.st.borrow();
        s.mover_cbs.keys().filter(|m| !s.destroyed.contains(*m)).cloned().collect()
    }

    /// cutscene9: the exe plays the real cutscene; keep the placeholder clock at 0.
    pub fn hold_cutscene(&mut self) {
        if let Some(c) = &mut self.st.borrow_mut().cutscene {
            c.t = 0.0;
        }
    }

    pub fn skip_cutscene(&mut self) {
        let mut s = self.st.borrow_mut();
        if let Some(c) = &mut s.cutscene {
            c.t = c.duration;
        }
    }

    /// End the mission as failed (player death, ...).
    pub fn fail(&mut self, reason: &str) {
        let mut s = self.st.borrow_mut();
        if s.outcome.is_none() {
            log::info!("mission: failed ({reason})");
            s.outcome = Some(Outcome::Failure(reason.to_owned()));
        }
    }

    /// act145 (#254): start a script function as a thread (the engine-side activity judges).
    pub fn call145(&mut self, f: &str) {
        let mut s = self.st.borrow_mut();
        if s.outcome.is_none() { s.spawn_queue.push((f.to_owned(), vec![])); }
    }

    /// play16: the mission a success function asked to start next.
    /// avs18: audio lines the script asked for since the last call (cue, character, type).
    pub fn take_voice_lines(&self) -> Vec<(String, String, String)> {
        std::mem::take(&mut self.st.borrow_mut().voice_lines)
    }

    pub fn next_mission(&self) -> Option<String> {
        self.st.borrow().next_mission.clone()
    }

    pub fn outcome(&self) -> Option<Outcome> {
        self.st.borrow().outcome.clone()
    }

    /// comp110: unlockable_unlock names since the last call.
    pub fn take_unlocks110(&mut self) -> Vec<String> {
        std::mem::take(&mut self.st.borrow_mut().unlocks110)
    }

    pub fn actors(&self) -> HashMap<String, ActorState> {
        self.st.borrow().actors.clone()
    }

    pub fn defs(&self) -> Rc<MissionDefs> {
        self.st.borrow().defs.clone()
    }

    /// One frame: triggers, mover callbacks, Lua threads, cutscene, fade.
    pub fn tick(&mut self, dt: f32) {
        if !self.started {
            return;
        }
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.25) } else { 0.0 };
        self.dispatch_triggers();
        {
            let mut s = self.st.borrow_mut();
            if s.player_dead && s.outcome.is_none() {
                log::info!("mission: player died");
                s.outcome = Some(Outcome::Failure(if crate::death33::on() { crate::death33::DIED_KEY } else { "MISSION_FAILED" }.into())); // death33: retail "You died."
            }
            if on48() && !s.detect_cbs48.is_empty() { // mission48: on_detection
                let p = s.player;
                let hit: Vec<(String, String)> = s.detect_cbs48.iter()
                    .filter(|(n, _)| s.actors.get(*n).is_some_and(|x| x.alive && x.pos.distance(p) < DETECT48_M))
                    .map(|(n, cb)| (n.clone(), cb.clone())).collect();
                for (n, cb) in hit {
                    s.detect_cbs48.remove(&n);
                    log::info!("mission48: {n} detected the player -> {cb}");
                    s.spawn_queue.push((cb, vec![n, "#PLAYER#".to_owned()]));
                }
            }
            let movers = std::mem::take(&mut s.pending_movers);
            for m in movers {
                if let Some(cb) = s.mover_cbs.get(&m).cloned().filter(|c| !c.is_empty()) {
                    log::info!("mission: mover {m} destroyed -> {cb}");
                    s.spawn_queue.push((cb, vec![m.clone()]));
                }
            }
        }
        for (at, v) in super::mover185::take_hits() { // mover185: tss03: the train really ran into this vehicle -> its on_collision
            let mut s = self.st.borrow_mut();
            let hit: Vec<(String, String)> = s.collision_cbs34.iter().filter(|(n, _)| s.veh_where(n).is_some_and(|p| p.distance(at) < 6.0)).map(|(n, c)| (n.clone(), c.clone())).collect();
            for (n, cb) in hit { log::info!("mover185: train hit {n} -> {cb}"); s.collision_cbs34.remove(&n); /* once, not on every push */ s.spawn_queue.push((cb, vec![format!("{v:.0}"), "sr_city_train1".into()])); }
        }
        { // mission34: hud timer countdown -> expiry callback on the scheduler.
            let mut s = self.st.borrow_mut();
            let mut fire = Vec::new();
            s.delayed34.retain_mut(|d| { d.0 -= dt; if d.0 <= 0.0 { fire.push((d.1.clone(), d.2.clone())); false } else { true } });
            for (cb, args) in fire { log::info!("mission34: delayed callback {cb} {args:?}"); s.spawn_queue.push((cb, args)); }
            if let Some(t) = &mut s.timer34 && !t.2 {
                t.0 -= dt as f64 * 1000.0;
                if t.0 <= 0.0 {
                    let cb = t.1.clone();
                    s.timer34 = None;
                    log::info!("mission34: hud timer expired -> {cb}");
                    if !cb.is_empty() { s.spawn_queue.push((cb, vec![])); }
                }
            }
        }
        { // vk154 TAIL154 (#284): the retail tailing state -> its callback on a change (not while a cutscene owns the scene).
            let mut s = self.st.borrow_mut();
            if s.outcome.is_none() && s.cutscene.is_none() && let Some(t) = s.tail154.clone() && let Some(p) = s.tail_where154(&t.target) {
                let d = (p - s.player).length();
                let new = tail154_state(&t, d);
                if new != t.state {
                    let cb = s.tail_cbs154[new].clone();
                    log::info!("tail154: {} at {d:.1} m: state {} -> {} {}", t.target, t.state, ["too close", "close", "good", "far", "too far"][new], if cb.is_empty() { "(no callback)" } else { cb.as_str() });
                    if let Some(x) = &mut s.tail154 { x.state = new; }
                    if !cb.is_empty() { s.spawn_queue.push((cb, vec![])); }
                }
            }
        }
        // play130 QA only: STILWATER_LUA130=<lua statements> runs once as a script thread at mission time STILWATER_LUA130_AT (s,
        // default 5) - jumps to a retail mission step (e.g. tss02.lua:234-239 drop-off) for HUD / GPS captures. Unset = nothing.
        if let Ok(code) = std::env::var("STILWATER_LUA130") {
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            let at: f64 = std::env::var("STILWATER_LUA130_AT").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(5.0);
            if self.host.time() >= at && !DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
                let r = self.host.load_source("qa130", &format!("function qa130_fn()\n{code}\nend")).and_then(|_| self.host.spawn("qa130_fn", vec![]));
                log::info!("play130 lua130 qa at {at}: {code} -> {r:?}");
            }
        }
        self.flush_spawns();
        self.host.tick(dt as f64);
        self.flush_spawns();
        { // mission34: surface Lua thread errors in the live log (they only reached the headless report).
            let errs = self.host.errors();
            for e in errs.iter().skip(self.err_seen) { log::warn!("mission34: script error in {}: {e}", self.info.name); }
            self.err_seen = errs.len();
        }
        let mut s = self.st.borrow_mut();
        // Cutscene placeholder clock; fade in at its end.
        if let Some(c) = &mut s.cutscene {
            c.t += dt;
            if c.t >= c.duration {
                log::info!("mission: cutscene {} done", c.name);
                s.cutscene = None;
                s.fade = 1.0;
                s.fade_target = 0.0;
                s.fade_rate = 1.0 / POST_CUTSCENE_FADE;
            }
        }
        if s.fade != s.fade_target {
            let step = s.fade_rate * dt;
            s.fade = if s.fade < s.fade_target { (s.fade + step).min(s.fade_target) } else { (s.fade - step).max(s.fade_target) };
        }
        if let Some(h) = &mut s.help {
            h.2 -= dt;
            if h.2 <= 0.0 {
                s.help = None;
            }
        }
        // fix154 SEAT132 (#154 v2): a party member was left outside the player's too-small car -> the mission's retail find-car help
        // (keys VERIFIED in the retail scripts: tss02.lua:147 tss02_find_car 'Get into a 4-door car', vk08.lua:162 vk08_find_car).
        // GUESSED trigger: each time it happens (retail: once from the script after the cop tail starts).
        if crate::mission::actors::car128::FIND132.swap(false, std::sync::atomic::Ordering::Relaxed) {
            let key = format!("{}_find_car", self.info.name.to_ascii_lowercase());
            if ["tss02_find_car", "vk08_find_car"].contains(&key.as_str()) {
                log::info!("seat132: help {key} (party member left outside the player's car)");
                s.help = Some((key, Vec::new(), HELP_SECONDS));
            }
        }
        drop(s);
        self.handle_end();
    }

    fn handle_end(&mut self) {
        if self.end_handled {
            return;
        }
        let Some(outcome) = self.outcome() else { return };
        self.end_handled = true;
        let mut calls = vec![self.info.cleanup_fn.clone()];
        if outcome == Outcome::Success {
            calls.push(self.info.success_fn.clone());
            if super::comp110::rew112_on() && let Some(i) = self.st.borrow().info.as_ref() { (self.info.cash, self.info.respect) = (i.cash, i.respect); } // rew112: mission_change_reward
            let (cash, respect) = (self.info.cash, self.info.respect);
            self.st.borrow_mut().commands.push(Command::Reward { cash, respect });
        }
        {
            let mut s = self.st.borrow_mut();
            for c in calls.into_iter().filter(|c| !c.is_empty()) {
                s.spawn_queue.push((c, vec![]));
            }
            s.cutscene = None;
            s.fade_target = 0.0;
            s.fade_rate = 2.0;
        }
        self.flush_spawns();
        // Run the cleanup / success threads to completion now (they do not wait).
        for _ in 0..4 {
            self.host.tick(0.0);
        }
        self.flush_spawns();
    }

    fn flush_spawns(&mut self) {
        let q = std::mem::take(&mut self.st.borrow_mut().spawn_queue);
        for (f, args) in q {
            let args: Vec<Value> = args
                .into_iter()
                .filter_map(|a| self.host.lua().create_string(&a).ok().map(Value::String))
                .collect();
            if let Err(e) = self.host.spawn(&f, args) {
                log::warn!("mission: start thread {f}: {e}");
            }
        }
    }

    fn dispatch_triggers(&mut self) {
        let mut s = self.st.borrow_mut();
        let defs = s.defs.clone();
        let player = s.player;
        let dead = s.player_dead;
        let names: Vec<String> = s.triggers.keys().cloned().collect();
        let mut fire = Vec::new();
        for n in names {
            let Some(def) = defs.trigger(&n) else { continue };
            let inside = !dead && defs.trigger_contains(def, player);
            let t = s.triggers.get_mut(&n).expect("listed");
            let was = t.inside;
            t.inside = inside;
            let just = std::mem::take(&mut t.just_enabled);
            if !t.enabled {
                continue;
            }
            if inside && (!was || just) {
                if let Some(cb) = t.enter_cb.clone().filter(|c| !c.is_empty()) {
                    fire.push((cb, def.name.clone(), "enter"));
                }
            } else if !inside && was && !just {
                if let Some(cb) = t.exit_cb.clone().filter(|c| !c.is_empty()) {
                    fire.push((cb, def.name.clone(), "exit"));
                }
            }
        }
        for (cb, trig, what) in fire {
            log::info!("mission: trigger {trig} {what} -> {cb}");
            s.trace.push(format!("[{what} {trig} -> {cb}]"));
            s.spawn_queue.push((cb, vec!["#PLAYER#".into(), trig]));
        }
    }

    /// Commands emitted since the last call.
    pub fn take_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.st.borrow_mut().commands)
    }

    /// mission35: the in-game effect on a marked NPC (icon_red = kill, icon_green = protect/acquire ...).
    pub fn npc_fx35(&self, name: &str) -> Option<String> {
        self.st.borrow().npc_fx.get(&k(name)).cloned()
    }

    /// mission37: the current scripted drive of `vehicle` is vehicle_pathfind_navmesh (off-road: straight, no roads).
    pub fn path_navmesh37(&self, vehicle: &str) -> bool {
        self.st.borrow().navmesh37.contains(&k(vehicle))
    }

    /// mission37: retail turn_invulnerable(name, true) is in force for this actor / vehicle.
    /// loot125: retail character_hide'd (play119 hidden119).
    pub fn hidden125(&self, name: &str) -> bool { self.st.borrow().hidden119.contains(&k(name)) }

    /// play140 #199 STRIP140: the script took the player's weapons (retail inv_item_remove_all).
    pub fn strip140(&self) -> bool {
        self.st.borrow().strip140
    }

    pub fn invuln37(&self, name: &str) -> bool {
        on37() && self.st.borrow().invuln37.contains(&k(name))
    }

    /// mission50: retail turn_invulnerable = no damage except from the player (vk08.lua:276). lc05's KILL targets
    /// (lc05.lua:285 turn_invulnerable(.., true) + on_death lc05_required_kill) and vk05's ambush crew (vk05.lua:362
    /// on_death vk05_ambush_failure + on_damage .5) are both 'invulnerable' and both die to the player. So the bot must
    /// not kill an invulnerable NPC only when its on_death callback fails the mission (or, for a car, its driver's does).
    /// STILWATER_MISSION50=0: s49 (every invulnerable NPC).
    pub fn nokill50(&self, name: &str) -> bool {
        if !on50() { return self.invuln37(name); }
        let s = self.st.borrow();
        let fail = |n: &str| s.invuln37.contains(&k(n)) && s.death_cbs.get(&k(n)).is_some_and(|c| c.to_ascii_lowercase().contains("fail"));
        fail(name) || fail(&format!("{name}_driver"))
    }

    pub fn view(&self) -> MissionView {
        let s = self.st.borrow();
        let pos = |n: &String| s.defs.nav(n).map(|v| (n.clone(), v.pos));
        MissionView {
            objective: s.objective.clone(),
            help: s.help.as_ref().map(|h| (h.0.clone(), h.1.clone())),
            help_left: s.help.as_ref().map_or(0.0, |h| h.2), // hud33
            objective_from_help: s.objective_from_help, // hud33
            waypoint: s.waypoint.as_ref().and_then(|w| pos(&w.1).or_else(|| if gps130_on() { s.veh_where(&w.1).or_else(|| s.char_where(&w.1)).map(|p| (w.1.clone(), p)) } else { None })), // play130 GPS130: retail waypoint_add takes vehicles / characters too (wr01 wr04 wr09 tss03)
            minimap: s.minimap.iter().filter_map(pos).collect(),
            minimap_icon130: s.minimap.iter().filter(|n| pos(n).is_some()).map(|n| s.minimap_icon130.get(&k(n)).cloned().unwrap_or_default()).collect(), // play130
            ingame: s.ingame.iter().filter_map(pos).collect(),
            npc_markers: s // play16
                .npc_markers
                .iter()
                .filter_map(|n| s.actors.get(n).filter(|a| a.alive).map(|a| (n.clone(), a.pos)))
                .collect(),
            npc_icons126: if m3fix126_on() { s.npc_markers.iter().filter(|n| !s.hidden119.contains(*n))
                .filter_map(|n| s.actors.get(n).filter(|a| a.alive).map(|a| (a.pos, s.npc_icon126.get(n).cloned().unwrap_or_default()))).collect() } else { Vec::new() }, // mission126
            ingame_fx: s // markers27
                .ingame
                .iter()
                .filter_map(|n| s.defs.nav(n).map(|v| (v.pos, s.ingame_fx.get(n).cloned().unwrap_or_else(|| "?".into()))))
                .collect(),
            npc_fx: s // markers27
                .npc_fx
                .iter()
                // play119 #52: an arrow rides on its character - none while the character is hidden or a cutscene plays
                .filter(|(n, _)| !mark119_on() || (s.cutscene.is_none() && !s.hidden119.contains(*n)))
                .filter_map(|(n, fx)| s.actors.get(n).filter(|a| a.alive).map(|a| (a.pos, fx.clone())))
                .collect(),
            fade: s.fade,
            cutscene: s.cutscene.clone(),
            outcome: s.outcome.clone(),
            veh_markers: s.veh_marked.iter().filter_map(|n| s.veh_where(n).map(|p| (n.clone(), p))).collect(), // mission33
        }
    }

    /// Ordered native calls (registered natives only) and trigger events.
    pub fn trace(&self) -> Vec<String> {
        self.st.borrow().trace.clone()
    }

    /// mission34: live speed (m/s) of a mission vehicle / the player's car ('#PLAYER#').
    pub fn report_vehicle_speed(&mut self, vehicle: &str, mps: f32) {
        self.st.borrow_mut().veh_speed34.insert(k(vehicle), mps);
    }

    /// stop137: the script asked to stop the player's car (vehicle_stop('#PLAYER#')).
    pub fn stop137(&self) -> bool { self.st.borrow().stop137 }
    pub fn clear_stop137(&mut self) { self.st.borrow_mut().stop137 = false; }

    /// mission34: the running hud timer (ms left), for the HUD.
    pub fn timer34(&self) -> Option<f64> {
        self.st.borrow().timer34.as_ref().map(|t| t.0.max(0.0))
    }

    pub fn errors(&self) -> Vec<String> {
        self.host.errors()
    }

    /// mission33: live position of a mission vehicle (exe, every frame while it exists).
    /// mission35: a kill-marked vehicle (map_act_kill / Icon_lg_d).
    pub fn veh_kill35(&self, vehicle: &str) -> bool {
        self.st.borrow().veh_icon35.get(&k(vehicle)).is_some_and(|i| i == "map_act_kill" || i == "icon_lg_d")
    }
    /// mission40: NPCs the script seated in a vehicle (seats35) with that vehicle's position.
    /// mission47 (bot): the car a seated NPC sits in, when the script waits for that car's destruction
    /// (vk07 Warren: on_vehicle_destroyed / on_damage on vk07_car_warren, vk07.lua:406 - killing Warren himself does nothing).
    pub fn seat_car_cb47(&self, actor: &str) -> Option<(String, Vec3)> {
        let s = self.st.borrow();
        if s.death_cbs.get(&k(actor)).is_some_and(|c| !c.is_empty()) { return None; } // his own death matters (vk05 chauffeur)
        let (_, v, _) = s.seats35.get(&k(actor))?;
        let cb = s.vehicle_destroy_cbs.get(v).is_some_and(|c| !c.is_empty()) || s.damage_cbs.get(v).is_some_and(|c| !c.is_empty());
        if !cb || s.vehicle_destroyed.contains(v) { return None; }
        s.veh_where(v).map(|p| (v.clone(), p))
    }
    /// sweep47 p6: attached vehicles (child, parent, slot) that are not destroyed.
    /// mission51b: (vehicle, infinite mass, explosion damage multiplier) set by the script.
    pub fn mods51(&self) -> Vec<(String, bool, f32)> {
        self.st.borrow().mods51.iter().map(|(v, (m, e))| (v.clone(), *m, *e)).collect()
    }
    pub fn attach47(&self) -> Vec<(String, String, i32)> {
        let s = self.st.borrow();
        s.attach47.iter().filter(|(c, (p, _))| !s.vehicle_destroyed.contains(*c) && !s.vehicle_destroyed.contains(p)).map(|(c, (p, sl))| (c.clone(), p.clone(), *sl)).collect()
    }
    /// mission47 (bot): live mission cars the script counts hits on (on_take_damage) - wr09's carrier cars.
    pub fn dmg_cars47(&self) -> Vec<(String, Vec3)> {
        let s = self.st.borrow();
        s.take_damage_cbs35.iter().filter(|(v, cb)| !cb.is_empty() && s.attach47.contains_key(*v) && !s.vehicle_destroyed.contains(*v))
            .filter_map(|(v, _)| s.veh_pos.get(v).map(|p| (v.clone(), *p))).collect()
    }
    /// mission47 (bot): the mission car the player rides as passenger / gunner.
    pub fn ride47(&self) -> Option<String> { self.st.borrow().ride47.as_ref().map(|r| r.0.clone()) }
    /// sweep47 p3: take the pending 'player sits in this car' request.
    pub fn take_seat47(&mut self) -> Option<String> { self.st.borrow_mut().seat47.take() }
    /// sweep47 p4: pending teleport_vehicle requests (vehicle, position, yaw).
    pub fn tp47(&self) -> Vec<(String, Vec3, f32)> {
        self.st.borrow().tp47.iter().map(|(v, (p, y))| (v.clone(), *p, *y)).collect()
    }
    pub fn tp47_done(&mut self, v: &str) { self.st.borrow_mut().tp47.remove(v); }
    /// vk154 TAIL154: the radar rings of the running distance display: (target position, close radius, far radius).
    pub fn tail_rings154(&self) -> Option<(Vec3, f32, f32)> {
        let s = self.st.borrow();
        let t = s.tail154.as_ref()?;
        s.tail_where154(&t.target).map(|p| (p, t.close, t.far))
    }
    /// vk154 TAIL154 (bot): a tail with a 'too close' rule is running: (target position, close, far).
    pub fn tail_rule154(&self) -> Option<(Vec3, f32, f32)> {
        { let s = self.st.borrow(); if s.tail_cbs154[0].is_empty() || s.tail154.as_ref().is_none_or(|t| t.too_close < 1.0) { return None; } }
        self.tail_rings154()
    }
    /// sweep47 p5 (bot): distance meter target position + warn distance.
    pub fn follow47(&self) -> Option<(String, Vec3, f32)> {
        let s = self.st.borrow();
        let (n, w) = s.dist47.clone()?;
        s.char_where(&n).map(|p| (n, p, w))
    }
    /// mission47 (bot): living actors the script measured the player against in the last 2 s, with their positions.
    /// mission49 (bot): the racing opponents' cars that are not destroyed, with their positions.
    pub fn race49(&self) -> Vec<(String, Vec3)> {
        let s = self.st.borrow();
        s.race49.iter().filter(|v| !s.vehicle_destroyed.contains(*v)).filter_map(|v| s.veh_where(v).map(|p| (v.clone(), p))).collect()
    }
    /// mission49 (bot): live actors an on_detection callback still waits on, with their positions.
    pub fn detect_pending49(&self) -> Vec<(String, Vec3)> {
        let s = self.st.borrow();
        s.detect_cbs48.keys().filter_map(|n| s.actors.get(n).filter(|a| a.alive).map(|a| (n.clone(), a.pos))).collect()
    }
    pub fn dist_polled47(&self) -> Vec<(String, Vec3)> {
        let s = self.st.borrow();
        s.dist_poll47.iter().filter(|(_, t)| t.elapsed().as_secs_f32() < 2.0)
            // seated NPCs count dead or alive (lc09 Angelo, killed by the bot in the mansion, npc_revive'd into his car)
            .filter(|(n, _)| s.seats35.contains_key(*n) || s.actors.get(*n).is_none_or(|a| a.alive))
            .filter_map(|(n, _)| s.char_where(n).map(|p| (n.clone(), p))).collect()
    }
    /// car131 NPC131 QA (env STILWATER_NPC131_QA_EXIT only, mission_bot33): what the script's vehicle_exit(actor) does to a seated NPC.
    pub fn qa_unseat131(&self, actor: &str) -> bool {
        let mut s = self.st.borrow_mut();
        s.vehicle_occupants.retain(|_, who| !who.eq_ignore_ascii_case(actor));
        s.seats35.remove(&k(actor)).is_some()
    }
    /// car131 NPC131 (#157/#161): NPCs the script seated (seats35): (actor lower case, vehicle lower case, seat 0 = driver).
    pub fn seats131(&self) -> Vec<(String, String, usize)> {
        self.st.borrow().seats35.values().map(|(n, v, st)| (n.to_ascii_lowercase(), v.to_ascii_lowercase(), *st)).collect()
    }
    pub fn seated40(&self) -> Vec<(String, Vec3)> {
        let s = self.st.borrow();
        s.seats35.values().filter_map(|(n, v, _)| s.veh_where(v).map(|p| (n.to_ascii_lowercase(), p))).collect()
    }
    /// mission35: live (or start nav) position of a mission vehicle.
    /// mission50: this NPC's on_death callback fails the mission (vk06b_driver = Gat -> vk06b_fail_gat_death).
    pub fn death_fails50(&self, name: &str) -> bool {
        self.st.borrow().death_cbs.get(&k(name)).is_some_and(|c| c.to_ascii_lowercase().contains("fail"))
    }
    /// mission50: the script's vehicle was destroyed (its kill marker can stay: lc06_VictorCar until 'lose Victor').
    pub fn destroyed50(&self, vehicle: &str) -> bool { self.st.borrow().vehicle_destroyed.contains(&k(vehicle)) }
    /// mission50: the player sits in a car the script watches with on_vehicle_exit (lc04_trojan_truck: lc04_exit_truck
    /// nags 'use the truck'; lc04_factory_gate returns unless the player drives it, lc04.lua:252) -> reach triggers in it.
    pub fn exit_watched_near50(&self, ppos: Vec3) -> bool {
        let names: Vec<String> = self.st.borrow().vehicle_exit_cbs.iter().filter(|(_, c)| !c.is_empty()).map(|(v, _)| v.clone()).collect();
        names.iter().any(|v| self.veh_pos35(v).is_some_and(|p| (p - ppos).length() < 5.0))
    }
    pub fn veh_pos35(&self, vehicle: &str) -> Option<Vec3> {
        self.st.borrow().veh_where(vehicle)
    }
    /// mission35: the exe saw `object` take damage from `attacker`: wake its on_take_damage callback.
    pub fn report_take_damage35(&mut self, object: &str, attacker: &str) -> bool {
        let mut s = self.st.borrow_mut();
        let Some(cb) = s.take_damage_cbs35.get(&k(object)).cloned().filter(|c| !c.is_empty()) else { return false };
        s.spawn_queue.push((cb, vec![object.to_owned(), attacker.to_owned()]));
        true
    }
    /// mission35: the hud bars that are on: (type, label key, fraction 0..1).
    pub fn bars35(&self) -> Vec<(String, String, f32)> {
        self.st.borrow().bars35.iter().filter(|b| b.0).map(|b| {
            let f = if b.4 > b.3 { ((b.5 - b.3) / (b.4 - b.3)).clamp(0.0, 1.0) } else { 0.0 };
            (b.1.clone(), b.2.clone(), f)
        }).collect()
    }
    /// vk154 TAIL154: vehicle_speed_override of a scripted car, m/s (None = no override / switch off).
    pub fn speed154(&self, vehicle: &str) -> Option<f32> {
        // the stop order (speed 0, lc02) is seen working = default ON (STILWATER_SPEED154=0 = off); slower speeds (tss03/04, wr01,
        // wr08, lc10) are not seen yet = only with STILWATER_SPEED154=1.
        static MODE: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
        let mode = *MODE.get_or_init(|| std::env::var("STILWATER_SPEED154").map_or(2, |v| if v.trim() == "1" { 1 } else { 0 }));
        if mode == 0 { return None; }
        self.st.borrow().speed38.get(&k(vehicle)).copied().filter(|s| mode == 1 || *s < 0.5)
    }
    /// mission36: vehicles the script is driving: (name, next point, last point?, stop at goal). A path whose seated
    /// driver (seat 0, script-placed) died fails at once (vk05 limo stops when the bot kills the chauffeur).
    pub fn paths36(&self) -> Vec<(String, Vec3, bool, bool)> {
        let mut s = self.st.borrow_mut();
        // mission47: vk05's chauffeur gets out, the bot kills him, the script seats him again in seat 1 and drives on
        // (vk05.lua:563-568): the limo drove away with nobody alive inside and the bot jumped into a traffic car. Now:
        // all script-seated NPCs of the car (any seat) dead -> the path fails.
        let dead_in = |s: &St, v: &str| if on47() {
            let mut seated = s.seats35.values().filter(|(_, vv, _)| vv == v).peekable();
            seated.peek().is_some() && seated.all(|(n, ..)| s.actors.get(&k(n)).is_some_and(|a| !a.alive))
        } else {
            s.seats35.values().any(|(n, vv, st)| vv == v && *st == 0 && s.actors.get(&k(n)).is_some_and(|a| !a.alive))
        };
        let dead: Vec<String> = s.paths36.iter().filter(|(v, p)| p.2 == 0 && dead_in(&*s, v)).map(|(v, _)| v.clone()).collect();
        for v in dead { if let Some(p) = s.paths36.get_mut(&v) { p.2 = 2; log::info!("mission36: path of {v} failed (driver dead)"); } }
        s.paths36.iter().filter(|(_, p)| p.2 == 0 && !p.0.is_empty()).map(|(v, p)| (v.clone(), p.0[0], p.0.len() == 1, p.1)).collect()
    }
    /// mission36: the exe reached the next point of `vehicle`'s path (state 1 when it was the last).
    pub fn path36_reached(&mut self, vehicle: &str) {
        let mut s = self.st.borrow_mut();
        if let Some(p) = s.paths36.get_mut(&k(vehicle)) {
            if !p.0.is_empty() { p.0.remove(0); }
            if p.0.is_empty() { p.2 = 1; log::info!("mission36: {vehicle} reached the end of its path"); }
        }
    }
    /// mission36: the path cannot go on (player took the car, car wrecked): state 2.
    pub fn path36_fail(&mut self, vehicle: &str) {
        if let Some(p) = self.st.borrow_mut().paths36.get_mut(&k(vehicle)) { if p.2 == 0 { p.2 = 2; log::info!("mission36: path of {vehicle} failed"); } }
    }
    /// mission38: vehicles the script wants chasing / fleeing: (name, target position (chase) or None (flee),
    /// allow ram, speed override m/s). A chase whose seat-0 driver died, or whose target is unknown, is dropped.
    pub fn chases38(&self) -> Vec<(String, Option<Vec3>, bool, Option<f32>)> {
        if !on38() { return Vec::new(); }
        let mut s = self.st.borrow_mut();
        let driver_dead = |s: &St, v: &str| s.seats35.values().any(|(n, vv, st)| vv == v && *st == 0 && s.actors.get(&k(n)).is_some_and(|a| !a.alive));
        let dead: Vec<String> = s.chase38.keys().chain(s.flee38.iter()).filter(|v| s.vehicle_destroyed.contains(*v) || driver_dead(&*s, v)).cloned().collect();
        for v in dead { if s.chase38.remove(&v).is_some() || s.flee38.remove(&v) { log::info!("mission38: chase/flee of {v} ended (driver dead / car destroyed)"); } }
        let mut out: Vec<_> = s.chase38.iter().filter_map(|(v, (t, ram))| s.char_where(t).map(|p| (v.clone(), Some(p), *ram, s.speed38.get(v).copied()))).collect();
        out.extend(s.flee38.iter().map(|v| (v.clone(), None, false, s.speed38.get(v).copied())));
        out
    }
    /// mover185: the player drives `vehicle` himself: the chase / flee order of its old driver is over.
    pub fn chase_end185(&mut self, vehicle: &str) {
        if !super::mover185::on() { return; }
        let (mut s, v) = (self.st.borrow_mut(), k(vehicle));
        if s.chase38.remove(&v).is_some() | s.flee38.remove(&v) { log::info!("mover185: chase/flee of {v} ended (the player drives it)"); }
    }
    /// mission38: teleport_vehicle_notoriety_pos requests not yet placed (the exe calls noto38_done once placed).
    pub fn noto38(&self) -> Vec<String> {
        if !on38() { return Vec::new(); }
        self.st.borrow().noto38.iter().cloned().collect()
    }
    pub fn noto38_done(&mut self, vehicle: &str) {
        let mut st = self.st.borrow_mut();
        st.noto38.remove(&k(vehicle));
        if noto171_on() { st.noto171.remove(&k(vehicle)); st.noto171_done.insert(k(vehicle)); } // fix171 NOTO171
    }
    /// mission38: the player position the script sees.
    pub fn player_pos38(&self) -> Vec3 { self.st.borrow().player }
    /// sr1mis76: live hit points of a mission car (exe, vehicles33).
    pub fn report_vehicle_hp76(&mut self, vehicle: &str, hp: (f32, f32)) {
        self.st.borrow_mut().veh_hp76.insert(k(vehicle), hp);
    }
    /// sr1mis76: mission cars whose hit points the script polled in the last 2 s (bot: damage them, wr01 truck).
    /// sr1mis77: pending hit point writes on mission cars (name, new max, new current) - vehicles33 applies them.
    pub fn take_hp77(&mut self) -> Vec<(String, Option<f32>, Option<f32>)> { std::mem::take(&mut self.st.borrow_mut().hp77) }
    /// hp108 (bot): the car the script shows a damage indicator for (wr01: damage the semi under 96 %).
    pub fn dmg_ind108(&self) -> Option<String> { self.st.borrow().dmg_ind108.clone() }
    /// dmg118: the retail damage indicator to draw: (label key, bar fill 0..1). The fill is the target's live health fraction
    /// mapped so min_percent = empty (ug_lib.lua: "min_percent: what percent we want to consider 'empty' for the bar").
    /// None when off, or the target car is destroyed / the target character is dead.
    pub fn dmg118(&self) -> Option<(String, f32)> {
        let s = self.st.borrow();
        let (who, min, label) = s.dmg118.as_ref()?;
        if s.vehicle_destroyed.contains(who) { return None; }
        let f = if let Some(a) = s.actors.get(who) {
            if !a.alive { return None; }
            1.0 // GUESSED: no live character hit points here (lc07 Victor) -> full until dead
        } else if let Some((c, m)) = s.veh_hp76.get(who) {
            if *c <= 0.0 { return None; }
            c / m.max(1.0)
        } else { 1.0 };
        let bar = if *min < 1.0 { ((f - min) / (1.0 - min)).clamp(0.0, 1.0) } else { 0.0 };
        Some((label.clone(), bar))
    }
    pub fn hp_polled76(&self) -> Vec<String> {
        self.st.borrow().hp_poll76.iter().filter(|(_, t)| t.elapsed().as_secs_f32() < 2.0).map(|(n, _)| n.clone()).collect()
    }
    pub fn report_vehicle_pos(&mut self, vehicle: &str, pos: Vec3) {
        self.st.borrow_mut().veh_pos.insert(k(vehicle), pos);
    }
    /// mission33: script vehicle_show (true) / vehicle_hide (false) per vehicle (lower case).
    pub fn vehicle_vis(&self) -> HashMap<String, bool> {
        self.st.borrow().veh_vis.clone()
    }
    /// mission33: how often the script called native `name` so far (bot: is it polling for a car?).
    pub fn call_count(&self, name: &str) -> u64 {
        self.host.call_counts().get(name).copied().unwrap_or(0)
    }

    pub fn stubbed(&self) -> Vec<String> {
        self.host.stubbed()
    }

    pub fn live_threads(&self) -> Vec<String> {
        self.host.live_threads()
    }

    /// Is the named trigger enabled (for markers / tests)?
    pub fn trigger_enabled(&self, name: &str) -> bool {
        self.st.borrow().triggers.get(&k(name)).is_some_and(|t| t.enabled)
    }
}

/// Register the mission natives. Every registered native is traced.
fn install_natives(host: &ScriptHost, st: &Rc<RefCell<St>>) -> mlua::Result<()> {
    // Triggers known from the defs start in their .cts enabled state.
    {
        let mut s = st.borrow_mut();
        let defs = s.defs.clone();
        for (n, t) in &defs.triggers {
            s.triggers.insert(n.clone(), TrigState { enabled: !t.disabled, ..Default::default() });
        }
    }
    let reg = |name: &'static str, f: Box<dyn Fn(&Lua, &mut St, &MultiValue) -> mlua::Result<MultiValue>>| {
        let st = st.clone();
        host.register(name, move |lua, a| {
            let mut s = st.borrow_mut();
            s.trace(name, &a);
            f(lua, &mut s, &a)
        })
    };

    // s15-tss01_fail / play16: sr-script's default returns 1000.0 for distance polls, so
    // tss01's 35 m church leash failed 5 s after the fight began. Measure from the
    // mission player (or a reported actor) to the parsed navpoint.
    reg(
        "get_dist_char_to_nav",
        Box::new(|_, s, a| {
            let who = s_arg(a, 0);
            let from = if who.eq_ignore_ascii_case("#PLAYER#") {
                Some(s.player)
            } else if on35() {
                s.char_where(&who) // mission35: seated NPCs ride with their vehicle
            } else {
                s.actors.get(&k(&who)).map(|x| x.pos)
            };
            let nav = s_arg(a, 1);
            let d = match (from, s.nav_pos(&nav)) {
                (Some(f), Some((p, _))) => (f - p).length(),
                _ => 1000.0,
            };
            ret(Value::Number(d as f64))
        }),
    )?;

    // ---- no-ops (logged in the trace)
    for n in [
        "set_mission_author",
        "cellphone_remove",
        "persona_override_persona_start",
        "hood_set_owner",
        "mission_set_next_props_req",
        "radio_post_event",
        "set_debug_game_paused",
        "load_chunk_do",
        "letterbox_fade_in",
        "letterbox_fade_out",
        "mission_force_notoriety", "notoriety_reset_vehicle_count",
        "notoriety_set_desired_vehicle_count", "on_dismiss", "on_purchase",
        "shop_set_open_at_night", "shop_unlock",
        "theft_unlock", "tutorial_lock", "tutorial_unlock", "unlockable_unlock", // comp110: unlockable_unlock is real below (=0 no-op)
        "vehicle_stop", "voice_block", "add_marker_navpoint",
        "add_marker_trigger", "remove_marker_navpoint",
        "remove_marker_trigger",
        "confessionals_allow_free_one", "display_vehicle_help_message", "thread_kill",
    ] {
        // mission47: thread_kill is real in sr-script (host.rs:223, removes the thread from the scheduler); this no-op
        // overrode it, so killed retail threads ran on (wr08_monitor_player failed wr08 'left car too long' while the
        // player sat in the gunner seat, wr08.lua:240). STILWATER_MISSION47=0 = no-op again.
        if n == "thread_kill" && on47() { continue; }
        if n == "unlockable_unlock" && super::comp110::on() { continue; }
        if n == "confessionals_allow_free_one" && crate::fnf120::on() { continue; } // play120: real below
        reg(n, Box::new(|_, _, _| none()))?;
    }
    // gang178: how many gang response cars the script wants (read by gang178.rs)
    reg("notoriety_set_desired_vehicle_count", Box::new(|_, _, a| { crate::gang178::set_desired178(&s_arg(a, 0), Some(n_arg(a, 1).unwrap_or(0.0).clamp(0.0, 8.0) as u8)); none() }))?;
    reg("notoriety_reset_vehicle_count", Box::new(|_, _, a| { crate::gang178::set_desired178(&s_arg(a, 0), None); none() }))?;
    // play120 #86: retail confessionals_allow_free_one(bool) (tss01a.lua:262/271): the next Forgive and Forget is free.
    if crate::fnf120::on() {
        reg("confessionals_allow_free_one", Box::new(|_, _, a| { crate::fnf120::set_free_one(b_arg(a, 0)); none() }))?;
    }
    // avs18: retail audio natives return (handle, play_time). ug_lib's audio_play* wrappers compare
    // `handle > 0` and `delay(play_time)` when blocking, so nil crashed tss01a.lua:156 (ug_lib.lua:366).
    // Handle -1 = "not tracked": blocking callers then wait play_time (estimate from the voice-line length
    // is not known here: 2.5 s, typical SR1 mission bark), non-blocking callers continue at once.
    // The request is queued for the exe (take_voice_lines) to play the cue if it can.
    for (n, char_arg) in [
        ("audio_play_for_character_do", Some(1usize)),
        ("audio_play_for_navpoint_do", Some(1)),
        ("audio_play_for_mesh_do", Some(1)),
        ("audio_play_for_mover_do", Some(1)),
        ("audio_play_for_cellphone_do", None),
        ("audio_play_persona_line_do", Some(0)),
        ("audio_play_do", None),
    ] {
        reg(
            n,
            Box::new(move |_, s, a| {
                let cue = s_arg(a, if n == "audio_play_persona_line_do" { 1 } else { 0 });
                let who = char_arg.map(|i| s_arg(a, i)).unwrap_or_default();
                let ty = s_arg(a, if char_arg.is_some() && n != "audio_play_persona_line_do" { 2 } else { 1 });
                if n == "audio_play_for_mover_do" && super::mover185::sound(&cue, &who) { return Ok(MultiValue::from_iter([Value::Number(-1.0), Value::Number(2.5)])); } // mover185
                // talk188: a real handle while mvoice119 runs (not for the call: ug_lib.lua ignores its result)
                let h188 = if n == "audio_play_for_cellphone_do" || cue.is_empty() { None } else { crate::mvoice119::reserve188() };
                // voice167 #304: the call's conversation line (ug_lib audio_play_for_cellphone arg 5 'conv_name', VERIFIED) was never
                // queued (only the ring cue); persona lines carry a tag so the exe resolves the character's persona.
                if crate::voice167::on() && n == "audio_play_for_cellphone_do" {
                    let (r, iv) = (n_arg(a, 1).unwrap_or(1.0).max(0.0) as f32, n_arg(a, 2).unwrap_or(1.0).max(0.0) as f32);
                    s.voice_lines.push((cue, String::new(), format!("cell167:{r}:{iv}")));
                    let conv = s_arg(a, 4);
                    if !conv.is_empty() { s.voice_lines.push((conv, s_arg(a, 5), format!("cellconv167:{}", (r * iv).min(10.0)))); }
                } else if crate::voice167::on() && n == "audio_play_persona_line_do" {
                    s.voice_lines.push((cue, who, crate::mvoice119::tag188(h188, "persona167")));
                } else {
                    s.voice_lines.push((cue, who, crate::mvoice119::tag188(h188, &ty)));
                } // voice167
                s.next_audio_handle += 1;
                // mission47: the phone call's begin / end callbacks (ug_lib.lua:267 args 8 + 9, registered with
                // cellphone_register) never ran: vk04a_cellphone enables the church trigger (vk04a.lua:391-432) -> the
                // bot never got a marker after the station. Player answers at once (retail auto-answers mission calls,
                // GUESSED); begin after the rings (num_rings x ring_interval), end 6 s later (GUESSED call length).
                if n == "audio_play_for_cellphone_do" && on47() {
                    let rings = n_arg(a, 1).unwrap_or(1.0).max(0.0) as f32 * n_arg(a, 2).unwrap_or(1.0).max(0.0) as f32;
                    let (b, e) = (s_arg(a, 7), s_arg(a, 8));
                    log::info!("mission47: cellphone call {} ({}) -> begin '{b}' end '{e}' in {:.1} s", s_arg(a, 4), s_arg(a, 5), rings.min(10.0) + 6.0);
                    if !b.is_empty() { s.delayed34.push((rings.min(10.0), b, vec![])); }
                    if !e.is_empty() { s.delayed34.push((rings.min(10.0) + 6.0, e, vec![])); }
                }
                if let Some(h) = h188 { return Ok(MultiValue::from_iter([Value::Number(h as f64), Value::Number(2.5)])); } // talk188
                // Handle numbers are never polled as playing (audio_is_playing -> false), so -1 keeps
                // blocking callers on the delay(play_time) path, like retail when the line is not loaded.
                Ok(MultiValue::from_iter([Value::Number(-1.0), Value::Number(2.5)]))
            }),
        )?;
    }
    reg("audio_is_playing", Box::new(|_, _, a| ret(Value::Boolean(crate::mvoice119::playing188(n_arg(a, 0).unwrap_or(0.0) as i64)))))?; // avs18 // talk188
    for n in ["audio_stop", "audio_stop_do"] { reg(n, Box::new(|_, _, a| { crate::mvoice119::stop188(n_arg(a, 0).unwrap_or(0.0) as i64); none() }))?; } // talk188
    // phone188: ug_lib.lua audio_play_for_cellphone_force (VERIFIED names)
    reg("cell_phone_animate_start_do", Box::new(|_, _, _| { crate::phone188::set_script(true); none() }))?;
    reg("cell_phone_animate_stop_do", Box::new(|_, _, _| { crate::phone188::set_script(false); none() }))?;
    for n in ["audio_update_mover_pos", "audio_fade_out", "audio_set_volume"] {
        reg(n, Box::new(|_, _, _| none()))?; // avs18
    }
    reg(
        "mission_debug",
        Box::new(|_, s, a| {
            let m = s_arg(a, 0);
            log::info!("mission_debug: {m}");
            s.debug.push(m);
            none()
        }),
    )?;

    // ---- mission registry
    reg(
        "mission_add_do",
        Box::new(|_, s, a| {
            let i = MissionInfo {
                name: s_arg(a, 0),
                unlock_fn: s_arg(a, 1),
                cleanup_fn: s_arg(a, 2),
                start_nav: s_arg(a, 3),
                start_fn: s_arg(a, 4),
                icon: s_arg(a, 5),
                cash: n_arg(a, 6).unwrap_or(0.0) as i64,
                respect: n_arg(a, 7).unwrap_or(0.0) as i64,
                success_fn: s_arg(a, 9),
            };
            s.info = Some(i);
            none()
        }),
    )?;
    reg(
        "mission_end_success",
        Box::new(|_, s, a| {
            if s.outcome.is_none() {
                log::info!("mission: {} success", s_arg(a, 0));
                s.outcome = Some(Outcome::Success);
            }
            none()
        }),
    )?;
    reg(
        "mission_end_failure",
        Box::new(|_, s, a| {
            if s.outcome.is_none() {
                s.outcome = Some(Outcome::Failure(s_arg(a, 1)));
            }
            none()
        }),
    )?;
    // mission35: tss05 (the finale) never calls mission_end_success (commented out in the shipped Lua): after
    // final_cutscene_2 it calls game_quit_to_main_menu. GUESSED: the story counts as finished there (end screen
    // + save), the return to the main menu itself is not done.
    if on35() {
        reg("game_quit_to_main_menu", Box::new(|_, s, _| {
            if s.outcome.is_none() {
                log::info!("mission35: game_quit_to_main_menu -> story finished (success, GUESSED no menu return)");
                s.outcome = Some(Outcome::Success);
            }
            none()
        }))?;
    }
    reg("is_mission_complete", Box::new(|_, _, _| ret(Value::Boolean(false))))?;
    // play17: tss01a has two retail start branches; normal retail is not the compressed prologue.
    reg("is_compressed_prologue", Box::new(|_, _, _| ret(Value::Boolean(false))))?;
    reg("mission_unlock", Box::new(|_, _, _| none()))?;
    // rew112: retail mission_change_reward(cash, respect) replaces the registered reward (tss01.lua:411 1000, 0 on the
    // win path = retail frame 'Canonized' $1,000).
    if super::comp110::rew112_on() {
        reg(
            "mission_change_reward",
            Box::new(|_, s, a| {
                let (c, r) = (n_arg(a, 0).unwrap_or(0.0) as i64, n_arg(a, 1).unwrap_or(0.0) as i64);
                log::info!("rew112: mission_change_reward cash {c} respect {r}");
                if let Some(i) = s.info.as_mut() { (i.cash, i.respect) = (c, r); }
                none()
            }),
        )?;
    }
    // comp110: tss01_success -> unlockable_unlock("00_city"), ("tss01"): queued for the UNLOCKED screens.
    if super::comp110::on() {
        reg(
            "unlockable_unlock",
            Box::new(|_, s, a| {
                let n = s_arg(a, 0);
                log::info!("comp110: unlockable_unlock {n}");
                if !n.is_empty() && !s.unlocks110.iter().any(|x| x.eq_ignore_ascii_case(&n)) {
                    s.unlocks110.push(n);
                }
                none()
            }),
        )?;
    }

    // ---- triggers and callbacks
    reg(
        "trigger_enable",
        Box::new(|_, s, a| {
            let t = s.triggers.entry(k(&s_arg(a, 0))).or_default();
            if !t.enabled && on38() { log::info!("mission38: trigger {} enabled", s_arg(a, 0)); } // mission38
            let t = s.triggers.entry(k(&s_arg(a, 0))).or_default();
            if !t.enabled {
                t.enabled = true;
                t.just_enabled = true;
            }
            none()
        }),
    )?;
    reg(
        "trigger_disable",
        Box::new(|_, s, a| {
            let t = s.triggers.entry(k(&s_arg(a, 0))).or_default();
            if t.enabled && on38() { log::info!("mission38: trigger {} disabled", s_arg(a, 0)); } // mission38
            t.enabled = false;
            t.just_enabled = false;
            none()
        }),
    )?;
    reg(
        "on_trigger",
        Box::new(|_, s, a| {
            let f = s_arg(a, 0);
            s.triggers.entry(k(&s_arg(a, 1))).or_default().enter_cb = (!f.is_empty()).then_some(f);
            none()
        }),
    )?;
    reg(
        "on_trigger_exit",
        Box::new(|_, s, a| {
            let f = s_arg(a, 0);
            s.triggers.entry(k(&s_arg(a, 1))).or_default().exit_cb = (!f.is_empty()).then_some(f);
            none()
        }),
    )?;
    reg(
        "on_mover_destroyed",
        Box::new(|_, s, a| {
            let f = s_arg(a, 0);
            let m = k(&s_arg(a, 1));
            if f.is_empty() {
                s.mover_cbs.remove(&m);
            } else {
                s.mover_cbs.insert(m, f);
            }
            none()
        }),
    )?;
    // s15-tss01_live: tss01 wave callbacks must fire on the first observed death.
    reg(
        "on_death",
        Box::new(|_, s, a| {
            let cb = s_arg(a, 0);
            let actor = k(&s_arg(a, 1));
            if cb.is_empty() { s.death_cbs.remove(&actor); } else { s.death_cbs.insert(actor, cb); }
            none()
        }),
    )?;
    // s15-tss01_live: preserve the retail damage callback seam for player/support hits.
    reg(
        "on_damage",
        Box::new(|_, s, a| {
            let cb = s_arg(a, 0);
            let actor = k(&s_arg(a, 1));
            let th = n_arg(a, 2).unwrap_or(0.0) as f32; // play16
            if cb.is_empty() {
                s.damage_cbs.remove(&actor);
                s.damage_thresh.remove(&actor);
            } else {
                s.damage_cbs.insert(actor.clone(), cb);
                s.damage_thresh.insert(actor, th);
            }
            none()
        }),
    )?;

    // ---- screen: fades, cutscenes, text, markers
    reg(
        "fade_out_do",
        Box::new(|_, s, a| {
            let d = n_arg(a, 0).unwrap_or(0.0) as f32;
            s.fade_target = 1.0;
            s.fade_rate = if d > 0.01 { 1.0 / d } else { 1000.0 };
            none()
        }),
    )?;
    for n in ["fade_in_do", "fade_in"] {
        reg(
            n,
            Box::new(|_, s, a| {
                let d = n_arg(a, 0).unwrap_or(0.0) as f32;
                s.fade_target = 0.0;
                s.fade_rate = if d > 0.01 { 1.0 / d } else { 1000.0 };
                none()
            }),
        )?;
    }
    reg("fade_get_percent", Box::new(|_, s, _| ret(Value::Number(s.fade as f64))))?;
    reg(
        "cutscene_play_do",
        Box::new(|_, s, a| {
            let name = s_arg(a, 0);
            // mission35: retail cutscene_play(name, group) - the exe creates `group` with the cutscene (ug_lib
            // cutscene_play passes it to cutscene_play_do; lc03_carnales, lc04_Group, vk05_Tanya_Group ... are
            // never create_group'ed by the scripts, yet character_show/add_marker_npc use their members).
            if on35() && let Some(Value::String(g)) = a.get(1) {
                let g = g.to_string_lossy().to_string();
                let gk = k(&g);
                let defs = s.defs.clone();
                let members = defs.group_members(&g);
                if !g.is_empty() && !members.is_empty() && !s.actors.values().any(|x| x.group == gk) {
                    log::info!("mission35: cutscene {name} creates group {g} ({} npcs)", members.len());
                    for h in members {
                        let pos = defs.nav(&h.start_nav).map(|n| n.pos).unwrap_or_default();
                        s.actors.insert(k(&h.name), ActorState { pos, alive: true, attacking: false, released: false, group: gk.clone() });
                        if crate::tss139::hide139_on() && gk == "tss01_fighters" { s.hidden119.insert(k(&h.name)); } // tss139 HIDE139 (#195): hidden until character_show
                    }
                    s.commands.push(Command::SpawnGroup(g));
                }
            }
            log::info!("mission: cutscene {name} (placeholder, {CUTSCENE_SECONDS} s)");
            s.cutscene = Some(Cutscene { name, t: 0.0, duration: CUTSCENE_SECONDS });
            none()
        }),
    )?;
    reg("cutscene_play_check_done", Box::new(|_, s, _| ret(Value::Boolean(s.cutscene.is_none()))))?;
    reg(
        "objective_text_do",
        Box::new(|_, s, a| {
            let args: Vec<String> = (1..3).map(|i| s_arg(a, i)).filter(|v| !v.is_empty()).collect();
            s.objective = Some((s_arg(a, 0), args));
            s.objective_from_help = false; // front23
            none()
        }),
    )?;
    reg(
        "objective_text_clear",
        Box::new(|_, s, _| {
            s.objective = None;
            none()
        }),
    )?;
    reg(
        "mission_help_table_do",
        Box::new(|_, s, a| {
            let key = s_arg(a, 0);
            let args: Vec<String> = (2..4).map(|i| s_arg(a, i)).filter(|v| !v.is_empty()).collect();
            // s23-mission_stall23: tss01a's first retail objective is encoded
            // only as mission_help_table("tss01a_buy_gun"); keep it after the
            // timed help band expires.
            // front23: generalised - retail tss01a..wr01 guide the player with mission_help_table only, so
            // the latest help line stays as the HUD objective until the script sets a real objective_text.
            let nag = n_arg(a, 1).is_some_and(|v| v == 0.0); // ug_lib: mission_help_table_nag passes 0
            if !nag && (s.objective.is_none() || s.objective_from_help) {
                s.objective = Some((key.clone(), args.clone()));
                s.objective_from_help = true;
            }
            s.help = Some((key, args, HELP_SECONDS));
            none()
        }),
    )?;
    reg(
        "waypoint_add",
        Box::new(|_, s, a| {
            s.next_waypoint += 1;
            let h = s.next_waypoint;
            s.waypoint = Some((h, s_arg(a, 0)));
            ret(Value::Integer(h))
        }),
    )?;
    reg(
        "waypoint_remove",
        Box::new(|_, s, a| {
            let h = n_arg(a, 0).map(|v| v as i64);
            if s.waypoint.as_ref().is_some_and(|w| Some(w.0) == h) {
                s.waypoint = None;
            }
            none()
        }),
    )?;
    reg(
        "minimap_icon_add_navpoint_do",
        Box::new(|_, s, a| {
            s.minimap_icon130.insert(k(&s_arg(a, 0)), s_arg(a, 1).to_ascii_lowercase()); // play130 MAPICON130
            s.minimap.insert(s_arg(a, 0));
            none()
        }),
    )?;
    reg(
        "minimap_icon_remove_navpoint",
        Box::new(|_, s, a| {
            s.minimap.remove(&s_arg(a, 0));
            none()
        }),
    )?;
    reg(
        "ingame_effect_add_navpoint",
        Box::new(|_, s, a| {
            s.ingame_fx.insert(s_arg(a, 0), fx_arg(a)); // markers27
            s.ingame.insert(s_arg(a, 0));
            none()
        }),
    )?;
    reg(
        "ingame_effect_remove_navpoint",
        Box::new(|_, s, a| {
            s.ingame.remove(&s_arg(a, 0));
            none()
        }),
    )?;
    // s23-mission_stall23: ug_lib marker helpers call these *_do natives.
    reg("minimap_icon_add_trigger_do", Box::new(|_, s, a| {
        let name = s_arg(a, 0);
        let nav = s.defs.trigger(&name).map(|t| t.start_nav.clone()).unwrap_or(name);
        s.minimap_icon130.insert(k(&nav), s_arg(a, 1).to_ascii_lowercase()); // play130 MAPICON130
        s.minimap.insert(nav);
        none()
    }))?;
    reg("minimap_icon_remove_trigger_do", Box::new(|_, s, a| {
        let name = s_arg(a, 0);
        s.minimap.remove(&name);
        if let Some(t) = s.defs.trigger(&name) { s.minimap.remove(&t.start_nav); }
        none()
    }))?;
    // mission126 #146 M3FIX126: ug_lib.lua:2536 remove_marker_trigger calls the NATIVE minimap_icon_remove_trigger (no _do wrapper,
    // unlike minimap_icon_add_trigger -> _do); it was unregistered -> sr-script stub -> the trigger's radar icon stayed forever
    // (tss02 enter_docks red square after 'Kill the three gang lieutenants', USER s125b shots 07/10).
    if m3fix126_on() {
        reg("minimap_icon_remove_trigger", Box::new(|_, s, a| {
            let name = s_arg(a, 0);
            s.minimap.remove(&name);
            if let Some(t) = s.defs.trigger(&name) { s.minimap.remove(&t.start_nav); }
            none()
        }))?;
    }
    reg("ingame_effect_add_trigger", Box::new(|_, s, a| {
        let name = s_arg(a, 0);
        let nav = s.defs.trigger(&name).map(|t| t.start_nav.clone()).unwrap_or(name);
        s.ingame_fx.insert(nav.clone(), fx_arg(a)); // markers27
        s.ingame.insert(nav);
        none()
    }))?;
    reg("ingame_effect_remove_trigger", Box::new(|_, s, a| {
        let name = s_arg(a, 0);
        s.ingame.remove(&name);
        if let Some(t) = s.defs.trigger(&name) { s.ingame.remove(&t.start_nav); }
        none()
    }))?;
    // s15-tss01_live: actor kill markers are consumed by the mission HUD adapter.
    reg(
        "add_marker_npc",
        Box::new(|_, s, a| { s.npc_markers.insert(k(&s_arg(a, 0))); none() }),
    )?;
    // mission44: vk01.lua:502 set_mission_item_callback("vk01_key_pickup") in the keyman's on_death (was a nil
    // auto-stub: 'Grab the key.' forever, job 4831). GUESSED drop point = last mission NPC death.
    // recruit167 (#305): party_allow_max_followers(bool) (vk01.lua:525 true after the warehouse door, :47 false in cleanup) was a
    // nil auto-stub. Retail (VERIFIED sub_824D81F0 / sub_824836E8): true = max followers 3 whatever the city share.
    if crate::recruit167::on() {
        crate::recruit167::set_allow_max(false);
        reg("party_allow_max_followers", Box::new(|_, _, a| { crate::recruit167::set_allow_max(b_arg(a, 0)); none() }))?;
    }
    // mission44: vk01.lua:497-498 / 538-539 on_recruit / on_dismiss(cb, ho).
    reg(
        "on_recruit",
        Box::new(|_, s, a| {
            let (cb, who) = (s_arg(a, 0), s_arg(a, 1));
            if !on44() { return none(); }
            if cb.is_empty() { s.recruit_cbs44.remove(&k(&who)); } else { s.recruit_cbs44.insert(k(&who), (cb, who)); }
            none()
        }),
    )?;
    reg(
        "on_dismiss",
        Box::new(|_, s, a| {
            let (cb, who) = (s_arg(a, 0), s_arg(a, 1));
            if cb.is_empty() { s.dismiss_cbs44.remove(&k(&who)); } else { s.dismiss_cbs44.insert(k(&who), cb); }
            none()
        }),
    )?;
    reg(
        "set_mission_item_callback",
        Box::new(|_, s, a| {
            let cb = s_arg(a, 0);
            if cb.is_empty() || !on44() { s.item44 = None; return none(); }
            let at = s.last_death44.unwrap_or(s.player);
            log::info!("mission44: set_mission_item_callback {cb} -> item at ({:.1},{:.1},{:.1})", at.x, at.y, at.z);
            s.item44 = Some((cb, at));
            none()
        }),
    )?;
    reg(
        "remove_marker_npc",
        Box::new(|_, s, a| { s.npc_markers.remove(&k(&s_arg(a, 0))); none() }),
    )?;
    // play16: ug_lib.lua's add_marker_npc/remove_marker_npc are Lua wrappers that override the
    // natives above; the real natives underneath are these.
    reg(
        "minimap_icon_add_npc_do",
        Box::new(|_, s, a| { s.npc_markers.insert(k(&s_arg(a, 0))); s.npc_icon126.insert(k(&s_arg(a, 0)), s_arg(a, 1).to_ascii_lowercase()); none() }), // mission126: + bitmap
    )?;
    // mission33: vehicle markers (the HUD / radar / bot find the mission car).
    for n in ["minimap_icon_add_vehicle_do", "ingame_effect_add_vehicle", "add_marker_vehicle"] {
        reg(n, Box::new(move |_, s, a| {
            s.veh_marked.insert(k(&s_arg(a, 0)));
            // mission35: remember the icon (kill vs protect/acquire vs location) - the minimap call wins.
            let icon = s_arg(a, 1).to_ascii_lowercase();
            if !icon.is_empty() && (n != "ingame_effect_add_vehicle" || !s.veh_icon35.contains_key(&k(&s_arg(a, 0)))) {
                s.veh_icon35.insert(k(&s_arg(a, 0)), icon);
            }
            none()
        }))?;
    }
    for n in ["minimap_icon_remove_vehicle", "ingame_effect_remove_vehicle", "remove_marker_vehicle"] {
        reg(n, Box::new(|_, s, a| { s.veh_marked.remove(&k(&s_arg(a, 0))); s.veh_icon35.remove(&k(&s_arg(a, 0))); none() }))?;
    }
    reg("vehicle_show", Box::new(|_, s, a| { s.veh_vis.insert(k(&s_arg(a, 0)), true); none() }))?; // mission33
    reg("vehicle_hide", Box::new(|_, s, a| { s.veh_vis.insert(k(&s_arg(a, 0)), false); none() }))?; // mission33
    for n in ["minimap_icon_remove_npc", "minimap_icon_remove_npc_do"] {
        reg(n, Box::new(|_, s, a| { s.npc_markers.remove(&k(&s_arg(a, 0))); none() }))?;
    }
    // markers27: retail kill / protect arrows over NPCs (icon_red / icon_green effects).
    reg("ingame_effect_add_npc", Box::new(|_, s, a| {
        let fx = fx_arg(a);
        // mission36: a protect/acquire arrow (icon_green) = an ally (vk05 Tanya, vk09 King): never hostile.
        if on36() && fx == "icon_green" { s.commands.push(Command::Friendly36(s_arg(a, 0))); }
        s.npc_fx.insert(k(&s_arg(a, 0)), fx);
        none()
    }))?;
    // mission36: retail set_dont_attack_me_on_sight_flag(npc, true) on the escort (vk05 Tanya before her marker
    // exists): she was made 'aware' by the 'friends nearby notice' rule when the bot shot the limo driver next to
    // her and then shot the player for 200 s instead of walking her path to the limo (vk05_tanya_path never ended).
    reg("set_dont_attack_me_on_sight_flag", Box::new(|_, s, a| {
        if on36() && b_arg(a, 1) { s.commands.push(Command::Friendly36(s_arg(a, 0))); }
        none()
    }))?;
    // mission37: retail turn_invulnerable(name, on) (vk05_ambush_stage: the ambush cars + crews are invulnerable,
    // 'Lose Troy's crew without killing them'; any death -> vk05_fail_saint_death). Was a no-op: the bot killed one.
    // ug_lib.lua:2069 wraps it: turn_invulnerable(name, ...) -> turn_invulnerable_do(name, arg[1] or false).
    for tn in ["turn_invulnerable", "turn_invulnerable_do"] {
    reg(tn, Box::new(|_, s, a| {
        let n = s_arg(a, 0);
        // mission50: the 2nd arg is NOT on/off: ug_lib.lua:2069 turn_invulnerable(name) with no arg calls
        // turn_invulnerable_do(name, false) and vk07.lua:420 uses that to protect Warren; vk08.lua:276 '--make invulnerable
        // except to the player' passes false; off is the separate turn_vulnerable(name) (vk07:197, vk08:473, wr09:296).
        // Meaning of the 2nd arg itself: GUESSED unknown (no effect here).
        let on = if on50() { true } else { b_arg(a, 1) };
        if on37() {
            if on { s.invuln37.insert(k(&n)); } else { s.invuln37.remove(&k(&n)); }
            s.commands.push(Command::Invuln37(n, on));
        }
        none()
    }))?;
    }
    // mission50: retail turn_vulnerable(name) ends turn_invulnerable.
    if on50() {
        reg("turn_vulnerable", Box::new(|_, s, a| {
            let n = s_arg(a, 0);
            s.invuln37.remove(&k(&n));
            s.commands.push(Command::Invuln37(n, false));
            none()
        }))?;
    }
    reg("ingame_effect_remove_npc", Box::new(|_, s, a| { s.npc_fx.remove(&k(&s_arg(a, 0))); none() }))?;
    reg("tutorial_start_do", Box::new(|_, _, _| none()))?;
    // mission35: hud bars. hud_bar_on(type, label key[, max]) on the current bar, set_range / set_value act on the
    // current bar (hud_bar_set_current_bar 0/1), hud_bar_off turns off the highest bar that is on (vk09 calls it twice).
    if on35() {
        reg("hud_bar_on", Box::new(|_, s, a| {
            let c = s.bar_cur35.min(1);
            let ty = s_arg(a, 0);
            let label = if a.len() > 1 { s_arg(a, 1) } else { ty.clone() };
            let max = n_arg(a, 2).map(|v| v as f32);
            let b = &mut s.bars35[c];
            *b = (true, ty, label, b.3, max.unwrap_or(if b.4 > b.3 { b.4 } else { 100.0 }), b.5);
            none()
        }))?;
        reg("hud_bar_off", Box::new(|_, s, _| {
            if let Some(b) = s.bars35.iter_mut().rev().find(|b| b.0) { b.0 = false; }
            none()
        }))?;
        reg("hud_bar_set_current_bar", Box::new(|_, s, a| { s.bar_cur35 = (n_arg(a, 0).unwrap_or(0.0) as usize).min(1); none() }))?;
        reg("hud_bar_set_range", Box::new(|_, s, a| {
            let c = s.bar_cur35;
            s.bars35[c].3 = n_arg(a, 0).unwrap_or(0.0) as f32;
            s.bars35[c].4 = n_arg(a, 1).unwrap_or(100.0) as f32;
            none()
        }))?;
        reg("hud_bar_set_value", Box::new(|_, s, a| { let c = s.bar_cur35; s.bars35[c].5 = n_arg(a, 0).unwrap_or(0.0) as f32; none() }))?;
        reg("hud_bar_get_value", Box::new(|_, s, _| ret(Value::Number(s.bars35[s.bar_cur35].5 as f64))))?;
    }
    // mission35: on_take_damage(callback, object): the exe reports hits (Mission::world_hits35); "" unregisters.
    // mission48: on_detection(cb, npc) was an auto-stub: vk08 'Get the Kings to chase you' (vk08.lua:136) waits for a
    // hideout guard to detect (or be hit by) the player. Fired from tick() when the player comes within DETECT48_M of
    // the live NPC (GUESSED: retail uses the NPC's perception cone/range, not decoded), once per registration.
    // mission49: RACE49_LUA reports the opponents it put on the track.
    reg("mission49_race_opponent", Box::new(|_, s, a| { let v = k(&s_arg(a, 0)); if !s.race49.contains(&v) { s.race49.push(v); } none() }))?;
    reg("mission49_race_clear", Box::new(|_, s, _| { s.race49.clear(); none() }))?;
    reg("on_detection", Box::new(|_, s, a| {
        let (cb, obj) = (s_arg(a, 0), k(&s_arg(a, 1)));
        // Live only for vk08 for now: wr02 racers (on_detection -> wr02_fail_driver), vk05 Tanya, vk07, tss03, lc05 use it
        // for stealth / hostility checks that need the real perception + team model (they complete with the stub).
        // mission49: also the missions where detection only switches the script to 'alert' (no failure): vk07_detection
        // (a guard stops the scripted fire at King, vk07.lua:661), tss03_fleechase (escort cops chase, tss03.lua:105),
        // lc05_deal_interrupted (lc05.lua:367). Still off: vk05 (Tanya; she rides in the player's limo and the script has
        // its own fov/los check, vk05.lua:578) and wr02 (fails the race; needs racing).
        let live49 = on49() && ["vk07_", "tss03_", "lc05_"].iter().any(|p| cb.starts_with(p));
        if on48() && (cb.starts_with("vk08_") || live49) { s.detect_cbs48.insert(obj, cb); } else { s.detect_cbs48.remove(&obj); } // mission49: + live49
        none()
    }))?;
    reg("on_take_damage", Box::new(|_, s, a| {
        let (cb, obj) = (s_arg(a, 0), k(&s_arg(a, 1)));
        if on35() && !cb.is_empty() { s.take_damage_cbs35.insert(obj, cb); } else { s.take_damage_cbs35.remove(&obj); }
        none()
    }))?;
    reg("is_player_in_vehicle", Box::new(|_, s, _| ret(Value::Boolean(s.player_in_vehicle))))?;
    reg("is_player_in_vehicle_q45", Box::new(|_, s, _| ret(Value::Boolean(s.player_in_vehicle))))?; // mission45 (chatter_q45)
    // s21-mission_stalls: vehicle queries must be stateful; returning the sr-script
    // default (nil/false) leaves tss02/lc02/vk01/wr01 in their first wait forever.
    reg("get_char_in_vehicle", Box::new(|lua, s, a| {
        let vehicle = k(&s_arg(a, 0));
        let seat = n_arg(a, 1).unwrap_or(0.0) as usize;
        // mission47: the player rides this car in this seat (passenger / gunner).
        if on47() && s.ride47.as_ref().is_some_and(|(v, st)| *v == vehicle && *st == seat) {
            return ret(Value::String(lua.create_string("#PLAYER#")?));
        }
        // mission35: an NPC the script seated (character_add_vehicle / vehicle_enter) - unless the player drives.
        if on35() {
            let player_in = s.vehicle_occupants.get(&vehicle).is_some_and(|w| w.eq_ignore_ascii_case("#PLAYER#"));
            if !(seat == 0 && player_in) && let Some((n, ..)) = s.seats35.values().find(|(_, v, st)| *v == vehicle && *st == seat) {
                let n = n.clone();
                trace76("get_char_in_vehicle", format!("{vehicle},{seat}"), format!("{n} (seats35)")); // sr1mis76
                return ret(Value::String(lua.create_string(&n)?));
            }
        }
        // mission34: passenger seats 1..3 = the party members riding with the player (they board with him).
        if on34() && seat >= 1 {
            let player_drives = s.vehicle_occupants.get(&vehicle).is_some_and(|w| w.eq_ignore_ascii_case("#PLAYER#"));
            let who = if player_drives { s.party34.iter().nth(seat - 1).cloned().unwrap_or_default() } else { String::new() };
            return ret(Value::String(lua.create_string(&who)?));
        }
        let occupant = s.vehicle_occupants.iter().find_map(|(v, who)| {
            (k(v) == vehicle && (seat == 0 || seat == 1)).then_some(who.clone())
        }).or_else(|| {
            // s23-mission_stall23: until Drive exposes the script handle, the
            // player still occupies seat zero of the active mission vehicle.
            // mission47: not for a live mission car - the exe reports the player entering it (vehicles33): vk05 counted the
            // player as the limo's driver while he sat in a traffic car 700 m away (Tanya 'abandoned', job 5230).
            (seat == 0 && s.player_in_vehicle && !(on47() && s.veh_pos.contains_key(&vehicle))).then(|| "#PLAYER#".to_owned())
        }).unwrap_or_default();
        trace76("get_char_in_vehicle", format!("{vehicle},{seat}"), occupant.clone()); // sr1mis76
        ret(Value::String(lua.create_string(&occupant)?))
    }))?;
    reg("inv_have_item", Box::new(|_, s, a| ret(Value::Boolean(s.inventory.contains(&k(&s_arg(a, 0)))))))?;
    reg("inv_item_add", Box::new(|_, s, a| { s.inventory.insert(k(&s_arg(a, 0))); arm154(s, a); none() }))?;
    // mission21: ug_lib's inv_have_item / inv_item_add call the _do natives (were auto-stubs: tss01a
    // never saw the bought gun).
    reg("inv_have_item_do", Box::new(|_, s, a| ret(Value::Boolean(s.inventory.contains(&k(&s_arg(a, 0)))))))?;
    reg("inv_item_add_do", Box::new(|_, s, a| { s.inventory.insert(k(&s_arg(a, 0))); arm154(s, a); none() }))?;
    reg("is_store_interface_open", Box::new(|_, s, _| ret(Value::Boolean(s.store_open))))?; // mission21
    // mission21: party_add / party_dismiss -> follower (retail: the NPC follows the player, rides along).
    for (n, add) in [("party_add", true), ("party_dismiss", false), ("party_add_do", true), ("party_dismiss_do", false)] {
        reg(
            n,
            Box::new(move |_, s, a| {
                // ug_lib passes the Lua 5.0 vararg table (`party_add_do(arg)`); the plain names take strings.
                let mut names = Vec::new();
                for v in a.iter() {
                    match v {
                        Value::String(x) => names.push(x.to_string_lossy().to_string()),
                        Value::Table(t) => {
                            for x in t.clone().sequence_values::<String>().flatten() {
                                names.push(x);
                            }
                        }
                        _ => {}
                    }
                }
                for who in names.into_iter().filter(|w| !w.starts_with('#')) {
                    if add { s.party34.insert(k(&who)); } else { s.party34.remove(&k(&who)); } // mission34
                    s.commands.push(if add { Command::PartyAdd(who) } else { Command::PartyDismiss(who) });
                }
                none()
            }),
        )?;
    }
    // mission34: party queries (were nil auto-stubs: lc04 `2-party_get_count()` killed the main thread).
    reg("notoriety_spawn_count", Box::new(|_, _, _| ret(Value::Integer(0))))?;
    reg("notoriety_get", Box::new(|_, s, a| ret(Value::Integer(s.notoriety.get(&k(&s_arg(a, 0))).copied().unwrap_or(0) as i64))))?;
    reg(
        "mission_start",
        Box::new(|_, s, a| {
            let n = k(&s_arg(a, 0));
            if !n.is_empty() {
                log::info!("mission: next mission {n} requested");
                s.next_mission = Some(n);
            }
            none()
        }),
    )?;
    for n in [
        "set_team", "npc_go_idle",
        "set_human_health", "set_ignore_ai_flag", // mission37: turn_invulnerable is real now (below)
        "player_controls_disable", "player_controls_enable", "character_ragdoll",
        "ambient_gang_spawn_disable", "ambient_gang_spawn_enable",
        "ambient_cop_spawn_disable", "ambient_cop_spawn_enable",
        "team_despawn",
        "character_slots_reserve_for_team", "character_slots_clear_reservations",
        "persona_override_persona_stop_all", "inv_item_remove_all",
    ] { reg(n, Box::new(|_, _, _| none()))?; }
    // play140 #199 STRIP140: retail inv_item_remove_all (ug_lib -> inv_item_remove_all_do(name)) takes the player's weapons
    // (tss01.lua:307 for the fist fight; given back by tss01_cleanup's inv_item_add(saved) = mission end here). Was a no-op.
    if crate::beat140::strip_on() {
        for n in ["inv_item_remove_all", "inv_item_remove_all_do"] {
            reg(n, Box::new(|_, s, a| {
                let who = s_arg(a, 0);
                if who.is_empty() || who.eq_ignore_ascii_case("#PLAYER#") { s.strip140 = true; log::info!("strip140: script inv_item_remove_all({who})"); }
                none()
            }))?;
        }
    }
    // play128 #60 PERSONA128: retail persona overrides (tss01a.lua:159 Troy's 'you hit someone / crashed' lines) were no-ops.
    if crate::persona128::on() {
        crate::persona128::clear();
        for (n, persona) in [("persona_override_persona_start", true), ("persona_override_persona_start_do", true), ("persona_override_human_start", false), ("persona_override_human_start_do", false)] {
            reg(n, Box::new(move |_, _, a| { crate::persona128::start(&s_arg(a, 0), persona, &s_arg(a, 1), &s_arg(a, 2)); none() }))?;
        }
        for n in ["persona_override_persona_stop", "persona_override_human_stop"] {
            reg(n, Box::new(|_, _, a| { crate::persona128::stop(Some(&s_arg(a, 0)), &s_arg(a, 1)); none() }))?;
        }
        for n in ["persona_override_persona_stop_all", "persona_override_human_stop_all"] {
            reg(n, Box::new(|_, _, a| { crate::persona128::stop(Some(&s_arg(a, 0)), ""); none() }))?;
        }
        reg("persona_override_remove_all", Box::new(|_, _, _| { crate::persona128::stop(None, ""); none() }))?;
    }

    // play119 #52: retail character_hide / character_show (tss01_cutscene2_lose hides the thugs, whose kill arrows stayed up).
    reg("character_hide", Box::new(|_, s, a| { s.hidden119.insert(k(&s_arg(a, 0))); none() }))?;
    reg("character_show", Box::new(|_, s, a| { s.hidden119.remove(&k(&s_arg(a, 0))); none() }))?;
    // scene22: ambient spawning state (persists across cutscenes until spawning_on, as in retail tss01).
    reg("spawning_on", Box::new(|_, s, _| { s.commands.push(Command::Spawning { peds: Some(true), cars: Some(true) }); none() }))?;
    reg("spawning_remove_all", Box::new(|_, s, _| { s.commands.push(Command::Spawning { peds: Some(false), cars: Some(false) }); none() }))?;
    reg("special_spawns_enable", Box::new(|_, _, a| { crate::gang175::special_enable176(b_arg(a, 0)); none() }))?; // gang176: street corner gangs
    reg("spawning_peds", Box::new(|_, s, a| { s.commands.push(Command::Spawning { peds: Some(b_arg(a, 0)), cars: None }); none() }))?;
    reg("spawning_cars", Box::new(|_, s, a| { s.commands.push(Command::Spawning { peds: None, cars: Some(b_arg(a, 0)) }); none() }))?;
    reg("spawning_vehicles", Box::new(|_, s, a| { s.commands.push(Command::Spawning { peds: None, cars: Some(b_arg(a, 0)) }); none() }))?;

    // ---- player and NPCs
    // mission53: retail npc_revive (lc09.lua:128 revives Angelo - killed by the player in the mansion - and seats him in
    // lc09_AngeloCar for the turret chase). Was an auto-stub: Angelo stayed dead -> 'path of lc09_angelocar failed (driver
    // dead)' -> the blocking vehicle_turret_base_to returned at once -> chase over in 13 s (scene12_6102).
    if on53() {
        reg("npc_revive", Box::new(|_, s, a| {
            let n = k(&s_arg(a, 0));
            if let Some(x) = s.actors.get_mut(&n) { x.alive = true; s.revive53.push(n.clone()); log::info!("mission53: npc_revive {n}"); }
            none()
        }))?;
    }
    reg(
        "is_dead",
        Box::new(|_, s, a| {
            let n = s_arg(a, 0);
            let dead = if n.eq_ignore_ascii_case("#PLAYER#") {
                s.player_dead
            } else {
                s.actors.get(&k(&n)).is_none_or(|x| !x.alive)
            };
            ret(Value::Boolean(dead))
        }),
    )?;
    reg(
        "vehicle_exit",
        Box::new(|_, s, a| {
            let vehicle = k(&s_arg(a, 0));
            if vehicle == "#player#" {
                s.player_in_vehicle = false;
                if on34() { s.commands.push(Command::PlayerExitVehicle34); } // mission34
            }
            s.vehicle_occupants.retain(|_, who| !who.eq_ignore_ascii_case(&s_arg(a, 0)));
            s.seats35.remove(&k(&s_arg(a, 0))); // mission35
            none()
        }),
    )?;
    // mission34: retail lc04 calls character_remove_vehicle("#PLAYER#") after the unload cutscene
    // (was a nil auto-stub: the player stayed in the truck).
    if on34() {
        reg("character_remove_vehicle", Box::new(|_, s, a| {
            let who = s_arg(a, 0);
            if who.eq_ignore_ascii_case("#PLAYER#") {
                s.ride47 = None; // mission47
                s.player_in_vehicle = false;
                s.commands.push(Command::PlayerExitVehicle34);
            }
            s.vehicle_occupants.retain(|_, w| !w.eq_ignore_ascii_case(&who));
            s.seats35.remove(&k(&who)); // mission35
            none()
        }))?;
    }
    // mission35: NPC seats. character_add_vehicle(char, vehicle, seat) puts a mission NPC in a seat at once;
    // get_dist_char_to_char was an auto-stub (1000 m: wr01 waited forever for 'within 100 m of the truck driver').
    if on35() {
        reg("character_add_vehicle", Box::new(|_, s, a| {
            let who = s_arg(a, 0);
            let v = k(&s_arg(a, 1));
            let seat = n_arg(a, 2).unwrap_or(0.0) as usize;
            if who.eq_ignore_ascii_case("#PLAYER#") {
                // sweep47 p3 (applied by mission47): wr08.lua:173 seats the player as Julius's driver; only flags were set,
                // the player stood on foot and the convoy left without him (job scene12_5310 wr08_reached).
                if on47() && seat == 0 { log::info!("sweep47: script seats the player in {v}"); s.seat47 = Some(v.clone()); s.ride47 = None; }
                if on47() && seat >= 1 {
                    log::info!("mission47: script seats the player in {v} seat {seat} (passenger / gunner ride)");
                    // mission50: really seat him (the exe makes him a passenger of the mission-driven car, vehicles33.rs).
                    if on50() { s.seat47 = Some(v.clone()); }
                    s.ride47 = Some((v, seat));
                    s.player_in_vehicle = true;
                    return none();
                }
                s.vehicle_occupants.insert(v, who);
                s.player_in_vehicle = true;
            } else {
                s.seats35.retain(|_, (_, vv, st)| !(*vv == v && *st == seat));
                s.seats35.insert(k(&who), (who, v, seat));
            }
            none()
        }))?;
        reg("get_dist_char_to_char", Box::new(|_, s, a| {
            // mission47: remember who the script measures the player against (vk07 waits for 'player within 12 m of
            // vk07_BenKing', vk07.lua:426, with no marker on him) - the test bot walks there when nothing else moves.
            if on47() {
                let (x, y) = (s_arg(a, 0), s_arg(a, 1));
                let other = if x.eq_ignore_ascii_case("#PLAYER#") { Some(y) } else if y.eq_ignore_ascii_case("#PLAYER#") { Some(x) } else { None };
                if let Some(o) = other && !o.eq_ignore_ascii_case("#PLAYER#") { s.dist_poll47.insert(k(&o), std::time::Instant::now()); }
            }
            let d = s.char_where(&s_arg(a, 0)).zip(s.char_where(&s_arg(a, 1))).map_or(1000.0, |(p, q)| (p - q).length() as f64);
            trace76("get_dist_char_to_char", format!("{},{}", s_arg(a, 0), s_arg(a, 1)), if d < 20.0 { "<20".into() } else if d >= 999.0 { "none".into() } else { ">=20".into() }); // sr1mis76
            ret(Value::Number(d))
        }))?;
    }
    // mission36: ug_lib.lua overrides `vehicle_enter` with a Lua wrapper that calls vehicle_enter_do and polls
    // vehicle_enter_check_done (0 = busy, 1 = done, 2 = failed). Both were nil auto-stubs, so the native below never
    // ran: vk05 looped `while get_char_in_vehicle("vk05_limo", 2) ~= "vk05_tanya"` forever (timer fail).
    for n in ["vehicle_enter", "vehicle_enter_do"] {
    if n == "vehicle_enter_do" && !on36() { continue; }
    reg(n, Box::new(|_, s, a| {
        let actor = s_arg(a, 0);
        let vehicle = k(&s_arg(a, 1));
        // mission35: an NPC boards at once (GUESSED instant; retail walks to the door) into the seat it asked for.
        if on35() && !actor.eq_ignore_ascii_case("#PLAYER#") {
            let seat = n_arg(a, 2).unwrap_or(0.0) as usize;
            s.seats35.retain(|_, (_, vv, st)| !(*vv == vehicle && *st == seat));
            s.seats35.insert(k(&actor), (actor.clone(), vehicle.clone(), seat));
            return none();
        }
        s.vehicle_occupants.insert(vehicle, actor.clone());
        if actor.eq_ignore_ascii_case("#PLAYER#") { s.player_in_vehicle = true; }
        none()
    }))?;
    }
    if on36() {
        reg("vehicle_enter_check_done", Box::new(|_, _, _| ret(Value::Integer(1))))?; // mission36: boarding is instant (GUESSED)
        // mission36: ug_lib wraps vehicle_pathfind_to / vehicle_turret_base_to (Lua) around these _do natives and
        // polls vehicle_pathfind_navmesh_check_done (0 busy, 1 done, 2 failed, 3 done). They were nil stubs: the
        // wrappers returned false at once - lc02 'while not vehicle_turret_base_to(truck ..)' spun forever, tss04 /
        // wr01 convoys never moved. Now the exe drives the car along the navpoints (vehicles33.rs, GUESSED speed).
        for (n, skip) in [("vehicle_pathfind_to_do", 1usize), ("vehicle_turret_base_to_do", 1), ("vehicle_pathfind_navmesh_do", 2)] {
            reg(n, Box::new(move |_, s, a| {
                let stop = b_arg(a, skip - 1);
                let veh = k(&s_arg(a, skip));
                let cnt = n_arg(a, skip + 2).unwrap_or(99.0) as usize;
                let mut navs: Vec<String> = Vec::new();
                match a.get(skip + 1) {
                    Some(Value::Table(t)) => { for i in 1..=cnt.min(if on50() { 256 } else { 64 }) { /* mission50: wr02 route has 100 points */ let v: mlua::Result<Value> = t.raw_get(i as i64); if let Ok(Value::String(x)) = v { navs.push(x.to_string_lossy().to_string()); } } }
                    Some(Value::String(x)) => navs.push(x.to_string_lossy().to_string()),
                    _ => {}
                }
                let pts: Vec<Vec3> = navs.iter().filter(|x| !k(x).eq(&veh)).filter_map(|x| s.nav_pos(x).map(|p| p.0)).collect();
                if pts.is_empty() || s.vehicle_destroyed.contains(&veh) || s.veh_where(&veh).is_none() { return ret(Value::Boolean(false)); }
                log::info!("mission36: {n} {veh} -> {navs:?} ({} points, stop {stop})", pts.len());
                // mission37: navmesh (off-road, lc02 'off-road pathing') drives stay straight; the others follow roads (ROAD37).
                if n == "vehicle_pathfind_navmesh_do" { s.navmesh37.insert(veh.clone()); } else { s.navmesh37.remove(&veh); }
                if on38() { s.chase38.remove(&veh); s.flee38.remove(&veh); } // mission38: a new path replaces a chase
                s.paths36.insert(veh, (pts, stop, 0));
                ret(Value::Boolean(true))
            }))?;
        }
        reg("vehicle_pathfind_navmesh_check_done", Box::new(|_, s, a| {
            let veh = k(&s_arg(a, 0));
            let st = if s.vehicle_destroyed.contains(&veh) { 2 } else { s.paths36.get(&veh).map_or(1, |p| if p.2 == 0 { 0 } else { p.2 }) };
            ret(Value::Integer(st as i64))
        }))?;
        reg("vehicle_stop", Box::new(|_, s, a| { // mission36: ends a scripted drive (state 1 = done)
            if let Some(p) = s.paths36.get_mut(&k(&s_arg(a, 0))) { if p.2 == 0 { p.0.clear(); p.2 = 1; } }
            if on38() { let v = k(&s_arg(a, 0)); s.chase38.remove(&v); s.flee38.remove(&v); } // mission38
            none()
        }))?;
        // hp108: retail ug_lib.lua:2432 defines vehicle_stop in Lua (calls vehicle_stop_do, then waits for speed 0), which
        // replaces the native above; vehicle_stop_do was a nil auto-stub -> the car never stopped and the caller hung
        // (wr01: semi under 96 % 'pulls over' -> kept driving to wr01_truck_reached_destination). Same stop as above.
        if hp108_on() {
            reg("vehicle_stop_do", Box::new(|_, s, a| {
                let v = k(&s_arg(a, 0));
                if let Some(p) = s.paths36.get_mut(&v) { if p.2 == 0 { p.0.clear(); p.2 = 1; } }
                if on38() { s.chase38.remove(&v); s.flee38.remove(&v); }
                if stop137_on() && v == "#player#" { s.stop137 = true; } // stop137: brake the player's real car
                log::info!("hp108: vehicle_stop_do {v}");
                none()
            }))?;
        }
    }
    // s21-mission_stalls: the mission Lua registers these callbacks and then waits
    // for the corresponding game event. The exe can feed the events through the
    // public report_* methods below; callbacks are queued on the normal scheduler.
    for (name, map) in [
        ("on_vehicle_enter", 0u8),
        ("on_vehicle_exit", 1u8),
        ("on_vehicle_destroyed", 2u8),
    ] {
        reg(name, Box::new(move |_, s, a| {
            let cb = s_arg(a, 0);
            let vehicle = k(&s_arg(a, 1));
            let target = match map {
                0 => &mut s.vehicle_enter_cbs,
                1 => &mut s.vehicle_exit_cbs,
                _ => &mut s.vehicle_destroy_cbs,
            };
            if cb.is_empty() { target.remove(&vehicle); } else { target.insert(vehicle, cb); }
            none()
        }))?;
    }
    for n in [
        "vehicle_chase", "vehicle_chase_do",
        "vehicle_disable_chase", "vehicle_disable_flee", "vehicle_speed_cancel",
        "vehicle_speed_override", "vehicle_should_obey_traffic", "vehicle_never_flatten_tires",
        "vehicle_supress_engine_audio", "vehicle_infinite_mass", "vehicle_add_ignore_obstacle_handle",
        "vehicle_remove_ignore_obstacle_handle", "vehicle_attach_trailer", "vehicle_attach_to_carrier",
        "vehicle_ignore_repulsors", "vehicle_set_smoke_and_fire_state", "vehicle_set_torque_multiplier",
        "vehicle_degrade_control", "vehicle_detonate", "vehicle_lights_on", "vehicle_flee",
        "teleport_vehicle",
    ] { reg(n, Box::new(|_, _, _| none()))?; }
    if on51() {
        // mission51b: vk06b.lua:203 vehicle_infinite_mass(chariot, true) + :242 vehicle_set_explosion_damage_multiplier(chariot, 0.6)
        // (were no-op / nil stubs; the chariot was shoved by rammers and blown up with the player inside).
        reg("vehicle_infinite_mass", Box::new(|_, s, a| {
            let v = k(&s_arg(a, 0));
            let on = b_arg(a, 1);
            log::info!("mission51b: vehicle_infinite_mass {v} {on}");
            s.mods51.entry(v).or_insert((false, 1.0)).0 = on;
            none()
        }))?;
        // ug_lib.lua:2268 wraps it: vehicle_set_explosion_damage_multiplier -> native vehicle_set_explosion_damage_modifer_do
        // (retail spelling); the wrapper overrode a native under the wrapper's name (never called, job audio12_5491).
        reg("vehicle_set_explosion_damage_modifer_do", Box::new(|_, s, a| {
            let v = k(&s_arg(a, 0));
            let m = n_arg(a, 1).unwrap_or(1.0).max(0.0) as f32;
            log::info!("mission51b: vehicle_set_explosion_damage_multiplier {v} {m}");
            s.mods51.entry(v).or_insert((false, 1.0)).1 = m;
            none()
        }))?;
    }
    if on47() {
        // sweep47 p4 (applied by mission47): retail teleport_vehicle(vehicle, navpoint) - lc10.lua:343 puts the turret car at
        // lc10_post_cut2; as a no-op it drove from its .cts start 1819 m away (job scene12_5311). 12 retail missions call it.
        reg("teleport_vehicle", Box::new(|_, s, a| {
            let v = k(&s_arg(a, 0));
            if let Some((p, yaw)) = s.nav_pos(&s_arg(a, 1)) {
                log::info!("sweep47: teleport_vehicle {v} -> {}", s_arg(a, 1));
                s.veh_pos.insert(v.clone(), p);
                s.tp47.insert(v, (p, yaw));
            }
            none()
        }))?;
        // sweep47 p5: distance_display_on(target, min, max, ?, warn) - remembered for the test bot (stay with the target).
        reg("distance_display_on", Box::new(|_, s, a| {
            let w = n_arg(a, 4).filter(|w| *w > 0.0).or(n_arg(a, 2).filter(|w| *w > 0.0)).unwrap_or(80.0) as f32;
            log::info!("sweep47: distance_display_on {} warn {w:.0} m", s_arg(a, 0));
            s.dist47 = Some((s_arg(a, 0), w));
            if tail154_on() { // vk154 (#284)
                let f = |i: usize| n_arg(a, i).unwrap_or(0.0) as f32;
                let t = Tail154 { target: s_arg(a, 0), too_close: f(1), too_far: f(2), close: f(3), far: f(4), state: 2 };
                log::info!("tail154: {t:?}");
                s.tail_cbs154 = Default::default(); // retail 822E1B30 clears the callbacks
                s.tail154 = Some(t);
            }
            none()
        }))?;
        reg("distance_display_off", Box::new(|_, s, _| { s.dist47 = None; if s.tail154.take().is_some() { log::info!("tail154: off"); } none() }))?;
        // vk154 TAIL154 (#284): were auto-stubs, so no tailing rule ever ran ("" clears one).
        if tail154_on() {
            for (i, n) in ["on_tailing_too_close", "on_tailing_close", "on_tailing_good", "on_tailing_far", "on_tailing_too_far"].into_iter().enumerate() {
                reg(n, Box::new(move |_, s, a| { s.tail_cbs154[i] = s_arg(a, 0); none() }))?;
            }
        }
        // sweep47 p6 (applied by mission47): wr09 loads 7 cars on Price's car carrier (wr09.lua:217-226); as no-ops they
        // stayed in the lot while Price drove off.
        reg("vehicle_attach_trailer", Box::new(|_, s, a| { s.attach47.insert(k(&s_arg(a, 1)), (k(&s_arg(a, 0)), -1)); none() }))?;
        reg("vehicle_attach_to_carrier", Box::new(|_, s, a| {
            s.attach47.insert(k(&s_arg(a, 0)), (k(&s_arg(a, 1)), n_arg(a, 2).unwrap_or(0.0) as i32));
            none()
        }))?;
        // mission47: on_mover_dislodged(cb, mover, dist) - vk06a 'Knock those pins off the pedestal' (vk06a.lua:68-121)
        // waits on it. Mover physics is not modelled: handled like on_mover_destroyed (the bot can then knock them).
        reg("on_mover_dislodged", Box::new(|_, s, a| {
            let (f, m) = (s_arg(a, 0), k(&s_arg(a, 1)));
            if f.is_empty() { s.mover_cbs.remove(&m); } else { s.mover_cbs.insert(m, f); }
            none()
        }))?;
    }
    if on38() {
        // mission38: ug_lib.lua:2138 wraps vehicle_chase(vehicle, target='#PLAYER#', exit_on_stop, allow_ram, lateral,
        // no_sirens) -> vehicle_chase_do(...); it was a nil / no-op, so vk05's ambush cars and lc02's Betsy cars sat
        // still. Now the exe drives the car after the target (vehicles33.rs chase38).
        for n in ["vehicle_chase", "vehicle_chase_do"] {
            reg(n, Box::new(|_, s, a| {
                let veh = k(&s_arg(a, 0));
                let t = s_arg(a, 1);
                let target = if t.is_empty() { "#PLAYER#".to_owned() } else { t };
                log::info!("mission38: vehicle_chase {veh} -> {target}");
                s.paths36.remove(&veh);
                s.flee38.remove(&veh);
                s.chase38.insert(veh, (target, b_arg(a, 3)));
                none()
            }))?;
        }
        // mission39: ug_lib.lua:2237 wraps vehicle_flee(car, from) -> vehicle_flee_do(car, from); the wrapper replaces
        // the exe's vehicle_flee, so only the _do name is ever called (vk05_car_withdraw: the ambush cars never
        // withdrew and kept hunting Tanya; the bot waited for them forever).
        for &n in if on39() { &["vehicle_flee", "vehicle_flee_do"][..] } else { &["vehicle_flee"][..] } { // mission39
        reg(n, Box::new(|_, s, a| {
            let veh = k(&s_arg(a, 0));
            log::info!("mission38: vehicle_flee {veh}");
            s.chase38.remove(&veh);
            s.paths36.remove(&veh);
            s.flee38.insert(veh);
            none()
        }))?;
        }
        reg("vehicle_speed_override", Box::new(|_, s, a| {
            let v = n_arg(a, 1).unwrap_or(0.0) as f32;
            s.speed38.insert(k(&s_arg(a, 0)), v / 2.237);
            none()
        }))?;
        reg("vehicle_speed_cancel", Box::new(|_, s, a| { s.speed38.remove(&k(&s_arg(a, 0))); none() }))?;
        // retail moves the car to a police-style spawn spot near the player (out of sight); the exe places it on a
        // road lane behind the player (vehicles33.rs). GUESSED distance 60-110 m.
        reg("teleport_vehicle_notoriety_pos", Box::new(|_, s, a| {
            let key = k(&s_arg(a, 0));
            // fix171 NOTO171 (#157): retail answers false until the car stands at the notoriety spot (tss02 / lc02 / vk06a loop
            // 'while not teleport..(car) do delay(2)'). Returning true at once let tss02.lua measure cop2 at the car's far start
            // nav in the same frame (> 150 m) and hide tss02_cop_car2 before it ever spawned. A request pending 3 s (GUESSED;
            // vk05 asks before vehicle_show, the car cannot be placed yet) answers true and stays queued.
            if noto171_on() {
                if s.noto171_done.remove(&key) { s.noto171.remove(&key); return ret(Value::Boolean(true)); }
                let first = *s.noto171.entry(key.clone()).or_insert_with(std::time::Instant::now);
                s.noto38.insert(key);
                return ret(Value::Boolean(first.elapsed().as_secs_f32() >= 3.0));
            }
            s.noto38.insert(key); ret(Value::Boolean(true))
        }))?;
    }
    reg("vehicle_get_num_seats", Box::new(|_, _, _| { /* follow129 SEATS129 (#62): the real seat count of the player's car (was always 4) */
        let n = crate::mission::actors::car128::PLAYER_SEATS129.load(std::sync::atomic::Ordering::Relaxed);
        ret(Value::Integer(if crate::mission::actors::car128::seats129_on() && n > 0 { n as i64 } else { 4 }))
    }))?;
    reg("is_vehicle_destroyed", Box::new(|_, s, a| ret(Value::Boolean(s.vehicle_destroyed.contains(&k(&s_arg(a, 0)))))))?;
    if !on38() { reg("teleport_vehicle_notoriety_pos", Box::new(|_, _, _| ret(Value::Boolean(true))))?; } // mission38
    reg("vehicle_pathfind_to", Box::new(|_, _, _| ret(Value::Boolean(true))))?;
    reg("vehicle_turret_base_to", Box::new(|_, _, _| ret(Value::Boolean(true))))?;
    // mission33: real distances (live engine position of the mission vehicle, else its start nav; 1000 = unknown).
    reg("get_dist_char_to_vehicle", Box::new(|_, s, a| {
        let d = s.char_where(&s_arg(a, 0)).zip(s.veh_where(&s_arg(a, 1))).map_or(1000.0, |(c, v)| (c - v).length() as f64);
        ret(Value::Number(d))
    }))?;
    reg("get_dist_vehicle_to_nav", Box::new(|_, s, a| {
        let d = s.veh_where(&s_arg(a, 0)).zip(s.nav_pos(&s_arg(a, 1))).map_or(1000.0, |(v, n)| (v - n.0).length() as f64);
        ret(Value::Number(d))
    }))?;
    reg(
        "teleport_do",
        Box::new(|_, s, a| {
            let n = s_arg(a, 0);
            let Some((pos, yaw)) = s.nav_pos(&s_arg(a, 1)) else {
                log::warn!("mission: teleport to unknown navpoint {}", s_arg(a, 1));
                return none();
            };
            if n.eq_ignore_ascii_case("#PLAYER#") {
                s.player = pos;
                s.commands.push(Command::TeleportPlayer { pos, yaw });
            } else if let Some(x) = s.actors.get_mut(&k(&n)) {
                x.pos = pos;
                s.commands.push(Command::TeleportActor { actor: n, pos, yaw });
            }
            none()
        }),
    )?;
    reg(
        "create_group_do",
        Box::new(|_, s, a| {
            let g = s_arg(a, 0);
            let defs = s.defs.clone();
            let members = defs.group_members(&g);
            if members.is_empty() {
                log::warn!("mission: group {g} has no humans in the .cts");
            }
            for h in members {
                let pos = defs.nav(&h.start_nav).map(|n| n.pos).unwrap_or_default();
                s.actors.insert(
                    k(&h.name),
                    ActorState { pos, alive: true, attacking: false, released: false, group: k(&g) },
                );
            }
            s.commands.push(Command::SpawnGroup(g));
            none()
        }),
    )?;
    reg("create_group_check_done", Box::new(|_, _, _| ret(Value::Boolean(true))))?;
    reg(
        "destroy_group",
        Box::new(|_, s, a| {
            let g = k(&s_arg(a, 0));
            s.actors.retain(|_, x| x.group != g);
            s.commands.push(Command::DestroyGroup(s_arg(a, 0)));
            none()
        }),
    )?;
    reg(
        "release_to_world",
        Box::new(|_, s, a| {
            let g = k(&s_arg(a, 0));
            let mut any = false;
            for x in s.actors.values_mut().filter(|x| x.group == g) {
                x.released = true;
                any = true;
            }
            if any {
                s.commands.push(Command::ReleaseGroup(s_arg(a, 0)));
            }
            // mission53: a released group's drivers stop their scripted chase (vk06b_maids: vehicle_chase(maidcar, chauffer,
            // allow_ram) then delay(60) + release_to_world - the maid car kept ramming the chariot to the end, scene12_6100).
            if on53() {
                let cars: Vec<String> = s.seats35.values().filter(|(n, _, st)| *st == 0 && s.actors.get(&k(n)).is_some_and(|x| x.group == g)).map(|(_, v, _)| k(v)).collect();
                for v in cars {
                    if s.chase38.remove(&v).is_some() | s.flee38.remove(&v) { log::info!("mission53: release_to_world {g}: chase/flee of {v} ended"); }
                }
            }
            none()
        }),
    )?;
    reg("human_check_resource_loaded", Box::new(|_, _, _| ret(Value::Boolean(true))))?;
    reg("human_is_ready", Box::new(|_, _, _| ret(Value::Boolean(true))))?;
    reg(
        "move_to_do",
        Box::new(|_, s, a| {
            let n = s_arg(a, 0);
            let ended = s.ended();
            let target = s.nav_pos(&s_arg(a, 1)).map(|p| p.0);
            let ok = match (s.actors.get(&k(&n)), target) {
                (Some(x), Some(t)) if x.alive && !x.released && !ended => {
                    let speed = n_arg(a, 2).unwrap_or(1.0) as f32;
                    s.commands.push(Command::MoveTo { actor: n, target: t, speed, fire: b_arg(a, 4) });
                    true
                }
                _ => false,
            };
            ret(Value::Boolean(ok))
        }),
    )?;
    reg(
        "move_to_check_done",
        Box::new(|_, s, a| {
            let target = s.nav_pos(&s_arg(a, 1)).map(|p| p.0);
            let done = match (s.actors.get(&k(&s_arg(a, 0))), target) {
                (Some(x), Some(t)) => {
                    if !x.alive || x.released || s.outcome.is_some() {
                        true
                    } else if x.attacking {
                        false
                    } else {
                        let d = Vec3::new(x.pos.x - t.x, 0.0, x.pos.z - t.z).length();
                        d <= ARRIVE_DIST
                    }
                }
                _ => true,
            };
            ret(Value::Boolean(done))
        }),
    )?;
    reg(
        "attack_do",
        Box::new(|_, s, a| {
            let n = s_arg(a, 0);
            let target = s_arg(a, 1);
            let ok = match s.actors.get_mut(&k(&n)) {
                Some(x) if x.alive => {
                    x.attacking = true;
                    true
                }
                _ => false,
            };
            if ok {
                s.commands.push(Command::Attack { actor: n, target });
            }
            ret(Value::Boolean(ok))
        }),
    )?;
    reg(
        "attack_check_done",
        Box::new(|_, s, a| {
            let attacker_dead = s.actors.get(&k(&s_arg(a, 0))).is_none_or(|x| !x.alive);
            let t = s_arg(a, 1);
            let target_dead =
                if t.eq_ignore_ascii_case("#PLAYER#") { s.player_dead } else { s.actors.get(&k(&t)).is_none_or(|x| !x.alive) };
            ret(Value::Boolean(attacker_dead || target_dead))
        }),
    )?;
    // patrol(fn, npc, ...): start fn(npc, ...) as a script thread.
    {
        let st = st.clone();
        host.register("patrol", move |lua, a| {
            st.borrow_mut().trace("patrol", &a);
            let mut it = a.into_iter();
            let Some(f) = it.next() else { return none() };
            let rest = lua.create_sequence_from(it)?;
            let tn: mlua::Function = lua.globals().raw_get("thread_new_do")?;
            tn.call::<MultiValue>((f, rest))
        })?;
    }

    // ---- notoriety
    let level = |a: &MultiValue| n_arg(a, 1).unwrap_or(0.0).clamp(0.0, 5.0) as u8;
    reg(
        "notoriety_set_max",
        Box::new(move |_, s, a| {
            let team = k(&s_arg(a, 0));
            s.notoriety.entry(team).or_insert(0);
            s.commands.push(Command::NotorietyMax { team: s_arg(a, 0), level: level(a) });
            none()
        }),
    )?;
    reg(
        "notoriety_set_min",
        Box::new(move |_, s, a| {
            let team = k(&s_arg(a, 0));
            s.notoriety.insert(team, level(a));
            s.commands.push(Command::NotorietyMin { team: s_arg(a, 0), level: level(a) });
            none()
        }),
    )?;
    // heli51: notoriety_set was a nil auto-stub -> lc08.lua:314 defense ramp (2 -> 5 police over 3 min) never ran.
    if heli51_notoset() {
        reg(
            "notoriety_set",
            Box::new(move |_, s, a| {
                let v = n_arg(a, 1).unwrap_or(0.0).clamp(0.0, 5.0) as f32;
                s.notoriety.insert(k(&s_arg(a, 0)), v.floor() as u8);
                s.commands.push(Command::NotorietySet51 { team: s_arg(a, 0), value: v });
                none()
            }),
        )?;
    }
    reg(
        "notoriety_reset",
        Box::new(|_, s, a| {
            s.notoriety.remove(&k(&s_arg(a, 0)));
            s.commands.push(Command::NotorietyReset { team: s_arg(a, 0) });
            none()
        }),
    )?;
    // mission34: registered last so they win over the no-op lists above.
    if on34() {
    // mission34: hud_timer_* (were nil auto-stubs: lc08 defense / lc03 / vk02 ... waited forever on the callback).
    reg("hud_timer_set_do", Box::new(|_, s, a| {
        let ms = n_arg(a, 0).unwrap_or(0.0).max(0.0);
        let cb = s_arg(a, 1);
        log::info!("mission34: hud timer {:.1} s -> {cb}", ms / 1000.0);
        s.timer34 = Some((ms, cb, false));
        none()
    }))?;
    // mission34: vehicle_detonate = the car is destroyed for the script (lc08 bomb car). GUESSED: no live explosion yet.
    reg("vehicle_detonate", Box::new(|_, s, a| {
        let v = s_arg(a, 0);
        let key = k(&v);
        log::info!("mission34: vehicle_detonate {v}");
        s.vehicle_destroyed.insert(key.clone());
        s.vehicle_occupants.remove(&key);
        if let Some(cb) = s.vehicle_destroy_cbs.get(&key).cloned().filter(|x| !x.is_empty()) { s.spawn_queue.push((cb, vec![v])); }
        none()
    }))?;
    // mission34: numeric queries that were nil auto-stubs (nil arithmetic killed vk09/vk02 threads).
    reg("notoriety_get_decimal", Box::new(|_, s, a| ret(Value::Number(s.notoriety.get(&k(&s_arg(a, 0))).copied().unwrap_or(0) as f64))))?;
    // GUESSED units mph (vk09 'speed >= 50' while fleeing, vk02 '< 40').
    // mission35: a parked car's solver jitter (a few cm/s) read as moving: vk05 waits `get_vehicle_speed("vk05_limo") > 0`
    // to end before Tanya walks over. Below 0.3 m/s = 0 (GUESSED: retail havok bodies sleep at rest).
    reg("get_vehicle_speed", Box::new(|_, s, a| {
        let v = s.veh_speed34.get(&k(&s_arg(a, 0))).copied().unwrap_or(0.0);
        let v = if on35() && v < 0.3 { 0.0 } else { v };
        // mission48: a hidden (removed) or destroyed car stops reporting speed - its last value stuck, so
        // `vehicle_stop("wr08_$v_julius_car")` (ug_lib.lua:2432 waits speed > 0) blocked the wr08 success branch forever.
        let key = k(&s_arg(a, 0));
        let v = if on48() && (s.veh_vis.get(&key) == Some(&false) || s.vehicle_destroyed.contains(&key)) { 0.0 } else { v }; // mission48
        ret(Value::Number(v as f64 * 2.237))
    }))?;
    // GUESSED hit points: no live damage model link yet (alive actor 100, vehicle 1000; dead/destroyed 0).
    for (n, cur) in [("get_current_hit_points", true), ("get_max_hit_points", false)] {
        reg(n, Box::new(move |_, s, a| {
            let who = k(&s_arg(a, 0));
            // sr1mis76: a live mission car: its vehdamage hit points, scaled to the script's max (set_max_hit_points).
            if on76() && !s.actors.contains_key(&who) && let Some((c, m)) = s.veh_hp76.get(&who).copied() {
                if cur { s.hp_poll76.insert(who.clone(), std::time::Instant::now()); }
                let max = s.veh_max76.get(&who).copied().unwrap_or(m);
                let hp = if s.vehicle_destroyed.contains(&who) && cur { 0.0 } else if cur { max * (c / m.max(1.0)) } else { max };
                return ret(Value::Number(hp as f64));
            }
            let hp = if let Some(x) = s.actors.get(&who) { if cur && !x.alive { 0.0 } else { 100.0 } }
                else if cur && s.vehicle_destroyed.contains(&who) { 0.0 } else { 1000.0 };
            if on76() && hp108_on() && hp == 1000.0 && !s.actors.contains_key(&who) { s.hp_fb108.insert(who.clone()); } // hp108
            ret(Value::Number(hp))
        }))?;
    }
    // sr1mis76: set_max_hit_points on a mission car = the max the script reads back (wr01 semi x1.5, carrier x10);
    // the live damage model keeps its own pool (GUESSED: the fraction carries over). set_current_hit_points on a car:
    // ignored (logged). Characters: unchanged (auto-stub).
    if on76() && hp108_on() {
        // hp108: remember the damage indicator target for the test bot (HUD meter itself not drawn; was the nil auto-stub too).
        reg("damage_indicator_on_do", Box::new(|_, s, a| {
            s.dmg_ind108 = Some(k(&s_arg(a, 0)));
            s.dmg118 = Some((k(&s_arg(a, 0)), n_arg(a, 1).unwrap_or(0.0) as f32, s_arg(a, 2))); // dmg118 (kept with =0 too: bot QA shots; drawing is gated)
            log::info!("hp108: damage_indicator_on_do {:?} dmg118 {:?}", s.dmg_ind108, s.dmg118);
            none()
        }))?;
        reg("damage_indicator_off", Box::new(|_, s, _| { s.dmg_ind108 = None; s.dmg118 = None; log::info!("dmg118: damage_indicator_off"); none() }))?; // dmg118
    }
    if on76() {
        reg("set_max_hit_points", Box::new(|_, s, a| {
            let who = k(&s_arg(a, 0));
            if !s.actors.contains_key(&who) && let Some(v) = n_arg(a, 1) { log::info!("sr1mis76: set_max_hit_points {who} {v:.0}"); s.veh_max76.insert(who.clone(), v as f32); let v = if hp108_on() && s.hp_fb108.contains(&who) { -(v as f32) / 1000.0 } else { v as f32 }; s.hp77.push((who, Some(v), None)); } // hp108: x of the fallback // sr1mis77: applied to the live car
            none()
        }))?;
        reg("set_current_hit_points", Box::new(|_, s, a| {
            let who = k(&s_arg(a, 0));
            if !s.actors.contains_key(&who) && let Some(v) = n_arg(a, 1) { log::info!("sr1mis77: set_current_hit_points {who} {v:.0} (live car)"); let v = if hp108_on() && s.hp_fb108.contains(&who) { -(v as f32) / 1000.0 } else { v as f32 }; s.hp77.push((who, None, Some(v))); } // hp108 // sr1mis77 (was: ignored)
            none()
        }))?;
    }
    // mission34: ug_lib retries these until they return true (`while not turn_to_char_do(..)`): the nil
    // auto-stub hung vk09's Stefan scene forever. The turn / action itself is not shown yet (GUESSED done at once).
    for n in ["turn_to_char_do", "turn_to_nav_do", "turn_to_orient_do", "play_action_do", "play_custom_action_do"] {
        reg(n, Box::new(|_, _, _| ret(Value::Boolean(true))))?;
    }
    // mission34: ug_lib's notoriety_spawn_count wrapper calls the _do native (nil broke lc06 church return).
    // GUESSED 0: live notoriety spawns are not counted per gang yet.
    reg("notoriety_spawn_count_do", Box::new(|_, _, _| ret(Value::Integer(0))))?;
    reg("on_collision", Box::new(|_, s, a| {
        let (cb, v) = (s_arg(a, 0), k(&s_arg(a, 1)));
        if cb.is_empty() { s.collision_cbs34.remove(&v); } else { s.collision_cbs34.insert(v, cb); }
        none()
    }))?;
    // mission34: tss03 train: the scripted train (mesh mover 'sr_city_train1') runs into the bus parked on the
    // tracks. No mover collision in the engine yet: report the hit to every on_collision vehicle 7 s after
    // the train starts (GUESSED timing; retail the mover's physics contact fires it).
    reg("mesh_mover_play_action", Box::new(|_, s, a| {
        let m = s_arg(a, 0);
        log::info!("mission34: mesh mover {m} action {}", s_arg(a, 1));
        if super::mover185::play(&m, &s_arg(a, 1)) { return none(); } // mover185: the real object moves (the train reports its own hits)
        if let Some(c) = s.defs.movers.get(&k(&m)).and_then(|d| d.chunk.clone()) { crate::doors::unlock152(&c); } // door152: the mover's locked door (vk01 key door) opens
        if m.to_ascii_lowercase().contains("train") {
            let cbs: Vec<String> = s.collision_cbs34.values().cloned().collect();
            for cb in cbs { if !s.delayed34.iter().any(|d| d.1 == cb) { s.delayed34.push((7.0, cb, vec!["30".into(), m.clone()])); } }
        }
        none()
    }))?;
    // mission34: ug_lib's vehicle_exit wrapper calls vehicle_exit_do (was a nil auto-stub: lc08 'too soon' truck
    // exit and the bomb-car exit never ejected the player).
    reg("vehicle_exit_do", Box::new(|_, s, a| {
        let who = s_arg(a, 0);
        if crate::beat140::exit_on() && !who.eq_ignore_ascii_case("#PLAYER#") && !who.is_empty() { crate::beat140::exit_pending_add(&who); } // play140 #202 EXIT140
        if !who.eq_ignore_ascii_case("#PLAYER#") && !who.is_empty() && std::env::var("STILWATER_EXIT140_QA").is_ok_and(|v| v.trim() == "1") { crate::beat140::exit_qa_start(&who); } // play140 QA only
        if who.eq_ignore_ascii_case("#PLAYER#") {
            s.player_in_vehicle = false;
            s.commands.push(Command::PlayerExitVehicle34);
        } else if on39() && let Some((_, v, _)) = s.seats35.remove(&k(&who)) && let Some(p) = s.veh_where(&v) {
            // mission39: an NPC boards instantly (seats35) but its actor stayed where it boarded: vk05 Tanya got out at
            // Friendly Fire while her actor still stood at the record studio, and move_to(vk05_location_two_entrance)
            // walked her ~450 m across town (130 s). Getting out puts her beside the car. GUESSED 2.5 m to the side.
            s.commands.push(Command::TeleportActor { actor: who.clone(), pos: p + Vec3::new(2.5, 0.0, 0.0), yaw: 0.0 });
        }
        s.vehicle_occupants.retain(|_, w| !w.eq_ignore_ascii_case(&who));
        ret(Value::Boolean(true))
    }))?;
    // play140 #202 EXIT140: retail ug_lib vehicle_exit polls this until the get-out is over (was an auto-stub = done at once).
    if crate::beat140::exit_on() {
        reg("vehicle_exit_check_done", Box::new(|_, _, a| { let who = s_arg(a, 0); ret(Value::Boolean(who.eq_ignore_ascii_case("#PLAYER#") || !crate::beat140::exit_pending(&who))) }))?;
    }
    // mission34: hood queries. GUESSED: the engine has no hood polygons yet -> the player always counts as
    // inside the asked hood / Saints turf (lc03 'stay in Saint's Row' failed after 20 s, lc02 waits for Playas turf).
    reg("is_player_in_hood", Box::new(|_, _, _| ret(Value::Boolean(true))))?;
    reg("get_current_hood_owner_by_position", Box::new(|lua, _, _| ret(Value::String(lua.create_string("Playas")?))))?;
    reg("hud_timer_stop", Box::new(|_, s, _| { s.timer34 = None; none() }))?;
    reg("hud_timer_pause", Box::new(|_, s, a| { let p = a.len() == 0 || b_arg(a, 0); if let Some(t) = &mut s.timer34 { t.2 = p; } none() }))?;
    reg("hud_timer_get_remainder", Box::new(|_, s, _| ret(Value::Number(s.timer34.as_ref().map_or(0.0, |t| t.0)))))?;
    reg("party_get_count", Box::new(|_, s, _| ret(Value::Integer(s.party34.len() as i64))))?;
    reg("is_in_party", Box::new(|_, s, a| ret(Value::Boolean(s.party34.contains(&k(&s_arg(a, 0)))))))?;
    reg("party_dismiss_all", Box::new(|_, s, _| {
        for who in std::mem::take(&mut s.party34) { s.commands.push(Command::PartyDismiss(who)); }
        none()
    }))?;
    // s35: value natives that were nil auto-stubs (nil compares/concats killed mission threads).
    // fov_check GUESSED -1 = target outside the viewer's FOV (no live sight cones yet): vk05 tanya_los
    // `fov_check(..) >= 0` errored on nil. Stealth detection therefore never fires.
    reg("fov_check", Box::new(|_, _, _| ret(Value::Number(-1.0))))?;
    // vk09 elevator: `while not mesh_mover_action_is_done("vk09_elevator1")` hung forever. GUESSED done at once.
    reg("mesh_mover_action_is_done", Box::new(|_, _, a| ret(Value::Boolean(super::mover185::is_done(&s_arg(a, 0))))))?; // mover185: real state, true for movers we do not have
    // mover185: were silent stubs
    reg("mesh_hide", Box::new(|_, _, a| { super::mover185::show(&s_arg(a, 0), false); none() }))?;
    reg("mesh_show", Box::new(|_, _, a| { super::mover185::show(&s_arg(a, 0), true); none() }))?;
    reg("mesh_mover_reset", Box::new(|_, _, a| { super::mover185::reset(&s_arg(a, 0)); none() }))?;
    reg("mesh_mover_stop_action", Box::new(|_, _, a| { super::mover185::stop(&s_arg(a, 0)); none() }))?;
    reg("mesh_mover_reset_to_action_start", Box::new(|_, _, a| { super::mover185::reset_to(&s_arg(a, 0), &s_arg(a, 1), false); none() }))?;
    reg("mesh_mover_reset_to_action_end", Box::new(|_, _, a| { super::mover185::reset_to(&s_arg(a, 0), &s_arg(a, 1), true); none() }))?;
    reg("get_dist_mover_to_nav", Box::new(|_, s, a| {
        let d = super::mover185::pos(&s_arg(a, 0)).zip(s.nav_pos(&s_arg(a, 1))).map_or(1000.0, |(m, n)| (m - n.0).length() as f64);
        ret(Value::Number(d))
    }))?;
    reg("get_dist_vehicle_to_mover", Box::new(|_, s, a| {
        let d = s.veh_where(&s_arg(a, 0)).zip(super::mover185::pos(&s_arg(a, 1))).map_or(1000.0, |(v, m)| (v - m).length() as f64);
        ret(Value::Number(d))
    }))?;
    // wr01 monitor_player: table key + string concat of the handle; nil killed the thread. Stable fake handle per name.
    reg("vehicle_get_handle", Box::new(|_, s, a| {
        let who = k(&s_arg(a, 0));
        let veh = s.vehicle_occupants.iter().find(|(_, w)| k(w) == who).map(|(v, _)| v.clone()).unwrap_or(who);
        let h = veh.bytes().fold(1469598103u64, |h, b| (h ^ b as u64).wrapping_mul(1099511628211)) & 0x7fff_ffff;
        ret(Value::Integer(h as i64))
    }))?;
    // vk05 912: hood name compare. GUESSED same as get_current_hood_owner_by_position (no hood polygons).
    reg("get_current_hood_by_position", Box::new(|lua, _, _| ret(Value::String(lua.create_string("Playas")?))))?;
    for n in ["npc_is_speaking", "human_voice_is_playing"] { reg(n, Box::new(|_, _, _| ret(Value::Boolean(false))))?; }
    }
    nat178_script::install(host, st)?; // mis178 NAT178 (after everything: it replaces nothing that works)
    Ok(())
}

/// play119 #52 (STILWATER_MARK119, default ON, =0 old): NPC kill/protect arrows (ingame_effect_add_npc) are not drawn
/// for character_hide'd actors or while a mission cutscene plays (retail: the effect is attached to the character;
/// tss01 lose/win cutscenes hide the thugs). Cutscene rule GUESSED (effects on hidden characters are not drawn).
pub(crate) fn mark119_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MARK119").as_deref() != Ok("0"))
}
