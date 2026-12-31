// SPDX-License-Identifier: Apache-2.0
//! Runtime seams for the SR1 options menu.
//!
//! `frontend::Options` remains the persisted owner.  This module keeps the
//! application of those values in one small, testable place so menu changes
//! cannot silently become display-only settings.

use crate::frontend::Options;
use sr_render::Renderer;

/// The normalized display transfer used by the renderer.  The menu currently
/// stores both sliders as normalized values; their retail numeric endpoints
/// were not present in the recovered generated code.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplayOptions {
    pub brightness: f32,
    pub gamma: f32,
}

impl From<&Options> for DisplayOptions {
    fn from(o: &Options) -> Self {
        Self {
            brightness: finite_clamped(o.brightness, 0.5),
            gamma: finite_clamped(o.gamma, 0.5),
        }
    }
}

fn finite_clamped(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value.clamp(0.0, 1.0) } else { fallback }
}

/// Apply settings which have an engine-side consumer. Call once after
/// startup and again after an option row changes.
pub fn apply(renderer: &mut Renderer, hud: &mut sr_ui::Hud, options: &Options) {
    let display = DisplayOptions::from(options);
    renderer.set_display_options(display.brightness, display.gamma);
    hud.config.map_rotates = options.minimap_rotate;
    if gfx53_on() { // gfx53
        let g = options.gfx;
        sr_render::water118::set_enhanced(g.water != 0); // water118: Options > Graphics > Water
        sr_render::clouds146::set_enhanced(g.clouds != 0); // sky146: Options > Graphics > Clouds
        crate::blood176::GORE.store(g.gore, std::sync::atomic::Ordering::Relaxed); // blood176: Options > Graphics > Gore
        *GFX.lock().unwrap_or_else(|e| e.into_inner()) = g;
        let env_debug = std::env::var("STILWATER_HUD_DEBUG").as_deref() == Ok("1");
        hud.config.show_debug = env_debug || g.fps_counter == 2;
        hud.config.show_fps = g.fps_counter == 1;
        POST_AVAILABLE.store(renderer.post_available(), std::sync::atomic::Ordering::Relaxed);
    }
}

// ---------------------------------------------------------------------------
// gfx53: GRAPHICS SETTINGS page (pause / main menu Options > Graphics).
// One struct for every graphics option (look53 post effects included), kept in
// `frontend::Options::gfx`, persisted as gfx_* keys in options.txt. Every field
// is an index into the static label tables below so the menu rows can use
// `RowKind::Choice(&'static str)`. Defaults reproduce the pre-gfx53 engine
// exactly (vsync off, no limiter, MSAA 4x, 2048 shadows to 420 m, 700 m world).
// STILWATER_GFX53=0 = old menu (no Graphics page, nothing here is applied).
// ---------------------------------------------------------------------------

/// gfx53: new graphics page (OPT-IN STILWATER_GFX53=1 until qa53 GREEN, then default ON with =0 = old menu).
pub fn gfx53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_GFX53").is_ok_and(|v| v.trim() == "0")) // c54: DEFAULT ON (=0 old menu)
}

pub const WINDOW_LABELS: [&str; 3] = ["Windowed", "Borderless", "Fullscreen"];
pub const FPS_LIMIT_LABELS: [&str; 6] = ["Off", "30", "60", "120", "144", "240"];
pub const FPS_LIMIT_VALUES: [f32; 6] = [0.0, 30.0, 60.0, 120.0, 144.0, 240.0];
pub const MSAA_LABELS: [&str; 2] = ["Off", "4x"];
pub const SHADOW_LABELS: [&str; 4] = ["Off", "Low", "High", "Ultra"];
/// Shadow map texels per cascade for SHADOW_LABELS (index 0 = shadows off).
pub const SHADOW_MAP_SIZES: [u32; 4] = [2048, 1024, 2048, 4096];
pub const SHADOW_DIST_LABELS: [&str; 4] = ["150 m", "250 m", "420 m", "600 m"];
pub const SHADOW_DIST_VALUES: [f32; 4] = [150.0, 250.0, 420.0, 600.0];
pub const DRAW_WORLD_LABELS: [&str; 4] = ["Low", "Medium", "High", "Ultra"];
/// Streaming radius (m) per world draw distance (700 = engine default since flow11).
pub const DRAW_WORLD_RADIUS: [f32; 4] = [450.0, 700.0, 1000.0, 1500.0];
/// Small-object cull ratio per world draw distance (0.004 = `--detail` default).
pub const DRAW_WORLD_DETAIL: [f32; 4] = [0.007, 0.004, 0.003, 0.002];
pub const DRAW_CARS_LABELS: [&str; 4] = ["60 m", "100 m", "160 m", "Max"];
pub const DRAW_PEDS_LABELS: [&str; 4] = ["35 m", "60 m", "90 m", "Max"];
pub const DRAW_CARS_VALUES: [f32; 4] = [60.0, 100.0, 160.0, f32::INFINITY];
pub const DRAW_PEDS_VALUES: [f32; 4] = [35.0, 60.0, 90.0, f32::INFINITY];
pub const DENSITY_LABELS: [&str; 6] = ["25%", "50%", "75%", "100%", "125%", "150%"];
pub const DENSITY_VALUES: [f32; 6] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5];
pub const FOV_LABELS: [&str; 9] = ["50", "55", "60", "65", "70", "75", "80", "85", "90"];
pub const CAM_DIST_LABELS: [&str; 6] = ["80%", "90%", "100%", "115%", "130%", "150%"];
pub const CAM_DIST_VALUES: [f32; 6] = [0.8, 0.9, 1.0, 1.15, 1.3, 1.5];
pub const FPS_COUNTER_LABELS: [&str; 3] = ["Off", "FPS", "Detailed"]; // settings70: was Off / On / Detailed
// gfx53 x look53: post-process rows (sr_render::PostSettings, post53.rs names).
pub const ONOFF_LABELS: [&str; 2] = ["Off", "On"];
pub const EXPOSURE_LABELS: [&str; 5] = ["-1 EV", "-0.5 EV", "0 EV", "+0.5 EV", "+1 EV"];
pub const EXPOSURE_VALUES: [f32; 5] = [0.5, 0.707, 1.0, 1.414, 2.0];
pub const BLOOM_LABELS: [&str; 4] = ["Off", "Low", "Medium", "High"];
pub const BLOOM_VALUES: [f32; 4] = [0.0, 0.25, 0.5, 0.8];
/// water118: Water row (#30). 0 = Retail (today's look), 1 = Enhanced (default).
pub const WATER_LABELS: [&str; 2] = ["Retail", "Enhanced"];
/// sky146: Clouds row (#253). 0 = Retail (today's sky, default), 1 = Enhanced (volumetric moving clouds).
pub const CLOUDS_LABELS: [&str; 2] = ["Retail", "Enhanced"];
/// blood176: Gore row (#262). 1 = Retail (default).
pub const GORE_LABELS: [&str; 3] = ["Off", "Retail", "Extra"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GfxSettings {
    /// 0 windowed, 1 borderless fullscreen, 2 exclusive fullscreen. Live.
    pub window: u8,
    /// Present with vsync. Live (surface reconfigure). Default off = uncapped.
    pub vsync: bool,
    /// Optional frame limiter index into FPS_LIMIT_VALUES; 0 = off (default, never cap by default). Live.
    pub fps_limit: u8,
    /// 0 off, 1 = 4x. Restart required (pipelines are built for the sample count).
    pub msaa: u8,
    /// SHADOW_LABELS index. Off is live; map size needs a restart.
    pub shadows: u8,
    /// SHADOW_DIST_VALUES index. Live.
    pub shadow_dist: u8,
    /// DRAW_WORLD_* index. Live (streaming radius + small-object cull).
    pub draw_world: u8,
    /// DRAW_CARS_VALUES index (traffic + parked cars drawn within). Live.
    pub draw_cars: u8,
    /// DRAW_PEDS_VALUES index (crowd drawn within). Live.
    pub draw_peds: u8,
    /// DENSITY_VALUES index. Live (spawning follows the new target).
    pub traffic: u8,
    /// DENSITY_VALUES index. Applies on the next crowd re-target (new district / time band).
    pub crowd: u8,
    /// FOV_LABELS index; vertical degrees on foot (60 = retail on-foot FOV, offset applied to every gameplay camera). Live.
    pub fov: u8,
    /// CAM_DIST_VALUES index (on-foot follow distance scale). Live.
    pub cam_dist: u8,
    /// 0 off, 1 FPS only, 2 full debug line. Live.
    pub fps_counter: u8,
    /// look53 HDR lighting + tonemap. Live when the renderer has the HDR target (STILWATER_HDR53=1 at start), else restart.
    pub hdr: bool,
    /// sr_render::post53::TONEMAP_NAMES index (2 Filmic = look53 default). Live.
    pub tonemap: u8,
    /// EXPOSURE_VALUES index. Live.
    pub exposure: u8,
    /// BLOOM_VALUES index (0 = off). Live.
    pub bloom: u8,
    /// sr_render::post53::GRADE_NAMES index. Live.
    pub grade: u8,
    /// look53 SSAO (when implemented). Live.
    pub ssao: bool,
    // gfxmenu64 / fxmenu64: VISUALS menu looks, one per game. preset = sr_render::post64::LOOK_PRESETS index or PRESET_CUSTOM.
    pub preset: u8,
    /// fxmenu64: per-field overrides on top of the preset (FX_FIELDS order; FX_UNSET = follow the preset).
    pub fxv: [f32; FXN],
    pub preset_sr2: u8,
    pub fxv_sr2: [f32; FXN],
    /// fxmenu64: apply SR2's look (set by the app from the running game; never saved).
    pub sr2: bool,
    /// water118: WATER_LABELS index (1 = Enhanced, default). Live.
    pub water: u8,
    /// sky146: CLOUDS_LABELS index (0 = Retail, default). Live.
    pub clouds: u8,
    /// blood176: GORE_LABELS index (1 = Retail, default). Live.
    pub gore: u8,
}

impl GfxSettings {
    /// Pre-gfx53 engine behaviour; post rows = look53 PostSettings defaults.
    pub const DEFAULT: Self = Self { window: 0, vsync: false, fps_limit: 0, msaa: 1, shadows: 2, shadow_dist: 2, draw_world: 1, draw_cars: 3, draw_peds: 3, traffic: 3, crowd: 3, fov: 2, cam_dist: 2, fps_counter: 0, hdr: false, tonemap: 2, exposure: 2, bloom: 2, grade: 0, ssao: false, preset: SR1_DEFAULT_PRESET, fxv: [FX_UNSET; FXN], preset_sr2: SR2_DEFAULT_PRESET, fxv_sr2: [FX_UNSET; FXN], sr2: false, water: 1, clouds: 0, gore: 1 }; // fxmenu64 // water118: water // sky146: clouds

    /// Did any post-process row change between `self` and `o`?
    pub fn post_differs(&self, o: &Self) -> bool {
        (self.hdr, self.tonemap, self.exposure, self.bloom, self.grade, self.ssao) != (o.hdr, o.tonemap, o.exposure, o.bloom, o.grade, o.ssao)
            || (self.preset, self.fxv, self.preset_sr2, self.fxv_sr2, self.sr2) != (o.preset, o.fxv, o.preset_sr2, o.fxv_sr2, o.sr2) // fxmenu64
    }

    /// The menu post rows on top of `base` (renderer's current settings).
    pub fn post_settings(&self, base: sr_render::PostSettings) -> sr_render::PostSettings { // grade86: mut moved below
        if gfxmenu64_on() { return self.look_post(self.sr2, base); } // fxmenu64: the VISUALS menu owns every post field
        let mut base = crate::sr2_grade86::menu_base(self.sr2, base, |b| self.look_post(true, b)); // grade86: SR2 = its own look preset (gfx_sr2_preset, SR2 Retail) under the old rows, SR1 keeps its base
        base.hdr = self.hdr;
        base.tonemap = self.tonemap.min(sr_render::post53::TONEMAP_NAMES.len() as u8 - 1);
        base.exposure = pick(&EXPOSURE_VALUES, self.exposure);
        base.bloom = self.bloom != 0;
        base.bloom_strength = pick(&BLOOM_VALUES, self.bloom);
        base.grade = self.grade.min(sr_render::post53::GRADE_NAMES.len() as u8 - 1);
        base.ssao = self.ssao;
        base
    }
}

impl Default for GfxSettings {
    fn default() -> Self {
        Self::DEFAULT
    }
}

fn pick<T: Copy>(table: &[T], i: u8) -> T {
    table[(i as usize).min(table.len() - 1)]
}

impl GfxSettings {
    pub fn fps_cap(&self) -> f32 { pick(&FPS_LIMIT_VALUES, self.fps_limit) }
    pub fn msaa_samples(&self) -> u32 { if self.msaa == 0 { 1 } else { 4 } }
    pub fn shadows_on(&self) -> bool { self.shadows != 0 }
    pub fn shadow_map_size(&self) -> u32 { pick(&SHADOW_MAP_SIZES, self.shadows) }
    pub fn shadow_distance(&self) -> f32 { pick(&SHADOW_DIST_VALUES, self.shadow_dist) }
    pub fn world_radius(&self) -> f32 { pick(&DRAW_WORLD_RADIUS, self.draw_world) }
    pub fn world_detail(&self) -> f32 { pick(&DRAW_WORLD_DETAIL, self.draw_world) }
    pub fn car_draw_distance(&self) -> f32 { pick(&DRAW_CARS_VALUES, self.draw_cars) }
    pub fn ped_draw_distance(&self) -> f32 { pick(&DRAW_PEDS_VALUES, self.draw_peds) }
    pub fn traffic_scale(&self) -> f32 { pick(&DENSITY_VALUES, self.traffic) }
    pub fn crowd_scale(&self) -> f32 { pick(&DENSITY_VALUES, self.crowd) }
    /// Degrees added to every gameplay camera's FOV (0 at the default 60).
    pub fn fov_offset(&self) -> f32 { (self.fov.min(FOV_LABELS.len() as u8 - 1) as f32) * 5.0 + 50.0 - 60.0 }
    pub fn cam_dist_scale(&self) -> f32 { pick(&CAM_DIST_VALUES, self.cam_dist) }

    /// Parse one options.txt line; true if the key belonged to this struct.
    pub fn parse_kv(&mut self, k: &str, v: &str) -> bool {
        let n = |max: usize| v.trim().parse::<i64>().ok().map(|x| x.clamp(0, max as i64 - 1) as u8);
        match k {
            "gfx_window" => { if let Some(x) = n(WINDOW_LABELS.len()) { self.window = x } }
            "gfx_vsync" => self.vsync = v == "1" || v.eq_ignore_ascii_case("true"),
            "gfx_fps_limit" => { if let Some(x) = n(FPS_LIMIT_LABELS.len()) { self.fps_limit = x } }
            "gfx_msaa" => { if let Some(x) = n(MSAA_LABELS.len()) { self.msaa = x } }
            "gfx_shadows" => { if let Some(x) = n(SHADOW_LABELS.len()) { self.shadows = x } }
            "gfx_shadow_dist" => { if let Some(x) = n(SHADOW_DIST_LABELS.len()) { self.shadow_dist = x } }
            "gfx_draw_world" => { if let Some(x) = n(DRAW_WORLD_LABELS.len()) { self.draw_world = x } }
            "gfx_draw_cars" => { if let Some(x) = n(DRAW_CARS_LABELS.len()) { self.draw_cars = x } }
            "gfx_draw_peds" => { if let Some(x) = n(DRAW_PEDS_LABELS.len()) { self.draw_peds = x } }
            "gfx_traffic" => { if let Some(x) = n(DENSITY_LABELS.len()) { self.traffic = x } }
            "gfx_crowd" => { if let Some(x) = n(DENSITY_LABELS.len()) { self.crowd = x } }
            "gfx_fov" => { if let Some(x) = n(FOV_LABELS.len()) { self.fov = x } }
            "gfx_cam_dist" => { if let Some(x) = n(CAM_DIST_LABELS.len()) { self.cam_dist = x } }
            "gfx_fps_counter" => { if let Some(x) = n(FPS_COUNTER_LABELS.len()) { self.fps_counter = x } }
            "gfx_hdr" => self.hdr = v == "1" || v.eq_ignore_ascii_case("true"),
            "gfx_tonemap" => { if let Some(x) = n(sr_render::post53::TONEMAP_NAMES.len()) { self.tonemap = x } }
            "gfx_exposure" => { if let Some(x) = n(EXPOSURE_LABELS.len()) { self.exposure = x } }
            "gfx_bloom" => { if let Some(x) = n(BLOOM_LABELS.len()) { self.bloom = x } }
            "gfx_grade" => { if let Some(x) = n(sr_render::post53::GRADE_NAMES.len()) { self.grade = x } }
            "gfx_ssao" => self.ssao = v == "1" || v.eq_ignore_ascii_case("true"),
            "gfx_water" => { if let Some(x) = n(WATER_LABELS.len()) { self.water = x } } // water118
            "gfx_clouds" => { if let Some(x) = n(CLOUDS_LABELS.len()) { self.clouds = x } } // sky146
            "gfx_gore" => { if let Some(x) = n(GORE_LABELS.len()) { self.gore = x } } // blood176
            k if k.starts_with("gfx_") => return self.parse_kv64(k, v), // gfxmenu64
            _ => return false,
        }
        true
    }

    /// options.txt lines for this struct (appended by `Options::save`).
    pub fn save_lines(&self) -> String {
        format!(
            "gfx_window={}\ngfx_vsync={}\ngfx_fps_limit={}\ngfx_msaa={}\ngfx_shadows={}\ngfx_shadow_dist={}\ngfx_draw_world={}\ngfx_draw_cars={}\ngfx_draw_peds={}\ngfx_traffic={}\ngfx_crowd={}\ngfx_fov={}\ngfx_cam_dist={}\ngfx_fps_counter={}\ngfx_hdr={}\ngfx_tonemap={}\ngfx_exposure={}\ngfx_bloom={}\ngfx_grade={}\ngfx_ssao={}\n",
            self.window, u8::from(self.vsync), self.fps_limit, self.msaa, self.shadows, self.shadow_dist, self.draw_world,
            self.draw_cars, self.draw_peds, self.traffic, self.crowd, self.fov, self.cam_dist, self.fps_counter,
            u8::from(self.hdr), self.tonemap, self.exposure, self.bloom, self.grade, u8::from(self.ssao)
        ) + &format!("gfx_water={}\ngfx_clouds={}\ngfx_gore={}\n", self.water, self.clouds, self.gore) /* sky146 */ + &self.save_lines64() // gfxmenu64 // water118
    }
}

/// gfx53: the live graphics settings for engine consumers outside the frontend
/// (camera, crowd, traffic). Defaults until `apply` runs; frozen at defaults
/// when STILWATER_GFX53=0.
static GFX: std::sync::Mutex<GfxSettings> = std::sync::Mutex::new(GfxSettings::DEFAULT);
/// gfx53: renderer has look53's HDR target + post pass (set by `apply`).
static POST_AVAILABLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn gfx() -> GfxSettings {
    *GFX.lock().unwrap_or_else(|e| e.into_inner())
}

/// gfx53: Graphics page rows, in order (frontend builds rows from this table;
/// `gfx_adjust` dispatches on the same labels, so inserting a row cannot
/// shift another row's handler). "Restore Defaults" is appended by frontend.
pub const GFX_ROWS: &[&str] = &[
    "Resolution", "Window Mode", "VSync", "Frame Limit", "Anti-Aliasing",
    "Shadow Quality", "Shadow Distance", "World Detail Distance", "Vehicle Draw Distance", "Pedestrian Draw Distance",
    "Traffic Density", "Crowd Density", "Field of View", "Camera Distance", "FPS Counter",
    "Brightness", "Gamma",
    "HDR Lighting", "Tonemapping", "Exposure", "Bloom", "Color Grading", "Ambient Occlusion",
    "Water", // water118
    "Clouds", // sky146
    "Gore", // blood176
];

/// gfx53: one-line help under the panel for the selected row.
pub fn gfx_help(label: &str) -> &'static str {
    match label {
        "Resolution" => "Window size. Current keeps the size the game started with.",
        "Window Mode" => "Windowed, borderless fullscreen or exclusive fullscreen.",
        "VSync" => "Sync frames to the monitor refresh. Off = uncapped frame rate.",
        "Frame Limit" => "Optional frame rate cap. Off by default (never capped).",
        "Anti-Aliasing" => "4x multisampling smooths edges. Needs a restart.",
        "Shadow Quality" => "Sun and moon shadow map resolution. Off applies at once, sizes need a restart.",
        "Shadow Distance" => "How far from the camera shadows are drawn.",
        "World Detail Distance" => "City streaming radius and small-object detail. Ultra needs more than 8 GB of video memory.",
        "Vehicle Draw Distance" => "Traffic and parked cars are drawn up to this distance.",
        "Pedestrian Draw Distance" => "Pedestrians are drawn up to this distance.",
        "Traffic Density" => "Number of cars on the road (100% = retail).",
        "Crowd Density" => "Number of pedestrians (100% = retail). Applies as you move to a new area.",
        "Field of View" => "Camera field of view on foot (60 = retail); vehicles widen by the same amount.",
        "Camera Distance" => "How far the camera follows behind the player on foot.",
        "FPS Counter" => "Frame rate overlay: FPS, or Detailed (frame times, 1% low, graph). F1 cycles it in game; position and size under ADVANCED > INTERFACE.", // settings70
        "Brightness" | "Gamma" => "Display brightness and gamma.",
        "HDR Lighting" => "High dynamic range lighting with filmic tonemapping, bloom and grading.",
        "Tonemapping" => "How bright highlights roll off (HDR Lighting on).",
        "Exposure" => "Overall scene exposure (HDR Lighting on).",
        "Bloom" => "Glow around lamps, neon, headlights and the sun (HDR Lighting on).",
        "Color Grading" => "Colour look preset (HDR Lighting on).",
        "Ambient Occlusion" => "Soft contact shadows in corners and under objects (HDR Lighting on).",
        "Water" => "Enhanced: animated waves, sun glints, clean sky reflections. Retail: the original flat water look.", // water118
        "Clouds" => "Enhanced: big moving clouds lit by the sun, sunset and moon. Retail: the original sky.", // sky146
        "Gore" => "Retail: the original blood. Off: no blood. Extra: blood pools, splats on walls and streets, car hits.", // blood176
        "Restore Defaults" => "Reset every graphics setting.",
        _ => "",
    }
}

/// grade91: help line that depends on the row's value (Color Grading in SR2 says what the selected choice does).
pub fn gfx_help91(label: &str, g: &GfxSettings) -> &'static str {
    if label == "Color Grading" && let Some(h) = crate::sr2_grade86::help91(g.grade) { return h; } // grade91
    gfx_help(label)
}

static STARTUP: std::sync::OnceLock<GfxSettings> = std::sync::OnceLock::new();

/// gfx53: remember the settings the renderer was created with (restart-required rows compare to these).
pub fn note_startup(g: GfxSettings) {
    let _ = STARTUP.set(g);
}

/// gfx53: does this row's current value differ from what the running renderer was built with?
pub fn gfx_restart_pending(label: &str, g: &GfxSettings) -> bool {
    let Some(s) = STARTUP.get() else { return false };
    match label {
        "Anti-Aliasing" => s.msaa_samples() != g.msaa_samples(),
        "Shadow Quality" => g.shadows_on() && s.shadow_map_size() != g.shadow_map_size(),
        "HDR Lighting" => g.hdr && !POST_AVAILABLE.load(std::sync::atomic::Ordering::Relaxed),
        _ => false,
    }
}

/// gfx53: left/right on Graphics row `row` (index into GFX_ROWS).
pub fn gfx_adjust(o: &mut Options, row: usize, d: i32) {
    fn cyc(v: &mut u8, n: usize, d: i32) { *v = (*v as i32 + d).rem_euclid(n as i32) as u8; }
    fn clampd(v: &mut u8, n: usize, d: i32) { *v = (*v as i32 + d).clamp(0, n as i32 - 1) as u8; }
    let g = &mut o.gfx;
    match GFX_ROWS.get(row).copied().unwrap_or("") {
        "Resolution" => o.resolution = crate::frontend::resolution_step(o.resolution, d),
        "Window Mode" => cyc(&mut g.window, WINDOW_LABELS.len(), d),
        "VSync" => g.vsync = !g.vsync,
        "Frame Limit" => cyc(&mut g.fps_limit, FPS_LIMIT_LABELS.len(), d),
        "Anti-Aliasing" => cyc(&mut g.msaa, MSAA_LABELS.len(), d),
        "Shadow Quality" => cyc(&mut g.shadows, SHADOW_LABELS.len(), d),
        "Shadow Distance" => clampd(&mut g.shadow_dist, SHADOW_DIST_LABELS.len(), d),
        "World Detail Distance" => clampd(&mut g.draw_world, DRAW_WORLD_LABELS.len(), d),
        "Vehicle Draw Distance" => clampd(&mut g.draw_cars, DRAW_CARS_LABELS.len(), d),
        "Pedestrian Draw Distance" => clampd(&mut g.draw_peds, DRAW_PEDS_LABELS.len(), d),
        "Traffic Density" => clampd(&mut g.traffic, DENSITY_LABELS.len(), d),
        "Crowd Density" => clampd(&mut g.crowd, DENSITY_LABELS.len(), d),
        "Field of View" => clampd(&mut g.fov, FOV_LABELS.len(), d),
        "Camera Distance" => clampd(&mut g.cam_dist, CAM_DIST_LABELS.len(), d),
        "FPS Counter" => cyc(&mut g.fps_counter, FPS_COUNTER_LABELS.len(), d),
        "Brightness" => o.brightness = (o.brightness + d as f32 * 0.1).clamp(0.0, 1.0),
        "Gamma" => o.gamma = (o.gamma + d as f32 * 0.1).clamp(0.0, 1.0),
        "HDR Lighting" => g.hdr = !g.hdr,
        "Tonemapping" => cyc(&mut g.tonemap, sr_render::post53::TONEMAP_NAMES.len(), d),
        "Exposure" => clampd(&mut g.exposure, EXPOSURE_LABELS.len(), d),
        "Bloom" => clampd(&mut g.bloom, BLOOM_LABELS.len(), d),
        "Color Grading" => cyc(&mut g.grade, sr_render::post53::GRADE_NAMES.len(), d),
        "Ambient Occlusion" => g.ssao = !g.ssao,
        "Water" => cyc(&mut g.water, WATER_LABELS.len(), d), // water118
        "Clouds" => cyc(&mut g.clouds, CLOUDS_LABELS.len(), d), // sky146
        "Gore" => cyc(&mut g.gore, GORE_LABELS.len(), d), // blood176
        _ => {}
    }
}

/// gfx53: the value shown for a Choice row (None = slider row / unknown).
pub fn gfx_value(o: &Options, label: &str) -> Option<&'static str> {
    let g = &o.gfx;
    let p = |t: &'static [&'static str], i: u8| t[(i as usize).min(t.len() - 1)];
    Some(match label {
        "Resolution" => crate::frontend::RESOLUTION_LABELS[(o.resolution as usize).min(crate::frontend::RESOLUTION_LABELS.len() - 1)],
        "Window Mode" => p(&WINDOW_LABELS, g.window),
        "VSync" => if g.vsync { "On" } else { "Off" },
        "Frame Limit" => p(&FPS_LIMIT_LABELS, g.fps_limit),
        "Anti-Aliasing" => p(&MSAA_LABELS, g.msaa),
        "Shadow Quality" => p(&SHADOW_LABELS, g.shadows),
        "Shadow Distance" => p(&SHADOW_DIST_LABELS, g.shadow_dist),
        "World Detail Distance" => p(&DRAW_WORLD_LABELS, g.draw_world),
        "Vehicle Draw Distance" => p(&DRAW_CARS_LABELS, g.draw_cars),
        "Pedestrian Draw Distance" => p(&DRAW_PEDS_LABELS, g.draw_peds),
        "Traffic Density" => p(&DENSITY_LABELS, g.traffic),
        "Crowd Density" => p(&DENSITY_LABELS, g.crowd),
        "Field of View" => p(&FOV_LABELS, g.fov),
        "Camera Distance" => p(&CAM_DIST_LABELS, g.cam_dist),
        "FPS Counter" => p(&FPS_COUNTER_LABELS, g.fps_counter),
        "HDR Lighting" => p(&ONOFF_LABELS, u8::from(g.hdr)),
        "Tonemapping" => p(&sr_render::post53::TONEMAP_NAMES, g.tonemap),
        "Exposure" => p(&EXPOSURE_LABELS, g.exposure),
        "Bloom" => p(&BLOOM_LABELS, g.bloom),
        "Color Grading" => crate::sr2_grade86::label91(g.grade).unwrap_or_else(|| p(&sr_render::post53::GRADE_NAMES, g.grade)), // grade91: SR2 labels
        "Ambient Occlusion" => p(&ONOFF_LABELS, u8::from(g.ssao)),
        "Water" => p(&WATER_LABELS, g.water), // water118
        "Clouds" => p(&CLOUDS_LABELS, g.clouds), // sky146
        "Gore" => p(&GORE_LABELS, g.gore), // blood176
        _ => return None,
    })
}

/// gfx53 QA: STILWATER_GFX53_QA="3:esc 4:pr 5:pr ..." = menu keys at wall-clock seconds after the first frame
/// (esc = open the pause menu; up/down/left/right/pl/pr/ok/back = MenuKey). Drives the real menu path in harness runs.
pub fn gfx53_qa_due(dt: f32) -> Vec<String> {
    struct Q { t: f32, list: Vec<(f32, String)> }
    static QA: std::sync::Mutex<Option<Q>> = std::sync::Mutex::new(None);
    let mut g = QA.lock().unwrap_or_else(|e| e.into_inner());
    let q = g.get_or_insert_with(|| Q {
        t: 0.0,
        list: std::env::var("STILWATER_GFX53_QA").unwrap_or_default().split_whitespace()
            .filter_map(|e| e.split_once(':')).filter_map(|(t, k)| Some((t.parse::<f32>().ok()?, k.to_ascii_lowercase()))).collect(),
    });
    if q.list.is_empty() { return Vec::new(); }
    q.t += dt.max(0.0);
    let now = q.t;
    let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut q.list).into_iter().partition(|(t, _)| *t <= now);
    q.list = rest;
    due.into_iter().map(|(_, k)| k).collect()
}

// ---------------------------------------------------------------------------
// gfxmenu64: VISUALS menu (pause OPTIONS > GRAPHICS and main menu Options > Graphics) - pages
// PRESETS / POST FX / LIGHTING / DISPLAY, a look preset row (touching any look row -> Custom), help
// line per row, live preview over the paused game. STILWATER_GFXMENU64=0 = the old single gfx53 page.
// Look values are menu indices; post64() pushes the ones sr_render::PostSettings has today (fx64 adds
// fields on the COORD64 board -> one line each there). Rows of not-yet-wired effects are hidden
// (row_live64), so the menu never shows a row that does nothing.
// ---------------------------------------------------------------------------

/// gfxmenu64: paged VISUALS menu (default ON once verified; =0 = old gfx53 page).
pub fn gfxmenu64_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| gfx53_on() && std::env::var("STILWATER_GFXMENU64").map_or(GFXMENU64_DEFAULT, |v| v.trim() != "0"))
}
const GFXMENU64_DEFAULT: bool = false; // fxmenu64: flip after the SR1+SR2 menu shots // gfxmenu64: flips to true once verified (board BIG line)

pub const PAGES64: [&str; 4] = ["PRESETS", "POST FX", "LIGHTING & WORLD", "DISPLAY"];
/// One-line page description under the tab bar.
pub const PAGE_HELP64: [&str; 4] = [
    "Pick a complete look in one go, then fine-tune it on the other pages.",
    "Post-processing: tone, bloom, colour and lens effects.",
    "Lighting, shadows, fog and how far the world is drawn.",
    "Window, frame rate, field of view and on-screen info.",
];

/// fxmenu64: look presets = sr_render::post64::LOOK_PRESETS (+ Custom). Default per game: SR1 "Stilwater",
/// SR2 "SR2 Retail" (sr2look64's retail SR2 filter + the pack).
pub const PRESET_CUSTOM: u8 = sr_render::post64::PRESET_CUSTOM;
pub const SR1_DEFAULT_PRESET: u8 = 0;
pub const SR2_DEFAULT_PRESET: u8 = 8;
pub const PRESET_HELP64: [&str; 12] = [
    "Stilwater: filmic tone, soft bloom, gentle sharpening, sun shafts and cutscene depth of field.",
    "The original look: retail tone curve, no bloom, no extra effects.",
    "Punchy colours, warm light, lens flare and crisp detail.",
    "Movie look: teal and orange grade, wide bloom, grain, lens dirt, letterboxed cutscenes.",
    "Black and white crime drama: hard contrast, heavy vignette and grain.",
    "Miami nights: pink highlights, cyan shadows, big soft glow and sunset haze.",
    "Bleach-bypass street grit: desaturated, harsh, grainy.",
    "Modern remaster: AgX tone, eye adaptation, wet-street reflections, sun shafts, height fog.",
    "Saints Row 2 as it shipped: retail SR2 time-of-day colour filter and HDR bloom.",
    "Saints Row 1 as it shipped: retail tone curve, no post-processing.",
    "Old CRT television: scanlines, curvature and bleed.",
    "PlayStation 2 era: low colour depth, soft output.",
];

/// fxmenu64: PostSettings fields the menu stores (sr_render::post64 set_field/get_field names). Order = GfxSettings::fxv.
pub const FX_FIELDS: [&str; FXN] = [
    "fx", "hdr", "tonemap", "exposure", "bloom", "bloom_strength", "grade", "ssao", "aa", "sharpen", "bloom_threshold", "bloom_radius",
    "auto_exposure", "ae_speed", "ae_strength", "saturation", "contrast", "vibrance", "temperature", "tint", "lift", "gamma", "gain", "lut",
    "lut_strength", "vignette", "grain", "chromatic", "lens_dirt", "lens_flare", "godrays", "dof", "dof_strength", "dof_focus", "motion_blur",
    "ssao_quality", "ssr", "fog", "height_fog", "letterbox", "retro", "retro_strength", "sr2_filter",
];
pub const FXN: usize = 43;
/// fxmenu64: fxv value meaning "follow the preset".
pub const FX_UNSET: f32 = -1.0e9;
/// fxmenu64: player preferences, kept when a preset is picked and never switch the look to Custom.
fn fx_pref(field: &str) -> bool {
    matches!(field, "fx" | "aa" | "ssao_quality" | "motion_blur" | "dof_focus" | "sr2_filter")
}
fn fx_index(field: &str) -> Option<usize> {
    FX_FIELDS.iter().position(|f| *f == field)
}

/// fxmenu64: how a VISUALS row edits its PostSettings field.
#[derive(Clone, Copy, Debug)]
pub enum FxKind {
    OnOff,
    Names(&'static [&'static str]),
    /// min, max, step, value shown as percent (x100) when true
    Range(f32, f32, f32, bool),
}
pub struct FxRow {
    pub label: &'static str,
    pub field: &'static str,
    pub kind: FxKind,
    pub help: &'static str,
}
const fn fr(label: &'static str, field: &'static str, kind: FxKind, help: &'static str) -> FxRow {
    FxRow { label, field, kind, help }
}
use sr_render::post64 as p64;
const PCT: FxKind = FxKind::Range(0.0, 1.0, 0.05, true);
pub const FX_ROWS: &[FxRow] = &[
    fr("SR2 Retail Filter", "sr2_filter", FxKind::OnOff, "Saints Row 2's own time-of-day colour filter and HDR glow (retail time_of_day values) under every look."),
    fr("Shader Pack", "fx", FxKind::OnOff, "Master switch for the whole shader pack (Off = only the basic tone and bloom)."),
    fr("HDR Lighting", "hdr", FxKind::OnOff, "High dynamic range lighting: needed for tonemapping, bloom and colour effects. Off = original clipped look."),
    fr("Tonemapping", "tonemap", FxKind::Names(&sr_render::post53::TONEMAP_NAMES), "How bright light is squeezed onto the screen: Retail curve, Filmic, ACES (punchy) or AgX (natural)."),
    fr("Exposure", "exposure", FxKind::Range(0.25, 3.0, 0.05, false), "Overall scene brightness before tonemapping (1.00 = neutral)."),
    fr("Auto Exposure", "auto_exposure", FxKind::OnOff, "Eye adaptation: dark places brighten up, bright skies calm down."),
    fr("Adaptation Speed", "ae_speed", FxKind::Range(0.2, 5.0, 0.1, false), "How fast auto exposure adapts (per second)."),
    fr("Adaptation Strength", "ae_strength", PCT, "How much of the measured correction auto exposure applies."),
    fr("Bloom", "bloom", FxKind::OnOff, "Glow around bright lights and sky."),
    fr("Bloom Strength", "bloom_strength", PCT, "How strong the glow is."),
    fr("Bloom Threshold", "bloom_threshold", FxKind::Range(0.1, 3.0, 0.05, false), "How bright something must be to glow (lower = more glow)."),
    fr("Bloom Radius", "bloom_radius", PCT, "Tight glow (low) or wide dreamy haze (high)."),
    fr("Color Grading", "grade", FxKind::Names(&sr_render::post53::GRADE_NAMES), "Base colour grade before the film look."),
    fr("Film Look", "lut", FxKind::Names(&p64::LUT_NAMES), "Film stock / colour look: Teal & Orange, Bleach Bypass, Noir, Miami Sunset, Kodachrome, SR2 PC..."),
    fr("Film Look Strength", "lut_strength", PCT, "How much of the film look is mixed in."),
    fr("Saturation", "saturation", FxKind::Range(0.0, 2.0, 0.05, true), "Colour intensity. 0% = black and white."),
    fr("Contrast", "contrast", FxKind::Range(0.5, 1.5, 0.02, true), "Difference between dark and bright areas."),
    fr("Vibrance", "vibrance", FxKind::Range(-1.0, 1.0, 0.05, true), "Boosts dull colours more than already strong ones (skin stays natural)."),
    fr("Temperature", "temperature", FxKind::Range(-1.0, 1.0, 0.05, true), "White balance: cool blue (left) to warm amber (right)."),
    fr("Tint", "tint", FxKind::Range(-1.0, 1.0, 0.05, true), "White balance: green (left) to magenta (right)."),
    fr("Shadows (Lift)", "lift", FxKind::Range(-0.2, 0.2, 0.01, true), "Raises or crushes the darkest tones."),
    fr("Midtones (Gamma)", "gamma", FxKind::Range(0.5, 2.0, 0.05, false), "Brightens or darkens the mid-tones."),
    fr("Highlights (Gain)", "gain", FxKind::Range(0.5, 2.0, 0.05, false), "Brightens or darkens the highlights."),
    fr("Sharpening", "sharpen", PCT, "Crisper textures and edges (contrast-adaptive sharpening)."),
    fr("Post Anti-Aliasing", "aa", FxKind::Names(&p64::AA_NAMES), "Smooths jagged edges after the frame is drawn (works with or without MSAA)."),
    fr("Vignette", "vignette", PCT, "Darkens the corners of the screen like a camera lens."),
    fr("Film Grain", "grain", PCT, "Animated film noise."),
    fr("Chromatic Aberration", "chromatic", PCT, "Colour fringes towards the screen edges, like a real lens."),
    fr("Lens Dirt", "lens_dirt", PCT, "Smudges and dust on the lens light up around bright lights."),
    fr("Lens Flare", "lens_flare", PCT, "Ghosts, glare and a starburst from the sun and bright lights."),
    fr("Depth of Field", "dof", FxKind::Names(&p64::DOF_NAMES), "Blurs what is out of focus: in cutscenes only, or always (distance blur)."),
    fr("DoF Strength", "dof_strength", PCT, "How blurry the out-of-focus areas get."),
    fr("Motion Blur", "motion_blur", PCT, "Blur from fast camera turns and driving."),
    fr("Letterbox", "letterbox", FxKind::Names(&p64::LETTERBOX_NAMES), "Cinematic 2.39:1 black bars in cutscenes or all the time."),
    fr("Retro Filter", "retro", FxKind::Names(&p64::RETRO_NAMES), "Old screens: CRT TV, PS2, Xbox 360 era or VHS tape."),
    fr("Retro Strength", "retro_strength", PCT, "How strong the retro filter is."),
    fr("God Rays", "godrays", PCT, "Light shafts from the sun through buildings and trees."),
    fr("Ambient Occlusion", "ssao", FxKind::OnOff, "Contact shadows in corners and under objects (SSAO)."),
    fr("AO Quality", "ssao_quality", FxKind::Names(&p64::SSAO_Q_NAMES), "More samples = smoother contact shadows, more GPU time."),
    fr("Reflections", "ssr", PCT, "Screen-space reflections on wet streets and floors."),
    fr("Distance Fog", "fog", PCT, "Extra atmospheric haze in the distance."),
    fr("Height Fog", "height_fog", PCT, "Ground-hugging mist in low areas."),
];

pub fn fx_row(label: &str) -> Option<&'static FxRow> {
    FX_ROWS.iter().find(|r| r.label == label)
}

/// fxmenu64: renderer defaults (env) the menu looks build on.
fn fx_base() -> sr_render::PostSettings {
    static B: std::sync::OnceLock<sr_render::PostSettings> = std::sync::OnceLock::new();
    *B.get_or_init(sr_render::PostSettings::from_env)
}

impl GfxSettings {
    /// fxmenu64: (preset, overrides) of SR1's or SR2's look.
    pub fn look_of(&self, sr2: bool) -> (u8, [f32; FXN]) {
        if sr2 { (self.preset_sr2, self.fxv_sr2) } else { (self.preset, self.fxv) }
    }
    fn look_mut(&mut self, sr2: bool) -> (&mut u8, &mut [f32; FXN]) {
        if sr2 { (&mut self.preset_sr2, &mut self.fxv_sr2) } else { (&mut self.preset, &mut self.fxv) }
    }

    /// fxmenu64: the full PostSettings of a game's look on top of `p`.
    pub fn look_post(&self, sr2: bool, mut p: sr_render::PostSettings) -> sr_render::PostSettings {
        let (preset, fxv) = self.look_of(sr2);
        if (preset as usize) < p64::LOOK_PRESETS.len() {
            p64::apply_look_preset(&mut p, preset);
        }
        for (i, f) in FX_FIELDS.iter().enumerate() {
            if fxv[i] > FX_UNSET * 0.5 {
                p64::set_field(&mut p, f, fxv[i]);
            }
        }
        p.preset = preset;
        p
    }

    /// fxmenu64: current value of a field in a game's look.
    pub fn fx_get(&self, sr2: bool, field: &str) -> f32 {
        p64::get_field(&self.look_post(sr2, fx_base()), field).unwrap_or(0.0)
    }

    /// fxmenu64: pick a preset (keeps the player-preference overrides).
    pub fn set_preset64(&mut self, sr2: bool, i: u8) {
        let (preset, fxv) = self.look_mut(sr2);
        *preset = i;
        for (k, f) in FX_FIELDS.iter().enumerate() {
            if !fx_pref(f) {
                fxv[k] = FX_UNSET;
            }
        }
    }

    /// fxmenu64: set one field; look fields turn the preset into Custom (the full look is kept).
    pub fn fx_set(&mut self, sr2: bool, field: &str, v: f32) {
        let Some(i) = fx_index(field) else { return };
        let eff = self.look_post(sr2, fx_base());
        let (preset, fxv) = self.look_mut(sr2);
        if !fx_pref(field) && *preset != PRESET_CUSTOM {
            for (k, f) in FX_FIELDS.iter().enumerate() {
                fxv[k] = p64::get_field(&eff, f).unwrap_or(FX_UNSET);
            }
            *preset = PRESET_CUSTOM;
        }
        fxv[i] = v;
    }

    fn parse_kv64(&mut self, k: &str, v: &str) -> bool {
        let n = v.trim().parse::<f32>().ok().filter(|x| x.is_finite());
        let (sr2, key) = match k.strip_prefix("gfx_sr2_") { Some(r) => (true, r), None => (false, k.trim_start_matches("gfx_")) };
        if key == "preset" {
            if let Some(x) = n {
                let x = x.max(0.0) as u32;
                let x = if x as usize >= p64::LOOK_PRESETS.len() { PRESET_CUSTOM } else { x as u8 };
                *self.look_mut(sr2).0 = x;
            }
            return true;
        }
        if let Some(f) = key.strip_prefix("fx_") {
            if let (Some(i), Some(x)) = (fx_index(f), n) {
                self.look_mut(sr2).1[i] = x;
            }
            return true;
        }
        false
    }

    fn save_lines64(&self) -> String {
        let mut s = String::new();
        for (sr2, pre) in [(false, "gfx_"), (true, "gfx_sr2_")] {
            let (preset, fxv) = self.look_of(sr2);
            s += &format!("{pre}preset={preset}\n");
            for (i, f) in FX_FIELDS.iter().enumerate() {
                if fxv[i] > FX_UNSET * 0.5 {
                    s += &format!("{pre}fx_{f}={}\n", fxv[i]);
                }
            }
        }
        s
    }
}

/// gfxmenu64 rows: (page, label). Labels in FX_ROWS edit PostSettings (fxmenu64); others are gfx53 rows.
/// "Reset to Defaults" is appended to every page by the frontend.
pub const ROWS64: &[(u8, &str)] = &[
    (0, "Look For"), (0, "Visual Preset"), (0, "SR2 Retail Filter"), (0, "Shader Pack"), (0, "Film Look"), (0, "Film Look Strength"), (0, "Bloom Strength"),
    (0, "Saturation"), (0, "Contrast"), (0, "Sharpening"), (0, "Vignette"), (0, "Brightness"), (0, "Gamma"),
    (1, "HDR Lighting"), (1, "Tonemapping"), (1, "Exposure"), (1, "Auto Exposure"), (1, "Adaptation Speed"), (1, "Adaptation Strength"),
    (1, "Bloom"), (1, "Bloom Strength"), (1, "Bloom Threshold"), (1, "Bloom Radius"), (1, "Color Grading"), (1, "Film Look"),
    (1, "Film Look Strength"), (1, "Saturation"), (1, "Contrast"), (1, "Vibrance"), (1, "Temperature"), (1, "Tint"), (1, "Shadows (Lift)"),
    (1, "Midtones (Gamma)"), (1, "Highlights (Gain)"), (1, "Sharpening"), (1, "Post Anti-Aliasing"), (1, "Vignette"), (1, "Film Grain"),
    (1, "Chromatic Aberration"), (1, "Lens Dirt"), (1, "Lens Flare"), (1, "Depth of Field"), (1, "DoF Strength"), (1, "Motion Blur"),
    (1, "Letterbox"), (1, "Retro Filter"), (1, "Retro Strength"),
    (2, "God Rays"), (2, "Ambient Occlusion"), (2, "AO Quality"), (2, "Reflections"), (2, "Distance Fog"), (2, "Height Fog"), (2, "Water"), (2, "Clouds"), (2, "Gore"), // water118 // sky146
    (2, "Shadow Quality"), (2, "Shadow Distance"), (2, "World Detail Distance"), (2, "Vehicle Draw Distance"),
    (2, "Pedestrian Draw Distance"), (2, "Traffic Density"), (2, "Crowd Density"),
    (3, "Resolution"), (3, "Window Mode"), (3, "VSync"), (3, "Frame Limit"), (3, "Anti-Aliasing"), (3, "Field of View"), (3, "Camera Distance"),
    (3, "FPS Counter"), (3, "Brightness"), (3, "Gamma"),
];

/// gfxmenu64: does this row do something here? SR2 mode hides the SR1-world-only rows; "Look For" only in the main menu.
pub fn row_live64(label: &str, sr2: bool, main_menu: bool) -> bool {
    let sr1_world = matches!(label, "World Detail Distance" | "Vehicle Draw Distance" | "Pedestrian Draw Distance" | "Traffic Density" | "Crowd Density" | "Camera Distance");
    !(sr2 && sr1_world && !crate::sr2_density101::sr2_row(label)) && (label != "Look For" || main_menu) && (label != "SR2 Retail Filter" || sr2) // dens101: SR2 shows the 4 density rows
}

/// gfxmenu64: the rows of `page` shown now.
pub fn page_rows64(page: usize, sr2: bool, main_menu: bool) -> Vec<&'static str> {
    ROWS64.iter().filter(|(p, l)| *p as usize == page && row_live64(l, sr2, main_menu)).map(|(_, l)| *l).collect()
}

/// gfxmenu64: left/right on a row by label (`sr2` = which game's look). Look rows switch the preset to Custom.
pub fn gfx64_adjust(o: &mut Options, label: &str, d: i32, sr2: bool) {
    let g = &mut o.gfx;
    if label == "Visual Preset" {
        // cycle the real presets; from Custom, right = first, left = last
        let n = p64::LOOK_PRESETS.len() as i32;
        let (cur, _) = g.look_of(sr2);
        let cur = if cur as i32 >= n { if d > 0 { -1 } else { n } } else { cur as i32 };
        g.set_preset64(sr2, (cur + d).rem_euclid(n) as u8);
        return;
    }
    if let Some(r) = fx_row(label) {
        let v = g.fx_get(sr2, r.field);
        let nv = match r.kind {
            FxKind::OnOff => if v >= 0.5 { 0.0 } else { 1.0 },
            FxKind::Names(n) => (v.round() as i32 + d).rem_euclid(n.len() as i32) as f32,
            FxKind::Range(lo, hi, st, _) => (((v + d as f32 * st) / st).round() * st).clamp(lo, hi),
        };
        g.fx_set(sr2, r.field, nv);
        return;
    }
    if let Some(i) = GFX_ROWS.iter().position(|r| *r == label) {
        gfx_adjust(o, i, d);
    }
}

/// fxmenu64: slider position 0..1 of a Range row (None = not a slider).
pub fn gfx64_slider(o: &Options, label: &str, sr2: bool) -> Option<f32> {
    let r = fx_row(label)?;
    let FxKind::Range(lo, hi, _, _) = r.kind else { return None };
    Some(((o.gfx.fx_get(sr2, r.field) - lo) / (hi - lo)).clamp(0.0, 1.0))
}

/// fxmenu64: number shown next to a slider row.
pub fn gfx64_num(o: &Options, label: &str, sr2: bool) -> Option<String> {
    let r = fx_row(label)?;
    let FxKind::Range(_, _, _, pct) = r.kind else { return None };
    let v = o.gfx.fx_get(sr2, r.field);
    Some(if pct { format!("{:.0}%", v * 100.0) } else { format!("{v:.2}") })
}

/// gfxmenu64: value text of a choice row (None = slider / unknown row).
pub fn gfx64_value(o: &Options, label: &str, sr2: bool) -> Option<&'static str> {
    let g = &o.gfx;
    if label == "Look For" {
        return Some(if sr2 { "Saints Row 2" } else { "Saints Row" });
    }
    if label == "Visual Preset" {
        let (p, _) = g.look_of(sr2);
        return Some(p64::LOOK_PRESETS.get(p as usize).copied().unwrap_or("Custom"));
    }
    if let Some(r) = fx_row(label) {
        let v = g.fx_get(sr2, r.field);
        return match r.kind {
            FxKind::OnOff => Some(ONOFF_LABELS[(v >= 0.5) as usize]),
            FxKind::Names(n) => Some(n[(v.max(0.0).round() as usize).min(n.len() - 1)]),
            FxKind::Range(..) => None,
        };
    }
    gfx_value(o, label)
}

/// gfxmenu64: help line of a row (gfx53 help for the old rows).
pub fn gfx64_help(label: &str, g: &GfxSettings, sr2: bool) -> &'static str {
    match label {
        "Look For" => "Which game's look you are editing here (each game remembers its own look).",
        "Visual Preset" => {
            let (p, _) = g.look_of(sr2);
            PRESET_HELP64.get(p as usize).copied().unwrap_or("Custom: your own mix. Pick a preset to start over.")
        }
        "Brightness" => "Display brightness.",
        "Gamma" => "Display gamma: raises or lowers the mid-tones.",
        l if sr2 && crate::sr2_density101::help(l).is_some() => crate::sr2_density101::help(l).unwrap_or(""), // dens101: SR2 meaning
        "Reset to Defaults" => "Put every graphics setting back to its default (Stilwater look for Saints Row, SR2 Retail for Saints Row 2).",
        l => fx_row(l).map(|r| r.help).unwrap_or_else(|| gfx_help(l)),
    }
}

/// SR1 PC default bindings represented by the current executable input path.
/// These are physical keys, so they remain stable across keyboard layouts.
pub const PC_DEFAULT_BINDINGS: &[(&str, &str)] = &[
    ("Move Forward", "W"),
    ("Move Back", "S"),
    ("Move Left", "A"),
    ("Move Right", "D"),
    ("Jump / Ascend", "Space / E"),
    ("Crouch / Descend", "Ctrl / Q"),
    ("Sprint", "Shift"),
    ("Walk", "Alt"),
    ("Look", "Mouse"),
    ("Fire", "Mouse 1"),
    ("Aim", "Mouse 2"),
    ("Reload", "R"),
    ("Enter / Exit Vehicle", "F"),
    ("Handbrake", "Space"),
    ("Toggle HUD", "H"),
    ("Pause / Back", "Esc"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_values_are_safe() {
        let mut o = Options::default();
        o.brightness = f32::NAN;
        o.gamma = 4.0;
        let d = DisplayOptions::from(&o);
        assert_eq!(d.brightness, 0.5);
        assert_eq!(d.gamma, 1.0);
    }

    #[test]
    fn gfx53_roundtrip_and_defaults() {
        let d = GfxSettings::default();
        assert_eq!(d, gfx());
        assert_eq!(d.fov_offset(), 0.0);
        assert_eq!(d.world_radius(), 700.0);
        assert_eq!(d.fps_cap(), 0.0);
        assert_eq!(d.shadow_map_size(), 2048);
        assert_eq!(d.shadow_distance(), 420.0);
        let mut g = GfxSettings { window: 2, vsync: true, fps_limit: 3, msaa: 0, shadows: 3, shadow_dist: 0, draw_world: 2, draw_cars: 1, draw_peds: 0, traffic: 5, crowd: 0, fov: 8, cam_dist: 5, fps_counter: 1, hdr: true, tonemap: 4, exposure: 0, bloom: 3, grade: 4, ssao: true, preset: PRESET_CUSTOM, ..GfxSettings::DEFAULT }; // gfxmenu64
        g.fxv[3] = 1.25; g.fxv_sr2[25] = 0.5; g.preset_sr2 = 4; // fxmenu64
        let mut back = GfxSettings::default();
        for l in g.save_lines().lines() { let (k, v) = l.split_once('=').unwrap(); assert!(back.parse_kv(k, v)); }
        assert_eq!(back, g);
        assert!(g.parse_kv("gfx_fov", "99"));
        assert_eq!(g.fov, 8);
        assert_eq!(g.fov_offset(), 30.0);
    }

    #[test]
    fn defaults_cover_all_live_input_actions() {
        for action in ["Move Forward", "Fire", "Aim", "Reload", "Pause / Back"] {
            assert!(PC_DEFAULT_BINDINGS.iter().any(|(name, _)| *name == action));
        }
    }
}
