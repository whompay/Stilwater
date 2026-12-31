// SPDX-License-Identifier: Apache-2.0
//! Raw section walk of a `.bbchunk_xbox2` (version 85), front of the file up to the
//! end of the static records, plus the tail walk to EOF used for validation.
//!
//! This mirrors the game loader's cursor rules exactly (alignments are absolute
//! file offsets). Everything here is VERIFIED by walking every stock chunk: the
//! front walk lands exactly on the static records and the tail walk ends exactly
//! at EOF (see `tail.rs`). Field meanings are documented in `docs/sr-chunk.md`.

use sr_formats::bytes::{ParseError, Reader, Result};

pub const MAGIC: u32 = 0xBBCA_CA12;
pub const VERSION: u32 = 85;
/// Size of the fixed file header; the section stream starts here.
pub const HEADER_SIZE: usize = 968;

/// One 88-byte vertex/index buffer descriptor and where its data lives.
#[derive(Clone, Debug)]
pub struct VbLayout {
    pub desc: usize,
    pub vertex_count: usize,
    pub index_count: usize,
    pub stride: usize,
    /// desc +18: number of 4-byte UV pairs (stride = 20 + 4 * uv_sets, or 12 when
    /// the vertex is a bare position, desc +18 = 0).
    pub uv_sets: u16,
    /// desc +20 (2 for normal vertices, 5 for position-only buffers).
    pub format: u16,
    pub index_offset: Option<usize>,
    pub vertex_offset: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct MaterialLayout {
    pub at: usize,
    /// (slot hash, string table index) per texture reference.
    pub textures: Vec<(u32, u32)>,
    /// world2: (offset, count) of the two 24-byte shader-constant blocks.
    pub consts: [(usize, usize); 2],
}

#[derive(Clone, Debug)]
pub struct SubmeshLayout {
    pub vb: u32,
    /// (first index, index count, material index) per draw batch.
    pub batches: Vec<(u32, u16, u16)>,
}

#[derive(Clone, Debug)]
pub struct MeshLayout {
    pub header: usize,
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
    pub submeshes: Vec<SubmeshLayout>,
}

#[derive(Clone, Debug)]
pub struct StaticRecordLayout {
    pub at: usize,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub header_name: String,
    pub strings: Vec<String>,
    pub mesh_entry_count: usize,
    pub instance_count: usize,
    pub vb_count: usize,
    pub table100_count: usize,
    pub mesh_entries_at: usize,
    pub instances_at: usize,
    pub table100_at: usize,
    pub geometry_at: usize,
    /// (offset, size) of the collision blob (Havok MOPP blocks, one per mesh entry
    /// plus a final chunk-wide block).
    pub collision: (usize, usize),
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub vbs: Vec<VbLayout>,
    pub materials: Vec<MaterialLayout>,
    pub meshes: Vec<MeshLayout>,
    pub geometry_end: usize,
    pub static_records: Vec<StaticRecordLayout>,
    pub static_end: usize,
}

fn invalid(msg: impl Into<String>) -> ParseError {
    ParseError::Invalid(msg.into())
}

/// Guard against absurd counts from corrupt data before allocating.
fn check_count(n: usize, elem: usize, r: &Reader) -> Result<usize> {
    if n.saturating_mul(elem.max(1)) > r.len() {
        return Err(invalid(format!("count {n} x {elem} B exceeds file size at {:#x}", r.pos)));
    }
    Ok(n)
}

pub fn walk(data: &[u8]) -> Result<Layout> {
    let mut r = Reader::new(data);
    r.expect_magic(MAGIC)?;
    let version = r.u32()?;
    if version != VERSION {
        return Err(ParseError::Version(version));
    }
    let header_name = sr_formats::bytes::cstr_at(data, 0x10)?;
    let hdr = |o: usize| r.peek_u32(o);
    let static_count = hdr(868)? as usize;

    // 1. string table: u32 n, n pointer slots, n NUL strings.
    r.pos = HEADER_SIZE;
    r.align(64);
    let n = check_count(r.u32()? as usize, 5, &r)?;
    r.skip(4 * n)?;
    let mut strings = Vec::with_capacity(n);
    for _ in 0..n {
        strings.push(r.cstr()?);
    }
    // 2. counts.
    r.align(64);
    let mesh_entry_count = r.u32()? as usize;
    let instance_count = r.u32()? as usize;
    let vb_count = r.u32()? as usize;
    let table100_count = r.u32()? as usize;
    r.align(64);
    let mesh_entries_at = r.pos;
    r.skip(16 * check_count(mesh_entry_count, 16, &r)?)?;
    r.align(64);
    let instances_at = r.pos;
    r.skip(112 * check_count(instance_count, 112, &r)?)?;
    r.align(64);
    let table100_at = r.pos;
    r.skip(100 * check_count(table100_count, 100, &r)?)?;
    r.align(64);
    let sz = r.u32()? as usize;
    r.skip(sz)?;
    r.align(64);
    let geometry_at = r.pos;

    // 3. geometry (sub_82117468).
    let coll_size = r.u32()? as usize;
    let collision = (r.pos, coll_size);
    r.skip(coll_size)?;
    let bounds_min = r.vec3()?;
    let bounds_max = r.vec3()?;
    r.align(4);
    check_count(vb_count, 96, &r)?;
    r.skip(4 * vb_count)?;
    let mut aux = Vec::with_capacity(vb_count);
    for _ in 0..vb_count {
        aux.push(r.u32()?);
    }
    r.align(64);
    let mut descs = Vec::with_capacity(vb_count);
    for &a in &aux {
        r.align(16);
        descs.push(r.pos);
        r.skip(88)?;
        if a != 0 {
            r.align(16);
            let h = r.pos;
            r.skip(16)?;
            if r.peek_u32(h)? != 0 {
                r.align(32);
                r.skip(r.peek_u16(h + 8)? as usize * 2)?;
            }
            if r.peek_u32(h + 4)? != 0 {
                r.align(32);
                r.skip(r.peek_u16(h + 10)? as usize * 2)?;
            }
        }
    }
    r.align(4096);
    let mut vbs = Vec::with_capacity(vb_count);
    for &d in &descs {
        let vertex_count = r.peek_u16(d + 12)? as usize;
        let index_count = r.peek_u16(d + 14)? as usize;
        let stride = r.peek_u16(d + 16)? as usize;
        let mut index_offset = None;
        let mut vertex_offset = None;
        if r.peek_u32(d + 8)? != 0 {
            r.align(32);
            index_offset = Some(r.pos);
            r.skip(index_count * 2)?;
        }
        if r.peek_u32(d + 4)? != 0 {
            r.align(32);
            vertex_offset = Some(r.pos);
            r.skip(vertex_count * stride)?;
        }
        vbs.push(VbLayout {
            desc: d,
            vertex_count,
            index_count,
            stride,
            uv_sets: r.peek_u16(d + 18)?,
            format: r.peek_u16(d + 20)?,
            index_offset,
            vertex_offset,
        });
    }
    r.align(4096);

    // Materials (8223D768).
    r.align(16);
    let mh = r.pos;
    r.skip(12)?;
    let nm = r.peek_u16(mh)? as usize;
    let n2 = r.peek_u16(mh + 2)? as usize;
    let mut materials = Vec::with_capacity(nm);
    if nm > 0 {
        r.align(16);
        let mbase = r.pos;
        r.skip(check_count(nm, 56, &r)? * 56)?;
        r.align(16);
        for i in 0..nm {
            let m = mbase + 56 * i;
            r.align(4);
            let ntex = r.peek_u16(m + 10)? as usize;
            let mut textures = Vec::with_capacity(ntex);
            for _ in 0..ntex {
                let slot = r.u32()?;
                let idx = r.u32()?;
                r.skip(4)?;
                textures.push((slot, idx));
            }
            r.align(4);
            r.skip(r.peek_i16(m + 20)?.max(0) as usize * 8)?;
            let mut consts = [(0usize, 0usize); 2];
            for (ci, off) in [28usize, 40].into_iter().enumerate() {
                r.align(16);
                consts[ci] = (r.pos, r.peek_u16(m + off)? as usize);
                r.skip(r.peek_u16(m + off)? as usize * 24)?;
                r.align(16);
                r.skip(r.peek_u16(m + off + 2)? as usize * 2)?;
            }
            r.align(4);
            r.skip(r.peek_u16(m + 8)? as usize * 6)?;
            materials.push(MaterialLayout { at: m, textures, consts });
        }
    }
    if n2 > 0 {
        r.align(4);
        let ebase = r.pos;
        r.skip(check_count(n2, 16, &r)? * 16)?;
        for i in 0..n2 {
            r.align(4);
            r.skip(r.peek_u16(ebase + 16 * i + 8)? as usize * 4)?;
        }
    }

    // Mesh entries.
    let mut meshes = Vec::with_capacity(mesh_entry_count);
    for i in 0..mesh_entry_count {
        let e = mesh_entries_at + 16 * i;
        if r.peek_u32(e + 4)? != 0 {
            let m = r.pos;
            let skip = 48
                + r.peek_u32(m + 36)? as usize * 12
                + r.peek_u32(m + 28)? as usize * 4
                + r.peek_u32(m + 44)? as usize * 2;
            r.skip(skip)?;
        }
        r.align(4);
        let h = r.pos;
        r.skip(40)?;
        r.align(16);
        r.align(16);
        let k = r.peek_i16(h + 28)?.max(0) as usize;
        let s32 = r.pos;
        r.skip(16 * check_count(k, 16, &r)?)?;
        let has36 = r.peek_u32(h + 36)? != 0;
        let mut s36 = 0;
        if has36 {
            r.align(16);
            s36 = r.pos;
            r.skip(12 * k)?;
        }
        let mut submeshes = Vec::with_capacity(k);
        for j in 0..k {
            let sub = s32 + 16 * j;
            let nb = r.peek_u16(sub + 2)? as usize;
            let mut batches = Vec::with_capacity(nb);
            if nb > 0 {
                r.align(16);
                for _ in 0..nb {
                    let first = r.u32()?;
                    let count = r.u16()?;
                    let mat = r.u16()?;
                    batches.push((first, count, mat));
                }
            }
            if has36 {
                let n12 = r.peek_u16(s36 + 12 * j + 2)? as usize;
                if n12 > 0 {
                    r.align(16);
                    r.skip(n12 * 8)?;
                }
            }
            submeshes.push(SubmeshLayout { vb: r.peek_u32(sub + 8)?, batches });
        }
        let f = |o| r.peek_f32(h + o);
        meshes.push(MeshLayout {
            header: h,
            bbox_min: [f(0)?, f(4)?, f(8)?],
            bbox_max: [f(12)?, f(16)?, f(20)?],
            submeshes,
        });
    }
    let geometry_end = r.pos;

    // 4. static records: align64 x2, n x 80 B, then n inline NUL names.
    r.align(64);
    let recs = r.pos;
    r.skip(80 * check_count(static_count, 80, &r)?)?;
    let mut static_records = Vec::with_capacity(static_count);
    for i in 0..static_count {
        static_records.push(StaticRecordLayout { at: recs + 80 * i, name: r.cstr()? });
    }
    Ok(Layout {
        header_name,
        strings,
        mesh_entry_count,
        instance_count,
        vb_count,
        table100_count,
        mesh_entries_at,
        instances_at,
        table100_at,
        geometry_at,
        collision,
        bounds_min,
        bounds_max,
        vbs,
        materials,
        meshes,
        geometry_end,
        static_records,
        static_end: r.pos,
    })
}
