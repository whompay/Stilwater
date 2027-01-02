// SPDX-License-Identifier: Apache-2.0
//! homie30: retail SR1 homies / followers (child module of `peds`, so it can reach the crowd).
//!
//! Retail evidence (s30, see docs/agent_notes/homie30.md):
//! - US_Strings: HELP_TEXT_WANNABES "recruit any of the Wannabes (low ranking Saints) ... walking up
//!   to them and pressing <btn recruit>", max 3 followers; "dismiss ... hold <btn recruit> for two
//!   seconds"; "killed -> thirty seconds to revive ... picture on the HUD starts to fade and a timer
//!   counts down ... walk up to their body and press <btn action>"; HUD_REVIVE_HOMIE_MESSAGE.
//!   HELP_TEXT_DRIVING_CONTROLS: recruiting also works from a vehicle. Recruit = D-pad up
//!   (HUD_HOLD_DPADUP_PARTY_DISMISS).
//! - unlockables.xtbl 00_city / 25_city / 50_city: up to 1 / 2 / 3 homies (UNL_DESC_*_CITY).
//! - spawn_info_ranks.xtbl Thug (wannabe rank 0): weapon_chances_saints firearm beretta 100 %, 300 HP.
//! - user_interface.xtbl HIN cluster Follower 1..3 + hud_sheet_11 portraits (sr-ui `followers`).
//!
//! GUESSED (marked): recruit range, formation offsets, run threshold, teleport distance, shot
//! cadence / accuracy (same as npc24 gang pistols), boarding rule (homies run to the car and get
//! in; hidden inside), unboard spots, portrait per model, Saints wannabes spawning in "Saints Row".
//! STILWATER_HOMIES30=0 = off (no recruit, no HUD slots, no Saints wannabe spawns).

use super::{PedShot, Peds, heading, yaw_of, DEFAULT_WALK, FLEE_SPEED};
use glam::Vec3;
use crate::mission::actors::homie188; // homie188: switch + the party's shooting numbers

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_HOMIES30").is_ok_and(|v| v.trim() == "0"))
}

/// Saints wannabe team models (character.xtbl team Playas, TS_X_*; TS_X_F_Thug-01 is the Wheel Woman homie).
pub(crate) const WANNABES: [&str; 5] = ["TS_X_M_Thug1-01", "TS_X_M_Thug2-01", "TS_X_M_KillaB", "TS_X_F_Thug-02", "TS_X_F_Thug-03"];

/// Retail revive window (HELP_TEXT_HOMIES: thirty seconds).
const REVIVE_SECONDS: f32 = 30.0;
/// GUESSED: recruit reaches a wannabe this close (m).
const RECRUIT_RANGE: f32 = 6.0;
/// GUESSED: revive reach (m).
const REVIVE_RANGE: f32 = 2.2;
/// Retail: hold recruit 2 s = dismiss.
const DISMISS_HOLD: f32 = 2.0;
/// GUESSED: follow spots behind the player (m), run when further than RUN_D, warp beyond WARP_D.
const RUN_D: f32 = 7.0;
const WARP_D: f32 = 70.0;
/// npc24 pistol numbers (GUESSED) for the beretta (weapons.xtbl beretta, retail Thug loadout).
const GUN_GAP: f32 = 1.1;
const GUN_ACC: f32 = 0.35;
const GUN_RANGE: f32 = 28.0;
/// homie188 (GUESSED): he stands and shoots up to this far, runs closer beyond it; never leaves the player further than LEASH188.
const STAND188: f32 = 20.0;
const LEASH188: f32 = 30.0;
/// homie188: seconds between two looks for a target / line of fire, and between two route plans.
const LOOK188: f32 = 0.25;
const PLAN188: f32 = 1.5;
/// GUESSED: enemies fighting the player this close to the player are engaged.
const ENGAGE_R: f32 = 40.0;

/// Base preset name (no @seed / #variant).
pub(crate) fn base(preset: &str) -> &str {
    preset.split('@').next().unwrap_or("").split('#').next().unwrap_or("")
}

pub(crate) fn is_wannabe(preset: &str) -> bool {
    let b = base(preset);
    WANNABES.iter().any(|w| w.eq_ignore_ascii_case(b))
}

/// GUESSED portrait (hud_sheet_11) per Saints model until the model's race is checked by eye.
fn head_of(preset: &str) -> &'static str {
    match base(preset).to_ascii_lowercase().as_str() {
        "ts_x_m_thug1-01" => "recruit_wb_m_black",
        "ts_x_m_thug2-01" => "recruit_wb_m_hispanic",
        "ts_x_m_killab" => "recruit_wb_m_white",
        "ts_x_f_thug-02" => "recruit_wb_f_black",
        "ts_x_f_thug-03" => "recruit_wb_f_hispanic",
        _ => "recruit_wb_m_asian",
    }
}

pub(crate) struct Homie {
    pub id: u64,
    pub head: &'static str,
    /// Seconds left to revive while down.
    pub down: Option<f32>,
    /// In the player's car (hidden, frozen).
    pub boarded: bool,
    /// Seconds trying to reach the car.
    car_t: f32,
    gun_t: f32,
    cruise0: f32,
    /// Running (locomotion Run clip).
    pub run: bool,
    /// Has a target this frame (gun in hand).
    pub armed: bool,
    pub f188: Fight188,
}

/// homie188: a homie's gunfight: his target, whether the line to it is free, the timers.
#[derive(Clone, Debug, Default)]
pub(crate) struct Fight188 {
    target: Option<u64>,
    clear: bool,
    look_t: f32,
    plan_t: f32,
}

/// homie188: what he does about his target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Do188 { Shoot, Close }

impl Fight188 {
    /// The enemy he fights now: (id, feet, distance, what to do). The nearest of the three closest he has a free line to, else the
    /// nearest one (he walks round until he sees him).
    fn step(&mut self, pos: Vec3, player: Vec3, enemies: &[(u64, Vec3)], clear: impl Fn(Vec3) -> bool, dt: f32) -> Option<(u64, Vec3, f32, Do188)> {
        self.look_t -= dt;
        self.plan_t -= dt;
        let gone = self.target.is_none_or(|t| !enemies.iter().any(|e| e.0 == t));
        if self.look_t <= 0.0 || gone {
            self.look_t = LOOK188;
            let old = self.target;
            let mut c: Vec<(f32, u64, Vec3)> = enemies.iter().filter(|e| (e.1 - player).length() < LEASH188).map(|(id, e)| ((*e - pos).length(), *id, *e)).filter(|e| e.0 < homie188::range()).collect();
            // the man he shoots at already counts as 4 m closer: no flipping between two
            c.sort_by(|a, b| { let k = |e: &(f32, u64, Vec3)| e.0 - if Some(e.1) == old { 4.0 } else { 0.0 }; k(a).total_cmp(&k(b)) });
            let seen = c.iter().take(3).find(|e| clear(e.2));
            self.clear = seen.is_some();
            self.target = seen.or(c.first()).map(|e| e.1);
            if self.target != old { self.plan_t = 0.0; }
        }
        let t = self.target?;
        let e = enemies.iter().find(|e| e.0 == t)?.1;
        let d = (e - pos).length();
        Some((t, e, d, if self.clear && d <= STAND188 { Do188::Shoot } else { Do188::Close }))
    }
}

#[derive(Default)]
pub(crate) struct Homies {
    pub list: Vec<Homie>,
    hold: f32,
    held: bool,
    dismissed: bool,
    act_prev: bool,
    /// Short HUD message (text, seconds left).
    pub msg: Option<(String, f32)>,
    /// Homie gunshots this frame (shot, target ped) for Combat.
    pub shots: Vec<(PedShot, Option<u64>)>,
    /// Homies revived this frame (Combat refills their health).
    pub revived: Vec<u64>,
    /// Last car position (unboarding).
    car: Option<Vec3>,
    rng: u64,
    qa_t: f32,
}

impl Homies {
    pub fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.list.iter().map(|h| h.id)
    }
    pub fn has(&self, id: u64) -> bool {
        self.list.iter().any(|h| h.id == id)
    }
    pub fn hidden(&self, id: u64) -> bool {
        self.list.iter().any(|h| h.id == id && h.boarded)
    }
    pub fn runs(&self, id: u64) -> bool {
        self.list.iter().any(|h| h.id == id && h.run)
    }
    pub fn armed(&self, id: u64) -> bool {
        self.list.iter().any(|h| h.id == id && h.armed && !h.boarded && h.down.is_none())
    }
    fn unit(&mut self) -> f32 {
        self.rng = self.rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.rng >> 40) as f32) / ((1u64 << 24) as f32)
    }
}

/// Followers allowed: retail 1 at start (00_city), 2 at 25 %, 3 at 50 % of the city.
/// GUESSED until city control is tracked: STILWATER_HOMIES30_SLOTS (default 3, so the full HUD can be checked).
pub(crate) fn slots() -> usize {
    if let Some(n) = std::env::var("STILWATER_HOMIES30_SLOTS").ok().and_then(|v| v.trim().parse::<usize>().ok()) { return n.clamp(1, 3); }
    crate::mission::comp110::homie_slots_now112().unwrap_or(3).min(3) // rew112: Natural Leader unlockables (0 before tss01)
}

/// Formation spot `i` behind the player facing `fwd` (GUESSED: 1.8 m back, fanned).
fn spot(player: Vec3, back: Vec3, i: usize) -> Vec3 {
    let side = Vec3::new(-back.z, 0.0, back.x);
    let (b, s) = match i { 0 => (1.8, 1.0), 1 => (1.8, -1.0), _ => (3.0, 0.0) };
    player + back * b + side * s
}

impl Peds {
    /// homie30: player input (call every frame from the app): recruit tap / hold-dismiss, revive.
    pub fn homies30_input(&mut self, recruit_held: bool, action_held: bool, player: Option<Vec3>, dt: f32) {
        if !on() {
            return;
        }
        let Some(p) = player else { self.homies.held = false; return };
        // recruit: tap (released before 2 s) = recruit; hold 2 s = dismiss everyone.
        if recruit_held {
            self.homies.hold += dt;
            if self.homies.hold >= DISMISS_HOLD && !self.homies.dismissed {
                self.homies.dismissed = true;
                self.homies30_dismiss_all();
            }
        } else if self.homies.held {
            if !self.homies.dismissed {
                self.homies30_recruit(p);
            }
            self.homies.hold = 0.0;
            self.homies.dismissed = false;
        }
        self.homies.held = recruit_held;
        // revive: action near a downed homie.
        let pressed = action_held && !self.homies.act_prev;
        self.homies.act_prev = action_held;
        if pressed {
            let pick = self.homies.list.iter().filter(|h| h.down.is_some()).filter_map(|h| {
                let m = self.crowd.members.iter().find(|m| m.id == h.id)?;
                let d = Vec3::new(m.walker.pos.x - p.x, 0.0, m.walker.pos.z - p.z).length();
                (d < REVIVE_RANGE && (!homie188::on() || (m.walker.pos.y - p.y).abs() < 1.5)).then_some((d, h.id))
            }).min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, id)) = pick {
                self.homies30_revive(id);
            }
        }
    }

    fn homies30_recruit(&mut self, p: Vec3) {
        if crate::recruit167::on() { self.homies167_recruit(p); return; } // recruit167: retail group recruit
        if self.homies.list.len() >= slots() {
            log::info!("homie30 recruit: slots full ({})", self.homies.list.len());
            return;
        }
        let presets = &self.presets;
        let list = &self.homies.list;
        let pick = self.crowd.members.iter().filter(|m| m.dead.is_none() && !m.frozen && !m.react.fighting() && !list.iter().any(|h| h.id == m.id))
            .filter(|m| presets.get(m.preset).is_some_and(|c| is_wannabe(&c.preset)))
            .map(|m| (Vec3::new(m.walker.pos.x - p.x, 0.0, m.walker.pos.z - p.z).length(), m.id, m.preset))
            .filter(|(d, _, _)| *d < RECRUIT_RANGE)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((d, id, preset)) = pick else {
            log::info!("homie30 recruit: no wannabe within {RECRUIT_RANGE} m");
            return;
        };
        let name = self.presets.get(preset).map(|c| c.preset.clone()).unwrap_or_default();
        let cruise0 = self.crowd.members.iter().find(|m| m.id == id).map_or(DEFAULT_WALK, |m| m.walker.cruise);
        self.homies.list.push(Homie { id, head: head_of(&name), down: None, boarded: false, car_t: 0.0, gun_t: 0.5, cruise0, run: false, armed: false, f188: Default::default() });
        if let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id) {
            m.walker.flee_from = None;
            m.fear = 0.0;
            m.walker.idle = 0.0;
            m.walker.route.clear();
        }
        log::info!("homie30 RECRUIT ped {id} {name} at {d:.1} m -> {} followers", self.homies.list.len());
    }

    /// recruit167: retail group recruit (sub_82483DB8): every wannabe within range, nearest first, up to the free slots
    /// (max followers - mission party - homies). Full -> nobody joins (retail: 'group - recruit denied attempt').
    fn homies167_recruit(&mut self, p: Vec3) {
        let free = crate::recruit167::max_followers().saturating_sub(crate::recruit167::mission_count() + self.homies.list.len());
        let presets = &self.presets;
        let list = &self.homies.list;
        let mut cands: Vec<(f32, u64, usize)> = self.crowd.members.iter().filter(|m| m.dead.is_none() && !m.frozen && !m.react.fighting() && !list.iter().any(|h| h.id == m.id))
            .filter(|m| presets.get(m.preset).is_some_and(|c| is_wannabe(&c.preset)))
            .map(|m| (Vec3::new(m.walker.pos.x - p.x, 0.0, m.walker.pos.z - p.z).length(), m.id, m.preset))
            .filter(|(d, _, _)| *d < RECRUIT_RANGE).collect();
        cands.sort_by(|a, b| a.0.total_cmp(&b.0));
        if cands.is_empty() { log::info!("recruit167 homies: no wannabe within {RECRUIT_RANGE} m"); return; }
        if free == 0 { log::info!("recruit167 homies: {} wannabe(s) in range, no free slot (max {}, mission party {}, homies {}) -> denied", cands.len(), crate::recruit167::max_followers(), crate::recruit167::mission_count(), self.homies.list.len()); return; }
        let n = cands.len().min(free);
        for &(d, id, preset) in cands.iter().take(n) {
            let name = self.presets.get(preset).map(|c| c.preset.clone()).unwrap_or_default();
            let cruise0 = self.crowd.members.iter().find(|m| m.id == id).map_or(DEFAULT_WALK, |m| m.walker.cruise);
            self.homies.list.push(Homie { id, head: head_of(&name), down: None, boarded: false, car_t: 0.0, gun_t: 0.5, cruise0, run: false, armed: false, f188: Default::default() });
            if let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id) {
                m.walker.flee_from = None;
                m.fear = 0.0;
                m.walker.idle = 0.0;
                m.walker.route.clear();
            }
            log::info!("recruit167 homies: RECRUIT ped {id} {name} at {d:.1} m -> {} followers", self.homies.list.len());
        }
        log::info!("recruit167 homies: one press recruited {n} of {} wannabe(s) in range ({} free slot(s))", cands.len(), free);
        let (_, id, preset) = cands[0];
        if let Some(c) = self.presets.get(preset) && let Some(per) = crate::recruit167::persona_of(&c.preset, c.ch.variant.as_deref(), id) {
            crate::recruit167::reply(&per, &c.preset, id, false);
        }
    }

    /// recruit167: homies in the party (slot accounting with the mission party).
    pub(crate) fn homies167_count(&self) -> usize { self.homies.list.len() }

    /// recruit167: retail overflow rule (sub_82483DB8): dismiss `n` dismissable followers (wannabes, last recruited first)
    /// to make room for a larger recruit group.
    pub(crate) fn homies167_dismiss_n(&mut self, n: usize) {
        for _ in 0..n.min(self.homies.list.len()) {
            let Some(h) = self.homies.list.pop() else { break };
            if let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == h.id) {
                m.frozen = false;
                m.walker.cruise = h.cruise0;
                m.walker.route.clear();
                m.walker.idle = 1.0;
            }
            log::info!("recruit167 homies: DISMISS ped {} to make room for the recruit group", h.id);
        }
    }

    pub(crate) fn homies30_dismiss_all(&mut self) { // newgame105: pub(crate)
        let n = self.homies.list.len();
        for h in std::mem::take(&mut self.homies.list) {
            if let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == h.id) {
                m.frozen = false;
                m.walker.cruise = h.cruise0;
                m.walker.route.clear();
                m.walker.idle = 1.0;
            }
        }
        if n > 0 {
            log::info!("homie30 DISMISS {n} followers");
        }
    }

    fn homies30_revive(&mut self, id: u64) {
        let Some(h) = self.homies.list.iter_mut().find(|h| h.id == id) else { return };
        h.down = None;
        if let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id) {
            m.dead = None;
            if homie188::on() && let Some(r) = m.react.rag.as_mut().filter(|r| !r.world.is_empty()) {
                // homie188: he lies there as a ragdoll -> the get-up clip from that pose (was: standing at once)
                r.killed = false;
                r.settled = false;
                super::rag_settle(m);
            } else {
                m.react = Default::default();
            }
            m.walker.idle = 0.5;
            m.walker.route.clear();
        }
        self.homies.revived.push(id);
        log::info!("homie30 REVIVE ped {id}");
    }

    pub fn take_homie_shots(&mut self) -> Vec<(PedShot, Option<u64>)> {
        std::mem::take(&mut self.homies.shots)
    }
    pub fn take_homie_revived(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.homies.revived)
    }

    /// homie30: HUD follower slots; `hp(id)` = health fraction from Combat.
    pub fn homies30_hud(&self, hp: impl Fn(u64) -> f32) -> Vec<sr_ui::FollowerSlot> {
        if !on() {
            return Vec::new();
        }
        self.homies.list.iter().map(|h| {
            // recruit167: retail portrait = follower_heads.xtbl[persona of the drawn model variant] (was GUESSED per model).
            let head = self.crowd.members.iter().find(|m| m.id == h.id).and_then(|m| self.presets.get(m.preset))
                .and_then(|c| crate::recruit167::head(&c.preset, c.ch.variant.as_deref(), h.id)).unwrap_or(h.head);
            sr_ui::FollowerSlot { head: head.to_string(), health: hp(h.id), down: h.down }
        }).collect()
    }

    /// homie30: revive prompt (retail HUD_REVIVE_HOMIE_MESSAGE) when near a downed homie, else the last message.
    pub fn homies30_prompt(&self, player: Option<Vec3>) -> Option<String> {
        let p = player?;
        let near = self.homies.list.iter().filter(|h| h.down.is_some()).any(|h| {
            self.crowd.members.iter().find(|m| m.id == h.id).is_some_and(|m| Vec3::new(m.walker.pos.x - p.x, 0.0, m.walker.pos.z - p.z).length() < if homie188::on() { REVIVE_RANGE } else { REVIVE_RANGE + 1.0 } && (!homie188::on() || (m.walker.pos.y - p.y).abs() < 1.5))
        });
        if near {
            return Some("Press E to revive your homie.".to_string());
        }
        self.homies.msg.as_ref().map(|m| m.0.clone())
    }

    /// homie30: every frame before the crowd moves: follow / fight / car / down timers.
    /// `player`: feet on foot; `car`: car position while driving; `back`: unit vector behind the player.
    pub(crate) fn homies30_pre(&mut self, player: Option<Vec3>, car: Option<Vec3>, back: Vec3, phys: &sr_physics::PhysicsWorld, dt: f32) {
        if !on() {
            return;
        }
        self.homies30_qa(player, dt);
        if let Some((_, t)) = &mut self.homies.msg {
            *t -= dt;
            if *t <= 0.0 {
                self.homies.msg = None;
            }
        }
        // drop homies whose ped is gone (crowd cleared / recycled).
        let members = &self.crowd.members;
        self.homies.list.retain(|h| members.iter().any(|m| m.id == h.id));
        // enemies: living rival gang members fighting the player.
        let presets = &self.presets;
        let enemies: Vec<(u64, Vec3)> = match player.or(car) {
            Some(p) => self.crowd.members.iter()
                .filter(|m| m.dead.is_none() && !m.frozen && m.react.fighting() && presets.get(m.preset).is_some_and(|c| super::gang_tag(&c.preset).is_some()))
                .filter(|m| (m.walker.pos - p).length() < ENGAGE_R)
                .map(|m| (m.id, m.walker.pos)).collect(),
            None => Vec::new(),
        };
        let mut expired = Vec::new();
        let mut shots = Vec::new();
        let n = self.homies.list.len();
        let mut planned188 = false; // homie188: one route plan per frame
        for i in 0..n {
            let r = self.homies.unit();
            let h = &mut self.homies.list[i];
            let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == h.id) else { continue };
            h.run = false;
            h.armed = false;
            // down: revive window.
            if m.dead.is_some() {
                if h.boarded {
                    h.boarded = false;
                    m.frozen = false;
                }
                let t = h.down.get_or_insert(REVIVE_SECONDS);
                *t -= dt;
                if *t <= 0.0 {
                    expired.push(h.id);
                }
                continue;
            }
            m.fear = 0.0;
            m.walker.flee_from = None;
            // car: run to it and get in; hidden while inside.
            if let Some(c) = car {
                if h.boarded {
                    m.walker.pos = c;
                    m.walker.route.clear();
                    m.walker.speed = 0.0;
                    continue;
                }
                h.car_t += dt;
                let d = Vec3::new(c.x - m.walker.pos.x, 0.0, c.z - m.walker.pos.z).length();
                if d < 2.6 || h.car_t > 6.0 {
                    h.boarded = true;
                    m.frozen = true;
                    m.walker.pos = c;
                    log::info!("homie30 BOARD ped {} (d {d:.1} m, {:.1} s)", h.id, h.car_t);
                    continue;
                }
                m.walker.idle = 0.0;
                m.walker.cruise = FLEE_SPEED;
                m.walker.route = vec![c];
                h.run = true;
                continue;
            }
            h.car_t = 0.0;
            let Some(p) = player else { continue };
            if h.boarded {
                // out of the car: step out beside the player (GUESSED spots).
                h.boarded = false;
                m.frozen = false;
                m.walker.pos = spot(p, back, i) + Vec3::Y * 0.0;
                m.walker.pos.y = p.y;
                m.walker.route.clear();
                log::info!("homie30 UNBOARD ped {}", h.id);
            }
            // homie188: lying / getting up after a fall: no walking, no shooting
            if homie188::on() && (m.react.rag.is_some() || m.react.down > 0.0 || matches!(m.react.clip, Some(crate::ped_react::Clip::GetupBack | crate::ped_react::Clip::GetupFront))) {
                h.gun_t = h.gun_t.max(0.4);
                continue;
            }
            if homie188::on() {
                let eye = m.walker.pos + Vec3::Y * 1.35;
                let f = h.f188.step(m.walker.pos, p, &enemies, |e| crate::los188::clear(phys, eye, e + Vec3::Y * 1.3), dt);
                if let Some((tid, e, d, act)) = f {
                    h.armed = true;
                    h.gun_t -= dt;
                    if act == Do188::Close {
                        // no free line / too far: run round on the walking map until he sees him
                        if h.f188.plan_t <= 0.0 && !planned188 {
                            planned188 = true;
                            h.f188.plan_t = PLAN188 + 0.5 * r;
                            m.walker.route = self.nav.chase_route176(m.walker.pos, e).map(|x| x.0).filter(|w| !w.is_empty()).unwrap_or_else(|| vec![e]);
                        } else if m.walker.route.is_empty() { m.walker.route = vec![e]; }
                        m.walker.idle = 0.0;
                        m.walker.cruise = FLEE_SPEED;
                        h.run = true;
                        h.gun_t = h.gun_t.max(0.25); // raises the gun first when he stops
                        continue;
                    }
                    h.f188.plan_t = 0.0;
                    m.walker.route.clear();
                    m.walker.idle = m.walker.idle.max(0.3);
                    m.walker.speed = 0.0;
                    let to = Vec3::new(e.x - m.walker.pos.x, 0.0, e.z - m.walker.pos.z);
                    if to.length_squared() > 1e-4 { m.walker.yaw = yaw_of(to); }
                    if h.gun_t <= 0.0 && m.react.clip.is_none() {
                        let aim = e + Vec3::Y * 1.3;
                        if !crate::los188::clear(phys, eye, aim) { h.f188.look_t = 0.0; h.gun_t = 0.1; continue; }
                        h.gun_t = homie188::gap(r);
                        let from = m.react.gun.map_or(eye + heading(m.walker.yaw) * 0.45, |t| t.transform_point3(Vec3::new(0.0, 0.0, 0.2)));
                        let hit = (r * 7919.0).fract() < homie188::chance(d); // its own roll, not the one of the cadence
                        shots.push((PedShot { ped: h.id, from, to: aim, hit, rifle: false }, Some(tid)));
                        if crate::mission::gunai123::ally124_on() && crate::mission::gunai123::on() { crate::mission::gunai123::fired(&mut m.react.g123, &self.react_clips.gun123, r); }
                        crate::mission::gunai123::qa_note_ally124(m.walker.pos, e); // QA camera only
                    }
                    continue;
                }
            }
            // fight: nearest enemy in gun range.
            let target = enemies.iter().filter(|_| !homie188::on()).map(|(id, e)| ((*e - m.walker.pos).length(), *id, *e)).filter(|t| t.0 < GUN_RANGE).min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((d, tid, e)) = target {
                h.armed = true;
                let to = Vec3::new(e.x - m.walker.pos.x, 0.0, e.z - m.walker.pos.z);
                if to.length_squared() > 1e-4 {
                    m.walker.yaw = yaw_of(to);
                }
                if d > 15.0 {
                    m.walker.idle = 0.0;
                    m.walker.cruise = FLEE_SPEED;
                    m.walker.route = vec![e];
                    h.run = true;
                } else {
                    m.walker.route.clear();
                    m.walker.idle = m.walker.idle.max(0.3);
                    m.walker.speed = 0.0;
                }
                h.gun_t -= dt;
                if h.gun_t <= 0.0 {
                    h.gun_t = GUN_GAP * (0.8 + 0.4 * r);
                    let from = m.walker.pos + Vec3::Y * 1.35 + heading(m.walker.yaw) * 0.45;
                    let from = if crate::mission::gunai123::ally124_on() { m.react.gun.map_or(from, |t| t.transform_point3(Vec3::new(0.0, 0.0, 0.2))) } else { from }; // gang124: from the gun muzzle
                    let hit = r < GUN_ACC + (1.0 - d / GUN_RANGE).max(0.0) * 0.3;
                    shots.push((PedShot { ped: h.id, from, to: e + Vec3::Y * 1.2, hit, rifle: false }, Some(tid)));
                    if crate::mission::gunai123::ally124_on() && crate::mission::gunai123::on() { crate::mission::gunai123::fired(&mut m.react.g123, &self.react_clips.gun123, r); } // gang124 ALLY124: retail fire clip
                    crate::mission::gunai123::qa_note_ally124(m.walker.pos, e); // gang124 QA camera only
                }
                continue;
            }
            h.gun_t = h.gun_t.max(0.4);
            // follow.
            let goal = spot(p, back, i);
            let d = Vec3::new(goal.x - m.walker.pos.x, 0.0, goal.z - m.walker.pos.z).length();
            let dp = Vec3::new(p.x - m.walker.pos.x, 0.0, p.z - m.walker.pos.z).length();
            if dp > WARP_D {
                m.walker.pos = goal;
                m.walker.pos.y = p.y;
                m.walker.route.clear();
                log::info!("homie30 WARP ped {} ({dp:.0} m behind)", h.id);
                continue;
            }
            if d > 1.2 && dp > 1.6 {
                m.walker.idle = 0.0;
                h.run = d > RUN_D;
                m.walker.cruise = if h.run { FLEE_SPEED } else { h.cruise0.max(DEFAULT_WALK) * 1.15 };
                m.walker.route = vec![goal];
            } else {
                m.walker.route.clear();
                m.walker.idle = m.walker.idle.max(0.3);
                m.walker.speed = 0.0;
                let to = Vec3::new(p.x - m.walker.pos.x, 0.0, p.z - m.walker.pos.z);
                if to.length_squared() > 1e-3 {
                    let goal = yaw_of(to);
                    let dd = (goal - m.walker.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                    m.walker.yaw += dd * (1.0 - (-dt.clamp(0.0, 0.1) / 0.3).exp());
                }
            }
        }
        self.homies.car = car.or(self.homies.car);
        if !shots.is_empty() {
            log::info!("homie30 SHOTS {} (enemies {})", shots.len(), enemies.len());
        }
        self.homies.shots.extend(shots);
        for id in expired {
            self.homies.list.retain(|h| h.id != id);
            log::info!("homie30 DIED ped {id} (revive window over)");
            self.homies.msg = Some(("Your homie has died.".to_string(), 4.0));
        }
    }

    /// QA: STILWATER_HOMIES30_QA=<sec>: after that many seconds recruit every wannabe within 40 m (up to the slots).
    fn homies30_qa(&mut self, player: Option<Vec3>, dt: f32) {
        static QA: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
        let Some(at) = *QA.get_or_init(|| std::env::var("STILWATER_HOMIES30_QA").ok().and_then(|v| v.trim().parse().ok())) else { return };
        let Some(p) = player else { return };
        let before = self.homies.qa_t;
        self.homies.qa_t += dt;
        if before < at && self.homies.qa_t >= at {
            let presets = &self.presets;
            let mut c: Vec<(f32, u64)> = self.crowd.members.iter().filter(|m| m.dead.is_none() && presets.get(m.preset).is_some_and(|c| is_wannabe(&c.preset)))
                .map(|m| ((m.walker.pos - p).length(), m.id)).filter(|x| x.0 < 60.0).collect();
            c.sort_by(|a, b| a.0.total_cmp(&b.0));
            log::info!("homie30 QA: {} wannabes within 60 m", c.len());
            let n167 = std::env::var("STILWATER_HOMIES30_QA_N").ok().and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(slots()); // recruit167 QA: wannabes put in reach
            if crate::recruit167::on() { crate::recruit167::whistle(p); } // recruit167 QA: the press whistle (the app path is recruit167::press)
            for (_, id) in c.into_iter().take(n167) {
                if let Some(m) = self.crowd.members.iter_mut().find(|m| m.id == id) {
                    // walk-up recruit: put it in reach first.
                    m.walker.pos = Vec3::new(p.x + 2.0, p.y, p.z + 1.0);
                }
                self.homies30_recruit(p);
            }
        }
    }
}

#[cfg(test)]
mod tests188 {
    use super::*;
    #[test]
    fn homie188_picks_the_enemy_he_can_hit() {
        let e = [(1u64, Vec3::new(5.0, 0.0, 0.0)), (2, Vec3::new(0.0, 0.0, 9.0))];
        let mut f = Fight188::default();
        // the nearest one stands behind a wall: he shoots the other
        assert!(matches!(f.step(Vec3::ZERO, Vec3::ZERO, &e, |p| p.x < 1.0, 0.016), Some((2, _, _, Do188::Shoot))));
        // nobody in sight: he goes for the nearest (the one he fought counts as 4 m closer, 5.0 and 5.0 -> either), no shots
        f.look_t = 0.0;
        assert!(matches!(f.step(Vec3::ZERO, Vec3::ZERO, &e, |_| false, 0.016), Some((_, _, _, Do188::Close))));
        // the target fell: the next one at once, not after the look timer
        f.look_t = 1.0;
        f.target = Some(7);
        assert!(f.step(Vec3::ZERO, Vec3::ZERO, &e, |_| true, 0.016).is_some_and(|t| t.0 == 1));
    }
    #[test]
    fn homie188_far_enemies() {
        let mut f = Fight188::default();
        let far = [(1u64, Vec3::new(25.0, 0.0, 0.0))];
        assert!(matches!(f.step(Vec3::ZERO, Vec3::ZERO, &far, |_| true, 0.016), Some((1, _, _, Do188::Close))), "runs closer first");
        let gone = [(1u64, Vec3::new(20.0, 0.0, 0.0))];
        assert!(Fight188::default().step(Vec3::ZERO, Vec3::new(-15.0, 0.0, 0.0), &gone, |_| true, 0.016).is_none(), "does not leave the player for him");
    }
}
