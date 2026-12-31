// SPDX-License-Identifier: Apache-2.0
use crate::collision::{decode_mesh_collisions, Aabb, Collision};
use crate::error::{PropError, Result};
use crate::math::{engine_transform, Transform};
use crate::tables::{LevelObjectDef, PickupParams, PropTables};
use crate::scene::{build_static_collision, CollisionScene};
use crate::tail::{parse_spawns900, retain_sections, Placement900, RawTailSection};
use sr_chunk::layout::{self, Layout};
use sr_tables::TableSet;
use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

const MOVED_MOVER_FLAG: u32 = 0x4000;

#[derive(Clone, Debug, Default)]
pub struct MeshRef {
    pub chunk_mesh: Option<usize>,
    pub chunk_instance: Option<usize>,
    pub asset_name: Option<String>,
    pub object_name: String,
}

impl MeshRef {
    pub fn from_name(chunk_mesh: Option<usize>, chunk_instance: Option<usize>, name: &str) -> Self {
        let asset_name = [".smesh", ".smesh_xbox2", ".mesh", ".mesh_xbox2", ".v28"]
            .iter().any(|ext| name.to_ascii_lowercase().ends_with(ext)).then(|| name.to_owned());
        Self { chunk_mesh, chunk_instance, asset_name, object_name: name.to_owned() }
    }
    pub fn is_external_asset(&self) -> bool { self.asset_name.is_some() }
}

#[derive(Clone, Debug)]
pub struct MoverRecord {
    pub id: u32,
    pub position: [f32; 3],
    pub rotation: [[f32; 3]; 3],
    pub scale: f32,
    pub flags: u32,
    pub raw: [u8; 96],
}

impl MoverRecord {
    pub fn transform(&self) -> Transform { engine_transform(self.position, self.rotation, self.scale) }
}

#[derive(Clone, Debug)]
pub struct MoverRuntime {
    pub physics_index: i32,
    pub handle: i32,
    pub table_index: i32,
    pub active: bool,
    pub raw: [u8; 20],
}

#[derive(Clone, Debug)]
pub enum PropKind { Static, Breakable, Movable, Mover, Pickup, StaticGeometry }

#[derive(Clone, Debug)]
pub enum PropParams {
    None,
    Object(Arc<LevelObjectDef>),
    Pickup(PickupParams),
    Mover(MoverParams),
}

impl Default for PropParams { fn default() -> Self { Self::None } }

#[derive(Clone, Debug, Default)]
pub struct MoverParams {
    pub record_index: usize,
    pub object_id: u32,
    pub raw_blob: Arc<[u8]>,
    pub hkcm: Option<Arc<[u8]>>,
    pub object_match_is_verified: bool,
}

#[derive(Clone, Debug)]
pub struct PropInstance {
    pub mesh: MeshRef,
    pub transform: Transform,
    pub collision: Collision,
    pub kind: PropKind,
    pub params: PropParams,
    pub name: String,
    pub source_flags: u32,
    pub source_index: usize,
}

#[derive(Clone, Debug)]
pub struct PropSet {
    pub chunk_name: String,
    pub instances: Vec<PropInstance>,
    pub movers: Vec<MoverRecord>,
    pub mover_runtime: Vec<MoverRuntime>,
    pub mover_blob: Arc<[u8]>,
    pub hkcm: Option<Arc<[u8]>>,
    pub tail_sections: Vec<RawTailSection>,
    pub spawns900: Vec<Placement900>,
    pub mesh_collisions: Vec<Arc<crate::MeshCollision>>,
    pub static_collision: CollisionScene,
}

impl Default for PropSet {
    fn default() -> Self {
        Self {
            chunk_name: String::new(),
            instances: Vec::new(),
            movers: Vec::new(),
            mover_runtime: Vec::new(),
            mover_blob: Arc::from(Vec::<u8>::new().into_boxed_slice()),
            hkcm: None,
            tail_sections: Vec::new(),
            spawns900: Vec::new(),
            mesh_collisions: Vec::new(),
            static_collision: CollisionScene::default(),
        }
    }
}

impl PropSet {
    /// The requested high-level API.  `tables` is a lazily-loaded workspace
    /// table set; missing optional tables result in conservative `None` params.
    pub fn for_chunk(chunk: &[u8], tables: &TableSet) -> Result<Vec<PropInstance>> {
        let props = PropTables::from_table_set(tables).map_err(|e| PropError::Table(e.to_string()))?;
        Ok(Self::parse_with_tables(chunk, &props)?.instances)
    }

    pub fn parse(chunk: &[u8], tables: &PropTables) -> Result<Self> { Self::parse_with_tables(chunk, tables) }

    fn parse_with_tables(data: &[u8], tables: &PropTables) -> Result<Self> {
        let layout = guarded("chunk front layout", || Ok(layout::walk(data)?))?;
        let parsed = guarded("chunk geometry", || Ok(sr_chunk::parse(data)?))?;
        let mesh_collisions = guarded("MOPP collision", || Ok(decode_mesh_collisions(data, &layout)?))?;
        let (sections, tail_end) = guarded("chunk tail", || Ok(sr_chunk::tail::walk(data, &layout)?))?;
        if tail_end != data.len() { return Err(PropError::Invalid(format!("chunk tail ended at {tail_end:#x}, file is {:#x}", data.len()))); }
        let mover_section = sections.iter().find(|s| s.name == "movers404");
        let (movers, mover_blob) = if let Some(section) = mover_section {
            parse_movers(data, section.start, section.end)?
        } else {
            (Vec::new(), Arc::from(Vec::<u8>::new().into_boxed_slice()))
        };
        let mover_runtime = movers.iter().map(|_| MoverRuntime { physics_index: -1, handle: -1, table_index: -1, active: true, raw: [0; 20] }).collect();
        let hkcm = sections.iter().find(|s| s.name == "block556").and_then(|s| data.get(s.start..s.end)).map(|b| Arc::from(b.to_vec().into_boxed_slice()));
        let tail_sections = retain_sections(data, &sections)?;
        let spawns900 = sections.iter().find(|s| s.name == "spawns900").map(|s| parse_spawns900(data, s)).transpose()?.unwrap_or_default();
        let static_collision = build_static_collision(&parsed, &layout, &mesh_collisions);
        let mut out = Self { chunk_name: parsed.name.clone(), instances: Vec::new(), movers, mover_runtime, mover_blob, hkcm, tail_sections, spawns900, mesh_collisions, static_collision, };
        build_instances(&mut out, data, &layout, &parsed, tables)?;
        Ok(out)
    }

    pub fn counts_by_kind(&self) -> [usize; 6] {
        let mut c = [0; 6];
        for p in &self.instances { c[match p.kind { PropKind::Static => 0, PropKind::Breakable => 1, PropKind::Movable => 2, PropKind::Mover => 3, PropKind::Pickup => 4, PropKind::StaticGeometry => 5 }] += 1; }
        c
    }
}

fn guarded<T>(what: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|_| PropError::Invalid(format!("{what} panicked while validating malformed bytes")))?
}

fn read_u32(data: &[u8], at: usize) -> Result<u32> {
    let end = at.checked_add(4).ok_or_else(|| PropError::Invalid(format!("u32 offset overflow at {at:#x}")))?;
    data.get(at..end).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| PropError::Invalid(format!("u32 at {at:#x}")))
}
fn read_i32(data: &[u8], at: usize) -> Result<i32> { Ok(read_u32(data, at)? as i32) }
fn read_f32(data: &[u8], at: usize) -> Result<f32> { Ok(f32::from_bits(read_u32(data, at)?)) }
fn read_vec3(data: &[u8], at: usize) -> Result<[f32; 3]> { Ok([read_f32(data, at)?, read_f32(data, at + 4)?, read_f32(data, at + 8)?]) }

fn parse_movers(data: &[u8], start: usize, end: usize) -> Result<(Vec<MoverRecord>, Arc<[u8]>)> {
    let n = read_u32(data, start)? as usize;
    if n > (end.saturating_sub(start + 4)) / 96 { return Err(PropError::Invalid(format!("mover count {n} exceeds section"))); }
    let records_at = start + 4;
    let bytes_end = records_at.checked_add(n * 96).ok_or_else(|| PropError::Invalid("mover records overflow".into()))?;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let at = records_at + i * 96;
        let raw: [u8; 96] = data.get(at..at + 96).ok_or_else(|| PropError::Invalid("mover record outside section".into()))?.try_into().map_err(|_| PropError::Invalid("mover raw record".into()))?;
        let position = read_vec3(data, at + 12)?;
        let mut rotation = [[0.0; 3]; 3];
        for r in 0..3 { for c in 0..3 { rotation[r][c] = read_f32(data, at + 24 + (r * 3 + c) * 4)?; } }
        let scale = read_f32(data, at + 60)?;
        let scale = if scale.is_finite() && scale.abs() > f32::EPSILON { scale } else { 1.0 };
        out.push(MoverRecord { id: read_u32(data, at + 8)?, position, rotation, scale, flags: read_u32(data, at + 88)?, raw });
    }
    let blob_size = if bytes_end + 4 <= end { read_u32(data, bytes_end)? as usize } else { 0 };
    let blob_at = bytes_end.saturating_add(4);
    let blob_end = blob_at.checked_add(blob_size).ok_or_else(|| PropError::Invalid("mover blob overflow".into()))?;
    let blob = data.get(blob_at..blob_end.min(end)).unwrap_or(&[]).to_vec();
    Ok((out, Arc::from(blob.into_boxed_slice())))
}

fn local_bounds(layout: &Layout, mesh: usize) -> Option<Aabb> {
    let m = layout.meshes.get(mesh)?;
    Some(Aabb { min: [-m.bbox_max[0], m.bbox_min[1], m.bbox_min[2]], max: [-m.bbox_min[0], m.bbox_max[1], m.bbox_max[2]] })
}

fn matrix_for_instance(parsed: &sr_chunk::Chunk, index: usize) -> Option<Transform> {
    let i = parsed.instances.get(index)?;
    let mut rotation = [[0.0; 3]; 3];
    rotation.copy_from_slice(&i.rotation);
    Some(engine_transform(i.position, rotation, 1.0))
}

fn collision_for(mesh_collisions: &[Arc<crate::MeshCollision>], layout: &Layout, mesh: Option<usize>) -> Collision {
    let Some(mesh) = mesh else { return Collision::None };
    if let Some(c) = mesh_collisions.get(mesh) { if !c.triangles.is_empty() { return Collision::Mesh(c.clone()); } }
    local_bounds(layout, mesh).map(Collision::Bounds).unwrap_or_default()
}

fn build_instances(out: &mut PropSet, data: &[u8], layout: &Layout, parsed: &sr_chunk::Chunk, tables: &PropTables) -> Result<()> {
    let mut referenced = HashSet::new();
    let mut moved_object_indices = Vec::new();
    for (i, object) in parsed.objects.iter().enumerate() {
        if let Some(instance) = object.instance { referenced.insert(instance); if object.flags & MOVED_MOVER_FLAG != 0 { moved_object_indices.push((i, instance)); } }
    }
    let mut mover_used_objects = HashSet::new();
    for (mover_index, mover) in out.movers.iter().enumerate() {
        let matched = moved_object_indices.iter().enumerate().find(|(candidate, (object, _))| !mover_used_objects.contains(object) && (raw_static_id(data, layout, *object).is_some_and(|id| id == mover.id) || *candidate == mover_index));
        let (object_index, instance_index, name, flags) = matched.map(|(_, &(object, instance))| { mover_used_objects.insert(object); let o = &parsed.objects[object]; (Some(object), Some(instance), o.name.clone(), o.flags) }).unwrap_or((None, None, format!("mover_{:08x}", mover.id), 0));
        let mesh_index = instance_index.and_then(|i| parsed.instances.get(i).map(|x| x.mesh));
        let transform = mover.transform();
        let collision = collision_for(&out.mesh_collisions, layout, mesh_index);
        let params = PropParams::Mover(MoverParams { record_index: mover_index, object_id: mover.id, raw_blob: out.mover_blob.clone(), hkcm: out.hkcm.clone(), object_match_is_verified: object_index.is_some() });
        out.instances.push(PropInstance { mesh: MeshRef::from_name(mesh_index, instance_index, &name), transform, collision, kind: PropKind::Mover, params, name, source_flags: flags | mover.flags, source_index: mover_index });
    }
    for (object_index, object) in parsed.objects.iter().enumerate() {
        if moved_object_indices.iter().any(|(i, _)| *i == object_index && mover_used_objects.contains(i)) { continue; }
        let Some(instance_index) = object.instance else { continue };
        let Some(instance) = parsed.instances.get(instance_index) else { continue };
        let transform = matrix_for_instance(parsed, instance_index).unwrap_or_default();
        let def = tables.level_object(&object.name);
        let pickup = PickupParams::classify(&object.name);
        let (kind, params) = if let Some(p) = pickup { (PropKind::Pickup, PropParams::Pickup(p)) }
            else if let Some(def) = def.clone() { (if def.movable_by_humans { PropKind::Movable } else { PropKind::Breakable }, PropParams::Object(def)) }
            else { (PropKind::Static, PropParams::None) };
        out.instances.push(PropInstance { mesh: MeshRef::from_name(Some(instance.mesh), Some(instance_index), &object.name), transform, collision: collision_for(&out.mesh_collisions, layout, Some(instance.mesh)), kind, params, name: object.name.clone(), source_flags: object.flags, source_index: object_index });
    }
    for (instance_index, instance) in parsed.instances.iter().enumerate() {
        if referenced.contains(&instance_index) { continue; }
        let name = format!("chunk_instance_{instance_index}");
        out.instances.push(PropInstance { mesh: MeshRef::from_name(Some(instance.mesh), Some(instance_index), &name), transform: matrix_for_instance(parsed, instance_index).unwrap_or_default(), collision: collision_for(&out.mesh_collisions, layout, Some(instance.mesh)), kind: PropKind::StaticGeometry, params: PropParams::None, name, source_flags: instance.flags, source_index: instance_index });
    }
    Ok(())
}

fn raw_static_id(data: &[u8], layout: &Layout, object_index: usize) -> Option<u32> {
    let at = layout.static_records.get(object_index)?.at;
    [64usize, 68, 72].iter().find_map(|off| read_u32(data, at + off).ok())
}

/// Parse an external version-28 `.smesh_xbox2`/`.v28` asset when the caller has
/// obtained its bytes through `sr-formats::vpp::PackSet`.
pub fn parse_external_mesh(data: &[u8]) -> std::result::Result<sr_formats::mesh::Sr1Mesh, String> {
    sr_formats::mesh::parse(data)
}

