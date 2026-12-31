// SPDX-License-Identifier: Apache-2.0
//! roads54: invisible colliders on roads (user s54: "invisible colliders on the road some places which
//! affects the NPC vehicles"). Fixes are behind STILWATER_ROADCOL54 (=0 = old behaviour).
//!
//! Scan (offline, real data): `test -p stilwater --bin stilwater roadcol54_scan -- --ignored --nocapture`
//! walks every city chunk's vehicle navmesh (the drivable area traffic uses) on a 0.5 m grid, finds the drawn
//! road surface under each point (render mesh incl. trees, minus the props/doors drawn as entities), and
//! lists the static collision (MOPP, col18 solid / soft extras, tree trunk boxes) that sits 0.15-2.2 m above
//! that surface (vertical ray) or stands across it (horizontal rays at +0.5 / +1.1 m) with NO drawn triangle
//! within 0.3 m of the hit. Output grouped by source instance: out/roadcol54/scan.txt.

/// roads54 master switch (default ON once verified). STILWATER_ROADCOL54=0 = old behaviour.
#[allow(dead_code)]
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ROADCOL54").map_or(true, |v| v.trim() != "0"))
}

/// roads54: runtime evidence (STILWATER_ROADCOL54_DIAG=1). Physics traffic cars (not kinematic) that brake
/// hard / stop / tilt / lift with NO car, ped or junction wait ahead; each event probes what the wheels and the
/// road ahead hit (soft prop, car chassis box, static city) and logs it ('roads54 ev'), tally every 10 s.
pub fn diag_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ROADCOL54_DIAG").is_ok_and(|v| v.trim() == "1"))
}

use glam::Vec3;

#[derive(Default)]
struct DiagState {
    cars: std::collections::HashMap<u32, (f32, f32, f32, f32)>, // window t, speed at window start, unstuck_t last, event cooldown
    kin: std::collections::HashMap<u32, (Vec3, f32)>,           // kinematic cars: last position, cooldown
    kjump: u32,
    t: f32,
    log_t: f32,
    phys_frames: u64,
    frames: u64,
    ev: [u32; 4],                                   // decel stop tilt lift
    cause: std::collections::BTreeMap<String, u32>, // cause -> events
}

static DIAG: std::sync::Mutex<Option<DiagState>> = std::sync::Mutex::new(None);

/// (class, distance) of the nearest hit: "soft" prop, "car" chassis, "static" city.
fn probe(physics: &sr_physics::PhysicsWorld, o: Vec3, d: Vec3, max: f32) -> Option<(&'static str, f32)> {
    let all = <sr_physics::PhysicsWorld as sr_vehicle::sim::Ground>::raycast(physics, o, d, max).map(|h| h.distance); // what traffic wheels see
    let ns = physics.raycast_no_soft(o, d, max).map(|h| h.distance);
    let st = physics.raycast_static(o, d, max).map(|h| h.distance);
    let a = all?;
    if ns.is_none_or(|x| a + 0.02 < x) { return Some(("soft", a)); }
    if st.is_none_or(|x| a + 0.02 < x) { return Some(("car", a)); }
    Some(("static", a))
}

pub fn diag(cars: &[stilwater_traffic2::TrafficCar], physics: &sr_physics::PhysicsWorld, focus: glam::Vec3, dt: f32) {
    let Ok(mut g) = DIAG.lock() else { return };
    let st = g.get_or_insert_with(DiagState::default);
    st.t += dt;
    st.frames += 1;
    const NONE: u32 = u32::MAX - 1;
    for c in cars {
        if c.hijacked || c.is_wreck() || c.sim.position.distance(focus) > 160.0 { continue; }
        if c.kinematic {
            st.cars.remove(&c.id);
            // far cars ride the lane at the first ground hit from 3 m above (director step_cars): a collider top
            // above the road lifts them. Event: height step > 0.3 m in one frame.
            let p = c.sim.position;
            let k = st.kin.entry(c.id).or_insert((p, 0.0));
            k.1 = (k.1 - dt).max(0.0);
            let dy = p.y - k.0.y;
            let moved = (p - k.0).with_y(0.0).length();
            k.0 = p;
            if dy.abs() > 0.3 && moved < 3.0 && k.1 <= 0.0 {
                k.1 = 2.0;
                st.kjump += 1;
                let o = Vec3::new(p.x, p.y + 3.0, p.z);
                let pr = probe(physics, o, Vec3::NEG_Y, 8.0);
                let cl = pr.map_or("none", |x| x.0);
                *st.cause.entry(format!("kjump-{cl}")).or_default() += 1;
                log::info!("roads54 ev KJUMP car {} {} at ({:.1},{:.2},{:.1}) dy {:+.2} | hit {} | {:.0} m from focus", c.id, c.resource, p.x, p.y, p.z, dy, pr.map_or("-".into(), |x| format!("{} {:.2}", x.0, x.1)), p.distance(focus));
            }
            continue;
        }
        st.kin.remove(&c.id);
        if c.sim.position.distance(focus) > 80.0 { continue; }
        st.phys_frames += 1;
        let v = c.sim.velocity.with_y(0.0).length();
        let e = st.cars.entry(c.id).or_insert((0.0, v, 0.0, 0.0));
        e.0 += dt;
        e.3 = (e.3 - dt).max(0.0);
        let mut kind: Option<usize> = None;
        let free = c.dbg_ahead == NONE && c.dbg_limit == 0 && !c.waiting;
        if e.0 >= 0.25 {
            if free && e.1 - v > 2.0 && c.dbg_desired > v + 1.0 { kind = Some(0); }
            e.0 = 0.0;
            e.1 = v;
        }
        if c.unstuck_t > 1.0 && e.2 <= 1.0 { kind = Some(1); }
        e.2 = c.unstuck_t;
        let right = c.sim.rotation * Vec3::X;
        if kind.is_none() && right.y.abs() > 0.12 { kind = Some(2); }
        if kind.is_none() && c.sim.velocity.y - c.sim.velocity.with_y(0.0).dot((c.sim.rotation * Vec3::Z).with_y(0.0).normalize_or_zero()) * (c.sim.rotation * Vec3::Z).y > 1.2 { kind = Some(3); } // vertical speed the heading pitch does not explain (ramps are not events)
        let Some(k) = kind else { continue };
        if e.3 > 0.0 { continue; }
        e.3 = 2.0;
        st.ev[k] += 1;
        // probes: wheels (ground height relative to the lowest), the road ahead (bumps), a wall ahead
        let mut wh: Vec<(f32, &str)> = Vec::new();
        for w in &c.sim.wheels {
            let top = c.sim.position + c.sim.rotation * (w.mount + Vec3::Y * 0.5);
            if let Some((cl, d)) = probe(physics, top, Vec3::NEG_Y, 2.5) { wh.push((top.y - d, cl)); }
        }
        let base = wh.iter().map(|w| w.0).fold(f32::MAX, f32::min);
        let fwd = (c.sim.rotation * Vec3::Z).with_y(0.0).normalize_or_zero();
        let side = Vec3::new(fwd.z, 0.0, -fwd.x);
        let half_len = (c.model.bbox_max.z - c.model.bbox_min.z) * 0.5;
        let mut bump: Option<(f32, &str, Vec3)> = None;
        if base < f32::MAX {
            for a in [0.5f32, 1.5, 2.5] {
                for l in [-0.8f32, 0.0, 0.8] {
                    let q = c.sim.position + fwd * (half_len + a) + side * l;
                    let o = Vec3::new(q.x, base + 2.5, q.z);
                    if let Some((cl, d)) = probe(physics, o, Vec3::NEG_Y, 3.0) {
                        let h = o.y - d - base;
                        if bump.is_none_or(|b| h > b.0) { bump = Some((h, cl, Vec3::new(q.x, o.y - d, q.z))); }
                    }
                }
            }
        }
        let wall = if base < f32::MAX { probe(physics, Vec3::new(c.sim.position.x, base + 0.5, c.sim.position.z), fwd, half_len + 1.5) } else { None };
        let spread = wh.iter().map(|w| w.0).fold(f32::MIN, f32::max) - base;
        let cause = if let Some((h, cl, _)) = bump.filter(|b| b.0 > 0.15) { format!("bump-{cl}{}", if h > 0.6 { "-high" } else { "" }) }
            else if let Some((cl, d)) = wall.filter(|w| w.1 < half_len + 0.8) { let _ = d; format!("wall-{cl}") }
            else if spread > 0.15 { let cl = wh.iter().max_by(|a, b| a.0.total_cmp(&b.0)).map_or("?", |w| w.1); format!("wheel-{cl}") }
            else { "none".to_string() };
        *st.cause.entry(cause.clone()).or_default() += 1;
        let p = c.sim.position;
        log::info!("roads54 ev {} car {} {} at ({:.1},{:.2},{:.1}) v {:.1} want {:.1} up.y {:.2} roll {:.2} vy {:.1} | cause {cause} | wheels {} | bump {} | wall {}",
            ["DECEL", "STOP", "TILT", "LIFT"][k], c.id, c.resource, p.x, p.y, p.z, v, c.dbg_desired, c.sim.up().y, right.y, c.sim.velocity.y,
            wh.iter().map(|w| format!("{}{:+.2}", &w.1[..2], w.0 - base)).collect::<Vec<_>>().join(" "),
            bump.map_or("-".into(), |b| format!("{:+.2} {} @({:.1},{:.2},{:.1})", b.0, b.1, b.2.x, b.2.y, b.2.z)),
            wall.map_or("-".into(), |w| format!("{} {:.2} (half {:.2})", w.0, w.1, half_len)));
    }
    let live: std::collections::HashSet<u32> = cars.iter().map(|c| c.id).collect();
    st.cars.retain(|id, _| live.contains(id));
    st.kin.retain(|id, _| live.contains(id));
    if st.t - st.log_t >= 10.0 {
        st.log_t = st.t;
        log::info!("roads54 tally t {:.0} s: phys car-seconds {:.0}, events decel {} stop {} tilt {} lift {} kjump {} | causes {:?}",
            st.t, st.phys_frames as f32 * dt, st.ev[0], st.ev[1], st.ev[2], st.ev[3], st.kjump, st.cause);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap, HashSet};

    type Tri = [[f32; 3]; 3];

    #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
    enum Src {
        Mopp(u32),
        Solid(u32),
        Soft(u32),
        Trunk(u32),
    }

    struct Grid {
        cell: f32,
        tris: Vec<Tri>,
        tag: Vec<Src>,
        map: HashMap<(i32, i32), Vec<u32>>,
    }

    impl Grid {
        fn new(cell: f32) -> Self { Self { cell, tris: Vec::new(), tag: Vec::new(), map: HashMap::new() } }
        fn key(&self, x: f32, z: f32) -> (i32, i32) { ((x / self.cell).floor() as i32, (z / self.cell).floor() as i32) }
        fn push(&mut self, t: Tri, s: Src) {
            let (mut x0, mut x1, mut z0, mut z1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
            for v in t { x0 = x0.min(v[0]); x1 = x1.max(v[0]); z0 = z0.min(v[2]); z1 = z1.max(v[2]); }
            if !(x1 - x0 < 300.0 && z1 - z0 < 300.0) { return; }
            let id = self.tris.len() as u32;
            self.tris.push(t);
            self.tag.push(s);
            let (a0, b0) = self.key(x0, z0);
            let (a1, b1) = self.key(x1, z1);
            for i in a0..=a1 { for j in b0..=b1 { self.map.entry((i, j)).or_default().push(id); } }
        }
        fn cells(&self, x0: f32, z0: f32, x1: f32, z1: f32) -> Vec<u32> {
            let (a0, b0) = self.key(x0, z0);
            let (a1, b1) = self.key(x1, z1);
            let mut v = Vec::new();
            for i in a0..=a1 { for j in b0..=b1 { if let Some(l) = self.map.get(&(i, j)) { v.extend_from_slice(l); } } }
            v.sort_unstable();
            v.dedup();
            v
        }
    }

    fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
    fn dot(a: [f32; 3], b: [f32; 3]) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
    fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] { [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]] }
    fn up_normal(t: &Tri) -> f32 {
        let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        let l = dot(n, n).sqrt();
        if l < 1e-9 { 0.0 } else { (n[1] / l).abs() }
    }

    /// Closest distance point - triangle (Ericson, Real-Time Collision Detection 5.1.5).
    fn dist_pt_tri(p: [f32; 3], t: &Tri) -> f32 {
        let (a, b, c) = (t[0], t[1], t[2]);
        let ab = sub(b, a);
        let ac = sub(c, a);
        let ap = sub(p, a);
        let d1 = dot(ab, ap);
        let d2 = dot(ac, ap);
        let at = |q: [f32; 3]| { let d = sub(p, q); dot(d, d).sqrt() };
        if d1 <= 0.0 && d2 <= 0.0 { return at(a); }
        let bp = sub(p, b);
        let d3 = dot(ab, bp);
        let d4 = dot(ac, bp);
        if d3 >= 0.0 && d4 <= d3 { return at(b); }
        let vc = d1 * d4 - d3 * d2;
        if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 { let v = d1 / (d1 - d3); return at([a[0] + ab[0] * v, a[1] + ab[1] * v, a[2] + ab[2] * v]); }
        let cp = sub(p, c);
        let d5 = dot(ab, cp);
        let d6 = dot(ac, cp);
        if d6 >= 0.0 && d5 <= d6 { return at(c); }
        let vb = d5 * d2 - d1 * d6;
        if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 { let w = d2 / (d2 - d6); return at([a[0] + ac[0] * w, a[1] + ac[1] * w, a[2] + ac[2] * w]); }
        let va = d3 * d6 - d5 * d4;
        if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
            let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
            return at([b[0] + (c[0] - b[0]) * w, b[1] + (c[1] - b[1]) * w, b[2] + (c[2] - b[2]) * w]);
        }
        let den = 1.0 / (va + vb + vc);
        let v = vb * den;
        let w = vc * den;
        at([a[0] + ab[0] * v + ac[0] * w, a[1] + ab[1] * v + ac[1] * w, a[2] + ab[2] * v + ac[2] * w])
    }

    fn near_render(r: &Grid, p: [f32; 3], rad: f32) -> bool {
        r.cells(p[0] - rad, p[2] - rad, p[0] + rad, p[2] + rad).iter().any(|&i| dist_pt_tri(p, &r.tris[i as usize]) < rad)
    }

    /// Nearest collision hit along a ray: (distance, source).
    fn ray_col(g: &Grid, o: [f32; 3], d: [f32; 3], max: f32) -> Option<(f32, Src)> {
        let e = [o[0] + d[0] * max, o[2] + d[2] * max];
        let mut best: Option<(f32, Src)> = None;
        for i in g.cells(o[0].min(e[0]), o[2].min(e[1]), o[0].max(e[0]), o[2].max(e[1])) {
            if let Some(t) = sr_collision::ray_triangle(o, d, g.tris[i as usize]) {
                if t <= max && best.is_none_or(|b| t < b.0) { best = Some((t, g.tag[i as usize])); }
            }
        }
        best
    }

    fn mesh_tris(cm: &sr_collision::CollisionMesh) -> impl Iterator<Item = (Tri, u32)> + '_ {
        (0..cm.triangle_count()).map(move |t| (cm.triangle(t), cm.instances.get(t).copied().unwrap_or(u32::MAX)))
    }

    #[derive(Default)]
    struct Agg { n: usize, lane: usize, top: usize, wall: usize, lo: [f32; 3], hi: [f32; 3], hmin: f32, hmax: f32, ex: [f32; 3] }


    /// roads54: what collides / is drawn at a point. ROADCOL54_AT="x,z[,r]" (engine space): every chunk
    /// containing it; vertical rays on a 0.5 m grid within r (default 2 m): all collision hits (source,
    /// height) and drawn up-facing hits. `test -p stilwater --bin stilwater roadcol54_probe -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn roadcol54_probe() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let Ok(at) = std::env::var("ROADCOL54_AT") else { return };
        let q: Vec<f32> = at.split(',').filter_map(|t| t.trim().parse().ok()).collect();
        let (px, pz, rad) = (q[0], q[1], q.get(2).copied().unwrap_or(2.0));
        let assets = crate::assets::Assets::open(Some(std::path::Path::new(&dir)), &[], false).expect("assets");
        let mut names: Vec<String> = assets.names().into_iter().map(|n| n.to_ascii_lowercase()).filter(|n| n.ends_with(".bbchunk_xbox2") && (n.starts_with("sr_chunk") || n.starts_with("sr_hwy")) && !n.contains("_al.")).collect();
        names.sort();
        names.dedup();
        for name in &names {
            let Ok(data) = assets.read(name) else { continue };
            let Ok(l) = sr_chunk::layout::walk(&data) else { continue };
            let Ok((cm, _)) = sr_collision::extract(&data) else { continue };
            if !(px >= cm.bounds_min[0] - rad && px <= cm.bounds_max[0] + rad && pz >= cm.bounds_min[2] - rad && pz <= cm.bounds_max[2] + rad) { continue; }
            let stem = name.trim_end_matches(".bbchunk_xbox2");
            let parsed = sr_chunk::parse(&data).ok();
            let mut iname: HashMap<u32, String> = HashMap::new();
            if let Some(c) = &parsed { for o in &c.objects { if let Some(i) = o.instance { iname.entry(i as u32).or_insert_with(|| o.name.clone()); } } }
            let iflags = |ii: u32| -> u32 { let a = l.instances_at + 112 * ii as usize + 108; data.get(a..a + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])) };
            let mut cg = Grid::new(2.0);
            for (t, i) in mesh_tris(&cm) { cg.push(t, Src::Mopp(i)); }
            if let Ok(ex) = sr_collision::extract_extras(&data, &l) {
                for (t, i) in mesh_tris(&ex.solid) { cg.push(t, Src::Solid(i)); }
                for (t, i) in mesh_tris(&ex.soft) { cg.push(t, Src::Soft(i)); }
            }
            let Ok(mut mesh) = crate::chunk::build(&data, stem) else { continue };
            let mut pref = Vec::new();
            crate::trees::append(&assets, &data, &mut mesh, &mut pref);
            let mut rg = Grid::new(2.0);
            for d in &mesh.draws {
                let (a, e) = (d.first_index as usize, (d.first_index + d.index_count) as usize);
                for t in mesh.indices.get(a..e.min(mesh.indices.len())).unwrap_or_default().chunks_exact(3) {
                    let p = |i: u32| mesh.positions.get(i as usize).copied().unwrap_or([0.0; 3]);
                    rg.push([p(t[0]), p(t[1]), p(t[2])], Src::Mopp(0));
                }
            }
            let mut seen: BTreeMap<Src, (usize, f32, f32)> = BTreeMap::new();
            let n = (rad / 0.5) as i32;
            for i in -n..=n { for j in -n..=n {
                let (x, z) = (px + i as f32 * 0.5, pz + j as f32 * 0.5);
                let o = [x, 200.0, z];
                let mut hc: Vec<(f32, Src)> = cg.cells(x, z, x, z).iter().filter_map(|&k| sr_collision::ray_triangle(o, [0.0, -1.0, 0.0], cg.tris[k as usize]).map(|h| (200.0 - h, cg.tag[k as usize]))).collect();
                hc.sort_by(|a, b| b.0.total_cmp(&a.0));
                let mut hr: Vec<f32> = rg.cells(x, z, x, z).iter().filter_map(|&k| sr_collision::ray_triangle(o, [0.0, -1.0, 0.0], rg.tris[k as usize]).map(|h| 200.0 - h)).collect();
                hr.sort_by(|a, b| b.total_cmp(a));
                if i % 2 == 0 && j % 2 == 0 {
                    println!("AT {stem} ({x:.1},{z:.1}) col {:?} | drawn {:?}", hc.iter().take(6).map(|h| format!("{:.2} {:?}", h.0, h.1)).collect::<Vec<_>>(), hr.iter().take(6).map(|h| format!("{h:.2}")).collect::<Vec<_>>());
                }
                for (h, s) in hc { let e = seen.entry(s).or_insert((0, f32::MAX, f32::MIN)); e.0 += 1; e.1 = e.1.min(h); e.2 = e.2.max(h); }
            } }
            for (s, (n, lo, hi)) in seen {
                let (Src::Mopp(i) | Src::Solid(i) | Src::Soft(i) | Src::Trunk(i)) = s;
                println!("SRC {stem} {s:?} hits {n} y {lo:.2}..{hi:.2} '{}' flags {:#x}", iname.get(&i).map_or("?", |x| x.as_str()), iflags(i));
            }
        }
    }

    #[test]
    #[ignore]
    fn roadcol54_scan() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { eprintln!("SR1_PACKFILES not set"); return };
        let assets = crate::assets::Assets::open(Some(std::path::Path::new(&dir)), &[], false).expect("assets");
        let only: Option<Vec<String>> = std::env::var("ROADCOL54_CHUNKS").ok().map(|v| v.split(',').map(|s| s.trim().to_ascii_lowercase()).collect());
        let mut names: Vec<String> = assets.names().into_iter().map(|n| n.to_ascii_lowercase()).filter(|n| {
            let Some(stem) = n.strip_suffix(".bbchunk_xbox2") else { return false };
            let num = stem.strip_prefix("sr_chunk").or_else(|| stem.strip_prefix("sr_hwy"));
            num.is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
                && only.as_ref().is_none_or(|o| o.iter().any(|x| x == stem))
        }).collect();
        names.sort();
        names.dedup();
        let mut out = String::new();
        let mut aggs: BTreeMap<(String, Src), Agg> = BTreeMap::new();
        let mut info: HashMap<(String, Src), String> = HashMap::new();
        let (mut samples, mut no_road, mut tot_inv) = (0usize, 0usize, 0usize);
        let t0 = std::time::Instant::now();
        // retail lane centrelines (what traffic drives on): 2 m cells of sample points every 0.5 m
        let mut lanes: HashMap<(i32, i32), Vec<[f32; 3]>> = HashMap::new();
        if let Ok(d) = assets.read("sr_city.bbcity_xbox2") && let Ok(ls) = stilwater_traffic2::retail_net::parse_lanes(&d) {
            for l in &ls {
                for w in l.points.windows(2) {
                    let n = (w[0].distance(w[1]) / 0.5).ceil().max(1.0) as usize;
                    for k in 0..=n {
                        let q = w[0].lerp(w[1], k as f32 / n as f32);
                        lanes.entry(((q.x / 2.0).floor() as i32, (q.z / 2.0).floor() as i32)).or_default().push(q.to_array());
                    }
                }
            }
            eprintln!("roadcol54: {} retail lanes", ls.len());
        }
        let lane_d = |p: [f32; 3]| -> f32 {
            let (cx, cz) = ((p[0] / 2.0).floor() as i32, (p[2] / 2.0).floor() as i32);
            let mut best = f32::MAX;
            for i in -1..=1 { for j in -1..=1 { if let Some(v) = lanes.get(&(cx + i, cz + j)) { for q in v {
                if (q[1] - p[1]).abs() < 4.0 { best = best.min(((q[0] - p[0]).powi(2) + (q[2] - p[2]).powi(2)).sqrt()); }
            } } } }
            best
        };
        let mut proxy_lines: Vec<String> = Vec::new();
        for name in &names {
            let stem = name.trim_end_matches(".bbchunk_xbox2").to_string();
            let Ok(data) = assets.read(name) else { continue };
            let Ok(navs) = sr_ai::navmesh::chunk_navmeshes(&data) else { continue };
            let Some(nav) = navs.vehicle else { continue };
            let Ok(l) = sr_chunk::layout::walk(&data) else { continue };
            let parsed = sr_chunk::parse(&data).ok();
            let Ok(mut mesh) = crate::chunk::build(&data, &stem) else { continue };
            let mut pref = Vec::new();
            crate::trees::append(&assets, &data, &mut mesh, &mut pref);
            // drawn triangles
            let mut rg = Grid::new(2.0);
            for d in &mesh.draws {
                let (a, e) = (d.first_index as usize, (d.first_index + d.index_count) as usize);
                for t in mesh.indices.get(a..e.min(mesh.indices.len())).unwrap_or_default().chunks_exact(3) {
                    let p = |i: u32| mesh.positions.get(i as usize).copied().unwrap_or([0.0; 3]);
                    rg.push([p(t[0]), p(t[1]), p(t[2])], Src::Mopp(0));
                }
            }
            // collision as the game builds it (player.rs build_collision + col18_extras)
            let mut cg = Grid::new(2.0);
            if let Ok((cm, _)) = sr_collision::extract(&data) { for (t, i) in mesh_tris(&cm) { cg.push(t, Src::Mopp(i)); } }
            if let Ok(ex) = sr_collision::extract_extras(&data, &l) {
                for (t, i) in mesh_tris(&ex.solid) { cg.push(t, Src::Solid(i)); }
                for (t, i) in mesh_tris(&ex.soft) { cg.push(t, Src::Soft(i)); }
            }
            if let Ok(tp) = sr_props::tree_placements(&data) {
                for (k, t) in tp.iter().enumerate() {
                    let s = t.transform.scale;
                    if s < 5.0 { continue; }
                    let p = t.transform.position;
                    let r = (s * 0.012).clamp(0.12, 0.45);
                    let mut b = sr_collision::CollisionMesh::default();
                    sr_collision::push_aabb(&mut b, [p.x - r, p.y - 0.5, p.z - r], [p.x + r, p.y + 3.0, p.z + r]);
                    for (tri, _) in mesh_tris(&b) { cg.push(tri, Src::Trunk(k as u32)); }
                    info.entry((stem.clone(), Src::Trunk(k as u32))).or_insert_with(|| format!("tree {:#010x} scale {s:.1}", t.tree));
                }
            }
            // proxy survey: MOPP instances that are not drawn (render-skip / proxy shell flags); their up-facing
            // area that no other collider covers (would be a hole if dropped).
            if let Ok((cm, _)) = sr_collision::extract(&data) {
                let skip = sr_chunk::skip_instance_flags();
                let fl = |ii: u32| -> u32 { let a = l.instances_at + 112 * ii as usize + 108; data.get(a..a + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])) };
                let mut per: BTreeMap<u32, (usize, f32, f32, [f32; 3], [f32; 3])> = BTreeMap::new();
                for t in 0..cm.triangle_count() {
                    let ii = cm.instances[t];
                    let f = fl(ii);
                    if f & skip == 0 && f & sr_chunk::INSTANCE_PROXY_SHELL != sr_chunk::INSTANCE_PROXY_SHELL { continue; }
                    let tr = cm.triangle(t);
                    let e = per.entry(ii).or_insert((0, 0.0, 0.0, [f32::MAX; 3], [f32::MIN; 3]));
                    e.0 += 1;
                    for v in tr { for k in 0..3 { e.3[k] = e.3[k].min(v[k]); e.4[k] = e.4[k].max(v[k]); } }
                    let n = cross(sub(tr[1], tr[0]), sub(tr[2], tr[0]));
                    let len = dot(n, n).sqrt();
                    if len < 1e-6 || (n[1] / len).abs() < 0.7 { continue; }
                    let area = len * 0.5;
                    e.1 += area;
                    let c = [(tr[0][0] + tr[1][0] + tr[2][0]) / 3.0, (tr[0][1] + tr[1][1] + tr[2][1]) / 3.0 + 0.3, (tr[0][2] + tr[1][2] + tr[2][2]) / 3.0];
                    let covered = cg.cells(c[0], c[2], c[0], c[2]).iter().any(|&i| {
                        let own = matches!(cg.tag[i as usize], Src::Mopp(j) if j == ii);
                        !own && sr_collision::ray_triangle(c, [0.0, -1.0, 0.0], cg.tris[i as usize]).is_some_and(|h| h <= 0.65)
                    });
                    if !covered { e.2 += area; }
                }
                for (ii, (n, up, alone, lo, hi)) in per {
                    proxy_lines.push(format!("PROXY {stem} inst {ii} flags {:#x} tris {n} up-area {up:.0} m2 sole-ground {alone:.0} m2 box ({:.0},{:.0},{:.0})..({:.0},{:.0},{:.0})", fl(ii), lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]));
                }
            }
            // names / flags of instances
            let mut iname: HashMap<u32, String> = HashMap::new();
            if let Some(c) = &parsed { for o in &c.objects { if let Some(i) = o.instance { iname.entry(i as u32).or_insert_with(|| o.name.clone()); } } }
            let iflags = |ii: u32| -> u32 {
                let a = l.instances_at + 112 * ii as usize + 108;
                data.get(a..a + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
            };
            // sample the drivable area
            let mut seen: HashSet<(i32, i32)> = HashSet::new();
            let step = 0.5f32;
            for tri in &nav.triangles {
                let [a, b, c] = tri.vertices.map(|v| nav.points.get(v as usize).copied().unwrap_or_default());
                let (x0, x1) = (a.x.min(b.x).min(c.x), a.x.max(b.x).max(c.x));
                let (z0, z1) = (a.z.min(b.z).min(c.z), a.z.max(b.z).max(c.z));
                if x1 - x0 > 500.0 || z1 - z0 > 500.0 { continue; }
                let den = (b.z - c.z) * (a.x - c.x) + (c.x - b.x) * (a.z - c.z);
                if den.abs() < 1e-6 { continue; }
                let mut gx = (x0 / step).floor() as i32;
                while (gx as f32) * step <= x1 {
                    let mut gz = (z0 / step).floor() as i32;
                    while (gz as f32) * step <= z1 {
                        let (x, z) = (gx as f32 * step, gz as f32 * step);
                        let w0 = ((b.z - c.z) * (x - c.x) + (c.x - b.x) * (z - c.z)) / den;
                        let w1 = ((c.z - a.z) * (x - c.x) + (a.x - c.x) * (z - c.z)) / den;
                        let w2 = 1.0 - w0 - w1;
                        if w0 >= -1e-4 && w1 >= -1e-4 && w2 >= -1e-4 && seen.insert((gx, gz)) {
                            let ny = a.y * w0 + b.y * w1 + c.y * w2;
                            samples += 1;
                            // drawn road surface: highest upward drawn hit within [ny-2.5, ny+1.5]
                            let o = [x, ny + 1.5, z];
                            let mut road: Option<f32> = None;
                            for i in rg.cells(x, z, x, z) {
                                let t = &rg.tris[i as usize];
                                if up_normal(t) < 0.6 { continue; }
                                if let Some(h) = sr_collision::ray_triangle(o, [0.0, -1.0, 0.0], *t) {
                                    if h <= 4.0 { let y = o[1] - h; if road.is_none_or(|r| y > r) { road = Some(y); } }
                                }
                            }
                            let Some(ry) = road else { no_road += 1; gz += 1; continue };
                            let mut hits: Vec<([f32; 3], Src, bool)> = Vec::new();
                            // top obstruction: collision between ry+0.15 and ry+2.2
                            if let Some((h, s)) = ray_col(&cg, [x, ry + 2.2, z], [0.0, -1.0, 0.0], 2.05) {
                                hits.push(([x, ry + 2.2 - h, z], s, true));
                            }
                            for y in [ry + 0.5, ry + 1.1] {
                                for d in [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]] {
                                    if let Some((h, s)) = ray_col(&cg, [x, y, z], d, step) {
                                        hits.push(([x + d[0] * h, y, z + d[2] * h], s, false));
                                    }
                                }
                            }
                            for (p, s, top) in hits {
                                if near_render(&rg, p, 0.3) { continue; }
                                tot_inv += 1;
                                let e = aggs.entry((stem.clone(), s)).or_insert_with(|| Agg { lo: [f32::MAX; 3], hi: [f32::MIN; 3], hmin: f32::MAX, hmax: f32::MIN, ex: p, ..Default::default() });
                                e.n += 1;
                                if lane_d(p) < 1.5 { e.lane += 1; }
                                if top { e.top += 1 } else { e.wall += 1 }
                                for k in 0..3 { e.lo[k] = e.lo[k].min(p[k]); e.hi[k] = e.hi[k].max(p[k]); }
                                e.hmin = e.hmin.min(p[1] - ry);
                                e.hmax = e.hmax.max(p[1] - ry);
                                let key = (stem.clone(), s);
                                if !info.contains_key(&key) {
                                    let txt = match s {
                                        Src::Mopp(i) | Src::Solid(i) | Src::Soft(i) => format!("inst {i} '{}' flags {:#x}", iname.get(&i).map_or("?", |s| s.as_str()), iflags(i)),
                                        Src::Trunk(_) => String::new(),
                                    };
                                    info.insert(key, txt);
                                }
                            }
                        }
                        gz += 1;
                    }
                    gx += 1;
                }
            }
            eprintln!("roadcol54 {stem}: samples so far {samples}, invisible hits so far {tot_inv}, {:.0} s", t0.elapsed().as_secs_f32());
        }
        let mut v: Vec<_> = aggs.iter().collect();
        v.sort_by(|a, b| (b.1.lane, b.1.n).cmp(&(a.1.lane, a.1.n)));
        let mut by_kind: BTreeMap<&str, (usize, usize, usize, usize)> = BTreeMap::new();
        for ((_, s), a) in &v {
            let k = match s { Src::Mopp(_) => "mopp", Src::Solid(_) => "solid", Src::Soft(_) => "soft", Src::Trunk(_) => "trunk" };
            let e = by_kind.entry(k).or_default();
            e.0 += 1;
            e.1 += a.n;
            e.2 += a.lane;
            e.3 += (a.lane > 0) as usize;
        }
        out.push_str(&format!("roadcol54 scan: {} chunks, {samples} drivable samples (0.5 m), {no_road} without drawn road under them, {tot_inv} invisible collider hits\n", names.len()));
        for (k, (g, n, ln, lg)) in &by_kind { out.push_str(&format!("KIND {k}: {g} sources, {n} hits; on lanes (< 1.5 m from a retail lane centre): {lg} sources, {ln} hits\n")); }
        for ((c, s), a) in &v {
            out.push_str(&format!("SRC {c} {s:?} lane {} n {} (top {} wall {}) h {:.2}..{:.2} box ({:.1},{:.1},{:.1})..({:.1},{:.1},{:.1}) e.g. ({:.1},{:.1},{:.1}) | {}\n",
                a.lane, a.n, a.top, a.wall, a.hmin, a.hmax, a.lo[0], a.lo[1], a.lo[2], a.hi[0], a.hi[1], a.hi[2], a.ex[0], a.ex[1], a.ex[2], info.get(&(c.clone(), *s)).map_or("", |s| s.as_str())));
        }
        let (pn, pa): (usize, f32) = (proxy_lines.len(), proxy_lines.iter().filter_map(|l| l.split("sole-ground ").nth(1)?.split(' ').next()?.parse::<f32>().ok()).sum());
        out.push_str(&format!("PROXY SUMMARY: {pn} undrawn MOPP instances, sole-ground area {pa:.0} m2\n"));
        for l in &proxy_lines { out.push_str(l); out.push('\n'); }
        let _ = std::fs::create_dir_all("../../out/roadcol54");
        let path = std::env::var("ROADCOL54_OUT").unwrap_or_else(|_| "../../out/roadcol54/scan.txt".into());
        let _ = std::fs::write(&path, &out);
        for line in out.lines().take(90) { println!("{line}"); }
        println!("roadcol54 wrote {path} ({:.0} s)", t0.elapsed().as_secs_f32());
    }
}
