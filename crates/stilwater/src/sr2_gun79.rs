// SPDX-License-Identifier: Apache-2.0
//! gun79 (session 79): SR2 player gunfire EFFECTS (user s79: "no effects or anything like that when shooting with the big ass gun
//! on the boat"). The 'big gun' = retail tss01 tss01_setup_boat_segment: player in seat 4 of the yacht boat_yacht02 +
//! inv_weapon_add_temporary(LOCAL_PLAYER, "AR200_ss03") (VERIFIED retail tss01.lua; no mounted turret).
//! Before s79 the SR2 player gun (sr2_gun70) drew a 0.05 s flash + a short 0.08 s tracer piece and NOTHING at the bullet end:
//! no impacts, no water splashes, no shell casings; the fire loop cue M249_FIRE_PLAYER was restarted per shot (2 loops kept
//! playing after the trigger was released); on the boat every shot along the camera ray hit the player's OWN yacht
//! (tss01_$v000, 9840: 18 hits, 'DESTROYED' after 1.8 s); vehicles destroyed by gunfire were never applied (take_destroyed70 unused).
//! STILWATER_GUN79 (default ON once verified, =0 old):
//! - the player's own ridden vehicle is not a bullet target (sr2_gun70 frame70 vehicle loop).
//! - moving tracer streak per tracer shot (retail Tracer_Frequency, AR200 = every shot), speed/length/width GUESSED.
//! - impacts at the real bullet end: water splash where the ray crosses the sea (y -6, retail sr2_chunk140_al sea sheet, water78),
//!   sparks + puff on vehicles (retail Hit_Wall_Sound cue), dust + chips on the world, red puff on flesh. Looks GUESSED
//!   (retail .effectx emitters not decoded).
//! - shell casings (retail Brass 'Rifle'/'Pistol'/'Shotgun') ejected right of the muzzle, falling with gravity (GUESSED look).
//! - fire sound: a looped retail Fire_Sound (xsb loop) plays while the trigger is held and stops with the retail
//!   Fire_Release_Sound tail (M249_RELEASE_PLAYER) when firing stops; one-shot cues unchanged.
//! - recoil: small camera pitch kick per shot that returns (GUESSED 0.35 deg), via sr2_map (// gun79).
//! - vehicles destroyed by player gunfire (sr2_gun70 hit points, GUESSED) explode: fireball + smoke + sparks (+ water spray for
//!   boats), retail SFX_CAR_EXP_SM cue, io.vehicles destroyed, riders killed.
//! QA: STILWATER_GUN79_LOG=1 logs every impact.
use glam::Vec3;
use std::cell::RefCell;

/// muzzle80 (session 80, user: "bullets don't come from the gun when shooting while on the boat"). STILWATER_MUZZLE80 DEFAULT ON (verified 10022/10023, =0 old).
/// Cause: the gun79 moving tracer was a 7 m beam whose TAIL started 0.8 m in front of the muzzle and was advanced one frame
/// (320 m/s * dt) before it was first drawn, so the first visible streak floated 5-13 m out near the crosshair (looked like it
/// came from the camera); the QA hold streak (GUN79_HOLD) hid this. Now: tracer head flies from the muzzle, the tail is clamped
/// to the muzzle (streak always connected to the gun until it is 7 m long) and the head stops at the bullet end. Retail fire:
/// the camera ray gives the aim point, the bullet goes muzzle -> aim point; a wall between muzzle and aim point stops it
/// (sr2_gun70 frame70). The muzzle (held item muzzle_flash tag, MUZZ76) is moved by the player's motion since the last render.
pub(crate) fn muzzle80_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_MUZZLE80").map_or(true, |v| v.trim() != "0"))
}
pub(crate) fn log80() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| std::env::var("STILWATER_MUZZLE80_LOG").is_ok_and(|v| v.trim() == "1")) }

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::sr2_gun70::on() && std::env::var("STILWATER_GUN79").map_or(true, |v| v.trim() != "0"))
}
/// QA only: STILWATER_GUN79_HOLD=<s> keeps each tracer as a static muzzle->end streak for <s> s (screenshots).
fn hold79() -> f32 { static H: std::sync::OnceLock<f32> = std::sync::OnceLock::new(); *H.get_or_init(|| std::env::var("STILWATER_GUN79_HOLD").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0)) }
/// QA only: STILWATER_GUN79_VEHHP=<scale> scales the retail vehicle hit points (0.05 = blow up a speedboat in 2 hits).
fn vehhp_qa79() -> f32 { static H: std::sync::OnceLock<f32> = std::sync::OnceLock::new(); *H.get_or_init(|| std::env::var("STILWATER_GUN79_VEHHP").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.0)) }

/// retail <kind>_veh.xtbl Max_Hitpoints (VERIFIED dump 9843 gun79_veh_dump); other kinds = None (old sr2_gun70 GUESSED rule).
/// Bullets deal the weapon's NPC_Damage to vehicles (multiplier 1.0 GUESSED: AR200_ss03 400 -> speedboat 38 hits, heli 18 hits).
pub(crate) fn hp79(kind: &str) -> Option<f32> {
    if !on() { return None; }
    let k = kind.to_ascii_lowercase();
    let hp = if k.starts_with("boat_speed01") { 15000.0 } else if k.starts_with("heli_4dr_police01") { 7000.0 } else if k.starts_with("boat_yacht02") { 45000.0 } else { return None };
    Some(hp * vehhp_qa79())
}

fn log_on() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| std::env::var("STILWATER_GUN79_LOG").is_ok_and(|v| v.trim() == "1")) }

/// sea level (engine y) of the tss01 harbour: retail sr2_chunk140_al sea sheet y -6 (water78 VERIFIED); used everywhere (GUESSED).
pub(crate) const SEA_Y79: f32 = -6.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Hit79 { Miss, World, Vehicle, Flesh }

#[derive(Clone, Copy)]
struct Part { axis: Vec3, pos: Vec3, vel: Vec3, age: f32, life: f32, s0: f32, s1: f32, col: [f32; 4], add: bool, beam: f32, lit: bool, grav: f32, drag: f32, tracer: bool, floor: Option<f32>, seg80: Option<(Vec3, Vec3)> } // muzzle80: tracer segment muzzle -> end

#[derive(Default)]
struct St {
    parts: Vec<Part>,
    rng: std::cell::Cell<u64>,
    cam: Vec3,
    loop_h: i64,
    loop_cue: String,
    release: String,
    loop_pos: Vec3,
    idle: f32,
    refire: f32,
    kick: f32,
    kick_out: f32,
    shots: u32,
    splashes: u32,
    sparks: u32,
    brass: u32,
    booms: u32,
    log_t: f32,
    cue_ok: std::collections::HashMap<String, bool>,
    t83: f32,
    brass_cam83: f32, // aim83 log: nearest shell casing to the camera since the last log line (m)
    kick103: f32,     // gun103: per-weapon camera kick (deg) of the next shot (0 = gun79 0.35)
}

thread_local! { static ST: RefCell<St> = RefCell::new(St { rng: std::cell::Cell::new(0x2545_f491_4f6c_dd1d), ..Default::default() }); }
fn with<R>(f: impl FnOnce(&mut St) -> R) -> R { ST.with(|s| f(&mut s.borrow_mut())) }

impl St {
    fn rnd(&self) -> f32 { let mut r = self.rng.get(); r ^= r << 13; r ^= r >> 7; r ^= r << 17; self.rng.set(r); (r % 10_000) as f32 / 10_000.0 }
    fn rv(&self, k: f32) -> Vec3 { Vec3::new(self.rnd() - 0.5, self.rnd() - 0.5, self.rnd() - 0.5) * 2.0 * k }
    fn push(&mut self, p: Part) { if self.parts.len() < 1500 { self.parts.push(p); } }
    /// play a cue (game pos) once; remembers which names resolve (log once each).
    fn cue(&mut self, name: &str, pos_engine: Vec3) -> bool {
        let ok = crate::sr2_sfx61::cue61(name, Some(g(pos_engine))).is_some();
        if self.cue_ok.insert(name.to_string(), ok).is_none() { log::info!("gun79: cue {name} -> {}", if ok { "plays" } else { "NOT FOUND / refused" }); }
        ok
    }
    fn splash(&mut self, at: Vec3, big: f32) {
        self.splashes += 1;
        let at = Vec3::new(at.x, SEA_Y79 + 0.05, at.z);
        // spray column (white, lit) + droplets (GUESSED look of retail water impact)
        let a86 = crate::sr2_shoot86::aim86(); // aim86b: thin vertical spray streaks, no round blobs / standing foam disc (user c86_1 grey discs)
        for _ in 0..(5.0 * big) as usize {
            let v = Vec3::Y * (2.5 + self.rnd() * 3.0) * big.sqrt() + self.rv(0.7);
            let life = 0.5 + self.rnd() * 0.5;
            if a86 { let v = Vec3::new(v.x * 0.4, v.y, v.z * 0.4); self.push(Part { axis: Vec3::ZERO, pos: at + self.rv(0.12), vel: v, age: 0.0, life: life * 0.8, s0: 0.035 * big, s1: 0.09 * big, col: [0.86, 0.9, 0.94, 0.6], add: false, beam: 0.3 * big, lit: true, grav: -7.0, drag: 1.5, tracer: false, floor: None, seg80: None }); continue; }
            self.push(Part { axis: Vec3::ZERO, pos: at + self.rv(0.15), vel: v, age: 0.0, life, s0: 0.10 * big, s1: 0.45 * big, col: [0.82, 0.86, 0.9, 0.75], add: false, beam: 0.0, lit: true, grav: -7.0, drag: 1.5, tracer: false, floor: None, seg80: None });
        }
        for _ in 0..(6.0 * big) as usize {
            let v = Vec3::Y * (3.0 + self.rnd() * 3.5) + self.rv(1.6);
            let (d0, d1) = if a86 { (0.014, 0.009) } else { (0.03, 0.02) }; // aim86b: thinner droplets (near-yacht splashes drew 20-30 px discs)
            self.push(Part { axis: Vec3::ZERO, pos: at, vel: v, age: 0.0, life: 0.6 + self.rnd() * 0.3, s0: d0, s1: d1, col: [0.9, 0.95, 1.0, 0.8], add: false, beam: 0.02, lit: true, grav: -9.8, drag: 0.2, tracer: false, floor: Some(SEA_Y79), seg80: None });
        }
        // flat foam ring
        if !a86 { self.push(Part { axis: Vec3::ZERO, pos: at, vel: Vec3::ZERO, age: 0.0, life: 0.9, s0: 0.2 * big, s1: 0.9 * big, col: [0.85, 0.9, 0.92, 0.45], add: false, beam: 0.0, lit: true, grav: 0.0, drag: 0.0, tracer: false, floor: None, seg80: None }); } // aim86b: the 'flat' ring was a standing billboard disc
    }
    fn sparks(&mut self, at: Vec3, back: Vec3, n: usize) {
        self.sparks += 1;
        for _ in 0..n {
            let v = back * (2.0 + self.rnd() * 5.0) + self.rv(3.0) + Vec3::Y * (1.0 + self.rnd() * 2.0);
            self.push(Part { axis: Vec3::ZERO, pos: at, vel: v, age: 0.0, life: 0.15 + self.rnd() * 0.35, s0: 0.02, s1: 0.01, col: [6.0, 3.4, 1.0, 1.0], add: true, beam: 0.03, lit: false, grav: -9.8, drag: 0.5, tracer: false, floor: None, seg80: None });
        }
        // hot flash at the hit point (aim86b: 0.18 m round ball 2-5 m from the camera on yacht hull hits = the big bright disc; smaller)
        let (h0, h1) = if crate::sr2_shoot86::aim86() { (0.07, 0.04) } else { (0.18, 0.1) };
        self.push(Part { axis: Vec3::ZERO, pos: at + back * 0.05, vel: Vec3::ZERO, age: 0.0, life: 0.06, s0: h0, s1: h1, col: [5.0, 3.5, 1.6, 1.0], add: true, beam: 0.0, lit: false, grav: 0.0, drag: 0.0, tracer: false, floor: None, seg80: None });
    }
    fn puff(&mut self, at: Vec3, back: Vec3, col: [f32; 3], n: usize, size: f32) {
        for _ in 0..n {
            let v = back * (0.6 + self.rnd() * 1.2) + self.rv(0.4) + Vec3::Y * 0.2;
            self.push(Part { axis: Vec3::ZERO, pos: at + back * 0.05, vel: v, age: 0.0, life: 0.5 + self.rnd() * 0.5, s0: size * 0.4, s1: size * 1.6, col: [col[0], col[1], col[2], 0.6], add: false, beam: 0.0, lit: true, grav: 0.3, drag: 2.0, tracer: false, floor: None, seg80: None });
        }
    }
}

/// engine <-> game space (x mirrored), as sr2_gun70::g.
fn g(e: Vec3) -> Vec3 { Vec3::new(-e.x, e.y, e.z) }

/// sr2_gun70 frame70 vehicle loop: true = skip this vehicle as a bullet target (the player rides it: own yacht on the tss01 boat).
pub(crate) fn skip_vehicle79(v: &crate::sr2_mission::Veh) -> bool { on() && v.riders.iter().any(|r| r.starts_with('#')) }

/// where a shot from `from` along `dir` (unit) crosses the sea before `end_t` (engine space).
pub(crate) fn water_t79(from: Vec3, dir: Vec3, end_t: f32) -> Option<f32> {
    if dir.y >= -1e-4 || from.y <= SEA_Y79 { return None; }
    let t = (SEA_Y79 - from.y) / dir.y;
    (t > 0.0 && t < end_t).then_some(t)
}

/// sr2_gun70 frame70, one bullet (engine space): tracer from the muzzle `m` to `end`, impact effect by `hit`.
/// `cam`/`dir` = the aim ray (water test), `end_t` its length. `tracer` = retail Tracer_Frequency says this shot has one.
#[allow(clippy::too_many_arguments)]
pub(crate) fn bullet79(m: Vec3, cam: Vec3, dir: Vec3, end_t: f32, hit: Hit79, tracer: bool, hit_cue: &str, flesh_cue: &str, blocked80: Option<Vec3>) -> f32 {
    if !on() { return end_t; }
    // muzzle80: the muzzle -> aim point ray hit the world first -> the bullet ends there (world impact, no water)
    let hit = if blocked80.is_some() { Hit79::World } else { hit };
    // a ray that reaches the sea first ends in a splash there (misses only; vehicle/flesh/world hits stop earlier)
    let water = if blocked80.is_none() && matches!(hit, Hit79::Miss | Hit79::World) { water_t79(cam, dir, end_t) } else { None };
    let end_t2 = water.unwrap_or(end_t);
    let end = blocked80.unwrap_or(cam + dir * end_t2);
    with(|s| {
        s.shots += 1;
        if tracer {
            // GUESSED: retail gun_tracer = bright streak flying out from the muzzle; 320 m/s, 7 m long
            let to = (end - m).normalize_or_zero();
            let len = (end - m).length();
            if len > 1.5 && hold79() > 0.0 {
                s.push(Part { axis: end - (m + to * 0.8), pos: m + to * 0.8, vel: Vec3::ZERO, age: 0.0, life: hold79(), s0: 1.0, s1: 1.0, col: [2.6, 2.2, 1.4, 0.95], add: true, beam: 0.0, lit: false, grav: 0.0, drag: 0.0, tracer: true, floor: None, seg80: None });
            } else if len > 0.3 && muzzle80_on() {
                // muzzle80: head starts AT the muzzle, segment clamped to muzzle..end in cards79
                let spd = 320.0;
                s.push(Part { axis: Vec3::ZERO, pos: m, vel: to * spd, age: 0.0, life: (len + 7.0) / spd, s0: 1.0, s1: 1.0, col: [2.6, 2.2, 1.4, 0.95], add: true, beam: 7.0, lit: false, grav: 0.0, drag: 0.0, tracer: true, floor: None, seg80: Some((m, end)) });
            } else if len > 1.5 {
                let spd = 320.0;
                s.push(Part { axis: Vec3::ZERO, pos: m + to * 0.8, vel: to * spd, age: 0.0, life: ((len - 0.8) / spd).max(0.02), s0: 1.0, s1: 1.0, col: [2.6, 2.2, 1.4, 0.95], add: true, beam: 7.0 / spd, lit: false, grav: 0.0, drag: 0.0, tracer: true, floor: None, seg80: None });
            }
        }
        let back = (-dir).normalize_or_zero();
        if water.is_some() {
            s.splash(end, 1.0);
            if !s.cue("IMP_RF_HIT_WA", end) { s.cue("SFX_SPLASH", end); }
        } else {
            match hit {
                Hit79::Vehicle => { s.sparks(end, back, 9); s.puff(end, back, [0.35, 0.34, 0.33], 2, if crate::sr2_shoot86::aim86() { 0.09 } else { 0.25 }); /* aim86b: 0.8 m grey disc on the yacht hull 3-6 m from the camera -> small puff */ if hit_cue.is_empty() || !s.cue(hit_cue, end) { let _ = crate::sr2_sfx61::veh73(None, "IMP_CAR_LITE", end, 0.45, 1.35, false); } } // retail Hit_Wall_Sound (IMP_METAL_HIT not in the SR2 banks, 9843) -> car impact cue pitched up (GUESSED)
                Hit79::World => { s.sparks(end, back, 3); s.puff(end, back, [0.55, 0.52, 0.47], 4, 0.3); s.cue("IMP_RF_HIT_CO", end); }
                Hit79::Flesh => { s.puff(end, back, [0.45, 0.03, 0.02], 4, 0.18); if !flesh_cue.is_empty() { s.cue(flesh_cue, end); } }
                Hit79::Miss => {}
            }
        }
        if log_on() || log80() { log::info!("gun79: bullet {hit:?} water {water:?} end {end:.1} tracer {tracer} muzzle {m:.2} blocked80 {blocked80:?}"); }
    });
    end_t2
}

/// aim81: tracers in flight ride with the player's boat (d = player motion this frame) so the streak stays attached to the gun and
/// ends on the crosshair the rider sees (the camera rides the boat). Impacts / splashes stay world-fixed.
pub(crate) fn carry81(d: Vec3) {
    if !on() || d == Vec3::ZERO || d.length() > 3.0 { return; }
    let young = crate::sr2_gun70::aim82_on(); // aim82: young tracers already follow the drawn muzzle (ride82)
    with(|s| for p in s.parts.iter_mut().filter(|p| p.tracer && !(young && p.age < YOUNG82)) { p.pos += d; if let Some((a, b)) = p.seg80.as_mut() { *a += d; *b += d; } });
    // aim83: shell casings ride with the boat too (they keep the shooter's velocity and land on the moving deck). Old: world-fixed
    // casings streamed back at the yacht's 14 m/s straight past the over-shoulder camera = the bright 'flash' blobs under / in
    // front of the gun on the user's s82 boat shot (on foot the player does not move fast -> fine there).
    if crate::sr2_gun70::aim83_on() { with(|s| for p in s.parts.iter_mut().filter(|p| !p.tracer && p.floor.is_some()) { p.pos += d; if let Some(f) = p.floor.as_mut() { *f += d.y; } }); }
}

/// aim82 (session 82, user: "the bullets STILL don't come from the gun, it's below"): a tracer keeps its start point where the
/// muzzle was in the frame it was fired; when the drawn gun pose / boat moves on during the next frames the streak hangs below /
/// in front of the gun. Young tracers (age < YOUNG82 s) ride the drawn muzzle (d = muzzle delta since the last render), like the
/// flash (gun77). Older tracers keep carry81 (boat motion). STILWATER_AIM82 (=0 old).
pub(crate) const YOUNG82: f32 = 0.12;
pub(crate) fn ride82(d: Vec3) {
    if !on() || d == Vec3::ZERO || d.length() > 3.0 { return; }
    with(|s| for p in s.parts.iter_mut().filter(|p| p.tracer && p.age < YOUNG82) { p.pos += d; if let Some((a, _)) = p.seg80.as_mut() { *a += d; } });
}
/// sr2_gun70: shell casing for one shot. `brass` = retail weapons.xtbl Brass (Rifle / Pistol / Shotgun / '' = none).
pub(crate) fn brass79(m: Vec3, aim: Vec3, brass: &str, floor: f32) {
    if !on() || brass.is_empty() { return; }
    with(|s| {
        s.brass += 1;
        let side = aim.cross(Vec3::Y).normalize_or_zero(); // engine: right of the aim (GUESSED ejection side)
        let v = side * (1.8 + s.rnd() * 1.2) + Vec3::Y * (1.6 + s.rnd() * 1.0) - aim * 0.4 + s.rv(0.4);
        let len = if brass.eq_ignore_ascii_case("shotgun") { 0.07 } else if brass.eq_ignore_ascii_case("rifle") { 0.05 } else { 0.03 };
        let col = if brass.eq_ignore_ascii_case("shotgun") { [0.75, 0.12, 0.08, 1.0] } else { [0.95, 0.72, 0.30, 1.0] };
        s.push(Part { axis: Vec3::ZERO, pos: m - aim * 0.25, vel: v, age: 0.0, life: 1.4, s0: 0.009, s1: 0.009, col, add: false, beam: len, lit: true, grav: -9.8, drag: 0.3, tracer: false, floor: Some(floor), seg80: None });
    });
}

/// gun103: camera kick (deg) for the following shots of the held weapon (0 = gun79 default 0.35).
pub(crate) fn set_kick103(k: f32) { with(|s| s.kick103 = k); }
/// sr2_gun70: fire sound of one shot. A looping cue keeps playing (moved to the muzzle) while shots keep coming; frame79 stops it
/// with the release cue when the shooting stops. Returns true = handled here (caller skips its own cue61).
pub(crate) fn fire_sound79(cue: &str, release: &str, m: Vec3, refire: f32) -> bool {
    if !on() { return false; }
    with(|s| {
        s.idle = 0.0; s.refire = refire; s.loop_pos = m;
        s.kick += if s.kick103 > 0.0 { s.kick103 } else { 0.35 }; // gun79 GUESSED recoil kick (deg) per shot; gun103: per weapon
        if s.loop_h > 0 && s.loop_cue == cue && crate::sr2_sfx61::is_playing61(s.loop_h) { crate::sr2_sfx61::move61(s.loop_h, g(m)); return true; }
        match crate::sr2_sfx61::cue61(cue, Some(g(m))) {
            Some((h, d)) => {
                // loop cue = no natural end (d = loop length); remember it to stop on release. One-shot: forget.
                let looped = crate::sr2_sfx61::is_loop79(h);
                if looped { s.loop_h = h; s.loop_cue = cue.to_string(); s.release = release.to_string(); log::info!("gun79: fire loop {cue} #{h} ({d:.2} s) starts, release '{release}'"); }
                true
            }
            None => true,
        }
    })
}

/// sr2_map (every SR2 walk frame, after frame70): particles, fire-loop release, recoil. Returns the camera pitch delta (deg) to apply.
pub(crate) fn frame79(cam: Vec3, dt: f32) -> f32 {
    if !on() { return 0.0; }
    with(|s| {
        s.cam = cam;
        for p in s.parts.iter_mut() {
            p.age += dt;
            p.vel.y += p.grav * dt;
            if p.drag > 0.0 { p.vel *= (1.0 - p.drag * dt).max(0.0); }
            p.pos += p.vel * dt;
            if let Some(f) = p.floor && p.pos.y < f { p.pos.y = f; if p.vel.y < 0.0 { p.vel.y = -p.vel.y * 0.3; p.vel.x *= 0.5; p.vel.z *= 0.5; } }
        }
        s.parts.retain(|p| p.age < p.life);
        if crate::sr2_gun70::log83() { // aim83: nearest casing to the camera (a casing within ~0.5 m is drawn as a big blob)
            let near = s.parts.iter().filter(|p| p.floor.is_some()).map(|p| p.pos.distance(cam)).fold(f32::MAX, f32::min);
            if near < s.brass_cam83 || s.brass_cam83 == 0.0 { s.brass_cam83 = near; }
            s.t83 += dt;
            if s.t83 > 1.0 && s.brass > 0 { s.t83 = 0.0; if s.brass_cam83 < 1e6 { log::info!("aim83: nearest casing to the camera {:.2} m (last ~1 s, {} casings alive)", s.brass_cam83, s.parts.iter().filter(|p| p.floor.is_some()).count()); } s.brass_cam83 = 0.0; }
        }
        // fire loop: stop + release tail after the trigger is let go (no shot for refire + 0.08 s)
        s.idle += dt;
        if s.loop_h > 0 && s.idle > s.refire + 0.08 {
            crate::sr2_sfx61::stop61(s.loop_h);
            let rel = std::mem::take(&mut s.release);
            let at = s.loop_pos;
            if !rel.is_empty() { s.cue(&rel, at); }
            log::info!("gun79: fire loop {} #{} stopped after {:.2} s idle (release '{rel}')", s.loop_cue, s.loop_h, s.idle);
            s.loop_h = 0;
        }
        // recoil: the kick offset decays back to 0 (GUESSED 12/s); the camera gets the change of the offset (net zero)
        s.kick *= (1.0 - 12.0 * dt).max(0.0);
        let delta = s.kick - s.kick_out;
        s.kick_out = s.kick;
        s.log_t += dt;
        if s.log_t > 5.0 && s.shots > 0 { s.log_t = 0.0; log::info!("gun79: stat shots {} splashes {} sparks {} brass {} booms {} parts {}", s.shots, s.splashes, s.sparks, s.brass, s.booms, s.parts.len()); }
        delta
    })
}

/// vehicles destroyed by player gunfire (sr2_gun70 take_destroyed70): explode + destroyed in io + riders killed.
pub(crate) fn destroyed79(io: &std::rc::Rc<std::cell::RefCell<crate::sr2_mission::Io>>) {
    if !on() { return; }
    crate::sr2_wreck80::frame(io); // wreck80: wrecks drift / sink / fall + burn, then removed
    let gone = crate::sr2_gun70::take_destroyed70();
    if gone.is_empty() { return; }
    let mut kill: Vec<String> = Vec::new();
    {
        let mut s = io.borrow_mut();
        for n in &gone {
            let Some(v) = s.vehicles.get_mut(n) else { continue };
            if v.destroyed || v.riders.iter().any(|r| r.starts_with('#')) { continue; }
            v.destroyed = true;
            let at = g(v.pos) + Vec3::Y * 1.0;
            let boat = v.kind.to_ascii_lowercase().contains("boat");
            kill.extend(v.riders.iter().cloned());
            log::info!("gun79: vehicle {n} ({}) DESTROYED by player gunfire at {at:.1} -> explosion, riders {:?}", v.kind, v.riders);
            explode79(at, boat);
            crate::sr2_wreck80::start(n, v); // wreck80: the wreck stays (charred, burning, sinks / falls)
        }
    }
    for r in kill { crate::sr2_combat::set_health(&r, 0.0); }
}

/// QA only: STILWATER_GUN79_QA_AIM=<m> - the camera looks at the nearest shown enemy boat / heli within <m> m (engine space target).
pub(crate) fn qa_aim79(io: &std::rc::Rc<std::cell::RefCell<crate::sr2_mission::Io>>, cam: Vec3) -> Option<Vec3> {
    static R: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    let r = *R.get_or_init(|| std::env::var("STILWATER_GUN79_QA_AIM").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0));
    if !on() || r <= 0.0 { return None; }
    let s = io.borrow();
    s.vehicles.iter().filter(|(_, v)| v.shown && !v.destroyed && !v.riders.iter().any(|x| x.starts_with('#')) && { let k = v.kind.to_ascii_lowercase(); k.contains("boat") || k.contains("heli") })
        .map(|(_, v)| g(v.pos) + Vec3::Y * 1.0).filter(|p| (*p - cam).length() < r)
        .min_by(|a, b| (*a - cam).length().total_cmp(&(*b - cam).length()))
}

/// explosion (GUESSED look of retail vehicle explosion): fireball, smoke, sparks, debris; boats add a big water spray.
pub(crate) fn explode79(at: Vec3, boat: bool) {
    if !boat { crate::sr2_rag91::blast91(at); } // rag91: car explosions push / kill fighters around (ragdolls)
    with(|s| {
        s.booms += 1;
        for _ in 0..18 {
            let v = s.rv(4.0) + Vec3::Y * (2.0 + s.rnd() * 3.0);
            let p = at + s.rv(1.0);
            s.push(Part { axis: Vec3::ZERO, pos: p, vel: v, age: 0.0, life: 0.6 + s.rnd() * 0.5, s0: 1.0, s1: 2.6, col: [6.0, 2.6, 0.6, 1.0], add: true, beam: 0.0, lit: false, grav: 1.0, drag: 2.5, tracer: false, floor: None, seg80: None });
        }
        for _ in 0..16 {
            let v = s.rv(1.5) + Vec3::Y * (2.0 + s.rnd() * 2.0);
            s.push(Part { axis: Vec3::ZERO, pos: at + s.rv(1.2), vel: v, age: 0.0, life: 2.5 + s.rnd() * 2.0, s0: 1.0, s1: 4.0, col: [0.12, 0.11, 0.1, 0.7], add: false, beam: 0.0, lit: true, grav: 0.6, drag: 0.8, tracer: false, floor: None, seg80: None });
        }
        s.sparks(at, Vec3::Y, 40);
        if boat { s.splash(at, 4.0); s.splash(at + Vec3::X * 1.5, 3.0); }
        if !s.cue("SFX_CAR_EXP_SM", at) { s.cue("SFX_EXP_GAS_MID", at); }
    });
}

/// sr2_gun70 cards70 (sr2_marker66 particle pass).
pub(crate) fn cards79() -> Vec<sr_render::ParticleCard> {
    if !on() { return Vec::new(); }
    with(|s| {
        let cam = s.cam;
        s.parts.iter().map(|p| {
            let k = (p.age / p.life.max(1e-3)).clamp(0.0, 1.0);
            let size = p.s0 + (p.s1 - p.s0) * k;
            let mut col = p.col;
            if !p.tracer { col[3] *= 1.0 - k * k; }
            if crate::sr2_gun70::tint83() && p.floor.is_some() { col = [1.0, 0.0, 0.0, col[3]]; } // aim83 QA: shell casings red
            if crate::sr2_gun70::tint83() && p.add { col = if p.tracer { [0.2, 2.5, 3.0, col[3]] } else { [3.0, 0.2, 3.0, col[3]] }; } // aim83 QA: tracer cyan, impacts magenta
            if p.tracer && let Some((a, b)) = p.seg80 {
                // muzzle80: streak = [head - beam, head] clamped to [muzzle, end] (head = p.pos flying from the muzzle)
                let len = (b - a).length();
                let to = (b - a) / len.max(1e-4);
                let sh = (p.pos - a).dot(to);
                let (s0, s1) = ((sh - p.beam).clamp(0.0, len), sh.clamp(0.0, len));
                let mid = a + to * (s0 + s1) * 0.5;
                let d = (mid - cam).length();
                if s1 - s0 < 0.02 { col[3] = 0.0; }
                return sr_render::ParticleCard { pos: a + to * s0, axis: to * (s1 - s0).max(0.02), size: 0.02 + d * 0.0016, colour: col, additive: true, soft: true, uv: [0., 0., 1., 1.], ..Default::default() };
            }
            if p.tracer {
                // GUESSED: tracer width grows with distance so it stays ~2 px wide far away
                let d = (p.pos - cam).length();
                return sr_render::ParticleCard { pos: p.pos, axis: if p.axis != Vec3::ZERO { p.axis } else { p.vel * p.beam }, size: 0.025 + d * 0.0016, colour: col, additive: true, soft: true, uv: [0., 0., 1., 1.], ..Default::default() };
            }
            if crate::sr2_shoot86::aim86() { let d = (p.pos - cam).length(); if d < 2.5 { col[3] *= ((d - 1.0) / 1.5).clamp(0.0, 1.0); } } // aim86b: no camera-filling blobs (impacts / droplets < 2.5 m from the eye fade out)
            let axis = if p.beam > 0.0 { if p.floor.is_some() && p.vel.length() < 0.5 { Vec3::X * p.beam } else { p.vel.normalize_or_zero() * p.beam.max(p.vel.length() * 0.02) } } else { Vec3::ZERO };
            sr_render::ParticleCard { pos: p.pos, axis, size, rotation: p.age * 0.8, colour: col, additive: p.add, soft: true, lit: p.lit, uv: [0., 0., 1., 1.], ..Default::default() }
        }).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gun79_water_ray() {
        // a shot from 2 m above the sea going down 10 deg crosses it ~11.5 m out
        let d = Vec3::new(0.0, -(10f32.to_radians().sin()), 10f32.to_radians().cos()).normalize();
        let t = water_t79(Vec3::new(0.0, SEA_Y79 + 2.0, 0.0), d, 200.0).unwrap();
        assert!((t - 11.52).abs() < 0.1, "t {t}");
        assert!(water_t79(Vec3::new(0.0, SEA_Y79 + 2.0, 0.0), Vec3::Z, 200.0).is_none());
    }
    /// retail vehicle tables of the tss01 boat section (hit points for sr2_gun70): cargo test gun79_veh_dump -- --ignored --nocapture
    #[test]
    #[ignore]
    fn gun79_veh_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return };
        for n in ["boat_speed01_veh", "heli_4dr_police01_veh", "boat_yacht02_veh", "vehicles", "boat_speed01", "heli_4dr_police01"] {
            match inst.xtbl(n) {
                Ok(x) => for r in x.records().iter().take(3) { println!("gun79 {n}: {r:?}"); },
                Err(e) => println!("gun79 {n}: ERR {e}"),
            }
        }
    }
}
