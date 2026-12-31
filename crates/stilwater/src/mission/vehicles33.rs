// SPDX-License-Identifier: Apache-2.0
//! mission33: live mission vehicles. The `.cts` `#Vehicles` of a mission become real, enterable cars
//! (Drive::park at their start nav) when their group is created (create_group) or the script calls
//! vehicle_show; vehicle_hide / destroy_group remove them. Every frame the engine position goes to the
//! script (get_dist_char_to_vehicle, get_dist_vehicle_to_nav, vehicle markers) and the player getting
//! in / out / the car being wrecked fire the script's on_vehicle_enter / exit / destroyed callbacks.
//! The car model is the retail `$Vehicle type` when traffic has loaded it, else a loaded civilian car of
//! a similar class (GUESSED substitution until mission car types are streamed on demand).
//! No AI drivers yet (vehicle_pathfind_* still return at once). STILWATER_MVEH33=0 = off.
use super::Mission;
use glam::Vec3;
use sr_physics::{PhysicsWorld, VehicleId};
use sr_vehicle::{Car, HandlingParams};
use std::collections::HashSet;

pub fn on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(on_raw146); } on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn on_raw146() -> bool {
    std::env::var("STILWATER_MVEH33").map_or(true, |v| v != "0")
}

#[derive(Default)]
pub struct Veh33 {
    /// hp108: script hit point writes waiting for the car's damage tables (name, max, cur, frames waited); base live max per car.
    hp108: Vec<(String, Option<f32>, Option<f32>, u32)>,
    base108: std::collections::HashMap<String, f32>,
    /// (cts name lower case, physics id, player inside, destroyed reported)
    pub(crate) cars: Vec<(String, VehicleId, bool, bool)>, // mission50: pub(crate) (bot wrong-car check)
    /// Groups the script created and did not destroy (lower case).
    pub groups: HashSet<String>,
    failed: HashSet<String>,
    /// mission34: the script wants the player out of his car (Some(teleport target) after a teleport).
    pub exit34: Option<Option<(Vec3, f32)>>,
    /// mission35: last on_take_damage report per vehicle.
    dmg_t35: std::collections::HashMap<String, std::time::Instant>,
    /// mission35: bullet hits the test bot fires this frame (merged into combat.world_hits by app.rs).
    pub bot_hits35: Vec<(Vec3, f32)>,
    /// mission36: cars the script is driving now (vehicle_pathfind_*), with the last progress log time.
    driving36: std::collections::HashMap<String, std::time::Instant>,
    /// mission37 ROAD37: road route per driven car: (navpoint it leads to, lane points, next index).
    route37: std::collections::HashMap<String, (Vec3, Vec<Vec3>, usize)>,
    /// mission37: last route plan per car (a failed / used-up route is re-planned at most every 3 s).
    plan_t37: std::collections::HashMap<String, std::time::Instant>,
    /// mission38: stuck recovery per AI-driven car: (slow since, reversing until).
    stuck38: std::collections::HashMap<String, (Option<std::time::Instant>, Option<std::time::Instant>)>,
    /// mission47: first time each mission car would have spawned as an SR2 type (waiting for the SR1 types).
    wait47: std::collections::HashMap<String, std::time::Instant>,
    /// mission47: SR1 car types loaded so far + when that count last changed (still streaming in?).
    sr1n47: (usize, Option<std::time::Instant>),
    /// mission47: when each driven car first came within 30 m of its path's last point.
    near47: std::collections::HashMap<String, std::time::Instant>,
    /// sweep47 p3: pending 'seat the player in this mission car' (name, seconds waited).
    pub enter47: Option<(String, f32)>,
    /// mission48 WARP48: per path-driven car (best distance to its next point, when it last got 5 m closer).
    warp48: std::collections::HashMap<String, (f32, std::time::Instant)>,
    /// mission51: where each path-driven car last made 5 m progress (the road it was on, for WARP48 hops).
    good51: std::collections::HashMap<String, Vec3>, // mission51
    /// mission53: stuck38 back-ups per path-driven car since its last 5 m progress (2 = hop now, not after 25 s).
    stuck53: std::collections::HashMap<String, u32>, // mission53
    /// drive178 JAM178 (#316): per path-driven car: (where it stood, since when) - moved > 5 m = reset.
    jam178: std::collections::HashMap<String, (Vec3, std::time::Instant)>,
    /// drive178: this frame's jammed cars for the traffic: (blocking car box, mission car, direction of travel, seconds jammed).
    pub blocked178: Vec<(Vec3, Vec3, Vec3, f32)>,
    /// mission48: the mission's vehicle types were handed to the traffic loader.
    types48_sent: bool,
}

/// mission38: an AI-driven mission car (path or chase) that wants to go but has sat below 1 m/s for 3 s (nosed into a
/// wall, a chaser parked in front of lc02's truck) backs up for 1.5 s with the wheel turned the other way, then goes
/// on. GUESSED timings (retail AI recovery not decoded). Wall-clock based: the same at any FPS.
fn unstick38(st: &mut std::collections::HashMap<String, (Option<std::time::Instant>, Option<std::time::Instant>)>, name: &str, spd: f32, want: f32,
    now: std::time::Instant, c: &mut sr_vehicle::sim::Controls) -> bool { // mission53: true = a back-up started
    if !super::script::on38() { return false; }
    let e = st.entry(name.to_owned()).or_default();
    if let Some(u) = e.1 {
        if now < u { c.throttle = -1.0; c.brake = 0.0; c.steer = -c.steer; return false; }
        *e = (None, None);
    }
    if want > 4.0 && spd < 1.0 && c.throttle > 0.0 {
        let since = *e.0.get_or_insert(now);
        if now.duration_since(since).as_secs_f32() > 3.0 {
            log::info!("mission38: {name} stuck (< 1 m/s for 3 s) - backing up");
            *e = (None, Some(now + std::time::Duration::from_millis(1500)));
            return true; // mission53
        }
    } else { e.0 = None; }
    false
}

/// mission37: STILWATER_ROAD37=0 = PATH36 straight lines between navpoints.
pub fn road37_on() -> bool {
    super::script::on37() && std::env::var("STILWATER_ROAD37").map_or(true, |v| v != "0")
}

/// mission37 ROAD37: retail AI drivers follow the road network to a navpoint (vehicle_pathfind_to /
/// vehicle_turret_base_to); PATH36 drove a straight line and parked lc02's truck against the factory wall.
/// Shortest lane route (Dijkstra over the traffic lane graph, off-road lanes skipped, no U-turn onto the
/// reverse lane) from the lane nearest the car to the lane passing closest to `goal`; returns its points.
/// GUESSED: start lane = nearest of the two directions that heads towards the goal.
pub fn road_route37(g: &stilwater_traffic2::LaneGraph, offroad: &[u8], from: Vec3, fwd: Vec3, goal: Vec3) -> Option<Vec<Vec3>> {
    use std::cmp::Ordering;
    #[derive(PartialEq)] struct N(f32, usize);
    impl Eq for N {}
    impl PartialOrd for N { fn partial_cmp(&self, o: &Self) -> Option<Ordering> { Some(self.cmp(o)) } }
    impl Ord for N { fn cmp(&self, o: &Self) -> Ordering { o.0.total_cmp(&self.0).then(self.1.cmp(&o.1)) } }
    let xz = |a: Vec3| Vec3::new(a.x, 0.0, a.z);
    let seg_d = |pl: &[Vec3], q: Vec3| -> (f32, f32) { // (distance, along) of q to a polyline in XZ
        let (mut best, mut at, mut along) = (f32::MAX, 0.0, 0.0);
        for w in pl.windows(2) {
            let (a, b) = (xz(w[0]), xz(w[1]));
            let sv = b - a; let l2 = sv.length_squared();
            let t = if l2 > 1e-6 { ((xz(q) - a).dot(sv) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let d = (a + sv * t).distance(xz(q));
            if d < best { best = d; at = along + l2.sqrt() * t; }
            along += l2.sqrt();
        }
        (best, at)
    };
    let n = g.edges.len();
    if n == 0 { return None; }
    let to_goal = xz(goal - from).normalize_or(xz(fwd).normalize_or(Vec3::Z));
    // start lane: within 6 m of the nearest one, prefer the direction towards the goal.
    let mut cand: Vec<(f32, usize, f32)> = Vec::new();
    for (i, e) in g.edges.iter().enumerate() {
        if e.polyline.len() < 2 || offroad.get(i).copied() == Some(2) { continue; }
        let (d, a) = seg_d(&e.polyline, from);
        if d < 60.0 { cand.push((d, i, a)); }
    }
    let dmin = cand.iter().map(|c| c.0).fold(f32::MAX, f32::min);
    if dmin == f32::MAX { return None; }
    let heading = |e: usize, along: f32| g.sample_edge(e, along).map_or(Vec3::ZERO, |(_, h)| xz(h).normalize_or_zero());
    let (_, start, start_along) = cand.iter().filter(|c| c.0 <= dmin + 6.0)
        .map(|c| (c.0 - 8.0 * heading(c.1, c.2).dot(to_goal), c.1, c.2))
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); g.nodes.len().max(1)];
    for (i, e) in g.edges.iter().enumerate() { if e.from < out.len() { out[e.from].push(i); } }
    let mut dist = vec![f32::MAX; n];
    let mut prev = vec![usize::MAX; n];
    let mut heap = std::collections::BinaryHeap::new();
    dist[start] = 0.0;
    heap.push(N(0.0, start));
    let mut best = (seg_d(&g.edges[start].polyline, goal).0, start);
    let mut pops = 0;
    while let Some(N(d, e)) = heap.pop() {
        if d > dist[e] { continue; }
        pops += 1;
        if pops > 60_000 { break; }
        let ed = &g.edges[e];
        let gd = seg_d(&ed.polyline, goal).0;
        if gd < best.0 { best = (gd, e); }
        if gd <= 12.0 { break; }
        let Some(outs) = out.get(ed.to) else { continue };
        for &o in outs {
            let oe = &g.edges[o];
            if oe.to == ed.from || o == e || oe.polyline.len() < 2 || offroad.get(o).copied() == Some(2) { continue; }
            let nd = d + stilwater_traffic2::LaneGraph::polyline_length(&oe.polyline).max(0.1);
            if nd < dist[o] { dist[o] = nd; prev[o] = e; heap.push(N(nd, o)); }
        }
    }
    let mut chain = Vec::new();
    let mut e = best.1;
    while e != usize::MAX { chain.push(e); if e == start { break; } e = prev[e]; if chain.len() > 5000 { return None; } }
    if chain.last() != Some(&start) { return None; }
    chain.reverse();
    let mut pts = Vec::new();
    for (k, &e) in chain.iter().enumerate() {
        let pl = &g.edges[e].polyline;
        let skip = if k == 0 { start_along } else { 0.0 };
        let mut along = 0.0;
        for (j, q) in pl.iter().enumerate() {
            if j > 0 { along += xz(*q - pl[j - 1]).length(); }
            if along + 1e-3 >= skip { pts.push(*q); }
        }
        if k + 1 == chain.len() { // last lane: stop at the point closest to the goal
            let (_, at) = seg_d(pl, goal);
            if let Some((p, _)) = g.sample_edge(e, at) { while pts.len() > 1 && seg_d(pl, *pts.last().unwrap()).1 > at + 1.0 { pts.pop(); } pts.push(p); }
        }
    }
    Some(pts)
}

fn pick<'a>(want: &str, types: &'a [(&'a str, &'a Car, &'a HandlingParams)]) -> Option<&'a (&'a str, &'a Car, &'a HandlingParams)> {
    let w = want.to_ascii_lowercase();
    if let Some(t) = types.iter().find(|t| t.0.eq_ignore_ascii_case(&w)) { return Some(t); }
    if w.contains('@') && let Some(t) = types.iter().find(|t| t.0.eq_ignore_ascii_case(crate::gang178::base178(&w))) { return Some(t); } // gang178: the plain car before another class
    // mission44: mission cars are retail SR1 vehicles - with SR2 cars default ON the class match below picked
    // SR2 types first (lc02_truck = sr2_truck_2dr_pickup06 with 1000 hp -> destroyed at 212 s, job 4830).
    // Match among SR1 types first, SR2 only when no SR1 type is loaded. STILWATER_MISSION44=0 = old pick.
    if super::script::on44() {
        let sr1: Vec<&'a (&'a str, &'a Car, &'a HandlingParams)> = types.iter().filter(|t| !crate::sr2_cars::is_sr2(t.0)).collect();
        if !sr1.is_empty() {
            for key in ["semi", "truck", "van", "bus", "limo", "sport", "muscle", "compact", "suv", "4dr", "2dr", "police"] {
                if w.contains(key) && let Some(t) = sr1.iter().find(|t| t.0.to_ascii_lowercase().contains(key)) { return Some(*t); }
            }
            // class not loaded among SR1 types (yet): the same class among SR2 types beats an SR1 car of another class
            // (lc02_truck became car_2dr_compact01 in 4833 while the SR1 trucks were still loading).
            for key in ["semi", "truck", "van", "bus", "limo", "sport", "muscle", "compact", "suv", "4dr", "2dr"] {
                if w.contains(key) && let Some(t) = types.iter().find(|t| t.0.to_ascii_lowercase().contains(key)) { return Some(t); }
            }
            if let Some(t) = sr1.iter().find(|t| { let n = t.0.to_ascii_lowercase(); !n.contains("cab") && !n.contains("taxi") && !n.contains("police") }) { return Some(*t); }
        }
    }
    // GUESSED class match on the retail type name (truck/van/sport/compact/4dr/2dr ...).
    for key in ["semi", "truck", "van", "bus", "limo", "sport", "muscle", "compact", "suv", "4dr", "2dr", "police"] {
        if w.contains(key) && let Some(t) = types.iter().find(|t| t.0.to_ascii_lowercase().contains(key)) { return Some(t); }
    }
    types.iter().find(|t| { let n = t.0.to_ascii_lowercase(); !n.contains("cab") && !n.contains("taxi") && !n.contains("police") }).or(types.first())
}

impl Mission {
    /// mission48: once per running mission, the retail SR1 types of its vehicles (truck_2dr_semi02, sp_trailer_carri01,
    /// car_4dr_lowrider01 ...) for TrafficRuntime::request_types48. STILWATER_MISSION48=0 = None.
    pub fn vehicle_types48(&mut self) -> Option<Vec<String>> {
        if !on() || !super::script::on48() || self.veh33.types48_sent || self.script.is_none() { return None; }
        self.veh33.types48_sent = true;
        let mut v: Vec<String> = self.defs.vehicles.iter().map(|d| d.vehicle_type.to_ascii_lowercase()).collect();
        v.sort(); v.dedup();
        Some(v)
    }
    /// sweep47 p3: pending 'player sits in this mission car' (character_add_vehicle #PLAYER# seat 0). Waits <= 15 s for the car.
    pub fn take_enter47(&mut self, dt: f32) -> Option<VehicleId> {
        let (n, t) = self.veh33.enter47.take()?;
        if let Some(id) = self.veh_id47(&n) { return Some(id); }
        if t + dt < 15.0 { self.veh33.enter47 = Some((n, t + dt)); } else { log::warn!("sweep47: {n} never spawned - player not seated"); }
        None
    }
    /// mission47 (bot): destroy a script mover (its on_mover_destroyed callback runs).
    pub fn bot_destroy_mover47(&mut self, m: &str) {
        if let Some(s) = self.script.as_mut() { s.mover_destroyed(m); }
    }
    /// mission47 (bot): physics id of a live mission car (cts name, any case).
    pub fn veh_id47(&self, name: &str) -> Option<VehicleId> {
        let key = name.to_ascii_lowercase();
        self.veh33.cars.iter().find(|c| c.0 == key).map(|c| c.1)
    }
    /// mission33 (bot): destroy live lab equipment within `r` m, as the E plant does. Returns the mover.
    pub fn bot_plant33(&mut self, ppos: Vec3, r: f32) -> Option<String> {
        let s = self.script.as_mut()?;
        let m = s.live_movers().into_iter().find(|m| self.defs.nav(&super::equipment_nav(m)).is_some_and(|n| (n.pos - ppos).length() < r))?;
        log::info!("mission: equipment {m} destroyed (bot plant)");
        s.mover_destroyed(&m);
        Some(m)
    }
    /// mover185: bullets and rockets on a mover the script waits for (lc10: the jet, retail 15000 hit points): take-damage callback,
    /// the retail damage bar, death explosion, on_mover_destroyed.
    pub fn mover185_hits(&mut self, hits: &[(Vec3, f32)], combat: &mut crate::combat::Combat) {
        super::mover185::guns(combat, self.script.as_ref().is_some_and(|s| s.live_movers().iter().any(|m| super::mover185::is_jet(m))));
        let Some(s) = self.script.as_mut() else { return };
        for m in s.live_movers() {
            let Some(d) = super::mover185::damage(&m, hits) else { continue };
            s.report_vehicle_hp76(d.name, d.hp);
            if d.hurt { s.report_take_damage35(d.name, "#PLAYER#"); }
            if d.dead {
                combat.fx.explosion_named(d.at, "learjet");
                crate::sfx::explosion130("learjet", d.at);
                s.mover_destroyed(&m);
            }
        }
    }
    /// mission35: this frame's bullet hits (combat.world_hits, before vehdamage): a hit within 3.5 m of a live
    /// mission vehicle wakes its on_take_damage callback (tss04 start_fight, wr01 caravan_attacked), once a second.
    pub fn world_hits35(&mut self, hits: &[(Vec3, f32)]) {
        if hits.is_empty() || !super::script::on35() { return; }
        let Some(s) = self.script.as_mut() else { return };
        let now = std::time::Instant::now();
        for (name, ..) in &self.veh33.cars {
            let Some(p) = s.veh_pos35(name) else { continue };
            if !hits.iter().any(|(h, _)| (*h - p).length() < 3.5) { continue; }
            if self.veh33.dmg_t35.get(name).is_some_and(|t| now.duration_since(*t).as_secs_f32() < 1.0) { continue; }
            if s.report_take_damage35(name, "#PLAYER#") { log::info!("mission35 veh: {name} took damage -> on_take_damage"); }
            self.veh33.dmg_t35.insert(name.clone(), now);
        }
    }
    /// mission44: recruit key (Y / pad D-pad up, same as homies30) pressed near a mission NPC with an on_recruit
    /// callback (vk01 hos) -> recruit it. Range GUESSED = homies30 RECRUIT_RANGE 6 m. Edge-triggered.
    pub fn recruit_key44(&mut self, down: bool, on_foot: Option<Vec3>) {
        static HELD44: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let was = HELD44.swap(down, std::sync::atomic::Ordering::Relaxed);
        if !down || was || !super::script::on44() { return; }
        let (Some(p), Some(s)) = (on_foot, self.script.as_mut()) else { return };
        let best = s.recruitable44().into_iter().map(|(n, q)| ((q - p).length(), n)).filter(|(d, _)| *d < 6.0)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, n)) = best { s.recruit44(&n); }
    }
    /// recruit167 (#305): retail group recruit (sub_82483DB8): the mission NPCs waiting for on_recruit within 6 m of `at`
    /// (range GUESSED = homies30), nearest first. The app recruits as many as there are free slots (recruit_bot44 each).
    pub fn recruitable167(&self, at: Vec3) -> Vec<(String, Vec3)> {
        if !super::script::on44() { return Vec::new(); }
        let Some(s) = self.script.as_ref() else { return Vec::new() };
        let mut c: Vec<(f32, String, Vec3)> = s.recruitable44().into_iter().map(|(n, q)| ((q - at).length(), n, q)).filter(|x| x.0 < 6.0).collect();
        c.sort_by(|a, b| a.0.total_cmp(&b.0));
        c.into_iter().map(|x| (x.1, x.2)).collect()
    }
    /// recruit167: (retail persona of the drawn variant (character.xtbl association), preset, id) of a mission NPC by script name.
    pub fn persona167(&self, name: &str) -> Option<(String, String, u64)> {
        let a = self.actors.list.iter().find(|a| a.name.eq_ignore_ascii_case(name))?;
        let p = crate::recruit167::persona_of(&a.preset, self.actors.gpu_char(&a.preset).and_then(|c| c.ch.variant.as_deref()), a.id)?;
        Some((p, a.preset.clone(), a.id))
    }
    /// mission44: test bot recruit (see recruit_key44).
    pub fn recruit_bot44(&mut self, name: &str) -> bool {
        self.script.as_mut().is_some_and(|s| s.recruit44(name))
    }
    /// mission34: take the pending 'player out of the car' request (app.rs does the drive exit).
    pub fn take_exit34(&mut self) -> Option<Option<(Vec3, f32)>> {
        self.veh33.exit34.take()
    }
    /// mission33: one frame of the live mission vehicles. Call after `update`.
    /// car131 NPC131 (#157/#161): seated mission NPCs with the live Drive car they sit in: (actor lower case, car, seat 0 = driver).
    pub(crate) fn npc_seats131(&self) -> Vec<(String, VehicleId, usize)> {
        let Some(script) = self.script.as_ref() else { return Vec::new() };
        script.seats131().into_iter().filter_map(|(n, v, st)| { let r = self.veh33.cars.iter().find(|c| c.0 == v && !c.3).map(|c| (n.clone(), c.1, st));
            if r.is_none() { static LOG139: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new()); if let Ok(mut l) = LOG139.lock() && !l.contains(&n) { l.push(n.clone()); log::info!("drv139: {n} seated in {v} seat {st} - car not a live mission car (veh33) -> hidden ride"); } } /* car139 #157 diag */
            r }).collect()
    }
    pub fn vehicles33_frame(&mut self, drive: &mut crate::drive::Drive, physics: &mut PhysicsWorld, types: &[(&str, &Car, &HandlingParams)], roads37: Option<(&stilwater_traffic2::LaneGraph, &[u8])>) { // mission37: roads37
        if !on() { return; }
        mspawn125_qa(physics, drive, types); // car125 (#134 look test only, inert without the env)
        let Some(script) = self.script.as_mut() else {
            crate::combat::PASSENGER75.store(false, std::sync::atomic::Ordering::Relaxed); // sr1mis75
            if !self.veh33.cars.is_empty() || !self.veh33.groups.is_empty() {
                // Mission over: the cars stay in the world as ordinary cars (retail release_to_world).
                self.veh33 = Veh33::default();
            }
            return;
        };
        let vis = script.vehicle_vis();
        let driving = drive.driving_id();
        // mission50: a script ride (lc09 'protect the car': player in seat 1, Dex drives) - the mission drives that car.
        let ride50 = if super::script::on50() { script.ride47() } else { None };
        let ride_id50 = ride50.as_ref().and_then(|r| self.veh33.cars.iter().find(|c| &c.0 == r).map(|c| c.1));
        drive.passenger50 = ride_id50.is_some() && driving == ride_id50;
        crate::combat::PASSENGER75.store(drive.passenger50, std::sync::atomic::Ordering::Relaxed); // sr1mis75 TURRET75
        let driving = if drive.passenger50 { None } else { driving }; // mission50: the ride car is driven by the script
        for d in &self.defs.vehicles {
            let key = d.name.to_ascii_lowercase();
            let by_group = d.group.as_ref().is_some_and(|g| self.veh33.groups.contains(&g.to_ascii_lowercase()));
            let want = vis.get(&key).copied().unwrap_or(by_group); // vehicle_show / vehicle_hide win over the group
            let have = self.veh33.cars.iter().position(|c| c.0 == key);
            match (want, have) {
                (true, None) if !self.veh33.failed.contains(&key) => {
                    let nav = self.defs.nav(&d.start_nav).or_else(|| self.defs.nav(&d.name));
                    let (Some(n), Some(t)) = (nav, pick(&d.vehicle_type, types)) else {
                        if types.is_empty() { continue; } // traffic types still loading: try again
                        log::warn!("mission33 veh: {} ({}) no start nav {} - not spawned", d.name, d.vehicle_type, d.start_nav);
                        self.veh33.failed.insert(key);
                        continue;
                    };
                    // mission47: the SR1 traffic types stream in 45-90 s after the start, SR2 types first: lc02_truck became
                    // sr2_truck_2dr_pickup06 (SR2 hp, destroyed during the escort, job 5230) and vk06b's chariot an SR2
                    // lowrider (5031). Wait for the SR1 types while they are still arriving (count changed in the last
                    // 20 s, or none yet), at most 120 s per car, then take what pick() gives. STILWATER_MISSION47=0 = old.
                    // Also while a truck / van is wanted and pick() fell back to an SR1 car of another class (5430: lc02_truck
                    // became car_2dr_compact01 3 s before the SR1 truck_2dr_pickup02 arrived). // mission47
                    let wl = d.vehicle_type.to_ascii_lowercase();
                    let tl = t.0.to_ascii_lowercase();
                    // mission48: the exact retail type was requested (request_types48) and is still loading: wait <= 90 s.
                    if super::script::on48() && tl != wl && crate::traffic::type48_pending(&wl) {
                        let now = std::time::Instant::now();
                        let first = *self.veh33.wait47.entry(key.clone()).or_insert_with(|| {
                            log::info!("mission48 veh: {} waits for its retail type {} (loading)", d.name, d.vehicle_type);
                            now
                        });
                        if now.duration_since(first).as_secs_f32() < 90.0 { continue; }
                    }
                    let off_class = ["truck", "van"].iter().any(|c| wl.contains(c) && !tl.contains(c));
                    if super::script::on47() && (crate::sr2_cars::is_sr2(t.0) || off_class) {
                        let now = std::time::Instant::now();
                        let sr1n = types.iter().filter(|t| !crate::sr2_cars::is_sr2(t.0)).count();
                        if self.veh33.sr1n47.1.is_none() || sr1n != self.veh33.sr1n47.0 { self.veh33.sr1n47 = (sr1n, Some(now)); }
                        let streaming = sr1n == 0 || self.veh33.sr1n47.1.is_some_and(|c| now.duration_since(c).as_secs_f32() < 20.0);
                        let first = *self.veh33.wait47.entry(key.clone()).or_insert_with(|| {
                            log::info!("mission47 veh: {} would be {} - waiting for SR1 types of its class ({} loaded)", d.name, t.0, sr1n);
                            now
                        });
                        if streaming && now.duration_since(first).as_secs_f32() < 120.0 { continue; }
                    }
                    // mission51: a car that waited for its type spawns where other mission cars already stand: wr01's
                    // escort drove onto the semi's start nav while the semi loaded, the semi spawned inside it and both were
                    // launched 60 m up and stuck there (scene12_5362 TIMEOUT 'Hijack the truck!'). Move them 12 m aside first.
                    if super::script::on51() && self.veh33.wait47.contains_key(&key) {
                        let (sp, yw) = (n.pos, n.engine_yaw());
                        let side = Vec3::new(yw.cos(), 0.0, -yw.sin());
                        let near: Vec<(String, VehicleId, Vec3)> = self.veh33.cars.iter().filter(|c| !c.2 && !c.3)
                            .filter_map(|c| physics.vehicle(c.1).map(|v| (c.0.clone(), c.1, v.sim.position)))
                            // car125 MSPAWN125 (#134 USER s125 shot 06 'floating tilted lowrider above the loading dock'): USER log
                            // 12:39:37 'mission51: tss02_car_lc1 stood on tss02_car_lc2's spawn spot (524,-3,393) - moved aside to
                            // (513,-4,389)': lc1 stood on ITS OWN retail spot 7.3 m beside lc2 (retail parks the two LC cars side by
                            // side), not on lc2's spot, and the 12 m move put it into the loading dock. Only a car that really
                            // overlaps the new car's footprint (< 4.5 m centre to centre, GUESSED ~ car length) is moved now.
                            .filter(|(_, _, q)| Vec3::new(q.x - sp.x, 0.0, q.z - sp.z).length() < if mspawn125_on() { 4.5 } else { 8.0 } && (q.y - sp.y).abs() < 5.0).collect();
                        for (k, (nm, id, q)) in near.into_iter().enumerate() {
                            let s = if (q - sp).dot(side) >= 0.0 { 1.0 } else { -1.0 };
                            let w = sp + side * s * (12.0 + 6.0 * k as f32);
                            let floor = physics.raycast_static(w + Vec3::Y * 4.0, -Vec3::Y, 10.0).map_or(sp.y, |h| h.point.y);
                            physics.place_vehicle(id, Vec3::new(w.x, floor + 0.5, w.z), yw);
                            log::info!("mission51: {} stood on {}'s spawn spot ({:.0},{:.0},{:.0}) - moved aside to ({:.0},{:.0},{:.0})", nm, d.name, sp.x, sp.y, sp.z, w.x, floor, w.z);
                        }
                    }
                    match drive.park(physics, t.0, t.1, t.2, n.pos + Vec3::Y * 0.3, n.engine_yaw()) {
                        Some(id) => {
                            log::info!("mission33 veh: {} spawned as {} (retail type {}) at ({:.1},{:.1},{:.1})", d.name, t.0, d.vehicle_type, n.pos.x, n.pos.y, n.pos.z);
                            if let Some(w) = self.veh33.wait47.get(&key) { log::info!("mission47 veh: {} spawned after {:.1} s wait", d.name, w.elapsed().as_secs_f32()); }
                            self.veh33.cars.push((key, id, false, false));
                        }
                        None => { self.veh33.failed.insert(key); }
                    }
                }
                (false, Some(i)) if driving != Some(self.veh33.cars[i].1) => {
                    let (n, id, ..) = self.veh33.cars.remove(i);
                    drive.unpark(physics, id);
                    log::info!("mission33 veh: {n} removed (hidden / group destroyed)");
                }
                _ => {}
            }
        }
        if super::script::stop137_on() {
            // stop137: brake on the script's vehicle_stop('#PLAYER#'); out of the car the player's 'vehicle' speed is 0
            match driving.and_then(|id| physics.vehicle_mut(id)) {
                Some(v) => {
                    if script.stop137() {
                        v.sim.velocity *= 0.85; // GUESSED brake (~1 s from 50 km/h at 60 fps)
                        v.sim.angular_velocity *= 0.85;
                        if v.sim.velocity.length() < 0.3 { v.sim.velocity = Vec3::ZERO; v.sim.angular_velocity = Vec3::ZERO; script.clear_stop137(); log::info!("stop137: player car stopped"); }
                    }
                    script.report_vehicle_speed("#PLAYER#", v.sim.velocity.length());
                }
                None => {
                    script.report_vehicle_speed("#PLAYER#", 0.0);
                    if script.stop137() { script.clear_stop137(); log::info!("stop137: player on foot - stop done"); }
                }
            }
        } else if let Some(id) = driving && let Some(v) = physics.vehicle(id) { script.report_vehicle_speed("#PLAYER#", v.sim.velocity.length()); } // mission34
        // mission36: scripted drives (vehicle_pathfind_to / vehicle_turret_base_to): steer + throttle the real car
        // through the navpoints. GUESSED: 14 m/s cruise (retail AI speed unknown), slows in turns, no traffic avoidance.
        // sweep47 p4 (applied by mission47): teleport_vehicle -> place the live car on the floor at the navpoint; a car
        // not spawned yet (vehicle_show this frame) stays pending.
        if let Some(v) = script.take_seat47() { self.veh33.enter47 = Some((v, 0.0)); } // sweep47 p3
        for (v, p, yaw) in script.tp47() {
            let Some(id) = self.veh33.cars.iter().find(|c| c.0 == v).map(|c| c.1) else { continue };
            // mission47: the player drives it (wr08 Julius's car, job 5434): placing it under him dropped him out of the car
            // (wr08_left_car_too_long). He is already driving there - leave the car alone.
            if super::script::on47() && driving == Some(id) { log::info!("sweep47: {v} teleport skipped (player drives it)"); script.tp47_done(&v); continue; }
            let floor = physics.raycast_static(p + Vec3::Y * 3.0, -Vec3::Y, 10.0).map_or(p.y, |h| h.point.y);
            physics.place_vehicle(id, Vec3::new(p.x, floor + 0.5, p.z), yaw);
            log::info!("sweep47: {v} placed at ({:.0},{:.0},{:.0})", p.x, floor, p.z);
            script.tp47_done(&v);
        }
        // sweep47 p6 (applied by mission47): attached cars ride their parent. GUESSED offsets (retail carrier slot bones of
        // sp_trailer_carri01 not decoded): trailer 9.5 m behind the cab; carrier slots 0-3 lower deck, 4-6 upper deck.
        if super::script::on47() {
            for (child, parent, slot) in script.attach47() {
                let (Some(cid), Some(pid)) = (self.veh33.cars.iter().find(|c| c.0 == child).map(|c| c.1), self.veh33.cars.iter().find(|c| c.0 == parent).map(|c| c.1)) else { continue };
                let Some((pp, pr, pv)) = physics.vehicle(pid).map(|v| (v.sim.position, v.sim.rotation, v.sim.velocity)) else { continue };
                let off = match slot { -1 => Vec3::new(0.0, 0.0, -9.5), 0..=3 => Vec3::new(0.0, 1.3, 6.0 - 4.0 * slot as f32), _ => Vec3::new(0.0, 3.0, 4.5 - 4.5 * (slot - 4) as f32) };
                // mission49: retail placement. The sp_trailer_carri01 origin is its front (bbox z -17.4..1.2) and its 7 seat
                // locators are the carrier slots (one per wr09 car, decks/ramps; dump test sr-vehicle veh49_carrier, job
                // scene12_5350). Car origin = locator + the carried car's wheel-bottom depth along the slot's up. Trailer: hitch
                // 2.8 m behind the cab origin (between the semi's rear axles, GUESSED: no hitch locator in retail) at the height
                // that puts both on the same ground (lowest wheel bottom of each). Slot -> locator order GUESSED (SR1 seat order).
                let (off, rot) = if super::script::on49() {
                    let ground = |id: VehicleId| physics.vehicle(id).map(|v| v.sim.wheels.iter().map(|w| w.mount.y - w.radius).fold(0.0f32, f32::min)).unwrap_or(0.0);
                    const SLOTS49: [([f32; 3], [f32; 4]); 7] = [
                        ([0.0, -0.7276, -14.8668], [0.006, 0.0, 0.0, 0.99998]),   // driver
                        ([0.0, 1.0159, -1.3813], [0.0, 0.0, 0.0, 1.0]),           // front_passenger
                        ([0.0, 1.184, -6.373], [-0.0196, 0.0, 0.0, 0.99981]),     // rear_left_passenger
                        ([0.0, 2.0476, -11.1076], [0.0, 0.0, 0.0, 1.0]),          // rear_right_passenger
                        ([0.0, 1.7484, -15.5964], [0.0792, 0.0, 0.0, 0.99686]),   // other_passenger_1
                        ([0.0, -0.8051, -6.2939], [0.0, 0.0, 0.0, 1.0]),          // other_passenger_2
                        ([0.0, 0.0829, -10.5463], [0.0098, 0.0, 0.0, 0.99995]),   // other_passenger_3
                    ];
                    if slot < 0 {
                        (Vec3::new(0.0, ground(pid) - ground(cid), -2.8), glam::Quat::IDENTITY)
                    } else {
                        let (l, q) = SLOTS49[(slot as usize).min(6)];
                        let q = glam::Quat::from_array(q).normalize();
                        (Vec3::from(l) + q * (Vec3::Y * -ground(cid)), q)
                    }
                } else { (off, glam::Quat::IDENTITY) };
                // mission51b: the parent (and the parent's own parent: the semi of a carrier) passes through this child's
                // box - the semi's wheels stood on its overlapping trailer and climbed to y 75 (wr01 TIMEOUT).
                if super::script::on51() {
                    let mut chain = vec![pid];
                    if let Some(gp) = script.attach47().iter().find(|a| a.0 == parent).and_then(|a| self.veh33.cars.iter().find(|c| c.0 == a.1).map(|c| c.1)) { chain.push(gp); }
                    for p in chain {
                        if let Some(pv) = physics.vehicle_mut(p) { if !pv.ignore51.contains(&cid) { pv.ignore51.push(cid); } }
                    }
                    if let Some(cv) = physics.vehicle_mut(cid) { if !cv.ignore51.contains(&pid) { cv.ignore51.push(pid); } }
                }
                if let Some(v) = physics.vehicle_mut(cid) {
                    v.sim.position = pp + pr * off;
                    v.sim.rotation = pr * rot;
                    v.sim.velocity = pv;
                    v.sim.angular_velocity = Vec3::ZERO;
                    if slot >= 0 { v.asleep = true; } // carried cars do not simulate (a trailer still rolls on its wheels)
                    // mission49: the trailer box now overlaps the cab's rear and holds the carried cars: its own sweep would
                    // slide it off its hitch every step (it is re-placed each frame anyway) - it rides like the cars.
                    if slot < 0 && super::script::on49() { v.asleep = true; }
                }
            }
        }
        // mission51b: retail vehicle_infinite_mass / vehicle_set_explosion_damage_multiplier (vk06b chariot).
        if super::script::on51() {
            drive.expl_mult51.clear();
            for (v, inf, mult) in script.mods51() {
                let Some(id) = self.veh33.cars.iter().find(|c| c.0 == v).map(|c| c.1) else { continue };
                if let Some(pv) = physics.vehicle_mut(id) { pv.infinite_mass51 = inf; }
                if mult != 1.0 { drive.expl_mult51.insert(id, mult); }
                // mission52 diag: what the protected car hits (other car / world), closing speed.
                if super::script::on52() && let Some(pv) = physics.vehicle(id) {
                    for i in pv.impacts.iter().filter(|i| i.normal.y.abs() < 0.6 && i.speed > 3.0) {
                        let other = i.other.map(|o| self.veh33.cars.iter().find(|c| c.1 == o).map_or_else(|| format!("car {:?}", o), |c| c.0.clone()));
                        log::info!("mission52 impact: {v} closing {:.1} m/s vs {} at ({:.0},{:.0},{:.0}) own speed {:.1}", i.speed, other.as_deref().unwrap_or("world"), i.point.x, i.point.y, i.point.z, pv.sim.velocity.length());
                    }
                }
            }
        }
        let paths36 = if super::script::on36() { script.paths36() } else { Vec::new() };
        self.veh33.blocked178.clear(); // drive178
        let now36 = std::time::Instant::now();
        // mission38: teleport_vehicle_notoriety_pos - retail puts the car at a notoriety (police-style) spawn spot near
        // the player; here: the road lane point 60-110 m away that lies behind the player's heading (nearest to 85 m),
        // facing along the lane. GUESSED distances (retail spawn ring not decoded).
        if let Some((g, off)) = roads37 {
            for v in script.noto38() {
                let Some(id) = self.veh33.cars.iter().find(|c| c.0 == v).map(|c| c.1) else { continue };
                let pp = script.player_pos38();
                let pf = driving.and_then(|d| physics.vehicle(d)).map(|pv| {
                    let h = Vec3::new(pv.sim.velocity.x, 0.0, pv.sim.velocity.z);
                    if h.length() > 2.0 { h.normalize() } else { let y = pv.yaw(); Vec3::new(y.sin(), 0.0, y.cos()) }
                });
                // keep clear of the other mission cars (vk05 places three ambush cars in one frame).
                let others: Vec<Vec3> = self.veh33.cars.iter().filter(|c| c.0 != v).filter_map(|c| physics.vehicle(c.1).map(|o| o.sim.position)).collect();
                let mut best: Option<(f32, Vec3, f32)> = None;
                for (i, e) in g.edges.iter().enumerate() {
                    if e.polyline.len() < 2 || off.get(i).copied() == Some(2) { continue; }
                    for w in e.polyline.windows(2) {
                        let q = w[0];
                        let d = Vec3::new(q.x - pp.x, 0.0, q.z - pp.z);
                        let l = d.length();
                        if !(60.0..=110.0).contains(&l) || (q.y - pp.y).abs() > 8.0 || others.iter().any(|o| o.distance(q) < 15.0) { continue; }
                        let behind = pf.map_or(0.0, |f| f.dot(d / l));
                        let score = (l - 85.0).abs() + 40.0 * behind; // behind the player first
                        let dir = w[1] - w[0];
                        if best.as_ref().is_none_or(|b| score < b.0) { best = Some((score, q, dir.x.atan2(dir.z))); }
                    }
                }
                if let Some((_, q, yaw)) = best {
                    let floor = physics.raycast_static(q + Vec3::Y * 3.0, -Vec3::Y, 10.0).map_or(q.y, |h| h.point.y);
                    physics.place_vehicle(id, Vec3::new(q.x, floor + 0.5, q.z), yaw);
                    log::info!("mission38: {v} placed at notoriety spot ({:.0},{:.0},{:.0}), {:.0} m from the player", q.x, floor, q.z,
                        Vec3::new(q.x - pp.x, 0.0, q.z - pp.z).length());
                }
                script.noto38_done(&v);
            }
        }
        let chases38 = script.chases38();
        let mut boxes40: Option<Vec<(Vec3, glam::Quat, Vec3)>> = None; // mission40 AVOID40: car boxes, once per frame
        for c in self.veh33.cars.iter() {
            if driving != Some(c.1) && crate::mission::actors::car128::dead_driver158(c.1) { physics.set_controls(c.1, sr_vehicle::sim::Controls { throttle: 0.0, brake: 0.0, steer: 0.0, handbrake: false }); continue; } // car131b KILL158: dead driver -> the car coasts
            // mission38: vehicle_chase / vehicle_flee (no scripted path): drive after the target on the roads (direct
            // pursuit inside 60 m), or away from the player. GUESSED: 25 m/s cruise unless vehicle_speed_override,
            // no ram -> ease off inside 15 m (stops at ~6 m).
            if !paths36.iter().any(|p| p.0 == c.0) && let Some((_, tgt, ram, ovr)) = chases38.iter().find(|h| h.0 == c.0).cloned() {
                if driving == Some(c.1) { script.chase_end185(&c.0); } // mover185: his old order ends (tss03: the bus drove off the crossing, empty)
                if driving == Some(c.1) || drive.wrecked_id(c.1) { continue; }
                let Some(v) = physics.vehicle(c.1) else { continue };
                let (pos, vel, yaw) = (v.sim.position, v.sim.velocity, v.yaw());
                let pp = script.player_pos38();
                let goal = tgt.unwrap_or_else(|| pos + Vec3::new(pos.x - pp.x, 0.0, pos.z - pp.z).normalize_or(Vec3::Z) * 300.0);
                let dist = Vec3::new(goal.x - pos.x, 0.0, goal.z - pos.z).length();
                let mut aim = goal;
                if let Some((g, off)) = roads37 && dist > 60.0 {
                    let r = self.veh33.route37.get(&c.0);
                    let stale = r.is_none_or(|r| r.0.distance(goal) > 40.0 || r.2 >= r.1.len());
                    let waited = self.veh33.plan_t37.get(&c.0).is_none_or(|t| now36.duration_since(*t).as_secs_f32() > 3.0);
                    if stale && waited {
                        self.veh33.plan_t37.insert(c.0.clone(), now36);
                        let pts = road_route37(g, off, pos, Vec3::new(yaw.sin(), 0.0, yaw.cos()), goal).unwrap_or_default();
                        if pts.is_empty() || !self.veh33.route37.contains_key(&c.0) { log::info!("mission38 chase route: {} -> ({:.0},{:.0}) {} points", c.0, goal.x, goal.z, pts.len()); }
                        self.veh33.route37.insert(c.0.clone(), (goal, pts, 0));
                    }
                    if let Some(r) = self.veh33.route37.get_mut(&c.0) {
                        while r.2 < r.1.len() && Vec3::new(r.1[r.2].x - pos.x, 0.0, r.1[r.2].z - pos.z).length() < 9.0 { r.2 += 1; }
                        if r.2 < r.1.len() { aim = r.1[r.2]; }
                    }
                }
                let spd = Vec3::new(vel.x, 0.0, vel.z).length();
                let log_t = self.veh33.driving36.entry(c.0.clone()).or_insert(now36 - std::time::Duration::from_secs(10));
                if now36.duration_since(*log_t).as_secs_f32() > 2.0 {
                    *log_t = now36;
                    log::info!("mission38 {}: {} at ({:.0},{:.0},{:.0}) {:.1} m/s, target ({:.0},{:.0}) {:.0} m", if tgt.is_some() { "chase" } else { "flee" },
                        c.0, pos.x, pos.y, pos.z, spd, goal.x, goal.z, dist);
                }
                let to = Vec3::new(aim.x - pos.x, 0.0, aim.z - pos.z);
                let f = Vec3::new(yaw.sin(), 0.0, yaw.cos());
                let d = to / to.length().max(1e-3);
                let cross = f.x * d.z - f.z * d.x;
                let dot = f.dot(d);
                let mut steer = (-cross * 2.5).clamp(-1.0, 1.0);
                if dot < 0.0 { steer = if cross <= 0.0 { 1.0 } else { -1.0 }; }
                let mut want = ovr.unwrap_or(25.0) * (0.35 + 0.65 * dot.max(0.0));
                if tgt.is_some() && !ram && dist < 15.0 { want *= ((dist - 6.0) / 9.0).clamp(0.0, 1.0); }
                let throttle = if spd < want { 1.0 } else { 0.0 };
                let brake = if spd > want + 3.0 { 0.6 } else { 0.0 };
                let mut ctl = sr_vehicle::sim::Controls { throttle, brake, steer, handbrake: false };
                unstick38(&mut self.veh33.stuck38, &c.0, spd, want, now36, &mut ctl);
                physics.set_controls(c.1, ctl);
                continue;
            }
            let Some((_, next, last, stop)) = paths36.iter().find(|p| p.0 == c.0).cloned() else {
                if self.veh33.driving36.remove(&c.0).is_some() {
                    physics.set_controls(c.1, sr_vehicle::sim::Controls { handbrake: true, ..Default::default() });
                }
                continue;
            };
            if driving == Some(c.1) || drive.wrecked_id(c.1) { script.path36_fail(&c.0); continue; }
            let Some(v) = physics.vehicle(c.1) else { continue };
            let (pos, vel, yaw) = (v.sim.position, v.sim.velocity, v.yaw());
            let dist = Vec3::new(next.x - pos.x, 0.0, next.z - pos.z).length();
            // vk154 SPEED154 (#284, default: only speed 0): vehicle_speed_override also holds for a path drive. Only as a cap (our 14 m/s cruise is
            // GUESSED and stays the maximum). 0 = stand still: lc02_follow_far stops the truck while the player is > 100 m away.
            let ovr154 = script.speed154(&c.0);
            if ovr154.is_some_and(|s| s < 0.5) {
                physics.set_controls(c.1, sr_vehicle::sim::Controls { brake: 1.0, handbrake: true, ..Default::default() });
                self.veh33.warp48.remove(&c.0); // standing on purpose: no 'stuck' hop
                self.veh33.stuck38.remove(&c.0);
                continue;
            }
            // mission37 ROAD37: steer along the road route to `next` (re-planned when the navpoint changes or
            // the route ran out short of it); the navpoint itself still decides 'reached'.
            let mut aim = next;
            if road37_on() && let Some((g, off)) = roads37 && dist > 25.0 && !script.path_navmesh37(&c.0) {
                let r = self.veh33.route37.get(&c.0);
                let new_goal = r.is_none_or(|r| r.0.distance(next) > 1.0);
                let used_up = r.is_some_and(|r| r.2 >= r.1.len());
                let waited = self.veh33.plan_t37.get(&c.0).is_none_or(|t| now36.duration_since(*t).as_secs_f32() > 3.0);
                if new_goal || (used_up && waited) {
                    self.veh33.plan_t37.insert(c.0.clone(), now36);
                    let f = Vec3::new(yaw.sin(), 0.0, yaw.cos());
                    let pts = if super::route178::on() { super::route178::route(g, off, pos, f, next).map(|r| r.0).unwrap_or_default() } // drive178 JAM178
                        else { road_route37(g, off, pos, f, next).unwrap_or_default() };
                    let end = pts.last().copied();
                    log::info!("drive178 route: {} {:.0} m by road, {:.0} m straight (jam178 {})", c.0, pts.windows(2).map(|w| w[0].distance(w[1])).sum::<f32>(), dist, super::route178::on());
                    log::info!("mission37 road: {} route to ({:.0},{:.0}): {} points, ends {:.0} m from it", c.0, next.x, next.z, pts.len(),
                        end.map_or(-1.0, |e| Vec3::new(e.x - next.x, 0.0, e.z - next.z).length()));
                    self.veh33.route37.insert(c.0.clone(), (next, pts, 0));
                }
                if let Some(r) = self.veh33.route37.get_mut(&c.0) {
                    if super::route178::on() { r.2 = super::route178::advance(&r.1, r.2, pos); } // drive178: never back to a point beside / behind us
                    // look ahead: skip points within 9 m (and ones behind us).
                    while r.2 < r.1.len() && Vec3::new(r.1[r.2].x - pos.x, 0.0, r.1[r.2].z - pos.z).length() < 9.0 { r.2 += 1; }
                    if r.2 < r.1.len() { aim = r.1[r.2]; } // else ran out: straight to the navpoint until the re-plan
                }
            }
            // mission40 AVOID40: a scripted driver (vehicle_should_obey_traffic false: lc02 truck) queued 75 s behind
            // stopped traffic (job 3581). Look 22 m ahead in our lane; a car there -> aim 3.5 m to whichever side is
            // free (passing at <= 9 m/s), both sides blocked -> slow down behind it. GUESSED distances/speeds
            // (retail pass logic not decoded; see Codex cx5_mission40_seatnpc).
            let mut cap40: Option<f32> = None;
            let mut avoid_txt = "";
            // mover185: lc10's gunner car (vehicle_infinite_mass + vehicle_ignore_repulsors in the script) does not queue behind the attack cars, it shoves them off the road.
            let shove185 = super::mover185::gunner() && script.ride47().is_some_and(|r| r.eq_ignore_ascii_case(&c.0));
            if shove185 {
                let f = Vec3::new(aim.x - pos.x, 0.0, aim.z - pos.z).normalize_or(Vec3::Z);
                let r = Vec3::new(f.z, 0.0, -f.x);
                let ids: Vec<_> = physics.vehicle_ids().filter(|i| *i != c.1).collect();
                for id in ids {
                    let Some(o) = physics.vehicle_mut(id) else { continue };
                    let rel = o.sim.position - pos;
                    if rel.y.abs() > 2.5 || !(0.5..7.0).contains(&rel.dot(f)) || rel.dot(r).abs() > 2.6 || o.sim.velocity.dot(f) > 8.0 { continue; }
                    let v = f * 7.0 + r * if rel.dot(r) >= 0.0 { 5.0 } else { -5.0 };
                    o.sim.velocity = Vec3::new(v.x, o.sim.velocity.y, v.z);
                    o.asleep = false;
                }
            }
            if super::script::on40() && !shove185 && dist > 10.0 && std::env::var("STILWATER_AVOID40").map_or(true, |v| v != "0") {
                let boxes = boxes40.get_or_insert_with(|| physics.car_boxes());
                // lane frame along the route (towards `aim`), not the body heading: an angled car passed into walls.
                let f = { let t = Vec3::new(aim.x - pos.x, 0.0, aim.z - pos.z); if t.length() > 1.0 { t.normalize() } else { Vec3::new(yaw.sin(), 0.0, yaw.cos()) } };
                let r = Vec3::new(f.z, 0.0, -f.x);
                let lane = |off: f32| boxes.iter().filter_map(|b| {
                    let rel = Vec3::new(b.0.x - pos.x, 0.0, b.0.z - pos.z);
                    let (ah, lat) = (rel.dot(f), rel.dot(r));
                    (rel.length() > 2.5 && (b.0.y - pos.y).abs() < 3.0 && ah > 1.0 && ah < 22.0 && (lat - off).abs() < 2.4).then_some((ah, b.0))
                }).fold((f32::MAX, Vec3::ZERO), |a, b| if b.0 < a.0 { b } else { a });
                let (ahead, bpos) = lane(0.0);
                // wall-clock wait timer per car: after 1.5 s blocked (Codex s25-seatnpc suggests 0.5-1 s, GUESSED), push on as before (3 s), then look again.
                let waited = WAIT40.with(|w| {
                    let mut w = w.borrow_mut();
                    let e = w.entry(c.0.clone()).or_insert((None, None));
                    if ahead >= f32::MAX { e.0 = None; }
                    if let Some(u) = e.1 { if now36 < u { return true; } e.1 = None; e.0 = None; }
                    false
                });
                // drive178 JAM178 (#316): stood still behind a car: tell the traffic who is in the way (TrafficDirector::yield178).
                let jam = {
                    let e = self.veh33.jam178.entry(c.0.clone()).or_insert((pos, now36));
                    if e.0.distance(pos) > 5.0 { *e = (pos, now36); }
                    now36.duration_since(e.1).as_secs_f32()
                };
                if super::route178::on() && jam > 1.5 && ahead < 16.0 { self.veh33.blocked178.push((bpos, pos, f, jam)); }
                if ahead < f32::MAX && !waited {
                    // a side with a wall / building / pole in the way (static ray at bumper height) is not free.
                    let wall = |off: f32| { let q = f * (ahead + 6.0) + r * off; let len = q.length();
                        physics.raycast_static(pos + Vec3::Y * 0.7, q / len, len).is_some() };
                    let (mut l, mut rr) = (lane(-3.5).0, lane(3.5).0);
                    if wall(-3.5) { l = 0.0; }
                    if wall(3.5) { rr = 0.0; }
                    let orig_aim = aim;
                    if l.max(rr) > ahead + 4.0 {
                        let off = if l >= rr { -3.5 } else { 3.5 };
                        aim = pos + f * (ahead + 6.0).min(to_len40(aim, pos)) + r * off;
                        cap40 = Some(9.0);
                        avoid_txt = " AVOID40 pass";
                    } else {
                        cap40 = Some(((ahead - 7.0) / 15.0).clamp(0.0, 1.0) * 14.0);
                        avoid_txt = " AVOID40 wait";
                    }
                    // standing (< 1 m/s) for 1.5 s while waiting or passing: push on along the route for 3 s.
                    let flat_spd = Vec3::new(vel.x, 0.0, vel.z).length();
                    let push = WAIT40.with(|w| {
                        let mut w = w.borrow_mut();
                        let e = w.entry(c.0.clone()).or_insert((None, None));
                        if flat_spd > 3.0 { e.0 = None; return false; }
                        let since = *e.0.get_or_insert(now36);
                        if now36.duration_since(since).as_secs_f32() > 1.5 { e.1 = Some(now36 + std::time::Duration::from_secs(3)); true } else { false }
                    });
                    if push {
                        log::info!("mission40 AVOID40: {} blocked 1.5 s by a car at ({:.0},{:.0},{:.0}) {:.0} m ahead (sides {:.0}/{:.0} m) - pushing on", c.0, bpos.x, bpos.y, bpos.z, ahead,
                            l.min(99.0), rr.min(99.0));
                        cap40 = None;
                        aim = orig_aim;
                    }
                } else if waited { avoid_txt = " AVOID40 push"; }
            }
            let to = Vec3::new(aim.x - pos.x, 0.0, aim.z - pos.z);
            let spd = Vec3::new(vel.x, 0.0, vel.z).length();
            let log_t = self.veh33.driving36.entry(c.0.clone()).or_insert(now36 - std::time::Duration::from_secs(10));
            if now36.duration_since(*log_t).as_secs_f32() > 2.0 {
                *log_t = now36;
                log::info!("mission36 drive: {} at ({:.0},{:.0},{:.0}) {:.1} m/s, next ({:.0},{:.0}) {:.0} m{}{}", c.0, pos.x, pos.y, pos.z, spd, next.x, next.z, dist, if last { " (last)" } else { "" }, avoid_txt);
            }
            // mission47: vk06b's chariot rocked 17-29 m short of the meeting point for 300 s (the meeting cars park on
            // it; stuck38 back-up loop, job 5430). Within 30 m of the LAST point for 12 s = arrived (GUESSED radius/time).
            let mut near47 = false;
            // Also an intermediate point (vk06b drive_by2: blocked 13-23 m short by the meeting cars for 200 s, job 5321).
            if super::script::on47() {
                if dist < 30.0 {
                    let t0 = *self.veh33.near47.entry(c.0.clone()).or_insert(now36);
                    if now36.duration_since(t0).as_secs_f32() > 12.0 { near47 = true; log::info!("mission47: {} parked {:.0} m short of its {} point for 12 s - reached", c.0, dist, if last { "last" } else { "next" }); }
                } else { self.veh33.near47.remove(&c.0); }
            }
            // mission48 WARP48: vk06b's chariot rocked at (337,17,-904) 67 m short of its next point for 4-18 min (stuck38
            // back-up loop against the bridge rail, jobs 5438 / 00:33Z). No 5 m progress in 25 s (not parked near the point)
            // = hop 15 m along the road route towards it, on the floor (GUESSED; retail AI navigates around).
            // mission50: vk06b's chariot rocked 24-34 m short of (275,-968) for 60+ s, the > 30 m test reset the timer each
            // time it got within 30 m -> never hopped, crash damage destroyed it (scene12_5358 vk06b_fail_car_destroyed).
            if super::script::on48() && !near47 && dist > if super::script::on50() { 15.0 } else { 30.0 } {
                let e = self.veh33.warp48.entry(c.0.clone()).or_insert((dist, now36));
                if dist < e.0 - 5.0 { *e = (dist, now36); self.veh33.good51.insert(c.0.clone(), pos); self.veh33.stuck53.remove(&c.0); } // mission51: + last good spot
                // mission53: vk06b's chariot backed up and re-hit the same wall at 8-12 m/s up to 8 times in one 25 s window
                // (scene12_6101 run 1: 39 'world' crashes = 3722 of its 5500 hp, e.g. 8 hits at (990,-1120) in 47 s, then
                // died at 913 s). The 2nd back-up without 5 m progress = hop now (GUESSED; retail AI drives around).
                else if now36.duration_since(e.1).as_secs_f32() > 25.0 || (super::script::on53() && self.veh33.stuck53.get(&c.0).copied().unwrap_or(0) >= 2) {
                    if super::script::on53() { log::info!("mission53: {} hop after {} back-ups", c.0, self.veh33.stuck53.remove(&c.0).unwrap_or(0)); }
                    let to_a = Vec3::new(aim.x - pos.x, 0.0, aim.z - pos.z);
                    let dir = to_a / to_a.length().max(1e-3);
                    let step = to_a.length().min(15.0);
                    let p = pos + dir * step;
                    let mut floor = physics.raycast_static(p + Vec3::Y * 3.0, -Vec3::Y, 10.0).map_or(p.y, |h| h.point.y);
                    // mission51: lc02's truck dropped 11 m off the road at (550,17,640) (pushed by the ambush cars) and every
                    // hop re-landed it on the ground under the road for 5 min (audio12_5489 TIMEOUT). Fell > 4 m below the
                    // spot of its last progress = cast from that height instead, so the hop lands back on the road deck.
                    if super::script::on51() && let Some(g) = self.veh33.good51.get(&c.0) && pos.y < g.y - 4.0 {
                        if let Some(h) = physics.raycast_static(Vec3::new(p.x, g.y + 3.0, p.z), -Vec3::Y, 8.0) { floor = h.point.y; }
                        log::info!("mission51: {} is {:.0} m below its last good spot ({:.0},{:.0},{:.0}) - hop onto the road at y {:.1}", c.0, g.y - pos.y, g.x, g.y, g.z, floor);
                    }
                    physics.place_vehicle(c.1, Vec3::new(p.x, floor + 0.5, p.z), dir.x.atan2(dir.z));
                    log::info!("mission48 WARP48: {} no progress 25 s at ({:.0},{:.0},{:.0}), {:.0} m from its next point - hop {:.0} m to ({:.0},{:.0},{:.0})",
                        c.0, pos.x, pos.y, pos.z, dist, step, p.x, floor, p.z);
                    *e = (dist, now36);
                    self.veh33.stuck38.remove(&c.0);
                    continue;
                }
            } else { self.veh33.warp48.remove(&c.0); self.veh33.good51.remove(&c.0); } // mission51
            if dist < if last { 5.0 } else { 8.0 } || near47 {
                self.veh33.near47.remove(&c.0);
                script.path36_reached(&c.0);
                if last && stop { physics.set_controls(c.1, sr_vehicle::sim::Controls { brake: 1.0, handbrake: true, ..Default::default() }); }
                continue;
            }
            let f = Vec3::new(yaw.sin(), 0.0, yaw.cos());
            let d = to / to.length().max(1e-3); // mission37: towards `aim`
            let cross = f.x * d.z - f.z * d.x;
            let dot = f.dot(d);
            // steer > 0 = left; with +Y up a target towards +X while facing +Z gives cross < 0 = left.
            let mut steer = (-cross * 2.5).clamp(-1.0, 1.0);
            if dot < 0.0 { steer = if cross <= 0.0 { 1.0 } else { -1.0 }; }
            let mut want = 14.0 * (0.35 + 0.65 * dot.max(0.0)) * if last && stop { (dist / 25.0).clamp(0.3, 1.0) } else { 1.0 };
            if let Some(m) = cap40 { want = want.min(m); } // mission40
            if let Some(m) = ovr154 { want = want.min(m); } // vk154
            let throttle = if spd < want { 1.0 } else { 0.0 };
            let brake = if spd > want + 3.0 { 0.6 } else { 0.0 };
            let mut ctl = sr_vehicle::sim::Controls { throttle, brake, steer, handbrake: false };
            if unstick38(&mut self.veh33.stuck38, &c.0, spd, want, now36, &mut ctl) && super::script::on53() { *self.veh33.stuck53.entry(c.0.clone()).or_insert(0) += 1; } // mission38; mission53 count
            physics.set_controls(c.1, ctl);
        }
        // sr1mis77: script hit point writes (wr01: semi x1.5, carrier x10) change the live car's vehdamage pool.
        let mut q108 = std::mem::take(&mut self.veh33.hp108); // hp108: waiting writes first, in order
        q108.extend(script.take_hp77().into_iter().map(|(n, m, c)| (n, m, c, 0u32)));
        for (n, max, cur, age) in q108 {
            let id = self.veh33.cars.iter().find(|c| c.0.to_ascii_lowercase() == n).map(|c| c.1);
            let live = id.and_then(|i| drive.hp76(i));
            if super::script::hp108_on() {
                if live.is_none() && age < 1800 { self.veh33.hp108.push((n, max, cur, age + 1)); continue; } // ~30 s at 60 fps
                let base = *self.veh33.base108.entry(n.clone()).or_insert(live.map_or(1000.0, |l| l.1));
                let max2 = max.map(|m| if m < 0.0 { -m * base } else { m });
                let cur2 = cur.map(|c| if c < 0.0 { -c * base } else { c });
                let r = id.and_then(|i| drive.set_hp77(i, max2, cur2));
                log::info!("hp108: hit points {n} max {max:?}->{max2:?} cur {cur:?}->{cur2:?} base {base:.0} after {age} frames -> {r:?}");
                continue;
            }
            let r = id.and_then(|i| drive.set_hp77(i, max, cur));
            log::info!("sr1mis77: hit points {n} max {max:?} cur {cur:?} -> {r:?}");
        }
        for c in self.veh33.cars.iter_mut() {
            if !drive.has_car(c.1) { continue; }
            if let Some(v) = physics.vehicle(c.1) { script.report_vehicle_pos(&c.0, v.sim.position); script.report_vehicle_speed(&c.0, v.sim.velocity.length()); } // mission34: speed
            if super::script::on76() && let Some(hp) = drive.hp76(c.1) { script.report_vehicle_hp76(&c.0, hp); } // sr1mis76
            let inside = driving == Some(c.1);
            if inside != c.2 {
                c.2 = inside;
                log::info!("mission33 veh: player {} {}", if inside { "entered" } else { "left" }, c.0);
                if inside { script.report_vehicle_enter(&c.0, "#PLAYER#"); } else { script.report_vehicle_exit(&c.0, "#PLAYER#"); }
            }
            if !c.3 && drive.wrecked_id(c.1) {
                c.3 = true;
                log::info!("mission33 veh: {} destroyed", c.0);
                script.report_vehicle_destroyed(&c.0);
            }
        }
    }
}

/// mission40: flat distance from `p` to `aim`.
fn to_len40(aim: Vec3, p: Vec3) -> f32 { Vec3::new(aim.x - p.x, 0.0, aim.z - p.z).length() }

thread_local! {
    /// mission40 AVOID40: per scripted car (blocked since, pushing until).
    static WAIT40: std::cell::RefCell<std::collections::HashMap<String, (Option<std::time::Instant>, Option<std::time::Instant>)>> = Default::default();
}

/// car125 MSPAWN125 (#134): STILWATER_MSPAWN125=0 = old (mission51 moved every mission car within 8 m of a late spawn 12 m aside).
pub(crate) fn mspawn125_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MSPAWN125").map_or(true, |v| v.trim() != "0"))
}

/// car125 QA (#134 look test only): STILWATER_MSPAWN125_QA=<s> - <s> s after the first mission frame the physics car nearest
/// to the USER's spot is placed where mission51 put tss02_car_lc1 in the USER's game: (513, floor + 0.5, 389), lc2 nav yaw
/// (159 deg, from the logged move direction; GUESSED sign) - shows what that placement does next to the loading dock.
pub(crate) fn mspawn125_qa(physics: &mut PhysicsWorld, drive: &mut crate::drive::Drive, types: &[(&str, &Car, &HandlingParams)]) {
    static AT: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let Some(at) = *AT.get_or_init(|| std::env::var("STILWATER_MSPAWN125_QA").ok().and_then(|v| v.trim().parse().ok())) else { return };
    let t0 = *T0.get_or_init(std::time::Instant::now);
    if DONE.load(std::sync::atomic::Ordering::Relaxed) || t0.elapsed().as_secs_f32() < at { return; }
    let w = Vec3::new(513.0, 0.0, 389.0);
    // the lc cars' type (car_2dr_muscle03) when loaded, else any loaded type (geometry test only)
    let Some(t) = types.iter().find(|t| t.0.eq_ignore_ascii_case("car_2dr_muscle03")).or_else(|| types.first()) else { return };
    let floor = physics.raycast_static(Vec3::new(513.0, 0.7, 389.0), -Vec3::Y, 10.0).map_or(-4.0, |h| h.point.y);
    // spawn as mission33 does (park at the lc1 retail spot), then the mission51 move: place at floor + 0.5
    let Some(id) = drive.park(physics, t.0, t.1, t.2, Vec3::new(517.0, -3.5, 391.6), 159f32.to_radians()) else { return };
    DONE.store(true, std::sync::atomic::Ordering::Relaxed);
    physics.place_vehicle(id, Vec3::new(w.x, floor + 0.5, w.z), 159f32.to_radians());
    log::info!("car125 QA: {} parked at the lc1 spot, then moved like mission51", t.0);
    log::info!("car125 QA: car {id:?} placed like mission51 lc1 at (513,{:.2},389)", floor + 0.5);
}
