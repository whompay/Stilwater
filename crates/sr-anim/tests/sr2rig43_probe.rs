// SPDX-License-Identifier: Apache-2.0
// sr2rig43: probe SR2 CAR enter/exit/seated clips (AUTO_*) + car_pc seat points. Ignored (needs
// the anims_all extract + SR2 install). Writes _engine_scratch/s43/sr2/sr2rig43/car_clips.txt.
use sr_anim::sr2_anim::parse_sr2_rig;
use sr_anim::sr2_pose::Sr2Clip;
use std::io::Write;
use std::path::PathBuf;

fn scratch() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch")
}

#[test]
#[ignore]
fn sr2rig43_probe_car_clips() {
    let rig = parse_sr2_rig(&std::fs::read(scratch().join("s37/sr2/sr2_main_rig.rig_pc")).unwrap()).unwrap();
    let dir = scratch().join("s36/sr2/anims_all");
    let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().filter_map(|e| {
        let n = e.ok()?.file_name().to_string_lossy().to_string();
        let l = n.to_ascii_lowercase();
        let skip = ["extct", "_ps_", "_bm", "flnch", "_ak_", "_rl_", "_sg_", "hstge", "aim"].iter().any(|k| l.contains(k));
        (l.starts_with("auto_") && !skip).then_some(n)
    }).collect();
    names.sort();
    let out = scratch().join("s43/sr2/sr2rig43");
    std::fs::create_dir_all(&out).unwrap();
    let mut f = std::fs::File::create(out.join("car_clips.txt")).unwrap();
    let j = |n: &str| rig.find(n).unwrap();
    let (pel, lh, rh, lf, rf) = (j("Pelvis"), j("L-Hand"), j("R-Hand"), j("L-Foot"), j("R-Foot"));
    for n in &names {
        let d = std::fs::read(dir.join(n)).unwrap();
        match Sr2Clip::parse(n, &d, &rig) {
            Err(e) => { writeln!(f, "{n} ERR {e}").unwrap(); }
            Ok(c) => {
                let mut s = String::new();
                for k in [0.0f32, 0.5, 1.0] {
                    let g = c.sample(&rig, c.duration() * k * 0.999);
                    let p = |i: usize| g[i].w_axis.truncate();
                    s += &format!(" | t{k}: pel {:.2},{:.2},{:.2} lh {:.2},{:.2},{:.2} rh {:.2},{:.2},{:.2} lf {:.2},{:.2},{:.2} rf {:.2},{:.2},{:.2}",
                        p(pel).x, p(pel).y, p(pel).z, p(lh).x, p(lh).y, p(lh).z, p(rh).x, p(rh).y, p(rh).z, p(lf).x, p(lf).y, p(lf).z, p(rf).x, p(rf).y, p(rf).z);
                }
                let (ax, ang) = c.anim.root_motion_rotation.to_axis_angle();
                writeln!(f, "{} tracks {} dur {:.2} rootT {:.2},{:.2},{:.2} rootR {:.0}deg about {:.2},{:.2},{:.2}{s}", n.trim_end_matches(".anim_pc"), c.mapped, c.duration(),
                    c.anim.root_motion_translation.x, c.anim.root_motion_translation.y, c.anim.root_motion_translation.z, ang.to_degrees(), ax.x, ax.y, ax.z).unwrap();
            }
        }
    }
    use sr_formats::sr2_vehicle::load_sr2_vehicle;
    for v in ["car_4dr_taxi01", "car_2dr_sports03", "car_2dr_exoticsports06", "truck_2dr_pickup03", "suv_4dr_luxury05", "van_4dr_01", "car_4dr_police01"] {
        let Ok(m) = load_sr2_vehicle(v) else { writeln!(f, "VEH {v} LOADFAIL").unwrap(); continue };
        let pts: Vec<String> = m.points.iter().map(|p| format!("{} {:?}", p.name, p.pos)).collect();
        let doors: Vec<String> = m.parts.iter().enumerate().filter(|(_, p)| p.name.to_ascii_lowercase().contains("door")).map(|(i, p)| { let (_, w) = m.part_world(i); format!("{} {:.2},{:.2},{:.2}", p.name, w[0], w[1], w[2]) }).collect();
        writeln!(f, "VEH {v} points [{}] doors [{}]", pts.join("; "), doors.join("; ")).unwrap();
    }
    eprintln!("sr2rig43 probe: {} car clips", names.len());
}
