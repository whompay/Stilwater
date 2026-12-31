// SPDX-License-Identifier: Apache-2.0
//! fx118 (SR1_ISSUES #36): opening cutscene tss_intro, the remaining timed retail scene effects.
//!
//! RETAIL DATA (VERIFIED byte decode, docs/agent_notes/fx118.md; layout = flash118): the scene effects
//! cs_tss_intro_01..04.effect_xbox2 (cutscene.xtbl custom_vfx, whole scene) hold particle EMITTER records
//! (header pair @0x28/0x2c, 0xb4 bytes each): +0x1c sub-block (word +4 = texture index), +0x44 18 floats
//! (#11 = particle size), +0x8c five (count, offset) channels: ch0 position keys (t, x, y, z) slate-local,
//! ch1 orientation keys (t, qx, qy, qz, qw), ch2 spawn-rate keys (t, rate/s).
//! Emitters sharing one rate on-time list at one place = one effect. Classified by their retail textures:
//!   blood   (ds_bloodhit01 / blooddrops / bloodmist / bloodhaze)  01: 52.73 56.53 62.67 63.63 63.87 67.97 68.10, 02: 36.5 42.5
//!   debris  (ds_rock_gray_lt / ds_debris_multi, on the ground)    01: 53.2 53.53 53.8, 02: 58.37 58.7 58.97 (bullets walking along the ground)
//!   crash   (exp_glow_yel + ds_debris_me) / glass (glass_shard01)  01: 69.10 / 69.13 at the crashed CS_car
//!   fire    (ds_fire04 / ds_fire_haze / fire_a.mov / heat)         03: 69.37-102 small, 03+04: 70.3-91 big (rate ramps to ~280/s)
//!   mist    (ds_smk_vol_gray01 + fire_a.mov / cf_org_flame_04, keyed along the spray can) 02: 21.87-23.73 24.3-26.87, 22.07-22.4, 39.4-39.7
//!   splash  (ds_wtr_sparse / ripple / water_drop)                  02: 37.6
//! NOT here: muzzle groups (exp_flare04 / smoke_light_haze / sparks = flash118) and the blast set >= 101.7 s (boom118).
//! Runtime: our gameplay fx (fx.rs blood / impact / crash / glass_shards / flame / smoke_puff + mist118) at the retail
//! time and keyed position; spawn rate from the rate keys (linear between keys: the authors double a key for a step).
//! GUESSED: our particle looks (retail sprite params not decoded), blood direction (from the last retail muzzle flash),
//! FIRE_CAP / MIST_RATE, mist colour (VK yellow = spray118's retail puff material tint), splash colour.
//! STILWATER_FX118=0 = old (none of these drawn).

use glam::{Quat, Vec3};
use std::sync::Mutex;

/// fx118: default ON, STILWATER_FX118=0 = old.
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FX118").map_or(true, |v| v.trim() != "0"))
}

const BLAST_T: f32 = 101.7; // boom118 owns the explosion set (all on-times >= this)
const FIRE_CAP: f32 = 40.0; // GUESSED: our flames/s at most (retail big fire ~280 sprites/s of 3 m cards)
const MIST_RATE: f32 = 0.4; // GUESSED: our mist puffs per retail spawn (80/s -> 32/s)
const MIST_TINT: [f32; 4] = [1.0, 0.91, 0.408, 0.30]; // spray118 VERIFIED puff material tint (VK yellow), alpha GUESSED

fn be32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn bef(b: &[u8], o: usize) -> Option<f32> {
    be32(b, o).map(f32::from_bits).filter(|v| v.is_finite())
}

/// One retail emitter record (slate-local).
#[derive(Clone, Debug)]
pub struct Em {
    pub idx: usize,
    pub tex: String,
    pub pos: Vec<(f32, Vec3)>,
    pub rot: Vec<(f32, Quat)>,
    pub rate: Vec<(f32, f32)>,
    pub size: f32,
}

fn textures(b: &[u8]) -> Vec<String> {
    let (Some(n), Some(o)) = (be32(b, 0x18), be32(b, 0x1c)) else { return Vec::new() };
    if n > 256 { return Vec::new(); }
    (0..n as usize).filter_map(|i| {
        let s = be32(b, o as usize + 4 * i)? as usize;
        let e = s + b.get(s..)?.iter().position(|&c| c == 0)?;
        Some(String::from_utf8_lossy(&b[s..e]).to_ascii_lowercase())
    }).collect()
}

/// All emitter records of one compiled effect.
pub fn emitters(b: &[u8]) -> Vec<Em> {
    emitters_at(b, 0.0)
}

/// csfx118: emitter records with every key time shifted by `dt` (the vfx's camera-shot start).
pub fn emitters_at(b: &[u8], dt: f32) -> Vec<Em> {
    let mut out = Vec::new();
    if b.get(0..4) != Some(b"WB17") { return out; }
    let tex = textures(b);
    let (Some(n), Some(off)) = (be32(b, 0x28), be32(b, 0x2c)) else { return out };
    if n > 4096 { return out; }
    for i in 0..n as usize {
        let r = off as usize + i * 0xb4;
        let w = |k: usize| be32(b, r + 4 * k);
        let Some(sub) = w(7) else { continue };
        let light = be32(b, sub as usize) == Some(0xe997_98fd);
        let tname = if light { String::from("(light)") } else { be32(b, sub as usize + 4).and_then(|k| tex.get(k as usize)).cloned().unwrap_or_default() };
        let ch = |k: usize, stride: usize| -> Vec<Vec<f32>> {
            let (Some(c), Some(o)) = (w(35 + 2 * k), w(36 + 2 * k)) else { return Vec::new() };
            if c == 0 || c > 4096 { return Vec::new(); }
            (0..c as usize).map_while(|j| (0..stride).map(|m| bef(b, o as usize + 4 * (j * stride + m))).collect::<Option<Vec<f32>>>()).collect()
        };
        let pos: Vec<(f32, Vec3)> = ch(0, 4).into_iter().map(|v| (v[0] + dt, Vec3::new(v[1], v[2], v[3]))).collect(); // csfx118: + dt
        let rot: Vec<(f32, Quat)> = ch(1, 5).into_iter().map(|v| (v[0] + dt, Quat::from_xyzw(v[1], v[2], v[3], v[4]))).filter(|q| (q.1.length() - 1.0).abs() < 0.02).collect();
        let rate: Vec<(f32, f32)> = ch(2, 2).into_iter().map(|v| (v[0] + dt, v[1])).collect();
        if pos.is_empty() || rate.is_empty() { continue; }
        out.push(Em { idx: i, tex: tname, pos, rot, rate, size: bef(b, r + 0x44 + 4 * 11).unwrap_or(0.1) });
    }
    out
}

/// Rate on-intervals (first positive key after a zero .. next zero key).
fn on_list(rk: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut on = Vec::new();
    for j in 0..rk.len() {
        if rk[j].1 > 0.0 && (j == 0 || rk[j - 1].1 <= 0.0) {
            let s = rk[j].0;
            let e = rk[j + 1..].iter().find(|k| k.1 <= 0.0).map_or(s + 0.034, |k| k.0);
            on.push((s, e.max(s + 0.034)));
        }
    }
    on
}

/// Spawn rate at `t` (linear between keys, held outside).
fn rate_at(rk: &[(f32, f32)], t: f32) -> f32 {
    if rk.is_empty() || t < rk[0].0 { return 0.0; }
    for w in rk.windows(2) {
        let ((t0, a), (t1, b)) = (w[0], w[1]);
        if t >= t0 && t < t1 { return if t1 > t0 { a + (b - a) * (t - t0) / (t1 - t0) } else { b }; }
    }
    rk.last().map_or(0.0, |k| k.1)
}

fn pos_at(keys: &[(f32, Vec3)], t: f32) -> Vec3 {
    let mut p = keys[0].1;
    for w in keys.windows(2) {
        let ((t0, p0), (t1, p1)) = (w[0], w[1]);
        if t <= t0 { return p; }
        p = if t1 > t0 && t < t1 { p0.lerp(p1, (t - t0) / (t1 - t0)) } else { p1 };
    }
    p
}

fn rot_at(keys: &[(f32, Quat)], t: f32) -> Quat {
    let Some(mut q) = keys.first().map(|k| k.1) else { return Quat::IDENTITY };
    for w in keys.windows(2) {
        let ((t0, q0), (t1, q1)) = (w[0], w[1]);
        if t <= t0 { return q; }
        q = if t1 > t0 && t < t1 { q0.slerp(q1, (t - t0) / (t1 - t0)) } else { q1 };
    }
    q
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class { Blood, Splash, Glass, Crash, Debris, Fire, Mist, Muzzle, Blast, Other, /** csfx118: non-intro explosion */ Explo }

/// One retail effect = emitters of one file sharing an on-time list at one place.
#[derive(Clone, Debug)]
pub struct Group {
    pub label: String,
    pub class: Class,
    pub on: Vec<(f32, f32)>,
    pub ems: Vec<Em>,
}

impl Group {
    fn has(&self, s: &str) -> bool { self.ems.iter().any(|e| e.tex.contains(s)) }
    /// the emitter that carries the motion: most position keys
    fn lead(&self) -> &Em { self.ems.iter().max_by_key(|e| e.pos.len()).unwrap_or(&self.ems[0]) }
}

fn classify(g: &Group, intro: bool) -> Class {
    let moving = g.on.iter().map(|o| o.1 - o.0).sum::<f32>() > 0.2;
    if !intro { return classify_other(g); } // csfx118
    if g.on.iter().all(|o| o.0 >= BLAST_T) { Class::Blast }
    else if g.has("blood") { Class::Blood }
    else if g.has("wtr_") || g.has("water_drop") { Class::Splash }
    else if g.has("glass") { Class::Glass }
    else if g.has("rock_") || g.has("debris_multi") { Class::Debris }
    else if g.has("debris_me") || g.has("glow_yel") { Class::Crash }
    else if g.has("fire04") || g.has("fire_haze") || g.has("heat_dist") || g.has("fire_01") { Class::Fire }
    else if g.has("flare04") || g.has("smoke_light_haze") || g.has("sparks") { Class::Muzzle }
    else if g.has("smk_vol_gray01") && moving && intro { Class::Mist } // csfx118: elsewhere smk_vol = gun smoke (lc08 muzzle), not the VK spray mist
    else { Class::Other }
}

/// csfx118: other cutscenes (VERIFIED texture sets): big explosion = ds_exp_billow* / ds_exp_dark02 (vk06b_scene02 shot 5,
/// vk02_scene02_car); window blast = ds_billow_dark + ds_exp_dark02_sm (vk02_scene02 floors, with glass) -> sparks/dust (crash)
/// or glass; muzzle = exp_flare04 / muzz_front01 / fire_a or light + ds_exp_bright_256 (lc08, vk4a; carries ds_wtr_ripple01,
/// smk_vol smoke). Mist (VK spray) is tss_intro only.
fn classify_other(g: &Group) -> Class {
    let small = g.has("billow_dark") || g.has("exp_dark02_sm");
    if g.has("exp_billow") || (g.has("exp_dark") && !small) { Class::Explo }
    else if g.has("blood") { Class::Blood }
    else if g.has("glass") { Class::Glass }
    else if small { Class::Crash }
    else if g.has("flare04") || g.has("muzz_front") || ((g.has("fire_a") || g.has("(light)")) && g.has("exp_bright")) { Class::Muzzle }
    else if g.has("wtr_") || g.has("water_drop") { Class::Splash }
    else if g.has("rock_") || g.has("debris_multi") { Class::Debris }
    else if g.has("debris_me") || g.has("glow_yel") { Class::Crash }
    else if g.has("fire04") || g.has("fire_haze") || g.has("heat_dist") || g.has("fire_01") { Class::Fire }
    else { Class::Other }
}

/// Group + classify the emitters of one effect file.
pub fn groups(effect: &str, b: &[u8]) -> Vec<Group> {
    groups_at(effect, b, 0.0, true)
}

/// csfx118: groups with keys shifted by `dt`; `intro` = tss_intro class rules (unchanged).
pub fn groups_at(effect: &str, b: &[u8], dt: f32, intro: bool) -> Vec<Group> {
    let mut gs: Vec<Group> = Vec::new();
    let short = effect.trim_end_matches(".effect_xbox2");
    for e in emitters_at(b, dt) {
        let on = on_list(&e.rate);
        if on.is_empty() { continue; }
        let p0 = pos_at(&e.pos, on[0].0);
        let same = |g: &Group| g.on.len() == on.len() && g.on.iter().zip(&on).all(|(a, b)| (a.0 - b.0).abs() < 1e-3)
            && pos_at(&g.ems[0].pos, on[0].0).distance(p0) < 0.6;
        match gs.iter_mut().find(|g| same(&**g)) {
            Some(g) => { for (a, x) in g.on.iter_mut().zip(&on) { a.1 = a.1.max(x.1); } g.ems.push(e); }
            None => gs.push(Group { label: format!("{short}#{}", e.idx), class: Class::Other, on, ems: vec![e] }),
        }
    }
    for g in &mut gs { g.class = classify(g, intro); }
    gs
}

/// One-shot effect (world space).
#[derive(Clone, Debug)]
pub enum Fx {
    /// bullet hit on a character: (pos, travel dir)
    Blood(Vec3, Vec3),
    /// bullet hitting the ground: (pos, travel dir)
    Debris(Vec3, Vec3),
    /// car crash sparks/dust: (pos, normal)
    Crash(Vec3, Vec3),
    /// glass shards: (pos, throw dir)
    Glass(Vec3, Vec3),
    /// liquid splash: pos
    Splash(Vec3),
    /// continuous: a flame tongue (pos, jitter radius), smoke (pos)
    Flame(Vec3, f32),
    Smoke(Vec3),
    /// continuous: a mist puff (pos, dir)
    Mist(Vec3, Vec3),
    /// csfx118: explosion (other scenes; tss_intro's is boom118)
    Explo(Vec3),
}

impl Fx {
    /// One-shot (worth a live capture).
    pub fn shot(&self) -> bool { !matches!(self, Fx::Flame(..) | Fx::Smoke(..) | Fx::Mist(..)) }
}

/// Continuous emitter in world space.
struct Cont {
    label: String,
    mist: bool,
    pos: Vec<(f32, Vec3)>,
    dir: Vec<(f32, Vec3)>,
    rate: Vec<Vec<(f32, f32)>>,
    radius: f32,
    acc: f32,
    smoke: f32,
}

struct Scene {
    name: String,
    one: Vec<(f32, Fx, String)>,
    cont: Vec<Cont>,
    last_t: f32,
}
static SCENE: Mutex<Option<Scene>> = Mutex::new(None);

/// Loader thread (runtime.rs, after flash118): the scene's retail effects in world space.
/// csfx118: `vfx` = the scene's effects (csfx118::list; old = tss_intro cs_tss_intro_0N at shot 1); `map(shot, p)` /
/// `dir(shot, v)` = slate-local -> world for an effect keyed to camera shot `shot` (its slate).
pub fn load(assets: &sr_character::Assets, scene: &str, vfx: &[super::csfx118::Vfx], map: &dyn Fn(usize, Vec3) -> Vec3, dir: &dyn Fn(usize, Vec3) -> Vec3) {
    if let Ok(mut s) = SCENE.lock() { *s = None; }
    if !on() || vfx.is_empty() { return; } // csfx118: was scoped to tss_intro (the list is tss_intro only with STILWATER_CSFX118=0)
    let intro = scene.eq_ignore_ascii_case("tss_intro");
    let mut gs: Vec<(usize, Group)> = Vec::new();
    let mut fl: Vec<(f32, Vec3, String)> = Vec::new(); // csfx118: world space
    for v in vfx {
        let Ok(b) = assets.read(&v.file) else { continue };
        fl.extend(super::flash118::flashes(&super::flash118::groups_at(&v.file, &b, v.t0, intro)).into_iter().map(|(t, p, l)| (t, map(v.shot, p), l)));
        gs.extend(groups_at(&v.file, &b, v.t0, intro).into_iter().map(|g| (v.shot, g)));
    }
    fl.sort_by(|a, b| a.0.total_cmp(&b.0));
    // shooter: the last retail muzzle flash before the hit (GUESSED: the hit is that bullet); csfx118: world space
    let from = |t: f32, p: Vec3, fb: Vec3| -> Vec3 {
        fl.iter().rev().find(|f| f.0 <= t + 0.02 && t - f.0 < 1.5 && f.1.distance(p) > 1.0).map_or(fb, |f| (p - f.1).normalize_or(fb))
    };
    let mut one: Vec<(f32, Fx, String)> = Vec::new();
    let mut cont: Vec<Cont> = Vec::new();
    for (shot, g) in &gs {
        let shot = *shot;
        // csfx118: outside tss_intro a group keyed at the slate origin is parented to a scene object (parent unknown) -> skipped (GUESSED)
        if !intro && pos_at(&g.lead().pos, g.on[0].0).length() < 0.25 { log::info!("fx118: {} {:?} at the slate origin (object-parented?) skipped", g.label, g.class); continue; }
        let map = |p: Vec3| map(shot, p); // csfx118: this vfx's slate
        let wdir = |v: Vec3| dir(shot, v).normalize_or(Vec3::Y);
        let lead = g.lead();
        let emit_dir = |t: f32| rot_at(&lead.rot, t) * Vec3::Z; // VERIFIED on the spray can: +Z points at the tag wall
        log::info!("fx118: {} {:?} on {:?} pos0 {:.2?} world {:.2?} textures {:?}", g.label, g.class,
            g.on.iter().map(|x| ((x.0 * 1000.0).round() / 1000.0, (x.1 * 1000.0).round() / 1000.0)).collect::<Vec<_>>(),
            pos_at(&lead.pos, g.on[0].0), map(pos_at(&lead.pos, g.on[0].0)), g.ems.iter().map(|e| e.tex.trim_end_matches(".tga")).collect::<Vec<_>>());
        match g.class {
            Class::Blood => for &(s, e) in &g.on {
                // a moving hit (keyed over the interval) leaves a trail: one hit per 0.05 s along the keys
                let moving = pos_at(&lead.pos, s).distance(pos_at(&lead.pos, e)) > 0.3;
                let mut t = s;
                loop {
                    let p = pos_at(&lead.pos, t);
                    one.push((t, Fx::Blood(map(p), from(t, map(p), wdir(emit_dir(t)))), g.label.clone())); // csfx118: world-space shooter dir
                    t += 0.05;
                    if !moving || t >= e { break; }
                }
            },
            Class::Debris => for &(s, e) in &g.on {
                let t = (s + 0.034).min(e);
                let p = pos_at(&lead.pos, t);
                let p = Vec3::new(p.x, g.ems.iter().map(|x| pos_at(&x.pos, t).y).fold(f32::MAX, f32::min), p.z); // ground emitter
                one.push((s, Fx::Debris(map(p), from(s, map(p), wdir(Vec3::NEG_Y))), g.label.clone())); // csfx118: world-space shooter dir
            },
            Class::Crash => one.push((g.on[0].0, Fx::Crash(map(pos_at(&lead.pos, g.on[0].0)), wdir(Vec3::Y)), g.label.clone())),
            Class::Glass => one.push((g.on[0].0, Fx::Glass(map(pos_at(&lead.pos, g.on[0].0)), wdir(Vec3::Y)), g.label.clone())),
            Class::Splash => for &(s, _) in &g.on { one.push((s, Fx::Splash(map(pos_at(&lead.pos, s))), g.label.clone())); },
            Class::Fire | Class::Mist => {
                let mist = g.class == Class::Mist;
                let rates: Vec<Vec<(f32, f32)>> = g.ems.iter()
                    .filter(|e| if mist { e.tex.contains("smk_vol") } else { e.tex.contains("fire") && !e.tex.contains("smoke") })
                    .map(|e| e.rate.clone()).collect();
                let pos: Vec<(f32, Vec3)> = lead.pos.iter().map(|&(t, p)| (t, map(p))).collect();
                let p0 = pos_at(&pos, g.on[0].0);
                // the same fire in two effect files / three on-lists at one spot: one emitter (rates max)
                if let Some(c) = cont.iter_mut().find(|c| c.mist == mist && pos_at(&c.pos, g.on[0].0).distance(p0) < 0.8) {
                    c.rate.extend(rates);
                    c.label.push_str(&format!("+{}", g.label));
                    continue;
                }
                let dkeys: Vec<(f32, Vec3)> = if lead.rot.is_empty() { vec![(0.0, wdir(Vec3::Z))] } else { lead.rot.iter().map(|&(t, q)| (t, wdir(q * Vec3::Z))).collect() };
                let radius = (g.ems.iter().map(|e| e.size).fold(0.0, f32::max) * 0.3).clamp(0.1, 1.0);
                cont.push(Cont { label: g.label.clone(), mist, pos, dir: dkeys, rate: rates, radius, acc: 0.0, smoke: 0.0 });
            }
            // csfx118: one blast per explosion set (several emitter groups within 1 s / 3 m = one)
            Class::Explo => {
                let p = map(pos_at(&lead.pos, g.on[0].0));
                if !one.iter().any(|x| matches!(x.1, Fx::Explo(q) if q.distance(p) < 3.0 && (x.0 - g.on[0].0).abs() < 1.0)) { one.push((g.on[0].0, Fx::Explo(p), g.label.clone())); }
            }
            Class::Muzzle | Class::Blast | Class::Other => {}
        }
    }
    one.sort_by(|a, b| a.0.total_cmp(&b.0));
    // several groups paint one hit (e.g. blood haze sub-sets 0.1-0.2 m apart): one fx per hit
    let mut ded: Vec<(f32, Fx, String)> = Vec::new();
    let at = |f: &Fx| match f { Fx::Blood(p, _) | Fx::Debris(p, _) | Fx::Crash(p, _) | Fx::Glass(p, _) | Fx::Splash(p) | Fx::Flame(p, _) | Fx::Smoke(p) | Fx::Mist(p, _) | Fx::Explo(p) => *p };
    for x in one {
        if ded.iter().rev().take_while(|y| x.0 - y.0 < 0.06).any(|y| std::mem::discriminant(&y.1) == std::mem::discriminant(&x.1) && at(&y.1).distance(at(&x.1)) < 0.35) { continue; }
        ded.push(x);
    }
    log::info!("fx118: {scene}: {} groups, {} one-shots at {:?}, {} continuous {:?}", gs.len(), ded.len(),
        ded.iter().map(|x| format!("{:.2} {}", x.0, match x.1 { Fx::Blood(..) => "blood", Fx::Debris(..) => "debris", Fx::Crash(..) => "crash", Fx::Glass(..) => "glass", Fx::Splash(..) => "splash", Fx::Explo(..) => "explosion", _ => "?" })).collect::<Vec<_>>(),
        cont.len(), cont.iter().map(|c| format!("{} {} r{:.2}", c.label, if c.mist { "mist" } else { "fire" }, c.radius)).collect::<Vec<_>>());
    if let Ok(mut s) = SCENE.lock() { *s = Some(Scene { name: scene.to_owned(), one: ded, cont, last_t: -1.0 }); }
}

/// Per frame while a cutscene plays (app.rs, after boom118): effects to spawn since the last call.
/// `actors` = (name, bone world positions) of the posed actors, only called for the hit log.
pub fn take(scene: &str, t: f32, actors: &dyn Fn() -> Vec<(String, Vec<Vec3>)>) -> Vec<Fx> {
    let mut out = Vec::new();
    if !on() { return out; }
    let Ok(mut g) = SCENE.lock() else { return out };
    let Some(s) = g.as_mut().filter(|s| s.name.eq_ignore_ascii_case(scene)) else { return out };
    let t0 = s.last_t;
    s.last_t = t;
    if t0 < 0.0 || t <= t0 || t - t0 > 0.5 { return out; } // first frame / seek / pause: nothing replayed
    for (te, f, label) in s.one.iter().filter(|x| x.0 > t0 && x.0 <= t) {
        let p = match f { Fx::Blood(p, _) | Fx::Debris(p, _) | Fx::Crash(p, _) | Fx::Glass(p, _) | Fx::Splash(p) | Fx::Explo(p) => *p, _ => Vec3::ZERO };
        let near = actors().into_iter().filter_map(|(n, b)| b.iter().map(|q| q.distance(p)).min_by(f32::total_cmp).map(|d| (n, d))).min_by(|a, b| a.1.total_cmp(&b.1));
        log::info!("fx118: t {te:.3} ({t:.3}) {label} {f:?} -> nearest actor {:?}", near.map(|(n, d)| format!("{n} {d:.2} m")));
        out.push(f.clone());
    }
    let dt = t - t0;
    for c in &mut s.cont {
        let r = c.rate.iter().map(|rk| rate_at(rk, t)).fold(0.0, f32::max);
        if r <= 0.0 { c.acc = 0.0; continue; }
        let p = pos_at(&c.pos, t);
        if c.mist {
            c.acc += dt * r * MIST_RATE;
            let d = pos_at(&c.dir, t).normalize_or(Vec3::X);
            while c.acc >= 1.0 { c.acc -= 1.0; out.push(Fx::Mist(p, d)); }
        } else {
            c.acc += dt * r.min(FIRE_CAP);
            c.smoke += dt * (r.min(FIRE_CAP) * 0.25).max(1.0);
            while c.acc >= 1.0 { c.acc -= 1.0; out.push(Fx::Flame(p, c.radius)); }
            while c.smoke >= 1.0 { c.smoke -= 1.0; out.push(Fx::Smoke(p)); }
        }
    }
    out
}

/// Play one effect with our gameplay particles (app.rs). Returns true for a one-shot (live capture).
pub fn apply(fx: &mut crate::fx::Fx, e: Fx) -> bool {
    let shot = e.shot();
    match e {
        Fx::Blood(p, d) => { fx.blood(p, d); fx.blood(p, d); }
        Fx::Debris(p, d) => {
            fx.impact(p, Vec3::Y, d);
            for k in 0..3 { fx.mist118(p + Vec3::Y * 0.1, Vec3::Y * (0.4 + 0.2 * k as f32), [0.62, 0.58, 0.52, 0.55], (0.15, 0.9), 1.6, 0.4, true); }
        }
        Fx::Crash(p, n) => { fx.crash(p, n); fx.crash(p, n); }
        Fx::Glass(p, d) => fx.glass_shards(p, d),
        Fx::Splash(p) => for _ in 0..10 { fx.mist118(p, Vec3::Y * 0.6, [0.75, 0.8, 0.85, 0.45], (0.04, 0.25), 0.5, 1.5, true); },
        Fx::Flame(p, r) => fx.flame_at118(p, r),
        Fx::Smoke(p) => fx.smoke_puff(p, 0.7),
        Fx::Mist(p, d) => fx.mist118(p + d * 0.03, d * 2.5, MIST_TINT, (0.03, 0.28), 0.45, 0.5, false),
        Fx::Explo(p) => fx.explosion(p), // csfx118: gameplay explosion look (retail sprites not decoded, GUESSED)
    }
    shot
}
