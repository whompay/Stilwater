// SPDX-License-Identifier: Apache-2.0
//! world115 foot115 (#20): foot heights / forward positions of the player's locomotion clips (rig space) to
//! find the retail foot strikes. Run: `cargo test -p sr-character --test foot115 -- --ignored --nocapture`.

use sr_character::Assets;

#[test]
#[ignore]
fn foot115_clips() {
    if std::env::var("SR1_PACKFILES").is_err() { return; }
    let Ok(a) = Assets::open_default() else { return };
    let rig = a.rig("pc").expect("pc rig");
    let (Some(l), Some(r)) = (rig.find("L-Foot"), rig.find("R-Foot")) else { println!("FOOT115 no foot bones"); return };
    let toe = (rig.find("L-Toe0"), rig.find("R-Toe0"));
    for n in ["gml1_bs_walk", "gml1_bs_run", "gml1_bs_sprint"] {
        let Ok(c) = a.anim(n) else { println!("FOOT115 {n}: missing"); continue };
        let d = c.duration();
        println!("FOOT115 {n}: dur {d:.3} rm {:?}", c.root_motion_translation);
        let k = (d * 60.0).round() as usize;
        for i in 0..k {
            let t = d * i as f32 / k as f32;
            let g = c.sample(&rig, t);
            let (pl, pr) = (g[l].w_axis, g[r].w_axis);
            let tl = toe.0.map(|x| g[x].w_axis.y).unwrap_or(f32::NAN);
            let tr = toe.1.map(|x| g[x].w_axis.y).unwrap_or(f32::NAN);
            println!("FOOT115 {n} t {t:.3} L y {:.3} z {:.3} toe {:.3} | R y {:.3} z {:.3} toe {:.3}", pl.y, pl.z, tl, pr.y, pr.z, tr);
        }
    }
}
