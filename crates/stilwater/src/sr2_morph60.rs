// SPDX-License-Identifier: Apache-2.0
//! sr2morph60: SR2 creator body gender slider blended continuously (retail 'body gender' Morph_Info),
//! eye colour + voice on the look, figure presets from player_regional_presets.xtbl.
//! Switch: STILWATER_SR2MORPH60=0 = old behaviour (gender preset switch at 0.5, GUESSED fat/muscle figures).

pub(crate) fn on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(on_raw146); } on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn on_raw146() -> bool { std::env::var("STILWATER_SR2MORPH60").map_or(true, |v| v.trim() != "0") }

use sr_formats::sr2_tables::Sr2Install;
use std::sync::OnceLock;

/// Retail player_creation.xtbl 'body gender' Morph_Info (VERIFIED job 6900 dump): keys
/// 'body gender female' Full 0 / 'body gender male' Full 1, both Nill .5 -> slider 0 = full female,
/// .5 = neutral base mesh, 1 = full male. Weight = (v - Nill) / (Full - Nill) clamped 0..1 (same rule as
/// sr2play55 slider_weights55, linear GUESSED).
pub(crate) fn gender_weights(v: f32) -> [(&'static str, f32); 2] {
    let v = v.clamp(0.0, 1.0);
    [("body gender female", ((v - 0.5) / (0.0 - 0.5)).clamp(0.0, 1.0)), ("body gender male", ((v - 0.5) / (1.0 - 0.5)).clamp(0.0, 1.0))]
}

/// player_regional_presets.xtbl set 'figure': preset name (male_bodybuilder, female_slender, thin ...)
/// -> morph targets [(morph, value)] (VERIFIED retail bytes, job 6900).
pub(crate) fn regional_presets() -> &'static Vec<(String, Vec<(String, f32)>)> {
    static T: OnceLock<Vec<(String, Vec<(String, f32)>)>> = OnceLock::new();
    T.get_or_init(|| Sr2Install::find_default().map(|i| load_regional(&i)).unwrap_or_default())
}

fn load_regional(inst: &Sr2Install) -> Vec<(String, Vec<(String, f32)>)> {
    let Ok(x) = inst.xtbl("player_regional_presets") else { return Vec::new() };
    let mut out = Vec::new();
    for set in x.records() {
        let mut ps = Vec::new();
        crate::sr2_wear::texts(set, &mut ps, "Preset");
        for p in ps {
            let mut mt = Vec::new();
            crate::sr2_wear::texts(p, &mut mt, "MorphTarget");
            let m = mt.iter().filter_map(|t| Some((t.str("Morph")?.trim().to_ascii_lowercase(), t.f32("Target")?))).collect();
            if let Some(n) = p.str("Name") { out.push((n.trim().to_ascii_lowercase(), m)); }
        }
    }
    out
}

/// Morph targets of regional preset `gender_figure` (e.g. "male_bodybuilder"); None = not in the table.
pub(crate) fn regional(name: &str) -> Option<Vec<(String, f32)>> {
    let n = name.trim().to_ascii_lowercase();
    regional_presets().iter().find(|(k, _)| *k == n).map(|(_, m)| m.clone())
}

/// pcr01.lua PCR01_DEFAULT_MALE_FIGURE "bodybuilder" / PCR01_DEFAULT_FEMALE_FIGURE "slender".
pub(crate) fn default_figure(female: bool) -> &'static str { if female { "slender" } else { "bodybuilder" } }

/// 'body gender' when the look has no slider value: the retail default figure's value
/// (male_bodybuilder .75, female_slender .05; fallback 1/0 = old full preset gender).
pub(crate) fn default_gender(female: bool) -> f32 {
    let g = if female { "female" } else { "male" };
    regional(&format!("{g}_{}", default_figure(female))).and_then(|m| m.iter().find(|(k, _)| k == "body gender").map(|x| x.1)).unwrap_or(if female { 0.0 } else { 1.0 })
}

/// Eye colours = variants of customization item 'human eyes' (player_presets Eye_Variant 'dark brown' /
/// 'hazel' name these variants; player_outfit wears 'human eyes' with that variant).
/// Returns (variant name, display text).
pub(crate) fn eye_colors(inst: &Sr2Install) -> Vec<(String, String)> {
    let items = crate::sr2_wear::load_items(inst);
    let strings = crate::sr2_wear::load_strings(inst);
    items.iter().find(|i| i.name.eq_ignore_ascii_case("human eyes")).map(|it| it.variants.iter().map(|v| (v.name.clone(), crate::sr2_wear::display_text(&strings, &v.display).unwrap_or_else(|| v.name.clone()))).collect()).unwrap_or_default()
}

/// pcr01 voice list order (Pcr01_presets_voice_menu, VERIFIED pcr01.lua): MALE_WHITE, MALE_BLACK,
/// MALE_LATINO, FEMALE_WHITE, FEMALE_BLACK, FEMALE_LATINO = index 0..5 = sr2_audio player_voice order.
pub(crate) fn default_voice(preset: &str) -> i64 {
    let p = preset.to_ascii_lowercase();
    let race = if p.contains("black") { 1 } else if p.contains("hispanic") || p.contains("latin") { 2 } else { 0 };
    if p.starts_with("female") { 3 + race } else { race }
}

/// QA: STILWATER_SR2MORPH60_QA="6:0,10:0.25,..,20:fig=female_huge,24:eye=0,26:voice=FEMALE_BLACK"
/// (seconds since the creator opened : body gender value | retail pcr native call).
pub(crate) fn qa_events() -> Vec<(f32, String)> {
    std::env::var("STILWATER_SR2MORPH60_QA").unwrap_or_default().split(',').filter_map(|p| { let (t, v) = p.split_once(':')?; Some((t.trim().parse().ok()?, v.trim().to_string())) }).collect()
}

/// Lua for one QA event, returns true when it went through the retail UI / natives.
pub(crate) fn qa_lua(ev: &str) -> String {
    if let Some(f) = ev.strip_prefix("fig=") {
        let (g, _) = f.split_once('_').unwrap_or(("male", f));
        return format!("local g, r = pcr_get_player_preset() if g ~= \"{g}\" then pcr_apply_preset(\"{g}_\" .. r, \"figure\", \"{f}\") else pcr_apply_regional_preset(\"figure\", \"{f}\") end return true");
    }
    if let Some(e) = ev.strip_prefix("eye=") { return format!("pcr_change_eye_color({e}) return true"); }
    if let Some(v) = ev.strip_prefix("voice=") { return format!("pcr_set_voice(\"{v}\") return true"); }
    format!("local m = Menu_active if m ~= 0 and m ~= nil then local d = m[m.highlighted_item] if d ~= nil and d.morph_id == \"body gender\" then d.cur_value = {ev} menu_num_slider_update_value(Menu_option_labels[m.highlighted_item - m.first_vis_item], d) return true end end return false")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sr_formats::sr2_charmesh::sr2_name_crc;

    #[test]
    fn sr2morph60_weights() {
        assert_eq!(gender_weights(0.0), [("body gender female", 1.0), ("body gender male", 0.0)]);
        assert_eq!(gender_weights(0.5), [("body gender female", 0.0), ("body gender male", 0.0)]);
        assert_eq!(gender_weights(0.75), [("body gender female", 0.0), ("body gender male", 0.5)]);
        assert_eq!(gender_weights(0.25), [("body gender female", 0.5), ("body gender male", 0.0)]);
    }

    /// sr2morph60: dump the retail tables this work needs + which gender targets the body morph bank has.
    #[test]
    #[ignore]
    fn sr2morph60_dump() {
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s60/morph60/x");
        assert!(!out.to_string_lossy().contains("crates/_engine") && !out.to_string_lossy().contains("crates\\_engine"));
        let _ = std::fs::create_dir_all(&out);
        let inst = Sr2Install::find_default().expect("SR2 install");
        let mut names = Vec::new();
        for v in &inst.vpps { for e in &v.entries { let l = e.name.to_ascii_lowercase(); if l.ends_with(".xtbl") && (l.contains("player") || l.contains("regional") || l.contains("eye") || l.contains("voice") || l.contains("persona") || l.contains("morph") || l.contains("figure")) { names.push(e.name.clone()); } } }
        names.sort(); names.dedup();
        for n in &names { if let Some(d) = inst.read(n) { let _ = std::fs::write(out.join(n), &d); println!("sr2morph60 table {n} {} bytes", d.len()); } }
        println!("sr2morph60 regional {:?}", load_regional(&inst));
        println!("sr2morph60 eyes {:?}", eye_colors(&inst));
        println!("sr2morph60 default gender m {} f {}", default_gender(false), default_gender(true));
        let cand = ["body gender male", "body gender female", "face gender male", "face gender female", "body gender", "face gender", "body fat +", "body fat -", "body muscle", "old"];
        for mesh in ["cmbod_human_pc", "cmhed_human_pc", "cmbod_human"] {
            match sr_formats::sr2_morph::load_sr2_morph(&inst, mesh) {
                Ok(m) => {
                    let hs = m.hashes();
                    let named: Vec<String> = cand.iter().filter(|c| hs.contains(&sr2_name_crc(c))).map(|c| c.to_string()).collect();
                    println!("sr2morph60 morph {mesh}: {} targets, gender-ish present {:?}", hs.len(), named);
                    for c in cand { if let Some(t) = m.sections.iter().flatten().find(|t| t.hash == sr2_name_crc(c)) { println!("sr2morph60   {c}: {} deltas pos_scale {:?}", t.deltas.len(), t.pos_scale); } }
                }
                Err(e) => println!("sr2morph60 morph {mesh}: {e}"),
            }
        }
    }

    /// face66: lipstick decal vs body mouth: per decal vertex nearest body vertex distance (both gender-morphed), joints.
    #[test]
    #[ignore]
    fn face66_decal() {
        use sr_formats::sr2_charmesh::load_sr2_charmesh;
        let inst = Sr2Install::find_default().expect("SR2 install");
        let rig = crate::sr2_peds::load_rig2();
        let bn = |j: u16| rig.as_ref().and_then(|r| r.bones.get(j as usize)).map_or(format!("#{j}"), |b| b.name.clone());
        let mw: Vec<(u32, f32)> = ["face gender female", "body gender female"].iter().map(|k| (sr2_name_crc(k), 1.0)).collect();
        let morphed = |name: &str| -> (Vec<[f32; 3]>, Vec<[f32; 3]>, sr_formats::sr2_charmesh::Sr2CharMesh) {
            let m = load_sr2_charmesh(&inst, name).unwrap();
            let base: Vec<[f32; 3]> = m.lods[0].vertices.iter().map(|v| v.pos).collect();
            let mut pos = base.clone();
            if let Ok(mo) = sr_formats::sr2_morph::load_sr2_morph(&inst, &format!("{name}_pc")) {
                for &(h, w) in &mw { let n = mo.apply(h, w, &mut pos, None); println!("face66 {name} morph {h:08x}: {n} deltas; bank targets {} part_counts {:?}", mo.sections[0].len(), mo.part_counts); }
            } else { println!("face66 {name}: no morph bank"); }
            (base, pos, m)
        };
        let (bb, bp, bm) = morphed("cmbod_human");
        println!("face66 body bones {} first {:?}", bm.bones.len(), &bm.bones[..bm.bones.len().min(8)]);
        for dec in ["cmdecfam_wlipstic01", "cmdecfay_weyeshad02"] {
            let (db, dp, dm) = morphed(dec);
            println!("face66 {dec}: verts {} bones {:?} aabb {:?}", db.len(), dm.bones, dm.aabb);
            let (mut sum0, mut sum1, mut mx1) = (0f32, 0f32, 0f32);
            let d = |a: &[f32; 3], b: &[f32; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
            let mut js: std::collections::BTreeMap<String, f32> = Default::default();
            for (i, v) in dm.lods[0].vertices.iter().enumerate() {
                let n0 = bb.iter().map(|b| d(b, &db[i])).fold(f32::MAX, f32::min);
                let n1 = bp.iter().map(|b| d(b, &dp[i])).fold(f32::MAX, f32::min);
                sum0 += n0; sum1 += n1; mx1 = mx1.max(n1);
                for k in 0..4 { if v.weights[k] > 0.01 { *js.entry(bn(v.joints[k])).or_default() += v.weights[k]; } }
                if i < 6 { println!("face66   v{i} base {:?} morphed {:?} joints {:?} w {:?} near-body base {n0:.4} morphed {n1:.4}", db[i], dp[i], v.joints, v.weights); }
            }
            println!("face66 {dec}: mean dist to body base {:.4} morphed {:.4} max {mx1:.4}; joints {js:?}", sum0 / db.len() as f32, sum1 / db.len() as f32);
        }
        // body verts nearest the lipstick: their joints
        let (db, _, _) = morphed("cmdecfam_wlipstic01");
        let mut bj: std::collections::BTreeMap<String, f32> = Default::default();
        for p in &db { if let Some((k, _)) = bb.iter().enumerate().min_by(|a, b| { let da = (a.1[0]-p[0]).powi(2)+(a.1[1]-p[1]).powi(2)+(a.1[2]-p[2]).powi(2); let dbb = (b.1[0]-p[0]).powi(2)+(b.1[1]-p[1]).powi(2)+(b.1[2]-p[2]).powi(2); da.total_cmp(&dbb) }) { let v = &bm.lods[0].vertices[k]; for j in 0..4 { if v.weights[j] > 0.01 { *bj.entry(bn(v.joints[j])).or_default() += v.weights[j]; } } } }
        println!("face66 body verts under lipstick: joints {bj:?}");
    }

    /// face66: per morph target, lipstick decal delta vs the body delta of the body vertex under it.
    #[test]
    #[ignore]
    fn face66_targets() {
        use sr_formats::sr2_charmesh::load_sr2_charmesh;
        let inst = Sr2Install::find_default().expect("SR2 install");
        let bm = load_sr2_charmesh(&inst, "cmbod_human").unwrap();
        let bb: Vec<[f32; 3]> = bm.lods[0].vertices.iter().map(|v| v.pos).collect();
        let bmo = sr_formats::sr2_morph::load_sr2_morph(&inst, "cmbod_human_pc").unwrap();
        let mut names: std::collections::HashMap<u32, String> = Default::default();
        for (info, keys) in crate::sr2_wear::morph_infos(&inst) { for (k, _, _) in keys { names.insert(sr2_name_crc(&k), format!("{info}/{k}")); } }
        for g in ["female", "male"] { for k in ["face gender", "body gender"] { let n = format!("{k} {g}"); names.insert(sr2_name_crc(&n), n); } }
        for pn in ["female_white", "male_white"] {
            if let Some(p) = crate::sr2_player::preset(&inst, pn) { println!("face66 preset {pn} morphs {:?}", p.morphs); for (m, _) in &p.morphs { names.insert(sr2_name_crc(m), format!("preset/{m}")); } }
        }
        for dec in ["cmdecfam_wlipstic01", "cmtet_humanteeth", "cmdecfay_weyeshad02"] {
            let dm = load_sr2_charmesh(&inst, dec).unwrap();
            let db: Vec<[f32; 3]> = dm.lods[0].vertices.iter().map(|v| v.pos).collect();
            let dmo = sr_formats::sr2_morph::load_sr2_morph(&inst, &format!("{dec}_pc")).unwrap();
            let near: Vec<usize> = db.iter().map(|p| (0..bb.len()).min_by(|&a, &b| { let d = |q: &[f32; 3]| (q[0]-p[0]).powi(2)+(q[1]-p[1]).powi(2)+(q[2]-p[2]).powi(2); d(&bb[a]).total_cmp(&d(&bb[b])) }).unwrap()).collect();
            let mut hs: Vec<u32> = dmo.sections[0].iter().map(|t| t.hash).chain(bmo.sections[0].iter().map(|t| t.hash)).collect();
            hs.sort(); hs.dedup();
            let mut rows = Vec::new();
            for h in hs {
                let mut dp = db.clone(); let nd = dmo.apply(h, 1.0, &mut dp, None);
                let mut bp = bb.clone(); let nb = bmo.apply(h, 1.0, &mut bp, None);
                let (mut mx, mut mvd, mut mvb) = (0f32, 0f32, 0f32);
                for (i, &j) in near.iter().enumerate() {
                    let dd: Vec<f32> = (0..3).map(|k| dp[i][k] - db[i][k]).collect();
                    let bd: Vec<f32> = (0..3).map(|k| bp[j][k] - bb[j][k]).collect();
                    let e = ((dd[0]-bd[0]).powi(2)+(dd[1]-bd[1]).powi(2)+(dd[2]-bd[2]).powi(2)).sqrt();
                    mx = mx.max(e); mvd = mvd.max((dd[0]*dd[0]+dd[1]*dd[1]+dd[2]*dd[2]).sqrt()); mvb = mvb.max((bd[0]*bd[0]+bd[1]*bd[1]+bd[2]*bd[2]).sqrt());
                }
                if mvd > 1e-4 || mvb > 1e-4 { rows.push((mx, format!("{h:08x} {:<40} decal n{nd} max {mvd:.4} body-under n{nb} max {mvb:.4} MISMATCH {mx:.4}", names.get(&h).cloned().unwrap_or("?".into())))); }
            }
            rows.sort_by(|a, b| b.0.total_cmp(&a.0));
            println!("face66 == {dec}: {} targets moving it or the body under it", rows.len());
            for r in rows.iter().take(40) { println!("face66   {}", r.1); }
        }
    }

    /// face66: OBJ-ish dump (v x y z / f a b c) of the lipstick decal + body + teeth LOD0 (bind, female morphs) -> _engine_scratch/s66/face66/*.txt
    #[test]
    #[ignore]
    fn face66_obj() {
        use sr_formats::sr2_charmesh::load_sr2_charmesh;
        let inst = Sr2Install::find_default().expect("SR2 install");
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s66/face66");
        let mw: Vec<(u32, f32)> = [("face gender female", 1.0), ("body gender female", 0.9), ("white", 1.0)].iter().map(|(k, w)| (sr2_name_crc(k), *w)).collect();
        for name in ["cmdecfam_wlipstic01", "cmbod_human", "cmtet_humanteeth"] {
            let m = load_sr2_charmesh(&inst, name).unwrap();
            let l = &m.lods[0];
            let mut pos: Vec<[f32; 3]> = l.vertices.iter().map(|v| v.pos).collect();
            if let Ok(mo) = sr_formats::sr2_morph::load_sr2_morph(&inst, &format!("{name}_pc")) { for &(h, w) in &mw { mo.apply(h, w, &mut pos, None); } }
            let mut o = String::new();
            for p in &pos { o += &format!("v {} {} {}\n", p[0], p[1], p[2]); }
            for sm in &l.submeshes { o += &format!("g {} {} m{} vids {:?} strip {} {}\n", sm.first_index, sm.index_count, sm.material, sm.vids, sm.strip_first, sm.strip_count); }
            for t in l.indices.chunks_exact(3) { o += &format!("f {} {} {}\n", t[0], t[1], t[2]); }
            println!("face66 obj {name}: {} verts {} tris fmt {} stride {} submeshes {}", pos.len(), l.indices.len() / 3, l.vertex_format, l.stride, l.submeshes.len());
            let _ = std::fs::write(dir.join(format!("{name}.objtxt")), o);
        }
    }

    /// face66: the REAL player build (build_body female_white): lips-area parts -> objtxt (positions as uploaded).
    #[test]
    #[ignore]
    fn face66_built() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s66/face66");
        let mut l = crate::sr2_player::Sr2Look::default_male();
        l.preset = "female_white".into();
        let b = crate::sr2_player::build_body(&l).expect("body");
        for p in &b.lods[0] {
            if !(p.name.starts_with("cmbod_human") || p.name.starts_with("cmdecfam")) { continue; }
            let mut o = String::new();
            for v in &p.verts { o += &format!("v {} {} {}\n", v.position[0], v.position[1], v.position[2]); }
            for t in p.indices.chunks_exact(3) { o += &format!("f {} {} {}\n", t[0], t[1], t[2]); }
            println!("face66 built {}: {} verts {} tris", p.name, p.verts.len(), p.indices.len() / 3);
            let _ = std::fs::write(dir.join(format!("built_{}.objtxt", p.name)), o);
        }
    }

    /// face66: lipstick decal uv0 vs uv1 (TEXCOORD1) -> _engine_scratch/s66/face66/lip_uv.txt
    #[test]
    #[ignore]
    fn face66_uv() {
        let inst = Sr2Install::find_default().expect("SR2 install");
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s66/face66");
        for name in ["cmdecfam_wlipstic01", "cmdecfay_weyeshad02"] {
            let m = sr_formats::sr2_charmesh::load_sr2_charmesh(&inst, name).unwrap();
            let mut o = String::new();
            for v in &m.lods[0].vertices { o += &format!("{} {} {} {} {} {} {}\n", v.pos[0], v.pos[1], v.pos[2], v.uv[0], v.uv[1], v.uv1[0], v.uv1[1]); }
            let _ = std::fs::write(dir.join(format!("{name}_uv.txt")), o);
            println!("face66 uv {name} written");
        }
    }
}
