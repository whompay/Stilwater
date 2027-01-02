// SPDX-License-Identifier: Apache-2.0
//! creator6: the Saints Row 1 PLAYER CREATION screen, rebuilt from the game's
//! own tables.
//!
//! Structure (VERIFIED from `US_Strings.txt` + `player_creation.xtbl`):
//! tabs `PRESETS HEAD EYES HAIR BODY SKIN QUIT` (PLAYER_CREATION_MENU_1..7),
//! switched with the triggers (here Q / E). HEAD lists the morph sets
//! Face Scaling, Brow, Nose, Mouth, Jaws, Cheeks, Ears; selecting one (A /
//! Enter) shows its BASIC sliders, A again toggles ADVANCED. X (here R)
//! randomizes, Y (here Y) starts the game, the right stick (here Z/C or right
//! mouse drag, wheel) rotates / zooms. Each morph set carries its own camera
//! (`Creation_Interface`: distance, angle, offset, rotation).
//!
//! How a choice reaches the body (VERIFIED against the data):
//! * a slider value v in [0,1] drives each of its `Morph_Key` targets with the
//!   weight clamp((v - Nill_Value) / (Full_Value - Nill_Value), 0, 1); the
//!   target name's `volition_crc` is the hash stored in `pc_body_pc.morph`
//!   (132 face targets + muscle + fat) and in every head item's `_pc.morph`
//!   (hair, brows, beards, eyes follow the face). Hair length = target
//!   `length` of the htop banks.
//! * hair / eyebrows / sideburns / mustache / beard = customization_items.xtbl
//!   meshes (CUST_WEAR_NORMAL) limited to the names in
//!   player_creation_hair.xtbl; hair colour = that table's per-style colour
//!   (Diffuse RGB x Diffuse_Map_Lum), else player_creation_hair_color.xtbl.
//! * eye colour = pc_eyeballs material variant (eyes_blue ...).
//! * skin Saturation / Luminosity = shader values Diffuse_Map_Saturation /
//!   Diffuse_Map_Luminosity (0..2) on the skin materials; applied here to the
//!   decoded skin textures (formula GUESSED).
//! * presets = player_presets.xtbl (morph grid, hair, length, colour, eyes).
//!
//! GUESSED: the screen's pixel layout / colours, keyboard bindings, the skin
//! tone each race preset starts with (the preset table has none), the head
//! height used as the camera's reference point, the creator FOV.

use glam::Vec3;
use sr_character::{Assets, Character, CharacterSpec, ItemSpec, MaterialKind};
use sr_tables::{Element, TableSet};
use sr_ui::{Align, FontAtlas, UiQuad};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

const SAVE_VERSION: u32 = 3;
const DEFAULT_PRESET: &str = "white1";
/// Slider name of the hair length morph (Morph_Set "Hair", type none).
const HAIR_LENGTH: &str = "Hair";
/// Head items whose meshes follow the face morphs and take the hair colour.
const HEAD_PREFIXES: [&str; 5] = ["htop", "heyeb", "hsbur", "hbear", "hmust"];
/// Head reference height above the feet for the creator cameras (GUESSED:
/// pc_body is ~1.78 m tall, eyes at ~1.68 m).
const HEAD_Y: f32 = 1.64;
/// Creator camera vertical field of view in degrees (GUESSED).
pub const CREATOR_FOV: f32 = 35.0; // creator11: 40 drew the body ~15% smaller than the retail PRESETS frame
/// Skin sliders a race preset starts with (GUESSED: player_presets.xtbl has
/// no skin entries; the skin materials only have Saturation / Luminosity).
const RACE_SKIN: [(&str, f32, f32); 4] =
    [("white1", 0.5, 0.5), ("black1", 0.62, 0.17), ("hispanic1", 0.55, 0.38), ("asian1", 0.47, 0.45)];

// ---------------------------------------------------------------- errors

#[derive(Debug, thiserror::Error)]
pub enum CreatorError {
    #[error("creator table: {0}")]
    Table(String),
    #[error("creator save: {0}")]
    Save(String),
    #[error("character: {0}")]
    Character(String),
}

// ---------------------------------------------------------------- catalog

/// Morph slider kind (`<Type>` in player_creation.xtbl).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliderKind {
    Basic,
    Advanced,
    /// Not listed (hair length; shown by the HAIR tab when the style allows it).
    Hidden,
}

#[derive(Debug, Clone)]
pub struct MorphKey {
    pub name: String,
    pub hash: u32,
    pub full: f32,
    pub nill: f32,
    pub full_shader: f32,
    pub nill_shader: f32,
    pub variable: Option<String>,
}

impl MorphKey {
    /// Target weight for slider value `v`.
    pub fn weight(&self, v: f32) -> f32 {
        let d = self.full - self.nill;
        if d.abs() < 1e-6 {
            return 0.0;
        }
        ((v - self.nill) / d).clamp(0.0, 1.0)
    }
}

#[derive(Debug, Clone)]
pub struct MorphDefinition {
    pub name: String,
    pub display: String,
    /// Morph set (`Face_Scale`, `Brow` ...).
    pub category: String,
    pub initial: f32,
    pub kind: SliderKind,
    pub keys: Vec<MorphKey>,
}

/// `Creation_Interface` of a morph set / `Camera_Settings` of a category.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraSpec {
    pub distance: f32,
    /// Elevation in radians.
    pub angle: f32,
    pub offset_y: f32,
    /// Yaw around the body in radians (4.5 = the ear in profile).
    pub rotation: f32,
}

#[derive(Debug, Clone)]
pub struct MorphSet {
    pub name: String,
    pub display: String,
    pub camera: Option<CameraSpec>,
    /// Indices into `CreatorCatalog::morphs`.
    pub morphs: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub name: String,
    pub display: String,
    pub mesh: Option<String>,
    pub variant: Option<String>,
    pub category: String,
}

#[derive(Debug, Clone)]
pub struct Preset {
    pub name: String,
    pub display: String,
    pub values: Vec<(String, f32)>,
    pub hair: String,
    pub hair_length: f32,
    pub hair_colour: String,
    pub eye_variant: String,
}

#[derive(Debug, Clone)]
pub struct HairColour {
    pub name: String,
    pub display_key: String,
    pub display: String,
    /// Linear tint (Diffuse RGB / 255 x Diffuse_Map_Lum).
    pub tint: [f32; 3],
}

#[derive(Debug, Clone)]
pub struct HairStyle {
    pub choice: Choice,
    pub length_slider: bool,
    /// Per-style palette (display key -> tint), from player_creation_hair.xtbl.
    pub colours: HashMap<String, [f32; 3]>,
}

#[derive(Debug, Clone, Default)]
pub struct CreatorCatalog {
    pub sets: Vec<MorphSet>,
    pub morphs: Vec<MorphDefinition>,
    pub presets: Vec<Choice>,
    pub preset_data: Vec<Preset>,
    /// Head hair styles (first entry = None).
    pub hair: Vec<HairStyle>,
    pub eyebrows: Vec<Choice>,
    pub sideburns: Vec<Choice>,
    pub mustaches: Vec<Choice>,
    pub beards: Vec<Choice>,
    pub hair_colours: Vec<HairColour>,
    pub eye_colours: Vec<Choice>,
    strings: HashMap<String, String>,
}

fn crc(s: &str) -> u32 {
    sr_character::assemble::morph_hash(s)
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| *c != '\'').collect::<String>().trim().to_ascii_lowercase()
}

/// "PLAYER_MORPH_FACE_WIDTH_TEXT" -> "Face Width" (when a string is missing).
fn prettify(key: &str) -> String {
    let k = key.trim_end_matches("_TEXT");
    let k = ["PLAYER_MORPH_", "CUST_ITEM_", "HAIR_COLOR_", "PLAYER_CREATION_PRESET_", "CUST_CAT_HAIR_", "CUST_CAT_"]
        .iter()
        .fold(k, |k, p| k.strip_prefix(p).unwrap_or(k));
    k.split(['_', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let w = w.to_ascii_lowercase();
            let mut c = w.chars();
            c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_strings(bytes: &[u8]) -> HashMap<String, String> {
    let text = if bytes.starts_with(&[0xff, 0xfe]) {
        let u: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&u)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim_end_matches('\r').replace("\\n", "\n")))
        .collect()
}

fn f(e: &Element, p: &str, d: f32) -> f32 {
    e.f32_at(p).unwrap_or(d)
}

fn camera_of(e: Option<&Element>) -> Option<CameraSpec> {
    let e = e?;
    let c = CameraSpec {
        distance: f(e, "Distance", 0.0),
        angle: f(e, "Angle", 0.0),
        offset_y: f(e, "Offset/Y", 0.0),
        rotation: f(e, "Rotation", 0.0),
    };
    (c.distance > 0.0).then_some(c)
}

fn mesh_stem(m: &str) -> String {
    let m = m.to_ascii_lowercase();
    m.strip_suffix(".cmeshx").or_else(|| m.strip_suffix(".cmesh_xbox2")).unwrap_or(&m).to_string()
}

impl CreatorCatalog {
    pub fn from_tables(tables: &TableSet) -> Result<Self, CreatorError> {
        Self::build(tables, None)
    }

    fn build(tables: &TableSet, strings: Option<&[u8]>) -> Result<Self, CreatorError> {
        let t = |n: &str| tables.get(n).map_err(|e| CreatorError::Table(format!("{n}: {e}")));
        let mut c = Self { strings: strings.map(parse_strings).unwrap_or_default(), ..Default::default() };

        // Morph sets / sliders.
        for set in t("player_creation")?.records().iter().filter(|r| r.name == "Morph_Set") {
            let name = set.text_at("Name").unwrap_or("").to_string();
            let mut ms = MorphSet {
                display: c.text(set.text_at("DisplayName").unwrap_or(&name)),
                name: name.clone(),
                camera: camera_of(set.path("Creation_Interface")),
                morphs: Vec::new(),
            };
            for mi in set.path("Morph_Infos").into_iter().flat_map(|m| m.children_named("Morph_Info")) {
                let kind = match mi.text_at("Type").unwrap_or("basic").to_ascii_lowercase().as_str() {
                    "advanced" => SliderKind::Advanced,
                    "none" => SliderKind::Hidden,
                    _ => SliderKind::Basic,
                };
                let keys = mi
                    .path("Morph_Keys")
                    .into_iter()
                    .flat_map(|k| k.children_named("Morph_Key"))
                    .map(|k| {
                        let n = k.text_at("Name").unwrap_or("").to_string();
                        MorphKey {
                            hash: crc(&n),
                            name: n,
                            full: f(k, "Full_Value", 1.0),
                            nill: f(k, "Nill_Value", 0.0),
                            full_shader: f(k, "Full_Shader_Value/X", 0.0),
                            nill_shader: f(k, "Nill_Shader_Value/X", 0.0),
                            variable: k.text_at("Variable_Name").map(str::to_string),
                        }
                    })
                    .collect();
                let mname = mi.text_at("Name").unwrap_or("").to_string();
                ms.morphs.push(c.morphs.len());
                c.morphs.push(MorphDefinition {
                    display: c.text(mi.text_at("DisplayName").unwrap_or(&mname)),
                    name: mname,
                    category: name.clone(),
                    initial: f(mi, "Initial_Value", 0.5),
                    kind,
                    keys,
                });
            }
            c.sets.push(ms);
        }
        if c.morphs.is_empty() {
            return Err(CreatorError::Table("player_creation has no Morph_Info records".into()));
        }

        // Presets.
        if let Ok(p) = t("player_presets") {
            for r in p.records() {
                let name = r.text_at("Name").unwrap_or("").to_string();
                let display = c.text(r.text_at("DisplayName").unwrap_or(&name));
                let values = r
                    .path("Preset_Grid")
                    .into_iter()
                    .flat_map(|g| g.children.iter())
                    .filter_map(|e| Some((e.text_at("Morph_Name")?.to_string(), e.f32_at("Value")?)))
                    .collect();
                c.presets.push(Choice { name: name.clone(), display: display.clone(), mesh: None, variant: None, category: "Preset".into() });
                c.preset_data.push(Preset {
                    name,
                    display,
                    values,
                    hair: r.text_at("Hair").unwrap_or("").to_string(),
                    hair_length: f(r, "Hair_Length", 0.5),
                    hair_colour: r.text_at("Hair_Color").unwrap_or("Black").to_string(),
                    eye_variant: r.text_at("Eye_Variant").unwrap_or("eyes_brown").to_string(),
                });
            }
        }

        // Global hair palette.
        if let Ok(hc) = t("player_creation_hair_color") {
            for g in hc.records() {
                for e in g.path("Hair_Color_Grid").into_iter().flat_map(|g| g.children_named("Hair_Color")) {
                    let key = e.text_at("Display_Name").unwrap_or("").to_string();
                    let lum = f(e, "Diffuse_Map_Lum", 1.0);
                    let rgb = [f(e, "Diffuse/X", 60.0), f(e, "Diffuse/Y", 50.0), f(e, "Diffuse/Z", 40.0)];
                    c.hair_colours.push(HairColour {
                        name: e.text_at("Name").map(str::to_string).unwrap_or_else(|| prettify(&key)),
                        display: c.text(&key),
                        display_key: key,
                        tint: rgb.map(|v| v / 255.0 * lum),
                    });
                }
            }
        }

        // Which hair / facial hair items the creator offers, with per-style colours.
        let mut offered: Vec<(String, HashMap<String, [f32; 3]>)> = Vec::new();
        if let Ok(h) = t("player_creation_hair") {
            for g in h.records() {
                for e in g.path("Hair_Grid").into_iter().flat_map(|g| g.children_named("Hair_Element")) {
                    let n = e.text_at("Hair").unwrap_or("").to_string();
                    let cols = e
                        .path("Hair_Color_Grid")
                        .into_iter()
                        .flat_map(|g| g.children_named("Hair_Color"))
                        .filter_map(|hc| {
                            let lum = f(hc, "Diffuse_Map_Lum", 1.0);
                            let rgb = [f(hc, "Diffuse/X", 60.0), f(hc, "Diffuse/Y", 50.0), f(hc, "Diffuse/Z", 40.0)];
                            Some((hc.text_at("Display_Name")?.to_string(), rgb.map(|v| v / 255.0 * lum)))
                        })
                        .collect();
                    offered.push((norm(&n), cols));
                }
            }
        }
        let none_text = c.text("HAIR_CAT_NONE");
        let none = |cat: &str| Choice { name: String::new(), display: none_text.clone(), mesh: None, variant: None, category: cat.into() };
        c.hair.push(HairStyle { choice: none("Hair"), length_slider: false, colours: HashMap::new() });
        c.eyebrows.push(none("Eyebrows"));
        c.sideburns.push(none("Sideburns"));
        c.mustaches.push(none("Mustache"));
        c.beards.push(none("Beard"));
        let items = t("customization_items")?;
        let mut found: Vec<(usize, String, Choice, bool)> = Vec::new();
        for r in items.records() {
            let cat = r.text_at("Category").unwrap_or("").to_string();
            let name = r.text_at("Name").unwrap_or("").to_string();
            if cat == "Eyes" {
                for v in r.path("Variants").into_iter().flat_map(|v| v.children_named("Variant")) {
                    let var = v.text_at("Variant_Name").unwrap_or("").to_string();
                    let disp = match v.text_at("Name") {
                        Some(k) if c.strings.contains_key(k) => c.text(k),
                        _ => var.strip_prefix("eyes_").map(prettify).unwrap_or_else(|| prettify(&var)),
                    };
                    c.eye_colours.push(Choice { name: var.clone(), display: disp, mesh: Some("pc_eyeballs".into()), variant: Some(var), category: cat.clone() });
                }
                continue;
            }
            if !["Hair", "Eyebrows", "Sideburns", "Mustache", "Beard"].contains(&cat.as_str()) {
                continue;
            }
            let order = offered.iter().position(|(n, _)| *n == norm(&name));
            // eyebrows 1 is the default player's brows (heyeb_e) even though
            // the creation table does not list it.
            let order = match order {
                Some(o) => o,
                None if norm(&name) == "eyebrows 1" => usize::MAX - 1,
                None => continue,
            };
            let Some(mesh) = r
                .path("Wear_Options")
                .into_iter()
                .flat_map(|w| w.children_named("Wear_Option"))
                .find(|w| w.text_at("Name") == Some("CUST_WEAR_NORMAL"))
                .and_then(|w| w.text_at("Mesh_Name"))
                .map(mesh_stem)
            else {
                continue;
            };
            let length = r.list_at("Flags", "Flag").iter().any(|f| f.eq_ignore_ascii_case("use hair length slider"));
            let display = c.text(r.text_at("DisplayName").unwrap_or(&name));
            found.push((order, cat.clone(), Choice { name, display, mesh: Some(mesh), variant: None, category: cat }, length));
        }
        found.sort_by_key(|x| x.0);
        log::info!("hair22: head items {:?}", found.iter().map(|f| format!("{}:{}={}", f.1, f.2.name, f.2.mesh.clone().unwrap_or_default())).collect::<Vec<_>>()); // hair22
        for (order, cat, ch, length) in found {
            match cat.as_str() {
                "Hair" => {
                    let colours = offered.get(order).map(|o| o.1.clone()).unwrap_or_default();
                    c.hair.push(HairStyle { choice: ch, length_slider: length, colours });
                }
                "Eyebrows" => c.eyebrows.push(ch),
                "Sideburns" => c.sideburns.push(ch),
                "Mustache" => c.mustaches.push(ch),
                _ => c.beards.push(ch),
            }
        }
        if c.eye_colours.is_empty() {
            c.eye_colours.push(Choice { name: "eyes_brown".into(), display: "Brown".into(), mesh: Some("pc_eyeballs".into()), variant: Some("eyes_brown".into()), category: "Eyes".into() });
        }
        crate::fem157::add_sliders(&mut c); // fem157: female BODY sliders
        Ok(c)
    }

    /// Localized string (US_Strings.txt), else a readable form of the key.
    pub fn text(&self, key: &str) -> String {
        self.strings.get(key).cloned().unwrap_or_else(|| prettify(key))
    }

    pub fn slider(&self, name: &str) -> Option<&MorphDefinition> {
        self.morphs.iter().find(|m| m.name.eq_ignore_ascii_case(name))
    }

    pub fn set(&self, name: &str) -> Option<&MorphSet> {
        self.sets.iter().find(|s| s.name.eq_ignore_ascii_case(name))
    }

    pub fn preset(&self, name: &str) -> Option<&Preset> {
        self.preset_data.iter().find(|p| p.name.eq_ignore_ascii_case(name))
    }

    pub fn hair_style(&self, name: &str) -> Option<&HairStyle> {
        let name = norm(name);
        self.hair.iter().find(|h| norm(&h.choice.name) == name)
    }

    fn use_imported_hair(&mut self, styles: &[(String, String)]) {
        self.hair.extend(styles.iter().map(|(name, display)| HairStyle {
            choice: Choice { name: format!("sr2:{name}"), display: format!("{display} (SR2)"), mesh: None, variant: None, category: "Hair".into() },
            length_slider: false,
            colours: HashMap::new(),
        }));
    }

    /// The default look: white1 preset over the table's initial values.
    pub fn defaults(&self) -> PlayerLook {
        let mut l = PlayerLook::default();
        l.apply_preset(DEFAULT_PRESET, self);
        l
    }

    /// Hair tint for the look's style and colour.
    pub fn hair_tint(&self, look: &PlayerLook) -> [f32; 3] {
        let col = self.hair_colours.iter().find(|c| c.name.eq_ignore_ascii_case(&look.hair_colour));
        let style = self.hair_style(&look.hair);
        match (col, style) {
            (Some(c), Some(s)) => s.colours.get(&c.display_key).copied().unwrap_or(c.tint),
            (Some(c), None) => c.tint,
            _ => [0.23, 0.2, 0.16],
        }
    }

    /// Morph target weights (target hash, weight) for a look.
    pub fn morph_weights(&self, look: &PlayerLook) -> Vec<(u32, f32)> {
        // creator11 (s11-creator_morph): coalesce repeated target hashes (sr-character takes the first match)
        let mut out: BTreeMap<u32, f32> = BTreeMap::new();
        for m in &self.morphs {
            if m.keys.iter().any(|k| k.variable.is_some()) {
                continue; // shader sliders (skin)
            }
            let v = look.value(m);
            for k in &m.keys {
                *out.entry(k.hash).or_default() += k.weight(v);
            }
        }
        out.into_iter().collect()
    }

    /// Shader value of a skin slider (Diffuse_Map_Saturation / _Luminosity).
    pub fn shader_value(&self, look: &PlayerLook, variable: &str) -> f32 {
        for m in &self.morphs {
            if let Some(k) = m.keys.iter().find(|k| k.variable.as_deref().is_some_and(|v| v.eq_ignore_ascii_case(variable))) {
                let w = k.weight(look.value(m));
                return k.nill_shader + (k.full_shader - k.nill_shader) * w;
            }
        }
        1.0
    }
}

// ---------------------------------------------------------------- shared assets

struct Shared {
    assets: Arc<Assets>,
    catalog: Arc<CreatorCatalog>,
}

fn shared_map() -> &'static Mutex<HashMap<PathBuf, Arc<Shared>>> {
    static S: OnceLock<Mutex<HashMap<PathBuf, Arc<Shared>>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

fn shared(dir: &Path) -> Result<Arc<Shared>, CreatorError> {
    if let Some(s) = shared_map().lock().unwrap().get(dir) {
        return Ok(s.clone());
    }
    let packs = Arc::new(sr_formats::vpp::PackSet::open_dir(dir).map_err(|e| CreatorError::Table(format!("packfiles: {e}")))?);
    let assets = Arc::new(Assets::from_packset(packs));
    let strings = assets.read("US_Strings.txt").ok();
    let catalog = Arc::new(CreatorCatalog::build(&assets.tables, strings.as_deref())?);
    let s = Arc::new(Shared { assets, catalog });
    shared_map().lock().unwrap().insert(dir.to_path_buf(), s.clone());
    Ok(s)
}

/// creator6: packfile assets + creator tables, loaded once per process and
/// shared by the creator and the body rebuild worker.
pub fn shared_assets(dir: &Path) -> Result<(Arc<Assets>, Arc<CreatorCatalog>), CreatorError> {
    shared(dir).map(|s| (s.assets.clone(), s.catalog.clone()))
}

// ---------------------------------------------------------------- the look

/// Race of a preset (player_presets.xtbl names: white1, black1, hispanic1, asian1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Race {
    White,
    Black,
    Hispanic,
    Asian,
}

impl Race {
    pub fn of_preset(p: &str) -> Self {
        let p = p.to_ascii_lowercase();
        if p.starts_with("black") {
            Self::Black
        } else if p.starts_with("hispanic") {
            Self::Hispanic
        } else if p.starts_with("asian") {
            Self::Asian
        } else {
            Self::White
        }
    }
}

/// Everything the creator decides. Stored in saves via `to_text`.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerLook {
    pub preset: String,
    /// Slider values by Morph_Info name (0..1); missing = the table's initial value.
    pub sliders: BTreeMap<String, f32>,
    /// Item names from customization_items.xtbl ("" = none).
    pub hair: String,
    pub hair_colour: String,
    pub eyebrows: String,
    pub sideburns: String,
    pub mustache: String,
    pub beard: String,
    /// pc_eyeballs material variant.
    pub eye_colour: String,
    /// app143: clothes, jewelry and tattoos (worn + owned); the creator never touches them.
    pub wardrobe: crate::store_app143::Wardrobe,
}

impl Default for PlayerLook {
    fn default() -> Self {
        Self {
            preset: DEFAULT_PRESET.into(),
            sliders: BTreeMap::new(),
            hair: "combed forward".into(),
            hair_colour: "Light Brown".into(),
            eyebrows: "eyebrows 1".into(),
            sideburns: String::new(),
            mustache: String::new(),
            beard: String::new(),
            eye_colour: "eyes_blue".into(),
            wardrobe: Default::default(), // app143
        }
    }
}

fn fmt_f(v: f32) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-" { "0".into() } else { s.to_string() }
}

impl PlayerLook {
    pub fn race(&self) -> Race {
        Race::of_preset(&self.preset)
    }

    pub fn value(&self, m: &MorphDefinition) -> f32 {
        self.get(&m.name).unwrap_or(m.initial)
    }

    pub fn get(&self, name: &str) -> Option<f32> {
        self.sliders.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| *v)
    }

    pub fn set(&mut self, name: &str, v: f32) {
        let key = self.sliders.keys().find(|k| k.eq_ignore_ascii_case(name)).cloned().unwrap_or_else(|| name.to_string());
        self.sliders.insert(key, if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.5 });
    }

    /// Start over from a preset (what PRESETS does): every slider back to its
    /// initial value, then the preset's grid, hair, length, colour and eyes.
    pub fn apply_preset(&mut self, name: &str, c: &CreatorCatalog) {
        let Some(p) = c.preset(name).cloned() else { return };
        self.preset = p.name.clone();
        let keep157 = crate::fem157::keep(&self.sliders); // fem157: a preset keeps gender + female body
        self.sliders = c.morphs.iter().map(|m| (m.name.clone(), m.initial)).collect();
        self.sliders.extend(keep157);
        for (k, v) in &p.values {
            self.set(k, *v);
        }
        self.set(HAIR_LENGTH, p.hair_length);
        self.hair = c.hair_style(&p.hair).map(|h| h.choice.name.clone()).unwrap_or_default();
        self.hair_colour = p.hair_colour.clone();
        self.eye_colour = p.eye_variant.clone();
        self.eyebrows = "eyebrows 1".into();
        self.sideburns.clear();
        self.mustache.clear();
        self.beard.clear();
        if let Some((_, sat, lum)) = RACE_SKIN.iter().find(|r| r.0.eq_ignore_ascii_case(&p.name)) {
            self.set("saturation", *sat);
            self.set("luminosity", *lum);
        }
    }

    /// Stable line form (`key=value`), unknown keys ignored when read back.
    pub fn to_text(&self) -> String {
        let mut out = format!("sr1_player_look={SAVE_VERSION}\n");
        for (k, v) in [
            ("preset", &self.preset),
            ("hair", &self.hair),
            ("hair_colour", &self.hair_colour),
            ("eyebrows", &self.eyebrows),
            ("sideburns", &self.sideburns),
            ("mustache", &self.mustache),
            ("beard", &self.beard),
            ("eye_colour", &self.eye_colour),
        ] {
            out.push_str(&format!("{k}={v}\n"));
        }
        for (k, v) in &self.sliders {
            out.push_str(&format!("slider.{k}={}\n", fmt_f(*v)));
        }
        out.push_str(&self.wardrobe.to_text()); // app143
        out
    }

    /// Reads `to_text` output (lines or `;`-separated). Missing keys keep
    /// their defaults.
    pub fn from_text(text: &str) -> Result<Self, CreatorError> {
        let mut l = Self::default();
        l.apply_text(text, None)?;
        Ok(l)
    }

    /// Applies `key=value` pairs; with a catalog, `preset=` first resets the
    /// look to that preset (so `preset=black1;slider.fat=1` works).
    pub fn apply_text(&mut self, text: &str, catalog: Option<&CreatorCatalog>) -> Result<(), CreatorError> {
        for raw in text.split(['\n', ';']) {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                return Err(CreatorError::Save(format!("no '=' in {line:?}")));
            };
            let (k, v) = (k.trim(), v.trim().to_string());
            match k {
                "sr1_player_look" => {
                    if v.parse::<u32>().map_err(|_| CreatorError::Save("bad version".into()))? > SAVE_VERSION {
                        return Err(CreatorError::Save("newer save version".into()));
                    }
                }
                "preset" => match catalog {
                    Some(c) if c.preset(&v).is_some() => self.apply_preset(&v, c),
                    _ => self.preset = v,
                },
                "hair" => self.hair = v,
                "hair_colour" => self.hair_colour = v,
                "eyebrows" => self.eyebrows = v,
                "sideburns" => self.sideburns = v,
                "mustache" => self.mustache = v,
                "beard" => self.beard = v,
                "eye_colour" => self.eye_colour = v,
                _ if k.starts_with("slider.") => {
                    let x: f32 = v.parse().map_err(|_| CreatorError::Save(format!("bad number for {k}")))?;
                    self.set(&k[7..], x);
                }
                // version 2 (adopt1) keys
                "body_muscle" => self.set("muscle", v.parse().unwrap_or(0.75)),
                "body_fat" => self.set("fat", v.parse().unwrap_or(0.15)),
                _ if k.starts_with("morph.") => {
                    if let Ok(x) = v.parse() {
                        self.set(&k[6..], x);
                    }
                }
                _ => {
                    self.wardrobe.read(k, &v); // app143
                }
            }
        }
        Ok(())
    }
}

impl fmt::Display for PlayerLook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} / {} {} / eyes {}", self.preset, self.hair, self.hair_colour, self.eye_colour)
    }
}

// ---------------------------------------------------------------- building the body

/// A texture of the built body (skin textures already toned).
pub struct LookTexture {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

fn item(assets: &Assets, mesh: &str, variant: Option<String>) -> ItemSpec {
    let stem = mesh_stem(mesh);
    let m = format!("{stem}_pc.morph_xbox2");
    ItemSpec { morph: assets.exists(&m).then_some(m), mesh: stem, variant }
}

/// The assembly spec of a look: pc_body + the default outfit
/// (customization_slot_defaults) + the chosen head items, with the morph weights.
pub fn character_spec_for_look(assets: &Assets, look: &PlayerLook, catalog: &CreatorCatalog) -> CharacterSpec {
    let mut spec = sr_character::assemble::player_spec(assets).unwrap_or_default();
    spec.name = "player".into();
    spec.items.retain(|i| {
        let m = i.mesh.to_ascii_lowercase();
        !HEAD_PREFIXES.iter().any(|p| m.starts_with(p)) && !m.starts_with("pc_eyeballs")
    });
    // creator10: the retail creator outfit is customization_default_items.xtbl (black t-shirt, baggy jeans,
    // red sneakers, boxers, socks; VERIFIED on the retail creator frames: black tee), not the
    // customization_slot_defaults jacket.
    // app143: the outfit is what the player wears (default = that table), each piece in the wear option the flags allow.
    let stock = crate::store_app143::on().then(|| crate::store_app143::Stock::of(&assets.tables)).flatten();
    let fill188 = stock.as_ref().and_then(|s| crate::sr2clothes188::absent(s, &look.wardrobe)); // sr2clothes188: SR2 install gone
    let outfit143 = stock.as_ref().map(|s| crate::store_app143::resolve(s, fill188.as_ref().unwrap_or(&look.wardrobe)));
    if let (Some(s), Some(o)) = (&stock, &outfit143) {
        spec.items.retain(|i| i.mesh.to_ascii_lowercase().starts_with("pc_body"));
        spec.items.extend(o.pieces.iter().filter(|p| !s.items[p.item].wears[p.wear].mesh.is_empty()).map(|p| item(assets, &s.items[p.item].wears[p.wear].mesh, Some(p.variant.clone()))));
    } else if let Ok(t) = assets.tables.get("customization_default_items") {
        let outfit: Vec<ItemSpec> = t
            .records()
            .iter()
            .filter_map(|r| r.child("Defaults_List"))
            .flat_map(|l| l.children_named("Default"))
            .filter_map(|d| Some(item(assets, d.text_at("Wear_Option")?, d.text_at("Variant").map(str::to_string))))
            .collect();
        if !outfit.is_empty() {
            spec.items.retain(|i| i.mesh.to_ascii_lowercase().starts_with("pc_body"));
            spec.items.extend(outfit);
        }
    }
    let pick = |list: &[Choice], name: &str| list.iter().find(|c| !c.name.is_empty() && norm(&c.name) == norm(name)).and_then(|c| c.mesh.clone());
    let source = if look.hair.starts_with("sr2:") {
        catalog.preset(&look.preset).map_or("", |p| p.hair.as_str())
    } else {
        &look.hair
    };
    let mut hair = catalog.hair_style(source).and_then(|h| h.choice.mesh.clone());
    // app143: under a hat the retail item has its own flat cut (CUST_WEAR_HAT, Required_Flags HAT ACTIVE).
    if let (Some(s), Some(o)) = (&stock, &outfit143)
        && o.hat(s)
        && let Some(m) = catalog.hair_style(source).and_then(|h| crate::store_app143::hat_hair(s, o, &h.choice.name))
    {
        hair = Some(m);
    }
    for mesh in [
        hair,
        pick(&catalog.eyebrows, &look.eyebrows),
        pick(&catalog.sideburns, &look.sideburns),
        pick(&catalog.mustaches, &look.mustache),
        pick(&catalog.beards, &look.beard),
    ]
    .into_iter()
    .flatten()
    {
        // look24: "shaved sides" mohawk = bald sides in the data (the shell only covers the strip);
        // add the fuzz-sides shell under it (build_look keeps only its fuzz material, at reduced
        // coverage) = short stubble on the shaved sides instead of a bare scalp.
        if look24_stubble() > 0.0 && mesh_stem(&mesh).eq_ignore_ascii_case(STUBBLE_FOR) {
            spec.items.push(item(assets, STUBBLE_MESH, None));
        }
        spec.items.push(item(assets, &mesh, None));
    }
    spec.items.push(item(assets, "pc_eyeballs", Some(look.eye_colour.clone())));
    spec.morph_weights = catalog.morph_weights(look);
    crate::fem157::chest159_weights(look, &mut spec.morph_weights); // body159: male Chest
    spec
}

// look24: stubble under the shaved-sides mohawk (see character_spec_for_look).
const STUBBLE_FOR: &str = "htop_fuzzymohawk";
const STUBBLE_MESH: &str = "htop_fuzzymowhawkb";
const STUBBLE_TEX: &str = "pchai_mowfuzz_dsa";

/// look24: coverage scale of the shaved-sides stubble (STILWATER_LOOK24_STUBBLE, default 0.45, 0 = off).
fn look24_stubble() -> f32 {
    static V: OnceLock<f32> = OnceLock::new();
    *V.get_or_init(|| {
        if std::env::var("STILWATER_LOOK24").as_deref() == Ok("0") {
            return 0.0;
        }
        std::env::var("STILWATER_LOOK24_STUBBLE").ok().and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(0.45).clamp(0.0, 1.0)
    })
}

/// Saturation / luminosity of the skin (shader values 0..2, 1 = as authored).
/// GUESSED formula: grey + (c - grey) * sat, then * lum.
fn tone_skin(rgba: &mut [u8], sat: f32, lum: f32) {
    for p in rgba.chunks_exact_mut(4) {
        let c = [p[0] as f32, p[1] as f32, p[2] as f32];
        let g = c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11;
        for i in 0..3 {
            p[i] = ((g + (c[i] - g) * sat) * lum).clamp(0.0, 255.0) as u8;
        }
    }
}

static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn is_skin_texture(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("pc_body_diffuse") || n.starts_with("pc_head_diffuse")
}

/// creator6: assemble the player for a look (morphs, head items, hair colour,
/// eye colour) and its textures (skin toned).
pub fn build_look(assets: &Assets, catalog: &CreatorCatalog, look: &PlayerLook) -> Result<(Character, Vec<LookTexture>), CreatorError> {
    let spec = character_spec_for_look(assets, look, catalog);
    let mut ch = sr_character::assemble::assemble(assets, &spec).map_err(|e| CreatorError::Character(e.to_string()))?;
    // The palette is authored in display (sRGB) values; the renderer tints in
    // linear space (GUESSED from how "Black" rendered light brown otherwise).
    // look23: with sr_render::look23_tint_srgb() the renderer sRGB-decodes every character
    // tint itself, so the palette value is passed as authored (no double decode).
    let look23 = sr_render::look23_tint_srgb();
    let hair = catalog.hair_tint(look).map(|v| if look23 { v.max(0.0) } else { v.max(0.0).powf(2.2) });
    // look23: the skin materials' Diffuse_Color (1.0, 0.64, 0.5) is the USER's #1 complaint
    // (orange player): decoded it would be (1, 0.37, 0.21). The skin texture already carries
    // the skin tone (creator Saturation/Luminosity tone it), so only a little of the warm
    // colour is kept: tint = 1 + (c - 1) * STILWATER_LOOK23_SKIN (default 0.25).
    let skin_k = if look23 { std::env::var("STILWATER_LOOK23_SKIN").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(if sr_character::assemble::face117() { 0.7 } else { 0.25 }).clamp(0.0, 1.0) } else { 1.0 };
    // face117: 0.7 fitted to retail 07 lit cheek ratios g/r 0.64 b/r 0.47 (VERIFIED px, USER shot) vs ours at 0.25 = 0.76 / 0.68
    // (same white1 preset); the 0.7 itself is a linear-tint estimate, re-measured in job scene12 11564.
    let ch_has_stubble_base = ch.parts.iter().any(|p| p.mesh.to_ascii_lowercase().starts_with(STUBBLE_FOR) && !p.mesh.to_ascii_lowercase().starts_with(STUBBLE_MESH));
    for part in &mut ch.parts {
        let m = part.mesh.to_ascii_lowercase();
        if HEAD_PREFIXES.iter().any(|p| m.starts_with(p)) {
            for mat in &mut part.materials {
                if matches!(mat.kind, MaterialKind::Hair | MaterialKind::AlphaTest) {
                    mat.tint = [hair[0], hair[1], hair[2], 1.0];
                }
            }
        }
        if look24_stubble() > 0.0 && m.starts_with(STUBBLE_MESH) && ch_has_stubble_base {
            // look24: only the fuzz material of the stubble shell (its strip duplicates the mohawk).
            for mat in &mut part.materials {
                if !mat.diffuse.as_deref().is_some_and(|d| d.to_ascii_lowercase().starts_with(STUBBLE_TEX)) {
                    mat.kind = MaterialKind::Hidden;
                }
            }
        }
        if skin_k < 1.0 {
            for mat in &mut part.materials {
                if mat.diffuse.as_deref().is_some_and(is_skin_texture) {
                    for c in &mut mat.tint[..3] {
                        *c = 1.0 + (*c - 1.0) * skin_k;
                    }
                }
            }
        }
    }
    if std::env::var_os("CREATOR6_DEBUG").is_some() || !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        for p in &ch.parts {
            let names: Vec<String> = p.materials.iter().map(|m| format!("{:08x}:{:?}:{}:{:.2?}", m.id, m.kind, m.diffuse.as_deref().unwrap_or("-"), &m.tint[..3])).collect();
            log::info!("creator: part {} materials {}", p.mesh, names.join(" "));
        }
    }
    let sat = catalog.shader_value(look, "Diffuse_Map_Saturation");
    let lum = catalog.shader_value(look, "Diffuse_Map_Luminosity");
    let loaded = ch.load_textures(assets);
    let mut textures = Vec::with_capacity(loaded.len());
    let eye_bake = if look25_eyes() { eye_colour_bake(assets, &ch, &look.eye_colour) } else { None };
    if eye_bake.is_some() {
        // look25: the sclera tint is baked into the texture (see bake_eye), so the material is untinted.
        for part in &mut ch.parts {
            for mat in &mut part.materials {
                if mat.diffuse.as_deref().is_some_and(|d| d.to_ascii_lowercase().starts_with("pceye_d")) {
                    mat.tint = [1.0, 1.0, 1.0, 1.0];
                }
            }
        }
    }
    let mut renamed: HashMap<String, String> = HashMap::new();
    for (name, t) in loaded {
        let mut rgba = t.rgba.clone();
        let mut name = name;
        let mut tex_size = (t.width as u32, t.height as u32); // look25: the eye bake upsamples
        if ch_has_stubble_base && look24_stubble() > 0.0 && name.to_ascii_lowercase().starts_with(STUBBLE_TEX) {
            // look24: thinner fuzz = stubble (blue = coverage).
            let k = look24_stubble();
            for p in rgba.chunks_exact_mut(4) {
                p[2] = (p[2] as f32 * k) as u8;
            }
            let stem = name.rsplit_once('.').map(|x| x.0).unwrap_or(&name).to_string();
            let renamed_to = format!("{stem}~stub{:03}.tga", (k * 100.0).round() as i32);
            renamed.insert(name.to_ascii_lowercase(), renamed_to.clone());
            name = renamed_to;
        }
        // look25: creator EYE COLOUR. Every pc_eyeballs variant material shares pcEye_D + the same
        // Diffuse_Color (0x03e0b860, sclera tint); the colour is constant 0x51bafab3 (iris colour,
        // VERIFIED dump job 2501: brown .49/.36/.31, blue .68/.83/1, green .72/.70/.48 ...) masked by
        // pcEye_iris. The renderer only knows diffuse * tint, so bake: D * lerp(sclera, iris, mask).
        if let Some(eye) = eye_bake.as_ref().filter(|_| name.to_ascii_lowercase().starts_with("pceye_d")) {
            let (bw, bh, baked_px) = bake_eye(&rgba, t.width as usize, t.height as usize, eye);
            rgba = baked_px;
            tex_size = (bw as u32, bh as u32);
            let stem = name.rsplit_once('.').map(|x| x.0).unwrap_or(&name).to_string();
            let baked = format!("{stem}~{}.tga", look.eye_colour.to_ascii_lowercase());
            renamed.insert(name.to_ascii_lowercase(), baked.clone());
            name = baked;
        }
        if is_skin_texture(&name) {
            tone_skin(&mut rgba, sat, lum);
            // The renderer caches textures by name: a toned skin needs its own name.
            let stem = name.rsplit_once('.').map(|x| x.0).unwrap_or(&name).to_string();
            let toned = format!("{stem}~s{:03}l{:03}.tga", (sat * 100.0).round() as i32, (lum * 100.0).round() as i32);
            renamed.insert(name.to_ascii_lowercase(), toned.clone());
            name = toned;
        }
        textures.push(LookTexture { name, width: tex_size.0, height: tex_size.1, rgba });
    }
    for part in &mut ch.parts {
        for mat in &mut part.materials {
            if let Some(n) = mat.diffuse.as_ref().and_then(|d| renamed.get(&d.to_ascii_lowercase())) {
                mat.diffuse = Some(n.clone());
            }
        }
    }
    // app143: tattoos (own diffuse + skin maps for every tattooed body region)
    if !look.wardrobe.tattoos.is_empty()
        && let Some(stock) = crate::store_app143::on().then(|| crate::store_app143::Stock::of(&assets.tables)).flatten()
        && let Some(body) = ch.parts.iter_mut().find(|p| p.mesh.to_ascii_lowercase().starts_with("pc_body"))
    {
        let t0 = std::time::Instant::now();
        let find = |n: &str| textures.iter().find(|t| t.name.eq_ignore_ascii_case(n)).map(|t| (t.width as usize, t.height as usize, t.rgba.as_slice()));
        let ink = |stem: &str| {
            let b = assets.read(&format!("{stem}.peg_xbox2")).ok()?;
            let e = sr_formats::peg::entries(&b).ok()?.into_iter().next()?;
            let t = sr_formats::peg::decode(&b, &e).ok()?;
            Some((t.width, t.height, t.rgba))
        };
        let baked = crate::store_app143::bake_tattoos(&stock, &look.wardrobe, body, &find, &ink);
        log::info!("app143: {} tattoo textures baked in {:.3}s", baked.len(), t0.elapsed().as_secs_f32());
        textures.extend(baked.into_iter().map(|b| LookTexture { name: b.name, width: b.size, height: b.size, rgba: b.rgba }));
    }
    Ok((ch, textures))
}

/// look25: eye colour bake on/off (STILWATER_LOOK25_EYES=0 = old behaviour: every colour looked the same).
fn look25_eyes() -> bool {
    static V: OnceLock<bool> = OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_LOOK25_EYES").as_deref() != Ok("0"))
}

/// look25: what the eye bake needs: sclera tint, iris colour (display values) and the iris layer
/// (pcEye_iris: rgb = iris detail, alpha = iris ring mask; VERIFIED texture dump job 2506).
pub struct EyeBake {
    sclera: [f32; 3],
    iris: [f32; 3],
    layer: Option<(usize, usize, Vec<u8>)>,
}

const EYE_IRIS_COLOUR: u32 = 0x51ba_fab3;
const EYE_IRIS_MASK: u32 = 0xc596_a112;

fn look25_f(name: &str, d: f32) -> f32 {
    std::env::var(name).ok().and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(d)
}

fn eye_colour_bake(assets: &Assets, ch: &Character, variant: &str) -> Option<EyeBake> {
    let bytes = assets.read("pc_eyeballs.cmesh_xbox2").ok()?;
    let mesh = sr_character::cmesh::parse(&bytes).ok()?;
    let id = sr_hash::volition_crc(variant.to_ascii_lowercase().as_bytes());
    let m = mesh.materials.iter().find(|m| m.id == id).or_else(|| mesh.materials.first())?;
    let iris = m.constant(EYE_IRIS_COLOUR)?;
    let sclera = m.constant(sr_character::cmesh::TINT_HASH).unwrap_or([1.0; 4]);
    let mask_name = m.texture(EYE_IRIS_MASK).and_then(|i| mesh.texture_names.get(i).cloned());
    let pegs: Vec<String> = ch.parts.iter().map(|p| p.peg.clone()).chain(assets.extra_pegs.iter().cloned()).collect();
    let layer = mask_name.and_then(|n| assets.texture(&pegs, &n)).map(|t| (t.width as usize, t.height as usize, t.rgba.clone()));
    if !LOGGED_EYE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        log::info!("look25: eye colour {variant} id {id:08x} iris {:.3?} sclera {:.3?} layer {}", &iris[..3], &sclera[..3], layer.as_ref().map_or("none".to_string(), |(w, h, _)| format!("{w}x{h}")));
    }
    Some(EyeBake { sclera: [sclera[0], sclera[1], sclera[2]], iris: [iris[0], iris[1], iris[2]], layer })
}

static LOGGED_EYE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn sample_bilinear(px: &[u8], w: usize, h: usize, u: f32, v: f32) -> [f32; 4] {
    let x = (u * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
    let y = (v * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x.floor() as usize, y.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let mut out = [0.0; 4];
    for c in 0..4 {
        let p = |xx: usize, yy: usize| px[(yy * w + xx) * 4 + c] as f32 / 255.0;
        out[c] = (p(x0, y0) * (1.0 - fx) + p(x1, y0) * fx) * (1.0 - fy) + (p(x0, y1) * (1.0 - fx) + p(x1, y1) * fx) * fy;
    }
    out
}

/// look25: pcEye_D (64x64 eyeball: sclera + dark pupil) upsampled to 256, sclera-tinted, with the
/// iris layer laid over it: lerp(D * sclera, lum(iris.rgb) * colour * gain, iris.a). The iris layer
/// is mapped around the eye centre with uv' = (uv - 0.5) * scale + 0.5 (GUESSED scale 2: the iris
/// ring's pupil hole then matches pcEye_D's pupil; STILWATER_LOOK25_IRIS_SCALE / _IRIS_GAIN).
fn bake_eye(src: &[u8], w: usize, h: usize, eye: &EyeBake) -> (usize, usize, Vec<u8>) {
    let Some((lw, lh, layer)) = eye.layer.as_ref().filter(|(lw, lh, _)| *lw > 0 && *lh > 0) else {
        return (w, h, src.to_vec());
    };
    if w == 0 || h == 0 {
        return (w, h, src.to_vec());
    }
    // s27: pcEye_D is stretched ~2.1x in v (its pupil oval: u .453-.563, v .391-.625, centre .508) and
    // its white sclera spans only u .27-.73, so a uniform scale 2 made the iris cover the whole white
    // and squashed the pupil sideways (user screenshot). Iris radius now u .11 / v .22 (round on the
    // mesh, ~45 % of the visible white), pupil hole u .03 / v .06. STILWATER_LOOK25_IRIS_SCALE[_V].
    let scale = look25_f("STILWATER_LOOK25_IRIS_SCALE", 4.2);
    let scale_v = look25_f("STILWATER_LOOK25_IRIS_SCALE_V", scale * 0.5);
    let centre = 0.508f32;
    let f117 = sr_character::assemble::face117(); // face117: calmer eyes (less white, less saturated iris, lid shadow)
    let gain = look25_f("STILWATER_LOOK25_IRIS_GAIN", if f117 { 1.0 } else { 1.4 });
    let occ_k = if f117 { look25_f("STILWATER_FACE117_EYE_OCC", 0.5) } else { 0.0 };
    let n = 256usize;
    let mut out = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let (u, v) = ((x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32);
            let d = sample_bilinear(src, w, h, u, v);
            let (iu, iv) = ((u - centre) * scale + 0.5, (v - centre) * scale_v + 0.5);
            let l = if (0.0..=1.0).contains(&iu) && (0.0..=1.0).contains(&iv) { sample_bilinear(layer, *lw, *lh, iu, iv) } else { [0.0; 4] };
            let lum = l[0] * 0.3 + l[1] * 0.59 + l[2] * 0.11;
            let i = (y * n + x) * 4;
            // s27: pcEye_D's sclera is pink-veined (reads as red eye corners in close-ups):
            // pull it most of the way to a slightly brightened grey (STILWATER_S27_SCLERA_WHITE).
            let dl = (d[0] * 0.3 + d[1] * 0.59 + d[2] * 0.11) * if f117 { 0.92 } else { 1.12 };
            let wk = look25_f("STILWATER_S27_SCLERA_WHITE", if f117 { 0.5 } else { 0.7 });
            // face117: lid / socket shadow = darker towards the edge of the visible ball (white spans u .27-.73,
            // v stretched ~2.1x, see s27 above). GUESSED stand-in for retail eyelid occlusion.
            let r117 = ((u - centre).powi(2) + ((v - centre) / 2.1).powi(2)).sqrt();
            let t117 = ((r117 - 0.10) / 0.13).clamp(0.0, 1.0);
            let occ = 1.0 - occ_k * t117 * t117 * (3.0 - 2.0 * t117);
            for c in 0..3 {
                let base = (d[c] + (dl - d[c]) * wk).min(1.0) * eye.sclera[c];
                let iris = (lum * eye.iris[c] * gain).min(1.0);
                out[i + c] = ((base + (iris - base) * l[3]) * occ * 255.0).clamp(0.0, 255.0) as u8;
            }
            out[i + 3] = (d[3] * 255.0) as u8;
        }
    }
    (n, n, out)
}

/// creator6: where the creator body stands, from the menu camera: 5 m ahead
/// and 2 m to the right, i.e. in front of the church steps of the default
/// menu view rather than behind the tree (GUESSED spot).
pub fn showcase_spot(cam_pos: Vec3, cam_forward: Vec3) -> Vec3 {
    let f = Vec3::new(cam_forward.x, 0.0, cam_forward.z).normalize_or_zero();
    let right = Vec3::new(-f.z, 0.0, f.x);
    cam_pos + f * 5.0 + right * 2.0
}

/// creator7: where the player stands while the new-game creator is open:
/// navpoint `saintsrow_$player_start` (saintsrow.cts, sr_chunk04b)
/// <-642.568848 -3.85 -151.769379> heading [0.890113] (VERIFIED). Returns the
/// engine-space feet and the showcase facing (the body looks along the
/// navpoint heading; game forward (sin a, 0, cos a) -> engine (-sin a, 0, cos a)).
pub fn creation_spot() -> (Vec3, f32) {
    if let Some((feet, facing)) = creator116_spot() { // creator116 (#16 C1): retail creator street
        return (feet, facing + body_turn() + env_f32("STILWATER_CREATOR_WORLDYAW", 0.0));
    }
    if creator115_on() && std::env::var("STILWATER_CREATOR115_INTRO").as_deref() == Ok("1") { // WRAP: OFF by default - probe shots
        // (out/s115/cine115/ci_sheet.jpg, job scene12 11505) at this spot do NOT match retail 07 in any of 4 directions.
        // cine115 (#16): retail 07 background = the tss_intro street (rowhouse stoops, fire escapes, graffiti wall) in
        // daylight. tss_intro ends with #PLAYER# at slate_TSS_intro (1.808, 0, 23.72) and set_time_of_day(9, 0) (VERIFIED
        // lua; engine spot (565.60, -3.854, 311.92) from test cine115_slate, job scene12 11504). Facing CREATOR115_FACING
        // GUESSED from probe shots vs 07. STILWATER_CREATOR_WORLDYAW tunes.
        let feet = Vec3::new(565.60, -3.854, 311.92);
        return (feet, CREATOR115_FACING + body_turn() + env_f32("STILWATER_CREATOR_WORLDYAW", 0.0));
    }
    let (feet, facing) = nav_spot(Vec3::new(-642.568_85, -3.85, -151.769_38), 0.890_113);
    // creator10: turned around: the retail creator shows the park trees BEHIND the body (retail frames;
    // the park is in front of the navpoint heading, verified by a shot from the spot), so the body
    // faces the crib and the camera looks out at the park. GUESSED why (heading convention).
    // front15: STILWATER_CREATOR_WORLDYAW rotates body + camera rig together (tuning the backdrop direction).
    (feet, facing + std::f32::consts::PI + body_turn() + env_f32("STILWATER_CREATOR_WORLDYAW", 0.0))
}

/// creator11: the retail body stands turned ~3/4 towards the panel (screen-left) on every retail
/// frame; the camera undoes it so the view stays put (GUESSED angle).
pub const BODY_TURN: f32 = 0.2; // front15: was 0.45; 0.2 matches the near-frontal retail face (out\front15_bt_cmp.jpg)

/// front15: BODY_TURN with a STILWATER_CREATOR_BODYTURN tuning override.
fn body_turn() -> f32 {
    env_f32("STILWATER_CREATOR_BODYTURN", BODY_TURN)
}

/// cine115 (USER #16, retail shot incoming_user_s115/07): retail Player Creation = DAYTIME street (rowhouse stoops,
/// fire escapes, graffiti brick wall left, trees right), black list panel. STILWATER_CREATOR115=0 = old (night park).
pub fn creator115_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CREATOR115").as_deref() != Ok("0"))
}

/// creator116 (USER #16, retail shot incoming_user_s115/07 + recomp retail frames _engine_scratch/creator10/thumbs/
/// character-composite-alpha_frame701/886.jpg, claude-current_frame1040.jpg): creator spot / facing + retail framing.
/// Default ON (LOOKED out/s116/creator116/ab_creator116.jpg, job 11559); STILWATER_CREATOR116=0 = the CREATOR115 behaviour.
pub fn creator116_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CREATOR116").as_deref() != Ok("0")) // LOOKED job 11559 ab_creator116.jpg -> default ON, =0 old
}

/// creator116: engine feet + body facing (rad) of the retail creator spot, None = keep the older spot.
/// STILWATER_CREATOR116_SPOT="x,y,z,facing" overrides (street search shots).
// USER 23:32: retail 07 = the tss_intro street, the watch hustler's houses on the LEFT. PANO116 job 11557 (pb_sheet.jpg):
// camera at (530, -2.25, 292..296) looking +x shows stoops w/ rails + graffiti left, street ahead, trees right -> body 1 m
// further +x facing -x (camera looks +x). Spot GUESSED from that probe (no retail coordinates).
pub const CREATOR116_SPOT: Option<([f32; 3], f32)> = Some(([531.0, -3.854, 294.0], std::f32::consts::FRAC_PI_2));

fn creator116_spot() -> Option<(Vec3, f32)> {
    if !creator116_on() { return None; }
    if let Ok(v) = std::env::var("STILWATER_CREATOR116_SPOT") {
        let p: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if p.len() == 4 { return Some((Vec3::new(p[0], p[1], p[2]), p[3])); }
    }
    CREATOR116_SPOT.map(|(f, a)| (Vec3::from(f), a))
}

/// creator116 (C2): framing of the body-record pages (PRESETS / QUIT / BODY / SKIN) fitted to the retail frames
/// (07 rescaled to 1280x720, recomp 701 / 1040 native 1280x720, all VERIFIED retail): head crown..chin ~225-230 px,
/// eyes at y ~330-336, head centre x ~826-830, street horizon y ~385-395 (camera ~level, pitched ~1.7 deg up).
/// Ours (cr_final, job scene12 11506): head 210 px, eyes y 258, horizon y ~500 (camera 0.14 m below the head target,
/// pitched 7.4 deg up). Fit (GUESSED decomposition with our FOV 35): distance x0.685 (was 0.75), target = HEAD_Y
/// (no Offset_Y part), eye 1.7 deg below the target line.
pub const DIST116: f32 = 0.89; // job 11558 shot with 0.685: head ~300 px vs retail ~230 -> x1.3 (GUESSED fit)
/// creator116: target below HEAD_Y so the eyes sit ~27 px above centre like retail (job 11558: eyes y 370 vs 333; GUESSED fit).
pub const TGT116: f32 = -0.04;
pub const PITCH116_DEG: f32 = 1.7;

/// cine115 (#16): body facing at the intro spot (GUESSED from probe shots vs retail 07).
pub const CREATOR115_FACING: f32 = 0.0;

/// cine115 (#16): camera distance factor on the xtbl camera distance. Retail shot 07: crown-to-chin = 0.32 of the frame
/// height, ours (shot 08) 0.24 -> 0.75 (GUESSED from that one frame; the recomp thumbs read ~0.29).
pub const DIST115: f32 = 0.75;

/// cine115: creator hour with CREATOR115: 09:00 = the tss_intro end (lua set_time_of_day(9, 0)); retail 07 = daylight.
/// custom_start_lightsets 'Midnight' runs 0..2359 (not a night set). STILWATER_CREATOR_HOUR overrides.
pub fn creator_hour() -> f32 {
    let d = if creator115_on() { 9.0 } else { CREATOR_HOUR };
    // face117: 16:00 = warm front light on the face like retail 07 (09:00 backlit it). GUESSED from the A/B (job scene12 11562).
    let d = if creator115_on() && sr_character::assemble::face117() { 16.0 } else { d }; // cine115: 09:00 = tss_intro end time (VERIFIED lua set_time_of_day(9, 0))
    env_f32("STILWATER_CREATOR_HOUR", d)
}

/// creator10: time of day while the creator is open (retail frames: night; tss_intro runs at 22:00). GUESSED hour.
pub const CREATOR_HOUR: f32 = 22.0;

/// s11-creator_idlepose: GML1.xtbl's VERIFIED player-creator `pose` state (played by Entities while showcasing).
pub const CREATOR_IDLE_CLIP: &str = "gml1_bs_sd_cust";

/// creator11 (s11-creator_scene): the creator backdrop. Retail frames: a black
/// night with only the park trees right behind the body, the body softly lit.
/// The values are GUESSED renderer approximations (black sky + short black fog
/// so the city beyond ~40 m disappears); custom_start_lightsets.xtbl
/// `Midnight` (nearby omni lights) is not reproducible with the current renderer.
static SAVED_LIGHT: std::sync::Mutex<Option<sr_render::Lighting>> = std::sync::Mutex::new(None);

/// creator11: darken the scene for the creator (call after the creator's set_time).
pub fn scene_enter(renderer: &mut sr_render::Renderer) {
    if std::env::var_os("STILWATER_CREATOR_LIT").is_some() || creator115_on() { // cine115 #16: retail = plain daytime street
        return; // debugging: the plain night city
    }
    let mut saved = SAVED_LIGHT.lock().unwrap_or_else(|e| e.into_inner());
    if saved.is_none() {
        *saved = Some(renderer.lighting);
    }
    let l = &mut renderer.lighting;
    let sky = Vec3::new(0.001, 0.001, 0.002);
    let haze = Vec3::new(0.002, 0.002, 0.003);
    l.tod.sky = [sky; 4];
    l.tod.sky_blend = [sky; 4];
    l.tod.haze = haze;
    l.tod.fog_color = haze;
    // creator11: shot 1 with 0.18/0.9/0.28 left the body almost black; retail body is clearly lit
    // front14: retail custom_start_lightsets.xtbl `Midnight` (VERIFIED data): Character_Ambient 81/255,
    // no sun/moon; the body is lit by 3 omni lights (see creator_lights). sr-render scales ambient by
    // amb_sky = ambient * 1.12 * amb_k (amb_k = 0.40 at night, render13) -> divide it back out.
    if std::env::var_os("STILWATER_CREATOR_OLDLIGHT").is_some() {
        l.tod.ambient *= 0.85;
        l.tod.fill *= 0.8;
    } else {
        let k = env_f32("STILWATER_CREATOR_AMB", 1.0);
        let h = l.tod.hour;
        let day = ((h - 6.0) / 2.0).clamp(0.0, 1.0) * ((20.0 - h) / 2.0).clamp(0.0, 1.0);
        let amb_k = if std::env::var("STILWATER_NIGHT").as_deref() != Ok("0") { 0.40 + 0.60 * day } else { 1.0 };
        l.tod.ambient = Vec3::splat(81.0 / 255.0 / (1.12 * amb_k) * k);
        l.tod.light = Vec3::ZERO;
        l.tod.fill = Vec3::ZERO;
    }
    l.tod.cloud = Vec3::ZERO;
    l.tod.cloud_sun = Vec3::ZERO;
    l.tod.cloud_new = Vec3::ZERO;
    l.tod.cloud2 = Vec3::ZERO;
    l.tod.cloud_new2 = Vec3::ZERO;
    l.tod.sun_glow = Vec3::ZERO;
    l.tod.sun_glow_strength = 0.0;
    l.tod.stars = 0.0;
    // front22 (s22-creator_bg3): 5..18 m / 0.08 fogged the park trees behind the body to black = the
    // user's "pitch black" creator. Retail frames (creator10 thumbs) show pale trees right behind the body,
    // black sky + distant city. 5..42 m / 0.03 keeps the trees (GUESSED values, tuned by shots).
    l.fog_start = env_f32("STILWATER_CREATOR_FOG0", 5.0);
    l.fog_end = env_f32("STILWATER_CREATOR_FOG1", 42.0);
    l.fog_density = env_f32("STILWATER_CREATOR_FOGD", 0.03);
    l.fog_base = -3.85;
    // front24: retail frames: the park trees behind the body are pale-lit on a black night while the
    // body keeps the 81/255 character ambient and the ground stays dark -> extra ambient only for world
    // fragments > 6 m from the camera and > 1-3 m above the feet (sr-render far_ambient; GUESSED values,
    // tuned by shots vs _engine_scratch/creator10/thumbs). STILWATER_CREATOR_FARAMB=0 = off.
    l.far_ambient = [env_f32("STILWATER_CREATOR_FARAMB", 3.0), env_f32("STILWATER_CREATOR_FARAMB0", 6.0)];
}

/// front23: far clip while the creator is open. Retail shows only the park trees right behind the
/// body on a black night; drawing the whole city behind the fog cost 14.8k draws / 20.7M tris.
/// 60 m keeps the trees (GUESSED, tuned by shots); STILWATER_CREATOR_FAR overrides (0 = normal far).
pub fn backdrop_far(normal: f32) -> f32 {
    if creator115_on() && std::env::var_os("STILWATER_CREATOR_FAR").is_none() { return normal; } // cine115 #16: daytime street, normal view distance
    let f = env_f32("STILWATER_CREATOR_FAR", 60.0);
    if f <= 0.0 { normal } else { f.min(normal) }
}

fn env_f32(name: &str, default: f32) -> f32 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// front14: retail creator lights = custom_start_lightsets.xtbl `Midnight` (VERIFIED values:
/// name, colour, multiplier, position, attenuation start..end). Positions are read in the
/// body's local frame (x right, y up, z forward; GUESSED frame - STILWATER_CREATOR_LSIGN="sx,sz"
/// flips axes for tuning). Our shader falls off as (1-d/r)^2 from 0, retail is flat until
/// `start` then fades to `end`: use r = end * LR and intensity = mult * LI (tuned by eye).
pub const CREATOR_LIGHTS: [([f32; 3], [f32; 3], f32, [f32; 2]); 3] = [
    ([0.364008, 1.49714, 2.10279], [0.942, 0.957, 0.957], 0.75, [3.15, 5.0]),   // BB Omni02
    ([-4.98911, 1.24954, 1.50753], [0.985, 0.95, 0.883], 0.5, [3.3, 5.775]),    // BB Omni01
    ([-4.86931, 1.77226, -1.42914], [0.926, 0.95, 0.961], 0.6, [3.45, 5.325]),  // BB Omni03
];

pub fn creator_lights(feet: Vec3, facing: f32) -> [sr_render::PointLight; sr_render::PointLight::MAX] {
    let mut out = [sr_render::PointLight::default(); sr_render::PointLight::MAX];
    if std::env::var_os("STILWATER_CREATOR_OLDLIGHT").is_some() {
        return out;
    }
    let (sx, sz) = std::env::var("STILWATER_CREATOR_LSIGN").ok()
        .and_then(|v| { let mut it = v.split(',').filter_map(|x| x.trim().parse::<f32>().ok()); Some((it.next()?, it.next()?)) })
        .unwrap_or((1.0, 1.0));
    let lr = env_f32("STILWATER_CREATOR_LR", 1.6);
    let li = env_f32("STILWATER_CREATOR_LI", 1.6);
    let fwd = Vec3::new(-facing.sin(), 0.0, -facing.cos());
    let right = fwd.cross(Vec3::Y);
    for (i, (p, c, m, att)) in CREATOR_LIGHTS.iter().enumerate() {
        out[i] = sr_render::PointLight {
            position: feet + right * (p[0] * sx) + Vec3::Y * p[1] + fwd * (p[2] * sz),
            color: Vec3::from(*c),
            radius: att[1] * lr,
            intensity: m * li,
        };
    }
    // front23: retail frames show the park trees right behind the body pale-lit on a black night while the
    // ground stays dark; ambient high enough to show them washes the body out. -> 3 canopy-height
    // "backdrop" omni lights behind the body (GUESSED placement, tuned by shots; STILWATER_CREATOR_BACKDROP=0 off).
    if std::env::var("STILWATER_CREATOR_BACKDROP").as_deref() != Ok("0") && !creator115_on() { // cine115: night-only backdrop lights
        let bi = env_f32("STILWATER_CREATOR_BDI", 1.4);
        let br = env_f32("STILWATER_CREATOR_BDR", 12.0);
        let by = env_f32("STILWATER_CREATOR_BDY", 6.0);
        let bz = env_f32("STILWATER_CREATOR_BDZ", -7.0);
        let bx = env_f32("STILWATER_CREATOR_BDX", 7.0);
        for (j, x) in [-bx, 0.0, bx].into_iter().enumerate() {
            let i = CREATOR_LIGHTS.len() + j;
            if i >= out.len() { break; }
            out[i] = sr_render::PointLight {
                position: feet + right * (x * sx) + Vec3::Y * by + fwd * (bz * sz),
                color: Vec3::new(0.95, 0.92, 0.80),
                radius: br,
                intensity: bi,
            };
        }
    }
    out
}

/// creator11: undo `scene_enter` when the creator closes (start game / quit).
pub fn scene_leave(renderer: &mut sr_render::Renderer) {
    let saved = SAVED_LIGHT.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(prev) = saved {
        let time = renderer.lighting.time;
        renderer.lighting = prev;
        renderer.lighting.time = time;
    }
}

/// creator7: `saintsrow_prologue_start` (sr_chunk02) <-685.670349 -3.99999
/// 53.274483> [-1.303051] (VERIFIED), where saintsrow.lua teleports the new
/// player after the creator and the tss_intro cutscene. Returns a walk-mode
/// camera (eye pos, yaw deg, pitch deg) for `Player::toggle`.
pub fn prologue_camera() -> (Vec3, f32, f32) {
    let (feet, facing) = nav_spot(Vec3::new(-685.670_35, -3.999_99, 53.274_483), -1.303_051);
    let fwd = Vec3::new(-facing.sin(), 0.0, -facing.cos());
    (feet + Vec3::Y * 1.8, (-fwd.x).atan2(-fwd.z).to_degrees(), -5.0)
}

/// Navpoint (game space, heading) -> (engine feet, facing with the body's
/// forward = (-sin f, 0, -cos f), the creator's convention).
fn nav_spot(game: Vec3, heading: f32) -> (Vec3, f32) {
    let feet = Vec3::new(-game.x, game.y, game.z);
    let d = Vec3::new(-heading.sin(), 0.0, heading.cos());
    (feet, (-d.x).atan2(-d.z))
}

/// creator6: a look from `--creator-look` / save text, over the default look
/// (`preset=` expands the preset).
pub fn look_from_text_in(dir: &Path, text: &str) -> Result<PlayerLook, CreatorError> {
    let s = shared(dir)?;
    let mut l = s.catalog.defaults();
    l.apply_text(text, Some(&s.catalog))?;
    Ok(l)
}

/// creator6: `build_look` with the process-wide shared assets of `dir`.
/// sr2clothes188: only the body part of a look (no textures).
pub(crate) fn body188(dir: &Path, look: &PlayerLook) -> Option<sr_character::Part> {
    let s = shared(dir).ok()?;
    let ch = sr_character::assemble::assemble(&s.assets, &character_spec_for_look(&s.assets, look, &s.catalog)).ok()?;
    ch.parts.into_iter().find(|p| p.mesh.to_ascii_lowercase().starts_with("pc_body"))
}

pub fn build_look_in(dir: &Path, look: &PlayerLook) -> Result<(Arc<Assets>, Character, Vec<LookTexture>), CreatorError> {
    let s = shared(dir)?;
    let (ch, tex) = build_look(&s.assets, &s.catalog, look)?;
    Ok((s.assets.clone(), ch, tex))
}

// ---------------------------------------------------------------- the screen

/// Tabs in retail order (PLAYER_CREATION_MENU_1..7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatorPage {
    Preset,
    Head,
    Eyes,
    Hair,
    Body,
    Skin,
    /// pers159: SR2 PERSONALITY tab (walk style), only with STILWATER_PERS159 on.
    Personality,
    Quit,
}

pub const PAGES: [CreatorPage; 7] =
    [CreatorPage::Preset, CreatorPage::Head, CreatorPage::Eyes, CreatorPage::Hair, CreatorPage::Body, CreatorPage::Skin, CreatorPage::Quit];

/// cam143 #235: the retail surgeon's tabs (exe table 0x827AEFAC: PRESETS, HEAD, EYES, BODY, SKIN; VERIFIED). No hair, no quit.
pub const SURGEON_PAGES143: [CreatorPage; 5] = [CreatorPage::Preset, CreatorPage::Head, CreatorPage::Eyes, CreatorPage::Body, CreatorPage::Skin];
/// pers159: every tab incl. PERSONALITY (SR2 pcr01 order: ... PERSONALITY before START GAME). Also the index space of tab_sel / Hit::Tab.
pub const PAGES159: [CreatorPage; 8] =
    [CreatorPage::Preset, CreatorPage::Head, CreatorPage::Eyes, CreatorPage::Hair, CreatorPage::Body, CreatorPage::Skin, CreatorPage::Personality, CreatorPage::Quit];
pub const SURGEON_PAGES159: [CreatorPage; 6] = [CreatorPage::Preset, CreatorPage::Head, CreatorPage::Eyes, CreatorPage::Body, CreatorPage::Skin, CreatorPage::Personality];

impl CreatorPage {
    fn string_key(self) -> &'static str {
        match self {
            Self::Preset => "PLAYER_CREATION_MENU_1",
            Self::Head => "PLAYER_CREATION_MENU_2",
            Self::Eyes => "PLAYER_CREATION_MENU_3",
            Self::Hair => "PLAYER_CREATION_MENU_4",
            Self::Body => "PLAYER_CREATION_MENU_5",
            Self::Skin => "PLAYER_CREATION_MENU_6",
            Self::Personality => "PLAYER_CREATION_MENU_PERS159", // pers159: no SR1 string; label159 shows PERSONALITY
            Self::Quit => "PLAYER_CREATION_MENU_7",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "preset" | "presets" => Self::Preset,
            "head" | "face" => Self::Head,
            "eyes" | "eye" => Self::Eyes,
            "hair" => Self::Hair,
            "body" => Self::Body,
            "skin" => Self::Skin,
            "personality" | "pers" => Self::Personality, // pers159
            "quit" => Self::Quit,
            _ => return None,
        })
    }
}

/// Head morph sets in the HEAD tab, in table order (Eyes has its own tab).
// creator10: retail HEAD list order (VERIFIED on the retail frame: Brow, Ears, Eyes, Nose, Cheeks, Mouth, Chin And Jaw, Face Scaling).
const HEAD_SETS: [&str; 8] = ["Brow", "Ears", "Eyes", "Nose", "Cheeks", "Mouth", "Jaws", "Face_Scale"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatorAction {
    Up,
    Down,
    Left,
    Right,
    PageLeft,
    PageRight,
    Accept,
    Back,
    Cancel,
    Reset,
    OrbitLeft,
    OrbitRight,
    OrbitUp,
    OrbitDown,
    Randomize,
    StartGame,
    ZoomIn,
    ZoomOut,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CreatorInput<'a> {
    pub actions: &'a [CreatorAction],
    pub dt: f32,
    pub mouse_dx: f32,
    pub mouse_dy: f32,
}

/// What the creator wants the frontend to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreatorExit {
    None,
    /// Back to the main menu (confirmed).
    Quit,
    /// START GAME with `look()`.
    Start,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Facial {
    Eyebrows,
    Sideburns,
    Mustache,
    Beard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Preset(usize),
    Group(usize),
    Slider(usize),
    EyeColour,
    HairStyle,
    HairColour,
    Facial(Facial),
    /// creator11: one HAIR list entry (opens Mode::HairSub).
    HairGroup(u8),
    QuitRow,
    /// fem157: BODY page Gender (Male = SR1 body, Female = SR2 female body).
    Gender157,
    /// pers159: PERSONALITY page Walk Style (retail SR2 customizable_walk).
    Walk159,
    /// pers159: PERSONALITY Taunt / Compliment (retail SR2 customizable_action Default rows; B / N in game; pers165 EMOTEKEY165: Left / Right arrow, d-pad left / right).
    Taunt159,
    Comp159,
    /// pers159: PERSONALITY Voice (SR2 player voice for the taunt / compliment lines).
    Voice159,
}

/// creator11: retail HAIR list order after Head (VERIFIED on the retail HAIR frame).
const HAIR_GROUPS: [Facial; 4] = [Facial::Mustache, Facial::Beard, Facial::Sideburns, Facial::Eyebrows];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Confirm {
    Preset(usize),
    Quit,
    /// creator7: Y asks before leaving the creator (PLAYER_CREATION_LEAVE_FULL).
    Start,
}

/// creator7: what a screen rectangle does under the mouse.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Hit {
    Tab(usize),
    Row(usize),
    /// Slider bar of a row: x of the bar start and its width (pixels).
    Bar(usize, f32, f32),
    /// `<` / `>` of a choice row.
    Step(usize, i32),
    Yes,
    No,
    /// A button hint: clicking it does the action.
    Hint(CreatorAction),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    List,
    Sliders { set: usize, advanced: bool },
    /// creator11: a HAIR sub page (0 = Head, 1.. = HAIR_GROUPS facial items).
    HairSub(u8),
    Confirm { what: Confirm, yes: bool },
}

#[derive(Debug, Clone)]
pub struct DrawRow {
    pub label: String,
    pub value: String,
    pub selected: bool,
    /// Slider position 0..1 (None = a list choice).
    pub ratio: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct CreatorFrame {
    pub title: String,
    pub page: CreatorPage,
    /// Context line above the rows ("HEAD", "NOSE - BASIC" ...).
    pub header: String,
    pub selected: usize,
    pub rows: Vec<DrawRow>,
    /// Button hints (button, label).
    pub hints: Vec<(String, String)>,
    pub warning: Option<String>,
}

/// Smoothed camera parameters.
#[derive(Debug, Clone, Copy)]
struct CamState {
    distance: f32,
    angle: f32,
    target_y: f32,
    yaw: f32,
}

pub struct Creator {
    pub assets: Arc<Assets>,
    pub catalog: CreatorCatalog,
    pub look: PlayerLook,
    pub page: CreatorPage,
    pub selected: usize,
    /// Where the body stands (feet, facing; facing = direction towards the camera).
    pub anchor: Option<(Vec3, f32)>,
    /// cam143 #235: running inside a plastic surgeon (surgeon143.rs): retail tabs and texts, never a new game.
    pub surgeon143: bool,
    mode: Mode,
    /// Remembered selection per tab.
    tab_sel: [usize; 8], // pers159: 8 tabs (PAGES159 index)
    list_sel: usize,
    dirty: bool,
    modified: bool,
    exit: CreatorExit,
    user_yaw: f32,
    user_zoom: f32,
    user_pitch: f32,
    cam: Option<CamState>,
    rng: u32,
    /// creator7: mouse targets of the last `quads()` call.
    hits: std::cell::RefCell<Vec<([f32; 4], Hit)>>,
    /// creator7: a slider being dragged with the left button.
    drag_bar: Option<(usize, f32, f32)>,
    mouse: [f32; 2],
}

fn startup() -> &'static Mutex<(Option<String>, Option<String>)> {
    static S: OnceLock<Mutex<(Option<String>, Option<String>)>> = OnceLock::new();
    S.get_or_init(|| Mutex::new((None, None)))
}

/// creator6: `--creator-page` / `--creator-look` for the next `Creator::new`.
pub fn set_startup(page: Option<String>, look: Option<String>) {
    *startup().lock().unwrap() = (page, look);
}

impl Creator {
    pub fn new(assets: Arc<Assets>) -> Result<Self, CreatorError> {
        let strings = assets.read("US_Strings.txt").ok();
        let mut catalog = CreatorCatalog::build(&assets.tables, strings.as_deref())?;
        catalog.use_imported_hair(crate::sr2_wear::creator_hair());
        let look = catalog.defaults();
        let mut c = Self {
            assets,
            catalog,
            look,
            page: CreatorPage::Preset,
            selected: 0,
            anchor: None,
            surgeon143: false,
            mode: Mode::List,
            tab_sel: [0; 8], // pers159
            list_sel: 0,
            dirty: true,
            modified: false,
            exit: CreatorExit::None,
            user_yaw: 0.0,
            user_zoom: 1.0,
            user_pitch: 0.0,
            cam: None,
            hits: Default::default(),
            drag_bar: None,
            mouse: [0.0, 0.0],
            rng: 0x2545_f491 ^ (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(7) | 1),
        };
        let (page, look) = startup().lock().unwrap().clone();
        if let Some(t) = look {
            let mut l = c.look.clone();
            match l.apply_text(&t, Some(&c.catalog)) {
                Ok(()) => {
                    if c.catalog.hair_style(&l.hair).is_none()
                        && let Some(style) = c.catalog.hair_style(&format!("sr2:{}", l.hair))
                    {
                        l.hair.clone_from(&style.choice.name);
                    }
                    c.look = l;
                }
                Err(e) => log::warn!("creator: --creator-look: {e}"),
            }
        }
        c.selected = c.catalog.presets.iter().position(|p| p.name.eq_ignore_ascii_case(&c.look.preset)).unwrap_or(0);
        if let Some(p) = page {
            c.goto(&p);
        }
        Ok(c)
    }

    /// cam143: the tabs of this screen.
    fn pages143(&self) -> &'static [CreatorPage] {
        let p159 = crate::pers159::on(); // pers159: + PERSONALITY tab
        if self.surgeon143 { if p159 { &SURGEON_PAGES159 } else { &SURGEON_PAGES143 } } else if p159 { &PAGES159 } else { &PAGES }
    }

    /// pers159: tab / header label (the PERSONALITY tab has no SR1 string: SR2 pcr01 menu name).
    fn label159(&self, p: CreatorPage) -> String {
        if p == CreatorPage::Personality { "PERSONALITY".into() } else { self.catalog.text(p.string_key()) }
    }

    /// cam143: a YES / NO question is open.
    pub fn asking143(&self) -> bool {
        matches!(self.mode, Mode::Confirm { .. })
    }

    /// cam143: (angle, distance, height offset) of the retail surgeon camera for the current page
    /// (0x822FEDB8 table: PRESETS / HEAD list / EYES 1 m, BODY / SKIN 2 m; inside a set its Creation_Interface record).
    pub fn surgeon_shot143(&self) -> (f32, f32, f32) {
        if let Mode::Sliders { set, .. } = self.mode
            && let Some(c) = self.catalog.sets.get(set).and_then(|s| s.camera)
        {
            return (c.angle, c.distance, c.offset_y);
        }
        match self.page {
            CreatorPage::Body | CreatorPage::Skin | CreatorPage::Personality => (0.23, 2.0, -0.4), // pers159: Personality = body shot
            _ => (0.23, 1.0, -0.1),
        }
    }

    pub fn look(&self) -> &PlayerLook {
        &self.look
    }

    pub fn set_look(&mut self, look: PlayerLook) {
        self.look = look;
        self.dirty = true;
    }

    pub fn preview_dirty(&self) -> bool {
        self.dirty
    }

    pub fn mark_preview_uploaded(&mut self) {
        self.dirty = false;
    }

    pub fn finished(&self) -> CreatorExit {
        self.exit
    }

    pub fn preview_spec(&self) -> CharacterSpec {
        character_spec_for_look(&self.assets, &self.look, &self.catalog)
    }

    pub fn assemble_preview(&self) -> Result<Character, CreatorError> {
        build_look(&self.assets, &self.catalog, &self.look).map(|(c, _)| c)
    }

    /// Jump to a page: `head`, `head/nose`, `head/nose/adv`, `eyes/eyes`,
    /// `hair/3` (row) ...
    pub fn goto(&mut self, spec: &str) {
        let mut it = spec.split('/');
        let Some(page) = it.next().and_then(CreatorPage::parse) else {
            log::warn!("creator: unknown page {spec:?}");
            return;
        };
        self.set_page(page);
        if let Some(sub) = it.next() {
            if sub == "confirm" || sub == "start" {
                let what = match self.page {
                    _ if sub == "start" => Confirm::Start, // creator7
                    CreatorPage::Preset => Confirm::Preset(1),
                    _ => Confirm::Quit,
                };
                self.mode = Mode::Confirm { what, yes: false };
            } else if let (CreatorPage::Hair, Some(g)) = (self.page, sub.strip_prefix("sub").and_then(|g| g.parse::<u8>().ok())) {
                // creator11: `hair/sub0` = Head sub page, sub1..4 = Mustache, Beard, Sideburns, Eyebrows
                self.list_sel = (g as usize).min(4);
                self.mode = Mode::HairSub(g.min(4));
                self.selected = 0;
            } else if let Ok(n) = sub.parse::<usize>() {
                self.selected = n.min(self.rows().len().saturating_sub(1));
            } else {
                let want = sub.to_ascii_lowercase();
                let found = self.catalog.sets.iter().position(|s| {
                    let n = s.name.to_ascii_lowercase();
                    n == want || n.starts_with(&want) || s.display.to_ascii_lowercase().starts_with(&want)
                });
                if let Some(set) = found {
                    let adv = it.next().is_some_and(|a| a.starts_with("adv"));
                    self.list_sel = self.rows().iter().position(|r| *r == Row::Group(set)).unwrap_or(0);
                    self.mode = Mode::Sliders { set, advanced: adv };
                    self.selected = 0;
                }
            }
        }
    }

    fn set_page(&mut self, p: CreatorPage) {
        let i = PAGES159.iter().position(|x| *x == self.page).unwrap_or(0); // pers159
        self.tab_sel[i] = if self.mode == Mode::List { self.selected } else { self.list_sel };
        self.page = p;
        self.mode = Mode::List;
        let j = PAGES159.iter().position(|x| *x == p).unwrap_or(0); // pers159
        self.selected = self.tab_sel[j].min(self.rows().len().saturating_sub(1));
        self.user_zoom = 1.0;
        self.user_pitch = 0.0;
    }

    fn rows(&self) -> Vec<Row> {
        let c = &self.catalog;
        let set_idx = |n: &str| c.sets.iter().position(|s| s.name.eq_ignore_ascii_case(n));
        let set_sliders = |n: &str| -> Vec<Row> {
            set_idx(n)
                .map(|i| c.sets[i].morphs.iter().filter(|&&m| c.morphs[m].kind != SliderKind::Hidden).map(|&m| Row::Slider(m)).collect())
                .unwrap_or_default()
        };
        match self.mode {
            Mode::Sliders { set, advanced } => {
                let want = if advanced { SliderKind::Advanced } else { SliderKind::Basic };
                return c.sets.get(set).map(|s| s.morphs.iter().filter(|&&m| c.morphs[m].kind == want).map(|&m| Row::Slider(m)).collect()).unwrap_or_default();
            }
            // creator11: Head = style, colour, length; facial = the item (GUESSED sub page content)
            Mode::HairSub(0) => {
                let mut v = vec![Row::HairStyle, Row::HairColour];
                if c.hair_style(&self.look.hair).is_some_and(|h| h.length_slider) {
                    if let Some(m) = c.morphs.iter().position(|m| m.name == HAIR_LENGTH) {
                        v.push(Row::Slider(m));
                    }
                }
                return v;
            }
            Mode::HairSub(g) => return vec![Row::Facial(HAIR_GROUPS[(g as usize - 1).min(3)])],
            Mode::List | Mode::Confirm { .. } => {}
        }
        match self.page {
            CreatorPage::Preset => (0..c.presets.len()).map(Row::Preset).collect(),
            CreatorPage::Head => HEAD_SETS.iter().filter_map(|n| set_idx(n)).map(Row::Group).collect(),
            CreatorPage::Eyes => set_idx("Eyes").map(Row::Group).into_iter().chain([Row::EyeColour]).collect(),
            // creator11: retail HAIR = a plain list Head, Mustache, Beard, Sideburns, Eyebrows (VERIFIED on the retail frame)
            CreatorPage::Hair => (0..5u8).map(Row::HairGroup).collect(),
            CreatorPage::Body => {
                // fem157: Gender first; female shows the SR2 sliders, male the SR1 ones
                let mut v = set_sliders("Body");
                if crate::fem157::available() {
                    let fem = crate::fem157::is_female(&self.look);
                    v.retain(|r| match r { Row::Slider(m) => crate::fem157::show_slider(&c.morphs[*m].name, fem), _ => true });
                    v.insert(0, Row::Gender157);
                }
                v
            }
            CreatorPage::Skin => set_sliders("Skin"),
            CreatorPage::Personality if crate::pers159::voice165_on() => vec![Row::Walk159, Row::Taunt159, Row::Comp159], // pers165 VOICE165: no Voice row
            CreatorPage::Personality => vec![Row::Walk159, Row::Voice159, Row::Taunt159, Row::Comp159], // pers159
            CreatorPage::Quit => vec![Row::QuitRow],
        }
    }

    fn has_advanced(&self, set: usize) -> bool {
        self.catalog.sets.get(set).is_some_and(|s| s.morphs.iter().any(|&m| self.catalog.morphs[m].kind == SliderKind::Advanced))
    }

    fn facial_list(&self, f: Facial) -> (&[Choice], &str) {
        match f {
            Facial::Eyebrows => (&self.catalog.eyebrows, &self.look.eyebrows),
            Facial::Sideburns => (&self.catalog.sideburns, &self.look.sideburns),
            Facial::Mustache => (&self.catalog.mustaches, &self.look.mustache),
            Facial::Beard => (&self.catalog.beards, &self.look.beard),
        }
    }

    fn set_facial(&mut self, f: Facial, v: String) {
        match f {
            Facial::Eyebrows => self.look.eyebrows = v,
            Facial::Sideburns => self.look.sideburns = v,
            Facial::Mustache => self.look.mustache = v,
            Facial::Beard => self.look.beard = v,
        }
    }

    fn changed(&mut self) {
        self.dirty = true;
        self.modified = true;
    }

    fn rand(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    fn cycle(i: usize, n: usize, d: i32) -> usize {
        if n == 0 { 0 } else { (i as i32 + d).rem_euclid(n as i32) as usize }
    }

    /// Left / right on a row.
    fn adjust(&mut self, row: Row, d: i32) {
        match row {
            Row::Slider(m) => {
                let name = self.catalog.morphs[m].name.clone();
                let v = self.look.value(&self.catalog.morphs[m]);
                self.look.set(&name, ((v * 32.0).round() + d as f32) / 32.0);
                self.changed();
            }
            Row::EyeColour => {
                let i = self.catalog.eye_colours.iter().position(|e| e.name == self.look.eye_colour).unwrap_or(0);
                let n = Self::cycle(i, self.catalog.eye_colours.len(), d);
                self.look.eye_colour = self.catalog.eye_colours[n].name.clone();
                self.changed();
            }
            Row::HairStyle => {
                let i = self.catalog.hair.iter().position(|h| norm(&h.choice.name) == norm(&self.look.hair)).unwrap_or(0);
                let n = Self::cycle(i, self.catalog.hair.len(), d);
                self.look.hair = self.catalog.hair[n].choice.name.clone();
                self.changed();
            }
            Row::HairColour => {
                let i = self.catalog.hair_colours.iter().position(|h| h.name.eq_ignore_ascii_case(&self.look.hair_colour)).unwrap_or(0);
                let n = Self::cycle(i, self.catalog.hair_colours.len(), d);
                self.look.hair_colour = self.catalog.hair_colours[n].name.clone();
                self.changed();
            }
            Row::Facial(f) => {
                let (list, cur) = self.facial_list(f);
                let i = list.iter().position(|c| norm(&c.name) == norm(cur)).unwrap_or(0);
                let v = list.get(Self::cycle(i, list.len(), d)).map(|c| c.name.clone()).unwrap_or_default();
                self.set_facial(f, v);
                self.changed();
            }
            Row::Gender157 => {
                // fem157: either direction toggles
                let fem = crate::fem157::is_female(&self.look);
                self.look.set(crate::fem157::GENDER, if fem { 0.0 } else { 1.0 });
                self.changed();
            }
            Row::Walk159 => {
                // pers159: retail walk list of this body (male / female)
                let fem = crate::fem157::is_female(&self.look);
                crate::pers159::cycle(&mut self.look, fem, d);
                self.changed();
            }
            Row::Voice159 => {
                crate::pers159::cycle_voice(&mut self.look, d); // pers159: plays a sample line
                self.changed();
            }
            Row::Taunt159 | Row::Comp159 => {
                crate::pers159::cycle_action(&mut self.look, row == Row::Comp159, d); // pers159
                self.changed();
            }
            Row::Preset(_) | Row::Group(_) | Row::HairGroup(_) | Row::QuitRow => {}
        }
    }

    fn randomize(&mut self) {
        let rows = self.rows();
        let mut sliders: Vec<usize> = Vec::new();
        match (self.page, self.mode) {
            (_, Mode::Sliders { .. }) | (CreatorPage::Body | CreatorPage::Skin, _) => {
                sliders.extend(rows.iter().filter_map(|r| if let Row::Slider(m) = r { Some(*m) } else { None }));
            }
            (CreatorPage::Head | CreatorPage::Eyes, Mode::List) => {
                for r in &rows {
                    if let Row::Group(s) = r {
                        sliders.extend(self.catalog.sets[*s].morphs.iter().copied());
                    }
                }
                if self.page == CreatorPage::Eyes && !self.catalog.eye_colours.is_empty() {
                    let n = (self.rand() * self.catalog.eye_colours.len() as f32) as usize;
                    self.look.eye_colour = self.catalog.eye_colours[n.min(self.catalog.eye_colours.len() - 1)].name.clone();
                }
            }
            (CreatorPage::Hair, Mode::List | Mode::HairSub(_)) => {
                let pick = |me: &mut Self, n: usize, none_bias: f32| -> usize {
                    if n <= 1 || me.rand() < none_bias { 0 } else { 1 + ((me.rand() * (n - 1) as f32) as usize).min(n - 2) }
                };
                let h = pick(self, self.catalog.hair.len(), 0.05);
                self.look.hair = self.catalog.hair[h].choice.name.clone();
                let c = pick(self, self.catalog.hair_colours.len() + 1, 0.0).saturating_sub(1);
                if let Some(col) = self.catalog.hair_colours.get(c) {
                    self.look.hair_colour = col.name.clone();
                }
                for (f, bias) in [(Facial::Eyebrows, 0.0), (Facial::Sideburns, 0.5), (Facial::Mustache, 0.6), (Facial::Beard, 0.6)] {
                    let n = self.facial_list(f).0.len();
                    let i = pick(self, n, bias);
                    let v = self.facial_list(f).0.get(i).map(|c| c.name.clone()).unwrap_or_default();
                    self.set_facial(f, v);
                }
                if self.catalog.hair[h].length_slider
                    && let Some(m) = self.catalog.slider(HAIR_LENGTH).map(|m| m.name.clone())
                {
                    let v = self.rand();
                    self.look.set(&m, v);
                }
            }
            _ => return,
        }
        for m in sliders {
            let d = &self.catalog.morphs[m];
            if d.kind == SliderKind::Hidden {
                continue;
            }
            let name = d.name.clone();
            let r = self.rand();
            let v = match name.as_str() {
                // keep skin in a believable range
                "luminosity" => 0.12 + r * 0.45,
                "saturation" => 0.35 + r * 0.35,
                _ => r,
            };
            self.look.set(&name, v);
        }
        self.changed();
    }

    fn accept(&mut self) {
        let rows = self.rows();
        let row = rows.get(self.selected).copied();
        match self.mode {
            Mode::Confirm { what, yes } => {
                self.mode = Mode::List;
                if self.surgeon143 && what == Confirm::Quit {
                    // cam143: "save your changes before exiting?" YES = keep the new look, NO = the old one back
                    self.exit = if yes { CreatorExit::Start } else { CreatorExit::Quit };
                } else if yes {
                    match what {
                        Confirm::Preset(i) => self.choose_preset(i),
                        Confirm::Quit => self.exit = CreatorExit::Quit,
                        Confirm::Start => self.exit = CreatorExit::Start,
                    }
                }
            }
            Mode::Sliders { set, advanced } => {
                if self.has_advanced(set) {
                    self.mode = Mode::Sliders { set, advanced: !advanced };
                    self.selected = 0;
                }
            }
            Mode::HairSub(_) => {
                if let Some(r) = row {
                    self.adjust(r, 1);
                }
            }
            Mode::List => match row {
                Some(Row::HairGroup(g)) => {
                    self.list_sel = self.selected;
                    self.mode = Mode::HairSub(g);
                    self.selected = 0;
                }
                Some(Row::Preset(i)) => {
                    if self.modified {
                        self.mode = Mode::Confirm { what: Confirm::Preset(i), yes: false };
                    } else {
                        self.choose_preset(i);
                    }
                }
                Some(Row::Group(set)) => {
                    self.list_sel = self.selected;
                    self.mode = Mode::Sliders { set, advanced: false };
                    self.selected = 0;
                    self.user_zoom = 1.0;
                }
                Some(Row::QuitRow) => self.mode = Mode::Confirm { what: Confirm::Quit, yes: false },
                Some(r) => self.adjust(r, 1),
                None => {}
            },
        }
    }

    fn choose_preset(&mut self, i: usize) {
        if let Some(p) = self.catalog.presets.get(i).map(|p| p.name.clone()) {
            self.look.apply_preset(&p, &self.catalog);
            self.dirty = true;
            self.modified = false;
        }
    }

    fn back(&mut self) {
        match self.mode {
            Mode::Confirm { .. } => self.mode = Mode::List,
            Mode::Sliders { .. } | Mode::HairSub(_) => {
                self.mode = Mode::List;
                self.selected = self.list_sel;
                self.user_zoom = 1.0;
            }
            Mode::List => self.mode = Mode::Confirm { what: Confirm::Quit, yes: self.surgeon143 }, // cam143
        }
    }

    /// One action (keyboard, pad or frontend).
    pub fn act(&mut self, a: CreatorAction) -> CreatorExit {
        let rows = self.rows();
        let n = rows.len();
        if let Mode::Confirm { what, yes } = self.mode {
            match a {
                CreatorAction::Up | CreatorAction::Down | CreatorAction::Left | CreatorAction::Right => {
                    self.mode = Mode::Confirm { what, yes: !yes }
                }
                CreatorAction::Accept => self.accept(),
                CreatorAction::Back | CreatorAction::Cancel => self.back(),
                // creator7: Y on the start question = YES
                CreatorAction::StartGame if what == Confirm::Start => {
                    self.mode = Mode::Confirm { what, yes: true };
                    self.accept();
                }
                _ => {}
            }
            return std::mem::replace(&mut self.exit, CreatorExit::None);
        }
        match a {
            CreatorAction::Up => self.selected = Self::cycle(self.selected, n, -1),
            CreatorAction::Down => self.selected = Self::cycle(self.selected, n, 1),
            CreatorAction::Left | CreatorAction::Right => {
                let d = if a == CreatorAction::Left { -1 } else { 1 };
                if let Some(r) = rows.get(self.selected).copied() {
                    self.adjust(r, d);
                }
            }
            CreatorAction::PageLeft | CreatorAction::PageRight => {
                let pages = self.pages143();
                let i = pages.iter().position(|p| *p == self.page).unwrap_or(0);
                let d = if a == CreatorAction::PageLeft { -1 } else { 1 };
                self.set_page(pages[Self::cycle(i, pages.len(), d)]);
            }
            CreatorAction::Accept => self.accept(),
            CreatorAction::Back | CreatorAction::Cancel => self.back(),
            CreatorAction::Reset => {
                self.user_yaw = 0.0;
                self.user_zoom = 1.0;
                self.user_pitch = 0.0;
            }
            CreatorAction::Randomize => self.randomize(),
            // creator7: Y asks first (PLAYER_CREATION_LEAVE_FULL, YES/NO)
            CreatorAction::StartGame => self.mode = Mode::Confirm { what: Confirm::Start, yes: true },
            CreatorAction::OrbitLeft => self.user_yaw -= 0.2,
            CreatorAction::OrbitRight => self.user_yaw += 0.2,
            CreatorAction::OrbitUp => self.user_pitch = (self.user_pitch + 0.05).min(0.6),
            CreatorAction::OrbitDown => self.user_pitch = (self.user_pitch - 0.05).max(-0.4),
            CreatorAction::ZoomIn => self.user_zoom = (self.user_zoom / 1.15).max(0.45),
            CreatorAction::ZoomOut => self.user_zoom = (self.user_zoom * 1.15).min(2.5),
        }
        std::mem::replace(&mut self.exit, CreatorExit::None)
    }

    /// Frontend-compatible update: Some(look) when START GAME was chosen.
    /// A confirmed quit is reported by `finished()`.
    pub fn update(&mut self, input: CreatorInput<'_>) -> Option<PlayerLook> {
        self.orbit(input.mouse_dx, input.mouse_dy);
        for a in input.actions {
            match self.act(*a) {
                CreatorExit::Start => {
                    self.exit = CreatorExit::Start;
                    return Some(self.look.clone());
                }
                CreatorExit::Quit => self.exit = CreatorExit::Quit,
                CreatorExit::None => {}
            }
        }
        None
    }

    /// Mouse drag (pixels): rotate the body / camera.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.user_yaw += dx * 0.008;
        self.user_pitch = (self.user_pitch + dy * 0.003).clamp(-0.4, 0.6);
    }

    /// Mouse wheel steps (+ = closer).
    pub fn zoom(&mut self, steps: f32) {
        self.user_zoom = (self.user_zoom * 1.15f32.powf(-steps)).clamp(0.45, 2.5);
    }

    /// Keyboard (PC stand-ins for the pad): arrows/WASD move, Q/E tabs,
    /// Enter = A, Esc/Backspace = B, R/X = randomize, Y = start game,
    /// Z/C rotate, +/- zoom, Home resets the camera.
    pub fn key(&mut self, code: winit::keyboard::KeyCode) -> CreatorExit {
        use winit::keyboard::KeyCode as K;
        let a = match code {
            K::ArrowUp | K::KeyW => CreatorAction::Up,
            K::ArrowDown | K::KeyS => CreatorAction::Down,
            K::ArrowLeft | K::KeyA => CreatorAction::Left,
            K::ArrowRight | K::KeyD => CreatorAction::Right,
            K::KeyQ | K::PageUp => CreatorAction::PageLeft,
            K::KeyE | K::PageDown => CreatorAction::PageRight,
            K::Enter | K::NumpadEnter | K::Space => CreatorAction::Accept,
            K::Escape | K::Backspace => CreatorAction::Back,
            K::KeyR | K::KeyX => CreatorAction::Randomize,
            K::KeyY => CreatorAction::StartGame,
            K::KeyZ => CreatorAction::OrbitLeft,
            K::KeyC => CreatorAction::OrbitRight,
            K::Equal | K::NumpadAdd => CreatorAction::ZoomIn,
            K::Minus | K::NumpadSubtract => CreatorAction::ZoomOut,
            K::Home => CreatorAction::Reset,
            _ => return CreatorExit::None,
        };
        self.act(a)
    }

    // ------------------------------------------------------------ camera

    /// creator116: pages framed by the `Body` Creation_Interface record (mirrors camera_spec).
    fn body_framed(&self) -> bool {
        !matches!(self.mode, Mode::Sliders { .. })
            && matches!(self.page, CreatorPage::Preset | CreatorPage::Quit | CreatorPage::Body | CreatorPage::Skin)
    }

    fn camera_spec(&self) -> CameraSpec {
        let set_cam = |i: usize| self.catalog.sets.get(i).and_then(|s| s.camera);
        let named = |n: &str| self.catalog.set(n).and_then(|s| s.camera);
        let face = named("Face_Scale").unwrap_or(CameraSpec { distance: 1.0, angle: 0.23, offset_y: -0.1, rotation: 0.0 });
        let body = named("Body").unwrap_or(CameraSpec { distance: 1.5, angle: 0.23, offset_y: -0.4, rotation: 0.0 });
        match self.mode {
            Mode::Sliders { set, .. } => return set_cam(set).unwrap_or(face),
            Mode::Confirm { .. } | Mode::List | Mode::HairSub(_) => {}
        }
        match self.page {
            // creator10 (s10-creator_camera): Body Creation_Interface record = the retail
            // head-and-chest framing seen on the retail PRESETS frame.
            CreatorPage::Preset | CreatorPage::Quit => body,
            CreatorPage::Head => match self.rows().get(self.selected) {
                // creator11: the HEAD list keeps the Face_Scale view; each set's own close-up is used inside it (GUESSED)
                Some(Row::Group(_)) => face,
                _ => face,
            },
            CreatorPage::Eyes => named("Eyes").unwrap_or(face),
            // GUESSED: the Hair set has no Creation_Interface; a 3/4 head view.
            CreatorPage::Hair => CameraSpec { distance: 1.15, angle: 0.23, offset_y: -0.04, rotation: 0.55 },
            CreatorPage::Body => body, // creator10: retail record (was a guessed 2.6 m)
            CreatorPage::Skin => body,
            // pers159: whole body 3/4 view for the walk preview (GUESSED framing)
            CreatorPage::Personality => CameraSpec { distance: env_f32("STILWATER_PERS159_DIST", 4.6), angle: 0.10, offset_y: 0.0, rotation: env_f32("STILWATER_PERS159_ROT", 0.7) },
        }
    }

    /// Camera for this frame (pos, yaw deg, pitch deg, fov deg) framing the
    /// body at `anchor`: the page's camera spec plus the player's rotate /
    /// zoom, the body placed right of the menu panel. `dt` >= 1 snaps.
    pub fn camera(&mut self, aspect: f32, dt: f32) -> Option<(Vec3, f32, f32, f32)> {
        // pers159: walk / taunt / compliment preview of the selected PERSONALITY row
        let row159 = if self.page == CreatorPage::Personality && self.mode == Mode::List {
            match self.rows().get(self.selected) { Some(Row::Taunt159) => Some(1), Some(Row::Comp159) => Some(2), _ => Some(0) }
        } else { None };
        crate::pers159::creator_frame(row159, &self.look);
        let (feet, facing) = self.anchor?;
        let spec = self.camera_spec();
        let body116 = creator116_on() && self.body_framed(); // creator116 C2
        let goal = CamState {
            distance: spec.distance * self.user_zoom * env_f32("STILWATER_CREATOR_DIST", if body116 { DIST116 } else if creator115_on() { DIST115 } else { 1.0 }), // front15: tuning; cine115 #16; creator116
            angle: spec.angle + self.user_pitch,
            // creator10: Creation_Interface Offset_Y moves the EYE, the camera keeps looking at the
            // head (GUESSED reading; matches the retail PRESETS framing: head just above centre).
            target_y: spec.offset_y,
            yaw: spec.rotation + self.user_yaw - body_turn() + env_f32("STILWATER_CREATOR_YAWOFF", 0.0), // creator11; front14: tuning offset
        };
        let k = if dt >= 1.0 { 1.0 } else { 1.0 - (-dt * 7.0).exp() };
        let cur = match self.cam {
            Some(c) => CamState {
                distance: c.distance + (goal.distance - c.distance) * k,
                angle: c.angle + (goal.angle - c.angle) * k,
                target_y: c.target_y + (goal.target_y - c.target_y) * k,
                yaw: c.yaw + (goal.yaw - c.yaw) * k,
            },
            None => goal,
        };
        self.cam = Some(cur);
        let fwd = Vec3::new(-facing.sin(), 0.0, -facing.cos());
        let (s, c) = cur.yaw.sin_cos();
        // rotate the "in front of the body" direction around the body
        let dir_h = Vec3::new(fwd.x * c - fwd.z * s, 0.0, fwd.x * s + fwd.z * c).normalize_or_zero();
        let target = feet + Vec3::Y * (HEAD_Y + spec.offset_y * 0.2 + env_f32("STILWATER_CREATOR_TGT", 0.0)); // front15: TGT tuning // creator11: part of Offset_Y on the target puts the head above centre like retail (GUESSED split)
        let dir = dir_h * cur.angle.cos() + Vec3::Y * cur.angle.sin();
        let mut eye0 = target + dir * cur.distance + Vec3::Y * cur.target_y; // creator10
        let mut target = target;
        if body116 {
            // creator116: retail PRESETS framing (see DIST116): look at the head nearly level, slightly from below.
            target = feet + Vec3::Y * (HEAD_Y + env_f32("STILWATER_CREATOR_TGT", TGT116));
            let up = (cur.angle - spec.angle).sin() * cur.distance; // the player's RS pitch
            let h = cur.distance * (cur.angle - spec.angle).cos();
            eye0 = target + dir_h * h + Vec3::Y * (up - h * env_f32("STILWATER_CREATOR116_PITCH", PITCH116_DEG).to_radians().tan());
        }
        // fem157: the female BODY page frames head to hips (the SR2 body sliders change the torso), GUESSED framing
        let mut zoom157 = 1.0;
        if self.page == CreatorPage::Body && crate::fem157::is_female(&self.look) {
            let (drop, z) = crate::fem157::body_cam();
            let off = eye0 - target;
            target.y -= drop;
            eye0 = target + off * z;
            zoom157 = z;
        }
        // pers159: PERSONALITY frames the whole walking body (camera + target lowered to the hips, GUESSED)
        if self.page == CreatorPage::Personality && !body116 {
            let drop = env_f32("STILWATER_PERS159_DROP", 0.8);
            target.y -= drop;
            eye0.y -= drop;
        }
        // Shift the view so the body stands right of the panel (~62% of the width).
        let view = (target - eye0).normalize_or_zero();
        let right = view.cross(Vec3::Y).normalize_or_zero();
        let half_w = cur.distance * zoom157 * (CREATOR_FOV.to_radians() * 0.5).tan() * aspect.max(0.5);
        let shift = -right * half_w * 0.31; // creator11: retail head x ~800 (was 0.26 -> 760)
        let eye = eye0 + shift;
        let d = view;
        Some((eye, (-d.x).atan2(-d.z).to_degrees(), d.y.clamp(-1.0, 1.0).asin().to_degrees(), CREATOR_FOV))
    }
}

// ---------------------------------------------------------------- drawing

const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const GREY: [f32; 4] = [0.70, 0.70, 0.70, 1.0];
const GOLD: [f32; 4] = [0.86, 0.66, 0.14, 1.0];
const PANEL: [f32; 4] = [0.0, 0.0, 0.0, 0.62];

impl Creator {
    fn row_text(&self, r: Row) -> (String, String, Option<f32>) {
        let c = &self.catalog;
        let choice = |list: &[Choice], cur: &str| list.iter().find(|x| norm(&x.name) == norm(cur)).map(|x| x.display.clone()).unwrap_or_else(|| c.text("HAIR_CAT_NONE"));
        match r {
            Row::Preset(i) => {
                let p = &c.presets[i];
                let cur = if p.name.eq_ignore_ascii_case(&self.look.preset) { "*" } else { "" };
                (p.display.clone(), cur.into(), None)
            }
            Row::Group(s) => (c.sets[s].display.clone(), String::new(), None),
            Row::Slider(m) => {
                let d = &c.morphs[m];
                let label = if d.name == HAIR_LENGTH { c.text("PLAYER_CREATION_HAIR_LENGTH") } else { d.display.clone() };
                let v = self.look.value(d);
                (label, format!("{:.0}", v * 100.0), Some(v))
            }
            Row::EyeColour => (c.text("PLAYER_CREATION_COLOR"), choice(&c.eye_colours, &self.look.eye_colour), None),
            Row::HairStyle => {
                let v = c.hair_style(&self.look.hair).map(|h| h.choice.display.clone()).unwrap_or_else(|| c.text("HAIR_CAT_NONE"));
                (c.text("CUST_CAT_HAIR_HEAD"), v, None)
            }
            Row::HairColour => {
                let v = c.hair_colours.iter().find(|h| h.name.eq_ignore_ascii_case(&self.look.hair_colour)).map(|h| h.display.clone()).unwrap_or_default();
                (c.text("PLAYER_CREATION_COLOR"), v, None)
            }
            Row::Facial(f) => {
                let key = match f {
                    Facial::Eyebrows => "CUST_CAT_HAIR_EYEBROWS",
                    Facial::Sideburns => "CUST_CAT_HAIR_SIDEBURNS",
                    Facial::Mustache => "CUST_CAT_HAIR_MUSTACHE",
                    Facial::Beard => "CUST_CAT_HAIR_BEARD",
                };
                let (list, cur) = self.facial_list(f);
                (c.text(key), choice(list, cur), None)
            }
            Row::HairGroup(g) => (self.hair_group_label(g), String::new(), None),
            Row::QuitRow => (c.text("PLAYER_CREATION_MENU_7"), String::new(), None),
            Row::Walk159 => ("Walk Style".into(), crate::pers159::row_value(&self.look, crate::fem157::is_female(&self.look)), None), // pers159
            Row::Voice159 => ("Voice".into(), crate::pers159::voice_value(&self.look), None), // pers159
            Row::Taunt159 => ("Taunt".into(), crate::pers159::action_value(&self.look, false), None), // pers159
            Row::Comp159 => ("Compliment".into(), crate::pers159::action_value(&self.look, true), None), // pers159
            Row::Gender157 => ("Gender".into(), if crate::fem157::is_female(&self.look) { "Female" } else { "Male" }.into(), None), // fem157
        }
    }

    /// creator11: label of a HAIR list entry.
    fn hair_group_label(&self, g: u8) -> String {
        let key = match g {
            0 => "CUST_CAT_HAIR_HEAD",
            1 => "CUST_CAT_HAIR_MUSTACHE",
            2 => "CUST_CAT_HAIR_BEARD",
            3 => "CUST_CAT_HAIR_SIDEBURNS",
            _ => "CUST_CAT_HAIR_EYEBROWS",
        };
        self.catalog.text(key)
    }

    /// Renderer-neutral description of the screen.
    pub fn draw(&self, _width: u32, _height: u32) -> CreatorFrame {
        let c = &self.catalog;
        let header = match self.mode {
            Mode::Sliders { set, advanced } => {
                let kind = c.text(if advanced { "PLAYER_CREATION_ADVANCED" } else { "PLAYER_CREATION_BASIC" });
                let _ = kind; // creator10: panel title = the set name (retail look of sub pages GUESSED)
                c.sets[set].display.to_uppercase()
            }
            Mode::HairSub(g) => self.hair_group_label(g).to_uppercase(),
            _ => self.label159(self.page), // pers159
        };
        let rows = self
            .rows()
            .into_iter()
            .enumerate()
            .map(|(i, r)| {
                let (label, value, ratio) = self.row_text(r);
                DrawRow { label, value, selected: i == self.selected, ratio }
            })
            .collect();
        // creator10: retail hint slots (VERIFIED on the retail frames): A = SELECT on lists (blank on
        // slider pages), X = RANDOMIZE (blank on PRESETS), B = no label at the top level, Y = BEGIN GAME.
        // BACK on sub pages and the BASIC/ADVANCED toggle on A are GUESSED.
        let mut hints: Vec<(String, String)> = Vec::new();
        let slider_page = self.rows().iter().all(|r| matches!(r, Row::Slider(_))) && !self.rows().is_empty();
        match self.mode {
            Mode::Sliders { set, advanced } => {
                if self.has_advanced(set) {
                    hints.push(("A".into(), c.text(if advanced { "PLAYER_CREATION_BASIC" } else { "PLAYER_CREATION_ADVANCED" })));
                }
                hints.push(("B".into(), c.text("CONTROL_BACK")));
            }
            Mode::HairSub(_) => {
                hints.push(("A".into(), c.text("CONTROL_SELECT")));
                hints.push(("B".into(), c.text("CONTROL_BACK")));
            }
            _ if !slider_page => hints.push(("A".into(), c.text("CONTROL_SELECT"))),
            _ => {}
        }
        if !matches!(self.page, CreatorPage::Preset | CreatorPage::Quit) {
            hints.push(("X".into(), c.text("PLAYER_CREATION_RANDOMIZE"))); // creator7: X like the pad (R works too)
        }
        if self.surgeon143 {
            // cam143: retail surgeon hints are BACK and RESUME (0x822FD8B0)
            if self.mode == Mode::List { hints.push(("B".into(), c.text("CONTROL_BACK"))); }
            hints.push(("Y".into(), c.text("CONTROL_RESUME")));
        } else {
            hints.push(("Y".into(), c.text("CONTROL_BEGIN_GAME")));
        }
        if let Mode::Confirm { .. } = self.mode {
            // creator7: only the question's keys while it is open
            hints = vec![("A".to_string(), c.text("CONTROL_SELECT")), ("B".into(), c.text("CONTROL_BACK"))];
        }
        CreatorFrame { title: c.text(if self.surgeon143 { "SURGEON_STORE_NAME_1" } else { "PLAYER_CREATION_TITLE" }), page: self.page, header, selected: self.selected, rows, hints, warning: None }
    }

    /// creator10: overlay quads of the whole creator screen, laid out like the
    /// retail screen (measured on 1280x720 frames of the original game:
    /// _engine_scratch\creator10\thumbs). Title + 3-tab bar (prev / current /
    /// next with LT/RT), the centred panel with fleur-de-lis dividers, gold
    /// gradient selection bar, inline sliders, two hint rows. Positions are
    /// VERIFIED (measured); ornaments / button glyphs are drawn shapes until the
    /// retail atlas pieces are wired (GUESSED look).
    pub fn quads(&self, font: Option<&FontAtlas>, width: u32, height: u32) -> Vec<UiQuad> {
        let mut q = Vec::new();
        let Some(f) = font else { return q };
        let mut hits: Vec<([f32; 4], Hit)> = Vec::new(); // creator7: mouse targets
        let (w, h) = (width as f32, height as f32);
        // 1280x720 reference space, centred horizontally.
        let s = h / 720.0;
        let ox = (w - 1280.0 * s) * 0.5;
        let x_ = |x: f32| ox + x * s;
        let frame = self.draw(width, height);
        let cell = f.font.height().max(1) as f32;
        // cap height -> font pixel size (px_thin caps ~0.68 of the cell, GUESSED)
        let px_of = |cap: f32| cap * s / 0.68;
        let measure = |t: &str, cap: f32| f.font.measure(t) * px_of(cap) / cell;
        // text centred vertically on `yc` (reference px), x in screen px
        let ctext = |q: &mut Vec<UiQuad>, t: &str, x: f32, yc: f32, cap: f32, c: [f32; 4], align: Align, shadow: bool| {
            let px = px_of(cap);
            let y = yc * s - px * 0.56;
            if shadow {
                sr_ui::text(q, f, t, x + 1.5 * s, y + 1.5 * s, px, [0.0, 0.0, 0.0, c[3] * 0.85], align);
            }
            sr_ui::text(q, f, t, x, y, px, c, align);
        };
        let centred = |q: &mut Vec<UiQuad>, t: &str, xc: f32, yc: f32, cap: f32, c: [f32; 4], shadow: bool| {
            let tw = measure(t, cap);
            ctext(q, t, xc - tw * 0.5, yc, cap, c, Align::Left, shadow);
        };
        // horizontal gradient bar (stepped)
        let hgrad = |q: &mut Vec<UiQuad>, x: f32, y: f32, bw: f32, bh: f32, a: [f32; 4], b: [f32; 4]| {
            const N: usize = 16;
            for i in 0..N {
                let t = (i as f32 + 0.5) / N as f32;
                let c = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t, a[3] + (b[3] - a[3]) * t];
                let xa = (x + bw * i as f32 / N as f32).round(); // s27: no overlap (same doubled-alpha seams)
                let xb = (x + bw * (i + 1) as f32 / N as f32).round();
                q.push(UiQuad::solid(xa, y, (xb - xa).max(0.0), bh, c));
            }
        };
        let vgrad = |q: &mut Vec<UiQuad>, y0: f32, y1: f32, a0: f32, a1: f32| {
            const N: usize = 12;
            for i in 0..N {
                let t = (i as f32 + 0.5) / N as f32;
                // s27: strips overlapped by 0.5 px -> doubled alpha = thin dark lines across the
                // character's neck in creator close-ups (user). Edges now meet on whole pixels.
                let ya = ((y0 + (y1 - y0) * i as f32 / N as f32) * s).round();
                let yb = ((y0 + (y1 - y0) * (i + 1) as f32 / N as f32) * s).round();
                q.push(UiQuad::solid(0.0, ya, w, (yb - ya).max(0.0), [0.0, 0.0, 0.0, a0 + (a1 - a0) * t]));
            }
        };
        // fleur-de-lis divider (GUESSED shape: line + centre lozenge)
        let art = art();
        let divider = |q: &mut Vec<UiQuad>, xc: f32, yc: f32, half: f32| {
            if art.is_some() {
                // retail fleur (hud_sheet_13), 252 px wide on the 720p frame
                let _ = half;
                sprite(q, SHEET13, R_FLEUR, x_(xc - 126.0), (yc - 19.5) * s, 252.0 * s, 39.0 * s, [1.0, 1.0, 1.0, 1.0]);
                return;
            }
            q.push(UiQuad::solid(x_(xc - half), (yc - 0.5) * s, half * 2.0 * s, 1.5 * s, [0.75, 0.75, 0.75, 0.8]));
            q.push(UiQuad::solid(x_(xc - 60.0), (yc - 2.0) * s, 120.0 * s, 4.0 * s, [0.80, 0.80, 0.80, 0.85]));
            let mut d = UiQuad::solid(x_(xc - 7.0), (yc - 7.0) * s, 14.0 * s, 14.0 * s, [0.92, 0.92, 0.92, 1.0]);
            d.rotation = std::f32::consts::FRAC_PI_4;
            q.push(d);
        };
        // pad27: hint glyph for the current input device: retail pad sprite (PAD) or key cap /
        // mouse icon of the real binding (KBM, default). `left` = glyph left edge (reference px).
        use crate::input_device as idv;
        let act_of = |label: &str| match label {
            "A" => idv::Act::Accept,
            "B" => idv::Act::Back,
            "X" => idv::Act::Randomize,
            "RS" => idv::Act::ZoomRotate,
            _ => idv::Act::StartGame,
        };
        let pad = idv::using_pad() && !idv::using_ps(); // pspad179: PlayStation glyphs take the draw_act path, like the key caps
        let bw = |label: &str| -> f32 {
            if pad { if label == "RS" { 31.0 } else { 23.0 } } else { idv::glyph_w(f, idv::glyph(act_of(label)), 23.0 * s) / s }
        };
        let button = |q: &mut Vec<UiQuad>, left: f32, yc: f32, label: &str, c: [f32; 4], on: bool| {
            if !pad {
                idv::draw_act(q, f, act_of(label), x_(left), yc * s, 23.0 * s, on);
                return;
            }
            let xc = left + bw(label) * 0.5;
            if art.is_some() {
                let (sheet, r, d) = match (label, on) {
                    ("A", true) => (SHEET15, R_A, 23.0),
                    ("A", false) => (SHEET15, R_A_OFF, 23.0),
                    ("B", true) => (SHEET15, R_B, 23.0),
                    ("B", false) => (SHEET15, R_B_OFF, 23.0),
                    ("X", true) => (SHEET15, R_X, 23.0),
                    ("X", false) => (SHEET15, R_X_OFF, 23.0),
                    ("RS", _) => (SHEET15, R_RS, 31.0),
                    _ => (SHEET10, R_Y, 23.0),
                };
                sprite(q, sheet, r, x_(xc - d * 0.5), (yc - d * 0.5) * s, d * s, d * s, [1.0, 1.0, 1.0, 1.0]);
                return;
            }
            let c = if on { c } else { [0.45, 0.45, 0.45, 1.0] };
            let r = 11.0;
            q.push(UiQuad::solid(x_(xc - r), (yc - r) * s, 2.0 * r * s, 2.0 * r * s, [0.15, 0.15, 0.15, 1.0]));
            q.push(UiQuad::solid(x_(xc - r + 2.0), (yc - r + 2.0) * s, 2.0 * (r - 2.0) * s, 2.0 * (r - 2.0) * s, c));
            let tw = measure(label, 10.0);
            ctext(q, label, x_(xc) - tw * 0.5, yc, 10.0, if on { [0.05, 0.05, 0.05, 1.0] } else { [0.25, 0.25, 0.25, 1.0] }, Align::Left, false);
        };
        // creator10: gold / silver bevel caps (px_giantvar2 / px_giantvar over px_giantout), else px_thin
        let big = |q: &mut Vec<UiQuad>, t: &str, xc: f32, yc: f32, cap: f32, gold_text: bool| {
            let face = art.and_then(|a| if gold_text { a.gold.as_ref() } else { a.silver.as_ref() });
            match face {
                Some(g) => {
                    let gc = g.font.height().max(1) as f32;
                    let px = cap * s / 0.62; // GUESSED cap/cell ratio of the giant fonts
                    let tw = g.font.measure(t) * px / gc;
                    let (x, y) = (xc - tw * 0.5, yc * s - px * 0.52);
                    if let Some(o) = art.and_then(|a| a.outline.as_ref()) {
                        sr_ui::text(q, o, t, x, y, px, [1.0, 1.0, 1.0, 0.9], Align::Left);
                    }
                    sr_ui::text(q, g, t, x, y, px, [1.0, 1.0, 1.0, 1.0], Align::Left);
                }
                None => {
                    let c = if gold_text { [0.98, 0.78, 0.22, 1.0] } else { [0.62, 0.62, 0.62, 1.0] };
                    let tw = measure(t, cap);
                    ctext(q, t, xc - tw * 0.5, yc, cap, c, Align::Left, true);
                }
            }
        };
        let gold = [0.98, 0.78, 0.22, 1.0];
        let grey_tab = [0.62, 0.62, 0.62, 1.0];
        let row_grey = [0.36, 0.36, 0.36, 1.0]; // creator11: measured ~89/255 on the retail frames

        // Dark bands (top above the line, fade at the bottom).
        if creator116_on() {
            // creator116 (C2): retail bands measured on the recomp retail frame character-composite-alpha_frame701.jpg
            // (1280x720, white world behind = clean alpha read, VERIFIED): y 0..89 black 0.50, tab strip 93..130 0.43,
            // hint strip 574..617 0.44, 620..720 0.50; nothing above 574 (no gradient).
            q.push(UiQuad::solid(0.0, 0.0, w, 89.0 * s, [0.0, 0.0, 0.0, 0.50]));
            q.push(UiQuad::solid(0.0, 91.0 * s, w, 39.0 * s, [0.0, 0.0, 0.0, 0.43]));
            q.push(UiQuad::solid(0.0, 574.0 * s, w, 43.0 * s, [0.0, 0.0, 0.0, 0.44]));
            q.push(UiQuad::solid(0.0, 619.0 * s, w, h - 619.0 * s, [0.0, 0.0, 0.0, 0.50]));
        } else {
        q.push(UiQuad::solid(0.0, 0.0, w, 90.0 * s, [0.0, 0.0, 0.0, 0.55]));
        vgrad(&mut q, 520.0, 618.0, 0.0, 0.6);
        q.push(UiQuad::solid(0.0, 618.0 * s, w, h - 618.0 * s, [0.0, 0.0, 0.0, 0.7]));
        }
        q.push(UiQuad::solid(0.0, 89.0 * s, w, 2.0 * s, [0.55, 0.55, 0.55, 0.9]));
        q.push(UiQuad::solid(0.0, 617.0 * s, w, 2.0 * s, [0.55, 0.55, 0.55, 0.9]));

        // Title.
        if art.is_some() {
            sprite(&mut q, SHEET15, R_SWIRL_WIDE, x_(405.0), 44.0 * s, 470.0 * s, 46.0 * s, [0.25, 0.25, 0.25, 0.9]);
        }
        big(&mut q, &frame.title.to_uppercase(), x_(640.0), 66.0, 22.0, true);

        // Tab bar: < LT  prev  CURRENT  next  RT >
        let pages = self.pages143(); // cam143
        let n = pages.len();
        let pi = pages.iter().position(|p| *p == self.page).unwrap_or(0);
        let prev = pages[(pi + n - 1) % n];
        let next = pages[(pi + 1) % n];
        if !pad {
            // pad27: keyboard tabs = Q / E key caps with the retail arrows
            ctext(&mut q, "<", x_(398.0), 112.0, 11.0, [0.9, 0.9, 0.9, 1.0], Align::Left, true);
            ctext(&mut q, ">", x_(872.0), 112.0, 11.0, [0.9, 0.9, 0.9, 1.0], Align::Left, true);
            idv::draw_act(&mut q, f, idv::Act::PageLeft, x_(420.0), 112.0 * s, 24.0 * s, true);
            idv::draw_act(&mut q, f, idv::Act::PageRight, x_(838.0), 112.0 * s, 24.0 * s, true);
        } else if art.is_some() {
            sprite(&mut q, SHEET15, R_LT, x_(394.0), 98.0 * s, 60.0 * s, 28.0 * s, [1.0, 1.0, 1.0, 1.0]);
            sprite(&mut q, SHEET15, R_RT, x_(826.0), 98.0 * s, 60.0 * s, 28.0 * s, [1.0, 1.0, 1.0, 1.0]);
        } else {
            ctext(&mut q, "<", x_(396.0), 112.0, 11.0, [0.9, 0.9, 0.9, 1.0], Align::Left, false);
            ctext(&mut q, ">", x_(873.0), 112.0, 11.0, [0.9, 0.9, 0.9, 1.0], Align::Left, false);
        }
        for (bx, label, act) in [(418.0, "LT", CreatorAction::PageLeft), (828.0, "RT", CreatorAction::PageRight)] {
            if art.is_none() && pad {
                q.push(UiQuad::solid(x_(bx), 101.0 * s, 34.0 * s, 22.0 * s, [0.80, 0.80, 0.80, 1.0]));
                let tw = measure(label, 12.0);
                ctext(&mut q, label, x_(bx + 17.0) - tw * 0.5, 112.0, 12.0, [0.1, 0.1, 0.1, 1.0], Align::Left, false);
            }
            hits.push(([x_(bx - 20.0), 98.0 * s, 60.0 * s, 28.0 * s], Hit::Hint(act)));
        }
        for (xc, p, cap, c) in [(509.0, prev, 13.5, grey_tab), (640.0, self.page, 19.0, gold), (770.0, next, 13.5, grey_tab)] {
            let label = self.label159(p); // pers159
            // pers159: the long PERSONALITY label is scaled to fit between its neighbours (other tabs unchanged)
            let cap = if p == CreatorPage::Personality { let maxw = if p == self.page { 150.0 } else { 100.0 } * s; let tw = measure(&label, cap); if tw > maxw { cap * maxw / tw } else { cap } } else { cap };
            let _ = c;
            big(&mut q, &label, x_(xc), 112.0, cap, p == self.page);
            let tw = measure(&label, cap);
            let i = PAGES159.iter().position(|x| *x == p).unwrap_or(0); // pers159
            hits.push(([x_(xc) - tw * 0.5 - 6.0 * s, 98.0 * s, tw + 12.0 * s, 28.0 * s], Hit::Tab(i)));
        }

        // Panel: dividers, title plaque, rows, vertically centred on y 352.5.
        let rows = &frame.rows;
        let sliders = rows.iter().any(|r| r.ratio.is_some());
        let pitch = 27.67;
        let nr = rows.len().max(1) as f32;
        let first = 352.5 - ((nr - 1.0) * pitch + 135.0) * 0.5 + 87.0;
        let (pl, pr) = if sliders { (192.0, 529.0) } else { (231.0, 489.0) };
        let half = (pr - pl) * 0.5 + if sliders { 0.0 } else { 6.0 };
        // cine115 (#16): retail draws an opaque black panel behind the list (shot incoming_user_s115/07: RGB 0,0,0 inside,
        // edges x 230..515 / y 257..496 of the 1333x750 game frame = ref x pl-10 .. pr+5.5, y top divider+3 .. bottom
        // divider+14.5, VERIFIED by pixel scan on the PRESETS page; slider pages use the same margins, GUESSED).
        if creator115_on() {
            let (top, bot) = (first - 87.0 + 3.0, first + (nr - 1.0) * pitch + 48.0 + 14.5);
            q.push(UiQuad::solid(x_(pl - 10.0), top * s, (pr - pl + 15.5) * s, (bot - top) * s, [0.0, 0.0, 0.0, 1.0]));
        }
        divider(&mut q, 360.0, first - 87.0, half);
        // creator11: slider pages extend the dividers with thin fading rules out to the wide panel (retail BODY frame)
        let rules = |q: &mut Vec<UiQuad>, yc: f32| {
            if sliders {
                hgrad(q, x_(pl - 8.0), (yc - 0.5) * s, 52.0 * s, 1.0 * s, [0.6, 0.6, 0.6, 0.0], [0.6, 0.6, 0.6, 0.7]);
                hgrad(q, x_(pr - 44.0), (yc - 0.5) * s, 52.0 * s, 1.0 * s, [0.6, 0.6, 0.6, 0.7], [0.6, 0.6, 0.6, 0.0]);
            }
        };
        rules(&mut q, first - 87.0);
        // plaque behind the panel title (GUESSED: dark swirl -> dark strip)
        if art.is_some() {
            sprite(&mut q, SHEET15, R_SWIRL_SMALL, x_(237.0), (first - 64.0) * s, 246.0 * s, 44.0 * s, [0.5, 0.5, 0.5, 0.9]); // creator11: retail ~27/255
        } else {
            q.push(UiQuad::solid(x_(pl + 18.0), (first - 56.0) * s, (pr - pl - 36.0) * s, 28.0 * s, [0.12, 0.12, 0.12, 0.85]));
        }
        big(&mut q, &frame.header.to_uppercase(), x_(360.0), first - 42.0, 17.0, true);
        q.push(UiQuad::solid(x_(pl), (first - 16.5) * s, (pr - pl) * s, 1.5 * s, [0.80, 0.80, 0.80, 0.9]));
        for (i, r) in rows.iter().enumerate() {
            let yc = first + i as f32 * pitch;
            let (ry, rh) = ((yc - 13.5) * s, 27.0 * s);
            hits.push(([x_(pl), ry, (pr - pl) * s, rh], Hit::Row(i)));
            match r.ratio {
                Some(t) => {
                    let t = t.clamp(0.0, 1.0);
                    let lc = if r.selected { [0.96, 0.66, 0.16, 1.0] } else { row_grey };
                    // creator11: long labels (Hair Length) shrink to end before the left arrow
                    let lcap = { let w = measure(&r.label, 17.0); if w > (282.0 - pl - 4.0) * s { 17.0 * (282.0 - pl - 4.0) * s / w } else { 17.0 } };
                    ctext(&mut q, &r.label, x_(pl + 3.0), yc, lcap, lc, Align::Left, false);
                    let (bx, bw) = (309.0, 196.0);
                    let ac = if r.selected { [1.0, 1.0, 1.0, 1.0] } else { [0.35, 0.35, 0.35, 1.0] };
                    if art.is_some() {
                        sprite(&mut q, SHEET13, R_ARROW_L, x_(290.0), (yc - 7.5) * s, 12.0 * s, 15.0 * s, ac);
                        sprite(&mut q, SHEET13, R_ARROW_R, x_(512.0), (yc - 7.5) * s, 12.0 * s, 15.0 * s, ac);
                    } else {
                        ctext(&mut q, "<", x_(291.0), yc, 12.0, ac, Align::Left, false);
                        ctext(&mut q, ">", x_(513.0), yc, 12.0, ac, Align::Left, false);
                    }
                    hits.push(([x_(284.0), ry, 22.0 * s, rh], Hit::Step(i, -1)));
                    hits.push(([x_(507.0), ry, 22.0 * s, rh], Hit::Step(i, 1)));
                    hits.push(([x_(bx - 4.0), ry, (bw + 8.0) * s, rh], Hit::Bar(i, x_(bx), bw * s)));
                    if art.is_some() {
                        let r = if r.selected { R_BAR_GOLD } else { R_BAR_GREY };
                        sprite(&mut q, SHEET13, r, x_(bx), (yc - 3.5) * s, bw * s, 7.0 * s, [1.0, 1.0, 1.0, 1.0]);
                    } else if r.selected {
                        hgrad(&mut q, x_(bx), (yc - 3.5) * s, bw * t * s, 7.0 * s, [1.0, 0.90, 0.55, 1.0], [0.98, 0.78, 0.25, 1.0]);
                        hgrad(&mut q, x_(bx + bw * t), (yc - 3.5) * s, bw * (1.0 - t) * s, 7.0 * s, [0.96, 0.72, 0.16, 1.0], [0.80, 0.55, 0.08, 1.0]);
                    } else {
                        q.push(UiQuad::solid(x_(bx), (yc - 2.5) * s, bw * s, 5.0 * s, [0.30, 0.30, 0.30, 1.0]));
                    }
                    if art.is_some() {
                        sprite(&mut q, SHEET13, R_KNOB, x_(bx + bw * t - 4.0), (yc - 8.0) * s, 8.0 * s, 16.0 * s, [1.0, 1.0, 1.0, 1.0]);
                    } else {
                        q.push(UiQuad::solid(x_(bx + bw * t - 3.5), (yc - 7.0) * s, 7.0 * s, 14.0 * s, [1.0, 1.0, 1.0, 1.0]));
                    }
                }
                None => {
                    let tc = if r.selected {
                        if art.is_some() {
                            sprite(&mut q, SHEET13, R_SELECT, x_(pl), ry, (pr - pl) * s, rh, [1.0, 1.0, 1.0, 1.0]);
                        } else {
                            hgrad(&mut q, x_(pl), ry, (pr - pl) * s, rh, [0.99, 0.80, 0.30, 1.0], [0.72, 0.47, 0.03, 1.0]);
                        }
                        [0.0, 0.0, 0.0, 1.0]
                    } else {
                        row_grey
                    };
                    ctext(&mut q, &r.label, x_(pl + 4.0), yc, if r.selected { 18.0 } else { 15.0 }, tc, Align::Left, false);
                    if !r.value.is_empty() && r.value != "*" {
                        // choice rows keep their value on the right (creator10: GUESSED, retail lists show none)
                        let v = format!("<  {}  >", r.value);
                        ctext(&mut q, &v, x_(pr - 4.0), yc, 11.0, tc, Align::Right, false);
                        let vw = measure(&v, 11.0);
                        hits.push(([x_(pr - 4.0) - vw - 8.0 * s, ry, 30.0 * s, rh], Hit::Step(i, -1)));
                        hits.push(([x_(pr - 26.0), ry, 30.0 * s, rh], Hit::Step(i, 1)));
                    }
                }
            }
        }
        divider(&mut q, 360.0, first + (nr - 1.0) * pitch + 48.0, half);
        rules(&mut q, first + (nr - 1.0) * pitch + 48.0);

        // Hints: A select / X randomize (row 1), B / RS zoom-rotate / BEGIN GAME Y (row 2).
        let hint = |k: &str| frame.hints.iter().find(|(b, _)| b == k).map(|(_, l)| l.clone());
        let a_lbl = hint("A");
        let x_lbl = hint("X");
        let b_lbl = hint("B");
        // pad27: glyph widths differ per device (ENTER / ESC caps are wider than the pad faces):
        // left hints grow to the right, right hints to the left; pad positions are unchanged.
        let (wa, wx, wb, wr, wy) = (bw("A"), bw("X"), bw("B"), bw("RS"), bw("Y"));
        button(&mut q, 143.5, 596.0, "A", [0.30, 0.75, 0.20, 1.0], a_lbl.is_some());
        if let Some(l) = &a_lbl {
            let tx = 143.5 + wa + 5.5;
            ctext(&mut q, l, x_(tx), 596.0, 17.5, [0.95, 0.95, 0.95, 1.0], Align::Left, true);
            hits.push(([x_(140.0), 582.0 * s, ((tx - 140.0) * s + measure(l, 17.5)), 28.0 * s], Hit::Hint(CreatorAction::Accept)));
        }
        button(&mut q, 1136.5 - wx, 596.0, "X", [0.20, 0.55, 0.90, 1.0], x_lbl.is_some());
        if let Some(l) = &x_lbl {
            let tx = 1136.5 - wx - 5.5;
            ctext(&mut q, l, x_(tx), 596.0, 17.5, [0.95, 0.95, 0.95, 1.0], Align::Right, true);
            let lw = measure(l, 17.5);
            hits.push(([x_(tx) - lw, 582.0 * s, lw + (wx + 10.0) * s, 28.0 * s], Hit::Hint(CreatorAction::Randomize)));
        }
        button(&mut q, 163.5, 641.0, "B", [0.85, 0.20, 0.15, 1.0], b_lbl.is_some());
        if let Some(l) = &b_lbl {
            let tx = 163.5 + wb + 5.5;
            ctext(&mut q, l, x_(tx), 641.0, 17.5, [0.95, 0.95, 0.95, 1.0], Align::Left, true);
            hits.push(([x_(160.0), 627.0 * s, ((tx - 160.0) * s + measure(l, 17.5)), 28.0 * s], Hit::Hint(CreatorAction::Back)));
        }
        button(&mut q, 553.5, 641.0, "RS", [0.75, 0.75, 0.75, 1.0], true);
        ctext(&mut q, &self.catalog.text("CONTROL_ZOOM_AND_ROTATE"), x_(553.5 + wr + 5.5), 641.0, 17.5, [0.95, 0.95, 0.95, 1.0], Align::Left, true);
        button(&mut q, 1116.5 - wy, 641.0, "Y", [0.95, 0.80, 0.10, 1.0], true);
        let y_lbl = hint("Y").unwrap_or_default();
        let ty = 1116.5 - wy - 5.5;
        ctext(&mut q, &y_lbl, x_(ty), 641.0, 17.5, [0.95, 0.95, 0.95, 1.0], Align::Right, true);
        let yw = measure(&y_lbl, 17.5);
        hits.push(([x_(ty) - yw, 627.0 * s, yw + (wy + 10.0) * s, 28.0 * s], Hit::Hint(CreatorAction::StartGame)));

        // Confirm box (creator10: retail look not captured; same panel style, GUESSED).
        if let Mode::Confirm { what, yes } = self.mode {
            let key = match what {
                // cam143: retail strings; the save question on BACK is GUESSED (retail surgeon has no undo)
                Confirm::Preset(_) if self.surgeon143 => "SURGEON_PRESET_TEXT",
                Confirm::Quit if self.surgeon143 => "PLAYER_CREATION_SAVE_CHANGES_EXIT_TEXT_FULL",
                Confirm::Start if self.surgeon143 => "SURGEON_FINISHED_FULL",
                Confirm::Preset(_) => "PLAYER_CREATION_NEW_PRESET_TEXT_FULL",
                Confirm::Quit => "PLAYER_CREATION_QUIT_TO_MAIN_MENU_FULL",
                Confirm::Start => "PLAYER_CREATION_LEAVE_FULL",
            };
            let msg = self.catalog.text(key);
            let lines: Vec<&str> = msg.lines().collect();
            let bh = 110.0 + 26.0 * lines.len() as f32;
            let top = 352.5 - bh * 0.5;
            q.push(UiQuad::solid(0.0, 0.0, w, h, [0.0, 0.0, 0.0, 0.35]));
            q.push(UiQuad::solid(x_(340.0), top * s, 600.0 * s, bh * s, [0.0, 0.0, 0.0, 0.88]));
            divider(&mut q, 640.0, top, 300.0);
            divider(&mut q, 640.0, top + bh, 300.0);
            for (i, l) in lines.iter().enumerate() {
                centred(&mut q, l, x_(640.0), top + 34.0 + 26.0 * i as f32, 14.0, [0.95, 0.95, 0.95, 1.0], true);
            }
            let oy = top + bh - 34.0;
            for (i, (label, sel)) in [(self.catalog.text("CONTROL_YES"), yes), (self.catalog.text("CONTROL_NO"), !yes)].iter().enumerate() {
                let xc = 560.0 + 160.0 * i as f32;
                let lw = measure(label, 15.0);
                let (bx, bw) = (x_(xc) - lw * 0.5 - 24.0 * s, lw + 48.0 * s);
                hits.push(([bx, (oy - 14.0) * s, bw, 28.0 * s], if i == 0 { Hit::Yes } else { Hit::No }));
                let tc = if *sel {
                    hgrad(&mut q, bx, (oy - 13.5) * s, bw, 27.0 * s, [0.99, 0.80, 0.30, 1.0], [0.72, 0.47, 0.03, 1.0]);
                    [0.0, 0.0, 0.0, 1.0]
                } else {
                    row_grey
                };
                centred(&mut q, label, x_(xc), oy, 15.0, tc, false);
            }
        }
        q.retain(UiQuad::is_valid);
        *self.hits.borrow_mut() = hits;
        q
    }

    // ------------------------------------------------------------ mouse (creator7)

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        let confirm = matches!(self.mode, Mode::Confirm { .. });
        let inside = |r: &[f32; 4]| x >= r[0] && y >= r[1] && x <= r[0] + r[2] && y <= r[1] + r[3];
        // Last pushed on top; while a question is open only YES / NO count.
        self.hits.borrow().iter().rev().find(|(r, h)| inside(r) && (!confirm || matches!(h, Hit::Yes | Hit::No))).map(|(_, h)| *h)
    }

    fn set_bar(&mut self, i: usize, t: f32) {
        if let Some(Row::Slider(m)) = self.rows().get(i).copied() {
            let name = self.catalog.morphs[m].name.clone();
            self.look.set(&name, t.clamp(0.0, 1.0));
            self.changed();
        }
    }

    /// creator7: the mouse moved (window pixels): hovering a row selects it,
    /// a grabbed slider follows the mouse.
    pub fn mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = [x, y];
        if let Some((i, bx, bw)) = self.drag_bar {
            self.set_bar(i, (x - bx) / bw.max(1.0));
            return;
        }
        let n = self.rows().len();
        match (self.hit_at(x, y), self.mode) {
            (Some(Hit::Yes), Mode::Confirm { what, .. }) => self.mode = Mode::Confirm { what, yes: true },
            (Some(Hit::No), Mode::Confirm { what, .. }) => self.mode = Mode::Confirm { what, yes: false },
            (Some(Hit::Row(i) | Hit::Bar(i, ..) | Hit::Step(i, _)), Mode::List | Mode::Sliders { .. } | Mode::HairSub(_)) if i < n => self.selected = i,
            _ => {}
        }
    }

    /// creator7: left button pressed at the last `mouse_move` position.
    /// Returns (the press hit the creator's UI, what the frontend must do).
    /// A press that misses the UI is a camera drag (the caller orbits).
    pub fn mouse_down(&mut self) -> (bool, CreatorExit) {
        let [x, y] = self.mouse;
        let Some(hit) = self.hit_at(x, y) else {
            // a click beside an open question does nothing (no orbit either)
            return (matches!(self.mode, Mode::Confirm { .. }), CreatorExit::None);
        };
        let exit = match hit {
            Hit::Yes | Hit::No => {
                if let Mode::Confirm { what, .. } = self.mode {
                    self.mode = Mode::Confirm { what, yes: hit == Hit::Yes };
                }
                self.act(CreatorAction::Accept)
            }
            Hit::Tab(i) => {
                if PAGES159[i] != self.page { // pers159
                    self.set_page(PAGES159[i]);
                }
                CreatorExit::None
            }
            Hit::Row(i) => {
                if i == self.selected {
                    self.act(CreatorAction::Accept)
                } else {
                    self.selected = i;
                    CreatorExit::None
                }
            }
            Hit::Bar(i, bx, bw) => {
                self.selected = i;
                self.drag_bar = Some((i, bx, bw));
                self.set_bar(i, (x - bx) / bw.max(1.0));
                CreatorExit::None
            }
            Hit::Step(i, d) => {
                self.selected = i;
                self.act(if d < 0 { CreatorAction::Left } else { CreatorAction::Right })
            }
            Hit::Hint(a) => self.act(a),
        };
        (true, exit)
    }

    /// creator7: left button released (ends a slider drag).
    pub fn mouse_up(&mut self) {
        self.drag_bar = None;
    }
}

// ---------------------------------------------------------------- creator10: retail UI art

/// creator10: the retail creator's UI art. Fonts px_giantvar2 (gold caps: title,
/// current tab, panel title), px_giantvar (silver caps: neighbour tabs),
/// px_giantout (their dark outline) and the atlases hud_sheet_13 / 15 / 10 of
/// interface-backend.peg (fleur dividers, gold bars, slider arrows/knob,
/// button glyphs). Rects VERIFIED by dumping the PEGs (test
/// creator10_dump_ui_pegs); which font draws which text = matched by eye on the
/// retail frames (GUESSED but close).
pub struct CreatorArt {
    pub gold: Option<FontAtlas>,
    pub silver: Option<FontAtlas>,
    pub outline: Option<FontAtlas>,
    pub sheets: bool,
}

static ART: OnceLock<CreatorArt> = OnceLock::new();

pub const ART_PEG: &str = "interface-backend.peg_xbox2";
const SHEET13: (&str, f32, f32) = ("hud_sheet_13.tga", 512.0, 512.0);
const SHEET15: (&str, f32, f32) = ("hud_sheet_15.tga", 768.0, 512.0);
const SHEET10: (&str, f32, f32) = ("hud_sheet_10.tga", 512.0, 512.0);
// hud_sheet_13 pieces [x, y, w, h] (pixels)
const R_FLEUR: [f32; 4] = [2.0, 20.0, 257.0, 40.0]; // creator11: 260 caught the arrow's edge (white tick)
const R_ARROW_L: [f32; 4] = [261.0, 19.0, 16.0, 21.0];
const R_ARROW_R: [f32; 4] = [279.0, 19.0, 16.0, 21.0];
const R_KNOB: [f32; 4] = [351.0, 19.0, 11.0, 21.0];
const R_BAR_GOLD: [f32; 4] = [1.0, 84.0, 254.0, 9.0];
const R_BAR_GREY: [f32; 4] = [1.0, 96.0, 254.0, 8.0];
const R_SELECT: [f32; 4] = [1.0, 108.0, 138.0, 21.0];
// hud_sheet_15 pieces
const R_SWIRL_WIDE: [f32; 4] = [231.0, 148.0, 283.0, 87.0];
const R_SWIRL_SMALL: [f32; 4] = [516.0, 153.0, 184.0, 62.0];
const R_LT: [f32; 4] = [2.0, 437.0, 60.0, 28.0];
const R_RT: [f32; 4] = [2.0, 476.0, 60.0, 28.0];
const R_RS: [f32; 4] = [49.0, 386.0, 40.0, 39.0];
const R_A: [f32; 4] = [68.0, 456.0, 29.0, 29.0];
const R_A_OFF: [f32; 4] = [102.0, 456.0, 29.0, 29.0];
const R_B: [f32; 4] = [136.0, 456.0, 29.0, 29.0];
const R_B_OFF: [f32; 4] = [170.0, 458.0, 29.0, 29.0];
const R_X: [f32; 4] = [204.0, 458.0, 29.0, 29.0];
const R_X_OFF: [f32; 4] = [238.0, 458.0, 29.0, 29.0];
// hud_sheet_10
const R_Y: [f32; 4] = [167.0, 167.0, 47.0, 48.0];

fn load_art_font(assets: &crate::assets::Assets, renderer: &mut sr_render::Renderer, name: &str) -> Option<FontAtlas> {
    let data = assets.read(name).map_err(|e| log::warn!("creator10: font {name}: {e}")).ok()?;
    let font = sr_font::Font::parse(&data).map_err(|e| log::warn!("creator10: font {name}: {e}")).ok()?;
    let tex = assets.texture(&font.bitmap_name, &[font.peg_entry_name()])?;
    renderer.upload_overlay_texture(&tex);
    Some(FontAtlas::new(font, tex.width, tex.height))
}

/// creator10: upload the creator art once (called from Frontend::load_textures).
pub fn load_ui(assets: &crate::assets::Assets, renderer: &mut sr_render::Renderer) {
    if ART.get().is_some() {
        return;
    }
    let mut sheets = true;
    for (tex, _, _) in [SHEET13, SHEET15, SHEET10] {
        match assets.texture(tex, &[ART_PEG.to_owned()]) {
            Some(t) => renderer.upload_overlay_texture(&t),
            None => {
                log::warn!("creator10: {tex} not found");
                sheets = false;
            }
        }
    }
    let art = CreatorArt {
        gold: load_art_font(assets, renderer, "px_giantvar2.vf3_xbox2"),
        silver: load_art_font(assets, renderer, "px_giantvar.vf3_xbox2"),
        outline: load_art_font(assets, renderer, "px_giantout.vf3_xbox2"),
        sheets,
    };
    crate::ps_glyphs::upload(renderer); // pspad179
    crate::input_device::SHEETS.store(art.sheets, std::sync::atomic::Ordering::Relaxed); // pad27: glyph sprites ready
    log::info!("creator10: ui art sheets {} gold {} silver {} outline {}", art.sheets, art.gold.is_some(), art.silver.is_some(), art.outline.is_some());
    let _ = ART.set(art);
}

fn art() -> Option<&'static CreatorArt> {
    ART.get().filter(|a| a.sheets)
}

/// front27: the creator UI art (giant fonts + sheets) for the pause menu / dialogs.
pub(crate) fn ui_art() -> Option<&'static CreatorArt> {
    art()
}

/// A sprite of one of the art sheets at screen rect (x, y, w, h).
fn sprite(q: &mut Vec<UiQuad>, sheet: (&str, f32, f32), r: [f32; 4], x: f32, y: f32, w: f32, h: f32, c: [f32; 4]) {
    let mut u = UiQuad::solid(x, y, w, h, c);
    u.texture = Some(sheet.0.to_owned());
    u.uv = sr_ui::rect_uv([r[0] / sheet.1, r[1] / sheet.2, (r[0] + r[2]) / sheet.1, (r[1] + r[3]) / sheet.2]);
    q.push(u);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// creator116 (#16 C1): find the retail creator backdrop (graffiti brick wall, stoops + fire escapes, trees) near
    /// saintsrow_$player_start: meshes with graffiti-like textures and objects named like stairs / fire escapes.
    /// CREATOR116_R = radius (m, default 400) around CREATOR116_C="x,z" (engine, default player_start).
    #[test]
    #[ignore]
    fn creator116_scan() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { eprintln!("creator116: SR1_PACKFILES unset"); return };
        let assets = crate::assets::Assets::open(Some(std::path::Path::new(&dir)), &[], false).expect("assets");
        let c0 = std::env::var("CREATOR116_C").ok().and_then(|v| { let p: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect(); (p.len() == 2).then(|| glam::Vec2::new(p[0], p[1])) }).unwrap_or(glam::Vec2::new(642.57, -151.77));
        let r: f32 = std::env::var("CREATOR116_R").ok().and_then(|v| v.parse().ok()).unwrap_or(400.0);
        let tex_keys = ["graf", "tag", "mural", "paint", "spray"];
        let obj_keys = ["stair", "stoop", "step", "escape", "fire", "graf", "tag", "mural", "rowh", "brown", "tree"];
        let mut files: Vec<String> = assets.names().into_iter().filter(|n| n.ends_with(".bbchunk_xbox2")).collect();
        files.sort();
        for file in &files {
            let Ok(d) = assets.read(file) else { continue };
            let Ok(c) = sr_chunk::parse(&d) else { continue };
            let bmin = glam::Vec2::new(c.bounds_min[0], c.bounds_min[2]); let bmax = glam::Vec2::new(c.bounds_max[0], c.bounds_max[2]);
            let near = c0.clamp(bmin, bmax).distance(c0);
            if near > r { continue; }
            eprintln!("creator116 chunk: {file} near {near:.0} m bounds {:?}..{:?} objs {} meshes {}", c.bounds_min, c.bounds_max, c.objects.len(), c.meshes.len());
            for (mi, m) in c.meshes.iter().enumerate() {
                let ctr = (glam::Vec3::from(m.bounds_min) + glam::Vec3::from(m.bounds_max)) * 0.5;
                let dist = glam::Vec2::new(ctr.x, ctr.z).distance(c0);
                if dist > r { continue; }
                for sm in &m.submeshes {
                    let Some(t) = sm.texture.and_then(|i| c.texture_name(i)) else { continue };
                    let l = t.to_ascii_lowercase();
                    if tex_keys.iter().any(|k| l.contains(k)) {
                        let sz = glam::Vec3::from(m.bounds_max) - glam::Vec3::from(m.bounds_min);
                        let oname = c.objects.iter().find(|o| o.instance == Some(m.instance)).map_or("-", |o| o.name.as_str());
                        eprintln!("creator116 tex: {file}#{mi} {oname} [{t}] at ({:.1},{:.1},{:.1}) size ({:.1},{:.1},{:.1}) dist {dist:.0}", ctr.x, ctr.y, ctr.z, sz.x, sz.y, sz.z);
                    }
                }
            }
            for o in &c.objects {
                let l = o.name.to_ascii_lowercase();
                if !obj_keys.iter().any(|k| l.contains(k)) { continue; }
                let ctr = (glam::Vec3::from(o.bounds_min) + glam::Vec3::from(o.bounds_max)) * 0.5;
                let dist = glam::Vec2::new(ctr.x, ctr.z).distance(c0);
                if dist > r { continue; }
                eprintln!("creator116 obj: {file} {} at ({:.1},{:.1},{:.1}) dist {dist:.0}", o.name, ctr.x, ctr.y, ctr.z);
            }
        }
    }

    /// creator10: dump the UI atlases (interface*/hud*/cc_* PEGs) to out\interior10_peg\ to find the
    /// retail creator art. `test -p stilwater --bin stilwater creator10_dump_ui_pegs -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn creator10_dump_ui_pegs() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let Ok(packs) = sr_formats::vpp::PackSet::open_dir(&dir) else { return };
        let out = std::path::Path::new("out").join("interior10_peg");
        let _ = std::fs::create_dir_all(&out);
        let mut seen = std::collections::HashSet::new();
        for (a, e) in packs.by_extension("peg_xbox2") {
            let n = e.name.to_ascii_lowercase();
            if !(n.starts_with("px_") || n.starts_with("ige_") || n.starts_with("cellfont")) || !seen.insert(n.clone()) {
                continue;
            }
            let Ok(data) = a.read(e) else { continue };
            let Ok(list) = sr_formats::peg::entries(&data) else { continue };
            for t in &list {
                eprintln!("C10PEG {} {} {}x{} fmt {}", n, t.name, t.width, t.height, t.format);
                if let Ok(rgba) = sr_render::texture::from_peg(&data, t, false)
                    && matches!(rgba.format, sr_render::texture::TexFormat::Rgba8)
                {
                    let f = out.join(format!("{}__{}.png", n.trim_end_matches(".peg_xbox2"), t.name.replace(['/', '\\'], "_")));
                    let _ = sr_render::save_png(&f, rgba.width, rgba.height, &rgba.levels[0]);
                }
            }
        }
    }

    #[test]
    fn creator7_navpoints() {
        // play150: since creator116 (LOOKED vs retail shot 07) the creator stands in the retail street, not at the navpoint.
        let (spot, f) = creation_spot();
        let (s116, f116) = CREATOR116_SPOT.unwrap();
        assert!(spot == Vec3::from(s116) && (f - f116 - body_turn()).abs() < 1e-5);
        // saintsrow_$player_start <-642.568848 -3.85 -151.769379> [0.890113], engine x mirrored
        let (feet, f) = nav_spot(Vec3::new(-642.568_85, -3.85, -151.769_38), 0.890_113);
        assert!((feet - Vec3::new(642.568_85, -3.85, -151.769_38)).length() < 1e-3);
        let fwd = Vec3::new(-f.sin(), 0.0, -f.cos());
        assert!((fwd - Vec3::new(-0.890_113f32.sin(), 0.0, 0.890_113f32.cos())).length() < 1e-4);
        let (eye, yaw, _) = prologue_camera();
        assert!((eye - Vec3::new(685.670_35, -4.0 + 1.8, 53.274_483)).length() < 1e-3);
        let look = Vec3::new(-yaw.to_radians().sin(), 0.0, -yaw.to_radians().cos());
        assert!((look - Vec3::new(1.303_051f32.sin(), 0.0, (-1.303_051f32).cos())).length() < 1e-3);
    }

    #[test]
    fn key_weights_follow_full_and_nill() {
        let k = |full: f32, nill: f32| MorphKey { name: String::new(), hash: 0, full, nill, full_shader: 0.0, nill_shader: 0.0, variable: None };
        // "face width narrow" (full 0, nill .5) / "wide" (full 1, nill .5)
        assert_eq!(k(0.0, 0.5).weight(0.0), 1.0);
        assert_eq!(k(0.0, 0.5).weight(0.5), 0.0);
        assert_eq!(k(1.0, 0.5).weight(1.0), 1.0);
        assert_eq!(k(1.0, 0.5).weight(0.25), 0.0);
        // "brow depth flat" full -.5: half weight at the end of the slider
        assert!((k(-0.5, 0.5).weight(0.0) - 0.5).abs() < 1e-6);
        // muscle: full 1 nill 0
        assert!((k(1.0, 0.0).weight(0.75) - 0.75).abs() < 1e-6);
    }

    #[test]
    fn text_round_trip() {
        let mut l = PlayerLook::default();
        l.set("nose width", 0.8125);
        l.set("fat", 1.0);
        l.beard = "long goatee".into();
        l.hair_colour = "Strawberry Blonde".into();
        let back = PlayerLook::from_text(&l.to_text()).unwrap();
        assert_eq!(back, l);
        let semi = PlayerLook::from_text("hair=afro;slider.muscle=0.1").unwrap();
        assert_eq!(semi.hair, "afro");
        assert_eq!(semi.get("muscle"), Some(0.1));
        assert!(PlayerLook::from_text("sr1_player_look=99").is_err());
    }

    /// Real data: keys drive the screen, and different looks give different bodies.
    #[test]
    fn real_creator_flow() {
        let Some(dir) = std::env::var_os("SR1_PACKFILES").map(PathBuf::from) else { return };
        let (assets, catalog) = shared_assets(&dir).expect("assets");
        assert_eq!(catalog.presets.len(), 4);
        assert!(catalog.morphs.len() >= 70);
        assert!(catalog.hair.len() > 15 && catalog.beards.len() > 10 && catalog.hair_colours.len() == 16);
        assert_eq!(catalog.text("PLAYER_CREATION_MENU_2"), "HEAD");
        let mut c = Creator::new(assets.clone()).expect("creator");
        assert_eq!(c.page, CreatorPage::Preset);
        c.act(CreatorAction::PageRight);
        assert_eq!(c.page, CreatorPage::Head);
        c.act(CreatorAction::Up); // play150: Face Scaling is the LAST head row since creator10 (retail order, VERIFIED on the retail frame)
        c.act(CreatorAction::Accept); // Face Scaling sliders
        c.mark_preview_uploaded();
        let before = c.look().get("face width").unwrap();
        for _ in 0..6 {
            c.act(CreatorAction::Right);
        }
        assert!(c.look().get("face width").unwrap() > before + 0.15);
        assert!(c.preview_dirty());
        c.act(CreatorAction::Back);
        c.act(CreatorAction::PageLeft);
        c.act(CreatorAction::Down); // African American
        c.act(CreatorAction::Accept); // modified -> confirm
        c.act(CreatorAction::Left); // NO -> YES
        c.act(CreatorAction::Accept);
        assert_eq!(c.look().preset, "black1");
        // creator7: Y asks first (PLAYER_CREATION_LEAVE_FULL), Y / Enter again starts
        assert_eq!(c.act(CreatorAction::StartGame), CreatorExit::None);
        assert_eq!(c.act(CreatorAction::StartGame), CreatorExit::Start);
        // Morphs reach the vertices.
        let mut a = catalog.defaults();
        a.set("face width", 0.0);
        let mut b = a.clone();
        b.set("face width", 1.0);
        let (ca, _) = build_look(&assets, &catalog, &a).unwrap();
        let (cb, _) = build_look(&assets, &catalog, &b).unwrap();
        let body = |c: &Character| c.parts.iter().find(|p| p.mesh.starts_with("pc_body")).unwrap().vertices.iter().map(|v| v.position[0]).fold(0.0f32, |m, x| m.max(x.abs()));
        let moved: f32 = ca.parts[0].vertices.iter().zip(&cb.parts[0].vertices).map(|(x, y)| (x.position[0] - y.position[0]).abs()).fold(0.0, f32::max);
        assert!(moved > 0.005, "face width moved vertices by {moved}");
        assert!(body(&ca) > 0.1);
        let txt = b.to_text();
        assert_eq!(PlayerLook::from_text(&txt).unwrap(), b);
    }

    #[test]
    fn prettify_keys() {
        assert_eq!(prettify("PLAYER_MORPH_FACE_WIDTH_TEXT"), "Face Width");
        assert_eq!(prettify("HAIR_COLOR_LIGHT_BROWN"), "Light Brown");
    }

    #[test]
    fn strings_utf16() {
        let s = "\u{feff}A=b\r\nPLAYER_CREATION_MENU_2=HEAD\r\nX=one\\ntwo\r\n";
        let mut bytes = Vec::new();
        for u in s.encode_utf16() {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        let m = parse_strings(&bytes);
        assert_eq!(m.get("PLAYER_CREATION_MENU_2").map(String::as_str), Some("HEAD"));
        assert_eq!(m.get("X").map(String::as_str), Some("one\ntwo"));
    }
}
