//! look81: SR2 boat / heli look (session 81): retail paint of flow62 vehicles + siren lamps on the drawn hull xform.
//! STILWATER_LOOK81 DEFAULT ON (user-path boat cp job 10124 d_on shots LOOKED; =0 old).

pub(crate) fn on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_LOOK81").map_or(true, |v| v.trim() != "0"))
}

use glam::Mat4;
use std::collections::HashMap;
use std::sync::Mutex;

/// mission vehicle kind (lower case) -> retail cts 'Variant' (tss01: boat_speed01 'Police', boat_yacht02 'TSS01'). First seen wins
/// (flow62 loads one model per kind). VERIFIED tss01.cts (probe 10121).
static VARIANTS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
/// vehicle name -> drawn hull xform minus xform62 (sea79 swell / rotor77 tilt), from the last flow62 push
static DELTA: Mutex<Option<HashMap<String, Mat4>>> = Mutex::new(None);
/// vehicle name -> hull draw xform of THIS frame (after the mission step moved the vehicles)
static POSE: Mutex<Option<HashMap<String, Mat4>>> = Mutex::new(None);

/// sr2_mission (cts vehicles): remember the retail Variant of a vehicle kind.
pub(crate) fn set_variant(kind: &str, variant: Option<&str>) {
    let (Some(v), false) = (variant.map(str::trim).filter(|v| !v.is_empty()), kind.is_empty()) else { return };
    if let Ok(mut m) = VARIANTS.lock() { m.get_or_insert_with(Default::default).entry(kind.to_ascii_lowercase()).or_insert_with(|| v.to_string()); }
}
/// retail Variant of a mission vehicle kind (LOOK81 on only).
pub(crate) fn variant(kind: &str) -> Option<String> {
    if !on() { return None; }
    VARIANTS.lock().ok()?.as_ref()?.get(&kind.to_ascii_lowercase()).cloned()
}
/// flow62 livery: LOOK81 on -> Some(mission Variant, or "" = heaviest retail variant) so livery71v resolves the retail colour
/// slots (police helis: no cts Variant -> 'Police' Weight 100: Body1 Gloss Ultra Bright White, Body2 Jet Black, Body3 Pinafore
/// Blue, Trim1 Metal Chrome, Trim2 Black Titanium VERIFIED heli_4dr_police01.xtbl). Off -> None (old livery71).
pub(crate) fn want81(kind: &str) -> Option<String> {
    if !on() { return None; }
    Some(variant(kind).unwrap_or_default())
}
/// flow62 push: the hull was drawn with `xf` (base = xform62).
pub(crate) fn drawn81(vname: &str, base: Mat4, xf: Mat4) {
    if !on() { return; }
    if let Ok(mut m) = DELTA.lock() { m.get_or_insert_with(Default::default).insert(vname.to_string(), base.inverse() * xf); }
}
/// sr2_mission frame, after the vehicles moved: this frame's hull draw xform of every shown flow62 vehicle.
pub(crate) fn poses81(io: &crate::sr2_mission::Io) {
    if !on() { return; }
    let d = DELTA.lock().ok().and_then(|d| d.clone()).unwrap_or_default();
    let mut out = HashMap::new();
    for (vn, v) in io.vehicles.iter() {
        if !v.shown { continue; }
        let base = crate::sr2_flow62::xform62(v);
        out.insert(vn.clone(), d.get(vn).map_or(base, |x| base * *x));
    }
    if let Ok(mut m) = POSE.lock() { *m = Some(out); }
}
/// hull draw xform of a flow62 vehicle this frame (None = LOOK81 off / not shown).
pub(crate) fn pose81(vname: &str) -> Option<Mat4> {
    if !on() { return None; }
    POSE.lock().ok()?.as_ref()?.get(vname).copied()
}

/// Variant VIDs of a vehicle: 0 + per _cust Slot the VID_list of the Component the retail Variant picks (heaviest
/// Component_Chance per Component_Group), else the slot's first Component (= sr2_vehicle default_vids_from_cust).
/// boat_speed01 'Police' -> Rear Mods Spoiler_72 (VID 72: the hard-top with the police light bar the Siren_* points sit on;
/// stock = Spoiler_70) VERIFIED boat_speed01.xtbl / _cust.xtbl (probe 10121/10122).
pub(crate) fn vids81(name: &str, variant: &str) -> Option<Vec<u32>> {
    use sr_formats::sr2_tables::XElem;
    let inst = sr_formats::sr2_tables::Sr2Install::find_default()?;
    let veh = inst.xtbl(name).ok()?;
    let cust = inst.xtbl(&format!("{name}_cust")).ok()?;
    fn find<'a>(e: &'a XElem, n: &str, out: &mut Vec<&'a XElem>) { for c in &e.children { if c.name == n { out.push(c) } else { find(c, n, out) } } }
    let mut vs = Vec::new();
    find(&veh.root, "Variant", &mut vs);
    let var = vs.into_iter().find(|v| v.str("Name").is_some_and(|x| x.eq_ignore_ascii_case(variant)))?;
    let mut pick: HashMap<String, String> = HashMap::new(); // slot -> component
    if let Some(comps) = var.child("Components") {
        for g in comps.children_named("Component_Group") {
            let Some(ch) = g.child("Component_Chances") else { continue };
            let best = ch.children_named("Component_Chance").fold(None::<&XElem>, |b, c| match b { Some(b) if b.f32("Weight").unwrap_or(0.0) >= c.f32("Weight").unwrap_or(0.0) => Some(b), _ => Some(c) });
            for el in best.and_then(|b| b.child("Components")).map(|c| c.children_named("Component_Element").collect::<Vec<_>>()).unwrap_or_default() {
                if let (Some(sn), Some(cn)) = (el.str("Slot"), el.str("Component")) { pick.insert(sn.to_ascii_lowercase(), cn.to_ascii_lowercase()); }
            }
        }
    }
    let mut slots = Vec::new();
    find(&cust.root, "Slot", &mut slots);
    let mut v = vec![0u32];
    for s in slots {
        let comps: Vec<&XElem> = s.child("Components").map(|c| c.children_named("Component").collect()).unwrap_or_default();
        let want = s.str("Name").and_then(|n| pick.get(&n.to_ascii_lowercase()));
        let Some(c) = want.and_then(|w| comps.iter().copied().find(|c| c.str("Name").is_some_and(|x| x.eq_ignore_ascii_case(w)))).or(comps.first().copied()) else { continue };
        c.walk(&mut |e, _| { if e.name == "VID_list" { v.extend(e.text().split(',').filter_map(|t| t.trim().parse::<u32>().ok())); } });
    }
    v.sort();
    v.dedup();
    log::info!("look81: {name} variant {variant}: vids {v:?} (picks {pick:?})");
    Some(v)
}

#[cfg(test)]
mod tests {
    fn dump(e: &sr_formats::sr2_tables::XElem, d: usize, out: &mut String) {
        if out.len() > 60000 { return; }
        let t = e.text();
        out.push_str(&format!("{}{} {}\n", "  ".repeat(d), e.name, if t.len() > 80 { &t[..80] } else { t }));
        for c in &e.children { dump(c, d + 1, out); }
    }
    /// look81 probe: retail vehicle tables (variants / colours) of the tss01 boats + helis, color pool, tss01.cts vehicles.
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn look81_probe() {
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().expect("install");
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s81/look81");
        std::fs::create_dir_all(&dir).unwrap();
        let ct = sr_formats::sr2_tables::Sr2ColorTables::load(&inst).ok();
        for v in ["boat_speed01", "boat_yacht02", "heli_4dr_police01", "boat_police01", "boat_speed02", "car_4dr_police01"] {
            match inst.xtbl(v) {
                Ok(x) => {
                    let mut s = String::new();
                    dump(&x.root, 0, &mut s);
                    std::fs::write(dir.join(format!("{v}.txt")), &s).unwrap();
                    eprintln!("look81p {v}: xtbl {} bytes dumped; body_paints {:?}", s.len(), ct.as_ref().map(|c| c.body_paints(&x)));
                }
                Err(e) => eprintln!("look81p {v}: {e}"),
            }
        }
        if let Some(c) = ct.as_ref() {
            let mut s = String::new();
            for (k, v) in &c.pool { s.push_str(&format!("pool {k} {v:?}\n")); }
            for (k, v) in &c.sets { s.push_str(&format!("set {k} {v:?}\n")); }
            std::fs::write(dir.join("colors.txt"), &s).unwrap();
        }
        if let Some(d) = inst.read("tss01.cts") && let Ok(c) = sr_cutscene::parse(&d) {
            let sc = c.scene();
            for v in &sc.vehicles {
                eprintln!("look81p cts vehicle {} type {:?} extra {:?}", v.name, v.vehicle_type, v.extra.fields.iter().chain(&v.extra.attributes).map(|d| format!("{}={:?}", d.key, d.value.as_text())).collect::<Vec<_>>());
            }
        }
        let c = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s81/look81");
        if let Ok(x) = inst.xtbl("boat_speed01_cust") { let mut s = String::new(); dump(&x.root, 0, &mut s); std::fs::write(c.join("boat_speed01_cust.txt"), &s).unwrap(); }
        for (k, v) in [("boat_speed01", Some("Police")), ("boat_speed01", None), ("boat_yacht02", Some("TSS01")), ("boat_yacht02", None), ("heli_4dr_police01", None)] {
            let l = crate::sr2_cars::livery71v(k, v);
            eprintln!("look81p livery {k} {v:?}: {:?}", l.map(|l| (l.colors, l.decals)));
        }
        eprintln!("look81p vids boat_speed01 Police {:?}", super::vids81("boat_speed01", "Police"));
        eprintln!("look81p vids boat_yacht02 TSS01 {:?}", super::vids81("boat_yacht02", "TSS01"));
        // every vpp member that mentions boat_speed01 (variant tables etc.)
        for v in &inst.vpps { for e in &v.entries { let l = e.name.to_ascii_lowercase(); if l.contains("boat") && (l.ends_with(".xtbl") || l.ends_with(".lua")) { eprintln!("look81p member {l}"); } } }
    }
}
