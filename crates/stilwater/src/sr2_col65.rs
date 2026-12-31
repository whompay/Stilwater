// SPDX-License-Identifier: Apache-2.0
//! col65: missing prop colliders in SR2 (user: "Missing colliders on stuff"). STILWATER_COL65=0 = old.
//!
//! RETAIL DATA (VERIFIED on sr2_intsrmisprison, sr2_intsrmisprison02, sr2_chunk140, scripts in _engine_scratch/s65/col65):
//! * chunk geometry headers (20 B): u16 kind, u16 banks, u32 index count; kind 0 = GPU render vertex banks (g_chunk_pc),
//!   kind 7 = one CPU-side position-only bank (stride 12) + u16 strip indices stored in the chunk_pc right after the
//!   GPU-bank table (sr2_chunk.rs skips them as `phys`).
//! * model record: 40 B (f32 bbox min/max local @0..24, two head flags @32/@36); each head (12 B) = u16 kind (0 render /
//!   8 CPU physics mesh / 16), u16 batch count, -1, u32 header index; its 16-byte batches follow (bank, start, base, u16
//!   count, u16 material - physics batches use 0xffff or one shared dummy material).
//! * instances (96 B): pos @0, 3x3 @12, model @88, flags @92.
//! * The chunk static collision (sr2_chunk::collision) already CONTAINS the physics meshes of instances with flags 0 or
//!   bit 0x1000 (100% of their vertices lie on static vertices, < 5 cm). Every other rendered instance with a physics
//!   head (flags 0x1 / 0x2 / 0x302 / 0x80002 / 0x100302 ...: dumpsters, lamp posts, concrete barriers, signs, chairs,
//!   couches, tables, gurneys, lockers, TVs, cell doors) has 0-2 % of its physics vertices in the static mesh = retail
//!   gives them their own havok body -> in our engine they were walk-through. col65 adds those meshes to the chunk
//!   collider. Invisible physics-only models (heads 8+8, flags 0x10001) are NOT added (likely occluders/hulls, GUESSED).
use anyhow::{Context, Result, ensure};
use glam::{Affine3A, Mat3, Vec3};
use std::collections::HashSet;

/// col65: STILWATER_COL65=0 = old collision (static mesh / render fallback only).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_COL65").map_or(true, |v| v.trim() != "0"))
}

fn w(b: &[u8], i: usize) -> usize { u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize }
fn h(b: &[u8], i: usize) -> usize { u16::from_le_bytes(b[i..i + 2].try_into().unwrap()) as usize }
fn v3(b: &[u8], i: usize) -> Vec3 {
    let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    Vec3::new(f(i), f(i + 4), f(i + 8))
}

struct Cur<'a> { b: &'a [u8], p: usize }
impl<'a> Cur<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let r = self.b.get(self.p..self.p.checked_add(n).context("overflow")?).context("col65: chunk ends early")?;
        self.p += n;
        Ok(r)
    }
    fn align(&mut self, n: usize) { self.p = self.p.next_multiple_of(n); }
    fn count(&mut self) -> Result<usize> { Ok(w(self.take(4)?, 0)) }
}

/// One rendered instance of the chunk (for the audit) + its physics mesh in engine space when retail gives it its own body.
pub(crate) struct Inst {
    pub index: usize,
    pub flags: u32,
    pub model: usize,
    /// world (engine space, x negated) AABB of the model bbox
    pub lo: Vec3,
    pub hi: Vec3,
    /// rendered (head 0 = kind 0 with at least one real material batch)
    pub visible: bool,
    /// has a physics (kind 8) head
    pub has_phys: bool,
    /// physics mesh added by col65 (empty = none)
    pub verts: Vec<[f32; 3]>,
    pub tris: Vec<[u32; 3]>,
}

/// col65: rule for which instances get their own physics mesh as a collider (see module doc).
fn wants(flags: u32, kinds: &[usize]) -> bool {
    kinds.first().is_some_and(|&k| k != 8) && kinds.contains(&8) && flags & 0xffff != 0 && flags & 0x1000 == 0
}

/// Walk an SR2 chunk_pc (same order as sr2_chunk::decode_filter) and return every instance with its physics collider.
pub(crate) fn instances(cpu: &[u8], skip: &HashSet<usize>) -> Result<Vec<Inst>> {
    let mut r = Cur { b: cpu, p: 0 };
    let header = r.take(256)?;
    ensure!(w(header, 0) == 0xbbcaca12 && w(header, 4) == 121, "unsupported SR2 chunk");
    let n = r.count()?;
    r.take(n * 4)?;
    let mut names78: Vec<String> = Vec::with_capacity(n); // float78: texture names (blob-shadow card test)
    for _ in 0..n {
        let len = cpu.get(r.p..).and_then(|s| s.iter().position(|&x| x == 0)).context("texture name")?;
        let b = r.take(len + 1)?;
        names78.push(String::from_utf8_lossy(&b[..len]).to_ascii_lowercase());
    }
    r.align(16);
    let counts = r.take(32)?;
    let nmodels = w(counts, 0);
    r.take(nmodels * 24)?;
    r.align(16);
    let inst = r.take(w(counts, 4) * 96)?;
    for (at, size) in [(12, 100), (16, 52)] {
        r.align(16);
        r.take(w(counts, at) * size)?;
    }
    r.align(16);
    // static collision (skipped here)
    let nv = r.count()?; r.take(nv * 12)?;
    let ns = r.count()?; r.take(ns * 3)?;
    let nf = r.count()?; r.take(nf * 4)?;
    let nx = r.count()?; r.take(nx * 12)?;
    r.align(16);
    let mopp = r.count()?;
    r.align(16);
    r.take(mopp)?;
    r.align(4);
    r.take(24)?;
    r.align(16);
    let headers = r.take(w(counts, 8) * 20)?;
    // header index -> (vertex count, index count) of its CPU physics bank
    let mut phys_dims: Vec<Option<(usize, usize)>> = Vec::new();
    for hd in headers.chunks_exact(20) {
        let mut dims = None;
        for bank in r.take(h(hd, 2) * 16)?.chunks_exact(16) {
            if h(hd, 0) == 7 { dims = Some((w(bank, 4), w(hd, 4))); }
        }
        phys_dims.push(dims);
    }
    r.align(16);
    let mut phys: Vec<Option<(&[u8], &[u8])>> = vec![None; phys_dims.len()];
    for (k, d) in phys_dims.iter().enumerate() {
        let Some((v, i)) = *d else { continue };
        let vb = r.take(v * 12)?;
        r.align(16);
        let ib = r.take(i * 2)?;
        r.align(16);
        phys[k] = Some((vb, ib));
    }
    let block = sr_formats::sr2_material::parse_material_block(cpu, r.p)?;
    r.p = block.end;
    for &(_, _, n, _) in &block.bindings { r.take(n as usize * 4)?; }
    let nmat = block.materials.len();
    let card78: Vec<bool> = block.materials.iter().map(|m| crate::sr2_missionveh65::blob_card78(m, &names78)).collect(); // float78
    // models: (bbox lo, hi, heads [(kind, header, batches)])
    struct Model<'a> { lo: Vec3, hi: Vec3, heads: Vec<(usize, usize, &'a [u8])> }
    let mut models = Vec::with_capacity(nmodels);
    for _ in 0..nmodels {
        let m = r.take(40)?;
        r.align(16);
        let mut hs = Vec::new();
        for j in 0..2 {
            if w(m, 32 + 4 * j) != 0 {
                let hd = r.take(12)?;
                r.align(16);
                hs.push((h(hd, 0), h(hd, 2), w(hd, 8)));
            }
        }
        let mut heads = Vec::new();
        for (kind, nb, hidx) in hs { heads.push((kind, hidx, r.take(nb * 16)?)); }
        models.push(Model { lo: v3(m, 0), hi: v3(m, 12), heads });
    }
    let mut out = Vec::with_capacity(inst.len() / 96);
    for (k, o) in inst.chunks_exact(96).enumerate() {
        if skip.contains(&k) { continue; }
        let mi = w(o, 88);
        let Some(m) = models.get(mi) else { continue };
        let flags = w(o, 92) as u32;
        let t = Affine3A::from_mat3_translation(Mat3::from_cols(v3(o, 12), v3(o, 24), v3(o, 36)), v3(o, 0));
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for c in 0..8 {
            let l = Vec3::new(if c & 1 == 0 { m.lo.x } else { m.hi.x }, if c & 2 == 0 { m.lo.y } else { m.hi.y }, if c & 4 == 0 { m.lo.z } else { m.hi.z });
            let p = t.transform_point3(l);
            let p = Vec3::new(-p.x, p.y, p.z);
            lo = lo.min(p);
            hi = hi.max(p);
        }
        let kinds: Vec<usize> = m.heads.iter().map(|x| x.0).collect();
        let visible = m.heads.first().is_some_and(|(kind, _, b)| *kind == 0 && b.chunks_exact(16).any(|d| h(d, 14) < nmat));
        let mut e = Inst { index: k, flags, model: mi, lo, hi, visible, has_phys: kinds.contains(&8), verts: Vec::new(), tris: Vec::new() };
        // float78: retail blob-shadow card (sr2-simplediffuse1_s + genshadowcircle, sr2_chunk140 docks: 3 flat 100-220 m planes at y 0,
        // 1.3 m over the deck) has a physics head too; as a collider it held the tss01 roadblock cop cars + NPCs in the air. No collider.
        let card = crate::sr2_missionveh65::float78_on() && m.heads.first().is_some_and(|(kind, _, b)| *kind == 0 && b.chunks_exact(16).filter(|d| h(d, 14) < nmat).count() > 0 && b.chunks_exact(16).filter(|d| h(d, 14) < nmat).all(|d| card78[h(d, 14)]));
        if card { log::info!("float78: col65 inst {k} model {mi} flags {flags:#x} = blob-shadow card -> no collider"); }
        if wants(flags, &kinds) && !card {
            for (kind, hidx, batches) in &m.heads {
                if *kind != 8 { continue; }
                let Some(Some((vb, ib))) = phys.get(*hidx) else { continue };
                for d in batches.chunks_exact(16) {
                    let (start, base, count) = (w(d, 4), w(d, 8), h(d, 12));
                    let Some(strip) = ib.get(start * 2..(start + count) * 2) else { continue };
                    let first = e.verts.len() as u32;
                    let nverts = vb.len() / 12;
                    if base >= nverts { continue; }
                    for v in vb[base * 12..].chunks_exact(12) {
                        let p = t.transform_point3(v3(v, 0));
                        e.verts.push([-p.x, p.y, p.z]);
                    }
                    let nv = (nverts - base) as u32;
                    for i in 2..count {
                        let a = h(strip, 2 * i - 4) as u32;
                        let b = h(strip, 2 * i - 2) as u32;
                        let c = h(strip, 2 * i) as u32;
                        if a == b || b == c || a == c || a >= nv || b >= nv || c >= nv { continue; }
                        let (a, b, c) = (a + first, b + first, c + first);
                        e.tris.push(if i % 2 == 0 { [a, c, b] } else { [a, b, c] });
                    }
                }
            }
        }
        out.push(e);
    }
    Ok(out)
}

/// col65: static collision of a chunk + the physics meshes of its prop instances (retail own havok bodies).
/// `cpu` = the chunk_pc bytes; `skip` = instances not installed (cutscene hide / door61 leaves have their own colliders).
pub(crate) fn add_props(name: &str, cpu: Option<&[u8]>, skip: &HashSet<usize>, sv: &[[f32; 3]], st: &[[u32; 3]]) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let (mut v, mut t) = (sv.to_vec(), st.to_vec());
    let Some(cpu) = cpu else { return (v, t) };
    match instances(cpu, skip) {
        Ok(list) => {
            let (mut n, mut tris) = (0, 0);
            for e in list.into_iter().filter(|e| !e.tris.is_empty()) {
                if crate::sr2_coll78::on() && crate::sr2_coll78::sheet78(&e.verts, &e.tris) { log::info!("coll78: {name}: inst {} model {} flags {:#x} = invisible flat sheet ({} tris at y {:.2}) -> no collider", e.index, e.model, e.flags, e.tris.len(), e.verts.first().map_or(0.0, |p| p[1])); continue; } // coll78
                let base = v.len() as u32;
                v.extend(e.verts);
                tris += e.tris.len();
                t.extend(e.tris.into_iter().map(|x| [x[0] + base, x[1] + base, x[2] + base]));
                n += 1;
            }
            log::info!("col65: {name}: +{n} prop colliders ({tris} tris) on {} static tris", st.len());
        }
        Err(e) => log::warn!("col65: {name}: {e:#}"),
    }
    (v, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// col65: dump raw SR2 chunk files for offline analysis (python) to _engine_scratch/s65/col65/raw.
    #[test]
    fn col65_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("col65: no SR2 install"); return };
        let list = std::env::var("COL65_CHUNKS").unwrap_or_else(|_| "sr2_intsrmisprison,sr2_intsrmisprison02,sr2_chunk140".into());
        let out = std::path::Path::new("../../_engine_scratch/s65/col65/raw");
        let _ = std::fs::create_dir_all(out);
        for ch in list.split(',') {
            for ext in ["chunk_pc", "g_chunk_pc"] {
                match inst.read(&format!("{ch}.{ext}")) {
                    Some(d) => { let _ = std::fs::write(out.join(format!("{ch}.{ext}")), &d); println!("col65 dump {ch}.{ext} {} bytes", d.len()); }
                    None => println!("col65 dump {ch}.{ext} MISSING"),
                }
            }
        }
    }

    /// col65: audit = visible instances (>= 0.4 m tall) with NO collision triangle in their box above their bottom 0.25 m,
    /// with the game's collision before (static or render fallback, as sr2_map install) and after col65.
    #[test]
    fn col65_audit() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("col65: no SR2 install"); return };
        let list = std::env::var("COL65_CHUNKS").unwrap_or_else(|_| "sr2_intsrmisprison,sr2_intsrmisprison02,sr2_chunk140".into());
        let mut log = String::new();
        for ch in list.split(',') {
            let (Some(cpu), Some(gpu)) = (inst.read(&format!("{ch}.chunk_pc")), inst.read(&format!("{ch}.g_chunk_pc"))) else { log += &format!("{ch}: missing\n"); continue };
            let t0 = std::time::Instant::now();
            let chunk = crate::sr2_chunk::decode(&cpu, &gpu, ch).unwrap();
            let (ov, ot): (Vec<[f32; 3]>, Vec<[u32; 3]>) = if chunk.collision_triangles.is_empty() {
                (chunk.mesh.positions.clone(), chunk.mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect())
            } else { (chunk.collision_vertices.clone(), chunk.collision_triangles.clone()) };
            let t1 = std::time::Instant::now();
            let (nv, nt) = if chunk.collision_triangles.is_empty() { (ov.clone(), ot.clone()) } else { add_props(ch, Some(&cpu), &HashSet::new(), &ov, &ot) };
            let add_ms = t1.elapsed().as_secs_f32() * 1000.;
            let list = instances(&cpu, &HashSet::new()).unwrap();
            let cent = |v: &[[f32; 3]], t: &[[u32; 3]]| t.iter().map(|x| (Vec3::from(v[x[0] as usize]) + Vec3::from(v[x[1] as usize]) + Vec3::from(v[x[2] as usize])) / 3.).collect::<Vec<_>>();
            let (oc, nc) = (cent(&ov, &ot), cent(&nv, &nt));
            let covered = |c: &[Vec3], e: &Inst| { let lo = Vec3::new(e.lo.x - 0.1, e.lo.y + 0.25, e.lo.z - 0.1); let hi = e.hi + 0.1; c.iter().any(|p| p.cmpge(lo).all() && p.cmple(hi).all()) };
            let (mut vis, mut miss_old, mut miss_new) = (0, 0, 0);
            let mut fixed = Vec::new();
            let mut still = std::collections::BTreeMap::<String, usize>::new();
            for e in list.iter().filter(|e| e.visible && e.hi.y - e.lo.y >= 0.4 && (e.hi - e.lo).max_element() < 40.) {
                vis += 1;
                let o = covered(&oc, e);
                let n = covered(&nc, e);
                if !o { miss_old += 1; }
                if !n { miss_new += 1; *still.entry(format!("{:#x} phys={}", e.flags, e.has_phys)).or_default() += 1; }
                if !o && n && fixed.len() < 40 { fixed.push(format!("inst {} model {} flags {:#x} box {:.1} {:.1} {:.1} .. {:.1} {:.1} {:.1}", e.index, e.model, e.flags, e.lo.x, e.lo.y, e.lo.z, e.hi.x, e.hi.y, e.hi.z)); }
            }
            log += &format!("== {ch}: static tris {} (fallback render: {}), col65 tris {} -> {} (+{:.1} ms)\n  visible instances {vis}: WITHOUT collision before {miss_old}, after {miss_new}\n  still missing by flags {still:?}\n  FIXED examples:\n    {}\n  decode {:.0} ms\n",
                chunk.collision_triangles.len(), chunk.collision_triangles.is_empty(), ot.len(), nt.len(), add_ms, fixed.join("\n    "), (t1 - t0).as_secs_f32() * 1000.);
        }
        println!("{log}");
        let _ = std::fs::create_dir_all("../../_engine_scratch/s65/col65");
        let _ = std::fs::write("../../_engine_scratch/s65/col65/audit.txt", &log);
    }
}
