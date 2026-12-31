// SPDX-License-Identifier: Apache-2.0
//! Stilwater city index and position-based chunk selection.
//!
//! The retail `.bbcity_xbox2` file is a big-endian resource.  The parts used
//! here are verified against `sr_city.bbcity_xbox2` and the research readers:
//!
//! | offset | size | meaning | confidence |
//! |---:|---:|---|---|
//! | `0x00` | 4 | magic `0xBBC17EEE` | verified in the shipped city file |
//! | `0x04` | 4 | format version (`0x21` for SR1 city data) | verified |
//! | `0x78` | 16 | city X/Z rectangle: `min_x, min_z, max_x, max_z` | verified by `make_arena.py` and the research reader |
//! | `0x94` | 4 | source descriptor/count field (`168` in the retail city) | verified as a field; its complete relationship to runtime descriptors is not |
//! | `0x1E0` | 12 | optional raw-game spawn position | verified by the city writer; zero in the retail city, so the default below is used |
//! | `0x3E8` | variable | aligned records: `u32 byte_length` followed by a NUL-terminated name | verified |
//! | `0x1400` | 16 per name | X/Z rectangle: `min_x, min_z, max_x, max_z` | verified by `classify.py` and direct inspection |
//!
//! Rectangles verified against the geometry (`examples/city_dump --geom`):
//! they are raw game space (the X-mirrored engine-space geometry of every
//! one of the 40 exterior chunks, mirrored back, has its centre inside its
//! rectangle; e.g. `sr_chunk09` geometry x 427..1695 vs rect 440..1601).
//! They are streaming regions, not tight bounds: typically 50-150 m larger
//! than the chunk's bulk geometry, and neighbouring rectangles overlap by
//! hundreds of metres.  Variant records (`sr_chunk02_church`, ...) repeat
//! their parent's rectangle exactly.  Retail: 206 name records (the last,
//! `sr_alwaysload01`, repeats the first), 160 with a rectangle: 40 exterior,
//! 5 highway, 115 variant.
//!
//! Exterior `b` chunks (`04b 07b 11b 30b 37b`) are additional neighbours,
//! not alternates: own rectangle, PEG, PVS and `_AL`, and they share only
//! their border strip with the base chunk (e.g. 14 % of `sr_chunk04b`'s
//! triangles are bit-identical to `sr_chunk04`, the same order as
//! ordinary neighbours `01`/`02` at 19 %).  `sr_hwyNN` chunks duplicate the
//! freeways of the exterior chunks (65 % of `sr_chunk01` is in `sr_hwy01`),
//! so a static city view streams exterior chunks only (guess: the game
//! uses the highway layer instead of some chunks while driving on them).
//!
//! The name table is read up to `0x1400`.  Its length includes the trailing
//! NUL and each record is padded to four bytes.  The rectangle table has one
//! entry for each name-table record.  Retail `sr_city` contains helper names
//! and `_AL` always-load names with an all-zero rectangle; those are not
//! position-streamed descriptors and are omitted from [`City::chunks`].
//!
//! The runtime notes describe a 44-byte descriptor (`+8` min xyz, `+20` max
//! xyz, `+32` name, `+40` flags).  That is the in-memory descriptor built by
//! the original loader, not the compact on-disk table above.  The on-disk city
//! file does not expose a per-name 3D Y interval in the verified table.  This
//! reader therefore preserves the source X/Z rectangle and uses an unbounded
//! Y interval for selection.  The `0x40` interior bit and the exterior-name
//! classification are explicit, useful loader-compatible inferences; they are
//! not claimed as independently verified file fields.
//!
//! Coordinates in this module are raw game coordinates: the original
//! left-handed, Y-up coordinate system.  `game_to_engine` applies the same
//! convention as `sr-formats::mesh`: mirror X once when handing positions to
//! the renderer.  Do not mirror the input to [`City::chunks_near`]; pass it a
//! raw game-space camera position.

use glam::Vec3;
use sr_formats::bytes::{ParseError, Reader};
use thiserror::Error;

const CITY_MAGIC: u32 = 0xBBC1_7EEE;
const CITY_VERSION: u32 = 0x21;
const HEADER_BOUNDS: usize = 0x78;
const HEADER_SOURCE_COUNT: usize = 0x94;
const SPAWN_OFFSET: usize = 0x1E0;
const NAME_TABLE: usize = 0x3E8;
const RECT_TABLE: usize = 0x1400;
const INTERIOR_FLAG: u32 = 0x40;
const DEFAULT_SPAWN: Vec3 = Vec3::new(-697.5, 70.0, 609.9);

/// Errors returned while reading a `.bbcity_xbox2` file.
#[derive(Debug, Error)]
pub enum Error {
    #[error("city data: {0}")]
    Parse(#[from] ParseError),
    #[error("city data: {0}")]
    Invalid(String),
}

/// A compact city index ready for position-based streaming.
#[derive(Clone, Debug)]
pub struct City {
    /// Position-streamed chunk descriptors in raw game coordinates.
    pub chunks: Vec<ChunkDesc>,
    /// The city X/Z bounds.  Y is unbounded because the verified city table
    /// stores a 2D rectangle rather than a 3D box.
    pub min: Vec3,
    pub max: Vec3,
    /// Optional spawn extracted from the file, or [`DEFAULT_SPAWN`] when the
    /// retail field is zero.  This remains in raw game coordinates.
    pub spawn: Vec3,
    /// `.bbcity` format version.
    pub version: u32,
    /// The source count field at file offset `0x94`.
    pub source_descriptor_count: u32,
    /// Every name-table record with its raw rectangle, in file order
    /// (including `_AL`, helper and zero-rectangle records).
    pub records: Vec<CityRecord>,
}

/// One raw record of the name/rectangle tables.
#[derive(Clone, Debug)]
pub struct CityRecord {
    pub name: String,
    /// `min_x, min_z, max_x, max_z` as stored (raw game space); all zero for
    /// records without a streaming rectangle.
    pub rect: [f32; 4],
}

/// What a positional city record is, by name (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChunkKind {
    /// `sr_chunkNN` / `sr_chunkNNb`: the normal exterior city.  All 40 are
    /// streamed together; the `b` chunks are additional neighbours with
    /// their own rectangle, PEG, PVS and `_AL` layer, not alternates.
    Exterior,
    /// `sr_hwyNN`: freeway layer.  Its triangles largely duplicate the
    /// freeways already inside the exterior chunks (e.g. 49 % of
    /// `sr_hwy01` is bit-identical to `sr_chunk01`), so it is not part of
    /// the default exterior set.
    Highway,
    /// Everything else with a rectangle: mission, interior, shop and
    /// cutscene variants (`sr_chunk02_church`, `sr_hwy04_apt`,
    /// `sr_finalcutscene_1`, ...).  They reuse their parent's rectangle.
    Variant,
}

/// One position-streamed city chunk.
#[derive(Clone, Debug)]
pub struct ChunkDesc {
    /// Pack entry stem, for example `sr_chunk12`; no extension.
    pub name: String,
    /// Raw game-space minimum corner.  Y is negative infinity for this
    /// compact 2D source table.
    pub min: Vec3,
    /// Raw game-space maximum corner.  Y is positive infinity for this
    /// compact 2D source table.
    pub max: Vec3,
    /// Loader-compatible flags.  `0x40` is inferred for variant descriptors.
    pub flags: u32,
    /// Whether this descriptor is a variant (interior/mission/cutscene).
    pub is_interior: bool,
    /// Classification by name.
    pub kind: ChunkKind,
    /// For variants: the exterior/highway chunk whose name is the prefix
    /// (`sr_chunk02_church` -> `sr_chunk02`).
    pub base: Option<String>,
    /// Name of the matching always-loaded distant layer (`<name>_AL`), when
    /// the city table lists one.
    pub distant: Option<String>,
}

impl ChunkDesc {
    /// The streaming rectangle in renderer space (X mirrored), Y unbounded.
    #[must_use]
    pub fn engine_bounds(&self) -> (Vec3, Vec3) {
        (
            Vec3::new(-self.max.x, self.min.y, self.min.z),
            Vec3::new(-self.min.x, self.max.y, self.max.z),
        )
    }
}

/// Convert a raw Saints Row game-space position to renderer space.
///
/// SR1 stores left-handed positions.  As in `sr-formats::mesh`, the renderer
/// convention is right-handed by mirroring X once; Y and Z are unchanged.
#[must_use]
pub fn game_to_engine(v: Vec3) -> Vec3 {
    Vec3::new(-v.x, v.y, v.z)
}

/// Parse the city index from an in-memory `.bbcity_xbox2` file.
pub fn parse_city(data: &[u8]) -> Result<City, Error> {
    let reader = Reader::new(data);
    let magic = reader.peek_u32(0)?;
    if magic != CITY_MAGIC {
        return Err(Error::Invalid(format!(
            "bad magic {magic:#010x} (expected {CITY_MAGIC:#010x})"
        )));
    }
    let version = reader.peek_u32(4)?;
    if version != CITY_VERSION {
        return Err(Error::Invalid(format!(
            "unsupported city version {version:#x} (expected {CITY_VERSION:#x})"
        )));
    }

    let source_descriptor_count = reader.peek_u32(HEADER_SOURCE_COUNT)?;
    let global = read_four_f32(&reader, HEADER_BOUNDS)?;
    validate_rect(global, "city bounds")?;
    let min = Vec3::new(global[0], f32::NEG_INFINITY, global[1]);
    let max = Vec3::new(global[2], f32::INFINITY, global[3]);

    let spawn_values = read_three_f32(&reader, SPAWN_OFFSET)?;
    let spawn =
        if spawn_values.iter().all(|v| v.is_finite()) && spawn_values.iter().any(|v| *v != 0.0) {
            Vec3::from_array(spawn_values)
        } else {
            DEFAULT_SPAWN
        };

    let names = read_names(data)?;
    let mut records = Vec::with_capacity(names.len());
    for (index, name) in names.iter().enumerate() {
        let off = RECT_TABLE + index * 16;
        let rect = if off + 16 <= data.len() { read_four_f32(&reader, off)? } else { [0.0; 4] };
        records.push(CityRecord { name: name.clone(), rect });
    }
    let mut chunks = Vec::new();
    for record in &records {
        let (name, rect) = (&record.name, record.rect);
        if rect.iter().all(|v| *v == 0.0) {
            // `_AL` entries and other helpers are present in the string table
            // but have no position-streaming rectangle.
            continue;
        }
        validate_rect(rect, name)?;
        let kind = classify(name);
        let is_interior = kind == ChunkKind::Variant;
        let flags = if is_interior { INTERIOR_FLAG } else { 0 };
        let al = format!("{name}_al");
        let distant = records
            .iter()
            .find(|r| r.name.eq_ignore_ascii_case(&al))
            .map(|r| r.name.clone());
        chunks.push(ChunkDesc {
            name: name.clone(),
            min: Vec3::new(rect[0], f32::NEG_INFINITY, rect[1]),
            max: Vec3::new(rect[2], f32::INFINITY, rect[3]),
            flags,
            is_interior,
            kind,
            base: None,
            distant,
        });
    }
    let parents: Vec<String> = chunks
        .iter()
        .filter(|c| c.kind != ChunkKind::Variant)
        .map(|c| c.name.to_ascii_lowercase())
        .collect();
    for c in chunks.iter_mut().filter(|c| c.kind == ChunkKind::Variant) {
        let lname = c.name.to_ascii_lowercase();
        c.base = parents
            .iter()
            .filter(|p| lname.len() > p.len() && lname.starts_with(p.as_str()) && lname.as_bytes()[p.len()] == b'_')
            .max_by_key(|p| p.len())
            .cloned();
    }

    if chunks.is_empty() {
        return Err(Error::Invalid(
            "city has no position-streamed chunks".into(),
        ));
    }

    Ok(City {
        chunks,
        min,
        max,
        spawn,
        version,
        source_descriptor_count,
        records,
    })
}

impl City {
    /// Return indices whose raw game-space X/Z boxes are within `radius` of
    /// `pos`.  This is an AABB distance test, so a chunk is selected when any
    /// part of its streaming rectangle reaches the camera radius.
    #[must_use]
    pub fn chunks_near(&self, pos: Vec3, radius: f32) -> Vec<usize> {
        if !radius.is_finite() || radius < 0.0 || !pos.is_finite() {
            return Vec::new();
        }
        let radius_sq = radius * radius;
        self.chunks
            .iter()
            .enumerate()
            .filter_map(|(index, chunk)| {
                (distance_sq_to_box(pos, chunk.min, chunk.max) <= radius_sq).then_some(index)
            })
            .collect()
    }

    /// Exterior chunks whose streaming rectangle is within `radius` of a raw
    /// game-space position, nearest first: `(index, distance)`.  Ties (the
    /// camera is inside several overlapping rectangles) are broken by the
    /// distance to the rectangle centre.
    #[must_use]
    pub fn exterior_near(&self, pos: Vec3, radius: f32) -> Vec<(usize, f32)> {
        let mut out: Vec<(usize, f32, f32)> = self
            .chunks_near(pos, radius)
            .into_iter()
            .filter(|&i| self.chunks[i].kind == ChunkKind::Exterior)
            .map(|i| {
                let c = &self.chunks[i];
                let d = distance_sq_to_box(pos, c.min, c.max).sqrt();
                let cx = (c.min.x + c.max.x) * 0.5;
                let cz = (c.min.z + c.max.z) * 0.5;
                let dc = ((pos.x - cx).powi(2) + (pos.z - cz).powi(2)).sqrt();
                (i, d, dc)
            })
            .collect();
        out.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)));
        out.into_iter().map(|(i, d, _)| (i, d)).collect()
    }

    /// Find a positional descriptor by name (case-insensitive).
    #[must_use]
    pub fn find(&self, name: &str) -> Option<&ChunkDesc> {
        self.chunks.iter().find(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// Iterate over exterior descriptors in source order.
    pub fn exterior_chunks(&self) -> impl Iterator<Item = &ChunkDesc> {
        self.chunks.iter().filter(|chunk| chunk.kind == ChunkKind::Exterior)
    }

    /// Return the default raw game-space camera position.
    #[must_use]
    pub fn spawn_point(&self) -> Vec3 {
        self.spawn
    }
}

fn read_names(data: &[u8]) -> Result<Vec<String>, Error> {
    let mut reader = Reader::at(data, NAME_TABLE);
    let mut names = Vec::new();
    while reader.pos < RECT_TABLE {
        let length = reader.u32()? as usize;
        if length == 0 {
            break;
        }
        if length > RECT_TABLE.saturating_sub(reader.pos) {
            return Err(Error::Invalid(format!(
                "name record at {:#x} exceeds name table",
                reader.pos.saturating_sub(4)
            )));
        }
        let raw = reader.bytes(length)?;
        let name = raw.strip_suffix(&[0]).unwrap_or(raw);
        if name.is_empty() {
            return Err(Error::Invalid("empty city name record".into()));
        }
        names.push(String::from_utf8_lossy(name).into_owned());
        reader.align(4);
    }
    if names.is_empty() {
        return Err(Error::Invalid("city name table is empty".into()));
    }
    Ok(names)
}

fn read_three_f32(reader: &Reader<'_>, offset: usize) -> Result<[f32; 3], Error> {
    Ok([
        reader.peek_f32(offset)?,
        reader.peek_f32(offset + 4)?,
        reader.peek_f32(offset + 8)?,
    ])
}

fn read_four_f32(reader: &Reader<'_>, offset: usize) -> Result<[f32; 4], Error> {
    Ok([
        reader.peek_f32(offset)?,
        reader.peek_f32(offset + 4)?,
        reader.peek_f32(offset + 8)?,
        reader.peek_f32(offset + 12)?,
    ])
}

fn validate_rect(rect: [f32; 4], label: &str) -> Result<(), Error> {
    if rect.iter().any(|v| !v.is_finite()) {
        return Err(Error::Invalid(format!(
            "{label} contains a non-finite value"
        )));
    }
    if rect[0] > rect[2] || rect[1] > rect[3] {
        return Err(Error::Invalid(format!("{label} has reversed bounds")));
    }
    Ok(())
}

fn classify(name: &str) -> ChunkKind {
    let lname = name.to_ascii_lowercase();
    let digits = |rest: &str| rest.len() == 2 && rest.bytes().all(|b| b.is_ascii_digit());
    if let Some(rest) = lname.strip_prefix("sr_chunk")
        && (digits(rest) || rest.strip_suffix('b').is_some_and(digits))
    {
        return ChunkKind::Exterior;
    }
    if lname.strip_prefix("sr_hwy").is_some_and(digits) {
        return ChunkKind::Highway;
    }
    ChunkKind::Variant
}

fn distance_sq_to_box(pos: Vec3, min: Vec3, max: Vec3) -> f32 {
    let dx = axis_distance(pos.x, min.x, max.x);
    let dy = axis_distance(pos.y, min.y, max.y);
    let dz = axis_distance(pos.z, min.z, max.z);
    dx * dx + dy * dy + dz * dz
}

fn axis_distance(value: f32, min: f32, max: f32) -> f32 {
    if value < min {
        min - value
    } else if value > max {
        value - max
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::{ChunkKind, classify, game_to_engine, parse_city};
    use glam::Vec3;
    use sr_formats::vpp::PackSet;

    /// A minimal city file: header, name table and rectangle table.
    fn synthetic(records: &[(&str, [f32; 4])]) -> Vec<u8> {
        let mut d = vec![0u8; 0x1400 + records.len() * 16];
        d[0..4].copy_from_slice(&0xBBC1_7EEEu32.to_be_bytes());
        d[4..8].copy_from_slice(&0x21u32.to_be_bytes());
        for (k, v) in [-2000.0f32, -3000.0, 2000.0, 3000.0].iter().enumerate() {
            d[0x78 + k * 4..0x7C + k * 4].copy_from_slice(&v.to_be_bytes());
        }
        let mut at = 0x3E8;
        for (i, (name, rect)) in records.iter().enumerate() {
            let len = name.len() + 1;
            d[at..at + 4].copy_from_slice(&(len as u32).to_be_bytes());
            d[at + 4..at + 4 + name.len()].copy_from_slice(name.as_bytes());
            at = (at + 4 + len + 3) & !3;
            for (k, v) in rect.iter().enumerate() {
                let o = 0x1400 + i * 16 + k * 4;
                d[o..o + 4].copy_from_slice(&v.to_be_bytes());
            }
        }
        d
    }

    #[test]
    fn classify_names() {
        assert_eq!(classify("sr_chunk01"), ChunkKind::Exterior);
        assert_eq!(classify("sr_chunk30b"), ChunkKind::Exterior);
        assert_eq!(classify("sr_chunk30b_cs"), ChunkKind::Variant);
        assert_eq!(classify("sr_chunk02_AL"), ChunkKind::Variant);
        assert_eq!(classify("sr_hwy03"), ChunkKind::Highway);
        assert_eq!(classify("sr_hwy04_apt"), ChunkKind::Variant);
        assert_eq!(classify("sr_finalcutscene_1"), ChunkKind::Variant);
    }

    #[test]
    fn synthetic_city_selection_order() {
        let data = synthetic(&[
            ("sr_alwaysload01", [0.0; 4]),
            ("sr_chunk01", [-100.0, -100.0, 100.0, 100.0]),
            ("sr_chunk01_AL", [0.0; 4]),
            ("sr_chunk01_church", [-100.0, -100.0, 100.0, 100.0]),
            ("sr_chunk02", [50.0, -50.0, 300.0, 50.0]),
            ("sr_chunk03", [1000.0, 1000.0, 1100.0, 1100.0]),
            ("sr_hwy01", [-100.0, -100.0, 100.0, 100.0]),
        ]);
        let city = parse_city(&data).expect("parse synthetic city");
        assert_eq!(city.records.len(), 7);
        assert_eq!(city.chunks.len(), 5);
        let c1 = city.find("sr_chunk01").unwrap();
        assert_eq!(c1.distant.as_deref(), Some("sr_chunk01_AL"));
        assert_eq!(city.find("sr_chunk01_church").unwrap().base.as_deref(), Some("sr_chunk01"));
        // Inside both 01 and 02: 02's centre (175, 0) is farther than 01's (0, 0).
        let near = city.exterior_near(Vec3::new(60.0, 0.0, 0.0), 500.0);
        let names: Vec<&str> = near.iter().map(|&(i, _)| city.chunks[i].name.as_str()).collect();
        assert_eq!(names, ["sr_chunk01", "sr_chunk02"]);
        // Y is ignored (2D rectangles).
        assert_eq!(city.exterior_near(Vec3::new(0.0, 5000.0, 0.0), 1.0).len(), 1);
        let far = city.exterior_near(Vec3::new(1050.0, 0.0, 900.0), 150.0);
        assert_eq!(far.len(), 1);
        assert!((far[0].1 - 100.0).abs() < 1e-3);
        let (lo, hi) = city.find("sr_chunk02").unwrap().engine_bounds();
        assert_eq!((lo.x, hi.x), (-300.0, -50.0));
        assert_eq!(game_to_engine(Vec3::new(1.0, 2.0, 3.0)), Vec3::new(-1.0, 2.0, 3.0));
    }

    #[test]
    fn bad_data_is_an_error() {
        assert!(parse_city(&[]).is_err());
        assert!(parse_city(&[0u8; 64]).is_err());
        let mut d = synthetic(&[("sr_chunk01", [1.0, 1.0, 0.0, 0.0])]);
        assert!(parse_city(&d).is_err(), "reversed rectangle");
        d.truncate(0x500);
        assert!(parse_city(&d).is_err());
    }

    #[test]
    fn city_chunk_names_exist_in_packfiles_when_available() {
        let Ok(pack_dir) = std::env::var("SR1_PACKFILES") else {
            return;
        };
        let packs = PackSet::open_dir(pack_dir).expect("open SR1 packfiles");
        let data = packs
            .read("sr_city.bbcity_xbox2")
            .expect("read sr_city.bbcity_xbox2");
        let city = parse_city(&data).expect("parse sr_city.bbcity_xbox2");
        let count = |k: ChunkKind| city.chunks.iter().filter(|c| c.kind == k).count();
        let missing: Vec<String> = city
            .chunks
            .iter()
            .filter_map(|chunk| {
                let filename = format!("{}.bbchunk_xbox2", chunk.name);
                (!packs.contains(&filename)).then_some(filename)
            })
            .collect();
        println!(
            "sr_city: {} records, {} positional chunks ({} exterior, {} highway, {} variant), source count {}",
            city.records.len(),
            city.chunks.len(),
            count(ChunkKind::Exterior),
            count(ChunkKind::Highway),
            count(ChunkKind::Variant),
            city.source_descriptor_count
        );
        assert!(missing.is_empty(), "missing city chunks: {missing:?}");
        assert_eq!(count(ChunkKind::Exterior), 40);
        assert_eq!(count(ChunkKind::Highway), 5);
        assert!(city.exterior_chunks().all(|c| c.distant.is_some()));
        assert!(
            city.chunks
                .iter()
                .filter(|c| c.kind == ChunkKind::Variant && c.name.starts_with("sr_chunk"))
                .all(|c| c.base.is_some())
        );
    }

    /// The rectangles are in raw game space and enclose the chunk geometry:
    /// the centre of each chunk's (engine-space, X-mirrored) geometry,
    /// mirrored back, lies inside its rectangle.  A subset keeps the test fast;
    /// `examples/city_dump --geom` checks every exterior chunk.
    #[test]
    fn rectangles_match_geometry_when_available() {
        let Ok(pack_dir) = std::env::var("SR1_PACKFILES") else {
            return;
        };
        let packs = PackSet::open_dir(pack_dir).expect("open SR1 packfiles");
        let city = parse_city(&packs.read("sr_city.bbcity_xbox2").expect("read city")).expect("parse city");
        for name in ["sr_chunk09", "sr_chunk30b", "sr_chunk37b"] {
            let desc = city.find(name).expect("descriptor");
            let data = packs.read(&format!("{name}.bbchunk_xbox2")).expect("read chunk");
            let mesh = sr_chunk::parse(&data).expect("parse chunk").merged();
            let n = mesh.positions.len().max(1) as f32;
            let sum = mesh.positions.iter().fold([0.0f32; 3], |a, p| [a[0] + p[0], a[1] + p[1], a[2] + p[2]]);
            let centre = game_to_engine(Vec3::new(sum[0] / n, sum[1] / n, sum[2] / n));
            println!("{name}: geometry centre (game) {centre:?}, rect x {}..{} z {}..{}", desc.min.x, desc.max.x, desc.min.z, desc.max.z);
            assert!(centre.x >= desc.min.x && centre.x <= desc.max.x, "{name} x");
            assert!(centre.z >= desc.min.z && centre.z <= desc.max.z, "{name} z");
        }
    }
}
