//! tipped79 (s79): getting out of a flipped / tipped SR2 car + player stuck in car bodies.
//! veh78 9805: exit from the upside-down v009 left the player standing INSIDE the car body, camera under it.

#[cfg(test)]
mod tests {
    /// tipped79: retail AUTO_Ext_Crawl (+ exit clips for comparison) root motion / pose dump + anim_auto tables.
    #[test]
    #[ignore]
    fn tipped79_dump() {
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s79/tipped79");
        let _ = std::fs::create_dir_all(&out);
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
            for f in ["anim_auto.xtbl", "anim_police_4d.xtbl", "anim_actions.xtbl", "difficulty_levels.xtbl", "ai_rank_attribs.xtbl", "weapons.xtbl", "npc_cop.xtbl", "tss01.lua", "spawn_info_ranks.xtbl", "gameplay_constants.xtbl"] {
                match inst.read(f) { Some(b) => { let _ = std::fs::write(out.join(f), &b); eprintln!("tipped79 dump {f} {} bytes", b.len()); } None => eprintln!("tipped79 dump {f} missing") }
            }
        }
        let rig = crate::sr2_peds::load_rig2().expect("rig");
        let names: Vec<String> = rig.bones.iter().map(|b| b.name.clone()).collect();
        eprintln!("tipped79 bones: {:?}", names.iter().take(40).collect::<Vec<_>>());
        let dir = sr_formats::sr2_vpp::find_sr2_install().expect("sr2");
        let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).expect("vpp");
        for n in ["AUTO_Ext_Crawl", "AUTO_ExtL_Med", "AUTO_ExtL_Fast_grnd", "AUTO_ExtL_Fast"] {
            let f = format!("{n}.anim_pc");
            let Some(d) = vpp.find(&f).or_else(|| vpp.find(&f.to_ascii_lowercase())).and_then(|e| vpp.read(e).ok()) else { eprintln!("tipped79 {n} missing"); continue };
            let c = sr_anim::sr2_pose::Sr2Clip::parse(n, &d, &rig).expect("parse");
            let (ax, ang) = c.anim.root_motion_rotation.to_axis_angle();
            eprintln!("tipped79 {n}: dur {:.2} ticks {} root T {:?} R axis {:?} ang {:.1} deg root_speed {:.2} mapped {} motion track {}", c.duration(), c.anim.ticks, c.anim.root_motion_translation, ax, ang.to_degrees(), c.root_speed, c.mapped, c.anim.motion.is_some());
            for k in 0..=8 {
                let t = c.duration() * 0.999 * k as f32 / 8.0;
                let g = sr_anim::sr2_pose::global_from_local(&rig, &c.sample_local_trs(&rig, t));
                let pos = |nm: &str| names.iter().position(|b| b.eq_ignore_ascii_case(nm)).map(|i| g[i].w_axis.truncate());
                let miny = g.iter().map(|m| m.w_axis.y).fold(f32::MAX, f32::min);
                let maxy = g.iter().map(|m| m.w_axis.y).fold(f32::MIN, f32::max);
                eprintln!("tipped79 {n} t {t:.2}: y {miny:.2}..{maxy:.2} pelvis {:?} head {:?} b1 {:?}", pos("pelvis"), pos("head"), g.get(1).map(|m| m.w_axis.truncate()));
            }
        }
    }
}
