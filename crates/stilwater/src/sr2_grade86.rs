// SPDX-License-Identifier: Apache-2.0
//! grade86: SR2 colour grading / filters (user s86: "the color grading/filters don't work on SR2").
//!
//! Root causes found (session 86):
//!  1. SR2 mode never applied the Graphics menu: app.rs ran apply_menu_options + apply_gfx53 in SR2 only when
//!     STILWATER_GFXMENU64 (default false) -> Color Grading / Bloom / Tonemapping / Exposure / Brightness / Gamma rows
//!     changed nothing in SR2 (SR1 applies them every frame). Fixed by a 1-line // grade86 hook in app.rs.
//!  2. Even when applied, sr2look64's retail SR2 filter (post64_sr2) REPLACED the look53 tonemap/grade/bloom, so the
//!     rows still did nothing. [`adjust`] maps the menu rows onto the retail SR2 filter (GUESSED mapping, see there).
//!  3. Retail SR2 cutscenes carry their own grade per slate / shot in `<NAME>-Lightset.xtbl` Ambient_Grid
//!     (Tint_Color, Saturation, Contrast, Brightness, Bloom{Cutoff,Radius,Amp}; 45 of 114 lightsets) - never used.
//!     [`cs_note`] (hook in sr2light60::cutscene_frame) + [`adjust`] apply them while that shot plays.
//! STILWATER_GRADE86=0 = old (menu rows dead in SR2, no cutscene grades). STILWATER_GRADE86_MENU=0 / _CS=0 = each part off.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use sr_render::post64_sr2::Sr2Look64;

fn env_on(name: &str) -> bool {
    std::env::var(name).map_or(true, |v| v.trim() != "0")
}

/// grade86 master switch (DEFAULT ON, =0 old).
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| env_on("STILWATER_GRADE86"))
}

fn menu_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| on() && env_on("STILWATER_GRADE86_MENU"))
}

fn cs_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| on() && env_on("STILWATER_GRADE86_CS"))
}

/// grade86: app.rs - apply the Graphics menu in SR2 mode every frame (like SR1) even without GFXMENU64.
pub fn sr2_menu_live() -> bool {
    on()
}

/// grade86: base post settings under the old Graphics rows (options.rs post_settings, GFXMENU64 off). SR2 used the SR1
/// look's pack extras (Stilwater preset: vibrance +0.2 re-saturates the retail SR2 desaturation, contrast 1.05, warm 0.04,
/// vignette, god rays, sharpen) because nothing else set them. Now SR2 = its own look preset (`sr2_look`, gfx_sr2_preset,
/// default 8 'SR2 Retail' = no extras); SR1 keeps the base it started with (so visiting SR2 never changes SR1).
pub fn menu_base(sr2: bool, base: sr_render::PostSettings, sr2_look: impl Fn(sr_render::PostSettings) -> sr_render::PostSettings) -> sr_render::PostSettings {
    if !menu_on() { return base; }
    static SR1: Mutex<Option<sr_render::PostSettings>> = Mutex::new(None);
    let mut g = SR1.lock().unwrap_or_else(|e| e.into_inner());
    let sr1 = *g.get_or_insert(base);
    if sr2 { sr2_look(sr1) } else { sr1 }
}

// ---------------------------------------------------------------------------------------------
// Retail cutscene grades (<NAME>-Lightset.xtbl LightSet / Ambient_Grids / Ambient_Grid)
// ---------------------------------------------------------------------------------------------

/// One Ambient_Grid with at least one tone field.
#[derive(Debug, Clone, Default)]
struct Grid86 {
    slate: String,
    /// Cutscene_Shot_Start..=End, 1-based (VERIFIED: SS03-02 max 28 = 28 shots, TSSE04-01 45/45, TSSE04-03 36/36).
    shots: Option<(u32, u32)>,
    tint: Option<[f32; 3]>,
    sat: Option<f32>,
    contrast: Option<f32>,
    bright: Option<f32>,
    /// Bloom Cutoff / Radius / Amp
    bloom: Option<(f32, f32, f32)>,
}

#[derive(Debug, Clone, Default)]
struct Set86 {
    name: String,
    start: u32,
    end: u32,
    grids: Vec<Grid86>,
}

fn v3(s: &str) -> Option<[f32; 3]> {
    let v: Vec<f32> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    (v.len() >= 3 && v[..3].iter().all(|x| x.is_finite())).then(|| [v[0], v[1], v[2]])
}

fn parse86(xml: &[u8]) -> Vec<Set86> {
    let Ok(root) = sr_formats::sr2_tables::parse_xml(xml) else { return Vec::new() };
    let mut out = Vec::new();
    root.walk(&mut |e, _| {
        if !e.name.eq_ignore_ascii_case("LightSet") { return; }
        let mut s = Set86 { name: e.get("Name").unwrap_or("").trim().to_string(), start: e.i32("StartTime").unwrap_or(0).max(0) as u32, end: e.i32("EndTime").unwrap_or(2359).max(0) as u32, grids: Vec::new() };
        if let Some(gg) = e.child("Ambient_Grids") {
            for g in gg.children_named("Ambient_Grid") {
                // GUESSED: 0.0 Contrast / Brightness = unset (flat grey / black screen is implausible; RO03-02 has both 0 with
                // a 0.1 main light); Saturation 0.0 is kept (black & white is a plausible cutscene look, BR01-02 tattoo room).
                let d = Grid86 {
                    slate: g.get("Slate_Name").unwrap_or("").trim().to_ascii_lowercase(),
                    shots: match (g.i32("Cutscene_Shot_Start"), g.i32("Cutscene_Shot_End")) {
                        (None, None) => None,
                        (a, b) => Some((a.unwrap_or(1).max(0) as u32, b.unwrap_or(9999).max(0) as u32)),
                    },
                    tint: g.get("Tint_Color").and_then(v3),
                    sat: g.f32("Saturation").filter(|v| v.is_finite()),
                    contrast: g.f32("Contrast").filter(|v| v.is_finite() && *v > 0.0),
                    bright: g.f32("Brightness").filter(|v| v.is_finite() && *v > 0.0),
                    bloom: g.child("Bloom").map(|b| (b.f32("Cutoff").unwrap_or(1.0), b.f32("Radius").unwrap_or(25.0), b.f32("Amp").unwrap_or(1.0))),
                };
                if d.tint.is_some() || d.sat.is_some() || d.contrast.is_some() || d.bright.is_some() || d.bloom.is_some() {
                    s.grids.push(d);
                }
            }
        }
        out.push(s);
    });
    out
}

type Cache = Mutex<HashMap<String, Option<Arc<Vec<Set86>>>>>;
fn cache() -> &'static Cache {
    static C: OnceLock<Cache> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The cutscene's grade table (loaded once on a thread; None while loading / no lightset).
fn sets(name: &str) -> Option<Arc<Vec<Set86>>> {
    let key = name.to_ascii_lowercase();
    let mut c = cache().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = c.get(&key) { return v.clone(); }
    c.insert(key.clone(), None);
    std::thread::spawn(move || {
        let inst = sr_formats::sr2_tables::Sr2Install::find_default();
        let s = inst.as_ref().and_then(|i| i.read(&format!("{key}-Lightset.xtbl"))).map(|x| parse86(&x)).unwrap_or_default();
        let n: usize = s.iter().map(|x| x.grids.len()).sum();
        log::info!("grade86: {key}: {} light sets, {n} retail grade grids {:?}", s.len(), s.iter().map(|x| (x.name.as_str(), x.start, x.end, x.grids.iter().map(|g| (g.slate.as_str(), g.shots, g.tint, g.sat, g.contrast, g.bright, g.bloom)).collect::<Vec<_>>())).collect::<Vec<_>>());
        cache().lock().unwrap_or_else(|e| e.into_inner()).insert(key, Some(Arc::new(s)));
    });
    None
}

/// (cutscene name, 0-based shot, shot slate lower-case, when)
static CS: Mutex<Option<(String, usize, String, Instant)>> = Mutex::new(None);

/// grade86: sr2light60::cutscene_frame hook - this frame plays `name` shot `shot` (0-based) on `slate`.
pub fn cs_note(name: &str, shot: usize, slate: &str) {
    if !cs_on() { return; }
    let _ = sets(name);
    if let Ok(mut g) = CS.lock() { *g = Some((name.to_ascii_lowercase(), shot, slate.to_ascii_lowercase(), Instant::now())); }
}

/// Same rule as light83 pick83: range holding `t`, else the latest start <= t, else 0.
fn pick(sets: &[Set86], t: u32) -> usize {
    sets.iter().position(|s| s.start <= t && t <= s.end)
        .or_else(|| sets.iter().enumerate().filter(|(_, s)| s.start <= t).max_by_key(|(_, s)| s.start).map(|x| x.0))
        .unwrap_or(0)
}

/// The retail grade grid for the cutscene shot playing now (None = TOD look).
fn cs_grid(hour: f32) -> Option<(String, usize, Grid86)> {
    let (name, shot, slate, t) = CS.lock().ok()?.clone()?;
    if t.elapsed().as_secs_f32() > 0.5 { return None; }
    let all = sets(&name)?;
    if all.is_empty() { return None; }
    let set = &all[pick(&all, crate::sr2light60::hhmm83(hour))];
    let n = shot as u32 + 1;
    let mine = |g: &&Grid86| g.slate == slate || slate.is_empty();
    let g = set.grids.iter().filter(mine).find(|g| g.shots.is_some_and(|(a, b)| a <= n && n <= b))
        .or_else(|| set.grids.iter().filter(mine).find(|g| g.shots.is_none()))?;
    Some((name, shot, g.clone()))
}

/// Apply a retail cutscene grid on top of the TOD look (same xtbl -> constant mapping as sr2look64, GUESSED there):
/// Brightness -> output scale (GUESSED, see below), Tint hue with luma normalised to 1 (sr2look64 day rule), Bloom Amp * sr2look64 AMP
/// scale (0.1), Radius / 25 -> bloom gain (clamp 0.4..1.6), Cutoff -> threshold. Bleach ignored (retail HDR path has none).
fn apply_grid(mut l: Sr2Look64, g: &Grid86) -> Sr2Look64 {
    if let Some(t) = g.tint {
        let lum = (t[0] * 0.3 + t[1] * 0.59 + t[2] * 0.11).max(1e-3);
        l.tint = t.map(|v| v / lum);
    }
    if let Some(s) = g.sat { l.saturation = s; }
    if let Some(c) = g.contrast { l.contrast = c; }
    // Brightness: job 10763 RO05-02 shots 4-6 (Brightness 0.6, Contrast 1.8) went near black with sr2look64's additive (B - 1)
    // mapping -> cutscene grids scale the output instead (GUESSED; STILWATER_GRADE86_BADD=1 = additive like the TOD path).
    if let Some(b) = g.bright {
        if std::env::var("STILWATER_GRADE86_BADD").is_ok_and(|v| v.trim() == "1") { l.brightness = b - 1.0; } else { l.brightness = 0.0; l.tint = l.tint.map(|t| t * b); }
    }
    if let Some((cut, rad, amp)) = g.bloom {
        let amp_scale = std::env::var("STILWATER_SR2LOOK64_AMP").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.1);
        let k = std::env::var("STILWATER_SR2LOOK64_BLOOM").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(1.0);
        l.threshold = cut.max(0.05);
        l.amp = amp * amp_scale;
        l.bloom = k * (rad / 25.0).clamp(0.4, 1.6);
    }
    l
}

// ---------------------------------------------------------------------------------------------
// Graphics menu rows -> retail SR2 filter
// ---------------------------------------------------------------------------------------------

// ---------------------------------------------------------------------------------------------
// grade91: the 'piss filter' as a Graphics menu choice (user s91: "what triggers the fkn piss filter? ... the color grading
// pretty much does nothing now ... that's supposed to be an option in the settings").
// The warm cast IS the retail SR2 grade: time_of_day.xtbl Tint_Color (Noon 202/175/149 x1.1, warm by day) + Saturation 0.5
// (sr2look64), the same Noon tint kept indoors at any hour (grade90 + light86e) and the cutscene Lightset tints (grade86).
// Before grade91 every Color Grading choice kept that tint (Vivid/Cinematic/Muted only changed sat/contrast on top of it).
// GRADE91 (default ON, STILWATER_GRADE91=0 = old): 0 Retail = the retail 2008 look unchanged (warm filter); every other
// choice makes the tint hue-neutral (keeps its luma, so night darkening / cutscene brightness stay) and sets its own
// saturation / contrast / vignette. Index 4 ('SR2 Style' in SR1) shows as 'Neutral' in SR2. Our own presets = GUESSED looks.
// ---------------------------------------------------------------------------------------------

/// grade91 master switch (DEFAULT ON, =0 = s90 behaviour).
pub fn grade91_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| on() && env_on("STILWATER_GRADE91"))
}

/// grade91 QA: STILWATER_GRADE91_QA=N forces Color Grading choice N in SR2 (harness A/B without editing options.txt).
fn grade_qa91(g: u8) -> u8 {
    static QA: OnceLock<Option<u8>> = OnceLock::new();
    QA.get_or_init(|| std::env::var("STILWATER_GRADE91_QA").ok().and_then(|v| v.trim().parse::<u8>().ok()).map(|v| v.min(4))).unwrap_or(g)
}

/// SR2 labels of the Color Grading row (same saved index as sr_render::post53::GRADE_NAMES).
pub const SR2_GRADE_NAMES91: [&str; 5] = ["Retail", "Vivid", "Cinematic", "Muted", "Neutral"];

const SR2_GRADE_HELP91: [&str; 5] = [
    "Retail SR2 (2008) look: warm yellow-sepia filter by day and indoors, desaturated.",
    "No warm filter: rich, punchy colours with more contrast.",
    "No warm filter: cool teal film look, deeper contrast, vignette.",
    "No warm filter: soft, low-saturation grey look.",
    "No warm filter: natural colours, retail brightness and contrast.",
];

static SR2_SEEN91: Mutex<Option<Instant>> = Mutex::new(None);

/// grade91: SR2 look rendered within the last 2 s (pause menu over SR2) -> the Color Grading row shows the SR2 meanings.
pub fn sr2_shown91() -> bool {
    grade91_on() && SR2_SEEN91.lock().ok().and_then(|g| *g).is_some_and(|t| t.elapsed().as_secs_f32() < 2.0)
}

/// grade91: options.rs gfx_value - SR2 label for choice `g` (None = not in SR2 / switch off -> old names).
pub fn label91(g: u8) -> Option<&'static str> {
    sr2_shown91().then(|| SR2_GRADE_NAMES91[(g as usize).min(4)])
}

/// grade91: options.rs help line for the Color Grading row (None = old text).
pub fn help91(g: u8) -> Option<&'static str> {
    sr2_shown91().then(|| SR2_GRADE_HELP91[(g as usize).min(4)])
}

/// grade91: apply Color Grading choice `g` to the finished retail SR2 look (TOD + interior + cutscene grade).
fn grade91(mut l: Sr2Look64, g: u8, wb: [f32; 3]) -> Sr2Look64 {
    if g == 0 { return l; } // Retail: the 2008 warm filter as is
    let lum = (l.tint[0] * 0.3 + l.tint[1] * 0.59 + l.tint[2] * 0.11).max(1e-3);
    l.tint = [lum; 3]; // hue-neutral, same brightness
    match g {
        1 => { l.saturation = 1.35; l.contrast = 1.0 + (l.contrast - 1.0) * 0.8 + 0.05; l.vignette = l.vignette.max(0.12); } // Vivid (11760: 1.2 too close to Neutral)
        2 => { l.tint = [lum * 0.94, lum * 1.0, lum * 1.07]; l.saturation = 0.8; l.contrast *= 1.08; l.vignette = l.vignette.max(0.3); } // Cinematic (cool)
        3 => { l.saturation = 0.35; l.contrast = 1.0 + (l.contrast - 1.0) * 0.5; l.brightness += 0.02; l.vignette = l.vignette.max(0.1); } // Muted
        _ => { l.saturation = 1.0; } // Neutral
    }
    l.bleach = 0.0;
    let ks = l.saturation.clamp(0.0, 1.0); // 11761: Muted creator went red (167/121/108): desaturated image needs less WB
    l.tint = [0, 1, 2].map(|c| l.tint[c] * (1.0 + (wb[c] - 1.0) * ks));
    l
}

/// grade91: white balance for the non-retail choices while the creator is open. Job 11760 (LOOKED cmpA.jpg): with the warm
/// filter off the creator room is cyan (mean RGB 95/141/151) - it is lit by the clock's TOD sun / fill / ambient (20:00 Dusk,
/// blue Tod_Back fill), which the retail warm grade hid. Gain = luma / colour of (sun + fill + ambient), clamped 0.7..1.45,
/// strength STILWATER_GRADE91_WB (1.0, 0 = off). The tss01 ward / int87 interiors are lit by their own lights (Neutral ward
/// 110/111/97 already near grey) -> no white balance there. GUESSED correction, not retail.
fn wb91(renderer: &sr_render::Renderer) -> [f32; 3] {
    static K: OnceLock<f32> = OnceLock::new();
    let k = *K.get_or_init(|| std::env::var("STILWATER_GRADE91_WB").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(1.0).clamp(0.0, 2.0));
    if k <= 0.0 || !crate::sr2_grade90::creator91() { return [1.0; 3]; }
    let t = &renderer.lighting.tod;
    let c = t.light + t.fill + t.ambient;
    let c = [c.x.max(1e-3), c.y.max(1e-3), c.z.max(1e-3)];
    let lum = c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11;
    let g = c.map(|v| 1.0 + ((lum / v).clamp(0.7, 1.45) - 1.0) * k);
    static LOG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !LOG.swap(true, std::sync::atomic::Ordering::Relaxed) { log::info!("grade91: creator white balance light {:?} fill {:?} ambient {:?} -> gain {g:.3?}", t.light, t.fill, t.ambient); }
    g
}

/// Map the (old gfx53) Graphics rows onto the retail SR2 filter. Defaults (Filmic, exposure 1.0, bloom Medium, grade
/// Retail) give exactly the sr2look64 look. All GUESSED (our own options, no retail truth):
///  - Exposure: x row value (0.5 .. 2.0).
///  - Bloom: Off = no bloom, else x strength / 0.5 (Low 0.5x, Medium 1x, High 1.6x).
///  - Tonemapping: Off / Retail = hard clip (retail SR2 composite clips), Filmic = sr2look64 soft shoulder 0.75,
///    ACES = shoulder 0.6, AgX = 0.5 (softer highlights).
///  - Color Grading: Retail / SR2 Style = the retail SR2 time-of-day grade; Vivid / Cinematic / Muted change saturation /
///    contrast / tint / vignette on top of it (same intent as look53's grade presets).
///  - HDR Lighting row: ignored in SR2 (DEFAULT is Off; disabling the retail filter there would change the default look).
fn menu(mut l: Sr2Look64, s: &sr_render::PostSettings, wb: [f32; 3]) -> Sr2Look64 { // grade91: wb
    l.exposure *= s.exposure.clamp(0.1, 8.0);
    if !s.bloom || s.bloom_strength <= 0.0 { l.bloom = 0.0; } else { l.bloom *= (s.bloom_strength / 0.5).clamp(0.0, 4.0); }
    l.shoulder = match s.tonemap { 0 | 1 => 0.0, 2 => l.shoulder, 3 => 0.6, _ => 0.5 };
    if grade91_on() { return grade91(l, grade_qa91(s.grade), wb); } // grade91: Color Grading row controls the warm retail cast
    match s.grade {
        1 => { l.saturation = (l.saturation * 1.6).min(1.2); l.contrast = 1.0 + (l.contrast - 1.0) * 0.9; l.vignette = l.vignette.max(0.12); } // Vivid
        2 => { l.saturation *= 0.92; l.contrast *= 1.06; l.tint = [l.tint[0] * 1.03, l.tint[1], l.tint[2] * 0.96]; l.vignette = l.vignette.max(0.28); } // Cinematic
        3 => { l.saturation *= 0.7; l.contrast = 1.0 + (l.contrast - 1.0) * 0.7; l.brightness += 0.02; l.vignette = l.vignette.max(0.10); } // Muted
        _ => {} // Retail / SR2 Style
    }
    l
}

/// grade86: final SR2 look for this frame (sr2look64::frame hook): retail TOD look -> retail cutscene grade -> menu rows.
pub fn adjust(l: Sr2Look64, renderer: &sr_render::Renderer) -> Sr2Look64 {
    if !on() { return l; }
    if let Ok(mut g) = SR2_SEEN91.lock() { *g = Some(Instant::now()); } // grade91
    let hour = renderer.lighting.tod.hour;
    let mut out = l;
    let mut tag = String::from("tod");
    if cs_on() && let Some((name, shot, g)) = cs_grid(hour) {
        out = apply_grid(out, &g);
        tag = format!("{name} shot {} slate {} grid {:?}", shot + 1, g.slate, g.shots);
    }
    let s = renderer.post();
    let menu_used = menu_on() && !crate::options::gfxmenu64_on();
    if menu_used { out = menu(out, &s, wb91(renderer)); } // grade91: wb
    static LAST: Mutex<Option<(String, u8, u8, u32, bool, u32)>> = Mutex::new(None);
    let key = (tag.clone(), s.grade, s.tonemap, (s.exposure * 100.0) as u32, s.bloom, (s.bloom_strength * 100.0) as u32);
    if let Ok(mut g) = LAST.lock() && g.as_ref() != Some(&key) {
        log::info!("grade86: {tag} | menu {} (grade {} tonemap {} exposure {:.2} bloom {} {:.2}) hour {hour:.2} -> {out:?}", if menu_used { "on" } else { "off" }, s.grade, s.tonemap, s.exposure, s.bloom, s.bloom_strength);
        *g = Some(key);
    }
    out
}

#[cfg(test)]
mod tests {
    /// grade86: parse every retail cutscene Lightset with tone fields (offline).
    /// cmd: test -p stilwater --bin stilwater grade86_probe -- --ignored --nocapture
    #[test]
    #[ignore]
    fn grade86_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { eprintln!("grade86: no install - SKIPPED"); return };
        let mut n = 0;
        for name in ["TSSP01-02", "TSSP02-01", "TSSE-Intro", "RO05-02", "SS03-02", "BR01-02", "TSSP-Intro-Anna-A"] {
            let s = inst.read(&format!("{name}-Lightset.xtbl")).map(|x| super::parse86(&x)).unwrap_or_default();
            for set in &s {
                eprintln!("grade86 {name} set {} {}..{}: {} grids", set.name, set.start, set.end, set.grids.len());
                for g in &set.grids { eprintln!("   {g:?}"); n += 1; }
            }
        }
        eprintln!("grade86 probe: {n} grids");
    }
}
