// SPDX-License-Identifier: Apache-2.0
//! night38: retail street lamps at night = the chunks' level lights.
//!
//! EVIDENCE (docs/agent_notes/night38.md): every street lamp of the stock chunks carries a
//! level light in tail section `rec136_260` (`sr_chunk::lights`, 2244 lamps city-wide):
//! colour 1.0/0.89/0.80, intensity 1, a SPOT pointing down from the lamp head (parent
//! lamp post instance + 0,5.0..6.3,3.3), cone 0.35/0.92 rad full angles, attenuation
//! 11 -> 17 m. `time_of_day_objects.xtbl` "Street Lights": On 1900, Off 700, Variation
//! +/-10 min. The renderer has 16 local-light slots: the 16 lights nearest the camera
//! are uploaded each frame, faded out towards the cut so nothing pops.
//! GUESSED: the non-lamp level lights (shop/sign spots and omnis) also only at night;
//! per-light switch offset = hash of its position; linear attenuation start..end.
//! STILWATER_NIGHT38=0 = old (no world lights).
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use glam::Vec3;
use sr_chunk::lights::ChunkLight;
use sr_render::{Lighting, PointLight, SpotCone};

#[derive(Clone, Debug)]
pub struct Lamp {
    pub pos: Vec3,
    pub dir: Vec3,
    pub color: Vec3,
    pub spot: bool,
    pub cos_inner: f32,
    pub cos_outer: f32,
    pub start: f32,
    pub end: f32,
    pub street: bool,
    /// Switch offset in hours (+/- Variation).
    pub offset: f32,
    /// interior54: light of an interior variant chunk (shop ceiling lights): always on, ranked first.
    pub interior: bool,
    /// night169: street lamp by parent OR by light name (`*lampPost*StLight*` lights with no parent, census job 17080). // night169
    pub street169: bool,
}

fn store() -> &'static Mutex<HashMap<String, Arc<Vec<Lamp>>>> {
    static S: OnceLock<Mutex<HashMap<String, Arc<Vec<Lamp>>>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

/// int165 LAMP165 (#54): bulb lamps of interior chunks without ceiling omnis (int54::lamps165), per chunk file name.
fn extra165() -> &'static Mutex<HashMap<String, Arc<Vec<Lamp>>>> {
    static S: OnceLock<Mutex<HashMap<String, Arc<Vec<Lamp>>>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn set_extra165(lname: &str, v: Vec<Lamp>) { // int165
    if let Ok(mut m) = extra165().lock() {
        m.insert(lname.to_owned(), Arc::new(v));
    }
}

/// night39: street lamps first + 48 light slots. STILWATER_NIGHT39=0 = night38 (16 nearest of any kind).
pub fn night39() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NIGHT39").as_deref() != Ok("0"))
}

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NIGHT38").as_deref() != Ok("0"))
}

fn lamp(l: &ChunkLight) -> Option<Lamp> {
    let (s, e) = (l.atten[0], l.atten[1]);
    if !(e.is_finite() && e > 0.1 && e < 200.0) {
        return None;
    }
    let pos = Vec3::from(l.position);
    let street = l.parent.as_deref().is_some_and(|p| p.to_ascii_lowercase().contains("lamppost"));
    let h = (pos.x * 12.9898 + pos.z * 78.233).sin() * 43758.547;
    let offset = (h.fract().abs() * 2.0 - 1.0) * (10.0 / 60.0); // time_of_day_objects Variation 10 min
    let half = |a: f32| (a.clamp(0.0, std::f32::consts::TAU) * 0.5).min(std::f32::consts::PI * 0.5 - 1e-3);
    let (ci, co) = (half(l.cone[0]).cos(), half(l.cone[1]).cos());
    Some(Lamp {
        pos,
        dir: { let d = Vec3::from(l.direction).normalize_or_zero(); if d == Vec3::ZERO { Vec3::NEG_Y } else { d } },
        color: Vec3::from(l.color) * l.intensity.clamp(0.0, 4.0),
        spot: l.spot && l.cone[1] > 1e-3,
        cos_inner: ci.max(co + 1e-3),
        cos_outer: co,
        start: s.clamp(0.0, e - 0.01),
        end: e,
        street,
        offset,
        interior: false, // interior54: set by on_chunk
        street169: street || { let n = l.name.to_ascii_lowercase(); n.contains("lamppost") || n.contains("stlight") }, // night169
    })
}

/// World worker thread: remember the chunk's level lights (cheap tail walk).
pub fn on_chunk(lname: &str, data: &[u8]) {
    if !enabled() {
        return;
    }
    match sr_chunk::lights::parse(data) {
        Ok((lights, _glares)) => {
            let mut v: Vec<Lamp> = lights.iter().filter_map(lamp).collect();
            if crate::int54::light_on() && crate::int54::is_interior(lname) { v.iter_mut().for_each(|l| l.interior = true); } // interior54
            log::debug!("night38: {lname}: {} level lights ({} street lamps)", v.len(), v.iter().filter(|l| l.street).count());
            if v.iter().any(|l| l.interior) { // world119 (#54): interior light list for the shop-lighting check
                for (k, l) in lights.iter().enumerate() {
                    log::info!("int119 light {lname} #{k} {:?} fl {:#x}: pos {:.1?} col {:.2?} int {:.2} spot {} cone {:.2?} atten {:.1?} dir {:.2?} parent {:?}", l.name, l.flags, l.position, l.color, l.intensity, l.spot, l.cone, l.atten, l.direction, l.parent);
                }
            }
            if let Ok(mut m) = store().lock() {
                m.insert(lname.to_owned(), Arc::new(v));
            }
        }
        Err(e) => log::debug!("night38: {lname}: lights {e}"),
    }
}

/// look54: weight of the retail tod-window night maps: the time_of_day_objects 19:00-07:00 switch,
/// faded over +/-15 min (the per-object +/-10 min variation, GUESSED as a fade). STILWATER_WIN54_K scales.
pub fn win54_weight(hour: f32) -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    let k = *K.get_or_init(|| std::env::var("STILWATER_WIN54_K").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0));
    let h = hour.rem_euclid(24.0);
    let on = ((h - 18.75) / 0.5).clamp(0.0, 1.0).max(((7.25 - h) / 0.5).clamp(0.0, 1.0));
    on * k
}

/// Retail switch: on from 19:00 to 07:00 (+ the light's own variation).
pub fn lit(hour: f32, offset: f32) -> bool {
    let h = hour.rem_euclid(24.0);
    h >= 19.0 + offset || h < 7.0 + offset
}

/// Upload the nearest retail level lights. `owned` = a cutscene / creator light set owns the
/// array this frame (only the spot cones are reset then).
pub fn apply(world: &crate::world::World, cam: Vec3, hour: f32, lighting: &mut Lighting, owned: bool) {
    lighting.local_spots = [SpotCone::default(); PointLight::MAX];
    lighting.night_windows = win54_weight(hour); // look54: lit windows / neon
    lighting.night169 = [crate::night169::amb_smooth(if !owned && enabled() && crate::night169::on() && lighting.tod.sr1 && !crate::interiors::inside169(cam) { 1.0 - (1.0 - crate::night169::amb()) * crate::night169::night_k(hour, 0.0) } else { 1.0 }), 0.0, 0.0, 0.0]; // night169: night ambient scale (old ambient indoors)
    if owned || !enabled() {
        sr_render::post53::set_coronas53(Vec::new()); // look53
        return;
    }
    let mut lists: Vec<Arc<Vec<Lamp>>> = {
        let Ok(m) = store().lock() else { return };
        world
            .slots
            .iter()
            .filter(|s| s.enabled && matches!(s.state, crate::world::SlotState::Loaded(_)))
            .filter_map(|s| m.get(&s.name.to_ascii_lowercase()).cloned())
            .collect()
    };
    // int165 LAMP165 (#54): bulb lamps only where the chunk's own level lights have no omni (room without ceiling lights)
    if crate::int54::lamp165_on() {
        if let (Ok(x), Ok(m)) = (extra165().lock(), store().lock()) {
            if !x.is_empty() {
                for s in world.slots.iter().filter(|s| s.enabled && matches!(s.state, crate::world::SlotState::Loaded(_))) {
                    let k = s.name.to_ascii_lowercase();
                    if let Some(e) = x.get(&k) {
                        if !m.get(&k).is_some_and(|own| own.iter().any(|l| !l.spot)) {
                            lists.push(e.clone());
                        }
                    }
                }
            }
        }
    }
    const MAX_D: f32 = 160.0;
    let n169 = crate::night169::on(); // night169
    let mut cand: Vec<(f32, &Lamp, f32)> = Vec::with_capacity(256); // night169: + TOD weight
    for l in lists.iter().flat_map(|v| v.iter()) {
        let w = if l.interior { 1.0 } else if n169 { crate::night169::night_k(hour, if l.street169 { l.offset } else { 0.0 }) } else if lit(hour, if l.street { l.offset } else { 0.0 }) { 1.0 } else { 0.0 }; // night169: smooth fade
        if w <= 0.0 { // interior54: interior lights always on
            continue;
        }
        if n169 && !l.interior && !crate::night169::in_front(cam, l.pos, l.end) { continue; } // night169: range sphere behind the camera
        let d = (l.pos - cam).length() - l.end;
        if d < MAX_D {
            // night39: street lamps first (a row of pools down the street); the other level lights
            // (shop/sign spots, omnis) only win a slot when much nearer. GUESSED weighting (retail
            // assigns per-object light lists, 8223F6D8, not a camera-nearest set).
            let k = if night39() && !(if n169 { l.street169 } else { l.street }) && !l.interior { if n169 { d.max(0.0) * 1.3 + 6.0 } else { d.max(0.0) * 2.0 + 20.0 } } else { d.max(0.0) }; // interior54: interior lights rank like street lamps // night169: shop/sign/neon lights nearer to the lamps
            cand.push((k, l, w));
        }
    }
    let slots = if night39() { PointLight::MAX - crate::sr1qa75::reserve() } else { 16 }; // night39: 48 slots (night38: 16) // sr1qa75: minus the car headlight spots
    let n = cand.len().min(slots);
    if n < cand.len() {
        cand.select_nth_unstable_by(n, |a, b| a.0.total_cmp(&b.0));
    }
    let cut = if cand.len() > n { cand[n].0.min(MAX_D) } else { MAX_D };
    let mut out = [PointLight::default(); PointLight::MAX];
    for (i, (d, l, w)) in cand.iter().take(n).enumerate() {
        let fade = ((cut - d) / 12.0).clamp(0.0, 1.0) * w; // night169: w = 1 unless NIGHTLIGHT169 fades
        let (g169, r169) = if n169 && !l.interior { (crate::night169::lamp(), crate::night169::range()) } else { (1.0, 1.0) }; // night169: remaster lamp gain / reach (GUESSED)
        out[i] = PointLight { position: l.pos, color: l.color * g169, radius: l.end * r169, intensity: fade };
        if l.spot {
            lighting.local_spots[i] = SpotCone { direction: l.dir, cos_inner: l.cos_inner, cos_outer: l.cos_outer, start: l.start * r169 };
        } else {
            let flag = if l.interior { 2.0 } else { 1.0 }; // interior54: 2 = linear start..end atten in common.wgsl
            lighting.local_spots[i] = SpotCone { direction: Vec3::ZERO, cos_inner: flag, cos_outer: 1.0, start: l.start * r169 };
        }
    }
    lighting.local_lights = out;
    crate::sr1qa75::apply_spots(lighting); // sr1qa75: HEAD75 car headlight spots in the free slots
    coronas53(&lists, cam, hour); // look53
    static LOGGED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let k = LOGGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if k % 600 == 0 {
        log::info!("night38: hour {hour:.2} {} candidates, {n} uploaded (street {}), cut {cut:.0} m, nearest-beyond-range {:?}", cand.len(), cand.iter().take(n).filter(|c| c.1.street).count(), cand.iter().take(n).map(|c| c.0).fold(f32::MAX, f32::min));
    }
}

/// look53: soft additive corona at every lit street-lamp head within 220 m (nearest 160),
/// HDR bright so the post53 bloom makes the lamp glow. Retail glares.xtbl 'LevelParking GL'
/// (glare_glow_white.tga, Max radius 3, Distance_Factor 0.6, colour 255/255/226 a150);
/// the bitmap is not found in any peg -> soft round card. Size/intensity GUESSED by shots.
fn coronas53(lists: &[Arc<Vec<Lamp>>], cam: Vec3, hour: f32) {
    if !sr_render::post53::corona53_on() {
        return;
    }
    const MAX_D: f32 = 220.0;
    let gain = std::env::var("STILWATER_CORONA53_K").ok().and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(4.0);
    let mut v: Vec<(f32, &Lamp)> = lists
        .iter()
        .flat_map(|l| l.iter())
        .filter(|l| l.street && lit(hour, l.offset))
        .map(|l| ((l.pos - cam).length(), l))
        .filter(|(d, _)| *d < MAX_D && *d > 0.5)
        .collect();
    v.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    v.truncate(160);
    let tint = Vec3::new(1.0, 1.0, 226.0 / 255.0);
    let mut extra: Vec<sr_render::ParticleCard> = Vec::new();
    if cone64_on() {
        // sr1look64: CONE64 - retail glares.xtbl 'LevelParking GL' (every street lamp, chunk glare hash
        // 0xDCF3E187): Volumetric_Bitmap v_cone_medium.tga, Volumetric_Length 10, Light_Color 255/255/226
        // a150, plus the corona Scale_Factor 2 / Max 3 halo. The bitmaps are in no peg -> soft beam card
        // down the lamp's spot axis + a wide dim halo card. Widths/intensities GUESSED (shots).
        let k = cone64_k();
        for &(d, l) in v.iter().filter(|(d, _)| *d < 140.0) {
            let fade = ((140.0 - d) / 30.0).clamp(0.0, 1.0) * 150.0 / 255.0;
            let c = l.color.normalize_or_zero() * 3f32.sqrt() * tint * fade * k;
            if l.spot && cone76_on() {
                // sr1qa76: CONE76 - the single soft beam card drew a uniform grey ellipse under the lamp (the
                // 'smear', s75 n_02..08). v_cone_medium is a cone: narrow + bright at the lamp head, wide + faint
                // towards the ground. Approximate it with 5 overlapping soft cards along the axis that widen
                // and fade (GUESSED profile), total energy ~ half of the old beam.
                let len = 10.0f32.min(l.end.max(4.0)) * 0.8;
                let half = (1.0 - l.cos_outer * l.cos_outer).max(0.0).sqrt() / l.cos_outer.max(0.2); // tan(half outer)
                const N: usize = 8; // 9420: 5 cards read as a string of beads -> 8 with 2.6x overlap
                for i in 0..N {
                    let t = (i as f32 + 0.5) / N as f32;
                    let seg = len / N as f32;
                    let w = (len * t * half * 0.6).clamp(0.15, 3.0);
                    let a = 0.026 * (1.0 - t).powf(1.3) * (1.0 + 0.6 * (1.0 - t));
                    extra.push(sr_render::ParticleCard {
                        pos: l.pos + l.dir * (seg * i as f32 - seg * 0.8),
                        axis: l.dir * (seg * 2.6),
                        size: w,
                        colour: [c.x * a, c.y * a, c.z * a, 1.0],
                        additive: true,
                        soft: true,
                        ..Default::default()
                    });
                }
            } else if l.spot {
                let len = 10.0f32.min(l.end.max(4.0));
                let half = (1.0 - l.cos_outer * l.cos_outer).max(0.0).sqrt() / l.cos_outer.max(0.2); // tan(half outer)
                extra.push(sr_render::ParticleCard {
                    pos: l.pos,
                    axis: l.dir * len,
                    size: (len * half * 0.55).clamp(0.6, 4.0),
                    colour: [c.x * 0.10, c.y * 0.10, c.z * 0.10, 1.0],
                    additive: true,
                    soft: true,
                    ..Default::default()
                });
            }
            extra.push(sr_render::ParticleCard {
                pos: l.pos + (cam - l.pos) / d * 0.5,
                size: (1.0 + d * 0.012).min(3.0), // retail Scale_Factor 2 .. Max 3 (GUESSED mapping)
                colour: [c.x * 0.18, c.y * 0.18, c.z * 0.18, 1.0],
                additive: true,
                soft: true,
                ..Default::default()
            });
        }
    }
    let cards = v
        .iter()
        .map(|&(d, l)| {
            let fade = ((MAX_D - d) / 40.0).clamp(0.0, 1.0) * 150.0 / 255.0;
            let c = l.color.normalize_or_zero() * 3f32.sqrt() * tint * gain * fade;
            sr_render::ParticleCard {
                pos: l.pos + (cam - l.pos) / d * 0.45, // in front of the lamp head (depth test)
                size: (0.22 + d * 0.006).min(3.0), // look53: smaller hot core, bloom makes the halo
                colour: [c.x, c.y, c.z, 1.0],
                additive: true,
                soft: true,
                ..Default::default()
            }
        })
        .chain(extra) // sr1look64: CONE64
        .chain(crate::sr1qa75::take_cards()) // sr1qa75: HEAD75 car head/tail light coronas
        .collect();
    sr_render::post53::set_coronas53(cards);
}

/// sr1look64: CONE64 street-lamp light cones + wide halo (retail glares.xtbl LevelParking GL).
/// STILWATER_CONE64=0 = old (core corona only); STILWATER_CONE64_K scales (default 1).
fn cone64_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_CONE64").as_deref() != Ok("0"))
}

/// sr1qa76: CONE76 = tapered street-lamp cone (5 widening/fading cards) instead of the CONE64 single beam
/// ellipse. STILWATER_CONE76=1 on (default OFF until shots verified), =0 old CONE64 beam.
fn cone76_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_CONE76").as_deref() != Ok("0")) // sr1qa77: default ON (9421 looked good)
}
fn cone64_k() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_CONE64_K").ok().and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(1.0).clamp(0.0, 8.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn night38_street_light_schedule() {
        assert!(lit(22.0, 0.0) && lit(2.0, 0.0) && lit(19.0, 0.0) && lit(6.9, 0.0));
        assert!(!lit(12.0, 0.0) && !lit(7.0, 0.0) && !lit(18.99, 0.0));
        assert!(!lit(19.1, 10.0 / 60.0) && lit(7.1, 10.0 / 60.0));
    }
}
