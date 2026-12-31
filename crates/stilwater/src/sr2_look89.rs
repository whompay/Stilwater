// SPDX-License-Identifier: Apache-2.0
//! look89 (session 89): SR2 interior rendering fixes (bar floor specks, store glass, unlit interiors, missing food interiors).
//! New file, owner look89. STILWATER_LOOK89=0 = old (every look89 change off).
//! Probe test `look89_dump` (offline, retail archives): materials (shader name, slots, consts, bbox) + level lights of chosen
//! interior chunks, every shops_sr2_city.cts trigger with the sub-chunks around it, and the fxo bytecode of the shaders used.

/// look89: master switch (default ON, =0 old).
#[allow(dead_code)]
pub(crate) fn on() -> bool {
    static K: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *K.get_or_init(|| { let v = std::env::var("STILWATER_LOOK89").map_or(true, |v| v.trim() != "0"); log::info!("look89: on {v} (STILWATER_LOOK89=0 old)"); v })
}

/// deco90 (session 90): untextured (grey checker) props in store interiors. STILWATER_DECO90=0 = old.
/// Offline census (deco90_dump, all 104 int87 chunks): texture names resolve; the grey props are draws whose DIFFUSE SLOT IS EMPTY
/// (bb-glass1/3 with only a reflection map, bb-chrome1 without slots, bb-standard(-ns) with only decal maps, sr2-bink1 screens,
/// carpaint) + glass drawn opaque in the sr2_chunkNNN_<x> interiors (glass71 see-through glass was only for sr2_int*).
pub(crate) fn deco90() -> bool {
    static K: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *K.get_or_init(|| { let v = std::env::var("STILWATER_DECO90").map_or(true, |v| v.trim() != "0"); log::info!("deco90: on {v} (STILWATER_DECO90=0 old)"); v })
}
/// deco90: 1x1 colour (renderer '<rgba71 r g b a>' key) for a material with an empty diffuse slot. Retail binds a default
/// (GUESSED white) texture there, so the result is the material tint (consts) - drawn with that instead of the grey checker.
pub(crate) fn flat90(c: [f32; 3]) -> String {
    let t = c.map(|v| (if v.is_finite() { v.clamp(0., 1.) } else { 1. } * 255.).round() as u8);
    format!("<rgba71 {} {} {} 255>", t[0], t[1], t[2])
}
/// deco90: bb-glass1/2 opacity. Retail glass1 PS (fxo dis VERIFIED, _engine_scratch/s89/look89/dis/glass1_s.txt): oC0.a = c25.z
/// (consts b[6]) x V_tint.w; colour = lerp(c24 tint, Decal_Map_1, a*c25.x) then Decal_Map_2 (a*c25.y). Bottles / beer glasses
/// have b[6] = 0 (rgb then adds over the scene, GUESSED premultiplied blend) -> floor STILWATER_DECO90_GLASS (default 0.30, GUESSED).
/// deco90: glass colour. b[6] = 0 glass (bottles, beer glasses) only ADDS its reflection in retail (GUESSED): with our alpha blend the dark
/// c24 tint (0.17 0.20 0.24) read as black cut-outs (11642 bar1) -> lighten toward the reflection grey (GUESSED 0.5 tint + 0.45).
pub(crate) fn glass_rgb90(tint: [f32; 3], b6: f32) -> [f32; 3] {
    if b6 < 0.05 { tint.map(|v| v.clamp(0., 1.) * 0.5 + 0.45) } else { tint }
}
/// deco90: SR2 material record 'extra' (u16,u16,u16) entries = D3D9 sampler states (sampler index, D3DSAMP_ADDRESSU 1 / ADDRESSV 2,
/// D3DTADDRESS value: 3 CLAMP, 4 BORDER) - VERIFIED pattern on the 104_bar materials (only decal samplers 1/2 and carpaint 0, value 3;
/// meaning from the D3D9 enums, GUESSED but fits the shard-strip decal i14_dec_glass_wo uv2 v -0.9..16.6 = one strip along the wall).
/// Returns DecalParams::edge90 bits for sampler `index` (bit0 U, bit1 V).
pub(crate) fn edge90(extra: &[[u16; 3]], index: usize) -> u8 {
    extra.iter().filter(|e| usize::from(e[0]) == index && (e[2] == 3 || e[2] == 4)).fold(0u8, |b, e| b | match e[1] { 1 => 1, 2 => 2, _ => 0 })
}
pub(crate) fn glass_alpha90(b6: f32) -> u8 {
    static F: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    let f = *F.get_or_init(|| std::env::var("STILWATER_DECO90_GLASS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.30));
    (b6.clamp(0., 1.).max(f) * 255.).round() as u8
}

#[cfg(test)]
thread_local! {
    /// (first index, index count, shader, flags, slot names, consts_a, consts_b)
    pub(crate) static MATS89: std::cell::RefCell<Vec<(u32, u32, u32, u32, Vec<String>, Vec<f32>, Vec<f32>)>> = const { std::cell::RefCell::new(Vec::new()) };
}
#[cfg(test)]
pub(crate) fn note89(m: &sr_formats::sr2_material::Sr2Material, first: u32, count: u32, slots: Vec<String>) {
    MATS89.with(|v| v.borrow_mut().push((first, count, m.shader, m.flags, slots, m.consts_a.clone(), m.consts_b.clone())));
    EXTRA90.with(|v| v.borrow_mut().push((first, m.extra.clone(), m.unk, m.unk_i))); // deco90: record (u16,u16,u16) entries = sampler states? (probe)
}
#[cfg(test)]
thread_local! {
    /// deco90 probe: (first index, Sr2Material.extra, unk, unk_i)
    pub(crate) static EXTRA90: std::cell::RefCell<Vec<(u32, Vec<[u16; 3]>, [u16; 3], i32)>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
mod tests {
    use sr_formats::sr2_tables::Sr2Install;
    use std::collections::HashMap;
    use std::path::PathBuf;

    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn look89_dump() {
        let Some(inst) = Sr2Install::find_default() else { eprintln!("look89: no install - SKIPPED"); return };
        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s89/look89");
        let _ = std::fs::create_dir_all(out.join("fxo"));
        let mut names: HashMap<u32, String> = HashMap::new();
        for v in &inst.vpps { for e in &v.entries { let st = e.name.rsplit_once('.').map(|x| x.0).unwrap_or(&e.name).to_ascii_lowercase(); names.entry(sr_hash::volition_crc(st.as_bytes())).or_insert(st); } }
        // every non-district sub-chunk + bounds
        let mut subs: Vec<(String, glam::Vec2, glam::Vec2, f32, f32)> = Vec::new();
        for v in &inst.vpps { for e in &v.entries { let n = e.name.to_ascii_lowercase(); if let Some(s) = n.strip_suffix(".g_chunk_pc") {
            if subs.iter().any(|x| x.0 == s) { continue; }
            let Some(cpu) = inst.read(&format!("{s}.chunk_pc")) else { continue };
            if let Some((a, b, y0, y1)) = crate::sr2_int87::bounds(&cpu) { subs.push((s.to_string(), a, b, y0, y1)); }
        } } }
        let mut txt = String::new();
        // shop triggers -> chunks around them
        if let Some(d) = inst.read("shops_sr2_city.cts") && let Ok(c) = sr_cutscene::parse(&d) {
            let navs: HashMap<String, glam::Vec3> = c.scene().navpoints.into_iter().filter_map(|p| Some((p.name.to_ascii_lowercase(), p.position?))).collect();
            for t in c.objects_named("Trigger") {
                let Some(name) = t.name.clone() else { continue };
                let act = t.field("Trigger action").and_then(|d| d.value.as_text()).unwrap_or("").to_ascii_lowercase();
                let k = name.to_ascii_lowercase();
                let nav = t.field("Start nav").and_then(|d| d.value.as_text()).map(|n| n.to_ascii_lowercase()).unwrap_or_else(|| k.clone());
                let Some(&p) = navs.get(&nav) else { txt.push_str(&format!("trig {k} act '{act}' nav {nav} MISSING\n")); continue };
                let e = glam::Vec2::new(-p.x, p.z);
                let near: Vec<String> = subs.iter().filter(|s| { let d = (s.1 - e).max(e - s.2).max(glam::Vec2::ZERO).length(); d < 25. && !(s.0.len() == 12 && s.0.starts_with("sr2_chunk")) }).map(|s| format!("{}{}{}", s.0, if crate::sr2_int87::keep(&s.0) { "+" } else { "-" }, if (s.2 - s.1).max_element() > 600. { "BIG" } else { "" })).collect();
                txt.push_str(&format!("trig {k} act '{act}' engine {:.1} {:.1} {:.1} chunks {near:?}\n", -p.x, p.y, p.z));
            }
        }
        // chunks to dump
        let want: Vec<String> = std::env::var("LOOK89_CHUNKS").unwrap_or_else(|_| "sr2_chunk104_bar sr2_chunk115_ls sr2_chunk116_cs sr2_chunk103_tt sr2_ug_chunk159_mall_int".into()).split_whitespace().map(String::from).collect();
        let mut fx: Vec<u32> = Vec::new();
        for s in &want {
            let (Some(cpu), Some(gpu)) = (inst.read(&format!("{s}.chunk_pc")), inst.read(&format!("{s}.g_chunk_pc"))) else { txt.push_str(&format!("chunk {s}: missing\n")); continue };
            super::MATS89.with(|v| v.borrow_mut().clear());
            let c = match crate::sr2_chunk::decode(&cpu, &gpu, s) { Ok(c) => c, Err(e) => { txt.push_str(&format!("chunk {s}: {e}\n")); continue } };
            let lamps = crate::sr2light62::parse(&cpu);
            txt.push_str(&format!("chunk {s}: {} verts {} draws, {} level lights {:?}\n", c.mesh.positions.len(), c.mesh.draws.len(), lamps.len(), lamps.iter().take(40).map(|l| format!("{} {:.1},{:.1},{:.1} c{:.2},{:.2},{:.2} spot{}", l.name, l.pos.x, l.pos.y, l.pos.z, l.color.x, l.color.y, l.color.z, l.spot)).collect::<Vec<_>>()));
            super::MATS89.with(|v| { for (first, count, sh, fl, sl, a, b) in v.borrow().iter() {
                if !fx.contains(sh) { fx.push(*sh); }
                let (mut lo, mut hi) = (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN));
                for &i in c.mesh.indices.get(*first as usize..(*first + *count) as usize).unwrap_or(&[]) { if let Some(p) = c.mesh.positions.get(i as usize) { lo = lo.min(glam::Vec3::from(*p)); hi = hi.max(glam::Vec3::from(*p)); } }
                let r = |v: &Vec<f32>| v.iter().map(|x| (x * 1000.).round() / 1000.).collect::<Vec<_>>();
                let uvr = |uv: &Vec<[f32; 2]>| { let (mut a, mut b) = ([f32::MAX; 2], [f32::MIN; 2]); for &i in c.mesh.indices.get(*first as usize..(*first + *count) as usize).unwrap_or(&[]) { if let Some(u) = uv.get(i as usize) { for k in 0..2 { a[k] = a[k].min(u[k]); b[k] = b[k].max(u[k]); } } } format!("{:.2},{:.2}..{:.2},{:.2}", a[0], a[1], b[0], b[1]) };
                txt.push_str(&format!("    uv0 {} uv1 {} uv2 {}\n", uvr(&c.mesh.uvs), uvr(&c.mesh.uvs1), uvr(&c.mesh.uvs2)));
                txt.push_str(&format!("  mat {sh:08x} {:28} f{fl:x} tris {:6} y {:.2}..{:.2} x {:.1}..{:.1} z {:.1}..{:.1} slots {sl:?} a {:?} b {:?}\n", names.get(sh).map_or("?", |s| s.as_str()), count / 3, lo.y, hi.y, lo.x, hi.x, lo.z, hi.z, r(a), r(b)));
            } });
        }
        // points: lamps of every chunk (district + sub, no mp) near the point + chunks with geometry there
        for pt in std::env::var("LOOK89_PTS").unwrap_or_default().split_whitespace() {
            let f: Vec<&str> = pt.split(':').collect(); if f.len() != 3 { continue; }
            let (Ok(x), Ok(z)) = (f[1].parse::<f32>(), f[2].parse::<f32>()) else { continue };
            let e = glam::Vec2::new(x, z);
            txt.push_str(&format!("point {} {x} {z}\n", f[0]));
            for s in subs.iter().filter(|s| !s.0.starts_with("sr2_mp_") && !s.0.contains("alwaysloaded") && e.cmpge(s.1 - glam::Vec2::splat(30.)).all() && e.cmple(s.2 + glam::Vec2::splat(30.)).all()) {
                let (Some(cpu), Some(gpu)) = (inst.read(&format!("{}.chunk_pc", s.0)), inst.read(&format!("{}.g_chunk_pc", s.0))) else { continue };
                let lamps: Vec<String> = crate::sr2light62::parse(&cpu).iter().filter(|l| glam::Vec2::new(l.pos.x, l.pos.z).distance(e) < 30.).map(|l| format!("{} {:.1},{:.1},{:.1} c{:.2},{:.2},{:.2} end{:.1} spot{}", l.name, l.pos.x, l.pos.y, l.pos.z, l.color.x, l.color.y, l.color.z, l.end, l.spot)).collect();
                let n = match crate::sr2_chunk::decode(&cpu, &gpu, &s.0) { Ok(c) => c.mesh.positions.iter().filter(|p| glam::Vec2::new(p[0], p[2]).distance(e) < 10.).count(), Err(_) => 0 };
                if n > 0 || !lamps.is_empty() { txt.push_str(&format!("  {} keep {} verts<10m {n} lamps<30m {lamps:?}\n", s.0, crate::sr2_int87::keep(&s.0))); }
            }
        }
        // textures -> raw rgba (u32 w, u32 h, rgba) for offline viewing
        let _ = std::fs::create_dir_all(out.join("tex"));
        for t in std::env::var("LOOK89_TEX").unwrap_or_default().split_whitespace() {
            match crate::sr2_assets::rgba(t, &[]) { Some((w, h, px)) => { let mut b = Vec::with_capacity(8 + px.len()); b.extend(w.to_le_bytes()); b.extend(h.to_le_bytes()); b.extend(px); let _ = std::fs::write(out.join("tex").join(format!("{t}.rgba")), b); txt.push_str(&format!("tex {t} {w}x{h}\n")); } None => txt.push_str(&format!("tex {t} missing\n")) }
        }
        let mut nf = 0;
        for crc in &fx { let Some(n) = names.get(crc) else { continue }; let base = n.trim_end_matches("_s");
            for suf in ["_s", "_ms", "_c", "_mc"] { let f = format!("{base}{suf}.fxo_pc"); if let Some(d) = inst.read(&f) { let _ = std::fs::write(out.join("fxo").join(&f), d); nf += 1; } } }
        txt.push_str(&format!("look89 dump: {nf} fxo files\n"));
        print!("{txt}");
        let _ = std::fs::write(out.join(format!("dump_{}.txt", std::env::var("LOOK89_TAG").unwrap_or_else(|_| "a".into()))), &txt);
    }

    /// deco90: which textures of the interior sub-chunks do NOT resolve through the engine's texture index (pegs.vpp_pc headers,
    /// sr2_assets::install by_name) -> drawn with the grey '<missing>' checker. Also where they DO exist (any vpp, peg stem).
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn deco90_dump() {
        let Some(inst) = Sr2Install::find_default() else { eprintln!("deco90: no install - SKIPPED"); return };
        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s90/deco90");
        let _ = std::fs::create_dir_all(&out);
        let mut txt = String::new();
        // engine index: pegs.vpp_pc only; full index: every *.peg_pc in every vpp
        let mut eng: HashMap<String, Vec<String>> = HashMap::new();
        let mut all: HashMap<String, Vec<String>> = HashMap::new();
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            let mut np = 0;
            for e in v.entries.iter().filter(|e| e.name.to_ascii_lowercase().ends_with(".peg_pc")) {
                let Ok(h) = v.read(e) else { continue };
                let Ok(p) = sr_formats::sr2_peg::parse(&h) else { continue };
                np += 1;
                let stem = e.name.to_ascii_lowercase().trim_end_matches(".peg_pc").to_string();
                for b in &p.entries {
                    let n = b.name.to_ascii_lowercase();
                    all.entry(n.clone()).or_default().push(format!("{vn}:{stem}"));
                    if vn == "pegs.vpp_pc" { eng.entry(n).or_default().push(stem.clone()); }
                }
            }
            let ns = v.entries.iter().filter(|e| e.name.to_ascii_lowercase().ends_with(".str2_pc")).count();
            txt.push_str(&format!("vpp {vn}: {} entries, {np} pegs, {ns} str2\n", v.entries.len()));
        }
        txt.push_str(&format!("index: engine {} names, all {} names\n", eng.len(), all.len()));
        let mut subs: Vec<String> = Vec::new();
        for v in &inst.vpps { for e in &v.entries { let n = e.name.to_ascii_lowercase(); if let Some(s) = n.strip_suffix(".g_chunk_pc") { if crate::sr2_int87::keep(s) && !subs.iter().any(|x| x == s) { subs.push(s.to_string()); } } } }
        if let Ok(w) = std::env::var("DECO90_CHUNKS") { subs = w.split_whitespace().map(String::from).collect(); }
        subs.sort();
        let mut miss_tot: HashMap<String, (usize, Vec<String>)> = HashMap::new();
        for s in &subs {
            let (Some(cpu), Some(gpu)) = (inst.read(&format!("{s}.chunk_pc")), inst.read(&format!("{s}.g_chunk_pc"))) else { txt.push_str(&format!("chunk {s}: missing files\n")); continue };
            let own = inst.read(&format!("{s}.peg_pc")).is_some();
            super::MATS89.with(|v| v.borrow_mut().clear());
            super::EXTRA90.with(|v| v.borrow_mut().clear());
            let c = match crate::sr2_chunk::decode(&cpu, &gpu, s) { Ok(c) => c, Err(e) => { txt.push_str(&format!("chunk {s}: {e}\n")); continue } };
            let mats: HashMap<u32, (u32, Vec<String>)> = super::MATS89.with(|v| v.borrow().iter().map(|m| (m.0, (m.2, m.4.clone()))).collect());
            let (mut ok, mut bad, mut none) = (0usize, 0usize, 0usize);
            let mut lines = Vec::new();
            for d in &c.mesh.draws {
                let tris = d.index_count / 3;
                let (sh, sl) = mats.get(&d.first_index).cloned().unwrap_or((0, Vec::new()));
                match &d.texture {
                    None => { none += tris as usize; lines.push(format!("    NONE  {:?} tris {tris} shader {sh:08x} slots {sl:?}", d.kind)); }
                    Some(k) if k.starts_with('<') => ok += tris as usize,
                    Some(k) => {
                        let src = c.colors.get(k).map_or(k.as_str(), |x| x.source.as_str()).trim_start_matches("sr2:").to_string();
                        let stem = eng.get(&src).map(|v| v.iter().find(|x| x.as_str() == s.as_str()).or(v.first()).cloned().unwrap_or_default());
                        match stem {
                            Some(st) => { ok += tris as usize; if st != *s && !st.contains("alwaysloaded") && !st.starts_with("sr2_chunk") { lines.push(format!("    OTHER {src} from {st} {:?} tris {tris}", d.kind)); } }
                            None => { bad += tris as usize; let wh = all.get(&src).cloned().unwrap_or_default(); lines.push(format!("    MISS  {src} {:?} tris {tris} shader {sh:08x} in {:?} slots {sl:?}", d.kind, wh.iter().take(4).collect::<Vec<_>>()));
                                let e = miss_tot.entry(src.clone()).or_default(); e.0 += tris as usize; if !e.1.contains(s) { e.1.push(s.clone()); } }
                        }
                    }
                }
            }
            txt.push_str(&format!("chunk {s}: own peg {own} draws {} tris ok {ok} MISS {bad} NONE {none}\n", c.mesh.draws.len()));
            if let Ok(f) = std::env::var("DECO90_UV") { for d in c.mesh.draws.iter().filter(|d| d.texture.as_deref().is_some_and(|t| t.contains(f.as_str()))) {
                let ix = c.mesh.indices.get(d.first_index as usize..(d.first_index + d.index_count) as usize).unwrap_or(&[]);
                let r = |uv: &Vec<[f32; 2]>| { let (mut a, mut b) = ([f32::MAX; 2], [f32::MIN; 2]); for &i in ix { if let Some(u) = uv.get(i as usize) { for k in 0..2 { a[k] = a[k].min(u[k]); b[k] = b[k].max(u[k]); } } } format!("{:.2},{:.2}..{:.2},{:.2}", a[0], a[1], b[0], b[1]) };
                txt.push_str(&format!("    UV {:?} {:?} {:?} tris {} uv0 {} uv1 {} uv2 {}\n", d.kind, d.texture, d.decal.map(|p| p.opacity), d.index_count / 3, r(&c.mesh.uvs), r(&c.mesh.uvs1), r(&c.mesh.uvs2)));
                let ex = super::EXTRA90.with(|v| v.borrow().iter().filter(|e| e.0 <= d.first_index).max_by_key(|e| e.0).map(|e| format!("{:?} unk {:?} {}", e.1, e.2, e.3)));
                let sl = super::MATS89.with(|v| v.borrow().iter().filter(|e| e.0 <= d.first_index).max_by_key(|e| e.0).map(|e| format!("{:08x} {:?}", e.2, e.4)));
                txt.push_str(&format!("      extra {ex:?} mat {sl:?}\n")); // deco90
            } }
            for l in lines { txt.push_str(&l); txt.push('\n'); }
        }
        for st in std::env::var("DECO90_PEG").unwrap_or_default().split_whitespace() { // peg entry flags (decal addressing?)
            if let Some(h) = inst.read(&format!("{st}.peg_pc")) && let Ok(p) = sr_formats::sr2_peg::parse(&h) {
                for e in &p.entries { txt.push_str(&format!("peg {st} {} {}x{} fmt {:#x} flags {:#06x} frames {} mips {}\n", e.name, e.width, e.height, e.format, e.flags, e.frames, e.mips)); }
            }
        }
        for t in std::env::var("DECO90_TEX").unwrap_or_default().split_whitespace() {
            match crate::sr2_assets::rgba(t, &[]) { Some((w, h, px)) => { let mut b = Vec::with_capacity(8 + px.len()); b.extend(w.to_le_bytes()); b.extend(h.to_le_bytes()); b.extend(px); let _ = std::fs::write(out.join(format!("{t}.rgba")), b); txt.push_str(&format!("tex {t} {w}x{h}\n")); } None => txt.push_str(&format!("tex {t} missing\n")) }
        }
        let mut v: Vec<_> = miss_tot.into_iter().collect(); v.sort_by(|a, b| b.1.0.cmp(&a.1.0));
        txt.push_str("=== missing names (tris, chunks):\n");
        for (n, (t, cs)) in v { txt.push_str(&format!("  {n} {t} {:?} in {:?}\n", cs.iter().take(6).collect::<Vec<_>>(), all.get(&n))); }
        print!("{}", txt.lines().take(60).collect::<Vec<_>>().join("\n"));
        let _ = std::fs::write(out.join(format!("dump_{}.txt", std::env::var("DECO90_TAG").unwrap_or_else(|_| "a".into()))), &txt);
    }
}
