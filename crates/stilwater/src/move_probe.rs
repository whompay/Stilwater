// SPDX-License-Identifier: Apache-2.0
//! move6: offline measurements of the player's locomotion clips (root motion
//! vs foot motion), used to pick body speeds that do not slide the feet.
//! Only tests live here.

#[cfg(test)]
mod tests {
    use glam::Vec3;

    /// `cargo test -p stilwater clip_report -- --nocapture` with SR1_PACKFILES set.
    /// Median planted-foot speed and motion-track keys for the move clips.
    #[test]
    fn clip_feet() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let packs = std::sync::Arc::new(sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)).expect("packs"));
        let assets = sr_character::Assets::from_packset(packs);
        let ch = sr_character::Character::assemble(&assets, "player").expect("player");
        let rig = &ch.rig;
        for short in ["bs_walk", "bs_run", "bs_sprint", "bs_ch_walk", "bs_skid", "bs_skid_trn", "bs_walk_stp", "bs_jr_jump", "bs_jr_land",
            "bs_gr_sd_med", "bs_jm_to_gr_med", "bs_swim_breast", "bs_swim_crawl", "ps_rd_walk", "ps_cr_walk", "bs_sd_sttle_lft"] {
            let name = format!("gml1_{short}");
            let Ok(a) = assets.anim(&name) else { continue };
            let d = a.duration();
            if let Some(m) = &a.motion {
                let keys: Vec<String> = m.pos_times.iter().zip(&m.positions).map(|(t, p)| format!("{t}:{:.3},{:.3},{:.3}", p.x, p.y, p.z)).collect();
                let rk: Vec<String> = m.rot_times.iter().zip(&m.rotations).map(|(t, q)| format!("{t}:{:.1}", q.to_axis_angle().1.to_degrees())).collect();
                println!("CLIPFEET {name} motion keys {} rot {}", keys.join(" "), rk.join(" "));
            }
            for (label, bones) in [("foot", [9usize, 10]), ("toe", [14, 15])] {
                let steps = (d * 120.0).round() as usize;
                let mut pos: Vec<[Vec3; 2]> = Vec::new();
                for s in 0..=steps {
                    let g = a.sample(rig, (s as f32 / 120.0).min(d));
                    pos.push([g[bones[0]].w_axis.truncate(), g[bones[1]].w_axis.truncate()]);
                }
                let minh = pos.iter().flat_map(|p| [p[0].y, p[1].y]).fold(f32::MAX, f32::min);
                let mut v = Vec::new();
                for w in pos.windows(2) {
                    let low = if w[0][0].y <= w[0][1].y { 0 } else { 1 };
                    if w[0][low].y < minh + 0.025 && w[1][low].y < minh + 0.025 {
                        let vel = (w[1][low] - w[0][low]) * 120.0;
                        v.push(Vec3::new(vel.x, 0.0, vel.z).length());
                    }
                }
                v.sort_by(|a, b| a.total_cmp(b));
                let med = v.get(v.len() / 2).copied().unwrap_or(0.0);
                let p75 = v.get(v.len() * 3 / 4).copied().unwrap_or(0.0);
                println!("CLIPFEET {name} {label}: root {:.2} m/s planted n {} median {med:.2} p75 {p75:.2}", a.root_motion_translation.length() / d, v.len());
            }
        }
    }

    #[test]
    fn clip_report() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else {
            println!("SR1_PACKFILES not set; skipping");
            return;
        };
        let packs = std::sync::Arc::new(sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)).expect("packs"));
        let assets = sr_character::Assets::from_packset(packs);
        let ch = sr_character::Character::assemble(&assets, "player").expect("player");
        let rig = &ch.rig;
        println!("CLIPREPORT rig {} anim_set {} bones {}", ch.rig_name, ch.anim_set, rig.bones.len());
        for (i, b) in rig.bones.iter().enumerate() {
            let n = b.name.to_ascii_lowercase();
            if n.contains("foot") || n.contains("toe") || n.contains("pelvis") || n.contains("root") || i < 3 {
                println!("CLIPREPORT bone {i} {} parent {:?}", b.name, b.parent);
            }
        }
        let find = |pats: &[&str]| rig.bones.iter().position(|b| { let n = b.name.to_ascii_lowercase(); pats.iter().all(|p| n.contains(p)) });
        let lfoot = find(&["l", "foot"]).or_else(|| find(&["l", "toe"]));
        let rfoot = find(&["r", "foot"]).or_else(|| find(&["r", "toe"]));
        println!("CLIPREPORT feet {lfoot:?} {rfoot:?}");
        let names = [
            "bs_sd", "bs_walk", "bs_run", "bs_sprint", "bs_sprint_lft", "bs_sprint_rgt", "bs_sprint_bck", "bs_ch", "bs_ch_walk",
            "bs_skid", "bs_skid_trn", "bs_walk_stp", "bs_sd_sttle_lft", "bs_sd_sttle_rgt", "bs_jm_jump", "bs_jm_air", "bs_jm_land",
            "bs_jr_jump", "bs_jr_air", "bs_jr_land", "bs_jm_to_fl", "bs_jr_to_fl", "bs_sd_to_jm", "bs_fl", "bs_jm_to_gr_low",
            "bs_jm_to_gr_med", "bs_jm_to_gr_hi", "bs_gr_sd_low", "bs_gr_sd_med", "bs_gr_sd_hi", "bs_gr_flip_low", "bs_gr_hop",
            "bs_jr_to_hl", "bs_hl_to_gr_low", "bs_swim_tred", "bs_swim_breast", "bs_swim_crawl", "bs_swim", "bs_pt", "bs_sd_topt",
            "bs_sd_to_ch", "bs_ch_to_sd", "bs_run_strt", "mc_rd_walk", "ps_rd_walk", "ps_rd_walk_bck", "ps_rd_walk_lft",
            "ps_rd_walk_rgt", "ps_rd_run", "ps_rd_run_bck", "ps_rd_run_lft", "ps_rd_run_rgt", "ps_cr_walk",
        ];
        for short in names {
            let name = format!("gml1_{short}");
            let Ok(a) = assets.anim(&name) else {
                println!("CLIPREPORT {name}: missing");
                continue;
            };
            let d = a.duration();
            let rm = a.root_motion_translation;
            let (axis, ang) = a.root_motion_rotation.to_axis_angle();
            let motion = a.motion.as_ref().map(|m| (m.positions.first().copied(), m.positions.last().copied(), m.positions.len()));
            // Feet: sample at 60 Hz in model space.
            let mut stance = Vec::new();
            let mut minh = f32::MAX;
            let steps = (d * 60.0).round().max(1.0) as usize;
            let mut track: Vec<(Vec3, Vec3)> = Vec::new();
            for s in 0..=steps {
                let t = s as f32 / 60.0;
                let g = a.sample(rig, t.min(d));
                let p = |i: Option<usize>| i.map(|i| g[i].w_axis.truncate()).unwrap_or(Vec3::ZERO);
                let (l, r) = (p(lfoot), p(rfoot));
                minh = minh.min(l.y).min(r.y);
                track.push((l, r));
            }
            for w in track.windows(2) {
                for (a0, a1) in [(w[0].0, w[1].0), (w[0].1, w[1].1)] {
                    if a0.y < minh + 0.04 && a1.y < minh + 0.04 {
                        stance.push((a1 - a0) * 60.0);
                    }
                }
            }
            let n = stance.len().max(1) as f32;
            let mean = stance.iter().copied().sum::<Vec3>() / n;
            let pelvis0 = a.sample(rig, 0.0)[0].w_axis.truncate();
            let pelvis1 = a.sample(rig, d)[0].w_axis.truncate();
            println!(
                "CLIPREPORT {name}: ticks {} dur {d:.3} rm {:?} ({:.2} m/s) rmrot {:.1}deg axis {:?} motion {:?} bone0 {:?}->{:?} stance n {} footvel {:?} ({:.2} m/s) minh {minh:.3}",
                a.ticks, rm, rm.length() / d.max(1e-3), ang.to_degrees(), axis, motion, pelvis0, pelvis1, stance.len(), mean, mean.length(),
            );
        }
    }
}
