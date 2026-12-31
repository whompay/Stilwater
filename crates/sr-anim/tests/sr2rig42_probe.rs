// SPDX-License-Identifier: Apache-2.0
// sr2rig42: probe SR2 motorbike rider clips (anims.vpp_pc extract in _engine_scratch/s36/sr2/anims_all).
use sr_anim::sr2_anim::parse_sr2_rig;
use sr_anim::sr2_pose::Sr2Clip;
use std::io::Write;
use std::path::PathBuf;

fn scratch() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch")
}

#[test]
#[ignore]
fn sr2rig42_probe_rider_clips() {
    let rig = parse_sr2_rig(&std::fs::read(scratch().join("s37/sr2/sr2_main_rig.rig_pc")).unwrap()).unwrap();
    let dir = scratch().join("s36/sr2/anims_all");
    let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().filter_map(|e| {
        let n = e.ok()?.file_name().to_string_lossy().to_string();
        let l = n.to_ascii_lowercase();
        (["rckt_", "chop_", "dirt_", "mopd_", "atv_", "gml1_motorcycle", "bike_re", "bikee_re"].iter().any(|p| l.starts_with(p))).then_some(n)
    }).collect();
    names.sort();
    let out = scratch().join("s42/sr2/sr2rig42");
    std::fs::create_dir_all(&out).unwrap();
    let mut f = std::fs::File::create(out.join("rider_probe.txt")).unwrap();
    let j = |n: &str| rig.find(n).unwrap();
    let (pel, lh, rh, lf, rf, head) = (j("Pelvis"), j("L-Hand"), j("R-Hand"), j("L-Foot"), j("R-Foot"), j("Head"));
    for n in &names {
        let d = std::fs::read(dir.join(n)).unwrap();
        match Sr2Clip::parse(n, &d, &rig) {
            Err(e) => { writeln!(f, "{n} ERR {e}").unwrap(); }
            Ok(c) => {
                let mut s = String::new();
                for k in [0.0f32, 0.5, 1.0] {
                    let g = c.sample(&rig, c.duration() * k * 0.999);
                    let p = |i: usize| g[i].w_axis.truncate();
                    let fin = g.iter().all(|m| m.is_finite());
                    s += &format!(" | t{k}: pel {:.2},{:.2},{:.2} head {:.2},{:.2},{:.2} lh {:.2},{:.2},{:.2} rh {:.2},{:.2},{:.2} lf {:.2},{:.2},{:.2} rf {:.2},{:.2},{:.2}{}",
                        p(pel).x, p(pel).y, p(pel).z, p(head).x, p(head).y, p(head).z, p(lh).x, p(lh).y, p(lh).z, p(rh).x, p(rh).y, p(rh).z,
                        p(lf).x, p(lf).y, p(lf).z, p(rf).x, p(rf).y, p(rf).z, if fin { "" } else { " NAN" });
                }
                writeln!(f, "{n} tracks {} dur {:.2} ticks {} root {:.2}{s}", c.mapped, c.duration(), c.anim.ticks, c.root_speed).unwrap();
            }
        }
    }
    eprintln!("sr2rig42 probe: {} clips", names.len());
}

/// sr2rig42: door / hood / trunk parts of every retail SR2 vehicle: part origin vs its mesh
/// bbox (part-local) -> where the hinge is. Writes _engine_scratch/s42/sr2/sr2rig42/car_hinges.txt.
#[test]
#[ignore]
fn sr2rig42_probe_car_hinges() {
    use sr_formats::sr2_vehicle::{list_sr2_vehicles, load_sr2_vehicle};
    let out = scratch().join("s42/sr2/sr2rig42");
    std::fs::create_dir_all(&out).unwrap();
    let mut f = std::fs::File::create(out.join("car_hinges.txt")).unwrap();
    let names = list_sr2_vehicles().unwrap();
    for n in &names {
        let Ok(v) = load_sr2_vehicle(n) else { writeln!(f, "{n} LOADFAIL").unwrap(); continue };
        for (i, p) in v.parts.iter().enumerate() {
            let l = p.name.to_ascii_lowercase();
            if !["door", "hood", "trunk", "tailgate", "hatch", "bonnet", "boot", "handle", "steer"].iter().any(|k| l.contains(k)) {
                continue;
            }
            let par = if p.parent >= 0 { v.parts[p.parent as usize].name.as_str() } else { "-" };
            let (_, w) = v.part_world(i);
            let bb = p.block.and_then(|b| v.blocks.get(b)).and_then(|b| b.lods.first()).and_then(|l| l.bbox());
            let r = p.rot;
            let rotid = (r[0] - 1.0).abs() < 1e-3 && (r[4] - 1.0).abs() < 1e-3 && (r[8] - 1.0).abs() < 1e-3;
            writeln!(f, "{n} #{i} {} kind {} flags {:#x} parent {par} world {:.3},{:.3},{:.3} rot_id {rotid} bbox {}", p.name, p.kind, p.flags, w[0], w[1], w[2],
                bb.map_or("none".into(), |(a, b)| format!("{:.2},{:.2},{:.2}..{:.2},{:.2},{:.2}", a[0], a[1], a[2], b[0], b[1], b[2]))).unwrap();
        }
    }
    eprintln!("sr2rig42 hinges: {} vehicles", names.len());
}
