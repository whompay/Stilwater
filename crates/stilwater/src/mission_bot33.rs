// SPDX-License-Identifier: Apache-2.0
//! mission33: STILWATER_MISSION_BOT=1 - a live (real game, real streaming/combat/drive) story mission
//! driver for verification runs: walks the mission like the headless fake world does, but through the
//! live engine. Teleports to the start marker / waypoint / in-world marker / enabled triggers, skips
//! cutscenes through the real skip path, kills kill-marked NPCs through the combat hit path, takes a car
//! when the script waits for one, takes a gun when a gun store trigger is open (cheat: no menu).
//! Logs 'BOT33 ...' lines and captures out/<STILWATER_QA_TAG>_<n>_<label>.png on every new objective.
//! Env: STILWATER_MISSION_BOT_SECS (600) run limit, STILWATER_MISSION_BOT_N (1) missions to finish.
//! Child module of app (sees App's private fields).
use super::Running as App;
use glam::Vec3;
use std::cell::RefCell;
use std::collections::HashSet;

pub fn on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(on_raw146); } on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn on_raw146() -> bool {
    std::env::var("STILWATER_MISSION_BOT").is_ok_and(|v| v != "0")
}

#[derive(Default)]
struct Bot {
    mf137: (Option<f32>, bool, f32, Vec3), // play137 MOVEFIRE137 QA: (start t, done, last shot, foe direction at start)
    f133: (Option<f32>, bool, f32, f32, u32), // fight133 QA: (start t, done, last press, last shot, landed at start)
    t: f32,
    act_t: f32,
    log_t: f32,
    cs_t: f32,
    settle: f32,
    visited: HashSet<String>,
    last_text: String,
    shots: u32,
    polls: u64,
    finished: Vec<String>,
    cur: String,
    end_t: Option<f32>,
    done_t: Option<f32>,
    comp_shot110: Option<usize>, // comp110: last end screen captured
    comp_early122: Option<usize>, // cine122 #94
    armed122: Option<f32>, // cine122 #95
    last_target: Option<Vec3>,
    same_target_n: u32,
    idle35: u32, // mission35: steps spent at the target with nothing happening
    enter36: (String, u32), // mission36: mission car we 'entered' without ending up in it (lc02 unjackable truck)
    speed_polls34: u64,
    speed_y34: Option<f32>,
    speed_t34: f32,
    sp_win37: (f32, u64, bool), // mission37: speed-poll rate window (start t, polls at start, fast)
    trail154: Vec<Vec3>, // vk154: the tail target's track
    tail_t154: f32,
    nofol154: f32,
    tail_n154: u32,
    retry154: bool, // vk154 QA: one forced failure is done, the retry must be clean
    hos154: (u8, f32, i32), // vk154 QA: hostage room views (stage, start t, last shot)
    esc37: Option<Vec3>, // mission37: last seen position of the escorted scripted car
    spawn_fail45: u32, // mission45: spawn_beside failures in a row (no room for a car here)
    stall47: Option<f32>, // mission47: since when we stand at the target with nothing happening
    noto47: (bool, f32), // mission47: script asked for police notoriety (latched), last crime time
    jet185: Option<f32>, // mover185: since when the gunner shoots at the jet
    mover47: Option<f32>, // mission47: since when a 'destroy ...' objective waits on a live mover
    carrier48: (bool, Option<f32>), // mission48: wr09 carrier look shot (done, first close-in time)
    kill50: (String, u32), // mission50: kill target we keep teleporting to (name, teleports in a row)
    hold50: Option<f32>, // mission50: last time a kill target's car was still on its scripted path (lc05 escorts)
    det49: Option<f32>, // mission49: since when we wait at the target while an on_detection guard is out of range
    race49_t: f32, // mission49: race follow step timer
    race49_last: Option<(String, Vec3)>, // mission49: last seen position of the followed racer
    gun75: (String, f32), // sr1mis75: turret target + since when
    gun75_fire: f32, // sr1mis75: last turret shot time
    hp77_t: f32, // sr1mis77: last hit on a car whose hit points the script polls
    dmg118: u8, // dmg118 QA: damage indicator meter stage captured (1 full, 2 > 60 %, 3 > 5 %, 4 empty)
    objd119: f32, // play119 QA: pending delayed objective capture
    fnf120: u32, // play120 QA: Forgive and Forget purchases seen
    fnf120_t: f32, // play120 QA: pending capture after a purchase
    cs119: f32, // play119 QA: STILWATER_BOT_CS119=1 -> a capture every 4 s while a mission cutscene plays
    dmg118_t: Option<f32>, // dmg118 QA: when the meter first showed (full shot 3 s later: the screen is faded in by then)
}

thread_local! { static BOT: RefCell<Bot> = RefCell::new(Bot::default()); }

/// stab114: STILWATER_QAWALL114 (default ON, =0 old). QA runs end themselves on WALL time: the bot's game-time limit
/// never fired when the bot was not ticked (pause menu over a cutscene after a focus loss, job front12 11318 frozen 2 h).
pub fn qawall114_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(qawall114_on_raw146); } qawall114_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn qawall114_on_raw146() -> bool { std::env::var("STILWATER_QAWALL114").map_or(true, |v| v.trim() != "0") }
static START114: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
/// stab114: wall seconds since the bot's first frame (0 before it).
fn wall114() -> f32 { START114.get().map_or(0.0, |s| s.elapsed().as_secs_f32()) }
#[derive(Default)]
struct Wall114 { cs_t: f32, cs_since: Option<std::time::Instant>, warned: bool }
thread_local! { static WALL114: RefCell<Wall114> = RefCell::new(Wall114::default()); }

fn env_f(n: &str, d: f32) -> f32 {
    std::env::var(n).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

impl App {
    /// One frame of the bot. Returns (done, capture label).
    pub(super) fn mission_bot33(&mut self, dt: f32, cinematic: bool) -> (bool, Option<String>) {
        BOT.with(|b| b.borrow_mut().frame(self, dt, cinematic))
    }

    /// stab114: every frame, menu or not (app.rs, before the `!menu` block). Mission bot: wall-clock limit
    /// STILWATER_MISSION_BOT_SECS + STILWATER_QAWALL114_GRACE (60) s -> exit 4, plus a thread that exits 60 s later if
    /// the main loop itself is stuck. Any run: a cutscene whose clock stands still > 20 s while not paused logs a warn;
    /// under the mission bot / STILWATER_QA_LIVE it also exits 4.
    pub(super) fn qa_wall114(&mut self, menu: bool) {
        if !qawall114_on() { return; }
        let bot = on();
        let qa = bot || std::env::var("STILWATER_QA_LIVE").is_ok();
        let now = std::time::Instant::now();
        let secs = env_f("STILWATER_MISSION_BOT_SECS", 600.0);
        let grace = env_f("STILWATER_QAWALL114_GRACE", 60.0);
        if bot && START114.get().is_none() {
            let _ = START114.set(now);
            let hard = (secs + grace + 60.0).max(30.0) as u64;
            log::info!("stab114 qawall: mission bot wall limit {secs:.0} s (+{grace:.0} s grace), hard thread exit at {hard} s");
            let _ = std::thread::Builder::new().name("qawall114".into()).spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(hard));
                log::error!("stab114 qawall: HARD wall watchdog {hard} s - main loop stuck, exiting 4");
                log::logger().flush();
                crate::exit147(4);
            });
        }
        let cs = self.cutscene.as_ref().filter(|c| !c.finished()).map(|c| (c.name.clone(), c.t));
        if bot && wall114() > secs + grace {
            log::error!("stab114 qawall: BOT33 WALL TIMEOUT {:.1} s wall (limit {secs:.0}+{grace:.0}) menu {menu} cutscene {cs:?} in {}: {} - exiting 4", wall114(), self.mission.name(), self.mission.status());
            log::logger().flush();
            crate::exit147(4);
        }
        WALL114.with(|w| {
            let mut w = w.borrow_mut();
            match cs {
                Some((name, t)) if !menu && t > 0.0 => {
                    if (t - w.cs_t).abs() > 1e-4 || w.cs_since.is_none() {
                        w.cs_t = t;
                        w.cs_since = Some(now);
                        w.warned = false;
                    } else if w.cs_since.is_some_and(|s| (now - s).as_secs_f32() > 20.0) && !w.warned {
                        w.warned = true;
                        log::warn!("stab114: cutscene {name} clock stalled > 20 s while playing (t {t:.2}, menu {menu}, qa {qa})");
                        if qa {
                            log::error!("stab114 qawall: QA run with a stalled cutscene clock - exiting 4");
                            log::logger().flush();
                            crate::exit147(4);
                        }
                    }
                }
                _ => w.cs_since = None,
            }
        });
    }
}

fn env_opt154(name: &str) -> Option<f32> { std::env::var(name).ok().and_then(|v| v.trim().parse().ok()) }

impl Bot {
    fn shot(&mut self, label: &str) -> Option<String> {
        if self.shots >= env_f("STILWATER_MISSION_BOT_SHOTS", 60.0) as u32 { return None; } // sr1mis75: shot cap (disk)
        self.shots += 1;
        let tag = std::env::var("STILWATER_QA_TAG").unwrap_or_else(|_| "m33/bot".into());
        Some(format!("{tag}_{:02}_{label}", self.shots))
    }

    fn teleport(&mut self, app: &mut App, p: Vec3, why: &str) {
        // mission33: driving a car -> move the car with the player (mission cars must arrive too).
        // mission36: snap the car onto the floor under the target (vk09 parking_lot1 under the penthouse tower: the car
        // ended on the roof at y 61 instead of y 20 - log the floor hit to see if it is a ground or a ceiling problem).
        let floor36 = if crate::mission::script::on36() && app.player.in_vehicle() {
            let h = app.player.physics().raycast_static(p + Vec3::Y * 2.5, -Vec3::Y, 8.0).map(|h| h.point);
            log::info!("BOT36 in-car teleport floor under ({:.1},{:.1},{:.1}): {:?}", p.x, p.y, p.z, h.map(|q| q.y));
            h
        } else { None };
        let foot124 = why.starts_with("kill target") && std::env::var("STILWATER_ALLY124_QA").is_ok_and(|v| v.trim() == "1"); // gang124 QA only: on foot at kill targets (party members get out and fight)
        if !foot124 && app.player.in_vehicle() && let Some(id) = app.drive.driving_id() && let Some(v) = app.player.physics_mut().vehicle_mut(id) {
            v.sim.position = floor36.unwrap_or(p) + Vec3::Y * 1.2;
            v.sim.velocity = Vec3::ZERO;
            v.sim.angular_velocity = Vec3::ZERO;
            app.camera.pos = p + Vec3::new(0.0, 3.0, -6.0);
            log::info!("BOT33 {:.1}s teleport (in car) {why} -> ({:.1},{:.1},{:.1})", self.t, p.x, p.y, p.z);
            self.settle = 3.0;
            if self.last_target.is_some_and(|q| (q - p).length() < 1.0) { self.same_target_n += 1; } else { self.same_target_n = 0; }
            self.last_target = Some(p);
            return;
        }
        if app.player.in_vehicle() {
            app.drive.exit(&mut app.player);
        }
        crate::mission::Mission::teleport(&mut app.player, &mut app.camera, p + Vec3::Y * 0.6, 0.0);
        log::info!("BOT33 {:.1}s teleport {why} -> ({:.1},{:.1},{:.1})", self.t, p.x, p.y, p.z);
        self.settle = 2.5;
        if self.last_target.is_some_and(|q| (q - p).length() < 1.0) { self.same_target_n += 1; } else { self.same_target_n = 0; }
        self.last_target = Some(p);
    }

    fn frame(&mut self, app: &mut App, dt: f32, cinematic: bool) -> (bool, Option<String>) {
        self.t += dt;
        let mut cap = None;
        if self.t < 8.0 { return (false, None); } // streaming settles
        // eng116 BOTDOOR116: doors need the action key since DOOR115 (#21): the bot presses it whenever the retail
        // 'Press E to open the door.' prompt is up, like a player would. STILWATER_BOTDOOR116=0 = old (never presses).
        if crate::doors::door115_on() && std::env::var("STILWATER_BOTDOOR116").map_or(true, |v| v.trim() != "0") && app.door_prompt115.is_some() {
            if !crate::doors::QA_PRESS115.swap(true, std::sync::atomic::Ordering::Relaxed) { log::info!("BOT33 {:.1}s botdoor116: action key at a door prompt", self.t); }
        }
        let name = app.mission.name().to_owned();
        if name != self.cur {
            log::info!("BOT33 {:.1}s mission armed: {name} (finished so far {:?})", self.t, self.finished);
            self.cur = name.clone();
            self.visited.clear();
            self.end_t = None;
            self.armed122 = Some(self.t); // cine122 #95: one shot 1 s into every mission
        }
        if let Some(a) = self.armed122 && self.t - a >= 1.0 && !app.mission.end_screen_active() {
            self.armed122 = None;
            log::info!("BOT33 {:.1}s {name} start+1s shot", self.t);
            if let Some(l) = self.shot(&format!("{name}_start1s")) { return (false, Some(l)); }
        }
        // comp110: one capture per end screen once it is fully up (the mission presses on 1 s after its prompt).
        let mut cap110 = None;
        if let Some((i, st, wait)) = app.mission.end_screen110() {
            if i > 0 && st >= 0.12 && st < 0.5 && self.comp_early122 != Some(i) { // cine122 #94: the backdrop right after a continue
                self.comp_early122 = Some(i);
                log::info!("BOT33 {:.1}s comp110 screen {i} early {st:.2}", self.t);
                cap110 = self.shot(&format!("{name}_comp{i}_early"));
            } else if st >= wait + 0.6 && self.comp_shot110 != Some(i) {
                self.comp_shot110 = Some(i);
                log::info!("BOT33 {:.1}s comp110 screen {i}", self.t);
                cap110 = self.shot(&format!("{name}_comp{i}"));
            }
        } else {
            self.comp_shot110 = None;
            self.comp_early122 = None; // cine122
        }
        if let Some(d) = self.done_t {
            let hold = app.mission.end_screen_active() && self.t - d < 30.0; // comp110: stay for the whole sequence
            // follow128 (#123 QA): STILWATER_BOT_LINGER128=s -> stay that long after the last mission (no bot input, player where the
            // fight ended), one shot every second ('linger'), to see what the USER sees in the churchyard after the initiation.
            let linger = env_f("STILWATER_BOT_LINGER128", 0.0);
            if linger > 0.0 && cap110.is_none() && (self.t - d).floor() != (self.t - d - dt).floor() && self.t - d < 4.0 + linger {
                let p = app.player.position();
                log::info!("bot128 linger: t+{:.0} s player ({:.1},{:.1},{:.1}) mission {}", self.t - d, p.x, p.y, p.z, app.mission.status());
                return (false, self.shot("linger"));
            }
            return (!hold && self.t - d > 4.0 + linger, cap110);
        }
        if self.t > env_f("STILWATER_MISSION_BOT_SECS", 600.0) || (qawall114_on() && wall114() > env_f("STILWATER_MISSION_BOT_SECS", 600.0)) { // stab114: or wall time
            log::info!("BOT33 TIMEOUT {:.1}s (wall {:.1}s) in {name}: {}", self.t, wall114(), app.mission.status());
            self.done_t = Some(self.t);
            return (false, self.shot("timeout"));
        }
        // Outcome (end screen): capture, count, stop after N.
        if let Some(o) = app.mission.outcome() {
            let e = *self.end_t.get_or_insert(self.t);
            if self.t - e < dt * 1.5 {
                log::info!("BOT33 {:.1}s OUTCOME {name}: {o:?}", self.t);
            }
            if self.t - e >= 1.5 && self.t - e - dt < 1.5 {
                cap = cap110.take().or_else(|| self.shot(&format!("{name}_end")));
                if o == crate::mission::script::Outcome::Success {
                    self.finished.push(name.clone());
                    log::info!("BOT33 MISSION COMPLETE {name} ({} done)", self.finished.len());
                    if self.finished.len() as f32 >= env_f("STILWATER_MISSION_BOT_N", 1.0) { self.done_t = Some(self.t); }
                } else {
                    log::info!("BOT33 MISSION FAILED {name}: {o:?}");
                    if std::env::var("STILWATER_TAIL154_RETRY").is_ok_and(|v| v.trim() == "1") && !self.retry154 { // vk154 QA: play it again, now legally
                        self.retry154 = true;
                        self.trail154.clear();
                        self.visited.clear();
                        log::info!("BOT154 {:.1}s forced failure done -> retry", self.t);
                    } else { self.done_t = Some(self.t); }
                }
            }
            return (false, cap.or(cap110));
        }
        // play140 #202 QA (STILWATER_EXIT140_QA=1, bot only): once a dismissed party member starts his get-out (car128 exit140),
        // render camera 4 m off him at chest height, a shot every 0.3 s for 3.6 s (tss01a drop-off at Freckle Bitch's).
        if std::env::var("STILWATER_EXIT140_QA").is_ok_and(|v| v.trim() == "1") && let Some((qn, t0)) = crate::beat140::exit_qa(self.t) {
            let e = self.t - t0;
            if let Some(a) = app.mission.actors.list.iter().find(|a| a.name.eq_ignore_ascii_case(&qn)) {
                let (p, inc) = (a.pos, a.in_car);
                let cam = p + Vec3::new(3.0, 1.8, 3.0);
                let look = p + Vec3::Y * 0.9 - cam;
                if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = if e < 3.6 { Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())) } else { None }; }
                if e < 3.6 && crate::beat140::exit_qa_shot(e) {
                    log::info!("exit140 QA {e:.1}s: {} at ({:.1},{:.1},{:.1}) in_car {inc}", a.name, p.x, p.y, p.z);
                    return (false, self.shot(&format!("ex{:02}", (e / 0.3) as u32)));
                }
            }
        }
        self.end_t = None; // vk154: no end screen up (retry after a failure)
        // Cutscenes: real skip path (and the script placeholder).
        let view = app.mission.script().map(|s| s.view());
        let in_cs = cinematic || view.as_ref().is_some_and(|v| v.cutscene.is_some());
        if in_cs {
            self.cs_t += dt;
            // play119 QA (#52): STILWATER_BOT_CS119=1 -> one capture 2.5 s into each mission cutscene (before the skip).
            if std::env::var("STILWATER_BOT_CS119").is_ok_and(|v| v == "1") && self.cs_t > 2.5 && self.cs119 == 0.0 {
                self.cs119 = 1.0;
                return (false, self.shot("cs"));
            }
            if self.cs_t > 3.0 {
                self.cs119 = 0.0;
                self.cs_t = 0.0;
                app.flow_skip = true;
                app.mission.skip_cutscene();
                log::info!("BOT33 {:.1}s skip cutscene {:?}", self.t, view.as_ref().and_then(|v| v.cutscene.as_ref().map(|c| c.name.clone())));
            }
            return (false, None);
        }
        self.cs_t = 0.0;
        // mission47: vk06a 'Earn some police notoriety' waits for notoriety_get("police") >= 2 (vk06a.lua:256-265); a
        // player shoots around in the street. Bot: one civilian-shooting crime every 2 s (the retail notoriety event,
        // through the real notoriety tables) until police level 2.
        if crate::mission::script::on47() {
            let asks = view.as_ref().is_some_and(|v| [v.objective.as_ref(), v.help.as_ref()].into_iter().flatten().any(|(k, _)| k.to_ascii_lowercase().contains("get_notoriety")));
            if asks && !self.noto47.0 { log::info!("BOT47 {:.1}s script asks for police notoriety", self.t); self.noto47.0 = true; }
            let lvl = app.combat.ctl.notoriety.get_level(sr_gameplay::Faction::Police);
            if self.noto47.0 && lvl >= 2 { log::info!("BOT47 {:.1}s police notoriety {lvl} reached", self.t); self.noto47.0 = false; }
            if self.noto47.0 && self.t - self.noto47.1 > 2.0 {
                self.noto47.1 = self.t;
                let now = app.combat.ctl.now;
                let ok = app.combat.ctl.notoriety.add_event(sr_gameplay::Faction::Police, sr_gameplay::NotorietyEvent::CivilianShooting, now);
                log::info!("BOT47 {:.1}s crime CivilianShooting -> accepted {ok}, police level {lvl}", self.t);
            }
        }
        // mission34: the script polls get_vehicle_speed while we drive (vk09 interrogation: >= 50 mph):
        // bot cheat - fly the car straight ahead at 26 m/s, 40 m above the streets, while it polls.
        let sp = app.mission.script().map_or(0, |s| s.call_count("get_vehicle_speed"));
        // mission35: only for the missions that wait for a high speed (vk02 >= 40, vk09 >= 50); vk05 polls
        // get_vehicle_speed for the limo to STOP (flying it never ended). STILWATER_MISSION_BOT_SPEED = list.
        let fast = std::env::var("STILWATER_MISSION_BOT_SPEED").unwrap_or_else(|_| "vk02,vk09".into()).split(',').any(|m| m.trim().eq_ignore_ascii_case(&name));
        let sp = if fast { sp } else { self.speed_polls34 };
        // mission37: speed mode only while the script polls get_vehicle_speed fast (vk09 interrogation loop ~3/s);
        // after it vk09 still polls ~2 per 5 s and the bot flew the car 40 m up out of vk09_parking_lot1 (the 'roof':
        // parking_exit fired, penthouse entrance disabled again; it polls in pairs). Rate over 2 s windows: >= 4 polls.
        let sp = if crate::mission::script::on37() && fast {
            if self.t - self.sp_win37.0 >= 2.0 { self.sp_win37 = (self.t, sp, sp.saturating_sub(self.sp_win37.1) >= 4); }
            if self.sp_win37.2 { sp } else { self.speed_polls34 }
        } else { sp };
        if sp > self.speed_polls34 { if self.speed_t34 <= 0.0 { log::info!("BOT33 {:.1}s speed mode (get_vehicle_speed polled {sp}) car {} id {:?}", self.t, app.player.in_vehicle(), app.drive.driving_id()); } self.speed_t34 = 1.0; }
        self.speed_polls34 = sp;
        self.speed_t34 -= dt;
        if self.speed_t34 > 0.0 && app.player.in_vehicle() && let Some(id) = app.drive.driving_id() && let Some(v) = app.player.physics_mut().vehicle_mut(id) {
            let y = *self.speed_y34.get_or_insert(v.sim.position.y + 40.0);
            let f = v.sim.forward();
            let f = Vec3::new(f.x, 0.0, f.z).normalize_or(Vec3::X);
            v.sim.position.y = y;
            v.sim.velocity = f * 26.0;
            v.sim.angular_velocity = Vec3::ZERO;
            return (false, cap);
        } else if self.speed_t34 <= 0.0 { self.speed_y34 = None; }
        // dmg118 QA: one capture each time the damage indicator meter reaches a new stage (full / > 60 % / > 5 % / empty).
        if let Some((l, f)) = app.mission.script().and_then(|s| s.dmg118()) {
            let stage = if f >= 0.99 { 1 } else if f > 0.6 { 2 } else if f > 0.05 { 3 } else { 4 };
            let t0 = *self.dmg118_t.get_or_insert(self.t);
            if stage > self.dmg118 && self.settle <= 0.0 && (stage > 1 || self.t - t0 > 3.0) {
                self.dmg118 = stage;
                log::info!("BOT33 {:.1}s dmg118 meter '{l}' fill {f:.3} stage {stage}", self.t);
                if cap.is_none() { cap = self.shot(&format!("{name}_dmg{stage}")); }
            }
        }
        // Text change -> log + shot.
        let text = view.as_ref().map(|v| {
            let o = v.objective.as_ref().and_then(|(k, _)| app.mission.string(k)).unwrap_or_default();
            let h = v.help.as_ref().and_then(|(k, _)| app.mission.string(k)).unwrap_or_default();
            format!("obj '{o}' help '{h}'")
        }).unwrap_or_default();
        if text != self.last_text && !text.is_empty() && text != "obj '' help ''" {
            log::info!("BOT33 {:.1}s {name} {text}", self.t);
            self.last_text = text;
            if self.settle <= 0.0 {
                // play119 QA: STILWATER_BOT_OBJDELAY119=<s> -> the objective capture waits (help lines fade in over 0.25 s)
                let d = env_f("STILWATER_BOT_OBJDELAY119", 0.0);
                if d > 0.0 { self.objd119 = d; } else { cap = self.shot(&format!("{name}_obj")); }
            }
        }
        if self.objd119 > 0.0 {
            self.objd119 -= dt;
            if self.objd119 <= 0.0 && cap.is_none() { cap = self.shot(&format!("{name}_obj")); }
        }
        self.log_t += dt;
        if self.log_t > 3.0 {
            self.log_t = 0.0;
            let p = app.player.position();
            log::info!("BOT33 {:.1}s status {} | player ({:.0},{:.0},{:.0}) car {} hp {:.0}% vk {} | {}", self.t, app.mission.status(), p.x, p.y, p.z,
                app.player.in_vehicle(), app.combat.ctl.health.health.fraction() * 100.0,
                app.combat.ctl.notoriety.get_level(sr_gameplay::Faction::ViceKings), self.last_text);
            // sr1mis76: party members (vk07 King must be within 20 m at the church drop-off).
            let party: Vec<String> = app.mission.actors.list.iter().filter(|a| a.follow).map(|a| format!("{} alive {} in_car {} ({:.0},{:.0},{:.0})", a.name, a.alive, a.in_car, a.pos.x, a.pos.y, a.pos.z)).collect();
            if !party.is_empty() { log::info!("BOT76 {:.1}s party {:?}", self.t, party); }
        }
        // Test-run survival (the bot does not fight back): STILWATER_MISSION_BOT_GOD=0 = mortal.
        if std::env::var("STILWATER_MISSION_BOT_GOD").map_or(true, |v| v != "0") && app.combat.ctl.health.health.fraction() < 0.5 {
            app.combat.ctl.health.health.heal(400.0);
        }
        // sr1mis75: car god for the bot's own (non-mission) car - tss02 9200: the bot sat in its car beside the gang,
        // 52/52 pistol hits blew it up with the player inside (bot-only: a player drives away / gets out). Mission cars
        // (vk06b chariot, lc09 ...) are never repaired. STILWATER_MISSION_BOT_CARGOD=0 = off.
        if std::env::var("STILWATER_MISSION_BOT_CARGOD").map_or(true, |v| v != "0") && app.player.in_vehicle()
            && let Some(id) = app.drive.driving_id() && !app.mission.veh33.cars.iter().any(|c| c.1 == id)
            && let Some(hp) = app.drive.bot_repair75(0.4) {
            log::info!("BOT75 {:.1}s repaired the bot's own car ({hp:.0} hp)", self.t);
        }
        // vk154 QA only (#284, STILWATER_TAIL154_QA=<m>): hold this distance to the tail target every frame (on its own track).
        if let Some(hold) = env_opt154("STILWATER_TAIL154_QA").filter(|_| !self.retry154) && let Some((tp, ..)) = app.mission.script().and_then(|s| s.tail_rule154()) {
            if self.trail154.last().is_none_or(|q| (*q - tp).length() > 0.5) { self.trail154.push(tp); }
            let ppos = app.player.position();
            if let Some(q) = self.trail154.iter().rev().find(|q| (**q - tp).length() >= hold).copied() && (q - ppos).length() > 0.4 {
                if app.player.in_vehicle() { app.drive.exit(&mut app.player); }
                crate::mission::Mission::teleport(&mut app.player, &mut app.camera, q + Vec3::Y * 0.3, 0.0);
            }
            if self.t - self.tail_t154 > 5.0 { self.tail_t154 = self.t; log::info!("BOT154 {:.1}s QA hold {hold:.0} m: {:.1} m, timer {:?}", self.t, (tp - ppos).length(), app.mission.script().and_then(|s| s.timer34())); return (false, self.shot("hold")); }
            return (false, cap);
        }
        if self.settle > 0.0 { self.settle -= dt; if !std::env::var("STILWATER_NPC131_QA_NOSETTLE").is_ok_and(|v| v.trim() == "1") { return (false, cap); } } // fix144a QA only (#224): =1 -> no settle pause, NPC131 shots start with the exit
        // vk154 QA only (#285, STILWATER_HOS154_QA=1): vk01 hostage room, the USER's two views (outside at the locked door, inside),
        // stage 0 = the girl from the car is in the room, stage 1 = both other hostages are there too; a guard near them is hit first.
        if std::env::var("STILWATER_HOS154_QA").is_ok_and(|v| v.trim() == "1") && self.hos154.0 < 2 {
            let want = ["ho_in_car", "hostage1"][self.hos154.0 as usize];
            let room = Vec3::new(-28.0, -3.87, -149.0);
            let ready = app.mission.actors.list.iter().any(|a| a.alive && !a.in_car && a.name.to_ascii_lowercase().ends_with(want) && (a.pos - room).length() < 12.0);
            if ready || self.hos154.1 > 0.0 {
                if self.hos154.1 == 0.0 { self.hos154.1 = self.t; self.hos154.2 = -1; }
                let e = self.t - self.hos154.1;
                let n = e.floor() as i32;
                let outside = e < 8.0;
                let (spot, cam, look) = if outside { (Vec3::new(-30.6, -3.3, -143.4), Vec3::new(-31.3, -1.9, -142.4), Vec3::new(-29.0, -2.9, -145.8)) }
                    else { (Vec3::new(-30.4, -3.3, -149.6), Vec3::new(-31.2, -1.4, -149.6), Vec3::new(-27.8, -3.0, -148.4)) };
                if n != self.hos154.2 {
                    self.hos154.2 = n;
                    if n == 0 || n == 8 {
                        if app.player.in_vehicle() { app.drive.exit(&mut app.player); }
                        let l = look - spot;
                        crate::mission::Mission::teleport(&mut app.player, &mut app.camera, spot, (-l.x).atan2(-l.z));
                        let l = look - cam;
                        if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = Some((cam, (-l.x).atan2(-l.z).to_degrees(), (l.y / l.length()).asin().to_degrees())); }
                    }
                    if n == 2 {
                        let near = app.mission.actors.list.iter().filter(|a| a.alive && !a.name.contains("ho") && (a.pos - room).length() < 28.0).map(|a| (a.id, a.name.clone())).next()
                            .or_else(|| app.mission.actors.list.iter().find(|a| a.name.to_ascii_lowercase().ends_with(want)).map(|a| (a.id, a.name.clone())));
                        if let Some((id, who)) = near { log::info!("hos154 QA: the player hits {who}"); app.mission.actors.on_hit(id, false, spot); }
                    }
                    for a in app.mission.actors.list.iter().filter(|a| (a.pos - room).length() < 12.0) {
                        log::info!("hos154 QA {} +{n}: {} at ({:.1},{:.1},{:.1}) alive {} aware {}", self.hos154.0, a.name, a.pos.x, a.pos.y, a.pos.z, a.alive, a.aware);
                    }
                    if [5, 7, 11, 14, 17].contains(&n) { return (false, self.shot(&format!("hos{}_{n:02}", self.hos154.0))); }
                    if n >= 18 {
                        if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = None; }
                        self.hos154 = (self.hos154.0 + 1, 0.0, -1);
                    }
                }
                return (false, cap);
            }
        }
        // vk154 QA only (#284, STILWATER_NOFOLLOW154=<s>): while a distance display runs the player stays where he is for <s> seconds
        // (does the mission's own lua monitor warn + fail when the target gets away?), then the bot goes on.
        if let Some((n, tp, w)) = env_opt154("STILWATER_NOFOLLOW154").filter(|s| self.nofol154 < *s).and_then(|_| app.mission.script()).and_then(|s| s.follow47()) {
            if (self.nofol154 / 5.0) as i32 != ((self.nofol154 + dt) / 5.0) as i32 { log::info!("BOT154 {:.1}s nofollow {:.0}s: {n} at {:.0} m (limit {w:.0}) timer {:?}", self.t, self.nofol154, (tp - app.player.position()).length(), app.mission.script().and_then(|s| s.timer34())); }
            self.nofol154 += dt;
            return (false, cap);
        }
        // mission49: a race is on (RACE49_LUA, wr02). The script blows an opponent up after the player stayed within 20 m
        // of it long enough ('taunt', wr02.lua:450-475) and fails the mission when the player damages one
        // (wr02_fail_enemy): never shoot, stay 9 m behind the nearest opponent (along its motion), checked every 0.25 s.
        // mission126 QA (STILWATER_M3FIX126_QA=<s>, bot only): once tss02 says 'Kill the three gang lieutenants', stand where the USER
        // stood (shot 10: 344,-4,365, looking east down the docks) for <s> seconds, a shot every 2 s (radar: stale trigger square?
        // lieutenant kill icons? Saints ts1/ts2 fighting?), then let the bot finish the mission.
        // gang128 #68 QA (STILWATER_CAR68_QA=1, bot only): once tss02 says 'Kill the three gang lieutenants', a car 18 m from the nearest
        // shown rival gang member (on the player's side) heading at him with the player in it; W held 1.5-5.5 s (the USER's 'drive into
        // the gang members'), a capture every 0.2 s 1.5-6.5 s, actor states logged; then the bot goes on.
        if std::env::var("STILWATER_CAR68_QA").is_ok_and(|v| v.trim() == "1") && name == "tss02" && self.last_text.to_ascii_lowercase().contains("lieutenant") && app.player.active {
            static Q68: std::sync::Mutex<(u8, f32, u64, i32)> = std::sync::Mutex::new((0, 0.0, 0, -1));
            let mut q = Q68.lock().unwrap();
            if q.0 == 0 {
                q.0 = 1; q.1 = self.t;
                let me = app.player.position();
                let hidden = |n: &str| app.mission.script().is_some_and(|s| s.hidden125(n));
                if let Some(v) = app.mission.actors.list.iter().filter(|x| x.alive && !x.in_car && !x.follow && { let p = x.preset.to_ascii_lowercase(); p.starts_with("wr_") || p.starts_with("lc_") || p.starts_with("vk_") } && !hidden(&x.name) && !x.name.to_ascii_lowercase().contains("dead"))
                    .min_by(|p, q| (p.pos - me).length().total_cmp(&(q.pos - me).length())) {
                    // the most open of 16 directions around him (static rays at bumper height 0.6 m, 20 m), the car 16 m out on it
                    let ph = app.player.physics();
                    let (to, clear) = (0..16).map(|i| { let a = i as f32 * std::f32::consts::TAU / 16.0; let d = Vec3::new(a.sin(), 0.0, a.cos());
                        let o = v.pos + Vec3::Y * 0.6; let l = [-1.0f32, 0.0, 1.0].iter().map(|s| { let side = Vec3::new(d.z, 0.0, -d.x) * *s; ph.raycast_static(o + side, d, 20.0).map_or(20.0, |h| h.distance) }).fold(20.0f32, f32::min); (d, l) })
                        .max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((Vec3::X, 0.0));
                    log::info!("car68 QA: open direction {to:.2} clear {clear:.1} m");
                    let spot = v.pos + to * 16.0f32.min(clear - 2.5).max(8.0);
                    let yaw = (-to.x).atan2(-to.z);
                    if app.player.in_vehicle() { app.drive.exit(&mut app.player); }
                    let ok = app.drive.qa_spawn_enter145(&mut app.player, spot, yaw);
                    q.2 = v.id;
                    log::info!("car68 QA: car at {spot:.1} heading {yaw:.2} at {} ({}) at {:.1}, entered {ok}", v.name, v.preset, v.pos);
                }
                return (false, None);
            }
            let k = self.t - q.1;
            if q.0 == 1 && k >= 1.4 {
                // re-aim: the target walked since the spawn -> the car 14 m from where he stands now, nose on him (same open side)
                q.0 = 3;
                let tid = q.2;
                if let Some(tp) = app.mission.actors.list.iter().find(|a| a.id == tid && a.alive).map(|a| a.pos)
                    && let Some(id) = app.drive.driving_id() {
                    // gang129: the clearest of 16 directions around where he stands NOW (c68c: the car-to-target line ran into crates)
                    let ph = app.player.physics();
                    let (open, clear) = (0..16).map(|i| { let a = i as f32 * std::f32::consts::TAU / 16.0; let d = Vec3::new(a.sin(), 0.0, a.cos());
                        let o = tp + Vec3::Y * 0.6; let l = [-1.2f32, 0.0, 1.2].iter().map(|s| { let side = Vec3::new(d.z, 0.0, -d.x) * *s; ph.raycast_static(o + side, d, 16.0).map_or(16.0, |h| h.distance) }).fold(16.0f32, f32::min); (d, l) })
                        .max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((Vec3::X, 0.0));
                    log::info!("car68 QA: re-aim open direction {open:.2} clear {clear:.1} m");
                    let Some(v) = app.player.physics_mut().vehicle_mut(id) else { return (false, None) };
                    let to = if clear >= 10.0 { open } else { Vec3::new(v.sim.position.x - tp.x, 0.0, v.sim.position.z - tp.z).normalize_or(Vec3::X) };
                    let back = if clear >= 10.0 { (clear - 1.5).min(14.0) } else { 14.0 };
                    let yaw = (-to.x).atan2(-to.z);
                    v.sim.position = Vec3::new(tp.x + to.x * back, v.sim.position.y, tp.z + to.z * back);
                    v.sim.rotation = glam::Quat::from_rotation_y(yaw);
                    v.sim.velocity = Vec3::ZERO;
                    v.sim.angular_velocity = Vec3::ZERO;
                    let f = v.sim.forward();
                    log::info!("car68 QA: re-aimed at actor {tid} at {tp:.1}: car {:.1} fwd {f:.2} (wanted {:.2})", v.sim.position, -to);
                }
            }
            if (q.0 == 1 || q.0 == 3) && k < 6.5 {
                if (1.5..5.5).contains(&k) { app.keys.insert(winit::keyboard::KeyCode::KeyW); } else { app.keys.remove(&winit::keyboard::KeyCode::KeyW); }
                let n = (k / 0.2) as i32;
                if k >= 1.5 && n != q.3 {
                    q.3 = n;
                    let sp = app.drive.driving_id().and_then(|id| app.player.physics().vehicle(id).map(|v| v.sim.velocity.length())).unwrap_or(0.0);
                    let st: Vec<String> = app.mission.actors.list.iter().filter(|a| (a.pos - app.player.position()).length() < 25.0 && !a.follow)
                        .map(|a| format!("{} {:.1} m alive {} at ({:.1},{:.1},{:.1})", a.name, (a.pos - app.player.position()).length(), a.alive, a.pos.x, a.pos.y, a.pos.z)).collect();
                    log::info!("car68 QA: t {k:.1} car {sp:.1} m/s, actors < 25 m: [{}]", st.join(", "));
                    drop(q);
                    return (false, self.shot(&format!("c68_{n:02}")));
                }
                return (false, None);
            }
            if q.0 == 1 || q.0 == 3 { q.0 = 2; app.keys.remove(&winit::keyboard::KeyCode::KeyW); log::info!("car68 QA: done"); }
        }
        // world137 #184 QA (STILWATER_MAP137_QA=1, bot only): tss02 from 'Kill the three gang lieutenants' on, 2 s after each new
        // objective / help text: a radar capture, then one pause-map session (qa_live pause_frame p1..p6, PZ137); the bot holds still
        // for 11 s (no teleport) so the map shows the step where the USER stood.
        if std::env::var("STILWATER_MAP137_QA").is_ok_and(|v| v.trim() == "1") && name == "tss02" && app.player.active {
            static M137: std::sync::Mutex<(String, f32, u8, bool)> = std::sync::Mutex::new((String::new(), 0.0, 0, false));
            let mut m = M137.lock().unwrap();
            let lt = self.last_text.to_ascii_lowercase();
            if lt.contains("lieutenant") { m.3 = true; }
            if m.3 && self.last_text != m.0 {
                m.0 = self.last_text.clone(); m.1 = self.t; m.2 = 0;
                let wp = app.mission.script().map(|s| format!("{:?}", s.view().waypoint)).unwrap_or_default();
                log::info!("world137 map QA: new text {} at {:.1} s, waypoint {wp}", self.last_text, self.t);
            }
            if m.3 && !m.0.is_empty() && self.t - m.1 < 11.0 {
                let k = self.t - m.1;
                if m.2 == 0 && k >= 2.0 {
                    m.2 = 1;
                    let v = app.mission.script().map(|s| s.view());
                    log::info!("world137 map QA: radar shot + pause map for '{}': waypoint {:?} markers {:?} ingame {:?}", m.0,
                        v.as_ref().map(|v| v.waypoint.clone()), v.as_ref().map(|v| v.npc_markers.len()), v.as_ref().map(|v| v.ingame.clone()));
                    drop(m);
                    return (false, self.shot("m137_radar"));
                }
                if m.2 == 1 && k >= 2.6 { m.2 = 2; crate::qa_live::PZ137.store(true, std::sync::atomic::Ordering::Relaxed); }
                return (false, None);
            }
        }
        // world137 #186 QA (STILWATER_STOP137_QA=drive|bail, bot only): tss02 'Drop Julius and Troy off at the church' - arrive IN a moving
        // car like the USER: on foot to a spot 12-40 m out on the clearest line to tss02_pickup (followers come along), a car there, wait
        // until Troy + Julius sit in it, W held straight into the trigger box. drive: W released 0.3 s after the trigger fired (the script's
        // vehicle_stop must stop the car); bail: F on the frame the trigger fired (player gets out while the car rolls). Then 25 s hands off
        // (old = hangs here), captures every 0.5 s, then the bot goes on.
        if let Ok(mode) = std::env::var("STILWATER_STOP137_QA") && (mode == "drive" || mode == "bail") && name == "tss02"
            && self.last_text.to_ascii_lowercase().contains("drop julius") && app.player.active {
            static Q137: std::sync::Mutex<(u8, f32, Vec3, f32, i32, f32)> = std::sync::Mutex::new((0, 0.0, Vec3::ZERO, 0.0, -1, 0.0));
            let mut q = Q137.lock().unwrap();
            let tc = app.mission.defs().triggers.get("tss02_pickup").and_then(|t| app.mission.defs().trigger_center(t));
            let fired = app.mission.script().is_some_and(|s| !s.trigger_enabled("tss02_pickup"));
            let k = self.t - q.1;
            if let Some(tp) = tc && q.0 < 6 {
                let sp = app.drive.driving_id().and_then(|id| app.player.physics().vehicle(id).map(|v| v.sim.velocity.length())).unwrap_or(0.0);
                let me = app.player.position();
                if q.0 == 0 {
                    let ph = app.player.physics();
                    let (to, clear) = (0..16).map(|i| { let a = i as f32 * std::f32::consts::TAU / 16.0; let d = Vec3::new(a.sin(), 0.0, a.cos());
                        let o = tp + Vec3::Y * 0.6; let l = [-1.3f32, 0.0, 1.3].iter().map(|s| { let side = Vec3::new(d.z, 0.0, -d.x) * *s; ph.raycast_static(o + side, d, 45.0).map_or(45.0, |h| h.distance) }).fold(45.0f32, f32::min); (d, l) })
                        .max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((Vec3::X, 20.0));
                    let spot = tp + to * (clear - 5.0).clamp(12.0, 40.0);
                    let yaw = (-to.x).atan2(-to.z); /* car68: this yaw faces -to = towards the trigger */
                    q.0 = 1; q.1 = self.t; q.2 = spot; q.3 = yaw;
                    log::info!("stop137 QA {mode}: trigger tss02_pickup at {tp:.1}, open dir {to:.2} clear {clear:.1} m -> car spot {spot:.1} yaw {yaw:.2}");
                    drop(q);
                    self.teleport(app, spot, "stop137 QA approach");
                    return (false, None);
                }
                if q.0 == 1 && k >= 3.0 {
                    let (spot, yaw) = (q.2, q.3);
                    if app.player.in_vehicle() { app.drive.exit(&mut app.player); }
                    let ok = app.drive.qa_spawn_enter145(&mut app.player, spot, yaw);
                    log::info!("stop137 QA {mode}: car at {spot:.1} entered {ok}");
                    q.0 = 2; q.1 = self.t;
                    return (false, None);
                }
                if q.0 == 1 { return (false, None); }
                if q.0 == 2 {
                    let party: Vec<(String, bool)> = app.mission.actors.list.iter().filter(|a| a.follow && a.alive).map(|a| (a.name.clone(), a.in_car)).collect();
                    let all_in = !party.is_empty() && party.iter().all(|p| p.1);
                    if (all_in && app.player.in_vehicle() && app.drive.driving_id().is_some() && k > 2.0) || k > 20.0 {
                        log::info!("stop137 QA {mode}: party {party:?} player in car {} after {k:.1} s -> go", app.player.in_vehicle());
                        if let Some(id) = app.drive.driving_id() && let Some(v) = app.player.physics_mut().vehicle_mut(id) {
                            let to = Vec3::new(tp.x - v.sim.position.x, 0.0, tp.z - v.sim.position.z).normalize_or(Vec3::X);
                            v.sim.rotation = glam::Quat::from_rotation_y(to.x.atan2(to.z));
                            v.sim.velocity = Vec3::ZERO; v.sim.angular_velocity = Vec3::ZERO;
                            log::info!("stop137 QA {mode}: aimed fwd {:.2} want {to:.2}", v.sim.forward());
                        }
                        q.0 = 3; q.1 = self.t; q.4 = -1;
                        drop(q);
                        return (false, self.shot("stop137_go"));
                    }
                    return (false, None);
                }
                let n = (k / 0.5) as i32;
                let new_n = n != q.4;
                if new_n {
                    q.4 = n;
                    let party: Vec<String> = app.mission.actors.list.iter().filter(|a| a.follow).map(|a| format!("{} in_car {} ({:.1},{:.1})", a.name, a.in_car, a.pos.x, a.pos.z)).collect();
                    log::info!("stop137 QA {mode}: phase {} t {k:.1} car {sp:.2} m/s in car {} player ({:.1},{:.1}) dist {:.1} fired {fired} cutscene {} party {party:?}",
                        q.0, app.player.in_vehicle(), me.x, me.z, (me - tp).with_y(0.0).length(), app.mission.script().is_some_and(|s| s.view().cutscene.is_some()));
                }
                if q.0 == 3 {
                    if fired && q.5 == 0.0 {
                        q.5 = self.t;
                        log::info!("stop137 QA {mode}: trigger fired at car speed {sp:.2} m/s in car {}", app.player.in_vehicle());
                        if mode == "bail" {
                            app.keys.remove(&winit::keyboard::KeyCode::KeyW);
                            if app.drive.driving() { app.drive.request_toggle_user53(); log::info!("stop137 QA bail: F pressed at {sp:.2} m/s"); }
                            q.0 = 4; q.1 = self.t;
                        }
                    }
                    let release = (fired && self.t - q.5 >= 0.3) || k > 15.0;
                    if q.0 == 3 && release { app.keys.remove(&winit::keyboard::KeyCode::KeyW); q.0 = 4; q.1 = self.t; log::info!("stop137 QA {mode}: W released (fired {fired}) speed {sp:.2}"); }
                    else if q.0 == 3 { app.keys.insert(winit::keyboard::KeyCode::KeyW); }
                } else if q.0 == 4 && k > 25.0 {
                    q.0 = 6; app.keys.remove(&winit::keyboard::KeyCode::KeyW);
                    log::info!("stop137 QA {mode}: hands off over (fired {fired}) - bot goes on");
                }
                if new_n && q.0 >= 3 { drop(q); return (false, self.shot(&format!("s137_{n:02}"))); }
                return (false, None);
            }
        }
        // play129 #60 QA (STILWATER_PERSONA129_DRIVE=1, bot only): tss01a, once Troy (a follower) rides in the player's car:
        // phase 1 = car turned in place at the nearest street ped 8-35 m away with a clear static ray, W held 0.5-5 s (run him over);
        // phase 2 (from +7 s, after the retail 5 s persona delay) = car turned at the nearest wall 6-25 m away, W held 0.5-4 s (crash).
        // A capture every 0.5 s; persona128 / mvoice119 lines in the log are the proof (no injected events).
        if std::env::var("STILWATER_PERSONA129_DRIVE").is_ok_and(|v| v.trim() == "1") && name == "tss01a" && app.player.in_vehicle()
            && app.mission.actors.list.iter().any(|a| a.alive && a.follow && a.in_car)
        {
            static Q60: std::sync::Mutex<(u8, f32, i32)> = std::sync::Mutex::new((0, 0.0, -1));
            let mut q = Q60.lock().unwrap();
            if q.0 == 0 || q.0 == 2 {
                if q.0 == 2 && self.t - q.1 < 7.0 { return (false, None); }
                let wall = q.0 == 2;
                let Some(id) = app.drive.driving_id() else { return (false, None) };
                let Some(cp) = app.player.physics().vehicle(id).map(|v| v.sim.position) else { return (false, None) };
                let ph = app.player.physics();
                let o = cp + Vec3::Y * 0.6;
                let dir = if wall {
                    (0..24).filter_map(|i| { let a = i as f32 * std::f32::consts::TAU / 24.0; let d = Vec3::new(a.sin(), 0.0, a.cos());
                        ph.raycast_static(o, d, 25.0).filter(|h| h.distance > 6.0).map(|h| (d, h.distance)) }).min_by(|a, b| a.1.total_cmp(&b.1))
                } else {
                    app.peds.positions().into_iter().map(|p| Vec3::new(p.x - cp.x, 0.0, p.z - cp.z)).filter(|d| (8.0..35.0).contains(&d.length()))
                        .filter(|d| ph.raycast_static(o, *d, d.length()).is_none()).map(|d| (d.normalize(), d.length())).min_by(|a, b| a.1.total_cmp(&b.1))
                };
                log::info!("persona129 QA: phase {} target {:?} riders {:?}", if wall { "wall" } else { "ped" }, dir, app.mission.actors.list.iter().filter(|a| a.follow && a.in_car).map(|a| a.name.clone()).collect::<Vec<_>>());
                if let Some((d, _)) = dir && let Some(v) = app.player.physics_mut().vehicle_mut(id) {
                    v.sim.rotation = glam::Quat::from_rotation_y(d.x.atan2(d.z));
                    v.sim.velocity = Vec3::ZERO;
                    v.sim.angular_velocity = Vec3::ZERO;
                    log::info!("persona129 QA: car fwd {:.2} wanted {d:.2}", v.sim.forward());
                }
                q.0 += 1; q.1 = self.t; q.2 = -1;
                return (false, None);
            }
            if q.0 == 1 || q.0 == 3 {
                let k = self.t - q.1;
                let hold = if q.0 == 1 { 5.0 } else { 4.0 };
                if (0.5..hold).contains(&k) { app.keys.insert(winit::keyboard::KeyCode::KeyW); } else { app.keys.remove(&winit::keyboard::KeyCode::KeyW); }
                if k < hold + 1.5 {
                    let n = (k / 0.5) as i32;
                    if n != q.2 {
                        q.2 = n;
                        let sp = app.drive.driving_id().and_then(|id| app.player.physics().vehicle(id).map(|v| v.sim.velocity.length())).unwrap_or(0.0);
                        log::info!("persona129 QA: phase {} t {k:.1} car {sp:.1} m/s", q.0);
                        let lab = format!("p60_{}_{n:02}", q.0);
                        drop(q);
                        return (false, self.shot(&lab));
                    }
                    return (false, None);
                }
                app.keys.remove(&winit::keyboard::KeyCode::KeyW);
                log::info!("persona129 QA: phase {} done", q.0);
                q.0 += 1; q.1 = self.t;
                return (false, None);
            }
        }
        let qa126 = env_f("STILWATER_M3FIX126_QA", 0.0);
        if qa126 > 0.0 && name == "tss02" && self.last_text.to_ascii_lowercase().contains("lieutenant") && app.player.active {
            static QA126: std::sync::Mutex<Option<(f32, i32)>> = std::sync::Mutex::new(None);
            let mut g = QA126.lock().unwrap();
            let first = g.is_none();
            let (t0, last) = *g.get_or_insert((self.t, -1));
            if first {
                drop(g);
                if app.player.in_vehicle() { app.drive.exit(&mut app.player); }
                // STILWATER_M3FIX126_QA_POS=x,z,yaw_deg (camera yaw_deg; -90 = looking +x) moves the hold spot (#141 look at the Saints)
                let qp: Vec<f32> = std::env::var("STILWATER_M3FIX126_QA_POS").unwrap_or_default().split(',').filter_map(|x| x.trim().parse().ok()).collect();
                let (qx, qz, qy) = if qp.len() == 3 { (qp[0], qp[1], -qp[2].to_radians()) } else { (344.0, 365.0, std::f32::consts::FRAC_PI_2) };
                crate::mission::Mission::teleport(&mut app.player, &mut app.camera, Vec3::new(qx, -3.4, qz), qy);
                log::info!("m3fix126 QA: at the USER spot (344,365), holding {qa126} s");
                return (false, None);
            }
            // mission126 #137 QA (STILWATER_WHIPKD126_QA=1): at 2 s stand 1.6 m in front of the nearest shown rival gang member, at 3 s a
            // landed pistol whip on him (the queue combat.rs fills when a gun-melee hit lands = the USER's RMB whip), shots every 0.25 s 2.75..7 s.
            if std::env::var("STILWATER_WHIPKD126_QA").is_ok_and(|v| v.trim() == "1") && self.t - t0 < qa126 {
                static W126: std::sync::Mutex<(u8, u64, Vec3, i32)> = std::sync::Mutex::new((0, 0, Vec3::ZERO, -1));
                let dt0 = self.t - t0;
                let mut w = W126.lock().unwrap();
                if w.0 == 0 && dt0 >= 2.0 {
                    w.0 = 1;
                    let me = app.player.position();
                    let hidden = |n: &str| app.mission.script().is_some_and(|s| s.hidden125(n));
                    if let Some(v) = app.mission.actors.list.iter().filter(|x| x.alive && !x.in_car && !x.follow && { let p = x.preset.to_ascii_lowercase(); p.starts_with("wr_") || p.starts_with("lc_") || p.starts_with("vk_") } && !hidden(&x.name))
                        .min_by(|p, q| (p.pos - me).length().total_cmp(&(q.pos - me).length())) {
                        let to = Vec3::new(me.x - v.pos.x, 0.0, me.z - v.pos.z).normalize_or(Vec3::X);
                        let at = v.pos + to * 1.6;
                        let (id, vp, name) = (v.id, v.pos, v.name.clone());
                        let yaw = (to.x).atan2(to.z) + 0.9; // camera forward = (-sin, -cos) = -to (looks at the victim), turned 0.9 rad so the player's body does not hide him
                        crate::mission::Mission::teleport(&mut app.player, &mut app.camera, at + Vec3::Y * 0.6, -yaw);
                        w.1 = id; w.2 = -to;
                        log::info!("whipkd126 QA: player 1.6 m in front of {name} at {vp:.1?}");
                    }
                }
                if w.0 == 1 && dt0 >= 3.0 && w.1 != 0 {
                    w.0 = 2;
                    if let Ok(mut q) = crate::combat::WHIPKD125.lock() { q.push((w.1, w.2)); }
                    log::info!("whipkd126 QA: landed pistol whip on actor {}", w.1);
                }
                // corpse188 QA (STILWATER_CORPSE188_QA=<s>): the whipped man is killed at <s> (4.5 = while he lies)
                let kq = env_f("STILWATER_CORPSE188_QA", 0.0);
                if w.0 == 2 && kq > 0.0 && dt0 >= kq { w.0 = 3; app.combat.extra_hits.push((w.1, true)); log::info!("corpse188 QA: actor {} killed {:.1} s after the whip", w.1, dt0 - 3.0); }
                let k = (dt0 / 0.25) as i32;
                if (2.75..7.0).contains(&dt0) && k != w.3 { w.3 = k; drop(w); return (false, self.shot(&format!("wk_{k:02}"))); }
                return (false, None);
            }
            // play138 #183 PRONE138 QA (STILWATER_PRONE138_QA=1, with STILWATER_M3FIX126_QA=<secs>): REAL RMB presses (combat.melee.live_alt121 =
            // the harness right click): at 2 s the player stands 1.2 m in front of the nearest shown rival gang member facing him, 3 s RMB
            // (pistol whip -> fall), once he lies (kd114) the player steps to 1.0 m from his body and RMB again (prone kick on a lying target).
            // Side camera on the victim (VQA_CAM124), a shot every 0.2 s 2.8..10 s.
            if std::env::var("STILWATER_PRONE138_QA").is_ok_and(|v| v.trim() == "1") && self.t - t0 < qa126 {
                static P138: std::sync::Mutex<(u8, u64, i32, f32)> = std::sync::Mutex::new((0, 0, -1, 0.0));
                let dt0 = self.t - t0;
                let mut w = P138.lock().unwrap();
                let me = app.player.position();
                let vic = app.mission.actors.list.iter().find(|x| x.id == w.1).map(|x| (x.pos, x.alive, x.name.clone()));
                if w.0 == 0 && dt0 >= 2.0 {
                    w.0 = 1;
                    let hidden = |n: &str| app.mission.script().is_some_and(|s| s.hidden125(n));
                    if let Some(v) = app.mission.actors.list.iter().filter(|x| x.alive && !x.in_car && !x.follow && { let p = x.preset.to_ascii_lowercase(); p.starts_with("wr_") || p.starts_with("lc_") || p.starts_with("vk_") } && !hidden(&x.name))
                        .min_by(|p, q| (p.pos - me).length().total_cmp(&(q.pos - me).length())) {
                        let to = Vec3::new(me.x - v.pos.x, 0.0, me.z - v.pos.z).normalize_or(Vec3::X);
                        let at = v.pos + to * 1.2;
                        let (id, vp, name) = (v.id, v.pos, v.name.clone());
                        crate::mission::Mission::teleport(&mut app.player, &mut app.camera, at + Vec3::Y * 0.6, -(to.x).atan2(to.z));
                        w.1 = id;
                        log::info!("prone138 QA: player 1.2 m in front of {name} at {vp:.1?}, inventory {:?}", app.combat.ctl.inventory.listing());
                    }
                }
                if let Some((vp, _, _)) = &vic {
                    let d = Vec3::new(vp.x - me.x, 0.0, vp.z - me.z);
                    if w.0 < 4 && d.length() > 0.3 { app.player.set_facing((-d.x).atan2(-d.z)); }
                    let dn = d.normalize_or(Vec3::X);
                    let side = Vec3::new(-dn.z, 0.0, dn.x);
                    /* high side camera (3 m up, 3.5 m off: looks over car hoods), on the side with no other actor near the camera spot */
                    let clear = |c: Vec3| app.mission.actors.list.iter().filter(|x| x.alive && x.id != w.1).map(|x| Vec3::new(x.pos.x - c.x, 0.0, x.pos.z - c.z).length()).fold(99.0f32, f32::min);
                    let (ca, cb) = (*vp + side * 3.5 - dn * 0.5 + Vec3::Y * 3.0, *vp - side * 3.5 - dn * 0.5 + Vec3::Y * 3.0);
                    let cam = if clear(ca) >= clear(cb) { ca } else { cb };
                    let look = *vp + Vec3::Y * 0.4 - cam;
                    /* camera fixed per phase (set when the phase starts: 1 = at the whip spot, 3 = at the body) so the fall is seen against still ground */
                    static PC138: std::sync::Mutex<u8> = std::sync::Mutex::new(0);
                    let mut pc = PC138.lock().unwrap();
                    if (1..=3).contains(&w.0) && *pc != w.0 && let Ok(mut cc) = crate::mission::actors::VQA_CAM124.lock() {
                        *pc = w.0;
                        *cc = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees()));
                        log::info!("prone138 QA: cam {cam:.1?} victim {vp:.1?} player {me:.1?}");
                    }
                }
                let ds = app.mission.actors.down138(w.1);
                let far138 = vic.as_ref().is_some_and(|v| Vec3::new(v.0.x - me.x, 0.0, v.0.z - me.z).length() > 1.4);
                if w.0 == 1 && dt0 >= 3.0 && w.1 != 0 && far138 && dt0 - w.3 > 0.3 && let Some((vp, _, _)) = &vic { /* he stepped away: back to 1.1 m in front */
                    w.3 = dt0;
                    let to = Vec3::new(me.x - vp.x, 0.0, me.z - vp.z).normalize_or(Vec3::X);
                    let at = *vp + to * 1.1;
                    crate::mission::Mission::teleport(&mut app.player, &mut app.camera, at + Vec3::Y * 0.6, -(to.x).atan2(to.z));
                    log::info!("prone138 QA: victim moved, player back to 1.1 m");
                }
                if w.0 == 1 && dt0 >= 3.0 && w.1 != 0 && !far138 && dt0 - w.3 > 0.25 {
                    w.0 = 2; w.3 = dt0;
                    app.combat.melee.live_alt121 = true;
                    log::info!("prone138 QA: RMB 1 (whip) on actor {} dist {:.2} down {ds}", w.1, vic.as_ref().map_or(-1.0, |v| (v.0 - me).length()));
                }
                if w.0 == 2 && (ds == 2 || dt0 - w.3 > 4.0) {
                    w.0 = 3; w.3 = dt0;
                    if let Some((vp, _, _)) = &vic {
                        let off = Vec3::new(me.x - vp.x, 0.0, me.z - vp.z).normalize_or(Vec3::X);
                        let at = *vp + off * 1.0;
                        crate::mission::Mission::teleport(&mut app.player, &mut app.camera, Vec3::new(at.x, vp.y + 0.6, at.z), -(off.x).atan2(off.z));
                    }
                    log::info!("prone138 QA: victim down state {ds} at {:.2} s after the whip, player steps next to the body", dt0);
                }
                if w.0 == 3 && dt0 - w.3 >= 0.15 {
                    w.0 = 4; w.3 = dt0;
                    app.combat.melee.live_alt121 = true;
                    { let pp = app.player.position(); let near: Vec<(u64, String, f32, bool)> = app.combat.extra_targets.iter().chain(app.peds.combat_view().iter()).filter(|v| v.alive && Vec3::new(v.feet.x - pp.x, 0.0, v.feet.z - pp.z).length() < 2.5).map(|v| (v.id, v.preset.clone(), Vec3::new(v.feet.x - pp.x, 0.0, v.feet.z - pp.z).length(), app.mission.actors.list.iter().any(|a| a.id == v.id && a.follow))).collect(); log::info!("prone138 QA: targets within 2.5 m at RMB 2 (id, preset, dist, party): {near:?}"); }
                    log::info!("prone138 QA: RMB 2 on the lying actor {} dist {:.2} down {ds} downed list {:?}", w.1, vic.as_ref().map_or(-1.0, |v| (v.0 - app.player.position()).length()), crate::combat::DOWNED138.lock().map(|d| d.clone()).unwrap_or_default());
                }
                if dt0 >= 10.0 && w.0 >= 1 { if let Ok(mut cc) = crate::mission::actors::VQA_CAM124.lock() { *cc = None; } }
                let k = (dt0 / 0.2) as i32;
                if (2.8..10.0).contains(&dt0) && k != w.2 { w.2 = k; drop(w); log::info!("prone138 QA shot pk_{k:02}: victim {:.1?} down {ds} player {me:.1?} melee busy {}", vic.as_ref().map(|v| v.0), app.combat.melee.busy()); return (false, self.shot(&format!("pk_{k:02}"))); }
                return (false, None);
            }
            if self.t - t0 < qa126 {
                let k = ((self.t - t0) / 2.0) as i32;
                if k != last {
                    *g = Some((t0, k));
                    drop(g);
                    let icons = app.mission.script().map(|s| { let v = s.view(); (v.minimap.len(), v.npc_icons126.len()) });
                    log::info!("m3fix126 QA: t {:.1} minimap navs+npc kill icons {icons:?}", self.t - t0);
                    return (false, self.shot(&format!("m3_{k:02}")));
                }
                return (false, None);
            }
        }
        if crate::mission::script::on49() && app.player.active {
            let racers = app.mission.script().map(|s| s.race49()).unwrap_or_default();
            if !racers.is_empty() {
                self.race49_t += dt;
                if self.race49_t >= 0.25 {
                    self.race49_t = 0.0;
                    let ppos = app.player.position();
                    if let Some((n, p)) = racers.into_iter().min_by(|a, b| (a.1 - ppos).length().total_cmp(&(b.1 - ppos).length())) {
                        let away = Vec3::new(ppos.x - p.x, 0.0, ppos.z - p.z).normalize_or(Vec3::X);
                        let fwd = self.race49_last.as_ref().filter(|(m, _)| *m == n).map(|(_, q)| Vec3::new(p.x - q.x, 0.0, p.z - q.z))
                            .filter(|v| v.length() > 0.3).map(|v| v.normalize()).unwrap_or(-away);
                        self.race49_last = Some((n.clone(), p));
                        if (p - ppos).length() > 14.0 { self.teleport(app, p - fwd * 9.0, &format!("stay behind racer {n} (mission49 race)")); }
                    }
                }
                return (false, cap);
            }
        }
        // verify127: moved before the 1.5 s action tick (QA shots every _QA_EVERY s, was at most one per tick)
        // gunai123 QA (STILWATER_GUNAI123_QA=<s>, bot only): the first time gunmen engage, hold fire <s> seconds and take a shot every
        // 0.8 s (render camera beside the nearest gunman, gunai123::qa_cam) so the gunfight can be LOOKED at.
        let qa123 = env_f("STILWATER_GUNAI123_QA", 0.0);
        if qa123 > 0.0 {
            static QA123: std::sync::Mutex<Option<(f32, i32)>> = std::sync::Mutex::new(None);
            let engaged = crate::mission::gunai123::QA_ENGAGED123.swap(false, std::sync::atomic::Ordering::Relaxed);
            let mut g = QA123.lock().unwrap();
            if engaged || g.is_some() {
                let first127 = g.is_none(); /* verify127: QA leaves the car (camera beside a gunman needs no car) */
                let (t0, last) = *g.get_or_insert((self.t, -1));
                if first127 && app.player.in_vehicle() { app.drive.exit(&mut app.player); }
                let k = ((self.t - t0) / env_f("STILWATER_GUNAI123_QA_EVERY", 0.8).max(0.05)) as i32; /* verify127: shot interval */
                if self.t - t0 < qa123 {
                    if k != last {
                        *g = Some((t0, k));
                        log::info!("gunai123 QA {:.1}s hold fire, shot {k}", self.t);
                        return (false, self.shot(&format!("gun{k:02}")));
                    }
                    return (false, None);
                }
            }
            // deathrag123 QA: a death ragdoll is live -> a shot every 0.4 s (max 12)
            static RQ123: std::sync::Mutex<(f32, u32)> = std::sync::Mutex::new((-1.0, 0));
            if crate::mission::gunai123::QA_RAGLIVE123.swap(false, std::sync::atomic::Ordering::Relaxed) {
                let mut q = RQ123.lock().unwrap();
                if q.1 < env_f("STILWATER_RAG131_QA_MAX", 12.0) as u32 && self.t - q.0 >= env_f("STILWATER_RAG131_QA_EVERY", 0.4) { /* phys131: QA shot rate (jitter frames) */
                    q.0 = self.t;
                    q.1 += 1;
                    let n = q.1;
                    drop(q);
                    return (false, self.shot(&format!("rag{n:02}")));
                }
            }
        }
        // phys132 QA (#159 LOOK, STILWATER_ESC132_QA=<bot s>, bot only): at <s> the actor STILWATER_ESC132_QA_ACTOR (default tss02_lc10),
        // if alive, is put once at STILWATER_ESC132_QA_AT (default the 14348 stuck spot 509.4,-3.8,389.7 by the docks yard railing);
        // fixed render camera STILWATER_ESC132_QA_CAM="dx,dy,dz" off that spot, a shot every 0.4 s (14 shots), actor position logged.
        let qa132 = env_f("STILWATER_ESC132_QA", 0.0);
        if qa132 > 0.0 && self.t >= qa132 {
            static Q132: std::sync::Mutex<(f32, u32, bool)> = std::sync::Mutex::new((-99.0, 0, false));
            let v3 = |n: &str, d: Vec3| -> Vec3 { let v: Vec<f32> = std::env::var(n).ok().map(|s| s.split(',').filter_map(|x| x.trim().parse().ok()).collect()).unwrap_or_default(); if v.len() == 3 { Vec3::new(v[0], v[1], v[2]) } else { d } };
            let at = v3("STILWATER_ESC132_QA_AT", Vec3::new(509.4, -3.8, 389.7));
            let off = v3("STILWATER_ESC132_QA_CAM", Vec3::new(1.5, 2.2, -4.5));
            let who = std::env::var("STILWATER_ESC132_QA_ACTOR").unwrap_or_else(|_| "tss02_lc10".into());
            let mut q = Q132.lock().unwrap();
            if !q.2 {
                if let Some(a) = app.mission.actors.list.iter_mut().find(|a| a.alive && a.name.eq_ignore_ascii_case(&who)) {
                    log::info!("phys132 esc132 QA {:.1}s: {} put from ({:.1},{:.1},{:.1}) into the railing spot {at:.2}", self.t, a.name, a.pos.x, a.pos.y, a.pos.z);
                    a.pos = at;
                    q.2 = true;
                    let cam = at + off;
                    let look = at + Vec3::Y * 0.9 - cam;
                    if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                }
            } else if q.1 < 14 && self.t - q.0 >= 0.4 {
                q.0 = self.t;
                q.1 += 1;
                let n = q.1;
                drop(q);
                let p = app.mission.actors.list.iter().find(|a| a.name.eq_ignore_ascii_case(&who)).map(|a| (a.pos, a.alive));
                log::info!("phys132 esc132 QA {:.1}s shot {n}: {who} at {p:.2?}", self.t);
                if n == 14 && let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = None; }
                return (false, self.shot(&format!("esc{n:02}")));
            }
        }
        // homie145 BOARD145 QA (#240 #241 #245, STILWATER_BOARD145_QA="<speed m/s> <seconds>", QA only): the first time the player sits in a car
        // with party members alive: the car is turned to open ground, a second car is parked 6.5 m off its passenger side, the homies are put
        // behind that car (12.5 m), the car rolls at <speed> for <seconds>; a shot every 0.4 s (max 45 / until all sit 1.5 s); then (_QA_EXIT = speed,
        // default 0) the player gets out, shots every 0.2 s for 5 s; then the run ends. STILWATER_BOARD145_QA_DENT=1 dents the car first.
        if let Ok(q145) = std::env::var("STILWATER_BOARD145_QA") && !q145.trim().is_empty() {
            let v: Vec<f32> = q145.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            let (sp, secs) = (v.first().copied().unwrap_or(0.0), v.get(1).copied().unwrap_or(0.0));
            #[derive(Clone, Copy, Default)]
            struct Q { t0: f32, last: f32, n: u32, seated: f32, out: f32, d: Vec3, p0: Vec3, f: Vec3 }
            static Q145: std::sync::Mutex<Option<Q>> = std::sync::Mutex::new(None);
            let mut st = *Q145.lock().unwrap();
            let party = |app: &App| app.mission.actors.list.iter().filter(|a| a.alive && a.follow).map(|a| (a.name.clone(), a.in_car, a.pos)).collect::<Vec<_>>();
            if st.is_none() && self.t > 4.0 && let Some(id) = app.drive.driving_id() && !party(app).is_empty() {
                let Some((p, q)) = app.player.physics().vehicle(id).map(|v| (v.sim.position, v.sim.rotation)) else { return (false, cap) };
                let ph = app.player.physics();
                let free = |o: Vec3, d: Vec3, l: f32| ph.raycast_static(o + Vec3::Y * 0.3, d, l).map_or(l, |h| h.distance);
                let best = (0..24).map(|k| { let a = k as f32 * std::f32::consts::TAU / 24.0; let d = Vec3::new(a.sin(), 0.0, a.cos()); let f = Vec3::new(d.z, 0.0, -d.x);
                    let side = [-3.0f32, 0.0, 3.0].iter().map(|s| free(p + f * *s, d, 16.0)).fold(16.0, f32::min);
                    let fwd = [-1.2f32, 1.2].iter().map(|s| free(p + d * *s, f, 30.0)).fold(30.0, f32::min);
                    (side * 1.5 + fwd, d, f) }).max_by(|x, y| x.0.total_cmp(&y.0)).unwrap();
                let (d, f) = (best.1, best.2);
                let f0 = (q * Vec3::Z).with_y(0.0).normalize_or(Vec3::Z);
                if let Some(v) = app.player.physics_mut().vehicle_mut(id) { v.sim.rotation = (glam::Quat::from_rotation_arc(f0, f) * v.sim.rotation).normalize(); v.sim.velocity = Vec3::ZERO; v.asleep = false; v.frozen = false; }
                let c = p + d * 6.5;
                let gy = app.player.physics().raycast_static(c + Vec3::Y * 3.0, -Vec3::Y, 8.0).map_or(p.y, |h| h.point.y);
                let ok = app.drive.qa_spawn145(app.player.physics_mut(), Vec3::new(c.x, gy + 0.6, c.z), f.x.atan2(f.z));
                if env_f("STILWATER_BOARD145_QA_DENT", 0.0) > 0.0 { app.drive.qa_dent145(app.player.physics()); }
                crate::mission::actors::car128::qa_clear145();
                let mut k = 0.0;
                for a in app.mission.actors.list.iter_mut().filter(|a| a.alive && a.follow) {
                    let w = p + d * 12.5 + f * (k * 2.0 - 1.0);
                    a.pos = app.player.physics().raycast_static(w + Vec3::Y * 3.0, -Vec3::Y, 8.0).map_or(w, |h| h.point);
                    a.in_car = false;
                    k += 1.0;
                }
                log::info!("board145 QA {:.1}s car {id:?} at ({:.1},{:.1},{:.1}) score {:.0}, parked car {ok}, {k} homies 12.5 m off, speed {sp} for {secs} s", self.t, p.x, p.y, p.z, best.0);
                st = Some(Q { t0: self.t, last: -9.0, n: 0, seated: 0.0, out: 0.0, d, p0: p, f });
            }
            if let Some(q) = st.as_mut() {
                let t = self.t - q.t0;
                let id = app.drive.driving_id();
                let ex = env_f("STILWATER_BOARD145_QA_EXIT", 0.0);
                let roll = if q.out == 0.0 && t < secs { sp } else if q.out > 0.0 && t - q.out < 1.0 { ex } else if q.out > 0.0 { -1.0 } else { 0.0 };
                if roll >= 0.0 && let Some(id) = id && let Some(v) = app.player.physics_mut().vehicle_mut(id) { v.asleep = false; v.frozen = false; v.sim.velocity = Vec3::new(q.f.x * roll, v.sim.velocity.y, q.f.z * roll); v.sim.angular_velocity = Vec3::ZERO; }
                let cp = id.and_then(|id| app.player.physics().vehicle(id)).map_or(q.p0, |v| v.sim.position);
                q.p0 = cp;
                let pt = party(app);
                if pt.iter().all(|x| x.1) && t > 1.0 { q.seated += dt; } else { q.seated = 0.0; }
                let (cam, at) = if q.out == 0.0 && (pt.iter().any(|x| (x.2 - cp).with_y(0.0).length() > 4.5)) { (cp + q.d * 9.0 - q.f * 10.5 + Vec3::Y * 6.5, cp + q.d * 4.5) } else { (cp + q.d * 4.6 * env_f("STILWATER_BOARD145_QA_CAMSIDE", 1.0) /* life150: -1 = far side (rear door #241) */ - q.f * 2.6 + Vec3::Y * env_f("STILWATER_BOARD145_QA_CAMUP", 2.2) /* life151: higher camera over a wall */, cp + Vec3::Y * 0.2 - q.f * 0.3) };
                let look = at - cam;
                if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                if q.out == 0.0 && (q.seated > 1.5 || q.n >= 45) { q.out = t; app.drive.request_toggle(); log::info!("board145 QA {:.1}s {} -> F (exit at {ex} m/s)", self.t, if q.n >= 45 { "NOT all seated after 45 shots" } else { "all seated" }); }
                let done = q.out > 0.0 && t - q.out > 5.5;
                let every = if q.out > 0.0 { 0.2 } else { 0.4 };
                let mut s = None;
                if !done && t - q.last >= every {
                    q.last = t;
                    q.n += 1;
                    log::info!("board145 QA {:.1}s shot {} car ({:.1},{:.1}) {:?}", self.t, q.n, cp.x, cp.z, pt.iter().map(|x| format!("{} in_car {} {:.1} m ({:.1},{:.1},{:.1})", x.0, x.1, (x.2 - cp).with_y(0.0).length(), x.2.x, x.2.y, x.2.z)).collect::<Vec<_>>());
                    s = self.shot(&format!("b{:02}", q.n));
                }
                *Q145.lock().unwrap() = st;
                return (done, s);
            }
        }
        // veh156 BOARD156 QA (#240 #245 PROBE156, QA only, STILWATER_BOARD156_QA="cx cz hx hz"): the first time the player sits in a car with
        // party members: the car is put at (cx, cz) (rotation kept, stopped), every party member at (hx, hz) (1.2 m apart); camera 11 m over the
        // middle, a shot + party log every 0.3 s for 16 s (bot waits), then the run goes on.
        if let Ok(q156) = std::env::var("STILWATER_BOARD156_QA") && !q156.trim().is_empty() {
            let v: Vec<f32> = q156.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            static Q156: std::sync::Mutex<(f32, f32, u32)> = std::sync::Mutex::new((-1.0, -9.0, 0));
            let mut q = *Q156.lock().unwrap();
            if q.0 < 0.0 && v.len() >= 4 && self.t > 4.0 && let Some(id) = app.drive.driving_id() && app.mission.actors.list.iter().any(|a| a.alive && a.follow) {
                let c = Vec3::new(v[0], 0.0, v[1]);
                let top172 = v.get(4).map_or(Vec3::Y * 30.0, |y| Vec3::Y * (y + 2.0)); // play172 QA only: optional 5th value = ground y (rays start 2 m above it, not on roofs / piers)
                let gy = app.player.physics().raycast_static(c + top172, -Vec3::Y, 60.0).map_or(-4.0, |h| h.point.y);
                if let Some(car) = app.player.physics_mut().vehicle_mut(id) { car.sim.position = Vec3::new(c.x, gy + 0.9, c.z); car.sim.velocity = Vec3::ZERO; car.sim.angular_velocity = Vec3::ZERO; car.asleep = false; car.frozen = false; }
                crate::mission::actors::car128::qa_clear145();
                let mut k = 0.0;
                for a in app.mission.actors.list.iter_mut().filter(|a| a.alive && a.follow) {
                    let w = Vec3::new(v[2] + k * 1.2, 0.0, v[3]);
                    a.pos = app.player.physics().raycast_static(w + top172, -Vec3::Y, 60.0).map_or(Vec3::new(w.x, gy, w.z), |h| h.point); // play172: top172
                    a.in_car = false;
                    k += 1.0;
                }
                log::info!("board156 QA {:.1}s car {id:?} put at ({:.1},{:.1},{:.1}), {k} homies at ({:.1},{:.1})", self.t, c.x, gy, c.z, v[2], v[3]);
                q.0 = self.t;
            }
            if q.0 >= 0.0 && q.2 < 60 {
                let t = self.t - q.0;
                if t < 16.0 {
                    let mid = Vec3::new((v[0] + v[2]) * 0.5, app.player.position().y, (v[1] + v[3]) * 0.5);
                    let cam = mid + Vec3::new(0.0, 13.0, 6.0);
                    let look = mid - cam;
                    if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                    if t - q.1 >= 0.3 {
                        q.1 = t; q.2 += 1;
                        let pp = app.player.position();
                        let pt: Vec<String> = app.mission.actors.list.iter().filter(|a| a.alive && a.follow).map(|a| format!("{} in_car {} {:.1} m ({:.1},{:.1})", a.name, a.in_car, (a.pos - pp).with_y(0.0).length(), a.pos.x, a.pos.z)).collect();
                        log::info!("board156 QA t {t:.1} shot {} player ({:.1},{:.1}) {:?}", q.2, pp.x, pp.z, pt);
                        *Q156.lock().unwrap() = q;
                        return (false, self.shot(&format!("p{:02}", q.2)));
                    }
                    *Q156.lock().unwrap() = q;
                    return (false, None);
                } else {
                    q.2 = 99;
                    if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = None; }
                    log::info!("board156 QA done");
                }
            }
            *Q156.lock().unwrap() = q;
        }
        // life151 JACK151 QA (#272, STILWATER_JACK151_QA=1 with STILWATER_HIJACK44_QA=<s of active player>, bot only): from the first frame of the player's
        // car-jack pull for 7 s: camera 11 m up / 7 m back over the player, a shot every 0.3 s + a log line with every homie (in_car, distance).
        if env_f("STILWATER_JACK151_QA", 0.0) > 0.0 {
            static Q151: std::sync::Mutex<(f32, f32, u32)> = std::sync::Mutex::new((-1.0, -9.0, 0));
            let mut q = *Q151.lock().unwrap();
            if q.0 < 0.0 && crate::sr2_cars::jacking56() { q.0 = self.t; log::info!("jack151 QA {:.1}s jack started", self.t); }
            let secs156 = env_f("STILWATER_JACK151_QA_SECS", 7.0); // veh156 QA: longer look (#240 homie stuck at a prop)
            if q.0 >= 0.0 && q.2 < if secs156 > 7.0 { 80 } else { 30 } {
                let t = self.t - q.0;
                let pp = app.player.position();
                if t < secs156 {
                    let cam = pp + Vec3::new(0.0, 11.0, 7.0);
                    let look = pp - cam;
                    if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                    if t - q.1 >= 0.3 {
                        q.1 = t; q.2 += 1;
                        let pt: Vec<String> = app.mission.actors.list.iter().filter(|a| a.alive && a.follow).map(|a| format!("{} in_car {} {:.1} m ({:.1},{:.1})", a.name, a.in_car, (a.pos - pp).with_y(0.0).length(), a.pos.x, a.pos.z)).collect();
                        log::info!("jack151 QA t {t:.1} shot {} jacking {} player ({:.1},{:.1}) {:?}", q.2, crate::sr2_cars::jacking56(), pp.x, pp.z, pt);
                        *Q151.lock().unwrap() = q;
                        return (false, self.shot(&format!("k{:02}", q.2)));
                    }
                    *Q151.lock().unwrap() = q;
                    return (false, None); // the bot's own car logic waits while the jack QA runs
                } else {
                    q.2 = 99;
                    if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = None; }
                    log::info!("jack151 QA done");
                }
            }
            *Q151.lock().unwrap() = q;
        }
        // car131 NPC131 QA (STILWATER_NPC131_QA=<tail s>, bot only): while a script-seated NPC drives a mission car and <tail> s after he
        // left it: render camera 3.4 m off the car's driver side looking at the driver seat, a shot every STILWATER_NPC131_QA_EVERY s (max _MAX).
        let qa131 = env_f("STILWATER_NPC131_QA", 0.0);
        if qa131 > 0.0 {
            static Q131: std::sync::Mutex<(f32, u32)> = std::sync::Mutex::new((-99.0, 0));
            let st = crate::mission::actors::car128::NPC131_QA.lock().ok().and_then(|q| *q);
            let full131 = Q131.lock().is_ok_and(|q| q.1 >= env_f("STILWATER_NPC131_QA_MAX", 40.0) as u32);
            // QA only: STILWATER_NPC131_QA_EXIT=<s> -> <s> seconds after the first shot the script's vehicle_exit(<_QA_ACTOR>) (seats35 removal)
            let qx = env_f("STILWATER_NPC131_QA_EXIT", 0.0);
            if qx > 0.0 && let Ok(q) = Q131.lock() && q.1 > 0 {
                static X131: std::sync::Mutex<Option<f32>> = std::sync::Mutex::new(None);
                let mut x = X131.lock().unwrap();
                let t0 = *x.get_or_insert(self.t);
                if self.t - t0 >= qx && self.t - t0 < 1e6 {
                    let who = std::env::var("STILWATER_NPC131_QA_ACTOR").unwrap_or_default();
                    let ok = app.mission.script().is_some_and(|s| s.qa_unseat131(&who));
                    log::info!("npc131 QA {:.1}s vehicle_exit({who}) -> {ok}", self.t);
                    *x = Some(-2e6);
                }
            }
            // car131b KILL158 QA (STILWATER_KILL158_QA=<n>): after QA shot n one real combat shot ray (combat::qa_ray158 = ray_targets with the
            // physics world) from the QA camera at the _QA_ACTOR's chest in the seat; hit -> killed (Actors::on_hit), logged either way.
            let k158 = env_f("STILWATER_KILL158_QA", 0.0) as u32;
            if k158 > 0 && let Some((_, m, _, _)) = st && Q131.lock().is_ok_and(|q| q.1 == k158) {
                static K158: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                if !K158.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    let who = std::env::var("STILWATER_NPC131_QA_ACTOR").unwrap_or_default();
                    let cam = m.transform_point3(Vec3::new(3.4, 1.7, 1.2));
                    let views = app.mission.actors.targets();
                    let id = app.mission.actors.list.iter().find(|a| a.name.eq_ignore_ascii_case(&who)).map(|a| a.id);
                    match id.and_then(|id| views.iter().find(|v| v.id == id)) {
                        Some(v) => {
                            let aim = v.feet + Vec3::Y * (crate::mission::actors::car128::SEAT_DROP158 + 0.45);
                            let r = crate::combat::qa_ray158(app.player.physics(), &views, cam, aim - cam);
                            log::info!("kill158 QA {:.1}s shot ray at {who} (id {}) from {cam:.1}: {r:?} (target id, distance, world hit distance)", self.t, v.id);
                            if r.is_some_and(|x| x.0 == Some(v.id)) { let vid = v.id; app.mission.actors.on_hit(vid, true, cam); }
                        }
                        None => log::info!("kill158 QA {:.1}s: {who} is not a combat target (seated target list: {})", self.t, views.len()),
                    }
                }
            }
            // car137 JACK137 QA (#192, STILWATER_JACK137_QA=<n>, QA only): after QA shot n the player (out of his car) is put 2.3 m off the
            // seated NPC's driver door, facing it, and presses F like the user (request_toggle_user53: nearest car, never a spawn); the
            // bot holds still 10 s so the camera keeps the car and the pulled driver in view.
            let j137 = env_f("STILWATER_JACK137_QA", 0.0) as u32;
            static J137: std::sync::Mutex<Option<f32>> = std::sync::Mutex::new(None);
            if j137 > 0 && let Some((_, m, _, _)) = st && Q131.lock().is_ok_and(|q| q.1 == j137) && J137.lock().is_ok_and(|j| j.is_none()) {
                if app.player.in_vehicle() { app.drive.exit(&mut app.player); }
                let door = m.transform_point3(Vec3::new(2.3, 0.0, 0.0));
                let feet = app.player.physics().raycast_static(door + Vec3::Y * 2.0, -Vec3::Y, 6.0).map_or(door, |h| h.point);
                let to = m.w_axis.truncate() - feet;
                crate::mission::Mission::teleport(&mut app.player, &mut app.camera, feet + Vec3::Y * 0.6, to.x.atan2(to.z));
                app.drive.request_toggle_user53();
                log::info!("jack137 QA {:.1}s player at the driver door ({:.1},{:.1},{:.1}) -> F", self.t, feet.x, feet.y, feet.z);
                *J137.lock().unwrap() = Some(self.t);
            }
            let hold137 = J137.lock().ok().and_then(|j| *j).is_some_and(|t0| self.t - t0 < 10.0);
            if let Some((_, m, since, v)) = st && since <= qa131 && !full131 {
                let pl131 = std::env::var("STILWATER_NPC131_QA_ACTOR").is_ok_and(|w| w == "#player#"); // #154: passenger side, rear door in view
                let sx139 = env_f("STILWATER_NPC131_QA_SIDE", 1.0); /* car139 #157: -1 = the other side (models with the driver at -X) */
                let front139 = env_f("STILWATER_NPC131_QA_FRONT", 0.0) > 0.0; /* car139 #157: through the windscreen like USER shot 04 */
                let cam = m.transform_point3(if pl131 { Vec3::new(-4.2 * sx139, 2.0, -2.0) /* bugs143: + _QA_SIDE */ } else if front139 { Vec3::new(1.1 * sx139, 1.45, 3.4) } else { Vec3::new(3.4 * sx139, 1.7, 1.2) });
                let look = m.transform_point3(if pl131 { Vec3::new(-0.5 * sx139, 0.7, -0.3) } else if front139 { Vec3::new(0.3 * sx139, 0.9, -0.4) } else { Vec3::new(0.3 * sx139, 0.7, -0.2) }) - cam;
                if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                let mut q = Q131.lock().unwrap();
                let every = if v > 1.0 || since > 0.0 || pl131 || hold137 /* car137 */ { env_f("STILWATER_NPC131_QA_EVERY", 0.5) } else { 6.0 }; // parked + seated: a shot per 6 s
                if self.t - q.0 >= every {
                    q.0 = self.t;
                    q.1 += 1;
                    let n = q.1;
                    drop(q);
                    log::info!("npc131 QA {:.1}s shot {n} (driver left {since:.1} s ago, car {v:.1} m/s)", self.t);
                    return (false, self.shot(&format!("npc{n:02}")));
                }
            } else if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() && Q131.lock().is_ok_and(|q| q.1 > 0) { *c = None; }
            // bugs143 QA (#229 / #224): STILWATER_NPC131_QA_HOLD=<s>: the bot stands still for <s> s after the first QA shot (no teleport while a homie boards)
            let h143 = env_f("STILWATER_NPC131_QA_HOLD", 0.0);
            if h143 > 0.0 && Q131.lock().is_ok_and(|q| q.1 > 0) {
                static H143: std::sync::Mutex<Option<f32>> = std::sync::Mutex::new(None);
                if let Ok(mut h) = H143.lock() && self.t - *h.get_or_insert(self.t) < h143 { return (false, cap); }
            }
            if hold137 { return (false, cap); } // car137 JACK137 QA: no bot moves while the jack plays
        }
        // car137 CARHIT137 QA (#187, STILWATER_CARHIT137_QA=<speed m/s>, QA only): in the car after 22 s, nearest hostile on-foot mission actor
        // 15..80 m: the car is put 14 m from him facing him at that speed (coasting), side camera 9 m off the path, a shot every 0.2 s for
        // 3 s, car speed logged each shot. The bot does nothing else meanwhile.
        let c137 = env_f("STILWATER_CARHIT137_QA", 0.0);
        if c137 > 0.0 {
            static C137: std::sync::Mutex<(f32, f32, u32)> = std::sync::Mutex::new((-1.0, -99.0, 0)); // (start t, last shot, shots)
            let mut c = *C137.lock().unwrap();
            let cops140 = std::env::var("STILWATER_CARHIT140_QA_COPS").is_ok_and(|v| v.trim() == "1"); /* car140 QA: target a foot cop (#201a) */
            if cops140 && c.0 < 0.0 && self.t > env_f("STILWATER_CARHIT140_QA_T", 22.0) - 0.7 && app.player.in_vehicle() { /* car140 QA: put one foot cop 16 m away along a clear 32 m line once */
                static SP140: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                if !SP140.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    let me = app.player.position();
                    let f = app.drive.driving_id().and_then(|id| app.player.physics().vehicle(id).map(|v| { let f = v.sim.forward(); Vec3::new(f.x, 0.0, f.z).normalize_or(Vec3::Z) })).unwrap_or(Vec3::Z);
                    let ph = app.player.physics();
                    let f = (0..16).map(|k| glam::Quat::from_rotation_y(k as f32 * std::f32::consts::TAU / 16.0) * f).find(|d| [0.6f32, 1.3].iter().all(|h| ph.raycast_static(me + Vec3::Y * *h, *d, 36.0).is_none())).unwrap_or(f);
                    let p = me + f * 18.0;
                    let y = app.player.physics().raycast_static(p + Vec3::Y * 4.0, -Vec3::Y, 10.0).map_or(me.y, |h| h.point.y);
                    app.police.qa_cop140(Vec3::new(p.x, y, p.z), 0.0);
                }
            }
            if c.0 < 0.0 && self.t > env_f("STILWATER_CARHIT140_QA_T", 22.0) && app.player.in_vehicle() && let Some(id) = app.drive.driving_id() {
                let me = app.player.position();
                let tgt = (if cops140 { &app.police.actors.list } else { &app.mission.actors.list }).iter().filter(|a| a.alive && !a.follow && !a.in_car && !a.friendly36 && a.seat40.is_none()
                    && (a.pos - me).length() > 15.0 && (a.pos - me).length() < 80.0).min_by(|x, y| (x.pos - me).length().total_cmp(&(y.pos - me).length())).map(|a| (a.name.clone(), a.pos));
                /* car139: 13553 the QA car hit a wall 2 m behind the actor -> approach from the first of 16 directions whose run (14 m in + 12 m on) is clear */
                let clear139 = |ap: Vec3, d: Vec3| { let ph = app.player.physics(); [0.6f32, 1.3].iter().all(|h| { let o = ap + d * 14.0 + Vec3::Y * *h; ph.raycast_static(o, -d, 26.0).is_none() }) };
                let pick139 = tgt.as_ref().and_then(|(_, ap)| { let d0 = Vec3::new(me.x - ap.x, 0.0, me.z - ap.z).normalize_or(Vec3::X);
                    (0..16).map(|k| glam::Quat::from_rotation_y(k as f32 * std::f32::consts::TAU / 16.0) * d0).find(|d| clear139(*ap, *d)) });
                if let Some((n, ap)) = tgt {
                    let dir = pick139.unwrap_or(Vec3::new(me.x - ap.x, 0.0, me.z - ap.z).normalize_or(Vec3::X));
                    log::info!("carhit139 QA: approach dir {:.2?} clear {}", dir, pick139.is_some());
                    let spot = ap + dir * 14.0;
                    let floor = app.player.physics().raycast_static(spot + Vec3::Y * 2.5, -Vec3::Y, 8.0).map_or(spot.y, |h| h.point.y);
                    if let Some(v) = app.player.physics_mut().vehicle_mut(id) {
                        let f0 = v.sim.forward();
                        let f0 = Vec3::new(f0.x, 0.0, f0.z).normalize_or(Vec3::Z);
                        v.sim.rotation = (glam::Quat::from_rotation_arc(f0, -dir) * v.sim.rotation).normalize();
                        v.sim.position = Vec3::new(spot.x, floor + 1.2, spot.z);
                        v.sim.velocity = -dir * c137;
                        v.sim.angular_velocity = Vec3::ZERO;
                        v.asleep = false; v.frozen = false; // car138: 13502 car stayed asleep (speed const 11.00, never moved)
                    }
                    let side = Vec3::new(dir.z, 0.0, -dir.x);
                    let mid = ap + dir * if env_f("STILWATER_CARHIT141_QA_CAM", 11.0) < 10.0 { -2.0 } else { 3.0 }; /* car139: was 6 m (body now thrown past the actor); car141 close cam: 2 m past him */
                    /* car138: higher / further, and the side whose view line is clear (13502/13550 view blocked by a pole / trailer) */
                    let clear = |s: Vec3| { let c = mid + s * 11.0 + Vec3::Y * 4.0; let o = mid + Vec3::Y * 1.0; app.player.physics().raycast_static(o, c - o, (c - o).length()).is_none() };
                    let side = if clear(side) || !clear(-side) { side } else { -side };
                    let cd141 = env_f("STILWATER_CARHIT141_QA_CAM", 11.0); /* car141 QA: closer side camera */
                    let cam = mid + side * cd141 + Vec3::Y * (cd141 * 0.36).max(1.6);
                    let look = (mid + Vec3::Y * 0.8) - cam;
                    if let Ok(mut q) = crate::mission::actors::VQA_CAM124.lock() { *q = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                    log::info!("carhit137 QA {:.1}s car at 14 m from {n} ({:.1},{:.1},{:.1}) at {c137:.1} m/s", self.t, ap.x, ap.y, ap.z);
                    c.0 = self.t;
                }
            }
            /* car141 QA STILWATER_CARHIT141_QA_HOME=1: the coasting car is steered at the target every frame until 1.6 m from him
               (13701: the cop side-stepped the straight run) */
            if c.0 >= 0.0 && self.t - c.0 < 2.5 && std::env::var("STILWATER_CARHIT141_QA_HOME").is_ok_and(|v| v.trim() == "1") && let Some(id) = app.drive.driving_id() {
                let list = if cops140 { &app.police.actors.list } else { &app.mission.actors.list };
                if let Some(ap) = list.iter().find(|a| a.name == "cop140qa" || (!cops140 && a.alive && !a.follow)).map(|a| a.pos) && let Some(v) = app.player.physics_mut().vehicle_mut(id) {
                    let d = Vec3::new(ap.x - v.sim.position.x, 0.0, ap.z - v.sim.position.z);
                    static HIT141: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                    if d.length() < 1.6 { HIT141.store(true, std::sync::atomic::Ordering::Relaxed); }
                    if !HIT141.load(std::sync::atomic::Ordering::Relaxed) && d.length() > 0.5 {
                        let dir = d.normalize();
                        let sp = Vec3::new(v.sim.velocity.x, 0.0, v.sim.velocity.z).length();
                        let f0 = v.sim.forward(); let f0 = Vec3::new(f0.x, 0.0, f0.z).normalize_or(Vec3::Z);
                        v.sim.rotation = (glam::Quat::from_rotation_arc(f0, dir) * v.sim.rotation).normalize();
                        v.sim.velocity = Vec3::new(dir.x * sp, v.sim.velocity.y, dir.z * sp);
                        v.sim.angular_velocity = Vec3::ZERO;
                    }
                }
            }
            if c.0 >= 0.0 && self.t - c.0 < 4.0 { /* car139: 3 -> 4 s */
                if self.t - c.1 >= 0.2 {
                    c.1 = self.t;
                    c.2 += 1;
                    *C137.lock().unwrap() = c;
                    let sp = app.drive.driving_id().and_then(|id| app.player.physics().vehicle(id).map(|v| v.sim.velocity.length())).unwrap_or(-1.0);
                    log::info!("carhit137 QA {:.1}s shot {} car speed {sp:.2} m/s", self.t, c.2);
                    return (false, self.shot(&format!("hit{:02}", c.2)));
                }
                *C137.lock().unwrap() = c;
                return (false, cap);
            }
            if c.0 >= 0.0 && self.t - c.0 >= 4.0 && self.t - c.0 < 4.5 && let Ok(mut q) = crate::mission::actors::VQA_CAM124.lock() { *q = None; }
            /* car141b QA STILWATER_CORPSE141_QA=<speed>: 7 s after the hit the killed target's corpse (at rest) is driven over again: car put
               12 m from it facing it at <speed>, steered at it until 1.2 m, a shot ('cp') every 0.2 s for 3.4 s + the corpse pelvis logged. */
            let cq = env_f("STILWATER_CORPSE141_QA", 0.0);
            if cq > 0.0 && c.0 >= 0.0 && self.t - c.0 >= 4.0 && self.t - c.0 < 7.0 { *C137.lock().unwrap() = c; return (false, cap); } // car141b QA: bot holds still until the re-run
            /* car141b QA STILWATER_CORPSE141_QA_TRAFFIC=1 (with CORPSE141_QA=<speed>): an AI TRAFFIC car (nearest to the corpse, < 90 m) is put
               14 m from the corpse and moved at it at <speed> (position written every frame, QA only) instead of the player's car (#201 traffic). */
            if cq > 0.0 && std::env::var("STILWATER_CORPSE141_QA_TRAFFIC").is_ok_and(|v| v.trim() == "1") && c.0 >= 0.0 && self.t - c.0 >= 7.0 && self.t - c.0 < 10.4 {
                static TQ: std::sync::Mutex<(Option<u32>, f32, u32, Vec3)> = std::sync::Mutex::new((None, -99.0, 0, Vec3::ZERO)); // (car id, last shot, shots, dir)
                let mut k = TQ.lock().unwrap().clone();
                let list = if cops140 { &app.police.actors.list } else { &app.mission.actors.list };
                if let Some((ap, alive)) = list.iter().find(|a| a.name == "cop140qa" || (!cops140 && !a.alive)).map(|a| (a.pos, a.alive)) {
                    if k.0.is_none() {
                        let me = app.player.position();
                        let d0 = Vec3::new(me.x - ap.x, 0.0, me.z - ap.z).normalize_or(Vec3::X);
                        let clear = |d: Vec3| { let ph = app.player.physics(); [0.6f32, 1.3].iter().all(|h| ph.raycast_static(ap + d * 14.0 + Vec3::Y * *h, -d, 18.0).is_none()) };
                        let dir = (1..16).map(|i| glam::Quat::from_rotation_y(i as f32 * std::f32::consts::TAU / 16.0) * d0).find(|d| clear(*d)).unwrap_or(-d0);
                        let floor = { let sp = ap + dir * 14.0; app.player.physics().raycast_static(sp + Vec3::Y * 2.5, -Vec3::Y, 8.0).map_or(sp.y, |h| h.point.y) };
                        if let Some(tc) = app.traffic.director.cars.iter_mut().filter(|t| !t.hijacked && (t.sim.position - ap).length() < 90.0).min_by(|a, b| (a.sim.position - ap).length().total_cmp(&(b.sim.position - ap).length())) {
                            let f0 = tc.sim.forward(); let f0 = Vec3::new(f0.x, 0.0, f0.z).normalize_or(Vec3::Z);
                            tc.sim.rotation = (glam::Quat::from_rotation_arc(f0, -dir) * tc.sim.rotation).normalize();
                            tc.sim.position = Vec3::new(ap.x + dir.x * 14.0, floor + (tc.sim.position.y - floor).clamp(0.3, 1.2), ap.z + dir.z * 14.0);
                            k.0 = Some(tc.id); k.3 = -dir;
                            log::info!("corpse141 QA TRAFFIC {:.1}s: car {} {} put 14 m from cop140qa (alive {alive}) corpse at ({:.1},{:.1},{:.1}) at {cq:.1} m/s", self.t, tc.id, tc.resource, ap.x, ap.y, ap.z);
                        }
                        let side = Vec3::new(dir.z, 0.0, -dir.x);
                        let cam = ap + side * 7.0 + Vec3::Y * 2.6;
                        let look = (ap + Vec3::Y * 0.4) - cam;
                        if let Ok(mut q) = crate::mission::actors::VQA_CAM124.lock() { *q = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                    }
                    if let Some(tid) = k.0 && let Some(tc) = app.traffic.director.cars.iter_mut().find(|t| t.id == tid) {
                        if self.t - c.0 < 9.6 { tc.sim.position += k.3 * cq * dt; tc.sim.velocity = k.3 * cq; tc.sim.angular_velocity = Vec3::ZERO; }
                        if self.t - k.1 >= 0.2 {
                            k.1 = self.t; k.2 += 1;
                            log::info!("corpse141 QA TRAFFIC {:.1}s shot {} corpse pelvis ({:.2},{:.2},{:.2}) traffic car ({:.2},{:.2},{:.2}) speed {:.2}", self.t, k.2, ap.x, ap.y, ap.z, tc.sim.position.x, tc.sim.position.y, tc.sim.position.z, tc.sim.velocity.length());
                            *TQ.lock().unwrap() = k.clone();
                            *C137.lock().unwrap() = c;
                            return (false, self.shot(&format!("tq{:02}", k.2)));
                        }
                    }
                }
                *TQ.lock().unwrap() = k;
                *C137.lock().unwrap() = c;
                return (false, cap);
            }
            if cq > 0.0 && c.0 >= 0.0 && self.t - c.0 >= 7.0 && self.t - c.0 < 10.4 && let Some(id) = app.drive.driving_id() {
                static CP: std::sync::Mutex<(bool, f32, u32, bool)> = std::sync::Mutex::new((false, -99.0, 0, false)); // (placed, last shot, shots, reached)
                let mut k = *CP.lock().unwrap();
                let list = if cops140 { &app.police.actors.list } else { &app.mission.actors.list };
                let tgt = list.iter().find(|a| a.name == "cop140qa" || (!cops140 && !a.alive)).map(|a| (a.pos, a.alive, a.name.clone()));
                if let Some((ap, alive, name)) = tgt {
                    if !k.0 {
                        k.0 = true;
                        let me = app.player.position();
                        let d0 = Vec3::new(me.x - ap.x, 0.0, me.z - ap.z).normalize_or(Vec3::X);
                        let clear = |d: Vec3| { let ph = app.player.physics(); [0.6f32, 1.3].iter().all(|h| ph.raycast_static(ap + d * 12.0 + Vec3::Y * *h, -d, 16.0).is_none()) };
                        let dir = (0..16).map(|i| glam::Quat::from_rotation_y(i as f32 * std::f32::consts::TAU / 16.0) * d0).find(|d| clear(*d)).unwrap_or(d0);
                        let spot = ap + dir * 12.0;
                        let floor = app.player.physics().raycast_static(spot + Vec3::Y * 2.5, -Vec3::Y, 8.0).map_or(spot.y, |h| h.point.y);
                        if let Some(v) = app.player.physics_mut().vehicle_mut(id) {
                            let f0 = v.sim.forward(); let f0 = Vec3::new(f0.x, 0.0, f0.z).normalize_or(Vec3::Z);
                            v.sim.rotation = (glam::Quat::from_rotation_arc(f0, -dir) * v.sim.rotation).normalize();
                            v.sim.position = Vec3::new(spot.x, floor + 1.2, spot.z);
                            v.sim.velocity = -dir * cq; v.sim.angular_velocity = Vec3::ZERO; v.asleep = false; v.frozen = false;
                        }
                        let side = Vec3::new(dir.z, 0.0, -dir.x);
                        let cam = ap + side * 7.0 + Vec3::Y * 2.6;
                        let look = (ap + Vec3::Y * 0.4) - cam;
                        if let Ok(mut q) = crate::mission::actors::VQA_CAM124.lock() { *q = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                        log::info!("corpse141 QA {:.1}s: {name} (alive {alive}) corpse at ({:.1},{:.1},{:.1}); car 12 m away at {cq:.1} m/s", self.t, ap.x, ap.y, ap.z);
                    }
                    if let Some(v) = app.player.physics_mut().vehicle_mut(id) {
                        let d = Vec3::new(ap.x - v.sim.position.x, 0.0, ap.z - v.sim.position.z);
                        if d.length() < 1.2 { k.3 = true; }
                        if !k.3 && d.length() > 0.5 {
                            let dir = d.normalize();
                            let sp = Vec3::new(v.sim.velocity.x, 0.0, v.sim.velocity.z).length().max(cq * 0.5);
                            let f0 = v.sim.forward(); let f0 = Vec3::new(f0.x, 0.0, f0.z).normalize_or(Vec3::Z);
                            v.sim.rotation = (glam::Quat::from_rotation_arc(f0, dir) * v.sim.rotation).normalize();
                            v.sim.velocity = Vec3::new(dir.x * sp, v.sim.velocity.y, dir.z * sp); v.sim.angular_velocity = Vec3::ZERO;
                        }
                    }
                    if self.t - k.1 >= 0.2 {
                        k.1 = self.t; k.2 += 1;
                        let cp = app.drive.driving_id().and_then(|id| app.player.physics().vehicle(id).map(|v| (v.sim.position, v.sim.velocity.length())));
                        log::info!("corpse141 QA {:.1}s shot {} corpse pelvis ({:.2},{:.2},{:.2}) car {:?}", self.t, k.2, ap.x, ap.y, ap.z, cp.map(|(p, s)| (format!("{:.2},{:.2},{:.2}", p.x, p.y, p.z), (s * 100.0).round() / 100.0)));
                        *CP.lock().unwrap() = k;
                        *C137.lock().unwrap() = c;
                        return (false, self.shot(&format!("cp{:02}", k.2)));
                    }
                }
                *CP.lock().unwrap() = k;
                *C137.lock().unwrap() = c;
                return (false, cap);
            }
            if cq > 0.0 && c.0 >= 0.0 && self.t - c.0 >= 10.4 && self.t - c.0 < 11.0 && let Ok(mut q) = crate::mission::actors::VQA_CAM124.lock() { *q = None; }
            *C137.lock().unwrap() = c;
        }
        // car138 SOLID138 QA (#180, STILWATER_SOLID138_QA=1, QA only): after 12 s with the player on foot, the nearest ambient walker is put
        // INSIDE the nearest other physics car (parked / mission car) 6..60 m away, at its hood (centre + 1.2 m forward); side camera 7 m off,
        // a shot every 0.25 s for 3 s. SOLID138 on = pushed out at once; off = stands in the car. The bot does nothing else meanwhile.
        if std::env::var("STILWATER_SOLID138_QA").is_ok_and(|v| v.trim() == "1") {
            static S138: std::sync::Mutex<(f32, f32, u32)> = std::sync::Mutex::new((-1.0, -99.0, 0)); // (start t, last shot, shots)
            let mut c = *S138.lock().unwrap();
            if c.0 < 0.0 && self.t > 12.0 && !app.player.in_vehicle() {
                let me = app.player.position();
                let car = { let ph = app.player.physics(); ph.vehicle_ids().filter_map(|id| ph.vehicle(id).map(|v| (v.sim.position, v.sim.rotation)))
                    .filter(|(p, _)| (*p - me).length() > 6.0 && (*p - me).length() < 60.0).min_by(|a, b| (a.0 - me).length().total_cmp(&(b.0 - me).length())) };
                if let Some((cp, cr)) = car {
                    let f = cr * Vec3::Z; let f = Vec3::new(f.x, 0.0, f.z).normalize_or(Vec3::Z);
                    let spot = cp + f * 1.2;
                    let floor = app.player.physics().raycast_static(spot + Vec3::Y * 3.0, -Vec3::Y, 8.0).map_or(spot.y - 0.6, |h| h.point.y);
                    let feet = Vec3::new(spot.x, floor, spot.z);
                    let id = app.peds.qa_place138(feet);
                    let side = Vec3::new(f.z, 0.0, -f.x);
                    let cam = cp + side * 7.0 + f * 1.0 + Vec3::Y * 2.5;
                    let look = (cp + Vec3::Y * 0.8) - cam;
                    if let Ok(mut q) = crate::mission::actors::VQA_CAM124.lock() { *q = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                    log::info!("solid138 QA {:.1}s ped {id:?} put into the car at ({:.1},{:.1},{:.1})", self.t, feet.x, feet.y, feet.z);
                    c.0 = self.t;
                }
            }
            if c.0 >= 0.0 && self.t - c.0 < 3.0 {
                if self.t - c.1 >= 0.25 {
                    c.1 = self.t; c.2 += 1;
                    *S138.lock().unwrap() = c;
                    return (false, self.shot(&format!("solid{:02}", c.2)));
                }
                *S138.lock().unwrap() = c;
                return (false, cap);
            }
            if c.0 >= 0.0 && self.t - c.0 >= 3.0 && self.t - c.0 < 3.5 && let Ok(mut q) = crate::mission::actors::VQA_CAM124.lock() { *q = None; }
            *S138.lock().unwrap() = c;
        }
        // car137 BAIL137 QA (#191, STILWATER_BAIL137_QA=<speed m/s>, QA only): once the player sits in a car with every party member seated
        // (in_car) for 4 s: the car is given that forward speed and F is pressed (= the user's moving exit: car32 dive / fast exit). A fixed
        // camera 12 m ahead / 7 m aside of the car shoots every 0.25 s for 5 s; the bot does nothing else from the moment the car is entered.
        let b137 = env_f("STILWATER_BAIL137_QA", 0.0);
        if b137 > 0.0 {
            static B137: std::sync::Mutex<(f32, f32, f32, u32)> = std::sync::Mutex::new((-1.0, -1.0, -99.0, 0)); // (seated since, bail t, last shot, shots)
            let mut b = *B137.lock().unwrap();
            let party: Vec<bool> = app.mission.actors.list.iter().filter(|a| a.alive && a.follow).map(|a| a.in_car).collect();
            if b.1 < 0.0 && app.player.in_vehicle() {
                if !party.is_empty() && party.iter().all(|x| *x) { if b.0 < 0.0 { b.0 = self.t; } } else { b.0 = -1.0; }
                // car138: turn the car to the clearest of 16 headings first (13502: parked facing the church fence -> never moved).
                let best = if b.0 >= 0.0 && self.t - b.0 >= 4.0 && let Some(id) = app.drive.driving_id() && let Some(v) = app.player.physics().vehicle(id) {
                    let o = v.sim.position + Vec3::Y * 0.4;
                    (0..16).map(|i| { let a = i as f32 * std::f32::consts::TAU / 16.0; let d = Vec3::new(a.sin(), 0.0, a.cos());
                        let free = [-1.2f32, 0.0, 1.2].iter().map(|&s| { let q = o + Vec3::new(d.z, 0.0, -d.x) * s;
                            app.player.physics().raycast_static(q, d, 60.0).map_or(60.0, |h| (h.point - q).length()) }).fold(60.0f32, f32::min);
                        (d, free) }).max_by(|x, y| {
                            // eject188 QA (STILWATER_EJECT188_QA=1): toward a wall about 8 m away instead
                            let k = |f: f32| if std::env::var("STILWATER_EJECT188_QA").is_ok_and(|v| v.trim() == "1") { -(f - 8.0).abs() } else { f };
                            k(x.1).total_cmp(&k(y.1))
                        })
                } else { None };
                if b.0 >= 0.0 && self.t - b.0 >= 4.0 && let Some(id) = app.drive.driving_id() && let Some(v) = app.player.physics_mut().vehicle_mut(id) {
                    let f = v.sim.forward();
                    let f0 = Vec3::new(f.x, 0.0, f.z).normalize_or(Vec3::Z);
                    if let Some((d, free)) = best { v.sim.rotation = (glam::Quat::from_rotation_arc(f0, d) * v.sim.rotation).normalize(); log::info!("bail137 QA heading ({:.2},{:.2}) free {free:.0} m", d.x, d.z); }
                    let f = best.map_or(f0, |x| x.0);
                    v.sim.velocity = f * b137;
                    v.sim.angular_velocity = Vec3::ZERO;
                    v.asleep = false; v.frozen = false; // car138: 13502 car stayed asleep
                    let p = v.sim.position;
                    let side = Vec3::new(f.z, 0.0, -f.x);
                    let q171: Vec<f32> = std::env::var("STILWATER_BAIL137_QA_CAM").unwrap_or_default().split(',').filter_map(|x| x.trim().parse().ok()).collect(); // fix171 QA: ahead,side,up
                    let (ca, cs, cu) = if q171.len() == 3 { (q171[0], q171[1], q171[2]) } else { (22.0, 9.0, 3.5) };
                    let cam = p + f * ca + side * cs + Vec3::Y * cu; /* car138: further ahead (car now really rolls ~50 m in 5 s) */
                    let look = (p + f * 10.0 + Vec3::Y * 0.8) - cam;
                    if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                    app.drive.request_toggle();
                    b.1 = self.t;
                    log::info!("bail137 QA {:.1}s car {:?} at ({:.1},{:.1},{:.1}) given {b137:.1} m/s, F pressed (party {:?})", self.t, id, p.x, p.y, p.z, party);
                }
            }
            let hold = app.player.in_vehicle() || (b.1 >= 0.0 && self.t - b.1 < 5.0);
            if b.1 >= 0.0 && self.t - b.1 < 5.0 && self.t - b.2 >= 0.25 {
                b.2 = self.t;
                b.3 += 1;
                *B137.lock().unwrap() = b;
                let party: Vec<String> = app.mission.actors.list.iter().filter(|a| a.follow).map(|a| format!("{} in_car {} ({:.1},{:.1},{:.1})", a.name, a.in_car, a.pos.x, a.pos.y, a.pos.z)).collect();
                log::info!("bail137 QA {:.1}s shot {} player in car {} at {:.1?} party {:?}", self.t, b.3, app.player.in_vehicle(), app.player.position(), party);
                return (false, self.shot(&format!("bail{:02}", b.3)));
            }
            if b.1 >= 0.0 && self.t - b.1 >= 5.0 && let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = None; }
            *B137.lock().unwrap() = b;
            if hold && b.1 < 0.0 && app.player.in_vehicle() { return (false, cap); }
            if b.1 >= 0.0 && self.t - b.1 < 5.0 { return (false, cap); }
        }
        // play137 MOVEFIRE137 QA (#189, QA only): STILWATER_MOVEFIRE137_QA=1 (tss02): once a party member is within 10 m and an aware foe
        // within 22 m (docks fight), the player WALKS (Alt) forward 0-4 s, right 4-8, back 8-12, left 12-16, then RUNS forward 16-19
        // (camera held on the start foe direction, player does not fire), side camera on the party, a shot every 0.5 s.
        if std::env::var("STILWATER_MOVEFIRE137_QA").is_ok_and(|v| v.trim() == "1") && name == "tss02" && !self.mf137.1 {
            use winit::keyboard::KeyCode as K;
            let me = app.player.position();
            let foe = app.mission.actors.list.iter().filter(|a| a.alive && a.aware && !a.follow && !a.ally124 && !a.in_car).map(|a| a.pos)
                .min_by(|p, q| (*p - me).length().total_cmp(&(*q - me).length()));
            let fols: Vec<Vec3> = app.mission.actors.list.iter().filter(|a| a.alive && a.follow && !a.in_car && std::env::var("STILWATER_MOVEFIRE137_QA_WHO").map_or(true, |w| a.name.to_ascii_lowercase().contains(w.trim()))).map(|a| a.pos).collect();
            let ready = !app.player.in_vehicle() && foe.is_some_and(|f| (f - me).length() < 22.0) && fols.iter().any(|f| (*f - me).length() < 10.0);
            if self.mf137.0.is_some() || ready {
                let now = self.t;
                let first = self.mf137.0.is_none();
                let t0 = *self.mf137.0.get_or_insert(now);
                let e = now - t0;
                if first {
                    let d = foe.map_or(Vec3::Z, |f| Vec3::new(f.x - me.x, 0.0, f.z - me.z)).normalize_or(Vec3::Z);
                    self.mf137.3 = d;
                    self.mf137.2 = -1.0;
                    log::info!("movefire137 QA start: player ({:.1},{:.1},{:.1}), foe dir ({:.2},{:.2}), followers {}", me.x, me.y, me.z, d.x, d.z, fols.len());
                }
                let d = self.mf137.3;
                app.camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees().rem_euclid(360.0);
                app.camera.pitch_deg = -5.0;
                for k in [K::KeyW, K::KeyA, K::KeyS, K::KeyD, K::AltLeft, K::ShiftLeft] { app.keys.remove(&k); }
                let ks: &[K] = match e { e if e < 4.0 => &[K::KeyW, K::AltLeft], e if e < 8.0 => &[K::KeyD, K::AltLeft], e if e < 12.0 => &[K::KeyS, K::AltLeft], e if e < 16.0 => &[K::KeyA, K::AltLeft], e if e < 19.0 => &[K::KeyW], _ => &[] };
                // play173 QA (#189): STILWATER_MOVEFIRE137_QA_DIAG=1 - RUN diagonally forward-right 0-6 s, forward 6-10, forward-left 10-16, then stop
                let ks: &[K] = if std::env::var("STILWATER_MOVEFIRE137_QA_DIAG").is_ok_and(|v| v.trim() == "1") { match e { e if e < 6.0 => &[K::KeyW, K::KeyD], e if e < 10.0 => &[K::KeyW], e if e < 16.0 => &[K::KeyW, K::KeyA], _ => &[] } } else { ks };
                for k in ks { app.keys.insert(*k); }
                let fo = fols.iter().copied().min_by(|p, q| (*p - me).length().total_cmp(&(*q - me).length())).unwrap_or(me);
                let side = Vec3::new(-d.z, 0.0, d.x);
                /* play138: STILWATER_MOVEFIRE137_QA_SIDE=-1 puts the camera on the other side (sun behind the camera), _DIST = metres (default 4) */
                let qs138 = std::env::var("STILWATER_MOVEFIRE137_QA_SIDE").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(1.0);
                let qd138 = std::env::var("STILWATER_MOVEFIRE137_QA_DIST").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(4.0);
                let cam = fo + side * (4.0 * qs138.signum()) * (qd138 / 4.0) - d * 1.0 + Vec3::Y * 1.6; /* beside the nearest party member, side-on to the foe line */
                let look = fo + Vec3::Y * 1.0 - cam;
                if let Ok(mut cc) = crate::mission::actors::VQA_CAM124.lock() { *cc = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                if e >= 20.0 {
                    self.mf137.1 = true;
                    for k in [K::KeyW, K::KeyA, K::KeyS, K::KeyD, K::AltLeft] { app.keys.remove(&k); }
                    if let Ok(mut cc) = crate::mission::actors::VQA_CAM124.lock() { *cc = None; }
                    log::info!("movefire137 QA done");
                    return (false, cap);
                }
                if e - self.mf137.2 >= 0.25 {
                    self.mf137.2 = e;
                    let ph = if e < 4.0 { "wfwd" } else if e < 8.0 { "wrgt" } else if e < 12.0 { "wbck" } else if e < 16.0 { "wlft" } else { "run" };
                    log::info!("movefire137 QA {e:.1}s {ph}: player ({:.1},{:.1},{:.1}) speed {:.2}", me.x, me.y, me.z, app.player.horizontal_speed());
                    return (false, self.shot(&format!("mf{:02}_{ph}", (e / 0.25) as i32)));
                }
                return (false, cap);
            }
        }
        // play140 #199 QA (STILWATER_BEAT140_QA=1, bot only): tss01 wave 2 (2 kill-marked thugs): stand 2 m off the nearest, face it,
        // real LMB every 0.4 s for 14 s (the player fights back like a USER), side camera, a shot every 0.5 s, log health / landed
        // punches / hits taken each second; logs the weapon inventory (STRIP140) and tries weapon slot 1. Then the normal bot goes on.
        if crate::beat140::qa_on() && name == "tss01" && let Some(view) = view.as_ref() && view.npc_markers.len() >= 2 && !crate::beat140::QA.with(|q| q.get().done) {
            let mut q = crate::beat140::QA.with(|q| q.get());
            let me = app.player.position();
            let tgt = view.npc_markers.iter().filter_map(|(n, _)| app.mission.actors.list.iter().find(|a| a.alive && a.name.eq_ignore_ascii_case(n)).map(|a| (a.name.clone(), a.pos)))
                .min_by(|a, b| (a.1 - me).length().total_cmp(&(b.1 - me).length()));
            if let Some((tn, tp)) = tgt {
                let first = q.t0.is_none();
                let t0 = *q.t0.get_or_insert(self.t);
                let e = self.t - t0;
                if first {
                    q.landed0 = app.combat.melee.landed;
                    q.hits0 = app.mission.actors.punch_hits;
                    let away = Vec3::new(me.x - tp.x, 0.0, me.z - tp.z).try_normalize().unwrap_or(Vec3::X);
                    self.teleport(app, tp + away * 2.0, &format!("beat140 QA: 2 m from {tn}"));
                    let inv: Vec<String> = app.combat.ctl.inventory.listing().into_iter().map(|w| w.1).collect();
                    let sel = app.combat.ctl.inventory.select(1);
                    log::info!("beat140 QA start: wave-2 thugs {:?}, player weapons {inv:?}, select slot 1 -> {sel} (selected {:?})", view.npc_markers.iter().map(|m| m.0.clone()).collect::<Vec<_>>(), app.combat.ctl.inventory.selected);
                }
                let me = app.player.position();
                let d = Vec3::new(tp.x - me.x, 0.0, tp.z - me.z);
                if d.length() > 1e-3 {
                    let yaw = (-d.x).atan2(-d.z).to_degrees();
                    app.camera.yaw_deg = yaw.rem_euclid(360.0);
                    app.player.set_facing(yaw.to_radians());
                    let mid = (me + tp) * 0.5;
                    let side = Vec3::new(-d.z, 0.0, d.x).normalize();
                    let cam = mid + side * 5.0 + Vec3::Y * 1.9;
                    let look = mid + Vec3::Y * 1.0 - cam;
                    if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                }
                if e >= 1.0 && e - q.press >= 0.4 && d.length() < 2.2 { q.press = e; app.combat.live_press(); }
                let hp = app.combat.ctl.health.health.fraction() * 100.0;
                if e - q.log >= 1.0 {
                    q.log = e;
                    log::info!("beat140 QA {:.1}s: target {tn} {:.1} m, player hp {hp:.0}%, landed {} hits taken {} weapons {}", e, d.length(), app.combat.melee.landed - q.landed0, app.mission.actors.punch_hits - q.hits0, app.combat.ctl.inventory.listing().len());
                }
                if e >= 14.0 {
                    q.done = true;
                    if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = None; }
                    log::info!("beat140 QA done: landed {} hits taken {} player hp {hp:.0}%", app.combat.melee.landed - q.landed0, app.mission.actors.punch_hits - q.hits0);
                }
                let shoot = e - q.shot >= 0.5;
                if shoot { q.shot = e; }
                crate::beat140::QA.with(|c| c.set(q));
                if shoot { return (false, self.shot(&format!("b140_{:03}", (e * 10.0) as u32))); }
                return (false, cap);
            }
        }
        // mover185: a real moving jet (lc10): the gunner shoots it like a player (aim + fire), the attackers while it is far; no cheat while that can work.
        let jet185 = app.mission.script().filter(|s| s.ride47().is_some() && app.player.in_vehicle())
            .and_then(|s| s.live_movers().into_iter().find_map(|m| crate::mission::mover185::pos(&m).map(|p| (m, p))));
        let ppos = app.player.position();
        if let Some((m, p)) = jet185 && self.t - *self.jet185.get_or_insert(self.t) < 300.0 {
            let d = (p - ppos).length();
            let foe = app.mission.actors.list.iter().filter(|a| a.alive && !a.follow && !a.friendly36 && (a.aware || a.attack_on_sight) && (a.pos - ppos).length() > 4.0)
                .map(|a| (a.name.clone(), a.pos)).min_by(|x, y| (x.1 - ppos).length().total_cmp(&(y.1 - ppos).length())).filter(|f| (f.1 - ppos).length() < 60.0);
            let near = foe.as_ref().is_some_and(|f| (f.1 - ppos).length() < 25.0); // the men beside the car first, then the jet
            let (gun, at) = if d < 160.0 && !near { ("rpg_launcher", Some(p)) } else { ("ak47", foe.as_ref().map(|f| f.1 + Vec3::Y * 1.0)) };
            if self.t % 2.0 < dt { log::info!("BOT185 {:.1}s {m} {d:.0} m away, at {p:.0}; {gun} at {foe:?}", self.t); }
            if let Some(at) = at {
                if let Some(l) = app.combat.ctl.inventory.listing().into_iter().find(|l| l.1.eq_ignore_ascii_case(gun)) { app.combat.ctl.inventory.selected = Some(l.0); }
                app.camera.look_at(at);
                if self.t - self.gun75_fire > 0.12 { self.gun75_fire = self.t; crate::combat::QA_FIRE33.store(true, std::sync::atomic::Ordering::Relaxed); }
            }
            if self.t % 6.0 < dt { return (false, self.shot("jet")); }
            return (false, cap);
        }
        self.act_t += dt;
        if self.act_t < 1.5 { return (false, cap); }
        self.act_t = 0.0;
        if !app.player.active {
            // --mission <name> without a script teleport: the player is still the free camera.
            let p = app.mission.marker().map(|m| m.0).unwrap_or(app.camera.pos);
            self.teleport(app, p, "activate player");
            return (false, cap);
        }
        // loot125 QA (STILWATER_DROP125_QA=1, bot only, on foot): per weapon drop (one step per 1.5 s bot tick, max 3 drops):
        // 0 stand 1.6 m from it + shot, 1 step onto it (owned weapon = automatic walk-over pickup), 2 shot (+ the E prompt when not
        // owned), 3 press the action key (combat.pickup_take125, = app.rs KeyE) if a prompt is up, 4 shot.
        if std::env::var("STILWATER_DROP125_QA").is_ok_and(|v| v.trim() == "1") && !app.player.in_vehicle() {
            static PICK125: std::sync::Mutex<(u32, Vec3)> = std::sync::Mutex::new((0, Vec3::ZERO));
            let mut st = PICK125.lock().unwrap();
            let (k, p) = (st.0, st.1);
            match k % 5 {
                1 => { st.0 += 1; drop(st); self.teleport(app, p + Vec3::Y * 0.05, "loot125 QA: onto the weapon drop"); return (false, None); }
                2 => { st.0 += 1; drop(st); let me = app.player.position(); log::info!("loot125 QA: on the drop: inventory {:?} prompt {:?}", app.combat.ctl.inventory.listing(), app.combat.pickup_prompt125(me)); return (false, self.shot(&format!("on{k:02}"))); }
                3 => { st.0 += 1; drop(st); let me = app.player.position(); let took = app.combat.pickup_take125(me); log::info!("loot125 QA: action key -> taken {took}, inventory {:?}", app.combat.ctl.inventory.listing()); return (false, None); }
                4 => { st.0 += 1; drop(st); if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = None; } return (false, self.shot(&format!("after{k:02}"))); } // verify127: glow cam off
                _ => if st.0 < 15 && let Some(q) = app.combat.pickups.iter().find(|q| q.age > 1.0).map(|q| q.pos) {
                    st.0 += 1; st.1 = q; drop(st);
                    self.teleport(app, q + Vec3::new(1.6, 0.0, 0.0), "loot125 QA: next to a weapon drop");
                    log::info!("loot125 QA: next to a drop, inventory {:?}", app.combat.ctl.inventory.listing());
                    // verify127 (#142 glow look): render camera 2.4 m off the drop looking down at it until the 'after' shot (QA only)
                    if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = Some((q + Vec3::new(-1.5, 1.4, 1.5), -45.0, -33.0)); }
                    return (false, self.shot("drop"));
                },
            }
        }
        let ppos = app.player.position();
        let Some(view) = view else {
            // Not running: walk into the start marker.
            if !app.mission.completed() && let Some((p, _)) = app.mission.marker() && (p - ppos).length() > 1.5 {
                self.teleport(app, p, "start marker");
            }
            return (false, cap);
        };
        if view.fade > 0.5 { return (false, cap); }
        // fight133 QA (#173, QA only): STILWATER_FIGHT133_QA=<npc> (tss01): once the fight runs, stand 1.3 m in front of that
        // NPC (a spectator, tss01_julius, tss01_troy), punch it with the real melee key (presses 3..5.5 s after the 2.5 s settle; if none landed by
        // 5.5 s one hit is reported like a landed punch), side camera, shots every 0.6 s until 12 s, then the normal bot goes on.
        if let Ok(q) = std::env::var("STILWATER_FIGHT133_QA") && name == "tss01" && !self.f133.1 && !view.npc_markers.is_empty() {
            let q = q.trim().to_ascii_lowercase();
            if let Some(a) = app.mission.actors.list.iter().find(|a| a.alive && a.name.eq_ignore_ascii_case(&q)) {
                let (apos, ayaw, aid, aware, ally) = (a.pos, a.yaw, a.id, a.aware, a.ally124);
                let now = self.t;
                let first = self.f133.0.is_none();
                let t0 = *self.f133.0.get_or_insert(now);
                let e = self.t - t0;
                if first {
                    self.f133.4 = app.combat.melee.landed;
                    let fwd = Vec3::new(ayaw.sin(), 0.0, ayaw.cos());
                    self.teleport(app, apos + fwd * 1.3, &format!("fight133 QA: in front of {q}"));
                }
                let me = app.player.position();
                let d = Vec3::new(apos.x - me.x, 0.0, apos.z - me.z);
                if e < 5.7 && d.length() > 1e-3 {
                    let yaw = (-d.x).atan2(-d.z).to_degrees();
                    app.camera.yaw_deg = yaw.rem_euclid(360.0);
                    app.player.set_facing(yaw.to_radians());
                }
                if (3.0..5.5).contains(&e) && e - self.f133.2 >= 0.45 {
                    self.f133.2 = e;
                    app.combat.live_press();
                    log::info!("fight133 QA {:.1}s: LMB on {q} at {:.2} m (landed {})", e, d.length(), app.combat.melee.landed);
                }
                if e >= 5.5 && self.f133.4 != u32::MAX {
                    if app.combat.melee.landed == self.f133.4 { app.combat.extra_hits.push((aid, false)); log::info!("fight133 QA: no punch landed on {q} -> one hit reported (QA fallback)"); }
                    self.f133.4 = u32::MAX;
                }
                // QA side camera 4.5 m off the pair, looking at them (actors.rs VQA_CAM124 convention)
                if d.length() > 1e-3 {
                    let mid = (me + apos) * 0.5;
                    let side = Vec3::new(-d.z, 0.0, d.x).normalize();
                    let cam = mid + side * 4.5 + Vec3::Y * 1.7;
                    let look = mid + Vec3::Y * 1.0 - cam;
                    if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                }
                if e >= 12.0 {
                    self.f133.1 = true;
                    if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = None; }
                    log::info!("fight133 QA done: {q} aware {aware} ally {ally} dist {:.1} health {:.0}%", d.length(), app.combat.ctl.health.health.fraction() * 100.0);
                }
                if e >= 2.6 && e - self.f133.3 >= 0.6 {
                    self.f133.3 = e;
                    log::info!("fight133 QA {:.1}s: {q} aware {aware} ally {ally} dist {:.1} health {:.0}%", e, d.length(), app.combat.ctl.health.health.fraction() * 100.0);
                    return (false, self.shot(&format!("f133_{q}")));
                }
                return (false, cap);
            }
        }
        // 0. lab equipment in reach: plant (E path).
        if let Some(m) = app.mission.bot_plant33(ppos, 6.0) {
            log::info!("BOT33 {:.1}s planted on {m}", self.t);
            return (false, cap);
        }
        // 1. kill-marked NPCs (never party members).
        let followers: HashSet<String> = app.mission.actors.list.iter().filter(|a| a.follow).map(|a| a.name.to_ascii_lowercase()).collect();
        // mission35: only kill markers (icon_red); a protect/acquire NPC (vk05 Tanya, icon_green) is not a target.
        let fx_of = |n: &str| app.mission.script().and_then(|s| s.npc_fx35(n));
        let mut marked: Vec<(String, Vec3)> = view.npc_markers.iter().filter(|(n, _)| !followers.contains(&n.to_ascii_lowercase()))
            .filter(|(n, _)| fx_of(n).is_none_or(|f| f == "icon_red" || f == "?")).cloned().collect();
        // mission37: retail turn_invulnerable kill-marked NPCs ('Lose Troy's crew without killing them', vk05) are not
        // targets: get >= 160 m away from all of them (vk05_evade_car withdraws a car at VK05_EVADE_DISTANCE 130 m),
        // preferably at a minimap icon (vk05_greens_condo, the next stop), and wait there.
        let mut evade37: Vec<Vec3> = marked.iter().filter(|(n, _)| app.mission.script().is_some_and(|s| s.nokill50(n))).map(|(_, p)| *p).collect(); // mission50
        // mission38: invulnerable cars chasing us (vehicle_chase, vk05 ambush) are evaded too (their kill markers may be missing).
        if let Some(s) = app.mission.script() {
            for (v, tgt, ..) in s.chases38() { if tgt.is_some() && s.nokill50(&v) && let Some(p) = s.veh_pos35(&v) { evade37.push(p); } } // mission50
        }
        if !evade37.is_empty() {
            marked.retain(|(n, _)| !app.mission.script().is_some_and(|s| s.nokill50(n))); // mission50: nokill50 (=0: invuln37)
            let far = |q: Vec3| evade37.iter().map(|e| (*e - q).length()).fold(f32::MAX, f32::min);
            if marked.is_empty() {
                if far(ppos) < 160.0 {
                    let icon = view.minimap.iter().map(|(_, p)| *p).filter(|p| far(*p) >= 180.0)
                        .min_by(|a, b| (*a - ppos).length().total_cmp(&(*b - ppos).length()));
                    let c = evade37.iter().fold(Vec3::ZERO, |a, e| a + *e) / evade37.len() as f32;
                    let away = Vec3::new(ppos.x - c.x, 0.0, ppos.z - c.z).normalize_or(Vec3::X);
                    let dest = icon.unwrap_or(ppos + away * 200.0);
                    self.teleport(app, dest, &format!("evade {} invulnerable chasers (nearest {:.0} m)", evade37.len(), far(ppos)));
                }
                return (false, cap);
            }
        }
        // mission50: riding as passenger / gunner (vk06b chariot, lc10 turret car): shoot marked targets from the seat
        // (<= 80 m), never teleport the car to them (scene12_5359: 'teleport (in car) kill target' moved Gat's car).
        let riding50 = crate::mission::script::on50() && app.player.in_vehicle() && app.mission.script().is_some_and(|s| s.ride47().is_some());
        if riding50 { marked.retain(|(_, p)| (*p - ppos).length() < 80.0); }
        marked.sort_by(|a, b| (a.1 - ppos).length().total_cmp(&(b.1 - ppos).length()));
        // mission50: lc05 'Wait for the deal to start. Then kill Hector and his lieutenants.': attacking (or being
        // detected) while an escort car is still driving its scripted path -> lc05_deal_interrupted -> 'lc05_no_deal'
        // (lc05.lua:395-409). Hold fire while a kill target's car (crew '<car>_driver/_pass') drives, + 4 s after
        // (lc05_escort_thread: delay(2) after arrival before the thread slot clears).
        let mut ranged50 = HashSet::new();
        if crate::mission::script::on50() && !marked.is_empty() && let Some(s) = app.mission.script() {
            // only crews the script watches with on_detection (vk05 limo driver is shot while driving: no detection).
            let det: HashSet<String> = s.detect_pending49().into_iter().map(|(n, _)| n.to_ascii_lowercase()).collect();
            let driving: Vec<String> = s.paths36().into_iter().map(|p| p.0.to_ascii_lowercase()).collect();
            let crew = marked.iter().any(|(n, _)| { let n = n.to_ascii_lowercase(); det.contains(&n) && driving.iter().any(|v| n.starts_with(&format!("{v}_"))) });
            if crew { self.hold50 = Some(self.t); }
            if self.hold50.is_some_and(|t0| self.t - t0 < 4.0) {
                if self.t % 5.0 < 0.6 { log::info!("BOT50 {:.1}s hold fire: kill targets' cars still driving {:?}", self.t, driving); }
                return (false, cap);
            }
            // retail gives a sniper rifle and a perch (lc05.lua:119); a target the script watches with on_detection is
            // shot from range (<= 260 m) instead of teleporting next to it (that is a detection -> deal interrupted).
            ranged50 = s.detect_pending49().into_iter().filter(|(_, q)| (*q - ppos).length() < 260.0).map(|(n, _)| n.to_ascii_lowercase()).collect();
        }
        if let Some((n, p)) = marked.first() {
            // mission34: an indoor target under a roof (teleport lands on the roof): after 2 tries shoot anyway.
            let tried = self.same_target_n >= 2 && self.last_target.is_some_and(|q| (q - (*p + Vec3::new(5.0, 0.0, 0.0))).length() < 3.0);
            // mission50: lc03_car04_passenger drove on after his driver died: 110 teleports 'kill target', each time the car
            // was > 14 m away again 4 s later ('Carnales Left: 1' timeout, audio12_5482). After 3 teleports to the same
            // target, shoot it from up to 80 m.
            let chased50 = crate::mission::script::on50() && self.kill50.0 == *n && self.kill50.1 >= 3 && (*p - ppos).length() < 80.0;
            if (*p - ppos).length() > 14.0 && !tried && !ranged50.contains(&n.to_ascii_lowercase()) && !chased50 && !riding50 { // mission50: ranged50
                if self.kill50.0 == *n { self.kill50.1 += 1; } else { self.kill50 = (n.clone(), 1); } // mission50
                self.teleport(app, *p + Vec3::new(5.0, 0.0, 0.0), &format!("kill target {n}"));
                return (false, cap);
            }
            // mission47: the script waits for the target's CAR (vk07 Warren): shoot the car, not the driver.
            if crate::mission::script::on47() && let Some((v, cp)) = app.mission.script().and_then(|s| s.seat_car_cb47(n)) {
                log::info!("BOT47 {:.1}s shoot {n}'s car {v}", self.t);
                for _ in 0..4 { app.mission.veh33.bot_hits35.push((cp + Vec3::Y * 0.6, 150.0)); }
                return (false, cap);
            }
            if let Some(a) = app.mission.actors.list.iter().find(|a| a.alive && a.name.eq_ignore_ascii_case(n)) {
                // homie188 QA (STILWATER_HOMIE188_QA=<s>, bot only): stand beside each kill target for <s> seconds first, so the party fights alone.
                let wait188 = env_f("STILWATER_HOMIE188_QA", 0.0);
                if wait188 > 0.0 {
                    static H: std::sync::Mutex<(String, f32)> = std::sync::Mutex::new((String::new(), 0.0));
                    let mut h = H.lock().unwrap_or_else(|e| e.into_inner());
                    if h.0 != *n { *h = (n.clone(), self.t); }
                    if self.t - h.1 < wait188 { return (false, cap); }
                }
                log::info!("BOT33 {:.1}s kill {n} (id {})", self.t, a.id);
                app.combat.extra_hits.push((a.id, true));
                return (false, cap);
            }
        }
        // mission47: wr09 'Take out the cars on Price's trailer' counts 20 player hits per carried car (on_take_damage,
        // wr09.lua:286-301) - shoot every such car each step (one hit report per car per second), close in when far.
        if crate::mission::script::on47() && let Some(s) = app.mission.script() && !s.dmg_cars47().is_empty() {
            let cars = s.dmg_cars47();
            let near = cars.iter().map(|c| c.1).min_by(|a, b| (*a - ppos).length().total_cmp(&(*b - ppos).length())).unwrap();
            // mission48: wait (<= 120 s) until the carrier the cars ride (wr09_$v_trailer, exact retail type loading) is spawned.
            let carrier_missing48 = s.attach47().iter().any(|(c, p, _)| cars.iter().any(|x| &x.0 == c) && s.veh_pos35(p).is_none());
            if crate::mission::script::on48() && self.carrier48.1.is_none() && self.t < 120.0 && carrier_missing48 { return (false, cap); }
            for (_, p) in &cars { app.mission.veh33.bot_hits35.push((*p + Vec3::Y * 0.6, 150.0)); }
            // mission48: the first close-in stands 16 m +Z of the nearest carried car, facing -Z (teleport yaw 0), and
            // shoots 'carrier' 0.6 s later: the s47 shots never showed the car carrier with its cars (GUESSED slot offsets).
            let on48 = crate::mission::script::on48();
            if on48 && !self.carrier48.0 && let Some(t0) = self.carrier48.1 && self.t - t0 > 0.6 {
                self.carrier48.0 = true;
                log::info!("BOT48 {:.1}s carrier look shot: cars {:?}", self.t, cars.iter().map(|c| (c.0.clone(), (c.1.x as i32, c.1.y as i32, c.1.z as i32))).collect::<Vec<_>>());
                return (false, self.shot("carrier"));
            }
            if on48 && self.carrier48.1.is_none() {
                self.carrier48.1 = Some(self.t);
                self.teleport(app, near + Vec3::new(0.0, 0.0, 16.0), "look at the carrier (mission48)"); // yaw 0 faces -Z (5340 shot: marker behind)
            } else if (near - ppos).length() > 40.0 {
                self.teleport(app, near + Vec3::new(12.0, 0.0, 0.0), "shoot the carried cars (mission47)");
            } else { log::info!("BOT47 {:.1}s shoot {} carried cars", self.t, cars.len()); }
            return (false, cap);
        }
        // sr1mis77: the script polls a mission car's hit points (wr01 truck_evade: below 96 % the semi pulls over and the
        // driver gets out) - shoot it (real vehdamage path, 4 x 150 per second); the other rules keep the bot beside it.
        // bot111: only wr01 (wr04 bot shot the delivery truck the player must PROTECT below 50 % -> wr04_lose_1, s111 sweep)
        if crate::mission::script::on76() && name == "wr01" && self.t - self.hp77_t > 1.0 && let Some(s) = app.mission.script() {
            let mine = app.drive.driving_id();
            let cars: Vec<(String, Vec3)> = s.hp_polled76().into_iter()
                .filter(|n| !(mine.is_some() && app.mission.veh_id47(n) == mine))
                .filter_map(|n| s.veh_pos35(&n).map(|p| (n, p))).collect();
            if !cars.is_empty() {
                self.hp77_t = self.t;
                for (n, p) in &cars {
                    log::info!("BOT77 {:.1}s shoot hp-polled car {n} ({:.0} m)", self.t, (*p - ppos).length());
                    for _ in 0..4 { app.mission.veh33.bot_hits35.push((*p + Vec3::Y * 0.6, 150.0)); }
                }
            }
        }
        // hp108: wr01's truck_evade (the hp poll above) only starts once the player has hit the caravan
        // (on_take_damage -> wr01_caravan_attacked): shoot the damage-indicator car first when it is near.
        // bot111: only wr01 (lc02 bot shot the truck the player must PROTECT 17x -> lc02_fail_truck, s108 sweep)
        if crate::mission::script::on76() && crate::mission::script::hp108_on() && name == "wr01" && self.t - self.hp77_t > 1.0 {
            let mine = app.drive.driving_id();
            let tgt = app.mission.script().filter(|s| s.hp_polled76().is_empty()).and_then(|s| s.dmg_ind108().and_then(|n| s.veh_pos35(&n).map(|p| (n, p))))
                .filter(|(n, p)| !(mine.is_some() && app.mission.veh_id47(n) == mine) && (*p - ppos).length() < 60.0);
            if let Some((n, p)) = tgt {
                self.hp77_t = self.t;
                log::info!("BOT108 {:.1}s shoot damage-indicator car {n} ({:.0} m)", self.t, (p - ppos).length());
                for _ in 0..4 { app.mission.veh33.bot_hits35.push((p + Vec3::Y * 0.6, 150.0)); }
            }
        }
        // mission35: 1b. kill-marked mission vehicles (tss04 escorts): stand 12 m off and shoot them (real
        // vehdamage path: combat.world_hits -> on_take_damage + wreck -> on_vehicle_destroyed).
        let kill_cars: Vec<(String, Vec3)> = view.veh_markers.iter().filter(|(n, _)| app.mission.script().is_some_and(|s| s.veh_kill35(n)))
            // mission50: lc06 kept shooting the burnt lc06_VictorCar 420 s (its marker stays until 'lose Victor'; audio12_5481)
            .filter(|(n, _)| !(crate::mission::script::on50() && app.mission.script().is_some_and(|s| s.destroyed50(n)))).cloned().collect();
        if let Some((n, p)) = kill_cars.iter().min_by(|a, b| (a.1 - ppos).length().total_cmp(&(b.1 - ppos).length())) {
            // mission47: a moving kill car (wr08 convoy at ~14 m/s) was 25+ m away again after every teleport + settle:
            // 30 teleports, no shot (job 5433 wr08_reached). The marker position is this frame's: shoot now, and only
            // close in when it is far (60 m).
            let on47 = crate::mission::script::on47();
            // bot111: tss04's convoy stands still now (hp108 vehicle_stop_do) in a line along x: '+12 m x' put the bot
            // 2.7 m from escort3, it blew the car up and died in the blast (1003 damage, s111 sweep). Pick the side
            // spot farthest from ALL kill cars, and step out before shooting a car closer than 8 m.
            let spot = [Vec3::new(12.0, 0.0, 0.0), Vec3::new(-12.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 12.0), Vec3::new(0.0, 0.0, -12.0)]
                .into_iter().map(|o| *p + o)
                .max_by(|a, b| {
                    let md = |q: &Vec3| kill_cars.iter().map(|(_, c)| (*c - *q).length()).fold(f32::INFINITY, f32::min);
                    md(a).total_cmp(&md(b))
                }).unwrap_or(*p + Vec3::new(12.0, 0.0, 0.0));
            let close = kill_cars.iter().any(|(_, c)| (*c - ppos).length() < 8.0);
            if close {
                self.teleport(app, spot, &format!("kill car {n}: too close, step out (bot111)"));
                return (false, cap);
            }
            if (*p - ppos).length() > if on47 { 60.0 } else { 25.0 } {
                self.teleport(app, spot, &format!("kill car {n}"));
                if on47 { for _ in 0..10 { app.mission.veh33.bot_hits35.push((*p + Vec3::Y * 0.6, 150.0)); } } // wr08: 4 per step lost the race by 1 car (5437)
                return (false, cap);
            }
            log::info!("BOT33 {:.1}s shoot car {n}", self.t);
            for _ in 0..if on47 { 10 } else { 4 } { app.mission.veh33.bot_hits35.push((*p + Vec3::Y * 0.6, 150.0)); }
            return (false, cap);
        }
        // mission44: recruit the mission NPCs the script waits for (vk01 hos: on_recruit): walk up and press recruit.
        // Not while a closed door trigger (vk01_$t_keyed_door, enabled until the door opens) lies within 40 m of it.
        let rec44 = app.mission.script().and_then(|s| {
            let defs = app.mission.defs();
            s.recruitable44().into_iter().find(|(_, q)| !defs.triggers.iter().any(|(tn, t)| tn.contains("door") && s.trigger_enabled(tn)
                && defs.trigger_center(t).is_some_and(|c| (c - *q).length() < 40.0)))
        });
        if crate::mission::script::on44() && app.player.in_vehicle() && rec44.as_ref().is_some_and(|(_, q)| (*q - ppos).length() < 30.0) { // vk154: the bot sat in its car at vk01's open door for 190 s
            log::info!("BOT154 {:.1}s recruits are here: leave the car", self.t);
            app.drive.exit(&mut app.player);
            self.settle = 1.5;
            return (false, cap);
        }
        // recruit167 QA only (STILWATER_RECRUIT167_QA=1): the bot presses the real recruit button (recruit167::press = the Y key
        // path: whistle + group recruit) instead of recruiting one ho, then a HUD shot 1.5 s and 4 s later.
        {
            static R167: std::sync::Mutex<(f32, u8)> = std::sync::Mutex::new((-1.0, 0));
            let qa167 = crate::recruit167::on() && std::env::var("STILWATER_RECRUIT167_QA").is_ok_and(|v| v.trim() == "1");
            if qa167 && let Ok(mut r) = R167.lock() && r.0 >= 0.0 && r.1 < 2 && self.t - r.0 > [1.5, 4.0][r.1 as usize] {
                r.1 += 1;
                log::info!("BOT33 {:.1}s recruit167 QA: HUD shot {} (party {:?})", self.t, r.1, app.mission.followers110());
                return (false, self.shot(&format!("recruit167_hud{}", r.1)));
            }
            if qa167 && !app.player.in_vehicle() && let Some((n, q)) = rec44.as_ref() && (*q - ppos).length() <= 4.0 {
                log::info!("BOT33 {:.1}s recruit167 QA: press recruit near {n} (recruitable {:?})", self.t, app.mission.recruitable167(ppos));
                crate::recruit167::press(&mut app.mission, &mut app.peds, true, Some(ppos));
                crate::recruit167::press(&mut app.mission, &mut app.peds, false, Some(ppos));
                if let Ok(mut r) = R167.lock() && r.0 < 0.0 { *r = (self.t, 0); }
                self.settle = 1.6;
                return (false, self.shot("recruit167_press"));
            }
        }
        if crate::mission::script::on44() && !app.player.in_vehicle() && let Some((n, q)) = rec44 {
            if (q - ppos).length() > 4.0 { self.teleport(app, q + Vec3::new(2.0, 0.0, 0.0), &format!("recruit {n}")); }
            else { log::info!("BOT33 {:.1}s recruit {n}", self.t); app.mission.recruit_bot44(&n); }
            return (false, cap);
        }
        let Some(script) = app.mission.script() else { return (false, cap) };
        if app.player.in_vehicle() { self.enter36.1 = 0; } // mission36
        // 2. a gun store the script opened: take a pistol (the store menu is not driven).
        let defs = app.mission.defs().clone();
        let gun_store = defs.triggers.keys().any(|n| n.contains("gun_store") && script.trigger_enabled(n));
        // 3. the script polls for a vehicle: take one.
        let polls = script.call_count("is_player_in_vehicle") + script.call_count("get_char_in_vehicle");
        // mission47: wr02 'Get a car and head to the race.' - the race trigger wants a car but nothing polls for one.
        let wants_car = polls.saturating_sub(self.polls) > 10
            || (crate::mission::script::on47() && self.last_text.to_ascii_lowercase().contains("get a car"));
        self.polls = polls;
        // mission44: a dropped mission item (vk01 key) comes first: walk over it.
        let item44 = script.mission_item44();
        // play120 #86: 'Go to Forgive and Forget' (tss01a / tss04 / vk06b): drive into the nearest confessional while any
        // notoriety is up (the gps tss01a_fnf_gps is 30 m off the box, the box trigger is not a script trigger).
        let fnf120 = (crate::fnf120::on() && self.last_text.to_ascii_lowercase().contains("forgive and forget")
            && sr_gameplay::Faction::ALL.into_iter().any(|f| app.combat.ctl.notoriety.get_level(f) > 0))
            .then(|| crate::fnf120::nearest(&app.shops, ppos)).flatten();
        if crate::fnf120::forgiven_count() > self.fnf120 { self.fnf120 = crate::fnf120::forgiven_count(); self.fnf120_t = 0.4; }
        if self.fnf120_t > 0.0 { self.fnf120_t -= dt; if self.fnf120_t <= 0.0 && cap.is_none() { cap = self.shot(&format!("{name}_fnf120")); } }
        if let Some(c) = fnf120 && self.t % 5.0 < 0.05 { log::info!("BOT120 {:.1}s -> Forgive and Forget at ({:.0},{:.0},{:.0})", self.t, c.x, c.y, c.z); }
        let target = item44.or(fnf120).or_else(|| next_target(script, &defs, &view, ppos, &mut self.visited));
        // mission47: riding a mission car as gunner (wr08 / lc09 / lc10 turret rides; no passenger mode yet): stay by it.
        if crate::mission::script::on47() && let Some(r) = script.ride47() && let Some(c) = script.veh_pos35(&r) && (c - ppos).length() > 20.0 {
            if app.player.in_vehicle() { app.drive.exit(&mut app.player); }
            self.teleport(app, c + Vec3::new(4.0, 0.0, 0.0), &format!("ride {r} (gunner, mission47)"));
            return (false, cap);
        }
        // mission50: riding as passenger / gunner (the exe seats us, the script drives): just ride - no in-car teleport
        // to the target (lc09 'within 60 m of Angelo' would end the chase at once).
        // (not while a 'destroy' objective waits on a live mover: lc10's jet, the mission47 block below, audio12_5487 TIMEOUT)
        let mover50 = { let t = self.last_text.to_ascii_lowercase(); (t.contains("destroy") || t.contains("knock")) && view.npc_markers.is_empty() && !script.live_movers().is_empty() };
        if crate::mission::script::on50() && !mover50 && let Some(r) = script.ride47() && app.player.in_vehicle() {
            if self.t % 10.0 < 1.6 { log::info!("BOT50 {:.1}s riding {r} (passenger50 {})", self.t, app.drive.passenger50); }
            // a gunner shoots whoever shoots at the car (vk06b: on foot the s49 bot stood beside it; inside, 28 cop hits
            // and the player died at 174 s, scene12_5359).
            let hostile = |a: &&crate::mission::actors::Actor| a.alive && !a.follow && !a.friendly36
                && (a.aware || a.attack_on_sight) && !script.nokill50(&a.name) && (a.pos - ppos).length() < 60.0
                // not our own driver / anyone whose death fails the mission (scene12_5360 shot Gat: vk06b_fail_gat_death)
                && !script.death_fails50(&a.name) && (a.pos - ppos).length() > 4.0;
            if let Some(a) = app.mission.actors.list.iter().filter(hostile).min_by(|x, y| (x.pos - ppos).length().total_cmp(&(y.pos - ppos).length())) {
                // sr1mis75 TURRET75: really aim the camera at him and fire the equipped gun (combat QA_FIRE33) instead of the
                // kill cheat; the cheat only after 12 s on the same target (bot QA of the passenger gunner path).
                let real75 = crate::combat::turret75_on() && crate::combat::PASSENGER75.load(std::sync::atomic::Ordering::Relaxed)
                    && app.combat.ctl.inventory.current().is_some();
                let since75 = if self.gun75.0 == a.name { self.gun75.1 } else { self.gun75 = (a.name.clone(), self.t); self.t };
                if real75 && self.t - since75 < 12.0 {
                    app.camera.look_at(a.pos + Vec3::Y * 1.2);
                    if self.t - self.gun75_fire > 0.3 { self.gun75_fire = self.t; crate::combat::QA_FIRE33.store(true, std::sync::atomic::Ordering::Relaxed); }
                    if self.t % 3.0 < 0.02 { log::info!("BOT75 {:.1}s turret: aiming at {} ({:.0} m) and firing, shots so far {}", self.t, a.name, (a.pos - ppos).length(), app.combat.shots.len()); }
                    return (false, cap);
                }
                log::info!("BOT50 {:.1}s gunner: kill hostile {} ({:.0} m)", self.t, a.name, (a.pos - ppos).length());
                app.combat.extra_hits.push((a.id, true));
            } else if crate::mission::script::on52() && let Some(a) = app.police.actors.list.iter()
                .filter(|a| a.alive && a.aware && (a.pos - ppos).length() < 60.0 && (a.pos - ppos).length() > 4.0)
                .min_by(|x, y| (x.pos - ppos).length().total_cmp(&(y.pos - ppos).length())) {
                // mission52: free-roam police (notoriety from shooting the meeting cops) shoot the car too (audio12_5492:
                // 19/19 hits in 30 s) - a gunner shoots back at them as well.
                log::info!("BOT52 {:.1}s gunner: kill police {} ({:.0} m)", self.t, a.name, (a.pos - ppos).length());
                app.combat.extra_hits.push((a.id, true));
            }
            return (false, cap);
        }
        // vk154 TAIL154 (#284): vk01 fails when the player is < 10 m from the kidnapper or 30 s out of 25..75 m. Follow on the
        // target's own track (points every 2 m), about 42 m behind him; nothing else to do while the tail runs.
        if let Some((tp, close, far)) = script.tail_rule154() {
            if self.trail154.last().is_none_or(|q| (*q - tp).length() > 2.0) { self.trail154.push(tp); }
            let d = (tp - ppos).length();
            if self.t - self.tail_t154 > 5.0 { self.tail_t154 = self.t; log::info!("BOT154 {:.1}s tail distance {d:.1} m (legal {close:.0}..{far:.0})", self.t); }
            if self.settle <= 0.0 && (self.t / 12.0) as i32 != ((self.t - dt) / 12.0) as i32 && app.mission.script().is_some() { self.tail_n154 += 1; if self.tail_n154 <= 5 { return (false, self.shot("tail")); } } // radar rings
            let qa = std::env::var("STILWATER_TAIL154_QA").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|_| !self.retry154); // QA only: hold this distance instead
            let hold = qa.unwrap_or(close + 17.0);
            if d > if qa.is_some() { hold + 2.0 } else { far - 12.0 } || (qa.is_none() && d < close + 3.0) {
                if let Some(q) = self.trail154.iter().rev().find(|q| (**q - tp).length() >= hold).copied() {
                    self.teleport(app, q, "tail (legal distance)");
                    self.settle = if qa.is_some() { 0.0 } else { self.settle.min(0.3) };
                }
            }
            return (false, cap);
        }
        // sweep47 p5 (applied by mission47): the script shows a distance meter (distance_display_on) -> stay with that
        // target; retail fails past the warn distance (wr03_monitor 80 m from Lin -> wr03_lost_car, job scene12_5310).
        if crate::mission::script::on47() && let Some((n, tp, warn)) = script.follow47() && (tp - ppos).length() > warn * 0.5 {
            let back = Vec3::new(ppos.x - tp.x, 0.0, ppos.z - tp.z).normalize_or(Vec3::X);
            let d = tp + back * (warn * 0.3).clamp(8.0, 25.0);
            self.teleport(app, d, &format!("follow distance meter {n} (sweep47)"));
            return (false, cap);
        }
        // mission34: 'get out of the car and get some distance' (lc08 bomb car): step 25 m away on foot.
        let lt = self.last_text.to_ascii_lowercase();
        // mission47: lc10 'Destroy the plane before it takes off' waits for on_mover_destroyed(sr_city_lc10_LearJet); the
        // jet is not a damageable mover here (no take-off / mover damage) and the bot chased the turret car 300 s (job
        // 5434). After 20 s of a 'destroy' objective with a live mover callback: destroy it (bot cheat, like kill hits).
        if crate::mission::script::on47() && (lt.contains("destroy") || lt.contains("knock")) && view.npc_markers.is_empty() && !script.live_movers().is_empty() {
            let since = *self.mover47.get_or_insert(self.t);
            if self.t - since > 20.0 && let Some(m) = script.live_movers().into_iter().next() {
                log::info!("BOT47 {:.1}s destroy mover {m} (objective waits on it; mover damage not modelled)", self.t);
                self.mover47 = None;
                app.mission.bot_destroy_mover47(&m);
                return (false, cap);
            }
        } else { self.mover47 = None; }
        // mission47: wr03 'Let them get away' succeeds when the player is > 160 m from Lin's car (wr03.lua:412-419);
        // the bot stood next to it while it rocked on a wall for 250 s, then it wrecked (wr03_lin_died, job 5434).
        if crate::mission::script::on47() && lt.contains("get away") && let Some((n, c)) = view.veh_markers.iter()
            .min_by(|a, b| (a.1 - ppos).length().total_cmp(&(b.1 - ppos).length())).cloned() && (c - ppos).length() < 180.0 {
            let away = Vec3::new(ppos.x - c.x, 0.0, ppos.z - c.z).normalize_or(Vec3::X);
            self.teleport(app, c + away * 210.0, &format!("let {n} get away (mission47)"));
            return (false, cap);
        }
        if lt.contains("distance") || lt.contains("get out") {
            if app.player.in_vehicle() { app.drive.exit(&mut app.player); self.settle = 1.0; return (false, cap); }
            let away = ppos + Vec3::new(25.0, 0.0, 0.0);
            if self.last_target.is_none_or(|q| (q - away).length() > 20.0) { self.teleport(app, away, "get distance"); }
            return (false, cap);
        }
        // mission37: 'Escort the truck to the garage' (lc02): the script drives the car (ROAD37) and at the end waits
        // for the player within 30 m of Troy; on_tailing_too_far is not modelled. Stay 12 m behind the driven car.
        if crate::mission::script::on37() && (lt.contains("escort") || lt.contains("follow")) {
            let drv: Vec<Vec3> = script.paths36().iter().filter_map(|p| script.veh_pos35(&p.0)).collect();
            if let Some(c) = drv.first().copied() {
                let back = self.esc37.map(|q| Vec3::new(q.x - c.x, 0.0, q.z - c.z)).filter(|d| d.length() > 0.5).map_or(Vec3::X, |d| d.normalize());
                self.esc37 = Some(c);
                if (c - ppos).length() > 30.0 {
                    let d = c + back * 12.0;
                    self.teleport(app, d, "escort (12 m behind the driven car)");
                }
                return (false, cap);
            }
            // mission40: the driven car reached the end of its path (paths36 empty) and lc02 waits for the player
            // within 30 m of Troy (lc02.lua:407-409); the last escort spot was 35 m short (job 3994, 200 s idle).
            if crate::mission::script::on40() && let Some(c) = self.esc37 && (c - ppos).length() > 10.0 {
                self.teleport(app, c + Vec3::new(4.0, 0.0, 0.0), "escort end (beside the last car position)");
                return (false, cap);
            }
        }
        if gun_store && !app.combat.ctl.inventory.listing().iter().any(|(_, w, ..)| w.eq_ignore_ascii_case("glock")) {
            let r = app.combat.give_weapon("glock", 120, false);
            log::info!("BOT33 {:.1}s gun store open -> took glock ({r:?}) [bot cheat, no menu]", self.t);
            return (false, cap);
        }
        // mission34: a marked mission car the script wants us in (lc08 'return the truck': no polling, only a trigger check).
        let marked_car = !view.veh_markers.is_empty() && view.npc_markers.is_empty() && kill_cars.is_empty();
        // mission50: two marked cars (lc08 'Return the truck to the garage': lc08_truck + lc08_det_car, whose marker comes
        // back on exit) - the bot took the HashSet-first one (det car) and ping-ponged 60 s, then died (audio12_5483).
        // Prefer a car whose name (after the mission prefix) is in the objective / help text.
        let mut vm50 = view.veh_markers.clone();
        if crate::mission::script::on50() {
            let said = |n: &str| n.split_once('_').map(|(_, t)| t.to_ascii_lowercase().replace('_', " ")).is_some_and(|t| !t.is_empty() && lt.contains(&t));
            vm50.sort_by_key(|(n, _)| !said(n));
        }
        let said50 = vm50.first().is_some_and(|(n, _)| n.split_once('_').map(|(_, t)| t.to_ascii_lowercase().replace('_', " ")).is_some_and(|t| !t.is_empty() && lt.contains(&t)));
        // mission50: vk02 'Get into Aisha's car': vk02_det_car spawns 19 s late (waits for an SR1 type), the bot had
        // already jumped into a nearby car and sat in it 450 s (scene12_5356). In the wrong car while a marked
        // (non-kill) mission car exists -> get out; the block below walks to it.
        if crate::mission::script::on50() && marked_car && app.player.in_vehicle()
            && let Some((n, _)) = vm50.iter().find(|(n, _)| !script.veh_kill35(n)).cloned() // mission50: vm50
            && let Some(want) = app.mission.veh_id47(&n) && app.drive.driving_id().is_some_and(|d| d != want)
            // a traffic car, or another mission car while the text names the marked one (lc08 truck vs det car); not
            // wr01's semi (the s50 first version pulled the bot out of the semi it was hijacking, audio12_5483).
            && (said50 || app.drive.driving_id().is_some_and(|d| !app.mission.veh33.cars.iter().any(|c| c.1 == d))) {
            log::info!("BOT50 {:.1}s in a car that is not the marked {n} - getting out", self.t);
            app.drive.exit(&mut app.player);
            return (false, cap);
        }
        if (wants_car || marked_car) && !app.player.in_vehicle() {
            // mission36: lc02's truck is unjackable (Troy drives it): after 3 'entered' tries that left us on foot, give up on it.
            let gave_up36 = |n: &str| crate::mission::script::on36() && self.enter36.0 == n && self.enter36.1 >= 3;
            if let Some((n, p)) = vm50.iter().find(|(n, _)| !script.veh_kill35(n) && !gave_up36(n)).cloned() { // mission50: vm50 // mission35: never a kill-marked car
                // mission33: the marked mission car (vehicles33): go there, get in.
                // mission50: not spawned yet (waits for its retail type): wr01 got into another car on the semi's spot at
                // 21 s, the semi spawned on top of it at 23 s and launched it 60 m up (audio12_5484 TIMEOUT). Wait.
                if crate::mission::script::on50() && app.mission.veh_id47(&n).is_none() {
                    if self.t % 5.0 < 0.6 { log::info!("BOT50 {:.1}s marked car {n} not spawned yet - waiting", self.t); }
                    return (false, cap);
                }
                if (p - ppos).length() > 7.0 {
                    self.teleport(app, p + Vec3::new(3.5, 0.0, 0.0), &format!("mission car {n}"));
                    return (false, cap);
                }
                let e = app.drive.enter(&mut app.player, 10.0);
                log::info!("BOT33 {:.1}s enter mission car {n}: {e}", self.t);
                if self.enter36.0 != n { self.enter36 = (n.clone(), 0); }
                self.enter36.1 += 1; // mission36: reset below once we really sit in a car
                // mission47: drive.enter takes the NEAREST car - vk05 got a traffic car next to the limo (job 5230). Wrong
                // car -> out again and stand right beside the mission car.
                if e && crate::mission::script::on47() && let Some(want) = app.mission.veh_id47(&n) && app.drive.driving_id() != Some(want) {
                    log::info!("BOT47 {:.1}s entered a car that is not {n} - getting out, closer", self.t);
                    app.drive.exit(&mut app.player);
                    let cp = app.player.physics().vehicle(want).map(|v| v.sim.position).unwrap_or(p);
                    self.teleport(app, cp + Vec3::new(2.2, 0.0, 0.0), &format!("beside mission car {n} (mission47)"));
                    return (false, cap);
                }
                if e { self.settle = 2.0; return (false, cap); }
            }
            if wants_car {
            let s = app.drive.spawn_beside(&mut app.player);
            let e = app.drive.enter(&mut app.player, 30.0);
            log::info!("BOT33 {:.1}s script waits for a vehicle -> spawn {s} enter {e}", self.t);
            if e { self.settle = 2.0; self.spawn_fail45 = 0; return (false, cap); }
            // mission45: no room for a car here (vk08 starts inside the church: spawn_beside false 230 times, job 5031):
            // step out to a spot 15-30 m away (a different direction each try) and spawn there.
            if crate::mission::script::on45() && !s {
                self.spawn_fail45 += 1;
                if self.spawn_fail45 >= 2 {
                    let k = self.spawn_fail45 as f32;
                    let a = k * 2.4;
                    let r = 15.0 + (self.spawn_fail45 % 4) as f32 * 5.0;
                    self.teleport(app, ppos + Vec3::new(a.cos() * r, 0.0, a.sin() * r), "find room for a car (mission45)");
                    return (false, cap);
                }
            }
            }
        }
        // mission35: at the target and nothing happens for ~6 s (the trigger only fires on ENTER - vk05 'return
        // to the studio': we were already inside when we got into the limo): back off 30 m, the next step re-enters.
        // mission39: only while an enabled trigger lies at the target. vk05 'Take Tanya to Friendly Fire': the script
        // disabled vk05_location_two and waits for Tanya to walk to the store and back into the limo; backing off 30 m
        // every 4.5 s drove the limo away from her (135 s lost).
        let live39 = |p: Vec3| !crate::mission::script::on39() || defs.triggers.iter().any(|(n, t)| script.trigger_enabled(n)
            && (defs.trigger_contains(t, p) || defs.trigger_center(t).is_some_and(|c| (c - p).length() < 15.0)));
        if let Some(p) = target && (p - ppos).length() <= 2.5 && live39(p) {
            self.idle35 += 1;
            if self.idle35 >= 4 {
                self.idle35 = 0;
                self.visited.clear();
                self.teleport(app, p + Vec3::new(30.0, 0.0, 0.0), "re-enter trigger (back off)");
                self.last_target = None;
                return (false, cap);
            }
        } else { self.idle35 = 0; }
        // mission49: an on_detection callback waits for a live guard to see the player (vk08 hideout 2: the gps lies 39 m
        // from the museum guards, outside the 30 m detection range; job audio12_5470 idled 790 s there). A player drives up
        // to them: at the target 6 s with such a guard 25-150 m away -> teleport (car kept) 15 m from the nearest one.
        if crate::mission::script::on49() && target.is_none_or(|p| (p - ppos).length() < 4.0) {
            let since = *self.det49.get_or_insert(self.t);
            if self.t - since > 6.0 && let Some((n, q)) = script.detect_pending49().into_iter()
                .filter(|(_, q)| (*q - ppos).length() > 25.0 && (*q - ppos).length() < 150.0)
                .min_by(|a, b| (a.1 - ppos).length().total_cmp(&(b.1 - ppos).length())) {
                self.det49 = None;
                let d = Vec3::new(ppos.x - q.x, 0.0, ppos.z - q.z).normalize_or_zero();
                self.teleport(app, q + d * 15.0, &format!("drive up to the guard {n} (mission49 on_detection)"));
                return (false, cap);
            }
        } else { self.det49 = None; }
        // mission47: at the target (or without one) for 10 s, on foot, no marker: the script may be polling the player's
        // distance to an unmarked actor (vk07: 'within 12 m of vk07_BenKing' inside the museum; the bot stood on the
        // gps 200 s -> vk07_fail_timeout, job 5031). Walk up to the nearest such actor 12-400 m away.
        if crate::mission::script::on47() && !app.player.in_vehicle() && marked.is_empty() && view.veh_markers.is_empty() // protect/acquire markers (vk07 BenKing) do not count
            && target.is_none_or(|p| (p - ppos).length() < 4.0) {
            let since = *self.stall47.get_or_insert(self.t);
            if self.t - since > 10.0 && let Some((n, q)) = script.dist_polled47().into_iter()
                .filter(|(_, q)| (*q - ppos).length() > 12.0 && (*q - ppos).length() < 400.0)
                .min_by(|a, b| (a.1 - ppos).length().total_cmp(&(b.1 - ppos).length())) {
                self.stall47 = None;
                self.teleport(app, q + Vec3::new(2.5, 0.0, 0.0), &format!("script polls the distance to {n} (mission47)"));
                return (false, cap);
            }
            if self.t - since > 10.0 && (self.t - since) % 15.0 < 1.6 { log::info!("BOT47 {:.1}s stalled, polled actors {:?}", self.t, script.dist_polled47()); }
        } else {
            if crate::mission::script::on47() && self.t % 15.0 < 1.6 { log::info!("BOT47 {:.1}s no stall: target {:?} ppos ({:.0},{:.0},{:.0}) car {} markers {}/{}", self.t, target, ppos.x, ppos.y, ppos.z, app.player.in_vehicle(), view.npc_markers.len(), view.veh_markers.len()); }
            self.stall47 = None;
        }
        // mission37: an entrance trigger (vk09_penthouse_entrance, inside the tower) is reached on foot: an in-car
        // teleport there drags the car out of vk09_parking_lot1 (parking_exit disables the entrance again).
        if crate::mission::script::on37() && app.player.in_vehicle() && let Some(p) = target
            && !(crate::mission::script::on50() && script.exit_watched_near50(ppos)) // mission50: lc04 truck to the factory gate
            && (defs.triggers.iter().any(|(n, t)| n.contains("entrance") && script.trigger_enabled(n) && defs.trigger_center(t).is_some_and(|c| (c - p).length() < 3.0))
                // the next target is a short walk away while the car sits in an enabled (vehicle) trigger: on foot,
                // the car stays inside it (vk09: parking_lot1 -> the lobby, 17 m; driving there fired parking_exit).
                || ((p - ppos).length() < 40.0 && defs.triggers.iter().any(|(n, t)| script.trigger_enabled(n) && defs.trigger_contains(t, ppos)))) {
            log::info!("BOT33 {:.1}s next target ({:.0},{:.0},{:.0}) is on foot from here: leave the car first", self.t, p.x, p.y, p.z);
            app.drive.exit(&mut app.player);
            self.settle = 1.5;
            return (false, cap);
        }
        if let Some(p) = target && (p - ppos).length() > 2.5 {
            if self.same_target_n >= 4 {
                if self.same_target_n == 4 { log::info!("BOT33 {:.1}s STUCK: target ({:.1},{:.1},{:.1}) reached 4x, nothing happened", self.t, p.x, p.y, p.z); }
                // Like the headless world: shoot the hostile mission NPCs around (one per step).
                if let Some(a) = app.mission.actors.list.iter().find(|a| a.alive && !a.follow && (a.pos - ppos).length() < 45.0) {
                    log::info!("BOT33 {:.1}s stuck -> kill nearby {} (id {})", self.t, a.name, a.id);
                    app.combat.extra_hits.push((a.id, true));
                    return (false, cap);
                }
                self.same_target_n += 1;
                return (false, cap);
            }
            let car = app.player.in_vehicle();
            // vk154 TAIL154 (#284): vk01's tail starts with a 70 m trigger round the kidnapper's car; its centre is the car itself
            // (= too close at once). A player fires it at the edge: stop 58 m short.
            let mut p = p;
            if crate::mission::script::tail154_on() {
                let q = p + Vec3::new(ppos.x - p.x, 0.0, ppos.z - p.z).normalize_or(Vec3::Z) * 58.0;
                if defs.triggers.iter().any(|(n, t)| n.ends_with("start_chase") && script.trigger_enabled(n) && defs.trigger_center(t).is_some_and(|c| (c - p).length() < 3.0) && defs.trigger_contains(t, q)) { p = q; }
            }
            self.teleport(app, p, "target");
            if !car && wants_car { // keep the 'in a vehicle' state the script may need
                let _ = app.drive.spawn_beside(&mut app.player);
                let _ = app.drive.enter(&mut app.player, 30.0);
            }
        }
        // mission40: nothing to go to (no waypoint / marker / enabled trigger near): vk09 'Find the elevator' waits for
        // the unmarked vk09_lobby_elevator1..3 to die (vk09.lua:589 vk09_elevator_death enables vk09_elevator_entrance);
        // the bot idled 517 s (job 3791). A player shoots whoever is shooting at him: kill the nearest hostile actor.
        if crate::mission::script::on40() && target.is_none() && !app.player.in_vehicle() {
            let sc = app.mission.script(); // re-fetched: `script` is gone after self.teleport(app, ..) above
            let hostile = |a: &&crate::mission::actors::Actor| a.alive && !a.follow && !a.friendly36 && !a.in_car
                && (a.aware || a.attack_on_sight) && !sc.is_some_and(|s| s.nokill50(&a.name)) && (a.pos - ppos).length() < 60.0; // mission50
            if let Some(a) = app.mission.actors.list.iter().filter(hostile).min_by(|x, y| (x.pos - ppos).length().total_cmp(&(y.pos - ppos).length())) {
                log::info!("BOT33 {:.1}s mission40 no target -> kill nearest hostile {} (id {}, {:.0} m)", self.t, a.name, a.id, (a.pos - ppos).length());
                app.combat.extra_hits.push((a.id, true));
            }
        }
        (false, cap)
    }
}

/// Same order as the headless fake world (mission/headless.rs next_target).
fn next_target(script: &crate::mission::script::MissionScript, defs: &crate::mission::defs::MissionDefs, view: &crate::mission::script::MissionView, player: Vec3, visited: &mut HashSet<String>) -> Option<Vec3> {
    let near_trigger = |visited: &mut HashSet<String>, r: f32, skip_sphere: bool| -> Option<Vec3> {
        let mut best: Option<(f32, String, Vec3)> = None;
        for (n, t) in &defs.triggers {
            if visited.contains(n) || !script.trigger_enabled(n) || n.contains("leave") || n == "vk09_penthouse_street" /* s190: only starts car chatter, led the bot 100 m away from the elevator guards */ || n.contains("gun_store") { continue; }
            if skip_sphere && matches!(t.shape, crate::mission::defs::Shape::Sphere(_)) { continue; }
            let Some(c) = defs.trigger_center(t) else { continue };
            let d = (c - player).length();
            if d < r && best.as_ref().is_none_or(|b| d < b.0) { best = Some((d, n.clone(), c)); }
        }
        let (d, n, c) = best?;
        if d < 1.0 || defs.trigger_contains(&defs.triggers[&n], player) { visited.insert(n); None } else { Some(c) }
    };
    // mission37: every enabled trigger we stand in counts as visited (vk09: at the penthouse gps the bot walked back
    // into vk09_parking_lot1, 18 m, and on to the gps again for 200 s instead of looking for the entrance).
    if crate::mission::script::on37() {
        for (n, t) in &defs.triggers { if script.trigger_enabled(n) && defs.trigger_contains(t, player) { visited.insert(n.clone()); } }
    }
    // mission39: an enabled entrance trigger close by is the real next step (vk09.lua:1245 vk09_parking_enter enables
    // vk09_penthouse_entrance (874.5,22.1,-1249.2, a 4.3 x 0.65 m box) and waits on it; the waypoint stays at
    // vk09_penthouse_gps, so the bot bounced between the gps and vk09_parking_lot1 and never walked in).
    if crate::mission::script::on39() {
        let ent = defs.triggers.iter().filter(|(n, _)| n.contains("entrance") && script.trigger_enabled(n) && !visited.contains(*n))
            .filter_map(|(_, t)| defs.trigger_center(t)).filter(|c| (*c - player).length() < 80.0)
            .min_by(|a, b| (*a - player).length().total_cmp(&(*b - player).length()));
        if let Some(c) = ent { return Some(c); }
    }
    // mission36: skip an in-game marker whose trigger the script disabled (vk09 keeps the 'Impressions' arrow after
    // the interrogation; the bot drove back there for 200 s instead of to vk09_parking_lot1).
    let live36 = |n: &String| !crate::mission::script::on36()
        || !defs.triggers.iter().any(|(tn, t)| (t.start_nav.eq_ignore_ascii_case(n) || tn.eq_ignore_ascii_case(n)) && !script.trigger_enabled(tn));
    if let Some((_, pos)) = view.ingame.iter().find(|(n, _)| live36(n)) {
        if let Some(c) = near_trigger(visited, 150.0, true) { return Some(c); }
        return Some(*pos);
    }
    if let Some((_, pos)) = &view.waypoint {
        // mission35: lc02's gps sits 193 m from the factory sphere centre (r 150): look further when nothing is near.
        if (*pos - player).length() < 4.0 && let Some(c) = near_trigger(visited, 40.0, false).or_else(|| near_trigger(visited, 400.0, false)) { return Some(c); }
        return Some(*pos);
    }
    // mission47: lc09 'Find and kill Angelo' - lc09_angelo_start (enabled, no marker) lies further than 60 m from the
    // mansion gate trigger; the bot idled 380 s (job 5433). Look up to 250 m when nothing is near.
    near_trigger(visited, 60.0, false).or_else(|| if crate::mission::script::on47() { near_trigger(visited, 250.0, false) } else { None })
}
