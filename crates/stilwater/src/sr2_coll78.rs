// SPDX-License-Identifier: Apache-2.0
//! coll78: SR2 "invisible colliders" audit (user, s78: tss01 docks / pier / route). Offline test:
//!   cargo test -p stilwater --bin stilwater coll78_dump -- --ignored --nocapture
//! lists collision triangles (chunk static mesh + col65 prop bodies, exactly as sr2_map installs them) that have NO render
//! triangle near them, grouped by retail source, near the tss01 path. Output _engine_scratch/s78/coll78/dump.txt (+ csv).
//!
//! RETAIL DATA (python on sr2_chunk140, job notes coll78.md): static collision face word = bits 2..8 / 9..15 vertex deltas,
//! bit 30 winding, bits 16..29 = index into the per-chunk "shape" table that follows the faces (12 B: u32 a, u32 b, u32 c).
//! c = flags (== the instance flags when a < instance count, i.e. a = instance index; c bit 0x80000 = a >= instance count =
//! non-instance world piece), b = small id (surface material, GUESSED).
#![allow(dead_code)] // coll78: runtime users come with the fix
use anyhow::{Context, Result, ensure};
use glam::Vec3;

/// coll78: STILWATER_COLL78=0 = old (invisible y-0 sheets over the docks stay solid). DEFAULT ON (job 9743 A/B: =0 player blocked
/// at -1501 -1010 under the sheet, =1 walks the deck to wp12).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_COLL78").map_or(true, |v| v.trim() != "0"))
}

/// coll78: a col65 prop body that is one big flat horizontal sheet (retail sr2_chunk140 inst 2489/2490/2491, sr2_chunk151 inst
/// 1457: 2 tris at y 0.00 over 120-190 m of the tss01 docks, render = the genshadowcircle blob card DOCKS77 skips; sr2_chunk128
/// inst 1649: 32 tris at y 0 over 1.4 km, render wave_killer_gradient). The dock deck is at y -1.3 and the sea at y -6, so retail
/// cannot treat them as solid (player + cars stand on the deck) -> not a collider. Real props are never > 1000 m2 flat sheets.
pub(crate) fn sheet78(verts: &[[f32; 3]], tris: &[[u32; 3]]) -> bool {
    if tris.is_empty() || tris.len() > 64 { return false; }
    let (lo, hi) = verts.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(Vec3::from(*p)), b.max(Vec3::from(*p))));
    hi.y - lo.y < 0.05 && (hi.x - lo.x) * (hi.z - lo.z) > 1000.0
}

/// coll78: QA collision overlay, STILWATER_COLL78_SHOW=1 (collision drawn over the world) / 2 (collision only). Default 0.
pub(crate) fn show() -> u8 {
    static V: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_COLL78_SHOW").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

/// coll78: flat-shaded mesh of a chunk's installed collision (3 cm out along the face normal, untextured).
pub(crate) fn overlay(name: &str, v: &[[f32; 3]], t: &[[u32; 3]]) -> sr_render::MeshData {
    let mut m = sr_render::MeshData { name: format!("coll78:{name}"), ..Default::default() };
    for tri in t {
        let p = tri.map(|i| Vec3::from(v[i as usize]));
        let n = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
        if n == Vec3::ZERO { continue; }
        let base = m.positions.len() as u32;
        for q in p {
            m.positions.push((q + n * 0.03).to_array());
            m.normals.push(n.to_array());
            m.uvs.push([0.0; 2]);
        }
        m.indices.extend_from_slice(&[base, base + 1, base + 2]);
    }
    let n = m.indices.len() as u32;
    m.draws.push(sr_render::DrawRange { first_index: 0, index_count: n, texture: None, kind: sr_render::DrawKind::Opaque, ..Default::default() });
    m.sanitize();
    m
}

/// One static collision face with its retail shape record.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Face78 {
    pub tri: [u32; 3],
    /// index into `shapes`
    pub key: u16,
    /// face word bit 31 (unknown)
    pub hi: bool,
}

pub(crate) struct Static78 {
    pub verts: Vec<[f32; 3]>,
    pub faces: Vec<Face78>,
    /// (a, b, c) per shape record
    pub shapes: Vec<[u32; 3]>,
    pub instances: usize,
}

fn w(b: &[u8], i: usize) -> usize { u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize }

/// coll78: parse the static collision of a chunk_pc with per-face shape keys (same order as sr2_chunk::collision).
pub(crate) fn static78(cpu: &[u8]) -> Result<Static78> {
    let mut p = 0usize;
    let take = |p: &mut usize, n: usize| -> Result<&[u8]> { let r = cpu.get(*p..*p + n).context("coll78: chunk ends early")?; *p += n; Ok(r) };
    let header = take(&mut p, 256)?;
    ensure!(w(header, 0) == 0xbbcaca12 && w(header, 4) == 121, "unsupported SR2 chunk");
    let n = w(take(&mut p, 4)?, 0);
    take(&mut p, n * 4)?;
    for _ in 0..n {
        let len = cpu.get(p..).and_then(|s| s.iter().position(|&x| x == 0)).context("texture name")?;
        p += len + 1;
    }
    p = p.next_multiple_of(16);
    let counts = take(&mut p, 32)?.to_vec();
    take(&mut p, w(&counts, 0) * 24)?;
    p = p.next_multiple_of(16);
    let ninst = w(&counts, 4);
    take(&mut p, ninst * 96)?;
    for (at, size) in [(12, 100), (16, 52)] { p = p.next_multiple_of(16); take(&mut p, w(&counts, at) * size)?; }
    p = p.next_multiple_of(16);
    let nv = w(take(&mut p, 4)?, 0);
    let verts: Vec<[f32; 3]> = take(&mut p, nv * 12)?.chunks_exact(12).map(|v| {
        let f = |o: usize| f32::from_le_bytes(v[o..o + 4].try_into().unwrap());
        [-f(0), f(4), f(8)]
    }).collect();
    let ns = w(take(&mut p, 4)?, 0);
    let starts = take(&mut p, ns * 3)?;
    let nf = w(take(&mut p, 4)?, 0);
    let fw = take(&mut p, nf * 4)?;
    let nx = w(take(&mut p, 4)?, 0);
    let shapes: Vec<[u32; 3]> = take(&mut p, nx * 12)?.chunks_exact(12).map(|s| [w(s, 0) as u32, w(s, 4) as u32, w(s, 8) as u32]).collect();
    let mut faces = Vec::with_capacity(nf);
    let mut end = nf;
    for (base, b) in starts.chunks_exact(3).enumerate().rev() {
        let first = u32::from_le_bytes([b[0], b[1], b[2], 0]) as usize;
        if first == 0xffffff { continue; }
        ensure!(first <= end, "invalid collision face range");
        for f in fw[first * 4..end * 4].chunks_exact(4) {
            let bits = w(f, 0);
            let second = base + ((bits >> 2) & 127);
            let third = second + ((bits >> 9) & 127);
            ensure!(third < verts.len(), "collision vertex outside chunk");
            let (a, b2, c) = (base as u32, second as u32, third as u32);
            let tri = if bits & (1 << 30) == 0 { [a, c, b2] } else { [a, b2, c] };
            faces.push(Face78 { tri, key: ((bits >> 16) & 0x3fff) as u16, hi: bits & (1 << 31) != 0 });
        }
        end = first;
    }
    Ok(Static78 { verts, faces, shapes, instances: ninst })
}

/// Closest distance from p to triangle abc (Ericson 5.1.5).
pub(crate) fn dist_tri(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> f32 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 { return p.distance(a); }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 { return p.distance(b); }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 { let v = d1 / (d1 - d3); return p.distance(a + ab * v); }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 { return p.distance(c); }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 { let w = d2 / (d2 - d6); return p.distance(a + ac * w); }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 { let w = (d4 - d3) / ((d4 - d3) + (d5 - d6)); return p.distance(b + (c - b) * w); }
    let den = 1.0 / (va + vb + vc);
    let (v, w) = (vb * den, vc * den);
    p.distance(a + ab * v + ac * w)
}

/// xz grid of render triangles (2 m cells).
pub(crate) struct Grid78 {
    pub tris: Vec<[Vec3; 3]>,
    cells: std::collections::HashMap<(i32, i32), Vec<u32>>,
}
const CELL: f32 = 2.0;
impl Grid78 {
    pub fn new() -> Self { Self { tris: Vec::new(), cells: Default::default() } }
    pub fn add(&mut self, t: [Vec3; 3]) {
        let lo = t[0].min(t[1]).min(t[2]);
        let hi = t[0].max(t[1]).max(t[2]);
        if (hi - lo).max_element() > 400.0 { return; }
        let id = self.tris.len() as u32;
        self.tris.push(t);
        for x in (lo.x / CELL).floor() as i32..=(hi.x / CELL).floor() as i32 {
            for z in (lo.z / CELL).floor() as i32..=(hi.z / CELL).floor() as i32 {
                self.cells.entry((x, z)).or_default().push(id);
            }
        }
    }
    /// distance from p to the nearest render triangle (capped at `max`).
    pub fn dist(&self, p: Vec3, max: f32) -> f32 {
        let mut best = max;
        let r = (max / CELL).ceil() as i32;
        let (cx, cz) = ((p.x / CELL).floor() as i32, (p.z / CELL).floor() as i32);
        for x in cx - r..=cx + r {
            for z in cz - r..=cz + r {
                let Some(v) = self.cells.get(&(x, z)) else { continue };
                for &i in v {
                    let t = &self.tris[i as usize];
                    let d = dist_tri(p, t[0], t[1], t[2]);
                    if d < best { best = d; }
                }
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, HashSet};
    use std::fmt::Write as _;

    /// tss01 route points (engine space = retail x negated): esc66.md trigger navs + boat.
    const PATH78: [(&str, [f32; 3]); 8] = [
        ("run_gun_start", [-1570., 23., -1024.]), ("cancel", [-1461., -1., -979.]), ("ambush_start", [-1493., -1., -1018.]),
        ("warden", [-1638., -6., -965.]), ("wp12", [-1467., -5., -925.]), ("boat", [-1454.8, -6., -914.8]),
        ("heli_backup", [-1567., 16., -1147.]), ("end_rooftop", [-1575., 18., -1195.]),
    ];

    struct Coll { v: [Vec3; 3], chunk: String, src: String, inst_vis: Option<bool> }

    /// coll78: collision without render near the tss01 route (see module doc). Env COLL78_R (route radius, default 120 m),
    /// COLL78_CHUNKS (comma list overrides the district search), COLL78_TOL (render distance tolerance, default 0.5 m).
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn coll78_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("coll78: no SR2 install"); return };
        let rad: f32 = std::env::var("COLL78_R").ok().and_then(|v| v.parse().ok()).unwrap_or(120.0);
        let tol: f32 = std::env::var("COLL78_TOL").ok().and_then(|v| v.parse().ok()).unwrap_or(0.5);
        let mut log = String::new();
        // districts from city_load *_al bounds (sr2_map City::open)
        let mut stems: Vec<String> = Vec::new();
        let mut ring: Vec<String> = Vec::new(); // render-only neighbours (a chunk's collision can cover geometry drawn by the next chunk)
        if let Ok(l) = std::env::var("COLL78_CHUNKS") { stems = l.split(',').map(|s| s.trim().to_string()).collect(); } else {
            let mut seen = HashSet::new();
            for v in &inst.vpps { for e in &v.entries {
                let Some(stem) = e.name.strip_suffix("_al.chunk_pc") else { continue };
                if !stem.strip_prefix("sr2_chunk").is_some_and(|s| s.len() == 3 && s.bytes().all(|c| c.is_ascii_digit())) || !seen.insert(stem.to_string()) { continue; }
                let Ok(b) = v.read(e) else { continue };
                let Some(b) = b.get(212..236) else { continue };
                let f = |i: usize| f32::from_le_bytes(b[i..i + 4].try_into().unwrap());
                let (mn, mx) = (glam::Vec2::new(-f(12), f(8)), glam::Vec2::new(-f(0), f(20)));
                let d = PATH78.iter().map(|(_, p)| { let q = glam::Vec2::new(p[0], p[2]); (mn - q).max(q - mx).max(glam::Vec2::ZERO).length() }).fold(f32::MAX, f32::min);
                if d < rad { stems.push(stem.to_string()); } else if d < rad + 200.0 { ring.push(stem.to_string()); }
            } }
            stems.sort();
            let extra: Vec<String> = stems.iter().flat_map(|s| [format!("{s}_props"), format!("{s}_alt")]).filter(|s| inst.read(&format!("{s}.g_chunk_pc")).is_some()).collect();
            let _ = writeln!(log, "companions present: {extra:?}");
            stems.extend(extra.into_iter().filter(|s| s.ends_with("_props"))); // game streams _props (DOCKS77), not _alt
        }
        let rx: Vec<String> = ring.iter().flat_map(|s| [s.clone(), format!("{s}_props")]).filter(|s| inst.read(&format!("{s}.g_chunk_pc")).is_some()).collect();
        let _ = writeln!(log, "coll78: chunks {stems:?} render-only ring {rx:?} (route radius {rad} m, tol {tol} m)");
        let mut grid = Grid78::new();
        for st in &rx {
            let (Some(cpu), Some(gpu)) = (inst.read(&format!("{st}.chunk_pc")), inst.read(&format!("{st}.g_chunk_pc"))) else { continue };
            let Ok(ch) = crate::sr2_chunk::decode(&cpu, &gpu, st) else { continue };
            let pos = |i: u32| Vec3::from(ch.mesh.positions[i as usize]);
            for d in &ch.mesh.draws { for t in ch.mesh.indices[d.first_index as usize..(d.first_index + d.index_count) as usize].chunks_exact(3) { grid.add([pos(t[0]), pos(t[1]), pos(t[2])]); } }
        }
        let near_path = |p: Vec3| PATH78.iter().map(|(_, q)| glam::Vec2::new(p.x - q[0], p.z - q[2]).length()).fold(f32::MAX, f32::min) < rad;
        let mut colls: Vec<Coll> = Vec::new();
        for st in &stems {
            let (Some(cpu), Some(gpu)) = (inst.read(&format!("{st}.chunk_pc")), inst.read(&format!("{st}.g_chunk_pc"))) else { let _ = writeln!(log, "{st}: missing"); continue };
            let ch = match crate::sr2_chunk::decode(&cpu, &gpu, st) { Ok(c) => c, Err(e) => { let _ = writeln!(log, "{st}: decode {e:#}"); continue } };
            let pos = |i: u32| Vec3::from(ch.mesh.positions[i as usize]);
            let mut nr = 0;
            for d in &ch.mesh.draws {
                let r = d.first_index as usize..(d.first_index + d.index_count) as usize;
                for t in ch.mesh.indices[r].chunks_exact(3) { grid.add([pos(t[0]), pos(t[1]), pos(t[2])]); nr += 1; }
            }
            let list = crate::sr2_col65::instances(&cpu, &HashSet::new()).unwrap_or_default();
            let vis: BTreeMap<usize, (bool, u32, usize)> = list.iter().map(|e| (e.index, (e.visible, e.flags, e.model))).collect();
            let s = match static78(&cpu) { Ok(s) => s, Err(e) => { let _ = writeln!(log, "{st}: static78 {e:#}"); continue } };
            let _ = writeln!(log, "{st}: render tris {nr} static faces {} (sr2_chunk {}) shapes {} instances {} col65 props {}", s.faces.len(), ch.collision_triangles.len(), s.shapes.len(), s.instances, list.iter().filter(|e| !e.tris.is_empty()).count());
            if s.faces.is_empty() { continue; } // game uses the render mesh -> nothing invisible
            for f in &s.faces {
                let q = |i: u32| Vec3::from(s.verts[i as usize]);
                let sh = s.shapes.get(f.key as usize).copied().unwrap_or([u32::MAX; 3]);
                let iv = (sh[0] as usize) < s.instances;
                let src = if iv { let (v, fl, m) = vis.get(&(sh[0] as usize)).copied().unwrap_or((false, 0, 0)); let _ = v; format!("static inst {} model {m} iflags {fl:#x} mat {} c {:#x} hi {}", sh[0], sh[1], sh[2], f.hi as u8) } else { format!("static world a {} mat {} c {:#x} hi {}", sh[0], sh[1], sh[2], f.hi as u8) };
                colls.push(Coll { v: [q(f.tri[0]), q(f.tri[1]), q(f.tri[2])], chunk: st.clone(), src, inst_vis: iv.then(|| vis.get(&(sh[0] as usize)).is_some_and(|x| x.0)) });
            }
            for e in list.iter().filter(|e| !e.tris.is_empty()) {
                let (lo, hi) = e.verts.iter().fold((Vec3::splat(1e9), Vec3::splat(-1e9)), |(a, b), p| (a.min(Vec3::from(*p)), b.max(Vec3::from(*p))));
                if (hi.x - lo.x) * (hi.z - lo.z) > 200.0 || hi.y - lo.y > 30.0 {
                    let only = HashSet::from([e.index]);
                    let r = crate::sr2_chunk::decode_only(&cpu, &gpu, st, &only).map(|c| format!("render tris {} draws {:?}", c.mesh.indices.len() / 3, c.mesh.draws.iter().map(|d| format!("{:?} {:?}", d.kind, d.texture)).collect::<Vec<_>>())).unwrap_or_else(|e| format!("{e:#}"));
                    let _ = writeln!(log, "BIGPROP {st} inst {} model {} flags {:#x} phys tris {} box {lo:.1}..{hi:.1} | {r}", e.index, e.model, e.flags, e.tris.len());
                }
                for t in &e.tris {
                    let q = |i: u32| Vec3::from(e.verts[i as usize]);
                    colls.push(Coll { v: [q(t[0]), q(t[1]), q(t[2])], chunk: st.clone(), src: format!("col65 inst {} model {} iflags {:#x}", e.index, e.model, e.flags), inst_vis: Some(e.visible) });
                }
            }
        }
        // per group: total tris, unmatched tris, unmatched area, bbox, vertical area
        #[derive(Default)]
        struct G { n: usize, un: usize, area: f32, varea: f32, lo: Vec3, hi: Vec3, vis: Option<bool> }
        let mut groups: BTreeMap<(String, String), G> = BTreeMap::new();
        let mut csv = String::from("chunk,src,x,y,z,ny,area,dist\n");
        // COLL78_BOX="x0 z0 x1 z1": every render + collision tri in that xz box (box_render.csv / box_coll.csv) for side-view plots
        let bx: Vec<f32> = std::env::var("COLL78_BOX").unwrap_or_default().split_whitespace().filter_map(|v| v.parse().ok()).collect();
        let inb = |p: Vec3| bx.len() == 4 && p.x >= bx[0] && p.x <= bx[2] && p.z >= bx[1] && p.z <= bx[3];
        let mut brc = String::from("ax,ay,az,bx,by,bz,cx,cy,cz\n");
        for t in grid.tris.iter().filter(|t| inb((t[0] + t[1] + t[2]) / 3.0)) { let _ = writeln!(brc, "{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2}", t[0].x, t[0].y, t[0].z, t[1].x, t[1].y, t[1].z, t[2].x, t[2].y, t[2].z); }
        let mut bcc = String::from("chunk,src,dist,ax,ay,az,bx,by,bz,cx,cy,cz\n");
        for c in colls.iter().filter(|c| near_path((c.v[0] + c.v[1] + c.v[2]) / 3.0)) {
            let cen = (c.v[0] + c.v[1] + c.v[2]) / 3.0;
            let nrm = (c.v[1] - c.v[0]).cross(c.v[2] - c.v[0]);
            let area = nrm.length() * 0.5;
            let ny = nrm.normalize_or_zero().y.abs();
            // samples: centroid + vertices pulled 25 % toward it
            let d = [cen, c.v[0].lerp(cen, 0.25), c.v[1].lerp(cen, 0.25), c.v[2].lerp(cen, 0.25)].iter().map(|&p| grid.dist(p, 3.0)).fold(0.0f32, f32::max);
            if inb(cen) { let _ = writeln!(bcc, "{},{},{d:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2}", c.chunk, c.src, c.v[0].x, c.v[0].y, c.v[0].z, c.v[1].x, c.v[1].y, c.v[1].z, c.v[2].x, c.v[2].y, c.v[2].z); }
            let g = groups.entry((c.chunk.clone(), c.src.clone())).or_insert_with(|| G { lo: Vec3::splat(1e9), hi: Vec3::splat(-1e9), vis: c.inst_vis, ..Default::default() });
            g.n += 1;
            if d > tol && area > 0.01 {
                g.un += 1; g.area += area; if ny < 0.5 { g.varea += area; }
                g.lo = g.lo.min(c.v[0].min(c.v[1]).min(c.v[2])); g.hi = g.hi.max(c.v[0].max(c.v[1]).max(c.v[2]));
                let _ = writeln!(csv, "{},{},{:.2},{:.2},{:.2},{:.2},{:.3},{:.2}", c.chunk, c.src, cen.x, cen.y, cen.z, ny, area, d);
            }
        }
        let mut v: Vec<_> = groups.iter().filter(|(_, g)| g.un > 0).collect();
        v.sort_by(|a, b| b.1.area.total_cmp(&a.1.area));
        let (tot, un): (usize, usize) = groups.values().fold((0, 0), |(a, b), g| (a + g.n, b + g.un));
        let _ = writeln!(log, "near route: {tot} collision tris, {un} WITHOUT render within {tol} m, {} groups", v.len());
        // by shape flags summary
        let mut by: BTreeMap<String, (usize, usize, f32)> = BTreeMap::new();
        for ((_, src), g) in &groups {
            let k = src.split_whitespace().collect::<Vec<_>>();
            let key = if src.starts_with("col65") { format!("col65 {}", k.get(6).unwrap_or(&"")) } else { let c = src.split(" c ").nth(1).unwrap_or("").split(' ').next().unwrap_or(""); format!("{} c {c} vis {:?}", k[1], g.vis) };
            let e = by.entry(key).or_default(); e.0 += g.n; e.1 += g.un; e.2 += g.area;
        }
        for (k, (n, u, a)) in &by { let _ = writeln!(log, "  by kind {k}: tris {n} unmatched {u} ({:.0} %) area {a:.1} m2", 100.0 * *u as f32 / (*n).max(1) as f32); }
        for ((ch, src), g) in v.iter().take(150) {
            let _ = writeln!(log, "GROUP {ch} | {src} | vis {:?} | tris {} unmatched {} area {:.1} m2 vertical {:.1} m2 | box {:.1} {:.1} {:.1} .. {:.1} {:.1} {:.1}", g.vis, g.n, g.un, g.area, g.varea, g.lo.x, g.lo.y, g.lo.z, g.hi.x, g.hi.y, g.hi.z);
        }
        println!("{log}");
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s78/coll78");
        let _ = std::fs::create_dir_all(&out);
        let _ = std::fs::write(out.join("dump.txt"), &log);
        let _ = std::fs::write(out.join("unmatched.csv"), &csv);
        if bx.len() == 4 { let _ = std::fs::write(out.join("box_render.csv"), &brc); let _ = std::fs::write(out.join("box_coll.csv"), &bcc); }
    }
}
