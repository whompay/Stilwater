// SPDX-License-Identifier: Apache-2.0
//! car33: visible vehicle damage (session 33 item 3). A damaged car gets its own copy of the
//! merged body mesh: crash impacts dent it (vertices near the contact pushed inward along the
//! impact normal, shading normals follow the dent), windows near a hard hit shatter (the whole
//! pane collapses + glass shard particles), a hard front/rear hit pops the hood / trunk open on
//! its retail hinge, and the front doors still swing (enter/exit) on the damaged copy.
//! The retail dent model is not decoded: thresholds/depths below are GUESSED.
//! STILWATER_VDMG33=0 = old (no visible damage).

use std::collections::{HashMap, HashSet};

use glam::{Affine3A, Quat, Vec3};
use sr_render::{EntityDraw, EntityShade, GpuModel, ModelVertex, Renderer};
use sr_vehicle::{Car, Geometry, PartKind};

/// STILWATER_VDMG33=0 = no visible damage (old).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_VDMG33").map_or(true, |v| v.trim() != "0"))
}

/// Closing speed (m/s) below which an impact leaves no visible mark (GUESSED, ~14 km/h).
pub const DENT_MIN_SPEED: f32 = 4.0;
/// Closing speed above which nearby windows shatter (GUESSED, ~32 km/h).
pub const GLASS_SPEED: f32 = 9.0;
/// Closing speed above which a front/rear hit pops the hood/trunk (GUESSED).
const HOOD_SPEED: f32 = 10.0;
/// Deepest total dent of one vertex, metres (GUESSED).
const MAX_DENT: f32 = 0.38;

/// play141b HINGE141 (#206 door off its hinge, #87 hood standing off the body): a dented door / hood / trunk swung about its
/// UNDENTED retail pivot, so its dented hinge edge (moved with the body pillar by up to MAX_DENT) left the pillar by ~|dent| when
/// opened (USER s139 shot 08: gap between door front edge and A-pillar). Now the hinge line follows the dent: pivot + mean dent
/// offset of the part's vertices within HINGE141_R of the hinge line. Popped hood / trunk / bumper ajar cap 0.28 -> HINGE141_AJAR
/// of the retail max angle (GUESSED: the old cap stood a trunk / hood up like a spoiler, demo shots 13511). STILWATER_HINGE141=0 = old.
pub fn hinge141_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HINGE141").map_or(true, |v| v.trim() != "0"))
}
const HINGE141_R: f32 = 0.12;
const HINGE141_AJAR: f32 = 0.14;

/// A pane of glass (connected glass triangles).
struct Pane {
    verts: Vec<u32>,
    centroid: Vec3,
    broken: bool,
}

/// A hinged part (hood/trunk/door) + every vertex of its subtree.
struct Hinged {
    parent_world: Affine3A,
    pivot: Vec3,
    axis: Vec3,
    max_angle: f32,
    /// Hinge pivot in car space.
    pivot_car: Vec3,
    door: bool,
    /// Front door side index into `doors` (0 = driver +X), if a front door.
    side: Option<usize>,
    verts: Vec<u32>,
    /// Damage ajar fraction (hood/trunk popped).
    ajar: f32,
    /// play141b HINGE141: subtree vertices on the hinge line (car space, within HINGE141_R).
    hinge_verts: Vec<u32>,
}

pub struct BodyDamage {
    base: Vec<ModelVertex>,
    /// Normalised area-weighted face normal sum of the undamaged mesh (per vertex).
    base_fn: Vec<Vec3>,
    indices: Vec<u32>,
    draws: Vec<EntityDraw>,
    offset: Vec<Vec3>,
    panes: Vec<Pane>,
    hinged: Vec<Hinged>,
    doors: [f32; 4], // homie145 DENTDOOR145 (#241): + rear doors (veh_enter::doors142 slots 2 / 3)
    bmin: Vec3,
    bmax: Vec3,
    model: Option<GpuModel>,
    name: String,
    dirty: bool,
    /// Dents so far (log / QA).
    pub dents: u32,
    pub broken_panes: u32,
}

fn face_normals(pos: &[Vec3], idx: &[u32]) -> Vec<Vec3> {
    let mut acc = vec![Vec3::ZERO; pos.len()];
    for t in idx.chunks_exact(3) {
        let (a, b, c) = (t[0] as usize, t[1] as usize, t[2] as usize);
        if a >= pos.len() || b >= pos.len() || c >= pos.len() {
            continue;
        }
        let n = (pos[b] - pos[a]).cross(pos[c] - pos[a]);
        acc[a] += n;
        acc[b] += n;
        acc[c] += n;
    }
    acc.iter().map(|n| n.normalize_or_zero()).collect()
}

/// Position hash in [0.75, 1.25] (same for split vertices at one position: no cracks).
fn crumple(p: [f32; 3]) -> f32 {
    let q = |v: f32| (v * 50.0).round() as i32 as u32;
    let mut h = q(p[0]).wrapping_mul(0x9E37_79B1) ^ q(p[1]).wrapping_mul(0x85EB_CA77) ^ q(p[2]).wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    0.75 + 0.5 * ((h & 0xFFFF) as f32 / 65535.0)
}

fn find(parent: &mut [u32], mut x: u32) -> u32 {
    while parent[x as usize] != x {
        parent[x as usize] = parent[parent[x as usize] as usize];
        x = parent[x as usize];
    }
    x
}

impl BodyDamage {
    /// Build from the car type (same parts as drive.rs `upload`: body + visible non-wheel parts).
    pub fn new(car: &Car, on_wheel: &HashSet<usize>, name: String) -> Option<Self> {
        let mut geo: Geometry = car.body.clone();
        let mut ranges: Vec<(usize, u32, u32)> = Vec::new();
        for (i, p) in car.parts.iter().enumerate() {
            if p.visible && !on_wheel.contains(&i) {
                let mut g = p.geometry.clone();
                g.transform(&p.world);
                let s = geo.positions.len() as u32;
                geo.append(&g);
                ranges.push((i, s, geo.positions.len() as u32));
            }
        }
        if geo.positions.is_empty() || geo.indices.is_empty() {
            return None;
        }
        let (base, draws) = crate::drive::model_data(car, &geo);
        let n = base.len();
        let pos: Vec<Vec3> = base.iter().map(|v| Vec3::from(v.pos)).collect();
        let base_fn = face_normals(&pos, &geo.indices);
        // Panes: connected components of glass triangles (+ glass verts sharing a position).
        let mut parent: Vec<u32> = (0..n as u32).collect();
        let mut is_glass = vec![false; n];
        for d in draws.iter().filter(|d| d.shade == EntityShade::Glass) {
            let (f, c) = (d.first as usize, d.count as usize);
            for t in geo.indices.get(f..f + c).unwrap_or(&[]).chunks_exact(3) {
                if t.iter().any(|&i| i as usize >= n) {
                    continue;
                }
                for &i in t {
                    is_glass[i as usize] = true;
                }
                let r0 = find(&mut parent, t[0]);
                for &i in &t[1..] {
                    let r = find(&mut parent, i);
                    let r0 = find(&mut parent, r0);
                    if r != r0 {
                        parent[r as usize] = r0;
                    }
                }
            }
        }
        let mut at: HashMap<[i32; 3], u32> = HashMap::new();
        for i in 0..n {
            if !is_glass[i] {
                continue;
            }
            let k = pos[i].to_array().map(|v| (v * 200.0).round() as i32);
            match at.get(&k) {
                Some(&j) => {
                    let (a, b) = (find(&mut parent, i as u32), find(&mut parent, j));
                    if a != b {
                        parent[a as usize] = b;
                    }
                }
                None => {
                    at.insert(k, i as u32);
                }
            }
        }
        let mut comp: HashMap<u32, usize> = HashMap::new();
        let mut panes: Vec<Pane> = Vec::new();
        for i in 0..n {
            if !is_glass[i] {
                continue;
            }
            let r = find(&mut parent, i as u32);
            let k = *comp.entry(r).or_insert_with(|| {
                panes.push(Pane { verts: Vec::new(), centroid: Vec3::ZERO, broken: false });
                panes.len() - 1
            });
            panes[k].verts.push(i as u32);
        }
        for p in &mut panes {
            let s: Vec3 = p.verts.iter().map(|&i| pos[i as usize]).sum();
            p.centroid = s / p.verts.len().max(1) as f32;
        }
        // Hinged parts (hood, trunk, doors) with their subtrees' vertex ranges.
        let mut hinged = Vec::new();
        let fd = crate::veh_enter::doors142(car); // homie145 DENTDOOR145 (was front_doors: a dented car never opened its rear doors)
        for (pi, p) in car.parts.iter().enumerate() {
            let Some(h) = p.hinge else { continue };
            if p.kind != PartKind::Hinged || !p.visible {
                continue;
            }
            let in_sub = |mut c: usize| {
                for _ in 0..=car.parts.len() {
                    if c == pi {
                        return true;
                    }
                    match car.parts.get(c).and_then(|q| q.parent) {
                        Some(q) => c = q,
                        None => return false,
                    }
                }
                false
            };
            let mut verts = Vec::new();
            for &(part, s, e) in &ranges {
                if in_sub(part) {
                    verts.extend(s..e);
                }
            }
            if verts.is_empty() {
                continue;
            }
            let pw = p.parent.and_then(|q| car.parts.get(q)).map_or(Affine3A::IDENTITY, |q| q.world);
            let pivot = Vec3::from(h.pivot);
            // play141b HINGE141: the vertices on the hinge line (car space)
            let (pc, ac) = (pw.transform_point3(pivot), pw.transform_vector3(Vec3::from(h.axis)).normalize_or_zero());
            let hinge_verts: Vec<u32> = verts.iter().copied().filter(|&vi| {
                let d = pos[vi as usize] - pc;
                (d - ac * d.dot(ac)).length() < HINGE141_R
            }).collect();
            hinged.push(Hinged {
                parent_world: pw,
                pivot,
                axis: Vec3::from(h.axis).normalize_or_zero(),
                max_angle: h.max_angle.clamp(0.3, 1.8),
                pivot_car: pw.transform_point3(pivot),
                door: car.doors.contains(&pi),
                side: fd.iter().find(|g| g.1.part == pi).map(|g| g.0.min(3)), // homie145
                verts,
                ajar: 0.0,
                hinge_verts, // play141b HINGE141
            });
        }
        log::info!(
            "car33 vdmg: {name} damage mesh {n} verts, {} panes, {} hinged ({} doors) hinge141 edge verts {:?}",
            panes.len(),
            hinged.len(),
            hinged.iter().filter(|h| h.door).count(),
            hinged.iter().map(|h| h.hinge_verts.len()).collect::<Vec<_>>()
        );
        Some(Self {
            offset: vec![Vec3::ZERO; n],
            base,
            base_fn,
            indices: geo.indices,
            draws,
            panes,
            hinged,
            doors: [0.0; 4], // homie145
            bmin: car.bbox_min,
            bmax: car.bbox_max,
            model: None,
            name,
            dirty: true,
            dents: 0,
            broken_panes: 0,
        })
    }

    pub fn model(&self) -> Option<&GpuModel> {
        self.model.as_ref()
    }

    /// One crash impact. `inward` = car-space direction INTO the car at the contact (the world
    /// contact normal rotated into car space); `point` = car-space contact point if known (else
    /// the bounds surface along -inward). Returns the car-space contact and the panes broken.
    pub fn hit(&mut self, inward: Vec3, point: Option<Vec3>, speed: f32) -> (Vec3, u32) {
        let inward = inward.normalize_or_zero();
        let centre = (self.bmin + self.bmax) * 0.5;
        if speed < DENT_MIN_SPEED || inward == Vec3::ZERO {
            return (centre, 0);
        }
        let half = (self.bmax - self.bmin) * 0.5;
        let c = match point {
            Some(p) if (p - centre).length() > 0.5 => p.clamp(self.bmin, self.bmax),
            _ => {
                let d = -inward;
                let t = (0..3).filter(|&k| d[k].abs() > 1e-4).map(|k| half[k] / d[k].abs()).fold(f32::MAX, f32::min);
                let mut p = centre + d * t.min(half.length());
                // Bumper / door height (a bit below the bounds centre).
                p.y = centre.y - 0.15 * half.y;
                p
            }
        };
        // GUESSED: depth / radius grow with the closing speed.
        let depth = ((speed - DENT_MIN_SPEED) * 0.022).clamp(0.02, 0.32);
        let radius = (0.55 + speed * 0.035).clamp(0.6, 1.5);
        let mut moved = 0usize;
        for (i, v) in self.base.iter().enumerate() {
            let p = Vec3::from(v.pos) + self.offset[i];
            let d = (p - c).length();
            if d >= radius {
                continue;
            }
            let x = 1.0 - d / radius;
            let w = x * x * (3.0 - 2.0 * x);
            let mut o = self.offset[i] + inward * depth * w * crumple(v.pos);
            // Crumpled metal sags a little too (GUESSED).
            o.y -= depth * w * 0.15;
            if o.length() > MAX_DENT {
                o = o.normalize() * MAX_DENT;
            }
            self.offset[i] = o;
            moved += 1;
        }
        let mut broke = 0;
        if speed >= GLASS_SPEED {
            let r = radius * 1.25;
            for p in self.panes.iter_mut().filter(|p| !p.broken) {
                if (p.centroid - c).length() < r {
                    p.broken = true;
                    broke += 1;
                }
            }
        }
        if speed >= HOOD_SPEED && inward.z.abs() > 0.6 {
            // Contact at the front (+Z) pops the hinged part at the front end, and vice versa.
            let front = c.z > centre.z;
            for h in self.hinged.iter_mut().filter(|h| !h.door) {
                let at_end = if front { h.pivot_car.z > centre.z - 0.2 * half.z } else { h.pivot_car.z < centre.z + 0.2 * half.z };
                if at_end {
                    let cap = if hinge141_on() { HINGE141_AJAR } else { 0.28 }; // play141b HINGE141
                    h.ajar = (h.ajar + 0.08 + (speed - HOOD_SPEED) * 0.012).min(cap);
                }
            }
        }
        self.broken_panes += broke;
        self.dents += 1;
        self.dirty = true;
        log::info!(
            "car33 vdmg: {} hit {speed:.1} m/s at ({:.2},{:.2},{:.2}) depth {depth:.2} r {radius:.2}: {moved} verts, {broke} panes broke ({} total)",
            self.name, c.x, c.y, c.z, self.broken_panes
        );
        (c, broke)
    }

    /// Break every pane (fire / wreck / explosion). Returns how many broke now.
    pub fn shatter_all(&mut self) -> u32 {
        let mut n = 0;
        for p in self.panes.iter_mut().filter(|p| !p.broken) {
            p.broken = true;
            n += 1;
        }
        if n > 0 {
            self.broken_panes += n;
            self.dirty = true;
        }
        n
    }

    /// Front door open fractions [driver (+X), passenger] (veh27 doors_open).
    pub fn set_doors(&mut self, f: [f32; 4]) { // homie145: 4 doors
        if f.iter().zip(&self.doors).any(|(a, b)| (a - b).abs() > 1e-4) {
            self.doors = f;
            self.dirty = true;
        }
    }

    /// Upload (first time) or rewrite the vertices after changes.
    pub fn sync(&mut self, renderer: &mut Renderer) {
        if !self.dirty && self.model.is_some() {
            return;
        }
        let n = self.base.len();
        let pos: Vec<Vec3> = (0..n).map(|i| Vec3::from(self.base[i].pos) + self.offset[i]).collect();
        let cur_fn = face_normals(&pos, &self.indices);
        let mut out: Vec<ModelVertex> = self.base.clone();
        for i in 0..n {
            out[i].pos = pos[i].into();
            if self.offset[i] != Vec3::ZERO {
                let nb = Vec3::from(self.base[i].normal);
                out[i].normal = (nb + (cur_fn[i] - self.base_fn[i]) * 1.5).normalize_or(nb).into();
            }
        }
        // Hinged parts: popped hood/trunk, swinging front doors.
        for h in &self.hinged {
            let frac = if h.door { h.side.map_or(0.0, |s| self.doors[s]) } else { h.ajar };
            if frac <= 1e-4 {
                continue;
            }
            let a = h.max_angle * frac.clamp(0.0, 1.0);
            let hm = Affine3A::from_translation(h.pivot) * Affine3A::from_quat(Quat::from_axis_angle(h.axis, a)) * Affine3A::from_translation(-h.pivot);
            let mut m = h.parent_world * hm * h.parent_world.inverse();
            // play141b HINGE141: swing about the DENTED hinge line (mean dent of the hinge-edge vertices)
            if hinge141_on() && !h.hinge_verts.is_empty() {
                let o: Vec3 = h.hinge_verts.iter().map(|&vi| self.offset[vi as usize]).sum::<Vec3>() / h.hinge_verts.len() as f32;
                if o != Vec3::ZERO {
                    m = Affine3A::from_translation(o) * m * Affine3A::from_translation(-o);
                }
            }
            for &vi in &h.verts {
                let v = &mut out[vi as usize];
                v.pos = m.transform_point3(Vec3::from(v.pos)).into();
                v.normal = m.transform_vector3(Vec3::from(v.normal)).into();
            }
        }
        // Broken panes collapse to their centroid (gone).
        for p in self.panes.iter().filter(|p| p.broken) {
            let c: [f32; 3] = p.centroid.into();
            for &vi in &p.verts {
                out[vi as usize].pos = c;
            }
        }
        match &self.model {
            Some(m) => {
                renderer.write_model_vertices(m, 0, bytemuck::cast_slice(&out));
            }
            None => {
                self.model = renderer.upload_model(&self.name, &out, &self.indices, &self.draws);
            }
        }
        self.dirty = false;
    }
}
