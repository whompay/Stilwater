// SPDX-License-Identifier: Apache-2.0
//! Chunk navigation meshes (`FPBB` blobs).
//!
//! Every outdoor `.bbchunk_xbox2` carries two triangle navigation meshes in the
//! tail sections `sr_chunk::tail` calls `blobs76_84` and `blobs92_100`. Each
//! section is two `(u32 size, blob)` pairs: an `FPBB` mesh followed by a Havok
//! `PPOM` (MOPP) tree over its triangles. The mesh layout (big endian, offsets
//! relative to the blob start = the `FPBB` magic):
//!
//! | off | type | meaning |
//! |---:|---|---|
//! | 0 | `FPBB` | magic |
//! | 4 | u32 | `0x0001000C` on every file (version) |
//! | 8 + 8k | u16 count, u16 pad, u32 offset | seven arrays `k = 0..7` |
//! | 64 | 6 x f32 | AABB min/max, GAME space |
//! | arr0 | count x vec3 f32 | vertices, GAME space |
//! | arr1 | count x 44 B | triangles |
//! | arr2..arr6 | | see below |
//!
//! Triangle (44 B): `+0` three u32 byte offsets of its vertices (into arr0),
//! `+12` three u32 byte offsets of the neighbouring triangles (into arr1,
//! `0xFFFFFFFF` = open edge). Neighbour `j` lies across the edge
//! `(v[j], v[(j+1)%3])`. `+24` u32 byte offset into arr2 or `0xFFFFFFFF`,
//! `+28` u32 flags (pedestrian mesh only; vehicle meshes are all zero),
//! `+32..44` zero (runtime fields).
//!
//! arr5: 4-byte records `(u16 triangle, u8 edge, u8 0xFF)`.
//!
//! VERIFIED on the cloud data (tests in this module + `tests/navmesh_real.rs`):
//! the header/array layout and sizes (arrays end exactly at the blob end),
//! vertices/triangles/neighbour offsets (every neighbour shares the edge's
//! two vertex positions), arr5 entries always name an open edge, both meshes
//! lie on the chunk's collision surface (distance test over all chunks).
//! The *second* mesh (`blobs92_100`) is the VEHICLE mesh: it exists only in
//! outdoor chunks, parking garages and warehouses (no shop/apartment interior
//! has one), covers only the road surface (renders show street corridors),
//! and its triangles carry no flags. The first mesh (`blobs76_84`) is the
//! PEDESTRIAN mesh (every interior has one, it covers sidewalks, lots and
//! interiors, and has per-triangle flags + arr2..arr4 link data).
//! GUESSED: arr5 = edges that stitch to neighbouring chunks (a subset of the
//! open edges; `navmesh_stitch.xtbl` names chunk pairs), arr2..arr4/arr6 = links
//! (doors/ladders?) and flag bits (crosswalk?) of the pedestrian mesh.
//!
//! There is no lane / direction data in the vehicle mesh; [`crate::roads`]
//! derives lanes from its shape.

use crate::error::Error;
use glam::Vec3;

pub const FPBB_MAGIC: &[u8; 4] = b"FPBB";
const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavMeshKind {
    Pedestrian,
    Vehicle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavTriangle {
    pub vertices: [u32; 3],
    /// Triangle across edge `(v[j], v[j+1])`, if any.
    pub neighbors: [Option<u32>; 3],
    /// Byte offset into array 2 (pedestrian mesh link data), if any.
    pub link: Option<u32>,
    pub flags: u32,
}

#[derive(Clone, Debug)]
pub struct NavMesh {
    pub kind: NavMeshKind,
    /// Engine space (`x = -x_game`).
    pub points: Vec<Vec3>,
    pub triangles: Vec<NavTriangle>,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
    /// arr5: `(triangle, edge)` open edges (guess: chunk stitch edges).
    pub stitch_edges: Vec<(u32, u8)>,
    /// Counts of arrays 2, 3, 4, 6 (kept for diagnostics).
    pub extra_counts: [usize; 4],
}

fn be32(d: &[u8], at: usize) -> Result<u32, Error> {
    d.get(at..at + 4)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| Error::InvalidNav(format!("FPBB read at {at:#x} past end ({} B)", d.len())))
}
fn bef(d: &[u8], at: usize) -> Result<f32, Error> {
    let v = f32::from_bits(be32(d, at)?);
    if v.is_finite() { Ok(v) } else { Err(Error::InvalidNav(format!("FPBB non-finite float at {at:#x}"))) }
}

impl NavMesh {
    /// Parse one `FPBB` blob (starting at the magic).
    pub fn parse(blob: &[u8], kind: NavMeshKind) -> Result<Self, Error> {
        if blob.len() < 88 || &blob[0..4] != FPBB_MAGIC {
            return Err(Error::InvalidNav("expected FPBB magic".into()));
        }
        let mut arrs = [(0usize, 0usize); 7];
        for (k, a) in arrs.iter_mut().enumerate() {
            let n = (be32(blob, 8 + 8 * k)? >> 16) as usize;
            let off = be32(blob, 12 + 8 * k)? as usize;
            *a = (n, off);
        }
        let strides = [12usize, 44, 4, 12, 4, 4, 4];
        for (k, &(n, off)) in arrs.iter().enumerate() {
            let end = off.checked_add(n.checked_mul(strides[k]).ok_or(Error::Overflow { what: "FPBB array" })?);
            if n > 0 && end.is_none_or(|e| e > blob.len() || off < 88) {
                return Err(Error::InvalidNav(format!("FPBB array {k} ({n} x {} at {off:#x}) outside blob", strides[k])));
            }
        }
        let g = |o: usize| -> Result<Vec3, Error> { Ok(Vec3::new(-bef(blob, o)?, bef(blob, o + 4)?, bef(blob, o + 8)?)) };
        let (a, b) = (g(64)?, g(76)?);
        let (np, po) = arrs[0];
        let (nt, to) = arrs[1];
        let mut points = Vec::with_capacity(np);
        for i in 0..np {
            points.push(g(po + 12 * i)?);
        }
        let vref = |w: u32| -> Result<u32, Error> {
            let w = w as usize;
            if w < po || (w - po) % 12 != 0 || (w - po) / 12 >= np {
                return Err(Error::InvalidNav(format!("FPBB vertex ref {w:#x} invalid")));
            }
            Ok(((w - po) / 12) as u32)
        };
        let tref = |w: u32| -> Result<Option<u32>, Error> {
            if w == NONE {
                return Ok(None);
            }
            let w = w as usize;
            if w < to || (w - to) % 44 != 0 || (w - to) / 44 >= nt {
                return Err(Error::InvalidNav(format!("FPBB triangle ref {w:#x} invalid")));
            }
            Ok(Some(((w - to) / 44) as u32))
        };
        let mut triangles = Vec::with_capacity(nt);
        for i in 0..nt {
            let o = to + 44 * i;
            let vertices = [vref(be32(blob, o)?)?, vref(be32(blob, o + 4)?)?, vref(be32(blob, o + 8)?)?];
            let neighbors = [tref(be32(blob, o + 12)?)?, tref(be32(blob, o + 16)?)?, tref(be32(blob, o + 20)?)?];
            let l = be32(blob, o + 24)?;
            triangles.push(NavTriangle { vertices, neighbors, link: (l != NONE).then_some(l), flags: be32(blob, o + 28)? });
        }
        let (ns, so) = arrs[5];
        let mut stitch_edges = Vec::with_capacity(ns);
        for i in 0..ns {
            let w = be32(blob, so + 4 * i)?;
            stitch_edges.push((w >> 16, ((w >> 8) & 0xFF) as u8));
        }
        Ok(Self {
            kind,
            points,
            triangles,
            bounds_min: a.min(b),
            bounds_max: a.max(b),
            stitch_edges,
            extra_counts: [arrs[2].0, arrs[3].0, arrs[4].0, arrs[6].0],
        })
    }

    pub fn triangle(&self, i: usize) -> Option<[Vec3; 3]> {
        let t = self.triangles.get(i)?;
        Some([
            *self.points.get(t.vertices[0] as usize)?,
            *self.points.get(t.vertices[1] as usize)?,
            *self.points.get(t.vertices[2] as usize)?,
        ])
    }

    pub fn centroid(&self, i: usize) -> Option<Vec3> {
        self.triangle(i).map(|[a, b, c]| (a + b + c) / 3.0)
    }

    /// Plan-view (XZ) area of all triangles in m².
    pub fn area(&self) -> f32 {
        (0..self.triangles.len())
            .filter_map(|i| self.triangle(i))
            .map(|[a, b, c]| 0.5 * ((b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z)).abs())
            .sum()
    }
}

/// Both navigation meshes of one chunk.
#[derive(Clone, Debug, Default)]
pub struct ChunkNavMeshes {
    pub pedestrian: Option<NavMesh>,
    pub vehicle: Option<NavMesh>,
}

/// First `(u32 size, blob)` of a `blobs76_84` / `blobs92_100` section.
fn first_blob(data: &[u8], start: usize, end: usize) -> Option<&[u8]> {
    let size = be32(data, start).ok()? as usize;
    let b = start + 4;
    if size == 0 || b + size > end.min(data.len()) {
        return None;
    }
    Some(&data[b..b + size])
}

/// Read both navigation meshes of a chunk file. Chunks without a mesh
/// (highway pieces, `_al` variants, empty interiors) give `None`s.
pub fn chunk_navmeshes(data: &[u8]) -> Result<ChunkNavMeshes, Error> {
    let layout = sr_chunk::layout::walk(data).map_err(|e| Error::Chunk(e.to_string()))?;
    let (sections, _) = sr_chunk::tail::walk(data, &layout).map_err(|e| Error::Chunk(e.to_string()))?;
    let mut out = ChunkNavMeshes::default();
    for s in &sections {
        let kind = match s.name {
            "blobs76_84" => NavMeshKind::Pedestrian,
            "blobs92_100" => NavMeshKind::Vehicle,
            _ => continue,
        };
        let Some(blob) = first_blob(data, s.start, s.end) else { continue };
        if blob.len() < 4 || &blob[0..4] != FPBB_MAGIC {
            continue;
        }
        let mesh = NavMesh::parse(blob, kind)?;
        match kind {
            NavMeshKind::Pedestrian => out.pedestrian = Some(mesh),
            NavMeshKind::Vehicle => out.vehicle = Some(mesh),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny() -> Vec<u8> {
        // 3 points, 1 triangle.
        let mut b = vec![0u8; 88];
        b[0..4].copy_from_slice(FPBB_MAGIC);
        b[4..8].copy_from_slice(&0x0001_000Cu32.to_be_bytes());
        let po = 88u32;
        let to = po + 36;
        let end = to + 44;
        let arr = [(3u32, po), (1, to), (0, end), (0, end), (0, end), (0, end), (0, end)];
        for (k, (n, o)) in arr.iter().enumerate() {
            b[8 + 8 * k..12 + 8 * k].copy_from_slice(&(n << 16).to_be_bytes());
            b[12 + 8 * k..16 + 8 * k].copy_from_slice(&o.to_be_bytes());
        }
        for (i, f) in [0.0f32, 0.0, 0.0, 1.0, 0.0, 1.0].iter().enumerate() {
            b[64 + 4 * i..68 + 4 * i].copy_from_slice(&f.to_be_bytes());
        }
        let mut tail = Vec::new();
        for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]] {
            for f in p {
                tail.extend_from_slice(&f.to_be_bytes());
            }
        }
        for w in [po, po + 12, po + 24, NONE, NONE, NONE, NONE, 0, 0, 0, 0] {
            tail.extend_from_slice(&w.to_be_bytes());
        }
        b.extend(tail);
        b
    }

    #[test]
    fn parses_minimal_fpbb_and_mirrors_x() {
        let m = NavMesh::parse(&tiny(), NavMeshKind::Vehicle).expect("parse");
        assert_eq!(m.points.len(), 3);
        assert_eq!(m.points[1], Vec3::new(-1.0, 0.0, 0.0));
        assert_eq!(m.triangles[0].vertices, [0, 1, 2]);
        assert_eq!(m.triangles[0].neighbors, [None; 3]);
        assert!((m.area() - 0.5).abs() < 1e-6);
    }

    #[test]
    fn rejects_bad_refs_without_panicking() {
        let mut b = tiny();
        let n = b.len();
        b[n - 44..n - 40].copy_from_slice(&7u32.to_be_bytes());
        assert!(NavMesh::parse(&b, NavMeshKind::Vehicle).is_err());
        assert!(NavMesh::parse(&b[..50], NavMeshKind::Vehicle).is_err());
        assert!(NavMesh::parse(&[0; 200], NavMeshKind::Vehicle).is_err());
    }
}
