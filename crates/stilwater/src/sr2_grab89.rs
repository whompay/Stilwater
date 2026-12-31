// SPDX-License-Identifier: Apache-2.0
//! grab89 (session 89): SR2 free-roam street pedestrians that are combat fighters (crowd -> fighter hand-off).
//! New file, owner grab89. STILWATER_GRAB89=0 = old behaviour (empty sidewalks, Ctrl grab always whiffs in free roam).
//!
//! CAUSE: SR2 free roam (sr2_map WalkMap) had no sidewalk pedestrians at all (only traffic77 drivers in cars, clerk89 clerks,
//! mission actors); sr2_combat grab (fight67) only sees sr2_combat fighters -> 'fight67: grab whiffed' on every Ctrl.
//! FIX: a small ambient population walking the RETAIL SR2 sidewalk graph; every ped is registered as an sr2_combat fighter
//! from spawn (hand-off = sr2_combat::add + Order::MoveTo per sidewalk edge), so the existing retail grab / human shield /
//! throw / release / neck snap (GML1_MG_* / GML1_HS_*), punches and gun hits work on them unchanged.
//!
//! RETAIL (VERIFIED):
//! - sidewalk graph = section 2 of sr2_city.city_pc, size u32 0xc6e44 at 0x2a0a40, directory at 0x2a0a44
//!   (count, offset) x4: nodes 8753 x 32 B (+0 float3 game pos), adjacency, edges 10441 x 16 B (+0 node A byte offset,
//!   +4 node B, +8 f32 width (3.0), +12 link: 0xffffffff = sidewalk, else crosswalk), crosswalk quads (sr2city58 notes).
//! - ped presets: ambient_peds('Default Spawn') of the retail spawn tables (Sr2Tables), gang characters skipped (sr2_peds 53 rule).
//! - civilians: hp from the preset rank via sr2_combat's tx_rank.
//! GUESSED (marked): population size, spawn / despawn ring, walk speed, lateral lane on the sidewalk, crosswalks not used,
//! panic radius / flee time, everybody flees (retail Gunfire_Evade cowers 90 % - civ67), no police notoriety for hurting peds.

use glam::{Mat4, Quat, Vec3};

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::sr2_combat::enabled() && std::env::var("STILWATER_GRAB89").map_or(true, |v| v.trim() != "0"))
}

/// grab90 (session 90): STILWATER_GRAB90 (default ON, =0 = grab89 behaviour): spawn points along sidewalk EDGES in the ring
/// (grab89 only took graph nodes: avg edge 22.6 m -> rings with sidewalks but no node in 14-48 m stayed empty), spawn-fail
/// diagnostics in the 5 s log, QA warp STILWATER_GRAB90_QA_POS.
pub(crate) fn on90() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GRAB90").map_or(true, |v| v.trim() != "0"))
}

fn env_f(k: &str, d: f32) -> f32 { std::env::var(k).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d) }

/// GUESSED: peds alive around the player (STILWATER_GRAB89_N).
fn max_peds() -> usize { env_f("STILWATER_GRAB89_N", 10.0).clamp(0.0, 40.0) as usize }
/// GUESSED: spawn ring (m) / despawn distance; a spawn in front of the camera needs SPAWN_VIEW m.
const SPAWN_MIN: f32 = 14.0;
const SPAWN_MAX: f32 = 48.0;
const SPAWN_VIEW: f32 = 34.0;
const DESPAWN: f32 = 70.0;
/// GUESSED: sidewalk walk speed (m/s; SR2 ped walk clips ~1.1-1.4 m/s root speed).
const WALK: f32 = 1.3;
/// GUESSED: witnesses within PANIC_R of a grab / hit flee; gunfire within GUN_R; flee lasts FLEE_T s.
const PANIC_R: f32 = 15.0;
const GUN_R: f32 = 20.0;
const FLEE_T: f32 = 9.0;
/// number of distinct ped bodies loaded (GUESSED budget).
const BODIES: usize = 8;

struct Graph { pos: Vec<Vec3>, adj: Vec<Vec<(u32, f32)>> }

enum Msg {
    Rig(Box<sr_anim::Rig>, Box<sr_anim::sr2_pose::Sr2PedClips>, Box<sr_anim::sr2_pose::Sr2PedClips>),
    Graph(Box<Graph>),
    Body(Box<crate::sr2_peds::CpuBody>, String),
    // crowd101
    Talk101(Box<sr_anim::sr2_pose::Sr2PedClips>, Box<sr_anim::sr2_pose::Sr2PedClips>),
    Graph101(std::sync::Arc<Graph101>),
    Cats101(Vec<Cat101>),
    Body101(Box<crate::sr2_peds::CpuBody>, String),
    BodyFail101(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum St { Walk, Panic(f32) }

struct Ped {
    name: String,
    body: usize,
    female: bool,
    pals: Vec<Vec<Mat4>>,
    transform: Mat4,
    anim: sr_anim::sr2_pose::Sr2Player,
    prev: u32,
    next: u32,
    lat: f32,
    st: St,
    hp: f32,
    was_busy: bool,
    dead: bool,
    /// QA: seconds the ped stands still before walking on (STILWATER_GRAB89_QA placement)
    wait: f32,
}

#[derive(Default)]
pub(crate) struct Street89 {
    started: bool,
    rx: Option<std::sync::mpsc::Receiver<Msg>>,
    rig: Option<Box<sr_anim::Rig>>,
    clips: Option<(Box<sr_anim::sr2_pose::Sr2PedClips>, Box<sr_anim::sr2_pose::Sr2PedClips>)>,
    graph: Option<Box<Graph>>,
    bodies: Vec<(crate::sr2_peds::GpuBody, bool, String)>,
    pending: Vec<(crate::sr2_peds::CpuBody, String)>,
    peds: Vec<Ped>,
    seq: u32,
    rng: u64,
    spawn_t: f32,
    log_t: f32,
    active: bool,
    /// QA clock (s of active free roam) for STILWATER_GRAB89_QA
    qa_t: f32,
    /// grab90: spawn attempts that failed since the last 5 s log (no candidate, no ground, too close)
    fail90: [u32; 3],
    /// grab90: frame89 cost since the last 5 s log (sum ms, max ms, frames)
    cost90: (f32, f32, u32),
    /// crowd101: retail-like crowd state (STILWATER_CROWD101)
    c: Crowd101,
}

thread_local! {
    /// gunfire positions (engine) since the last frame (sr2_civ67::gunshot67 hook)
    static SHOTS89: std::cell::RefCell<Vec<Vec3>> = const { std::cell::RefCell::new(Vec::new()) };
}
/// sr2_civ67::gunshot67 hook: a gun fired at `at` (engine space).
pub(crate) fn gunshot89(at: Vec3) { if on() { SHOTS89.with(|s| { let mut s = s.borrow_mut(); if s.len() < 16 { s.push(at); } }); } }

fn load_graph() -> Option<Graph> {
    let d = sr_formats::sr2_tables::Sr2Install::find_default()?.read("sr2_city.city_pc")?;
    let u = |o: usize| -> Option<u32> { d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) };
    let f = |o: usize| u(o).map(f32::from_bits);
    const WB: usize = 0x2a0a44;
    let size = u(WB - 4)?;
    if size != 0xc6e44 { log::warn!("grab89: sr2_city.city_pc sidewalk section size {size:#x} (want 0xc6e44) - not the retail layout, no street peds"); return None; }
    let (n_n, o_n, n_e, o_e) = (u(WB)? as usize, u(WB + 4)? as usize, u(WB + 16)? as usize, u(WB + 20)? as usize);
    let mut pos = Vec::with_capacity(n_n);
    for i in 0..n_n { let o = WB + o_n + 32 * i; pos.push(Vec3::new(-f(o)?, f(o + 4)?, f(o + 8)?)); }
    let mut adj = vec![Vec::new(); n_n];
    let (mut side, mut cross, mut bad, mut len) = (0usize, 0usize, 0usize, 0f32);
    for i in 0..n_e {
        let o = WB + o_e + 16 * i;
        let (a, b, w, link) = ((u(o)? / 32) as usize, (u(o + 4)? / 32) as usize, f(o + 8)?, u(o + 12)?);
        if a >= n_n || b >= n_n || a == b || !(0.5..20.0).contains(&w) { bad += 1; continue; }
        if link != u32::MAX { cross += 1; continue; } // GUESSED: crosswalks skipped (traffic does not stop for peds)
        side += 1; len += pos[a].distance(pos[b]);
        adj[a].push((b as u32, w)); adj[b].push((a as u32, w));
    }
    log::info!("grab89: retail sidewalk graph {n_n} nodes, {side} sidewalk edges (avg {:.1} m), {cross} crosswalks skipped, {bad} bad", len / side.max(1) as f32);
    (side > 0).then_some(Graph { pos, adj })
}

fn loader(tx: std::sync::mpsc::Sender<Msg>) {
    let t0 = std::time::Instant::now();
    let Some(rig) = crate::sr2_peds::load_rig2() else { log::warn!("grab89: no SR2 rig"); return };
    if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) {
        let mut get = |n: &str| v.find(&format!("{n}.anim_pc")).and_then(|e| v.read(e).ok());
        let m = sr_anim::sr2_pose::Sr2PedClips::load(&rig, false, &mut get);
        let fm = sr_anim::sr2_pose::Sr2PedClips::load(&rig, true, &mut get);
        if tx.send(Msg::Rig(Box::new(rig.clone()), Box::new(m), Box::new(fm))).is_err() { return; }
    } else { log::warn!("grab89: anims.vpp_pc missing"); return; }
    match load_graph() { Some(g) => { if tx.send(Msg::Graph(Box::new(g))).is_err() { return; } } None => { log::warn!("grab89: no sidewalk graph"); return; } }
    use sr_formats::sr2_tables::{SR2_DEFAULT_CATEGORY, Sr2Install, Sr2Tables};
    let Some(inst) = Sr2Install::find_default() else { return };
    let Ok(t) = Sr2Tables::load(&inst) else { return };
    let mut peds = t.ambient_peds(SR2_DEFAULT_CATEGORY, false);
    peds.sort_by(|a, b| b.weight.partial_cmp(&a.weight).unwrap_or(std::cmp::Ordering::Equal));
    let mut chars: Vec<String> = Vec::new();
    let mut n = 0;
    for (i, p) in peds.iter().enumerate() {
        if n >= BODIES { break; }
        if crate::sr2_peds::sr2_gang_char53(&p.preset) || crate::sr2_peds::sr2_gang_char53(&p.character) || chars.contains(&p.character) { continue; }
        chars.push(p.character.clone());
        match crate::sr2_peds::load_one_body(&rig, &p.preset, 89 + i as u64 * 13) {
            Some(b) => { n += 1; if tx.send(Msg::Body(Box::new(b), p.preset.clone())).is_err() { return; } }
            None => log::warn!("grab89: ped body {} missing", p.preset),
        }
    }
    log::info!("grab89: {n} ped bodies ({}) + clips + graph in {:.1} s", chars.join(","), t0.elapsed().as_secs_f32());
}

impl Street89 {
    fn rand(&mut self) -> f32 {
        if self.rng == 0 { self.rng = 0x9e37_79b9_7f4a_7c15; }
        self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17;
        (self.rng >> 11) as f32 / (1u64 << 53) as f32
    }

    fn receive(&mut self, renderer: &mut sr_render::Renderer) {
        if !self.started {
            self.started = true;
            let (tx, rx) = std::sync::mpsc::channel();
            if std::thread::Builder::new().name("grab89 peds".into()).spawn(move || loader(tx)).is_ok() { self.rx = Some(rx); }
        }
        if let Some(rx) = &self.rx {
            while let Ok(m) = rx.try_recv() {
                match m {
                    Msg::Rig(r, a, b) => { self.rig = Some(r); self.clips = Some((a, b)); }
                    Msg::Graph(g) => self.graph = Some(g),
                    Msg::Body(b, p) => self.pending.push((*b, p)),
                    _ => {} // crowd101 messages (other loader)
                }
            }
        }
        // one upload per frame (sr2_drivers drivers47: several in one frame = hitch)
        if !self.pending.is_empty() {
            let (mut b, preset) = self.pending.remove(0);
            b.lods.truncate(1);
            let female = b.female.unwrap_or(false);
            if let Some(g) = crate::sr2_peds::upload_body(renderer, b) { self.bodies.push((g, female, preset)); }
        }
    }

    fn drop_all(&mut self, why: &str) {
        if self.peds.is_empty() { return; }
        for p in self.peds.drain(..) { crate::sr2_combat::remove(&p.name); }
        log::info!("grab89: street peds dropped ({why})");
    }

    /// next sidewalk target for a walking ped (no U-turn unless a dead end)
    fn advance(&mut self, k: usize) {
        let Some(g) = self.graph.as_deref() else { return };
        let (prev, cur) = (self.peds[k].prev, self.peds[k].next);
        let nb: Vec<u32> = g.adj[cur as usize].iter().map(|x| x.0).filter(|&n| n != prev).collect();
        let r = self.rand();
        let nx = if nb.is_empty() { prev } else { nb[(r * nb.len() as f32) as usize % nb.len()] };
        self.peds[k].prev = cur; self.peds[k].next = nx;
        let at = self.target(k);
        crate::sr2_combat::order(&self.peds[k].name, crate::sr2_combat::Order::MoveTo { at, speed: WALK });
    }

    /// point on the sidewalk: next node + the ped's lateral lane (perpendicular to prev -> next)
    fn target(&self, k: usize) -> Vec3 {
        let Some(g) = self.graph.as_deref() else { return Vec3::ZERO };
        let p = &self.peds[k];
        let (a, b) = (g.pos[p.prev as usize], g.pos[p.next as usize]);
        let d = Vec3::new(b.x - a.x, 0., b.z - a.z).normalize_or_zero();
        b + Vec3::new(-d.z, 0., d.x) * p.lat
    }

    fn try_spawn(&mut self, feet: Vec3, cam: Vec3, fwd: Vec3, phys: &sr_physics::PhysicsWorld) {
        if self.bodies.is_empty() { return; }
        let (r_a, r_b) = (self.rand(), self.rand()); // coord89: drawn before borrowing the graph (borrowck fix)
        let Some(g) = self.graph.as_deref() else { return };
        let ok_pt = |p: Vec3| -> bool {
            let d = Vec3::new(p.x - feet.x, 0., p.z - feet.z).length();
            if !(SPAWN_MIN..SPAWN_MAX).contains(&d) || (p.y - feet.y).abs() > 12.0 { return false; }
            let to = p - cam;
            let dl = to.length();
            !(dl < SPAWN_VIEW && to.dot(fwd) > 0.45 * dl)
        };
        if on90() {
            // grab90: points every ~4 m along every sidewalk edge (a < b once) inside the ring, out of the camera view
            let mut pts: Vec<(u32, u32, f32, f32)> = Vec::new();
            for (a, l) in g.adj.iter().enumerate() {
                let pa = g.pos[a];
                if (pa.x - feet.x).abs() > 160. || (pa.z - feet.z).abs() > 160. { continue; } // edges are < ~100 m
                for &(b, w) in l {
                    let pb = g.pos[b as usize];
                    let n = ((pa.distance(pb) / 4.0).ceil() as usize).clamp(1, 40);
                    for i in 0..n {
                        let t = (i as f32 + 0.5) / n as f32;
                        if ok_pt(pa.lerp(pb, t)) { pts.push((a as u32, b, w, t)); }
                    }
                }
            }
            if pts.is_empty() { self.fail90[0] += 1; return; }
            let (a, b, w, t) = pts[(r_a * pts.len() as f32) as usize % pts.len()];
            let (pa, pb) = (g.pos[a as usize], g.pos[b as usize]);
            let l = self.rand();
            let lat = (l * 2. - 1.) * (w * 0.5 - 0.45).max(0.);
            let d = Vec3::new(pb.x - pa.x, 0., pb.z - pa.z).normalize_or_zero();
            let p = pa.lerp(pb, t) + Vec3::new(-d.z, 0., d.x) * lat;
            let _ = r_b;
            self.spawn_at(feet, phys, a, b, lat, d, p);
            return;
        }
        // candidate nodes in the ring
        let cand: Vec<u32> = g.pos.iter().enumerate().filter(|(i, p)| {
            let d = Vec3::new(p.x - feet.x, 0., p.z - feet.z).length();
            if !(SPAWN_MIN..SPAWN_MAX).contains(&d) || (p.y - feet.y).abs() > 12.0 || g.adj[*i].is_empty() { return false; }
            let to = **p - cam;
            let dl = to.length();
            !(dl < SPAWN_VIEW && to.dot(fwd) > 0.45 * dl) // GUESSED: no pop-in right in front of the camera
        }).map(|(i, _)| i as u32).collect();
        if cand.is_empty() { return; }
        let a = cand[(r_a * cand.len() as f32) as usize % cand.len()];
        let (adj_a, pa) = (g.adj[a as usize].clone(), g.pos[a as usize]);
        let (b, w) = adj_a[(r_b * adj_a.len() as f32) as usize % adj_a.len()];
        let pb = g.pos[b as usize];
        let (s, l) = (self.rand(), self.rand());
        let lat = (l * 2. - 1.) * (w * 0.5 - 0.45).max(0.);
        let d = Vec3::new(pb.x - pa.x, 0., pb.z - pa.z).normalize_or_zero();
        let p = pa.lerp(pb, s * 0.8) + Vec3::new(-d.z, 0., d.x) * lat;
        self.spawn_at(feet, phys, a, b, lat, d, p);
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_at(&mut self, feet: Vec3, phys: &sr_physics::PhysicsWorld, a: u32, b: u32, lat: f32, d: Vec3, mut p: Vec3) {
        // ground (collision must be streamed in here)
        let Some(h) = phys.raycast_static(p + Vec3::Y * 1.5, Vec3::NEG_Y, 4.0) else { self.fail90[1] += 1; return };
        p.y = h.point.y;
        // nobody standing on top of another ped / the player
        if feet.distance(p) < SPAWN_MIN * 0.8 || self.peds.iter().any(|q| q.transform.w_axis.truncate().distance(p) < 1.5) { self.fail90[2] += 1; return; }
        let r = self.rand();
        let bi = (r * self.bodies.len() as f32) as usize % self.bodies.len();
        self.seq += 1;
        let name = format!("grab89_ped{}", self.seq);
        let yaw = d.x.atan2(d.z);
        let (female, preset) = (self.bodies[bi].1, self.bodies[bi].2.clone());
        crate::sr2_combat::add(&name, p, yaw, female, &preset);
        crate::sr2_combat::set_combat_enabled(&name, false); // GUESSED: civilians never fight back (flee)
        let pals = self.bodies[bi].0.lods[0].iter().map(|p| vec![Mat4::IDENTITY; p.slots.len()]).collect();
        let var = (sr_formats::sr2_charmesh::sr2_name_crc(&name) % 4) as u8;
        self.peds.push(Ped { name: name.clone(), body: bi, female, pals, transform: Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), p),
            anim: sr_anim::sr2_pose::Sr2Player::new(sr_anim::sr2_pose::Sr2PedState::Walk, var, r), prev: a, next: b, lat, st: St::Walk, hp: f32::MAX, was_busy: false, dead: false, wait: 0. });
        let k = self.peds.len() - 1;
        let at = self.target(k);
        crate::sr2_combat::order(&name, crate::sr2_combat::Order::MoveTo { at, speed: WALK });
        log::info!("grab89: spawn {name} ({preset}) at ({:.1} {:.1} {:.1}) {:.1} m from the player, sidewalk {a}->{b}", p.x, p.y, p.z, feet.distance(p));
    }

    fn panic(&mut self, k: usize, why: &str) {
        if self.peds[k].dead { return; }
        if !matches!(self.peds[k].st, St::Panic(_)) { log::info!("grab89: {} panics ({why})", self.peds[k].name); }
        self.peds[k].st = St::Panic(FLEE_T);
        if !crate::sr2_combat::state66(&self.peds[k].name).is_some_and(|s| s.1) { crate::sr2_combat::flee(&self.peds[k].name, crate::sr2_combat::PLAYER); }
    }

    /// sr2_map frame (free roam). `active` = walk mode, no mission / cutscene / creator.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn frame89(&mut self, renderer: &mut sr_render::Renderer, feet: Vec3, cam: Vec3, fwd: Vec3, active: bool, phys: &sr_physics::PhysicsWorld, dt: f32) -> Option<(Vec3, f32)> {
        // grab90 QA only: STILWATER_GRAB90_QA_POS="t x y z [yaw]" = at t s of active free roam the player is placed at engine (x y z)
        let mut warp = None;
        if let Ok(spec) = std::env::var("STILWATER_GRAB90_QA_POS") {
            let v: Vec<f32> = spec.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if v.len() >= 4 && self.qa_t < v[0] && self.qa_t + dt.clamp(0., 1. / 15.) >= v[0] {
                warp = Some((Vec3::new(v[1], v[2], v[3]), v.get(4).copied().unwrap_or(0.)));
                log::info!("grab90 QA: player warped to ({} {} {})", v[1], v[2], v[3]);
            }
        }
        if active && !on() { self.qa_t += dt.clamp(0., 1. / 15.); } // grab90: QA clock also with GRAB89=0 (A/B perf runs)
        if !on() { return warp; }
        let t90 = std::time::Instant::now();
        let w = if on101() { self.frame101(renderer, feet, cam, fwd, active, phys, dt) } else { self.frame89_inner(renderer, feet, cam, fwd, active, phys, dt) }.or(warp); // crowd101
        let ms = t90.elapsed().as_secs_f32() * 1000.;
        self.cost90 = (self.cost90.0 + ms, self.cost90.1.max(ms), self.cost90.2 + 1);
        w
    }

    #[allow(clippy::too_many_arguments)]
    fn frame89_inner(&mut self, renderer: &mut sr_render::Renderer, feet: Vec3, cam: Vec3, fwd: Vec3, active: bool, phys: &sr_physics::PhysicsWorld, dt: f32) -> Option<(Vec3, f32)> {
        let warp = None;
        self.receive(renderer);
        if !active { self.drop_all("mission / cutscene / creator"); self.active = false; SHOTS89.with(|s| s.borrow_mut().clear()); return None; }
        self.active = true;
        let dt = dt.clamp(0., 1. / 15.);
        // ped bookkeeping
        let mut k = 0;
        let mut witnesses: Vec<(Vec3, f32, String)> = SHOTS89.with(|s| s.borrow_mut().drain(..).map(|p| (p, GUN_R, "gunfire".to_string())).collect());
        while k < self.peds.len() {
            let name = self.peds[k].name.clone();
            let Some((pos, _)) = crate::sr2_combat::pos(&name) else { log::info!("grab89: {name} no longer a fighter (combat reset) - dropped"); self.peds.remove(k); continue };
            let (st66, dead) = (crate::sr2_combat::state66(&name), crate::sr2_combat::is_dead(&name));
            let busy = st66.as_ref().is_some_and(|s| s.1);
            let held = crate::sr2_combat::held89(&name);
            if pos.distance(feet) > DESPAWN && !held {
                crate::sr2_combat::remove(&name); self.peds.remove(k); log::info!("grab89: despawn {name} ({:.0} m)", pos.distance(feet)); continue;
            }
            let hp = crate::sr2_combat::health(&name).unwrap_or(0.);
            let hurt = hp < self.peds[k].hp - 0.5 && self.peds[k].hp < f32::MAX;
            self.peds[k].hp = hp;
            if dead && !self.peds[k].dead { self.peds[k].dead = true; log::info!("grab89: {name} died"); witnesses.push((pos, PANIC_R, format!("{name} died"))); }
            if !self.peds[k].dead {
                if held && !self.peds[k].was_busy { log::info!("grab89: {name} GRABBED by the player (crowd ped -> human shield)"); witnesses.push((pos, PANIC_R, format!("{name} grabbed"))); }
                if hurt { witnesses.push((pos, PANIC_R, format!("{name} hurt"))); self.panic(k, "hurt"); }
                if busy || held { self.peds[k].st = St::Panic(FLEE_T); }
                else if self.peds[k].was_busy { log::info!("grab89: {name} free again (released / thrown / got up) -> flees"); crate::sr2_combat::flee(&name, crate::sr2_combat::PLAYER); }
                match self.peds[k].st {
                    St::Panic(t) if !busy => {
                        let t = t - dt;
                        if t <= 0. {
                            // back to the sidewalk: nearest node becomes the next target
                            if let Some(g) = self.graph.as_deref() && let Some((ni, _)) = g.pos.iter().enumerate().filter(|(i, _)| !g.adj[*i].is_empty()).map(|(i, p)| (i, p.distance_squared(pos))).min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal)) {
                                self.peds[k].prev = g.adj[ni][0].0; self.peds[k].next = ni as u32;
                            }
                            self.peds[k].st = St::Walk;
                            let at = self.target(k);
                            crate::sr2_combat::order(&name, crate::sr2_combat::Order::MoveTo { at, speed: WALK });
                            log::info!("grab89: {name} calmed down, walks on");
                        } else { self.peds[k].st = St::Panic(t); }
                    }
                    St::Walk if self.peds[k].wait > 0. => { self.peds[k].wait -= dt; if self.peds[k].wait <= 0. { self.advance(k); } }
                    St::Walk if !busy && st66.as_ref().is_some_and(|s| s.0 == crate::sr2_combat::Order::Idle) => self.advance(k),
                    _ => {}
                }
            }
            self.peds[k].was_busy = busy || held;
            k += 1;
        }
        for (at, r, why) in witnesses {
            for j in 0..self.peds.len() {
                let Some((p, _)) = crate::sr2_combat::pos(&self.peds[j].name) else { continue };
                if p.distance(at) < r && !crate::sr2_combat::held89(&self.peds[j].name) { self.panic(j, &why); }
            }
        }
        // QA only: STILWATER_GRAB89_QA="t1,t2,.." = at t s of free roam, the nearest free street ped is placed 1.4 m in front
        // of the player facing him and stands 6 s (the grab itself is the real Ctrl key from QA_KEYS61)
        let qa0 = self.qa_t; self.qa_t += dt;
        if let Ok(spec) = std::env::var("STILWATER_GRAB89_QA") {
            for at in spec.split([',', ' ']).filter_map(|x| x.trim().parse::<f32>().ok()) {
                if !(qa0 < at && self.qa_t >= at) { continue; }
                let Some((pp, py)) = crate::sr2_combat::pos(crate::sr2_combat::PLAYER) else { continue };
                let pick = self.peds.iter().enumerate().filter(|(_, p)| !p.dead && !crate::sr2_combat::held89(&p.name) && !crate::sr2_combat::state66(&p.name).is_some_and(|s| s.1))
                    .filter_map(|(i, p)| crate::sr2_combat::pos(&p.name).map(|x| (i, x.0.distance(pp)))).min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
                let Some((i, d)) = pick else { log::info!("grab89 QA: {at} s no free street ped"); continue };
                let f = Vec3::new(py.sin(), 0., py.cos());
                let mut q = pp + f * 1.4;
                if let Some(h) = phys.raycast_static(q + Vec3::Y * 1.0, Vec3::NEG_Y, 3.0) { q.y = h.point.y; }
                let n = self.peds[i].name.clone();
                crate::sr2_combat::add(&n, q, py + std::f32::consts::PI, self.peds[i].female, "");
                crate::sr2_combat::go_idle(&n);
                self.peds[i].st = St::Walk; self.peds[i].wait = 6.0;
                log::info!("grab89 QA: {at} s {n} placed 1.4 m in front of the player (was {d:.1} m away)");
            }
        }
        // population
        self.spawn_t -= dt;
        if self.spawn_t <= 0. && self.peds.len() < max_peds() { self.spawn_t = 0.25; self.try_spawn(feet, cam, fwd, phys); }
        self.log_t -= dt;
        if self.log_t <= 0. {
            self.log_t = 5.0;
            let near = self.peds.iter().filter_map(|p| crate::sr2_combat::pos(&p.name).map(|x| (x.0.distance(feet), p))).fold((f32::MAX, String::new()), |a, (d, p)| if d < a.0 { (d, p.name.clone()) } else { a });
            log::info!("grab89: {} street peds (bodies {}, graph {}), nearest {} at {:.1} m, panicking {} | grab90 spawn fails: no sidewalk in ring {} no ground {} crowded {} | feet ({:.0} {:.1} {:.0}) | cost avg {:.3} max {:.2} ms", self.peds.len(), self.bodies.len(), self.graph.is_some(), near.1, near.0, self.peds.iter().filter(|p| matches!(p.st, St::Panic(_))).count(), self.fail90[0], self.fail90[1], self.fail90[2], feet.x, feet.y, feet.z, self.cost90.0 / self.cost90.2.max(1) as f32, self.cost90.1);
            self.cost90 = (0., 0., 0);
            self.fail90 = [0; 3];
        }
        // pose + skin
        let (Some(rig), Some((male, female))) = (self.rig.as_deref(), self.clips.as_ref()) else { return warp };
        let mirror = crate::sr2_peds::mirror51();
        for p in &mut self.peds {
            let set = if p.female && !female.clips.is_empty() { &**female } else { &**male };
            let local = match crate::sr2_combat::npc_frame(&p.name, rig, set, &mut p.anim, dt) {
                Some((l, t)) => { p.transform = t; l }
                None => p.anim.advance(set, rig, sr_anim::sr2_pose::Sr2PedState::Idle, 0., dt),
            };
            let g = sr_anim::sr2_pose::global_from_local(rig, &local);
            let skin = if mirror { sr_anim::sr2_pose::skin_matrices_mirror_x(rig, &g) } else { sr_anim::sr2_pose::skin_matrices(rig, &g) };
            let Some((b, _, _)) = self.bodies.get(p.body) else { continue };
            for (pal, part) in p.pals.iter_mut().zip(&b.lods[0]) {
                for (m, &bn) in pal.iter_mut().zip(&part.slots) { *m = skin.get(bn as usize).copied().unwrap_or(Mat4::IDENTITY); }
            }
        }
        warp
    }

    pub(crate) fn push<'a>(&'a self, out: &mut Vec<sr_render::EntityInstance<'a>>) {
        if !self.active { return; }
        if on101() { self.push101(out); return; } // crowd101
        for p in &self.peds {
            let Some((b, _, _)) = self.bodies.get(p.body) else { continue };
            for (part, pal) in b.lods[0].iter().zip(&p.pals) {
                out.push(sr_render::EntityInstance { model: &part.model, transform: p.transform, palette: Some(pal), paint: [1.0; 3] });
            }
        }
    }
}

// =============================================================================================================================
// crowd101 (session 101): retail-like SR2 sidewalk crowd. STILWATER_CROWD101 (default ON, =0 = the grab89/grab90 code above).
//
// RETAIL (VERIFIED, job notes docs/agent_notes/crowd101.md):
// - area: sr2_city.city_pc section @0x43e2c0 (u32 size 0x371b6, u32 count 54) = neighborhood outlines: u32 name len, name\0,
//   pad to 4 (absolute offset), u32 N, N float3 GAME-space points (engine = (-x, y, z)), N normals, u32 3(N-2) + triangle indices.
//   neighborhoods.xtbl Name -> Default_Spawn_Category (sr2_ro_downtown01 -> Downtown ...). 99.7 % of sidewalk nodes lie in one.
// - per category: spawn_info_categories <Group> DayChance/NightChance/DayCap/NightCap + PedDay/PedNight (Sr2Tables::ambient_peds
//   gives the civilian walking presets + weights; filler cap 50 = 'City - Civilian - Generic Middle/Lower').
// - distant_ped_spawn_parameters.xtbl Length_Per_spawn 30 ('length of sidewalk per a single spawn. Controls density').
// - talk clips PML1_BS_SD_Talk_* / PFL1_BS_SD_Talk_* (anims.vpp_pc) for standing groups.
// GUESSED (marked below): near-ped density uses the distant-ped 30 m per ped, population radius, fighter budget/radius,
// day = 06-20 h, crosswalk / group chances, stand times, LOD distances, pose update rates.
// Tiers: every ped walks the retail sidewalk graph; within NEAR_R101 (budget FIGHT_MAX101) it is an sr2_combat fighter (grab /
// human shield / punch / guns / flee as grab89), further out a cheap kinematic walker (no combat, pose updated 1/2..1/8 frames,
// lower mesh LOD).
// =============================================================================================================================

pub(crate) fn on101() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_CROWD101").map_or(true, |v| v.trim() != "0"))
}

/// Crowd Density (dens101 API sr2_density101::crowd_scale, 1.0 = retail).
fn crowd_scale101() -> f32 { crate::sr2_density101::crowd_scale() }
/// Pedestrian Draw Distance in m (dens101 API, INFINITY = Max).
fn ped_draw101() -> f32 { crate::sr2_density101::ped_draw_m() }

/// GUESSED: population radius around the player (m; clipped to the Pedestrian Draw Distance + 10).
const POP_R101: f32 = 90.0;
/// retail distant_ped_spawn_parameters Length_Per_spawn (m of sidewalk per ped); used for the near crowd too (GUESSED).
const LEN_PER_PED101: f32 = 30.0;
/// hard cap of peds alive (perf guard, GUESSED).
const MAX_PEDS101: usize = 110;
/// GUESSED: within this a ped becomes an sr2_combat fighter (grab / HS / hits); demoted again past +10 m.
const NEAR_R101: f32 = 38.0;
/// GUESSED: most crowd fighters at once.
const FIGHT_MAX101: usize = 24;
/// GUESSED: most distinct bodies (outfits) loaded.
const BODY_MAX101: usize = 40;
/// GUESSED: at a corner with a crosswalk, chance to take it.
const CROSS_P101: f32 = 0.4;
/// GUESSED: chance a spawn is a small standing group (2-3 talking peds).
const GROUP_P101: f32 = 0.14;
/// in view = inside a cone of acos(0.42) = 65 deg around the camera forward (16:9 60 deg vfov = 46 deg half hfov; margin GUESSED).
const VIEW_COS101: f32 = 0.42;
/// GUESSED: panic run speed of a kinematic ped.
const RUN101: f32 = 3.6;
/// GUESSED: mesh LOD 1 / 2 from these camera distances.
const LOD_M101: [f32; 2] = [16.0, 38.0];
/// GUESSED: closest spawn out of view.
const MIN_OUT101: f32 = 10.0;

pub(crate) struct Hood101 { pub name: String, pub cat: String, cat_i: usize, poly: Vec<(f32, f32)>, bb: [f32; 4] }
static HOODS101: std::sync::OnceLock<Vec<Hood101>> = std::sync::OnceLock::new();

fn inside101(poly: &[(f32, f32)], x: f32, z: f32) -> bool {
    let mut c = false;
    let n = poly.len();
    for i in 0..n {
        let (x1, z1) = poly[i];
        let (x2, z2) = poly[(i + n - 1) % n];
        if (z1 > z) != (z2 > z) && x < (x2 - x1) * (z - z1) / (z2 - z1) + x1 { c = !c; }
    }
    c
}
fn hood_at101(h: &[Hood101], p: Vec3) -> Option<&Hood101> {
    h.iter().find(|h| p.x >= h.bb[0] && p.x <= h.bb[1] && p.z >= h.bb[2] && p.z <= h.bb[3] && inside101(&h.poly, p.x, p.z))
}
/// crowd101: retail neighborhood + its Default_Spawn_Category at an ENGINE position (None = outside every outline / not loaded).
pub(crate) fn hood_category101(p: Vec3) -> Option<(&'static str, &'static str)> {
    let h = hood_at101(HOODS101.get()?, p)?;
    Some((h.name.as_str(), h.cat.as_str()))
}

/// retail neighborhood outlines of sr2_city.city_pc (engine x,z).
fn parse_hoods101(d: &[u8]) -> Vec<(String, Vec<(f32, f32)>)> {
    const HB: usize = 0x43e2c0;
    let u = |o: usize| -> Option<u32> { d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) };
    let mut out = Vec::new();
    let Some(size) = u(HB) else { return out };
    if size != 0x371b6 { log::warn!("crowd101: sr2_city.city_pc neighborhood section size {size:#x} (want 0x371b6) - not the retail layout, no areas"); return out; }
    let end = (HB + 4 + size as usize).min(d.len());
    let f = |o: usize| f32::from_bits(u(o).unwrap_or(0));
    let mut a = HB + 8;
    while a + 4 < end {
        if &d[a..a + 4] != b"sr2_" { a += 1; continue; }
        let l = u(a - 4).unwrap_or(0) as usize;
        if !(6..=48).contains(&l) || a + l > end || d[a + l - 1] != 0 || !d[a..a + l - 1].iter().all(|c| (33..127).contains(c)) { a += 1; continue; }
        let q = (a + l + 3) / 4 * 4;
        let n = u(q).unwrap_or(0) as usize;
        if !(3..=5000).contains(&n) || q + 4 + 12 * n > end { a += 1; continue; }
        let poly: Vec<(f32, f32)> = (0..n).map(|i| (-f(q + 4 + 12 * i), f(q + 4 + 12 * i + 8))).collect();
        out.push((String::from_utf8_lossy(&d[a..a + l - 1]).into_owned(), poly));
        a = q + 4 + 12 * n;
    }
    out
}

/// sidewalk graph incl. crosswalks (bool) + the spawn category index of every node.
struct Graph101 { pos: Vec<Vec3>, adj: Vec<Vec<(u32, f32, bool)>>, cat: Vec<u8> }

fn load_graph101(d: &[u8], hoods: &[Hood101]) -> Option<Graph101> {
    let u = |o: usize| -> Option<u32> { d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) };
    let f = |o: usize| u(o).map(f32::from_bits);
    const WB: usize = 0x2a0a44;
    if u(WB - 4)? != 0xc6e44 { log::warn!("crowd101: sidewalk section is not the retail layout"); return None; }
    let (n_n, o_n, n_e, o_e) = (u(WB)? as usize, u(WB + 4)? as usize, u(WB + 16)? as usize, u(WB + 20)? as usize);
    let mut pos = Vec::with_capacity(n_n);
    for i in 0..n_n { let o = WB + o_n + 32 * i; pos.push(Vec3::new(-f(o)?, f(o + 4)?, f(o + 8)?)); }
    let mut adj = vec![Vec::new(); n_n];
    let (mut side, mut cross) = (0usize, 0usize);
    for i in 0..n_e {
        let o = WB + o_e + 16 * i;
        let (a, b, w, link) = ((u(o)? / 32) as usize, (u(o + 4)? / 32) as usize, f(o + 8)?, u(o + 12)?);
        if a >= n_n || b >= n_n || a == b || !(0.5..20.0).contains(&w) { continue; }
        let cr = link != u32::MAX;
        if cr { cross += 1 } else { side += 1 }
        adj[a].push((b as u32, w, cr)); adj[b].push((a as u32, w, cr));
    }
    let cat: Vec<u8> = pos.iter().map(|p| hood_at101(hoods, *p).map_or(0, |h| h.cat_i.min(254) as u8)).collect();
    let none = pos.iter().filter(|p| hood_at101(hoods, **p).is_none()).count();
    log::info!("crowd101: sidewalk graph {n_n} nodes, {side} sidewalk + {cross} crosswalk edges, {none} nodes outside every neighborhood");
    Some(Graph101 { pos, adj, cat })
}

/// one spawn category: walking presets (weight) day / night + retail cap (filler cap x PedDay / PedNight).
struct Cat101 { name: String, day: Vec<(String, f32)>, night: Vec<(String, f32)>, cap_day: f32, cap_night: f32 }

fn loader101(tx: std::sync::mpsc::Sender<Msg>, req: std::sync::mpsc::Receiver<(String, u64)>) {
    use sr_anim::sr2_pose::{Sr2Clip, Sr2PedClips, Sr2PedState};
    use sr_formats::sr2_tables::{SR2_DEFAULT_CATEGORY, Sr2Install, Sr2Tables};
    let t0 = std::time::Instant::now();
    let Some(rig) = crate::sr2_peds::load_rig2() else { log::warn!("crowd101: no SR2 rig"); return };
    let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { return };
    let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) else { log::warn!("crowd101: anims.vpp_pc missing"); return };
    let mut get = |n: &str| v.find(&format!("{n}.anim_pc")).and_then(|e| v.read(e).ok());
    let m = Sr2PedClips::load(&rig, false, &mut get);
    let fm = Sr2PedClips::load(&rig, true, &mut get);
    let mut talk = |base: &Sr2PedClips, names: &[&str]| -> Sr2PedClips {
        let mut s = base.clone();
        let c: Vec<Sr2Clip> = names.iter().filter_map(|n| get(n).and_then(|d| Sr2Clip::parse(n, &d, &rig).ok())).filter(|c| c.anim.ticks > 0).collect();
        log::info!("crowd101: {} of {} talk clips ({}..)", c.len(), names.len(), names[0]);
        if !c.is_empty() { s.clips.insert(Sr2PedState::Idle, c); }
        s
    };
    let tm = talk(&m, &["pml1_bs_sd_talk_lng", "pml1_bs_sd_talk_shrt", "pml1_bs_sd_talk_yes", "pml1_bs_sd_talk_no", "pml1_bs_sd_talk_dno", "pml1_bs_sd_talk_drs", "pml1_bs_sd_talk_wrs", "gml1_bs_sd_talk"]);
    let tf = talk(&fm, &["pfl1_bs_sd_talk_lng", "pfl1_bs_sd_talk_shrt", "pfl1_bs_sd_talk_yes", "pfl1_bs_sd_talk_no", "pfl1_bs_sd_talk_dno", "pfl1_bs_sd_talk_drs", "pfl1_bs_sd_talk_wrs"]);
    if tx.send(Msg::Rig(Box::new(rig.clone()), Box::new(m), Box::new(fm))).is_err() { return; }
    if tx.send(Msg::Talk101(Box::new(tm), Box::new(tf))).is_err() { return; }
    let Some(inst) = Sr2Install::find_default() else { return };
    let Ok(t) = Sr2Tables::load(&inst) else { log::warn!("crowd101: SR2 tables"); return };
    let Some(city) = inst.read("sr2_city.city_pc") else { log::warn!("crowd101: sr2_city.city_pc missing"); return };
    // neighborhood -> Default_Spawn_Category (retail neighborhoods.xtbl)
    let mut hcat: std::collections::HashMap<String, String> = Default::default();
    if let Ok(x) = inst.xtbl("neighborhoods") {
        for r in x.records() { if let (Some(n), Some(c)) = (r.get("Name"), r.get("Default_Spawn_Category")) { hcat.insert(n.trim().to_ascii_lowercase(), c.trim().to_string()); } }
    }
    // categories: [0] = Default Spawn, then each hood's
    let mut names: Vec<String> = vec![SR2_DEFAULT_CATEGORY.to_string()];
    let mut hoods: Vec<Hood101> = Vec::new();
    for (n, poly) in parse_hoods101(&city) {
        if n.contains("_cv_ocean") { continue; }
        let c = hcat.get(&n.to_ascii_lowercase()).cloned().filter(|c| t.category(c).is_some()).unwrap_or_else(|| SR2_DEFAULT_CATEGORY.to_string());
        let ci = match names.iter().position(|x| x.eq_ignore_ascii_case(&c)) { Some(i) => i, None => { names.push(c.clone()); names.len() - 1 } };
        let bb = poly.iter().fold([f32::MAX, f32::MIN, f32::MAX, f32::MIN], |b, p| [b[0].min(p.0), b[1].max(p.0), b[2].min(p.1), b[3].max(p.1)]);
        hoods.push(Hood101 { name: n, cat: c, cat_i: ci, poly, bb });
    }
    let civ = |list: Vec<sr_formats::sr2_tables::AmbientPed>| -> Vec<(String, f32)> {
        list.into_iter().filter(|p| !crate::sr2_peds::sr2_gang_char53(&p.preset) && !crate::sr2_peds::sr2_gang_char53(&p.character)).map(|p| (p.preset, p.weight)).collect()
    };
    let mut cats: Vec<Cat101> = Vec::new();
    for n in &names {
        let Some(c) = t.category(n) else { continue };
        let (filler, _) = t.split_groups(c);
        let mut day = civ(t.ambient_peds(n, false));
        let mut night = civ(t.ambient_peds(n, true));
        if day.is_empty() && let Some(d) = cats.first() { day = d.day.clone(); }
        if night.is_empty() { night = day.clone(); }
        let cap_day = filler.iter().map(|g| g.day_cap).max().unwrap_or(50) as f32 * c.ped_day;
        let cap_night = filler.iter().map(|g| g.night_cap).max().unwrap_or(50) as f32 * c.ped_night;
        log::info!("crowd101: category '{n}': cap day {cap_day:.0} night {cap_night:.0} (PedDay {} PedNight {}), {} day presets ({}), {} night", c.ped_day, c.ped_night, day.len(), day.iter().take(4).map(|x| x.0.as_str()).collect::<Vec<_>>().join(","), night.len());
        cats.push(Cat101 { name: n.clone(), day, night, cap_day, cap_night });
    }
    if cats.len() != names.len() { log::warn!("crowd101: {} of {} categories missing in the tables -> Default Spawn", names.len() - cats.len(), names.len()); }
    // a hood whose category got no Cat101 -> 0
    let nc = cats.len();
    for h in &mut hoods { if h.cat_i >= nc { h.cat_i = 0; } }
    let g = load_graph101(&city, &hoods);
    log::info!("crowd101: {} neighborhoods, {} categories, graph {} in {:.1} s", hoods.len(), cats.len(), g.is_some(), t0.elapsed().as_secs_f32());
    let _ = HOODS101.set(hoods);
    if tx.send(Msg::Cats101(cats)).is_err() { return; }
    match g { Some(g) => { if tx.send(Msg::Graph101(std::sync::Arc::new(g))).is_err() { return; } } None => return }
    let pools = sr_formats::sr2_charmesh::Sr2ColorPools::load(&inst);
    for (preset, seed) in req.iter() {
        let t1 = std::time::Instant::now();
        match crate::sr2_peds::load_body_with101(&inst, &t, &pools, &preset, seed) {
            Some(b) => { log::info!("crowd101: body {preset} (seed {seed}) {} lods in {:.0} ms", b.lods.len(), t1.elapsed().as_secs_f32() * 1000.);
                // traf103 diag (pink far peds): per LOD draws (shader, diffuse, tint) for the first bodies
                static NDIAG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                if NDIAG.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 8 {
                    for (li, l) in b.lods.iter().enumerate() {
                        let d: Vec<String> = l.iter().flat_map(|p| p.draws.iter()).map(|d| match d.sr2.as_ref() { Some(x) => format!("{}:{}:{:.2?}{}", x.shader_name, x.diffuse.as_deref().unwrap_or("-"), d.tint, if x.skip { ":SKIP" } else { "" }), None => format!("none:{:?}:{:.2?}", d.texture, d.tint) }).collect();
                        log::info!("traf103 lodmat {preset} lod {li}: {} parts {} tris: {}", l.len(), l.iter().map(|p| p.indices.len() / 3).sum::<usize>(), d.join(" | "));
                    }
                } if tx.send(Msg::Body101(Box::new(b), preset)).is_err() { return; } }
            None => { log::warn!("crowd101: body {preset} failed"); if tx.send(Msg::BodyFail101(preset)).is_err() { return; } }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum St101 { Walk, Stand(f32), Panic(f32) }

struct P101 {
    name: String,
    body: usize,
    female: bool,
    lod: usize,
    pals: Vec<Vec<Mat4>>,
    skin: Vec<Mat4>,
    transform: Mat4,
    anim: sr_anim::sr2_pose::Sr2Player,
    /// edge a -> b, s m along it (len), lateral lane lat (target lat_t), sidewalk width w
    a: u32, b: u32, s: f32, len: f32, lat: f32, lat_t: f32, w: f32,
    /// ground - node height at a / b (raycast; 0 = node height)
    yoff: (f32, f32),
    /// extra offset (standing-group slot / demote blend), decays while walking
    off: Vec3,
    pos: Vec3,
    yaw: f32,
    fighter: bool,
    st: St101,
    hp: f32,
    was_busy: bool,
    dead: bool,
    /// pose dt accumulated since the last pose update
    acc: f32,
    slot: u32,
    on_cross: bool,
    /// traf103: retail preset this ped was meant to get (a stand-in body is swapped for it out of view once loaded)
    want103: String,
}

struct Samp101 { a: u32, b: u32, t: f32, p: Vec3, w: f32, cat: u8 }

#[derive(Default)]
pub(crate) struct Crowd101 {
    started: bool,
    rx: Option<std::sync::mpsc::Receiver<Msg>>,
    req: Option<std::sync::mpsc::Sender<(String, u64)>>,
    talk: Option<(Box<sr_anim::sr2_pose::Sr2PedClips>, Box<sr_anim::sr2_pose::Sr2PedClips>)>,
    g: Option<std::sync::Arc<Graph101>>,
    cats: Vec<Cat101>,
    asked: std::collections::HashMap<String, u32>,
    asked_n: usize,
    /// traf103: preset of the last pick_body101, re-body timer, swaps in the log window
    want103: String,
    rebody_t: f32,
    rebodied: u32,
    failed: Vec<String>,
    peds: Vec<P101>,
    samples: Vec<Samp101>,
    samp_at: Vec3,
    samp_t: f32,
    side_len: f32,
    target: usize,
    cat_here: usize,
    hood_here: String,
    hood_t: f32,
    night: bool,
    seq: u32,
    rng: u64,
    frame: u64,
    fill_t: f32,
    last_feet: Vec3,
    spawn_t: f32,
    log_t: f32,
    cam: Vec3,
    fwd: Vec3,
    /// spawn diag since the last log: no sample / too close / in view / crowded / no body / ground miss
    fail: [u32; 6],
    /// |ground - sidewalk node height| sum, count (spawn raycasts)
    yerr: (f32, u32),
    groups: u32,
    promoted: u32,
    demoted: u32,
    qa_t: f32,
}

fn rnd101(rng: &mut u64) -> f32 {
    if *rng == 0 { *rng = 0x2545_f491_4f6c_dd1d; }
    *rng ^= *rng << 13; *rng ^= *rng >> 7; *rng ^= *rng << 17;
    (*rng >> 11) as f32 / (1u64 << 53) as f32
}
fn flat101(a: Vec3, b: Vec3) -> f32 { Vec3::new(a.x - b.x, 0., a.z - b.z).length() }
fn vis101(cam: Vec3, fwd: Vec3, p: Vec3) -> bool {
    let to = p + Vec3::Y * 0.9 - cam;
    let l = to.length();
    l > 1e-3 && to.dot(fwd) > VIEW_COS101 * l
}
fn ground101(phys: &sr_physics::PhysicsWorld, p: Vec3) -> Option<f32> { phys.raycast_static(p + Vec3::Y * 1.5, Vec3::NEG_Y, 4.0).map(|h| h.point.y - p.y) }
/// next node after arriving at `at` from `from` (no U-turn unless a dead end; crosswalk with CROSS_P101 where one starts here)
fn next101(g: &Graph101, rng: &mut u64, from: u32, at: u32) -> (u32, f32, bool) {
    let l = &g.adj[at as usize];
    let side: Vec<&(u32, f32, bool)> = l.iter().filter(|x| x.0 != from && !x.2).collect();
    let cross: Vec<&(u32, f32, bool)> = l.iter().filter(|x| x.0 != from && x.2).collect();
    let pool = if !cross.is_empty() && (side.is_empty() || rnd101(rng) < CROSS_P101) { cross } else { side };
    if pool.is_empty() { return l.iter().find(|x| x.0 == from).copied().unwrap_or((from, 3.0, false)); }
    *pool[(rnd101(rng) * pool.len() as f32) as usize % pool.len()]
}
fn dir101(g: &Graph101, p: &P101) -> Vec3 {
    let (a, b) = (g.pos[p.a as usize], g.pos[p.b as usize]);
    Vec3::new(b.x - a.x, 0., b.z - a.z).normalize_or_zero()
}
/// kinematic position on the sidewalk
fn place101(g: &Graph101, p: &P101) -> Vec3 {
    let (a, b) = (g.pos[p.a as usize], g.pos[p.b as usize]);
    let t = (p.s / p.len).clamp(0., 1.);
    let d = dir101(g, p);
    a.lerp(b, t) + Vec3::new(-d.z, 0., d.x) * p.lat + Vec3::Y * (p.yoff.0 + (p.yoff.1 - p.yoff.0) * t) + p.off
}
/// fighter MoveTo target: node b on the ped's lane
fn target101(g: &Graph101, p: &P101) -> Vec3 {
    let d = dir101(g, p);
    g.pos[p.b as usize] + Vec3::new(-d.z, 0., d.x) * p.lat + Vec3::Y * p.yoff.1
}
fn lat_max101(w: f32) -> f32 { (w * 0.5 - 0.45).max(0.) }
/// arrive at b: take the next edge
fn step101(g: &Graph101, rng: &mut u64, phys: &sr_physics::PhysicsWorld, p: &mut P101) {
    let (nb, w, cr) = next101(g, rng, p.a, p.b);
    let d0 = dir101(g, p);
    p.s = (p.s - p.len).max(0.);
    p.a = p.b; p.b = nb;
    p.len = g.pos[p.a as usize].distance(g.pos[p.b as usize]).max(0.1);
    // same physical side of the walk when the edge turns back on itself
    let d1 = dir101(g, p);
    if d0.dot(d1) < -0.2 { p.lat = -p.lat; p.lat_t = -p.lat_t; }
    p.w = w; p.on_cross = cr;
    let m = lat_max101(w);
    p.lat_t = p.lat_t.clamp(-m, m);
    if on103() && !cr { let (lo, hi) = kerb103(phys, g.pos[p.a as usize], g.pos[p.b as usize], m); p.lat_t = p.lat_t.clamp(lo, hi); } // traf103: keep off the road
    p.yoff = (p.yoff.1, ground101(phys, g.pos[nb as usize]).unwrap_or(p.yoff.1).clamp(-1.5, 1.5));
}

impl Street89 {
    fn receive101(&mut self, renderer: &mut sr_render::Renderer) {
        if !self.c.started {
            self.c.started = true;
            let (tx, rx) = std::sync::mpsc::channel();
            let (qtx, qrx) = std::sync::mpsc::channel();
            if std::thread::Builder::new().name("crowd101 peds".into()).spawn(move || loader101(tx, qrx)).is_ok() { self.c.rx = Some(rx); self.c.req = Some(qtx); }
        }
        if let Some(rx) = &self.c.rx {
            while let Ok(m) = rx.try_recv() {
                match m {
                    Msg::Rig(r, a, b) => { self.rig = Some(r); self.clips = Some((a, b)); }
                    Msg::Talk101(a, b) => self.c.talk = Some((a, b)),
                    Msg::Graph101(g) => self.c.g = Some(g),
                    Msg::Cats101(c) => self.c.cats = c,
                    Msg::Body101(b, p) => self.pending.push((*b, p)),
                    Msg::BodyFail101(p) => self.c.failed.push(p),
                    _ => {}
                }
            }
        }
        // one upload per frame (several in one frame = hitch, drivers47)
        if !self.pending.is_empty() {
            let (b, preset) = self.pending.remove(0);
            let female = b.female.unwrap_or(false);
            if let Some(g) = crate::sr2_peds::upload_body(renderer, b) { self.bodies.push((g, female, preset)); }
        }
    }

    fn drop101(&mut self, why: &str) {
        if self.c.peds.is_empty() { return; }
        let n = self.c.peds.len();
        for p in self.c.peds.drain(..) { if p.fighter { crate::sr2_combat::remove(&p.name); } }
        log::info!("crowd101: {n} street peds dropped ({why})");
    }

    fn ask101(&mut self, preset: &str) {
        if self.c.asked_n >= BODY_MAX101 || self.c.failed.iter().any(|f| f == preset) { return; }
        let Some(tx) = &self.c.req else { return };
        let n = self.c.asked.entry(preset.to_string()).or_insert(0);
        let seed = 101 + sr_formats::sr2_charmesh::sr2_name_crc(preset) as u64 * 31 + *n as u64 * 7919;
        if tx.send((preset.to_string(), seed)).is_ok() { *n += 1; self.c.asked_n += 1; }
    }

    /// body for a ped of category `cat`: retail weighted preset; loads more outfits on demand (<= 2 per preset, BODY_MAX101 total)
    fn pick_body101(&mut self, cat: usize) -> Option<usize> {
        let ci = cat.min(self.c.cats.len().saturating_sub(1));
        let list = { let c = self.c.cats.get(ci)?; if self.c.night && !c.night.is_empty() { c.night.clone() } else { c.day.clone() } };
        if list.is_empty() { return (!self.bodies.is_empty()).then(|| (rnd101(&mut self.c.rng) * self.bodies.len() as f32) as usize % self.bodies.len()); }
        let sum: f32 = list.iter().map(|x| x.1.max(0.)).sum();
        let mut r = rnd101(&mut self.c.rng) * sum;
        let mut preset = list[0].0.clone();
        for (p, w) in &list { if r < *w { preset = p.clone(); break; } r -= w; }
        self.c.want103 = preset.clone(); // traf103
        let have: Vec<usize> = self.bodies.iter().enumerate().filter(|(_, b)| b.2.eq_ignore_ascii_case(&preset)).map(|(i, _)| i).collect();
        let asked = self.c.asked.get(&preset).copied().unwrap_or(0) as usize;
        if asked < 2 && have.len() >= asked { self.ask101(&preset); }
        if !have.is_empty() { return Some(have[(rnd101(&mut self.c.rng) * have.len() as f32) as usize % have.len()]); }
        let alt: Vec<usize> = self.bodies.iter().enumerate().filter(|(_, b)| list.iter().any(|x| x.0.eq_ignore_ascii_case(&b.2))).map(|(i, _)| i).collect();
        // traf103: stand-in = the least used loaded body (12700: the first loaded body - npc_rich_female, pink coat - filled the whole plaza)
        if on103() && !alt.is_empty() { let used = |i: usize| self.c.peds.iter().filter(|q| q.body == i).count(); return alt.iter().copied().min_by_key(|&i| (used(i), (rnd101(&mut 0x9e37u64.wrapping_add(i as u64)) * 1000.) as u32)); }
        if !alt.is_empty() { return Some(alt[(rnd101(&mut self.c.rng) * alt.len() as f32) as usize % alt.len()]); }
        (!self.bodies.is_empty()).then(|| (rnd101(&mut self.c.rng) * self.bodies.len() as f32) as usize % self.bodies.len())
    }

    fn rebuild101(&mut self, g: &Graph101, feet: Vec3, r: f32) {
        let c = &mut self.c;
        c.samples.clear();
        let mut len = 0.;
        for (a, l) in g.adj.iter().enumerate() {
            let pa = g.pos[a];
            if (pa.x - feet.x).abs() > r + 100. || (pa.z - feet.z).abs() > r + 100. { continue; }
            for &(b, w, cross) in l {
                if cross || (b as usize) < a { continue; }
                let pb = g.pos[b as usize];
                let el = pa.distance(pb);
                let n = ((el / 4.0).ceil() as usize).clamp(1, 40);
                let seg = el / n as f32;
                for i in 0..n {
                    let t = (i as f32 + 0.5) / n as f32;
                    let p = pa.lerp(pb, t);
                    let d = flat101(p, feet);
                    if d > r + 5. || (p.y - feet.y).abs() > 15. { continue; }
                    if d < r { len += seg; }
                    c.samples.push(Samp101 { a: a as u32, b, t, p, w, cat: g.cat[a] });
                }
            }
        }
        c.side_len = len; c.samp_at = feet; c.samp_t = 2.0;
    }

    #[allow(clippy::too_many_arguments)]
    fn new_ped101(&mut self, g: &Graph101, a: u32, b: u32, s: f32, lat: f32, w: f32, yo: f32, body: usize, st: St101, off: Vec3, yaw: Option<f32>) {
        let c = &mut self.c;
        c.seq += 1;
        let len = g.pos[a as usize].distance(g.pos[b as usize]).max(0.1);
        let female = self.bodies[body].1;
        let pals = Vec::new();
        let r = rnd101(&mut c.rng);
        let var = (r * 7.) as u8;
        let state = if matches!(st, St101::Stand(_)) { sr_anim::sr2_pose::Sr2PedState::Idle } else { sr_anim::sr2_pose::Sr2PedState::Walk };
        let mut p = P101 { name: format!("grab89_ped{}", c.seq), body, female, lod: usize::MAX, pals, skin: Vec::new(), transform: Mat4::IDENTITY,
            anim: sr_anim::sr2_pose::Sr2Player::new(state, var, rnd101(&mut c.rng)), a, b, s, len, lat, lat_t: lat, w, yoff: (yo, yo), off, pos: Vec3::ZERO, yaw: 0.,
            fighter: false, st, hp: f32::MAX, was_busy: false, dead: false, acc: 0., slot: c.seq, on_cross: false, want103: std::mem::take(&mut c.want103) };
        p.pos = place101(g, &p);
        let d = dir101(g, &p);
        p.yaw = yaw.unwrap_or(d.x.atan2(d.z));
        p.transform = Mat4::from_rotation_translation(Quat::from_rotation_y(p.yaw), p.pos);
        c.peds.push(p);
    }

    /// one spawn attempt (single walker or a standing group) on a random retail sidewalk sample
    fn spawn101(&mut self, g: &Graph101, feet: Vec3, r: f32, fill: bool, phys: &sr_physics::PhysicsWorld) -> bool {
        if self.c.samples.is_empty() || self.bodies.is_empty() { self.c.fail[0] += 1; return false; }
        let i = (rnd101(&mut self.c.rng) * self.c.samples.len() as f32) as usize % self.c.samples.len();
        let (a, b, t, p0, w, cat) = { let s = &self.c.samples[i]; (s.a, s.b, s.t, s.p, s.w, s.cat as usize) };
        let d = flat101(p0, feet);
        if d > r || d < if fill { 4. } else { MIN_OUT101 } { self.c.fail[1] += 1; return false; }
        if !fill && d < 0.85 * r && vis101(self.c.cam, self.c.fwd, p0) { self.c.fail[2] += 1; return false; }
        if self.c.peds.iter().any(|q| flat101(q.pos, p0) < 2.0) { self.c.fail[3] += 1; return false; }
        let (a, b, t) = if rnd101(&mut self.c.rng) < 0.5 { (a, b, t) } else { (b, a, 1. - t) };
        let m = lat_max101(w);
        let lat = (rnd101(&mut self.c.rng) * 2. - 1.) * m;
        let lat = if on103() { let (lo, hi) = kerb103(phys, g.pos[a as usize], g.pos[b as usize], m); lat.clamp(lo, hi) } else { lat }; // traf103: not on the road below the kerb
        let yo = match ground101(phys, p0) { Some(y) => { self.c.yerr.0 += y.abs(); self.c.yerr.1 += 1; y.clamp(-1.5, 1.5) } None => { self.c.fail[5] += 1; 0. } };
        let len = g.pos[a as usize].distance(g.pos[b as usize]).max(0.1);
        if rnd101(&mut self.c.rng) < GROUP_P101 {
            // small standing group (2-3) talking on the sidewalk, facing each other (GUESSED layout / times)
            let n = if rnd101(&mut self.c.rng) < 0.7 { 2 } else { 3 };
            let t_stand = 18. + rnd101(&mut self.c.rng) * 40.;
            let lat = lat.signum() * (m * 0.6);
            let lat = if on103() { let (lo, hi) = kerb103(phys, g.pos[a as usize], g.pos[b as usize], m); lat.clamp(lo, hi) } else { lat }; // traf103
            let a0 = rnd101(&mut self.c.rng) * std::f32::consts::TAU;
            let mut made = 0;
            for k in 0..n {
                let Some(body) = self.pick_body101(cat) else { self.c.fail[4] += 1; break };
                let ang = a0 + k as f32 * std::f32::consts::TAU / n as f32;
                let off = Vec3::new(ang.sin(), 0., ang.cos()) * 0.62;
                // facing the group centre
                let yaw = (-off.x).atan2(-off.z);
                self.new_ped101(g, a, b, t * len, lat, w, yo, body, St101::Stand(t_stand + k as f32 * 2.), off, Some(yaw));
                made += 1;
            }
            if made > 0 { self.c.groups += 1; }
            return made > 0;
        }
        let Some(body) = self.pick_body101(cat) else { self.c.fail[4] += 1; return false };
        self.new_ped101(g, a, b, t * len, lat, w, yo, body, St101::Walk, Vec3::ZERO, None);
        true
    }

    fn promote101(&mut self, k: usize, g: &Graph101) {
        let p = &mut self.c.peds[k];
        let preset = self.bodies.get(p.body).map_or(String::new(), |b| b.2.clone());
        crate::sr2_combat::add(&p.name, p.pos, p.yaw, p.female, &preset);
        crate::sr2_combat::set_combat_enabled(&p.name, false); // GUESSED: civilians never fight back (flee)
        p.fighter = true; p.hp = f32::MAX; p.was_busy = false;
        match p.st {
            St101::Walk => { let at = target101(g, p); crate::sr2_combat::order(&p.name, crate::sr2_combat::Order::MoveTo { at, speed: WALK }); }
            St101::Stand(_) => crate::sr2_combat::go_idle(&p.name),
            St101::Panic(_) => crate::sr2_combat::flee(&p.name, crate::sr2_combat::PLAYER),
        }
        self.c.promoted += 1;
    }

    fn demote101(&mut self, k: usize, g: &Graph101) {
        let p = &mut self.c.peds[k];
        crate::sr2_combat::remove(&p.name);
        p.fighter = false;
        // back onto its edge: project, keep the visual position (off decays)
        let (pa, d) = (g.pos[p.a as usize], dir101(g, p));
        let rel = p.pos - pa;
        p.s = (rel.x * d.x + rel.z * d.z).clamp(0., p.len);
        let m = lat_max101(p.w);
        p.lat = (rel.x * -d.z + rel.z * d.x).clamp(-m, m); p.lat_t = p.lat;
        p.off = Vec3::ZERO;
        let at = place101(g, p);
        p.off = p.pos - at;
        self.c.demoted += 1;
    }

    fn panic101(&mut self, k: usize, why: &str) {
        let p = &mut self.c.peds[k];
        if p.dead { return; }
        if p.fighter {
            if !matches!(p.st, St101::Panic(_)) { log::info!("crowd101: {} panics ({why})", p.name); }
            p.st = St101::Panic(FLEE_T);
            if !crate::sr2_combat::state66(&p.name).is_some_and(|s| s.1) { crate::sr2_combat::flee(&p.name, crate::sr2_combat::PLAYER); }
        } else if !matches!(p.st, St101::Panic(_)) {
            // kinematic: turn round and run back along the sidewalk
            std::mem::swap(&mut p.a, &mut p.b);
            p.s = (p.len - p.s).max(0.); p.lat = -p.lat; p.lat_t = -p.lat_t; p.yoff = (p.yoff.1, p.yoff.0);
            p.st = St101::Panic(FLEE_T);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn frame101(&mut self, renderer: &mut sr_render::Renderer, feet: Vec3, cam: Vec3, fwd: Vec3, active: bool, phys: &sr_physics::PhysicsWorld, dt: f32) -> Option<(Vec3, f32)> {
        self.receive101(renderer);
        if !active { self.drop101("mission / cutscene / creator"); self.active = false; SHOTS89.with(|s| s.borrow_mut().clear()); return None; }
        if !self.active { self.c.fill_t = 2.0; }
        self.active = true;
        let dt = dt.clamp(0., 1. / 15.);
        self.c.frame += 1; self.c.cam = cam; self.c.fwd = fwd;
        let hour = renderer.lighting.tod.hour.rem_euclid(24.);
        self.c.night = !(6.0..20.0).contains(&hour); // GUESSED day window
        if self.c.last_feet.distance(feet) > 40. { self.drop101("player moved > 40 m in one frame"); self.c.fill_t = 2.0; self.c.samp_t = 0.; }
        self.c.last_feet = feet;
        let Some(g) = self.c.g.clone() else { return None };
        if self.c.cats.is_empty() { return None; }
        // area of the player (retail neighborhood outline) every 1 s
        self.c.hood_t -= dt;
        if self.c.hood_t <= 0. {
            self.c.hood_t = 1.0;
            let (hn, ci) = HOODS101.get().and_then(|h| hood_at101(h, feet)).map_or(("none".to_string(), 0), |h| (h.name.clone(), h.cat_i));
            if hn != self.c.hood_here {
                log::info!("crowd101: player in neighborhood {hn} -> category '{}' at ({:.0} {:.0})", self.c.cats.get(ci).map_or("?", |c| c.name.as_str()), feet.x, feet.z);
                self.c.hood_here = hn; self.c.cat_here = ci.min(self.c.cats.len() - 1);
                // first outfits of this area right away (top presets)
                let mut top = { let c = &self.c.cats[self.c.cat_here]; if self.c.night { c.night.clone() } else { c.day.clone() } };
                top.sort_by(|a, b| b.1.total_cmp(&a.1));
                for (p, _) in top.iter().take(8) { if !self.c.asked.contains_key(p) { self.ask101(p); } }
            }
        }
        let r = POP_R101.min(ped_draw101().max(30.) + 10.);
        self.c.samp_t -= dt;
        if self.c.samp_t <= 0. || self.c.samp_at.distance(feet) > 8. { self.rebuild101(&g, feet, r); }
        let cap = { let c = &self.c.cats[self.c.cat_here]; if self.c.night { c.cap_night } else { c.cap_day } };
        let mut target = ((self.c.side_len / LEN_PER_PED101).min(cap) * crowd_scale101()).round() as usize;
        if let Some(n) = std::env::var("STILWATER_CROWD101_N").ok().and_then(|v| v.trim().parse::<usize>().ok()) { target = n; } // QA override
        target = target.min(MAX_PEDS101);
        self.c.target = target;

        // --- per ped: fighters (sr2_combat drives them) and kinematic walkers
        let mut witnesses: Vec<(Vec3, f32, String)> = SHOTS89.with(|s| s.borrow_mut().drain(..).map(|p| (p, GUN_R, "gunfire".to_string())).collect());
        let mut k = 0;
        while k < self.c.peds.len() {
            let name = self.c.peds[k].name.clone();
            if self.c.peds[k].fighter {
                let Some((pos, yaw)) = crate::sr2_combat::pos(&name) else { log::info!("crowd101: {name} no longer a fighter (combat reset) - dropped"); self.c.peds.remove(k); continue };
                let (st66, dead) = (crate::sr2_combat::state66(&name), crate::sr2_combat::is_dead(&name));
                let busy = st66.as_ref().is_some_and(|s| s.1);
                let held = crate::sr2_combat::held89(&name);
                let hp = crate::sr2_combat::health(&name).unwrap_or(0.);
                let p = &mut self.c.peds[k];
                p.pos = pos; p.yaw = yaw;
                let hurt = hp < p.hp - 0.5 && p.hp < f32::MAX;
                p.hp = hp;
                let mut do_panic = false;
                if dead && !p.dead { p.dead = true; log::info!("crowd101: {name} died"); witnesses.push((pos, PANIC_R, format!("{name} died"))); }
                if !p.dead {
                    if held && !p.was_busy { log::info!("crowd101: {name} GRABBED by the player (crowd ped -> human shield)"); witnesses.push((pos, PANIC_R, format!("{name} grabbed"))); }
                    if hurt { witnesses.push((pos, PANIC_R, format!("{name} hurt"))); do_panic = true; }
                    if busy || held { p.st = St101::Panic(FLEE_T); }
                    else if p.was_busy { log::info!("crowd101: {name} free again -> flees"); crate::sr2_combat::flee(&name, crate::sr2_combat::PLAYER); }
                    match p.st {
                        St101::Panic(t) if !busy => {
                            let t = t - dt;
                            if t <= 0. {
                                // back to the nearest sidewalk node, walk on
                                if let Some((ni, _)) = g.pos.iter().enumerate().filter(|(i, _)| g.adj[*i].iter().any(|x| !x.2)).map(|(i, q)| (i, q.distance_squared(pos))).min_by(|a, b| a.1.total_cmp(&b.1)) {
                                    let nb = g.adj[ni].iter().find(|x| !x.2).map_or(ni as u32, |x| x.0);
                                    p.a = nb; p.b = ni as u32; p.len = g.pos[nb as usize].distance(g.pos[ni]).max(0.1); p.s = 0.; p.lat = 0.; p.lat_t = 0.; p.yoff = (0., 0.); p.on_cross = false;
                                }
                                p.st = St101::Walk;
                                let at = target101(&g, p);
                                crate::sr2_combat::order(&name, crate::sr2_combat::Order::MoveTo { at, speed: WALK });
                                log::info!("crowd101: {name} calmed down, walks on");
                            } else { p.st = St101::Panic(t); }
                        }
                        St101::Stand(t) if !busy => {
                            let t = t - dt;
                            if t <= 0. { p.st = St101::Walk; let at = target101(&g, p); crate::sr2_combat::order(&name, crate::sr2_combat::Order::MoveTo { at, speed: WALK }); }
                            else { p.st = St101::Stand(t); }
                        }
                        St101::Walk if !busy && st66.as_ref().is_some_and(|s| s.0 == crate::sr2_combat::Order::Idle) => {
                            p.s = p.len; step101(&g, &mut self.c.rng, phys, p); p.s = 0.;
                            p.lat += (p.lat_t - p.lat).clamp(-0.6, 0.6);
                            let at = target101(&g, p);
                            crate::sr2_combat::order(&name, crate::sr2_combat::Order::MoveTo { at, speed: WALK });
                        }
                        _ => {}
                    }
                }
                p.was_busy = busy || held;
                let calm = !p.dead && !busy && !held && matches!(p.st, St101::Walk | St101::Stand(_));
                if do_panic { self.panic101(k, "hurt"); }
                if calm && flat101(pos, feet) > NEAR_R101 + 10. { self.demote101(k, &g); }
            } else {
                let p = &mut self.c.peds[k];
                match p.st {
                    St101::Walk | St101::Panic(_) => {
                        let v = if matches!(p.st, St101::Panic(_)) { RUN101 } else { WALK };
                        p.s += v * dt;
                        let mut n = 0;
                        while p.s >= p.len && n < 4 { step101(&g, &mut self.c.rng, phys, p); n += 1; }
                        p.lat += (p.lat_t - p.lat).clamp(-0.5 * dt, 0.5 * dt);
                        if let St101::Panic(t) = p.st { p.st = if t - dt <= 0. { St101::Walk } else { St101::Panic(t - dt) }; }
                        p.off *= (1. - 1.5 * dt).max(0.);
                        let d = dir101(&g, p);
                        p.yaw = d.x.atan2(d.z);
                    }
                    St101::Stand(t) => { p.st = if t - dt <= 0. { St101::Walk } else { St101::Stand(t - dt) }; }
                }
                p.pos = place101(&g, p);
            }
            k += 1;
        }
        for (at, rr, why) in witnesses {
            for j in 0..self.c.peds.len() {
                if flat101(self.c.peds[j].pos, at) < rr && !(self.c.peds[j].fighter && crate::sr2_combat::held89(&self.c.peds[j].name)) { self.panic101(j, &why); }
            }
        }
        // --- tiers: nearest kinematic peds become fighters (budget), far calm fighters were demoted above
        if self.c.frame % 6 == 0 {
            let mut nf = self.c.peds.iter().filter(|p| p.fighter).count();
            let mut cand: Vec<(usize, f32)> = self.c.peds.iter().enumerate().filter(|(_, p)| !p.fighter && !p.dead).map(|(i, p)| (i, flat101(p.pos, feet))).filter(|x| x.1 < NEAR_R101).collect();
            cand.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (i, _) in cand { if nf >= FIGHT_MAX101 { break; } self.promote101(i, &g); nf += 1; }
        }
        // --- despawn: past the ring, or past the ring edge and out of view; trim when over target (density lowered)
        let mut k = 0;
        while k < self.c.peds.len() {
            let p = &self.c.peds[k];
            let d = flat101(p.pos, feet);
            let held = p.fighter && crate::sr2_combat::held89(&p.name);
            if !held && (d > r + 15. || (d > r && !vis101(cam, fwd, p.pos)) || (p.pos.y - feet.y).abs() > 25.) {
                if p.fighter { crate::sr2_combat::remove(&p.name); }
                self.c.peds.remove(k); continue;
            }
            k += 1;
        }
        if self.c.peds.len() > target + 2 && self.c.frame % 10 == 0
            && let Some((i, _)) = self.c.peds.iter().enumerate().filter(|(_, p)| !p.fighter && !vis101(cam, fwd, p.pos)).map(|(i, p)| (i, flat101(p.pos, feet))).max_by(|a, b| a.1.total_cmp(&b.1)) {
            self.c.peds.remove(i);
        }
        // --- spawn (fill instantly after load / warp / cutscene, then a few per second out of view)
        let fill = self.c.fill_t > 0.;
        self.c.fill_t -= dt;
        self.c.spawn_t -= dt;
        if self.c.peds.len() < target {
            let tries = if fill { 24 } else if self.c.spawn_t <= 0. { self.c.spawn_t = 0.1; 3 } else { 0 };
            for _ in 0..tries { if self.c.peds.len() >= target { break; } self.spawn101(&g, feet, r, fill, phys); }
        }
        // --- QA: STILWATER_GRAB89_QA="t1,t2" = nearest free crowd fighter placed 1.4 m in front of the player for 6 s (grab = real Ctrl)
        let qa0 = self.c.qa_t; self.c.qa_t += dt;
        if let Ok(spec) = std::env::var("STILWATER_GRAB89_QA") {
            for at in spec.split([',', ' ']).filter_map(|x| x.trim().parse::<f32>().ok()) {
                if !(qa0 < at && self.c.qa_t >= at) { continue; }
                let Some((pp, py)) = crate::sr2_combat::pos(crate::sr2_combat::PLAYER) else { continue };
                let pick = self.c.peds.iter().enumerate().filter(|(_, p)| p.fighter && !p.dead && !crate::sr2_combat::held89(&p.name) && !crate::sr2_combat::state66(&p.name).is_some_and(|s| s.1))
                    .map(|(i, p)| (i, p.pos.distance(pp))).min_by(|a, b| a.1.total_cmp(&b.1));
                let Some((i, d)) = pick else { log::info!("crowd101 QA: {at} s no free crowd fighter"); continue };
                let f = Vec3::new(py.sin(), 0., py.cos());
                let mut q = pp + f * 1.4;
                if let Some(h) = phys.raycast_static(q + Vec3::Y * 1.0, Vec3::NEG_Y, 3.0) { q.y = h.point.y; }
                let n = self.c.peds[i].name.clone();
                crate::sr2_combat::add(&n, q, py + std::f32::consts::PI, self.c.peds[i].female, "");
                crate::sr2_combat::go_idle(&n);
                self.c.peds[i].st = St101::Stand(6.0);
                log::info!("crowd101 QA: {at} s {n} placed 1.4 m in front of the player (was {d:.1} m away)");
            }
        }
        // traf103: every 0.25 s one walker that got a stand-in body (its preset was not loaded yet) and is out of view / far
        // takes its real retail preset body (non-fighters only; same rig, palettes rebuilt)
        if on103() {
            self.c.rebody_t -= dt;
            if self.c.rebody_t <= 0. {
                self.c.rebody_t = 0.25;
                let (cam, fwd) = (self.c.cam, self.c.fwd);
                let bodies = &self.bodies;
                if let Some((k, nb)) = self.c.peds.iter().enumerate().filter(|(_, p)| !p.fighter && !p.want103.is_empty() && bodies.get(p.body).is_some_and(|b| !b.2.eq_ignore_ascii_case(&p.want103)) && (p.pos.distance(cam) > 45. || !vis101(cam, fwd, p.pos)))
                    .find_map(|(k, p)| bodies.iter().position(|b| b.2.eq_ignore_ascii_case(&p.want103)).map(|nb| (k, nb))) {
                    let p = &mut self.c.peds[k];
                    p.body = nb; p.female = self.bodies[nb].1; p.lod = usize::MAX; p.pals.clear();
                    self.c.rebodied += 1;
                }
            }
        }
        // --- pose + skin (LOD: pose rate and mesh LOD by camera distance / visibility)
        let (Some(rig), Some((male, female))) = (self.rig.as_deref(), self.clips.as_ref()) else { return None };
        let mirror = crate::sr2_peds::mirror51();
        let talk = self.c.talk.as_ref();
        let frame = self.c.frame;
        let mut posed = 0u32;
        for p in &mut self.c.peds {
            let Some((b, _, _)) = self.bodies.get(p.body) else { continue };
            let dc = p.pos.distance(cam);
            let lod = (if dc < LOD_M101[0] { 0 } else if dc < LOD_M101[1] { 1 } else { 2 }).min(b.lods.len().saturating_sub(1)).min(qa_lod103()); // traf103: QA cap
            let base = if p.female && !female.clips.is_empty() { &**female } else { &**male };
            let set = if matches!(p.st, St101::Stand(_)) { talk.map_or(base, |t| if p.female && !t.1.clips.is_empty() { &*t.1 } else { &*t.0 }) } else { base };
            p.acc += dt;
            let vis = dc < 6. || vis101(cam, fwd, p.pos);
            let every: u64 = if p.fighter || (vis && dc < 25.) { 1 } else if vis && dc < 55. { 2 } else if vis { 3 } else { 8 };
            let due = p.skin.is_empty() || (frame + p.slot as u64) % every == 0;
            let mut local = None;
            if p.fighter {
                match crate::sr2_combat::npc_frame(&p.name, rig, set, &mut p.anim, p.acc) {
                    Some((l, t)) => { p.transform = t; local = Some(l); }
                    None => local = Some(p.anim.advance(set, rig, sr_anim::sr2_pose::Sr2PedState::Idle, 0., p.acc)),
                }
            } else {
                p.transform = Mat4::from_rotation_translation(Quat::from_rotation_y(p.yaw), p.pos);
                if due {
                    let (state, speed) = match p.st {
                        St101::Walk => (sr_anim::sr2_pose::Sr2PedState::Walk, WALK),
                        St101::Panic(_) => (sr_anim::sr2_pose::Sr2PedState::Run, RUN101),
                        St101::Stand(_) => (sr_anim::sr2_pose::Sr2PedState::Idle, 0.),
                    };
                    local = Some(p.anim.advance(set, rig, state, speed, p.acc));
                }
            }
            let new_pose = local.is_some();
            if let Some(l) = local {
                p.acc = 0.;
                let gm = sr_anim::sr2_pose::global_from_local(rig, &l);
                p.skin = if mirror { sr_anim::sr2_pose::skin_matrices_mirror_x(rig, &gm) } else { sr_anim::sr2_pose::skin_matrices(rig, &gm) };
                posed += 1;
            }
            if (new_pose || lod != p.lod) && !p.skin.is_empty() {
                let parts = &b.lods[lod];
                if p.pals.len() != parts.len() || lod != p.lod { p.pals = parts.iter().map(|q| vec![Mat4::IDENTITY; q.slots.len()]).collect(); }
                for (pal, part) in p.pals.iter_mut().zip(parts) {
                    for (m, &bn) in pal.iter_mut().zip(&part.slots) { *m = p.skin.get(bn as usize).copied().unwrap_or(Mat4::IDENTITY); }
                }
                p.lod = lod;
            }
        }
        // --- 5 s log
        self.c.log_t -= dt;
        if self.c.log_t <= 0. {
            self.c.log_t = 5.0;
            let c = &self.c;
            let nf = c.peds.iter().filter(|p| p.fighter).count();
            let ns = c.peds.iter().filter(|p| matches!(p.st, St101::Stand(_))).count();
            let np = c.peds.iter().filter(|p| matches!(p.st, St101::Panic(_))).count();
            let nx = c.peds.iter().filter(|p| p.on_cross && !p.fighter).count();
            let nv = c.peds.iter().filter(|p| vis101(cam, fwd, p.pos) && p.pos.distance(cam) < ped_draw101()).count();
            let mut lods = [0u32; 3];
            for p in &c.peds { if p.lod < 3 { lods[p.lod] += 1; } }
            log::info!("crowd101: {} peds (target {target}, in view {nv}, fighters {nf}, standing {ns}, panicking {np}, on crosswalks {nx}) | {} '{}' {} side {:.0} m in r {r:.0} cap {cap:.0} scale {:.2} draw {:.0} | bodies {} (asked {}, failed {}) groups {} promoted {} demoted {} | lod {:?} posed/frame {} | spawn fails nosamp {} ring {} view {} crowd {} nobody {} noground {} | yerr avg {:.2} m | feet ({:.0} {:.1} {:.0}) h {hour:.1} | cost avg {:.3} max {:.2} ms",
                c.peds.len(), c.hood_here, c.cats.get(c.cat_here).map_or("?", |x| x.name.as_str()), if c.night { "night" } else { "day" }, c.side_len, crowd_scale101(), ped_draw101().min(9999.),
                self.bodies.len(), c.asked_n, c.failed.len(), c.groups, c.promoted, c.demoted, lods, posed,
                c.fail[0], c.fail[1], c.fail[2], c.fail[3], c.fail[4], c.fail[5], c.yerr.0 / c.yerr.1.max(1) as f32, feet.x, feet.y, feet.z,
                self.cost90.0 / self.cost90.2.max(1) as f32, self.cost90.1);
            self.cost90 = (0., 0., 0);
            if on103() { let mut cnt: std::collections::HashMap<&str, u32> = Default::default(); for p in &self.c.peds { if let Some(b) = self.bodies.get(p.body) { *cnt.entry(b.2.as_str()).or_default() += 1; } } let mut v: Vec<_> = cnt.into_iter().collect(); v.sort_by(|a, b| b.1.cmp(&a.1)); let stand = self.c.peds.iter().filter(|p| !p.want103.is_empty() && self.bodies.get(p.body).is_some_and(|b| !b.2.eq_ignore_ascii_case(&p.want103))).count(); log::info!("traf103 crowd bodies: rebodied {} stand-ins left {stand} | per preset {:?}", self.c.rebodied, &v[..v.len().min(8)]); self.c.rebodied = 0; }
            self.c.fail = [0; 6]; self.c.promoted = 0; self.c.demoted = 0;
        }
        None
    }

    fn push101<'a>(&'a self, out: &mut Vec<sr_render::EntityInstance<'a>>) {
        let draw = ped_draw101();
        let (cam, fwd) = (self.c.cam, self.c.fwd);
        for p in &self.c.peds {
            let to = p.pos - cam;
            let l = to.length();
            if l > draw || (l > 8. && to.dot(fwd) < -0.3 * l) { continue; } // GUESSED: well behind the camera = not drawn (shadow loss accepted)
            let Some((b, _, _)) = self.bodies.get(p.body) else { continue };
            let Some(parts) = b.lods.get(p.lod) else { continue };
            if p.pals.len() != parts.len() { continue; }
            for (part, pal) in parts.iter().zip(&p.pals) {
                out.push(sr_render::EntityInstance { model: &part.model, transform: p.transform, palette: Some(pal), paint: [1.0; 3] });
            }
        }
    }
}

/// traf103 QA: STILWATER_TRAF103_PEDLOD=n caps the crowd mesh LOD (unset = no cap).
fn qa_lod103() -> usize {
    static V: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_TRAF103_PEDLOD").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(usize::MAX))
}

/// traf103 (s103): crowd fixes (kerb band, LOD diag). STILWATER_TRAF103 default ON, =0 = crowd101 behaviour.
fn on103() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_TRAF103").map_or(true, |v| v.trim() != "0"))
}

/// traf103: lateral band of a retail sidewalk edge that is on the sidewalk level. The retail node line is not always the
/// sidewalk centre (12700 a_04 / 12961 g_04: walkers on the asphalt next to the kerb). Ground every 0.5 m across +-4 m around
/// the edge midpoint; sidewalk level = highest hit within 0.4 m of the node height; points more than 8 cm below it = road
/// (kerb drop). Band = the level run nearest the node line, 0.35 m (body half width) in from a kerb end; may reach past +-m
/// (walkers move onto the sidewalk). GUESSED thresholds; (-m, m) when no kerb is found.
fn kerb103(phys: &sr_physics::PhysicsWorld, a: Vec3, b: Vec3, m: f32) -> (f32, f32) {
    let d = Vec3::new(b.x - a.x, 0., b.z - a.z).normalize_or_zero();
    if d == Vec3::ZERO { return (-m, m); }
    let side = Vec3::new(-d.z, 0., d.x);
    let mid = a.lerp(b, 0.5);
    const R: f32 = 4.0;
    let ks: Vec<f32> = (0..17).map(|i| -R + 0.5 * i as f32).collect();
    let hs: Vec<Option<f32>> = ks.iter().map(|k| phys.raycast_static(mid + side * *k + Vec3::Y * 1.5, Vec3::NEG_Y, 4.0).map(|h| h.point.y)).collect();
    let Some(top) = hs.iter().flatten().copied().filter(|h| *h <= mid.y + 0.4).reduce(f32::max) else { return (-m, m) };
    static NK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let lvl: Vec<bool> = hs.iter().map(|h| h.is_some_and(|h| h >= top - 0.08 && h <= mid.y + 0.4)).collect();
    // runs of level points
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < lvl.len() { if lvl[i] { let j0 = i; while i + 1 < lvl.len() && lvl[i + 1] { i += 1; } runs.push((j0, i)); } i += 1; }
    let dist0 = |r: &(usize, usize)| if ks[r.0] <= 0. && ks[r.1] >= 0. { 0. } else { ks[r.0].abs().min(ks[r.1].abs()) };
    let res = match runs.iter().min_by(|x, y| dist0(x).total_cmp(&dist0(y))) {
        None => (-m, m),
        Some(&(j0, j1)) if j0 == 0 && j1 == ks.len() - 1 => (-m, m), // all level: no kerb near
        Some(&(j0, j1)) => {
            let lo = if j0 == 0 { -m } else { ks[j0] + 0.35 };
            let hi = if j1 == ks.len() - 1 { m } else { ks[j1] - 0.35 };
            if lo <= hi { (lo, hi) } else if j1 == ks.len() - 1 { (lo, lo) } else if j0 == 0 { (hi, hi) } else { let c = (ks[j0] + ks[j1]) * 0.5; (c, c) }
        }
    };
    if NK.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 40 { log::info!("traf103 kerb: mid ({:.1} {:.2} {:.1}) m {m:.2} -> band ({:.2} {:.2}) ground-node [{}]", mid.x, mid.y, mid.z, res.0, res.1, hs.iter().map(|h| h.map_or("-".into(), |h| format!("{:.2}", h - mid.y))).collect::<Vec<_>>().join(" ")); }
    res
}
