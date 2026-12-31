// SPDX-License-Identifier: Apache-2.0
//! veh55: car collision shape that follows the drawn body (user s55 item 9: "if I climb on cars I stand on an
//! invisible collider"). The old collider is one box from the wheel centres up to the highest vertex of the car
//! over its whole length (`ChassisBox`): on the hood / trunk the player stood at roof height (0.3-0.6 m above
//! the metal), and a roof antenna / light bar / rack raised the whole box further.
//!
//! New shape (STILWATER_CARCOL55, =0 old box): a height map of the drawn mesh (body + visible parts, 0.1 m
//! cells, max triangle height per cell) is opened with a 3x3 min/max filter (drops features < 0.3 m wide:
//! antennas, mirror stalks, thin spoiler fins), then cut into 0.25 m slices along the car (veh55 s3; was 0.5); each slice becomes
//! a convex hull from its cell tops down to the chassis bottom. The compound of the slices replaces the box
//! collider for everything that collides WITH the car (walking character, rays, other cars' sweeps). The car's
//! own sweep / suspension / car_boxes() keep the old box (driving physics unchanged).

use glam::Vec3;
use rapier3d::prelude::*;
use sr_vehicle::Car;

/// veh55 switch, DEFAULT ON. STILWATER_CARCOL55=0 = old box collider.
pub fn carcol55_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARCOL55").map_or(true, |v| v.trim() != "0")) // veh55: DEFAULT ON (verified audio12_6500-6502), =0 old box
}

const CELL: f32 = 0.1;
/// veh55 s4: column width across the car (STILWATER_CARCOLX55).
const COL: f32 = 0.3;
/// veh55 s4 switch, DEFAULT ON once verified. STILWATER_CARCOLX55=0 = full-width slices.
pub fn carcolx55_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARCOLX55").map_or(true, |v| v.trim() != "0"))
}
const SLICE: f32 = 0.25; // veh55: 0.5 bridged the hood-windshield cowl (2dr_standard02 hood +0.26 m)

/// A built car shape (cheap to clone).
#[derive(Clone)]
pub struct CarShape55 {
    pub(crate) shape: SharedShape,
    /// Number of convex slices.
    pub slices: usize,
    /// Highest point of the opened height map (car space) and the old box top, for logs.
    pub top: f32,
    /// Opened height map: (x0, z0, nx, nz, heights; NaN = empty), car space.
    grid: (f32, f32, usize, usize, Vec<f32>),
}

impl CarShape55 {
    /// `bottom` = lowest y of the collider (car space), `center` = where the collider sits (car space; the
    /// shape is built relative to it).
    pub fn from_car(car: &Car, bottom: f32, center: Vec3) -> Option<Self> {
        let g = car.merged();
        let (lo, hi) = (car.bbox_min, car.bbox_max);
        let (x0, z0) = (lo.x + 0.05, lo.z + 0.05);
        let nx = (((hi.x - 0.05) - x0) / CELL).ceil().max(1.0) as usize;
        let nz = (((hi.z - 0.05) - z0) / CELL).ceil().max(1.0) as usize;
        if nx * nz > 200_000 {
            return None;
        }
        let mut h = vec![f32::NAN; nx * nz];
        let put = |h: &mut Vec<f32>, ix: i64, iz: i64, y: f32| {
            if ix >= 0 && iz >= 0 && (ix as usize) < nx && (iz as usize) < nz {
                let c = &mut h[iz as usize * nx + ix as usize];
                if !(*c >= y) {
                    *c = y;
                }
            }
        };
        let pos = |i: u32| g.positions.get(i as usize).map(|p| Vec3::from(*p));
        for t in g.indices.chunks_exact(3) {
            let (Some(a), Some(b), Some(c)) = (pos(t[0]), pos(t[1]), pos(t[2])) else { continue };
            if !(a.is_finite() && b.is_finite() && c.is_finite()) {
                continue;
            }
            for v in [a, b, c] {
                put(&mut h, ((v.x - x0) / CELL).floor() as i64, ((v.z - z0) / CELL).floor() as i64, v.y);
            }
            // cell centres inside the triangle's XZ projection
            let d = (b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z);
            if d.abs() < 1e-8 {
                continue;
            }
            let (mnx, mxx) = (a.x.min(b.x).min(c.x), a.x.max(b.x).max(c.x));
            let (mnz, mxz) = (a.z.min(b.z).min(c.z), a.z.max(b.z).max(c.z));
            let (ix0, ix1) = (((mnx - x0) / CELL - 0.5).ceil() as i64, ((mxx - x0) / CELL - 0.5).floor() as i64);
            let (iz0, iz1) = (((mnz - z0) / CELL - 0.5).ceil() as i64, ((mxz - z0) / CELL - 0.5).floor() as i64);
            for iz in iz0.max(0)..=iz1.min(nz as i64 - 1) {
                for ix in ix0.max(0)..=ix1.min(nx as i64 - 1) {
                    let (px, pz) = (x0 + (ix as f32 + 0.5) * CELL, z0 + (iz as f32 + 0.5) * CELL);
                    let u = ((px - a.x) * (c.z - a.z) - (c.x - a.x) * (pz - a.z)) / d;
                    let v = ((b.x - a.x) * (pz - a.z) - (px - a.x) * (b.z - a.z)) / d;
                    if u < -1e-4 || v < -1e-4 || u + v > 1.0 + 1e-4 {
                        continue;
                    }
                    put(&mut h, ix, iz, a.y + u * (b.y - a.y) + v * (c.y - a.y));
                }
            }
        }
        // empty / below-bottom cells
        for c in h.iter_mut() {
            if !(*c > bottom + 0.05) {
                *c = f32::NAN;
            }
        }
        // opening (3x3 erode then dilate); empty counts as -inf
        let get = |h: &Vec<f32>, ix: i64, iz: i64| -> f32 {
            if ix < 0 || iz < 0 || ix as usize >= nx || iz as usize >= nz {
                return f32::NEG_INFINITY;
            }
            let v = h[iz as usize * nx + ix as usize];
            if v.is_nan() { f32::NEG_INFINITY } else { v }
        };
        let mut e = vec![f32::NEG_INFINITY; nx * nz];
        for iz in 0..nz as i64 {
            for ix in 0..nx as i64 {
                let mut m = f32::INFINITY;
                for dz in -1..=1 {
                    for dx in -1..=1 {
                        m = m.min(get(&h, ix + dx, iz + dz));
                    }
                }
                e[iz as usize * nx + ix as usize] = m;
            }
        }
        let mut o = vec![f32::NAN; nx * nz];
        for iz in 0..nz as i64 {
            for ix in 0..nx as i64 {
                let i = iz as usize * nx + ix as usize;
                if h[i].is_nan() {
                    continue;
                }
                let mut m = f32::NEG_INFINITY;
                for dz in -1..=1 {
                    for dx in -1..=1 {
                        let (jx, jz) = (ix + dx, iz + dz);
                        if jx >= 0 && jz >= 0 && (jx as usize) < nx && (jz as usize) < nz {
                            m = m.max(e[jz as usize * nx + jx as usize]);
                        }
                    }
                }
                // a cell whose whole 3x3 neighbourhood eroded away is an edge cell: keep it at the eroded
                // neighbours' height if any, else drop it (thin stalk).
                o[i] = if m.is_finite() { m.min(h[i]) } else { f32::NAN };
            }
        }
        let rows_per = ((SLICE / CELL).round() as usize).max(1);
        // veh55 s4 (STILWATER_CARCOLX55, default ON, =0 = full-width slices): also cut each slice across the car
        // into 0.3 m columns. A full-width convex hull bridges the fender tops over a lower hood centre
        // (2dr_standard02 hood +0.26 m even with 0.25 m slices, audio12_6513).
        let cols_per = if carcolx55_on() { ((COL / CELL).round() as usize).max(1) } else { nx };
        let mut parts: Vec<(Isometry<Real>, SharedShape)> = Vec::new();
        let mut top = f32::MIN;
        let mut r0 = 0usize;
        while r0 < nz {
            let r1 = (r0 + rows_per).min(nz - 1); // inclusive, shares the boundary row with the next slice
            let mut c0 = 0usize;
            loop {
                let c1 = if cols_per >= nx { nx - 1 } else { (c0 + cols_per).min(nx - 1) };
                let mut pts: Vec<Point<Real>> = Vec::new();
                for iz in r0..=r1 {
                    for ix in c0..=c1 {
                        let y = o[iz * nx + ix];
                        if y.is_nan() {
                            continue;
                        }
                        top = top.max(y);
                        // the cell's 4 corners at its top and at the bottom (the hull covers the full cell)
                        for (cx, cz) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                            let (px, pz) = (x0 + (ix as f32 + cx) * CELL, z0 + (iz as f32 + cz) * CELL);
                            pts.push(point![px - center.x, y - center.y, pz - center.z]);
                            pts.push(point![px - center.x, bottom - center.y, pz - center.z]);
                        }
                    }
                }
                if pts.len() >= 8 {
                    if let Some(s) = SharedShape::convex_hull(&pts) {
                        parts.push((Isometry::identity(), s));
                    }
                }
                if c1 + 1 >= nx {
                    break;
                }
                c0 = c1;
            }
            if r1 + 1 >= nz {
                break;
            }
            r0 = r1;
        }
        if parts.is_empty() {
            return None;
        }
        let slices = parts.len();
        Some(Self { shape: SharedShape::compound(parts), slices, top, grid: (x0, z0, nx, nz, o) })
    }

    /// Opened height map top at car-space (x, z), if any (QA).
    pub fn top_at(&self, x: f32, z: f32) -> Option<f32> {
        let (x0, z0, nx, nz, ref o) = self.grid;
        let (ix, iz) = (((x - x0) / CELL).floor(), ((z - z0) / CELL).floor());
        if ix < 0.0 || iz < 0.0 || ix as usize >= nx || iz as usize >= nz {
            return None;
        }
        let v = o[iz as usize * nx + ix as usize];
        (!v.is_nan()).then_some(v)
    }
}

/// Highest drawn-mesh triangle at car-space (x, z) (QA: what the player should stand on).
pub fn mesh_top55(car: &Car, x: f32, z: f32) -> Option<f32> {
    let g = car.merged();
    let mut best: Option<f32> = None;
    let pos = |i: u32| g.positions.get(i as usize).map(|p| Vec3::from(*p));
    for t in g.indices.chunks_exact(3) {
        let (Some(a), Some(b), Some(c)) = (pos(t[0]), pos(t[1]), pos(t[2])) else { continue };
        let d = (b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z);
        if d.abs() < 1e-8 {
            continue;
        }
        let u = ((x - a.x) * (c.z - a.z) - (c.x - a.x) * (z - a.z)) / d;
        let v = ((b.x - a.x) * (z - a.z) - (x - a.x) * (b.z - a.z)) / d;
        if u < 0.0 || v < 0.0 || u + v > 1.0 {
            continue;
        }
        let y = a.y + u * (b.y - a.y) + v * (c.y - a.y);
        if best.is_none_or(|b| y > b) {
            best = Some(y);
        }
    }
    best
}

impl crate::PhysicsWorld {
    /// veh55: give obstacle box `id` (traffic car) the car shape (applied now if the box exists, and whenever
    /// set_obstacles re-creates it). Forgotten when the box goes away.
    pub fn set_obstacle_shape55(&mut self, id: u32, shape: &CarShape55) {
        self.obstacle_shape55.insert(id, shape.shape.clone());
        if let Some(s) = self.obstacles.get(&id) {
            if let Some(c) = self.colliders.get_mut(s.collider) {
                c.set_shape(shape.shape.clone());
            }
        }
        self.dirty = true;
    }

    /// veh55: does obstacle `id` already carry a car shape?
    pub fn has_obstacle_shape55(&self, id: u32) -> bool {
        self.obstacle_shape55.contains_key(&id)
    }

    /// veh78: put a car shape built off-thread into the per-car-name cache (first spawn of that car then costs ~0.1 ms, not ~5).
    pub fn warm_car_shape55(&mut self, name: &str, shape: Option<CarShape55>) { // veh78
        self.car_shape_cache55.entry(name.to_string()).or_insert(shape);
    }

    /// veh55: replace physics car `id`'s chassis collider shape (the car's own sweep keeps its box).
    pub fn set_vehicle_shape55(&mut self, id: crate::VehicleId, shape: &CarShape55) {
        let Some(h) = self.vehicle(id).map(|v| v.collider_handle55()) else { return };
        if let Some(c) = self.colliders.get_mut(h) {
            c.set_shape(shape.shape.clone());
        }
        self.dirty = true;
    }
}
