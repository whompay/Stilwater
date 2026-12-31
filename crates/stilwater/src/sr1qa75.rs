// SPDX-License-Identifier: Apache-2.0
//! sr1qa75: SR1 free-roam look upgrades (session 75).
//!
//! HEAD75 (default ON since s76, STILWATER_HEAD75=0 = off): car head/tail lights at night.
//! EVIDENCE: every SR1 car carries locators `headlight_glare_*` (front lamps), `brakelight_*` (rear)
//! and one `headlight` centre locator (sr-vehicle test veh27_car, job render12_9223: car_2dr_sports05
//! headlight_glare_Headlight_R/L at (+-0.65, -0.24, 2.34), brakelight_RED_Brakelght_BL/BR at -2.53;
//! car_4dr_standard08 headlight_glare_Headlight_L/R, brakelight_Brake_L/R). Retail glares.xtbl:
//! 'SR Headlight 01' = HeadlightGlow.tga, white 255/255/255, Max radius 1, Distance_Factor 0.5,
//! Scale_Factor 2, Cone_Angle 120; 'SR Brakelight 01' = TaillightGlow.tga, Max 0.4, Cone_Angle 150.
//! The glow bitmaps are in no peg we load -> soft round additive cards (like look53's lamp coronas).
//! Lights on with the retail 'Street Lights' schedule (time_of_day_objects.xtbl On 1900 / Off 700).
//! GUESSED: corona size mapping (radius grows with distance up to Max), intensities, tail colour
//! (the bitmap is red), and the headlight ground spot (cone 22/40 deg half angles, 26 m, 4 nearest cars)
//! - SR1 360 projects a headlight light on the road at night (spot, no retail numbers found).
use glam::{Mat4, Vec3};
use sr_render::{Lighting, ParticleCard, PointLight, SpotCone};
use std::sync::Mutex;

/// sr1qa76: DEFAULT ON (job render12_9420 night chase shots s76/sr1qa/pc_* LOOKED: tail lights, headlights,
/// oncoming cars, road spot). STILWATER_HEAD75=0 = off (old).
pub fn head75_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_HEAD75").as_deref() != Ok("0"))
}

/// Gain for the corona cards (STILWATER_HEAD75_K, default 1).
fn k75() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_HEAD75_K").ok().and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(1.0).clamp(0.0, 8.0))
}

/// Max cars that also light the road (spot slots taken from the 48 local-light slots).
fn spots75() -> usize {
    static V: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_HEAD75_SPOTS").ok().and_then(|s| s.parse::<usize>().ok()).unwrap_or(4).min(12))
}

/// Car lamp points in car space, cached per model name: (front lamps, rear lamps, centre headlight).
type Lamps = (Vec<Vec3>, Vec<Vec3>, Option<Vec3>);

fn lamps(car: &sr_vehicle::Car) -> Lamps {
    let mut front = Vec::new();
    let mut rear = Vec::new();
    for l in &car.locators {
        let n = l.name.to_ascii_lowercase();
        let p = Vec3::from(l.position);
        if n.starts_with("headlight_glare_") && !n.contains("spot") && !n.contains("lgt_") { front.push(p); }
        if n.starts_with("brakelight_") { rear.push(p); }
    }
    // fall back: no named glare points -> two points at the front corners of the box (GUESSED).
    if front.is_empty() {
        let (a, b) = (car.bbox_min, car.bbox_max);
        let y = a.y + (b.y - a.y) * 0.35;
        let x = (b.x - a.x) * 0.5 * 0.7;
        front = vec![Vec3::new(x, y, b.z - 0.15), Vec3::new(-x, y, b.z - 0.15)];
    }
    if rear.is_empty() {
        let (a, b) = (car.bbox_min, car.bbox_max);
        let y = a.y + (b.y - a.y) * 0.45;
        let x = (b.x - a.x) * 0.5 * 0.7;
        rear = vec![Vec3::new(x, y, a.z + 0.1), Vec3::new(-x, y, a.z + 0.1)];
    }
    let centre = car.locator("headlight").map(|l| Vec3::from(l.position));
    (front, rear, centre)
}

static CARDS: Mutex<Vec<ParticleCard>> = Mutex::new(Vec::new());
static SPOTS: Mutex<Vec<(Vec3, Vec3)>> = Mutex::new(Vec::new());
/// night169: tail-lamp omni centres (world) + this frame's night weight for the dynamic lights.
static TAILS169: Mutex<Vec<Vec3>> = Mutex::new(Vec::new());
static K169: Mutex<f32> = Mutex::new(0.0);

/// Cards built this frame (night38::coronas53 appends them to the corona list).
pub fn take_cards() -> Vec<ParticleCard> {
    CARDS.lock().map(|mut c| std::mem::take(&mut *c)).unwrap_or_default()
}

/// Number of local-light slots the car spots want this frame (night38 leaves them free).
pub fn reserve() -> usize {
    SPOTS.lock().map(|s| s.len()).unwrap_or(0) + TAILS169.lock().map(|s| s.len()).unwrap_or(0) + FLASH169.lock().map(|s| s.len()).unwrap_or(0) // night169
}

/// night169: muzzle lights picked for this frame (position, strength).
static FLASH169: Mutex<Vec<(Vec3, f32)>> = Mutex::new(Vec::new());

/// Build this frame's car light cards + spots. `cars` = (world transform, model) of every car that
/// has its lights on (traffic + the driven car). Call before night38::apply.
pub fn frame<'a>(cars: impl Iterator<Item = (Mat4, &'a sr_vehicle::Car)>, cam: Vec3, hour: f32) {
    let n169 = crate::night169::on(); // night169
    let k169 = if n169 { crate::night169::night_k(hour, 0.0) } else { 0.0 }; // night169: smooth 'Headlights' weight
    let on = head75_on() && (if n169 { k169 > 0.0 } else { crate::night38::lit(hour, 0.0) }) && sr_render::post53::corona53_on();
    let mut tails: Vec<(f32, Vec3)> = Vec::new(); // night169
    let mut cards = Vec::new();
    let mut spots: Vec<(f32, Vec3, Vec3)> = Vec::new();
    if on {
        let k = k75();
        for (m, car) in cars {
            let pos = m.w_axis.truncate();
            let d0 = pos.distance(cam);
            if d0 > 180.0 { continue; }
            let fwd = m.transform_vector3(Vec3::Z).normalize_or_zero();
            let (front, rear, centre) = lamps(car);
            let fade = ((180.0 - d0) / 40.0).clamp(0.0, 1.0) * k;
            for (pts, dir, max_r, cone, col) in [(&front, fwd, 1.0f32, 120.0f32, [1.0f32, 0.97, 0.9]), (&rear, -fwd, 0.4, 150.0, [1.0, 0.08, 0.04])] {
                let cos_edge = (cone * 0.5).to_radians().cos();
                for p in pts.iter() {
                    let w = m.transform_point3(*p);
                    let to = cam - w;
                    let d = to.length().max(0.01);
                    let facing = to.dot(dir) / d;
                    if facing <= cos_edge { continue; }
                    let vis = ((facing - cos_edge) / (1.0 - cos_edge)).clamp(0.0, 1.0).powf(0.7) * fade;
                    // retail Variable_Radius: grows with distance (Distance_Factor 0.5, Scale_Factor 2) up to Max (GUESSED mapping)
                    let r = (0.06 + d * 0.5 * 0.02).min(max_r);
                    let front_lamp = col[1] > 0.5;
                    let g = if front_lamp { 3.0 } else { 2.2 };
                    cards.push(ParticleCard { pos: w + to / d * 0.12, size: r, colour: [col[0] * g * vis, col[1] * g * vis, col[2] * g * vis, 1.0], additive: true, soft: true, ..Default::default() });
                    if front_lamp {
                        // wide dim halo (bloom-like) around the head lamp
                        cards.push(ParticleCard { pos: w + to / d * 0.12, size: (r * 3.2).min(2.4), colour: [0.11 * vis, 0.107 * vis, 0.1 * vis, 1.0], additive: true, soft: true, ..Default::default() });
                    }
                }
            }
            if n169 && d0 < 45.0 && crate::night169::in_front(cam, pos, 6.0) { // night169: tail-lamp light at the rear lamps' centre
                let r = rear.iter().copied().sum::<Vec3>() / rear.len().max(1) as f32;
                tails.push((d0, m.transform_point3(r) - fwd * 0.35));
            }
            if n169 && !crate::night169::in_front(cam, pos, 30.0) { continue; } // night169: headlight pool not in view
            let c = centre.unwrap_or_else(|| front.iter().copied().sum::<Vec3>() / front.len().max(1) as f32);
            let cw = m.transform_point3(c) + fwd * 0.3;
            let dir = (fwd - m.transform_vector3(Vec3::Y).normalize_or_zero() * 0.14).normalize_or_zero();
            spots.push((d0, cw, dir));
        }
    }
    spots.sort_by(|a, b| a.0.total_cmp(&b.0));
    spots.retain(|s| s.0 < if n169 { 90.0 } else { 70.0 }); // night169: 90 m
    spots.truncate(if on { if n169 { spots75().max(8) } else { spots75() } } else { 0 }); // night169: 8 cars
    tails.sort_by(|a, b| a.0.total_cmp(&b.0));
    tails.truncate(if on { 6 } else { 0 }); // night169
    if let Ok(mut t) = TAILS169.lock() { *t = tails.into_iter().map(|t| t.1).collect(); }
    if let Ok(mut f) = FLASH169.lock() { *f = if n169 && k169 > 0.0 { crate::night169::flashes(cam, 4) } else { Vec::new() }; } // night169
    if let Ok(mut x) = K169.lock() { *x = k169 * crate::night169::k(); }
    if let Ok(mut c) = CARDS.lock() { *c = cards; }
    if let Ok(mut s) = SPOTS.lock() { *s = spots.into_iter().map(|s| (s.1, s.2)).collect(); }
}

/// Put the car spots into the last local-light slots (night38 used at most MAX - reserve()).
pub fn apply_spots(lighting: &mut Lighting) {
    let Ok(s) = SPOTS.lock() else { return };
    // first free slots (the shader loops up to the last active slot -> keep them packed, perfgpu70)
    let mut free = (0..PointLight::MAX).filter(|&i| !(lighting.local_lights[i].radius > 0.0 && lighting.local_lights[i].intensity > 0.0)).collect::<Vec<_>>().into_iter();
    let n169 = crate::night169::on(); // night169
    let k169 = K169.lock().map(|k| *k).unwrap_or(0.0);
    // night169: muzzle flashes first (short, bright), then the headlight spots, then the tail lamps.
    if n169 && let Ok(f) = FLASH169.lock() {
        for (p, w) in f.iter() {
            let Some(slot) = free.next() else { break };
            // GUESSED: warm 9 m omni, 3x the lamp colour, linear decay over 0.07 s
            lighting.local_lights[slot] = PointLight { position: *p, color: Vec3::new(1.0, 0.72, 0.38) * 3.0, radius: 9.0, intensity: w * k169 };
            lighting.local_spots[slot] = SpotCone { direction: Vec3::ZERO, cos_inner: 1.0, cos_outer: 1.0, start: 0.0 };
        }
    }
    for (p, dir) in s.iter() {
        let Some(slot) = free.next() else { break };
        if n169 { // night169: longer, brighter beam (GUESSED). The lamp height (~0.7 m) gives the road a grazing N.L (~0.07 at 10 m) =
            // almost no pool, so the beam comes from a virtual source 3 m up / 1 m back aimed at the road 14 m ahead (N.L ~0.25).
            let f = Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero();
            let src = *p + Vec3::Y * 3.0 - f * 1.0;
            let aim = (*p + f * 14.0 - Vec3::Y * 0.6 - src).normalize_or_zero();
            lighting.local_lights[slot] = PointLight { position: src, color: Vec3::new(1.0, 0.95, 0.85) * 1.5, radius: 40.0, intensity: k169 };
            lighting.local_spots[slot] = SpotCone { direction: if aim == Vec3::ZERO { *dir } else { aim }, cos_inner: 14f32.to_radians().cos(), cos_outer: 30f32.to_radians().cos(), start: 10.0 };
            continue;
        }
        lighting.local_lights[slot] = PointLight { position: *p, color: Vec3::new(1.0, 0.95, 0.85), radius: 26.0, intensity: 1.0 };
        lighting.local_spots[slot] = SpotCone { direction: *dir, cos_inner: 22f32.to_radians().cos(), cos_outer: 40f32.to_radians().cos(), start: 6.0 };
    }
    if n169 && let Ok(t) = TAILS169.lock() {
        for p in t.iter() {
            let Some(slot) = free.next() else { break };
            // GUESSED: red 4.5 m omni (quadratic falloff) behind the car = glow on the road / bumper / next car
            lighting.local_lights[slot] = PointLight { position: *p, color: Vec3::new(1.0, 0.06, 0.03) * 0.9, radius: 4.5, intensity: k169 };
            lighting.local_spots[slot] = SpotCone { direction: Vec3::ZERO, cos_inner: 1.0, cos_outer: 1.0, start: 0.0 };
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn head75_schedule() {
        assert!(crate::night38::lit(22.0, 0.0) && !crate::night38::lit(14.0, 0.0));
    }
}
