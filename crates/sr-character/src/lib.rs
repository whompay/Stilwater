// SPDX-License-Identifier: Apache-2.0
//! Characters assembled from game data: the body/outfit `.cmesh_xbox2` parts
//! (player customization items or an NPC's variant), their materials and texture
//! names, the rig, morphs, and a skinning palette per animation sample.
//!
//! ```ignore
//! let assets = sr_character::Assets::open_default()?;
//! let ch = sr_character::Character::assemble(&assets, "player")?;      // or "VK_X_M_Thug1-01"
//! let clip = assets.anim(&sr_character::anim_set_for(&ch.anim_set, Locomotion::Walk)[0])?;
//! let palette = ch.pose(&clip, t);                                      // Vec<Mat4>, one per rig bone
//! // vertex' = sum_i weight_i * palette[joint_i] * vertex   (engine space, Y up, faces +Z)
//! ```
//!
//! Space: vertices are in ENGINE space (the game's X mirrored, like sr-chunk and
//! sr-world). The `.cmesh_xbox2` file and the rig/clips share the GAME space (verified:
//! vertices weighted only to an `L-*` bone sit next to that bone at -X in the raw
//! file), so the palette is the rig palette conjugated by diag(-1,1,1), which is
//! `sr_anim::mesh_skinning_matrices`. (sr-anim's note that meshes are "X-mirrored
//! vs rigs" refers to sr-formats' already-mirrored `lod_geometry` output.)
//! Triangles are counter-clockwise when seen from the front (outside).

pub mod assemble;
pub mod cmesh;
pub mod locomotion;
pub mod raster;

pub use assemble::{CharacterSpec, ItemSpec, NpcSpec};
pub use locomotion::{Locomotion, anim_set_for};

use glam::{Mat4, Vec3};
use sr_anim::{Anim, Rig};
use sr_formats::peg::DecodedTexture;
use sr_formats::vpp::PackSet;
use sr_tables::TableSet;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not found: {0}")]
    NotFound(String),
    #[error("parse {0}: {1}")]
    Parse(String, String),
    #[error("table: {0}")]
    Table(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// GPU vertex (52 bytes, `#[repr(C)]`, Pod):
/// `@location(0) position: vec3<f32>` (offset 0, Float32x3),
/// `@location(1) normal: vec3<f32>` (12, Float32x3),
/// `@location(2) uv: vec2<f32>` (24, Float32x2; V not flipped, values may wrap),
/// `@location(3) joints: vec4<u32>` (32, Uint8x4; indices into the rig's bones /
/// the palette), `@location(4) weights: vec4<f32>` (36, Float32x4; sum 1).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct SkinnedVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub joints: [u8; 4],
    pub weights: [f32; 4],
}

impl SkinnedVertex {
    pub const STRIDE: usize = 52;
    /// (shader location, byte offset, format name) for building a vertex layout.
    pub const ATTRIBUTES: [(u32, usize, &'static str); 5] = [
        (0, 0, "Float32x3"),
        (1, 12, "Float32x3"),
        (2, 24, "Float32x2"),
        (3, 32, "Uint8x4"),
        (4, 36, "Float32x4"),
    ];

    /// CPU skinning of the position and normal with a palette from [`Character::pose`].
    pub fn skin(&self, palette: &[Mat4]) -> (Vec3, Vec3) {
        let mut m = Mat4::ZERO;
        for k in 0..4 {
            let w = self.weights[k];
            if w > 0.0 {
                let bone = palette.get(self.joints[k] as usize).copied().unwrap_or(Mat4::IDENTITY);
                m += bone * w;
            }
        }
        let p = m.transform_point3(Vec3::from(self.position));
        let n = m.transform_vector3(Vec3::from(self.normal)).normalize_or_zero();
        (p, n)
    }
}

/// How a material is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaterialKind {
    /// Diffuse texture (or white) times tint.
    Opaque,
    /// Hair cards: grain texture tinted by `tint`, alpha = opacity texture
    /// brightness (alpha-test at ~0.5 or blend).
    Hair,
    /// Head hair items (htop/heyeb/hsbur/hbear/hmust) with a channel-packed
    /// `*_DSA` texture: blue = coverage (discard below 0.5), red = strand detail;
    /// colour = tint * (0.4 + 0.8 * red). Channel meaning guessed by eye.
    AlphaTest,
    /// Engine default material with no textures (never referenced by drawn ranges).
    Hidden,
}

#[derive(Clone, Debug)]
pub struct PartMaterial {
    /// Lowercase CRC-32 of the material name.
    pub id: u32,
    pub shader: u32,
    pub kind: MaterialKind,
    pub diffuse: Option<String>,
    pub opacity: Option<String>,
    /// Linear multiplier for the diffuse colour (RGB, A = 1).
    pub tint: [f32; 4],
    /// face117: retail skin specular map (`*_specular.tga`, e.g. pc_head_specular), None = no spec.
    pub spec: Option<String>,
    /// face117: retail skin subsurface map (`*_subsurf.tga`), None = plain lambert.
    pub subsurf: Option<String>,
    /// rend151 LENS151: retail env-glass shader 0xfcae7df7 constants (glass colour 0x5bdfabb1 rgb, reflection amount
    /// 0x4945268e in w); None = not that shader or no reflection (cs_lc_gangcar windshield: amount 0).
    pub glass151: Option<[f32; 4]>,
    /// vis153 GLASS153 (#282): untextured material that carries the retail glass colour constant 0x5bdfabb1 under another
    /// shader than 0xfcae7df7 (cs4drstd_vk window material 7e8b5ae5 = shader 0xee1bd219, the same material the gangcar
    /// draws with 0xfcae7df7). true = draw as vehicle glass (else it went Opaque = solid white windows in vk01_kidnapper).
    pub glass153: bool, // vis153
}

/// A triangle-list range of a part drawn with one material.
#[derive(Clone, Copy, Debug)]
pub struct Draw {
    pub first: u32,
    pub count: u32,
    pub material: usize,
}

/// One cmesh of the character (body, an item, hair ...).
#[derive(Clone, Debug)]
pub struct Part {
    /// Mesh file, e.g. `cunds_tshirt_th.cmesh_xbox2`.
    pub mesh: String,
    /// The part's own texture pack, e.g. `cunds_tshirt_th.peg_xbox2`.
    pub peg: String,
    pub vertices: Vec<SkinnedVertex>,
    /// Triangle list, counter-clockwise front faces.
    pub indices: Vec<u32>,
    pub draws: Vec<Draw>,
    pub materials: Vec<PartMaterial>,
    /// How many of the mesh's bone slots differ from the rig order (joints are
    /// already remapped to rig indices).
    pub remapped_bones: usize,
    /// Mesh bone hashes not found in the rig (kept at their index).
    pub unmatched_bones: usize,
    /// app143: tattoo (Decal_Map_2) UV per vertex; filled for `pc_body` only.
    pub decal_uv: Vec<[f32; 2]>,
}

#[derive(Clone, Debug)]
pub struct Character {
    pub name: String,
    pub rig_name: String,
    pub rig: Rig,
    /// Animation set prefix from character.xtbl (`GML1`, `PML1`, `PFL1` ...).
    pub anim_set: String,
    pub parts: Vec<Part>,
    /// recruit167: Name of the model variant an NPC was built with (`White Ho`, `black` ...), None for the player / no table.
    pub variant: Option<String>,
}

impl Character {
    /// Builds a character by name: `"player"` (default outfit), a character.xtbl
    /// name such as `"VK_X_M_Thug1-01"` (first variant), or `"<name>#<variant>"`
    /// (variant by name, e.g. `"PD_X_M_GenericYoung-01#black"`, or index `#2`).
    pub fn assemble(assets: &Assets, preset: &str) -> Result<Character> {
        assemble::assemble_preset(assets, preset)
    }

    /// Skinning palette (one matrix per rig bone) for `anim` at `t` seconds
    /// (clamped; loop with `t % anim.duration()`), in engine space.
    pub fn pose(&self, anim: &Anim, t: f32) -> Vec<Mat4> {
        sr_anim::mesh_skinning_matrices(&self.rig, &anim.sample(&self.rig, t))
    }

    /// Palette from model-space bone matrices in rig space (e.g. a blend of two
    /// `Anim::sample` results), in engine space.
    pub fn palette_from_global(&self, global: &[Mat4]) -> Vec<Mat4> {
        sr_anim::mesh_skinning_matrices(&self.rig, global)
    }

    /// Palette of the bind pose (all identity).
    pub fn bind_palette(&self) -> Vec<Mat4> {
        vec![Mat4::IDENTITY; self.rig.bones.len()]
    }

    /// Every distinct texture name the character needs.
    pub fn texture_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for p in &self.parts {
            for m in &p.materials {
                for n in [&m.diffuse, &m.opacity, &m.spec, &m.subsurf].into_iter().flatten() { // face117: + spec / subsurf
                    if !names.iter().any(|x| x.eq_ignore_ascii_case(n)) {
                        names.push(n.clone());
                    }
                }
            }
        }
        names
    }

    /// Decodes every texture the character uses, searching each part's own peg
    /// first, then the other parts' pegs, then `Assets::extra_pegs`.
    /// Keys are lowercase texture names. Missing names are simply absent.
    pub fn load_textures(&self, assets: &Assets) -> HashMap<String, Arc<DecodedTexture>> {
        let mut pegs: Vec<String> = self.parts.iter().map(|p| p.peg.clone()).collect();
        pegs.extend(assets.extra_pegs.iter().cloned());
        let mut out = HashMap::new();
        for name in self.texture_names() {
            if let Some(t) = assets.texture(&pegs, &name) {
                out.insert(name.to_ascii_lowercase(), t);
            }
        }
        out
    }

    /// Model-space bounds of the bind pose.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for p in &self.parts {
            for v in &p.vertices {
                lo = lo.min(Vec3::from(v.position));
                hi = hi.max(Vec3::from(v.position));
            }
        }
        (lo, hi)
    }
}

/// mods176: a mod's replacement for a texture (None = the game's own). Set once at startup by the game executable.
static OVERRIDE176: std::sync::OnceLock<fn(&str) -> Option<Arc<DecodedTexture>>> = std::sync::OnceLock::new();
pub fn set_texture_hook176(f: fn(&str) -> Option<Arc<DecodedTexture>>) {
    let _ = OVERRIDE176.set(f);
}

/// Packfile access with caches for rigs, clips and decoded textures.
pub struct Assets {
    pub packs: Arc<PackSet>,
    pub tables: TableSet,
    /// Texture packs searched after a character's own pegs.
    pub extra_pegs: Vec<String>,
    pegs: Mutex<HashMap<String, Option<Arc<Vec<u8>>>>>,
    textures: Mutex<HashMap<String, Option<Arc<DecodedTexture>>>>,
}

impl Assets {
    /// `$SR1_PACKFILES` (or `./packfiles`).
    pub fn open_default() -> Result<Self> {
        let packs = PackSet::open_default().map_err(|e| Error::NotFound(format!("packfiles: {e}")))?;
        Ok(Self::from_packset(Arc::new(packs)))
    }

    pub fn from_packset(packs: Arc<PackSet>) -> Self {
        Self {
            tables: TableSet::from_packset(packs.clone()),
            packs,
            extra_pegs: vec!["always_loaded.peg_xbox2".into(), "pc_body.peg_xbox2".into()],
            pegs: Mutex::new(HashMap::new()),
            textures: Mutex::new(HashMap::new()),
        }
    }

    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        self.packs.read(name).map_err(|e| Error::NotFound(format!("{name}: {e}")))
    }

    pub fn exists(&self, name: &str) -> bool {
        self.packs.contains(name)
    }

    /// Rig by table name (`PC.rigx`, `pc.rig_xbox2` or `pc`).
    pub fn rig(&self, name: &str) -> Result<Rig> {
        let file = xbox_name(name, "rig_xbox2");
        Rig::parse(&self.read(&file)?).map_err(|e| Error::Parse(file, e.to_string()))
    }

    /// Clip by name (`gml1_bs_walk` or with `.anim_xbox2`).
    pub fn anim(&self, name: &str) -> Result<Anim> {
        let file = xbox_name(name, "anim_xbox2");
        Anim::parse(&self.read(&file)?).map_err(|e| Error::Parse(file, e.to_string()))
    }

    fn peg(&self, name: &str) -> Option<Arc<Vec<u8>>> {
        let key = name.to_ascii_lowercase();
        let mut cache = self.pegs.lock().ok()?;
        cache.entry(key).or_insert_with(|| self.packs.read(name).ok().map(Arc::new)).clone()
    }

    /// Decodes texture `name` (e.g. `pc_head_diffuse.tga`) from the first peg in
    /// `pegs` that has it. Cached by name.
    pub fn texture(&self, pegs: &[String], name: &str) -> Option<Arc<DecodedTexture>> {
        if let Some(t) = OVERRIDE176.get().and_then(|f| f(name)) {
            return Some(t); // mods176: a mod's PNG (people, cars, weapons)
        }
        let key = name.to_ascii_lowercase();
        if let Some(t) = self.textures.lock().ok()?.get(&key) {
            return t.clone();
        }
        let stem = key.rsplit_once('.').map_or(key.as_str(), |(s, _)| s).to_string();
        let mut found = None;
        'search: for peg in pegs {
            let Some(bytes) = self.peg(peg) else { continue };
            let Ok(entries) = sr_formats::peg::entries(&bytes) else { continue };
            for e in &entries {
                let en = e.name.to_ascii_lowercase();
                let es = en.rsplit_once('.').map_or(en.as_str(), |(s, _)| s);
                if en == key || es == stem {
                    if let Ok(t) = sr_formats::peg::decode(&bytes, e) {
                        found = Some(Arc::new(t));
                        break 'search;
                    }
                }
            }
        }
        if let Ok(mut c) = self.textures.lock() {
            c.insert(key, found.clone());
        }
        found
    }
}

/// `PC.rigx` -> `pc.rig_xbox2`, `foo.cmeshx` -> `foo.cmesh_xbox2`, `bar` -> `bar.<ext>`.
pub fn xbox_name(name: &str, ext: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    let stem = match lower.rsplit_once('.') {
        Some((s, e)) if e.ends_with('x') || e.ends_with("xbox2") => s.to_string(),
        _ => lower,
    };
    format!("{stem}.{ext}")
}

impl Assets {
    /// First existing clip for `state` in `anim_set` (see [`anim_set_for`]):
    /// (clip name, clip).
    pub fn locomotion_clip(&self, anim_set: &str, state: Locomotion) -> Result<(String, Anim)> {
        // people14: own-set guesses first, then the skeleton-set table chain (Parent_Skeleton,
        // e.g. PFL1_High_Heels -> PFL1, which has no own clips and used to walk like GML1),
        // then the gml1 fallback.
        let cands = anim_set_for(anim_set, state);
        let own = format!("{}_", anim_set.trim().to_ascii_lowercase());
        let table = self.locomotion_variants(anim_set, state);
        let ordered = cands.iter().filter(|n| n.starts_with(&own)).chain(table.first()).chain(cands.iter());
        for name in ordered {
            if self.exists(&xbox_name(name, "anim_xbox2")) {
                return Ok((name.clone(), self.anim(name)?));
            }
        }
        Err(Error::NotFound(format!("{anim_set}: no clip for {state:?}")))
    }

    /// people14: bare-handed clips the retail skeleton-set table (`<anim_set>.xtbl`, following
    /// `Parent_Skeleton`) lists for `state`: Walk = "walk" + "walk variant N", Idle = "stand" +
    /// "stand b/c/d". Main clip first, duplicates and missing clips dropped, "XXX" (cut) states
    /// skipped. Empty when the set has no table or no such state.
    pub fn locomotion_variants(&self, anim_set: &str, state: Locomotion) -> Vec<String> {
        let want = |id: &str| -> bool {
            let id = id.trim().to_ascii_lowercase();
            if id.contains("xxx") {
                return false;
            }
            match state {
                Locomotion::Walk => id == "walk" || id.starts_with("walk variant"),
                Locomotion::Idle => id == "stand" || (id.starts_with("stand ") && id.len() == 7),
                Locomotion::Run => id == "run",
                _ => false,
            }
        };
        fn visit(e: &sr_tables::Element, want: &dyn Fn(&str) -> bool, out: &mut Vec<(bool, String)>) {
            if e.name.eq_ignore_ascii_case("State") {
                if let (Some(id), Some(f)) = (e.text_at("ID"), e.text_at("Animation/Filename")) {
                    let clip = f.trim().trim_end_matches(".animx").trim_end_matches(".ANIMX").to_ascii_lowercase();
                    if want(id) && clip.contains("_bs_") {
                        out.push((id.trim().eq_ignore_ascii_case("walk") || id.trim().eq_ignore_ascii_case("stand") || id.trim().eq_ignore_ascii_case("run"), clip));
                    }
                }
                return;
            }
            for c in &e.children {
                visit(c, want, out);
            }
        }
        let mut set = anim_set.trim().to_string();
        let mut seen: Vec<String> = Vec::new();
        while !set.is_empty() && seen.len() < 8 && !seen.iter().any(|s| s.eq_ignore_ascii_case(&set)) {
            seen.push(set.clone());
            let Ok(t) = self.tables.get(&set) else { break };
            let Some(rec) = t.records().first() else { break };
            let mut found = Vec::new();
            visit(rec, &want, &mut found);
            // main state first, then the variants in table order
            found.sort_by_key(|(main, _)| !*main);
            let mut out: Vec<String> = Vec::new();
            for (_, c) in found {
                if !out.contains(&c) && self.exists(&xbox_name(&c, "anim_xbox2")) {
                    out.push(c);
                }
            }
            if !out.is_empty() {
                return out;
            }
            set = rec.text_at("Parent_Skeleton").unwrap_or("").trim().to_string();
        }
        Vec::new()
    }
}
