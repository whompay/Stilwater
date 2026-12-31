// SPDX-License-Identifier: Apache-2.0
//! Readers for the real chunk navigation and visibility payloads.
//!
//! The retail loader's `nav908` family is seven contiguous big-endian arrays:
//! 28-byte records, 24-byte records, auxiliary 28-byte records, u32 records,
//! 12-byte records, 8-byte records, and a byte pool. The first record's
//! relocation behavior is known, including the overlapping `+12` u32 / `+14`
//! u16 fields. The semantic names of those fields are not known, therefore the
//! public types expose verified references without inventing lane or sidewalk
//! IDs. `.pvsv_xbox2` is parsed separately as portal/volume visibility data;
//! it is not treated as a navigation graph.

use crate::error::Error;
use glam::Vec3;

const NAV_HEADER_OFFSETS: [usize; 7] = [908, 912, 916, 920, 924, 928, 932];

fn u16(data: &[u8], at: usize) -> Result<u16, Error> {
    let b = data.get(at..at + 2).ok_or_else(|| Error::InvalidNav(format!("u16 at {at:#x} is outside the file")))?;
    Ok(u16::from_be_bytes([b[0], b[1]]))
}
fn u32(data: &[u8], at: usize) -> Result<u32, Error> {
    let b = data.get(at..at + 4).ok_or_else(|| Error::InvalidNav(format!("u32 at {at:#x} is outside the file")))?;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}
fn f32(data: &[u8], at: usize) -> Result<f32, Error> {
    let v = f32::from_bits(u32(data, at)?);
    if !v.is_finite() { return Err(Error::InvalidPvs(format!("non-finite f32 at {at:#x}"))); }
    Ok(v)
}
fn checked_bytes(count: usize, stride: usize, what: &'static str) -> Result<usize, Error> {
    count.checked_mul(stride).ok_or(Error::Overflow { what })
}
fn take<const N: usize>(data: &[u8], cursor: &mut usize, count: usize, what: &'static str) -> Result<Vec<[u8; N]>, Error> {
    let size = checked_bytes(count, N, what)?;
    let end = cursor.checked_add(size).ok_or(Error::Overflow { what })?;
    let slice = data.get(*cursor..end).ok_or_else(|| Error::InvalidNav(format!("{what} ends at {end:#x}, file is {} B", data.len())))?;
    let mut out = Vec::with_capacity(count);
    for bytes in slice.chunks_exact(N) { let mut item = [0; N]; item.copy_from_slice(bytes); out.push(item); }
    *cursor = end;
    Ok(out)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavCounts {
    pub records_28: usize,
    pub records_24: usize,
    pub auxiliary_28: usize,
    pub records_u32: usize,
    pub records_12: usize,
    pub records_8: usize,
    pub byte_pool: usize,
}

impl NavCounts {
    pub fn from_chunk(data: &[u8]) -> Result<Self, Error> {
        Ok(Self {
            records_28: u32(data, NAV_HEADER_OFFSETS[0])? as usize,
            records_24: u32(data, NAV_HEADER_OFFSETS[1])? as usize,
            auxiliary_28: u32(data, NAV_HEADER_OFFSETS[2])? as usize,
            records_u32: u32(data, NAV_HEADER_OFFSETS[3])? as usize,
            records_12: u32(data, NAV_HEADER_OFFSETS[4])? as usize,
            records_8: u32(data, NAV_HEADER_OFFSETS[5])? as usize,
            byte_pool: u32(data, NAV_HEADER_OFFSETS[6])? as usize,
        })
    }
    pub fn total_bytes(self) -> usize {
        28usize.saturating_mul(self.records_28)
            .saturating_add(24usize.saturating_mul(self.records_24))
            .saturating_add(28usize.saturating_mul(self.auxiliary_28))
            .saturating_add(4usize.saturating_mul(self.records_u32))
            .saturating_add(12usize.saturating_mul(self.records_12))
            .saturating_add(8usize.saturating_mul(self.records_8))
            .saturating_add(self.byte_pool)
    }
    pub fn record_bytes(self) -> usize { 28usize.saturating_mul(self.records_28).saturating_add(24usize.saturating_mul(self.records_24)).saturating_add(28usize.saturating_mul(self.auxiliary_28)) }
    pub fn auxiliary_present(self) -> bool { self.auxiliary_28 != 0 || self.records_12 != 0 || self.records_8 != 0 }
    pub fn is_empty(self) -> bool { self.total_bytes() == 0 }
    pub fn summary(self) -> String { format!("28={}, 24={}, aux28={}, u32={}, 12={}, 8={}, pool={}", self.records_28, self.records_24, self.auxiliary_28, self.records_u32, self.records_12, self.records_8, self.byte_pool) }
    pub fn section_count(self) -> usize { [self.records_28, self.records_24, self.auxiliary_28, self.records_u32, self.records_12, self.records_8, self.byte_pool].iter().copied().filter(|&n| n != 0).count() }
    pub fn checked_total_bytes(self) -> Option<usize> { self.records_28.checked_mul(28)?.checked_add(self.records_24.checked_mul(24)?)?.checked_add(self.auxiliary_28.checked_mul(28)?)?.checked_add(self.records_u32.checked_mul(4)?)?.checked_add(self.records_12.checked_mul(12)?)?.checked_add(self.records_8.checked_mul(8)?)?.checked_add(self.byte_pool) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavRecord28 { pub bytes: [u8; 28] }

impl NavRecord28 {
    pub fn word(&self, index: usize) -> Option<u32> { let offset=index.checked_mul(4)?; let b=self.bytes.get(offset..offset.checked_add(4)?)?; Some(u32::from_be_bytes(b.try_into().ok()?)) }
    pub fn pool_ref(&self) -> u32 { u32::from_be_bytes(self.bytes[0..4].try_into().unwrap_or([0; 4])) }
    pub fn flags(&self) -> u32 { u32::from_be_bytes(self.bytes[4..8].try_into().unwrap_or([0; 4])) }
    pub fn optional_ref_a(&self) -> u32 { u32::from_be_bytes(self.bytes[8..12].try_into().unwrap_or([0; 4])) }
    pub fn optional_ref_b(&self) -> u32 { u32::from_be_bytes(self.bytes[12..16].try_into().unwrap_or([0; 4])) }
    pub fn list_count(&self) -> u16 { u16::from_be_bytes([self.bytes[14], self.bytes[15]]) }
    pub fn auxiliary_count(&self) -> u16 { u16::from_be_bytes([self.bytes[16], self.bytes[17]]) }
    pub fn list_ref(&self) -> u32 { u32::from_be_bytes(self.bytes[20..24].try_into().unwrap_or([0; 4])) }
    pub fn auxiliary_ref(&self) -> u32 { u32::from_be_bytes(self.bytes[24..28].try_into().unwrap_or([0; 4])) }
    pub fn has_optional_a(&self) -> bool { self.flags() & 1 != 0 }
    pub fn has_optional_b(&self) -> bool { self.flags() & 2 != 0 }
    pub fn raw_u16(&self, offset: usize) -> Option<u16> { let b=self.bytes.get(offset..offset+2)?; Some(u16::from_be_bytes([b[0],b[1]])) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavRecord24 { pub bytes: [u8; 24] }

impl NavRecord24 {
    pub fn word(&self, index: usize) -> Option<u32> { let offset=index.checked_mul(4)?; let b=self.bytes.get(offset..offset.checked_add(4)?)?; Some(u32::from_be_bytes(b.try_into().ok()?)) }
}

#[derive(Clone, Debug, Default)]
pub struct RawNavSection {
    pub records_28: Vec<NavRecord28>,
    pub records_24: Vec<NavRecord24>,
    pub auxiliary_28: Vec<NavRecord28>,
    pub records_u32: Vec<u32>,
    pub records_12: Vec<[u8; 12]>,
    pub records_8: Vec<[u8; 8]>,
    pub byte_pool: Vec<u8>,
}

impl RawNavSection {
    pub fn record_count(&self) -> usize { self.records_28.len() }
    pub fn auxiliary_count(&self) -> usize { self.auxiliary_28.len() }
    pub fn pool_len(&self) -> usize { self.byte_pool.len() }
    pub fn first_record(&self) -> Option<&NavRecord28> { self.records_28.first() }
    pub fn records_24(&self) -> impl Iterator<Item=&NavRecord24> { self.records_24.iter() }
    pub fn auxiliary_records(&self) -> impl Iterator<Item=&NavRecord28> { self.auxiliary_28.iter() }
    pub fn resolve_pool(&self, offset: u32) -> Option<&[u8]> {
        if offset == u32::MAX { return None; }
        self.byte_pool.get(offset as usize..)
    }
    pub fn resolve_u32(&self, index: u32) -> Option<u32> { self.records_u32.get(index as usize).copied() }
    pub fn resolve_list(&self, first: u32, count: u16) -> Option<&[NavRecord24]> {
        let start = first as usize;
        let end = start.checked_add(count as usize)?;
        self.records_24.get(start..end)
    }
    pub fn resolve_auxiliary(&self, first: u32, count: u16) -> Option<&[NavRecord28]> {
        let start = first as usize;
        let end = start.checked_add(count as usize)?;
        self.auxiliary_28.get(start..end)
    }
}

#[derive(Clone, Debug, Default)]
pub struct ChunkNav {
    pub counts: NavCounts,
    /// The exact bytes of the `nav908` section, in loader order.
    pub raw: Vec<u8>,
    pub sections: RawNavSection,
    pub section_start: usize,
    pub section_end: usize,
}

impl ChunkNav {
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        let layout = sr_chunk::layout::walk(data).map_err(|e| Error::Chunk(e.to_string()))?;
        let sections = sr_chunk::tail::walk(data, &layout).map_err(|e| Error::Chunk(e.to_string()))?.0;
        let nav = sections.iter().find(|s| s.name == "nav908").ok_or_else(|| Error::InvalidNav("chunk has no nav908 section".into()))?;
        let counts = NavCounts::from_chunk(data)?;
        let expected = counts.total_bytes();
        let actual = nav.end.saturating_sub(nav.start);
        if actual != expected { return Err(Error::InvalidNav(format!("nav908 is {actual} B, counts describe {expected} B"))); }
        let end = nav.start.checked_add(expected).ok_or(Error::Overflow { what: "nav908 section" })?;
        let bytes = data.get(nav.start..end).ok_or_else(|| Error::InvalidNav("nav908 section outside chunk".into()))?;
        let mut cursor = 0usize;
        let records_28 = take::<28>(bytes, &mut cursor, counts.records_28, "28-byte navigation records")?.into_iter().map(|bytes| NavRecord28 { bytes }).collect();
        let records_24 = take::<24>(bytes, &mut cursor, counts.records_24, "24-byte navigation records")?.into_iter().map(|bytes| NavRecord24 { bytes }).collect();
        let auxiliary_28 = take::<28>(bytes, &mut cursor, counts.auxiliary_28, "auxiliary navigation records")?.into_iter().map(|bytes| NavRecord28 { bytes }).collect();
        let words = take::<4>(bytes, &mut cursor, counts.records_u32, "navigation u32 records")?.into_iter().map(u32::from_be_bytes).collect();
        let records_12 = take::<12>(bytes, &mut cursor, counts.records_12, "navigation 12-byte records")?;
        let records_8 = take::<8>(bytes, &mut cursor, counts.records_8, "navigation 8-byte records")?;
        let end_pool = cursor.checked_add(counts.byte_pool).ok_or(Error::Overflow { what: "navigation byte pool" })?;
        let byte_pool = bytes.get(cursor..end_pool).ok_or_else(|| Error::InvalidNav("navigation byte pool outside section".into()))?.to_vec();
        cursor = end_pool;
        if cursor != bytes.len() { return Err(Error::InvalidNav("navigation section cursor did not reach its end".into())); }
        Ok(Self { counts, raw: bytes.to_vec(), sections: RawNavSection { records_28, records_24, auxiliary_28, records_u32: words, records_12, records_8, byte_pool }, section_start: nav.start, section_end: nav.end })
    }

    pub fn record(&self, index: usize) -> Option<&NavRecord28> { self.sections.records_28.get(index) }
    pub fn records(&self) -> impl Iterator<Item = &NavRecord28> { self.sections.records_28.iter() }
    pub fn section_range(&self) -> std::ops::Range<usize> { self.section_start..self.section_end }
    pub fn validate_references(&self) -> NavReferenceReport {
        let mut report=NavReferenceReport::default(); for r in &self.sections.records_28 { if r.pool_ref()!=u32::MAX && (r.pool_ref() as usize)>self.sections.byte_pool.len(){report.bad_pool+=1;} if r.has_optional_a()&&self.sections.resolve_u32(r.optional_ref_a()).is_none(){report.bad_optional+=1;} if r.has_optional_b()&&self.sections.resolve_u32(r.optional_ref_b()).is_none(){report.bad_optional+=1;} if self.sections.resolve_list(r.list_ref(),r.list_count()).is_none(){report.bad_lists+=1;} if self.sections.resolve_auxiliary(r.auxiliary_ref(),r.auxiliary_count()).is_none(){report.bad_auxiliary+=1;} } report
    }
    pub fn checked_record_links(&self, index: usize) -> Option<ResolvedNavRecord> {
        let r = self.record(index)?;
        Some(ResolvedNavRecord {
            pool: self.sections.resolve_pool(r.pool_ref()).map(|v| v.to_vec()),
            flags: r.flags(),
            optional_a: (r.flags() & 1 != 0).then(|| self.sections.resolve_u32(r.optional_ref_a())),
            optional_b: (r.flags() & 2 != 0).then(|| self.sections.resolve_u32(r.optional_ref_b())),
            list: self.sections.resolve_list(r.list_ref(), r.list_count()).map(|v| v.to_vec()),
            auxiliary: self.sections.resolve_auxiliary(r.auxiliary_ref(), r.auxiliary_count()).map(|v| v.to_vec()),
            list_count: r.list_count(),
            auxiliary_count: r.auxiliary_count(),
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NavReferenceReport { pub bad_pool: usize, pub bad_optional: usize, pub bad_lists: usize, pub bad_auxiliary: usize }
impl NavReferenceReport { pub fn is_clean(self)->bool{self.bad_pool==0&&self.bad_optional==0&&self.bad_lists==0&&self.bad_auxiliary==0} pub fn total_bad(self)->usize{self.bad_pool+self.bad_optional+self.bad_lists+self.bad_auxiliary} }

#[derive(Clone, Debug, Default)]
pub struct ResolvedNavRecord {
    pub pool: Option<Vec<u8>>,
    pub flags: u32,
    pub optional_a: Option<Option<u32>>,
    pub optional_b: Option<Option<u32>>,
    pub list: Option<Vec<NavRecord24>>,
    pub auxiliary: Option<Vec<NavRecord28>>,
    pub list_count: u16,
    pub auxiliary_count: u16,
}

pub fn parse_chunk_nav(data: &[u8]) -> Result<ChunkNav, Error> { ChunkNav::parse(data) }

#[derive(Clone, Debug)]
pub struct PvsFile {
    pub version: u32,
    pub cell_count: u32,
    pub raw: Vec<u8>,
}

impl PvsFile {
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        if data.len() < 16 || &data[0..4] != b"PVS " { return Err(Error::InvalidPvs("expected PVS 4-byte magic".into())); }
        let version = u32::from_be_bytes(data[4..8].try_into().unwrap_or([0; 4]));
        let cell_count = u32::from_be_bytes(data[8..12].try_into().unwrap_or([0; 4]));
        if version == 0 || version > 32 { return Err(Error::InvalidPvs(format!("unsupported PVS version {version}"))); }
        Ok(Self { version, cell_count, raw: data.to_vec() })
    }
    pub fn is_supported(&self) -> bool { (1..=32).contains(&self.version) }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Plane { pub normal: Vec3, pub distance: f32 }

impl Plane { pub fn inside(self, point: Vec3) -> bool { self.normal.dot(point) + self.distance >= -0.001 } }

#[derive(Clone, Debug, Default)]
pub struct ConvexHull { pub planes: Vec<Plane>, pub faces: Vec<[u8; 6]> }

#[derive(Clone, Debug, Default)]
pub struct PvsvRecord { pub point_count: u32, pub point_offset: u32, pub triangle_count: u32, pub index_offset: u32, pub min: Vec3, pub max: Vec3, pub hull: u32 }

#[derive(Clone, Debug, Default)]
pub struct PvsvGroup { pub portal_count: u32, pub portal_offset: u32, pub portal_min: Vec3, pub portal_max: Vec3, pub volume_count: u32, pub volume_offset: u32, pub volume_min: Vec3, pub volume_max: Vec3, pub flags: u32 }

#[derive(Clone, Debug, Default)]
pub struct PvsvFile {
    pub version: u32,
    pub points: Vec<Vec3>,
    pub indices: Vec<u32>,
    pub portals: Vec<PvsvRecord>,
    pub portal_hulls: Vec<ConvexHull>,
    pub volumes: Vec<PvsvRecord>,
    pub volume_hulls: Vec<ConvexHull>,
    pub groups: Vec<PvsvGroup>,
}

struct Cursor<'a> { data: &'a [u8], pos: usize }
impl<'a> Cursor<'a> {
    fn new(data: &'a [u8], pos: usize) -> Self { Self { data, pos } }
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], Error> { let end = self.pos.checked_add(n).ok_or(Error::Overflow { what: "PVSV cursor" })?; let b = self.data.get(self.pos..end).ok_or_else(|| Error::InvalidPvs(format!("PVSV ends at {end:#x}, file is {} B", self.data.len())))?; self.pos = end; Ok(b) }
    fn align(&mut self, n: usize) { self.pos = (self.pos + n - 1) / n * n; }
    fn u32(&mut self) -> Result<u32, Error> { let b = self.bytes(4)?; Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]])) }
    fn f32(&mut self) -> Result<f32, Error> { let b = self.bytes(4)?; let v = f32::from_bits(u32::from_be_bytes([b[0], b[1], b[2], b[3]])); if !v.is_finite() { return Err(Error::InvalidPvs("non-finite PVSV float".into())); } Ok(v) }
    fn vec3(&mut self) -> Result<Vec3, Error> { Ok(Vec3::new(self.f32()?, self.f32()?, self.f32()?)) }
}

impl PvsvFile {
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        if data.len() < 80 || u32(data, 0)? != 0xBBDA_DD10 { return Err(Error::InvalidPvs("expected PVSV magic".into())); }
        let version = u32(data, 4)?;
        if version != 3 { return Err(Error::InvalidPvs(format!("unsupported PVSV version {version}"))); }
        let np = u32(data, 8)? as usize; let ni = u32(data, 12)? as usize; let ng = u32(data, 16)? as usize; let na = u32(data, 20)? as usize; let nb = u32(data, 24)? as usize;
        let mut c = Cursor::new(data, 80);
        let mut points = Vec::with_capacity(np); for _ in 0..np { points.push(c.vec3()?); }
        c.align(16);
        let mut indices = Vec::with_capacity(ni); for _ in 0..ni { indices.push(c.u32()?); }
        c.align(16);
        let read_records = |c: &mut Cursor<'_>, n: usize| -> Result<Vec<PvsvRecord>, Error> {
            let mut out = Vec::with_capacity(n);
            for _ in 0..n { out.push(PvsvRecord { point_count: c.u32()?, point_offset: c.u32()?, triangle_count: c.u32()?, index_offset: c.u32()?, min: c.vec3()?, max: c.vec3()?, hull: c.u32()? }); }
            c.align(16); Ok(out)
        };
        let portals = read_records(&mut c, na)?;
        let read_hulls = |c: &mut Cursor<'_>, n: usize| -> Result<Vec<ConvexHull>, Error> {
            let mut out = Vec::with_capacity(n);
            for _ in 0..n {
                let plane_count = c.u32()? as usize; let face_count = c.u32()? as usize; c.bytes(8)?;
                let mut planes = Vec::with_capacity(plane_count); for _ in 0..plane_count { planes.push(Plane { normal: c.vec3()?, distance: c.f32()? }); }
                let mut faces = Vec::with_capacity(face_count); for _ in 0..face_count { let b = c.bytes(6)?; faces.push([b[0], b[1], b[2], b[3], b[4], b[5]]); }
                c.align(16); out.push(ConvexHull { planes, faces });
            }
            Ok(out)
        };
        let portal_hulls = read_hulls(&mut c, na)?;
        let volumes = read_records(&mut c, nb)?;
        let volume_hulls = read_hulls(&mut c, nb)?;
        let mut groups = Vec::with_capacity(ng);
        for _ in 0..ng { groups.push(PvsvGroup { portal_count: c.u32()?, portal_offset: c.u32()?, portal_min: c.vec3()?, portal_max: c.vec3()?, volume_count: c.u32()?, volume_offset: c.u32()?, volume_min: c.vec3()?, volume_max: c.vec3()?, flags: c.u32()? }); }
        Ok(Self { version, points, indices, portals, portal_hulls, volumes, volume_hulls, groups })
    }
    pub fn contains_volume(&self, index: usize, point: Vec3) -> bool { self.volume_hulls.get(index).is_some_and(|h| h.planes.iter().copied().all(|p| p.inside(point))) }
    pub fn contains_portal(&self, index: usize, point: Vec3) -> bool { self.portal_hulls.get(index).is_some_and(|h| h.planes.iter().copied().all(|p| p.inside(point))) }
    pub fn volume_bounds(&self, index: usize) -> Option<(Vec3,Vec3)> { let r=self.volumes.get(index)?; Some((r.min,r.max)) }
    pub fn portal_bounds(&self, index: usize) -> Option<(Vec3,Vec3)> { let r=self.portals.get(index)?; Some((r.min,r.max)) }
    pub fn volume_count(&self) -> usize { self.volumes.len() }
    pub fn portal_count(&self) -> usize { self.portals.len() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nav_record_overlap_is_preserved() {
        let mut bytes = [0u8; 28]; bytes[4..8].copy_from_slice(&3u32.to_be_bytes()); bytes[12..16].copy_from_slice(&0x1122_3344u32.to_be_bytes());
        let r = NavRecord28 { bytes };
        assert_eq!(r.flags(), 3); assert_eq!(r.optional_ref_b(), 0x1122_3344); assert_eq!(r.list_count(), 0x3344);
    }

    #[test]
    fn malformed_pvsv_is_rejected() { assert!(PvsvFile::parse(&[0; 80]).is_err()); }
}
