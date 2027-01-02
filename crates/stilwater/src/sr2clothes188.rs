// SPDX-License-Identifier: Apache-2.0
//! sr2clothes188: the SR2 clothing items for the player of the SR1 game, in the SR1 clothing stores and the crib wardrobe.
//!
//! * Stock: every wearable item of the user's own SR2 install (customization_items.xtbl) is appended to the SR1
//!   appearance stock (store_app143::Stock) as an item named `sr2:<retail name>`, sold in every SR1 clothing store in
//!   its own "SR2 ..." tabs. Styles = retail variants in the retail default colours plus the primary colour swapped for
//!   a dozen colours of the retail items_color_pool. Price = Base_Price + variant Price (retail; pieces the
//!   table gives no price get the middle price of their slot, GUESSED). Respect: every SR2
//!   item has 0 in the retail table, so it is price / 10 clamped to 5..60 (GUESSED, the SR1 range).
//! * Saved like SR1 clothes: `worn.<slot>=sr2:<item>|<wear>|<variant>|<colours>|`. Without SR2 the lines stay in the
//!   save and the default SR1 piece of the slot is drawn instead ([`absent`]).
//! * Female player (fem157 = the SR2 body): the items go straight into her Sr2Look ([`female_entry`], [`pick_meshes`]).
//! * Male player (SR1 `pc_body`): [`dress_male`]. The SR2 meshes are moved from the SR2 bind pose to the SR1 bind pose
//!   bone by bone, then shifted by the distance between the SR2 body surface and the SR1 body surface next to them, and
//!   weighted to the SR1 bones, so they are ordinary SR1 skinned parts (game, cutscenes, store previews).
//!   What an item hides: retail Obscured_VIDs switch off batches of the SR2 body; the SR1 triangles lying on those
//!   batches are dropped. Skin and inner layers that still stick out are pushed under the cloth.
//!   The method is GUESSED (the two games share no data for this).
//!
//! Switch: STILWATER_SR2CLOTHES188=0 = no SR2 items (old behaviour).

use crate::creator::PlayerLook;
use crate::sr2_peds::{CpuDraw, CpuPart};
use crate::sr2_wear::{self as wear, CustItem, WearMesh, Worn};
use crate::store_app143::{self as app, Item, Stock, Variant, Wardrobe, WearOpt};
use glam::{Mat3, Mat4, Quat, Vec3};
use sr_formats::sr2_tables::Sr2Install;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

pub(crate) const TAG: &str = "sr2:";
/// Display keys that carry their text (SR2 strings are not in the SR1 string table).
const TEXT: &str = "sr2=";

fn switch() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2CLOTHES188").map_or(true, |v| v.trim() != "0"))
}

pub(crate) fn on() -> bool {
    switch() && wear::enabled()
}

pub(crate) fn is_sr2(item: &str) -> bool {
    item.get(..TAG.len()).is_some_and(|t| t.eq_ignore_ascii_case(TAG))
}

/// shops.rs `txt`: text of our own display keys.
pub(crate) fn text(key: &str) -> Option<String> {
    key.strip_prefix(TEXT).map(str::to_owned)
}

// ---------------------------------------------------------------- slots

struct Kind {
    sr2: &'static str,
    /// SR1 body slot ("suit", "gloves" ... do not exist in SR1 and keep their name).
    slot: &'static str,
    /// SR1 customization category: store camera + what is taken off while browsing.
    category: &'static str,
    tab: &'static str,
    /// Inner to outer.
    layer: u8,
    /// Retail has story props in this slot: only what a retail SR2 store sells.
    sold_only: bool,
}

const fn k(sr2: &'static str, slot: &'static str, category: &'static str, tab: &'static str, layer: u8, sold_only: bool) -> Kind {
    Kind { sr2, slot, category, tab, layer, sold_only }
}

/// Store order.
const KINDS: [Kind; 16] = [
    k("headwear", "headwear", "Hat", "SR2 HEAD", 9, false),
    k("eyewear", "eyewear", "Eyewear", "SR2 HEAD", 8, false),
    k("undershirt", "undershirt", "Undershirt", "SR2 SHIRTS", 2, false),
    k("overshirt", "overshirt", "Overshirt", "SR2 SHIRTS", 4, false),
    k("coat", "coat", "Coat", "SR2 COATS", 5, false),
    k("suit", "suit", "Undershirt", "SR2 COATS", 2, false),
    k("bottoms", "pants", "Pants", "SR2 PANTS", 1, false),
    k("belt", "belts", "Belt", "SR2 PANTS", 3, false),
    k("shoes", "shoes", "Shoes", "SR2 SHOES", 1, false),
    k("socks", "socks", "Socks", "SR2 SHOES", 0, false),
    k("underwear", "underwear", "Underwear", "SR2 OTHER", 0, false),
    k("bra", "bra", "Underwear", "SR2 OTHER", 0, false),
    k("gloves", "gloves", "Left Wrist", "SR2 OTHER", 3, false),
    k("loose belt", "loose belt", "Belt", "SR2 OTHER", 6, true),
    k("back pants pocket", "back pants pocket", "Belt", "SR2 OTHER", 6, true),
    k("pants chain", "pants chain", "Belt", "SR2 OTHER", 6, true),
];

fn kind_of(sr2_slot: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.sr2.eq_ignore_ascii_case(sr2_slot.trim()))
}

fn layer_of(slot: &str) -> Option<u8> {
    KINDS.iter().find(|k| k.slot == slot).map(|k| k.layer)
}

// ---------------------------------------------------------------- retail data

struct Entry {
    it: CustItem,
    kind: &'static Kind,
    /// 'm', 'w' or 'u'.
    gender: char,
    /// Price without the variant.
    price: i32,
    label: String,
}

struct Data {
    items: Vec<Entry>,
    by: HashMap<String, usize>,
    /// Retail wear key -> text.
    wears: HashMap<String, String>,
    /// (label, items_color_pool name) of the colour styles.
    colours: Vec<(&'static str, String)>,
}

/// Development leftovers in the retail table: nothing to wear.
fn leftover(it: &CustItem) -> bool {
    let n = it.name.to_ascii_lowercase();
    let word = |w: &str| n.split(|c: char| !c.is_ascii_alphanumeric()).any(|x| x == w);
    word("test") || word("testing") || word("npc") || n.contains("placeholder") || n.contains("with morphs") || n.starts_with("no ")
        || it.wears.iter().any(|w| w.mesh.contains("privacy"))
}

fn gender(it: &CustItem) -> char {
    match crate::sr2_creator::gender_of(it) {
        g @ ('m' | 'w') => g,
        _ if it.name.to_ascii_lowercase().starts_with("mens ") => 'm',
        _ if it.name.to_ascii_lowercase().starts_with("womens ") => 'w',
        _ => 'u',
    }
}

/// Plain colours offered for the primary colour channel: the nearest entry of the retail pool is used (GUESSED choice).
const COLOURS: [(&str, [f32; 3]); 12] = [
    ("Black", [0.03, 0.03, 0.03]), ("White", [1.0, 1.0, 1.0]), ("Gray", [0.5, 0.5, 0.5]), ("Red", [0.8, 0.05, 0.05]),
    ("Orange", [1.0, 0.5, 0.0]), ("Yellow", [1.0, 0.9, 0.1]), ("Green", [0.1, 0.55, 0.15]), ("Blue", [0.1, 0.2, 0.8]),
    ("Purple", [0.45, 0.1, 0.6]), ("Pink", [1.0, 0.4, 0.7]), ("Brown", [0.4, 0.22, 0.1]), ("Tan", [0.76, 0.66, 0.48]),
];

fn data() -> Option<&'static Data> {
    static D: OnceLock<Option<Data>> = OnceLock::new();
    D.get_or_init(|| {
        if !on() { return None; }
        let t0 = std::time::Instant::now();
        let inst = Sr2Install::find_default()?;
        let strings = wear::load_strings(&inst);
        let has = |m: &str| ["cmesh_pc", "g_cmesh_pc"].iter().all(|e| inst.vpps.iter().any(|v| v.find(&format!("{m}.{e}")).is_some()));
        let sold: HashSet<String> = inst.read("customization_stores.xtbl").map(|x| String::from_utf8_lossy(&x).to_string()).unwrap_or_default()
            .split("<Item>").skip(1).filter_map(|r| r.split("</Item>").next()).map(|x| x.trim().to_ascii_lowercase()).collect();
        let mut d = Data { items: Vec::new(), by: HashMap::new(), wears: HashMap::new(), colours: Vec::new() };
        let (mut skipped, mut no_mesh) = (0, 0);
        let mut seen: HashSet<String> = HashSet::new();
        for mut it in wear::load_items(&inst) {
            let Some(kind) = kind_of(&it.slot) else { continue };
            if it.name.trim().is_empty() || leftover(&it) || (kind.sold_only && !sold.contains(&it.name.to_ascii_lowercase())) { skipped += 1; continue; }
            it.wears.retain(|w| has(&w.mesh));
            if it.wears.is_empty() || it.variants.is_empty() { no_mesh += 1; continue; }
            // the same piece listed twice under two names
            let sig = it.wears.iter().map(|w| w.mesh.clone()).collect::<Vec<_>>().join(",");
            if !seen.insert(format!("{}|{sig}", kind.sr2)) { skipped += 1; continue; }
            for w in &it.wears {
                if let Some(t) = wear::display_text(&strings, &w.wear) { d.wears.entry(w.wear.clone()).or_insert(t); }
            }
            for v in &mut it.variants {
                v.display = wear::display_text(&strings, &v.display).unwrap_or_else(|| v.name.clone());
            }
            let label = wear::display_text(&strings, &it.display).unwrap_or_else(|| it.name.clone());
            d.items.push(Entry { gender: gender(&it), price: it.base_price, label, kind, it });
        }
        // story pieces cost nothing in the table (no SR2 store sells them): the middle price of their slot (GUESSED)
        for k in &KINDS {
            let mut p: Vec<i32> = d.items.iter().filter(|e| e.kind.sr2 == k.sr2 && e.price > 0).map(|e| e.price).collect();
            p.sort_unstable();
            let mid = p.get(p.len() / 2).copied().unwrap_or(50);
            for e in d.items.iter_mut().filter(|e| e.kind.sr2 == k.sr2 && e.price <= 0) { e.price = mid; }
        }
        let pos = |k: &Kind| KINDS.iter().position(|x| x.sr2 == k.sr2).unwrap_or(99);
        d.items.sort_by_cached_key(|e| (pos(e.kind), e.label.to_ascii_lowercase(), e.it.name.to_ascii_lowercase()));
        d.by = d.items.iter().enumerate().map(|(i, e)| (e.it.name.to_ascii_lowercase(), i)).collect();
        if let Ok(x) = inst.xtbl("items_color_pool") {
            let pool: Vec<(String, [f32; 3])> = x.records().iter().filter_map(|r| Some((r.get("Name")?.trim().to_string(), [r.f32("Color/R")? / 255.0, r.f32("Color/G")? / 255.0, r.f32("Color/B")? / 255.0]))).collect();
            for (label, c) in COLOURS {
                let dist = |p: &[f32; 3]| (0..3).map(|i| (p[i] - c[i]).powi(2)).sum::<f32>();
                if let Some(p) = pool.iter().min_by(|a, b| dist(&a.1).total_cmp(&dist(&b.1))) && !d.colours.iter().any(|x| x.1 == p.0) { d.colours.push((label, p.0.clone())); }
            }
        }
        let n = |g: char| d.items.iter().filter(|e| e.gender == g).count();
        log::info!("sr2clothes188: {} SR2 items (unisex {}, male {}, female {}), {} colours, skipped {skipped}, without mesh {no_mesh}, {:.0} ms", d.items.len(), n('u'), n('m'), n('w'), d.colours.len(), t0.elapsed().as_secs_f32() * 1000.0);
        (!d.items.is_empty()).then_some(d)
    })
    .as_ref()
}

fn entry(item: &str) -> Option<&'static Entry> {
    let d = data()?;
    d.by.get(&item.get(TAG.len()..).filter(|_| is_sr2(item))?.to_ascii_lowercase()).map(|&i| &d.items[i])
}

// ---------------------------------------------------------------- SR1 stock

fn upper(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// SR1 flags of an SR2 wear option (hats flatten the SR1 hair, a closed coat hides what SR1 hides under one).
fn sr1_flags(k: &Kind, w: &WearMesh) -> Vec<String> {
    let has = |f: &str| w.active.iter().any(|x| x == f);
    let mut v = Vec::new();
    if has("use hat hair") || k.sr2 == "headwear" { v.extend(upper(&["HAT ACTIVE"])); }
    if has("hood up") { v.extend(upper(&["HOOD UP"])); }
    if k.sr2 == "coat" {
        v.extend(upper(&["COAT ACTIVE"]));
        if has("coat closed") { v.extend(upper(&["COAT CLOSED"])); }
    }
    v
}

fn stock_item(d: &Data, e: &Entry) -> Item {
    let mut wears: Vec<WearOpt> = Vec::new();
    for w in &e.it.wears {
        if wears.iter().any(|x| x.name == w.wear) { continue; }
        wears.push(WearOpt { name: w.wear.clone(), mesh: String::new(), slot: e.kind.slot.into(), active: sr1_flags(e.kind, w), required: Vec::new(), incompat: Vec::new() });
    }
    let mut variants = Vec::new();
    let several = e.it.variants.len() > 1;
    for v in &e.it.variants {
        let price = (e.price + v.price).max(0) as i64;
        let respect = (price / 10).clamp(5, 60);
        let mut push = |label: String, cols: &[String]| variants.push(Variant { display: format!("{TEXT}{label}"), name: format!("{}|{}|", v.name, cols.join(";")), price, respect });
        let base = &e.it.default_colors;
        push(v.display.clone(), base);
        for (label, c) in d.colours.iter().filter(|c| base.first().is_some_and(|b| !b.eq_ignore_ascii_case(&c.1))) {
            let mut cols = base.clone();
            cols[0] = c.clone();
            push(if several { format!("{} - {label}", v.display) } else { label.to_string() }, &cols);
        }
    }
    Item { name: format!("{TAG}{}", e.it.name), display: format!("{TEXT}{}", e.label), category: e.kind.category.into(), wears, variants, ..Default::default() }
}

/// Stock::of: append the SR2 items and sell them in every SR1 clothing store.
pub(crate) fn add_to(s: &mut Stock) {
    let Some(d) = data() else { return };
    let clothes = |s: &Stock, i: usize| ["pants", "coat", "undershirt", "overshirt", "shoes", "special t-shirts"].contains(&s.items[i].category.to_ascii_lowercase().as_str());
    let shops: Vec<usize> = (0..s.stores.len()).filter(|&k| s.stores[k].items.iter().any(|(i, _)| clothes(s, *i))).collect();
    for e in &d.items {
        let it = stock_item(d, e);
        let n = it.variants.len();
        let i = s.add188(it);
        for &k in &shops { s.stores[k].items.push((i, (0..n).collect())); }
    }
    log::info!("sr2clothes188: {} items in {} SR1 clothing stores", d.items.len(), shops.len());
}

/// Store tab of an item: (tab key, sort key). None = an SR1 item.
pub(crate) fn tab(it: &Item) -> Option<(String, (usize, usize))> {
    if !is_sr2(&it.name) { return None; }
    let e = entry(&it.name)?;
    let k = KINDS.iter().position(|k| k.sr2 == e.kind.sr2)?;
    let t = KINDS.iter().position(|k| k.tab == e.kind.tab)?;
    Some((format!("{TEXT}{}", e.kind.tab), (200 + t, k)))
}

/// The item is made for the body the player has now.
pub(crate) fn suits(it: &Item, look: &PlayerLook) -> bool {
    if !is_sr2(&it.name) { return true; }
    let fem = crate::fem157::is_female(look);
    entry(&it.name).is_some_and(|e| match e.gender { 'm' => !fem, 'w' => fem, _ => true })
}

/// put_on: a suit replaces shirt and pants, and the other way round (retail rule of the SR2 stores, sr2_wear::wear).
pub(crate) fn clash(w: &mut Wardrobe, slot: &str) {
    let body = ["undershirt", "overshirt", "pants"];
    if slot == "suit" { w.worn.retain(|k, _| !body.contains(&k.as_str())); }
    if body.contains(&slot) { w.worn.remove("suit"); }
}

/// Slots taken off while an item is looked at, on top of the SR1 table (which does not know the SR2-only slots).
pub(crate) fn hide_more(it: &Item, set: &mut std::collections::BTreeSet<String>) {
    let mut add = |v: &[&str]| set.extend(v.iter().map(|s| s.to_string()));
    if it.category.eq_ignore_ascii_case("Underwear") || !it.region.is_empty() { add(&["suit"]); }
    let Some(e) = entry(&it.name) else { return };
    match e.kind.sr2 {
        "bra" => add(&["suit", "coat", "overshirt", "undershirt"]),
        "underwear" => add(&["pants", "belts", "loose belt", "pants chain", "back pants pocket", "overshirt", "undershirt", "coat"]),
        "suit" => add(&["coat"]),
        "socks" => add(&["shoes", "pants", "suit"]),
        _ => {}
    }
}

/// The wardrobe to draw when SR2 items cannot be drawn (install gone or switch off): the SR1 default piece of the slot.
/// None = nothing to replace. The saved wardrobe is not touched.
pub(crate) fn absent(s: &Stock, w: &Wardrobe) -> Option<Wardrobe> {
    let gone: Vec<String> = w.worn.iter().filter(|(_, x)| is_sr2(&x.item) && s.find(&x.item).is_none()).map(|(k, _)| k.clone()).collect();
    if gone.is_empty() { return None; }
    let def = Wardrobe::default();
    let mut t = w.clone();
    for slot in gone {
        t.worn.remove(&slot);
        for d in if slot == "suit" { vec!["pants", "undershirt"] } else { vec![slot.as_str()] } {
            if let Some(x) = def.worn.get(d) { t.worn.insert(d.into(), x.clone()); }
        }
    }
    Some(t)
}

// ---------------------------------------------------------------- which mesh

fn active_flags(outfit: &[Worn], items: &[CustItem], except: usize) -> HashSet<String> {
    let mut f = HashSet::new();
    for (i, w) in outfit.iter().enumerate().filter(|(i, _)| *i != except) {
        let _ = i;
        let Some(it) = items.iter().find(|x| x.name.eq_ignore_ascii_case(&w.item)) else { continue };
        let m = if w.mesh.is_empty() { wear::pick_wear(it) } else { it.wears.iter().find(|m| m.mesh == w.mesh) };
        if let Some(m) = m { f.extend(m.active.iter().cloned()); }
    }
    f
}

/// Retail flag rule inside the chosen wear option; the option gives way when none of its meshes fits the outfit.
fn pick<'a>(it: &'a CustItem, wear: &str, flags: &HashSet<String>) -> Option<&'a WearMesh> {
    let ok = |m: &&WearMesh| m.required.iter().all(|f| flags.contains(f)) && !m.incompat.iter().any(|f| flags.contains(f));
    it.wears.iter().filter(|m| m.wear.eq_ignore_ascii_case(wear)).find(ok)
        .or_else(|| it.wears.iter().find(ok))
        .or_else(|| it.wears.iter().find(|m| m.wear.eq_ignore_ascii_case(wear)))
        .or_else(|| it.wears.first())
}

/// Set the mesh of every worn piece that names its wear option (`VARIANT|COLOURS|WEAR` in `clothes`).
pub(crate) fn pick_meshes(outfit: &mut [Worn], items: &[CustItem], clothes: &[(String, String)], extra: &[&str]) {
    let wear_of = |item: &str| clothes.iter().find(|(i, _)| i.eq_ignore_ascii_case(item)).map(|(_, v)| crate::sr2_store89::split_var(v).2).filter(|w| !w.is_empty());
    for _ in 0..3 {
        for i in 0..outfit.len() {
            let Some(w) = wear_of(&outfit[i].item) else { continue };
            let Some(it) = items.iter().find(|x| x.name.eq_ignore_ascii_case(&outfit[i].item)) else { continue };
            let mut flags = active_flags(outfit, items, i);
            flags.extend(extra.iter().map(|s| s.to_string()));
            if let Some(m) = pick(it, &w, &flags) { outfit[i].mesh = m.mesh.clone(); }
        }
    }
}

/// Some shoes carry a leg VID on their only batch, which long pants switch off: bare feet. Shoes that would vanish
/// as a whole are drawn whole instead (not in the retail table, GUESSED that nobody wants to walk barefoot).
pub(crate) fn lost_shoes(sr2_slot: &str, parts: usize) -> bool {
    sr2_slot == "shoes" && parts == 0
}

/// wear158 `sr1_entries`: an SR2 piece of the wardrobe for the female player's Sr2Look. None = an SR1 piece.
pub(crate) fn female_entry(worn: &app::Worn) -> Option<(String, String)> {
    if !is_sr2(&worn.item) { return None; }
    Some((worn.item[TAG.len()..].to_string(), format!("{}{}", with_bars(&worn.variant), worn.wear)))
}

/// `VARIANT|COLOURS|` also for a damaged save line.
fn with_bars(v: &str) -> String {
    let mut f = v.splitn(3, '|');
    format!("{}|{}|", f.next().unwrap_or(""), f.next().unwrap_or(""))
}

// ---------------------------------------------------------------- geometry helpers

type Cell = [i32; 3];

fn cell(p: Vec3, s: f32) -> Cell {
    [(p.x / s).floor() as i32, (p.y / s).floor() as i32, (p.z / s).floor() as i32]
}

/// Points in a grid, k nearest.
struct Points {
    p: Vec<Vec3>,
    g: HashMap<Cell, Vec<u32>>,
}

const PC: f32 = 0.04;

impl Points {
    fn new(p: Vec<Vec3>) -> Self {
        let mut g: HashMap<Cell, Vec<u32>> = HashMap::new();
        for (i, v) in p.iter().enumerate() { g.entry(cell(*v, PC)).or_default().push(i as u32); }
        Self { p, g }
    }

    /// (squared distance, index), nearest first.
    fn near(&self, q: Vec3, k: usize) -> Vec<(f32, usize)> {
        let c = cell(q, PC);
        let mut out: Vec<(f32, usize)> = Vec::new();
        for r in 0..=6i32 {
            for x in -r..=r {
                for y in -r..=r {
                    for z in -r..=r {
                        if x.abs().max(y.abs()).max(z.abs()) != r { continue; }
                        if let Some(l) = self.g.get(&[c[0] + x, c[1] + y, c[2] + z]) { out.extend(l.iter().map(|&i| (self.p[i as usize].distance_squared(q), i as usize))); }
                    }
                }
            }
            if out.len() >= k {
                out.sort_by(|a, b| a.0.total_cmp(&b.0));
                if out[k - 1].0.sqrt() <= r as f32 * PC { out.truncate(k); return out; }
            }
        }
        if out.len() < k { out = self.p.iter().enumerate().map(|(i, v)| (v.distance_squared(q), i)).collect(); }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.truncate(k);
        out
    }
}

/// Triangles in a grid, ray queries.
struct Tris {
    t: Vec<[Vec3; 3]>,
    g: HashMap<Cell, Vec<u32>>,
}

const TC: f32 = 0.05;

impl Tris {
    fn new(t: Vec<[Vec3; 3]>) -> Self {
        let mut g: HashMap<Cell, Vec<u32>> = HashMap::new();
        for (i, v) in t.iter().enumerate() {
            let (lo, hi) = (cell(v[0].min(v[1]).min(v[2]), TC), cell(v[0].max(v[1]).max(v[2]), TC));
            for x in lo[0]..=hi[0] { for y in lo[1]..=hi[1] { for z in lo[2]..=hi[2] { g.entry([x, y, z]).or_default().push(i as u32); } } }
        }
        Self { t, g }
    }

    /// Distances along `d` of every surface crossed between `a` and `b` metres from `o`.
    fn hits(&self, o: Vec3, d: Vec3, a: f32, b: f32) -> Vec<(f32, usize)> {
        let mut cells: Vec<Cell> = Vec::new();
        let n = ((b - a) / (TC * 0.25)).ceil().max(1.0) as i32;
        for i in 0..=n {
            let c = cell(o + d * (a + (b - a) * i as f32 / n as f32), TC);
            if !cells.contains(&c) { cells.push(c); }
        }
        let mut out: Vec<(f32, usize)> = Vec::new();
        for i in cells.iter().filter_map(|c| self.g.get(c)).flatten() {
            if out.iter().any(|x| x.1 == *i as usize) { continue; }
            if let Some(t) = wear::ray_tri137(o, d, &self.t[*i as usize]).filter(|t| (a..=b).contains(t)) { out.push((t, *i as usize)); }
        }
        out
    }
}

fn tri_normal(t: &[Vec3; 3]) -> Vec3 {
    (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero()
}

// ---------------------------------------------------------------- SR2 bind pose -> SR1 bind pose

struct Refit {
    /// Per SR2 bone: SR2 mesh space -> SR1 mesh space.
    m: Vec<Mat4>,
    /// Per SR2 bone: SR1 bone that carries it.
    to1: Vec<u8>,
}

fn frame_of(a: Vec3, b: Vec3) -> Mat3 {
    let x = a.normalize_or_zero();
    let z = x.cross(b).normalize_or_zero();
    Mat3::from_cols(x, z.cross(x), z)
}

/// Rotation `a2` -> `a1` and stretch along the bone so that its end lands on the end of the SR1 bone.
fn limb(a2: Vec3, a1: Vec3) -> Mat3 {
    let (l2, l1) = (a2.length().max(1e-4), a1.length());
    let d = a2 / l2;
    let s = l1 / l2 - 1.0;
    let stretch = Mat3::from_cols(Vec3::X + d * (d.x * s), Vec3::Y + d * (d.y * s), Vec3::Z + d * (d.z * s));
    Mat3::from_quat(Quat::from_rotation_arc(d, a1.normalize_or_zero())) * stretch
}

impl Refit {
    fn new(rig2: &sr_anim::Rig, rig1: &sr_anim::Rig) -> Option<Refit> {
        // both meshes are stored mirrored against their rigs
        let bind = |r: &sr_anim::Rig, i: usize| { let p = -r.bones[i].inv_bind_translation; Vec3::new(-p.x, p.y, p.z) };
        let b2 = |n: &str| rig2.find(n).map(|i| bind(rig2, i));
        let b1 = |n: &str| rig1.find(n).map(|i| bind(rig1, i));
        let about = |p2: Vec3, m: Mat3, p1: Vec3| Mat4::from_translation(p1) * Mat4::from_mat3(m) * Mat4::from_translation(-p2);
        let mut set: HashMap<String, Mat4> = HashMap::new();
        // trunk: one map from pelvis to neck, the spine joints of the two rigs sit at different heights in the body
        let (pe2, pe1, ne2, ne1) = (b2("Pelvis")?, b1("Pelvis")?, b2("Neck")?, b1("Neck")?);
        let sy = (ne1.y - pe1.y) / (ne2.y - pe2.y);
        let lean = (ne1.z - ne2.z - (pe1.z - pe2.z)) / (ne2.y - pe2.y);
        let trunk = about(pe2, Mat3::from_cols(Vec3::X, Vec3::new(0.0, sy, lean), Vec3::Z), pe1);
        for n in ["Root", "Pelvis", "Spine", "Spine1", "Spine2", "Neck", "L-Clavicle", "R-Clavicle"] { set.insert(n.to_ascii_lowercase(), trunk); }
        set.insert("head".into(), Mat4::from_translation(b1("Head")? - b2("Head")?));
        for s in ["L-", "R-"] {
            let n = |x: &str| format!("{s}{x}");
            for (bones, a, b) in [(&["UpperArmTwist1", "UpperArmTwist2"][..], "UpperArmTwist1", "ForeTwist"), (&["ForeTwist", "ForeTwist1"][..], "ForeTwist", "Hand"), (&["Thigh"][..], "Thigh", "Calf"), (&["Calf"][..], "Calf", "Foot")] {
                let (p2, q2, p1, q1) = (b2(&n(a))?, b2(&n(b))?, b1(&n(a))?, b1(&n(b))?);
                for x in bones { set.insert(n(x).to_ascii_lowercase(), about(p2, limb(q2 - p2, q1 - p1), p1)); }
            }
            // hand: knuckle row (SR1 has one joint for the middle to little finger)
            let (h2, h1) = (b2(&n("Hand"))?, b1(&n("Hand"))?);
            let (i2, l2, i1, l1) = (b2(&n("Finger1"))?, b2(&n("Finger4"))?, b1(&n("Finger1"))?, b1(&n("Finger2"))?);
            let r = frame_of((i1 + l1) * 0.5 - h1, i1 - l1) * frame_of((i2 + l2) * 0.5 - h2, i2 - l2).transpose();
            set.insert(n("Hand").to_ascii_lowercase(), about(h2, r, h1));
            let (t2, u2, t1, u1) = (b2(&n("Thumb1"))?, b2(&n("Thumb11"))?, b1(&n("Thumb1"))?, b1(&n("Thumb11"))?);
            set.insert(n("Thumb1").to_ascii_lowercase(), about(t2, limb(u2 - t2, u1 - t1), t1));
            // feet keep their height over the ground
            let (f2, f1) = (b2(&n("Foot"))?, b1(&n("Foot"))?);
            let d = f1 - f2;
            set.insert(n("Foot").to_ascii_lowercase(), Mat4::from_translation(Vec3::new(d.x, 0.0, d.z)));
        }
        let up = |i: usize, f: &dyn Fn(usize) -> bool| { let mut j = Some(i); for _ in 0..32 { match j { Some(x) if f(x) => return Some(x), Some(x) => j = rig2.bones[x].parent, None => break } } None };
        let mut out = Refit { m: Vec::new(), to1: Vec::new() };
        for i in 0..rig2.bones.len() {
            let key = |x: usize| rig2.bones[x].name.to_ascii_lowercase();
            let m = up(i, &|x| set.contains_key(&key(x))).map_or(trunk, |x| set[&key(x)]);
            out.m.push(m);
            let fold = |x: usize| {
                let n = &rig2.bones[x].name;
                let n = if let Some(s) = n.strip_suffix("Finger31").or(n.strip_suffix("Finger41")) { format!("{s}Finger21") } else if let Some(s) = n.strip_suffix("Finger3").or(n.strip_suffix("Finger4")) { format!("{s}Finger2") } else { n.clone() };
                rig1.find(&n)
            };
            out.to1.push(up(i, &|x| fold(x).is_some()).and_then(fold).unwrap_or(0) as u8);
        }
        Some(out)
    }

    fn vertex(&self, pos: Vec3, nrm: Vec3, joints: impl Iterator<Item = (usize, f32)>) -> (Vec3, Vec3) {
        let mut m = Mat4::ZERO;
        let mut s = 0.0;
        for (j, w) in joints.filter(|x| x.1 > 0.0) { m += self.m.get(j).copied().unwrap_or(self.m[0]) * w; s += w; }
        if s < 1e-5 { m = self.m[0]; } else { m *= 1.0 / s; }
        (m.transform_point3(pos), m.transform_vector3(nrm).normalize_or_zero())
    }
}

// ---------------------------------------------------------------- the SR2 body as the ruler

struct Ruler {
    /// SR2 male body in the SR1 bind pose; shifted = on the SR1 skin.
    pts: Points,
    nrm: Vec<Vec3>,
    /// Shift from there to the SR1 skin.
    off: Vec<Vec3>,
    /// The same vertices on the SR1 skin.
    on1: Points,
    /// Batches (their VIDs) that use the vertex.
    vids: Vec<Vec<usize>>,
    batches: Vec<Vec<u32>>,
}

struct Skin2 {
    /// SR2 file space, for the skin transfer in sr2_wear::build_mesh.
    raw: Vec<([f32; 3], [u16; 4], [f32; 4])>,
}

fn load_body(inst: &Sr2Install, morph: &[(u32, f32)], fit: &Refit, skin1: &Tris) -> Option<(Ruler, Skin2)> {
    let (c, g) = (inst.read("cmbod_human.cmesh_pc")?, inst.read("cmbod_human.g_cmesh_pc")?);
    let m = sr_formats::sr2_charmesh::parse_sr2_charmesh(&c, &g).ok()?;
    let l = m.lods.first()?;
    let mut pos: Vec<[f32; 3]> = l.vertices.iter().map(|v| v.pos).collect();
    let mut nrm: Vec<[f32; 3]> = l.vertices.iter().map(|v| v.normal).collect();
    if let Ok(mo) = sr_formats::sr2_morph::load_sr2_morph(inst, "cmbod_human_pc") { for &(h, w) in morph { mo.apply(h, w, &mut pos, Some(&mut nrm)); } }
    let sx = if crate::sr2_peds::mirror51() { -1.0 } else { 1.0 };
    let (mut p, mut n) = (Vec::new(), Vec::new());
    for (v, (a, b)) in l.vertices.iter().zip(pos.iter().zip(&nrm)) {
        let (x, y) = fit.vertex(Vec3::new(a[0] * sx, a[1], a[2]), Vec3::new(b[0] * sx, b[1], b[2]), v.joints.iter().map(|&j| j as usize).zip(v.weights));
        p.push(x);
        n.push(y);
    }
    let batches: Vec<Vec<u32>> = l.submeshes.iter().map(|s| s.vids.clone()).collect();
    let mut vids: Vec<Vec<usize>> = vec![Vec::new(); p.len()];
    for (b, s) in l.submeshes.iter().enumerate() {
        for &i in l.indices.get(s.first_index as usize..(s.first_index + s.index_count) as usize)? {
            let v = &mut vids[i as usize];
            if !v.contains(&b) { v.push(b); }
        }
    }
    // shift to the SR1 skin along the normal, nearest surface that faces the same way
    let pts = Points::new(p);
    let mut off: Vec<Option<Vec3>> = (0..pts.p.len()).map(|i| {
        let (q, d) = (pts.p[i], n[i]);
        if vids[i].is_empty() || d == Vec3::ZERO { return None; }
        skin1.hits(q, d, -0.07, 0.07).into_iter().filter(|(_, t)| tri_normal(&skin1.t[*t]).dot(d) > 0.3).min_by(|a, b| a.0.abs().total_cmp(&b.0.abs())).map(|(t, _)| d * t)
    }).collect();
    let miss = off.iter().filter(|o| o.is_none()).count();
    for _ in 0..2 {
        let prev = off.clone();
        for i in 0..off.len() {
            let (mut a, mut s) = (Vec3::ZERO, 0.0);
            for (d2, j) in pts.near(pts.p[i], if prev[i].is_some() { 10 } else { 24 }) {
                let Some(o) = prev[j] else { continue };
                let w = n[i].dot(n[j]).max(0.02) / (d2 + 1e-4);
                a += o * w;
                s += w;
            }
            if s > 0.0 { off[i] = Some(a / s); }
        }
    }
    let off: Vec<Vec3> = off.into_iter().map(|o| o.unwrap_or(Vec3::ZERO)).collect();
    let mean = off.iter().map(|o| o.length()).sum::<f32>() / off.len().max(1) as f32;
    log::info!("sr2clothes188: SR2 body on the SR1 skin: {} vertices, {miss} without a surface near, mean shift {:.1} mm", off.len(), mean * 1000.0);
    let on1 = Points::new(pts.p.iter().zip(&off).map(|(a, b)| *a + *b).collect());
    let raw = l.vertices.iter().map(|v| (v.pos, v.joints, v.weights)).zip(pos).map(|((_, j, w), p)| (p, j, w)).collect();
    Some((Ruler { pts, nrm: n, off, on1, vids, batches }, Skin2 { raw }))
}

impl Ruler {
    /// Shift of a cloth vertex: the skin shift next to it.
    fn shift(&self, p: Vec3, n: Vec3) -> Vec3 {
        let (mut a, mut s) = (Vec3::ZERO, 0.0);
        for (d2, j) in self.pts.near(p, 12) {
            let w = (n.dot(self.nrm[j]) + 0.3).max(0.05) / (d2 + 1e-4);
            a += self.off[j] * w;
            s += w;
        }
        if s > 0.0 { a / s } else { Vec3::ZERO }
    }

    /// Per SR2 body vertex: covered when every batch that draws it is switched off by `obscured`.
    fn covered(&self, obscured: &HashSet<u32>) -> Vec<bool> {
        let off: Vec<bool> = self.batches.iter().map(|v| !v.is_empty() && v.iter().all(|x| obscured.contains(x))).collect();
        self.vids.iter().map(|b| !b.is_empty() && b.iter().all(|&i| off[i])).collect()
    }

    /// Nearest body vertex on the SR1 skin that faces the same way.
    fn at(&self, p: Vec3, n: Vec3) -> usize {
        self.on1.near(p, 8).into_iter().min_by(|a, b| {
            let c = |x: &(f32, usize)| x.0 + (1.0 - n.dot(self.nrm[x.1])) * 0.0006;
            c(a).total_cmp(&c(b))
        }).map_or(0, |x| x.1)
    }
}

/// Hard goods (hats, glasses, shoes): scale per axis + move fitted to the skin near them, no bending.
fn rigid(verts: &mut [Vec3], ruler: &Ruler, reach: f32) -> Option<()> {
    let (lo, hi) = verts.iter().fold((Vec3::MAX, Vec3::MIN), |a, v| (a.0.min(*v), a.1.max(*v)));
    let (lo, hi) = (lo - Vec3::splat(reach), hi + Vec3::splat(reach));
    let ids: Vec<usize> = (0..ruler.pts.p.len()).filter(|&i| ruler.pts.p[i].cmpge(lo).all() && ruler.pts.p[i].cmple(hi).all()).collect();
    if ids.len() < 12 { return None; }
    let n = ids.len() as f32;
    let (c2, c1) = ids.iter().fold((Vec3::ZERO, Vec3::ZERO), |a, &i| (a.0 + ruler.pts.p[i] / n, a.1 + ruler.on1.p[i] / n));
    let (mut cov, mut var) = (Vec3::ZERO, Vec3::splat(1e-9));
    for &i in &ids { let (a, b) = (ruler.pts.p[i] - c2, ruler.on1.p[i] - c1); cov += a * b; var += a * a; }
    let s = (cov / var).clamp(Vec3::splat(0.88), Vec3::splat(1.15));
    for v in verts.iter_mut() { *v = c1 + (*v - c2) * s; }
    Some(())
}

/// Move inner vertices that stick out of (or touch) the cloth over them to `gap` under it.
fn push_under(pos: &mut [Vec3], nrm: &[Vec3], used: &[bool], cloth: &Tris, deep: f32, gap: f32) -> usize {
    let key = |p: Vec3| cell(p, 0.0001);
    let mut weld: HashMap<Cell, Vec3> = HashMap::new();
    for i in 0..pos.len() { *weld.entry(key(pos[i])).or_insert(Vec3::ZERO) += nrm[i]; }
    let mut moved: HashMap<Cell, Vec3> = HashMap::new();
    for i in (0..pos.len()).filter(|&i| used[i]) {
        let kk = key(pos[i]);
        if moved.contains_key(&kk) { continue; }
        let n = weld[&kk].normalize_or_zero();
        // fingers are thin
        let (deep, gap) = if pos[i].x.abs() > 0.5 { (deep.min(0.008), gap.min(0.003)) } else { (deep, gap) };
        let d = cloth.hits(pos[i], n, -deep, gap).into_iter().map(|h| h.0).fold(f32::MAX, f32::min);
        moved.insert(kk, if d < f32::MAX { n * (d - gap) } else { Vec3::ZERO });
    }
    let mut c = 0;
    for p in pos.iter_mut() {
        if let Some(d) = moved.get(&key(*p)).filter(|d| **d != Vec3::ZERO) { *p += *d; c += 1; }
    }
    c
}

fn tris_of(pos: impl Fn(usize) -> Vec3, idx: &[u32]) -> Vec<[Vec3; 3]> {
    idx.chunks_exact(3).map(|t| [pos(t[0] as usize), pos(t[1] as usize), pos(t[2] as usize)]).collect()
}

/// The hidden batches end along other lines on the two bodies: carry `gone` on over skin right under the cloth.
fn grow(gone: &mut [bool], part: &sr_character::Part, cloth: &Tris, rings: usize, deep: f32) {
    let key = |i: u32| cell(Vec3::from(part.vertices[i as usize].position), 0.0001);
    let mut under: HashMap<Cell, bool> = HashMap::new();
    let mut set: HashSet<Cell> = (0..gone.len()).filter(|&i| gone[i]).map(|i| key(i as u32)).collect();
    for _ in 0..rings {
        let mut add = Vec::new();
        for t in part.indices.chunks_exact(3) {
            let k = [key(t[0]), key(t[1]), key(t[2])];
            if !k.iter().any(|x| set.contains(x)) { continue; }
            for (j, x) in k.iter().enumerate().filter(|(_, x)| !set.contains(*x)) {
                let v = &part.vertices[t[j] as usize];
                if *under.entry(*x).or_insert_with(|| !cloth.hits(Vec3::from(v.position), Vec3::from(v.normal), -deep, 0.05).is_empty()) { add.push(*x); }
            }
        }
        if add.is_empty() { break; }
        set.extend(add);
    }
    for (i, g) in gone.iter_mut().enumerate() { *g |= set.contains(&key(i as u32)); }
}

/// Small pieces of skin left over inside the hidden area (a ray slipped past the cloth, a fingertip a little longer
/// than the glove) go as well when they lie on the cloth.
fn islands(gone: &mut [bool], part: &sr_character::Part, cloth: &Tris) {
    if !gone.contains(&true) || cloth.t.is_empty() { return; }
    let key = |i: u32| cell(Vec3::from(part.vertices[i as usize].position), 0.0001);
    let left: Vec<&[u32]> = part.indices.chunks_exact(3).filter(|t| !t.iter().all(|&i| gone[i as usize])).collect();
    // union-find over welded vertices
    let mut id: HashMap<Cell, usize> = HashMap::new();
    let mut up: Vec<usize> = Vec::new();
    fn root(up: &mut [usize], mut a: usize) -> usize { while up[a] != a { up[a] = up[up[a]]; a = up[a]; } a }
    let mut nodes = Vec::with_capacity(left.len());
    for t in &left {
        let k: Vec<usize> = t.iter().map(|&i| *id.entry(key(i)).or_insert_with(|| { up.push(up.len()); up.len() - 1 })).collect();
        let (a, b, c) = (root(&mut up, k[0]), root(&mut up, k[1]), root(&mut up, k[2]));
        up[b] = a;
        let c = root(&mut up, c);
        let a = root(&mut up, a);
        up[c] = a;
        nodes.push(k[0]);
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, &n) in nodes.iter().enumerate() { groups.entry(root(&mut up, n)).or_default().push(i); }
    let near = Points::new(cloth.t.iter().flatten().copied().collect());
    for g in groups.values().filter(|g| g.len() <= 60) {
        let v: Vec<u32> = g.iter().flat_map(|&i| left[i].iter().copied()).collect();
        let close = v.iter().filter(|&&i| near.near(Vec3::from(part.vertices[i as usize].position), 1).first().is_some_and(|x| x.0 < 0.015 * 0.015)).count();
        if close * 10 >= v.len() * 8 { for i in v { gone[i as usize] = true; } }
    }
}

/// Drop triangles whose three vertices are all `gone`; the draws are (first, count).
fn drop_tris(idx: &mut Vec<u32>, draws: &mut [(u32, u32)], gone: &[bool]) -> usize {
    let mut out = Vec::with_capacity(idx.len());
    let mut n = 0;
    for d in draws.iter_mut() {
        let first = out.len() as u32;
        for t in idx.get(d.0 as usize..(d.0 + d.1) as usize).unwrap_or(&[]).chunks_exact(3) {
            if t.iter().all(|&i| gone.get(i as usize).copied().unwrap_or(false)) { n += 1; } else { out.extend_from_slice(t); }
        }
        *d = (first, out.len() as u32 - first);
    }
    *idx = out;
    n
}

// ---------------------------------------------------------------- male player

/// SR2 pieces of the SR1 male body, ready to upload.
pub(crate) struct Extra {
    parts: Vec<CpuPart>,
    textures: Vec<Arc<sr_render::TextureData>>,
}

static HAT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// sr2_wear: the SR2 hair on the SR1 head needs its cut for under a hat.
pub(crate) fn hat() -> bool {
    HAT.load(std::sync::atomic::Ordering::Relaxed)
}

/// entities `load_look` (loader thread): the SR2 pieces of the wardrobe for the SR1 male body; hides what they cover.
pub(crate) fn dress_male(dir: &std::path::Path, ch: &mut sr_character::Character, look: &PlayerLook) -> Option<Extra> {
    let w = &look.wardrobe;
    let stock = crate::creator::shared_assets(dir).ok().and_then(|(a, _)| Stock::of(&a.tables)).filter(|_| app::on());
    let hat = on() && stock.as_ref().is_some_and(|s| app::resolve(s, w).hat(s));
    HAT.store(hat, std::sync::atomic::Ordering::Relaxed);
    let worn: Vec<(&String, &app::Worn, &'static Entry)> = w.worn.iter().filter(|(s, _)| !w.hidden.contains(*s)).filter_map(|(s, x)| Some((s, x, entry(&x.item)?))).collect();
    if worn.is_empty() || crate::fem157::is_female(look) { return None; }
    let t0 = std::time::Instant::now();
    let inst = Sr2Install::find_default()?;
    let rig2 = crate::sr2_peds::load_rig2()?;
    let fit = Refit::new(&rig2, &ch.rig)?;
    let race = match look.race() { crate::creator::Race::White => "white", crate::creator::Race::Black => "black", crate::creator::Race::Hispanic => "hispanic", crate::creator::Race::Asian => "asian" };
    let preset = crate::sr2_player::preset(&inst, &format!("male_{race}"))?;
    let sliders: Vec<(String, f32)> = look.sliders.iter().filter(|(k, _)| ["fat", "muscle"].contains(&k.to_ascii_lowercase().as_str())).map(|(k, v)| (k.clone(), *v)).collect();
    let morph = wear::morph_w_for(&inst, &preset, &sliders);
    // the whole SR1 body, and the body under each SR1 piece
    let only = |keep: Option<&str>| -> Option<sr_character::Part> {
        let mut l = look.clone();
        l.wardrobe.worn.retain(|k, _| Some(k.as_str()) == keep);
        l.wardrobe.tattoos.clear();
        crate::creator::body188(dir, &l)
    };
    let bare = only(None)?;
    let v3 = |p: [f32; 3]| Vec3::from(p);
    let skin1 = Tris::new(tris_of(|i| v3(bare.vertices[i].position), &bare.indices));
    let (ruler, skin2) = load_body(&inst, &morph, &fit, &skin1)?;
    let t_body = t0.elapsed().as_secs_f32();

    // retail meshes, variants, colours and hiding between the SR2 pieces
    let items: Vec<CustItem> = worn.iter().map(|x| x.2.it.clone()).collect();
    let clothes: Vec<(String, String)> = worn.iter().filter_map(|x| female_entry(x.1)).collect();
    let mut outfit: Vec<Worn> = worn.iter().zip(&clothes).map(|(x, c)| {
        let (variant, colors, _) = crate::sr2_store89::split_var(&c.1);
        Worn { item: x.2.it.name.clone(), mesh: String::new(), variant, colors, slot: x.2.kind.sr2.into() }
    }).collect();
    let sr1_pants = w.worn.get("pants").is_some_and(|p| !is_sr2(&p.item));
    pick_meshes(&mut outfit, &items, &clothes, if sr1_pants && w.worn.get("belts").is_some_and(|b| is_sr2(&b.item)) { &["bottoms active", "bottoms high"] } else { &[] });
    let meshes: Vec<&WearMesh> = outfit.iter().zip(&items).filter_map(|(o, it)| it.wears.iter().find(|m| m.mesh == o.mesh).or(it.wears.first())).collect();
    if meshes.len() != outfit.len() { return None; }
    let pools = sr_formats::sr2_charmesh::Sr2ColorPools::load(&inst);
    let all: HashSet<u32> = meshes.iter().flat_map(|m| m.obscured.iter().copied()).collect();
    let hats: HashSet<u32> = meshes.iter().zip(&outfit).filter(|(_, o)| o.slot == "headwear").flat_map(|(m, _)| m.obscured.iter().copied()).collect();
    let mut out = Extra { parts: Vec::new(), textures: Vec::new() };
    /// A fitted piece: part index, layer, slot.
    struct Done { part: usize, layer: u8, item: usize }
    let mut done: Vec<Done> = Vec::new();
    let mut raw = skin2.raw;
    for (i, (o, it)) in outfit.iter().zip(&items).enumerate() {
        let kind = worn[i].2.kind;
        let mine: HashSet<u32> = meshes[i].obscured.iter().copied().collect();
        let others = if wear::HEAD_SLOTS.contains(&kind.sr2) { &hats } else { &all };
        let keep = |v: u16| v == 0 || mine.contains(&(v as u32)) || !others.contains(&(v as u32));
        let var = it.variants.iter().find(|v| v.name.eq_ignore_ascii_case(&o.variant)).or(it.variants.first());
        let cols: Vec<[f32; 3]> = (if o.colors.is_empty() { &it.default_colors } else { &o.colors }).iter().filter_map(|c| pools.get(c)).collect();
        let n0 = out.parts.len();
        let mats = var.map(|v| v.materials.clone()).unwrap_or_default();
        let mut msg = wear::build_mesh(&inst, &meshes[i].mesh, &morph, &keep, &mats, &cols, None, &mut out.parts, &mut out.textures, &mut raw);
        if lost_shoes(kind.sr2, out.parts.len() - n0) { msg = wear::build_mesh(&inst, &meshes[i].mesh, &morph, &|_| true, &mats, &cols, None, &mut out.parts, &mut out.textures, &mut raw); }
        log::info!("sr2clothes188: {} '{}' {msg}", kind.slot, it.name);
        for (k, p) in out.parts.iter_mut().enumerate().skip(n0) {
            fit_part(p, &fit, &ruler, kind.sr2);
            done.push(Done { part: k, layer: kind.layer, item: i });
        }
    }

    // what the SR2 pieces cover on the SR1 parts
    let pieces: Vec<(String, String)> = stock.as_ref().map(|s| app::resolve(s, w).pieces.iter().map(|p| (p.slot.clone(), s.items[p.item].wears[p.wear].mesh.clone())).filter(|x| !x.1.is_empty()).collect()).unwrap_or_default();
    let stem = |m: &str| m.to_ascii_lowercase().split('.').next().unwrap_or("").to_string();
    let cloth = |min: u8, f: &dyn Fn(usize) -> bool| -> Tris {
        let mut t = Vec::new();
        for d in done.iter().filter(|d| d.layer > min && f(d.item)) { let p = &out.parts[d.part]; t.extend(tris_of(|i| v3(p.verts[i].position), &p.indices)); }
        Tris::new(t)
    };
    let mut note = Vec::new();
    for part in &mut ch.parts {
        let m = stem(&part.mesh);
        let body = m.starts_with("pc_body");
        let slot = pieces.iter().find(|p| stem(&p.1) == m).map(|p| p.0.clone());
        let hair = m.starts_with("htop");
        let layer = if body || hair { None } else { match slot.as_deref().and_then(layer_of) { Some(l) => Some(l), None => continue } };
        let shoes = slot.as_deref() == Some("shoes");
        let above = |i: usize| layer.is_none_or(|l| worn[i].2.kind.layer > l);
        let obscured: HashSet<u32> = (0..worn.len()).filter(|&i| above(i)).flat_map(|i| meshes[i].obscured.iter().copied()).collect();
        let hat = |i: usize| worn[i].2.kind.sr2 == "headwear";
        let over = if hair { cloth(0, &hat) } else if shoes { continue } else { cloth(layer.unwrap_or(0), &|i| layer.is_none() || above(i)) };
        // (layer 0 pieces lie on the skin as well)
        let over = if body { let mut t = over.t; for d in done.iter().filter(|d| d.layer == 0) { let p = &out.parts[d.part]; t.extend(tris_of(|i| v3(p.verts[i].position), &p.indices)); } Tris::new(t) } else { over };
        let mut dropped = 0;
        if !hair && !shoes {
            let cov = ruler.covered(&obscured);
            let mut gone: Vec<bool> = part.vertices.iter().map(|v| cov[ruler.at(v3(v.position), v3(v.normal))]).collect();
            // (a loose inner piece may hang well outside tight cloth)
            if body { grow(&mut gone, part, &over, 3, 0.03); } else { grow(&mut gone, part, &over, 8, 0.08); }
            islands(&mut gone, part, &over);
            let mut dr: Vec<(u32, u32)> = part.draws.iter().map(|d| (d.first, d.count)).collect();
            dropped = drop_tris(&mut part.indices, &mut dr, &gone);
            for (d, n) in part.draws.iter_mut().zip(dr) { (d.first, d.count) = n; }
        }
        let mut used = vec![false; part.vertices.len()];
        for &i in &part.indices { used[i as usize] = true; }
        let mut pos: Vec<Vec3> = part.vertices.iter().map(|v| v3(v.position)).collect();
        let nrm: Vec<Vec3> = part.vertices.iter().map(|v| v3(v.normal)).collect();
        let pushed = push_under(&mut pos, &nrm, &used, &over, if hair { 0.04 } else if body { 0.05 } else { 0.07 }, if body { 0.009 } else { 0.005 });
        for (v, p) in part.vertices.iter_mut().zip(&pos) { v.position = p.to_array(); }
        note.push(format!("{m}: -{dropped} tris, {pushed} pushed"));
    }
    // what the SR1 pieces cover on the SR2 parts
    for (slot, mesh) in &pieces {
        let Some(l) = layer_of(slot).filter(|_| slot != "shoes") else { continue };
        let inner: Vec<usize> = done.iter().filter(|d| d.layer < l).map(|d| d.part).collect();
        if inner.is_empty() { continue; }
        let Some(under) = only(Some(slot.as_str())) else { continue };
        let Some(piece) = ch.parts.iter().find(|p| stem(&p.mesh) == stem(mesh)) else { continue };
        let over = Tris::new(tris_of(|i| v3(piece.vertices[i].position), &piece.indices));
        let mut gone1 = vec![false; bare.vertices.len()];
        for &i in &bare.indices { gone1[i as usize] = true; }
        for &i in &under.indices { if let Some(x) = gone1.get_mut(i as usize) { *x = false; } }
        let at1 = Points::new(bare.vertices.iter().map(|v| v3(v.position)).collect());
        for k in inner {
            let p = &mut out.parts[k];
            let gone: Vec<bool> = p.verts.iter().map(|v| at1.near(v3(v.position), 1).first().is_some_and(|x| gone1[x.1])).collect();
            let mut dr: Vec<(u32, u32)> = p.draws.iter().map(|d| (d.first, d.count)).collect();
            let dropped = drop_tris(&mut p.indices, &mut dr, &gone);
            for (d, n) in p.draws.iter_mut().zip(dr) { (d.first, d.count) = n; }
            let mut used = vec![false; p.verts.len()];
            for &i in &p.indices { used[i as usize] = true; }
            let mut pos: Vec<Vec3> = p.verts.iter().map(|v| v3(v.position)).collect();
            let nrm: Vec<Vec3> = p.verts.iter().map(|v| v3(v.normal)).collect();
            let pushed = push_under(&mut pos, &nrm, &used, &over, 0.03, 0.005);
            for (v, q) in p.verts.iter_mut().zip(&pos) { v.position = q.to_array(); }
            note.push(format!("{} under {mesh}: -{dropped} tris, {pushed} pushed", p.name));
        }
    }
    out.parts.retain(|p| !p.indices.is_empty());
    log::info!("sr2clothes188: male player wears {} SR2 pieces, {} parts, {:.0} ms (body {:.0} ms); {note:?}", worn.len(), out.parts.len(), t0.elapsed().as_secs_f32() * 1000.0, t_body * 1000.0);
    (!out.parts.is_empty()).then_some(out)
}

/// One SR2 part into the SR1 bind pose, on the SR1 body, on SR1 bones.
fn fit_part(p: &mut CpuPart, fit: &Refit, ruler: &Ruler, sr2_slot: &str) {
    let mut pos = Vec::with_capacity(p.verts.len());
    for v in &mut p.verts {
        let (q, n) = fit.vertex(Vec3::from(v.position), Vec3::from(v.normal), v.joints.iter().map(|&j| j as usize).zip(v.weights));
        pos.push(q);
        v.normal = n.to_array();
        v.joints = v.joints.map(|j| fit.to1.get(j as usize).copied().unwrap_or(0));
    }
    match sr2_slot {
        "headwear" | "eyewear" => { let _ = rigid(&mut pos, ruler, if sr2_slot == "eyewear" { 0.03 } else { 0.0 }); }
        "shoes" => {
            // each foot on its own; the sole stays on the ground
            for left in [false, true] {
                let ids: Vec<usize> = (0..pos.len()).filter(|&i| (pos[i].x < 0.0) == left).collect();
                let mut side: Vec<Vec3> = ids.iter().map(|&i| pos[i]).collect();
                let y: Vec<f32> = side.iter().map(|v| v.y).collect();
                if rigid(&mut side, ruler, 0.0).is_none() { continue; }
                for (k, &i) in ids.iter().enumerate() {
                    // (a boot leg follows the calf)
                    let leg = ((y[k] - 0.10) / 0.10).clamp(0.0, 1.0);
                    let calf = pos[i] + if leg > 0.0 { ruler.shift(pos[i], Vec3::from(p.verts[i].normal)) } else { Vec3::ZERO };
                    pos[i] = Vec3::new(side[k].x, y[k], side[k].z).lerp(calf, leg);
                }
            }
        }
        _ => {
            let d: Vec<Vec3> = pos.iter().zip(&p.verts).map(|(q, v)| ruler.shift(*q, Vec3::from(v.normal))).collect();
            for (q, d) in pos.iter_mut().zip(d) { *q += d; }
        }
    }
    for (v, q) in p.verts.iter_mut().zip(pos) { v.position = q.to_array(); }
}

/// entities `upload_char`: the SR2 pieces as models on the player's own palette (joints are SR1 bones).
pub(crate) fn upload(renderer: &mut sr_render::Renderer, x: Extra) -> Vec<sr_render::GpuModel> {
    crate::sr2_assets::ensure_gpu_data(renderer, &x.textures);
    let mut out = Vec::new();
    for p in &x.parts {
        let uv2 = p.draws.iter().any(|d| d.sr2.as_ref().is_some_and(|s| s.decal2.is_some() && s.chmat86[1][3] > 0.0));
        let verts: Vec<sr_render::SkinVertex> = p.verts.iter().enumerate().map(|(i, v)| {
            // same packing as sr2_peds::split_part, which would renumber the joints
            let mut v = *v;
            for k in 0..4 { if v.weights[k] <= 0.0 { v.joints[k] = 0; } }
            if let Some(u) = p.uv1.get(i).filter(|_| crate::sr2_peds::uv1_45_on()) {
                sr_render::entity::sr2_pack_uv1(&mut v.joints, &mut v.weights, *u);
                if let Some(d) = p.uvd.get(i).filter(|_| crate::sr2_assets::chmat86_on()) { sr_render::entity::sr2_pack_uv3(&mut v.joints, &mut v.weights, if uv2 { [d[0], d[1]] } else { [d[2], d[3]] }); }
            }
            bytemuck::cast(v)
        }).collect();
        let draws: Vec<sr_render::EntityDraw> = p.draws.iter().filter(|d| d.count > 0).map(entity_draw).collect();
        if let Some(m) = renderer.upload_skinned(&format!("sr2clothes188:{}", p.name), bytemuck::cast_slice(&verts), &p.indices, &draws) { out.push(m); }
    }
    out
}

fn entity_draw(d: &CpuDraw) -> sr_render::EntityDraw {
    match d.sr2.as_ref().and_then(|s| crate::sr2_assets::entity_draw(s, d.first, d.count)) {
        Some(mut e) => { if !(crate::sr2_peds::pat44_on() && e.car < -0.5) { e.tint = d.tint; } e }
        None => sr_render::EntityDraw { first: d.first, count: d.count, shade: d.shade, texture: d.texture.clone(), tint: d.tint, alpha_cutoff: d.alpha_cutoff, ..Default::default() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stock() -> Option<Arc<Stock>> {
        let dir = std::path::PathBuf::from(std::env::var("SR1_PACKFILES").ok()?);
        let (a, _) = crate::creator::shared_assets(&dir).ok()?;
        data()?;
        Stock::of(&a.tables)
    }

    #[test]
    fn sr2clothes188_list() {
        let Some(s) = stock() else { return };
        let d = data().unwrap();
        let n = |g: char| d.items.iter().filter(|e| e.gender == g).count();
        println!("unisex {} male {} female {}", n('u'), n('m'), n('w'));
        for k in &KINDS { println!("{:<18} u {} m {} w {}", k.sr2, d.items.iter().filter(|e| e.kind.sr2 == k.sr2 && e.gender == 'u').count(), d.items.iter().filter(|e| e.kind.sr2 == k.sr2 && e.gender == 'm').count(), d.items.iter().filter(|e| e.kind.sr2 == k.sr2 && e.gender == 'w').count()); }
        assert!(n('u') + n('m') > 150 && n('u') + n('w') > 150);
        let male = PlayerLook::default();
        for e in &d.items {
            let i = s.find(&format!("{TAG}{}", e.it.name)).expect("in the stock");
            let it = &s.items[i];
            assert!(!it.variants.is_empty() && !it.wears.is_empty(), "{}", it.name);
            assert!(it.variants.iter().all(|v| v.price > 0 && (5..=60).contains(&v.respect)), "{}", it.name);
            assert!(tab(it).is_some() && text(&it.display).is_some_and(|t| !t.is_empty()));
            assert_eq!(suits(it, &male), e.gender != 'w', "{}", it.name);
            assert!(!leftover(&e.it));
            // it can be put on
            assert!(app::put_on(&s, &Wardrobe::default(), i, 0, 0).is_some(), "{}", it.name);
        }
        let shops = s.stores.iter().filter(|t| t.items.iter().any(|(i, _)| is_sr2(&s.items[*i].name))).count();
        assert!((1..s.stores.len()).contains(&shops), "{shops} stores");
    }

    #[test]
    fn sr2clothes188_save() {
        let mut l = PlayerLook::default();
        l.wardrobe.worn.insert("coat".into(), app::Worn { item: "sr2:some; odd|coat 50%".into(), wear: "WEAR_A".into(), variant: "variant1|C 1;C2|".into() });
        l.wardrobe.owned.insert(("sr2:some; odd|coat 50%".into(), "variant1|C 1;C2|".into()));
        let b = PlayerLook::from_text(&l.to_text()).unwrap();
        assert_eq!(l.wardrobe, b.wardrobe);
        assert_eq!(female_entry(&b.wardrobe.worn["coat"]).unwrap(), ("some; odd|coat 50%".to_string(), "variant1|C 1;C2|WEAR_A".to_string()));
    }

    /// An item SR2 no longer provides: the slot shows the SR1 default, the save keeps the item.
    #[test]
    fn sr2clothes188_absent() {
        let Some(s) = stock() else { return };
        let mut w = Wardrobe::default();
        assert!(absent(&s, &w).is_none());
        let gone = |v: &str| app::Worn { item: format!("sr2:{v}"), wear: String::new(), variant: "x||".into() };
        w.worn.insert("pants".into(), gone("not there"));
        let t = absent(&s, &w).unwrap();
        assert_eq!(t.worn["pants"], Wardrobe::default().worn["pants"]);
        assert!(is_sr2(&w.worn["pants"].item));
        clash(&mut w, "suit");
        w.worn.insert("suit".into(), gone("not there"));
        let t = absent(&s, &w).unwrap();
        assert!(t.worn.contains_key("pants") && t.worn.contains_key("undershirt") && !t.worn.contains_key("suit"));
    }

    #[test]
    fn sr2clothes188_clash() {
        let mut w = Wardrobe::default();
        clash(&mut w, "suit");
        assert!(!w.worn.contains_key("pants") && !w.worn.contains_key("undershirt"));
        w.worn.insert("suit".into(), app::Worn { item: "sr2:x".into(), wear: String::new(), variant: String::new() });
        clash(&mut w, "coat");
        assert!(w.worn.contains_key("suit"));
        clash(&mut w, "pants");
        assert!(!w.worn.contains_key("suit"));
    }

    /// Every item on the SR1 male body (slow): no item without geometry, nothing far off the body.
    #[test]
    #[ignore]
    fn sr2clothes188_all_male() {
        let Some(s) = stock() else { return };
        let dir = std::path::PathBuf::from(std::env::var("SR1_PACKFILES").unwrap());
        let skip: usize = std::env::var("SR2C188_SKIP").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
        let mut bad = Vec::new();
        let mut n = 0;
        for e in data().unwrap().items.iter().filter(|e| e.gender != 'w').step_by(skip) {
            n += 1;
            let i = s.find(&format!("{TAG}{}", e.it.name)).unwrap();
            let mut l = PlayerLook::default();
            l.wardrobe = app::put_on(&s, &l.wardrobe, i, 0, 0).unwrap();
            let (_, mut ch, _) = crate::creator::build_look_in(&dir, &l).unwrap();
            let Some(x) = dress_male(&dir, &mut ch, &l) else { bad.push(format!("{}: nothing", e.it.name)); continue };
            let (mut lo, mut hi, mut nan) = (Vec3::MAX, Vec3::MIN, false);
            for p in &x.parts { for &k in &p.indices { let v = Vec3::from(p.verts[k as usize].position); nan |= !v.is_finite(); lo = lo.min(v); hi = hi.max(v); } }
            println!("{:<18} {:<44} {:.2} .. {:.2}", e.kind.sr2, e.it.name, lo, hi);
            if nan || lo.y < -0.06 || hi.y > 2.1 || lo.x < -0.75 || hi.x > 0.75 { bad.push(format!("{}: {lo:.2} {hi:.2}", e.it.name)); }
        }
        println!("{n} items, bad {}: {bad:#?}", bad.len());
    }
}
