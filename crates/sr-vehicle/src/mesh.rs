// SPDX-License-Identifier: Apache-2.0
//! Exact walker for the version-28 meshes embedded in `.car_xbox2` files.
//!
//! Every car file holds one main (body) mesh plus one mesh per part. They are
//! ordinary v28 meshes (magic 0x424BD00D, version 28) with one difference:
//! **there is no material block** (materials live once in the car file, see
//! [`crate::material`]); batch material indices index the car-level list.
//!
//! Walk (cursor relative to the mesh start, all big-endian). VERIFIED: walking
//! every one of the 3,280 meshes in the 84 car files ends exactly at the next
//! mesh (or, for the last one, at the car's texture table):
//! ```text
//! 0x00 u32 magic, 0x04 u16 version 28, 0x0C i16 texture count (0 in cars),
//! 0x0E i16 locator count, 0x14 f32[3] sphere centre, 0x20 f32 radius,
//! 0x24 i16 bone count (0 in cars), 0x2C u32 mesh type (always 1 in cars)
//! cursor 0x38: align 16, 4*ntex, align 16, +1 byte, ntex C strings
//! if locators: align 16, n * 96-byte locator {char[64] name, u32 flags, f32[3] pos, f32[4] quat}
//! if bones: align 16, n * u32
//! (no material block)
//! align 4: mesh object (type 0: 40, 1: 56, 2: 60 bytes) {f32[3] min, f32[3] max,
//!   +0x1C i16 submesh count, +0x24 u32 has-12-byte-table, type 1: +0x28/+0x2C
//!   table flags, +0x30 u16 regions per submesh, +0x32 u16 16-byte record count}
//! align 16: submesh_count * 16 {u16 flags, u16 batch count, 3 runtime u32}
//! if +0x24: align 16, submesh_count * 12 {u16 ?, u16 aux batch count, ..}
//! per submesh: [align 16, batches * 8 {u32 first index, u16 count, u16 material}]
//!              align 16, 88-byte buffer descriptor {+4 VB present, +8 IB present,
//!              +0xC u16 vertex count, +0xE u16 index count, +0x10 u16 stride}
//!              if +0x24: [align 16, aux batches * 8], align 16, 16-byte header
//!              {u32 a, u32 b, u16 na, u16 nb}, [align 32, na*2], [align 32, nb*2]
//! type 1 tail (see sw_mesh28 research), then align 4096, per submesh:
//!   IB (align 32, u16 strip) if desc+8 != 0, VB (align 32) if !(flags & 0x20) && desc+4 != 0
//! align 4096 = end
//! ```
//! Vertex layout (VERIFIED by rendering, strides seen in cars: 36, 32, 24):
//! `+0 f32[3]` position, `+0xC` packed normal (3 x signed 10 bits / 511),
//! `+0x10` packed tangent, `+0x14 i16[2]` UV0 (/1024), `+0x18 i16[2]` UV1 when
//! the stride allows (decal/livery UVs: VERIFIED by render). The rest is not decoded. Descriptor `+0x12` = dwords after the
//! fixed 20-byte part (4/3/1), `+0x14` = 2 (UV set count?), both observed only.

use crate::read::{Cursor, f32_at, i16_at, u16_at, u32_at, vec3_at};
use crate::{Error, Result};

pub const MESH_MAGIC: u32 = 0x424B_D00D;

/// A named point on the mesh (headlight, driver seat, exhaust, ...), game space.
#[derive(Clone, Debug)]
pub struct Locator {
    pub name: String,
    /// Opaque; observed 0, 0x28/0x29 (exhausts), 0x48/0x49 (spot lights).
    pub flags: u32,
    pub position: [f32; 3],
    /// (x, y, z, w), unit length.
    pub rotation: [f32; 4],
}

#[derive(Clone, Copy, Debug)]
pub struct Batch {
    pub first_index: u32,
    pub index_count: u16,
    /// Index into the car's material list.
    pub material: u16,
}

#[derive(Clone, Debug)]
pub struct SubMesh {
    pub flags: u16,
    pub batches: Vec<Batch>,
    pub vertex_count: usize,
    pub index_count: usize,
    pub stride: usize,
    /// Absolute offset (in the car file) of the u16 strip, if present.
    pub index_offset: Option<usize>,
    /// Absolute offset of the vertex buffer, if present.
    pub vertex_offset: Option<usize>,
    /// rend150 CARVAR150: retail variant regions: (VID, [(first strip index, index count, material)]). Items with the same
    /// range = alternative materials (same table as the character cmesh). Empty = no table.
    pub regions: Vec<(u32, Vec<(u32, u16, u16)>)>,
}

/// One embedded v28 mesh. Positions are in the game's left-handed space.
#[derive(Clone, Debug)]
pub struct PartMesh {
    /// Absolute file offset of the mesh header.
    pub offset: usize,
    /// Size in bytes (walk end, 4 KiB multiple).
    pub size: usize,
    pub center: [f32; 3],
    pub radius: f32,
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
    pub locators: Vec<Locator>,
    pub submeshes: Vec<SubMesh>,
    /// rend150: variant value lists: (material id, parameter hash, values), e.g. the Base_Paint_Color choices of a paint.
    pub tints: Vec<(u32, u32, Vec<[f32; 4]>)>,
}

/// rend150 CARVAR150: one retail car variant (`<car>.xtbl` Variants): which VIDs and material ids are on.
#[derive(Clone, Debug, Default)]
pub struct Outfit {
    pub name: String,
    pub vids: std::collections::HashSet<u32>,
    /// Every VID any variant of this car mentions (a VID nobody mentions is always drawn).
    pub mentioned: std::collections::HashSet<u32>,
    /// Material ids (crc of the lowercase name) of the variant.
    pub materials: std::collections::HashSet<u32>,
    pub materials_mentioned: std::collections::HashSet<u32>,
}

impl Outfit {
    pub fn active(&self, vid: u32) -> bool {
        vid == 0 || self.vids.contains(&vid) || !self.mentioned.contains(&vid)
    }
}

/// Walk the mesh at `base` in `file`.
pub fn walk(file: &[u8], base: usize) -> Result<PartMesh> {
    let d = file.get(base..).ok_or(Error::Eof(base))?;
    if u32_at(d, 0)? != MESH_MAGIC {
        return Err(Error::Invalid(format!("no mesh magic at {base:#x}")));
    }
    if u16_at(d, 4)? != 28 {
        return Err(Error::Invalid(format!("mesh version {} at {base:#x}", u16_at(d, 4)?)));
    }
    let mut w = Cursor::new(d, 0x38);
    let ntex = i16_at(d, 0x0c)?.max(0) as usize;
    w.align(16);
    w.take(4 * ntex)?;
    w.align(16);
    w.c += 1;
    for _ in 0..ntex {
        let rest = d.get(w.c..).ok_or(Error::Eof(base + w.c))?;
        let n = rest.iter().position(|b| *b == 0).ok_or(Error::Eof(base + w.c))?;
        w.c += n + 1;
    }
    let nloc = i16_at(d, 0x0e)?.max(0) as usize;
    let mut locators = Vec::with_capacity(nloc);
    if nloc > 0 {
        w.align(16);
        let at = w.take(96 * nloc)?;
        for i in 0..nloc {
            let o = at + 96 * i;
            let name_bytes = &d[o..o + 64];
            let n = name_bytes.iter().position(|b| *b == 0).unwrap_or(64);
            locators.push(Locator {
                name: String::from_utf8_lossy(&name_bytes[..n]).into_owned(),
                flags: u32_at(d, o + 64)?,
                position: vec3_at(d, o + 68)?,
                rotation: [
                    f32_at(d, o + 80)?,
                    f32_at(d, o + 84)?,
                    f32_at(d, o + 88)?,
                    f32_at(d, o + 92)?,
                ],
            });
        }
    }
    let nbones = i16_at(d, 0x24)?.max(0) as usize;
    if nbones > 0 {
        w.align(16);
        w.take(4 * nbones)?;
    }
    let mesh_type = u32_at(d, 0x2c)?;
    let object_size = match mesh_type {
        0 => 40,
        1 => 56,
        2 => 60,
        t => return Err(Error::Invalid(format!("mesh type {t} at {base:#x}"))),
    };
    w.align(4);
    let mh = w.take(object_size)?;
    let bbox_min = vec3_at(d, mh)?;
    let bbox_max = vec3_at(d, mh + 12)?;
    let k = i16_at(d, mh + 0x1c)?.max(0) as usize;
    if k > 1024 {
        return Err(Error::Invalid(format!("{k} submeshes at {base:#x}")));
    }
    w.align(16);
    w.align(16);
    let s32 = w.take(16 * k)?;
    let has36 = u32_at(d, mh + 0x24)? != 0;
    let mut s36 = 0;
    if has36 {
        w.align(16);
        s36 = w.take(12 * k)?;
    }
    let mut subs = Vec::with_capacity(k);
    let mut descs = Vec::with_capacity(k);
    for j in 0..k {
        let sub = s32 + 16 * j;
        let nb = u16_at(d, sub + 2)? as usize;
        let mut batches = Vec::with_capacity(nb);
        if nb > 0 {
            w.align(16);
            let at = w.take(nb * 8)?;
            for b in 0..nb {
                let o = at + b * 8;
                batches.push(Batch {
                    first_index: u32_at(d, o)?,
                    index_count: u16_at(d, o + 4)?,
                    material: u16_at(d, o + 6)?,
                });
            }
        }
        w.align(16);
        let desc = w.take(88)?;
        if has36 {
            let s12 = s36 + 12 * j;
            let na = u16_at(d, s12 + 2)? as usize;
            if na > 0 {
                w.align(16);
                w.take(na * 8)?;
            }
            w.align(16);
            let h = w.take(16)?;
            if u32_at(d, h)? != 0 {
                w.align(32);
                w.take(u16_at(d, h + 8)? as usize * 2)?;
            }
            if u32_at(d, h + 4)? != 0 {
                w.align(32);
                w.take(u16_at(d, h + 10)? as usize * 2)?;
            }
        }
        subs.push((u16_at(d, sub)?, batches));
        descs.push(desc);
    }
    let mut tints = Vec::new(); // rend150
    let mut all_regions: Vec<Vec<(u32, Vec<(u32, u16, u16)>)>> = vec![Vec::new(); k]; // rend150
    match mesh_type {
        1 => {
            w.align(16);
            let n50 = u16_at(d, mh + 50)? as usize;
            let t = w.take(16 * n50)?;
            w.align(4);
            for i in 0..n50 {
                let n = u16_at(d, t + 16 * i + 10)? as usize;
                let a = w.take(n * 16)?;
                let mut vals = Vec::with_capacity(n); // rend150
                for q in 0..n {
                    let o = a + 16 * q;
                    vals.push([f32_at(d, o)?, f32_at(d, o + 4)?, f32_at(d, o + 8)?, f32_at(d, o + 12)?]);
                }
                tints.push((u32_at(d, t + 16 * i)?, u32_at(d, t + 16 * i + 4)?, vals));
            }
            if u32_at(d, mh + 44)? != 0 {
                let regions = u16_at(d, mh + 48)? as usize;
                w.align(16);
                w.take(4 * k)?;
                for regs in all_regions.iter_mut() {
                    w.align(64);
                    let b = w.take(regions * 12)?;
                    for i in 0..regions {
                        w.align(16);
                        let n = u16_at(d, b + 12 * i + 8)? as usize;
                        let a = w.take(n * 8)?;
                        let mut items = Vec::with_capacity(n); // rend150
                        for q in 0..n {
                            items.push((u32_at(d, a + 8 * q)?, u16_at(d, a + 8 * q + 4)?, u16_at(d, a + 8 * q + 6)?));
                        }
                        regs.push((u32_at(d, b + 12 * i)?, items));
                    }
                }
            }
            if u32_at(d, mh + 40)? != 0 {
                w.align(16);
                let t = w.take(8 * k)?;
                for j in 0..k {
                    w.align(16);
                    w.take(u16_at(d, t + 8 * j)? as usize * 8)?;
                }
            }
        }
        2 => return Err(Error::Invalid(format!("mesh type 2 not supported at {base:#x}"))),
        _ => {}
    }
    w.align(4096);
    let mut submeshes = Vec::with_capacity(k);
    for (((flags, batches), desc), regions) in subs.into_iter().zip(descs).zip(all_regions) {
        let vertex_count = u16_at(d, desc + 0x0c)? as usize;
        let index_count = u16_at(d, desc + 0x0e)? as usize;
        let stride = u16_at(d, desc + 0x10)? as usize;
        let mut index_offset = None;
        let mut vertex_offset = None;
        if u32_at(d, desc + 8)? != 0 {
            w.align(32);
            index_offset = Some(base + w.take(index_count * 2)?);
        }
        if flags & 0x20 == 0 && u32_at(d, desc + 4)? != 0 {
            w.align(32);
            vertex_offset = Some(base + w.take(vertex_count * stride)?);
        }
        submeshes.push(SubMesh {
            flags,
            batches,
            vertex_count,
            index_count,
            stride,
            index_offset,
            vertex_offset,
            regions,
        });
    }
    w.align(4096);
    Ok(PartMesh {
        offset: base,
        size: w.c,
        center: vec3_at(d, 0x14)?,
        radius: f32_at(d, 0x20)?,
        bbox_min,
        bbox_max,
        locators,
        submeshes,
        tints,
    })
}

/// Decoded triangles of one mesh, in ENGINE space (X mirrored: `x = -x_game`,
/// right-handed, Y up, front faces counter-clockwise).
#[derive(Clone, Debug, Default)]
pub struct Geometry {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Second UV set (`+0x18`, strides >= 28; decals/liveries use it), else UV0.
    pub uvs1: Vec<[f32; 2]>,
    /// car131c DCL2131 (#170): third UV pair (`+0x1C`, strides >= 32; GUESSED = Decal_Map_2 slot 0x5c9ff0a8), else [0, 0].
    /// May be shorter than `positions` (builders that never fill it): read with `get(i)`.
    pub uvs2: Vec<[f32; 2]>,
    /// Triangle list.
    pub indices: Vec<u32>,
    /// (first index, index count, car material index)
    pub draws: Vec<(u32, u32, u16)>,
}

impl Geometry {
    pub fn append(&mut self, other: &Geometry) {
        let base = self.positions.len() as u32;
        let first = self.indices.len() as u32;
        self.positions.extend_from_slice(&other.positions);
        self.normals.extend_from_slice(&other.normals);
        self.uvs.extend_from_slice(&other.uvs);
        self.uvs1.extend_from_slice(&other.uvs1);
        if !self.uvs2.is_empty() || !other.uvs2.is_empty() { // car131c: keep uvs2 aligned with positions
            self.uvs2.resize(base as usize, [0.0; 2]);
            self.uvs2.extend_from_slice(&other.uvs2);
            self.uvs2.resize(self.positions.len(), [0.0; 2]);
        }
        self.indices.extend(other.indices.iter().map(|i| i + base));
        self.draws.extend(other.draws.iter().map(|(f, n, m)| (f + first, *n, *m)));
    }

    /// Transform positions/normals by an affine matrix (engine space).
    pub fn transform(&mut self, m: &glam::Affine3A) {
        for p in &mut self.positions {
            *p = m.transform_point3(glam::Vec3::from(*p)).into();
        }
        for n in &mut self.normals {
            *n = m.transform_vector3(glam::Vec3::from(*n)).normalize_or_zero().into();
        }
    }
}

fn unpack_normal(v: u32) -> [f32; 3] {
    let c = |shift: u32| {
        let raw = ((v >> shift) & 0x3ff) as i32;
        let signed = if raw >= 512 { raw - 1024 } else { raw };
        signed as f32 / 511.0
    };
    [c(0), c(10), c(20)]
}

impl PartMesh {
    /// Decode every submesh into one triangle list (engine space, see [`Geometry`]).
    pub fn geometry(&self, file: &[u8]) -> Result<Geometry> {
        self.geometry_outfit(file, None, &[])
    }

    /// rend150 CARVAR150: only the regions `outfit` switches on, each range once with the variant's material
    /// (`mat_ids` = id per car material index). `None` = every batch (the old behaviour).
    pub fn geometry_outfit(&self, file: &[u8], outfit: Option<&Outfit>, mat_ids: &[u32]) -> Result<Geometry> {
        let mut g = Geometry::default();
        let mut filtered = false;
        for sub in &self.submeshes {
            let (Some(io), Some(vo)) = (sub.index_offset, sub.vertex_offset) else {
                continue;
            };
            if sub.stride < 24 {
                continue;
            }
            let base = g.positions.len() as u32;
            for v in 0..sub.vertex_count {
                let o = vo + v * sub.stride;
                let p = vec3_at(file, o)?;
                let n = unpack_normal(u32_at(file, o + 12)?);
                g.positions.push([-p[0], p[1], p[2]]);
                g.normals.push([-n[0], n[1], n[2]]);
                let uv0 = [i16_at(file, o + 20)? as f32 / 1024.0, i16_at(file, o + 22)? as f32 / 1024.0];
                g.uvs.push(uv0);
                g.uvs1.push(if sub.stride >= 28 {
                    [i16_at(file, o + 24)? as f32 / 1024.0, i16_at(file, o + 26)? as f32 / 1024.0]
                } else {
                    uv0
                });
                g.uvs2.push(if sub.stride >= 32 { // car131c DCL2131
                    [i16_at(file, o + 28)? as f32 / 1024.0, i16_at(file, o + 30)? as f32 / 1024.0]
                } else {
                    [0.0; 2]
                });
            }
            let strip: Vec<u32> = (0..sub.index_count)
                .map(|i| u16_at(file, io + 2 * i).map(u32::from))
                .collect::<Result<_>>()?;
            let batches: Vec<Batch> = match outfit { // rend150
                Some(o) if !sub.regions.is_empty() => {
                    filtered = true;
                    outfit_batches(sub, o, mat_ids)
                }
                _ => sub.batches.clone(),
            };
            for b in &batches {
                let first = g.indices.len() as u32;
                let start = b.first_index as usize;
                let end = (start + b.index_count as usize).min(strip.len());
                for i in start..end.saturating_sub(2) {
                    let (a, bb, c) = (strip[i], strip[i + 1], strip[i + 2]);
                    if a == bb || bb == c || a == c {
                        continue;
                    }
                    if [a, bb, c].iter().any(|&x| x as usize >= sub.vertex_count) {
                        return Err(Error::Invalid(format!("index out of range in mesh {:#x}", self.offset)));
                    }
                    // Strip parity flips winding; the X mirror flips it once more.
                    if (i - start) % 2 == 0 {
                        g.indices.extend_from_slice(&[base + a, base + c, base + bb]);
                    } else {
                        g.indices.extend_from_slice(&[base + a, base + bb, base + c]);
                    }
                }
                g.draws.push((first, g.indices.len() as u32 - first, b.material));
            }
        }
        if filtered {
            g.drop_unused_vertices();
        }
        Ok(g)
    }
}

/// rend150: the strip ranges `o` shows, each once, with the material the variant names (else one no variant names, else the first).
fn outfit_batches(sub: &SubMesh, o: &Outfit, mat_ids: &[u32]) -> Vec<Batch> {
    let mut out: Vec<(u32, u16, Vec<u16>)> = Vec::new();
    for (vid, items) in &sub.regions {
        if !o.active(*vid) {
            continue;
        }
        for &(first, count, mat) in items {
            match out.iter_mut().find(|e| e.0 == first && e.1 == count) {
                Some(e) => e.2.push(mat),
                None => out.push((first, count, vec![mat])),
            }
        }
    }
    let id = |m: u16| mat_ids.get(m as usize).copied().unwrap_or(0);
    out.into_iter()
        .map(|(first_index, index_count, mats)| {
            let material = mats
                .iter()
                .copied()
                .find(|&m| o.materials.contains(&id(m)))
                .or_else(|| mats.iter().copied().find(|&m| !o.materials_mentioned.contains(&id(m))))
                .unwrap_or(mats[0]);
            Batch { first_index, index_count, material }
        })
        .collect()
}

impl Geometry {
    /// rend150: compact the vertex arrays to the ones the indices use (hidden variant parts must not count in the bounds).
    fn drop_unused_vertices(&mut self) {
        let mut map = vec![u32::MAX; self.positions.len()];
        let old = std::mem::take(self);
        for &i in &old.indices {
            let m = &mut map[i as usize];
            if *m == u32::MAX {
                *m = self.positions.len() as u32;
                let v = i as usize;
                self.positions.push(old.positions[v]);
                self.normals.push(old.normals[v]);
                self.uvs.push(old.uvs[v]);
                self.uvs1.push(old.uvs1[v]);
                self.uvs2.push(old.uvs2.get(v).copied().unwrap_or([0.0; 2]));
            }
            self.indices.push(*m);
        }
        self.draws = old.draws;
    }
}
