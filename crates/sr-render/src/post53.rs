// SPDX-License-Identifier: Apache-2.0
//! look53: modern post-process. With STILWATER_HDR53=1 the 3D scene renders into an
//! Rgba16Float target (MSAA resolves into it); this module then runs the bloom chain
//! and the final composite (exposure + tonemap + colour grade + dither) into the
//! swapchain / offscreen target. The HUD overlay is drawn afterwards (never tonemapped).
//! STILWATER_HDR53=0/unset = old path (no float target, no post pass).

use std::sync::{Mutex, OnceLock};

/// look53: street-lamp coronas (night38 fills this each frame; appended to the particle cards).
static CORONAS53: Mutex<Vec<crate::ParticleCard>> = Mutex::new(Vec::new());

/// look53: STILWATER_CORONA53 (unset = on when STILWATER_HDR53=1, =1 on, =0 off).
pub fn corona53_on() -> bool {
    static V: OnceLock<bool> = OnceLock::new();
    *V.get_or_init(|| match env_s("STILWATER_CORONA53").as_deref() { Some("0") => false, Some("1") => true, _ => hdr53_on() })
}

/// look53: replace the corona cards drawn with the next particle upload.
pub fn set_coronas53(cards: Vec<crate::ParticleCard>) {
    if let Ok(mut c) = CORONAS53.lock() { *c = cards; }
}

pub(crate) fn coronas53() -> Vec<crate::ParticleCard> {
    CORONAS53.lock().map(|c| c.clone()).unwrap_or_default()
}

/// look53: scene target format when HDR is on.
pub const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// look53: names for the menu (index = PostSettings::tonemap).
pub const TONEMAP_NAMES: [&str; 5] = ["Off", "Retail", "Filmic", "ACES", "AgX"];
/// look53: names for the menu (index = PostSettings::grade).
pub const GRADE_NAMES: [&str; 5] = ["Retail", "Vivid", "Cinematic", "Muted", "SR2 Style"];

/// look53: ONE settings struct shared with the graphics menu (gfx53).
/// Everything is live except `hdr_target`, which is fixed at renderer creation
/// (STILWATER_HDR53); `hdr` = false falls back to the old look inside the float path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostSettings {
    /// HDR lighting + tonemap (false = old clipped look, no bloom).
    pub hdr: bool,
    /// 0 off (old shoulder in the shader), 1 retail shoulder, 2 filmic (default), 3 ACES, 4 AgX.
    pub tonemap: u8,
    /// Exposure multiplier before the tonemap (0.25..4, 1 = neutral).
    pub exposure: f32,
    pub bloom: bool,
    /// Bloom amount 0..1 (0.5 = default look).
    pub bloom_strength: f32,
    /// Colour grade preset: 0 Retail (identity), 1 Vivid, 2 Cinematic, 3 Muted, 4 SR2 Style.
    pub grade: u8,
    /// Screen-space ambient occlusion (post53_ssao.wgsl, half res; costs a depth store + 2 passes).
    pub ssao: bool,
    // ---- fx64: s64 shader pack (post64.rs). Append only. All live. Names/ranges: post64::FIELDS / set_field.
    /// Master switch of the s64 pack (false = look53 chain only). STILWATER_FX64=0 -> false.
    pub fx: bool,
    /// post64::AA_NAMES: 0 off, 1 FXAA, 2 FXAA High.
    pub aa: u8,
    /// Contrast-adaptive sharpening 0..1.
    pub sharpen: f32,
    /// Bloom threshold (linear scene value) 0.1..4 (0.8).
    pub bloom_threshold: f32,
    /// Bloom radius 0..1 (0.5 = look53 radius; higher = wider, softer glow).
    pub bloom_radius: f32,
    /// Eye adaptation (auto exposure).
    pub auto_exposure: bool,
    /// Adaptation speed 1/s (1.5).
    pub ae_speed: f32,
    /// How much of the measured exposure correction is applied 0..1.
    pub ae_strength: f32,
    /// 0..2 (1 neutral).
    pub saturation: f32,
    /// 0.5..1.5 (1 neutral).
    pub contrast: f32,
    /// -1..1 (0 neutral): boosts muted colours more than saturated ones.
    pub vibrance: f32,
    /// -1 cool .. +1 warm (0 neutral).
    pub temperature: f32,
    /// -1 green .. +1 magenta (0 neutral).
    pub tint: f32,
    /// Lift (shadows) rgb, -0.5..0.5 (0 neutral).
    pub lift: [f32; 3],
    /// Gamma (mid-tones) rgb, 0.2..3 (1 neutral; >1 brighter).
    pub gamma: [f32; 3],
    /// Gain (highlights) rgb, 0..3 (1 neutral).
    pub gain: [f32; 3],
    /// Film look / LUT preset, post64::LUT_NAMES index (0 none).
    pub lut: u8,
    /// Film look strength 0..1.
    pub lut_strength: f32,
    /// 0..1 each.
    pub vignette: f32,
    pub grain: f32,
    pub chromatic: f32,
    pub lens_dirt: f32,
    /// Lens ghosts + sun glare/starburst 0..1.
    pub lens_flare: f32,
    /// Sun light shafts 0..1.
    pub godrays: f32,
    /// post64::DOF_NAMES: 0 off, 1 cutscenes (post64::set_cinematic), 2 always (distance blur in gameplay).
    pub dof: u8,
    pub dof_strength: f32,
    /// Fixed focus distance in m (0 = auto / post64::set_focus).
    pub dof_focus: f32,
    /// Camera motion blur 0..1.
    pub motion_blur: f32,
    /// post64::SSAO_Q_NAMES: 0 Low (6 samples), 1 Medium (12), 2 High (20), 3 Ultra (32).
    pub ssao_quality: u8,
    /// Screen-space reflections on horizontal surfaces (wet streets) 0..1.
    pub ssr: f32,
    /// Extra distance fog 0..1.
    pub fog: f32,
    /// Ground-hugging height fog 0..1.
    pub height_fog: f32,
    /// post64::LETTERBOX_NAMES: 0 off, 1 cutscenes, 2 always (2.39:1 bars).
    pub letterbox: u8,
    /// post64::RETRO_NAMES: 0 off, 1 CRT, 2 PS2, 3 360, 4 VHS.
    pub retro: u8,
    pub retro_strength: f32,
    /// post64::LOOK_PRESETS index last applied (post64::PRESET_CUSTOM = edited).
    pub preset: u8,
    /// fxmenu64: SR2 mode runs sr2look64's retail SR2 filter (post64_sr2) as the base tone/grade (menu "SR2 Retail Filter").
    pub sr2_filter: bool,
}

fn env_s(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty())
}

impl PostSettings {
    /// Defaults from env: STILWATER_BLOOM53 (=0 off), STILWATER_GRADE53 (retail|vivid|cinematic|muted|0-3),
    /// STILWATER_TONEMAP53 (off|retail|filmic|aces|agx|0-4), STILWATER_EXPOSURE53, STILWATER_BLOOM53_K (strength),
    /// STILWATER_SSAO53.
    pub fn from_env() -> Self {
        let tonemap = match env_s("STILWATER_TONEMAP53").as_deref() {
            Some("off") | Some("0") => 0,
            Some("retail") | Some("1") => 1,
            Some("aces") | Some("3") => 3,
            Some("agx") | Some("4") => 4,
            _ => 2,
        };
        let grade = match env_s("STILWATER_GRADE53").as_deref() {
            Some("vivid") | Some("1") => 1,
            Some("cinematic") | Some("2") => 2,
            Some("muted") | Some("3") => 3,
            Some("sr2") | Some("4") => 4,
            _ => 0,
        };
        let f = |n: &str, d: f32| env_s(n).and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(d);
        let mut s = Self {
            hdr: true,
            tonemap,
            exposure: f("STILWATER_EXPOSURE53", 1.0).clamp(0.25, 4.0),
            bloom: env_s("STILWATER_BLOOM53").as_deref() != Some("0"),
            bloom_strength: f("STILWATER_BLOOM53_K", 0.5).clamp(0.0, 1.0),
            grade,
            ssao: env_s("STILWATER_SSAO53").as_deref() == Some("1"),
            // fx64: filled by post64::init_from_env
            fx: false, aa: 0, sharpen: 0.0, bloom_threshold: 0.8, bloom_radius: 0.5, auto_exposure: false, ae_speed: 1.5, ae_strength: 0.6,
            saturation: 1.0, contrast: 1.0, vibrance: 0.0, temperature: 0.0, tint: 0.0, lift: [0.0; 3], gamma: [1.0; 3], gain: [1.0; 3],
            lut: 0, lut_strength: 1.0, vignette: 0.0, grain: 0.0, chromatic: 0.0, lens_dirt: 0.0, lens_flare: 0.0, godrays: 0.0,
            dof: 0, dof_strength: 0.5, dof_focus: 0.0, motion_blur: 0.0, ssao_quality: 1, ssr: 0.0, fog: 0.0, height_fog: 0.0,
            letterbox: 0, retro: 0, retro_strength: 1.0, preset: 0, sr2_filter: true, // fxmenu64: sr2_filter
        };
        // fx64: presets set the look53 fields too; explicit look53 env vars still win.
        let l53 = s;
        crate::post64::init_from_env(&mut s);
        if env_s("STILWATER_TONEMAP53").is_some() { s.tonemap = l53.tonemap; }
        if env_s("STILWATER_GRADE53").is_some() { s.grade = l53.grade; }
        if env_s("STILWATER_EXPOSURE53").is_some() { s.exposure = l53.exposure; }
        if env_s("STILWATER_BLOOM53").is_some() { s.bloom = l53.bloom; }
        if env_s("STILWATER_BLOOM53_K").is_some() { s.bloom_strength = l53.bloom_strength; }
        if env_s("STILWATER_BLOOM53_T").is_some() { s.bloom_threshold = bloom_threshold().0; }
        s
    }
}

impl Default for PostSettings {
    fn default() -> Self {
        Self::from_env()
    }
}

/// look53: STILWATER_HDR53=1 creates the float scene target + post pass (restart to change).
pub fn hdr53_on() -> bool {
    static V: OnceLock<bool> = OnceLock::new();
    // c54: env wins (=1 on, =0 off); unset -> the Graphics menu's saved HDR Lighting (set_menu_hdr before the renderer is made).
    *V.get_or_init(|| match env_s("STILWATER_HDR53").as_deref() { Some("1") => true, Some("0") => false, _ => MENU_HDR.load(std::sync::atomic::Ordering::Relaxed) || crate::post64::fx64_on() }) // fx64: pack on -> always (live toggles)
}

static MENU_HDR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// c54: Graphics menu "HDR Lighting" saved value; call before Renderer::new_* (read once).
pub fn set_menu_hdr(on: bool) {
    MENU_HDR.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Bloom threshold (linear scene value before exposure) + knee share; GUESSED, tuned by shots.
fn bloom_threshold() -> (f32, f32) {
    static V: OnceLock<(f32, f32)> = OnceLock::new();
    *V.get_or_init(|| {
        let f = |n: &str, d: f32| env_s(n).and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(d);
        (f("STILWATER_BLOOM53_T", 0.8).max(0.0), f("STILWATER_BLOOM53_KNEE", 0.5).clamp(0.01, 1.0))
    })
}

/// Bloom gain at strength 1 (share of the thresholded energy added back); STILWATER_BLOOM53_GAIN, GUESSED by shots.
fn bloom_gain() -> f32 {
    static V: OnceLock<f32> = OnceLock::new();
    *V.get_or_init(|| env_s("STILWATER_BLOOM53_GAIN").and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(0.6).clamp(0.0, 8.0))
}

/// [saturation, contrast, vignette, split tone], lift rgb, gain rgb.
fn grade_params(g: u8) -> ([f32; 4], [f32; 3], [f32; 3]) {
    match g {
        1 => ([1.22, 1.08, 0.12, 0.0], [0.0; 3], [1.0, 1.0, 1.0]),             // Vivid
        2 => ([0.92, 1.12, 0.28, 1.0], [0.0, 0.006, 0.012], [1.03, 1.0, 0.97]), // Cinematic (teal/orange)
        3 => ([0.72, 0.94, 0.10, 0.0], [0.02, 0.02, 0.025], [1.02, 1.0, 0.98]), // Muted
        // SR2 Style: SR2 PC common.vpp_pc time_of_day.xtbl Noon Tone_Mapping (READ, Codex s53-sr2_bloom53):
        // Tint 202/175/149 x1.1, Contrast 1.3, Saturation 0.5, Bleach_Bypass 0.5. Mapping to our grade GUESSED:
        // half-strength tint normalised to max 1, sat 0.5 -> 0.72 and contrast 1.3 -> 1.14 (bleach bypass keeps some colour).
        4 => ([0.72, 1.14, 0.15, 0.0], [0.0; 3], [1.0, 0.933, 0.869]),
        _ => ([1.0, 1.0, 0.0, 0.0], [0.0; 3], [1.0, 1.0, 1.0]),                 // Retail = identity
    }
}

/// look53: SSAO radius (m) / strength / max distance (m); STILWATER_SSAO53_R / _K / _D, GUESSED by shots.
fn ssao_params() -> [f32; 3] {
    static V: OnceLock<[f32; 3]> = OnceLock::new();
    *V.get_or_init(|| {
        let f = |n: &str, d: f32| env_s(n).and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(d);
        [f("STILWATER_SSAO53_R", 0.9).clamp(0.05, 5.0), f("STILWATER_SSAO53_K", 2.0).clamp(0.0, 4.0), f("STILWATER_SSAO53_D", 90.0).clamp(5.0, 1000.0)]
    })
}

const AO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

/// Size-dependent views + bind groups (rebuilt on resize).
pub(crate) struct Targets {
    hdr_view: wgpu::TextureView,
    mips: Vec<wgpu::TextureView>,
    ao_raw: wgpu::TextureView,
    ao_blur: wgpu::TextureView,
    g_down: Vec<wgpu::BindGroup>,
    g_up: Vec<wgpu::BindGroup>,
    g_comp: wgpu::BindGroup,
    g_blur: wgpu::BindGroup,
    g_ssao: wgpu::BindGroup,
}

pub(crate) struct Post53 {
    layout: wgpu::BindGroupLayout,
    ssao_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    ssao_uniform: wgpu::Buffer,
    down_first: wgpu::RenderPipeline,
    down: wgpu::RenderPipeline,
    up: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    ssao: wgpu::RenderPipeline,
    ao_blur: wgpu::RenderPipeline,
    t: Targets,
    pub(crate) settings: PostSettings,
    fx: Option<crate::post64::Post64>, // fx64
    sr2: crate::post64_sr2::Sr2Pass64, // sr2look64: SR2 retail bright pass + composite
}

fn make_tex_f(device: &wgpu::Device, label: &str, w: u32, h: u32, format: wgpu::TextureFormat) -> wgpu::TextureView {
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

fn make_tex(device: &wgpu::Device, label: &str, w: u32, h: u32) -> wgpu::TextureView {
    make_tex_f(device, label, w, h, HDR_FORMAT)
}

/// look53: the depth buffer needs TEXTURE_BINDING for SSAO when the post pass exists.
pub(crate) fn depth_usage() -> wgpu::TextureUsages {
    if hdr53_on() { wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING } else { wgpu::TextureUsages::RENDER_ATTACHMENT }
}

impl Post53 {
    pub(crate) fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat, width: u32, height: u32, depth: &wgpu::TextureView, samples: u32) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post53"),
            source: wgpu::ShaderSource::Wgsl(include_str!("post53.wgsl").into()),
        });
        let depth_t = if samples > 1 { "texture_depth_multisampled_2d" } else { "texture_depth_2d" };
        let ssao_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("post53 ssao"),
            source: wgpu::ShaderSource::Wgsl(include_str!("post53_ssao.wgsl").replace("DEPTH_T", depth_t).into()),
        });
        let tex_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let uniform_entry = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post53"),
            entries: &[
                tex_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                uniform_entry(2),
                tex_entry(3),
                tex_entry(4),
            ],
        });
        let ssao_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post53 ssao"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: samples > 1,
                    },
                    count: None,
                },
                uniform_entry(1),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post53 clamp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post53"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pl_ssao = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post53 ssao"),
            bind_group_layouts: &[Some(&ssao_layout)],
            immediate_size: 0,
        });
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
        let add = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::Zero, operation: wgpu::BlendOperation::Add },
        };
        let down_first = make("post53 down0", &shader, &pl, "fs_down_first", HDR_FORMAT, None);
        let down = make("post53 down", &shader, &pl, "fs_down", HDR_FORMAT, None);
        let up = make("post53 up", &shader, &pl, "fs_up", HDR_FORMAT, Some(add));
        let composite = make("post53 composite", &shader, &pl, "fs_composite", target_format, None);
        let ao_blur = make("post53 ao blur", &shader, &pl, "fs_aoblur", AO_FORMAT, None);
        let ssao = make("post53 ssao", &ssao_shader, &pl_ssao, "fs_ssao", AO_FORMAT, None);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("post53 uniform"),
            size: 80,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ssao_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("post53 ssao uniform"),
            size: 160,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let t = Self::targets(device, &layout, &ssao_layout, &sampler, &uniform, &ssao_uniform, width, height, depth);
        log::info!("look53: HDR scene target {:?} {}x{}, bloom levels {}, ssao depth {}", HDR_FORMAT, width, height, t.mips.len(), depth_t);
        let fx = if crate::post64::fx64_on() { // fx64
            let r = crate::post64::Look53Refs { layout: &layout, sampler: &sampler, uniform: &uniform, hdr: &t.hdr_view, mips: &t.mips, ao: &t.ao_blur };
            Some(crate::post64::Post64::new(device, &r, target_format, width, height, depth, samples))
        } else {
            None
        };
        Self { layout, ssao_layout, sampler, uniform, ssao_uniform, down_first, down, up, composite, ssao, ao_blur, t, settings: PostSettings::from_env(), fx, sr2: crate::post64_sr2::Sr2Pass64::new(device, &pl, target_format) } // sr2look64: sr2
    }

    #[allow(clippy::too_many_arguments)]
    fn targets(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        ssao_layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        uniform: &wgpu::Buffer,
        ssao_uniform: &wgpu::Buffer,
        width: u32,
        height: u32,
        depth: &wgpu::TextureView,
    ) -> Targets {
        let hdr_view = make_tex(device, "look53 hdr scene", width, height);
        let mut mips = Vec::new();
        let (mut w, mut h) = ((width / 2).max(1), (height / 2).max(1));
        while mips.len() < 6 && w >= 4 && h >= 4 {
            mips.push(make_tex(device, "look53 bloom", w, h));
            w /= 2;
            h /= 2;
        }
        let ao_raw = make_tex_f(device, "look53 ao", (width / 2).max(1), (height / 2).max(1), AO_FORMAT);
        let ao_blur = make_tex_f(device, "look53 ao blur", (width / 2).max(1), (height / 2).max(1), AO_FORMAT);
        let group = |src: &wgpu::TextureView, bloom: &wgpu::TextureView, ao: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("post53"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: uniform.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(bloom) },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(ao) },
                ],
            })
        };
        let g_down: Vec<_> = (0..mips.len()).map(|i| group(if i == 0 { &hdr_view } else { &mips[i - 1] }, &hdr_view, &ao_blur)).collect();
        // g_up[i]: draws level i+1 onto level i.
        let g_up: Vec<_> = (0..mips.len().saturating_sub(1)).map(|i| group(&mips[i + 1], &hdr_view, &ao_blur)).collect();
        let g_comp = group(&hdr_view, mips.first().unwrap_or(&hdr_view), &ao_blur);
        let g_blur = group(&ao_raw, &hdr_view, &ao_raw);
        let g_ssao = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post53 ssao"),
            layout: ssao_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(depth) },
                wgpu::BindGroupEntry { binding: 1, resource: ssao_uniform.as_entire_binding() },
            ],
        });
        Targets { hdr_view, mips, ao_raw, ao_blur, g_down, g_up, g_comp, g_blur, g_ssao }
    }

    pub(crate) fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32, depth: &wgpu::TextureView) {
        self.t = Self::targets(device, &self.layout, &self.ssao_layout, &self.sampler, &self.uniform, &self.ssao_uniform, width, height, depth);
        if let Some(fx) = &mut self.fx { // fx64
            let r = crate::post64::Look53Refs { layout: &self.layout, sampler: &self.sampler, uniform: &self.uniform, hdr: &self.t.hdr_view, mips: &self.t.mips, ao: &self.t.ao_blur };
            fx.resize(device, &r, width, height, depth);
        }
    }

    /// polish65 SR2FILTER65: the SR2 retail look only when the menu row 'SR2 Retail Filter' (settings.sr2_filter) is on
    /// (STILWATER_SR2FILTER65=0 = old: always while SR2 sets it).
    pub(crate) fn sr2_look(&self) -> Option<crate::post64_sr2::Sr2Look64> {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let gate = *ON.get_or_init(|| std::env::var("STILWATER_SR2FILTER65").map_or(true, |v| v.trim() != "0"));
        if gate && !self.settings.sr2_filter { return None; }
        crate::post64_sr2::current()
    } // polish65
    // fx64: accessors for post64.rs
    pub(crate) fn mips(&self) -> &[wgpu::TextureView] { &self.t.mips }
    pub(crate) fn g_down(&self, i: usize) -> &wgpu::BindGroup { &self.t.g_down[i] }
    pub(crate) fn g_up(&self, i: usize) -> &wgpu::BindGroup { &self.t.g_up[i] }
    pub(crate) fn g_up_len(&self) -> usize { self.t.g_up.len() }
    pub(crate) fn pipe_down_first(&self) -> &wgpu::RenderPipeline { if self.sr2_look().is_some() { &self.sr2.down_first } else { &self.down_first } } // sr2look64: SR2 bright pass
    pub(crate) fn pipe_down(&self) -> &wgpu::RenderPipeline { &self.down }
    /// fx64: the s64 pack runs this frame.
    fn fx_on(&self) -> bool { self.fx.is_some() && self.settings.fx }

    /// The world pass must STORE its depth (SSAO or a depth-reading fx64 effect).
    pub(crate) fn depth_needed(&self) -> bool {
        self.ssao_on() || (self.fx_on() && crate::post64::Post64::depth_needed(&self.settings))
    }

    /// The single-sample scene target (MSAA resolve target, or the colour attachment without MSAA).
    pub(crate) fn hdr_view(&self) -> &wgpu::TextureView {
        &self.t.hdr_view
    }

    /// 1.0 when the world shaders should skip their own shoulder (HDR lighting on).
    pub(crate) fn shader_hdr(&self) -> f32 {
        if self.sr2_look().is_some() { return 1.0; } // sr2look64: SR2 look tonemaps in post
        (self.settings.hdr && self.settings.tonemap != 0) as u8 as f32
    }

    /// SSAO this frame (the world pass must then STORE its depth).
    pub(crate) fn ssao_on(&self) -> bool {
        self.settings.ssao && ssao_params()[1] > 0.0
    }

    pub(crate) fn bloom_on(&self) -> bool {
        if let Some(l) = self.sr2_look() { return l.bloom > 0.0 && !self.t.mips.is_empty(); } // sr2look64
        self.settings.hdr && self.settings.tonemap != 0 && self.settings.bloom && self.settings.bloom_strength > 0.0 && !self.t.mips.is_empty()
    }

    /// SSAO + bloom chain + composite into `target`. `vp` = this frame's view-projection, `eye` = camera.
    pub(crate) fn encode(&self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, f: &crate::post64::Frame64, target_size: (u32, u32)) {
        let (vp, eye) = (f.vp, f.eye); // fx64: frame info
        let s = &self.settings;
        let fx = self.fx_on(); // fx64
        let mode = if s.hdr { s.tonemap.min(4) as f32 } else { 0.0 };
        // ACES lifts mid-grey (0.18 -> 0.27): scale so the old mid-tones stay put (GUESSED by shots).
        let base = match mode as u8 { 3 => 0.9, 4 => 1.25, _ => 1.0 };
        let mut bloom_k = if self.bloom_on() { bloom_gain() * s.bloom_strength / self.t.mips.len() as f32 } else { 0.0 };
        let (mut thr, knee) = bloom_threshold();
        if fx { // fx64: threshold + radius from the settings
            thr = s.bloom_threshold;
            if bloom_k > 0.0 { bloom_k = bloom_gain() * s.bloom_strength / crate::post64::radius_norm(s.bloom_radius, self.t.mips.len()); }
        }
        let (b, lift, gain) = grade_params(s.grade);
        let ssao = self.ssao_on();
        let u: [f32; 20] = [
            base * s.exposure, bloom_k, mode, thr,
            b[0], b[1], b[2], b[3],
            lift[0], lift[1], lift[2], 1.0,
            gain[0], gain[1], gain[2], knee,
            ssao as u8 as f32, (ssao && env_s("STILWATER_SSAO53_VIEW").as_deref() == Some("1")) as u8 as f32, 0.0, 0.0, // y: AO debug view
        ];
        let sr2 = self.sr2_look(); // sr2look64: SR2 retail look replaces the look53 uniform
        let u = match sr2 { Some(l) => l.uniform(if fx { crate::post64::radius_norm(s.bloom_radius, self.t.mips.len()) } else { self.t.mips.len() as f32 }, self.bloom_on(), ssao, u[17] > 0.5), None => u }; // sr2look64
        queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&u));
        let pass = |encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, load: bool, pipe: &wgpu::RenderPipeline, group: &wgpu::BindGroup| {
            let mut p = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("post53"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: if load { wgpu::LoadOp::Load } else { wgpu::LoadOp::Clear(wgpu::Color::WHITE) },
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            p.set_pipeline(pipe);
            p.set_bind_group(0, group, &[]);
            p.draw(0..3, 0..1);
        };
        if ssao {
            let [r, k, d] = ssao_params();
            let mut su = [0f32; 40];
            su[..16].copy_from_slice(&vp.to_cols_array());
            su[16..32].copy_from_slice(&vp.inverse().to_cols_array());
            su[32..36].copy_from_slice(&[r, k, d, if fx { crate::post64::SSAO_SAMPLES[(s.ssao_quality as usize).min(3)] } else { 0.0 }]); // fx64: w = samples
            su[36..40].copy_from_slice(&[eye.x, eye.y, eye.z, 0.0]);
            queue.write_buffer(&self.ssao_uniform, 0, bytemuck::cast_slice(&su));
            pass(encoder, &self.t.ao_raw, false, &self.ssao, &self.t.g_ssao);
            pass(encoder, &self.t.ao_blur, false, &self.ao_blur, &self.t.g_blur);
        }
        if fx { // fx64: the s64 pack does bloom + composite + AA + final
            if let Some(p64) = &self.fx { p64.encode(self, queue, encoder, target, f, target_size); }
            return;
        }
        if bloom_k > 0.0 || (sr2.is_some() && self.bloom_on()) { // sr2look64
            for i in 0..self.t.mips.len() {
                pass(encoder, &self.t.mips[i], false, if i == 0 { self.pipe_down_first() } else { &self.down }, &self.t.g_down[i]); // sr2look64: pipe_down_first
            }
            for i in (0..self.t.g_up.len()).rev() {
                pass(encoder, &self.t.mips[i], true, &self.up, &self.t.g_up[i]);
            }
        }
        pass(encoder, target, false, if sr2.is_some() { &self.sr2.composite } else { &self.composite }, &self.t.g_comp); // sr2look64
    }
}

#[cfg(test)]
mod tests {
    /// look53: GPU cost of the post pass alone at 1920x1080 / 4x MSAA depth
    /// (job: test -p sr-render look53_post_cost -- --ignored --nocapture).
    #[test]
    #[ignore]
    fn look53_post_cost() {
        unsafe { std::env::set_var("STILWATER_HDR53", "1") };
        let mut r = crate::Renderer::new_offscreen(1920, 1080, &crate::Options::default()).expect("renderer");
        let crate::Target::Offscreen { texture } = &r.target else { panic!("offscreen") };
        let view = texture.create_view(&Default::default());
        // Depth = geometry everywhere (worst case for SSAO: no sky early-out).
        {
            let mut e = r.device.create_command_encoder(&Default::default());
            let _ = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("look53 test depth"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &r.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.002), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            r.queue.submit([e.finish()]);
        }
        let eye = glam::Vec3::new(0.0, 2.0, 0.0);
        let vp = glam::Mat4::perspective_rh(1.0, 16.0 / 9.0, 1500.0, 0.1) * glam::Mat4::look_at_rh(eye, glam::Vec3::new(0.0, 1.0, -10.0), glam::Vec3::Y);
        for (name, bloom, ssao) in [("composite only", false, false), ("bloom", true, false), ("bloom+ssao", true, true), ("ssao", false, true)] {
            {
                let p = r.post53.as_mut().expect("post53");
                p.settings.bloom = bloom;
                p.settings.ssao = ssao;
            }
            let p = r.post53.as_ref().expect("post53");
            let run = |n: u32| {
                let t = std::time::Instant::now();
                for _ in 0..n {
                    let mut e = r.device.create_command_encoder(&Default::default());
                    let fr = crate::post64::Frame64 { vp, eye, sun_dir: glam::Vec3::new(0.3, 0.5, -0.8).normalize(), sun_col: glam::Vec3::ONE, fog_col: glam::Vec3::splat(0.5) };
                    p.encode(&r.queue, &mut e, &view, &fr, (1920, 1080));
                    r.queue.submit([e.finish()]);
                }
                let _ = r.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None });
                t.elapsed().as_secs_f64() * 1000.0 / n as f64
            };
            run(20);
            let ms = run(300);
            println!("look53 post cost 1920x1080 {name}: {ms:.3} ms/frame");
        }
    }
}
