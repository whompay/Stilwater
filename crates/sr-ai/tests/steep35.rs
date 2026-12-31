// SPDX-License-Identifier: Apache-2.0
//! drive35: list the steepest car lanes of the real city (engine space), to QA hill driving.
//! Skipped without `SR1_PACKFILES`.

use sr_ai::roads::{LaneConfig, LaneGraph};

#[test]
fn steepest_lanes() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else {
        println!("SR1_PACKFILES not set; skipping");
        return;
    };
    let Ok(packs) = sr_formats::vpp::PackSet::open_dir(dir) else { return };
    let names: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.clone()).collect();
    // (grade deg, start, end, chunk)
    let mut segs: Vec<(f32, glam::Vec3, glam::Vec3, String)> = Vec::new();
    for n in &names {
        let Ok(data) = packs.read(n) else { continue };
        let Ok(g) = LaneGraph::from_chunk_with(&data, LaneConfig::default()) else { continue };
        let pts: Vec<glam::Vec3> = g.edges.iter().flat_map(|e| e.polyline.iter().copied()).collect();
        let covered = |p: glam::Vec3| pts.iter().any(|q| (q.x - p.x).hypot(q.z - p.z) < 8.0 && (q.y - p.y).abs() > 4.0);
        for e in &g.edges {
            // grade over >= 15 m of polyline
            let p = &e.polyline;
            let mut i = 0;
            while i < p.len() {
                let mut j = i + 1;
                let mut len = 0.0;
                while j < p.len() {
                    len += (p[j] - p[j - 1]).length();
                    if len >= 40.0 { break; }
                    j += 1;
                }
                if j >= p.len() { break; }
                let d = p[j] - p[i];
                let h = (d.x * d.x + d.z * d.z).sqrt();
                if h > 30.0 && !covered(p[i]) && !covered(p[j]) && !covered((p[i] + p[j]) * 0.5) {
                    segs.push(((d.y.abs() / h).atan().to_degrees(), p[i], p[j], n.clone()));
                }
                i = j;
            }
        }
    }
    segs.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    println!("STEEP35 {} chunks, {} segments", names.len(), segs.len());
    let mut shown: Vec<glam::Vec3> = Vec::new();
    for (deg, a, b, n) in &segs {
        if shown.iter().any(|s| (*s - *a).length() < 60.0) { continue; }
        shown.push(*a);
        println!("STEEP35 {deg:.1} deg ({:.0},{:.1},{:.0}) -> ({:.0},{:.1},{:.0}) {n}", a.x, a.y, a.z, b.x, b.y, b.z);
        if shown.len() >= 25 { break; }
    }
}
