// SPDX-License-Identifier: Apache-2.0
// sr2veh42: new file - SR2 PC shared vehicle components (externalized_components.vcomp_pc +
// .g_vcomp_pc in meshes.vpp_pc): tires (000..006), rims (R1xx/R2xx), hubcaps (H6xx),
// spinners (S4xx). Same 0x424BD00D mesh blocks / GPU tiling as car_pc (sr2_vehicle).
// VERIFIED (retail): header +0x20 texture count, +0x24 texture-name offset table,
// +0x2c component count (99), +0x30 first of `count` packed C strings; 99 mesh blocks,
// component i = i-th block in file order (Codex s25-sr2_vehmat + test sr2veh42_vcomp).
// Component mesh space: wheel centre at the origin, axle along x (GUESSED from bounding
// spheres: centre x ~ -0.126 = tire offset towards the outside of a left wheel).

use crate::bytes::{ParseError, Result};
use crate::sr2_tables::Sr2Install;
use crate::sr2_vehicle::{decode_blocks, Sr2MeshBlock};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sr2VcompComponent {
    pub name: String,
    pub block: Sr2MeshBlock,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sr2Vcomp {
    pub textures: Vec<String>,
    /// sr2veh42: material block at header +0x28 (same format as car_pc +0x30, 35 records on
    /// retail); submesh `material` indexes it. None when sr2_material rejects it.
    pub materials: Option<crate::sr2_material::Sr2MaterialBlock>,
    /// Raw material record count (u32 at the block start).
    pub material_count: u32,
    pub components: Vec<Sr2VcompComponent>,
}

impl Sr2Vcomp {
    pub fn get(&self, i: usize) -> Option<&Sr2VcompComponent> {
        self.components.get(i)
    }
    pub fn find(&self, name: &str) -> Option<usize> {
        self.components.iter().position(|c| c.name.eq_ignore_ascii_case(name))
    }
}

fn bad(s: String) -> ParseError {
    ParseError::Invalid(s)
}
fn u32_at(d: &[u8], at: usize) -> Result<u32> {
    d.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or(ParseError::Eof { offset: at, wanted: 4, len: d.len() })
}
fn cstr(d: &[u8], at: usize) -> Result<String> {
    let s = d.get(at..).ok_or(ParseError::Eof { offset: at, wanted: 1, len: d.len() })?;
    let e = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    Ok(s[..e].iter().map(|&b| b as char).collect())
}

pub fn parse_sr2_vcomp(cpu: &[u8], gpu: &[u8]) -> Result<Sr2Vcomp> {
    let ntex = u32_at(cpu, 0x20)? as usize;
    let tt = u32_at(cpu, 0x24)? as usize;
    let n = u32_at(cpu, 0x2c)? as usize;
    let mut p = u32_at(cpu, 0x30)? as usize;
    if ntex > 4096 || n > 4096 {
        return Err(bad(format!("vcomp: {ntex} textures / {n} components")));
    }
    let mut textures = Vec::new();
    for i in 0..ntex {
        textures.push(cstr(cpu, u32_at(cpu, tt + 4 * i)? as usize)?);
    }
    let mut names = Vec::new();
    for _ in 0..n {
        let s = cstr(cpu, p)?;
        p += s.len() + 1;
        names.push(s);
    }
    let (blocks, badn, _) = decode_blocks(cpu, gpu)?;
    if badn > 0 || blocks.len() != n {
        return Err(bad(format!("vcomp: {} blocks ({badn} bad) for {n} components", blocks.len())));
    }
    let moff = u32_at(cpu, 0x28)? as usize;
    let material_count = u32_at(cpu, moff)?;
    let materials = crate::sr2_material::parse_material_block(cpu, moff).ok();
    Ok(Sr2Vcomp { textures, materials, material_count, components: names.into_iter().zip(blocks).map(|(name, block)| Sr2VcompComponent { name, block }).collect() })
}

pub fn load_sr2_vcomp_from(inst: &Sr2Install) -> Result<Sr2Vcomp> {
    let c = inst.read("externalized_components.vcomp_pc").ok_or_else(|| bad("externalized_components.vcomp_pc not found".into()))?;
    let g = inst.read("externalized_components.g_vcomp_pc").ok_or_else(|| bad("externalized_components.g_vcomp_pc not found".into()))?;
    parse_sr2_vcomp(&c, &g)
}

/// The shared components from the default install (cached).
pub fn load_sr2_vcomp() -> Result<&'static Sr2Vcomp> {
    use std::sync::OnceLock;
    static V: OnceLock<std::result::Result<Sr2Vcomp, String>> = OnceLock::new();
    V.get_or_init(|| {
        let inst = Sr2Install::find_default().ok_or("SR2 install not found".to_string())?;
        load_sr2_vcomp_from(&inst).map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(|e| bad(e.clone()))
}

/// sr2veh42: GUESSED stock wheel until Codex sr2_stockwheel42 answers: tire W_000 (component
/// "000") + rim R_100 (first Rim_Element of vehicle_wheel_groups Family001).
pub const SR2_STOCK_TIRE: &str = "000";
pub const SR2_STOCK_RIM: &str = "R100";

impl Sr2Vcomp {
    /// The named components merged into one mesh in wheel space (centre at origin, axle x).
    /// Submesh materials are vcomp-local (sr2tex42: resolve against `textures`). `lod` is
    /// clamped per component.
    pub fn wheel_lod(&self, names: &[&str], lod: usize) -> crate::sr2_vehicle::Sr2Lod {
        let mut out = crate::sr2_vehicle::Sr2Lod::default();
        for n in names {
            let Some(c) = self.find(n).and_then(|i| self.get(i)) else { continue };
            let Some(l) = c.block.lods.get(lod.min(c.block.lods.len().saturating_sub(1))) else { continue };
            let base = out.vertices.len() as u32;
            let ib = out.indices.len() as u32;
            out.vertices.extend(l.vertices.iter().cloned());
            out.indices.extend(l.indices.iter().map(|i| i + base));
            out.submeshes.extend(l.submeshes.iter().map(|s| crate::sr2_vehicle::Sr2Submesh { first_index: s.first_index + ib, ..s.clone() }));
        }
        out
    }
    /// Stock (GUESSED) wheel mesh in wheel space.
    pub fn stock_wheel(&self, lod: usize) -> crate::sr2_vehicle::Sr2Lod {
        self.wheel_lod(&[SR2_STOCK_TIRE, SR2_STOCK_RIM], lod)
    }
    /// Radius of a tire component = half its LOD0 y extent (000..006: 0.317 m).
    pub fn tire_radius(&self, name: &str) -> Option<f32> {
        let c = self.get(self.find(name)?)?;
        let (lo, hi) = c.block.lods.first()?.bbox()?;
        Some(0.5 * (hi[1] - lo[1]))
    }
}

/// Wheel components picked for a vehicle (vcomp names). // sr2veh42
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sr2WheelPick {
    pub tire: String,
    pub rim: Option<String>,
    pub hubcap: Option<String>,
    pub spinner: Option<String>,
}

impl Sr2WheelPick {
    pub fn names(&self) -> Vec<&str> {
        let mut v = vec![self.tire.as_str()];
        v.extend([&self.rim, &self.hubcap, &self.spinner].into_iter().flatten().map(|s| s.as_str()));
        v
    }
}

/// "R_100_F" / "H_600_R" / "S_None_F" -> "R100" / "H600" / None.
fn xname(s: &str) -> Option<String> {
    let p: Vec<&str> = s.trim().split('_').collect();
    if p.len() < 2 || p[1].eq_ignore_ascii_case("none") {
        return None;
    }
    Some(format!("{}{}", p[0], p[1]))
}

/// Stock wheel of a vehicle. GUESSED (retail tables hold no explicit stock pick, Codex
/// s25-sr2_stockwheel42): tire = first W_NNN in <car>_cust.xtbl Externalized_Components
/// (preferring *_F_Reg_Profile), rim + hubcap/spinner = first entries of the car's first
/// Externalized_Wheel_Groups family in vehicle_wheel_groups.xtbl. Falls back to 000 + R100.
pub fn stock_wheel_pick(inst: &Sr2Install, vehicle: &str) -> Sr2WheelPick {
    let mut pick = Sr2WheelPick { tire: SR2_STOCK_TIRE.into(), rim: Some(SR2_STOCK_RIM.into()), ..Default::default() };
    let Ok(cust) = inst.xtbl(&format!("{vehicle}_cust")) else { return pick };
    let mut comps = Vec::new();
    let mut family = None;
    cust.root.walk(&mut |e, _| {
        if e.name == "Externalized_Component" {
            comps.push(e.text().trim().to_string());
        }
        if e.name == "Group" && family.is_none() {
            family = Some(e.text().trim().to_string());
        }
    });
    let tire = comps.iter().find(|c| c.ends_with("_F_Reg_Profile")).or(comps.first());
    if let Some(t) = tire.and_then(|t| t.strip_prefix("W_")).and_then(|t| t.get(..3)) {
        pick.tire = t.to_string();
    }
    let (Some(fam), Ok(groups)) = (family, inst.xtbl("vehicle_wheel_groups")) else { return pick };
    let Some(g) = groups.get(&fam) else { return pick };
    let first = |path: &str, field: &str| g.at(path).and_then(|grid| grid.children.first()).and_then(|e| e.get(field)).and_then(xname);
    if let Some(r) = first("Rims_Grid", "Front_Rim") {
        pick.rim = Some(r);
    }
    pick.hubcap = first("Hubcaps_Spinners_Grid", "Front_Hubcap");
    pick.spinner = first("Hubcaps_Spinners_Grid", "Front_Spinner");
    pick
}

/// Car with its wheels placed (vehicle default variant parts + stock wheel at every anchor,
/// anchor rotation applied so right-side wheels face out). Wheel submesh materials get
/// 0x8000 | vcomp material so callers can tell them apart. // sr2veh42
pub fn assemble_with_wheels(v: &crate::sr2_vehicle::Sr2Vehicle, vc: &Sr2Vcomp, lod: usize) -> crate::sr2_vehicle::Sr2Lod {
    assemble_with_wheel_names(v, vc, lod, &[SR2_STOCK_TIRE, SR2_STOCK_RIM])
}

/// assemble_with_wheels with explicit components (e.g. stock_wheel_pick(..).names()). // sr2veh42
pub fn assemble_with_wheel_names(v: &crate::sr2_vehicle::Sr2Vehicle, vc: &Sr2Vcomp, lod: usize, names: &[&str]) -> crate::sr2_vehicle::Sr2Lod {
    let mut out = v.assemble_default(lod);
    if v.is_bike() {
        return out;
    }
    let w = vc.wheel_lod(names, lod);
    for wh in &v.wheels {
        let base = out.vertices.len() as u32;
        let ib = out.indices.len() as u32;
        let r = &wh.rot;
        for vx in &w.vertices {
            let mut n = vx.clone();
            let m = |p: &[f32; 3]| [r[0] * p[0] + r[1] * p[1] + r[2] * p[2], r[3] * p[0] + r[4] * p[1] + r[5] * p[2], r[6] * p[0] + r[7] * p[1] + r[8] * p[2]];
            let p = m(&vx.pos);
            n.pos = [p[0] + wh.pos[0], p[1] + wh.pos[1], p[2] + wh.pos[2]];
            n.normal = m(&vx.normal);
            out.vertices.push(n);
        }
        out.indices.extend(w.indices.iter().map(|i| i + base));
        out.submeshes.extend(w.submeshes.iter().map(|s| crate::sr2_vehicle::Sr2Submesh { first_index: s.first_index + ib, index_count: s.index_count, material: 0x8000 | s.material }));
    }
    out
}

/// Ready-to-call for traffic cars: the vehicle's stock wheel pick (GUESSED rule, see
/// stock_wheel_pick) and its merged mesh in wheel space (axle x, centre origin; rotate by
/// Sr2Wheel.rot, place at Sr2Wheel.pos). Submesh `material` = index into
/// `load_sr2_vcomp()?.materials` (resolve textures with sr2_assets::draw_for(m, &vc.textures)).
/// Cached install + vcomp; None when SR2 is not installed. // sr2veh42
pub fn stock_wheel_for(vehicle: &str, lod: usize) -> Option<(Sr2WheelPick, crate::sr2_vehicle::Sr2Lod)> {
    let vc = load_sr2_vcomp().ok()?;
    let inst = crate::sr2_vehicle::install()?;
    let pick = stock_wheel_pick(inst, vehicle);
    let l = vc.wheel_lod(&pick.names(), lod);
    (!l.indices.is_empty()).then_some((pick, l))
}
