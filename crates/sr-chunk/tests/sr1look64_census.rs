// SPDX-License-Identifier: Apache-2.0
//! sr1look64: census of retail SR1 city materials carrying Self_Illumination (0x9F9A4F60) or the
//! 0xC5D45655 flag, plus every const/slot of the tod-window shaders: shader, value, textures.
use std::collections::BTreeMap;

const SELF_ILLUM: u32 = 0x9F9A_4F60;
const FLAG: u32 = 0xC5D4_5655;

#[test]
fn sr1look64_census() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let mut names: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.clone()).collect();
    names.sort();
    names.dedup();
    let mut by_shader: BTreeMap<u32, (usize, usize, f32, f32)> = BTreeMap::new(); // mats, tris, min, max self-illum
    let mut all_shaders: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
    let mut printed = 0;
    for cn in &names {
        let Ok(d) = packs.read(cn) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        let mut tris: BTreeMap<usize, usize> = BTreeMap::new();
        for m in &ch.meshes { for s in &m.submeshes { *tris.entry(s.material).or_default() += s.index_count as usize / 3; } }
        for (mi, m) in ch.materials.iter().enumerate() {
            let t = tris.get(&mi).copied().unwrap_or(0);
            let e = all_shaders.entry(m.shader).or_default(); e.0 += 1; e.1 += t;
            let si = m.consts.iter().find(|(h, _)| *h == SELF_ILLUM).map(|(_, v)| v[0]);
            let fl = m.consts.iter().find(|(h, _)| *h == FLAG).map(|(_, v)| *v);
            if si.is_none() && fl.is_none() { continue; }
            let s = si.unwrap_or(-1.0);
            let e = by_shader.entry(m.shader).or_insert((0, 0, f32::MAX, f32::MIN));
            e.0 += 1; e.1 += t; e.2 = e.2.min(s); e.3 = e.3.max(s);
            if printed < 120 && (s > 0.0 || fl.is_some_and(|v| v[0] != 0.0)) {
                printed += 1;
                let tex: Vec<String> = m.textures.iter().map(|&(s, t)| format!("{s:08X}={}", ch.textures.get(t).map(|x| x.as_str()).unwrap_or("?"))).collect();
                let consts: Vec<String> = m.consts.iter().map(|(h, v)| format!("{h:08X}=[{:.3},{:.3},{:.3},{:.3}]", v[0], v[1], v[2], v[3])).collect();
                println!("SI64 {cn} m{mi} sh={:08X} tris={t} si={s:.3} flag={fl:?} tex={} consts={}", m.shader, tex.join(","), consts.join(","));
            }
        }
    }
    for (k, v) in &by_shader { println!("SI64 SHADER {k:08X} mats={} tris={} si {:.3}..{:.3}", v.0, v.1, v.2, v.3); }
    let mut v: Vec<_> = all_shaders.iter().collect();
    v.sort_by_key(|(_, x)| std::cmp::Reverse(x.1));
    for (k, x) in v.iter().take(40) { println!("SI64 ALL {k:08X} mats={} tris={}", x.0, x.1); }
}

/// sr1look64: where are the self-illuminated (Self_Illumination >= 0.5) city submeshes? Centroids in
/// engine space (chunk.merged() = what the game uploads), nearest to the junction test spot first.
#[test]
fn sr1look64_neon_spots() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let mut names: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.clone()).filter(|n| n.starts_with("sr_chunk")).collect();
    names.sort();
    names.dedup();
    let mut out: Vec<(f32, String)> = Vec::new();
    for cn in &names {
        let Ok(d) = packs.read(cn) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        let m = ch.merged();
        for s in &m.submeshes {
            let Some(mat) = ch.materials.get(s.material) else { continue };
            let Some(si) = mat.consts.iter().find(|(h, _)| *h == SELF_ILLUM).map(|(_, v)| v[0]) else { continue };
            if si < 0.5 { continue; }
            let a = s.first_index as usize;
            let b = (a + s.index_count as usize).min(m.indices.len());
            if b <= a { continue; }
            let mut c = [0f32; 3];
            for &i in &m.indices[a..b] { let p = m.positions[i as usize]; for k in 0..3 { c[k] += p[k]; } }
            let n = (b - a) as f32;
            let c = [c[0] / n, c[1] / n, c[2] / n];
            let d = ((c[0] - 747.0).powi(2) + (c[2] - 36.0).powi(2)).sqrt();
            let tex = mat.textures.first().and_then(|&(_, t)| ch.textures.get(t)).map(|x| x.as_str()).unwrap_or("?");
            out.push((d, format!("NEON64 {cn} sh={:08X} si={si:.2} tex={tex} at {:.1} {:.1} {:.1} tris={}", mat.shader, c[0], c[1], c[2], (b - a) / 3)));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    println!("NEON64 total {}", out.len());
    for (d, s) in out.iter().take(60) { println!("{s} d={d:.0}"); }
}
