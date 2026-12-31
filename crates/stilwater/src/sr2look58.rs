// SPDX-License-Identifier: Apache-2.0
//! sr2look58: SR2 character look (user bug "characters look baked": flat over-bright skin, white
//! slivers through the jumpsuit, blocky hair, orange eyes). STILWATER_SR2LOOK58=0 = old look.

use std::sync::OnceLock;

/// sr2look58 master switch (default ON once verified).
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2LOOK58").map_or(true, |v| v.trim() != "0"))
}

/// face66: SR2 bb-makeup1 (lipstick / eye shadow) mask sampled with TEXCOORD1 like retail (STILWATER_FACE66=0 = old uv0).
pub fn face66_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FACE66").map_or(true, |v| v.trim() != "0"))
}

#[cfg(test)]
mod tests {
    use crate::sr2_assets::*;
    use sr_formats::sr2_material;

    fn alpha_stats(name: &str) -> String {
        let Some(t) = texture(name, &[]) else { return "NOT FOUND".into() };
        let l0 = &t.levels[0];
        if l0.len() != (t.width * t.height * 4) as usize {
            return format!("{}x{} fmt {:?} mips {} (not rgba8)", t.width, t.height, t.format, t.levels.len());
        }
        let n = (l0.len() / 4) as f64;
        let mut m = [0f64; 4];
        let (mut lo, mut mid) = (0f64, 0f64);
        for q in l0.chunks_exact(4) {
            for c in 0..4 { m[c] += q[c] as f64 / 255.0; }
            if q[3] < 128 { lo += 1.0; }
            if q[3] > 8 && q[3] < 247 { mid += 1.0; }
        }
        format!("{}x{} fmt {:?} mips {} mean {:.2} {:.2} {:.2} {:.2} a<0.5 {:.2} a-mid {:.2}", t.width, t.height, t.format, t.levels.len(), m[0] / n, m[1] / n, m[2] / n, m[3] / n, lo / n, mid / n)
    }

    /// sr2look58: materials + draws + texture alpha stats of the TSSP01 actors (Carlos, player parts).
    /// cmd: test -p stilwater --bin stilwater sr2look58_dump -- --ignored --nocapture
    #[test]
    #[ignore]
    fn sr2look58_dump() {
        // SAFETY: test-only, before any texture decode (RGBA8 instead of BC passthrough for alpha stats)
        unsafe { std::env::set_var("STILWATER_SR2BC42", "0") };
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { eprintln!("sr2look58: no install - SKIPPED"); return };
        let mut rep = String::new();
        let mut stems: Vec<String> = Vec::new();
        for ch in ["snpc_Carlos_Jail", "snpc_doctor", "snpc_guards"] {
            if let Ok(x) = inst.xtbl(&format!("{ch}_cha")) && let Some(r) = x.records().first() {
                let m = r.get("Model/Filename").unwrap_or("").to_string();
                rep += &format!("CHAR {ch} model {m}\n");
                stems.push(m.trim_end_matches(".cmeshx").trim_end_matches(".cmesh_pc").trim_end_matches(".charx").to_ascii_lowercase());
            }
        }
        for s in ["cmbod_human", "cmsui_ujumpsui02", "cmuns_utshirt01_uf", "cmeye_humaneyes", "cmhai_mpartedl01", "cmeyb_mdane", "cmtet_humanteeth"] {
            stems.push(s.into());
        }
        for stem in &stems {
            let Some(cm) = inst.read(&format!("{stem}.cmesh_pc")).or_else(|| mesh_file(&format!("{stem}.cmesh_pc"))) else { rep += &format!("== {stem}: no cmesh\n"); continue };
            let tn = cmesh_texture_names(&cm);
            let Some((_, b)) = sr2_material::scan_material_blocks(&cm, tn.len().max(1)).into_iter().next() else { rep += &format!("== {stem}: no mats\n"); continue };
            rep += &format!("== {stem}: {} mats, textures {:?}\n", b.materials.len(), tn);
            for (k, m) in b.materials.iter().enumerate() {
                let d = draw_for(m, &tn);
                let sl: Vec<String> = m.slots.iter().map(|s| match s { Some(sr2_material::Sr2TexSlot::Index(t)) => tn.get(*t as usize).cloned().unwrap_or("?".into()), Some(o) => format!("{o:?}"), None => "-".into() }).collect();
                rep += &format!("#{k} {} fl {:08x} slots {:?}\n   a {:?}\n   b {:?}\n   draw diff {:?} nrm {:?} hair {} packed {} hair55 {} pat {:?} skip {} makeup {} tint {:?}\n", d.shader_name, m.flags, sl, m.consts_a, m.consts_b, d.diffuse, d.normal, d.hair, d.packed_hair, d.hair55, d.pattern, d.skip, d.makeup, d.tint);
                for n in [&d.diffuse, &d.pattern, &d.normal].into_iter().flatten() {
                    rep += &format!("   tex {n}: {}\n", alpha_stats(n));
                }
            }
        }
        let dir = std::path::Path::new("_engine_scratch/s58/sr2look58");
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(dir.join("dump.txt"), &rep);
        eprint!("{rep}");
    }

    /// face66: makeup decal materials (lipstick / eye shadow) + raw RGBA of their masks -> _engine_scratch/s66/face66/<name>.rgba
    #[test]
    #[ignore]
    fn face66_makeup() {
        unsafe { std::env::set_var("STILWATER_SR2BC42", "0") };
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return };
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s66/face66");
        let _ = std::fs::create_dir_all(&dir);
        for stem in ["cmdecfam_wlipstic01", "cmdecfay_weyeshad02"] {
            let Some(cm) = inst.read(&format!("{stem}.cmesh_pc")) else { eprintln!("face66 {stem}: no cmesh"); continue };
            let tn = cmesh_texture_names(&cm);
            let Some((_, b)) = sr2_material::scan_material_blocks(&cm, tn.len().max(1)).into_iter().next() else { continue };
            eprintln!("face66 == {stem}: {} mats textures {:?}", b.materials.len(), tn);
            for m in &b.materials {
                let d = draw_for(m, &tn);
                eprintln!("face66 #{} fl {:08x} slots {:?}\n  a {:?}\n  b {:?}\n  diff {:?} makeup {} skip {} tint {:?} makeup2 {:?} k {}", d.shader_name, m.flags, m.slots, m.consts_a, m.consts_b, d.diffuse, d.makeup, d.skip, d.tint, d.makeup2, d.makeup_k);
                for n in [&d.diffuse, &d.normal].into_iter().flatten() {
                    eprintln!("face66   tex {n}: {}", alpha_stats(n));
                    if let Some(t) = texture(n, &[stem]) { let _ = std::fs::write(dir.join(format!("{stem}_{}x{}.rgba", t.width, t.height)), &t.levels[0]); eprintln!("face66   prefer-stem tex {} {}x{} {:?}", t.name, t.width, t.height, t.format); }
                }
            }
        }
    }
}
