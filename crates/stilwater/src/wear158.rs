// SPDX-License-Identifier: Apache-2.0
//! wear158: the SR1 clothes of the player on the SR2 FEMALE body (fem157). USER s158: "Clothes bought in SR1 stores
//! don't show on her; she always wears the SR2 default outfit ... and of course the clothes as well".
//!
//! What it does
//! * fem157::sr2_look_of puts the SR1 wardrobe (store_app143::Wardrobe.worn: player_cust slot -> item + variant
//!   material, minus the try-on hidden slots) into Sr2Look.clothes as raw entries `("sr1:<slot>", "<item>|<material>")`
//!   plus the BARE marker (main thread: string copies only).
//! * On the fem157 loader thread [`resolve`] turns every raw entry into a retail SR2 customization_items item of the
//!   same kind for the female body: SR1 slot -> SR2 slot (KIND table below, slot names VERIFIED in both xtbls), then
//!   the female-wearable SR2 item of that slot whose name shares the most words with the SR1 item name (data-driven:
//!   SR2 names from customization_items, small synonym list GUESSED), colour = the SR1 material's colour words
//!   (tshirt_black, jeans_darkblue, main_black arms_cream) -> nearest items_color_pool colour (word RGB GUESSED) in
//!   the item's colour channels 1 / 2. An item with no word in common is a fallback pick = GUESSED (logged).
//! * BARE: sr2_player::build_body drops the retail default clothes of every slot SR1 can dress (KIND targets), so an
//!   empty SR1 slot is empty (no orange jumpsuit); default underwear / head pieces stay.
//! * fem157 chest morph runs inside sr2_wear::build_mesh for every worn item, so the new items follow it.
//!
//! Switch: STILWATER_WEAR158=0 = fem157 behaviour (SR2 default outfit). Male player / male saves: untouched (fem157
//! returns None for male, nothing here runs).

use crate::sr2_player::Sr2Look;
use std::sync::OnceLock;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WEAR158").map_or(true, |v| v.trim() != "0"))
}

const SR1_TAG: &str = "sr1:";
/// Sr2Look.clothes marker: drop the retail default clothes of the KIND slots.
pub(crate) const BARE: &str = "-wear158";

/// SR1 player_cust slot -> SR2 customization_items Slot(s). SR1 names VERIFIED (research/interiors/xtbl/player_cust.xtbl),
/// SR2 names VERIFIED in the 14210 dump (_engine_scratch/s158/wear158_dump.txt); the pairing = GUESSED by name.
/// Slots not listed (rings, piercings) go to the SR2 slot sharing the most words.
const KIND: [(&str, &[&str]); 18] = [
    ("pants", &["bottoms"]),
    ("coat", &["coat"]),
    ("overshirt", &["overshirt"]),
    ("undershirt", &["undershirt"]),
    ("shoes", &["shoes"]),
    ("socks", &["socks"]),
    ("headwear", &["headwear"]),
    ("eyewear", &["eyewear"]),
    ("belts", &["belt"]),
    ("underwear", &["underwear"]),
    ("left wrist", &["left wrist"]),
    ("right wrist", &["right wrist"]),
    ("necklace low", &["long chain"]),
    ("necklace medium", &["mid-length chain"]),
    ("necklace high", &["short chain"]),
    ("medallion low", &["long medallion"]),
    ("medallion medium", &["mid-length medallion"]),
    ("pennant high", &["short medallion"]),
];

/// SR2 slots BARE clears (the ones SR1 can dress; the 'suit' jumpsuit counts as body clothes).
fn bare_slot(slot: &str) -> bool {
    let s = slot.to_ascii_lowercase();
    ["bottoms", "coat", "overshirt", "undershirt", "suit", "shoes", "socks", "headwear", "eyewear", "belt", "gloves"].contains(&s.as_str())
}

/// fem157 sr2_look_of hook (main thread): the SR1 worn clothes as raw entries. Empty when the switch is off.
pub(crate) fn sr1_entries(look: &crate::creator::PlayerLook) -> Vec<(String, String)> {
    if !on() { return Vec::new(); }
    let w = &look.wardrobe;
    let mut v = vec![(BARE.to_string(), String::new())];
    for (slot, worn) in &w.worn {
        if w.hidden.contains(slot) || worn.item.trim().is_empty() { continue; }
        if let Some(e) = crate::sr2clothes188::female_entry(worn) { v.push(e); continue; } // sr2clothes188: an SR2 piece as it is
        v.push((format!("{SR1_TAG}{slot}"), format!("{}|{}", worn.item, worn.variant)));
    }
    v
}

/// build_body: the look asks for BARE (the marker is skipped as an item).
pub(crate) fn bare(look: &Sr2Look) -> bool {
    look.clothes.iter().any(|(k, _)| k == BARE)
}

/// build_body: drop this retail default piece under BARE.
pub(crate) fn bare_drops(slot: &str) -> bool {
    bare_slot(slot)
}

// ---------------------------------------------------------------- SR2 data (loader thread, once)

pub(crate) struct Db {
    items: Vec<crate::sr2_wear::CustItem>,
    /// customization_stores.xtbl: every item some retail store sells (lower case)
    sold: std::collections::HashSet<String>,
    /// retail default outfit (female, male): (item, slot)
    defaults: [Vec<(String, String)>; 2],
    /// items_color_pool + character_color_pool (name, rgb 0..1)
    pool: Vec<(String, [f32; 3])>,
}

fn db() -> Option<&'static Db> {
    static D: OnceLock<Option<Db>> = OnceLock::new();
    D.get_or_init(|| {
        let t0 = std::time::Instant::now();
        let inst = sr_formats::sr2_tables::Sr2Install::find_default()?;
        let items = crate::sr2_wear::load_items(&inst);
        let mut pool: Vec<(String, [f32; 3])> = Vec::new();
        for p in ["items_color_pool", "character_color_pool"] {
            let Ok(x) = inst.xtbl(p) else { continue };
            for r in x.records() {
                let (Some(n), Some(r_), Some(g), Some(b)) = (r.get("Name"), r.f32("Color/R"), r.f32("Color/G"), r.f32("Color/B")) else { continue };
                if !pool.iter().any(|q| q.0.eq_ignore_ascii_case(n.trim())) { pool.push((n.trim().to_string(), [r_ / 255.0, g / 255.0, b / 255.0])); }
            }
        }
        let stores = inst.read("customization_stores.xtbl").map(|x| String::from_utf8_lossy(&x).to_string()).unwrap_or_default();
        let sold = stores.split("<Item>").skip(1).filter_map(|r| r.split("</Item>").next()).map(|x| x.trim().to_ascii_lowercase()).filter(|x| !x.is_empty() && !x.contains('<')).collect();
        let slot_of = |n: &str| items.iter().find(|i| i.name.eq_ignore_ascii_case(n)).map(|i| i.slot.to_ascii_lowercase()).unwrap_or_default();
        let defaults = [true, false].map(|f| crate::sr2_wear::default_outfit(&inst, f).into_iter().map(|w| { let s = slot_of(&w.item); (w.item, s) }).collect());
        let d = Db { items, sold, defaults, pool };
        log::info!("wear158: SR2 {} items ({} sold in stores), {} colours in {:.0} ms", d.items.len(), d.sold.len(), d.pool.len(), t0.elapsed().as_secs_f32() * 1000.0);
        (!d.items.is_empty()).then_some(d)
    })
    .as_ref()
}

// ---------------------------------------------------------------- words + colours

const STOP: [&str; 12] = ["a", "b", "c", "of", "and", "with", "style", "design", "mp", "the", "s", "x"];
/// Phrase -> one word, both sides (SR1 + SR2 names).
const PHRASE: [(&str, &str); 7] = [("t-shirt", "tshirt"), ("tank top", "tanktop"), ("wrist band", "wristband"), ("sunglasses", "shades"), ("snap-brim", "driver"), ("hot pants", "hotpants"), ("v-neck", "vneck")];
/// Same word, other spelling (both sides).
const SAME: [(&str, &str); 9] = [("jean", "jeans"), ("hoodie", "hoody"), ("pennant", "pendant"), ("eyebrow", "brow"), ("nostril", "nose"), ("lip", "mouth"), ("shant", "short"), ("hotpant", "short"), ("glasse", "glasses")];
/// SR1 word -> extra SR2 words of the same kind of garment (GUESSED, SR1 side only).
const SYN: [(&str, &[&str]); 20] = [
    ("cotton", &["slack"]), ("chino", &["slack"]),
    ("sneaker", &["athletic", "running"]), ("basketball", &["athletic", "jersey"]), ("casual", &["boat", "canvas"]), ("oxford", &["formal"]),
    ("cowboy", &["leather", "boot"]), ("mechanic", &["worker", "utility"]), ("muscle", &["tanktop"]), ("thermal", &["three", "quarter"]),
    ("pullover", &["sweatshirt"]), ("turtleneck", &["blouse"]), ("collared", &["polo", "collar"]), ("letterman", &["letter"]),
    ("fluffy", &["pimp"]), ("driving", &["driver"]), ("fishing", &["floppy"]), ("dreadlock", &["dread"]), ("circular", &["round"]), ("puffy", &["hoody"]),
];

pub(crate) fn words(s: &str) -> Vec<String> {
    let mut s = s.to_ascii_lowercase();
    for (a, b) in PHRASE { s = s.replace(a, b); }
    let mut v: Vec<String> = Vec::new();
    for w in s.split(|c: char| !c.is_ascii_alphanumeric()) {
        if w.is_empty() || w.chars().all(|c| c.is_ascii_digit()) || STOP.contains(&w) { continue; }
        let mut w = w.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
        if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") { w.pop(); }
        if let Some((_, b)) = SAME.iter().find(|(a, _)| *a == w) { w = b.to_string(); }
        if !w.is_empty() && !v.contains(&w) { v.push(w); }
    }
    v
}

/// SR1 item words + their SYN words.
fn sr1_words(s: &str) -> Vec<String> {
    let mut v = words(s);
    for w in v.clone() {
        if let Some((_, l)) = SYN.iter().find(|(a, _)| *a == w) { for x in *l { if !v.iter().any(|y| y == x) { v.push(x.to_string()); } } }
    }
    v
}

/// Short legs (shorts, hot pants, short skirts) - SR1 'shorts' vs long pants.
fn short_legs(w: &[String]) -> bool {
    w.iter().any(|x| x == "short" || x == "mini" || x == "cheerleader" || x == "capri")
}

/// SR1 colour words, GUESSED RGB (SR1 colours are baked into the textures).
const COLOURS: [(&str, [f32; 3]); 23] = [
    ("black", [0.05, 0.05, 0.05]), ("white", [0.92, 0.92, 0.92]), ("gray", [0.5, 0.5, 0.5]), ("grey", [0.5, 0.5, 0.5]),
    ("red", [0.75, 0.1, 0.1]), ("blue", [0.15, 0.3, 0.75]), ("green", [0.15, 0.55, 0.2]), ("purple", [0.45, 0.15, 0.6]),
    ("yellow", [0.92, 0.8, 0.15]), ("brown", [0.4, 0.25, 0.12]), ("tan", [0.75, 0.62, 0.45]), ("orange", [0.92, 0.45, 0.1]),
    ("teal", [0.1, 0.55, 0.55]), ("beige", [0.85, 0.78, 0.62]), ("cream", [0.93, 0.88, 0.75]), ("burgundy", [0.45, 0.05, 0.12]),
    ("pink", [0.95, 0.55, 0.7]), ("cyan", [0.2, 0.75, 0.85]), ("gold", [0.8, 0.65, 0.2]), ("silver", [0.75, 0.75, 0.78]),
    ("platinum", [0.85, 0.85, 0.88]), ("steel", [0.55, 0.57, 0.6]), ("faded", [0.55, 0.5, 0.45]),
];

/// Colours named in an SR1 material / variant string, in order (consecutive repeats dropped).
pub(crate) fn sr1_colours(material: &str) -> Vec<(&'static str, [f32; 3])> {
    let mut out: Vec<(&'static str, [f32; 3])> = Vec::new();
    for t in material.to_ascii_lowercase().split(|c: char| !c.is_ascii_alphabetic()) {
        let (shade, rest) = ["light", "lt", "medium", "med", "dark", "bright"].iter().find_map(|p| t.strip_prefix(p).filter(|r| !r.is_empty()).map(|r| (*p, r))).unwrap_or(("", t));
        let Some((word, c)) = COLOURS.iter().find(|(n, _)| *n == rest) else { continue };
        let c = match shade {
            "light" | "lt" => c.map(|x| x + (1.0 - x) * 0.45),
            "dark" => c.map(|x| x * 0.55),
            "medium" | "med" => c.map(|x| x * 0.85),
            "bright" => c.map(|x| (x * 1.25).min(1.0)),
            _ => *c,
        };
        if out.last().is_none_or(|l| l.1 != c) { out.push((word, c)); }
    }
    out
}

/// Pool colour for an SR1 colour: among the pool names holding the colour word ('Medium Brown' for brown) the nearest,
/// else the nearest of all (GUESSED metric: plain RGB distance).
/// How many colour words an SR1 material names (repeats counted).
fn sr1_parts(material: &str) -> usize {
    let m = material.to_ascii_lowercase();
    m.split(|c: char| !c.is_ascii_alphabetic()).filter(|t| COLOURS.iter().any(|(n, _)| t.ends_with(n))).count()
}

fn nearest<'a>(pool: &'a [(String, [f32; 3])], word: &str, c: [f32; 3]) -> Option<&'a str> {
    let d = |p: &[f32; 3]| (0..3).map(|i| (p[i] - c[i]).powi(2)).sum::<f32>();
    let w = if word == "grey" { "gray" } else { word };
    let named: Vec<&(String, [f32; 3])> = pool.iter().filter(|p| p.0.to_ascii_lowercase().split(' ').any(|x| x == w)).collect();
    let from = if named.is_empty() { pool.iter().collect() } else { named };
    from.into_iter().min_by(|a, b| d(&a.1).total_cmp(&d(&b.1))).map(|x| x.0.as_str())
}

// ---------------------------------------------------------------- mapping

/// One mapped piece: SR2 item, variant string for build_body ('VARIANT|C1;C2;C3|'), score (< 1 = fallback, GUESSED).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pick { pub item: String, pub variant: String, pub score: f32, pub sr2_slot: String }

fn sr2_slots_for(db: &Db, sr1_slot: &str) -> Vec<String> {
    let s = sr1_slot.to_ascii_lowercase();
    let have = |n: &str| db.items.iter().any(|i| i.slot.eq_ignore_ascii_case(n));
    if let Some((_, l)) = KIND.iter().find(|(k, _)| *k == s) {
        let v: Vec<String> = l.iter().filter(|n| have(n)).map(|n| n.to_string()).collect();
        if !v.is_empty() { return v; }
    }
    if have(&s) { return vec![s]; }
    // rings / piercings: the SR2 slot sharing the most words with the SR1 slot (GUESSED)
    let sw = words(&s);
    let mut slots: Vec<String> = db.items.iter().map(|i| i.slot.to_ascii_lowercase()).collect();
    slots.sort();
    slots.dedup();
    let best = slots.iter().map(|x| (words(x).iter().filter(|w| sw.contains(w)).count(), x)).filter(|(n, _)| *n > 0).max_by_key(|(n, _)| *n);
    best.map(|(_, x)| vec![x.clone()]).unwrap_or_default()
}

/// SR2 variant names of a plain piece / of a print (retail variant names in the 14211 dump; the split = GUESSED).
const PLAIN: [&str; 8] = ["solid", "plain", "clean", "color", "main", "standard", "basic", "nostripes"];
const PRINT: [&str; 14] = ["zebra", "leopard", "camo", "plaid", "hearts", "heartsbig", "flowers", "flower", "dots", "hawaii", "dirty", "fade", "tiger", "babytog"];
/// SR1 material with a pattern (camo, plaid, tiger fur ...).
fn sr1_print(material: &str) -> bool {
    let m = material.to_ascii_lowercase();
    ["plaid", "camo", "zebra", "tiger", "leopard", "heart", "polka", "dot", "tiedye", "rainbow", "stripe", "snake"].iter().any(|p| m.contains(p))
}
fn var_kind(name: &str, list: &[&str]) -> bool {
    let n = name.to_ascii_lowercase().replace([' ', '_', '-'], "");
    list.iter().any(|p| n == *p || n.starts_with(p))
}

/// SR1 worn piece -> SR2 item for the female (or male) body. Candidates = items of the SR2 slot(s) this gender can wear,
/// retail store stock first; score = shared words weighted by rarity in the candidates (IDF), short vs long legs must
/// agree; nothing shared = the retail default item of the slot (else the first candidate) = GUESSED.
pub(crate) fn map_piece(db: &Db, sr1_slot: &str, sr1_item: &str, material: &str, female: bool) -> Option<Pick> {
    let slots = sr2_slots_for(db, sr1_slot);
    if slots.is_empty() { return None; }
    let ok = |it: &&crate::sr2_wear::CustItem| {
        let n = it.name.to_ascii_lowercase();
        let g = crate::sr2_creator::gender_of(it);
        slots.iter().any(|s| it.slot.eq_ignore_ascii_case(s)) && !n.contains("placeholder") && !n.contains("test") && crate::sr2_wear::pick_wear(it).is_some() && !((female && g == 'm') || (!female && g == 'w'))
    };
    let all: Vec<&crate::sr2_wear::CustItem> = db.items.iter().filter(ok).collect();
    let sold: Vec<&crate::sr2_wear::CustItem> = all.iter().copied().filter(|i| db.sold.contains(&i.name.to_ascii_lowercase())).collect();
    let cands = if sold.is_empty() { all } else { sold };
    if cands.is_empty() { return None; }
    let cw: Vec<Vec<String>> = cands.iter().map(|i| words(&i.name)).collect();
    let n = cands.len() as f32;
    let idf = |w: &str| { let df = cw.iter().filter(|v| v.iter().any(|x| x == w)).count() as f32; if df == 0.0 { 0.0 } else { (1.0 + n / df).ln() } };
    let iw = sr1_words(sr1_item);
    let print1 = sr1_print(material);
    let legs = slots.iter().any(|s| s == "bottoms");
    let mut best: Option<(f32, usize)> = None;
    for (k, it) in cands.iter().enumerate() {
        let w2 = &cw[k];
        let mut s: f32 = iw.iter().filter(|w| w2.contains(w)).map(|w| idf(w)).sum();
        if legs && short_legs(w2) != short_legs(&iw) { s -= 2.0; }
        if female && crate::sr2_creator::gender_of(it) == 'w' { s += 0.05; }
        if !print1 && it.variants.iter().any(|v| var_kind(&v.name, &PLAIN)) { s += 0.3; } // a plain version of a plain SR1 piece
        if best.is_none_or(|b| s > b.0) { best = Some((s, k)); }
    }
    let (mut score, mut k) = best?;
    if score < 0.5 {
        // GUESSED fallback: the retail default item of the slot for this gender, if it is a candidate
        let def = &db.defaults[if female { 0 } else { 1 }];
        if let Some(j) = cands.iter().position(|c| def.iter().any(|(i, s)| i.eq_ignore_ascii_case(&c.name) && slots.contains(s))) { k = j; }
        score = 0.0;
    }
    let it = cands[k];
    // variant: the one sharing most words with the SR1 material (camo / plaid ...), else the first
    let mw = words(material);
    let shared = it.variants.iter().map(|v| (words(&v.name).iter().filter(|w| mw.contains(w)).count(), v)).max_by_key(|(n, _)| *n).filter(|(n, _)| *n > 0).map(|x| x.1);
    let plain = (!print1).then(|| it.variants.iter().find(|v| var_kind(&v.name, &PLAIN)).or_else(|| it.variants.iter().find(|v| !var_kind(&v.name, &PRINT)))).flatten();
    let var = shared.or(plain).or(it.variants.first()).map(|v| v.name.clone()).unwrap_or_default();
    // colours: SR1 colour 1 / 2 into channels 1 / 2, channel 3 the item default
    let cs = sr1_colours(material);
    let mut cols: Vec<String> = it.default_colors.clone();
    if !cs.is_empty() && !db.pool.is_empty() {
        if cols.is_empty() { cols.push(String::new()); }
        // one colour named on several parts (torso_green arms_green, cap_red bill_red) = the whole piece in it (GUESSED)
        let whole = cs.len() == 1 && sr1_parts(material) >= 2;
        for (j, (word, c)) in cs.iter().take(2).enumerate() {
            if j >= cols.len() { break; }
            if let Some(nm) = nearest(&db.pool, word, *c) { cols[j] = nm.to_string(); if whole { for x in cols.iter_mut() { *x = nm.to_string(); } } }
        }
    }
    let cols: Vec<String> = cols.into_iter().filter(|c| !c.is_empty()).collect();
    Some(Pick { item: it.name.clone(), variant: format!("{var}|{}|", cols.join(";")), score: (score * 100.0).round() / 100.0, sr2_slot: it.slot.to_ascii_lowercase() })
}

/// fem157 loader thread: raw SR1 entries -> SR2 items (other entries unchanged).
pub(crate) fn resolve(l: &Sr2Look) -> Sr2Look {
    if !l.clothes.iter().any(|(k, _)| k.starts_with(SR1_TAG)) { return l.clone(); }
    let female = l.preset.to_ascii_lowercase().starts_with("female");
    let db = db();
    let mut out = l.clone();
    out.clothes.clear();
    for (k, v) in &l.clothes {
        let Some(slot) = k.strip_prefix(SR1_TAG) else { out.clothes.push((k.clone(), v.clone())); continue };
        let Some(db) = db else { continue };
        let (item, mat) = v.split_once('|').unwrap_or((v.as_str(), ""));
        match map_piece(db, slot, item, mat, female) {
            Some(p) => {
                log::info!("wear158: SR1 {slot} '{item}' ({mat}) -> SR2 {} '{}' {} (words {}{})", p.sr2_slot, p.item, p.variant, p.score, if p.score < 0.5 { ", GUESSED fallback" } else { "" });
                if !out.clothes.iter().any(|(i, _)| i.eq_ignore_ascii_case(&p.item)) { out.clothes.push((p.item, p.variant)); }
            }
            None => log::info!("wear158: SR1 {slot} '{item}' ({mat}): no SR2 slot/item, not drawn"),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wear158_words_and_colours() {
        assert_eq!(words("baggy jean shorts"), vec!["baggy", "jeans", "short"]);
        assert!(short_legs(&words("women's low cut jean shants")) && !short_legs(&words("bellbottom jeans")));
        assert_eq!(words("t-shirts"), vec!["tshirt"]);
        assert_eq!(sr1_colours("jeans_darkblue").len(), 1);
        assert_eq!(sr1_colours("main_black arms_cream").len(), 2);
        assert_eq!(sr1_colours("torso_blue arms_blue hoodup_blue").len(), 1);
        assert_eq!(sr1_parts("torso_blue arms_blue hoodup_blue"), 3);
        assert_eq!(sr1_parts("tshirt_black"), 1);
        assert!(sr1_colours("default").is_empty());
        assert!(sr1_print("tankTop_camoD") && !sr1_print("tshirt_black"));
        assert!(var_kind("Zebra", &PRINT) && var_kind("Solid", &PLAIN) && !var_kind("Stripes", &PLAIN));
        let mut lk = crate::creator::PlayerLook::default();
        lk.wardrobe.hidden.insert("pants".into());
        let e = sr1_entries(&lk);
        if on() {
            assert_eq!(e[0].0, BARE);
            assert!(e.iter().any(|(k, v)| k == "sr1:undershirt" && v == "t-shirts|tshirt_black"));
            assert!(!e.iter().any(|(k, _)| k == "sr1:pants"));
        }
    }

    /// Dump the SR2 item data + the mapping of every SR1 store item (needs the SR2 install):
    /// cargo test -p stilwater --bin stilwater wear158_dump -- --ignored --nocapture
    #[test]
    #[ignore]
    fn wear158_dump() {
        use std::fmt::Write;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let Some(db) = db() else { println!("wear158_dump: no SR2 install"); return };
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().unwrap();
        let mut o = String::new();
        for f in [true, false] {
            let _ = writeln!(o, "DEFAULT OUTFIT female={f}:");
            let items = &db.items;
            for w in crate::sr2_wear::default_outfit(&inst, f) {
                let slot = items.iter().find(|i| i.name.eq_ignore_ascii_case(&w.item)).map(|i| i.slot.clone()).unwrap_or_default();
                let _ = writeln!(o, "  {} | slot {} | mesh {} | var {} | {:?}", w.item, slot, w.mesh, w.variant, w.colors);
            }
        }
        let _ = writeln!(o, "POOL {}:", db.pool.len());
        for (n, c) in &db.pool { let _ = writeln!(o, "  {n} {:.2} {:.2} {:.2}", c[0], c[1], c[2]); }
        let _ = writeln!(o, "ITEMS {}:", db.items.len());
        for it in &db.items {
            let g = crate::sr2_creator::gender_of(it);
            let _ = writeln!(o, "  [{}] {} | g {} | wears {:?} | vars {:?} | cols {:?}", it.slot, it.name, g, it.wears.iter().map(|w| w.mesh.as_str()).collect::<Vec<_>>(), it.variants.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), it.default_colors);
        }
        // SR1 store items (retail xtbl) -> mapping
        let sr1 = std::fs::read_to_string(root.join("research/interiors/xtbl/customization_items.xtbl")).unwrap_or_default();
        let cat_slot = [("Pants", "pants"), ("Coat", "coat"), ("Overshirt", "overshirt"), ("Undershirt", "undershirt"), ("Special T-Shirts", "undershirt"), ("Shoes", "shoes"), ("Socks", "socks"), ("Hat", "headwear"), ("Eyewear", "eyewear"), ("Belt", "belts"), ("Underwear", "underwear"), ("Left Wrist", "left wrist"), ("Right Wrist", "right wrist"), ("Ring", "finger left ring"), ("Necklace Low", "necklace low"), ("Medallion", "medallion low"), ("Pendant", "pennant high"), ("Piercing Ear", "piercing left ear lobe")];
        let tag = |s: &str, t: &str| -> Option<String> { let a = s.find(&format!("<{t}>"))? + t.len() + 2; let b = s[a..].find(&format!("</{t}>"))? + a; Some(s[a..b].trim().to_string()) };
        let _ = writeln!(o, "MAP (SR1 slot | item | first material -> SR2):");
        let (mut n, mut guessed) = (0, 0);
        for it in sr1.split("<Customization_Item>").skip(1) {
            let (Some(name), Some(cat)) = (tag(it, "Name"), tag(it, "Category")) else { continue };
            let Some((_, slot)) = cat_slot.iter().find(|(c, _)| *c == cat) else { continue };
            let mats: Vec<String> = it.split("<Variant_Name>").skip(1).filter_map(|r| r.split("</Variant_Name>").next()).map(|s| s.to_string()).collect();
            for (k, m) in mats.iter().enumerate().take(2) {
                let p = map_piece(db, slot, &name, m, true);
                n += 1;
                if p.as_ref().is_none_or(|p| p.score < 0.5) { guessed += 1; }
                let _ = writeln!(o, "  {slot} | {name} | {m} -> {}", p.map_or("NONE".to_string(), |p| format!("[{}] {} | {} | words {}", p.sr2_slot, p.item, p.variant, p.score)));
                if k == 0 && mats.len() > 1 { continue; }
            }
        }
        let _ = writeln!(o, "MAPPED {n}, fallback/none {guessed}");
        let out = root.join("_engine_scratch/s158/wear158_dump.txt");
        std::fs::write(&out, &o).unwrap();
        println!("wear158_dump: {} bytes -> {}", o.len(), out.display());
    }
}
