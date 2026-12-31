//! play145 (#238): lengths, root motion and body heights of the retail jump clips (real data, needs SR1_PACKFILES).
#[test]
fn jump145() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { println!("no SR1_PACKFILES"); return };
    let packs = std::sync::Arc::new(sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)).unwrap());
    let assets = sr_character::Assets::from_packset(packs);
    let ch = sr_character::Character::assemble(&assets, "ts_x_m_thug2-01").unwrap();
    let bone = |k: &str| ch.rig.bones.iter().position(|b| b.name.to_ascii_lowercase().contains(k));
    for n in ["gml1_bs_jm_jump", "gml1_bs_jm_air", "gml1_bs_jm_land", "gml1_bs_jr_jump", "gml1_bs_jr_air", "gml1_bs_jr_land", "gml1_bs_sd"] {
        let a = match assets.anim(n) { Ok(a) => a, Err(e) => { println!("jump145 {n}: {e}"); continue } };
        let d = a.duration();
        let mut s = format!("jump145 {n} d {d:.3} motion {:?} rmt {:.2?}:", a.motion.as_ref().map(|m| (0..=4).map(|k| m.position_at(d * 30.0 * 2.0 * k as f32 / 4.0)).collect::<Vec<_>>()), a.root_motion_translation);
        let mut t = 0.0;
        while t < d {
            let g = a.sample(&ch.rig, t);
            let y = |b: &str| bone(b).and_then(|i| g.get(i)).map_or(9.9, |m| m.w_axis.y);
            s += &format!(" [{:.3}: p {:.2} h {:.2} lf {:.2} rf {:.2}]", t, y("pelvis"), y("head"), y("l-foot"), y("r-foot"));
            t += 1.0 / 30.0;
        }
        println!("{s}");
    }
}
