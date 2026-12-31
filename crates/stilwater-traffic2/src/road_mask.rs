// SPDX-License-Identifier: Apache-2.0
//! traffic19: road-surface mask of a chunk from its retail collision textures.
//!
//! The vehicle navmesh (lane source) also covers sidewalks, plazas and lots, so it cannot
//! tell where the asphalt is. The collision triangles carry the chunk material whose diffuse
//! texture names the surface (Ter_Street01 / Ter_asphalt04 = road, Ter_NewSideWk = sidewalk,
//! geDdGrass = grass; same classes as the ped ground classifier). This rasterises the floor
//! triangles into a 0.5 m grid with up to two height levels per cell (bridges / overpasses).

use glam::Vec3;

/// Surface class of a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// asphalt / street.
    Road,
    /// paved but not a road (sidewalk, curb, plaza, floors).
    Walk,
    /// grass, dirt, sand, water bed.
    Yard,
}

/// Grid cell size (m).
pub const MASK_CELL: f32 = 0.5;
const EMPTY: u8 = 0;

/// Collision texture name -> surface class.
pub fn classify(name: &str) -> Surface {
    let n = name.to_ascii_lowercase();
    if n.contains("street") || n.contains("asphalt") || n.contains("road") || n.contains("hwy") || n.contains("highway") || n.contains("freeway") {
        Surface::Road
    } else if n.contains("grass") || n.contains("dirt") || n.contains("sand") || n.contains("mud") || n.contains("soil") || n.contains("lawn")
        || n.contains("gravel") || n.contains("_wabase") || n.contains("water") || n.contains("rock") || n.contains("ter_ground") {
        Surface::Yard
    } else {
        Surface::Walk
    }
}

fn code(s: Surface) -> u8 { match s { Surface::Road => 1, Surface::Walk => 2, Surface::Yard => 3 } }
fn decode(c: u8) -> Option<Surface> { match c { 1 => Some(Surface::Road), 2 => Some(Surface::Walk), 3 => Some(Surface::Yard), _ => None } }

/// traffic19: cells per tile side; only tiles holding road (+ a one-tile ring) are stored.
const TILE: i32 = 16;
const TCELLS: usize = (TILE * TILE) as usize;

#[derive(Clone, Debug)]
struct Tile {
    cls: [[u8; 2]; TCELLS],
    y: [[i16; 2]; TCELLS],
    /// chunk material of level 0 (debug: which texture a car is on).
    mat: [u16; TCELLS],
}

/// One chunk's mask: sparse 16x16-cell tiles near roads, two levels per cell (class + height in cm).
/// Cells inside the chunk box but in no stored tile are "not road" (far from any asphalt).
#[derive(Clone, Debug, Default)]
pub struct RoadMask {
    pub x0: i32,
    pub z0: i32,
    pub w: i32,
    pub h: i32,
    tw: i32,
    th: i32,
    tile_of: Vec<u32>,
    tiles: Vec<Tile>,
    /// m2 per class (road, walk, yard) in the stored tiles, for logs.
    pub area: [f32; 3],
    /// top road texture names for logs.
    pub road_tex: Vec<(String, f32)>,
    /// chunk material index -> diffuse texture name (debug).
    pub mat_names: Vec<String>,
}

fn bary_xz(px: f32, pz: f32, a: Vec3, b: Vec3, c: Vec3) -> Option<(f32, f32, f32)> {
    let d = (b.z - c.z) * (a.x - c.x) + (c.x - b.x) * (a.z - c.z);
    if d.abs() < 1e-8 { return None; }
    let u = ((b.z - c.z) * (px - c.x) + (c.x - b.x) * (pz - c.z)) / d;
    let v = ((c.z - a.z) * (px - c.x) + (a.x - c.x) * (pz - c.z)) / d;
    let w = 1.0 - u - v;
    let e = -1e-3;
    (u >= e && v >= e && w >= e).then_some((u, v, w))
}

impl RoadMask {
    /// Build from chunk bytes. Err when the chunk has no collision / materials.
    pub fn from_chunk(data: &[u8]) -> Result<Self, String> {
        let chunk = sr_chunk::parse(data).map_err(|e| e.to_string())?;
        let (col, _) = sr_collision::extract(data).map_err(|e| e.to_string())?;
        let tex_class: Vec<(u8, Option<String>)> = chunk.materials.iter().map(|m| {
            let name = m.diffuse.and_then(|i| chunk.texture_name(i)).map(|s| s.to_string());
            (name.as_deref().map(|n| code(classify(n))).unwrap_or(2), name)
        }).collect();
        let mut tris: Vec<(Vec3, Vec3, Vec3, u8, usize)> = Vec::new();
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for t in 0..col.triangle_count() {
            let [a, b, c] = col.triangle(t);
            let (a, b, c) = (Vec3::from(a), Vec3::from(b), Vec3::from(c));
            if !(a.is_finite() && b.is_finite() && c.is_finite()) { continue; }
            let n = (b - a).cross(c - a).normalize_or_zero();
            if n.y.abs() < 0.6 { continue; } // floors only
            let mi = col.materials.get(t).copied().unwrap_or(u16::MAX) as usize;
            let cl = tex_class.get(mi).map(|x| x.0).unwrap_or(2);
            let tl = a.min(b).min(c);
            let th = a.max(b).max(c);
            if th.x - tl.x > 400.0 || th.z - tl.z > 400.0 { continue; }
            lo = lo.min(tl);
            hi = hi.max(th);
            tris.push((a, b, c, cl, mi));
        }
        if tris.is_empty() { return Err("no floor collision".into()); }
        let x0 = (lo.x / MASK_CELL).floor() as i32;
        let z0 = (lo.z / MASK_CELL).floor() as i32;
        let w = ((hi.x / MASK_CELL).floor() as i32 - x0 + 1).clamp(1, 4000);
        let h = ((hi.z / MASK_CELL).floor() as i32 - z0 + 1).clamp(1, 4000);
        let (tw, th) = ((w + TILE - 1) / TILE, (h + TILE - 1) / TILE);
        let mut m = RoadMask { x0, z0, w, h, tw, th, tile_of: vec![u32::MAX; (tw * th) as usize], ..Default::default() };
        m.mat_names = tex_class.iter().map(|x| x.1.clone().unwrap_or_default()).collect();
        let cell_range = |tl: Vec3, th_: Vec3| -> (i32, i32, i32, i32) {
            (((tl.x / MASK_CELL).floor() as i32).max(x0), ((th_.x / MASK_CELL).floor() as i32).min(x0 + w - 1),
             ((tl.z / MASK_CELL).floor() as i32).max(z0), ((th_.z / MASK_CELL).floor() as i32).min(z0 + h - 1))
        };
        // pass 1: tiles touched by road triangles (+ ring)
        let mut want = vec![false; (tw * th) as usize];
        for &(a, b, c, cl, _) in &tris {
            if cl != 1 { continue; }
            let (ix0, ix1, iz0, iz1) = cell_range(a.min(b).min(c), a.max(b).max(c));
            if ix0 > ix1 || iz0 > iz1 { continue; }
            let (tx0, tx1) = (((ix0 - x0) / TILE - 1).max(0), ((ix1 - x0) / TILE + 1).min(tw - 1));
            let (tz0, tz1) = (((iz0 - z0) / TILE - 1).max(0), ((iz1 - z0) / TILE + 1).min(th - 1));
            for tz in tz0..=tz1 { for tx in tx0..=tx1 { want[(tz * tw + tx) as usize] = true; } }
        }
        for (i, wv) in want.iter().enumerate() {
            if *wv {
                m.tile_of[i] = m.tiles.len() as u32;
                m.tiles.push(Tile { cls: [[EMPTY; 2]; TCELLS], y: [[0; 2]; TCELLS], mat: [u16::MAX; TCELLS] });
            }
        }
        if m.tiles.is_empty() { return Err("no road".into()); }
        // pass 2: rasterise every floor triangle into the stored tiles
        let mut road_tex: std::collections::HashMap<usize, f32> = std::collections::HashMap::new();
        let cell_a = MASK_CELL * MASK_CELL;
        for (a, b, c, cl, mi) in tris {
            let (ix0, ix1, iz0, iz1) = cell_range(a.min(b).min(c), a.max(b).max(c));
            if ix0 > ix1 || iz0 > iz1 { continue; }
            for tz in (iz0 - z0) / TILE..=(iz1 - z0) / TILE {
                for tx in (ix0 - x0) / TILE..=(ix1 - x0) / TILE {
                    let ti = m.tile_of[(tz * tw + tx) as usize];
                    if ti == u32::MAX { continue; }
                    let tile = &mut m.tiles[ti as usize];
                    let (cx0, cx1) = ((x0 + tx * TILE).max(ix0), (x0 + tx * TILE + TILE - 1).min(ix1));
                    let (cz0, cz1) = ((z0 + tz * TILE).max(iz0), (z0 + tz * TILE + TILE - 1).min(iz1));
                    for iz in cz0..=cz1 {
                        for ix in cx0..=cx1 {
                            let (px, pz) = ((ix as f32 + 0.5) * MASK_CELL, (iz as f32 + 0.5) * MASK_CELL);
                            let Some((u, v, ww)) = bary_xz(px, pz, a, b, c) else { continue };
                            let y = a.y * u + b.y * v + c.y * ww;
                            let yc = (y * 100.0).clamp(-32000.0, 32000.0) as i16;
                            let k = ((iz - z0 - tz * TILE) * TILE + (ix - x0 - tx * TILE)) as usize;
                            let (cs, ys) = (&mut tile.cls[k], &mut tile.y[k]);
                            // same level (within 1 m): the higher surface wins (curb top over road edge).
                            let mut placed = None;
                            for sl in 0..2 {
                                if cs[sl] != EMPTY && (ys[sl] as i32 - yc as i32).abs() < 100 {
                                    if yc > ys[sl] { cs[sl] = cl; ys[sl] = yc; placed = Some(sl); } else { placed = Some(9); }
                                    break;
                                }
                            }
                            if placed.is_none() {
                                if cs[0] == EMPTY { cs[0] = cl; ys[0] = yc; placed = Some(0); }
                                else if cs[1] == EMPTY { cs[1] = cl; ys[1] = yc; placed = Some(1); }
                                else {
                                    let low = if ys[0] < ys[1] { 0 } else { 1 };
                                    if yc > ys[low] { cs[low] = cl; ys[low] = yc; placed = Some(low); }
                                }
                            }
                            if placed == Some(0) { tile.mat[k] = mi.min(u16::MAX as usize) as u16; }
                            if cl == 1 { *road_tex.entry(mi).or_default() += cell_a; }
                        }
                    }
                }
            }
        }
        for t in &m.tiles { for k in 0..TCELLS { for sl in 0..2 { let c = t.cls[k][sl]; if (1..=3).contains(&c) { m.area[(c - 1) as usize] += cell_a; } } } }
        let mut rt: Vec<(String, f32)> = road_tex.into_iter().map(|(mi, a)| (tex_class.get(mi).and_then(|x| x.1.clone()).unwrap_or_else(|| "?".into()), a)).collect();
        rt.sort_by(|a, b| b.1.total_cmp(&a.1));
        rt.truncate(6);
        m.road_tex = rt;
        Ok(m)
    }

    /// Stored tiles (memory = tiles x ~2.5 KB).
    pub fn tile_count(&self) -> usize { self.tiles.len() }

    /// Does this mask's box contain `p` (xz)?
    pub fn contains(&self, p: Vec3) -> bool {
        let ix = (p.x / MASK_CELL).floor() as i32 - self.x0;
        let iz = (p.z / MASK_CELL).floor() as i32 - self.z0;
        ix >= 0 && iz >= 0 && ix < self.w && iz < self.h
    }

    fn cell(&self, p: Vec3) -> Option<Option<(&Tile, usize)>> {
        let ix = (p.x / MASK_CELL).floor() as i32 - self.x0;
        let iz = (p.z / MASK_CELL).floor() as i32 - self.z0;
        if ix < 0 || iz < 0 || ix >= self.w || iz >= self.h { return None; }
        let ti = self.tile_of[((iz / TILE) * self.tw + ix / TILE) as usize];
        if ti == u32::MAX { return Some(None); }
        Some(Some((&self.tiles[ti as usize], ((iz % TILE) * TILE + ix % TILE) as usize)))
    }

    /// Surface at `p` on the level nearest p.y within `dy` (None = no floor there / outside).
    /// Inside the box but far from any road: Walk (not asphalt).
    pub fn surface(&self, p: Vec3, dy: f32) -> Option<(Surface, f32)> {
        let (t, k) = match self.cell(p)? { Some(x) => x, None => return Some((Surface::Walk, p.y)) };
        let mut best: Option<(Surface, f32, f32)> = None;
        for sl in 0..2 {
            let Some(cl) = decode(t.cls[k][sl]) else { continue };
            let y = t.y[k][sl] as f32 * 0.01;
            let d = (y - p.y).abs();
            if d <= dy && best.is_none_or(|b| d < b.2) { best = Some((cl, y, d)); }
        }
        best.map(|b| (b.0, b.1))
    }

    /// Texture name of the level-0 floor at `p` (debug).
    pub fn texture(&self, p: Vec3) -> Option<&str> {
        let (t, k) = self.cell(p)??;
        self.mat_names.get(t.mat[k] as usize).map(|s| s.as_str())
    }
}

/// Several chunk masks (the resident set).
#[derive(Clone, Debug, Default)]
pub struct RoadMasks {
    pub masks: Vec<(String, std::sync::Arc<RoadMask>)>,
}

impl RoadMasks {
    pub fn insert(&mut self, name: String, m: std::sync::Arc<RoadMask>) {
        self.masks.retain(|x| x.0 != name);
        self.masks.push((name, m));
    }
    pub fn remove(&mut self, name: &str) { self.masks.retain(|x| x.0 != name); }
    pub fn has(&self, name: &str) -> bool { self.masks.iter().any(|x| x.0 == name) }
    pub fn is_empty(&self) -> bool { self.masks.is_empty() }
    /// Texture of the floor at `p` (debug).
    pub fn texture(&self, p: Vec3) -> Option<&str> {
        self.masks.iter().filter(|m| m.1.contains(p)).find_map(|m| m.1.texture(p))
    }
    /// Surface at `p` (first chunk with a floor at that height). Outer None = no mask covers p.
    pub fn surface(&self, p: Vec3, dy: f32) -> Option<Option<Surface>> {
        let mut covered = false;
        let mut best: Option<(Surface, f32)> = None;
        for (_, m) in &self.masks {
            if !m.contains(p) { continue; }
            covered = true;
            if let Some((s, y)) = m.surface(p, dy) {
                // road wins over other classes at the same spot (chunk seams overlap).
                if best.is_none_or(|b| (s == Surface::Road && b.0 != Surface::Road) || (s == b.0 && (y - p.y).abs() < (b.1 - p.y).abs())) { best = Some((s, y)); }
            }
        }
        covered.then_some(best.map(|b| b.0))
    }
    /// traffic19: the road span across `p` along `right` (unit, horizontal), scanning +-`reach` m in 0.5 m
    /// steps: (left edge, right edge) offsets along `right`, both bounded by non-road ground.
    /// Err(true) = road runs out of the window (junction / plaza), Err(false) = not on/near road or no data.
    pub fn span(&self, p: Vec3, right: Vec3, reach: f32) -> Result<(f32, f32), bool> {
        let k = (reach / 0.5) as i32;
        let mut road: Vec<i8> = Vec::with_capacity((2 * k + 1) as usize); // 1 road, 0 other, -1 no data
        let mut any = false;
        for i in -k..=k {
            let q = p + right * (i as f32 * 0.5);
            let v = match self.surface(q, 1.2) { Some(Some(Surface::Road)) => { any = true; 1 } Some(Some(_)) => 0, _ => -1 };
            road.push(v);
        }
        if !any { return Err(false); }
        let c = k as usize;
        // the road run containing the centre, else the nearest within 3 m
        let mut seed = None;
        for d in 0..=6usize {
            if c >= d && road[c - d] == 1 { seed = Some(c - d); break; }
            if c + d < road.len() && road[c + d] == 1 { seed = Some(c + d); break; }
        }
        let Some(s) = seed else { return Err(false) };
        let mut a = s;
        while a > 0 && road[a - 1] == 1 { a -= 1; }
        let mut b = s;
        while b + 1 < road.len() && road[b + 1] == 1 { b += 1; }
        if a == 0 || b == road.len() - 1 { return Err(true); }
        // a gap of no data at the border is not a curb
        if road[a - 1] == -1 && road[b + 1] == -1 { return Err(false); }
        Ok(((a as f32 - k as f32) * 0.5 - 0.25, (b as f32 - k as f32) * 0.5 + 0.25))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classes() {
        assert_eq!(classify("Ter_Street01"), Surface::Road);
        assert_eq!(classify("Ter_asphalt04"), Surface::Road);
        assert_eq!(classify("Ter_NewSideWk01"), Surface::Walk);
        assert_eq!(classify("geDdGrass01"), Surface::Yard);
    }
    fn strip() -> RoadMasks {
        // 20 m wide strip along z: road for |x| < 5, sidewalk beyond.
        let (w, h) = (48, 48);
        let mut m = RoadMask { x0: -24, z0: -24, w, h, tw: 3, th: 3, tile_of: (0..9).collect(), ..Default::default() };
        for _ in 0..9 { m.tiles.push(Tile { cls: [[EMPTY; 2]; TCELLS], y: [[0; 2]; TCELLS], mat: [u16::MAX; TCELLS] }); }
        for iz in 0..h { for ix in 0..w {
            let x = (ix + m.x0) as f32 * 0.5 + 0.25;
            let t = ((iz / TILE) * 3 + ix / TILE) as usize;
            m.tiles[t].cls[((iz % TILE) * TILE + ix % TILE) as usize][0] = if x.abs() < 5.0 { 1 } else { 2 };
        } }
        let mut s = RoadMasks::default();
        s.insert("a".into(), std::sync::Arc::new(m));
        s
    }
    #[test]
    fn span_finds_curbs() {
        let s = strip();
        let (a, b) = s.span(Vec3::new(1.0, 0.0, 0.0), Vec3::X, 9.0).unwrap();
        assert!((a + 6.0).abs() < 0.6 && (b - 4.0).abs() < 0.6, "{a} {b}");
        assert_eq!(s.surface(Vec3::new(7.0, 0.0, 0.0), 1.0), Some(Some(Surface::Walk)));
        assert_eq!(s.surface(Vec3::new(70.0, 0.0, 0.0), 1.0), None);
        // along the road the span runs out of the window
        assert_eq!(s.span(Vec3::new(1.0, 0.0, 0.0), Vec3::Z, 6.0), Err(true));
    }
}
