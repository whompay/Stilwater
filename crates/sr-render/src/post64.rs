// SPDX-License-Identifier: Apache-2.0
//! fx64: the s64 SHADER PACK on top of the look53 HDR chain (post53.rs).
//! STILWATER_FX64 (default ON, =0 = old look53 chain): the HDR float scene target + post chain are
//! always built at boot, so every effect here (and look53's HDR/tonemap/bloom/grade/SSAO) is LIVE
//! via `Renderer::set_post(PostSettings)` - no restart. Pass order per frame:
//!   [SSAO] -> [auto-exposure lum + adapt] -> [god rays 1/2] -> [DOF gather 1/2] ->
//!   [scene: motion blur, DOF mix, SSR, fog, + god rays] -> bloom (threshold/radius) ->
//!   composite (AE exposure, lens dirt, flare + sun glare, tonemap, look53 grade, LGG/WB/sat/contrast/
//!   vibrance/film look) -> [FXAA] -> final (CA, CAS sharpen, retro CRT/PS2/360/VHS, grain, vignette,
//!   letterbox, dither) -> target. Disabled passes are skipped (cost 0).
//! Effects with GUESSED tuning are marked; all are display effects (no retail equivalent in SR1;
//! SR2 PC has bloom/tone mapping in time_of_day.xtbl -> "SR2 PC" film look).

use crate::post53::{PostSettings, HDR_FORMAT};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

fn env_s(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty())
}

/// fx64: STILWATER_FX64 (default on; =0 = old look53 chain, HDR target only with HDR53/menu).
pub fn fx64_on() -> bool {
    static V: OnceLock<bool> = OnceLock::new();
    *V.get_or_init(|| env_s("STILWATER_FX64").as_deref() != Some("0"))
}

pub const AA_NAMES: [&str; 3] = ["Off", "FXAA", "FXAA High"];
pub const LUT_NAMES: [&str; 13] = [
    "None", "Warm Film", "Teal & Orange", "Bleach Bypass", "Noir B&W", "Sepia", "Cross Process", "Miami Sunset", "Cold Steel", "Kodachrome",
    "Sin City", "Next-Gen", "SR2 PC",
];
pub const DOF_NAMES: [&str; 3] = ["Off", "Cutscenes", "Always"];
pub const SSAO_Q_NAMES: [&str; 4] = ["Low", "Medium", "High", "Ultra"];
pub const LETTERBOX_NAMES: [&str; 3] = ["Off", "Cutscenes", "Always"];
pub const RETRO_NAMES: [&str; 5] = ["Off", "CRT", "PS2", "360", "VHS"];
/// fx64: named looks (index = PostSettings::preset). `apply_look_preset` sets the look fields.
pub const LOOK_PRESETS: [&str; 12] = [
    "Stilwater", "Retail", "Vibrant", "Cinematic", "Noir", "Vice Sunset", "Gritty", "Next-Gen", "SR2 Retail", "SR1 Retail", "Retro CRT", "PS2 Era",
];
/// fx64: PostSettings::preset after the player changed a single look row.
pub const PRESET_CUSTOM: u8 = 255;
/// fx64: SSAO samples per quality level (post53_ssao.wgsl reads the count).
pub const SSAO_SAMPLES: [f32; 4] = [6.0, 12.0, 20.0, 32.0];

static CINE: AtomicBool = AtomicBool::new(false);
static FOCUS: AtomicU32 = AtomicU32::new(0);

/// fx64 hook: a cutscene / cinematic camera is active (DOF + letterbox 'Cutscenes' modes follow it).
pub fn set_cinematic(on: bool) {
    CINE.store(on, Ordering::Relaxed);
}

pub fn cinematic() -> bool {
    CINE.load(Ordering::Relaxed) || env_s("STILWATER_FX64_CINE").as_deref() == Some("1")
}

/// fx64 hook: cutscene focus distance in metres (0 = auto focus on the screen centre).
pub fn set_focus(m: f32) {
    FOCUS.store(if m.is_finite() { m.max(0.0) } else { 0.0 }.to_bits(), Ordering::Relaxed);
}

fn focus() -> f32 {
    f32::from_bits(FOCUS.load(Ordering::Relaxed))
}

/// fx64: neutral values of every s64 field (no effect); presets start from here.
fn neutral(s: &mut PostSettings) {
    s.sharpen = 0.0;
    s.bloom_threshold = 0.8;
    s.bloom_radius = 0.5;
    s.auto_exposure = false;
    s.ae_speed = 1.5;
    s.ae_strength = 0.6;
    s.saturation = 1.0;
    s.contrast = 1.0;
    s.vibrance = 0.0;
    s.temperature = 0.0;
    s.tint = 0.0;
    s.lift = [0.0; 3];
    s.gamma = [1.0; 3];
    s.gain = [1.0; 3];
    s.lut = 0;
    s.lut_strength = 1.0;
    s.vignette = 0.0;
    s.grain = 0.0;
    s.chromatic = 0.0;
    s.lens_dirt = 0.0;
    s.lens_flare = 0.0;
    s.godrays = 0.0;
    s.dof = 0;
    s.dof_strength = 0.5;
    s.motion_blur = 0.0;
    s.ssr = 0.0;
    s.fog = 0.0;
    s.height_fog = 0.0;
    s.letterbox = 0;
    s.retro = 0;
    s.retro_strength = 1.0;
}

/// fx64: set the look fields of `s` to preset `idx` (LOOK_PRESETS). Keeps fx, hdr, aa, ssao,
/// ssao_quality, dof_focus, motion_blur (player preferences). Unknown idx -> "Stilwater".
pub fn apply_look_preset(s: &mut PostSettings, idx: u8) {
    neutral(s);
    let mb = s.motion_blur;
    s.preset = if (idx as usize) < LOOK_PRESETS.len() { idx } else { 0 };
    // common "modern" base: filmic + bloom, gentle sharpen, tasteful vignette, sun shafts, cutscene DOF
    let modern = |s: &mut PostSettings| {
        s.tonemap = 2;
        s.exposure = 1.0;
        s.bloom = true;
        s.bloom_strength = 0.5;
        s.grade = 0;
        s.sharpen = 0.25;
        s.vignette = 0.18;
        s.godrays = 0.35;
        s.dof = 1;
    };
    match s.preset {
        1 => {
            // Retail: the original look (retail shoulder, no bloom, no grade, no extras)
            s.tonemap = 1;
            s.exposure = 1.0;
            s.bloom = false;
            s.grade = 0;
        }
        2 => {
            // Vibrant
            modern(s);
            s.bloom_strength = 0.6;
            s.saturation = 1.12;
            s.vibrance = 0.35;
            s.contrast = 1.08;
            s.temperature = 0.08;
            s.sharpen = 0.35;
            s.lens_flare = 0.3;
        }
        3 => {
            // Cinematic: teal/orange, wide bloom, letterbox in cutscenes, grain, flare
            modern(s);
            s.tonemap = 3;
            s.bloom_strength = 0.6;
            s.bloom_radius = 0.75;
            s.lut = 2;
            s.lut_strength = 0.8;
            s.contrast = 1.05;
            s.vignette = 0.32;
            s.grain = 0.18;
            s.lens_flare = 0.5;
            s.lens_dirt = 0.4;
            s.godrays = 0.6;
            s.letterbox = 1;
            s.dof_strength = 0.7;
        }
        4 => {
            // Noir
            modern(s);
            s.lut = 4;
            s.contrast = 1.1;
            s.vignette = 0.45;
            s.grain = 0.35;
            s.bloom_strength = 0.4;
            s.godrays = 0.5;
            s.letterbox = 1;
        }
        5 => {
            // Vice Sunset (Miami): warm pink highs, cyan shadows, big soft bloom, haze
            modern(s);
            s.lut = 7;
            s.lut_strength = 0.85;
            s.temperature = 0.25;
            s.tint = 0.12;
            s.bloom_strength = 0.75;
            s.bloom_radius = 0.85;
            s.bloom_threshold = 0.65;
            s.vibrance = 0.25;
            s.lens_flare = 0.45;
            s.godrays = 0.7;
            s.height_fog = 0.25;
            s.vignette = 0.25;
        }
        6 => {
            // Gritty: bleach bypass, desaturated, grain, harsh
            modern(s);
            s.lut = 3;
            s.lut_strength = 0.7;
            s.saturation = 0.85;
            s.contrast = 1.12;
            s.temperature = -0.05;
            s.grain = 0.3;
            s.vignette = 0.35;
            s.sharpen = 0.45;
            s.chromatic = 0.15;
            s.lens_dirt = 0.35;
            s.fog = 0.15;
        }
        7 => {
            // Next-Gen: AgX, eye adaptation, SSR wet streets, sun shafts, height fog, flare/dirt subtle
            modern(s);
            s.tonemap = 4;
            s.auto_exposure = true;
            s.ae_strength = 0.6;
            s.lut = 11;
            s.lut_strength = 0.8;
            s.vibrance = 0.15;
            s.bloom_strength = 0.55;
            s.bloom_radius = 0.6;
            s.lens_flare = 0.35;
            s.lens_dirt = 0.25;
            s.godrays = 0.6;
            s.ssr = 0.5;
            s.height_fog = 0.2;
            s.sharpen = 0.3;
            s.dof = 1;
        }
        8 => {
            // SR2 Retail // sr2look64: in SR2 mode the live retail per-time-of-day tone mapping + HDR bright pass
            // (post64_sr2, time_of_day.xtbl) runs and LUT 12 is skipped; in SR1 mode LUT 12 = the retail Noon segment.
            // Retail HDR Cutoff_Value 1.0, Bloom_Radius 15..30 px (~0.6 here, GUESSED scale).
            modern(s);
            s.lut = 12;
            s.lut_strength = 1.0;
            s.bloom_strength = 0.6;
            s.bloom_threshold = 1.0;
            s.bloom_radius = 0.6;
            s.godrays = 0.0;
            s.vignette = 0.0;
            s.sharpen = 0.0;
        }
        9 => {
            // SR1 Retail // sr1look64: refine (SR1 has no post in retail: retail shoulder, no bloom)
            s.tonemap = 1;
            s.exposure = 1.0;
            s.bloom = false;
            s.grade = 0;
        }
        10 => {
            // Retro CRT
            modern(s);
            s.retro = 1;
            s.retro_strength = 1.0;
            s.bloom_strength = 0.6;
            s.vignette = 0.0;
            s.sharpen = 0.0;
            s.saturation = 1.1;
        }
        11 => {
            // PS2 Era
            s.tonemap = 1;
            s.bloom = true;
            s.bloom_strength = 0.35;
            s.retro = 2;
            s.retro_strength = 1.0;
        }
        _ => {
            // Stilwater (default): modern base + a little extra colour and depth (fxmenu64: was base only = too close to Retail)
            modern(s);
            s.vibrance = 0.2;
            s.contrast = 1.05;
            s.temperature = 0.04;
            s.lens_flare = 0.2;
            s.bloom_radius = 0.6;
        }
    }
    s.motion_blur = mb;
}

/// fx64: field names accepted by `set_field` / `get_field` (menus, STILWATER_FX64_SET, QA).
pub const FIELDS: [&str; 40] = [
    "fx", "hdr", "tonemap", "exposure", "bloom", "bloom_strength", "grade", "ssao", "aa", "sharpen", "bloom_threshold", "bloom_radius",
    "auto_exposure", "ae_speed", "ae_strength", "saturation", "contrast", "vibrance", "temperature", "tint", "lift", "gamma", "gain", "lut",
    "lut_strength", "vignette", "grain", "chromatic", "lens_dirt", "lens_flare", "godrays", "dof", "dof_strength", "dof_focus", "motion_blur",
    "ssao_quality", "ssr", "fog", "height_fog", "letterbox",
];

/// fx64: set one field by name (bools take 0/1; lift/gamma/gain set all 3 channels). Also "retro",
/// "retro_strength", "preset" (= apply_look_preset). Returns false for an unknown name.
pub fn set_field(s: &mut PostSettings, key: &str, v: f32) -> bool {
    let b = v >= 0.5;
    let u = v.max(0.0).round().min(255.0) as u8;
    match key {
        "fx" => s.fx = b,
        "hdr" => s.hdr = b,
        "tonemap" => s.tonemap = u.min(4),
        "exposure" => s.exposure = v.clamp(0.25, 4.0),
        "bloom" => s.bloom = b,
        "bloom_strength" => s.bloom_strength = v.clamp(0.0, 1.0),
        "grade" => s.grade = u.min(4),
        "ssao" => s.ssao = b,
        "aa" => s.aa = u.min(AA_NAMES.len() as u8 - 1),
        "sharpen" => s.sharpen = v.clamp(0.0, 1.0),
        "bloom_threshold" => s.bloom_threshold = v.clamp(0.1, 4.0),
        "bloom_radius" => s.bloom_radius = v.clamp(0.0, 1.0),
        "auto_exposure" => s.auto_exposure = b,
        "ae_speed" => s.ae_speed = v.clamp(0.1, 10.0),
        "ae_strength" => s.ae_strength = v.clamp(0.0, 1.0),
        "saturation" => s.saturation = v.clamp(0.0, 2.0),
        "contrast" => s.contrast = v.clamp(0.5, 1.5),
        "vibrance" => s.vibrance = v.clamp(-1.0, 1.0),
        "temperature" => s.temperature = v.clamp(-1.0, 1.0),
        "tint" => s.tint = v.clamp(-1.0, 1.0),
        "lift" => s.lift = [v.clamp(-0.5, 0.5); 3],
        "gamma" => s.gamma = [v.clamp(0.2, 3.0); 3],
        "gain" => s.gain = [v.clamp(0.0, 3.0); 3],
        "lut" => s.lut = u.min(LUT_NAMES.len() as u8 - 1),
        "lut_strength" => s.lut_strength = v.clamp(0.0, 1.0),
        "vignette" => s.vignette = v.clamp(0.0, 1.0),
        "grain" => s.grain = v.clamp(0.0, 1.0),
        "chromatic" => s.chromatic = v.clamp(0.0, 1.0),
        "lens_dirt" => s.lens_dirt = v.clamp(0.0, 1.0),
        "lens_flare" => s.lens_flare = v.clamp(0.0, 1.0),
        "godrays" => s.godrays = v.clamp(0.0, 1.0),
        "dof" => s.dof = u.min(DOF_NAMES.len() as u8 - 1),
        "dof_strength" => s.dof_strength = v.clamp(0.0, 1.0),
        "dof_focus" => s.dof_focus = v.clamp(0.0, 1000.0),
        "motion_blur" => s.motion_blur = v.clamp(0.0, 1.0),
        "ssao_quality" => s.ssao_quality = u.min(SSAO_Q_NAMES.len() as u8 - 1),
        "ssr" => s.ssr = v.clamp(0.0, 1.0),
        "fog" => s.fog = v.clamp(0.0, 1.0),
        "height_fog" => s.height_fog = v.clamp(0.0, 1.0),
        "letterbox" => s.letterbox = u.min(LETTERBOX_NAMES.len() as u8 - 1),
        "retro" => s.retro = u.min(RETRO_NAMES.len() as u8 - 1),
        "retro_strength" => s.retro_strength = v.clamp(0.0, 1.0),
        "sr2_filter" => s.sr2_filter = b, // fxmenu64
        "preset" => apply_look_preset(s, u),
        _ => return false,
    }
    true
}

/// fx64: read one field by name as f32 (bools 0/1, arrays = first channel).
pub fn get_field(s: &PostSettings, key: &str) -> Option<f32> {
    let f = |b: bool| if b { 1.0 } else { 0.0 };
    Some(match key {
        "fx" => f(s.fx),
        "hdr" => f(s.hdr),
        "tonemap" => s.tonemap as f32,
        "exposure" => s.exposure,
        "bloom" => f(s.bloom),
        "bloom_strength" => s.bloom_strength,
        "grade" => s.grade as f32,
        "ssao" => f(s.ssao),
        "aa" => s.aa as f32,
        "sharpen" => s.sharpen,
        "bloom_threshold" => s.bloom_threshold,
        "bloom_radius" => s.bloom_radius,
        "auto_exposure" => f(s.auto_exposure),
        "ae_speed" => s.ae_speed,
        "ae_strength" => s.ae_strength,
        "saturation" => s.saturation,
        "contrast" => s.contrast,
        "vibrance" => s.vibrance,
        "temperature" => s.temperature,
        "tint" => s.tint,
        "lift" => s.lift[0],
        "gamma" => s.gamma[0],
        "gain" => s.gain[0],
        "lut" => s.lut as f32,
        "lut_strength" => s.lut_strength,
        "vignette" => s.vignette,
        "grain" => s.grain,
        "chromatic" => s.chromatic,
        "lens_dirt" => s.lens_dirt,
        "lens_flare" => s.lens_flare,
        "godrays" => s.godrays,
        "dof" => s.dof as f32,
        "dof_strength" => s.dof_strength,
        "dof_focus" => s.dof_focus,
        "motion_blur" => s.motion_blur,
        "ssao_quality" => s.ssao_quality as f32,
        "ssr" => s.ssr,
        "fog" => s.fog,
        "height_fog" => s.height_fog,
        "letterbox" => s.letterbox as f32,
        "retro" => s.retro as f32,
        "retro_strength" => s.retro_strength,
        "sr2_filter" => f(s.sr2_filter), // fxmenu64
        "preset" => s.preset as f32,
        _ => return None,
    })
}

/// fx64: fill the s64 fields for PostSettings::from_env: preset STILWATER_FX64_PRESET (name or index,
/// default Stilwater), then STILWATER_FX64_SET="key=value,key=value" overrides (FIELDS names).
pub(crate) fn init_from_env(s: &mut PostSettings) {
    s.fx = fx64_on();
    s.aa = 1;
    s.ssao_quality = 1;
    s.dof_focus = 0.0;
    s.motion_blur = 0.0;
    let p = env_s("STILWATER_FX64_PRESET")
        .and_then(|v| v.parse::<u8>().ok().or_else(|| LOOK_PRESETS.iter().position(|n| n.to_ascii_lowercase().replace([' ', '-'], "") == v.replace([' ', '-', '_'], "")).map(|i| i as u8)))
        .unwrap_or(0);
    apply_look_preset(s, p);
    if let Ok(set) = std::env::var("STILWATER_FX64_SET") {
        for kv in set.split([',', ';']) {
            if let Some((k, v)) = kv.split_once('=') {
                if let Ok(v) = v.trim().parse::<f32>() {
                    if !set_field(s, k.trim(), v) {
                        log::warn!("fx64: STILWATER_FX64_SET unknown field '{}'", k.trim());
                    }
                }
            }
        }
    }
}

/// fx64: per-frame scene info for the pack (lib.rs fills it from the camera + time of day).
#[derive(Clone, Copy, Debug)]
pub struct Frame64 {
    pub vp: glam::Mat4,
    pub eye: glam::Vec3,
    /// direction TO the sun (normalised)
    pub sun_dir: glam::Vec3,
    /// linear sun colour
    pub sun_col: glam::Vec3,
    /// linear horizon haze colour (fog colour)
    pub fog_col: glam::Vec3,
}

struct State64 {
    prev_vp: glam::Mat4,
    prev_eye: glam::Vec3,
    last: Option<std::time::Instant>,
    t0: std::time::Instant,
    frame: u32,
    cine: f32,
    ae_valid: bool,
    dirt_done: bool,
}

const LUM_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;
const DIRT_W: u32 = 512;
const DIRT_H: u32 = 288;
const U64_VEC4: usize = 30; // fxmenu64: 3 mat4 + 18 vec4 (was 29 -> slice panic)

pub(crate) struct Targets64 {
    b: wgpu::TextureView,
    ldr_a: wgpu::TextureView,
    ldr_b: wgpu::TextureView,
    dof: wgpu::TextureView,
    gr: wgpu::TextureView,
    lum: wgpu::TextureView,
    adapted: [wgpu::TextureView; 2],
    g_lum: wgpu::BindGroup,
    g_adapt: [wgpu::BindGroup; 2],
    g_godray: wgpu::BindGroup,
    g_dof: wgpu::BindGroup,
    g_scene: wgpu::BindGroup,
    g_fxaa: wgpu::BindGroup,
    g_final: [wgpu::BindGroup; 2],
    g_c1: [wgpu::BindGroup; 2],
    /// look53 layout groups reading the scene-pass output B instead of the HDR scene.
    g53_down0_b: wgpu::BindGroup,
    g53_comp_b: wgpu::BindGroup,
    g53_comp_a: wgpu::BindGroup,
}

pub(crate) struct Post64 {
    l64: wgpu::BindGroupLayout,
    lc: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    dirt_tex: wgpu::Texture,
    dirt: wgpu::TextureView,
    dummy: wgpu::TextureView,
    lum: wgpu::RenderPipeline,
    adapt: wgpu::RenderPipeline,
    godray: wgpu::RenderPipeline,
    dof: wgpu::RenderPipeline,
    scene: wgpu::RenderPipeline,
    comp: wgpu::RenderPipeline,
    up_k: wgpu::RenderPipeline,
    fxaa: wgpu::RenderPipeline,
    fin: wgpu::RenderPipeline,
    t: Targets64,
    st: Mutex<State64>,
    size: (u32, u32),
}

fn tex(device: &wgpu::Device, label: &str, w: u32, h: u32, format: wgpu::TextureFormat) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width: w.max(1), height: h.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

/// look53 resources Post64 binds (the look53 group-0 layout, sampler, uniform and targets).
pub(crate) struct Look53Refs<'a> {
    pub layout: &'a wgpu::BindGroupLayout,
    pub sampler: &'a wgpu::Sampler,
    pub uniform: &'a wgpu::Buffer,
    pub hdr: &'a wgpu::TextureView,
    pub mips: &'a [wgpu::TextureView],
    pub ao: &'a wgpu::TextureView,
}

/// GUESSED procedural lens dirt: soft smudges, a few bright specks and faint streaks (R8, 512x288).
fn dirt_pixels() -> Vec<u8> {
    let (w, h) = (DIRT_W as usize, DIRT_H as usize);
    let mut img = vec![0f32; w * h];
    let mut seed = 0x9e37_79b9u32;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed as f32) / (u32::MAX as f32)
    };
    // big soft smudges
    for _ in 0..70 {
        let (cx, cy, r, a) = (rnd() * w as f32, rnd() * h as f32, 10.0 + rnd() * 45.0, 0.15 + rnd() * 0.35);
        let (x0, x1) = (((cx - r) as i32).max(0), ((cx + r) as i32).min(w as i32 - 1));
        let (y0, y1) = (((cy - r) as i32).max(0), ((cy + r) as i32).min(h as i32 - 1));
        for y in y0..=y1 {
            for x in x0..=x1 {
                let d = (((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt() / r).min(1.0);
                img[y as usize * w + x as usize] += a * (1.0 - d * d).powi(2);
            }
        }
    }
    // small sharp specks (dust)
    for _ in 0..260 {
        let (cx, cy, r, a) = (rnd() * w as f32, rnd() * h as f32, 1.0 + rnd() * 3.5, 0.3 + rnd() * 0.7);
        let (x0, x1) = (((cx - r) as i32).max(0), ((cx + r) as i32).min(w as i32 - 1));
        let (y0, y1) = (((cy - r) as i32).max(0), ((cy + r) as i32).min(h as i32 - 1));
        for y in y0..=y1 {
            for x in x0..=x1 {
                let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt() / r;
                if d < 1.0 {
                    img[y as usize * w + x as usize] += a * (1.0 - d);
                }
            }
        }
    }
    // faint wipe streaks
    for _ in 0..12 {
        let (cx, cy, len, ang, a) = (rnd() * w as f32, rnd() * h as f32, 60.0 + rnd() * 160.0, rnd() * 3.14159, 0.08 + rnd() * 0.12);
        let (dx, dy) = (ang.cos(), ang.sin());
        for k in 0..(len as i32) {
            for o in -3..=3 {
                let x = (cx + dx * k as f32 - dy * o as f32) as i32;
                let y = (cy + dy * k as f32 + dx * o as f32) as i32;
                if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
                    img[y as usize * w + x as usize] += a * (1.0 - (o as f32).abs() / 4.0);
                }
            }
        }
    }
    img.iter().map(|v| (v.min(1.0) * 255.0) as u8).collect()
}

/// road149 (#267): STILWATER_ROAD149=0 = old CAS sharpen (amplified the asphalt grain x1.8, job 15251).
pub fn road149_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| env_s("STILWATER_ROAD149").as_deref() != Some("0"))
}

impl Post64 {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(device: &wgpu::Device, l53: &Look53Refs, target_format: wgpu::TextureFormat, width: u32, height: u32, depth: &wgpu::TextureView, samples: u32) -> Self {
        let depth_t = if samples > 1 { "texture_depth_multisampled_2d" } else { "texture_depth_2d" };
        let common = include_str!("post64_common.wgsl");
        let m64 = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post64"),
            source: wgpu::ShaderSource::Wgsl(format!("{}\n{}", common, include_str!("post64.wgsl")).replace("DEPTH_T", depth_t).replace("ROAD149_ON", if road149_on() { "1.0" } else { "0.0" }).into()), // road149
        });
        let mc = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post64 comp"),
            source: wgpu::ShaderSource::Wgsl(
                format!("{}\n{}\n{}\n{}", include_str!("post53.wgsl"), common, include_str!("post64_sr2.wgsl"), include_str!("post64_comp.wgsl")) /* sr2look64: + SR2 grade */.replace("DEPTH_T", depth_t).into(),
            ),
        });
        let tex_e = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let uni_e = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let depth_e = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: samples > 1 },
            count: None,
        };
        let l64 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post64"),
            entries: &[
                tex_e(0),
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                uni_e(2),
                depth_e(3),
                tex_e(4),
                tex_e(5),
            ],
        });
        let lc = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post64 comp"),
            entries: &[uni_e(0), tex_e(1), tex_e(2), depth_e(3), tex_e(4)],
        });
        let pl64 = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("post64"), bind_group_layouts: &[Some(&l64)], immediate_size: 0 });
        let plc = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("post64 comp"), bind_group_layouts: &[Some(l53.layout), Some(&lc)], immediate_size: 0 });
        let pl53 = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("post64 up"), bind_group_layouts: &[Some(l53.layout)], immediate_size: 0 });
        let make = |label: &str, module: &wgpu::ShaderModule, pl: &wgpu::PipelineLayout, fs: &str, format: wgpu::TextureFormat, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(pl),
                vertex: wgpu::VertexState { module, entry_point: Some("vs_full"), compilation_options: Default::default(), buffers: &[] },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, cull_mode: None, ..Default::default() },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        // bloom radius: upsample adds the smaller level x blend constant (sum of weights normalised on the CPU)
        let add_k = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Constant, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::Zero, operation: wgpu::BlendOperation::Add },
        };
        let lum = make("post64 lum", &m64, &pl64, "fs_lum", LUM_FORMAT, None);
        let adapt = make("post64 adapt", &m64, &pl64, "fs_adapt", LUM_FORMAT, None);
        let godray = make("post64 godray", &m64, &pl64, "fs_godray", HDR_FORMAT, None);
        let dof = make("post64 dof", &m64, &pl64, "fs_dof", HDR_FORMAT, None);
        let scene = make("post64 scene", &m64, &pl64, "fs_scene", HDR_FORMAT, None);
        let fxaa = make("post64 fxaa", &m64, &pl64, "fs_fxaa", HDR_FORMAT, None);
        let fin = make("post64 final", &m64, &pl64, "fs_final", target_format, None);
        let comp = make("post64 composite", &mc, &plc, "fs_comp64", HDR_FORMAT, None);
        let up_k = make("post64 bloom up", &mc, &pl53, "fs_up", HDR_FORMAT, Some(add_k));
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("post64 uniform"),
            size: (U64_VEC4 * 16) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let dirt_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("post64 lens dirt"),
            size: wgpu::Extent3d { width: DIRT_W, height: DIRT_H, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let dirt = dirt_tex.create_view(&Default::default());
        let dummy = tex(device, "post64 dummy", 1, 1, HDR_FORMAT);
        let t = Self::targets(device, &l64, &lc, l53, &uniform, &dirt, &dummy, width, height, depth);
        let now = std::time::Instant::now();
        log::info!("fx64: shader pack ready {}x{} (depth {})", width, height, depth_t);
        Self {
            l64,
            lc,
            uniform,
            dirt_tex,
            dirt,
            dummy,
            lum,
            adapt,
            godray,
            dof,
            scene,
            comp,
            up_k,
            fxaa,
            fin,
            t,
            st: Mutex::new(State64 { prev_vp: glam::Mat4::IDENTITY, prev_eye: glam::Vec3::ZERO, last: None, t0: now, frame: 0, cine: 0.0, ae_valid: false, dirt_done: false }),
            size: (width.max(1), height.max(1)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn targets(
        device: &wgpu::Device,
        l64: &wgpu::BindGroupLayout,
        lc: &wgpu::BindGroupLayout,
        l53: &Look53Refs,
        uniform: &wgpu::Buffer,
        dirt: &wgpu::TextureView,
        dummy: &wgpu::TextureView,
        width: u32,
        height: u32,
        depth: &wgpu::TextureView,
    ) -> Targets64 {
        let (hw, hh) = ((width / 2).max(1), (height / 2).max(1));
        let b = tex(device, "post64 scene B", width, height, HDR_FORMAT);
        let ldr_a = tex(device, "post64 ldr A", width, height, HDR_FORMAT);
        let ldr_b = tex(device, "post64 ldr B", width, height, HDR_FORMAT);
        let dof = tex(device, "post64 dof", hw, hh, HDR_FORMAT);
        let gr = tex(device, "post64 godrays", hw, hh, HDR_FORMAT);
        let lum = tex(device, "post64 lum", 64, 64, LUM_FORMAT);
        let adapted = [tex(device, "post64 adapted 0", 1, 1, LUM_FORMAT), tex(device, "post64 adapted 1", 1, 1, LUM_FORMAT)];
        let g = |src: &wgpu::TextureView, a: &wgpu::TextureView, bb: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("post64"),
                layout: l64,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(l53.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: uniform.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(depth) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(a) },
                    wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(bb) },
                ],
            })
        };
        let g53 = |src: &wgpu::TextureView, bloom: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("post64 l53"),
                layout: l53.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(l53.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: l53.uniform.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(bloom) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(l53.ao) },
                ],
            })
        };
        let mip0 = l53.mips.first().unwrap_or(dummy);
        let flare = l53.mips.get(2).or(l53.mips.last()).unwrap_or(dummy);
        let gc = |ad: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("post64 comp"),
                layout: lc,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(ad) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(flare) },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(depth) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(dirt) },
                ],
            })
        };
        Targets64 {
            g_lum: g(l53.hdr, dummy, dummy),
            g_adapt: [g(&lum, &adapted[1], dummy), g(&lum, &adapted[0], dummy)],
            g_godray: g(l53.hdr, dummy, dummy),
            g_dof: g(l53.hdr, dummy, dummy),
            g_scene: g(l53.hdr, &dof, &gr),
            g_fxaa: g(&ldr_a, dummy, dummy),
            g_final: [g(&ldr_a, dummy, dummy), g(&ldr_b, dummy, dummy)],
            g_c1: [gc(&adapted[0]), gc(&adapted[1])],
            g53_down0_b: g53(&b, l53.hdr),
            g53_comp_b: g53(&b, mip0),
            g53_comp_a: g53(l53.hdr, mip0),
            b,
            ldr_a,
            ldr_b,
            dof,
            gr,
            lum,
            adapted,
        }
    }

    pub(crate) fn resize(&mut self, device: &wgpu::Device, l53: &Look53Refs, width: u32, height: u32, depth: &wgpu::TextureView) {
        self.t = Self::targets(device, &self.l64, &self.lc, l53, &self.uniform, &self.dirt, &self.dummy, width, height, depth);
        self.size = (width.max(1), height.max(1));
        if let Ok(mut st) = self.st.lock() {
            st.ae_valid = false;
        }
    }

    /// Does this frame need the scene depth (world pass must STORE it)?
    pub(crate) fn depth_needed(s: &PostSettings) -> bool {
        s.fx && (s.godrays > 0.0 || s.motion_blur > 0.0 || s.ssr > 0.0 || s.fog > 0.0 || s.height_fog > 0.0 || s.lens_flare > 0.0 || dof_mode(s) > 0)
    }

    /// Encode the whole pack (called by Post53::encode when settings.fx). `p` = the look53 pass.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn encode(&self, p: &crate::post53::Post53, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, f: &Frame64, target_size: (u32, u32)) {
        let s = &p.settings;
        let (w, h) = self.size;
        let now = std::time::Instant::now();
        let mut st = self.st.lock().unwrap_or_else(|e| e.into_inner());
        if !st.dirt_done {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &self.dirt_tex, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                &dirt_pixels(),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(DIRT_W), rows_per_image: None },
                wgpu::Extent3d { width: DIRT_W, height: DIRT_H, depth_or_array_layers: 1 },
            );
            st.dirt_done = true;
        }
        let dt = st.last.map_or(1.0 / 60.0, |l| (now - l).as_secs_f32()).clamp(0.0, 0.5);
        st.last = Some(now);
        st.frame = st.frame.wrapping_add(1);
        let cine_on = cinematic();
        st.cine = if cine_on { (st.cine + dt * 2.5).min(1.0) } else { (st.cine - dt * 2.5).max(0.0) };
        // camera cut / teleport -> no motion blur this frame
        if (f.eye - st.prev_eye).length() > 6.0 || st.frame <= 1 {
            st.prev_vp = f.vp;
        }
        let pvp = st.prev_vp;
        st.prev_vp = f.vp;
        st.prev_eye = f.eye;
        let parity = (st.frame & 1) as usize;
        let ae = s.auto_exposure;
        let ae_k = if ae && st.ae_valid { 1.0 - (-dt * s.ae_speed.max(0.05)).exp() } else { 1.0 };
        st.ae_valid = ae;
        let time = (now - st.t0).as_secs_f32();
        let frame = st.frame;
        let cine = st.cine;
        drop(st);

        // sun on screen
        let sd = f.sun_dir.normalize_or_zero();
        let sc = f.vp * (f.eye + sd * 1000.0).extend(1.0);
        let mut sun_uv = glam::Vec2::new(-10.0, -10.0);
        let mut sun_vis = 0.0f32;
        if sc.w > 0.01 && sd.y > -0.05 {
            let n = glam::Vec2::new(sc.x / sc.w, sc.y / sc.w);
            sun_uv = glam::Vec2::new(n.x * 0.5 + 0.5, 0.5 - n.y * 0.5);
            let out = (sun_uv - glam::Vec2::splat(0.5)).abs().max_element() - 0.5;
            sun_vis = (1.0 - (out / 0.35).clamp(0.0, 1.0)) * ((sd.y + 0.05) / 0.12).clamp(0.0, 1.0);
        }
        let dofm = dof_mode(s);
        let dof_active = dofm == 1 && cine > 0.0 || dofm == 2;
        let (dof_x, dof_mode_gpu, dof_auto) = if dofm == 1 || (dofm == 2 && cine > 0.5) {
            let fm = if s.dof_focus > 0.0 { s.dof_focus } else { focus() };
            (fm, 1.0, if fm > 0.0 { 0.0 } else { 1.0 })
        } else if dofm == 2 {
            (mix(90.0, 25.0, s.dof_strength), 2.0, 0.0)
        } else {
            (0.0, 0.0, 0.0)
        };
        let dof_r = if dof_active { (4.0 + 10.0 * s.dof_strength) * if dofm == 1 { cine } else { 1.0 } } else { 0.0 };
        // white balance: temperature (blue<->amber) + tint (green<->magenta), luminance-normalised
        let wb = {
            let t = s.temperature;
            let ti = s.tint;
            let v = glam::Vec3::new(1.0 + 0.10 * t + 0.04 * ti, 1.0 - 0.08 * ti, 1.0 - 0.14 * t + 0.04 * ti);
            v / v.dot(glam::Vec3::new(0.2126, 0.7152, 0.0722))
        };
        let bar = match s.letterbox {
            1 => cine,
            2 => 1.0,
            _ => 0.0,
        } * (1.0 - (w as f32 / h as f32) / 2.39).max(0.0) * 0.5;
        let dbg = match env_s("STILWATER_FX64_VIEW").as_deref() {
            Some("coc") => 1.0,
            Some("godrays") => 2.0,
            Some("ae") => 3.0,
            _ => 0.0,
        };
        let mut u = [0f32; U64_VEC4 * 4];
        u[0..16].copy_from_slice(&f.vp.to_cols_array());
        u[16..32].copy_from_slice(&f.vp.inverse().to_cols_array());
        u[32..48].copy_from_slice(&pvp.to_cols_array());
        let v4 = |u: &mut [f32], i: usize, v: [f32; 4]| u[48 + i * 4..52 + i * 4].copy_from_slice(&v);
        v4(&mut u, 0, [f.eye.x, f.eye.y, f.eye.z, time]);
        v4(&mut u, 1, [sd.x, sd.y, sd.z, sun_vis]);
        v4(&mut u, 2, [f.sun_col.x, f.sun_col.y, f.sun_col.z, s.godrays]);
        v4(&mut u, 3, [f.fog_col.x, f.fog_col.y, f.fog_col.z, s.fog]);
        v4(&mut u, 4, [sun_uv.x, sun_uv.y, s.height_fog, (frame % 1024) as f32]);
        v4(&mut u, 5, [1.0 / w as f32, 1.0 / h as f32, w as f32 / h as f32, cine]);
        v4(&mut u, 6, [dof_x, dof_r, if dof_active { dof_mode_gpu } else { 0.0 }, dof_auto]);
        v4(&mut u, 7, [s.motion_blur, s.ssr, ae as u8 as f32, s.ae_strength]);
        // AE key 0.12 (GUESSED; fxmenu64: 0.20 blew the SR1 noon junction out by ~+1 EV, out/s64/fx/cmp_rs.jpg), -1.5..+1.5 EV
        v4(&mut u, 8, [ae_k, 0.12, -1.5, 1.5]);
        v4(&mut u, 9, [s.saturation, s.contrast, s.vibrance, if s.lut > 0 { s.lut_strength } else { 0.0 }]);
        v4(&mut u, 10, [wb.x, wb.y, wb.z, s.lut as f32]);
        v4(&mut u, 11, [s.lift[0], s.lift[1], s.lift[2], 0.0]);
        v4(&mut u, 12, [s.gamma[0], s.gamma[1], s.gamma[2], 0.0]);
        v4(&mut u, 13, [s.gain[0], s.gain[1], s.gain[2], 0.0]);
        v4(&mut u, 14, [s.vignette, s.grain, s.chromatic, s.lens_dirt]);
        v4(&mut u, 15, [s.lens_flare, s.sharpen, s.aa as f32, bar]);
        v4(&mut u, 16, [s.retro as f32, s.retro_strength, target_size.0 as f32, target_size.1 as f32]);
        v4(&mut u, 17, [dbg, 0.0, 0.0, 0.0]);
        queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&u));

        let run = |encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, load: bool, pipe: &wgpu::RenderPipeline, groups: &[&wgpu::BindGroup], k: Option<f64>| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("post64"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: if load { wgpu::LoadOp::Load } else { wgpu::LoadOp::Clear(wgpu::Color::BLACK) }, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipe);
            for (i, g) in groups.iter().enumerate() {
                pass.set_bind_group(i as u32, *g, &[]);
            }
            if let Some(k) = k {
                pass.set_blend_constant(wgpu::Color { r: k, g: k, b: k, a: 1.0 });
            }
            pass.draw(0..3, 0..1);
        };
        let t = &self.t;
        if ae {
            run(encoder, &t.lum, false, &self.lum, &[&t.g_lum], None);
            run(encoder, &t.adapted[parity], false, &self.adapt, &[&t.g_adapt[parity]], None);
        }
        let godrays = s.godrays > 0.0 && sun_vis > 0.0;
        if godrays {
            run(encoder, &t.gr, false, &self.godray, &[&t.g_godray], None);
        }
        if dof_active && dof_r > 0.0 {
            run(encoder, &t.dof, false, &self.dof, &[&t.g_dof], None);
        }
        let scene = godrays || (dof_active && dof_r > 0.0) || s.motion_blur > 0.0 || s.ssr > 0.0 || s.fog > 0.0 || s.height_fog > 0.0;
        if scene {
            run(encoder, &t.b, false, &self.scene, &[&t.g_scene], None);
        }
        // bloom (look53 chain, threshold + radius from the settings)
        let flare = s.lens_flare > 0.0 || s.lens_dirt > 0.0;
        if (p.bloom_on() || flare) && !p.mips().is_empty() {
            let n = p.mips().len();
            for i in 0..n {
                let g = if i == 0 && scene { &t.g53_down0_b } else { p.g_down(i) };
                run(encoder, &p.mips()[i], false, if i == 0 { p.pipe_down_first() } else { p.pipe_down() }, &[g], None);
            }
            let k = radius_k(s.bloom_radius) as f64;
            for i in (0..p.g_up_len()).rev() {
                run(encoder, &p.mips()[i], true, &self.up_k, &[p.g_up(i)], Some(k));
            }
        }
        let g0 = if scene { &t.g53_comp_b } else { &t.g53_comp_a };
        run(encoder, &t.ldr_a, false, &self.comp, &[g0, &t.g_c1[parity]], None);
        if s.aa > 0 {
            run(encoder, &t.ldr_b, false, &self.fxaa, &[&t.g_fxaa], None);
            run(encoder, target, false, &self.fin, &[&t.g_final[1]], None);
        } else {
            run(encoder, target, false, &self.fin, &[&t.g_final[0]], None);
        }
    }
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Effective DOF mode (0 off, 1 cutscenes, 2 always).
fn dof_mode(s: &PostSettings) -> u8 {
    if s.dof_strength <= 0.0 { 0 } else { s.dof.min(2) }
}

/// Bloom radius -> upsample weight of each smaller level (0.5 = look53's 1.0).
pub(crate) fn radius_k(r: f32) -> f32 {
    mix(0.4, 1.6, r.clamp(0.0, 1.0))
}

/// Sum of the level weights for `levels` bloom mips (normalises the bloom energy).
pub(crate) fn radius_norm(r: f32, levels: usize) -> f32 {
    let k = radius_k(r);
    (0..levels.max(1)).map(|i| k.powi(i as i32)).sum::<f32>()
}
