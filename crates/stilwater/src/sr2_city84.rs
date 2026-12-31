// SPDX-License-Identifier: Apache-2.0
//! city84 (session 84): SR2 city rendering quality in normal play. STILWATER_CITY84=0 = old look.
//! Probe test `city84_dump` (offline): level shader bytecode + time_of_day.xtbl + material/vertex census of city chunks.

/// STILWATER_CITY84: master switch (default ON once verified; =0 old).
pub fn on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_CITY84").map_or(true, |v| v.trim() != "0"))
}

#[cfg(test)]
thread_local! {
    /// (shader crc) -> (draws, tris); (stride, b0, b1) -> (banks, sample bytes of the first vertex)
    pub(crate) static MATS84: std::cell::RefCell<std::collections::BTreeMap<u32, (usize, usize, Vec<String>)>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
    pub(crate) static BANKS84: std::cell::RefCell<std::collections::BTreeMap<(usize, u8, u8), (usize, Vec<u8>)>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}
#[cfg(test)]
pub(crate) fn note_mat84(shader: u32, tris: usize, slots: Vec<String>) {
    MATS84.with(|m| { let mut m = m.borrow_mut(); let e = m.entry(shader).or_insert((0, 0, slots)); e.0 += 1; e.1 += tris; });
}
#[cfg(test)]
pub(crate) fn note_bank84(stride: usize, b0: u8, b1: u8, first: &[u8]) {
    BANKS84.with(|m| { let mut m = m.borrow_mut(); let e = m.entry((stride, b0, b1)).or_insert((0, first.to_vec())); e.0 += 1; });
}

#[cfg(test)]
mod tests {
    use sr_formats::sr2_tables::Sr2Install;
    use std::collections::HashMap;
    use std::path::PathBuf;

    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn city84_dump() {
        let Some(inst) = Sr2Install::find_default() else { eprintln!("city84: no install - SKIPPED"); return };
        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s84/city84");
        let _ = std::fs::create_dir_all(out.join("fxo"));
        if let Some(t) = inst.read("time_of_day.xtbl") { let _ = std::fs::write(out.join("time_of_day_sr2.xtbl"), t); }
        // stem crc -> name over every archive
        let mut names: HashMap<u32, String> = HashMap::new();
        for v in &inst.vpps { for e in &v.entries { let st = e.name.rsplit_once('.').map(|x| x.0).unwrap_or(&e.name).to_ascii_lowercase(); names.entry(sr_hash::volition_crc(st.as_bytes())).or_insert(st); } }
        // chunks containing the probe points (engine x = -raw x)
        let pts = [("docks", -272.0f32, -580.0f32), ("downtown", 657.6, -1246.3), ("saintsrow", 653.0, 280.0), ("downtown2", 963.4, -987.9)];
        let mut stems = Vec::new();
        for v in &inst.vpps { for e in &v.entries {
            let Some(stem) = e.name.strip_suffix("_al.chunk_pc") else { continue };
            if !stem.starts_with("sr2_chunk") || stem.len() != 12 { continue; }
            let Ok(b) = v.read(e) else { continue };
            let f = |i: usize| f32::from_le_bytes(b[212 + i..216 + i].try_into().unwrap());
            let (minx, minz, maxx, maxz) = (-f(12), f(8), -f(0), f(20));
            for (n, x, z) in pts { if x >= minx.min(maxx) && x <= minx.max(maxx) && z >= minz.min(maxz) && z <= minz.max(maxz) { println!("city84 point {n} in {stem}"); stems.push(stem.to_string()); } }
        } }
        stems.sort(); stems.dedup();
        for s in &stems {
            let (Some(cpu), Some(gpu)) = (inst.read(&format!("{s}.chunk_pc")), inst.read(&format!("{s}.g_chunk_pc"))) else { println!("city84 {s}: missing"); continue };
            match crate::sr2_chunk::decode(&cpu, &gpu, s) { Ok(c) => println!("city84 {s}: {} verts {} draws", c.mesh.positions.len(), c.mesh.draws.len()), Err(e) => println!("city84 {s}: {e}") }
        }
        let mut txt = String::new();
        crate::sr2_city84::MATS84.with(|m| { let m = m.borrow(); let mut v: Vec<_> = m.iter().collect(); v.sort_by_key(|x| std::cmp::Reverse(x.1.1));
            for (crc, (d, t, sl)) in v { txt.push_str(&format!("mat {crc:08x} {:32} draws {d:5} tris {t:8} e.g. {sl:?}\n", names.get(crc).map_or("?", |s| s.as_str()))); } });
        crate::sr2_city84::BANKS84.with(|m| { for ((st, b0, b1), (n, s)) in m.borrow().iter() { txt.push_str(&format!("bank stride {st} b0 {b0} b1 {b1} x{n} first {:02x?}\n", s)); } });
        print!("{txt}");
        let _ = std::fs::write(out.join("census.txt"), &txt);
        // level shader bytecode for every family seen
        let mut nf = 0;
        crate::sr2_city84::MATS84.with(|m| { for crc in m.borrow().keys() { let Some(n) = names.get(crc) else { continue };
            let base = n.trim_end_matches("_s");
            for suf in ["_s", "_ms", "_c", "_mc", ""] { let f = format!("{base}{suf}.fxo_pc"); if let Some(d) = inst.read(&f) { let _ = std::fs::write(out.join("fxo").join(&f), d); nf += 1; } }
        } });
        println!("city84 dump: {nf} fxo files -> {}", out.display());
    }
}
