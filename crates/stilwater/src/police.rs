// SPDX-License-Identifier: Apache-2.0
//! adopt7: police response in the exe. `police2` (Codex police2 / s8-police)
//! decides waves, unit modes, search and busts from the police notoriety
//! level; the cops themselves are mission-style NPCs (`mission::actors`):
//! loaded with the real officer presets, they run at the player, shoot
//! (pistol, actors' hit chance / damage) and can be shot (combat targets).
//!
//! Level source: combat's notoriety (sr-gameplay, notoriety*.xtbl) - the
//! director's points are set from that level every frame, so the HUD stars
//! and the response agree. VERIFIED: officer / FBI / SWAT preset names exist
//! in the packs, response rows from notoriety_spawn.xtbl (per Codex).
//! GUESSED: everything spawns on foot (no cop cars yet), spawn ring 35-60 m,
//! bust = crib respawn + cash penalty (SR1 uses a police station).

use crate::mission::actors::Actors;
use crate::police2::integration::{PoliceInput, PoliceRuntime};
use crate::police2::police::{PoliceHost, SpawnRequest, UnitId};
use crate::police2::rules;
use glam::Vec3;
use sr_gameplay::Faction;
use sr_physics::PhysicsWorld;
use sr_render::{EntityInstance, GpuModel, Renderer};
use std::path::PathBuf;

/// Cop NPC ids (above the mission NPCs' range).
pub const POLICE_ID_BASE: u64 = (1 << 48) + (1 << 40);
const GROUP: &str = "police";

fn cop_name(id: UnitId) -> String {
    format!("cop{id}")
}

struct Host<'a> {
    actors: &'a mut Actors,
    phys: &'a PhysicsWorld,
    cash_penalty: i64,
    busted: bool,
    seed: u32,
    /// coord34: vehicle units wait for their police car (Police::cars34) instead of appearing on foot.
    defer34: bool,
    pending34: Vec<SpawnRequest>,
    removed34: Vec<UnitId>,
    /// coord34: street spots (traffic lanes, ground checked) 30-60 m from the player for on-foot spawns.
    spots34: &'a [(Vec3, f32)],
}

/// coord34: retail officer preset (notoriety_spawn.xtbl npc_name) - also drawn as the police car driver.
pub const OFFICER: &str = "LW_X_M_Officer_01";

/// coord34: one police response car and the officers riding in it.
struct CopCar34 {
    vehicle: &'static str,
    car: Option<u32>,
    riders: Vec<SpawnRequest>,
    age: f32,
    /// 0 waiting for the car to spawn, 1 driving to the player, 2 pulling up, 3 officers out,
    /// police35: 4 officers walking back to the car, 5 car leaving (notoriety cleared).
    state: u8,
    halt_t: f32,
    /// police35: the officers that got out (to board again), boarding timer, chasing flag.
    crew: Vec<SpawnRequest>,
    board_t: f32,
    chasing: bool,
    /// police35: SWAT roadblock van (parked across the road ahead, never drives up).
    block: bool,
}

/// police35: retail notoriety_spawn.xtbl roadblock vehicle (SWAT, 3 occupants per vehicle, 2 vehicles).
pub const ROADBLOCK_VAN: &str = "van_2dr_riot01";

/// police35: police cars chase a driving player, officers get back in (player drives off / wanted level
/// cleared), the car leaves when the level is gone, siren loop + light bar (STILWATER_POLICE35=0 = coord34).
pub fn on35() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_POLICE35").map(|v| v.trim() != "0").unwrap_or(true))
}
/// police35: retail foley.xtbl siren loop (Vehicle Sfx Streaming, sphere 5..100 m Vol 0.75).
const SIREN_CUE: &str = "POLICE_SIREN_LOOP";

/// coord34: police arrive in cars that drive up and stop; officers get out (STILWATER_POLICE34=0 = old:
/// cops appear on foot at a raycast point that could be a roof / ledge).
pub fn on34() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_POLICE34").map(|v| v.trim() != "0").unwrap_or(true))
}

fn ground_at(phys: &PhysicsWorld, p: Vec3) -> Option<Vec3> {
    phys.raycast_static(p + Vec3::Y * 2.0, Vec3::NEG_Y, 5.0).map(|h| p + Vec3::Y * (2.0 - h.distance))
}

impl Host<'_> {
    fn rand(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.seed >> 8) as f32 / (1u32 << 24) as f32
    }
}

impl PoliceHost for Host<'_> {
    fn spawn_cop(&mut self, r: SpawnRequest) -> bool {
        if r.tier == rules::ResourceTier::Helicopter && crate::heli::sr1_dispatch49() { return false; } // heli49: SR1 Helicopter wave = the flying police heli (opt-in STILWATER_HELI47_POLICE=1), no ground cops
        if self.defer34 && r.vehicle.is_some() {
            self.pending34.push(r); // coord34: rides in a police car
            return true;
        }
        let name = cop_name(r.unit_id);
        // verify9: units of one wave got the same road_spawn point -> spread them 1.5 m apart (side by side).
        let k = (r.unit_id % 6) as f32;
        let side = Vec3::new(r.yaw.cos(), 0.0, -r.yaw.sin());
        let mut pos = r.position + side * ((k - 2.5) * 1.5);
        if let Some(h) = self.phys.raycast(pos + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0) {
            pos.y = pos.y + 3.0 - h.distance;
        } else {
            pos = r.position;
        }
        self.actors.spawn(&name, r.character, GROUP, pos, r.yaw, None, true);
        self.actors.attack(&name);
        log::info!("police: {name} ({}) spawned at {:?}", r.character, r.position);
        true
    }
    fn remove_cop(&mut self, id: UnitId) {
        self.removed34.push(id); // coord34
        // Leaving / dead: stop chasing; released NPCs despawn far from the player (bodies stay a while).
        if let Some(a) = self.actors.find_mut(&cop_name(id)) {
            a.released = true;
            a.aware = false;
            // police39: a dropped officer must not re-acquire the player on sight (qa38: released + aware again,
            // kept shooting). STILWATER_LVL1_39=0 = old.
            if crate::police2::police::lvl1_39_on() { a.attack_on_sight = false; }
        }
    }
    fn cop_position(&self, id: UnitId) -> Option<Vec3> {
        let n = cop_name(id);
        self.actors.list.iter().find(|a| a.name == n).map(|a| a.pos)
    }
    fn line_of_sight(&self, from: Vec3, to: Vec3) -> bool {
        let d = to - from;
        let len = d.length();
        len < 0.1 || (if on33() { self.phys.raycast_static(from, d, len) } else { self.phys.raycast(from, d, len) }).is_none_or(|h| h.distance >= len - 0.6) // police33
    }
    fn road_spawn(&self, near: Vec3, behind: Vec3, _vehicle: bool) -> Option<(Vec3, f32)> {
        // coord34: a street spot (lane point on the road) out of sight, never a roof / ledge.
        if on34() && !self.spots34.is_empty() {
            let k = (self.seed as usize >> 4) % self.spots34.len();
            let hidden = (0..self.spots34.len()).map(|i| self.spots34[(i + k) % self.spots34.len()])
                .find(|(p, _)| !self.line_of_sight(*p + Vec3::Y * 1.5, near + Vec3::Y * 1.5));
            return Some(hidden.unwrap_or(self.spots34[k]));
        }
        // Ring around the player, behind first, on loaded ground, out of direct sight if possible.
        let back = (behind - near).with_y(0.0).normalize_or(Vec3::Z);
        let base = back.x.atan2(back.z);
        let mut fallback = None;
        for k in 0..16 {
            let ang = base + (k as f32 * 0.7).sin() * (k as f32) * 0.25;
            let r = 35.0 + (k % 4) as f32 * 8.0;
            let p = near + Vec3::new(ang.sin(), 0.0, ang.cos()) * r;
            let Some(h) = self.phys.raycast(p + Vec3::Y * 40.0, Vec3::NEG_Y, 80.0) else { continue };
            let ground = p + Vec3::Y * (40.0 - h.distance);
            if (ground.y - near.y).abs() > if on34() { 2.5 } else { 8.0 } { // coord34: no roofs / ledges
                continue;
            }
            let to = near - ground;
            let yaw = to.x.atan2(to.z);
            if !self.line_of_sight(ground + Vec3::Y * 1.5, near + Vec3::Y * 1.5) {
                return Some((ground, yaw));
            }
            fallback.get_or_insert((ground, yaw));
        }
        fallback
    }
    fn apply_player_damage(&mut self, _amount: f32) {
        // The cop NPCs shoot for real (actors.rs); the director's own shots are not applied twice.
    }
    fn apply_cash_penalty(&mut self, amount: i64) {
        self.cash_penalty += amount.max(0);
    }
    fn respawn_player(&mut self, _position: Vec3) {
        self.busted = true;
    }
}

pub struct Police {
    pub runtime: PoliceRuntime,
    pub actors: Actors,
    now: f32,
    seed: u32,
    log_t: f32,
    /// `--police-demo <stars>`: hold this level.
    pub demo_level: Option<u8>,
    /// coord34: response cars and street spots.
    cars34: Vec<CopCar34>,
    spots34: Vec<(Vec3, f32)>,
    spots_t: f32,
    /// police35: player velocity (from position deltas; the car's speed when driving).
    pvel35: Vec3,
    plast35: std::collections::VecDeque<(f32, Vec3)>,
    log35: f32,
    /// police36: last frame's wanted level (to calm the cops on foot once when it drops to 0).
    prev36: u8,
    /// police38: timer for re-aiming released officers' walk away.
    walk38: f32,
    /// police40: officers playing the enter-vehicle clips at the door: name -> (t, start pos, open len, getin len, getin clip).
    board40: std::collections::HashMap<String, (f32, Vec3, f32, f32, String)>,
    /// gang178: gang cars / patrol cars.
    gang178: crate::gang178::Gangs178,
}

impl Police {
    /// car140 QA only (#201a, STILWATER_CARHIT140_QA_COPS): one foot cop at `pos` attacking the player.
    pub(crate) fn qa_cop140(&mut self, pos: Vec3, yaw: f32) { // car140
        self.actors.spawn("cop140qa", "LW_X_M_Officer_01", GROUP, pos, yaw, None, true);
        self.actors.attack("cop140qa");
        log::info!("car140 QA: foot cop spawned at {pos:.1?}");
    }
    pub fn new(packs_dir: Option<PathBuf>) -> Self {
        Self { runtime: PoliceRuntime::default(), actors: Actors::new(packs_dir).with_id_base(POLICE_ID_BASE), now: 0.0, seed: 0x5EED_C0B5, log_t: 0.0, demo_level: None, cars34: Vec::new(), spots34: Vec::new(), spots_t: 0.0, pvel35: Vec3::ZERO, plast35: std::collections::VecDeque::new(), log35: 0.0, prev36: 0, walk38: 0.0, board40: Default::default(), gang178: Default::default() }
    }

    /// Before the mission update: our NPCs' hits from last frame's shooting.
    pub fn take_hits(&mut self, combat: &mut crate::combat::Combat, player_pos: Vec3) {
        let hits = std::mem::take(&mut combat.extra_hits);
        let (mine, rest): (Vec<_>, Vec<_>) = hits.into_iter().partition(|(id, _)| *id >= POLICE_ID_BASE);
        combat.extra_hits = rest;
        for (id, killed) in mine {
            self.actors.on_hit(id, killed, player_pos);
        }
    }

    /// After the mission update. Returns Some(cash penalty) when busted (the
    /// caller respawns the player).
    pub fn update(
        &mut self,
        dt: f32,
        player: &crate::player::Player,
        fired: bool,
        combat: &mut crate::combat::Combat,
        renderer: Option<&mut Renderer>,
        mut traffic: Option<&mut crate::traffic::TrafficRuntime>,
    ) -> Option<i64> {
        self.now += dt;
        // police33: STILWATER_POLICE33_QA=<secs>:<level> sets the police points to that level's limit once (QA).
        if let Some((qt, ql)) = std::env::var("STILWATER_POLICE33_QA").ok().and_then(|v| { let (a, b) = v.split_once(':')?; Some((a.trim().parse::<f32>().ok()?, b.trim().parse::<u8>().ok()?)) }) {
            if player.active && self.now - dt < qt && self.now >= qt {
                let pts = rules::RETAIL_LEVELS[usize::from(ql.min(5))].point_limit + 1.0;
                combat.ctl.notoriety.set_points(Faction::Police, pts, combat.ctl.now);
                log::info!("police33 qa: points set to {pts} (level {ql})");
                if std::env::var("STILWATER_POLICE35_HOLD").is_ok_and(|v| v.trim() == "1") { self.demo_level = Some(ql); } // police35 QA: hold the level
            }
        }
        // play130 QA only: STILWATER_POLICE130_QA="t:level;t:level" sets the police points to each level's limit at those times.
        if let Ok(v) = std::env::var("STILWATER_POLICE130_QA") {
            for (qt, ql) in v.split(';').filter_map(|x| { let (a, b) = x.split_once(':')?; Some((a.trim().parse::<f32>().ok()?, b.trim().parse::<u8>().ok()?)) }) {
                if player.active && self.now - dt < qt && self.now >= qt {
                    let pts = rules::RETAIL_LEVELS[usize::from(ql.min(5))].point_limit + 1.0;
                    combat.ctl.notoriety.set_points(Faction::Police, pts, combat.ctl.now);
                    log::info!("play130 police qa: points set to {pts} (level {ql})");
                }
            }
        }
        // police40: QA survival for long police tests (STILWATER_POLICE40_GOD=1; the player only stands there).
        if std::env::var("STILWATER_POLICE40_GOD").is_ok_and(|v| v.trim() == "1") && combat.ctl.health.health.fraction() < 0.5 {
            combat.ctl.health.health.heal(400.0);
        }
        // police35: STILWATER_POLICE35_CLEAR=<secs> drops the police points to 0 once (QA: wanted level cleared).
        if let Some(ct) = std::env::var("STILWATER_POLICE35_CLEAR").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
            if player.active && self.now - dt < ct && self.now >= ct {
                combat.ctl.notoriety.set_points(Faction::Police, 0.0, combat.ctl.now);
                self.demo_level = None;
                log::info!("police35 qa: points cleared");
            }
        }
        // police38: the player died: retail death clears notoriety (death33 resets it) - a QA / demo level hold
        // must not re-arm it at the hospital (qa37 '6 -> 0 -> 3 units': smoked in the chase, hospital 480 m away,
        // every unit too far -> dropped, then HOLD respawned level 3 there).
        if units38_on() && self.demo_level.is_some() && combat.ctl.health.health.is_dead() {
            self.demo_level = None;
            log::info!("police38: player died - level hold released");
        }
        let level = match self.demo_level {
            Some(l) => {
                let l = l.min(5);
                let pts = rules::RETAIL_LEVELS[usize::from(l)].point_limit.max(1.0);
                combat.ctl.notoriety.set_points(Faction::Police, combat.ctl.notoriety.get_points(Faction::Police).max(pts), combat.ctl.now);
                l
            }
            None => combat.ctl.notoriety.get_level(Faction::Police).min(5),
        };
        if !player.active {
            self.end_cars34(traffic.as_deref_mut());
            if on35() { self.siren35(dt, None, &mut combat.fx); } // police35: siren off
            // Free camera: no police.
            self.actors.update(dt, player, false, combat, renderer);
            return None;
        }
        // police36: wanted level cleared: every officer on foot who is not walking back to his car stops attacking
        // and is released (despawns out of sight). Job 3584: SWAT on foot kept firing at level 0 (28 -> 43 shots).
        // Retail: notoriety 0 = police no longer hostile (GUESSED: walk-away / despawn details).
        if level == 0 && self.prev36 > 0 && on35() && stilwater_traffic2::director::pursuit34::spawn36_on() {
            let boarding: Vec<String> = self.cars34.iter().filter(|c| (c.state == 3 || c.state == 4) && !c.block).flat_map(|c| c.crew.iter().map(|r| cop_name(r.unit_id))).collect();
            let mut n = 0;
            for a in self.actors.list.iter_mut().filter(|a| a.group == GROUP && a.alive && !boarding.contains(&a.name)) {
                a.aware = false; a.attack_on_sight = false; a.released = true; n += 1;
            }
            log::info!("police36: level cleared - {n} officers on foot stop attacking (released)");
        }
        self.prev36 = level;
        // gang178: gang cars (#162) + the ambient patrol car (#228)
        if let Some(t) = traffic.as_deref_mut() {
            if let Some((id, p)) = self.gang178.frame(dt, player, combat, t, &mut self.actors, self.pvel35, level) {
                let n = t.cop_riders158.get(&id).copied().unwrap_or(2).clamp(1, 2);
                let riders: Vec<SpawnRequest> = (0..n).filter_map(|_| self.runtime.director.adopt178(self.now, p, player.position())).collect();
                if !riders.is_empty() { self.cars34.push(CopCar34 { vehicle: crate::gang178::PATROL_CAR178, car: Some(id), riders, age: 0.0, state: 1, halt_t: 0.0, crew: Vec::new(), board_t: 0.0, chasing: false, block: false }); }
            }
        }
        // police38: released officers (level cleared / dropped by the director) no longer stand and stare at the
        // player until he is 150 m away: they walk off away from him (re-aimed every 10 s) and go at 90 m, the
        // retail ambient-ped despawn distance (s25-ped_fade: sub_8240FA90 90 m focus despawn, verified). GUESSED:
        // that cleared cops act as ambient peds (walk away), 30 m legs.
        if units38_on() {
            let ppos = player.position();
            self.walk38 -= dt;
            if self.walk38 <= 0.0 {
                self.walk38 = 10.0;
                let walk: Vec<(String, Vec3)> = self.actors.list.iter().filter(|a| a.group == GROUP && a.alive && a.released)
                    .map(|a| (a.name.clone(), a.pos + (a.pos - ppos).with_y(0.0).normalize_or(Vec3::Z) * 30.0)).collect();
                for (n, t) in walk { self.actors.move_to(&n, t, 1.0); }
            }
            let before = self.actors.list.len();
            self.actors.list.retain(|a| !(a.group == GROUP && a.alive && a.released && a.pos.distance(ppos) > 90.0));
            if self.actors.list.len() < before { log::info!("police38: {} released officers gone (90 m)", before - self.actors.list.len()); }
        }
        let u38 = units38_on(); // police38
        let d = &mut self.runtime.director;
        // police38: crews riding in a police car that is on its way / chasing are held in the pursuit.
        d.held38.clear();
        if u38 {
            for c in self.cars34.iter().filter(|c| c.state < 3 || c.state == 4) { d.held38.extend(c.riders.iter().map(|r| r.unit_id)); }
        }
        let before38: Vec<(UnitId, Vec3)> = d.units.iter().map(|u| (u.id, u.position)).collect();
        d.points = rules::RETAIL_LEVELS[usize::from(level)].point_limit + if level > 0 { 1.0 } else { 0.0 };
        // Units follow their NPCs (position, death); everyone is on foot for now.
        for u in &mut d.units {
            u.vehicle = None;
            if u.mode == crate::police2::police::UnitMode::VehiclePursuit {
                u.mode = crate::police2::police::UnitMode::FootPursuit;
            }
            let n = cop_name(u.id);
            if let Some(a) = self.actors.list.iter().find(|a| a.name == n) {
                u.position = a.pos;
                if !a.alive {
                    u.health = 0.0;
                }
            } else if let Some(c) = self.cars34.iter().find(|c| (c.state < 3 || (u38 && c.state == 4)) && c.riders.iter().any(|r| r.unit_id == u.id)) { // police38: state 4 = got back in
                // coord34: still riding in its police car
                if let (Some(id), Some(t)) = (c.car, traffic.as_deref()) {
                    if let Some((p, ..)) = t.car_pose34(id) { u.position = p; }
                }
            } else {
                u.health = 0.0;
            }
        }
        let ppos = player.position();
        // police39: per-unit state just before the director update (why it was dropped).
        let diag39: Vec<(UnitId, f32, f32, String)> = d.units.iter().map(|u| (u.id, u.health, self.now - u.last_seen, format!("{:?}", u.mode))).collect();
        // police35: player velocity over the last 0.4 s of positions (any FPS; teleports reset it)
        if self.plast35.back().is_some_and(|b| b.1.distance(ppos) > 15.0) { self.plast35.clear(); }
        self.plast35.push_back((self.now, ppos));
        while self.plast35.len() > 2 && self.plast35.front().is_some_and(|f| self.now - f.0 > 0.4) { self.plast35.pop_front(); }
        if let (Some(f), Some(b)) = (self.plast35.front(), self.plast35.back()) {
            let span = b.0 - f.0;
            self.pvel35 = if span > 0.05 { (b.1 - f.1) / span } else { self.pvel35 };
        }
        let input = PoliceInput {
            now: self.now,
            dt,
            player_position: ppos,
            player_velocity: if on35() { self.pvel35 } else { Vec3::ZERO }, // police35
            player_health: combat.ctl.health.health.current,
            player_cash: combat.ctl.wallet.cash,
            player_alive: !combat.ctl.health.health.is_dead(),
            player_in_vehicle: player.in_vehicle(),
            player_vehicle_speed: if on35() && player.in_vehicle() { self.pvel35.length() } else { 0.0 }, // police35
        };
        self.seed = self.seed.wrapping_add(0x9E37_79B9);
        // coord34: street spots for on-foot cops (refreshed every second while wanted).
        let use34 = on34() && traffic.as_deref().is_some_and(|t| t.enabled);
        if on34() && level > 0 {
            self.actors.preload(OFFICER);
            self.spots_t -= dt;
            if self.spots_t <= 0.0 || self.spots34.is_empty() {
                self.spots_t = 1.0;
                self.spots34 = traffic.as_deref().map(|t| t.foot_spots34(ppos, player.physics())).unwrap_or_default();
            }
        }
        let mut host = Host { actors: &mut self.actors, phys: player.physics(), cash_penalty: 0, busted: false, seed: self.seed, defer34: use34, pending34: Vec::new(), removed34: Vec::new(), spots34: &self.spots34 };
        let _ = host.rand();
        let ad113 = self.runtime.director.policy.arrest_distance;
        if crate::grab36::grab113() && crate::grab36::holding() { self.runtime.director.policy.arrest_distance = -1.0; } // grab113: no bust while the player holds a human shield (GUESSED; the held cop stood 0.4 m away = 'Arresting', job motion12_11403)
        let out = self.runtime.update(input, &mut host);
        self.runtime.director.policy.arrest_distance = ad113; // grab113
        let (busted, penalty) = (host.busted, host.cash_penalty);
        let (pending34, removed34) = (std::mem::take(&mut host.pending34), std::mem::take(&mut host.removed34));
        drop(host);
        // police38: log every unit the director dropped this frame (why: dead / far / out of sight).
        if !removed34.is_empty() {
            let pp = ppos;
            let why: Vec<String> = removed34.iter().map(|id| {
                let held = self.runtime.director.held38.contains(id);
                let dist = before38.iter().find(|b| b.0 == *id).map(|b| b.1.distance(pp)).unwrap_or(-1.0);
                let dead = self.actors.list.iter().find(|a| a.name == cop_name(*id)).is_some_and(|a| !a.alive);
                let dg = diag39.iter().find(|g| g.0 == *id).map(|g| format!(" hp{:.0} unseen{:.1}s {}", g.1, g.2, g.3)).unwrap_or_default(); // police39
                format!("{id}:{dist:.0}m{}{}{dg}", if held { " car" } else { "" }, if dead { " dead" } else { "" })
            }).collect();
            log::info!("police38: director dropped {} units [{}]", removed34.len(), why.join(", "));
        }
        if on34() {
            for c in &mut self.cars34 { c.riders.retain(|r| !removed34.contains(&r.unit_id)); }
            // retail max_vehicle_occupants = 2 per car
            for r in pending34 {
                let veh = r.vehicle.unwrap_or("car_4dr_police01");
                let block = on35() && veh == ROADBLOCK_VAN; // police35: roadblock crews ride 3 per van
                let cap = if block { 3 } else { 2 };
                match self.cars34.iter_mut().find(|c| c.state == 0 && c.vehicle == veh && c.riders.len() < cap) {
                    Some(c) => c.riders.push(r),
                    None => self.cars34.push(CopCar34 { vehicle: veh, car: None, riders: vec![r], age: 0.0, state: 0, halt_t: 0.0, crew: Vec::new(), board_t: 0.0, chasing: false, block }),
                }
            }
            if level == 0 && !on35() { self.end_cars34(traffic.as_deref_mut()); }
            else if let Some(t) = traffic.as_deref_mut() { self.step_cars34(dt, player, t, level); }
            if on35() { self.siren35(dt, traffic.as_deref(), &mut combat.fx); }
        }
        // Positions the director moved (straight line) are not used: the NPCs move themselves.
        TGT38.with(|t| t.set((if player.in_vehicle() { 0.0 } else { self.pvel35.with_y(0.0).length() }, self.now))); // police38
        if crate::mission::actors::car128::copout131_on() { self.actors.step_exit131(player.physics(), dt); } // car131b COPOUT131
        self.actors.update(dt, player, fired, combat, renderer);
        combat.extra_targets.retain(|t| t.id < POLICE_ID_BASE);
        combat.extra_targets.extend(self.actors.targets());
        self.log_t += dt;
        if self.log_t > 3.0 || busted {
            self.log_t = 0.0;
            let alive = self.actors.list.iter().filter(|a| a.alive && !a.released).count();
            log::info!(
                "police: level {} ({:.0} pts), {} units, {} cops chasing, hiding {}, shots at player {} hits {} (on his car {})",
                out.wanted_level, combat.ctl.notoriety.get_points(Faction::Police), self.runtime.director.units.len(), alive, out.hiding, self.actors.shots, self.actors.hits, self.actors.car_hits37 // police37
            );
            for a in self.actors.list.iter().filter(|a| a.group == GROUP) { // police33: per-cop debug
                log::info!("police33: {} at ({:.0},{:.0},{:.0}) {:.1} m alive {} aware {} released {} punches {}", a.name, a.pos.x, a.pos.y, a.pos.z, a.pos.distance(ppos), a.alive, a.aware, a.released, self.actors.punches);
            }
        }
        if busted {
            self.end_cars34(traffic.as_deref_mut());
            log::info!("police: BUSTED (cash penalty ${penalty})");
            self.runtime.director.units.clear();
            self.actors.remove_group(GROUP);
            self.demo_level = None;
            return Some(penalty);
        }
        None
    }

    /// coord34: release every response car (wanted level gone / busted / free camera).
    fn end_cars34(&mut self, traffic: Option<&mut crate::traffic::TrafficRuntime>) {
        if self.cars34.is_empty() { return; }
        if let Some(t) = traffic {
            for c in &self.cars34 {
                if let Some(id) = c.car { t.director.release34(id); t.cop_cars34.remove(&id); }
            }
        }
        log::info!("coord34: {} police cars released", self.cars34.len());
        self.cars34.clear();
        if on35() { crate::sfx::loops35("siren", &[]); } // police35
    }

    /// coord34: officers get out beside their car (one each side), facing the player, and attack.
    fn unload34(actors: &mut Actors, phys: &PhysicsWorld, c: &mut CopCar34, pose: Option<(Vec3, glam::Quat)>, half_w: f32, ppos: Vec3, spots: &[(Vec3, f32)], car131: Option<(glam::Mat4, &sr_vehicle::Car, u32)>) { // car131b: + car131 (COPOUT131)
        for (k, r) in c.riders.drain(..).enumerate() {
            let pos = match pose {
                Some((p, q)) => {
                    let side = q * Vec3::X * if k % 2 == 0 { -1.0 } else { 1.0 };
                    let fwd = q * Vec3::Z;
                    let want = p + side * (half_w + 0.8) + fwd * (0.5 - 0.9 * (k / 2) as f32);
                    ground_at(phys, want).or_else(|| ground_at(phys, p + side * (half_w + 0.8))).unwrap_or(want)
                }
                None => spots.get(k % spots.len().max(1)).map(|s| s.0).unwrap_or(r.position),
            };
            let to = ppos - pos;
            let yaw = to.x.atan2(to.z);
            let name = cop_name(r.unit_id);
            actors.spawn(&name, r.character, GROUP, pos, yaw, None, true);
            actors.attack(&name);
            if let Some((m, car, tid)) = car131 && actors.exit131(&name, m, car, k, Some(tid)) { c.crew.push(r); continue; } // car131b COPOUT131 (#161): retail door + get-out clip from his seat
            log::info!("coord34: {name} ({}) got out at {pos:.1} ({:.1} m from the player)", r.character, pos.distance(ppos));
            c.crew.push(r); // police35
        }
        c.state = 3;
        c.halt_t = 0.0;
    }

    fn step_cars34(&mut self, dt: f32, player: &crate::player::Player, t: &mut crate::traffic::TrafficRuntime, level: u8) {
        let ppos = player.position();
        let phys = player.physics();
        let p35 = on35();
        // police35: the player drives (faster than a run) -> cars chase instead of pulling up.
        let pspeed = self.pvel35.with_y(0.0).length();
        let driving = player.in_vehicle() && pspeed > 4.0;
        // police36: new response cars spawn behind a driving player on his road (pursuit34 spawn34)
        stilwater_traffic2::director::pursuit34::set_spawn_vel36(if p35 && driving { self.pvel35 } else { Vec3::ZERO });
        let p36 = p35 && stilwater_traffic2::director::pursuit34::spawn36_on();
        let cleared = level == 0;
        let mut extra35: Vec<CopCar34> = Vec::new();
        // cops147 SPAWNVIS147 (#265): officers who never got a car appear only at street spots the camera cannot see
        // (outside the view cone or behind collision); none hidden = keep waiting (up to 20 s) instead of popping in.
        let vis147 = stilwater_traffic2::director::pursuit34::spawnvis147_on();
        let spots147: Vec<(Vec3, f32)> = if vis147 {
            let view = t.director.view;
            self.spots34.iter().copied().filter(|(p, _)| view.is_none_or(|v| {
                let eye = v.position; let tgt = *p + Vec3::Y * 1.2; let d = tgt - eye; let len = d.length();
                !v.contains(tgt, 0.12) || (len > 1.0 && phys.raycast(eye, d / len, len - 1.0).is_some())
            })).collect()
        } else { self.spots34.clone() };
        let wait147 = |age: f32| !vis147 || !spots147.is_empty() || age > 20.0;
        for c in &mut self.cars34 {
            c.age += dt;
            if let Some(id) = c.car && (c.state == 1 || c.state == 2) { t.cop_riders158.insert(id, c.riders.len()); } // car132 KILL158T132: seat 1 drawn / shootable
            // play130 #171 RB130: retail roadblocks exist only from notoriety level 3 (notoriety_levels.xtbl RoadblockSpawnTime -1
            // below 3, notoriety_spawn.xtbl police_roadblock levels 3-5, VERIFIED); ours stayed (and queued ones still spawned)
            // after the level fell to 2 (tss02 holds police at min 2 after notoriety_set 2.5) = SWAT vans at 2 stars. Below 3 a
            // roadblock is treated like a cleared level: queued vans are dropped, parked crews board and drive off (GUESSED leave
            // instead of the retail out-of-view despawn). STILWATER_RB130=0 = old.
            let cleared = cleared || (c.block && level < 3 && rb130_on());
            // police35: wanted level gone: cars on their way turn off, officers out walk back first.
            if p35 && cleared && c.state != 5 {
                match c.state {
                    0 => { c.riders.clear(); c.state = 5; continue; }
                    1 | 2 => {
                        if let Some(id) = c.car { t.director.leave35(id); log::info!("police35: level cleared - police car {id} leaves ({} officers inside)", c.riders.len()); }
                        c.state = 5; c.halt_t = 0.0;
                        continue;
                    }
                    3 => { c.state = 4; c.board_t = 0.0; }
                    _ => {}
                }
            }
            if c.block && c.state == 0 {
                // police35: roadblock: two vans across the road ahead of the player, SWAT behind them
                let dir = if pspeed > 3.0 { self.pvel35 } else { Vec3::ZERO };
                let ids = t.spawn_block35(c.vehicle, ppos, dir, 2, phys);
                if let Some(&id) = ids.first() {
                    c.car = Some(id);
                    if let (Some((p, ..)), Some(v)) = (t.car_pose34(id), t.director.view) { log::info!("spawnvis147: roadblock van {id} ({}) spawned {:.0} m from the player, in view cone {}", c.vehicle, p.distance(ppos), v.contains(p, 0.0)); } // cops147
                    for &vid in &ids { if let (Some((p, ..)), Some(v)) = (t.car_pose34(vid), t.director.view) { log::info!("spawnvis170: van {vid} at {:.1?} cam {:.1?} cone {} rays roof/body hit at {:?}", p, v.position, v.contains(p, 0.0), [1.6f32, 0.6].map(|h| { let to = p + Vec3::Y * h - v.position; let d = to.length(); <PhysicsWorld as sr_vehicle::sim::Ground>::raycast(phys, v.position, to / d, d - 2.5).map(|r| (r.distance * 10.0).round() / 10.0) })); } } // play170 SPAWNVIS170 QA log
                    let pose = t.car_pose34(id).map(|(p, q, ..)| (p, q));
                    Self::unload_block35(&mut self.actors, phys, c, pose, ppos);
                    for &extra in &ids[1..] {
                        extra35.push(CopCar34 { vehicle: c.vehicle, car: Some(extra), riders: Vec::new(), age: 0.0, state: 3, halt_t: 0.0, crew: Vec::new(), board_t: 0.0, chasing: false, block: true });
                    }
                } else if c.age > 6.0 && wait147(c.age) {
                    log::info!("police35: no roadblock spot / van after {:.0} s - {} SWAT on foot", c.age, c.riders.len());
                    Self::unload34(&mut self.actors, phys, c, None, 1.0, ppos, &spots147, None); // cops147: hidden spots
                }
                continue;
            }
            match c.state {
                0 => {
                    if let Some(id) = t.spawn_police34(c.vehicle, ppos, phys) {
                        c.car = Some(id);
                        if let (Some((p, ..)), Some(v)) = (t.car_pose34(id), t.director.view) { log::info!("spawnvis147: police car {id} ({}) spawned {:.0} m from the player, in view cone {}", c.vehicle, p.distance(ppos), v.contains(p, 0.0)); } // cops147
                        let dt36 = stilwater_traffic2::director::pursuit34::take_spawn_detour36();
                        if dt36[1] >= 0.0 { log::info!("police36: chase spawn car {id}: route cost {:.0}, {:.0} m from the player", dt36[0], dt36[1]); }
                        c.state = 1;
                    } else if c.age > 6.0 && wait147(c.age) {
                        // no lane / car type yet: on foot from a street spot (never a roof)
                        log::info!("coord34: no police car after {:.0} s - {} officers on foot ({} hidden spots of {})", c.age, c.riders.len(), spots147.len(), self.spots34.len());
                        Self::unload34(&mut self.actors, phys, c, None, 1.0, ppos, &spots147, None); // cops147: hidden spots
                        c.car = None;
                    }
                }
                1 | 2 => {
                    let Some(id) = c.car else { c.state = 0; continue };
                    let Some((p, q, speed, wreck)) = t.car_pose34(id) else {
                        log::info!("coord34: police car {id} gone - officers on foot");
                        t.cop_cars34.remove(&id);
                        Self::unload34(&mut self.actors, phys, c, None, 1.0, ppos, &self.spots34, None);
                        c.car = None;
                        continue;
                    };
                    let d = p.with_y(0.0).distance(ppos.with_y(0.0));
                    if p35 && c.state == 1 && (d > 220.0 || (p36 && c.chasing && d > 130.0 && c.age > 8.0)) && c.age > 5.0 { // police36: a chasing car 130 m behind is lost too (respawns behind him, GUESSED)
                        // police35: lost (wrong way / other level): give the car back, dispatch a new one
                        log::info!("police35: police car {id} lost the player ({d:.0} m) - redispatch");
                        t.director.release34(id);
                        t.cop_cars34.remove(&id);
                        c.car = None; c.state = 0; c.age = 0.0; c.chasing = false;
                        continue;
                    }
                    if c.state == 1 {
                        t.director.pursue34(id, ppos);
                        // police35: chase a driving player (stay in pursuit, direct steering when close)
                        let chase = p35 && driving && !wreck;
                        if chase != c.chasing {
                            c.chasing = chase;
                            log::info!("police35: police car {id} {} ({d:.1} m, player {pspeed:.1} m/s)", if chase { "CHASING the player's car" } else { "stops chasing" });
                        }
                        t.director.chase35(id, chase, self.pvel35);
                        // pull up near the player (closer when he is in a car), or give up after 60 s / when wrecked
                        let near = if player.in_vehicle() { 9.0 } else { std::env::var("STILWATER_COPOUT131_NEAR").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(15.0) }; // car131b QA only: COPOUT131_NEAR = pull-up distance on foot (unset = 15 m)
                        let give_up = if p35 { c.age > 60.0 && !chase } else { c.age > 60.0 };
                        if (!chase && d < near) || wreck || give_up || (!chase && d < 30.0 && c.age > 8.0 && speed < 0.5) {
                            t.director.halt34(id);
                            c.state = 2;
                            c.halt_t = 0.0;
                            log::info!("coord34: police car {id} pulling up {d:.1} m from the player ({:.1} m/s, {:.0} s after dispatch)", speed, c.age);
                        }
                    } else {
                        c.halt_t += dt;
                        if let Ok(mut l) = QA_LOOK40.lock() { *l = Some((-(p - ppos).x).atan2(-(p - ppos).z).to_degrees()); } // car131b COPOUT131 QA (POLICE40_CAM=1): stand camera at the pulling-up car
                        if p35 && driving && !wreck {
                            // police35: he drove off while we were stopping: keep chasing
                            t.director.resume35(id, ppos);
                            c.state = 1;
                            continue;
                        }
                        if speed < 1.0 || c.halt_t > 2.5 || wreck {
                            let hw = t.car_half_width34(id);
                            t.cop_cars34.remove(&id);
                            if crate::traffic::kill158t_on() { let mut k = 0u8; let before = c.riders.len(); c.riders.retain(|_| { let dead = t.dead158t.contains_key(&(id, k)); k += 1; !dead }); if c.riders.len() < before { log::info!("kill158t: police car {id}: {} officer(s) killed in the seat stay inside", before - c.riders.len()); } } // car132 KILL158T132
                            let car131 = t.director.car(id).map(|tc| (glam::Mat4::from_rotation_translation(tc.sim.rotation, tc.sim.position), &tc.model, id)); // car131b COPOUT131
                            Self::unload34(&mut self.actors, phys, c, Some((p, q)), hw, ppos, &self.spots34, car131);
                        }
                    }
                }
                3 => {
                    if c.halt_t < 4.0 && !c.block && let Some((p, ..)) = c.car.and_then(|id| t.car_pose34(id)) { if let Ok(mut l) = QA_LOOK40.lock() { *l = Some((-(p - ppos).x).atan2(-(p - ppos).z).to_degrees()); } } // car131b COPOUT131 QA (POLICE40_CAM=1): stand camera at the pulling-up car
                    // police35: the player drove away from the officers: they run back and get in (retail: cops
                    // re-enter their vehicle to follow a driving player; GUESSED 25 m / 1.5 s)
                    c.halt_t += dt;
                    if !p35 || c.block { continue; } // roadblocks stay put
                    let Some((p, _, _, wreck)) = c.car.and_then(|id| t.car_pose34(id)) else { continue };
                    if wreck { continue; }
                    let far = p.with_y(0.0).distance(ppos.with_y(0.0)) > 25.0;
                    if driving && far && c.halt_t > 1.5 && Self::crew_alive(&self.actors, c) > 0 {
                        c.state = 4;
                        c.board_t = 0.0;
                        log::info!("police35: player drove off ({pspeed:.1} m/s) - officers of car {:?} run back to it", c.car);
                    }
                }
                4 => {
                    c.board_t += dt;
                    let Some(id) = c.car else { c.state = 3; continue };
                    let Some((p, q, _, wreck)) = t.car_pose34(id) else { c.state = 3; continue };
                    if wreck { c.state = 3; continue; }
                    let hw = t.car_half_width34(id);
                    // walk/run to the door side they got out of; inside 1.6 m (or after 12 s if close) = in
                    let mut all_in = true;
                    let crew = c.crew.clone();
                    for (k, r) in crew.iter().enumerate() {
                        let name = cop_name(r.unit_id);
                        let Some(a) = self.actors.find_mut(&name) else { continue };
                        if !a.alive { continue; }
                        let side = q * Vec3::X * if k % 2 == 0 { -1.0 } else { 1.0 };
                        let door = p + side * (hw + 0.6);
                        let dd = a.pos.with_y(0.0).distance(door.with_y(0.0));
                        // police40: at the door the officer opens it and climbs in with the retail clips
                        // (GML1_Vehicles open_out + getin_med, root motion from the clip's motion track) before he
                        // is taken off the street. Was: removed the frame he reached the door. STILWATER_BOARD40=0 = old.
                        let apos = a.pos;
                        if board40_on() && (dd < 1.6 || self.board40.contains_key(&name)) {
                            let car_yaw = { let f = q * Vec3::Z; f.x.atan2(f.z) };
                            let prefix = if k % 2 == 0 { "gml1_pa" } else { "gml1_dr" };
                            if !self.board40.contains_key(&name) {
                                if let Some((ol, gl)) = self.actors.enter40(&name, prefix) {
                                    log::info!("police40: {name} opens the door of police car {id} ({prefix} open {ol:.2} s + getin {gl:.2} s)");
                                    self.board40.insert(name.clone(), (0.0, apos, ol, gl, format!("{prefix}_getin_med")));
                                }
                            }
                            if let Some(b) = self.board40.get_mut(&name) {
                                b.0 += dt;
                                let (t, start, ol, gl) = (b.0, b.1, b.2, b.3);
                                let (m0, y0) = motion40(&b.4, 0.0);
                                let (m, y) = motion40(&b.4, (t - ol).clamp(0.0, gl));
                                let Some(a) = self.actors.find_mut(&name) else { continue };
                                a.yaw = car_yaw + if t < ol { y0 } else { y };
                                let d = a.pos - ppos; // police40 QA: STILWATER_POLICE40_CAM=1 points the stand camera at him
                                if let Ok(mut l) = QA_LOOK40.lock() { *l = Some((-d.x).atan2(-d.z).to_degrees()); }
                                a.pos = start + q * (m - m0);
                                a.aware = false;
                                a.attack_on_sight = false;
                                if t < ol + gl && self.actors.acting40(&name) { all_in = false; continue; }
                                self.board40.remove(&name);
                                self.actors.list.retain(|x| x.name != name);
                                if !cleared { c.riders.push(*r); }
                                log::info!("police40: {name} got back in police car {id} with the enter anim ({:.1} s)", c.board_t);
                                continue;
                            }
                        }
                        let Some(a) = self.actors.find_mut(&name) else { continue }; // police40: re-borrow
                        if dd < 1.6 || (c.board_t > 12.0 && dd < 30.0) {
                            self.actors.list.retain(|x| x.name != name);
                            if !cleared { c.riders.push(*r); }
                            log::info!("police35: {name} got back in police car {id} ({:.0} s)", c.board_t);
                        } else if c.board_t > 20.0 {
                            a.released = true; // far / stuck: left behind
                        } else {
                            a.aware = false;
                            a.attack_on_sight = false;
                            self.actors.move_to(&name, door, if cleared { 1.0 } else { 5.0 });
                            all_in = false;
                        }
                    }
                    if all_in {
                        c.crew.clear();
                        t.cop_cars34.insert(id);
                        if cleared {
                            t.director.leave35(id);
                            c.state = 5;
                            log::info!("police35: level cleared - officers back in, police car {id} leaves");
                        } else {
                            t.director.resume35(id, ppos);
                            c.state = 1;
                            c.age = 0.0;
                            log::info!("police35: police car {id} back in pursuit with {} officers", c.riders.len());
                        }
                    }
                }
                _ => {
                    // 5 leaving: forget it once it is gone / far behind
                    c.halt_t += dt;
                }
            }
        }
        self.cars34.extend(extra35);
        // empty cars far behind: back to ambient rules (recycled out of sight)
        self.cars34.retain(|c| {
            let pose = c.car.and_then(|id| t.car_pose34(id));
            if c.block && let Some((p, ..)) = pose { /* play131b #171 QA: STILWATER_POLICE40_CAM=1 stand camera looks at the roadblock van */
                let d = p - ppos;
                if let Ok(mut l) = QA_LOOK40.lock() { *l = Some((-d.x).atan2(-d.z).to_degrees()); }
            }
            if c.state == 5 {
                let keep = pose.is_some_and(|(p, ..)| p.distance(ppos) < 150.0) && c.halt_t < 90.0;
                if !keep { if let Some(id) = c.car { t.cop_cars34.remove(&id); t.director.release34(id); log::info!("police35: leaving police car {id} gone"); } }
                return keep;
            }
            let keep = c.state < 3 || c.state == 4 || pose.is_some_and(|(p, ..)| p.distance(ppos) < 120.0);
            if !keep { if let Some(id) = c.car { t.director.release34(id); } }
            keep
        });
    }

    /// police35: roadblock SWAT get out on the far side of the van (away from the player), spread along it.
    fn unload_block35(actors: &mut Actors, phys: &PhysicsWorld, c: &mut CopCar34, pose: Option<(Vec3, glam::Quat)>, ppos: Vec3) {
        let Some((p, q)) = pose else { return };
        let len_axis = (q * Vec3::Z).with_y(0.0).normalize_or_zero();
        let mut away = (q * Vec3::X).with_y(0.0).normalize_or_zero();
        if away.dot(p - ppos) < 0.0 { away = -away; }
        for (k, r) in c.riders.drain(..).enumerate() {
            let want = p + away * 2.2 + len_axis * ((k as f32 - 1.0) * 1.6);
            let pos = ground_at(phys, want).unwrap_or(want);
            let to = ppos - pos;
            let name = cop_name(r.unit_id);
            actors.spawn(&name, r.character, GROUP, pos, to.x.atan2(to.z), None, true);
            actors.attack(&name);
            log::info!("police35: roadblock {name} ({}) at {pos:.1} ({:.1} m from the player)", r.character, pos.distance(ppos));
            c.crew.push(r);
        }
        c.state = 3;
        c.halt_t = 0.0;
    }

    fn crew_alive(actors: &Actors, c: &CopCar34) -> usize {
        c.crew.iter().filter(|r| { let n = cop_name(r.unit_id); actors.list.iter().any(|a| a.name == n && a.alive) }).count()
    }

    /// police35: siren loop on every response car that is driving / parked with officers (not leaving) and
    /// the light bar (red/blue flares alternating at the roof). GUESSED: siren on while responding and while
    /// parked at the scene, off when leaving; 2.5 Hz alternation; flare size 0.35 m.
    fn siren35(&mut self, _dt: f32, t: Option<&crate::traffic::TrafficRuntime>, fx: &mut crate::fx::Fx) {
        fx.glow35.clear();
        let mut want: Vec<(u32, &str, Vec3, f32)> = Vec::new();
        if let Some(t) = t {
            let phase = (self.now * 2.5) as i64 % 2 == 0;
            for c in self.cars34.iter().filter(|c| (1..=4).contains(&c.state)) {
                let Some(id) = c.car else { continue };
                let Some((p, q, top, hw)) = t.car_roof35(id) else { continue };
                if t.car_pose34(id).is_some_and(|x| x.3) { continue; } // wrecked: dead siren
                if !c.block { want.push((id, SIREN_CUE, p + q * Vec3::new(0.0, top, 0.0), 1.0)); } // roadblock vans: lights only (GUESSED)
                let x = (hw * 0.4).clamp(0.25, 0.5);
                let (l, r) = (p + q * Vec3::new(-x, top + 0.05, 0.0), p + q * Vec3::new(x, top + 0.05, 0.0));
                let (red, blue) = ([4.0, 0.25, 0.15, 1.0], [0.2, 0.45, 4.0, 1.0]);
                let dim = |c: [f32; 4]| [c[0] * 0.15, c[1] * 0.15, c[2] * 0.15, 1.0];
                fx.glow35.push(crate::fx::Fx::glow_card35(l, if phase { red } else { dim(red) }, 0.35));
                fx.glow35.push(crate::fx::Fx::glow_card35(r, if phase { dim(blue) } else { blue }, 0.35));
            }
        }
        self.log35 -= _dt;
        if self.log35 <= 0.0 && !want.is_empty() {
            self.log35 = 3.0;
            log::info!("police35: sirens {} (cars {:?})", want.len(), want.iter().map(|w| w.0).collect::<Vec<_>>());
        }
        crate::sfx::loops35("siren", &want);
    }

    pub fn instances<'a>(&'a self, gun: Option<&'a GpuModel>) -> Vec<EntityInstance<'a>> {
        self.actors.instances(gun)
    }

    /// sr2peds44: cops in SR2 Police role bodies where `sr2` has them (STILWATER_SR2ROLES44=1).
    pub(crate) fn instances_sr2_44<'a>(&'a self, gun: Option<&'a GpuModel>, sr2: &'a crate::sr2_peds::Sr2Peds) -> Vec<EntityInstance<'a>> {
        self.actors.instances_sr2_44(gun, Some(sr2))
    }

    pub fn loading(&self) -> bool {
        self.actors.loading()
    }
}

/// `--police-demo <stars>` screenshot: hold the level, let the cops spawn and
/// chase for 12 s (the player stands still), then frame the player with the
/// nearest cop.
#[allow(clippy::too_many_arguments)]
pub fn screenshot_demo(
    stars: u8,
    police: &mut Police,
    combat: &mut crate::combat::Combat,
    player: &mut crate::player::Player,
    ents: &mut crate::entities::Entities,
    peds: &mut crate::peds::Peds,
    cam: &mut sr_render::FlyCamera,
    world: &crate::world::World,
    renderer: &mut Renderer,
) {
    let dt = 1.0 / 30.0;
    let keys = std::collections::HashSet::new();
    let t0 = std::time::Instant::now();
    while !combat.loaded() && t0.elapsed().as_secs() < 120 {
        combat.update(dt, crate::combat::CombatInput::default(), player, cam, ents, peds, renderer);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    police.demo_level = Some(stars);
    let mut spawned_wait = 0;
    let mut steps = 0;
    while steps < 360 {
        player.frame(&keys, dt, cam, world, renderer);
        ents.update(dt, player, renderer);
        police.take_hits(combat, player.position());
        let _ = police.update(dt, player, false, combat, Some(renderer), None); // coord34
        combat.update(dt, crate::combat::CombatInput::default(), player, cam, ents, peds, renderer);
        if police.loading() && spawned_wait < 3000 {
            // Wait for the officer models before the clock runs.
            spawned_wait += 1;
            std::thread::sleep(std::time::Duration::from_millis(10));
            continue;
        }
        steps += 1;
    }
    let ppos = player.position();
    log::info!(
        "police-demo: {} cops, shots {} hits {}, player health {:.0}, level {}",
        police.actors.list.len(),
        police.actors.shots,
        police.actors.hits,
        combat.ctl.health.health.current,
        combat.ctl.notoriety.get_level(Faction::Police)
    );
    for a in &police.actors.list {
        log::info!("police-demo: {} {} at {:?} ({:.0} m) alive {}", a.name, a.preset, a.pos, a.pos.distance(ppos), a.alive);
    }
    if let Some(c) = police.actors.list.iter().filter(|a| a.alive).min_by(|a, b| a.pos.distance(ppos).total_cmp(&b.pos.distance(ppos))) {
        let to = (c.pos - ppos).with_y(0.0).normalize_or(Vec3::Z);
        cam.pos = ppos - to * 5.0 + Vec3::Y * 2.6;
        cam.yaw_deg = (-to.x).atan2(-to.z).to_degrees().rem_euclid(360.0);
        cam.pitch_deg = -12.0;
    }
}

/// police33: retail notoriety + police (STILWATER_POLICE33=0 = the old adopt7 behaviour).
// police37: cop fire at a player in a car hits the CAR (retail: NPC bullets fly in the weapon's spread cone and
// hit whatever is in the way; our actors.rs only let shots hit a player on foot -> 0 hits on any car, job 3591
// 124 shots / 0 hits while the player sat still in his car). STILWATER_CARFIRE37=0 = old (never hits a car).
pub fn carfire37_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARFIRE37").map(|v| v.trim() != "0").unwrap_or(true))
}
/// police39: STILWATER_SPREAD39=0 = old (armed officers on foot may stand in one spot).
/// police40 QA: camera yaw (deg) at an officer boarding his car (qa_live stand route, STILWATER_POLICE40_CAM=1).
static QA_LOOK40: std::sync::Mutex<Option<f32>> = std::sync::Mutex::new(None);
/// car132 KILL158T132 QA: point the POLICE40_CAM stand camera (yaw deg).
pub(crate) fn set_qa_look158(y: f32) { if let Ok(mut l) = QA_LOOK40.lock() { *l = Some(y); } }
pub fn qa_look40() -> Option<f32> {
    if !std::env::var("STILWATER_POLICE40_CAM").is_ok_and(|v| v.trim() == "1") { return None; }
    QA_LOOK40.lock().ok().and_then(|l| *l)
}

/// police40: STILWATER_BOARD40=0 = old (officers vanish into their car the frame they reach the door).
pub fn board40_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BOARD40").map_or(true, |v| v.trim() != "0"))
}

/// police40: enter clip root motion at `t` in car space (mirrored X like veh_enter::motion): (offset, yaw).
fn motion40(clip: &str, t: f32) -> (Vec3, f32) {
    let Some(tr) = crate::movement::clip_info().and_then(|i| i.tracks.get(clip)) else { return (Vec3::ZERO, 0.0) };
    let (p, yaw) = tr.sample(t);
    (Vec3::new(-p.x, p.y, p.z), -yaw)
}

pub fn spread39_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SPREAD39").map_or(true, |v| v.trim() != "0"))
}
/// police38: STILWATER_UNITS38=0 = old (crews in chasing police cars dropped after 18 s out of sight / 180 m).
pub fn units38_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_UNITS38").map_or(true, |v| v.trim() != "0"))
}

/// police37: retail weapons.xtbl glock NPCWeaponSpread (police foot officers carry glock, notoriety_spawn.xtbl):
/// NPC_Spread_Min 0.6 deg (cop shots are 0.8-1.6 s apart > NPC_To_Spread_Min 200 ms, so the gun is always settled),
/// x Target_Movement_Multiplier_Vehicle 2.5, x shooter Movement_Multiplier_Run 1.1 = 1.65 deg cone half-angle.
/// Direction uniform over the cone's disc -> P(hit) = (atan(R / d) / spread)^2, R = 0.8 m car half-size (GUESSED).
pub fn car_hit_chance37(dist: f32) -> f32 {
    let spread = (0.6f32 * 2.5 * 1.1).to_radians();
    let a = (0.8 / dist.max(0.5)).atan();
    (a / spread).powi(2).min(1.0)
}
/// police37: glock Damage_Max NPC_Damage 150 per bullet on the car (GUESSED that cars take the NPC value).
pub const CAR_SHOT_DAMAGE37: f32 = 150.0;
thread_local! { static CAR_HITS37: std::cell::RefCell<Vec<(Vec3, f32)>> = const { std::cell::RefCell::new(Vec::new()) }; }
/// police37: a cop bullet hit the player's car at `p` (queued; app.rs feeds it to drive.apply_damage with the world hits).
pub fn push_car_hit37(p: Vec3, damage: f32) { CAR_HITS37.with(|h| h.borrow_mut().push((p, damage))); }
pub fn take_car_hits37() -> Vec<(Vec3, f32)> { CAR_HITS37.with(|h| std::mem::take(&mut *h.borrow_mut())) }

pub fn on33() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_POLICE33").map_or(true, |v| v.trim() != "0"))
}

// police38: foot-cop pistol fire at a player on foot = retail spread cone instead of the flat 10-35 % chance.
// Retail data: weapons.xtbl glock NPCWeaponSpread NPC_Spread_Min 0.6 deg (refire 0.8-1.6 s > NPC_To_Spread_Min
// 200 ms settle -> always min), shooter Movement_Multiplier_Run 1.1, Target_Movement_Multiplier Walk 1.25 /
// Run 1.5 / Sprint 2.0 (standing = 1); ai_rank_attribs.xtbl Patrolman (rank 1) Weapon_lock_on_constant 12 deg,
// Weapon_lock_on_time 6 s ('Weapon spread lock-on constant' / 'Time for character to lock on to target').
// GUESSED: the lock-on angle is added to the cone and shrinks linearly to 0 over the lock-on time, lock-on
// restarts when the cop has not fired for 2.5 s; speed classes split at 0.3 / 2.8 / 7.5 m/s (sr1 walk 1.1,
// run 4.5, sprint 10.6); player body box 0.5 m wide, 1.25 m below to 0.45 m above the chest aim point.
// STILWATER_FOOTAIM38=0 = old flat chance.
thread_local! {
    static TGT38: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((0.0, 0.0)) };
    static LOCK38: std::cell::RefCell<std::collections::HashMap<String, (f32, f32)>> = std::cell::RefCell::new(std::collections::HashMap::new());
}
pub fn footaim38_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FOOTAIM38").map_or(true, |v| v.trim() != "0"))
}
/// police38: retail glock target-movement multiplier for a target moving at `speed` m/s on foot.
pub fn target_mult38(speed: f32) -> f32 {
    if speed < 0.3 { 1.0 } else if speed < 2.8 { 1.25 } else if speed < 7.5 { 1.5 } else { 2.0 }
}
/// police38: cone half-angle (deg) of a patrolman's glock shot after `lock_s` seconds of lock-on.
pub fn cone38(lock_s: f32, shooter_speed: f32, target_speed: f32) -> f32 {
    let shooter = if shooter_speed > 2.0 { 1.1 } else { 1.0 };
    0.6 * shooter * target_mult38(target_speed) + 12.0 * (1.0 - lock_s / 6.0).clamp(0.0, 1.0)
}
/// police38: one shot of cop `name` at `dist` m: sample the cone (uniform over its disc) and test the body box.
pub fn foot_hit38(name: &str, dist: f32, shooter_speed: f32, ra: f32, rb: f32) -> bool {
    let (tspeed, now) = TGT38.with(|t| t.get());
    let lock_s = LOCK38.with(|l| {
        let mut l = l.borrow_mut();
        let e = l.entry(name.to_string()).or_insert((now, now));
        if now - e.1 > 2.5 || now < e.1 { e.0 = now; }
        e.1 = now;
        now - e.0
    });
    let cone = cone38(lock_s, shooter_speed, tspeed);
    let r = dist.max(0.5) * cone.to_radians().tan();
    let rho = r * ra.clamp(0.0, 1.0).sqrt();
    let phi = rb * std::f32::consts::TAU;
    let (x, y) = (rho * phi.cos(), rho * phi.sin());
    let hit = x.abs() < 0.25 && (-1.25..0.45).contains(&y);
    log::info!("police38 aim: {name} {dist:.1} m lock {lock_s:.1} s cone {cone:.2} deg target {tspeed:.1} m/s hit {hit}");
    hit
}

#[cfg(test)]
mod police38_tests {
    use super::*;
    #[test]
    fn cone_shrinks_with_lock_on_and_grows_with_target_speed() {
        assert!((cone38(0.0, 0.0, 0.0) - 12.6).abs() < 1e-4);
        assert!((cone38(6.0, 0.0, 0.0) - 0.6).abs() < 1e-4);
        assert!(cone38(10.0, 0.0, 4.5) > cone38(10.0, 0.0, 1.1));
        assert!((cone38(10.0, 3.4, 10.6) - 0.6 * 1.1 * 2.0).abs() < 1e-4);
    }
    #[test]
    fn hit_rate_retail_cone() {
        // expected hit fraction over a uniform grid of (ra, rb)
        let rate = |lock: f32, d: f32, ts: f32| {
            let cone = cone38(lock, 0.0, ts);
            let r = d * cone.to_radians().tan();
            let mut h = 0; let n = 200;
            for i in 0..n { for j in 0..n {
                let rho = r * ((i as f32 + 0.5) / n as f32).sqrt();
                let phi = (j as f32 + 0.5) / n as f32 * std::f32::consts::TAU;
                let (x, y) = (rho * phi.cos(), rho * phi.sin());
                if x.abs() < 0.25 && (-1.25..0.45).contains(&y) { h += 1; }
            } }
            h as f32 / (n * n) as f32
        };
        for (l, d, ts) in [(0.0, 20.0, 0.0), (3.0, 20.0, 0.0), (6.0, 20.0, 0.0), (6.0, 20.0, 4.5), (6.0, 40.0, 10.6), (0.0, 10.0, 0.0)] {
            println!("police38 lock {l} s, {d} m, target {ts} m/s: hit {:.3}", rate(l, d, ts));
        }
        assert!(rate(0.0, 20.0, 0.0) < 0.05);
        assert!(rate(6.0, 20.0, 0.0) > 0.95);
    }
}

/// play130 #171: roadblocks only at notoriety level 3+. STILWATER_RB130=0 = old.
fn rb130_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_RB130").map_or(true, |v| v.trim() != "0"))
}

/// main171 COPFREEZE171: police33 cops (and the police heli) kept moving while the world was frozen by the director P pause or
/// the replay editor (police.update got the real dt). Default ON: frozen world = police skipped like the cine115 end splash. =0 = c170_1.
pub fn copfreeze171_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_COPFREEZE171").map_or(true, |v| v.trim() != "0"))
}
static FRZ171: std::sync::Mutex<Option<(Vec<(String, Vec3)>, f32, f32)>> = std::sync::Mutex::new(None);
impl Police {
    /// main171: log how far the cops move while the world is frozen (proof for COPFREEZE171). Cheap: only while frozen.
    pub fn freeze_log171(&self, frozen: bool, rdt: f32) {
        let mut g = FRZ171.lock().unwrap_or_else(|e| e.into_inner());
        if !frozen {
            if let Some((_, t, _)) = g.take() { log::info!("copfreeze171: world unfrozen after {t:.1} s"); }
            return;
        }
        match g.as_mut() {
            None => {
                let v: Vec<(String, Vec3)> = self.actors.list.iter().filter(|a| a.group == GROUP && a.alive).map(|a| (a.name.clone(), a.pos)).collect();
                log::info!("copfreeze171: world frozen, {} cops on foot (COPFREEZE171 {})", v.len(), copfreeze171_on());
                *g = Some((v, 0.0, 0.0));
            }
            Some((v, t, nl)) => {
                *t += rdt;
                *nl += rdt;
                if *nl >= 1.0 {
                    *nl = 0.0;
                    let (mut mx, mut n) = (0.0f32, 0);
                    for a in self.actors.list.iter().filter(|a| a.group == GROUP) {
                        if let Some((_, p)) = v.iter().find(|(nm, _)| *nm == a.name) { mx = mx.max(a.pos.distance(*p)); n += 1; }
                    }
                    log::info!("copfreeze171: frozen {:.1} s, {} cops now ({} at freeze), max moved {:.2} m (COPFREEZE171 {})", *t, self.actors.list.iter().filter(|a| a.group == GROUP).count(), n, mx, copfreeze171_on());
                }
            }
        }
    }
}
