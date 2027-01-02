// SPDX-License-Identifier: Apache-2.0
//! gang175 (session 175): #264 police notoriety sender rules + #58/#84 street / mission gang fight upgrades.
//!
//! NOTOR175 (#264, STILWATER_NOTOR175=0 = old): the retail SENDER of notoriety events. VERIFIED in the exe (generated/ recomp):
//! - sub_82481EE8 (bullet / explosion hit) and sub_82481D50 (assault) keep a 25-slot list per player (player+21476 / +21276) of
//!   recently attacked people; a person hit again within 15000 ms sends NO new event, it only restarts the notoriety decay delay
//!   (sub_8247D238 / sub_8247D2D0 / sub_821D2CE0 -> sub_821D2468). Before: one 20-point 'civilian shooting' per BULLET.
//! - player+3592 bit 0x10 (set by sub_82481EE8, cleared once per player update in sub_8247E248 / sub_8247E850): at most ONE
//!   shooting event per frame (a shotgun blast into a group = one event).
//! - police and gang victims are always 'detected' for shooting / assault (r27 = 1), civilians only when a cop sees it.
//! - the kill (sub_82482098) is a separate event without a cooldown, sent on top of the shooting event of the same bullet.
//! - rocket launchers (sub_825BF760: rpg_launcher / rpg_laser) multiply the points by 3 (sub_821D2840 r7).
//! - every event restarts the decay delay when it is processed, also when the level is already at Max_Level (sub_821D2840).
//! - fists / melee weapons = 'civilian assault' (Max_Level 0 for the police = no points), not 'civilian shooting'.
use sr_gameplay::{Faction, NotorietyEvent};

pub fn notor175_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NOTOR175").map_or(true, |v| v.trim() != "0"))
}

/// Retail list size and cooldown (sub_8247D238 r5 = 25, r6 = 15000 ms).
pub const SLOTS175: usize = 25;
pub const COOL175: f32 = 15.0;

/// One retail 'recently attacked' list.
#[derive(Clone, Debug, Default)]
pub struct Recent175(Vec<(u64, f32)>);
impl Recent175 {
    /// true = attacked less than 15 s ago (no new event). Otherwise the person is (re)listed at `now`.
    pub fn seen(&mut self, id: u64, now: f32) -> bool {
        if self.0.iter().any(|(i, t)| *i == id && now - *t <= COOL175) { return true; }
        self.0.retain(|(i, t)| *i != id && now - *t <= COOL175);
        if self.0.len() < SLOTS175 { self.0.push((id, now)); } // retail: a full list drops the newcomer (he can send again)
        false
    }
}

#[derive(Clone, Debug, Default)]
pub struct Sender175 {
    shot: Recent175,
    assault: Recent175,
    /// game time of the last shooting event (one per frame)
    last_shot: Option<f32>,
}

/// What one hit sends: events (faction, event, 'detected' forced) and whether only the decay delay restarts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sent175 {
    pub events: Vec<(Faction, NotorietyEvent, bool)>,
    pub refresh: Option<Faction>,
}

impl Sender175 {
    /// `melee` = fists, melee weapons and the player's car (assault), else bullets / explosions / fire (shooting).
    pub fn hit(&mut self, id: u64, faction: Option<Faction>, killed: bool, melee: bool, now: f32) -> Sent175 {
        let mut out = Sent175::default();
        let f = faction.unwrap_or(Faction::Police);
        if melee {
            if self.assault.seen(id, now) { out.refresh = Some(f); } else {
                out.events.push((f, match faction { None => NotorietyEvent::CivilianAssault, Some(Faction::Police) => NotorietyEvent::PoliceAssault, Some(_) => NotorietyEvent::GangAssault }, faction.is_some()));
            }
        } else if self.last_shot != Some(now) {
            if self.shot.seen(id, now) { out.refresh = Some(f); } else {
                out.events.push((f, match faction { None => NotorietyEvent::CivilianShooting, Some(Faction::Police) => NotorietyEvent::PoliceShooting, Some(_) => NotorietyEvent::GangShooting }, faction.is_some()));
                self.last_shot = Some(now);
            }
        }
        if killed {
            out.events.push((f, match faction { None => NotorietyEvent::CivilianKill, Some(Faction::Police) => NotorietyEvent::PoliceKill, Some(_) => NotorietyEvent::GangKill }, false));
        }
        out
    }
}

/// Stable id for hits that only know the seeded preset name (car hits).
pub fn name_id175(preset: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    preset.hash(&mut h);
    h.finish() | 1 << 63
}

// ---------------------------------------------------------------------------------------------------------------------
// #58 / #84 gang fights (default ON since s176, LOOKED; STILWATER_GANGFIGHT175=0 = old) and gang members on their street corners (default ON since s176, LOOKED; STILWATER_GANGSPOT175=0 = old).

/// GANGFIGHT175 (#58 / #84 USER: "they just stand still and shoot a bit"). SEEN (job 18000, PEDQA street fight): of 5 fighting gunmen 2
/// stood on the spot for the whole 14 s (no line of sight -> the straight-line chase was stuck at a wall), the fight ended by itself
/// after 14 s. NOW street gunmen: walk round obstacles while they cannot see the player, take cover (ai_personalities.xtbl UseCover:
/// gang normal .8, gang tough .7, VERIFIED), keep apart, shoot at the retail beretta cadence (spawn_info_ranks.xtbl Thug: firearm
/// 100 %, beretta; weapons.xtbl npc_refire_delay 500-750 ms, AI_Range_Max 50 m, 12 rounds, all VERIFIED) and keep fighting while they
/// see him. Accuracy = a cone (NPC_Spread_Max 4 deg, target walk x1.25 / run x1.5 / sprint x2 VERIFIED numbers; using it as the half
/// angle of a uniform disc against a 0.6 m2 body = GUESSED). Damage per hit unchanged (30, retail beretta 75).
pub fn gangfight175_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GANGFIGHT175").map_or(true, |v| v.trim() != "0"))
}
/// GANGMIS175 (#58, default ON since s176 (LOOKED tss02), STILWATER_GANGMIS175=0 = old): mission gunmen walk round obstacles while they do not see
/// the player and shoot at the retail beretta cadence (hit chance x0.6: about the same damage per second, GUESSED). Not the police.
pub fn gangmis175_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GANGMIS175").map_or(true, |v| v.trim() != "0"))
}
/// Gang members at the retail street spots.
pub fn gangspot175_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GANGSPOT175").map_or(true, |v| v.trim() != "0"))
}

/// Player had a firearm in the hand within the last 20 s (Combat::update): then every thug pulls his gun (retail firearm chance
/// 100 %); a fist fight stays half fists as before (GUESSED). Stored as f32 seconds left.
static GUNOUT175: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn note_player_gun175(has: bool, dt: f32) {
    use std::sync::atomic::Ordering::Relaxed;
    let t = f32::from_bits(GUNOUT175.load(Relaxed));
    GUNOUT175.store((if has { 20.0 } else { (t - dt).max(0.0) }).to_bits(), Relaxed);
}
pub fn player_gun175() -> bool { f32::from_bits(GUNOUT175.load(std::sync::atomic::Ordering::Relaxed)) > 0.0 }

/// Fight / shoot range of an armed gang member (retail AI_Range_Max 50 m; 40 GUESSED: crowd + LOD radius).
pub const RANGE175: f32 = 40.0;

/// Hit chance per shot at `d` m for a target moving at `v` m/s.
pub fn hit_chance175(d: f32, v: f32) -> f32 {
    let m = if v > 6.0 { 2.0 } else if v > 2.5 { 1.5 } else if v > 0.4 { 1.25 } else { 1.0 };
    let r = d.max(1.0) * (4.0f32 * m).to_radians().tan();
    (0.6 / (std::f32::consts::PI * r * r)).clamp(0.03, 0.55)
}

/// Per street gunman (ped_react::React).
#[derive(Clone, Debug, Default)]
pub struct Brain175 {
    pub los: bool,
    los_t: f32,
    /// seconds since the player was last seen
    pub lost: f32,
    /// obstacle side he walks round (+1 / -1), seconds it is kept
    side: f32,
    side_t: f32,
    dir: glam::Vec3,
    dir_t: f32,
    stuck: f32,
    last: glam::Vec3,
    logged: bool,
    /// gang176 GANGIN176: last place where his body stood free of walls / props.
    pub ok: glam::Vec3,
    /// gang176: way to the player while he is out of sight (ped_nav chase_route176), the player's place it was made for, s until the next plan.
    pub path: Vec<glam::Vec3>,
    pub path_to: glam::Vec3,
    pub plan_t: f32,
    /// gang176: no way to him (he is in a building): waits at the end of the path instead of running along the facade.
    pub blocked: bool,
    look_t: f32,
    /// los188: his target crouches (sight heights).
    pub low188: bool,
    /// homie188: who he goes for (the player or a street homie) and that target's feet this frame.
    pub mind188: crate::mission::actors::homie188::Mind,
    mark188: Option<u64>,
    pub goal188: glam::Vec3,
}
/// homie188: the player counts as this much closer than he is when a street gunman picks his target (GUESSED).
const PLAYER_PULL188: f32 = 0.7;
/// homie188: a street homie is hit this much less often than the player would be (GUESSED: he has no cover and never heals).
pub const HOMIE_HIT188: f32 = 0.5;
impl Brain175 {
    /// homie188: this frame's target among the street homies, None = the player at `p`. A new target drops everything the man knew about
    /// the old one (sight, way, cover).
    #[allow(clippy::too_many_arguments)]
    pub fn target188(&mut self, g: &mut crate::mission::gunai123::G123, homies: &[(u64, glam::Vec3)], pos: glam::Vec3, p: glam::Vec3, sees_player: impl Fn() -> bool, clear: impl Fn(glam::Vec3) -> bool, roll: f32, dt: f32) -> Option<(u64, glam::Vec3)> {
        let t = if homies.is_empty() { None } else { self.mind188.target(homies, pos, (p - pos).length() * PLAYER_PULL188, sees_player, clear, roll, dt) };
        if t.map(|t| t.0) != self.mark188 {
            self.mark188 = t.map(|t| t.0);
            self.los_t = 0.0;
            self.lost = 0.0;
            self.path.clear();
            self.plan_t = 0.0;
            self.blocked = false;
            g.cover = None;
        }
        self.goal188 = t.map_or(p, |t| t.1);
        t
    }
    /// Drop path points already reached / cut corners when the straight line to a later point is open; the point to walk to.
    pub fn waypoint(&mut self, ray: Ray, pos: glam::Vec3, dt: f32) -> Option<glam::Vec3> {
        let flat = |a: glam::Vec3| glam::Vec3::new(a.x - pos.x, 0.0, a.z - pos.z).length();
        while self.path.first().is_some_and(|p| flat(*p) < 0.9) { self.path.remove(0); }
        self.look_t -= dt;
        if self.look_t <= 0.0 && self.path.len() > 1 {
            self.look_t = 0.3;
            let n = self.path.len().min(10);
            let j = (1..n).rev().find(|j| { let q = self.path[*j]; let d = q - pos; let l = d.length().max(0.1); [0.45f32, 1.1].iter().all(|h| [-0.3f32, 0.3].iter().all(|s| { let o = glam::Vec3::new(d.z, 0.0, -d.x) / l * *s; ray(pos + o + glam::Vec3::Y * *h, d / l, l).is_none() })) });
            if let Some(j) = j { self.path.drain(..j); }
        }
        self.path.first().copied()
    }
}

type Ray<'a> = &'a dyn Fn(glam::Vec3, glam::Vec3, f32) -> Option<f32>;

/// Free walking direction towards `goal`: straight on if the next 1.8 m are open, else the first open heading turning to one side
/// (kept for a while so he follows the wall round the corner instead of flipping).
pub fn feel175(b: &mut Brain175, ray: Ray, pos: glam::Vec3, goal: glam::Vec3, r: f32, dt: f32) -> glam::Vec3 {
    use glam::Vec3;
    let to = Vec3::new(goal.x - pos.x, 0.0, goal.z - pos.z).normalize_or_zero();
    if to == Vec3::ZERO { return to; }
    b.side_t -= dt;
    b.dir_t -= dt;
    b.stuck = if (pos - b.last).with_y(0.0).length() < 0.6 * dt { b.stuck + dt } else { (b.stuck - dt).max(0.0) };
    b.last = pos;
    if b.stuck > 0.8 { b.stuck = 0.0; b.side = -b.side; b.side_t = 3.0; b.dir_t = 0.0; }
    if b.dir_t > 0.0 && b.dir != Vec3::ZERO { return b.dir; }
    b.dir_t = 0.15;
    if b.side == 0.0 { b.side = if r < 0.5 { 1.0 } else { -1.0 }; }
    let open = |d: Vec3, l: f32| {
        [0.45f32, 1.1].iter().all(|h| ray(pos + Vec3::Y * *h, d, l).is_none())
            && ray(pos + d * 1.0 + Vec3::Y * 1.0, Vec3::NEG_Y, 2.4).is_some_and(|h| h > 0.3)
    };
    let turn = |a: f32| { let (s, c) = a.to_radians().sin_cos(); Vec3::new(to.x * c + to.z * s, 0.0, to.z * c - to.x * s) };
    let mut out = Vec3::ZERO;
    if b.side_t <= 0.0 && open(to, 2.2) { out = to; } else {
        for a in [25.0f32, 50.0, 75.0, 100.0, 130.0, 160.0] {
            let d = turn(a * b.side);
            if open(d, 1.8) { out = d; if a > 60.0 { b.side_t = b.side_t.max(0.6); } break; }
        }
        if out == Vec3::ZERO { b.side = -b.side; b.side_t = 2.0; }
    }
    b.dir = out;
    out
}

/// What a street gunman does this frame.
#[derive(Clone, Copy, Debug)]
pub struct Move175 {
    pub dir: glam::Vec3,
    pub speed: f32,
    /// face the player (else the walking direction)
    pub face: bool,
}

/// One street gunman: `taken` = the other gunmen's places / cover spots. `los_ray` = static city only (sight), `ray` = everything solid.
#[allow(clippy::too_many_arguments)]
pub fn street175(b: &mut Brain175, g: &mut crate::mission::gunai123::G123, id: u64, pos: glam::Vec3, p: glam::Vec3, los_ray: Ray, ray: Ray, taken: &[(u64, glam::Vec3)], r: f32, dt: f32) -> Move175 {
    use crate::mission::gunai123 as g4;
    use glam::Vec3;
    let to = Vec3::new(p.x - pos.x, 0.0, p.z - pos.z);
    let flat = to.length();
    b.los_t -= dt;
    if b.los_t <= 0.0 {
        b.los_t = 0.18 + 0.1 * r;
        let from = pos + Vec3::Y * 1.35;
        let d = p + Vec3::Y * 1.2 - from;
        let l = d.length();
        b.los = l > 0.1 && if crate::los188::on() { // los188: a free line to the chest or the head
            crate::los188::heights(b.low188).into_iter().any(|h| { let d = p + Vec3::Y * h - from; let l = d.length(); los_ray(from, d / l, l).is_none_or(|t| t >= l - 0.05) })
        } else { los_ray(from, d / l, l).is_none_or(|h| h >= l - 0.5) };
    }
    b.lost = if b.los { 0.0 } else { b.lost + dt };
    g.engaged = true;
    // UseCover .8 / .7 (VERIFIED): one roll per man
    let uses_cover = g4::cover124_on() && ((id.wrapping_mul(0xD6E8_FEB8_6659_FD93) >> 40) & 0xFF) < 192;
    if uses_cover {
        if let Some(c) = g.cover {
            g.ccheck -= dt;
            if g.ccheck <= 0.0 { g.ccheck = 0.5; if !g4::cover_ok124(ray, c, p) || flat > 26.0 { g4::leave_cover124(g, 1.0); } }
        } else {
            g.clook -= dt;
            if g.clook <= 0.0 && b.los && flat >= 7.0 {
                g.clook = 1.6 + r;
                let spots: Vec<Vec3> = taken.iter().filter(|t| t.0 != id).map(|t| t.1).collect();
                if let Some(sp) = g4::find_cover124(ray, pos, p, &spots, r * 12.0) { g4::take_cover124(g, sp); }
            }
        }
        if let Some((dir, speed)) = g4::cover_steer124(g, "street gunman", pos, flat, r, dt) {
            if speed > 0.0 { let d = feel175(b, ray, pos, g.cover.unwrap_or(pos), r, dt); return Move175 { dir: d, speed: if d == Vec3::ZERO { 0.0 } else { speed }, face: b.los }; }
            return Move175 { dir, speed, face: true };
        }
    }
    let mut m = if !b.los || flat > g4::FAR123 + 2.0 {
        if !b.logged { b.logged = true; log::info!("gangfight175: street gunman {id} closes in ({flat:.0} m, sees him {})", b.los); }
        g4::advance175(g);
        if !b.los && b.blocked && b.path.is_empty() { return Move175 { dir: Vec3::ZERO, speed: 0.0, face: true }; } // gang176
        let way = if b.los { None } else { b.waypoint(ray, pos, dt) }.unwrap_or(p); // gang176: round the block, not against the facade
        let d = feel175(b, ray, pos, way, r, dt);
        Move175 { dir: d, speed: if d == Vec3::ZERO { 0.0 } else { 3.4 }, face: b.los }
    } else {
        let (d, s) = g4::steer(g, "street ped", to, true, true, Vec3::ZERO, r, dt);
        let blocked = s > 0.0 && [0.45f32, 1.1].iter().any(|h| ray(pos + Vec3::Y * *h, d, 0.7).is_some());
        if blocked { g4::blocked(g); }
        Move175 { dir: d, speed: if blocked { 0.0 } else { s }, face: true }
    };
    // keep 1.8 m from the other gunmen (police39 idea, GUESSED)
    let mut push = Vec3::ZERO;
    for (o, q) in taken {
        if *o == id { continue; }
        let d = Vec3::new(pos.x - q.x, 0.0, pos.z - q.z);
        if d.length() < 1.8 { push += if d.length() > 1e-3 { d.normalize() } else { Vec3::X * if id > *o { 1.0 } else { -1.0 } }; }
    }
    if push != Vec3::ZERO {
        m.dir = (m.dir * m.speed.min(1.4) + push.normalize_or_zero() * 1.2).normalize_or_zero();
        m.speed = m.speed.max(1.2);
    }
    m
}

// --- GANGSPOT175 ---

/// gang176: retail special_spawns_enable(false) of lc01 / lc03 / lc07 / vk03a / vk04a / wr06 / wrsuburb: no street corner gangs meanwhile
/// (their cleanup / setup switches it on again; every mission start resets it, so an aborted mission cannot leave it off).
static SPECIAL176: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
pub fn special_enable176(on: bool) {
    if SPECIAL176.swap(on, std::sync::atomic::Ordering::Relaxed) != on { log::info!("gang176: special_spawns_enable({on})"); }
}
pub fn special176() -> bool { SPECIAL176.load(std::sync::atomic::Ordering::Relaxed) }
/// GANGIN176 (#155 / #159, STILWATER_GANGIN176=0 = old): fighting street peds are pushed out of walls / fences / props like the mission
/// gunmen (INSIDE130 / WALLESC150 numbers). SEEN before (18400 d_old_28): a street gunman stood half in a shop window during the chase.
pub fn gangin176_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GANGIN176").map_or(true, |v| v.trim() != "0"))
}
/// QA only: STILWATER_GANG175_CAM=forty (1) / blunt (2) with GANGITEM176: every corner man holds that item, sips / puffs every few seconds.
pub fn item_qa176() -> u8 {
    static M: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *M.get_or_init(|| if !gangitem176_on() { 0 } else { match std::env::var("STILWATER_GANG175_CAM").unwrap_or_default().trim() { "forty" => 1, "blunt" => 2, _ => 0 } })
}
/// GANGITEM176 (default ON since 18404 LOOKED, STILWATER_GANGITEM176=0 = old): the retail 40oz bottle / blunt in the hand of the street corner men.
pub fn gangitem176_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GANGITEM176").map_or(true, |v| v.trim() != "0"))
}
/// QA only: STILWATER_GANG176_FIGHT=<s>: from second <s> on every street gang member within 60 m attacks the player.
pub fn qa_fight176() -> Option<f32> {
    static V: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_GANG176_FIGHT").ok().and_then(|v| v.trim().parse().ok()))
}

/// GANGSPOT175 (#84): job 18000 found 0 gang peds within 400 m in Westside Rollerz turf at night (since CROWD141 cut the crowd to the
/// retail 26). Retail gang members do not come out of the civilian crowd: sspawn_sr_city.cts places them (90 'Gang Cluster / Cluster2 /
/// Standing / Sitting / Smoking Weed' spots, one man each, mostly in threes facing each other; VERIFIED positions + orientation),
/// special_spawns.xtbl: Team = the gang of the hood, 01:00-24:00 (weed 10-21), Spawn_chance .90 (VERIFIED). Appear 32-95 m away out
/// of sight, gone beyond 125 m (GUESSED: our crowd radii). Not in Saints-owned hoods.
#[derive(Clone, Debug)]
pub struct Spot175 { pub pos: glam::Vec3, pub yaw: f32, pub weed: bool, /* gang176: 0 stands, 1 40oz, 2 blunt */ pub item: u8 }
static SPOTS175: std::sync::OnceLock<Vec<Spot175>> = std::sync::OnceLock::new();

pub fn parse_spots175(txt: &str) -> Vec<Spot175> {
    let mut out: Vec<Spot175> = Vec::new();
    let mut nth = 0usize; // gang176: place in his cluster
    let (mut ty, mut pos) = (String::new(), glam::Vec3::ZERO);
    for l in txt.lines() {
        let l = l.trim();
        if let Some(r) = l.strip_prefix("$Type:") { ty = r.trim().trim_matches('"').to_ascii_lowercase(); }
        else if let Some(r) = l.strip_prefix("$Pos:") {
            let v: Vec<f32> = r.trim().trim_matches(|c| c == '<' || c == '>').split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if v.len() == 3 { pos = glam::Vec3::new(-v[0], v[1], v[2]); } // engine x = -retail x (as map55 hoods)
        } else if let Some(r) = l.strip_prefix("$Orient:") {
            if ty.starts_with("gang") || ty == "smoking weed" {
                // gang176: special_spawns.xtbl Char_List order (VERIFIED): Gang Cluster = stands, 40oz, stands; Cluster2 = stands, 40oz, weed.
                // The .cts has one entry per man; entry order = list order GUESSED.
                nth = if out.last().is_some_and(|q| (q.pos - pos).length() < 9.0) { nth + 1 } else { 0 };
                let item = match (ty.as_str(), nth % 3) { ("smoking weed", _) | ("gang cluster2", 2) => 2, ("gang cluster" | "gang cluster2", 1) => 1, _ => 0 };
                out.push(Spot175 { pos, yaw: -r.trim().trim_matches(|c| c == '[' || c == ']').parse::<f32>().unwrap_or(0.0), weed: ty == "smoking weed", item });
            }
        }
    }
    out
}
/// Loader thread.
pub fn note_spots175(assets: &sr_character::Assets) {
    if SPOTS175.get().is_some() { return; }
    let v = assets.read("sspawn_sr_city.cts").map(|b| parse_spots175(&String::from_utf8_lossy(&b))).unwrap_or_default();
    log::info!("gangspot175: {} retail gang spots", v.len());
    let _ = SPOTS175.set(v);
}
pub fn spots175() -> &'static [Spot175] { SPOTS175.get().map_or(&[], |v| v.as_slice()) }
/// Gang (1 LC, 2 VK, 3 WR) that owns the hood at a spot now, 0 = Saints / nobody.
pub fn gang_at175(p: glam::Vec3) -> u8 {
    let Some(i) = crate::map55::hood_at([p.x, p.z]) else { return 0 };
    let st = crate::map55::state();
    st.owner.get(i).copied().or_else(|| crate::map55::hoods().and_then(|h| h.get(i)).map(|h| h.owner0)).unwrap_or(0)
}
/// Four street models per gang (character.xtbl team models; male thugs / killas).
pub fn models175(g: u8) -> &'static [&'static str] {
    match g {
        1 => &["LC_X_M_Thug1-01", "LC_X_M_Thug2-01", "LC_X_M_Thug2-02", "LC_X_M_Killa1-01"],
        2 => &["VK_X_M_Thug1-01", "VK_X_M_Thug1-02", "VK_X_M_Thug2-02", "VK_X_M_Killa1-03"],
        3 => &["WR_X_M_Thug1-01", "WR_X_M_Thug1-02", "WR_X_M_Thug2-01", "WR_X_M_Killa2-01"],
        _ => &[],
    }
}

/// QA camera (STILWATER_GANG175_CAM=wide|near): the fighting gang members from above behind the player, or 3.5 m beside the nearest.
pub fn qa_cam175(player: glam::Vec3, foes: &[glam::Vec3], ray: Ray, dt: f32) {
    use glam::Vec3;
    static M: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    let m = *M.get_or_init(|| match std::env::var("STILWATER_GANG175_CAM").unwrap_or_default().trim() { "wide" => 1, "near" => 2, "both" => 3, _ => 0 });
    if m == 0 || foes.is_empty() { return; }
    thread_local! { static C: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) }; }
    let ct = C.with(|c| { c.set(c.get() + dt); c.get() });
    let m = if m == 3 { if ct % 6.0 < 3.0 { 1 } else { 2 } } else { m };
    static S: std::sync::Mutex<(Vec3, f32)> = std::sync::Mutex::new((Vec3::ZERO, 0.0));
    let Ok(mut s) = S.lock() else { return };
    let near = foes.iter().copied().min_by(|a, b| (*a - player).length().total_cmp(&(*b - player).length())).unwrap_or(player);
    let want = if m == 1 { foes.iter().copied().sum::<Vec3>() / foes.len() as f32 } else { near };
    s.0 = if s.1 <= 0.0 || (s.0 - want).length() > 15.0 { want } else { s.0.lerp(want, (dt * 3.0).min(1.0)) };
    s.1 = 1.0;
    let c = s.0;
    let away = (player - c).with_y(0.0).normalize_or(Vec3::Z);
    let side = Vec3::new(away.z, 0.0, -away.x);
    let look = c + Vec3::Y * 1.0;
    let want = if m == 1 { player + away * 3.0 + side * 2.5 + Vec3::Y * 4.0 } else { c + away * 2.2 + side * 3.4 + Vec3::Y * 1.9 };
    let d = want - look;
    let l = d.length().max(0.1);
    let cam = look + d / l * ray(look, d / l, l).map_or(l, |h| (h - 0.3).max(1.0));
    let v = look - cam;
    if let Ok(mut q) = crate::mission::actors::VQA_CAM124.lock() { *q = Some((cam, (-v.x).atan2(-v.z).to_degrees(), (v.y / v.length().max(1e-3)).asin().to_degrees())); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use NotorietyEvent as E;

    #[test]
    fn notor175_retail_sender() {
        let mut s = Sender175::default();
        // SMG burst at one civilian: 1 event, then only the decay delay restarts
        assert_eq!(s.hit(1, None, false, false, 1.0).events, vec![(Faction::Police, E::CivilianShooting, false)]);
        for k in 1..8 { let r = s.hit(1, None, false, false, 1.0 + 0.1 * k as f32); assert!(r.events.is_empty() && r.refresh == Some(Faction::Police)); }
        // the killing bullet: only the kill event
        assert_eq!(s.hit(1, None, true, false, 2.0).events, vec![(Faction::Police, E::CivilianKill, false)]);
        // one frame, three people: one shooting event
        let n: usize = [11, 12, 13].iter().map(|i| s.hit(*i, None, false, false, 3.0).events.len()).sum();
        assert_eq!(n, 1);
        // gang member: never police
        let g = s.hit(20, Some(Faction::ViceKings), true, false, 4.0);
        assert!(g.events.len() == 2 && g.events.iter().all(|e| e.0 == Faction::ViceKings));
        // after 15 s the same person counts again; fists = assault
        assert_eq!(s.hit(1, None, false, false, 16.2).events.len(), 1);
        assert_eq!(s.hit(1, None, false, true, 16.3).events, vec![(Faction::Police, E::CivilianAssault, false)]);
    }
}

#[cfg(test)]
mod tests175b {
    use super::*;
    use glam::Vec3;

    #[test]
    fn gangspot175_parse() {
        let t = "$Special Spawn:\t\"a\"\r\n$Type:\t\"Gang Cluster2\"\r\n$Pos:\t<663.6 -3.4 483.9>\r\n$Orient:\t[1.937316]\r\n+Chunk:\t\"x\"\r\n$Type:\t\"NPC busted\"\r\n$Pos:\t<1 2 3>\r\n$Orient:\t[0]\r\n$Type:\t\"Smoking Weed\"\r\n$Pos:\t<4 5 6>\r\n$Orient:\t[I]\r\n";
        let v = parse_spots175(t);
        assert!(v.len() == 2 && (v[0].pos - Vec3::new(-663.6, -3.4, 483.9)).length() < 1e-3 && (v[0].yaw + 1.937316).abs() < 1e-4 && v[1].weed && v[1].yaw == 0.0);
    }

    /// A gunman behind a 10 m wall must walk round it and come into sight of the player (old: stuck at the wall).
    #[test]
    fn gangfight175_walks_round_a_wall() {
        // wall at z = 5, x -5..5; ground y = 0
        let ray = |o: Vec3, d: Vec3, m: f32| -> Option<f32> {
            if d.y < -0.9 { return (o.y > 0.0 && o.y <= m).then_some(o.y); }
            if d.z.abs() < 1e-5 { return None; }
            let t = (5.0 - o.z) / d.z;
            (t > 0.0 && t < m && (o.x + d.x * t).abs() < 5.0).then_some(t)
        };
        for id in [1u64, 2, 3, 4] {
            let (mut b, mut g) = (Brain175::default(), crate::mission::gunai123::G123::default());
            let mut pos = Vec3::new(id as f32 - 2.0, 0.0, 9.0);
            let player = Vec3::new(0.0, 0.0, -4.0);
            let mut seen = None;
            for k in 0..(14 * 60) {
                let r = ((k as u64 * 7919 + id * 104729) % 1000) as f32 / 1000.0;
                let m = street175(&mut b, &mut g, id, pos, player, &ray, &ray, &[], r, 1.0 / 60.0);
                pos += m.dir * m.speed / 60.0;
                if b.los && seen.is_none() { seen = Some(k as f32 / 60.0); break; }
            }
            println!("gangfight175: gunman {id} sees the player after {seen:?} s at {pos:.1}");
            assert!(seen.is_some(), "gunman {id} stuck behind the wall at {pos:.1}");
        }
    }

    #[test]
    fn homie188_street_gunmen_favour_the_player() {
        let homies = [(9u64, Vec3::new(10.0, 0.0, 0.0))];
        let p = Vec3::new(0.0, 0.0, 10.0);
        let n = |sees: bool, clear: bool| (0..1000).filter(|i| Brain175::default().target188(&mut Default::default(), &homies, Vec3::ZERO, p, || sees, |_| clear, *i as f32 / 1000.0, 0.016).is_some()).count();
        assert!((50..300).contains(&n(true, true)), "same distance: mostly the player ({})", n(true, true));
        assert_eq!(n(true, false), 0, "a homie behind a wall is no target");
        assert_eq!(n(false, true), 1000, "only the homie is in sight");
    }

    #[test]
    fn homie188_new_target_forgets_the_old_way() {
        let (mut b, mut g) = (Brain175::default(), crate::mission::gunai123::G123::default());
        b.path = vec![Vec3::X];
        b.blocked = true;
        g.cover = Some(Vec3::X);
        let h = [(9u64, Vec3::new(5.0, 0.0, 0.0))];
        assert!(b.target188(&mut g, &h, Vec3::ZERO, Vec3::Z * 20.0, || false, |_| true, 0.5, 0.016).is_some());
        assert!(b.path.is_empty() && !b.blocked && g.cover.is_none() && b.goal188 == h[0].1);
        assert!(b.target188(&mut g, &[], Vec3::ZERO, Vec3::Z * 20.0, || true, |_| true, 0.5, 0.016).is_none(), "he is down / in the car: back to the player");
        assert_eq!(b.goal188, Vec3::Z * 20.0);
    }

    #[test]
    fn hit_chance175_falls_with_distance_and_speed() {
        assert!(hit_chance175(6.0, 0.0) > 0.5 && hit_chance175(12.0, 0.0) < 0.35 && hit_chance175(12.0, 5.0) < 0.15 && hit_chance175(35.0, 7.0) >= 0.03);
    }
}
