// SPDX-License-Identifier: Apache-2.0
//! sr2tex42: Saints Row 2 textures + materials for the engine (NEW, owner sr2tex42).
//!
//! - Textures: every SR2 bitmap is found by name through a global index of all `pegs.vpp_pc`
//!   headers (built once, lazily, on the first lookup - call from a loader thread), its
//!   `textures.vpp_pc` `<stem>.g_peg_pc` pixels decoded once into a CPU `TextureData` cache and
//!   uploaded once into a GPU cache kept alive here (`ensure_gpu`). Never per frame.
//!   Texture keys = `sr2:<lower-case bitmap name>` (no clash with SR1 names like missing-alpha.tga).
//! - Materials: `draw_for(&Sr2Material, &texture_names)` maps an SR2 shader family + slots to an
//!   `Sr2Draw` (diffuse/normal/spec/dirt, paint, glass, skip) and `entity_draw` to sr-render's
//!   `EntityDraw`. Slot meanings: VERIFIED by texture names on retail files for the car shaders
//!   listed in `family`; character families use the name heuristic in `pick` (GUESSED).
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use sr_formats::sr2_material::{self, Sr2Material, Sr2TexSlot};
use sr_formats::sr2_peg;
use sr_formats::sr2_vpp::{find_sr2_install, Sr2Vpp};
use sr_render::{EntityDraw, EntityShade, GpuTexture, Renderer, TextureData};

/// Texture key used for SR2 bitmaps in the renderer cache.
pub fn key(name: &str) -> String {
    format!("sr2:{}", name.to_ascii_lowercase())
}

struct Install {
    dir: PathBuf,
    /// whole pegs.vpp_pc (headers only, small) + its index
    pegs_data: Vec<u8>,
    pegs: Sr2Vpp,
    textures: Option<Sr2Vpp>,
    meshes: Option<Sr2Vpp>,
    /// lower bitmap name -> peg stems that contain it (first = first in archive order)
    by_name: HashMap<String, Vec<String>>,
}

fn install() -> Option<&'static Install> {
    static I: OnceLock<Option<Install>> = OnceLock::new();
    I.get_or_init(|| {
        let t0 = std::time::Instant::now();
        let dir = find_sr2_install()?;
        let pegs_data = std::fs::read(dir.join("pegs.vpp_pc")).ok()?;
        let pegs = Sr2Vpp::parse(&pegs_data).ok()?;
        let mut by_name: HashMap<String, Vec<String>> = HashMap::new();
        for e in pegs.entries.iter().filter(|e| e.name.ends_with(".peg_pc")) {
            let Ok(h) = Sr2Vpp::read_from(&pegs_data, e) else { continue };
            let Ok(p) = sr2_peg::parse(&h) else { continue };
            let stem = e.name.trim_end_matches(".peg_pc").to_ascii_lowercase();
            for b in &p.entries {
                by_name.entry(b.name.to_ascii_lowercase()).or_default().push(stem.clone());
            }
        }
        let textures = Sr2Vpp::open(dir.join("textures.vpp_pc")).ok();
        let meshes = Sr2Vpp::open(dir.join("meshes.vpp_pc")).ok();
        log::info!("sr2tex42: SR2 texture index {} bitmaps from {} pegs in {:.0} ms", by_name.len(), pegs.entries.len(), t0.elapsed().as_secs_f32() * 1000.0);
        Some(Install { dir, pegs_data, pegs, textures, meshes, by_name })
    })
    .as_ref()
}

/// Indexes of every other *.vpp_pc in the install (opened once, on the first miss in textures.vpp_pc).
fn others() -> &'static [Sr2Vpp] {
    static O: OnceLock<Vec<Sr2Vpp>> = OnceLock::new();
    O.get_or_init(|| {
        let Some(i) = install() else { return Vec::new() };
        let mut v = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&i.dir) {
            let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("vpp_pc"))).collect();
            paths.sort();
            for p in paths {
                let n = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
                if n == "textures.vpp_pc" || n == "pegs.vpp_pc" || n == "meshes.vpp_pc" {
                    continue;
                }
                if let Ok(x) = Sr2Vpp::open(&p) {
                    v.push(x);
                }
            }
        }
        v
    })
}

/// deco90: is this bitmap (texture key or bare name) in any SR2 peg? (true when no install / index, so callers keep the old path)
pub(crate) fn known90(name: &str) -> bool {
    install().is_none_or(|i| i.by_name.contains_key(name.trim_start_matches("sr2:").to_ascii_lowercase().as_str()))
}

/// True when the SR2 install was found (index built on first call).
pub fn available() -> bool {
    install().is_some()
}

/// Upload only the diffuse bitmaps referenced by this world mesh. City pegs are large,
/// so release each pack's pixels after upload and let the resident meshes own the GPU handles.
pub fn world_textures(renderer: &mut Renderer, mesh: &sr_render::MeshData, local: &str, colors: &HashMap<String, crate::sr2_chunk::DiffuseColor>) -> Vec<Arc<GpuTexture>> {
    let mut live = Vec::new();
    let Some(i) = install() else { return live };
    let mut groups = HashMap::<&str, Vec<(String,String)>>::new();
    for key in mesh.texture_names().into_iter().chain(crate::sr2_water78::texture_names(mesh)) { // water78: + water material maps
        if let Some(tex) = renderer.texture(&key) {
            live.push(tex);
            continue;
        }
        let name = colors.get(&key).map_or(key.as_str(), |c| c.source.as_str()).trim_start_matches("sr2:");
        if let Some(stems) = i.by_name.get(name) {
            let stem = stems.iter().find(|s| s.as_str() == local).or_else(|| stems.first());
            if let Some(stem) = stem { groups.entry(stem).or_default().push((name.to_owned(), key)); }
        }
    }
    for (stem, names) in groups {
        let Some(entry) = i.pegs.find(&format!("{stem}.peg_pc")) else { continue };
        let Ok(header) = Sr2Vpp::read_from(&i.pegs_data, entry) else { continue };
        let Ok(peg) = sr2_peg::parse(&header) else { continue };
        let file = format!("{stem}.g_peg_pc");
        let Some(Ok(data)) = i.textures.iter().chain(others()).find_map(|a| a.find(&file).map(|e| a.read(e))) else { continue };
        for (name, key) in names {
            let Some(e) = peg.entries.iter().find(|e| e.name.eq_ignore_ascii_case(&name)) else { continue };
            let mut mip = 0;
            while mip + 1 < e.mips as usize && (e.width.max(e.height) as usize >> mip) > 512 { mip += 1; }
            if let Ok(mut im) = sr2_peg::decode(&data, e, 0, mip) {
                if let Some(c) = colors.get(&key) {c.apply(&mut im.rgba);}
                let tex = TextureData::from_rgba_auto(&key, im.width as u32, im.height as u32, im.rgba);
                live.push(renderer.upload_texture(&tex));
            }
        }
    }
    live
}

/// boat85: CPU half of `world_textures` for a mid-ring chunk (runs on the boat85 worker): only keys ending in `suffix`,
/// bitmaps capped at `max_dim` px (smallest mip >= it). The returned TextureData keep the suffixed keys.
pub(crate) fn texture_data85(mesh: &sr_render::MeshData, local: &str, colors: &HashMap<String, crate::sr2_chunk::DiffuseColor>, suffix: &str, max_dim: usize) -> Vec<TextureData> {
    texture_data86(mesh, local, colors, suffix, max_dim, &std::collections::HashSet::new())
}
/// stream86: CPU half of `world_textures` (runs on a stream86 worker): keys ending in `suffix` ("" = every key, + the water78
/// material maps, like `world_textures`), minus `skip` (keys already resident on the GPU), bitmaps capped at `max_dim` px.
pub(crate) fn texture_data86(mesh: &sr_render::MeshData, local: &str, colors: &HashMap<String, crate::sr2_chunk::DiffuseColor>, suffix: &str, max_dim: usize, skip: &std::collections::HashSet<String>) -> Vec<TextureData> {
    let mut out = Vec::new();
    let Some(i) = install() else { return out };
    let mut groups = HashMap::<String, Vec<(String, String, String)>>::new();
    let mut names = mesh.texture_names();
    if suffix.is_empty() { names.extend(crate::sr2_water78::texture_names(mesh)); names.sort(); names.dedup(); } // stream86: as world_textures
    for k in names {
        if skip.contains(&k) { continue; } // stream86
        let Some(base) = k.strip_suffix(suffix) else { continue };
        let name = colors.get(base).map_or(base, |c| c.source.as_str()).trim_start_matches("sr2:").to_owned();
        if let Some(stems) = i.by_name.get(&name) {
            let stem = stems.iter().find(|s| s.as_str() == local).or_else(|| stems.first());
            if let Some(stem) = stem { groups.entry(stem.clone()).or_default().push((name, k.clone(), base.to_owned())); }
        }
    }
    for (stem, names) in groups {
        let Some(entry) = i.pegs.find(&format!("{stem}.peg_pc")) else { continue };
        let Ok(header) = Sr2Vpp::read_from(&i.pegs_data, entry) else { continue };
        let Ok(peg) = sr2_peg::parse(&header) else { continue };
        let file = format!("{stem}.g_peg_pc");
        let Some(Ok(data)) = i.textures.iter().chain(others()).find_map(|a| a.find(&file).map(|e| a.read(e))) else { continue };
        for (name, k, base) in names {
            let Some(e) = peg.entries.iter().find(|e| e.name.eq_ignore_ascii_case(&name)) else { continue };
            let mut mip = 0;
            while mip + 1 < e.mips as usize && (e.width.max(e.height) as usize >> mip) > max_dim { mip += 1; }
            if let Ok(mut im) = sr2_peg::decode(&data, e, 0, mip) {
                if let Some(c) = colors.get(&base) { c.apply(&mut im.rgba); }
                out.push(TextureData::from_rgba_auto(&k, im.width as u32, im.height as u32, im.rgba));
            }
        }
    }
    out
}

/// Raw member of meshes.vpp_pc (e.g. `car_4dr_taxi01.car_pc`), read on demand.
pub fn mesh_file(name: &str) -> Option<Vec<u8>> {
    let i = install()?;
    let m = i.meshes.as_ref()?;
    m.read(m.find(name)?).ok()
}

/// Parsed peg header + g_peg bytes of one stem, cached (Arc) so a car's textures read its pack once.
fn peg(stem: &str) -> Option<Arc<(sr2_peg::Sr2Peg, Vec<u8>)>> {
    static C: OnceLock<Mutex<HashMap<String, Option<Arc<(sr2_peg::Sr2Peg, Vec<u8>)>>>>> = OnceLock::new();
    let c = C.get_or_init(Default::default);
    let stem = stem.to_ascii_lowercase();
    if let Some(v) = c.lock().unwrap().get(&stem) {
        return v.clone();
    }
    let load = || -> Option<Arc<(sr2_peg::Sr2Peg, Vec<u8>)>> {
        let i = install()?;
        let h = Sr2Vpp::read_from(&i.pegs_data, i.pegs.find(&format!("{stem}.peg_pc"))?).ok()?;
        let p = sr2_peg::parse(&h).ok()?;
        let gname = format!("{stem}.g_peg_pc");
        // textures.vpp_pc first (cars, characters), then every other *.vpp_pc of the install
        let g = match i.textures.as_ref().and_then(|t| t.find(&gname).map(|e| t.read(e))) {
            Some(r) => r.ok()?,
            None => {
                let v = others().iter().find_map(|v| v.find(&gname).map(|e| v.read(e)))?;
                v.ok()?
            }
        };
        Some(Arc::new((p, g)))
    };
    let v = load();
    if v.is_none() {
        log::warn!("sr2tex42: peg {stem} not loadable");
    }
    c.lock().unwrap().insert(stem, v.clone());
    v
}

/// Decoded SR2 bitmap as an uploadable texture named `key(name)`; `prefer` = peg stems to try
/// first (e.g. the car / cmesh name), then the global index. Decoded once, cached.
pub fn texture(name: &str, prefer: &[&str]) -> Option<Arc<TextureData>> {
    static C: OnceLock<Mutex<HashMap<String, Option<Arc<TextureData>>>>> = OnceLock::new();
    let c = C.get_or_init(Default::default);
    let lname = name.trim_start_matches("sr2:").to_ascii_lowercase();
    if let Some(v) = c.lock().unwrap().get(&lname) {
        return v.clone();
    }
    // sr2look58: "<name>#dos58" = retail sr2-hair2/3 PS reads every hair diffuse as D,O,S (not only *_DOS names)
    let full = lname.clone();
    let dos58 = lname.ends_with("#dos58");
    let lname = lname.trim_end_matches("#dos58").to_string();
    let mut stems: Vec<String> = prefer.iter().map(|s| s.to_ascii_lowercase()).collect();
    if let Some(i) = install() {
        if let Some(v) = i.by_name.get(&lname) {
            stems.extend(v.iter().cloned());
        }
    }
    let mut out = None;
    for s in &stems {
        let Some(p) = peg(s) else { continue };
        let Some(e) = p.0.entries.iter().find(|e| e.name.eq_ignore_ascii_case(&lname)) else { continue };
        match sr2_peg::decode(&p.1, e, 0, 0) {
            Ok(mut im) => {
                if lname.ends_with("_dos.tga") || dos58 {
                    // sr2tex42: D,O,S packed hair -> (D, S, O) so blue = coverage like SR1 *_DSA (PackedHair). GUESSED order
                    for px in im.rgba.chunks_exact_mut(4) {
                        px.swap(1, 2);
                    }
                }
                // .tgn -> linear Rg8 normal map; colour -> RGBA8 + mips, or the stored DXT mips
                // straight (STILWATER_SR2BC42=1, renderer reported BC support)
                out = Some(Arc::new((if lname.ends_with("_dos.tga") || dos58 { None } else { bc_passthrough(&p.1, e, &lname, &im.rgba) }).unwrap_or_else(|| TextureData::from_rgba_auto(&key(&full), im.width as u32, im.height as u32, im.rgba))));
                break;
            }
            Err(er) => log::warn!("sr2tex42: {lname} in {s}: {er}"),
        }
    }
    if let Some(t) = &out {
        // sr2tex43: texture memory census (CPU copy = what goes to the GPU; mips included)
        use std::sync::atomic::Ordering::Relaxed;
        let b: usize = t.levels.iter().map(|l| l.len()).sum();
        let n = TEX_N.fetch_add(1, Relaxed) + 1;
        let tot = TEX_BYTES.fetch_add(b as u64, Relaxed) + b as u64;
        if !matches!(t.format, sr_render::TexFormat::Bc1 | sr_render::TexFormat::Bc2 | sr_render::TexFormat::Bc3) {
            TEX_RAW.fetch_add(1, Relaxed);
        }
        if n % 50 == 0 {
            log::info!("sr2tex43 TEXMEM {n} textures {:.1} MB (uncompressed {}) bc_on {}", tot as f64 / 1048576.0, TEX_RAW.load(Relaxed), BC_OK.load(Relaxed));
        }
    }
    c.lock().unwrap().insert(full, out.clone());
    out
}

// sr2tex43: decoded SR2 texture count / bytes (all mips) / count not BC
static TEX_N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static TEX_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static TEX_RAW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// sr2tex43: (textures decoded, bytes incl. mips, textures not BC-compressed).
pub fn tex_mem() -> (u64, u64, u64) {
    use std::sync::atomic::Ordering::Relaxed;
    (TEX_N.load(Relaxed), TEX_BYTES.load(Relaxed), TEX_RAW.load(Relaxed))
}

// sr2tex42: assume BC works (every D3D12/Vulkan desktop GPU) until a renderer says otherwise; only used with STILWATER_SR2BC42=1
static BC_OK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// sr2tex42: PC peg DXT data is linear: hand the stored mips to the GPU as BC1/2/3 (4-8x less
/// memory than RGBA8). Opt-in STILWATER_SR2BC42=1; note_renderer() turns it off if BC is unsupported.
fn bc_passthrough(g: &[u8], e: &sr2_peg::Sr2PegEntry, lname: &str, rgba0: &[u8]) -> Option<TextureData> {
    static ON: OnceLock<bool> = OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_SR2BC42").map_or(true, |v| v.trim() != "0")) // sr2tex46: DEFAULT ON (STILWATER_SR2BC42=0 = RGBA8 decode)
         || !BC_OK.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    if lname.ends_with(".tgn") || e.width % 4 != 0 || e.height % 4 != 0 {
        return None;
    }
    let (format, k) = match e.kind()? {
        sr2_peg::Sr2PegFormat::Dxt1 => (sr_render::TexFormat::Bc1, sr2_peg::Sr2PegFormat::Dxt1),
        sr2_peg::Sr2PegFormat::Dxt3 => (sr_render::TexFormat::Bc2, sr2_peg::Sr2PegFormat::Dxt3),
        sr2_peg::Sr2PegFormat::Dxt5 => (sr_render::TexFormat::Bc3, sr2_peg::Sr2PegFormat::Dxt5),
        _ => return None,
    };
    let fo = *e.frame_offsets.first()? as usize;
    let mut levels = Vec::new();
    for l in 0..(e.mips.max(1) as usize).min(14) {
        let (lo, w, h) = e.level(l)?;
        let n = k.level_size(w, h);
        levels.push(g.get(fo + lo..fo + lo + n)?.to_vec());
    }
    let alpha = if k == sr2_peg::Sr2PegFormat::Dxt1 && !rgba0.chunks_exact(4).any(|p| p[3] < 128) {
        sr_render::AlphaMode::Opaque
    } else {
        sr_render::texture::classify_alpha(rgba0)
    };
    let border_clear = sr_render::texture::border_clear(e.width as usize, e.height as usize, rgba0);
    Some(TextureData { name: key(lname), width: e.width as u32, height: e.height as u32, format, levels, alpha, border_clear })
}

/// Decoded RGBA level 0 (w, h, rgba) - for code that wants raw pixels (sr2_cars Rgba).
pub fn rgba(name: &str, prefer: &[&str]) -> Option<(u32, u32, Vec<u8>)> {
    let lname = name.trim_start_matches("sr2:").to_ascii_lowercase();
    let mut stems: Vec<String> = prefer.iter().map(|s| s.to_ascii_lowercase()).collect();
    stems.extend(install()?.by_name.get(&lname).cloned().unwrap_or_default());
    for s in &stems {
        let Some(p) = peg(s) else { continue };
        let Some(e) = p.0.entries.iter().find(|e| e.name.eq_ignore_ascii_case(&lname)) else { continue };
        if let Ok(im) = sr2_peg::decode(&p.1, e, 0, 0) {
            return Some((im.width as u32, im.height as u32, im.rgba));
        }
    }
    None
}

/// Tell sr2_assets what the renderer supports (BC upload). Cheap; call once at startup or let
/// ensure_gpu* do it.
pub fn note_renderer(renderer: &Renderer) {
    BC_OK.store(renderer.bc_supported, std::sync::atomic::Ordering::Relaxed);
}

thread_local! {
    /// GPU textures we keep alive (the renderer cache holds only Weak refs).
    static GPU: RefCell<HashMap<String, Arc<GpuTexture>>> = RefCell::new(HashMap::new());
}

/// Upload (once) and keep alive the GPU texture for an SR2 bitmap. Call on the render thread at
/// load time, not per frame (it is a cheap map hit after the first call anyway).
pub fn ensure_gpu(renderer: &mut Renderer, name: &str, prefer: &[&str]) -> Option<Arc<GpuTexture>> {
    note_renderer(renderer);
    let k = key(name.trim_start_matches("sr2:"));
    if let Some(t) = GPU.with(|g| g.borrow().get(&k).cloned()) {
        return Some(t);
    }
    let td = texture(name, prefer)?;
    let t = renderer.upload_texture(&td);
    GPU.with(|g| g.borrow_mut().insert(k, t.clone()));
    Some(t)
}

/// Upload already-decoded textures (from a loader thread) and keep them alive.
pub fn ensure_gpu_data(renderer: &mut Renderer, data: &[Arc<TextureData>]) {
    note_renderer(renderer);
    for td in data {
        if GPU.with(|g| g.borrow().contains_key(&td.name)) {
            continue;
        }
        let t = renderer.upload_texture(td);
        GPU.with(|g| g.borrow_mut().insert(td.name.clone(), t));
    }
}

/// sr2exit56: release the kept-alive SR2 GPU textures (call on the main thread after the renderer is
/// dropped). Otherwise they keep the wgpu device alive until the main thread's TLS destructors run
/// inside ExitProcess. Returns how many were cached.
pub fn drop_gpu56() -> usize {
    GPU.try_with(|g| { let m = std::mem::take(&mut *g.borrow_mut()); m.len() }).unwrap_or(0)
}

/// What one SR2 material draws with. Texture fields are renderer keys (`key(name)`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sr2Draw {
    pub shader_name: &'static str,
    /// sr2tex43: bb-cloth PAT_* / *_P pattern mask key (slot 0) -> shader layers the 3 colours.
    pub pattern: Option<String>,
    /// sr2tex43: sRGB (NOT linear; the skinned path decodes) colours for the variables
    /// Diffuse_Color_R / _G / _B (= mask channel R/G/B by name). Default = material consts_b[0..3],[4..7],[8..11].
    pub pat_colors: [[f32; 3]; 3],
    /// sr2tex43: mask UV scale (GUESSED 1 = mesh uv0).
    pub pat_scale: f32,
    pub diffuse: Option<String>,
    pub normal: Option<String>,
    pub spec: Option<String>,
    pub dirt: Option<String>,
    pub dirt_pattern: Option<String>,
    /// body paint: multiply by the instance paint colour
    pub paint: bool,
    pub glass: bool,
    /// shadow volume / invisible helper: do not draw
    pub skip: bool,
    /// hair cards (sr2-hair*): alpha tested
    pub hair: bool,
    /// sr2tex42: channel-packed hair (`*_DOS`, swizzled on decode so blue = coverage) -> EntityShade::PackedHair
    pub packed_hair: bool,
    /// sr2tex42: RGB multiplier from the material colour constants (cloth primary /
    /// secondary colour, hair colour, iris colour); [1;3] = none. GUESSED slot->colour rule, see draw_for.
    /// sr2tex43: cars (static meshes) = LINEAR; characters (skinned, sr-render look23 decodes) = sRGB.
    pub tint: [f32; 3],
    /// sr-render car kind: 0 none, 1 paint, 2 chrome/spec, 3 trim
    pub car_kind: f32,
    /// first 4 floats of the material's second constant range: GUESSED base colour (paint default
    /// colour on carpaint, grey level on simple shaders); NOT applied by entity_draw.
    pub colour: [f32; 4],
    /// sr2tex44: bb-cloth2 Detail_Map (slot 3, DT_*; None = missing-grey), strength = consts_b[15] (PS c27.w),
    /// tiling = consts_a[8..10] (VS c26.xy) on TEXCOORD0. Pattern mask tiling (u, v) = consts_a[2..4] (VS c24.zw)
    /// on TEXCOORD1. Register order VERIFIED by token listing; array->register upload GUESSED (values fit: DT_ 0.2-0.6 /
    /// stripes tie 6,6 / missing-grey 1.0).
    pub detail: Option<String>,
    pub detail_k: f32,
    pub detail_tile: [f32; 2],
    pub pat_tile: [f32; 2],
    /// sr2tex44: sr2-skin1 Pigment_Map (slot 1, *_Pgm) and k = consts_b[4] (PS c25.x).
    pub pigment: Option<String>,
    pub pigment_k: f32,
    /// chmat86e: retail bb-cloth2 with a FILLER Decal_Map_1 (missing-black = 0, missing-white = 1): the mask value; the
    /// draw colour P = lerp(lerp(lerp(1, C24, m.b), C25, m.g), C26, m.r) is computed after the outfit scheme (chmat86_mask_tint).
    pub mask86: Option<[f32; 3]>,
    /// chmat86e: Decal_Map_2 (slot 1) / Decal_Map_3 (slot 2) keys (None = filler) and their constants
    /// [C29 rgb + c29.w * c27.z, C28 rgb + c27.y, (c25 tiling d2 u, v, d3 u, v)] (sr-render EntityDraw::chmat86).
    pub decal2: Option<String>,
    pub decal3: Option<String>,
    pub chmat86: [[f32; 4]; 3],
    /// sr2tex45: SR1 look26 car material constants (volition hash, value) translated from the SR2 PS constants
    /// (sr2-carpaint1 c24..c29, decoded from the retail fxo bytecode) -> sr_vehicle Material.constants. // sr2tex45
    pub car_consts: Vec<(u32, [f32; 4])>,
    /// render55: bb-makeup1 (retail PS bytecode VERIFIED, _engine_scratch/s55/render55/makeup1_mc.txt): colour =
    /// lerp(c24 primary, c25 secondary, mask.r), alpha = mask.g * c28.x; mask = Decal_Map_1 (slot 0, `diffuse`).
    /// tint = c24 (sRGB), makeup2 = c25 (sRGB), makeup_k = c28.x. // render55
    pub makeup: bool,
    pub makeup2: [f32; 3],
    pub makeup_k: f32,
    /// render55: bb-tattoo1 (retail PS: multiply 1 - c25.x (1 - mask)(1 - c24)) drawn through the makeup decal path.
    pub tattoo: bool,
    /// render55: sr2-hair2/3 primary gradient (retail PS bytecode, HAIR55): colour = smoothstep ramp of the hair map's
    /// D channel through A (0), B (c24.y), C (c24.z), D (1); hair_grad = A..D (sRGB, c25..c28), hair_th = (c24.y, c24.z).
    pub hair55: bool,
    pub hair_grad: [[f32; 3]; 4],
    pub hair_th: [f32; 2],
    /// sr2light60: retail spec/normal constants -> EntityDraw::light60 / light60c (0 = off). // sr2light60
    pub light60: [f32; 4],
    pub light60c: [f32; 4],
}

/// sr2tex45: STILWATER_SR2TEX45=0 = sr2tex44 car materials (every carpaint part takes the traffic paint,
/// no reflection constants, lens/simple parts untinted).
pub fn tex45_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2TEX45").map_or(true, |v| v.trim() != "0"))
}

/// sr2tex47: internal material-constant ids (not volition hashes) for SR2 bb-glass3 car glass, read by
/// drive::car_layers: COLOUR = c24 (gamma rgb), PARAMS = (reflection face-on c25.z, grazing c25.w, base opacity c25.x, 1).
pub const SR2_GLASS47_COLOUR: u32 = 0x5232_4701; // sr2tex47
pub const SR2_GLASS47_PARAMS: u32 = 0x5232_4702; // sr2tex47
/// car73 PAINT73: internal id (not a volition hash) of the raw sr2-carpaint1 reflection/spec constants, read by drive::car_layers.
pub const SR2_PAINT73: u32 = 0x5232_7301; // car73
/// car73 PAINT73: SR2 car paint as the retail sr2-carpaint1_s PS (bytecode _engine_scratch/s45/sr2/sr2tex45/carpaint1_s_ps.txt):
/// colour = albedo * (light + ambient) + Reflection_Map * lerp(c27.x, c26.w, (1 - N.V)^2.8) - the reflection is ADDED at full
/// strength (1.2 face-on on police01), not mixed in at <= 0.45 like the SR1 look26 path (flat black police car, user72 shot 2).
/// STILWATER_PAINT73=0 = old look26 mapping.
pub fn paint73_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PAINT73").map_or(true, |v| v.trim() != "0") /* coord74 ON */) // car73: OPT-IN until verified in game
}

/// sr2tex47: OPT-IN STILWATER_SR2TEX47_GLASS=1 = SR2 car glass from the retail bb-glass3 constants (look not yet
/// judged by qa: reflection level GUESSED); default = old generic dark glass.
pub fn tex47_glass() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    // car73 GLASS73: OPT-IN STILWATER_GLASS73=1 (not yet seen in game, wrap-up) (retail bb-glass3 = base opacity 0 -> see-through tinted windows; the old generic glass was alpha
    // 0.55-0.95 near-black = crews 'invisible'); STILWATER_GLASS73=0 = old opt-in (STILWATER_SR2TEX47_GLASS=1). // car73
    *ON.get_or_init(|| std::env::var("STILWATER_SR2TEX47_GLASS").is_ok_and(|v| v.trim() == "1") || std::env::var("STILWATER_GLASS73").map_or(true, |v| v.trim() != "0") /* coord74 ON */) // car73: OPT-IN until verified in game
}

/// sr2tex45: sr2-carpaint1 PS constants (consts_b = c24..c29, VERIFIED by bytecode tools/dis.py):
/// c24 base paint colour, c25 flip colour, c26 = (flip scale, flip amount, DIRT amount, reflection grazing),
/// c27 = (reflection face-on, ambient tweak, spec power N.H, spec strength), c28 spec colour, c29.x flecks.
/// Mapped to the SR1 look26 hashes drive.rs reads (mapping of the strengths GUESSED, see EVIDENCE sr2tex45.md).
fn carpaint45_consts(cb: &[f32]) -> Vec<(u32, [f32; 4])> {
    if cb.len() < 16 || !tex45_on() { return Vec::new(); }
    let g = |i: usize| cb.get(i).copied().filter(|v| v.is_finite()).unwrap_or(0.0);
    let refl = (0.5 * (g(12) + g(11))).clamp(0.0, 1.0); // mean of face-on c27.x / grazing c26.w
    let spec_a = (g(15) + 0.5 * g(20)).clamp(0.0, 2.0); // c27.w + half the flecks strength c29.x
    let spec_p = (g(14) / 16.0).max(0.0); // Blinn N.H power -> drive's reflect.L power x4 (Phong ~ Blinn/4)
    vec![
        (0x3e34_4564, [g(0), g(1), g(2), 1.0]), // Base_Paint_Color (gamma, as SR1)
        (0x70a9_3eef, [refl; 4]),               // Reflection_Map_Opacity
        (0xe4d8_120b, [0.0; 4]),                // Fresnel_Falloff_Brightness: SR2 flip amount c26.y = 0 in retail cars
        (0x04b1_6387, [1.0; 4]),                // Fresnel_Falloff_Contrast
        (0x73a6_2825, [spec_a; 4]),             // Specular_Alpha
        (0x08cc_10ef, [spec_p; 4]),             // Specular_Power
        (0xa407_b0ff, [g(10).clamp(0.0, 1.0); 4]), // Dirt_Reveal_Brightness = c26.z (0 in every car file)
        (0xad23_8987, [0.0; 4]),                // Dirt_Reveal_Contrast
        (SR2_PAINT73, [g(12), g(11), g(14), g(15)]), // car73 PAINT73: retail (refl face-on c27.x, grazing c26.w, spec power c27.z, spec strength c27.w)
    ]
}

fn vcrc(s: &str) -> u32 {
    s.bytes().fold(0u32, |mut h, b| {
        h ^= b.to_ascii_lowercase() as u32;
        for _ in 0..8 {
            h = if h & 1 != 0 { (h >> 1) ^ 0xEDB8_8320 } else { h >> 1 };
        }
        h
    })
}

/// fxo names seen on retail car_pc / cmesh_pc (sr2tex42 retail test), suffixes _s/_ms/_mc added.
const FAMILIES: &[&str] = &[
    "sr2-carpaint1", "bb-carpaint1", "sr2-carsimple1", "sr2-cardiffuse1", "bb-lightcover1", "bb-chrome1", "bb-glass1", "bb-glass2", "bb-glass3",
    "bb-simple1", "bb-simple2", "bb-simple3", "bb-standard", "bb-standard-ns", "bb-cloth1", "bb-cloth2", "bb-parallax1", "bb-flatreflect1",
    "bb-makeup1", "bb-tattoo1", "bb-simpledecal1", "sr2-hair2", "sr2-hair3", "sr2-skin1", "sr2-pixelate", "sr2-bink1", "sr2-simplediffuse1",
    "sr-twotonediffuse", "sr2-twotonediffusedecal", "sr2-distantpedestrian1", "stencilshadow_cpu",
];

/// Shader family name of a shader handle (volition crc of the fxo name), "" if unknown.
pub fn family(shader: u32) -> &'static str {
    static M: OnceLock<HashMap<u32, &'static str>> = OnceLock::new();
    M.get_or_init(|| {
        let mut m = HashMap::new();
        for f in FAMILIES {
            m.insert(vcrc(f), *f);
            for s in ["_s", "_ms", "_mc"] {
                m.insert(vcrc(&format!("{f}{s}")), *f);
            }
        }
        m
    })
    .get(&shader)
    .copied()
    .unwrap_or("")
}

fn slot_name<'a>(m: &Sr2Material, names: &'a [String], i: usize) -> Option<&'a str> {
    match m.slots.get(i)? {
        Some(Sr2TexSlot::Index(t)) => names.get(*t as usize).map(String::as_str),
        _ => None,
    }
}

fn is_filler(n: &str) -> bool {
    let l = n.to_ascii_lowercase();
    l.starts_with("missing") || l.starts_with("dcl_blank") || l == "misc-white.tga" || l.starts_with("flat-normalmap")
}

/// Generic pick (GUESSED, by names): diffuse = a `*_d.tga` if any, else the first colour slot that
/// is not filler / shared detail (shd_, pat_, dt_); normal = first non-flat `.tgn`.
fn pick(m: &Sr2Material, names: &[String]) -> (Option<String>, Option<String>) {
    let all: Vec<&str> = (0..m.slots.len()).filter_map(|i| slot_name(m, names, i)).collect();
    let colour = |n: &str| {
        let l = n.to_ascii_lowercase();
        !l.ends_with(".tgn") && !is_filler(n) && !l.starts_with("shd_") && !l.starts_with("pat_") && !l.starts_with("dt_") && !l.ends_with("_pat.tga") && !l.ends_with("_p.tga")
    };
    let d = all.iter().find(|n| colour(n) && n.to_ascii_lowercase().contains("_d.")).or_else(|| all.iter().find(|n| colour(n))).map(|n| key(n));
    let nm = all.iter().find(|n| n.to_ascii_lowercase().ends_with(".tgn") && !is_filler(n)).map(|n| key(n));
    (d, nm)
}

/// Map one SR2 material to what we draw. `names` = the file's texture-name list.
pub fn draw_for(m: &Sr2Material, names: &[String]) -> Sr2Draw {
    let fam = family(m.shader);
    let s = |i: usize| slot_name(m, names, i).filter(|n| !is_filler(n)).map(key);
    let mut d = Sr2Draw { shader_name: fam, colour: [1.0; 4], tint: [1.0; 3], ..Default::default() };
    let lin = |c: &[f32]| -> [f32; 3] { [c[0].max(0.0).powf(2.2), c[1].max(0.0).powf(2.2), c[2].max(0.0).powf(2.2)] };
    let cb = &m.consts_b;
    if m.consts_b.len() >= 4 {
        d.colour.copy_from_slice(&m.consts_b[..4]);
    }
    match fam {
        "stencilshadow_cpu" | "sr2-pixelate" | "sr2-bink1" => d.skip = true,
        // car_4dr_std01: [dcl_blank, dcl_blank, shd_dirt01, <car>_Drt, ENGINE, shd_damagenormal, carpaint-flecks] VERIFIED names
        "sr2-carpaint1" => {
            d.paint = true;
            d.car_kind = 1.0;
            d.diffuse = s(0); // decal (usually dcl_blank -> None)
            d.dirt_pattern = s(2);
            d.dirt = s(3);
            d.car_consts = carpaint45_consts(cb); // sr2tex45
        }
        // car_4dr_luxury04: [misc-white, missing-alpha, missing-alpha, shd_dirt01, shd_noise01, ENGINE, flat-normal, damagenormal]
        "bb-carpaint1" => {
            d.paint = true;
            d.car_kind = 1.0;
            d.dirt_pattern = s(3);
            d.normal = s(6);
        }
        // [ENGINE, shd_dirt01, shd_noise01] / glass1 [decal, decal, ENGINE] / glass2 [.., .., refl, dirt, diffuse]
        "bb-glass1" | "bb-glass2" | "bb-glass3" => {
            d.glass = true;
            d.diffuse = if fam == "bb-glass2" { s(4) } else { None };
            // sr2tex47: bb-glass3 PS consts (fxo bytecode, tools/dis.py VERIFIED): c24 glass colour, c25 = (base opacity,
            // ambient tweak, reflection face-on, reflection grazing), c26 = (dirt contrast, dirt amount = 0 in retail cars)
            if fam == "bb-glass3" && tex47_glass() && cb.len() >= 8 {
                let g = |i: usize| cb.get(i).copied().filter(|v| v.is_finite()).unwrap_or(0.0);
                d.car_consts = vec![
                    (SR2_GLASS47_COLOUR, [g(0), g(1), g(2), 1.0]),
                    (SR2_GLASS47_PARAMS, [g(6).clamp(0.0, 2.0), g(7).clamp(0.0, 2.0), g(4).clamp(0.0, 1.0), 1.0]),
                ];
            }
        }
        // [tex, tex, ENGINE]
        "bb-chrome1" => {
            d.car_kind = 2.0;
            d.diffuse = s(0);
        }
        // [<car>.tga, cracks, ENGINE]
        // sr2tex42: sr2-cardiffuse1 has NO material sampler (Codex charshaders42, fxo CTAB VERIFIED):
        // colour from the material constants (consts_b[0..3] GUESSED, e.g. taxi black trim).
        "sr2-cardiffuse1" => {
            d.car_kind = 3.0;
            if cb.len() >= 3 {
                d.tint = lin(&cb[0..3]);
            }
        }
        "bb-lightcover1" | "sr2-carsimple1" => {
            d.car_kind = 3.0;
            d.diffuse = s(0);
            // sr2tex45: both PS multiply Diffuse_Map by c24 (bytecode VERIFIED: 'mul r0, r0, c24'): red/amber/clear
            // lenses, tinted interior/trim of the shared car atlas. Linear (cars).
            if tex45_on() && cb.len() >= 3 {
                d.tint = lin(&cb[0..3]);
            }
        }
        // [diffuse, normal, diffuse] / [diffuse, normal] / [diffuse]
        "bb-simple1" | "bb-simple2" | "bb-simple3" => {
            d.car_kind = 3.0;
            d.diffuse = s(0);
            d.normal = s(1).filter(|n| n.ends_with(".tgn"));
        }
        // sr2tex42 (retail npc_business_male, 74 mats): [pattern PAT_*/ *_P, missing-black, missing-alpha,
        // detail DT_*, GREYSCALE diffuse *_D (mean saturation ~1), normal, skin] ; consts_b[0..4] =
        // primary colour, [4..8] = secondary colour (VERIFIED as colours: navy suit, red PAT_redMain..).
        // Tint rule GUESSED: PAT_secondOnly -> secondary, else primary (pattern mask not applied yet).
        // chmat86e: retail bb-cloth1 PS (s86/chmat86e/dis/cloth1_ms.txt, VERIFIED sampler order): s0 Diffuse, s1 Decal_Map_1,
        // s2 Decal_Map_2, s3 Detail_Map_4, s4 Normal, s5 Specular; colour = lerp(lerp(D * C24, d1.rgb, d1.a c25.y), d2.rgb, d2.a c25.z),
        // detail overlay c25.w. Was read like bb-cloth2 (diffuse = slot 4 = the NORMAL map -> pale blue-white cloth).
        // Drawn: diffuse x C24 (sRGB) + normal; decals / detail of cloth1 not drawn yet (VS UV routing not traced).
        "bb-cloth1" if chmat86_on() => {
            d.diffuse = s(0);
            d.normal = slot_name(m, names, 4).filter(|n| n.to_ascii_lowercase().ends_with(".tgn") && !is_filler(n)).map(key);
            if cb.len() >= 3 {
                d.tint = [cb[0].max(0.0), cb[1].max(0.0), cb[2].max(0.0)];
            }
            d.hair = d.diffuse.is_some();
            chmat86_log(fam, m, names, &d);
        }
        "bb-cloth2" | "bb-cloth1" => {
            let n4 = slot_name(m, names, 4);
            d.diffuse = n4.filter(|n| !is_filler(n)).map(key);
            d.normal = slot_name(m, names, 5).filter(|n| n.to_ascii_lowercase().ends_with(".tgn") && !is_filler(n)).map(key);
            let second = slot_name(m, names, 0).is_some_and(|n| n.to_ascii_lowercase().contains("secondonly"));
            if cb.len() >= 8 {
                // sr2tex43: characters are skinned -> sr-render decodes sRGB tints itself (look23): pass sRGB
                let raw = |c: &[f32]| [c[0].max(0.0), c[1].max(0.0), c[2].max(0.0)];
                d.tint = if second { raw(&cb[4..7]) } else { raw(&cb[0..3]) };
            }
            // alpha-tested cut-outs (belts, ties, glasses frames)
            d.hair = d.diffuse.is_some();
            // sr2tex43: pattern mask + per-channel colours (census tex16_4550: PAT_primaryOnly/secondOnly/tertiaryOnly
            // = one channel each, real patterns = base channel 1 everywhere + 2 partial overlays)
            if let Some(pn) = slot_name(m, names, 0).filter(|n| { let l = n.to_ascii_lowercase(); !is_filler(n) && (l.starts_with("pat_") || l.ends_with("_p.tga") || crate::sr2_wear::p_digit_mask(&l) || (chmat86_on() && p_digit86(&l)) || (crate::sr2look58::on() && l.ends_with("_pat.tga"))) }) { // sr2look58: + *_Pat.tga (cmBod_humanEyes_Pat: iris/sclera mask, was tinting the whole eye) // wear52: + *_P1/_P2 masks (WEAR50=1)
                d.pattern = Some(key(pn));
                // consts_a[2..4] = 1,1 on plain masks, 6,6 on npc_doctor's PAT_stripes11 tie -> pattern UV tiling (GUESSED, u only)
                d.pat_scale = m.consts_a.get(2).copied().filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0);
                // sr2tex44: VS c24.zw = mask tiling (u, v), c26.xy = detail tiling; PS c27.w = detail strength
                let fa = |i: usize| m.consts_a.get(i).copied().filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0);
                d.pat_tile = [fa(2), fa(3)];
                d.detail_tile = [fa(8), fa(9)];
                d.detail = slot_name(m, names, 3).filter(|n| !is_filler(n)).map(key);
                d.detail_k = cb.get(15).copied().filter(|v| v.is_finite()).unwrap_or(0.0).clamp(0.0, 2.0);
                for k in 0..3 {
                    if cb.len() >= 4 * k + 3 {
                        d.pat_colors[k] = [cb[4 * k], cb[4 * k + 1], cb[4 * k + 2]];
                    } else {
                        d.pat_colors[k] = d.pat_colors[0];
                    }
                }
            }
            if chmat86_on() && fam == "bb-cloth2" {
                chmat86_cloth2(&mut d, m, names);
            }
        }
        // [cmHai_gradient_P, *_DOS (diffuse/opacity/spec packed), normal, skin]; consts_b[4..8] = hair colour
        "sr2-hair2" | "sr2-hair3" => {
            d.diffuse = slot_name(m, names, 1).filter(|n| !is_filler(n)).map(key);
            d.normal = slot_name(m, names, 2).filter(|n| n.to_ascii_lowercase().ends_with(".tgn") && !is_filler(n)).map(key);
            d.hair = true;
            d.packed_hair = d.diffuse.as_ref().is_some_and(|k| k.ends_with("_dos.tga"));
            // sr2look58: Carlos eyebrow/hair (cmEyB_mCarlos.tga, cmHai_mCarlos_D.tga) are not named *_DOS but the retail
            // hair2 PS always reads D,O,S -> swizzle + PackedHair (was: opaque cards = "unibrow" / dark forehead band)
            if crate::sr2look58::on() && !d.packed_hair && let Some(k) = d.diffuse.as_mut() { k.push_str("#dos58"); d.packed_hair = true; }
            if cb.len() >= 8 {
                d.tint = [cb[4].max(0.0), cb[5].max(0.0), cb[6].max(0.0)]; // sr2tex43: sRGB (skinned path decodes)
            }
            if hair55_on() && cb.len() >= 20 {
                // render55: retail gradient ramp (sr2-hair2_ms PS #1): c24.y/z thresholds, c25..c28 = A..D
                let c = |i: usize| [cb[i].clamp(0.0, 1.0), cb[i + 1].clamp(0.0, 1.0), cb[i + 2].clamp(0.0, 1.0)];
                d.hair55 = true;
                d.hair_grad = [c(4), c(8), c(12), c(16)];
                let (y, z) = (cb[1].clamp(0.01, 0.98), cb[2].clamp(0.02, 0.99));
                d.hair_th = [y.min(z - 0.01), z];
            }
        }
        // render55: [Decal_Map_1 mask (R = primary->secondary, G = opacity, B unused = 1), normal, skin]
        // consts_b = PS c24 primary, c25 secondary, c26, c27, c28.x opacity scale (makeup1_mc.txt)
        "bb-makeup1" if skin55_on() => {
            d.diffuse = s(0);
            d.makeup = d.diffuse.is_some();
            d.skip = !d.makeup;
            let raw = |c: &[f32]| [c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)];
            if cb.len() >= 8 {
                d.tint = raw(&cb[0..3]);
                d.makeup2 = raw(&cb[4..7]);
            }
            d.makeup_k = cb.get(16).copied().filter(|v| v.is_finite()).unwrap_or(1.0).clamp(0.0, 1.0);
        }
        // render55: bb-tattoo1 [Decal_Map_1 ink mask (white = no ink), body diffuse (unused by the PS)];
        // consts_b = c24 ink colour (sRGB, mostly black), [4] = c25.x opacity (0.75). tattoo1_mc.txt VERIFIED.
        "bb-tattoo1" if skin55_on() && tattoo55_on() => {
            d.diffuse = s(0);
            d.makeup = d.diffuse.is_some();
            d.tattoo = d.makeup;
            d.skip = !d.makeup;
            let raw = |c: &[f32]| [c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0)];
            if cb.len() >= 3 {
                d.tint = raw(&cb[0..3]);
                d.makeup2 = d.tint;
            }
            d.makeup_k = cb.get(4).copied().filter(|v| v.is_finite()).unwrap_or(0.75).clamp(0.0, 1.0);
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 12 {
                log::info!("render55 tattoo55: {:?} ink {:?} k {:.2}", d.diffuse, d.tint, d.makeup_k);
            }
        }
        // [cmBod_skinbase_Dif, _Pgm, _Spe, _Nor, _Dif]
        "sr2-skin1" => {
            d.diffuse = s(0);
            // sr2tex44: Pigment_Map s1 + k = consts_b[4] (skin PS c25.x; 1.0 on every NPC skin_1)
            d.pigment = s(1);
            d.pigment_k = cb.get(4).copied().filter(|v| v.is_finite()).unwrap_or(1.0).clamp(0.0, 1.0);
            d.normal = slot_name(m, names, 3).filter(|n| n.to_ascii_lowercase().ends_with(".tgn")).map(key);
        }
        _ => {
            let (df, nm) = pick(m, names);
            d.diffuse = df;
            d.normal = nm;
            d.hair = fam.starts_with("sr2-hair");
        }
    }
    if crate::sr2light60::on() {
        // sr2light60: retail normal strength + spec per family; sr2-skin1 Specular_Map = slot 2 (*_Spe, VERIFIED names)
        (d.light60, d.light60c) = crate::sr2light60::material(fam, cb);
        if fam == "sr2-skin1" && d.spec.is_none() { d.spec = s(2).filter(|n| !n.ends_with(".tgn")); }
    }
    d
}

/// Texture-name list + draws for every material of a `.car_pc` (meshes.vpp_pc member bytes).
pub fn car_draws(car_pc: &[u8]) -> Option<(Vec<String>, Vec<Sr2Draw>)> {
    let c = sr2_material::parse_car_pc_materials(car_pc).ok()?;
    let draws = c.block.materials.iter().map(|m| draw_for(m, &c.textures)).collect();
    Some((c.textures, draws))
}

/// Texture names of a cmesh_pc v33: u16 count @0x0C, names after the runtime pointer slots at
/// 0x40 (align16, then NUL-separated). Order = file order (sr2chr41 VERIFIED layout).
pub fn cmesh_texture_names(d: &[u8]) -> Vec<String> {
    let n = d.get(0x0c..0x0e).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).unwrap_or(0);
    let mut at = (0x40 + n * 4).next_multiple_of(16);
    let mut out = Vec::with_capacity(n);
    while out.len() < n && at < d.len() {
        while at < d.len() && d[at] == 0 {
            at += 1;
        }
        let e = d[at..].iter().position(|&b| b == 0).map_or(d.len(), |p| at + p);
        out.push(String::from_utf8_lossy(&d[at..e]).into_owned());
        at = e;
    }
    out
}

/// Texture-name list + draws for every material of a `.cmesh_pc` (scan; 3028/3028 retail have one block).
pub fn cmesh_draws(cmesh: &[u8]) -> Option<(Vec<String>, Vec<Sr2Draw>)> {
    let names = cmesh_texture_names(cmesh);
    let (_, b) = sr2_material::scan_material_blocks(cmesh, names.len().max(1)).into_iter().next()?;
    let draws = b.materials.iter().map(|m| draw_for(m, &names)).collect();
    Some((names, draws))
}

/// sr2tex43: draws for the shared wheel pieces (externalized_components.vcomp_pc, sr2veh42 reader):
/// (texture names, draws by vcomp material index). Wheel submesh material `m & 0x7fff` indexes it
/// (assemble_with_wheels sets 0x8000). Cached; None without install / material block.
pub fn vcomp_draws() -> Option<&'static (Vec<String>, Vec<Sr2Draw>)> {
    static V: OnceLock<Option<(Vec<String>, Vec<Sr2Draw>)>> = OnceLock::new();
    V.get_or_init(|| {
        let vc = sr_formats::sr2_vcomp::load_sr2_vcomp().ok()?;
        let b = vc.materials.as_ref()?;
        let draws = b.materials.iter().map(|m| draw_for(m, &vc.textures)).collect();
        Some((vc.textures.clone(), draws))
    })
    .as_ref()
}

/// sr2tex43: draw for a wheel submesh material (with or without the 0x8000 vcomp flag).
pub fn vcomp_draw(material: u16) -> Option<&'static Sr2Draw> {
    vcomp_draws()?.1.get((material & 0x7fff) as usize)
}

/// sr2tex42: one call for peds: draws per cmesh material index (= sr2chr42 submesh.material) +
/// owned decoded textures (renderer keys = `Sr2Draw` names) for `CpuBody.textures`.
/// `stem` = cmesh name without extension (its own peg is tried first).
pub fn ped_material_set(cmesh: &[u8], stem: &str) -> Option<(Vec<Sr2Draw>, Vec<TextureData>)> {
    let (_, draws) = cmesh_draws(cmesh)?;
    let tex = textures_for(&draws, &[stem]).iter().map(|t| (**t).clone()).collect();
    Some((draws, tex))
}

/// Decode (once, cached) every texture the draws reference. Loader-thread safe.
pub fn textures_for(draws: &[Sr2Draw], prefer: &[&str]) -> Vec<Arc<TextureData>> {
    let mut seen: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for d in draws {
        for n in [&d.diffuse, &d.normal, &d.spec, &d.dirt, &d.dirt_pattern, &d.pattern, &d.detail, &d.pigment, &d.decal2, &d.decal3].into_iter().flatten() { // chmat86e: + decals
            if seen.contains(&n.as_str()) {
                continue;
            }
            seen.push(n);
            if let Some(t) = texture(n, prefer) {
                out.push(t);
            }
        }
    }
    out
}

/// sr-render draw for a range of an uploaded mesh. None for `skip` materials.
pub fn entity_draw(d: &Sr2Draw, first: u32, count: u32) -> Option<EntityDraw> {
    if d.skip {
        return None;
    }
    Some(EntityDraw {
        first,
        count,
        shade: if d.glass { EntityShade::Glass } else if d.packed_hair { EntityShade::PackedHair } else { EntityShade::Lit },
        tint: d.tint,
        texture: d.diffuse.clone(),
        normal: d.normal.clone(),
        spec: d.spec.clone(),
        dirt: d.dirt.clone(),
        dirt_pattern: d.dirt_pattern.clone(),
        dirt_amount: if d.dirt.is_some() { 0.3 } else { 0.0 }, // GUESSED
        paint: d.paint,
        car: d.car_kind,
        alpha_cutoff: if d.hair { 0.5 } else { 0.0 },
        ..Default::default()
    })
    .map(|mut e| {
        if let Some(p) = &d.pattern
            && pattern_on()
        {
            // sr2tex43: renderer cloth-pattern mode (sr-render entity.rs/wgsl): car = -1, dirt_pattern = mask,
            // tint = colour of decoded channel B, car_refl.rgb = G, car_spec.rgb = R (all sRGB, decoded there).
            let [cr, cg, cb] = d.pat_colors;
            let (b, r) = if pat_swap() { (cr, cb) } else { (cb, cr) };
            e.car = -1.0;
            e.dirt = None;
            e.dirt_amount = 0.0;
            e.dirt_pattern = Some(p.clone());
            e.tint = b;
            e.car_refl = [cg[0], cg[1], cg[2], d.pat_scale];
            e.car_spec = [r[0], r[1], r[2], 0.0];
            if tex44_on() {
                // sr2tex44: retail bb-cloth2 layering (sr-render car = -3): mask on TEXCOORD1 with (u, v) tiling + detail overlay
                e.car = -3.0;
                e.dirt = d.detail.clone();
                e.car_refl[3] = d.pat_tile[0];
                e.car_spec[3] = d.pat_tile[1];
                e.sr2 = [d.detail_k, d.detail_tile[0], d.detail_tile[1], chmat86_on() as u8 as f32]; // chmat86e: w = decal layers on
            }
        } else if let Some(_) = d.mask86.filter(|_| tex44_on() && pattern_on()) {
            // chmat86e: filler-mask bb-cloth2 through the retail cloth path (white mask texture, all 3 colours = P)
            e.car = -3.0;
            e.dirt = d.detail.clone();
            e.dirt_pattern = None;
            e.dirt_amount = 0.0;
            e.tint = d.tint;
            e.car_refl = [d.tint[0], d.tint[1], d.tint[2], d.pat_tile[0]];
            e.car_spec = [d.tint[0], d.tint[1], d.tint[2], d.pat_tile[1]];
            e.sr2 = [d.detail_k, d.detail_tile[0], d.detail_tile[1], 1.0];
        } else if d.hair55 && hair55_on() {
            // render55: hair gradient ramp (sr-render car = -5): tint = A, sr2.rgb = B, car_refl = (C, y), car_spec = (D, z)
            let [ga, gb, gc, gd] = d.hair_grad;
            e.car = -5.0;
            e.tint = ga;
            e.sr2 = [gb[0], gb[1], gb[2], 0.0];
            e.car_refl = [gc[0], gc[1], gc[2], d.hair_th[0]];
            e.car_spec = [gd[0], gd[1], gd[2], d.hair_th[1]];
        } else if d.makeup && skin55_on() {
            // render55: makeup decal (sr-render car = -4): blended like the hair fringe (OpacityHair two-pass,
            // opaque core where alpha >= cut), colour lerp(tint, car_refl.rgb, mask.r), alpha mask.g * sr2[0].
            e.shade = EntityShade::OpacityHair;
            e.car = -4.0;
            e.normal = None;
            e.alpha_cutoff = 0.5;
            e.car_refl = [d.makeup2[0], d.makeup2[1], d.makeup2[2], 0.0];
            e.sr2 = [d.makeup_k, if d.tattoo { if tattoo71_blend() { 2.0 } else { 1.0 } } else { 0.0 }, if d.tattoo { tattoo71_uv1() as u8 as f32 } else { (crate::sr2look58::face66_on()) as u8 as f32 }, 0.0]; // look71: tattoo mask UV set switch // render55: y = tattoo multiply mode; face66: z = mask on uv1
        } else if let Some(pg) = &d.pigment
            && tex44_on()
            && d.shader_name == "sr2-skin1"
        {
            // sr2tex44: skin pigment (sr-render car = -2): S = D * (C + (1 - C) * (1 + k (G - 1))), C = tint
            e.car = -2.0;
            e.dirt = Some(pg.clone());
            e.dirt_amount = 0.0;
            e.sr2 = [d.pigment_k, 0.0, 0.0, 0.0];
        }
        if chmat86_on() && e.car < -2.5 && e.car > -3.5 {
            // chmat86e: Decal_Map_3 -> second (etex2), Decal_Map_2 -> spec (etex_s) + constants (sr-render extra6..8)
            e.second = d.decal3.clone();
            e.spec = d.decal2.clone();
            e.chmat86 = d.chmat86;
        }
        e.light60 = d.light60; // sr2light60 (renderer applies it to skinned draws only)
        e.light60c = d.light60c;
        e
    })
}

/// render55: SR2 NPC skin + makeup like retail (skin Pigment_Color = sr2-skin1 c24 in gamma space, no extra
/// gain / double decode; bb-makeup1 drawn as a blended colour decal instead of its raw mask).
/// STILWATER_SKIN55=0 = old. // render55
pub fn skin55_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SKIN55").map_or(true, |v| v.trim() != "0"))
}

/// render55: SR2 bb-tattoo1 decals drawn like retail (ink darkens the skin by 1 - k (1 - mask)(1 - ink colour))
/// instead of the raw mask texture. OPT-IN STILWATER_TATTOO55=1 (no visible tattoo found in QA yet). // render55
pub fn tattoo55_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    // look71: default ON (USER s71 shot 1: tss01 guard Fred's cmDecLAU_tribal011 forearm tattoo was drawn as the raw ink mask =
    // black/white swirl). STILWATER_TATTOO71=0 (or STILWATER_TATTOO55=0) = old raw mask.
    *ON.get_or_init(|| std::env::var("STILWATER_TATTOO55").map_or(true, |v| v.trim() != "0") && std::env::var("STILWATER_TATTOO71").map_or(true, |v| v.trim() != "0"))
}

/// look71: tattoo drawn fully in the blended hair pass (ink = skin x (1 - k), retail multiply) instead of an opaque black core.
/// STILWATER_TATTOO71_BLEND=0 = render55 two-pass (ink core >= cut opaque black).
pub fn tattoo71_blend() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TATTOO71_BLEND").map_or(true, |v| v.trim() != "0"))
}

/// look71: bb-tattoo1 Decal_Map_1 on TEXCOORD1 (like bb-makeup1, face66). STILWATER_TATTOO71_UV1=1/0 (default set after A/B).
pub fn tattoo71_uv1() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TATTOO71_UV1").is_ok_and(|v| v.trim() == "1"))
}

/// render55: SR2 hair colour = retail gradient ramp (was hair colour B x strand luminance, decoded twice = too dark).
/// STILWATER_HAIR55=0 = old.
pub fn hair55_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HAIR55").map_or(true, |v| v.trim() != "0"))
}

/// sr2tex44: STILWATER_SR2TEX44=0 = sr2tex43 cloth (mask on uv0, no detail, linear mix) and no skin pigment.
pub fn tex44_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2TEX44").map_or(true, |v| v.trim() != "0"))
}

/// sr2tex43: STILWATER_SR2PAT43=0 = old single-tint cloth (no pattern mask).
pub fn pattern_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2PAT43").map_or(true, |v| v.trim() != "0"))
}

/// sr2tex43: decoded PAT mask channel B holds Diffuse_Color_R (PAT_primaryOnly / PAT_redMain decode to
/// pure B, PAT_blueMain to pure R) -> swap. STILWATER_SR2PAT43_SWAP=0 = no swap.
fn pat_swap() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2PAT43_SWAP").map_or(true, |v| v.trim() != "0"))
}

/// chmat86e: retail SR2 character materials (bb-cloth2 filler masks + Decal_Map_2/3 + logos, bb-cloth1 slot order,
/// outfit colours in gamma space, *_P<n> pattern masks). STILWATER_CHMAT86=0 = old.
pub fn chmat86_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CHMAT86").map_or(true, |v| v.trim() != "0"))
}

/// chmat86e: `*_P<digit>.tga` pattern masks (cmSui_uJumpsui02_P2 etc.; wear52 only accepted them with WEAR50=1).
fn p_digit86(l: &str) -> bool {
    let b = l.as_bytes();
    l.ends_with(".tga") && b.len() > 7 && b[b.len() - 5].is_ascii_digit() && b[b.len() - 6] == b'p' && b[b.len() - 7] == b'_'
}

/// chmat86e: bb-cloth2 retail layers (cloth2_ms ps #0 VERIFIED; c24..c29 = consts_b[0..24], VS c25 = consts_a[4..8] GUESSED
/// array->register like sr2tex44): filler Decal_Map_1 -> mask constant; Decal_Map_2/3 + C28/C29/c27.y/c27.z.
fn chmat86_cloth2(d: &mut Sr2Draw, m: &Sr2Material, names: &[String]) {
    let cb = &m.consts_b;
    let g = |i: usize| cb.get(i).copied().filter(|v| v.is_finite()).unwrap_or(0.0);
    let fa = |i: usize| m.consts_a.get(i).copied().filter(|v| v.is_finite() && *v != 0.0).unwrap_or(1.0);
    if d.pattern.is_none() {
        let n0 = slot_name(m, names, 0).map(|n| n.to_ascii_lowercase()).unwrap_or_default();
        let mc = if n0.starts_with("missing-black") || n0.starts_with("missing-alpha") || n0.is_empty() { Some([0.0; 3]) } else if n0.starts_with("missing-white") || n0 == "misc-white.tga" { Some([1.0; 3]) } else { None };
        if let Some(mc) = mc {
            d.mask86 = Some(mc);
            for k in 0..3 {
                d.pat_colors[k] = [g(4 * k).clamp(0.0, 1.0), g(4 * k + 1).clamp(0.0, 1.0), g(4 * k + 2).clamp(0.0, 1.0)];
            }
            d.detail = slot_name(m, names, 3).filter(|n| !is_filler(n)).map(key);
            d.detail_k = g(15).clamp(0.0, 2.0);
            d.detail_tile = [fa(8), fa(9)];
            d.pat_tile = [fa(2), fa(3)];
            chmat86_mask_tint(d);
        }
    }
    d.decal2 = slot_name(m, names, 1).filter(|n| !is_filler(n)).map(key);
    d.decal3 = slot_name(m, names, 2).filter(|n| !is_filler(n)).map(key);
    let c = |i: usize| [g(i).clamp(0.0, 1.0), g(i + 1).clamp(0.0, 1.0), g(i + 2).clamp(0.0, 1.0)];
    let (c28, c29) = (c(16), c(20));
    d.chmat86 = [
        [c29[0], c29[1], c29[2], (g(23) * g(14)).clamp(0.0, 1.0)],
        [c28[0], c28[1], c28[2], g(13).clamp(0.0, 1.0)],
        [fa(4), fa(5), fa(6), fa(7)],
    ];
    chmat86_log("bb-cloth2", m, names, d);
}

/// chmat86e diag: indexed texture names containing `sub` (+ their peg stems), first 12.
pub(crate) fn chmat86_find(sub: &str) -> Vec<String> {
    let sub = sub.to_ascii_lowercase();
    install().map(|i| i.by_name.iter().filter(|(k, _)| k.contains(&sub)).take(12).map(|(k, v)| format!("{k}@{v:?}")).collect()).unwrap_or_default()
}

/// chmat86e: P of a filler-mask cloth (mask constant) from the (scheme) pattern colours -> tint (sRGB).
pub(crate) fn chmat86_mask_tint(d: &mut Sr2Draw) {
    let Some(mc) = d.mask86 else { return };
    let lerp = |a: [f32; 3], b: [f32; 3], t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
    let mut p = lerp([1.0; 3], d.pat_colors[0], mc[2]);
    p = lerp(p, d.pat_colors[1], mc[1]);
    p = lerp(p, d.pat_colors[2], mc[0]);
    d.tint = p;
}

/// chmat86e: retail logo (customization_outfits <Logo>, e.g. 'Prison' LOG_256x256_Stilcorrect, <Logo_Color> Black) on a
/// bb-cloth2 draw: logo texture into Decal_Map_2 on TEXCOORD2 (P2 = lerp(P, d2.g lerp(C28, 1, d2.b), d2.r c27.y), C28 = logo colour,
/// opacity 1 GUESSED). LOOKED 11002: 'STILWATER CORRECTIONAL' black on the jumpsuit back/chest. Decal_Map_3/TEXCOORD3 (=3) painted the
/// legs solid black (BC1 logo has no alpha) -> STILWATER_CHMAT86_LOGO=3 = that wrong variant (diag only).
pub(crate) fn chmat86_apply_logo(d: &mut Sr2Draw, logo: &str, color: [f32; 3]) -> bool {
    if d.shader_name != "bb-cloth2" {
        return false;
    }
    let k = key(logo);
    if !std::env::var("STILWATER_CHMAT86_LOGO").is_ok_and(|v| v.trim() == "3") {
        d.decal2 = Some(k);
        d.chmat86[1] = [color[0], color[1], color[2], 1.0];
        d.decal3 = None; // the part then carries TEXCOORD2 (sr2_peds split_part: one decal UV set per part)
    } else {
        d.decal3 = Some(k);
        d.chmat86[0] = [color[0], color[1], color[2], 1.0];
    }
    true
}

fn chmat86_log(fam: &str, m: &Sr2Material, names: &[String], d: &Sr2Draw) {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 400 {
        let sl: Vec<&str> = (0..m.slots.len()).map(|i| slot_name(m, names, i).unwrap_or("-")).collect();
        log::info!("chmat86 mat {fam} slots {sl:?} a {:?} b {:?} -> pat {:?} mask86 {:?} tint {:?} d2 {:?} d3 {:?} c {:?}", m.consts_a, m.consts_b, d.pattern, d.mask86, d.tint, d.decal2, d.decal3, d.chmat86);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// peg stem that holds `name` (preferring `stem`), without decoding.
    fn rgba_known(name: &str, stem: &str) -> Option<String> {
        let l = name.trim_start_matches("sr2:").to_ascii_lowercase();
        if peg(stem).is_some_and(|p| p.0.entries.iter().any(|e| e.name.eq_ignore_ascii_case(&l))) {
            return Some(stem.into());
        }
        install()?.by_name.get(&l)?.first().cloned()
    }

    #[test]
    fn sr2tex42_family_crc() {
        // VERIFIED handles from car_4dr_std01 (sr2tex41): 0x20fce427 = sr2-carpaint1_s
        assert_eq!(family(0x20fc_e427), "sr2-carpaint1");
        assert_eq!(key("Car_4dr_Std01.TGA"), "sr2:car_4dr_std01.tga");
    }

    /// Retail: all car_pc + a cmesh map to draws; decode the taxi's textures; dump a 407 sample.
    #[test]
    fn sr2tex42_retail_assets() {
        let t00 = std::time::Instant::now();
        let ok = available();
        eprintln!("sr2tex42: index built in {:.0} ms", t00.elapsed().as_secs_f32() * 1000.0);
        if !ok {
            eprintln!("sr2tex42: no SR2 install - SKIPPED");
            return;
        }
        let t0 = std::time::Instant::now();
        let car = mesh_file("car_4dr_taxi01.car_pc").expect("taxi car_pc");
        let (names, draws) = car_draws(&car).expect("taxi draws");
        let tex = textures_for(&draws, &["car_4dr_taxi01"]);
        eprintln!("sr2tex42: taxi {} names {} draws {} textures decoded in {:.0} ms (incl index)", names.len(), draws.len(), tex.len(), t0.elapsed().as_secs_f32() * 1000.0);
        for d in draws.iter().take(40) {
            eprintln!("sr2tex42 taxi draw {} paint {} glass {} skip {} diff {:?} nrm {:?} dirt {:?} col {:?}", d.shader_name, d.paint, d.glass, d.skip, d.diffuse, d.normal, d.dirt, d.colour);
        }
        let missing: Vec<&String> = draws.iter().filter_map(|d| d.diffuse.as_ref()).filter(|n| texture(n, &["car_4dr_taxi01"]).is_none()).collect();
        eprintln!("sr2tex42: taxi missing diffuse textures {missing:?}");
        if let Some(c) = mesh_file("cmx01_tobias.cmesh_pc") {
            let (n, d) = cmesh_draws(&c).expect("tobias draws");
            eprintln!("sr2tex42: tobias names {n:?}");
            for x in &d {
                eprintln!("sr2tex42 tobias draw {} skip {} diff {:?} nrm {:?} found {}", x.shader_name, x.skip, x.diffuse, x.normal, x.diffuse.as_ref().is_some_and(|k| texture(k, &["cmx01_tobias"]).is_some()));
            }
        }
        // all cars + every 4th cmesh: count draws without diffuse / with a diffuse not found
        let i = install().unwrap();
        let m = i.meshes.as_ref().unwrap();
        let t1 = std::time::Instant::now();
        let (mut nd, mut nodiff, mut notfound, mut files) = (0, 0, 0, 0);
        let mut nofam: HashMap<&'static str, usize> = HashMap::new();
        let mut miss: Vec<String> = Vec::new();
        for (k, e) in m.entries.iter().filter(|e| e.name.ends_with(".car_pc") || e.name.ends_with(".cmesh_pc")).enumerate() {
            if e.name.ends_with(".cmesh_pc") && k % 4 != 0 {
                continue;
            }
            let d = m.read(e).unwrap();
            let stem = e.name.rsplit_once('.').unwrap().0;
            let Some((_, draws)) = (if e.name.ends_with(".car_pc") { car_draws(&d) } else { cmesh_draws(&d) }) else { continue };
            files += 1;
            for x in draws.iter().filter(|x| !x.skip) {
                nd += 1;
                match &x.diffuse {
                    None if !x.paint && !x.glass => {
                        nodiff += 1;
                        *nofam.entry(x.shader_name).or_default() += 1;
                    }
                    Some(n) if rgba_known(n, stem).is_none() => {
                        notfound += 1;
                        if miss.len() < 20 {
                            miss.push(format!("{stem}:{n}"));
                        }
                    }
                    _ => {}
                }
            }
        }
        eprintln!("sr2tex42: {files} files {nd} draws: no diffuse (not paint/glass) {nodiff} {nofam:?}; diffuse not in any peg {notfound} e.g. {miss:?} ({:.1} s)", t1.elapsed().as_secs_f32());
        // character material study: every material's shader, slots, constants, diffuse saturation
        let chars = std::env::var("SR2TEX42_CHARS").unwrap_or_else(|_| "npc_business_male,npc_young_male_generic".into());
        for c in chars.split(',') {
            let Some(d) = mesh_file(&format!("{c}.cmesh_pc")) else { eprintln!("sr2tex42 chars: {c} missing"); continue };
            let names = cmesh_texture_names(&d);
            let Some((_, b)) = sr2_material::scan_material_blocks(&d, names.len().max(1)).into_iter().next() else { continue };
            for (mi, m) in b.materials.iter().enumerate() {
                let dr = draw_for(m, &names);
                let sl: Vec<String> = m.slots.iter().map(|x| match x { Some(Sr2TexSlot::Index(t)) => names.get(*t as usize).cloned().unwrap_or_default(), Some(Sr2TexSlot::Engine(t)) => format!("E{t:x}"), None => "-".into() }).collect();
                let sat = dr.diffuse.as_ref().and_then(|k| rgba(k, &[c])).map(|(_, _, px)| {
                    let n = (px.len() / 4).max(1) as f32;
                    let s: f32 = px.chunks_exact(4).map(|p| (p[0].max(p[1]).max(p[2]) - p[0].min(p[1]).min(p[2])) as f32).sum();
                    let a: f32 = px.chunks_exact(4).map(|p| p[3] as f32).sum();
                    (s / n, a / n)
                });
                eprintln!("sr2tex42 chars {c} m{mi} {} slots {sl:?} a {:?} b {:?} extra {:?} diff {:?} sat/alpha {sat:?}", dr.shader_name, &m.consts_a[..m.consts_a.len().min(8)], &m.consts_b[..m.consts_b.len().min(8)], m.extra, dr.diffuse);
            }
        }
        if let Some(dir) = std::env::var_os("SR2TEX42_DUMP").map(PathBuf::from) {
            let _ = std::fs::create_dir_all(&dir);
            // 407 samples (codex sr2_tex407_42 picks): glare_sirenblue must look BLUE.
            if let Some((w, h, px)) = rgba("cmhai_mdane_dos.tga", &["npc_business_male"]) {
                // 4 greyscale panels R,G,B,A side by side (raw decode order)
                let mut out = format!("P5\n{} {h}\n255\n", w * 4).into_bytes();
                for y in 0..h as usize {
                    for c in 0..4 {
                        for x in 0..w as usize {
                            out.push(px[(y * w as usize + x) * 4 + c]);
                        }
                    }
                }
                let _ = std::fs::write(dir.join("dos_channels.pgm"), out);
            }
            for name in ["car_4dr_taxi01.tga", "cmbot_utobias_d.tga", "glare_sirenblue.tga", "chopshop1_1.tga", "ui_bms_01.tga"] {
                if let Some((w, h, px)) = rgba(name, &["car_4dr_taxi01", "cmx01_tobias", "always_loaded_effects", "interface-chopshop1_1", "interface-backend"]) {
                    eprintln!("sr2tex42: dumped {name} {w}x{h}");
                    let mut out = format!("P6\n{w} {h}\n255\n").into_bytes();
                    for p in px.chunks_exact(4) {
                        out.extend_from_slice(&p[..3]);
                    }
                    let _ = std::fs::write(dir.join(format!("{name}.ppm")), out);
                }
            }
        }
        assert!(!draws.is_empty());
    }

    /// sr2tex43: census of PAT_* / *_P pattern masks (channel stats; SR2TEX43_DUMP=<dir> writes ppm/txt).
    #[test]
    fn sr2tex43_pat_census() {
        let Some(i) = install() else { eprintln!("sr2tex43: no SR2 install - SKIPPED"); return; };
        let mut names: Vec<&String> = i.by_name.keys().filter(|n| n.starts_with("pat_") || n.ends_with("_p.tga") || n.ends_with("_pgm.tga")).collect();
        names.sort();
        let dir = std::env::var_os("SR2TEX43_DUMP").map(PathBuf::from);
        if let Some(d) = &dir { let _ = std::fs::create_dir_all(d); }
        let mut rep = String::new();
        for n in &names {
            let Some((w, h, px)) = rgba(n, &[]) else { rep += &format!("{n} DECODE FAIL\n"); continue };
            let np = (w * h) as f64;
            let (mut m, mut hi, mut unity, mut zero) = ([0f64; 4], [0f64; 4], 0f64, 0f64);
            for q in px.chunks_exact(4) {
                for c in 0..4 { m[c] += q[c] as f64 / 255.0; if q[c] > 127 { hi[c] += 1.0; } }
                let s = (q[0] as u32 + q[1] as u32 + q[2] as u32) as f64 / 255.0;
                if (s - 1.0).abs() < 0.1 { unity += 1.0; }
                if s < 0.05 { zero += 1.0; }
            }
            let fmt = i.by_name[*n].first().and_then(|st| peg(st)).and_then(|p| p.0.entries.iter().find(|e| e.name.eq_ignore_ascii_case(n)).map(|e| e.format)).unwrap_or(0);
            rep += &format!("{n} fmt {fmt} {w}x{h} mean {:.2} {:.2} {:.2} {:.2} hi {:.2} {:.2} {:.2} {:.2} sum1 {:.2} zero {:.2} stems {:?}\n",
                m[0]/np, m[1]/np, m[2]/np, m[3]/np, hi[0]/np, hi[1]/np, hi[2]/np, hi[3]/np, unity/np, zero/np, &i.by_name[*n][..i.by_name[*n].len().min(2)]);
            if let Some(d) = &dir {
                if n.starts_with("pat_") && rep.matches("pat_").count() <= 40 {
                    let mut o = format!("P6 {w} {h} 255\n").into_bytes();
                    for q in px.chunks_exact(4) { o.extend_from_slice(&q[..3]); }
                    let _ = std::fs::write(d.join(format!("{n}.ppm")), o);
                }
            }
        }
        for stem in ["npc_doctor", "npc_beach_female", "npc_business_male"] {
            let Some(cm) = mesh_file(&format!("{stem}.cmesh_pc")) else { rep += &format!("{stem} no cmesh\n"); continue };
            let tn = cmesh_texture_names(&cm);
            let Some((_, b)) = sr2_material::scan_material_blocks(&cm, tn.len().max(1)).into_iter().next() else { continue };
            for (k, m) in b.materials.iter().enumerate() {
                let f = family(m.shader);
                if !f.starts_with("bb-cloth") && !f.starts_with("sr2-skin") && !f.starts_with("sr2-hair") { continue; }
                let sl: Vec<&str> = (0..m.slots.len().min(8)).map(|i| slot_name(m, &tn, i).unwrap_or("-")).collect();
                rep += &format!("MAT {stem} #{k} {f} crc {:08x} unk {:?} {} slots {:?} a {:?} b {:?}\n", m.name_crc, m.unk, m.unk_i, sl, m.consts_a, m.consts_b);
            }
        }
        if let Some((tn, vd)) = vcomp_draws() {
            for (k, d) in vd.iter().enumerate() {
                rep += &format!("VCOMP #{k} {} paint {} glass {} skip {} kind {} diff {:?} nrm {:?} tint {:?}\n", d.shader_name, d.paint, d.glass, d.skip, d.car_kind, d.diffuse, d.normal, d.tint);
            }
            let found = textures_for(vd, &[]).len();
            rep += &format!("VCOMP {} names {} draws, {} textures decoded\n", tn.len(), vd.len(), found);
        } else {
            rep += "VCOMP none\n";
        }
        eprintln!("sr2tex43: {} pattern textures", names.len());
        if let Some(d) = &dir { let _ = std::fs::write(d.join("pat_census.txt"), &rep); }
        eprint!("{}", rep.lines().take(30).collect::<Vec<_>>().join("\n"));
        assert!(!names.is_empty());
    }
    /// sr2tex44: vertex format / stride / uv-set count of NPC cloth meshes (does TEXCOORD1 exist?).
    #[test]
    fn sr2tex44_uvsets() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { eprintln!("sr2tex44: no install - SKIPPED"); return; };
        for c in ["npc_doctor", "npc_business_male", "npc_young_male_generic", "npc_beach_female", "npc_cop"] {
            match sr_formats::sr2_charmesh::load_sr2_charmesh(&inst, c) {
                Ok(m) => for (j, l) in m.lods.iter().enumerate() { eprintln!("sr2tex44 UVSETS {c} lod {j} fmt {} stride {} verts {} uvsets {}", l.vertex_format, l.stride, l.vertices.len(), (l.stride as i32 - 28) / 4); },
                Err(e) => eprintln!("sr2tex44 UVSETS {c} ERR {e}"),
            }
        }
    }
    /// sr2tex44: TEXCOORD0..3 per cloth material (raw g_cmesh bytes, VB found by vertex-0 position).
    #[test]
    fn sr2tex44_uvcompare() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { eprintln!("sr2tex44: no install - SKIPPED"); return; };
        for c in ["npc_doctor", "npc_business_male", "npc_young_male_generic"] {
            let Ok(m) = sr_formats::sr2_charmesh::load_sr2_charmesh(&inst, c) else { continue };
            let Some(g) = inst.read(&format!("{c}.g_cmesh_pc")) else { continue };
            let Some(cm) = mesh_file(&format!("{c}.cmesh_pc")) else { continue };
            let tn = cmesh_texture_names(&cm);
            let Some((_, b)) = sr2_material::scan_material_blocks(&cm, tn.len().max(1)).into_iter().next() else { continue };
            let l = &m.lods[0];
            let st = l.stride as usize;
            let mut key = Vec::new();
            for k in 0..3 { key.extend_from_slice(&l.vertices[0].pos[k].to_le_bytes()); }
            let Some(base) = g.windows(12).position(|w| w == &key[..]) else { eprintln!("sr2tex44 UVCMP {c} vb not found"); continue };
            let uv = |vi: usize, set: usize| -> [f32; 2] { let o = base + vi * st + 28 + 4 * set; [i16::from_le_bytes([g[o], g[o + 1]]) as f32 / 1024.0, i16::from_le_bytes([g[o + 2], g[o + 3]]) as f32 / 1024.0] };
            // sanity: set 0 == parsed uv
            let ok0 = (0..l.vertices.len().min(200)).all(|i| { let u = uv(i, 0); (u[0] - l.vertices[i].uv[0]).abs() < 1e-4 && (u[1] - l.vertices[i].uv[1]).abs() < 1e-4 });
            eprintln!("sr2tex44 UVCMP {c} base {base:#x} stride {st} set0==parsed {ok0}");
            let mut seen = std::collections::HashSet::new();
            for sm in &l.submeshes {
                if !seen.insert(sm.material) { continue; }
                let Some(mat) = b.materials.get(sm.material as usize) else { continue };
                let f = family(mat.shader);
                let s0 = slot_name(mat, &tn, 0).unwrap_or("-");
                let mut vs: Vec<usize> = l.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize].iter().map(|&i| i as usize).collect();
                vs.sort(); vs.dedup();
                let mut same = [0usize; 4];
                let mut rng = [[f32::MAX, f32::MIN, f32::MAX, f32::MIN]; 4];
                for &v in &vs {
                    let u0 = uv(v, 0);
                    for set in 0..4 { let u = uv(v, set); if (u[0]-u0[0]).abs() < 1e-3 && (u[1]-u0[1]).abs() < 1e-3 { same[set] += 1; } rng[set] = [rng[set][0].min(u[0]), rng[set][1].max(u[0]), rng[set][2].min(u[1]), rng[set][3].max(u[1])]; }
                }
                eprintln!("sr2tex44 UVCMP {c} mat {} {f} s0 {s0} verts {} same-as-uv0 {:?} ranges {:?} a {:?}", sm.material, vs.len(), same, rng, &mat.consts_a[..mat.consts_a.len().min(10)]);
            }
        }
    }
    /// sr2tex44: non cloth/skin/hair materials of NPCs (makeup / tattoo / simple) - slots + consts.
    #[test]
    fn sr2tex44_other_mats() {
        if !available() { eprintln!("sr2tex44: no install - SKIPPED"); return; }
        for c in ["npc_beach_female", "npc_young_female_generic", "npc_business_female", "npc_doctor"] {
            let Some(cm) = mesh_file(&format!("{c}.cmesh_pc")) else { eprintln!("sr2tex44 OTHER {c} missing"); continue };
            let tn = cmesh_texture_names(&cm);
            let Some((_, b)) = sr2_material::scan_material_blocks(&cm, tn.len().max(1)).into_iter().next() else { continue };
            for (k, m) in b.materials.iter().enumerate() {
                let f = family(m.shader);
                if f.starts_with("bb-cloth") || f.starts_with("sr2-skin") || f.starts_with("sr2-hair") { continue; }
                let sl: Vec<&str> = (0..m.slots.len().min(8)).map(|i| slot_name(m, &tn, i).unwrap_or("-")).collect();
                let d = draw_for(m, &tn);
                eprintln!("sr2tex44 OTHER {c} #{k} fam '{f}' shader {:08x} crc {:08x} slots {sl:?} a {:?} b {:?} -> diff {:?} tint {:?}", m.shader, m.name_crc, m.consts_a, m.consts_b, d.diffuse, d.tint);
            }
        }
    }

    /// sr2tex45: car material research dump (#[ignore]): car fxo_pc shaders (raw, for CTAB) +
    /// every material of a few cars (family, slots, consts) -> _engine_scratch/s45/sr2/sr2tex45. // sr2tex45
    #[test]
    #[ignore]
    fn sr2tex45_car_dump() {
        let Some(dir) = find_sr2_install() else { eprintln!("sr2tex45: no install - SKIPPED"); return; };
        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s45/sr2/sr2tex45");
        let _ = std::fs::create_dir_all(&out);
        if let Ok(common) = Sr2Vpp::open(dir.join("common.vpp_pc")) {
            for e in &common.entries {
                let l = e.name.to_ascii_lowercase();
                if l.ends_with(".fxo_pc") && (l.contains("car") || l.contains("glass") || l.contains("chrome") || l.contains("lightcover")) {
                    if let Ok(d) = common.read(e) { let _ = std::fs::write(out.join(&e.name), d); }
                }
            }
        }
        let cars = std::env::var("SR2TEX45_CARS").unwrap_or_else(|_| "car_4dr_std01,car_4dr_luxury04,car_4dr_taxi01,car_2dr_sports06,sr2_suv_4dr_luxury05,truck_2dr_pickup06".into());
        let mut txt = String::new();
        for c in cars.split(',') {
            let name = if c.ends_with(".car_pc") { c.to_string() } else { format!("{c}.car_pc") };
            let Some(d) = mesh_file(&name) else { txt.push_str(&format!("{name} MISSING\n")); continue };
            let Ok(cm) = sr2_material::parse_car_pc_materials(&d) else { txt.push_str(&format!("{name} PARSE FAIL\n")); continue };
            txt.push_str(&format!("== {name} {} mats {} tex\n", cm.block.materials.len(), cm.textures.len()));
            for (k, m) in cm.block.materials.iter().enumerate() {
                let sl: Vec<&str> = (0..m.slots.len().min(10)).map(|i| slot_name(m, &cm.textures, i).unwrap_or("-")).collect();
                txt.push_str(&format!("#{k} {} {:08x} fl {:08x} slots {sl:?}\n   a {:?}\n   b {:?}\n", family(m.shader), m.shader, m.flags, m.consts_a, m.consts_b));
            }
        }
        std::fs::write(out.join("car_mats.txt"), txt).unwrap();
    }

    /// sr2tex47: ped shader research dump (#[ignore]): skin/cloth/hair fxo_pc (raw, for tools/dis.py) +
    /// every skin/cloth/hair material of a few NPC cmesh_pc (slots + consts) -> _engine_scratch/s47/sr2/sr2tex47.
    #[test]
    #[ignore]
    fn sr2tex47_ped_dump() {
        let Some(dir) = find_sr2_install() else { eprintln!("sr2tex47: no install - SKIPPED"); return; };
        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s47/sr2/sr2tex47");
        let _ = std::fs::create_dir_all(&out);
        let mut nf = 0;
        if let Ok(common) = Sr2Vpp::open(dir.join("common.vpp_pc")) {
            for e in &common.entries {
                let l = e.name.to_ascii_lowercase();
                if l.ends_with(".fxo_pc") && (l.contains("skin") || l.contains("cloth") || l.contains("hair")) && (l.ends_with("_s.fxo_pc") || l.ends_with("_ms.fxo_pc")) {
                    if let Ok(d) = common.read(e) { let _ = std::fs::write(out.join(&e.name), d); nf += 1; }
                }
            }
        }
        let mut txt = String::new();
        for c in ["npc_business_male", "npc_young_female_generic", "npc_doctor", "npc_cop", "npc_beach_female"] {
            let Some(cm) = mesh_file(&format!("{c}.cmesh_pc")) else { txt.push_str(&format!("== {c} MISSING\n")); continue };
            let tn = cmesh_texture_names(&cm);
            let Some((_, b)) = sr2_material::scan_material_blocks(&cm, tn.len().max(1)).into_iter().next() else { continue };
            txt.push_str(&format!("== {c} {} mats\n", b.materials.len()));
            for (k, m) in b.materials.iter().enumerate() {
                let f = family(m.shader);
                if !(f.starts_with("bb-cloth") || f.starts_with("sr2-skin") || f.starts_with("sr2-hair")) { continue; }
                let sl: Vec<&str> = (0..m.slots.len().min(8)).map(|i| slot_name(m, &tn, i).unwrap_or("-")).collect();
                txt.push_str(&format!("#{k} {f} {:08x} slots {sl:?}\n   a {:?}\n   b {:?}\n", m.shader, m.consts_a, m.consts_b));
            }
        }
        std::fs::write(out.join("ped_mats.txt"), txt).unwrap();
        eprintln!("sr2tex47 ped dump: {nf} fxo files");
    }

    /// play138 (afro research, test only): every mesh entry whose name has 'afro' (any vpp of the install meshes set):
    /// per material block: family, shader crc, slots, consts a/b. Run: cargo test -p stilwater --bin stilwater -- afro138_dump --ignored --nocapture
    #[test]
    #[ignore]
    fn afro138_dump() {
        let Some(i) = install() else { eprintln!("afro138: no install - SKIPPED"); return };
        let Some(m) = i.meshes.as_ref() else { eprintln!("afro138: no meshes"); return };
        let mut n = 0;
        for e in m.entries.iter().filter(|e| e.name.to_ascii_lowercase().contains("afro")) {
            eprintln!("afro138 ENTRY {} {} B", e.name, e.size);
            if !e.name.to_ascii_lowercase().ends_with("mesh_pc") { continue; }
            let Ok(cm) = m.read(e) else { continue };
            let tn = cmesh_texture_names(&cm);
            eprintln!("afro138   textures {tn:?}");
            for (bi, (_, b)) in sr2_material::scan_material_blocks(&cm, tn.len().max(1)).into_iter().enumerate() {
                for (k, mt) in b.materials.iter().enumerate() {
                    n += 1;
                    let sl: Vec<&str> = (0..mt.slots.len().min(6)).map(|j| slot_name(mt, &tn, j).unwrap_or("-")).collect();
                    eprintln!("afro138   block {bi} mat #{k} {} {:08x} slots {sl:?}\n      a {:?}\n      b {:?}", family(mt.shader), mt.shader, mt.consts_a, mt.consts_b);
                }
            }
        }
        eprintln!("afro138 done: {n} materials");
    }

    /// render55: census of bb-tattoo1 materials over every .cmesh_pc of the install (slots + consts). // render55
    #[test]
    #[ignore]
    fn render55_tattoo_census() {
        let Some(i) = install() else { eprintln!("render55: no install - SKIPPED"); return };
        let Some(m) = i.meshes.as_ref() else { return };
        let (mut files, mut hits) = (0, 0);
        for e in m.entries.iter().filter(|e| e.name.to_ascii_lowercase().ends_with(".cmesh_pc")) {
            let Ok(cm) = m.read(e) else { continue };
            files += 1;
            let tn = cmesh_texture_names(&cm);
            for (_, b) in sr2_material::scan_material_blocks(&cm, tn.len().max(1)) {
                for (k, mt) in b.materials.iter().enumerate() {
                    if family(mt.shader) != "bb-tattoo1" { continue; }
                    hits += 1;
                    if hits <= 40 {
                        let sl: Vec<&str> = (0..mt.slots.len().min(6)).map(|j| slot_name(mt, &tn, j).unwrap_or("-")).collect();
                        eprintln!("render55 TATTOO {} #{k} slots {sl:?} a {:?} b {:?}", e.name, mt.consts_a, mt.consts_b);
                    }
                }
            }
        }
        eprintln!("render55 TATTOO census: {files} cmesh files, {hits} bb-tattoo1 materials");
    }

    /// render55: SR2 NPC face research dump (#[ignore]): every fxo_pc whose name has skin/makeup/tattoo/decal
    /// (all *.vpp_pc of the install) + ALL materials of female NPC cmeshes (family, name crc, slots, consts) +
    /// channel stats / PPM of their non-cloth textures -> _engine_scratch/s55/render55. // render55
    #[test]
    #[ignore]
    fn render55_face_dump() {
        let Some(dir) = find_sr2_install() else { eprintln!("render55: no install - SKIPPED"); return; };
        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s55/render55");
        let _ = std::fs::create_dir_all(&out);
        let mut nf = 0;
        let mut fxlist = String::new();
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for p in rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("vpp_pc"))) {
                let Ok(v) = Sr2Vpp::open(&p) else { continue };
                for e in &v.entries {
                    let l = e.name.to_ascii_lowercase();
                    if !l.ends_with(".fxo_pc") { continue; }
                    fxlist += &format!("{} {}\n", p.file_name().unwrap().to_string_lossy(), e.name);
                    if l.contains("skin") || l.contains("makeup") || l.contains("tattoo") || l.contains("decal") {
                        if let Ok(d) = v.read(e) { let _ = std::fs::write(out.join(&e.name), d); nf += 1; }
                    }
                }
            }
        }
        std::fs::write(out.join("fxo_list.txt"), fxlist).unwrap();
        let mut txt = String::new();
        let mut texs: Vec<String> = Vec::new();
        let chars = std::env::var("RENDER55_CHARS").unwrap_or_else(|_| "npc_young_female_generic,npc_young_female_generic_2,npc_middle-aged_female_gen,npc_business_female,npc_generic_young_female,npc_business_male".into());
        for c in chars.split(',') {
            let Some(cm) = mesh_file(&format!("{c}.cmesh_pc")) else { txt.push_str(&format!("== {c} MISSING\n")); continue };
            let tn = cmesh_texture_names(&cm);
            let Some((_, b)) = sr2_material::scan_material_blocks(&cm, tn.len().max(1)).into_iter().next() else { continue };
            txt.push_str(&format!("== {c} {} mats\n", b.materials.len()));
            for (k, m) in b.materials.iter().enumerate() {
                let f = family(m.shader);
                let sl: Vec<&str> = (0..m.slots.len().min(10)).map(|i| slot_name(m, &tn, i).unwrap_or("-")).collect();
                txt.push_str(&format!("#{k} {f} sh {:08x} crc {:08x} fl {:08x} slots {sl:?}\n   a {:?}\n   b {:?}\n", m.shader, m.name_crc, m.flags, m.consts_a, m.consts_b));
                if !f.starts_with("bb-cloth") && !f.starts_with("sr2-hair") {
                    for n in sl { if n != "-" && !texs.iter().any(|t| t.eq_ignore_ascii_case(n)) { texs.push(n.to_string()); } }
                }
            }
        }
        for n in &texs {
            let Some((w, h, px)) = rgba(n, &[]) else { txt += &format!("TEX {n} DECODE FAIL\n"); continue };
            let np = (w * h) as f64;
            let (mut m, mut mx) = ([0f64; 4], [0u8; 4]);
            for q in px.chunks_exact(4) { for c in 0..4 { m[c] += q[c] as f64 / 255.0; mx[c] = mx[c].max(q[c]); } }
            let fmt = install().and_then(|i| i.by_name.get(&n.to_ascii_lowercase()).and_then(|v| v.first().cloned())).and_then(|st| peg(&st)).and_then(|p| p.0.entries.iter().find(|e| e.name.eq_ignore_ascii_case(n)).map(|e| e.format)).unwrap_or(0);
            txt += &format!("TEX {n} fmt {fmt} {w}x{h} mean {:.3} {:.3} {:.3} {:.3} max {:?}\n", m[0]/np, m[1]/np, m[2]/np, m[3]/np, mx);
            if !n.to_ascii_lowercase().ends_with(".tgn") && w <= 1024 {
                let mut o = format!("P6 {w} {h} 255\n").into_bytes();
                for q in px.chunks_exact(4) { o.extend_from_slice(&q[..3]); }
                let _ = std::fs::write(out.join(format!("{n}.rgb.ppm")), o);
                let mut o = format!("P5 {w} {h} 255\n").into_bytes();
                for q in px.chunks_exact(4) { o.push(q[3]); }
                let _ = std::fs::write(out.join(format!("{n}.a.pgm")), o);
            }
        }
        std::fs::write(out.join("face_mats.txt"), txt).unwrap();
        eprintln!("render55 face dump: {nf} fxo files, {} textures", texs.len());
    }
}
