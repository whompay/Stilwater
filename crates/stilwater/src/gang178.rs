// SPDX-License-Identifier: Apache-2.0
//! gang178 (session 178): gang cars (#162), ambient police patrols as witnesses (#228), sliced path plans (#58 / #84), barks (#79).
//!
//! GANGCAR178 (STILWATER_GANGCAR178=0 = old: no gang cars at all):
//! - VERIFIED spawn_info_groups.xtbl: groups 'City - Gang - LC' / 'VK' / 'WR' / 'Friendly' each list their own vehicles with their own paint
//!   variant (Variant Gang_LC / Gang_VK / Gang_WR / Gang_3SS_lvl1..4). The exe (sub_82418808) looks these four groups and 'City - Law' up by
//!   name; sub_82419EC8 takes a random vehicle of a gang's group (Saints: only the variant of their level). Its caller is the 'skirmish'
//!   (sub_821E4F60 ff.): every 60-90 min two gangs send two cars with up to four people each. (Our s131 note 'groups have no vehicles' was wrong.)
//! - VERIFIED notoriety_spawn.xtbl: gang RESPONSE per notoriety level 2-5 (car, driver body, people per car, cars, cap, seconds between
//!   waves). sr-gameplay already produced these dispatches (Notoriety::tick / realize_spawn); nobody used them.
//! - GUESSED: how often a gang car is in the normal traffic of its own hood (no retail rule found for that): 1 in 7 new cars, three at most;
//!   the street gangs' on-sight rule (attack once the player has notoriety with them) also counts for a crew that drives past.
//! All names / numbers of the tables are read from the user's files at run time.
//!
//! PATROL178 (STILWATER_PATROL178=0 = old: police cars only when wanted): VERIFIED 'City - Law' = car_4dr_police01 + officers, and the exe
//! always keeps one police character loaded for the street (category 2 minimum = 1, 0x827AD004). GUESSED: one patrol car at a time, 20-45 s
//! between two. Its crew is a witness (retail: any live cop who perceives the player, sub_821D1F98) and goes after a wanted player.
use crate::mission::actors::Actors;
use crate::peds::PedShot;
use crate::traffic::TrafficRuntime;
use glam::{Mat4, Quat, Vec3};
use sr_gameplay::Faction;
use sr_physics::PhysicsWorld;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

fn env_on(name: &str, default: bool) -> bool { std::env::var(name).map_or(default, |v| v.trim() != "0") }
pub fn gangcar178_on() -> bool { static V: OnceLock<bool> = OnceLock::new(); *V.get_or_init(|| env_on("STILWATER_GANGCAR178", false)) }
/// Gang response cars during a mission too (retail: yes, the scripts steer it with notoriety_set_desired_vehicle_count). Not proven yet = off.
pub fn gangmis178_on() -> bool { static V: OnceLock<bool> = OnceLock::new(); *V.get_or_init(|| env_on("STILWATER_GANGMIS178", false)) }
pub fn patrol178_on() -> bool { static V: OnceLock<bool> = OnceLock::new(); *V.get_or_init(|| env_on("STILWATER_PATROL178", false)) }
/// PLAN178: a street gunman's way round the block is searched a slice per frame.
pub fn plan178_on() -> bool { static V: OnceLock<bool> = OnceLock::new(); *V.get_or_init(|| env_on("STILWATER_PLAN178", false)) }

// ---- car types with a paint variant: "car_4dr_std06@gang_lc" ----

/// While alive, cars built on this thread take the variant of an 'name@variant' type.
pub struct VariantScope(Option<Option<String>>);
impl Drop for VariantScope { fn drop(&mut self) { if let Some(old) = self.0.take() { crate::carvar150::FORCE176.with(|f| *f.borrow_mut() = old); } } }
/// File name of a car type + the variant scope (nothing happens for a plain name).
pub fn variant178(name: &str) -> (&str, VariantScope) {
    match name.split_once('@') {
        Some((base, v)) => (base, VariantScope(Some(crate::carvar150::FORCE176.with(|f| f.borrow_mut().replace(v.to_owned()))))),
        None => (name, VariantScope(None)),
    }
}
pub fn base178(name: &str) -> &str { name.split('@').next().unwrap_or(name) }
/// Gang of a gang car type (0 Saints, 1 Los Carnales, 2 Vice Kings, 3 Westside Rollerz).
pub fn type_gang178(name: &str) -> Option<u8> {
    let v = name.split_once('@')?.1;
    if v.starts_with("gang_lc") { Some(1) } else if v.starts_with("gang_vk") { Some(2) } else if v.starts_with("gang_wr") { Some(3) } else if v.starts_with("gang_3ss") { Some(0) } else { None }
}

/// GANGVAR178 (STILWATER_GANGVAR178=0 = old: mission cars in a random civilian paint): VERIFIED the mission .cts files give 160 cars a
/// '+Variant: "Gang_VK"' / Gang_LC / Gang_WR / Gang_3SS_lvl<n>.
pub fn gangvar178_on() -> bool { static V: OnceLock<bool> = OnceLock::new(); *V.get_or_init(|| env_on("STILWATER_GANGVAR178", false)) }
pub fn mission_type178(kind: String, variant: Option<&str>) -> String {
    match variant.map(|v| v.trim().trim_matches('"').trim()) {
        Some(v) if gangvar178_on() && v.to_ascii_lowercase().starts_with("gang_") => format!("{}@{}", kind.trim().to_ascii_lowercase(), v.to_ascii_lowercase()),
        _ => kind,
    }
}

/// (type name with variant, chance) per gang, from spawn_info_groups.xtbl.
static GROUPS178: OnceLock<[Vec<(String, f32)>; 4]> = OnceLock::new();
/// Loader thread (peds): read the four gang groups once.
pub fn note_groups178(tables: &sr_tables::TableSet) {
    if GROUPS178.get().is_some() { return; }
    let mut out: [Vec<(String, f32)>; 4] = Default::default();
    if let Ok(t) = tables.get("spawn_info_groups") {
        for r in t.records() {
            let Some(n) = r.text_at("Name") else { continue };
            let Some(g) = ["city - gang - friendly", "city - gang - lc", "city - gang - vk", "city - gang - wr"].iter().position(|x| n.trim().eq_ignore_ascii_case(x)) else { continue };
            for v in r.path("Vehicles").into_iter().flat_map(|e| e.children.iter()) {
                let (Some(name), Some(var)) = (v.text_at("Name"), v.text_at("Variant")) else { continue };
                out[g].push((format!("{}@{}", name.trim().to_ascii_lowercase(), var.trim().to_ascii_lowercase()), v.f32_at("Chance").unwrap_or(1.0)));
            }
        }
    }
    log::info!("gang178: gang vehicle tables: Saints {}, Los Carnales {}, Vice Kings {}, Rollerz {}", out[0].len(), out[1].len(), out[2].len(), out[3].len());
    let _ = GROUPS178.set(out);
}
fn group178(g: u8) -> Vec<String> {
    let Some(t) = GROUPS178.get().and_then(|t| t.get(g as usize)) else { return Vec::new() };
    // Saints: the variant of their level; the level itself is not known here -> the first one (GUESSED)
    t.iter().filter(|v| g != 0 || v.0.ends_with("lvl1")).map(|v| v.0.clone()).collect()
}
/// The gang's own version of a plain car name of notoriety_spawn.xtbl.
fn gang_type178(g: u8, car: &str) -> Option<String> { let c = car.to_ascii_lowercase(); group178(g).into_iter().find(|t| base178(t) == c) }

/// Gang that owns the hood at `p` (0 = Saints), None outside every hood.
pub fn hood_gang178(p: Vec3) -> Option<u8> { crate::map55::hood_at([p.x, p.z])?; Some(crate::gang175::gang_at175(p)) }

fn faction178(g: u8) -> Option<Faction> { match g { 1 => Some(Faction::LosCarnales), 2 => Some(Faction::ViceKings), 3 => Some(Faction::Rollers), _ => None } }
fn gang178(f: Faction) -> Option<u8> { match f { Faction::LosCarnales => Some(1), Faction::ViceKings => Some(2), Faction::Rollers => Some(3), _ => None } }

/// Script natives notoriety_set_desired_vehicle_count(team, n) / notoriety_reset_vehicle_count(team): 255 = the table's own count.
static DESIRED178: [AtomicU8; 4] = [const { AtomicU8::new(255) }; 4];
pub fn set_desired178(team: &str, n: Option<u8>) {
    let t = team.to_ascii_lowercase().replace(['_', ' '], "");
    let g = match t.as_str() { "loscarnales" | "carnales" => 1, "vicekings" | "vicelords" => 2, "rollers" | "rollerz" | "westsiderollerz" => 3, _ => return };
    DESIRED178[g].store(n.unwrap_or(255), Relaxed);
    log::info!("gang178: script wants {n:?} cars of gang {g}");
}

// ---- normal traffic ----
/// Per mille of new cars in a gang's own hood (GUESSED). QA only: STILWATER_GANG178_SHARE=<per mille>.
fn share178() -> u64 { static V: OnceLock<u64> = OnceLock::new(); *V.get_or_init(|| std::env::var("STILWATER_GANG178_SHARE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(143)) }
const MAX_AMBIENT178: u32 = 3;
pub static AMBIENT178: AtomicU32 = AtomicU32::new(0);
static PATROL_WANT178: AtomicBool = AtomicBool::new(false);
/// Factory::make without a wish: a gang car in the gang's own hood / the patrol car that is due. `r` = random bits; `names` = loaded types.
pub fn ambient_pick178<'a>(at: Vec3, r: u64, names: impl Iterator<Item = &'a str>) -> Option<usize> {
    let patrol = patrol178_on() && PATROL_WANT178.load(Relaxed);
    let gang = gangcar178_on() && AMBIENT178.load(Relaxed) < MAX_AMBIENT178 && r % 1000 < share178();
    if !patrol && !gang { return None; }
    let g = if gang { hood_gang178(at) } else { None };
    let mut fit = Vec::new();
    for (i, n) in names.enumerate() {
        if patrol && n == PATROL_CAR178 { PATROL_WANT178.store(false, Relaxed); return Some(i); }
        if g.is_some() && type_gang178(n) == g { fit.push(i); }
    }
    if fit.is_empty() { None } else { Some(fit[(r / 1000) as usize % fit.len()]) } // table chances are all equal
}
pub const PATROL_CAR178: &str = "car_4dr_police01";

/// People in a gang car (traffic.rs draws them, bullets hit the front two).
#[derive(Clone, Debug)]
pub struct Crew178 { pub gang: u8, pub npc: String, pub riders: u8, /* weapon per seat (notoriety_spawn weapon_info); empty = the weapons of his rank */ pub guns: Vec<String> }
/// Crew of a gang car of the normal traffic: a street body of that gang, one or two people (GUESSED).
pub fn ambient_crew178(kind: &str, id: u32) -> Option<Crew178> {
    let g = type_gang178(kind)?;
    let m: &[&str] = if g == 0 { &["TS_X_M_Thug1-01"] } else { crate::gang175::models175(g) };
    Some(Crew178 { gang: g, npc: (*m.get(id as usize % m.len().max(1))?).to_owned(), riders: 1 + (id / 3 % 2) as u8, guns: Vec::new() })
}

// ---- witnesses ----
static EYES178: Mutex<Vec<Vec3>> = Mutex::new(Vec::new());
/// Does the crew of a patrol / police car see the player's eyes? 8 m all round, 40 m in sight (ai_rank_attribs Detection_cone 8 / 40 m VERIFIED).
pub fn patrol_sees178(eye: Vec3, phys: &PhysicsWorld) -> bool {
    let Ok(v) = EYES178.lock() else { return false };
    v.iter().any(|c| { let d = eye - *c; let l = d.length(); l < 8.0 || (l < 40.0 && phys.raycast_static(*c, d / l, l).is_none_or(|h| h.distance >= l - 0.8)) })
}
fn set_eyes178(v: Vec<Vec3>) { if let Ok(mut e) = EYES178.lock() { *e = v; } }

// ---- shots out of a car window ----
static SHOTS178: Mutex<Vec<PedShot>> = Mutex::new(Vec::new());
pub(crate) fn take_shots178(out: &mut Vec<PedShot>) { if let Ok(mut s) = SHOTS178.lock() && !s.is_empty() { out.append(&mut s); } }

static MISSION178: AtomicBool = AtomicBool::new(false);
pub fn set_mission178(on: bool) { MISSION178.store(on, Relaxed); }
/// An activity that brings its own gang cars (drug trafficking) switches the response off while it runs.
static BLOCK178: AtomicBool = AtomicBool::new(false);
#[allow(dead_code)]
pub fn block178(on: bool) { BLOCK178.store(on, Relaxed); }

// ---- the response ----
pub const GROUP178: &str = "gang178";

#[derive(Clone, Copy, PartialEq, Debug)]
enum St { Wait, Drive, Halt, Out, Board, Leave }

struct Car178 {
    gang: u8,
    kind: String,
    crew: Crew178,
    car: Option<u32>,
    st: St,
    age: f32,
    t: f32,
    chase: bool,
    fire_t: f32,
    /// (actor name, seat) of the people who got out
    out: Vec<(String, u8)>,
}

#[derive(Default)]
pub struct Gangs178 {
    now: f32,
    serial: u32,
    seed: u32,
    cars: Vec<Car178>,
    asked: [bool; 4],
    ask_t: f32,
    log_t: f32,
    patrol_t: f32,
    patrol: Option<u32>,
    /// where the gang cars near the player stood last frame (a car he takes disappears from the traffic)
    last: Vec<(u32, Vec3, Quat, Crew178)>,
    cam: Option<u32>,
}

fn flat(a: Vec3, b: Vec3) -> f32 { (a - b).with_y(0.0).length() }

impl Gangs178 {
    fn rnd(&mut self) -> f32 { self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (self.seed >> 8) as f32 / (1u32 << 24) as f32 }
    fn name(&mut self) -> String { self.serial += 1; format!("gang178_{}", self.serial) }

    /// One frame (Police::update). `pvel` = the player's velocity. Returns a patrol car (id, position) that starts a pursuit now.
    pub fn frame(&mut self, dt: f32, player: &crate::player::Player, combat: &mut crate::combat::Combat, t: &mut TrafficRuntime, actors: &mut Actors, pvel: Vec3, police_level: u8) -> Option<(u32, Vec3)> {
        if self.seed == 0 { self.seed = 0x178_6A06; self.patrol_t = 8.0; }
        self.now += dt;
        let ppos = player.position();
        let phys = player.physics();
        self.qa(dt, ppos, combat, t, phys);
        let wave = std::mem::take(&mut combat.dispatches);
        let adopt = self.patrol(dt, ppos, t, actors, phys, police_level);
        if !gangcar178_on() || !t.enabled { return adopt; }
        let mission = MISSION178.load(Relaxed);
        let allowed = (!mission || gangmis178_on()) && !BLOCK178.load(Relaxed);
        let level = |c: &crate::combat::Combat, g: u8| faction178(g).map_or(0, |f| c.ctl.notoriety.get_level(f));
        // car types: the hood's gang + every gang that is after the player
        self.ask_t -= dt;
        if self.ask_t <= 0.0 && GROUPS178.get().is_some() {
            self.ask_t = 1.0;
            let hood = hood_gang178(ppos);
            for g in 0..4u8 {
                if self.asked[g as usize] || !(hood == Some(g) || level(combat, g) > 0) { continue; }
                self.asked[g as usize] = true;
                let v = group178(g);
                log::info!("gang178: loading the cars of gang {g}: {v:?}");
                t.request_types48(&v);
            }
        }
        for c in t.crews178.values() { actors.preload(&c.npc); }
        // retail response waves
        for d in wave {
            let Some(g) = gang178(d.faction) else { continue };
            if !allowed || d.channel != sr_gameplay::DispatchChannel::Ordinary { continue; }
            let r = self.rnd();
            let Some(s) = combat.ctl.notoriety.realize_spawn(&d, None, r) else { continue };
            let desired = DESIRED178[g as usize].load(Relaxed);
            let max_cars = if desired == 255 { s.max_vehicles } else { u32::from(desired) } as usize;
            let live = self.cars.iter().filter(|c| c.gang == g && c.st != St::Leave).count();
            let men: usize = self.cars.iter().filter(|c| c.gang == g).map(|c| if c.out.is_empty() { usize::from(c.crew.riders) } else { c.out.iter().filter(|o| actors.list.iter().any(|a| a.alive && a.name == o.0)).count() }).sum();
            let room = (s.npc_cap as usize).saturating_sub(men);
            if live >= max_cars || room == 0 { log::info!("gang178: wave of gang {g} level {} not needed ({live} of {max_cars} cars, {men} of {} men)", d.level, s.npc_cap); continue; }
            let Some(kind) = gang_type178(g, &s.vehicle_name) else { log::warn!("gang178: {} is not a car of gang {g}", s.vehicle_name); continue };
            if !std::mem::replace(&mut self.asked[g as usize], true) { t.request_types48(&group178(g)); }
            actors.preload(&s.npc_name);
            let riders = s.max_vehicle_occupants.clamp(1, 4).min(room as u32) as u8;
            let guns: Vec<String> = (0..riders).filter_map(|_| { let r = self.rnd(); combat.ctl.notoriety.realize_spawn(&d, None, r)?.weapon_name }).map(|w| w.to_ascii_lowercase()).collect();
            log::info!("gang178: gang {g} level {} sends {kind} with {riders} x {} {guns:?} ({live} of {max_cars} cars out, {men} of {} men)", d.level, s.npc_name, s.npc_cap);
            self.cars.push(Car178 { gang: g, kind, crew: Crew178 { gang: g, npc: s.npc_name, riders, guns }, car: None, st: St::Wait, age: 0.0, t: 0.0, chase: false, fire_t: 1.0, out: Vec::new() });
        }
        self.taken(ppos, player, combat, t, actors, phys);
        // a crew that drives past the player it is after
        if allowed && !combat.ctl.health.health.is_dead() {
            let mut new = Vec::new();
            for (id, c) in &t.crews178 {
                if c.gang == 0 || self.cars.iter().any(|x| x.car == Some(*id)) || level(combat, c.gang) == 0 { continue; }
                if self.cars.iter().filter(|x| x.gang == c.gang && x.st != St::Leave).count() + new.len() >= 2 { continue; }
                let Some((p, _, _, wreck)) = t.car_pose34(*id) else { continue };
                if wreck || flat(p, ppos) > 30.0 || (p.y - ppos.y).abs() > 4.0 || !sees(phys, p, ppos) { continue; }
                new.push((*id, c.clone()));
            }
            for (id, crew) in new {
                log::info!("gang178: gang {} car {id} drives past, sees the player and turns on him", crew.gang);
                t.director.resume35(id, ppos);
                self.cars.push(Car178 { gang: crew.gang, kind: String::new(), crew, car: Some(id), st: St::Drive, age: 0.0, t: 0.0, chase: false, fire_t: 0.6, out: Vec::new() });
            }
        }
        self.step(dt, player, combat, t, actors, pvel, allowed);
        // people left behind / bodies
        for a in actors.list.iter_mut().filter(|a| a.group == GROUP178 && !a.released) {
            let calm = combat_calm(combat, &a.preset) || !allowed;
            if !a.alive { a.released = true; } else if flat(a.pos, ppos) > 130.0 || (calm && !self.cars.iter().any(|c| c.st == St::Board && c.out.iter().any(|o| o.0 == a.name))) { a.released = true; a.aware = false; a.attack_on_sight = false; }
        }
        self.last.clear();
        for (id, c) in &t.crews178 { if let Some((p, q, ..)) = t.car_pose34(*id) && flat(p, ppos) < 25.0 { self.last.push((*id, p, q, c.clone())); } }
        self.log_t -= dt;
        if self.log_t <= 0.0 && !(self.cars.is_empty() && t.crews178.is_empty()) {
            self.log_t = 3.0;
            let v: Vec<String> = self.cars.iter().map(|c| { let d = c.car.and_then(|id| t.car_pose34(id)).map_or(-1.0, |p| flat(p.0, ppos)); format!("g{} {:?} car {:?} {d:.0} m crew {} out {}", c.gang, c.st, c.car, c.crew.riders, c.out.len()) }).collect();
            let near: Vec<i32> = t.crews178.keys().filter_map(|id| t.car_pose34(*id)).map(|p| flat(p.0, ppos) as i32).collect();
            log::info!("gang178: levels {:?}, gang cars in the street at {near:?} m, response [{}]", [1u8, 2, 3].map(|g| level(combat, g)), v.join(" | "));
        }
        adopt
    }

    /// The player drove off with a gang car: its driver stands beside it now and is not amused.
    fn taken(&mut self, ppos: Vec3, player: &crate::player::Player, combat: &mut crate::combat::Combat, t: &TrafficRuntime, actors: &mut Actors, phys: &PhysicsWorld) {
        let gone: Vec<_> = self.last.iter().filter(|l| t.car_pose34(l.0).is_none() && flat(l.1, ppos) < 5.0 && player.active).cloned().collect();
        for (id, p, q, c) in gone {
            self.cars.retain(|x| x.car != Some(id));
            if c.gang == 0 { continue; }
            if let Some(f) = faction178(c.gang) { let now = combat.ctl.now; let ok = combat.ctl.notoriety.add_event(f, sr_gameplay::NotorietyEvent::Carjacking, now); log::info!("gang178: the player took car {id} of gang {}: 'carjacking' accepted {ok}, level {}", c.gang, combat.ctl.notoriety.get_level(f)); }
            for k in 0..c.riders.min(2) {
                let side = q * Vec3::X * if k == 0 { 1.0 } else { -1.0 };
                let w = p + side * 2.0;
                let at = phys.raycast_static(w + Vec3::Y * 1.5, Vec3::NEG_Y, 4.0).map_or(w, |h| h.point);
                let name = self.name();
                let d = ppos - at;
                actors.spawn(&name, &c.npc, GROUP178, at, d.x.atan2(d.z), None, true);
                actors.attack(&name);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn step(&mut self, dt: f32, player: &crate::player::Player, combat: &mut crate::combat::Combat, t: &mut TrafficRuntime, actors: &mut Actors, pvel: Vec3, allowed: bool) {
        let ppos = player.position();
        let phys = player.physics();
        let speed = pvel.with_y(0.0).length();
        let driving = player.in_vehicle() && speed > 4.0;
        let mut cars = std::mem::take(&mut self.cars);
        for c in &mut cars {
            c.age += dt;
            c.t += dt;
            let calm = !allowed || faction178(c.gang).is_none_or(|f| combat.ctl.notoriety.get_level(f) == 0) || combat.ctl.health.health.is_dead();
            if calm {
                match c.st {
                    St::Wait => { c.st = St::Leave; continue; }
                    St::Drive | St::Halt => { if let Some(id) = c.car { t.director.leave35(id); log::info!("gang178: gang {} calms down, car {id} drives on", c.gang); } c.st = St::Leave; c.t = 0.0; continue; }
                    St::Out => { c.st = St::Board; c.t = 0.0; }
                    _ => {}
                }
            }
            let pose = c.car.and_then(|id| t.car_pose34(id));
            match c.st {
                St::Wait => {
                    if let Some(id) = t.spawn_gang178(&c.kind, ppos, phys, c.crew.clone()) {
                        c.car = Some(id); c.st = St::Drive; c.age = 0.0;
                        if let Some((p, ..)) = t.car_pose34(id) { log::info!("gang178: car {id} ({}) of gang {} on its way, {:.0} m from the player, in view {}", c.kind, c.gang, flat(p, ppos), t.director.view.is_some_and(|v| v.contains(p, 0.0))); }
                    } else if c.age > 25.0 { log::info!("gang178: no place for {} of gang {} in 25 s, wave dropped", c.kind, c.gang); c.st = St::Leave; }
                }
                St::Drive => {
                    let (Some(id), Some((p, q, v, wreck))) = (c.car, pose) else { c.st = St::Leave; continue };
                    let d = flat(p, ppos);
                    if (d > 220.0 || (c.chase && d > 130.0 && c.age > 8.0)) && c.age > 5.0 {
                        log::info!("gang178: car {id} lost the player ({d:.0} m)");
                        t.director.leave35(id); c.st = St::Leave; c.t = 0.0; continue;
                    }
                    t.director.pursue34(id, ppos);
                    let chase = driving && !wreck;
                    if chase != c.chase { c.chase = chase; log::info!("gang178: car {id} {} the player ({d:.0} m, {speed:.0} m/s)", if chase { "chases" } else { "stops chasing" }); }
                    t.director.chase35(id, chase, pvel);
                    self.window_fire(dt, c, t, id, p, q, player, phys, speed);
                    let near = if player.in_vehicle() { 9.0 } else { 14.0 };
                    if wreck || (!chase && (d < near || c.age > 60.0 || (d < 30.0 && c.age > 8.0 && v < 0.5))) {
                        t.director.halt34(id); c.st = St::Halt; c.t = 0.0;
                        log::info!("gang178: car {id} pulls up {d:.0} m from the player ({v:.0} m/s, {:.0} s after the call)", c.age);
                    }
                }
                St::Halt => {
                    let (Some(id), Some((p, q, v, wreck))) = (c.car, pose) else { c.st = St::Leave; continue };
                    if driving && !wreck { t.director.resume35(id, ppos); c.st = St::Drive; continue; }
                    if v >= 1.0 && c.t <= 2.5 && !wreck { continue; }
                    let hw = t.car_half_width34(id);
                    let model = t.director.car(id).map(|x| (Mat4::from_rotation_translation(x.sim.rotation, x.sim.position), &x.model));
                    for k in 0..c.crew.riders {
                        if t.dead178(id, k) { continue; }
                        let side = q * Vec3::X * if k % 2 == 0 { 1.0 } else { -1.0 };
                        let w = p + side * (hw + 0.8) + q * Vec3::Z * (0.4 - 1.0 * f32::from(k / 2));
                        let at = phys.raycast_static(w + Vec3::Y * 2.0, Vec3::NEG_Y, 5.0).map_or(w, |h| h.point);
                        let to = ppos - at;
                        self.serial += 1;
                        let name = format!("gang178_{}", self.serial);
                        actors.spawn(&name, &c.crew.npc, GROUP178, at, to.x.atan2(to.z), None, true);
                        actors.attack(&name);
                        if let (Some(w), Some(aid)) = (c.crew.guns.get(usize::from(k)).cloned(), actors.find_mut(&name).map(|a| a.id)) { actors.items125.insert(aid, w); }
                        let clip = model.is_some_and(|(m, car)| actors.exit131(&name, m, car, usize::from(k), Some(id)));
                        log::info!("gang178: {name} ({}) gets out of car {id}, seat {k}, clip {clip}, gun {:?}, {:.0} m from the player", c.crew.npc, c.crew.guns.get(usize::from(k)), flat(at, ppos));
                        c.out.push((name, k));
                    }
                    t.crew_out178(id, true);
                    c.st = if c.out.is_empty() { St::Leave } else { St::Out };
                    c.t = 0.0;
                }
                St::Out => {
                    let alive = c.out.iter().filter(|o| actors.list.iter().any(|a| a.alive && a.name == o.0)).count();
                    let Some((p, _, _, wreck)) = pose else { c.st = St::Leave; continue };
                    if alive == 0 || flat(p, ppos) > 150.0 { if let Some(id) = c.car { t.director.release34(id); } c.st = St::Leave; c.t = 0.0; continue; } // the car stays where it is
                    if driving && !wreck && c.t > 1.5 && flat(p, ppos) > 25.0 { c.st = St::Board; c.t = 0.0; log::info!("gang178: the player drives off, the crew of car {:?} runs back to it", c.car); }
                }
                St::Board => {
                    let (Some(id), Some((p, q, _, wreck))) = (c.car, pose) else { c.st = St::Leave; continue };
                    let hw = t.car_half_width34(id);
                    let mut all_in = true;
                    for (name, k) in c.out.clone() {
                        let side = q * Vec3::X * if k % 2 == 0 { 1.0 } else { -1.0 };
                        let door = p + side * (hw + 0.6) - q * Vec3::Z * f32::from(k / 2);
                        let Some(a) = actors.find_mut(&name) else { continue };
                        if !a.alive || a.released { continue; }
                        a.aware = false;
                        a.attack_on_sight = false;
                        if wreck || c.t > 20.0 { a.released = true; continue; }
                        if flat(a.pos, door) < 1.7 { actors.list.retain(|x| x.name != name); continue; }
                        if c.t <= dt || c.t.floor() != (c.t - dt).floor() { actors.move_to(&name, door, if calm { 1.0 } else { 5.0 }); }
                        all_in = false;
                    }
                    if !all_in { continue; }
                    let back = c.out.iter().filter(|o| !actors.list.iter().any(|a| a.name == o.0)).count() as u8;
                    c.out.clear();
                    if wreck || back == 0 { t.director.release34(id); c.st = St::Leave; c.t = 0.0; continue; }
                    c.crew.riders = back;
                    t.set_riders178(id, back);
                    t.crew_out178(id, false);
                    if calm { t.director.leave35(id); c.st = St::Leave; c.t = 0.0; } else { t.director.resume35(id, ppos); c.st = St::Drive; c.age = 0.0; }
                    log::info!("gang178: {back} back in car {id}, {}", if calm { "it drives off" } else { "after the player again" });
                }
                St::Leave => {}
            }
        }
        cars.retain(|c| c.st != St::Leave);
        self.cars = cars;
    }

    /// Passengers shoot out of the window (retail gangs do drive-bys; seats, 25 m and the pistol rate 500-750 ms of weapons.xtbl; the hit
    /// chances are the ones of the police cars / street gunmen, GUESSED for a moving car).
    #[allow(clippy::too_many_arguments)]
    fn window_fire(&mut self, dt: f32, c: &mut Car178, t: &TrafficRuntime, id: u32, p: Vec3, q: Quat, player: &crate::player::Player, phys: &PhysicsWorld, speed: f32) {
        c.fire_t -= dt;
        let ppos = player.position();
        let d = flat(p, ppos);
        let n = (1..c.crew.riders).filter(|k| !t.dead178(id, *k)).count();
        if c.fire_t > 0.0 || n == 0 || !(3.0..25.0).contains(&d) { return; }
        c.fire_t = (0.5 + 0.25 * self.rnd()) / n as f32;
        let to = ppos + Vec3::Y * if player.in_vehicle() { 0.8 } else { 1.2 };
        let side = q * Vec3::X * if (to - p).dot(q * Vec3::X) > 0.0 { 1.0 } else { -1.0 };
        let from = p + side * (t.car_half_width34(id) + 0.25) + Vec3::Y * 1.05;
        let v = to - from;
        let slack188 = if crate::los188::on() { 0.05 } else { 0.8 }; // los188
        if phys.raycast_static(from, v.normalize_or_zero(), v.length()).is_some_and(|h| h.distance < v.length() - slack188) { return; }
        let r = self.rnd();
        let hit = if player.in_vehicle() { r < crate::police::car_hit_chance37(d) } else { r < 0.6 * crate::gang175::hit_chance175(d, speed) };
        if hit && player.in_vehicle() { crate::police::push_car_hit37(to, crate::police::CAR_SHOT_DAMAGE37 * 0.5); }
        if let Ok(mut s) = SHOTS178.lock() { s.push(PedShot { ped: u64::from(id), from, to, hit: hit && !player.in_vehicle(), rifle: false }); }
        thread_local! { static N: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }; }
        let k = N.with(|n| { n.set(n.get() + 1); n.get() });
        if k % 5 == 1 { log::info!("gang178: shot {k} out of car {id}, {d:.0} m, hit {hit}"); }
    }

    /// PATROL178: keeps one police car in the normal traffic, its crew are witnesses; a wanted player in its sight = pursuit.
    fn patrol(&mut self, dt: f32, ppos: Vec3, t: &mut TrafficRuntime, actors: &mut Actors, phys: &PhysicsWorld, level: u8) -> Option<(u32, Vec3)> {
        if !patrol178_on() || !t.enabled { return None; }
        if let Some(id) = t.patrol178.take() { self.patrol = Some(id); log::info!("patrol178: police patrol car {id} in the traffic, {:.0} m away", t.car_pose34(id).map_or(-1.0, |p| flat(p.0, ppos))); }
        if self.patrol.is_some_and(|id| t.car_pose34(id).is_none()) { self.patrol = None; self.patrol_t = 20.0 + 25.0 * self.rnd(); log::info!("patrol178: patrol car gone, next in {:.0} s", self.patrol_t); }
        actors.preload(crate::police::OFFICER);
        if self.patrol.is_none() {
            self.patrol_t -= dt;
            PATROL_WANT178.store(self.patrol_t <= 0.0 && level == 0 && !MISSION178.load(Relaxed), Relaxed);
        }
        // every police car with people in it is a pair of eyes
        let eyes: Vec<Vec3> = t.cop_cars34.iter().filter(|id| !t.dead178(**id, 0)).filter_map(|id| t.car_pose34(*id)).filter(|p| !p.3 && flat(p.0, ppos) < 45.0).map(|p| p.0 + Vec3::Y * 1.1).collect();
        set_eyes178(eyes);
        let id = self.patrol?;
        let (p, _, _, wreck) = t.car_pose34(id)?;
        if level == 0 || wreck || t.dead178(id, 0) || flat(p, ppos) > 60.0 || !sees(phys, p, ppos) { return None; }
        self.patrol = None;
        self.patrol_t = 45.0;
        log::info!("patrol178: patrol car {id} sees the wanted player (level {level}, {:.0} m) and goes after him", flat(p, ppos));
        t.director.resume35(id, ppos);
        Some((id, p))
    }

    /// QA only. STILWATER_GANG178_QA="<s>:<gang>:<level>;..." sets the notoriety with a gang (gang 9 = police); STILWATER_GANG178_CAM=gang|patrol
    /// films the nearest gang / patrol car (or the people who got out) from the side.
    fn qa(&mut self, dt: f32, ppos: Vec3, combat: &mut crate::combat::Combat, t: &TrafficRuntime, phys: &PhysicsWorld) {
        static Q: OnceLock<Vec<(f32, u8, u8)>> = OnceLock::new();
        let q = Q.get_or_init(|| std::env::var("STILWATER_GANG178_QA").unwrap_or_default().split(';').filter_map(|x| { let mut i = x.split(':'); Some((i.next()?.trim().parse().ok()?, i.next()?.trim().parse().ok()?, i.next()?.trim().parse().ok()?)) }).collect());
        for (at, g, l) in q {
            if !(self.now - dt < *at && self.now >= *at) { continue; }
            let Some(f) = (if *g == 9 { Some(Faction::Police) } else { faction178(*g) }) else { continue };
            let now = combat.ctl.now;
            let mut p = 0.0;
            combat.ctl.notoriety.set_points(f, p, now);
            while combat.ctl.notoriety.get_level(f) < *l && p < 9000.0 { p += 25.0; combat.ctl.notoriety.set_points(f, p, now); }
            log::info!("gang178 QA: {f:?} notoriety {p} points = level {l}");
        }
        static C: OnceLock<u8> = OnceLock::new();
        let m = *C.get_or_init(|| match std::env::var("STILWATER_GANG178_CAM").unwrap_or_default().trim() { "gang" => 1, "patrol" => 2, _ => 0 });
        if m == 0 { return; }
        let ids: Vec<u32> = if m == 1 { t.crews178.keys().copied().collect() } else { t.cop_cars34.iter().copied().collect() };
        let near = |a: &u32, b: &u32| { let d = |i: &u32| t.car_pose34(*i).map_or(f32::MAX, |p| flat(p.0, ppos)); d(a).total_cmp(&d(b)) };
        if self.cam.is_none_or(|id| !ids.contains(&id) || t.car_pose34(id).is_none_or(|p| flat(p.0, ppos) > 90.0)) { self.cam = ids.iter().copied().min_by(near); }
        let Some((p, q, ..)) = self.cam.and_then(|id| t.car_pose34(id)) else { return };
        let c = p + Vec3::Y * 0.9;
        let side = if (self.now / 4.0) as i32 % 2 == 0 { 1.0 } else { -1.0 };
        let w = q * Vec3::new(4.6 * side, 0.0, 3.4) + Vec3::Y * 1.3;
        let l = w.length();
        let cam = c + w / l * phys.raycast_static(c, w / l, l).map_or(l, |h| (h.distance - 0.3).max(1.5));
        let v = c - cam;
        if let Ok(mut o) = crate::mission::actors::VQA_CAM124.lock() { *o = Some((cam, (-v.x).atan2(-v.z).to_degrees(), (v.y / v.length().max(1e-3)).asin().to_degrees())); }
    }
}

fn combat_calm(combat: &crate::combat::Combat, preset: &str) -> bool {
    crate::peds::gang_tag(preset).and_then(faction178).is_none_or(|f| combat.ctl.notoriety.get_level(f) == 0)
}
/// From inside a car at `car` to the player at `ppos`: nothing of the static city in between.
fn sees(phys: &PhysicsWorld, car: Vec3, ppos: Vec3) -> bool {
    let a = car + Vec3::Y * 1.1;
    let d = ppos + Vec3::Y * 1.2 - a;
    let l = d.length();
    l < 0.5 || phys.raycast_static(a, d / l, l).is_none_or(|h| h.distance >= l - 0.8)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn variant_names_and_gangs() {
        assert_eq!(base178("car_x@gang_lc"), "car_x");
        assert_eq!(base178("car_x"), "car_x");
        assert_eq!(type_gang178("car_x@gang_vk"), Some(2));
        assert_eq!(type_gang178("car_x@gang_3ss_lvl1"), Some(0));
        assert_eq!(type_gang178("car_x"), None);
    }
    #[test]
    fn variant_scope_resets() {
        let cur = || crate::carvar150::FORCE176.with(|f| f.borrow().clone());
        { let (n, _g) = variant178("car_x@gang_wr"); assert_eq!((n, cur().as_deref()), ("car_x", Some("gang_wr"))); { let (_n, _h) = variant178("car_y"); } assert_eq!(cur().as_deref(), Some("gang_wr")); }
        assert_eq!(cur(), None);
    }
}
