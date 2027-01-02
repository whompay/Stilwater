// SPDX-License-Identifier: Apache-2.0
//! follow128 CAR128 (#62, USER s119: "Companions must use proper get-in / get-out anims and be VISIBLE sitting in the
//! car while driving together; now they basically turn invisible"). Before: a party member was set `in_car` (not drawn,
//! kept at the player) the frame the player started getting in, and popped out 1.5 m beside the player.
//! Now party members walk / run to a free door of the player's Drive car and play the retail GML1_Vehicles clips
//! (VERIFIED research/interiors/xtbl/GML1_Vehicles.xtbl: 'vehicle open door outside p' gml1_pa_open_out, 'vehicle close
//! door inside p' gml1_pa_close_in, 'vehicle open door inside p' gml1_pa_open_in; rear driver side 'vehicle open door
//! outside rd' gml1_dr_open_out, 'vehicle enter rear driver med' gml1_dr_getin_med, 'vehicle exit rear driver med'
//! gml1_dr_gtout_med; seated 'pass idle' family gml1_pa_dr_* and 'rear driver idle' family gml1_dp_dr_*), sit VISIBLE at
//! the car's seat locator (front_passenger / rear_right_passenger: gml1_pa_dr_a, rear_left_passenger: gml1_dp_dr_a) and
//! get out (open_in + gtout_<tier>) when the player gets out. The sequence is the player's own veh_enter::Seq (same
//! motion tracks, door timing, seat tiers).
//! GUESSED (no retail table found): seat order front passenger -> rear left -> rear right; start the door walk within
//! 8 m; a car faster than 3 m/s does not wait (the party member is put in its seat); farther than 40 m or no free seat
//! (2-door car) = old hidden ride. Rear doors do not swing (Drive animates only the two front doors).
//! STILWATER_CAR128=0 = old.

use super::{Actor, Actors};
use crate::veh_enter::{Phase, Seat, Seq};
use glam::{Mat4, Vec3};
use sr_physics::{PhysicsWorld, VehicleId};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// play140 #202 EXIT140 (default ON, STILWATER_EXIT140=0 = old pop-out): a dismissed seated party member plays the exit clips.
pub fn exit140_on() -> bool {
    crate::beat140::exit_on()
}

pub fn car128_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CAR128").map_or(true, |v| v.trim() != "0"))
}

/// follow129 SEATS129 (#62): seats of the player's Drive car (driver + party seat locators), 0 = not in a car / unknown.
pub static PLAYER_SEATS129: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// follow129 SEATS129: STILWATER_SEATS129=0 = old (vehicle_get_num_seats always 4).
pub fn seats129_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SEATS129").map_or(true, |v| v.trim() != "0"))
}
/// fix154 SEAT132 (#154 v2, USER s132 "he's not supposed to get into the car when it's a 2 person car and we're 3"): a party member
/// with no free seat in the player's car (2-door with Troy + Julius) no longer rides hidden at the player: he stays on foot and waits
/// standing where he is, facing the player (GUESSED - no retail data on the homie behaviour), until the player gets out (normal follow)
/// or into a car with a free seat. Retail tss02.lua:146 VERIFIED asks for a 4-door car (tss02_find_car 'Get into a 4-door car' when
/// vehicle_get_num_seats < 4): a 2-door now counts 2 seats even with rear locators (REAR130 cars), and the engine raises
/// <mission>_find_car each time a party member is left outside (FIND132, GUESSED trigger; retail shows it once from the script).
/// STILWATER_SEAT132=0 = old (hidden ride, rear locators counted).
pub fn seat132_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SEAT132").map_or(true, |v| v.trim() != "0"))
}
/// fix154 SEAT132: a party member was just left outside the player's too-small car (taken by Mission::tick -> <mission>_find_car help).
pub static FIND132: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Input from Drive (drive.rs car128_in).
pub(crate) struct In128<'a> {
    /// The player's Drive car: (id, 0 getting in / 1 seated / 2 getting out, side of the player's seat +1 driver).
    pub player: Option<(VehicleId, u8, f32)>,
    /// Drive cars: (id, world transform, car data, velocity, front doors open [driver, passenger]).
    pub cars: Vec<(VehicleId, Mat4, &'a sr_vehicle::Car, Vec3, [f32; 2])>,
}

/// Retail clips a party member plays in / at the car (sampled on its own rig; loaded with the fight clips).
pub(super) const CLIPS128: &[&str] = &[
    "gml1_bs_sd", "gml1_bs_walk", "gml1_bs_run", "gml1_bs_sprint",
    "gml1_pa_open_out", "gml1_pa_open_slap", "gml1_pa_getin_hi", "gml1_pa_getin_med", "gml1_pa_getin_low", "gml1_pa_getin_xrm",
    "gml1_pa_close_in", "gml1_pa_open_in", "gml1_pa_gtout_hi", "gml1_pa_gtout_med", "gml1_pa_gtout_low", "gml1_pa_dr_a",
    "gml1_dr_open_out", "gml1_dr_open_slap", "gml1_dr_getin_hi", "gml1_dr_getin_med", "gml1_dr_getin_low", "gml1_dr_getin_xrm",
    "gml1_dr_close_in", "gml1_dr_open_in", "gml1_dr_gtout_hi", "gml1_dr_gtout_med", "gml1_dr_gtout_low", "gml1_dp_dr_a",
    "gml1_dr_dr", "gml1_dr_dr_idle_a", // car131 NPC131: seated driver (driving / stopped, VERIFIED retail clips = traffic_drivers.rs)
    "gml1_dr_dr_killd", "gml1_pa_dr_killd", "gml1_dp_dr_killd",
    "gml1_dr_dive", "gml1_pa_dvout", "gml1_fl_hrd", // car137 BAIL137: 'vehicle exit dive driver/rear driver/pass' + 'land hard' (VERIFIED GML1_Vehicles.xtbl) // car131b KILL158: 'driver killed' / 'passenger killed' / 'driver passenger killed' (GML1_Vehicles.xtbl VERIFIED)
];

/// car131b KILL158 (#158 kill NPCs inside vehicles, USER s129): a script-seated mission NPC (NPC131 ride, seated) is a combat target
/// (Actors::targets: standing capsule with its feet SEAT_DROP158 under the seat point, so it spans floor..head, GUESSED) and the
/// player's bullets reach him through his own car's hull (combat ray_targets: a car / world hit at most HULL158 m before the seated
/// capsule does not stop the shot = glass / door skin, GUESSED). Killed: he stays in the seat playing the retail held death clip
/// (driver gml1_dr_dr_killd, front / rear right passenger gml1_pa_dr_killd, rear left gml1_dp_dr_killd, VERIFIED names) and a car
/// whose driver is dead gets no more throttle / steering (coasts, vehicles33). STILWATER_KILL158=0 = old (seated NPCs not shootable).
pub fn kill158_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| npc131_on() && std::env::var("STILWATER_KILL158").map_or(true, |v| v.trim() != "0"))
}
pub const SEAT_DROP158: f32 = 0.95;
pub const HULL158: f32 = 2.5;
/// car131b KILL158: world seat point of a living script-seated NPC (seated, not getting out), else None.
pub fn seated158(id: u64) -> Option<Vec3> {
    if !kill158_on() { return None; }
    let st = ST.lock().ok()?;
    st.rides.get(&id).filter(|r| r.npc && r.seq.is_none() && !r.dead158).map(|r| r.frame.3.w_axis.truncate())
}
/// car131b KILL158: the driver of this car (an NPC131 ride) is dead.
pub fn dead_driver158(car: VehicleId) -> bool {
    kill158_on() && ST.lock().is_ok_and(|st| st.rides.values().any(|r| r.car == car && r.slot == DRIVER131 && r.dead158))
}

/// car131 NPC131 (#157 driver not drawn in a car that was just driving, #161 NPC drivers pop out): mission NPCs the script seats in a
/// mission car (character_add_vehicle / vehicle_enter -> seats35) were HIDDEN while seated (mission40) and dropped beside the car on
/// vehicle_exit. Now they ride VISIBLE at the car's seat locator (driver: 'driver' locator + gml1_dr_dr / gml1_dr_dr_idle_a like
/// traffic drivers; seat 1 front_passenger gml1_pa_dr_a, 2 rear_left_passenger gml1_dp_dr_a, 3 rear_right_passenger gml1_pa_dr_a) and
/// get out with the retail door open + get-out clips (Seq::exit_seat128: gml1_dr_open_in / gml1_pa_open_in + *_gtout_<tier>) once the
/// script takes them out of the seat and the car is slower than SLOW128. Seat index 0 = driver VERIFIED (script.rs: the player's
/// vehicle_enter clears seat 0); 1..3 order GUESSED. A car without the seat locator = the old hidden ride. STILWATER_NPC131=0 = old.
pub fn npc131_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NPC131").map_or(true, |v| v.trim() != "0"))
}
/// car131 NPC131 QA (env STILWATER_NPC131_QA only, read by mission_bot33): the first script-seated NPC driver's car (id, world transform,
/// seconds since the script last had a driver in it). Filled with NPC131 on and off (old/new shots of the same moment).
/// + car speed (m/s). STILWATER_NPC131_QA_ACTOR=<name> picks that NPC's car.
pub(crate) static NPC131_QA: Mutex<Option<(VehicleId, Mat4, f32, f32)>> = Mutex::new(None);
/// car131: Ride.slot of a seated driver (SLOTS indexes 0..3 are the passenger seats).
const DRIVER131: usize = 3;
fn slot_name131(slot: usize) -> &'static str { if slot == DRIVER131 { "driver" } else { SLOTS[slot].0 } }
fn sit_clip131(slot: usize, car_speed: f32) -> &'static str {
    if slot != DRIVER131 { SLOTS[slot].2 } else if car_speed < 0.3 { "gml1_dr_dr_idle_a" } else { "gml1_dr_dr" } // 0.3 m/s = traffic_drivers idle band
}

/// Seats a party member can take: (SR1 seat locator, door side +1 driver side / -1 passenger side, seated clip).
const SLOTS: [(&str, f32, &str); 3] = [
    ("front_passenger", -1.0, "gml1_pa_dr_a"),
    ("rear_left_passenger", 1.0, "gml1_dp_dr_a"),
    ("rear_right_passenger", -1.0, "gml1_pa_dr_a"),
];
const START128: f32 = 8.0; // GUESSED: start the door walk within this distance of the car
const NEAR128: f32 = 40.0; // GUESSED: farther party members keep the old hidden ride
const SLOW128: f32 = 3.0; // GUESSED: car speed (m/s) under which party members walk to / from the doors

struct Ride {
    car: VehicleId,
    slot: usize,
    seat: Seat,
    seq: Option<Seq>,
    sit_t: f32,
    /// This frame: clip, time, looping, world body transform.
    frame: (String, f32, bool, Mat4),
    /// car131 NPC131: a mission NPC seated by the script (not a party member).
    npc: bool,
    /// car131b KILL158: killed in the seat (held death clip).
    dead158: bool,
    /// car137 BAIL137: seconds the car has been moving fast without the player.
    bail137: f32,
}

#[derive(Default)]
struct State {
    rides: HashMap<u64, Ride>,
    /// Party members walking on foot to the player's car (not hidden).
    walk: Vec<u64>,
    /// fix154 SEAT132: party members left outside the player's car (no free seat), waiting on foot.
    out132: Vec<u64>,
    /// car137 JACK137 (#192): script-seated NPC drivers pulled out of the player's car (actor id, car) - not re-seated while he drives it.
    jacked137: Vec<(u64, VehicleId)>,
}

static ST: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::default()));

/// 1 = in / at a car (Actors::car128 moves + poses it), 2 = walking to the player's car on foot, 0 = old logic.
pub(super) fn mode(id: u64) -> u8 {
    let Ok(st) = ST.lock() else { return 0 };
    if st.rides.contains_key(&id) { 1 } else if st.walk.contains(&id) { 2 } else if st.out132.contains(&id) { 3 } /* fix154 SEAT132 */ else if EX131.lock().is_ok_and(|e| e.contains_key(&id)) { 1 } else { 0 } // car131b COPOUT131
}

/// Clip, time, looping, world transform of a party member in / at a car this frame.
pub(super) fn pose(id: u64) -> Option<(String, f32, bool, Mat4)> {
    ST.lock().ok()?.rides.get(&id).map(|r| r.frame.clone())
        .or_else(|| EX131.lock().ok()?.get(&id).map(|e| e.frame.clone())) // car131b COPOUT131
}

/// car131b COPOUT131 (#161 rest, USER s129 'NPC drivers pop out'): police officers of a response car that pulled up were spawned
/// 0.8 m beside the halted car (police.rs coord34 unload34) = pop-out. Now each officer starts in his seat (k 0 driver locator,
/// 1 front_passenger, 2/3 rear_left/right_passenger) and plays the retail exit of that side (Seq::exit_seat128: 'vehicle open door
/// inside' gml1_dr_open_in / gml1_pa_open_in + 'vehicle exit driver/pass <tier>' gml1_*_gtout_<tier>, VERIFIED GML1_Vehicles.xtbl),
/// then fights from the door. The car is taken as standing still for the ~2 s exit (GUESSED: it halted, speed < 1 m/s). No seat
/// locator / clips not loaded = the old spawn beside the car. Traffic doors do not swing (traffic cars draw no door parts here).
/// STILWATER_COPOUT131=0 = old.
pub fn copout131_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_COPOUT131").map_or(true, |v| v.trim() != "0"))
}
struct Exit131 {
    m: Mat4,
    seq: Seq,
    /// traffic car id + door index (0 driver side / 1 passenger side) whose front door this exit swings
    door: Option<(u32, usize)>,
    age: f32,
    frame: (String, f32, bool, Mat4),
}
static EX131: LazyLock<Mutex<HashMap<u64, Exit131>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// car131b COPOUT131: front door open fraction per traffic car [driver side, passenger side] + seconds since set. The door stays as
/// the exit clip left it (retail officers leave the doors open, GUESSED) for DOOR_KEEP131 s.
static DOORS131: LazyLock<Mutex<HashMap<u32, ([f32; 2], f32)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
const DOOR_KEEP131: f32 = 30.0;
/// car131b COPOUT131: front doors of traffic car `id` (traffic.rs instances swings the door parts), None = closed / not ours.
pub fn traffic_doors131(id: u32) -> Option<[f32; 2]> {
    if !copout131_on() { return None; }
    DOORS131.lock().ok()?.get(&id).map(|d| d.0).filter(|d| d[0].max(d[1]) > 1e-3)
}

/// car136 EXIT136 (#161): a traffic driver getting out swings his front door like COPOUT131 (door `di` 0 driver / 1 passenger side).
pub fn set_door136(id: u32, di: usize, f: f32) {
    if !copout131_on() || di > 1 { return; }
    if let Ok(mut d) = DOORS131.lock() { let v = d.entry(id).or_insert(([0.0; 2], 0.0)); v.0[di] = f; v.1 = 0.0; }
}
/// car136 EXIT136: the door keep timer of DOORS131 runs in step_exit131 (police.rs, only while officers exit); traffic exits age it here.
pub fn age_doors136(dt: f32) {
    if let Ok(mut d) = DOORS131.lock() { d.retain(|_, v| { v.1 += dt; v.1 < DOOR_KEEP131 }); }
}

/// car137 JACK137 (#192, USER s137 'carjacking a car with a gang member inside: the player sits on his lap'): a mission NPC the
/// script seated as DRIVER (NPC131 ride) stayed in the driver seat while the player got in - a dead one (KILL158 held death clip)
/// forever, a live one whenever the script did not drop him from seats35. Now, once the player opens that car's driver door (his
/// enter Seq swings door 0 past JACK137_OPEN) or sits in it, a live driver is pulled out with the retail carjack victim clip
/// ('vehicle pulled normal driver' gml1_dr_pdout_a, VERIFIED GML1_Vehicles.xtbl = EXIT136 traffic victims) and a dead one is dropped
/// on the ground beside the driver door (GUESSED: no corpse-pull clip used; lies in his death pose). Not re-seated while the player
/// is in that car. STILWATER_JACK137=0 = old.
pub fn jack137_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_JACK137").map_or(true, |v| v.trim() != "0"))
}
/// car137 JACK137: this NPC was pulled out of the car the player is in (Actors::update skips the script's seat40 hidden ride).
pub(super) fn jacked137(id: u64) -> bool {
    jack137_on() && ST.lock().is_ok_and(|st| st.jacked137.iter().any(|j| j.0 == id))
}
const JACK137_OPEN: f32 = 0.3;
/// bugs143 DOORSHUT143 (#229): a party member was 'seated' on the first frame of his close-door clip (that early hand-over is for the
/// PLAYER, who may drive off at once): the retail close clip (gml1_*_close_in) never played and the door stayed wide open until the car
/// moved. Now he finishes the clip and pulls the door shut. STILWATER_DOORSHUT143=0 = old.
fn doorshut143_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DOORSHUT143").map_or(true, |v| v.trim() != "0"))
}
/// car137 BAIL137 (#191, USER s137 'homies do not bail out of a MOVING car with the player'): a seated party member waited for the car
/// to drop under SLOW128 before getting out. Now, once the player has left (or is leaving) a car still faster than SLOW128, every
/// seated party member dives out of his seat with the retail dive clip (Seq::bail_seat137: gml1_pa_dvout / gml1_dr_dive + land hard
/// gml1_fl_hrd, VERIFIED names GML1_Vehicles.xtbl), carried by the car's speed like the player's dive (car32), then follows on foot.
/// Delay after the player BAIL137_DELAY per seat order (GUESSED). STILWATER_BAIL137=0 = old (wait until the car is slow).
pub fn bail137_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BAIL137").map_or(true, |v| v.trim() != "0"))
}
const BAIL137_DELAY: f32 = 0.25; // GUESSED: seconds between the player's bail and each homie's (front passenger first) // GUESSED: driver door open fraction at which the occupant is pulled

/// car137 CARHIT137 (#187, USER s137 'the car drives straight THROUGH the tss02 gang members - they ragdoll, the car is not affected'):
/// CARACT124 pushed / knocked the actor but left the car untouched. Now every knock / kill hit by the PLAYER's car is a momentum
/// exchange on the car side: dv = -n * (1 + e) * m_ped / (m_car + m_ped) * closing along the push normal n (car mass = retail handling
/// Mass, VERIFIED vehicles.xtbl via sim.mass; m_ped CARHIT137_PED_KG and e CARHIT137_E GUESSED), plus a small yaw kick from the hit's
/// side offset (GUESSED). STILWATER_CARHIT137=0 = old.
pub fn carhit137_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARHIT137").map_or(true, |v| v.trim() != "0"))
}
const CARHIT137_PED_KG: f32 = 80.0; // GUESSED (no retail human mass found: anim_simulation.xtbl masses are cloth props)
const CARHIT137_E: f32 = 0.2; // GUESSED restitution of a body hit
pub(crate) fn carhit137(drive: &crate::drive::Drive, phys: &mut PhysicsWorld, hits: &[(Vec3, Vec3, f32)]) {
    if hits.is_empty() || !carhit137_on() { return; }
    let Some(id) = drive.driving_id() else { return };
    let Some(v) = phys.vehicle_mut(id) else { return };
    let centre = v.sim.position + v.sim.rotation * v.chassis.center;
    for &(bc, n, imp) in hits {
        if (bc - centre).length() > 1.0 || n == Vec3::ZERO { continue; } // another car's box
        let mc = v.sim.mass.max(100.0);
        let k = (1.0 + CARHIT137_E) * CARHIT137_PED_KG / (mc + CARHIT137_PED_KG);
        let before = v.sim.velocity;
        let n = Vec3::new(n.x, 0.0, n.z).normalize_or_zero();
        let along = before.dot(n).max(0.0);
        v.sim.velocity -= n * (k * imp).min(along);
        // yaw kick: hit off the centre line turns the car a little towards that side (GUESSED 0.15 rad/s per m/s per m)
        let right = v.sim.rotation * Vec3::X;
        let lat = n.dot(right);
        v.sim.angular_velocity.y += -lat * k * imp * 0.15;
        log::info!("carhit137: player car {:?} ({:.0} kg) hit a body at {imp:.1} m/s -> speed {:.2} -> {:.2} m/s (dv {:.2})", id, mc, before.length(), v.sim.velocity.length(), (before - v.sim.velocity).length());
    }
}

fn seat_for(car: &sr_vehicle::Car, k: usize) -> Option<Seat> {
    let (name, side, _) = SLOTS[k];
    if k == 0 {
        // front passenger: the player's own passenger seat (SR2 cars: their passenger point / mirrored driver seat)
        return Some(crate::veh_enter::seat(car, side));
    }
    crate::veh_enter::seat_named128(car, name, side).or_else(|| sr2_rear137(car, side)) // car137 SEAT137: SR2 rear seats
}

/// car137 SEAT137 (#188 v2): SR2 cars have no rear_left/right_passenger locators (job 13501: sr2_car_4dr_standard03 'retail doors 4'
/// still 2 seats - SEAT137's door rule passed but seat_for found no locator). Their seats are 'passenger*' locators (SR2 naming, as
/// veh55 SR2DOOR55 uses for the front passenger): the rear seat of a side = the front-most 'passenger*' point on that side (+X driver /
/// -X passenger) at least SR2REAR137_DZ behind the driver locator (GUESSED gap; logged once per car type). STILWATER_SEAT137=0 = none.
fn sr2_rear137(car: &sr_vehicle::Car, side: f32) -> Option<Seat> {
    if std::env::var("STILWATER_SEAT137").is_ok_and(|v| v.trim() == "0") || !car.name.to_ascii_lowercase().starts_with("sr2_") { return None; }
    const SR2REAR137_DZ: f32 = 0.5;
    let (dx, dz) = car.locator("driver").map(|l| (l.position[0], l.position[2]))?;
    let dsign = if dx < 0.0 { -1.0 } else { 1.0 }; // driver side sign of this model
    let pts: Vec<(&str, Vec3)> = car.locators.iter().filter(|l| l.name.to_ascii_lowercase().starts_with("passenger")).map(|l| (l.name.as_str(), Vec3::from(l.position))).collect();
    static LOGGED: LazyLock<Mutex<Vec<String>>> = LazyLock::new(|| Mutex::new(Vec::new()));
    if let Ok(mut g) = LOGGED.lock() && !g.contains(&car.name) {
        g.push(car.name.clone());
        log::info!("seat137: {} driver x {dx:.2} z {dz:.2} passenger locators {:?}", car.name, pts.iter().map(|(n, p)| format!("{n} ({:.2},{:.2},{:.2})", p.x, p.y, p.z)).collect::<Vec<_>>());
    }
    let p = pts.iter().map(|x| x.1).filter(|p| p.x * side * dsign > 0.1 && p.z < dz - SR2REAR137_DZ).max_by(|a, b| a.z.total_cmp(&b.z))?;
    let mut s = crate::veh_enter::seat(car, side);
    s.seat = p;
    let h = s.seat.y - s.ground_y;
    s.tier = if h > 0.75 { "hi" } else if h < 0.48 { "low" } else { "med" };
    Some(s)
}

/// car130 REAR130 (#154): a 2-door car (retail vehicle file name car_2dr_* / truck_2dr_*, VERIFIED naming of every SR1 .car_xbox2) has
/// no rear doors: its rear seat locators (rear_left/right_passenger) are not offered to a party member (he walked to a rear door that
/// does not exist and opened it in the air) -> front passenger seat only, else the old hidden ride. STILWATER_REAR130=0 = old.
fn two_door130(car: &sr_vehicle::Car) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_REAR130").map_or(true, |v| v.trim() != "0")) && car.name.to_ascii_lowercase().contains("_2dr_")
}

/// car135 SEAT135 (#176, USER s134 shot 01: 2-door lowrider, Troy opened an invisible rear door): the door count comes from the
/// RETAIL door list of the vehicle file (.car_xbox2 header +0x04 = CarFile.doors, VERIFIED job 13400 sr-vehicle test car135_doors on
/// every SR1 vehicle), not from the *_2dr_* name: car_4dr_lowrider01 ('Compton') has only 2 doors (front, z 1.01) but rear seat
/// locators; van_4dr_01 has one rear (sliding) door on the right only. A rear seat is offered only when a door on its side sits
/// behind the front seat locator (every SR1 front door hinge is ahead of the front seat, every rear door behind it: VERIFIED same dump).
/// Cars without a door list (SR2 cars, forklift ...) keep the REAR130 name rule. STILWATER_SEAT135=0 = old (name rule only).
pub fn seat135_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SEAT135").map_or(true, |v| v.trim() != "0"))
}
/// car135 SEAT135: may party seat slot `k` (0 front passenger, 1 rear left, 2 rear right) be used in `car`?
fn slot_ok135(car: &sr_vehicle::Car, k: usize) -> bool {
    if k == 0 { return true; }
    if !seat135_on() || car.doors.is_empty() { return !two_door130(car); }
    // seat137 (USER s137 14:13/14:14: SR2 wagon sr2_car_4dr_standard09 'retail doors 5' and sedan sr2_car_4dr_standard03 'doors 4'
    // both got 2 seats -> 'Get into a 4-door car'): the door-behind-the-front-seat test below is VERIFIED on SR1 .car_xbox2 only;
    // SR2 door parts use another frame and never pass it. SR2 cars: >= 4 doors (5 = wagon tailgate) or a *_4dr_* name = rear seats.
    // STILWATER_SEAT137=0 = old.
    if std::env::var("STILWATER_SEAT137").map_or(true, |v| v.trim() != "0") && car.name.to_ascii_lowercase().starts_with("sr2_") {
        return car.doors.len() >= 4 || car.name.to_ascii_lowercase().contains("_4dr_");
    }
    let Some(rear) = car.locators.iter().find(|l| l.name.eq_ignore_ascii_case(SLOTS[k].0)) else { return !two_door130(car) };
    let front_z = car.locators.iter().find(|l| l.name.eq_ignore_ascii_case("front_passenger") || l.name.eq_ignore_ascii_case("driver")).map_or(f32::MAX, |l| l.position[2]);
    car.doors.iter().filter_map(|&i| car.parts.iter().find(|p| p.index == i)).any(|p| {
        let t = p.world.translation;
        t.x * rear.position[0] > 0.0 && t.z < front_z
    })
}

fn yaw_of(m: &Mat4) -> f32 {
    let f = m.transform_vector3(Vec3::Z);
    f.x.atan2(f.z)
}

impl Actors {
    /// follow128 CAR128 (#62): party members get into the player's car, ride visible, get out with him. Returns the
    /// passenger front door open fraction per car for Drive (set_door45). Called by the app before the mission update.
    /// car131 NPC131: `npc` = mission NPCs the script seated (actor lower case, car, seat 0 = driver); doors = (car, 0 driver / 1 passenger, open).
    pub(crate) fn car128(&mut self, inp: &In128, npc: &[(String, VehicleId, usize)], phys: &PhysicsWorld, dt: f32) -> Vec<(VehicleId, usize, f32)> {
        let mut doors = Vec::new();
        if std::env::var("STILWATER_NPC131_QA").is_ok() && let Ok(mut q) = NPC131_QA.lock() { // car131 QA only
            let who = std::env::var("STILWATER_NPC131_QA_ACTOR").unwrap_or_default();
            // QA_ACTOR=#player# (#154 REAR130 look): the player's car while a party member walks to / gets in or out of it
            let busy: Vec<VehicleId> = if who == "#player#" { ST.lock().map(|st| st.rides.values().filter(|r| r.seq.is_some()).map(|r| r.car).chain(inp.player.filter(|_| !st.walk.is_empty()).map(|p| p.0)).collect()).unwrap_or_default() } else { Vec::new() };
            let seated = |id: VehicleId| if who == "#player#" { busy.contains(&id) } else { npc.iter().any(|x| x.1 == id && x.2 == 0 && (who.is_empty() || x.0.eq_ignore_ascii_case(&who))) };
            if q.is_none_or(|(id, _, t, _)| t > 30.0 || inp.cars.iter().all(|c| c.0 != id)) && let Some(c) = inp.cars.iter().find(|c| seated(c.0)) { *q = Some((c.0, c.1, 0.0, 0.0)); }
            if let Some((id, m, t, v)) = q.as_mut() {
                if let Some(c) = inp.cars.iter().find(|c| c.0 == *id) { *m = c.1; *v = c.3.length(); }
                *t = if seated(*id) { 0.0 } else { *t + dt };
            }
        }
        let Ok(mut guard) = ST.lock() else { return doors };
        let st = &mut *guard;
        st.walk.clear();
        // follow129 SEATS129 (#62): seat count of the player's car for the retail script call vehicle_get_num_seats
        // (tss02.lua:146 shows tss02_find_car when < 4 seats): driver + every party seat locator the car has.
        let n129 = inp.player.and_then(|(pid, _, _)| inp.cars.iter().find(|c| c.0 == pid)).map_or(0, |c| 1 + (0..SLOTS.len()).filter(|k| seat_for(c.2, *k).is_some() && (*k == 0 || !seat132_on() || slot_ok135(c.2, *k))).count() as u8); // follow129 // fix154 SEAT132: 2-door = 2 seats // car135 SEAT135: retail door list
        if PLAYER_SEATS129.swap(n129, std::sync::atomic::Ordering::Relaxed) != n129 && n129 > 0 { let nm = inp.player.and_then(|(pid, _, _)| inp.cars.iter().find(|c| c.0 == pid)).map_or(String::new(), |c| format!("{} retail doors {}", c.2.name, c.2.doors.len())); log::info!("seats129: the player's car has {n129} seats (vehicle_get_num_seats) {nm}"); } // follow129 // car135: + type + door count
        if !car128_on() || self.fight.car128.is_empty() {
            st.rides.clear();
            crate::board145::clear(); // homie145
            st.out132.clear(); // fix154
            return doors;
        }
        // fix154 SEAT132: left-out party members wait while the player is in / getting out of his car, then follow normally
        if inp.player.is_none() || !seat132_on() { st.out132.clear(); }
        st.jacked137.retain(|j| inp.player.is_some_and(|p| p.0 == j.1)); // car137 JACK137
        {
            let list = &self.list;
            st.out132.retain(|id| list.iter().any(|a| a.id == *id && a.alive && a.follow));
        }
        let list: &mut Vec<Actor> = &mut self.list;
        // play140 #202 EXIT140: a party member dismissed while seated (tss01a_end: party_dismiss + vehicle_exit('tss01a_troy') at
        // Freckle Bitch's) gets out with the retail door + get-out clips (was: ride dropped -> popped out beside the car).
        if exit140_on() {
            for (id, r) in st.rides.iter_mut() {
                if r.npc || r.seq.is_some() { continue; }
                if list.iter().any(|a| a.id == *id && a.alive && !a.follow) && let Some(s) = Seq::exit_seat128(0, r.seat) {
                    log::info!("exit140: dismissed party member (id {id}) gets out of the {} seat of car {:?} ({})", slot_name131(r.slot), r.car, s.clip);
                    r.seq = Some(s);
                }
            }
        }
        st.rides.retain(|id, r| list.iter().any(|a| a.id == *id && (a.alive || (kill158_on() && r.npc && (r.seq.is_none() || r.dead158))) && (a.follow || r.npc || (exit140_on() && r.seq.as_ref().is_some_and(|s| s.exit))))); // car131: + seated mission NPCs // car131b KILL158: + killed in the seat // play140 EXIT140: + exiting after a dismiss
        let car_of = |id: VehicleId| inp.cars.iter().find(|c| c.0 == id);
        // New rides: party members near the player's car (not while he is getting out).
        if let Some((pid, ph, pside)) = inp.player
            && ph != 2
            && let Some(&(cid, m, car, vel, open)) = car_of(pid)
        {
            // the player getting in through the passenger door slides over: wait until he sits
            let can_start = ph == 1 || pside > 0.0;
            let b145 = crate::board145::on(); // homie145 BOARD145 (#240 #241 #245)
            if b145 { crate::board145::retain(|id| list.iter().any(|a| a.id == id && a.alive && a.follow && a.h188.down.is_none() && a.seat40.is_none()) && !st.rides.contains_key(&id)); }
            let cpos = m.w_axis.truncate();
            let slow = vel.length() < SLOW128;
            let mut cand: Vec<(f32, usize)> = list.iter().enumerate()
                .filter(|(_, a)| a.alive && a.follow && a.h188.down.is_none() && a.seat40.is_none() && !st.rides.contains_key(&a.id))
                .map(|(i, a)| (Vec3::new(a.pos.x - cpos.x, 0.0, a.pos.z - cpos.z).length(), i)).collect();
            cand.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (d, i) in cand {
                let mut used: Vec<usize> = st.rides.values().filter(|r| r.car == cid).map(|r| r.slot).collect();
                if b145 { let me = list[i].id; used.extend(crate::board145::slots(cid).into_iter().filter(|s| s.0 != me).map(|s| s.1)); } // homie145: doors other homies are walking to
                let mine = if b145 { crate::board145::get(list[i].id).filter(|w| w.car == cid).map(|w| w.slot) } else { None }; // homie145: keep the chosen door
                let Some((slot, seat)) = (0..SLOTS.len()).filter(|k| !used.contains(k) && slot_ok135(car, *k) && mine.is_none_or(|m| m == *k)) /* homie145 */ /* car135 SEAT135 (was: *k == 0 || !two_door130) */.find_map(|k| seat_for(car, k).map(|s| (k, s))) else {
                    // fix154 SEAT132: no seat -> stays on foot (was: the old hidden ride)
                    let a = &list[i];
                    if seat132_on() && !st.out132.contains(&a.id) {
                        st.out132.push(a.id);
                        FIND132.store(true, std::sync::atomic::Ordering::Relaxed);
                        log::info!("seat132: {} has no seat in car {:?} ({:.1} m) -> stays on foot, waits (find-car hint)", a.name, cid, d);
                    }
                    continue;
                };
                let a = &mut list[i];
                st.out132.retain(|x| *x != a.id); // fix154
                // homie145 BOARD145: he walks / sprints to his door on foot (Actors::update, board145::steer), the retail door + get-in
                // sequence starts AT the door while the car is slower than SLOW128; no pop unless far away / stuck (logged 'WARP').
                let mut warp145 = None;
                let mut at_door145 = false;
                if b145 {
                    if !can_start { crate::board145::drop_walk(a.id); st.walk.push(a.id); continue; }
                    if mine.is_none() {
                        let pl = m.inverse().transform_point3(a.pos);
                        let Some(s) = Seq::enter_with128(0, car, pl, 0.0, seat.side, 0.0, 2.9, Some(seat)) else { continue }; // clips not loaded: old
                        crate::board145::begin(a.id, cid, slot, s.start145());
                        log::info!("board145: {} goes to the {} door of car {cid:?} on foot ({d:.1} m, car {:.1} m/s)", a.name, SLOTS[slot].0, vel.length());
                    }
                    let (dd, stuck) = crate::board145::track(a.id, &m, a.pos, vel.with_y(0.0).length(), dt);
                    let seen = super::seen125(phys, a.pos);
                    use crate::board145 as b;
                    if dd > b::WARP_FAR || (dd > b::WARP_HIDDEN && !seen) { warp145 = Some("too far"); }
                    else if stuck > if seen { b::STUCK_SEEN } else { b::STUCK_HIDDEN } { warp145 = Some("no way to the door"); }
                    at_door145 = slow && dd < b::HANDOVER && (m.w_axis.y - a.pos.y).abs() < 2.5;
                    if let Some(why) = warp145 { log::info!("board145: WARP {} into the {} seat ({why}: {dd:.1} m from the door, {stuck:.1} s without progress, seen {seen}, car {:.1} m/s)", a.name, SLOTS[slot].0, vel.length()); }
                    else if !at_door145 { st.walk.push(a.id); continue; }
                    crate::board145::drop_walk(a.id);
                } else
                if d > NEAR128 { continue; }
                if !b145 && (!can_start || (slow && d > START128)) { // homie145: !b145
                    st.walk.push(a.id);
                    continue;
                }
                let seq = if if b145 { warp145.is_none() } else { slow } { // homie145
                    let inv = m.inverse();
                    let pl = inv.transform_point3(a.pos);
                    let fl = inv.transform_vector3(Vec3::new(a.yaw.sin(), 0.0, a.yaw.cos()));
                    let door0 = if slot == 0 { open[1] } else { 0.0 };
                    // approach speed 2.9 m/s = retail run approach (SLAP_SPEED 3.0 would slap the door open)
                    match Seq::enter_with128(0, car, pl, fl.x.atan2(fl.z), seat.side, door0, 2.9, Some(seat)) {
                        Some(mut s) => { if at_door145 { s.direct145(pl); } Some(s) } // homie145: the last steps only
                        None => continue, // player clips not loaded: old
                    }
                } else {
                    None
                };
                log::info!("car128: {} {} the {} seat of car {:?} ({:.1} m, tier {}, car {:.1} m/s)", a.name, if seq.is_some() { "walks to" } else { "is put in" }, SLOTS[slot].0, cid, d, seat.tier, vel.length());
                a.goal = None;
                st.rides.insert(a.id, Ride { car: cid, slot, seat, seq, sit_t: 0.0, frame: (String::new(), 0.0, true, Mat4::IDENTITY), npc: false, dead158: false, bail137: 0.0 });
            }
        }
        // homie145 BOARD145: the player gets out / has no car: homies still on their way just follow on foot
        if crate::board145::on() && inp.player.is_none_or(|p| p.1 == 2) {
            crate::board145::clear();
            if inp.player.is_some() { let ids: Vec<u64> = list.iter().filter(|a| a.alive && a.follow && a.h188.down.is_none() && a.seat40.is_none() && !st.rides.contains_key(&a.id) && !st.out132.contains(&a.id)).map(|a| a.id).collect(); st.walk.extend(ids); }
        }
        // car131 NPC131 (#157): mission NPCs the script seated -> visible at their seat (no walk-in: character_add_vehicle seats at once).
        if npc131_on() {
            for (name, cid, seat_i) in npc {
                let Some(a) = list.iter().find(|a| a.alive && !a.follow && a.name.eq_ignore_ascii_case(name)) else { static LOG139C: Mutex<Vec<String>> = Mutex::new(Vec::new()); if let Ok(mut l) = LOG139C.lock() && !l.contains(name) { l.push(name.clone()); log::info!("drv139: {name} seated in car {cid:?} - no living non-follower actor of that name (in list {}) -> not drawn", list.iter().any(|a| a.name.eq_ignore_ascii_case(name))); } continue }; // car139 #157 diag
                if st.rides.contains_key(&a.id) { continue; }
                if st.jacked137.iter().any(|j| j.0 == a.id) { continue; } // car137 JACK137: pulled out of the player's car
                let Some(&(_, _, car, _, _)) = car_of(*cid) else { static LOG139B: Mutex<Vec<String>> = Mutex::new(Vec::new()); if let Ok(mut l) = LOG139B.lock() && !l.contains(name) { l.push(name.clone()); log::info!("drv139: {} seated in car {:?} - not a Drive car -> hidden ride", a.name, cid); } continue }; // car139 #157 diag
                let (slot, seat) = if *seat_i == 0 {
                    (DRIVER131, Some(crate::veh_enter::seat(car, 1.0)))
                } else if *seat_i <= SLOTS.len() && slot_ok135(car, *seat_i - 1) { // car135 SEAT135 (was: *seat_i == 1 || !two_door130)
                    (*seat_i - 1, seat_for(car, *seat_i - 1))
                } else {
                    (0, None)
                };
                let Some(seat) = seat else { static LOG139: Mutex<Vec<String>> = Mutex::new(Vec::new()); if let Ok(mut l) = LOG139.lock() && !l.contains(name) { l.push(name.clone()); log::info!("drv139: {} script seat {seat_i} in {} has no seat locator -> hidden ride", a.name, car.name); } continue }; // no locator: old hidden ride // car139 #157 diag
                if st.rides.values().any(|r| r.car == *cid && r.slot == slot) { continue; } // seat taken (party member)
                log::info!("npc131: {} seated visible in the {} seat of car {:?} (script seat {seat_i}, tier {})", a.name, slot_name131(slot), cid, seat.tier);
                st.rides.insert(a.id, Ride { car: *cid, slot, seat, seq: None, sit_t: 0.0, frame: (String::new(), 0.0, true, Mat4::IDENTITY), npc: true, dead158: false, bail137: 0.0 });
            }
        }
        // Step every ride.
        let ids: Vec<u64> = st.rides.keys().copied().collect();
        let mut jacked137: Vec<(u64, VehicleId)> = Vec::new(); // car137 JACK137
        for id in ids {
            let Some(a) = list.iter_mut().find(|a| a.id == id) else { continue };
            let Some(r) = st.rides.get_mut(&id) else { continue };
            let Some(&(cid, m, _, vel, open137)) = car_of(r.car) else {
                log::info!("car128: {} car {:?} gone -> on foot at ({:.1},{:.1},{:.1})", a.name, r.car, a.pos.x, a.pos.y, a.pos.z);
                a.in_car = false;
                st.rides.remove(&id);
                continue;
            };
            // car137 JACK137 (#192): the player opens this car's driver door (or sits in it) while a script-seated NPC drives it
            if jack137_on() && r.npc && r.slot == DRIVER131 && r.seq.is_none()
                && inp.player.is_some_and(|p| p.0 == cid && p.1 != 2 && (p.1 == 1 || (p.2 > 0.0 && open137[0] > JACK137_OPEN))) {
                jacked137.push((id, cid));
                if !a.alive {
                    let local = r.seat.seat + Vec3::X * r.seat.side.signum() * 1.5; // GUESSED: 1.5 m outside the driver seat
                    let w = m.transform_point3(local);
                    let feet = phys.raycast_static(w + Vec3::Y * 1.5, Vec3::NEG_Y, 5.0).map_or(w, |g| g.point);
                    a.pos = feet;
                    a.in_car = false;
                    a.speed = 0.0;
                    log::info!("jack137: dead driver {} dropped out of car {:?} at ({:.1},{:.1},{:.1})", a.name, cid, feet.x, feet.y, feet.z);
                    st.rides.remove(&id);
                    continue;
                }
                if let Some(s) = Seq::exit_pulled136(0, r.seat) {
                    log::info!("jack137: {} pulled out of the driver seat of car {:?} ({})", a.name, cid, s.clip);
                    r.seq = Some(s);
                } else if let Some(s) = Seq::exit_seat128(0, r.seat) {
                    log::info!("jack137: {} gets out of the driver seat of car {:?} ({}, no pull clip)", a.name, cid, s.clip);
                    r.seq = Some(s);
                }
            }
            if !a.alive { // car131b KILL158: killed in the seat -> held retail death clip at the seat
                if !r.dead158 { r.dead158 = true; r.sit_t = 0.0; log::info!("kill158: {} killed in the {} seat of car {:?}", a.name, slot_name131(r.slot), cid); }
                r.sit_t += dt;
                a.in_car = true;
                let clip = if r.slot == DRIVER131 { "gml1_dr_dr_killd" } else if r.slot == 1 { "gml1_dp_dr_killd" } else { "gml1_pa_dr_killd" };
                let world = m * Mat4::from_translation(r.seat.seat);
                a.pos = world.w_axis.truncate();
                a.yaw = yaw_of(&world);
                r.frame = (clip.to_string(), r.sit_t, false, world);
                continue;
            }
            let player_here = inp.player.is_some_and(|p| p.0 == cid && p.1 != 2);
            // car131 NPC131: a seated mission NPC stays while the script keeps him in this car's seat
            let stay = if r.npc { npc.iter().any(|x| x.1 == cid && a.name.eq_ignore_ascii_case(&x.0)) } else { player_here };
            // seated and the player got out (or left the car): get out too once the car is slow
            if r.seq.is_none() && !stay && vel.length() < SLOW128 {
                if let Some(s) = Seq::exit_seat128(0, r.seat) {
                    log::info!("car128: {} gets out of the {} seat ({})", a.name, slot_name131(r.slot), s.clip);
                    r.seq = Some(s);
                }
            } else if bail137_on() && !r.npc && r.seq.is_none() && !stay && vel.length() >= SLOW128 { // car137 BAIL137 (#191)
                r.bail137 += dt;
                if r.bail137 >= BAIL137_DELAY * (r.slot as f32 + 1.0) && let Some(s) = Seq::bail_seat137(0, r.seat, (glam::Quat::from_mat4(&m), m.w_axis.truncate()), vel) {
                    log::info!("bail137: {} dives out of the {} seat of car {:?} at {:.1} m/s ({})", a.name, slot_name131(r.slot), cid, vel.length(), s.clip);
                    r.seq = Some(s);
                }
            }
            // homie145 BOARD145: the car drove off before he had a hand on the door -> back on foot after it (was: dragged along)
            if crate::board145::on() && !r.npc && vel.length() > SLOW128 + 0.5 && player_here && r.seq.as_ref().is_some_and(|s| !s.exit && s.phase == Phase::Approach) {
                log::info!("board145: car {cid:?} drove off ({:.1} m/s) before {} reached the door -> runs after it", vel.length(), a.name);
                a.in_car = false;
                st.rides.remove(&id);
                st.walk.push(id);
                continue;
            }
            let mut out = false;
            let mut world137 = false; // car137 BAIL137: frame body already in world space (dive)
            let (name, t, looping, body) = if let Some(seq) = r.seq.as_mut() {
                let fr = seq.step(dt);
                world137 = fr.world;
                if let Some(f) = fr.door { if r.slot == 0 { doors.push((cid, 1, f)); } else if r.slot == DRIVER131 { doors.push((cid, 0, f)); } else if crate::veh_enter::door142_on() && (r.slot == 1 || r.slot == 2) { doors.push((cid, r.slot + 1, f)); } } // car131: + driver door // car142 DOOR142: rear seats swing their rear door (slot 2 / 3)
                if seq.exit && fr.done {
                    let (end, yaw_l) = seq.exit_end();
                    let w = m.transform_point3(end);
                    let bail = seq.bail_end(); // car137 BAIL137: dive end in world space
                    let w = bail.map_or(w, |b| b.0);
                    let feet = phys.raycast_static(w + Vec3::Y * 1.2, Vec3::NEG_Y, 4.0).map_or(w, |g| g.point);
                    a.pos = feet;
                    a.yaw = bail.map_or(yaw_of(&m) + yaw_l - std::f32::consts::PI, |b| b.1);
                    a.in_car = false;
                    a.speed = 0.0;
                    a.goal = None;
                    out = true;
                    log::info!("car128: {} out of the car at ({:.1},{:.1},{:.1})", a.name, feet.x, feet.y, feet.z);
                    (String::new(), 0.0, false, Mat4::IDENTITY)
                } else {
                    // hidden from the crowd / car / separation passes once at the door (not drawn hidden: instances use the pose)
                    a.in_car = seq.exit || seq.phase != Phase::Approach;
                    if !seq.exit && (if doorshut143_on() { fr.done } else { fr.seated || fr.done }) { // bugs143 DOORSHUT143
                        log::info!("car128: {} seated ({})", a.name, sit_clip131(r.slot, vel.length()));
                        r.seq = None;
                        r.sit_t = 0.0;
                    }
                    (fr.anim.name.clone(), fr.anim.time, fr.anim.looping, fr.body)
                }
            } else {
                a.in_car = true;
                r.sit_t += dt;
                (sit_clip131(r.slot, vel.length()).to_string(), r.sit_t, true, Mat4::from_translation(r.seat.seat)) // car131: + driver clip
            };
            if out {
                st.rides.remove(&id);
                continue;
            }
            let world = if world137 { body } else { m * body }; // car137 BAIL137
            a.pos = world.w_axis.truncate();
            a.yaw = yaw_of(&world);
            a.speed = 0.0;
            r.frame = (name, t, looping, world);
        }
        st.jacked137.extend(jacked137); // car137 JACK137
        if exit140_on() { // play140 #202: vehicle_exit_check_done waits while the NPC still has a ride (seated / getting out)
            let riding: Vec<String> = st.rides.keys().filter_map(|id| list.iter().find(|a| a.id == *id).map(|a| a.name.to_ascii_lowercase())).collect();
            crate::beat140::exit_pending_keep(&riding);
        }
        doors
    }
}

/// homie145 QA: drop every ride / walk state (the QA puts the homies somewhere else).
pub(crate) fn qa_clear145() { if let Ok(mut st) = ST.lock() { st.rides.clear(); st.walk.clear(); } crate::board145::clear(); }

impl Actors {
    /// car131b COPOUT131: actor `name` (just spawned) gets out of seat `k` of the standing car `m` (world) with the retail clips.
    /// false = no seat / clips: caller keeps the old placement.
    pub(crate) fn exit131(&mut self, name: &str, m: Mat4, car: &sr_vehicle::Car, k: usize, tcar: Option<u32>) -> bool {
        if !copout131_on() || !car128_on() || self.fight.car128.is_empty() { return false; }
        let seat = match k {
            0 => Some(crate::veh_enter::seat(car, 1.0)),
            1..=3 if slot_ok135(car, k - 1) => seat_for(car, k - 1), // car135 SEAT135 (was: k == 1 || !two_door130)
            _ => None,
        };
        let Some(seat) = seat else { return false };
        let Some(mut seq) = Seq::exit_seat128(0, seat) else { return false };
        let Some(a) = self.list.iter_mut().find(|a| a.name == name && a.alive) else { return false };
        let fr = seq.step(0.0);
        let world = m * fr.body;
        a.in_car = true;
        a.speed = 0.0;
        a.goal = None;
        a.pos = world.w_axis.truncate();
        a.yaw = yaw_of(&world);
        log::info!("copout131: {} gets out of the {} seat ({}, tier {}) at ({:.1},{:.1},{:.1})", a.name, if k == 0 { "driver" } else { SLOTS[k - 1].0 }, seq.clip, seat.tier, a.pos.x, a.pos.y, a.pos.z);
        let id = a.id;
        let Ok(mut ex) = EX131.lock() else { return false };
        ex.insert(id, Exit131 { m, seq, door: tcar.filter(|_| k <= 1).map(|t| (t, k)), age: 0.0, frame: (fr.anim.name.clone(), fr.anim.time, fr.anim.looping, world) });
        true
    }

    /// car131b COPOUT131: step the seat exits of this Actors set (call before `update`).
    pub(crate) fn step_exit131(&mut self, phys: &PhysicsWorld, dt: f32) {
        let Ok(mut ex) = EX131.lock() else { return };
        if ex.is_empty() { return; }
        ex.retain(|_, e| { e.age += dt; e.age < 12.0 }); // actors removed meanwhile (12 s >> the ~2 s exit)
        if let Ok(mut d) = DOORS131.lock() { d.retain(|_, v| { v.1 += dt; v.1 < DOOR_KEEP131 }); }
        let ids: Vec<u64> = ex.keys().copied().collect();
        for id in ids {
            let Some(a) = self.list.iter_mut().find(|a| a.id == id) else { continue }; // another Actors set
            let Some(e) = ex.get_mut(&id) else { continue };
            if !a.alive { a.in_car = false; ex.remove(&id); continue; }
            let fr = e.seq.step(dt);
            if let (Some((tc, di)), Some(f)) = (e.door, fr.door) && let Ok(mut d) = DOORS131.lock() { let v = d.entry(tc).or_insert(([0.0; 2], 0.0)); v.0[di] = f; v.1 = 0.0; }
            if fr.done {
                let (end, yaw_l) = e.seq.exit_end();
                let w = e.m.transform_point3(end);
                let feet = phys.raycast_static(w + Vec3::Y * 1.2, Vec3::NEG_Y, 4.0).map_or(w, |g| g.point);
                a.pos = feet;
                a.yaw = yaw_of(&e.m) + yaw_l - std::f32::consts::PI;
                a.in_car = false;
                a.speed = 0.0;
                a.goal = None;
                log::info!("copout131: {} out of the car at ({:.1},{:.1},{:.1}) after {:.2} s", a.name, feet.x, feet.y, feet.z, e.age);
                ex.remove(&id);
                continue;
            }
            let world = e.m * fr.body;
            a.in_car = true;
            a.pos = world.w_axis.truncate();
            a.yaw = yaw_of(&world);
            a.speed = 0.0;
            e.frame = (fr.anim.name.clone(), fr.anim.time, fr.anim.looping, world);
        }
    }
}
