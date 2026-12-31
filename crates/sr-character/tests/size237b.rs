//! mem148 (#237 car size): bind-pose size of the assembled SR1 player + a few peds (file units), to compare with the car mesh sizes.
use sr_character::{Assets, Character};

#[test]
fn size237b() {
    if std::env::var("SR1_PACKFILES").is_err() { return; }
    let Ok(a) = Assets::open_default() else { return };
    for preset in ["player", "VK_X_M_Thug1-01", "PD_X_M_GenericYoung-01"] {
        let Ok(ch) = Character::assemble(&a, preset) else { println!("size237b {preset}: assemble failed"); continue };
        let (mut lo, mut hi) = ([9e9f32; 3], [-9e9f32; 3]);
        for p in &ch.parts {
            for v in &p.vertices {
                for k in 0..3 { lo[k] = lo[k].min(v.position[k]); hi[k] = hi[k].max(v.position[k]); }
            }
        }
        println!("size237b {preset}: size x {:.2} y {:.2} z {:.2} (min {lo:.2?} max {hi:.2?}) rig {}", hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2], ch.rig_name);
    }
}
