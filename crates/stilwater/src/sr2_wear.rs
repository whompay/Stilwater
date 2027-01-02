// SPDX-License-Identifier: Apache-2.0
// sr2play55: helpers below made pub(crate) for sr2_player.rs (visibility only, no behaviour change)
//! SR2 retail customization (customization_items.xtbl, VERIFIED field names on retail bytes, wear50):
//! the SR2 player is ONE gender-neutral body mesh `cmBod_human` (player.xtbl VID_list) plus one
//! separate `cm*` .cmesh_pc per worn item (shirt, pants, shoes, hair ...). Every item wear option
//! lists `Obscured_VIDs`: global VIDs whose batches (on the body AND on other worn items) are not
//! drawn while it is worn. Gender = morph target 'body gender male' (player_creation.xtbl: neutral
//! 0.5, male full at 1) on the body and on each item's morph bank.

use sr_formats::sr2_tables::{Sr2Install, XElem};

/// Enable local SR2 hair and shop data when the required archives are present.
pub(crate) fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        if std::env::var("STILWATER_WEAR50").is_ok_and(|v| v.trim() == "0") {
            return false;
        }
        sr_formats::sr2_vpp::find_sr2_install().is_some_and(|dir| {
            ["common", "meshes", "pegs", "textures", "anims"]
                .iter()
                .all(|name| dir.join(format!("{name}.vpp_pc")).is_file())
        })
    })
}

pub(crate) fn creator_hair() -> &'static [(String, String)] {
    static STYLES: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
    if !enabled() { return &[]; }
    STYLES.get_or_init(|| {
        let Some(inst) = Sr2Install::find_default() else { return Vec::new() };
        let Some(meshes) = inst.vpps.iter().find(|v| v.path.as_deref()
            .and_then(std::path::Path::file_name).is_some_and(|n| n.eq_ignore_ascii_case("meshes.vpp_pc")))
        else { return Vec::new() };
        let strings = load_strings(&inst);
        let mut styles: Vec<_> = load_items(&inst).into_iter().filter(|item| {
            item.slot.eq_ignore_ascii_case("head hair")
                && !item.name.is_empty()
                && !item.name.to_ascii_lowercase().contains("placeholder")
                && pick_wear(item).is_some_and(|w| {
                    meshes.find(&format!("{}.cmesh_pc", w.mesh)).is_some()
                        && meshes.find(&format!("{}.g_cmesh_pc", w.mesh)).is_some()
                })
        }).map(|item| {
            let display = display_text(&strings, &item.display).unwrap_or_else(|| item.name.clone());
            (item.name, display)
        }).collect();
        styles.sort_by_cached_key(|(name, display)| (display.to_ascii_lowercase(), name.to_ascii_lowercase()));
        styles
    })
}

/// wear52: retail cloth masks named `*_P1.tga` / `*_P2.tga` (track pants B variants, T-shirt 'dirty') are pattern
/// masks like `*_P.tga` (same slot 0 of bb-cloth2).
pub(crate) fn p_digit_mask(l: &str) -> bool {
    let b = l.as_bytes();
    std::env::var("STILWATER_WEAR50").is_ok_and(|v| v.trim() == "1")
        && l.ends_with(".tga") && b.len() > 7 && b[b.len() - 5].is_ascii_digit() && b[b.len() - 6] == b'p' && b[b.len() - 7] == b'_'
}

/// One wear option mesh of a customization item.
#[derive(Debug, Clone, Default)]
pub(crate) struct WearMesh {
    pub wear: String,
    /// lower-case stem, e.g. `cmsui_ujumpsui02`
    pub mesh: String,
    pub morph: Option<String>,
    pub vid_list: Vec<u32>,
    pub obscured: Vec<u32>,
    pub obscured_slots: Vec<String>,
    /// wear51: Wear_Option Active_Flags (Comparison yes) / Required_Flags / Incompatible_Flags
    pub active: Vec<String>,
    pub required: Vec<String>,
    pub incompat: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct WearVariant {
    pub name: String,
    pub price: i32,
    pub materials: Vec<String>,
    /// wear52: retail string key (`<Variant><Name>`, e.g. CUST_VARIANT_TRACK_A2)
    pub display: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CustItem {
    pub name: String,
    pub slot: String,
    pub base_price: i32,
    pub wears: Vec<WearMesh>,
    pub variants: Vec<WearVariant>,
    /// wear51: item Default_Colors_Grid Clothing_Color names (R, G, B pattern channels)
    pub default_colors: Vec<String>,
    /// wear52: retail string key (`<DisplayName>`, e.g. CUST_ITEM_TRACK_PANTS)
    pub display: String,
}

/// wear52: retail SR2 string table `static_US.le_strings` (VERIFIED layout on retail bytes, wear52_items_dump):
/// LE header u32 magic a84c7f73, u16 version 1, u16 buckets (1024), u32 strings (12250); per bucket (u32 count,
/// u32 offset) -> count u32 record offsets; record = BIG-endian u32 hash (volition crc of the lower-case key,
/// bucket = hash & 1023) + UTF-16BE text, 0-terminated. Returns hash -> text.
pub(crate) fn load_strings(inst: &Sr2Install) -> HashMap<u32, String> {
    let mut out = HashMap::new();
    let Some(d) = inst.read("static_US.le_strings") else { return out };
    let u32le = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if u32le(0) != Some(0xa84c_7f73) { return out; }
    let nb = d.get(6..8).map_or(0, |b| u16::from_le_bytes([b[0], b[1]])) as usize;
    for b in 0..nb {
        let (Some(n), Some(off)) = (u32le(12 + 8 * b), u32le(16 + 8 * b)) else { break };
        for k in 0..n as usize {
            let Some(o) = u32le(off as usize + 4 * k).map(|o| o as usize) else { break };
            let Some(h) = d.get(o..o + 4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]])) else { continue };
            let mut u = Vec::new();
            let mut e = o + 4;
            while let Some(c) = d.get(e..e + 2).map(|x| u16::from_be_bytes([x[0], x[1]])) { if c == 0 { break; } u.push(c); e += 2; }
            out.insert(h, String::from_utf16_lossy(&u));
        }
    }
    out
}

/// wear52: retail display text for a string key (CUST_ITEM_*), None if the table has none.
pub(crate) fn display_text(strings: &HashMap<u32, String>, key: &str) -> Option<String> {
    if key.is_empty() { return None; }
    strings.get(&sr_formats::sr2_charmesh::sr2_name_crc(key)).filter(|t| !t.trim().is_empty()).cloned()
}

pub(crate) fn stem(f: &str) -> String {
    let f = f.trim().to_ascii_lowercase();
    f.trim_end_matches(".cmeshx").trim_end_matches(".morphx").trim_end_matches(".cmesh_pc").trim_end_matches(".morph_pc").to_string()
}

fn nums(s: &str) -> Vec<u32> {
    s.split_whitespace().filter_map(|x| x.parse().ok()).collect()
}

pub(crate) fn texts<'a>(e: &'a XElem, out: &mut Vec<&'a XElem>, name: &str) {
    for c in &e.children {
        if c.name.eq_ignore_ascii_case(name) { out.push(c); } else { texts(c, out, name); }
    }
}

/// wear51: every retail customization item (customization_items.xtbl).
pub(crate) fn load_items(inst: &Sr2Install) -> Vec<CustItem> {
    let Ok(x) = inst.xtbl("customization_items") else { return Vec::new() };
    let mut out = Vec::new();
    for r in x.records().iter().filter(|r| r.name.eq_ignore_ascii_case("Customization_Item")) {
        let mut it = CustItem { name: r.get("Name").unwrap_or("").to_string(), slot: r.get("Slot").unwrap_or("").to_string(), base_price: r.i32("Base_Price").unwrap_or(0), display: r.get("DisplayName").unwrap_or("").to_string(), ..Default::default() };
        if let Some(wo) = r.child("Wear_Options") {
            for w in wo.children_named("Wear_Option") {
                let flags = |tag: &str, item: &str| -> Vec<String> {
                    let mut v = Vec::new();
                    if let Some(t) = w.child(tag) { for c in t.children_named(item) { if c.get("Comparison").is_none_or(|x| !x.eq_ignore_ascii_case("no")) && let Some(f) = c.str("Flag") { v.push(f.to_ascii_lowercase()); } } }
                    v
                };
                let (active, required, incompat) = (flags("Active_Flags", "Active_Flag"), flags("Required_Flags", "Required_Flag"), flags("Incompatible_Flags", "Incompatible_Flag"));
                let mut mis = Vec::new();
                texts(w, &mut mis, "Mesh_Information");
                for m in mis {
                    let mut ov = Vec::new();
                    texts(m, &mut ov, "VID");
                    let mut os = Vec::new();
                    if let Some(s) = m.child("Obscured_slots") { for c in &s.children { let t: String = c.children.iter().map(|x| x.text().to_string()).chain(std::iter::once(c.text().to_string())).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" "); if !t.is_empty() { os.push(t); } } }
                    it.wears.push(WearMesh {
                        wear: w.get("Name").unwrap_or("").to_string(),
                        mesh: stem(m.get("Mesh_Filename/Filename").unwrap_or("")),
                        morph: m.str("Morph_Filename/Filename").map(stem),
                        vid_list: nums(m.get("VID_List").unwrap_or("")),
                        obscured: ov.iter().filter_map(|v| v.text().parse().ok()).collect(),
                        obscured_slots: os,
                        active: active.clone(),
                        required: required.clone(),
                        incompat: incompat.clone(),
                    });
                }
            }
        }
        if let Some(g) = r.child("Default_Colors_Grid") {
            let mut cs = Vec::new();
            texts(g, &mut cs, "Clothing_Color");
            it.default_colors = cs.iter().map(|c| c.text().to_string()).filter(|c| !c.is_empty()).collect();
        }
        if let Some(vs) = r.child("Variants") {
            for v in vs.children_named("Variant") {
                let mut me = Vec::new();
                texts(v, &mut me, "Material");
                it.variants.push(WearVariant { name: v.get("Mesh_Variant_Info/Variant_Name").unwrap_or(v.get("Name").unwrap_or("")).to_string(), price: v.i32("Price").unwrap_or(0), materials: me.iter().map(|m| m.text().to_string()).filter(|s| !s.is_empty()).collect(), display: v.get("Name").unwrap_or("").to_string() });
            }
        }
        out.push(it);
    }
    out
}

/// One worn item: retail default (customization_default_items.xtbl) or a pick.
#[derive(Debug, Clone)]
pub(crate) struct Worn {
    pub item: String,
    /// wear option mesh stem
    pub mesh: String,
    pub variant: String,
    pub colors: Vec<String>,
    /// customization_items Slot (lower case; filled when resolved)
    pub slot: String,
}

/// wear51: retail default outfit for `female` (customization_default_items.xtbl: rows with no
/// Gender apply to both).
pub(crate) fn default_outfit(inst: &Sr2Install, female: bool) -> Vec<Worn> {
    let Ok(x) = inst.xtbl("customization_default_items") else { return Vec::new() };
    let mut out = Vec::new();
    for r in x.records() {
        let mut ds = Vec::new();
        texts(r, &mut ds, "Default");
        for d in ds {
            let g = d.get("Gender").unwrap_or("").to_ascii_lowercase();
            if !g.is_empty() && (g == "female") != female { continue; }
            let mut cs = Vec::new();
            texts(d, &mut cs, "Color");
            out.push(Worn { item: d.get("Item").unwrap_or("").to_string(), mesh: stem(d.get("Wear_Option").unwrap_or("")), variant: d.get("Variant").unwrap_or("").to_string(), colors: cs.iter().map(|c| c.text().to_string()).collect(), slot: String::new() });
        }
    }
    out
}

/// wear51: player body VID list (player.xtbl Mesh cmBod_human, 'pc body').
pub(crate) fn body_vids(inst: &Sr2Install) -> Vec<u32> {
    let Ok(x) = inst.xtbl("player") else { return Vec::new() };
    let Some(r) = x.get("cmBod_human") else { return Vec::new() };
    let mut v = Vec::new();
    texts(r, &mut v, "VID_list");
    v.first().map(|e| nums(e.text())).unwrap_or_default()
}

// ------------------------------------------------------------------ wear51: SR2 player body

use glam::{Mat4, Vec3};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, channel};

/// wear51: retail player_presets.xtbl row (face/hair/skin of the SR2 player).
#[derive(Debug, Clone, Default)]
pub(crate) struct Preset {
    pub name: String,
    pub female: bool,
    pub hair: String,
    pub facial: Vec<String>,
    pub hair_color: String,
    pub skin: String,
    pub morphs: Vec<(String, f32)>,
    pub eye_mesh: String,
    pub eye_variant: String,
    pub teeth_mesh: String,
    pub teeth_variant: String,
}

/// wear51: preset by name (STILWATER_WEAR50_PRESET, e.g. male_black / female_white). Default
/// GUESSED male_white ('male short parted left 1' = visible hair; retail Default=yes is male_black
/// with stubble).
pub(crate) fn load_preset(inst: &Sr2Install) -> Option<Preset> {
    // wear51: creator race (set_creator_look) wins over the env / default
    let want = state().lock().ok().and_then(|s| s.preset.clone()).or_else(|| std::env::var("STILWATER_WEAR50_PRESET").ok()).unwrap_or_else(|| "male_white".into());
    let x = inst.xtbl("player_presets").ok()?;
    let r = x.get(want.trim()).or_else(|| x.records().first())?;
    let mut fh = Vec::new();
    texts(r, &mut fh, "Facial_Hair_Element");
    let mut pe = Vec::new();
    texts(r, &mut pe, "Preset_Element");
    Some(Preset {
        name: r.get("Name").unwrap_or("").to_string(),
        female: r.get("Gender").is_some_and(|g| g.eq_ignore_ascii_case("female")),
        hair: r.get("Hair").unwrap_or("").to_string(),
        facial: fh.iter().filter_map(|e| e.str("Hair")).map(|s| s.to_string()).collect(),
        hair_color: r.get("Hair_Color_Primary").unwrap_or("Black").to_string(),
        skin: r.get("Skin_Color").unwrap_or("").to_string(),
        morphs: pe.iter().filter_map(|e| Some((e.str("Morph_Name")?.to_string(), e.f32("Value").unwrap_or(1.0)))).collect(),
        eye_mesh: stem(r.get("Eye_Mesh").unwrap_or("cmEye_humanEyes")),
        eye_variant: r.get("Eye_Variant").unwrap_or("").to_string(),
        teeth_mesh: stem(r.get("Teeth_Mesh").unwrap_or("cmTet_humanTeeth")),
        teeth_variant: r.get("Teeth_Variant").unwrap_or("").to_string(),
    })
}

/// wear51: everything the player wears: retail default clothes + the preset's eyes, teeth, hair,
/// facial hair (colour = preset hair colour).
pub(crate) fn player_outfit(inst: &Sr2Install, p: &Preset) -> Vec<Worn> {
    let mut v = default_outfit(inst, p.female);
    let hc = vec![p.hair_color.clone(); 3];
    v.push(Worn { item: "human eyes".into(), mesh: p.eye_mesh.clone(), variant: p.eye_variant.clone(), colors: Vec::new(), slot: String::new() });
    v.push(Worn { item: "human teeth".into(), mesh: p.teeth_mesh.clone(), variant: p.teeth_variant.clone(), colors: Vec::new(), slot: String::new() });
    if let Ok(h) = std::env::var("STILWATER_WEAR50_HAIR") { v.push(Worn { item: h, mesh: String::new(), variant: String::new(), colors: hc.clone(), slot: String::new() }); }
    else if !p.hair.is_empty() { v.push(Worn { item: p.hair.clone(), mesh: String::new(), variant: String::new(), colors: hc.clone(), slot: String::new() }); }
    for f in &p.facial { v.push(Worn { item: f.clone(), mesh: String::new(), variant: String::new(), colors: hc.clone(), slot: String::new() }); }
    v
}

/// wear51: slots of head pieces (customization_items Slot).
pub(crate) const HEAD_SLOTS: [&str; 10] = ["head hair", "eyebrows", "eyes", "teeth", "eyelashes", "beard", "mustache", "sideburns", "5 o-clock shadow", "headwear"];

fn sr2_main_rig() -> Option<sr_anim::Rig> {
    crate::sr2_peds::load_rig2()
}

/// wear51: one mesh of the player: parse, morph (gender/race, LOD0), visible batches, colours.
pub(crate) fn build_mesh(inst: &Sr2Install, mname: &str, morph_w: &[(u32, f32)], keep: &dyn Fn(u16) -> bool, materials: &[String], colors: &[[f32; 3]], skin: Option<[f32; 3]>, parts: &mut Vec<crate::sr2_peds::CpuPart>, textures: &mut Vec<std::sync::Arc<sr_render::TextureData>>, body_skin: &mut Vec<([f32; 3], [u16; 4], [f32; 4])>) -> String {
    use sr_formats::sr2_charmesh::{parse_sr2_charmesh, sr2_name_crc};
    let (Some(c), Some(g)) = (inst.read(&format!("{mname}.cmesh_pc")), inst.read(&format!("{mname}.g_cmesh_pc"))) else { return format!("{mname}: NOT FOUND") };
    if mname.starts_with("cmdec") && std::env::var("STILWATER_FACE66_DBG").is_ok_and(|x| x.trim() == "hide") { return format!("{mname}: face66 DBG hidden"); } // face66 diag
    let mut m = match parse_sr2_charmesh(&c, &g) { Ok(m) => m, Err(e) => return format!("{mname}: parse {e}") };
    // sr2morph60: eye colour = variant material swap. cmEye_humanEyes has 7 materials (one per 'human eyes' variant,
    // VERIFIED wear52_items_dump job 6905) but its one batch names only m0 (brown) with no alternatives -> offer the
    // variant's material as the batch alternative (eyes only; the general rule for other items is GUESSED, not done).
    if crate::sr2_morph60::on() && mname.starts_with("cmeye_") {
        let want: Vec<u16> = materials.iter().filter_map(|n| m.materials.iter().position(|x| x.name_crc == sr2_name_crc(n)).map(|i| i as u16)).collect();
        for l in &mut m.lods { for sm in &mut l.submeshes { for &w in &want { if w != sm.material && !sm.alt_materials.contains(&w) { sm.alt_materials.push(w); } } } }
    }
    // morph: <mesh>_pc.morph_pc bank (vertex count = LOD0, VERIFIED wear51_dump)
    let mut mh = 0;
    if let Ok(mo) = sr_formats::sr2_morph::load_sr2_morph(inst, &format!("{mname}_pc"))
        && let Some(l) = m.lods.first_mut()
    {
        let mut pos: Vec<[f32; 3]> = l.vertices.iter().map(|v| v.pos).collect();
        let mut nrm: Vec<[f32; 3]> = l.vertices.iter().map(|v| v.normal).collect();
        for &(h, w) in morph_w { mh += mo.apply(h, w, &mut pos, Some(&mut nrm)); }
        if crate::fem157::chest_active() { let base: Vec<[f32; 3]> = l.vertices.iter().map(|v| v.pos).collect(); crate::fem157::chest_mesh(mname, &mo, &base, &mut pos, &mut nrm); } // fem157: chest slider
        for (v, (p, n)) in l.vertices.iter_mut().zip(pos.iter().zip(&nrm)) {
            v.pos = *p;
            let k = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-6);
            v.normal = [n[0] / k, n[1] / k, n[2] / k];
        }
    }
    // wear51: skin transfer. Some items (e.g. cmDecLAE_Matt arm tattoo) have vertices with no bone
    // weights / root-only -> they stayed in the bind pose (LOOKED p_05: tattoo sleeve floating beside
    // the arm). Such vertices copy joints + weights of the nearest cmbod_human vertex (GUESSED fix).
    let mut nfix = 0;
    if let Some(l) = m.lods.first_mut() {
        if mname == "cmbod_human" {
            body_skin.clear();
            body_skin.extend(l.vertices.iter().map(|v| (v.pos, v.joints, v.weights)));
        } else if !body_skin.is_empty() {
            for v in l.vertices.iter_mut() {
                let sw: f32 = v.weights.iter().sum();
                let force66 = mname.starts_with("cmdec") && std::env::var("STILWATER_FACE66_DBG").is_ok_and(|x| x.trim() == "bodyskin"); // face66 diag
                if mname.starts_with("cmdec") && std::env::var("STILWATER_FACE66_DBG").is_ok_and(|x| x.trim() == "head") { v.joints = [19, 0, 0, 0]; v.weights = [1.0, 0.0, 0.0, 0.0]; nfix += 1; continue; } // face66 diag
                if !force66 && sw > 1e-4 && v.joints.iter().zip(&v.weights).any(|(&j, &w)| j != 0 && w > 1e-4) { continue; }
                let d2 = |a: &[f32; 3]| (a[0] - v.pos[0]).powi(2) + (a[1] - v.pos[1]).powi(2) + (a[2] - v.pos[2]).powi(2);
                if let Some(b) = body_skin.iter().min_by(|a, b| d2(&a.0).total_cmp(&d2(&b.0))) {
                    v.joints = b.1;
                    v.weights = b.2;
                    nfix += 1;
                }
            }
        }
    }
    let mut schemes: HashMap<u32, HashMap<String, [f32; 3]>> = HashMap::new();
    let mut vals: HashMap<String, [f32; 3]> = HashMap::new();
    // wear51: 4 colours = a player_creation_hair_color grid -> gradient A..D only (scheme_tint would take Diffuse_Color_R first)
    if colors.len() == 3 {
        for (k, n) in ["diffuse_color_r", "diffuse_color_g", "diffuse_color_b"].iter().enumerate() { vals.insert(n.to_string(), colors[k]); }
    }
    if let Some(c0) = colors.first() {
        for (k, n) in ["primary_gradient_color_a", "primary_gradient_color_b", "primary_gradient_color_c", "primary_gradient_color_d"].iter().enumerate() { vals.insert(n.to_string(), *colors.get(k).unwrap_or(c0)); }
        // sr2fix57: MOUTH57 makeup decals (bb-makeup1 lipstick / eye shadow) read Primary/Secondary_Color (retail default Makeup_Color_Grid "Red 2","Red 1"); without them the material placeholder = dark lips
        if crate::sr2fix57::on("STILWATER_MOUTH57") { vals.insert("primary_color".into(), *c0); vals.insert("secondary_color".into(), *colors.get(1).unwrap_or(c0)); }
    }
    let mut matched = 0;
    for mat in materials {
        let crc = sr2_name_crc(mat);
        if m.materials.iter().any(|x| x.name_crc == crc) { matched += 1; }
        schemes.insert(crc, vals.clone());
    }
    if let Some(s) = skin {
        for x in &m.materials { schemes.entry(x.name_crc).or_default().insert("pigment_color".into(), s); }
    }
    let (mdraws, tex) = match crate::sr2_assets::cmesh_draws(&c) {
        Some((_, d)) => { let t = crate::sr2_assets::textures_for(&d, &[mname]); (d, t) }
        None => (Vec::new(), Vec::new()),
    };
    textures.extend(tex);
    let nb = m.lods.first().map_or(0, |l| l.submeshes.len());
    // wear51: per batch (vids, tris, material, skip) for the log
    let sms: Vec<String> = m.lods.first().map(|l| l.submeshes.iter().map(|x| format!("{:?}:{}t:m{}{}{}", x.vids, x.index_count / 3, x.material, if x.vids.is_empty() || x.vids.iter().any(|&v| keep(v as u16)) { "" } else { ":HID" }, if mdraws.get(x.material as usize).is_some_and(|d| d.skip) { ":SKIP" } else { "" })).collect()).unwrap_or_default();
    let lods = crate::sr2_peds::mesh_to_lods51(&m, keep, &mdraws, &schemes);
    let mut tris = 0;
    let mut nd = 0;
    if let Some(l0) = lods.into_iter().next() {
        for mut p in l0 {
            tris += p.indices.len() / 3;
            nd += p.draws.len();
            p.name = format!("{mname}_{}", p.name);
            parts.push(p);
        }
    }
    format!("{mname}: {tris} tris, {nd}/{nb} batches drawn, skin-transfer {nfix} verts, morph deltas {mh}, variant materials {matched}/{} in mesh, verts {}, batches {:?}", materials.len(), m.lods.first().map_or(0, |l| l.vertices.len()), sms.iter().take(16).collect::<Vec<_>>())
}

/// wear51: the SR2 player body (CPU side, loader thread): cmBod_human + preset + retail default outfit.
/// wear51: SR2 morph weights of the player (gender + preset + creator sliders). hairfit137: shared with head_skin2.
pub(crate) fn morph_w_for(inst: &Sr2Install, p: &Preset, sliders: &[(String, f32)]) -> Vec<(u32, f32)> {
    use sr_formats::sr2_charmesh::sr2_name_crc;
    let g = if p.female { "female" } else { "male" };
    let mut morph_w: Vec<(u32, f32)> = vec![(sr2_name_crc(&format!("body gender {g}")), 1.0), (sr2_name_crc(&format!("face gender {g}")), 1.0)];
    for (n, w) in &p.morphs { morph_w.push((sr2_name_crc(n), *w)); }
    // wear51: creator sliders (fat / muscle / face sliders with SR2 names)
    let sw = slider_weights(&morph_infos(inst), sliders);
    if !sliders.is_empty() { log::info!("wear51: creator sliders {:?} -> {} SR2 morph keys", sliders, sw.len()); }
    morph_w.extend(sw);
    morph_w
}

/// hairfit137 (USER s137: SR2 hair floats a few mm over the SR1 head). Wear50::push pins the SR2 hair to the SR1
/// head JOINT, but the SR1 head is another shape: test hairfit137_gap (job scene12 13821) - clipper cuts sit 0.4-1.0 mm
/// on the SR2 scalp they were made for, but -11..+13 mm (median ~6 mm, floating) off the SR1 scalp. Fix: each SR2 head
/// skin vertex finds the SR1 scalp along its normal (offset D); each hair vertex moves by the distance-weighted D of its
/// 8 nearest SR2 skin vertices = the hair keeps its retail height over the scalp. Method GUESSED (no retail SR1<->SR2
/// mapping exists). STILWATER_HAIRFIT137=0 = old rigid joint offset.
pub(crate) fn hairfit137_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HAIRFIT137").map_or(true, |v| v.trim() != "0"))
}

/// hairfit137: SR1 head triangles (bind pose, morphed) above the neck, without hair items and eyeballs.
pub(crate) fn sr1_head_tris(ch: &sr_character::Character, head_y: f32) -> Vec<[Vec3; 3]> {
    let mut out = Vec::new();
    for p in &ch.parts {
        let m = p.mesh.to_ascii_lowercase();
        if ["htop", "heyeb", "hsbur", "hbear", "hmust", "pc_eyeball"].iter().any(|x| m.starts_with(x)) { continue; }
        for t in p.indices.chunks_exact(3) {
            let v = |i: u32| p.vertices.get(i as usize).map(|v| Vec3::from(v.position));
            let (Some(a), Some(b), Some(c)) = (v(t[0]), v(t[1]), v(t[2])) else { continue };
            if a.y > head_y - 0.14 && b.y > head_y - 0.14 && c.y > head_y - 0.14 { out.push([a, b, c]); }
        }
    }
    out
}

/// hairfit137: SR2 cmBod_human LOD0 (position, normal) morphed like the player, mirrored like the uploaded parts.
pub(crate) fn head_skin2(inst: &Sr2Install) -> Vec<(Vec3, Vec3)> {
    let Some(p) = load_preset(inst) else { return Vec::new() };
    let sliders = state().lock().map(|s| s.sliders.clone()).unwrap_or_default();
    let morph_w = morph_w_for(inst, &p, &sliders);
    let (Some(c), Some(g)) = (inst.read("cmbod_human.cmesh_pc"), inst.read("cmbod_human.g_cmesh_pc")) else { return Vec::new() };
    let Ok(m) = sr_formats::sr2_charmesh::parse_sr2_charmesh(&c, &g) else { return Vec::new() };
    let Some(l) = m.lods.first() else { return Vec::new() };
    let mut pos: Vec<[f32; 3]> = l.vertices.iter().map(|v| v.pos).collect();
    let mut nrm: Vec<[f32; 3]> = l.vertices.iter().map(|v| v.normal).collect();
    if let Ok(mo) = sr_formats::sr2_morph::load_sr2_morph(inst, "cmbod_human_pc") {
        for &(h, w) in &morph_w { mo.apply(h, w, &mut pos, Some(&mut nrm)); }
    }
    let sx = if crate::sr2_peds::mirror51() { -1.0 } else { 1.0 };
    pos.iter().zip(&nrm).map(|(p, n)| (Vec3::new(p[0] * sx, p[1], p[2]), Vec3::new(n[0] * sx, n[1], n[2]).normalize_or_zero())).collect()
}

/// hairfit137: two-sided ray / triangle (Moller-Trumbore), signed distance along `d`.
pub(crate) fn ray_tri137(o: Vec3, d: Vec3, t: &[Vec3; 3]) -> Option<f32> {
    let (e1, e2) = (t[1] - t[0], t[2] - t[0]);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-12 { return None; }
    let inv = 1.0 / det;
    let s = o - t[0];
    let u = s.dot(p) * inv;
    if !(-1e-4..=1.0 + 1e-4).contains(&u) { return None; }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < -1e-4 || u + v > 1.0 + 1e-4 { return None; }
    Some(e2.dot(q) * inv)
}

/// hairfit137: move the SR2 hair parts (SR2 space) so they sit on the SR1 scalp. `shift` = SR1 head anchor - SR2 head
/// anchor (the Wear50::push offset), `head_y1` = SR1 head joint height. Returns a log line.
pub(crate) fn conform137(parts: &mut [crate::sr2_peds::CpuPart], skin2: &[(Vec3, Vec3)], tris1: &[[Vec3; 3]], shift: Vec3, head_y1: f32) -> String {
    let mut field: Vec<(Vec3, Vec3, Vec3)> = Vec::new();
    let mut miss = 0;
    let clear = std::env::var("STILWATER_HAIRFIT137_CLEAR").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(4.0).clamp(0.0, 10.0) * 0.001;
    let mut nclear = 0usize;
    for &(p, n) in skin2 {
        let q = p + shift;
        if q.y < head_y1 - 0.10 || n == Vec3::ZERO { continue; }
        let mut best: Option<f32> = None;
        for t in tris1 {
            if let Some(tt) = ray_tri137(q, n, t) && tt.abs() < 0.04 && best.is_none_or(|b| tt.abs() < b.abs()) { best = Some(tt); }
        }
        match best { Some(t) => field.push((q, n * t, n)), None => miss += 1 }
    }
    if field.len() < 50 { return format!("hairfit137: skipped (skin offsets {} miss {miss}, SR1 tris {})", field.len(), tris1.len()); }
    let (mut nv, mut sum, mut max) = (0usize, 0.0f32, 0.0f32);
    for part in parts.iter_mut() {
        for v in part.verts.iter_mut() {
            let q = Vec3::from(v.position) + shift;
            let mut near = [(f32::MAX, 0usize); 8];
            for (i, (s, _, _)) in field.iter().enumerate() {
                let d2 = q.distance_squared(*s);
                if d2 < near[7].0 {
                    let mut k = 7;
                    while k > 0 && near[k - 1].0 > d2 { near[k] = near[k - 1]; k -= 1; }
                    near[k] = (d2, i);
                }
            }
            let (mut acc, mut nacc, mut wsum) = (Vec3::ZERO, Vec3::ZERO, 0.0f32);
            for &(d2, i) in near.iter().filter(|x| x.0 < f32::MAX) {
                let w = 1.0 / (d2 + 0.005 * 0.005);
                acc += field[i].1 * w;
                nacc += field[i].2 * w;
                wsum += w;
            }
            if wsum <= 0.0 { continue; }
            let mut off = acc / wsum;
            // hairfit137b: at the fitted ~1 mm the SR1 skin (other tessellation) poked through the clipper cuts in patches
            // (LOOKED out/s137/hairfit137 first sheet). Keep each scalp-layer vertex >= `clear` over the SR1 surface along
            // the local skin normal. 4 mm GUESSED, LOOKED: 2 mm and 3 mm still showed skin patches on the clipper cuts, 4 mm clean
            // (out/s137/hairfit137/hairfit137_ab3.jpg, h0_zoom.jpg). STILWATER_HAIRFIT137_CLEAR=<mm> to tune.
            let n = nacc.normalize_or_zero();
            if clear > 0.0 && n != Vec3::ZERO {
                let q2 = q + off;
                let mut best: Option<f32> = None;
                for t in tris1 {
                    if let Some(tt) = ray_tri137(q2, n, t) && tt.abs() < 0.03 && best.is_none_or(|b| tt.abs() < b.abs()) { best = Some(tt); }
                }
                if let Some(t) = best && -t < clear && clear + t < 0.01 { off += n * (clear + t); nclear += 1; } // lift <= 1 cm (a deeper hit = another surface, e.g. ear)
            }
            v.position = (Vec3::from(v.position) + off).into();
            nv += 1;
            sum += off.length();
            max = max.max(off.length());
        }
    }
    // hairfit137c (USER s137 13:16: small bald spots on top of short cuts, camera dependent): SR1 skin VERTICES poke
    // through the middle of big hair triangles (the per-vertex clearance above only tests hair vertices). For every SR1
    // head vertex that projects inside a hair triangle and lies above it (or closer than clear2 under it), push that
    // triangle's 3 vertices out along the face normal (barycentric weights), 6 rounds. clear2 2 mm GUESSED.
    let clear2 = clear * 0.5;
    let mut skin1: Vec<Vec3> = tris1.iter().flat_map(|t| t.iter().copied()).filter(|p| p.y > head_y1 - 0.02).collect();
    skin1.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)).then(a.z.total_cmp(&b.z)));
    skin1.dedup();
    let mut npush = 0usize;
    for _round in 0..6 {
        let mut moved = 0usize;
        for part in parts.iter_mut() {
            let mut delta = vec![Vec3::ZERO; part.verts.len()];
            let mut dw = vec![0.0f32; part.verts.len()];
            for t in part.indices.chunks_exact(3) {
                let ix = [t[0] as usize, t[1] as usize, t[2] as usize];
                if ix.iter().any(|&i| i >= part.verts.len()) { continue; }
                let p: [Vec3; 3] = ix.map(|i| Vec3::from(part.verts[i].position) + shift);
                let vn: Vec3 = ix.iter().map(|&i| Vec3::from(part.verts[i].normal)).sum();
                let mut n = (p[1] - p[0]).cross(p[2] - p[0]);
                let area2 = n.length();
                if area2 < 1e-10 { continue; }
                n /= area2;
                if n.dot(vn) < 0.0 { n = -n; }
                let (lo, hi) = (p[0].min(p[1]).min(p[2]) - Vec3::splat(0.01), p[0].max(p[1]).max(p[2]) + Vec3::splat(0.01));
                let mut need = 0.0f32;
                let mut bw = Vec3::ZERO;
                for &sv in &skin1 {
                    if sv.cmplt(lo).any() || sv.cmpgt(hi).any() { continue; }
                    let h = (sv - p[0]).dot(n); // skin height over the hair plane (>0 = skin outside the hair)
                    if h < -clear2 - 0.006 { continue; }
                    let q = sv - n * h;
                    // barycentric of q
                    let (v0, v1, v2) = (p[1] - p[0], p[2] - p[0], q - p[0]);
                    let (d00, d01, d11, d20, d21) = (v0.dot(v0), v0.dot(v1), v1.dot(v1), v2.dot(v0), v2.dot(v1));
                    let den = d00 * d11 - d01 * d01;
                    if den.abs() < 1e-14 { continue; }
                    let b1 = (d11 * d20 - d01 * d21) / den;
                    let b2 = (d00 * d21 - d01 * d20) / den;
                    let b0 = 1.0 - b1 - b2;
                    if b0 < 0.0 || b1 < 0.0 || b2 < 0.0 { continue; }
                    let want = h + clear2;
                    if want > need { need = want; bw = Vec3::new(b0, b1, b2); }
                }
                if need > 0.0 && need < 0.012 {
                    // move so the plane rises by `need` at the skin point: per-vertex share ~ barycentric, at least 1/3
                    for k in 0..3 {
                        let w = (bw[k] * 1.5).max(0.34).min(1.0);
                        let d = n * (need * w);
                        if d.length() > delta[ix[k]].length() { delta[ix[k]] = d; }
                        dw[ix[k]] = 1.0;
                    }
                }
            }
            // hairfit137d: weld - UV-seam duplicates of one position must move together (else thin skin-coloured cracks,
            // LOOKED poke_sheet.jpg th0_90 / eh0_0). Group = position quantised to 0.05 mm, delta = the group's largest.
            let mut groups: HashMap<[i32; 3], (Vec3, f32)> = HashMap::new();
            let qk = |p: [f32; 3]| [(p[0] * 20000.0).round() as i32, (p[1] * 20000.0).round() as i32, (p[2] * 20000.0).round() as i32];
            for (v, (d, w)) in part.verts.iter().zip(delta.iter().zip(&dw)) {
                if *w <= 0.0 { continue; }
                let g = groups.entry(qk(v.position)).or_insert((Vec3::ZERO, 0.0));
                if d.length() > g.0.length() { g.0 = *d; }
                g.1 = 1.0;
            }
            for v in part.verts.iter_mut() {
                if let Some((d, _)) = groups.get(&qk(v.position)) { v.position = (Vec3::from(v.position) + *d).into(); moved += 1; }
            }
        }
        npush += moved;
        if moved == 0 { break; }
    }
    format!("hairfit137: {nv} hair verts moved ({nclear} lifted, {npush} skin-poke pushes to {:.1} mm clearance), mean {:.1} mm max {:.1} mm (skin offsets {} miss {miss}, SR1 tris {})", clear * 1000.0, sum * 1000.0 / nv.max(1) as f32, max * 1000.0, field.len(), tris1.len())
}

fn build_player(hair_only: bool) -> Option<(crate::sr2_peds::CpuBody, sr_anim::Rig)> {
    use sr_formats::sr2_charmesh::{Sr2ColorPools, sr2_name_crc};
    let t0 = std::time::Instant::now();
    let rig = sr2_main_rig()?;
    let inst = Sr2Install::find_default()?;
    let items = load_items(&inst);
    if items.is_empty() { return None; }
    let pools = Sr2ColorPools::load(&inst);
    // wear51: current outfit (store picks) or, first time, preset + retail default (+ STILWATER_WEAR50_ITEMS 'a;b')
    let (build_version, mut outfit, pending_head, sliders) = {
        let s = state().lock().ok()?;
        (s.version, s.outfit.clone(), s.pending_head.clone(), s.sliders.clone())
    };
    let p = load_preset(&inst)?;
    let first = outfit.is_empty();
    if first {
        outfit = player_outfit(&inst, &p);
        for w in &mut outfit { if let Some(it) = items.iter().find(|i| i.name.eq_ignore_ascii_case(&w.item)) { w.slot = it.slot.to_ascii_lowercase(); } }
        if hair_only {
            outfit.retain(|w| w.slot != "head hair");
        }
    }
    // wear51: creator head items replace the worn piece of their slot (only items SR2 has)
    for (name, cols) in pending_head {
        if name.is_empty() {
            outfit.retain(|w| w.slot != "head hair");
            continue;
        }
        let Some(it) = items.iter().find(|i| i.name.eq_ignore_ascii_case(&name)) else { log::info!("wear51: creator item '{name}' not an SR2 item - kept the SR2 piece"); continue };
        let slot = it.slot.to_ascii_lowercase();
        outfit.retain(|w| !w.slot.eq_ignore_ascii_case(&slot));
        outfit.push(Worn { item: it.name.clone(), mesh: String::new(), variant: String::new(), colors: cols, slot });
    }
    let morph_w = morph_w_for(&inst, &p, &sliders);
    // resolve items -> (mesh, obscured, materials, colours)
    struct R { mesh: String, slot: String, obscured: Vec<u32>, materials: Vec<String>, colors: Vec<[f32; 3]> }
    let mut rs: Vec<R> = Vec::new();
    let mut hair_grid: HashMap<String, Vec<String>> = HashMap::new();
    if let Ok(x) = inst.xtbl("player_creation_hair_color") {
        for r in x.records() {
            let mut cs = Vec::new();
            texts(r, &mut cs, "Color");
            if let Some(n) = r.get("Name") { hair_grid.insert(n.to_ascii_lowercase(), cs.iter().map(|c| c.text().to_string()).collect()); }
        }
    }
    let mut missing: Vec<String> = Vec::new();
    for w in outfit.iter().filter(|w| !hair_only || w.slot.eq_ignore_ascii_case("head hair")) {
        let Some(it) = items.iter().find(|i| i.name.eq_ignore_ascii_case(&w.item)) else { missing.push(format!("item '{}'", w.item)); continue };
        // GUESSED: no mesh named -> the item's LAST wear option mesh (hair: 2nd mesh = the named cut)
        let wm = if !w.mesh.is_empty() {
            it.wears.iter().find(|m| m.mesh == w.mesh).or_else(|| pick_wear(it))
        } else if hair_only {
            if crate::sr2clothes188::hat() { it.wears.first() } else { pick_wear(it) } // sr2clothes188: first = the cut under a hat
        } else {
            pick_flags(it, &flags_of(&outfit, &items, &w.item))
        };
        let Some(wm) = wm else { continue };
        let var = it.variants.iter().find(|v| v.name.eq_ignore_ascii_case(&w.variant)).or(it.variants.first());
        let mut colors: Vec<[f32; 3]> = Vec::new();
        let dc;
        let wc = if w.colors.is_empty() { dc = it.default_colors.clone(); &dc } else { &w.colors };
        for c in wc {
            // wear51: preset hair colours are player_creation_hair_color rows -> 4 hair_color_pool colours (gradient A..D)
            // wear51 fix: only hair-slot items (a 'White' / 'Charcoal' hair colour row exists too -> T-shirt / pants got hair gradients)
            let hairy = matches!(it.slot.to_ascii_lowercase().as_str(), "head hair" | "eyebrows" | "eyelashes" | "beard" | "mustache" | "sideburns" | "5 o-clock shadow");
            if hairy && let Some(g) = hair_grid.get(&c.to_ascii_lowercase()) { colors = g.iter().filter_map(|n| pools.get(n)).collect(); break; }
            match pools.get(c) { Some(r) => colors.push(r), None => missing.push(format!("colour '{c}'")) }
        }
        rs.push(R { mesh: wm.mesh.clone(), slot: it.slot.to_ascii_lowercase(), obscured: wm.obscured.clone(), materials: var.map(|v| v.materials.clone()).unwrap_or_default(), colors });
    }
    let obsc: HashSet<u32> = rs.iter().flat_map(|r| r.obscured.iter().copied()).collect();
    let obsc_head: HashSet<u32> = rs.iter().filter(|r| r.slot == "headwear").flat_map(|r| r.obscured.iter().copied()).collect();
    let bv: HashSet<u32> = body_vids(&inst).into_iter().collect();
    // wear51: player_creation_skin_colors row -> <pigment> name in skin_color_pool
    let pig = inst.xtbl("player_creation_skin_colors").ok().and_then(|x| x.get(&p.skin).and_then(|r| r.str("pigment").map(|s| s.to_string())));
    let skin = pig.as_deref().and_then(|n| pools.get(n)).or_else(|| pools.get(&p.skin));
    if skin.is_none() { missing.push(format!("skin '{}'", p.skin)); }
    let mut parts = Vec::new();
    let mut textures = Vec::new();
    let mut log = Vec::new();
    let kb = |v: u16| !obsc.contains(&(v as u32)) && (bv.is_empty() || v == 0 || bv.contains(&(v as u32)));
    let mut body_skin = Vec::new();
    if !hair_only {
        log.push(build_mesh(&inst, "cmbod_human", &morph_w, &kb, &[], &[], skin, &mut parts, &mut textures, &mut body_skin));
    }
    for r in &rs {
        let mine: HashSet<u32> = r.obscured.iter().copied().collect();
        // an item never hides its own batches (retail lists e.g. shoe vids under socks, not itself)
        // GUESSED (wear51): head pieces (hair, brows, eyes, teeth, facial hair) use small VIDs that collide
        // with body VIDs (cmHai_mPartedL01 hair = vid 6, jumpsuit obscures body vid 6) -> only headwear hides them.
        let head = HEAD_SLOTS.contains(&r.slot.as_str());
        let k = |v: u16| v == 0 || mine.contains(&(v as u32)) || !(if head { &obsc_head } else { &obsc }).contains(&(v as u32));
        log.push(build_mesh(&inst, &r.mesh, &morph_w, &k, &r.materials, &r.colors, None, &mut parts, &mut textures, &mut body_skin));
    }
    let name = if hair_only { format!("sr2_hair_{}", p.name) } else { format!("wear51_{}", p.name) };
    log::info!("{name}: {} items, {} parts, {:.0} ms; missing {:?}", rs.len(), parts.len(), t0.elapsed().as_secs_f32() * 1000.0, missing);
    for l in &log { log::info!("wear51:   {l}"); if cfg!(test) { eprintln!("wear51:   {l}"); } }
    if cfg!(test) { eprintln!("wear51: preset {} missing {:?} parts {}", p.name, missing, parts.len()); }
    if parts.is_empty() && !hair_only { return None; }
    if let Ok(mut st) = state().lock() && st.version == build_version {
        st.outfit = outfit;
        st.pending_head.clear();
        if st.store.is_empty() || st.female != p.female {
            st.female = p.female;
            st.store = store_list(&items, p.female, &load_strings(&inst));
            st.palette = inst.xtbl("character_color_pool").map(|x| x.records().iter().filter_map(|r| r.str("Name").map(|n| n.to_string())).collect()).unwrap_or_default();
            st.last = None;
            log::info!("wear51: store list {} SR2 items", st.store.len());
        }
        st.stock_checked = true;
        if first && let Ok(extra) = std::env::var("STILWATER_WEAR50_ITEMS") {
            drop(st);
            let list = store_items();
            for name in extra.split(';').map(str::trim).filter(|x| !x.is_empty()) {
                // wear52: 'item@variant' picks a retail variant (Variant_Name, e.g. 'Track pants@track B')
                let (name, var) = name.split_once('@').map_or((name, None), |(a, b)| (a.trim(), Some(b.trim())));
                if let Some(i) = list.iter().position(|x| x.item.eq_ignore_ascii_case(name) && var.is_none_or(|v| x.variant.eq_ignore_ascii_case(v))) { wear(i); } else { log::warn!("wear51: STILWATER_WEAR50_ITEMS '{name}' not in the store list"); }
            }
            return build_player(hair_only);
        }
    }
    Some((crate::sr2_peds::CpuBody { name, lods: vec![parts], textures, weight: 1.0, female: Some(p.female), cats: Vec::new(), role: None }, rig))
}

// ------------------------------------------------------------------ wear51: outfit state + store list

/// wear51: a buyable SR2 item line (all clothing stores, GUESSED: SR1 stores do not map to the
/// SR2 customization_stores.xtbl stores).
#[derive(Debug, Clone)]
pub(crate) struct StoreItem {
    /// wear51: store text: item name, + ' (variant)' when the item has several retail variants
    pub label: String,
    pub item: String,
    pub slot: String,
    pub variant: String,
    pub price: i64,
    /// wear51: item Default_Colors_Grid (R, G, B channel colour names)
    pub default_colors: Vec<String>,
}

#[derive(Default)]
struct WearState {
    /// What the player wears now (empty until the first build = preset + retail default).
    outfit: Vec<Worn>,
    version: u64,
    store: Vec<StoreItem>,
    female: bool,
    /// wear51: SR2 preset picked from the SR1 creator race (male_<race>).
    preset: Option<String>,
    /// wear51: creator head items waiting to replace their slot (item name, colours).
    pending_head: Vec<(String, Vec<String>)>,
    /// wear51: creator slider values (SR1 PlayerLook.sliders, 0..1) -> SR2 morph targets.
    sliders: Vec<(String, f32)>,
    /// wear51: retail clothing colours (character_color_pool.xtbl names, 69) for the store COLOUR tab.
    palette: Vec<String>,
    /// wear51: last item bought (store index) = what the COLOUR tab recolours.
    last: Option<usize>,
    stock_checked: bool,
}

/// wear51: number of store colours (0 until loaded).
pub(crate) fn palette_len() -> usize {
    state().lock().map(|s| s.palette.len()).unwrap_or(0)
}

/// wear51: store colour `k` name. wear52: k runs over 3 channel tabs (k / palette = channel).
pub(crate) fn palette_name(k: usize) -> Option<String> {
    state().lock().ok().and_then(|s| if s.palette.is_empty() { None } else { s.palette.get(k % s.palette.len()).cloned() })
}

/// wear52: store colour lines = 3 channels x retail palette (primary = Diffuse_Color_R mask channel, secondary = _G,
/// tertiary = _B; every item gets all 3 tabs - GUESSED, retail may hide channels an item does not use).
pub(crate) fn colour_lines() -> usize {
    palette_len() * 3
}

/// wear52: tab of colour line `k` (retail texts 'Primary Color' / 'Secondary Color' / 'Tertiary Color' in static_US.le_strings).
pub(crate) fn colour_tab(k: usize) -> String {
    let n = palette_len().max(1);
    ["PRIMARY COLOR", "SECONDARY COLOR", "TERTIARY COLOR"][(k / n).min(2)].to_string()
}

/// wear51: label of the item the COLOUR tab recolours (last bought), if any.
pub(crate) fn recolour_target() -> Option<String> {
    state().lock().ok().and_then(|s| s.last.and_then(|i| s.store.get(i)).map(|x| x.label.clone()))
}

/// wear51: recolour the last bought item: primary (R mask channel) = colour `k`, other channels keep
/// the item's colours (GUESSED: retail lets the player pick all 3; one pick here). Rebuilds the body.
pub(crate) fn recolour(k: usize) -> Option<String> {
    let mut s = state().lock().ok()?;
    // wear52: channel = k / palette (0 primary R, 1 secondary G, 2 tertiary B)
    let n = s.palette.len().max(1);
    let ch = (k / n).min(2);
    let c = s.palette.get(k % n)?.clone();
    let si = s.store.get(s.last?)?.clone();
    let w = s.outfit.iter_mut().find(|w| w.item.eq_ignore_ascii_case(&si.item))?;
    let base: Vec<String> = if w.colors.is_empty() { si.default_colors.clone() } else { w.colors.clone() };
    let b0 = base.first().cloned().unwrap_or_else(|| c.clone());
    let mut cols: Vec<String> = (0..3).map(|i| base.get(i).cloned().unwrap_or_else(|| b0.clone())).collect();
    cols[ch] = c.clone();
    w.colors = cols.clone();
    s.version += 1;
    log::info!("wear51: recolour '{}' channel {ch} -> {c} (colours {:?})", si.item, cols);
    Some(format!("{} {} -> {c}", si.label, ["primary", "secondary", "tertiary"][ch]))
}

/// wear51: retail player_creation.xtbl Morph_Info rows: (name, keys (target name, Full_Value, Nill_Value)).
pub(crate) fn morph_infos(inst: &Sr2Install) -> Vec<(String, Vec<(String, f32, f32)>)> {
    let Ok(x) = inst.xtbl("player_creation") else { return Vec::new() };
    let mut v = Vec::new();
    for r in x.records() {
        let mut mi = Vec::new();
        texts(r, &mut mi, "Morph_Info");
        for m in mi {
            let mut ks = Vec::new();
            texts(m, &mut ks, "Morph_Key");
            let keys = ks.iter().filter_map(|k| Some((k.str("Name")?.to_string(), k.f32("Full_Value")?, k.f32("Nill_Value")?))).collect();
            if let Some(n) = m.str("Name") { v.push((n.to_ascii_lowercase(), keys)); }
        }
    }
    v
}

/// wear51: retail slider rule (GUESSED linear): key weight = (value - Nill) / (Full - Nill), clamped 0..1
/// (body fat 0.8 -> 'body fat +' 0.6, 'body fat -' 0). SR1 slider 'fat' = SR2 'body fat', 'muscle' = 'body muscle'.
pub(crate) fn slider_weights(infos: &[(String, Vec<(String, f32, f32)>)], sliders: &[(String, f32)]) -> Vec<(u32, f32)> {
    let mut out = Vec::new();
    for (n, val) in sliders {
        let n = n.to_ascii_lowercase();
        let Some((_, keys)) = infos.iter().find(|(m, _)| *m == n || *m == format!("body {n}")).filter(|(m, _)| m != "body gender") else { continue };
        for (k, full, nill) in keys {
            let d = full - nill;
            if d.abs() < 1e-6 { continue; }
            let w = ((val - nill) / d).clamp(0.0, 1.0);
            if w > 0.0 { out.push((sr_formats::sr2_charmesh::sr2_name_crc(k), w)); }
        }
    }
    out
}

/// wear51: creator hook (entities.set_player_look): SR1 creator race -> SR2 preset male_<race>;
/// hair / eyebrows / sideburns / mustache / beard by item NAME + hair colour by name (SR1 and SR2
/// share many names, e.g. 'Light Brown'; names SR2 lacks keep the current SR2 piece). GUESSED map.
pub(crate) fn set_creator_look(l: &crate::creator::PlayerLook, apply_head: bool) {
    if !enabled() { return; }
    use crate::creator::Race;
    let race = match l.race() { Race::White => "white", Race::Black => "black", Race::Hispanic => "hispanic", Race::Asian => "asian" };
    let Ok(mut s) = state().lock() else { return };
    s.preset = Some(format!("male_{race}"));
    let hc = vec![l.hair_colour.clone(); 3];
    s.sliders = l.sliders.iter().map(|(k, v)| (k.clone(), *v)).collect();
    s.pending_head.clear();
    if apply_head {
        s.pending_head.push((l.hair.strip_prefix("sr2:").unwrap_or("").to_owned(), hc));
    }
    s.version += 1;
    log::info!("wear51: creator look -> preset male_{race}, head items {:?}", s.pending_head.iter().map(|x| &x.0).collect::<Vec<_>>());
}

fn state() -> &'static std::sync::Mutex<WearState> {
    static S: std::sync::OnceLock<std::sync::Mutex<WearState>> = std::sync::OnceLock::new();
    S.get_or_init(Default::default)
}

/// Slots a clothing store sells (customization_items Slot; tattoos / jewellery / makeup later).
const STORE_SLOTS: [&str; 14] = ["head hair", "headwear", "eyewear", "coat", "overshirt", "undershirt", "suit", "bottoms", "shoes", "socks", "gloves", "belt", "beard", "mustache"];

/// GUESSED from the retail mesh names: cm<Kind>_<g><Name> with g = u (unisex) / m (male) / w (female).
fn mesh_gender(mesh: &str) -> char {
    mesh.split('_').nth(1).and_then(|s| s.chars().next()).unwrap_or('u')
}

/// GUESSED: wear option to use when none is named: hair = the LAST (2nd = the named cut, 1st = hat
/// hair); clothes = the untucked 'UF' / first one.
pub(crate) fn pick_wear<'a>(it: &'a CustItem) -> Option<&'a WearMesh> {
    if it.slot.eq_ignore_ascii_case("head hair") { return it.wears.last(); }
    it.wears.iter().find(|w| w.mesh.ends_with("_uf")).or(it.wears.first())
}

/// wear51: Active_Flags of every OTHER worn item's default wear option (e.g. a cap sets 'use hat hair').
pub(crate) fn flags_of(outfit: &[Worn], items: &[CustItem], except: &str) -> HashSet<String> {
    let mut f = HashSet::new();
    for w in outfit.iter().filter(|w| !w.item.eq_ignore_ascii_case(except)) {
        let Some(it) = items.iter().find(|i| i.name.eq_ignore_ascii_case(&w.item)) else { continue };
        let m = if w.mesh.is_empty() { pick_wear(it) } else { it.wears.iter().find(|m| m.mesh == w.mesh) };
        if let Some(m) = m { f.extend(m.active.iter().cloned()); }
    }
    f
}

/// wear51: retail flag rule: first wear option whose Required_Flags are all set and none of its
/// Incompatible_Flags (hair under a cap -> 'use hat hair' cut). Falls back to pick_wear.
pub(crate) fn pick_flags<'a>(it: &'a CustItem, flags: &HashSet<String>) -> Option<&'a WearMesh> {
    let ok = |m: &&WearMesh| m.required.iter().all(|f| flags.contains(f)) && !m.incompat.iter().any(|f| flags.contains(f));
    let pref = pick_wear(it);
    if let Some(p) = pref.filter(ok) { return Some(p); }
    it.wears.iter().find(ok).or(pref)
}

/// wear51: tattoo slots (customization_items Slot of the cmDec* body decals) - tattoo parlors.
const TATTOO_SLOTS: [&str; 21] = ["left upper arm", "right upper arm", "left forearm", "right forearm", "entire left arm", "entire right arm", "left hand", "right hand", "chest", "stomach", "entire front", "upper back", "lower back", "entire back", "back of neck", "front of neck", "left shin", "right shin", "entire face", "forehead", "entire body"];

fn jewel_slot(s: &str) -> bool {
    ["chain", "medallion", "piercing", "finger", "thumb", "wrist"].iter().any(|k| s.contains(k))
}

/// wear51: which SR1 store kind sells an SR2 slot (GUESSED split: SR1 store kinds vs SR2 slots).
pub(crate) fn sold_in(store: &str, slot: &str) -> bool {
    match store {
        "hair salon" => slot == "head hair",
        "tattoo parlor" => TATTOO_SLOTS.contains(&slot),
        "jewelry store" => jewel_slot(slot),
        _ => slot != "head hair" && STORE_SLOTS.contains(&slot),
    }
}

fn store_list(items: &[CustItem], female: bool, strings: &HashMap<u32, String>) -> Vec<StoreItem> {
    let mut v = Vec::new();
    let mut jewels: Vec<String> = items.iter().map(|i| i.slot.to_ascii_lowercase()).filter(|s| jewel_slot(s)).collect();
    jewels.sort();
    jewels.dedup();
    let all: Vec<&str> = STORE_SLOTS.iter().chain(TATTOO_SLOTS.iter()).copied().chain(jewels.iter().map(|s| s.as_str())).collect();
    for s in all {
        for it in items.iter().filter(|i| i.slot.eq_ignore_ascii_case(s)) {
            let Some(w) = pick_wear(it) else { continue };
            let g = mesh_gender(&w.mesh);
            if (female && g == 'm') || (!female && g == 'w') { continue; }
            if it.name.to_ascii_lowercase().contains("placeholder") { continue; }
            // wear51: one line per retail variant (letter jacket: lettermanStyle / colorB / stars)
            let many = it.variants.len() > 1;
            for var in &it.variants {
                let price = if var.price > 0 { var.price } else { it.base_price } as i64;
                // wear51: the retail list column fits ~23 chars at this font (LOOKED k_12 / l_13: longer labels ran
                // into the price) -> shorten the item name, keep the variant visible
                const W: usize = 23;
                let cut = |t: &str, n: usize| if t.chars().count() > n { format!("{}.", t.chars().take(n.saturating_sub(1)).collect::<String>()) } else { t.to_string() };
                // wear52: retail display names (CUST_ITEM_* / CUST_VARIANT_* in static_US.le_strings), xtbl names as fallback
                let iname = display_text(strings, &it.display).unwrap_or_else(|| it.name.clone());
                let vname = display_text(strings, &var.display).unwrap_or_else(|| var.name.clone());
                let label = if many { let v = cut(&vname, 12); format!("{} ({v})", cut(&iname, W.saturating_sub(v.chars().count() + 3).max(6))) } else { cut(&iname, W) };
                v.push(StoreItem { label, item: it.name.clone(), slot: s.to_string(), variant: var.name.clone(), price, default_colors: it.default_colors.clone() });
            }
        }
    }
    v
}

/// wear51: buyable SR2 items (empty until the SR2 player body was built once).
pub(crate) fn store_items() -> Vec<StoreItem> {
    state().lock().map(|s| s.store.clone()).unwrap_or_default()
}

/// wear51 QA: follow-camera distance override (m) for close-up shots of the player.
pub(crate) fn qa_cam_dist() -> Option<f32> {
    static D: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    *D.get_or_init(|| std::env::var("STILWATER_WEAR50_QA_CAMDIST").ok().and_then(|v| v.trim().parse().ok()))
}

/// wear51: one store line (cheap: no list clone).
pub(crate) fn store_item(i: usize) -> Option<StoreItem> {
    state().lock().ok().and_then(|s| s.store.get(i).cloned())
}

/// wear51: number of store lines.
pub(crate) fn store_len() -> usize {
    state().lock().map(|s| s.store.len()).unwrap_or(0)
}

pub(crate) fn stock_pending() -> bool {
    state().lock().is_ok_and(|s| !s.stock_checked)
}

/// wear51: true if `item` in `variant` ("" = any variant) is worn now.
pub(crate) fn is_worn(item: &str, variant: &str) -> bool {
    state().lock().is_ok_and(|s| s.outfit.iter().any(|w| w.item.eq_ignore_ascii_case(item) && (variant.is_empty() || w.variant.is_empty() || w.variant.eq_ignore_ascii_case(variant))))
}

/// wear51: put on store item `i` (replaces what is in its slot; GUESSED: a suit replaces shirts /
/// coat / bottoms and they replace a suit). The body is rebuilt in the background.
pub(crate) fn wear(i: usize) -> bool {
    let Ok(mut s) = state().lock() else { return false };
    let Some(si) = s.store.get(i).cloned() else { return false };
    // wear51: a coat goes OVER a suit (flasher coat over the jumpsuit left the player in briefs) - GUESSED
    let body_slots = ["undershirt", "overshirt", "bottoms"];
    let clash = |a: &str| a == si.slot || (si.slot == "suit" && body_slots.contains(&a)) || (a == "suit" && body_slots.contains(&si.slot.as_str()));
    let slot_of = |w: &Worn| w.slot.clone();
    s.outfit.retain(|w| !clash(&slot_of(w)));
    s.outfit.push(Worn { item: si.item.clone(), mesh: String::new(), variant: si.variant.clone(), colors: Vec::new(), slot: si.slot.clone() });
    s.last = Some(i);
    s.version += 1;
    log::info!("wear51: wear '{}' ({}) -> {} items, version {}", si.item, si.slot, s.outfit.len(), s.version);
    true
}

const LOOK_TAG: &str = "#wear51:";

fn enc(s: &str) -> String {
    s.replace('%', "%25").replace(';', "%3B").replace('|', "%7C").replace('\n', " ")
}
fn dec(s: &str) -> String {
    s.replace("%7C", "|").replace("%3B", ";").replace("%25", "%")
}

/// wear51: save hook - `look` without old '#wear51:' lines + one comment line per worn item
/// (item|mesh|variant|colours,|slot). Unchanged when WEAR50 is off or nothing was built yet.
pub(crate) fn look_with_outfit(look: &str) -> String {
    let Some(o) = state().lock().ok().map(|s| s.outfit.clone()).filter(|o| enabled() && !o.is_empty()) else { return look.to_string() };
    write_outfit(look, &o)
}

fn write_outfit(look: &str, outfit: &[Worn]) -> String {
    let mut out: String = look.lines().filter(|l| !l.trim_start().starts_with(LOOK_TAG)).map(|l| format!("{l}\n")).collect();
    for w in outfit {
        out.push_str(&format!("{LOOK_TAG}{}|{}|{}|{}|{}\n", enc(&w.item), enc(&w.mesh), enc(&w.variant), w.colors.iter().map(|c| enc(c)).collect::<Vec<_>>().join(","), enc(&w.slot)));
    }
    out
}

/// wear51: load hook - '#wear51:' lines of a saved look become the worn outfit (body rebuilt).
fn saved_outfit(look: &str) -> Vec<Worn> {
    look
        .lines()
        .filter_map(|l| l.trim().strip_prefix(LOOK_TAG))
        .filter_map(|l| {
            let f: Vec<&str> = l.split('|').collect();
            (f.len() >= 5).then(|| Worn { item: dec(f[0]), mesh: dec(f[1]), variant: dec(f[2]), colors: f[3].split(',').filter(|c| !c.is_empty()).map(dec).collect(), slot: dec(f[4]) })
        })
        .collect()
}

pub(crate) fn has_saved_outfit(look: &str) -> bool {
    !saved_outfit(look).is_empty()
}

pub(crate) fn outfit_from_look(look: &str) {
    let v = saved_outfit(look);
    if let Ok(mut s) = state().lock() {
        log::info!("wear51: outfit from save: {} items", v.len());
        s.outfit = v;
        s.pending_head.clear();
        s.last = None;
        s.version += 1;
    }
}

fn version() -> u64 {
    state().lock().map(|s| s.version).unwrap_or(0)
}

/// GPU attachment for imported hair. The SR1 head supplies the animated transform.
#[derive(Default)]
pub(crate) struct Wear50 {
    started: bool,
    rx: Option<Receiver<Option<(Box<crate::sr2_peds::CpuBody>, sr_anim::Rig)>>>,
    body: Option<crate::sr2_peds::GpuBody>,
    head_anchor: Vec3,
    pals: Vec<Vec<Mat4>>,
    built_v: u64,
    /// hairfit137: identity of the SR1 player mesh the hair was fitted to (refit when the creator rebuilds it).
    fit_key: usize,
}

/// hairfit137: changes when the SR1 player Character is rebuilt (new vertex buffer).
fn fit_key137(ch: Option<&sr_character::Character>) -> usize {
    ch.and_then(|c| c.parts.first()).map_or(0, |p| p.vertices.as_ptr() as usize ^ p.vertices.len())
}

impl Wear50 {
    pub(crate) fn pending(&self) -> bool {
        enabled() && (!self.started || self.rx.is_some() || self.built_v != version())
    }

    pub(crate) fn frame(&mut self, renderer: &mut sr_render::Renderer, sr1: Option<&sr_character::Character>) {
        if !enabled() { return; }
        // hairfit137: the SR1 player mesh changed (creator) -> rebuild + refit the hair
        if hairfit137_on() && self.started && self.rx.is_none() && fit_key137(sr1) != self.fit_key { self.built_v = u64::MAX; }
        // wear51 QA: STILWATER_WEAR50_QA_LOOK='<creator look text>' = as if the creator set it
        if !self.started
            && let Ok(t) = std::env::var("STILWATER_WEAR50_QA_LOOK")
        {
            match crate::creator::PlayerLook::from_text(&t.replace('|', "\n")) { Ok(l) => set_creator_look(&l, true), Err(e) => log::warn!("wear51: QA look: {e:?}") }
        }
        let v = version();
        if !self.started || (self.rx.is_none() && v != self.built_v) {
            self.started = true;
            self.built_v = v;
            let (tx, rx) = channel();
            self.rx = Some(rx);
            self.fit_key = fit_key137(sr1);
            // hairfit137: SR1 head surface (bind pose) handed to the loader thread
            let fit = sr1.filter(|_| hairfit137_on()).and_then(|c| head_bind(&c.rig, true).map(|(_, a1)| (sr1_head_tris(c, a1.y), a1)));
            let _ = std::thread::Builder::new().name("wear51".into()).spawn(move || {
                let r = build_player(true).map(|(mut b, rig)| {
                    if let Some((tris, a1)) = fit
                        && let Some((_, a2)) = head_bind(&rig, crate::sr2_peds::mirror51())
                        && let Some(inst) = Sr2Install::find_default()
                    {
                        let skin = head_skin2(&inst);
                        for l in &mut b.lods { let msg = conform137(l, &skin, &tris, a1 - a2, a1.y); log::info!("{msg}"); }
                    }
                    (Box::new(b), rig)
                });
                let _ = tx.send(r);
            });
        }
        let received = self.rx.as_ref().and_then(|rx| match rx.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
        });
        if let Some(result) = received {
            self.rx = None;
            match result.filter(|_| self.built_v == v) {
                Some((b, rig)) => {
                    let anchor = head_bind(&rig, crate::sr2_peds::mirror51());
                    self.body = anchor.and_then(|(_, pos)| {
                        self.head_anchor = pos;
                        (!b.lods[0].is_empty()).then(|| crate::sr2_peds::upload_body(renderer, *b)).flatten()
                    });
                    self.pals = self.body.as_ref().map_or_else(Vec::new, |hair| {
                        hair.lods[0].iter().map(|p| vec![Mat4::IDENTITY; p.slots.len()]).collect()
                    });
                }
                None if self.built_v == v => {
                    self.body = None;
                    self.pals.clear();
                    if let Ok(mut s) = state().lock() { s.stock_checked = true; }
                    log::warn!("sr2 hair: attachment data unavailable");
                }
                None => {}
            }
        }
    }

    /// Attach to the same head bone in gameplay and cutscenes.
    pub(crate) fn push<'a>(&'a self, transform: Mat4, rig1: &sr_anim::Rig, palette: &[Mat4], out: &mut Vec<sr_render::EntityInstance<'a>>) -> bool {
        let Some(parts) = self.body.as_ref().and_then(|b| b.lods.first()) else { return false };
        let Some((head, anchor)) = head_bind(rig1, true) else { return false };
        let Some(pose) = palette.get(head) else { return false };
        let transform = transform * *pose * Mat4::from_translation(anchor - self.head_anchor);
        for (p, pal) in parts.iter().zip(&self.pals) {
            out.push(sr_render::EntityInstance { model: &p.model, transform, palette: Some(pal), paint: [1.0; 3] });
        }
        true
    }
}

fn head_bind(rig: &sr_anim::Rig, mirrored: bool) -> Option<(usize, Vec3)> {
    let head = rig.find("Head")?;
    let mut position = -rig.bones[head].inv_bind_translation;
    if mirrored { position.x = -position.x; }
    Some((head, position))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sr_formats::sr2_charmesh::{parse_sr2_charmesh, sr2_name_crc};
    use std::fmt::Write;

    /// wear51: worn items survive the save look text (and the creator still parses it).
    #[test]
    fn wear51_look_round_trip() {
        let outfit = [Worn { item: "a;b|c".into(), mesh: "m".into(), variant: "v".into(), colors: vec!["White".into(), "Saint's Purple".into()], slot: "coat".into() }];
        let t = write_outfit("sr1_player_look=1\n#wear51:old|x|y||z\n", &outfit);
        assert!(t.contains("sr1_player_look=1") && t.matches(LOOK_TAG).count() == 1, "{t}");
        assert!(crate::creator::PlayerLook::from_text(&t).is_ok(), "{t}");
        let restored = saved_outfit(&t);
        assert_eq!(restored[0].item, "a;b|c");
        assert_eq!(restored[0].colors, vec!["White".to_string(), "Saint's Purple".to_string()]);
        assert_eq!(restored[0].slot, "coat");
    }

    /// wear52: per item (env WEAR52_ITEMS 'a;b', default Track pants): every wear mesh's materials (crc, which
    /// variant material names match), texture names, Sr2Draw pattern / pat_colors / tint, default colours.
    /// Writes SaintsRow/_engine_scratch/s52/wear52/items.txt (ABSOLUTE).
    #[test]
    #[ignore]
    fn wear52_items_dump() {
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s52/wear52");
        let _ = std::fs::create_dir_all(&out);
        let inst = Sr2Install::find_default().expect("SR2 install");
        let pools = sr_formats::sr2_charmesh::Sr2ColorPools::load(&inst);
        let items = load_items(&inst);
        let want = std::env::var("WEAR52_ITEMS").unwrap_or_else(|_| "Track pants".into());
        let mut s = String::new();
        for name in want.split(';').map(str::trim).filter(|x| !x.is_empty()) {
            let Some(it) = items.iter().find(|i| i.name.eq_ignore_ascii_case(name)) else { writeln!(s, "{name}: NO ITEM").ok(); continue };
            writeln!(s, "== {} slot {} defaults {:?} -> {:?}", it.name, it.slot, it.default_colors, it.default_colors.iter().map(|c| pools.get(c)).collect::<Vec<_>>()).ok();
            for v in &it.variants { writeln!(s, "  variant '{}' price {} materials {:?} crcs {:?}", v.name, v.price, v.materials, v.materials.iter().map(|m| format!("{:08x}", sr2_name_crc(m))).collect::<Vec<_>>()).ok(); }
            for w in &it.wears {
                let (Some(c), Some(g)) = (inst.read(&format!("{}.cmesh_pc", w.mesh)), inst.read(&format!("{}.g_cmesh_pc", w.mesh))) else { writeln!(s, "  {}: NOT FOUND", w.mesh).ok(); continue };
                let Ok(m) = parse_sr2_charmesh(&c, &g) else { continue };
                let draws = crate::sr2_assets::cmesh_draws(&c).map(|x| x.1).unwrap_or_default();
                writeln!(s, "  wear {} mesh {} tex {:?}", w.wear, w.mesh, m.texture_names).ok();
                for (k, mt) in m.materials.iter().enumerate() {
                    let hit: Vec<&str> = it.variants.iter().flat_map(|v| v.materials.iter()).filter(|n| sr2_name_crc(n) == mt.name_crc).map(|n| n.as_str()).collect();
                    let d = draws.get(k);
                    writeln!(s, "    mat{k} crc {:08x} shader {:08x} tex {:?} variant-name {:?} | draw {:?} pattern {:?} pat_colors {:?} tint {:?} diffuse {:?}", mt.name_crc, mt.shader, mt.textures.iter().map(|&t| m.texture_names.get(t as usize).cloned().unwrap_or_default()).collect::<Vec<_>>(), hit, d.map(|d| d.shader_name), d.and_then(|d| d.pattern.clone()), d.map(|d| d.pat_colors), d.map(|d| d.tint), d.and_then(|d| d.diffuse.clone())).ok();
                }
                let used: Vec<String> = m.lods.first().map(|l| l.submeshes.iter().map(|x| format!("m{}{:?}", x.material, x.alt_materials)).collect()).unwrap_or_default();
                writeln!(s, "    lod0 batches {:?}", used).ok();
            }
        }
        let strings = load_strings(&inst);
        let nd = items.iter().filter(|i| display_text(&strings, &i.display).is_some()).count();
        let nv = items.iter().flat_map(|i| i.variants.iter()).filter(|v| display_text(&strings, &v.display).is_some()).count();
        writeln!(s, "strings {} ; items with retail display name {nd}/{} ; variants {nv}/{}", strings.len(), items.len(), items.iter().map(|i| i.variants.len()).sum::<usize>()).ok();
        for l in store_list(&items, false, &strings).iter().step_by(97) { writeln!(s, "  store line '{}' = {} / {}", l.label, l.item, l.variant).ok(); }
        // wear52: raw retail string table (CUST_ITEM_* display names) for offline parsing
        for f in ["static_US.le_strings"] {
            match inst.read(f) { Some(b) => { let _ = std::fs::write(out.join(f), &b); writeln!(s, "{f}: {} bytes", b.len()).ok(); } None => { writeln!(s, "{f}: NOT FOUND").ok(); } }
        }
        let _ = std::fs::write(out.join("items.txt"), &s);
        println!("{s}");
    }

    /// wear51: retail dump: items, default outfit, body + item meshes (vids, hidden batches), morph targets.
    /// Writes SaintsRow/_engine_scratch/s51/wear51/dump.txt. Run: test -p stilwater --bin stilwater wear51_dump -- --ignored --nocapture
    #[test]
    #[ignore]
    fn wear51_dump() {
        // wear51: ABSOLUTE path (a relative dir under stilwater/crates became a workspace member and broke every build 21:2xZ)
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s51/wear51");
        assert!(!out.to_string_lossy().contains("crates/_engine") && !out.to_string_lossy().contains("crates\\_engine"));
        let _ = std::fs::create_dir_all(&out);
        let inst = Sr2Install::find_default().expect("SR2 install");
        let mut s = String::new();
        let items = load_items(&inst);
        let nw: usize = items.iter().map(|i| i.wears.len()).sum();
        writeln!(s, "items {} wear meshes {}", items.len(), nw).ok();
        let bv = body_vids(&inst);
        writeln!(s, "body vids {:?}", bv).ok();
        let names = ["body gender male", "body gender female", "face gender male", "face gender female", "body fat", "body muscle", "old", "eye blink", "asian", "black", "white", "face age"];
        let nm = |h: u32| names.iter().find(|n| sr2_name_crc(n) == h).map(|n| n.to_string()).unwrap_or(format!("{h:08x}"));
        for female in [false, true] {
            let outfit = default_outfit(&inst, female);
            writeln!(s, "\n== default female={female}: {:?}", outfit.iter().map(|w| (&w.item, &w.mesh, &w.variant, &w.colors)).collect::<Vec<_>>()).ok();
            let mut obsc: std::collections::HashSet<u32> = Default::default();
            for w in &outfit {
                if let Some(m) = items.iter().flat_map(|i| i.wears.iter()).find(|m| m.mesh == w.mesh) { obsc.extend(m.obscured.iter().copied()); }
            }
            writeln!(s, "obscured union {}", obsc.len()).ok();
            let mut meshes: Vec<(String, Option<String>)> = vec![("cmbod_human".into(), Some("cmbod_human_pc".into()))];
            for w in &outfit {
                let m = items.iter().flat_map(|i| i.wears.iter()).find(|m| m.mesh == w.mesh);
                meshes.push((w.mesh.clone(), m.and_then(|m| m.morph.clone())));
            }
            for (mname, morph) in &meshes {
                let (Some(c), Some(g)) = (inst.read(&format!("{mname}.cmesh_pc")), inst.read(&format!("{mname}.g_cmesh_pc"))) else { writeln!(s, "{mname}: NOT FOUND").ok(); continue };
                let m = match parse_sr2_charmesh(&c, &g) { Ok(m) => m, Err(e) => { writeln!(s, "{mname}: parse {e}").ok(); continue } };
                let l = &m.lods[0];
                let mut vids: Vec<u32> = l.submeshes.iter().flat_map(|x| x.vids.iter().copied()).collect();
                vids.sort(); vids.dedup();
                let hid = l.submeshes.iter().filter(|x| !x.vids.is_empty() && x.vids.iter().all(|v| obsc.contains(v))).count();
                let offb = if mname == "cmbod_human" { l.submeshes.iter().filter(|x| !x.vids.is_empty() && !x.vids.iter().any(|v| bv.contains(v))).count() } else { 0 };
                writeln!(s, "{mname}: lods {} v0 {} tris0 {} submeshes {} hidden-by-outfit {hid} not-in-body-list {offb} mats {} tex {:?} vids {:?}", m.lods.len(), l.vertices.len(), l.indices.len() / 3, l.submeshes.len(), m.materials.len(), m.texture_names.iter().take(8).collect::<Vec<_>>(), vids).ok();
                let mut banks: Vec<String> = morph.iter().cloned().collect();
                if mname == "cmbod_human" { for suf in ["_igf", "_fac", "_cte", "_scm"] { banks.push(format!("cmbod_human_pc{suf}")); } } else { banks.push(format!("{mname}_pc")); }
                for b in banks {
                    match sr_formats::sr2_morph::load_sr2_morph(&inst, &b) {
                        Ok(mo) => {
                            let pc: usize = mo.part_counts.first().map_or(0, |p| p.iter().map(|&x| x as usize).sum());
                            let hs: Vec<String> = mo.sections.first().map(|t| t.iter().map(|t| format!("{}:{}", nm(t.hash), t.deltas.len())).collect()).unwrap_or_default();
                            writeln!(s, "  morph {b}: parts {:?} sum {pc} targets {} {:?}", mo.part_counts.first(), hs.len(), hs.iter().take(40).collect::<Vec<_>>()).ok();
                        }
                        Err(e) => { writeln!(s, "  morph {b}: {e}").ok(); }
                    }
                }
            }
        }
        // wear51: assembled player (CPU) - same path as the game
        if let Some((b, _)) = build_player(false) { writeln!(s, "\nplayer body {} parts {} tris {}", b.name, b.lods[0].len(), b.lods[0].iter().map(|p| p.indices.len() / 3).sum::<usize>()).ok(); }
        let _ = std::fs::write(out.join("dump.txt"), &s);
        println!("{s}");
    }
    /// hairfit137: SR2 hair attached to the SR1 head (Wear50::push offset) - signed gap of the hair's scalp layer
    /// to the SR1 body/head surface vs to the SR2 body it was made for. Run: cargo test --release -p stilwater
    /// --bin stilwater hairfit137_gap -- --ignored --nocapture
    #[test]
    #[ignore]
    fn hairfit137_gap() {
        if !enabled() { eprintln!("hairfit137: no SR2 install"); return; }
        let a = sr_character::Assets::open_default().expect("sr1 assets");
        let spec = sr_character::assemble::player_spec(&a).expect("player spec");
        let ch = sr_character::assemble::assemble(&a, &spec).expect("player");
        let sr1: Vec<(Vec3, Vec3)> = ch.parts.iter().filter(|p| { let m = p.mesh.to_ascii_lowercase(); !(m.starts_with("htop") || m.starts_with("heyeb") || m.starts_with("hsbur") || m.starts_with("hbear") || m.starts_with("hmust")) })
            .flat_map(|p| p.vertices.iter().map(|v| (Vec3::from(v.position), Vec3::from(v.normal)))).collect();
        let parts1: Vec<&str> = ch.parts.iter().map(|p| p.mesh.as_str()).collect();
        let (_, a1) = head_bind(&ch.rig, true).expect("sr1 head");
        let rig2 = sr2_main_rig().expect("sr2 rig");
        let (_, a2) = head_bind(&rig2, crate::sr2_peds::mirror51()).expect("sr2 head");
        let inst = Sr2Install::find_default().expect("sr2");
        let skin2 = head_skin2(&inst);
        let tris1 = sr1_head_tris(&ch, a1.y);
        eprintln!("hairfit137: sr1 parts {parts1:?} verts {} head1 {a1:?} head2 {a2:?} shift {:?}", sr1.len(), a1 - a2);
        // signed distance of each hair vertex to the closest point on the skin TRIANGLES (sign = face normal turned
        // toward the vertex normals); only hair vertices within 3 cm = the scalp layer.
        fn closest(p: Vec3, t: &[Vec3; 3]) -> Vec3 {
            let (a, b, c) = (t[0], t[1], t[2]);
            let (ab, ac, ap) = (b - a, c - a, p - a);
            let (d1, d2) = (ab.dot(ap), ac.dot(ap));
            if d1 <= 0.0 && d2 <= 0.0 { return a; }
            let bp = p - b; let (d3, d4) = (ab.dot(bp), ac.dot(bp));
            if d3 >= 0.0 && d4 <= d3 { return b; }
            let vc = d1 * d4 - d3 * d2;
            if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 { return a + ab * (d1 / (d1 - d3)); }
            let cp = p - c; let (d5, d6) = (ab.dot(cp), ac.dot(cp));
            if d6 >= 0.0 && d5 <= d6 { return c; }
            let vb = d5 * d2 - d1 * d6;
            if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 { return a + ac * (d2 / (d2 - d6)); }
            let va = d3 * d6 - d5 * d4;
            if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 { return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6))); }
            let den = 1.0 / (va + vb + vc);
            a + ab * (vb * den) + ac * (vc * den)
        }
        fn tris_of(parts: &[(&[u32], Vec<(Vec3, Vec3)>)], ymin: f32) -> Vec<([Vec3; 3], Vec3)> {
            let mut out = Vec::new();
            for (idx, vs) in parts {
                for t in idx.chunks_exact(3) {
                    let g = |i: u32| vs.get(i as usize).copied();
                    let (Some(a), Some(b), Some(c)) = (g(t[0]), g(t[1]), g(t[2])) else { continue };
                    if a.0.y < ymin || b.0.y < ymin || c.0.y < ymin { continue; }
                    let mut n = (b.0 - a.0).cross(c.0 - a.0).normalize_or_zero();
                    if n.dot(a.1 + b.1 + c.1) < 0.0 { n = -n; }
                    out.push(([a.0, b.0, c.0], n));
                }
            }
            out
        }
        fn stats(hair: &[Vec3], tris: &[([Vec3; 3], Vec3)]) -> String {
            let mut d = Vec::new();
            for &p in hair {
                let mut best = (f32::MAX, 0.0f32);
                for (t, n) in tris { let q = closest(p, t); let dd = p.distance_squared(q); if dd < best.0 { best = (dd, (p - q).dot(*n).signum() * dd.sqrt()); } }
                if best.0 < 0.03 * 0.03 { d.push(best.1); }
            }
            if d.is_empty() { return "no scalp layer".into(); }
            d.sort_by(f32::total_cmp);
            let k = |f: f32| d[((d.len() - 1) as f32 * f) as usize] * 1000.0;
            let neg = d.iter().filter(|x| **x < 0.0).count() * 100 / d.len();
            format!("n {} gap mm min {:.1} p10 {:.1} p25 {:.1} med {:.1} p90 {:.1} below-skin {}%", d.len(), k(0.0), k(0.1), k(0.25), k(0.5), k(0.9), neg)
        }
        let sr1t = tris_of(&ch.parts.iter().filter(|p| { let m = p.mesh.to_ascii_lowercase(); !["htop", "heyeb", "hsbur", "hbear", "hmust", "pc_eyeball"].iter().any(|x| m.starts_with(x)) })
            .map(|p| (p.indices.as_slice(), p.vertices.iter().map(|v| (Vec3::from(v.position), Vec3::from(v.normal))).collect())).collect::<Vec<_>>(), a1.y - 0.14);
        let _ = &sr1;
        let mut list: Vec<String> = std::env::var("HAIRFIT137_LIST").map(|v| v.split(',').map(|x| x.trim().to_string()).collect()).unwrap_or_else(|_| creator_hair().iter().map(|x| x.0.clone()).collect());
        list.truncate(60);
        for name in list {
            if let Ok(mut s) = state().lock() { s.pending_head = vec![(name.clone(), Vec::new())]; }
            let Some((b, _)) = build_player(false) else { eprintln!("hairfit137: {name}: build failed"); continue };
            let lod = &b.lods[0];
            let body2 = tris_of(&lod.iter().filter(|p| p.name.to_ascii_lowercase().starts_with("cmbod_human")).map(|p| (p.indices.as_slice(), p.verts.iter().map(|v| (Vec3::from(v.position), Vec3::from(v.normal))).collect())).collect::<Vec<_>>(), a2.y - 0.14);
            let hp: Vec<&crate::sr2_peds::CpuPart> = lod.iter().filter(|p| p.name.to_ascii_lowercase().starts_with("cmhai")).collect();
            let hair2: Vec<Vec3> = hp.iter().flat_map(|p| p.verts.iter().map(|v| Vec3::from(v.position))).collect();
            let hair1: Vec<Vec3> = hair2.iter().map(|p| *p + (a1 - a2)).collect();
            let mut fitted: Vec<crate::sr2_peds::CpuPart> = hp.iter().map(|p| crate::sr2_peds::CpuPart { name: p.name.clone(), verts: p.verts.clone(), indices: p.indices.clone(), draws: Vec::new(), uv1: Vec::new(), uvd: Vec::new() }).collect();
            let msg = conform137(&mut fitted, &skin2, &tris1, a1 - a2, a1.y);
            let hairf: Vec<Vec3> = fitted.iter().flat_map(|p| p.verts.iter().map(|v| Vec3::from(v.position) + (a1 - a2))).collect();
            eprintln!("hairfit137: {name} parts {:?}\n   on SR2 body: {}\n   on SR1 head: {}\n   FITTED:      {}\n   {msg}", hp.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), stats(&hair2, &body2), stats(&hair1, &sr1t), stats(&hairf, &sr1t));
        }
    }
}
