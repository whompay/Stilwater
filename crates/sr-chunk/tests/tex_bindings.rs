// SPDX-License-Identifier: Apache-2.0
//! world12: texture binding audit over every stock chunk. Needs `SR1_PACKFILES`.
//! For every material texture reference it resolves the name the way the engine
//! does (own PEG, base chunk PEG, sr_alwaysload, sr_alwaysload_user) and counts
//! unresolved names. It also decodes every same-named texture held by more than
//! one chunk PEG and measures how different the versions are (8x8 colour
//! signature): a renderer texture cache keyed only by name hands chunk B the
//! version that chunk A uploaded first. Run with `--nocapture`.

use sr_formats::peg;
use std::collections::HashMap;

fn base_peg(lname: &str) -> Option<String> {
    let base = lname.strip_prefix("sr_chunk")?;
    let digits: String = base.chars().take_while(|c| c.is_ascii_digit() || *c == 'b').collect();
    Some(format!("sr_chunk{digits}.peg_xbox2"))
}

/// 8x8 average colour grid of a decoded texture (RGB, 0..255).
fn signature(t: &peg::DecodedTexture) -> Vec<f32> {
    let mut out = vec![0f32; 8 * 8 * 3];
    let mut n = vec![0f32; 64];
    for y in 0..t.height {
        for x in 0..t.width {
            let c = (y * 8 / t.height) * 8 + x * 8 / t.width;
            let p = &t.rgba[(y * t.width + x) * 4..][..4];
            for k in 0..3 {
                out[c * 3 + k] += p[k] as f32;
            }
            n[c] += 1.0;
        }
    }
    for c in 0..64 {
        for k in 0..3 {
            out[c * 3 + k] /= n[c].max(1.0);
        }
    }
    out
}

fn sig_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f32>() / a.len() as f32
}

#[test]
fn texture_bindings_all_chunks() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else {
        println!("no packfiles; skipped");
        return;
    };
    // PEG name -> (bytes, entries by lower-case name)
    let mut pegs: HashMap<String, Option<(Vec<u8>, HashMap<String, peg::PegEntry>)>> = HashMap::new();
    let load = |name: &str, pegs: &mut HashMap<String, Option<(Vec<u8>, HashMap<String, peg::PegEntry>)>>| {
        if !pegs.contains_key(name) {
            let v = packs.read(name).ok().and_then(|d| {
                let es = peg::entries(&d).ok()?;
                let map = es.into_iter().map(|e| (e.name.to_ascii_lowercase(), e)).collect();
                Some((d, map))
            });
            pegs.insert(name.to_owned(), v);
        }
    };
    let mut refs = 0usize;
    let mut unresolved: HashMap<String, usize> = HashMap::new();
    let mut stem_only = 0usize;
    // texture name -> list of (peg, chunk) that bind it
    let mut bound: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let mut chunks = 0;
    let names: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.to_ascii_lowercase()).collect();
    for cname in &names {
        let Ok(d) = packs.read(cname) else { continue };
        let Ok(c) = sr_chunk::parse(&d) else { continue };
        chunks += 1;
        let stem = cname.trim_end_matches(".bbchunk_xbox2");
        let mut order = vec![format!("{stem}.peg_xbox2")];
        if let Some(b) = base_peg(stem) {
            order.push(b);
        }
        order.push("sr_alwaysload.peg_xbox2".into());
        order.push("sr_alwaysload_user.peg_xbox2".into());
        order.dedup();
        for p in &order {
            load(p, &mut pegs);
        }
        let mut seen = std::collections::HashSet::new();
        for m in &c.materials {
            for &(_slot, i) in &m.textures {
                let Some(t) = c.texture_name(i) else { continue };
                let t = t.to_ascii_lowercase();
                if !seen.insert(t.clone()) {
                    continue;
                }
                refs += 1;
                let hit = order.iter().find(|p| pegs[*p].as_ref().is_some_and(|(_, m)| m.contains_key(&t)));
                match hit {
                    Some(p) => bound.entry(t).or_default().push((p.clone(), cname.clone())),
                    None => {
                        let st = t.rsplit_once('.').map(|(s, _)| s.to_owned()).unwrap_or(t.clone());
                        if order.iter().any(|p| pegs[p].as_ref().is_some_and(|(_, m)| m.keys().any(|k| k.rsplit_once('.').map(|(s, _)| s) == Some(&st)))) {
                            stem_only += 1;
                            if stem_only <= 30 {
                                println!("  stem-only: {cname} wants {t}");
                            }
                        }
                        *unresolved.entry(t).or_default() += 1;
                    }
                }
            }
        }
    }
    let unresolved_refs: usize = unresolved.values().sum();
    println!("CHUNKS {chunks} unique refs/chunk summed {refs} unresolved {unresolved_refs} ({} names), stem-only matches {stem_only}", unresolved.len());
    let mut u: Vec<_> = unresolved.iter().collect();
    u.sort_by(|a, b| b.1.cmp(a.1));
    println!("top unresolved: {:?}", &u[..u.len().min(25)]);

    // Same name bound from different PEGs: decode and compare.
    let mut multi = 0;
    let mut differ = 0;
    let mut differ_bindings = 0;
    let mut worst: Vec<(f32, String, String, String, (usize, usize), (usize, usize))> = Vec::new();
    for (t, list) in &bound {
        let mut by_peg: Vec<&String> = list.iter().map(|(p, _)| p).collect();
        by_peg.sort();
        by_peg.dedup();
        if by_peg.len() < 2 {
            continue;
        }
        multi += 1;
        let mut sigs = Vec::new();
        for p in &by_peg {
            let (d, m) = pegs[*p].as_ref().unwrap();
            let e = &m[t];
            if let Ok(dec) = peg::decode(d, e) {
                sigs.push(((*p).clone(), signature(&dec), (e.width, e.height)));
            }
        }
        let mut maxd = 0f32;
        let mut pair = None;
        for i in 0..sigs.len() {
            for j in i + 1..sigs.len() {
                let dd = sig_diff(&sigs[i].1, &sigs[j].1);
                if dd > maxd {
                    maxd = dd;
                    pair = Some((i, j));
                }
            }
        }
        if maxd > 25.0 {
            differ += 1;
            differ_bindings += list.len();
            if let Some((i, j)) = pair {
                worst.push((maxd, t.clone(), sigs[i].0.clone(), sigs[j].0.clone(), sigs[i].2, sigs[j].2));
            }
        }
    }
    worst.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    println!("SAME-NAME names bound from >1 PEG: {multi}; visibly different versions (sig diff > 25): {differ} names, {differ_bindings} chunk bindings at risk");
    for w in worst.iter().take(40) {
        println!("  diff {:.0} {} : {} {:?} vs {} {:?}", w.0, w.1, w.2, w.4, w.3, w.5);
    }
}

/// world12: materials whose colour map is NOT in the base slot 0x69B48F91 (or
/// whose base slot holds a placeholder): per shader, the slot list and what
/// `Material::diffuse` picks. Run with `--nocapture`.
#[test]
fn diffuse_slot_survey() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else {
        println!("no packfiles; skipped");
        return;
    };
    // shader -> (materials, batches-weighted count, example lines)
    let mut per: std::collections::BTreeMap<u32, (usize, Vec<String>)> = Default::default();
    let mut total = 0;
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(c) = sr_chunk::parse(&d) else { continue };
        let used: std::collections::HashSet<usize> = c.meshes.iter().flat_map(|m| m.submeshes.iter().map(|s| s.material)).collect();
        for (mi, m) in c.materials.iter().enumerate() {
            if !used.contains(&mi) {
                continue;
            }
            total += 1;
            let name = |i: usize| c.texture_name(i).unwrap_or("?").to_ascii_lowercase();
            let base = m.textures.iter().find(|t| t.0 == sr_chunk::SLOT_BASE).map(|t| name(t.1));
            let ok = base.as_deref().is_some_and(|b| !b.starts_with("missing"));
            if ok {
                continue;
            }
            let e = per.entry(m.shader).or_default();
            e.0 += 1;
            if e.1.len() < 4 {
                let slots: Vec<String> = m.textures.iter().map(|(s, i)| format!("{s:08X}={}", name(*i))).collect();
                e.1.push(format!("{} mat{mi} pick={:?} [{}]", entry.name, m.diffuse.map(name), slots.join(" ")));
            }
        }
    }
    println!("USED MATERIALS {total}; without a usable base slot by shader:");
    for (sh, (n, ex)) in &per {
        println!("SHADER {sh:08X}: {n}");
        for l in ex {
            println!("    {l}");
        }
    }
}

/// world12: what the instances with flag 0x80000 (no static record) draw.
#[test]
fn flag80000_survey() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let mut tex: HashMap<String, (usize, usize)> = HashMap::new();
    let (mut n80, mut nall, mut t80, mut tall) = (0, 0, 0, 0);
    let mut bits: HashMap<u32, usize> = HashMap::new();
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if !n.starts_with("sr_chunk") || n.contains("_al") {
            continue;
        }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(c) = sr_chunk::parse(&d) else { continue };
        let with_obj: std::collections::HashSet<usize> = c.objects.iter().filter_map(|o| o.instance).collect();
        for m in &c.meshes {
            let inst = &c.instances[m.instance];
            let tris: usize = m.submeshes.iter().filter(|s| s.flags & 1 == 0).map(|s| s.index_count as usize / 3).sum();
            nall += 1;
            tall += tris;
            *bits.entry(inst.flags & !0x80000 | if with_obj.contains(&m.instance) { 0x8000_0000 } else { 0 } | (inst.flags & 0x80000)).or_default() += 1;
            let want: u32 = std::env::var("W12_FLAG").ok().and_then(|v| u32::from_str_radix(&v, 16).ok()).unwrap_or(0x2000);
            if inst.flags & want != 0 {
                n80 += 1;
                t80 += tris;
                for s in m.submeshes.iter().filter(|s| s.flags & 1 == 0) {
                    let t = s.texture.and_then(|i| c.texture_name(i)).unwrap_or("-").to_ascii_lowercase();
                    let e = tex.entry(t).or_default();
                    e.0 += 1;
                    e.1 += s.index_count as usize / 3;
                }
            }
        }
    }
    println!("FLAG80000: {n80} of {nall} meshes, {t80} of {tall} tris");
    let mut b: Vec<_> = bits.into_iter().collect();
    b.sort_by(|a, b| b.1.cmp(&a.1));
    println!("flag combos (bit31 = has static record): {:?}", b.iter().take(30).map(|(f, n)| format!("{f:#x}:{n}")).collect::<Vec<_>>());
    let mut t: Vec<_> = tex.into_iter().collect();
    t.sort_by(|a, b| b.1.1.cmp(&a.1.1));
    for (n, (k, tr)) in t.iter().take(40) {
        println!("  {n}: {k} submeshes {tr} tris");
    }
}

/// world12: "obviously wrong texture" detector. A mesh is suspicious when a
/// road/ground texture (curb paint, freeway lane markings, street, crosswalk,
/// stripes, grass, gravel, cliff rock; NOT the freeway deck/side texture) covers more than 150 m2 of near-vertical faces on a mesh
/// taller than 10 m (a building-sized wall wearing a road texture). Counted over
/// every city chunk with every instance baked vs with the proxy instances
/// (`INSTANCE_PROXY`) skipped. The proxies must account for nearly all of them.
#[test]
fn suspicious_bindings() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else {
        println!("no packfiles; skipped");
        return;
    };
    let roadish = |n: &str| {
        let n = n.to_ascii_lowercase();
        ["curbpaint", "freewayln", "ter_street", "xwalk", "strp_co", "grass", "gravel", "cliffrock"].iter().any(|k| n.contains(k))
    };
    let count = |c: &sr_chunk::Chunk, out: &mut Vec<String>| -> usize {
        let mut n = 0;
        for m in &c.meshes {
            if m.bounds_max[1] - m.bounds_min[1] < 10.0 {
                continue;
            }
            let mut area = 0f32;
            let mut tex = String::new();
            for s in m.submeshes.iter().filter(|s| s.flags & (sr_chunk::SUBMESH_POSITION_ONLY | sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER) == 0) {
                let Some(t) = s.texture.and_then(|i| c.texture_name(i)) else { continue };
                if !roadish(t) {
                    continue;
                }
                let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                for tri in idx.chunks_exact(3) {
                    let p = |i: u32| glam::Vec3::from(m.positions[i as usize]);
                    let cr = (p(tri[1]) - p(tri[0])).cross(p(tri[2]) - p(tri[0]));
                    let a = cr.length() * 0.5;
                    if a > 0.0 && (cr.y / (2.0 * a)).abs() < 0.3 {
                        area += a;
                        tex = t.to_owned();
                    }
                }
            }
            if area > 150.0 {
                n += 1;
                out.push(format!("{} inst {} flags {:#x} {tex} {area:.0} m2", c.name, m.instance, c.instances[m.instance].flags));
            }
        }
        n
    };
    let (mut before, mut after, mut chunks) = (0, 0, 0);
    let (mut lb, mut la) = (Vec::new(), Vec::new());
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if !n.starts_with("sr_chunk") && !n.starts_with("sr_hwy") {
            continue;
        }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(l) = sr_chunk::layout::walk(&d) else { continue };
        let Ok(locals) = sr_chunk::local_meshes(&d, &l) else { continue };
        let (Ok(all), Ok(kept)) = (sr_chunk::build_masked(&d, &l, &locals, 0), sr_chunk::build_masked(&d, &l, &locals, sr_chunk::INSTANCE_PROXY)) else { continue };
        chunks += 1;
        before += count(&all, &mut lb);
        after += count(&kept, &mut la);
    }
    println!("SUSPICIOUS road-textured building walls over {chunks} city chunks: all instances {before}, proxies skipped {after}");
    for l in lb.iter().take(15) {
        println!("  before: {l}");
    }
    for l in la.iter().take(30) {
        println!("  after:  {l}");
    }
    // world12: report only for now - the heuristic also counts real cliffs (AL cliff rock); refine before asserting.
    assert!(after <= before);
}
