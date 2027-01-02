// SPDX-License-Identifier: Apache-2.0
//! app143 (#233 clothing stores, #234 tattoo parlors, jewelry, hair salons): the RETAIL SR1 appearance stock.
//!
//! Data (VERIFIED in the retail tables):
//! - customization_stores.xtbl: `Shops/Shop_Element/Shop` = shops_sr_city.xtbl `Name`; `Items/Store_Item` = item + optional
//!   variant list (empty = every variant).
//! - customization_items.xtbl: item -> `Wear_Options` (mesh + Active / Required / Incompatible flags), `Variants`
//!   (material name or a space separated list of material names, Price, Respect_Bonus), tattoos with `UV_Data`.
//! - customization_icons.xtbl: the store tabs (HEAD, UPPER BODY, ...) and the categories in them.
//! - player_cust.xtbl: mesh -> body slot (one item per slot) and the variants that really exist for the mesh; its
//!   Obscured_VIDs (what a piece hides on the body) are applied by sr-character `assemble`.
//! - customization_default_items.xtbl: the outfit a new player owns and wears.
//!
//! Wear options: a flag is set while any worn piece lists it in Active_Flags; an option may be worn when all its
//! Required_Flags are set and no Incompatible_Flag is ("tucked, high pants" mesh needs PANT HEIGHT HIGH ...).
//! Tattoos: `pc_body` has one material per region (back, chest, left_shoulder ...) with Decal_Map_2 + tiling / offset /
//! opacity on the third UV set; see [`bake_tattoos`].
//! Switch: STILWATER_STORE143=0 = the old SR2-item list.

use sr_tables::{Element, TableSet};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, OnceLock};

pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STORE143").map_or(true, |v| v.trim() != "0"))
}

// ---------------------------------------------------------------- tables

#[derive(Clone, Debug, Default)]
pub struct WearOpt {
    /// Display key (CUST_WEAR_UNTUCKED); options of one item can share it (one mesh per pant height).
    pub name: String,
    /// Mesh stem, lower case.
    pub mesh: String,
    /// player_cust.xtbl slot of the mesh ("undershirt", "finger left ring" ...).
    pub slot: String,
    pub active: Vec<String>,
    pub required: Vec<String>,
    pub incompat: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Variant {
    /// Display key (CUST_VARIANT_BLACK).
    pub display: String,
    /// Material name(s) of the mesh.
    pub name: String,
    pub price: i64,
    pub respect: i64,
}

/// `UV_Data` of a tattoo.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TatUv {
    pub tiling: [f32; 2],
    pub offset: [f32; 2],
    pub opacity: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub name: String,
    pub display: String,
    pub category: String,
    pub wears: Vec<WearOpt>,
    pub variants: Vec<Variant>,
    /// Tattoo: body region as in tattoo_cameras.xtbl ("Left Shoulder"), texture stem, placement.
    pub region: String,
    pub tattoo: String,
    pub uv: TatUv,
}

#[derive(Clone, Debug, Default)]
pub struct Store {
    pub name: String,
    pub display: String,
    /// shops_sr_city.xtbl names (lower case).
    pub shops: Vec<String>,
    /// (item, variant indices).
    pub items: Vec<(usize, Vec<usize>)>,
}

#[derive(Clone, Debug, Default)]
pub struct Tab {
    pub display: String,
    pub categories: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Stock {
    pub items: Vec<Item>,
    pub stores: Vec<Store>,
    pub tabs: Vec<Tab>,
    /// Category -> (display key, "cannot wear" string key).
    pub categories: HashMap<String, (String, String)>,
    /// Category -> (slot, flag) taken off while it is browsed (`Obscure_Grid`; flag "" = always).
    pub obscure: HashMap<String, Vec<(String, String)>>,
    by_name: HashMap<String, usize>,
}

fn low(s: &str) -> String {
    s.trim().to_ascii_lowercase()
}

fn stem(mesh: &str) -> String {
    let m = low(mesh);
    m.rsplit_once('.').map_or(m.clone(), |(s, _)| s.to_string())
}

fn txt(e: &Element, p: &str) -> String {
    e.text_at(p).unwrap_or("").trim().to_owned()
}

fn kids<'a>(e: &'a Element, list: &str) -> impl Iterator<Item = &'a Element> + 'a {
    e.child_ci(list).into_iter().flat_map(|c| c.children.iter())
}

fn flags(w: &Element, list: &str) -> Vec<String> {
    kids(w, list).map(|f| txt(f, "Flag")).filter(|f| !f.is_empty()).map(|f| f.to_ascii_uppercase()).collect()
}

/// Tattoo regions in the retail parlor order (TAT_REG_* strings, tattoo_cameras.xtbl names).
pub const REGIONS: [(&str, &str); 8] = [
    ("Back", "TAT_REG_BACK"),
    ("Chest", "TAT_REG_FRONT"),
    ("Left Shoulder", "TAT_REG_L_SHOULDER"),
    ("Right Shoulder", "TAT_REG_R_SHOULDER"),
    ("Left Forearm", "TAT_REG_L_FOREARM"),
    ("Right Forearm", "TAT_REG_R_FOREARM"),
    ("Left Leg", "TAT_REG_L_LEG"),
    ("Right Leg", "TAT_REG_R_LEG"),
];

/// Hair salon tabs (categories of `Shear_Intensity` / `Do it Up`).
const HAIR_CATS: [&str; 5] = ["Hair", "Beard", "Mustache", "Sideburns", "Eyebrows"];

impl Stock {
    pub fn build(tables: &TableSet) -> Option<Self> {
        let mut s = Stock::default();
        // mesh -> slot, mesh -> variants (player_cust.xtbl)
        let mut slot_of: HashMap<String, String> = HashMap::new();
        let mut made: HashSet<(String, String)> = HashSet::new();
        let cust = tables.get("player_cust").ok()?;
        for r in cust.records() {
            let slot = low(&txt(r, "Slot"));
            for c in kids(r, "Components") {
                let m = stem(&txt(c, "Mesh_name/Filename"));
                made.insert((m.clone(), low(&txt(c, "Variant_name"))));
                slot_of.entry(m).or_insert_with(|| slot.clone());
            }
        }
        for r in tables.get("customization_items").ok()?.records() {
            let category = txt(r, "Category");
            let mut it = Item { name: txt(r, "Name"), display: txt(r, "DisplayName"), category: category.clone(), ..Default::default() };
            let tattoo = category.eq_ignore_ascii_case("Tattoo");
            for w in kids(r, "Wear_Options") {
                let mesh = txt(w, "Mesh_Name");
                let is_tex = low(&mesh).contains(".peg");
                if tattoo {
                    if it.tattoo.is_empty() {
                        it.tattoo = stem(&mesh);
                    }
                    continue;
                }
                // a few clothes list leftover tattoo textures as wear options
                if is_tex || txt(w, "disabled").eq_ignore_ascii_case("yes") {
                    continue;
                }
                let m = stem(&mesh);
                it.wears.push(WearOpt {
                    name: txt(w, "Name"),
                    slot: slot_of.get(&m).cloned().unwrap_or_else(|| low(&category)),
                    mesh: m,
                    active: flags(w, "Active_Flags"),
                    required: flags(w, "Required_Flags"),
                    incompat: flags(w, "Incompatible_Flags"),
                });
            }
            let base = r.i64_at("Base_Respect_Bonus").unwrap_or(0);
            for v in kids(r, "Variants") {
                let name = txt(v, "Variant_Name");
                // leftover tattoo variants of the same clothes: no mesh of the item has them
                if !tattoo && !it.wears.iter().any(|w| made.contains(&(w.mesh.clone(), low(&name)))) {
                    continue;
                }
                if it.variants.iter().any(|x| x.name.eq_ignore_ascii_case(&name)) {
                    continue;
                }
                let own = v.i64_at("Respect_Bonus").unwrap_or(0);
                it.variants.push(Variant { display: txt(v, "Name"), name, price: v.f32_at("Price").unwrap_or(0.0).round() as i64, respect: if base != 0 { base } else { own } });
            }
            if tattoo {
                it.region = txt(r, "_Editor/Category").rsplit(':').next().unwrap_or("").to_owned();
                let g = |p: &str, d: f32| r.f32_at(p).unwrap_or(d);
                it.uv = TatUv {
                    tiling: [g("UV_Data/Tiling_U", 1.0), g("UV_Data/Tiling_V", 1.0)],
                    offset: [g("UV_Data/Offset_U", 0.0), g("UV_Data/Offset_V", 0.0)],
                    opacity: g("UV_Data/Opacity", 0.5),
                };
                if !REGIONS.iter().any(|(n, _)| n.eq_ignore_ascii_case(&it.region)) || it.tattoo.is_empty() {
                    continue;
                }
            } else if it.wears.is_empty() {
                continue;
            }
            s.by_name.entry(low(&it.name)).or_insert(s.items.len());
            s.items.push(it);
        }
        for r in tables.get("customization_stores").ok()?.records() {
            let mut st = Store {
                name: txt(r, "Name"),
                display: txt(r, "DisplayName"),
                shops: kids(r, "Shops").map(|x| low(&txt(x, "Shop"))).filter(|x| !x.is_empty()).collect(),
                items: Vec::new(),
            };
            for e in kids(r, "Items") {
                let Some(&i) = s.by_name.get(&low(&txt(e, "Item"))) else { continue };
                let only: Vec<String> = kids(e, "Variants").map(|v| low(&txt(v, "Variant"))).filter(|v| !v.is_empty()).collect();
                let vs: Vec<usize> = (0..s.items[i].variants.len()).filter(|&v| only.is_empty() || only.contains(&low(&s.items[i].variants[v].name))).collect();
                if !vs.is_empty() && !st.items.iter().any(|(x, _)| *x == i) {
                    st.items.push((i, vs));
                }
            }
            s.stores.push(st);
        }
        if let Ok(t) = tables.get("customization_icons") {
            for r in t.records() {
                s.tabs.push(Tab { display: txt(r, "DisplayName"), categories: kids(r, "Categories").map(|c| txt(c, "Category")).collect() });
            }
        }
        if let Ok(t) = tables.get("customization_categories") {
            for r in t.records() {
                s.categories.insert(low(&txt(r, "Name")), (txt(r, "DisplayName"), txt(r, "No_Wear_String")));
                s.obscure.insert(low(&txt(r, "Name")), kids(r, "Obscure_Grid").map(|o| (low(&txt(o, "Slot")), txt(o, "Flag").to_ascii_uppercase())).filter(|o| !o.0.is_empty()).collect());
            }
        }
        Some(s)
    }

    /// The stock of the running game (built once, from the first table set that asks).
    pub fn of(tables: &TableSet) -> Option<Arc<Stock>> {
        static S: OnceLock<Option<Arc<Stock>>> = OnceLock::new();
        S.get_or_init(|| {
            let t = std::time::Instant::now();
            let s = Stock::build(tables).map(|mut s| { crate::sr2clothes188::add_to(&mut s); Arc::new(s) }); // sr2clothes188
            match &s {
                Some(s) => log::info!("app143: {} items, {} stores, {} tabs in {:.2}s", s.items.len(), s.stores.len(), s.tabs.len(), t.elapsed().as_secs_f32()),
                None => log::warn!("app143: customization tables missing"),
            }
            s
        })
        .clone()
    }

    /// sr2clothes188: one more item, found by name like the retail ones.
    pub(crate) fn add188(&mut self, it: Item) -> usize {
        self.by_name.entry(low(&it.name)).or_insert(self.items.len());
        self.items.push(it);
        self.items.len() - 1
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.by_name.get(&low(name)).copied()
    }

    pub fn store_of(&self, shop: &str) -> Option<&Store> {
        let k = low(shop);
        self.stores.iter().find(|s| s.shops.contains(&k))
    }

    /// Tab of a category: the icon that lists it, else the category itself (hair).
    pub fn tab_key(&self, it: &Item) -> String {
        if let Some((k, _)) = crate::sr2clothes188::tab(it) { return k; } // sr2clothes188
        if !it.region.is_empty() {
            return REGIONS.iter().find(|(n, _)| n.eq_ignore_ascii_case(&it.region)).map_or(String::new(), |(_, k)| k.to_string());
        }
        if let Some(t) = self.tabs.iter().find(|t| t.categories.iter().any(|c| c.eq_ignore_ascii_case(&it.category))) {
            return t.display.clone();
        }
        self.categories.get(&low(&it.category)).map_or(it.category.to_ascii_uppercase(), |c| c.0.clone())
    }

    /// Sort key = retail tab order, category order in the tab.
    fn order(&self, it: &Item) -> (usize, usize) {
        if let Some((_, o)) = crate::sr2clothes188::tab(it) { return o; } // sr2clothes188: after the SR1 tabs
        if let Some(r) = REGIONS.iter().position(|(n, _)| n.eq_ignore_ascii_case(&it.region)) {
            return (r, 0);
        }
        for (a, t) in self.tabs.iter().enumerate() {
            if let Some(b) = t.categories.iter().position(|c| c.eq_ignore_ascii_case(&it.category)) {
                return (a, b);
            }
        }
        (100 + HAIR_CATS.iter().position(|c| c.eq_ignore_ascii_case(&it.category)).unwrap_or(9), 0)
    }

    pub fn sorted(&self, mut v: Vec<(usize, Vec<usize>)>) -> Vec<(usize, Vec<usize>)> {
        v.sort_by_key(|(i, _)| self.order(&self.items[*i]));
        v
    }
}

// ---------------------------------------------------------------- what the player owns and wears

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worn {
    pub item: String,
    /// Wear option display key ("" = the first that fits).
    pub wear: String,
    pub variant: String,
}

/// Clothes, jewelry and tattoos of the player (part of `creator::PlayerLook`, saved in its text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wardrobe {
    /// player_cust.xtbl slot -> item.
    pub worn: BTreeMap<String, Worn>,
    /// Region ("Left Shoulder") -> item name.
    pub tattoos: BTreeMap<String, String>,
    /// (item, variant) bought.
    pub owned: BTreeSet<(String, String)>,
    /// Try-on only, never saved: slots not drawn (what covers the browsed category / tattoo region).
    pub hidden: BTreeSet<String>,
}

/// customization_default_items.xtbl (test `defaults_match_the_table`): slot, item, wear option, variant.
const DEFAULTS: [(&str, &str, &str, &str); 5] = [
    ("pants", "baggy jeans", "CUST_WEAR_NORMAL_HIGH", "jeans_darkblue"),
    ("underwear", "boxers", "CUST_WEAR_NORMAL", "gray"),
    ("shoes", "sneakers", "CUST_WEAR_NORMAL", "sneakers_red"),
    ("undershirt", "t-shirts", "CUST_WEAR_TUCKED", "tshirt_black"),
    ("socks", "short socks", "CUST_WEAR_NORMAL", "sm_white"),
];

impl Default for Wardrobe {
    fn default() -> Self {
        let mut w = Self { worn: BTreeMap::new(), tattoos: BTreeMap::new(), owned: BTreeSet::new(), hidden: BTreeSet::new() };
        for (slot, item, wear, variant) in DEFAULTS {
            w.worn.insert(slot.into(), Worn { item: item.into(), wear: wear.into(), variant: variant.into() });
            w.owned.insert((item.into(), variant.into()));
        }
        w
    }
}

fn enc(s: &str) -> String {
    s.replace('%', "%25").replace(';', "%3B").replace('|', "%7C").replace('\n', " ")
}

fn dec(s: &str) -> String {
    s.replace("%7C", "|").replace("%3B", ";").replace("%25", "%")
}

impl Wardrobe {
    /// `key=value` lines for the look text. `wardrobe=1` first: the reader then drops the default outfit.
    pub fn to_text(&self) -> String {
        if *self == Self::default() {
            return String::new();
        }
        let mut o = String::from("wardrobe=1\n");
        for (slot, w) in &self.worn {
            o.push_str(&format!("worn.{}={}|{}|{}\n", enc(slot), enc(&w.item), enc(&w.wear), enc(&w.variant)));
        }
        for (region, item) in &self.tattoos {
            o.push_str(&format!("tattoo.{}={}\n", enc(region), enc(item)));
        }
        for (item, v) in &self.owned {
            o.push_str(&format!("owned={}|{}\n", enc(item), enc(v)));
        }
        o
    }

    /// One line of the look text; false = not ours.
    pub fn read(&mut self, k: &str, v: &str) -> bool {
        if k == "wardrobe" {
            *self = Self { worn: BTreeMap::new(), tattoos: BTreeMap::new(), owned: BTreeSet::new(), hidden: BTreeSet::new() };
            return true;
        }
        let f: Vec<String> = v.split('|').map(dec).collect();
        if let Some(slot) = k.strip_prefix("worn.") {
            if f.len() >= 3 {
                self.worn.insert(dec(slot), Worn { item: f[0].clone(), wear: f[1].clone(), variant: f[2].clone() });
            }
            return true;
        }
        if let Some(region) = k.strip_prefix("tattoo.") {
            self.tattoos.insert(dec(region), f[0].clone());
            return true;
        }
        if k == "owned" {
            if f.len() >= 2 {
                self.owned.insert((f[0].clone(), f[1].clone()));
            }
            return true;
        }
        false
    }

    pub fn owns(&self, item: &str, variant: &str) -> bool {
        self.owned.iter().any(|(i, v)| i.eq_ignore_ascii_case(item) && v.eq_ignore_ascii_case(variant))
    }

    pub fn wears(&self, item: &str, variant: &str) -> bool {
        self.worn.values().any(|w| w.item.eq_ignore_ascii_case(item) && w.variant.eq_ignore_ascii_case(variant))
    }

    /// Total style (respect) of the worn pieces: customization_respect_levels.xtbl input.
    pub fn style(&self, s: &Stock) -> i64 {
        let one = |item: &str, v: &str| s.find(item).map_or(0, |i| s.items[i].variants.iter().find(|x| v.is_empty() || x.name.eq_ignore_ascii_case(v)).map_or(0, |x| x.respect));
        self.worn.values().map(|w| one(&w.item, &w.variant)).sum::<i64>() + self.tattoos.values().map(|t| one(t, "")).sum::<i64>()
    }
}

// ---------------------------------------------------------------- wear options (flags)

/// Order in which the pieces pick their mesh (pants set the height, coats decide what fits under them ...).
const ORDER: [&str; 12] = ["pants", "coat", "overshirt", "undershirt", "headwear", "belts", "necklace high", "necklace medium", "necklace low", "medallion medium", "medallion low", "pennant high"];

fn fits(w: &WearOpt, flags: &HashSet<&str>) -> bool {
    w.required.iter().all(|f| flags.contains(f.as_str())) && !w.incompat.iter().any(|f| flags.contains(f.as_str()))
}

/// One drawn piece.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub slot: String,
    pub item: usize,
    pub wear: usize,
    pub variant: String,
}

#[derive(Clone, Debug, Default)]
pub struct Outfit {
    pub pieces: Vec<Piece>,
    /// Slots whose item cannot be worn with the rest (belt on sweat pants, medallion without a chain).
    pub blocked: Vec<String>,
}

impl Outfit {
    fn flags<'a>(&self, s: &'a Stock, but: &str) -> HashSet<&'a str> {
        self.pieces.iter().filter(|p| p.slot != but).flat_map(|p| s.items[p.item].wears[p.wear].active.iter().map(String::as_str)).collect()
    }

    pub fn hat(&self, s: &Stock) -> bool {
        self.flags(s, "").contains("HAT ACTIVE")
    }
}

/// Mesh of every worn piece. Two passes: the first in dependency order, the second against the full flag set.
pub fn resolve(s: &Stock, w: &Wardrobe) -> Outfit {
    let mut slots: Vec<&String> = w.worn.keys().collect();
    slots.sort_by_key(|k| ORDER.iter().position(|o| o == k).unwrap_or(ORDER.len()));
    let mut o = Outfit::default();
    for pass in 0..3 {
        let before = o.pieces.clone();
        o.blocked.clear();
        for slot in &slots {
            let worn = &w.worn[*slot];
            let Some(i) = s.find(&worn.item).filter(|_| !w.hidden.contains(*slot)) else {
                o.pieces.retain(|p| p.slot != **slot);
                continue;
            };
            let flags = o.flags(s, slot);
            let opts = &s.items[i].wears;
            let same = opts.iter().position(|x| x.slot == **slot && x.name == worn.wear && fits(x, &flags));
            let pick = same.or_else(|| opts.iter().position(|x| x.slot == **slot && fits(x, &flags)));
            o.pieces.retain(|p| p.slot != **slot);
            match pick {
                Some(wear) => o.pieces.push(Piece { slot: (*slot).clone(), item: i, wear, variant: worn.variant.clone() }),
                None => o.blocked.push((*slot).clone()),
            }
        }
        if pass > 0 && o.pieces == before {
            break;
        }
    }
    o
}

/// Hair mesh of a style under the worn hat: None = keep the normal cut.
pub fn hat_hair(s: &Stock, o: &Outfit, style: &str) -> Option<String> {
    let it = &s.items[s.find(style)?];
    let flags = o.flags(s, "");
    it.wears.iter().find(|w| fits(w, &flags)).map(|w| w.mesh.clone())
}

/// Wear options of an item that can be worn with the rest of the outfit: (display key, slot), one per name and slot.
pub fn wear_choices(s: &Stock, w: &Wardrobe, item: usize) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for x in &s.items[item].wears {
        let key = (x.name.clone(), x.slot.clone());
        if out.contains(&key) {
            continue;
        }
        let mut t = w.clone();
        t.worn.insert(x.slot.clone(), Worn { item: s.items[item].name.clone(), wear: x.name.clone(), variant: String::new() });
        let o = resolve(s, &t);
        if o.pieces.iter().any(|p| p.slot == x.slot && s.items[p.item].wears[p.wear].name == x.name) {
            out.push(key);
        }
    }
    out
}

/// Put an item on (replaces what is in its slot). None = it does not fit the rest (nothing changed).
pub fn put_on(s: &Stock, w: &Wardrobe, item: usize, variant: usize, choice: usize) -> Option<Wardrobe> {
    let c = wear_choices(s, w, item);
    let (wear, slot) = c.get(choice.min(c.len().saturating_sub(1)))?.clone();
    let it = &s.items[item];
    let mut t = w.clone();
    crate::sr2clothes188::clash(&mut t, &slot); // sr2clothes188: suit <-> shirt / pants
    t.worn.insert(slot, Worn { item: it.name.clone(), wear, variant: it.variants.get(variant)?.name.clone() });
    Some(t)
}

// ---------------------------------------------------------------- tattoos

fn bilinear(px: &[u8], w: usize, h: usize, u: f32, v: f32, wrap: bool) -> [f32; 3] {
    let (x, y) = (u * w as f32 - 0.5, v * h as f32 - 0.5);
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let at = |x: f32, n: usize| if wrap { (x as i64).rem_euclid(n as i64) as usize } else { (x.max(0.0) as usize).min(n - 1) };
    let get = |x: f32, y: f32| {
        let i = (at(y, h) * w + at(x, w)) * 4;
        [px[i] as f32, px[i + 1] as f32, px[i + 2] as f32]
    };
    let (a, b, c, d) = (get(x0, y0), get(x0 + 1.0, y0), get(x0, y0 + 1.0), get(x0 + 1.0, y0 + 1.0));
    std::array::from_fn(|k| (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy)
}

/// Retail decal coordinates on the region UV (third UV set, V = 0 at the top). The V column of the table is in the
/// negative-V convention of the exporter: v' = (v - 1) * TilingV + OffsetV, shown at v' in -1..0. Evidence: only this
/// sense puts the leg tattoos on the calf and wings / eagles on the shoulder blades and the upper chest.
pub fn decal_uv(t: &TatUv, u: f32, v: f32) -> [f32; 2] {
    [u * t.tiling[0] + t.offset[0], (v - 1.0) * t.tiling[1] + t.offset[1] + 1.0]
}

pub struct Baked {
    pub name: String,
    pub size: u32,
    pub rgba: Vec<u8>,
}

/// Texture source: (width, height, rgba).
type Tex<'a> = (usize, usize, &'a [u8]);

/// Size of a baked region texture.
const BAKE: usize = 1024;

/// Tattoo every region of `pc_body` that has one: the region's triangles get their own vertices on the region UV and
/// their own diffuse (skin x ink) and skin maps. Left / right limbs and the halves of the torso share the skin texture,
/// so ink can not be painted into it. The ink textures are opaque ink on white (retail "none" = misc-white), blended as
/// skin * lerp(1, ink, opacity); opacity is .5 for every tattoo in the table, the multiply is GUESSED.
/// `tex` looks up a loaded texture, `ink` the tattoo texture by stem.
pub fn bake_tattoos<'t>(s: &Stock, w: &Wardrobe, part: &mut sr_character::Part, tex: &dyn Fn(&str) -> Option<Tex<'t>>, ink: &dyn Fn(&str) -> Option<(usize, usize, Vec<u8>)>) -> Vec<Baked> {
    let mut out = Vec::new();
    for (region, item) in &w.tattoos {
        let Some(it) = s.find(item).map(|i| &s.items[i]) else { continue };
        let id = sr_hash::volition_crc(region.replace(' ', "_").as_bytes());
        let mats: Vec<usize> = (0..part.materials.len()).filter(|&m| part.materials[m].id == id).collect();
        let tris: Vec<(usize, usize)> = part.draws.iter().enumerate().filter(|(_, d)| mats.contains(&d.material)).map(|(i, d)| (i, d.material)).collect();
        let (Some(&(_, mat)), Some((iw, ih, ipx))) = (tris.first(), ink(&it.tattoo)) else { continue };
        if part.decal_uv.len() != part.vertices.len() {
            log::warn!("app143: body without tattoo UVs");
            return out;
        }
        // region vertices -> copies on the region UV
        let mut map: HashMap<u32, u32> = HashMap::new();
        let mut list: Vec<u32> = Vec::new();
        for (d, _) in &tris {
            let d = part.draws[*d];
            for i in d.first..d.first + d.count {
                let old = part.indices[i as usize];
                let new = *map.entry(old).or_insert_with(|| {
                    part.vertices.push(part.vertices[old as usize]);
                    part.decal_uv.push(part.decal_uv[old as usize]);
                    part.vertices.len() as u32 - 1
                });
                part.indices[i as usize] = new;
                list.push(new);
            }
        }
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for &v in &list {
            for k in 0..2 {
                lo[k] = lo[k].min(part.decal_uv[v as usize][k]);
                hi[k] = hi[k].max(part.decal_uv[v as usize][k]);
            }
        }
        for k in 0..2 {
            let m = ((hi[k] - lo[k]) * 0.01).max(0.002);
            lo[k] -= m;
            hi[k] += m;
        }
        let mut maps: Vec<(String, Tex<'t>)> = Vec::new();
        let m = part.materials[mat].clone();
        for n in [&m.diffuse, &m.spec, &m.subsurf].into_iter().flatten() {
            if let Some(t) = tex(n) {
                maps.push((n.clone(), t));
            }
        }
        // texel -> (skin uv, region uv) over the region's triangles
        let mut cover: Vec<[f32; 4]> = vec![[f32::NAN; 4]; BAKE * BAKE];
        let to = |v: u32| {
            let d = part.decal_uv[v as usize];
            [(d[0] - lo[0]) / (hi[0] - lo[0]) * BAKE as f32, (d[1] - lo[1]) / (hi[1] - lo[1]) * BAKE as f32]
        };
        for t in list.chunks_exact(3) {
            let p = [to(t[0]), to(t[1]), to(t[2])];
            let area = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]);
            if area.abs() < 1e-6 {
                continue;
            }
            let bx = |k: usize, f: fn(f32, f32) -> f32| f(f(p[0][k], p[1][k]), p[2][k]);
            let (x0, x1) = ((bx(0, f32::min) - 1.0).max(0.0) as usize, (bx(0, f32::max) + 1.0).min(BAKE as f32 - 1.0) as usize);
            let (y0, y1) = ((bx(1, f32::min) - 1.0).max(0.0) as usize, (bx(1, f32::max) + 1.0).min(BAKE as f32 - 1.0) as usize);
            let (a, b, c) = (part.vertices[t[0] as usize].uv, part.vertices[t[1] as usize].uv, part.vertices[t[2] as usize].uv);
            let (da, db, dc) = (part.decal_uv[t[0] as usize], part.decal_uv[t[1] as usize], part.decal_uv[t[2] as usize]);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let wb = ((px - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (py - p[0][1])) / area;
                    let wc = ((p[1][0] - p[0][0]) * (py - p[0][1]) - (px - p[0][0]) * (p[1][1] - p[0][1])) / area;
                    let wa = 1.0 - wb - wc;
                    let e = 0.02; // slightly past the edge: no holes between neighbours
                    if wa < -e || wb < -e || wc < -e {
                        continue;
                    }
                    let cell = &mut cover[y * BAKE + x];
                    if cell[0].is_nan() || (wa >= 0.0 && wb >= 0.0 && wc >= 0.0) {
                        *cell = [a[0] * wa + b[0] * wb + c[0] * wc, a[1] * wa + b[1] * wb + c[1] * wc, da[0] * wa + db[0] * wb + dc[0] * wc, da[1] * wa + db[1] * wb + dc[1] * wc];
                    }
                }
            }
        }
        // grow the border so filtering and mips do not pull in empty texels
        let mut frontier: Vec<usize> = (0..cover.len()).filter(|&i| !cover[i][0].is_nan()).collect();
        for _ in 0..24 {
            let mut next = Vec::new();
            for &i in &frontier {
                let (x, y) = (i % BAKE, i / BAKE);
                let src = cover[i];
                let mut put = |j: usize| {
                    if cover[j][0].is_nan() {
                        cover[j] = src;
                        next.push(j);
                    }
                };
                if x > 0 { put(i - 1) }
                if x + 1 < BAKE { put(i + 1) }
                if y > 0 { put(i - BAKE) }
                if y + 1 < BAKE { put(i + BAKE) }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        let key = format!("{}~{}~{}", region.replace(' ', "_").to_ascii_lowercase(), it.tattoo, list.len());
        for (n, (tw, th, px)) in maps {
            let diffuse = m.diffuse.as_deref() == Some(n.as_str());
            let mut rgba = vec![128u8; BAKE * BAKE * 4];
            for (c, o) in cover.iter().zip(rgba.chunks_exact_mut(4)) {
                o[3] = 255;
                if c[0].is_nan() {
                    continue;
                }
                let mut col = bilinear(px, tw, th, c[0] - c[0].floor(), c[1] - c[1].floor(), true);
                let uv = decal_uv(&it.uv, c[2], c[3]);
                if uv.iter().all(|x| (0.0..=1.0).contains(x)) {
                    let i = bilinear(&ipx, iw, ih, uv[0], uv[1], false);
                    if diffuse {
                        for k in 0..3 {
                            col[k] *= 1.0 - it.uv.opacity + it.uv.opacity * i[k] / 255.0;
                        }
                    }
                }
                for k in 0..3 {
                    o[k] = col[k].round().clamp(0.0, 255.0) as u8;
                }
            }
            let base = n.rsplit_once('.').map_or(n.as_str(), |x| x.0);
            let name = format!("{base}~{key}.tga");
            for &mi in &mats {
                let pm = &mut part.materials[mi];
                for slot in [&mut pm.diffuse, &mut pm.spec, &mut pm.subsurf] {
                    if slot.as_deref() == Some(n.as_str()) {
                        *slot = Some(name.clone());
                    }
                }
            }
            out.push(Baked { name, size: BAKE as u32, rgba });
        }
        for &v in map.values() {
            let d = part.decal_uv[v as usize];
            part.vertices[v as usize].uv = [(d[0] - lo[0]) / (hi[0] - lo[0]), (d[1] - lo[1]) / (hi[1] - lo[1])];
        }
    }
    out
}

#[cfg(test)]
#[path = "store_app143_tests.rs"]
mod tests;
