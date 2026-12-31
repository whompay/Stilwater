// SPDX-License-Identifier: Apache-2.0
//! cam143: store cameras of every shop kind (moved out of shops.rs, s143 #236).
//!
//! RETAIL (VERIFIED in the recompiled exe; notes docs/agent_notes/cam143.md):
//! - `0x822887C0` store open: base = the trigger's navpoint + 1.65 m + 0.05 m, view direction = the
//!   navpoint's forward (towards the counter); the player walks onto the navpoint and turns to the camera.
//! - `0x82108FD8` per frame: distance, offset and the view angle approach their targets at 5/s; camera =
//!   base + offset - forward * distance (pulled in by a collision sweep, radius 0.08 m), level; then the view is
//!   YAWED by -Angle, which puts the player beside the menu panel. `Angle` is not an elevation.
//! - `0x82109608` the shown camera approaches it at 3/s (position) and 10/s (rotation); on close the follow
//!   camera is approached with a weight that grows 0 -> 1 in 1/3 s; jumps over 15 m cut.
//! - rotate = the PLAYER turns at 180 deg/s (`0x822882C0`), zoom = distance in max(.3, D - D*D/2) ..= 1.5 D (`0x822881A0`).
//! - shots: Store_weapons.xtbl (guns, crib weapons; offset per weapon category), customization_icons.xtbl +
//!   customization_categories.xtbl `Camera_Settings` (clothing, jewelry, wardrobe), tattoo_cameras.xtbl,
//!   shops_sr_city_frecklebitchs.xtbl (fixed cameras), exe constants (liquor, music, hair, surgeon).
//!
//! STILWATER_STORECAM143=0 = the old guessed shot (shop30).

use super::*;

/// STILWATER_STORECAM143=0 = old store camera.
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STORECAM143").map(|v| v.trim() != "0").unwrap_or(true))
}

/// What the open store menu wants to see. `category` = customization_categories
/// / tattoo body area name, "" = store default; `rotate` / `zoom` = player input
/// held this frame, -1..1 (0 = none; set by `cam_input143`, not by the menu).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CamReq {
    pub category: String,
    pub rotate: f32,
    pub zoom: f32,
}

/// shop30: the locked store camera: the follow camera saved at open, the shot.
#[derive(Clone, Copy, Debug)]
pub(super) struct CamLock {
    saved: FlyCamera,
    shot: FlyCamera,
}

/// One retail store shot: view yaw (rad), distance (m), height offset (m, from nav + 1.70).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub angle: f32,
    pub dist: f32,
    pub up: f32,
    /// tattoo_cameras `Rotation`: the player's turn away from the camera (rad).
    pub rot: f32,
}

const fn shot(angle: f32, dist: f32, up: f32) -> Shot {
    Shot { angle, dist, up, rot: 0.0 }
}

// exe constants (VERIFIED): 0x822F6378 default branch, 0x822FA868, 0x822F8CB8, 0x822FD8B0, 0x82302A40.
const LIQUOR: Shot = shot(0.23, 2.2, -0.3);
const MUSIC: Shot = shot(0.23, 2.0, -0.3);
const HAIR: Shot = shot(0.23, 1.0, -0.1);
const SURGEON: Shot = shot(0.23, 1.0, -0.2);
const TATTOO: Shot = Shot { angle: 0.23, dist: 2.2, up: -0.15, rot: std::f32::consts::PI };
/// Eye base above the navpoint (0x822887C0: 1.65 + 0.05).
const BASE_UP: f32 = 1.70;
/// Wall clearance of the collision sweep (0x8210A2B0 radius).
const SWEEP: f32 = 0.08;
/// Player turn speed onto the retail heading (rad/s, GUESSED: retail plays its own turn).
const TURN: f32 = 7.0;

/// The store camera tables.
#[derive(Clone, Debug, Default)]
pub struct StoreCams {
    guns: Option<Shot>,
    /// weapon category -> height offset.
    guns_over: HashMap<String, f32>,
    /// (tab, shot, categories), table order.
    icons: Vec<(String, Shot, Vec<String>)>,
    cats: HashMap<String, Shot>,
    tattoo: HashMap<String, Shot>,
    /// category -> player animation state while it is shown (`Animations/State`, e.g. "cust legs").
    states: HashMap<String, String>,
    /// Store light sets (custom_*_lightsets.xtbl): (slate, lights).
    lights: Vec<(Vec3, Vec<StoreLight>)>,
    /// trigger -> (game-space offset, pitch, yaw).
    food: HashMap<String, (Vec3, f32, f32)>,
}

fn low(s: &str) -> String {
    s.trim().to_ascii_lowercase()
}

impl StoreCams {
    pub fn load(tables: &sr_tables::TableSet) -> Self {
        let mut c = Self::default();
        let cam = |e: &sr_tables::Element| -> Option<Shot> {
            let dist = e.f32_at("Distance")?;
            (dist > 0.05).then(|| Shot { angle: e.f32_at("Angle").unwrap_or(0.0), dist, up: e.f32_at("Offset/Y").unwrap_or(0.0), rot: e.f32_at("Rotation").unwrap_or(0.0) })
        };
        if let Ok(t) = tables.get("store_weapons") {
            for r in t.records() {
                c.guns = c.guns.or_else(|| cam(r));
                for o in r.child_ci("Overrides").map(|o| o.children.as_slice()).unwrap_or_default() {
                    if let Some(k) = o.text_at("Category") {
                        c.guns_over.insert(low(k), o.f32_at("Offset/Y").unwrap_or(0.0));
                    }
                }
            }
        }
        if let Ok(t) = tables.get("customization_icons") {
            for r in t.records() {
                let (Some(n), Some(s)) = (r.text_at("Name"), cam(r)) else { continue };
                let cats = r.child_ci("Categories").map(|g| g.children.iter().filter_map(|e| e.text_at("Category")).map(low).collect()).unwrap_or_default();
                c.icons.push((low(n), s, cats));
            }
        }
        if let Ok(t) = tables.get("customization_categories") {
            for r in t.records() {
                if let (Some(n), Some(s)) = (r.text_at("Name"), r.child_ci("Camera_Settings").and_then(cam)) {
                    c.cats.insert(low(n), s);
                }
                if let (Some(n), Some(a)) = (r.text_at("Name"), r.text_at("Animations/State")) {
                    c.states.insert(low(n), low(a));
                }
            }
        }
        if let Ok(t) = tables.get("tattoo_cameras") {
            for r in t.records() {
                if let (Some(n), Some(s)) = (r.text_at("Name"), cam(r)) {
                    c.tattoo.insert(low(n), s);
                }
            }
        }
        if let Ok(t) = tables.get("shops_sr_city_frecklebitchs") {
            for r in t.records() {
                let (Some(n), Some(a)) = (r.text_at("trigger"), r.child_ci("normal_angle")) else { continue };
                let v = |p: &str| a.f32_at(p).unwrap_or(0.0);
                c.food.insert(low(n), (Vec3::new(v("position/X"), v("position/Y"), v("position/Z")), v("orientation/X"), v("orientation/Y")));
            }
        }
        c.lights = load_lights(tables);
        log::info!("cam143: {} store light sets", c.lights.len());
        log::info!("cam143: store cameras: guns {:?} + {} overrides, {} tabs, {} categories, {} tattoo areas, {} food", c.guns, c.guns_over.len(), c.icons.len(), c.cats.len(), c.tattoo.len(), c.food.len());
        c
    }

    /// Clothing / jewelry: the category's own camera, else its tab's (0x82314FC0).
    fn wear(&self, category: &str, default_tab: &str) -> Shot {
        let k = low(category);
        self.cats
            .get(&k)
            .copied()
            .or_else(|| self.icons.iter().find(|i| i.0 == k || i.2.contains(&k)).map(|i| i.1))
            .or_else(|| self.icons.iter().find(|i| i.0 == default_tab).map(|i| i.1))
            .unwrap_or(shot(0.23, 2.0, -0.45))
    }
}

/// Retail customize poses: state ("cust stand", "cust hair", ...) -> clip (GML_CUST.xtbl).
static POSES: std::sync::OnceLock<HashMap<String, sr_anim::Anim>> = std::sync::OnceLock::new();
/// The state the player holds now ("" = normal idle).
static POSE: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Read the customize poses (shops loader thread).
pub fn load_poses(packs: std::sync::Arc<PackSet>, tables: &sr_tables::TableSet) {
    let assets = sr_character::Assets::from_packset(packs.clone());
    let mut m = HashMap::new();
    if let Ok(t) = tables.get("gml_cust") {
        for st in t.records().iter().filter_map(|r| r.child_ci("Groups")).flat_map(|g| g.children.iter()).filter_map(|g| g.child_ci("States")).flat_map(|s| s.children.iter()) {
            let (Some(id), Some(file)) = (st.text_at("ID"), st.text_at("Animation/Filename")) else { continue };
            let stem = file.split('.').next().unwrap_or(file).to_ascii_lowercase();
            let anim = assets.anim(&stem).ok().or_else(|| packs.read(&format!("{stem}.animx_xbox2")).ok().and_then(|b| sr_anim::Anim::parse(&b).ok()));
            match anim {
                Some(a) => { m.insert(low(id), a); }
                None => log::warn!("cam143: pose {id}: {file} not readable"),
            }
        }
    }
    // states the GML_CUST set leaves to its parent (clip names VERIFIED in the exe's customize clip list)
    for (id, stem) in [("cust wrist r", "cust_cs_wrst"), ("cust wrist l", "cust_cs_wrstl"), ("cust rings", "cust_cs_rings")] {
        if m.contains_key(id) { continue; }
        match assets.anim(stem).ok().or_else(|| packs.read(&format!("{stem}.animx_xbox2")).ok().and_then(|b| sr_anim::Anim::parse(&b).ok())) {
            Some(a) => { m.insert(id.to_owned(), a); }
            None => log::warn!("cam143: pose {id}: {stem} not readable"),
        }
    }
    log::info!("cam143: customize poses {:?}", m.keys().collect::<Vec<_>>());
    let _ = POSES.set(m);
}

/// entities.rs: the customize pose to hold (clip, state name), None = the normal idle.
pub fn pose() -> Option<(&'static sr_anim::Anim, String)> {
    let s = POSE.lock().ok()?.clone();
    if s.is_empty() { return None; }
    Some((POSES.get()?.get(&s)?, s))
}

fn set_pose(s: &str) {
    if let Ok(mut p) = POSE.lock() && *p != s {
        log::info!("cam143: pose {p:?} -> {s:?}");
        *p = s.to_owned();
    }
}

/// The open store view can be rotated / zoomed (legend hint).
static ZOOMABLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn zoomable() -> bool {
    ZOOMABLE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Slates of the retail store light sets: (slate, light set, game-space origin, x axis (x, z)); read from the interior
/// `.bbchunk_xbox2` slate lists (VERIFIED, _agents/render12/slates143.py; all are yaw-only but the Lopez mansion's 2.5 deg tilt).
#[rustfmt::skip]
const SLATES: [(&str, &str, [f32; 3], [f32; 2]); 31] = [
    ("slate_ch34_vk09", "custom_vkcrib_lightsets", [-882.536, 160.127, -1250.777], [1.0000, 0.0000]),
    ("slate_ch40_price", "custom_price_cloth_lightsets", [348.132, 38.663, -2114.754], [1.0000, 0.0000]),
    ("slate_chunk12_car", "custom_china_mechanic_lightsets", [286.699, -3.994, 500.919], [0.0000, 1.0000]),
    ("slate_chunk18_car", "custom_factory_mechanic_lightsets", [-1091.816, 2.782, 795.415], [-0.9156, 0.4020]),
    ("slate_clothing_store", "custom_srcloth_lightsets", [-406.890, -3.789, 95.627], [1.0000, 0.0000]),
    ("slate_clothing_store01", "custom_ontherag_lightsets", [-74.686, -3.750, 71.066], [-0.4384, 0.8988]),
    ("slate_cust_apjs", "custom_airport_jewlery_lightsets", [234.615, -2.961, 1298.138], [0.7952, 0.6064]),
    ("slate_cust_arcs10", "custom_arena_cloth_lightsets", [800.206, -3.623, 50.933], [1.0000, 0.0000]),
    ("slate_cust_bacloth01", "custom_barrio_cloth_lightsets", [231.995, -3.826, 1020.386], [0.7952, 0.6064]),
    ("slate_cust_ch37b_cs", "custom_highendcloth_lightsets", [-464.398, 29.933, -1481.724], [1.0000, 0.0000]),
    ("slate_cust_ch38_ps", "custom_highend_plastic_lightsets", [-239.343, 21.517, -1871.996], [1.0000, 0.0000]),
    ("slate_cust_chunk31_cs", "custom_downtown_cloth_lightsets", [-194.965, 16.975, -967.559], [1.0000, 0.0000]),
    ("slate_cust_chunk31_tat", "custom_downtown_tat_lightsets", [-232.438, 19.529, -1143.541], [1.0000, 0.0000]),
    ("slate_cust_chunk37_hs", "custom_highendhair_lightsets", [-406.066, 29.248, -1413.223], [1.0000, 0.0000]),
    ("slate_cust_cths", "custom_apthair_lightsets", [714.355, -3.907, 587.450], [-0.8455, 0.5339]),
    ("slate_cust_ctjs", "custom_china_jewlery_lightsets", [384.124, -3.528, 538.594], [0.5591, 0.8291]),
    ("slate_cust_cttt", "custom_chinatattoo_lightsets", [418.982, -3.820, 450.426], [1.0000, 0.0000]),
    ("slate_cust_dtt", "custom_dockstattoo_lightsets", [-1024.120, -1.915, 1109.313], [0.8943, 0.4475]),
    ("slate_cust_lopez", "custom_lmansion_lightsets", [502.981, 8.356, 979.514], [-0.9991, 0.0000]),
    ("slate_cust_prcs09", "custom_projcloth_lightsets", [527.810, -3.759, -452.033], [1.0000, 0.0000]),
    ("slate_cust_rltt", "custom_rltattoo_lightsets", [-26.231, -3.726, -81.513], [0.5446, -0.8387]),
    ("slate_cust_srpls", "custom_srplastic_lightsets", [-412.435, -4.083, -26.299], [1.0000, 0.0000]),
    ("slate_cust_tycs", "custom_barriocloth_lightsets", [205.649, -3.798, 595.212], [1.0000, 0.0000]),
    ("slate_cust_tyhs", "custom_barriohair_lightsets", [-1.542, -3.798, 511.537], [1.0000, 0.0000]),
    ("slate_cust_typlst", "custom_barrioplastic_lightsets", [-50.121, -3.798, 687.460], [1.0000, 0.0000]),
    ("slate_cust_vk30bcs", "custom_wrsuburbs_cloth_lightsets", [375.845, 17.626, -1590.610], [1.0000, 0.0000]),
    ("slate_custchunk35_ps", "custom_downtown_plastic_lightsets", [-479.846, 24.600, -1309.586], [1.0000, 0.0000]),
    ("slate_custom_crib", "custom_srcribcloth_lightsets", [-651.320, -3.540, -159.908], [0.6018, 0.7987]),
    ("slate_price_garage", "custom_price_mechanic_lightsets", [341.114, 34.157, -2126.451], [1.0000, 0.0000]),
    ("slate_startlighting", "custom_start_lightsets", [-513.777, -3.989, 257.982], [1.0000, 0.0000]),
    ("slate_vk_garage", "custom_vkcribmech_lightsets", [-906.475, 9.419, -1238.759], [1.0000, 0.0000]),
];

/// One light of a store's set (engine space).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StoreLight {
    pos: Vec3,
    color: Vec3,
    mult: f32,
    start: f32,
    end: f32,
}

fn floats(s: &str) -> Vec<f32> {
    s.split_whitespace().filter_map(|x| x.parse().ok()).collect()
}

/// All light sets at their slates: (slate origin in engine space, lights).
fn load_lights(tables: &sr_tables::TableSet) -> Vec<(Vec3, Vec<StoreLight>)> {
    let mut out = Vec::new();
    for (slate, file, o, ax) in SLATES {
        let Ok(t) = tables.get(file) else { continue };
        let mut v = Vec::new();
        for l in t.records().iter().filter_map(|r| r.child_ci("Lights")).flat_map(|l| l.children.iter()) {
            if l.text_at("Slate_Name").is_none_or(|n| low(n) != slate) || l.i64_at("LightCharacter") == Some(0) { continue; }
            let g = |k: &str| floats(l.text_at(k).unwrap_or(""));
            let (p, c, a) = (g("Position"), g("Color"), g("Attenuation"));
            if p.len() < 3 || c.len() < 3 || a.len() < 2 { continue; }
            let w = Vec3::new(o[0] + p[0] * ax[0] - p[2] * ax[1], o[1] + p[1], o[2] + p[0] * ax[1] + p[2] * ax[0]);
            v.push(StoreLight { pos: crate::mission::defs::game_to_engine(w), color: Vec3::new(c[0], c[1], c[2]), mult: l.f32_at("Multiplier").unwrap_or(1.0), start: a[0], end: a[1] });
        }
        if !v.is_empty() { out.push((crate::mission::defs::game_to_engine(Vec3::from(o)), v)); }
    }
    out
}

/// A resolved store view.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Want {
    /// Base eye point and view heading (camera yaw convention, rad) / pitch (rad) before the menu yaw.
    base: Vec3,
    yaw: f32,
    pitch: f32,
    shot: Shot,
    /// Where the player stands and looks (rad) at rotation 0.
    stand: Vec3,
    facing: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Open,
    Close(f32),
}

/// cam143: the running store view.
#[derive(Clone, Debug)]
pub(super) struct View143 {
    phase: Phase,
    site: usize,
    key: String,
    /// Smoothed menu camera.
    dist: f32,
    up: f32,
    angle: f32,
    /// Distance target (zoom moves it).
    dist_t: f32,
    /// Player turn by the user (rad).
    turn: f32,
    t: f32,
    arrived: bool,
    shown: FlyCamera,
    /// The gameplay follow camera under the store view.
    follow: FlyCamera,
}

fn wrap(a: f32) -> f32 {
    (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

/// Retail `x += (target - x) * rate * dt` at its 30 Hz step, frame-rate independent.
fn ease(rate: f32, dt: f32) -> f32 {
    1.0 - (1.0 - (rate / 30.0).min(1.0)).powf(dt.max(0.0) * 30.0)
}

/// shop30: store camera (tattoo_cameras.xtbl "Chest" / customization Camera_Settings
/// shape VERIFIED: Distance 2, Angle .23 rad, Offset Y -.4 below the head, Rotation 0 =
/// in front of the player). Use of that camera in the weapon / food stores and the
/// sideways offset that puts the player right of the menu panel are GUESSED.
/// STILWATER_SHOP30_CAM="dist,angle,yoff,rot,side" overrides.
fn cam_params() -> [f32; 5] {
    let mut p = [2.0, 0.23, -0.4, 0.0, 0.55];
    if let Ok(v) = std::env::var("STILWATER_SHOP30_CAM") {
        for (i, x) in v.split(',').enumerate().take(5) {
            if let Ok(f) = x.trim().parse::<f32>() {
                p[i] = f;
            }
        }
    }
    p
}

/// Head height above the feet for the store camera anchor (GUESSED, SR1 male ~1.8 m).
const CAM_HEAD: f32 = 1.7;

impl Shops {
    /// Store view of a site, None = this kind keeps the follow camera.
    fn want143(&self, site: usize, combat: &Combat) -> Option<Want> {
        let s = self.cat.sites.get(site)?;
        let nav = self.cat.defs.nav(&s.trigger.start_nav)?;
        let e = nav.engine_yaw();
        let cat = self.cam_req143.category.as_str();
        let cams = &self.cat.cams143;
        let pi = std::f32::consts::PI;
        let shot = match &s.kind {
            SiteKind::Crib => return None, // retail save menu (0x822BA790) never switches the store camera on
            SiteKind::Food => {
                // fixed camera, no distance; the player turns to it. No record = the exe's fallback (0x82821620), in the navpoint's frame.
                let (off, pitch, yaw) = match cams.food.get(&low(&s.trigger.name)) {
                    Some(f) => *f,
                    None => {
                        let y = nav.yaw.unwrap_or(0.0);
                        let (x, z) = (-3.196_f32, 0.962_f32);
                        (Vec3::new(x * y.cos() + z * y.sin(), 1.6805, -x * y.sin() + z * y.cos()), 0.0136, y - 1.1314)
                    }
                };
                let cy = pi - yaw;
                let base = nav.pos + crate::mission::defs::game_to_engine(off);
                // the player faces against the view direction (0x822F6378)
                let facing = wrap(cy + pi);
                return Some(Want { base, yaw: cy, pitch: -pitch, shot: Shot { angle: 0.0, dist: 0.0, up: 0.0, rot: 0.0 }, stand: nav.pos, facing });
            }
            SiteKind::Guns => {
                let mut g = cams.guns.unwrap_or(shot(0.23, 3.375, -0.45));
                let tab = self.menu.as_ref().and_then(|m| m.lines.get(m.sel).map(|l| self.line_tab(l, combat))).unwrap_or_default();
                if let Some(up) = cams.guns_over.get(&low(&tab)) { g.up = *up; }
                g
            }
            SiteKind::Other(a) => match a.as_str() {
                "crib weapons" => cams.guns.unwrap_or(shot(0.23, 3.375, -0.45)),
                "liquor store" => LIQUOR,
                "music store" => MUSIC,
                "hair salon" => HAIR,
                "plastic surgeon" => self.surgeon_shot143().map_or(SURGEON, |(a, d, up)| shot(a, d, up)),
                "tattoo parlor" => cams.tattoo.get(&low(cat)).copied().unwrap_or(TATTOO),
                "jewelry store" => cams.wear(cat, "necklaces"),
                "clothing store" | "crib clothing" => cams.wear(cat, "upper body"),
                _ => return None,
            },
        };
        Some(Want { base: nav.pos + Vec3::Y * BASE_UP, yaw: pi + e, pitch: 0.0, shot, stand: nav.pos, facing: e })
    }

    /// Player pose state of a site (retail `Animations/State` per category; store kinds without a customize screen keep the idle).
    fn pose143(&self, site: usize) -> String {
        let SiteKind::Other(a) = &self.cat.sites[site].kind else { return String::new() };
        let cat = low(&self.cam_req143.category);
        match a.as_str() {
            "clothing store" | "crib clothing" | "jewelry store" => self.cat.cams143.states.get(&cat).cloned().unwrap_or_else(|| "cust stand".into()),
            "hair salon" => "cust hair".into(),
            "tattoo parlor" | "plastic surgeon" => "cust stand".into(), // GUESSED
            _ => String::new(),
        }
    }

    /// app.rs, before the combat update: while a store view is open the player holds the selected gun (gun stores; retail
    /// 0x8230A2E8 keeps the own weapon aside and hands it back on exit) or nothing (the other stores, 0x82462108).
    /// Returns the real inventory, which app.rs puts back right after the update. NOT LOOKED in game: default OFF, STILWATER_STOREGUN143=1 = on.
    pub fn preview_begin143(&mut self, combat: &mut Combat) -> Option<crate::combat::WeaponInventory> {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let on = *ON.get_or_init(|| on() && std::env::var("STILWATER_STOREGUN143").is_ok_and(|v| v.trim() == "1"));
        let site = self.view143.as_ref().filter(|v| on && v.phase == Phase::Open).map(|v| v.site);
        let Some(site) = site else {
            combat.preview143 = None;
            return None;
        };
        let want = if self.cat.sites[site].kind == SiteKind::Guns {
            match self.menu.as_ref().and_then(|m| m.lines.get(m.sel)) {
                Some(Line::Gun(g)) => self.cat.guns[*g].weapon.to_ascii_lowercase(),
                _ => String::new(),
            }
        } else {
            String::new()
        };
        let real = combat.ctl.inventory.clone();
        if want.is_empty() {
            combat.ctl.inventory.selected = None;
        } else if let Some((w, v)) = combat.catalog.get(&want)
            && let Some(i) = crate::arsenal::slot_of(w)
        {
            combat.ctl.inventory.give(w, v, 1, true); // None = already full of it
            combat.ctl.inventory.selected = combat.ctl.inventory.slots[i].is_some().then_some(i);
        }
        if combat.preview143.as_ref() != Some(&want) { log::info!("cam143: in the hand: {want:?}"); }
        combat.preview143 = Some(want);
        Some(real)
    }

    /// app.rs (after the level lights): the retail store light set on characters while a store view is open
    /// (0x822887C0 -> 0x82141908). STILWATER_STORELIGHT143=0 = off.
    pub fn apply_lights143(&mut self, dt: f32, l: &mut sr_render::Lighting) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| on() && std::env::var("STILWATER_STORELIGHT143").map(|v| v.trim() != "0").unwrap_or(true)) { return; }
        let site = self.view143.as_ref().filter(|v| v.phase == Phase::Open).map(|v| v.site);
        self.light_w143 = (self.light_w143 + if site.is_some() { dt / 0.4 } else { -dt / 0.4 }).clamp(0.0, 1.0); // fade GUESSED
        if let Some(s) = site {
            // the set whose slate is in this store (shops_sr_city.xtbl `Light_Set` names the same file)
            let p = self.cat.sites[s].centre;
            let near = self.cat.cams143.lights.iter().enumerate().map(|(i, x)| (x.0.distance(p), i)).min_by(|a, b| a.0.total_cmp(&b.0)).filter(|x| x.0 < 15.0);
            if near.map(|x| x.1) != self.light_set143 {
                log::info!("cam143: light set {near:?} {:?}", near.map(|x| &self.cat.cams143.lights[x.1].1));
                self.light_set143 = near.map(|x| x.1);
            }
        }
        let Some(set) = self.light_set143.filter(|_| self.light_w143 > 0.0).and_then(|i| self.cat.cams143.lights.get(i)) else { return };
        let mut slot = sr_render::PointLight::MAX;
        for x in &set.1 {
            // a free slot from the end, else the least important one
            let Some(i) = (0..slot).rev().find(|&i| l.local_lights[i].intensity <= 0.0).or_else(|| slot.checked_sub(1)) else { break };
            slot = i;
            l.local_lights[i] = sr_render::PointLight { position: x.pos, color: x.color, radius: x.end, intensity: x.mult * self.light_w143 };
            l.local_spots[i] = sr_render::SpotCone::default();
            l.light_tags60[i] = sr_render::LightTag60 { position: x.pos, group: 4, excl: 0, start: x.start };
        }
    }

    /// The site whose store view is wanted now.
    fn view_site143(&self) -> Option<usize> {
        self.surgeon_site143().or_else(|| self.menu.as_ref().map(|m| m.site))
    }

    /// app.rs: rotate / zoom input of this frame (-1..1 each): Z / C or pad RS x, + / - or pad RS y.
    pub fn cam_input143(&mut self, keys: &std::collections::HashSet<KeyCode>, rx: f32, ry: f32) {
        let k = |a: KeyCode| keys.contains(&a) as i32 as f32;
        let open = self.view_site143().is_some();
        let rot = k(KeyCode::KeyC) - k(KeyCode::KeyZ) + rx;
        let zoom = k(KeyCode::Equal).max(k(KeyCode::NumpadAdd)) - k(KeyCode::Minus).max(k(KeyCode::NumpadSubtract)) + ry;
        // QA: STILWATER_CAM143_QA_TURN="<from s>:<to s>:<rotate>:<zoom>" after reaching the store
        let qa = std::env::var("STILWATER_CAM143_QA_TURN").ok().map(|v| v.split(':').filter_map(|x| x.trim().parse::<f32>().ok()).collect::<Vec<_>>()).filter(|v| v.len() == 4 && self.qa_t >= v[0] && self.qa_t < v[1]);
        let (rot, zoom) = qa.map_or((rot, zoom), |v| (v[2], v[3]));
        self.cam_req143.rotate = if open { rot.clamp(-1.0, 1.0) } else { 0.0 };
        self.cam_req143.zoom = if open { zoom.clamp(-1.0, 1.0) } else { 0.0 };
    }

    /// app.rs: mouse drag (pixels) / wheel steps over an open store: true = used.
    pub fn cam_mouse143(&mut self, dx: f32, steps: f32) -> bool {
        if !on() || self.view_site143().is_none() { return false; }
        if let Some(v) = self.view143.as_mut() {
            v.turn = wrap(v.turn + dx * 0.008); // same rate as the creator's drag
            v.dist_t -= steps * 0.12;
        }
        true
    }

    /// app.rs, before the player moves: hand the follow camera back to the follow code.
    pub fn camera_begin143(&mut self, camera: &mut FlyCamera) {
        if let Some(v) = &self.view143 { *camera = v.follow; }
    }

    /// A cutscene / mission takes the screen: drop the store at once.
    pub fn close143(&mut self, camera: &mut FlyCamera, combat: &mut Combat) {
        self.surgeon_abort143(combat);
        if self.menu.take().is_some() { log::info!("cam143: store closed by a cutscene"); }
        if let Some(v) = self.view143.take() { *camera = v.follow; set_pose(""); }
    }

    /// Heading (camera yaw, deg) the player has to walk to reach the store spot, None = stand still.
    pub fn walk143(&self, player: &Player) -> Option<f32> {
        let v = self.view143.as_ref().filter(|v| v.phase == Phase::Open && !v.arrived)?;
        let s = self.cat.sites.get(v.site)?;
        let d = self.cat.defs.nav(&s.trigger.start_nav)?.pos - player.position();
        (d.x.hypot(d.z) > 0.12).then(|| (-d.x).atan2(-d.z).to_degrees())
    }

    /// Store camera of this frame (after the player moved).
    pub(super) fn update_camera143(&mut self, dt: f32, player: &mut Player, camera: &mut FlyCamera, combat: &Combat) {
        let dt = dt.clamp(0.0, 0.1);
        let want = if std::env::var_os("STILWATER_SHOP30_NOCAM").is_some() { None } else { self.view_site143().and_then(|s| Some((s, self.want143(s, combat)?))) };
        let Some((site, w)) = want else {
            let Some(mut v) = self.view143.take() else { return };
            set_pose("");
            ZOOMABLE.store(false, std::sync::atomic::Ordering::Relaxed);
            let x = match v.phase { Phase::Open => 0.0, Phase::Close(x) => x } + 3.0 * dt;
            let f = *camera;
            if v.phase == Phase::Open { log::info!("cam143: store view closes ({:.1} m from the follow camera)", v.shown.pos.distance(f.pos)); }
            if x >= 1.0 || v.shown.pos.distance(f.pos) > 15.0 || !player.active || player.in_vehicle() { return; }
            let k = 1.0 - (1.0 - x).powf(dt * 30.0);
            v.follow = f;
            v.phase = Phase::Close(x);
            v.shown.pos += (f.pos - v.shown.pos) * k;
            v.shown.yaw_deg += wrap((f.yaw_deg - v.shown.yaw_deg).to_radians()).to_degrees() * k;
            v.shown.pitch_deg += (f.pitch_deg - v.shown.pitch_deg) * k;
            v.shown.fov_y_deg += (f.fov_y_deg - v.shown.fov_y_deg) * k;
            *camera = v.shown;
            self.view143 = Some(v);
            return;
        };
        let key = format!("{site}/{}/{:?}", self.cam_req143.category, w.shot);
        let mut v = match self.view143.take() {
            Some(v) if v.site == site && v.phase == Phase::Open => v,
            old => {
                let shown = old.as_ref().map_or(*camera, |v| v.shown);
                log::info!("cam143: store view {} ({:?}) nav {:.2} E {:.0} deg, shot {:?}, player {:.2}", self.cat.sites[site].label, self.cat.sites[site].kind, w.stand, w.facing.to_degrees(), w.shot, player.position());
                // 0x8210FE20: distance starts at the gameplay camera's, offset and angle at 0
                View143 { phase: Phase::Open, site, key: String::new(), dist: if w.shot.dist > 0.0 { shown.pos.distance(player.position()) } else { 0.0 }, up: 0.0, angle: 0.0, dist_t: w.shot.dist, turn: 0.0, t: 0.0, arrived: false, shown, follow: *camera }
            }
        };
        v.follow = *camera;
        v.t += dt;
        if v.key != key {
            if !v.key.is_empty() { log::info!("cam143: shot -> {:?} {:?}", self.cam_req143.category, w.shot); }
            v.key = key;
            v.dist_t = w.shot.dist;
            if w.shot.rot != 0.0 || self.cat.sites[site].kind == SiteKind::Other("tattoo parlor".into()) { v.turn = 0.0; }
        }
        // rotate + zoom (retail: +-180 deg/s of the player, distance limits)
        v.turn = wrap(v.turn + self.cam_req143.rotate * std::f32::consts::PI * dt);
        let d = w.shot.dist;
        if d > 0.0 {
            v.dist_t = (v.dist_t - self.cam_req143.zoom * 1.6 * dt).clamp((d - 0.5 * d * d).max(0.3), 1.5 * d);
        }
        // the player: on the spot, then turned to the camera
        let p = player.position();
        let off = w.stand - p;
        if !v.arrived && (off.x.hypot(off.z) <= 0.12 || v.t > 1.6) {
            v.arrived = true;
            log::info!("cam143: player on the spot after {:.2} s ({:.2} m off)", v.t, off.x.hypot(off.z));
        }
        ZOOMABLE.store(w.shot.dist > 0.0, std::sync::atomic::Ordering::Relaxed);
        set_pose(&if v.arrived { self.pose143(site) } else { String::new() });
        if v.arrived {
            let dy = wrap(w.facing + w.shot.rot + v.turn - player.facing());
            player.set_facing(wrap(player.facing() + dy.clamp(-TURN * dt, TURN * dt)));
        }
        // 0x82108FD8
        let k = ease(5.0, dt);
        v.dist += (v.dist_t - v.dist) * k;
        v.up += (w.shot.up - v.up) * k;
        v.angle += (w.shot.angle - v.angle) * k;
        let fwd = Vec3::new(-w.yaw.sin() * w.pitch.cos(), w.pitch.sin(), -w.yaw.cos() * w.pitch.cos());
        let anchor = w.base + Vec3::Y * v.up;
        let mut dist = v.dist;
        if dist > 0.02 && let Some(h) = player.physics().raycast_no_soft(anchor, -fwd, dist + SWEEP) {
            dist = dist.min((h.distance - SWEEP).max(0.05));
        }
        let pos = anchor - fwd * dist;
        let (yaw, pitch) = ((w.yaw + v.angle).to_degrees(), w.pitch.to_degrees());
        // 0x82109608
        let (kp, kr) = if v.t <= dt && v.shown.pos.distance(pos) > 15.0 { (1.0, 1.0) } else { (ease(3.0, dt), ease(10.0, dt)) };
        v.shown.pos += (pos - v.shown.pos) * kp;
        v.shown.yaw_deg += wrap((yaw - v.shown.yaw_deg).to_radians()).to_degrees() * kr;
        v.shown.pitch_deg += (pitch - v.shown.pitch_deg) * kr;
        *camera = v.shown;
        self.view143 = Some(v);
    }

    /// shop30: the store camera lock (call each frame after the player moved).
    pub(super) fn update_camera(&mut self, player: &mut Player, camera: &mut FlyCamera) {
        let open = self.menu.is_some() && retail() && std::env::var("STILWATER_SHOP30_NOCAM").is_err();
        if !open {
            if let Some(l) = self.cam_lock.take() {
                *camera = l.saved; // back to the follow camera as it was
                log::info!("shop30: store camera released");
            }
            return;
        }
        if self.cam_lock.is_none() {
            let site = self.menu.as_ref().map(|m| m.site).unwrap_or(0);
            let feet = player.position();
            // face the clerk across the counter (else keep the facing)
            let mut facing = player.facing();
            if let Some(ci) = self.clerk_of(site) {
                let d = self.cat.clerks[ci].pos - feet;
                if d.x.hypot(d.z) > 0.3 && d.x.hypot(d.z) < 8.0 {
                    facing = (-d.x).atan2(-d.z);
                }
            }
            player.set_facing(facing);
            let [dist, angle, yoff, rot, side] = cam_params();
            let f = facing + rot;
            let fwd = Vec3::new(-f.sin(), 0.0, -f.cos());
            let target = feet + Vec3::Y * (CAM_HEAD + yoff);
            let mut shot = *camera;
            shot.pos = target + fwd * (angle.cos() * dist) + Vec3::Y * (angle.sin() * dist);
            shot.look_at(target);
            // slide the shot sideways so the player stands right of the menu panel
            let r = shot.right();
            shot.pos -= r * side;
            self.cam_lock = Some(CamLock { saved: *camera, shot });
            log::info!("shop30: store camera locked at {:.2} yaw {:.1} pitch {:.1} (player {feet:.2} facing {:.0})", shot.pos, shot.yaw_deg, shot.pitch_deg, facing.to_degrees());
        }
        if let Some(l) = &self.cam_lock {
            *camera = l.shot;
        }
    }
}
