// SPDX-License-Identifier: Apache-2.0
//! Saints Row character morph targets (`.morph_xbox2`), parsed from big-endian
//! bytes.
//!
//! The layout below is verified against the shipped morph banks and the
//! independent `morph.js` reader in the local human/morph research.  A few
//! names in the original format are deliberately conservative: the file stores
//! a Volition hash for each target, not the target's spelling, and the mapping
//! from a section ordinal to a particular `cmesh` LOD is an engine-level
//! convention rather than a string in this file.
//!
//! Header (`0x30` bytes):
//!
//! ```text
//! +0x00 u32  magic 0x1337_BEEF
//! +0x04 u32  version 1
//! +0x08 u32  target-record count
//! +0x0c u32  part count
//! +0x10 u32  offset of the first per-part u16 count table
//! +0x14 u32  offset of the second per-part u16 count table (section 1; see below)
//! +0x18 u32  section count (retail files use 2)
//! +0x1c u32  section 0 target-record offset
//! +0x20 u32  section 1 target-record offset (and so on)
//! +0x24 u32  remap-table offset
//! +0x28 u16  first per-part vertex count for the usual single-part bank
//! +0x2a u16  padding/unknown
//! ```
//!
//! Verified on all 10 retail banks: `part_vertex_counts[0]` equals the vertex
//! count of LOD 0 of the matching `.cmesh_xbox2` and the largest section-0
//! remap vertex is exactly that count minus one.  Section 1 repeats the same
//! target hashes and deltas but every row has remap count 0 and remap index
//! equal to the section-0 vertex count, i.e. an empty LOD-1 bank.
//!
//! There are `section_count` section offsets beginning at `0x1c`; the fixed
//! header is therefore followed immediately by the target records of section
//! zero.  Each section has `target_count` records of 48 bytes.  In shipped
//! files the sections contain duplicate target banks intended for different
//! mesh-detail selections; the exact section-to-cmesh-LOD mapping is not
//! encoded as a name.  `MorphSection::index` is the stable section/LOD
//! selector exposed by this crate.  Treat that ordinal as the cmesh LOD
//! ordinal only after the caller has matched the bank to its mesh.
//!
//! Target record (`0x30` bytes):
//!
//! ```text
//! +0x00 u32    target-name hash; no literal name is stored in the morph file
//! +0x04 u32    compressed-row count
//! +0x08 f32[3] position scales (X, Y, Z)
//! +0x14 f32[3] normal scales (X, Y, Z)
//! +0x20 f32[3] tangent scales (X, Y, Z)
//! +0x2c u32    offset of the compressed rows
//! ```
//!
//! The row data is 16 bytes per row.  Signed quantised values are expanded as
//! `i16 / 32767.0 * position_scale` and `i8 / 127.0 * normal_or_tangent_scale`.
//! The row's remap base and count select consecutive 4-byte entries from the
//! file-wide remap table:
//!
//! ```text
//! +0x00 i16  position delta X
//! +0x02 i16  position delta Y
//! +0x04 i16  position delta Z
//! +0x06 u16  remap-table entry index
//! +0x08 i8   normal delta X
//! +0x09 i8   normal delta Y
//! +0x0a i8   normal delta Z
//! +0x0b u8   number of consecutive remap entries
//! +0x0c i8   tangent delta X
//! +0x0d i8   tangent delta Y
//! +0x0e i8   tangent delta Z
//! +0x0f u8   padding/unknown
//! ```
//!
//! Each remap entry is `u16 part_id, u16 vertex_index`.  The part identifier is
//! preserved because clothing and multi-part meshes need it; a single
//! `base_positions` slice can only apply part zero.  Use
//! [`MorphFile::apply_morphs_parts`] for multiple parts.  The public position
//! application intentionally leaves normals and tangents untouched; the
//! decoded values remain available in [`MorphRow`] for a renderer that also
//! morphs vertex attributes.

use glam::Vec3;
use sr_formats::mesh::{Lod, Sr1Mesh};
use std::fmt;
use thiserror::Error;

/// `.morph_xbox2` magic.
pub const MORPH_MAGIC: u32 = 0x1337_BEEF;
/// Supported morph format version.
pub const MORPH_VERSION: u32 = 1;

const HEADER_SIZE: usize = 0x30;
const TARGET_RECORD_SIZE: usize = 0x30;
const ROW_SIZE: usize = 0x10;
const REMAP_SIZE: usize = 4;
const MAX_SECTIONS: usize = 32;

/// Errors returned by the morph parser or application helpers.
#[derive(Debug, Error)]
pub enum Error {
    #[error("morph data ends at {len:#x}; needed {wanted} bytes at {offset:#x}")]
    Truncated {
        offset: usize,
        wanted: usize,
        len: usize,
    },
    #[error("bad morph magic {found:#010x} (expected {MORPH_MAGIC:#010x})")]
    Magic { found: u32 },
    #[error("unsupported morph version {0} (expected {MORPH_VERSION})")]
    Version(u32),
    #[error("invalid morph data: {0}")]
    Invalid(String),
    #[error("weights length {actual} does not match target count {expected}")]
    WeightCount { actual: usize, expected: usize },
    #[error("morph weight {index} is not finite: {value}")]
    NonFiniteWeight { index: usize, value: f32 },
    #[error("part {part} / vertex {vertex} cannot be applied to a single base-position slice")]
    MultipleParts { part: u16, vertex: u16 },
    #[error("part {part} / vertex {vertex} is outside base part length {length}")]
    VertexOutOfRange {
        part: u16,
        vertex: u16,
        length: usize,
    },
    #[error("morph section {section} has no matching cmesh LOD")]
    MissingMeshLod { section: usize },
    #[error(
        "morph section {section} references part {part}, but cmesh validation accepts one part per LOD"
    )]
    MeshPartUnsupported { section: usize, part: u16 },
    #[error(
        "morph section {section} references vertex {vertex}, but cmesh LOD has {vertex_count} vertices"
    )]
    MeshVertexOutOfRange {
        section: usize,
        vertex: u16,
        vertex_count: usize,
    },
}

/// A morph bank, including all of its mesh-detail sections.
#[derive(Clone, Debug)]
pub struct MorphFile {
    /// Format version; currently always [`MORPH_VERSION`].
    pub version: u32,
    /// Number of parts declared by the file header.
    pub part_count: usize,
    /// The first per-part vertex-count table at header offset `0x10`.
    pub part_vertex_counts: Vec<u16>,
    /// The second per-part u16 table at header offset `0x14`.  Observed: it
    /// is the per-part vertex count for section 1, and it is 0 in all ten
    /// retail banks, matching their single-LOD cmeshes (section 1 rows then
    /// carry zero remap entries).
    pub alternate_part_counts: Vec<u16>,
    /// Target banks in file order.  Section index is the mesh-detail selector.
    pub sections: Vec<MorphSection>,
}

impl MorphFile {
    /// Parse a complete `.morph_xbox2` byte slice without filesystem access.
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        let magic = u32_at(data, 0).ok_or_else(|| eof(0, 4, data.len()))?;
        if magic != MORPH_MAGIC {
            return Err(Error::Magic { found: magic });
        }
        let version = u32_at(data, 4).ok_or_else(|| eof(4, 4, data.len()))?;
        if version != MORPH_VERSION {
            return Err(Error::Version(version));
        }

        let target_count = u32_at(data, 8).ok_or_else(|| eof(8, 4, data.len()))? as usize;
        let part_count = u32_at(data, 0x0c).ok_or_else(|| eof(0x0c, 4, data.len()))? as usize;
        let part_counts_offset =
            u32_at(data, 0x10).ok_or_else(|| eof(0x10, 4, data.len()))? as usize;
        let alternate_counts_offset =
            u32_at(data, 0x14).ok_or_else(|| eof(0x14, 4, data.len()))? as usize;
        let section_count = u32_at(data, 0x18).ok_or_else(|| eof(0x18, 4, data.len()))? as usize;
        let remap_offset = u32_at(data, 0x24).ok_or_else(|| eof(0x24, 4, data.len()))? as usize;

        if target_count > data.len().saturating_sub(HEADER_SIZE) / TARGET_RECORD_SIZE {
            return Err(Error::Invalid(format!(
                "target count {target_count} cannot fit in this file"
            )));
        }
        if part_count == 0 || part_count > data.len().saturating_sub(HEADER_SIZE) / 2 {
            return Err(Error::Invalid(format!("invalid part count {part_count}")));
        }
        if !(1..=MAX_SECTIONS).contains(&section_count) {
            return Err(Error::Invalid(format!(
                "invalid section count {section_count}"
            )));
        }
        checked_range(data, part_counts_offset, part_count * 2)?;
        checked_range(data, alternate_counts_offset, part_count * 2)?;
        checked_range(data, 0x1c, section_count * 4)?;
        if remap_offset > data.len() || remap_offset < HEADER_SIZE {
            return Err(Error::Invalid(format!(
                "invalid remap-table offset {remap_offset:#x}"
            )));
        }

        let part_vertex_counts = read_u16_table(data, part_counts_offset, part_count)?;
        let alternate_part_counts = read_u16_table(data, alternate_counts_offset, part_count)?;
        let mut section_offsets = Vec::with_capacity(section_count);
        for section in 0..section_count {
            let offset = u32_at(data, 0x1c + section * 4)
                .ok_or_else(|| eof(0x1c + section * 4, 4, data.len()))?
                as usize;
            checked_range(data, offset, target_count * TARGET_RECORD_SIZE)?;
            section_offsets.push(offset);
        }

        let mut sections = Vec::with_capacity(section_count);
        for section_index in 0..section_count {
            let section_offset = section_offsets[section_index];
            let section_end = section_offsets
                .get(section_index + 1)
                .copied()
                .unwrap_or(remap_offset);
            if section_end < section_offset || section_end > remap_offset {
                return Err(Error::Invalid(format!(
                    "section {section_index} range {section_offset:#x}..{section_end:#x} is invalid"
                )));
            }
            let targets = parse_section(
                data,
                section_index,
                section_offset,
                section_end,
                remap_offset,
                target_count,
            )?;
            sections.push(MorphSection {
                index: section_index,
                targets,
            });
        }

        Ok(Self {
            version,
            part_count,
            part_vertex_counts,
            alternate_part_counts,
            sections,
        })
    }

    /// Apply section zero, the default bank, to one mesh part.  Use
    /// [`Self::apply_morphs_for_section`] when selecting another LOD.
    pub fn apply_morphs(
        &self,
        base_positions: &[Vec3],
        weights: &[f32],
    ) -> Result<Vec<Vec3>, Error> {
        let section = self
            .sections
            .first()
            .ok_or_else(|| Error::Invalid("morph file has no target sections".to_owned()))?;
        section.apply_morphs(base_positions, weights)
    }

    /// Apply one explicitly selected section/mesh-detail bank.
    pub fn apply_morphs_for_section(
        &self,
        section: usize,
        base_positions: &[Vec3],
        weights: &[f32],
    ) -> Result<Vec<Vec3>, Error> {
        self.sections
            .get(section)
            .ok_or(Error::MissingMeshLod { section })?
            .apply_morphs(base_positions, weights)
    }

    /// Apply all targets of one section to multiple mesh parts.
    pub fn apply_morphs_parts(
        &self,
        section: usize,
        base_positions: &[Vec<Vec3>],
        weights: &[f32],
    ) -> Result<Vec<Vec<Vec3>>, Error> {
        self.sections
            .get(section)
            .ok_or(Error::MissingMeshLod { section })?
            .apply_morphs_parts(base_positions, weights)
    }

    /// Check all referenced vertex indices against the corresponding cmesh
    /// LODs.  This uses section ordinal as the cmesh LOD ordinal; callers with
    /// a custom mesh/LOD mapping should call [`MorphSection::validate_against_lod`].
    pub fn validate_against_mesh(&self, mesh: &Sr1Mesh) -> Result<(), Error> {
        for section in &self.sections {
            let Some(lod) = mesh.lods.get(section.index) else {
                // Retail banks carry a second section even for single-LOD
                // meshes; its rows have zero remap entries, so it touches
                // nothing and needs no LOD.
                if section.remap_count() == 0 {
                    continue;
                }
                return Err(Error::MissingMeshLod {
                    section: section.index,
                });
            };
            section.validate_against_lod(lod)?;
        }
        Ok(())
    }
}

/// One target bank for one mesh-detail section.
#[derive(Clone, Debug)]
pub struct MorphSection {
    /// Section ordinal in the morph file; commonly matched to a cmesh LOD.
    pub index: usize,
    /// Targets in the file's stable record order.
    pub targets: Vec<MorphTarget>,
}

impl MorphSection {
    /// Total remap entries over all targets and rows (vertex writes per full blend).
    pub fn remap_count(&self) -> usize {
        self.targets
            .iter()
            .flat_map(|target| &target.rows)
            .map(|row| row.remaps.len())
            .sum()
    }

    /// Apply this section to one part.  All rows must reference part zero.
    pub fn apply_morphs(
        &self,
        base_positions: &[Vec3],
        weights: &[f32],
    ) -> Result<Vec<Vec3>, Error> {
        apply_morphs(base_positions, &self.targets, weights)
    }

    /// face117: apply this section's NORMAL deltas (part 0) to base normals and renormalise.
    /// Same rows / remaps / weights as `apply_morphs`; vertices out of range are skipped.
    pub fn apply_morph_normals(&self, base_normals: &[Vec3], weights: &[f32]) -> Result<Vec<Vec3>, Error> {
        validate_weights(weights, self.targets.len())?;
        let mut out = base_normals.to_vec();
        for (target, &weight) in self.targets.iter().zip(weights) {
            if weight == 0.0 {
                continue;
            }
            for row in &target.rows {
                for remap in row.remaps.iter().filter(|r| r.part_id == 0) {
                    if let Some(n) = out.get_mut(remap.vertex_index as usize) {
                        *n += row.delta.normal * weight;
                    }
                }
            }
        }
        for (n, b) in out.iter_mut().zip(base_normals) {
            let l = n.length();
            *n = if l.is_finite() && l > 1e-4 { *n / l } else { *b };
        }
        Ok(out)
    }

    /// Apply this section to a multi-part mesh.  The outer index is the row's
    /// `part_id`, and each inner vector is that part's base position buffer.
    pub fn apply_morphs_parts(
        &self,
        base_positions: &[Vec<Vec3>],
        weights: &[f32],
    ) -> Result<Vec<Vec<Vec3>>, Error> {
        validate_weights(weights, self.targets.len())?;
        let mut out = base_positions.to_vec();
        for (target, &weight) in self.targets.iter().zip(weights) {
            if weight == 0.0 {
                continue;
            }
            for row in &target.rows {
                for remap in &row.remaps {
                    let part = remap.part_id as usize;
                    let positions = out.get_mut(part).ok_or(Error::VertexOutOfRange {
                        part: remap.part_id,
                        vertex: remap.vertex_index,
                        length: 0,
                    })?;
                    let length = positions.len();
                    let position = positions.get_mut(remap.vertex_index as usize).ok_or(
                        Error::VertexOutOfRange {
                            part: remap.part_id,
                            vertex: remap.vertex_index,
                            length,
                        },
                    )?;
                    *position += row.delta.position * weight;
                }
            }
        }
        Ok(out)
    }

    /// Cross-check row vertex indices against one parsed `sr-formats` cmesh LOD.
    pub fn validate_against_lod(&self, lod: &Lod) -> Result<(), Error> {
        for target in &self.targets {
            for row in &target.rows {
                for remap in &row.remaps {
                    if remap.part_id != 0 {
                        return Err(Error::MeshPartUnsupported {
                            section: self.index,
                            part: remap.part_id,
                        });
                    }
                    if remap.vertex_index as usize >= lod.vertex_count {
                        return Err(Error::MeshVertexOutOfRange {
                            section: self.index,
                            vertex: remap.vertex_index,
                            vertex_count: lod.vertex_count,
                        });
                    }
                }
            }
        }
        Ok(())
    }
}

/// One hashed morph target.  The file has no literal target-name string.
#[derive(Clone, Debug)]
pub struct MorphTarget {
    /// Volition hash of the target name.  Resolve this through an external
    /// creator/table hash catalogue when a spelling is required.
    pub name_hash: u32,
    /// Original compressed-row count before rows were decoded.
    pub compressed_row_count: usize,
    /// Position, normal, and tangent quantisation scales.
    pub scales: MorphScales,
    /// Decoded rows, including their part/vertex remaps.
    pub rows: Vec<MorphRow>,
}

/// Quantisation scales stored in one target record.
#[derive(Clone, Copy, Debug)]
pub struct MorphScales {
    pub position: Vec3,
    pub normal: Vec3,
    pub tangent: Vec3,
}

/// One decoded compressed row.  Its deltas are reused for every remap entry.
#[derive(Clone, Debug)]
pub struct MorphRow {
    pub delta: MorphDelta,
    pub remaps: Vec<RemapEntry>,
}

/// Position/normal/tangent deltas decoded from one row.
#[derive(Clone, Copy, Debug)]
pub struct MorphDelta {
    pub position: Vec3,
    pub normal: Vec3,
    pub tangent: Vec3,
}

/// One file-wide remap-table entry selected by a row.
#[derive(Clone, Copy, Debug)]
pub struct RemapEntry {
    pub part_id: u16,
    pub vertex_index: u16,
}

/// Apply position deltas from a target list to one base-position slice.
///
/// `weights` is in the same order as `targets`.  A weight of zero skips the
/// target; other finite weights are applied as-is, allowing the caller to
/// perform its own blend policy.  This helper is intentionally position-only.
pub fn apply_morphs(
    base_positions: &[Vec3],
    targets: &[MorphTarget],
    weights: &[f32],
) -> Result<Vec<Vec3>, Error> {
    validate_weights(weights, targets.len())?;
    let mut out = base_positions.to_vec();
    for (target, &weight) in targets.iter().zip(weights) {
        if weight == 0.0 {
            continue;
        }
        for row in &target.rows {
            for remap in &row.remaps {
                if remap.part_id != 0 {
                    return Err(Error::MultipleParts {
                        part: remap.part_id,
                        vertex: remap.vertex_index,
                    });
                }
                let length = out.len();
                let position =
                    out.get_mut(remap.vertex_index as usize)
                        .ok_or(Error::VertexOutOfRange {
                            part: 0,
                            vertex: remap.vertex_index,
                            length,
                        })?;
                *position += row.delta.position * weight;
            }
        }
    }
    Ok(out)
}

fn parse_section(
    data: &[u8],
    section_index: usize,
    section_offset: usize,
    section_end: usize,
    remap_offset: usize,
    target_count: usize,
) -> Result<Vec<MorphTarget>, Error> {
    let records_end = section_offset
        .checked_add(
            target_count
                .checked_mul(TARGET_RECORD_SIZE)
                .ok_or_else(|| {
                    Error::Invalid(format!("section {section_index} target count overflows"))
                })?,
        )
        .ok_or_else(|| Error::Invalid(format!("section {section_index} overflows")))?;
    if records_end > section_end {
        return Err(Error::Invalid(format!(
            "section {section_index} target records overlap its data"
        )));
    }

    let mut targets = Vec::with_capacity(target_count);
    for target_index in 0..target_count {
        let record = section_offset + target_index * TARGET_RECORD_SIZE;
        let name_hash = u32_at(data, record).ok_or_else(|| eof(record, 4, data.len()))?;
        let compressed_row_count =
            u32_at(data, record + 4).ok_or_else(|| eof(record + 4, 4, data.len()))? as usize;
        let scales = MorphScales {
            position: read_vec3(data, record + 8)?,
            normal: read_vec3(data, record + 0x14)?,
            tangent: read_vec3(data, record + 0x20)?,
        };
        for (label, values) in [
            ("position", scales.position),
            ("normal", scales.normal),
            ("tangent", scales.tangent),
        ] {
            if !values.is_finite() {
                return Err(Error::Invalid(format!(
                    "section {section_index} target {target_index} has non-finite {label} scale"
                )));
            }
        }
        let row_offset =
            u32_at(data, record + 0x2c).ok_or_else(|| eof(record + 0x2c, 4, data.len()))? as usize;
        let row_bytes = compressed_row_count
            .checked_mul(ROW_SIZE)
            .ok_or_else(|| Error::Invalid("row count overflows".to_owned()))?;
        let row_end = row_offset
            .checked_add(row_bytes)
            .ok_or_else(|| Error::Invalid("row range overflows".to_owned()))?;
        if row_offset < records_end || row_end > section_end || row_end > remap_offset {
            return Err(Error::Invalid(format!(
                "section {section_index} target {target_index} row range {row_offset:#x}..{row_end:#x} is invalid"
            )));
        }

        let mut rows = Vec::with_capacity(compressed_row_count);
        for row_index in 0..compressed_row_count {
            let row_offset = row_offset + row_index * ROW_SIZE;
            let remap_index = u16_at(data, row_offset + 6)
                .ok_or_else(|| eof(row_offset + 6, 2, data.len()))?
                as usize;
            let remap_count =
                data.get(row_offset + 0x0b)
                    .copied()
                    .ok_or_else(|| eof(row_offset + 0x0b, 1, data.len()))? as usize;
            let remap_end = remap_index
                .checked_add(remap_count)
                .ok_or_else(|| Error::Invalid("remap index overflows".to_owned()))?;
            let remap_bytes = remap_end
                .checked_mul(REMAP_SIZE)
                .ok_or_else(|| Error::Invalid("remap range overflows".to_owned()))?;
            checked_range(data, remap_offset, remap_bytes)?;

            let delta = MorphDelta {
                position: Vec3::new(
                    i16_at(data, row_offset)? as f32 / 32767.0 * scales.position.x,
                    i16_at(data, row_offset + 2)? as f32 / 32767.0 * scales.position.y,
                    i16_at(data, row_offset + 4)? as f32 / 32767.0 * scales.position.z,
                ),
                normal: Vec3::new(
                    i8_at(data, row_offset + 8)? as f32 / 127.0 * scales.normal.x,
                    i8_at(data, row_offset + 9)? as f32 / 127.0 * scales.normal.y,
                    i8_at(data, row_offset + 0x0a)? as f32 / 127.0 * scales.normal.z,
                ),
                tangent: Vec3::new(
                    i8_at(data, row_offset + 0x0c)? as f32 / 127.0 * scales.tangent.x,
                    i8_at(data, row_offset + 0x0d)? as f32 / 127.0 * scales.tangent.y,
                    i8_at(data, row_offset + 0x0e)? as f32 / 127.0 * scales.tangent.z,
                ),
            };
            let mut remaps = Vec::with_capacity(remap_count);
            for remap in remap_index..remap_end {
                let offset = remap_offset + remap * REMAP_SIZE;
                remaps.push(RemapEntry {
                    part_id: u16_at(data, offset).ok_or_else(|| eof(offset, 2, data.len()))?,
                    vertex_index: u16_at(data, offset + 2)
                        .ok_or_else(|| eof(offset + 2, 2, data.len()))?,
                });
            }
            rows.push(MorphRow { delta, remaps });
        }
        targets.push(MorphTarget {
            name_hash,
            compressed_row_count,
            scales,
            rows,
        });
    }
    Ok(targets)
}

fn validate_weights(weights: &[f32], expected: usize) -> Result<(), Error> {
    if weights.len() != expected {
        return Err(Error::WeightCount {
            actual: weights.len(),
            expected,
        });
    }
    for (index, &value) in weights.iter().enumerate() {
        if !value.is_finite() {
            return Err(Error::NonFiniteWeight { index, value });
        }
    }
    Ok(())
}

fn read_u16_table(data: &[u8], offset: usize, count: usize) -> Result<Vec<u16>, Error> {
    (0..count)
        .map(|index| {
            u16_at(data, offset + index * 2).ok_or_else(|| eof(offset + index * 2, 2, data.len()))
        })
        .collect()
}

fn read_vec3(data: &[u8], offset: usize) -> Result<Vec3, Error> {
    Ok(Vec3::new(
        f32_at(data, offset).ok_or_else(|| eof(offset, 4, data.len()))?,
        f32_at(data, offset + 4).ok_or_else(|| eof(offset + 4, 4, data.len()))?,
        f32_at(data, offset + 8).ok_or_else(|| eof(offset + 8, 4, data.len()))?,
    ))
}

fn checked_range(data: &[u8], offset: usize, length: usize) -> Result<(), Error> {
    let end = offset
        .checked_add(length)
        .ok_or_else(|| Error::Invalid("range overflows".to_owned()))?;
    if end > data.len() {
        return Err(eof(offset, length, data.len()));
    }
    Ok(())
}

fn eof(offset: usize, wanted: usize, len: usize) -> Error {
    Error::Truncated {
        offset,
        wanted,
        len: len.saturating_sub(offset),
    }
}

fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    let end = offset.checked_add(2)?;
    Some(u16::from_be_bytes(data.get(offset..end)?.try_into().ok()?))
}

fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    Some(u32::from_be_bytes(data.get(offset..end)?.try_into().ok()?))
}

fn i16_at(data: &[u8], offset: usize) -> Result<i16, Error> {
    u16_at(data, offset)
        .map(|value| value as i16)
        .ok_or_else(|| eof(offset, 2, data.len()))
}

fn i8_at(data: &[u8], offset: usize) -> Result<i8, Error> {
    data.get(offset)
        .copied()
        .map(|value| value as i8)
        .ok_or_else(|| eof(offset, 1, data.len()))
}

fn f32_at(data: &[u8], offset: usize) -> Option<f32> {
    u32_at(data, offset).map(f32::from_bits)
}

impl fmt::Display for MorphScales {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MorphScales")
            .field("position", &self.position)
            .field("normal", &self.normal)
            .field("tangent", &self.tangent)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_input_returns_error() {
        assert!(MorphFile::parse(&[]).is_err());
        assert!(MorphFile::parse(&MORPH_MAGIC.to_be_bytes()).is_err());
    }

    #[test]
    fn applies_position_delta() {
        let target = MorphTarget {
            name_hash: 1,
            compressed_row_count: 1,
            scales: MorphScales {
                position: Vec3::ONE,
                normal: Vec3::ONE,
                tangent: Vec3::ONE,
            },
            rows: vec![MorphRow {
                delta: MorphDelta {
                    position: Vec3::new(1.0, 2.0, 3.0),
                    normal: Vec3::ZERO,
                    tangent: Vec3::ZERO,
                },
                remaps: vec![RemapEntry {
                    part_id: 0,
                    vertex_index: 1,
                }],
            }],
        };
        let out = apply_morphs(&[Vec3::ZERO, Vec3::ONE], &[target], &[0.5]).unwrap();
        assert_eq!(out[0], Vec3::ZERO);
        assert_eq!(out[1], Vec3::new(1.5, 2.0, 2.5));
    }

    #[test]
    fn parse_every_real_morph_when_packfiles_are_available() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else {
            return;
        };
        let packs = sr_formats::vpp::PackSet::open_dir(dir).expect("open SR1 packfiles");
        let mut count = 0usize;
        for (archive, entry) in packs.by_extension("morph_xbox2") {
            let bytes = archive.read(entry).unwrap_or_else(|error| {
                panic!(
                    "read {} from {}: {error}",
                    entry.name,
                    archive.path.display()
                )
            });
            let morph = MorphFile::parse(&bytes).unwrap_or_else(|error| {
                panic!(
                    "parse {} from {}: {error}",
                    entry.name,
                    archive.path.display()
                )
            });
            assert!(!morph.sections.is_empty(), "{} has no sections", entry.name);
            count += 1;
        }
        println!("parsed {count} real .morph_xbox2 files");
        assert!(count > 0, "SR1_PACKFILES contained no morph files");
    }
}
