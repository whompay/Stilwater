// SPDX-License-Identifier: Apache-2.0
//! veh27: vehicle enter/exit clip dump (duration, root motion, motion track, pelvis/root positions).
//! Run: `cargo test -p sr-character --test veh27_anims -- --ignored --nocapture`.

use sr_character::Assets;

#[test]
#[ignore]
fn veh27_vehicle_clips() {
    if std::env::var("SR1_PACKFILES").is_err() { return; }
    let Ok(a) = Assets::open_default() else { return };
    let rig = a.rig("pc").expect("pc rig");
    let names: Vec<&str> = rig.bones.iter().map(|b| b.name.as_str()).collect();
    println!("VEH27 rig bones {}: {:?}", names.len(), &names[..names.len().min(12)]);
    let pel = rig.find("pelvis").or_else(|| rig.find("Bip01 Pelvis")).unwrap_or(1);
    let head = rig.find("head").or_else(|| rig.find("Bip01 Head"));
    for n in ["gml1_dr_open_out", "gml1_dr_getin_hi", "gml1_dr_getin_med", "gml1_dr_getin_low", "gml1_dr_close_in", "gml1_dr_dr",
              "gml1_dr_open_in", "gml1_dr_gtout_hi", "gml1_dr_gtout_med", "gml1_dr_gtout_low", "gml1_dr_plout_a", "gml1_dr_pdout_a",
              "gml1_pa_open_out", "gml1_pa_getin_med", "gml1_pa_gtout_med", "gml1_dr_climb_dr", "gml1_dr_open_sd", "gml1_dr_dive"] {
        let file = sr_character::xbox_name(n, "anim_xbox2");
        if !a.exists(&file) { println!("VEH27 {n}: MISSING"); continue; }
        let Ok(c) = a.anim(n) else { println!("VEH27 {n}: parse error"); continue };
        let d = c.duration();
        println!("VEH27 {n}: dur {d:.3}s ticks {} rm_t {:?} rm_r {:?} motion {}", c.ticks, c.root_motion_translation, c.root_motion_rotation, c.motion.is_some());
        if let Some(m) = &c.motion {
            let mut s = String::new();
            for k in 0..=6 {
                let tk = c.ticks as f32 * k as f32 / 6.0;
                let p = m.position_at(tk).unwrap_or_default();
                let yaw = m.rotation_at(tk).map_or(0.0, |q| { let q = if q.w < 0.0 { -q } else { q }; 2.0 * q.y.atan2(q.w) });
                s += &format!(" [{:.2}: ({:.2},{:.2},{:.2}) yaw {:.0}]", tk / sr_anim::TICKS_PER_SECOND, p.x, p.y, p.z, yaw.to_degrees());
            }
            println!("   motion{s}");
        }
        let mut s = String::new();
        for k in 0..=6 {
            let t = d * k as f32 / 6.0;
            let g = c.sample(&rig, t);
            let p = g[pel].w_axis.truncate();
            let r = g[0].w_axis.truncate();
            let h = head.map(|h| g[h].w_axis.truncate()).unwrap_or_default();
            s += &format!(" [{t:.2}: pel ({:.2},{:.2},{:.2}) root ({:.2},{:.2},{:.2}) head y {:.2}]", p.x, p.y, p.z, r.x, r.y, r.z, h.y);
        }
        println!("   pose{s}");
    }
}
