// SPDX-License-Identifier: Apache-2.0
//! traffic23: drivers in ambient traffic cars. Retail plays the GML1 vehicle clips on the driver
//! (`gml1_dr_dr` driving forward, `gml1_dr_dr_ster_lft` / `_ster_rgt` blended by the steering,
//! `gml1_dr_dr_idle_a` when stopped) with the character attached at the car's `driver` locator.
//! The body is one of the ambient ped presets already uploaded by `Peds` (picked by car id), so no
//! extra meshes are uploaded. Only cars near the focus get a driver (<= MAX_DRIVERS, one clip sample
//! + palette per car per frame).
//! STILWATER_TRAFFIC_DRIVERS=0 = off; STILWATER_DRIVER_SEAT="x y z" = extra offset (car space, m);
//! STILWATER_DRIVER_YAW=deg = extra yaw of the body.

use crate::entities::{GpuChar, blend_global};
use glam::{Mat4, Quat, Vec3};
use std::collections::HashSet;
use sr_render::EntityInstance;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

const MAX_DRIVERS: usize = 14;
const RADIUS: f32 = 55.0;

/// car132 KILL158T132: + [4] driver killed, [5] front passenger ride, [6] passenger killed (names VERIFIED GML1_Vehicles.xtbl, car131b).
pub(crate) const CLIPS: [&str; 7] = ["gml1_dr_dr", "gml1_dr_dr_ster_lft", "gml1_dr_dr_ster_rgt", "gml1_dr_dr_idle_a", "gml1_dr_dr_killd", "gml1_pa_dr_a", "gml1_pa_dr_killd"];

/// car136 EXIT136 (#161 rest, USER s129 'NPC drivers pop out'): SR1-body traffic drivers had no exit at all (a car-jacked driver
/// vanished with the car). Now (1) car-jack victim: pulled out of the driver seat with the retail 'vehicle pulled normal driver'
/// clip gml1_dr_pdout_a (VERIFIED GML1_Vehicles.xtbl, paired with the jacker's gml1_dr_plout_a), (2) a driver whose car stops for
/// good (wrecked) or that is stuck while fleeing: retail door open + get out (gml1_dr_open_in + gml1_dr_gtout_<tier>, VERIFIED names,
/// veh_enter Seq like CAR128/COPOUT131), the front door swings (DOORS131). Then he stands STAND136 s and runs off (gml1_bs_run,
/// 4.5 m/s VERIFIED clip root motion) for FLEE136 s, then is dropped (no Peds hand-off, like sr2_drivers without physics).
/// STILWATER_EXIT136=0 = old (driver vanishes / stays seated).
pub(crate) fn exit136_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_EXIT136").map_or(true, |v| v.trim() != "0"))
}
/// car139 FLEE139 (#179 USER s136 'fleeing / carjacked drivers are REMOVED after 7 s even in view'): an exited driver (EXIT136 and
/// sr2_drivers) keeps running like an ambient ped and is dropped only when the camera cannot see him and he is > FLEE139_FAR m from
/// the player (GUESSED), or past the retail ambient despawn range 90 m (peds37 DESPAWN37, VERIFIED sub_8240FA90). STILWATER_FLEE139=0 = old.
pub(crate) fn flee139_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FLEE139").map_or(true, |v| v.trim() != "0"))
}
const FLEE139_FAR: f32 = 40.0; // GUESSED
pub(crate) fn flee139_drop(phys: Option<&sr_physics::PhysicsWorld>, feet: Vec3, focus: Vec3) -> bool {
    let d = (feet - focus).with_y(0.0).length();
    d > 90.0 || (d > FLEE139_FAR && phys.is_none_or(|ph| !crate::mission::actors::seen125(ph, feet)))
}
/// car139 FLEE139 QA (look test only, STILWATER_FLEE139_QA=1): the render camera (VQA_CAM124) follows the first running exited
/// driver from 9 m (behind / side, 3.5 m up) while he lives, then holds its last spot 5 s (old: he vanishes at 7 s); log every 1 s.
pub(crate) static FLEE139_QA_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn flee139_qa(run: Option<(u32, Vec3, Vec3, f32)>, focus: Vec3, dt: f32) {
    static Q: std::sync::Mutex<(u32, f32, f32)> = std::sync::Mutex::new((0, 0.0, 0.0)); // (followed car id, seconds since drop, log timer)
    if !std::env::var("STILWATER_FLEE139_QA").is_ok_and(|v| v.trim() == "1") { return; }
    let Ok(mut q) = Q.lock() else { return };
    match run {
        Some((id, feet, fwd, t)) if q.0 == 0 || q.0 == id => {
            q.0 = id;
            FLEE139_QA_ON.store(true, std::sync::atomic::Ordering::Relaxed);
            let side = Vec3::new(fwd.z, 0.0, -fwd.x);
            let cam = feet - fwd * 7.5 + side * 4.0 + Vec3::Y * 3.5;
            let look = feet + Vec3::Y * 0.9 - cam;
            if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
            q.2 += dt;
            if q.2 >= 1.0 { q.2 = 0.0; log::info!("flee139 QA: driver of car {id} running {t:.1} s at ({:.1},{:.1},{:.1}) {:.1} m from the player", feet.x, feet.y, feet.z, (feet - focus).with_y(0.0).length()); }
        }
        _ if q.0 != 0 && q.0 != u32::MAX => {
            q.1 += dt;
            if q.1 < dt * 1.5 { log::info!("flee139 QA: followed driver of car {} gone - camera holds 5 s", q.0); }
            if q.1 > 5.0 { q.0 = u32::MAX; FLEE139_QA_ON.store(false, std::sync::atomic::Ordering::Relaxed); if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = None; } }
        }
        _ => {}
    }
}
/// car136 EXIT136: exit / stand / run clips (names VERIFIED: veh_enter CLIPS + movement).
const EXIT_CLIPS136: [&str; 7] = ["gml1_dr_open_in", "gml1_dr_gtout_hi", "gml1_dr_gtout_med", "gml1_dr_gtout_low", "gml1_dr_pdout_a", "gml1_bs_sd", "gml1_bs_run"];
/// Seconds standing after the exit clip (GUESSED, = sr2_drivers STAND_SECS).
const STAND136: f32 = 0.5;
/// Seconds running before the driver is dropped (GUESSED, = sr2_drivers FLEE_SECS without physics).
const FLEE136: f32 = 7.0;
/// gml1_bs_run root motion 3.0 m / 0.667 s (VERIFIED, veh_enter RUN_SPEED32).
const RUN136: f32 = 4.5;

struct Exit136 {
    id: u32,
    pi: Option<usize>,
    car: Mat4,
    seq: Option<crate::veh_enter::Seq>,
    /// swing the traffic car's driver door (DOORS131); the car-jack car is a Drive car (its door is driven by the jack)
    door: bool,
    feet: Vec3,
    fwd: Vec3,
    stand: f32,
    run: f32,
    age: f32,
}

pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TRAFFIC_DRIVERS").map_or(true, |v| v.trim() != "0"))
}

fn env_seat() -> Vec3 {
    static V: std::sync::OnceLock<Vec3> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        std::env::var("STILWATER_DRIVER_SEAT").ok().and_then(|s| {
            let v: Vec<f32> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            (v.len() == 3).then(|| Vec3::new(v[0], v[1], v[2]))
        }).unwrap_or(Vec3::ZERO)
    })
}

fn env_yaw() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_DRIVER_YAW").ok().and_then(|s| s.trim().parse::<f32>().ok()).unwrap_or(0.0).to_radians())
}

/// A car that wants a driver: id, car transform (world), seat transform in car space, steer (-1..1), speed (m/s).
pub(crate) struct Seat {
    pub id: u32,
    pub car: Mat4,
    pub seat: Mat4,
    pub steer: f32,
    pub speed: f32,
    /// traffic24: car bounds (car space) for the seat diagnostics.
    pub lo: Vec3,
    pub hi: Vec3,
    /// car132 KILL158T132: seconds since this occupant was shot dead in the seat (held retail death clip).
    pub dead: Option<f32>,
    /// car132: front passenger seat (police cars with 2 officers) instead of the driver.
    pub pass: bool,
}

/// car132 KILL158T132: front passenger seat transform in car space (`front_passenger` locator, like car128), else the driver
/// seat mirrored in x (GUESSED).
pub(crate) fn seat_of_pass(car: &sr_vehicle::Car) -> Mat4 {
    match car.locator("front_passenger") {
        Some(l) => Mat4::from_rotation_translation(sr_vehicle::Car::locator_rotation(l), Vec3::from(l.position)),
        None => { let d = seat_of(car); let mut t = d.w_axis; t.x = -t.x; Mat4::from_cols(d.x_axis, d.y_axis, d.z_axis, t) }
    }
}

/// gang178: rear seat transform in car space (`right` = passenger side), None = no such seat.
pub(crate) fn seat_rear178(car: &sr_vehicle::Car, right: bool) -> Option<Mat4> {
    let l = car.locator(if right { "rear_right_passenger" } else { "rear_left_passenger" })?;
    Some(Mat4::from_rotation_translation(sr_vehicle::Car::locator_rotation(l), Vec3::from(l.position)))
}

/// Seat transform in car space from the car's `driver` locator (engine space), else a guess.
pub(crate) fn seat_of(car: &sr_vehicle::Car) -> Mat4 {
    let (p, q) = match car.locator("driver") {
        Some(l) => (Vec3::from(l.position), sr_vehicle::Car::locator_rotation(l)),
        None => {
            // GUESSED: left front seat from the bounds.
            let w = car.bbox_max.x - car.bbox_min.x;
            (Vec3::new(car.bbox_min.x + w * 0.3, car.bbox_min.y + 0.45, (car.bbox_min.z + car.bbox_max.z) * 0.5), Quat::IDENTITY)
        }
    };
    Mat4::from_rotation_translation(q * Quat::from_rotation_y(env_yaw()), p + env_seat())
}

#[derive(Default)]
pub(crate) struct Drivers {
    /// [forward, steer left, steer right, idle] (None = missing).
    clips: Vec<Option<sr_anim::Anim>>,
    rx: Option<Receiver<(Vec<Option<sr_anim::Anim>>, Vec<(String, sr_anim::Anim)>)>>,
    /// car136 EXIT136: exit clips by name, running / standing exits, cars whose driver left (no seated driver any more).
    ex136: Vec<(String, sr_anim::Anim)>,
    exits136: Vec<Exit136>,
    pub(crate) left136: HashSet<u32>,
    t: f32,
    list: Vec<(Mat4, usize, Vec<Mat4>)>,
    /// sr2peds45: car id per `list` entry.
    ids45: Vec<u32>,
    logged: bool,
    /// traffic24: diag lines logged.
    diag: u32,
    diag_seen: Vec<[i32; 3]>,
}

impl Drivers {
    /// Starts loading the driver clips on a thread.
    pub(crate) fn new(packs_dir: Option<PathBuf>) -> Self {
        let mut d = Self::default();
        let Some(dir) = packs_dir.filter(|_| enabled()) else { return d };
        let (tx, rx) = channel();
        let ok = std::thread::Builder::new().name("traffic-drivers".into()).spawn(move || {
            let packs = match sr_formats::vpp::PackSet::open_dir(&dir) {
                Ok(p) => std::sync::Arc::new(p),
                Err(e) => { log::warn!("traffic23 drivers: cannot open {}: {e}", dir.display()); return; }
            };
            let assets = sr_character::Assets::from_packset(packs);
            let mut out = Vec::new();
            for n in CLIPS {
                match assets.anim(n) {
                    Ok(a) => out.push(Some(a)),
                    Err(e) => { log::warn!("traffic23 drivers: clip {n}: {e}"); out.push(None); }
                }
            }
            log::info!("traffic23 drivers: {} of {} clips loaded", out.iter().filter(|c| c.is_some()).count(), CLIPS.len());
            let mut ex = Vec::new(); // car136 EXIT136
            if exit136_on() {
                for n in EXIT_CLIPS136 {
                    match assets.anim(n) { Ok(a) => ex.push((n.to_string(), a)), Err(e) => log::warn!("exit136: clip {n}: {e}") }
                }
                log::info!("exit136: {} of {} exit clips loaded", ex.len(), EXIT_CLIPS136.len());
            }
            let _ = tx.send((out, ex));
        }).is_ok();
        if ok { d.rx = Some(rx); }
        d
    }

    pub(crate) fn update(&mut self, presets: &[GpuChar], focus: Vec3, seats: &[Seat], dt: f32, phys: Option<&sr_physics::PhysicsWorld>) { // car138 SOLID138: + phys
        if let Some(rx) = &self.rx && let Ok(c) = rx.try_recv() { self.clips = c.0; self.ex136 = c.1; self.rx = None; }
        self.list.clear();
        self.ids45.clear(); // sr2peds45
        if !enabled() || presets.is_empty() { return; }
        if !matches!(self.clips.first(), Some(Some(_))) { return; } /* car136: fwd taken after step136 (borrow) */
        self.t += dt;
        let mut near: Vec<&Seat> = seats.iter().filter(|s| s.car.w_axis.truncate().distance_squared(focus) < RADIUS * RADIUS)
            .filter(|s| !self.left136.contains(&s.id)).collect(); // car136 EXIT136: the driver got out
        near.sort_by(|a, b| a.car.w_axis.truncate().distance_squared(focus).total_cmp(&b.car.w_axis.truncate().distance_squared(focus)));
        // traffic23: no costume / mascot peds behind the wheel (the Freckle Bitch's cup head stuck out of the roof).
        let ok: Vec<usize> = (0..presets.len()).filter(|&i| {
            let n = presets[i].preset.to_ascii_lowercase();
            !["mascot", "freckle", "cup", "costume", "bum", "baglady"].iter().any(|k| n.contains(k))
        }).collect();
        if ok.is_empty() { return; }
        self.step136(presets, &ok, focus, dt, phys); // car136 EXIT136 // car138 SOLID138: + phys
        let Some(Some(fwd)) = self.clips.first() else { return };
        for s in near.into_iter().take(MAX_DRIVERS) {
            let pi = ok[(s.id as usize).wrapping_mul(2654435761) % ok.len()];
            let c = &presets[pi];
            let tt = self.t + s.id as f32 * 0.37;
            /* car132 KILL158T132: killed in the seat -> retail death clip held at its end; passenger -> passenger ride clip */
            let held = s.dead.and_then(|d| self.clips.get(if s.pass { 6 } else { 4 }).and_then(|c| c.as_ref()).map(|a| (a, d)));
            let pass = if s.pass && held.is_none() { self.clips.get(5).and_then(|c| c.as_ref()) } else { None };
            if let Some(a) = held.map(|h| h.0).or(pass) {
                let at = match held { Some((a, d)) => d.min(a.duration() - 1e-3).max(0.0), None => tt.rem_euclid(a.duration().max(1e-3)) };
                let g = a.sample(&c.ch.rig, at);
                if g.is_empty() { continue; }
                let pal = c.ch.palette_from_global(&g);
                self.list.push((s.car * s.seat, pi, pal));
                self.ids45.push(s.id);
                continue;
            }
            let idle = self.clips.get(3).and_then(|c| c.as_ref()).filter(|_| s.speed.abs() < 0.3);
            let base = idle.unwrap_or(fwd);
            let g = base.sample(&c.ch.rig, tt.rem_euclid(base.duration().max(1e-3)));
            if g.is_empty() { continue; }
            let st = s.steer.clamp(-1.0, 1.0);
            // steer > 0 = left in TrafficCar (GUESSED sign, swap via the clips if the hands go the wrong way)
            let side = if st > 0.0 { self.clips.get(1) } else { self.clips.get(2) };
            let g = match side {
                Some(Some(a)) if st.abs() > 0.03 && idle.is_none() => {
                    let sa = a.sample(&c.ch.rig, tt.rem_euclid(a.duration().max(1e-3)));
                    // play141b STEER141 (#205): traffic steer is the lane-follow command (a 90 deg corner ~0.45 of full lock): the hands
                    // barely moved. Gain x2 (GUESSED, a real wheel turns ~15x the road-wheel angle), smoothstep. =0 old linear |steer|.
                    let w = if crate::movement::steer141_on() { let x = (st.abs() * 2.0).min(1.0); x * x * (3.0 - 2.0 * x) } else { st.abs() };
                    if sa.len() == g.len() { blend_global(&g, &sa, w) } else { g }
                }
                _ => g,
            };
            // traffic24: seat diagnostics (body extents in car space vs the car bounds) for the first few drivers.
            let key = { let p = s.seat.w_axis.truncate() * 100.0; [p.x as i32, p.y as i32, p.z as i32] };
            if self.diag < 12 && !self.diag_seen.contains(&key) {
                self.diag += 1;
                self.diag_seen.push(key);
                let (mut ymin, mut ymax) = (f32::MAX, f32::MIN);
                for m in &g { let y = m.w_axis.y; ymin = ymin.min(y); ymax = ymax.max(y); }
                let bone = |k: &str| c.ch.rig.bones.iter().position(|b| b.name.to_ascii_lowercase().contains(k)).and_then(|i| g.get(i)).map(|m| m.w_axis.truncate());
                let sp = s.seat.w_axis.truncate();
                let (_, sq, _) = s.seat.to_scale_rotation_translation();
                log::info!("traffic24 seat diag: preset {} seat {:?} rot(ypr deg) {:?} bones y {:.2}..{:.2} pelvis {:?} head {:?} foot {:?} hand {:?} car y {:.2}..{:.2} z {:.2}..{:.2} x {:.2}..{:.2} root0 {:?}",
                    c.preset, sp, { let (a, b, cc) = sq.to_euler(glam::EulerRot::YXZ); (a.to_degrees(), b.to_degrees(), cc.to_degrees()) }, ymin, ymax,
                    bone("pelvis"), bone("head"), bone("foot"), bone("hand"), s.lo.y, s.hi.y, s.lo.z, s.hi.z, s.lo.x, s.hi.x, g.first().map(|m| m.w_axis.truncate()));
            }
            let pal = c.ch.palette_from_global(&g);
            self.list.push((s.car * s.seat, pi, pal));
            self.ids45.push(s.id); // sr2peds45
        }
        if !self.logged && !self.list.is_empty() {
            self.logged = true;
            log::info!("traffic23 drivers: {} drivers drawn (presets {})", self.list.len(), presets.len());
        }
    }

    /// gang178: another set of drivers with the same clips (None while they load).
    pub(crate) fn sibling178(&self) -> Option<Self> {
        if !matches!(self.clips.first(), Some(Some(_))) { return None; }
        Some(Self { clips: self.clips.clone(), ..Self::default() })
    }

    pub(crate) fn instances<'a>(&'a self, presets: &'a [GpuChar], out: &mut Vec<EntityInstance<'a>>) {
        for (t, pi, pal) in &self.list {
            let Some(c) = presets.get(*pi) else { continue };
            for model in &c.models {
                out.push(EntityInstance { model, transform: *t, palette: Some(pal), paint: [1.0; 3] });
            }
        }
    }

    pub(crate) fn count(&self) -> usize { self.list.len() }

    /// car136 EXIT136: was the SR1 driver of car `id` drawn last frame (in his seat)?
    pub(crate) fn drawn136(&self, id: u32) -> bool { self.ids45.contains(&id) && !self.left136.contains(&id) }

    /// car136 EXIT136: the SR1 driver of car `id` (world `car_world`) gets out: `pulled` = car-jack victim (gml1_dr_pdout_a), else the
    /// retail door open + get-out. false = not drawn / clips missing (caller keeps the old behaviour).
    pub(crate) fn eject136(&mut self, id: u32, car_world: Mat4, car: &sr_vehicle::Car, pulled: bool) -> bool {
        if !exit136_on() || self.ex136.is_empty() || !self.drawn136(id) { return false; }
        let seat = crate::veh_enter::seat(car, 1.0);
        let tier = seat.tier;
        let seq = if pulled { crate::veh_enter::Seq::exit_pulled136(0, seat) } else { crate::veh_enter::Seq::exit_seat128(0, seat) };
        let Some(seq) = seq else { log::warn!("exit136: car {id} - exit clips not ready (movement)"); return false };
        if !self.ex136.iter().any(|(n, _)| *n == seq.clip) { log::warn!("exit136: car {id} - clip {} not loaded", seq.clip); return false; }
        log::info!("exit136: driver of car {id} ({}) gets out: {} (tier {tier}) at {:?}", car.name, if pulled { "pulled out (car-jack)" } else { "door + get out" }, car_world.w_axis.truncate());
        self.left136.insert(id);
        self.exits136.push(Exit136 { id, pi: None, car: car_world, seq: Some(seq), door: !pulled, feet: car_world.w_axis.truncate(), fwd: Vec3::Z, stand: 0.0, run: 0.0, age: 0.0 });
        true
    }

    /// car136 EXIT136: the car-jacked car keeps braking (a Drive car now): the exit follows it while the clip runs.
    pub(crate) fn exit_car136(&mut self, id: u32, car_world: Mat4) {
        for e in self.exits136.iter_mut().filter(|e| e.id == id && e.seq.is_some()) { e.car = car_world; }
    }

    /// car136 EXIT136: number of exiting / fleeing drivers.
    pub(crate) fn exiting136(&self) -> usize { self.exits136.len() }

    /// car136 EXIT136: step + pose the exits (Seq car-space body * car, retail clip sampled on the driver preset).
    fn step136(&mut self, presets: &[GpuChar], ok: &[usize], focus: Vec3, dt: f32, phys: Option<&sr_physics::PhysicsWorld>) {
        if self.exits136.is_empty() { return; }
        crate::mission::actors::car128::age_doors136(dt);
        let mut drop = Vec::new();
        for (k, e) in self.exits136.iter_mut().enumerate() {
            e.age += dt;
            let pi = *e.pi.get_or_insert_with(|| ok[(e.id as usize).wrapping_mul(2654435761) % ok.len()]);
            let Some(c) = presets.get(pi) else { drop.push(k); continue };
            let (world, clip, t, looping) = if let Some(seq) = e.seq.as_mut() {
                let fr = seq.step(dt);
                if e.door && let Some(f) = fr.door { crate::mission::actors::car128::set_door136(e.id, 0, f); }
                if fr.done {
                    let (end, yl) = seq.exit_end();
                    let m = e.car * Mat4::from_rotation_translation(Quat::from_rotation_y(yl), end);
                    e.feet = m.w_axis.truncate();
                    e.fwd = m.z_axis.truncate().with_y(0.0).normalize_or(Vec3::Z);
                    log::info!("exit136: driver of car {} out at {:?} after {:.2} s", e.id, e.feet, e.age);
                    e.seq = None;
                    (Mat4::from_rotation_translation(Quat::from_rotation_y(e.fwd.x.atan2(e.fwd.z)), e.feet), "gml1_bs_sd".to_string(), 0.0, true)
                } else {
                    (e.car * fr.body, fr.anim.name.clone(), fr.anim.time, fr.anim.looping)
                }
            } else if e.stand < STAND136 {
                e.stand += dt;
                (Mat4::from_rotation_translation(Quat::from_rotation_y(e.fwd.x.atan2(e.fwd.z)), e.feet), "gml1_bs_sd".to_string(), e.stand, true)
            } else {
                /* run away from the player and the car (GUESSED direction, like sr2_drivers flee_dir), turning ~6 rad/s (GUESSED) */
                let away = (e.feet - focus).with_y(0.0).normalize_or(e.fwd) + (e.feet - e.car.w_axis.truncate()).with_y(0.0).normalize_or(Vec3::ZERO) * 0.5;
                let mut want = away.normalize_or(e.fwd);
                /* car138 SOLID138 (#180 USER s137 'NPC standing inside a parked car'): the run-off went in a straight line through parked /
                   player cars and walls (no collision). Now like sr2_drivers entern86d: blocked ahead -> turn ~70 deg to the freer side,
                   slow down while blocked, pushed out of car boxes, feet on the ground. */
                if let Some(ph) = phys && crate::sr2_drivers::blocked86(ph, e.feet, e.fwd) {
                    let l = !crate::sr2_drivers::blocked86(ph, e.feet, glam::Quat::from_rotation_y(1.0) * e.fwd);
                    let r = !crate::sr2_drivers::blocked86(ph, e.feet, glam::Quat::from_rotation_y(-1.0) * e.fwd);
                    let s = if l || !r { 1.0 } else { -1.0 };
                    want = glam::Quat::from_rotation_y(s * 1.2) * e.fwd;
                }
                let a = e.fwd.x.atan2(e.fwd.z);
                let b = want.x.atan2(want.z);
                let d = (b - a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                let y = a + d.clamp(-6.0 * dt, 6.0 * dt);
                e.fwd = Vec3::new(y.sin(), 0.0, y.cos());
                let slow = phys.is_some_and(|ph| crate::sr2_drivers::blocked86(ph, e.feet, e.fwd)); // car138 SOLID138
                e.feet += e.fwd * RUN136 * dt * if slow { 0.35 } else { 1.0 };
                if let Some(ph) = phys { // car138 SOLID138
                    if let Some(w) = crate::sr2_drivers::car_push86(ph, e.feet, 0.45) { e.feet += w; }
                    if let Some(h) = ph.raycast_static(e.feet + Vec3::Y * 1.2, Vec3::NEG_Y, 3.0) { e.feet.y += (h.point.y - e.feet.y) * (1.0 - (-15.0 * dt).exp()); }
                }
                if e.run == 0.0 { log::info!("exit136: driver of car {} runs off from {:?}", e.id, e.feet); }
                e.run += dt;
                if e.run > FLEE136 && (!flee139_on() || flee139_drop(phys, e.feet, focus)) { log::info!("flee139: exit136 driver of car {} dropped after {:.1} s running, {:.1} m from the player", e.id, e.run, (e.feet - focus).with_y(0.0).length()); drop.push(k); continue; } // car139 FLEE139
                (Mat4::from_rotation_translation(Quat::from_rotation_y(y), e.feet), "gml1_bs_run".to_string(), e.run, true)
            };
            let Some(an) = self.ex136.iter().find(|(m, _)| *m == clip).map(|(_, a)| a) else { continue };
            let du = an.duration().max(1e-3);
            let g = an.sample(&c.ch.rig, if looping { t.rem_euclid(du) } else { t.clamp(0.0, du - 1e-3) });
            if g.is_empty() { continue; }
            let pal = c.ch.palette_from_global(&g);
            self.list.push((world, pi, pal));
            self.ids45.push(e.id | 0x8000_0000);
        }
        flee139_qa(self.exits136.iter().find(|e| e.seq.is_none() && e.stand >= STAND136).map(|e| (e.id, e.feet, e.fwd, e.run)), focus, dt); // car139 FLEE139 QA
        for k in drop.into_iter().rev() { let e = self.exits136.remove(k); log::info!("exit136: driver of car {} dropped after {:.1} s", e.id, e.age); }
    }

    /// sr2peds45: (car id, transform, preset index, palette) of each drawn driver.
    pub(crate) fn posed45(&self) -> impl Iterator<Item = (u32, Mat4, usize, &[Mat4])> + '_ {
        self.list.iter().zip(&self.ids45).map(|((t, pi, pal), id)| (*id, *t, *pi, pal.as_slice()))
    }
}
