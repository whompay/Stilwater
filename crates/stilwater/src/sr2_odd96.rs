//! odd96 (session 96): TSSP02-01 reporter shots (Jane, slate_courthouse) were drawn at world origin because the slate
//! record is not in the scene's listed chunks -> slate_in() fell back to Vec3::ZERO. Probe: where do retail slates live?

//! RETAIL (sr2_chunk136.chunk_pc @5620656): [pos -632.853 15.438 -874.028][3x3 identity][u32 52]
//! "slate_tssp_intro_shogo\0slate_court\0slate_courthouse\0" = ONE slate record whose name block holds 3 NUL-separated
//! names (52 = 23 + 12 + 17). chunk_slates() required len == first name + 1, so the record was dropped and the reporter
//! shots (TSSP02-01 shots 3/5/11) were placed at world (0,0,0) -> random city facade + awning slab around Jane.
//! STILWATER_ODD96 (default ON, =0 = old: single-name records only).

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let on = std::env::var("STILWATER_ODD96").map_or(true, |v| v.trim() != "0"); log::info!("odd96: STILWATER_ODD96 {}", if on { "ON" } else { "OFF" }); on })
}

/// odd96: names of a multi-name slate record. `at` = first 'slate_' byte, `end` = its NUL, `len` = the u32 before it.
/// Some(names) only when the block is several NUL-terminated 'slate_*' names filling exactly `len` bytes.
pub(crate) fn slate_names(d: &[u8], at: usize, end: usize, len: usize) -> Option<Vec<String>> {
    if !on() || len == end - at + 1 || len > 512 || at + len > d.len() || d[at + len - 1] != 0 { return None; }
    let names: Vec<String> = d[at..at + len - 1].split(|&c| c == 0).map(|n| String::from_utf8_lossy(n).to_ascii_lowercase()).collect();
    if names.len() < 2 || !names.iter().all(|n| n.starts_with("slate_") && n.len() < 64 && n.bytes().all(|c| c.is_ascii_graphic())) { return None; }
    Some(names)
}

#[cfg(test)]
mod tests {
    /// odd96: every slate record in every .chunk_pc of the install (also inside str2_pc containers).
    #[test]
    #[ignore]
    fn odd96_slates() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("odd96: no install"); return };
        let mut n = 0;
        let mut dump = |name: &str, d: &[u8]| {
            let mut m = std::collections::HashMap::new();
            crate::sr2_cutscene::chunk_slates(d, &mut m);
            let lo = d.to_ascii_lowercase();
            let raw = lo.windows(16).filter(|w| w == b"slate_courthouse").count();
            for (k, (p, y)) in &m { println!("odd96 slate {name}: {k} {:.3} {:.3} {:.3} yaw {:.1}", p.x, p.y, p.z, y.to_degrees()); }
            if raw > 0 {
                println!("odd96 raw 'slate_courthouse' x{raw} in {name}");
                if let Some(at) = lo.windows(16).position(|w| w == b"slate_courthouse") {
                    let s0 = at.saturating_sub(96) & !3;
                    for o in (s0..(at + 48).min(d.len() - 4)).step_by(4) {
                        let u = u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
                        println!("odd96 ctx {o} (rel {}) u32 {u:#010x} f32 {:.4} ascii '{}'", o as isize - at as isize, f32::from_bits(u), String::from_utf8_lossy(&d[o..o + 4]).replace(|c: char| !c.is_ascii_graphic(), "."));
                    }
                }
            }
        };
        for v in &inst.vpps {
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if l.ends_with(".str2_pc") {
                    if let Ok(b) = v.read(e) && let Ok(nv) = sr_formats::sr2_vpp::Sr2Vpp::parse(&b) {
                        for m in &nv.entries {
                            let ml = m.name.to_ascii_lowercase();
                            if !(ml.ends_with(".chunk_pc") || ml.ends_with(".cts") || ml.ends_with(".xtbl")) { continue; }
                            if let Ok(d) = sr_formats::sr2_vpp::Sr2Vpp::read_from(&b, m) { n += 1; dump(&format!("{}/{}", e.name, m.name), &d); }
                        }
                    }
                    continue;
                }
                if !(l.ends_with(".chunk_pc") || l.ends_with(".cts") || l.ends_with(".xtbl")) { continue; }
                if let Ok(d) = v.read(e) { n += 1; dump(&e.name, &d); }
            }
        }
        println!("odd96: {n} files scanned");
    }
}
