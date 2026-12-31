// SPDX-License-Identifier: Apache-2.0
//! SpeedTrees placed by the chunk (`sr_props::tree_placements`, the `movers404`
//! tail section), baked into the chunk's render mesh like its other instances.
//!
//! Models: `sr_tree::parse` of `<source>.spt_xbox2` (preload_lower.vpp), about one
//! unit tall, scaled by the placement (median 11 m). Textures: `<tree>.peg_xbox2`
//! (`<tree>_bark.tga`, `<tree>.tga` leaf atlas).
//! - Branches: position, branch axis, normal, binormal; no UVs in the file:
//!   generated (u around the axis, v along it) on `<tree>_bark.tga`.
//! - Fronds: strips of 3-vertex rows, no UVs: u across, v along each frond.
//! - Leaves: cards (4 vertices at the card centre + corner index into the
//!   48-entry corner table, see sr-tree), baked as two crossed quads per card.
//!   Leaf-map -> atlas rectangle is GUESSED (left half of the atlas, top/bottom).
//! - Lower leaf LODs skipped. Both draws are two-sided cut-outs.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use glam::{Mat3, Vec3};
use sr_render::{AlphaMode, DrawKind, DrawRange, MeshData};

use crate::assets::{Assets, lower, stem};

/// One tree model in local engine space (X mirrored), ready to instance.
struct TreeModel {
    peg: String,
    bark: String,
    leaf: String,
    /// Per draw: [bark, foliage (leaf cards + fronds, leaf atlas)].
    parts: [Part; 2],
}

type Cache = Mutex<HashMap<u32, Option<Arc<TreeModel>>>>;

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Tree hash -> `.spt_xbox2` file name, from the asset names.
fn spt_names(assets: &Assets) -> &'static HashMap<u32, String> {
    static NAMES: OnceLock<HashMap<u32, String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        assets
            .names()
            .into_iter()
            .filter(|n| lower(n).ends_with(".spt_xbox2"))
            .map(|n| (sr_props::tree_hash(&format!("{}.spt", stem(&lower(&n)))), n))
            .collect()
    })
}

/// traffic124 TRUNK124 (#104): drawn trunk radius per unit of placement scale for tree `hash` = median distance of the
/// branch-mesh vertices 0.5..1.5 m above the base from the trunk axis, at scale 20 (census job render12 12702: black_gum
/// 0.022-0.023, live_oak 0.054-0.061, blue_spruce 0.007-0.009, apple 0.015-0.019 - VERIFIED mesh data). None = no model.
pub(crate) fn trunk_ratio124(assets: &Assets, hash: u32) -> Option<f32> {
    static R: OnceLock<Mutex<HashMap<u32, Option<f32>>>> = OnceLock::new();
    let r = R.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(v) = r.lock().ok()?.get(&hash) { return *v; }
    let v = model(assets, hash).and_then(|m| {
        const S: f32 = 20.0;
        let w: Vec<Vec3> = m.parts[0].0.iter().map(|v| *v * S).collect();
        let base = w.iter().map(|v| v.y).fold(f32::MAX, f32::min);
        let mut d: Vec<f32> = w.iter().filter(|v| v.y > base + 0.5 && v.y < base + 1.5).map(|v| glam::Vec2::new(v.x, v.z).length()).collect();
        if d.len() < 3 { return None; }
        d.sort_by(|a, b| a.total_cmp(b));
        Some(d[d.len() / 2] / S)
    });
    if let Ok(mut g) = r.lock() { g.insert(hash, v); }
    v
}

fn model(assets: &Assets, hash: u32) -> Option<Arc<TreeModel>> {
    if let Some(m) = cache().lock().ok()?.get(&hash) {
        return m.clone();
    }
    let built = spt_names(assets).get(&hash).and_then(|name| match build_model(assets, name) {
        Ok(m) => Some(Arc::new(m)),
        Err(e) => {
            log::warn!("tree {name}: {e}");
            None
        }
    });
    cache().lock().ok()?.insert(hash, built.clone());
    built
}

fn build_model(assets: &Assets, name: &str) -> Result<TreeModel, String> {
    let data = assets.read(name).map_err(|e| e.to_string())?;
    let tree = sr_tree::parse(&data).map_err(|e| e.to_string())?;
    let peg = format!("{}.peg_xbox2", lower(&tree.tree_name));
    let mut parts: [Part; 2] = Default::default();
    for m in &tree.meshes {
        match m.kind {
            sr_tree::MeshKind::Branches => bark(&mut parts[0], m),
            sr_tree::MeshKind::Fronds => fronds(&mut parts[1], m),
            sr_tree::MeshKind::Leaves => leaves(&mut parts[1], m, &tree.leaf_corners),
            // Lower leaf LODs (bigger, fewer cards): the full set is drawn.
            sr_tree::MeshKind::LeafLod => {}
        }
    }
    let all_finite = parts.iter().all(|p| p.0.iter().all(|v| v.is_finite() && v.abs().max_element() < 100.0));
    if !all_finite {
        return Err("non-finite or huge vertices".into());
    }
    Ok(TreeModel { peg, bark: tree.bark_texture, leaf: tree.leaf_texture, parts })
}

/// (positions, normals, uvs, triangle list) of one draw, model space X-mirrored.
type Part = (Vec<Vec3>, Vec<Vec3>, Vec<[f32; 2]>, Vec<u32>);

fn mirror(v: Vec3) -> Vec3 {
    Vec3::new(-v.x, v.y, v.z)
}

/// Bark tiles around a branch, and along it per model unit (the 64x256 bark
/// texture is 4x as tall as wide; a ~0.28-unit trunk base, scaled ~25x,
/// needs several tiles around to keep the bark detailed). GUESSED.
const BARK_U_TILES: f32 = 3.0;
const BARK_V_PER_UNIT: f32 = BARK_U_TILES * 0.9;

/// Branch vertices: position, branch axis, normal, binormal (no UVs in the
/// file). UVs: u = angle around the axis, v = distance along it.
fn bark(out: &mut Part, m: &sr_tree::TreeMesh) {
    let base = out.0.len() as u32;
    for v in &m.vertices {
        let axis = mirror(v.normal).normalize_or(Vec3::Y);
        let n = mirror(Vec3::new(v.extra[0], v.extra[1], v.extra[2])).normalize_or(Vec3::Y);
        let p = mirror(v.position);
        let reference = if axis.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
        let e1 = (reference - axis * reference.dot(axis)).normalize_or(Vec3::X);
        let e2 = axis.cross(e1);
        let angle = n.dot(e2).atan2(n.dot(e1));
        out.0.push(p);
        out.1.push(n);
        out.2.push([(angle / std::f32::consts::TAU + 0.5) * BARK_U_TILES, p.dot(axis) * BARK_V_PER_UNIT]);
    }
    push_tris(out, base, m.vertices.len() as u32, &m.indices);
}

/// Leaf-atlas rectangle of a leaf map: the atlas' left half holds the leaf
/// cluster images, top and bottom (right half: impostor images). Which of
/// the 4 map indices uses which is GUESSED (even -> top, odd -> bottom).
fn leaf_rect(map: usize) -> ([f32; 2], [f32; 2]) {
    ([0.0, if map % 2 == 0 { 0.0 } else { 0.5 }], [0.5, 0.5])
}

/// Fronds: strip rows of 3 vertices across the frond, rows along it (the
/// wind weight `extra[2]` grows towards the tip and resets at a new frond).
/// No UVs in the file: u across, v along, on a leaf cluster image.
fn fronds(out: &mut Part, m: &sr_tree::TreeMesh) {
    let base = out.0.len() as u32;
    let rows = m.vertices.len() / 3;
    let mut starts = vec![0usize];
    for r in 1..rows {
        if m.vertices[r * 3].extra[2] < m.vertices[(r - 1) * 3].extra[2] - 1e-4 {
            starts.push(r);
        }
    }
    starts.push(rows);
    let (o, sz) = leaf_rect(0);
    for f in starts.windows(2) {
        let n_rows = (f[1] - f[0]).max(2);
        for r in f[0]..f[1] {
            let t = (r - f[0]) as f32 / (n_rows - 1) as f32;
            for c in 0..3 {
                let v = &m.vertices[r * 3 + c];
                out.0.push(mirror(v.position));
                out.1.push(mirror(v.normal).normalize_or(Vec3::Y));
                out.2.push([o[0] + sz[0] * (c as f32 * 0.5), o[1] + sz[1] * (1.0 - t)]);
            }
        }
    }
    // Leftover vertices (count not a multiple of 3): keep indices valid.
    for v in &m.vertices[rows * 3..] {
        out.0.push(mirror(v.position));
        out.1.push(Vec3::Y);
        out.2.push(o);
    }
    push_tris(out, base, m.vertices.len() as u32, &m.indices);
}

/// Leaf cards: 4 vertices per card at its centre, corner `extra[3]` into the
/// 48-entry corner table, size factor `extra[4]`, leaf map `extra[5]`. The
/// game turns the cards to the camera in its vertex shader; baked into a
/// static mesh, each card becomes two crossed quads.
fn leaves(out: &mut Part, m: &sr_tree::TreeMesh, corners: &[Vec3]) {
    const CORNER_UV: [[f32; 2]; 4] = [[1.0, 0.0], [0.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
    for q in m.vertices.chunks_exact(4) {
        let c0 = q[0].extra[3] as usize & !3;
        if c0 + 3 >= corners.len() {
            continue;
        }
        let centre = mirror(q[0].position);
        let n = mirror(q[0].normal).normalize_or(Vec3::Y);
        // look20: leaf cards are camera-facing in the game (always front faces); baked as crossed
        // quads half of them are back faces and the shader flipped their outward normal inwards ->
        // black foliage. Length-2 normal = "keep this normal on back faces" (shader.wgsl surface_normal).
        // STILWATER_LOOK20_TREE=0 restores the old flip.
        let n = if look20_tree() { n * 2.0 } else { n };
        let size = if q[0].extra[4] > 0.0 { q[0].extra[4] } else { 1.0 };
        let (o, sz) = leaf_rect(q[0].extra[5] as usize);
        for cross in 0..2 {
            let base = out.0.len() as u32;
            for (k, uv) in CORNER_UV.iter().enumerate() {
                let off = mirror(corners[c0 + k]) * size;
                let off = if cross == 0 { off } else { Vec3::new(off.z, off.y, -off.x) };
                out.0.push(centre + off);
                out.1.push(n);
                out.2.push([o[0] + sz[0] * uv[0], o[1] + sz[1] * uv[1]]);
            }
            out.3.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
}

/// look20: leaf-card lighting fix on by default (STILWATER_LOOK20_TREE=0 = old path).
fn look20_tree() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LOOK20_TREE").as_deref() != Ok("0"))
}

/// Triangle list (sr-tree already converted strips) offset by `base`.
fn push_tris(out: &mut Part, base: u32, n: u32, idx: &[u32]) {
    for t in idx.chunks_exact(3) {
        if t.iter().all(|&i| i < n) && t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
            out.3.extend_from_slice(&[base + t[0], base + t[1], base + t[2]]);
        }
    }
}

/// tree107 (USER SR1 #7, s107): world trees whose trunk overlaps cutscene actors' authored spots, from the census
/// test tree107_cutscene_census over every SR1 cutscene (5255 actor spots): ONLY this one. black_gum_1 in the
/// church yard (sr_chunk02, trunk r 0.74 m): tss01_scene01 puts the player 0.56 m and CS_sntb 0.45 m from its
/// centre (= inside the trunk), vk07_scene01 King/Killa 0.9-1.1 m. Retail cannot draw it there in those scenes
/// (mechanism unknown, GUESSED: the scene's $Cutscene area box clears it), so it is not drawn while a cutscene
/// plays; gameplay keeps it. (hash, engine position).
const CS_TREES107: &[(u32, [f32; 3])] = &[(0xC294_2C93, [733.96, -3.90, 97.91])];

/// tree107: STILWATER_TREE107=0 = old (the tree is drawn in cutscenes too).
pub fn tree107_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TREE107").as_deref() != Ok("0"))
}

/// tree107: this placement is on the cutscene hide list.
pub fn cs_hidden107(p: &sr_props::TreePlacement) -> bool {
    let pos = p.transform.matrix.w_axis.truncate();
    tree107_on() && CS_TREES107.iter().any(|(h, q)| *h == p.tree && Vec3::from_array(*q).distance(pos) < 0.5)
}

/// Append the chunk's trees to its mesh (one bark and one foliage draw per tree
/// type); adds the tree PEGs to `preferred`. Returns the number of trees placed.
pub fn append(assets: &Assets, data: &[u8], mesh: &mut MeshData, preferred: &mut Vec<String>) -> usize {
    append_where(assets, data, mesh, preferred, |_| true)
}

/// tree107: like `append`, only the placements for which `keep` is true.
pub fn append_where(assets: &Assets, data: &[u8], mesh: &mut MeshData, preferred: &mut Vec<String>, keep: impl Fn(&sr_props::TreePlacement) -> bool) -> usize {
    let placements = match sr_props::tree_placements(data) {
        Ok(p) => p,
        Err(e) => {
            log::debug!("{}: no tree placements ({e})", mesh.name);
            return 0;
        }
    };
    let has_layers = !mesh.uvs1.is_empty();
    // texture name -> world-space triangle list over appended vertices
    let mut groups: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    let mut placed = 0;
    for p in placements.iter().filter(|p| keep(p)) {
        let Some(m) = model(assets, p.tree) else { continue };
        if !preferred.contains(&m.peg) {
            preferred.push(m.peg.clone());
        }
        let xf = p.transform.matrix;
        let nm = Mat3::from_mat4(xf).inverse().transpose();
        for (part, tex) in m.parts.iter().zip([&m.bark, &m.leaf]) {
            if part.3.is_empty() {
                continue;
            }
            let base = mesh.positions.len() as u32;
            for ((v, n), uv) in part.0.iter().zip(&part.1).zip(&part.2) {
                mesh.positions.push(xf.transform_point3(*v).to_array());
                let keep = if n.length() > 1.5 { 2.0 } else { 1.0 }; // look20: leaf no-flip marker survives
                mesh.normals.push(((nm * *n).normalize_or(Vec3::Y) * keep).to_array());
                mesh.uvs.push(*uv);
            }
            groups.entry(tex.clone()).or_default().extend(part.3.iter().map(|i| i + base));
        }
        placed += 1;
    }
    if has_layers {
        mesh.uvs1.resize(mesh.positions.len(), [0.0; 2]);
        mesh.uvs2.resize(mesh.positions.len(), [0.0; 2]);
    }
    for (tex, idx) in groups {
        let first = mesh.indices.len() as u32;
        mesh.indices.extend(idx);
        mesh.draws.push(DrawRange {
            first_index: first,
            index_count: mesh.indices.len() as u32 - first,
            texture: Some(tex),
            normal: None,
            kind: DrawKind::Opaque,
            alpha: Some(AlphaMode::Cutout),
            bounds: None,
            water: None, // world2
            decal: None, // tex17
            night: None, // coord41: night40 field (lit windows) left unwired at s40 death
            spec127: None, // drive127
        });
    }
    placed
}

#[cfg(test)]
mod tests {
    /// sr_chunk01 trees: placed, finite, near the chunk, with resolvable textures.
    #[test]
    fn chunk_trees_from_real_data() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else {
            eprintln!("SR1_PACKFILES not set, skipping");
            return;
        };
        let Ok(assets) = crate::assets::Assets::open(Some(std::path::Path::new(&dir)), &[], false) else { return };
        if !assets.names().iter().any(|n| n.ends_with(".spt_xbox2")) {
            eprintln!("no .spt_xbox2 staged, skipping");
            return;
        }
        let data = assets.read("sr_chunk01.bbchunk_xbox2").unwrap();
        let mut mesh = crate::chunk::build(&data, "sr_chunk01").unwrap();
        let (lo, hi) = mesh.bounds();
        let before = mesh.draws.len();
        let mut preferred = Vec::new();
        let n = super::append(&assets, &data, &mut mesh, &mut preferred);
        mesh.sanitize();
        eprintln!("sr_chunk01: {n} trees, {} tree draws, pegs {preferred:?}", mesh.draws.len() - before);
        assert!(n > 50);
        for d in &mesh.draws[before..] {
            let name = d.texture.as_deref().unwrap();
            assert!(assets.texture(name, &preferred).is_some(), "texture {name}");
            let (dlo, dhi) = d.bounds.unwrap();
            assert!(dlo[1] > lo.y - 50.0 && dhi[1] < hi.y + 50.0, "{name} y {:?}..{:?}", dlo, dhi);
        }
    }
    /// traffic124 (#104 USER s122 shot 07, pos 740 -1 102): trees near the church-yard spot + every tree of sr_chunk02:
    /// model, scale, drawn trunk radius 0.5..1.5 m above the base vs the col18 collision box half width (player.rs).
    #[test]
    fn traffic124_trunks() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let Ok(assets) = crate::assets::Assets::open(Some(std::path::Path::new(&dir)), &[], false) else { return };
        let at = glam::Vec3::new(740.0, -1.0, 102.0);
        let names = super::spt_names(&assets);
        for chunk in ["sr_chunk02", "sr_chunk02_church", "sr_chunk04", "sr_chunk05"] {
            let Ok(data) = assets.read(&format!("{chunk}.bbchunk_xbox2")) else { continue };
            for p in sr_props::tree_placements(&data).unwrap_or_default() {
                let xf = p.transform.matrix;
                let pos = xf.w_axis.truncate();
                let d = glam::Vec2::new(pos.x - at.x, pos.z - at.z).length();
                let Some(m) = super::model(&assets, p.tree) else { continue };
                let w: Vec<glam::Vec3> = m.parts[0].0.iter().map(|v| xf.transform_point3(*v)).collect();
                let base = w.iter().map(|v| v.y).fold(f32::MAX, f32::min);
                let top = w.iter().map(|v| v.y).fold(f32::MIN, f32::max);
                let mut r: Vec<f32> = w.iter().filter(|v| v.y > base + 0.5 && v.y < base + 1.5).map(|v| glam::Vec2::new(v.x - pos.x, v.z - pos.z).length()).collect();
                r.sort_by(|a, b| a.total_cmp(b));
                let med = r.get(r.len() / 2).copied().unwrap_or(0.0);
                let max = r.last().copied().unwrap_or(0.0);
                let s = p.transform.scale;
                let col = if s < 5.0 { 0.0 } else { (s * 0.012).clamp(0.12, 0.45) };
                println!("TRUNK124 {chunk} {} near {} d {d:.1} pos {:.2},{:.2},{:.2} scale {s:.2} height {:.1} trunk r med {med:.2} max {max:.2} col18 {col:.2} ratio {:.4} (n {})",
                    names.get(&p.tree).map_or("?", |s| s.as_str()), d < 12.0, pos.x, pos.y, pos.z, top - base, if s > 0.0 { med / s } else { 0.0 }, r.len());
            }
        }
    }

    /// s106 (SR1 #7): trees near the tss01_scene01 player (engine 735.0,-3.84,97.2): model, scale,
    /// height and trunk radius 0.5..1.5 m above the tree base.
    #[test]
    fn tree106_church_yard() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let Ok(assets) = crate::assets::Assets::open(Some(std::path::Path::new(&dir)), &[], false) else { return };
        let at = glam::Vec3::new(735.0, -3.84, 97.2);
        let names = super::spt_names(&assets);
        for chunk in ["sr_chunk02", "sr_chunk02_church"] {
            let Ok(data) = assets.read(&format!("{chunk}.bbchunk_xbox2")) else { continue };
            for p in sr_props::tree_placements(&data).unwrap_or_default() {
                let xf = p.transform.matrix;
                let pos = xf.w_axis.truncate();
                let d = glam::Vec2::new(pos.x - at.x, pos.z - at.z).length();
                if d > 8.0 { continue; }
                let Some(m) = super::model(&assets, p.tree) else { println!("TREE106 {chunk} no model {:08X}", p.tree); continue };
                let w: Vec<glam::Vec3> = m.parts[0].0.iter().map(|v| xf.transform_point3(*v)).collect();
                let base = w.iter().map(|v| v.y).fold(f32::MAX, f32::min);
                let top = w.iter().map(|v| v.y).fold(f32::MIN, f32::max);
                let mut r: Vec<f32> = w.iter().filter(|v| v.y > base + 0.5 && v.y < base + 1.5).map(|v| glam::Vec2::new(v.x - pos.x, v.z - pos.z).length()).collect();
                r.sort_by(|a, b| a.total_cmp(b));
                let med = r.get(r.len() / 2).copied().unwrap_or(0.0);
                let max = r.last().copied().unwrap_or(0.0);
                println!("TREE106 {chunk} {} flags {:#x} pos {:.2},{:.2},{:.2} dist {d:.2} scale {:.2} height {:.1} base {base:.2} trunk r median {med:.2} max {max:.2} (n {})",
                    names.get(&p.tree).map_or("?", |s| s.as_str()), p.flags, pos.x, pos.y, pos.z, xf.x_axis.truncate().length(), top - base, r.len());
            }
        }
    }


    /// s107 (SR1 #7): census - world trees whose trunk overlaps a cutscene actor spot (start navs, teleports,
    /// ambient targets) in any cutscene. Prints TREE107 lines; the hide list CS_TREES107 is built from them.
    #[test]
    fn tree107_cutscene_census() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let Ok(packs) = sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)) else { return };
        let Ok(assets) = crate::assets::Assets::open(Some(std::path::Path::new(&dir)), &[], false) else { return };
        let mut pts: Vec<(glam::Vec3, String)> = Vec::new();
        for name in crate::cutscene::def::all_names(&packs) {
            let Ok(d) = crate::cutscene::def::load(&packs, &name) else { continue };
            if d.slate_origin == glam::Vec3::ZERO && d.slates.iter().all(|s| s.origin.is_none()) { continue; }
            for a in &d.actors {
                for (shot, p, _) in &a.shots {
                    let Some(p) = p else { continue };
                    let slate = a.slates.iter().filter(|(s, _)| s <= shot).last().map(|(_, n)| n.clone());
                    if let Some(sn) = &slate && d.slates.iter().any(|s| s.name.eq_ignore_ascii_case(sn) && s.origin.is_none()) { continue; }
                    let w = slate.as_deref().map_or_else(|| d.world(*p), |n| d.world_slate(n, *p));
                    pts.push((w, format!("{name}/{}", a.name)));
                }
            }
        }
        println!("TREE107 actor points {}", pts.len());
        let names = super::spt_names(&assets);
        let mut chunks: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.clone()).collect();
        chunks.sort();
        chunks.dedup();
        for chunk in chunks {
            let Ok(data) = packs.read(&chunk) else { continue };
            for p in sr_props::tree_placements(&data).unwrap_or_default() {
                let xf = p.transform.matrix;
                let pos = xf.w_axis.truncate();
                let near: Vec<&(glam::Vec3, String)> = pts.iter().filter(|(w, _)| (w.y - pos.y).abs() < 4.0 && glam::Vec2::new(w.x - pos.x, w.z - pos.z).length() < 4.0).collect();
                if near.is_empty() { continue; }
                let Some(m) = super::model(&assets, p.tree) else { continue };
                let w: Vec<glam::Vec3> = m.parts[0].0.iter().map(|v| xf.transform_point3(*v)).collect();
                let base = w.iter().map(|v| v.y).fold(f32::MAX, f32::min);
                let mut r: Vec<f32> = w.iter().filter(|v| v.y > base + 0.5 && v.y < base + 1.5).map(|v| glam::Vec2::new(v.x - pos.x, v.z - pos.z).length()).collect();
                r.sort_by(|a, b| a.total_cmp(b));
                let med = r.get(r.len() / 2).copied().unwrap_or(0.0);
                for (a, who) in near {
                    let dd = glam::Vec2::new(a.x - pos.x, a.z - pos.z).length();
                    if dd < med + 0.35 {
                        println!("TREE107 HIT {chunk} {:08X} {} pos {:.2},{:.2},{:.2} trunk r {med:.2} actor {who} dist {dd:.2}", p.tree, names.get(&p.tree).map_or("?", |s| s.as_str()), pos.x, pos.y, pos.z);
                    }
                }
            }
        }
    }

    /// cine122 (SR1 #90): trees near the USER's shot-01 spot (571,-3,290): model, scale, trunk radius, raw branch
    /// vertices (position, 'axis', extra) to check whether the branch stream carries real bark UVs.
    #[test]
    fn cine122_tree_dump() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { println!("CINE122T no SR1_PACKFILES"); return };
        let Ok(packs) = sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)) else { println!("CINE122T packs fail"); return };
        let Ok(assets) = crate::assets::Assets::open(Some(std::path::Path::new(&dir)), &[], false) else { println!("CINE122T assets fail"); return };
        let at = glam::Vec3::new(std::env::var("CINE122_X").ok().and_then(|v| v.parse().ok()).unwrap_or(571.0), -3.0, std::env::var("CINE122_Z").ok().and_then(|v| v.parse().ok()).unwrap_or(290.0));
        println!("CINE122T at {at:?}");
        let names = super::spt_names(&assets);
        let mut chunks: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.clone()).collect();
        chunks.sort();
        chunks.dedup();
        let mut dumped: Vec<u32> = Vec::new();
        for chunk in chunks {
            let Ok(data) = packs.read(&chunk) else { continue };
            for p in sr_props::tree_placements(&data).unwrap_or_default() {
                let xf = p.transform.matrix;
                let pos = xf.w_axis.truncate();
                let d = glam::Vec2::new(pos.x - at.x, pos.z - at.z).length();
                if d < 40.0 { println!("CINE122T near {chunk} {:08X} {:?} pos {:.2},{:.2},{:.2} dist {d:.2}", p.tree, names.get(&p.tree), pos.x, pos.y, pos.z); }
                if d > 12.0 { continue; }
                let name = names.get(&p.tree).cloned().unwrap_or_else(|| "?".into());
                let Some(m) = super::model(&assets, p.tree) else { println!("CINE122T {chunk} no model {:08X} {name}", p.tree); continue };
                let w: Vec<glam::Vec3> = m.parts[0].0.iter().map(|v| xf.transform_point3(*v)).collect();
                let base = w.iter().map(|v| v.y).fold(f32::MAX, f32::min);
                let top = w.iter().map(|v| v.y).fold(f32::MIN, f32::max);
                let mut r: Vec<f32> = w.iter().filter(|v| v.y > base + 0.5 && v.y < base + 1.5).map(|v| glam::Vec2::new(v.x - pos.x, v.z - pos.z).length()).collect();
                r.sort_by(|a, b| a.total_cmp(b));
                let med = r.get(r.len() / 2).copied().unwrap_or(0.0);
                println!("CINE122T {chunk} {:08X} {name} bark {} leaf {} flags {:#x} pos {:.2},{:.2},{:.2} dist {d:.2} sx {:.2} sy {:.2} sz {:.2} height {:.1} trunk r {med:.2} n {}",
                    p.tree, m.bark, m.leaf, p.flags, pos.x, pos.y, pos.z, xf.x_axis.truncate().length(), xf.y_axis.truncate().length(), xf.z_axis.truncate().length(), top - base, r.len());
                if dumped.contains(&p.tree) { continue; }
                dumped.push(p.tree);
                let Ok(raw) = assets.read(&name) else { continue };
                let Ok(t) = sr_tree::parse(&raw) else { continue };
                println!("CINE122T   bounds {:?}..{:?} meshes {}", t.bounds.min, t.bounds.max, t.meshes.len());
                for mm in &t.meshes {
                    let ex = |k: usize| mm.vertices.iter().map(|v| v.extra[k]).fold((f32::MAX, f32::MIN), |a, x| (a.0.min(x), a.1.max(x)));
                    println!("CINE122T   mesh {:?} stride {} verts {} idx {} extra0 {:?} extra1 {:?} extra2 {:?} uv0 {:?}", mm.kind, mm.vertex_stride, mm.vertices.len(), mm.indices.len(), ex(0), ex(1), ex(2), mm.vertices.first().map(|v| v.uv));
                    if matches!(mm.kind, sr_tree::MeshKind::Branches) {
                        for (i, v) in mm.vertices.iter().take(48).enumerate() {
                            println!("CINE122T     v{i} p {:.3} {:.3} {:.3} n {:.3} {:.3} {:.3} x {:.3} {:.3} {:.3} uv {:.3} {:.3}", v.position.x, v.position.y, v.position.z, v.normal.x, v.normal.y, v.normal.z, v.extra[0], v.extra[1], v.extra[2], v.uv.x, v.uv.y);
                        }
                        println!("CINE122T     idx {:?}", &mm.indices[..mm.indices.len().min(60)]);
                    }
                }
                if let Some(tex) = assets.texture(&m.bark, &[m.peg.clone()]) { println!("CINE122T   bark tex {}x{}", tex.width, tex.height); }
            }
        }
    }
} // cine122
