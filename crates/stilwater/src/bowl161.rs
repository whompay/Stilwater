// SPDX-License-Identifier: Apache-2.0
//! bowl161 (s161, USER: "use REAL saints row furniture" for the bowling alley): offline tools run as cargo tests.
//! All are no-ops unless their env var is set (normal `cargo test` stays fast).
//!   STILWATER_B161_PACKS = packfile dir (default ../../../extracted/packfiles)
//!   STILWATER_B161_FIND  = "sofa,couch,booth,..."  -> STILWATER_B161_OUT (default b161_find.txt): every object of every chunk whose
//!                          name contains a term (case-insensitive): chunk, index, name, size, tris, texture names
//!   STILWATER_B161_AREA  = "chunk x0 z0 x1 z1"      -> STILWATER_B161_OUT: every object of that chunk with bounds over the rect (no size filter)
//!   STILWATER_B161_EXPORT = "chunk:object:out.swpm;..." -> object-local .swpm (engine space, origin = instance position, base of
//!                          the bounds printed) with the chunk PEG textures (RGBA + box mips), into STILWATER_B161_DIR (default .)

#[cfg(test)]
mod tests {
    use glam::{Mat4, Vec3};
    use std::fmt::Write as _;

    fn packs() -> sr_formats::vpp::PackSet {
        let d = std::env::var("STILWATER_B161_PACKS").unwrap_or_else(|_| "../../../extracted/packfiles".into());
        sr_formats::vpp::PackSet::open_dir(&d).expect("packs")
    }

    fn chunk_names(p: &sr_formats::vpp::PackSet) -> Vec<String> {
        let mut v: Vec<String> = p.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.clone()).collect();
        v.sort();
        v.dedup();
        v
    }

    fn tex_names(c: &sr_chunk::Chunk, inst: usize) -> Vec<String> {
        let mut t = Vec::new();
        for m in c.meshes.iter().filter(|m| m.instance == inst) {
            for s in &m.submeshes {
                let n = s.texture.and_then(|i| c.textures.get(i)).cloned().unwrap_or_else(|| "-".into());
                if !t.contains(&n) {
                    t.push(n);
                }
            }
        }
        t
    }

    fn line(out: &mut String, stem: &str, oi: usize, o: &sr_chunk::StaticObject, c: &sr_chunk::Chunk) {
        let s = [o.bounds_max[0] - o.bounds_min[0], o.bounds_max[1] - o.bounds_min[1], o.bounds_max[2] - o.bounds_min[2]];
        let (tris, tex) = match o.instance {
            Some(i) => (c.meshes.iter().filter(|m| m.instance == i).map(|m| m.indices.len() / 3).sum::<usize>(), tex_names(c, i).join(",")),
            None => (0, String::new()),
        };
        let _ = writeln!(out, "{stem}\t{oi}\t{}\tinst {:?}\tmin {:.2} {:.2} {:.2}\tsize {:.2} {:.2} {:.2}\ttris {tris}\t{tex}",
            o.name, o.instance, o.bounds_min[0], o.bounds_min[1], o.bounds_min[2], s[0], s[1], s[2]);
    }

    /// b164: STILWATER_B164_PEG = "file.peg_xbox2[,file2...]" -> every texture as <name>.rgba (u32 w, u32 h, RGBA) into STILWATER_B161_DIR
    #[test]
    fn bowl164_peg_dump() {
        let Ok(list) = std::env::var("STILWATER_B164_PEG") else { return };
        let dir = std::env::var("STILWATER_B161_DIR").unwrap_or_else(|_| ".".into());
        let p = packs();
        let mut log = String::new();
        for f in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let Ok(b) = p.read(f) else { let _ = writeln!(log, "{f}: not found"); continue };
            let entries = match sr_formats::peg::entries(&b) {
                Ok(e) => e,
                Err(er) => { let _ = writeln!(log, "{f}: {} bytes, head {:02x?}: {er}", b.len(), &b[..b.len().min(32)]); Vec::new() }
            };
            let _ = writeln!(log, "{f}: {} bytes, {} entries", b.len(), entries.len());
            for e in &entries {
                match sr_formats::peg::decode(&b, e) {
                    Ok(t) => {
                        let mut o = Vec::with_capacity(8 + t.rgba.len());
                        o.extend_from_slice(&(t.width as u32).to_le_bytes());
                        o.extend_from_slice(&(t.height as u32).to_le_bytes());
                        o.extend_from_slice(&t.rgba);
                        let n = e.name.replace(['/', '\\'], "_");
                        std::fs::write(format!("{dir}/{n}.rgba"), o).unwrap();
                        let _ = writeln!(log, "{f}: {} {}x{}", e.name, t.width, t.height);
                    }
                    Err(er) => { let _ = writeln!(log, "{f}: {} decode error {er}", e.name); }
                }
            }
        }
        std::fs::write(format!("{dir}/b164_peg.log"), log).unwrap();
    }

    /// b164: STILWATER_B164_TEXFIND = "tag,graf" -> every texture of every .peg_xbox2 whose name contains a term: listed in
    /// b164_texfind.log and dumped as <peg>__<name>.rgba into STILWATER_B161_DIR
    #[test]
    fn bowl164_texfind() {
        let Ok(terms) = std::env::var("STILWATER_B164_TEXFIND") else { return };
        let terms: Vec<String> = terms.split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect();
        let dir = std::env::var("STILWATER_B161_DIR").unwrap_or_else(|_| ".".into());
        let p = packs();
        let mut names: Vec<String> = p.by_extension("peg_xbox2").map(|(_, e)| e.name.clone()).collect();
        names.sort();
        names.dedup();
        let mut log = String::new();
        let mut seen = std::collections::HashSet::new();
        for f in &names {
            let Ok(b) = p.read(f) else { continue };
            let Ok(entries) = sr_formats::peg::entries(&b) else { continue };
            for e in &entries {
                let l = e.name.to_ascii_lowercase();
                if !terms.iter().any(|t| l.contains(t.as_str())) {
                    continue;
                }
                let _ = writeln!(log, "{f}\t{}\t{}x{}", e.name, e.width, e.height);
                if !seen.insert(l.clone()) {
                    continue;
                }
                if let Ok(t) = sr_formats::peg::decode(&b, e) {
                    let mut o = Vec::with_capacity(8 + t.rgba.len());
                    o.extend_from_slice(&(t.width as u32).to_le_bytes());
                    o.extend_from_slice(&(t.height as u32).to_le_bytes());
                    o.extend_from_slice(&t.rgba);
                    std::fs::write(format!("{dir}/{}.rgba", l.replace(['/', '\\'], "_")), o).unwrap();
                }
            }
        }
        let _ = writeln!(log, "{} pegs searched", names.len());
        std::fs::write(format!("{dir}/b164_texfind.log"), log).unwrap();
    }

    #[test]
    fn bowl161_find() {
        let Ok(terms) = std::env::var("STILWATER_B161_FIND") else { return };
        let terms: Vec<String> = terms.split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect();
        let p = packs();
        let mut out = String::new();
        for n in chunk_names(&p) {
            let Ok(d) = p.read(&n) else { continue };
            let Ok(c) = sr_chunk::parse(&d) else { continue };
            let stem = n.trim_end_matches(".bbchunk_xbox2");
            for (oi, o) in c.objects.iter().enumerate() {
                let l = o.name.to_ascii_lowercase();
                if terms.iter().any(|t| l.contains(t.as_str())) {
                    line(&mut out, stem, oi, o, &c);
                }
            }
        }
        std::fs::write(std::env::var("STILWATER_B161_OUT").unwrap_or_else(|_| "b161_find.txt".into()), out).unwrap();
    }

    #[test]
    fn bowl161_area() {
        let Ok(a) = std::env::var("STILWATER_B161_AREA") else { return };
        let w: Vec<&str> = a.split_whitespace().collect();
        let r: Vec<f32> = w[1..5].iter().map(|s| s.parse().unwrap()).collect();
        let p = packs();
        let d = p.read(&format!("{}.bbchunk_xbox2", w[0])).expect("chunk");
        let c = sr_chunk::parse(&d).expect("parse");
        let mut out = String::new();
        for (oi, o) in c.objects.iter().enumerate() {
            if o.bounds_max[0] >= r[0] && o.bounds_min[0] <= r[2] && o.bounds_max[2] >= r[1] && o.bounds_min[2] <= r[3] {
                line(&mut out, w[0], oi, o, &c);
            }
        }
        std::fs::write(std::env::var("STILWATER_B161_OUT").unwrap_or_else(|_| "b161_area.txt".into()), out).unwrap();
    }

    fn mips(w: usize, h: usize, rgba: &[u8]) -> Vec<Vec<u8>> {
        let mut lv = vec![rgba.to_vec()];
        let (mut w, mut h) = (w, h);
        while w > 1 || h > 1 {
            let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
            let src = lv.last().unwrap();
            let mut dst = vec![0u8; nw * nh * 4];
            for y in 0..nh {
                for x in 0..nw {
                    for k in 0..4 {
                        let mut s = 0u32;
                        let mut n = 0u32;
                        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                            let (sx, sy) = ((x * 2 + dx).min(w - 1), (y * 2 + dy).min(h - 1));
                            s += src[(sy * w + sx) * 4 + k] as u32;
                            n += 1;
                        }
                        dst[(y * nw + x) * 4 + k] = (s / n) as u8;
                    }
                }
            }
            lv.push(dst);
            (w, h) = (nw, nh);
        }
        lv
    }

    #[test]
    fn bowl161_export() {
        let Ok(spec) = std::env::var("STILWATER_B161_EXPORT") else { return };
        let dir = std::env::var("STILWATER_B161_DIR").unwrap_or_else(|_| ".".into());
        let p = packs();
        let mut log = String::new();
        for item in spec.split(';').filter(|s| !s.trim().is_empty()) {
            let f: Vec<&str> = item.trim().split(':').collect();
            let (stem, oname, outn) = (f[0], f[1], f[2]);
            let d = p.read(&format!("{stem}.bbchunk_xbox2")).expect("chunk");
            let c = sr_chunk::parse(&d).expect("parse");
            // object(s) by name or by #index; 'a+b+c' = merged in the frame of the first
            let mut insts = Vec::new();
            for on in oname.split('+') {
                let o = if let Some(ix) = on.strip_prefix('#') {
                    c.objects.get(ix.parse::<usize>().unwrap())
                } else {
                    c.objects.iter().find(|o| o.name.eq_ignore_ascii_case(on))
                };
                match o.and_then(|o| o.instance) {
                    Some(i) => insts.push(i),
                    None => { let _ = writeln!(log, "{item}: {on} not found / no instance"); }
                }
            }
            let Some(&inst) = insts.first() else { continue };
            // b161: world orientation (models are authored in different up axes; the instance rotation makes them upright):
            // only the instance position is removed, STILWATER_B161_LOCAL=1 = full inverse (authoring frame)
            let wm = Mat4::from_cols_array_2d(&c.instances[inst].world_matrix());
            let im = if std::env::var("STILWATER_B161_LOCAL").is_ok_and(|v| v == "1") { wm.inverse() } else { Mat4::from_translation(-wm.w_axis.truncate()) };
            let peg = p.read(&format!("{stem}.peg_xbox2")).ok();
            let entries = peg.as_ref().and_then(|b| sr_formats::peg::entries(b).ok()).unwrap_or_default();
            let mut verts: Vec<[f32; 8]> = Vec::new();
            let mut idx: Vec<u32> = Vec::new();
            let mut draws: Vec<(u32, u32, u32)> = Vec::new();
            let mut texs: Vec<(String, usize, usize, Vec<Vec<u8>>)> = Vec::new();
            let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for m in c.meshes.iter().filter(|m| insts.contains(&m.instance)) {
                let base = verts.len() as u32;
                for (k, pw) in m.positions.iter().enumerate() {
                    let pl = im.transform_point3(Vec3::from(*pw));
                    let nl = im.transform_vector3(Vec3::from(m.normals.get(k).copied().unwrap_or([0.0, 1.0, 0.0]))).normalize_or_zero();
                    let uv = m.uvs.get(k).copied().unwrap_or([0.0, 0.0]);
                    lo = lo.min(pl);
                    hi = hi.max(pl);
                    verts.push([pl.x, pl.y, pl.z, nl.x, nl.y, nl.z, uv[0], uv[1]]);
                }
                for s in &m.submeshes {
                    let tn = s.texture.and_then(|i| c.textures.get(i)).cloned().unwrap_or_else(|| "b161_grey".into());
                    let key = tn.to_ascii_lowercase().trim_end_matches(".tga").to_string();
                    let ti = match texs.iter().position(|t| t.0 == key) {
                        Some(i) => i,
                        None => {
                            let e = entries.iter().find(|e| e.name.to_ascii_lowercase().trim_end_matches(".tga") == key);
                            let dec = e.and_then(|e| sr_formats::peg::decode(peg.as_ref().unwrap(), e).ok());
                            let (w, h, rgba) = match dec {
                                Some(t) => (t.width, t.height, t.rgba),
                                None => {
                                    let _ = writeln!(log, "{item}: texture {tn} not in {stem}.peg_xbox2 (grey)");
                                    (4, 4, vec![150u8; 64])
                                }
                            };
                            texs.push((key, w, h, mips(w, h, &rgba)));
                            texs.len() - 1
                        }
                    };
                    let first = idx.len() as u32;
                    for k in 0..s.index_count as usize {
                        idx.push(base + m.indices[s.first_index as usize + k]);
                    }
                    draws.push((first, s.index_count, ti as u32));
                }
            }
            let mut b = Vec::new();
            b.extend_from_slice(b"SWPM");
            for v in [1u32, verts.len() as u32, idx.len() as u32, draws.len() as u32, texs.len() as u32] {
                b.extend_from_slice(&v.to_le_bytes());
            }
            for v in &verts {
                for x in v {
                    b.extend_from_slice(&x.to_le_bytes());
                }
            }
            for i in &idx {
                b.extend_from_slice(&i.to_le_bytes());
            }
            for (a, n, t) in &draws {
                for x in [*a, *n, *t] {
                    b.extend_from_slice(&x.to_le_bytes());
                }
            }
            for (name, w, h, lv) in &texs {
                b.extend_from_slice(&(name.len() as u32).to_le_bytes());
                b.extend_from_slice(name.as_bytes());
                for x in [*w as u32, *h as u32, lv.len() as u32] {
                    b.extend_from_slice(&x.to_le_bytes());
                }
                for l in lv {
                    b.extend_from_slice(&(l.len() as u32).to_le_bytes());
                    b.extend_from_slice(l);
                }
            }
            std::fs::write(format!("{dir}/{outn}"), b).unwrap();
            let _ = writeln!(log, "{item}: {} verts {} tris {} draws, tex [{}], local bounds {:.3?} .. {:.3?}", verts.len(), idx.len() / 3, draws.len(),
                texs.iter().map(|t| format!("{} {}x{}", t.0, t.1, t.2)).collect::<Vec<_>>().join(", "), lo.to_array(), hi.to_array());
        }
        std::fs::write(format!("{dir}/b161_export.log"), log).unwrap();
    }
}
