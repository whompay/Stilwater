// SPDX-License-Identifier: Apache-2.0
//! sr2story55: SR2 missions in SR2 mode: the retail mission Lua (plain text in patch.vpp_pc,
//! e.g. tss01.lua + ug_lib.lua) runs in sr-script's ScriptHost; natives that matter for what the
//! player sees (cutscene_play_do, teleport, mission_help_table_do, fades, mission end) feed `Io`,
//! which sr2_map.rs applies. Every other native is a logged stub (ScriptHost default).
//! Start: STILWATER_SR2_MISSION=tss01 (SR2 mode) or console `mission tss01`.

use glam::Vec3;
use mlua::{MultiValue, Value};
use sr_script::ScriptHost;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// What the script asked the world to do (taken by sr2_map each frame).
#[derive(Default, Debug)]
pub(crate) struct Io {
    /// lowercase navpoint name -> (game pos, yaw rad) from `<mission>.cts`
    pub navs: HashMap<String, (Vec3, f32)>,
    pub strings: HashMap<u32, String>,
    pub cutscene: Option<String>,
    pub cutscene_running: bool,
    pub cutscene_teleport: Option<String>,
    pub teleport: Option<(Vec3, f32)>,
    pub help: Option<(String, f32)>,
    pub fade: f64,
    pub ended: Option<bool>,
    /// dup80: retail spawning_vehicles(on) from the mission script (None = never called)
    pub spawn_cars80: Option<bool>,
    pub frame_time: f64,
    /// player feet, game space (set by sr2_map each frame)
    pub player: Vec3,
    /// cts characters: lowercase name -> (preset, variant, start nav, group)
    pub chars: HashMap<String, (String, String, String, String)>,
    /// characters the script made visible (group_create/show) and not yet spawned by the map
    pub spawn: Vec<String>,
    pub shown: std::collections::HashSet<String>,
    // ---- sr2mission57: mission world state the natives read/write
    pub actors: HashMap<String, Actor>,
    pub on_death: HashMap<String, String>,
    /// (callback, args) queued by natives / the world, spawned as threads after the tick
    pub fire: Vec<(String, Vec<String>)>,
    pub triggers: HashMap<String, Trig>,
    pub doors: HashMap<String, Door>,
    /// lowercase npc / trigger / nav name -> kill (red) or location (teal) marker
    pub markers: HashMap<String, bool>,
    pub dialog: Option<[String; 4]>,
    pub dialog_sel: i32,
    pub dialog_result: i32,
    pub objective: Option<String>,
    pub banner: Option<(String, f32)>,
    pub tod: Option<f32>,
    pub move_seq: i64,
    pub rng: u64,
    pub t: f32,
    /// lowercase -> original-case name (callbacks compare names case-sensitively in Lua)
    pub orig: HashMap<String, String>,
    /// QA autopilot (headless test; in game STILWATER_SR2_AUTO57=1)
    pub auto: bool,
    /// dialogue subtitle (voice_script text of the line the script plays; audio = sr2audio57)
    pub subtitle: Option<(String, f32)>,
    pub errs_seen: usize,
    // ---- sr2mission58
    /// cts $Path name (lowercase) -> its navs in order
    pub paths: HashMap<String, Vec<String>>,
    /// cts $Vehicle (lowercase) -> live state (game space)
    pub vehicles: HashMap<String, Veh>,
    /// the vehicle the player rides (vehicle_enter_teleport / _do)
    pub player_veh: Option<String>,
    /// lowercase mover name -> level-object bbox (game space, from its chunk)
    pub door_box: HashMap<String, (Vec3, Vec3)>,
    /// on_damage(cb, char, fraction): lowercase char -> (cb, health fraction)
    pub on_damage58: HashMap<String, (String, f32)>,
    /// last mission_set_checkpoint (retry restarts here)
    pub checkpoint: Option<String>,
    /// failure / death: seconds until the retry restart
    pub retry_t: Option<f32>,
    /// look69: completion screen COMPLETION_EXIT (2) after a failure = leave the mission (story64 drops it -> free roam)
    pub exit69: bool,
    pub success_cs: Option<String>,
    pub mission_name: String,
    /// player rides a moving vehicle: (game pos, yaw) for sr2_map this frame
    pub ride58: Option<(Vec3, f32)>,
    /// flow62: followers to restore at a checkpoint start (spawned at the player's first teleport)
    pub follow62: Vec<String>,
    /// story69 GRP69: lowercase groups created (group_create / _hidden / _show / _do) and not destroyed -> group_is_loaded.
    pub groups69: std::collections::HashSet<String>,
    /// flow62: lowercase rider -> vehicle_enter_do seat index (0 driver, n = car_pc 'passenger_n' point)
    pub seat62: HashMap<String, usize>,
    /// ride75 HIDE75: lowercase groups made by group_create_hidden and not yet shown (retail: their vehicles stay hidden until group_show).
    pub hidden75: std::collections::HashSet<String>,
    /// ride75 HIDE75: characters of a hidden group to preload (model loaded, not drawn / no AI) so group_show seats them at once.
    pub preload75: Vec<String>,
}

/// ride75 HIDE75: a vehicle of a group created hidden (tss01 shortbus: bus + gate car v009) is NOT shown by vehicle_enter_teleport
/// (retail: hidden until group_show, crew spawn then too) - was drawn EMPTY before group_show. STILWATER_HIDE75=0 old.
pub(crate) fn hide75() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HIDE75").map_or(true, |v| v.trim() != "0"))
}
impl Io {
    /// ride75 HIDE75: board() / board61() show the vehicle only when its group is not hidden.
    pub(crate) fn show_on_board75(&self, v: &Veh) -> bool { !hide75() || v.group.is_empty() || !self.hidden75.contains(&v.group.to_ascii_lowercase()) }
}

/// obj102: STILWATER_OBJ102 (default ON, =0 old) - objective timing fixes (see docs/agent_notes/obj102.md).
pub(crate) fn obj102_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_OBJ102").map_or(true, |v| v.trim() != "0"))
}
thread_local! { static OBJ102: RefCell<(Option<String>, Option<String>, Vec<String>, Option<String>)> = const { RefCell::new((None, None, Vec::new(), None)) }; }
// obj102: CAR102 = player sits in any car (below); OBJ102 = last traced help / objective / markers / subtitle.
thread_local! { static CAR102: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
/// obj102 (sr2_map per frame // obj102): the player sits in ANY car (traffic77 traffic / parked car or a veh65 mission car).
pub(crate) fn set_player_car102(on: bool) {
    let was = CAR102.with(|c| c.replace(on));
    if was != on { log::info!("obj102: player in a car {was} -> {on}"); }
}
fn player_car102() -> bool { CAR102.with(|c| c.get()) }
fn obj102_trace(name: &str, t: f32, s: &Io) {
    OBJ102.with(|c| {
        let mut c = c.borrow_mut();
        let h = s.help.as_ref().map(|h| h.0.clone());
        if h != c.0 { log::info!("obj102 trace: {name} t {t:.2} HELP {:?} -> {:?}", c.0, h); c.0 = h; }
        if s.objective != c.1 { log::info!("obj102 trace: {name} t {t:.2} OBJECTIVE {:?} -> {:?}", c.1, s.objective); c.1 = s.objective.clone(); }
        let mut m: Vec<String> = s.markers.keys().cloned().collect(); m.sort();
        if m != c.2 { log::info!("obj102 trace: {name} t {t:.2} MARKERS {:?} -> {:?}", c.2, m); c.2 = m; }
        let sub = s.subtitle.as_ref().map(|x| x.0.clone());
        if sub != c.3 { log::info!("obj102 trace: {name} t {t:.2} SUBTITLE {:?}", sub); c.3 = sub; }
    });
}

/// sr2mission58: STILWATER_SR2MISSION58=0 = sr2mission57 behaviour (no door bboxes, npc triggers, vehicles, retry, success save).
pub(crate) fn on58() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2MISSION58").map_or(true, |v| v.trim() != "0")) // story64: default ON (user-path job 7400 B: retail help texts, npc triggers, failure/retry; =0 old)
}

/// story70 SEAT70: seated mission riders (police car crews, tss01 v009 c039/c040) play the retail seated loop instead of
/// standing on the seat point (s69: cop heads/torsos poked out through the roof). Retail anims.vpp_pc: AUTO_Drv (driver),
/// AUTO_RideR (front passenger), AUTO_RideL / AUTO_RideR (rear left / right, mapping GUESSED); seated clips put the Pelvis
/// at the clip origin = the car_pc seat point (sr-anim sr2_carride FRAME, VERIFIED s43). STILWATER_SEAT70=0 = old.
pub(crate) fn seat70_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SEAT70").map_or(true, |v| v.trim() != "0"))
}
#[derive(Default)]
struct Seat70 { clips: Option<Vec<Option<sr_anim::sr2_pose::Sr2Clip>>>, seated: HashMap<String, (usize, Vec3, f32)>, t: f32, logged: std::collections::HashSet<String> }
thread_local! { static SEAT70: RefCell<Seat70> = RefCell::new(Seat70::default()); }
fn seat70_clips(rig: &sr_anim::Rig) -> Vec<Option<sr_anim::sr2_pose::Sr2Clip>> {
    let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { return Vec::new() };
    let Ok(vpp) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) else { return Vec::new() };
    ["AUTO_Drv", "AUTO_RideR", "AUTO_RideL", "AUTO_RideR"].iter().map(|n| {
        let f = format!("{n}.anim_pc");
        let d = vpp.find(&f).or_else(|| vpp.find(&f.to_ascii_lowercase())).and_then(|e| vpp.read(e).ok())?;
        let c = sr_anim::sr2_pose::Sr2Clip::parse(n, &d, rig).ok().filter(|c| c.anim.ticks > 0);
        log::info!("seat70: clip {n}: {}", c.as_ref().map_or("NOT FOUND".into(), |c| format!("{:.2} s", c.duration())));
        c
    }).collect()
}
/// esc71: the SEAT70 seat of a seated rider (seat index, engine seat point, game yaw) - EXIT71 starts its get-out there.
pub(crate) fn seat70_of(name: &str) -> Option<(usize, Vec3, f32)> { SEAT70.with(|s| s.borrow().seated.get(name).copied()) } // esc71
/// story70: seated pose for `name` if it rides a mission vehicle: (local pose, transform engine).
fn seat70_pose(name: &str, rig: &sr_anim::Rig) -> Option<(Vec<(glam::Quat, Vec3)>, glam::Mat4)> {
    if !seat70_on() { return None; }
    SEAT70.with(|s| {
        let mut s = s.borrow_mut();
        let &(k, p, yaw) = s.seated.get(name)?;
        if s.clips.is_none() { s.clips = Some(seat70_clips(rig)); }
        let t = s.t;
        let xf = glam::Mat4::from_rotation_translation(glam::Quat::from_rotation_y(-yaw), p);
        if let Some((l, xf)) = crate::sr2_shoot86::crew_clip86(name, rig, &xf, t) { return Some((l, xf)); } // crew86c: retail boat / heli rider clips
        let c = s.clips.as_ref()?.get(k.min(3))?.as_ref()?;
        let l = c.sample_local_trs(rig, t % c.duration().max(1e-3));
        if s.logged.insert(name.to_string()) { log::info!("seat70: {name} seated (seat {k}) at engine {p:.2?}"); } // ride73: log every rider once
        Some((l, glam::Mat4::from_rotation_translation(glam::Quat::from_rotation_y(-yaw), p)))
    })
}

static HOLD58: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// sr2mission58: hand-off for sr2creator58: while held (character creator open after TSSP01-01), the mission script
/// waits inside cutscene_play (cutscene_play_check_done = false), so the doctor / ward start only after the creator.
pub(crate) fn creator_hold58(on: bool) { HOLD58.store(on, std::sync::atomic::Ordering::Relaxed); log::info!("sr2mission58: creator hold {on}"); }
pub(crate) fn creator_held58() -> bool { HOLD58.load(std::sync::atomic::Ordering::Relaxed) }

/// sr2mission58: a cts vehicle (no physics: placed at its start nav, follows vehicle_pathfind_to paths node to node).
#[derive(Debug, Clone, Default)]
pub(crate) struct Veh {
    pub pos: Vec3,
    pub yaw: f32,
    pub kind: String,
    pub group: String,
    pub shown: bool,
    pub destroyed: bool,
    /// remaining path nodes (game space)
    pub path: Vec<Vec3>,
    pub moving: bool,
    pub speed: f32,
    pub riders: Vec<String>,
    /// boatmov79: hull motion (heave m, pitch rad, roll rad) applied by sr2_flow62::xform62 (zero = flat)
    pub mov79: Vec3,
}

/// sr2mission57: STILWATER_SR2MISSION57=0 = sr2story55 behaviour (no mission world, raw help keys).
pub(crate) fn on57() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2MISSION57").map_or(true, |v| v.trim() != "0"))
}

/// sr2mission57: a mission character (game space).
#[derive(Debug, Clone, Default)]
pub(crate) struct Actor {
    pub pos: Vec3,
    pub yaw: f32,
    pub dead: bool,
    pub group: String,
    /// move_to target (game pos, speed m/s, path index)
    pub goal: Option<(Vec3, f32, i64)>,
    pub follow: bool,
    pub independent: bool,
    pub ignore_ai: bool,
    pub attack: Option<String>,
    pub leash: Option<(Vec3, f32)>,
    pub speed_now: f32,
    /// seconds the player stood next to this (kill-marked) npc: beatdown stub until sr2combat57's API
    pub beat: f32,
    pub removed: bool,
    /// orders pushed to sr2combat57 once its fighter exists (script orders can come before the body spawns)
    pub csync: bool,
}

/// sr2mission57: `.cts` $Trigger (bounding box around its start nav, nav yaw).
#[derive(Debug, Clone, Default)]
pub(crate) struct Trig {
    pub pos: Vec3,
    pub yaw: f32,
    pub min: Vec3,
    pub max: Vec3,
    pub enabled: bool,
    pub cb: String,
    pub exit_cb: String,
    pub inside: bool,
    /// sr2mission58: lowercase actor names inside (npcs fire triggers too: Carlos at the key door)
    pub npcs_in: std::collections::HashSet<String>,
    /// obj102: retail '$Trigger type: "sphere"' + '$Sphere radius' (tss02_$trigger_gpsfix 23.4 m); 0 = bounding box.
    pub sphere102: f32,
}
impl Trig {
    /// sr2mission57 box (nav frame, feet-relative, +0.3 m slack) or obj102 sphere: is game point `p` inside?
    pub(crate) fn inside102(&self, p: Vec3) -> bool {
        if self.sphere102 > 0.0 { return p.distance(self.pos) <= self.sphere102; }
        let l = glam::Quat::from_rotation_y(-self.yaw) * (p - self.pos);
        l.cmpge(self.min - Vec3::splat(0.3)).all() && l.cmple(self.max + Vec3::new(0.3, 1.0, 0.3)).all()
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Door {
    pub locked: bool,
    pub open: bool,
    pub cb: String,
    /// GUESSED door position (nav next to it); None = opens only by script
    pub pos: Option<Vec3>,
    /// door61: a real door leaf drives this door (pushes open it + fire on_door_opened; no proximity auto-open)
    pub leaf61: bool,
}

/// sr2mission57: SR2 string markup -> plain text ([format][color:x]..[/format] dropped, {X_IMG} -> key name GUESSED PC binds).
pub(crate) fn sr2_text(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find(['[', '{']) {
        out.push_str(&rest[..i]);
        let close = if rest[i..].starts_with('[') { ']' } else { '}' };
        let Some(j) = rest[i..].find(close) else { out.push_str(&rest[i..]); rest = ""; break };
        let tag = &rest[i + 1..i + j];
        if close == '}' {
            let k = match tag {
                "ATTACK_PRIMARY_IMG" => "[LMB]", "ATTACK_SECONDARY_IMG" => "[RMB]", "CROUCH_IMG" => "[C]", "JUMP_CLIMB_IMG" => "[Space]",
                "SPRINT_IMG" => "[Shift]", "SHOULDER_CAMERA_IMG" => "[MMB]", "ACTION_IMG" => "[E]", "RELOAD_IMG" => "[R]",
                _ => tag,
            };
            let k = &crate::app::sr2_pad187::glyph187(tag).map_or(k.to_string(), |g| format!("[{}]", g.1)); // pad187
            out.push_str(k);
        } else if !(tag.starts_with("format") || tag.starts_with("/format") || tag.starts_with("color")) {
            out.push_str(&rest[i..=i + j]);
        }
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    out
}

impl Io {
    /// Game position of a player / navpoint / script character (its start nav).
    pub(crate) fn pos_of(&self, name: &str) -> Option<Vec3> {
        let l = name.to_ascii_lowercase();
        if l == "#player1#" || l == "#player#" || l == "#closest_player#" { return Some(self.player); }
        if let Some(a) = self.actors.get(&l) && on57() { return Some(a.pos); } // sr2mission57: live npc position
        if let Some((p, _)) = self.navs.get(&l) { return Some(*p); }
        if let Some(t) = self.triggers.get(&l) { return Some(t.pos); }
        if on58() {
            if let Some(v) = self.vehicles.get(&l) { return Some(v.pos); }
            if let Some((lo, hi)) = self.door_box.get(&l) { return Some((*lo + *hi) * 0.5 - Vec3::Y * ((hi.y - lo.y) * 0.5)); }
        }
        self.chars.get(&l).and_then(|c| self.navs.get(&c.2.to_ascii_lowercase())).map(|n| n.0)
    }
    /// flow62: show one cts character at a game position (checkpoint follower restore) and make it follow the player.
    fn show_char62(&mut self, n: &str, at: (Vec3, f32)) {
        let n = n.to_ascii_lowercase();
        let Some((_, _, _, grp)) = self.chars.get(&n).cloned() else { log::warn!("flow62: follower {n}: no cts character"); return };
        if self.shown.insert(n.clone()) { self.spawn.push(n.clone()); }
        self.navs.insert(format!("flow62_{n}"), at);
        if let Some(c) = self.chars.get_mut(&n) { c.2 = format!("flow62_{n}"); }
        self.actors.insert(n.clone(), Actor { pos: at.0, yaw: at.1, group: grp, follow: true, ..Default::default() });
        log::info!("flow62: checkpoint follower {n} at {:?} (GUESSED: retail restores the party at checkpoints)", at.0);
    }
    fn show_group(&mut self, g: &str) {
        let g = g.to_ascii_lowercase();
        self.hidden75.remove(&g); // ride75 HIDE75
        for v in self.vehicles.values_mut() { if v.group.eq_ignore_ascii_case(&g) && !v.destroyed { v.shown = true; } } // sr2mission58
        let mut add: Vec<String> = self.chars.iter().filter(|(_, c)| c.3.eq_ignore_ascii_case(&g)).map(|(n, _)| n.clone()).collect();
        add.sort();
        for n in add {
            if self.shown.insert(n.clone()) {
                self.spawn.push(n.clone());
                // sr2mission57: live actor at the start nav
                if let Some((_, _, nav, grp)) = self.chars.get(&n).cloned() && let Some(&(p, yaw)) = self.navs.get(&nav.to_ascii_lowercase()) {
                    self.actors.insert(n.clone(), Actor { pos: p, yaw, group: grp, ..Default::default() });
                }
            }
        }
    }
}

impl Io {
    /// sr2mission57: SR2 string by key (VERIFIED static_US.le_strings: hash = sr2_name_crc(key), mission help keys = "MSN_" + tag:
    /// msn_tss01_doctor -> 0x0fadafa2 'Kill the doctor', msn_tss01_choose, msn_tss01_body ...).
    pub(crate) fn text(&self, tag: &str) -> Option<String> {
        if !on57() { return self.strings.get(&sr_formats::sr2_charmesh::sr2_name_crc(tag)).cloned(); }
        let r = [format!("msn_{tag}"), tag.to_string()].iter().find_map(|k| self.strings.get(&sr_formats::sr2_charmesh::sr2_name_crc(k))).map(|s| sr2_text(s));
        if r.is_some() || !on58() { return r; }
        // sr2mission58: keys tss01.lua asks for that the PC static_US table names differently (VERIFIED texts present:
        // msn_tss01_guards 'Kill the guards'; 0x450e518f 'Follow Carlos up to the roof' (key unknown)); mapping GUESSED
        let alias: Option<u32> = match tag.to_ascii_lowercase().as_str() {
            "tss01_kill_guards" => Some(sr_formats::sr2_charmesh::sr2_name_crc("msn_tss01_guards")),
            "tss01_follow" => Some(0x450e_518f),
            _ => None,
        };
        alias.and_then(|h| self.strings.get(&h)).map(|s| sr2_text(s))
    }
    fn rand(&mut self) -> f64 {
        self.rng = self.rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.rng >> 33) as f64) / (1u64 << 31) as f64
    }
    fn actor_mut(&mut self, name: &str) -> Option<&mut Actor> { self.actors.get_mut(&name.to_ascii_lowercase()) }
    fn kill(&mut self, name: &str, why: &str) {
        let l = name.to_ascii_lowercase();
        let Some(a) = self.actors.get_mut(&l) else { return };
        if a.dead { return; }
        a.dead = true;
        a.goal = None;
        log::info!("sr2mission57: {l} DIES ({why})");
        self.markers.remove(&l);
        let orig = self.orig.get(&l).cloned().unwrap_or_else(|| name.to_string());
        if let Some(cb) = self.on_death.get(&l).cloned() && !cb.is_empty() { self.fire.push((cb, vec![orig])); }
    }
}

/// sr2mission58: level object box of a cts $Mover in its chunk (VERIFIED sr2_intsrmisprison: mover 'tss01_PI_vkp_jail_FDoor050'
/// = level object 'PI_vkp_jail_FDoor05' (cts name without the 'tss01_' prefix and the trailing '0'), 80-byte record
/// [idx][..][..][-1][bbox min 3 f32][f32][bbox max 3 f32][f32][0][crc(name)] (same records as chunk_hide_instances):
/// 1623.62 32.04 -1051.71 .. 1624.97 34.45 -1051.49 = a 1.35 x 2.4 m door). Mesh movers (PI_jail_MeshMover08) have none.
pub(crate) fn chunk_object_box58(d: &[u8], mover: &str) -> Option<(Vec3, Vec3, String)> {
    let l = mover.to_ascii_lowercase();
    let base = l.strip_prefix("tss01_").unwrap_or(&l);
    let mut cands = vec![base.to_string()];
    if let Some(b) = base.strip_suffix('0') { cands.insert(0, b.to_string()); }
    let u = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    let f = |o: usize| f32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    for n in cands {
        let h = sr_formats::sr2_charmesh::sr2_name_crc(&n).to_le_bytes();
        let mut i = 0;
        while let Some(k) = d[i..].windows(4).position(|x| x == h) {
            let at = i + k;
            i = at + 1;
            if at < 52 || at % 4 != 0 { continue; }
            let o = at - 52;
            if u(o + 12) != u32::MAX { continue; }
            let (lo, hi) = (Vec3::new(f(o + 16), f(o + 20), f(o + 24)), Vec3::new(f(o + 32), f(o + 36), f(o + 40)));
            if lo.is_finite() && hi.is_finite() && (hi - lo).max_element() < 20.0 && (hi - lo).min_element() >= 0.0 { return Some((lo, hi, n)); }
        }
    }
    None
}

fn arg_str(a: &MultiValue, i: usize) -> Option<String> {
    match a.get(i)? { Value::String(s) => Some(s.to_string_lossy().to_string()), _ => None }
}

const PRELUDE: &str = r#"
function delay(duration)
    if duration == nil then duration = 0 end
    local elapsed_time = 0.0
    repeat
        thread_yield()
        elapsed_time = elapsed_time + get_frame_time()
    until (elapsed_time >= duration)
end
"#;

enum NpcMsg {
    Rig(Box<sr_anim::Rig>, Box<sr_anim::sr2_pose::Sr2PedClips>, Box<sr_anim::sr2_pose::Sr2PedClips>),
    Body(String, Option<Box<crate::sr2_peds::CpuBody>>),
    Lips60(String, Box<crate::sr2_lips60::FaceRig>), // sr2lips60
}

struct Npc {
    name: String,
    body: crate::sr2_peds::GpuBody,
    female: bool,
    pals: Vec<Vec<glam::Mat4>>,
    transform: glam::Mat4,
    anim: Option<sr_anim::sr2_pose::Sr2Player>,
    hidden: bool, // sr2mission57: group destroyed
    lips60: Option<(Box<crate::sr2_lips60::FaceRig>, crate::sr2_lips60::MissionFace)>, // sr2lips60
}

/// sr2story55: mission characters shown by group_create/group_show, standing at their cts start nav on
/// the native SR2 idle clips (no AI yet).
#[derive(Default)]
pub(crate) struct Sr2Npcs {
    tx: Option<std::sync::mpsc::Sender<(String, String, String)>>,
    rx: Option<std::sync::mpsc::Receiver<NpcMsg>>,
    rig: Option<Box<sr_anim::Rig>>,
    clips: Option<(Box<sr_anim::sr2_pose::Sr2PedClips>, Box<sr_anim::sr2_pose::Sr2PedClips>)>,
    place: HashMap<String, (Vec3, f32)>,
    npcs: Vec<Npc>,
    weap67: crate::sr2_police66::Weap67, // npc67: police weapon meshes in the hand
    pre75: std::collections::HashSet<String>, // ride75 HIDE75: preload asked (hidden group)
    cache75: HashMap<String, Npc>, // ride75 HIDE75: preloaded, not spawned yet
}

/// `<preset>_pre.xtbl` <Character> (npc_Carlos_Jail -> its character), else the name itself.
fn preset_character(inst: &sr_formats::sr2_tables::Sr2Install, preset: &str) -> String {
    inst.xtbl(&format!("{preset}_pre")).ok().and_then(|x| x.records().first().and_then(|r| r.str("Character").map(|s| s.to_string()))).unwrap_or_else(|| preset.to_string())
}

impl Sr2Npcs {
    fn start(&mut self) {
        if self.tx.is_some() { return; }
        let (tx, rx) = std::sync::mpsc::channel::<(String, String, String)>();
        let (bt, br) = std::sync::mpsc::channel();
        self.tx = Some(tx);
        self.rx = Some(br);
        let _ = std::thread::Builder::new().name("sr2story55npc".into()).spawn(move || {
            let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return };
            let Some(rig) = crate::sr2_peds::load_rig2() else { return };
            let mut male = None; let mut female = None;
            if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) {
                let mut get = |n: &str| v.find(&format!("{n}.anim_pc")).and_then(|e| v.read(e).ok());
                male = Some(sr_anim::sr2_pose::Sr2PedClips::load(&rig, false, &mut get));
                female = Some(sr_anim::sr2_pose::Sr2PedClips::load(&rig, true, &mut get));
            }
            if bt.send(NpcMsg::Rig(Box::new(rig.clone()), Box::new(male.unwrap_or_default()), Box::new(female.unwrap_or_default()))).is_err() { return; }
            while let Ok((name, preset, variant)) = rx.recv() {
                let ch = preset_character(&inst, &preset);
                let b = crate::sr2_peds::load_named_body(&rig, &ch, &variant, sr_formats::sr2_charmesh::sr2_name_crc(&name) as u64);
                log::info!("sr2story55: npc {name} preset {preset} -> {ch} / '{variant}': {}", b.as_ref().map_or("MISSING".to_string(), |b| b.name.clone()));
                // sr2lips60: face rig from the character's retail morph bank (sent after its Body)
                let face = if crate::sr2_lips60::on() && let Some(bb) = b.as_ref() { crate::sr2_lips60::prepare(&inst, bb, &crate::sr2_lips60::bank_names(bb, &ch), crate::sr2_peds::mirror51()) } else { None };
                if bt.send(NpcMsg::Body(name.clone(), b.map(Box::new))).is_err() { return; }
                if let Some(f) = face && bt.send(NpcMsg::Lips60(name, Box::new(f))).is_err() { return; }
            }
        });
    }

    pub(crate) fn spawn(&mut self, name: &str, preset: &str, variant: &str, pos: Vec3, yaw: f32) {
        self.start();
        self.place.insert(name.to_string(), (pos, yaw));
        crate::sr2_combat::add(name, Vec3::new(-pos.x, pos.y, pos.z), -yaw, false, preset); // sr2combat57: combat/AI body (engine space)
        if self.pre75.remove(name) { // ride75 HIDE75: preloaded (or still loading: the Body goes straight to npcs when it arrives)
            if let Some(mut n) = self.cache75.remove(name) { n.transform = glam::Mat4::from_rotation_translation(glam::Quat::from_rotation_y(-yaw), Vec3::new(-pos.x, pos.y, pos.z)); self.npcs.push(n); log::info!("ride75 HIDE75: {name} spawned from the preload"); }
            return;
        }
        if let Some(t) = &self.tx { let _ = t.send((name.into(), preset.into(), variant.into())); }
    }

    /// ride75 HIDE75: load a hidden group's character model now (not drawn, no combat body) - spawn() later shows it at once.
    pub(crate) fn preload75(&mut self, name: &str, preset: &str, variant: &str) {
        if self.pre75.contains(name) || self.place.contains_key(name) || self.npcs.iter().any(|n| n.name == name) { return; }
        self.start();
        self.pre75.insert(name.to_string());
        if let Some(t) = &self.tx { let _ = t.send((name.into(), preset.into(), variant.into())); }
    }

    pub(crate) fn update(&mut self, renderer: &mut sr_render::Renderer, dt: f32, io: Option<&Io>) {
        if let Some(rx) = &self.rx {
            while let Ok(m) = rx.try_recv() {
                match m {
                    NpcMsg::Rig(r, a, b) => { self.rig = Some(r); self.clips = Some((a, b)); }
                    NpcMsg::Body(n, Some(b)) => {
                        let female = b.female.unwrap_or(false);
                        if let Some(g) = crate::sr2_peds::upload_body(renderer, *b) {
                            let (p, yaw) = self.place.get(&n).copied().unwrap_or((Vec3::ZERO, 0.0));
                            let e = Vec3::new(-p.x, p.y, p.z);
                            // GUESSED: cts orient = game yaw (rad); engine mirrors X -> -yaw
                            let transform = glam::Mat4::from_rotation_translation(glam::Quat::from_rotation_y(-yaw), e);
                            let pals = g.lods[0].iter().map(|p| vec![glam::Mat4::IDENTITY; p.slots.len()]).collect();
                            let npc = Npc { name: n.clone(), body: g, female, pals, transform, anim: None, hidden: false, lips60: None };
                            if self.pre75.contains(&n) { self.cache75.insert(n, npc); } else { self.npcs.push(npc); } // ride75 HIDE75: preloaded, wait for spawn()
                        }
                    }
                    NpcMsg::Body(_, None) => {}
                    NpcMsg::Lips60(n, f) => { if let Some(x) = self.cache75.get_mut(&n) { x.lips60 = Some((f, Default::default())); } else if let Some(x) = self.npcs.iter_mut().rev().find(|x| x.name == n) { x.lips60 = Some((f, Default::default())); } } // sr2lips60 (+ ride75 preload cache)
                }
            }
        }
        let (Some(rig), Some((male, female))) = (self.rig.as_deref(), self.clips.as_ref()) else { return };
        let mirror = crate::sr2_peds::mirror51();
        let dt = dt.clamp(0.0, 1.0 / 15.0);
        { let _p70 = crate::prof70::scope("ai.npc65"); crate::sr2_npc65::frame(io, rig, dt); } // npc65: action nodes, wander, melee reactions, police alert // perfcpu70 scope
        self.weap67.begin(renderer, rig); // npc67
        for n in &mut self.npcs {
            let set = if n.female && !female.clips.is_empty() { &**female } else { &**male };
            let set = crate::sr2_police66::base_set75(&n.name).unwrap_or(set); // npc75: retail CML1 cop base set (STILWATER_CML75)
            let pl = n.anim.get_or_insert_with(|| sr_anim::sr2_pose::Sr2Player::new(sr_anim::sr2_pose::Sr2PedState::Idle, (sr_formats::sr2_charmesh::sr2_name_crc(&n.name) % 4) as u8, 0.0));
            // sr2mission57: live actor (position, facing, walk/run, dead = lying, removed = hidden)
            let (mut want, mut speed, mut ndt) = (sr_anim::sr2_pose::Sr2PedState::Idle, 0.0, dt);
            if let Some(a) = io.and_then(|io| io.actors.get(&n.name)) {
                n.hidden = a.removed;
                let e = Vec3::new(-a.pos.x, a.pos.y, a.pos.z);
                n.transform = glam::Mat4::from_rotation_translation(glam::Quat::from_rotation_y(-a.yaw), e);
                if a.dead {
                    // GUESSED placeholder until sr2combat57 death/ragdoll: lie on the back, pose frozen
                    n.transform = glam::Mat4::from_translation(e + Vec3::Y * 0.12) * glam::Mat4::from_rotation_y(-a.yaw) * glam::Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2);
                    ndt = 0.0;
                }
                speed = a.speed_now;
                want = if speed > 4.5 { sr_anim::sr2_pose::Sr2PedState::Sprint } else if speed > 2.0 { sr_anim::sr2_pose::Sr2PedState::Run } else if speed > 0.1 { sr_anim::sr2_pose::Sr2PedState::Walk } else { want };
            }
            let local = match crate::sr2_combat::npc_frame(&n.name, rig, set, pl, dt) { Some((l, t)) => { n.transform = t; l } None => pl.advance(set, rig, want, speed, ndt) }; // sr2combat57 (+ sr2mission57 fallback walk)
            let local = crate::sr2_npc65::pose(&n.name, rig, n.female, local, &mut n.transform); // npc65
            let local = match seat70_pose(&n.name, rig) { Some((l, t)) if !n.hidden => { n.transform = t; l } _ => local }; // story70 SEAT70: seated riders
            let local = crate::sr2_shoot86::pose86(&n.name, rig, local, &n.transform, mirror); // shoot86: seated boat / heli gunner turns and aims (rifle stance upper body)
            let local = match crate::sr2_esc66::exit71_pose(&n.name, rig) { Some((l, t)) if !n.hidden => { n.transform = t; l } _ => local }; // esc71 EXIT71: retail get-out clip
            let local = crate::sr2_crew81::pose81(&n.name, rig, local, &mut n.transform, &mut n.hidden); // crew81: thrown / floating dead rider (retail fall / lying clips)
            let g = sr_anim::sr2_pose::global_from_local(rig, &local);
            self.weap67.hand(&n.name, rig, &g, n.transform, mirror, n.hidden); // npc67
            let skin = if mirror { sr_anim::sr2_pose::skin_matrices_mirror_x(rig, &g) } else { sr_anim::sr2_pose::skin_matrices(rig, &g) };
            for (pal, p) in n.pals.iter_mut().zip(&n.body.lods[0]) {
                for (m, &b) in pal.iter_mut().zip(&p.slots) { *m = skin.get(b as usize).copied().unwrap_or(glam::Mat4::IDENTITY); }
            }
            // sr2lips60: talking / blinking face
            if let Some((f, st)) = n.lips60.as_mut() && !n.hidden {
                f.set(st.weights(&n.name, dt));
                let models: Vec<&sr_render::GpuModel> = n.body.lods[0].iter().map(|p| &p.model).collect();
                f.upload(renderer, &models);
            }
        }
    }

    pub(crate) fn push<'a>(&'a self, out: &mut Vec<sr_render::EntityInstance<'a>>) {
        for n in self.npcs.iter().filter(|n| !n.hidden) {
            for (p, pal) in n.body.lods[0].iter().zip(&n.pals) {
                out.push(sr_render::EntityInstance { model: &p.model, transform: n.transform, palette: Some(pal), paint: [1.0; 3] });
            }
        }
        self.weap67.push(out); // npc67
    }
}

pub(crate) struct Sr2Mission {
    pub name: String,
    host: ScriptHost,
    pub io: Rc<RefCell<Io>>,
    t: f32,
    log_t: f32,
    pub error: Option<String>,
    pub npcs: Sr2Npcs,
    /// flow62: GPU models of the mission vehicles
    pub veh62: crate::sr2_flow62::Vehs62,
    /// story65: stubbed-native count last logged
    stub65: usize,
}

impl Sr2Mission {
    pub(crate) fn start(name: &str) -> anyhow::Result<Self> {
        // sr2mission58: QA start at a retail checkpoint (tss01: "docks" / "boat"): STILWATER_SR2_CHECKPOINT58
        let cp = std::env::var("STILWATER_SR2_CHECKPOINT58").ok().filter(|v| !v.trim().is_empty() && on58());
        if cp.is_none() && on58() { crate::sr2fix57::mission_set57(name, false); } // SAVE57: attempt counted
        Self::start_at(name, cp, false)
    }

    /// sr2mission58: start at a checkpoint (None = MISSION_START_CHECKPOINT); restart = retail retry (no intro cutscene).
    pub(crate) fn start_at(name: &str, checkpoint: Option<String>, restart: bool) -> anyhow::Result<Self> {
        crate::sr2_combat::reset(); // sr2combat57
        crate::sr2_esc67::mission_start93(name, restart); // wanted93: clean notoriety before the script sets its clamps
        crate::sr2_mis103::reset103(&format!("mission {name} {}", if restart { "retry" } else { "start" })); // mis103: gang notoriety (retail <mission>_cleanup)
        crate::sr2_audio67::reset69(&format!("mission {name} {}", if restart { "retry" } else { "start" })); // audio69: stop/reset all SR2 sounds + emitters (user: sound doesn't reset on death/restart)
        let inst = std::sync::Arc::new(sr_formats::sr2_tables::Sr2Install::find_default().ok_or_else(|| anyhow::anyhow!("no SR2 install"))?);
        let src = inst.clone();
        let host = ScriptHost::new(Box::new(move |n| src.read(n).map(|b| if n.ends_with(".lua") { crate::sr2_natives83::compat83(b) } else { b }))).map_err(|e| anyhow::anyhow!("lua: {e}"))?; // next83: Lua 5.0 table for-loops
        let io = Rc::new(RefCell::new(Io::default()));
        {
            let mut s = io.borrow_mut();
            for f in ["voice_script_US.le_strings", "static_US.le_strings", "mission_US.le_strings", "missions_US.le_strings"] {
                if let Some(d) = inst.read(f) { crate::sr2_cutscene::load_le_strings(&d, &mut s.strings); }
            }
            // every *_US.le_strings (mission help texts live in a per-mission table, GUESSED)
            for v in &inst.vpps { for e in &v.entries { let l = e.name.to_ascii_lowercase(); if l.ends_with("_us.le_strings") && let Ok(d) = v.read(e) { crate::sr2_cutscene::load_le_strings(&d, &mut s.strings); } } }
            if let Some(d) = inst.read(&format!("{name}.cts")) {
                match sr_cutscene::parse(&d) {
                    Ok(c) => {
                        let sc = c.scene();
                        for n in sc.navpoints {
                            if let Some(p) = n.position { s.navs.insert(n.name.to_ascii_lowercase(), (p, n.orientation.and_then(|o| o.angle).unwrap_or(0.0))); }
                        }
                        for ch in sc.characters {
                            let grp = ch.extra.attributes.iter().chain(&ch.extra.fields).find(|d| d.key.eq_ignore_ascii_case("Group")).and_then(|d| d.value.as_text()).unwrap_or("").to_string();
                            s.orig.insert(ch.name.to_ascii_lowercase(), ch.name.clone()); // sr2mission57
                            s.chars.insert(ch.name.to_ascii_lowercase(), (ch.character_type.clone().unwrap_or_default(), ch.variant.clone().unwrap_or_default(), ch.start_nav.clone().unwrap_or_else(|| ch.name.clone()), grp));
                        }
                        // sr2mission57: $Trigger: box (local min/max, feet-relative) around its start nav; +Disabled
                        for t in c.objects_named("Trigger") {
                            let Some(name) = t.name.clone() else { continue };
                            let nav = t.field("Start nav").and_then(|d| d.value.as_text()).unwrap_or(&name).to_ascii_lowercase();
                            let Some(&(pos, yaw)) = s.navs.get(&nav) else { continue };
                            let b = t.field("Box size").and_then(|d| d.value.as_vector()).map(|v| v.to_vec()).unwrap_or_default();
                            let (min, max) = if b.len() >= 6 { (Vec3::new(b[0], b[1], b[2]), Vec3::new(b[3], b[4], b[5])) } else { (Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 2.0, 1.0)) };
                            let enabled = t.attribute("Disabled").is_none() && t.field("Disabled").is_none();
                            s.orig.insert(name.to_ascii_lowercase(), name.clone());
                            // obj102: sphere triggers were read as the 2 x 2 m default box (tss02 GPS fix sphere 23.4 m -> the courthouse marker
                            // only moved on when the player drove over the exact point). =0 old.
                            let sphere102 = if obj102_on() && b.len() < 6 { t.field("Sphere radius").and_then(|d| d.value.as_number().or_else(|| d.value.as_vector().and_then(|v| v.first().copied())).or_else(|| d.value.as_text().and_then(|x| x.trim().parse().ok()))).unwrap_or(0.0) } else { 0.0 };
                            if sphere102 > 0.0 { log::info!("obj102: trigger {name} = sphere r {sphere102} m"); }
                            s.triggers.insert(name.to_ascii_lowercase(), Trig { pos, yaw, min, max, enabled, sphere102, ..Default::default() });
                        }
                        if on58() {
                            // sr2mission58: $Path navs, $Vehicle placement, $Mover -> door level object bbox in its chunk
                            for sec in &c.sections {
                                let mut cur: Option<String> = None;
                                for e in &sec.entries {
                                    if e.prefix != '$' { continue; }
                                    if e.key.eq_ignore_ascii_case("Path") { cur = e.value.as_text().map(|t| t.to_ascii_lowercase()); if let Some(k) = &cur { s.paths.entry(k.clone()).or_default(); } continue; }
                                    match (&cur, e.key.to_ascii_lowercase().as_str()) {
                                        (Some(k), "nav") => { if let Some(t) = e.value.as_text() { s.paths.get_mut(k).unwrap().push(t.to_ascii_lowercase()); } }
                                        (Some(_), "type") => {}
                                        _ => cur = None,
                                    }
                                }
                            }
                            for v in &sc.vehicles {
                                let nav = v.start_nav.clone().unwrap_or_else(|| v.name.clone()).to_ascii_lowercase();
                                let (pos, yaw) = s.navs.get(&nav).copied().unwrap_or_default();
                                let grp = v.extra.fields.iter().chain(&v.extra.attributes).find(|d| d.key.eq_ignore_ascii_case("Group")).and_then(|d| d.value.as_text()).unwrap_or("").to_string();
                                s.orig.insert(v.name.to_ascii_lowercase(), v.name.clone());
                                s.vehicles.insert(v.name.to_ascii_lowercase(), Veh { pos, yaw, kind: v.vehicle_type.clone().unwrap_or_default(), group: grp, ..Default::default() });
                                crate::sr2_look81::set_variant(v.vehicle_type.as_deref().unwrap_or(""), v.extra.fields.iter().chain(&v.extra.attributes).find(|d| d.key.eq_ignore_ascii_case("Variant")).and_then(|d| d.value.as_text())); // look81: retail cts Variant
                            }
                            let mut chunks: HashMap<String, Option<Vec<u8>>> = HashMap::new();
                            for m in c.objects_named("Mover") {
                                let (Some(name), Some(ch)) = (m.name.clone(), m.field("Chunk").and_then(|d| d.value.as_text()).map(|t| t.to_string())) else { continue };
                                let d = chunks.entry(ch.clone()).or_insert_with(|| inst.read(&format!("{ch}.chunk_pc")));
                                let Some(d) = d.as_ref() else { continue };
                                match chunk_object_box58(d, &name) {
                                    Some((lo, hi, obj)) => { log::info!("sr2mission58: door {name} = {ch} level object {obj} bbox {lo:?}..{hi:?}"); s.door_box.insert(name.to_ascii_lowercase(), (lo, hi)); }
                                    None => log::info!("sr2mission58: door {name} ({ch}): no level object (mesh mover)"),
                                }
                            }
                            log::info!("sr2mission58: {} paths, {} vehicles, {} doors with a bbox", s.paths.len(), s.vehicles.len(), s.door_box.len());
                        }
                    }
                    Err(e) => log::warn!("sr2story55: {name}.cts: {e:#}"),
                }
            }
            crate::sr2_store67::navs67(&inst, &mut s.navs); // next67: city cts navs (tss02 shop entrance / cashier)
            s.rng = 0x5352_324d_3537;
            log::info!("sr2mission57: {} triggers ({} enabled)", s.triggers.len(), s.triggers.values().filter(|t| t.enabled).count());
            log::info!("sr2story55: mission {name}: {} navpoints, {} characters ({} in groups), {} strings", s.navs.len(), s.chars.len(), s.chars.values().filter(|c| !c.3.is_empty()).count(), s.strings.len());
        }
        let m = Self { name: name.into(), host, io, t: 0.0, log_t: 0.0, error: None, npcs: Sr2Npcs::default(), veh62: Default::default(), stub65: 0 }; // flow62, story65
        m.natives().map_err(|e| anyhow::anyhow!("natives: {e}"))?;
        if on57() { m.natives57().map_err(|e| anyhow::anyhow!("natives57: {e}"))?; } // sr2mission57
        if on57() && on58() { m.natives58().map_err(|e| anyhow::anyhow!("natives58: {e}"))?; } // sr2mission58
        if on57() && on58() { crate::sr2_flow61::natives61(&m.host, &m.io).map_err(|e| anyhow::anyhow!("natives61: {e}"))?; } // flow61
        if on57() && on58() { crate::sr2_esc66::natives66(&m.host, &m.io).map_err(|e| anyhow::anyhow!("natives66: {e}"))?; } // esc66: police response (attack nil target, chase, cops exit cars, skip catch-up)
        if on57() && on58() { crate::sr2_esc67::natives67(&m.host, &m.io).map_err(|e| anyhow::anyhow!("natives67: {e}"))?; } // esc67: notoriety + sirens natives
        if on57() && on58() { crate::sr2_mis103::natives103(&m.host).map_err(|e| anyhow::anyhow!("natives103: {e}"))?; } // mis103: gang notoriety natives (after esc67 police)
        crate::sr2_store67::natives67(&m.host, &m.io).map_err(|e| anyhow::anyhow!("store67 natives: {e}"))?; // next67
        crate::sr2_buddy86::natives86(&m.host, &m.io).map_err(|e| anyhow::anyhow!("natives86: {e}"))?; // buddy86d: party_dismiss_do
        crate::sr2_yacht86::natives(&m.host, &m.io).map_err(|e| anyhow::anyhow!("yacht86 natives: {e}"))?; // yacht86f: vehicle hp, on_take_damage, damage_indicator_on/off, character_set_combat_ready
        crate::sr2_natives83::natives83(&m.host, &m.io).map_err(|e| anyhow::anyhow!("natives83: {e}"))?; // next83: shared natives many story scripts call (only names nobody registered)
        crate::sr2_radio181::natives181(&m.host).map_err(|e| anyhow::anyhow!("natives181: {e}"))?; // radio181: car radio natives
        m.host.load_source("sr2story55_prelude", PRELUDE).map_err(|e| anyhow::anyhow!("prelude: {e}"))?;
        for lib in ["ug_lib.lua", &format!("{name}.lua")] {
            m.host.load_script(lib).map_err(|e| anyhow::anyhow!("{lib}: {e}"))?;
        }
        // retail: <mission>_start(checkpoint, is_restart) as a thread
        let cp = match &checkpoint {
            Some(c) => { m.io.borrow_mut().checkpoint = Some(c.clone()); if crate::sr2_flow62::on62() && name.eq_ignore_ascii_case("tss01") { m.io.borrow_mut().follow62 = vec!["tss01_$carlos".into()]; } // flow62: GUESSED tss01 party at its checkpoints = Carlos
 Value::String(m.host.lua().create_string(c).map_err(|e| anyhow::anyhow!("{e}"))?) }
            None => m.host.lua().globals().get::<Value>("MISSION_START_CHECKPOINT").unwrap_or(Value::Nil),
        };
        m.io.borrow_mut().mission_name = name.to_string();
        if chkpos78() && let Some(c) = &checkpoint { let mut s = m.io.borrow_mut(); if let Some(at) = cp78_pos(&s, name, c) { log::info!("tss78 CHKPOS78: {name} checkpoint {c}: player placed at {:?} (retail restores the checkpoint position)", at.0); s.teleport = Some(at); } } // tss78
        m.host.spawn(&format!("{name}_start"), vec![cp, Value::Boolean(restart)]).map_err(|e| anyhow::anyhow!("start: {e}"))?;
        log::info!("sr2story55: mission {name} started ({name}_start checkpoint {checkpoint:?} restart {restart})");
        Ok(m)
    }

    fn natives(&self) -> mlua::Result<()> {
        let h = &self.host;
        let reg = |n: &str, f: Box<dyn Fn(&mlua::Lua, MultiValue) -> mlua::Result<MultiValue>>| h.register(n, f);
        let one = |v: Value| Ok(MultiValue::from_iter([v]));
        let io = self.io.clone();
        reg("cutscene_play_do", Box::new(move |_, a| {
            let mut s = io.borrow_mut();
            s.cutscene = arg_str(&a, 0);
            s.cutscene_running = true;
            s.cutscene_teleport = match a.get(2) { Some(Value::Table(t)) => t.raw_get::<Option<String>>(1).ok().flatten(), _ => None };
            log::info!("sr2story55 lua: cutscene_play_do({:?}) teleport after {:?}", s.cutscene, s.cutscene_teleport);
            Ok(MultiValue::new())
        }))?;
        let io = self.io.clone();
        reg("cutscene_play_check_done", Box::new(move |_, _| one(Value::Boolean(!io.borrow().cutscene_running))))?;
        let io = self.io.clone();
        reg("teleport", Box::new(move |_, a| {
            let (who, nav) = (arg_str(&a, 0).unwrap_or_default(), arg_str(&a, 1).unwrap_or_default());
            let mut s = io.borrow_mut();
            if who.eq_ignore_ascii_case("#PLAYER1#") {
                s.teleport = s.navs.get(&nav.to_ascii_lowercase()).copied();
                log::info!("sr2story55 lua: teleport({who}, {nav}) -> {:?}", s.teleport);
            }
            Ok(MultiValue::new())
        }))?;
        // distances from real positions (player feet / navpoints / characters at their start nav)
        for n in ["get_dist", "get_dist_char_to_nav", "get_dist_char_to_char", "get_dist_char_to_vehicle", "get_dist_vehicle_to_nav"] {
            let io = self.io.clone();
            reg(n, Box::new(move |_, a| {
                let s = io.borrow();
                let d = match (arg_str(&a, 0).and_then(|x| s.pos_of(&x)), arg_str(&a, 1).and_then(|x| s.pos_of(&x))) { (Some(p), Some(q)) => p.distance(q) as f64, _ => 1000.0 };
                one(Value::Number(d))
            }))?;
        }
        reg("player_names_get_all", Box::new(move |lua, _| { let t = lua.create_table()?; t.raw_set(1, "#PLAYER1#")?; one(Value::Table(t)) }))?;
        let io = self.io.clone();
        reg("get_dist_closest_player_to_object", Box::new(move |lua, a| {
            let s = io.borrow();
            let d = arg_str(&a, 0).and_then(|x| s.pos_of(&x)).map_or(1000.0, |p| p.distance(s.player) as f64);
            Ok(MultiValue::from_iter([Value::Number(d), Value::String(lua.create_string("#PLAYER1#")?)]))
        }))?;
        for n in ["group_create", "group_show", "group_create_hidden", "group_create_hidden_do"] { // ride75: + group_create_hidden_do (retail ug_lib group_create_hidden calls it; was a stub)
            if n == "group_create_hidden_do" && !hide75() { continue; } // ride75: =0 old (stub)
            let io = self.io.clone();
            let hidden = n.starts_with("group_create_hidden");
            reg(n, Box::new(move |_, a| {
                if let Some(g) = arg_str(&a, 0) { io.borrow_mut().groups69.insert(g.to_ascii_lowercase()); } // story69 GRP69
                if let Some(g) = arg_str(&a, 0) && hidden && hide75() { // ride75 HIDE75: remember + preload its characters (retail group_create_hidden loads them)
                    let mut s = io.borrow_mut();
                    s.hidden75.insert(g.to_ascii_lowercase());
                    let mut add: Vec<String> = s.chars.iter().filter(|(n, c)| c.3.eq_ignore_ascii_case(&g) && !s.shown.contains(*n)).map(|(n, _)| n.clone()).collect();
                    add.sort();
                    log::info!("ride75 HIDE75: group {g} created hidden, preload {add:?}");
                    s.preload75.extend(add);
                }
                if let Some(g) = arg_str(&a, 0) && !hidden { io.borrow_mut().show_group(&g); log::info!("sr2story55 lua: show group {g}"); }
                Ok(MultiValue::new())
            }))?;
        }
        reg("teleport_check_done", Box::new(move |_, _| one(Value::Boolean(true))))?;
        reg("sizeof_table", Box::new(move |_, a| {
            let n = match a.get(0) { Some(Value::Table(t)) => { let l = t.raw_len(); if l > 0 { l } else { t.pairs::<Value, Value>().count() } } _ => 0 };
            one(Value::Integer(n as i64))
        }))?;
        reg("coop_is_active", Box::new(move |_, _| one(Value::Boolean(false))))?;
        reg("character_is_dead", Box::new(move |_, _| one(Value::Boolean(false))))?;
        let io = self.io.clone();
        reg("get_frame_time", Box::new(move |_, _| one(Value::Number(io.borrow().frame_time))))?;
        let io = self.io.clone();
        reg("fade_out", Box::new(move |_, _| { io.borrow_mut().fade = 1.0; Ok(MultiValue::new()) }))?;
        let io = self.io.clone();
        reg("fade_in", Box::new(move |_, _| { io.borrow_mut().fade = 0.0; Ok(MultiValue::new()) }))?;
        let io = self.io.clone();
        reg("fade_get_percent", Box::new(move |_, _| one(Value::Number(io.borrow().fade))))?;
        let io = self.io.clone();
        reg("mission_help_table_do", Box::new(move |_, a| {
            let tag = arg_str(&a, 0).unwrap_or_default();
            let mut s = io.borrow_mut();
            let text = s.strings.get(&sr_formats::sr2_charmesh::sr2_name_crc(&tag)).cloned().unwrap_or_else(|| format!("[{tag}]"));
            log::info!("sr2story55 lua: mission_help_table_do({tag}) = {text:?}");
            s.help = Some((text, 8.0)); // GUESSED on-screen time
            Ok(MultiValue::new())
        }))?;
        let io = self.io.clone();
        reg("mission_help_clear", Box::new(move |_, _| { io.borrow_mut().help = None; Ok(MultiValue::new()) }))?;
        let io = self.io.clone();
        reg("mission_end_success", Box::new(move |_, a| { log::info!("sr2story55 lua: mission_end_success({:?})", arg_str(&a, 0)); io.borrow_mut().ended = Some(true); Ok(MultiValue::new()) }))?;
        let io = self.io.clone();
        reg("mission_end_failure", Box::new(move |_, a| { log::info!("sr2story55 lua: mission_end_failure({:?})", arg_str(&a, 0)); io.borrow_mut().ended = Some(false); Ok(MultiValue::new()) }))?;
        // SR2 thread_new(name, ...) = SR1 thread_new_do with a table of args
        h.lua().load(r#"
            function thread_new(name, ...) return thread_new_do(name, {...}) end
        "#).set_name("=sr2story55_threads").exec()?;
        Ok(())
    }

    /// Per frame: run the script threads.
    pub(crate) fn tick(&mut self, dt: f32) {
        self.io.borrow_mut().frame_time = dt as f64;
        let _p70 = crate::prof70::scope("mission.lua"); // perfcpu70
        self.host.tick(dt as f64);
        drop(_p70); let _p70 = crate::prof70::scope("mission.world57"); // perfcpu70
        { let dt = crate::sr2_hud59::world_dt67(dt); if on57() { if on58() { self.world58(dt); } self.world57(dt); } } // sr2mission57 (+ sr2mission58) // ui67: world frozen behind a blocking prompt (Lua keeps running)
        self.t += dt;
        // obj102: the help line does not run out behind a modal retail popup (tutorial / dialog: world frozen, retail game clock
        // stopped - GUESSED); before, an 8 s help shown just before the notoriety tutorial was gone when the popup closed. =0 old.
        let hdt = if obj102_on() && crate::sr2_hud59::modal67() { 0.0 } else { dt };
        if let Some((_, left)) = self.io.borrow_mut().help.as_mut() { *left -= hdt; }
        let expired = self.io.borrow().help.as_ref().is_some_and(|h| h.1 <= 0.0);
        if expired { self.io.borrow_mut().help = None; }
        obj102_trace(&self.name, self.t, &self.io.borrow()); // obj102: log objective / help / marker / tutorial changes (mission clock)
        self.log_t += dt;
        if self.log_t >= 5.0 {
            self.log_t = 0.0;
            let errs = self.host.errors();
            let calls = self.host.call_counts();
            let mut top: Vec<_> = calls.iter().collect();
            top.sort_by(|a, b| b.1.cmp(a.1));
            log::info!("sr2story55: mission {} t {:.1} threads {:?} errors {} stubbed {} calls {:?}", self.name, self.t, self.host.live_threads(), errs.len(), self.host.stubbed().len(), top.iter().take(12).collect::<Vec<_>>());
            let seen = self.io.borrow().errs_seen.min(errs.len());
            for e in errs.iter().skip(seen).take(5) { log::warn!("sr2story55 lua error: {e}"); } // sr2mission57: new ones only
            self.io.borrow_mut().errs_seen = errs.len();
            // story65: name the stubbed natives (new ones only) + their call counts -> which retail natives still do nothing
            let st = self.host.stubbed();
            if st.len() != self.stub65 { self.stub65 = st.len(); log::info!("story65 stubs: mission {} t {:.1} {:?}", self.name, self.t, st.iter().map(|n| (n.as_str(), calls.get(n).copied().unwrap_or(0))).collect::<Vec<_>>()); }
        }
    }

    /// Per frame from sr2_map: script (when `run`), spawn shown characters, pose them.
    pub(crate) fn frame(&mut self, renderer: &mut sr_render::Renderer, player_feet_engine: Vec3, run: bool, dt: f32) {
        let ride = on58() && self.io.borrow().ride58.is_some();
        if !ride { self.io.borrow_mut().player = Vec3::new(-player_feet_engine.x, player_feet_engine.y, player_feet_engine.z); } // sr2mission58: riding = vehicle pos
        if run { self.tick(dt); }
        { let mut s = self.io.borrow_mut(); if !s.follow62.is_empty() && let Some((p, y)) = s.teleport.or((s.t > 3.0).then_some((s.player, 0.0))) { for n in std::mem::take(&mut s.follow62) { s.show_char62(&n, (p + Vec3::new(1.5, 0.0, 0.0), y)); } } } // flow62
        // sr2mission58: retry after a failure / death: restart the script at the last checkpoint (no intro cutscene)
        if on58() && self.io.borrow().retry_t.is_some_and(|t| t <= 0.0) {
            let (name, cp) = { let s = self.io.borrow(); (self.name.clone(), s.checkpoint.clone()) };
            log::info!("sr2mission58: RETRY {name} at checkpoint {cp:?}");
            match Self::start_at(&name, cp, true) { Ok(m) => { *self = m; return; } Err(e) => { log::warn!("sr2mission58: retry: {e:#}"); self.io.borrow_mut().retry_t = None; } }
        }
        let pre: Vec<String> = std::mem::take(&mut self.io.borrow_mut().preload75); // ride75 HIDE75
        for n in pre { let c = self.io.borrow().chars.get(&n).cloned(); if let Some((preset, variant, _, _)) = c { self.npcs.preload75(&n, &preset, &variant); } }
        let spawn: Vec<String> = std::mem::take(&mut self.io.borrow_mut().spawn);
        for n in spawn {
            let io = self.io.borrow();
            let Some((preset, variant, nav, _)) = io.chars.get(&n).cloned() else { continue };
            let Some(&(p, yaw)) = io.navs.get(&nav.to_ascii_lowercase()) else { log::warn!("sr2story55: npc {n}: no nav {nav}"); continue };
            drop(io);
            self.npcs.spawn(&n, &preset, &variant, p, yaw);
        }
        crate::sr2_buddy86::frame86(&mut self.io.borrow_mut(), dt); // buddy86d: followers board / ride / leave the player's car
        crate::sr2_yacht86::frame(&mut self.io.borrow_mut(), dt); // yacht86f: on_take_damage callbacks, yacht destroyed -> on_vehicle_destroyed
        if crate::sr2_flow62::on62() { // flow62: vehicle models + riders at their seat points (driver = seat 0, player = seat 1)
            let mut s = self.io.borrow_mut();
            self.veh62.frame(renderer, &s);
            let mut put = Vec::new();
            for (vn, v) in s.vehicles.iter().filter(|(_, v)| v.shown) { // ride73: + name for SEAT73
                let mut k = 0usize;
                for r in v.riders.iter().filter(|r| !r.starts_with('#')) {
                    if k == 1 && s.player_veh.is_some() && !crate::sr2_shoot86::keep_seat1_86(vn, &v.kind, s.player_veh.as_deref()) { k += 1; } // crew86c: enemy boats / helis keep seat 1
                    let sk = s.seat62.get(r).copied().unwrap_or(k); // story70: seat index also picks the SEAT70 clip
                    crate::sr2_shoot86::seat_of86(r, &v.kind, sk, crate::sr2_flow62::xform62(v).w_axis.truncate()); // crew86c: retail BOAT_* / POLI_* rider clip per seat
                    if let Some((e, _)) = crate::sr2_esc67::seat73(vn, sk) { put.push((r.clone(), Vec3::new(-e.x, e.y, e.z), v.yaw, sk)); } // ride73 SEAT73: seat of the live physics car
                    else if let Some(st) = self.veh62.seat(&v.kind, sk) { let e = crate::sr2_flow62::xform62(v).transform_point3(st); put.push((r.clone(), Vec3::new(-e.x, e.y, e.z), v.yaw, sk)); }
                    if let Some(g) = put.last().filter(|x| x.0 == *r).map(|x| x.1) && crate::sr2_crew81::seat81(r, vn, v, Vec3::new(-g.x, g.y, g.z)) { put.pop(); } // crew81: dead rider leaves the seat
                    k += 1;
                }
            }
            put.extend(crate::sr2_buddy86::extra_seats86()); // buddy86d: followers seated in the player's traffic77 car
            crate::sr2_look81::poses81(&s); // look81: this frame's hull draw xforms (siren lamps ride the drawn hull)
            SEAT70.with(|x| { let mut x = x.borrow_mut(); x.t += dt; x.seated.clear(); x.seated.extend(put.iter().map(|(r, p, y, k)| (r.clone(), (*k, Vec3::new(-p.x, p.y, p.z), *y)))); }); // story70 SEAT70
            for (r, p, y, _) in put { if let Some(a) = s.actors.get_mut(&r) { a.pos = p; a.yaw = y; if crate::sr2_combat::exists(&r) { crate::sr2_combat::add(&r, Vec3::new(-p.x, p.y, p.z), -y, false, ""); } } }
            crate::sr2_crew81::frame81(&s, dt); // crew81: dead boat / heli riders thrown / fall into the sea
        }
        let io = self.io.clone();
        let _p70 = crate::prof70::scope("npc.anim"); // perfcpu70 (AI inside: npc65/police/civ scopes)
        self.npcs.update(renderer, crate::sr2_hud59::world_dt67(dt), on57().then(|| io.borrow()).as_deref()); // ui67: frozen behind a blocking prompt
        drop(_p70); let _p70 = crate::prof70::scope("light62"); // perfcpu70
        // sr2mission57: ward lighting after the cutscene: keep the scene's light-set level lights while the player is
        // near the cutscene slate (GUESSED stand-in for the retail interior level lights; STILWATER_SR2_WARDLIGHT57=0 off)
        let cs62 = io.borrow().cutscene_running; // light62: retail prison level lights + ward ambient replace WARDLIGHT57
        let l62 = crate::sr2light62::frame(renderer, player_feet_engine, cs62, self.t);
        let tp62 = crate::sr2light62::tour62(&io.borrow().navs, cs62, dt);
        if tp62.is_some() { io.borrow_mut().teleport = tp62; } // light62: QA tour
        if !l62 && on57() && !io.borrow().cutscene_running && std::env::var("STILWATER_SR2_WARDLIGHT57").map_or(true, |v| v.trim() != "0")
            && let Some((c, ll)) = crate::sr2_cutscene::last_lights57() && c.distance(player_feet_engine) < 30.0 {
            renderer.lighting.local_lights = ll;
        }
    }

    /// sr2mission57: natives tss01 needs after the doctor beatdown (deaths, triggers, doors, markers, moves, party,
    /// dialog, objectives). Registered over the sr2story55 ones; STILWATER_SR2MISSION57=0 skips this.
    fn natives57(&self) -> mlua::Result<()> {
        let h = &self.host;
        let reg = |n: &str, f: Box<dyn Fn(&mlua::Lua, MultiValue) -> mlua::Result<MultiValue>>| h.register(n, f);
        let none = || Ok(MultiValue::new());
        let one = |v: Value| Ok(MultiValue::from_iter([v]));
        let num = |a: &MultiValue, i: usize| -> Option<f64> { match a.get(i)? { Value::Number(n) => Some(*n), Value::Integer(n) => Some(*n as f64), _ => None } };
        let boolean = |a: &MultiValue, i: usize| -> Option<bool> { match a.get(i)? { Value::Boolean(b) => Some(*b), Value::Nil => None, _ => Some(true) } };
        macro_rules! io { () => { self.io.clone() } }
        // ---- deaths
        let io = io!();
        reg("on_death", Box::new(move |_, a| { if let (Some(cb), Some(n)) = (arg_str(&a, 0), arg_str(&a, 1)) { io.borrow_mut().on_death.insert(n.to_ascii_lowercase(), cb); } none() }))?;
        let io = io!();
        reg("character_is_dead", Box::new(move |_, a| { let s = io.borrow(); one(Value::Boolean(arg_str(&a, 0).and_then(|n| s.actors.get(&n.to_ascii_lowercase()).map(|x| x.dead)).unwrap_or(false))) }))?;
        let io = io!();
        reg("character_exists", Box::new(move |_, a| { let s = io.borrow(); one(Value::Boolean(arg_str(&a, 0).is_some_and(|n| { let l = n.to_ascii_lowercase(); l.starts_with('#') || s.actors.get(&l).is_some_and(|x| !x.removed) }))) }))?;
        // story69 GRP69: group_is_loaded = created and not destroyed (was always true -> retail tss01_courtyard_setup never created the
        // courtyard guards' wander/spread and never set up the shortbus + cop car v009 that drives through the courtyard gate). =0 old.
        let io = io!();
        reg("group_is_loaded", Box::new(move |_, a| { let on = std::env::var("STILWATER_GRP69").map_or(true, |v| v.trim() != "0"); one(Value::Boolean(!on || arg_str(&a, 0).is_some_and(|g| io.borrow().groups69.contains(&g.to_ascii_lowercase())))) }))?;
        for n in ["character_is_ready", "group_create_check_done", "teleport_check_done", "character_wait_for_loaded_resource_check_done"] { reg(n, Box::new(move |_, _| one(Value::Boolean(true))))?; }
        for n in ["mission_is_complete", "character_is_in_vehicle", "follower_is_unconscious", "vehicle_exists", "inv_item_is_equipped", "inv_item_is_firearm_equipped", "audio_is_playing", "is_demo_execution", "navpoint_in_player_fov"] { reg(n, Box::new(move |_, _| one(Value::Boolean(false))))?; }
        // story70 GUNREG70: retail player weapon natives -> combat70's player gun (sr2_gun70): tss01 boat 'Defend the boat' =
        // inv_weapon_add_temporary(LOCAL_PLAYER, "AR200_ss03", 1, true, true) (was a stub: fists on the boat). =0 old.
        if std::env::var("STILWATER_GUNREG70").map_or(true, |v| v.trim() != "0") {
            let pl = |a: &MultiValue, i: usize| arg_str(a, i).is_some_and(|n| n.starts_with('#'));
            reg("inv_weapon_add_temporary", Box::new(move |_, a| { if pl(&a, 0) && let Some(w) = arg_str(&a, 1) { let ok = crate::sr2_combat::give_player_gun69(&w); log::info!("story70: inv_weapon_add_temporary {w} -> player gun {ok}"); } none() }))?;
            reg("inv_weapon_add", Box::new(move |_, a| { if pl(&a, 0) && let Some(w) = arg_str(&a, 1) { let ok = crate::sr2_combat::give_player_gun70(&w); log::info!("story70: inv_weapon_add {w} -> player gun {ok}"); } none() }))?;
            reg("inv_weapon_remove_temporary", Box::new(move |_, a| { if pl(&a, 0) && let Some(w) = arg_str(&a, 1) && crate::sr2_combat::player_gun70().is_some_and(|g| g.eq_ignore_ascii_case(&w)) { crate::sr2_combat::remove_player_gun70(); log::info!("story70: inv_weapon_remove_temporary {w}"); } none() }))?;
            reg("inv_item_remove_all", Box::new(move |_, a| { if pl(&a, 0) && crate::sr2_combat::player_gun70().is_some() { crate::sr2_combat::remove_player_gun70(); log::info!("story70: inv_item_remove_all player"); } none() }))?;
            reg("inv_item_is_equipped", Box::new(move |_, a| one(Value::Boolean(pl(&a, 1) && arg_str(&a, 0).is_some_and(|w| crate::sr2_combat::player_gun70().is_some_and(|g| g.eq_ignore_ascii_case(&w)))))))?;
            reg("inv_item_is_firearm_equipped", Box::new(move |_, a| one(Value::Boolean(arg_str(&a, 0).is_none_or(|n| n.starts_with('#')) && crate::sr2_combat::player_gun70().is_some()))))?;
            reg("inv_item_equip", Box::new(move |_, a| { if pl(&a, 1) && let Some(w) = arg_str(&a, 0) && crate::sr2_combat::player_gun70().is_none() && !crate::sr2_weap75::ended85() { // wheel85: no re-equip by a leftover mission thread (tss01_keep_ar200_equipped) after the end
                let ok = crate::sr2_combat::give_player_gun69(&w); log::info!("story70: inv_item_equip {w} -> player gun {ok}"); } none() }))?;
        }
        let io = io!();
        reg("kill", Box::new(move |_, a| { if let Some(n) = arg_str(&a, 0) { crate::sr2_combat::set_health(&n, 0.0); io.borrow_mut().kill(&n, "script kill"); } none() }))?;
        // ---- groups
        let io = io!();
        reg("group_destroy", Box::new(move |_, a| {
            let Some(g) = arg_str(&a, 0) else { return none() };
            let mut s = io.borrow_mut();
            s.groups69.remove(&g.to_ascii_lowercase()); // story69 GRP69
            let mut k = 0;
            for (n, x) in s.actors.iter_mut() { if x.group.eq_ignore_ascii_case(&g) && !x.removed { x.removed = true; crate::sr2_combat::remove(n); k += 1; } }
            if crate::sr2_missionveh65::on() { for v in s.vehicles.values_mut() { if v.group.eq_ignore_ascii_case(&g) && v.shown && !v.riders.iter().any(|r| r.starts_with('#')) { v.shown = false; k += 1; } } } // veh65: the group's vehicles go too (player's car stays, GUESSED)
            log::info!("sr2mission57 lua: group_destroy({g}) removed {k}");
            none()
        }))?;
        let io = io!();
        reg("group_create_do", Box::new(move |_, a| { if let Some(g) = arg_str(&a, 0) { let mut s = io.borrow_mut(); s.groups69.insert(g.to_ascii_lowercase()); s.show_group(&g); for x in s.actors.values_mut() { if x.group.eq_ignore_ascii_case(&g) { x.removed = false; } } log::info!("sr2mission57 lua: group_create({g})"); } none() }))?;
        // ---- triggers
        let io = io!();
        reg("on_trigger", Box::new(move |_, a| { if let (Some(cb), Some(t)) = (arg_str(&a, 0), arg_str(&a, 1)) && let Some(tr) = io.borrow_mut().triggers.get_mut(&t.to_ascii_lowercase()) { tr.cb = cb; } none() }))?;
        let io = io!();
        reg("on_trigger_exit", Box::new(move |_, a| { if let (Some(cb), Some(t)) = (arg_str(&a, 0), arg_str(&a, 1)) && let Some(tr) = io.borrow_mut().triggers.get_mut(&t.to_ascii_lowercase()) { tr.exit_cb = cb; } none() }))?;
        let io = io!();
        reg("trigger_enable", Box::new(move |_, a| { if let Some(t) = arg_str(&a, 0) && let Some(tr) = io.borrow_mut().triggers.get_mut(&t.to_ascii_lowercase()) { tr.enabled = boolean(&a, 1).unwrap_or(true); tr.inside = false; } none() }))?;
        // ---- markers (minimap + in-game effect pairs from ug_lib marker_add_*)
        for (n, kind) in [("minimap_icon_add_npc", 0), ("minimap_icon_add_npc_do", 0), ("minimap_icon_add_trigger", 1), ("minimap_icon_add_trigger_do", 1), ("minimap_icon_add_navpoint", 1), ("ingame_effect_add_npc", 0), ("ingame_effect_add_trigger", 1), ("ingame_effect_add_navpoint", 1)] {
            let io = io!();
            reg(n, Box::new(move |_, a| {
                let (Some(x), icon) = (arg_str(&a, 0), arg_str(&a, 1).unwrap_or_default()) else { return none() };
                let kill = kind == 0 || icon.to_ascii_lowercase().contains("kill");
                if io.borrow_mut().markers.insert(x.to_ascii_lowercase(), kill).is_none() { log::info!("sr2mission57 lua: marker {x} ({icon})"); }
                none()
            }))?;
        }
        for n in ["minimap_icon_remove_npc", "minimap_icon_remove_trigger", "minimap_icon_remove_navpoint", "ingame_effect_remove_npc", "ingame_effect_remove_trigger", "ingame_effect_remove_navpoint"] {
            let io = io!();
            reg(n, Box::new(move |_, a| { if let Some(x) = arg_str(&a, 0) { io.borrow_mut().markers.remove(&x.to_ascii_lowercase()); } none() }))?;
        }
        // obj102 VMARK102: ug_lib marker_add_vehicle -> minimap_icon_add_vehicle_do + ingame_effect_add_vehicle were stubs, so a marked
        // vehicle (tss02 'Get a car' -> tss02_$v001) got no marker. Location marker unless the icon says kill. =0 old (stubs).
        if obj102_on() {
            for n in ["minimap_icon_add_vehicle", "minimap_icon_add_vehicle_do", "ingame_effect_add_vehicle", "ingame_effect_add_vehicle_do"] {
                let io = io!();
                reg(n, Box::new(move |_, a| {
                    let (Some(x), icon) = (arg_str(&a, 0), arg_str(&a, 1).unwrap_or_default()) else { return none() };
                    let kill = icon.to_ascii_lowercase().contains("kill");
                    if io.borrow_mut().markers.insert(x.to_ascii_lowercase(), kill).is_none() { log::info!("obj102 lua: vehicle marker {x} ({icon})"); }
                    none()
                }))?;
            }
            for n in ["minimap_icon_remove_vehicle", "minimap_icon_remove_vehicle_do", "ingame_effect_remove_vehicle", "ingame_effect_remove_vehicle_do"] {
                let io = io!();
                reg(n, Box::new(move |_, a| { if let Some(x) = arg_str(&a, 0) { io.borrow_mut().markers.remove(&x.to_ascii_lowercase()); } none() }))?;
            }
        }
        // ---- doors (GUESSED positions: the door navs the script measures against; others open by script only)
        let door = |io: &Rc<RefCell<Io>>, n: &str| -> String {
            let l = n.to_ascii_lowercase();
            let mut s = io.borrow_mut();
            if !s.doors.contains_key(&l) {
                let nav = match l.as_str() { "tss01_pi_jail_meshmover080" => Some("tss01_$tutorial"), "tss01_pi_jail_meshmover110" | "tss01_pi_jail_meshmover100" => Some("tss01_$run_gun"), _ => None };
                let pos = if on58() && let Some((lo, hi)) = s.door_box.get(&l) { Some(Vec3::new((lo.x + hi.x) * 0.5, lo.y, (lo.z + hi.z) * 0.5)) } else { nav.and_then(|v| s.navs.get(v).map(|x| x.0)) }; // sr2mission58: chunk bbox
                s.doors.insert(l.clone(), Door { pos, ..Default::default() });
            }
            l
        };
        let io = io!();
        reg("door_lock", Box::new(move |_, a| { if let Some(n) = arg_str(&a, 0) { let l = door(&io, &n); io.borrow_mut().doors.get_mut(&l).unwrap().locked = boolean(&a, 1).unwrap_or(true); } none() }))?;
        let io = io!();
        reg("door_close", Box::new(move |_, a| { if let Some(n) = arg_str(&a, 0) { let l = door(&io, &n); io.borrow_mut().doors.get_mut(&l).unwrap().open = false; } none() }))?;
        let io = io!();
        reg("door_open", Box::new(move |_, a| { if let Some(n) = arg_str(&a, 0) { let l = door(&io, &n); io.borrow_mut().doors.get_mut(&l).unwrap().open = true; } none() }))?;
        let io = io!();
        reg("door_is_open", Box::new(move |_, a| { let o = arg_str(&a, 0).is_some_and(|n| { let l = door(&io, &n); io.borrow().doors[&l].open }); one(Value::Boolean(o)) }))?;
        let io = io!();
        reg("on_door_opened", Box::new(move |_, a| { if let (Some(cb), Some(n)) = (arg_str(&a, 0), arg_str(&a, 1)) { let l = door(&io, &n); io.borrow_mut().doors.get_mut(&l).unwrap().cb = cb; } none() }))?;
        // ---- characters: leash, ai flags, party / follow, moves, attack
        let io = io!();
        reg("npc_leash_to_nav", Box::new(move |_, a| { let mut s = io.borrow_mut(); if let (Some(n), Some(v)) = (arg_str(&a, 0), arg_str(&a, 1)) && let Some(p) = s.pos_of(&v) && let Some(x) = s.actor_mut(&n) { let r = num(&a, 2).unwrap_or(2.0) as f32; x.leash = Some((p, r)); crate::sr2_combat::leash(&n, Vec3::new(-p.x, p.y, p.z), r); } none() }))?;
        let io = io!();
        reg("npc_leash_remove", Box::new(move |_, a| { if let Some(n) = arg_str(&a, 0) && let Some(x) = io.borrow_mut().actor_mut(&n) { x.leash = None; crate::sr2_combat::leash_remove(&n); } none() }))?;
        let io = io!();
        reg("set_ignore_ai_flag", Box::new(move |_, a| { if let Some(n) = arg_str(&a, 0) && let Some(x) = io.borrow_mut().actor_mut(&n) { x.ignore_ai = boolean(&a, 1).unwrap_or(true); crate::sr2_combat::set_ignore_ai(&n, x.ignore_ai); } none() }))?;
        let io = io!();
        reg("party_add_do", Box::new(move |_, a| {
            // party_add_do(player, {names}, optional)
            if let Some(Value::Table(t)) = a.get(1) { let mut s = io.borrow_mut(); for n in t.clone().sequence_values::<String>().flatten() { if let Some(x) = s.actor_mut(&n) { x.follow = true; crate::sr2_combat::follow(&n, crate::sr2_combat::PLAYER); log::info!("sr2mission57 lua: party_add {n}"); } } }
            none()
        }))?;
        let io = io!();
        reg("party_add", Box::new(move |_, a| { let mut s = io.borrow_mut(); for i in 0..a.len() { if let Some(n) = arg_str(&a, i) && !n.starts_with('#') && let Some(x) = s.actor_mut(&n) { x.follow = true; log::info!("sr2mission57 lua: party_add {n}"); } } none() }))?;
        let io = io!();
        reg("party_dismiss_all", Box::new(move |_, _| { for (n, x) in io.borrow_mut().actors.iter_mut() { if x.follow { crate::sr2_combat::go_idle(n); } x.follow = false; } none() }))?;
        let io = io!();
        reg("follower_make_independent", Box::new(move |_, a| { if let Some(n) = arg_str(&a, 0) && let Some(x) = io.borrow_mut().actor_mut(&n) { x.independent = boolean(&a, 1).unwrap_or(true); if x.follow { if x.independent { crate::sr2_combat::go_idle(&n) } else { crate::sr2_combat::follow(&n, crate::sr2_combat::PLAYER) } } } none() }))?;
        let io = io!();
        reg("npc_go_idle", Box::new(move |_, a| { if let Some(n) = arg_str(&a, 0) && let Some(x) = io.borrow_mut().actor_mut(&n) { x.goal = None; x.attack = None; crate::sr2_combat::go_idle(&n); } none() }))?;
        let io = io!();
        reg("move_to_do", Box::new(move |lua, a| {
            // move_to_do(name, nav or path, speed, retry, move_and_fire, is_path, idx) -> path index (0 = failed)
            let mut s = io.borrow_mut();
            let (Some(n), target) = (arg_str(&a, 0), a.get(1).cloned()) else { return one(Value::Integer(0)) };
            let nav = match target { Some(Value::String(t)) => t.to_string_lossy().to_string(), Some(Value::Table(t)) => { let i = num(&a, 6).unwrap_or(1.0).max(1.0) as i64; t.raw_get::<Option<String>>(i).ok().flatten().unwrap_or_default() } _ => String::new() };
            let _ = lua;
            let Some(p) = s.pos_of(&nav) else { log::warn!("sr2mission57 lua: move_to_do({n}, {nav}): unknown target"); return one(Value::Integer(0)) };
            // GUESSED speeds: 1 walk, 2 run, 3 sprint (m/s from the SR2 clip root speeds ~1.4 / 3.6 / 5.6)
            let sp = match num(&a, 2).unwrap_or(1.0) as i32 { i32::MIN..=1 => 1.4, 2 => 3.6, _ => 5.6 };
            s.move_seq += 1;
            let id = s.move_seq;
            if let Some(x) = s.actor_mut(&n) { x.goal = Some((p, sp, id)); crate::sr2_combat::order(&n, crate::sr2_combat::Order::MoveTo { at: Vec3::new(-p.x, p.y, p.z), speed: sp }); log::info!("sr2mission57 lua: move_to {n} -> {nav} {p:?} at {sp} m/s (#{id})"); } else if n.starts_with('#') { return one(Value::Integer(0)); }
            one(Value::Integer(id))
        }))?;
        let io = io!();
        reg("move_to_check_done", Box::new(move |_, a| {
            let id = num(&a, 0).unwrap_or(0.0) as i64;
            let s = io.borrow();
            let done = arg_str(&a, 1).and_then(|n| s.actors.get(&n.to_ascii_lowercase()).map(|x| x.dead || x.goal.is_none_or(|g| g.2 != id))).unwrap_or(true);
            one(Value::Boolean(done))
        }))?;
        let io = io!();
        reg("attack_do", Box::new(move |_, a| { if let (Some(n), Some(t)) = (arg_str(&a, 0), arg_str(&a, 1)) && let Some(x) = io.borrow_mut().actor_mut(&n) { x.attack = Some(t.clone()); x.goal = None; crate::sr2_combat::attack(&n, Some(&t)); log::info!("sr2mission57 lua: attack {n} -> {t}"); } none() }))?;
        let io = io!();
        reg("teleport", Box::new(move |_, a| {
            let (who, nav) = (arg_str(&a, 0).unwrap_or_default(), arg_str(&a, 1).unwrap_or_default());
            let mut s = io.borrow_mut();
            let to = s.navs.get(&nav.to_ascii_lowercase()).copied();
            if who.starts_with('#') { s.teleport = to; log::info!("sr2story55 lua: teleport({who}, {nav}) -> {to:?}"); }
            else if let Some((p, y)) = to && let Some(x) = s.actor_mut(&who) { x.pos = p; x.yaw = y; x.goal = None; }
            none()
        }))?;
        // ---- dialog / help / tutorial / objective / end
        let io = io!();
        reg("open_vint_dialog_do", Box::new(move |_, a| {
            let mut s = io.borrow_mut();
            let tags: Vec<String> = (0..4).map(|i| arg_str(&a, i).unwrap_or_default()).collect();
            // option keys tss01_tutorial / tss01_run_gun are not in static_US (GUESSED: the 'Play / Skip the Tutorial' strings)
            let fall = [None, None, Some(0xe0d5_afb0u32), Some(0xdef5_1f9fu32)];
            let txt: Vec<String> = tags.iter().enumerate().map(|(i, t)| s.text(t).or_else(|| fall[i].and_then(|h| s.strings.get(&h).map(|x| sr2_text(x)))).unwrap_or_else(|| t.clone())).collect();
            log::info!("sr2mission57 lua: open_vint_dialog {tags:?} -> {txt:?}");
            s.dialog = Some([txt[0].clone(), txt[1].clone(), txt[2].clone(), txt[3].clone()]);
            s.dialog_sel = 0;
            s.dialog_result = -1;
            none()
        }))?;
        let io = io!();
        reg("open_vint_dialog_check_done", Box::new(move |_, _| one(Value::Integer(io.borrow().dialog_result as i64))))?;
        let io = io!();
        reg("mission_help_table_do", Box::new(move |_, a| {
            let tag = arg_str(&a, 0).unwrap_or_default();
            let objective = boolean(&a, 1).unwrap_or(true);
            let mut s = io.borrow_mut();
            let Some(text) = s.text(&tag).or_else(|| (!on58()).then(|| format!("[{tag}]"))) else { log::info!("sr2mission58 lua: mission_help_table_do({tag}): no string in the PC tables, nothing shown"); return none() };
            log::info!("sr2mission57 lua: mission_help_table_do({tag}, objective {objective}) = {text:?}");
            if objective { s.objective = Some(text.clone()); }
            s.help = Some((text, 8.0)); // GUESSED on-screen time
            none()
        }))?;
        let io = io!();
        reg("tutorial_start", Box::new(move |_, a| {
            let tag = arg_str(&a, 0).unwrap_or_default();
            if crate::sr2_hud59::tutorial62(&tag) { log::info!("sr2mission57 lua: tutorial_start({tag}) -> retail tutorial popup (ui62)"); return none(); } // ui62
            let mut s = io.borrow_mut();
            // GUESSED: tutorial text = tut_<name> string (tut_sprint, tut_minimap VERIFIED present; 'combat' has none -> msn_tss01_melee)
            let t = s.text(&format!("tut_{tag}")).or_else(|| if tag == "combat" { s.text("tss01_melee") } else { None });
            log::info!("sr2mission57 lua: tutorial_start({tag}) = {t:?}");
            if let Some(t) = t { s.help = Some((t, 8.0)); }
            none()
        }))?;
        let io = io!();
        reg("mission_end_success", Box::new(move |_, a| { log::info!("sr2mission57 lua: mission_end_success({:?}) MISSION COMPLETE", arg_str(&a, 0)); let mut s = io.borrow_mut(); s.ended = Some(true); s.banner = Some(("MISSION COMPLETE".into(), 8.0)); none() }))?;
        let io = io!();
        reg("mission_end_failure", Box::new(move |_, a| { let why = arg_str(&a, 1).or_else(|| arg_str(&a, 0)).unwrap_or_default(); log::info!("sr2mission57 lua: mission_end_failure({why}) MISSION FAILED"); let mut s = io.borrow_mut(); let t = s.text(&why).unwrap_or_default(); s.ended = Some(false); s.banner = Some((format!("MISSION FAILED {t}"), 8.0)); none() }))?;
        let io = io!();
        reg("spawning_vehicles", Box::new(move |_, a| { let on = boolean(&a, 0).unwrap_or(true); io.borrow_mut().spawn_cars80 = Some(on); log::info!("dup80 lua: spawning_vehicles({on})"); none() }))?; // dup80 (was a stub: traffic kept spawning in tss01)
        let io = io!();
        reg("set_time_of_day", Box::new(move |_, a| { let t = num(&a, 0).unwrap_or(12.0) + num(&a, 1).unwrap_or(0.0) / 60.0; io.borrow_mut().tod = Some(t as f32); log::info!("sr2mission57 lua: set_time_of_day {t:.2}"); none() }))?;
        let io = io!();
        reg("rand_int", Box::new(move |_, a| { let (lo, hi) = (num(&a, 0).unwrap_or(0.0) as i64, num(&a, 1).unwrap_or(1.0) as i64); let r = io.borrow_mut().rand(); one(Value::Integer(lo + ((hi - lo + 1) as f64 * r) as i64)) }))?;
        let io = io!();
        reg("rand_float", Box::new(move |_, a| { let (lo, hi) = (num(&a, 0).unwrap_or(0.0), num(&a, 1).unwrap_or(1.0)); let r = io.borrow_mut().rand(); one(Value::Number(lo + (hi - lo) * r)) }))?;
        reg("max", Box::new(move |_, a| one(Value::Number(num(&a, 0).unwrap_or(0.0).max(num(&a, 1).unwrap_or(0.0))))))?;
        reg("get_max_hit_points", Box::new(move |_, a| one(Value::Number(arg_str(&a, 0).and_then(|n| crate::sr2_combat::max_health(&n)).unwrap_or(100.0) as f64))))?;
        // ---- sr2combat57 API (no-ops when STILWATER_SR2COMBAT57=0)
        reg("set_max_hit_points", Box::new(move |_, a| { if let (Some(n), Some(v)) = (arg_str(&a, 0), num(&a, 1)) { crate::sr2_combat::set_max_health(&n, v as f32); } none() }))?;
        reg("set_current_hit_points", Box::new(move |_, a| { if let (Some(n), Some(v)) = (arg_str(&a, 0), num(&a, 1)) { crate::sr2_combat::set_health(&n, v as f32); } none() }))?;
        reg("get_current_hit_points", Box::new(move |_, a| one(Value::Number(arg_str(&a, 0).and_then(|n| crate::sr2_combat::health(&n)).unwrap_or(100.0) as f64))))?;
        reg("character_set_damage_multiplier", Box::new(move |_, a| { if let (Some(n), Some(v)) = (arg_str(&a, 0), num(&a, 1)) { crate::sr2_combat::set_damage_multiplier(&n, v as f32); } none() }))?;
        reg("turn_invulnerable", Box::new(move |_, a| { if let Some(n) = arg_str(&a, 0) { crate::sr2_combat::set_invulnerable(&n, true); } none() }))?;
        reg("turn_vulnerable", Box::new(move |_, a| { if let Some(n) = arg_str(&a, 0) { crate::sr2_combat::set_invulnerable(&n, false); } none() }))?;
        reg("npc_combat_enable", Box::new(move |_, a| { if let Some(n) = arg_str(&a, 0) { crate::sr2_combat::set_combat_enabled(&n, boolean(&a, 1).unwrap_or(true)); } none() }))?;
        reg("character_prevent_flinching", Box::new(move |_, a| { if let Some(n) = arg_str(&a, 0) { crate::sr2_combat::set_prevent_flinch(&n, boolean(&a, 1).unwrap_or(true)); } none() }))?;
        let io = io!();
        reg("release_to_world", Box::new(move |_, a| { if let Some(n) = arg_str(&a, 0) { crate::sr2_combat::release(&n); if let Some(x) = io.borrow_mut().actor_mut(&n) { x.goal = None; x.attack = None; x.follow = false; x.leash = None; } } none() }))?;
        // ---- audio: no SR2 voice playback here (sr2audio57); show the voice_script line as a subtitle and report its length
        let io = io!();
        reg("audio_play_for_character_do", Box::new(move |_, a| {
            let name = arg_str(&a, 0).unwrap_or_default();
            let mut s = io.borrow_mut();
            let raw = [name.clone(), format!("{name}_1")].iter().find_map(|k| s.strings.get(&sr_formats::sr2_charmesh::sr2_name_crc(k)).cloned());
            // voice_script lines end in "\n<ms>" (e.g. 'Well, it sounds like they found the body...\n1000'); GUESSED: length from the text
            let text = raw.map(|r| sr2_text(r.rsplit_once('\n').filter(|(_, n)| n.trim().chars().all(|c| c.is_ascii_digit())).map_or(r.as_str(), |(t, _)| t)));
            let mut dur = text.as_ref().map_or(1.0, |t| (t.chars().count() as f32 * 0.065).clamp(1.5, 8.0));
            // sound61: the real SR2 wave (voice line variant / foley cue) at the speaker; its length drives subtitle, lips, blocking
            let who = arg_str(&a, 1).unwrap_or_default();
            let ty = arg_str(&a, 2).unwrap_or_default();
            let mut handle = -1i64;
            let mut text = text;
            if crate::sr2_sfx61::on() {
                let pos = s.pos_of(&who);
                if ty.eq_ignore_ascii_case("voice") || ty.is_empty() {
                    if let Some((h, d, line)) = crate::sr2_sfx61::voice61(&name, pos, who.starts_with('#')) {
                        handle = h; dur = d; crate::sr2_radio181::spoke181(d); // radio181
                        if let Some(r) = s.strings.get(&sr_formats::sr2_charmesh::sr2_name_crc(&line)).cloned() { text = Some(sr2_text(r.rsplit_once('\n').filter(|(_, n)| n.trim().chars().all(|c| c.is_ascii_digit())).map_or(r.as_str(), |(t, _)| t))); }
                    }
                } else if let Some((h, d)) = crate::sr2_sfx61::cue61(&name, pos) { handle = h; dur = d; }
            }
            log::info!("sr2mission57 lua: voice {name} ({who:?}) {dur:.1} s handle {handle}: {text:?}");
            if let Some(t) = text { s.subtitle = Some((t, dur)); }
            crate::sr2_lips60::speak(&who, dur); // sr2lips60
            Ok(MultiValue::from_iter([Value::Integer(handle), Value::Number(dur as f64)]))
        }))?;
        if crate::sr2_sfx61::on() { natives_audio61(&reg, &self.io)?; } else { // sound61: real audio natives; =0 old stubs
        for n in ["audio_play_do", "audio_play_for_mover_do", "audio_play_id_do", "audio_play_id_for_character_do", "audio_play_id_for_navpoint_do", "audio_play_for_character_weapon_do", "audio_play_emitting_id_for_navpoint"] {
            reg(n, Box::new(move |_, _| Ok(MultiValue::from_iter([Value::Integer(-1), Value::Number(0.0)]))))?;
        }
        } // sound61
        reg("character_is_ready_to_speak", Box::new(move |_, _| one(Value::Boolean(true))))?;
        reg("los_check_do", Box::new(move |_, _| one(Value::Boolean(true))))?;
        reg("persona_trigger_get_player_prefix", Box::new(move |lua, _| one(Value::String(lua.create_string(if crate::sr2_sfx61::on() { crate::sr2_sfx61::player_prefix() } else { "" })?))))?; // sound61: WM/BM/HM/WF/BF/HF + "PLAYER_..."
        reg("character_is_player", Box::new(move |_, a| one(Value::Boolean(arg_str(&a, 0).is_some_and(|n| n.starts_with('#'))))))?;
        reg("build_get_build_type", Box::new(move |_, _| one(Value::Integer(0))))?;
        if !crate::sr2_sfx61::on() { reg("audio_get_id", Box::new(move |_, _| one(Value::Integer(-1))))?; } // sound61: else natives_audio61
        if crate::sr2_npc65::on() { crate::sr2_npc65::natives(&reg)?; } // npc65
        Ok(())
    }

    /// sr2mission57: one world step after the script tick: triggers, doors, npc moves / follow, beatdown stub,
    /// QA autopilot, then the queued Lua callbacks (on_death / on_trigger / on_door_opened) start as threads.
    fn world57(&mut self, dt: f32) {
        let fire = {
            let mut s = self.io.borrow_mut();
            let s = &mut *s;
            s.t += dt;
            let pl = s.player;
            let mut fire = std::mem::take(&mut s.fire);
            for (n, t) in s.triggers.iter_mut() {
                if !t.enabled || (t.cb.is_empty() && t.exit_cb.is_empty()) { t.inside = false; continue; }
                // GUESSED: box in the nav frame (yaw about +Y), feet-relative, +0.3 m slack; obj102: or sphere
                let inside = t.inside102(pl);
                let orig = s.orig.get(n).cloned().unwrap_or_else(|| n.clone());
                if inside && !t.inside && !t.cb.is_empty() { log::info!("sr2mission57: trigger {orig} ENTER -> {}", t.cb); fire.push((t.cb.clone(), vec!["#PLAYER1#".into(), orig.clone()])); }
                if !inside && t.inside && !t.exit_cb.is_empty() { fire.push((t.exit_cb.clone(), vec!["#PLAYER1#".into(), orig])); }
                t.inside = inside;
            }
            for (n, d) in s.doors.iter_mut() {
                if d.locked || d.open || d.cb.is_empty() || d.leaf61 { continue; } // door61: real doors open by pushing
                if let Some(p) = d.pos && p.distance(pl) < 1.8 { // GUESSED reach
                    d.open = true;
                    let orig = s.orig.get(n).cloned().unwrap_or_else(|| n.clone());
                    log::info!("sr2mission57: door {orig} OPENED by the player -> {}", d.cb);
                    fire.push((d.cb.clone(), vec![orig]));
                }
            }
            // sr2combat57 owns combat NPCs: their deaths + positions come from sr2_combat (engine space -> game)
            let combat = crate::sr2_combat::enabled();
            let mut deaths = Vec::new();
            crate::sr2_mis103::tick103(&s.chars, s.ended, dt); // mis103: gang notoriety decay / preset teams
            for e in crate::sr2_combat::take_events() { crate::sr2_esc67::combat_event(&e); /* esc67 notoriety */ crate::sr2_mis103::combat_event103(&e, &s.chars); /* mis103 gang notoriety */ if let crate::sr2_combat::Event::Died { name, killer } = e { if crate::sr2_buddy86::downed86(&s, &name) { continue; } /* buddy86d: party member unconscious, not dead */ log::info!("sr2mission57: combat death {name} (killer {killer:?})"); deaths.push(name.to_ascii_lowercase()); } }
            let beat_env = std::env::var("STILWATER_SR2_BEAT57").map_or(true, |v| v.trim() != "0");
            let auto = s.auto || std::env::var("STILWATER_SR2_AUTO57").is_ok_and(|v| v.trim() == "1");
            for (n, a) in s.actors.iter_mut() {
                if a.dead || a.removed { a.speed_now = 0.0; continue; }
                if combat && let Some((p, y)) = crate::sr2_combat::pos(n) {
                    if !a.csync {
                        // push the orders the script gave before the fighter existed
                        a.csync = true;
                        let e = |v: Vec3| Vec3::new(-v.x, v.y, v.z);
                        if let Some((c, r)) = a.leash { crate::sr2_combat::leash(n, e(c), r); }
                        if a.ignore_ai { crate::sr2_combat::set_ignore_ai(n, true); }
                        if let Some(t) = &a.attack { crate::sr2_combat::attack(n, Some(t)); }
                        else if let Some((g, sp, _)) = a.goal { crate::sr2_combat::order(n, crate::sr2_combat::Order::MoveTo { at: e(g), speed: sp }); }
                        else if a.follow && !a.independent { crate::sr2_combat::follow(n, crate::sr2_combat::PLAYER); }
                        log::info!("sr2mission57: {n} orders synced to sr2combat57 (follow {} leash {:?} attack {:?} goal {:?})", a.follow, a.leash, a.attack, a.goal);
                    }
                    // QA autopilot: kill-marked combat npc next to the player dies (sr2combat57 needs real input otherwise)
                    if auto && s.markers.get(n) == Some(&true) && a.pos.distance(pl) < 2.5 { a.beat += dt; if a.beat >= 2.0 { crate::sr2_combat::set_health(n, 0.0); deaths.push(n.clone()); } }
                    let np = Vec3::new(-p.x, p.y, p.z);
                    a.speed_now = if dt > 0.0 { np.distance(a.pos) / dt } else { 0.0 };
                    a.pos = np;
                    a.yaw = -y;
                    if let Some((g, _, _)) = a.goal && Vec3::new(g.x - np.x, 0.0, g.z - np.z).length() < 0.6 { a.goal = None; }
                    if crate::sr2_combat::is_dead(n) && !deaths.contains(n) { deaths.push(n.clone()); }
                    continue;
                }
                let mut want: Option<(Vec3, f32, f32)> = None; // target, speed, stop distance
                if let Some((g, sp, _)) = a.goal { want = Some((g, sp, 0.35)); }
                else if let Some(t) = &a.attack && t.starts_with('#') { want = Some((pl, 3.6, 1.1)); } // TODO sr2combat57: real attack
                else if a.follow && !a.independent {
                    let d = a.pos.distance(pl);
                    if d > 2.6 || a.speed_now > 0.0 { want = Some((pl, if d > 7.0 { 5.6 } else if d > 3.5 { 3.6 } else { 1.4 }, 1.8)); }
                }
                a.speed_now = 0.0;
                if let Some((g, sp, stop)) = want {
                    let mut d = g - a.pos;
                    d.y = 0.0;
                    let dist = d.length();
                    if dist <= stop {
                        if a.goal.is_some() { a.goal = None; }
                    } else {
                        let step = (sp * dt).min(dist - stop * 0.9);
                        let dir = d / dist;
                        a.pos += dir * step;
                        a.pos.y += (g.y - a.pos.y) * (dt * 4.0).min(1.0);
                        a.yaw = dir.x.atan2(dir.z); // GUESSED facing convention (same as cts orient)
                        a.speed_now = sp;
                    }
                }
                if let Some((c, r)) = a.leash { let mut o = a.pos - c; o.y = 0.0; if o.length() > r { a.pos = c + o.normalize() * r + Vec3::Y * (a.pos.y - c.y); } }
                // TODO sr2combat57: beatdown stub - standing next to a kill-marked npc for 2 s kills it (STILWATER_SR2_BEAT57=0 off)
                if beat_env && s.markers.get(n) == Some(&true) && a.pos.distance(pl) < 1.6 { a.beat += dt; if a.beat >= 2.0 { deaths.push(n.clone()); } } else { a.beat = 0.0; }
            }
            s.fire = fire;
            for n in deaths { s.kill(&n, "beatdown stub (TODO sr2combat57)"); }
            // QA autopilot: STILWATER_SR2_AUTO57=1 answers dialogs, walks (teleports) to the marked target every 2 s
            if (s.auto || std::env::var("STILWATER_SR2_AUTO57").is_ok_and(|v| v.trim() == "1")) && (s.t % 2.0) < dt && !(on58() && s.player_veh.is_some()) {
                if s.dialog.is_some() && s.dialog_result < 0 && std::env::var_os("STILWATER_DLG61_QA").is_none() { // dialog61: QA drives the retail box
                    s.dialog_result = std::env::var("STILWATER_SR2_CHOICE57").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0);
                    log::info!("sr2mission57 auto: dialog choice {}", s.dialog_result);
                    s.dialog = None;
                } else {
                    let mut ms: Vec<(String, bool)> = s.markers.iter().map(|(k, v)| (k.clone(), *v)).collect();
                    ms.sort_by_key(|m| (!m.1, m.0.clone()));
                    // flow61: markers on disabled triggers are leftovers (tss01 END_ROOFTOP keeps its marker after firing) -> skip them
                    if crate::sr2_flow61::on61() { ms.retain(|(m, _)| s.triggers.get(m).is_none_or(|t| t.enabled)); }
                    // sr2mission58: no marker -> the next unlocked closed door the script waits on (retail: the corridor leads there)
                    if ms.is_empty() && on58() && let Some((n, _)) = s.doors.iter().filter(|(_, d)| !d.cb.is_empty() && !d.locked && !d.open && d.pos.is_some()).min_by_key(|(n, _)| (*n).clone()) { ms.push((n.clone(), false)); }
                    if let Some((m, _)) = ms.first() && let Some(p) = s.pos_of(m).or_else(|| s.doors.get(m).and_then(|d| d.pos)) {
                        let mut yaw = s.triggers.get(m).map_or(0.0, |t| t.yaw);
                        let p = if s.actors.contains_key(m) {
                            // flow61: approach the npc from the player's side, facing him (old +1.2 m x put the player on the doctor's bed
                            // -> follow camera pulled into the head: s60 c_sheet)
                            let d = Vec3::new(p.x - pl.x, 0.0, p.z - pl.z);
                            if crate::sr2_flow61::on61() && d.length() > 0.3 { let d = d.normalize(); yaw = d.x.atan2(-d.z); p - d * 1.2 } else { p + Vec3::new(1.2, 0.0, 0.0) }
                        } else { p };
                        log::info!("sr2mission57 auto: player -> marker {m} {p:?}");
                        s.teleport = Some((p, yaw));
                    }
                }
            }
            if let Some(b) = s.subtitle.as_mut() { b.1 -= dt; }
            if s.subtitle.as_ref().is_some_and(|b| b.1 <= 0.0) { s.subtitle = None; }
            if let Some(b) = s.banner.as_mut() { b.1 -= dt; }
            if s.banner.as_ref().is_some_and(|b| b.1 <= 0.0) { s.banner = None; }
            std::mem::take(&mut s.fire)
        };
        for (cb, args) in fire {
            let lua = self.host.lua();
            let args: Vec<Value> = args.iter().filter_map(|x| lua.create_string(x).ok().map(Value::String)).collect();
            match self.host.spawn(&cb, args) { Ok(_) => log::info!("sr2mission57: callback {cb} started"), Err(e) => log::warn!("sr2mission57: callback {cb}: {e}") }
        }
    }

    /// sr2mission58: natives tss01 needs past the tutorial doors: checkpoints, vehicles (enter / pathfind / exists),
    /// actions, damage callbacks, mission success (SAVE57 + end cutscene) and failure (retry).
    fn natives58(&self) -> mlua::Result<()> {
        let h = &self.host;
        let reg = |n: &str, f: Box<dyn Fn(&mlua::Lua, MultiValue) -> mlua::Result<MultiValue>>| h.register(n, f);
        let none = || Ok(MultiValue::new());
        let one = |v: Value| Ok(MultiValue::from_iter([v]));
        let num = |a: &MultiValue, i: usize| -> Option<f64> { match a.get(i)? { Value::Number(n) => Some(*n), Value::Integer(n) => Some(*n as f64), _ => None } };
        macro_rules! io { () => { self.io.clone() } }
        let io = io!();
        reg("cutscene_play_check_done", Box::new(move |_, _| one(Value::Boolean(!io.borrow().cutscene_running && !creator_held58()))))?;
        for n in ["action_play_is_finished", "action_play_custom_do", "vehicle_enter_group_check_done", "character_is_ready", "human_check_resource_loaded", "character_check_resource_loaded", "camera_script_is_finished", "bink_movie_done", "dialog_characters_ready"] { reg(n, Box::new(move |_, _| one(Value::Boolean(true))))?; }
        let io = io!();
        reg("mission_set_checkpoint", Box::new(move |_, a| { if let Some(c) = arg_str(&a, 0) { log::info!("sr2mission58 lua: checkpoint {c}"); let mut s = io.borrow_mut(); if chkpos78() { cp78_save(&s.mission_name, &c, s.player); } s.checkpoint = Some(c); } none() }))?; // tss78 CHKPOS78: remember where the checkpoint was reached
        let io = io!();
        reg("turn_to_do", Box::new(move |_, a| {
            let mut s = io.borrow_mut();
            if let (Some(n), Some(t)) = (arg_str(&a, 0), arg_str(&a, 1)) && let Some(p) = s.pos_of(&t) && let Some(x) = s.actor_mut(&n) { let d = p - x.pos; if d.length() > 0.01 { x.yaw = d.x.atan2(d.z); } }
            none()
        }))?;
        // ---- vehicles
        fn board(s: &mut Io, who: &str, veh: &str) {
            let (w, v) = (who.to_ascii_lowercase(), veh.to_ascii_lowercase());
            for x in s.vehicles.values_mut() { x.riders.retain(|r| *r != w); }
            let Some(x) = s.vehicles.get_mut(&v) else { log::warn!("sr2mission58 lua: enter unknown vehicle {veh}"); return };
            x.riders.push(w.clone());
            let x = x.clone(); // ride75 HIDE75
            let show = s.show_on_board75(&x);
            if let Some(x) = s.vehicles.get_mut(&v) { if show { x.shown = true; } else { log::info!("ride75 HIDE75: {veh} stays hidden (group {} hidden) - {who} boards", x.group); } }
            let p = x.pos;
            if w.starts_with('#') { s.player_veh = Some(v.clone()); s.player = p; } else if let Some(a) = s.actor_mut(&w) { a.pos = p; a.goal = None; }
            log::info!("sr2mission58 lua: {who} enters {veh}");
        }
        let io = io!();
        reg("vehicle_enter_do", Box::new(move |_, a| { if let (Some(n), Some(v)) = (arg_str(&a, 0), arg_str(&a, 1)) { let mut g = io.borrow_mut(); if crate::sr2_buddy86::lua_enter92(&mut g, &n, &v, num(&a, 3).filter(|k| *k >= 0.0).map(|k| k as usize)) { return one(Value::Boolean(true)); } /* ride92 */ board(&mut g, &n, &v); if let Some(k) = num(&a, 3) && k >= 0.0 { g.seat62.insert(n.to_ascii_lowercase(), k as usize); } } one(Value::Boolean(true)) }))?;
        let io = io!();
        reg("vehicle_enter_group_do", Box::new(move |_, a| {
            if let (Some(v), Some(Value::Table(t))) = (arg_str(&a, 0), a.get(2)) { let mut s = io.borrow_mut(); for n in t.clone().sequence_values::<String>().flatten() { board(&mut s, &n, &v); } }
            one(Value::Boolean(true))
        }))?;
        let io = io!();
        reg("vehicle_enter_check_done", Box::new(move |_, a| { let _ = &io; one(Value::Integer(arg_str(&a, 0).and_then(|n| crate::sr2_buddy86::lua_enter_done92(&n)).unwrap_or(1))) }))?; // ride92: 0 while walking / getting in
        let io = io!();
        reg("character_is_in_vehicle", Box::new(move |_, a| {
            let s = io.borrow();
            let n = arg_str(&a, 0).unwrap_or_default().to_ascii_lowercase();
            let want = arg_str(&a, 1).map(|v| v.to_ascii_lowercase());
            let r = s.vehicles.iter().any(|(k, v)| v.riders.contains(&n) && want.as_ref().is_none_or(|w| w == k));
            // obj102: retail character_is_in_vehicle(player) with no vehicle = in ANY vehicle; a traffic car the player took is not a cts
            // $Vehicle (no riders entry) -> was false (tss02 timer_start waited for 100 m instead of 'in a car'). =0 old.
            let r = r || (obj102_on() && want.is_none() && n.starts_with('#') && player_car102());
            one(Value::Boolean(r))
        }))?;
        let io = io!();
        reg("get_char_vehicle_name", Box::new(move |lua, a| {
            let s = io.borrow();
            let n = arg_str(&a, 0).unwrap_or_default().to_ascii_lowercase();
            let v = s.vehicles.iter().find(|(_, v)| v.riders.contains(&n)).map(|(k, _)| s.orig.get(k).cloned().unwrap_or_else(|| k.clone())).unwrap_or_default();
            one(Value::String(lua.create_string(&v)?))
        }))?;
        let io = io!();
        reg("character_evacuate_from_all_vehicles", Box::new(move |_, a| {
            let mut s = io.borrow_mut();
            let n = arg_str(&a, 0).unwrap_or_default().to_ascii_lowercase();
            for v in s.vehicles.values_mut() { v.riders.retain(|r| *r != n); }
            if n.starts_with('#') { s.player_veh = None; }
            none()
        }))?;
        let io = io!();
        reg("vehicle_exists", Box::new(move |_, a| { let s = io.borrow(); one(Value::Boolean(arg_str(&a, 0).and_then(|n| s.vehicles.get(&n.to_ascii_lowercase())).is_some_and(|v| v.shown && !v.destroyed))) }))?;
        let io = io!();
        reg("vehicle_is_destroyed", Box::new(move |_, a| { let s = io.borrow(); one(Value::Boolean(arg_str(&a, 0).and_then(|n| s.vehicles.get(&n.to_ascii_lowercase())).is_some_and(|v| v.destroyed))) }))?;
        let io = io!();
        reg("vehicle_pathfind_to_do", Box::new(move |_, a| {
            // ug_lib: vehicle_pathfind_to_do(name, stop_at_goal, suppress_errors, count, {targets...}) -> started
            let mut s = io.borrow_mut();
            let Some(n) = arg_str(&a, 0) else { return one(Value::Boolean(false)) };
            let cnt = num(&a, 3).unwrap_or(1.0).max(1.0) as i64;
            let mut pts = Vec::new();
            if let Some(Value::Table(t)) = a.get(4) {
                for i in 1..=cnt {
                    let Ok(Some(x)) = t.raw_get::<Option<String>>(i) else { continue };
                    let l = x.to_ascii_lowercase();
                    if let Some(navs) = s.paths.get(&l) { pts.extend(navs.iter().filter_map(|v| s.navs.get(v).map(|p| p.0))); } else if let Some(p) = s.pos_of(&l) { pts.push(p); }
                }
            }
            let Some(v) = s.vehicles.get_mut(&n.to_ascii_lowercase()) else { return one(Value::Boolean(false)) };
            log::info!("sr2mission58 lua: vehicle {n} pathfind {} nodes", pts.len());
            v.moving = !pts.is_empty();
            v.path = pts;
            v.shown = true;
            if v.speed <= 0.0 { v.speed = 14.0; } // GUESSED cruise speed m/s (no retail AI driving here)
            one(Value::Boolean(v.moving))
        }))?;
        let io = io!();
        reg("vehicle_pathfind_check_done", Box::new(move |_, a| { let s = io.borrow(); let m = arg_str(&a, 0).and_then(|n| s.vehicles.get(&n.to_ascii_lowercase())).is_some_and(|v| v.moving); one(Value::Integer(if m { 0 } else { 1 })) }))?;
        let io = io!();
        reg("teleport", Box::new(move |_, a| {
            let (who, nav) = (arg_str(&a, 0).unwrap_or_default(), arg_str(&a, 1).unwrap_or_default());
            let mut s = io.borrow_mut();
            let to = s.navs.get(&nav.to_ascii_lowercase()).copied();
            if who.starts_with('#') { s.teleport = to; s.player_veh = None; for v in s.vehicles.values_mut() { v.riders.retain(|r| !r.starts_with('#')); } log::info!("sr2story55 lua: teleport({who}, {nav}) -> {to:?}"); }
            else if let Some((p, y)) = to {
                let l = who.to_ascii_lowercase();
                if let Some(v) = s.vehicles.get_mut(&l) { v.pos = p; v.yaw = y; v.shown = true; }
                else if let Some(x) = s.actor_mut(&who) { x.pos = p; x.yaw = y; x.goal = None; if crate::sr2_flow62::on62() && crate::sr2_combat::exists(&l) { crate::sr2_combat::add(&l, Vec3::new(-p.x, p.y, p.z), -y, false, ""); log::info!("flow62: teleport npc {who} -> {nav}"); } } // flow62: the combat body is the npc's real position
            }
            none()
        }))?;
        // ---- damage
        let io = io!();
        reg("on_damage", Box::new(move |_, a| {
            let mut s = io.borrow_mut();
            if let (Some(cb), Some(n)) = (arg_str(&a, 0), arg_str(&a, 1)) {
                if cb.is_empty() { s.on_damage58.remove(&n.to_ascii_lowercase()); } else { s.on_damage58.insert(n.to_ascii_lowercase(), (cb, num(&a, 2).unwrap_or(1.0) as f32)); }
            }
            none()
        }))?;
        // ---- end
        let io = io!();
        reg("mission_end_success", Box::new(move |_, a| {
            let mut s = io.borrow_mut();
            let id = arg_str(&a, 0).unwrap_or_else(|| s.mission_name.clone());
            let cs = arg_str(&a, 1);
            log::info!("sr2mission58 lua: mission_end_success({id}, {cs:?}) MISSION COMPLETE");
            if s.ended.is_none() { crate::sr2fix57::mission_set57(&id, true); }
            s.ended = Some(true);
            s.retry_t = None;
            if !crate::sr2_hud59::mission_end62(true, &id, "") { s.banner = Some(("MISSION COMPLETE".into(), 8.0)); } // ui62: retail completion screen
            // retail: the end cutscene (TSSP01-02) plays after the success screen
            if let Some(c) = cs.filter(|c| !c.is_empty()) { s.success_cs = Some(c.clone()); s.cutscene = Some(c.to_ascii_lowercase()); s.cutscene_running = true; s.cutscene_teleport = if crate::sr2_story64::on() { match a.get(2) { Some(Value::Table(t)) => t.raw_get::<Option<String>>(1).ok().flatten(), _ => None } } else { None }; } // story64: retail 3rd arg {LOCAL_PLAYER_FINISH, ..} = where the player stands after the end cutscene
            s.player_veh = None;
            none()
        }))?;
        let io = io!();
        reg("mission_end_failure", Box::new(move |_, a| {
            let why = arg_str(&a, 1).or_else(|| arg_str(&a, 0)).unwrap_or_default();
            let mut s = io.borrow_mut();
            if s.ended == Some(true) || s.retry_t.is_some() { return none(); }
            let t = s.text(&why).unwrap_or_default();
            log::info!("sr2mission58 lua: mission_end_failure({why}) = {t:?} MISSION FAILED -> retry at {:?}", s.checkpoint);
            s.ended = Some(false);
            // ui62: retail completion failure screen; the retry waits for its Retry button (sr2_hud59::take_completion62)
            let why_tag = [format!("msn_{why}"), why.clone()].into_iter().find(|k| s.strings.contains_key(&sr_formats::sr2_charmesh::sr2_name_crc(k))).unwrap_or(why.clone());
            if (crate::sr2_hud59::fail67_on() && crate::sr2_hud59::mission_fail67(&s.mission_name.clone(), &why_tag, s.checkpoint.is_none(), 0.0)) || crate::sr2_hud59::mission_end62(false, &s.mission_name.clone(), &why_tag) { s.banner = None; s.retry_t = Some(f32::MAX); } else { // ui67: + checkpoint flag
            s.banner = Some((format!("MISSION FAILED  {t}"), 6.0));
            s.retry_t = Some(6.0); // GUESSED: retail shows the failure screen (Retry / Quit); we retry from the last checkpoint
            }
            none()
        }))?;
        Ok(())
    }

    /// sr2mission58: world step before world57: npcs fire triggers + open doors, vehicles drive their paths (player rides),
    /// on_damage callbacks, player death -> mission failure.
    fn world58(&mut self, dt: f32) {
        let mut s = self.io.borrow_mut();
        let s = &mut *s;
        let mut fire = Vec::new();
        // story69 TRIG69: only the player's party (followers, e.g. Carlos at the key door) fires mission triggers, not every npc.
        // Retail tss01 comments: cancel trigger "Once any player (local or remote) have reached this point" - s68 job 7955: guard
        // c013 standing in tss01_$cancel fired it at wp11 (heli ambush + run&gun 4 disabled before the player got there),
        // dock guard dg07 fired the heli ambush 150 m ahead of the player. GUESSED: followers count (tss01_carlos_take_lead needs Carlos).
        let trig69 = std::env::var("STILWATER_TRIG69").map_or(true, |v| v.trim() != "0");
        let live: Vec<(String, Vec3)> = s.actors.iter().filter(|(_, a)| !a.dead && !a.removed && (!trig69 || a.follow)).map(|(n, a)| (n.clone(), a.pos)).collect();
        for (tn, t) in s.triggers.iter_mut() {
            if !t.enabled || (t.cb.is_empty() && t.exit_cb.is_empty()) { t.npcs_in.clear(); continue; }
            for (n, p) in &live {
                let inside = t.inside102(*p); // obj102: box or sphere
                let was = t.npcs_in.contains(n);
                let on = s.orig.get(n).cloned().unwrap_or_else(|| n.clone());
                let ot = s.orig.get(tn).cloned().unwrap_or_else(|| tn.clone());
                if inside && !was { t.npcs_in.insert(n.clone()); if !t.cb.is_empty() { log::info!("sr2mission58: trigger {ot} ENTER by {on} -> {}", t.cb); fire.push((t.cb.clone(), vec![on.clone(), ot.clone()])); } }
                if !inside && was { t.npcs_in.remove(n); if !t.exit_cb.is_empty() { fire.push((t.exit_cb.clone(), vec![on, ot])); } }
            }
        }
        for (dn, d) in s.doors.iter_mut() {
            if d.locked || d.open || d.cb.is_empty() || d.leaf61 { continue; } // door61: real doors open by pushing
            let Some(p) = d.pos else { continue };
            if let Some((n, _)) = live.iter().find(|(_, q)| Vec3::new(q.x - p.x, 0.0, q.z - p.z).length() < 1.5 && (q.y - p.y).abs() < 2.0) {
                d.open = true;
                let o = s.orig.get(dn).cloned().unwrap_or_else(|| dn.clone());
                log::info!("sr2mission58: door {o} OPENED by {n} -> {}", d.cb);
                fire.push((d.cb.clone(), vec![o]));
            }
        }
        // vehicles: node to node at their speed (GUESSED 14 m/s), flat, facing the travel direction
        let bm79 = crate::sr2_boatmov79::on(); // boatmov79: boats steer along their path (no yaw snap, ramps, turn rate)
        for (vn, v) in s.vehicles.iter_mut() {
            if bm79 && crate::sr2_boatmov79::is_boat(&v.kind) { crate::sr2_boatmov79::step(vn, v, dt); continue; } // boatmov79
            if !v.moving { continue; }
            let mut step = v.speed * dt;
            while step > 0.0 && !v.path.is_empty() {
                let mut d = v.path[0] - v.pos;
                let dist = d.length();
                if dist <= step { v.pos = v.path.remove(0); step -= dist; continue; }
                d /= dist;
                v.pos += d * step;
                v.yaw = if crate::sr2_cam79::yaw79_on() { crate::sr2_cam79::turn79(v.yaw, d.x.atan2(d.z), dt) } else { d.x.atan2(d.z) }; // cam79: no yaw snap at path nodes (seat 7.8 m aft jumped up to 9 m)
                step = 0.0;
            }
            if v.path.is_empty() { v.moving = false; log::info!("sr2mission58: vehicle {vn} reached the end of its path {:?}", v.pos); }
        }
        if bm79 { let pv = s.player_veh.clone(); crate::sr2_boatmov79::motion(&mut s.vehicles, pv.as_deref(), dt); } // boatmov79: hull heave / pitch / roll -> Veh.mov79 (xform62)
        let rides: Vec<(String, Vec3, f32)> = s.vehicles.values().filter(|v| v.shown).flat_map(|v| v.riders.iter().map(move |r| (r.clone(), v.pos, v.yaw))).collect();
        s.ride58 = None;
        for (r, p, y) in rides {
            if r.starts_with('#') { s.player = p; s.ride58 = Some((p, y)); } else if let Some(a) = s.actors.get_mut(&r) { a.pos = p; a.yaw = y; }
        }
        // on_damage(cb, char, fraction): fires once when health drops below the fraction (sr2combat57 health)
        let mut dmg = Vec::new();
        for (n, (cb, frac)) in s.on_damage58.iter() {
            let key = if n.starts_with('#') { crate::sr2_combat::PLAYER } else { n.as_str() };
            if let (Some(h), Some(m)) = (crate::sr2_combat::health(key), crate::sr2_combat::max_health(key)) && m > 0.0 && h / m <= *frac { dmg.push(n.clone()); fire.push((cb.clone(), vec![s.orig.get(n).cloned().unwrap_or_else(|| n.to_ascii_uppercase())])); }
        }
        for n in dmg { s.on_damage58.remove(&n); log::info!("sr2mission58: on_damage {n} fired"); }
        // player death -> mission failure (retail: failure screen + retry at the last checkpoint)
        if crate::sr2_combat::enabled() && crate::sr2_combat::is_dead(crate::sr2_combat::PLAYER) && s.ended.is_none() && s.retry_t.is_none() {
            log::info!("sr2mission58: PLAYER DIED -> MISSION FAILED (retry at {:?})", s.checkpoint);
            s.ended = Some(false);
            // ui67 FAIL67: retail completion failure screen 'You died.' (MISSION_FAILURE_DIED_TEXT) after the death (delay GUESSED 2.5 s)
            if crate::sr2_hud59::mission_fail67(&s.mission_name.clone(), "MISSION_FAILURE_DIED_TEXT", s.checkpoint.is_none(), 2.5) { s.banner = None; s.retry_t = Some(f32::MAX); } else {
            s.banner = Some(("MISSION FAILED  You died".into(), 6.0)); // GUESSED text
            s.retry_t = Some(6.0);
            }
        }
        if s.retry_t.is_some_and(|t| t == f32::MAX) && let Some(r) = Some(crate::sr2_hud59::take_completion62()).filter(|r| *r >= 0) { // ui67: take the button only while the failure screen waits
            // ui67: COMPLETION_RESTART (0) = from the mission start, COMPLETION_RESTART_FROM_CHECKPOINT (1) = last checkpoint (completion.lua)
            if crate::sr2_hud59::fail67_on() && r == 0 { s.checkpoint = None; }
            if r == 2 && crate::sr2_hud59::fail67_on() { // look69: COMPLETION_EXIT (completion.lua completion_exit_callback) = quit the mission, no retry
                log::info!("look69: completion result 2 (EXIT MISSION) -> leave {} (no retry)", s.mission_name);
                s.exit69 = true; s.retry_t = None;
            } else {
            log::info!("ui67: completion result {r} -> retry at {:?}", s.checkpoint);
            s.retry_t = Some(0.0);
            }
        } // ui62: completion Retry
        if let Some(t) = s.retry_t.as_mut() { *t -= dt; }
        s.fire.extend(fire);
    }

    /// sr2mission57: key press while the mission runs (dialog: Up/Down or 1/2, Enter/E/Space picks). True = used.
    pub(crate) fn key(&mut self, code: winit::keyboard::KeyCode) -> bool {
        use winit::keyboard::KeyCode as K;
        let mut s = self.io.borrow_mut();
        if s.dialog.is_none() || s.dialog_result >= 0 { return false; }
        match code {
            K::ArrowUp | K::ArrowDown | K::KeyW | K::KeyS => s.dialog_sel = 1 - s.dialog_sel,
            K::Digit1 => s.dialog_sel = 0,
            K::Digit2 => s.dialog_sel = 1,
            K::Enter | K::NumpadEnter | K::KeyE | K::Space => { s.dialog_result = s.dialog_sel; s.dialog = None; log::info!("sr2mission57: dialog choice {}", s.dialog_result); }
            _ => return false,
        }
        true
    }

    /// sr2mission57: mission HUD: objective, help line, markers over npcs / triggers, choice dialog, end banner.
    pub(crate) fn draw_ui(&self, out: &mut Vec<sr_ui::UiQuad>, font: &sr_ui::FontAtlas, w: f32, h: f32, cam: &sr_render::FlyCamera) {
        let s = self.io.borrow();
        let px = (h * 0.03).max(14.0);
        let hud60 = crate::sr2_hud59::active60(); // sr2hud60: retail HUD shows help/subtitles/blips itself
        if !hud60 && let Some((t, _)) = s.help.as_ref() {
            sr_ui::text(out, font, t, w * 0.5, h * 0.80, px, [1.0, 1.0, 1.0, 1.0], sr_ui::Align::Center);
        }
        if !on57() { return; }
        if !hud60 && let Some(o) = s.objective.as_ref() { // sr2hud60
            out.push(sr_ui::UiQuad::solid(w * 0.02, h * 0.06, w * 0.34, px * 1.5, [0.0, 0.0, 0.0, 0.45]));
            sr_ui::text(out, font, o, w * 0.03, h * 0.06 + px * 0.25, px * 0.9, [1.0, 1.0, 1.0, 1.0], sr_ui::Align::Left);
        }
        // markers: kill = red, location = teal (retail colours of the [color:red]/[color:teal] markup)
        let (f, r) = (cam.forward(), cam.right());
        let up = r.cross(f);
        let th = (cam.fov_y_deg.to_radians() * 0.5).tan();
        for (m, kill) in s.markers.iter().filter(|_| !hud60) { // sr2hud60
            let Some(p) = s.pos_of(m) else { continue };
            let e = Vec3::new(-p.x, p.y + if *kill { 2.2 } else { 1.0 }, p.z);
            let d = e - cam.pos;
            let z = d.dot(f);
            if z < 0.3 { continue; }
            let (x, y) = (d.dot(r) / z / th / (w / h), d.dot(up) / z / th);
            if x.abs() > 1.1 || y.abs() > 1.1 { continue; }
            let (sx, sy) = ((x * 0.5 + 0.5) * w, (0.5 - y * 0.5) * h);
            let c = if *kill { [0.95, 0.15, 0.1, 0.95] } else { [0.1, 0.85, 0.85, 0.95] };
            let k = (px * 0.8).max(10.0);
            out.push(sr_ui::UiQuad::solid(sx - k * 0.5, sy - k * 0.5, k, k, c));
            let dist = d.length();
            sr_ui::text(out, font, &format!("{dist:.0} m"), sx, sy + k * 0.6, px * 0.6, c, sr_ui::Align::Center);
        }
        if let Some(dl) = s.dialog.as_ref().filter(|_| !crate::sr2_hud59::dlg61_shown()) { // dialog61: retail dialog_box shows it
            let (bw, bh) = (w * 0.46, px * 8.0);
            let (bx, by) = ((w - bw) * 0.5, (h - bh) * 0.5);
            out.push(sr_ui::UiQuad::solid(bx, by, bw, bh, [0.02, 0.02, 0.05, 0.88]));
            sr_ui::text(out, font, &dl[0], w * 0.5, by + px * 0.6, px * 1.2, [1.0, 0.85, 0.3, 1.0], sr_ui::Align::Center);
            sr_ui::text(out, font, &dl[1], w * 0.5, by + px * 2.4, px * 0.75, [1.0, 1.0, 1.0, 1.0], sr_ui::Align::Center);
            for i in 0..2 {
                let y = by + px * (4.3 + 1.6 * i as f32);
                let sel = s.dialog_sel == i as i32;
                if sel { out.push(sr_ui::UiQuad::solid(bx + bw * 0.2, y - px * 0.2, bw * 0.6, px * 1.4, [0.6, 0.45, 0.1, 0.8])); }
                sr_ui::text(out, font, &format!("{}  {}", i + 1, dl[2 + i]), w * 0.5, y, px, [1.0, 1.0, 1.0, 1.0], sr_ui::Align::Center);
            }
        }
        if !hud60 && let Some((t, _)) = s.subtitle.as_ref() { // sr2hud60
            sr_ui::text(out, font, t, w * 0.5, h * 0.88, px * 0.85, [0.95, 0.95, 0.75, 1.0], sr_ui::Align::Center);
        }
        if let Some((b, _)) = s.banner.as_ref() {
            sr_ui::text(out, font, b, w * 0.5, h * 0.35, px * 2.2, [1.0, 0.8, 0.2, 1.0], sr_ui::Align::Center);
        }
    }

    pub(crate) fn stubbed(&self) -> Vec<String> { self.host.stubbed() }
    pub(crate) fn host83(&self) -> &ScriptHost { &self.host } // next83: coverage census / shared natives
    /// story65 QA (STILWATER_QA_KEYS61 't:kill=name'): kill a mission npc (combat body removed) to test past a fight.
    pub(crate) fn qa_kill65(&self, name: &str) { let l = name.to_ascii_lowercase(); if l.starts_with('#') { crate::sr2_combat::damage66(crate::sr2_combat::PLAYER, 1.0e6, "qa"); return; } /* ui67: QA kill=#player1# = real death */ crate::sr2_combat::remove(&l); self.io.borrow_mut().kill(&l, "QA kill65"); }
    pub(crate) fn errors(&self) -> Vec<String> { self.host.errors() }
}

#[cfg(test)]
mod tests {
    /// sr2story55: run tss01 headless for 30 s (cutscene skipped instantly); prints natives called + errors.
    #[test]
    fn sr2story55_mission_headless() {
        let _ = env_logger::builder().is_test(true).try_init();
        let mut m = match super::Sr2Mission::start("tss01") { Ok(m) => m, Err(e) => { println!("sr2story55 headless: start failed: {e:#}"); return } };
        for i in 0..1800 {
            m.tick(1.0 / 60.0);
            let mut io = m.io.borrow_mut();
            if let Some(c) = io.cutscene.take() { println!("sr2story55 headless: frame {i} cutscene {c}"); io.cutscene_running = false; }
            if let Some(t) = io.teleport.take() { println!("sr2story55 headless: frame {i} teleport {t:?}"); }
            if let Some((h, _)) = io.help.as_ref() && i % 60 == 0 { println!("sr2story55 headless: frame {i} help {h:?}"); }
        }
        println!("sr2story55 headless: errors {:?}", m.errors());
        println!("sr2story55 headless: stubbed {} {:?}", m.stubbed().len(), m.stubbed());
    }

    /// sr2mission57: tss01 headless with the autopilot (dialog answered, player teleported to each marker, kill
    /// targets beaten by the stub): how far does the script get? Prints help/objective/markers/callbacks per step.
    #[test]
    fn sr2mission57_headless() {
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
        let mut m = match super::Sr2Mission::start("tss01") { Ok(m) => m, Err(e) => { println!("sr2mission57 headless: start failed: {e:#}"); return } };
        m.io.borrow_mut().auto = true;
        let mut last_obj = None;
        let mut last_help: Option<String> = None;
        let secs: usize = std::env::var("STILWATER_SR2_HEADLESS_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(1500);
        for i in 0..(30 * secs) {
            m.tick(1.0 / 30.0);
            let mut io = m.io.borrow_mut();
            if let Some(c) = io.cutscene.take() { println!("sr2mission57 headless: t {:.1} cutscene {c}", i as f32 / 30.0); io.cutscene_running = false; }
            if let Some((p, _)) = io.teleport.take() { io.player = p; }
            let hh = io.help.as_ref().map(|h| h.0.clone());
            if hh.is_some() && hh != last_help { println!("sr2mission58 headless: t {:.1} HELP {:?}", i as f32 / 30.0, hh); }
            last_help = hh;
            if io.objective != last_obj { println!("sr2mission57 headless: t {:.1} OBJECTIVE {:?} markers {:?}", i as f32 / 30.0, io.objective, io.markers); last_obj = io.objective.clone(); }
            if let Some(e) = io.ended { println!("sr2mission57 headless: t {:.1} ENDED success={e}", i as f32 / 30.0); break; }
            if i % (30 * 20) == 0 { println!("sr2mission57 headless: t {:.1} player {:?} veh {:?} markers {:?} dialog {:?} help {:?} triggers on {:?} doors cb {:?}", i as f32 / 30.0, io.player, io.player_veh, io.markers, io.dialog, io.help.as_ref().map(|h| h.0.clone()),
                io.triggers.iter().filter(|(_, t)| t.enabled && !t.cb.is_empty()).map(|(n, t)| format!("{n}->{}", t.cb)).collect::<Vec<_>>(),
                io.doors.iter().filter(|(_, d)| !d.cb.is_empty()).map(|(n, d)| format!("{n} locked {} open {} pos {:?} -> {}", d.locked, d.open, d.pos, d.cb)).collect::<Vec<_>>()); }
        }
        println!("sr2mission57 headless: threads {:?}", m.host.live_threads());
        println!("sr2mission57 headless: errors {:?}", m.errors());
        println!("sr2mission57 headless: stubbed {} {:?}", m.stubbed().len(), m.stubbed());
    }

    /// sr2story55: where do mission help strings live? list le_strings inside str2_pc containers.
    #[test]
    fn sr2story55_strings_scan() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return };
        let mut n = 0;
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if l.contains("le_strings") { println!("sr2story55 strings: top {vn}/{}", e.name); }
                if !l.ends_with(".str2_pc") || !(l.contains("tss") || l.contains("string") || l.contains("text") || l.contains("mission")) { continue; }
                n += 1;
                if let Ok(b) = v.read(e) && let Ok(s) = sr_formats::sr2_vpp::Sr2Vpp::parse(&b) {
                    let names: Vec<&str> = s.entries.iter().map(|m| m.name.as_str()).filter(|m| !m.ends_with("_pc") || m.contains("str")).collect();
                    println!("sr2story55 strings: {vn}/{} : {:?}", e.name, names.iter().take(40).collect::<Vec<_>>());
                }
            }
        }
        println!("sr2story55 strings: {n} str2 scanned");
    }
}

/// sound61: SR2 audio natives backed by sr2_sfx61 (handles > 0, real durations, looping emitters, stop, is_playing).
fn natives_audio61(reg: &dyn Fn(&str, Box<dyn Fn(&mlua::Lua, MultiValue) -> mlua::Result<MultiValue>>) -> mlua::Result<()>, io: &Rc<RefCell<Io>>) -> mlua::Result<()> {
    let hd = |h: Option<(i64, f32)>| Ok(MultiValue::from_iter([Value::Integer(h.map_or(-1, |x| x.0)), Value::Number(h.map_or(0.0, |x| x.1) as f64)]));
    let int = |a: &MultiValue, i: usize| -> Option<i64> { match a.get(i) { Some(Value::Integer(n)) => Some(*n), Some(Value::Number(n)) => Some(*n as i64), _ => None } };
    // audio_play_do(name, type, ignore_fade): 2D
    reg("audio_play_do", Box::new(move |_, a| {
        let n = arg_str(&a, 0).unwrap_or_default();
        let ty = arg_str(&a, 1).unwrap_or_default();
        let r = if ty.eq_ignore_ascii_case("voice") { crate::sr2_sfx61::voice61(&n, None, true).map(|(h, d, _)| (h, d)) } else { crate::sr2_sfx61::cue61(&n, None) };
        log::info!("sound61 lua: audio_play_do({n}, {ty}) -> {r:?}");
        hd(r)
    }))?;
    // audio_play_for_mover_do(name, mover, type) / audio_play_for_character_weapon_do(name, character, type): 3D at the object
    for nat in ["audio_play_for_mover_do", "audio_play_for_character_weapon_do"] {
        let io = io.clone();
        reg(nat, Box::new(move |_, a| {
            let n = arg_str(&a, 0).unwrap_or_default();
            let pos = arg_str(&a, 1).and_then(|o| io.borrow().pos_of(&o));
            let r = crate::sr2_sfx61::cue61(&n, pos);
            log::info!("sound61 lua: {nat}({n}, {:?}) -> {r:?}", arg_str(&a, 1));
            hd(r)
        }))?;
    }
    // audio_get_id(name, type) -> id, type
    reg("audio_get_id", Box::new(move |lua, a| {
        let n = arg_str(&a, 0).unwrap_or_default();
        let id = crate::sr2_sfx61::get_id61(&n);
        Ok(MultiValue::from_iter([Value::Integer(id), Value::String(lua.create_string(arg_str(&a, 1).unwrap_or_else(|| "foley".into()))?)]))
    }))?;
    reg("audio_play_id_do", Box::new(move |_, a| hd(crate::sr2_sfx61::play_id61(int(&a, 0).unwrap_or(-1), None))))?;
    // audio_play_id_for_character_do(human, id, type, ...) / audio_play_id_for_navpoint_do(nav, id, type) / audio_play_emitting_id_for_navpoint(nav, id)
    for nat in ["audio_play_id_for_character_do", "audio_play_id_for_navpoint_do", "audio_play_emitting_id_for_navpoint"] {
        let io = io.clone();
        reg(nat, Box::new(move |_, a| {
            let at = arg_str(&a, 0).unwrap_or_default();
            let pos = io.borrow().pos_of(&at);
            let r = crate::sr2_sfx61::play_id61(int(&a, 1).unwrap_or(-1), pos);
            log::info!("sound61 lua: {nat}({at} {pos:?}, id {:?}) -> {r:?}", int(&a, 1));
            if nat == "audio_play_emitting_id_for_navpoint" { return Ok(MultiValue::from_iter([Value::Integer(r.map_or(0, |x| x.0))])); }
            hd(r)
        }))?;
    }
    reg("audio_is_playing", Box::new(move |_, a| Ok(MultiValue::from_iter([Value::Boolean(int(&a, 0).is_some_and(crate::sr2_sfx61::is_playing61))]))))?;
    for nat in ["audio_stop", "audio_stop_emitting_id"] {
        reg(nat, Box::new(move |_, a| { if let Some(h) = int(&a, 0) { crate::sr2_sfx61::stop61(h); } Ok(MultiValue::new()) }))?;
    }
    // audio_play_persona_line(character, situation)
    let io = io.clone();
    reg("audio_play_persona_line", Box::new(move |_, a| {
        let who = arg_str(&a, 0).unwrap_or_default();
        let pos = io.borrow().pos_of(&who);
        crate::sr2_sfx61::persona61(&who, &arg_str(&a, 1).unwrap_or_default(), pos);
        Ok(MultiValue::new())
    }))?;
    Ok(())
}

// tss78 CHKPOS78 (STILWATER_CHKPOS78, default OFF until verified; =0 old): a retail checkpoint restart puts the player where the
// checkpoint was reached (mission_set_checkpoint saves it with the game state). Ours left the player wherever he was (QA
// CHECKPOINT58=docks: free-roam spawn 1000 m away -> tss01_monitor_swim_failure -> "Carlos was abandoned" after 20 s).
// Remembered position (same mission + checkpoint) first, else a fallback nav at the trigger that sets the checkpoint.
pub(crate) fn chkpos78() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let on = std::env::var("STILWATER_CHKPOS78").map_or(true, |v| v.trim() != "0"); log::info!("flags85: chkpos78 {} (STILWATER_CHKPOS78=0 off)", if on { "on" } else { "off" }); on }) // flags85: default ON (was env only; tss78 9781-9786, in PLAY_S78..S84)
}
static CP78: std::sync::Mutex<Option<(String, String, Vec3)>> = std::sync::Mutex::new(None);
fn cp78_save(mission: &str, cp: &str, p: Vec3) {
    log::info!("tss78 CHKPOS78: {mission} checkpoint {cp} reached at {p:?}");
    if let Ok(mut g) = CP78.lock() { *g = Some((mission.to_ascii_lowercase(), cp.to_ascii_lowercase(), p)); }
}
fn cp78_pos(s: &Io, mission: &str, cp: &str) -> Option<(Vec3, f32)> {
    let (m, c) = (mission.to_ascii_lowercase(), cp.to_ascii_lowercase());
    if let Ok(g) = CP78.lock() && let Some((gm, gc, p)) = g.as_ref() && *gm == m && *gc == c { return Some((*p, 0.0)); }
    // fallback (fresh start at a checkpoint): the nav of the trigger whose callback calls mission_set_checkpoint (retail lua)
    // mis103 (STILWATER_MIS103): tss02 checkpoints. Retail tss02.lua sets each checkpoint right after a cutscene_play whose teleport
    // list puts the player on a nav: CHECKPOINT_TEENAY after TSSP02-01 -> LOCATION_START_LOCAL tss02_$local_player_start (l.200-204),
    // CHECKPOINT_GOT_GAT after tssp02-02 -> LOCATION_CHECKPOINT_LOCAL tss02_$checkpoint_local (l.982-1003, courtroom). Before: no
    // fallback -> a fresh GOT_GAT start left the player at the free-roam spawn ~450 m away (npc102 12825).
    let nav = match (m.as_str(), c.as_str()) {
        ("tss01", "docks") => "tss01_$end_rooftop",
        ("tss02", "checkpoint_got_gat") if crate::sr2_mis103::on() => "tss02_$checkpoint_local",
        ("tss02", "checkpoint_teenay") if crate::sr2_mis103::on() => "tss02_$local_player_start",
        _ => return None,
    };
    s.navs.get(nav).copied()
}
