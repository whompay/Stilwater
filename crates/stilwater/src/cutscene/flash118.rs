// SPDX-License-Identifier: Apache-2.0
//! flash118 (SR1_ISSUES #26): opening cutscene tss_intro, some gunshots had no muzzle flash. intro113 INFERRED the
//! shooter from the soundtrack onsets (present, standing, armed, aiming within 25 deg of an enemy).
//!
//! RETAIL DATA (VERIFIED byte decode, docs/agent_notes/flash118.md): the scene effects cs_tss_intro_01..04
//! (cutscene.xtbl custom_vfx, whole scene) hold the shootout's muzzle flashes as particle EMITTER records
//! (header pair @0x28/0x2c, 0xb4 bytes each): +0x14 type hash, +0x1c sub-block (word +4 = texture index into the
//! table @0x18/0x1c; light emitters have sub-block magic e99798fd = no texture), +0x44 18 floats, +0x8c five
//! (key count, offset) channels: ch0 = position keys (t, x, y, z) slate-local, ch2 = spawn-rate keys (t, rate).
//! The muzzle groups are parameter-exact copies of the gameplay muzz_handgun / muzz_mac / muzz_md effects
//! (preload_lower.vpp), switched on by their rate keys at the shot times (51.57 .. 83.77 s) at the gun's keyed
//! position. Blood hits, ground debris, spray mist, glass and the car explosion are in the same files.
//! Rule (data): a muzzle group = emitters of one effect sharing one rate-key on-time list, with an exp_flare04
//! texture and no blood / debris / rock / billow / fire / glass / water / heat texture.
//! Runtime: each on-interval fires our gameplay muzzle flash (fx.rs) at the nearest held gun muzzle within
//! MATCH_M of the retail position (+ tracer, as front26). ds_sparks03 groups WITHOUT the fire_a.mov flash sprite (sparks03 +
//! flare sets 04#8 54.60-54.93 and 02#101 66.83-67.83, 0.4-0.7 m up, log: 0.13-0.43 m from CS_car bones, moving
//! with the car) = bullet sparks on the car -> fx impact. Anything else unmatched: a flash at the retail position.
//! Inside the retail shootout window the inferred onsets are not used; outside it intro113 stays (old behaviour).
//! GUESSED: REP (repeat cadence inside a long burst), MATCH_M, free-flash direction (toward the lens).
//! STILWATER_FLASH118=0 = old (intro113 inferred flashes everywhere).

use glam::Vec3;
use std::sync::Mutex;

/// flash118: default ON, STILWATER_FLASH118=0 = old.
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FLASH118").map_or(true, |v| v.trim() != "0"))
}

pub const REP: f32 = 0.067; // GUESSED: one flash per ~4 frames inside a burst (retail sprite rate 60/s, life 0.033 = continuous)
pub const MATCH_M: f32 = 0.6; // GUESSED: retail flash position -> our held gun muzzle (job 11850: matches 0.06-0.36 m)
const ONE_SHOT: f32 = 0.034; // open-ended rate key (no off key): one frame
const BAD: [&str; 9] = ["blood", "debris", "rock", "billow", "fire0", "fire_0", "glass", "wtr", "water"];

fn be32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn bef(b: &[u8], o: usize) -> Option<f32> {
    be32(b, o).map(f32::from_bits)
}

/// One retail muzzle group (slate-local positions).
#[derive(Clone, Debug)]
pub struct Group {
    pub label: String,
    /// rate on-intervals (start, end)
    pub on: Vec<(f32, f32)>,
    /// position keys (t, slate-local)
    pub pos: Vec<(f32, Vec3)>,
    pub textures: Vec<String>,
}

fn textures(b: &[u8]) -> Vec<String> {
    let (Some(n), Some(o)) = (be32(b, 0x18), be32(b, 0x1c)) else { return Vec::new() };
    if n > 256 { return Vec::new(); }
    (0..n as usize).filter_map(|i| {
        let s = be32(b, o as usize + 4 * i)? as usize;
        let e = s + b.get(s..)?.iter().position(|&c| c == 0)?;
        Some(String::from_utf8_lossy(&b[s..e]).into_owned())
    }).collect()
}

/// Muzzle groups of one compiled effect.
pub fn groups(effect: &str, b: &[u8]) -> Vec<Group> {
    groups_at(effect, b, 0.0, true)
}

/// csfx118: muzzle groups with every key shifted by `dt` (the vfx's camera-shot start). `intro` = tss_intro rules
/// (unchanged); other scenes: the muzzle template also carries ds_wtr_ripple01 (lc08_scene02, VERIFIED) and its
/// fire_a.mov + ds_exp_bright_256 half has its own on-list without exp_flare04 -> muzzle = flare04 or fire_a + exp_bright.
pub fn groups_at(effect: &str, b: &[u8], dt: f32, intro: bool) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    if b.get(0..4) != Some(b"WB17") { return out; }
    let tex = textures(b);
    let (Some(n), Some(off)) = (be32(b, 0x28), be32(b, 0x2c)) else { return out };
    if n > 4096 { return out; }
    // (on-list key, textures, pos keys, first record)
    let mut acc: Vec<(Vec<(f32, f32)>, Vec<String>, Vec<(f32, Vec3)>, usize)> = Vec::new();
    for i in 0..n as usize {
        let r = off as usize + i * 0xb4;
        let w = |k: usize| be32(b, r + 4 * k);
        let Some(sub) = w(7) else { continue };
        let light = be32(b, sub as usize) == Some(0xe997_98fd);
        let tname = if light { (!intro).then(|| String::from("(light)")) } else { be32(b, sub as usize + 4).and_then(|k| tex.get(k as usize)).cloned() }; // csfx118: lights named outside tss_intro
        let (Some(pc), Some(po), Some(rc), Some(ro)) = (w(35), w(36), w(39), w(40)) else { continue };
        if rc == 0 || rc > 4096 || pc == 0 || pc > 4096 { continue; }
        let rk: Vec<(f32, f32)> = (0..rc as usize).filter_map(|k| Some((bef(b, ro as usize + 8 * k)? + dt, bef(b, ro as usize + 8 * k + 4)?))).collect(); // csfx118: + dt
        let pk: Vec<(f32, Vec3)> = (0..pc as usize).filter_map(|k| {
            let o = po as usize + 16 * k;
            Some((bef(b, o)? + dt, Vec3::new(bef(b, o + 4)?, bef(b, o + 8)?, bef(b, o + 12)?))) // csfx118: + dt
        }).collect();
        if rk.len() != rc as usize || pk.is_empty() || rk.iter().any(|(t, v)| !t.is_finite() || !v.is_finite()) || pk.iter().any(|(t, p)| !t.is_finite() || !p.is_finite()) { continue; }
        let mut on = Vec::new();
        for j in 0..rk.len() {
            if rk[j].1 > 0.0 && (j == 0 || rk[j - 1].1 <= 0.0) {
                let s = rk[j].0;
                let e = rk[j + 1..].iter().find(|k| k.1 <= 0.0).map_or(s + ONE_SHOT, |k| k.0);
                on.push((s, e.max(s + ONE_SHOT)));
            }
        }
        if on.is_empty() { continue; }
        let key: Vec<(f32, f32)> = on.iter().map(|&(s, _)| (s, 0.0)).collect();
        let near = |a: &Vec<(f32, f32)>| a.len() == key.len() && a.iter().zip(&key).all(|(x, y)| (x.0 - y.0).abs() < 1e-3);
        match acc.iter_mut().find(|g| near(&g.0.iter().map(|&(s, _)| (s, 0.0)).collect())) {
            Some(g) => {
                if let Some(t) = tname { g.1.push(t); }
                for (a, x) in g.0.iter_mut().zip(&on) { a.1 = a.1.max(x.1); }
            }
            None => acc.push((on, tname.into_iter().collect(), pk, i)),
        }
    }
    for (on, tx, pos, first) in acc {
        // csfx118: outside tss_intro a group keyed at the slate origin (|p| < 0.25 m) is parented to a scene object
        // (vk06b_scene02 / vk02_scene02_car fire at (0,0,0)) - parent unknown, not drawn (GUESSED)
        if !intro && pos[0].1.length() < 0.25 { continue; }
        let lower: Vec<String> = tx.iter().map(|t| t.to_ascii_lowercase()).collect();
        let has = |x: &str| lower.iter().any(|t| t.starts_with(x));
        // csfx118: non-intro rule (VERIFIED templates: lc08 fire_a + ds_exp_bright_256; vk4a 60.37 muzz_front01 + a light emitter)
        let flare = has("exp_flare04") || (!intro && (has("muzz_front") || ((has("fire_a") || has("(light)")) && has("ds_exp_bright"))));
        let bad = lower.iter().any(|t| BAD.iter().filter(|x| intro || !(x.contains("wtr") || x.contains("water"))).any(|x| t.contains(x)) || t.contains("heat_dist")); // csfx118
        if !flare || bad { continue; }
        // the bullet-spark sets carry ds_sparks03 and no fire_a.mov flash sprite (muzzle groups: fire_a.mov, or the
        // smoke/flare half of a split handgun template without sparks03)
        let spark = lower.iter().any(|t| t.starts_with("ds_sparks03")) && !lower.iter().any(|t| t.starts_with("fire_a"));
        let label = format!("{}#{first}{}", effect.trim_end_matches(".effect_xbox2"), if spark { SPARKS } else { "" });
        log::info!("flash118: {label} muzzle group on {:?} pos0 {:.2?} ({} keys) textures {:?}", on.iter().map(|x| (x.0 * 1000.0).round() / 1000.0).collect::<Vec<_>>(), pos[0].1, pos.len(), tx);
        out.push(Group { label, on, pos, textures: tx });
    }
    out
}

const SPARKS: &str = " sparks";
/// A ds_sparks03 group without the muzzle flash sprite (fire_a.mov): bullet sparks (cs_tss_intro_04#8, 02#101 = on the CS_car body).
pub fn is_spark(label: &str) -> bool {
    label.ends_with(SPARKS)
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

/// One flash: (cutscene time, slate-local position, group label).
pub fn flashes(gs: &[Group]) -> Vec<(f32, Vec3, String)> {
    let mut v: Vec<(f32, Vec3, String)> = Vec::new();
    for g in gs {
        for &(s, e) in &g.on {
            let mut t = s;
            while t == s || t < e - REP * 0.5 { // a 0.067-0.1 s single-shot interval = one flash
                v.push((t, pos_at(&g.pos, t), g.label.clone()));
                t += REP;
            }
        }
    }
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    // one flash per gun: groups of one muzzle template (and the same shot in two effect files) overlap
    let mut out: Vec<(f32, Vec3, String)> = Vec::new();
    for x in v {
        if out.iter().rev().take_while(|y| x.0 - y.0 < 0.05).any(|y| y.1.distance(x.1) < 0.6) { continue; }
        out.push(x);
    }
    out
}

struct Scene {
    name: String,
    /// (t, world position, label)
    flashes: Vec<(f32, Vec3, String)>,
}
static SCENE: Mutex<Option<Scene>> = Mutex::new(None);
static FREE: Mutex<Vec<(Vec3, Vec3, bool)>> = Mutex::new(Vec::new());

/// Loader thread (runtime.rs, next to spray118): the scene's retail muzzle flashes in world space.
/// csfx118: `vfx` = the scene's effects (csfx118::list; old = tss_intro cs_tss_intro_0N), `map(shot, p)` = slate-local
/// position of an effect keyed to camera shot `shot` -> world.
pub fn load(assets: &sr_character::Assets, scene: &str, vfx: &[super::csfx118::Vfx], map: &dyn Fn(usize, Vec3) -> Vec3) {
    if let Ok(mut s) = SCENE.lock() { *s = None; }
    if !on() || vfx.is_empty() { return; } // csfx118: was scoped to tss_intro (the list is tss_intro only with STILWATER_CSFX118=0)
    let intro = scene.eq_ignore_ascii_case("tss_intro");
    let mut gs: Vec<(usize, Group)> = Vec::new();
    for v in vfx {
        let Ok(b) = assets.read(&v.file) else { continue };
        gs.extend(groups_at(&v.file, &b, v.t0, intro).into_iter().map(|g| (v.shot, g)));
    }
    // csfx118: world space per group (each vfx has its own shot slate); flashes() dedupes across files as before
    let gw: Vec<Group> = gs.iter().map(|(shot, g)| Group { pos: g.pos.iter().map(|&(t, p)| (t, map(*shot, p))).collect(), ..g.clone() }).collect();
    let f: Vec<(f32, Vec3, String)> = flashes(&gw);
    log::info!("flash118: {scene}: {} muzzle groups, {} flashes at {:?}", gs.len(), f.len(), f.iter().map(|x| (x.0 * 1000.0).round() / 1000.0).collect::<Vec<_>>());
    if let Ok(mut s) = SCENE.lock() { *s = Some(Scene { name: scene.to_owned(), flashes: f }); }
}

/// The scene has retail muzzle flashes and `t` lies in their window (first - 0.5 .. last + 0.5 s).
pub fn covers(scene: &str, t: f32) -> bool {
    if !on() { return false; }
    let Ok(s) = SCENE.lock() else { return false };
    s.as_ref().filter(|s| s.name.eq_ignore_ascii_case(scene)).and_then(|s| Some((s.flashes.first()?.0, s.flashes.last()?.0)))
        .is_some_and(|(a, b)| t >= a - 0.5 && t <= b + 0.5)
}

/// cine120 #72 shot120: true when `scene` has retail muzzle-flash data (flash118 loaded, at least one flash). With
/// STILWATER_SHOT120 (default ON, =0 old) such a scene takes ALL its gun flashes from that data: the intro113 inferred
/// flashes outside the retail window are dropped (tss_intro shot 17 'Buenas noches' 47.97 / 48.73: soundtrack onsets with
/// no retail flash and no recoil in any clip, test cine119_recoil job scene12 12207 -> CS_lcc flashed with his gun still
/// in his lap, cine119 c40_sheet.jpg).
pub fn owns_scene(scene: &str) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !on() || !*ON.get_or_init(|| std::env::var("STILWATER_SHOT120").map_or(true, |v| v.trim() != "0")) { return false; }
    let Ok(s) = SCENE.lock() else { return false };
    s.as_ref().is_some_and(|s| s.name.eq_ignore_ascii_case(scene) && !s.flashes.is_empty())
}

/// Retail flashes in (t0, t].
pub fn fires(scene: &str, t0: f32, t: f32) -> Vec<(f32, Vec3, String)> {
    let Ok(s) = SCENE.lock() else { return Vec::new() };
    s.as_ref().filter(|s| s.name.eq_ignore_ascii_case(scene)).map_or(Vec::new(), |s| s.flashes.iter().filter(|x| x.0 > t0 && x.0 <= t).cloned().collect())
}

/// A retail flash with no held gun near it: flash only (no tracer), drawn by app.rs.
/// `hit` = on the car body (bullet impact sparks instead of a flash).
pub fn push_free(p: Vec3, d: Vec3, hit: bool) {
    if let Ok(mut f) = FREE.lock() { f.push((p, d, hit)); }
}
pub fn take_free() -> Vec<(Vec3, Vec3, bool)> {
    FREE.lock().map(|mut f| std::mem::take(&mut *f)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    /// Dump the retail muzzle groups of tss_intro (SR1_PACKFILES or the default packs).
    #[test]
    fn flash118_dump() {
        let Ok(assets) = sr_character::Assets::open_default() else { return };
        let mut gs = Vec::new();
        for k in 1..=4 {
            let name = format!("cs_tss_intro_{k:02}.effect_xbox2");
            if let Ok(b) = assets.read(&name) { gs.extend(super::groups(&name, &b)); }
        }
        for g in &gs { println!("{} on {:?} pos0 {:?} tex {:?}", g.label, g.on, g.pos[0].1, g.textures); }
        for f in super::flashes(&gs) { println!("flash {:.3} {:.2?} {}", f.0, f.1, f.2); }
    }
}
