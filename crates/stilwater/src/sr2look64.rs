// SPDX-License-Identifier: Apache-2.0
//! sr2look64: "Saints Row 2 retail look" for SR2 mode (user: "SR2 doesn't look like SR2, feels like
//! it's missing a filter"). Drives the post chain (HDR bloom + tone mapping / colour grade + exposure)
//! from the retail SR2 PC common.vpp_pc time_of_day.xtbl per time of day.
//! STILWATER_SR2LOOK64=0 = old look.

use std::sync::OnceLock;

/// sr2look64 master switch (default ON once verified).
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2LOOK64").map_or(true, |v| v.trim() != "0"))
}

/// sr2look64: one retail time_of_day.xtbl segment (SR2 PC common.vpp_pc, dumped by job 7280:
/// _engine_scratch/s64/sr2look64/dump/common.vpp_pc__time_of_day.xtbl). Values copied verbatim.
#[derive(Clone, Copy, Debug)]
struct Seg {
    /// <Time> hhmm -> hours
    hour: f32,
    tint: [f32; 3],
    tint_mul: f32,
    sat: f32,
    bright: f32,
    contrast: f32,
    bleach: f32,
    bloom_radius: f32,
    cutoff: f32,
    amp: f32,
}

#[allow(clippy::too_many_arguments)]
const fn seg(hhmm: u32, tint: [f32; 3], tint_mul: f32, sat: f32, bright: f32, contrast: f32, bleach: f32, bloom_radius: f32, cutoff: f32, amp: f32) -> Seg {
    Seg { hour: (hhmm / 100) as f32 + (hhmm % 100) as f32 / 60.0, tint, tint_mul, sat, bright, contrast, bleach, bloom_radius, cutoff, amp }
}

/// Retail SR2 PC time_of_day.xtbl <Tone_Mapping> + <HDR>, sorted by <Time>.
const SEGS: [Seg; 8] = [
    seg(330, [163., 187., 194.], 1.0, 0.65, 1.16, 1.2, 0.42, 15.0, 1.0, 2.5),  // EndNight
    seg(515, [180., 168., 183.], 1.1, 0.45, 1.05, 1.25, 0.5, 25.0, 1.0, 10.0), // Sunrise
    seg(900, [202., 181., 166.], 1.1, 0.5, 1.05, 1.25, 0.45, 20.0, 1.0, 7.7),  // MidMorning
    seg(1200, [202., 175., 149.], 1.1, 0.5, 1.0, 1.3, 0.5, 25.0, 1.0, 8.5),    // Noon
    seg(1700, [185., 155., 134.], 1.1, 0.5, 1.02, 1.25, 0.5, 25.0, 1.0, 9.5),  // Afternoon
    seg(1900, [197., 156., 126.], 1.1, 0.6, 1.05, 1.25, 0.5, 30.0, 1.0, 11.0), // Sunset
    seg(2000, [148., 152., 171.], 1.1, 0.6, 1.1, 1.25, 0.43, 20.0, 1.0, 4.0),  // Dusk
    seg(2130, [163., 187., 194.], 1.0, 0.65, 1.16, 1.2, 0.42, 15.0, 1.0, 3.5), // Night
];

/// Retail segment blend at `hour` (linear between neighbouring segments, wrapping at midnight).
/// GUESSED: retail may hold or blend differently between keys.
fn sample(hour: f32) -> Seg {
    let h = hour.rem_euclid(24.0);
    let n = SEGS.len();
    let mut i = n - 1;
    for (k, s) in SEGS.iter().enumerate() {
        if s.hour <= h {
            i = k;
        }
    }
    let (a, b) = (SEGS[i], SEGS[(i + 1) % n]);
    let span = (b.hour - a.hour).rem_euclid(24.0).max(1e-3);
    let t = ((h - a.hour).rem_euclid(24.0) / span).clamp(0.0, 1.0);
    let m = |x: f32, y: f32| x + (y - x) * t;
    Seg {
        hour: h,
        tint: [m(a.tint[0], b.tint[0]), m(a.tint[1], b.tint[1]), m(a.tint[2], b.tint[2])],
        tint_mul: m(a.tint_mul, b.tint_mul),
        sat: m(a.sat, b.sat),
        bright: m(a.bright, b.bright),
        contrast: m(a.contrast, b.contrast),
        bleach: m(a.bleach, b.bleach),
        bloom_radius: m(a.bloom_radius, b.bloom_radius),
        cutoff: m(a.cutoff, b.cutoff),
        amp: m(a.amp, b.amp),
    }
}

fn env_f(name: &str, d: f32) -> f32 {
    std::env::var(name).ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(d)
}

/// Tunables (read once). All GUESSED (our HDR scene scale differs from retail), tuned by shots.
struct Tune {
    strength: f32,
    exposure: f32,
    amp_scale: f32,
    bloom: f32,
    shoulder: f32,
    vignette: f32,
    literal: bool,
    bleach: bool,
    thresh_scale: f32,
}

fn tune() -> &'static Tune {
    static T: OnceLock<Tune> = OnceLock::new();
    T.get_or_init(|| Tune {
        strength: env_f("STILWATER_SR2LOOK64_STRENGTH", 1.0).clamp(0.0, 2.0),
        exposure: env_f("STILWATER_SR2LOOK64_EXPOSURE", 1.0).clamp(0.1, 8.0),
        amp_scale: env_f("STILWATER_SR2LOOK64_AMP", 0.1).clamp(0.0, 4.0),
        bloom: env_f("STILWATER_SR2LOOK64_BLOOM", 1.0).clamp(0.0, 8.0),
        shoulder: env_f("STILWATER_SR2LOOK64_SHOULDER", 0.75).clamp(0.0, 0.98),
        vignette: env_f("STILWATER_SR2LOOK64_VIGNETTE", 0.0).clamp(0.0, 1.0),
        literal: std::env::var("STILWATER_SR2LOOK64_LITERAL").is_ok_and(|v| v.trim() == "1"),
        thresh_scale: env_f("STILWATER_SR2LOOK64_THRESH", 1.0).clamp(0.05, 4.0),
        bleach: std::env::var("STILWATER_SR2LOOK64_BLEACH").is_ok_and(|v| v.trim() == "1"),
    })
}

/// look69: night weight for LIGHT67 (see look_at). STILWATER_LIGHT69_DAY=1 = literal tint by day too (look67 behaviour).
pub fn night_w69(hour: f32) -> f32 {
    static ALL: OnceLock<bool> = OnceLock::new();
    if *ALL.get_or_init(|| std::env::var("STILWATER_LIGHT69_DAY").is_ok_and(|v| v.trim() == "1")) { return 1.0; }
    let h = hour.rem_euclid(24.0);
    if (5.25..=20.0).contains(&h) { 0.0 }
    else if h > 20.0 && h < 21.5 { (h - 20.0) / 1.5 }
    else if h > 3.5 && h < 5.25 { (5.25 - h) / 1.75 }
    else { 1.0 }
}

/// sr2look64: the retail SR2 look for `hour` (pure; used by the frame hook).
pub fn look_at(hour: f32) -> sr_render::post64_sr2::Sr2Look64 {
    let s = sample(hour);
    let t = tune();
    let k = t.strength;
    let mix = |neutral: f32, v: f32| neutral + (v - neutral) * k;
    let raw = s.tint.map(|v| v / 255.0 * s.tint_mul);
    // Retail multiplies by Tint (darkens ~25 %). Our scene is not exposed like retail's HDR target, so by default
    // keep the tint's hue but normalise its luma to 1 (GUESSED; STILWATER_SR2LOOK64_LITERAL=1 = raw retail values).
    let l = (raw[0] * 0.3 + raw[1] * 0.59 + raw[2] * 0.11).max(1e-3);
    let norm = raw.map(|v| v / l);
    // look69: LIGHT67 (retail Tint as is) only at night: job 8220 day A/B at 14 h - the literal tint made the sunny street
    // 29 % darker (mean luma 72 -> 51, muddy brown), unlike retail SR2 days. Our day scene is not exposed like retail's HDR
    // target (retail day HDR amp 8.5 vs night 2.5), so by day keep the luma-1 tint (GUESSED). night_w: 1 from Night (21:30)
    // to EndNight (03:30), 0 from Sunrise (05:15) to Dusk (20:00), linear between (GUESSED ramps).
    let lit = if t.literal { 1.0 } else if crate::sr2light62::light67() { night_w69(hour) } else { 0.0 };
    let tint = [0, 1, 2].map(|c| norm[c] + (raw[c] - norm[c]) * lit);
    sr_render::post64_sr2::Sr2Look64 {
        tint: tint.map(|v| mix(1.0, v)),
        brightness: mix(0.0, s.bright - 1.0),
        contrast: mix(1.0, s.contrast),
        saturation: mix(1.0, s.sat),
        // Retail: Bleach_Bypass_Strength is only used by tint_desat (HDR off); the HDR path (hdr_tint_desat,
        // which we emulate: bright pass + bloom) has no bleach term (disasm, COORD64 19:35Z). =1 to force it.
        bleach: if t.bleach { mix(0.0, s.bleach) } else { 0.0 },
        exposure: t.exposure,
        threshold: s.cutoff * t.thresh_scale,
        amp: s.amp * t.amp_scale,
        bloom: t.bloom * (s.bloom_radius / 25.0).clamp(0.4, 1.6),
        shoulder: t.shoulder,
        vignette: t.vignette,
    }
}

/// light86e: retail Tint_Color x Tint_Multiplier as is (retail multiplies, no luma normalise) at `hour` - used while an
/// interior cutscene pins the grade (retail TSSP01-01 footage: teal Level_Ambient ceilings come out warm grey-green).
fn tint_literal86(hour: f32) -> [f32; 3] {
    let s = sample(hour);
    let k = tune().strength;
    s.tint.map(|v| 1.0 + (v / 255.0 * s.tint_mul - 1.0) * k)
}

/// sr2look64: call every frame while SR2 is on screen (also when paused, so the menu preview keeps the look).
pub fn frame(renderer: &sr_render::Renderer) {
    if !on() {
        return;
    }
    let hour = renderer.lighting.tod.hour;
    let gh = crate::sr2light60::grade_hour86(hour); // light86e: interior cutscene grade hour pin
    let mut l = look_at(gh);
    if gh != hour && crate::sr2light60::literal86() { l.tint = tint_literal86(gh); } // light86e
    if gh != hour { l.exposure *= crate::sr2light60::exp86(); } // light86e: interior cutscene exposure
    let w90 = crate::sr2_grade90::weight90(); // grade90: indoors (creator / ward / interior) keep the interior grade, not only in cutscenes
    if gh == hour && w90 > 0.0 {
        let h90 = crate::sr2_grade90::hour90();
        let mut li = look_at(h90);
        if crate::sr2light60::literal86() { li.tint = tint_literal86(h90); }
        li.exposure *= crate::sr2_grade90::exp90();
        l = crate::sr2_grade90::mix90(l, li, w90); // grade90: colour only (GRADE90_TONE)
    }
    let l = crate::sr2_grade86::adjust(l, renderer); // grade86: retail cutscene grade + Graphics menu rows
    sr_render::post64_sr2::set(Some(l));
    diag90(renderer, hour, if gh == hour && w90 > 0.0 { -w90 } else { gh }, &l); // grade90: log every change of the effective SR2 grade state
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        log::info!("sr2look64: SR2 retail look ON at hour {hour:.2}: {l:?}");
    }
}

/// grade90: log (with time) every change of what the post pass will actually do with the SR2 look this frame: look set,
/// renderer gates (sr2_filter row, enabled, fx pack), tone rows, hour (whole), grade-hour pin, tint (0.05 steps).
/// Catches a one-frame 'flash' that 1 s screenshots miss. STILWATER_GRADE90_LOG=0 = off.
fn diag90(renderer: &sr_render::Renderer, hour: f32, gh: f32, l: &sr_render::post64_sr2::Sr2Look64) {
    static ON: OnceLock<bool> = OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_GRADE90_LOG").map_or(true, |v| v.trim() != "0")) { return; }
    let s = renderer.post();
    let q = |v: f32| (v * 20.0).round() as i32;
    let key = (sr_render::post64_sr2::current().is_some(), s.sr2_filter, sr_render::post64_sr2::enabled(), s.fx, s.hdr, s.tonemap, s.grade, s.preset,
        hour.floor() as i32, (gh * 10.0).round() as i32, [q(l.tint[0]), q(l.tint[1]), q(l.tint[2]), q(l.saturation), q(l.contrast), q(l.brightness), q(l.exposure)]);
    static LAST: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let k = format!("{key:?}");
    let mut g = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if g.as_deref() != Some(k.as_str()) {
        log::info!("grade90 diag: look {} sr2_filter {} enabled {} fx {} hdr {} tonemap {} grade {} preset {} hour {hour:.2} grade_hour {gh:.2} tint {:.2?} sat {:.2} con {:.2} bri {:.2} exp {:.2}",
            key.0, key.1, key.2, key.3, key.4, key.5, key.6, key.7, l.tint, l.saturation, l.contrast, l.brightness, l.exposure);
        *g = Some(k);
    }
}

#[cfg(test)]
mod tests {
    /// sr2look64: dump retail SR2 look data (time_of_day.xtbl + every member whose name smells of
    /// post-processing) to _engine_scratch/s64/sr2look64/.
    /// cmd: test -p stilwater --bin stilwater sr2look64_dump -- --ignored --nocapture
    #[test]
    #[ignore]
    fn sr2look64_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { eprintln!("sr2look64: no install - SKIPPED"); return };
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s64/sr2look64/dump");
        let _ = std::fs::create_dir_all(&out);
        println!("sr2look64: install {}", inst.dir.display());
        let keys = ["time_of_day", "tod", "bloom", "hdr", "tone", "dof", "depth_of", "glare", "post", "fog", "shaft", "light", "color", "colour", "blur", "lens", "sun", "sky", "fxo", "filter", "effect", "screen", "distort", "vignette", "ambient"];
        let mut list = String::new();
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            list += &format!("== {vn}: {} entries\n", v.entries.len());
            for e in &v.entries {
                let n = e.name.to_ascii_lowercase();
                let ext = e.extension().to_ascii_lowercase();
                let hit = keys.iter().any(|k| n.contains(k));
                if hit || ext == "fxo_pc" || ext == "fxo_kg" {
                    list += &format!("  {} {} {}\n", e.name, e.size, if hit { "HIT" } else { "" });
                }
                let small_text = matches!(ext.as_str(), "xtbl" | "lua" | "txt" | "xml" | "lightset") && e.size < 4_000_000;
                if (hit && small_text) || n == "time_of_day.xtbl" || (ext.starts_with("fxo") && hit) {
                    if let Ok(b) = v.read(e) { let _ = std::fs::write(out.join(format!("{vn}__{}", e.name)), b); }
                }
            }
        }
        let _ = std::fs::write(out.join("_list.txt"), &list);
        println!("sr2look64: list {} bytes -> {}", list.len(), out.display());
    }
}
