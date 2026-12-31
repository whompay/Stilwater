// SPDX-License-Identifier: Apache-2.0
//! wgpu renderer: meshes, textures (BC/DXT), materials, camera, sky, time of
//! day; headless screenshot mode.
//!
//! - [`texture`]: CPU-side PEG -> GPU-ready conversion (safe to call off the main
//!   thread), including normal maps and alpha classification.
//! - [`tod`]: `time_of_day.xtbl` keyframes -> interpolated sky/light/fog state.
//! - [`Renderer`]: device/queue, window surface or offscreen target (optional
//!   4x MSAA), pipelines per [`DrawKind`], a name-keyed texture cache, mesh
//!   upload, per-mesh and per-draw frustum + small-detail culling, state-sorted
//!   drawing, procedural sky.
//!
//! Conventions: right-handed, Y up, metres. Reverse-Z depth (`Depth32Float`,
//! clear 0, compare `GreaterEqual`) so a 0.25 m near plane and a 5+ km far
//! plane do not z-fight. Front faces are counter-clockwise.
//!
//! Frame order: opaque (sorted by texture), cut-out, sky (only where depth is
//! still clear), water, blended (sorted back to front per draw), additive FX.
//!
//! Lighting model (no lightmaps or vertex colours exist in the city data, see
//! docs/research/codex/sw_matresearch.answer.md): albedo x (hemispheric ambient +
//! sun/moon light x N.L + fill light x N.F), computed in gamma space like the
//! original hardware and converted to linear (`pow 2.2`), with tangent-space
//! normal maps (derivative-based tangent frame), then height/distance fog that
//! fades into the sky's horizon colour.

pub mod camera;
pub mod entity;
pub mod overlay; // hud: 2D overlay pass
pub mod particles; // combat: particle cards
pub mod shadow; // world2: cascaded sun shadows
pub mod world145; // world145: shore waves + see-through shadows (#249 #250)
pub mod water; // world2: retail water material
pub mod water118; // water118: Retail / Enhanced water switch (#30)
pub mod clouds146; // sky146: Retail / Enhanced clouds switch (#253)
pub mod texture;
pub mod tod;
mod reserve175; // world175 #314: GPU memory blocks made at startup
mod samp176; // world176 #314: one shared sampler instead of one per texture group
mod ab176; // world176 QA run harness (tests only)
mod upring176; // world176 #314: packed, reused upload memory
pub mod staged; // render15: cross-frame chunk uploads
mod pool39; // perf39: shared vertex/index blocks for streamed meshes
mod bindless48; // perf48: STILWATER_PERF48_BINDLESS world texture array
mod gputs70; // perfgpu70: STILWATER_GPUTS70=1 GPU timestamps per frame section
pub mod gfx70; // perfgpu70: live graphics knobs (render scale, detail, shadows, lights, aniso)
pub use gputs70::last_gpu_ms; // perfgpu70
pub mod drug178; // drug178 (#44): drunk / high screen effect
pub mod post53; // look53: HDR target + bloom + tonemap + grade
pub mod post64_sr2; // sr2look64: SR2 retail tone mapping + HDR bright pass (post64_sr2.wgsl)
pub mod replay170; // dir170 (#309): replay recorder particle tap + export
pub mod post64; // fx64: s64 shader pack (AA, sharpen, grade, flare, god rays, DOF, MB, SSR, fog, retro, presets)
pub use post53::PostSettings; // look53
pub use staged::{MeshUpload, PreparedMesh, TextureUpload, prepare_mesh};

pub use camera::FlyCamera;
pub use entity::ModelBlob170; // dir170
pub use entity::{EntityDraw, EntityInstance, EntityShade, GpuModel, MAX_BONES, ModelVertex, SkinVertex, actor_paint60, charlit_paint120, fade_paint, glow_paint145, selflit_paint160}; // int160: selflit_paint160
// // cine120: charlit_paint120 // peds38: fade_paint; sr2light60: actor_paint60
pub use particles::ParticleCard; // combat
pub use shadow::{CASCADE_COUNT, ShadowConfig}; // world2
pub use water::WaterMaterial; // world2
pub use texture::{AlphaMode, TexFormat, TextureData};
pub use tod::{TimeOfDay, TodKey};

use anyhow::{Context, Result, anyhow};
use glam::{Mat4, Vec3, Vec4};
use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::sync::atomic::{AtomicBool, Ordering}; // scene12 (s11-vram_oom)

pub use wgpu;
pub use sr_ui; // hud: overlay quad types (sr_ui::UiQuad)

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// flicker95 QA: STILWATER_QA_WIN95=1 = QA_LIVE run in a real window (swapchain readback, render_with_readback95).
pub fn qa_win95() -> bool { static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *V.get_or_init(|| std::env::var("STILWATER_QA_WIN95").is_ok_and(|v| v.trim() == "1")) }
const OFFSCREEN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// sr2pcrui60: gamma-space overlay pipeline available (STILWATER_SR2PCRUI60=0 = off: no extra
/// view format on the targets, overlay always blends in linear space).
pub(crate) fn overlay_gamma_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2PCRUI60").map_or(true, |v| v != "0"))
}

/// One vertex as uploaded: position, normal, uv, plus the second and third UV
/// sets used by material layers (48 bytes).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub uv1: [f32; 2], // world: decal / terrain layers
    pub uv2: [f32; 2], // world
}

/// How a draw range is shaded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DrawKind {
    /// Regular lit material. At upload it is refined by the diffuse texture's
    /// [`AlphaMode`]: opaque (no discard), cut-out or blended.
    #[default]
    Opaque,
    /// Alpha test (alpha-to-coverage with MSAA), two-sided.
    Cutout,
    /// Alpha blended, lit, no depth write, sorted back to front.
    Blend,
    /// Water: animated normals, sky reflection, fresnel, alpha-blended.
    Water,
    /// Additive glow cards (lamp halos), no depth write, two-sided.
    Fx,
    // world: material layers drawn over the base draw (same index range) right
    // after the solid pass, alpha-blended with a depth bias, flat-normal lit.
    /// Decal layer on UV set 1 (`texture` alpha blends it over the base).
    Decal1,
    /// Decal layer on UV set 2.
    Decal2,
    /// tex17: standalone decal overlay on UV set 0 (road decals `bb-floatingdecal1`),
    /// drawn in the layer pass with [`DecalParams`] opacity.
    Decal0,
    /// Terrain second layer: `texture` on UV set 1, blended over the base by the
    /// red channel of the mask in `normal`, sampled on UV set 2.
    Terrain,
    /// Like [`DrawKind::Terrain`] with the second layer on UV set 0.
    Terrain0,
    /// night40: retail `bb-tod-window1/2` Night_Additive_Map on UV set 0, added at night
    /// (lit windows / neon signs): `texture` * [`DrawRange::night`] colour * night weight.
    Night,
    /// world145 SHORE145: retail `bb-shorewaves1/2/3` foam strip (blended, scrolling V, alpha x UV set 1 .y;
    /// UV set 2 = scroll rate, time offset). Drawn with the blended world draws.
    Shore,
}

impl DrawKind {
    /// Layer kinds ([`DrawKind::Decal1`], [`DrawKind::Decal2`], [`DrawKind::Terrain`]).
    pub fn is_layer(self) -> bool {
        matches!(self, DrawKind::Decal1 | DrawKind::Decal2 | DrawKind::Decal0 | DrawKind::Terrain | DrawKind::Terrain0 | DrawKind::Night) // night40
    }
}

/// A draw range inside a mesh's index buffer with its texture names.
#[derive(Clone, Debug, Default)]
pub struct DrawRange {
    pub first_index: u32,
    pub index_count: u32,
    /// Diffuse (colour) texture.
    pub texture: Option<String>,
    /// Tangent-space normal map (`.tgn`), if the material has one.
    pub normal: Option<String>,
    pub kind: DrawKind,
    /// Overrides the diffuse texture's measured [`AlphaMode`] for `Opaque`
    /// draws (some materials keep non-opacity data in alpha).
    pub alpha: Option<AlphaMode>,
    /// World AABB of the range (filled by [`MeshData::sanitize`]).
    pub bounds: Option<([f32; 3], [f32; 3])>,
    /// world2: water material constants for [`DrawKind::Water`] draws (None = city default).
    pub water: Option<Box<WaterMaterial>>,
    /// tex17: decal layer parameters ([`DrawKind::Decal1`] / [`DrawKind::Decal2`]); None = opacity 1, wrap.
    pub decal: Option<DecalParams>,
    /// night40: Night_Additive_Color (sRGB 0..1) of a [`DrawKind::Night`] layer.
    pub night: Option<[f32; 3]>,
    /// drive127 WINSPEC127 (#118): this [`DrawKind::Night`] layer is the retail tod-window SUN SPECULAR (texture = the
    /// material's Specular_Map): [Specular_Color r g b, Specular_Alpha, Specular_Power, Specular_Map_Amount]. Drawn by day.
    pub spec127: Option<[f32; 6]>,
}

/// tex17: per-draw decal layer parameters (retail `Decal_Map_N_Opacity`, clamp
/// addressing: decal UVs outside [0,1] are transparent, as retail data parks
/// unused decal triangles outside the unit square).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecalParams {
    /// Multiplies the decal's alpha (0..1).
    pub opacity: f32,
    /// Texels whose UV lies outside [0,1] are transparent (no tiling).
    pub clamp: bool,
    /// The layer has no base draw of its own (overlay meshes such as gang tag
    /// spots, shader `bb-tagging1`): drawn even when no opaque base precedes it.
    pub standalone: bool,
    /// deco90: retail per-sampler ADDRESSU/V = CLAMP (SR2 material sampler-state records): bit0 clamp U, bit1 clamp V
    /// to the edge texel (no tiling on that axis). 0 = wrap (old).
    pub edge90: u8,
}

/// CPU-side mesh in world space, built on loader threads.
#[derive(Clone, Default)]
pub struct MeshData {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// world: UV sets 1 and 2 for layer draws (may be empty: zero-filled).
    pub uvs1: Vec<[f32; 2]>,
    pub uvs2: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    pub draws: Vec<DrawRange>,
}

impl MeshData {
    /// Append another mesh (indices rebased). Used to merge a chunk's meshes
    /// into one vertex buffer.
    pub fn append(&mut self, other: MeshData) {
        let base = self.positions.len() as u32;
        let ibase = self.indices.len() as u32;
        self.positions.extend(other.positions);
        self.normals.extend(other.normals);
        self.uvs.extend(other.uvs);
        // world: keep the layer UV sets aligned with the positions.
        for (mine, theirs) in [(&mut self.uvs1, other.uvs1), (&mut self.uvs2, other.uvs2)] {
            if mine.is_empty() && theirs.is_empty() {
                continue;
            }
            mine.resize(base as usize, [0.0; 2]);
            mine.extend(theirs);
            mine.resize(self.positions.len(), [0.0; 2]);
        }
        self.indices.extend(other.indices.into_iter().map(|i| i.wrapping_add(base)));
        self.draws.extend(other.draws.into_iter().map(|mut d| {
            d.first_index += ibase;
            d
        }));
    }

    /// Every texture name the draws need (diffuse and normal maps), unique
    /// case-insensitively, in a stable order.
    pub fn texture_names(&self) -> Vec<String> {
        let mut v: Vec<String> =
            self.draws.iter().flat_map(|d| [d.texture.clone(), d.normal.clone()]).flatten().collect();
        v.sort_by_key(|n| n.to_ascii_lowercase());
        v.dedup_by_key(|n| n.to_ascii_lowercase());
        v
    }

    /// Make the mesh safe to draw: matching attribute lengths, finite
    /// positions, indices in range, draw ranges inside the index buffer.
    /// Triangles referencing bad vertices are dropped. Also computes each
    /// draw range's bounds (used for per-draw culling and blend sorting).
    pub fn sanitize(&mut self) {
        let n = self.positions.len();
        self.normals.resize(n, [0.0, 1.0, 0.0]);
        self.uvs.resize(n, [0.0, 0.0]);
        // world: layer UV sets (empty for meshes without layers).
        for uvs in [&mut self.uvs1, &mut self.uvs2] {
            if !uvs.is_empty() {
                uvs.resize(n, [0.0, 0.0]);
                for v in uvs.iter_mut() {
                    if !v.iter().all(|c| c.is_finite()) {
                        *v = [0.0, 0.0];
                    }
                }
            }
        }
        for p in &mut self.positions {
            if !p.iter().all(|v| v.is_finite() && v.abs() < 1.0e6) {
                *p = [f32::NAN; 3];
            }
        }
        for v in &mut self.normals {
            if !v.iter().all(|c| c.is_finite()) {
                *v = [0.0, 1.0, 0.0];
            }
        }
        for v in &mut self.uvs {
            if !v.iter().all(|c| c.is_finite()) {
                *v = [0.0, 0.0];
            }
        }
        let len = self.indices.len() as u32;
        let mut new_indices = Vec::with_capacity(self.indices.len());
        let mut new_draws = Vec::with_capacity(self.draws.len());
        // world: (old range, index into new_draws) of the last base draw, so its
        // layer draws share the rebuilt range instead of duplicating indices.
        let mut last_base: Option<((u32, u32), usize)> = None;
        for d in &self.draws {
            let start = d.first_index.min(len);
            let end = d.first_index.saturating_add(d.index_count).min(len);
            if d.kind.is_layer() {
                if let Some(((s0, e0), bi)) = last_base {
                    if (s0, e0) == (start, end) {
                        let b: &DrawRange = &new_draws[bi];
                        let shared = DrawRange { first_index: b.first_index, index_count: b.index_count, bounds: b.bounds, ..d.clone() };
                        new_draws.push(shared);
                        continue;
                    }
                }
            }
            let first = new_indices.len() as u32;
            let tris = &self.indices[start as usize..end as usize];
            let mut lo = Vec3::splat(f32::MAX);
            let mut hi = Vec3::splat(f32::MIN);
            for t in tris.chunks_exact(3) {
                let ok = t.iter().all(|&i| (i as usize) < n && !self.positions[i as usize][0].is_nan());
                if ok {
                    new_indices.extend_from_slice(t);
                    for &i in t {
                        let p = Vec3::from(self.positions[i as usize]);
                        lo = lo.min(p);
                        hi = hi.max(p);
                    }
                }
            }
            let count = new_indices.len() as u32 - first;
            if count > 0 {
                if !d.kind.is_layer() {
                    last_base = Some(((start, end), new_draws.len())); // world
                }
                new_draws.push(DrawRange {
                    first_index: first,
                    index_count: count,
                    bounds: Some((lo.to_array(), hi.to_array())),
                    ..d.clone()
                });
            }
        }
        for p in &mut self.positions {
            if p[0].is_nan() {
                *p = [0.0; 3];
            }
        }
        self.indices = new_indices;
        self.draws = new_draws;
    }

    pub fn bounds(&self) -> (Vec3, Vec3) {
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for &i in &self.indices {
            let Some(p) = self.positions.get(i as usize) else { continue };
            let p = Vec3::from(*p);
            lo = lo.min(p);
            hi = hi.max(p);
        }
        if lo.x > hi.x { (Vec3::ZERO, Vec3::ZERO) } else { (lo, hi) }
    }
}

pub struct GpuTexture {
    bind_group: wgpu::BindGroup,
    view: wgpu::TextureView,
    _texture: wgpu::Texture,
    pub bytes: usize,
    pub alpha: AlphaMode,
    /// tex18: see [`TextureData::border_clear`].
    pub border_clear: bool,
}

struct GpuDraw {
    kind: DrawKind,
    first: u32,
    count: u32,
    texture: Arc<GpuTexture>,
    normal: Arc<GpuTexture>,
    min: Vec3,
    max: Vec3,
    water: Option<water::WaterGpu>, // world2
    spec127: bool, // drive127: WINSPEC127 sun-specular layer (drawn by day)
}

/// An uploaded mesh. Holds strong references to its textures, so dropping
/// the mesh frees textures nobody else uses.
pub struct GpuMesh {
    vertex: wgpu::Buffer,
    index: wgpu::Buffer,
    draws: Vec<GpuDraw>,
    pub min: Vec3,
    pub max: Vec3,
    pub triangles: usize,
    pub bytes: usize,
    /// perf39: binding key (meshes with the same key share vertex+index buffers = pool block).
    block: usize,
    /// perf39: base_vertex for this mesh's draws (pool offset; 0 for own buffers).
    base_vertex: i32,
    /// perf39: pool ranges, freed when the mesh is dropped.
    _alloc: Option<pool39::Alloc>,
    /// perf40: cached sun-shadow render bundles (one per cascade: all opaque draws of this static mesh).
    shbundle: std::sync::OnceLock<Vec<wgpu::RenderBundle>>,
}

/// Per-frame view parameters.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub eye: Vec3,
    pub forward: Vec3,
    pub fov_y_deg: f32,
    pub near: f32,
    pub far: f32,
}

// cutscene10: camera roll (cutscene cameras). None = world up (default, unchanged behaviour).
static VIEW_UP: std::sync::Mutex<Option<Vec3>> = std::sync::Mutex::new(None);

/// cutscene10: set the up vector every `View` uses (Some = rolled cutscene camera, None = +Y).
pub fn set_view_up(up: Option<Vec3>) {
    if let Ok(mut u) = VIEW_UP.lock() {
        *u = up.filter(|v| v.is_finite() && v.length_squared() > 1e-6).map(Vec3::normalize);
    }
}

impl View {
    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let fwd = self.forward.normalize_or(Vec3::NEG_Z);
        // cutscene10: rolled up vector when a cutscene set one (falls back to +Y when degenerate)
        let up = VIEW_UP.lock().ok().and_then(|u| *u).filter(|u| u.cross(fwd).length_squared() > 1e-4).unwrap_or(Vec3::Y);
        let view = Mat4::look_to_rh(self.eye, fwd, up);
        // Reverse-Z: swapping near and far maps near -> 1, far -> 0.
        let proj = Mat4::perspective_rh(self.fov_y_deg.to_radians(), aspect.max(0.01), self.far, self.near);
        proj * view
    }
}

/// Scene lighting: a time-of-day state plus renderer-side distances.
#[derive(Clone, Copy, Debug)]
pub struct Lighting {
    /// Sky, sun, ambient and fog colours (see [`TimeOfDay::sample`]).
    pub tod: TodKey,
    /// Haze starts here (metres from the camera).
    pub fog_start: f32,
    /// Everything is fully fogged here (set near the streaming radius so
    /// chunks pop in invisibly).
    pub fog_end: f32,
    /// Haze extinction per metre at `fog_base` height (before TOD strength).
    pub fog_density: f32,
    /// Height (m) where the haze is densest; it thins out above it.
    pub fog_base: f32,
    /// Haze height falloff (1/m).
    pub fog_falloff: f32,
    pub alpha_cutoff: f32,
    /// 0 = ignore normal maps, 1 = full strength.
    pub normal_strength: f32,
    /// Multiplies the gamma-space light before conversion to linear.
    pub exposure: f32,
    /// Seconds, drives water and cloud animation.
    pub time: f32,
    /// s11-lights: transient local lights; zeroed entries are ignored by the shader.
    pub local_lights: [PointLight; PointLight::MAX],
    /// night38: optional spot cone per `local_lights` entry (default = omni).
    pub local_spots: [SpotCone; PointLight::MAX],
    /// front24: extra ambient (x ambient) for world fragments far from the camera and above
    /// `fog_base` (creator backdrop: lit park trees, body + ground keep the character ambient).
    /// [strength, start distance m]; strength 0 = off (default).
    pub far_ambient: [f32; 2],
    /// night40: weight of the retail tod-window night additive maps (0 day .. 1 night).
    pub night_windows: f32,
    /// sky84: SR2 map: retail 3-point time_of_day fog (start -> mid -> end, capped at Fog_Strength_End) instead of the
    /// SR1 exp haze + 100% streaming-edge fog at fog_end (set by sr2_map under STILWATER_SKY84).
    pub sr2_fog84: bool,
    /// sky85: SR2 map: retail tod-window lit-window layers (DrawKind::Night) weighted by the retail time-of-day ramp (STILWATER_SKY85).
    pub sr2_win85: bool,
    /// sr2light60: per `local_lights` slot receiver group (retail LightLevel/LightCharacter) + per-actor exclusion
    /// mask. Honoured only while the tag position equals the light position (stale tags are ignored).
    pub light_tags60: [LightTag60; PointLight::MAX],
    /// sr2light60: retail Char_Ambient_Color (gamma rgb) for SR2 character receivers; used only while at least one
    /// tagged light is live (so it can never outlive its light set). [0; 3] = off.
    pub char_ambient60: [f32; 3],
    /// world86e: retail SR2 two-colour half-Lambert sun for this frame (set by the SR2 map, 0 = old model):
    /// x weight (> 0.5 = on), y Tod_Light gain, z Tod_Back gain, w Shadow_Hardness override (< 0 = table value).
    pub world86: [f32; 4],
    /// night169: NIGHTLIGHT169 night look (set every frame by stilwater night169): x = scale of the time-of-day ambient +
    /// sun/moon + fill light terms in shade_sun (1 = off = old), yzw unused.
    pub night169: [f32; 4],
}

/// sr2light60: receiver group of one local light. group bit 1 = lights the level (world, props, cars), bit 2 = lights
/// SR2 characters (materials with EntityDraw::light60 kind > 0); 0 = untagged (lights everything, old behaviour).
/// `excl` bit k = actor slot k (EntityInstance paint from [`actor_paint60`]) does not receive it.
/// `start` >= 0 = retail linear attenuation start..radius (flat to start), < 0 = the shader's default falloff.
#[derive(Clone, Copy, Debug)]
pub struct LightTag60 {
    pub position: Vec3,
    pub group: u8,
    pub excl: u32,
    pub start: f32,
}
impl Default for LightTag60 {
    fn default() -> Self { Self { position: Vec3::ZERO, group: 0, excl: 0, start: -1.0 } }
}

/// sr2light60: a tag is live when it names a group and still sits on its (lit) light.
fn tag_live60(l: &Lighting, i: usize) -> bool {
    let t = l.light_tags60[i];
    let x = l.local_lights[i];
    t.group != 0 && x.intensity > 0.0 && x.radius > 0.0 && t.position.distance_squared(x.position) < 1e-6
}

/// night38: spot cone of a local light (retail level-light spot: street lamps). A zero
/// `direction` = omni (the default, every pre-night38 light).
#[derive(Clone, Copy, Debug, Default)]
pub struct SpotCone {
    /// Unit direction the spot points to (engine space).
    pub direction: Vec3,
    /// Cosines of the inner / outer HALF angles.
    pub cos_inner: f32,
    pub cos_outer: f32,
    /// Attenuation start (m): full strength inside, linear to 0 at the light's radius.
    pub start: f32,
}

/// A retail omni/circular-light approximation in engine coordinates.
#[derive(Clone, Copy, Debug)]
pub struct PointLight {
    pub position: Vec3,
    pub color: Vec3,
    pub radius: f32,
    pub intensity: f32,
}
impl PointLight {
    pub const MAX: usize = 48; // night39: was 16 (street-lamp rows at night); WGSL arrays in common.wgsl match
}
impl Default for PointLight {
    fn default() -> Self { Self { position: Vec3::ZERO, color: Vec3::ZERO, radius: 0.0, intensity: 0.0 } }
}

impl Default for Lighting {
    fn default() -> Self {
        Self {
            tod: TodKey::default(),
            fog_start: 30.0,
            fog_end: 2500.0,
            fog_density: 1.0 / 1400.0,
            fog_base: 0.0,
            fog_falloff: 1.0 / 300.0,
            alpha_cutoff: 0.5,
            normal_strength: 0.85,
            exposure: 1.0,
            time: 0.0,
            local_lights: [PointLight::default(); PointLight::MAX],
            local_spots: [SpotCone::default(); PointLight::MAX], // night38
            far_ambient: [0.0, 6.0], // front24
            night_windows: 0.0, // night40
            sr2_fog84: false, // sky84
            sr2_win85: false, // sky85
            light_tags60: [LightTag60::default(); PointLight::MAX], // sr2light60
            char_ambient60: [0.0; 3], // sr2light60
            world86: [0.0, 1.0, 1.0, -1.0], // world86e
            night169: [1.0, 0.0, 0.0, 0.0], // night169
        }
    }
}

/// look: share of the table's `Fog_Color` in the fog colour (the rest is the
/// sky gradient). Tuned against the recompiled game's bench_results shots.
pub const FOG_COLOR_MIX: f32 = 0.6;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    inv_view_proj: [[f32; 4]; 4],
    cam: [f32; 4],
    light_dir: [f32; 4],
    light_col: [f32; 4],
    fill_dir: [f32; 4],
    fill_col: [f32; 4],
    amb_sky: [f32; 4],
    amb_ground: [f32; 4],
    sun_dir: [f32; 4],
    sun_col: [f32; 4],
    sun_glow: [f32; 4],
    sky0: [f32; 4],
    sky1: [f32; 4],
    sky2: [f32; 4],
    sky3: [f32; 4],
    // s10-menu_clouds: TOD secondary sky/cloud uniforms.
    skyb0: [f32; 4],
    skyb1: [f32; 4],
    skyb2: [f32; 4],
    skyb3: [f32; 4],
    sky_noise: [f32; 4],
    haze: [f32; 4],
    fog: [f32; 4],
    fog2: [f32; 4],
    cloud: [f32; 4],
    cloud_sun: [f32; 4],
    cloud_new: [f32; 4],
    cloud2: [f32; 4],
    cloud_new2: [f32; 4],
    // look: table Fog_Color (linear), w = how far the fog fades towards it
    fog_col: [f32; 4],
    // s7-options: normalized brightness and gamma slider values.
    display: [f32; 4],
    // s11-lights: position/radius, colour/intensity, and active count.
    local_pos: [[f32; 4]; PointLight::MAX],
    local_col: [[f32; 4]; PointLight::MAX],
    local_count: [f32; 4],
    // night38: spot cones of the local lights (xyz direction, w cos outer half-angle; zero dir = omni),
    // x cos inner half-angle, y attenuation start (m).
    local_spot: [[f32; 4]; PointLight::MAX],
    local_spot2: [[f32; 4]; PointLight::MAX],
    // look53: x = 1 HDR lighting (world shaders skip their shoulder; post53 tonemaps)
    post: [f32; 4],
    // sky84: SR2 retail fog: x start, y mid, z end distance (m), w 1 = on; sky84b rgb mid colour (linear), w mid strength
    sky84a: [f32; 4],
    sky84b: [f32; 4],
    // sky84: x end strength (Fog_Strength_End x FOGK)
    sky84c: [f32; 4],
    // world86e: retail SR2 half-Lambert: rgb Level_Ambient (gamma), w = 1 + Shadow_Hardness (0 = old model)
    world86: [f32; 4],
    // light118: SR1 Char_Ambient Light (w on) / Mid (w scale) / Dark, gamma
    char118a: [f32; 4],
    char118b: [f32; 4],
    char118c: [f32; 4],
    // night169: x = TOD ambient/sun/fill scale (1 = off)
    night169: [f32; 4],
}

#[derive(Default, Clone, Copy, Debug)]
pub struct FrameStats {
    pub meshes_drawn: usize,
    pub meshes_culled: usize,
    /// Draw ranges skipped by the per-draw frustum or small-detail test.
    pub draws_culled: usize,
    pub draw_calls: usize,
    pub triangles: usize,
}

enum Target {
    Surface { surface: wgpu::Surface<'static>, config: wgpu::SurfaceConfiguration },
    Offscreen { texture: wgpu::Texture },
}

struct Pipelines {
    opaque: wgpu::RenderPipeline,
    cutout: wgpu::RenderPipeline,
    blend: wgpu::RenderPipeline,
    water: wgpu::RenderPipeline,
    water118: wgpu::RenderPipeline, // water118: Enhanced water (fs_water_enh118)
    fx: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    // world: material layers (vertex entry picks the UV set)
    decal1: wgpu::RenderPipeline,
    decal2: wgpu::RenderPipeline,
    decal0: wgpu::RenderPipeline, // tex17
    terrain: wgpu::RenderPipeline,
    terrain0: wgpu::RenderPipeline,
    night: wgpu::RenderPipeline, // night40
    shore: wgpu::RenderPipeline, // world145 SHORE145
    // world2: sun shadow depth (opaque, alpha-tested)
    shadow_opaque: wgpu::RenderPipeline,
    shadow_cutout: wgpu::RenderPipeline,
}

thread_local! { static LAST_CPU_MS: std::cell::Cell<[f32; 5]> = const { std::cell::Cell::new([0.0; 5]) }; } // perf21
/// perf21: CPU ms of the last `render_with`: [prepare_entities, acquire, encode, submit, present].
pub fn last_cpu_ms() -> [f32; 5] { LAST_CPU_MS.with(|c| c.get()) }
thread_local! { static LAST_ENC_MS: std::cell::Cell<[f32; 5]> = const { std::cell::Cell::new([0.0; 5]) }; } // perf38 // perf39: 5
/// perf38: split of the last encode: [shadows (serial: record + own finish, perf39) / cascade setup (par), main pass record,
/// perf39: overlay record, main encoder finish, wait for cascade threads].
pub fn last_enc_ms() -> [f32; 5] { LAST_ENC_MS.with(|c| c.get()) }
thread_local! { static LAST_CMDS: std::cell::Cell<[u32; 8]> = const { std::cell::Cell::new([0; 8]) }; } // perf39
/// perf39: command counts of the last main pass: [world mesh (vb+ib) binds, world tex binds, world normal binds,
/// world draws, entity instances bound, entity tex binds, entity draws, shadow draws].
pub fn last_cmds() -> [u32; 8] { LAST_CMDS.with(|c| c.get()) }
thread_local! { pub(crate) static CULL71: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) }; } // perf71: encode() globals+cull+bucket ms
pub(crate) fn cmd_add(i: usize, n: u32) { LAST_CMDS.with(|c| { let mut v = c.get(); v[i] += n; c.set(v); }); } // perf39
/// perf38: STILWATER_PERF38_DIAG=<bits> PROFILING ONLY (wrong picture): 1 = no world shadow casters,
/// 2 = no entity shadow casters, 4 = no world solid/layer draws, 8 = no entity draws. Default 0.
fn perf38_diag() -> u32 {
    static V: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    if let Some(d) = gfx70::ab70("diag") { return d as u32; } // perfgpu70: A/B profiling
    *V.get_or_init(|| std::env::var("STILWATER_PERF38_DIAG").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}
/// perf38: STILWATER_PERF38_PAR=1 = shadow cascades recorded on worker threads.
/// perf39: default OFF - measured a LOSS (qa19_3890, junction 747,3,36, static camera, 2 reps each):
/// PAR on run avg 12.72/11.35 ms vs off 9.80/11.67; main-thread record 1.0 -> 2.4-2.9 ms (wgpu-core
/// contention across encoder threads) eats more than the 0.9 ms of moved shadow work. Pictures identical.
fn perf38_par_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF38_PAR").as_deref() == Ok("1")) // perf39: default off
}
/// gpu146 WSPLIT146 (default OFF, =1 on; 14053 no clear win): the world solid + layer draws are a render pass of their own encoder
/// (colour + depth stored, the next pass loads them: same pixels) whose finish runs on a worker thread while this
/// thread records + finishes entities, sky, water, blend, post. Costs one MSAA store/load on the GPU.
/// vis166 (#300): STILWATER_VIS166_WLOG=1 = one log line per frame with the water draw list (QA only).
fn vis166_wlog() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_VIS166_WLOG").as_deref() == Ok("1"))
}
fn wsplit146_on() -> bool {
    match OVR146.load(Ordering::Relaxed) { 1 => false, 2 => true, _ => wsplit146_env() }
}
fn wsplit146_env() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_WSPLIT146").as_deref() == Ok("1")) // gpu146: default OFF (14053: main record doubles, no clear win)
}
/// gpu146 SAME146 override of every gpu146 switch: 0 = env, 1 = all off (old), 2 = all on.
static OVR146: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// gpu146 SHTHREAD146 (default OFF, =1 on; multi-second join stalls seen in streaming runs): the sun cascades are recorded AND finished on ONE worker thread
/// (one encoder, cascade order as the serial path) while this thread records the main pass. PERF38_PAR=1 still wins over it.
fn shthread146_on() -> bool {
    match OVR146.load(Ordering::Relaxed) { 1 => false, 2 => true, _ => shthread146_env() }
}
fn shthread146_env() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_SHTHREAD146").as_deref() == Ok("1")) // gpu146: default OFF - cpu146 runs 15152/15153 showed e.join 5.6-13.3 s frames
}
/// perf38: STILWATER_PERF38_SHCULL=0 = old (every camera-visible entity drawn into all 3 cascades).
pub(crate) fn perf38_shcull_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF38_SHCULL").as_deref() != Ok("0"))
}

pub struct Renderer {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// perf24: reused staging memory for streamed mesh uploads (staged.rs).
    upload_belt: Option<wgpu::util::StagingBelt>,
    upring176: std::sync::Mutex<upring176::UpRing>, // world176 #314
    // scene12 (s11-vram_oom): device loss is terminal; callers stop submitting.
    device_lost: Arc<AtomicBool>,
    pub adapter_info: wgpu::AdapterInfo,
    /// BC1/2/3 textures can be uploaded directly.
    pub bc_supported: bool,
    target: Target,
    color_format: wgpu::TextureFormat,
    samples: u32,
    width: u32,
    height: u32,
    depth: wgpu::TextureView,
    msaa: Option<wgpu::TextureView>,
    pipes: Pipelines,
    globals_buffer: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    fallback: Arc<GpuTexture>,
    flat_normal: Arc<GpuTexture>,
    /// tex17: 1x1 RG8 parameter maps bound in the normal slot of decal layers:
    /// index = opacity level (0..=16) * 2 + clamp; r = opacity, g = clamp.
    decal_params: Vec<Arc<GpuTexture>>,
    textures: HashMap<String, Weak<GpuTexture>>,
    /// tex29: bumped when a new texture name becomes resident (entity material refresh).
    pub(crate) tex_epoch: u64,
    pub lighting: Lighting,
    /// s7-options: normalized brightness/gamma applied by the world shader.
    display_options: [f32; 2],
    /// Skip draw ranges whose bounding-box diagonal / distance is below this
    /// (a cheap LOD: small props vanish into the haze first). 0 disables.
    pub detail_cull: f32,
    /// perf47: world multi-draw indirect args buffer (STILWATER_PERF47_MDI=1), (buffer, capacity bytes).
    mdi47: std::sync::Mutex<Option<(wgpu::Buffer, u64)>>,
    /// perf47: world texture+normal pair bind groups (STILWATER_PERF47_PAIR=1).
    pair47: Option<Pair47>,
    /// perf48: world bindless texture array (STILWATER_PERF48_BINDLESS=1).
    bl48: Option<bindless48::Bl48>,
    ents: Option<entity::EntityGpu>,
    overlay: overlay::OverlayGpu, // hud
    particles: particles::ParticleGpu, // combat
    shadow: shadow::ShadowMap, // world2
    /// world2: draw sun/moon shadow maps (`set_shadows_enabled`).
    shadows_on: bool,
    pool39: pool39::Pool, // perf39
    water_layout: wgpu::BindGroupLayout, // world2
    water118: water118::State, // water118: Enhanced water scene depth
    clouds146: clouds146::State, // sky146: Enhanced clouds sky pipeline
    post53: Option<post53::Post53>, // look53: HDR scene target + post pass (STILWATER_HDR53)
    drug178: drug178::State, // drug178
    gputs70: Option<gputs70::GpuTs70>, // perfgpu70
    scale70: f32, // perfgpu70: applied render scale (scene targets = window x scale)
}

pub struct Options {
    /// Allow BC upload when the adapter supports it.
    pub allow_bc: bool,
    pub vsync: bool,
    /// Cull back faces (front = counter-clockwise).
    pub cull_back: bool,
    /// MSAA sample count (1 or 4); falls back to 1 when unsupported.
    pub msaa: u32,
    /// gfx53: shadow map texels per cascade (graphics menu Shadow Quality; 2048 = old default).
    pub shadow_map_size: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self { allow_bc: true, vsync: true, cull_back: true, msaa: 4, shadow_map_size: 2048 /* gfx53 */ }
    }
}

fn texture_key(name: &str) -> String {
    name.to_ascii_lowercase()
}

impl Renderer {
    /// Renderer presenting to a window. `window` is anything wgpu can make a
    /// surface from (e.g. `Arc<winit::window::Window>`).
    pub fn new_windowed(
        window: Arc<winit::window::Window>,
        width: u32,
        height: u32,
        options: &Options,
    ) -> Result<Self> {
        let mut found = None;
        let mut last_err = anyhow!("no backends tried");
        for backends in backend_order() {
            let t = std::time::Instant::now();
            let instance = make_instance(backends);
            let surface = match instance.create_surface(window.clone()) {
                Ok(s) => s,
                Err(e) => {
                    last_err = anyhow!("create surface ({backends:?}): {e}");
                    continue;
                }
            };
            let r = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: Some(&surface),
            }));
            log::info!("adapter request ({backends:?}) took {:.1}s", t.elapsed().as_secs_f32());
            match r {
                Ok(a) => {
                    found = Some((surface, a));
                    break;
                }
                Err(e) => last_err = anyhow!("no compatible GPU adapter ({backends:?}): {e}"),
            }
        }
        let (surface, adapter) = found.ok_or(last_err)?;
        let (device, queue, bc) = make_device(&adapter, options)?;
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| anyhow!("surface has no formats"))?;
        let present_mode = if options.vsync {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        let alpha_mode = caps.alpha_modes.first().copied().unwrap_or(wgpu::CompositeAlphaMode::Auto);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | if qa_win95() && caps.usages.contains(wgpu::TextureUsages::COPY_SRC) { wgpu::TextureUsages::COPY_SRC } else { wgpu::TextureUsages::empty() }, // flicker95: QA readback from the real swapchain
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            // sr2pcrui60: non-sRGB view for the gamma-space overlay pipeline (overlay.rs)
            view_formats: if overlay_gamma_on() && format.remove_srgb_suffix() != format { vec![format.remove_srgb_suffix()] } else { vec![] },
        };
        surface.configure(&device, &config);
        log::info!("surface format {format:?}, present mode {present_mode:?}");
        Self::finish(adapter, device, queue, bc, options, Target::Surface { surface, config }, format, width, height)
    }

    /// Renderer drawing into an offscreen RGBA8 sRGB texture (screenshots).
    pub fn new_offscreen(width: u32, height: u32, options: &Options) -> Result<Self> {
        let mut found = None;
        let mut last_err = anyhow!("no backends tried");
        for backends in backend_order() {
            let t = std::time::Instant::now();
            let instance = make_instance(backends);
            let r = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: None,
            }));
            log::info!("adapter request ({backends:?}) took {:.1}s", t.elapsed().as_secs_f32());
            match r {
                Ok(a) => {
                    found = Some(a);
                    break;
                }
                Err(e) => last_err = anyhow!("no GPU adapter ({backends:?}): {e}"),
            }
        }
        let adapter = found.ok_or(last_err)?;
        let (device, queue, bc) = make_device(&adapter, options)?;
        let texture = make_offscreen(&device, width, height);
        Self::finish(adapter, device, queue, bc, options, Target::Offscreen { texture }, OFFSCREEN_FORMAT, width, height)
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        bc_supported: bool,
        options: &Options,
        target: Target,
        color_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let boot62 = std::time::Instant::now(); // coord62b BOOT62
        let adapter_info = adapter.get_info();
        let samples = if options.msaa > 1
            && adapter.get_texture_format_features(color_format).flags.sample_count_supported(4)
            && adapter.get_texture_format_features(DEPTH_FORMAT).flags.sample_count_supported(4)
        {
            4
        } else {
            1
        };
        // look53: STILWATER_HDR53=1 -> every 3D pipeline + the MSAA buffer use the float scene format;
        // the overlay and the post53 composite keep the window/offscreen format.
        let target_format = color_format; // look53
        let hdr53 = post53::hdr53_on() && {
            let f = adapter.get_texture_format_features(post53::HDR_FORMAT);
            f.flags.sample_count_supported(samples) && f.flags.contains(wgpu::TextureFormatFeatureFlags::FILTERABLE)
                && f.allowed_usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING)
        }; // look53
        if post53::hdr53_on() && !hdr53 { log::warn!("look53: HDR scene format unsupported, old path"); } // look53
        let color_format = if hdr53 { post53::HDR_FORMAT } else { color_format }; // look53
        log::info!(
            "adapter: {} ({:?}, {:?}), BC textures: {}, MSAA x{}",
            adapter_info.name,
            adapter_info.backend,
            adapter_info.device_type,
            bc_supported,
            samples
        );
        device.on_uncaptured_error(Arc::new(|e| log::error!("wgpu error: {e}")));
        // scene12 (s11-vram_oom): remember the loss so the app can stop before touching invalid buffers.
        let device_lost = Arc::new(AtomicBool::new(false));
        let lost_flag = Arc::clone(&device_lost);
        device.set_device_lost_callback(move |reason, msg| {
            lost_flag.store(true, Ordering::Release);
            log::error!("GPU device lost: {reason:?} {msg}");
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("world"),
            source: wgpu::ShaderSource::Wgsl(samp176::source(water118::patch_source(world_source() + &world145::world_extra(), samples)).into()), // water118: depth binding type
        });
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }, samp176::layout_entry(samp176::BINDING)][..if samp176::on() { 2 } else { 1 }], // world176
        });
        // One layout for every texture (diffuse in group 1, normal map in group 2).
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("texture"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ][..if samp176::on() { 1 } else { 2 }], // world176
        });
        let shadow_map = shadow::ShadowMap::new(&device, shadow::ShadowConfig { map_size: options.shadow_map_size.clamp(512, 8192), ..shadow::ShadowConfig::default() }); // world2 // gfx53: menu map size
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("world"),
            bind_group_layouts: &[Some(&globals_layout), Some(&texture_layout), Some(&texture_layout), Some(&shadow_map.layout)], // world2: + shadows
            immediate_size: 0,
        });
        let sky_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sky"),
            bind_group_layouts: &[Some(&globals_layout)],
            immediate_size: 0,
        });
        let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x2, 4 => Float32x2]; // world: + uv1, uv2
        let vertex_layout = [wgpu::VertexBufferLayout {
            array_stride: size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &attributes,
        }];
        struct P<'a> {
            label: &'a str,
            vs: &'a str, // world
            fs: &'a str,
            blend: Option<wgpu::BlendState>,
            depth_write: bool,
            cull: Option<wgpu::Face>,
            bias: wgpu::DepthBiasState,
            a2c: bool,
        }
        let make_with = |p: P, layout: &wgpu::PipelineLayout| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(p.label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(p.vs),
                    compilation_options: Default::default(),
                    buffers: &vertex_layout,
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: p.cull,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(p.depth_write),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: p.bias,
                }),
                multisample: wgpu::MultisampleState {
                    count: samples,
                    mask: !0,
                    alpha_to_coverage_enabled: p.a2c && samples > 1,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(p.fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: p.blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let make = |p: P| make_with(p, &layout);
        // world2: water uses its own group 2 (material maps + constants).
        let water_layout = water::layout(&device);
        let water_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water"),
            bind_group_layouts: &[Some(&globals_layout), Some(&texture_layout), Some(&water_layout), Some(&shadow_map.layout)],
            immediate_size: 0,
        });
        let water118_state = water118::State::new(&device, samples); // water118: group 3 = shadow + scene depth copy
        let clouds146_state = clouds146::State::new(&device, &globals_layout, color_format, DEPTH_FORMAT, samples); // sky146
        let water118_pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water118"),
            bind_group_layouts: &[Some(&globals_layout), Some(&texture_layout), Some(&water_layout), Some(&water118_state.layout)],
            immediate_size: 0,
        });
        let cull = if options.cull_back { Some(wgpu::Face::Back) } else { None };
        // Reverse-Z: a positive bias pulls decals towards the camera.
        let decal_bias = wgpu::DepthBiasState { constant: 8, slope_scale: 1.0, clamp: 0.0 };
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let none = wgpu::DepthBiasState::default();
        // world2: sun shadow depth pipelines (two-sided, light-space depth 0..1).
        let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("world shadow depth"),
            bind_group_layouts: &[Some(&globals_layout), Some(&texture_layout), None, Some(&shadow_map.depth_layout)],
            immediate_size: 0,
        });
        let make_shadow = |label: &str, vs: &str, fs: Option<&str>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&shadow_layout),
                vertex: wgpu::VertexState { module: &shader, entry_point: Some(vs), compilation_options: Default::default(), buffers: &vertex_layout },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, front_face: wgpu::FrontFace::Ccw, cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState { constant: 2, slope_scale: 1.5, clamp: 0.0 },
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: fs.map(|fs| wgpu::FragmentState { module: &shader, entry_point: Some(fs), compilation_options: Default::default(), targets: &[] }),
                multiview_mask: None,
                cache: None,
            })
        };
        let shadow_opaque = make_shadow("shadow opaque", "vs_shadow_world", None);
        let shadow_cutout = make_shadow("shadow cutout", "vs_shadow_cutout", Some(if world145::fencesh_on() { "fs_shadow_cov145" } else { "fs_shadow_cutout" })); // world145
        let bl48 = bindless48::make_bl48(&device, &globals_layout, &shadow_map.layout, color_format, samples, cull, decal_bias, &vertex_layout); // perf48
        let pair47 = if perf47_pair_on() { make_pair47(&device, &globals_layout, &shadow_map.layout, color_format, samples, cull, decal_bias, &vertex_layout) } else { None }; // perf47
        let pipes = Pipelines {
            shadow_opaque, // world2
            shadow_cutout, // world2
            opaque: make(P { label: "opaque", vs: "vs_main", fs: "fs_opaque", blend: None, depth_write: true, cull, bias: none, a2c: false }),
            cutout: make(P {
                label: "cutout",
                vs: "vs_main",
                fs: if samples > 1 { "fs_cutout_a2c" } else { "fs_cutout" },
                blend: None,
                depth_write: true,
                cull: None,
                bias: decal_bias,
                a2c: true,
            }),
            blend: make(P {
                label: "blend",
                vs: "vs_main",
                fs: "fs_blend",
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                depth_write: false,
                cull: None,
                bias: decal_bias,
                a2c: false,
            }),
            water: make_with(P {
                label: "water",
                vs: "vs_main",
                fs: "fs_water_mat", // world2
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                // hud32: water writes depth so the nearest water face wins: overlapping sheets
                // (chunk / sea / volume bottoms and walls) no longer paint over the surface in draw
                // order = no hard-edged darker polygons, no underwater shapes. STILWATER_WATER32=0 old.
                depth_write: water32_on(),
                cull: None,
                bias: none,
                a2c: false,
            }, &water_pipe_layout),
            water118: make_with(P { // water118: same state as 'water', Enhanced fragment shader
                label: "water118",
                vs: "vs_main",
                fs: "fs_water_enh118",
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                depth_write: water32_on(),
                cull: None,
                bias: none,
                a2c: false,
            }, &water118_pipe_layout),
            // world: material layers (alpha blend, depth bias, no depth write)
            decal1: make(P { label: "decal1", vs: "vs_layer1", fs: "fs_layer", blend: Some(wgpu::BlendState::ALPHA_BLENDING), depth_write: false, cull, bias: decal_bias, a2c: false }),
            decal2: make(P { label: "decal2", vs: "vs_layer2", fs: "fs_layer", blend: Some(wgpu::BlendState::ALPHA_BLENDING), depth_write: false, cull, bias: decal_bias, a2c: false }),
            decal0: make(P { label: "decal0", vs: "vs_main", fs: "fs_layer", blend: Some(wgpu::BlendState::ALPHA_BLENDING), depth_write: false, cull: None, bias: decal_bias, a2c: false }), // tex17
            terrain: make(P { label: "terrain", vs: "vs_terrain", fs: "fs_terrain", blend: Some(wgpu::BlendState::ALPHA_BLENDING), depth_write: false, cull, bias: decal_bias, a2c: false }),
            terrain0: make(P { label: "terrain0", vs: "vs_terrain0", fs: "fs_terrain", blend: Some(wgpu::BlendState::ALPHA_BLENDING), depth_write: false, cull, bias: decal_bias, a2c: false }),
            fx: make(P { label: "fx", vs: "vs_main", fs: "fs_fx", blend: Some(additive), depth_write: false, cull: None, bias: none, a2c: false }),
            night: make(P { label: "night40", vs: "vs_night85", fs: "fs_night", blend: Some(additive), depth_write: false, cull, bias: decal_bias, a2c: false }), // night40
            shore: make(P { label: "shore145", vs: "vs_shore145", fs: "fs_shore145", blend: Some(wgpu::BlendState::ALPHA_BLENDING), depth_write: false, cull: None, bias: decal_bias, a2c: false }), // world145
            sky: device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("sky"),
                layout: Some(&sky_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_sky"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, ..Default::default() },
                // Drawn after opaque geometry at the far plane (depth 0): only
                // pixels nothing else covered pass.
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Equal),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_sky"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            }),
        };
        let globals_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("repeat"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: gfx70::anisotropy_clamp(), // perfgpu70: was 16 (tweak 'Anisotropic Filtering', read at start)
            lod_min_clamp: gfx70::texture_lod(), // perfgpu70: tweak 'Texture Detail' (0 = full res)
            ..Default::default()
        });
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: globals_buffer.as_entire_binding() }, wgpu::BindGroupEntry { binding: samp176::BINDING, resource: wgpu::BindingResource::Sampler(&sampler) }][..if samp176::on() { 2 } else { 1 }], // world176: + the shared sampler
        });
        let (width, height) = (width.max(1), height.max(1));
        let depth = make_depth(&device, width, height, samples);
        let msaa = make_msaa(&device, color_format, width, height, samples);
        let fallback = create_texture(
            &device,
            &queue,
            &texture_layout,
            samp176::own(&sampler),
            bc_supported,
            &TextureData::checker("<missing>"),
        );
        let flat_normal = create_texture(
            &device,
            &queue,
            &texture_layout,
            samp176::own(&sampler),
            bc_supported,
            &TextureData::flat_normal("<flat normal>"),
        );
        // tex17: decal layer parameter maps (see `decal_params`).
        let decal_params: Vec<Arc<GpuTexture>> = (0..=16u32)
            .flat_map(|level| [0u8, 64, 128, 192, 255].map(move |g| (level, g))) // deco90: g 64/128/192 = clamp U/V/UV to edge (was [0, 255])
            .map(|(level, g)| {
                let r = ((level * 255 + 8) / 16) as u8;
                let data = TextureData { name: format!("<decal {level} {g}>"), width: 1, height: 1, format: TexFormat::Rg8, levels: vec![vec![r, g]], alpha: AlphaMode::Opaque, border_clear: false };
                create_texture(&device, &queue, &texture_layout, samp176::own(&sampler), bc_supported, &data)
            })
            .collect();
        let overlay = overlay::OverlayGpu::new(&device, &queue, target_format); // hud // look53: target format
        let post53 = if hdr53 { Some(post53::Post53::new(&device, target_format, width, height, &depth, samples)) } else { None }; // look53
        // combat: particle cards (white texture for untextured puffs)
        let white = create_texture(&device, &queue, &texture_layout, samp176::own(&sampler), bc_supported, &TextureData::from_rgba("<white>", 1, 1, vec![255; 4]));
        let particles = particles::ParticleGpu::new(&device, &globals_layout, &texture_layout, color_format, samples, white);
        let ents = Some(entity::EntityGpu::new(
            &device,
            &queue,
            &globals_layout,
            &texture_layout,
            &sampler,
            color_format,
            samples,
            &shadow_map, // world2
        ));
        log::info!("boot62: renderer pipelines/resources {:.2}s (dx12 compiler: WGPU_DX12_COMPILER={:?})", boot62.elapsed().as_secs_f32(), std::env::var("WGPU_DX12_COMPILER").ok());
        let gputs70 = gputs70::GpuTs70::new(&device, &queue); // perfgpu70
        Ok(Self {
            gputs70, // perfgpu70
            scale70: 1.0, // perfgpu70
            upload_belt: None, // perf24
            upring176: std::sync::Mutex::new(upring176::UpRing::new(&device)), // world176
            device,
            queue,
            device_lost, // scene12
            adapter_info,
            bc_supported,
            target,
            color_format,
            samples,
            width,
            height,
            depth,
            msaa,
            pipes,
            globals_buffer,
            globals_group,
            texture_layout,
            sampler,
            fallback,
            flat_normal,
            decal_params, // tex17
            textures: HashMap::new(),
            tex_epoch: 0, // tex29
            lighting: Lighting::default(),
            display_options: [0.5, 0.5], // s7-options: normalized menu defaults
            detail_cull: 0.004,
            mdi47: std::sync::Mutex::new(None), // perf47
            pair47, // perf47
            bl48, // perf48
            ents,
            overlay, // hud
            particles, // combat
            shadow: shadow_map, // world2
            shadows_on: true,
            pool39: Default::default(), // perf39
            water_layout, // world2
            water118: water118_state, // water118
            clouds146: clouds146_state, // sky146
            post53, // look53
            drug178: drug178::State::new(target_format), // drug178
        })
    }

    /// look53: post-process settings (graphics menu). No effect unless the renderer
    /// was created with STILWATER_HDR53=1 (see `post_available`).
    pub fn set_post(&mut self, s: PostSettings) {
        if let Some(p) = &mut self.post53 { p.settings = s; }
    }

    /// look53: current post settings (env defaults when the post pass is off).
    pub fn post(&self) -> PostSettings {
        self.post53.as_ref().map_or_else(PostSettings::from_env, |p| p.settings)
    }

    /// look53: true when the HDR scene target + post pass exist (else 'restart required').
    pub fn post_available(&self) -> bool {
        self.post53.is_some()
    }

    /// gfx53: switch vsync live (window surfaces only; offscreen targets ignore it).
    pub fn set_vsync(&mut self, on: bool) {
        if let Target::Surface { surface, config } = &mut self.target {
            let mode = if on { wgpu::PresentMode::AutoVsync } else { wgpu::PresentMode::AutoNoVsync };
            if config.present_mode != mode {
                config.present_mode = mode;
                surface.configure(&self.device, config);
            }
        }
    }

    /// gfx53: shadows fade out at this view distance (m); live.
    pub fn set_shadow_distance(&mut self, metres: f32) {
        if metres.is_finite() && metres > 10.0 {
            self.shadow.config.max_distance = metres;
        }
    }

    /// world2: turn the sun/moon shadow maps on or off.
    pub fn set_shadows_enabled(&mut self, on: bool) {
        self.shadows_on = on;
    }

    /// s7-options: update display sliders without rebuilding pipelines.
    pub fn set_display_options(&mut self, brightness: f32, gamma: f32) {
        let sane = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.5 };
        self.display_options = [sane(brightness), sane(gamma)];
    }

    /// world2: flip the sun/moon shadow maps; returns the new state.
    pub fn toggle_shadows(&mut self) -> bool {
        self.shadows_on = !self.shadows_on;
        self.shadows_on
    }

    pub fn shadows_enabled(&self) -> bool {
        self.shadows_on
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// MSAA sample count in use (1 = off).
    /// scene12 (s11-vram_oom): true after wgpu reported device loss (e.g. out of VRAM).
    pub fn device_lost(&self) -> bool {
        self.device_lost.load(Ordering::Acquire)
    }

    pub fn samples(&self) -> u32 {
        self.samples
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let (width, height) = (width.max(1), height.max(1));
        if (width, height) == (self.width, self.height) {
            return;
        }
        self.width = width;
        self.height = height;
        self.rebuild70(); // perfgpu70: depth/msaa/post at the render-scaled size
        match &mut self.target {
            Target::Surface { surface, config } => {
                config.width = width;
                config.height = height;
                surface.configure(&self.device, config);
            }
            Target::Offscreen { texture } => *texture = make_offscreen(&self.device, width, height),
        }
    }

    /// perfgpu70: scene target size = window x render scale (only with the HDR scene target, else 1:1).
    fn scene_size70(&self) -> (u32, u32) {
        let s = self.scale70;
        if (s - 1.0).abs() < 1e-3 || self.post53.is_none() { return (self.width, self.height); }
        (((self.width as f32 * s).round() as u32).clamp(16, 8192), ((self.height as f32 * s).round() as u32).clamp(16, 8192))
    }

    /// perfgpu70: (re)create the depth / MSAA / post scene targets at the scene size.
    fn rebuild70(&mut self) {
        let (w, h) = self.scene_size70();
        self.depth = make_depth(&self.device, w, h, self.samples);
        self.msaa = make_msaa(&self.device, self.color_format, w, h, self.samples);
        if let Some(p) = &mut self.post53 { p.resize(&self.device, w, h, &self.depth); } // look53
    }

    /// perfgpu70: follow gfx70::render_scale (tweak 'Render Scale'); 5 % steps.
    fn apply70(&mut self) {
        self.belt_trim148(); // mem148 BELTTRIM148 (#259)
        self.gpu_report148(); // mem148 HEAP148 diag
        let s = if self.post53.is_some() { (gfx70::render_scale() * 20.0).round() / 20.0 } else { 1.0 };
        if (s - self.scale70).abs() > 1e-3 {
            self.scale70 = s;
            self.rebuild70();
            let (w, h) = self.scene_size70();
            log::info!("perfgpu70: render scale {s:.2} -> scene {w}x{h} (window {}x{})", self.width, self.height);
        }
    }

    /// A resident texture by (case-insensitive) name.
    pub fn texture(&self, name: &str) -> Option<Arc<GpuTexture>> {
        self.textures.get(&texture_key(name)).and_then(Weak::upgrade)
    }

    pub fn has_texture(&self, name: &str) -> bool {
        self.texture(name).is_some()
    }

    /// Number of live textures and their total GPU bytes.
    pub fn texture_stats(&mut self) -> (usize, usize) {
        self.textures.retain(|_, w| w.strong_count() > 0);
        let bytes = self.textures.values().filter_map(Weak::upgrade).map(|t| t.bytes).sum();
        (self.textures.len(), bytes)
    }

    /// mods176: forget these textures (lower-case names without extension): the next upload of the name makes a new one even while
    /// something still draws with the old one (the mod set changed).
    pub fn forget_textures176(&mut self, stems: &std::collections::HashSet<String>) {
        self.textures.retain(|k, _| !stems.contains(k.rsplit_once('.').map_or(k.as_str(), |x| x.0)));
        self.tex_epoch = self.tex_epoch.wrapping_add(1);
    }

    /// Upload a texture and register it in the cache. If a live texture with
    /// the same name exists it is returned instead.
    pub fn upload_texture(&mut self, data: &TextureData) -> Arc<GpuTexture> {
        let key = texture_key(&data.name);
        if let Some(t) = self.textures.get(&key).and_then(Weak::upgrade) {
            return t;
        }
        let t0 = std::time::Instant::now(); // render15: upload timing
        let p175 = staged::Probe175::start(); // world175
        let t = match self.belt_create_texture(data) { Some(t) => t, None => self.create_texture(data) }; // perf24: staging belt
        if let Some(p) = p175 { p.end(&self.device, "upload_texture", &data.name); } // world175
        if t0.elapsed().as_secs_f32() > 0.008 { log::warn!("perf24: upload_texture {} {}x{} took {:.1} ms", data.name, data.width, data.height, t0.elapsed().as_secs_f32() * 1000.0); } // perf24
        TEX_UPLOAD_US.fetch_add(t0.elapsed().as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
        TEX_UPLOAD_N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.textures.insert(key, Arc::downgrade(&t));
        self.tex_epoch = self.tex_epoch.wrapping_add(1); // tex29
        t
    }

    /// world176 #314: send the recorded uploads; runs right before every submit.
    pub(crate) fn upring_flush176(&self) {
        if let Ok(mut r) = self.upring176.lock() { r.flush(&self.queue); }
    }
    /// world176 #314: queue.write_buffer through the reused upload memory.
    pub(crate) fn upload_buffer176(&self, dst: &wgpu::Buffer, off: u64, bytes: &[u8]) {
        match self.upring176.lock() { Ok(mut r) if upring176::on() => r.write_buffer(&self.device, &self.queue, dst, off, bytes), _ => self.queue.write_buffer(dst, off, bytes) }
    }

    fn create_texture(&self, data: &TextureData) -> Arc<GpuTexture> {
        create_texture(&self.device, &self.queue, &self.texture_layout, samp176::own(&self.sampler), self.bc_supported, data)
    }

    /// Upload a (sanitized) mesh. Textures are looked up in the cache by name;
    /// missing diffuse textures draw with a grey checker, missing normal maps
    /// with a flat normal. `Opaque` draws are refined by the texture's alpha.
    pub fn upload_mesh(&mut self, mesh: &MeshData) -> Option<GpuMesh> {
        if mesh.indices.is_empty() || mesh.positions.is_empty() {
            return None;
        }
        if pool71_on() && let Some(m) = self.upload_mesh_pool71(mesh) { return Some(m); } // perf71: SR2 chunks share pool blocks
        // render15: pack vertices straight into the mapped GPU buffer (was a
        // Vec<Vertex> of up to tens of MB + a second copy in create_buffer_init,
        // on the main thread for every streamed chunk).
        let t0 = std::time::Instant::now(); // render15: upload timing
        let vcount = mesh.positions.len();
        let vertex = mapped_buffer(&self.device, &mesh.name, (vcount * size_of::<Vertex>()) as u64, wgpu::BufferUsages::VERTEX, |emit| {
            // Small reusable block (cache-resident), streamed into the mapping.
            let mut block: Vec<Vertex> = Vec::with_capacity(4096.min(vcount));
            for start in (0..vcount).step_by(4096) {
                block.clear();
                block.extend((start..(start + 4096).min(vcount)).map(|i| Vertex {
                    pos: mesh.positions[i],
                    normal: mesh.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]),
                    uv: mesh.uvs.get(i).copied().unwrap_or([0.0, 0.0]),
                    uv1: mesh.uvs1.get(i).copied().unwrap_or([0.0, 0.0]), // world
                    uv2: mesh.uvs2.get(i).copied().unwrap_or([0.0, 0.0]), // world
                }));
                emit(bytemuck::cast_slice(&block));
            }
        });
        let (mesh_min, mesh_max) = mesh.bounds();
        let mut draws = self.resolve_draws(&mesh.name, &mesh.draws, mesh_min, mesh_max); // render15: shared with staged uploads
        let t1 = t0.elapsed().as_secs_f32() * 1000.0;
        // Group draws by kind and texture to reduce state changes.
        draws.sort_by_key(|d| if sloppy93_on() && d.kind == DrawKind::Blend { (d.kind, 0, 0) } else { (d.kind, Arc::as_ptr(&d.texture) as usize, Arc::as_ptr(&d.normal) as usize) }); // sloppy93: blend draws keep material order (glass tint, then its overlays)
        // render14: lay the index buffer out in sorted draw order, so draws that
        // share kind/texture/normal are contiguous and merge into one draw call
        // per frame (see `merge_runs`). Same triangles, far fewer draw calls.
        // render15: write the sorted ranges straight into the mapped index
        // buffer (no intermediate Vec). Out-of-range draws are dropped.
        draws.retain(|d| (d.first as usize + d.count as usize) <= mesh.indices.len());
        let total: usize = draws.iter().map(|d| d.count as usize).sum();
        let index = mapped_buffer(&self.device, &mesh.name, (total * 4) as u64, wgpu::BufferUsages::INDEX, |emit| {
            let mut at = 0usize;
            for d in draws.iter_mut() {
                let (a, n) = (d.first as usize, d.count as usize);
                emit(bytemuck::cast_slice(&mesh.indices[a..a + n]));
                d.first = at as u32;
                at += n;
            }
        });
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        if ms > 10.0 {
            let tus = TEX_UPLOAD_US.swap(0, std::sync::atomic::Ordering::Relaxed);
            let tn = TEX_UPLOAD_N.swap(0, std::sync::atomic::Ordering::Relaxed);
            log::info!("render15 upload_mesh {}: {:.1} ms (vertices+draws {:.1}, sort+index {:.1}), {} verts, {} draws; textures since last: {} in {:.1} ms", mesh.name, ms, t1, ms - t1, vcount, draws.len(), tn, tus as f32 / 1000.0);
        }
        Some(GpuMesh {
            vertex,
            index,
            draws,
            min: mesh_min,
            max: mesh_max,
            triangles: mesh.indices.len() / 3,
            bytes: vcount * size_of::<Vertex>() + total * 4,
            block: pool39::unique_id(), // perf39: own buffers
            base_vertex: 0,
            _alloc: None,
            shbundle: Default::default(), // perf40
        })
    }

    /// perf71: `upload_mesh` into the perf39 shared vertex/index blocks (SR2 chunks, doors, sea used own
    /// buffers -> ~430 VB+IB rebinds per frame in the SR2 city). Same vertices, same sorted index layout,
    /// draws offset by the pool's first index + base_vertex. None = could not place (caller falls back).
    fn upload_mesh_pool71(&mut self, mesh: &MeshData) -> Option<GpuMesh> {
        let t0 = std::time::Instant::now();
        let vcount = mesh.positions.len();
        let (mesh_min, mesh_max) = mesh.bounds();
        let mut draws = self.resolve_draws(&mesh.name, &mesh.draws, mesh_min, mesh_max);
        draws.sort_by_key(|d| if sloppy93_on() && d.kind == DrawKind::Blend { (d.kind, 0, 0) } else { (d.kind, Arc::as_ptr(&d.texture) as usize, Arc::as_ptr(&d.normal) as usize) }); // sloppy93: blend draws keep material order (glass tint, then its overlays)
        draws.retain(|d| (d.first as usize + d.count as usize) <= mesh.indices.len());
        let total: usize = draws.iter().map(|d| d.count as usize).sum();
        if total == 0 { return None; }
        let stride = size_of::<Vertex>();
        let pl = self.pool39.place(&self.device, vcount * stride, total * 4, stride)?;
        let verts: Vec<Vertex> = (0..vcount).map(|i| Vertex {
            pos: mesh.positions[i],
            normal: mesh.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]),
            uv: mesh.uvs.get(i).copied().unwrap_or([0.0, 0.0]),
            uv1: mesh.uvs1.get(i).copied().unwrap_or([0.0, 0.0]),
            uv2: mesh.uvs2.get(i).copied().unwrap_or([0.0, 0.0]),
        }).collect();
        self.upload_buffer176(&pl.vbuf, pl.v_byte, bytemuck::cast_slice(&verts)); // world176
        let mut idx: Vec<u32> = Vec::with_capacity(total);
        for d in draws.iter_mut() {
            let (a, n) = (d.first as usize, d.count as usize);
            d.first = pl.first_index + idx.len() as u32;
            idx.extend_from_slice(&mesh.indices[a..a + n]);
        }
        self.upload_buffer176(&pl.ibuf, pl.i_byte, bytemuck::cast_slice(&idx)); // world176
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        if ms > 10.0 { log::info!("perf71 pooled upload_mesh {}: {:.1} ms, {} verts, {} draws", mesh.name, ms, vcount, draws.len()); }
        Some(GpuMesh {
            vertex: pl.vbuf.clone(),
            index: pl.ibuf.clone(),
            draws,
            min: mesh_min,
            max: mesh_max,
            triangles: mesh.indices.len() / 3,
            bytes: vcount * stride + total * 4,
            block: pl.block,
            base_vertex: pl.base_vertex,
            _alloc: Some(pl.alloc),
            shbundle: Default::default(),
        })
    }

    /// render15: resolve draw ranges against the texture cache (original
    /// order; layers follow their base). Shared by `upload_mesh` and the
    /// staged `finish_mesh_upload`.
    fn resolve_draws(&self, name: &str, src: &[DrawRange], mesh_min: Vec3, mesh_max: Vec3) -> Vec<GpuDraw> {
        let mut draws: Vec<GpuDraw> = Vec::with_capacity(src.len());
        // world: kind of the last base (non-layer) draw; layers follow their base.
        let mut base_kind = DrawKind::Opaque;
        let tex18_old = std::env::var_os("STILWATER_TEX18_OLD").is_some(); // tex18: A/B
        for d in src.iter().filter(|d| d.index_count > 0) {
            let resident = d.texture.as_deref().and_then(|n| self.texture(n));
            // perf71: '<rgba71 r g b a>' = a 1x1 colour (SR2 glass tint), made here.
            let resident = resident.or_else(|| d.texture.as_deref().filter(|n| n.starts_with("<rgba71 ")).map(|n| {
                let v: Vec<u8> = n.trim_start_matches("<rgba71 ").trim_end_matches('>').split_whitespace().filter_map(|x| x.parse().ok()).collect();
                let c = [0usize, 1, 2, 3].map(|i| v.get(i).copied().unwrap_or(128));
                self.create_texture(&TextureData::from_rgba(n, 1, 1, c.to_vec()))
            }));
            if d.kind.is_layer() {
                // world: a layer needs its own texture (no checker overlays), an
                // opaque base under it, and alpha to blend with (decals) or a mask.
                let Some(texture) = resident else { continue };
                let standalone = d.decal.is_some_and(|p| p.standalone) || d.kind == DrawKind::Night; // tex17; night40: also over glass bases
                if base_kind != DrawKind::Opaque && !standalone {
                    continue;
                }
                let normal = if let Some(sp) = d.spec127.filter(|_| d.kind == DrawKind::Night) {
                    // drive127 WINSPEC127: 2x1 parameter map (fs_night textureLoad): texel 0 = Specular_Color rgb + Specular_Alpha (a),
                    // texel 1 = Specular_Map_Amount (rgb) + Specular_Power / 255 (a).
                    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                    let px = vec![q(sp[0]), q(sp[1]), q(sp[2]), q(sp[3]), q(sp[5]), q(sp[5]), q(sp[5]), q(sp[4] / 255.0)];
                    self.create_texture(&TextureData::from_rgba(&format!("<spec127 {px:?}>"), 2, 1, px))
                } else if d.kind == DrawKind::Night && d.night.is_none() && d.normal.is_some() {
                    // sky85: lit-window boost layer: the tod map (baked x c25.x) in the normal slot
                    let Some(m) = d.normal.as_deref().and_then(|n| self.texture(n)) else { continue };
                    m
                } else if d.kind == DrawKind::Night {
                    // night40: Night_Additive_Color as a 1x1 sRGB map in the normal slot.
                    // sky85: colour >= 2 (2 + rgb) = the map is on UV set 1 (alpha 0 -> fs_night samples uv_b).
                    // world86e ARCH86: colour >= 4.5 (5 + rgb) = UV set 0 and x the texture alpha (alpha 128 -> fs_night).
                    let n = d.night.unwrap_or([1.0; 3]); let ar86 = n[0] >= 4.5; let uv1 = !ar86 && n[0] >= 1.5; let a = if ar86 { 128u8 } else if uv1 { 0u8 } else { 255u8 };
                    let c = n.map(|v| ((if ar86 { v - 5.0 } else if uv1 { v - 2.0 } else { v }).clamp(0.0, 1.0) * 255.0).round() as u8);
                    self.create_texture(&TextureData::from_rgba(&format!("<night {} {} {} {}>", c[0], c[1], c[2], a), 1, 1, vec![c[0], c[1], c[2], a]))
                } else if matches!(d.kind, DrawKind::Terrain | DrawKind::Terrain0) {
                    let Some(mask) = d.normal.as_deref().and_then(|n| self.texture(n)) else { continue };
                    mask
                } else {
                    // s10-menu_church: let decal alpha reach fs_layer. Some
                    // retail decal maps classify opaque even though the
                    // material layer must still be submitted.
                    let _ = texture.alpha;
                    // tex17: decal layers bind their opacity/clamp parameter map here.
                    let p = d.decal.unwrap_or(DecalParams { opacity: 1.0, clamp: false, standalone: false, edge90: 0 }); // deco90: edge90
                    let level = (p.opacity.clamp(0.0, 1.0) * 16.0).round() as usize;
                    // tex18: clamp only stamp decals (transparent border: graffiti, tags); tiling
                    // rust/dirt/seam decals (G09_dirtst_dec on the refinery tanks) wrap as in retail.
                    let clamp = p.clamp && (texture.border_clear || tex18_old);
                    self.decal_params[level * 5 + if clamp { 4 } else { usize::from(p.edge90 & 3) }].clone() // deco90: 5 modes per level (was level * 2 + clamp)
                };
                let (min, max) = match d.bounds {
                    Some((lo, hi)) => (Vec3::from(lo), Vec3::from(hi)),
                    None => (mesh_min, mesh_max),
                };
                draws.push(GpuDraw { kind: d.kind, first: d.first_index, count: d.index_count, texture, normal, min, max, water: None, spec127: d.spec127.is_some() }); // drive127
                continue;
            }
            if d.kind == DrawKind::Fx && resident.is_none() {
                // An additive card with a checker would be a grey slab.
                continue;
            }
            let texture = resident.unwrap_or_else(|| self.fallback.clone());
            let normal = d
                .normal
                .as_deref()
                .and_then(|n| self.texture(n))
                .filter(|t| !std::ptr::eq(Arc::as_ptr(t), Arc::as_ptr(&self.fallback)))
                .unwrap_or_else(|| self.flat_normal.clone());
            let kind = match (d.kind, d.alpha.unwrap_or(texture.alpha)) {
                (DrawKind::Opaque, AlphaMode::Cutout) => DrawKind::Cutout,
                (DrawKind::Opaque, AlphaMode::Blend) => DrawKind::Blend,
                (k, _) => k,
            };
            base_kind = kind; // world
            let (min, max) = match d.bounds {
                Some((lo, hi)) => (Vec3::from(lo), Vec3::from(hi)),
                None => (mesh_min, mesh_max),
            };
            // world2: water draws carry their material constants and maps.
            let water = (kind == DrawKind::Water).then(|| {
                let m = d.water.as_deref().cloned().unwrap_or_default();
                let tex = |n: &Option<String>| {
                    n.as_deref()
                        .and_then(|n| self.texture(n))
                        .filter(|t| !std::ptr::eq(Arc::as_ptr(t), Arc::as_ptr(&self.fallback)))
                        .unwrap_or_else(|| {
                            log::info!("{}: water map {n:?} not resident", name);
                            self.flat_normal.clone()
                        })
                };
                let t = [tex(&m.normal_maps[0]), tex(&m.normal_maps[1]), tex(&m.normal_maps[2]), tex(&m.normal_maps[3]), tex(&m.reflection)];
                water::create(&self.device, &self.water_layout, &self.sampler, &m, t)
            });
            draws.push(GpuDraw { kind, first: d.first_index, count: d.index_count, texture, normal, min, max, water, spec127: false }); // drive127
        }
        draws
    }

    fn write_globals(&self, view: &View) -> Mat4 {
        let vp = view.view_proj(self.width as f32 / self.height as f32);
        let l = &self.lighting;
        let (lk70, ln70) = lights70(l, view.eye); // perfgpu70
        let t = &l.tod;
        let lin = |c: Vec3| Vec3::new(srgb_to_linear(c.x), srgb_to_linear(c.y), srgb_to_linear(c.z));
        let v4 = |v: Vec3, w: f32| [v.x, v.y, v.z, w];
        // Gamma-space light colours (the shader converts the summed light).
        let ambient = t.ambient;
        // render13: retail night is near-black (bench sp20t_night: concrete ~24/255, sky ~0.35x table)
        // while Level_Ambient is HIGHER at night (120,110,110) than midday. Scale ambient down
        // when the sun is down (06-08 / 18-20 ramps; GUESSED calibration). STILWATER_NIGHT=0 disables.
        let day = ((t.hour - 6.0) / 2.0).clamp(0.0, 1.0) * ((20.0 - t.hour) / 2.0).clamp(0.0, 1.0);
        // night39: RETAIL REFERENCE (recomp bench, scene_post off, retail -747,3,36 22:00:
        // _release_test/SaintsRowPC/bench_results/n39_retail_a_nopost_run1.png) frame mean 53/47/44; ours with
        // the 0.40 scale 18/16/16, without it 42/37/36 -> the table ambient is used as-is at night.
        // sp20t_night (render13's reference) was a camera inside a tree. STILWATER_NIGHT39=0 = render13 scale.
        let night39 = std::env::var("STILWATER_NIGHT39").as_deref() != Ok("0");
        let night_on = !night39 && std::env::var("STILWATER_NIGHT").as_deref() != Ok("0");
        let amb_k = if night_on { 0.40 + 0.60 * day } else { 1.0 };
        let r21 = render21_knobs(); // render21: retail look knobs
        // look54: TONE54 - retail bench (recomp, post off) sunlit asphalt at 722,-4,160 14:00 is
        // 54/59/78 sRGB where ours rendered 73/81/105 (x1.33) while shadow cores matched (21/23/28 vs
        // 23/27/35): the sun term is too strong by day, and the zenith-blue ambient add tints shade blue.
        // By day (ramped) sun x STILWATER_TONE54_SUN (0.78) and no zenith add. STILWATER_TONE54=0 = old.
        let (tone_sun, tone_sky) = tone54().map_or((1.0, 0.06), |k| (1.0 - (1.0 - k) * day, 0.06 * (1.0 - day)));
        let amb_sky = (ambient * 1.12 + t.sky[3] * tone_sky) * amb_k * r21.amb;
        let amb_ground = (ambient * 0.62 + t.haze * 0.05) * amb_k * r21.amb;
        let haze_sin = (t.haze_height.clamp(1.0, 60.0)).to_radians().sin();
        // world86e: retail SR2 bb-simple1_s ps#2 sun = lerp(V_light_back_color, V_light_color, w) + V_ambient_render, w = half-Lambert
        // folded by the shadow term; colours = time_of_day.xtbl Tod_Back_Color / Tod_Light_Color x Multiplier / Level_Ambient (gamma).
        let w86 = l.world86[0] > 0.5 && !t.sr1;
        let hard86 = if l.world86[3] >= 0.0 { l.world86[3] } else { t.shadow_hardness }.clamp(0.0, 1.0);
        let lvl86 = (t.ambient - t.light * (1.0 - t.shadow_hardness)).max(Vec3::ZERO);
        let g = Globals {
            view_proj: vp.to_cols_array_2d(),
            inv_view_proj: vp.inverse().to_cols_array_2d(),
            cam: v4(view.eye, l.time),
            light_dir: v4(t.light_dir(), l.normal_strength),
            light_col: v4(if w86 { t.light * l.world86[1] } else { t.light * 1.08 * r21.sun * tone_sun }, l.exposure * r21.exp), // look54: tone_sun; world86e: raw retail
            fill_dir: v4(t.fill_dir(), l.alpha_cutoff),
            fill_col: v4(if w86 { t.fill * l.world86[2] } else { t.fill * 0.6 }, if t.sr1 && facade118_on() { 1.0 } else { 0.0 }), // facade118: w = flat SR1 world ambient; // world86e: raw Tod_Back_Color
            amb_sky: v4(amb_sky, l.far_ambient[0].max(0.0)), // front24: w = far ambient strength
            amb_ground: v4(amb_ground, l.far_ambient[1]), // front24: w = far ambient start (m)
            sun_dir: v4(t.sun_dir(), t.sun_glow_power.clamp(1.0, 256.0)),
            sun_col: v4(lin(t.sun_color), t.sun_glow_strength),
            sun_glow: v4(lin(t.sun_glow), t.stars),
            sky0: v4(lin(t.sky[0]), t.fog_start_d), // look54: w = Fog_Start_Distance
            sky1: v4(lin(t.sky[1]), t.fog_end_d), // look54: w = Fog_End_Distance
            sky2: v4(lin(t.sky[2]), if l.fog_end >= 150.0 && l.fog_start < 1000.0 && (t.sr1 || !fog64_on()) { fog54_amount() } else { 0.0 }), // look54; sr1look64: SR1 tables only: w = FOG54 (0 = old exp haze; creator/smesh scenes keep their fog)
            sky3: v4(lin(t.sky[3]), if fog54_amount() > 0.0 && t.sr1 { fog64_curve() } else { 0.0 }), // sr1look64: w = FOG64 curve exponent (0 = look54 linear mix)
            // s10-menu_clouds: upload the verified retail blend palette.
            // sr1look64: TREE64 - skyb0..2.w = Tree_Ambient / Level_Ambient per channel (gamma), skyb3.w = 2 SR1 world (+1 TREE64 on).
            skyb0: v4(lin(t.sky_blend[0]), tree64_ratio(t)[0]),
            skyb1: v4(lin(t.sky_blend[1]), tree64_ratio(t)[1]),
            skyb2: v4(lin(t.sky_blend[2]), tree64_ratio(t)[2]),
            skyb3: v4(lin(t.sky_blend[3]), if t.sr1 { 2.0 + if tree64_on() { 1.0 } else { 0.0 } } else { 0.0 }), // sr1look64: w = 2 SR1 (+1 TREE64)
            sky_noise: [t.sky_noise[0], t.sky_noise[1], l.night_windows.clamp(0.0, 1.0), sky54_amount().map_or(-1.0, |k| k * day)], // night40: z = night window weight; look54: w = sky haze wash (<0 off)
            haze: v4(lin(t.haze), haze_sin),
            fog: [l.fog_start, l.fog_end.max(l.fog_start + 1.0), l.fog_density, l.fog_falloff],
            fog2: [l.fog_base, t.fog_strength.clamp(0.0, 1.0), r21.sky_sat, r21.sky_k], // render21: zw sky look
            cloud: v4(lin(t.cloud), 0.0),
            cloud_sun: v4(lin(t.cloud_sun), 0.0),
            cloud_new: v4(lin(t.cloud_new), 0.0),
            cloud2: v4(lin(t.cloud2), 0.0),
            cloud_new2: v4(lin(t.cloud_new2), 0.0),
            fog_col: v4(lin(t.fog_color), FOG_COLOR_MIX), // look: the hazy lavender SR1 distance
            display: [self.display_options[0], self.display_options[1], render14_ent_debug(), render15_decal_clamp()], // s7-options; render14: z = entity debug view; render15: w = decal clamp
            local_pos: std::array::from_fn(|i| { let x = l.local_lights[i]; [x.position.x, x.position.y, x.position.z, x.radius.max(0.0)] }),
            local_col: std::array::from_fn(|i| { let x = l.local_lights[i]; [x.color.x, x.color.y, x.color.z, x.intensity.max(0.0) * lk70[i]] }), // perfgpu70: max lights / light distance
            local_count: [ln70 as f32, r21.con, r21.sat, r21.on as u8 as f32], // render21: y contrast, z saturation, w new car paint/glass
            local_spot: std::array::from_fn(|i| { let x = l.local_spots[i]; [x.direction.x, x.direction.y, x.direction.z, x.cos_outer] }), // night38
            local_spot2: std::array::from_fn(|i| { let x = l.local_spots[i]; let t = l.light_tags60[i]; if tag_live60(l, i) { [if t.start >= 0.0 { 2.0 } else { x.cos_inner }, if t.start >= 0.0 { t.start } else { x.start.max(0.0) }, t.group as f32, t.excl as f32] } else { [x.cos_inner, x.start.max(0.0), 0.0, 0.0] } }), // night38; sr2light60: z group, w exclusion mask
            post: { let a = if (0..PointLight::MAX).any(|i| tag_live60(l, i)) { l.char_ambient60 } else { [0.0; 3] }; [self.post53.as_ref().map_or(0.0, |p| p.shader_hdr()), a[0].max(0.0), a[1].max(0.0), a[2].max(0.0)] }, // look53; sr2light60: yzw char ambient
            sky84a: [t.fog_start_d, t.fog_mid_d.max(t.fog_start_d + 1.0), t.fog_end_d.max(t.fog_mid_d + 1.0), if l.sr2_fog84 && !t.sr1 { 1.0 } else { 0.0 }], // sky84
            sky84b: v4(lin(t.fog_color_mid), (t.fog_strength_mid * sky84_k()).clamp(0.0, 1.0)), // sky84
            sky84c: [(t.fog_strength * sky84_k()).clamp(0.0, 1.0), if l.sr2_win85 && !t.sr1 { win85(t.hour) } else { 0.0 }, if l.sr2_win85 && !t.sr1 { 1.0 } else { 0.0 }, glow85()], // sky84; sky85: y lit-window weight, z on, w gain
            world86: if w86 { v4(lvl86, 1.0 + hard86) } else { [0.0; 4] }, // world86e
            char118a: v4(t.char_light, if t.sr1 && charamb118_on() { 1.0 } else { 0.0 }), // light118
            char118b: v4(t.char_mid, amb_k * r21.amb), // light118: same calibration as the level ambient
            char118c: v4(t.char_dark, if t.sr1 && carlook118_on() { 1.0 } else { 0.0 }), // light118 // carlook118: w = SR1 world car paint model for SR2 cars
            night169: [if l.night169[0].is_finite() { l.night169[0].clamp(0.0, 2.0) } else { 1.0 }, 0.0, 0.0, 0.0], // night169
        };
        self.queue.write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&g));
        vp
    }

    /// world2: fit the sun cascades and draw opaque/cut-out world geometry
    /// plus entities into the shadow depth array.
    /// perf38: fit + upload this frame's sun cascades (None = shadows off; the disabled uniform is uploaded).
    fn shadow_frame(&self, view: &View) -> Option<shadow::ShadowFrame> {
        let frame = if self.shadows_on && self.lighting.tod.light.length() > 0.0 {
            shadow::fit_cascades(
                shadow::ShadowCamera {
                    eye: view.eye,
                    forward: view.forward,
                    fov_y_radians: view.fov_y_deg.to_radians(),
                    aspect: self.width as f32 / self.height.max(1) as f32,
                    near: view.near,
                    far: view.far,
                    light_direction: self.lighting.tod.light_dir(),
                },
                self.shadow.config,
            )
        } else {
            None
        };
        let Some(frame) = frame else {
            self.shadow.upload_disabled(&self.queue);
            return None;
        };
        for (i, a) in SH77_EYE.iter().enumerate() { a.store(view.eye[i].to_bits(), Ordering::Relaxed); } // sr1qa77 SHCULL77
        shadow::log149(&frame, self.shadow.config, view.near, view.far, view.forward, self.lighting.tod.light_dir()); // shadow149: cascade splits every 2 s (diag)
        self.shadow.upload(&self.queue, &frame);
        Some(frame)
    }

    fn encode_shadows(&self, encoder: &mut wgpu::CommandEncoder, view: &View, all: &[&GpuMesh], entities: &[entity::Prepared<'_>]) {
        let Some(frame) = self.shadow_frame(view) else { return }; // perf38: split out
        for (ci, cascade) in frame.cascades.iter().enumerate().take(gfx70::shadow_cascades() as usize) { // perfgpu70
            self.encode_cascade(encoder, ci, cascade, all, entities);
            if let Some(g) = &self.gputs70 { g.mark(encoder, 1 + ci as u32); } // perf71: per-cascade GPU stamps (serial path)
        }
    }

    /// perf38: one sun cascade's depth pass (was the loop body of encode_shadows; runs on a worker thread
    /// with STILWATER_PERF38_PAR, own encoder, submitted before the main pass = same GPU order).
    fn encode_cascade(&self, encoder: &mut wgpu::CommandEncoder, ci: usize, cascade: &shadow::Cascade, all: &[&GpuMesh], entities: &[entity::Prepared<'_>]) {
        {
            let Some(mut pass) = self.shadow.begin(encoder, ci) else { return };
            pass.set_bind_group(0, &self.globals_group, &[]);
            if let Some(group) = self.shadow.cascade_bind_group(ci) {
                pass.set_bind_group(3, group, &[]);
            }
            // Opaque first (no texture), then alpha-tested with their texture.
            pass.set_pipeline(&self.pipes.shadow_opaque);
            pass.set_bind_group(1, &self.fallback.bind_group, &[]);
            let mut cut: Vec<(usize, usize)> = Vec::new();
            let mut cur_block = usize::MAX; // perf39: pool block bound in this pass
            // perf40: STILWATER_PERF40_SHBUNDLE (default on): static world casters replay a cached render bundle
            // per (mesh, cascade) (pre-validated -> cheap at finish); cut-outs + entities stay direct below.
            if perf40_shbundle_on() && perf38_diag() & 1 == 0 {
                let mut bundles: Vec<&wgpu::RenderBundle> = Vec::new();
                let diag71 = gputs70::on(); // perf71: bundle tris vs per-draw-culled tris per cascade
                // perf72 SHSPLIT72: a mesh whose per-draw cascade cull drops > 25 % of its opaque tris is drawn
                // directly (only the draws that touch the cascade) instead of replaying its whole-mesh bundle.
                // sh71 (job 8820, city day): bundles put 1950k tris into c0 where 684k touch it (c1 1950k/902k).
                let split72 = shsplit72_on();
                // sr1qa77 SHCULL77: tiny casters dropped per draw (counts in the SHSPLIT72 keep test -> such meshes go direct)
                let k77 = shcull77_k();
                let (tw77, eye77, det77) = (3.0 * k77 * cascade.texel_world, sh77_eye(), k77 * self.detail_cull / gfx70::detail_scale());
                let small77 = |d: &GpuDraw| -> bool {
                    if k77 <= 0.0 { return false; }
                    let diag = (d.max - d.min).length();
                    diag < tw77 || (det77 > 0.0 && diag < det77 * aabb_distance(eye77, d.min, d.max))
                };
                let mut direct: Vec<usize> = Vec::new();
                for (mi, m) in all.iter().enumerate() {
                    if !cascade.touches_aabb(m.min, m.max) { continue; }
                    let (mut tot, mut keep) = (0u32, 0u32);
                    for (di, d) in m.draws.iter().enumerate() {
                        if d.kind == DrawKind::Cutout && cascade.touches_aabb(d.min, d.max) && !small77(d) { cut.push((mi, di)); }
                        if (diag71 || split72 || k77 > 0.0) && d.kind == DrawKind::Opaque {
                            tot += d.count / 3;
                            if cascade.touches_aabb(d.min, d.max) && !small77(d) { keep += d.count / 3; }
                        }
                    }
                    if (split72 || k77 > 0.0) && tot > 0 && (keep as f32) < tot as f32 * shsplit72_keep() {
                        direct.push(mi);
                        if diag71 { gputs70::sh71_add(ci, keep, keep); }
                        continue;
                    }
                    if diag71 && tot > 0 { gputs70::sh71_add(ci, tot, keep); }
                    if let Some(b) = self.shadow_bundles(m).get(ci) { bundles.push(b); }
                }
                if !bundles.is_empty() {
                    cmd_add(7, bundles.len() as u32);
                    pass.execute_bundles(bundles.into_iter());
                    // executing bundles clears the pass state
                    pass.set_bind_group(0, &self.globals_group, &[]);
                    if let Some(group) = self.shadow.cascade_bind_group(ci) { pass.set_bind_group(3, group, &[]); }
                    pass.set_bind_group(1, &self.fallback.bind_group, &[]);
                }
                if !direct.is_empty() { // perf72: per-draw culled casters (contiguous ranges merged)
                    pass.set_pipeline(&self.pipes.shadow_opaque);
                    for mi in direct {
                        let m = all[mi];
                        if cur_block != m.block {
                            pass.set_vertex_buffer(0, m.vertex.slice(..));
                            pass.set_index_buffer(m.index.slice(..), wgpu::IndexFormat::Uint32);
                            cur_block = m.block;
                        }
                        let mut run: Option<(u32, u32)> = None;
                        for d in m.draws.iter().filter(|d| d.kind == DrawKind::Opaque && cascade.touches_aabb(d.min, d.max) && !small77(d)) { // sr1qa77
                            match run {
                                Some((a, b)) if b == d.first => run = Some((a, d.first + d.count)),
                                Some((a, b)) => { pass.draw_indexed(a..b, m.base_vertex, 0..1); cmd_add(7, 1); run = Some((d.first, d.first + d.count)); }
                                None => run = Some((d.first, d.first + d.count)),
                            }
                        }
                        if let Some((a, b)) = run { pass.draw_indexed(a..b, m.base_vertex, 0..1); cmd_add(7, 1); }
                    }
                }
            }
            for (mi, m) in all.iter().enumerate() {
                if perf40_shbundle_on() || perf38_diag() & 1 != 0 || !cascade.touches_aabb(m.min, m.max) { // perf38 diag // perf40
                    continue;
                }
                let mut bound = false;
                let mut run: Option<(u32, u32)> = None; // render14
                let bv = m.base_vertex; // perf39
                for (di, d) in m.draws.iter().enumerate() {
                    if !matches!(d.kind, DrawKind::Opaque | DrawKind::Cutout) || !cascade.touches_aabb(d.min, d.max) {
                        continue;
                    }
                    if d.kind == DrawKind::Cutout {
                        cut.push((mi, di));
                        continue;
                    }
                    if !bound {
                        if cur_block != m.block { // perf39
                            pass.set_vertex_buffer(0, m.vertex.slice(..));
                            pass.set_index_buffer(m.index.slice(..), wgpu::IndexFormat::Uint32);
                            cur_block = m.block;
                        }
                        bound = true;
                    }
                    // render14: no texture in the opaque depth pass -> merge contiguous ranges.
                    match run {
                        Some((a, b)) if b == d.first && merge_on() => run = Some((a, d.first + d.count)),
                        Some((a, b)) => {
                            pass.draw_indexed(a..b, bv, 0..1); cmd_add(7, 1); // perf39
                            run = Some((d.first, d.first + d.count));
                        }
                        None => run = Some((d.first, d.first + d.count)),
                    }
                }
                if let Some((a, b)) = run.take() {
                    pass.draw_indexed(a..b, bv, 0..1); cmd_add(7, 1); // perf39
                }
            }
            if !cut.is_empty() {
                pass.set_pipeline(&self.pipes.shadow_cutout);
                let (mut cur_m, mut cur_t) = (usize::MAX, usize::MAX);
                for (mi, di) in cut {
                    let m = all[mi];
                    let d = &m.draws[di];
                    if cur_m != m.block { // perf39: block, not mesh
                        pass.set_vertex_buffer(0, m.vertex.slice(..));
                        pass.set_index_buffer(m.index.slice(..), wgpu::IndexFormat::Uint32);
                        cur_m = m.block;
                    }
                    let tp = Arc::as_ptr(&d.texture) as usize;
                    if cur_t != tp {
                        pass.set_bind_group(1, &d.texture.bind_group, &[]);
                        cur_t = tp;
                    }
                    pass.draw_indexed(d.first..d.first + d.count, m.base_vertex, 0..1); cmd_add(7, 1); // perf39
                }
            }
            if !entities.is_empty() && perf38_diag() & 2 == 0 { // perf38 diag
                self.draw_shadow_entities(&mut pass, entities, perf38_shcull_on().then_some(cascade)); // perf38
            }
        }
    }

    /// perf40: build (once per mesh) one shadow bundle per cascade: pipeline + groups 0/1/3 + this mesh's
    /// buffers + every opaque draw (contiguous ranges merged; no per-draw cascade cull -> camera independent).
    /// Empty Vec = mesh has no opaque draws.
    fn shadow_bundles<'b>(&self, m: &'b GpuMesh) -> &'b [wgpu::RenderBundle] {
        m.shbundle.get_or_init(|| {
            let mut runs: Vec<(u32, u32)> = Vec::new();
            for d in m.draws.iter().filter(|d| d.kind == DrawKind::Opaque) {
                match runs.last_mut() {
                    Some(r) if r.1 == d.first => r.1 = d.first + d.count,
                    _ => runs.push((d.first, d.first + d.count)),
                }
            }
            if runs.is_empty() { return Vec::new(); }
            (0..shadow::CASCADE_COUNT).filter_map(|ci| {
                let group = self.shadow.cascade_bind_group(ci)?;
                let mut be = self.device.create_render_bundle_encoder(&wgpu::RenderBundleEncoderDescriptor {
                    label: Some("perf40 shadow bundle"),
                    color_formats: &[],
                    depth_stencil: Some(wgpu::RenderBundleDepthStencil { format: wgpu::TextureFormat::Depth32Float, depth_read_only: false, stencil_read_only: true }),
                    sample_count: 1,
                    multiview: None,
                });
                be.set_pipeline(&self.pipes.shadow_opaque);
                be.set_bind_group(0, &self.globals_group, &[]);
                be.set_bind_group(1, &self.fallback.bind_group, &[]);
                be.set_bind_group(3, group, &[]);
                be.set_vertex_buffer(0, m.vertex.slice(..));
                be.set_index_buffer(m.index.slice(..), wgpu::IndexFormat::Uint32);
                for &(a, b) in &runs { be.draw_indexed(a..b, m.base_vertex, 0..1); }
                Some(be.finish(&wgpu::RenderBundleDescriptor { label: Some("perf40 shadow bundle") }))
            }).collect()
        })
    }

    fn encode<'m>(
        &self,
        target: &wgpu::TextureView,
        target_tex: Option<&wgpu::Texture>, // sr2pcrui60: for the gamma-space overlay view
        view: &View,
        meshes: impl IntoIterator<Item = &'m GpuMesh>,
        entities: &[entity::Prepared<'_>],
    ) -> (Vec<wgpu::CommandBuffer>, FrameStats) { // perf38: cascades + main
        let tc71 = std::time::Instant::now(); // perf71: globals + cull + bucket time
        let vp = self.write_globals(view);
        let mut ent_stats = (0usize, 0usize);
        let frustum = Frustum::from_matrix(vp);
        let mut stats = FrameStats::default();

        // Cull meshes, then draw ranges; bucket by pass.
        let all: Vec<&GpuMesh> = meshes.into_iter().collect(); // world2: shadow casters
        let visible: Vec<&GpuMesh> = all
            .iter()
            .copied()
            .filter(|m| {
                let v = frustum.intersects_aabb(m.min, m.max);
                if v {
                    stats.meshes_drawn += 1;
                } else {
                    stats.meshes_culled += 1;
                }
                v
            })
            .collect();
        let eye = view.eye;
        let detail70 = self.detail_cull / gfx70::detail_scale(); // perfgpu70
        let mut solid: Vec<(u8, usize, usize, usize, usize)> = Vec::new();
        let mut water: Vec<(usize, usize)> = Vec::new();
        let mut blend: Vec<(f32, usize, usize)> = Vec::new();
        let mut fx: Vec<(usize, usize)> = Vec::new();
        let mut layers: Vec<(DrawKind, usize, usize, usize)> = Vec::new(); // world
        for (mi, m) in visible.iter().enumerate() {
            let whole_inside = frustum.contains_aabb(m.min, m.max);
            for (di, d) in m.draws.iter().enumerate() {
                if !whole_inside && !frustum.intersects_aabb(d.min, d.max) {
                    stats.draws_culled += 1;
                    continue;
                }
                // look54: lit-window night layers add nothing by day (weight 0): skip them.
                if d.kind == DrawKind::Night && !d.spec127 && self.lighting.night_windows <= 0.001 && !(self.lighting.sr2_win85 && win85(self.lighting.tod.hour) > 0.001) { // sky85; drive127: spec layers by day too
                    continue;
                }
                let dist = aabb_distance(eye, d.min, d.max);
                if detail70 > 0.0
                    && dist > 1.0
                    && (d.max - d.min).length() < detail70 * dist // perfgpu70: / tweak 'Object Detail'
                    && !matches!(d.kind, DrawKind::Water)
                {
                    stats.draws_culled += 1;
                    continue;
                }
                stats.triangles += d.count as usize / 3;
                match d.kind {
                    DrawKind::Opaque | DrawKind::Cutout => solid.push((
                        (d.kind == DrawKind::Cutout) as u8,
                        Arc::as_ptr(&d.texture) as usize,
                        Arc::as_ptr(&d.normal) as usize,
                        mi,
                        di,
                    )),
                    DrawKind::Water => water.push((mi, di)),
                    DrawKind::Blend | DrawKind::Shore => { // world145: + Shore
                        let c = (d.min + d.max) * 0.5;
                        blend.push(((c - eye).length_squared(), mi, di));
                    }
                    DrawKind::Fx => fx.push((mi, di)),
                    // world: terrain layers first, then decal 1, decal 2.
                    DrawKind::Decal1 | DrawKind::Decal2 | DrawKind::Decal0 | DrawKind::Terrain | DrawKind::Terrain0 | DrawKind::Night => { // night40
                        layers.push((d.kind, Arc::as_ptr(&d.texture) as usize, mi, di))
                    }
                }
            }
        }
        solid.sort_unstable();
        // tex18: standalone floating decals (Decal0) keep their mesh draw order (the chunk builder
        // emits them in retail painter order: patches, grime, then markings), not texture order.
        layers.sort_unstable_by_key(|l| (!matches!(l.0, DrawKind::Terrain | DrawKind::Terrain0), l.0, if l.0 == DrawKind::Decal0 { 0 } else { l.1 }, l.2, l.3)); // world
        if sloppy93_on() {
            // sloppy93: equal distances (a glass pane and its overlay share one index range = same bbox centre) were left in
            // arbitrary order by sort_unstable -> the order flipped frame to frame (Sloppy Seconds storefront: dark tint vs pale
            // overlay on top = flicker, job 11983). Stable tie-break: same mesh by index offset (= material order), else mesh address.
            blend.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| {
                let (ma, mb) = (visible[a.1] as *const GpuMesh as usize, visible[b.1] as *const GpuMesh as usize);
                ma.cmp(&mb).then(visible[a.1].draws[a.2].first.cmp(&visible[b.1].draws[b.2].first))
            }));
        } else {
            blend.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        }

        let fog = self.lighting.tod.haze;
        let clear = wgpu::Color {
            r: srgb_to_linear(fog.x) as f64,
            g: srgb_to_linear(fog.y) as f64,
            b: srgb_to_linear(fog.z) as f64,
            a: 1.0,
        };
        let scene53 = self.post53.as_ref().map_or(target, |p| p.hdr_view()); // look53: float scene target
        let (color_view, resolve) = match &self.msaa {
            Some(ms) => (ms, Some(scene53)), // look53
            None => (scene53, None), // look53
        };
        // perf38: STILWATER_PERF38_PAR (default on): the 3 sun cascades are recorded on worker threads
        // (own encoders) while this thread records the main pass; submitted [cascades.., main] = same GPU work/order.
        let ms = |a: std::time::Instant, b: std::time::Instant| (b - a).as_secs_f32() * 1000.0;
        let te0 = std::time::Instant::now();
        CULL71.with(|c| c.set(ms(tc71, te0))); // perf71
        let par = perf38_par_on();
        let sh1 = !par && shthread146_on(); // gpu146 SHTHREAD146: one worker records + finishes all cascades (same encoder order as serial)
        let sh_frame = if par || sh1 { self.shadow_frame(view) } else { None }; // gpu146: + sh1
        let ta48 = std::time::Instant::now(); // perf48: te0..te1 split
        let mut pre_enc48 = if bindless48::perf48_encfirst_on() { Some(self.device.create_command_encoder(&Default::default())) } else { None }; // perf48: STILWATER_PERF48_ENCFIRST=1
        let all_ref = &all;
        std::thread::scope(|scope| {
        let nc70 = gfx70::shadow_cascades() as usize; // perfgpu70: tweak 'Shadow Cascades'
        let hs: Vec<_> = sh_frame.iter().filter(|_| par).flat_map(|f| f.cascades.iter().enumerate()).filter(|(ci, _)| *ci < nc70).map(|(ci, c)| {
            scope.spawn(move || {
                let mut e = self.device.create_command_encoder(&Default::default());
                self.encode_cascade(&mut e, ci, c, all_ref, entities);
                if let Some(g) = &self.gputs70 { g.mark(&mut e, 1 + ci as u32); } // perfgpu70
                e.finish()
            })
        }).collect();
        let h146 = if sh1 { sh_frame.as_ref().map(|f| scope.spawn(move || { // gpu146 SHTHREAD146: = encode_shadows on a worker
            let mut e = self.device.create_command_encoder(&Default::default());
            for (ci, c) in f.cascades.iter().enumerate().take(nc70) {
                self.encode_cascade(&mut e, ci, c, all_ref, entities);
                if let Some(g) = &self.gputs70 { g.mark(&mut e, 1 + ci as u32); }
            }
            e.finish()
        })) } else { None };
        let tb48 = std::time::Instant::now(); // perf48
        LAST_CMDS.with(|c| c.set([0; 8])); // perf39
        // perf39: serial shadows get their own encoder (submitted first = same GPU order) so their finish is timed in e.shadow.
        let sh_cmd = if !par && !sh1 { let mut e = self.device.create_command_encoder(&Default::default()); self.encode_shadows(&mut e, view, &all, entities); Some(e.finish()) } else { None }; // world2 // perf39
        let tc48 = std::time::Instant::now(); // perf48
        let mut encoder = pre_enc48.take().unwrap_or_else(|| self.device.create_command_encoder(&Default::default())); // perf48
        let ws146 = wsplit146_on(); // gpu146 WSPLIT146: world solid + layer pass in its own encoder, finished on a worker
        let mut enc_a146 = if ws146 { Some(self.device.create_command_encoder(&Default::default())) } else { None };
        let mut h_a146 = None;
        if let Some(g) = &self.gputs70 { g.mark(enc_a146.as_mut().unwrap_or(&mut encoder), 4); } // perfgpu70 // gpu146
        let te1 = std::time::Instant::now();
        bindless48::sub48([ms(te0, ta48), ms(ta48, tb48), ms(tb48, tc48), ms(tc48, te1)]); // perf48
        // water118: Enhanced water visible -> split the world pass before the water draws and copy the scene depth.
        let wd118 = if !water.is_empty() && water118::enhanced() { self.water118.prepare(&self.device, &self.shadow, self.color_format) } else { None }; // ssr118: + colour format
        let split118 = wd118.is_some();
        if vis166_wlog() { // vis166 (#300 QA only, STILWATER_VIS166_WLOG=1): per-frame water draw list + SSR state
            let h = water.iter().fold(0u64, |h, &(mi, di)| h.wrapping_mul(1_000_003).wrapping_add((mi as u64) << 20 | di as u64));
            let wm: Vec<String> = water.iter().take(6).map(|&(mi, di)| { let d = &visible[mi].draws[di]; format!("{mi}/{di} y{:.2}..{:.2}", d.min.y, d.max.y) }).collect();
            log::info!("vis166 wlog: water {} hash {h:x} split {} ssr {} blend {} solid {} eye {:.2?} [{}]", water.len(), wd118.is_some(), wd118.as_ref().is_some_and(|w| w.3.is_some()), blend.len(), solid.len(), view.eye, wm.join(" "));
        }
        let ssr118 = wd118.as_ref().and_then(|w| w.3.as_ref()); // ssr118: opaque half resolves into the SSR scene colour (MSAA only)
        let color_store118 = if resolve.is_some() { wgpu::StoreOp::Discard } else { wgpu::StoreOp::Store };
        let depth_store118 = if self.post53.as_ref().is_some_and(|p| p.depth_needed()) { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard };
        {
            let mut pass = enc_a146.as_mut().unwrap_or(&mut encoder).begin_render_pass(&wgpu::RenderPassDescriptor { // gpu146: enc_a146 when WSPLIT146
                label: Some("world"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color_view,
                    depth_slice: None,
                    resolve_target: if ws146 { None } else if split118 { ssr118 } else { resolve }, // water118: resolved by the second half // ssr118 // gpu146: the entity half resolves
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        // The MSAA buffer is only needed until it is resolved.
                        store: if split118 || ws146 { wgpu::StoreOp::Store } else { color_store118 }, // water118 // gpu146
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: if split118 || ws146 { wgpu::StoreOp::Store } else { depth_store118 } }), // look53: SSAO reads it // water118 // gpu146
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            }).forget_lifetime(); // water118: the pass may end early (depth copy)
            pass.set_bind_group(0, &self.globals_group, &[]);
            pass.set_bind_group(3, &self.shadow.bind_group, &[]); // world2

            let mut st = DrawState::default();
            let mut draw = |pass: &mut wgpu::RenderPass<'_>, st: &mut DrawState, mi: usize, di: usize, r: Option<(u32, u32)>| {
                let m = visible[mi];
                let d = &m.draws[di];
                let (first, count) = r.unwrap_or((d.first, d.count)); // render14: merged run
                if st.mesh != m.block { // perf39: pool block, not mesh index
                    pass.set_vertex_buffer(0, m.vertex.slice(..));
                    pass.set_index_buffer(m.index.slice(..), wgpu::IndexFormat::Uint32);
                    st.mesh = m.block;
                    cmd_add(0, 1); // perf39
                }
                let tp = Arc::as_ptr(&d.texture) as usize;
                if st.tex != tp {
                    pass.set_bind_group(1, &d.texture.bind_group, &[]);
                    st.tex = tp;
                    cmd_add(1, 1); // perf39
                }
                let np = Arc::as_ptr(&d.normal) as usize;
                if st.normal != np {
                    pass.set_bind_group(2, &d.normal.bind_group, &[]);
                    st.normal = np;
                    cmd_add(2, 1); // perf39
                }
                pass.draw_indexed(first..first + count, m.base_vertex, 0..1); // perf39: base_vertex
                stats.draw_calls += 1;
                cmd_add(3, 1); // perf39
            };

            let mut current_pass = u8::MAX;
            // render14: contiguous same-state draws -> one call.
            let solid_runs = merge_runs(solid.iter().map(|&(p, t, n, mi, di)| ((p as usize, t, n), mi, di)), &visible);
            perf47_world_diag(&solid_runs, &layers, &visible); // perf47
            let pair = self.pair47.is_some(); // perf47
            let mdi = !pair && perf47_mdi_on() && self.adapter_indirect47(); // perf47
            for &((p, _, _), mi, di, first, count) in solid_runs.iter().filter(|_| perf38_diag() & 4 == 0 && !mdi && !pair) { // perf38 diag // perf47
                let p = p as u8;
                if p != current_pass {
                    pass.set_pipeline(if p == 0 { &self.pipes.opaque } else { &self.pipes.cutout });
                    current_pass = p;
                }
                draw(&mut pass, &mut st, mi, di, Some((first, count)));
            }
            // world: material layers over the solid world.
            let mut current_layer = None;
            let layer_runs = merge_runs(layers.iter().map(|&(k, t, mi, di)| ((k as usize, t, Arc::as_ptr(&visible[mi].draws[di].normal) as usize), mi, di)), &visible);
            if mdi && perf38_diag() & 4 == 0 { // perf47: same runs, same order, one multi-draw per state + pool block
                let sr: Vec<_> = solid_runs.iter().map(|&((p, t, n), mi, di, f, c)| ((p, t, n), mi, di, f, c)).collect();
                ent_stats.0 += self.world_mdi47(&mut pass, &mut st, &visible, &sr, &layer_runs);
            }
            if pair && perf38_diag() & 4 == 0 { // perf47: same runs, same order, texture+normal in one group
                let sr: Vec<Run47> = solid_runs.iter().map(|&((p, t, n), mi, di, f, c)| ((p, t, n), mi, di, f, c)).collect();
                ent_stats.0 += match self.world_bl48(&mut pass, &visible, &sr, &layer_runs) { Some(n) => n, None => self.world_pair47(&mut pass, &mut st, &visible, &sr, &layer_runs) }; // perf48
                st = DrawState::default(); // old-layout draws after this rebind groups 1 + 2
            }
            for &(_, mi, di, first, count) in layer_runs.iter().filter(|_| perf38_diag() & 4 == 0 && !mdi && !pair) { // perf38 diag // perf47
                let k = visible[mi].draws[di].kind;
                if current_layer != Some(k) {
                    pass.set_pipeline(match k {
                        DrawKind::Decal1 => &self.pipes.decal1,
                        DrawKind::Decal2 => &self.pipes.decal2,
                        DrawKind::Decal0 => &self.pipes.decal0, // tex17
                        DrawKind::Terrain0 => &self.pipes.terrain0,
                        DrawKind::Night => &self.pipes.night, // night40
                        _ => &self.pipes.terrain,
                    });
                    current_layer = Some(k);
                }
                draw(&mut pass, &mut st, mi, di, Some((first, count)));
            }

            if let Some(mut ea) = enc_a146.take() { // gpu146 WSPLIT146: end the world half, finish it on a worker, entities + rest continue in the main encoder
                drop(pass);
                h_a146 = Some(scope.spawn(move || { let _ = &mut ea; ea.finish() }));
                pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("world gpu146"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: color_view,
                        depth_slice: None,
                        resolve_target: if split118 { ssr118 } else { resolve },
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: if split118 { wgpu::StoreOp::Store } else { color_store118 } },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.depth,
                        depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: if split118 { wgpu::StoreOp::Store } else { depth_store118 } }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                }).forget_lifetime();
                pass.set_bind_group(0, &self.globals_group, &[]);
                pass.set_bind_group(3, &self.shadow.bind_group, &[]);
                st = DrawState::default();
            }
            // Entities (characters, cars): after the world's solid draws,
            // before the sky.
            let entities = &entities[..entity::ENT_MAIN149.load(Ordering::Relaxed).min(entities.len())]; // shadow149: shadow-only casters not in the main pass
            if !entities.is_empty() && perf38_diag() & 8 == 0 { // perf38 diag
                let (c, t) = self.draw_entities(&mut pass, entities, false);
                ent_stats = (ent_stats.0 + c, ent_stats.1 + t);
            }

            if clouds146::enhanced() { // sky146: Options > Graphics > Clouds = Enhanced (own sky pipeline, group 1 = cloud maps)
                pass.set_pipeline(self.clouds146.pipeline());
                pass.set_bind_group(1, self.clouds146.prepare(&self.device, &self.queue), &[]);
            } else {
                pass.set_pipeline(&self.pipes.sky);
            }
            pass.draw(0..3, 0..1);
            // The sky pipeline's layout has only group 0: rebind afterwards.
            st = DrawState::default();
            pass.set_bind_group(0, &self.globals_group, &[]);
            pass.set_bind_group(3, &self.shadow.bind_group, &[]); // world2

            if let Some((src118, dst118, _, _)) = &wd118 { // water118: end the opaque half, copy its depth, continue
                drop(pass);
                encoder.copy_texture_to_texture(src118.as_image_copy(), dst118.as_image_copy(), src118.size());
                // fix173 WREFL173 (#253): Enhanced clouds -> the water reflects the same sky (256^2 hemisphere map), else alpha 0 = old fbm sky
                if clouds146::enhanced() && clouds146::wrefl173_on() {
                    if self.water118.env173_due() {
                        let g146 = self.clouds146.prepare(&self.device, &self.queue);
                        self.clouds146.draw_env173(&mut encoder, &self.globals_group, g146, self.water118.env173_view());
                    }
                    let _ = self.water118.env173_frame(true);
                } else if self.water118.env173_frame(false) {
                    self.water118.clear_env173(&mut encoder);
                }
                pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("world water118"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: color_view,
                        depth_slice: None,
                        resolve_target: resolve,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: color_store118 },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.depth,
                        depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: depth_store118 }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                }).forget_lifetime();
                pass.set_bind_group(0, &self.globals_group, &[]);
                pass.set_bind_group(3, &self.shadow.bind_group, &[]);
                st = DrawState::default();
            }
            if !water.is_empty() {
                // world2: water binds its material group instead of a normal map.
                pass.set_pipeline(if split118 { &self.pipes.water118 } else { &self.pipes.water }); // water118
                if let Some((_, _, bg118, _)) = &wd118 { pass.set_bind_group(3, bg118, &[]); } // water118: shadow + scene depth
                for &(mi, di) in &water {
                    let m = visible[mi];
                    let d = &m.draws[di];
                    let Some(w) = &d.water else { continue };
                    pass.set_vertex_buffer(0, m.vertex.slice(..));
                    pass.set_index_buffer(m.index.slice(..), wgpu::IndexFormat::Uint32);
                    pass.set_bind_group(1, &d.texture.bind_group, &[]);
                    pass.set_bind_group(2, &w.group, &[]);
                    pass.draw_indexed(d.first..d.first + d.count, m.base_vertex, 0..1); // perf39
                    ent_stats.0 += 1;
                }
                if split118 { pass.set_bind_group(3, &self.shadow.bind_group, &[]); } // water118
                st = DrawState::default();
            }
            if !blend.is_empty() {
                pass.set_pipeline(&self.pipes.blend);
                let mut shore = false; // world145 SHORE145: foam strips between the other blended draws
                for &(_, mi, di) in &blend {
                    let s = visible[mi].draws[di].kind == DrawKind::Shore;
                    if s != shore {
                        pass.set_pipeline(if s { &self.pipes.shore } else { &self.pipes.blend });
                        shore = s;
                    }
                    draw(&mut pass, &mut st, mi, di, None);
                }
            }
            let entities = &entities[..entity::ENT_MAIN149.load(Ordering::Relaxed).min(entities.len())]; // shadow149
            if !entities.is_empty() {
                let (c, t) = self.draw_entities(&mut pass, entities, true);
                ent_stats = (ent_stats.0 + c, ent_stats.1 + t);
                st = DrawState::default();
            }
            // combat: particle cards (own pipelines, group 0 = globals stays bound)
            let pc = self.particles.draw(&mut pass);
            if pc > 0 {
                ent_stats.0 += pc;
                st = DrawState::default();
                pass.set_bind_group(3, &self.shadow.bind_group, &[]); // world2
            }
            if !fx.is_empty() {
                pass.set_pipeline(&self.pipes.fx);
                for &(mi, di) in &fx {
                    draw(&mut pass, &mut st, mi, di, None);
                }
            }
        }
        if let Some(g) = &self.gputs70 { g.mark(&mut encoder, 5); } // perfgpu70
        let te2 = std::time::Instant::now(); // perf38
        if let Some(p) = &self.post53 { // look53: ssao + bloom + tonemap + grade -> target
            let t = &self.lighting.tod; // fx64: frame info for the s64 shader pack (sun shafts, glare, fog, motion blur)
            let l = |c: Vec3| Vec3::new(srgb_to_linear(c.x), srgb_to_linear(c.y), srgb_to_linear(c.z));
            let f64 = post64::Frame64 { vp, eye: view.eye, sun_dir: t.sun_dir(), sun_col: l(t.sun_color), fog_col: l(t.haze) };
            let d178 = self.drug178.begin(&self.device, &self.queue, self.width, self.height); // drug178: drunk / high = one more pass
            p.encode(&self.queue, &mut encoder, d178.as_ref().unwrap_or(target), &f64, (self.width, self.height));
            if d178.is_some() { self.drug178.encode(&self.queue, &mut encoder, target); }
        }
        if let Some(g) = &self.gputs70 { g.mark(&mut encoder, 6); } // perfgpu70
        // hud: screen-space overlay on the resolved target, after the 3D pass.
        self.overlay.encode(&mut encoder, target, target_tex); // sr2pcrui60: + texture
        stats.draw_calls += ent_stats.0;
        stats.triangles += ent_stats.1;
        if let Some(g) = &self.gputs70 { g.finish(&mut encoder); } // perfgpu70: marker 4 + resolve
        let te2b = std::time::Instant::now(); // perf39
        let main_cmd = encoder.finish();
        let te3 = std::time::Instant::now();
        let mut cmds: Vec<wgpu::CommandBuffer> = Vec::new(); // perfgpu70: frame-start marker first
        if let Some(g) = &self.gputs70 { let mut e = self.device.create_command_encoder(&Default::default()); g.mark(&mut e, 0); cmds.push(e.finish()); }
        cmds.extend(hs.into_iter().map(|h| h.join().expect("perf38 shadow thread")));
        cmds.extend(h146.map(|h| h.join().expect("gpu146 shadow thread"))); // gpu146 SHTHREAD146
        cmds.extend(h_a146.map(|h| h.join().expect("gpu146 world thread"))); // gpu146 WSPLIT146: world half before the main encoder
        let te4 = std::time::Instant::now();
        cmds.extend(sh_cmd); // perf39
        cmds.push(main_cmd);
        LAST_ENC_MS.with(|c| c.set([ms(te0, te1), ms(te1, te2), ms(te2, te2b), ms(te2b, te3), ms(te3, te4)])); // perf39
        (cmds, stats)
        })
    }

    /// Draw one frame to the window. Returns `Ok(None)` when the frame was
    /// skipped (minimised, surface lost and reconfigured, timeout).
    pub fn render<'m>(
        &mut self,
        view: &View,
        meshes: impl IntoIterator<Item = &'m GpuMesh>,
    ) -> Result<Option<FrameStats>> {
        self.render_with(view, meshes, &[])
    }

    /// [`Renderer::render`] plus entities (characters, cars).
    pub fn render_with<'m>(
        &mut self,
        view: &View,
        meshes: impl IntoIterator<Item = &'m GpuMesh>,
        entities: &[EntityInstance<'_>],
    ) -> Result<Option<FrameStats>> {
        if self.device_lost() { return Err(anyhow!("GPU device lost; stopping render loop")); } // scene12
        self.apply70(); // perfgpu70
        let t0 = std::time::Instant::now(); // perf21
        let vp = view.view_proj(self.width as f32 / self.height as f32);
        let prepared = self.prepare_entities(vp, entities);
        let Target::Surface { surface, config } = &self.target else {
            return Err(anyhow!("render() needs a window surface; use render_to_image()"));
        };
        let t1 = std::time::Instant::now(); // perf21
        let frame = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                surface.configure(&self.device, config);
                return Ok(None);
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => return Ok(None),
            other => {
                log::warn!("surface: {:?}", std::mem::discriminant(&other));
                surface.configure(&self.device, config);
                return Ok(None);
            }
        };
        let target = frame.texture.create_view(&Default::default());
        let t2 = std::time::Instant::now(); // perf21
        let (cmd, stats) = self.encode(&target, Some(&frame.texture), view, meshes, &prepared); // sr2pcrui60: + texture
        let t3 = std::time::Instant::now(); // perf21
        self.upring_flush176();
        self.queue.submit(cmd); // perf38: Vec
        if let Some(g) = &self.gputs70 { g.after_submit(&self.device); } // perfgpu70
        let t4 = std::time::Instant::now(); // perf21
        frame.present();
        let t5 = std::time::Instant::now(); // perf21
        let ms = |a: std::time::Instant, b: std::time::Instant| (b - a).as_secs_f32() * 1000.0; // perf21
        LAST_CPU_MS.with(|c| c.set([ms(t0, t1), ms(t1, t2), ms(t2, t3), ms(t3, t4), ms(t4, t5)])); // perf21
        gputs70::cpu71(self.gputs70.is_some(), &stats); // perf71: CPU split log (STILWATER_GPUTS70=1)
        Ok(Some(stats))
    }

    /// flicker95 QA: draw one frame into the REAL window swapchain, copy it to a buffer before present, present, read it back
    /// (RGBA8). Only with STILWATER_QA_WIN95=1 (surface created with COPY_SRC). Ok(None) when the surface had no frame.
    pub fn render_with_readback95<'m>(
        &mut self,
        view: &View,
        meshes: impl IntoIterator<Item = &'m GpuMesh>,
        entities: &[EntityInstance<'_>],
    ) -> Result<Option<(u32, u32, Vec<u8>, FrameStats)>> {
        if self.device_lost() { return Err(anyhow!("GPU device lost; stopping render loop")); }
        self.apply70();
        let vp = view.view_proj(self.width as f32 / self.height as f32);
        let prepared = self.prepare_entities(vp, entities);
        let Target::Surface { surface, config } = &self.target else {
            return Err(anyhow!("render_with_readback95() needs a window surface"));
        };
        if !config.usage.contains(wgpu::TextureUsages::COPY_SRC) { return Err(anyhow!("flicker95: surface has no COPY_SRC (set STILWATER_QA_WIN95=1)")); }
        let fmt = config.format;
        let frame = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => { surface.configure(&self.device, config); return Ok(None); }
            _ => return Ok(None),
        };
        let target = frame.texture.create_view(&Default::default());
        let (cmd, stats) = self.encode(&target, Some(&frame.texture), view, meshes, &prepared);
        let (w, h) = (frame.texture.width(), frame.texture.height());
        let bpr = (w * 4).div_ceil(256) * 256;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("readback95"), size: (bpr * h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &frame.texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: Some(h) } },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        self.upring_flush176();
        self.queue.submit(cmd.into_iter().chain([encoder.finish()]));
        frame.present();
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| { let _ = tx.send(r); });
        self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).map_err(|e| anyhow!("poll: {e}"))?;
        rx.recv().context("map callback")?.map_err(|e| anyhow!("map: {e}"))?;
        let mapped = buffer.slice(..).get_mapped_range();
        let bgra = matches!(fmt, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for row in 0..h as usize { rgba.extend_from_slice(&mapped[row * bpr as usize..][..(w * 4) as usize]); }
        drop(mapped);
        buffer.unmap();
        if bgra { for px in rgba.chunks_exact_mut(4) { px.swap(0, 2); } }
        for px in rgba.chunks_exact_mut(4) { px[3] = 255; }
        Ok(Some((w, h, rgba, stats)))
    }

    /// perf23: offscreen frame WITHOUT readback (live QA harness frames that take no
    /// screenshot). Keeps at most one frame in flight like a presented swapchain, so the
    /// harness fps matches the windowed game instead of a full GPU sync + copy every frame.
    pub fn render_offscreen_with<'m>(
        &mut self,
        view: &View,
        meshes: impl IntoIterator<Item = &'m GpuMesh>,
        entities: &[EntityInstance<'_>],
    ) -> Result<FrameStats> {
        static PREV: std::sync::Mutex<Option<wgpu::SubmissionIndex>> = std::sync::Mutex::new(None);
        if self.device_lost() { return Err(anyhow!("GPU device lost; stopping render loop")); }
        self.apply70(); // perfgpu70
        let t0 = std::time::Instant::now(); // perf71
        let vp = view.view_proj(self.width as f32 / self.height as f32);
        let prepared = self.prepare_entities(vp, entities);
        let Target::Offscreen { texture } = &self.target else {
            return Err(anyhow!("render_offscreen_with() needs an offscreen renderer"));
        };
        let target = texture.create_view(&Default::default());
        let t1 = std::time::Instant::now(); // perf71
        let (cmd, stats) = self.encode(&target, Some(texture), view, meshes, &prepared); // sr2pcrui60: + texture
        let t2 = std::time::Instant::now(); // perf71
        self.upring_flush176();
        let idx = self.queue.submit(cmd); // perf38
        if let Some(g) = &self.gputs70 { g.after_submit(&self.device); } // perfgpu70
        let t3 = std::time::Instant::now(); // perf71
        let prev = PREV.lock().ok().and_then(|mut p| p.replace(idx));
        if let Some(prev) = prev {
            let _ = self.device.poll(wgpu::PollType::Wait { submission_index: Some(prev), timeout: None });
        }
        let ms = |a: std::time::Instant, b: std::time::Instant| (b - a).as_secs_f32() * 1000.0; // perf71: same split as render_with ('present' = wait for the previous frame)
        LAST_CPU_MS.with(|c| c.set([ms(t0, t1), 0.0, ms(t1, t2), ms(t2, t3), ms(t3, std::time::Instant::now())]));
        gputs70::cpu71(self.gputs70.is_some(), &stats); // perf71
        Ok(stats)
    }

    /// Draw one frame into the offscreen target and read it back as RGBA8.
    pub fn render_to_image<'m>(
        &mut self,
        view: &View,
        meshes: impl IntoIterator<Item = &'m GpuMesh>,
    ) -> Result<(u32, u32, Vec<u8>, FrameStats)> {
        self.render_to_image_with(view, meshes, &[])
    }

    /// [`Renderer::render_to_image`] plus entities (characters, cars).
    pub fn render_to_image_with<'m>(
        &mut self,
        view: &View,
        meshes: impl IntoIterator<Item = &'m GpuMesh>,
        entities: &[EntityInstance<'_>],
    ) -> Result<(u32, u32, Vec<u8>, FrameStats)> {
        if self.device_lost() { return Err(anyhow!("GPU device lost; stopping render loop")); } // scene12
        self.apply70(); // perfgpu70
        let vp = view.view_proj(self.width as f32 / self.height as f32);
        let prepared = self.prepare_entities(vp, entities);
        let Target::Offscreen { texture } = &self.target else {
            return Err(anyhow!("render_to_image() needs an offscreen renderer"));
        };
        let target = texture.create_view(&Default::default());
        let meshes: Vec<&'m GpuMesh> = meshes.into_iter().collect(); // gpu146: SAME146 renders the frame twice
        let ctl146 = std::env::var("STILWATER_SAME146").as_deref() == Ok("2"); // gpu146: control = off vs off (stateful passes show up here too)
        let same146 = ctl146 || std::env::var("STILWATER_SAME146").as_deref() == Ok("1");
        let mut old146: Option<Vec<u8>> = None;
        if same146 { // gpu146 SAME146: same frame, same process: every gpu146 switch OFF first, then ON; byte compare
            OVR146.store(1, Ordering::Relaxed);
            let (cmd, _) = self.encode(&target, Some(texture), view, meshes.iter().copied(), &prepared);
            old146 = Some(self.readback146(texture, cmd)?);
            OVR146.store(if ctl146 { 1 } else { 2 }, Ordering::Relaxed);
        }
        let (cmd, stats) = self.encode(&target, Some(texture), view, meshes.iter().copied(), &prepared); // sr2pcrui60: + texture
        if same146 {
            OVR146.store(0, Ordering::Relaxed);
            let new = self.readback146(texture, cmd)?;
            let old = old146.unwrap_or_default();
            let n = old.chunks_exact(4).zip(new.chunks_exact(4)).filter(|(a, b)| a != b).count();
            let mx = old.iter().zip(new.iter()).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
            log::info!("gpu146 SAME146: switches off vs {}, same frame: {} of {} px differ (max channel diff {}) shthread146 wsplit146 = {} {}", if ctl146 { "OFF (control)" } else { "on" }, n, new.len() / 4, mx, shthread146_env(), wsplit146_env());
            return Ok((self.width, self.height, new, stats));
        }
        let (w, h) = (self.width, self.height);
        let bpr = (w * 4).div_ceil(256) * 256;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (bpr * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: Some(h) },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        self.upring_flush176();
        self.queue.submit(cmd.into_iter().chain([encoder.finish()])); // perf38
        if let Some(g) = &self.gputs70 { g.after_submit(&self.device); } // perfgpu70
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device
            .poll(wgpu::PollType::Wait { submission_index: None, timeout: None })
            .map_err(|e| anyhow!("poll: {e}"))?;
        rx.recv().context("map callback")?.map_err(|e| anyhow!("map: {e}"))?;
        // scene12 (s11-vram_oom): a lost device invalidates the buffer and wgpu panics here.
        let mapped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| buffer.slice(..).get_mapped_range()))
            .map_err(|_| anyhow!("GPU device lost while mapping readback buffer"))?;
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for row in 0..h as usize {
            rgba.extend_from_slice(&mapped[row * bpr as usize..][..(w * 4) as usize]);
        }
        drop(mapped);
        buffer.unmap();
        Ok((w, h, rgba, stats))
    }

    /// gpu146 SAME146: submit `cmd` + copy the offscreen target, wait, return RGBA8 rows.
    fn readback146(&self, texture: &wgpu::Texture, cmd: Vec<wgpu::CommandBuffer>) -> Result<Vec<u8>> {
        let (w, h) = (self.width, self.height);
        let bpr = (w * 4).div_ceil(256) * 256;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("readback146"), size: (bpr * h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: Some(h) } },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        self.upring_flush176();
        self.queue.submit(cmd.into_iter().chain([encoder.finish()]));
        if let Some(g) = &self.gputs70 { g.after_submit(&self.device); }
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| { let _ = tx.send(r); });
        self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None }).map_err(|e| anyhow!("poll: {e}"))?;
        rx.recv().context("map callback")?.map_err(|e| anyhow!("map: {e}"))?;
        let mapped = buffer.slice(..).get_mapped_range();
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for row in 0..h as usize { rgba.extend_from_slice(&mapped[row * bpr as usize..][..(w * 4) as usize]); }
        drop(mapped);
        buffer.unmap();
        Ok(rgba)
    }

    /// render14: GPU benchmark for `STILWATER_BENCH=N` screenshot runs: render
    /// `n` offscreen frames, waiting for each; returns (encode ms, frame ms) means.
    pub fn bench_frames(&mut self, view: &View, meshes: &[&GpuMesh], entities: &[EntityInstance<'_>], n: u32) -> (f64, f64) {
        let Target::Offscreen { texture } = &self.target else { return (0.0, 0.0) };
        let target = texture.create_view(&Default::default());
        let vp = view.view_proj(self.width as f32 / self.height as f32);
        let (mut enc_ms, mut all_ms) = (0.0f64, 0.0f64);
        for _ in 0..n.max(1) {
            let t0 = std::time::Instant::now();
            let prepared = self.prepare_entities(vp, entities);
            let (cmd, _) = self.encode(&target, None, view, meshes.iter().copied(), &prepared); // sr2pcrui60 (bench: linear overlay)
            enc_ms += t0.elapsed().as_secs_f64() * 1000.0;
            self.upring_flush176();
            self.queue.submit(cmd); // perf38
            let _ = self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None });
            all_ms += t0.elapsed().as_secs_f64() * 1000.0;
        }
        let k = n.max(1) as f64;
        (enc_ms / k, all_ms / k)
    }

    /// combat: particle cards for the next frames (kept until replaced).
    /// `eye` = camera position (sorting). Textures are looked up by name in
    /// the texture cache; missing ones draw white.
    pub fn set_particles(&mut self, eye: Vec3, cards: &[ParticleCard]) {
        replay170::tap(cards); // dir170: replay recorder copy (no-op unless recording)
        let textures = &self.textures;
        let lookup = |n: &str| textures.get(&texture_key(n)).and_then(Weak::upgrade);
        let cor = if post53::corona53_on() { post53::coronas53() } else { Vec::new() }; // look53: lamp coronas
        if cor.is_empty() {
            self.particles.set(&self.device, &self.queue, eye, cards, lookup);
        } else {
            let all: Vec<ParticleCard> = cards.iter().cloned().chain(cor).collect(); // look53
            self.particles.set(&self.device, &self.queue, eye, &all, lookup);
        }
    }

    /// dir170 (#309 replay editor export): render one frame into an own texture (same format as the window / offscreen
    /// target, so every pipeline matches) and read it back as RGBA8. Works in the real windowed game (the swapchain has no
    /// COPY_SRC) and in offscreen QA runs. Nothing is presented.
    pub fn render_export170<'m>(
        &mut self,
        view: &View,
        meshes: impl IntoIterator<Item = &'m GpuMesh>,
        entities: &[EntityInstance<'_>],
    ) -> Result<(u32, u32, Vec<u8>)> {
        if self.device_lost() { return Err(anyhow!("GPU device lost")); }
        self.apply70();
        // main171 REPLAY171: render at the fixed export size (e.g. 1920x1080) whatever the window size: the size-dependent
        // targets (depth / MSAA / post chain) are rebuilt at that size for this frame and restored after the readback.
        // Render scale is 1.0 for the export. The overlay keeps the window viewport (letterbox quads scale with it).
        let swap171 = crate::replay170::export_size171().filter(|s| *s != (self.width, self.height) || (self.scale70 - 1.0).abs() > 1e-3)
            .map(|(ew, eh)| { let old = (self.width, self.height, self.scale70); self.width = ew; self.height = eh; self.scale70 = 1.0; self.rebuild70(); old });
        let vp = view.view_proj(self.width as f32 / self.height as f32);
        let prepared = self.prepare_entities(vp, entities);
        let (fmt, vf): (wgpu::TextureFormat, Vec<wgpu::TextureFormat>) = match &self.target {
            Target::Surface { config, .. } => (config.format, config.view_formats.clone()),
            Target::Offscreen { .. } => (OFFSCREEN_FORMAT, if overlay_gamma_on() { vec![wgpu::TextureFormat::Rgba8Unorm] } else { vec![] }),
        };
        let (w, h) = (self.width.max(1), self.height.max(1));
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dir170 export"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &vf,
        });
        let target = tex.create_view(&Default::default());
        let meshes: Vec<&'m GpuMesh> = meshes.into_iter().collect();
        let (cmd, _) = self.encode(&target, Some(&tex), view, meshes.iter().copied(), &prepared);
        let rb = self.readback146(&tex, cmd);
        if let Some((w0, h0, s0)) = swap171 { self.width = w0; self.height = h0; self.scale70 = s0; self.rebuild70(); } // main171: back to the window
        let mut rgba = rb?;
        if matches!(fmt, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb) { for px in rgba.chunks_exact_mut(4) { px.swap(0, 2); } }
        for px in rgba.chunks_exact_mut(4) { px[3] = 255; }
        Ok((w, h, rgba))
    }

    /// combat: draw no particle cards.
    pub fn clear_particles(&mut self) {
        self.particles.clear();
    }

    /// Flush pending uploads and wait for the GPU (keeps uploads bounded).
    /// `queue.write_*` staging copies are only released by a submit, and
    /// dropped buffers/textures only by a poll: blocking loads that never
    /// render (screenshot, mission shots) must call this or they run the GPU
    /// out of memory (8 GB RTX 4060 at the default 1500 m radius).
    pub fn wait_idle(&self) {
        self.upring_flush176();
        self.queue.submit(std::iter::empty());
        let _ = self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None });
    }
}

/// Currently bound state while encoding (pointers as usize; MAX = none).
struct DrawState {
    mesh: usize,
    tex: usize,
    normal: usize,
}

impl Default for DrawState {
    fn default() -> Self {
        Self { mesh: usize::MAX, tex: usize::MAX, normal: usize::MAX }
    }
}

/// perfgpu70: per-slot intensity factor + loop count for the local lights: gfx70 'Max Dynamic Lights' keeps the
/// nearest N active lights, 'Light Draw Distance' fades lights out over the last 20 % of the distance.
/// The shader loop stops after the last active slot (inactive slots added nothing anyway).
fn lights70(l: &Lighting, eye: Vec3) -> ([f32; PointLight::MAX], u32) {
    let mut k = [1.0f32; PointLight::MAX];
    let ld = gfx70::light_distance();
    let mut act: Vec<(f32, usize)> = Vec::with_capacity(PointLight::MAX);
    for (i, x) in l.local_lights.iter().enumerate() {
        if !(x.radius > 0.0 && x.intensity > 0.0) { k[i] = 0.0; continue; }
        let d = ((x.position - eye).length() - x.radius).max(0.0);
        if ld > 0.0 { k[i] = ((ld - d) / (0.2 * ld)).clamp(0.0, 1.0); }
        if k[i] > 0.0 { act.push((d, i)); }
    }
    let max = gfx70::max_lights().round() as usize;
    if act.len() > max {
        act.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        for &(_, i) in &act[max..] { k[i] = 0.0; }
        act.truncate(max);
    }
    let n = act.iter().map(|&(_, i)| i + 1).max().unwrap_or(0);
    (k, n as u32)
}

fn aabb_distance(p: Vec3, min: Vec3, max: Vec3) -> f32 {
    (p.clamp(min, max) - p).length()
}

/// Write RGBA8 pixels as PNG.
/// Fast compression, no filtering; encoded in memory, then written in one call.
pub fn save_png(path: &std::path::Path, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
    use image::ImageEncoder;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    if rgba.len() != (width as usize) * (height as usize) * 4 {
        return Err(anyhow!("bad image size"));
    }
    let t = std::time::Instant::now();
    let mut buf = Vec::with_capacity(rgba.len() / 2);
    PngEncoder::new_with_quality(&mut buf, CompressionType::Fast, FilterType::NoFilter)
        .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .context("png encode")?;
    let encoded = t.elapsed();
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(path, &buf).with_context(|| format!("write {}", path.display()))?;
    log::info!(
        "png: {} KB, encode {} ms, write {} ms",
        buf.len() / 1024,
        encoded.as_millis(),
        (t.elapsed() - encoded).as_millis()
    );
    Ok(())
}

/// Backends to try, in order. `WGPU_BACKEND` (e.g. `vulkan`, `dx12`, `gl`)
/// overrides. On Windows DX12 comes first: initialising Vulkan can take tens of
/// seconds there when layers/overlays are installed.
fn backend_order() -> Vec<wgpu::Backends> {
    if let Some(b) = wgpu::Backends::from_env() {
        return vec![b];
    }
    if cfg!(windows) {
        vec![wgpu::Backends::DX12, wgpu::Backends::all() - wgpu::Backends::DX12]
    } else {
        vec![wgpu::Backends::all()]
    }
}

fn make_instance(backends: wgpu::Backends) -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    desc.backends = backends;
    wgpu::Instance::new(desc)
}

/// world175 #314: GPU memory block size. wgpu's Performance hint makes the DX12 allocator grow in 128-256 MB blocks; making one costs a long
/// stall on the calling (main) thread. STILWATER_MEMBLOCK175=<MB> = fixed block size, 0 = old Performance hint.
fn mem_hints175() -> wgpu::MemoryHints {
    let mb = std::env::var("STILWATER_MEMBLOCK175").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0);
    if mb == 0 { return wgpu::MemoryHints::Performance; }
    log::info!("memblock175: {mb} MB GPU memory blocks");
    wgpu::MemoryHints::Manual { suballocated_device_memory_block_size: (mb << 20)..(mb << 20) + 1 }
}

fn make_device(adapter: &wgpu::Adapter, options: &Options) -> Result<(wgpu::Device, wgpu::Queue, bool)> {
    let bc = options.allow_bc && adapter.features().contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
    let mut features = wgpu::Features::empty();
    if bc {
        features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
    }
    { // perf48: log what the GPU offers for texture arrays / bindless (no behaviour change)
        let f = adapter.features(); let l = adapter.limits();
        log::info!("perf48 adapter: TEXTURE_BINDING_ARRAY {} SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING {} PARTIALLY_BOUND_BINDING_ARRAY {} MULTI_DRAW_INDIRECT_COUNT {} INDIRECT_FIRST_INSTANCE {} PUSH/IMMEDIATES {} | max_sampled_textures_per_shader_stage {} max_samplers_per_shader_stage {} max_binding_array_elements_per_shader_stage {} max_texture_array_layers {} max_texture_dimension_2d {} max_bind_groups {}",
            f.contains(wgpu::Features::TEXTURE_BINDING_ARRAY), f.contains(wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING), f.contains(wgpu::Features::PARTIALLY_BOUND_BINDING_ARRAY), f.contains(wgpu::Features::MULTI_DRAW_INDIRECT_COUNT), f.contains(wgpu::Features::INDIRECT_FIRST_INSTANCE), f.contains(wgpu::Features::IMMEDIATES),
            l.max_sampled_textures_per_shader_stage, l.max_samplers_per_shader_stage, l.max_binding_array_elements_per_shader_stage, l.max_texture_array_layers, l.max_texture_dimension_2d, l.max_bind_groups);
    }
    features |= gputs70::features(adapter); // perfgpu70
    let mut limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
    if bindless48::perf48_bl_on() && adapter.features().contains(bindless48::bl48_features()) { // perf48: only when asked (OFF = same device as before)
        features |= bindless48::bl48_features();
        if bindless48::perf48_blmdi_on() { features |= wgpu::Features::INDIRECT_FIRST_INSTANCE & adapter.features(); } // perf48: pair id in indirect first_instance
        limits.max_sampled_textures_per_shader_stage = adapter.limits().max_sampled_textures_per_shader_stage;
        limits.max_binding_array_elements_per_shader_stage = adapter.limits().max_binding_array_elements_per_shader_stage;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("stilwater"),
        required_features: features,
        required_limits: limits,
        experimental_features: Default::default(),
        memory_hints: mem_hints175(), // world175
        trace: Default::default(),
    }))
    .context("request device")?;
    if let Some(r) = reserve175::reserve(&device) { std::mem::forget(r); } // world175 RESERVE175 #314 (the renderer lives until exit)
    Ok((device, queue, bc))
}

fn make_depth(device: &wgpu::Device, width: u32, height: u32, samples: u32) -> wgpu::TextureView {
    let tex118 = device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("depth"),
            size: wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: water118::depth_usage(post53::depth_usage()), // look53: + TEXTURE_BINDING for SSAO (STILWATER_HDR53) // water118: + COPY_SRC
            view_formats: &[],
        });
    water118::note_depth(&tex118); // water118: scene depth copy source
    tex118.create_view(&Default::default())
}

fn make_msaa(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
    samples: u32,
) -> Option<wgpu::TextureView> {
    if samples <= 1 {
        return None;
    }
    Some(
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("msaa colour"),
                size: wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default()),
    )
}

fn make_offscreen(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen"),
        size: wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: OFFSCREEN_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: if overlay_gamma_on() { &[wgpu::TextureFormat::Rgba8Unorm] } else { &[] }, // sr2pcrui60
    })
}

fn create_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: Option<&wgpu::Sampler>,
    bc_supported: bool,
    data: &TextureData,
) -> Arc<GpuTexture> {
    let mut format = texture_format(data);
    let valid = texture_valid(data, bc_supported);
    let checker;
    let data = if valid {
        data
    } else {
        log::warn!("texture {}: inconsistent data, using checker", data.name);
        checker = if data.is_linear() { TextureData::flat_normal(&data.name) } else { TextureData::checker(&data.name) };
        format = if checker.is_linear() { wgpu::TextureFormat::Rg8Unorm } else { wgpu::TextureFormat::Rgba8UnormSrgb };
        &checker
    };
    let mip_count = data.levels.len() as u32;
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(&data.name),
        size: wgpu::Extent3d { width: data.width, height: data.height, depth_or_array_layers: 1 },
        mip_level_count: mip_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for level in 0..data.levels.len() {
        write_texture_level(queue, &texture, data, level);
    }
    finish_texture(device, layout, sampler, texture, data)
}

/// render15: wgpu format of a (valid) texture.
pub(crate) fn texture_format(data: &TextureData) -> wgpu::TextureFormat {
    match data.format {
        TexFormat::Rgba8 => wgpu::TextureFormat::Rgba8UnormSrgb,
        TexFormat::Rg8 => wgpu::TextureFormat::Rg8Unorm,
        TexFormat::Bc1 => wgpu::TextureFormat::Bc1RgbaUnormSrgb,
        TexFormat::Bc2 => wgpu::TextureFormat::Bc2RgbaUnormSrgb,
        TexFormat::Bc3 => wgpu::TextureFormat::Bc3RgbaUnormSrgb,
    }
}

/// render15: sizes/levels consistent and the format uploadable.
pub(crate) fn texture_valid(data: &TextureData, bc_supported: bool) -> bool {
    data.width > 0
        && data.height > 0
        && data.width <= 8192
        && data.height <= 8192
        && !data.levels.is_empty()
        && data.levels.len() <= 14
        && (!data.format.is_block() || (bc_supported && data.width % 4 == 0 && data.height % 4 == 0))
        && data.levels.iter().enumerate().all(|(l, bytes)| bytes.len() == level_bytes(data, l as u32))
}

/// render15: the wgpu texture for a valid `data` (no level written yet).
pub(crate) fn new_gpu_texture(device: &wgpu::Device, data: &TextureData) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(&data.name),
        size: wgpu::Extent3d { width: data.width, height: data.height, depth_or_array_layers: 1 },
        mip_level_count: data.levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: texture_format(data),
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// render15: upload one mip level.
pub(crate) fn write_texture_level(queue: &wgpu::Queue, texture: &wgpu::Texture, data: &TextureData, level: usize) {
    {
        let bytes = &data.levels[level];
        let (w, h) = level_dims(data, level as u32);
        let unit = data.format.unit_bytes() as u32;
        let (pw, ph, bpr) = if data.format.is_block() {
            (w.div_ceil(4) * 4, h.div_ceil(4) * 4, w.div_ceil(4) * unit)
        } else {
            (w, h, w * unit)
        };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytes,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bpr), rows_per_image: None },
            wgpu::Extent3d { width: pw, height: ph, depth_or_array_layers: 1 },
        );
    }
}

/// render15: view + bind group once every level is written.
pub(crate) fn finish_texture(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, sampler: Option<&wgpu::Sampler>, texture: wgpu::Texture, data: &TextureData) -> Arc<GpuTexture> { // world176: sampler None = shared one in group 0
    let view = texture.create_view(&Default::default());
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(&data.name),
        layout,
        entries: &std::iter::once(wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) })
            .chain(sampler.map(|s| wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(s) }))
            .collect::<Vec<_>>(),
    });
    Arc::new(GpuTexture { bind_group, view, _texture: texture, bytes: data.byte_size(), alpha: data.alpha, border_clear: data.border_clear })
}

/// The world shader source (common part + world part).
fn world_source() -> String {
    // world2: + shadow lookup
    format!("{}\n{}\n{}\n{}", include_str!("common.wgsl"), include_str!("shadow.wgsl"), include_str!("shader.wgsl"), include_str!("water118.wgsl")) // water118
}

fn level_dims(data: &TextureData, level: u32) -> (u32, u32) {
    ((data.width >> level).max(1), (data.height >> level).max(1))
}

fn level_bytes(data: &TextureData, level: u32) -> usize {
    let (w, h) = level_dims(data, level);
    if data.format.is_block() {
        (w.div_ceil(4) * h.div_ceil(4)) as usize * data.format.unit_bytes()
    } else {
        (w * h) as usize * data.format.unit_bytes()
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// Six clip planes extracted from a view-projection matrix (reverse-Z aware:
/// the far plane is z >= 0, the near plane z <= w).
struct Frustum {
    planes: [Vec4; 6],
}

impl Frustum {
    fn from_matrix(m: Mat4) -> Self {
        let r0 = m.row(0);
        let r1 = m.row(1);
        let r2 = m.row(2);
        let r3 = m.row(3);
        let planes = [r3 + r0, r3 - r0, r3 + r1, r3 - r1, r2, r3 - r2];
        Self { planes }
    }

    fn intersects_aabb(&self, min: Vec3, max: Vec3) -> bool {
        for p in &self.planes {
            let v = Vec3::new(
                if p.x >= 0.0 { max.x } else { min.x },
                if p.y >= 0.0 { max.y } else { min.y },
                if p.z >= 0.0 { max.z } else { min.z },
            );
            if p.truncate().dot(v) + p.w < 0.0 {
                return false;
            }
        }
        true
    }

    /// The whole box is inside every plane (its draws need no further test).
    fn contains_aabb(&self, min: Vec3, max: Vec3) -> bool {
        for p in &self.planes {
            let v = Vec3::new(
                if p.x >= 0.0 { min.x } else { max.x },
                if p.y >= 0.0 { min.y } else { max.y },
                if p.z >= 0.0 { min.z } else { max.z },
            );
            if p.truncate().dot(v) + p.w < 0.0 {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse and validate shader.wgsl with naga (the same front end wgpu uses),
    /// so shader errors are caught without a GPU.
    #[test]
    fn shader_validates() {
        let src = &world_source();
        let module = match naga::front::wgsl::parse_str(src) {
            Ok(m) => m,
            Err(e) => panic!("WGSL parse error:\n{}", e.emit_to_string(src)),
        };
        let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty());
        if let Err(e) = v.validate(&module) {
            panic!("WGSL validation error:\n{}", e.emit_to_string(src));
        }
        for ep in ["vs_main", "vs_sky", "fs_opaque", "fs_cutout", "fs_cutout_a2c", "fs_blend", "fs_water", "fs_fx", "fs_sky"] {
            assert!(module.entry_points.iter().any(|e| e.name == ep), "missing entry point {ep}");
        }
    }

    #[test]
    fn perf47_pair_shader_validates() { // perf47: world pair variant
        let src = &world_pair_source().expect("perf47 pair anchors");
        let module = match naga::front::wgsl::parse_str(src) {
            Ok(m) => m,
            Err(e) => panic!("WGSL parse error:\n{}", e.emit_to_string(src)),
        };
        let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty());
        if let Err(e) = v.validate(&module) {
            panic!("WGSL validation error:\n{}", e.emit_to_string(src));
        }
    }

    #[test]
    fn perf48_bindless_shader_validates() { // perf48: world bindless variant
        let src = &bindless48::world_bl48_source().expect("perf48 anchors");
        let module = match naga::front::wgsl::parse_str(src) {
            Ok(m) => m,
            Err(e) => panic!("WGSL parse error:\n{}", e.emit_to_string(src)),
        };
        let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all());
        if let Err(e) = v.validate(&module) {
            panic!("WGSL validation error:\n{}", e.emit_to_string(src));
        }
    }

    #[test]
    fn perf47_inst_shader_validates() { // perf47: instanced entity shader variant
        let src = &entity::entity_inst_source().expect("perf47 anchors");
        let module = match naga::front::wgsl::parse_str(src) {
            Ok(m) => m,
            Err(e) => panic!("WGSL parse error:\n{}", e.emit_to_string(src)),
        };
        let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty());
        if let Err(e) = v.validate(&module) {
            panic!("WGSL validation error:\n{}", e.emit_to_string(src));
        }
        for ep in ["vs_skinned", "vs_skinned_hair", "vs_model", "fs_entity", "fs_entity_hair", "vs_shadow_skinned", "vs_shadow_model"] {
            assert!(module.entry_points.iter().any(|e| e.name == ep), "missing entry point {ep}");
        }
    }

    #[test]
    fn entity_shader_validates() {
        let src = &entity::entity_source();
        let module = match naga::front::wgsl::parse_str(src) {
            Ok(m) => m,
            Err(e) => panic!("WGSL parse error:\n{}", e.emit_to_string(src)),
        };
        let mut v = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty());
        if let Err(e) = v.validate(&module) {
            panic!("WGSL validation error:\n{}", e.emit_to_string(src));
        }
        for ep in ["vs_skinned", "vs_model", "fs_entity", "fs_entity_glass"] {
            assert!(module.entry_points.iter().any(|e| e.name == ep), "missing entry point {ep}");
        }
        assert_eq!(size_of::<SkinVertex>(), 52);
        assert_eq!(size_of::<ModelVertex>(), 48); // car131c: + uv2
    }

    #[test]
    fn globals_size_is_vec4_aligned() {
        assert_eq!(size_of::<Globals>() % 16, 0);
    }

    #[test]
    fn frustum_contains() {
        let v = View { eye: Vec3::ZERO, forward: Vec3::NEG_Z, fov_y_deg: 60.0, near: 0.25, far: 5000.0 };
        let f = Frustum::from_matrix(v.view_proj(1.0));
        assert!(f.contains_aabb(Vec3::new(-1.0, -1.0, -20.0), Vec3::new(1.0, 1.0, -10.0)));
        assert!(!f.intersects_aabb(Vec3::new(-1.0, -1.0, 10.0), Vec3::new(1.0, 1.0, 20.0)));
        assert!(!f.intersects_aabb(Vec3::new(-1.0, -1.0, -6000.0), Vec3::new(1.0, 1.0, -5500.0)));
    }

    #[test]
    fn sanitize_bounds() {
        let mut m = MeshData {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [f32::NAN, 0.0, 0.0]],
            indices: vec![0, 1, 2, 0, 1, 3],
            draws: vec![DrawRange { first_index: 0, index_count: 6, ..Default::default() }],
            ..Default::default()
        };
        m.sanitize();
        assert_eq!(m.indices.len(), 3);
        assert_eq!(m.draws[0].bounds, Some(([0.0; 3], [1.0, 2.0, 0.0])));
    }
}



/// render14: STILWATER_ENT_DEBUG=1 normals, 2 albedo, 3 front_facing/mirror, 4 N.L (entities only).
fn render14_ent_debug() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_ENT_DEBUG").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0))
}

static TEX_UPLOAD_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0); // render15
static TEX_UPLOAD_N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0); // render15

/// render15: create a buffer mapped at creation and let `fill` write its
/// contents in place (size rounded up to COPY_BUFFER_ALIGNMENT, like
/// create_buffer_init). Saves one full CPU copy + allocation per upload.
/// `fill` gets an `emit` that appends bytes sequentially (wgpu 29 mapped
/// views are write-only); it must emit at most `size` bytes.
fn mapped_buffer(device: &wgpu::Device, label: &str, size: u64, usage: wgpu::BufferUsages, fill: impl FnOnce(&mut dyn FnMut(&[u8]))) -> wgpu::Buffer {
    let padded = size.max(4).div_ceil(wgpu::COPY_BUFFER_ALIGNMENT) * wgpu::COPY_BUFFER_ALIGNMENT;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: padded, usage, mapped_at_creation: true });
    {
        let mut view = buffer.slice(..).get_mapped_range_mut();
        let mut at = 0usize;
        let mut emit = |bytes: &[u8]| {
            let end = (at + bytes.len()).min(padded as usize);
            view.slice(at..end).copy_from_slice(&bytes[..end - at]);
            at = end;
        };
        fill(&mut emit);
    }
    buffer.unmap();
    buffer
}

/// render15: STILWATER_DECAL_CLAMP=1 hides decal-layer texels whose UV is outside [0,1].
fn render15_decal_clamp() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    // wall172 PARK172 (#313, default ON, =0 = c171_1): 0.25 = hide only PARKED decal texels (shader.wgsl fs_layer).
    *V.get_or_init(|| if std::env::var("STILWATER_DECAL_CLAMP").as_deref() == Ok("1") { 1.0 } else if std::env::var("STILWATER_PARK172").as_deref() == Ok("0") { 0.0 } else { 0.25 })
}

/// render14: STILWATER_MERGE=0 disables draw-call merging (A/B check).
/// perf40: STILWATER_PERF40_SHBUNDLE=0 = old (world shadow casters recorded draw by draw every frame).
/// perf71: STILWATER_POOL71=0 = old (upload_mesh gives every mesh its own vertex/index buffer).
fn pool71_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| crate::pool39::pool_on() && std::env::var("STILWATER_POOL71").as_deref() != Ok("0"))
}
/// perf72: STILWATER_SHSPLIT72=0 = old (every touching mesh replays its whole-mesh shadow bundle).
fn shsplit72_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_SHSPLIT72").as_deref() != Ok("0"))
}
/// perf72: draw a mesh directly when per-draw cull keeps less than this share of its tris (STILWATER_SHSPLIT72_KEEP, default 0.75).
fn shsplit72_keep() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_SHSPLIT72_KEEP").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.75))
}
/// sr1qa77 SHCULL77: world shadow casters (opaque + cut-out draws) whose AABB diagonal is below
/// k * 3 cascade texels or below k * the main-view small-detail cull at their eye distance are not drawn
/// into that cascade (their shadow would be a few texels). STILWATER_SHCULL77=<k> (0 = old); A/B: STILWATER_AB70=shcull77=<k>.
fn shcull77_k() -> f32 {
    if let Some(v) = gfx70::ab70("shcull77") { return v; }
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_SHCULL77").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(SHCULL77_DEFAULT))
}
const SHCULL77_DEFAULT: f32 = 0.0; // sr1qa77
static SH77_EYE: [std::sync::atomic::AtomicU32; 3] = [std::sync::atomic::AtomicU32::new(0), std::sync::atomic::AtomicU32::new(0), std::sync::atomic::AtomicU32::new(0)]; // sr1qa77
fn sh77_eye() -> Vec3 { Vec3::new(f32::from_bits(SH77_EYE[0].load(Ordering::Relaxed)), f32::from_bits(SH77_EYE[1].load(Ordering::Relaxed)), f32::from_bits(SH77_EYE[2].load(Ordering::Relaxed))) }

fn perf40_shbundle_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF40_SHBUNDLE").as_deref() != Ok("0"))
}

/// sloppy93: deterministic blend order (STILWATER_SLOPPY93=0 = old sort_unstable + texture-grouped blend layout).
pub fn sloppy93_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| { let v = std::env::var("STILWATER_SLOPPY93").map_or(true, |v| v.trim() != "0"); log::info!("sloppy93: deterministic blend order {v} (STILWATER_SLOPPY93=0 old)"); v })
}

fn merge_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_MERGE").as_deref() != Ok("0"))
}

/// render14: merge sorted draws with the same state key, the same mesh and
/// contiguous index ranges into (key, mesh, first draw, first index, count).
fn merge_runs<K: Copy + PartialEq>(items: impl Iterator<Item = (K, usize, usize)>, meshes: &[&GpuMesh]) -> Vec<(K, usize, usize, u32, u32)> {
    let on = merge_on();
    let mut out: Vec<(K, usize, usize, u32, u32)> = Vec::new();
    for (k, mi, di) in items {
        let d = &meshes[mi].draws[di];
        if on && let Some(last) = out.last_mut() && last.0 == k && last.1 == mi && last.3 + last.4 == d.first {
            last.4 += d.count;
            continue;
        }
        out.push((k, mi, di, d.first, d.count));
    }
    out
}

/// render21: retail look calibration (side-by-side vs retail recomp frames:
/// sunlit asphalt ~60/255, shadowed ~22/255, saturated deep greens).
/// STILWATER_R21=0 = pre-render21 look; STILWATER_R21_{AMB,SUN,EXP,CON,SAT} override.
#[derive(Clone, Copy, Debug)]
pub struct Render21Knobs {
    pub on: bool,
    pub amb: f32,
    pub sun: f32,
    pub exp: f32,
    pub con: f32,
    pub sat: f32,
    pub sky_sat: f32,
    pub sky_k: f32,
}

/// look23: character (skinned) tints are display/sRGB values (retail starting tee 0.114 =
/// black): decode them before the linear multiply. Default ON; STILWATER_LOOK23=0 (or
/// STILWATER_R21=0) = old linear tints. STILWATER_R21_TINT=1 still forces it on.
pub fn look23_tint_srgb() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        std::env::var("STILWATER_R21_TINT").as_deref() == Ok("1")
            || (render21_knobs().on && std::env::var("STILWATER_LOOK23").as_deref() != Ok("0") && std::env::var("STILWATER_R21_TINT").as_deref() != Ok("0"))
    })
}

/// facade118: SR1 world uses ONE flat ambient (retail city_main V_ambient_render) instead of the sky/ground hemisphere.
/// STILWATER_FACADE118=0 = old hemisphere.
pub fn facade118_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_FACADE118").as_deref() != Ok("0"))
}

pub fn render21_knobs() -> Render21Knobs {
    static V: std::sync::OnceLock<Render21Knobs> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        let on = std::env::var("STILWATER_R21").as_deref() != Ok("0");
        let f = |k: &str, d: f32, old: f32| -> f32 {
            let d = if on { d } else { old };
            std::env::var(k).ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(d)
        };
        let k = Render21Knobs {
            on,
            amb: f("STILWATER_R21_AMB", 0.78, 1.0) /* s27: was 0.6, user: too dark; retail u07 asphalt L58/med65 vs ours 51/52 */,
            sun: f("STILWATER_R21_SUN", 1.0, 1.0),
            exp: f("STILWATER_R21_EXP", 0.96, 1.0) /* s27: was 0.85 */,
            con: f("STILWATER_R21_CON", 1.06, 1.0) /* s27: was 1.15 (crushed shadows) */,
            sat: f("STILWATER_R21_SAT", 1.04, 1.0) /* s27: was 1.15 (asphalt too yellow vs retail grey) */,
            // unverified (render21 wrap-up): opt-in with STILWATER_R21_SKY=1
            sky_sat: f("STILWATER_R21_SKYSAT", if std::env::var("STILWATER_R21_SKY").as_deref() == Ok("1") { 0.55 } else { 1.0 }, 1.0),
            sky_k: f("STILWATER_R21_SKYK", if std::env::var("STILWATER_R21_SKY").as_deref() == Ok("1") { 0.9 } else { 1.0 }, 1.0),
        };
        log::info!("render21 knobs {k:?}");
        k
    })
}

/// hud32: water surface fixes (depth write, ...). STILWATER_WATER32=0 = old look.
pub fn water32_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_WATER32").as_deref() != Ok("0"))
}

/// perf47: STILWATER_PERF47_DIAG=1 -> every 600 frames log world solid runs vs distinct states
/// (= draws left if each state run became one multi-draw). Diagnostic only.
fn perf47_world_diag<K: PartialEq + Copy>(solid_runs: &[(K, usize, usize, u32, u32)], layers: &[(DrawKind, usize, usize, usize)], visible: &[&GpuMesh]) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if !*ON.get_or_init(|| std::env::var("STILWATER_PERF47_DIAG").as_deref() == Ok("1")) { return; }
    if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 600 != 299 { return; }
    let states = solid_runs.windows(2).filter(|w| w[0].0 != w[1].0).count() + (!solid_runs.is_empty()) as usize;
    let lstates = layers.windows(2).filter(|w| (w[0].0, w[0].1, Arc::as_ptr(&visible[w[0].2].draws[w[0].3].normal)) != (w[1].0, w[1].1, Arc::as_ptr(&visible[w[1].2].draws[w[1].3].normal))).count() + (!layers.is_empty()) as usize;
    let small = solid_runs.iter().filter(|r| r.4 < 96).count();
    log::info!("perf47 wdiag solid runs {} states {} (runs<32 tris {}) | layer draws {} states {} | meshes {}", solid_runs.len(), states, small, layers.len(), lstates, visible.len());
}

/// perf47: STILWATER_PERF47_MDI=1 = world solid + layer draws with the same state (pipeline, texture,
/// normal map, pool block) go out as one multi_draw_indexed_indirect (same draws, same order).
/// Default OFF = old (one draw_indexed per merged run).
fn perf47_mdi_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF47_MDI").as_deref() == Ok("1"))
}

type Run47 = ((usize, usize, usize), usize, usize, u32, u32);

impl Renderer {
    fn adapter_indirect47(&self) -> bool {
        static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *V.get_or_init(|| {
            let ok = self.device.features().contains(wgpu::Features::empty()); // fixed-count multi-draw needs no feature
            log::info!("perf47: world multi-draw indirect ON (STILWATER_PERF47_MDI=1)");
            ok
        })
    }

    /// perf47: record the world solid runs then the layer runs; consecutive runs with the same state
    /// and pool block become one multi_draw_indexed_indirect (args written to mdi47 before submit).
    fn world_mdi47(&self, pass: &mut wgpu::RenderPass<'_>, st: &mut DrawState, visible: &[&GpuMesh], solid: &[Run47], layers: &[Run47]) -> usize {
        // groups: (layer?, start, end) over the two run lists
        let mut groups: Vec<(bool, usize, usize, u32)> = Vec::new();
        let mut args: Vec<u32> = Vec::new();
        for (layer, runs) in [(false, solid), (true, layers)] {
            let mut i = 0;
            while i < runs.len() {
                let (k, mi, ..) = runs[i];
                let mut j = i + 1;
                while j < runs.len() && runs[j].0 == k && visible[runs[j].1].block == visible[mi].block { j += 1; }
                let off = (args.len() / 5) as u32;
                if j - i > 1 {
                    for r in &runs[i..j] {
                        args.extend_from_slice(&[r.4, 1, r.3, visible[r.1].base_vertex as u32, 0]);
                    }
                }
                groups.push((layer, i, j, off));
                i = j;
            }
        }
        let Ok(mut guard) = self.mdi47.lock() else { return 0 };
        if !args.is_empty() {
            let need = (args.len() * 4) as u64;
            if guard.as_ref().is_none_or(|(_, cap)| *cap < need) {
                let cap = need.next_power_of_two().max(64 * 1024);
                *guard = Some((self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("perf47 world mdi"), size: cap, usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }), cap));
            }
            if let Some((b, _)) = guard.as_ref() { self.queue.write_buffer(b, 0, bytemuck::cast_slice(&args)); }
        }
        let buf = if args.is_empty() { None } else { guard.as_ref().map(|(b, _)| b) };
        let mut calls = 0;
        let mut cur_pipe: Option<(bool, usize)> = None;
        for (layer, i, j, off) in groups {
            let runs = if layer { layers } else { solid };
            let ((p, _, _), mi, di, first, count) = runs[i];
            let m = visible[mi];
            let d = &m.draws[di];
            let pk = if layer { d.kind as usize } else { p };
            if cur_pipe != Some((layer, pk)) {
                pass.set_pipeline(if !layer {
                    if p == 0 { &self.pipes.opaque } else { &self.pipes.cutout }
                } else {
                    match d.kind {
                        DrawKind::Decal1 => &self.pipes.decal1,
                        DrawKind::Decal2 => &self.pipes.decal2,
                        DrawKind::Decal0 => &self.pipes.decal0,
                        DrawKind::Terrain0 => &self.pipes.terrain0,
                        DrawKind::Night => &self.pipes.night,
                        _ => &self.pipes.terrain,
                    }
                });
                cur_pipe = Some((layer, pk));
            }
            if st.mesh != m.block {
                pass.set_vertex_buffer(0, m.vertex.slice(..));
                pass.set_index_buffer(m.index.slice(..), wgpu::IndexFormat::Uint32);
                st.mesh = m.block;
                cmd_add(0, 1);
            }
            let tp = Arc::as_ptr(&d.texture) as usize;
            if st.tex != tp { pass.set_bind_group(1, &d.texture.bind_group, &[]); st.tex = tp; cmd_add(1, 1); }
            let np = Arc::as_ptr(&d.normal) as usize;
            if st.normal != np { pass.set_bind_group(2, &d.normal.bind_group, &[]); st.normal = np; cmd_add(2, 1); }
            match (&buf, j - i) {
                (Some(b), n) if n > 1 => pass.multi_draw_indexed_indirect(b, off as u64 * 20, n as u32),
                _ => pass.draw_indexed(first..first + count, m.base_vertex, 0..1),
            }
            calls += 1;
            cmd_add(3, 1);
        }
        calls
    }
}

/// perf47: STILWATER_PERF47_PAIR (default ON since 00:20Z; =0 = old) = world solid/layer draws bind ONE group holding diffuse + normal
/// map (cached per pair) instead of two groups: ~half the world bind-group changes, same shader maths
/// (shader.wgsl text with ntex/nsamp moved to group 1). Default OFF = old.
fn perf47_pair_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF47_PAIR").as_deref() != Ok("0")) // perf47: DEFAULT ON (qa47 GREEN 00:15Z), =0 = old
}

pub(crate) struct Pair47 {
    layout: wgpu::BindGroupLayout,
    opaque: wgpu::RenderPipeline,
    cutout: wgpu::RenderPipeline,
    decal1: wgpu::RenderPipeline,
    decal2: wgpu::RenderPipeline,
    decal0: wgpu::RenderPipeline,
    terrain: wgpu::RenderPipeline,
    terrain0: wgpu::RenderPipeline,
    /// (diffuse ptr, normal ptr) -> group; the Arcs pin the textures so a pointer is never reused
    /// while cached. Cleared when it grows past 3000 pairs.
    cache: std::sync::Mutex<HashMap<(usize, usize), (wgpu::BindGroup, Arc<GpuTexture>, Arc<GpuTexture>)>>,
}

/// perf47: world shader text with the normal map moved into the diffuse group (group 1 bindings 2/3).
pub(crate) fn world_pair_source() -> Option<String> {
    let s = world_source().replace("\r\n", "\n");
    let a = "@group(2) @binding(0) var ntex: texture_2d<f32>;";
    let b = "@group(2) @binding(1) var nsamp: sampler;";
    if s.matches(a).count() != 1 || s.matches(b).count() != 1 { return None; }
    Some(s.replace(a, "@group(1) @binding(2) var ntex: texture_2d<f32>;").replace(b, "@group(1) @binding(3) var nsamp: sampler;"))
}

#[allow(clippy::too_many_arguments)]
fn make_pair47(device: &wgpu::Device, globals_layout: &wgpu::BindGroupLayout, shadow_layout: &wgpu::BindGroupLayout, color_format: wgpu::TextureFormat, samples: u32, cull: Option<wgpu::Face>, decal_bias: wgpu::DepthBiasState, vertex_layout: &[wgpu::VertexBufferLayout<'_>]) -> Option<Pair47> {
    let Some(src) = world_pair_source() else { log::warn!("perf47: world shader anchors moved - PAIR off"); return None };
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("world perf47 pair"), source: wgpu::ShaderSource::Wgsl(samp176::source(src).into()) });
    let tex = |binding| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None };
    let smp = |binding| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None };
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("perf47 texture pair"), entries: &samp176::layout(&[tex(0), smp(1), tex(2), smp(3)]) }); // world176
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("world perf47 pair"), bind_group_layouts: &[Some(globals_layout), Some(&layout), None, Some(shadow_layout)], immediate_size: 0 });
    // same states as Renderer::new make_with(P { .. })
    let make = |label: &str, vs: &str, fs: &str, blend: Option<wgpu::BlendState>, depth_write: bool, cull: Option<wgpu::Face>, bias: wgpu::DepthBiasState, a2c: bool| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&pl),
            vertex: wgpu::VertexState { module: &module, entry_point: Some(vs), compilation_options: Default::default(), buffers: vertex_layout },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, front_face: wgpu::FrontFace::Ccw, cull_mode: cull, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH_FORMAT, depth_write_enabled: Some(depth_write), depth_compare: Some(wgpu::CompareFunction::GreaterEqual), stencil: Default::default(), bias }),
            multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: a2c && samples > 1 },
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(fs), compilation_options: Default::default(), targets: &[Some(wgpu::ColorTargetState { format: color_format, blend, write_mask: wgpu::ColorWrites::ALL })] }),
            multiview_mask: None,
            cache: None,
        })
    };
    let none = wgpu::DepthBiasState::default();
    let ab = Some(wgpu::BlendState::ALPHA_BLENDING);
    log::info!("perf47: world texture+normal pair groups ON (default; STILWATER_PERF47_PAIR=0 = old)");
    Some(Pair47 {
        opaque: make("opaque perf47", "vs_main", "fs_opaque", None, true, cull, none, false),
        cutout: make("cutout perf47", "vs_main", if samples > 1 { "fs_cutout_a2c" } else { "fs_cutout" }, None, true, None, decal_bias, true),
        decal1: make("decal1 perf47", "vs_layer1", "fs_layer", ab, false, cull, decal_bias, false),
        decal2: make("decal2 perf47", "vs_layer2", "fs_layer", ab, false, cull, decal_bias, false),
        decal0: make("decal0 perf47", "vs_main", "fs_layer", ab, false, None, decal_bias, false),
        terrain: make("terrain perf47", "vs_terrain", "fs_terrain", ab, false, cull, decal_bias, false),
        terrain0: make("terrain0 perf47", "vs_terrain0", "fs_terrain", ab, false, cull, decal_bias, false),
        layout,
        cache: std::sync::Mutex::new(HashMap::new()),
    })
}

impl Renderer {
    /// perf47: world runs with pair groups (Night layer keeps the old pipeline + two groups).
    fn world_pair47(&self, pass: &mut wgpu::RenderPass<'_>, st: &mut DrawState, visible: &[&GpuMesh], solid: &[Run47], layers: &[Run47]) -> usize {
        let Some(px) = self.pair47.as_ref() else { return 0 };
        let Ok(mut cache) = px.cache.lock() else { return 0 };
        // drop pairs no mesh uses any more (only the cache holds the Arc) so streamed-out textures free VRAM
        static TICK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if TICK.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 60 == 0 {
            cache.retain(|_, (_, t, n)| Arc::strong_count(t) > 1 && Arc::strong_count(n) > 1);
        }
        // stream86: was 'len > 3000 -> clear': with the far city ring > 3000 pairs are visible, so EVERY bind group was recreated
        // EVERY frame (render main 15-40 ms, 20-27 fps windows in 10752). Unused pairs still go with the 60-frame retain above.
        static CAP86: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        if cache.len() > *CAP86.get_or_init(|| std::env::var("STILWATER_PAIR86_CAP").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(16384)) { cache.clear(); }
        // create missing groups first (the pass borrows them below)
        for r in solid.iter().chain(layers.iter()) {
            let d = &visible[r.1].draws[r.2];
            if d.kind == DrawKind::Night { continue; }
            let k = (Arc::as_ptr(&d.texture) as usize, Arc::as_ptr(&d.normal) as usize);
            if !cache.contains_key(&k) {
                let g = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("perf47 pair"),
                    layout: &px.layout,
                    entries: &samp176::group(&[
                        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&d.texture.view) },
                        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                        wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&d.normal.view) },
                        wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    ]), // world176
                });
                cache.insert(k, (g, d.texture.clone(), d.normal.clone()));
            }
        }
        let mut calls = 0;
        let mut cur_pipe: Option<(bool, usize)> = None;
        let mut cur_pair = (usize::MAX, usize::MAX);
        for (layer, runs) in [(false, solid), (true, layers)] {
            for &((p, _, _), mi, di, first, count) in runs {
                let m = visible[mi];
                let d = &m.draws[di];
                let old = layer && d.kind == DrawKind::Night;
                let pk = if layer { d.kind as usize } else { p };
                if cur_pipe != Some((layer, pk)) {
                    pass.set_pipeline(if !layer {
                        if p == 0 { &px.opaque } else { &px.cutout }
                    } else {
                        match d.kind {
                            DrawKind::Decal1 => &px.decal1,
                            DrawKind::Decal2 => &px.decal2,
                            DrawKind::Decal0 => &px.decal0,
                            DrawKind::Terrain0 => &px.terrain0,
                            DrawKind::Night => &self.pipes.night,
                            _ => &px.terrain,
                        }
                    });
                    cur_pipe = Some((layer, pk));
                }
                if st.mesh != m.block {
                    pass.set_vertex_buffer(0, m.vertex.slice(..));
                    pass.set_index_buffer(m.index.slice(..), wgpu::IndexFormat::Uint32);
                    st.mesh = m.block;
                    cmd_add(0, 1);
                }
                let tp = Arc::as_ptr(&d.texture) as usize;
                let np = Arc::as_ptr(&d.normal) as usize;
                if old {
                    cur_pair = (usize::MAX, usize::MAX);
                    if st.tex != tp { pass.set_bind_group(1, &d.texture.bind_group, &[]); st.tex = tp; cmd_add(1, 1); }
                    if st.normal != np { pass.set_bind_group(2, &d.normal.bind_group, &[]); st.normal = np; cmd_add(2, 1); }
                } else if cur_pair != (tp, np) {
                    let Some((g, _, _)) = cache.get(&(tp, np)) else { continue };
                    pass.set_bind_group(1, g, &[]);
                    cur_pair = (tp, np);
                    st.tex = usize::MAX;
                    st.normal = usize::MAX;
                    cmd_add(1, 1);
                }
                pass.draw_indexed(first..first + count, m.base_vertex, 0..1);
                calls += 1;
                cmd_add(3, 1);
            }
        }
        calls
    }
}

/// look54: share of the time-of-day Haze_Color washed into the daytime sky dome (ramped by the
/// sun, 0 at night). Retail bench l54r_j14 (recomp, post off) zenith 157/163/209 = table zenith
/// 86/123/243 mixed 65% with Haze 182/182/204. STILWATER_SKY54=0 = old saturated table sky and
/// dense stars (None); =<f> = custom amount.
pub fn sky54_amount() -> Option<f32> {
    static K: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *K.get_or_init(|| match std::env::var("STILWATER_SKY54") {
        Ok(v) if v == "0" => None,
        Ok(v) => Some(v.parse::<f32>().unwrap_or(0.65).clamp(0.0, 1.0)),
        Err(_) => Some(0.65),
    })
}

/// look54: daytime sun scale (TONE54); None = off (STILWATER_TONE54=0). STILWATER_TONE54_SUN=<f>.
pub fn tone54() -> Option<f32> {
    static K: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *K.get_or_init(|| {
        if std::env::var("STILWATER_TONE54").as_deref() == Ok("0") { return None; }
        Some(std::env::var("STILWATER_TONE54_SUN").ok().and_then(|v| v.parse().ok()).unwrap_or(0.78))
    })
}

/// look54: FOG54 - retail linear distance fog: mix(colour, Fog_Color, clamp((d - start) / (end -
/// start)) * Fog_Strength) from time_of_day.xtbl (Midday: 0..150 m, 0.5, 200/169/166 warm beige;
/// retail bench l54r_f14 far trees fade to beige by ~100 m, ours stayed crisp + lavender).
/// DEFAULT OFF (not verified by shots at s54 wrap); STILWATER_FOG54=1 = on, =<f> scales the strength.
pub fn fog54_amount() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    // sr1look64: default ON via FOG64 (STILWATER_FOG64=0 = old exp haze); STILWATER_FOG54=<f> still scales.
    *K.get_or_init(|| std::env::var("STILWATER_FOG54").ok().and_then(|v| v.parse().ok()).unwrap_or(if fog64_on() { 1.0 } else { 0.0f32 }).clamp(0.0, 2.0)) // look54
}

/// sr1look64: FOG64 = retail linear table fog (FOG54) with a gamma-space mix and a t^p ramp
/// (near stuff stays clear). STILWATER_FOG64=0 = old exponential haze. Pause-menu API: fog64_on().
/// sky84: QA scale on the retail SR2 fog strengths (STILWATER_SKY84_FOGK, default 1 = retail table).
/// sky85: retail SR2 tod-window ramp (material constants, VERIFIED common values a 0.166 b 0.21 c 0.875 of the day, not inverted):
/// lit outside [b, c] (05:02..21:00), fading over b - a (~1 h) -> 0 by day, 1 from 22:00 to 04:00.
pub fn win85(hour: f32) -> f32 {
    let (a, b, c) = (0.166f32, 0.21f32, 0.875f32);
    let t = hour.rem_euclid(24.0) / 24.0;
    (((t - (b + c) * 0.5).abs() - (c - b) * 0.5) / (b - a)).clamp(0.0, 1.0)
}
/// sky85: lit-window layer gain (STILWATER_SKY85_GLOW, default 1; QA tuning).
pub fn glow85() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| std::env::var("STILWATER_SKY85_GLOW").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.0))
}
pub fn sky84_k() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| std::env::var("STILWATER_SKY84_FOGK").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.0))
}
pub fn fog64_on() -> bool {
    static K: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *K.get_or_init(|| std::env::var("STILWATER_FOG64").as_deref() != Ok("0"))
}

/// sr1look64: TREE64 - retail SR1 lights tree leaves with Colors/Tree_Ambient_Light_Color instead of
/// Level_Ambient_Light_Color (time_of_day.xtbl: day 77/84/96 vs 103/113/129, night 87/105/125 vs
/// 120/110/110 -> darker, bluer foliage). Leaf cards (trees.rs length-2 normals) scale the hemisphere
/// ambient by tree/level per channel. STILWATER_TREE64=0 = old (level ambient).
/// light118: SR1 characters use the retail time_of_day.xtbl Char_Ambient Light/Mid/Dark (STILWATER_CHARAMB118=0 = old hemi ambient).
pub fn charamb118_on() -> bool {
    static K: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *K.get_or_init(|| std::env::var("STILWATER_CHARAMB118").as_deref() != Ok("0"))
}

/// carlook118 (#28): SR2 cars in the SR1 world (SR1 TOD keys) draw their sr2-carpaint1 body paint with the SR1 look26 composition
/// (reflection mixed in, capped, Fresnel-weighted, dimmed in shadow - like every SR1 car) instead of car73 PAINT73's full-strength
/// ADDITIVE sky reflection (washed sunlit/upward panels toward lavender-white = the 'glowing' SR2 cars). SR2 map keeps PAINT73.
/// STILWATER_CARLOOK118=0 = old.
pub fn carlook118_on() -> bool {
    static K: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *K.get_or_init(|| std::env::var("STILWATER_CARLOOK118").as_deref() != Ok("0"))
}

pub fn tree64_on() -> bool {
    static K: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *K.get_or_init(|| std::env::var("STILWATER_TREE64").as_deref() != Ok("0"))
}

/// sr1look64: per-channel Tree_Ambient / Level_Ambient (gamma), clamped 0.3..1.5.
fn tree64_ratio(t: &tod::TodKey) -> [f32; 3] {
    let r = |a: f32, b: f32| if b > 1e-3 { (a / b).clamp(0.3, 1.5) } else { 1.0 };
    [r(t.tree_ambient.x, t.ambient.x), r(t.tree_ambient.y, t.ambient.y), r(t.tree_ambient.z, t.ambient.z)]
}

/// sr1look64: FOG64 ramp exponent (STILWATER_FOG64_CURVE, default 1.5 GUESSED; 0 = look54 linear-space mix).
pub fn fog64_curve() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| if !fog64_on() { 0.0 } else { std::env::var("STILWATER_FOG64_CURVE").ok().and_then(|v| v.parse().ok()).unwrap_or(1.5f32).clamp(0.0, 4.0) })
}
