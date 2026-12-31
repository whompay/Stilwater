// SPDX-License-Identifier: Apache-2.0
//! grade90: "the color grading literally only happens for like a millisecond, I can see the piss filter is there but it's
//! just briefly & then it disappears" (user, c89_1, NEW GAME -> creator).
//!
//! FOUND (job 11621, grade90 diag log + shots): the SR2 grade never switches off. The warm 'piss filter' (retail Noon
//! Tint 202/175/149, sat 0.5, contrast 1.3) only exists while an INTERIOR cutscene plays: light86e pins the grade hour to
//! 12 for interior Lightsets (tssp-intro2, TSSP01-01). When the intro is skipped / ends, the creator and the ward run on the
//! game clock: 20:00 = retail Dusk tint 148/152/171 (cold blue-white creator), then tss01 set_time_of_day(3) = Night teal.
//! So the warm grade was on screen only for the (often skipped) intro. c88_1 == c89_1 (job 11620): not an s89 regression.
//!
//! FIX (STILWATER_GRADE90, default ON, =0 old): the same interior grade (light86e hour, STILWATER_LIGHT86E_HOUR, 12) is
//! kept in gameplay while the creator is open or the player stands inside an interior (the tss01 prison ward chunks, or an
//! int87 store/bar interior), blended over STILWATER_GRADE90_BLEND s (1.0) on the way in / out. Outdoors = retail TOD grade
//! as before. GUESSED (no retail exe truth): retail interiors show the warm grade at any clock time (user + retail TSSP01-01
//! footage, light86e); exposure x STILWATER_GRADE90_EXP (1.0) in gameplay (the TOD sun/fill stay on, unlike the cutscene).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use glam::{Vec2, Vec3};
use sr_render::post64_sr2::Sr2Look64;

fn env_f(name: &str, d: f32) -> f32 {
    std::env::var(name).ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(d)
}

/// grade90 master switch (DEFAULT ON, =0 old: warm grade only inside interior cutscenes).
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GRADE90").map_or(true, |v| v.trim() != "0"))
}

/// Mission interiors not in the int87 free-roam index (int87::keep drops '*mis*'): the tss01 prison ward (creator spot).
const WARD90: [&str; 2] = ["sr2_intsrmisprison", "sr2_intsrmisprison02"];

type Box90 = (String, Vec2, Vec2, f32, f32);
static WARD: Mutex<Option<Vec<Box90>>> = Mutex::new(None);
static WARD_STARTED: AtomicBool = AtomicBool::new(false);

fn ward_inside(p: Vec3) -> Option<String> {
    if !WARD_STARTED.swap(true, Ordering::Relaxed) {
        let _ = std::thread::Builder::new().name("grade90 ward".into()).spawn(|| {
            let inst = sr_formats::sr2_tables::Sr2Install::find_default();
            let mut v = Vec::new();
            for s in WARD90 {
                if let Some((a, b, y0, y1)) = inst.as_ref().and_then(|i| i.read(&format!("{s}.chunk_pc"))).as_deref().and_then(crate::sr2_int87::bounds) {
                    v.push((s.to_string(), a, b, y0, y1));
                }
            }
            log::info!("grade90: ward interior boxes (engine xz min/max, y range) {:?}", v);
            *WARD.lock().unwrap_or_else(|e| e.into_inner()) = Some(v);
        });
    }
    let g = WARD.lock().unwrap_or_else(|e| e.into_inner());
    g.as_ref()?.iter().find(|(_, a, b, y0, y1)| p.x > a.x && p.x < b.x && p.z > a.y && p.z < b.y && p.y > y0 - 3.0 && p.y < y1 + 3.0).map(|x| x.0.clone())
}

/// (interior weight 0..1, last reason)
static ST: Mutex<(f32, String)> = Mutex::new((0.0, String::new()));

/// app.rs dev_frame, every SR2 frame before sr2look64::frame: is the player indoors? (creator / ward / int87 interior)
pub fn note90(map: &crate::sr2_map::WalkMap, dt: f32) {
    if !on() { return; }
    let p = map.feet55();
    let why = if map.creator.is_some() { Some("creator".to_string()) } else { ward_inside(p).or_else(|| crate::sr2_int87::inside90(p)) };
    let target = if why.is_some() { 1.0 } else { 0.0 };
    let blend = env_f("STILWATER_GRADE90_BLEND", 1.0).max(0.0);
    let mut g = ST.lock().unwrap_or_else(|e| e.into_inner());
    let step = if blend <= 0.0 { 1.0 } else { dt.max(0.0) / blend };
    g.0 = if g.0 < target { (g.0 + step).min(target) } else { (g.0 - step).max(target) };
    let r = why.unwrap_or_default();
    if r != g.1 {
        log::info!("grade90: {} (feet {:.1} {:.1} {:.1}) -> {}", if r.is_empty() { "outdoors".to_string() } else { format!("indoors: {r}") }, p.x, p.y, p.z, if r.is_empty() { "retail TOD grade" } else { "retail interior grade" });
        g.1 = r;
    }
}

/// sr2look64::frame: interior grade weight (0 = outdoor TOD grade, 1 = interior grade).
pub fn weight90() -> f32 {
    if !on() { return 0.0; }
    ST.lock().map(|g| g.0).unwrap_or(0.0)
}

/// grade91: the creator is open (sr2_grade86 white balance for the non-retail Color Grading choices).
pub fn creator91() -> bool {
    on() && ST.lock().map(|g| g.1 == "creator").unwrap_or(false)
}

/// Interior grade hour = light86e's interior cutscene hour (same env, default 12 = retail Noon tone map).
pub fn hour90() -> f32 { env_f("STILWATER_LIGHT86E_HOUR", 12.0).rem_euclid(24.0) }

/// Gameplay interior exposure multiplier (GUESSED, tuned by shots).
pub fn exp90() -> f32 { env_f("STILWATER_GRADE90_EXP", 1.0).clamp(0.1, 8.0) }

/// Blend two SR2 looks (t = 0 -> a, 1 -> b).
pub fn lerp90(a: Sr2Look64, b: Sr2Look64, t: f32) -> Sr2Look64 {
    let t = t.clamp(0.0, 1.0);
    let m = |x: f32, y: f32| x + (y - x) * t;
    Sr2Look64 {
        tint: [m(a.tint[0], b.tint[0]), m(a.tint[1], b.tint[1]), m(a.tint[2], b.tint[2])],
        brightness: m(a.brightness, b.brightness),
        contrast: m(a.contrast, b.contrast),
        saturation: m(a.saturation, b.saturation),
        bleach: m(a.bleach, b.bleach),
        exposure: m(a.exposure, b.exposure),
        threshold: m(a.threshold, b.threshold),
        amp: m(a.amp, b.amp),
        bloom: m(a.bloom, b.bloom),
        shoulder: m(a.shoulder, b.shoulder),
        vignette: m(a.vignette, b.vignette),
    }
}

/// GRADE90_TONE (default ON, =0 = the whole interior look incl. exposure/brightness, job 11622): indoors take only the
/// COLOUR of the interior grade (tint, saturation, bleach) and keep the clock grade's tone terms (brightness lift,
/// contrast, exposure, bright pass, bloom, vignette). Job 11623 (LOAD GAME at 03:00): the whole Noon look dropped the
/// night brightness lift 0.16 -> 0 and Sloppy Seconds RL went from mean RGB 42/53/53 to 21/21/16 (near black).
/// GUESSED: the warm 'piss' cast is the retail Tint/Saturation; how bright a night interior is stays with the clock grade.
pub fn tone90() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GRADE90_TONE").map_or(true, |v| v.trim() != "0"))
}

/// Indoors mix (sr2look64::frame): clock look `a` -> interior look `b` by weight `t` (colour only unless GRADE90_TONE=0).
pub fn mix90(a: Sr2Look64, mut b: Sr2Look64, t: f32) -> Sr2Look64 {
    if tone90() {
        b.brightness = a.brightness;
        b.contrast = a.contrast;
        b.threshold = a.threshold;
        b.amp = a.amp;
        b.bloom = a.bloom;
        b.shoulder = a.shoulder;
        b.vignette = a.vignette;
        b.exposure = a.exposure * exp90();
    }
    lerp90(a, b, t)
}
