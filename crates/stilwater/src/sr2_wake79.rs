// SPDX-License-Identifier: Apache-2.0
//! wake79: SR2 boat / heli effects (tss01 boat chase). STILWATER_WAKE79 (=0 old).
//! Probe first (retail effects.xtbl Watercraft / Helicopter effects, .effect_pc bitmaps, car_pc splash / glare points).

#[cfg(test)]
mod tests {
    /// printable strings (>= 4 chars) of a binary blob
    fn strings(d: &[u8]) -> Vec<String> {
        let mut out = Vec::new(); let mut cur = Vec::new();
        for &b in d.iter().chain(std::iter::once(&0u8)) {
            if (0x20..0x7f).contains(&b) { cur.push(b); continue; }
            if cur.len() >= 4 { out.push(String::from_utf8_lossy(&cur).to_string()); }
            cur.clear();
        }
        out
    }
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn wake79_probe() {
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().expect("install");
        let fx = ["boat_yacht02_spray", "boat_yacht02_motor", "boat_speed01_spray", "boat_speed01_motor", "heli_rotor_wash", "heli_rotor_wash_wtr",
            "heli_exhaust", "exp_water", "exp_rpg_heli", "CarDamage-Explosion", "CarDamage-Fire", "CarDamage-Smoke", "wtr_splash_lg", "wtr_splash_direction", "heli_dth", "exp_boat_fishing", "glare_glow_white", "car_explosion", "veh_exp", "boat_dth"];
        // where do effect members live
        for v in &inst.vpps { let mut n = 0; for e in &v.entries { let l = e.name.to_ascii_lowercase(); if l.ends_with(".effect_pc") { n += 1; } } if n > 0 { println!("wake79v {:?} {n} effect_pc", v.path); } }
        for f in fx {
            for ext in ["effect_pc", "g_effect_pc"] {
                let n = format!("{}.{ext}", f.to_ascii_lowercase());
                match inst.read(&n) { Some(d) => { let s = strings(&d); println!("wake79e {n} {} bytes strings {:?}", d.len(), s.iter().take(60).collect::<Vec<_>>()); } None => println!("wake79e {n} missing") }
            }
        }
        // every effect member with boat / wake / splash / glare / explo / rotor / fire in the name
        let mut names: Vec<String> = Vec::new();
        for v in &inst.vpps { for e in &v.entries { let l = e.name.to_ascii_lowercase(); if l.ends_with(".effect_pc") && ["boat", "wake", "splash", "glare", "exp", "rotor", "fire", "wtr", "heli", "smoke", "dth"].iter().any(|k| l.contains(k)) && !names.contains(&l) { names.push(l); } } }
        names.sort(); println!("wake79n {names:?}");
        // effects.xtbl records of the watercraft / heli / explosion categories
        if let Ok(x) = inst.xtbl("effects.xtbl") {
            for r in x.records() {
                let n = r.str("Name").unwrap_or(""); let c = r.str("_Editor/Category").unwrap_or("");
                if ["Watercraft", "Helicopter", "Explosion", "Vehicle"].iter().any(|k| c.contains(k)) || n.to_ascii_lowercase().contains("boat") {
                    let mut kv = Vec::new(); r.walk(&mut |e, _| { if !e.text.trim().is_empty() { kv.push(format!("{}={}", e.name, e.text.trim())); } });
                    println!("wake79x [{c}] {kv:?}");
                }
            }
        }
        for t in ["explosions.xtbl", "vehicles.xtbl", "glare.xtbl", "glares.xtbl", "light_glares.xtbl", "foley_engine.xtbl"] {
            match inst.xtbl(t) { Ok(x) => {
                println!("wake79t {t} {} records", x.records().len());
                for r in x.records() { let n = r.str("Name").unwrap_or("").to_ascii_lowercase(); if ["boat", "heli", "yacht", "veh", "car_exp", "default", "glare", "running"].iter().any(|k| n.contains(k)) {
                    let mut kv = Vec::new(); r.walk(&mut |e, _| { if !e.text.trim().is_empty() && kv.len() < 80 { kv.push(format!("{}={}", e.name, e.text.trim())); } }); println!("wake79t {t} {kv:?}"); } }
            } Err(e) => println!("wake79t {t}: {e:#}") }
        }
        for v in ["boat_yacht02", "boat_speed01", "heli_4dr_police01"] {
            for t in [format!("{v}_veh.xtbl"), format!("{v}.xtbl")] { if let Ok(x) = inst.xtbl(&t) { for r in x.records() { let mut kv = Vec::new(); r.walk(&mut |e, _| { let l = e.name.to_ascii_lowercase(); if !e.text.trim().is_empty() && ["effect", "foley", "engine", "splash", "glare", "light", "smoke", "fire", "explo", "dth", "wake", "sound", "audio", "name"].iter().any(|k| l.contains(k)) { kv.push(format!("{}={}", e.name, e.text.trim())); } }); println!("wake79vt {t} {kv:?}"); } } }
            match sr_formats::sr2_vehicle::load_sr2_vehicle(v) { Ok(m) => println!("wake79p {v} points {:?}", m.points.iter().map(|p| format!("{} {:.2} {:.2} {:.2}", p.name, -p.pos[0], p.pos[1], p.pos[2])).collect::<Vec<_>>()), Err(e) => println!("wake79p {v}: {e}") }
        }
    }
}
