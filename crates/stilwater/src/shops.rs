// SPDX-License-Identifier: Apache-2.0
//! play2: stores and cribs (adopted from the shops seam, positions from the
//! `.cts` files instead of chunk object names).
//!
//! - **Where**: every `$Trigger` of the `.cts` files with a store / crib
//!   `$Trigger action` (VERIFIED: `weapon store`, `freckle bitches`,
//!   `clothing store`, `liquor store`, `save spot`, `crib weapons`,
//!   `crib clothing`, ...); geometry from its start navpoint and box.
//!   Display names from shops_sr_city.xtbl `Shop_Trigger`, cribs.xtbl.
//! - **Friendly Fire** (`weapon store`): store_weapons.xtbl `Weapons_List`
//!   with the items_inventory.xtbl `Cost` (VERIFIED). Mission unlocks are
//!   ignored (all listed weapons buyable, GUESSED). Ammo for an owned gun:
//!   `Magazine_Size * MagScalar` rounds for a tenth of the weapon cost
//!   (MagScalar VERIFIED in store_weapons.xtbl, its meaning and the ammo
//!   price GUESSED).
//! - **Freckle Bitch's** (`freckle bitches`): drugs.xtbl `Drug_Type/Food`
//!   records, `Cost`, `Health_Restore` (VERIFIED); eaten at once (GUESSED;
//!   retail keeps them in the item inventory) and healed as hit points.
//! - **Appearance stores** use the local customization inventory when available.
//! - **Cribs** (`save spot`): E saves (sets `save_request`) and makes the
//!   crib's cribs.xtbl `SaveNavpoint` the respawn point. After death the
//!   player wakes up there (or at `saintsrow_$player_start`) with notoriety
//!   cleared after 3 s (GUESSED delay, no hospital fee).

use crate::combat::Combat;
use crate::mission::defs::{MissionDefs, TriggerDef};
use crate::player::Player;
use glam::Vec3;
use sr_formats::vpp::PackSet;
use sr_render::FlyCamera;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use winit::keyboard::KeyCode;

/// cam143: store cameras of every shop kind (child module: reads the private menu state).
#[path = "store_cam143.rs"]
pub mod store_cam143;
/// app143: clothes / jewelry / tattoo / hair menus + crib wardrobe (child module).
#[path = "store_menu143.rs"]
pub mod store_menu143;
/// cam143 #235: the plastic surgeon.
#[path = "surgeon143.rs"]
pub mod surgeon143;

/// Seconds dead before the respawn (GUESSED).
pub const RESPAWN_SECONDS: f32 = 3.0;
/// Fallback reach around a trigger centre (m, GUESSED).
pub const REACH: f32 = 1.5;
/// Respawn when no crib was used yet (VERIFIED nav: the Saints Row loft).
pub const DEFAULT_RESPAWN: &str = "saintsrow_$player_start";

#[derive(Clone, Debug, PartialEq)]
pub enum SiteKind {
    Guns,
    Food,
    Crib,
    /// Store or crib actions with their own stock and presentation.
    Other(String),
}

#[derive(Clone, Debug)]
pub struct Site {
    pub trigger: TriggerDef,
    pub kind: SiteKind,
    pub label: String,
    pub centre: Vec3,
}

#[derive(Clone, Debug)]
pub struct GunItem {
    pub weapon: String,
    pub cost: i64,
}

#[derive(Clone, Debug)]
pub struct FoodItem {
    pub name: String,
    /// shop30: drugs.xtbl `DisplayName` string key (e.g. DRUG_CHICK_NAME).
    pub display: String,
    pub cost: i64,
    pub health: f32,
    /// s31: drugs.xtbl Drug_Type child (food / drink / booze / weed).
    pub group: String,
    /// hud32: drugs.xtbl `Bitmap` (radial inner-ring icon).
    pub bitmap: String,
}

/// shops27: a retail store clerk (`shops_sr_city.xtbl` `Clerk` -> `$Human` of the shop CTS).
#[derive(Clone, Debug, PartialEq)]
pub struct ClerkSpec {
    /// `Shop.Name` (e.g. "Saint's Row Gun").
    pub shop: String,
    /// `Shop_Trigger` (lower case) = [`Site::trigger`] name.
    pub trigger: String,
    /// `Char type#Variant` for sr-character.
    pub preset: String,
    /// Feet (engine space, the `Start nav`).
    pub pos: Vec3,
    /// Facing (engine yaw: towards the store trigger = the customer at the counter).
    pub yaw: f32,
    /// `Hold_Up_Reward` (Safe or No_Safe) cash range and Safe items.
    pub min_cash: i64,
    pub max_cash: i64,
    pub items: Vec<String>,
}

/// Everything loaded from the data.
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    /// shops27: store clerks.
    pub clerks: Vec<ClerkSpec>,
    pub defs: MissionDefs,
    pub sites: Vec<Site>,
    pub guns: Vec<GunItem>,
    pub mag_scalar: u32,
    pub food: Vec<FoodItem>,
    /// (crib name, respawn nav name).
    pub cribs: Vec<(String, String)>,
    /// shop30: retail US_Strings.txt (store titles, weapon / food display names, dialogs).
    pub strings: crate::mission::defs::Strings,
    /// play120 #86: Forgive and Forget triggers (fnf120.rs) + confessionals.xtbl Costs rows (gang, police).
    pub fnf120: Vec<Site>,
    pub fnf120_costs: Vec<(i64, i64)>,
    /// app143: retail appearance stock + the look of a game without a saved look text.
    pub stock143: Option<std::sync::Arc<crate::store_app143::Stock>>,
    pub default_look143: Option<crate::creator::PlayerLook>,
    /// play150 #236: music_store.xtbl stock.
    pub songs150: Vec<crate::music150::Track>,
    /// cam143: retail store cameras.
    pub cams143: store_cam143::StoreCams,
}

fn pretty(s: &str) -> String {
    s.replace('_', " ")
}

fn appearance_store(action: &str) -> bool {
    matches!(action, "clothing store" | "crib clothing" | "hair salon" | "tattoo parlor" | "jewelry store")
}

thread_local! { static GOTO177: std::cell::Cell<Option<(f32, Vec3, f32)>> = const { std::cell::Cell::new(None) }; } // fix177 QA: second try of a goto
thread_local! { pub(crate) static QA_WIN178: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((1280.0, 720.0)) }; } // ui178 QA: window size for 'mouse x y'

fn demo_kind(kind: &str) -> SiteKind {
    match kind {
        "food" => SiteKind::Food,
        "crib" => SiteKind::Crib,
        "clothing" => SiteKind::Other("clothing store".into()),
        "hair" => SiteKind::Other("hair salon".into()),
        "tattoo" => SiteKind::Other("tattoo parlor".into()),
        "jewelry" => SiteKind::Other("jewelry store".into()),
        "liquor" => SiteKind::Other("liquor store".into()),
        // cam143: the other store kinds
        "surgeon" => SiteKind::Other("plastic surgeon".into()),
        "music" => SiteKind::Other("music store".into()),
        "wardrobe" => SiteKind::Other("crib clothing".into()),
        _ => SiteKind::Guns,
    }
}

/// Store actions handled here, with their label.
fn kind_of(action: &str) -> Option<(SiteKind, &'static str)> {
    Some(match action.to_ascii_lowercase().as_str() {
        "weapon store" => (SiteKind::Guns, "Friendly Fire"),
        "freckle bitches" => (SiteKind::Food, "Freckle Bitch's"),
        "save spot" => (SiteKind::Crib, "Crib"),
        a @ ("clothing store" | "liquor store" | "jewelry store" | "tattoo parlor" | "hair salon"
        | "plastic surgeon" | "music store" | "crib clothing" | "crib weapons" | "car mechanic") => {
            (SiteKind::Other(a.to_owned()), "Store")
        }
        _ => return None,
    })
}

pub fn load_catalog(packs: std::sync::Arc<PackSet>) -> anyhow::Result<Catalog> {
    let mut c = Catalog { mag_scalar: 1, ..Default::default() };
    let mut actions: HashMap<String, String> = HashMap::new();
    let mut fnf_names: Vec<String> = Vec::new(); // play120
    let mut cts: Vec<String> = packs
        .by_extension("cts")
        .map(|(_, e)| e.name.to_ascii_lowercase())
        .filter(|n| !n.contains("camera"))
        .collect();
    cts.sort();
    cts.dedup();
    for name in &cts {
        let Ok(bytes) = packs.read(name) else { continue };
        let Ok(file) = sr_cutscene::parse(&bytes) else { continue };
        let mut any = false;
        for o in file.objects_named("Trigger") {
            let Some(n) = o.name.clone() else { continue };
            if let Some(a) = o.field("Trigger action").and_then(|f| f.value.as_text()) {
                if kind_of(a).is_some() {
                    any = true;
                    actions.insert(n.to_ascii_lowercase(), a.trim().to_owned());
                } else if crate::fnf120::is_fnf(a) {
                    any = true; // play120: Forgive and Forget
                    fnf_names.push(n.to_ascii_lowercase());
                }
            }
        }
        if any || name.starts_with("saintsrow") {
            c.defs.add_cts(&bytes).ok();
        }
    }
    c.strings = packs.read("US_Strings.txt").map(|b| crate::mission::defs::Strings::parse(&b)).unwrap_or_default(); // shop30
    if crate::music150::on() { c.songs150 = packs.read("music_store.xtbl").map(|b| crate::music150::parse(&String::from_utf8_lossy(&b))).unwrap_or_default(); log::info!("music150: {} songs in the music store", c.songs150.len()); }
    let tables = sr_tables::TableSet::from_packset(packs.clone());
    c.cams143 = store_cam143::StoreCams::load(&tables); // cam143
    if crate::store_app143::on() { c.stock143 = crate::store_app143::Stock::of(&tables); } // app143
    store_cam143::load_poses(packs.clone(), &tables); // cam143
    let mut shop_names = HashMap::new();
    let mut clerk_rows = Vec::new(); // shops27
    if let Ok(t) = tables.get("shops_sr_city") {
        for r in t.records() {
            if let (Some(n), Some(tr)) = (r.text_at("Name"), r.text_at("Shop_Trigger")) {
                shop_names.insert(tr.trim().to_ascii_lowercase(), n.trim().to_owned());
                // shops27: clerk + hold-up reward
                if let Some(clerk) = r.text_at("Clerk").map(str::trim).filter(|c| !c.is_empty()) {
                    let rw = r.child_ci("Hold_Up_Reward").and_then(|h| h.children.first());
                    let min = rw.and_then(|e| e.i64_at("Min_Cash")).unwrap_or(100);
                    let max = rw.and_then(|e| e.i64_at("Max_Cash")).unwrap_or(min);
                    let items: Vec<String> = rw
                        .and_then(|e| e.child_ci("Items"))
                        .map(|it| it.children.iter().map(|i| i.text.trim().to_ascii_lowercase()).filter(|t| !t.is_empty()).collect())
                        .unwrap_or_default();
                    clerk_rows.push((n.trim().to_owned(), tr.trim().to_ascii_lowercase(), clerk.to_owned(), min, max, items));
                }
            }
        }
    }
    if let Ok(t) = tables.get("cribs") {
        for r in t.records() {
            if let (Some(n), Some(nav)) = (r.text_at("Name"), r.text_at("CribSave/SaveNavpoint")) {
                c.cribs.push((n.trim().to_owned(), nav.trim().to_ascii_lowercase()));
            }
        }
    }
    for (name, action) in &actions {
        let Some(t) = c.defs.trigger(name).cloned() else { continue };
        let Some(centre) = c.defs.trigger_center(&t) else { continue };
        let Some((kind, label)) = kind_of(action) else { continue };
        let label = match &kind {
            SiteKind::Crib => c
                .cribs
                .iter()
                .filter_map(|(n, nav)| Some((n, (c.defs.nav(nav)?.pos - centre).length())))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .filter(|(_, d)| *d < 60.0)
                .map_or("Crib".to_owned(), |(n, _)| n.clone()),
            SiteKind::Other(a) => shop_names.get(name).cloned().unwrap_or_else(|| pretty(a)),
            _ => shop_names.get(name).map_or(label.to_owned(), |n| format!("{label} ({n})")),
        };
        c.sites.push(Site { trigger: t, kind, label, centre });
    }
    c.sites.sort_by(|a, b| a.trigger.name.cmp(&b.trigger.name));
    log::info!("comp134: crib sites {:?}", c.sites.iter().filter(|s| s.kind == SiteKind::Crib).map(|s| (s.trigger.name.as_str(), s.label.as_str(), crate::mission::comp110::crib_save_mission134(&s.trigger.name))).collect::<Vec<_>>()); // comp134
    // play120 #86: Forgive and Forget sites + fees.
    fnf_names.sort();
    fnf_names.dedup();
    for name in &fnf_names {
        let Some(t) = c.defs.trigger(name).cloned() else { continue };
        let Some(centre) = c.defs.trigger_center(&t) else { continue };
        c.fnf120.push(Site { trigger: t, kind: SiteKind::Other("forgive and forget".into()), label: "Forgive and Forget".into(), centre });
    }
    if let Ok(t) = tables.get("confessionals") {
        for r in t.records() {
            if let Some(costs) = r.child_ci("Costs") {
                c.fnf120_costs = costs.children.iter().map(|l| (l.i64_at("Gang").unwrap_or(0), l.i64_at("Police").unwrap_or(0))).collect();
            }
        }
    }
    log::info!("fnf120: {} Forgive and Forget sites {:?}, fees {:?}", c.fnf120.len(), c.fnf120.iter().map(|s| (s.trigger.name.as_str(), s.centre)).collect::<Vec<_>>(), c.fnf120_costs);
    // shops27: clerks at their CTS start navs, facing the store trigger (the counter customer).
    for (shop, trigger, clerk, min_cash, max_cash, items) in clerk_rows {
        let Some(h) = c.defs.humans.iter().find(|h| h.name.eq_ignore_ascii_case(&clerk)) else {
            log::warn!("shops27: {shop}: clerk {clerk} not in the cts");
            continue;
        };
        let Some(nav) = c.defs.nav(&h.start_nav) else { continue };
        let pos = nav.pos;
        let face = c.sites.iter().find(|s| s.trigger.name.eq_ignore_ascii_case(&trigger)).map(|s| s.centre - pos).filter(|d| d.length() < 12.0 && d.length() > 0.2);
        let yaw = if nav.yaw.is_some() { nav.engine_yaw() } else { face.map_or(0.0, |d| d.x.atan2(d.z)) }; // nav yaw agrees with the trigger direction within ~10 deg (log 2721)
        let preset = match h.variant.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            Some(v) => format!("{}#{v}", h.char_type.trim()),
            None => h.char_type.trim().to_owned(),
        };
        log::info!("shops27: clerk {shop}: {preset} at {pos:.1} yaw {:.0} (nav yaw {:.0})", yaw.to_degrees(), nav.engine_yaw().to_degrees());
        c.clerks.push(ClerkSpec { shop, trigger, preset, pos, yaw, min_cash, max_cash, items });
    }
    let costs = crate::arsenal::inventory_items(&tables);
    if let Ok(t) = tables.get("store_weapons") {
        for r in t.records() {
            c.mag_scalar = r.f32_at("MagScalar").map_or(1, |v| v.max(1.0) as u32);
            if let Some(list) = r.child_ci("Weapons_List") {
                for e in &list.children {
                    let Some(w) = e.text_at("Weapon") else { continue };
                    let w = w.trim().to_ascii_lowercase();
                    let cost = costs.get(&w).map_or(0, |i| i.1);
                    if !c.guns.iter().any(|g| g.weapon == w) {
                        c.guns.push(GunItem { weapon: w, cost });
                    }
                }
            }
        }
    }
    if let Ok(t) = tables.get("drugs") {
        for r in t.records() {
            // s31: every drug (food, drink, booze, weed), grouped by its Drug_Type child
            let Some(n) = r.text_at("Name") else { continue };
            let Some(group) = r.child_ci("Drug_Type").and_then(|t| t.children.first()).map(|g| g.name.to_ascii_lowercase()) else {
                continue;
            };
            let h = r.f32_at(&format!("Drug_Type/{}/Health_Restore", r.child_ci("Drug_Type").and_then(|t| t.children.first()).map(|g| g.name.as_str()).unwrap_or(""))).unwrap_or(0.0);
            let display = r.text_at("DisplayName").unwrap_or("").trim().to_owned(); // shop30
            c.food.push(FoodItem { name: n.trim().to_owned(), display, cost: r.i64_at("Cost").unwrap_or(0), health: h, group, bitmap: r.text_at("Bitmap").unwrap_or("").trim().to_owned() });
        }
    }
    if crate::item168::on() { crate::item168::register(&tables, &c.strings); } // wheel168 (#307): item radial defs
    log::info!(
        "shops: {} sites ({} gun stores, {} food, {} cribs) from {} cts, {} guns, {} foods",
        c.sites.len(),
        c.sites.iter().filter(|s| s.kind == SiteKind::Guns).count(),
        c.sites.iter().filter(|s| s.kind == SiteKind::Food).count(),
        c.sites.iter().filter(|s| s.kind == SiteKind::Crib).count(),
        cts.len(),
        c.guns.len(),
        c.food.len()
    );
    Ok(c)
}

#[derive(Clone, Debug, PartialEq)]
enum Line {
    Gun(usize),
    /// wear51: SR2 clothing item (sr2_wear store index, STILWATER_WEAR50=1)
    Wear(usize),
    /// wear51: COLOUR tab line: recolour the last bought SR2 item with retail colour k
    WearColour(usize),
    Food(usize),
    /// play150 #236: music store song (index into Catalog::songs150)
    Song(usize),
    /// app143: clothes / jewelry / tattoos / hair (store_menu143.rs)
    Stock(store_menu143::StockLine),
    Save,
    Info(String),
    Leave,
}

#[derive(Clone, Debug)]
struct Menu {
    site: usize,
    sel: usize,
    lines: Vec<Line>,
    /// shop30: retail category tab (index into `tabs`) and the open dialog.
    tab: usize,
    dialog: Option<Dialog>,
    awaiting_stock: bool,
    /// app143: appearance store / wardrobe state.
    look143: Option<store_menu143::LookMenu>,
}

/// shop30: retail store dialogs (US_Strings: STORE_TEXT_CONFIRM_PURCHASE_FULL,
/// STORE_TEXT_INSUFFICIENT_FUNDS_BLANK, WPNSTOR_LEAVE_FULL_FRIENDLY_FIRE / FB_LEAVE_FULL ...).
#[derive(Clone, Debug, PartialEq)]
enum Dialog {
    Confirm { line: Line, yes: bool },
    Funds(String),
    Leave { yes: bool },
    Notice(String, String),
}

/// shop30: retail store screen (STILWATER_SHOP30=0 = the old debug list).
/// coord34: store menu sounds. STILWATER_SHOPSFX34=0 = silent (old).
pub fn shopsfx34() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SHOPSFX34").map(|v| v.trim() != "0").unwrap_or(true))
}

pub fn retail() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SHOP30").map(|v| v.trim() != "0").unwrap_or(true))
}

/// shop30: weapon store tabs (weapons.xtbl `Category`, US_Strings WPNCAT_* labels).
/// Order GUESSED (retail weapon_categories.xtbl lists MELEE SPECIAL THROWN SMG RIFLE SHOTGUN PISTOL DRUG).
pub const GUN_TABS: [&str; 7] = ["WPNCAT_PISTOL", "WPNCAT_SUB_MACHINE_GUN", "WPNCAT_SHOTGUN", "WPNCAT_RIFLE", "WPNCAT_THROWN", "WPNCAT_SPECIAL", "WPNCAT_MELEE"];

/// shop30: the retail store screen the HUD draws (store_ui.rs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoreScreen {
    /// Title band (WPNSTOR_TITLE_FRIENDLY_FIRE = "FRIENDLY FIRE").
    pub title: String,
    /// Category tabs (WPNCAT_* / FB_SUBTITLE_FOOD) and the current one.
    pub tabs: Vec<String>,
    pub tab: usize,
    /// (name, price / OWNED, selected) of the current tab.
    pub rows: Vec<(String, String, bool)>,
    /// Item info lines under the list: (label, value) e.g. ("Cost", "$100"), ("Current Ammo", "36").
    pub info: Vec<(String, String)>,
    pub cash: i64,
    /// (title, text, yes selected, yes/no question) of an open dialog.
    pub dialog: Option<(String, String, bool, bool)>,
    /// Legend labels (CONTROL_PURCHASE / CONTROL_BACK).
    pub accept: String,
    pub back: String,
}

/// What the HUD draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShopView {
    pub title: String,
    /// (text, price, selected)
    pub lines: Vec<(String, String, bool)>,
    pub footer: String,
    /// Prompt / message line when no menu is open.
    pub prompt: Option<String>,
    /// shop30: retail store screen (None = old list / prompt only).
    pub store: Option<StoreScreen>,
}

pub struct Shops {
    rx: Option<Receiver<anyhow::Result<Catalog>>>,
    pub cat: Catalog,
    near: Option<usize>,
    menu: Option<Menu>,
    /// Respawn point (engine position, yaw).
    pub respawn: Option<(Vec3, f32)>,
    pub respawn_crib: Option<String>,
    /// A crib save was confirmed: the saves module writes the slot.
    pub save_request: bool,
    message: Option<(String, f32)>,
    dead_t: f32,
    /// shops27: store clerks (spawned near the player, hold-ups).
    pub clerks: crate::clerks::Clerks,
    qa_t: f32,
    cam_lock: Option<store_cam143::CamLock>, // shop30, cam143
    /// cam143 seam: set by the menu code (app143) from the selected tab / item, read each frame by store_cam143.rs.
    pub cam_req143: store_cam143::CamReq,
    view143: Option<store_cam143::View143>, // cam143
    light_w143: f32, // cam143: store light set weight + index
    light_set143: Option<usize>,
    surgeon143: Option<surgeon143::Visit>, // cam143
    surgeon_done143: Option<Option<String>>,
    surgeon_refund143: bool,
    /// app143: the player's look (worn, owned, try-on).
    pub looks143: store_menu143::LookState,
}

/// comp134 (SR1 #11 unlocks applied): a crib save spot works only once its unlock mission is done (retail trigger_enable
/// in tss01a / lc10 / vk09 / wr09 success, see comp110_unlockables.rs). Logs once per locked spot the player reaches.
fn crib_open134(s: &Site) -> bool {
    if s.kind != SiteKind::Crib || crate::mission::comp110::crib_save_open134(&s.trigger.name) {
        return true;
    }
    static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    if let Ok(mut v) = SEEN.lock() && !v.contains(&s.trigger.name) {
        v.push(s.trigger.name.clone());
        log::info!("comp134: crib save {} ({}) locked until {:?}", s.trigger.name, s.label, crate::mission::comp110::crib_save_mission134(&s.trigger.name));
    }
    false
}

impl Shops {
    pub fn new(packs_dir: Option<PathBuf>) -> Self {
        let clerks = crate::clerks::Clerks::new(packs_dir.clone()); // shops27
        let rx = packs_dir.map(|dir| {
            let (tx, rx) = channel();
            std::thread::Builder::new()
                .name("shops".into())
                .spawn(move || {
                    let r = PackSet::open_dir(&dir).map_err(anyhow::Error::from).and_then(|p| load_catalog(std::sync::Arc::new(p)));
                    let r = r.map(|mut c| { c.default_look143 = crate::creator::look_from_text_in(&dir, "").ok(); c }); // app143
                    let _ = tx.send(r);
                })
                .ok();
            rx
        });
        Self { rx, cat: Catalog::default(), near: None, menu: None, respawn: None, respawn_crib: None, save_request: false, message: None, dead_t: 0.0, clerks, qa_t: 0.0, cam_lock: None, cam_req143: Default::default(), view143: None, light_w143: 0.0, light_set143: None, surgeon143: None, surgeon_done143: None, surgeon_refund143: false, looks143: Default::default() }
    }

    pub fn loaded(&self) -> bool {
        self.rx.is_none()
    }

    pub fn menu_open(&self) -> bool {
        self.menu.is_some() || self.surgeon143.is_some() // cam143
    }

    pub fn say(&mut self, text: impl Into<String>) {
        let t = text.into();
        log::info!("shops: {t}");
        self.message = Some((t, 2.5));
    }

    fn build_menu(&self, site: usize, combat: &Combat) -> Menu {
        if retail() && self.look_menu143(site, false).is_some() { return self.build_look_menu143(site, false, combat); } // app143
        let mut lines = Vec::new();
        let mut awaiting_stock = false;
        match &self.cat.sites[site].kind {
            SiteKind::Guns => {
                awaiting_stock = !combat.loaded();
                for (i, g) in self.cat.guns.iter().enumerate() {
                    if combat.catalog.contains_key(&g.weapon) {
                        lines.push(Line::Gun(i));
                    }
                }
            }
            // s31: Freckle Bitch's = food + drinks; liquor stores = booze + weed (drugs.xtbl groups;
            // liquor store stock GUESSED from the SR1 store lists, no per-shop list in shops_sr_city.xtbl)
            SiteKind::Food => lines.extend((0..self.cat.food.len()).filter(|&i| matches!(self.cat.food[i].group.as_str(), "food" | "drink")).map(Line::Food)),
            SiteKind::Other(a) if a == "liquor store" => {
                lines.extend((0..self.cat.food.len()).filter(|&i| matches!(self.cat.food[i].group.as_str(), "booze" | "weed")).map(Line::Food))
            }
            SiteKind::Crib => {
                lines.push(Line::Save);
                lines.push(if self.stock143().is_some() { Line::Stock(store_menu143::StockLine::Wardrobe) } else { Line::Info("Wardrobe (not yet)".into()) }); // app143
            }
            SiteKind::Other(a) if appearance_store(a) => {
                if crate::sr2_wear::enabled() {
                    let n = crate::sr2_wear::store_len();
                    awaiting_stock = n == 0 && crate::sr2_wear::stock_pending();
                    lines.extend((0..n).filter(|&i| crate::sr2_wear::store_item(i).is_some_and(|s| crate::sr2_wear::sold_in(a, &s.slot))).map(Line::Wear));
                    if !lines.is_empty() && a != "tattoo parlor" {
                        lines.extend((0..crate::sr2_wear::colour_lines()).map(Line::WearColour));
                    }
                } else {
                    lines.push(Line::Info("Local SR2 customization assets are disabled or missing".into()));
                }
            }
            SiteKind::Other(a) if a == "music store" && !self.cat.songs150.is_empty() => lines.extend((0..self.cat.songs150.len()).map(Line::Song)), // play150
            SiteKind::Other(a) => lines.push(Line::Info(format!("{} (not yet)", pretty(a)))),
        }
        if lines.is_empty() {
            lines.push(Line::Info(if awaiting_stock { "Loading stock…" } else { "No stock available" }.into()));
        }
        let mut m = Menu { site, sel: 0, lines, tab: 0, dialog: None, awaiting_stock, look143: None };
        if retail() {
            let tabs = self.tabs_of(&m, combat);
            m.tab = 0;
            m.sel = self.first_in_tab(&m, combat, tabs.first().map(String::as_str));
        }
        m
    }

    /// Gun line: (text, price, buys ammo).
    fn gun_line(&self, i: usize, combat: &Combat) -> (String, i64, bool) {
        let g = &self.cat.guns[i];
        let owned = combat.ctl.inventory.slots.iter().flatten().any(|s| s.state.weapon.name.eq_ignore_ascii_case(&g.weapon));
        let mag = combat.catalog.get(&g.weapon).map_or(0, |(w, _)| w.magazine_size);
        if owned && mag > 0 {
            let rounds = mag * self.cat.mag_scalar;
            (format!("{} ammo x{rounds}", pretty(&g.weapon)), (g.cost / 10).max(10), true)
        } else if owned {
            (format!("{} (owned)", pretty(&g.weapon)), 0, false)
        } else {
            (pretty(&g.weapon), g.cost, false)
        }
    }

    /// Key press in walk mode; true if used.
    pub fn key(&mut self, code: KeyCode, combat: &mut Combat) -> bool {
        if let Some(used) = self.surgeon_key143(code, combat) { return used; } // cam143
        if retail() && self.menu.is_some() {
            return self.key_retail(code, combat); // shop30
        }
        if let Some(m) = self.menu.as_mut() {
            let n = m.lines.len().max(1);
            match code {
                KeyCode::KeyW | KeyCode::ArrowUp => m.sel = (m.sel + n - 1) % n,
                KeyCode::KeyS | KeyCode::ArrowDown => m.sel = (m.sel + 1) % n,
                KeyCode::Enter | KeyCode::Space | KeyCode::KeyE => {
                    let line = m.lines.get(m.sel).cloned();
                    self.confirm(line, combat);
                }
                KeyCode::Escape | KeyCode::Backspace | KeyCode::KeyQ => self.menu = None,
                _ => return matches!(code, KeyCode::KeyA | KeyCode::KeyD | KeyCode::ArrowLeft | KeyCode::ArrowRight),
            }
            return true;
        }
        if code == KeyCode::KeyE
            && let Some(s) = self.near
        {
            // shops27: the store works through its clerk: closed after a hold-up / with the clerk dead.
            if let Some(ci) = self.clerk_of(s) {
                if self.clerks.closed(ci) {
                    self.say(format!("{} is closed", self.cat.clerks[ci].shop));
                    return true;
                }
                self.clerks.greet(ci);
            }
            if self.surgeon_enter143(s, combat) { return true; } // cam143
            self.menu = Some(self.build_menu(s, combat));
            return true;
        }
        false
    }

    /// shops27: clerk spec index of a site.
    fn clerk_of(&self, site: usize) -> Option<usize> {
        let t = &self.cat.sites.get(site)?.trigger.name;
        self.cat.clerks.iter().position(|c| c.trigger.eq_ignore_ascii_case(t))
    }

    /// shops27: clerks (after combat; needs the renderer for uploads).
    pub fn update_clerks(&mut self, dt: f32, player: &Player, camera: &FlyCamera, combat: &mut Combat, renderer: &mut sr_render::Renderer) {
        let ev = self.clerks.update(dt, &self.cat.clerks, player, camera, combat, renderer);
        for m in ev.messages {
            self.say(m);
        }
        if let Some(ci) = self.menu.as_ref().and_then(|m| self.clerk_of(m.site))
            && self.clerks.closed(ci)
        {
            self.menu = None;
        }
    }

    /// shops27: clerks to draw.
    pub fn clerk_instances(&self) -> Vec<sr_render::EntityInstance<'_>> {
        self.clerks.instances(&self.cat.clerks)
    }

    fn confirm(&mut self, line: Option<Line>, combat: &mut Combat) {
        let cash = combat.ctl.wallet.cash;
        match line {
            Some(Line::Gun(i)) => {
                let (text, price, ammo) = self.gun_line(i, combat);
                let g = self.cat.guns[i].clone();
                if price == 0 && !ammo {
                    return self.say(text);
                }
                if cash < price {
                    return self.say(format!("Not enough cash for {text} (${price})"));
                }
                let w = combat.catalog.get(&g.weapon).map(|(w, _)| w.clone());
                let Some(w) = w else { return };
                let rounds = if ammo { w.magazine_size * self.cat.mag_scalar } else { w.magazine_size * self.cat.mag_scalar.max(1) };
                // A new gun replaces the one in its slot (one per category).
                if combat.give_weapon(&g.weapon, rounds, true).is_some() {
                    combat.ctl.wallet.remove(price);
                    if !ammo
                        && let Some(i) = crate::arsenal::slot_of(&w)
                    {
                        combat.ctl.inventory.selected = Some(i);
                    }
                    self.say(format!("Bought {text} for ${price}"));
                } else {
                    self.say("Ammo full");
                }
            }
            Some(Line::Food(i)) => {
                let f = self.cat.food[i].clone();
                if cash < f.cost {
                    return self.say(format!("Not enough cash for {} (${})", pretty(&f.name), f.cost));
                }
                if crate::item168::on() { // wheel168 (#307): retail store purchase = one item into the first free d-pad slot (sub_822F5A30)
                    if combat.inv168.full() {
                        let t = self.txt("LIQUORSTORE_CANNOT_CARRY_MORE", "You can't carry any more."); // retail string VERIFIED; 4-slot condition GUESSED
                        return self.say(t);
                    }
                    combat.ctl.wallet.remove(f.cost);
                    let k = combat.inv168.add(&f.name);
                    log::info!("wheel168: bought {} for ${} -> slot {k:?}, {} items", f.name, f.cost, combat.inv168.count());
                    return self.say(format!("Bought {} for ${}", pretty(&f.name), f.cost));
                }
                combat.ctl.wallet.remove(f.cost);
                if sr_ui::wheel32_on() {
                    // hud32: retail keeps bought food / drinks / booze / weed in the item inventory
                    // (radial inner ring) instead of using it at the counter. STILWATER_WHEEL32=0 = old.
                    let label = pretty(&f.name).to_ascii_uppercase();
                    combat.add_item(&f.name, &label, &f.bitmap, &f.group, f.health);
                    self.say(format!("Bought {} for ${} (hold Q: inner ring)", pretty(&f.name), f.cost));
                } else if f.health > 0.0 {
                    let healed = combat.ctl.health.health.heal(f.health);
                    self.say(format!("Ate {} (+{healed:.0} health) for ${}", pretty(&f.name), f.cost));
                } else {
                    self.say(format!("Bought {} for ${}", pretty(&f.name), f.cost)); // s31: booze / weed effects not modelled yet
                }
            }
            Some(Line::Song(i)) => { // play150 #236
                let s = self.cat.songs150[i].clone();
                if s.locked || crate::music150::owns(&s.cue) { return; }
                if cash < s.cost { return self.say(format!("Not enough cash for {} (${})", s.name, s.cost)); }
                combat.ctl.wallet.remove(s.cost);
                crate::music150::add(&s.cue);
                log::info!("music150: bought {} - {} ({}) for ${}", s.name, s.artist, s.cue, s.cost);
            }
            Some(Line::Save) => {
                let site = self.menu.as_ref().map(|m| m.site).unwrap_or(0);
                let label = self.cat.sites.get(site).map(|s| s.label.clone()).unwrap_or_default();
                if let Some(nav) = self.cat.cribs.iter().find(|(n, _)| *n == label).and_then(|(_, nav)| self.cat.defs.nav(nav)) {
                    self.respawn = Some((nav.pos, nav.engine_yaw()));
                } else if let Some(s) = self.cat.sites.get(site) {
                    self.respawn = Some((s.centre, 0.0));
                }
                self.respawn_crib = Some(label.clone());
                self.save_request = true;
                self.say(format!("Saved at {label}"));
                self.menu = None;
            }
            Some(Line::Wear(i)) => {
                // wear51: buy + put on an SR2 item (worn already = free re-wear)
                let Some(si) = crate::sr2_wear::store_item(i) else { return };
                let price = if crate::sr2_wear::is_worn(&si.item, &si.variant) { 0 } else { si.price };
                if cash < price {
                    return self.say(format!("Not enough cash for {} (${price})", si.label));
                }
                if crate::sr2_wear::wear(i) {
                    combat.ctl.wallet.remove(price);
                    self.say(format!("Bought {} for ${price}", si.label));
                }
            }
            Some(Line::WearColour(k)) => match crate::sr2_wear::recolour(k) {
                Some(t) => self.say(t),
                None => self.say("Buy an item first, then pick its colour"),
            },
            Some(Line::Stock(l)) => self.confirm143(&l, combat), // app143
            Some(Line::Info(t)) => self.say(t),
            Some(Line::Leave) | None => self.menu = None,
        }
    }

    /// Each frame (after combat): load, proximity, death -> respawn.
    pub fn update(&mut self, dt: f32, player: &mut Player, camera: &mut FlyCamera, combat: &mut Combat) {
        if let Some(rx) = &self.rx
            && let Ok(r) = rx.try_recv()
        {
            match r {
                Ok(c) => self.cat = c,
                Err(e) => log::error!("shops: loading failed: {e:#}"),
            }
            self.rx = None;
        }
        if let Some((_, t)) = self.message.as_mut() {
            *t -= dt;
            if *t <= 0.0 {
                self.message = None;
            }
        }
        // shop30 QA: STILWATER_SHOP30_QA_GOTO=1 puts the player on the nearest gun store trigger once.
        if !self.cat.sites.is_empty() && player.ready() && std::env::var("STILWATER_SHOP30_QA_GOTO").is_ok() && self.qa_t == 0.0 && self.near.is_none() {
            // wear51: STILWATER_SHOP30_QA_GOTO=clothing -> nearest clothing store instead
            // wear51: =tattoo / =jewelry too
            let kind = demo_kind(std::env::var("STILWATER_SHOP30_QA_GOTO").unwrap_or_default().trim());
            // wear51 QA: STILWATER_WEAR50_QA_CASH=<n> = wallet at the teleport (to test purchases)
            if let Some(c) = std::env::var("STILWATER_WEAR50_QA_CASH").ok().and_then(|v| v.trim().parse::<i64>().ok()) { combat.ctl.wallet.cash = c; }
            if let Some(site) = self.nearest(&kind, player.position()).cloned() {
                let d = self.cat.clerks.iter().find(|c| c.trigger.eq_ignore_ascii_case(&site.trigger.name)).map(|c| c.pos - site.centre);
                let yaw = d.map_or(player.facing(), |d| (-d.x).atan2(-d.z));
                log::info!("shop30 qa: goto {} at {:.2} (clerk dir {d:?})", site.label, site.centre);
                let off = std::env::var("STILWATER_CAM143_QA_OFF").ok().and_then(|v| v.split_once(',').and_then(|(a, b)| Some(Vec3::new(a.trim().parse().ok()?, 0.0, b.trim().parse().ok()?)))).unwrap_or_default(); // cam143 QA: start beside the spot
                crate::mission::Mission::teleport(player, camera, site.centre + off, yaw);
                if crate::mission::comp110::comp134_on() { self.qa_t = 1e-6; } // comp134 QA: once (a locked crib never sets near)
            }
        }
        crate::fnf120::update(self, player, combat); // play120 #86: Forgive and Forget
        let walking = player.active && !player.in_vehicle();
        let p = player.position();
        self.near = walking.then(|| self.site_at(p)).flatten();
        if self.near.is_none_or(|n| self.menu.as_ref().is_some_and(|m| m.site != n)) {
            self.menu = None;
        }
        // cam143: the surgeon visit ends with its reach / walk mode / life; failed page load = fee back
        if self.surgeon_site143().is_some_and(|s| self.near != Some(s)) || (self.surgeon143.is_some() && combat.ctl.health.health.is_dead()) { self.surgeon_abort143(combat); }
        if std::mem::take(&mut self.surgeon_refund143) { combat.ctl.wallet.add(surgeon143::FEE); }
        if let Some(m) = &self.menu && m.awaiting_stock && m.dialog.is_none() {
            let ready = match &self.cat.sites[m.site].kind {
                SiteKind::Guns => combat.loaded(),
                _ => crate::sr2_wear::store_len() > 0 || !crate::sr2_wear::stock_pending(),
            };
            if ready { self.menu = Some(self.build_menu(m.site, combat)); }
        }
        // shops27 QA: STILWATER_SHOP_QA_OPEN=<s> opens the store menu once <s> s after reaching a store.
        let keys177 = std::env::var("STILWATER_SHOP30_QA_KEYS").is_ok(); // fix177 QA: with a key list the clock also runs outside a store (a goto that missed stopped the whole list)
        if let Some(at) = std::env::var("STILWATER_SHOP_QA_OPEN").ok().and_then(|v| v.trim().parse::<f32>().ok()).or(keys177.then_some(f32::MAX)) {
            if self.near.is_some() || (keys177 && self.qa_t > 1e-3) {
                self.qa_t += dt;
                if self.qa_t >= at && self.qa_t - dt < at && self.menu.is_none() {
                    self.key(KeyCode::KeyE, combat);
                    log::info!("shops27 qa: menu opened ({})", self.menu.is_some());
                }
                // shop30 QA: STILWATER_SHOP30_QA_KEYS="5:E,6:S,7:Enter" presses store keys at <s> after reaching the store.
                if let Ok(list) = std::env::var("STILWATER_SHOP30_QA_KEYS") {
                    // fix177 QA: 3 s after a goto the interior is loaded: once more if he is not at the store (he fell onto / through the not yet loaded floor)
                    if let Some((t, at, yaw)) = GOTO177.with(|g| g.get()) && self.qa_t >= t {
                        GOTO177.with(|g| g.set(None));
                        if self.near.is_none() { log::info!("shop30 qa: not at the store ({:.1} vs {:.1}), again", player.position(), at); crate::mission::Mission::teleport(player, camera, at, yaw); }
                    }
                    for item in list.split(',') {
                        let Some((t, k)) = item.split_once(':') else { continue };
                        let Ok(t) = t.trim().parse::<f32>() else { continue };
                        if self.qa_t >= t && self.qa_t - dt < t {
                            if let Some(g) = k.trim().strip_prefix("goto ") { // gang176 QA: "20:goto clothing downtown"
                                let (kind, name) = g.split_once(' ').unwrap_or((g, ""));
                                let (kind, name, p) = (demo_kind(kind), name.trim().to_ascii_lowercase(), player.position());
                                let to = self.cat.sites.iter().filter(|s| s.kind == kind && s.label.to_ascii_lowercase().contains(&name)).min_by(|a, b| (a.centre - p).length().total_cmp(&(b.centre - p).length())).cloned();
                                let Some(site) = to else { log::warn!("shop30 qa: no {g}; have {:?}", self.cat.sites.iter().filter(|s| s.kind == kind).map(|s| &s.label).collect::<Vec<_>>()); continue };
                                let d = self.cat.clerks.iter().find(|c| c.trigger.eq_ignore_ascii_case(&site.trigger.name)).map(|c| c.pos - site.centre);
                                log::info!("shop30 qa: goto {} at {:.2}", site.label, site.centre);
                                self.menu = None;
                                crate::mission::Mission::teleport(player, camera, site.centre, d.map_or(player.facing(), |d| (-d.x).atan2(-d.z)));
                                GOTO177.with(|g| g.set(Some((self.qa_t + 3.0, site.centre, d.map_or(player.facing(), |d| (-d.x).atan2(-d.z)))))); // fix177 QA
                                continue;
                            }
                            let code = match k.trim().to_ascii_lowercase().as_str() {
                                "enter" => KeyCode::Enter,
                                "esc" => KeyCode::Escape,
                                "e" => KeyCode::KeyE,
                                "q" => KeyCode::KeyQ,
                                "w" => KeyCode::KeyW,
                                "s" => KeyCode::KeyS,
                                "a" => KeyCode::KeyA,
                                "d" => KeyCode::KeyD,
                                // ui178 QA: "mouse 360 300" (1280 x 720 space of the shown window), "click", "wheel -1", "pad a|b|up|down|left|right|lt|rt"
                                m if m.starts_with("mouse ") => {
                                    let v: Vec<f32> = m[6..].split_whitespace().filter_map(|x| x.parse().ok()).collect();
                                    if let [x, y] = v[..] {
                                        let (w, h) = QA_WIN178.with(|c| c.get());
                                        let s = h / 720.0;
                                        crate::store_mouse178::moved(self, combat, (w - 1280.0 * s) * 0.5 + x * s, y * s);
                                        log::info!("shop30 qa: {k} at {t}s, picked {:?}", self.menu.as_ref().map(|m| m.sel));
                                    }
                                    continue;
                                }
                                "click" => { let hit = crate::store_mouse178::click(self, combat); log::info!("shop30 qa: click at {t}s hit {hit} menu {} dialog {}", self.menu.is_some(), self.menu.as_ref().is_some_and(|m| m.dialog.is_some())); continue; }
                                m if m.starts_with("wheel ") => { let hit = crate::store_mouse178::wheel(self, combat, m[6..].trim().parse().unwrap_or(0.0)); log::info!("shop30 qa: {k} at {t}s over the list {hit}"); continue; }
                                m if m.starts_with("pad ") => {
                                    use crate::input_device as p;
                                    let b = match m[4..].trim() { "a" => p::A, "b" => p::B, "up" => p::DPAD_UP, "down" => p::DPAD_DOWN, "left" => p::DPAD_LEFT, "right" => p::DPAD_RIGHT, "lt" => p::LT, "rt" => p::RT, "y" => p::Y, _ => 0 };
                                    crate::pers159::QA_PAD165.store(b, std::sync::atomic::Ordering::Relaxed);
                                    log::info!("shop30 qa: {k} at {t}s menu {}", self.menu.is_some());
                                    continue;
                                }
                                _ => continue,
                            };
                            let used = self.key(code, combat);
                            log::info!("shop30 qa: key {k} at {t}s used {used} menu {}", self.menu.is_some());
                        }
                    }
                }
            }
        }
        // Death: wake up at the crib.
        if combat.loaded() && combat.ctl.health.health.is_dead() && player.active && !crate::death33::on() { // death33: death33.rs owns death when on
            self.dead_t += dt;
            if self.dead_t >= RESPAWN_SECONDS {
                self.dead_t = 0.0;
                self.respawn_player(player, camera, combat);
            }
        } else {
            self.dead_t = 0.0;
        }
        if store_cam143::on() { self.update_camera143(dt, player, camera, combat); } else { self.update_camera(player, camera); } // cam143 (old: shop30 camera lock)
    }

    fn site_at(&self, p: Vec3) -> Option<usize> {
        let reachable = |s: &Site| self.cat.defs.trigger_contains(&s.trigger, p) || s.centre.distance_squared(p) < REACH * REACH;
        if let Some(m) = &self.menu && reachable(&self.cat.sites[m.site]) {
            return Some(m.site);
        }
        if let Some(s) = self.surgeon_site143() && reachable(&self.cat.sites[s]) { return Some(s); } // cam143
        self.cat.sites.iter().enumerate().filter(|(_, s)| reachable(s) && crib_open134(s))
            .min_by(|(_, a), (_, b)| a.centre.distance_squared(p).total_cmp(&b.centre.distance_squared(p)))
            .map(|(i, _)| i)
    }

    /// Put the player at the respawn point, full health, notoriety cleared.
    pub fn respawn_player(&mut self, player: &mut Player, camera: &mut FlyCamera, combat: &mut Combat) {
        let (pos, yaw) = self.respawn.or_else(|| self.cat.defs.nav(DEFAULT_RESPAWN).map(|n| (n.pos, n.engine_yaw()))).unwrap_or((player.position(), 0.0));
        crate::mission::Mission::teleport(player, camera, pos, yaw);
        combat.ctl.health.health.revive_full();
        let now = combat.ctl.now;
        for f in sr_gameplay::Faction::ALL {
            combat.ctl.notoriety.reset(f, now);
        }
        combat.ctl.projectiles.clear();
        self.say(format!("Respawned at {}", self.respawn_crib.as_deref().unwrap_or("the Saints Row loft")));
    }

    pub fn view(&self, combat: &Combat) -> Option<ShopView> {
        if let Some(v) = self.surgeon_view143(combat) { return Some(v); } // cam143
        if let Some(m) = &self.menu {
            if retail() {
                return Some(ShopView { store: Some(self.retail_view(m, combat)), ..Default::default() }); // shop30
            }
            let site = &self.cat.sites[m.site];
            // A window of VISIBLE lines around the selection.
            const VISIBLE: usize = 12;
            let first = m.sel.saturating_sub(VISIBLE / 2).min(m.lines.len().saturating_sub(VISIBLE));
            let lines = m
                .lines
                .iter()
                .enumerate()
                .skip(first)
                .take(VISIBLE)
                .map(|(i, l)| {
                    let (t, p) = match l {
                        Line::Gun(g) => {
                            let (t, p, _) = self.gun_line(*g, combat);
                            (t, if p > 0 { format!("${p}") } else { String::new() })
                        }
                        Line::Food(f) => {
                            let f = &self.cat.food[*f];
                            (format!("{} (+{:.0})", pretty(&f.name), f.health), format!("${}", f.cost))
                        }
                        Line::Song(i) => { let s = &self.cat.songs150[*i]; (format!("{} - {}", s.name, s.artist), format!("${}", s.cost)) } // play150
                        Line::Wear(w) => crate::sr2_wear::store_item(*w).map_or((String::new(), String::new()), |s| (s.label, format!("${}", s.price))), // wear51
                        Line::WearColour(k) => (crate::sr2_wear::palette_name(*k).unwrap_or_default(), String::new()), // wear51
                        Line::Stock(l) => { let (n, r, ..) = self.line143(l, None); (n, r) } // app143
                        Line::Save => ("Save game".into(), String::new()),
                        Line::Info(t) => (t.clone(), String::new()),
                        Line::Leave => ("Leave".into(), String::new()),
                    };
                    (t, p, i == m.sel)
                })
                .collect();
            return Some(ShopView {
                title: site.label.clone(),
                lines,
                footer: format!("Cash ${}   W/S select   E buy   Q leave", combat.ctl.wallet.cash),
                prompt: self.message.as_ref().map(|m| m.0.clone()),
                store: None, // shop30
            });
        }
        let prompt = self
            .message
            .as_ref()
            .map(|m| m.0.clone())
            .or_else(|| self.near.map(|n| if crate::mission::hud::hud33_on() { self.enter_prompt33(n) } else { format!("E: {}", self.cat.sites[n].label) }))
            .or_else(|| (self.dead_t > 0.0).then(|| "Wasted".to_owned()));
        prompt.map(|p| ShopView { prompt: Some(p), ..Default::default() })
    }

    /// Nearest site of a kind (for the screenshot demo / tests).
    pub fn nearest(&self, kind: &SiteKind, from: Vec3) -> Option<&Site> {
        self.cat
            .sites
            .iter()
            .filter(|s| s.kind == *kind)
            .min_by(|a, b| (a.centre - from).length().total_cmp(&(b.centre - from).length()))
    }
}

/// `--shop-demo guns|food|crib` (with `--walk --pos ...` near a store):
/// walk onto the nearest such site, open its menu, buy the first line,
/// leave the menu open for the screenshot.
#[allow(clippy::too_many_arguments)]
pub fn screenshot_demo(
    kind: &str,
    shops: &mut Shops,
    combat: &mut Combat,
    player: &mut Player,
    entities: &mut crate::entities::Entities,
    peds: &mut crate::peds::Peds,
    camera: &mut FlyCamera,
    world: &crate::world::World,
    renderer: &mut sr_render::Renderer,
) {
    let dt = 1.0 / 30.0;
    let keys = std::collections::HashSet::new();
    let t0 = std::time::Instant::now();
    let want = demo_kind(kind);
    let appearance = matches!(&want, SiteKind::Other(a) if appearance_store(a)) && crate::sr2_wear::enabled();
    let step = |shops: &mut Shops, combat: &mut Combat, player: &mut Player, entities: &mut crate::entities::Entities, peds: &mut crate::peds::Peds, camera: &mut FlyCamera, renderer: &mut sr_render::Renderer| {
        player.frame(&keys, dt, camera, world, renderer);
        entities.update(dt, player, renderer);
        if appearance { entities.wear50_frame(renderer); }
        peds.update(dt, player, camera, world, renderer);
        combat.update(dt, Default::default(), player, camera, entities, peds, renderer);
        shops.update(dt, player, camera, combat);
    };
    while (!shops.loaded() || !combat.loaded() || (appearance && crate::sr2_wear::stock_pending())) && t0.elapsed().as_secs() < 120 {
        step(shops, combat, player, entities, peds, camera, renderer);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    for s in &shops.cat.sites {
        log::info!("shop-demo: site {:?} {} at {:.1}", s.kind, s.label, s.centre);
    }
    let Some(site) = shops.nearest(&want, player.position()).cloned() else {
        log::warn!("shop-demo: no {kind} site");
        return;
    };
    log::info!("shop-demo: {} at {:.1} ({:.0} m away)", site.label, site.centre, (site.centre - player.position()).length());
    crate::mission::Mission::teleport(player, camera, site.centre, 0.0);
    for _ in 0..240 {
        step(shops, combat, player, entities, peds, camera, renderer);
        if player.on_ground() && shops.near.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    // Camera behind the player, looking at the counter.
    for _ in 0..20 {
        step(shops, combat, player, entities, peds, camera, renderer);
    }
    combat.ctl.wallet.add(5000); // demo money
    if !shops.key(KeyCode::KeyE, combat) || !shops.menu_open() {
        log::warn!("shop-demo: not at the site (player {:.1})", player.position());
        return;
    }
    if want == SiteKind::Food {
        combat.ctl.health.health.damage(80.0, sr_gameplay::DeathCause::Damage);
    }
    shops.key(KeyCode::Enter, combat);
    if matches!(shops.menu.as_ref().and_then(|m| m.dialog.as_ref()), Some(Dialog::Confirm { .. })) {
        shops.key(KeyCode::Enter, combat);
    }
    shops.key(KeyCode::KeyS, combat);
    step(shops, combat, player, entities, peds, camera, renderer);
    let started = std::time::Instant::now();
    while appearance && entities.wear50.pending() && started.elapsed().as_secs() < 20 {
        step(shops, combat, player, entities, peds, camera, renderer);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    log::info!(
        "shop-demo: cash ${}, health {:.2}, weapons {:?}, save_request {}",
        combat.ctl.wallet.cash,
        combat.ctl.health.health.fraction(),
        combat.ctl.inventory.listing(),
        shops.save_request
    );
}

// ---------------------------------------------------------------- shop30: retail store screen + camera

impl Shops {
    /// hud33 (user s33 item 7): retail store trigger prompt = HUD_PRESS_BLANK_TO_BLANK "Press %s to %s."
    /// with the store action message (STORE_WEAPON STORE_MSG "purchase weapons", TRIGGER_FOOD "purchase
    /// food", TRIGGER_SAVE "save", STORE_<ACTION>_MSG). Strings VERIFIED in US_Strings; the pairing
    /// (key = `$Trigger action` upper-cased) GUESSED from the key names.
    fn enter_prompt33(&self, n: usize) -> String {
        let site = &self.cat.sites[n];
        let msg = match &site.kind {
            SiteKind::Guns => self.txt("STORE_WEAPON STORE_MSG", "purchase weapons"),
            SiteKind::Food => self.txt("TRIGGER_FOOD", "purchase food"),
            SiteKind::Crib => self.txt("TRIGGER_SAVE", "save"),
            SiteKind::Other(a) => self.txt(&format!("STORE_{}_MSG", a.to_ascii_uppercase()), "enter"),
        };
        self.txt("HUD_PRESS_BLANK_TO_BLANK", "Press %s to %s.").replacen("%s", "{Interact}", 1).replacen("%s", &msg, 1)
    }

    fn txt(&self, key: &str, fallback: &str) -> String {
        if let Some(t) = crate::sr2clothes188::text(key) { return t; } // sr2clothes188
        self.cat.strings.get(key).map(|s| s.replace("\\n", "\n")).unwrap_or_else(|| fallback.to_owned())
    }

    /// shop30: tab key of a menu line.
    fn line_tab(&self, l: &Line, combat: &Combat) -> String {
        match l {
            Line::Gun(i) => combat
                .catalog
                .get(&self.cat.guns[*i].weapon)
                .map(|(w, _)| w.category.trim().to_ascii_uppercase())
                .filter(|c| !c.is_empty())
                .unwrap_or_else(|| "WPNCAT_SPECIAL".into()),
            Line::Food(_) => "FB_SUBTITLE_FOOD".into(),
            Line::Song(i) => self.cat.songs150[*i].genre.clone(), // play150
            Line::Wear(i) => crate::sr2_wear::store_item(*i).map(|s| s.slot.to_ascii_uppercase()).unwrap_or_default(), // wear51
            Line::WearColour(k) => crate::sr2_wear::colour_tab(*k), // wear51, wear52: primary/secondary/tertiary
            Line::Stock(l) => self.tab143(l), // app143
            _ => String::new(),
        }
    }

    /// shop30: tab keys of a menu (weapon store: GUN_TABS order, only tabs with items).
    fn tabs_of(&self, m: &Menu, combat: &Combat) -> Vec<String> {
        let keys: Vec<String> = m.lines.iter().map(|l| self.line_tab(l, combat)).collect();
        let mut tabs: Vec<String> = GUN_TABS.iter().filter(|t| keys.iter().any(|k| k == *t)).map(|t| t.to_string()).collect();
        for k in keys {
            if !tabs.contains(&k) {
                tabs.push(k);
            }
        }
        tabs
    }

    fn first_in_tab(&self, m: &Menu, combat: &Combat, tab: Option<&str>) -> usize {
        let tab = tab.unwrap_or("");
        m.lines.iter().position(|l| self.line_tab(l, combat) == tab).unwrap_or(0)
    }

    /// Line indices of the current tab.
    fn tab_lines(&self, m: &Menu, combat: &Combat) -> Vec<usize> {
        let tabs = self.tabs_of(m, combat);
        let cur = tabs.get(m.tab).cloned().unwrap_or_default();
        (0..m.lines.len()).filter(|&i| self.line_tab(&m.lines[i], combat) == cur).collect()
    }

    /// shop30: (display name, price text, price, info lines) of a line.
    fn retail_line(&self, l: &Line, combat: &Combat) -> (String, String, i64, Vec<(String, String)>) {
        let cost = self.txt("STORE_PRICE", "Cost");
        match l {
            Line::Gun(i) => {
                let g = &self.cat.guns[*i];
                let name = self.txt(&g.weapon, &pretty(&g.weapon));
                let slot = combat.ctl.inventory.slots.iter().flatten().find(|s| s.state.weapon.name.eq_ignore_ascii_case(&g.weapon));
                let (_, price, ammo) = self.gun_line(*i, combat);
                let mut info = Vec::new();
                let ptxt = if slot.is_some() && !ammo { self.txt("STORE_OWNED", "OWNED") } else { format!("${price}") };
                if slot.is_none() || ammo {
                    info.push((cost, format!("${price}")));
                }
                if let Some(s) = slot.filter(|_| ammo) {
                    let have = s.state.magazine + s.state.reserve;
                    let max = s.state.weapon.max_rounds;
                    let v = if max > 0 && have >= max { self.txt("AMMO_MAX_REACHED", "MAX") } else { have.to_string() };
                    info.push((self.txt("CURRENT_AMMO", "Current Ammo"), v));
                }
                (name, ptxt, if slot.is_some() && !ammo { 0 } else { price }, info)
            }
            Line::Food(f) => {
                let f = &self.cat.food[*f];
                let name = if f.display.is_empty() { pretty(&f.name) } else { self.txt(&f.display, &pretty(&f.name)) };
                (name, format!("${}", f.cost), f.cost, vec![(cost, format!("${}", f.cost))])
            }
            Line::Song(i) => { // play150 #236
                let s = &self.cat.songs150[*i];
                let art = vec![(self.txt("MP3_PLAYLIST_DETAILS_ARTIST", "ARTIST"), if s.artist.is_empty() { self.txt("MUSIC_ARTIST_UNKNOWN", "Unknown") } else { s.artist.clone() })];
                if crate::music150::owns(&s.cue) { return (s.name.clone(), self.txt("STORE_OWNED", "OWNED"), 0, art); }
                if s.locked { return (s.name.clone(), self.txt("MUSIC_STORE_LOCKED", "LOCKED"), 0, art); }
                (s.name.clone(), format!("${}", s.cost), s.cost, vec![art[0].clone(), (cost, format!("${}", s.cost))])
            }
            Line::Wear(i) => {
                // wear51: SR2 item name (retail display strings not wired: xtbl Name), worn = OWNED
                let Some(si) = crate::sr2_wear::store_item(*i) else { return (String::new(), String::new(), 0, Vec::new()) };
                if crate::sr2_wear::is_worn(&si.item, &si.variant) { return (si.label, self.txt("STORE_OWNED", "OWNED"), 0, Vec::new()); }
                (si.label, format!("${}", si.price), si.price, vec![(cost, format!("${}", si.price))])
            }
            Line::WearColour(k) => {
                // wear51: colour line; info = which item it recolours
                let n = crate::sr2_wear::palette_name(*k).unwrap_or_default();
                (n, String::new(), 0, vec![("Item".into(), crate::sr2_wear::recolour_target().unwrap_or_else(|| "-".into()))])
            }
            Line::Stock(l) => self.line143(l, self.menu.as_ref().and_then(|m| m.look143.as_ref())), // app143
            Line::Save => ("SAVE GAME".into(), String::new(), 0, Vec::new()),
            Line::Info(t) => (t.clone(), String::new(), 0, Vec::new()),
            Line::Leave => (self.txt("CONTROL_BACK", "BACK"), String::new(), 0, Vec::new()),
        }
    }

    /// shop30: store title band (retail strings; other stores keep their shop name).
    fn retail_title(&self, site: usize) -> String {
        let s = &self.cat.sites[site];
        match &s.kind {
            SiteKind::Guns => self.txt("WPNSTOR_TITLE_FRIENDLY_FIRE", "FRIENDLY FIRE"),
            SiteKind::Food => self.txt("CELL_FRECKLE", "Freckle Bitch's").to_uppercase(),
            _ => s.label.to_uppercase(),
        }
    }

    fn leave_text(&self, site: usize) -> String {
        match &self.cat.sites[site].kind {
            SiteKind::Guns => self.txt("WPNSTOR_LEAVE_FULL_FRIENDLY_FIRE", "Do you really want to leave Friendly Fire?"),
            SiteKind::Food => self.txt("FB_LEAVE_FULL", "Do you really want to leave Freckle Bitch's?"),
            _ => format!("Do you really want to leave {}?", self.cat.sites[site].label),
        }
    }

    /// shop30: retail store keys (KBM: W/S select, Q/E A/D tabs, Enter/Space purchase,
    /// Esc/Backspace back; the pad sends the same keys from app_pad.rs).
    fn key_retail(&mut self, code: KeyCode, combat: &mut Combat) -> bool {
        let Some(mut m) = self.menu.take() else { return false };
        let accept = matches!(code, KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space);
        let back = matches!(code, KeyCode::Escape | KeyCode::Backspace);
        let mut close = false;
        let mut buy: Option<Line> = None;
        // coord34: retail menu_base sounds (strings next to menu_base_boot in the exe: SYS_MENU_SCROLL/LR/SELECT/BACK/YES/NO, SYS_STORE_NO_PURCHASE).
        let mut cue: Option<&'static str> = None;
        if let Some(d) = m.dialog.clone() {
            let toggle = matches!(code, KeyCode::KeyA | KeyCode::KeyD | KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::KeyW | KeyCode::KeyS | KeyCode::ArrowUp | KeyCode::ArrowDown | KeyCode::KeyQ | KeyCode::KeyE);
            m.dialog = match d {
                Dialog::Confirm { line, yes } => {
                    if toggle {
                        cue = Some("SYS_MENU_SCROLL");
                        Some(Dialog::Confirm { line, yes: !yes })
                    } else if accept && yes {
                        buy = Some(line);
                        None
                    } else if accept || back {
                        cue = Some(if back { "SYS_MENU_BACK" } else { "SYS_MENU_NO" });
                        None
                    } else {
                        Some(Dialog::Confirm { line, yes })
                    }
                }
                Dialog::Leave { yes } => {
                    if toggle {
                        cue = Some("SYS_MENU_SCROLL");
                        Some(Dialog::Leave { yes: !yes })
                    } else if accept && yes {
                        cue = Some("SYS_MENU_YES");
                        close = true;
                        None
                    } else if accept || back {
                        cue = Some(if back { "SYS_MENU_BACK" } else { "SYS_MENU_NO" });
                        None
                    } else {
                        Some(Dialog::Leave { yes })
                    }
                }
                d @ (Dialog::Funds(_) | Dialog::Notice(..)) => { if accept || back { cue = Some("SYS_MENU_OKAY"); } (!(accept || back)).then_some(d) }
            };
        } else if let Some((c, b)) = self.key143(&mut m, code, combat) {
            (cue, buy) = (c, b); // app143
        } else {
            let tabs = self.tabs_of(&m, combat);
            let nt = tabs.len().max(1);
            match code {
                KeyCode::KeyW | KeyCode::ArrowUp | KeyCode::KeyS | KeyCode::ArrowDown => {
                    let rows = self.tab_lines(&m, combat);
                    if !rows.is_empty() {
                        let at = rows.iter().position(|&i| i == m.sel).unwrap_or(0);
                        let n = rows.len();
                        let up = matches!(code, KeyCode::KeyW | KeyCode::ArrowUp);
                        m.sel = rows[if up { (at + n - 1) % n } else { (at + 1) % n }];
                        cue = Some("SYS_MENU_SCROLL");
                    }
                }
                KeyCode::KeyQ | KeyCode::KeyA | KeyCode::ArrowLeft | KeyCode::KeyE | KeyCode::KeyD | KeyCode::ArrowRight => {
                    let left = matches!(code, KeyCode::KeyQ | KeyCode::KeyA | KeyCode::ArrowLeft);
                    m.tab = if left { (m.tab + nt - 1) % nt } else { (m.tab + 1) % nt };
                    if nt > 1 { cue = Some("SYS_MENU_LR"); }
                    m.sel = self.first_in_tab(&m, combat, tabs.get(m.tab).map(String::as_str));
                }
                _ if back => { m.dialog = Some(Dialog::Leave { yes: true }); cue = Some("SYS_MENU_BACK"); }
                _ if accept => {
                    if let Some(l) = m.lines.get(m.sel).cloned() {
                        let (name, _, price, _) = self.retail_line(&l, combat);
                        match &l {
                            Line::Gun(_) if price <= 0 => {
                                cue = Some("SYS_ERROR_BEEP");
                                m.dialog = Some(Dialog::Notice(self.txt("MENU_TITLE_NOTICE", "NOTICE"), self.txt("STORE_OWNED", "OWNED")));
                            }
                            Line::Song(i) if price <= 0 => { // play150: owned / locked
                                cue = Some("SYS_ERROR_BEEP");
                                let own = crate::music150::owns(&self.cat.songs150[*i].cue);
                                m.dialog = Some(Dialog::Notice(self.txt("MENU_TITLE_NOTICE", "NOTICE"), if own { self.txt("STORE_OWNED", "OWNED") } else { self.txt("MUSIC_STORE_TRACK_LOCKED", "This track is currently locked.") }));
                            }
                            Line::Gun(_) | Line::Food(_) | Line::Wear(_) | Line::Song(_) if combat.ctl.wallet.cash < price => {
                                cue = Some("SYS_STORE_NO_PURCHASE");
                                m.dialog = Some(Dialog::Funds(name));
                            }
                            Line::Gun(_) | Line::Food(_) | Line::Wear(_) | Line::Song(_) => { m.dialog = Some(Dialog::Confirm { line: l, yes: true }); cue = Some("SYS_MENU_SELECT"); }
                            _ => buy = Some(l),
                        }
                    }
                }
                _ => {
                    self.menu = Some(m);
                    return false;
                }
            }
        }
        let site = m.site;
        self.menu = if close { None } else { Some(m) };
        if let Some(l) = buy {
            let before = combat.ctl.wallet.cash;
            self.confirm(Some(l.clone()), combat);
            if let (Line::Gun(i), Some(m)) = (&l, self.menu.as_mut()) {
                if combat.ctl.wallet.cash == before {
                    // purchase refused (ammo full): retail WPNSTOR_TEXT_MAX_AMMO_STORE
                    let name = self.cat.strings.get(&self.cat.guns[*i].weapon).map(str::to_owned).unwrap_or_else(|| pretty(&self.cat.guns[*i].weapon));
                    let t = self.cat.strings.get("WPNSTOR_TEXT_MAX_AMMO_STORE").map(|s| s.replace("\\n", "\n").replacen("%s", &name, 1)).unwrap_or_else(|| format!("You can't hold any more ammo for {name}."));
                    m.dialog = Some(Dialog::Notice(self.cat.strings.get("MENU_TITLE_NOTICE").unwrap_or("NOTICE").to_owned(), t));
                }
            }
            log::info!("shop30: purchase at site {site}: cash {before} -> {}", combat.ctl.wallet.cash);
            // coord34: paid -> SYS_STORE_PURCHASE (retail foley.xtbl cue; the hookup in the exe is GUESSED), refused -> error beep.
            cue = Some(if combat.ctl.wallet.cash < before { "SYS_STORE_PURCHASE" } else if matches!(l, Line::Stock(_)) { "SYS_MENU_SELECT" /* app143: wear / take off */ } else { "SYS_STORE_NO_PURCHASE" });
        }
        if let Some(c) = cue.filter(|_| shopsfx34() && !crate::store_mouse178::muted()) {
            crate::sfx::play_ui(c);
            log::info!("coord34 shop sfx {c}");
        }
        true
    }

    /// shop30: the retail store screen of the open menu.
    fn retail_view(&self, m: &Menu, combat: &Combat) -> StoreScreen {
        let tabs = self.tabs_of(m, combat);
        let rows_i = self.tab_lines(m, combat);
        let mut rows = Vec::new();
        let mut info = Vec::new();
        for &i in &rows_i {
            let (name, ptxt, _, inf) = self.retail_line(&m.lines[i], combat);
            if i == m.sel {
                info = inf;
            }
            rows.push((name, ptxt, i == m.sel));
        }
        let tab_label = |k: &str| match k {
            "" => self.cat.sites[m.site].label.to_uppercase(),
            k => self.txt(k, &pretty(k)).to_uppercase(),
        };
        let dialog = m.dialog.as_ref().map(|d| match d {
            Dialog::Confirm { line: Line::Stock(l), yes } if self.ask143(l).is_some() => {
                let (title, text) = self.ask143(l).unwrap_or_default(); // app143
                (title, text, *yes, true)
            }
            Dialog::Confirm { line, yes } => {
                let (name, _, price, _) = self.retail_line(line, combat);
                let t = self.cat.strings.get("STORE_TEXT_CONFIRM_PURCHASE_FULL").map(|s| s.replacen("%s", &name, 1).replacen("%s", &format!("${price}"), 1)).unwrap_or_else(|| format!("Do you wish to purchase \"{name}\" for ${price}?"));
                (self.txt("STORE_TITLE_PURCHASING", "PURCHASING"), t, *yes, true)
            }
            Dialog::Funds(name) => {
                let t = self.cat.strings.get("STORE_TEXT_INSUFFICIENT_FUNDS_BLANK").map(|s| s.replace("\\n", "\n").replacen("%s", name, 1)).unwrap_or_else(|| format!("You do not have enough money to purchase \"{name}.\""));
                (self.txt("STORE_TITLE_INSUFFICIENT_FUNDS", "INSUFFICIENT FUNDS"), t, true, false)
            }
            Dialog::Leave { yes } => (self.txt("MENU_TITLE_CONFIRM", "CONFIRM"), m.look143.as_ref().map_or_else(|| self.leave_text(m.site), |k| self.leave143(k, m.site)), *yes, true), // app143
            Dialog::Notice(t, x) => (t.clone(), x.clone(), true, false),
        });
        let mut out = StoreScreen {
            title: self.retail_title(m.site),
            tabs: tabs.iter().map(|k| tab_label(k)).collect(),
            tab: m.tab.min(tabs.len().saturating_sub(1)),
            rows,
            info,
            cash: combat.ctl.wallet.cash,
            dialog,
            accept: self.txt("CONTROL_PURCHASE", "PURCHASE"),
            back: self.txt("CONTROL_BACK", "BACK"),
        };
        self.screen143(m, &mut out); // app143
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mission::defs::Shape;

    #[test]
    fn closer_counter_wins_until_an_open_menu_leaves_reach() {
        let mut shops = Shops::new(None);
        for (name, kind, x) in [("first", SiteKind::Other("liquor store".into()), 0.0), ("second", SiteKind::Food, 2.0)] {
            shops.cat.sites.push(Site {
                trigger: TriggerDef { name: name.into(), shape: Shape::Sphere(1.0), start_nav: name.into(), disabled: false },
                kind,
                label: name.into(),
                centre: Vec3::new(x, 0.0, 0.0),
            });
        }
        let overlap = Vec3::new(1.25, 0.0, 0.0);
        assert_eq!(shops.site_at(overlap), Some(1));
        shops.near = Some(0);
        let mut combat = Combat::new(None);
        assert!(shops.key(KeyCode::KeyE, &mut combat));
        assert_eq!(shops.site_at(overlap), Some(0));
        assert_eq!(shops.site_at(Vec3::new(2.0, 0.0, 0.0)), Some(1));
    }
}
