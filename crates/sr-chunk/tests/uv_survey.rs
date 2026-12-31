// SPDX-License-Identifier: Apache-2.0
//! world13: rendered submeshes whose UV0 is collapsed to one point over the
//! whole submesh (they draw one texel of their texture = flat colour
//! ribbons/boxes, e.g. the blue "wires" in downtown chunk31,
//! `mod_dwnt05a_shd02`). Survey by instance flags, object-name suffix, shader.
use std::collections::HashMap;

#[test]
fn zero_uv_survey() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let (mut nz, mut tz, mut nall) = (0usize, 0usize, 0usize);
    let mut by_flag: HashMap<u32, (usize, usize)> = HashMap::new();
    let mut by_flag_all: HashMap<u32, usize> = HashMap::new();
    let mut by_suffix: HashMap<String, (usize, usize)> = HashMap::new();
    let mut by_shader: HashMap<u32, (usize, usize)> = HashMap::new();
    let mut by_tex: HashMap<String, usize> = HashMap::new();
    let mut examples = Vec::new();
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if !n.starts_with("sr_chunk") || n.contains("_al") {
            continue;
        }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(c) = sr_chunk::parse(&d) else { continue };
        for m in &c.meshes {
            let inst = &c.instances[m.instance];
            let obj = c.objects.iter().find(|o| o.instance == Some(m.instance)).map(|o| o.name.to_ascii_lowercase());
            for s in m.submeshes.iter().filter(|s| s.flags & (sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_POSITION_ONLY) == 0) {
                nall += 1;
                *by_flag_all.entry(inst.flags).or_default() += 1;
                let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                if m.uvs.is_empty() || idx.is_empty() {
                    continue;
                }
                let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
                for &i in idx {
                    let v = m.uvs[i as usize];
                    for k in 0..2 {
                        lo[k] = lo[k].min(v[k]);
                        hi[k] = hi[k].max(v[k]);
                    }
                }
                if hi[0] - lo[0] > 1e-4 || hi[1] - lo[1] > 1e-4 {
                    continue;
                }
                let tris = idx.len() / 3;
                nz += 1;
                tz += tris;
                let f = by_flag.entry(inst.flags).or_default();
                f.0 += 1;
                f.1 += tris;
                let suf = obj.as_deref().map(|o| o.rsplit('_').next().unwrap_or("").trim_end_matches(|c: char| c.is_ascii_digit()).to_owned()).unwrap_or("<noobj>".into());
                let e = by_suffix.entry(suf).or_default();
                e.0 += 1;
                e.1 += tris;
                let sh = c.materials.get(s.material).map_or(0, |m| m.shader);
                let e = by_shader.entry(sh).or_default();
                e.0 += 1;
                e.1 += tris;
                let t = s.texture.and_then(|i| c.texture_name(i)).unwrap_or("-").to_ascii_lowercase();
                *by_tex.entry(t.clone()).or_default() += tris;
                if examples.len() < 40 && tris > 20 {
                    examples.push(format!("{n} mesh inst {} flags {:#x} obj {:?} tris {tris} sub {:#x} shader {sh:08X} tex {t} uv {:?}", m.instance, inst.flags, obj, s.flags, lo));
                }
            }
        }
    }
    println!("ZEROUV: {nz} of {nall} rendered submeshes, {tz} tris");
    let top = |h: Vec<(String, (usize, usize))>| {
        let mut h = h;
        h.sort_by(|a, b| b.1.1.cmp(&a.1.1));
        h.into_iter().take(25).map(|(k, v)| format!("{k}:{}/{}", v.0, v.1)).collect::<Vec<_>>().join(" ")
    };
    println!("by inst flags (subs/tris): {}", top(by_flag.iter().map(|(k, v)| (format!("{k:#x}[all {}]", by_flag_all[k]), *v)).collect()));
    println!("by obj suffix: {}", top(by_suffix.into_iter().collect()));
    println!("by shader: {}", top(by_shader.into_iter().map(|(k, v)| (format!("{k:08X}"), v)).collect()));
    let mut t: Vec<_> = by_tex.into_iter().collect();
    t.sort_by(|a, b| b.1.cmp(&a.1));
    println!("by tex: {:?}", &t[..t.len().min(25)]);
    for e in examples {
        println!("  {e}");
    }
}

/// world13: every instance with flag bit 0x10000 (INSTANCE_SHADOW_PROXY), unmasked.
#[test]
fn flag10000_list() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let mut n = 0;
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let name = entry.name.to_ascii_lowercase();
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(l) = sr_chunk::layout::walk(&d) else { continue };
        let Ok(locals) = sr_chunk::local_meshes(&d, &l) else { continue };
        let Ok(c) = sr_chunk::build_masked(&d, &l, &locals, 0) else { continue };
        for m in &c.meshes {
            let inst = &c.instances[m.instance];
            if inst.flags & 0x10000 == 0 {
                continue;
            }
            n += 1;
            let obj = c.objects.iter().find(|o| o.instance == Some(m.instance)).map(|o| o.name.clone());
            let tex: Vec<&str> = m.submeshes.iter().filter_map(|s| s.texture.and_then(|i| c.texture_name(i))).collect();
            println!("F10000 {name} inst {} flags {:#x} obj {obj:?} tris {} tex {tex:?}", m.instance, inst.flags, m.indices.len() / 3);
        }
    }
    println!("F10000 total {n}");
}
