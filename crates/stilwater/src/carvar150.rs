// SPDX-License-Identifier: Apache-2.0
//! rend150 CARVAR150 (SR1_ISSUES #190 taxi patchy, #204 cars look off): retail car variants.
//!
//! VERIFIED (car_4dr_taxi01 + car_4dr_standard03, _agents/render12/rend150/car_regions.py): every SR1 car mesh carries the same
//! region table as the character meshes (VID -> strip ranges + alternative materials) and `<car>.xtbl` (variants.vpp) lists the
//! variants: a weight, VID groups with percent chances (hoods, bumpers, wheels, spoilers ...) and material groups whose names hash
//! to the material ids (taxi: EagleLine yellow / TNA maroon / BigWilly black). We drew every region of every variant at once with
//! the first material of each: three hoods, bumpers and wheel sets inside each other and three taxi liveries mixed on one body.
//! Now one variant per car type is picked (retail weights; the pick per type is fixed by its name, GUESSED: retail rolls per car),
//! and each car takes one of the retail Base_Paint_Color choices of its body paint instead of our made-up colours.
//! STILWATER_CARVAR150=0 = old. QA: STILWATER_CARVAR150_PICK=<variant name> forces a variant, _SEED=<n> re-rolls.

use sr_tables::{Element, Table};
use sr_vehicle::{Car, Outfit};

pub fn on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_CARVAR150").map_or(true, |v| v.trim() != "0"))
}

thread_local! {
    /// fix176 TRAIN176: this thread builds the named variant (the El train needs both of its variants).
    pub(crate) static FORCE176: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

struct Rng(u32);
impl Rng {
    /// 0..100
    fn percent(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1u32 << 24) as f32 * 100.0
    }
}

fn vids(t: &str) -> impl Iterator<Item = u32> + '_ {
    t.split(|c: char| !c.is_ascii_digit()).filter_map(|x| x.parse().ok())
}

/// Material names of one `<Material_chance>`: comma separated, brackets only group them.
fn mats(t: &str) -> impl Iterator<Item = u32> + '_ {
    t.split([',', '(', ')']).map(str::trim).filter(|x| !x.is_empty()).map(|x| sr_hash::volition_crc(x.as_bytes()))
}

/// One option by chance. `rest_is_none`: chances are percent, a sum under 100 leaves the group off (hud142 rule).
fn pick<'a>(opts: &[&'a Element], rng: &mut Rng, rest_is_none: bool) -> Option<&'a Element> {
    let chance = |e: &Element| e.f32_at("Chance").unwrap_or(0.0).max(0.0);
    let total: f32 = opts.iter().map(|e| chance(e)).sum();
    if total <= 0.0 {
        return if rest_is_none { None } else { opts.first().copied() };
    }
    let scale = if rest_is_none { total.max(100.0) } else { total };
    let mut r = rng.percent() * 0.01 * scale;
    for e in opts {
        r -= chance(e);
        if r < 0.0 {
            return Some(e);
        }
    }
    if scale > total { None } else { opts.iter().rev().copied().find(|e| chance(e) > 0.0) }
}

fn children<'a>(e: &'a Element, path: &str) -> Vec<&'a Element> {
    e.path(path).map(|c| c.children.iter().collect()).unwrap_or_default()
}

/// A car built as its variant. One body per type also has to serve missions (rear seats), so a roll that drops doors the full
/// mesh has (car_4dr_luxury01: coupe or sedan, 50 / 50) is rolled again (GUESSED; retail rolls per car).
pub fn build(xtbl: Option<Vec<u8>>, name: &str, data: &[u8]) -> sr_vehicle::Result<Car> {
    let full = Car::from_file(name, data)?;
    let Some(x) = xtbl.filter(|_| on()) else { return Ok(full) };
    let mut first = None;
    for roll in 0..12 {
        let Some(o) = outfit(&x, name, roll) else { break };
        let car = Car::from_file_outfit(name, data, Some(&o))?;
        if car.doors.len() >= full.doors.len() {
            first = Some(car);
            break;
        }
        first.get_or_insert(car);
    }
    let Some(car) = first else { return Ok(full) };
    log::info!("carvar150: {name} built as {:?}: {} of {} parts, {} paint choices", car.variant, car.parts.iter().filter(|p| p.visible).count(), car.parts.len(), body_id(&car).and_then(|b| choices(&car, b)).map_or(0, |c| c.len()));
    Ok(car)
}

/// The variant of roll `roll` from the car's table.
fn outfit(xtbl: &[u8], name: &str, roll: u32) -> Option<Outfit> {
    let table = Table::parse(name, xtbl).ok()?;
    let variants = children(table.records().first()?, "Variants");
    let mut o = Outfit::default();
    for v in &variants {
        for g in children(v, "Variant_IDs") {
            for c in children(g, "Vid_chances") {
                o.mentioned.extend(vids(c.text_at("VID_list").unwrap_or("")));
            }
        }
        for g in children(v, "Materials") {
            for c in children(g, "Material_chances") {
                o.materials_mentioned.extend(mats(c.text_at("Name").unwrap_or("")));
            }
        }
    }
    let seed: u32 = std::env::var("STILWATER_CARVAR150_SEED").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    let mut rng = Rng(sr_hash::volition_crc(name.to_ascii_lowercase().as_bytes()) ^ seed.wrapping_add(roll.wrapping_mul(101)).wrapping_mul(0x9e37_79b9));
    let forced = FORCE176.with(|f| f.borrow().clone()).or_else(|| std::env::var("STILWATER_CARVAR150_PICK").ok()); // fix176
    let weight = |e: &Element| e.f32_at("Weight").unwrap_or(0.0).max(0.0);
    let total: f32 = variants.iter().map(|v| weight(v)).sum();
    let mut r = rng.percent() * 0.01 * total;
    let v = forced
        .and_then(|f| variants.iter().copied().find(|v| v.text_at("Name").is_some_and(|n| n.trim().eq_ignore_ascii_case(f.trim()))))
        .or_else(|| variants.iter().copied().find(|v| { r -= weight(v); r < 0.0 }))
        .or_else(|| variants.first().copied())?;
    o.name = v.text_at("Name").unwrap_or("?").trim().to_string();
    for g in children(v, "Variant_IDs") {
        if let Some(c) = pick(&children(g, "Vid_chances"), &mut rng, true) {
            o.vids.extend(vids(c.text_at("VID_list").unwrap_or("")));
        }
    }
    for g in children(v, "Materials") {
        if let Some(c) = pick(&children(g, "Material_chances"), &mut rng, false) {
            o.materials.extend(mats(c.text_at("Name").unwrap_or("")));
        }
    }
    let mut l: Vec<u32> = o.vids.iter().copied().collect();
    l.sort_unstable();
    log::debug!("carvar150: {name} = '{}' vids {l:?} ({} of {} materials named)", o.name, o.materials.len(), o.materials_mentioned.len());
    Some(o)
}

/// Car material id of the body paint: the paint material with the most triangles on the visible parts.
pub(crate) fn body_id(car: &Car) -> Option<u32> {
    use sr_vehicle::material::{PAINT_SHADER, PAINT2_SHADER};
    let mut n: Vec<(u32, u32)> = Vec::new();
    for g in std::iter::once(&car.body).chain(car.parts.iter().filter(|p| p.visible).map(|p| &p.geometry)) {
        for &(_, count, m) in &g.draws {
            let Some(mat) = car.materials.get(m as usize) else { continue };
            if mat.shader != PAINT_SHADER && mat.shader != PAINT2_SHADER { continue; }
            match n.iter_mut().find(|e| e.0 == mat.id) {
                Some(e) => e.1 += count,
                None => n.push((mat.id, count)),
            }
        }
    }
    // the body is the biggest paint with a colour list. Cars without any list (police, semi) keep every material's own
    // Base_Paint_Color (None): their biggest paint material can be the wheels.
    n.iter().filter(|e| choices(car, e.0).is_some()).max_by_key(|e| e.1).map(|e| e.0)
}

fn choices(car: &Car, id: u32) -> Option<&[[f32; 4]]> {
    car.paint_choices.iter().find(|(i, _)| *i == id).map(|(_, v)| v.as_slice())
}

/// Does material `m` take the body colour of a variant car (same material name, or the same list of paint choices)?
pub(crate) fn is_body(car: &Car, m: usize) -> bool {
    let (Some(body), Some(id)) = (body_id(car), car.materials.get(m).map(|x| x.id)) else { return false };
    id == body || choices(car, body).is_some_and(|c| choices(car, id) == Some(c))
}

/// Paint (gamma space: sr-render paint_alpha decodes it) of car number `n` of this type: one of the retail choices ([1; 3] = no body colour list). None = not a variant car.
pub(crate) fn paint(car: &Car, n: u64) -> Option<[f32; 3]> {
    car.variant.as_ref()?;
    let Some(c) = body_id(car).and_then(|b| choices(car, b)).filter(|c| !c.is_empty()) else { return Some([1.0; 3]) };
    let c = c[(n.wrapping_mul(2_654_435_761) >> 12) as usize % c.len()];
    Some([0, 1, 2].map(|i| c[i].clamp(0.0, 1.0)))
}
