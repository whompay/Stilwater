// SPDX-License-Identifier: Apache-2.0
//! `.car_xbox2` container (vehicle definition). Big-endian. Layout facts below
//! were checked on all 84 car files of `cmesh_stream.vpp_xbox2` (+ the 4 copies
//! in `initial_population_files.vpp_xbox2`); "VERIFIED" = holds for every file,
//! "GUESSED" = meaning inferred from names/geometry, not from game code.
//!
//! ```text
//! 0x00 u32 20                     (all files; version?)
//! 0x04 u32 offset: door list {u32 n, n * u32 part index} (VERIFIED for 2-door
//!          sports05: parts 23, 22 = the two doors), followed by 28-byte hinges
//! 0x08 u32 n, 0x0C u32 offset    n = main-mesh locator count (VERIFIED on samples);
//!          per-locator data (looks like matrices), kept raw
//! 0x10 u32 offset of "HKCM" Havok collision data (VERIFIED magic)
//! 0x14 u32 n, 0x18 u32 offset    n absolute u32 offsets (0xFFFFFFFF = none) of
//!          "PPOM" (byte-swapped MOPP) shapes inside HKCM
//! 0x1C u32 n, 0x20 u32 offset    unknown (offset 0xFFFFFFFF when n = 0)
//! 0x24 u32 n, 0x28 u32 offset    unknown (offset 0xFFFFFFFF when n = 0)
//! 0x2C u32 texture count, 0x30 u32 texture name pointer table
//! 0x34 u32 material block offset (see [`crate::material`])
//! 0x38 u32 0
//! 0x3C u32 main (body) mesh offset
//! 0x40..0x78 zero
//! 0x78 8 x u32 vehicle header, kept raw (1, n?, offset, -1, n100a, offset of
//!          n100a * 100-byte records, n100b, offset of n100b * 100-byte records)
//! 0x98 part records, 536 (0x218) bytes each. COUNT = u32 at 0x98 (which is
//!      also part 0's +0x00 group slot) = number of embedded
//!      meshes minus one = (body mesh offset - 0x98) / 536 rounded down (VERIFIED,
//!      all three agree on every file; every part references exactly one distinct
//!      embedded mesh and every mesh but the body is referenced once).
//! then (align 64) the body mesh, then the part meshes (each 4 KiB-sized,
//!      addresses keep the body's 4 KiB phase), then texture table, names,
//!      material block, door list/hinges, ..., HKCM.
//! ```
//! Part record (offsets inside the 536-byte record):
//! ```text
//! +0x00 u32  group (opaque: 0, 2, 4, 5; 4/5 = right/left side parts? GUESSED,
//!            maybe damage zones). Part 0's slot holds the part count instead.
//! +0x04 u32  kind (GUESSED from geometry): 1 rigid part (lights, bumpers,
//!            mirrors...), 2 steered wheel, 3 non-steered wheel, 4 hinged
//!            (doors, hood, trunk; has a hinge), 5 interior/static, 6 wheel hub
//!            (child of a wheel), 8 door window
//! +0x08 u32  flags (opaque: 0x1, 0x21, 0x25 = hinged, 0x61 = glass, 0x87, 0x20, 0)
//! +0x0C i32  parent part index, -1 = attached to the body (VERIFIED: brake
//!            hubs point at their wheel, door windows at their door)
//! +0x10 u32  n, +0x14 u32 offset: n u32 collision shape indices (into the
//!            0x14/0x18 PPOM table)
//! +0x18 f32[9] rotation, row-major, rows = local axes in parent space
//! +0x3C f32[3] translation in parent space
//! +0x48 u32  absolute offset of the part's mesh (VERIFIED)
//! +0x4C u32  hinge offset or 0xFFFFFFFF: {f32[3] axis, f32[3] pivot, f32 max
//!            angle (rad)} (GUESSED from values: doors rotate about +-Y by 75
//!            degrees, hood about X by 75, trunk about -X by 100)
//! +0x5C f32  1.0
//! +0x1FC i32 glass index (0..n for glass parts, else -1)
//! rest       runtime fields / unknown, kept in `raw`
//! ```

use crate::mesh::{self, PartMesh};
use crate::read::{f32_at, i32_at, u32_at, vec3_at};
use crate::{Error, Result};

pub const PART_RECORD_SIZE: usize = 0x218;
pub const PARTS_START: usize = 0x98;
const HKCM: u32 = u32::from_be_bytes(*b"HKCM");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartKind {
    Rigid,
    SteeredWheel,
    Wheel,
    Hinged,
    Interior,
    WheelHub,
    Window,
    Other(u32),
}

impl PartKind {
    fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Rigid,
            2 => Self::SteeredWheel,
            3 => Self::Wheel,
            4 => Self::Hinged,
            5 => Self::Interior,
            6 => Self::WheelHub,
            8 => Self::Window,
            other => Self::Other(other),
        }
    }
    pub fn is_wheel(self) -> bool {
        matches!(self, Self::SteeredWheel | Self::Wheel)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Hinge {
    pub axis: [f32; 3],
    pub pivot: [f32; 3],
    pub max_angle: f32,
}

#[derive(Clone, Debug)]
pub struct Part {
    pub index: usize,
    pub parent: Option<usize>,
    pub kind: PartKind,
    pub kind_raw: u32,
    pub flags: u32,
    /// Record +0x00 (0 for part 0, whose slot holds the part count).
    pub group: u32,
    /// Indices into [`CarFile::collision_shapes`].
    pub shape_list: Vec<u32>,
    /// Row-major 3x3 (game space).
    pub rotation: [[f32; 3]; 3],
    /// Game space, relative to the parent.
    pub translation: [f32; 3],
    pub hinge: Option<Hinge>,
    pub glass_index: i32,
    pub mesh: PartMesh,
    /// The full 536-byte record.
    pub raw: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct CarFile {
    /// The 0x98-byte header (0x00..0x98) verbatim.
    pub header: Vec<u8>,
    pub texture_names: Vec<String>,
    pub materials: Vec<crate::material::Material>,
    pub body: PartMesh,
    pub parts: Vec<Part>,
    /// Part indices of the doors (header +0x04 list).
    pub doors: Vec<usize>,
    /// Absolute offset of the HKCM block, if valid.
    pub hkcm_offset: Option<usize>,
    /// Absolute offsets of PPOM shapes (None = empty slot).
    pub collision_shapes: Vec<Option<usize>>,
}

fn opt_offset(v: u32) -> Option<usize> {
    (v != 0xffff_ffff).then_some(v as usize)
}

pub fn parse(file: &[u8]) -> Result<CarFile> {
    if file.len() < PARTS_START || u32_at(file, 0)? != 20 {
        return Err(Error::Invalid("not a car file (header +0 != 20)".into()));
    }
    let body_offset = u32_at(file, 0x3c)? as usize;
    if body_offset < PARTS_START || body_offset >= file.len() {
        return Err(Error::Invalid(format!("body mesh offset {body_offset:#x}")));
    }
    let body = mesh::walk(file, body_offset)?;
    let count = (body_offset - PARTS_START) / PART_RECORD_SIZE;
    if u32_at(file, PARTS_START)? as usize != count {
        return Err(Error::Invalid(format!(
            "part count {} != {count} records",
            u32_at(file, PARTS_START)?
        )));
    }
    let mut parts = Vec::with_capacity(count);
    for index in 0..count {
        let r = PARTS_START + index * PART_RECORD_SIZE;
        let parent = i32_at(file, r + 0x0c)?;
        let kind_raw = u32_at(file, r + 4)?;
        let nshapes = u32_at(file, r + 0x10)? as usize;
        let mut shape_list = Vec::new();
        if nshapes > 0 && nshapes < 256 {
            let at = u32_at(file, r + 0x14)? as usize;
            for k in 0..nshapes {
                shape_list.push(u32_at(file, at + 4 * k)?);
            }
        }
        let mut rotation = [[0.0; 3]; 3];
        for (row, out) in rotation.iter_mut().enumerate() {
            *out = vec3_at(file, r + 0x18 + 12 * row)?;
        }
        let hinge = match opt_offset(u32_at(file, r + 0x4c)?) {
            Some(h) => Some(Hinge {
                axis: vec3_at(file, h)?,
                pivot: vec3_at(file, h + 12)?,
                max_angle: f32_at(file, h + 24)?,
            }),
            None => None,
        };
        let mesh_offset = u32_at(file, r + 0x48)? as usize;
        let mesh = mesh::walk(file, mesh_offset)?;
        if parent >= count as i32 || parent == index as i32 {
            return Err(Error::Invalid(format!("part {index} parent {parent} out of range")));
        }
        parts.push(Part {
            index,
            parent: (parent >= 0).then_some(parent as usize),
            kind: PartKind::from_u32(kind_raw),
            kind_raw,
            flags: u32_at(file, r + 8)?,
            group: if index == 0 { 0 } else { u32_at(file, r)? },
            shape_list,
            rotation,
            translation: vec3_at(file, r + 0x3c)?,
            hinge,
            glass_index: i32_at(file, r + 0x1fc)?,
            mesh,
            raw: file[r..r + PART_RECORD_SIZE].to_vec(),
        });
    }
    // Parent chains must terminate (no cycles).
    for p in &parts {
        let mut cur = p.parent;
        let mut steps = 0;
        while let Some(c) = cur {
            steps += 1;
            if steps > parts.len() {
                return Err(Error::Invalid("cyclic part hierarchy".into()));
            }
            cur = parts[c].parent;
        }
    }
    let texture_names = crate::material::texture_names(file)?;
    let (materials, _) = crate::material::materials(file, u32_at(file, 0x34)? as usize)?;
    let mut doors = Vec::new();
    if let Some(at) = opt_offset(u32_at(file, 0x04)?) {
        let n = u32_at(file, at)? as usize;
        if n <= 16 {
            for k in 0..n {
                let i = u32_at(file, at + 4 + 4 * k)? as usize;
                if i < parts.len() {
                    doors.push(i);
                }
            }
        }
    }
    let hkcm_offset = opt_offset(u32_at(file, 0x10)?).filter(|&o| u32_at(file, o).ok() == Some(HKCM));
    let mut collision_shapes = Vec::new();
    let n = u32_at(file, 0x14)? as usize;
    if let Some(at) = opt_offset(u32_at(file, 0x18)?) {
        for k in 0..n.min(4096) {
            collision_shapes.push(opt_offset(u32_at(file, at + 4 * k)?));
        }
    }
    Ok(CarFile {
        header: file[..PARTS_START].to_vec(),
        texture_names,
        materials,
        body,
        parts,
        doors,
        hkcm_offset,
        collision_shapes,
    })
}
