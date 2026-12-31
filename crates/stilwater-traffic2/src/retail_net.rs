// SPDX-License-Identifier: Apache-2.0
//! traffic20: the retail SR1 ambient traffic lane network, stored in `sr_city.bbcity_xbox2`
//! (sr_city_stream.vpp) after the streaming rectangles. Decoded from the data (big-endian):
//!
//! * directory at 0x2100 (offsets relative to 0x2100): `+0x04` u32 lane count, `+0x08` lane table
//!   offset (records start 16 bytes later), `+0x10` point table offset (points start 4 bytes later),
//!   `+0x14` u32 point count `NP`.
//! * point table: three parallel float3 arrays of `NP` entries: positions, then the incoming Bezier
//!   handle of each point, then the outgoing handle (game space, Y up, X not mirrored).
//! * lane record, 92 bytes: `+0` flags (bit 0x10 = freeway lane, bits 16..23 a road class), `+4` f32
//!   length along the curve, `+12` AABB min (x,y,z), `+24` AABB max, `+36` f32 6.0, `+64` byte offset
//!   of a neighbouring lane record, `+68` byte offset of the opposite-direction twin, `+80` byte offset
//!   (12 per point) of the END of this lane's points. A lane's points start where the previous lane's
//!   end. Each point pair k -> k+1 is a cubic Bezier `pos[k], out[k], in[k+1], pos[k+1]`.
//!   Verified: the AABB of every sampled curve equals the record AABB for all 4806 retail lanes.
//! * Lanes are directed (start -> end), one record per lane; consecutive lanes share exact end
//!   points (straight road lanes and the explicit turn curves through junctions). Right-hand traffic.

use crate::lane_graph::{LaneEdge, LaneGraph, LaneNode};
use glam::Vec3;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct RetailLane {
    pub flags: u32,
    pub length: f32,
    /// Engine space (X mirrored), sampled along the Bezier curve, start -> end.
    pub points: Vec<Vec3>,
    pub twin: Option<usize>,
    pub neighbour: Option<usize>,
}

fn be32(d: &[u8], o: usize) -> Result<u32, String> {
    d.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| format!("read past end at {o:#x}"))
}
fn bef(d: &[u8], o: usize) -> Result<f32, String> { be32(d, o).map(f32::from_bits) }
fn v3(d: &[u8], o: usize) -> Result<Vec3, String> { Ok(Vec3::new(-bef(d, o)?, bef(d, o + 4)?, bef(d, o + 8)?)) }

/// Parse every lane of the retail network (engine space).
pub fn parse_lanes(d: &[u8]) -> Result<Vec<RetailLane>, String> {
    if be32(d, 0)? != 0xBBC1_7EEE { return Err("not a bbcity file".into()); }
    const DIR: usize = 0x2100;
    let n_lanes = be32(d, DIR + 4)? as usize;
    let lane_base = DIR + be32(d, DIR + 8)? as usize + 16;
    let pt_base = DIR + be32(d, DIR + 0x10)? as usize + 4;
    let np = be32(d, DIR + 0x14)? as usize;
    if n_lanes == 0 || n_lanes > 100_000 || np == 0 || np > 1_000_000 { return Err(format!("bad counts lanes {n_lanes} points {np}")); }
    if pt_base + np * 36 > d.len() || lane_base + n_lanes * 92 > d.len() { return Err("tables past end of file".into()); }
    let (h_in, h_out) = (pt_base + np * 12, pt_base + np * 24);
    let mut out = Vec::with_capacity(n_lanes);
    let mut start = 0usize;
    for i in 0..n_lanes {
        let o = lane_base + 92 * i;
        let flags = be32(d, o)?;
        let length = bef(d, o + 4)?;
        let end = be32(d, o + 80)? as usize / 12;
        let opt = |v: u32| (v != u32::MAX && v as usize % 92 == 0 && (v as usize / 92) < n_lanes).then_some(v as usize / 92);
        let neighbour = opt(be32(d, o + 64)?);
        let twin = opt(be32(d, o + 68)?);
        let (s, e) = if end > start && end <= np && end - start <= 64 { (start, end) } else { (start, (start + 2).min(np)) };
        start = e.max(start);
        if e < s + 2 { continue; }
        let mut points = vec![v3(d, pt_base + 12 * s)?];
        for k in s..e - 1 {
            let (b0, b1, b2, b3) = (v3(d, pt_base + 12 * k)?, v3(d, h_out + 12 * k)?, v3(d, h_in + 12 * (k + 1))?, v3(d, pt_base + 12 * (k + 1))?);
            let chord = b0.distance(b3);
            // straight when both handles lie on the chord
            let dev = |p: Vec3| { let t = (b3 - b0).normalize_or_zero(); let r = p - b0; (r - t * r.dot(t)).length() };
            let steps = if dev(b1) < 0.05 && dev(b2) < 0.05 { 1 } else { ((chord / 2.0).ceil() as usize).clamp(2, 24) };
            for st in 1..=steps {
                let t = st as f32 / steps as f32;
                let m = 1.0 - t;
                points.push(b0 * (m * m * m) + b1 * (3.0 * m * m * t) + b2 * (3.0 * m * t * t) + b3 * (t * t * t));
            }
        }
        if !points.iter().all(|p| p.is_finite()) { continue; }
        out.push(RetailLane { flags, length, points, twin, neighbour });
    }
    if out.is_empty() { return Err("no lanes".into()); }
    Ok(out)
}

/// road155 (USER s155: traffic drove off the road through a lot, over dumpsters): skip the retail 0x100 lanes.
/// STILWATER_LOT155=0 = old (all retail lanes).
/// road155: lanes left out by the last retail_graph (log in the exe).
pub static LOT155_SKIPPED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub fn lot155_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LOT155").map_or(true, |v| v.trim() != "0"))
}

/// The retail network as a directed lane graph (one edge per retail lane; nodes = shared end points).
pub fn retail_graph(d: &[u8]) -> Result<LaneGraph, String> {
    let lanes = parse_lanes(d)?;
    let mut g = LaneGraph::default();
    let mut ids: HashMap<(i32, i32, i32), usize> = HashMap::new();
    let key = |p: Vec3| ((p.x * 20.0).round() as i32, (p.y * 2.0).round() as i32, (p.z * 20.0).round() as i32);
    let mut node = |g: &mut LaneGraph, p: Vec3| -> usize {
        *ids.entry(key(p)).or_insert_with(|| {
            let id = g.nodes.len();
            g.nodes.push(LaneNode { id, position: p, width: 6.0, lanes: 1, junction: false });
            id
        })
    };
    let mut skipped155 = 0usize;
    for l in &lanes {
        // road155: lanes with flag 0x100 are not street lanes: ~120 short spurs from a street into a lot / yard / map
        // edge, e.g. 4751/4762 straight across the Bavogian Plaza lot (-50,-140) where the USER saw cars leave the road
        // and drive over the roll-off dumpsters. Ambient traffic (and the GPS) must not use them. STILWATER_LOT155=0 = old.
        if l.flags & 0x100 != 0 && lot155_on() { skipped155 += 1; continue; }
        let (Some(&a), Some(&b)) = (l.points.first(), l.points.last()) else { continue };
        let from = node(&mut g, a);
        let to = node(&mut g, b);
        if from == to { continue; }
        let id = g.edges.len();
        let speed = if l.flags & 0x10 != 0 { 20.0 } else { 10.0 };
        g.edges.push(LaneEdge { id, from, to, polyline: l.points.clone(), width: 3.5, lanes: 1, speed_mps: speed, bidirectional: false });
    }
    LOT155_SKIPPED.store(skipped155, std::sync::atomic::Ordering::Relaxed);
    let mut outs = vec![0u32; g.nodes.len()];
    let mut ins = vec![0u32; g.nodes.len()];
    for e in &g.edges { outs[e.from] += 1; ins[e.to] += 1; }
    for n in &mut g.nodes { n.junction = outs[n.id] > 1 || ins[n.id] > 1; }
    Ok(g)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_garbage() {
        assert!(parse_lanes(&[0u8; 16]).is_err());
        assert!(retail_graph(&[]).is_err());
    }
    #[test]
    fn retail_city_network() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let Ok(packs) = sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)) else { return };
        let Ok(d) = packs.read("sr_city.bbcity_xbox2") else { return };
        let g = retail_graph(&d).expect("retail network");
        let church = Vec3::new(712.0, -3.0, 100.0);
        let near = g.edges.iter().filter(|e| e.polyline.iter().any(|p| p.distance(church) < 100.0)).count();
        println!("traffic20 retail network: {} lanes {} nodes, {} lanes within 100 m of the church", g.edges.len(), g.nodes.len(), near);
        assert!(g.edges.len() > 4000);
        assert!(near > 20);
    }
}
