// SPDX-License-Identifier: Apache-2.0
//! In-game HUD as screen-space quads.
//!
//! This crate has no GPU or packfile access: [`Hud::build`] turns a
//! [`HudState`] (fps, position, camera yaw, health, cash, time of day, ...)
//! into a list of [`UiQuad`]s in output pixels (origin top-left, y down).
//! `sr-render` draws them after the 3D pass (`Renderer::set_overlay`).
//!
//! # Game assets used (all verified by decoding them, see `docs/sr-ui.md`)
//! - `interface-map.peg_xbox2` / `mapsaintsrow.tga`: 2048x2048 DXT1 painted
//!   city map (the pause-menu map), north up. Used for the minimap.
//! - `interface-backend.peg_xbox2` / `hud_sheet_01.tga`: 768x512 DXT3 HUD
//!   atlas: white disc, black ring, white ring (two halves), the `N` badge
//!   and the white player arrow. Pixel rectangles in [`sprites`] were
//!   measured from the decoded alpha channel (connected components).
//! - Fonts (`misc.vpp_xbox2`, VF3 via `sr-font`): `px_hdg` (white fill) with
//!   `px_hdgoutline` (black outline drawn underneath) for cash and clock;
//!   `ug-debug` (outlined debug font) for the debug line.
//!
//! What is *not* from the game: the layout below (sizes and positions are
//! ours, loosely after the retail HUD: round minimap bottom-left, money top
//! right), the health arc colours, and the map projection constants, which
//! were fitted by eye against the chunk geometry (see [`MapProjection`]).

use sr_font::Font;
use std::collections::HashSet;
use std::f32::consts::TAU;

/// Reference output height for the layout constants (720p).
pub const REFERENCE_HEIGHT: f32 = 720.0;
/// hud17: 720p reference width (16:9).
pub const REFERENCE_WIDTH: f32 = 1280.0;

/// Clip mask applied in the fragment shader, in the quad's own frame
/// (before rotation). Angles are radians clockwise from "up" (12 o'clock).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum UiMask {
    #[default]
    None,
    /// Keep the inscribed ellipse (anti-aliased edge).
    Circle,
    /// Keep the pie slice `start..end` (`end` may exceed `start` by up to a
    /// full turn).
    Arc { start: f32, end: f32 },
    /// theme189: no clipping; the quad is added to the picture as light (black = nothing).
    Add,
}

impl UiMask {
    /// `[mode, a, b, 0]` as the overlay shader expects it.
    pub fn params(self) -> [f32; 4] {
        match self {
            UiMask::None => [0.0; 4],
            UiMask::Circle => [1.0, 0.0, 0.0, 0.0],
            UiMask::Arc { start, end } => [2.0, start, end, 0.0],
            UiMask::Add => [3.0, 0.0, 0.0, 0.0],
        }
    }
}

/// One screen-space quad.
#[derive(Clone, Debug, PartialEq)]
pub struct UiQuad {
    /// Top-left corner in pixels (before rotation).
    pub pos: [f32; 2],
    /// Width and height in pixels.
    pub size: [f32; 2],
    /// Texture coordinates of the corners: top-left, top-right,
    /// bottom-right, bottom-left. Arbitrary corners allow rotated/sheared
    /// sampling (the rotating minimap).
    pub uv: [[f32; 2]; 4],
    /// Overlay texture name (`Renderer::upload_overlay_texture`); `None` =
    /// plain colour.
    pub texture: Option<String>,
    /// sRGB colour multiplier, straight alpha.
    pub colour: [f32; 4],
    /// Rotation around the quad's centre, radians clockwise on screen.
    pub rotation: f32,
    pub mask: UiMask,
}

/// One corner of a quad, ready for a vertex buffer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UiVertex {
    /// Pixels, top-left origin.
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub colour: [f32; 4],
    /// Quad-local coordinates, -1..1 (x right, y down), for the mask.
    pub local: [f32; 2],
    pub mask: [f32; 4],
}

impl UiQuad {
    /// A plain colour rectangle.
    pub fn solid(x: f32, y: f32, w: f32, h: f32, colour: [f32; 4]) -> Self {
        Self {
            pos: [x, y],
            size: [w, h],
            uv: rect_uv([0.0, 0.0, 1.0, 1.0]),
            texture: None,
            colour,
            rotation: 0.0,
            mask: UiMask::None,
        }
    }

    /// A sprite drawn into the rectangle.
    pub fn sprite(sprite: &Sprite, x: f32, y: f32, w: f32, h: f32, colour: [f32; 4]) -> Self {
        Self { texture: Some(sprite.texture.to_owned()), uv: rect_uv(sprite.uv()), ..Self::solid(x, y, w, h, colour) }
    }

    /// A sprite centred on (`cx`, `cy`).
    pub fn sprite_centered(sprite: &Sprite, cx: f32, cy: f32, w: f32, h: f32, colour: [f32; 4]) -> Self {
        Self::sprite(sprite, cx - w * 0.5, cy - h * 0.5, w, h, colour)
    }

    pub fn rotated(mut self, radians: f32) -> Self {
        self.rotation = if radians.is_finite() { radians } else { 0.0 };
        self
    }

    pub fn masked(mut self, mask: UiMask) -> Self {
        self.mask = mask;
        self
    }

    pub fn centre(&self) -> [f32; 2] {
        [self.pos[0] + self.size[0] * 0.5, self.pos[1] + self.size[1] * 0.5]
    }

    /// Every number is finite and the size is not negative.
    pub fn is_valid(&self) -> bool {
        let f = |v: &[f32]| v.iter().all(|x| x.is_finite());
        f(&self.pos)
            && f(&self.size)
            && self.size[0] >= 0.0
            && self.size[1] >= 0.0
            && self.uv.iter().all(|u| f(u))
            && f(&self.colour)
            && self.rotation.is_finite()
            && f(&self.mask.params())
    }

    /// The four corners (TL, TR, BR, BL) after rotation.
    pub fn vertices(&self) -> [UiVertex; 4] {
        let [cx, cy] = self.centre();
        let (hw, hh) = (self.size[0] * 0.5, self.size[1] * 0.5);
        let (s, c) = self.rotation.sin_cos();
        let local = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
        let mask = self.mask.params();
        std::array::from_fn(|i| {
            let [lx, ly]: [f32; 2] = local[i];
            let (dx, dy) = (lx * hw, ly * hh);
            // Clockwise on screen (y down) is the usual rotation matrix.
            UiVertex {
                pos: [cx + dx * c - dy * s, cy + dx * s + dy * c],
                uv: self.uv[i],
                colour: self.colour,
                local: [lx, ly],
                mask,
            }
        })
    }
}

/// Corner UVs of an axis-aligned `[u0, v0, u1, v1]` rectangle.
pub fn rect_uv(r: [f32; 4]) -> [[f32; 2]; 4] {
    [[r[0], r[1]], [r[2], r[1]], [r[2], r[3]], [r[0], r[3]]]
}

/// A rectangle of a texture atlas, in atlas pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sprite {
    pub texture: &'static str,
    /// x, y, w, h in pixels.
    pub px: [u16; 4],
    /// Atlas width and height in pixels.
    pub atlas: [u16; 2],
}

impl Sprite {
    /// `[u0, v0, u1, v1]`.
    pub fn uv(&self) -> [f32; 4] {
        let (aw, ah) = (self.atlas[0].max(1) as f32, self.atlas[1].max(1) as f32);
        let [x, y, w, h] = self.px.map(f32::from);
        [x / aw, y / ah, (x + w) / aw, (y + h) / ah]
    }
}

/// HUD textures: (PEG file, texture name inside it).
pub const MAP_TEXTURE: (&str, &str) = ("interface-map.peg_xbox2", "mapsaintsrow.tga");
pub const SHEET_TEXTURE: (&str, &str) = ("interface-backend.peg_xbox2", "hud_sheet_01.tga");

/// hud16: blips + health cluster parts (hud_sheet_03) and the radar frame (hud_sheet_09).
pub const SHEET03_TEXTURE: (&str, &str) = ("interface-backend.peg_xbox2", "hud_sheet_03.tga");
pub const SHEET09_TEXTURE: (&str, &str) = ("interface-backend.peg_xbox2", "hud_sheet_09.tga");
pub const SHEET02_TEXTURE: (&str, &str) = ("interface-backend.peg_xbox2", "hud_sheet_02.tga");

/// Every texture the HUD can use besides font atlases.
/// homie30: follower portraits + slot circle + health arc (bitmap_sheets.xtbl hud_sheet_11, 256x512).
pub const SHEET11_TEXTURE: (&str, &str) = ("interface-backend.peg_xbox2", "hud_sheet_11.tga");
pub const HUD_TEXTURES: [(&str, &str); 6] = [MAP_TEXTURE, SHEET_TEXTURE, SHEET02_TEXTURE, SHEET03_TEXTURE, SHEET09_TEXTURE, SHEET11_TEXTURE]; // homie30: + sheet 11

/// Fonts the HUD uses (`<name>.vf3_xbox2`; atlas from the font header).
pub const FONT_DEBUG: &str = "ug-debug.vf3_xbox2";
pub const FONT_BIG: &str = "px_hdg.vf3_xbox2";
pub const FONT_BIG_OUTLINE: &str = "px_hdgoutline.vf3_xbox2";
/// cutscene10 (s10-fonts): retail thin body font, used for cutscene subtitles (role GUESSED).
pub const FONT_SUBTITLE: &str = "px_thin.vf3_xbox2";

/// Sprites measured on `hud_sheet_01.tga` (768x512) from the decoded alpha.
pub mod sprites {
    use super::Sprite;
    const T: &str = "hud_sheet_01.tga";
    const A: [u16; 2] = [768, 512];
    /// Solid white disc, 139 px.
    pub const DISC: Sprite = Sprite { texture: T, px: [153, 3, 139, 139], atlas: A };
    /// Thick black ring, 191 px outer diameter.
    pub const RING_BLACK: Sprite = Sprite { texture: T, px: [299, 5, 191, 191], atlas: A };
    /// White ring, 189 px (stored as two halves, rows 166..355; drawn as one).
    pub const RING_WHITE: Sprite = Sprite { texture: T, px: [6, 166, 189, 189], atlas: A };
    /// Round black badge with a white `N`.
    pub const NORTH: Sprite = Sprite { texture: T, px: [4, 484, 28, 28], atlas: A };
    /// White arrow pointing up (player marker).
    pub const ARROW: Sprite = Sprite { texture: T, px: [38, 482, 13, 18], atlas: A };
    // hud16: named cells from bitmap_sheets.xtbl (retail sprite sheet table), drawn 1:1 at 720p.
    /// Ornate frame of the health cluster.
    pub const HEALTH_BASE: Sprite = Sprite { texture: T, px: [0, 0, 150, 160], atlas: A };
    pub const SPRINT_FILL: Sprite = Sprite { texture: T, px: [200, 200, 108, 108], atlas: A };
    pub const SPRINT_BG: Sprite = Sprite { texture: T, px: [308, 200, 108, 108], atlas: A };
    pub const NOTORIETY_STAR: Sprite = Sprite { texture: T, px: [0, 384, 48, 48], atlas: A };
    pub const NOTORIETY_RIM: Sprite = Sprite { texture: T, px: [0, 432, 48, 48], atlas: A };
    pub const NOTORIETY_CROSS: Sprite = Sprite { texture: T, px: [48, 384, 48, 48], atlas: A };
    pub const NOTORIETY_CROWN: Sprite = Sprite { texture: T, px: [48, 432, 48, 48], atlas: A };
    const T3: &str = "hud_sheet_03.tga";
    const A3: [u16; 2] = [512, 512];
    /// police33: radar ring fill (bitmap_sheets.xtbl hud_sheet_01 hud_map_fill_bg / hud_map_fill_tint, 200 px).
    pub const MAP_FILL_BG: Sprite = Sprite { texture: T, px: [294, 0, 200, 200], atlas: A };
    pub const MAP_FILL_TINT: Sprite = Sprite { texture: T, px: [0, 160, 200, 200], atlas: A };
    pub const HEALTH_FILL_TINT: Sprite = Sprite { texture: T3, px: [384, 0, 122, 122], atlas: A3 };
    pub const HEALTH_FILL_BG: Sprite = Sprite { texture: T3, px: [384, 122, 126, 126], atlas: A3 };
    pub const HEALTH_WEAPON: Sprite = Sprite { texture: T3, px: [384, 248, 94, 94], atlas: A3 };
    pub const ICO_HEALTH: Sprite = Sprite { texture: T3, px: [478, 248, 26, 28], atlas: A3 };
    pub const ICO_SAINTS: Sprite = Sprite { texture: T3, px: [478, 276, 26, 25], atlas: A3 };
    pub const BLIP_WAYPOINT: Sprite = Sprite { texture: T3, px: [348, 252, 24, 24], atlas: A3 };
    pub const BLIP_KILL: Sprite = Sprite { texture: T3, px: [252, 13, 24, 24], atlas: A3 };
    pub const BLIP_LOCATION: Sprite = Sprite { texture: T3, px: [252, 157, 24, 24], atlas: A3 };
    pub const BLIP_MISSION_3SS: Sprite = Sprite { texture: T3, px: [149, 101, 38, 38], atlas: A3 };
    // hud17: weapon radial cells (bitmap_sheets.xtbl, hud_sheet_01).
    /// Dark translucent disc with black rim (one per radial slot).
    pub const RADIAL_CIRCLE: Sprite = Sprite { texture: T, px: [96, 448, 64, 64], atlas: A };
    /// Blue ring around the highlighted radial slot.
    pub const RADIAL_GLOW: Sprite = Sprite { texture: T, px: [352, 384, 96, 96], atlas: A };
    /// Dark disc in the radial centre.
    pub const RADIAL_STICK_EMPTY: Sprite = Sprite { texture: T, px: [448, 384, 64, 64], atlas: A };
    /// Radar ornate frame (hud_sheet_09 `hud_map_base`).
    pub const MAP_BASE: Sprite = Sprite { texture: "hud_sheet_09.tga", px: [256, 0, 220, 256], atlas: [512, 512] };
    pub const WPN_FIST: Sprite = Sprite { texture: "hud_sheet_02.tga", px: [0, 0, 84, 64], atlas: [512, 512] };
}

/// A VF3 font plus the name and size of its atlas texture.
#[derive(Clone, Debug)]
pub struct FontAtlas {
    pub font: Font,
    /// Overlay texture name of the atlas (the font's `bitmap_name`).
    pub texture: String,
    pub width: u32,
    pub height: u32,
}

impl FontAtlas {
    pub fn new(font: Font, width: u32, height: u32) -> Self {
        let texture = font.bitmap_name.clone();
        Self { font, texture, width: width.max(1), height: height.max(1) }
    }

    /// Parse a `.vf3_xbox2`/`.vf3_pc` file; the atlas size comes from the
    /// decoded atlas texture.
    pub fn parse(vf3: &[u8], atlas_width: u32, atlas_height: u32) -> Result<Self, sr_font::Error> {
        Ok(Self::new(Font::parse(vf3)?, atlas_width, atlas_height))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
    /// hud17: centred on x.
    Center,
}

/// Engine-space X/Z -> map texture UV (affine).
///
/// `u = u_per_x * x + u_off`, `v = v_per_z * z + v_off` (engine space: game X
/// mirrored; the map needs no rotation: engine +X is map right, engine +Z is
/// map down). Fitted by overlaying the rasterised render geometry of all 40
/// exterior chunks on `mapsaintsrow.tga` (`examples/map_calib.rs`); accurate to
/// roughly +-20 m by eye, not derived from game code.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapProjection {
    pub u_per_x: f32,
    pub u_off: f32,
    pub v_per_z: f32,
    pub v_off: f32,
}

impl Default for MapProjection {
    fn default() -> Self {
        // Fitted with `map_calib --overlay`: features (stadium, bridges,
        // airport, docks, east highway) line up within ~10-15 map texels
        // (2048 texels; one texel is ~1.8 m east-west, ~2.2 m north-south).
        // The painted map is stretched: ~3600 m per map width, ~4490 m per
        // map height. Map up = engine -Z.
        // radar19: REFIT. The old fit (2.7767e-4, 0.5108, -, 0.5452) put the map
        // ~90 m east / 25 m south of the real streets at the church (user: "minimap
        // icons not placed correctly at all"). New constants = FFT edge registration of
        // 10 top-down engine screenshots (x -1100..1100, z -2100..1700) against the
        // map; residual <= 2-8 m everywhere (/tmp/r19/reg.py, notes radar19.md).
        Self { u_per_x: 2.9862e-4, u_off: 0.52004, v_per_z: 2.2277e-4, v_off: 0.55045 }
    }
}

impl MapProjection {
    pub fn uv(&self, x: f32, z: f32) -> [f32; 2] {
        [self.u_per_x * x + self.u_off, self.v_per_z * z + self.v_off]
    }

    /// Engine-space X/Z direction that points to the top of the map (north).
    pub fn north(&self) -> [f32; 2] {
        // Moving -v on the map: dz = -1 / v_per_z.
        let dz = -self.v_per_z.signum();
        [0.0, dz]
    }
}

/// What the HUD shows this frame.
#[derive(Clone, Debug)]
pub struct HudState {
    pub fps: f32,
    /// Engine-space position of the player (or the free camera).
    pub position: [f32; 3],
    /// Camera yaw in degrees (`FlyCamera` convention: 0 looks down -Z, 90
    /// looks down -X).
    pub yaw_deg: f32,
    /// Chunk the position is in, if known.
    pub chunk: Option<String>,
    /// Short mode label (`FLY`, `WALK`, ...).
    pub mode: String,
    /// Health 0..1.
    pub health: f32,
    pub cash: i64,
    /// Time of day in hours, 0..24.
    pub hour: f32,
    /// hud16: sprint stamina 0..1 (inner orange arc of the health cluster).
    pub sprint: f32,
    /// hud16: respect 0..1 towards the next level (purple arc, lower left of the cluster).
    pub respect: f32,
    /// hud16: police / gang notoriety 0..5 (icons around the radar).
    pub police: u8,
    pub gang: u8,
    /// police33: notoriety bar progress towards the next icon 0..1 (arc on the radar ring; 0 = hidden).
    pub police_fill: f32,
    pub gang_fill: f32,
    /// hud16: gang emblem for gang notoriety: 0 Los Carnales (cross), 1 Vice Kings (crown), 2 Rollerz (rim).
    pub gang_kind: u8,
    /// hud16: weapons.xtbl name of the held weapon (None = fists).
    pub weapon: Option<String>,
    /// hud16: text right of the weapon disc ("x1", rounds).
    pub ammo_text: String,
    /// hud16: cash text alpha (retail shows the cash only for a while after it changes).
    pub cash_alpha: f32,
    /// hud17: weapon-select radial: one entry per arsenal slot (clockwise from
    /// north, xtbl XBox2 "Radial Menu" parts) and its alpha (0 = hidden).
    pub wsel: Vec<WselSlot>,
    pub wsel_alpha: f32,
    /// hud32: inner (smaller) radial ring = the item inventory (drugs.xtbl food / drinks / booze / weed),
    /// one entry per owned item, drawn at the xtbl Radial Menu SlotList placements.
    pub witems: Vec<WselItem>,
    /// hud18: radar blips (stores, cribs, activities, enemies, cops...), drawn
    /// on the map disc in order (later on top), clamped to the ring when asked.
    pub blips: Vec<RadarBlip>,
    /// homie30: follower slots left of the health cluster (max 3 in SP, xtbl HIN Follower 1..3).
    pub followers: Vec<FollowerSlot>,
    /// recruit167: slots drawn (live + empty, retail sub_822DEA08 draws an empty slot per free max-follower slot); 0 = live only.
    pub follower_max: usize,
    /// wheel168 (#307): retail item radial ("Drug Menu", 4 d-pad slots) shown with the weapon radial; None = hidden.
    pub drug168: Option<DrugMenu168>,
}

/// wheel168 (#307): the retail SR1 item radial (user_interface.xtbl XBox2 cluster "Drug Menu", VERIFIED): 4 slots North / East /
/// South / West = d-pad up / right / down / left, one item each (retail inventory node per slot, recomp sub_8245B518).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DrugMenu168 {
    /// drugs.xtbl `Bitmap` of the item in each slot (N, E, S, W).
    pub slots: [Option<String>; 4],
    /// Slot picked with the d-pad / arrow keys while the radial is held (retail: used on release).
    pub sel: Option<usize>,
    /// Retail selection arrow timer 1 -> 0 (radial_dpad_arrow fades out).
    pub arrow: f32,
    /// Pad glyph (retail radial_dpad) when true, the arrow-keys glyph (wheel168, GUESSED art) when false.
    pub pad: bool,
    /// Items can be used now (retail greys the icons otherwise, sub_8245C938).
    pub usable: bool,
    /// Display name of the picked item ("" = none).
    pub name: String,
}

/// hud18: one radar blip: engine X/Z position and the retail sprite
/// (hud_sheet_03 `map_*` cells from bitmap_sheets.xtbl).
#[derive(Clone, Debug, PartialEq)]
pub struct RadarBlip {
    pub x: f32,
    pub z: f32,
    pub sprite: Sprite,
    /// Size multiplier on top of the retail 1:1-at-720p size.
    pub scale: f32,
    /// Hidden beyond this many metres from the player.
    pub range: f32,
    /// Off-radar (but within `range`): pin to the ring edge (retail) instead of hiding.
    pub clamp: bool,
    pub colour: [f32; 4],
}

/// homie30: one follower (homie) slot of the health cluster (user_interface.xtbl HIN "Follower 1..3").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FollowerSlot {
    /// bitmap_sheets.xtbl hud_sheet_11 portrait name (`recruit_wb_m_black`, `recruit_story_troy`, ...).
    pub head: String,
    /// Health 0..1 (red arc, lower left of the circle).
    pub health: f32,
    /// Down: seconds left to revive (portrait fades, timer counts down; retail 30 s).
    pub down: Option<f32>,
}

/// homie30: hud_sheet_11 cell of a follower portrait / part (bitmap_sheets.xtbl, all 64x64).
pub fn follower_sprite(name: &str) -> Option<Sprite> {
    const CELLS: [(&str, u16, u16); 32] = [
        ("recruit_circle", 0, 0), ("recruit_bar_empty", 64, 0), ("recruit_bar_fill", 128, 0),
        ("recruit_wb_m_asian", 0, 64), ("recruit_wb_m_black", 64, 64), ("recruit_wb_m_hispanic", 128, 64), ("recruit_wb_m_white", 192, 64),
        ("recruit_wb_f_asian", 0, 128), ("recruit_wb_f_black", 64, 128), ("recruit_wb_f_hispanic", 128, 128), ("recruit_wb_f_white", 192, 128),
        ("recruit_ho_asian", 0, 192), ("recruit_ho_black", 64, 192), ("recruit_ho_hispanic", 128, 192), ("recruit_ho_white", 192, 192),
        ("recruit_story_bking", 0, 256), ("recruit_story_dex", 64, 256), ("recruit_story_jgat", 128, 256), ("recruit_story_julius", 192, 256),
        ("recruit_story_troy", 0, 320), ("recruit_homie_laura", 64, 320), ("recruit_homie_mascot", 128, 320), ("recruit_homie_lin", 192, 320),
        ("recruit_homie_sam", 0, 384), ("recruit_homie_will", 64, 384), ("recruit_homie_wong", 128, 384), ("recruit_story_aisha", 192, 384),
        ("recruit_drug_tobias", 0, 448), ("recruit_drug_marvin", 64, 448), ("recruit_homie", 192, 448), ("recruit_ho", 192, 448), ("recruit_empty", 192, 448),
    ];
    CELLS.iter().find(|c| c.0.eq_ignore_ascii_case(name)).map(|c| Sprite { texture: "hud_sheet_11.tga", px: [c.1, c.2, 64, 64], atlas: [256, 512] })
}

/// hud17: one weapon-select radial slot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WselSlot {
    /// Category label ("Melee", "Pistol", ...).
    pub category: String,
    /// weapons.xtbl name of the weapon in the slot (None = empty).
    pub weapon: Option<String>,
    /// (magazine, reserve) for guns; None for melee / single items.
    pub ammo: Option<(u32, u32)>,
    /// Equipped slot.
    pub selected: bool,
    /// Slot under the cursor of a hold-to-open selector (not yet equipped).
    pub highlight: bool,
}

/// hud32: one item of the inner radial ring.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WselItem {
    /// drugs.xtbl `Bitmap` (hud_sheet_02 cell, e.g. `40oz`, `ui_hud_inv_chicken`).
    pub bitmap: String,
    /// Display name (upper case, shown in the centre when highlighted).
    pub name: String,
    pub count: u32,
    pub highlight: bool,
}

impl Default for HudState {
    fn default() -> Self {
        Self {
            fps: 0.0,
            position: [0.0; 3],
            yaw_deg: 0.0,
            chunk: None,
            mode: "FLY".into(),
            health: 1.0,
            cash: 0,
            hour: 12.0,
            sprint: 1.0,
            respect: 0.0,
            police: 0,
            gang: 0,
            police_fill: 0.0,
            gang_fill: 0.0,
            gang_kind: 0,
            weapon: None,
            ammo_text: "x1".into(),
            cash_alpha: 1.0,
            wsel: Vec::new(),
            wsel_alpha: 0.0,
            witems: Vec::new(), // hud32
            blips: Vec::new(), // hud18
            followers: Vec::new(), // homie30
            follower_max: 0, // recruit167
            drug168: None, // wheel168
        }
    }
}

/// Layout knobs (pixels at 720p; scaled with the output height).
#[derive(Clone, Copy, Debug)]
pub struct HudConfig {
    /// Minimap radius.
    pub map_radius: f32,
    /// World metres from the minimap centre to its edge.
    pub map_view_m: f32,
    /// Rotate the map with the camera (else north up, arrow turns).
    pub map_rotates: bool,
    pub margin: f32,
    pub show_debug: bool,
    /// gfx53: Graphics > FPS Counter "On": just the frame rate, top left.
    pub show_fps: bool,
}

impl Default for HudConfig {
    fn default() -> Self {
        // hud16: radius 72 = hud_map_mask (144 px) drawn 1:1 at 720p like retail.
        Self { map_radius: 72.0, map_view_m: 65.0, /* radar19: start at the on-foot zoom (s18-radar_rules) */ map_rotates: true, margin: 28.0, show_debug: true, show_fps: false /* gfx53 */ }
    }
}

/// hud16: retail layout, 1280x720 reference pixels. Verified against retail
/// frames (recompiled game, _release_test bench_results 1920x1080 PNGs scaled
/// by 2/3) and `user_interface.xtbl` anchors; every HUD sprite is drawn 1:1
/// at 720p (sizes from `bitmap_sheets.xtbl`).
pub mod layout {
    /// Radar centre: xtbl Minimap (-456,207) from the screen centre; retail frame (183,569).
    pub const MAP_CENTRE: [f32; 2] = [184.0, 567.0];
    /// hud17: weapon radial centre: xtbl XBox2 Radial Menu (340,100) from the centre.
    pub const RADIAL_CENTRE: [f32; 2] = [980.0, 460.0];
    /// front23: the user sees the wheel right of centre with the xtbl offset; retail play shows it in the
    /// middle of the screen -> drawn at the screen centre (STILWATER_WHEEL_XTBL=1 = old xtbl spot).
    pub const RADIAL_SCREEN_CENTRE: [f32; 2] = [640.0, 360.0];
    /// s20-weapon_wheel_look: XTBL main placements, N, NE, E, SE, S, SW, W, NW.
    pub const RADIAL_SLOTS: [[f32; 2]; 8] = [[0.0, -120.0], [82.0, -82.0], [120.0, 0.0], [82.0, 82.0], [0.0, 120.0], [-82.0, 82.0], [-120.0, 0.0], [-82.0, -82.0]];
    /// s20-weapon_wheel_look: XTBL dim/background placements for the same order.
    pub const RADIAL_BACKGROUND_SLOTS: [[f32; 2]; 8] = [[0.0, -86.0], [58.0, -58.0], [86.0, 0.0], [58.0, 58.0], [0.0, 86.0], [-58.0, 58.0], [-86.0, 0.0], [-58.0, -58.0]];
    /// Health / weapon cluster centre (retail frame, disc centre).
    pub const CLUSTER_CENTRE: [f32; 2] = [1123.0, 123.0];
    /// Cash: right edge = xtbl Money x (536 from centre); top measured.
    pub const CASH_RIGHT_TOP: [f32; 2] = [1176.0, 181.0];
    /// Police notoriety slots around the radar (xtbl; retail stars sit exactly there).
    pub const POLICE_SLOTS: [[f32; 2]; 5] = [[-76.0, 46.0], [-44.0, 77.0], [0.0, 89.0], [44.0, 77.0], [76.0, 46.0]];
    /// Gang notoriety slots (xtbl).
    pub const GANG_SLOTS: [[f32; 2]; 5] = [[-76.0, -48.0], [-44.0, -79.0], [0.0, -91.0], [44.0, -79.0], [76.0, -48.0]];
    /// Health arc: top half, left to right (radians clockwise from up).
    pub const HEALTH_ARC: (f32, f32) = (1.5 * std::f32::consts::PI, 2.5 * std::f32::consts::PI);
    /// Respect arc: from the Saints icon (left, below centre) down round the bottom (GUESSED full span).
    pub const RESPECT_ARC: (f32, f32) = (245.0 * std::f32::consts::PI / 180.0, 115.0 * std::f32::consts::PI / 180.0);
}

/// play145 NOTOCOL145 (#239): retail gang / police notoriety bar colours. STILWATER_NOTOCOL145=0 = old (always red / light blue).
pub fn notocol145_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_NOTOCOL145").is_ok_and(|v| v.trim() == "0"))
}
/// hud16: health arc colour (retail red).
pub const HEALTH_RED: [f32; 4] = [0.85, 0.02, 0.02, 1.0];
/// hud16: respect arc colour (retail purple).
pub const RESPECT_PURPLE: [f32; 4] = [0.40, 0.08, 0.62, 1.0];

/// hud16: radar geometry for this frame (also used by mission blips).
#[derive(Clone, Copy, Debug)]
pub struct MapGeom {
    pub cx: f32,
    pub cy: f32,
    /// Map disc radius in pixels.
    pub r: f32,
    /// Output scale (height / 720).
    pub s: f32,
    /// Screen right / up in engine X/Z.
    pub right: [f32; 2],
    pub up: [f32; 2],
    pub m_per_px: f32,
    pub origin: [f32; 2],
}

impl MapGeom {
    /// Screen offset (pixels from the radar centre, y down) of engine X/Z `p`.
    pub fn offset(&self, x: f32, z: f32) -> [f32; 2] {
        let d = [x - self.origin[0], z - self.origin[1]];
        let sx = (d[0] * self.right[0] + d[1] * self.right[1]) / self.m_per_px;
        let sy = -(d[0] * self.up[0] + d[1] * self.up[1]) / self.m_per_px;
        [sx, sy]
    }
    /// Screen position of engine X/Z `p`, clamped to `limit` pixels from the
    /// centre (None when outside and `clamp` is false).
    pub fn screen(&self, x: f32, z: f32, limit: f32, clamp: bool) -> Option<[f32; 2]> {
        let [mut sx, mut sy] = self.offset(x, z);
        let len = (sx * sx + sy * sy).sqrt();
        if !len.is_finite() {
            return None;
        }
        if len > limit {
            if !clamp {
                return None;
            }
            sx *= limit / len;
            sy *= limit / len;
        }
        Some([self.cx + sx, self.cy + sy])
    }
}

/// HUD layout. Holds the fonts and which textures are resident; anything
/// missing degrades to plain colour quads (or no text) instead of failing.
#[derive(Clone, Debug, Default)]
pub struct Hud {
    pub config: HudConfig,
    pub projection: MapProjection,
    pub font_debug: Option<FontAtlas>,
    pub font_big: Option<FontAtlas>,
    pub font_big_outline: Option<FontAtlas>,
    pub font_subtitle: Option<FontAtlas>, // cutscene10: cutscene subtitles
    /// Texture names uploaded to the overlay (lower case).
    pub textures: HashSet<String>,
}

const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
/// hud17: alpha multiplier for the radar ornate frame (see minimap()).
pub const FRAME_ALPHA_BOOST: f32 = 1.6;

/// hud16: a 720p reference point (x, y) placed on a `w` x `h` output, anchored
/// to the screen centre so wide outputs keep the retail spacing.
pub fn place(p: [f32; 2], w: f32, h: f32) -> [f32; 2] {
    let s = (h / REFERENCE_HEIGHT).max(0.25);
    // hud17: anchor x to the nearer screen edge (left half -> left edge, right
    // half -> right edge) so narrower-than-16:9 windows (user s17 shot 1073x746)
    // keep the whole radar / cluster on screen; identical at 16:9.
    let x = if (p[0] - 640.0).abs() < 1.0 {
        w * 0.5
    } else if p[0] < 640.0 {
        p[0] * s
    } else {
        w - (REFERENCE_WIDTH - p[0]) * s
    };
    [x, h * 0.5 + (p[1] - 360.0) * s]
}

impl Hud {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record that `name` is resident on the GPU.
    pub fn add_texture(&mut self, name: &str) {
        self.textures.insert(name.to_ascii_lowercase());
    }

    pub fn has_texture(&self, name: &str) -> bool {
        self.textures.contains(&name.to_ascii_lowercase())
    }

    /// hud16: sprite quad centred at (`cx`, `cy`), drawn at `scale` x its pixel
    /// size (1.0 = retail 1:1 at 720p, times the output scale `s`). None when
    /// its sheet is not resident.
    pub fn sprite_at(&self, sp: &Sprite, cx: f32, cy: f32, scale: f32, colour: [f32; 4]) -> Option<UiQuad> {
        if !self.has_texture(sp.texture) {
            return None;
        }
        let (w, h) = (sp.px[2] as f32 * scale, sp.px[3] as f32 * scale);
        Some(UiQuad::sprite_centered(sp, cx, cy, w, h, colour))
    }

    /// hud16: radar geometry for this state and output size.
    pub fn map_geom(&self, state: &HudState, width: u32, height: u32) -> MapGeom {
        let (w, h) = (width as f32, height as f32);
        let s = (h / REFERENCE_HEIGHT).max(0.25);
        let [cx, cy] = place(layout::MAP_CENTRE, w, h);
        let r = self.config.map_radius * s;
        let cam = state.yaw_deg.to_radians();
        let north = self.projection.north();
        let north_yaw = (-north[0]).atan2(-north[1]);
        let view = if self.config.map_rotates { cam } else { north_yaw };
        MapGeom {
            cx,
            cy,
            r,
            s,
            right: [view.cos(), -view.sin()],
            up: [-view.sin(), -view.cos()],
            m_per_px: self.config.map_view_m / r.max(1.0),
            origin: [state.position[0], state.position[2]],
        }
    }

    /// Build the HUD for a `width` x `height` output.
    pub fn build(&self, state: &HudState, width: u32, height: u32) -> Vec<UiQuad> {
        let mut out = Vec::new();
        if width == 0 || height == 0 {
            return out;
        }
        let (w, h) = (width as f32, height as f32);
        let s = (h / REFERENCE_HEIGHT).max(0.25);
        let margin = self.config.margin * s;
        self.minimap(&mut out, state, width, height);
        self.cluster(&mut out, state, w, h, s);
        self.weapon_select(&mut out, state, w, h, s); // hud17

        // hud16: cash under the cluster, retail "$160.00" (white, black outline).
        let a = state.cash_alpha.clamp(0.0, 1.0);
        if a > 0.01 {
            let [x, y] = place(layout::CASH_RIGHT_TOP, w, h);
            let cash = format!("${}.00", group_thousands(state.cash));
            self.big_text(&mut out, &cash, x, y, 30.0 * s, [1.0, 1.0, 1.0, a], Align::Right);
        }

        // Top left: debug line.
        if self.config.show_debug {
            let p = state.position;
            let line = format!(
                "{:.0} FPS  POS {:.1} {:.1} {:.1}  YAW {:.0}  CHUNK {}  {}",
                state.fps,
                p[0],
                p[1],
                p[2],
                state.yaw_deg.rem_euclid(360.0),
                state.chunk.as_deref().unwrap_or("-"),
                state.mode
            );
            match &self.font_debug {
                Some(f) => {
                    let px = (f.font.height() as f32 * s).round().max(8.0);
                    text(&mut out, f, &line, margin * 0.5, margin * 0.5, px, WHITE, Align::Left);
                }
                None => out.push(UiQuad::solid(margin * 0.5, margin * 0.5, 8.0 * s, 8.0 * s, [1.0, 0.2, 0.2, 1.0])),
            }
        } else if self.config.show_fps { // gfx53: FPS counter only
            let line = format!("{:.0} FPS", state.fps);
            if let Some(f) = &self.font_debug {
                let px = (f.font.height() as f32 * s * 1.25).round().max(10.0);
                text(&mut out, f, &line, margin * 0.5, margin * 0.5, px, WHITE, Align::Left);
            }
        }
        out
    }

    /// hud16: retail radar: rotating map disc inside the ornate frame
    /// (hud_sheet_09 `hud_map_base`), N badge on the ring, yellow player
    /// arrow, notoriety icons on the xtbl slots.
    fn minimap(&self, out: &mut Vec<UiQuad>, state: &HudState, width: u32, height: u32) {
        let g = self.map_geom(state, width, height);
        let (cx, cy, r, s) = (g.cx, g.cy, g.r, g.s);
        let cam = state.yaw_deg.to_radians();
        let view = g.right[1].atan2(g.right[0]) * -1.0;

        // Map disc.
        let mut disc = UiQuad::solid(cx - r, cy - r, 2.0 * r, 2.0 * r, [0.1, 0.16, 0.2, 0.85]).masked(UiMask::Circle);
        if self.has_texture(MAP_TEXTURE.1) {
            let corner = |sx: f32, sy: f32| {
                let (dr, du) = (sx * g.m_per_px, -sy * g.m_per_px);
                let x = state.position[0] + g.right[0] * dr + g.up[0] * du;
                let z = state.position[2] + g.right[1] * dr + g.up[1] * du;
                self.projection.uv(x, z)
            };
            disc.texture = Some(MAP_TEXTURE.1.to_owned());
            disc.colour = [1.0, 1.0, 1.0, 1.0];
            disc.uv = [corner(-r, -r), corner(r, -r), corner(r, r), corner(-r, r)];
        }
        out.push(disc);

        // Ornate frame (its ring centre sits 127 px below the sprite top).
        let fb = sprites::MAP_BASE;
        if self.has_texture(fb.texture) {
            let (fw, fh) = (fb.px[2] as f32 * s, fb.px[3] as f32 * s);
            // hud17: retail blends in gamma space (X360); we blend in linear, which made the
            // 47%-alpha black filigree far too faint (user: 'no ornate frame'). Alpha x1.6
            // (clamped per pixel) = gamma-space look (retail bl_0: bg 75 -> frame ~30-40).
            out.push(UiQuad::sprite(&fb, cx - 111.0 * s, cy - 127.0 * s, fw, fh, [1.0, 1.0, 1.0, FRAME_ALPHA_BOOST]));
        } else if self.has_texture(SHEET_TEXTURE.1) {
            out.push(UiQuad::sprite_centered(&sprites::RING_BLACK, cx, cy, 2.0 * r * 1.05, 2.0 * r * 1.05, WHITE));
        }

        // hud18: retail blips (stores / cribs / activities / enemies / cops), pinned to the ring when off-radar.
        let lim = r;
        for b in &state.blips {
            let d = (b.x - state.position[0]).hypot(b.z - state.position[2]);
            if !(d <= b.range) {
                continue;
            }
            let Some([x, y]) = g.screen(b.x, b.z, lim, b.clamp) else { continue };
            match self.sprite_at(&b.sprite, x, y, s * b.scale, b.colour) {
                Some(q) => out.push(q),
                None => out.push(UiQuad::solid(x - 3.0 * s, y - 3.0 * s, 6.0 * s, 6.0 * s, b.colour)),
            }
        }

        // N badge on the black ring, player arrow.
        let arrow_rot = view - cam;
        if self.has_texture(SHEET_TEXTURE.1) {
            let north = self.projection.north();
            let (nx, ny) = screen_dir(north, g.right, g.up);
            let d = r * 0.97;
            out.push(UiQuad::sprite_centered(&sprites::NORTH, cx + nx * d, cy + ny * d, 22.0 * s, 22.0 * s, WHITE));
            out.push(UiQuad::sprite_centered(&sprites::ARROW, cx, cy, 13.0 * s, 18.0 * s, [1.0, 0.9, 0.05, 1.0]).rotated(arrow_rot));
        } else {
            let b = 8.0 * s;
            out.push(UiQuad::solid(cx - b * 0.5, cy - b, b, b * 2.0, [1.0, 0.95, 0.4, 1.0]).rotated(arrow_rot));
        }

        // police33: notoriety bars on the radar ring (retail: 'the Bar fills up, then one more icon'):
        // police along the bottom arc from the first star slot (left) to the last (right), gang along
        // the top arc. Colours GUESSED (police blue, gang red).
        // play145 NOTOCOL145 (#239): retail (exe sub_822EA408 / sub_822EAA20, VERIFIED): the gang bar has the gang's colour - Los
        // Carnales (167,0,0), Vice Kings (238,190,0), Rollerz (0,74,184) - police (0,11,80); each runs over its whole half of the
        // ring (left to right) on the black hud_map_fill_bg arc that ends 0.005 further. STILWATER_NOTOCOL145=0 = old.
        if notocol145_on() && self.has_texture(sprites::MAP_FILL_TINT.texture) {
            use std::f32::consts::PI;
            let c = |r: f32, g: f32, b: f32| [r / 255.0, g / 255.0, b / 255.0, 1.0];
            let gang = match state.gang_kind { 1 => c(238.0, 190.0, 0.0), 2 => c(0.0, 74.0, 184.0), _ => c(167.0, 0.0, 0.0) };
            for (fill, bottom, colour) in [(state.police_fill, true, c(0.0, 11.0, 80.0)), (state.gang_fill, false, gang)] {
                let f = fill.clamp(0.0, 1.0);
                if f <= 0.0 { continue; }
                for (sp, f, col) in [(sprites::MAP_FILL_BG, (f + 0.005).min(1.0), WHITE), (sprites::MAP_FILL_TINT, f, colour)] {
                    let (a, b) = if bottom { (1.5 * PI - PI * f, 1.5 * PI) } else { (1.5 * PI, 1.5 * PI + PI * f) };
                    out.push(UiQuad::sprite_centered(&sp, cx, cy, sp.px[2] as f32 * s, sp.px[3] as f32 * s, col).masked(UiMask::Arc { start: a, end: b }));
                }
            }
        } else if self.has_texture(sprites::MAP_FILL_TINT.texture) {
            let tint = sprites::MAP_FILL_TINT;
            let (lo, hi) = (2.0 * std::f32::consts::PI * 121.0 / 360.0, 2.0 * std::f32::consts::PI * 239.0 / 360.0);
            for (fill, bottom, colour) in [(state.police_fill, true, [0.35, 0.6, 1.0, 0.95]), (state.gang_fill, false, [0.95, 0.25, 0.2, 0.95])] {
                let f = fill.clamp(0.0, 1.0);
                if f <= 0.0 { continue; }
                // bottom: start at the left slot (239 deg clockwise from up) and grow towards 121 deg;
                // top: start at the left slot (301 deg) and grow clockwise over the top to 59 deg.
                let (a, b) = if bottom { (hi - (hi - lo) * f, hi) } else { let a0 = 2.0 * std::f32::consts::PI * 301.0 / 360.0; (a0, a0 + (hi - lo) * f) };
                out.push(UiQuad::sprite_centered(&tint, cx, cy, tint.px[2] as f32 * s, tint.px[3] as f32 * s, colour).masked(UiMask::Arc { start: a, end: b }));
            }
        }
        // Notoriety icons on the xtbl slots (police below, gang above).
        let gang_icon = match state.gang_kind {
            1 => sprites::NOTORIETY_CROWN,
            2 => sprites::NOTORIETY_RIM,
            _ => sprites::NOTORIETY_CROSS,
        };
        for (level, slots, icon) in [(state.police, layout::POLICE_SLOTS, sprites::NOTORIETY_STAR), (state.gang, layout::GANG_SLOTS, gang_icon)] {
            for slot in slots.iter().take(level.min(5) as usize) {
                let (x, y) = (cx + slot[0] * s, cy + slot[1] * s);
                match self.sprite_at(&icon, x, y, s * 0.8, WHITE) {
                    Some(q) => out.push(q),
                    None => out.push(UiQuad::solid(x - 8.0 * s, y - 8.0 * s, 16.0 * s, 16.0 * s, WHITE)),
                }
            }
        }
    }

    /// hud16: retail top-right cluster: ornate frame, red health arc (top),
    /// orange sprint arc inside it, purple respect arc (bottom left), grey
    /// weapon disc with the weapon icon, health / Saints icons and the ammo text.
    fn cluster(&self, out: &mut Vec<UiQuad>, state: &HudState, w: f32, h: f32, s: f32) {
        let [cx, cy] = place(layout::CLUSTER_CENTRE, w, h);
        let health = state.health.clamp(0.0, 1.0);
        if !self.has_texture(sprites::HEALTH_WEAPON.texture) || !self.has_texture(SHEET_TEXTURE.1) {
            // No atlases: a plain bar.
            let (bw, bh) = (110.0 * s, 8.0 * s);
            out.push(UiQuad::solid(cx - bw * 0.5, cy - 60.0 * s, bw, bh, [0.05, 0.05, 0.05, 0.7]));
            if health > 0.0 {
                out.push(UiQuad::solid(cx - bw * 0.5, cy - 60.0 * s, bw * health, bh, HEALTH_RED));
            }
            return;
        }
        let base = sprites::HEALTH_BASE;
        out.push(UiQuad::sprite(&base, cx - 75.0 * s, cy - 83.5 * s, base.px[2] as f32 * s, base.px[3] as f32 * s, WHITE));
        let (h0, h1) = layout::HEALTH_ARC;
        let ring = |sp: &Sprite, colour: [f32; 4], a: f32, b: f32| -> UiQuad {
            UiQuad::sprite_centered(sp, cx, cy, sp.px[2] as f32 * s, sp.px[3] as f32 * s, colour).masked(UiMask::Arc { start: a, end: b })
        };
        out.push(ring(&sprites::HEALTH_FILL_BG, WHITE, h0, h1));
        if health > 0.0 {
            out.push(ring(&sprites::HEALTH_FILL_TINT, HEALTH_RED, h0, h0 + (h1 - h0) * health));
        }
        out.push(UiQuad::sprite_centered(&sprites::SPRINT_BG, cx, cy, 108.0 * s, 108.0 * s, WHITE));
        let sprint = state.sprint.clamp(0.0, 1.0);
        if sprint > 0.0 {
            out.push(ring(&sprites::SPRINT_FILL, WHITE, h0, h0 + (h1 - h0) * sprint));
        }
        let respect = state.respect.clamp(0.0, 1.0);
        if respect > 0.0 {
            let (r0, r1) = layout::RESPECT_ARC;
            let a = r0 - (r0 - r1) * respect;
            out.push(ring(&sprites::HEALTH_FILL_BG, WHITE, a, r0));
            out.push(ring(&sprites::HEALTH_FILL_TINT, RESPECT_PURPLE, a, r0));
        }
        out.extend(self.sprite_at(&sprites::HEALTH_WEAPON, cx, cy, s, WHITE));
        // Weapon icon (hud_sheet_02 cell), fists when unarmed.
        let icon = weapon_icon(state.weapon.as_deref().unwrap_or("fist")).unwrap_or(sprites::WPN_FIST);
        out.extend(self.sprite_at(&icon, cx, cy, s * 0.72, WHITE));
        out.extend(self.sprite_at(&sprites::ICO_HEALTH, cx - 54.0 * s, cy - 9.0 * s, s, WHITE));
        out.extend(self.sprite_at(&sprites::ICO_SAINTS, cx - 53.0 * s, cy + 14.0 * s, s, WHITE));
        if !state.ammo_text.is_empty() {
            self.big_text(out, &state.ammo_text, cx + 47.0 * s, cy + 3.0 * s, 22.0 * s, WHITE, Align::Left);
        }
        self.followers(out, state, cx, cy, s); // homie30
    }

    /// homie30: retail follower slots (user_interface.xtbl XBox2 HIN cluster: Follower 1/2/3 at
    /// (-92,-25) (-146,-25) (-199,-25) from the cluster centre, Follower Head (0,-6) inside the slot).
    /// Parts from hud_sheet_11: recruit_circle disc, portrait, recruit_bar_empty / recruit_bar_fill
    /// (the arc hugs the lower-left quarter of the circle). GUESSED: the fill shrinks from the 9
    /// o'clock end towards 6 o'clock with health; a downed follower's portrait fades with the
    /// 30 s revive timer (HELP_TEXT_HOMIES "picture starts to fade and a timer counts down"),
    /// timer text under the slot.
    fn followers(&self, out: &mut Vec<UiQuad>, state: &HudState, cx: f32, cy: f32, s: f32) {
        if (state.followers.is_empty() && state.follower_max == 0) || !self.has_texture(SHEET11_TEXTURE.1) {
            return;
        }
        const SLOTS: [[f32; 2]; 3] = [[-92.0, -25.0], [-146.0, -25.0], [-199.0, -25.0]];
        // recruit167: empty slots after the live ones (retail sub_822DEA08 loop up to max followers). GUESSED art: the
        // slot disc + the grey (empty) health arc, no portrait.
        for off in SLOTS.iter().take(state.follower_max.min(3)).skip(state.followers.len()) {
            let (x, y) = (cx + off[0] * s, cy + off[1] * s);
            for n in ["recruit_circle", "recruit_bar_empty"] {
                if let Some(sp) = follower_sprite(n) { out.extend(self.sprite_at(&sp, x, y, s, WHITE)); }
            }
        }
        for (f, off) in state.followers.iter().zip(SLOTS) {
            let (x, y) = (cx + off[0] * s, cy + off[1] * s);
            let fade = f.down.map_or(1.0, |t| (t / 30.0).clamp(0.0, 1.0));
            if let Some(sp) = follower_sprite("recruit_circle") {
                out.extend(self.sprite_at(&sp, x, y, s, WHITE));
            }
            if let Some(sp) = follower_sprite(&f.head).or_else(|| follower_sprite("recruit_wb_m_black")) {
                out.extend(self.sprite_at(&sp, x, y - 6.0 * s, s, [1.0, 1.0, 1.0, fade]));
            }
            if let Some(sp) = follower_sprite("recruit_bar_empty") {
                out.extend(self.sprite_at(&sp, x, y, s, WHITE));
            }
            let h = if f.down.is_some() { 0.0 } else { f.health.clamp(0.0, 1.0) };
            if h > 0.0 && let Some(sp) = follower_sprite("recruit_bar_fill") {
                // arc: 6 o'clock (PI) .. 9 o'clock (1.5 PI), radians clockwise from up.
                let a0 = std::f32::consts::PI;
                let a1 = a0 + 0.5 * std::f32::consts::PI * h;
                out.push(UiQuad::sprite_centered(&sp, x, y, 64.0 * s, 64.0 * s, WHITE).masked(UiMask::Arc { start: a0 - 0.05, end: a1 + 0.02 }));
            }
            if let Some(t) = f.down {
                self.big_text(out, &format!("{}", t.ceil().max(0.0) as i32), x, y + 18.0 * s, 18.0 * s, WHITE, Align::Center);
            }
        }
    }

    /// s20-weapon_wheel_look: retail weapon-select radial. The centre and both
    /// placement rings are verified from user_interface.xtbl XBox2 "Radial
    /// Menu". The atlas cells are verified from hud_sheet_01/02. The exact
    /// runtime fade curve, text baseline, and whether retail prints magazine /
    /// reserve or a total are not recovered; those details remain explicitly
    /// marked as guesses below and are driven by existing HudState only.
    fn weapon_select(&self, out: &mut Vec<UiQuad>, state: &HudState, w: f32, h: f32, s: f32) {
        let a = state.wsel_alpha.clamp(0.0, 1.0);
        if a <= 0.01 || state.wsel.is_empty() || !self.has_texture(SHEET_TEXTURE.1) {
            return;
        }
        let anchor = if std::env::var("STILWATER_WHEEL_CENTRE").as_deref() == Ok("1") { layout::RADIAL_SCREEN_CENTRE } else { layout::RADIAL_CENTRE }; // coord29: user s29 "wheel belongs bottom right like before, not the middle" -> back to the xtbl spot; STILWATER_WHEEL_CENTRE=1 = front23 centre
        let [cx, cy] = place(anchor, w, h);
        let tint = |k: f32| [1.0, 1.0, 1.0, a * k];
        // front22: the XTBL "SlotList" inner ring (RADIAL_BACKGROUND_SLOTS) was
        // drawn as a second set of 8 discs = the user saw TWO wheels. Retail
        // shows one ring of 8 slot discs; SlotList has no bitmap of its own,
        // so it is not drawn (STILWATER_WHEEL_INNER=1 brings it back for A/B).
        // hud32: user s32 item 4: retail's smaller inner wheel holds the drugs / alcohol / food items
        // (user_interface.xtbl Radial Menu SlotList: r 86, scale 0.6, alpha 0.75), one owned item per
        // direction. STILWATER_WHEEL32=0 = old (no inner ring).
        let item_hl = state.witems.iter().position(|x| x.highlight);
        if wheel32_on() && !state.witems.is_empty() {
            for (i, it) in state.witems.iter().take(8).enumerate() {
                let [ox, oy] = layout::RADIAL_BACKGROUND_SLOTS[i];
                let (x, y) = (cx + ox * s, cy + oy * s);
                let on = it.highlight;
                if on {
                    out.extend(self.sprite_at(&sprites::RADIAL_GLOW, x, y, s * 0.6, tint(1.0)));
                }
                out.extend(self.sprite_at(&sprites::RADIAL_CIRCLE, x, y, s * 0.6, tint(if on { 1.0 } else { 0.75 })));
                if let Some(icon) = drug_icon(&it.bitmap) {
                    out.extend(self.sprite_at(&icon, x, y, s * if on { 0.55 } else { 0.45 }, tint(if on { 1.0 } else { 0.85 })));
                }
                if it.count > 1 {
                    self.big_text(out, &format!("x{}", it.count), x + 14.0 * s, y + 8.0 * s, 12.0 * s, tint(1.0), Align::Center);
                }
            }
        } else if std::env::var("STILWATER_WHEEL_INNER").as_deref() == Ok("1") {
            for (i, slot) in state.wsel.iter().take(8).enumerate() {
                let [ox, oy] = layout::RADIAL_BACKGROUND_SLOTS[i];
                let (x, y) = (cx + ox * s, cy + oy * s);
                let filled = slot.weapon.is_some();
                out.extend(self.sprite_at(&sprites::RADIAL_CIRCLE, x, y, s * 0.6,
                    tint(if filled { 0.75 } else { 0.55 })));
            }
        }
        out.extend(self.sprite_at(&sprites::RADIAL_STICK_EMPTY, cx, cy, s * 1.1, tint(0.9)));
        let active = state.wsel.iter().position(|x| x.highlight).or_else(|| state.wsel.iter().position(|x| x.selected));
        let active = if item_hl.is_some() { None } else { active }; // hud32: an inner item is under the cursor
        let active = if state.drug168.as_ref().is_some_and(|d| d.sel.is_some()) { None } else { active }; // wheel168: an item is picked
        for (i, slot) in state.wsel.iter().take(8).enumerate() {
            let [ox, oy] = layout::RADIAL_SLOTS[i];
            let (x, y) = (cx + ox * s, cy + oy * s);
            let on = active == Some(i);
            let filled = slot.weapon.is_some();
            // s20-weapon_wheel_look: retail highlight ring is behind the
            // icon so it cannot wash out a weapon silhouette.
            if on {
                out.extend(self.sprite_at(&sprites::RADIAL_GLOW, x, y, s * 0.78, tint(1.0)));
            }
            out.extend(self.sprite_at(&sprites::RADIAL_CIRCLE, x, y, s * 0.8, tint(if filled { 1.0 } else { 0.55 })));
            if let Some(icon) = slot.weapon.as_deref().and_then(weapon_icon) {
                out.extend(self.sprite_at(&icon, x, y, s * if on { 0.66 } else { 0.52 }, tint(if on { 1.0 } else { 0.8 })));
            }
            if let Some((mag, res)) = slot.ammo {
                // s20-weapon_wheel_look: baseline/font are not present in the
                // recovered XTBL. px_hdg is the existing retail HUD font;
                // keep the current compact text fallback until native capture.
                self.big_text(out, &format!("{} / {}", mag, res), x, y + 17.0 * s, 15.0 * s, tint(if on { 1.0 } else { 0.8 }), Align::Center);
            }
        }
        if let Some(dm) = state.drug168.as_ref() { // wheel168 (#307): retail item radial bottom right
            self.drug_menu168(out, dm, w, h, s, a);
        }
        let item168 = state.drug168.as_ref().filter(|d| d.sel.is_some() && !d.name.is_empty()).map(|d| d.name.clone()); // wheel168
        if let Some(n) = item168 {
            // wheel168: picked item name in the radial centre (GUESSED, retail text widget not recovered)
            self.big_text(out, &n, cx, cy, 13.0 * s, tint(1.0), Align::Center);
        } else if let Some(it) = item_hl.and_then(|i| state.witems.get(i)) {
            // hud32: highlighted inner item: category + item name in the centre (same widget as weapons).
            self.big_text(out, "DRUG", cx, cy - 9.0 * s, 15.0 * s, tint(1.0), Align::Center);
            self.big_text(out, &it.name, cx, cy + 8.0 * s, 13.0 * s, tint(1.0), Align::Center);
        } else if let Some(sl) = active.and_then(|i| state.wsel.get(i)) {
            // s20-weapon_wheel_look: category/name placement is a best-fit
            // fallback; the supplied retail evidence proves the categories,
            // but not this text widget's baseline or font.
            self.big_text(out, &sl.category.to_ascii_uppercase(), cx, cy - 9.0 * s, 15.0 * s, tint(1.0), Align::Center);
            if let Some(name) = sl.weapon.as_deref() {
                self.big_text(out, name, cx, cy + 8.0 * s, 13.0 * s, tint(1.0), Align::Center);
            }
        }
    }

    /// wheel168 (#307): retail item radial. VERIFIED: cluster "Drug Menu" XBox2 16:9 offset (485, 240) from the screen centre =
    /// (1125, 600) at 720p, parts North/East/South/West at 48 px, scale 0.9 (user_interface.xtbl); hud_sheet_01 cells drug_circle,
    /// drug_circle_glow, radial_dpad, radial_dpad_arrow (bitmap_sheets.xtbl); draw order from recomp sub_8229E600: centre glyph,
    /// arrow (timer), per slot glow (picked) + circle + item bitmap (grey when the item cannot be used). GUESSED: arrow position
    /// (retail table at radial+268 not decoded), arrow fade curve, the kbm arrow-keys glyph (wheel168 art).
    fn drug_menu168(&self, out: &mut Vec<UiQuad>, d: &DrugMenu168, w: f32, h: f32, s: f32, a: f32) {
        if !self.has_texture(SHEET_TEXTURE.1) {
            return;
        }
        let [cx, cy] = place([1125.0, 600.0], w, h);
        let tint = |k: f32| [1.0, 1.0, 1.0, a * k];
        let sp = |px: [u16; 4]| Sprite { texture: SHEET_TEXTURE.1, px, atlas: [768, 512] };
        let circle = sp([160, 384, 64, 64]);
        let glow = sp([224, 384, 64, 64]);
        let arrow = sp([64, 480, 32, 32]);
        // centre glyph: pad = retail radial_dpad, kbm = the generated arrow-keys cap set
        if d.pad || !self.has_texture(KEYS168_TEXTURE) {
            out.extend(self.sprite_at(&sp([96, 384, 64, 64]), cx, cy, s, tint(1.0)));
        } else {
            out.extend(self.sprite_at(&Sprite { texture: KEYS168_TEXTURE, px: [0, 0, 64, 64], atlas: [64, 64] }, cx, cy, s, tint(1.0)));
        }
        const SLOTS: [[f32; 2]; 4] = [[0.0, -48.0], [48.0, 0.0], [0.0, 48.0], [-48.0, 0.0]];
        if let Some(k) = d.sel.filter(|k| *k < 4) {
            let t = d.arrow.clamp(0.0, 1.0);
            if t > 0.0 {
                // GUESSED: the blue marker sits on the picked arm of the d-pad / on the picked key cap
                let off = if d.pad { [[0.0, -9.0], [9.0, 0.0], [0.0, 9.0], [-9.0, 0.0]][k] } else { KEYS168_CAPS[k] };
                out.extend(self.sprite_at(&arrow, cx + off[0] * s, cy + off[1] * s, s, tint(t * (2.0 - t))));
            }
        }
        for (k, o) in SLOTS.iter().enumerate() {
            let (x, y) = (cx + o[0] * s, cy + o[1] * s);
            if d.sel == Some(k) {
                out.extend(self.sprite_at(&glow, x, y, s * 0.9, tint(1.0)));
            }
            out.extend(self.sprite_at(&circle, x, y, s * 0.9, tint(1.0)));
            if let Some(icon) = d.slots[k].as_deref().and_then(drug_icon) {
                let c = if d.usable { tint(1.0) } else { [0.45, 0.45, 0.45, a * 0.8] };
                out.extend(self.sprite_at(&icon, x, y, s * 0.72, c));
            }
        }
    }

    /// Big outlined text (outline font underneath, fill on top).
    #[allow(clippy::too_many_arguments)]
    pub fn big_text(&self, out: &mut Vec<UiQuad>, s: &str, x: f32, y: f32, px: f32, colour: [f32; 4], align: Align) {
        if let Some(f) = &self.font_big_outline {
            text(out, f, s, x, y, px, [0.0, 0.0, 0.0, 0.9 * colour[3]], align);
        }
        if let Some(f) = &self.font_big.as_ref().or(self.font_debug.as_ref()) {
            text(out, f, s, x, y, px, colour, align);
        }
    }
}


/// hud18: retail radar / map icon cells of hud_sheet_03 (bitmap_sheets.xtbl, 512x512).
pub const MAP_ICONS: &[(&str, [u16; 4])] = &[
    ("map_store_cardealer_high", [5, 5, 38, 38]), ("map_store_cardealer_low", [5, 53, 38, 38]),
    ("map_store_clothing_high", [5, 101, 38, 38]), ("map_store_clothing_low", [5, 149, 38, 38]),
    ("map_store_clothing_mid", [5, 197, 38, 38]), ("map_store_gun", [5, 245, 38, 38]),
    ("map_store_hairsalon", [5, 293, 38, 38]), ("map_store_jewelry", [5, 341, 38, 38]),
    ("map_store_liqour", [5, 389, 38, 38]), ("map_store_mechanic", [5, 437, 38, 38]),
    ("map_store_movie", [53, 5, 38, 38]), ("map_store_music", [53, 53, 38, 38]),
    ("map_store_surgeon", [53, 101, 38, 38]), ("map_store_tattoo", [53, 149, 38, 38]),
    ("map_store_forgive", [53, 197, 38, 38]), ("map_store_food", [53, 245, 38, 38]),
    ("map_start_chopshop", [101, 5, 38, 38]), ("map_start_demoderby", [101, 53, 38, 38]),
    ("map_start_drugtrafficking", [101, 101, 38, 38]), ("map_start_escort", [101, 149, 38, 38]),
    ("map_start_hijacking", [101, 197, 38, 38]), ("map_start_hitman", [101, 245, 38, 38]),
    ("map_start_insfraud", [101, 293, 38, 38]), ("map_start_loanoffice", [101, 341, 38, 38]),
    ("map_start_pimping", [101, 389, 38, 38]), ("map_start_racing", [101, 437, 38, 38]),
    ("map_start_theft", [149, 5, 38, 38]), ("map_start_vandalism", [149, 53, 38, 38]),
    ("map_start_mission_3ss", [149, 101, 38, 38]), ("map_start_mission_lc", [149, 149, 38, 38]),
    ("map_start_mission_vk", [149, 197, 38, 38]), ("map_start_mission_wr", [149, 245, 38, 38]),
    ("map_start_stronghold_3ss", [149, 293, 38, 38]), ("map_start_stronghold_lc", [149, 341, 38, 38]),
    ("map_start_stronghold_vk", [149, 389, 38, 38]), ("map_start_stronghold_wr", [149, 437, 38, 38]),
    ("map_act_kill", [252, 13, 24, 24]), ("map_act_kill_up", [247, 55, 34, 34]), ("map_act_kill_down", [247, 103, 34, 34]),
    ("map_act_location", [252, 157, 24, 24]), ("map_act_location_up", [247, 199, 34, 34]), ("map_act_location_down", [247, 247, 34, 34]),
    ("map_act_protectacquire", [252, 301, 24, 24]),
    ("map_other_blip_human", [336, 0, 48, 48]), ("map_other_blip_vehicle", [336, 48, 48, 48]),
    ("map_other_blip_revive", [336, 96, 48, 48]), ("map_other_crib", [341, 197, 38, 38]),
    ("map_other_waypoint", [348, 252, 24, 24]), ("map_other_train", [341, 341, 38, 38]),
    ("map_other_save", [293, 437, 38, 38]), ("map_other_tutorial", [384, 342, 38, 38]),
    ("map_other_unlock", [422, 342, 38, 38]),
];

/// hud18: a named hud_sheet_03 map icon (see [`MAP_ICONS`]).
pub fn map_icon(name: &str) -> Option<Sprite> {
    MAP_ICONS.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, px)| Sprite { texture: "hud_sheet_03.tga", px: *px, atlas: [512, 512] })
}

/// hud16: weapon icon cell in hud_sheet_02 by weapons.xtbl name (cell names
/// and rectangles from bitmap_sheets.xtbl).
pub fn weapon_icon(name: &str) -> Option<Sprite> {
    let px: [u16; 4] = match name.trim().to_ascii_lowercase().as_str() {
        "fist" | "fists" | "unarmed" | "" => [0, 0, 84, 64],
        "baseball_bat" | "bat" => [85, 0, 84, 64],
        "knife" | "knifel" => [170, 0, 84, 64],
        "nightstick" => [255, 0, 84, 64],
        "tire_iron" => [340, 0, 84, 64],
        "stungun" | "stun_gun" => [425, 0, 84, 64],
        "grenade" => [0, 64, 84, 64],
        "pipe_bomb" | "bombsml" => [85, 64, 84, 64],
        "molotov" => [170, 64, 84, 64],
        "glock" | "glockl" | "tanya_pistol" => [255, 64, 84, 64],
        "beretta" => [340, 64, 84, 64],
        "desert eagle" | "desert_eagle" => [425, 64, 84, 64],
        "magnum" | "magnuml" => [0, 128, 84, 64],
        "pump_action_shotgun" => [85, 128, 84, 64],
        "twelve_gauge" => [170, 128, 84, 64],
        "spas12" | "spas12b" => [255, 128, 84, 64],
        "tec9" | "tec9b" => [340, 128, 84, 64],
        "mac10" | "mac10l" => [425, 128, 84, 64],
        "m16" => [0, 192, 84, 64],
        "ak47" | "ak47l" => [85, 192, 84, 64],
        "sniper_rifle" => [170, 192, 84, 64],
        "rpg_launcher" => [255, 192, 84, 64],
        "kabob" => [340, 192, 84, 64],
        "pimp_slap" => [425, 192, 84, 64],
        "40oz" => [0, 256, 64, 64],
        "gin_n_juice" => [64, 256, 64, 64],
        "krystal" => [128, 256, 64, 64],
        "hennessy" | "liquorbottle" => [192, 256, 64, 64],
        "pimpcane" => [256, 320, 84, 64],
        "desert_eagle_gold" => [340, 320, 84, 64],
        "rpg_laser" => [424, 320, 84, 64],
        _ => return None,
    };
    Some(Sprite { texture: "hud_sheet_02.tga", px, atlas: [512, 512] })
}

/// hud32: STILWATER_WHEEL32=0 = old radial (no inner item ring).
pub fn wheel32_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_WHEEL32").as_deref() != Ok("0"))
}

/// wheel168: overlay texture name of the generated keyboard arrow-keys glyph (hud.rs uploads [`keys168_rgba`]).
pub const KEYS168_TEXTURE: &str = "wheel168_arrowkeys.tga";
/// wheel168: key cap centres of the arrow-keys glyph relative to its centre (N up, E right, S down, W left), 720p px.
pub const KEYS168_CAPS: [[f32; 2]; 4] = [[0.0, -6.0], [12.0, 6.0], [0.0, 6.0], [-12.0, 6.0]];

/// wheel168 (#307, USER s168 "make one for kbm as well"): 64x64 RGBA arrow-keys glyph in the style of the retail radial_dpad
/// (hud_sheet_01 96,384: ~31 px grey metal, darker top 115 -> lighter bottom 172, black rim, 1:1 at 720p). GUESSED art: four
/// inverted-T key caps (Up over Left / Down / Right), each a rounded grey cap with a black rim, a light top bevel and a dark
/// arrow legend. 4x4 supersampled.
pub fn keys168_rgba() -> (u32, u32, Vec<u8>) {
    const N: usize = 64;
    const SS: usize = 4;
    // caps: (x0, y0) top-left in px, 11 x 11
    let caps: [(f32, f32, usize); 4] = [(26.5, 20.5, 0), (38.5, 32.5, 1), (26.5, 32.5, 2), (14.5, 32.5, 3)];
    let (cw, rr) = (11.0f32, 2.2f32);
    let mut out = vec![0u8; N * N * 4];
    for py in 0..N {
        for px in 0..N {
            let mut acc = [0.0f32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = px as f32 + (sx as f32 + 0.5) / SS as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / SS as f32;
                    let mut c = [0.0f32; 4];
                    for &(x0, y0, dir) in &caps {
                        // signed distance to the rounded cap rectangle
                        let (hx, hy) = (cw * 0.5, cw * 0.5);
                        let (qx, qy) = ((x - (x0 + hx)).abs() - (hx - rr), (y - (y0 + hy)).abs() - (hy - rr));
                        let dist = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - rr;
                        if dist > 0.0 { continue; }
                        let v = ((y - y0) / cw).clamp(0.0, 1.0);
                        let g = 115.0 + 57.0 * v; // retail radial_dpad ramp
                        let mut col = [g, g * 0.985, g * 0.96, 255.0];
                        if dist > -1.1 {
                            col = [4.0, 6.0, 8.0, 255.0]; // black rim
                        } else if (y - y0) < 2.3 && dist > -3.0 {
                            col = [200.0, 200.0, 196.0, 255.0]; // top bevel highlight
                        }
                        // arrow legend: small dark triangle pointing `dir`
                        let (lx, ly) = (x - (x0 + hx), y - (y0 + hy));
                        let (u, w2) = match dir { 0 => (-ly, lx), 1 => (lx, ly), 2 => (ly, lx), _ => (-lx, ly) };
                        if u > -1.6 && u < 2.0 && w2.abs() < (2.0 - u) * 0.95 {
                            col = [36.0, 36.0, 40.0, 255.0];
                        }
                        c = col;
                    }
                    for i in 0..4 { acc[i] += c[i]; }
                }
            }
            let n = (SS * SS) as f32;
            let a = acc[3] / n;
            let o = (py * N + px) * 4;
            if a > 0.0 {
                for i in 0..3 { out[o + i] = (acc[i] / n * 255.0 / a).round().clamp(0.0, 255.0) as u8; }
            }
            out[o + 3] = a.round().clamp(0.0, 255.0) as u8;
        }
    }
    (N as u32, N as u32, out)
}

/// hud32: drugs.xtbl `Bitmap` cell in hud_sheet_02 (bitmap_sheets.xtbl, 64x64 cells, VERIFIED).
pub fn drug_icon(bitmap: &str) -> Option<Sprite> {
    let (x, y) = match bitmap.trim().to_ascii_lowercase().as_str() {
        "40oz" => (0, 256),
        "ginjuice" => (64, 256),
        "krystal" => (128, 256),
        "hennessy" => (192, 256),
        "spliff" => (256, 256),
        "blunt" => (320, 256),
        "pipe" => (384, 256),
        "bong" => (448, 256),
        "ui_hud_inv_burger" => (0, 320),
        "ui_hud_inv_chicken" => (64, 320),
        "ui_hud_inv_double" => (128, 320),
        "ui_hud_inv_soda" => (192, 320),
        _ => return None,
    };
    Some(Sprite { texture: "hud_sheet_02.tga", px: [x, y, 64, 64], atlas: [512, 512] })
}

/// Unit screen direction (x right, y down) of an engine X/Z direction.
fn screen_dir(d: [f32; 2], right: [f32; 2], up: [f32; 2]) -> (f32, f32) {
    let sx = d[0] * right[0] + d[1] * right[1];
    let sy = -(d[0] * up[0] + d[1] * up[1]);
    let len = (sx * sx + sy * sy).sqrt();
    if len > 1e-6 { (sx / len, sy / len) } else { (0.0, -1.0) }
}

/// Lay out `s` with `font` so its cells are `px` pixels high; (`x`, `y`) is
/// the top-left (or top-right for [`Align::Right`]).
#[allow(clippy::too_many_arguments)]
pub fn text(out: &mut Vec<UiQuad>, f: &FontAtlas, s: &str, x: f32, y: f32, px: f32, colour: [f32; 4], align: Align) {
    let scale = px / f.font.height().max(1) as f32;
    if !scale.is_finite() || scale <= 0.0 {
        return;
    }
    let x = match align {
        Align::Left => x,
        Align::Right => x - f.font.measure(s) * scale,
        Align::Center => x - f.font.measure(s) * scale * 0.5,
    };
    let (aw, ah) = (f.width as f32, f.height as f32);
    for g in f.font.layout(s, x, y, scale) {
        let (u0, v0) = (g.atlas_x as f32 / aw, g.atlas_y as f32 / ah);
        let (u1, v1) = ((g.atlas_x + g.atlas_w) as f32 / aw, (g.atlas_y + g.atlas_h) as f32 / ah);
        out.push(UiQuad {
            texture: Some(f.texture.clone()),
            uv: rect_uv([u0, v0, u1, v1]),
            ..UiQuad::solid(g.x, g.y, g.w, g.h, colour)
        });
    }
}

/// `1234567` -> `1,234,567`.
pub fn group_thousands(v: i64) -> String {
    let digits = v.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if v < 0 {
        out.push('-');
    }
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `13.5` -> `13:30`.
pub fn clock(hour: f32) -> String {
    let h = if hour.is_finite() { hour.rem_euclid(24.0) } else { 0.0 };
    let minutes = ((h * 60.0).floor() as u32).min(24 * 60 - 1);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// Normalise an angle to `0..TAU`.
pub fn wrap_angle(a: f32) -> f32 {
    let r = a.rem_euclid(TAU);
    if r.is_finite() { r } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;

    fn hud_with_textures() -> Hud {
        let mut hud = Hud::new();
        hud.add_texture(MAP_TEXTURE.1);
        hud.add_texture(SHEET_TEXTURE.1);
        hud
    }

    #[test]
    fn number_formatting() {
        assert_eq!(group_thousands(0), "0");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(1000), "1,000");
        assert_eq!(group_thousands(1234567), "1,234,567");
        assert_eq!(group_thousands(-12000), "-12,000");
        assert_eq!(clock(0.0), "00:00");
        assert_eq!(clock(13.5), "13:30");
        assert_eq!(clock(23.999), "23:59");
        assert_eq!(clock(-1.0), "23:00");
        assert_eq!(clock(f32::NAN), "00:00");
    }

    #[test]
    fn rotation_is_clockwise_on_screen() {
        let q = UiQuad::solid(0.0, 0.0, 2.0, 2.0, WHITE).rotated(PI / 2.0);
        let v = q.vertices();
        // Top-left corner (-1,-1 from the centre) goes to top-right (1,-1).
        assert!((v[0].pos[0] - 2.0).abs() < 1e-5 && v[0].pos[1].abs() < 1e-5, "{:?}", v[0].pos);
        assert_eq!(v[2].local, [1.0, 1.0]);
    }

    #[test]
    fn sprites_inside_atlas() {
        for s in [sprites::DISC, sprites::RING_BLACK, sprites::RING_WHITE, sprites::NORTH, sprites::ARROW] {
            assert!(s.px[0] + s.px[2] <= s.atlas[0] && s.px[1] + s.px[3] <= s.atlas[1], "{s:?}");
            let uv = s.uv();
            assert!(uv.iter().all(|u| (0.0..=1.0).contains(u)));
        }
    }

    #[test]
    fn minimap_bottom_left_and_valid() {
        let hud = hud_with_textures();
        let quads = hud.build(&HudState::default(), 1280, 720);
        assert!(quads.iter().all(UiQuad::is_valid));
        let map = quads.iter().find(|q| q.texture.as_deref() == Some(MAP_TEXTURE.1)).expect("map quad");
        assert_eq!(map.mask, UiMask::Circle);
        let [cx, cy] = map.centre();
        assert!(cx < 640.0 && cy > 360.0, "minimap centre {cx},{cy} not bottom-left");
        assert!(map.pos[0] >= 0.0 && map.pos[1] + map.size[1] <= 720.0);
        // Scales with the output height.
        let big = hud.build(&HudState::default(), 2560, 1440);
        let map2 = big.iter().find(|q| q.texture.as_deref() == Some(MAP_TEXTURE.1)).unwrap();
        assert!((map2.size[0] - 2.0 * map.size[0]).abs() < 1e-3);
    }

    #[test]
    fn minimap_rotates_with_camera() {
        let hud = hud_with_textures();
        let uv_dir = |yaw: f32| {
            let st = HudState { yaw_deg: yaw, position: [100.0, 0.0, -50.0], ..Default::default() };
            let q = hud.build(&st, 1280, 720);
            let map = q.into_iter().find(|q| q.texture.as_deref() == Some(MAP_TEXTURE.1)).unwrap();
            // Direction from bottom-centre to top-centre of the quad in UV.
            let top = [(map.uv[0][0] + map.uv[1][0]) * 0.5, (map.uv[0][1] + map.uv[1][1]) * 0.5];
            let bot = [(map.uv[2][0] + map.uv[3][0]) * 0.5, (map.uv[2][1] + map.uv[3][1]) * 0.5];
            let centre = [(top[0] + bot[0]) * 0.5, (top[1] + bot[1]) * 0.5];
            ([top[0] - bot[0], top[1] - bot[1]], centre)
        };
        let p = MapProjection::default();
        let (d0, c0) = uv_dir(0.0);
        let (d90, c90) = uv_dir(90.0);
        // The map is centred on the player regardless of yaw.
        let want = p.uv(100.0, -50.0);
        for c in [c0, c90] {
            assert!((c[0] - want[0]).abs() < 1e-5 && (c[1] - want[1]).abs() < 1e-5);
        }
        // Looking down -Z (yaw 0): screen up = engine -Z = sign(-v_per_z) in v.
        assert!(d0[0].abs() < 1e-6 && d0[1].signum() == -p.v_per_z.signum());
        // Yaw 90 looks down -X: screen up = engine -X.
        assert!(d90[1].abs() < 1e-6 && d90[0].signum() == -p.u_per_x.signum());
        // In the rotating mode the arrow always points up.
        let st = HudState { yaw_deg: 123.0, ..Default::default() };
        { // wheel168: arrow-keys glyph has 4 opaque caps inside the 64x64 cell, transparent corners
            let (w, h, px) = keys168_rgba();
            assert_eq!((w, h, px.len()), (64, 64, 64 * 64 * 4));
            assert_eq!(px[3], 0);
            let a = |x: usize, y: usize| px[(y * 64 + x) * 4 + 3];
            assert!(a(32, 26) > 200 && a(44, 38) > 200 && a(32, 38) > 200 && a(20, 38) > 200);
            assert_eq!(a(20, 26), 0);
        }
        let q = hud.build(&st, 1280, 720);
        let arrow = q.iter().find(|q| q.uv == rect_uv(sprites::ARROW.uv())).unwrap();
        assert!(arrow.rotation.abs() < 1e-6);
    }

    #[test]
    fn static_minimap_turns_the_arrow() {
        let mut hud = hud_with_textures();
        hud.config.map_rotates = false;
        let st = HudState { yaw_deg: 90.0, ..Default::default() };
        let q = hud.build(&st, 1280, 720);
        let arrow = q.iter().find(|q| q.uv == rect_uv(sprites::ARROW.uv())).unwrap();
        let north = hud.projection.north();
        let north_yaw = (-north[0]).atan2(-north[1]);
        assert!((arrow.rotation - (north_yaw - 90f32.to_radians())).abs() < 1e-5);
    }

    #[test]
    fn health_arc_follows_health() {
        let mut hud = hud_with_textures();
        hud.add_texture(SHEET03_TEXTURE.1);
        let arcs = |health: f32| -> Vec<(f32, f32)> {
            let st = HudState { health, ..Default::default() };
            hud.build(&st, 1280, 720)
                .iter()
                .filter(|q| q.colour == HEALTH_RED)
                .filter_map(|q| match q.mask {
                    UiMask::Arc { start, end } => Some((start, end)),
                    _ => None,
                })
                .collect()
        };
        let full = arcs(1.0);
        assert_eq!(full.len(), 1);
        assert!((full[0].1 - full[0].0 - PI).abs() < 1e-5, "full health = top half circle");
        let half = arcs(0.5);
        assert!((half[0].1 - half[0].0 - PI * 0.5).abs() < 1e-5);
        assert!(arcs(0.0).is_empty(), "no fill at zero health");
    }

    #[test]
    fn retail_anchors() {
        // hud16: radar centre = xtbl anchor at 720p; cluster top right.
        let hud = hud_with_textures();
        let g = hud.map_geom(&HudState::default(), 1280, 720);
        assert_eq!((g.cx, g.cy), (184.0, 567.0));
        let g2 = hud.map_geom(&HudState::default(), 2560, 1440);
        assert_eq!((g2.cx, g2.cy, g2.r), (368.0, 1134.0, 144.0));
        assert!(weapon_icon("glock").is_some() && weapon_icon("nonsense").is_none());
        for sp in [sprites::HEALTH_BASE, sprites::MAP_BASE, sprites::HEALTH_WEAPON, sprites::ICO_SAINTS, weapon_icon("rpg_laser").unwrap()] {
            assert!(sp.px[0] + sp.px[2] <= sp.atlas[0] && sp.px[1] + sp.px[3] <= sp.atlas[1], "{sp:?}");
        }
        assert_eq!(layout::RADIAL_CENTRE, [980.0, 460.0]);
        assert_eq!(layout::RADIAL_SLOTS[0], [0.0, -120.0]);
        assert_eq!(layout::RADIAL_BACKGROUND_SLOTS[0], [0.0, -86.0]);
    }

    #[test]
    fn missing_textures_degrade_to_colour() {
        let hud = Hud::new();
        let quads = hud.build(&HudState::default(), 1280, 720);
        assert!(!quads.is_empty());
        assert!(quads.iter().all(|q| q.texture.is_none()));
        assert!(Hud::new().build(&HudState::default(), 0, 0).is_empty());
    }

    #[test]
    fn bad_numbers_do_not_break_layout() {
        let hud = hud_with_textures();
        let st = HudState { health: f32::NAN, hour: f32::INFINITY, yaw_deg: 1e30, ..Default::default() };
        // NaN health clamps to NaN; make sure nothing panics and invalid quads are detectable.
        let quads = hud.build(&st, 1280, 720);
        assert!(!quads.is_empty());
    }

    #[test]
    fn mask_params() {
        assert_eq!(UiMask::None.params()[0], 0.0);
        assert_eq!(UiMask::Circle.params()[0], 1.0);
        assert_eq!(UiMask::Arc { start: 1.0, end: 2.0 }.params(), [2.0, 1.0, 2.0, 0.0]);
        assert!((wrap_angle(-PI / 2.0) - 1.5 * PI).abs() < 1e-5);
    }

    /// With game data: the real fonts lay out text inside their atlases.
    #[test]
    fn real_fonts_layout() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let Ok(packs) = sr_formats::vpp::PackSet::open_dir(dir) else { return };
        let mut n = 0;
        for name in [FONT_DEBUG, FONT_BIG, FONT_BIG_OUTLINE] {
            let Ok(data) = packs.read(name) else { continue };
            let font = sr_font::Font::parse(&data).expect("font parses");
            let peg = packs.read(&font.peg_entry_name()).expect("atlas peg");
            let entries = sr_formats::peg::entries(&peg).expect("peg entries");
            let e = entries.iter().find(|e| e.name.eq_ignore_ascii_case(&font.bitmap_name)).expect("atlas entry");
            let atlas = FontAtlas::new(font, e.width as u32, e.height as u32);
            let mut q = Vec::new();
            text(&mut q, &atlas, "$1,250 13:30 FPS", 10.0, 10.0, 24.0, WHITE, Align::Left);
            assert!(q.len() >= 12, "{name}: {} glyphs", q.len());
            for quad in &q {
                for uv in quad.uv {
                    assert!((0.0..=1.0).contains(&uv[0]) && (0.0..=1.0).contains(&uv[1]), "{name}: uv {uv:?}");
                }
            }
            n += 1;
        }
        // The HUD atlas and map exist with the measured sizes.
        for (peg_name, tex) in HUD_TEXTURES {
            let Ok(peg) = packs.read(peg_name) else { continue };
            let entries = sr_formats::peg::entries(&peg).expect("peg entries");
            let e = entries.iter().find(|e| e.name.eq_ignore_ascii_case(tex)).expect("texture in peg");
            if tex == SHEET_TEXTURE.1 {
                assert_eq!((e.width, e.height), (768, 512));
            }
            n += 1;
        }
        println!("checked {n} HUD fonts/textures");
    }
}
