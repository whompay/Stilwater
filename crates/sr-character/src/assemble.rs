// SPDX-License-Identifier: Apache-2.0
//! Building a [`Character`] from tables.
//!
//! Player (`"player"`): `pc_body` + the items of `customization_slot_defaults.xtbl`
//! (each `<Mesh>` with its `<Variant>` material) + the default head items (hair
//! `htop_forward`, eyebrows `heyeb_e`, sideburns `hsbur_b`, eyes `pc_eyeballs`; these
//! are the head meshes shipped in misc2 next to pc_body). Every item is a skinned
//! cmesh on the same 64-bone `pc.rig_xbox2`. Clothing variants are material names:
//! the material whose id == `volition_crc(variant)` is used for every range that
//! offers it (verified on all six default items).
//!
//! NPC (`character.xtbl` name): one cmesh whose regions are switched by the
//! variant table `<model>.xtbl` (variants.vpp_xbox2). A variant has VID groups
//! (each picks one `<VID_list>` by chance) and material groups (each picks one
//! material name by chance). Regions with id 0, ids picked, and ids that no group
//! of the file mentions are drawn; ranges with several materials use the picked
//! material, else the first one (verified on PD_X_M_GenericYoung-01: the
//! T-shirt / skin / pants / hat names hash to exactly the alternative materials).

use crate::cmesh::{self, CMesh};
use crate::{Assets, Character, Draw, Error, MaterialKind, Part, PartMaterial, Result, SkinnedVertex, xbox_name};
use sr_tables::Element;
use std::collections::{BTreeMap, HashSet};

/// Diffuse slots: standard, skin, hair grain, hair-card DSA map.
const DIFFUSE: [u32; 4] = [0x69b4_8f91, 0x12cb_5c0b, 0x3a86_3498, 0xe0a9_5c45];
const HAIR_GRAIN: u32 = 0x3a86_3498;
const HAIR_OPACITY: u32 = 0xa5c4_7ddb;
const HAIR_COLOUR: u32 = 0x760a_4fb1;

/// One cmesh of an outfit.
#[derive(Clone, Debug, Default)]
pub struct ItemSpec {
    /// Mesh name in any form (`cUndS_tShirt_TH.cmeshx`, `cunds_tshirt_th`).
    pub mesh: String,
    /// Material (variant) name, e.g. `tshirt_black`; None = first material per range.
    pub variant: Option<String>,
    /// Morph bank (`<mesh>_pc.morph_xbox2` for customization items).
    pub morph: Option<String>,
}

/// Variant choice for an NPC model.
#[derive(Clone, Debug, Default)]
pub struct NpcSpec {
    /// Variant by name (case ignored) or index; None = the first.
    pub variant: Option<String>,
    /// 0 = most likely choice in each group; other values pick by weighted chance.
    pub seed: u32,
}

/// Everything needed to build a character; presets fill this from the tables.
#[derive(Clone, Debug, Default)]
pub struct CharacterSpec {
    pub name: String,
    /// Rig in any form (`PC.rigx`, `pc`).
    pub rig: String,
    pub anim_set: String,
    pub items: Vec<ItemSpec>,
    /// When set, `items[0]` is an NPC model switched by its variant table.
    pub npc: Option<NpcSpec>,
    /// Submesh (level of detail) index, 0 = most detailed.
    pub lod: usize,
    /// Morph weights by target-name hash (applied to every item that has them).
    pub morph_weights: Vec<(u32, f32)>,
}

pub(crate) fn assemble_preset(assets: &Assets, preset: &str) -> Result<Character> {
    let spec = if preset.eq_ignore_ascii_case("player") {
        player_spec(assets)?
    } else {
        npc_spec(assets, preset)?
    };
    assemble(assets, &spec)
}

/// The default player outfit.
pub fn player_spec(assets: &Assets) -> Result<CharacterSpec> {
    let mut items = vec![ItemSpec {
        mesh: "pc_body".into(),
        variant: None,
        morph: Some("pc_body_pc.morph_xbox2".into()),
    }];
    let defaults = assets.tables.get("customization_slot_defaults").map_err(|e| Error::Table(e.to_string()))?;
    let worn: Vec<String> = defaults.records().iter().filter_map(|r| r.text_at("Slot")).map(str::to_ascii_lowercase).collect();
    for r in defaults.records() {
        let Some(mesh) = r.text_at("Mesh") else { continue };
        // The default overshirt pokes through the default coat everywhere; drop it
        // when a coat is worn (guess: the game switches wear options via flags,
        // not decoded yet; the Obscure_Grid tables are a UI rule, they would also
        // hide the undershirt, boxers and socks).
        let slot = r.text_at("Slot").unwrap_or("").to_ascii_lowercase();
        if slot == "overshirt" && worn.iter().any(|w| w == "coat") {
            continue;
        }
        // people12: retail starts the player in customization_default_items.xtbl (black tee, baggy
        // jeans, boxers, red sneakers, white socks) = these slots minus overshirt + coat.
        // STILWATER_PLAYER_JACKET=1 keeps the old denim jacket outfit.
        if (slot == "overshirt" || slot == "coat") && std::env::var_os("STILWATER_PLAYER_JACKET").is_none() {
            continue;
        }
        // char19: STILWATER_CHAR_DROP=<substr,..> drops worn items whose mesh contains a substring (debug A/B).
        if std::env::var("STILWATER_CHAR_DROP").is_ok_and(|d| d.split(',').any(|x| !x.is_empty() && mesh.to_ascii_lowercase().contains(&x.to_ascii_lowercase()))) {
            continue;
        }
        items.push(ItemSpec { mesh: mesh.to_string(), variant: r.text_at("Variant").map(str::to_string), morph: None });
    }
    for head in ["htop_forward", "heyeb_e", "hsbur_b", "pc_eyeballs"] {
        items.push(ItemSpec { mesh: head.into(), ..Default::default() });
    }
    for item in items.iter_mut() {
        if item.morph.is_none() {
            let stem = xbox_name(&item.mesh, "x");
            let stem = stem.trim_end_matches(".x");
            let m = format!("{stem}_pc.morph_xbox2");
            if assets.exists(&m) {
                item.morph = Some(m);
            }
        }
    }
    let (rig, anim_set) = assets
        .tables
        .get("character")
        .ok()
        .and_then(|t| {
            t.records()
                .iter()
                .find(|r| r.list_at("Flags", "Flag").iter().any(|f| f.eq_ignore_ascii_case("player_character")))
                .map(|r| (r.text_at("Rig/Filename").unwrap_or("PC.rigx").to_string(), r.text_at("Anim_Set").unwrap_or("GML1").to_string()))
        })
        .unwrap_or_else(|| ("PC.rigx".into(), "GML1".into()));
    Ok(CharacterSpec {
        name: "player".into(),
        rig,
        anim_set,
        items,
        npc: None,
        lod: 0,
        // Body sliders at their player_creation.xtbl initial values.
        morph_weights: vec![(morph_hash("muscle"), 0.75), (morph_hash("fat"), 0.15)],
    })
}

/// body159 (USER s158 #288 'Chest slider for the male too'): pseudo morph weight `(morph_hash(CHEST159), amount)` in
/// `CharacterSpec::morph_weights` = the retail 'muscle' target delta again, only on the chest (NOT RETAIL: SR1 pc_body
/// has only 'muscle' + 'fat' body targets, VERIFIED player_creation.xtbl Body set). Vertices in a height band
/// (GUESSED y 1.34 +- 0.16 m, |x| < 0.14..0.22 m, STILWATER_BODY159_CHEST="yc,hw,x0,x1") whose muscle delta points
/// forwards; every part with a morph bank (body + tops) gets it. No weight in the list = old mesh (default).
pub const CHEST159: &str = "body159 chest";

fn chest159_band() -> (f32, f32, f32, f32) {
    std::env::var("STILWATER_BODY159_CHEST").ok().and_then(|s| {
        let v: Vec<f32> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        (v.len() == 4).then(|| (v[0], v[1], v[2], v[3]))
    }).unwrap_or((1.34, 0.16, 0.14, 0.22))
}

fn chest159(mesh_name: &str, section: &sr_morph::MorphSection, base: Vec<glam::Vec3>, positions: &mut [glam::Vec3], weights: &[(u32, f32)], count: Option<u32>) {
    let h = morph_hash(CHEST159);
    let Some(amt) = weights.iter().find(|(k, _)| *k == h).map(|x| x.1).filter(|a| a.abs() > 1e-4) else { return };
    if count.is_none_or(|n| n as usize != base.len()) || positions.len() != base.len() { return; }
    let mh = morph_hash("muscle");
    let Some(mi) = section.targets.iter().position(|t| t.name_hash == mh) else { return };
    let mut w1 = vec![0.0; section.targets.len()];
    w1[mi] = 1.0;
    let Ok(mus) = section.apply_morphs(&base, &w1) else { return };
    let (yc, hw, x0, x1) = chest159_band();
    let band = |p: glam::Vec3| {
        let t = (1.0 - (p.y - yc).abs() / hw.max(1e-4)).clamp(0.0, 1.0);
        let u = (1.0 - (p.x.abs() - x0) / (x1 - x0).max(1e-4)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t) * u * u * (3.0 - 2.0 * u)
    };
    let sgn: f32 = base.iter().zip(&mus).map(|(b, m)| band(*b) * (*m - *b).z * (*m - *b).length()).sum();
    let sign = if sgn >= 0.0 { 1.0 } else { -1.0 };
    let (mut moved, mut maxd) = (0, 0.0f32);
    for ((p, b), m) in positions.iter_mut().zip(&base).zip(&mus) {
        let d = *m - *b;
        let l = d.length();
        if l < 1e-5 { continue; }
        let fwd = (d.z * sign / l).clamp(0.0, 1.0);
        let k = band(*b) * fwd * fwd;
        if k < 1e-3 { continue; }
        *p += d * (amt * k);
        moved += 1;
        maxd = maxd.max((amt * k * l).abs());
    }
    if std::env::var("STILWATER_BODY159_LOG").is_ok_and(|v| v.trim() == "1") { eprintln!("body159 chest: {mesh_name}: {moved} of {} vertices moved, max {maxd:.3} m (amount {amt:.2}, front z sign {sign})", base.len()); }
}

/// Hash used for morph target names (see docs/sr-character.md).
pub fn morph_hash(name: &str) -> u32 {
    sr_hash::volition_crc(name.as_bytes())
}

/// An NPC from character.xtbl, `"<name>"` or `"<name>#<variant>"`.
pub fn npc_spec(assets: &Assets, preset: &str) -> Result<CharacterSpec> {
    // people12: `<name>@<seed>` = a seeded random look (variant, VID/material groups, random tints).
    let (preset, seed) = match preset.rsplit_once('@') {
        Some((p, s)) if s.parse::<u32>().is_ok() => (p, s.parse::<u32>().unwrap_or(0)),
        _ => (preset, 0),
    };
    let (name, variant) = match preset.split_once('#') {
        Some((n, v)) => (n, Some(v.to_string())),
        None => (preset, None),
    };
    let table = assets.tables.get("character").map_err(|e| Error::Table(e.to_string()))?;
    let r = table.get(name).ok_or_else(|| Error::NotFound(format!("character.xtbl: {name}")))?;
    let model = r.text_at("Model/Filename").ok_or_else(|| Error::NotFound(format!("{name}: no model")))?;
    let morph = format!("{}", xbox_name(model, "morph_xbox2"));
    Ok(CharacterSpec {
        name: r.text_at("Name").unwrap_or(name).to_string(),
        rig: r.text_at("Rig/Filename").unwrap_or("PML1.rigx").to_string(),
        anim_set: r.text_at("Anim_Set").unwrap_or("GML1").to_string(),
        items: vec![ItemSpec {
            mesh: model.to_string(),
            variant: None,
            morph: assets.exists(&morph).then_some(morph),
        }],
        npc: Some(NpcSpec { variant, seed }),
        lod: 0,
        morph_weights: Vec::new(),
    })
}

/// hud142 VIDNONE142 (#220): retail `<Chance>` values are PERCENT. A VID group whose chances sum to less than 100 has the rest as
/// "nothing from this group" (VERIFIED data shape: TS_X_M_Thug2-01 'hat' = back hat 40 + fwd hat 30, 'bling' = necklace 90 alone,
/// shirts / pants / face sum to 100). The old roll scaled to the sum = every seeded look always wore a cap AND the gold chain
/// (the 'identical' Thug2-01 extras of tss01_scene03). STILWATER_VIDNONE142=0 = old. Materials keep the old pick.
fn vidnone142_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_VIDNONE142").map_or(true, |v| v.trim() != "0"))
}

/// Picks one child by `<Chance>`: seed 0 = the highest chance (first on ties).
fn pick<'a>(options: &[&'a Element], seed: &mut u32) -> Option<&'a Element> { pick142(options, seed, false) }

/// `pick`; `percent` = chances are out of 100, the remainder picks nothing (hud142 VIDNONE142, seeded looks only).
fn pick142<'a>(options: &[&'a Element], seed: &mut u32, percent: bool) -> Option<&'a Element> {
    let chance = |e: &Element| e.f32_at("Chance").unwrap_or(1.0).max(0.0);
    if *seed == 0 {
        let mut best: Option<&Element> = None;
        for o in options {
            if best.is_none_or(|b| chance(o) > chance(b)) {
                best = Some(o);
            }
        }
        return best;
    }
    *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    let total: f32 = options.iter().map(|o| chance(o)).sum();
    let scale = if percent && total > 0.0 && total < 99.5 { 100.0 } else { total }; // hud142
    let mut roll = (*seed >> 8) as f32 / (1u32 << 24) as f32 * scale;
    for o in options {
        roll -= chance(o);
        if roll < 0.0 {
            return Some(o);
        }
    }
    if scale > total { return None; } // hud142 VIDNONE142: the "nothing" remainder
    options.last().copied()
}

fn parse_vids(text: &str) -> Vec<u32> {
    text.split(|c: char| !c.is_ascii_digit()).filter_map(|t| t.parse().ok()).collect()
}

/// What to draw of an NPC model: (active VIDs, VIDs mentioned anywhere, material ids).
struct VariantChoice {
    /// recruit167: the chosen model variant's Name (character.xtbl Association Variant -> persona -> HUD portrait).
    name: Option<String>,
    vids: HashSet<u32>,
    mentioned: HashSet<u32>,
    materials: HashSet<u32>,
}

fn choose_variant(assets: &Assets, model: &str, npc: &NpcSpec) -> Option<VariantChoice> {
    let stem = xbox_name(model, "x");
    let table = assets.tables.get(stem.trim_end_matches(".x")).ok()?;
    let mesh = table.records().first()?;
    let variants: Vec<&Element> = mesh.path("Variants")?.children.iter().collect();
    let mut mentioned = HashSet::new();
    for v in &variants {
        if let Some(groups) = v.path("Variant_IDs") {
            for g in &groups.children {
                if let Some(ch) = g.path("Vid_chances") {
                    for c in &ch.children {
                        mentioned.extend(parse_vids(c.text_at("VID_list").unwrap_or("")));
                    }
                }
            }
        }
    }
    let chosen = match &npc.variant {
        Some(v) => v
            .parse::<usize>()
            .ok()
            .and_then(|i| variants.get(i).copied())
            .or_else(|| variants.iter().copied().find(|e| e.text_at("Name").is_some_and(|n| n.eq_ignore_ascii_case(v))))
            // people12: an unknown variant name falls back to the first (None would draw every region at once)
            .or_else(|| variants.first().copied())?,
        // people12: a seeded look picks among the model's variants too (uniform: no chance field known).
        None if npc.seed != 0 => *variants.get((npc.seed.wrapping_mul(2_654_435_761) >> 16) as usize % variants.len().max(1))?,
        None => *variants.first()?,
    };
    let mut seed = npc.seed;
    let mut vids = HashSet::new();
    if let Some(groups) = chosen.path("Variant_IDs") {
        for g in &groups.children {
            let opts: Vec<&Element> = g.path("Vid_chances").map(|c| c.children.iter().collect()).unwrap_or_default();
            if let Some(o) = pick142(&opts, &mut seed, vidnone142_on()) { // hud142 VIDNONE142
                vids.extend(parse_vids(o.text_at("VID_list").unwrap_or("")));
            }
        }
    }
    let mut materials = HashSet::new();
    if let Some(groups) = chosen.path("Materials") {
        for g in &groups.children {
            let opts: Vec<&Element> = g.path("Material_chances").map(|c| c.children.iter().collect()).unwrap_or_default();
            if let Some(name) = pick(&opts, &mut seed).and_then(|o| o.text_at("Name")) {
                materials.insert(sr_hash::volition_crc(name.as_bytes()));
            }
        }
    }
    Some(VariantChoice { name: chosen.text_at("Name").map(str::to_owned), vids, mentioned, materials }) // recruit167: + name
}

/// bugs143 CAST143 (#220): what a (seeded) NPC preset looks like: [model variant index, chosen option per VID group (99 = nothing)].
/// None = not an npc / no variant table.
pub fn look143(assets: &Assets, preset: &str) -> Option<Vec<u32>> {
    let spec = npc_spec(assets, preset).ok()?;
    let npc = spec.npc.as_ref()?;
    let stem = xbox_name(&spec.items.first()?.mesh, "x");
    let table = assets.tables.get(stem.trim_end_matches(".x")).ok()?;
    let mesh = table.records().first()?;
    let variants: Vec<&Element> = mesh.path("Variants")?.children.iter().collect();
    let vi = match &npc.variant {
        Some(v) => v.parse::<usize>().ok().filter(|i| *i < variants.len()).or_else(|| variants.iter().position(|e| e.text_at("Name").is_some_and(|n| n.eq_ignore_ascii_case(v)))).unwrap_or(0),
        None if npc.seed != 0 => (npc.seed.wrapping_mul(2_654_435_761) >> 16) as usize % variants.len().max(1), // = choose_variant
        None => 0,
    };
    let mut out = vec![vi as u32];
    let mut seed = npc.seed;
    if let Some(groups) = variants.get(vi)?.path("Variant_IDs") {
        for g in &groups.children {
            let opts: Vec<&Element> = g.path("Vid_chances").map(|c| c.children.iter().collect()).unwrap_or_default();
            let k = pick142(&opts, &mut seed, vidnone142_on()).and_then(|o| opts.iter().position(|x| std::ptr::eq(*x, o)));
            out.push(k.map_or(99, |k| k as u32));
        }
    }
    Some(out)
}

/// people12: pick one of each tint variant record's colours (seeded) for its material.
/// GUESSED: records with param TINT_HASH are the retail random clothing colours (values = rgb).
fn apply_variant_tints(part: &mut Part, mesh: &CMesh, seed: u32) {
    let mut h = seed;
    for r in &mesh.variant_records {
        if r.param != cmesh::TINT_HASH || r.values.is_empty() {
            continue;
        }
        h = h.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let c = r.values[(h >> 8) as usize % r.values.len()];
        if !c[..3].iter().all(|v| (0.0..=4.0).contains(v)) {
            continue;
        }
        for m in part.materials.iter_mut().filter(|m| m.id == r.material_id) {
            m.tint = [c[0], c[1], c[2], 1.0];
        }
    }
}

/// Builds the character described by `spec`.
pub fn assemble(assets: &Assets, spec: &CharacterSpec) -> Result<Character> {
    let rig_name = xbox_name(&spec.rig, "rig_xbox2");
    let rig = assets.rig(&rig_name)?;
    let mut parts = Vec::new();
    let mut variant167: Option<String> = None; // recruit167: chosen model variant name
    // char19: per worn item, the region ids (VIDs) it hides on the other parts. Off: STILWATER_CHAR19_OBSCURE=0.
    let obscure = if spec.npc.is_none() && spec.name.eq_ignore_ascii_case("player") && std::env::var("STILWATER_CHAR19_OBSCURE").as_deref() != Ok("0") {
        obscured_vids(assets, spec)
    } else {
        None
    };
    for (i, item) in spec.items.iter().enumerate() {
        let mesh_name = xbox_name(&item.mesh, "cmesh_xbox2");
        let bytes = assets.read(&mesh_name)?;
        let mesh = cmesh::parse(&bytes).map_err(|e| Error::Parse(mesh_name.clone(), e.to_string()))?;
        let choice = match (&spec.npc, i) {
            (Some(npc), 0) => choose_variant(assets, &item.mesh, npc),
            _ => None,
        };
        if i == 0 && let Some(c) = &choice { variant167 = c.name.clone(); } // recruit167
        let mut preferred = HashSet::new();
        if let Some(v) = &item.variant {
            preferred.insert(sr_hash::volition_crc(v.as_bytes()));
            // app143: retail variants of multi-material items are a space separated list of material names
            // ("cap_black bill_gray", VERIFIED: 958 mesh/variant pairs, dump 13600).
            if let (true, None) = (v.contains(' '), mesh.materials.iter().find(|m| m.id == sr_hash::volition_crc(v.as_bytes()))) {
                preferred.extend(v.split(' ').filter(|t| !t.is_empty()).map(|t| sr_hash::volition_crc(t.as_bytes())));
            }
        }
        // people12: the player body (item 0) drops the body regions the worn clothes cover.
        let hidden: Vec<u32> = if spec.npc.is_none() && spec.name.eq_ignore_ascii_case("player") && obscure.is_some() {
            // char19: retail player_cust.xtbl Obscured_VIDs of the OTHER worn items (jeans hide boxers 10/11 etc.).
            obscure.as_ref().map(|o| o.iter().enumerate().filter(|(j, _)| *j != i).flat_map(|(_, v)| v.iter().copied()).filter(|&id| id != 0).collect()).unwrap_or_default()
        } else if spec.npc.is_none() && i == 0 && spec.name.eq_ignore_ascii_case("player") {
            body_regions_hidden(spec)
        } else {
            Vec::new()
        };
        let active = |id: u32| match &choice {
            Some(c) => id == 0 || c.vids.contains(&id) || !c.mentioned.contains(&id),
            None => !hidden.contains(&id),
        };
        if let Some(c) = &choice {
            preferred.extend(c.materials.iter().copied());
        }
        let morph = item.morph.as_ref().and_then(|m| assets.read(m).ok()).and_then(|b| sr_morph::MorphFile::parse(&b).ok());
        let mut part = build_part(&mesh_name, &bytes, &mesh, spec.lod, &active, &preferred, morph.as_ref(), &spec.morph_weights)?;
        // people12: random ped colours: the cmesh variant records hold N tint choices per material.
        if let (Some(npc), 0) = (&spec.npc, i) {
            if npc.seed != 0 {
                apply_variant_tints(&mut part, &mesh, npc.seed);
            }
        }
        remap_joints(&mut part, &mesh.bone_hashes, &rig);
        parts.push(part);
    }
    // people12: the s11 tee envelope cull (prune_body_under_tshirt) also removed the forearms and
    // hands (pc_body is A-posed: forearms reach |x| 0.46, hands 0.59 at y 0.86..1.31) = "no arms".
    // Replaced by region hiding (body_regions_hidden). STILWATER_TEE_ENVELOPE=1 restores the old cull.
    if std::env::var_os("STILWATER_TEE_ENVELOPE").is_some()
        && spec.name.eq_ignore_ascii_case("player")
        && spec.items.iter().any(|i| {
            let mesh = i.mesh.to_ascii_lowercase();
            mesh.contains("tshirt") || mesh.contains("t_shirt")
        })
    {
        if let Some(body) = parts.first_mut() {
            prune_body_under_tshirt(body);
        }
    }
    Ok(Character { name: spec.name.clone(), rig_name, rig, anim_set: spec.anim_set.clone(), parts, variant: variant167 }) // recruit167: + variant
}

/// char19: retail hide rule (VERIFIED in player_cust.xtbl): each Custom_player_slot Component (mesh +
/// variant) lists Obscured_VIDs = cmesh region ids it hides on everything else worn: tee 2,3,6,7,8,9,17
/// (body torso), baggy jeans NH 10,11 (boxers legs + waistband), 12-16 (body hips/legs/feet), 19 (socks).
/// Returns one list per spec item (empty when the item has no component), or None without the table.
fn obscured_vids(assets: &Assets, spec: &CharacterSpec) -> Option<Vec<Vec<u32>>> {
    let t = assets.tables.get("player_cust").ok()?;
    let stem = |m: &str| m.to_ascii_lowercase().trim_end_matches(".cmeshx").trim_end_matches(".cmesh_xbox2").to_string();
    let mut out = Vec::with_capacity(spec.items.len());
    for item in &spec.items {
        let want = stem(&item.mesh);
        let mut best: Option<Vec<u32>> = None;
        'slots: for slot in t.records() {
            let Some(comps) = slot.child("Components") else { continue };
            for c in comps.children_named("Component") {
                if c.text_at("Mesh_name/Filename").map(stem).as_deref() != Some(want.as_str()) {
                    continue;
                }
                let vids: Vec<u32> = c
                    .child("Obscured_VIDs")
                    .map(|o| o.children_named("Obscured_VID").filter_map(|v| v.text_at("VID")).filter_map(|x| x.trim().parse().ok()).collect())
                    .unwrap_or_default();
                let exact = match (&item.variant, c.text_at("Variant_name")) {
                    (Some(v), Some(cv)) => v.eq_ignore_ascii_case(cv.trim()),
                    _ => false,
                };
                if exact {
                    best = Some(vids);
                    break 'slots;
                }
                if best.is_none() {
                    best = Some(vids);
                }
            }
        }
        out.push(best.unwrap_or_default());
    }
    if std::env::var_os("STILWATER_CHAR19_LOG").is_some() {
        eprintln!("char19: obscured VIDs per item {:?}", spec.items.iter().map(|i| i.mesh.as_str()).zip(out.iter()).collect::<Vec<_>>());
    }
    Some(out)
}

/// people12: pc_body cmesh regions (VERIFIED by dump, test people12_dump_regions: bbox + bones):
/// 1 head, 18 neck, 2 collar/upper chest, 17 upper torso, 3 shoulders/upper arms, 4 elbows,
/// 5 forearms+hands, 6 chest front, 7 back, 8 belly front, 9 lower torso, 12 hips, 13/14 thighs,
/// 15/16 calves+feet. Clothing regions are numbered body id + 20 (tee 22/23/24/26/27 match body
/// 2/3/4/6/7 in bbox and bones) - the retail hide mapping is GUESSED from that; the tee sleeve
/// (24) ends at the elbow, so body 4 stays (elbows would open), and 8/9/17 are fully inside the tee.
fn body_regions_hidden(spec: &CharacterSpec) -> Vec<u32> {
    let mut out = Vec::new();
    for item in spec.items.iter().skip(1) {
        let m = item.mesh.to_ascii_lowercase();
        let m = m.trim_end_matches(".cmeshx");
        if m.starts_with("cunds_tshirt") {
            out.extend_from_slice(&[2, 3, 6, 7, 8, 9, 17]);
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

// s11-creator_shirt: This envelope is deliberately wider than the visible
// tee seam, so the skinned body cannot poke through at the shoulders/chest
// when muscle/fat morphs move the two meshes by slightly different amounts.
// It stops below the neck and above the waist; arms, head and legs remain.
fn body_triangle_under_tshirt(a: glam::Vec3, b: glam::Vec3, c: glam::Vec3) -> bool {
    let p = (a + b + c) / 3.0;
    p.y >= 0.68 && p.y <= 1.53 && p.x.abs() <= 0.52 && p.z.abs() <= 0.48
        // creator11: keep the neck above the collar (1.44 cut the shoulders open again)
        && !(p.y > 1.43 && (p.x * p.x + (p.z - 0.01) * (p.z - 0.01)).sqrt() < 0.085)
}

// s11-creator_shirt: Rebuild only the body draw ranges, retaining each
// material's draw ordering and leaving clothing meshes untouched.
fn prune_body_under_tshirt(part: &mut Part) {
    let old_indices = std::mem::take(&mut part.indices);
    let old_draws = std::mem::take(&mut part.draws);
    let mut indices = Vec::with_capacity(old_indices.len());
    let mut draws = Vec::with_capacity(old_draws.len());
    for draw in old_draws {
        let start = (draw.first as usize).min(old_indices.len());
        let end = start
            .saturating_add(draw.count as usize)
            .min(old_indices.len());
        let end = start + (end - start) / 3 * 3;
        let first = indices.len() as u32;
        for tri in old_indices[start..end].chunks_exact(3) {
            let Some(a) = part.vertices.get(tri[0] as usize) else { continue };
            let Some(b) = part.vertices.get(tri[1] as usize) else { continue };
            let Some(c) = part.vertices.get(tri[2] as usize) else { continue };
            let pa = glam::Vec3::from(a.position);
            let pb = glam::Vec3::from(b.position);
            let pc = glam::Vec3::from(c.position);
            if !body_triangle_under_tshirt(pa, pb, pc) {
                indices.extend_from_slice(tri);
            }
        }
        let count = indices.len() as u32 - first;
        if count != 0 {
            draws.push(Draw { first, count, material: draw.material });
        }
    }
    part.indices = indices;
    part.draws = draws;
}

/// Vertex bone indices index the mesh's own bone-hash table; map them to the rig's
/// bone order by name hash (identity for most meshes; unknown hashes -> bone 0).
fn remap_joints(part: &mut Part, hashes: &[u32], rig: &sr_anim::Rig) {
    if hashes.is_empty() {
        return;
    }
    let find = |h: u32| {
        rig.bones
            .iter()
            .position(|b| b.name_hash == h || sr_hash::volition_crc(b.name.as_bytes()) == h)
    };
    let found: Vec<Option<usize>> = hashes.iter().map(|&h| find(h)).collect();
    part.unmatched_bones = found.iter().filter(|f| f.is_none()).count();
    if part.unmatched_bones == hashes.len() {
        return; // unknown hash: keep identity
    }
    // look24: head items (hair shells, facial hair) reference extra bones the player rig does not
    // have (e.g. ponytail bones): identity fallback bound those vertices to an unrelated rig bone
    // -> stretched/missing triangles = ponytail crown "bald holes", nape patches. Bind them to the
    // head bone instead (STILWATER_LOOK24=0 = old identity fallback).
    let mesh_l = part.mesh.to_ascii_lowercase();
    let head_item = ["htop", "heyeb", "hsbur", "hbear", "hmust"].iter().any(|p| mesh_l.starts_with(p));
    let head_bone = (head_item && std::env::var("STILWATER_LOOK24").as_deref() != Ok("0"))
        .then(|| {
            rig.bones.iter().position(|b| b.name.eq_ignore_ascii_case("head"))
                .or_else(|| rig.bones.iter().position(|b| { let n = b.name.to_ascii_lowercase(); n.ends_with("head") || n.ends_with(" head") }))
        })
        .flatten();
    if part.unmatched_bones > 0 {
        eprintln!("look24: {} has {} of {} bones not in the rig -> {}", part.mesh, part.unmatched_bones, hashes.len(),
            head_bone.map_or("identity".to_string(), |h| format!("head bone {h} ({})", rig.bones[h].name)));
    }
    let map: Vec<u8> = found.iter().enumerate().map(|(i, f)| f.unwrap_or(head_bone.unwrap_or(i)) as u8).collect();
    part.remapped_bones = map.iter().enumerate().filter(|(i, m)| *i != **m as usize).count();
    for v in &mut part.vertices {
        for j in v.joints.iter_mut() {
            *j = map.get(*j as usize).copied().unwrap_or(0);
        }
    }
}

/// fix144b CAPS144: second colour constant (the per-variant colour in the baseball caps, test caps144).
const COLOUR144: u32 = 0x51ba_fab3;
fn caps144_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CAPS144").map_or(true, |v| v.trim() != "0"))
}

fn part_material(mesh_name: &str, mesh: &CMesh, m: &cmesh::Material) -> PartMaterial {
    let name = |i: usize| {
        mesh.texture_names.get(i).filter(|n| !n.to_ascii_lowercase().starts_with("missing")).cloned()
    };
    let hair = m.texture(HAIR_GRAIN).is_some();
    let diffuse = DIFFUSE.iter().find_map(|h| m.texture(*h)).and_then(name);
    let mut tint = [1.0, 1.0, 1.0, 1.0];
    if hair {
        let c = m.constant(HAIR_COLOUR).unwrap_or([0.22, 0.17, 0.12, 1.0]);
        tint = [c[0], c[1], c[2], 1.0];
    } else if let Some(c) = m.constant(cmesh::TINT_HASH) {
        if c[..3].iter().all(|v| (0.0..=4.0).contains(v)) {
            tint = [c[0], c[1], c[2], 1.0];
        }
    }
    // fix144b CAPS144 (app143 bug 'every baseball cap style is PURPLE'): in chat_baseballcap_* every material carries the SAME 03e0b860
    // tint (0.36,0.23,0.44 = purple) and the variant colour sits in constant 51bafab3 (cap_black 0.14, bill_gray 0.50, cap_purple
    // 0.36/0.15/0.42 - VERIFIED test caps144, job world12 15052). Rule: a mesh whose materials all share one 03e0b860 value but differ
    // in 51bafab3 takes 51bafab3 (GUESSED to be the retail shader's colour param). STILWATER_CAPS144=0 = old.
    // 12 of 823 clothing meshes match (8 caps, mechanic boots, 2 v-neck pullovers, pc_eyeballs); pc_* (eyes: creator colour) excluded.
    if !hair && caps144_on() && !mesh_name.to_ascii_lowercase().starts_with("pc_") && let Some(c) = m.constant(COLOUR144) && c[..3].iter().all(|v| (0.0..=4.0).contains(v)) {
        let key = |h: u32| -> Vec<[u32; 3]> {
            let mut v: Vec<[u32; 3]> = mesh.materials.iter().filter_map(|x| x.constant(h)).map(|c| [c[0].to_bits(), c[1].to_bits(), c[2].to_bits()]).collect();
            v.sort_unstable();
            v.dedup();
            v
        };
        if key(cmesh::TINT_HASH).len() == 1 && key(COLOUR144).len() > 1 {
            tint = [c[0], c[1], c[2], 1.0];
        }
    }
    let head_item = ["htop", "heyeb", "hsbur", "hbear", "hmust"].iter().any(|p| mesh_name.starts_with(p));
    let kind = if hair {
        MaterialKind::Hair
    } else if head_item {
        MaterialKind::AlphaTest
    } else if m.textures.is_empty() && m.id == 0xffff_ffff {
        MaterialKind::Hidden
    } else {
        MaterialKind::Opaque
    };
    let glass153 = m.shader != 0xfcae_7df7 && diffuse.is_none() && m.constant(0x5bdf_abb1).is_some(); // vis153
    PartMaterial {
        id: m.id,
        shader: m.shader,
        kind,
        diffuse,
        opacity: if hair { m.texture(HAIR_OPACITY).and_then(name) } else { None },
        tint,
        // face117: skin maps by texture name (VERIFIED names in pc_body.cmesh: pc_head/pc_body _specular/_subsurf;
        // parameter hashes not decoded). Opaque, non-head-item materials only.
        spec: if kind == MaterialKind::Opaque && face117() { skin_map117(mesh, m, "_specular") } else { None },
        subsurf: if kind == MaterialKind::Opaque && face117() { skin_map117(mesh, m, "_subsurf") } else { None },
        // rend151 LENS151 (#277): env-glass (sunglass lenses): glass colour + reflection amount, VERIFIED cmesh constants
        // (ts_a_m_johnnygat: (0.133, 0.184, 0.208) / 0.5, johnnygat_vkcut 0.84, cutscene thugs 0.73).
        glass151: if m.shader == 0xfcae_7df7 {
            match (m.constant(0x5bdf_abb1), m.constant(0x4945_268e)) {
                (Some(c), Some(k)) if k[0] > 0.0 => Some([c[0], c[1], c[2], k[0]]),
                _ => None,
            }
        } else {
            None
        },
        // vis153 GLASS153 (#282): no colour texture + glass colour constant (VERIFIED cmesh dump, test vis153_cs4dr).
        glass153, // vis153
    }
}

#[allow(clippy::too_many_arguments)]
fn build_part(
    mesh_name: &str,
    bytes: &[u8],
    mesh: &CMesh,
    lod: usize,
    active: &dyn Fn(u32) -> bool,
    preferred: &HashSet<u32>,
    morph: Option<&sr_morph::MorphFile>,
    weights: &[(u32, f32)],
) -> Result<Part> {
    let perr = |e: sr_formats::bytes::ParseError| Error::Parse(mesh_name.to_string(), e.to_string());
    let sub_index = lod.min(mesh.submeshes.len().saturating_sub(1));
    let sub = mesh.submeshes.get(sub_index).ok_or_else(|| Error::Parse(mesh_name.into(), "no submeshes".into()))?;
    let raw = mesh.vertices(bytes, sub_index).map_err(perr)?;
    let strip = mesh.strip(bytes, sub_index).map_err(perr)?;

    // Morphs (file space, LOD 0 only: the banks index LOD-0 vertices).
    let mut positions: Vec<glam::Vec3> = raw.iter().map(|v| glam::Vec3::from(v.position)).collect();
    // face117: morphed normals (None = base mesh normals, the old behaviour).
    let mut normals117: Option<Vec<glam::Vec3>> = None;
    if let (Some(m), 0) = (morph, sub_index) {
        if let Some(section) = m.sections.first() {
            let w: Vec<f32> = section
                .targets
                .iter()
                .map(|t| weights.iter().find(|(h, _)| *h == t.name_hash).map_or(0.0, |(_, w)| *w))
                .collect();
            if w.iter().any(|x| *x != 0.0) && m.part_vertex_counts.first().is_some_and(|&n| n as usize == positions.len()) {
                if let Ok(p) = section.apply_morphs(&positions, &w) {
                    positions = p;
                }
                if face117() {
                    let base: Vec<glam::Vec3> = raw.iter().map(|v| glam::Vec3::from(v.normal)).collect();
                    normals117 = section.apply_morph_normals(&base, &w).ok();
                }
            }
            chest159(mesh_name, section, raw.iter().map(|v| glam::Vec3::from(v.position)).collect(), &mut positions, weights, m.part_vertex_counts.first().map(|&n| n as u32)); // body159
        }
    }

    // The packed DSA coverage for scalp hair and beard shells uses the second UV set.
    let uv2 = (mesh_name.starts_with("htop") || mesh_name.starts_with("hbear"))
        && sub.attributes > 1
        && std::env::var("STILWATER_LOOK26_HAIRUV").map_or(true, |v| v.trim() != "0");
    let vertices: Vec<SkinnedVertex> = raw
        .iter()
        .zip(&positions)
        .enumerate()
        .map(|(vi, (v, p))| {
            let vn = normals117.as_ref().and_then(|n| n.get(vi)).map_or(v.normal, |n| n.to_array()); // face117
            let sum: f32 = v.weights.iter().map(|&w| w as f32).sum();
            let s = if sum > 0.0 { 1.0 / sum } else { 0.0 };
            SkinnedVertex {
                // Game (left-handed) -> engine: mirror X.
                position: [-p.x, p.y, p.z],
                normal: [-vn[0], vn[1], vn[2]], // face117
                uv: if uv2 { v.uv2 } else { v.uv }, // look26
                joints: v.bones,
                weights: if sum > 0.0 { v.weights.map(|w| w as f32 * s) } else { [1.0, 0.0, 0.0, 0.0] },
            }
        })
        .collect();

    // Draw ranges: from the regions when present (alternatives = same range).
    let mut ranges: BTreeMap<(u32, u32), Vec<u16>> = BTreeMap::new();
    if sub.regions.is_empty() {
        for b in &sub.batches {
            ranges.entry((b.first_index, b.index_count)).or_default().push(b.material);
        }
    } else {
        for r in sub.regions.iter().filter(|r| active(r.id)) {
            for it in &r.items {
                let list = ranges.entry((it.first_index, it.index_count)).or_default();
                if !list.contains(&it.material) {
                    list.push(it.material);
                }
            }
        }
    }
    let mut indices = Vec::new();
    let mut draws = Vec::new();
    for ((first, count), mats) in ranges {
        let material = mats
            .iter()
            .copied()
            .find(|&m| mesh.materials.get(m as usize).is_some_and(|mm| preferred.contains(&mm.id)))
            .or(mats.first().copied())
            .unwrap_or(0) as usize;
        let start = indices.len();
        let mut tri = Vec::new();
        cmesh::strip_to_list(&strip, first as usize, count as usize, &mut tri);
        for t in tri.chunks_exact(3) {
            if t.iter().all(|&i| (i as usize) < vertices.len()) {
                // Mirroring X flips the winding: swap to keep fronts counter-clockwise.
                indices.extend_from_slice(&[t[0], t[2], t[1]]);
            }
        }
        // Merge with the previous draw when it uses the same material.
        let count = (indices.len() - start) as u32;
        match draws.last_mut() {
            Some(Draw { first, count: c, material: m }) if *m == material && *first + *c == start as u32 => *c += count,
            _ if count > 0 => draws.push(Draw { first: start as u32, count, material }),
            _ => {}
        }
    }
    // Clothing variants: several materials can share the variant's id (e.g. the
    // jeans' base range and its cuffs); the last one carries the variant colour, so
    // its tint is used for all of them (guessed from cbotm_casbagypant_nh, where
    // only the last `jeans_darkblue` material has the blue tint).
    let mut materials: Vec<PartMaterial> = mesh.materials.iter().map(|m| part_material(mesh_name, mesh, m)).collect();
    for id in preferred {
        if let Some(last) = materials.iter().rposition(|m| m.id == *id) {
            let tint = materials[last].tint;
            for m in materials.iter_mut().filter(|m| m.id == *id) {
                m.tint = tint;
            }
        }
    }
    let peg = xbox_name(mesh_name, "peg_xbox2");
    Ok(Part {
        mesh: mesh_name.to_string(),
        peg,
        vertices,
        indices,
        draws,
        materials,
        remapped_bones: 0,
        unmatched_bones: 0,
        decal_uv: if mesh_name.starts_with("pc_body") { raw.iter().map(|v| v.uv3).collect() } else { Vec::new() }, // app143
    })
}

#[cfg(test)]
mod tests142 {
    /// hud142 VIDNONE142 (#220): percent chances leave "nothing" for the remainder; full groups always pick.
    #[test]
    fn vidnone142_percent_pick() {
        let x = br#"<root><Table><G><Name>hat</Name><O><Chance>40</Chance></O><O><Chance>30</Chance></O></G><G><Name>face</Name><O><Chance>100</Chance></O></G></Table></root>"#;
        let t = sr_tables::Table::parse("t.xtbl", x).unwrap();
        let g: Vec<&sr_tables::Element> = t.records().iter().collect();
        let hat: Vec<&sr_tables::Element> = g[0].children.iter().filter(|c| c.name == "O").collect();
        let face: Vec<&sr_tables::Element> = g[1].children.iter().filter(|c| c.name == "O").collect();
        let (mut none, mut n) = (0, 0);
        for s0 in 1..2001u32 {
            let mut s = s0.wrapping_mul(2_654_435_761) | 1;
            if super::pick142(&hat, &mut s, true).is_none() { none += 1; }
            let mut s2 = s0.wrapping_mul(2_654_435_761) | 1;
            assert!(super::pick142(&face, &mut s2, true).is_some());
            let mut s3 = s0.wrapping_mul(2_654_435_761) | 1;
            assert!(super::pick142(&hat, &mut s3, false).is_some());
            n += 1;
        }
        let f = none as f32 / n as f32;
        println!("vidnone142: no hat {f:.3} (want ~0.30)");
        assert!((0.22..0.38).contains(&f), "{f}");
    }
}

#[cfg(test)]
mod tests {
    use super::body_triangle_under_tshirt;
    use glam::Vec3;

    #[test]
    fn creator_tee_envelope_only_culls_torso() {
        assert!(body_triangle_under_tshirt(
            Vec3::new(-0.1, 1.0, 0.0),
            Vec3::new(0.1, 1.0, 0.0),
            Vec3::new(0.0, 1.1, 0.1),
        ));
        assert!(!body_triangle_under_tshirt(
            Vec3::new(-0.1, 1.6, 0.0),
            Vec3::new(0.1, 1.6, 0.0),
            Vec3::new(0.0, 1.7, 0.1),
        ));
        assert!(!body_triangle_under_tshirt(
            Vec3::new(0.6, 1.0, 0.0),
            Vec3::new(0.7, 1.0, 0.0),
            Vec3::new(0.65, 1.1, 0.1),
        ));
    }
}

/// face117: the material's texture whose name contains `key` (e.g. `_specular`).
fn skin_map117(mesh: &CMesh, m: &cmesh::Material, key: &str) -> Option<String> {
    m.textures.iter().filter_map(|(_, i)| mesh.texture_names.get(*i)).find(|n| n.to_ascii_lowercase().contains(key)).cloned()
}

/// face117 (user s117 'player looks creepy vs retail'): morphed normals + retail skin spec / subsurface maps on SR1
/// characters. STILWATER_FACE117=0 = old (base normals, diffuse only).
pub fn face117() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FACE117").map_or(true, |v| v.trim() != "0"))
}
