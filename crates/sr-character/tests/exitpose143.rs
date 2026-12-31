//! bugs143 (#224): retail seat / exit clip heights on an NPC rig (real data, needs SR1_PACKFILES).
/// #224: pelvis / head / foot heights of the retail seat + exit clips on an NPC rig (is the door-open clip a seated one?).
#[test]
fn exitpose143() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { println!("no SR1_PACKFILES"); return };
    let packs = std::sync::Arc::new(sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)).unwrap());
    let assets = sr_character::Assets::from_packset(packs);
    let ch = sr_character::Character::assemble(&assets, "npc_troy").or_else(|_| sr_character::Character::assemble(&assets, "troy")).or_else(|_| sr_character::Character::assemble(&assets, "ts_x_m_thug2-01")).unwrap();
    let bone = |k: &str| ch.rig.bones.iter().position(|b| b.name.to_ascii_lowercase().contains(k));
    for n in ["gml1_dr_close_in", "gml1_pa_close_in", "gml1_dr_getin_med", "gml1_dr_getin_low", "gml1_dr_getin_hi", "gml1_pa_getin_med", "gml1_bs_sd", "gml1_dr_dr", "gml1_dr_dr_idle_a", "gml1_dr_open_in", "gml1_dr_gtout_low", "gml1_dr_gtout_med", "gml1_dr_gtout_hi", "gml1_pa_dr_a", "gml1_pa_open_in", "gml1_pa_gtout_med", "gml1_dp_dr_a", "gml1_dp_open_in", "gml1_dp_gtout_med", "gml1_dr_pdout_a"] {
        let a = match assets.anim(n) { Ok(a) => a, Err(e) => { println!("exitpose143 {n}: {e}"); continue } };
        let d = a.duration();
        print!("exitpose143 {n} d {d:.2}:");
        for k in 0..=6 {
            let g = a.sample(&ch.rig, (d * k as f32 / 6.0).min(d - 1e-3).max(0.0));
            let y = |b: &str| bone(b).and_then(|i| g.get(i)).map_or([9.9; 2], |m| [m.w_axis.y, m.w_axis.z]);
            print!(" [p {:.2} h {:.2} f {:.2}/{:.2}]", y("pelvis")[0], y("head")[0], y("foot")[0], y("foot")[1]);
        }
        println!();
    }
}

/// #224: which bones the passenger open / close clips animate (a missing track = bind pose = standing legs).
#[test]
fn exittracks143() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let packs = std::sync::Arc::new(sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)).unwrap());
    let assets = sr_character::Assets::from_packset(packs);
    let ch = sr_character::Character::assemble(&assets, "ts_x_m_thug2-01").unwrap();
    for n in ["gml1_dr_open_in", "gml1_pa_open_in", "gml1_pa_close_in", "gml1_dr_close_in", "gml1_pa_dr_a", "gml1_pa_open_out", "gfl1_pa_open_in", "gml1_pa_gtout_med"] {
        let a = match assets.anim(n) { Ok(a) => a, Err(e) => { println!("exittracks143 {n}: {e}"); continue } };
        let miss: Vec<&str> = ch.rig.bones.iter().enumerate().filter(|(i, _)| a.tracks.get(*i).and_then(|t| t.as_ref()).is_none()).map(|(_, b)| b.name.as_str()).collect();
        let d = a.duration();
        let w: Vec<String> = ch.rig.bones.iter().enumerate().take(24).filter_map(|(i, b)| a.tracks.get(i)?.as_ref()?.weight_at(d * 15.0).map(|w| format!("{}:{w:.2}", b.name))).collect();
        println!("exittracks143 {n} v{} flags {:#x} ticks {} rmt {:.2?} rmr {:.2?} missing {} {:?} weights {:?}", a.version, a.flags, a.ticks, a.root_motion_translation, a.root_motion_rotation, miss.len(), &miss[..miss.len().min(16)], w);
        for t in [0.0, d * 0.5, d - 0.001] {
            let g = a.sample(&ch.rig, t);
            let l = a.sample_local_trs(&ch.rig, t);
            let s: Vec<String> = ch.rig.bones.iter().enumerate().take(14).map(|(i, b)| format!("{} ({:.2},{:.2},{:.2}) q {:.0}", b.name, g[i].w_axis.x, g[i].w_axis.y, g[i].w_axis.z, l[i].0.to_axis_angle().1.to_degrees())).collect();
            println!("   t {t:.2}: {}", s.join(" | "));
        }
    }
}

/// fix144b (#225 head through the roof on enter): head / pelvis height + forward (z) per 1/12 of the get-in + close clips.
#[test]
fn head225() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { println!("no SR1_PACKFILES"); return };
    let packs = std::sync::Arc::new(sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)).unwrap());
    let assets = sr_character::Assets::from_packset(packs);
    let ch = sr_character::Character::assemble(&assets, "ts_x_m_thug2-01").unwrap();
    let bone = |k: &str| ch.rig.bones.iter().position(|b| b.name.to_ascii_lowercase().contains(k));
    for n in ["gml1_dr_getin_low", "gml1_dr_getin_med", "gml1_dr_getin_hi", "gml1_dr_close_in", "gml1_pa_close_in", "gml1_dr_dr"] {
        let a = match assets.anim(n) { Ok(a) => a, Err(e) => { println!("head225 {n}: {e}"); continue } };
        let d = a.duration();
        let mut s = format!("head225 {n} d {d:.2} rmt {:.2?}:", a.root_motion_translation);
        for k in 0..=12 {
            let g = a.sample(&ch.rig, (d * k as f32 / 12.0).min(d - 1e-3).max(0.0));
            let y = |b: &str| bone(b).and_then(|i| g.get(i)).map_or([9.9; 3], |m| [m.w_axis.x, m.w_axis.y, m.w_axis.z]);
            let (h, p) = (y("head"), y("pelvis"));
            s += &format!(" [{k}: h {:.2} ({:.2},{:.2}) p {:.2}]", h[1], h[0], h[2], p[1]);
        }
        println!("{s}");
        let mut s = format!("head225 END {n}:");
        for k in 0..=15 {
            let t = (d - 0.15 + 0.01 * k as f32).min(d - 1e-3);
            let g = a.sample(&ch.rig, t);
            let y = |b: &str| bone(b).and_then(|i| g.get(i)).map_or(9.9, |m| m.w_axis.y);
            s += &format!(" [d-{:.2}: h {:.2} p {:.2}]", d - t, y("head"), y("pelvis"));
        }
        println!("{s}");
    }
}
