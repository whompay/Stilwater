// SPDX-License-Identifier: Apache-2.0
//! qa19: `STILWATER_QA_LIVE=<secs>` independent QA run in the NORMAL game loop (app.rs).
//! Only drives input and captures; no gameplay change. Walk mode on at the start position,
//! waits for traffic (max 20 s), then follows a route: `STILWATER_QA_ROUTE` =
//! `walk` (default: stand 3 s, walk forward, slow turns left/right, short run), `spin`
//! (stand, camera yaw +30 deg/s: radar rotation check) or `stand`
//! (player still, camera keeps the start look - watch traffic/peds).
//! Every `STILWATER_QA_EVERY` s (default 3) a screenshot `out/<tag>_<nn>.png`
//! (`STILWATER_QA_TAG`, default qa19) with the HUD, and a log line with the player position,
//! peds within 25 m and cars within 40 m. At the end: frame time avg / p99 / worst
//! (offscreen + readback every frame, so fps is a lower bound; use STILWATER_PERF_LIVE for clean fps).

use std::collections::HashSet;
use winit::keyboard::KeyCode;

/// mission126 #138 QA: ROUTE=wheelcar138 asks the app for one F press (veh_enter::toggle_nearest53, the real key path).
pub static QA_ENTER138: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// follow128 #62 QA: ROUTE=car62 asks the app to spawn the default car beside the player (Drive::spawn_beside, not entered).
/// world137 #184 QA: the mission bot asks for one pause-map session now (pause_frame shots p1..p6, then resume).
pub static PZ137: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PZ137_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PZ137_N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub static QA_SPAWN62: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// aim126 #145 QA: ROUTE=crate145 asks the app to spawn a car at (spot, yaw) and put the player in it.
pub static QA_CAR145: std::sync::Mutex<Option<(glam::Vec3, f32)>> = std::sync::Mutex::new(None);
/// crash132 QA (#174, ROUTE=crash132): (spot, yaw, kind 1 = parked bike / 2 = parked car) the app spawns as the obstacle.
/// life150 QA (#247 #223): the app keeps the nearest ambient ped standing here (ROUTE=crash132 + STILWATER_CRASH150_PED).
pub static QA_PED150: std::sync::Mutex<Option<glam::Vec3>> = std::sync::Mutex::new(None);
/// life150 QA (#223 FLOAT150): (spot, push dir) the app puts the nearest ambient ped there and kills him (body on a car roof).
pub static QA_ROOF150: std::sync::Mutex<Option<(glam::Vec3, glam::Vec3)>> = std::sync::Mutex::new(None);
pub static QA_OBJ132: std::sync::Mutex<Option<(glam::Vec3, f32, u8)>> = std::sync::Mutex::new(None);
/// world136 QA (#123, ROUTE=punch136): attacking mission NPCs the route fights (id, pos); app.rs fills it every frame via fill136.
pub static QA_FOES136: std::sync::Mutex<Vec<(u64, glam::Vec3)>> = std::sync::Mutex::new(Vec::new());
/// world136 QA: number of mission NPCs (0 = the mission has not spawned its cast yet).
pub static QA_NPCS136: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// world136 QA: ROUTE=punch136 is on.
pub fn punch136() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_QA_LIVE").is_ok() && std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "punch136"))
}

/// world136 QA (#123): app.rs, every frame with ROUTE=punch136: foes = alive + aware mission NPCs whose name starts with
/// STILWATER_QA_PUNCH136 (default tss01_thug). Every 2 s a log of every alive mission NPC within 40 m of the player (the crowd check).
pub fn fill136(list: &[crate::mission::actors::Actor], me: glam::Vec3, hp: f32, dt: f32) {
    static PRE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let pre = PRE.get_or_init(|| std::env::var("STILWATER_QA_PUNCH136").unwrap_or_else(|_| "tss01_thug".into()).trim().to_ascii_lowercase());
    let foes: Vec<(u64, glam::Vec3)> = list.iter().filter(|a| a.alive && a.aware && !a.follow && !a.in_car && a.name.to_ascii_lowercase().starts_with(pre.as_str())).map(|a| (a.id, a.pos)).collect();
    static T: std::sync::Mutex<f32> = std::sync::Mutex::new(0.0);
    if let Ok(mut t) = T.lock() {
        let b = *t;
        *t += dt;
        if (*t / 2.0) as i32 != (b / 2.0) as i32 {
            let near: Vec<String> = list.iter().filter(|a| a.alive && a.pos.distance(me) < 40.0).map(|a| format!("{}{}{} {:.0}m", a.name, if a.released { " rel" } else { "" }, if a.aware { " aw" } else { "" }, a.pos.distance(me))).collect();
            log::info!("punch136 qa: t {:.1} hp {:.0}% foes {} | mission npcs alive {} of {}, within 40 m {} [{}]", *t, hp * 100.0, foes.len(), list.iter().filter(|a| a.alive).count(), list.len(), near.len(), near.join(", "));
        }
    }
    if let Ok(mut f) = QA_FOES136.lock() { *f = foes; }
    QA_NPCS136.store(list.len(), std::sync::atomic::Ordering::Relaxed);
}

#[derive(Default)]
pub struct Live {
    secs: Option<f32>,
    init: bool,
    fly: f32,
    t: f32,
    every: f32,
    shots: u32,
    tag: String,
    stand: bool,
    spin: bool,
    look: Option<(f32, f32)>,
    wait: f32,
    dts: Vec<f32>,
    pedcam: Option<glam::Vec3>, // qa20: ROUTE=pedcam: fly camera follows the nearest ped 4 m away (animation close-ups), re-targets every 6 s
    face55: glam::Vec3, // render55: smoothed walking direction of the pedcam target (PEDCAM_FACE)
    cops47: bool, // sr2peds47: PEDCAM_COPS target is a cop-car driver this frame
    pedcam_on: bool,
    hit150: f32, // life150 QA: route time the car reached the staged ped (0 = not yet)
    reached132: bool, // crash132 QA: target speed reached (coasting)
    parkcam: Option<(usize, glam::Vec3)>, // crowd24: ROUTE=parkcam: fly camera on the parked cars (curb / wheel close-ups), next car every 4 s
    parkcam_on: bool,
    bikecam: Option<usize>, // biketraffic43: ROUTE=bikecam: fly camera chases traffic motorbike k, next every 5 s
    car138_in: Option<f32>, // mission126 #138: when the player sat in the car (Q held again +1.5..+4.0 s = radial in a vehicle)
    car138_at: Option<f32>, // mission126 #138: when the player was put beside a car
    car138: bool, // mission126 #138: ROUTE=wheelcar138 = ROUTE=wheel + at 4.0 s put beside the nearest standing car, 5.0 s F (enter), shots to 12 s
    wheel: bool, // qa20: ROUTE=wheel: stand, hold Q 4..8 s (weapon wheel), shots every 0.5 s in the window
    pz: Option<(f32, f32, Vec<glam::Vec3>, Vec<glam::Vec3>)>, // pause29: QA_PAUSE (map clock, last step, car + ped positions at open)
    pz_done: bool,
    drivefly: bool, // load30: ROUTE=drivefly: free camera at car speed (STILWATER_QA_SPEED m/s, default 25) along STILWATER_QA_PATH "x,z;x,z;.." (else straight ahead), streaming check
    path: Vec<(f32, f32)>,
    leg: usize,
    chase: Option<(glam::Vec3, f32)>,
    pend136: Option<String>, // play129 #136: capture label requested by ROUTE=aim136
    tgt136: Option<glam::Vec3>, // play129 #136: last aimed ped position // peds35: ROUTE=pedchase: (ped being run at, since t)
    hit136: f32, // world136 #123: ROUTE=punch136 last LMB press (qa t)
    last136: f32, // world136 #123: ROUTE=punch136 last qa t with a foe
}

/// play145 QA: the run's clock (ms), 0 before it starts.
pub static QA_T145: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// play145 QA (#238): STILWATER_JUMP145_QA="1.0,2.5,2.8" = press jump at these run times; true on the frame a time passes.
pub fn jump145_qa() -> bool {
    static AT: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
    static LAST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let at = AT.get_or_init(|| std::env::var("STILWATER_JUMP145_QA").unwrap_or_default().split(',').filter_map(|v| v.trim().parse::<f32>().ok()).map(|v| (v * 1000.0) as u32).collect());
    if at.is_empty() { return false; }
    let now = QA_T145.load(std::sync::atomic::Ordering::Relaxed);
    let last = LAST.swap(now, std::sync::atomic::Ordering::Relaxed);
    at.iter().any(|a| last < *a && now >= *a)
}

impl Live {
    pub fn running(&self) -> bool {
        self.secs.is_some() || std::env::var("STILWATER_QA_LIVE").is_ok()
    }

    /// Returns (run over, screenshot label this frame).
    pub fn frame(&mut self, dt: f32, blocked: bool, keys: &mut HashSet<KeyCode>, player: &mut crate::player::Player, camera: &mut sr_render::FlyCamera, traffic: &crate::traffic::TrafficRuntime, peds: &crate::peds::Peds) -> (bool, Option<String>) {
        if !self.init {
            self.init = true;
            self.secs = std::env::var("STILWATER_QA_LIVE").ok().and_then(|v| v.trim().parse().ok());
            self.every = std::env::var("STILWATER_QA_EVERY").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(3.0);
            self.tag = std::env::var("STILWATER_QA_TAG").unwrap_or_else(|_| "qa19".into());
            self.stand = std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "stand");
            self.spin = std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "spin");
            self.wheel = std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "wheel"); // qa20
            if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "wheelcar138") { self.wheel = true; self.car138 = true; } // mission126 #138
            if self.wheel { self.stand = true; }
            self.pedcam_on = std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "pedcam"); // qa20 // stand still, camera turns 30 deg/s (radar bearing check)
            self.parkcam_on = std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "parkcam"); // crowd24
            if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "bikecam") { self.bikecam = Some(usize::MAX); } // biketraffic43
            self.drivefly = std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "drivefly"); // load30
            self.path = std::env::var("STILWATER_QA_PATH").unwrap_or_default().split(';').filter_map(|p| { let mut it = p.split(','); Some((it.next()?.trim().parse().ok()?, it.next()?.trim().parse().ok()?)) }).collect(); // load30
            if let Some(s) = self.secs {
                log::info!("qa19 live: {s} s route {}", if self.stand { "stand" } else { "walk" });
                let hard = s as u64 + 90;
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(hard));
                    log::error!("qa19 live: watchdog exit");
                    crate::exit147(4);
                });
            }
        }
        let Some(end) = self.secs else { return (false, None) };
        if self.look.is_none() { self.look = Some((camera.yaw_deg, camera.pitch_deg)); }
        if self.pedcam_on { return self.pedcam_frame(dt, blocked, end, camera, traffic, peds); } // qa20
        if self.parkcam_on { return self.parkcam_frame(dt, blocked, end, camera); } // crowd24
        if self.bikecam.is_some() { return self.bikecam_frame(dt, blocked, end, camera); } // biketraffic43
        if !blocked && !player.active && !self.drivefly && !std::env::var("STILWATER_QA_FLY").is_ok_and(|v| !v.is_empty() && v != "0") { // spawn20: QA_FLY=1 keeps the free camera (user's fly-cam repro)
            self.fly += dt;
            if self.fly > 1.0 {
                player.toggle(camera);
                self.fly = 0.0;
                log::info!("qa19 live: walk mode on");
            }
            return (false, None);
        }
        if blocked { return (false, None); }
        if traffic.director.cars.is_empty() && self.wait < 20.0 { self.wait += dt; return (false, None); }
        if self.t == 0.0 { log::info!("qa19 live: clock start (waited {:.1} s, cars {})", self.wait, traffic.director.cars.len()); }
        if std::env::var_os("STILWATER_QA_KEEPKEYS").is_none() { for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD, KeyCode::ShiftLeft] { keys.remove(&k); } } // coord174: KEEPKEYS=1 = the hoop QA walk: keys reach the player
        if self.wheel { keys.remove(&KeyCode::KeyQ); let q_end = if self.car138 { if sel137() > 0 { 4.0 } else { self.car138_at.map_or(30.0, |a| a + 3.0) } } else { 8.0 }; /* play137: SEL137 = no Q on foot */ if (4.0..q_end).contains(&(self.t + dt)) { keys.insert(KeyCode::KeyQ); }
            if self.car138 { if self.car138_in.is_none() && player.in_vehicle() { self.car138_in = Some(self.t); log::info!("qa138: in the vehicle at {:.1}", self.t); }
                if let Some(b) = self.car138_in && (b + 1.5..b + 4.0).contains(&(self.t + dt)) { keys.insert(KeyCode::KeyQ); } } } // qa20 (+ mission126 car138: Q held until 3 s after the car)
        let before = self.t;
        self.t += dt;
        let t = self.t;
        QA_T145.store((t * 1000.0) as u32, std::sync::atomic::Ordering::Relaxed); // play145
        // look148 (#247 QA only): STILWATER_QA148_PARK="x,z,yaw" parks a car there at 1 s (ragdoll-vs-car test needs a parked car).
        if before < 1.0 && t >= 1.0 && let Ok(v) = std::env::var("STILWATER_QA148_PARK") {
            let q: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if q.len() >= 3 && let Ok(mut c) = QA_OBJ132.lock() { *c = Some((glam::Vec3::new(q[0], player.position().y, q[1]), q[2], 2)); log::info!("look148 qa: parked car at {:.1},{:.1}", q[0], q[1]); }
        }
        if t > 2.0 { self.dts.push(dt); }
        if self.drivefly {
            // load30: car-speed free camera (streaming sees camera.pos); keeps the start height and pitch.
            let speed = std::env::var("STILWATER_QA_SPEED").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(25.0);
            if t > 2.0 {
                if let Some(&(x, z)) = self.path.get(self.leg) {
                    let d = glam::Vec2::new(x - camera.pos.x, z - camera.pos.z);
                    if d.length() < speed * dt + 1.0 { self.leg += 1; } else {
                        let want = (-d.x).atan2(-d.y).to_degrees();
                        let mut dy = (want - camera.yaw_deg) % 360.0;
                        if dy > 180.0 { dy -= 360.0; } else if dy < -180.0 { dy += 360.0; }
                        camera.yaw_deg += dy.clamp(-90.0 * dt, 90.0 * dt);
                    }
                }
                let y = camera.yaw_deg.to_radians();
                camera.pos += glam::Vec3::new(-y.sin(), 0.0, -y.cos()) * speed * dt;
                // perf48: STILWATER_PERF48_DFGROUND=1: the drivefly camera keeps its start height, so where the
                // ground rises above it (north river bank y~15 vs start y 3) it flies UNDER the terrain and the
                // lower half shows fog/sky (frame 09 "hole"). Opt-in: when nothing is below and a surface is above
                // within 20 m (= camera inside the ground), lift it 2 m above that surface.
                if std::env::var("STILWATER_PERF48_DFGROUND").as_deref() == Ok("1") && player.ground_at(camera.pos).is_none() {
                    if let Some(gy) = player.ground_at(camera.pos + glam::Vec3::Y * 17.0) { camera.pos.y = gy + 2.0; }
                }
            }
        } else if self.spin {
            if let Some((y, p)) = self.look { camera.yaw_deg = y + 30.0 * t; camera.pitch_deg = p; }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "punch136") {
            /* world136 QA (#123): ROUTE=punch136 (--mission tss01, unarmed, NO bot): the player fights the beat-down himself:
               runs (W, Shift beyond 4 m) at the nearest foe of QA_FOES136, faces him and punches with the real LMB path (QA_FIRE33)
               every 0.45 s inside 1.4 m. No foe: stand; STILWATER_QA_PUNCH136_SPIN s (default 3) after the last foe the camera turns
               20 deg/s so the churchyard crowd is seen all round. */
            let me = player.position();
            let foes = QA_FOES136.lock().map(|f| f.clone()).unwrap_or_default();
            if let Some(&(id, q)) = foes.iter().min_by(|a, b| a.1.distance(me).total_cmp(&b.1.distance(me))) {
                self.last136 = t;
                let d = glam::Vec3::new(q.x - me.x, 0.0, q.z - me.z);
                if d.length() > 1e-3 {
                    let yaw = (-d.x).atan2(-d.z);
                    camera.yaw_deg = yaw.to_degrees();
                    camera.pitch_deg = -12.0;
                    player.set_facing(yaw);
                }
                if d.length() > 1.4 {
                    keys.insert(KeyCode::KeyW);
                    if d.length() > 4.0 { keys.insert(KeyCode::ShiftLeft); }
                } else if t - self.hit136 >= 0.45 {
                    self.hit136 = t;
                    crate::combat::QA_FIRE33.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                if (t * 2.0) as i32 != (before * 2.0) as i32 { log::info!("punch136 qa: t {t:.1} foe {id} at {:.1} m ({} foes)", d.length(), foes.len()); }
            } else if self.last136 == 0.0 && QA_NPCS136.load(std::sync::atomic::Ordering::Relaxed) == 0 {
                /* mission not started yet: walk into the start marker STILWATER_QA_PUNCH136_GO "x,z" (default tss01 mission_start_tss01 727.0,67.6) */
                let g: Vec<f32> = std::env::var("STILWATER_QA_PUNCH136_GO").unwrap_or_else(|_| "727.0,67.6".into()).split(',').filter_map(|v| v.trim().parse().ok()).collect();
                if g.len() >= 2 {
                    let d = glam::Vec3::new(g[0] - me.x, 0.0, g[1] - me.z);
                    if d.length() > 0.4 {
                        camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees();
                        camera.pitch_deg = -12.0;
                        keys.insert(KeyCode::KeyW);
                    }
                    if (t * 2.0) as i32 != (before * 2.0) as i32 { log::info!("punch136 qa: t {t:.1} to the start marker {:.1} m", d.length()); }
                }
            } else {
                let spin: f32 = std::env::var("STILWATER_QA_PUNCH136_SPIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(3.0);
                if self.last136 > 0.0 && t - self.last136 > spin { camera.yaw_deg += 20.0 * dt; }
            }
        } else if self.stand {
            // gang129 QA: STILWATER_QA_GANGTP129=1 -> at t 4 s the player is placed 6 m from the nearest living street gang ped
            // (normal population, any distance) so a turf reaction can be watched where the start pos has no gang ped near.
            // =lc|vk|wr: first (t 2 s) to the middle of the biggest hood that gang owns at story start (map55 hoods), then at t 25 s
            // next to the nearest idle gang ped (the turf crowd has spawned by then).
            let tp129 = std::env::var("STILWATER_QA_GANGTP129").unwrap_or_default();
            let tp129 = tp129.trim();
            let own129: Option<u8> = match tp129 { "lc" => Some(1), "vk" => Some(2), "wr" => Some(3), _ => None };
            if let Some(o) = own129 && before < 2.0 && t >= 2.0 && let Some(hs) = crate::map55::hoods() {
                for h in hs.iter() { let n = h.ring.len().max(1) as f32; log::info!("gangtp129 qa: hood {} owner {} centre {:.0},{:.0}", h.name, h.owner0, h.ring.iter().map(|p| p[0]).sum::<f32>() / n, h.ring.iter().map(|p| p[1]).sum::<f32>() / n); }
                let area = |h: &crate::map55::Hood| h.tris.iter().map(|t| { let (a, b, c) = (h.ring[t[0] as usize], h.ring[t[1] as usize], h.ring[t[2] as usize]); ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() * 0.5 }).sum::<f32>();
                if let Some(h) = hs.iter().filter(|h| h.owner0 == o).max_by(|a, b| area(a).total_cmp(&area(b))) {
                    let n = h.ring.len().max(1) as f32;
                    let (x, z) = (h.ring.iter().map(|p| p[0]).sum::<f32>() / n, h.ring.iter().map(|p| p[1]).sum::<f32>() / n);
                    let y = [80.0f32, 60.0, 40.0, 20.0, 0.0].iter().find_map(|h| player.ground_at(glam::Vec3::new(x, *h, z))).unwrap_or(10.0);
                    player.place(glam::Vec3::new(x, y + 0.1, z), 0.0);
                    log::info!("gangtp129 qa: player to hood {} (owner {o}) centre {x:.0},{y:.1},{z:.0}", h.name);
                }
            }
            let at129 = std::env::var("STILWATER_QA_GANGTP129_AT").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(if own129.is_some() { 25.0 } else { 4.0 });
            if before < at129 && t >= at129 && (tp129 == "1" || own129.is_some()) {
                let me = player.position();
                let g = peds.gang_states128(me, 400.0);
                let n = g.iter().filter(|x| !x.3 && !x.4).min_by(|a, b| a.2.total_cmp(&b.2));
                if let Some((id, gg, d, _, _, at)) = n {
                    /* the first of 16 directions (starting toward the old player spot) with a clear static line from his chest out to 7 m
                       (14302 rk_lcd: the player stood behind a chain-link fence and every shot hit the fence) */
                    let to0 = glam::Vec3::new(me.x - at.x, 0.0, me.z - at.z).normalize_or(glam::Vec3::X);
                    let a0 = to0.x.atan2(to0.z);
                    let ph = player.physics();
                    let to = (0..16).map(|i| { let a = a0 + i as f32 * std::f32::consts::TAU / 16.0; glam::Vec3::new(a.sin(), 0.0, a.cos()) })
                        .find(|d| ph.raycast(*at + glam::Vec3::Y * 1.2, *d, 7.0).is_none() && ph.raycast(*at + glam::Vec3::Y * 0.4, *d, 7.0).is_none())
                        .unwrap_or(to0);
                    let feet = *at + to * 6.0;
                    let yaw = to.x.atan2(to.z); /* camera yaw convention as the walk route: (-d.x).atan2(-d.z), d = ped - feet = -to */
                    player.place(feet, yaw);
                    camera.yaw_deg = yaw.to_degrees();
                    self.look = Some((yaw.to_degrees(), self.look.map_or(-8.0, |l| l.1)));
                    log::info!("gangtp129 qa: {} gang peds within 400 m; player placed 6 m from ped {id} (gang {gg}, was {d:.1} m) at {feet:.1}", g.len());
                } else { log::info!("gangtp129 qa: no living idle street gang ped within 400 m ({} total)", g.len()); }
            }
            if let Some((y, p)) = self.look { camera.yaw_deg = crate::police::qa_look40().or_else(crate::mission::actors::qa_look108).unwrap_or(y); camera.pitch_deg = p; } // police40: QA look at a boarding cop // follow108: or at the QA follower
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "reload33") {
            // anim33: ROUTE=reload33 (start with --give glock): stand 0-2, walk (Alt+W) 2-6 reload at 3,
            // run (W) 6-10 reload at 7, sprint (W+Shift) 10-15 reload at 11.5, stand 15-17 reload at 15.5,
            // run 17-21: fire at 17.5 then reload at 18.2 (weapon-up strafe), stop.
            if let Some((y, p)) = self.look { camera.yaw_deg = y; camera.pitch_deg = p; }
            if (2.0..15.0).contains(&t) || (17.0..21.0).contains(&t) { keys.insert(KeyCode::KeyW); }
            if (2.0..6.0).contains(&t) { keys.insert(KeyCode::AltLeft); } else { keys.remove(&KeyCode::AltLeft); }
            if (10.0..15.0).contains(&t) { keys.insert(KeyCode::ShiftLeft); }
            for at in [3.0f32, 7.0, 11.5, 15.5, 18.2] {
                if before < at && t >= at { crate::combat::QA_RELOAD33.store(true, std::sync::atomic::Ordering::Relaxed); log::info!("anim33 qa: reload at {at}"); }
            }
            if before < 17.5 && t >= 17.5 { crate::combat::QA_FIRE33.store(true, std::sync::atomic::Ordering::Relaxed); log::info!("anim33 qa: fire"); }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "exp132") {
            /* phys132 QA (#165 car explosion LOOK, --give rpg_launcher): camera fixed at --look; at 1 s a parked car (QA145 spawn, not
               entered) STILWATER_EXP132_D m (default 17) ahead along the look; destroyed at 3.0 s (drive.rs QA_KILL132: hp -> 0 = the normal vehicle explosion path). */
            if let Some((y, p)) = self.look { camera.yaw_deg = y; camera.pitch_deg = p; }
            if before < 1.0 && t >= 1.0 && let Some((y, _)) = self.look {
                let d: f32 = std::env::var("STILWATER_EXP132_D").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(17.0);
                let yr = y.to_radians();
                let at = player.position() + glam::Vec3::new(-yr.sin(), 0.0, -yr.cos()) * d;
                if let Ok(mut c) = QA_CAR145.lock() { *c = Some((at, yr + std::f32::consts::FRAC_PI_2)); }
                log::info!("phys132 exp132 qa: parked car {d} m ahead at {at:.1}");
            }
            if before < 3.0 && t >= 3.0 { crate::drive::QA_KILL132.store(true, std::sync::atomic::Ordering::Relaxed); log::info!("phys132 exp132 qa: destroy the parked car"); }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "crash132") {
            /* crash132 QA (#174 LOOK): STILWATER_QA145 "x,z,yaw" = start; at 1 s the player's car there (entered) and, with
               STILWATER_CRASH132_QA=bike|car, a parked obstacle side-on STILWATER_CRASH132_D m (default 30) straight ahead; W from 2.5 s
               held whenever the car is below STILWATER_CRASH132_V m/s (default 13.9 = 50 km/h: cruise). Car speed logged every 0.1 s. */
            if before < 1.0 && t >= 1.0 {
                let q: Vec<f32> = std::env::var("STILWATER_QA145").unwrap_or_else(|_| "508.8,394,3.14159".into()).split(',').filter_map(|v| v.trim().parse().ok()).collect();
                if q.len() >= 3 {
                    let start = glam::Vec3::new(q[0], player.position().y, q[1]);
                    if let Ok(mut c) = QA_CAR145.lock() { *c = Some((start, q[2])); }
                    let kind = match std::env::var("STILWATER_CRASH132_QA").unwrap_or_default().trim() { "bike" => 1u8, "car" => 2, _ => 0 };
                    let d: f32 = std::env::var("STILWATER_CRASH132_D").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(30.0);
                    let off: f32 = std::env::var("STILWATER_CRASH132_OFF").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0); // sideways offset (off-centre hit)
                    let at = start + glam::Vec3::new(q[2].sin(), 0.0, q[2].cos()) * d + glam::Vec3::new(q[2].cos(), 0.0, -q[2].sin()) * off;
                    if kind > 0 && let Ok(mut c) = QA_OBJ132.lock() { *c = Some((at, q[2] + std::f32::consts::FRAC_PI_2, kind)); }
                    log::info!("crash132 qa: start {start:.1} yaw {:.2}, obstacle kind {kind} at {at:.1}", q[2]);
                }
            }
            for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD] { keys.remove(&k); }
            let me = player.position();
            let ph = player.physics();
            let car = ph.vehicle_ids().filter_map(|v| ph.vehicle(v)).min_by(|a, b| a.sim.position.distance_squared(me).total_cmp(&b.sim.position.distance_squared(me)));
            let (sp, cp) = car.map_or((0.0, me), |c| (c.sim.velocity.length(), c.sim.position));
            let vmax: f32 = std::env::var("STILWATER_CRASH132_V").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(13.9);
            if t >= 2.5 && player.in_vehicle() {
                if sp < vmax { keys.insert(KeyCode::KeyW); } else if !self.reached132 { self.reached132 = true; log::info!("crash132 qa: {sp:.1} m/s reached at {t:.1} s, cruising"); }
            }
            /* life150 (#247 #223 QA): STILWATER_CRASH150_PED="along,side" = a ped held standing there (m from the start, side = right of
               the heading) until the car is 4 m away; STILWATER_CRASH150_CAM="along,side,up" = fixed render camera relative to him,
               looking 1.5 m past him; a shot every STILWATER_CRASH150_EVERY s (default 0.1) for 2.5 s from 6 m before the contact. */
            if let Ok(v) = std::env::var("STILWATER_CRASH150_PED") {
                let pp: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                let q: Vec<f32> = std::env::var("STILWATER_QA145").unwrap_or_default().split(',').filter_map(|v| v.trim().parse().ok()).collect();
                if pp.len() >= 2 && q.len() >= 3 && t > 1.5 {
                    let (fw, rt) = (glam::Vec3::new(q[2].sin(), 0.0, q[2].cos()), glam::Vec3::new(-q[2].cos(), 0.0, q[2].sin()));
                    let flat = glam::Vec3::new(q[0], 0.0, q[1]) + fw * pp[0] + rt * pp[1];
                    let y = player.physics().raycast_static(glam::Vec3::new(flat.x, me.y + 2.5, flat.z), glam::Vec3::NEG_Y, 8.0).map_or(me.y, |h| h.point.y);
                    let at = glam::Vec3::new(flat.x, y, flat.z);
                    let gap = (at - cp).with_y(0.0).dot(fw);
                    let roof = std::env::var("STILWATER_CRASH150_ROOF").is_ok_and(|v| v.trim() == "1");
                    if roof && before < 2.2 && t >= 2.2 && let Ok(mut c) = QA_ROOF150.lock() {
                        let ry = player.physics().raycast(glam::Vec3::new(flat.x, me.y + 2.6, flat.z), glam::Vec3::NEG_Y, 8.0).map_or(y, |h| h.point.y);
                        *c = Some((glam::Vec3::new(flat.x, ry, flat.z), rt * 0.2)); log::info!("life150 qa: body on the roof {ry:.2} (ground {y:.2})");
                    }
                    if !roof && let Ok(mut c) = QA_PED150.lock() { *c = (self.hit150 == 0.0 && gap > 4.0).then_some(at); }
                    if self.hit150 == 0.0 && t > 2.5 && gap < 6.0 { self.hit150 = t; log::info!("life150 qa: car {gap:.1} m before the ped at {t:.2} speed {sp:.1}"); }
                    let cv: Vec<f32> = std::env::var("STILWATER_CRASH150_CAM").unwrap_or_else(|_| "1,7,1.8".into()).split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    if cv.len() >= 3 && let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() {
                        let cam = at + fw * cv[0] + rt * cv[1] + glam::Vec3::Y * cv[2];
                        let l = (at + fw * 1.5 + glam::Vec3::Y * 0.7) - cam;
                        *c = Some((cam, (-l.x).atan2(-l.z).to_degrees(), (l.y / l.length().max(1e-3)).asin().to_degrees()));
                    }
                    if self.hit150 > 0.0 {
                        let ev: f32 = std::env::var("STILWATER_CRASH150_EVERY").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.1);
                        let (a, b) = (before - self.hit150, t - self.hit150);
                        let ev = if b > 2.5 { 1.0 } else { ev };
                        if b < 6.0 && (a / ev).floor() != (b / ev).floor() { self.pend136 = Some(format!("{}_h{:03.0}", self.tag, b * 100.0)); }
                    }
                    if t >= 2.5 && self.hit150 > 0.0 && std::env::var("STILWATER_CRASH150_BRAKE").is_ok_and(|v| v.trim() == "1") { keys.remove(&KeyCode::KeyW); keys.insert(KeyCode::KeyS); }
                }
            }
            if t >= 2.5 && (t * 10.0).floor() != (before * 10.0).floor() { log::info!("crash132 qa: t {t:.1} speed {sp:.2} m/s pos {cp:.1}"); }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "drive147") {
            // drive147 (#263 / #266): at 1 s a car at STILWATER_QA145 "x,z,yaw" with the player in it; W from 2.5 s while below
            // STILWATER_QA147_V m/s (default no cap); NO mouse (the game's chase camera); STILWATER_QA147_BACK=t turns the camera 180 deg
            // once at t (= a mouse look back, the chase hold then keeps it 3 s).
            if before < 1.0 && t >= 1.0 {
                let q: Vec<f32> = std::env::var("STILWATER_QA145").unwrap_or_else(|_| "243,-57,-2.286".into()).split(',').filter_map(|v| v.trim().parse().ok()).collect();
                if q.len() >= 3 { if let Ok(mut c) = QA_CAR145.lock() { *c = Some((glam::Vec3::new(q[0], player.position().y, q[1]), q[2])); } }
            }
            for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD] { keys.remove(&k); }
            let me = player.position();
            let ph = player.physics();
            let sp = ph.vehicle_ids().filter_map(|v| ph.vehicle(v)).min_by(|a, b| a.sim.position.distance_squared(me).total_cmp(&b.sim.position.distance_squared(me))).map_or(0.0, |c| c.sim.velocity.length());
            let vmax: f32 = std::env::var("STILWATER_QA147_V").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.0e9);
            // s190: STILWATER_QA190_KEYS="2.5-6:w,6-8:wa_" holds those keys in those seconds instead of the plain W (_ = Space handbrake), logs speed / heading
            if let Ok(list) = std::env::var("STILWATER_QA190_KEYS") {
                keys.remove(&KeyCode::Space);
                for (r, ks) in list.split(',').filter_map(|e| e.split_once(':')) {
                    let Some((x, y)) = r.split_once('-').and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))) else { continue };
                    if !(x..y).contains(&t) || !player.in_vehicle() { continue; }
                    for c in ks.chars() { keys.insert(match c { 'w' => KeyCode::KeyW, 'a' => KeyCode::KeyA, 's' => KeyCode::KeyS, 'd' => KeyCode::KeyD, _ => KeyCode::Space }); }
                }
                if (t * 4.0).floor() != (before * 4.0).floor() && let Some(c) = ph.vehicle_ids().filter_map(|v| ph.vehicle(v)).min_by(|a, b| a.sim.position.distance_squared(me).total_cmp(&b.sim.position.distance_squared(me))) {
                    let (f, r) = (c.sim.rotation * glam::Vec3::Z, c.sim.rotation * glam::Vec3::X);
                    log::info!("drive190 qa: t {t:.2} kmh {:.0} slip {:.0} deg yaw {:.0} turn {:.0} deg/s up {:.2} pos {:.1}", sp * 3.6, c.sim.velocity.dot(r).atan2(c.sim.velocity.dot(f)).to_degrees(), f.x.atan2(f.z).to_degrees(), c.sim.angular_velocity.y.to_degrees(), (c.sim.rotation * glam::Vec3::Y).y, c.sim.position);
                }
            } else
            if t >= 2.5 && player.in_vehicle() && sp < vmax { keys.insert(KeyCode::KeyW); }
            if let Some(b) = std::env::var("STILWATER_QA147_BACK").ok().and_then(|v| v.trim().parse::<f32>().ok()) && before < b && t >= b { camera.yaw_deg = (camera.yaw_deg + 180.0).rem_euclid(360.0); log::info!("drive147 qa: look back at {t:.1} speed {sp:.1}"); }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "enter147") {
            // drive147 (#261): at 1 s a parked car at STILWATER_QA147_CAR "x,z,yaw" (default 243,-57,-2.286); at 2 s the player is put
            // STILWATER_QA147_D m (default 3) from the car's centre line on side STILWATER_QA147_SIDE (+1 driver / -1 far side), facing the
            // car (camera behind him); at 2.6 s F (the real key path). Shots every STILWATER_QA_EVERY.
            let q: Vec<f32> = std::env::var("STILWATER_QA147_CAR").unwrap_or_else(|_| "243,-57,-2.286".into()).split(',').filter_map(|v| v.trim().parse().ok()).collect();
            if q.len() >= 3 {
                let at = glam::Vec3::new(q[0], player.position().y, q[1]);
                if before < 1.0 && t >= 1.0 && let Ok(mut c) = QA_OBJ132.lock() { *c = Some((at, q[2], 2)); log::info!("drive147 qa: parked car at {at:.1} yaw {:.2}", q[2]); }
                if before < 2.0 && t >= 2.0 {
                    let d: f32 = std::env::var("STILWATER_QA147_D").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(3.0);
                    let side: f32 = std::env::var("STILWATER_QA147_SIDE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.0);
                    let x = glam::Vec3::new(q[2].cos(), 0.0, -q[2].sin()) * side;
                    let pp = at + x * d;
                    let py = player.physics().raycast_static(pp + glam::Vec3::Y * 3.0, glam::Vec3::NEG_Y, 8.0).map_or(at.y, |h| h.point.y);
                    let fac = x.x.atan2(x.z); // facing the car (forward = -sin, -cos)
                    player.place(glam::Vec3::new(pp.x, py + 0.05, pp.z), fac);
                    camera.yaw_deg = fac.to_degrees();
                    log::info!("drive147 qa: player {d} m side {side:+} at {pp:.1}");
                }
                if before < 2.6 && t >= 2.6 { QA_ENTER138.store(true, std::sync::atomic::Ordering::Relaxed); log::info!("drive147 qa: F at {t:.1}"); }
            }
            for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD] { keys.remove(&k); }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "crate145") {
            // aim126 (#145): at 1 s a car at STILWATER_QA145 "x,z,yaw" (default the docks 508.8,394 heading -Z at the
            // 5_CrateShippingC47-49 stack) with the player in it; W 2.5-6 s (drive into the crates), camera look fixed.
            if let Some((y, p)) = self.look { camera.yaw_deg = y; camera.pitch_deg = p; }
            if before < 1.0 && t >= 1.0 {
                let q: Vec<f32> = std::env::var("STILWATER_QA145").unwrap_or_else(|_| "508.8,394,3.14159".into()).split(',').filter_map(|v| v.trim().parse().ok()).collect();
                if q.len() >= 3 { if let Ok(mut c) = QA_CAR145.lock() { *c = Some((glam::Vec3::new(q[0], player.position().y, q[1]), q[2])); } }
            }
            for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD] { keys.remove(&k); }
            if (2.5..6.0).contains(&t) { keys.insert(KeyCode::KeyW); }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "aim136") {
            // play129 #136/#143: ROUTE=aim136 (--give glock): stand; phases of 5 s from 2 s, one per STILWATER_QA_AIM136 distance
            // (default "5,15,30" m): camera on the chest (+1.2 m) of the ped nearest that distance (then followed), fire at +2.0 / +3.5 s,
            // a capture on the fire frame and +0.12 s (bullet hit / flinch). Shot vs crosshair: STILWATER_AIM136_LOG=1 (combat.rs).
            let ds: Vec<f32> = std::env::var("STILWATER_QA_AIM136").unwrap_or_else(|_| "5,15,30".into()).split(',').filter_map(|v| v.trim().parse().ok()).collect();
            let ph = ((t - 2.0) / 5.0).floor() as i32;
            if t >= 2.0 && (ph as usize) < ds.len() {
                let want = ds[ph as usize];
                let pk = (t - 2.0) - ph as f32 * 5.0;
                let pb = (before - 2.0) - ph as f32 * 5.0;
                let me = player.position();
                if pb < 0.0 { self.tgt136 = None; }
                let pick = match self.tgt136 {
                    Some(l) => peds.positions().into_iter().filter(|q| q.distance(l) < 2.0).min_by(|a, b| a.distance(l).total_cmp(&b.distance(l))),
                    None => peds.positions().into_iter().filter(|q| q.distance(me) > 2.0 && (q.y - me.y).abs() < 3.0 && player.physics().raycast_static(camera.pos, *q + glam::Vec3::Y * 1.2 - camera.pos, q.distance(camera.pos)).is_none())
                        .min_by(|a, b| (a.distance(me) - want).abs().total_cmp(&(b.distance(me) - want).abs())),
                };
                if let Some(q) = pick {
                    self.tgt136 = Some(q);
                    let d = (q + glam::Vec3::Y * 1.2) - camera.pos;
                    camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees();
                    camera.pitch_deg = d.y.atan2(glam::Vec2::new(d.x, d.z).length()).to_degrees();
                    if crate::combat::reticle_up134() > 0.0 { camera.pitch_deg -= crate::combat::AIM134_ELEVATION.to_degrees(); } // aim134: put the retail (raised) reticle on the chest
                    for f in [2.0f32, 3.5] {
                        if pb < f && pk >= f {
                            crate::combat::QA_FIRE33.store(true, std::sync::atomic::Ordering::Relaxed);
                            log::info!("aim136 qa: fire at ped {:.1} m (wanted {want}) at {q:.1}", q.distance(me));
                            self.pend136 = Some(format!("{}_d{want:.0}_{f:.1}_a", self.tag));
                        }
                        if pb < f + 0.12 && pk >= f + 0.12 { self.pend136 = Some(format!("{}_d{want:.0}_{f:.1}_b", self.tag)); }
                    }
                } else if std::env::var("STILWATER_QA_AIM136_FREE").is_ok_and(|v| v.trim() == "1") {
                    /* play131b QA (#55/#100 interiors): no ped - fire at the --look direction and capture anyway */
                    if let Some((y, p)) = self.look { camera.yaw_deg = y; camera.pitch_deg = p; }
                    for f in [2.0f32, 3.5] {
                        if pb < f && pk >= f {
                            crate::combat::QA_FIRE33.store(true, std::sync::atomic::Ordering::Relaxed);
                            log::info!("aim136 qa: free fire (no ped for {want} m)");
                            self.pend136 = Some(format!("{}_d{want:.0}_{f:.1}_a", self.tag));
                        }
                        if pb < f + 0.12 && pk >= f + 0.12 { self.pend136 = Some(format!("{}_d{want:.0}_{f:.1}_b", self.tag)); }
                        /* play136 DRAW136 QA: STILWATER_QA_DRAW136=1 = more captures after the press (raise / weapon raised / recoil) */
                        if std::env::var("STILWATER_QA_DRAW136").is_ok_and(|v| v.trim() == "1") { for (k, o) in [0.03f32, 0.06, 0.09, 0.15, 0.2, 0.3, 0.45].iter().enumerate() { if pb < f + o && pk >= f + o { self.pend136 = Some(format!("{}_d{want:.0}_{f:.1}_c{k}", self.tag)); } } }
                    }
                } else if pb < 0.0 {
                    log::info!("aim136 qa: no visible ped for {want} m");
                }
            }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "gun167") {
            // gunfloor167 (#294 USER s167 'gun not in the hand, maybe only after shooting'): ROUTE=gun167 (--give <weapon>): stand 0-4,
            // 3 shots at 4.0 / 4.5 / 5.0, stand 5-11 (ready hold -> lowered), WALK (Alt+W) 11-14, RUN (W) 14-17, SPRINT (W+Shift) 17-20,
            // stand 20-23, RUN 23-29 with one shot at 24.0, stand 29-32. Camera look fixed.
            if let Some((y, p)) = self.look { camera.yaw_deg = y; camera.pitch_deg = p; }
            for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD, KeyCode::ShiftLeft, KeyCode::AltLeft] { keys.remove(&k); }
            if (11.0..20.0).contains(&t) || (23.0..29.0).contains(&t) { keys.insert(KeyCode::KeyW); }
            if (11.0..14.0).contains(&t) { keys.insert(KeyCode::AltLeft); }
            if (17.0..20.0).contains(&t) { keys.insert(KeyCode::ShiftLeft); }
            for f in [4.0f32, 4.5, 5.0, 24.0] { if before < f && t >= f { crate::combat::QA_FIRE33.store(true, std::sync::atomic::Ordering::Relaxed); log::info!("gun167 qa: fire at {f}"); } }
            // vis170 QA: STILWATER_QA_FLASH170=1 = captures 0.03 / 0.06 / 0.10 s after each shot (muzzle-flash light lives 0.1 s, NIGHTLIGHT169 proof)
            if std::env::var("STILWATER_QA_FLASH170").is_ok_and(|v| v.trim() == "1") {
                for f in [4.0f32, 4.5, 5.0, 24.0] { for o in [0.03f32, 0.06, 0.10] { if before < f + o && t >= f + o { self.pend136 = Some(format!("{}_fl{:.1}_{:02.0}", self.tag, f, o * 100.0)); } } }
            }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "fire144") {
            // aim126 (#144): ROUTE=fire144 (--give glock): stand 0-2, RUN back (S) 2-6, RUN back-right (S+D) 6-9, WALK back (Alt+S)
            // 9-12, RUN right (D) 12-14; one shot every 0.4 s from 1.1 to 14 (camera look fixed).
            if let Some((y, p)) = self.look { camera.yaw_deg = y; camera.pitch_deg = p; }
            let ks: &[KeyCode] = match t { t if t < 2.0 => &[], t if t < 6.0 => &[KeyCode::KeyS], t if t < 9.0 => &[KeyCode::KeyS, KeyCode::KeyD], t if t < 12.0 => &[KeyCode::KeyS], t if t < 14.0 => &[KeyCode::KeyD], _ => &[] };
            for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD] { keys.remove(&k); }
            for k in ks { keys.insert(*k); }
            if (9.0..12.0).contains(&t) { keys.insert(KeyCode::AltLeft); } else { keys.remove(&KeyCode::AltLeft); }
            let k = |x: f32| ((x - 1.1) / 0.4).floor() as i32;
            if (1.1..14.0).contains(&t) && (before < 1.1 || k(t) != k(before)) { crate::combat::QA_FIRE33.store(true, std::sync::atomic::Ordering::Relaxed); }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "fire126") {
            // car125 (#126): ROUTE=fire126 (--give glock): stand 0-2, WALK (Alt) strafe left 2-5, right 5-8, back 8-11, forward-left
            // 11-14, then RUN strafe left 14-17; one shot every 0.5 s from 2.5 to 17 (camera look fixed).
            if let Some((y, p)) = self.look { camera.yaw_deg = y; camera.pitch_deg = p; }
            let ks: &[KeyCode] = match t { t if t < 2.0 => &[], t if t < 5.0 => &[KeyCode::KeyA], t if t < 8.0 => &[KeyCode::KeyD], t if t < 11.0 => &[KeyCode::KeyS], t if t < 14.0 => &[KeyCode::KeyW, KeyCode::KeyA], t if t < 17.0 => &[KeyCode::KeyA], _ => &[] };
            for k in ks { keys.insert(*k); }
            if (2.0..14.0).contains(&t) { keys.insert(KeyCode::AltLeft); } else { keys.remove(&KeyCode::AltLeft); }
            let k = |x: f32| ((x - 2.5) / 0.5).floor() as i32;
            if (2.5..17.0).contains(&t) && (before < 2.5 || k(t) != k(before)) { crate::combat::QA_FIRE33.store(true, std::sync::atomic::Ordering::Relaxed); }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "fire33") {
            // anim33: ROUTE=fire33 (--give glock): stand 0-2, run 2-12 (Shift 7-12), one shot every 0.7 s from 3 to 10.
            if let Some((y, p)) = self.look { camera.yaw_deg = y; camera.pitch_deg = p; }
            if (2.0..12.0).contains(&t) { keys.insert(KeyCode::KeyW); }
            if (7.0..12.0).contains(&t) { keys.insert(KeyCode::ShiftLeft); }
            let k = |x: f32| ((x - 3.0) / 0.7).floor() as i32;
            if (3.0..10.0).contains(&t) && (before < 3.0 || k(t) != k(before)) { crate::combat::QA_FIRE33.store(true, std::sync::atomic::Ordering::Relaxed); }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "crime33") {
            // police33: ROUTE=crime33 (--give glock): stand; from 3 s to STILWATER_QA_CRIME_END (default 12) aim the
            // camera at the nearest ped (< 30 m, from the camera) and fire every 0.8 s; then stand and watch.
            let cend = std::env::var("STILWATER_QA_CRIME_END").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(12.0);
            if (3.0..cend).contains(&t) {
                let me = player.position();
                if let Some(q) = peds.positions().iter().filter(|q| q.distance(me) < 30.0 && q.distance(me) > 1.5).min_by(|a, b| a.distance(me).total_cmp(&b.distance(me))) {
                    let d = (*q + glam::Vec3::Y * 1.0) - camera.pos;
                    camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees();
                    camera.pitch_deg = d.y.atan2(glam::Vec2::new(d.x, d.z).length()).to_degrees();
                    if std::env::var("STILWATER_QA_CRIME_AIR").is_ok_and(|v| v.trim() == "1") { camera.pitch_deg = 50.0; } // feedback55: shoot into the air (peds flee, nobody dies)
                    let k = |x: f32| ((x - 3.0) / 0.8).floor() as i32;
                    if k(t) != k(before) && k(t) % 9 == 8 { crate::combat::QA_RELOAD33.store(true, std::sync::atomic::Ordering::Relaxed); } else if before < 3.0 || k(t) != k(before) { crate::combat::QA_FIRE33.store(true, std::sync::atomic::Ordering::Relaxed); log::info!("police33 qa: fire at ped {:.1} m", q.distance(me)); }
                }
            } else if let Some((y, p)) = self.look { if t < 3.0 { camera.yaw_deg = y; camera.pitch_deg = p; } }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "pedchase") {
            // peds35: ROUTE=pedchase: from 2 s run straight at the nearest ped 1.5..30 m away (camera snaps to
            // it, re-target every 3 s), sprint in every second 4 s window. The player must never end up inside a ped.
            if t > 2.0 {
                let me = player.position();
                let npc = std::env::var("STILWATER_QA_CHASE").is_ok_and(|v| v.trim() == "npc"); // peds35: run at mission NPCs / cops instead
                let ps = if npc { crate::peds::QA_NPC35.lock().map(|v| v.clone()).unwrap_or_default() } else { peds.positions() };
                let flat = |a: glam::Vec3, b: glam::Vec3| glam::Vec2::new(a.x - b.x, a.z - b.z).length();
                let fresh = self.chase.is_none_or(|(_, s)| t - s > 3.0);
                if fresh {
                    let last = self.chase.map(|c| c.0);
                    self.chase = ps.iter().filter(|q| (1.5..if npc { 80.0 } else { 30.0 }).contains(&flat(**q, me)) && last.is_none_or(|l| flat(**q, l) > 1.0)).min_by(|a, b| flat(**a, me).total_cmp(&flat(**b, me))).map(|q| (*q, t));
                } else if let Some((c, s)) = self.chase {
                    self.chase = ps.iter().min_by(|a, b| flat(**a, c).total_cmp(&flat(**b, c))).map(|q| (*q, s)); // follow the same ped
                }
                if let Some((c, _)) = self.chase {
                    let d = glam::Vec2::new(c.x - me.x, c.z - me.z);
                    if d.length() > 0.05 { camera.yaw_deg = (-d.x).atan2(-d.y).to_degrees(); }
                    keys.insert(KeyCode::KeyW);
                    if ((t / 4.0) as i32) % 2 == 1 { keys.insert(KeyCode::ShiftLeft); }
                }
            }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "flee152") {
            /* npc152 QA (#278): the player runs away from the fighters (STILWATER_CHASE152_QA crowd fighters, else the QA_FOES136 mission
               foes): 20 s cycle: 0-7 straight away, 7-9 stands, 9-15 zigzag (+-55 deg every 1.2 s), 15-16 stands, 16-20 runs in a circle.
               Headings with a wall within 5 m are skipped. STILWATER_QA_CAM152=1: render camera 4.5 m beside the nearest fighter. */
            let me = player.position();
            let mut f = crate::chase152::QA_FIGHT.lock().map(|f| f.clone()).unwrap_or_default();
            if f.is_empty() { f = QA_FOES136.lock().map(|f| f.iter().map(|x| x.1).collect()).unwrap_or_default(); }
            let near = f.iter().copied().min_by(|a, b| a.distance(me).total_cmp(&b.distance(me)));
            if let Some(q) = near {
                if self.last136 == 0.0 { self.last136 = t; }
                let c = (t - self.last136).rem_euclid(20.0);
                let away = glam::Vec3::new(me.x - q.x, 0.0, me.z - q.z).normalize_or(glam::Vec3::X);
                let a0 = away.x.atan2(away.z);
                let run = !(7.0..9.0).contains(&c) && !(15.0..16.0).contains(&c);
                let cur = (camera.yaw_deg + 180.0).to_radians();
                let want = if (9.0..15.0).contains(&c) { a0 + if ((c / 1.2) as i32) % 2 == 0 { 0.96 } else { -0.96 } } else if c >= 16.0 { cur + 1.4 * dt } else { a0 };
                let ph = player.physics();
                let free = |a: f32| { let d = glam::Vec3::new(a.sin(), 0.0, a.cos()); [0.5f32, 1.2].iter().all(|h| ph.raycast_static(me + glam::Vec3::Y * *h, d, 5.0).is_none()) && ph.raycast_static(me + d * 4.0 + glam::Vec3::Y, glam::Vec3::NEG_Y, 2.5).is_some() };
                let h = [0.0f32, 0.35, -0.35, 0.7, -0.7, 1.05, -1.05, 1.4, -1.4, 1.75, -1.75, 2.1, -2.1, 2.6, -2.6].iter().map(|o| want + o).find(|a| free(*a)).unwrap_or(want);
                let dy = (h - cur + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                camera.yaw_deg += dy.clamp(-6.0 * dt, 6.0 * dt).to_degrees();
                camera.pitch_deg = -12.0;
                if run { keys.insert(KeyCode::KeyW); }
                if std::env::var("STILWATER_QA_CAM152").is_ok_and(|v| v.trim() == "1") && let Ok(mut vc) = crate::mission::actors::VQA_CAM124.lock() {
                    let side = glam::Vec3::new(away.z, 0.0, -away.x);
                    let mid = q + away * (me.distance(q) * 0.5).min(1.5) + glam::Vec3::Y * 0.9;
                    let cd = |s: f32| { let d = side * s; ph.raycast_static(mid, d, 4.8).map_or(4.5, |x| (x.distance - 0.3).max(0.8)) };
                    let s = if cd(1.0) >= cd(-1.0) { 1.0 } else { -1.0 };
                    let cam = mid + side * s * cd(s) + glam::Vec3::Y * 0.5;
                    let l = mid - cam;
                    *vc = Some((cam, (-l.x).atan2(-l.z).to_degrees(), (l.y / l.length().max(1e-3)).asin().to_degrees()));
                }
            } else if self.last136 == 0.0 && let Ok(g) = std::env::var("STILWATER_QA_PUNCH136_GO") { // mission: walk into the start marker first
                let g: Vec<f32> = g.split(',').filter_map(|v| v.trim().parse().ok()).collect();
                if g.len() >= 2 {
                    let d = glam::Vec3::new(g[0] - me.x, 0.0, g[1] - me.z);
                    if d.length() > 0.4 { camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees(); camera.pitch_deg = -12.0; keys.insert(KeyCode::KeyW); }
                }
            } else if let Some((y, p)) = self.look { camera.yaw_deg = y; camera.pitch_deg = p; }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "sprinttap55") {
            // feedback55: ROUTE=sprinttap55: stand 0-2, run (W) 2-14; Shift held 3-5, then TAPPED (0.1 s on / 0.15 s off)
            // 5-11, released 11-14. Logs state / clip / speed every 0.1 s (SPRINT55 check).
            if let Some((y, p)) = self.look { camera.yaw_deg = y; camera.pitch_deg = p; }
            if (2.0..14.0).contains(&t) { keys.insert(KeyCode::KeyW); }
            let tap = (5.0..11.0).contains(&t) && (t - 5.0).rem_euclid(0.25) < 0.1;
            if (3.0..5.0).contains(&t) || tap { keys.insert(KeyCode::ShiftLeft); } else { keys.remove(&KeyCode::ShiftLeft); }
            if (before * 10.0).floor() != (t * 10.0).floor() {
                if let Some(o) = player.move_output() { log::info!("feedback55 qa t {t:.1} shift {} state {:?} clip {} speed {:.2}", keys.contains(&KeyCode::ShiftLeft), o.state, o.animation.name, o.speed); }
            }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "sprint53") {
            // follow128 (#53 sprint anim LOOK): stand 0-18 s (party members walk up), then the camera turns round to look at the
            // player from the front (start look + 180) and the player runs TOWARD it (S) 18-20 s, sprints (S+Shift) 20-28 s,
            // stops: the party members sprinting behind him are in view. Shots every 0.25 s from 19 to 29 s.
            // follow129 (#53): STILWATER_QA53_SIDE=1 -> camera turned +90 and the player runs with D (across the view), so the party
            // members trailing behind him are seen from the side instead of hidden behind his body.
            let side129 = std::env::var("STILWATER_QA53_SIDE").is_ok_and(|v| v.trim() == "1"); // follow129
            if let Some((y, p)) = self.look { camera.yaw_deg = if t < 18.0 { y } else if side129 { y + 90.0 } else { y + 180.0 }; camera.pitch_deg = p; }
            if (18.0..28.0).contains(&t) { keys.insert(if side129 { KeyCode::KeyD } else { KeyCode::KeyS }); }
            if (20.0..28.0).contains(&t) { keys.insert(KeyCode::ShiftLeft); }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "car62") {
            // follow128 (#62): stand 0-18 s (party members walk up), 18 s the default car beside the player, 19 s F (get in,
            // the real key path), 27-29 s W (drive off), 29-32 s Space (stop), 33 s F (get out), stand to the end.
            // STILWATER_QA62_SHIFT=s moves every time. Camera: start look while on foot, the game's car camera in the car.
            let sh = std::env::var("STILWATER_QA62_SHIFT").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.0);
            if let Some((y, p)) = self.look && !player.in_vehicle() && t < 19.0 + sh { camera.yaw_deg = y; camera.pitch_deg = p; }
            keys.remove(&KeyCode::Space);
            /* car135 (#177 LOOK): STILWATER_QA62_RUN=s -> the player runs (W) for s seconds ending at 17.8 s, so the party members trail behind him when the car spawns */
            if let Some(run) = std::env::var("STILWATER_QA62_RUN").ok().and_then(|v| v.trim().parse::<f32>().ok()) && (17.8 + sh - run..17.8 + sh).contains(&t) { keys.insert(KeyCode::KeyW); } else if std::env::var("STILWATER_QA62_RUN").is_ok() && t < 27.0 + sh { keys.remove(&KeyCode::KeyW); }
            if before < 18.0 + sh && t >= 18.0 + sh { QA_SPAWN62.store(true, std::sync::atomic::Ordering::Relaxed); log::info!("qa62: spawn a car beside the player at t {t:.1}"); }
            for at in [19.0 + sh, 33.0 + sh] { if before < at && t >= at { QA_ENTER138.store(true, std::sync::atomic::Ordering::Relaxed); log::info!("qa62: F at t {t:.1} (in vehicle {})", player.in_vehicle()); } }
            if (27.0 + sh..29.0 + sh).contains(&t) { keys.insert(KeyCode::KeyW); }
            if (29.0 + sh..32.0 + sh).contains(&t) { keys.insert(KeyCode::Space); }
            /* car132 (#154 LOOK): STILWATER_QA62_YAW=deg[,pitch] holds the camera at that absolute yaw 19.2-27 s (get-in + party walk-up) */
            if let Ok(v) = std::env::var("STILWATER_QA62_YAW") && (19.2 + sh..27.0 + sh).contains(&t) {
                let mut it = v.split(',').filter_map(|x| x.trim().parse::<f32>().ok());
                if let Some(y) = it.next() { camera.yaw_deg = y.rem_euclid(360.0); }
                if let Some(p) = it.next() { camera.pitch_deg = p; }
            }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "fence135") {
            // climb135 FENCE135 QA: stand 0-12 s (party walks up), run W 12-14 s at the fence ahead with Space taps (climb), then
            // stand; camera yaw/pitch held from the start look (STILWATER_FOLLOW116_CAM = fixed overview camera instead).
            if let Some((y, p)) = self.look { camera.yaw_deg = y; camera.pitch_deg = p; }
            let at = std::env::var("STILWATER_QA_FENCE135_AT").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(12.0);
            if (at..at + 2.0).contains(&t) || (at + 6.0..at + 8.0).contains(&t) { keys.insert(KeyCode::KeyW); } else { keys.remove(&KeyCode::KeyW); } // then run ~8 m on
            let tap = [0.9f32, 1.2, 1.5, 1.8].iter().any(|s| before < at + *s && t >= at + *s);
            if tap { keys.insert(KeyCode::Space); log::info!("fence135 qa: Space at t {t:.2}"); } else { keys.remove(&KeyCode::Space); }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "step140") {
            // follow127 (#140): stand 0-16 s (tss02 start: Troy + Julius walk up and stop), then ONE short walk step (Alt+W 0.5 s)
            // at 16, 19 and 22 s (USER: 'one step and the followers start moving'), camera look fixed.
            if let Some((y, p)) = self.look { camera.yaw_deg = y; camera.pitch_deg = p; }
            let step = [16.0f32, 19.0, 22.0].iter().any(|s| (*s..*s + 0.5).contains(&t));
            if step { keys.insert(KeyCode::KeyW); keys.insert(KeyCode::AltLeft); } else { keys.remove(&KeyCode::KeyW); keys.remove(&KeyCode::AltLeft); }
            if step && !(before >= 16.0 && [16.0f32, 19.0, 22.0].iter().any(|s| (*s..*s + 0.5).contains(&before))) { log::info!("step140 qa: one step at t {t:.1}"); }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "line130") {
            // ally131 (#130 followers in the camera line): normal chase camera. Stand 0-16 s (party walks up), jog W 16-21 s, stop
            // 21-25 s, camera turn +70 deg at 25-25.5 s (mouse-like), jog W 25.5-30 s, stop to the end. --look only sets the start yaw.
            if let Some((y, p)) = self.look && t < 16.0 { camera.yaw_deg = y; camera.pitch_deg = p; }
            if (25.0..25.5).contains(&t) { camera.yaw_deg += 140.0 * dt; }
            if (16.0..21.0).contains(&t) || (25.5..30.0).contains(&t) { keys.insert(KeyCode::KeyW); } else { keys.remove(&KeyCode::KeyW); }
        } else if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "runaway") {
            // move29: ROUTE=runaway (one straight street, start looking along it): stand 0-2 s, run away 2-6,
            // sprint away 6-10, stop 10-12.5 (camera turns 90 deg right at 12-12.5 like a mouse turn), run
            // sideways along the street (D) 12.5-15, sprint sideways 15-17, stop 17-19.5 (camera turns another 90 deg
            // at 19-19.5), run toward the camera (S) 19.5-22, stop.
            if let Some((y, _)) = self.look {
                if (12.0..12.6).contains(&t) { camera.yaw_deg = y + 90.0 * ((t - 12.0) / 0.5).min(1.0); }
                if (19.0..19.6).contains(&t) { camera.yaw_deg = y + 90.0 + 90.0 * ((t - 19.0) / 0.5).min(1.0); }
            }
            let k = match t { t if t < 2.0 => None, t if t < 10.0 => Some(KeyCode::KeyW), t if t < 12.5 => None, t if t < 17.0 => Some(KeyCode::KeyD), t if t < 19.5 => None, t if t < 22.0 => Some(KeyCode::KeyS), _ => None };
            if let Some(k) = k { keys.insert(k); }
            if (6.0..10.0).contains(&t) || (15.0..17.0).contains(&t) { keys.insert(KeyCode::ShiftLeft); }
        } else {
            let f = t / end;
            if t > 3.0 && f < 0.92 {
                keys.insert(KeyCode::KeyW);
                if (0.30..0.40).contains(&f) { camera.yaw_deg += 8.0 * dt; }
                if (0.55..0.65).contains(&f) { camera.yaw_deg -= 8.0 * dt; }
                if (0.75..0.85).contains(&f) || std::env::var("STILWATER_QA_SPRINT").is_ok_and(|v| v == "1") { keys.insert(KeyCode::ShiftLeft); } // coord29: QA_SPRINT=1 holds Shift all route
                if std::env::var("STILWATER_QA_WALK165").is_ok_and(|v| v == "1") { keys.insert(KeyCode::AltLeft); keys.remove(&KeyCode::ShiftLeft); } // gun165 QA: slow walk (Alt) all route
            }
        }
        if self.car138 && t >= 4.0 && t < 25.0 && self.car138_at.is_none() { // mission126 #138: like the USER, radial open next to a car
            let me = player.position();
            if let Some(c) = traffic.director.cars.iter().filter(|c| !c.hijacked && !c.is_wreck() && c.sim.velocity.with_y(0.0).length() < 0.3 && c.sim.position.distance(me) < 200.0)
                .min_by(|a, b| a.sim.position.distance(me).total_cmp(&b.sim.position.distance(me))) {
                let side = (c.sim.rotation * glam::Vec3::X).with_y(0.0).normalize_or(glam::Vec3::X);
                let pp = c.sim.position + side * 2.2;
                let py = player.physics().raycast_static(pp + glam::Vec3::Y * 3.0, glam::Vec3::NEG_Y, 8.0).map_or(c.sim.position.y - 0.4, |h| h.point.y);
                player.place(glam::Vec3::new(pp.x, py + 0.05, pp.z), side.x.atan2(side.z)); // face the car
                camera.yaw_deg = side.x.atan2(side.z).to_degrees(); // look at the car (forward = -sin, -cos)
                log::info!("qa138: player beside standing car {} at {:.1?}", c.id, pp);
                self.car138_at = Some(t);
            }
        }
        if self.car138 && sel137() > 0 && let Some(a) = self.car138_at && before < a + 0.4 && t >= a + 0.4 { crate::combat::QA_SEL137.store(sel137() + 1, std::sync::atomic::Ordering::Relaxed); log::info!("qa137: number key {} on foot 0.4 s before F", sel137()); } // play137 #185
        if self.car138 && let Some(a) = self.car138_at && before < a + 0.8 && t >= a + 0.8 { QA_ENTER138.store(true, std::sync::atomic::Ordering::Relaxed); log::info!("qa138: F (enter vehicle) with the radial {}", if keys.contains(&KeyCode::KeyQ) { "held" } else { "closed" }); }
        let mut shot = self.pend136.take(); // play129
        let every = if self.wheel && (if self.car138 { self.car138_at.is_some_and(|a| t >= a - 0.5 && t < a + 7.0) || self.car138_in.is_some_and(|b| t >= b + 1.0 && t < b + if sel137() > 0 { 10.0 } else { 6.0 }) } else { (3.5..9.0).contains(&t) }) { 0.5 } else { self.every }; // qa20 (+ mission126 car138 to 12 s)
        let every = if (19.0..29.0).contains(&t) && std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "sprint53") { 0.25 } else { every }; // follow128 #53
        let every = if std::env::var("STILWATER_QA_ROUTE").is_ok_and(|v| v.trim() == "fence135") && let Some(a) = std::env::var("STILWATER_QA_FENCE135_AT").ok().and_then(|v| v.trim().parse::<f32>().ok()) && (a + 0.5..a + 14.0).contains(&t) { 0.25 } else { every }; // climb135
        // npc152: STILWATER_QA_BURST152="from,to,every" (s after the first fighter showed up) = frame sheet burst
        let every = if self.last136 > 0.0 && let Ok(v) = std::env::var("STILWATER_QA_BURST152") { let q: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect(); if q.len() >= 3 && (q[0]..q[1]).contains(&(t - self.last136)) { q[2] } else { every } } else { every };
        if (t / every) as i32 != (before / every) as i32 {
            self.shots += 1;
            shot = Some(format!("{}_{:02}", self.tag, self.shots));
            let me = if player.active { player.position() } else { camera.pos };
            let near: Vec<String> = peds.positions().iter().filter(|q| q.distance(me) < 25.0).map(|q| format!("({:.0},{:.0})", q.x - me.x, q.z - me.z)).collect();
            log::info!("qa19 live: t {:.1} shot {} pos ({:.1},{:.1},{:.1}) yaw {:.0} peds<25m {} [{}] | {}", t, self.shots, me.x, me.y, me.z, camera.yaw_deg, near.len(), near.join(" "), traffic.near_line(me));
            if self.drivefly { let c = camera.pos; log::info!("perf48 drivefly: shot {} cam ({:.1},{:.2},{:.1}) yaw {:.0} pitch {:.0} | surface below (to -17 m) {:?} | first surface from 20 m above {:?}", self.shots, c.x, c.y, c.z, camera.yaw_deg, camera.pitch_deg, player.ground_at(c), player.ground_at(c + glam::Vec3::Y * 17.0)); } // perf48
        }
        if t >= end {
            let mut v = self.dts.clone();
            v.sort_by(|a, b| a.total_cmp(b));
            if !v.is_empty() {
                let avg = v.iter().sum::<f32>() / v.len() as f32;
                let p99 = v[(v.len() * 99 / 100).min(v.len() - 1)];
                let worst = v[v.len() - 1];
                let over33 = v.iter().filter(|&&x| x > 0.0333).count();
                log::info!("qa19 live: FPS avg {:.1} (frame {:.1} ms) p99 {:.1} ms worst {:.1} ms frames>33ms {} of {}", 1.0 / avg, avg * 1000.0, p99 * 1000.0, worst * 1000.0, over33, v.len());
            }
            log::info!("qa19 live: done");
            return (true, shot);
        }
        (false, shot)
    }

    /// crowd24: close-up camera on the parked cars: low side view from the road, 7 m off, slightly ahead
    /// (curb-side wheels vs curb top, gap to the lane), then a high view down the curb.
    /// biketraffic43: chase camera on the traffic motorbikes (crate::bike_traffic::QA_BIKES), next bike every 5 s.
    fn bikecam_frame(&mut self, dt: f32, blocked: bool, end: f32, camera: &mut sr_render::FlyCamera) -> (bool, Option<String>) {
        if blocked { return (false, None); }
        let bikes = crate::bike_traffic::QA_BIKES.lock().map(|v| v.clone()).unwrap_or_default();
        if bikes.len() < 2 && self.wait < 40.0 { self.wait += dt; return (false, None); }
        if self.t == 0.0 { log::info!("biketraffic43 bikecam: clock start (waited {:.1} s, bikes {})", self.wait, bikes.len()); }
        let before = self.t;
        self.t += dt;
        let t = self.t;
        if t > 2.0 { self.dts.push(dt); }
        let k = (t / 5.0) as usize;
        if !bikes.is_empty() {
            let (q, f) = bikes[k % bikes.len()];
            let side = glam::Vec3::new(-f.z, 0.0, f.x);
            camera.pos = q - f * 6.0 + side * 3.0 + glam::Vec3::Y * 2.2;
            if std::env::var("STILWATER_BIKE55_QA_TCAM").is_ok_and(|v| v.trim() == "side") { camera.pos = q + side * 3.4 + f * 0.3 + glam::Vec3::Y * 1.0; } // bike55 QA: side view of the traffic rider
            let d = (q + glam::Vec3::Y * 0.6) - camera.pos;
            camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees();
            camera.pitch_deg = (d.y / d.length().max(0.01)).asin().to_degrees();
            if self.bikecam != Some(k) { self.bikecam = Some(k); log::info!("biketraffic43 bikecam: bike {} of {} at ({:.1},{:.1},{:.1})", k % bikes.len(), bikes.len(), q.x, q.y, q.z); }
        }
        let mut shot = None;
        if (t / self.every) as i32 != (before / self.every) as i32 {
            self.shots += 1;
            shot = Some(format!("{}_{:02}", self.tag, self.shots));
        }
        if t >= end { log::info!("qa19 live: done"); return (true, shot); }
        (false, shot)
    }

    fn parkcam_frame(&mut self, dt: f32, blocked: bool, end: f32, camera: &mut sr_render::FlyCamera) -> (bool, Option<String>) {
        if blocked { return (false, None); }
        let cars = crate::parked::QA_PARKED.lock().map(|v| v.clone()).unwrap_or_default();
        if cars.len() < 3 && self.wait < 40.0 { self.wait += dt; return (false, None); }
        if self.t == 0.0 { log::info!("crowd24 parkcam: clock start (waited {:.1} s, parked {})", self.wait, cars.len()); }
        let before = self.t;
        self.t += dt;
        let t = self.t;
        if t > 2.0 { self.dts.push(dt); }
        let k = (t / 4.0) as usize;
        if !cars.is_empty() && (self.parkcam.is_none() || k != (before / 4.0) as usize) {
            let (q, out) = cars[k % cars.len()];
            self.parkcam = Some((k, q));
            let side = glam::Vec3::new(-out.z, 0.0, out.x);
            let high = k % 2 == 1;
            camera.pos = if high { q - out * 3.0 + side * 9.0 + glam::Vec3::Y * 4.0 } else { q - out * 6.5 + side * 2.5 + glam::Vec3::Y * 0.9 };
            let d = (q + glam::Vec3::Y * 0.3) - camera.pos;
            camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees();
            camera.pitch_deg = (d.y / d.length().max(0.01)).asin().to_degrees();
            log::info!("crowd24 parkcam: car {} of {} at ({:.1},{:.1},{:.1}) out ({:.2},{:.2}) {}", k % cars.len(), cars.len(), q.x, q.y, q.z, out.x, out.z, if high { "high" } else { "low" });
        }
        let mut shot = None;
        if (t / self.every) as i32 != (before / self.every) as i32 {
            self.shots += 1;
            shot = Some(format!("{}_{:02}", self.tag, self.shots));
        }
        if t >= end { log::info!("qa19 live: done"); return (true, shot); }
        (false, shot)
    }

    /// qa20: close-up camera on walking peds (fly mode, player stays off).
    fn pedcam_frame(&mut self, dt: f32, blocked: bool, end: f32, camera: &mut sr_render::FlyCamera, traffic: &crate::traffic::TrafficRuntime, peds: &crate::peds::Peds) -> (bool, Option<String>) {
        if blocked { return (false, None); }
        let mut pts = peds.positions();
        // sr2peds45 QA: STILWATER_QA_PEDCAM_COPS=1 follows police CAR drivers (falls back to peds while none)
        if std::env::var("STILWATER_QA_PEDCAM_COPS").is_ok_and(|v| v.trim() == "1") { let c: Vec<glam::Vec3> = traffic.cop_drivers34.posed45().map(|x| x.1.w_axis.truncate() - glam::Vec3::Y * 0.9).collect(); if !c.is_empty() { pts = c; self.cops47 = true; } else { self.cops47 = false; } }
        if std::env::var("STILWATER_QA_PEDCAM_GANG53").is_ok_and(|v| v.trim() == "1") { let g = peds.gang_positions53(); if !g.is_empty() { pts = g; } } // peds53 QA: gang members only
        if (pts.is_empty() || traffic.director.cars.is_empty()) && self.wait < 25.0 { self.wait += dt; return (false, None); }
        if self.t == 0.0 { log::info!("qa20 pedcam: clock start (waited {:.1} s, peds {})", self.wait, pts.len()); }
        let before = self.t;
        self.t += dt;
        let t = self.t;
        if t > 2.0 { self.dts.push(dt); }
        let seg = (t / 6.0) as i32 != (before / 6.0) as i32 || self.pedcam.is_none();
        let anchor = if seg { camera.pos } else { self.pedcam.unwrap() };
        let prev = self.pedcam;
        let tgt = pts.iter().copied().filter(|q| !seg || prev.map_or(true, |p| q.distance(p) > 3.0)).min_by(|a, b| a.distance(anchor).total_cmp(&b.distance(anchor)));
        if let Some(q) = tgt {
            self.pedcam = Some(q);
            let mut off = glam::Vec3::new(3.0, 1.6, 2.5) * std::env::var("STILWATER_QA_PEDCAM_K").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(1.0); // sr2peds45: closer close-ups (QA only)
            // render55 QA: STILWATER_QA_PEDCAM_FACE=<m> = camera <m> in front of the ped's walking direction at head height (face close-ups)
            if let Some(fd) = std::env::var("STILWATER_QA_PEDCAM_FACE").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
                let mv = prev.filter(|_| !seg).map(|p| q - p).filter(|m| m.x.hypot(m.z) > 1e-3).map(|m| glam::Vec3::new(m.x, 0.0, m.z).normalize());
                if let Some(m) = mv { self.face55 = self.face55.lerp(m, (dt * 3.0).min(1.0)).normalize_or_zero(); }
                if self.face55.length() < 0.5 { self.face55 = glam::Vec3::X; }
                off = self.face55 * fd + glam::Vec3::Y * 1.6;
            }
            camera.pos = camera.pos.lerp(q + off, if seg || self.cops47 || std::env::var("STILWATER_QA_PEDCAM_EXACT").is_ok() { 1.0 } else { (dt * 4.0).min(1.0) }); // face56: PEDCAM_EXACT = no lag (fixed face distance) // sr2peds47: snap on moving cop drivers
            let d = (q + glam::Vec3::Y * if std::env::var("STILWATER_QA_PEDCAM_FACE").is_ok() { 1.5 } else { 0.9 }) - camera.pos; // render55: face height
            camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees();
            camera.pitch_deg = (d.y / d.length().max(0.01)).asin().to_degrees();
        }
        let mut shot = None;
        if (t / self.every) as i32 != (before / self.every) as i32 {
            self.shots += 1;
            shot = Some(format!("{}_{:02}", self.tag, self.shots));
            log::info!("qa20 pedcam: t {:.1} shot {} target {:?} cam ({:.1},{:.1},{:.1}) face56 cam->head {:.2} m", t, self.shots, self.pedcam.map(|q| (q.x.round(), q.y.round(), q.z.round())), camera.pos.x, camera.pos.y, camera.pos.z, self.pedcam.map_or(-1.0, |q| (q + glam::Vec3::Y * 1.6).distance(camera.pos))); // face56: head distance (near plane 0.25)
        }
        if t >= end { log::info!("qa19 live: done"); return (true, shot); }
        (false, shot)
    }

    /// pause29: `STILWATER_QA_PAUSE=<qa s>` opens the pause menu (MAP tab) at that qa time and runs a scripted
    /// map session (wall clock): shots p1 default, p2 zoomed in, p3 STORES filter, p4 panned east (ALL), p5 waypoint +
    /// zoomed out, p6 NONE filter; logs how far cars / peds moved while paused (must be 0), then resumes.
    /// Called every frame (also while the menu is open). Returns a screenshot label.
    pub fn pause_frame(&mut self, dt: f32, f: &mut crate::frontend::Frontend, traffic: &crate::traffic::TrafficRuntime, peds: &crate::peds::Peds) -> Option<String> {
        use winit::keyboard::KeyCode as K;
        use std::sync::atomic::Ordering::Relaxed;
        if PZ137.swap(false, Relaxed) { self.pz_done = false; self.pz = None; PZ137_ON.store(true, Relaxed); PZ137_N.fetch_add(1, Relaxed); } /* world137 #184 QA */
        if self.pz_done { return None; }
        let at: f32 = if PZ137_ON.load(Relaxed) { f32::MIN } else { std::env::var("STILWATER_QA_PAUSE").ok().and_then(|v| v.trim().parse().ok())? };
        let cars = || traffic.positions().into_iter().map(|c| c.0).collect::<Vec<_>>();
        let Some((t, step, c0, p0)) = self.pz.as_mut() else {
            if self.t >= at && !f.open() {
                let (c, p) = (cars(), peds.positions());
                log::info!("pause29 qa: open pause map at qa t {:.1}: cars {} peds {}", self.t, c.len(), p.len());
                f.pause();
                self.pz = Some((0.0, -1.0, c, p));
            }
            return None;
        };
        *t += dt;
        let t = *t;
        let k = (t * 2.0) as i32; // one step per 0.5 s
        if k as f32 == *step { return None; }
        *step = k as f32;
        let tag = if PZ137_ON.load(Relaxed) { format!("{}_m137_{}", std::env::var("STILWATER_QA_TAG").unwrap_or_else(|_| "m137".into()), PZ137_N.load(Relaxed)) } else { self.tag.clone() }; /* world137 */
        let shot = |n: &str| Some(format!("{tag}_{n}"));
        match k {
            1 => { *c0 = cars(); *p0 = peds.positions(); return shot("p1"); } // snapshot after the open frame (that frame still ran)
            2 => { for _ in 0..3 { f.map_key(K::PageUp, true); f.map_key(K::PageUp, false); } }
            3 => return shot("p2"),
            4 => { for _ in 0..4 { f.map_key(K::BracketRight, true); } }
            5 => return shot("p3"),
            6 => { for _ in 0..4 { f.map_key(K::BracketLeft, true); } f.map_key(K::KeyD, true); }
            8 => { f.map_key(K::KeyD, false); }
            9 => return shot("p4"),
            10 => { for _ in 0..5 { f.map_key(K::PageDown, true); } f.map_accept_pub(None); }
            11 => return shot("p5"),
            12 => { for _ in 0..8 { f.map_key(K::BracketRight, true); } }
            13 => return shot("p6"),
            14 => {
                let (c1, p1) = (cars(), peds.positions());
                let mv = |a: &Vec<glam::Vec3>, b: &Vec<glam::Vec3>| a.iter().zip(b).map(|(x, y)| x.distance(*y)).fold(0.0f32, f32::max);
                log::info!("pause29 qa: after {:.1} s paused: cars {}->{} max move {:.3} m, peds {}->{} max move {:.3} m (0 = frozen)", t, c0.len(), c1.len(), mv(c0, &c1), p0.len(), p1.len(), mv(p0, &p1));
                let _ = f.key(crate::frontend::MenuKey::Start);
                log::info!("pause29 qa: resumed, menu open {}", f.open());
                self.pz_done = true; PZ137_ON.store(false, Relaxed); /* world137 */
            }
            _ => {}
        }
        None
    }
}

/// play137 #185 QA: STILWATER_QA_SEL137=<n> (ROUTE=wheelcar138): number key n on foot 0.4 s before F, no Q held on foot; shots in the car to 10 s.
fn sel137() -> u8 {
    static N: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::env::var("STILWATER_QA_SEL137").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}
