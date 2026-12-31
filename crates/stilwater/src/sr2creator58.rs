// SPDX-License-Identifier: Apache-2.0
//! sr2creator58: the SR2 player creation SCENE like retail: NEW GAME > SAINTS ROW 2 -> creator with the player
//! standing in the prison hospital ward (tss01_$local_player_start), retail creator light set (CLIGHT57) + the ward
//! lights, store camera framing per menu focus (retail pcr01.lua: store_set_camera_pos("body"|"head"|"eyes")),
//! idle + turn -> confirm -> mission tss01 starts (its tss01_start plays TSSP01-01 = doctor scene, retail order:
//! intro -> player creation -> TSSP01-01; pcr01_exit_final fades out when pcr_about_to_do_intro_sequence()).
//! Switch STILWATER_SR2PCR58 (shared with sr2pcr58, =0 = old street creator).
//! Env: STILWATER_SR2PCR58_INTRO=<cutscene> before the creator (default none; tssp-intro2 = retail in-engine intro,
//! its camera does not play yet), STILWATER_SR2PCR58_POS="x y z yaw" (game coords, yaw deg), _YAW=<deg> facing,
//! _FOCUS=body|head|eyes (QA override), _MISSION=0 no tss01 after confirm.

use glam::Vec3;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

pub(crate) fn on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(on_raw146); } on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn on_raw146() -> bool { std::env::var("STILWATER_SR2PCR58").map_or(true, |v| v.trim() != "0") }

fn env_f32(k: &str) -> Option<f32> { std::env::var(k).ok().and_then(|v| v.trim().parse().ok()) }

/// Retail tss01.cts navpoint tss01_$local_player_start (game coords) $Pos <1638.138062 32.043869 -1070.280884>
/// $Orient [-0.466272] (VERIFIED file). The retail creator spot itself is set by the exe (player_creation_open_do):
/// GUESSED = the tss01 start nav in the ward (the player is in the prison hospital when TSSP01-01 starts).
const WARD_START: [f32; 3] = [1638.138_1, 32.043_87, -1070.280_9];
/// Facing for the creator (rad, 0 = engine -Z). GUESSED, picked from shots so the ward beds are behind the player.
const WARD_FACING_DEG: f32 = 60.0; // 6802 shots: 60 = aisle with the ward beds behind (e 150 curtains, f -27 bed in the way, h -120 equipment)

/// Ward spot in ENGINE space (x flipped) + facing (rad).
pub(crate) fn ward_spot() -> (Vec3, f32) {
    if let Some(f) = std::env::var("STILWATER_SR2PCR58_POS").ok().map(|v| v.split_whitespace().filter_map(|x| x.parse::<f32>().ok()).collect::<Vec<_>>()) && f.len() >= 3 {
        return (Vec3::new(-f[0], f[1], f[2]), f.get(3).copied().unwrap_or(WARD_FACING_DEG).to_radians());
    }
    let yaw = env_f32("STILWATER_SR2PCR58_YAW").unwrap_or(WARD_FACING_DEG);
    (Vec3::new(-WARD_START[0], WARD_START[1], WARD_START[2]), yaw.to_radians())
}

/// Cutscene before the creator (none by default, see module doc).
pub(crate) fn intro() -> Option<String> {
    let v = std::env::var("STILWATER_SR2PCR58_INTRO").unwrap_or_default();
    let v = v.trim();
    if v.is_empty() && crate::sr2_cutscene::intro86_on() { return Some("tssp-intro2".to_owned()); } // intro86e: retail intro before the creator (default ON)
    (!v.is_empty() && v != "0").then(|| v.to_owned())
}

/// New-game creator flow active (creator opened in the ward -> start tss01 on confirm).
static FLOW: AtomicBool = AtomicBool::new(false);
pub(crate) fn set_flow(b: bool) { FLOW.store(b, Ordering::Relaxed); }
pub(crate) fn flow() -> bool { FLOW.load(Ordering::Relaxed) }
/// Creator closed: the mission to start (tss01) if the new-game flow was active.
pub(crate) fn take_flow_mission() -> Option<&'static str> {
    let was = FLOW.swap(false, Ordering::Relaxed);
    (was && std::env::var("STILWATER_SR2PCR58_MISSION").map_or(true, |v| v.trim() != "0")).then_some("tss01")
}

/// Store camera framing per retail focus (pcr01.lua store_set_camera_pos "body"/"head"/"eyes"; the exe values are
/// not readable here -> GUESSED from retail screenshots: full body at the right of the menu, head close-up, eyes
/// closer). (distance m, look height m, sideways shift m (target moves to screen-left = player on the right), fov deg)
fn framing(focus: &str) -> (f32, f32, f32, f32) {
    match focus {
        "head" | "face" | "hair" => (1.05, 1.62, 0.16, 45.0),
        "eyes" => (0.62, 1.66, 0.09, 45.0),
        _ => (3.1, 0.95, 0.6, 50.0),
    }
}

/// Smoothed camera state (distance, height, side, fov) - retail store camera glides between positions.
static CAM: Mutex<Option<[f32; 4]>> = Mutex::new(None);
pub(crate) fn reset_camera() { *CAM.lock().unwrap_or_else(|e| e.into_inner()) = None; ZOOM63.store(1.0f32.to_bits(), Ordering::Relaxed); }
/// mouse63: wheel zoom factor on the creator camera distance (1 = retail framing), 0.55..1.6
static ZOOM63: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);
pub(crate) fn zoom63(steps: f32) {
    let z = f32::from_bits(ZOOM63.load(Ordering::Relaxed));
    ZOOM63.store((z * 0.9f32.powf(steps)).clamp(0.55, 1.6).to_bits(), Ordering::Relaxed);
}

/// Creator camera: in front of the player, looking at the focus point. Returns (pos, target, fov).
pub(crate) fn camera(feet: Vec3, facing: f32, focus: &str, dt: f32) -> (Vec3, Vec3, f32) {
    let focus = std::env::var("STILWATER_SR2PCR58_FOCUS").ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| focus.to_owned());
    let (d, h, s, f) = framing(focus.trim());
    let want = [d, h, s, f];
    let mut g = CAM.lock().unwrap_or_else(|e| e.into_inner());
    let cur = g.get_or_insert(want);
    let k = 1.0 - (-6.0 * dt.clamp(0.0, 0.25)).exp();
    for i in 0..4 { cur[i] += (want[i] - cur[i]) * k; }
    let [d, h, s, f] = *cur;
    let d = d * f32::from_bits(ZOOM63.load(Ordering::Relaxed)); // mouse63
    let fwd = Vec3::new(-facing.sin(), 0., -facing.cos());
    let view = -fwd; // camera looks back at the player
    let right = view.cross(Vec3::Y).normalize_or_zero();
    let target = feet + Vec3::Y * h - right * s;
    // camera slightly above the look point for the body shot (retail looks a little down), level for the face
    let pos = feet + fwd * d + Vec3::Y * (h + if d > 1.5 { 0.25 } else { 0.03 }) - right * s;
    (pos, target, f)
}

/// Ward light set: TSSP01-01-Lightset level lights at slate_prison_hospital (game 1632.178 32.033 -1066.601, VERIFIED
/// chunk slate; GUESSED stand-in for the retail interior lighting, like sr2mission57 WARDLIGHT57). Loaded on a thread.
static WARD_LIGHTS: Mutex<Option<Vec<sr_render::PointLight>>> = Mutex::new(None);
static WARD_LOADING: AtomicBool = AtomicBool::new(false);

fn load_ward_lights() {
    if WARD_LOADING.swap(true, Ordering::Relaxed) { return; }
    std::thread::spawn(|| {
        let mut out = Vec::new();
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default()
            && let Some(d) = inst.read("TSSP01-01-Lightset.xtbl") {
            let slate = Vec3::new(1632.178, 32.033, -1066.601);
            for l in crate::sr2_cutscene::parse_lightset(&d).into_iter().filter(|l| l.level) {
                let p = slate + l.pos;
                out.push(sr_render::PointLight { position: Vec3::new(-p.x, p.y, p.z), color: l.color, radius: l.atten.1.max(0.5), intensity: l.mult });
            }
        }
        log::info!("sr2creator58: ward light set {} level lights (TSSP01-01-Lightset)", out.len());
        *WARD_LIGHTS.lock().unwrap_or_else(|e| e.into_inner()) = Some(out);
    });
}

/// Per creator frame (flow active): retail creator character lights + ward level lights in the free slots.
pub(crate) fn lights(renderer: &mut sr_render::Renderer, feet: Vec3, facing: f32) {
    crate::sr2fix57::creator_light_frame(renderer, feet, facing);
    // retail creator lights are LightCharacter=1 LightLevel=0 (character only); ours light the floor too (pink hot spot
    // at the feet, 6802) -> shorter radius + more intensity keeps the body level and the floor dim (GUESSED tuning)
    let rk = env_f32("STILWATER_SR2PCR58_LRK").unwrap_or(0.65);
    let ik = env_f32("STILWATER_SR2PCR58_LIK").unwrap_or(1.8);
    if crate::sr2fix57::on("STILWATER_CLIGHT57") { for l in renderer.lighting.local_lights.iter_mut().take(crate::sr2fix57::SR2_CREATOR_LIGHTS.len()) { l.radius *= rk; l.intensity *= ik; } }
    if !std::env::var("STILWATER_SR2PCR58_WARD").is_ok_and(|v| v.trim() == "0") { // sr2light60: block instead of early returns
    load_ward_lights();
    let g = WARD_LIGHTS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(w) = g.as_ref() {
    let used = renderer.lighting.local_lights.iter().filter(|l| l.intensity > 0.0).count();
    for (o, l) in renderer.lighting.local_lights.iter_mut().skip(used).zip(w.iter()) { *o = *l; }
    }
    }
    if crate::sr2light60::on() { crate::sr2light60::creator_frame(renderer); } // sr2light60: character-only creator lights (no floor pool)
    // coord62b CSPOT62 (default ON, =0 old): the creator owns the whole light array -> no spot cones left over from
    // night38 street lamps / light62 prison spots on the creator slots (would aim the character lights away).
    if std::env::var("STILWATER_CSPOT62").map_or(true, |v| v.trim() != "0") { renderer.lighting.local_spots = [sr_render::SpotCone::default(); sr_render::PointLight::MAX]; }
    diag62(renderer);
}

#[cfg(test)]
mod tests {
    #[test]
    fn sr2creator58_framing() {
        let (p, t, f) = super::camera(glam::Vec3::ZERO, 0.0, "body", 1.0);
        assert!(p.z < -2.0 && t.y > 0.5 && f > 40.0, "{p:?} {t:?}");
        super::reset_camera();
        let (p, _, _) = super::camera(glam::Vec3::ZERO, 0.0, "head", 1.0);
        assert!(p.z > -1.5 && p.y > 1.5, "{p:?}");
    }
}

/// coord62b: creator light diagnostics every ~2 s (user: 'character completely dark in the creator', not reproduced in QA).
fn diag62(r: &sr_render::Renderer) {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let mut g = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_some_and(|t| t.elapsed().as_secs_f32() < 2.0) { return; }
    *g = Some(std::time::Instant::now());
    let l = &r.lighting;
    let slots: Vec<String> = (0..8).map(|i| { let x = l.local_lights[i]; let s = l.local_spots[i]; let t = l.light_tags60[i];
        format!("#{i} p({:.1} {:.1} {:.1}) r{:.2} i{:.2} c({:.2} {:.2} {:.2}) spot({:.2} {:.2} {:.2} co{:.2} ci{:.2}) tag g{} st{:.2} d{:.4}", x.position.x, x.position.y, x.position.z, x.radius, x.intensity, x.color.x, x.color.y, x.color.z, s.direction.x, s.direction.y, s.direction.z, s.cos_outer, s.cos_inner, t.group, t.start, t.position.distance(x.position)) }).collect();
    log::info!("coord62b creator diag: hour {:.2} tod amb {:?} sun {:?} char_amb {:?} | {}", l.tod.hour, l.tod.ambient, l.tod.sun_color, l.char_ambient60, slots.join(" | "));
}
