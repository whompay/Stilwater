// SPDX-License-Identifier: Apache-2.0
//! Saints Row (Xbox 360) version-28 mesh decoder (`.smesh_xbox2`, `.cmesh_xbox2`).
//!
//! Layout, as found in the shipped files:
//! - Header: magic 0x424BD00D, u16 version 28, u16 texture count at 0x0C, u16 tag
//!   count at 0x0E, bounding sphere (center at 0x14, radius at 0x20).
//! - Texture name table after `texture count` runtime pointers.
//! - Material block: u16 material count, 0x10 bytes of header, 0x38-byte material
//!   records (shader hash, material id, u16 flags + u16 texture count, ...), then per
//!   material a texture slot table of 12-byte entries (parameter hash, u32 texture
//!   index, u16 slot, u16 0) interleaved with constant blocks.
//! - One record per LOD: 8-byte surfaces (u32 first index, u16 index count, u16
//!   material), u16 ?, u16 0, two runtime pointers, then u16 vertex count, u16 index
//!   count, u16 stride, u16 attribute count, u16 UV set count.
//! - GPU data at a 4 KiB boundary: for each LOD a big-endian u16 triangle strip, then
//!   its vertices, each buffer 32-byte aligned. Vertices start with a float3 position;
//!   UV set 0 is two signed 16-bit values in 1/1024 units (V is not flipped; values
//!   outside 0..1 wrap).

pub const MESH_MAGIC: u32 = 0x424B_D00D;

/// Texture parameter hashes that name the base colour map (standard, skin, hair).
const DIFFUSE_SLOT_HASHES: [u32; 3] = [0x69b4_8f91, 0x12cb_5c0b, 0x3a86_3498];

fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        data.get(offset..offset + 2)?.try_into().ok()?,
    ))
}
fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(
        data.get(offset..offset + 4)?.try_into().ok()?,
    ))
}
fn f32_at(data: &[u8], offset: usize) -> Option<f32> {
    u32_at(data, offset).map(f32::from_bits)
}
fn align(value: usize, alignment: usize) -> usize {
    (value + alignment - 1) & !(alignment - 1)
}

#[derive(Clone, Debug)]
pub struct Surface {
    pub first_index: u32,
    pub index_count: u32,
    pub material: u16,
}

#[derive(Clone, Debug)]
pub struct Lod {
    pub vertex_count: usize,
    pub index_count: usize,
    pub stride: usize,
    pub attributes: u16,
    pub uv_sets: u16,
    pub surfaces: Vec<Surface>,
    pub index_offset: usize,
    pub vertex_offset: usize,
    pub uv_offset: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Material {
    pub shader: u32,
    #[allow(dead_code)]
    pub id: u32,
    /// (parameter hash, texture name index)
    pub textures: Vec<(u32, usize)>,
    /// Colour multiplier from the material constants (clothing colour variants
    /// use grey textures tinted by this), white when the material has none.
    pub tint: [f32; 4],
    /// Every shader constant: (parameter hash, values).
    pub constants: Vec<(u32, [f32; 4])>,
}

#[derive(Clone, Debug)]
pub struct Sr1Mesh {
    pub version: u16,
    #[allow(dead_code)]
    pub center: [f32; 3],
    #[allow(dead_code)]
    pub radius: f32,
    pub texture_names: Vec<String>,
    pub materials: Vec<Material>,
    pub lods: Vec<Lod>,
    /// Vehicle files: each record is a separate part (body, doors, wheels...) in
    /// its own local space, not a level of detail.
    pub parts: bool,
}

/// How a material is drawn, with the texture names it needs.
#[derive(Clone, Debug)]
pub enum MaterialPlan {
    /// A colour texture (or none) multiplied by the material tint.
    Standard { diffuse: Option<String> },
    /// Hair cards: grey strand texture tinted by the hair colour, alpha from the
    /// opacity texture's brightness.
    Hair {
        grain: Option<String>,
        opacity: Option<String>,
        colour: [f32; 3],
    },
    /// Windows and glasses: see-through tinted glass, no colour texture.
    Glass { colour: [f32; 4] },
    /// Vehicle paint: the paint colour is picked at runtime; a neutral paint with
    /// the model's dirt map on top.
    Paint { dirt: Option<String> },
}

const HAIR_GRAIN: u32 = 0x3a86_3498;
const HAIR_OPACITY: u32 = 0xa5c4_7ddb;
const HAIR_COLOUR: u32 = 0x760a_4fb1;
const HAIR_SHEEN: u32 = 0xa064_f3c9;
const GLASS_SHADER: u32 = 0xfcae_7df7;
const GLASS_COLOUR: u32 = 0x5bdf_abb1;
const PAINT_SHADER: u32 = 0xee1b_d219;
const PAINT_DIRT: u32 = 0x94b4_90e8;
/// Texture parameters that never hold the base colour (normal, specular, detail,
/// decal and environment maps).
const NON_COLOUR_SLOTS: [u32; 9] = [
    0x2808_eb90,
    0xe848_c9ca,
    0x473c_3d1a,
    0x6a59_04cf,
    0xcf3a_18b6,
    0xc596_a112,
    0x5c9f_f0a8,
    0x80ab_3f75,
    0x8918_b5e6,
];

impl Sr1Mesh {
    fn slot_texture(&self, material: &Material, hash: u32) -> Option<String> {
        material
            .textures
            .iter()
            .find(|(slot, _)| *slot == hash)
            .and_then(|(_, index)| self.texture_names.get(*index))
            .filter(|name| !is_placeholder(name))
            .cloned()
    }

    fn constant(material: &Material, hash: u32) -> Option<[f32; 4]> {
        material
            .constants
            .iter()
            .find(|(h, _)| *h == hash)
            .map(|(_, v)| *v)
    }

    /// The base colour texture name of a material, if it has one.
    pub fn diffuse_texture(&self, material: usize) -> Option<&str> {
        let material = self.materials.get(material)?;
        let usable = |(_, index): &&(u32, usize)| {
            self.texture_names
                .get(*index)
                .is_some_and(|name| !is_placeholder(name))
        };
        let (_, index) = material
            .textures
            .iter()
            .filter(usable)
            .find(|(hash, _)| DIFFUSE_SLOT_HASHES.contains(hash))
            .or_else(|| {
                material
                    .textures
                    .iter()
                    .filter(usable)
                    .find(|(hash, index)| {
                        !NON_COLOUR_SLOTS.contains(hash)
                            && *hash != HAIR_OPACITY
                            && !self.texture_names[*index]
                                .to_ascii_lowercase()
                                .ends_with(".tgn")
                    })
            })?;
        self.texture_names.get(*index).map(String::as_str)
    }

    pub fn material_plan(&self, index: usize) -> MaterialPlan {
        let Some(material) = self.materials.get(index) else {
            return MaterialPlan::Standard { diffuse: None };
        };
        if material
            .textures
            .iter()
            .any(|(hash, _)| *hash == HAIR_GRAIN)
        {
            let base = Self::constant(material, HAIR_COLOUR).unwrap_or([0.22, 0.17, 0.12, 1.0]);
            let sheen = Self::constant(material, HAIR_SHEEN).unwrap_or([0.0; 4]);
            let colour = [0, 1, 2].map(|c| (base[c] + 0.25 * sheen[c]).min(1.0));
            return MaterialPlan::Hair {
                grain: self.slot_texture(material, HAIR_GRAIN),
                opacity: self.slot_texture(material, HAIR_OPACITY),
                colour,
            };
        }
        if material.shader == GLASS_SHADER {
            let tint = Self::constant(material, GLASS_COLOUR).unwrap_or([0.38, 0.45, 0.54, 1.0]);
            return MaterialPlan::Glass {
                colour: [tint[0] * 0.35, tint[1] * 0.35, tint[2] * 0.35, 0.55],
            };
        }
        if material.shader == PAINT_SHADER {
            return MaterialPlan::Paint {
                dirt: self.slot_texture(material, PAINT_DIRT),
            };
        }
        MaterialPlan::Standard {
            diffuse: self.diffuse_texture(index).map(str::to_owned),
        }
    }
}

/// Engine placeholder textures ("missing.tga", "missing-alpha.tga", ...).
fn is_placeholder(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("missing")
}

fn texture_names(data: &[u8]) -> Option<(Vec<String>, usize)> {
    let count = u16_at(data, 0x0c)? as usize;
    if count > 512 {
        return None;
    }
    let mut cursor = align(0x40 + count * 4, 16);
    if data.get(cursor) == Some(&0) {
        cursor += 1;
    }
    let mut names = Vec::with_capacity(count);
    for _ in 0..count {
        let rest = data.get(cursor..)?;
        let length = rest.iter().position(|b| *b == 0)?;
        names.push(String::from_utf8_lossy(&rest[..length]).into_owned());
        cursor += length + 1;
    }
    Some((names, cursor))
}

fn hash_like(value: u32) -> bool {
    (value & 0xffff) >= 0x100 && (value >> 16) >= 0x100 && value != 0x3f80_0000
}

fn materials_at(data: &[u8], texture_count: usize, offset: usize) -> Option<Vec<Material>> {
    let count = u16_at(data, offset)? as usize;
    if !(1..=256).contains(&count) {
        return None;
    }
    let headers = offset + 0x10;
    let mut materials = Vec::with_capacity(count);
    let mut slot_counts = Vec::with_capacity(count);
    for index in 0..count {
        let base = headers + index * 0x38;
        data.get(base..base + 0x38)?;
        let slots = (u32_at(data, base + 8)? & 0xffff) as usize;
        if slots > 32 {
            return None;
        }
        materials.push(Material {
            shader: u32_at(data, base)?,
            id: u32_at(data, base + 4)?,
            textures: Vec::new(),
            tint: [1.0; 4],
            constants: Vec::new(),
        });
        slot_counts.push(slots);
    }
    let mut cursor = align(headers + count * 0x38, 16);
    let mut table_ends = Vec::with_capacity(count);
    for (material, slots) in materials.iter_mut().zip(slot_counts) {
        if slots == 0 {
            table_ends.push(None);
            continue;
        }
        let mut search = cursor;
        loop {
            if search + slots * 12 > data.len() || search - cursor > 0x10000 {
                return None;
            }
            let mut entries = Vec::with_capacity(slots);
            let mut last_slot = -1_i32;
            for k in 0..slots {
                let entry = search + k * 12;
                let hash = u32_at(data, entry)?;
                let texture = u32_at(data, entry + 4)? as usize;
                let slot = u16_at(data, entry + 8)? as i32;
                let pad = u16_at(data, entry + 10)?;
                if (k == 0 && slot != 0)
                    || slot <= last_slot
                    || slot > 15
                    || pad != 0
                    || texture >= texture_count
                    || !hash_like(hash)
                {
                    entries.clear();
                    break;
                }
                last_slot = slot;
                entries.push((hash, texture));
            }
            if entries.len() == slots {
                material.textures = entries;
                cursor = search + slots * 12;
                table_ends.push(Some((search, cursor)));
                break;
            }
            search += 4;
        }
    }
    // Constants follow each texture table: 24-byte records of parameter hash,
    // u16 index, u16 0 and four floats.
    let starts: Vec<usize> = table_ends
        .iter()
        .flatten()
        .map(|(start, _)| *start)
        .collect();
    for (material, range) in materials.iter_mut().zip(&table_ends) {
        let Some((start, end)) = *range else { continue };
        let stop = starts
            .iter()
            .copied()
            .filter(|&other| other > start)
            .min()
            .unwrap_or(end + 0x1000)
            .min(data.len());
        let mut offset = end;
        while offset + 24 <= stop {
            let hash = u32_at(data, offset)?;
            let index = u16_at(data, offset + 4)?;
            let zero = u16_at(data, offset + 6)?;
            let values = [
                f32_at(data, offset + 8)?,
                f32_at(data, offset + 12)?,
                f32_at(data, offset + 16)?,
                f32_at(data, offset + 20)?,
            ];
            if hash_like(hash)
                && zero == 0
                && index < 0x400
                && values.iter().all(|v| v.is_finite() && v.abs() < 1e5)
            {
                material.constants.push((hash, values));
                if hash == TINT_HASH && values[..3].iter().all(|v| (0.0..=4.0).contains(v)) {
                    material.tint = [values[0], values[1], values[2], 1.0];
                }
                offset += 24;
            } else {
                offset += 4;
            }
        }
    }
    Some(materials)
}

/// Material constant holding the base colour tint.
const TINT_HASH: u32 = 0x03e0_b860;

fn parse_materials(data: &[u8], names_end: usize, texture_count: usize) -> Vec<Material> {
    let start = align(names_end, 16);
    let end = data.len().min(start + 0x4000);
    (start..end)
        .step_by(16)
        .find_map(|offset| materials_at(data, texture_count, offset))
        .unwrap_or_default()
}

fn lod_surfaces(data: &[u8], record: usize, index_count: usize) -> Option<Vec<Surface>> {
    // The surface list ends right before the record, or 8 bytes before it when a
    // single surface is padded to 16 bytes.
    for end in [record - 12, record - 20] {
        if end != record - 12 && data.get(end..end + 8)? != [0; 8] {
            continue;
        }
        for count in 1..=64 {
            let Some(start) = end.checked_sub(8 * count) else {
                break;
            };
            if start < 0x40 {
                break;
            }
            let mut surfaces = Vec::with_capacity(count);
            let mut position = 0_u32;
            let mut valid = true;
            for index in 0..count {
                let entry = start + index * 8;
                let first = u32_at(data, entry)?;
                let length = u16_at(data, entry + 4)? as u32;
                let material = u16_at(data, entry + 6)?;
                if first != position || length == 0 || material > 255 {
                    valid = false;
                    break;
                }
                position += length;
                surfaces.push(Surface {
                    first_index: first,
                    index_count: length,
                    material,
                });
            }
            if valid && position as usize == index_count {
                return Some(surfaces);
            }
        }
    }
    None
}

fn find_lods(data: &[u8], scan_limit: usize) -> Vec<Lod> {
    let mut lods = Vec::new();
    let end = data.len().min(scan_limit).saturating_sub(12);
    let mut offset = 0x40;
    while offset < end {
        let fields = (
            u16_at(data, offset),
            u16_at(data, offset + 2),
            u16_at(data, offset + 4),
            u16_at(data, offset + 6),
            u16_at(data, offset + 8),
            u16_at(data, offset - 10),
            u16_at(data, offset - 12),
        );
        if let (
            Some(vc),
            Some(ic),
            Some(stride),
            Some(attributes),
            Some(uv),
            Some(zero),
            Some(pre),
        ) = fields
        {
            let (vc, ic, stride) = (vc as usize, ic as usize, stride as usize);
            if vc >= 3
                && ic >= 3
                && (12..=80).contains(&stride)
                && stride % 4 == 0
                && attributes <= 7
                && uv <= 4
                && zero == 0
                && pre > 0
                && pre < 0x8000
                && let Some(surfaces) = lod_surfaces(data, offset, ic)
            {
                lods.push(Lod {
                    vertex_count: vc,
                    index_count: ic,
                    stride,
                    attributes,
                    uv_sets: uv,
                    surfaces,
                    // Record position until the buffers are placed.
                    index_offset: offset,
                    vertex_offset: 0,
                    uv_offset: 0,
                });
            }
        }
        offset += 2;
    }
    lods
}

fn place_buffers(
    data: &[u8],
    lods: &mut [Lod],
    start: usize,
    center: [f32; 3],
    radius: f32,
) -> bool {
    let mut cursor = start;
    let limit = radius.abs() * 2.0 + 0.01;
    for lod in lods.iter_mut() {
        let index_offset = cursor;
        cursor = align(cursor + lod.index_count * 2, 32);
        let vertex_offset = cursor;
        cursor = align(cursor + lod.vertex_count * lod.stride, 32);
        if cursor > data.len() {
            return false;
        }
        for index in 0..lod.index_count {
            match u16_at(data, index_offset + index * 2) {
                Some(value) if (value as usize) < lod.vertex_count => {}
                _ => return false,
            }
        }
        let step = (lod.vertex_count / 16).max(1);
        for vertex in (0..lod.vertex_count).step_by(step) {
            let base = vertex_offset + vertex * lod.stride;
            for (axis, expected) in center.iter().enumerate() {
                let Some(value) = f32_at(data, base + axis * 4) else {
                    return false;
                };
                if !value.is_finite() || (value - expected).abs() > limit {
                    return false;
                }
            }
        }
        lod.index_offset = index_offset;
        lod.vertex_offset = vertex_offset;
    }
    true
}

/// Picks the dword holding UV set 0: the one whose two signed 16-bit halves stay in
/// a texture-coordinate range and vary between vertices (normals and tangents are
/// packed values that span the full range, constant colours don't vary).
fn detect_uv_offset(data: &[u8], lod: &Lod) -> usize {
    // The record's attribute count is the number of dwords after the fixed part
    // (position, normal, tangent and, on skinned meshes, bone weights/indices);
    // UV set 0 is the first of them.
    let fixed = lod.stride as isize - 4 * lod.attributes as isize;
    if lod.attributes > 0 && fixed >= 12 {
        return fixed as usize;
    }
    let samples = lod.vertex_count.clamp(1, 400);
    let mut best = (f32::MIN, 12.min(lod.stride.saturating_sub(4)));
    let mut offset = 16;
    while offset + 4 <= lod.stride {
        let mut in_range = 0;
        let mut distinct = std::collections::HashSet::new();
        for vertex in 0..samples {
            let base = lod.vertex_offset + vertex * lod.stride + offset;
            let (Some(u), Some(v)) = (u16_at(data, base), u16_at(data, base + 2)) else {
                continue;
            };
            let (u, v) = (u as i16, v as i16);
            if u.unsigned_abs() < 8192 && v.unsigned_abs() < 8192 {
                in_range += 1;
            }
            distinct.insert((u, v));
        }
        let score = in_range as f32 / samples as f32
            * (distinct.len() as f32 / (0.05 * samples as f32 + 1.0)).min(1.0);
        if score > best.0 + 0.02 {
            best = (score, offset);
        }
        offset += 4;
    }
    best.1
}

pub fn parse(data: &[u8]) -> Result<Sr1Mesh, String> {
    if data.len() < 0x40 || u32_at(data, 0) != Some(MESH_MAGIC) {
        return Err("Not a version-28 mesh".to_owned());
    }
    let version = u16_at(data, 4).unwrap_or(0);
    let center = [
        f32_at(data, 0x14).unwrap_or(0.0),
        f32_at(data, 0x18).unwrap_or(0.0),
        f32_at(data, 0x1c).unwrap_or(0.0),
    ];
    let radius = f32_at(data, 0x20).unwrap_or(1.0);
    let (texture_names, names_end) =
        texture_names(data).ok_or_else(|| "Unreadable texture name table".to_owned())?;
    let materials = parse_materials(data, names_end, texture_names.len());
    let mut lods = find_lods(data, 0x80000);
    if lods.is_empty() {
        return Err("No render geometry records found".to_owned());
    }
    let placed = (0x1000..data.len())
        .step_by(0x1000)
        .any(|start| place_buffers(data, &mut lods, start, center, radius));
    if !placed {
        return Err("Geometry buffers could not be located".to_owned());
    }
    for lod in &mut lods {
        lod.uv_offset = detect_uv_offset(data, lod);
    }
    Ok(Sr1Mesh {
        version,
        center,
        radius,
        texture_names,
        materials,
        lods,
        parts: false,
    })
}

/// Places one record's buffers by searching forward from the record for a valid
/// strip followed by plausible vertices (vehicle parts keep their data right after
/// their own record).
fn place_forward(data: &[u8], lod: &mut Lod) -> bool {
    let record = lod.index_offset;
    let start = align(record, 32);
    let end = data.len().min(record + 0x80000);
    let mut offset = start;
    while offset + lod.index_count * 2 <= end {
        let first = u16_at(data, offset).unwrap_or(u16::MAX) as usize;
        if first < lod.vertex_count {
            let mut valid = true;
            for index in 0..lod.index_count {
                if u16_at(data, offset + index * 2).unwrap_or(u16::MAX) as usize >= lod.vertex_count
                {
                    valid = false;
                    break;
                }
            }
            let vertex_offset = align(offset + lod.index_count * 2, 32);
            if valid && vertex_offset + lod.vertex_count * lod.stride <= data.len() {
                let mut plausible = true;
                let mut non_zero = 0;
                let step = (lod.vertex_count / 16).max(1);
                for vertex in (0..lod.vertex_count).step_by(step) {
                    let base = vertex_offset + vertex * lod.stride;
                    let mut any = false;
                    for axis in 0..3 {
                        let value = f32_at(data, base + axis * 4).unwrap_or(f32::NAN);
                        if !value.is_finite()
                            || value.abs() > 1000.0
                            || (value != 0.0 && value.abs() < 1e-20)
                        {
                            plausible = false;
                        }
                        any |= value != 0.0;
                    }
                    if any {
                        non_zero += 1;
                    }
                }
                if plausible && non_zero > 2 {
                    lod.index_offset = offset;
                    lod.vertex_offset = vertex_offset;
                    return true;
                }
            }
        }
        offset += 32;
    }
    false
}

/// Vehicle files (`.car_xbox2`): a header of section offsets (texture count and
/// name pointer table at 0x2C/0x30, material block at 0x34, mesh at 0x3C), then a
/// mesh whose records are separate parts, each followed by its own buffers.
pub fn parse_car(data: &[u8]) -> Result<Sr1Mesh, String> {
    let base = u32_at(data, 0x3c).ok_or("Truncated vehicle file")? as usize;
    if u32_at(data, base) != Some(MESH_MAGIC) {
        return Err("Vehicle file has no mesh where expected".to_owned());
    }
    let texture_count = u32_at(data, 0x2c).unwrap_or(0) as usize;
    let table = u32_at(data, 0x30).unwrap_or(0) as usize;
    let material_block = u32_at(data, 0x34).unwrap_or(0) as usize;
    if texture_count > 1024 {
        return Err("Implausible vehicle texture count".to_owned());
    }
    let mut texture_names = Vec::with_capacity(texture_count);
    for index in 0..texture_count {
        let name_offset =
            u32_at(data, table + index * 4).ok_or("Truncated texture table")? as usize;
        let rest = data.get(name_offset..).ok_or("Bad texture name offset")?;
        let length = rest.iter().position(|b| *b == 0).unwrap_or(0);
        texture_names.push(String::from_utf8_lossy(&rest[..length]).into_owned());
    }
    let materials = materials_at(data, texture_count, material_block).unwrap_or_default();
    let mesh = &data[base..];
    let mut lods = find_lods(mesh, mesh.len());
    lods.retain_mut(|lod| place_forward(mesh, lod));
    if lods.is_empty() {
        return Err("No vehicle parts found".to_owned());
    }
    for lod in &mut lods {
        lod.uv_offset = detect_uv_offset(mesh, lod);
        lod.index_offset += base;
        lod.vertex_offset += base;
    }
    Ok(Sr1Mesh {
        version: u16_at(data, base + 4).unwrap_or(0),
        center: [0.0; 3],
        radius: 1.0,
        texture_names,
        materials,
        lods,
        parts: true,
    })
}

/// GPU-ready geometry of one LOD: positions and UVs per vertex, triangle-list
/// indices, and one draw range per surface.
pub struct LodGeometry {
    pub positions: Vec<[f32; 3]>,
    /// Smooth normals: face normals averaged over all vertices at the same
    /// position (so UV seams don't show as creases).
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    /// (first index, index count, material)
    pub draws: Vec<(u32, u32, u16)>,
    pub min: [f32; 3],
    pub max: [f32; 3],
}

fn smooth_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    use std::collections::HashMap;
    let key = |p: &[f32; 3]| {
        (
            (p[0] * 10000.0).round() as i64,
            (p[1] * 10000.0).round() as i64,
            (p[2] * 10000.0).round() as i64,
        )
    };
    let mut groups: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let group_of: Vec<usize> = positions
        .iter()
        .map(|p| {
            let next = groups.len();
            *groups.entry(key(p)).or_insert(next)
        })
        .collect();
    let mut sums = vec![[0.0_f32; 3]; groups.len()];
    for triangle in indices.as_chunks::<3>().0 {
        let [a, b, c] = [
            triangle[0] as usize,
            triangle[1] as usize,
            triangle[2] as usize,
        ];
        let (pa, pb, pc) = (positions[a], positions[b], positions[c]);
        let e1 = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
        let e2 = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
        // Area-weighted face normal.
        let n = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        for vertex in [a, b, c] {
            let sum = &mut sums[group_of[vertex]];
            // Strips flip winding every other triangle and meshes are two-sided in
            // the viewer, so align each face normal with what is already there.
            let sign = if sum[0] * n[0] + sum[1] * n[1] + sum[2] * n[2] < 0.0 {
                -1.0
            } else {
                1.0
            };
            for axis in 0..3 {
                sum[axis] += n[axis] * sign;
            }
        }
    }
    group_of
        .iter()
        .map(|&group| {
            let n = sums[group];
            let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if length > 0.0 {
                [n[0] / length, n[1] / length, n[2] / length]
            } else {
                [0.0, 1.0, 0.0]
            }
        })
        .collect()
}

pub fn lod_geometry(data: &[u8], lod: &Lod) -> LodGeometry {
    let mut positions = Vec::with_capacity(lod.vertex_count);
    let mut uvs = Vec::with_capacity(lod.vertex_count);
    let mut min = [f32::MAX; 3];
    let mut max = [f32::MIN; 3];
    for vertex in 0..lod.vertex_count {
        let base = lod.vertex_offset + vertex * lod.stride;
        // The game is left-handed: mirror X so the model isn't shown mirrored.
        let position = [
            -f32_at(data, base).unwrap_or(0.0),
            f32_at(data, base + 4).unwrap_or(0.0),
            f32_at(data, base + 8).unwrap_or(0.0),
        ];
        for axis in 0..3 {
            min[axis] = min[axis].min(position[axis]);
            max[axis] = max[axis].max(position[axis]);
        }
        positions.push(position);
        let u = u16_at(data, base + lod.uv_offset).unwrap_or(0) as i16;
        let v = u16_at(data, base + lod.uv_offset + 2).unwrap_or(0) as i16;
        uvs.push([u as f32 / 1024.0, v as f32 / 1024.0]);
    }
    let strip: Vec<u32> = (0..lod.index_count)
        .map(|index| u16_at(data, lod.index_offset + index * 2).unwrap_or(0) as u32)
        .collect();
    let mut indices = Vec::with_capacity(lod.index_count * 3);
    let mut draws = Vec::with_capacity(lod.surfaces.len());
    for surface in &lod.surfaces {
        let first = indices.len() as u32;
        let start = surface.first_index as usize;
        let end = (start + surface.index_count as usize).min(strip.len());
        for position in start..end.saturating_sub(2) {
            let (a, b, c) = (strip[position], strip[position + 1], strip[position + 2]);
            if a == b || b == c || a == c {
                continue;
            }
            if (position - start).is_multiple_of(2) {
                indices.extend_from_slice(&[a, b, c]);
            } else {
                indices.extend_from_slice(&[a, c, b]);
            }
        }
        draws.push((first, indices.len() as u32 - first, surface.material));
    }
    if positions.is_empty() {
        min = [0.0; 3];
        max = [0.0; 3];
    }
    let normals = smooth_normals(&positions, &indices);
    LodGeometry {
        positions,
        normals,
        uvs,
        indices,
        draws,
        min,
        max,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parse_samples() {
        let Ok(dir) = std::env::var("SR1_SAMPLES") else {
            return;
        };
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            if !name.ends_with("mesh_xbox2") {
                continue;
            }
            let data = std::fs::read(&path).unwrap();
            let mesh = super::parse(&data).unwrap();
            let lod = &mesh.lods[0];
            let geometry = super::lod_geometry(&data, lod);
            println!(
                "{name}: lods {} vc {} tris {} surfaces {} uv+{} materials {} diffuse {:?}",
                mesh.lods.len(),
                lod.vertex_count,
                geometry.indices.len() / 3,
                lod.surfaces.len(),
                lod.uv_offset,
                mesh.materials.len(),
                (0..mesh.materials.len())
                    .map(|m| mesh.diffuse_texture(m))
                    .collect::<Vec<_>>()
            );
        }
    }
}

#[cfg(test)]
mod dbg {
    #[test]
    fn dump_consts() {
        let Ok(file) = std::env::var("SR1_FILE") else {
            return;
        };
        let data = std::fs::read(&file).unwrap();
        let mesh = super::parse(&data).unwrap();
        for (i, m) in mesh.materials.iter().enumerate() {
            println!(
                "mat {i} shader {:08x} tex {:?}",
                m.shader,
                m.textures
                    .iter()
                    .map(|(h, t)| format!("{h:08x}:{}", mesh.texture_names[*t]))
                    .collect::<Vec<_>>()
            );
            for (h, v) in &m.constants {
                println!("    {h:08x} {v:?}");
            }
        }
    }
}
