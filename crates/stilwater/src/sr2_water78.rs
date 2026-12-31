//! water78: SR2 water fixes (tss01 docks user bug s77: "water looks wrong + streaks on the water").
//!
//! 1. WATERAL78: the open sea sheet of a district (retail shader `sr2-water3_s`, e.g. sr2_chunk140_al: y -6, 96k m2 around the
//!    tss01 docks) exists ONLY in the `<stem>_al` chunk. sr2_map streams the full chunk INSTEAD of `_al` within 310 m, so near the
//!    player there was no water surface at all: the dark teal was the clear/fog colour and the green 'streaks' were the retail
//!    underwater kelp (weed01_lv.tga, y -14.6..-6.6) standing in the void (jobs 9760-9762). Now the `_al` chunk's Water draws are
//!    installed next to the near full chunk (render only, no collision), unless the full chunk has its own big water.
//! 2. WATERMAT78: SR2 water draws had no material -> SR1 city default whose maps (ds_water_n_01.tgn ...) have no `sr2:` key and are
//!    never loaded in SR2 (log 'water map ... not resident') -> flat normals, no reflection map. Now an SR2 material with the retail
//!    sr2: maps (retail bb-water1 slots in sr2_chunk140: [-, refgenericinside, ds_water_n_01, ds_water_n_02, cloud_n01, cloud_n02]).
//! Switches: STILWATER_WATERAL78 / STILWATER_WATERMAT78 (=0 old).
use sr_render::{DrawKind, GpuMesh, MeshData, Renderer, WaterMaterial};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

fn flag(name: &str, default: bool) -> bool {
    std::env::var(name).map_or(default, |v| { let v = v.trim(); if v.is_empty() { default } else { v != "0" } })
}
/// water78: STILWATER_WATERAL78=0 = old (no sea surface near the player, the `_al` water is dropped with the LOD).
pub fn al_on() -> bool { static V: OnceLock<bool> = OnceLock::new(); *V.get_or_init(|| flag("STILWATER_WATERAL78", true) /* default ON after 9763/9764 shots */) }
/// water78: STILWATER_WATERMAT78=0 = old (SR1 default water material, maps never resident in SR2).
pub fn mat_on() -> bool { static V: OnceLock<bool> = OnceLock::new(); *V.get_or_init(|| flag("STILWATER_WATERMAT78", true) /* default ON after 9763/9764 shots */) }

/// water78: STILWATER_WAVEK78=0 = old (wave_killer_gradient helper strips drawn as a grey slab at y 0 over canals/shores).
pub fn wavek_on() -> bool { static V: OnceLock<bool> = OnceLock::new(); *V.get_or_init(|| flag("STILWATER_WAVEK78", true)) }

/// Water area (m2) of each installed FULL chunk (stem -> area), so the `_al` sea is not doubled where the full chunk has its own.
fn full() -> &'static Mutex<HashMap<String, f32>> { static M: OnceLock<Mutex<HashMap<String, f32>>> = OnceLock::new(); M.get_or_init(Default::default) }

fn water_area(mesh: &MeshData) -> f32 {
    let mut a = 0.0;
    for d in mesh.draws.iter().filter(|d| d.kind == DrawKind::Water) {
        let r = d.first_index as usize..(d.first_index + d.index_count) as usize;
        for t in mesh.indices.get(r).unwrap_or(&[]).chunks_exact(3) {
            let p = |i: u32| glam::Vec3::from(mesh.positions.get(i as usize).copied().unwrap_or([0.0; 3]));
            a += (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).length() * 0.5;
        }
    }
    a
}

/// Called by sr2_map install for every chunk (only full, non-_al chunks are noted).
pub fn note_full(name: &str, mesh: &MeshData) {
    if !al_on() || name.ends_with("_al") || name.contains('~') { return; }
    if let Ok(mut m) = full().lock() { m.insert(name.to_string(), water_area(mesh)); }
}

/// Key of the `_al` water companion in sr2_map's mesh table.
pub fn key(stem: &str) -> String { format!("{stem}_al~water78") }

/// Uploads only the Water draws of `<stem>_al` (None = no water there / full chunk already has >= 2000 m2 of water (GUESSED limit)).
pub fn al_water(renderer: &mut Renderer, stem: &str, chunk: crate::sr2_chunk::CityChunk) -> Option<GpuMesh> {
    let own = full().lock().ok().and_then(|m| m.get(stem).copied()).unwrap_or(0.0);
    if own >= 2000.0 { log::info!("water78: {stem} has its own water ({own:.0} m2), _al water not added"); return None; }
    let mut mesh = chunk.mesh;
    mesh.draws.retain(|d| d.kind == DrawKind::Water);
    if mesh.draws.is_empty() { return None; }
    let area = water_area(&mesh);
    let (mut lo, mut hi) = (glam::Vec3::splat(f32::MAX), glam::Vec3::splat(f32::MIN));
    for d in &mesh.draws { for i in mesh.indices.get(d.first_index as usize..(d.first_index + d.index_count) as usize).unwrap_or(&[]) { let v = glam::Vec3::from(mesh.positions[*i as usize]); lo = lo.min(v); hi = hi.max(v); } }
    let _t = crate::sr2_assets::world_textures(renderer, &mesh, stem, &chunk.colors);
    let g = renderer.upload_mesh(&mesh)?;
    log::info!("water78: {stem}_al water next to the full chunk: {} draws {area:.0} m2 bounds {lo:.0}..{hi:.0}", mesh.draws.len());
    Some(g)
}

/// SR2 water material (retail sr2: maps). `slots` = the material's texture slot keys; `consts_a`/`consts_b` its constant ranges.
/// Retail bb-water1 in SR2: slot 1 = reflection, 2..5 = normal maps A..D. sr2-water3_s (the sea: GPU wave simulation, packed
/// constants all 0 in the chunk) -> the same retail maps. Constant meaning is NOT named in the SR2 fxo (PS_packed_const_N):
/// colours below are the sr2_chunk140 bb-water1 b[8..12] / b[12..16] values used as Volume_Fog day / night = GUESSED.
pub fn material(bb_water1: bool, slots: &[Option<String>], consts_a: &[f32], consts_b: &[f32]) -> WaterMaterial {
    let mut w = WaterMaterial::default();
    let k = |n: &str| Some(format!("sr2:{n}"));
    w.normal_maps = [k("ds_water_n_01.tgn"), k("ds_water_n_02.tgn"), k("cloud_n01.tgn"), k("cloud_n02.tgn")];
    w.reflection = k("refgenericinside.tga");
    if bb_water1 {
        for i in 0..4 { if let Some(Some(n)) = slots.get(2 + i) && n.ends_with(".tgn") { w.normal_maps[i] = Some(n.clone()); } }
        if let Some(Some(n)) = slots.get(1) && !n.ends_with(".tgn") { w.reflection = Some(n.clone()); }
    }
    let b = |i: usize| consts_b.get(i).copied().filter(|v| v.is_finite() && *v > 0.0);
    // GUESSED SR2 harbour palette (retail sr2_chunk140 bb-water1 constants); sea material has none -> same values.
    let day = [b(8).unwrap_or(0.341), b(9).unwrap_or(0.392), b(10).unwrap_or(0.373)];
    let night = [b(12).unwrap_or(0.290), b(13).unwrap_or(0.306), b(14).unwrap_or(0.255)];
    w.fog_day = [day[0], day[1], day[2], 1.0];
    w.fog_night = [night[0], night[1], night[2], 1.0];
    if bb_water1 && !consts_a.is_empty() {
        // small pools / fountains keep the mesh UV path (tiling < 50); a[0..2] GUESSED = TilingU/V
        if let (Some(u), Some(v)) = (consts_a.first().copied().filter(|v| *v > 0.0), consts_a.get(1).copied().filter(|v| *v > 0.0)) && u < 50.0 { w.tiling = [u, v]; }
    }
    w
}

/// Texture keys of the water materials of `mesh` (loaded by sr2_assets::world_textures).
pub fn texture_names(mesh: &MeshData) -> Vec<String> {
    let mut v: Vec<String> = mesh.draws.iter().filter_map(|d| d.water.as_deref()).flat_map(|w| w.textures().cloned().collect::<Vec<_>>()).collect();
    v.sort(); v.dedup(); v
}
