//! world86e (session 86): SR2 WORLD lighting outside cutscenes ("the lights look off pretty much everywhere").
//!
//! STILWATER_WORLD86 (default ON, =0 old model). Retail SR2 level shader bb-simple1_s ps#2 (bytecode, city84
//! _engine_scratch/s84/city84/simple1_s.txt, VERIFIED):
//!   w = (1 + N.L - 2 (1 - lit) max(N.L, 0)) / 2            (lit = light-buffer alpha = sun shadow term)
//!   light = lerp(V_light_back_color, V_light_color, w) + V_ambient_render + light_buffer.rgb * tint.y (+ spec)
//! with the SR2 time_of_day.xtbl Lighting colours (Tod_Back_Color, Tod_Light_Color x Tod_Light_Color_Multiplier,
//! Level_Ambient_Light_Color), all gamma space. Faces turned from the sun / in shadow get the sky-blue back colour
//! (Noon 69/129/228) instead of our old near-zero hemi ambient -> no more black shadowed walls / silhouette player.
//! GUESSED: lit = 1 - Shadow_Hardness x (1 - shadow) (the retail light-buffer alpha writer was not decoded).
//! The renderer applies it only while `Lighting.world86[0] > 0.5` and only on SR2 TOD keys; this module sets
//! the weight to 0 while a cutscene plays or the creator is open (light86e / sr2light60 own those).
//! Tunables: STILWATER_WORLD86_SUN (Tod_Light gain, 1), _BACK (Tod_Back gain, 1), _HARD (<0 table, else override).

fn env_f(k: &str, d: f32) -> f32 { std::env::var(k).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d) }

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let v = std::env::var("STILWATER_WORLD86").map_or(true, |v| v.trim() != "0");
        log::info!("world86: retail SR2 half-Lambert world sun {} (sun {:.2} back {:.2} hard {:.2})", if v { "ON" } else { "OFF" },
            env_f("STILWATER_WORLD86_SUN", 1.0), env_f("STILWATER_WORLD86_BACK", 1.0), env_f("STILWATER_WORLD86_HARD", -1.0));
        v
    })
}

/// Per SR2 map frame: `cutscene` = a cutscene is playing, `creator` = the character creator is open.
pub(crate) fn frame(r: &mut sr_render::Renderer, cutscene: bool, creator: bool) {
    static K: std::sync::OnceLock<[f32; 3]> = std::sync::OnceLock::new();
    let k = K.get_or_init(|| [env_f("STILWATER_WORLD86_SUN", 1.0), env_f("STILWATER_WORLD86_BACK", 1.0), env_f("STILWATER_WORLD86_HARD", -1.0)]);
    let live = on() && !cutscene && !creator;
    r.lighting.world86 = [if live { 1.0 } else { 0.0 }, k[0], k[1], k[2]];
}

/// ARCH86 (default ON, =0 old opaque white cards): retail sr2-arch_light_s light pools drawn as night-only additive glow.
pub(crate) fn arch86() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ARCH86").map_or(true, |v| v.trim() != "0"))
}
/// ARCH86 gain on the retail colour (STILWATER_ARCH86_G, default 2 - GUESSED: x1 left the pools barely visible at 22h, job 11025;
/// retail adds in gamma space, we add in linear after the sRGB tint).
pub(crate) fn arch86_g() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| env_f("STILWATER_ARCH86_G", 2.0))
}
/// ARCH86: log the first arch-light materials (retail constants) once.
pub(crate) fn note_arch86(tex: &Option<String>, b: &[f32], inv: bool, tris: u32) {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if n < 6 || n % 200 == 0 { log::info!("arch86: #{n} {tex:?} tris {tris} inv {inv} b {:?}", &b[..b.len().min(12)]); }
}

/// LAMP86 (default ON, =0 old): free roam (no mission script) had NO level lights at all - sr2light62::frame (retail chunk
/// level-light tables of every streamed chunk via INTLIGHT69, + carfx73 light-bar casts) only ran inside sr2_mission.
/// Interiors entered in free roam (shops, hideouts) and lit props now get their retail lamps like in missions.
pub(crate) fn lamps86(r: &mut sr_render::Renderer, feet: glam::Vec3) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_LAMP86").map_or(true, |v| v.trim() != "0")) { return; }
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let t = T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f32();
    crate::sr2light62::frame(r, feet, false, t);
}
