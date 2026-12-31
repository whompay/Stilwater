// SPDX-License-Identifier: Apache-2.0
//! Assembled car: body + every part placed through the part hierarchy, wheel
//! descriptions for physics, locators. Everything here is in ENGINE space
//! (right-handed, Y up, `x = -x_game`, car front = +Z, driver side = +X).

use glam::{Affine3A, Mat3, Quat, Vec3};

use crate::car::{CarFile, Hinge, PartKind};
use crate::material::{self, Material};
use crate::mesh::{Geometry, Locator};
use crate::Result;

/// Mirror a game-space vector into engine space.
pub fn mirror(v: [f32; 3]) -> Vec3 {
    Vec3::new(-v[0], v[1], v[2])
}

/// Engine-space local transform of a part (game rows = local axes in parent space).
fn part_local(rotation: &[[f32; 3]; 3], translation: [f32; 3]) -> Affine3A {
    // Game: p_parent = x*row0 + y*row1 + z*row2 + t, i.e. columns = rows.
    let m = Mat3::from_cols(
        Vec3::from(rotation[0]),
        Vec3::from(rotation[1]),
        Vec3::from(rotation[2]),
    );
    let s = Mat3::from_diagonal(Vec3::new(-1.0, 1.0, 1.0));
    Affine3A::from_mat3_translation(s * m * s, mirror(translation))
}

#[derive(Clone, Debug)]
pub struct CarPart {
    pub index: usize,
    pub kind: PartKind,
    pub parent: Option<usize>,
    pub flags: u32,
    /// Relative to the parent (or the body).
    pub local: Affine3A,
    /// Relative to the car origin (rest pose).
    pub world: Affine3A,
    /// Geometry in the part's own space.
    pub geometry: Geometry,
    /// Engine-space hinge (axis/pivot in the parent's space).
    pub hinge: Option<Hinge>,
    pub bbox_min: Vec3,
    pub bbox_max: Vec3,
    /// Number of collision shapes the part references.
    pub collision_shapes: usize,
    /// False for alternate wheel sets (see [`Car::alternate_wheels`]) and their
    /// children: not part of the default look.
    pub visible: bool,
}

/// One wheel, for rendering and the raycast vehicle.
#[derive(Clone, Debug)]
pub struct WheelDesc {
    /// Part index of the wheel mesh.
    pub part: usize,
    /// Wheel centre at rest, car space (this is the suspension hardpoint at
    /// rest length; the ray starts `spring_length` above it).
    pub position: Vec3,
    pub radius: f32,
    pub width: f32,
    /// From the part kind (2 = steered).
    pub steered: bool,
    /// Engine +X side = left (driver side).
    pub left: bool,
    /// Axle number, 0 = front-most.
    pub axle: usize,
    /// Child parts that spin/steer with the wheel (hubs).
    pub hubs: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct Car {
    pub name: String,
    pub body: Geometry,
    pub parts: Vec<CarPart>,
    /// Default wheels, sorted by axle (front first), left before right.
    pub wheels: Vec<WheelDesc>,
    /// Wheel parts of alternate wheel sets (hidden by default).
    pub alternate_wheels: Vec<WheelDesc>,
    pub locators: Vec<Locator>,
    pub materials: Vec<Material>,
    pub texture_names: Vec<String>,
    pub doors: Vec<usize>,
    pub bbox_min: Vec3,
    pub bbox_max: Vec3,
    /// rend150 CARVAR150: retail Base_Paint_Color choices per material id (gamma space), and the variant that was built.
    pub paint_choices: Vec<(u32, Vec<[f32; 4]>)>,
    pub variant: Option<String>,
}

impl Car {
    pub fn from_file(name: &str, data: &[u8]) -> Result<Self> {
        let file = crate::car::parse(data)?;
        Self::from_car_file(name, &file, data)
    }

    /// rend150 CARVAR150: like [`Car::from_file`], built as one retail variant of the car.
    pub fn from_file_outfit(name: &str, data: &[u8], outfit: Option<&crate::mesh::Outfit>) -> Result<Self> {
        let file = crate::car::parse(data)?;
        let car = Self::build(name, &file, data, outfit)?;
        // A variant that leaves the car without wheels cannot be right: use the whole mesh set.
        if outfit.is_some() && (car.wheels.len() < 4 || car.body.indices.is_empty()) {
            let full = Self::build(name, &file, data, None)?;
            if full.wheels.len() > car.wheels.len() || car.body.indices.is_empty() {
                return Ok(full);
            }
        }
        Ok(car)
    }

    pub fn from_car_file(name: &str, file: &CarFile, data: &[u8]) -> Result<Self> {
        Self::build(name, file, data, None)
    }

    fn build(name: &str, file: &CarFile, data: &[u8], outfit: Option<&crate::mesh::Outfit>) -> Result<Self> {
        let mat_ids: Vec<u32> = file.materials.iter().map(|m| m.id).collect(); // rend150
        let body = file.body.geometry_outfit(data, outfit, &mat_ids)?;
        let mut parts: Vec<CarPart> = Vec::with_capacity(file.parts.len());
        for p in &file.parts {
            let local = part_local(&p.rotation, p.translation);
            let hinge = p.hinge.map(|h| Hinge {
                axis: mirror(h.axis).into(),
                pivot: mirror(h.pivot).into(),
                max_angle: h.max_angle,
            });
            let (mut a, mut b) = (mirror(p.mesh.bbox_min), mirror(p.mesh.bbox_max));
            let geometry = p.mesh.geometry_outfit(data, outfit, &mat_ids)?;
            // rend150: a part whose every region is off in this variant is not there; bounds follow what is left.
            let shown = outfit.is_none() || !geometry.indices.is_empty() || p.mesh.submeshes.iter().all(|s| s.regions.is_empty());
            if outfit.is_some() && !geometry.positions.is_empty() {
                a = geometry.positions.iter().fold(Vec3::splat(f32::MAX), |m, v| m.min(Vec3::from(*v)));
                b = geometry.positions.iter().fold(Vec3::splat(f32::MIN), |m, v| m.max(Vec3::from(*v)));
            }
            parts.push(CarPart {
                index: p.index,
                kind: p.kind,
                parent: p.parent,
                flags: p.flags,
                local,
                world: local,
                geometry,
                hinge,
                bbox_min: a.min(b),
                bbox_max: a.max(b),
                collision_shapes: p.shape_list.len(),
                visible: shown,
            });
        }
        // Parents can come after children; resolve recursively (chains are
        // acyclic, checked by the parser).
        for i in 0..parts.len() {
            let mut world = parts[i].local;
            let mut cur = parts[i].parent;
            while let Some(c) = cur {
                world = parts[c].local * world;
                cur = parts[c].parent;
            }
            parts[i].world = world;
        }
        // rend150: children of a part that is not there go with it.
        for _ in 0..4 {
            for i in 0..parts.len() {
                if parts[i].visible && parts[i].parent.is_some_and(|q| !parts[q].visible) {
                    parts[i].visible = false;
                }
            }
        }
        let mut wheels: Vec<WheelDesc> = parts
            .iter()
            .filter(|p| p.kind.is_wheel() && p.visible)
            .map(|p| {
                let size = p.bbox_max - p.bbox_min;
                // The wheel's spin axis is X: radius from the Y/Z extents; the
                // part origin is the wheel centre (bbox centred on it in Y/Z).
                let position = p.world.translation.into();
                WheelDesc {
                    part: p.index,
                    position,
                    radius: 0.5 * size.y.max(size.z),
                    width: size.x,
                    steered: p.kind == PartKind::SteeredWheel,
                    left: Vec3::from(position).x > 0.0,
                    axle: 0,
                    hubs: parts
                        .iter()
                        .filter(|c| c.parent == Some(p.index) && c.visible)
                        .map(|c| c.index)
                        .collect(),
                }
            })
            .collect();
        // Axles: group wheels by Z (within 0.3 m), front (+Z) first.
        let mut zs: Vec<f32> = wheels.iter().map(|w| w.position.z).collect();
        zs.sort_by(|a, b| b.total_cmp(a));
        let mut axle_z: Vec<f32> = Vec::new();
        for z in zs {
            if axle_z.last().is_none_or(|&l| (l - z).abs() > 0.3) {
                axle_z.push(z);
            }
        }
        for w in &mut wheels {
            w.axle = axle_z.iter().position(|&z| (z - w.position.z).abs() <= 0.3).unwrap_or(0);
        }
        wheels.sort_by(|a, b| a.axle.cmp(&b.axle).then(b.left.cmp(&a.left)));
        // Some cars carry two wheel sets on the same hardpoints (e.g.
        // suv_4dr_luxury01: stock wheels and a bigger, lowered off-road set; a
        // customisation variant). Keep one per (axle, side, nearby x): prefer
        // the wheel that has collision shapes, then hubs.
        let mut alternate_wheels = Vec::new();
        let mut kept: Vec<WheelDesc> = Vec::new();
        for w in wheels {
            let score = |w: &WheelDesc| {
                (parts[w.part].collision_shapes > 0) as u8 * 2 + (!w.hubs.is_empty()) as u8
            };
            if let Some(k) = kept
                .iter_mut()
                .find(|k| k.axle == w.axle && k.left == w.left && (k.position.x - w.position.x).abs() < 0.3)
            {
                if score(&w) > score(k) {
                    alternate_wheels.push(std::mem::replace(k, w));
                } else {
                    alternate_wheels.push(w);
                }
            } else {
                kept.push(w);
            }
        }
        let wheels = kept;
        let hidden: Vec<usize> = alternate_wheels.iter().map(|w| w.part).collect();
        for i in 0..parts.len() {
            let mut cur = Some(i);
            while let Some(c) = cur {
                if hidden.contains(&c) {
                    parts[i].visible = false;
                    break;
                }
                cur = parts[c].parent;
            }
        }
        let locators = file
            .body
            .locators
            .iter()
            .map(|l| {
                let q = l.rotation;
                Locator {
                    name: l.name.clone(),
                    flags: l.flags,
                    position: mirror(l.position).into(),
                    // Reflection across X: (x, y, z, w) -> (x, -y, -z, w).
                    rotation: [q[0], -q[1], -q[2], q[3]],
                }
            })
            .collect();
        let mut bbox_min = Vec3::splat(f32::MAX);
        let mut bbox_max = Vec3::splat(f32::MIN);
        for p in body.positions.iter() {
            bbox_min = bbox_min.min(Vec3::from(*p));
            bbox_max = bbox_max.max(Vec3::from(*p));
        }
        for part in parts.iter().filter(|p| p.visible) {
            for p in &part.geometry.positions {
                let v = part.world.transform_point3(Vec3::from(*p));
                bbox_min = bbox_min.min(v);
                bbox_max = bbox_max.max(v);
            }
        }
        // rend150: Base_Paint_Color (0x3e344564) choices of every material (same lists repeat in every part mesh).
        let mut paint_choices: Vec<(u32, Vec<[f32; 4]>)> = Vec::new();
        for m in std::iter::once(&file.body).chain(file.parts.iter().map(|p| &p.mesh)) {
            for (id, param, vals) in &m.tints {
                if *param == 0x3e34_4564 && !vals.is_empty() && !paint_choices.iter().any(|(i, _)| i == id) {
                    paint_choices.push((*id, vals.clone()));
                }
            }
        }
        Ok(Self {
            name: name.to_owned(),
            body,
            wheels,
            alternate_wheels,
            locators,
            materials: file.materials.clone(),
            texture_names: file.texture_names.clone(),
            doors: file.doors.iter().copied().filter(|&d| parts.get(d).is_none_or(|p| p.visible)).collect(), // rend150
            parts,
            paint_choices,
            variant: outfit.map(|o| o.name.clone()),
            bbox_min,
            bbox_max,
        })
    }

    /// Body plus every part at its rest transform, as one mesh (car space).
    pub fn merged(&self) -> Geometry {
        let mut g = self.body.clone();
        for p in self.parts.iter().filter(|p| p.visible) {
            let mut pg = p.geometry.clone();
            pg.transform(&p.world);
            g.append(&pg);
        }
        g
    }

    /// Base colour texture name of a material (placeholders `missing*` skipped).
    pub fn diffuse_texture(&self, material: usize) -> Option<&str> {
        let m = self.materials.get(material)?;
        let t = m.texture(material::DIFFUSE)?;
        let name = self.texture_names.get(t as usize)?;
        (!name.to_ascii_lowercase().starts_with("missing")).then_some(name.as_str())
    }

    /// cars25: texture name in any slot of a material (`missing*` / `flat-normalmap` = none).
    pub fn slot_texture(&self, material: usize, slot: u32) -> Option<&str> {
        let m = self.materials.get(material)?;
        let t = m.texture(slot)?;
        let name = self.texture_names.get(t as usize)?;
        let l = name.to_ascii_lowercase();
        (!l.starts_with("missing") && !l.starts_with("flat-normal")).then_some(name.as_str())
    }

    /// cars25: first component of a material shader constant.
    pub fn constant(&self, material: usize, hash: u32) -> Option<f32> {
        self.materials.get(material)?.constants.iter().find(|(h, _)| *h == hash).map(|(_, v)| v[0])
    }

    /// Decal/livery overlay texture of a material, if any.
    pub fn decal_texture(&self, material: usize) -> Option<&str> {
        let m = self.materials.get(material)?;
        let t = m.texture(material::DECAL)?;
        let name = self.texture_names.get(t as usize)?;
        (!name.to_ascii_lowercase().starts_with("missing")).then_some(name.as_str())
    }

    pub fn locator(&self, name: &str) -> Option<&Locator> {
        self.locators.iter().find(|l| l.name.eq_ignore_ascii_case(name))
    }

    /// Rotation of a locator as a quaternion.
    pub fn locator_rotation(l: &Locator) -> Quat {
        Quat::from_xyzw(l.rotation[0], l.rotation[1], l.rotation[2], l.rotation[3])
    }
}
