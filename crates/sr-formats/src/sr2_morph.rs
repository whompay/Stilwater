// SPDX-License-Identifier: Apache-2.0
// sr2chr43: new file - Saints Row 2 PC morph banks (.morph_pc, meshes.vpp_pc).
//! SR2 `.morph_pc` reader (little-endian). Layout VERIFIED on retail bytes (Codex
//! cx5_sr2chr43_sr2_morph43 + own hexdumps of npc_business_male / young_male_generic / cop / fat_female):
//! header 0x00 magic 0x1337BEEF, 0x04 version 3, 0x08 target count, 0x0C part count,
//! 0x10 / 0x14 offsets of the per-part u16 vertex counts of section 0 / 1 (section 0 count =
//! cmesh LOD0 vertex count, e.g. business_male 18962), 0x18 section count (2), 0x1C / 0x20
//! section 0 / 1 target-record offsets, 0x24 remap-table offset (4 B entries u16 part, u16 vertex,
//! to end of file). Target record 36 B: u32 name hash, u32 row count, f32[3] position scale,
//! f32[3] normal scale, u32 row offset. Row 12 B: i16[3] position delta, u16 remap slot,
//! i8[3] normal delta, u8 remap entry count (the delta applies to `count` consecutive remap entries).
//! GUESSED: decode = q/32767*pos_scale, q/127*nrm_scale (deltas then are <= ~1.3 cm: NPC morphs are
//! small breathing / face targets, NOT fat/thin body shapes); section 1 = a second (shadow?) vertex set.

use crate::bytes::{ParseError, Result};

pub const SR2_MORPH_MAGIC: u32 = 0x1337_BEEF;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sr2MorphDelta {
    pub part: u16,
    /// Vertex index inside `part` (section 0: cmesh LOD0 vertex for single-part banks).
    pub vertex: u16,
    pub dpos: [f32; 3],
    pub dnrm: [f32; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sr2MorphTarget {
    /// 32-bit name hash (not volition_crc of any creator/xtbl name tried so far).
    pub hash: u32,
    pub pos_scale: [f32; 3],
    pub nrm_scale: [f32; 3],
    /// Expanded (one per remap entry).
    pub deltas: Vec<Sr2MorphDelta>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sr2Morph {
    pub version: u32,
    /// Per section: per-part vertex counts.
    pub part_counts: Vec<Vec<u16>>,
    /// Per section: targets (same hashes / order in both sections).
    pub sections: Vec<Vec<Sr2MorphTarget>>,
}

fn bad(s: String) -> ParseError {
    ParseError::Invalid(s)
}
fn rd<const N: usize>(d: &[u8], a: usize) -> Result<[u8; N]> {
    d.get(a..a + N).and_then(|s| s.try_into().ok()).ok_or_else(|| bad(format!("sr2 morph: eof at {a:#x}")))
}
fn u16_(d: &[u8], a: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(rd(d, a)?))
}
fn u32_(d: &[u8], a: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(rd(d, a)?))
}
fn f32_(d: &[u8], a: usize) -> Result<f32> {
    Ok(f32::from_le_bytes(rd(d, a)?))
}

pub fn parse_sr2_morph(d: &[u8]) -> Result<Sr2Morph> {
    if u32_(d, 0)? != SR2_MORPH_MAGIC {
        return Err(bad("sr2 morph: bad magic".into()));
    }
    let version = u32_(d, 4)?;
    let nt = u32_(d, 8)? as usize;
    let np = u32_(d, 12)? as usize;
    let ns = (u32_(d, 0x18)? as usize).min(2);
    if nt > 4096 || np > 256 {
        return Err(bad(format!("sr2 morph: counts {nt} targets {np} parts")));
    }
    let remap = u32_(d, 0x24)? as usize;
    let nremap = d.len().saturating_sub(remap) / 4;
    let mut m = Sr2Morph { version, ..Default::default() };
    for s in 0..ns {
        let co = u32_(d, 0x10 + 4 * s)? as usize;
        m.part_counts.push((0..np).map(|p| u16_(d, co + 2 * p)).collect::<Result<_>>()?);
        let so = u32_(d, 0x1C + 4 * s)? as usize;
        let mut ts = Vec::with_capacity(nt);
        for t in 0..nt {
            let r = so + 36 * t;
            let (hash, rows) = (u32_(d, r)?, u32_(d, r + 4)? as usize);
            let f3 = |a: usize| -> Result<[f32; 3]> { Ok([f32_(d, a)?, f32_(d, a + 4)?, f32_(d, a + 8)?]) };
            let (ps, ns_) = (f3(r + 8)?, f3(r + 20)?);
            let off = u32_(d, r + 32)? as usize;
            let mut deltas = Vec::with_capacity(rows);
            for i in 0..rows {
                let b: [u8; 12] = rd(d, off + 12 * i)?;
                let q = |k: usize| i16::from_le_bytes([b[2 * k], b[2 * k + 1]]) as f32 / 32767.0 * ps[k];
                let dpos = [q(0), q(1), q(2)];
                let dnrm = [b[8] as i8 as f32 / 127.0 * ns_[0], b[9] as i8 as f32 / 127.0 * ns_[1], b[10] as i8 as f32 / 127.0 * ns_[2]];
                let (slot, cnt) = (u16::from_le_bytes([b[6], b[7]]) as usize, b[11] as usize);
                if slot + cnt > nremap {
                    return Err(bad(format!("sr2 morph: remap {slot}+{cnt} > {nremap}")));
                }
                for k in slot..slot + cnt {
                    let (part, vertex) = (u16_(d, remap + 4 * k)?, u16_(d, remap + 4 * k + 2)?);
                    deltas.push(Sr2MorphDelta { part, vertex, dpos, dnrm });
                }
            }
            ts.push(Sr2MorphTarget { hash, pos_scale: ps, nrm_scale: ns_, deltas });
        }
        m.sections.push(ts);
    }
    Ok(m)
}

/// `<stem>.morph_pc` from the install (meshes.vpp_pc).
pub fn load_sr2_morph(inst: &crate::sr2_tables::Sr2Install, name: &str) -> Result<Sr2Morph> {
    let stem = name.trim_end_matches(".morph_pc").trim_end_matches(".morphx");
    let d = inst.read(&format!("{stem}.morph_pc")).ok_or_else(|| bad(format!("{stem}.morph_pc not found")))?;
    parse_sr2_morph(&d)
}

impl Sr2Morph {
    pub fn hashes(&self) -> Vec<u32> {
        self.sections.first().map(|s| s.iter().map(|t| t.hash).collect()).unwrap_or_default()
    }
    /// Add `w * delta` of target `hash` (section 0) to `pos` / `nrm` (cmesh LOD0 order; part p's
    /// vertices follow parts 0..p, GUESSED for multi-part banks). Out-of-range vertices are skipped.
    pub fn apply(&self, hash: u32, w: f32, pos: &mut [[f32; 3]], mut nrm: Option<&mut [[f32; 3]]>) -> usize {
        let (Some(ts), Some(pc)) = (self.sections.first(), self.part_counts.first()) else { return 0 };
        let Some(t) = ts.iter().find(|t| t.hash == hash) else { return 0 };
        let base: Vec<usize> = pc.iter().scan(0usize, |a, &c| { let b = *a; *a += c as usize; Some(b) }).collect();
        let mut n = 0;
        for d in &t.deltas {
            let i = base.get(d.part as usize).copied().unwrap_or(usize::MAX).saturating_add(d.vertex as usize);
            let Some(p) = pos.get_mut(i) else { continue };
            for k in 0..3 {
                p[k] += w * d.dpos[k];
            }
            if let Some(nn) = nrm.as_deref_mut().and_then(|v| v.get_mut(i)) {
                for k in 0..3 {
                    nn[k] += w * d.dnrm[k];
                }
            }
            n += 1;
        }
        n
    }
}

// sr2chr43: retail tests (read the SR2 install; output to $SR2CHR42_OUT).
#[cfg(test)]
mod retail43 {
    use super::*;
    use crate::sr2_vpp::{find_sr2_install, Sr2Vpp};
    use std::fmt::Write as _;

    fn out_dir() -> std::path::PathBuf {
        let p = std::env::var_os("SR2CHR42_OUT").map(Into::into).unwrap_or_else(|| std::env::temp_dir().join("sr2chr43"));
        std::fs::create_dir_all(&p).ok();
        p
    }

    /// Every retail .morph_pc parses (bounds-checked); npc_* section-0 vertex count == cmesh LOD0
    /// vertex count; hash census with max |delta|; raw xtbls for hash naming.
    #[test]
    #[ignore]
    fn sr2chr43_morph_all() {
        let Some(dir) = find_sr2_install() else { return };
        let inst = crate::sr2_tables::Sr2Install::find_default().unwrap();
        let v = Sr2Vpp::open(dir.join("meshes.vpp_pc")).unwrap();
        let (mut ok, mut fail, mut npc, mut vmatch, mut vmis) = (0, 0, 0, 0, 0);
        let mut rep = String::new();
        let mut census: std::collections::BTreeMap<u32, (usize, f32)> = Default::default();
        for e in v.entries.iter().filter(|e| e.name.to_ascii_lowercase().ends_with(".morph_pc")) {
            let d = v.read(e).unwrap();
            match parse_sr2_morph(&d) {
                Ok(m) => {
                    ok += 1;
                    for t in m.sections.first().into_iter().flatten() {
                        let mx = t.deltas.iter().flat_map(|d| d.dpos).fold(0f32, |a, b| a.max(b.abs()));
                        let c = census.entry(t.hash).or_default();
                        c.0 += 1;
                        c.1 = c.1.max(mx);
                    }
                    let n = e.name.to_ascii_lowercase();
                    if n.starts_with("npc_") {
                        npc += 1;
                        if let Ok(cm) = crate::sr2_charmesh::load_sr2_charmesh(&inst, &n.replace(".morph_pc", "")) {
                            let mv = m.part_counts[0].iter().map(|&c| c as usize).sum::<usize>();
                            if mv == cm.lods[0].vertices.len() {
                                vmatch += 1;
                            } else {
                                vmis += 1;
                                writeln!(rep, "VCOUNT {n} morph {mv} cmesh {}", cm.lods[0].vertices.len()).ok();
                            }
                        }
                    }
                }
                Err(err) => {
                    fail += 1;
                    writeln!(rep, "FAIL {} {err}", e.name).ok();
                }
            }
        }
        let mut cs: Vec<_> = census.into_iter().collect();
        cs.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
        for (h, (n, mx)) in cs.iter().take(60) {
            writeln!(rep, "HASH {h:08x} files {n} max|dpos| {mx:.4}").ok();
        }
        let s = format!("sr2chr43 morph_all: ok {ok} fail {fail} npc {npc} npc vcount match {vmatch} mismatch {vmis} hashes {}\n", cs.len());
        std::fs::write(out_dir().join("morph_all.txt"), s.clone() + &rep).unwrap();
        for x in ["npc_business_male.xtbl", "player_creation_morph_groups.xtbl", "npc_fat_female.xtbl"] {
            if let Some(b) = inst.read(x) {
                std::fs::write(out_dir().join(format!("{x}.txt")), b).ok();
            }
        }
        eprint!("{s}");
        assert_eq!(fail, 0);
    }
}
