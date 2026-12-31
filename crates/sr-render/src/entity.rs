// SPDX-License-Identifier: Apache-2.0
//! Entities: skinned characters and rigid models (car body and parts), drawn
//! with the world's time-of-day lighting and fog (`entity.wgsl` shares
//! `common.wgsl` with the world shader).
//!
//! - Upload once: [`Renderer::upload_skinned`] (52-byte [`SkinVertex`], the
//!   sr-character layout) or [`Renderer::upload_model`] ([`ModelVertex`] with a
//!   second UV set for car decals). Each [`EntityDraw`] gets a static material
//!   bind group (diffuse, second texture, tint/mode constants).
//! - Per frame: a list of [`EntityInstance`]s (model, model matrix, optional
//!   64-bone palette, paint colour). Their constants are written into two
//!   dynamic-offset uniform buffers (object: 96 bytes, palette: 4 KiB per
//!   skinned instance), which grow as needed.
//! - Pass order: entity opaque/cut-out draws right after the world's solid
//!   draws (before the sky, so the sky's depth test leaves them alone); glass
//!   after the world's blended draws.
//!
//! Everything is drawn two-sided (clothing and car panels are thin), with the
//! normal flipped towards the viewer.

use crate::{DEPTH_FORMAT, Frustum, GpuTexture, Renderer, TextureData};
use glam::{Mat4, Vec3};
use std::sync::Arc;
use std::sync::Mutex; // tex29
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering}; // tex29
use wgpu::util::DeviceExt;

/// Bones per skinning palette (the uniform array size in `entity.wgsl`).
pub const MAX_BONES: usize = 64;
const OBJECT_BYTES: u64 = 96;
const PALETTE_BYTES: u64 = (MAX_BONES * 64) as u64;

/// Skinned vertex, 52 bytes; identical to `sr_character::SkinnedVertex`
/// (position, normal, uv, joints u8x4, weights f32x4).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct SkinVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub joints: [u8; 4],
    pub weights: [f32; 4],
}

impl SkinVertex {
    pub const STRIDE: usize = 52;
}

/// Rigid model vertex, 48 bytes: position, normal, uv0, uv1 (decals), uv2 (car131c: SR1 car Decal_Map_2 UV set, else 0).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ModelVertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub uv1: [f32; 2],
    pub uv2: [f32; 2], // car131c DCL2131
}

/// How an entity draw range is shaded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EntityShade {
    /// Diffuse (missing = white) x tint; optional paint and decal.
    #[default]
    Lit,
    /// Channel-packed hair (`*_DSA`): blue = coverage, colour = tint x (0.4 + 0.8 red).
    PackedHair,
    /// Hair cards: diffuse x tint, coverage = brightness of the second texture.
    OpacityHair,
    /// Dark tinted glass with sky reflection, alpha blended (car windows).
    Glass,
}

/// A draw range of an entity mesh with its material.
#[derive(Clone, Debug)]
pub struct EntityDraw {
    pub first: u32,
    pub count: u32,
    pub shade: EntityShade,
    pub texture: Option<String>,
    /// Decal (sampled with uv1) for `Lit`, opacity map for `OpacityHair`.
    pub second: Option<String>,
    /// Linear RGB multiplier.
    pub tint: [f32; 3],
    /// Multiply by the instance's paint colour (car body panels).
    pub paint: bool,
    /// Discard pixels with coverage below this (0 = never).
    pub alpha_cutoff: f32,
    /// cars25: tangent-space normal map (uv0; Rg8 linear), None = flat.
    pub normal: Option<String>,
    /// cars25: specular/gloss mask (uv0, luminance), None = no mask.
    pub spec: Option<String>,
    /// cars25: dirt mask (uv0) and tiled dirt colour pattern; amount 0 = no dirt.
    pub dirt: Option<String>,
    pub dirt_pattern: Option<String>,
    pub dirt_amount: f32,
    /// cars25: car material kind (0 none/characters, 1 body paint, 2 trim with spec map
    /// (chrome/env), 3 plain trim).
    pub car: f32,
    /// look26: retail carpaint constants (names from bb-carpaint1 fxo strings, crc verified):
    /// x Reflection_Map_Opacity, y Fresnel_Falloff_Brightness, z Fresnel_Falloff_Contrast,
    /// w Specular_Alpha. All 0 = old cars25 look.
    pub car_refl: [f32; 4],
    /// look26: x Specular_Power, y Dirt_Reveal_Contrast, z unused, w 1 = retail params valid.
    pub car_spec: [f32; 4],
    /// sr2tex44: SR2 layered character materials. car = -3 (retail bb-cloth2): dirt_pattern = PAT mask (TEXCOORD1),
    /// dirt = Detail_Map, tint/car_refl.rgb/car_spec.rgb = C24/C25/C26, car_refl.w / car_spec.w = mask tiling u/v,
    /// sr2 = [detail strength c27.w, detail tiling u, v, 0]. car = -2 (sr2-skin1): dirt = Pigment_Map, tint =
    /// Pigment colour, sr2 = [k, 0, 0, 0]. Unused otherwise.
    pub sr2: [f32; 4],
    /// sr2light60: SR2 character lighting (skinned only): [spec power, spec alpha, normal map strength, kind] with
    /// kind 0 = off (old path), 1 skin (sr2-skin1 / bb-simple1: spec map `spec` lerp), 2 cloth (bb-cloth2), 3 hair
    /// (sr2-hair2/3: spec = DOS spec channel). kind > 0 also marks the draw as an SR2 character light receiver.
    pub light60: [f32; 4],
    /// sr2light60: rgb = spec colour (retail PS constant, gamma), w = spec map lerp (skin c25.y).
    pub light60c: [f32; 4],
    /// chmat86e: retail bb-cloth2 decal layers for car = -3 (entity.wgsl extra6..8): [0] = (C29 rgb gamma, d3 opacity),
    /// [1] = (C28 rgb gamma, d2 opacity), [2] = (d2 tiling u, v, d3 tiling u, v). Decal_Map_2 = `spec`, Decal_Map_3 = `second`.
    /// sr2[3] = 1 -> retail cloth even without a pattern mask texture (filler mask: colours carry P).
    pub chmat86: [[f32; 4]; 3],
}

/// chmat86e: pack an SR2 decal UV set (TEXCOORD3, i16/1024) into a vertex already packed by sr2_pack_uv1: bytes of
/// (u*1024 + 32768, v*1024 + 32768) go to bits 16..23 of the four packed weights (exact in f32 < 2^24), joints[1] bit 7 = present.
pub fn sr2_pack_uv3(joints: &mut [u8; 4], weights: &mut [f32; 4], uv: [f32; 2]) {
    if joints[0] & 0x80 == 0 || uv[0] < -7.9 {
        return;
    }
    let e = |x: f32| ((x * 1024.0).round().clamp(-32768.0, 32767.0) + 32768.0) as u32;
    let (eu, ev) = (e(uv[0]), e(uv[1]));
    weights[0] += 65536.0 * (eu & 255) as f32;
    weights[1] += 65536.0 * (eu >> 8) as f32;
    weights[2] += 65536.0 * (ev & 255) as f32;
    weights[3] += 65536.0 * (ev >> 8) as f32;
    joints[1] = (joints[1] & 0x7f) | 0x80;
}

/// sr2tex44: pack an SR2 vertex's TEXCOORD1 (exact: i16/1024) into a skinned vertex for upload: joints[0] bit 7
/// = packed, weights = (w0 + 256 w1, w2 + 256 w3 as u8 sum-normalised, u*1024 + 32768, v*1024 + 32768).
/// entity.wgsl skin_unpack restores weights + uv1 (vs_skinned + shadow). Call AFTER joint remapping (joints < 64).
pub fn sr2_pack_uv1(joints: &mut [u8; 4], weights: &mut [f32; 4], uv1: [f32; 2]) {
    let s: f32 = weights.iter().map(|w| w.max(0.0)).sum::<f32>();
    let mut q = [0u32; 4];
    if s > 1e-6 {
        for k in 0..4 {
            q[k] = ((weights[k].max(0.0) / s) * 255.0).round().min(255.0) as u32;
        }
    }
    if q.iter().sum::<u32>() == 0 {
        let k = (0..4).max_by(|a, b| weights[*a].total_cmp(&weights[*b])).unwrap_or(0);
        q[k] = 255;
    }
    let e = |x: f32| (x * 1024.0).round().clamp(-32768.0, 32767.0) + 32768.0;
    *weights = [(q[0] + 256 * q[1]) as f32, (q[2] + 256 * q[3]) as f32, e(uv1[0]), e(uv1[1])];
    joints[0] = (joints[0] & 0x7f) | 0x80;
}

impl Default for EntityDraw {
    fn default() -> Self {
        Self {
            first: 0,
            count: 0,
            shade: EntityShade::Lit,
            texture: None,
            second: None,
            tint: [1.0; 3],
            paint: false,
            alpha_cutoff: 0.0,
            normal: None,
            spec: None,
            dirt: None,
            dirt_pattern: None,
            dirt_amount: 0.0,
            car: 0.0,
            car_refl: [0.0; 4], // look26
            car_spec: [0.0; 4], // look26
            sr2: [0.0; 4],      // sr2tex44
            light60: [0.0; 4],  // sr2light60
            light60c: [0.0; 4], // sr2light60
            chmat86: [[0.0; 4]; 3], // chmat86e
        }
    }
}

#[derive(Clone)] // dir170: replay shares (GPU handles are refcounted)
struct GpuEntityDraw {
    first: u32,
    count: u32,
    glass: bool,
    /// hair22: skinned hair shell: opaque core (hair pipeline) + blended fringe (hair_blend).
    hair: bool,
    /// render55: SR2 makeup decal: no shadow caster (its quad shadowed the face)
    noshadow: bool,
    /// world145 FENCESH145: alpha-tested rigid prop (chain-link): textured shadow pass
    cut145: bool,
    group: wgpu::BindGroup,
    _textures: [Arc<GpuTexture>; 6], // cars25: + normal, spec, dirt, dirt pattern
    _slot148: Option<Arc<MatSlot148>>, // mem148 MATPOOL148: pooled material uniform slot (freed on drop) // dir170: Arc (replay shares keep it)
}

/// An uploaded entity mesh (static vertex/index buffers + material groups).
pub struct GpuModel {
    vertex: wgpu::Buffer,
    index: wgpu::Buffer,
    pub skinned: bool,
    draws: Mutex<Vec<GpuEntityDraw>>, // tex29: rebuilt when a late texture becomes resident
    /// tex29: Some while a named material map was missing at upload (fallback bound).
    lazy: Mutex<Option<Box<LazyMats>>>,
    lazy_on: AtomicBool,
    /// Model-space bounds (bind pose for skinned meshes).
    pub min: Vec3,
    pub max: Vec3,
    pub triangles: usize,
    /// face16: vertex count / stride of the vertex buffer (for in-place updates).
    vertex_count: u32,
    vertex_stride: u32,
    /// perf40: pool binding key (models in the same entity pool block share VB+IB), base_vertex,
    /// first-index offset and vertex byte offset in the block (0 for own buffers), pool ranges.
    block: usize,
    base_vertex: i32,
    ifirst: u32,
    v_byte: u64,
    _alloc: Option<Arc<crate::pool39::Alloc>>, // dir170: Arc (a replay share keeps the pool ranges reserved)
    uid170: u64, // dir170: unique id (replay recorder model table)
    src170: Option<Arc<(String, Vec<EntityDraw>)>>, // dir170: upload name + materials (replay clips carry the mesh to other sessions)
    index_count170: u32, // dir170
}

/// tex29: source materials of a model that bound a fallback; re-resolved when the
/// renderer texture epoch moves and one of the missing names became resident.
struct LazyMats {
    name: String,
    src: Vec<EntityDraw>,
    len: u32,
    missing: Vec<String>,
    epoch: u64,
}

/// tex29: count of material rebuilds (late texture -> real texture), for logs.
pub static TEX29_REFRESHES: AtomicU64 = AtomicU64::new(0);

/// tex29: lazy entity texture re-resolution. STILWATER_TEX29=0 = old (fallback is permanent).
pub fn tex29_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TEX29").map_or(true, |v| v != "0"))
}

/// dir170 (#309 replay editor): next GpuModel unique id.
static UID170: AtomicU64 = AtomicU64::new(1);

impl GpuModel {
    /// dir170: unique id of this upload (stable while the model lives; shares keep it).
    pub fn uid170(&self) -> u64 { self.uid170 }
    /// dir170: a second handle on the SAME GPU buffers + material bind groups (no copy, no upload). Pool ranges and
    /// material slots are refcounted, so the replay recorder can keep drawing a model after the game dropped it.
    pub fn share170(&self) -> GpuModel {
        GpuModel {
            vertex: self.vertex.clone(),
            index: self.index.clone(),
            skinned: self.skinned,
            draws: Mutex::new(self.draws.lock().map(|d| d.clone()).unwrap_or_default()),
            lazy: Mutex::new(None),
            lazy_on: AtomicBool::new(false),
            min: self.min,
            max: self.max,
            triangles: self.triangles,
            vertex_count: self.vertex_count,
            vertex_stride: self.vertex_stride,
            block: self.block,
            base_vertex: self.base_vertex,
            ifirst: self.ifirst,
            v_byte: self.v_byte,
            _alloc: self._alloc.clone(),
            uid170: self.uid170,
            src170: self.src170.clone(),
            index_count170: self.index_count170,
        }
    }
    /// face16: number of vertices in the vertex buffer.
    pub fn vertex_count(&self) -> u32 {
        self.vertex_count
    }
}

/// One entity mesh to draw this frame.
#[derive(Clone, Copy)]
pub struct EntityInstance<'a> {
    pub model: &'a GpuModel,
    /// Model -> world.
    pub transform: Mat4,
    /// Skinning palette (engine space, one matrix per rig bone, at most
    /// [`MAX_BONES`] used). Required for skinned models; identity if missing.
    pub palette: Option<&'a [Mat4]>,
    /// Paint colour (sRGB 0..1) for draws with `paint`.
    pub paint: [f32; 3],
}

/// peds38: retail fades a despawning visible ped out over 1000 ms (sub_824517A0(ped, 1000, 1)). A faded instance
/// carries its opacity encoded in `paint` (paint[0] in -2..-1 = fade, never a valid sRGB paint) so no call site of
/// [`EntityInstance`] changes; drawn with a screen-door dither (GUESSED: retail alpha-blends; dither keeps the opaque
/// pipelines and depth writes). `fade_paint(1.0)` = opaque white.
pub fn fade_paint(alpha: f32) -> [f32; 3] {
    if alpha >= 0.999 { [1.0; 3] } else { [-2.0 + alpha.clamp(0.0, 0.999), 1.0, 1.0] }
}
/// wreck80: a destroyed (burnt) vehicle: paint [3 + amount (0..1), grey, grey] -> Object.misc.w = amount (whole model darkened
/// to a charred shell in entity.wgsl, GUESSED look; retail burnt-vehicle shader state not decoded). Never a valid sRGB paint.
fn char80(p: [f32; 3]) -> f32 { if p[0] >= 29.5 { -3.0 - p[1].clamp(0.0, 2.0) } else if p[0] >= 19.5 { -2.0 } else if p[0] >= 9.5 { // int160 BOWL160: -3 - si = self-lit // play145: -2 = pickup glow
 -1.0 } else if p[0] >= 2.5 { (p[0] - 3.0).clamp(0.0, 1.0) } else { 0.0 } } // cine120: -1 = charlit120
/// cine120 #73 charlit120: paint of a rigid model held by a character (cutscene guns / props): lit like the character that
/// holds it (SR1 Char_Ambient path, skin118 in shade_sun) instead of the flat world ambient. Encoded as paint[0] = 10
/// (never a valid sRGB paint) -> Object.misc.w = -1 (entity.wgsl: skin118 on, no wreck darkening).
pub fn charlit_paint120() -> [f32; 3] { [10.0, 1.0, 1.0] }
/// int160 BOWL160: self-lit rigid model (bldmod interiors / neon): the SR1 SELF64 term with strength `si` (0..2: 0.6 = lit room
/// that keeps 40 % of the sun/ambient/local light, 1 = texture x exposure, >1 brighter). Encoded paint[0] = 30, paint[1] = si ->
/// Object.misc.w = -3 - si (entity.wgsl). Never a valid sRGB paint.
pub fn selflit_paint160(si: f32) -> [f32; 3] { [30.0, si.clamp(0.0, 2.0), 1.0] }
/// play145 GLOW145 (#242): retail pickup glow = a second draw of the item mesh itself with bb-weaponglow (pixel shader inputs:
/// flat Tint + fog, VERIFIED names), not a halo card. `rgb` (gamma 0..1, already pulsed) is added over the lit mesh. Encoded as
/// paint[0] = 20 + r (never a valid sRGB paint) -> Object.misc.w = -2, Object.paint.rgb = the raw gamma colour.
pub fn glow_paint145(rgb: [f32; 3]) -> [f32; 3] { [20.0 + rgb[0].clamp(0.0, 1.0), rgb[1], rgb[2]] }
/// peds38: (linear rgb, opacity) of an instance paint (see [`fade_paint`]).
/// sr2light60: paint of an SR2 cutscene actor in light-set slot `slot` (retail CharacterExclusions order) with opacity
/// `alpha`: fade-style encoding (paint[0] in -2..-1) + paint[1] = -1 - slot. Decoded into Object.misc.z = slot + 1.
pub fn actor_paint60(slot: usize, alpha: f32) -> [f32; 3] {
    [-2.0 + alpha.clamp(0.0, 0.9999), -1.0 - slot.min(23) as f32, 1.0]
}
/// sr2light60: actor slot + 1 of an instance paint (0 = none).
fn paint_slot60(p: [f32; 3]) -> f32 {
    if p[0] < -0.5 && p[1] < -0.5 { let s = (-p[1]).round(); if p[2] > 1.5 { -s } else { s } } else { 0.0 } // light86e: paint[2] 2 -> -(slot + 1)
}
fn paint_alpha(p: [f32; 3]) -> ([f32; 3], f32) {
    if p[0] >= 29.5 { return ([1.0; 3], 1.0); } // int160 BOWL160 (self-lit, see selflit_paint160)
    if p[0] >= 19.5 { return ([p[0] - 20.0, p[1], p[2]], 1.0); } // play145
    if p[0] >= 9.5 { return ([1.0; 3], 1.0); } // cine120 charlit120
    if p[0] >= 2.5 { return ([srgb(p[1]), srgb(p[2]), srgb(p[2])], 1.0); } // wreck80: charred encoding (see char80)
    if p[0] < -0.5 { ([1.0; 3], (p[0] + 2.0).clamp(0.0, 1.0)) } else { ([srgb(p[0]), srgb(p[1]), srgb(p[2])], 1.0) }
}

/// mem148 MATPOOL148 (#259 memory, default ON; STILWATER_MATPOOL148=0 = old): every entity material used to get its own
/// ~192 B UNIFORM buffer = one 64 KB DX12 placement each (14150 gpu148 allocator report: SR2 ped bodies 311 MB in 4526
/// allocations, each traffic car model 42-63 MB in 650-950). Now: 256 B slots in shared 1 MB uniform pages, bound by
/// offset (same data, same layout / shader); a slot returns to the free list when its draw is dropped.
pub(crate) fn matpool148_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_MATPOOL148").map_or(true, |v| v.trim() != "0"))
}
const MATPOOL148_PAGE: u64 = 1 << 20;
pub(crate) struct MatPool148 {
    stride: u64,
    pages: Vec<wgpu::Buffer>,
    free: Vec<(u32, u32)>,
    next: u32, // next never-used slot in the last page
}
pub(crate) struct MatSlot148 {
    pool: Arc<Mutex<MatPool148>>,
    page: u32,
    slot: u32,
}
impl Drop for MatSlot148 {
    fn drop(&mut self) {
        if let Ok(mut p) = self.pool.lock() {
            p.free.push((self.page, self.slot));
        }
    }
}
impl MatPool148 {
    fn new(device: &wgpu::Device) -> Arc<Mutex<Self>> {
        let a = (device.limits().min_uniform_buffer_offset_alignment as u64).max(16);
        let stride = (size_of::<MaterialUniform>() as u64).div_ceil(a) * a;
        Arc::new(Mutex::new(Self { stride, pages: Vec::new(), free: Vec::new(), next: 0 }))
    }
    /// A slot: (page buffer, byte offset, handle).
    fn alloc(pool: &Arc<Mutex<Self>>, device: &wgpu::Device) -> Option<(wgpu::Buffer, u64, MatSlot148)> {
        let mut p = pool.lock().ok()?;
        let per = (MATPOOL148_PAGE / p.stride) as u32;
        let (page, slot) = if let Some(f) = p.free.pop() {
            f
        } else {
            if p.pages.is_empty() || p.next >= per {
                let b = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("mem148 material pool"),
                    size: MATPOOL148_PAGE,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                p.pages.push(b);
                p.next = 0;
            }
            let s = p.next;
            p.next += 1;
            ((p.pages.len() - 1) as u32, s)
        };
        let buf = p.pages[page as usize].clone();
        let off = slot as u64 * p.stride;
        drop(p);
        Some((buf, off, MatSlot148 { pool: pool.clone(), page, slot }))
    }
}

/// Entity pipelines and per-frame buffers.
pub(crate) struct EntityGpu {
    matpool148: Arc<Mutex<MatPool148>>, // mem148 MATPOOL148
    material_layout: wgpu::BindGroupLayout,
    object_layout: wgpu::BindGroupLayout,
    skinned: wgpu::RenderPipeline,
    model: wgpu::RenderPipeline,
    glass: wgpu::RenderPipeline,
    skinned_glass: wgpu::RenderPipeline, // scene25: glass on skinned/cmesh props (cutscene car windshield)
    // hair22: skinned hair shells (lifted toward the camera): opaque core + blended fringe.
    hair: wgpu::RenderPipeline,
    hair_blend: wgpu::RenderPipeline,
    // world2: sun shadow depth variants (same object/palette bindings).
    shadow_skinned: wgpu::RenderPipeline,
    shadow_model: wgpu::RenderPipeline,
    align: u64,
    object_buf: wgpu::Buffer,
    palette_buf: wgpu::Buffer,
    object_cap: u64,
    palette_cap: u64,
    // render15: persistent CPU staging (no per-frame allocation; was 2 Vecs of
    // up to ~200 KB zeroed + 64 bones copied per skinned entity every frame).
    object_staging: Vec<u8>,
    palette_staging: Vec<u8>,
    /// render15: bones written into each palette slot last frame (tail reset).
    palette_used: Vec<usize>,
    /// perf40: entity vertex/index pools [rigid, skinned] (STILWATER_PERF40_EPOOL=0 = own buffers).
    epool40: [crate::pool39::Pool; 2],
    object_group: wgpu::BindGroup,
    white: Arc<GpuTexture>,
    flat: Arc<GpuTexture>, // cars25: flat normal map
    inst47: Option<Inst47>, // perf47
}

/// perf47: instanced entity drawing (STILWATER_PERF47_INST=1): objects in a storage array in
/// model-grouped order, palettes read from the same palette buffer as storage.
pub(crate) struct Inst47 {
    layout: wgpu::BindGroupLayout,
    model: wgpu::RenderPipeline,
    skinned: wgpu::RenderPipeline,
    hair: wgpu::RenderPipeline,
    shadow_model: wgpu::RenderPipeline,
    shadow_skinned: wgpu::RenderPipeline,
    shadow_cut145: wgpu::RenderPipeline, // world145
    glass: wgpu::RenderPipeline, // perf47 IGLASS: blended pass variants
    skinned_glass: wgpu::RenderPipeline,
    hair_blend: wgpu::RenderPipeline,
    buf: wgpu::Buffer,
    cap: u64,
    staging: Vec<u8>,
    group: Option<wgpu::BindGroup>,
}

/// An instance after culling, with its uniform offsets.
pub(crate) struct Prepared<'a> {
    model: &'a GpuModel,
    object_offset: u32,
    palette_offset: u32,
    lo: Vec3, // perf38: world AABB (cascade culling of shadow casters)
    hi: Vec3,
    inst: u32, // perf47: index in the instanced object array
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ObjectUniform {
    model: [[f32; 4]; 4],
    paint: [f32; 4],
    misc: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct MaterialUniform {
    tint: [f32; 4],
    params: [f32; 4],
    /// cars25: x normal map on, y dirt amount, z spec map on, w car kind.
    extra: [f32; 4],
    /// look26: retail carpaint constants (EntityDraw::car_refl / car_spec).
    extra2: [f32; 4],
    extra3: [f32; 4],
    /// sr2light60: EntityDraw::light60 / light60c (skinned SR2 characters only, else 0).
    extra4: [f32; 4],
    extra5: [f32; 4],
    /// chmat86e: EntityDraw::chmat86 (SR2 cloth decal layers), else 0.
    extra6: [f32; 4],
    extra7: [f32; 4],
    extra8: [f32; 4],
}

/// The entity shader source (common part + entity part).
pub(crate) fn entity_source() -> String {
    // world2: + shadow lookup
    format!("{}\n{}\n{}", include_str!("common.wgsl"), include_str!("shadow.wgsl"), include_str!("entity.wgsl"))
}

impl EntityGpu {
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        globals_layout: &wgpu::BindGroupLayout,
        texture_layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        color_format: wgpu::TextureFormat,
        samples: u32,
        shadow_map: &crate::shadow::ShadowMap, // world2
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("entity"),
            source: wgpu::ShaderSource::Wgsl(crate::samp176::source(entity_source()).into()),
        });
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("entity material"),
            entries: &crate::samp176::layout(&[
                tex_entry(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                tex_entry(2),
                tex_entry(4), // cars25: normal
                tex_entry(5), // cars25: spec
                tex_entry(6), // cars25: dirt mask
                tex_entry(7), // cars25: dirt pattern
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT, // hair22: vs_skinned_hair reads mat.tint.a
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(size_of::<MaterialUniform>() as u64),
                    },
                    count: None,
                },
            ]), // world176
        });
        let dyn_uniform = |binding, size| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: wgpu::BufferSize::new(size),
            },
            count: None,
        };
        let object_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("entity object"),
            entries: &[dyn_uniform(0, OBJECT_BYTES), dyn_uniform(1, PALETTE_BYTES)],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("entity"),
            bind_group_layouts: &[Some(globals_layout), Some(&material_layout), Some(&object_layout), Some(&shadow_map.layout)], // world2: + shadows
            immediate_size: 0,
        });
        let skin_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Uint8x4, 4 => Float32x4];
        let model_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x2, 4 => Float32x2]; // car131c: + uv2
        let make = |label: &str, vs: &str, fs: &str, attrs: &[wgpu::VertexAttribute], stride: u64, blend: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: stride,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: attrs,
                    }],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(!blend),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: blend.then_some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let skinned = make("entity skinned", "vs_skinned", "fs_entity", &skin_attrs, SkinVertex::STRIDE as u64, false);
        let model = make("entity model", "vs_model", "fs_entity", &model_attrs, size_of::<ModelVertex>() as u64, false);
        let glass = make("entity glass", "vs_model", "fs_entity_glass", &model_attrs, size_of::<ModelVertex>() as u64, true);
        let skinned_glass = make("entity skinned glass", "vs_skinned", "fs_entity_glass", &skin_attrs, SkinVertex::STRIDE as u64, true); // scene25
        let hair = make("entity hair", "vs_skinned_hair", "fs_entity", &skin_attrs, SkinVertex::STRIDE as u64, false); // hair22
        let hair_blend = make("entity hair blend", "vs_skinned_hair", "fs_entity_hair", &skin_attrs, SkinVertex::STRIDE as u64, true); // hair22
        // world2: depth-only pipelines for the sun shadow cascades.
        let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("entity shadow depth"),
            bind_group_layouts: &[Some(globals_layout), None, Some(&object_layout), Some(&shadow_map.depth_layout)],
            immediate_size: 0,
        });
        let make_shadow = |label: &str, vs: &str, attrs: &[wgpu::VertexAttribute], stride: u64| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&shadow_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout { array_stride: stride, step_mode: wgpu::VertexStepMode::Vertex, attributes: attrs }],
                },
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, front_face: wgpu::FrontFace::Ccw, cull_mode: None, ..Default::default() },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState { constant: 2, slope_scale: 1.5, clamp: 0.0 },
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: None,
                multiview_mask: None,
                cache: None,
            })
        };
        let shadow_skinned = make_shadow("entity skinned shadow", "vs_shadow_skinned", &skin_attrs, SkinVertex::STRIDE as u64);
        let shadow_model = make_shadow("entity model shadow", "vs_shadow_model", &model_attrs, size_of::<ModelVertex>() as u64);
        let align = (device.limits().min_uniform_buffer_offset_alignment as u64).max(OBJECT_BYTES).next_power_of_two();
        let white = crate::create_texture(
            device,
            queue,
            texture_layout,
            crate::samp176::own(sampler),
            false,
            &TextureData::from_rgba("<white>", 4, 4, vec![255; 64]),
        );
        let flat = crate::create_texture(device, queue, texture_layout, crate::samp176::own(sampler), false, &TextureData::flat_normal("<flat-normal>")); // cars25
        let (object_buf, palette_buf, object_group) =
            make_object_buffers(device, &object_layout, align * 64, PALETTE_BYTES * 16);
        let inst47 = if perf47_inst_on() { make_inst47(device, globals_layout, &material_layout, shadow_map, color_format, samples) } else { None }; // perf47
        Self {
            matpool148: MatPool148::new(device), // mem148
            material_layout,
            object_layout,
            skinned,
            model,
            glass,
            skinned_glass, // scene25
            hair,
            hair_blend,
            shadow_skinned,
            shadow_model,
            align,
            object_buf,
            palette_buf,
            object_cap: align * 64,
            palette_cap: PALETTE_BYTES * 16,
            object_staging: Vec::new(),
            palette_staging: Vec::new(),
            palette_used: Vec::new(),
            epool40: Default::default(), // perf40
            object_group,
            white,
            flat,
            inst47, // perf47
        }
    }
}

fn make_object_buffers(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    object_cap: u64,
    palette_cap: u64,
) -> (wgpu::Buffer, wgpu::Buffer, wgpu::BindGroup) {
    let object_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("entity objects"),
        size: object_cap,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let palette_buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("entity palettes"),
        size: palette_cap,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::STORAGE, // perf47: + storage (instanced path)
        mapped_at_creation: false,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("entity object"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &object_buf,
                    offset: 0,
                    size: wgpu::BufferSize::new(OBJECT_BYTES),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &palette_buf,
                    offset: 0,
                    size: wgpu::BufferSize::new(PALETTE_BYTES),
                }),
            },
        ],
    });
    (object_buf, palette_buf, group)
}

fn srgb(c: f32) -> f32 {
    crate::srgb_to_linear(c.clamp(0.0, 1.0))
}

/// dir170 (#309): a model's mesh + materials read back for a replay clip file (re-uploaded in another session).
pub struct ModelBlob170 {
    pub name: String,
    pub skinned: bool,
    pub draws: Vec<EntityDraw>,
    pub vertex: Vec<u8>,
    pub indices: Vec<u32>,
}

impl Renderer {
    /// dir170 (#309): read back the vertex bytes + indices of `models` (one submit, one wait). None = not readable.
    pub fn read_models170(&self, models: &[&GpuModel]) -> Vec<Option<ModelBlob170>> {
        let mut enc = self.device.create_command_encoder(&Default::default());
        let mut jobs = Vec::with_capacity(models.len());
        for m in models {
            let vb = m.vertex_count as u64 * m.vertex_stride as u64;
            let ib = m.index_count170 as u64 * 4;
            let Some(src) = m.src170.clone().filter(|_| vb > 0 && ib > 0 && vb % 4 == 0 && m.v_byte % 4 == 0) else { jobs.push(None); continue };
            let buf = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("dir170 model readback"), size: vb + ib, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
            enc.copy_buffer_to_buffer(&m.vertex, m.v_byte, &buf, 0, vb);
            enc.copy_buffer_to_buffer(&m.index, m.ifirst as u64 * 4, &buf, vb, ib);
            jobs.push(Some((buf, vb, src, m.skinned, m.vertex_count)));
        }
        self.upring_flush176(); // world176
        self.queue.submit([enc.finish()]);
        for j in jobs.iter().flatten() { j.0.slice(..).map_async(wgpu::MapMode::Read, |_| {}); }
        let _ = self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None });
        jobs.into_iter().map(|j| {
            let (buf, vb, src, skinned, nv) = j?;
            let out = {
                let mapped = buf.slice(..).get_mapped_range();
                let vertex = mapped[..vb as usize].to_vec();
                let indices: Vec<u32> = mapped[vb as usize..].chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
                (indices.iter().all(|&i| i < nv)).then(|| ModelBlob170 { name: src.0.clone(), skinned, draws: src.1.clone(), vertex, indices })
            };
            buf.unmap();
            out
        }).collect()
    }

    /// Upload a skinned mesh (vertices in the 52-byte [`SkinVertex`] layout,
    /// e.g. `bytemuck::cast_slice(&part.vertices)` of an sr-character part).
    /// Textures are looked up in the cache by name (upload them first);
    /// missing ones draw white. Returns `None` for empty or malformed input.
    pub fn upload_skinned(&mut self, name: &str, vertex_bytes: &[u8], indices: &[u32], draws: &[EntityDraw]) -> Option<GpuModel> {
        if vertex_bytes.is_empty() || vertex_bytes.len() % SkinVertex::STRIDE != 0 {
            return None;
        }
        let verts: Vec<SkinVertex> = vertex_bytes
            .chunks_exact(SkinVertex::STRIDE)
            .map(|c| bytemuck::pod_read_unaligned::<SkinVertex>(c))
            .collect();
        let positions: Vec<Vec3> = verts.iter().map(|v| Vec3::from(v.position)).collect();
        let bytes: &[u8] = bytemuck::cast_slice(&verts);
        // Animated limbs leave the bind-pose box: pad it.
        self.upload_entity(name, bytes, &positions, indices, draws, true, 0.6)
    }

    /// Upload a rigid model (car body or part, in its own space).
    pub fn upload_model(&mut self, name: &str, vertices: &[ModelVertex], indices: &[u32], draws: &[EntityDraw]) -> Option<GpuModel> {
        let positions: Vec<Vec3> = vertices.iter().map(|v| Vec3::from(v.pos)).collect();
        self.upload_entity(name, bytemuck::cast_slice(vertices), &positions, indices, draws, false, 0.0)
    }

    #[allow(clippy::too_many_arguments)]
    fn upload_entity(
        &mut self,
        name: &str,
        bytes: &[u8],
        positions: &[Vec3],
        indices: &[u32],
        draws: &[EntityDraw],
        skinned: bool,
        pad: f32,
    ) -> Option<GpuModel> {
        let n = positions.len() as u32;
        if n == 0 || indices.is_empty() || positions.iter().any(|p| !p.is_finite()) {
            return None;
        }
        let t146 = std::time::Instant::now(); // gpu146 UPL146: log-only timing of slow model uploads (drivefly 2.5 s hitch hunt)
        // Clamp bad indices to a degenerate triangle rather than reading out of range.
        let idx: Vec<u32> = indices.iter().map(|&i| if i < n { i } else { 0 }).collect();
        let len = idx.len() as u32;
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for &p in positions {
            lo = lo.min(p);
            hi = hi.max(p);
        }
        let (out, missing) = self.build_entity_draws(name, draws, len, skinned)?; // tex29
        if out.is_empty() {
            return None;
        }
        let t146b = std::time::Instant::now(); // gpu146
        // perf40: sub-allocate from the entity pool (32+16 MB blocks per vertex layout) -> consecutive
        // instances skip the VB/IB rebind. Same data, same draws.
        let stride = bytes.len() / n as usize;
        let placed = if perf40_epool_on() {
            let dev = &self.device;
            self.ents.as_mut().and_then(|e| e.epool40[skinned as usize].place_sized(dev, bytes.len(), idx.len() * 4, stride, Some((32 << 20, 16 << 20))))
        } else { None };
        let (vertex, index, block, base_vertex, ifirst, v_byte, alloc) = if let Some(p) = placed {
            self.upload_buffer176(&p.vbuf, p.v_byte, bytes);
            self.upload_buffer176(&p.ibuf, p.i_byte, bytemuck::cast_slice(&idx));
            (p.vbuf, p.ibuf, p.block, p.base_vertex, p.first_index, p.v_byte, Some(p.alloc))
        } else {
        let vertex = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(name),
            contents: bytes,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC, // face16: in-place morph updates // dir170: + COPY_SRC (replay clip mesh readback)
        });
        let index = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(name),
            contents: bytemuck::cast_slice(&idx),
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_SRC, // dir170: + COPY_SRC
        });
        (vertex, index, crate::pool39::unique_id(), 0, 0, 0, None)
        }; // perf40
        { // gpu146 UPL146 (log only)
            let ms = |a: std::time::Instant, b: std::time::Instant| (b - a).as_secs_f32() * 1000.0;
            let t = std::time::Instant::now();
            if ms(t146, t) > 8.0 { log::warn!("gpu146 UPL146: upload_model {} {} KB vb {} KB ib took {:.1} ms (prep+materials {:.1}, pool place+write/create buffers {:.1}) skinned {} draws {}", name, bytes.len() / 1024, idx.len() * 4 / 1024, ms(t146, t), ms(t146, t146b), ms(t146b, t), skinned, out.len()); }
        }
        Some(GpuModel {
            block, base_vertex, ifirst, v_byte, _alloc: alloc.map(Arc::new), // perf40 // dir170 Arc
            uid170: UID170.fetch_add(1, Ordering::Relaxed), // dir170
            src170: Some(Arc::new((name.to_string(), draws.to_vec()))), // dir170
            index_count170: len, // dir170
            vertex,
            index,
            skinned,
            lazy_on: AtomicBool::new(tex29_on() && !missing.is_empty()),
            lazy: Mutex::new((tex29_on() && !missing.is_empty()).then(|| Box::new(LazyMats { name: name.to_string(), src: draws.to_vec(), len, missing, epoch: self.tex_epoch }))),
            draws: Mutex::new(out),
            min: lo - Vec3::splat(pad),
            max: hi + Vec3::splat(pad),
            triangles: idx.len() / 3,
            vertex_count: n,
            vertex_stride: (bytes.len() / n.max(1) as usize) as u32,
        })
    }

    /// tex29: resolve materials of `draws` (shared by upload and late refresh). Returns the
    /// GPU draws and the named maps that fell back to white / flat.
    fn build_entity_draws(&self, name: &str, draws: &[EntityDraw], len: u32, skinned: bool) -> Option<(Vec<GpuEntityDraw>, Vec<String>)> {
        let ents = self.ents.as_ref()?;
        let merged47; // perf47: adjacent same-material ranges -> one draw (STILWATER_PERF47_EMERGE=1)
        let draws: &[EntityDraw] = if perf47_emerge_on() { merged47 = merge_entity_draws47(draws); &merged47 } else { draws };
        let mut out = Vec::new();
        let mut missing: Vec<String> = Vec::new(); // tex29
        for d in draws {
            let first = d.first.min(len);
            let count = d.count.min(len - first) / 3 * 3;
            if count == 0 {
                continue;
            }
            // tex29: remember named maps that are not resident yet.
            for n in [&d.texture, &d.second, &d.normal, &d.spec, &d.dirt, &d.dirt_pattern].into_iter().flatten() {
                if !self.has_texture(strip122(n)) && !missing.iter().any(|m| m == strip122(n)) { // world122
                    missing.push(strip122(n).to_owned());
                }
            }
            let tex = |name: &Option<String>| name.as_deref().map(strip122).and_then(|n| self.texture(n)).unwrap_or_else(|| ents.white.clone()); // world122: strip122
            let t0 = tex(&d.texture);
            let t1 = tex(&d.second);
            // cars25: car material layers (missing -> white / flat normal).
            let tn = d.normal.as_deref().and_then(|n| self.texture(n)).unwrap_or_else(|| ents.flat.clone());
            let ts = tex(&d.spec);
            let td = tex(&d.dirt);
            let tp = tex(&d.dirt_pattern);
            let has = |n: &Option<String>| n.as_deref().is_some_and(|n| self.has_texture(strip122(n))); // car131c: strip122
            let dcl2 = d.spec.as_deref().is_some_and(|n| n.starts_with(DCL2_131)); // car131c DCL2131
            // sr2tex43: SR2 cloth pattern (EntityDraw.car = -1): dirt_pattern = PAT_* mask, tint = colour of mask
            // channel B (decoded), car_refl.rgb = G, car_spec.rgb = R, car_refl.w = mask UV scale (0 = 1).
            let sr2pat = d.car < -0.5 && d.car > -1.5 && has(&d.dirt_pattern);
            // sr2tex44: retail cloth (-3) / skin pigment (-2) modes (entity.wgsl material_color)
            let sr2cloth = d.car < -2.5 && (has(&d.dirt_pattern) || (d.car > -3.5 && d.sr2[3] > 0.5)); // chmat86e: + filler-mask cloth
            let sr2skin = d.car < -1.5 && d.car > -2.5 && has(&d.dirt);
            let sr2makeup = d.car < -3.5 && d.car > -4.5; // render55: SR2 bb-makeup1 decal (entity.wgsl material_color)
            let sr2hair55 = d.car < -4.5 && d.car > -5.5; // render55: SR2 hair gradient ramp (entity.wgsl)
            let sr2cloth = sr2cloth && !sr2makeup && !sr2hair55;
            let extra = if sr2hair55 {
                let dec = |c: f32| if skinned && render21_tint_srgb() { tint_decode(c) } else { srgb_keep(c) };
                [dec(d.sr2[0]), dec(d.sr2[1]), dec(d.sr2[2]), -5.0]
            } else if sr2makeup {
                [d.sr2[0], d.sr2[1], d.sr2[2], -4.0] // render55: y = bb-tattoo1 multiply mode; face66: z = mask on uv1
            } else if sr2cloth {
                [if has(&d.dirt) { d.sr2[0] } else { 0.0 }, d.sr2[1].max(0.001), d.sr2[2].max(0.001), -3.0]
            } else if sr2skin {
                [d.sr2[0], 0.0, 0.0, -2.0]
            } else if sr2pat {
                [0.0, 0.0, 0.0, -1.0]
            } else if d.shade == EntityShade::Glass && d.car > 3.5 && d.car_spec[3] > 3.5 {
                [0.0, 0.0, 0.0, 4.0] // rend151 LENS151: sunglass lens (skinned too) -> extra2 / extra3 passed to fs_entity_glass
            } else if cars25_on() && !skinned && d.car > 0.0 {
                [has(&d.normal) as u8 as f32, if has(&d.dirt) && has(&d.dirt_pattern) { d.dirt_amount } else { 0.0 }, (has(&d.spec) && !dcl2) as u8 as f32, d.car] // car131c: !dcl2
            } else {
                [0.0; 4]
            };
            let mode = match d.shade {
                EntityShade::Lit => 0.0,
                EntityShade::PackedHair => 1.0,
                EntityShade::OpacityHair => 2.0,
                EntityShade::Glass => 3.0,
            };
            // hair22: skinned hair shells get the two-pass hair path (STILWATER_HAIR22=0 = old alpha test).
            let hair_draw = skinned && matches!(d.shade, EntityShade::PackedHair | EntityShade::OpacityHair) && hair22().on;
            let decal = (d.shade == EntityShade::Lit && d.second.is_some() && self.has_texture(strip122(d.second.as_deref().unwrap_or("")))) as u8 as f32; // world122: strip122
            let decal = if d.second.as_deref().is_some_and(|s| s.starts_with("clamp79:")) { decal * 2.0 } else { decal };
            let decal = if d.second.as_deref().is_some_and(|s| s.starts_with(CLAMP122)) { decal * 3.0 } else { decal }; // world122: 3 = uv1 outside 0..1 transparent // boat79: 2 = decal uv clamped to 0..1 (SR2 boat/heli Decal_Map_1, uv1 spans -3..5)
            let mut mu = MaterialUniform {
                // render21: character tints are gamma-space (retail starting tee tint 0.114 =
                // black in retail frames, was mid grey) -> decode for skinned meshes.
                tint: if skinned && render21_tint_srgb() {
                    [tint_decode(d.tint[0]), tint_decode(d.tint[1]), tint_decode(d.tint[2]), 1.0]
                } else {
                    [srgb_keep(d.tint[0]), srgb_keep(d.tint[1]), srgb_keep(d.tint[2]), 1.0]
                },
                params: [mode, decal, d.alpha_cutoff, d.paint as u8 as f32],
                extra, // cars25
                extra2: if extra[3] > 0.0 { d.car_refl } else { [0.0; 4] }, // look26
                extra3: if extra[3] > 0.0 { d.car_spec } else { [0.0; 4] }, // look26
                extra4: if (skinned && d.light60[3] > 0.5) || (d.light60[3] - 4.0).abs() < 0.5 { d.light60 } else { [0.0; 4] }, // sr2light60; cine121 WPN121: rigid kind 4 (weapon spec)
                extra5: if (skinned && d.light60[3] > 0.5) || (d.light60[3] - 4.0).abs() < 0.5 { d.light60c } else { [0.0; 4] }, // sr2light60; cine121 WPN121
                extra6: [0.0; 4], // chmat86e
                extra7: [0.0; 4],
                extra8: [0.0; 4],
            };
            if dcl2 && !skinned && extra[3] > 0.0 && has(&d.spec) {
                mu.extra8 = [0.0, 0.0, 0.0, 1.0]; // car131c DCL2131: etex_s = Decal_Map_2 on uv2 (entity.wgsl material_color)
            }
            if sr2cloth && skinned && d.sr2[3] > 0.5 {
                // chmat86e: decal layers (opacity 0 when the decal texture is not resident = retail missing-alpha / -black)
                mu.extra6 = d.chmat86[0];
                mu.extra7 = d.chmat86[1];
                mu.extra8 = d.chmat86[2];
                if !has(&d.second) { mu.extra6[3] = 0.0; }
                if !has(&d.spec) { mu.extra7[3] = 0.0; }
                mu.params[1] = 0.0; // the generic uv1 decal is not used by SR2 cloth
            }
            if sr2hair55 {
                // render55: gradient C (+ threshold y) and D (+ threshold z), decoded like the tint
                let dec = |c: f32| if skinned && render21_tint_srgb() { tint_decode(c) } else { srgb_keep(c) };
                let (cc, dd) = (d.car_refl, d.car_spec);
                mu.extra2 = [dec(cc[0]), dec(cc[1]), dec(cc[2]), cc[3]];
                mu.extra3 = [dec(dd[0]), dec(dd[1]), dec(dd[2]), dd[3]];
            }
            if sr2makeup {
                // render55: secondary makeup colour, decoded like the tint
                let dec = |c: f32| if skinned && render21_tint_srgb() { tint_decode(c) } else { srgb_keep(c) };
                mu.extra2 = [dec(d.car_refl[0]), dec(d.car_refl[1]), dec(d.car_refl[2]), 0.0];
            }
            if sr2pat || sr2cloth {
                // sr2tex43: pattern colours decoded like the tint (skinned = sRGB in)
                let dec = |c: f32| if skinned && render21_tint_srgb() { tint_decode(c) } else { srgb_keep(c) };
                let (g, r) = (d.car_refl, d.car_spec);
                mu.extra2 = [dec(g[0]), dec(g[1]), dec(g[2]), if g[3] > 0.0 { g[3] } else { 1.0 }];
                mu.extra3 = [dec(r[0]), dec(r[1]), dec(r[2]), if sr2cloth { r[3].max(0.0) } else { 0.0 }]; // sr2tex44: mask tiling v
            }
            if skinned && mode > 0.5 && mode < 2.5 && look24().on && !sr2makeup { // render55: not for makeup
                // look24: hair texture decode fix (entity.wgsl material_color) + hair brightness knob.
                mu.params[0] += 0.25;
                for c in mu.tint[..3].iter_mut().filter(|_| !sr2hair55) { // render55: the ramp has its own colours
                    *c *= look24().hair_k;
                }
            }
            if hair_draw {
                let h = hair22();
                mu.tint[3] = h.lift; // read by vs_skinned_hair
                mu.params[2] = h.cut; // opaque core >= cut, blended fringe below
            }
            // mem148 MATPOOL148: pooled slot (old: one buffer per material = one 64 KB DX12 placement)
            let pooled148 = if matpool148_on() { MatPool148::alloc(&ents.matpool148, &self.device) } else { None };
            let (buf, off148, slot148) = match pooled148 {
                Some((b, off, slot)) => {
                    self.upload_buffer176(&b, off, bytemuck::bytes_of(&mu));
                    (b, off, Some(slot))
                }
                None => (
                    self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some(name),
                        contents: bytemuck::bytes_of(&mu),
                        usage: wgpu::BufferUsages::UNIFORM,
                    }),
                    0,
                    None,
                ),
            };
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(name),
                layout: &ents.material_layout,
                entries: &crate::samp176::group(&[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&t0.view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&t1.view) },
                    wgpu::BindGroupEntry { binding: 3, resource: if slot148.is_some() { wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &buf, offset: off148, size: wgpu::BufferSize::new(size_of::<MaterialUniform>() as u64) }) } else { buf.as_entire_binding() } }, // mem148
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&tn.view) }, // cars25
                    wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&ts.view) },
                    wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&td.view) },
                    wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&tp.view) },
                ]), // world176
            });
            out.push(GpuEntityDraw { first, count, glass: d.shade == EntityShade::Glass, noshadow: sr2makeup, cut145: crate::world145::fencesh_on() && !skinned && d.shade == EntityShade::Lit && d.alpha_cutoff > 0.0 && t0.alpha != crate::AlphaMode::Opaque, // world145 // render55 // scene25: skinned glass too (was && !skinned)
 hair: hair_draw, group, _textures: [t0, t1, tn, ts, td, tp], _slot148: slot148.map(Arc::new) }); // dir170 Arc // cars25: + layers // mem148
        }
        Some((out, missing))
    }

    /// tex29: rebuild material groups of models whose fallback textures became resident.
    pub(crate) fn refresh_entity_textures(&self, instances: &[EntityInstance<'_>]) {
        if !tex29_on() {
            return;
        }
        for e in instances {
            let m = e.model;
            if !m.lazy_on.load(Ordering::Relaxed) {
                continue;
            }
            let Ok(mut lz) = m.lazy.lock() else { continue };
            let Some(l) = lz.as_mut() else { continue };
            if l.epoch == self.tex_epoch {
                continue;
            }
            l.epoch = self.tex_epoch;
            if !l.missing.iter().any(|n| self.has_texture(n)) {
                continue;
            }
            let Some((out, missing)) = self.build_entity_draws(&l.name, &l.src, l.len, m.skinned) else { continue };
            let n = TEX29_REFRESHES.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 200 || n % 500 == 0 {
                log::info!("tex29: refreshed '{}' ({} draws, {} maps still missing, total {})", l.name, out.len(), missing.len(), n);
            }
            if let Ok(mut d) = m.draws.lock() {
                *d = out;
            }
            if missing.is_empty() {
                *lz = None;
                m.lazy_on.store(false, Ordering::Relaxed);
            } else {
                l.missing = missing;
            }
        }
    }

    /// face16: overwrite vertices `first_vertex..` of an uploaded model in place (CPU morph
    /// targets / lip sync). `vertex_bytes` uses the model's own layout ([`SkinVertex`] for
    /// skinned models) and must be a whole number of vertices inside the buffer. Bounds are
    /// not recomputed (morph deltas are small; skinned bounds are padded). Returns false and
    /// writes nothing on a size/range mismatch.
    pub fn write_model_vertices(&self, model: &GpuModel, first_vertex: u32, vertex_bytes: &[u8]) -> bool {
        let stride = model.vertex_stride as usize;
        if stride == 0 || vertex_bytes.is_empty() || vertex_bytes.len() % stride != 0 || vertex_bytes.len() % 4 != 0 {
            return false;
        }
        let count = vertex_bytes.len() / stride;
        if first_vertex as usize + count > model.vertex_count as usize {
            return false;
        }
        let offset = first_vertex as u64 * stride as u64;
        if offset % 4 != 0 {
            return false;
        }
        self.upload_buffer176(&model.vertex, model.v_byte + offset, vertex_bytes); // perf40: pool offset
        true
    }

    /// Cull instances and write their uniforms. Must run before encoding.
    pub(crate) fn prepare_entities<'a>(&mut self, vp: Mat4, instances: &[EntityInstance<'a>]) -> Vec<Prepared<'a>> {
        self.refresh_entity_textures(instances); // tex29
        let Some(ents) = self.ents.as_mut() else { return Vec::new() };
        let frustum = Frustum::from_matrix(vp);
        // shadow149 SHADOW149 (#268): entities outside the camera view whose sun shadow can fall into it are kept as
        // shadow-only casters (appended after the visible ones; the main pass draws only the first ENT_MAIN149).
        let sweep149 = if shadow149_on() && self.shadows_on && self.lighting.tod.light.length() > 0.0 { Some(self.lighting.tod.light_dir().normalize_or(Vec3::Y)) } else { None };
        let mut shonly149: Vec<&EntityInstance<'a>> = Vec::new();
        let visible: Vec<&EntityInstance<'a>> = instances
            .iter()
            .filter(|e| {
                let (lo, hi) = transform_aabb(e.transform, e.model.min, e.model.max);
                if !(lo.is_finite() && hi.is_finite()) { return false; }
                if frustum.intersects_aabb(lo, hi) { return true; }
                if let Some(l) = sweep149 {
                    // shadow lands along -light: sweep the box down to ~20 m below its base (GUESSED), max 250 m
                    let t = ((hi.y - lo.y + 20.0) / l.y.max(0.15)).min(250.0);
                    let (a, b) = (lo - l * t, hi - l * t);
                    if frustum.intersects_aabb(lo.min(a), hi.max(b)) { shonly149.push(e); }
                }
                false
            })
            .collect();
        let n_main149 = visible.len();
        ENT_MAIN149.store(n_main149, Ordering::Relaxed);
        SHONLY149.store(shonly149.len(), Ordering::Relaxed);
        if visible.is_empty() && shonly149.is_empty() {
            return Vec::new();
        }
        perf47_diag_log(&visible); // perf47
        // perf47: instanced path -> instances of one model consecutive (stable, first-appearance order).
        let mut visible = if ents.inst47.is_some() { group_by_model(visible) } else { visible };
        visible.extend(if ents.inst47.is_some() { group_by_model(shonly149) } else { shonly149 }); // shadow149
        let skinned = visible.iter().filter(|e| e.model.skinned).count() as u64;
        let need_obj = visible.len() as u64 * ents.align;
        let need_pal = (skinned + 1) * PALETTE_BYTES;
        if need_obj > ents.object_cap || need_pal > ents.palette_cap {
            let oc = need_obj.max(ents.object_cap).next_power_of_two();
            let pc = need_pal.max(ents.palette_cap).next_power_of_two();
            let (o, p, g) = make_object_buffers(&self.device, &ents.object_layout, oc, pc);
            (ents.object_buf, ents.palette_buf, ents.object_group) = (o, p, g);
            if let Some(ix) = ents.inst47.as_mut() { ix.group = None; } // perf47: palette buffer replaced
            (ents.object_cap, ents.palette_cap) = (oc, pc);
        }
        // render15: grow the persistent staging (new slots = identity bones,
        // slot 0 = identity palette bound for rigid models, never read).
        let identity = Mat4::IDENTITY.to_cols_array();
        if ents.object_staging.len() < need_obj as usize {
            ents.object_staging.resize(need_obj as usize, 0);
        }
        if ents.palette_staging.len() < need_pal as usize {
            let old = ents.palette_staging.len();
            ents.palette_staging.resize(need_pal as usize, 0);
            for bone in ents.palette_staging[old..].chunks_exact_mut(64) {
                bone.copy_from_slice(bytemuck::cast_slice(&identity));
            }
            ents.palette_used.resize((need_pal / PALETTE_BYTES) as usize, MAX_BONES);
        }
        let obj_bytes = &mut ents.object_staging;
        let pal_bytes = &mut ents.palette_staging;
        let mut out = Vec::with_capacity(visible.len());
        let mut next_pal = 1u64;
        for (i, e) in visible.iter().enumerate() {
            let o = ObjectUniform {
                model: e.transform.to_cols_array_2d(),
                paint: { let (c, a) = paint_alpha(e.paint); [c[0], c[1], c[2], a] }, // peds38: a = fade opacity
                misc: [0.6, 0.0, paint_slot60(e.paint), char80(e.paint)], // sr2light60: z = actor slot + 1; wreck80: w = charred amount
            };
            let off = i as u64 * ents.align;
            obj_bytes[off as usize..off as usize + size_of::<ObjectUniform>()].copy_from_slice(bytemuck::bytes_of(&o));
            let mut pal_off = 0u64;
            if e.model.skinned {
                pal_off = next_pal * PALETTE_BYTES;
                next_pal += 1;
                // render15: copy only the supplied bones; reset a longer old tail.
                let slot = next_pal as usize - 1;
                let used = e.palette.map_or(0, |p| p.len().min(MAX_BONES));
                let old_used = std::mem::replace(&mut ents.palette_used[slot], used);
                for b in 0..used.max(old_used) {
                    let m = if b < used { e.palette.and_then(|p| p.get(b)).filter(|m| m.is_finite()).copied().unwrap_or(Mat4::IDENTITY) } else { Mat4::IDENTITY };
                    let at = (pal_off as usize) + b * 64;
                    pal_bytes[at..at + 64].copy_from_slice(bytemuck::cast_slice(&m.to_cols_array()));
                }
            }
            let (lo, hi) = transform_aabb(e.transform, e.model.min, e.model.max); // perf38
            if let Some(ix) = ents.inst47.as_mut() { // perf47: same object data, base bone index in misc.y
                let mut oi = o;
                oi.misc[1] = (pal_off / 64) as f32;
                let at = i * size_of::<ObjectUniform>();
                if ix.staging.len() < at + size_of::<ObjectUniform>() { ix.staging.resize(at + size_of::<ObjectUniform>(), 0); }
                ix.staging[at..at + size_of::<ObjectUniform>()].copy_from_slice(bytemuck::bytes_of(&oi));
            }
            out.push(Prepared { model: e.model, object_offset: off as u32, palette_offset: pal_off as u32, lo, hi, inst: i as u32 });
        }
        if let Some(ix) = ents.inst47.as_mut() { // perf47
            let need = (visible.len() * size_of::<ObjectUniform>()) as u64;
            if need > ix.cap {
                ix.cap = need.next_power_of_two().max(96 * 256);
                ix.buf = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some("perf47 entity objects"), size: ix.cap, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
                ix.group = None;
            }
            if ix.group.is_none() {
                ix.group = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("perf47 entity objects"),
                    layout: &ix.layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: ix.buf.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: ents.palette_buf.as_entire_binding() },
                    ],
                }));
            }
            self.queue.write_buffer(&ix.buf, 0, &ix.staging[..need as usize]);
        }
        self.queue.write_buffer(&ents.object_buf, 0, &ents.object_staging[..need_obj as usize]);
        self.queue.write_buffer(&ents.palette_buf, 0, &ents.palette_staging[..need_pal as usize]);
        out
    }

    /// Draw the opaque (or, with `glass`, the blended glass) ranges of the
    /// prepared entities. Group 0 (globals) must be bound. Returns
    /// (draw calls, triangles).
    /// world2: entity casters into the open sun shadow cascade (no glass).
    /// perf38: `cascade` = skip casters whose AABB does not touch that cascade's volume (they would be
    /// fully clipped: same test as the world meshes, no depth clamp) -> identical shadow map, fewer draws.
    pub(crate) fn draw_shadow_entities(&self, pass: &mut wgpu::RenderPass<'_>, prepared: &[Prepared<'_>], cascade: Option<&crate::shadow::Cascade>) {
        let Some(ents) = self.ents.as_ref() else { return };
        if let Some(ix) = ents.inst47.as_ref() && let Some(g) = ix.group.as_ref() { return draw_shadow_inst47(pass, prepared, cascade, ix, g); } // perf47
        let mut current: Option<bool> = None;
        let mut cur_b = usize::MAX; // perf40: bound entity pool block
        for p in prepared {
            if cascade.is_some_and(|c| !c.touches_aabb(p.lo, p.hi)) { continue; } // perf38
            let m = p.model;
            if current != Some(m.skinned) {
                pass.set_pipeline(if m.skinned { &ents.shadow_skinned } else { &ents.shadow_model });
                current = Some(m.skinned);
            }
            pass.set_bind_group(2, &ents.object_group, &[p.object_offset, p.palette_offset]);
            if cur_b != m.block { // perf40
                pass.set_vertex_buffer(0, m.vertex.slice(..));
                pass.set_index_buffer(m.index.slice(..), wgpu::IndexFormat::Uint32);
                cur_b = m.block;
            }
            let (bv, o) = (m.base_vertex, m.ifirst); // perf40
            let Ok(draws) = m.draws.lock() else { continue }; // tex29
            // perf39: STILWATER_PERF39_SHMERGE (default on): no per-draw state in the depth pass -> contiguous
            // index ranges go out as one draw (same triangles, same order). =0 = one draw per material.
            let mut run: Option<(u32, u32)> = None;
            for d in draws.iter().filter(|d| !d.glass && !d.noshadow) { // render55: + noshadow
                match run {
                    Some((a, b)) if b == d.first && perf39_shmerge_on() => run = Some((a, d.first + d.count)),
                    Some((a, b)) => { pass.draw_indexed(a + o..b + o, bv, 0..1); crate::cmd_add(7, 1); run = Some((d.first, d.first + d.count)); } // perf40
                    None => run = Some((d.first, d.first + d.count)),
                }
            }
            if let Some((a, b)) = run { pass.draw_indexed(a + o..b + o, bv, 0..1); crate::cmd_add(7, 1); } // perf39 // perf40
        }
    }

    pub(crate) fn draw_entities(&self, pass: &mut wgpu::RenderPass<'_>, prepared: &[Prepared<'_>], glass: bool) -> (usize, usize) {
        let Some(ents) = self.ents.as_ref() else { return (0, 0) };
        if (!glass || perf47_iglass_on()) && let Some(ix) = ents.inst47.as_ref() && let Some(g) = ix.group.as_ref() { return draw_entities_inst47(pass, prepared, ix, g, glass); } // perf47
        let (mut calls, mut tris) = (0, 0);
        // hair22: pipeline per draw: 0 model, 1 skinned, 2 glass, 3 hair core, 4 hair blend.
        // Opaque pass: everything but glass (hair = core); blended pass: glass + hair fringe.
        let mut current: Option<u8> = None;
        let mut cur_g = usize::MAX; // perf39
        let mut cur_b = usize::MAX; // perf40
        for p in prepared {
            let m = p.model;
            let wanted = |d: &GpuEntityDraw| if glass { d.glass || d.hair } else { !d.glass };
            let Ok(draws) = m.draws.lock() else { continue }; // tex29
            if !draws.iter().any(|d| wanted(d)) {
                continue;
            }
            pass.set_bind_group(2, &ents.object_group, &[p.object_offset, p.palette_offset]);
            if cur_b != m.block { // perf40: c.einst = entity VB+IB binds now
                pass.set_vertex_buffer(0, m.vertex.slice(..));
                pass.set_index_buffer(m.index.slice(..), wgpu::IndexFormat::Uint32);
                crate::cmd_add(4, 1); // perf39
                cur_b = m.block;
            }
            for d in draws.iter().filter(|d| wanted(d)) {
                let pipe: u8 = match (glass, d.hair) {
                    (false, true) => 3,
                    (true, true) => 4,
                    (true, false) => if m.skinned { 5 } else { 2 }, // scene25
                    (false, false) => m.skinned as u8,
                };
                if current != Some(pipe) {
                    pass.set_pipeline(match pipe {
                        0 => &ents.model,
                        1 => &ents.skinned,
                        2 => &ents.glass,
                        3 => &ents.hair,
                        5 => &ents.skinned_glass, // scene25
                        _ => &ents.hair_blend,
                    });
                    current = Some(pipe);
                    cur_g = usize::MAX; // perf39
                }
                let gp = &d.group as *const wgpu::BindGroup as usize; // perf39: skip re-binding the same material group
                if gp != cur_g || !perf39_ededup_on() { pass.set_bind_group(1, &d.group, &[]); crate::cmd_add(5, 1); cur_g = gp; }
                pass.draw_indexed(d.first + m.ifirst..d.first + d.count + m.ifirst, m.base_vertex, 0..1); // perf40
                calls += 1; crate::cmd_add(6, 1); // perf39
                tris += d.count as usize / 3;
            }
        }
        (calls, tris)
    }
}

/// hair22: two-pass hair shells. STILWATER_HAIR22=0 = old single alpha test (cut 0.5, no lift);
/// STILWATER_HAIR22_CUT (opaque core threshold, default 0.9), STILWATER_HAIR22_LIFT (metres, default 0.003).
/// look24: character hair/skin look knobs. STILWATER_LOOK24=0 = s23 look (A/B);
/// STILWATER_LOOK24_HAIRK = hair tint multiplier (default 1).
#[derive(Clone, Copy)]
struct Look24 {
    on: bool,
    hair_k: f32,
}

fn look24() -> Look24 {
    static L: std::sync::OnceLock<Look24> = std::sync::OnceLock::new();
    *L.get_or_init(|| Look24 {
        on: std::env::var("STILWATER_LOOK24").as_deref() != Ok("0"),
        hair_k: std::env::var("STILWATER_LOOK24_HAIRK").ok().and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(1.0).clamp(0.0, 4.0),
    })
}

#[derive(Clone, Copy)]
struct Hair22 {
    on: bool,
    cut: f32,
    lift: f32,
}

fn hair22() -> Hair22 {
    static H: std::sync::OnceLock<Hair22> = std::sync::OnceLock::new();
    *H.get_or_init(|| {
        let f = |k: &str, d: f32| std::env::var(k).ok().and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(d);
        Hair22 {
            on: std::env::var("STILWATER_HAIR22").as_deref() != Ok("0"),
            cut: f("STILWATER_HAIR22_CUT", 0.9).clamp(0.05, 1.0),
            lift: f("STILWATER_HAIR22_LIFT", 0.003).clamp(0.0, 0.05),
        }
    })
}

/// Tints are given linear already; only guard against bad values.
/// render21: sRGB-decode a tint in 0..1 (values above 1 are brighten factors: kept).
fn tint_decode(c: f32) -> f32 {
    let c = srgb_keep(c);
    if c <= 1.0 { crate::srgb_to_linear(c) } else { c }
}

/// render21: STILWATER_R21_TINT=1 = sRGB-decoded character tints (unverified, opt-in).
fn render21_tint_srgb() -> bool {
    crate::look23_tint_srgb() // look23: default ON (was opt-in STILWATER_R21_TINT=1)
}

fn srgb_keep(c: f32) -> f32 {
    if c.is_finite() { c.clamp(0.0, 16.0) } else { 1.0 }
}

/// perf39: STILWATER_PERF39_EDEDUP=0 = old (material group re-bound before every entity draw).
/// perf40: entity VB/IB pool. Default OFF = old (every entity model owns its buffers); STILWATER_PERF40_EPOOL=1 to try.
/// Not a proven win (qa19_4093/4094: c.einst 150 -> 3-7 binds/frame, pictures identical, but e.main+e.finish
/// within run-to-run noise: chase lvl5 2.46 vs 2.51 ms, night 2.10 vs 2.30, junction mixed).
fn perf40_epool_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF40_EPOOL").as_deref() == Ok("1"))
}

fn perf39_ededup_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF39_EDEDUP").as_deref() != Ok("0"))
}
/// perf39: STILWATER_PERF39_SHMERGE=0 = old (one shadow draw per entity material).
fn perf39_shmerge_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF39_SHMERGE").as_deref() != Ok("0"))
}

/// shadow149: number of camera-visible entries at the front of the last prepare_entities result (the rest are shadow-only casters).
pub(crate) static ENT_MAIN149: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(usize::MAX);
pub(crate) static SHONLY149: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// shadow149 SHADOW149 (#268, default ON, =0 old): off-screen entity shadow casters + cascade blend (shadow.wgsl).
pub fn shadow149_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_SHADOW149").as_deref() != Ok("0"))
}

fn transform_aabb(m: Mat4, lo: Vec3, hi: Vec3) -> (Vec3, Vec3) {
    let mut a = Vec3::splat(f32::MAX);
    let mut b = Vec3::splat(f32::MIN);
    for k in 0..8 {
        let c = Vec3::new(
            if k & 1 == 0 { lo.x } else { hi.x },
            if k & 2 == 0 { lo.y } else { hi.y },
            if k & 4 == 0 { lo.z } else { hi.z },
        );
        let p = m.transform_point3(c);
        a = a.min(p);
        b = b.max(p);
    }
    (a, b)
}

/// cars25: car material layers (normal/spec/dirt/env); STILWATER_CARS25=0 = old flat look.
pub fn cars25_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARS25").map_or(true, |v| v.trim() != "0"))
}

/// perf47: STILWATER_PERF47_DIAG=1 -> every 600 prepares log the visible entity mix
/// (models shared by several instances = instancing candidates). Diagnostic only.
fn perf47_diag_log(visible: &[&EntityInstance<'_>]) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if !*ON.get_or_init(|| std::env::var("STILWATER_PERF47_DIAG").as_deref() == Ok("1")) { return; }
    if N.fetch_add(1, Ordering::Relaxed) % 600 != 299 { return; }
    let mut h: std::collections::HashMap<usize, (u32, bool, usize, usize)> = std::collections::HashMap::new();
    for e in visible {
        let nd = e.model.draws.lock().map_or(0, |d| d.len());
        let x = h.entry(e.model as *const GpuModel as usize).or_insert((0, e.model.skinned, nd, e.model.triangles));
        x.0 += 1;
    }
    let (mut rig_e, mut rig_m, mut sk_e, mut sk_m, mut draws, mut inst_draws, mut rig_draws, mut rig_inst) = (0u32, 0u32, 0u32, 0u32, 0usize, 0usize, 0usize, 0usize);
    for (_, &(c, sk, nd, _)) in &h {
        draws += c as usize * nd; inst_draws += nd;
        if sk { sk_e += c; sk_m += 1; } else { rig_e += c; rig_m += 1; rig_draws += c as usize * nd; rig_inst += nd; }
    }
    let mut top: Vec<_> = h.values().copied().collect();
    top.sort_by(|a, b| (b.0 as usize * b.2).cmp(&(a.0 as usize * a.2)));
    let t: Vec<String> = top.iter().take(10).map(|&(c, sk, nd, tr)| format!("{}x{}{}/{}t", c, nd, if sk { "s" } else { "r" }, tr)).collect();
    log::info!("perf47 diag ents {} models {} | rigid {} ents {} models | skinned {} ents {} models | draws {} -> instanced {} (rigid {} -> {}) | top {}",
        visible.len(), h.len(), rig_e, rig_m, sk_e, sk_m, draws, inst_draws, rig_draws, rig_inst, t.join(" "));
}

/// perf47: STILWATER_PERF47_INST (default ON since 19:00Z; =0 = old) = instanced entity draws (one draw per model material for all
/// visible instances of that model). Default OFF = old (one draw per entity per material).
pub(crate) fn perf47_inst_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF47_INST").as_deref() != Ok("0")) // perf47: DEFAULT ON (qa47 GREEN 18:57Z), =0 = old
}

/// perf47: stable grouping of instances by model (order of first appearance).
fn group_by_model<'v, 'a>(visible: Vec<&'v EntityInstance<'a>>) -> Vec<&'v EntityInstance<'a>> {
    let mut rank: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    let mut keyed: Vec<(usize, usize, &'v EntityInstance<'a>)> = Vec::with_capacity(visible.len());
    for (i, e) in visible.into_iter().enumerate() {
        let n = rank.len();
        let r = *rank.entry(e.model as *const GpuModel as usize).or_insert(n);
        keyed.push((r, i, e));
    }
    keyed.sort_unstable_by_key(|k| (k.0, k.1));
    keyed.into_iter().map(|k| k.2).collect()
}

/// perf47: instanced variant of the entity shader. Group 2 = storage arrays (objects in instance
/// order; every palette as one bone array, base bone in Object.misc.y). Each entry point loads its
/// object into a private `obj` (vertex: by instance_index, fragment: by a flat varying), so the
/// shading maths are the unchanged entity.wgsl text. None if an anchor moved (instancing then off).
pub(crate) fn entity_inst_source() -> Option<String> {
    let mut s = entity_source().replace("\r\n", "\n");
    let decl = "@group(2) @binding(0) var<uniform> obj: Object;\n@group(2) @binding(1) var<uniform> pal: Palette;";
    if !s.contains(decl) { return None; }
    s = s.replace(decl, "@group(2) @binding(0) var<storage, read> objs: array<Object>;\n@group(2) @binding(1) var<storage, read> pbones: array<mat4x4<f32>>;\nvar<private> obj: Object;\nvar<private> pbase: u32;\nvar<private> inst_p: u32;");
    s = s.replace("pal.bones[", "pbones[pbase + ");
    /* car132: the flat `inst` varying goes at the end of EOut on the next free location (DCL2131 era: uvd took 6, skin 7 -> the
       old fixed location 6 clashed), set in finish() just before its return (uvd / skin lines broke the old anchor) */
    let so = s.find("struct EOut {")?;
    let se = so + s[so..].find("\n};")?;
    let next = s[so..se].match_indices("@location(").filter_map(|(k, _)| { let r = &s[so + k + 10..se]; r[..r.find(')')?].trim().parse::<u32>().ok() }).max()? + 1;
    s.insert_str(se, &format!("\n    @location({next}) @interpolate(flat) inst: u32,"));
    let fo = s.find("fn finish(")?;
    let fr = fo + s[fo..].find("\n    return o;\n}")?;
    s.insert_str(fr, "\n    o.inst = inst_p;");
    let mut out = String::new();
    let mut rest = s.as_str();
    let mut nv = 0;
    while let Some(k) = rest.find("@vertex\nfn ") {
        out.push_str(&rest[..k]);
        rest = &rest[k..];
        let close = rest.find("\n) -> ")?;
        let brace = close + rest[close..].find('{')?;
        if !rest[..close].trim_end().ends_with(',') { return None; }
        out.push_str(&rest[..close]);
        out.push_str("\n    @builtin(instance_index) ii_: u32,");
        out.push_str(&rest[close..=brace]);
        out.push_str("\n    obj = objs[ii_]; pbase = u32(obj.misc.y); inst_p = ii_;");
        rest = &rest[brace + 1..];
        nv += 1;
    }
    out.push_str(rest);
    let fr = "(i: EOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {";
    let nf = out.matches(fr).count();
    out = out.replace(fr, &format!("{fr}\n    obj = objs[i.inst];"));
    (nv >= 5 && nf >= 3).then_some(out)
}

fn make_inst47(device: &wgpu::Device, globals_layout: &wgpu::BindGroupLayout, material_layout: &wgpu::BindGroupLayout, shadow_map: &crate::shadow::ShadowMap, color_format: wgpu::TextureFormat, samples: u32) -> Option<Inst47> {
    let Some(src) = entity_inst_source().map(|s| s + &crate::world145::entity_inst_extra()) /* world145 */ else { log::warn!("perf47: entity shader anchors moved - instancing OFF"); return None };
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("entity perf47"), source: wgpu::ShaderSource::Wgsl(crate::samp176::source(src).into()) });
    let st = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    };
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("perf47 entity objects"), entries: &[st(0), st(1)] });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("entity perf47"), bind_group_layouts: &[Some(globals_layout), Some(material_layout), Some(&layout), Some(&shadow_map.layout)], immediate_size: 0 });
    let spl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("entity shadow perf47"), bind_group_layouts: &[Some(globals_layout), None, Some(&layout), Some(&shadow_map.depth_layout)], immediate_size: 0 });
    let skin_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Uint8x4, 4 => Float32x4];
    let model_attrs = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x2, 4 => Float32x2]; // car131c: + uv2
    // same states as EntityGpu::new make / make_shadow (opaque only)
    let targets = [Some(wgpu::ColorTargetState { format: color_format, blend: None, write_mask: wgpu::ColorWrites::ALL })];
    let make = |label: &str, vs: &str, fs: Option<&str>, attrs: &[wgpu::VertexAttribute], stride: u64| {
        let shadow = fs.is_none();
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(if shadow { &spl } else { &pl }),
            vertex: wgpu::VertexState { module: &module, entry_point: Some(vs), compilation_options: Default::default(), buffers: &[wgpu::VertexBufferLayout { array_stride: stride, step_mode: wgpu::VertexStepMode::Vertex, attributes: attrs }] },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, front_face: wgpu::FrontFace::Ccw, cull_mode: None, ..Default::default() },
            depth_stencil: Some(if shadow {
                wgpu::DepthStencilState { format: DEPTH_FORMAT, depth_write_enabled: Some(true), depth_compare: Some(wgpu::CompareFunction::LessEqual), stencil: Default::default(), bias: wgpu::DepthBiasState { constant: 2, slope_scale: 1.5, clamp: 0.0 } }
            } else {
                wgpu::DepthStencilState { format: DEPTH_FORMAT, depth_write_enabled: Some(true), depth_compare: Some(wgpu::CompareFunction::GreaterEqual), stencil: Default::default(), bias: Default::default() }
            }),
            multisample: if shadow { wgpu::MultisampleState::default() } else { wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false } },
            fragment: fs.map(|fs| wgpu::FragmentState { module: &module, entry_point: Some(fs), compilation_options: Default::default(), targets: &targets }),
            multiview_mask: None,
            cache: None,
        })
    };
    // perf47 IGLASS: blended variants = EntityGpu::new make(.., blend = true) states
    let btargets = [Some(wgpu::ColorTargetState { format: color_format, blend: Some(wgpu::BlendState::ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL })];
    let make_b = |label: &str, vs: &str, fs: &str, attrs: &[wgpu::VertexAttribute], stride: u64| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&pl),
            vertex: wgpu::VertexState { module: &module, entry_point: Some(vs), compilation_options: Default::default(), buffers: &[wgpu::VertexBufferLayout { array_stride: stride, step_mode: wgpu::VertexStepMode::Vertex, attributes: attrs }] },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, front_face: wgpu::FrontFace::Ccw, cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH_FORMAT, depth_write_enabled: Some(false), depth_compare: Some(wgpu::CompareFunction::GreaterEqual), stencil: Default::default(), bias: Default::default() }),
            multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(fs), compilation_options: Default::default(), targets: &btargets }),
            multiview_mask: None,
            cache: None,
        })
    };
    let ss = SkinVertex::STRIDE as u64;
    let ms = size_of::<ModelVertex>() as u64;
    let buf = device.create_buffer(&wgpu::BufferDescriptor { label: Some("perf47 entity objects"), size: 96 * 256, usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
    log::info!("perf47: instanced entity drawing ON (default; STILWATER_PERF47_INST=0 = old)");
    // world145 FENCESH145: same depth state as the other shadow pipelines + material group + alpha test
    let cpl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("entity shadow cut145"), bind_group_layouts: &[Some(globals_layout), Some(material_layout), Some(&layout), Some(&shadow_map.depth_layout)], immediate_size: 0 });
    let shadow_cut145 = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("entity shadow cut145"),
        layout: Some(&cpl),
        vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_shadow_cut145"), compilation_options: Default::default(), buffers: &[wgpu::VertexBufferLayout { array_stride: ms, step_mode: wgpu::VertexStepMode::Vertex, attributes: &model_attrs }] },
        primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleList, front_face: wgpu::FrontFace::Ccw, cull_mode: None, ..Default::default() },
        depth_stencil: Some(wgpu::DepthStencilState { format: DEPTH_FORMAT, depth_write_enabled: Some(true), depth_compare: Some(wgpu::CompareFunction::LessEqual), stencil: Default::default(), bias: wgpu::DepthBiasState { constant: 2, slope_scale: 1.5, clamp: 0.0 } }),
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs_shadow_cut145"), compilation_options: Default::default(), targets: &[] }),
        multiview_mask: None,
        cache: None,
    });
    Some(Inst47 {
        shadow_cut145,
        model: make("entity model perf47", "vs_model", Some("fs_entity"), &model_attrs, ms),
        skinned: make("entity skinned perf47", "vs_skinned", Some("fs_entity"), &skin_attrs, ss),
        hair: make("entity hair perf47", "vs_skinned_hair", Some("fs_entity"), &skin_attrs, ss),
        shadow_model: make("entity model shadow perf47", "vs_shadow_model", None, &model_attrs, ms),
        shadow_skinned: make("entity skinned shadow perf47", "vs_shadow_skinned", None, &skin_attrs, ss),
        glass: make_b("entity glass perf47", "vs_model", "fs_entity_glass", &model_attrs, ms),
        skinned_glass: make_b("entity skinned glass perf47", "vs_skinned", "fs_entity_glass", &skin_attrs, ss),
        hair_blend: make_b("entity hair blend perf47", "vs_skinned_hair", "fs_entity_hair", &skin_attrs, ss),
        layout,
        buf,
        cap: 96 * 256,
        staging: Vec::new(),
        group: None,
    })
}

/// perf47: end of the run of prepared entities sharing prepared[i].model.
fn model_run_end(prepared: &[Prepared<'_>], i: usize) -> usize {
    let m = prepared[i].model as *const GpuModel;
    let mut j = i + 1;
    while j < prepared.len() && std::ptr::eq(prepared[j].model, m) && prepared[j].inst == prepared[j - 1].inst + 1 { j += 1; }
    j
}

/// perf47: opaque entity pass, one draw per model material for all its instances (same draws,
/// pipelines and material groups as draw_entities, instance range instead of one object offset).
fn draw_entities_inst47(pass: &mut wgpu::RenderPass<'_>, prepared: &[Prepared<'_>], ix: &Inst47, group: &wgpu::BindGroup, glass: bool) -> (usize, usize) {
    let (mut calls, mut tris) = (0, 0);
    let mut current: Option<u8> = None;
    let mut cur_g = usize::MAX;
    let mut cur_b = usize::MAX;
    let mut i = 0;
    while i < prepared.len() {
        let j = model_run_end(prepared, i);
        let m = prepared[i].model;
        let insts = prepared[i].inst..prepared[i].inst + (j - i) as u32;
        i = j;
        let Ok(draws) = m.draws.lock() else { continue };
        // same draw selection + pipelines as draw_entities (opaque: !glass; blended: glass + hair fringe)
        for d in draws.iter().filter(|d| if glass { d.glass || d.hair } else { !d.glass }) {
            let pipe: u8 = match (glass, d.hair) {
                (false, true) => 3,
                (true, true) => 4,
                (true, false) => if m.skinned { 5 } else { 2 },
                (false, false) => m.skinned as u8,
            };
            if current != Some(pipe) {
                pass.set_pipeline(match pipe { 0 => &ix.model, 1 => &ix.skinned, 2 => &ix.glass, 3 => &ix.hair, 5 => &ix.skinned_glass, _ => &ix.hair_blend });
                pass.set_bind_group(2, group, &[]);
                current = Some(pipe);
                cur_g = usize::MAX;
            }
            if cur_b != m.block {
                pass.set_vertex_buffer(0, m.vertex.slice(..));
                pass.set_index_buffer(m.index.slice(..), wgpu::IndexFormat::Uint32);
                crate::cmd_add(4, 1);
                cur_b = m.block;
            }
            let gp = &d.group as *const wgpu::BindGroup as usize;
            if gp != cur_g { pass.set_bind_group(1, &d.group, &[]); crate::cmd_add(5, 1); cur_g = gp; }
            pass.draw_indexed(d.first + m.ifirst..d.first + d.count + m.ifirst, m.base_vertex, insts.clone());
            calls += 1;
            crate::cmd_add(6, 1);
            tris += d.count as usize / 3 * insts.len();
        }
    }
    (calls, tris)
}

/// perf47: shadow casters instanced: per model, contiguous runs of instances that touch the cascade.
fn draw_shadow_inst47(pass: &mut wgpu::RenderPass<'_>, prepared: &[Prepared<'_>], cascade: Option<&crate::shadow::Cascade>, ix: &Inst47, group: &wgpu::BindGroup) {
    let mut late150: Vec<(&GpuModel, std::ops::Range<u32>)> = Vec::new(); // rend150 CUTLAST150
    let mut current: Option<bool> = None;
    let mut cur_b = usize::MAX;
    let mut i = 0;
    while i < prepared.len() {
        let j = model_run_end(prepared, i);
        let m = prepared[i].model;
        let mut k = i;
        i = j;
        let Ok(draws) = m.draws.lock() else { continue };
        while k < j {
            if cascade.is_some_and(|c| !c.touches_aabb(prepared[k].lo, prepared[k].hi)) { k += 1; continue; }
            let mut e = k + 1;
            while e < j && !cascade.is_some_and(|c| !c.touches_aabb(prepared[e].lo, prepared[e].hi)) { e += 1; }
            let insts = prepared[k].inst..prepared[k].inst + (e - k) as u32;
            k = e;
            if current != Some(m.skinned) {
                pass.set_pipeline(if m.skinned { &ix.shadow_skinned } else { &ix.shadow_model });
                pass.set_bind_group(2, group, &[]);
                current = Some(m.skinned);
            }
            if cur_b != m.block {
                pass.set_vertex_buffer(0, m.vertex.slice(..));
                pass.set_index_buffer(m.index.slice(..), wgpu::IndexFormat::Uint32);
                cur_b = m.block;
            }
            let (bv, o) = (m.base_vertex, m.ifirst);
            let mut run: Option<(u32, u32)> = None;
            for d in draws.iter().filter(|d| !d.glass && !d.noshadow && !d.cut145) { // render55: + noshadow
                match run {
                    Some((a, b)) if b == d.first && perf39_shmerge_on() => run = Some((a, d.first + d.count)),
                    Some((a, b)) => { pass.draw_indexed(a + o..b + o, bv, insts.clone()); crate::cmd_add(7, 1); run = Some((d.first, d.first + d.count)); }
                    None => run = Some((d.first, d.first + d.count)),
                }
            }
            if let Some((a, b)) = run { pass.draw_indexed(a + o..b + o, bv, insts.clone()); crate::cmd_add(7, 1); }
            if cutlast150_on() { if draws.iter().any(|d| d.cut145 && !d.glass && !d.noshadow) { late150.push((m, insts)); } continue; } // rend150: drawn after every solid caster
            // world145 FENCESH145 (#250): chain-link / barb wire ranges with their texture
            for d in draws.iter().filter(|d| d.cut145 && !d.glass && !d.noshadow) {
                if current.is_some() {
                    pass.set_pipeline(&ix.shadow_cut145);
                    pass.set_bind_group(2, group, &[]);
                    current = None;
                }
                pass.set_bind_group(1, &d.group, &[]);
                pass.draw_indexed(d.first + o..d.first + d.count + o, bv, insts.clone());
                crate::cmd_add(7, 1);
            }
        }
    }
    // rend150 CUTLAST150 (#268): cut-out casters (chain-link, barb wire) last, see cutlast150_on.
    if late150.is_empty() { return; }
    pass.set_pipeline(&ix.shadow_cut145);
    pass.set_bind_group(2, group, &[]);
    cur_b = usize::MAX;
    for (m, insts) in late150 {
        let Ok(draws) = m.draws.lock() else { continue };
        if cur_b != m.block {
            pass.set_vertex_buffer(0, m.vertex.slice(..));
            pass.set_index_buffer(m.index.slice(..), wgpu::IndexFormat::Uint32);
            cur_b = m.block;
        }
        for d in draws.iter().filter(|d| d.cut145 && !d.glass && !d.noshadow) {
            pass.set_bind_group(1, &d.group, &[]);
            pass.draw_indexed(d.first + m.ifirst..d.first + d.count + m.ifirst, m.base_vertex, insts.clone());
            crate::cmd_add(7, 1);
        }
    }
}

/// rend150 CUTLAST150 (#268 USER s149 'shadows missing'): since FENCESH145 the textured cut-out shadow pipeline was switched in
/// and out between the solid entity casters; every entity drawn after the first chain-link prop then left nothing in the shadow
/// map (cars, peds, lamp posts, signals, signs), VERIFIED by ablation job render12 14160 (FENCESH145=0 or PERF47_INST=0 = all
/// back). Now all solid casters go first, the cut-outs last (one pipeline switch). STILWATER_CUTLAST150=0 = old.
fn cutlast150_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_CUTLAST150").as_deref() != Ok("0"))
}

/// perf47: STILWATER_PERF47_EMERGE (default ON since 19:00Z; =0 = old) = merge index-contiguous entity draw ranges whose material is
/// identical (every EntityDraw field but first/count) into one draw at upload: same triangles, same
/// order, same material -> same picture, fewer draws + material binds. Default OFF = old.
fn perf47_emerge_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF47_EMERGE").as_deref() != Ok("0")) // perf47: DEFAULT ON (qa47 GREEN 18:57Z), =0 = old
}

fn merge_entity_draws47(draws: &[EntityDraw]) -> Vec<EntityDraw> {
    static IN: AtomicU64 = AtomicU64::new(0);
    static OUT: AtomicU64 = AtomicU64::new(0);
    static MODELS: AtomicU64 = AtomicU64::new(0);
    let key = |d: &EntityDraw| format!("{:?}", EntityDraw { first: 0, count: 0, ..d.clone() });
    let mut out: Vec<EntityDraw> = Vec::with_capacity(draws.len());
    let mut last = String::new();
    for d in draws {
        let k = key(d);
        if let Some(p) = out.last_mut() && p.first + p.count == d.first && p.count % 3 == 0 && d.count % 3 == 0 && k == last {
            p.count += d.count;
            continue;
        }
        out.push(d.clone());
        last = k;
    }
    let i = IN.fetch_add(draws.len() as u64, Ordering::Relaxed) + draws.len() as u64;
    let o = OUT.fetch_add(out.len() as u64, Ordering::Relaxed) + out.len() as u64;
    let m = MODELS.fetch_add(1, Ordering::Relaxed) + 1;
    if m <= 20 || m % 100 == 0 { log::info!("perf47 emerge: model {} draws {} -> {} (total {} models {} -> {})", m, draws.len(), out.len(), m, i, o); }
    out
}

/// perf47: STILWATER_PERF47_IGLASS=1 = the blended pass (car glass, hair fringe) instanced too
/// (needs INST). Default OFF = old per-entity blended draws.
fn perf47_iglass_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_PERF47_IGLASS").as_deref() == Ok("1"))
}

/// world122 (#91/#106): second-texture name prefix for props cut from the chunk static mesh (props_dyn): the decal on uv1 is
/// drawn only inside 0..1 (transparent border, the static chunk decal-layer rule) instead of wrapping. The prefix is not part
/// of the texture name.
pub const CLAMP122: &str = "clamp122:";
fn strip122(n: &str) -> &str {
    n.strip_prefix(CLAMP122).or_else(|| n.strip_prefix(DCL2_131)).unwrap_or(n) // car131c: + DCL2_131
}
/// car131c DCL2131 (#170): `EntityDraw::spec` name prefix = the texture is the car's Decal_Map_2 (slot 0x5c9ff0a8, sampled on
/// ModelVertex::uv2, outside 0..1 transparent, blended after Decal_Map_1), not a spec mask. Only for rigid car draws (car > 0).
pub const DCL2_131: &str = "dcl2_131:";
