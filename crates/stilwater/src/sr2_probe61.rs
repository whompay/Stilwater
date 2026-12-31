// SPDX-License-Identifier: Apache-2.0
//! coord61: data probes for session 61 (mission sound banks, prison chunk doors / lights). Test-only.

#[cfg(test)]
mod tests {
    use std::io::{Read, Seek, SeekFrom};
    use std::io::Write;

    fn w(d: &[u8], o: usize) -> u32 { u32::from_le_bytes(d[o..o + 4].try_into().unwrap()) }
    fn f(d: &[u8], o: usize) -> f32 { f32::from_le_bytes(d[o..o + 4].try_into().unwrap()) }

    #[test]
    fn coord61_probe_audio() {
        let Some(dir) = crate::saves::sr2_install() else { println!("coord61: no SR2 install"); return };
        let mut log = String::new();
        for bank in ["Movement", "Animation", "Other InMemory", "Other Streaming", "Weapons", "SR2_VOC_SP", "SR2_VOC_WM", "Ambients"] {
            let member = format!("{bank}.xwb");
            for v in ["audio.vpp_pc", "music4.vpp_pc", "music3.vpp_pc", "music2.vpp_pc", "music1.vpp_pc"] {
                let file = dir.join(v);
                let Ok(vpp) = sr_formats::sr2_vpp::Sr2Vpp::open(&file) else { continue };
                let Some(e) = vpp.find(&member) else { continue };
                let mut fh = std::fs::File::open(&file).unwrap();
                let mut first = [0u8; 0x34];
                fh.seek(SeekFrom::Start(e.offset)).unwrap();
                fh.read_exact(&mut first).unwrap();
                log += &format!("BANK {bank} in {v} size {} stored {} compressed {}\n", e.size, e.stored_size, e.is_compressed());
                let Some(hl) = sr_xact::sr2pc::PcWaveBank::header_len(&first) else { log += "  no WBND\n"; break };
                let mut head = vec![0u8; hl];
                fh.seek(SeekFrom::Start(e.offset)).unwrap();
                fh.read_exact(&mut head).unwrap();
                let b = sr_xact::sr2pc::PcWaveBank::parse(&head).unwrap();
                let mut hist = std::collections::BTreeMap::new();
                for wv in &b.waves { *hist.entry((wv.tag, wv.channels, wv.sample_rate)).or_insert(0) += 1; }
                log += &format!("  flags {:#x} waves {} data_off {} hist(tag,ch,rate) {:?}\n", b.flags, b.waves.len(), b.data_offset, hist);
                // raw format words of the first 4 waves (bit 31 = bits per sample)
                let mo = w(&head, 0x14) as usize;
                for (i, wv) in b.waves.iter().take(4).enumerate() {
                    let fmt = w(&head, mo + i * 24 + 4);
                    log += &format!("  wave {i}: {:?} fmt {fmt:#010x} bit31 {} secs {:.2}\n", wv, fmt >> 31, wv.seconds());
                }
                break;
            }
        }
        // xWMA voice line + in-memory sfx through the game store
        match crate::sr2_audio::Sr2Voice::open() {
            Ok(mut v) => {
                for (b, n) in [("SR2_VOC_SP", "CARLOS_TSSP1_TUTORIAL_1"), ("SR2_VOC_SP", "CARLOS_TSSP1_ESCAPE_1"), ("Other InMemory", "SFX_DOOR_OPEN"), ("Movement", "PC_RUN_LEFT_CO"), ("Animation", "ANI_PUNCH_01"), ("Other Streaming", "DOOR_KICK_ME"), ("Other Streaming", "SFX_TSS01_PRISONERS_INDOOR"), ("Other Streaming", "SFX_ALARM_3")] {
                    match v.decode(b, n) { Ok(c) => log += &format!("DECODE {b}/{n}: {} frames @ {} = {:.2} s\n", c.pcm.len() / 2, c.sample_rate, c.pcm.len() as f32 / 2.0 / c.sample_rate as f32), Err(e) => log += &format!("DECODE {b}/{n}: ERR {e}\n") }
                }
                let mut names: Vec<_> = v.idx.banks.get("sr2_voc_sp").map(|m| m.keys().filter(|k| k.contains("TSSP1")).cloned().collect()).unwrap_or_default();
                names.sort();
                log += &format!("TSSP1 lines {}: {:?}\n", names.len(), names);
                for bank in ["other streaming", "ambients"] {
                    let mut n: Vec<_> = v.idx.banks.get(bank).map(|m| m.keys().filter(|k| k.contains("TSS") || k.contains("PRISON") || k.contains("INT_") || k.contains("ROOM")).cloned().collect()).unwrap_or_default();
                    n.sort();
                    log += &format!("{bank} prison-ish {}: {:?}\n", n.len(), n);
                }
                let mut amb: Vec<_> = v.idx.banks.get("ambients").map(|m| m.keys().cloned().collect()).unwrap_or_default();
                amb.sort();
                log += &format!("ambients all {}: {:?}\n", amb.len(), amb.iter().take(400).collect::<Vec<_>>());
            }
            Err(e) => log += &format!("Sr2Voice: {e}\n"),
        }
        println!("{log}");
        let _ = std::fs::create_dir_all("../../_engine_scratch/s61");
        let _ = std::fs::write("../../_engine_scratch/s61/probe_audio.txt", &log);
    }

    #[test]
    fn coord61_probe_chunk() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("coord61: no SR2 install"); return };
        let mut log = String::new();
        for ch in ["sr2_intsrmisprison", "sr2_intsrmisprison02", "sr2_chunk140"] {
            let Some(d) = inst.read(&format!("{ch}.chunk_pc")) else { log += &format!("{ch}: missing\n"); continue };
            log += &format!("== {ch} {} bytes header words {:?}\n", d.len(), (0..64).map(|i| w(&d, i * 4)).collect::<Vec<_>>());
            // walk to counts like sr2_chunk::decode_skip
            let mut pos = 256;
            let n = w(&d, pos) as usize; pos += 4 + n * 4;
            for _ in 0..n { let l = d[pos..].iter().position(|&x| x == 0).unwrap(); pos += l + 1; }
            pos = (pos + 15) & !15;
            let counts: Vec<u32> = (0..8).map(|i| w(&d, pos + i * 4)).collect();
            log += &format!("  textures {n} counts {counts:?} at {pos}\n");
            pos += 32;
            let models = counts[0] as usize;
            pos += models * 24; pos = (pos + 15) & !15;
            let inst_at = pos; pos += counts[1] as usize * 96;
            let mut rec = Vec::new();
            for (at, size) in [(3usize, 100usize), (4, 52)] { pos = (pos + 15) & !15; rec.push((pos, counts[at] as usize, size)); pos += counts[at] as usize * size; }
            log += &format!("  instances {} at {inst_at}\n", counts[1]);
            for (p, c, s) in &rec {
                log += &format!("  REC{s} x {c} at {p}\n");
                for k in 0..(*c).min(6) {
                    let o = p + k * s;
                    log += &format!("    [{k}] f {:?}\n         u {:?}\n", (0..s / 4).map(|i| (f(&d, o + i * 4) * 1000.0).round() / 1000.0).collect::<Vec<_>>(), (0..s / 4).map(|i| w(&d, o + i * 4)).collect::<Vec<_>>());
                }
            }
            // instance record dump (first 3)
            for k in 0..3usize.min(counts[1] as usize) { let o = inst_at + k * 96; log += &format!("  inst[{k}] f {:?} u {:?}\n", (0..24).map(|i| (f(&d, o + i * 4) * 100.0).round() / 100.0).collect::<Vec<_>>(), (0..24).map(|i| w(&d, o + i * 4)).collect::<Vec<_>>()); }
            // ascii strings
            let mut runs = Vec::new();
            let mut s = 0;
            for i in 0..=d.len() {
                let ok = i < d.len() && (d[i].is_ascii_alphanumeric() || b"_-. $".contains(&d[i]));
                if !ok { if i - s >= 5 { runs.push((s, String::from_utf8_lossy(&d[s..i]).to_string())); } s = i + 1; }
            }
            let doors: Vec<_> = runs.iter().filter(|r| r.1.to_ascii_lowercase().contains("door")).collect();
            let lights: Vec<_> = runs.iter().filter(|r| r.1.to_ascii_lowercase().contains("light") || r.1.to_ascii_lowercase().contains("lamp")).collect();
            log += &format!("  strings {} door {} light {}\n  DOORS {:?}\n  LIGHTS {:?}\n", runs.len(), doors.len(), lights.len(), doors.iter().take(80).collect::<Vec<_>>(), lights.iter().take(40).collect::<Vec<_>>());
            log += &format!("  sample strings {:?}\n", runs.iter().filter(|r| r.1.len() >= 8).take(60).collect::<Vec<_>>());
            // collision tris inside FDoor05 bbox (game space) -> engine space x = -x
            if let Some(g) = inst.read(&format!("{ch}.g_chunk_pc")) && let Ok(c) = crate::sr2_chunk::decode(&d, &g, ch) {
                for (nm, lo, hi) in [("FDoor05", [1623.617, 32.04, -1051.709], [1624.974, 34.445, -1051.489]), ("FDoor08", [1641.211, 32.03, -1083.99], [1641.75, 34.43, -1082.67]), ("JailDoor47", [1652.69, 32.0, -1085.21], [1654.03, 34.29, -1085.15])] {
                    let (lo, hi) = (glam::Vec3::new(-hi[0], lo[1], lo[2]) - 0.15, glam::Vec3::new(-lo[0], hi[1], hi[2]) + 0.15);
                    let inside = c.collision_triangles.iter().filter(|t| t.iter().all(|&i| { let p = glam::Vec3::from(c.collision_vertices[i as usize]); p.cmpge(lo).all() && p.cmple(hi).all() })).count();
                    let near = c.collision_triangles.iter().filter(|t| { let p = (glam::Vec3::from(c.collision_vertices[t[0] as usize]) + glam::Vec3::from(c.collision_vertices[t[1] as usize]) + glam::Vec3::from(c.collision_vertices[t[2] as usize])) / 3.0; p.cmpge(lo).all() && p.cmple(hi).all() }).count();
                    let rend = c.mesh.indices.chunks_exact(3).filter(|t| t.iter().all(|&i| { let p = glam::Vec3::from(c.mesh.positions[i as usize]); p.cmpge(lo).all() && p.cmple(hi).all() })).count();
                    log += &format!("  {nm}: collision tris fully inside {inside}, centroid inside {near}; render tris inside {rend} (of {} col / {} render)\n", c.collision_triangles.len(), c.mesh.indices.len() / 3);
                }
            }
        }
        println!("{log}");
        let _ = std::fs::create_dir_all("../../_engine_scratch/s61");
        let _ = std::fs::write("../../_engine_scratch/s61/probe_chunk.txt", &log);
        let _ = std::io::stdout().flush();
    }
}
