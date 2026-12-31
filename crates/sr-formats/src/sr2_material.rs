// SPDX-License-Identifier: Apache-2.0
//! sr2tex41: Saints Row 2 PC material records (rl_material block inside car_pc and other mesh headers).
//!
//! sr2tex42: layout fixed (extra 6-byte entries per record u16 @+12, 16-aligned floats) -
//! see parse_material_block. Little-endian. car_pc header: u32 @0x24 texture-name count, u32 @0x28 offset of the
//! texture-name pointer table (u32 file offsets of NUL-terminated `*.tga` / `*.tgn` names),
//! u32 @0x30 offset of the material block. Material block:
//! - 0x24-byte header: u32 material count, 3 x u32 0, u32 constant float count, 2 x u32 0,
//!   u32 binding count, u32 0.
//! - count x 24-byte records: u32 shader handle = volition_crc(fxo name without `.fxo_pc`, e.g.
//!   `sr2-carpaint1_s`; VERIFIED for 13 shaders), u32 material name crc, u32 flags, u16 ?, u16 texture
//!   count, u16 ?, u16 ? (979 or 4), i32 ? (-1 or 0).
//! - count x (u32 float count, u32 float offset) and count x (u32, u32) a second range directly after
//!   the first (constant ranges, in floats, into the constant array; meaning GUESSED).
//! - constant float count x f32.
//! - count x 16 x i32 texture slots: index into the texture-name list, -1 = empty, high bit set =
//!   engine-supplied texture (0x80000001 sits in the reflection slot of car paint, chrome, glass:
//!   GUESSED env/cube map).
//! - binding count x 16 bytes: u32 crc, u32 crc, u16 1, u16 n, i32 -1 (GUESSED constant bindings).

use crate::bytes::{ParseError, Result};

fn u32_at(d: &[u8], at: usize) -> Result<u32> {
    let b = at.checked_add(4).and_then(|e| d.get(at..e)).ok_or(ParseError::Eof { offset: at, wanted: 4, len: d.len() })?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}
fn u16_at(d: &[u8], at: usize) -> Result<u16> {
    let b = at.checked_add(2).and_then(|e| d.get(at..e)).ok_or(ParseError::Eof { offset: at, wanted: 2, len: d.len() })?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

/// One texture slot of a material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sr2TexSlot {
    /// Index into the mesh's texture-name list.
    Index(u32),
    /// High bit set: supplied by the engine (GUESSED reflection / cube map); low bits kept.
    Engine(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sr2Material {
    /// volition_crc of the shader (fxo) name, e.g. `sr2-carpaint1_s`.
    pub shader: u32,
    pub name_crc: u32,
    pub flags: u32,
    /// Raw u16 at +12, +16, +18 and i32 at +20 (meaning unknown).
    pub unk: [u16; 3],
    pub unk_i: i32,
    /// Texture slots in shader order (only the first `texture count` entries, empties kept as None).
    pub slots: Vec<Option<Sr2TexSlot>>,
    /// The two constant ranges (floats), first then second.
    pub consts_a: Vec<f32>,
    pub consts_b: Vec<f32>,
    /// High u16 halves of the two range records (unknown).
    pub range_hi: [u16; 4],
    /// sr2tex42: record u16 @+12 x (u16,u16,u16) entries (meaning GUESSED, e.g. (0,1,3),(0,2,3)
    /// on carpaint).
    pub extra: Vec<[u16; 3]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sr2MaterialBlock {
    pub materials: Vec<Sr2Material>,
    /// (crc, crc, u16, u16) 16-byte binding records (GUESSED meaning).
    pub bindings: Vec<(u32, u32, u16, u16)>,
    /// File offset just past the block.
    pub end: usize,
}

/// Parse the material block at `off`.
pub fn parse_material_block(d: &[u8], off: usize) -> Result<Sr2MaterialBlock> {
    let bad = |m: String| ParseError::Invalid(format!("sr2 material block @{off:#x}: {m}"));
    let n = u32_at(d, off)? as usize;
    let nconst = u32_at(d, off + 16)? as usize;
    let nbind = u32_at(d, off + 28)? as usize;
    if n == 0 || n > 4096 || nconst > 1 << 20 || nbind > 1 << 16 {
        return Err(bad(format!("implausible counts {n} materials {nconst} floats {nbind} bindings")));
    }
    let rec = off + 0x24;
    // sr2tex42: a record with u16 @+12 = k owns k x 6-byte entries (3 x u16), each material's
    // group padded to 4 bytes, right after the record array; the constant floats start 16-aligned.
    // VERIFIED on 8 retail cars (std01 compact03 taxi01 police01 standard02_cs limosuv01
    // bike_rocket01 bike_moped01): every range in bounds, every slot past ntex is -1.
    let ex = rec + n * 24;
    let mut ta = ex;
    let mut groups = Vec::with_capacity(n);
    for i in 0..n {
        let k = u16_at(d, rec + i * 24 + 12)? as usize;
        groups.push((ta, k));
        ta += (k * 6).next_multiple_of(4);
    }
    let tb = ta + n * 8;
    let fl = (tb + n * 8).next_multiple_of(16); // sr2tex42: 16-aligned (absolute file offset)
    let slots_at = fl + nconst * 4;
    let bind_at = slots_at + n * 64;
    let end = bind_at + nbind * 16;
    if end > d.len() {
        return Err(ParseError::Eof { offset: off, wanted: end - off, len: d.len() });
    }
    let float = |i: usize| f32::from_le_bytes([d[fl + i * 4], d[fl + i * 4 + 1], d[fl + i * 4 + 2], d[fl + i * 4 + 3]]);
    let range = |c: usize, o: usize| -> Result<Vec<f32>> {
        if o.checked_add(c).is_none_or(|e| e > nconst) {
            return Err(bad(format!("constant range {o}+{c} past {nconst}")));
        }
        Ok((o..o + c).map(float).collect())
    };
    let mut materials = Vec::with_capacity(n);
    for i in 0..n {
        let r = rec + i * 24;
        let ntex = u16_at(d, r + 14)? as usize;
        if ntex > 16 {
            return Err(bad(format!("material {i}: {ntex} textures")));
        }
        let mut slots = Vec::with_capacity(ntex);
        for k in 0..ntex {
            let v = u32_at(d, slots_at + i * 64 + k * 4)?;
            slots.push(match v {
                0xffff_ffff => None,
                v if v & 0x8000_0000 != 0 => Some(Sr2TexSlot::Engine(v & 0x7fff_ffff)),
                v => Some(Sr2TexSlot::Index(v)),
            });
        }
        // 4 x u16 each: count, ?, offset, ? (high halves non-zero in bikes/boats; meaning GUESSED).
        let (ca, oa) = (u16_at(d, ta + i * 8)? as usize, u16_at(d, ta + i * 8 + 4)? as usize);
        let (cb, ob) = (u16_at(d, tb + i * 8)? as usize, u16_at(d, tb + i * 8 + 4)? as usize);
        let range_hi = [u16_at(d, ta + i * 8 + 2)?, u16_at(d, ta + i * 8 + 6)?, u16_at(d, tb + i * 8 + 2)?, u16_at(d, tb + i * 8 + 6)?];
        materials.push(Sr2Material {
            shader: u32_at(d, r)?,
            name_crc: u32_at(d, r + 4)?,
            flags: u32_at(d, r + 8)?,
            unk: [u16_at(d, r + 12)?, u16_at(d, r + 16)?, u16_at(d, r + 18)?],
            unk_i: u32_at(d, r + 20)? as i32,
            slots,
            consts_a: range(ca, oa)?,
            consts_b: range(cb, ob)?,
            range_hi,
            extra: (0..groups[i].1)
                .map(|k| -> Result<[u16; 3]> { let a = groups[i].0 + k * 6; Ok([u16_at(d, a)?, u16_at(d, a + 2)?, u16_at(d, a + 4)?]) })
                .collect::<Result<Vec<_>>>()?, // sr2tex42
        });
    }
    let mut bindings = Vec::with_capacity(nbind);
    for i in 0..nbind {
        let b = bind_at + i * 16;
        bindings.push((u32_at(d, b)?, u32_at(d, b + 4)?, u16_at(d, b + 8)?, u16_at(d, b + 10)?));
    }
    Ok(Sr2MaterialBlock { materials, bindings, end })
}

/// Texture names from a table of `count` u32 file offsets at `table`.
pub fn parse_texture_names(d: &[u8], table: usize, count: usize) -> Result<Vec<String>> {
    if count > 4096 {
        return Err(ParseError::Invalid(format!("sr2 texture names: implausible count {count}")));
    }
    (0..count)
        .map(|i| {
            let o = u32_at(d, table + i * 4)? as usize;
            let tail = d.get(o..).ok_or(ParseError::Eof { offset: o, wanted: 1, len: d.len() })?;
            let e = tail.iter().position(|&b| b == 0).ok_or_else(|| ParseError::Invalid(format!("sr2 texture name @{o:#x} not terminated")))?;
            Ok(tail[..e].iter().map(|&b| b as char).collect())
        })
        .collect()
}

/// Materials + texture names of a whole `.car_pc` header file.
#[derive(Clone, Debug, PartialEq)]
pub struct Sr2CarMaterials {
    pub textures: Vec<String>,
    pub block: Sr2MaterialBlock,
}

pub fn parse_car_pc_materials(d: &[u8]) -> Result<Sr2CarMaterials> {
    let ntex = u32_at(d, 0x24)? as usize;
    let table = u32_at(d, 0x28)? as usize;
    let mats = u32_at(d, 0x30)? as usize;
    let textures = parse_texture_names(d, table, ntex)?;
    let block = parse_material_block(d, mats)?;
    for (i, m) in block.materials.iter().enumerate() {
        for s in m.slots.iter().flatten() {
            if let Sr2TexSlot::Index(t) = s {
                if *t as usize >= textures.len() {
                    return Err(ParseError::Invalid(format!("car_pc material {i}: texture {t} >= {}", textures.len())));
                }
            }
        }
    }
    Ok(Sr2CarMaterials { textures, block })
}

/// Scan `d` (4-byte aligned) for material blocks that parse and whose slots stay below
/// `max_tex` (for files whose header pointer is not known yet, e.g. cmesh_pc).
pub fn scan_material_blocks(d: &[u8], max_tex: usize) -> Vec<(usize, Sr2MaterialBlock)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 0x24 <= d.len() {
        let n = u32_at(d, at).unwrap_or(0) as usize;
        let zeros = [4, 8, 12, 20, 24, 32].iter().all(|&k| u32_at(d, at + k).unwrap_or(1) == 0);
        if (1..=1024).contains(&n) && zeros {
            if let Ok(b) = parse_material_block(d, at) {
                let ok = b.materials.iter().all(|m| m.slots.iter().flatten().all(|s| !matches!(s, Sr2TexSlot::Index(t) if *t as usize >= max_tex)));
                if ok {
                    let e = b.end;
                    out.push((at, b));
                    at = e.next_multiple_of(4);
                    continue;
                }
            }
        }
        at += 4;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sr2_peg;
    use crate::sr2_vpp::{find_sr2_install, Sr2Vpp};
    use std::path::PathBuf;

    fn out_dir() -> Option<PathBuf> {
        std::env::var_os("SR2TEX41_DUMP").map(PathBuf::from)
    }


    fn vcrc(s: &str) -> u32 {
        s.bytes().fold(0u32, |mut h, b| {
            h ^= b.to_ascii_lowercase() as u32;
            for _ in 0..8 {
                h = if h & 1 != 0 { (h >> 1) ^ 0xEDB8_8320 } else { h >> 1 };
            }
            h
        })
    }

    /// sr2tex41: every retail car_pc material block parses; shader names resolve via fxo names.
    /// IGNORED (reads the whole install). sr2tex42: fixed, run with --ignored.
    #[test]
    #[ignore]
    fn sr2tex41_retail_cars() {
        let Some(dir) = find_sr2_install() else {
            eprintln!("sr2tex41: no install - SKIPPED");
            return;
        };
        let (Ok(meshes), Ok(common)) = (Sr2Vpp::open(dir.join("meshes.vpp_pc")), Sr2Vpp::open(dir.join("common.vpp_pc"))) else { return };
        let names: std::collections::HashMap<u32, String> = common
            .entries
            .iter()
            .filter_map(|e| e.name.strip_suffix(".fxo_pc").map(|n| (vcrc(n), n.to_owned())))
            .collect();
        let (mut ok, mut bad, mut mats) = (0, 0, 0);
        let mut shaders: std::collections::BTreeMap<String, (usize, String)> = Default::default();
        for e in meshes.entries.iter().filter(|e| e.name.ends_with(".car_pc")) {
            let d = meshes.read(e).unwrap();
            match parse_car_pc_materials(&d) {
                Ok(c) => {
                    ok += 1;
                    mats += c.block.materials.len();
                    for m in &c.block.materials {
                        let sn = names.get(&m.shader).cloned().unwrap_or(format!("{:#010x}", m.shader));
                        let ent = shaders.entry(sn).or_insert((0, String::new()));
                        ent.0 += 1;
                        if ent.1.is_empty() {
                            let sl: Vec<String> = m
                                .slots
                                .iter()
                                .map(|s| match s {
                                    None => "-".into(),
                                    Some(Sr2TexSlot::Index(t)) => c.textures[*t as usize].clone(),
                                    Some(Sr2TexSlot::Engine(t)) => format!("ENGINE{t}"),
                                })
                                .collect();
                            ent.1 = format!("{} flags {} unk {:?} {} consts {}+{} hi {:?} {:?} | {:?}", e.name, m.flags, m.unk, m.unk_i, m.consts_a.len(), m.consts_b.len(), m.range_hi, sl, &m.consts_b[..m.consts_b.len().min(12)]);
                        }
                    }
                }
                Err(er) => {
                    bad += 1;
                    eprintln!("sr2tex41: {} {er}", e.name);
                }
            }
        }
        for (k, v) in &shaders {
            eprintln!("sr2tex41 shader {k} x{} : {}", v.0, v.1);
        }
        // sr2tex42: every cmesh_pc: scan for blocks with slots < header texture count (u32 @0x0c).
        let (mut found, mut total, mut multi) = (0, 0, 0);
        let mut csh: std::collections::BTreeMap<String, usize> = Default::default();
        for e in meshes.entries.iter().filter(|e| e.name.ends_with(".cmesh_pc")) {
            total += 1;
            let d = meshes.read(e).unwrap();
            let nt = u32_at(&d, 0x0c).unwrap_or(0) as usize;
            let b = scan_material_blocks(&d, nt.max(1));
            if !b.is_empty() {
                found += 1;
            }
            if b.len() > 1 {
                multi += 1;
            }
            for (_, blk) in &b {
                for m in &blk.materials {
                    *csh.entry(names.get(&m.shader).cloned().unwrap_or(format!("{:#x}", m.shader))).or_default() += 1;
                }
            }
            if found <= 2 && !b.is_empty() {
                eprintln!("sr2tex42 cmesh {} blocks @{:?}", e.name, b.iter().map(|x| x.0).collect::<Vec<_>>());
            }
        }
        eprintln!("sr2tex42 cmesh shaders {csh:?}");
        eprintln!("sr2tex41: car_pc {ok} ok {bad} bad, {mats} materials, {} shaders; cmesh with a block {found}/{total} (more than one: {multi})", shaders.len());
        assert_eq!(bad, 0);
    }

    /// sr2tex41: dump raw car_pc / cmesh_pc headers + peg directories for byte study, and
    /// colourful 407 samples in both channel orders. Runs only with SR2TEX41_DUMP=<dir>.
    #[test]
    fn sr2tex41_dump() {
        let Some(dd) = out_dir() else { return };
        let Some(dir) = find_sr2_install() else {
            eprintln!("sr2tex41: no install");
            return;
        };
        let _ = std::fs::create_dir_all(&dd);
        let meshes = Sr2Vpp::open(dir.join("meshes.vpp_pc")).unwrap();
        let pegs = Sr2Vpp::open(dir.join("pegs.vpp_pc")).unwrap();
        let texs = Sr2Vpp::open(dir.join("textures.vpp_pc")).unwrap();
        let want = std::env::var("SR2TEX41_NAMES").unwrap_or_else(|_| "car_4dr_std01.car_pc,car_2dr_sport01.car_pc,truck_2dr_pickup01.car_pc".into());
        let mut names: Vec<String> = want.split(',').map(str::to_owned).collect();
        // first few of each kind too
        let mut list = String::new();
        for e in &meshes.entries {
            list.push_str(&format!("{} {} {}\n", e.name, e.size, e.stored_size));
        }
        std::fs::write(dd.join("meshes_list.txt"), list).unwrap();
        // sr2tex42: fxo shader names (for crc lookup offline)
        if let Ok(common) = Sr2Vpp::open(dir.join("common.vpp_pc")) {
            let s: String = common.entries.iter().filter_map(|e| e.name.strip_suffix(".fxo_pc")).map(|n| format!("{:08x} {n}\n", vcrc(n))).collect();
            std::fs::write(dd.join("fxo_names.txt"), s).unwrap();
        }
        if let Some(e) = meshes.entries.iter().find(|e| e.name.ends_with(".smesh_pc")) {
            names.push(e.name.clone());
        }
        for n in &names {
            let Some(e) = meshes.find(n) else {
                eprintln!("sr2tex41: {n} missing");
                continue;
            };
            let b = meshes.read(e).unwrap();
            std::fs::write(dd.join(n), &b).unwrap();
            let stem = n.rsplit_once('.').unwrap().0;
            if let Some(pe) = pegs.find(&format!("{stem}.peg_pc")) {
                let h = pegs.read(pe).unwrap();
                let p = sr2_peg::parse(&h).unwrap();
                let mut s = String::new();
                for b in &p.entries {
                    s.push_str(&format!("{} fmt {} {}x{} mips {} frames {} flags {:#x}\n", b.name, b.format, b.width, b.height, b.mips, b.frames, b.flags));
                }
                std::fs::write(dd.join(format!("{stem}.peglist.txt")), s).unwrap();
            }
        }
        // 407 colour study: score each 407 bitmap by colourfulness, dump top 6 as PPM (decoder order = B,G,R,A in memory).
        let mut cands: Vec<(u64, String, String)> = Vec::new();
        for e in &pegs.entries {
            let Ok(p) = sr2_peg::parse(&pegs.read(e).unwrap()) else { continue };
            if !p.entries.iter().any(|b| b.format == 407) {
                continue;
            }
            let stem = e.name.trim_end_matches(".peg_pc").to_owned();
            let Some(ge) = texs.find(&format!("{stem}.g_peg_pc")) else { continue };
            let g = texs.read(ge).unwrap();
            for b in p.entries.iter().filter(|b| b.format == 407) {
                let Ok(im) = sr2_peg::decode(&g, b, 0, 0) else { continue };
                let sat: u64 = im.rgba.chunks_exact(4).map(|c| (c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])) as u64).sum::<u64>() / (im.width * im.height).max(1) as u64;
                cands.push((sat, stem.clone(), b.name.clone()));
                if sat > 40 && cands.iter().filter(|c| c.0 > 40).count() <= 10 {
                    let mut out = format!("P6\n{} {}\n255\n", im.width, im.height).into_bytes();
                    for px in im.rgba.chunks_exact(4) {
                        out.extend_from_slice(&px[..3]);
                    }
                    std::fs::write(dd.join(format!("c407_{}_{}.ppm", stem, b.name.replace('.', "_"))), out).unwrap();
                }
            }
        }
        cands.sort();
        let s: String = cands.iter().rev().take(60).map(|c| format!("{} {} {}\n", c.0, c.1, c.2)).collect();
        std::fs::write(dd.join("c407_rank.txt"), s).unwrap();
        eprintln!("sr2tex41: dumped {} meshes, {} 407 bitmaps", names.len(), cands.len());
    }
}
