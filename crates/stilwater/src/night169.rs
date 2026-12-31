// SPDX-License-Identifier: Apache-2.0
//! night169: NIGHTLIGHT169 (USER s169 remaster feature, row #308) - real lights at night.
//!
//! The renderer already shades one forward list of 48 local lights (sr-render Lighting.local_lights, common.wgsl shade_sun)
//! on world, props, cars and characters. night169 feeds that list better at night:
//! - smooth time-of-day weight (retail time_of_day_objects 'Street Lights' / 'Headlights' On 1900 Off 700 Variation 10,
//!   VERIFIED; the 30 min fade instead of a pop is GUESSED),
//! - view-aware ranking of the chunk level lights (lights whose range sphere lies behind the camera do not take a slot) and
//!   shop / sign / neon level lights ranked closer to the street lamps (night39 penalised them hard),
//! - dynamic lights first: car headlight ground spots on up to 8 cars in view (was 4 nearest), red tail-lamp omnis on the
//!   6 nearest cars in view, a short warm muzzle-flash omni per shot (all colours / ranges / durations GUESSED: no retail
//!   numbers for them in vehicles.xtbl / weapons.xtbl; the effectx light element is not decoded).
//! STILWATER_NIGHTLIGHT169=0 = old (c168_1). The gfx70 knob `night169` (STILWATER_AB70="night169=0") flips the same switch
//! in-process for the GPU cost A/B.
use glam::Vec3;
use std::sync::Mutex;
use std::time::Instant;

pub fn on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_NIGHTLIGHT169").as_deref() != Ok("0")) && sr_render::gfx70::night169() > 0.5
}

/// Gain on the dynamic (car / muzzle) lights, STILWATER_NIGHTLIGHT169_K (default 1).
pub fn k() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_NIGHTLIGHT169_K").ok().and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(1.0).clamp(0.0, 8.0))
}

fn envf(name: &str, def: f32, lo: f32, hi: f32) -> f32 {
    std::env::var(name).ok().and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(def).clamp(lo, hi)
}

/// Night ambient + moon + fill scale at full night (GUESSED remaster look), STILWATER_NIGHTLIGHT169_AMB (default 0.6, 1 = retail).
pub fn amb() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| envf("STILWATER_NIGHTLIGHT169_AMB", 0.6, 0.0, 1.0))
}

/// Ambient scale eased towards `target` (~0.5 s, so walking through a door does not pop); 1 passes at once when off.
pub fn amb_smooth(target: f32) -> f32 {
    static S: Mutex<Option<(f32, Instant)>> = Mutex::new(None);
    let Ok(mut s) = S.lock() else { return target };
    let now = Instant::now();
    let v = match *s {
        Some((v, t)) if on() => { let dt = now.duration_since(t).as_secs_f32().min(0.5); v + (target - v) * (1.0 - (-dt * 6.0).exp()) }
        _ => target,
    };
    *s = Some((v, now));
    v
}

/// Level-light colour gain (GUESSED), STILWATER_NIGHTLIGHT169_LAMP (default 1.5, retail 1).
pub fn lamp() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| envf("STILWATER_NIGHTLIGHT169_LAMP", 1.5, 0.0, 8.0))
}

/// Level-light reach scale on the retail attenuation start/end (GUESSED), STILWATER_NIGHTLIGHT169_RANGE (default 1.25).
pub fn range() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| envf("STILWATER_NIGHTLIGHT169_RANGE", 1.25, 0.5, 3.0))
}

/// Night weight 0..1: on 18:45 -> 19:15, off 06:45 -> 07:15 (shifted by the light's own variation `offset` in hours).
pub fn night_k(hour: f32, offset: f32) -> f32 {
    let h = (hour - offset).rem_euclid(24.0);
    ((h - 18.75) / 0.5).clamp(0.0, 1.0).max(((7.25 - h) / 0.5).clamp(0.0, 1.0))
}

static VIEW: Mutex<Option<Vec3>> = Mutex::new(None);

/// app.rs, every frame before the lights are picked: camera forward.
pub fn set_view(fwd: Vec3) {
    if let Ok(mut v) = VIEW.lock() { *v = Some(fwd.normalize_or_zero()).filter(|f| *f != Vec3::ZERO); }
}

pub fn view() -> Option<Vec3> {
    VIEW.lock().ok().and_then(|v| *v)
}

/// Is a light's range sphere (centre `p`, radius `r`) at least partly in front of the camera plane?
pub fn in_front(cam: Vec3, p: Vec3, r: f32) -> bool {
    view().map_or(true, |f| (p - cam).dot(f) > -r)
}

/// Light duration of one muzzle flash (s), GUESSED (retail flash cards live 0.04-0.05 s).
const FLASH_S: f32 = 0.1;
static FLASHES: Mutex<Vec<(Vec3, Instant)>> = Mutex::new(Vec::new());

/// fx.rs muzzle_flash: one shot fired at `pos`.
pub fn flash(pos: Vec3) {
    if !on() || !pos.is_finite() { return; }
    if let Ok(mut f) = FLASHES.lock() {
        let now = Instant::now();
        f.retain(|x| now.duration_since(x.1).as_secs_f32() < FLASH_S);
        if f.len() < 16 { f.push((pos, now)); }
    }
}

/// Live muzzle lights: (position, strength 1 -> 0), nearest `max` to the camera.
pub fn flashes(cam: Vec3, max: usize) -> Vec<(Vec3, f32)> {
    let Ok(mut f) = FLASHES.lock() else { return Vec::new() };
    let now = Instant::now();
    f.retain(|x| now.duration_since(x.1).as_secs_f32() < FLASH_S);
    let mut v: Vec<(Vec3, f32)> = f.iter().map(|x| (x.0, 1.0 - now.duration_since(x.1).as_secs_f32() / FLASH_S)).filter(|x| x.0.distance(cam) < 80.0).collect();
    v.sort_by(|a, b| a.0.distance_squared(cam).total_cmp(&b.0.distance_squared(cam)));
    v.truncate(max);
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn night169_weight() {
        assert_eq!(night_k(12.0, 0.0), 0.0);
        assert_eq!(night_k(23.0, 0.0), 1.0);
        assert_eq!(night_k(2.0, 0.0), 1.0);
        assert_eq!(night_k(18.5, 0.0), 0.0);
        assert!((night_k(19.0, 0.0) - 0.5).abs() < 1e-4);
        assert!((night_k(7.0, 0.0) - 0.5).abs() < 1e-4);
        assert_eq!(night_k(8.0, 0.0), 0.0);
    }

    /// night169 census (VERIFIED retail data): level lights per stock chunk, street lamps vs other (shop / sign / neon / omni),
    /// and the most saturated (coloured = neon-like) non-street lights with position. SR1_PACKFILES needed.
    #[test]
    #[ignore]
    fn night169_census() {
        let packs = sr_formats::vpp::PackSet::open_dir(std::env::var("SR1_PACKFILES").unwrap()).unwrap();
        let (mut ts, mut to, mut tsp) = (0, 0, 0);
        for i in 0..100 {
            let name = format!("sr_chunk{i:02}.bbchunk_xbox2");
            let Ok(d) = packs.read(&name) else { continue };
            let Ok((ls, gl)) = sr_chunk::lights::parse(&d) else { println!("N169 {name} parse error"); continue };
            let street = ls.iter().filter(|l| l.parent.as_deref().is_some_and(|p| p.to_ascii_lowercase().contains("lamppost"))).count();
            let other: Vec<_> = ls.iter().filter(|l| !l.parent.as_deref().is_some_and(|p| p.to_ascii_lowercase().contains("lamppost"))).collect();
            ts += street; to += other.len(); tsp += other.iter().filter(|l| l.spot).count();
            println!("N169 {name}: {} lights, street {street}, other {} (spot {}), glares {}", ls.len(), other.len(), other.iter().filter(|l| l.spot).count(), gl.len());
            let sat = |c: [f32; 3]| { let mx = c[0].max(c[1]).max(c[2]); let mn = c[0].min(c[1]).min(c[2]); if mx > 0.0 { (mx - mn) / mx } else { 0.0 } };
            let mut o = other.clone();
            o.sort_by(|a, b| sat(b.color).total_cmp(&sat(a.color)));
            for l in o.iter().take(6) {
                println!("N169   {:28} pos {:7.1} {:6.1} {:7.1} col {:.2} {:.2} {:.2} int {:.2} spot {} atten {:.1}-{:.1} parent {:?}", l.name, l.position[0], l.position[1], l.position[2], l.color[0], l.color[1], l.color[2], l.intensity, l.spot, l.atten[0], l.atten[1], l.parent);
            }
        }
        println!("N169 TOTAL street {ts} other {to} (other spots {tsp})");
    }
}
