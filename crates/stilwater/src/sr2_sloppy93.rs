// SPDX-License-Identifier: Apache-2.0
//! sloppy93 (session 93): Sloppy Seconds exterior flicker + weird materials. New file, owner sloppy93.
//! STILWATER_SLOPPY93 (default ON, =0 old). Probe test `sloppy93_dump` (offline, retail archives): every draw (after
//! material_draws) of the chosen chunks whose bbox touches the Sloppy Seconds block, with kind / texture / material / bounds,
//! and a list of draws that overlap another draw's bbox while being nearly flat in the same plane (z-fight / blend-order suspects).

/// sloppy93: master switch (default ON, =0 old).
#[allow(dead_code)]
pub(crate) fn on() -> bool {
    static K: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *K.get_or_init(|| { let v = std::env::var("STILWATER_SLOPPY93").map_or(true, |v| v.trim() != "0"); log::info!("sloppy93: on {v} (STILWATER_SLOPPY93=0 old)"); v })
}

#[cfg(test)]
mod tests {
    use sr_formats::sr2_tables::Sr2Install;
    use std::collections::HashMap;
    use std::path::PathBuf;

    thread_local! { static CLS: std::cell::RefCell<HashMap<String, Option<String>>> = std::cell::RefCell::new(HashMap::new()); }
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn sloppy93_dump() {
        let Some(inst) = Sr2Install::find_default() else { eprintln!("sloppy93: no install - SKIPPED"); return };
        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s93/sloppy93");
        let _ = std::fs::create_dir_all(&out);
        let mut names: HashMap<u32, String> = HashMap::new();
        for v in &inst.vpps { for e in &v.entries { let st = e.name.rsplit_once('.').map(|x| x.0).unwrap_or(&e.name).to_ascii_lowercase(); names.entry(sr_hash::volition_crc(st.as_bytes())).or_insert(st); } }
        let bx: Vec<f32> = std::env::var("SLOPPY93_BOX").unwrap_or_else(|_| "-548 -505 -478 -432".into()).split_whitespace().filter_map(|x| x.parse().ok()).collect();
        let (x0, x1, z0, z1) = (bx[0], bx[1], bx[2], bx[3]);
        let want: Vec<String> = std::env::var("SLOPPY93_CHUNKS").unwrap_or_else(|_| {
            // every chunk file whose stem starts with sr2_chunk116 / 115 / 117 (district + al + props + subs)
            let mut v: Vec<String> = Vec::new();
            for vp in &inst.vpps { for e in &vp.entries { let n = e.name.to_ascii_lowercase(); if let Some(s) = n.strip_suffix(".g_chunk_pc") { if (s.starts_with("sr2_chunk116") || s.starts_with("sr2_chunk115") || s.starts_with("sr2_chunk117")) && !v.iter().any(|x| x == s) { v.push(s.to_string()); } } } }
            v.sort(); v.join(" ")
        }).split_whitespace().map(String::from).collect();
        let mut txt = String::new();
        let mut all: Vec<(String, usize, glam::Vec3, glam::Vec3, String)> = Vec::new();
        for s in &want {
            let (Some(cpu), Some(gpu)) = (inst.read(&format!("{s}.chunk_pc")), inst.read(&format!("{s}.g_chunk_pc"))) else { txt.push_str(&format!("chunk {s}: missing\n")); continue };
            crate::sr2_look89::MATS89.with(|v| v.borrow_mut().clear());
            let c = match crate::sr2_chunk::decode(&cpu, &gpu, s) { Ok(c) => c, Err(e) => { txt.push_str(&format!("chunk {s}: {e}\n")); continue } };
            let mats: Vec<(u32, u32, u32, Vec<String>, Vec<f32>, Vec<f32>)> = crate::sr2_look89::MATS89.with(|v| v.borrow().iter().map(|m| (m.0, m.1, m.2, m.4.clone(), m.5.clone(), m.6.clone())).collect());
            let mut n = 0;
            for (di, d) in c.mesh.draws.iter().enumerate() {
                let ix = c.mesh.indices.get(d.first_index as usize..(d.first_index + d.index_count) as usize).unwrap_or(&[]);
                let (mut lo, mut hi) = (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN));
                for &i in ix { if let Some(p) = c.mesh.positions.get(i as usize) { lo = lo.min(glam::Vec3::from(*p)); hi = hi.max(glam::Vec3::from(*p)); } }
                if hi.x < x0 || lo.x > x1 || hi.z < z0 || lo.z > z1 { continue; }
                n += 1;
                let m = mats.iter().filter(|m| m.0 <= d.first_index).max_by_key(|m| m.0);
                let tex = d.texture.as_deref().map(|k| c.colors.get(k).map_or(k.to_string(), |x| format!("{}*", x.source))).unwrap_or_else(|| "-".into());
                let r = |v: &Vec<f32>| v.iter().take(12).map(|x| (x * 1000.).round() / 1000.).collect::<Vec<_>>();
                let ms = m.map_or("?".to_string(), |m| format!("{} {:?} b {:?}", names.get(&m.2).map_or(format!("{:08x}", m.2), |s| s.clone()), m.3, r(&m.5)));
                let sz = hi - lo;
                let cls: Option<String> = d.texture.as_deref().map(|k| c.colors.get(k).map_or(k.to_string(), |x| x.source.clone())).filter(|k| !k.starts_with('<')).and_then(|k| { let k = k.trim_start_matches("sr2:").to_string();
                    CLS.with(|m| m.borrow_mut().entry(k.clone()).or_insert_with(|| crate::sr2_assets::rgba(&k, &[]).map(|(_, _, px)| format!("{:?}", sr_render::texture::classify_alpha(&px)))).clone()) });
                txt.push_str(&format!("  {s} d{di} {:?} cls {cls:?} first {} tris {} tex {tex} dec {:?} alpha {:?} lo {:.2} {:.2} {:.2} hi {:.2} {:.2} {:.2} size {:.2} {:.2} {:.2} mat {ms}\n",
                    d.kind, d.first_index, d.index_count / 3, d.decal.map(|p| (p.opacity, p.standalone)), d.alpha, lo.x, lo.y, lo.z, hi.x, hi.y, hi.z, sz.x, sz.y, sz.z));
                all.push((s.clone(), di, lo, hi, format!("{:?} {tex}", d.kind)));
                if std::env::var("SLOPPY93_TRIS").unwrap_or_default().split_whitespace().any(|w| w == format!("{s}:{di}")) { // triangle vertices + uv0
                    for t in ix.chunks_exact(3) { let p: Vec<String> = t.iter().map(|&i| { let v = c.mesh.positions[i as usize]; let u = c.mesh.uvs.get(i as usize).copied().unwrap_or([0.; 2]); format!("({:.3} {:.3} {:.3} uv {:.3} {:.3})", v[0], v[1], v[2], u[0], u[1]) }).collect(); txt.push_str(&format!("    tri {}\n", p.join(" "))); }
                }
            }
            txt.push_str(&format!("chunk {s}: {} draws, {n} in box\n", c.mesh.draws.len()));
        }
        // coplanar suspects: draws thin (<0.08 m) along one axis, overlapping another thin draw on the same plane (|d| < 0.08) from a different source
        txt.push_str("=== coplanar overlaps (thin axis, plane distance, a, b)\n");
        for i in 0..all.len() { for j in i + 1..all.len() {
            let (a, b) = (&all[i], &all[j]);
            for ax in 0..3 {
                let (ta, tb) = (a.3[ax] - a.2[ax], b.3[ax] - b.2[ax]);
                if ta > 0.08 || tb > 0.08 { continue; }
                let dp = ((a.2[ax] + a.3[ax]) - (b.2[ax] + b.3[ax])).abs() * 0.5;
                if dp > 0.08 { continue; }
                let ov = (0..3).filter(|&k| k != ax).all(|k| a.2[k] < b.3[k] - 0.02 && b.2[k] < a.3[k] - 0.02);
                if !ov { continue; }
                txt.push_str(&format!("  ax{ax} dp {dp:.3} | {} d{} {} | {} d{} {}\n", a.0, a.1, a.4, b.0, b.1, b.4));
            }
        } }
        for t in std::env::var("SLOPPY93_TEX").unwrap_or_default().split_whitespace() { // textures -> raw rgba (u32 w, u32 h, rgba) + alpha class
            match crate::sr2_assets::rgba(t, &[]) { Some((w, h, px)) => { let mut b = Vec::with_capacity(8 + px.len()); b.extend(w.to_le_bytes()); b.extend(h.to_le_bytes()); b.extend(&px); let _ = std::fs::write(out.join(format!("{t}.rgba")), b);
                txt.push_str(&format!("tex {t} {w}x{h} alpha {:?}\n", sr_render::texture::classify_alpha(&px))); } None => txt.push_str(&format!("tex {t} missing\n")) }
        }
        print!("{}", txt.lines().filter(|l| l.starts_with("chunk") || l.starts_with("===") || l.starts_with("tex ")).collect::<Vec<_>>().join("\n"));
        let _ = std::fs::write(out.join(format!("dump_{}.txt", std::env::var("SLOPPY93_TAG").unwrap_or_else(|_| "a".into()))), &txt);
    }
}
