// SPDX-License-Identifier: Apache-2.0
//! Prints model-space joint positions as CSV: `t,bone,parent,x,y,z,name`.
//! usage: pose_dump <file.rig_xbox2> [<file.anim_xbox2> <t0> <t1> ...]
//! Without an anim (or with t = "bind") the bind pose is printed.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rig = sr_anim::Rig::parse(&std::fs::read(&args[0])?)?;
    let anim = match args.get(1) {
        Some(p) => Some(sr_anim::Anim::parse(&std::fs::read(p)?)?),
        None => None,
    };
    if let Some(a) = &anim {
        eprintln!("ticks {} duration {:.3}s motion {:?}", a.ticks, a.duration(), a.root_motion_translation);
    }
    let times: Vec<String> = if args.len() > 2 { args[2..].to_vec() } else { vec!["bind".into()] };
    for t in times {
        let pose = match (&anim, t.parse::<f32>()) {
            (Some(a), Ok(tv)) => a.sample(&rig, tv),
            _ => rig.bind_global(),
        };
        for (i, (m, b)) in pose.iter().zip(&rig.bones).enumerate() {
            let p = m.w_axis;
            let parent = b.parent.map_or(-1, |p| p as i64);
            println!("{t},{i},{parent},{:.5},{:.5},{:.5},{}", p.x, p.y, p.z, b.name);
        }
    }
    Ok(())
}
