// SPDX-License-Identifier: Apache-2.0
//! sr2play55: the SR2-mode player character (only used by `sr2_map::WalkMap`, never in SR1 mode).
//! Body = the retail SR2 player build of wear51 (one gender-neutral `cmBod_human` + gender/preset/
//! slider morphs + retail default clothes + preset face/hair/eyes/teeth, skin via
//! player_creation_skin_colors pigment, hair colour via player_creation_hair_color grid), built from
//! an explicit `Sr2Look` (own state, the SR1-mode wear51 globals are not touched). Animation =
//! native SR2 ambient clips (sr_anim::sr2_pose, gml1_* male / gfl1_* female).

use crate::sr2_wear as wear;
use glam::{Mat4, Quat, Vec3};
use sr_anim::sr2_pose::{Sr2Clip, Sr2PedClips, Sr2PedState, Sr2Player};
use sr_formats::sr2_tables::Sr2Install;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, channel};

/// sr2play55: what the SR2 player looks like (the SR2 creator edits this; saved to saves/sr2_player.txt).
#[derive(Clone, Debug, PartialEq, Default)]
pub(crate) struct Sr2Look {
    /// player_presets.xtbl row (face + defaults), e.g. male_white / female_black.
    pub preset: String,
    /// player_creation_skin_colors row ("" = the preset's).
    pub skin: String,
    /// customization_items 'head hair' item ("" = preset hair, "-" = bald).
    pub hair: String,
    /// player_creation_hair_color row ("" = the preset's).
    pub hair_color: String,
    /// facial hair items (None = the preset's).
    pub facial: Option<Vec<String>>,
    /// player_creation Morph_Info name -> value (retail slider units, Nill..Full).
    pub sliders: Vec<(String, f32)>,
    /// worn clothes (item, variant); each replaces the retail default of its slot.
    pub clothes: Vec<(String, String)>,
    /// sr2morph60: 'human eyes' variant (eye colour, "" = the preset's Eye_Variant).
    pub eye: String,
    /// sr2morph60: pcr01 voice 0..5 (MALE_WHITE..FEMALE_LATINO), None = from the preset.
    pub voice: Option<i64>,
}

impl Sr2Look {
    pub(crate) fn default_male() -> Self {
        Sr2Look { preset: "male_white".into(), ..Default::default() }
    }

    pub(crate) fn to_text(&self) -> String {
        let mut s = format!("preset={}\nskin={}\nhair={}\nhair_color={}\n", self.preset, self.skin, self.hair, self.hair_color);
        if let Some(f) = &self.facial { s.push_str(&format!("facial={}\n", f.join(";"))); }
        for (k, v) in &self.sliders { s.push_str(&format!("slider={k}={v:.3}\n")); }
        for (i, v) in &self.clothes { s.push_str(&format!("wear={i}@{v}\n")); }
        if !self.eye.is_empty() { s.push_str(&format!("eye={}\n", self.eye)); } // sr2morph60
        if let Some(v) = self.voice { s.push_str(&format!("voice={v}\n")); }
        s
    }

    pub(crate) fn from_text(t: &str) -> Self {
        let mut l = Sr2Look::default_male();
        for line in t.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "preset" if !v.is_empty() => l.preset = v.into(),
                "skin" => l.skin = v.into(),
                "hair" => l.hair = v.into(),
                "hair_color" => l.hair_color = v.into(),
                "eye" => l.eye = v.into(), // sr2morph60
                "voice" => l.voice = v.parse().ok(),
                "facial" => l.facial = Some(v.split(';').map(str::trim).filter(|x| !x.is_empty()).map(String::from).collect()),
                "slider" => if let Some((n, x)) = v.rsplit_once('=') && let Ok(x) = x.trim().parse() { l.sliders.push((n.trim().into(), x)); },
                "wear" => { let (i, var) = v.split_once('@').unwrap_or((v, "")); if !i.trim().is_empty() { l.clothes.push((i.trim().into(), var.trim().into())); } }
                _ => {}
            }
        }
        l
    }
}

/// sr2play55: saves/sr2_player.txt next to the exe (the SR1 saves folder; SR1 never reads this file).
pub(crate) fn look_path() -> Option<std::path::PathBuf> {
    if let Ok(p) = std::env::var("STILWATER_SR2_LOOK_FILE") && !p.trim().is_empty() { return Some(p.trim().into()); }
    std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("saves").join("sr2_player.txt")))
}

pub(crate) fn load_look() -> Sr2Look {
    if save89_on() && let Some(l) = current89() { return l; } // save89: the running game's own look (in memory, saved in its SR2 save)
    legacy_look89()
}

/// save89: STILWATER_SAVE89 (default ON, =0 old): the SR2 look + cash live in each SR2 save (save_NN.srs / quick.srs
/// player_look text) instead of the GLOBAL saves/sr2_player.txt + sr2_cash87.txt next to the exe (those leaked the last
/// character/clothes/cash into every save and into NEW GAME's creator). The global file is only read as the fallback
/// for old saves without a look (migration, GUESSED) and for runs without a menu (STILWATER_SR2_MAP=1 QA).
pub(crate) fn save89_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(save89_on_raw146); } save89_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn save89_on_raw146() -> bool { std::env::var("STILWATER_SAVE89").map_or(true, |v| v.trim() != "0") }
/// save89: the look of the running SR2 game (= Sr2PlayerChar::set_look's last committed look).
static CUR89: std::sync::Mutex<Option<Sr2Look>> = std::sync::Mutex::new(None);
pub(crate) fn current89() -> Option<Sr2Look> { CUR89.lock().unwrap_or_else(|e| e.into_inner()).clone() }
pub(crate) fn set_current89(l: &Sr2Look) { *CUR89.lock().unwrap_or_else(|e| e.into_inner()) = Some(l.clone()); }
/// save89: the old global file (or the default template when there is none).
pub(crate) fn legacy_look89() -> Sr2Look {
    look_path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| Sr2Look::from_text(&t)).unwrap_or_else(Sr2Look::default_male)
}
/// save89: NEW GAME template = the look the creator showed before any sr2_player.txt existed (retail default male
/// preset male_white with the retail default outfit; GUESSED = retail's first creator look).
pub(crate) fn template89() -> Sr2Look { Sr2Look::default_male() }
/// save89: the save's cash line inside the player_look text ('cash89=N'; Sr2Look::from_text ignores it).
pub(crate) fn cash_from_text89(t: &str) -> Option<i64> { t.lines().find_map(|l| l.trim().strip_prefix("cash89=")).and_then(|v| v.trim().parse().ok()) }

/// fix64: OUTFIT64 (default ON, =0 old) - retail cutscene option 'Player Outfit' (TSSP01-01/-02: "Prison",
/// customization_outfits.xtbl Prison = short sleeve jumpsuit + basic T-shirt + shin high socks) dresses the player for the
/// scene: the look keeps body/face/hair, its worn clothes are dropped (default outfit) and the outfit's items are added.
/// Before: a saved look with e.g. a dirt bike helmet + swat vest showed up in the hospital bed (near-black head/jacket).
pub(crate) fn outfit64_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(outfit64_on_raw146); } outfit64_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn outfit64_on_raw146() -> bool { std::env::var("STILWATER_OUTFIT64").map_or(true, |v| v.trim() != "0") }
pub(crate) fn cutscene_look64(outfit: Option<&str>) -> Sr2Look {
    let mut l = load_look();
    let Some(o) = outfit.map(str::trim).filter(|o| !o.is_empty() && outfit64_on()) else { return l };
    let Some(inst) = Sr2Install::find_default() else { return l };
    let Some(x) = inst.xtbl("customization_outfits").ok() else { return l };
    let Some(r) = x.get(o) else { log::warn!("fix64 outfit64: outfit '{o}' not in customization_outfits"); return l };
    let female = preset(&inst, &l.preset).is_some_and(|p| p.female);
    let def: Vec<String> = wear::default_outfit(&inst, female).iter().map(|w| w.item.to_ascii_lowercase()).collect();
    let mut els = Vec::new();
    wear::texts(r, &mut els, "Content_Element");
    // chmat86e: retail outfit logos (Prison: <Logo>LOG_256x256_Stilcorrect</Logo> <Logo_Color>Black</Logo_Color>) per item
    if crate::sr2_assets::chmat86_on() {
        let mut lg = Vec::new();
        for e in &els {
            if let (Some(it), Some(lo)) = (e.str("Item"), e.str("Logo").filter(|x| !x.trim().is_empty())) {
                lg.push((it.to_ascii_lowercase(), lo.trim().to_string(), e.str("Logo_Color").unwrap_or("White").trim().to_string()));
            }
        }
        log::info!("chmat86 outfit '{o}' logos {lg:?}");
        if let Ok(mut g) = LOGO86.lock() { *g = lg; }
    }
    let dropped = std::mem::take(&mut l.clothes);
    for e in els { if let Some(it) = e.str("Item") && !def.contains(&it.to_ascii_lowercase()) { l.clothes.push((it.to_string(), String::new())); } }
    log::info!("fix64 outfit64: cutscene player outfit '{o}': dropped {dropped:?}, outfit items not in the default outfit {:?} (default {def:?})", l.clothes);
    l
}

/// chmat86e: (item lowercase, logo texture, logo colour name) of the last cutscene outfit (customization_outfits).
static LOGO86: std::sync::Mutex<Vec<(String, String, String)>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn save_look(l: &Sr2Look) -> bool {
    if save89_on() { set_current89(l); log::info!("save89: look kept as the running game's look (saved with the next SR2 save, global sr2_player.txt not written)"); return true; }
    let Some(p) = look_path() else { return false };
    if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); }
    let ok = std::fs::write(&p, l.to_text()).is_ok();
    log::info!("sr2play55: look saved to {} ({ok})", p.display());
    ok
}

/// sr2play55: retail player_presets.xtbl row by name (same reader as wear51 load_preset, explicit name).
pub(crate) fn preset(inst: &Sr2Install, name: &str) -> Option<wear::Preset> {
    let x = inst.xtbl("player_presets").ok()?;
    let r = x.get(name.trim()).or_else(|| x.records().first())?;
    let mut fh = Vec::new();
    wear::texts(r, &mut fh, "Facial_Hair_Element");
    let mut pe = Vec::new();
    wear::texts(r, &mut pe, "Preset_Element");
    Some(wear::Preset {
        name: r.get("Name").unwrap_or("").to_string(),
        female: r.get("Gender").is_some_and(|g| g.eq_ignore_ascii_case("female")),
        hair: r.get("Hair").unwrap_or("").to_string(),
        facial: fh.iter().filter_map(|e| e.str("Hair")).map(|s| s.to_string()).collect(),
        hair_color: r.get("Hair_Color_Primary").unwrap_or("Black").to_string(),
        skin: r.get("Skin_Color").unwrap_or("").to_string(),
        morphs: pe.iter().filter_map(|e| Some((e.str("Morph_Name")?.to_string(), e.f32("Value").unwrap_or(1.0)))).collect(),
        eye_mesh: wear::stem(r.get("Eye_Mesh").unwrap_or("cmEye_humanEyes")),
        eye_variant: r.get("Eye_Variant").unwrap_or("").to_string(),
        teeth_mesh: wear::stem(r.get("Teeth_Mesh").unwrap_or("cmTet_humanTeeth")),
        teeth_variant: r.get("Teeth_Variant").unwrap_or("").to_string(),
    })
}

/// sr2play55: build the SR2 player body for `look` (CPU side; loader thread). Same steps as wear51
/// build_player (full body), but from `look` instead of the SR1-mode wear state.
pub(crate) fn build_body(look: &Sr2Look) -> Option<crate::sr2_peds::CpuBody> {
    use sr_formats::sr2_charmesh::{Sr2ColorPools, sr2_name_crc};
    let t0 = std::time::Instant::now();
    let inst = Sr2Install::find_default()?;
    let items = wear::load_items(&inst);
    if items.is_empty() { return None; }
    let pools = Sr2ColorPools::load(&inst);
    let mut p = preset(&inst, &look.preset)?;
    if !look.skin.is_empty() { p.skin = look.skin.clone(); }
    if !look.hair_color.is_empty() { p.hair_color = look.hair_color.clone(); }
    match look.hair.as_str() { "" => {} "-" => p.hair.clear(), h => p.hair = h.to_string() }
    if let Some(f) = &look.facial { p.facial = f.clone(); }
    if crate::sr2_morph60::on() && !look.eye.is_empty() { p.eye_variant = look.eye.clone(); } // sr2morph60: eye colour
    let mut outfit = wear::player_outfit(&inst, &p);
    if std::env::var("STILWATER_WEAR50_HAIR").is_ok() && !look.hair.is_empty() {
        // player_outfit adds the env hair; the look's hair wins
        outfit.retain(|w| !items.iter().any(|i| i.name.eq_ignore_ascii_case(&w.item) && i.slot.eq_ignore_ascii_case("head hair")) || w.item.eq_ignore_ascii_case(&p.hair));
    }
    for w in &mut outfit { if let Some(it) = items.iter().find(|i| i.name.eq_ignore_ascii_case(&w.item)) { w.slot = it.slot.to_ascii_lowercase(); } }
    if crate::wear158::bare(look) { outfit.retain(|w| !crate::wear158::bare_drops(&w.slot)); } // wear158: SR1 empty slot = empty (no retail default jumpsuit)
    // clothes picks replace their slot (suit <-> shirts/bottoms clash, as wear51 wear())
    for (item, variant) in &look.clothes {
        if item == crate::wear158::BARE { continue; } // wear158 marker
        let Some(it) = items.iter().find(|i| i.name.eq_ignore_ascii_case(item)) else { log::warn!("sr2play55: look item '{item}' not in customization_items"); continue };
        let slot = it.slot.to_ascii_lowercase();
        let body_slots = ["undershirt", "overshirt", "bottoms"];
        let clash = |a: &str| a == slot || (slot == "suit" && body_slots.contains(&a)) || (a == "suit" && body_slots.contains(&slot.as_str()));
        outfit.retain(|w| !clash(&w.slot));
        let (variant, colors) = if crate::sr2_store89::on() { let (v, c, _) = crate::sr2_store89::split_var(variant); (v, c) } else { (variant.clone(), Vec::new()) }; // store89: 'VARIANT|C1;C2;C3|WEAR' from the retail store (colours picked there)
        outfit.push(wear::Worn { item: it.name.clone(), mesh: String::new(), variant, colors, slot });
    }
    if crate::wear158::bare(look) { crate::sr2clothes188::pick_meshes(&mut outfit, &items, &look.clothes, &[]); } // sr2clothes188: chosen wear options
    if crate::sr2_tat90::on() {
        // tat90: try-on strip (store90 tattoo store / QA): clothes over the tattoo regions hidden for this build only
        let lv = crate::sr2_tat90::strip90();
        if lv > 0 { let fem = p.female || look.sliders.iter().any(|(k, v)| k.eq_ignore_ascii_case("body gender") && *v < 0.5); let l = crate::sr2_tat90::strip_outfit(&mut outfit, &items, fem, lv); log::info!("tat90: {l}"); }
        let tats: Vec<&str> = outfit.iter().filter(|w| crate::sr2_tat90::is_tattoo_slot(&w.slot)).map(|w| w.item.as_str()).collect();
        if !tats.is_empty() || lv > 0 { log::info!("tat90: build_body tattoos {tats:?} strip {lv}"); }
    }
    let g = if p.female { "female" } else { "male" };
    let mut morph_w: Vec<(u32, f32)> = vec![(sr2_name_crc(&format!("body gender {g}")), 1.0), (sr2_name_crc(&format!("face gender {g}")), 1.0)];
    if crate::sr2_morph60::on() {
        // sr2morph60: retail 'body gender' slider blends the body continuously (0 female, .5 neutral, 1 male);
        // face gender stays the preset's (pcr01 only moves 'body gender'). No slider = retail default figure value.
        let v = look.sliders.iter().find(|(k, _)| k.eq_ignore_ascii_case("body gender")).map_or_else(|| crate::sr2_morph60::default_gender(p.female), |x| x.1);
        morph_w = vec![(sr2_name_crc(&format!("face gender {g}")), 1.0)];
        for (k, w) in crate::sr2_morph60::gender_weights(v) { if w > 1e-3 { morph_w.push((sr2_name_crc(k), w)); } }
        log::info!("sr2morph60 body gender {v:.2} -> {:?}", crate::sr2_morph60::gender_weights(v));
    }
    // a look slider of the same name (creator race sliders asian/black/white) replaces the preset morph
    for (n, w) in &p.morphs { if !look.sliders.iter().any(|(k, _)| k.eq_ignore_ascii_case(n)) { morph_w.push((sr2_name_crc(n), *w)); } }
    morph_w.extend(slider_weights55(&wear::morph_infos(&inst), &look.sliders));
    struct R { mesh: String, slot: String, obscured: Vec<u32>, materials: Vec<String>, colors: Vec<[f32; 3]>, logo: Option<(String, String)> }
    let logos86 = LOGO86.lock().map(|g| g.clone()).unwrap_or_default(); // chmat86e
    let mut rs: Vec<R> = Vec::new();
    let mut hair_grid: HashMap<String, Vec<String>> = HashMap::new();
    if let Ok(x) = inst.xtbl("player_creation_hair_color") {
        for r in x.records() {
            let mut cs = Vec::new();
            wear::texts(r, &mut cs, "Color");
            if let Some(n) = r.get("Name") { hair_grid.insert(n.to_ascii_lowercase(), cs.iter().map(|c| c.text().to_string()).collect()); }
        }
    }
    let mut missing: Vec<String> = Vec::new();
    for w in &outfit {
        let Some(it) = items.iter().find(|i| i.name.eq_ignore_ascii_case(&w.item)) else { missing.push(format!("item '{}'", w.item)); continue };
        let wm = if !w.mesh.is_empty() { it.wears.iter().find(|m| m.mesh == w.mesh).or_else(|| wear::pick_wear(it)) } else { wear::pick_flags(it, &wear::flags_of(&outfit, &items, &w.item)) };
        let Some(wm) = wm else { continue };
        let var = it.variants.iter().find(|v| v.name.eq_ignore_ascii_case(&w.variant)).or(it.variants.first());
        let mut colors: Vec<[f32; 3]> = Vec::new();
        let wc = if w.colors.is_empty() { it.default_colors.clone() } else { w.colors.clone() };
        let hairy = matches!(it.slot.to_ascii_lowercase().as_str(), "head hair" | "eyebrows" | "eyelashes" | "beard" | "mustache" | "sideburns" | "5 o-clock shadow");
        // hair-type items take the look's hair colour grid when they have no own colours
        let wc = if hairy && w.colors.is_empty() { vec![p.hair_color.clone()] } else { wc };
        for c in &wc {
            if hairy && let Some(g) = hair_grid.get(&c.to_ascii_lowercase()) { colors = g.iter().filter_map(|n| pools.get(n)).collect(); break; }
            match pools.get(c) { Some(r) => colors.push(r), None => missing.push(format!("colour '{c}'")) }
        }
        let logo = logos86.iter().find(|x| x.0.eq_ignore_ascii_case(&it.name)).map(|x| (x.1.clone(), x.2.clone())); // chmat86e
        rs.push(R { mesh: wm.mesh.clone(), slot: it.slot.to_ascii_lowercase(), obscured: wm.obscured.clone(), materials: var.map(|v| v.materials.clone()).unwrap_or_default(), colors, logo });
    }
    let obsc: HashSet<u32> = rs.iter().flat_map(|r| r.obscured.iter().copied()).collect();
    let obsc_head: HashSet<u32> = rs.iter().filter(|r| r.slot == "headwear").flat_map(|r| r.obscured.iter().copied()).collect();
    let bv: HashSet<u32> = wear::body_vids(&inst).into_iter().collect();
    let pig = inst.xtbl("player_creation_skin_colors").ok().and_then(|x| x.get(&p.skin).and_then(|r| r.str("pigment").map(|s| s.to_string())));
    let skin = pig.as_deref().and_then(|n| pools.get(n)).or_else(|| pools.get(&p.skin));
    if skin.is_none() { missing.push(format!("skin '{}'", p.skin)); }
    let mut parts = Vec::new();
    let mut textures = Vec::new();
    let mut log = Vec::new();
    let kb = |v: u16| !obsc.contains(&(v as u32)) && (bv.is_empty() || v == 0 || bv.contains(&(v as u32)));
    let mut body_skin = Vec::new();
    log.push(wear::build_mesh(&inst, "cmbod_human", &morph_w, &kb, &[], &[], skin, &mut parts, &mut textures, &mut body_skin));
    for r in &rs {
        let mine: HashSet<u32> = r.obscured.iter().copied().collect();
        let head = wear::HEAD_SLOTS.contains(&r.slot.as_str());
        let k = |v: u16| v == 0 || mine.contains(&(v as u32)) || !(if head { &obsc_head } else { &obsc }).contains(&(v as u32));
        let n0 = parts.len(); // chmat86e
        log.push(wear::build_mesh(&inst, &r.mesh, &morph_w, &k, &r.materials, &r.colors, None, &mut parts, &mut textures, &mut body_skin));
        if crate::wear158::bare(look) && crate::sr2clothes188::lost_shoes(&r.slot, parts.len() - n0) { log.push(wear::build_mesh(&inst, &r.mesh, &morph_w, &|_| true, &r.materials, &r.colors, None, &mut parts, &mut textures, &mut body_skin)); } // sr2clothes188
        if let Some((lo, cn)) = &r.logo {
            // chmat86e: logo texture + colour into the item's bb-cloth2 decal layer
            let col = pools.get(cn).unwrap_or([1.0; 3]);
            let tex = crate::sr2_assets::texture(&format!("{lo}.tga"), &[]);
            let mut n = 0;
            if tex.is_some() {
                for p in &mut parts[n0..] { for d in &mut p.draws { if let Some(s) = d.sr2.as_mut() && crate::sr2_assets::chmat86_apply_logo(s, &format!("{lo}.tga"), col) { n += 1; } } }
            }
            log::info!("chmat86 logo {lo} colour {cn} {col:?} on {}: texture {} -> {n} draws", r.mesh, tex.as_ref().map_or("NOT FOUND".to_string(), |t| format!("{}x{} {:?}", t.width, t.height, t.format)));
            if tex.is_none() { log::info!("chmat86 logo index matches 'stilcorrect' {:?} 'log_256' {:?}", crate::sr2_assets::chmat86_find("stilcorrect"), crate::sr2_assets::chmat86_find("log_256")); }
            if let Some(t) = tex { textures.push(t); }
        }
    }
    log::info!("sr2play55 body: preset {} female {} skin {} hair '{}' ({}) {} items, {} parts, {:.0} ms; missing {:?}", p.name, p.female, p.skin, p.hair, p.hair_color, rs.len(), parts.len(), t0.elapsed().as_secs_f32() * 1000.0, missing);
    for l in &log { log::info!("sr2play55:   {l}"); }
    if parts.is_empty() { return None; }
    Some(crate::sr2_peds::CpuBody { name: format!("sr2play55_{}", p.name), lods: vec![parts], textures, weight: 1.0, female: Some(p.female), cats: Vec::new(), role: None })
}

/// sr2play55: retail Morph_Info slider -> morph key weights. key weight = (value - Nill) / (Full - Nill);
/// keys named '... +-' are two-sided (one target used both ways, GUESSED from the name + Initial .5 /
/// Nill .5 / Full 1): weight -1..1; other keys 0..1 (body fat -/+ pair). 'body gender' / 'face gender' skipped
/// (gender = preset).
pub(crate) fn slider_weights55(infos: &[(String, Vec<(String, f32, f32)>)], sliders: &[(String, f32)]) -> Vec<(u32, f32)> {
    let mut out = Vec::new();
    for (n, val) in sliders {
        let n = n.to_ascii_lowercase();
        if n.ends_with("gender") { continue; }
        let Some((_, keys)) = infos.iter().find(|(m, _)| *m == n) else { continue };
        for (k, full, nill) in keys {
            let d = full - nill;
            if d.abs() < 1e-6 { continue; }
            let lo = if k.trim_end().ends_with("+-") { -1.0 } else { 0.0 };
            let w = ((val - nill) / d).clamp(lo, 1.0);
            if w.abs() > 1e-3 { out.push((sr_formats::sr2_charmesh::sr2_name_crc(k), w)); }
        }
    }
    out
}

/// sr2play55: SR2 jump / land clips (names VERIFIED in anims.vpp_pc, job 6501 dump: gml1_bs_js_* = from
/// standing, gml1_bs_jr_* = from a run; which one retail picks at what speed is GUESSED: > 2.5 m/s = run).
const JUMP_CLIPS: [&str; 4] = ["gml1_bs_js_jump", "gml1_bs_jr_jump", "gml1_bs_js_land", "gml1_bs_jr_land"];

struct Clips {
    male: Sr2PedClips,
    female: Sr2PedClips,
    /// js_jump, jr_jump, js_land, jr_land
    jump: [Option<Sr2Clip>; 4],
    /// move67: retail start / stop / pivot / crouch / pant / air clips (C67 order)
    loco: Vec<Option<Sr2Clip>>,
}

/// sr2play55: one-shot overlay (jump / land) over the locomotion loop.
#[derive(Clone, Copy, Debug)]
struct OneShot {
    clip: usize,
    t: f32,
}

enum Msg {
    Rig(Box<sr_anim::Rig>, Box<Clips>),
    Body(Option<Box<crate::sr2_peds::CpuBody>>, Sr2Look),
}

fn load_clips(rig: &sr_anim::Rig) -> Clips {
    let mut c = Clips { male: Sr2PedClips::default(), female: Sr2PedClips::default(), jump: Default::default(), loco: Vec::new() };
    if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install()
        && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc"))
    {
        let mut get = |n: &str| v.find(&format!("{n}.anim_pc")).and_then(|e| v.read(e).ok());
        c.male = Sr2PedClips::load(rig, false, &mut get);
        c.female = Sr2PedClips::load(rig, true, &mut get);
        for (i, n) in JUMP_CLIPS.iter().enumerate() {
            if let Some(d) = get(n) && let Ok(k) = Sr2Clip::parse(n, &d, rig) { log::info!("sr2play55: clip {n} {:.2} s", k.duration()); c.jump[i] = Some(k); }
        }
        c.loco = C67.iter().map(|n| get(n).and_then(|d| Sr2Clip::parse(n, &d, rig).ok())).collect(); // move67
        log::info!("move67: loco clips {}/{} loaded", c.loco.iter().filter(|x| x.is_some()).count(), C67.len());
    }
    log::info!("sr2play55: SR2 clips male {:?} female {:?} jump {}", c.male.clips.iter().map(|(k, v)| (*k, v.len(), v.first().map(|c| (c.root_speed * 100.0).round() / 100.0))).collect::<Vec<_>>(), c.female.clips.iter().map(|(k, v)| (*k, v.len())).collect::<Vec<_>>(), c.jump.iter().filter(|j| j.is_some()).count());
    c
}

/// sr2play55: the drawn SR2 player (third person in SR2 walk mode, preview in the SR2 creator).
#[derive(Default)]
pub(crate) struct Sr2PlayerChar {
    rx: Option<Receiver<Msg>>,
    tx_look: Option<std::sync::mpsc::Sender<Sr2Look>>,
    rig: Option<Box<sr_anim::Rig>>,
    clips: Option<Box<Clips>>,
    body: Option<crate::sr2_peds::GpuBody>,
    female: bool,
    pals: Vec<Vec<Mat4>>,
    anim: Option<Sr2Player>,
    /// look requested / look of the drawn body
    want: Option<Sr2Look>,
    built: Option<Sr2Look>,
    building: bool,
    /// facing (radians, 0 = -Z like camera yaw 0 / FollowTarget).
    pub facing: f32,
    pub transform: Mat4,
    air_t: f32,
    was_air: bool,
    shot: Option<OneShot>,
    pub state: Option<Sr2PedState>,
    /// move67: retail locomotion state + C (crouch toggle) tap from the key handler
    pub(crate) l67: Loco67,
    pub(crate) crouch_tap67: bool,
    /// move69: visual step smoothing (last physics feet y, visual offset added to the drawn feet)
    step69: Option<(Vec3, f32)>,
    /// combat70: weapon prop in the player's hand (sr2_gun70)
    pub(crate) gun70: crate::sr2_gun70::Hand70,
}

impl Sr2PlayerChar {
    /// Start the loader thread (rig + clips once, then one body per requested look).
    pub(crate) fn start(&mut self, look: Sr2Look) {
        if self.rx.is_some() { self.set_look(look); return; }
        let (tx, rx) = channel();
        let (tl, rl) = channel::<Sr2Look>();
        self.rx = Some(rx);
        self.tx_look = Some(tl);
        self.set_look(look);
        let _ = std::thread::Builder::new().name("sr2play55".into()).spawn(move || {
            let Some(rig) = crate::sr2_peds::load_rig2() else { log::warn!("sr2play55: no SR2 rig"); return };
            let clips = load_clips(&rig);
            if tx.send(Msg::Rig(Box::new(rig), Box::new(clips))).is_err() { return; }
            while let Ok(mut l) = rl.recv() {
                while let Ok(n) = rl.try_recv() { l = n; } // newest look only
                let b = build_body(&l).map(Box::new);
                if tx.send(Msg::Body(b, l)).is_err() { return; }
            }
        });
    }

    pub(crate) fn set_look(&mut self, look: Sr2Look) {
        if save89_on() { set_current89(&look); } // save89: the player's look = the running game's look
        if self.want.as_ref() == Some(&look) { return; }
        self.want = Some(look.clone());
        if let Some(t) = &self.tx_look { let _ = t.send(look); self.building = true; }
    }

    pub(crate) fn look(&self) -> Option<&Sr2Look> { self.want.as_ref() }
    pub(crate) fn ready(&self) -> bool { self.body.is_some() && self.rig.is_some() }
    pub(crate) fn building(&self) -> bool { self.building }

    fn receive(&mut self, renderer: &mut sr_render::Renderer) {
        let Some(rx) = self.rx.as_ref() else { return };
        while let Ok(m) = rx.try_recv() {
            match m {
                Msg::Rig(r, c) => { self.rig = Some(r); self.clips = Some(c); }
                Msg::Body(b, l) => {
                    if self.want.as_ref() == Some(&l) { self.building = false; }
                    if let Some(b) = b {
                        self.female = b.female.unwrap_or(false);
                        crate::sr2_lip91::body91(&b); // lip91: player face rig (retail cmbod_human_pc_fac targets)
                        if let Some(g) = crate::sr2_peds::upload_body(renderer, *b) {
                            self.pals = g.lods[0].iter().map(|p| vec![Mat4::IDENTITY; p.slots.len()]).collect();
                            self.body = Some(g);
                            self.built = Some(l);
                            log::info!("sr2play55: player body uploaded ({} parts)", self.pals.len());
                        }
                    }
                }
            }
        }
    }

    /// Per frame: pose at `feet`, horizontal speed `speed` m/s, `airborne` = not grounded, `vy` vertical m/s.
    pub(crate) fn update(&mut self, renderer: &mut sr_render::Renderer, feet: Vec3, speed: f32, airborne: bool, vy: f32, dt: f32) {
        self.receive(renderer);
        let feet = self.step69(feet, airborne, dt); // move69: stair steps rise / drop smoothly (drawn body only)
        self.transform = Mat4::from_rotation_translation(Quat::from_rotation_y(self.facing + std::f32::consts::PI), feet);
        let (Some(rig), Some(clips), Some(body)) = (self.rig.as_deref(), self.clips.as_deref(), self.body.as_ref()) else { return };
        let set = if self.female && !clips.female.clips.is_empty() { &clips.female } else { &clips.male };
        let mirror = crate::sr2_peds::mirror51();
        let dt = dt.clamp(0.0, 1.0 / 15.0);
        let air_before67 = self.air_t; // move67
        self.air_t = if airborne { self.air_t + dt } else { 0.0 };
        let run = speed > 2.5;
        let m67 = move67_on();
        // jump: a real jump (rising fast) or a fall longer than 0.15 s (curbs / steps do not trigger it)
        let in_air = airborne && (vy > 2.0 || (self.air_t > 0.15 && !m67)); // move67: a fall uses the air / fall loops, not the jump clip
        if in_air && !matches!(self.shot, Some(OneShot { clip: 0 | 1, .. })) {
            let k = if run { 1 } else { 0 };
            if clips.jump[k].is_some() { self.shot = Some(OneShot { clip: k, t: 0.0 }); }
        }
        if !airborne && self.was_air && (matches!(self.shot, Some(OneShot { clip: 0 | 1, .. })) || (m67 && air_before67 > 0.3)) {
            let k = if run { 3 } else { 2 };
            self.shot = clips.jump[k].as_ref().map(|_| OneShot { clip: k, t: 0.0 });
        }
        self.was_air = airborne;
        let want = crate::sr2_peds::state53(set, self.anim.map_or(0, |a| a.variant as usize), speed);
        self.state = Some(want);
        let pl = self.anim.get_or_insert_with(|| Sr2Player::new(want, 0, 0.0));
        let mut local = pl.advance(set, rig, want, speed, dt);
        if m67 { local = self.pose67(rig, local); } // move67: start/stop/pivot/crouch/pant/air layers
        if let Some(sh) = self.shot.as_mut() && let Some(c) = clips.jump[sh.clip].as_ref() {
            sh.t += dt;
            let d = c.duration().max(0.05);
            let land = sh.clip >= 2;
            // landing: moving cuts it short (run clip takes over after 0.25 s)
            let end = if land && speed > 1.0 { d.min(0.35) } else { d };
            let fade_in = (sh.t / 0.1).min(1.0);
            let fade_out = if land { ((end - sh.t) / 0.15).clamp(0.0, 1.0) } else if m67 { (1.0 - (sh.t - d) / 0.1).clamp(0.0, 1.0) } else { 1.0 }; // move67: take-off clip hands over to the air loop
            let w = fade_in.min(fade_out);
            let pose = c.sample_local_trs(rig, sh.t.min(d * 0.999));
            local = sr_anim::sr2_pose::blend_local(&local, &pose, w);
            if land && sh.t >= end { self.shot = None; }
        } else {
            self.shot = None;
        }
        crate::sr2_move82::set_dt82(dt); // move82
        crate::sr2_move82::set_st83(self.l67.crouched, airborne); // move83
        if let Some(a) = self.anim.as_ref() { crate::sr2_move82::set_base84(match a.state { Sr2PedState::Walk => 1, Sr2PedState::Run => 2, Sr2PedState::Sprint => 3, _ => 0 }, a.phase); } // move84
        if crate::sr2_combat::player_frame57(rig, &mut self.facing, &mut local, speed) { self.transform = Mat4::from_rotation_translation(Quat::from_rotation_y(self.facing + std::f32::consts::PI), feet); } // sr2combat57
        if let Some((l, m)) = crate::sr2_jack77::pose77(&local, self.transform) { // enter87: + on-foot transform (blend-out)
            local = l; self.transform = m; } // jack77: car get-in / jack / get-out / seated clip
        let mut g = sr_anim::sr2_pose::global_from_local(rig, &local);
        crate::sr2_gun70::aim81(rig, &mut g, self.transform, mirror); // aim81: upper body turns the held barrel onto the crosshair
        if crate::sr2_move82::log84() { crate::sr2_move82::slip84(rig, &g, self.transform, mirror, dt, crate::sr2_move82::vel84(), self.facing); } // move84 QA
        self.gun70.update(renderer, rig, &g, self.transform, mirror); // combat70
        let skin = if mirror { sr_anim::sr2_pose::skin_matrices_mirror_x(rig, &g) } else { sr_anim::sr2_pose::skin_matrices(rig, &g) };
        for (pal, p) in self.pals.iter_mut().zip(&body.lods[0]) {
            for (m, &b) in pal.iter_mut().zip(&p.slots) { *m = skin.get(b as usize).copied().unwrap_or(Mat4::IDENTITY); }
        }
    }

    /// move69: the walker steps up / snaps down a stair riser in one physics step (0.1-0.45 m pop). Retail SR2 bodies
    /// glide up stairs, so the drawn feet keep the pop as an offset that decays (tau STEP_TAU69). Continuous motion
    /// (slopes, jumps, falls) never exceeds the per-frame threshold and is drawn as is. Threshold / tau GUESSED.
    /// STILWATER_STEP69=0 = old (drawn at the physics feet).
    fn step69(&mut self, feet: Vec3, airborne: bool, dt: f32) -> Vec3 {
        if !step69_on() || dt <= 0.0 { self.step69 = None; return feet; }
        let (prev, mut off) = self.step69.unwrap_or((feet, 0.0));
        let dy = feet.y - prev.y;
        let dh = Vec3::new(feet.x - prev.x, 0.0, feet.z - prev.z).length();
        // a slope of up to 50 deg (CharacterConfig max_slope_deg) is continuous motion, not a step
        let min = STEP_MIN69.max(dh * 1.2);
        if dy.abs() >= 0.6 || dh > 2.0 { off = 0.0; } else if !airborne && dy.abs() > min { off -= dy; }
        off *= (-dt / STEP_TAU69).exp();
        off = off.clamp(-0.5, 0.5);
        self.step69 = Some((feet, off));
        Vec3::new(feet.x, feet.y + off, feet.z)
    }

    pub(crate) fn shot_name(&self) -> Option<&'static str> { self.shot.map(|s| JUMP_CLIPS[s.clip]) }

    /// Instances of the posed body.
    pub(crate) fn push<'a>(&'a self, out: &mut Vec<sr_render::EntityInstance<'a>>) {
        let Some(body) = self.body.as_ref() else { return };
        for (p, pal) in body.lods[0].iter().zip(&self.pals) {
            out.push(sr_render::EntityInstance { model: &p.model, transform: self.transform, palette: Some(pal), paint: [1.0; 3] });
        }
        self.gun70.push(out); // combat70
    }

    /// Root speed of the clip for `state` (m/s), for the movement speeds.
    pub(crate) fn root_speed(&self, s: Sr2PedState) -> Option<f32> {
        let c = self.clips.as_deref()?;
        let set = if self.female && !c.female.clips.is_empty() { &c.female } else { &c.male };
        set.get(s, 0).map(|k| k.root_speed).filter(|v| *v > 0.3)
    }

    /// pose90: creator preview body posed by sr2_pose90 (retail stand / walk-style / taunt previews) with no locomotion,
    /// combat or gun layers (a frozen sr2_combat stance drew the fists-up READY loop in the creator). False = not ready.
    pub(crate) fn update_pose90(&mut self, renderer: &mut sr_render::Renderer, feet: Vec3, dt: f32) -> bool {
        self.receive(renderer);
        let (Some(rig), Some(body)) = (self.rig.as_deref(), self.body.as_ref()) else { return false };
        let Some(mut local) = crate::sr2_pose90::pose90(rig, self.female, dt) else { return false };
        crate::sr2_lip91::face_pose91(rig, &mut local); // lip91: retail lipsync face bones while a creator voice sample plays
        self.transform = Mat4::from_rotation_translation(Quat::from_rotation_y(self.facing + std::f32::consts::PI), feet);
        let mirror = crate::sr2_peds::mirror51();
        let g = sr_anim::sr2_pose::global_from_local(rig, &local);
        self.gun70.update(renderer, rig, &g, self.transform, mirror);
        let skin = if mirror { sr_anim::sr2_pose::skin_matrices_mirror_x(rig, &g) } else { sr_anim::sr2_pose::skin_matrices(rig, &g) };
        for (pal, p) in self.pals.iter_mut().zip(&body.lods[0]) {
            for (m, &b) in pal.iter_mut().zip(&p.slots) { *m = skin.get(b as usize).copied().unwrap_or(Mat4::IDENTITY); }
        }
        if crate::sr2_lip91::on() { let models: Vec<&sr_render::GpuModel> = body.lods[0].iter().map(|p| &p.model).collect(); crate::sr2_lip91::frame91(renderer, &models, dt); } // lip91
        true
    }

    /// pose94: body while a retail store screen is open = retail customization state loop + 'Choose' actions (sr2_pose94),
    /// no locomotion / move67 / combat layers (the old speed-0 update left the walk pose frozen). False = clips not ready.
    pub(crate) fn update_pose94(&mut self, renderer: &mut sr_render::Renderer, feet: Vec3, dt: f32) -> bool {
        self.receive(renderer);
        let (Some(rig), Some(body)) = (self.rig.as_deref(), self.body.as_ref()) else { return false };
        let Some(local) = crate::sr2_pose94::pose94(rig, self.female, dt) else { return false };
        self.transform = Mat4::from_rotation_translation(Quat::from_rotation_y(self.facing + std::f32::consts::PI), feet);
        let mirror = crate::sr2_peds::mirror51();
        let g = sr_anim::sr2_pose::global_from_local(rig, &local);
        self.gun70.update(renderer, rig, &g, self.transform, mirror);
        let skin = if mirror { sr_anim::sr2_pose::skin_matrices_mirror_x(rig, &g) } else { sr_anim::sr2_pose::skin_matrices(rig, &g) };
        for (pal, p) in self.pals.iter_mut().zip(&body.lods[0]) {
            for (m, &b) in pal.iter_mut().zip(&p.slots) { *m = skin.get(b as usize).copied().unwrap_or(Mat4::IDENTITY); }
        }
        true
    }
}

// ------------------------------------------------------------------------------------------------
// move67: SR2 on-foot locomotion like retail (STILWATER_MOVE67, =0 = old sr2play55 velocity model).
// VERIFIED retail data (common.vpp_pc / anims.vpp_pc, job 7980/7981, docs/agent_notes/move67.md):
//  * human_transition.xtbl: stand->run 'stand to run', stand->walk 'stand to walk', run->stand 'run to stop',
//    walk->stand 'Walk to Stand', sprint->stand 'Skid to Stop', stand<->crouch, stand<->pant; anim_actions
//    'Walk 180' / 'Jog 180' (Blocking). Clips (anims.vpp_pc): gml1_bs_sd_torun 0.70 s 3.10 m, sd_towlk 0.57 s 0.61 m,
//    jog_to_sd 1.20 s 0.74 m, walk_to_sd 1.90 s 0.67 m, skid 1.30 s 1.25 m, run_trn 0.70 s 180 deg 0.20 m,
//    walk_trn 1.20 s 180 deg, skid_trn 0.63 s 180 deg 0.30 m, ch_walk 1.46 m/s (header root motion).
//  * metered_sprint.xtbl 'Single Player': UseTime 10000 ms, RechargeTime 9000 ms, DelayTime 2000 ms, PantPercentage 0.25.
// GUESSED: how the root distance is spread over the clip (here: linear ramp whose length makes the covered
//  distance equal the clip's root distance), turn rate while moving (12 rad/s, unchanged), pivot velocity
//  profile, pant rule (stand still with the meter < PantPercentage), sprint lock until Shift is released,
//  no air control beyond the take-off velocity, crouch keeps the standing capsule.
pub(crate) fn move67_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MOVE67").map_or(true, |v| v.trim() != "0") /* move69: default ON (verified jobs 8140-8142 on the tss01 user path), =0 = old */)
}
/// move69: drawn-body stair smoothing (sr2_player step69). Per-frame feet jump above STEP_MIN69 m counts as a step.
const STEP_MIN69: f32 = 0.06;
const STEP_TAU69: f32 = 0.08;
pub(crate) fn step69_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STEP69").map_or(true, |v| v.trim() != "0"))
}
/// move67: sprint meter for the HUD (0..1, bits of f32; 1.0 = full). Written by Loco67 every frame.
/// trainer184: sprint meter for the QA log.
pub(crate) fn meter184() -> f32 { f32::from_bits(METER67.load(std::sync::atomic::Ordering::Relaxed)) }
static METER67: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);
static SPRINTING67: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// move67: (meter 0..1, sprinting now) when MOVE67 drives the player, else None.
pub(crate) fn sprint_meter67() -> Option<(f32, bool)> {
    move67_on().then(|| (f32::from_bits(METER67.load(std::sync::atomic::Ordering::Relaxed)), SPRINTING67.load(std::sync::atomic::Ordering::Relaxed)))
}
/// Retail SP metered sprint (metered_sprint.xtbl, VERIFIED).
const SPRINT_USE67: f32 = 10.0;
const SPRINT_RECHARGE67: f32 = 9.0;
const SPRINT_DELAY67: f32 = 2.0;
const PANT_PCT67: f32 = 0.25;
/// Turn toward the input while moving (rad/s exp rate, GUESSED, = old sr2play55 value).
const TURN67: f32 = 12.0;
/// Gait change acceleration (m/s2, GUESSED).
const ACCEL67: f32 = 30.0;

/// move67 clips (index into Clips::loco).
const C67: [&str; 21] = [
    "gml1_bs_sd_torun", "gml1_bs_sd_towlk", "gml1_bs_jog_to_sd", "gml1_bs_walk_to_sd", "gml1_bs_skid", // 0..4
    "gml1_bs_run_trn", "gml1_bs_walk_trn", "gml1_bs_skid_trn", // 5..7
    "gml1_bs_ch", "gml1_bs_ch_walk", "gml1_bs_sd_to_ch", "gml1_bs_ch_to_sd", // 8..11
    "gml1_bs_sd_topt", "gml1_bs_pt", "gml1_bs_pt_to_sd", // 12..14
    "gml1_bs_js_air", "gml1_bs_jr_air", "gml1_bs_fl", "gml1_bs_js_to_fl", "gml1_bs_jr_to_fl", "gml1_bs_sd_trn", // 15..20
];
const K_TORUN: usize = 0; const K_TOWLK: usize = 1; const K_JOGSTOP: usize = 2; const K_WALKSTOP: usize = 3; const K_SKID: usize = 4;
const K_RUNTRN: usize = 5; const K_WALKTRN: usize = 6; const K_SKIDTRN: usize = 7;
const K_CH: usize = 8; const K_CHWALK: usize = 9; const K_SDTOCH: usize = 10; const K_CHTOSD: usize = 11;
const K_TOPT: usize = 12; const K_PT: usize = 13; const K_PTTOSD: usize = 14;
const K_JSAIR: usize = 15; const K_JRAIR: usize = 16; const K_FL: usize = 17;

/// move67: per-frame input.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct In67 {
    /// wanted move direction (world, unit or zero)
    pub dir: Vec3,
    pub walk: bool,
    pub sprint: bool,
    pub crouch_tap: bool,
    pub jump: bool,
    pub grounded: bool,
    /// current horizontal velocity of the walker
    pub vel: Vec3,
}
/// move67: per-frame output: horizontal velocity the walker should have, jump request.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Out67 {
    pub vel: Vec3,
    pub jump: bool,
    pub crouched: bool,
    pub sprinting: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Default)]
enum Ph67 {
    #[default]
    Idle,
    /// start clip: t, ramp time, target speed
    Start { t: f32, ta: f32 },
    Move,
    /// stop clip: t, ramp time, start speed, direction
    Stop { t: f32, ta: f32, v0: f32, dir: Vec3 },
    /// 180 pivot: t, duration, from dir, to dir, start speed, from facing, turn (signed rad)
    Pivot { t: f32, d: f32, from: Vec3, to: Vec3, v0: f32, f0: f32, turn: f32 },
}
/// move67: a one-shot clip layered over the loop (blend in 0.1 s, out 0.15 s, or cut).
#[derive(Clone, Copy, Debug)]
struct Shot67 { k: usize, t: f32, cut: Option<f32> }
#[derive(Clone, Debug, Default)]
pub(crate) struct Loco67 {
    ph: Ph67,
    pub crouched: bool,
    meter: f32,
    since_sprint: f32,
    locked: bool,
    pub sprinting: bool,
    pant: bool,
    shot: Option<Shot67>,
    /// loop override (crouch / pant / air / fall): clip, phase 0..1, weight
    lp: Option<(usize, f32)>,
    lp_w: f32,
    lp_want: Option<usize>,
    speed: f32,
    log_t: f32,
    started: bool,
    /// move69: Space held last frame (a jump needs a fresh press, no bunny hop while held; GUESSED)
    jump_held: bool,
    /// world70: sprint toggle state (tweak 'sprint_mode' = Toggle) + Shift held last frame
    tog70: bool,
    sprint_prev70: bool,
}
/// world70: tweak70 value, or the retail default `def` when the row is not in the registry.
pub(crate) fn tw70(key: &str, def: f32) -> f32 { crate::tweak70::index(key).map_or(def, crate::tweak70::get) }
fn smooth67(x: f32) -> f32 { let x = x.clamp(0.0, 1.0); x * x * (3.0 - 2.0 * x) }
fn wrap67(a: f32) -> f32 { (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI }
/// facing (0 = -Z) -> unit direction
fn fdir67(f: f32) -> Vec3 { Vec3::new(-f.sin(), 0.0, -f.cos()) }
fn dirf67(d: Vec3) -> f32 { (-d.x).atan2(-d.z) }

impl Sr2PlayerChar {
    fn clip67(&self, k: usize) -> Option<&Sr2Clip> { self.clips.as_deref().and_then(|c| c.loco.get(k)).and_then(|c| c.as_ref()) }
    /// (duration, root distance) of a move67 clip, with fallbacks when the clip did not load.
    fn dd67(&self, k: usize, fallback: (f32, f32)) -> (f32, f32) {
        self.clip67(k).map(|c| { let t = c.anim.root_motion_translation; (c.duration().max(0.05), (t.x * t.x + t.z * t.z).sqrt()) }).unwrap_or(fallback)
    }
    fn speed67(&self, s: Sr2PedState, fallback: f32) -> f32 { self.root_speed(s).unwrap_or(fallback) }
    fn shot67(&mut self, k: usize) { if self.clip67(k).is_some() { self.l67.shot = Some(Shot67 { k, t: 0.0, cut: None }); } }
    fn cut67(&mut self) { if let Some(s) = self.l67.shot.as_mut() && s.cut.is_none() { s.cut = Some(s.t); } }

    /// move67: retail-like locomotion step. Updates facing / anim layers, returns the walker velocity.
    pub(crate) fn loco67(&mut self, i: &In67, dt: f32) -> Out67 {
        if !self.l67.started { self.l67.started = true; self.l67.meter = 1.0; }
        // world70: CONTROLS tweaks - Movement Speed (x walk/jog/sprint/crouch, GUESSED knob, 1.0 = retail clip root speeds)
        let mv = tw70("move_speed", 1.0).clamp(0.25, 3.0);
        let walk_v = self.speed67(Sr2PedState::Walk, 1.1) * mv;
        let jog_v = self.speed67(Sr2PedState::Run, 4.72) * mv;
        let sprint_v = self.speed67(Sr2PedState::Sprint, 9.94) * mv;
        let ch_v = self.clip67(K_CHWALK).map(|c| c.root_speed).filter(|v| *v > 0.3).unwrap_or(1.46) * mv;
        let wish = Vec3::new(i.dir.x, 0.0, i.dir.z).normalize_or_zero();
        let has = wish.length_squared() > 0.5;
        // world70: Sprint Mode Toggle: a Shift press starts sprinting, stopping / crouching / an empty meter / another press ends it
        let mut i_ = *i;
        if tw70("sprint_mode", 0.0) >= 0.5 {
            let press = i.sprint && !self.l67.sprint_prev70;
            if press { self.l67.tog70 = !self.l67.tog70; }
            if !has || self.l67.crouched && !press || self.l67.locked { self.l67.tog70 = false; }
            i_.sprint = self.l67.tog70;
        } else { self.l67.tog70 = false; }
        self.l67.sprint_prev70 = i.sprint;
        // move82: gun ready (fire / RMB / reload) -> strafe: body faces the aim, move in any input direction, no sprint (retail GML1 has no sprint-ready state)
        let aim82 = if crate::sr2_move82::on() && i.grounded && (!self.l67.crouched || crate::sr2_move82::on83()) { crate::sr2_gun70::aim_yaw82() } else { None }; // move83: + crouched (crouch walk ready strafe)
        if aim82.is_some() { i_.sprint = false; self.l67.tog70 = false; }
        let i = &i_;
        // crouch toggle (retail PC C = 'Crouch Toggle'): only on the ground, not while sprinting
        let tap = i.crouch_tap || std::mem::take(&mut self.crouch_tap67);
        if tap && i.grounded {
            self.l67.crouched = !self.l67.crouched;
            self.shot67(if self.l67.crouched { K_SDTOCH } else { K_CHTOSD });
            self.l67.pant = false;
        }
        if self.l67.crouched && (i.sprint && has || i.jump) { self.l67.crouched = false; self.shot67(K_CHTOSD); }
        // metered sprint
        if crate::app::trainer184::sprint2() { self.l67.meter = 1.0; self.l67.locked = false; } // trainer184
        let want_sprint = i.sprint && has && !self.l67.crouched && !i.walk;
        if !i.sprint { self.l67.locked = false; }
        let sprinting = want_sprint && !self.l67.locked && self.l67.meter > 0.0 && i.grounded;
        if sprinting {
            if tw70("sprint_inf", 0.0) < 0.5 { self.l67.meter = (self.l67.meter - dt / SPRINT_USE67).max(0.0); } // world70: Unlimited Sprint
            self.l67.since_sprint = 0.0;
            if self.l67.meter <= 0.0 { self.l67.locked = true; }
        } else {
            self.l67.since_sprint += dt;
            if self.l67.since_sprint > SPRINT_DELAY67 { self.l67.meter = (self.l67.meter + dt / SPRINT_RECHARGE67).min(1.0); }
        }
        self.l67.sprinting = sprinting;
        METER67.store(self.l67.meter.to_bits(), std::sync::atomic::Ordering::Relaxed);
        SPRINTING67.store(sprinting, std::sync::atomic::Ordering::Relaxed);
        let target = if self.l67.crouched { ch_v } else if i.walk { walk_v } else if sprinting { sprint_v } else { jog_v };
        let cur = Vec3::new(i.vel.x, 0.0, i.vel.z);
        let mut out = Out67 { vel: cur, jump: false, crouched: self.l67.crouched, sprinting };
        if !i.grounded {
            self.l67.jump_held = i.jump; // move69
            // air: keep the take-off velocity (GUESSED: no air steering), anims below
            self.l67.ph = if has { Ph67::Move } else { Ph67::Idle };
            self.l67.speed = cur.length();
            self.air_layer67(i, dt);
            self.finish67(dt);
            return out;
        }
        let jump_press = i.jump && !std::mem::replace(&mut self.l67.jump_held, i.jump); // move69
        if jump_press && !self.l67.crouched { out.jump = true; self.cut67(); }
        if let Some(ay) = aim82 { return self.strafe82(wish, has, ay, target, cur, out, dt); } // move82
        let face = fdir67(self.facing);
        let ph = self.l67.ph;
        let mut speed = self.l67.speed;
        let mut vdir = face;
        match ph {
            Ph67::Idle => {
                speed = 0.0;
                if has {
                    self.l67.pant = false;
                    if self.l67.crouched || wish.dot(face) < 0.3 {
                        // move69: user c69_2 'pressed W and went the opposite way': the start clip ran along the OLD facing
                        // (body still facing the camera) at jog speed, then Move saw the input behind it and played a 180
                        // pivot that kept the backwards velocity. Input away from the body now turns in place first (Move,
                        // speed held at 0 until aligned), then accelerates. Retail plays 'stand Turn' anims here (GUESSED).
                        self.l67.ph = Ph67::Move;
                    } else {
                        let k = if i.walk { K_TOWLK } else { K_TORUN };
                        let v = if i.walk { walk_v } else { jog_v };
                        let (d, dist) = self.dd67(k, (0.3, 0.0));
                        let ta = (2.0 * (d - dist / v.max(0.1))).clamp(0.03, d);
                        self.shot67(k);
                        self.l67.ph = Ph67::Start { t: 0.0, ta };
                    }
                }
            }
            Ph67::Start { t, ta } => {
                let t = t + dt;
                if !has { self.cut67(); self.l67.ph = Ph67::Move; } else {
                    speed = target * (t / ta).min(1.0);
                    let sd = self.l67.shot.map_or(0.0, |s| self.clip67(s.k).map_or(0.0, |c| c.duration()));
                    let back = wish.dot(face) < 0.5 && t > 0.15;
                    if back { speed *= wish.dot(face).max(0.0); } // move69: input swung away mid-start: no backwards jog into Move/pivot
                    self.l67.ph = if t >= sd || back { if back { self.cut67(); } Ph67::Move } else { Ph67::Start { t, ta } };
                }
            }
            Ph67::Stop { t, ta, v0, dir } => {
                let t = t + dt;
                vdir = dir;
                speed = v0 * (1.0 - t / ta).max(0.0);
                if has {
                    self.cut67();
                    self.l67.ph = if speed < 0.3 { Ph67::Idle } else { Ph67::Move };
                } else {
                    let sd = self.l67.shot.map_or(0.0, |s| self.clip67(s.k).map_or(0.0, |c| c.duration()));
                    self.l67.ph = if t >= ta && t >= sd { Ph67::Idle } else { Ph67::Stop { t, ta, v0, dir } };
                }
            }
            Ph67::Pivot { t, d, from, to, v0, f0, turn } => {
                let t = t + dt;
                let s = smooth67(t / d);
                let v = from * v0 * (1.0 - s) + to * target * s;
                speed = v.length();
                vdir = v.try_normalize().unwrap_or(to);
                self.facing = f0 + turn * s;
                self.l67.ph = if t >= d { self.facing = dirf67(to); Ph67::Move } else { Ph67::Pivot { t, d, from, to, v0, f0, turn } };
                if !has && t > d * 0.5 { self.l67.ph = Ph67::Move; }
            }
            Ph67::Move => {}
        }
        if self.l67.ph == Ph67::Move {
            speed = speed.min(cur.length() + 1.0); // move67: blocked by a wall -> do not keep a phantom jog speed
            if !has {
                if self.l67.crouched || speed < 0.6 {
                    speed = (speed - ACCEL67 * dt).max(0.0);
                    if speed <= 0.0 { self.l67.ph = Ph67::Idle; }
                } else {
                    let (k, fb) = if speed > (jog_v + sprint_v) * 0.5 { (K_SKID, (1.3, 1.25)) } else if speed > (walk_v + jog_v) * 0.5 { (K_JOGSTOP, (1.2, 0.74)) } else { (K_WALKSTOP, (1.9, 0.67)) };
                    let (_, dist) = self.dd67(k, fb);
                    let ta = (2.0 * dist / speed.max(0.1)).clamp(0.05, 2.0);
                    self.shot67(k);
                    self.l67.ph = Ph67::Stop { t: 0.0, ta, v0: speed, dir: face };
                }
            } else if wish.dot(face) < -0.7 && speed > walk_v * 0.8 && !self.l67.crouched {
                // retail 'Walk 180' / 'Jog 180' / skid turn
                let k = if speed > (jog_v + sprint_v) * 0.5 { K_SKIDTRN } else if speed > (walk_v + jog_v) * 0.5 { K_RUNTRN } else { K_WALKTRN };
                let (d, _) = self.dd67(k, (0.7, 0.2));
                let side = face.cross(wish).y; // > 0: wish is to the left
                let turn = wrap67(dirf67(wish) - self.facing);
                let turn = if turn.abs() > 3.0 { if side >= 0.0 { turn.abs() } else { -turn.abs() } } else { turn };
                self.shot67(k);
                self.l67.ph = Ph67::Pivot { t: 0.0, d, from: face, to: wish, v0: speed, f0: self.facing, turn };
                vdir = face;
            } else {
                // follow the input: turn the body, move along the facing (no side slide), gait changes with ACCEL67
                let want = dirf67(wish);
                self.facing += wrap67(want - self.facing) * (1.0 - (-TURN67 * dt).exp());
                vdir = fdir67(self.facing);
                if wish.dot(vdir) < 0.3 && speed < walk_v.max(1.5) {
                    speed = (speed - ACCEL67 * dt).max(0.0); // move69: turning in place toward the input - never walk away from it
                } else {
                speed = if speed < target { (speed + ACCEL67 * dt).min(target) } else { (speed - ACCEL67 * dt).max(target) };
                }
            }
        } else if let Ph67::Start { .. } = self.l67.ph {
            let want = dirf67(wish);
            self.facing += wrap67(want - self.facing) * (1.0 - (-TURN67 * 1.5 * dt).exp());
            vdir = fdir67(self.facing);
        }
        self.l67.speed = speed;
        out.vel = vdir * speed;
        // loops: crouch idle / walk, pant
        let tired = self.l67.meter < PANT_PCT67 && !sprinting;
        if self.l67.ph == Ph67::Idle && tired && !self.l67.crouched && !self.l67.pant { self.l67.pant = true; self.shot67(K_TOPT); }
        if self.l67.pant && (!tired || has || self.l67.crouched) { self.l67.pant = false; if !has { self.shot67(K_PTTOSD); } }
        self.l67.lp_want = if self.l67.crouched { Some(if speed > 0.3 { K_CHWALK } else { K_CH }) } else if self.l67.pant { Some(K_PT) } else { None };
        self.finish67(dt);
        out
    }

    /// move82: strafe while the gun is ready. Velocity follows the input (any direction, ACCEL67), the body faces the aim yaw
    /// (sr2_gun70 pose70 also turns it), start / stop / pivot one-shots fade out. Leaving the ready state hands over to Move.
    fn strafe82(&mut self, wish: Vec3, has: bool, ay: f32, target: f32, cur: Vec3, mut out: Out67, dt: f32) -> Out67 {
        self.cut67();
        self.facing = ay;
        let goal = if has { wish * target } else { Vec3::ZERO };
        let d = goal - cur;
        let step = ACCEL67 * dt;
        let v = if d.length() <= step { goal } else { cur + d.normalize() * step };
        self.l67.speed = v.length();
        self.l67.ph = if has || self.l67.speed > 0.05 { Ph67::Move } else { Ph67::Idle };
        self.l67.pant = false;
        self.l67.lp_want = if self.l67.crouched { Some(if self.l67.speed > 0.3 { K_CHWALK } else { K_CH }) } else { None }; // move83: crouched base under the ready pose
        out.vel = v;
        out.sprinting = false;
        self.finish67(dt);
        out
    }

    fn air_layer67(&mut self, i: &In67, _dt: f32) {
        let run = Vec3::new(i.vel.x, 0.0, i.vel.z).length() > 2.5;
        self.l67.lp_want = Some(if self.air_t > 0.6 && i.vel.y < -4.0 { K_FL } else if run { K_JRAIR } else { K_JSAIR });
        self.l67.crouched = false;
        self.l67.pant = false;
    }

    fn finish67(&mut self, dt: f32) {
        // shot clock
        if let Some(s) = self.l67.shot.as_mut() { s.t += dt; }
        if let Some(s) = self.l67.shot {
            let d = self.clip67(s.k).map_or(0.0, |c| c.duration());
            if s.t >= d || s.cut.is_some_and(|c| s.t - c > 0.15) { self.l67.shot = None; }
        }
        // loop layer
        match (self.l67.lp_want, self.l67.lp) {
            (Some(k), Some((c, _))) if k != c => { if self.l67.lp_w < 0.05 { self.l67.lp = Some((k, 0.0)); } else { self.l67.lp = Some((k, 0.0)); self.l67.lp_w = self.l67.lp_w.min(0.6); } }
            (Some(k), None) => self.l67.lp = Some((k, 0.0)),
            _ => {}
        }
        let goal = if self.l67.lp_want.is_some() { 1.0 } else { 0.0 };
        let rate = dt / 0.2;
        self.l67.lp_w = if goal > self.l67.lp_w { (self.l67.lp_w + rate).min(1.0) } else { (self.l67.lp_w - rate).max(0.0) };
        if self.l67.lp_w <= 0.0 && self.l67.lp_want.is_none() { self.l67.lp = None; }
        if let Some((k, ph)) = self.l67.lp {
            let (d, rs) = self.clip67(k).map_or((1.0, 0.0), |c| (c.duration().max(0.05), c.root_speed));
            let rate = if k == K_CHWALK && rs > 0.1 { (self.l67.speed / rs).clamp(0.3, 2.0) } else { 1.0 };
            self.l67.lp = Some((k, (ph + dt * rate / d).rem_euclid(1.0)));
        }
        // diag log (QA runs)
        self.l67.log_t += dt;
        if self.l67.log_t >= 0.1 && std::env::var_os("STILWATER_QA_LIVE").is_some() {
            self.l67.log_t = 0.0;
            log::info!("move67 loco: ph {:?} speed {:.2} facing {:.0} crouch {} sprint {} meter {:.2} pant {} shot {:?} loop {:?} w {:.2} step69 {:.3}", match self.l67.ph { Ph67::Idle => "idle", Ph67::Start { .. } => "start", Ph67::Move => "move", Ph67::Stop { .. } => "stop", Ph67::Pivot { .. } => "pivot" }, self.l67.speed, self.facing.to_degrees(), self.l67.crouched, self.l67.sprinting, self.l67.meter, self.l67.pant, self.l67.shot.map(|s| (C67[s.k], (s.t * 100.0).round() / 100.0)), self.l67.lp.map(|l| C67[l.0]), self.l67.lp_w, self.step69.map_or(0.0, |s| s.1));
        }
    }

    /// move67: blend the loop override and the one-shot over the base locomotion pose.
    fn pose67(&self, rig: &sr_anim::Rig, mut local: Vec<(Quat, Vec3)>) -> Vec<(Quat, Vec3)> {
        if let Some((k, ph)) = self.l67.lp && self.l67.lp_w > 0.0 && let Some(c) = self.clip67(k) {
            let p = c.sample_local_trs(rig, ph * c.duration());
            local = sr_anim::sr2_pose::blend_local(&local, &p, smooth67(self.l67.lp_w));
        }
        if let Some(s) = self.l67.shot && let Some(c) = self.clip67(s.k) {
            let d = c.duration().max(0.05);
            let w_in = (s.t / 0.1).min(1.0);
            let w_out = ((d - s.t) / 0.15).clamp(0.0, 1.0);
            let w_cut = s.cut.map_or(1.0, |c0| (1.0 - (s.t - c0) / 0.15).clamp(0.0, 1.0));
            let w = w_in.min(w_out).min(w_cut);
            if w > 0.0 {
                let p = c.sample_local_trs(rig, s.t.min(d * 0.999));
                local = sr_anim::sr2_pose::blend_local(&local, &p, smooth67(w));
            }
        }
        local
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sr2play55_look_round_trip() {
        let l = Sr2Look { preset: "female_black".into(), skin: "Light 3".into(), hair: "-".into(), hair_color: "Auburn".into(), facial: Some(vec!["a".into(), "b".into()]), sliders: vec![("body fat".into(), 0.25)], clothes: vec![("Track pants".into(), "track B".into())], eye: "blue".into(), voice: Some(4) }; // sr2morph60
        assert_eq!(Sr2Look::from_text(&l.to_text()), l);
    }

    /// sr2play55: list SR2 anims (jump / player sets) and build the default body. Needs the SR2 install.
    #[test]
    #[ignore = "requires the retail SR2 PC install"]
    fn sr2play55_dump() {
        let _ = env_logger::try_init();
        let dir = sr_formats::sr2_vpp::find_sr2_install().expect("SR2 install");
        let v = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).expect("anims");
        let mut by_prefix: std::collections::BTreeMap<String, usize> = Default::default();
        let mut hits = Vec::new();
        for e in &v.entries {
            let n = e.name.to_ascii_lowercase();
            *by_prefix.entry(n.split('_').next().unwrap_or("").to_string()).or_default() += 1;
            if n.contains("jump") || n.contains("land") || n.starts_with("pml") || n.starts_with("pfl") || n.contains("_fall") { hits.push(n); }
        }
        eprintln!("sr2play55 anims {} entries; prefixes {:?}", v.entries.len(), by_prefix.iter().filter(|(_, c)| **c > 20).collect::<Vec<_>>());
        hits.sort();
        eprintln!("sr2play55 jump/land/player clips ({}): {}", hits.len(), hits.iter().take(400).cloned().collect::<Vec<_>>().join(" "));
        let b = build_body(&Sr2Look::default_male()).expect("body");
        eprintln!("sr2play55 body {} parts {}", b.name, b.lods[0].len());
    }
    /// move67: retail evidence dump: sr2_pc.exe copy, every vpp entry name, every xtbl, camera/move named files.
    #[test]
    #[ignore = "requires the retail SR2 PC install"]
    fn move67_dump() {
        let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { println!("move67: no install"); return };
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s67/move67");
        let _ = std::fs::create_dir_all(out.join("files"));
        let mut list = String::new();
        if let Ok(rd) = std::fs::read_dir(&dir) { for e in rd.flatten() { list.push_str(&format!("INSTALL {} {}\n", e.file_name().to_string_lossy(), e.metadata().map(|m| m.len()).unwrap_or(0))); } }
        if let Ok(d) = std::fs::read(dir.join("sr2_pc.exe")) { let _ = std::fs::write(out.join("sr2_pc.exe.bin"), d); }
        let keys = ["camera", "cam_", "locomot", "move", "turn", "pivot", "crouch", "sprint", "stamina", "player", "anim_state", "states", "jump", "fall", "control", "human", "npc", "char"];
        let mut n = 0;
        if let Ok(rd) = std::fs::read_dir(&dir) { for e in rd.flatten() {
            let p = e.path();
            if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("vpp_pc")) { continue; }
            let vn = p.file_name().unwrap().to_string_lossy().to_string();
            let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(&p) else { list.push_str(&format!("BADVPP {vn}\n")); continue };
            for en in &v.entries {
                list.push_str(&format!("{vn} {} {}\n", en.name, en.size));
                let l = en.name.to_ascii_lowercase();
                let small = en.size < 400_000 && !l.ends_with(".anim_pc") && !l.ends_with(".str2_pc") && !l.ends_with(".peg_pc") && !l.ends_with(".g_peg_pc");
                if (l.ends_with(".xtbl") || l.ends_with(".lua") || (small && keys.iter().any(|k| l.contains(k)))) && n < 3000 {
                    if let Ok(b) = v.read(en) { let _ = std::fs::write(out.join("files").join(format!("{}__{}", vn.trim_end_matches(".vpp_pc"), en.name)), b); n += 1; }
                }
            }
        } }
        let _ = std::fs::write(out.join("entries.txt"), list);
        println!("move67 dump: {n} files to {}", out.display());
    }
    /// move69: user shot docs/user69/2_window_render.png (prison holding-area window shows outdoor rocks / brick).
    /// Lists every non-opaque or glass-like draw of the prison chunks with its tri count, AABB, kind and textures.
    #[test]
    #[ignore = "requires the retail SR2 PC install"]
    fn move69_window_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("move69: no install"); return };
        let mut log = String::new();
        for ch in ["sr2_intsrmisprison", "sr2_intsrmisprison02", "sr2_chunk140", "sr2_intsrmisprisonriot"] {
            let (Some(cpu), Some(gpu)) = (inst.read(&format!("{ch}.chunk_pc")), inst.read(&format!("{ch}.g_chunk_pc"))) else { log += &format!("{ch}: missing\n"); continue };
            let chunk = match crate::sr2_chunk::decode(&cpu, &gpu, ch) { Ok(c) => c, Err(e) => { log += &format!("{ch}: {e:#}\n"); continue } };
            let m = &chunk.mesh;
            log += &format!("== {ch}: {} draws\n", m.draws.len());
            for d in &m.draws {
                let t = d.texture.clone().unwrap_or_default().to_ascii_lowercase();
                let interesting = !matches!(d.kind, sr_render::DrawKind::Opaque | sr_render::DrawKind::Cutout) || ["glass", "gls", "_gl", "win", "ref", "env", "cube", "mirror"].iter().any(|k| t.contains(k)) || d.alpha.is_some();
                if !interesting { continue; }
                let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                for &i in &m.indices[d.first_index as usize..(d.first_index + d.index_count) as usize] { let p = Vec3::from(m.positions[i as usize]); lo = lo.min(p); hi = hi.max(p); }
                log += &format!("  {:?} alpha {:?} tris {} tex {:?} nrm {:?} lo ({:.1} {:.1} {:.1}) hi ({:.1} {:.1} {:.1}) water {}\n", d.kind, d.alpha, d.index_count / 3, d.texture, d.normal, lo.x, lo.y, lo.z, hi.x, hi.y, hi.z, d.water.is_some());
            }
        }
        if let Ok(e) = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s67/move67/entries.txt")) {
            let mut seen = HashSet::new();
            for w in e.split_whitespace().filter(|w| w.ends_with(".fxo_pc")) {
                let stem = w.trim_end_matches(".fxo_pc").to_ascii_lowercase();
                if seen.insert(stem.clone()) { log += &format!("shader69 {:08x} {stem}\n", sr_hash::volition_crc(stem.as_bytes())); }
            }
        }
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s69/move69/window_probe.txt");
        let _ = std::fs::write(&out, &log);
        println!("move69 window probe -> {} ({} lines)", out.display(), log.lines().count());
    }
    /// move67: retail locomotion transition clips: duration, header root motion, root/pelvis bone drift.
    #[test]
    #[ignore = "requires the retail SR2 PC install"]
    fn move67_clips() {
        let dir = sr_formats::sr2_vpp::find_sr2_install().expect("SR2 install");
        let v = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).expect("anims");
        let rig = crate::sr2_peds::load_rig2().expect("rig");
        println!("move67 rig bones {:?}", rig.bones.iter().take(4).map(|b| b.name.clone()).collect::<Vec<_>>());
        for n in ["gml1_bs_sd", "gml1_bs_walk", "gml1_bs_run", "gml1_bs_sprint", "gml1_bs_sd_torun", "gml1_bs_sd_towlk", "gml1_bs_run_strt", "gml1_bs_jog_to_sd", "gml1_bs_walk_to_sd", "gml1_bs_walk_stp", "gml1_bs_skid", "gml1_bs_sd_trn", "gml1_bs_walk_trn", "gml1_bs_run_trn", "gml1_bs_skid_trn", "gfl1_bs_skid_trn", "gml1_bs_ch", "gml1_bs_ch_walk", "gml1_bs_sd_to_ch", "gml1_bs_ch_to_sd", "gml1_bs_sd_topt", "gml1_bs_pt", "gml1_bs_pt_to_sd", "gml1_bs_js_jump", "gml1_bs_js_air", "gml1_bs_js_land", "gml1_bs_jr_jump", "gml1_bs_jr_air", "gml1_bs_jr_land", "gml1_bs_jr_land_to_sd", "gml1_bs_js_to_fl", "gml1_bs_jr_to_fl", "gml1_bs_fl", "gml1_fl_hrd", "gml1_bs_jr_ful"] {
            let Some(e) = v.find(&format!("{n}.anim_pc")) else { println!("move67 clip {n}: MISSING"); continue };
            let d = v.read(e).unwrap();
            let a = sr_anim::sr2_anim::Sr2Anim::parse(&d).unwrap();
            let c = Sr2Clip::new(n, &a, &rig);
            let dur = c.duration();
            let p0 = c.sample(&rig, 0.0);
            let p1 = c.sample(&rig, dur);
            let pm = c.sample(&rig, dur * 0.5);
            let (r, t) = (a.root_motion_rotation, a.root_motion_translation);
            let (ax, ang) = r.to_axis_angle();
            println!("move67 clip {n}: dur {dur:.3} flags {:#x} root_t ({:.3},{:.3},{:.3}) |xz| {:.3} speed {:.3} root_rot {:.1} deg axis ({:.2},{:.2},{:.2}) | bone0 {:?}->{:?} mid {:?} | bone1 {:?}->{:?}", a.flags, t.x, t.y, t.z, (t.x * t.x + t.z * t.z).sqrt(), a.root_speed(), ang.to_degrees(), ax.x, ax.y, ax.z, p0[0].w_axis.truncate(), p1[0].w_axis.truncate(), pm[0].w_axis.truncate(), p0.get(1).map(|m| m.w_axis.truncate()), p1.get(1).map(|m| m.w_axis.truncate()));
        }
    }
}
