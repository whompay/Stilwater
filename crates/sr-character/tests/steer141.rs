// SPDX-License-Identifier: Apache-2.0
//! play141b (#205): the retail seated driver clips gml1_dr_dr / _ster_lft / _ster_rgt / _idle_a: duration and the hand
//! positions (rig space) over time vs the plain gml1_dr_dr pose -> are the steer clips a held turn pose or a motion?
use sr_character::Assets;

#[test]
fn steer141_clips() {
    if std::env::var("SR1_PACKFILES").is_err() { return; }
    let Ok(a) = Assets::open_default() else { return };
    let rig = a.rig("pc").expect("pc rig");
    let (Some(l), Some(r)) = (rig.find("L-Hand"), rig.find("R-Hand")) else { println!("STEER141 no hand bones"); return };
    let Ok(base) = a.anim("gml1_dr_dr") else { println!("STEER141 no gml1_dr_dr"); return };
    let b0 = base.sample(&rig, 0.0);
    for n in ["gml1_dr_dr", "gml1_dr_dr_ster_lft", "gml1_dr_dr_ster_rgt", "gml1_dr_dr_idle_a", "gml1_pa_dr_a"] {
        let Ok(c) = a.anim(n) else { println!("STEER141 {n}: missing"); continue };
        let d = c.duration();
        println!("STEER141 {n}: dur {d:.3}");
        for i in 0..=8 {
            let t = d * i as f32 / 8.0;
            let g = c.sample(&rig, t);
            let (dl, dr) = (g[l].w_axis - b0[l].w_axis, g[r].w_axis - b0[r].w_axis);
            println!("STEER141 {n} t {t:.3} L ({:.3},{:.3},{:.3}) d ({:.3},{:.3},{:.3}) | R ({:.3},{:.3},{:.3}) d ({:.3},{:.3},{:.3})",
                g[l].w_axis.x, g[l].w_axis.y, g[l].w_axis.z, dl.x, dl.y, dl.z, g[r].w_axis.x, g[r].w_axis.y, g[r].w_axis.z, dr.x, dr.y, dr.z);
        }
    }
}
