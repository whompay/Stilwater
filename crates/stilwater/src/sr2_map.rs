// SPDX-License-Identifier: Apache-2.0
use anyhow::{Context, Result, anyhow, ensure};
use glam::{Vec2, Vec3};
use sr_formats::sr2_vpp::{Sr2Vpp, find_sr2_install};
use sr_physics::{Character, MoveInput, PhysicsWorld};
use sr_render::{FlyCamera, GpuMesh, Renderer};
use std::collections::{HashMap, HashSet};
use winit::keyboard::KeyCode;

/// load63: STILWATER_LOAD63=0 = old SR2 entry (city spawn streamed first, whole stream radius in one frame).
pub(crate) fn load63_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(load63_on_raw146); } load63_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn load63_on_raw146() -> bool { std::env::var("STILWATER_LOAD63").map_or(true, |v| v.trim() != "0") }
/// load63: set by NEW GAME > SR2 before WalkMap::load: start in the prison ward (creator scene), not at the city spawn.
static WARD_START63: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) fn ward_start63(on: bool) { WARD_START63.store(on, std::sync::atomic::Ordering::Relaxed); }

/// sr2play55: SR2-mode controls (V / F1 = walk <-> fly, as SR1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sr2Mode {
    /// third-person SR2 player (C = first person)
    Walk,
    /// free fly camera (SR1 fly keys)
    Fly,
}

struct District {
    stem: String,
    min: Vec2,
    max: Vec2,
}
struct City {
    archives: Vec<Sr2Vpp>,
    tod: sr_render::TimeOfDay,
    districts: Vec<District>,
    spawn: Vec3,
}
impl City {
    fn open() -> Result<Self> {
        let root =
            find_sr2_install().context("Set SR2_DIR to the Saints Row 2 PC install folder")?;
        let archives = ["city_load", "chunks1", "chunks2", "chunks3", "chunks4"]
            .iter()
            .map(|p| Sr2Vpp::open(root.join(format!("{p}.vpp_pc"))))
            .collect::<Result<Vec<_>, _>>()?;
        let mut districts = Vec::new();
        for e in &archives[0].entries {
            let Some(stem) = e.name.strip_suffix("_al.chunk_pc") else {
                continue;
            };
            if !stem
                .strip_prefix("sr2_chunk")
                .is_some_and(|s| s.len() == 3 && s.bytes().all(|c| c.is_ascii_digit()))
            {
                continue;
            }
            let bytes = archives[0].read(e)?;
            let b = bytes.get(212..236).context("invalid city bounds")?;
            let f = |i: usize| f32::from_le_bytes(b[i..i + 4].try_into().unwrap());
            districts.push(District {
                stem: stem.into(),
                min: Vec2::new(-f(12), f(8)),
                max: Vec2::new(-f(0), f(20)),
            });
        }
        let common = Sr2Vpp::open(root.join("common.vpp_pc"))?;
        let lighting_file = common
            .find("time_of_day.xtbl")
            .context("missing SR2 lighting table")?;
        let tod = sr_render::TimeOfDay::parse(&common.read(lighting_file)?)
            .map_err(anyhow::Error::msg)?;
        let cts = common
            .find("mission_start_sr2_city.cts")
            .context("missing SR2 mission starts")?;
        let scene = sr_cutscene::parse(&common.read(cts)?)?.scene();
        let p = scene
            .navpoints
            .iter()
            .find(|n| n.name.ends_with("_$tss02_shop_entrance"))
            .and_then(|n| n.position)
            .context("missing shop entrance navpoint")?;
        Ok(Self {
            archives,
            tod,
            districts,
            spawn: Vec3::new(-p.x, p.y, p.z),
        })
    }
    fn read(&self, name: &str) -> Result<Vec<u8>> {
        for a in &self.archives {
            if let Some(e) = a.find(name) {
                return Ok(a.read(e)?);
            }
        }
        Err(anyhow!("missing {name}"))
    }
    /// docks77: member present in the city archives?
    fn has(&self, name: &str) -> bool { self.archives.iter().any(|a| a.find(name).is_some()) }
    fn mesh(&self, stem: &str) -> Result<crate::sr2_chunk::CityChunk> {
        self.mesh_skip(stem, &HashSet::new())
    }
    fn mesh_skip(&self, stem: &str, skip: &HashSet<usize>) -> Result<crate::sr2_chunk::CityChunk> {
        let cpu = self.read(&format!("{stem}.chunk_pc"))?;
        let gpu = self.read(&format!("{stem}.g_chunk_pc"))?;
        crate::sr2_chunk::decode_skip(&cpu, &gpu, stem, skip).with_context(|| format!("reading {stem}")) // sr2story55: + skip
    }
}
pub struct WalkMap {
    city: City,
    pub camera: FlyCamera,
    pub previous_lighting: sr_render::Lighting,
    physics: PhysicsWorld,
    walker: Character,
    meshes: HashMap<String, GpuMesh>,
    failed: HashSet<String>,
    last_stream: Option<Vec2>,
    /// sky85: full-chunk radius while a cutscene streams at its slate (None = normal play radius)
    cs_near85: Option<f32>,
    /// sky84: install without collision (far-ring _al LODs) / which _al meshes were installed that way
    skip_phys84: bool,
    nophys84: HashSet<String>,
    /// boat85: mid ring of full chunks (worker-decoded, render only)
    mid85: crate::sr2_boat85::Mid85,
    /// stream86: async loader (N workers, near + mid ring), sync radius of the current pass (MAX = all sync, old),
    /// stream point velocity (prefetch), camera yaw at the last pass, coverage log clock
    ld86: crate::sr2_stream86::Loader86,
    /// stream86: extra render parts ('<key>#p<n>') of async chunks, resident together with their key
    parts86: HashMap<String, Vec<String>>,
    sync86: f32,
    vel86: Vec2,
    prev86: Option<(Vec2, std::time::Instant)>,
    yaw86: f32,
    cov86: Option<std::time::Instant>,
    spawn: Vec3,
    // sr2play55: fly / third-person walk + SR2 player body
    pub mode: Sr2Mode,
    pub first_person: bool,
    follow: crate::camera_follow::FollowCam,
    pub player: crate::sr2_player::Sr2PlayerChar,
    log_t: f32,
    speeds_set: bool,
    /// sr2play55: SR2 creator (F2) when open
    pub creator: Option<crate::sr2_creator::Sr2Creator>,
    /// sr2story55: playing SR2 cutscene + chunks it keeps resident
    pub cutscene: Option<crate::sr2_cutscene::Sr2Cutscene>,
    pinned: HashSet<String>,
    /// sr2story55: chunk -> instances hidden while the cutscene plays (+ which hide set the resident mesh has)
    hidden55: HashMap<String, HashSet<usize>>,
    applied55: HashMap<String, usize>,
    /// sr2story55: running SR2 mission script (STILWATER_SR2_MISSION=tss01 / console `mission tss01`)
    pub mission: Option<crate::sr2_mission::Sr2Mission>,
    /// sr2hud60: retail SR2 HUD (hud.vint_doc) in game
    pub hud60: crate::sr2_hud59::Hud60,
    /// door61: real door leaves of the resident interior chunks + the player's move input (push direction)
    pub door61: crate::sr2_door61::Doors61,
    /// coll78: QA collision overlay per resident chunk (STILWATER_COLL78_SHOW=1 over the world, =2 collision only)
    coll78: HashMap<String, GpuMesh>,
    /// veh65: mission cars as physics cars (STILWATER_MISSIONVEH65)
    pub veh65: crate::sr2_missionveh65::Veh65,
    /// traffic77: SR2 ambient traffic + parked cars (STILWATER_TRAFFIC77)
    pub traffic77: crate::sr2_traffic77::Traffic77, // traffic77
    /// clerk89: retail store clerks behind the counters (STILWATER_CLERK89)
    pub clerk89: crate::sr2_clerk89::Clerks89, // clerk89
    /// club96: retail interior action-node actors (Tee'N'Ay strippers / patrons), STILWATER_CLUB96
    pub club96: crate::sr2_club96::Club96, // club96
    pub life101: crate::sr2_life101::Life101, // life101: outdoor action-node street life (dens101)
    /// grab89: SR2 street pedestrians (sidewalk graph), each an sr2_combat fighter (STILWATER_GRAB89)
    pub grab89: crate::sr2_grab89::Street89, // grab89
    push61: Vec3,
    /// load63: city chunks still to stream around the player at 1 install per frame (after a ward start)
    warm63: bool,
}
impl WalkMap {
    pub fn load(renderer: &mut Renderer) -> Result<Self> {
        let city = City::open()?;
        let spawn = city.spawn;
        let mut map = Self {
            city,
            camera: FlyCamera::default(),
            previous_lighting: renderer.lighting,
            physics: PhysicsWorld::new(),
            walker: Character::new(spawn, Default::default()),
            meshes: HashMap::new(),
            failed: HashSet::new(),
            last_stream: None,
            skip_phys84: false, nophys84: HashSet::new(), // sky84
            cs_near85: None, // sky85
            mid85: Default::default(), // boat85
            ld86: Default::default(), parts86: HashMap::new(), sync86: f32::MAX, vel86: Vec2::ZERO, prev86: None, yaw86: 0., cov86: None, // stream86
            spawn,
            mode: Sr2Mode::Walk,
            first_person: std::env::var("STILWATER_SR2_FIRSTPERSON").is_ok_and(|v| v.trim() == "1"),
            follow: Default::default(),
            player: Default::default(),
            log_t: 0.,
            speeds_set: false,
            creator: None,
            cutscene: std::env::var("STILWATER_SR2_CUTSCENE").ok().filter(|v| !v.trim().is_empty()).map(|v| crate::sr2_cutscene::Sr2Cutscene::start(v.trim())), // sr2story55
            pinned: HashSet::new(),
            hidden55: HashMap::new(),
            applied55: HashMap::new(),
            mission: None,
            hud60: Default::default(), // sr2hud60
            door61: Default::default(), // door61
            coll78: HashMap::new(), // coll78
            veh65: Default::default(), // veh65
            traffic77: Default::default(), // traffic77
            clerk89: Default::default(), // clerk89
            club96: Default::default(), // club96
            life101: Default::default(), // life101
            grab89: Default::default(), // grab89
            push61: Vec3::ZERO,
            warm63: false, // load63
        };
        if let Ok(m) = std::env::var("STILWATER_SR2_MISSION") && !m.trim().is_empty() { map.start_mission55(m.trim()); } // sr2story55
        // sr2play55: start mode / position overrides (QA): STILWATER_SR2_FLY=1, STILWATER_SR2_POS='x y z'
        if std::env::var("STILWATER_SR2_FLY").is_ok_and(|v| v.trim() == "1") { map.mode = Sr2Mode::Fly; }
        map.player.start(crate::sr2_player::load_look());
        // load63: new game -> only the ward chunks now; the city around it streams in 1 chunk/frame behind the creator
        let ward63 = load63_on() && crate::sr2creator58::on()
            && (WARD_START63.swap(false, std::sync::atomic::Ordering::Relaxed) || std::env::var("STILWATER_SR2PCR58_QA").is_ok_and(|v| v.trim() == "1"));
        if ward63 {
            let t0 = std::time::Instant::now();
            let (p, _) = crate::sr2creator58::ward_spot();
            map.install_ward63(renderer);
            map.spawn = map.physics.raycast_static(p + Vec3::Y * 1.5, Vec3::NEG_Y, 6.).map_or(p, |h| h.point + Vec3::Y * 0.08);
            map.warm63 = true;
            log::info!("load63: SR2 new game starts in the ward: {} chunks in {:.2} s (city streams in behind the creator)", map.meshes.len(), t0.elapsed().as_secs_f32());
        } else {
        map.stream_at(renderer, Vec2::new(spawn.x, spawn.z)); // sr2play55: spawn area first (fly mode streams at the camera)
        let hit = map
            .physics
            .raycast_static(spawn + Vec3::Y * 2., Vec3::NEG_Y, 12.)
            .context("no SR2 street at the mission start")?;
        map.spawn = hit.point + Vec3::Y * 0.08;
        }
        if let Some(p) = std::env::var("STILWATER_SR2_POS").ok().and_then(|v| { let f: Vec<f32> = v.split_whitespace().filter_map(|x| x.parse().ok()).collect(); (f.len() == 3).then(|| Vec3::new(f[0], f[1], f[2])) }) {
            map.walker.teleport(p);
            map.stream_at(renderer, Vec2::new(p.x, p.z));
            let lo87 = std::env::var("STILWATER_SR2_POS_IN87").is_ok_and(|v| v.trim() == "1"); // int87: QA spawn inside a store (ray from 1.5 m, not the roof)
            if let Some(h) = map.physics.raycast_static(p + Vec3::Y * if lo87 { 1.5 } else { 50. }, Vec3::NEG_Y, if lo87 { 12. } else { 200. }) { map.spawn = h.point + Vec3::Y * 0.08; }
            else { map.spawn = p; }
        }
        map.walker.teleport(map.spawn);
        map.camera.pos = map.spawn + Vec3::Y * 1.65;
        if let Some((y, p)) = std::env::var("STILWATER_SR2_LOOK").ok().and_then(|v| { let f: Vec<f32> = v.split_whitespace().filter_map(|x| x.parse().ok()).collect(); (f.len() == 2).then(|| (f[0], f[1])) }) { map.camera.yaw_deg = y; map.camera.pitch_deg = p; }
        else { map.camera.pitch_deg = if crate::camera_follow::cam67_on() { crate::camera_follow::SUBS67[0].pitch() } else { crate::camera_follow::DEFAULT_PITCH }; } // cam67
        map.player.facing = map.camera.yaw_deg.to_radians();
        if map.mode == Sr2Mode::Fly { map.camera.pos = map.spawn + Vec3::Y * 6.; }
        log::info!("sr2play55: SR2 map start {:?} mode {:?} yaw {:.0}", map.spawn, map.mode, map.camera.yaw_deg);
        let h62 = std::env::var("STILWATER_SR2_HOUR62").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(renderer.lighting.tod.hour); // coord62b: QA start hour (default = SR1 clock as before)
        let tod = map.city.tod.sample(h62);
        renderer.lighting.tod = tod;
        renderer.lighting.fog_start = tod.fog_start_d;
        renderer.lighting.fog_end = tod.fog_end_d;
        renderer.lighting.fog_base = map.spawn.y;
        sky84_fog(renderer); // sky84
        Ok(map)
    }
    fn install(&mut self, renderer: &mut Renderer, name: &str) -> Result<()> {
        if let Some(ps) = self.parts86.remove(name) { for p in ps { self.meshes.remove(&p); } } // stream86: a sync install replaces an async chunk's parts
        let mut skip = self.hidden55.get(name).cloned().unwrap_or_default(); // sr2story55
        skip.extend(crate::sr2_tss69::hidden72(name)); // story72: destroyed tss03 shanties
        if crate::sr2_door61::on() && (crate::sr2_door61::scan_chunk66(name) /* story66 */ || crate::sr2_door93::city(name) /* door93 */) && let (Ok(cpu), Ok(gpu)) = (self.city.read(&format!("{name}.chunk_pc")), self.city.read(&format!("{name}.g_chunk_pc"))) { skip.extend(self.door61.scan(renderer, name, &cpu, &gpu)); } // door61: door leaves drawn + collided separately
        let chunk = if skip.is_empty() { self.city.mesh(name)? } else { self.city.mesh_skip(name, &skip)? };
        let mesh = chunk.mesh;
        ensure!(!mesh.indices.is_empty(), "empty mesh");
        let _textures = crate::sr2_assets::world_textures(
            renderer,
            &mesh,
            name.trim_end_matches("_al"),
            &chunk.colors,
        );
        let gpu = renderer.upload_mesh(&mesh).context("empty GPU mesh")?;
        crate::sr2_water78::note_full(name, &mesh); // water78
        crate::sr2_audio67::surf_chunk69(name, &mesh); // audio69: footstep surfaces
        if crate::sr2_intlight69::on() { crate::sr2_intlight69::chunk69(name, self.city.read(&format!("{name}.chunk_pc")).ok()); } // next69: chunk level lights
        if self.skip_phys84 { // sky84: far-ring _al LOD = render only
        } else if crate::sr2_col65::on() && !chunk.collision_triangles.is_empty() { // col65: + retail per-prop physics meshes (own havok bodies)
            let (v, t) = crate::sr2_col65::add_props(name, self.city.read(&format!("{name}.chunk_pc")).ok().as_deref(), &skip, &chunk.collision_vertices, &chunk.collision_triangles);
            self.physics.add_static_mesh(name, &v, &t)?;
            if crate::sr2_coll78::show() > 0 && let Some(g) = renderer.upload_mesh(&crate::sr2_coll78::overlay(name, &v, &t)) { self.coll78.insert(name.into(), g); } // coll78
        } else if !chunk.collision_triangles.is_empty() {
            self.physics.add_static_mesh(
                name,
                &chunk.collision_vertices,
                &chunk.collision_triangles,
            )?;
        } else {
            let tris = mesh
                .indices
                .chunks_exact(3)
                .map(|t| [t[0], t[1], t[2]])
                .collect::<Vec<_>>();
            self.physics.add_static_mesh(name, &mesh.positions, &tris)?;
        }
        self.meshes.insert(name.into(), gpu);
        Ok(())
    }
    fn stream(&mut self, renderer: &mut Renderer) {
        // sr2play55: fly mode streams around the camera
        let c = if self.mode == Sr2Mode::Fly { self.camera.pos } else { self.walker.position };
        let s86 = crate::sr2_stream86::on(); // stream86
        if crate::sr2_int87::poll_ready() { self.last_stream = None; } // int87: interior index ready -> re-run the stream pass
        if s86 { self.poll86(renderer); self.motion86(Vec2::new(c.x, c.z)); } else {
        // boat85: one worker-decoded mid-ring chunk per frame -> upload, then re-run the stream set (swaps its _al out)
        if let Some(r) = self.mid85.poll(renderer) { match r { Ok((k, g)) => { self.meshes.insert(k, g); } Err(k) => { self.failed.insert(k); } } self.last_stream = None; }
        }
        self.cov86(renderer, Vec2::new(c.x, c.z)); // stream86: measurement (ring coverage once per second)
        // load63: after a ward start, at most one chunk install per frame until the stream set is complete
        if self.warm63 {
            if self.stream_budget63(renderer, Vec2::new(c.x, c.z), 1) { self.warm63 = false; log::info!("load63: city around the player streamed in"); }
            return;
        }
        if s86 { // stream86: per-frame pass: only districts within STREAM86_SYNC m install synchronously, the rest via the workers
            self.warm63 = false;
            self.sync86 = crate::sr2_stream86::sync_r();
            self.stream_budget63(renderer, Vec2::new(c.x, c.z), 0);
            self.sync86 = f32::MAX;
            return;
        }
        self.stream_at(renderer, Vec2::new(c.x, c.z));
    }
    /// stream86: install worker results (mesh + collision shape) - every frame, also in cutscenes.
    fn poll86(&mut self, renderer: &mut Renderer) {
        for r in self.ld86.poll(renderer) {
            match r {
                Ok(i) => {
                    if self.meshes.contains_key(&i.key) || self.pinned.contains(&i.key) { continue; } // installed synchronously meanwhile (cutscene chunk / sync ring)
                    let Some(g) = i.gpu else { self.failed.insert(i.key); continue };
                    if !i.extra.is_empty() { let names: Vec<String> = i.extra.iter().map(|e| e.0.clone()).collect(); for (n, g) in i.extra { self.meshes.insert(n, g); } self.parts86.insert(i.key.clone(), names); }
                    if crate::sr2_door61::on() && !i.doors93.is_empty() { self.door61.add93(renderer, &i.key, i.doors93); } // door93: city door leaves
                    if let Some(sh) = i.shape { let t = std::time::Instant::now(); self.physics.insert_static(&i.key, sh); let ms = t.elapsed().as_secs_f32() * 1000.; if ms > 3. { log::info!("stream86m: phys insert {} {ms:.1} ms", i.key); } }
                    self.meshes.insert(i.key, g);
                    self.last_stream = None;
                }
                Err(k) => { self.failed.insert(k); self.last_stream = None; }
            }
        }
    }
    /// stream86: stream point velocity (prefetch) + re-run the pass when the camera turned (view priority).
    fn motion86(&mut self, p: Vec2) {
        let now = std::time::Instant::now();
        if let Some((q, t)) = self.prev86 {
            let dt = (now - t).as_secs_f32();
            if dt > 0.0005 { let v = (p - q) / dt; if v.length() > 150. { self.vel86 = Vec2::ZERO; } else { self.vel86 = self.vel86.lerp(v, (dt * 2.).min(1.)); } }
        }
        self.prev86 = Some((p, now));
        let dy = (self.camera.yaw_deg - self.yaw86 + 540.).rem_euclid(360.) - 180.;
        if dy.abs() > 20. && self.ld86.n_pending() > 0 { self.yaw86 = self.camera.yaw_deg; self.last_stream = None; }
    }
    /// stream86: measurement - once per second: full chunks resident / wanted in the near ring and the mid ring (all + in view).
    fn cov86(&mut self, renderer: &mut Renderer, p: Vec2) {
        if self.cov86.is_some_and(|t| t.elapsed().as_secs_f32() < 1.) { return; }
        self.cov86 = Some(std::time::Instant::now());
        let (near_r, mid_r) = (self.cs_near85.unwrap_or_else(crate::sr2_sky85::near85), if crate::sr2_boat85::on() { crate::sr2_boat85::mid() } else { 0. });
        let f = self.camera.forward(); let fwd = Vec2::new(f.x, f.z).normalize_or_zero();
        let (mut n, mut m, mut v, mut fr, mut fv) = ([0usize; 2], [0usize; 2], [0usize; 2], [0usize; 2], [0usize; 2]);
        let far_r = if crate::sr2_stream86::on() { crate::sr2_stream86::far_r() } else { 0. };
        for d in &self.city.districts {
            let dist = (d.min - p).max(p - d.max).max(Vec2::ZERO).length();
            let full = self.meshes.contains_key(&d.stem);
            if self.failed.contains(&d.stem) || self.failed.contains(&crate::sr2_boat85::key(&d.stem)) || (dist >= mid_r && self.failed.contains(&crate::sr2_stream86::far_key(&d.stem))) { continue; } // no full chunk (water-only district)
            if dist < near_r { n[0] += 1; n[1] += full as usize; }
            else if dist < mid_r {
                let ok = full || self.meshes.contains_key(&crate::sr2_boat85::key(&d.stem));
                m[0] += 1; m[1] += ok as usize;
                if fwd.dot(((d.min + d.max) * 0.5 - p).normalize_or_zero()) > 0.34 { v[0] += 1; v[1] += ok as usize; }
            } else if dist < far_r {
                let ok = full || self.meshes.contains_key(&crate::sr2_boat85::key(&d.stem)) || self.meshes.contains_key(&crate::sr2_stream86::far_key(&d.stem));
                fr[0] += 1; fr[1] += ok as usize;
                if fwd.dot(((d.min + d.max) * 0.5 - p).normalize_or_zero()) > 0.34 { fv[0] += 1; fv[1] += ok as usize; }
            }
        }
        let (nt, tb) = renderer.texture_stats();
        let mb: usize = self.meshes.values().map(|g| g.bytes).sum();
        log::info!("stream86m: cov near {}/{} mid {}/{} view {}/{} far {}/{} fview {}/{} pend {} pos {:.0} {:.0} vel {:.1} yaw {:.0} | meshes {} = {:.0} MB, textures {nt} = {:.0} MB", n[1], n[0], m[1], m[0], v[1], v[0], fr[1], fr[0], fv[1], fv[0], self.ld86.n_pending(), p.x, p.y, self.vel86.length(), self.camera.yaw_deg, self.meshes.len(), mb as f32 / 1048576., tb as f32 / 1048576.);
    }
    fn stream_at(&mut self, renderer: &mut Renderer, p: Vec2) {
        self.warm63 = false; // load63: a full (synchronous) stream completes the warm-up
        if crate::sr2_stream86::on() { self.sync86 = crate::sr2_stream86::tp_sync(); self.stream_budget63(renderer, p, 0); self.sync86 = f32::MAX; return; } // stream86: teleport / load: ground around the spot now, rest of the near ring async
        self.stream_budget63(renderer, p, 0);
    }
    /// load63: stream around `p`, installing at most `budget` chunks (0 = all). True = stream set complete.
    fn stream_budget63(&mut self, renderer: &mut Renderer, p: Vec2, budget: usize) -> bool {
        if self.last_stream.is_some_and(|q| q.distance(p) < 12.) {
            return true;
        }
        self.last_stream = Some(p);
        let mut installed = 0usize;
        let mut desired = HashSet::new();
        let mut nearby = Vec::new();
        let sky84 = sky84_on(); let (mut far_left, mut far_pending) = (sky84_far_budget(), false); // sky84
        let (boat85, mut n_mid85) = (crate::sr2_boat85::on(), 0usize); // boat85
        let mut n_far86 = 0usize; // stream86
        // stream86: async loader - prefetch point (camera + velocity * AHEAD) and view direction for the priorities
        let use86 = crate::sr2_stream86::on();
        let async86 = use86 && self.sync86 < f32::MAX;
        let pp86 = if async86 && self.cutscene.is_none() && self.sync86 <= crate::sr2_stream86::sync_r() { p + (self.vel86 * crate::sr2_stream86::ahead()).clamp_length_max(250.) } else { p };
        let fwd86 = { let f = self.camera.forward(); Vec2::new(f.x, f.z).normalize_or_zero() };
        let mut want86: Vec<(String, String, crate::sr2_stream86::Kind, HashSet<usize>, f32)> = Vec::new();
        let (mut sync_n86, mut sync_ms86) = (0usize, 0f32);
        let mut prio86 = HashMap::new();
        for d in &self.city.districts {
            let distance = (d.min - p).max(p - d.max).max(Vec2::ZERO).length();
            let distance = if async86 { distance.min((d.min - pp86).max(pp86 - d.max).max(Vec2::ZERO).length()) } else { distance }; // stream86: + where the camera will be
            if distance < if sky84 { f32::MAX } else { 1200. } { // sky84: retail keeps every district's _al LOD resident (city_load.vpp_pc)
                nearby.push((distance, d.stem.clone()));
                if use86 { // stream86: priority = distance x view factor (in front first, behind last)
                    let c = fwd86.dot(((d.min + d.max) * 0.5 - pp86).normalize_or_zero());
                    let k = if distance < 120. || c > 0.34 { 1.0 } else if c > -0.2 { 1.7 } else { 2.8 };
                    prio86.insert(d.stem.clone(), distance * k);
                }
            }
        }
        nearby.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (distance, stem) in nearby {
            // Large landmarks such as the arena extend beyond their distant mesh bounds.
            let near_r86 = self.cs_near85.unwrap_or_else(crate::sr2_sky85::near85);
            let near = distance < near_r86 || (use86 && distance < near_r86 + crate::sr2_stream86::HYST && self.meshes.contains_key(&stem)); // sky85: full-chunk radius (was 310; cutscenes: cs_near85) // stream86: + hysteresis
            // stream86: near chunk not resident, outside the sync radius -> ask the workers; meanwhile mid stand-in or _al
            let pend86 = near && use86 && distance >= self.sync86 && !self.meshes.contains_key(&stem) && !self.failed.contains(&stem)
                && !(crate::sr2_door61::on() && crate::sr2_door61::scan_chunk66(&stem)) && crate::sr2_coll78::show() == 0;
            if pend86 {
                let mut skip = self.hidden55.get(&stem).cloned().unwrap_or_default(); skip.extend(crate::sr2_tss69::hidden72(&stem));
                want86.push((stem.clone(), stem.clone(), crate::sr2_stream86::Kind::Near, skip, prio86.get(&stem).copied().unwrap_or(distance) - 1.0e5));
            }
            let near = near && !pend86; // stream86
            let lod = format!("{stem}_al");
            let far84 = sky84 && distance >= 1200.; // sky84: far ring (was never drawn)
            if !far84 && !near && self.nophys84.contains(&lod) { self.meshes.remove(&lod); self.nophys84.remove(&lod); } // sky84: came within 1200 m -> reinstall with collision
            // boat85: mid ring (near radius .. BOAT85_MID): full chunk from the worker, render only; _al until it is resident
            // stream86: render-only tiers past the near ring: MID (boat85, < BOAT85_MID, 128 px) and FAR (< STREAM86_FAR, big instances only,
            // 64 px); a tier key that is not resident yet is asked for and the district shows the other tier (stand-in) or its _al meanwhile
            if use86 && !near {
                let (mk, fk) = (crate::sr2_boat85::key(&stem), crate::sr2_stream86::far_key(&stem));
                let (mres, fres) = (self.meshes.contains_key(&mk), self.meshes.contains_key(&fk));
                let (mid_r, far_r, h) = (if boat85 { crate::sr2_boat85::mid() } else { 0. }, crate::sr2_stream86::far_r(), crate::sr2_stream86::HYST);
                let tier = if boat85 && (distance < mid_r || (mres && distance < mid_r + h)) && n_mid85 < crate::sr2_boat85::max_chunks() && !self.failed.contains(&mk) { n_mid85 += 1; Some((crate::sr2_stream86::Kind::Mid, mk, fk, mres, fres)) }
                    else if far_r > mid_r && (distance < far_r || (fres && distance < far_r + h)) && n_far86 < crate::sr2_stream86::far_max() && !self.failed.contains(&fk) { n_far86 += 1; Some((crate::sr2_stream86::Kind::Far, fk, mk, fres, mres)) }
                    else { None };
                if let Some((kind, k, other, kres, ores)) = tier {
                    if !kres && !pend86 { want86.push((k.clone(), stem.clone(), kind, HashSet::new(), prio86.get(&stem).copied().unwrap_or(distance))); }
                    let show = if kres { Some(k) } else if ores && !self.failed.contains(&other) { Some(other) } else { None };
                    if let Some(show) = show.filter(|_| !pend86 || distance >= crate::sr2_stream86::STANDIN_AL) {
                        desired.insert(show);
                        if crate::sr2_water78::al_on() { // water78: the district's sea sheet lives only in its _al
                            let wk = crate::sr2_water78::key(&stem);
                            if !self.failed.contains(&wk) && !self.meshes.contains_key(&wk) {
                                match self.city.mesh(&lod).ok().and_then(|c| crate::sr2_water78::al_water(renderer, &stem, c)) { Some(g) => { self.meshes.insert(wk.clone(), g); } None => { self.failed.insert(wk.clone()); } }
                            }
                            if self.meshes.contains_key(&wk) { desired.insert(wk); }
                        }
                        continue;
                    }
                }
            } else
            if boat85 && !near && distance < crate::sr2_boat85::mid() && n_mid85 < crate::sr2_boat85::max_chunks() {
                let mk = crate::sr2_boat85::key(&stem);
                if !self.failed.contains(&mk) {
                    n_mid85 += 1;
                    if self.meshes.contains_key(&mk) {
                        desired.insert(mk);
                        if crate::sr2_water78::al_on() { // water78: the district's sea sheet lives only in its _al
                            let wk = crate::sr2_water78::key(&stem);
                            if !self.failed.contains(&wk) && !self.meshes.contains_key(&wk) {
                                match self.city.mesh(&lod).ok().and_then(|c| crate::sr2_water78::al_water(renderer, &stem, c)) { Some(g) => { self.meshes.insert(wk.clone(), g); } None => { self.failed.insert(wk.clone()); } }
                            }
                            if self.meshes.contains_key(&wk) { desired.insert(wk); }
                        }
                        continue;
                    }
                    self.mid85.want(&stem);
                }
            }
            for name in near
                .then_some(&stem)
                .into_iter()
                .chain(std::iter::once(&lod))
            {
                if self.failed.contains(name) {
                    continue;
                }
                if far84 && !self.meshes.contains_key(name) {
                    // sky84: far ring streams in at a few installs per frame, render only, never blocks the near set
                    if far_left == 0 { far_pending = true; continue; }
                    far_left -= 1;
                    self.skip_phys84 = true; let t84 = std::time::Instant::now();
                    let r = self.install(renderer, name);
                    self.skip_phys84 = false;
                    if let Err(e) = r { log::warn!("SR2 {name}: {e:#}"); self.failed.insert(name.clone()); continue; }
                    self.nophys84.insert(name.clone());
                    let ms = t84.elapsed().as_secs_f32() * 1000.; if ms > 20. { log::info!("sky84: far {name} {ms:.1} ms"); }
                }
                if !self.meshes.contains_key(name) {
                    if budget > 0 && installed >= budget {
                        // load63: budget spent - keep everything resident, continue next frame
                        self.last_stream = None;
                        self.physics.sync();
                        return false;
                    }
                    installed += 1;
                    let t86 = std::time::Instant::now(); // stream86: measurement
                    if let Err(e) = self.install(renderer, name) {
                        log::warn!("SR2 {name}: {e:#}");
                        self.failed.insert(name.clone());
                        continue;
                    }
                    let ms = t86.elapsed().as_secs_f32() * 1000.; sync_n86 += 1; sync_ms86 += ms;
                    if ms > 5. { log::info!("stream86m: sync {name} d {distance:.0} {ms:.1} ms"); }
                }
                desired.insert(name.clone());
                // docks77: retail <stem>_props companion chunk (sr2_chunk140_props = tss01 docks pier/deck around the boat) was never streamed (districts come from _al only)
                if docks77_on() && name == &stem {
                    let pn = format!("{stem}_props");
                    if !self.failed.contains(&pn) && self.city.has(&format!("{pn}.g_chunk_pc")) {
                        if !self.meshes.contains_key(&pn) {
                            match self.install(renderer, &pn) { Ok(()) => log::info!("docks77: {pn} resident"), Err(e) => { log::warn!("docks77: {pn}: {e:#}"); self.failed.insert(pn.clone()); } }
                        }
                        if self.meshes.contains_key(&pn) { desired.insert(pn); }
                    }
                }
                // water78: the district's sea sheet lives only in <stem>_al (dropped with the LOD when near) -> add its Water draws
                if crate::sr2_water78::al_on() && name == &stem {
                    let wk = crate::sr2_water78::key(&stem);
                    if !self.failed.contains(&wk) && !self.meshes.contains_key(&wk) {
                        match self.city.mesh(&lod).ok().and_then(|c| crate::sr2_water78::al_water(renderer, &stem, c)) { Some(g) => { self.meshes.insert(wk.clone(), g); } None => { self.failed.insert(wk.clone()); } }
                    }
                    if self.meshes.contains_key(&wk) { desired.insert(wk); }
                }
                break;
            }
        }
        if crate::sr2_int87::on() { // int87: retail store / interior sub-chunks near p (sync close by, else stream86 workers)
            for (c, d) in crate::sr2_int87::want(p) {
                if self.failed.contains(&c) { continue; }
                if !self.meshes.contains_key(&c) {
                    if async86 && d > crate::sr2_int87::sync_r() { want86.push((c.clone(), c.clone(), crate::sr2_stream86::Kind::Near, HashSet::new(), d - 1.0e5)); continue; }
                    if budget > 0 && installed >= budget { self.last_stream = None; continue; }
                    installed += 1;
                    let t = std::time::Instant::now();
                    match self.install(renderer, &c) { Ok(()) => log::info!("int87: {c} resident (sync, {d:.0} m, {:.0} ms)", t.elapsed().as_secs_f32() * 1000.), Err(e) => { log::warn!("int87: {c}: {e:#}"); self.failed.insert(c.clone()); continue; } }
                }
                desired.insert(c);
            }
        }
        if !self.parts86.is_empty() { // stream86: a resident key keeps its render parts
            let extra: Vec<String> = desired.iter().chain(self.pinned.iter()).filter_map(|k| self.parts86.get(k)).flatten().cloned().collect();
            desired.extend(extra);
            let (m, pin) = (&self.meshes, &self.pinned); self.parts86.retain(|k, _| m.contains_key(k) && (desired.contains(k) || pin.contains(k)));
        }
        self.meshes.retain(|name, _| {
            if desired.contains(name) || self.pinned.contains(name) { // sr2story55: + cutscene chunks
                true
            } else {
                self.physics.remove_static(name);
                self.coll78.remove(name); // coll78
                self.nophys84.remove(name); // sky84
                false
            }
        });
        { let m = &self.meshes; self.door61.retain_chunks(|c| m.contains_key(c), &mut self.physics); } // door61
        let t86 = std::time::Instant::now();
        self.physics.sync();
        let ps86 = t86.elapsed().as_secs_f32() * 1000.;
        if sync_ms86 > 20. || ps86 > 10. { log::info!("stream86m: pass sync installs {sync_n86} = {sync_ms86:.0} ms, physics sync {ps86:.1} ms"); }
        if use86 { self.ld86.request(want86); } // stream86
        if far_pending { self.last_stream = None; } else if sky84 && !self.nophys84.is_empty() && !SKY84_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) { log::info!("sky84: far ring complete: {} meshes resident ({} far _al)", self.meshes.len(), self.nophys84.len()); } // sky84
        true
    }
    pub fn update(&mut self, renderer: &mut Renderer, keys: &HashSet<KeyCode>, dt: f32) {
        let (dt66, dt) = (dt, if crate::sr2_hud59::pause66() { 0.0 } else { dt }); // look66: PAUSE66 world frozen while the retail tutorial popup is up
        let empty64 = HashSet::new(); let keys = if crate::sr2_map64::held(keys, dt) || crate::sr2_hud59::modal67() || crate::sr2_shop87::modal87() /* shop87 */ { &empty64 } else { keys }; // ui67: blocking prompt swallows move/attack (retail all_unassigned) // map64: pause map open -> keys pan/zoom the map, not the player
        let allowed82 = self.mode == Sr2Mode::Walk && self.creator.is_none() && self.cutscene.as_ref().is_none_or(|c| !c.playing) && !self.veh65.driving() && !self.traffic77.driving() && !crate::sr2_hud59::modal67() && !crate::sr2_map64::is_open(); let keys82 = crate::sr2_wheel82::keys82(keys, allowed82, dt66); let keys = keys82.as_ref().unwrap_or(keys); let dt = dt * crate::sr2_wheel82::scale82(); // wheel82: hold Q = retail weapon radial (Q tap = old action), world slowed while open
        let _p70 = crate::prof70::scope("mission"); // perfcpu70
        self.mission_frame55(renderer, dt66); // sr2story55 // look66: mission Lua / objectives never paused by PAUSE66
        drop(_p70); let _p70 = crate::prof70::scope("story64"); // perfcpu70
        if let Some(next) = crate::sr2_story64::frame64(&mut self.mission, self.walker.position, self.cutscene.is_some(), self.creator.is_some(), dt) { self.start_mission55(&next); } // story64: finished mission -> free roam, retail mission start markers
        if let Some(l) = crate::sr2_store67::frame67(self.mission.as_ref(), self.feet55(), self.player.look(), dt) { self.player.set_look(l); } // next67: store purchase -> new look
        if let Some(p) = crate::sr2_shop87::frame87(self.feet55(), dt) { self.walker.teleport(p); } if crate::sr2_shop87::take_creator87() { self.key(KeyCode::F2); } // shop87: retail stores (QA goto, plastic surgeon -> creator)
        { let f89 = self.feet55(); let a89 = self.creator.is_none() && self.cutscene.as_ref().is_none_or(|c| !c.playing); if let Some((p, at)) = self.clerk89.frame89(renderer, f89, a89, dt) { self.walker.teleport(p); let d = at - p; self.camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees().rem_euclid(360.0); } } // clerk89 (+ QA teleport, camera toward the clerk): retail store clerks
        { let f96 = self.feet55(); let a96 = self.creator.is_none() && self.cutscene.as_ref().is_none_or(|c| !c.playing); let c96 = (self.camera.pos, self.camera.forward()); self.club96.frame96(renderer, f96, a96, dt, Some(&self.physics), c96); /* flee98 */ } // club96: retail interior action-node actors
        crate::sr2_density101::log_tick(); // dens101: density menu values -> log (QA evidence)
        { let f101 = self.feet55(); let a101 = self.creator.is_none() && self.cutscene.as_ref().is_none_or(|c| !c.playing); let c101 = (self.camera.pos, self.camera.forward()); self.life101.frame101(renderer, f101, a101, dt, Some(&self.physics), c101); } // life101: outdoor action-node street life (dens101)
        { let a89 = self.mode == Sr2Mode::Walk && self.mission.is_none() && self.creator.is_none() && self.cutscene.as_ref().is_none_or(|c| !c.playing) && (crate::sr2_combat::enter91_on() || (!self.veh65.driving() && !self.traffic77.driving())); /* enter91: street peds stay while the player gets in / drives */ let (f89, c89, w89) = (self.walker.position, self.camera.pos, self.camera.forward()); if let Some((p90, y90)) = self.grab89.frame89(renderer, f89, c89, w89, a89, &self.physics, dt) { self.place55(renderer, p90, y90); /* grab90: QA warp */ } } // grab89: street peds (crowd -> sr2_combat fighters)
        { let f91 = self.feet55(); crate::sr2_rag91::frame91(&self.physics, f91, dt); } // rag91: SR2 death ragdolls (build / step / settle)
        for c in crate::sr2_tss69::take_dirty72() { if self.meshes.remove(&c).is_some() { self.physics.remove_static(&c); log::info!("story72: re-install {c} (destroyed mover)"); } } // story72
        for c in crate::sr2_tss69::want_chunks69(self.mission.as_ref()) { if !self.meshes.contains_key(&c) && !self.failed.contains(&c) { match self.install(renderer, &c) { Ok(()) => { log::info!("tss69: mission chunk {c} resident"); self.physics.sync(); } Err(e) => { log::warn!("tss69: mission chunk {c}: {e:#}"); self.failed.insert(c.clone()); } } } self.pinned.insert(c); } // next69: mission underground / interior chunks (tss03 shantytown)
        for c in crate::sr2_tss69::want_chunks69(self.mission.as_ref()) { if self.meshes.contains_key(&c) && crate::sr2_tss69::need70(&self.physics, &c) { if let Ok(ch) = self.city.mesh(&c) { crate::sr2_tss69::ug_col70(&mut self.physics, &c, &ch); } } } crate::sr2_tss69::ug_col70_gc(&mut self.physics); crate::sr2_tss69::probe70(&self.physics, self.walker.position, self.walker.grounded, self.mission.as_ref(), dt); // next70: STILWATER_TSS70_PROBE ug collision probe
        drop(_p70); let _p70 = crate::prof70::scope("audio.sfx"); // perfcpu70
        crate::sr2_weap75::mission_end85(self.mission.as_ref().map(|m| { let io = m.io.borrow(); (io.mission_name.clone(), io.ended) })); // wheel85: retail <mission>_cleanup inventory (tss01 AR200_ss03 temporary + rifle/smg slots)
        crate::sr2_audio67::mission69(self.mission.as_ref().and_then(|m| m.io.borrow().ended)); // audio69: mission end -> stop script loops (retail <mission>_cleanup audio_stop*)
        crate::sr2_esc67::mission_end93(self.mission.as_ref().map(|m| { let io = m.io.borrow(); (io.mission_name.clone(), io.ended) })); // wanted93: retail <mission>_cleanup notoriety_reset
        if crate::sr2_sfx61::on() { let hv = Vec3::new(self.walker.velocity.x, 0., self.walker.velocity.z).length(); crate::sr2_sfx61::frame61(self.camera.pos, self.camera.right(), self.walker.position, hv, self.walker.grounded, self.cutscene.is_none() && self.creator.is_none(), dt); } // sound61
        { // radio181: the vehicle the player sits in (own car, mission car, or a ride of the mission)
            let sit = self.creator.is_none() && self.cutscene.as_ref().is_none_or(|c| !c.playing);
            let ride = || self.mission.as_ref().and_then(|m| { let io = m.io.borrow(); let n = io.player_veh.clone()?; let k = io.vehicles.get(&n.to_ascii_lowercase())?.kind.clone(); Some((n, k)) });
            let car = sit.then(|| self.traffic77.radio181().or_else(|| self.veh65.radio181()).or_else(ride)).flatten();
            let p = self.walker.position;
            crate::sr2_radio181::car181(car.map(|(name, kind)| crate::sr2_radio181::Car { name, kind, pos: Vec3::new(-p.x, p.y, p.z) }), renderer.lighting.tod.hour);
        }
        crate::sr2_amb87::frame87(self.camera.pos, self.cutscene.as_ref().is_none_or(|c| !c.playing) && self.creator.is_none(), renderer.lighting.tod.hour, dt); // amb87: retail district_ambience.xtbl beds
        crate::sr2_boatsnd85::frame85(self.mission.as_ref().map(|m| m.io.borrow()).as_deref(), self.camera.pos, self.cutscene.as_ref().is_none_or(|c| !c.playing) && self.creator.is_none(), dt); // boatsnd85: boat / heli engine + water loops
        crate::sr2_shoot86::frame86(self.mission.as_ref().map(|m| m.io.borrow()).as_deref(), self.cutscene.as_ref().is_some_and(|c| c.playing), dt); // shoot86: enemy boat / heli crews fire at the player's yacht
        crate::sr2_world86::frame(renderer, self.cutscene.as_ref().is_some_and(|c| c.playing), self.creator.is_some()); // world86e: retail half-Lambert sun outside cutscenes
        if self.mission.is_none() && self.cutscene.is_none() && self.creator.is_none() { crate::sr2_world86::lamps86(renderer, self.walker.position); } // world86e LAMP86: chunk level lights in free roam too
        drop(_p70); let _p70 = crate::prof70::scope("hud"); // perfcpu70
        { let f = crate::sr2_hud59::Feed60 { show: self.cutscene.is_none() && self.creator.is_none(), any: self.creator.is_none(), mission: self.mission.as_ref(), cut_subtitle: self.cutscene.as_ref().filter(|c| c.playing).and_then(|c| c.subtitle()), player: self.walker.position, cam_fwd: self.camera.forward(), sprinting: keys.contains(&KeyCode::ShiftLeft) || keys.contains(&KeyCode::ShiftRight) }; self.hud60.frame(renderer, dt66, &f); } // sr2hud60 // look66: real dt (popup animates/closes)
        drop(_p70); let _p70 = crate::prof70::scope("cutscene"); // perfcpu70
        if self.cutscene_frame55(renderer, dt) { return; } // sr2story55
        drop(_p70); let _p70 = crate::prof70::scope("stream"); // perfcpu70
        self.stream(renderer);
        drop(_p70); let _p70 = crate::prof70::scope("veh65"); // perfcpu70
        let out65 = self.veh65.frame(renderer, &mut self.physics, self.mission.as_ref().map(|m| &m.io), keys, self.walker.position, dt); // veh65: mission cars
        if let Some(f) = out65.exit { self.walker.teleport(f); if let Some(fa) = out65.facing77 { self.player.facing = fa; } else { self.follow.snap(); } } // veh65: got out (jack77: clip end facing, follow camera kept)
        crate::sr2_dup80::set80(crate::sr2_dup80::cars_on(self.mission.as_ref().map(|m| &m.io))); // dup80: mission spawning_vehicles
        let out77 = self.traffic77.frame(renderer, &mut self.physics, keys, self.walker.position, self.veh65.stepped77(), dt); if let Some(f) = out77.exit { self.walker.teleport(f); if let Some(fa) = out77.facing77 { self.player.facing = fa; } else { self.follow.snap(); } } // traffic77: ambient traffic / parked cars, got out
        drop(_p70); let _p70 = crate::prof70::scope("sr2.update"); // perfcpu70
        let down = |k| keys.contains(&k);
        let axis = |a, b| i32::from(down(a)) as f32 - i32::from(down(b)) as f32;
        // sr2play55: movement speeds from the SR2 clips (jog = run clip root speed, Shift = sprint clip)
        if !self.speeds_set && let Some(run) = self.player.root_speed(sr_anim::sr2_pose::Sr2PedState::Run) {
            let sprint = self.player.root_speed(sr_anim::sr2_pose::Sr2PedState::Sprint).unwrap_or(run * 1.6);
            self.walker.config.walk_speed = run;
            self.walker.config.run_speed = sprint.max(run);
            self.speeds_set = true;
            log::info!("sr2play55: SR2 player speeds jog {run:.2} sprint {sprint:.2} walk {:?} m/s (clip root speeds)", self.player.root_speed(sr_anim::sr2_pose::Sr2PedState::Walk));
        }
        if crate::sr2_store89::open89() { // store89: retail store screen up: player stands, retail store camera, try-on preview (committed look on close)
            if let Some(l) = crate::sr2_store89::frame89(renderer, keys, self.player.look(), self.player.building(), dt) { self.player.set_look(l); }
            if let Some(fa) = crate::sr2_store89::face93(self.walker.position, self.player.facing) { self.player.facing = fa; } // shop93: store screen: player (+ store camera) faces the store door
            let (feet, f) = (self.walker.position, self.player.facing);
            match crate::sr2_store89::camera89(feet, f, dt) { Some((p, t, fov)) => { self.camera.pos = p; self.camera.look_at(t); self.camera.fov_y_deg = fov; } None => self.follow.snap() }
            if !self.player.update_pose94(renderer, feet, dt) { self.player.update(renderer, feet, 0., false, 0., dt); } // pose94: retail store pose (not the frozen walk)
            return;
        }
        if let Some(c) = self.creator.as_mut() {
            // sr2play55: creator open: player stands, camera in front of him, live preview of the edited look
            c.frame59(renderer, keys, dt); // sr2ui59: retail creator screen
            match c.done.take() {
                Some(save) => {
                    let look = if save { c.look.clone() } else { c.original().clone() };
                    if save { crate::sr2_player::save_look(&look); }
                    log::info!("sr2play55 creator: closed ({}) look:\n{}", if save { "saved" } else { "cancelled" }, look.to_text());
                    self.player.set_look(look);
                    self.creator = None; crate::sr2fix57::creator_light_off(renderer); // sr2fix57
                    self.follow.snap();
                    crate::sr2creator58::reset_camera(); // sr2creator58: new game: creator in the ward -> tss01 (TSSP01-01 + doctor)
                    if crate::sr2creator58::on() && let Some(m) = crate::sr2creator58::take_flow_mission() { log::info!("sr2creator58: creator confirmed -> mission {m}"); self.start_mission55(m); }
                }
                None => {
                    if self.player.look() != Some(&c.look) { self.player.set_look(c.look.clone()); }
                    let (dist, h) = c.framing();
                    let f = self.player.facing;
                    let fwd = Vec3::new(-f.sin(), 0., -f.cos());
                    let feet = self.walker.position;
                    if crate::sr2creator58::on() {
                        // sr2creator58: retail store camera focus body/head (pcr01.lua store_set_camera_pos), glides between them
                        let (p, t, fov) = crate::sr2creator58::camera(feet, f, if dist < 1.5 { "head" } else { "body" }, dt);
                        self.camera.pos = p;
                        self.camera.look_at(t);
                        self.camera.fov_y_deg = fov;
                    } else {
                    self.camera.pos = feet + fwd * dist + Vec3::Y * (h + 0.05);
                    self.camera.look_at(feet + Vec3::Y * h);
                    self.camera.rotate(if dist < 1.5 { 14. } else { 16. }, 0.);
                    self.camera.fov_y_deg = 50.;
                    }
                    if crate::sr2creator58::on() && crate::sr2creator58::flow() { crate::sr2creator58::lights(renderer, feet, f); } else { // sr2creator58: + ward lights
                    crate::sr2fix57::creator_light_frame(renderer, feet, f); // sr2fix57: CLIGHT57 retail creator light set
                    }
                    let spin = c.spin;
                    self.player.facing += spin;
                    if !self.player.update_pose90(renderer, feet, dt) { // pose90: creator body = retail stand + previews (no frozen combat stance)
                    self.player.update(renderer, feet, 0., false, 0., dt);
                    }
                    self.player.facing -= spin;
                    if let Some(c) = self.creator.as_ref() { let _ = c; }
                }
            }
            return;
        }
        if self.mode == Sr2Mode::Fly {
            // sr2play55: SR1 fly keys (app.rs SR1 free camera)
            let mut mv = Vec3::ZERO;
            mv.z += axis(KeyCode::KeyW, KeyCode::KeyS) + axis(KeyCode::ArrowUp, KeyCode::ArrowDown);
            mv.x += axis(KeyCode::KeyD, KeyCode::KeyA) + axis(KeyCode::ArrowRight, KeyCode::ArrowLeft);
            if down(KeyCode::Space) || down(KeyCode::KeyE) { mv.y += 1.; }
            if down(KeyCode::ControlLeft) || down(KeyCode::ControlRight) || down(KeyCode::KeyQ) { mv.y -= 1.; }
            let mut speed = self.camera.speed;
            if down(KeyCode::ShiftLeft) || down(KeyCode::ShiftRight) { speed *= 5.; }
            if down(KeyCode::AltLeft) || down(KeyCode::AltRight) { speed *= 0.2; }
            if mv.length_squared() > 0. { self.camera.translate_local(mv.normalize() * speed * dt); }
            self.camera.fov_y_deg = 65.;
            let feet = self.walker.position;
            self.player.update(renderer, feet, 0., false, 0., dt);
        } else {
            crate::sr2_combat::cam_restore76(&mut self.camera); // melee76 FINCAM76: follow camera back (finisher camera override is render-only)
            crate::sr2_follow92::cam_restore92(&mut self.camera); // follow92: QA camera off before the walk input
            let y = self.camera.yaw_deg.to_radians();
            let fwd = Vec3::new(-y.sin(), 0., -y.cos());
            let right = self.camera.right();
            let mut direction = right * (axis(KeyCode::KeyD, KeyCode::KeyA) + axis(KeyCode::ArrowRight, KeyCode::ArrowLeft))
                + fwd * (axis(KeyCode::KeyW, KeyCode::KeyS) + axis(KeyCode::ArrowUp, KeyCode::ArrowDown));
            direction = direction.normalize_or_zero();
            let sprint = down(KeyCode::ShiftLeft) || down(KeyCode::ShiftRight);
            // Alt / Ctrl held = walk (walk clip root speed / jog speed)
            let m67 = crate::sr2_player::move67_on(); // move67
            let walk67 = !sprint && (down(KeyCode::AltLeft) || (down(KeyCode::ControlLeft) && !crate::sr2_combat::grab66_on())); // move67
            if !m67 && !sprint && (down(KeyCode::AltLeft) || (down(KeyCode::ControlLeft) && !crate::sr2_combat::grab66_on())) { // fight66: Ctrl = retail grab, Alt stays walk
                let w = self.player.root_speed(sr_anim::sr2_pose::Sr2PedState::Walk).unwrap_or(1.4);
                direction *= (w / self.walker.config.walk_speed.max(0.1)).min(1.);
            }
            let _q70 = crate::prof70::scope("police.phys"); // perfcpu70
            if let Some(m) = self.mission.as_ref() { let _ = m; crate::sr2_police66::phys67(&self.physics); } // npc67: police LOS raycasts
            drop(_q70); let _q70 = crate::prof70::scope("player.move"); // perfcpu70
            let mut o67: Option<crate::sr2_player::Out67> = None; // move67
            if let Some(w) = out65.walk77.or(out77.walk77 /* traffic77 */) { direction = w; } // jack77: walk to the car door
            let ride62 = out65.ride.or(out77.ride).map(|(f, y)| (f, -y)).or_else(|| self.mission.as_ref().and_then(|m| m.veh62.ride(&m.io.borrow()))); // flow62: player rides a mission vehicle (seat); veh65: drives a mission car // traffic77: or drives a taken traffic car
            if let Some((f, y)) = ride62 { self.walker.teleport(f); self.player.facing = std::f32::consts::PI - y; direction = Vec3::ZERO; crate::sr2_shoot86::ride86(f, self.player.facing + std::f32::consts::PI); /* shoot86: player's combat body rides along */ let c91 = self.veh65.car91(&self.physics).or_else(|| self.traffic77.car91(&self.physics)); crate::sr2_combat::ride91(f, self.player.facing, c91, dt, Some(&self.physics)); /* enter91: fighters keep fighting / chasing while the player rides */ } else {
            crate::sr2_combat::cam76(self.camera.forward()); // melee76: camera aim for melee targeting (AIM76)
            crate::sr2_combat::player_input57(keys, self.walker.position, self.player.facing, &mut direction, dt, Some(&self.physics)); // sr2combat57
            if m67 { // move67: retail start/stop/pivot/crouch/metered sprint drive the walker velocity
                let o = self.player.loco67(&crate::sr2_player::In67 { dir: direction, walk: walk67, sprint, crouch_tap: false, jump: down(KeyCode::Space) && !crate::sr2_combat::player_no_jump74(), grounded: self.walker.grounded, vel: self.walker.velocity }, dt);
                self.walker.config.walk_speed = o.vel.length();
                self.walker.config.accel_ground = 1000.;
                self.walker.update(&self.physics, &MoveInput { direction: o.vel.normalize_or_zero(), run: false, jump: o.jump }, dt);
                o67 = Some(o);
            } else {
            self.walker.update(&self.physics, &MoveInput { direction, run: sprint, jump: down(KeyCode::Space) && !crate::sr2_combat::player_no_jump74() }, dt);
            }
            }
            { let mut f97 = self.walker.position; self.club96.block97(&mut f97); if f97 != self.walker.position { self.walker.position = f97; } } // club97: club actors are solid
            { let r73 = crate::sr2_combat::take_root73(); let f93 = self.player.facing; let fwd93 = Vec3::new(-f93.sin(), 0., -f93.cos()); if crate::sr2_stuck93::on() { crate::sr2_stuck93::after93(&mut self.walker, &self.physics, r73, ride62.is_none(), fwd93, dt); /* stuck93: root motion swept + depenetration */ } else { crate::sr2_stuck93::qa_old93(&mut self.walker, &self.physics, ride62.is_none(), fwd93, dt); if ride62.is_none() && r73.length_squared() > 0. { self.walker.position += r73; } } if let Some(y) = crate::sr2_stuck93::take_yaw93() { self.camera.yaw_deg = y; } } // melee75: ROOT73 player root motion (melee73 hook) // stuck93 (+ QA camera yaw)
            self.push61 = direction; // door61
            if self.walker.position.y < -80. {
                self.walker.teleport(self.spawn);
            }
            let hv = Vec3::new(self.walker.velocity.x, 0., self.walker.velocity.z);
            let speed = hv.length();
            if direction.length_squared() > 1e-4 && !m67 { // move67: Loco67 turns the body
                // turn toward the move direction (GUESSED 12 rad/s, SR1 player feel)
                let want = (-direction.x).atan2(-direction.z);
                let d = (want - self.player.facing + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                self.player.facing += d * (1. - (-12. * dt).exp());
            }
            let feet = self.walker.position;
            drop(_q70); let _q70 = crate::prof70::scope("anim.player"); // perfcpu70
            let veh79 = if ride62.is_some() && out65.ride.is_none() && out77.ride.is_none() { self.mission.as_ref().and_then(|m| { let io = m.io.borrow(); let vn = io.player_veh.clone()?; let v = io.vehicles.get(&vn.to_ascii_lowercase())?; Some((vn, v.kind.clone(), v.yaw, Vec3::new(-v.pos.x, v.pos.y, v.pos.z))) }) } else { None }; // cam79: riding a flow62 vehicle (boat) as a passenger
            if veh79.is_some() && crate::sr2_cam79::face79().is_some() { self.player.facing = self.camera.yaw_deg.to_radians(); } // cam79: retail turn_player_toward_camera (yacht fine aim)
            let riding69 = ride62.is_some(); // esc69: seated / standing in a mission vehicle (tss01 boat deck): idle pose, not the walker's fall / run
            let speed = if riding69 { 0. } else { speed };
            self.player.update(renderer, feet, speed, !self.walker.grounded && !riding69, if riding69 { 0. } else { self.walker.velocity.y }, dt);
            drop(_q70); let _q70 = crate::prof70::scope("camera"); // perfcpu70
            if self.first_person {
                self.camera.pos = feet + Vec3::Y * 1.65;
                self.camera.fov_y_deg = 65.;
            } else {
                let t = crate::camera_follow::FollowTarget { feet, facing: self.player.facing, speed, sprinting: o67.map_or(sprint && speed > 0.5, |o| o.sprinting && speed > 0.5), crouched: o67.is_some_and(|o| o.crouched), ..Default::default() }; // move67: metered sprint / crouch
                self.follow.sr2 = true; // cam67: SR2 retail camera_free submodes
                crate::sr2_cam79::pre79(&mut self.camera, &mut self.follow, veh79.as_ref().map(|x| (x.0.as_str(), x.1.as_str(), x.2, x.3)), feet, dt); // cam79
                self.follow.update(&mut self.camera, t, Some(&self.physics), dt);
                crate::sr2_cam79::post79(&mut self.camera, Some(&self.physics), feet, veh79.as_ref().map(|x| (x.3, x.2)), dt); // cam79: retail vehicle fine-aim camera (yacht)
                if let Some((e, l)) = crate::sr2_combat::qa_camera57() { self.camera.pos = e; self.camera.look_at(l); } // sr2combat57: QA side camera
                crate::sr2_combat::fin_cam76(&mut self.camera, Some(&self.physics), dt); // melee76 FINCAM76: retail finisher camera
            }
        }
        drop(_p70); let _p70 = crate::prof70::scope("door61"); // perfcpu70
        if self.mode == Sr2Mode::Walk { self.veh65.camera(&mut self.camera); } // veh65: chase camera while driving
        if self.mode == Sr2Mode::Walk { self.traffic77.camera(&mut self.camera); } // traffic77: chase camera in a taken traffic car
        if let Some((e, l)) = crate::sr2_jack77::qa_eye91() { self.camera.pos = e; self.camera.look_at(l); } // enter91: QA side eye on the jack77 car (unset = nothing)
        if let Some((e, l)) = crate::sr2_rag91::qa_eye92() { self.camera.pos = e; self.camera.look_at(l); } // rag92: QA eye at the car-hit test spot (STILWATER_RAG92_QA_EYE unset = nothing)
        if let Some((e, l)) = crate::sr2_dup80::qa_eye() { self.camera.pos = e; self.camera.look_at(l); } // dup80: QA fixed eye (STILWATER_DUP80_EYE, unset = nothing)
        if let Some((e, l)) = crate::sr2_flow62::qa_cam79() { self.camera.pos = e; self.camera.look_at(l); } // boat79: QA orbit camera round a mission boat / heli (STILWATER_BOAT79_CAM, unset = nothing)
        if let Some((e, l)) = crate::sr2_npc102::qa_cam() { self.camera.pos = e; self.camera.look_at(l); } // npc102: QA side view of the npc102 QA target (STILWATER_NPC102_QA_CAM, unset = nothing)
        if let Some((e, l)) = crate::sr2_gun102::qa_cam102() { self.camera.pos = e; self.camera.look_at(l); } // gun102: QA side view of the player's shot (STILWATER_GUN102_QA_CAM, unset = nothing)
        if let Some((e, l)) = crate::sr2_police66::qa_cam86c() { self.camera.pos = e; self.camera.look_at(l); } // npc86c: QA side view of an on-foot cop in combat (STILWATER_NPC86_QA_CAM=1/2, unset = nothing)
        if let Some((e, l)) = crate::sr2_shoot86::qa_cam86() { self.camera.pos = e; self.camera.look_at(l); } // aim86b: QA side view of a boat / heli gunner (STILWATER_AIM86_QA_CAM=1, unset = nothing)
        { let walk92 = self.mode == Sr2Mode::Walk && !self.veh65.driving() && !self.traffic77.driving() && self.cutscene.as_ref().is_none_or(|c| !c.playing); let feet92 = self.walker.position; crate::sr2_follow92::cam92(&mut self.camera, feet92, walk92, Some(&self.physics), dt); } // follow92: camera + player footprints (+ QA cam STILWATER_FOLLOW92_QA_CAM)
        if crate::sr2_door61::on() { let io = self.mission.as_ref().map(|m| m.io.clone()); let mut g = io.as_ref().map(|i| i.borrow_mut()); self.door61.frame(renderer, &mut self.physics, self.walker.position, if self.mode == Sr2Mode::Walk { self.push61 } else { Vec3::ZERO }, g.as_deref_mut(), dt); } // door61
        if crate::sr2_door93::on95() && (self.mode != Sr2Mode::Walk || self.veh65.driving() || self.traffic77.driving()) { crate::sr2_door65::set_prompt(0); } // door95: no door prompt in a vehicle / fly mode
        if crate::sr2_door61::on() { crate::sr2_nav65::doors71(&self.door61); } // npc71: door leaves = doorways for npc paths (npc72: was behind the '// door61' comment = never called)
        if self.mode == Sr2Mode::Walk && self.creator.is_none() && self.cutscene.as_ref().is_none_or(|c| !c.playing) && !self.veh65.driving() && !self.traffic77.driving() /* traffic77 */ { let io = self.mission.as_ref().map(|m| m.io.clone()); crate::sr2_gun70::frame70(self.camera.pos, crate::sr2_gun70::ret_dir81(self.camera.forward(), self.camera.fov_y_deg) /* aim81: ray through the drawn reticule */, self.walker.position, keys, io.as_ref(), Some(&self.physics), dt); } // combat70: player gun
        if self.mode == Sr2Mode::Walk && crate::sr2_gun79::on() { let k = crate::sr2_gun79::frame79(self.camera.pos, dt); if k != 0.0 { self.camera.rotate(0., k); } if let Some(m) = self.mission.as_ref() { crate::sr2_gun79::destroyed79(&m.io); if let Some(t) = crate::sr2_crew81::qa_look81().or_else(|| crate::sr2_gun79::qa_aim79(&m.io, self.camera.pos)) /* crew81 QA */ { self.camera.look_at(t); } } } // gun79: gunfire effects, fire loop release, recoil, vehicles destroyed by gunfire
        drop(_p70); let _p70 = crate::prof70::scope("sr2.update"); // perfcpu70
        self.log_t += dt;
        if self.log_t > 1. {
            self.log_t = 0.;
            let p = self.walker.position;
            log::info!("sr2play55: mode {:?} fp {} feet ({:.1} {:.1} {:.1}) grounded {} speed {:.2} state {:?} shot {:?} facing {:.0} cam ({:.1} {:.1} {:.1}) yaw {:.0} pitch {:.0} body {} chunks {}", self.mode, self.first_person, p.x, p.y, p.z, self.walker.grounded, Vec3::new(self.walker.velocity.x, 0., self.walker.velocity.z).length(), self.player.state, self.player.shot_name(), self.player.facing.to_degrees(), self.camera.pos.x, self.camera.pos.y, self.camera.pos.z, self.camera.yaw_deg, self.camera.pitch_deg, self.player.ready(), self.meshes.len());
        }
    }
    /// sr2story55: start an SR2 cutscene (console `cutscene <name>`).
    pub fn play_cutscene(&mut self, name: &str) { self.cutscene = Some(crate::sr2_cutscene::Sr2Cutscene::start(name)); }
    /// gamesel56: player feet (SR2 save).
    pub fn feet55(&self) -> Vec3 { self.walker.position }
    /// trainer184: a loaded car kind on a free spot beside the player.
    pub(crate) fn spawn184(&mut self, name: &str) -> bool { self.traffic77.spawn184(&mut self.physics, self.walker.position, self.player.facing, name) }
    pub(crate) fn physics65(&self) -> &PhysicsWorld { &self.physics } // story65: QA goto pathing (sr2_nav65)
    /// gamesel56: put the player at a saved spot (SR2 save load): stream there, teleport, walk mode.
    pub fn place55(&mut self, renderer: &mut Renderer, feet: Vec3, facing: f32) {
        self.stream_at(renderer, Vec2::new(feet.x, feet.z));
        self.walker.teleport(feet);
        self.player.facing = facing;
        self.camera.yaw_deg = facing.to_degrees();
        self.mode = Sr2Mode::Walk;
        self.follow.snap();
    }

    /// sr2creator58: the prison interiors are not in the city streaming set: install + pin the TSSP01-01 scene chunks (retail xtbl Chunks)
    fn install_ward63(&mut self, renderer: &mut Renderer) {
        for c in ["sr2_intsrmisprison", "sr2_intsrmisprison02", "sr2_chunk140"] { // load63: interiors first
            if !self.meshes.contains_key(c) && !self.failed.contains(c) {
                match self.install(renderer, c) {
                    Ok(()) => log::info!("sr2creator58: ward chunk {c} resident"),
                    Err(e) => { log::warn!("sr2creator58: ward chunk {c}: {e:#}"); self.failed.insert(c.to_owned()); }
                }
            }
            self.pinned.insert(c.to_owned());
        }
        self.physics.sync();
    }

    /// sr2creator58: new game: put the player in the prison ward (retail creator scene) and open the creator there.
    pub fn creator_ward58(&mut self, renderer: &mut Renderer) {
        let (p, facing) = crate::sr2creator58::ward_spot();
        if let Some(h) = std::env::var("STILWATER_SR2_HOUR62").ok().and_then(|v| v.trim().parse::<f32>().ok()) { self.set_hour57(renderer, h); } // coord62b: QA creator hour
        // load63: the city around the ward streams in 1 chunk/frame while the creator is up (was one 3 s frame)
        if load63_on() { self.last_stream = None; self.install_ward63(renderer); self.warm63 = true; } else {
        self.stream_at(renderer, Vec2::new(p.x, p.z));
        self.install_ward63(renderer);
        }
        let feet = self.physics.raycast_static(p + Vec3::Y * 1.5, Vec3::NEG_Y, 6.).map_or(p, |h| h.point + Vec3::Y * 0.08);
        if self.mode == Sr2Mode::Fly { self.key(KeyCode::KeyV); }
        self.walker.teleport(feet);
        self.player.facing = facing;
        self.camera.yaw_deg = facing.to_degrees();
        self.mode = Sr2Mode::Walk;
        self.follow.snap();
        crate::sr2creator58::set_flow(true);
        crate::sr2creator58::reset_camera();
        log::info!("sr2creator58: creator in the prison ward: feet {feet:?} facing {:.0} deg", facing.to_degrees());
        self.key(KeyCode::F2);
    }

    /// sr2fix57: SAVE57 set the SR2 time of day (save load).
    pub fn set_hour57(&mut self, renderer: &mut Renderer, hour: f32) {
        crate::sr2_sfx61::hour62(hour); // sound62: ambience ToD windows
        let tod = self.city.tod.sample(hour.rem_euclid(24.0));
        renderer.lighting.tod = tod;
        renderer.lighting.fog_start = tod.fog_start_d;
        renderer.lighting.fog_end = tod.fog_end_d;
        sky84_fog(renderer); // sky84
    }
    /// sr2story55: start an SR2 mission script (tss01).
    pub fn start_mission55(&mut self, name: &str) {
        match crate::sr2_mission::Sr2Mission::start(name) {
            Ok(m) => self.mission = Some(m),
            Err(e) => log::error!("sr2story55: mission {name}: {e:#}"),
        }
    }

    /// sr2story55: run the mission script and apply what it asked for (cutscene, teleport).
    fn mission_frame55(&mut self, renderer: &mut Renderer, dt: f32) {
        let Some(m) = self.mission.as_mut() else { return };
        crate::sr2_mission::set_player_car102(self.traffic77.driving() || self.veh65.driving()); // obj102: character_is_in_vehicle(player) = any car
        let run = self.cutscene.is_none() || self.cutscene.as_ref().is_some_and(|c| c.playing || c.done);
        // obj102 FLY102: in fly mode (V) the walker stays where the player took off, so mission triggers / distances never saw the
        // player move until he landed (user log 15:26-15:27: gpsfix / courthouse only fired after V). Mission player = the ground
        // under the fly camera = where V lands him. =0 old (STILWATER_OBJ102=0).
        let feet102 = if crate::sr2_mission::obj102_on() && self.mode == Sr2Mode::Fly { self.physics.raycast_static(self.camera.pos, Vec3::NEG_Y, 400.).map_or(self.walker.position, |h| h.point + Vec3::Y * 0.08) } else { self.walker.position };
        m.frame(renderer, feet102, run, dt);
        let _p70 = crate::prof70::scope("nav65"); // perfcpu70
        crate::sr2_nav65::frame65(m, &self.physics, crate::sr2_hud59::world_dt67(dt)); // ui67: frozen behind a blocking prompt // story65 NAV65: npc move_to around walls / through doors
        drop(_p70); // perfcpu70
        let mio = m.io.clone();
        let (cs, tp, running, after) = {
            let mut io = mio.borrow_mut();
            (io.cutscene.take(), io.teleport.take(), io.cutscene_running, io.cutscene_teleport.clone())
        };
        if crate::sr2light62::on() && let Some(h) = mio.borrow_mut().tod.take() { self.set_hour57(renderer, h); log::info!("light62: mission set_time_of_day {h:.2} applied"); } // light62
        if crate::sr2light62::on() { crate::sr2light62::set_covered(self.physics.raycast_static(self.walker.position + Vec3::Y * 1.9, Vec3::Y, 40.).is_some()); } // light62: roof over the player
        if let Some(c) = cs { self.play_cutscene(&c); }
        if running && self.cutscene.is_none() {
            // cutscene over: retail cutscene_play teleports the player to the first teleport nav
            let mut io = mio.borrow_mut();
            io.cutscene_running = false;
            if let Some(n) = after { let t = io.navs.get(&n.to_ascii_lowercase()).copied(); io.teleport = t; log::info!("sr2story55: after cutscene teleport {n} -> {t:?}"); }
        }
        if let Some((p, yaw)) = tp {
            let e = Vec3::new(-p.x, p.y, p.z);
            self.stream_at(renderer, Vec2::new(e.x, e.z));
            let feet = self.physics.raycast_static(e + Vec3::Y * 1.5, Vec3::NEG_Y, 6.).map_or(e, |h| h.point + Vec3::Y * 0.08);
            self.walker.teleport(feet);
            self.player.facing = yaw; // GUESSED: cts yaw (rad) -> facing (0 = engine -Z)
            self.camera.yaw_deg = yaw.to_degrees();
            self.follow.snap();
            self.mode = Sr2Mode::Walk;
            log::info!("sr2story55: mission teleport game {p:?} -> feet {feet:?} yaw {:.0}", yaw.to_degrees());
        }
    }

    /// sr2story55: cutscene frame (keeps its chunks resident, drives the camera). True = cutscene owns the frame.
    fn cutscene_frame55(&mut self, renderer: &mut Renderer, dt: f32) -> bool {
        let Some(cs) = self.cutscene.as_mut() else { return false };
        if cs.done {
            log::info!("sr2story55: cutscene {} finished", cs.name);
            self.cutscene = None;
            if self.cs_near85.take().is_some() { self.last_stream = None; } // sky85: back to the normal radius
            // sr2story55: hidden level objects come back; the scene's chunks stay resident (pinned) for the mission
            self.hidden55.clear();
            for (c, n) in std::mem::take(&mut self.applied55) {
                if n > 0 {
                    self.meshes.remove(&c);
                    self.physics.remove_static(&c);
                    if let Err(e) = self.install(renderer, &c) { log::warn!("sr2story55: {c}: {e:#}"); }
                }
            }
            self.physics.sync();
            sr_render::set_view_up(None);
            return false;
        }
        let mut ready = true;
        let (chunks, focus) = (cs.chunks(), cs.focus()); // sr2play55: borrow fix (E0499, cs held across self.install)
        let hides = if cs.playing || cs.hides_ready() { cs.hidden_instances() } else { HashMap::new() }; // sr2story55: Level Object Hide
        self.hidden55 = hides;
        for c in &chunks {
            let want = self.hidden55.get(c).map_or(0, |h| h.len());
            if self.meshes.contains_key(c) && self.applied55.get(c).copied().unwrap_or(0) != want {
                self.meshes.remove(c);
                self.physics.remove_static(c);
            }
        }
        if chunks.is_empty() { ready = false; }
        for c in chunks {
            if self.failed.contains(&c) { continue; }
            if !self.meshes.contains_key(&c) {
                match self.install(renderer, &c) {
                    Ok(()) => { let n = self.hidden55.get(&c).map_or(0, |h| h.len()); self.applied55.insert(c.clone(), n); log::info!("sr2story55: cutscene chunk {c} resident ({n} instances hidden)"); self.physics.sync(); }
                    Err(e) => { log::warn!("sr2story55: cutscene chunk {c}: {e:#}"); self.failed.insert(c.clone()); continue; }
                }
            }
            self.pinned.insert(c);
        }
        let r85 = crate::sr2_sky85::cs_near85(); if self.cs_near85 != r85 { self.cs_near85 = r85; self.last_stream = None; } // sky85: wider full-detail ring around the scene
        if crate::sr2_stream86::on() { // stream86: workers keep running in cutscenes; the cutscene ring past the normal near radius streams async (was one 3.6 s sync frame)
            self.poll86(renderer);
            if let Some(f) = focus { self.stream_at(renderer, Vec2::new(f.x, f.z)); } // (sync only within STREAM86_TPSYNC)
        } else
        if let Some(f) = focus { self.stream_at(renderer, Vec2::new(f.x, f.z)); }
        let cs = self.cutscene.as_mut().unwrap();
        cs.update(renderer, ready, dt);
        cs.apply_camera(&mut self.camera);
        cs.qa_cam82(&mut self.camera); // cutboat82: QA-only orbit cam (STILWATER_CUTBOAT82_CAM)
        true
    }

    /// sr2play55: key press in SR2 mode (V / F1 walk <-> fly, C first/third person, P log position). True = used.
    pub fn key(&mut self, code: KeyCode) -> bool {
        if let Some(c) = self.creator.as_mut() { return c.key(code); }
        if crate::sr2_store89::open89() { return crate::sr2_store89::key89(code); } // store89: retail store screen takes every key
        if self.hud60.key(code) { return true; } // dialog61: retail dialog_box open
        if crate::sr2_hud59::modal67() { return true; } // ui67: blocking prompt up = every other key swallowed (retail all_unassigned)
        if crate::sr2_map64::key(code) { return true; } // map64: M = retail SR2 pause map (modal while open)
        if code == KeyCode::Space && let Some(c) = self.cutscene.as_mut() && c.skip64() { return true; } // story64 CSKIP64: skip the cutscene
        if matches!(code, KeyCode::KeyE | KeyCode::KeyF) && self.mode == Sr2Mode::Walk && !self.veh65.driving() && !self.traffic77.driving() && crate::sr2_door93::on95() && crate::sr2_door65::prompt_on() && self.door61.interact63(self.walker.position) { return true; } // door95: the door prompt on screen wins the key over the store counter (never both)
        if crate::sr2_shop87::key87(code) { return true; } // shop87: retail store counters
        if crate::sr2_store67::key67(code, self.mission.as_ref()) { return true; } // next67: store (E at a cashier)
        if let Some(m) = self.mission.as_mut() && m.key(code) { return true; } // sr2mission57: choice dialog
        match code {
            KeyCode::F2 => {
                // sr2play55: open the SR2 creator (walk mode, player on the ground)
                if self.mode == Sr2Mode::Fly { self.key(KeyCode::KeyV); }
                let look = self.player.look().cloned().unwrap_or_else(crate::sr2_player::Sr2Look::default_male);
                self.creator = Some(crate::sr2_creator::Sr2Creator::open(look));
                true
            }
            KeyCode::F1 => { crate::fps70::request_cycle(); true } // settings70: F1 = FPS overlay Off -> FPS -> Detailed (V = walk / fly)
            KeyCode::KeyV => { // settings70: was V | F1
                if self.mode == Sr2Mode::Walk {
                    self.mode = Sr2Mode::Fly;
                } else {
                    // land the player under the camera (ground within 400 m), else where he was
                    if let Some(h) = self.physics.raycast_static(self.camera.pos, Vec3::NEG_Y, 400.) {
                        self.walker.teleport(h.point + Vec3::Y * 0.08);
                    }
                    self.player.facing = self.camera.yaw_deg.to_radians();
                    self.follow.snap();
                    self.mode = Sr2Mode::Walk;
                }
                log::info!("sr2play55: mode -> {:?}", self.mode);
                true
            }
            KeyCode::KeyF if self.mode == Sr2Mode::Walk && !self.veh65.driving() && self.traffic77.key(KeyCode::KeyF, self.walker.position) => true, // traffic77: take a traffic / parked car, get out
            KeyCode::KeyF if self.mode == Sr2Mode::Walk && self.veh65.key(KeyCode::KeyF, self.walker.position) => true, // veh65: get in / out of a mission car
            KeyCode::KeyE if self.mode == Sr2Mode::Walk && crate::sr2_buddy86::revive_key86(self.walker.position) => true, // buddy86d: revive the downed follower (Carlos)
            KeyCode::KeyE | KeyCode::KeyF if self.mode == Sr2Mode::Walk && self.door61.interact63(self.walker.position) => true, // door63: use the nearest door
            KeyCode::KeyC if self.mode == Sr2Mode::Walk && crate::sr2_player::move67_on() => { self.player.crouch_tap67 = true; true } // move67: retail PC C = Crouch Toggle
            KeyCode::KeyC if self.mode == Sr2Mode::Walk => {
                self.first_person = !self.first_person;
                self.follow.snap();
                true
            }
            KeyCode::Period | KeyCode::Comma if crate::sr2_radio181::key181(code == KeyCode::Period) => true, // radio181: next / previous station
            KeyCode::KeyP => {
                let c = &self.camera;
                log::info!("sr2play55: camera STILWATER_SR2_POS='{:.1} {:.1} {:.1}' STILWATER_SR2_LOOK='{:.1} {:.1}' feet {:?}", c.pos.x, c.pos.y, c.pos.z, c.yaw_deg, c.pitch_deg, self.walker.position);
                true
            }
            _ => false,
        }
    }
    /// sr2play55: mouse wheel = fly speed (as SR1 free camera).
    pub fn wheel(&mut self, steps: f32) {
        if crate::sr2_map64::wheel98(steps) { return; } // map98: wheel zooms the open SR2 map
        if self.mode == Sr2Mode::Fly { self.camera.speed = (self.camera.speed * 1.25f32.powf(steps)).clamp(0.5, 2000.); }
        if self.mode == Sr2Mode::Walk { crate::sr2_weap75::wheel75(steps); } // gun75: weapon cycle (WEAP75)
    }
    /// sr2play55: mouse degrees per pixel (SR1: follow camera in walk mode, free camera value in fly).
    pub fn mouse_k(&self, fly_k: f32) -> f32 {
        if self.mode == Sr2Mode::Walk && !self.first_person { crate::camera_follow::MOUSE_DEG_PER_PIXEL } else { fly_k }
    }
    /// sr2play55: the SR2 player body (not drawn in first person).
    /// sr2play55: SR2 UI overlay (creator panel).
    pub fn draw_ui(&self, out: &mut Vec<sr_ui::UiQuad>, font: &sr_ui::FontAtlas, w: f32, h: f32) {
        if crate::sr2_store89::open89() { crate::sr2_store89::draw89(out, w, h); return; } // store89: retail store screen (menu_base), no HUD
        if let Some(c) = &self.creator { c.draw(out, font, w, h, self.player.building()); }
        let retail = self.creator.is_none() && self.hud60.on_now(); // sr2hud60: retail HUD replaces our debug overlays
        if let Some(cs) = &self.cutscene { if retail && cs.playing { crate::sr2_hud59::letterbox60(out, w, h); } else { cs.draw_ui(out, font, w, h); } } // sr2story55 (sr2hud60: subtitles via hud_msg)
        let n71 = out.len(); // settings71: Show HUD off hides everything from here to the HUD (not the creator / cutscene / store)
        if !retail && self.cutscene.is_none() && self.creator.is_none() { crate::sr2_combat::draw_ui57(out, font, w, h); } // sr2combat57
        if self.creator.is_none() && self.cutscene.as_ref().is_none_or(|c| !c.playing) { let n71 = out.len(); crate::sr2_gun70::draw70(out, font, w, h); crate::tweak70::reticle_post(out, n71, w, h); } // combat70: reticle + ammo // settings71: reticle rows
        if self.cutscene.is_none() && let Some(m) = &self.mission { m.draw_ui(out, font, w, h, &self.camera); } // sr2story55 help text, sr2mission57 HUD
        if self.cutscene.is_none() && self.creator.is_none() && self.mission.is_none() { crate::sr2_story64::draw64(out, font, w, h, &self.camera); } // story64: mission start markers
        if retail { let n70 = out.len(); self.hud60.draw(out, w, h); crate::tweak70::hud_post(out, n70, w, h); } // sr2hud60 // settings70: Show HUD / opacity / scale
        if self.creator.is_none() && !crate::tweak70::hud_on71() { out.truncate(n71); } // settings71
        crate::sr2_store67::draw67(out, font, w, h); // next67
        crate::sr2_shop87::draw87(out, font, w, h); // shop87
    }
    pub fn instances(&self) -> Vec<sr_render::EntityInstance<'_>> {
        let mut v = Vec::new();
        if let Some(cs) = self.cutscene.as_ref() && cs.playing { cs.push(&mut v); return v; } // sr2story55
        if let Some(m) = self.mission.as_ref() { m.npcs.push(&mut v); } // sr2story55: mission characters
        self.clerk89.push(&mut v); // clerk89: store clerks
        self.club96.push(&mut v); // club96: interior action-node actors
        self.life101.push(&mut v, self.camera.pos); // life101: outdoor action-node actors (dens101)
        self.grab89.push(&mut v); // grab89: street peds
        if let Some(m) = self.mission.as_ref() { m.veh62.push(&m.io.borrow(), &mut v); } // flow62: mission vehicles
        self.veh65.push(&self.physics, &mut v); // veh65: mission physics cars
        self.traffic77.push(&self.physics, &mut v); // traffic77
        if (self.veh65.hide_player() /* jack77 */ || self.traffic77.hide_player() /* traffic77 */) && self.creator.is_none() {} else if self.creator.is_some() || !(self.mode == Sr2Mode::Walk && (self.first_person || crate::sr2_flow61::hide_player61(self.camera.pos, self.walker.position))) { self.player.push(&mut v); } // flow61: camera inside the head -> player hidden
        v
    }
    pub fn meshes(&self) -> impl Iterator<Item = &GpuMesh> {
        let world = (crate::sr2_coll78::show() != 2).then(|| self.meshes.values().chain(self.door61.meshes(&self.hidden55))).into_iter().flatten(); // door61 // coll78: SHOW=2 collision only
        world.chain(self.coll78.values()) // coll78
    }
}

/// docks77: streams each near district's retail `<stem>_props` chunk (tss01 docks: sr2_chunk140_props). STILWATER_DOCKS77=0 old.
fn docks77_on() -> bool { crate::sr2_chunk::docks77_on() }

#[cfg(test)]
mod tests {
    use super::*;
    /// court101: full decode vs the gameplay skip set (door61 leaves 405..413 + 449): triangle sanity per decode.
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn court101_skip() -> Result<()> {
        let city = City::open()?;
        let stem = "sr2_intdtmiscourt";
        let gameplay: HashSet<usize> = (405..=413).chain([449]).collect();
        for (label, skip) in [("full", HashSet::new()), ("gameplay", gameplay)] {
            let c = if skip.is_empty() { city.mesh(stem)? } else { city.mesh_skip(stem, &skip)? };
            let m = &c.mesh;
            let p = |i: u32| Vec3::from(m.positions[i as usize]);
            let (mut degen, mut long, mut total) = (0usize, 0usize, 0usize);
            let mut per_draw = Vec::new();
            for d in &m.draws {
                let r = &m.indices[d.first_index as usize..(d.first_index + d.index_count) as usize];
                let (mut dg, mut lg) = (0, 0);
                for t in r.chunks_exact(3) {
                    let (a, b, cc) = (p(t[0]), p(t[1]), p(t[2]));
                    let area = (b - a).cross(cc - a).length();
                    let e = (b - a).length().max((cc - b).length()).max((a - cc).length());
                    if area < 1e-8 { dg += 1; }
                    if e > 40.0 { lg += 1; }
                }
                let n = r.len() / 3;
                total += n; degen += dg; long += lg;
                per_draw.push((d.first_index, n, dg, lg, format!("{:?}", d.kind), d.texture.clone().unwrap_or_default()));
            }
            println!("court101 {label}: verts {} tris {} draws {} | tri refs {total} degenerate {degen} long(>40m) {long}", m.positions.len(), m.indices.len() / 3, m.draws.len());
            for (f, n, dg, lg, k, t) in per_draw.iter().filter(|x| x.2 * 2 > x.1 || x.3 > 0).take(40) { println!("court101 {label}   bad draw first {f} tris {n} degen {dg} long {lg} {k} {t}"); }
            println!("court101 {label}: bad draws {} of {}", per_draw.iter().filter(|x| x.2 * 2 > x.1 || x.3 > 0).count(), per_draw.len());
        }
        Ok(())
    }
    /// court101: who references the courthouse lobby chunk (city chunk table, mission / cutscene scripts, tables).
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn court101_refs() -> Result<()> {
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().context("no SR2 install")?;
        if let Some(d) = inst.read("sr2_city.city_pc") { for k in ["intdtmiscourt_lbby", "intdtmiscourt", "chunk136_cs"] { let n = d.windows(k.len()).filter(|w| w.eq_ignore_ascii_case(k.as_bytes())).count(); println!("court101 city_pc {k}: {n} hits"); } }
        let mut names: Vec<String> = Vec::new();
        for v in &inst.vpps { for e in &v.entries { let n = e.name.to_ascii_lowercase(); if [".cts", ".xtbl", ".lua", ".csc", ".asm_pc", ".vint_doc", ".txt"].iter().any(|x| n.ends_with(x)) && !names.contains(&n) { names.push(n); } } }
        println!("court101 scanning {} script/table files", names.len());
        for n in &names {
            let Some(d) = inst.read(n) else { continue };
            for k in ["intdtmiscourt_lbby", "dtmiscourt_lbby", "_lbby"] {
                let mut i = 0; let mut shown = 0;
                while let Some(p) = d[i..].windows(k.len()).position(|w| w.eq_ignore_ascii_case(k.as_bytes())) {
                    let at = i + p; let a = at.saturating_sub(80); let b = (at + 80).min(d.len());
                    if shown < 3 { println!("court101 ref {n} [{k}] ...{}...", String::from_utf8_lossy(&d[a..b]).replace(['\r', '\n'], " ")); }
                    shown += 1; i = at + k.len();
                }
                if shown > 0 { println!("court101 ref {n} [{k}] total {shown}"); break; }
            }
        }
        Ok(())
    }
    /// court101: archive chunks near the courthouse (name hints + _al district bounds around it).
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn court101_list() -> Result<()> {
        let city = City::open()?;
        for a in &city.archives { for e in &a.entries { let n = e.name.to_ascii_lowercase(); if n.ends_with(".chunk_pc") && (n.contains("court") || n.contains("dtmis") || n.contains("_int") || n.starts_with("sr2_int") || (n.starts_with("sr2_chunk") && n.matches('_').count() >= 2 && !n.contains("_al."))) { println!("court101 entry {}", e.name); } } }
        for d in &city.districts { if d.min.x - 50.0 <= 606.0 && 606.0 <= d.max.x + 50.0 && d.min.y - 50.0 <= -925.0 && -925.0 <= d.max.y + 50.0 { println!("court101 district {} {:?}..{:?}", d.stem, d.min, d.max); } }
        Ok(())
    }
    /// court101: vertical ray heights through the render mesh vs the collision mesh (player under the visible floor?).
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn court101_ray() -> Result<()> {
        let city = City::open()?;
        let skip: HashSet<usize> = (405..=413).chain([449]).collect();
        for (stem, c) in [("court", city.mesh_skip("sr2_intdtmiscourt", &skip)?), ("lbby", city.mesh("sr2_intdtmiscourt_lbby")?)] {
        let (a, b) = c.mesh.positions.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(Vec3::from(*p)), b.max(Vec3::from(*p))));
        println!("court101 {stem}: verts {} tris {} bbox {a:.1}..{b:.1} coll tris {}", c.mesh.positions.len(), c.mesh.indices.len() / 3, c.collision_triangles.len());
        let hits = |verts: &dyn Fn(usize) -> Vec3, tris: &mut dyn Iterator<Item = [usize; 3]>, x: f32, z: f32| -> Vec<f32> {
            let mut ys = Vec::new();
            for t in tris {
                let (a, b, cc) = (verts(t[0]), verts(t[1]), verts(t[2]));
                let d = (b.x - a.x) * (cc.z - a.z) - (cc.x - a.x) * (b.z - a.z);
                if d.abs() < 1e-9 { continue; }
                let u = ((x - a.x) * (cc.z - a.z) - (cc.x - a.x) * (z - a.z)) / d;
                let v = ((b.x - a.x) * (z - a.z) - (x - a.x) * (b.z - a.z)) / d;
                if u >= 0.0 && v >= 0.0 && u + v <= 1.0 { ys.push(a.y + u * (b.y - a.y) + v * (cc.y - a.y)); }
            }
            ys.sort_by(f32::total_cmp); ys.dedup_by(|a, b| (*a - *b).abs() < 0.05); ys
        };
        let rp = |i: usize| Vec3::from(c.mesh.positions[i]);
        let cp = |i: usize| Vec3::from(c.collision_vertices[i]);
        for (x, z) in [(606.0f32, -925.0f32), (611.0, -910.0), (632.8, -933.0), (600.0, -940.0), (590.0, -915.0), (625.0, -905.0), (580.0, -930.0)] {
            let r = hits(&rp, &mut c.mesh.indices.chunks_exact(3).map(|t| [t[0] as usize, t[1] as usize, t[2] as usize]), x, z);
            let k = hits(&cp, &mut c.collision_triangles.iter().map(|t| [t[0] as usize, t[1] as usize, t[2] as usize]), x, z);
            println!("court101 {stem} ray ({x}, {z}): render y {:.2?} | coll y {:.2?}", r, k);
        }
        }
        Ok(())
    }
    /// court101: per-instance decode of the courthouse interior (find the instance that breaks the gameplay mesh).
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn court101_inst() -> Result<()> {
        let city = City::open()?;
        let stem = "sr2_intdtmiscourt";
        let cpu = city.read(&format!("{stem}.chunk_pc"))?;
        let gpu = city.read(&format!("{stem}.g_chunk_pc"))?;
        let (mut n, mut empty) = (0, 0);
        for i in 0..3000usize {
            let only: HashSet<usize> = [i].into_iter().collect();
            let c = match crate::sr2_chunk::decode_only(&cpu, &gpu, stem, &only) { Ok(c) => c, Err(e) => { println!("court101 inst {i} err {e:#}"); continue; } };
            if c.mesh.indices.is_empty() { empty += 1; if empty > 200 { break; } continue; }
            empty = 0; n += 1;
            let (a, b) = c.mesh.positions.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(Vec3::from(*p)), b.max(Vec3::from(*p))));
            let mut kinds: Vec<String> = c.mesh.draws.iter().map(|d| format!("{:?}:{}:{}", d.kind, d.index_count / 3, d.texture.as_deref().unwrap_or("-").split('@').next().unwrap_or(""))).collect();
            kinds.truncate(6);
            println!("court101 inst {i} verts {} tris {} bbox {a:.1}..{b:.1} draws {kinds:?}", c.mesh.positions.len(), c.mesh.indices.len() / 3);
        }
        println!("court101 instances with geometry: {n}");
        Ok(())
    }
    /// court100: render mesh vs collision bounds of an interior chunk (courthouse interior invisible in tss02).
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn court100_probe() -> Result<()> {
        let city = City::open()?;
        for stem in ["sr2_intdtmiscourt", "sr2_intsrmisprison"] {
            let c = city.mesh(stem)?;
            let bb = |v: &[[f32; 3]]| v.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), p| (a.min(Vec3::from(*p)), b.max(Vec3::from(*p))));
            let (ra, rb) = bb(&c.mesh.positions);
            let (ca, cb) = bb(&c.collision_vertices);
            println!("court100 {stem} render verts {} tris {} draws {} bbox {ra:.1}..{rb:.1} | coll verts {} tris {} bbox {ca:.1}..{cb:.1}", c.mesh.positions.len(), c.mesh.indices.len() / 3, c.mesh.draws.len(), c.collision_vertices.len(), c.collision_triangles.len());
            let mut kinds: HashMap<String, (usize, usize)> = HashMap::new();
            for d in &c.mesh.draws { let e = kinds.entry(format!("{:?}", d.kind)).or_default(); e.0 += 1; e.1 += d.index_count as usize / 3; }
            println!("court100 {stem} kinds {kinds:?}");
            let bad = |v: &[[f32; 3]]| v.iter().filter(|p| !p.iter().all(|x| x.is_finite())).count();
            let big = c.mesh.positions.iter().filter(|p| p.iter().any(|x| x.abs() > 1.0e5)).count();
            let badn = c.mesh.normals.iter().filter(|p| !p.iter().all(|x| x.is_finite()) || (p[0]*p[0]+p[1]*p[1]+p[2]*p[2]) < 1e-12).count();
            let baduv = c.mesh.uvs.iter().chain(c.mesh.uvs1.iter()).chain(c.mesh.uvs2.iter()).filter(|p| !p.iter().all(|x| x.is_finite()) || p.iter().any(|x| x.abs() > 1.0e6)).count();
            let oob = c.mesh.indices.iter().filter(|&&i| i as usize >= c.mesh.positions.len()).count();
            println!("court100 {stem} nonfinite pos {} big pos {big} bad normals {badn} bad uvs {baduv} oob idx {oob} | lens pos {} nrm {} uv {} uv1 {} uv2 {}", bad(&c.mesh.positions), c.mesh.positions.len(), c.mesh.normals.len(), c.mesh.uvs.len(), c.mesh.uvs1.len(), c.mesh.uvs2.len());
            let lobby = Vec3::new(611.0, 20.0, -910.0);
            let mut near: Vec<_> = c.mesh.draws.iter().filter_map(|d| d.bounds.map(|(a, b)| (d, Vec3::from(a), Vec3::from(b)))).filter(|(_, a, b)| lobby.cmpge(*a - 8.0).all() && lobby.cmple(*b + 8.0).all()).collect();
            near.truncate(25);
            for (d, a, b) in near { println!("court100 {stem} draw near lobby {:?} tris {} tex {:?} alpha {:?} {a:.1}..{b:.1}", d.kind, d.index_count / 3, d.texture, d.alpha); }
        }
        Ok(())
    }
    /// c65d: walk a capsule straight through every prison door (both ways) with the collision the game builds
    /// (static chunk collision or render mesh + col65 props + door61 leaf colliders). Prints which doors let you through.
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn c65d_door_sweep() -> Result<()> {
        let city = City::open()?;
        for stem in ["sr2_intsrmisprison", "sr2_intsrmisprison02"] {
            let (cpu, gpu) = (city.read(&format!("{stem}.chunk_pc"))?, city.read(&format!("{stem}.g_chunk_pc"))?);
            let ipos = crate::sr2_cutscene::chunk_instance_positions(&cpu);
            let recs = crate::sr2_door61::door_records(&cpu);
            let mut leaves = Vec::new();
            let mut skip = HashSet::new();
            for (name, idx, lo, hi, _fl) in &recs {
                let size = *hi - *lo;
                let diag = (size.x * size.x + size.z * size.z).sqrt();
                let Some(&org) = ipos.get(*idx) else { continue };
                let inbox = org.cmpge(*lo - 0.25).all() && org.cmple(*hi + 0.25).all();
                if inbox && (1.9..2.7).contains(&size.y) && (0.8..1.7).contains(&diag) {
                    let only: HashSet<usize> = [*idx].into_iter().collect();
                    if let Ok(c) = crate::sr2_chunk::decode_only(&cpu, &gpu, stem, &only) && !c.mesh.indices.is_empty() && c.mesh.indices.len() / 3 <= 4000 {
                        skip.insert(*idx);
                        let (mut a, mut b) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                        for q in &c.mesh.positions { a = a.min(Vec3::from(*q)); b = b.max(Vec3::from(*q)); }
                        println!("c65d mesh {stem} {name} usable {} tris {} mesh_aabb {a:.2}..{b:.2} rec {:.2}..{:.2}", crate::sr2_door65::usable(*_fl), c.mesh.indices.len() / 3, Vec3::new(-hi.x, lo.y, lo.z), Vec3::new(-lo.x, hi.y, hi.z));
                        leaves.push((name.clone(), c.mesh.positions.clone(), c.mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect::<Vec<_>>()));
                    }
                }
            }
            let chunk = city.mesh_skip(stem, &skip)?;
            let mut phys = PhysicsWorld::new();
            let mode;
            if !chunk.collision_triangles.is_empty() {
                let (v, t) = if crate::sr2_col65::on() { crate::sr2_col65::add_props(stem, Some(&cpu), &skip, &chunk.collision_vertices, &chunk.collision_triangles) } else { (chunk.collision_vertices.clone(), chunk.collision_triangles.clone()) };
                phys.add_static_mesh(stem, &v, &t)?; mode = "static collision + col65";
            } else {
                let tris: Vec<[u32; 3]> = chunk.mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
                phys.add_static_mesh(stem, &chunk.mesh.positions, &tris)?; mode = "render mesh";
            }
            for (n, p, t) in &leaves { phys.add_static_mesh(&format!("leaf:{n}"), p, t)?; }
            phys.sync();
            println!("c65d {stem}: collider = {mode}, {} door records, {} leaves", recs.len(), leaves.len());
            for (name, idx, lo, hi, fl) in &recs {
                let (elo, ehi) = (Vec3::new(-hi.x, lo.y, lo.z), Vec3::new(-lo.x, hi.y, hi.z));
                let c = (elo + ehi) * 0.5;
                let sz = ehi - elo;
                let n = if sz.x < sz.z { Vec3::X } else { Vec3::Z };
                let mut res = Vec::new();
                for dir in [n, -n] {
                    let mut ch = Character::new(Vec3::new(c.x, elo.y + 0.1, c.z) - dir * 1.2, Default::default());
                    for _ in 0..150 { ch.update(&phys, &MoveInput { direction: dir, run: false, jump: false }, 1.0 / 60.0); }
                    let d = ch.position - Vec3::new(c.x, ch.position.y, c.z);
                    let (along, lat) = (d.dot(dir), d.reject_from(dir).length());
                    let dy = ch.position.y - (elo.y + 0.1);
                    let floor = phys.raycast(Vec3::new(c.x, elo.y + 0.5, c.z) - dir * 1.2, Vec3::NEG_Y, 3.0).map(|h| h.distance);
                    res.push(if along > 0.4 && lat < 0.8 { format!("THROUGH({along:.1} dy {dy:.1} floor {floor:?})") } else { format!("blocked({along:.1} dy {dy:.1})") });
                }
                println!("c65d {stem} {name} inst {idx} leaf {} flags {fl:08x} usable {} size {sz:.2} -> {} / {}", skip.contains(idx), crate::sr2_door65::usable(*fl), res[0], res[1]);
            }
        }
        Ok(())
    }
    /// water78: v3 - shader names of the docks water-ish materials (crc -> fxo name).
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn water78_probe3() -> Result<()> {
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().context("no install")?;
        let want = [0x7d03d175u32, 0xddc71dca, 0x871acee4, 0xb323b536];
        for v in &inst.vpps { for e in &v.entries { let n = e.name.to_ascii_lowercase(); if let Some(st) = n.strip_suffix(".fxo_pc") { let c = sr_hash::volition_crc(st.as_bytes()); if want.contains(&c) { println!("water78s {c:08x} = {st}"); } } } }
        let city = City::open()?;
        for stem in ["sr2_chunk128", "sr2_chunk140"] {
            let c = city.mesh(stem)?;
            for d in &c.mesh.draws {
                let t = format!("{:?}", d.texture);
                if !(t.contains("wave_killer") || t.contains("water_decal")) { continue; }
                let r = d.first_index as usize..(d.first_index + d.index_count) as usize;
                for (k, tr) in c.mesh.indices[r].chunks_exact(3).enumerate() {
                    let p: Vec<String> = tr.iter().map(|i| { let v = c.mesh.positions[*i as usize]; let uv = c.mesh.uvs.get(*i as usize).copied().unwrap_or([0.0; 2]); format!("({:.0} {:.1} {:.0} uv {:.2} {:.2})", v[0], v[1], v[2], uv[0], uv[1]) }).collect();
                    println!("water78t {stem} {t} {:?} tri {k} {}", d.kind, p.join(" "));
                }
            }
        }
        Ok(())
    }
    /// water78: v2 - dump the retail water fxo files (constant names), top render surface over the docks water, kelp-like draws.
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn water78_probe2() -> Result<()> {
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().context("no install")?;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out/s78/water78");
        let _ = std::fs::create_dir_all(&dir);
        for f in ["bb-water1_s.fxo_pc", "sr2-water3_s.fxo_pc", "water_simulation_composite.fxo_pc", "water_normal_map_composite.fxo_pc", "water_normal_map_gen.fxo_pc"] {
            match inst.read(f) { Some(b) => { println!("water78x {f} {} bytes", b.len()); let _ = std::fs::write(dir.join(format!("{f}.bin")), &b); } None => println!("water78x {f} missing") }
        }
        let city = City::open()?;
        let mut meshes = Vec::new();
        for stem in ["sr2_chunk140", "sr2_chunk140_props", "sr2_chunk128", "sr2_chunk139", "sr2_chunk140_al"] { if let Ok(m) = city.mesh(stem) { meshes.push((stem, m)); } }
        for (stem, c) in &meshes {
            for d in &c.mesh.draws {
                let t = format!("{:?}", d.texture).to_ascii_lowercase();
                if !["kelp", "weed", "reed", "grass", "plant", "wave", "foam", "water", "shore", "cattail"].iter().any(|k| t.contains(k)) { continue; }
                let r = d.first_index as usize..(d.first_index + d.index_count) as usize;
                let (mut lo, mut hi) = (Vec3::splat(1e9), Vec3::splat(-1e9));
                for i in &c.mesh.indices[r] { let v = Vec3::from(c.mesh.positions[*i as usize]); lo = lo.min(v); hi = hi.max(v); }
                println!("water78k {stem} {:?} tex {:?} nrm {:?} tris {} bounds {lo:.1}..{hi:.1}", d.kind, d.texture, d.normal, d.index_count / 3);
            }
        }
        let hit = |o: Vec3, a: Vec3, b: Vec3, c: Vec3| -> Option<f32> {
            let (v0, v1, v2) = (b - a, c - a, o - a);
            let den = v0.x * v1.z - v1.x * v0.z; if den.abs() < 1e-9 { return None; }
            let u = (v2.x * v1.z - v1.x * v2.z) / den; let v = (v0.x * v2.z - v2.x * v0.z) / den;
            (u >= 0.0 && v >= 0.0 && u + v <= 1.0).then(|| a.y + u * (b.y - a.y) + v * (c.y - a.y))
        };
        for zi in 0..8 { for xi in 0..8 {
            let o = Vec3::new(-1530.0 + xi as f32 * 15.0, 60.0, -930.0 + zi as f32 * 15.0);
            let mut all: Vec<(f32, String)> = Vec::new();
            for (stem, c) in &meshes {
                let p = |i: u32| Vec3::from(c.mesh.positions[i as usize]);
                for d in &c.mesh.draws {
                    let r = d.first_index as usize..(d.first_index + d.index_count) as usize;
                    for t in c.mesh.indices[r].chunks_exact(3) {
                        let (a, b, cc) = (p(t[0]), p(t[1]), p(t[2]));
                        if a.x.max(b.x).max(cc.x) < o.x || a.x.min(b.x).min(cc.x) > o.x || a.z.max(b.z).max(cc.z) < o.z || a.z.min(b.z).min(cc.z) > o.z { continue; }
                        if let Some(y) = hit(o, a, b, cc) { all.push((y, format!("{stem} {:?} {:?}", d.kind, d.texture))); }
                    }
                }
            }
            all.sort_by(|a, b| b.0.total_cmp(&a.0)); all.truncate(4);
            println!("water78g ({:.0},{:.0}) {:?}", o.x, o.z, all.iter().map(|(y, k)| format!("y {y:.1} {k}")).collect::<Vec<_>>());
        } }
        Ok(())
    }
    /// water78: water draws near the tss01 docks: material dump (sr2_chunk material_draws probe), y range, overlapping sheets.
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn water78_probe() -> Result<()> {
        let city = City::open()?;
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().context("no install")?;
        let mut fx = Vec::new();
        for v in &inst.vpps { for e in &v.entries { let n = e.name.to_ascii_lowercase(); if (n.contains("water") || n.contains("ocean")) && !fx.contains(&n) { fx.push(n); } } }
        println!("water78f files {fx:?}");
        for c in ["sr2-water3_s", "bb-water1_s", "sr2-water1_s", "sr2-water2_s", "sr2-water4_s", "sr2-ocean_s", "sr2-water_s"] { println!("water78f crc {c} = {:08x}", sr_hash::volition_crc(c.as_bytes())); }
        for stem in ["sr2_chunk140", "sr2_chunk140_props", "sr2_chunk128", "sr2_chunk139", "sr2_chunk151", "sr2_chunk140_al"] {
            println!("water78 ==== {stem}");
            let Ok(c) = city.mesh(stem) else { println!("water78 {stem}: decode failed"); continue };
            for d in &c.mesh.draws {
                if d.kind != sr_render::DrawKind::Water { continue; }
                let r = d.first_index as usize..(d.first_index + d.index_count) as usize;
                let (mut lo, mut hi) = (Vec3::splat(1e9), Vec3::splat(-1e9));
                let (mut ulo, mut uhi) = (Vec2::splat(1e9), Vec2::splat(-1e9));
                let mut ys: Vec<i32> = Vec::new();
                let mut area = 0.0f32; let mut steep = 0usize; let mut uvd = Vec::new();
                for t in c.mesh.indices[r.clone()].chunks_exact(3) {
                    let p = |i: u32| Vec3::from(c.mesh.positions[i as usize]);
                    let (a, b, cc) = (p(t[0]), p(t[1]), p(t[2]));
                    for v in [a, b, cc] { lo = lo.min(v); hi = hi.max(v); let k = (v.y * 10.0).round() as i32; if !ys.contains(&k) { ys.push(k); } }
                    let n = (b - a).cross(cc - a); area += n.length() * 0.5; if n.normalize_or_zero().y.abs() < 0.9 { steep += 1; }
                    if let Some(uv) = c.mesh.uvs.get(t[0] as usize) { let u = Vec2::from(*uv); ulo = ulo.min(u); uhi = uhi.max(u); }
                    if uvd.len() < 3 { if let (Some(ua), Some(ub)) = (c.mesh.uvs.get(t[0] as usize), c.mesh.uvs.get(t[1] as usize)) { uvd.push(((Vec2::from(*ub) - Vec2::from(*ua)).length(), (b - a).length())); } }
                }
                ys.sort(); ys.truncate(12);
                println!("water78 draw first {} tris {} tex {:?} nrm {:?} bounds {lo:.1}..{hi:.1} area {area:.0} m2 steep {steep} y*10 {ys:?} uv {ulo:.2}..{uhi:.2} uv/m {uvd:?}", d.first_index, d.index_count / 3, d.texture, d.normal);
            }
        }
        Ok(())
    }
    /// docks77: top render surface (draw kind / texture / normal) + top collision y on a grid over the tss01 docks void.
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn docks77_probe() -> Result<()> {
        let city = City::open()?;
        let mut meshes = Vec::new();
        for stem in ["sr2_chunk140", "sr2_chunk140_props"] { meshes.push((stem, city.mesh(stem)?)); }
        let hit = |o: Vec3, a: Vec3, b: Vec3, c: Vec3| -> Option<f32> { // vertical ray down from o: barycentric in xz
            let (v0, v1, v2) = (b - a, c - a, o - a);
            let den = v0.x * v1.z - v1.x * v0.z; if den.abs() < 1e-9 { return None; }
            let u = (v2.x * v1.z - v1.x * v2.z) / den; let v = (v0.x * v2.z - v2.x * v0.z) / den;
            (u >= 0.0 && v >= 0.0 && u + v <= 1.0).then(|| a.y + u * (b.y - a.y) + v * (c.y - a.y))
        };
        let mut kinds: HashMap<String, usize> = HashMap::new();
        for zi in 0..12 { for xi in 0..9 {
            let o = Vec3::new(-1500.0 + xi as f32 * 10.0, 60.0, -990.0 + zi as f32 * 10.0);
            let mut best: Option<(f32, String)> = None;
            let mut coll: Option<f32> = None;
            for (stem, c) in &meshes {
                let p = |i: u32| Vec3::from(c.mesh.positions[i as usize]);
                for d in &c.mesh.draws {
                    let r = d.first_index as usize..(d.first_index + d.index_count) as usize;
                    for t in c.mesh.indices[r].chunks_exact(3) {
                        let (a, b, cc) = (p(t[0]), p(t[1]), p(t[2]));
                        if a.x.max(b.x).max(cc.x) < o.x || a.x.min(b.x).min(cc.x) > o.x || a.z.max(b.z).max(cc.z) < o.z || a.z.min(b.z).min(cc.z) > o.z { continue; }
                        if let Some(y) = hit(o, a, b, cc) && best.as_ref().is_none_or(|bb| y > bb.0) {
                            let n = Vec3::from(c.mesh.normals.get(t[0] as usize).copied().unwrap_or([0.0; 3]));
                            best = Some((y, format!("{stem} {:?} tex {:?} nrm {:?} n {n:.2}", d.kind, d.texture, d.normal)));
                        }
                    }
                }
                for t in &c.collision_triangles {
                    let q = |i: u32| Vec3::from(c.collision_vertices[i as usize]);
                    if let Some(y) = hit(o, q(t[0]), q(t[1]), q(t[2])) && y < 30.0 && coll.is_none_or(|cy| y > cy) { coll = Some(y); }
                }
            }
            if let Some((_, k)) = &best { *kinds.entry(k.split(" n ").next().unwrap_or("").to_string()).or_default() += 1; }
            println!("docks77p ({:.0},{:.0}) top {:?} coll {coll:?}", o.x, o.z, best.map(|b| format!("y {:.1} {}", b.0, b.1)));
        } }
        for (k, n) in kinds { println!("docks77p kind {n} x {k}"); }
        let mut crcs: Vec<u32> = crate::sr2_chunk::SHADER77.with(|v| v.borrow().clone()); crcs.sort(); crcs.dedup();
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().context("no install")?;
        for c in &crcs {
            let mut hits = Vec::new();
            for v in &inst.vpps { for e in &v.entries { let st = e.name.rsplit_once('.').map(|x| x.0).unwrap_or(&e.name).to_ascii_lowercase(); if sr_hash::volition_crc(st.as_bytes()) == *c && !hits.contains(&st) { hits.push(st); } } }
            println!("docks77m crc {c:08x} = {hits:?}");
        }
        Ok(())
    }
    /// docks77: city g_chunk_pc stems that are NOT a streamed district (no _al): bounds + geometry near the tss01 boat.
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn docks77_extra() -> Result<()> {
        let city = City::open()?;
        let ds: HashSet<String> = city.districts.iter().map(|d| d.stem.clone()).collect();
        let boat = Vec3::new(-1454.8, -6.0, -914.8);
        for a in &city.archives {
            for e in &a.entries {
                let Some(stem) = e.name.strip_suffix(".g_chunk_pc") else { continue };
                if stem.ends_with("_al") || ds.contains(stem) { continue; }
                let Ok(cpu) = city.read(&format!("{stem}.chunk_pc")) else { println!("docks77x {stem}: no chunk_pc"); continue };
                let f = |i: usize| cpu.get(i..i + 4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).unwrap_or(0.0);
                let (mn, mx) = (Vec2::new(-f(212 + 12), f(212 + 8)), Vec2::new(-f(212), f(212 + 20)));
                let near = (Vec2::new(boat.x, boat.z) - mx).max(mn - Vec2::new(boat.x, boat.z)).max(Vec2::ZERO).length();
                println!("docks77x stem {stem} hdr {mn:?}..{mx:?} boat_dist {near:.0}");
            }
        }
        for stem in ["sr2_chunk140", "sr2_chunk140_props", "sr2_chunk128", "sr2_chunk128_alt"] {
            let Ok(c) = city.mesh(stem) else { println!("docks77x {stem}: decode failed"); continue };
            let (mut lo, mut hi) = (Vec3::splat(1e9), Vec3::splat(-1e9));
            for p in &c.mesh.positions { let v = Vec3::from(*p); lo = lo.min(v); hi = hi.max(v); }
            let nr = |v: Vec3| (v - boat).with_y(0.0).length() < 40.0;
            let rv = c.mesh.positions.iter().filter(|p| nr(Vec3::from(**p))).count();
            let cv = c.collision_vertices.iter().filter(|p| nr(Vec3::from(**p))).count();
            let mut ys: Vec<f32> = c.collision_vertices.iter().map(|p| Vec3::from(*p)).filter(|v| nr(*v)).map(|v| v.y).collect();
            ys.sort_by(|a, b| a.total_cmp(b));
            println!("docks77x mesh {stem}: {} verts bounds {lo:.1}..{hi:.1}; within 40 m of boat: render verts {rv} coll verts {cv} coll y {:?}..{:?} ({} coll tris total)", c.mesh.positions.len(), ys.first(), ys.last(), c.collision_triangles.len());
        }
        Ok(())
    }
    /// docks77: which city chunks have no g_chunk_pc in the city archives, and where do chunk129/141 files live in retail?
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn docks77_list() -> Result<()> {
        let city = City::open()?;
        for d in &city.districts {
            let gpu = format!("{}.g_chunk_pc", d.stem);
            let cpu = format!("{}.chunk_pc", d.stem);
            let (hc, hg) = (city.archives.iter().any(|a| a.find(&cpu).is_some()), city.archives.iter().any(|a| a.find(&gpu).is_some()));
            let boat = Vec2::new(-1454.8, -914.8);
            let inb = boat.cmpge(d.min).all() && boat.cmple(d.max).all();
            if !hc || !hg || inb { println!("docks77 district {} min {:?} max {:?} cpu {hc} gpu {hg} boat_inside {inb}", d.stem, d.min, d.max); }
        }
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().context("no install")?;
        for v in &inst.vpps {
            let vn = v.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if l.contains("chunk141") || l.contains("chunk129") || l.contains("chunk140") || l.contains("chunk128") { println!("docks77 entry {vn} {} size {} compressed {}", e.name, e.size, e.is_compressed()); }
            }
            let n = v.entries.iter().filter(|e| e.name.to_ascii_lowercase().ends_with(".g_chunk_pc")).count();
            println!("docks77 vpp {vn}: {} entries, {n} g_chunk_pc", v.entries.len());
        }
        Ok(())
    }
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn retail_city_chunks() -> Result<()> {
        let city = City::open()?;
        let mut count = 0;
        for district in &city.districts {
            for name in [district.stem.clone(), format!("{}_al", district.stem)] {
                let gpu = format!("{name}.g_chunk_pc");
                if city.archives.iter().any(|a| a.find(&gpu).is_some()) {
                    let chunk = city.mesh(&name)?;
                    ensure!(!chunk.mesh.indices.is_empty(), "no geometry in {name}");
                    count += 1;
                }
            }
        }
        eprintln!("Decoded {count} retail SR2 exterior meshes");
        ensure!(count > 0);
        Ok(())
    }
    #[test]
    #[ignore = "requires retail SR2 PC archives and a graphics adapter"]
    fn retail_walk() -> Result<()> {
        let _ = env_logger::try_init();
        let mut renderer = Renderer::new_offscreen(800, 450, &Default::default())?;
        let mut map = WalkMap::load(&mut renderer)?;
        ensure!(
            map.meshes.contains_key("sr2_chunk116"),
            "spawn district failed to load"
        );
        let start = map.walker.position;
        let keys = HashSet::from([KeyCode::KeyW]);
        for _ in 0..120 {
            map.update(&mut renderer, &keys, 1. / 60.);
        }
        let end = map.walker.position;
        ensure!(
            start.distance(end) > 1. && end.y > start.y - 3. && map.walker.grounded,
            "walking failed: {start:?} -> {end:?}"
        );
        let (w, h, pixels, stats) =
            renderer.render_to_image(&map.camera.view(crate::NEAR, crate::FAR), map.meshes())?;
        eprintln!(
            "walk {start:?} -> {end:?}, {} resident chunks, frame {stats:?}",
            map.meshes.len()
        );
        if let Some(path) = std::env::var_os("SR2_WALK_CAPTURE") {
            let path = std::path::Path::new(&path);
            sr_render::save_png(path, w, h, &pixels)?;
            let mut intersection = map.camera;
            intersection.rotate(52., 5.);
            let (w, h, pixels, _) = renderer
                .render_to_image(&intersection.view(crate::NEAR, crate::FAR), map.meshes())?;
            sr_render::save_png(&path.with_file_name("sr2-intersection.png"), w, h, &pixels)?;
        }
        Ok(())
    }
    /// wake79: what is the flat white 'egg' over the Slippery building (water78 9773 p_day_01: cam (-300 2.2 -540) yaw 0 pitch -15,
    /// egg at screen 740,190 of 1280x720 = ray yaw -10 pitch +1.7). Ray bundle against every near district (+ _props) draw.
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn wake79_egg_probe() -> Result<()> {
        let city = City::open()?;
        let eye = Vec3::new(-300.0, 2.2, -540.0);
        let mut stems: Vec<String> = Vec::new();
        for d in &city.districts {
            for k in 0..40 { let p = eye + Vec3::new(0.174, 0.0, -0.985) * (k as f32 * 8.0); let q = Vec2::new(p.x, p.z);
                if q.x >= d.min.x - 40.0 && q.x <= d.max.x + 40.0 && q.y >= d.min.y - 40.0 && q.y <= d.max.y + 40.0 { if !stems.contains(&d.stem) { stems.push(d.stem.clone()); } } }
        }
        let mut all = stems.clone();
        for s in &stems { for suf in ["_props", "_alt", "_al"] { let n = format!("{s}{suf}"); if city.has(&format!("{n}.g_chunk_pc")) { all.push(n); } } }
        println!("wake79egg stems {all:?}");
        let mut meshes = Vec::new();
        for s in &all { match city.mesh(s) { Ok(m) => meshes.push((s.clone(), m)), Err(e) => println!("wake79egg {s}: {e:#}") } }
        let tri = |o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3| -> Option<f32> {
            let (e1, e2) = (b - a, c - a); let p = d.cross(e2); let det = e1.dot(p); if det.abs() < 1e-9 { return None; }
            let inv = 1.0 / det; let tv = o - a; let u = tv.dot(p) * inv; if !(0.0..=1.0).contains(&u) { return None; }
            let q = tv.cross(e1); let v = d.dot(q) * inv; if v < 0.0 || u + v > 1.0 { return None; } let t = e2.dot(q) * inv; (t > 0.5).then_some(t)
        };
        for (yd, pd) in [(-10.0f32, 1.7f32), (-10.0, 4.0), (-10.0, -1.0), (-8.0, 1.7), (-12.0, 1.7), (-10.0, 6.0)] {
            let (y, p) = (yd.to_radians(), pd.to_radians());
            let dir = Vec3::new(-y.sin() * p.cos(), p.sin(), -y.cos() * p.cos());
            let mut hits: Vec<(f32, String)> = Vec::new();
            for (stem, c) in &meshes {
                let pp = |i: u32| Vec3::from(c.mesh.positions[i as usize]);
                for (di, d) in c.mesh.draws.iter().enumerate() {
                    let r = d.first_index as usize..(d.first_index + d.index_count) as usize;
                    for t in c.mesh.indices[r].chunks_exact(3) {
                        if let Some(h) = tri(eye, dir, pp(t[0]), pp(t[1]), pp(t[2])) { if h < 400.0 { hits.push((h, format!("{stem} draw {di} {:?} tex {:?} alpha {:?} tris {}", d.kind, d.texture, d.alpha, d.index_count / 3))); } }
                    }
                }
            }
            hits.sort_by(|a, b| a.0.total_cmp(&b.0)); hits.dedup_by(|a, b| a.1 == b.1); hits.truncate(6);
            for (h, k) in &hits { println!("wake79egg ray ({yd} {pd}) t {h:.1} at {:.1} {k}", eye + dir * *h); }
        }
        Ok(())
    }
}
#[cfg(test)]
mod sky84_probe {
    use super::*;
    /// sky84: distant city vs pier/cutscene cams: district distances, _al heights, retail fog by hour, skybox chunk.
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn sky84_probe() -> Result<()> {
        let city = City::open()?;
        for h in 0..24 { let t = city.tod.sample(h as f32); println!("sky84tod h {h:02} fog_start {:.0} fog_end {:.0} strength {:.2} fog_col {:?}", t.fog_start_d, t.fog_end_d, t.fog_strength, t.fog_color); }
        let pier = Vec2::new(-300.0, -708.0);
        let (mut n310, mut n1200, mut nfar) = (0, 0, 0);
        let mut rows = Vec::new();
        let (mut glo, mut ghi) = (Vec2::splat(1e9), Vec2::splat(-1e9));
        for d in &city.districts {
            glo = glo.min(d.min); ghi = ghi.max(d.max);
            let dist = (d.min - pier).max(pier - d.max).max(Vec2::ZERO).length();
            if dist < 310. { n310 += 1 } else if dist < 1200. { n1200 += 1 } else { nfar += 1 }
            let al = format!("{}_al", d.stem);
            let (mut hy, mut nv, mut mx) = (-1e9f32, 0usize, Vec3::ZERO);
            if let Ok(c) = city.mesh(&al) { nv = c.mesh.positions.len(); for p in &c.mesh.positions { if p[1] > hy { hy = p[1]; mx = Vec3::from(*p); } } }
            let c = (d.min + d.max) * 0.5; let v = c - pier;
            rows.push((hy, d.stem.clone(), dist, v.x.atan2(-v.y).to_degrees(), nv, mx, d.min, d.max));
        }
        println!("sky84 districts {} near<310 {n310} al<1200 {n1200} beyond1200 {nfar} city bounds {glo:?}..{ghi:?}", city.districts.len());
        rows.sort_by(|a, b| b.0.total_cmp(&a.0));
        for r in rows.iter().take(40) { println!("sky84tall {} maxy {:.0} at {:.0} dist {:.0} bearing {:.0} alverts {} bounds {:.0}..{:.0}", r.1, r.0, r.5, r.2, r.3, r.4, r.6, r.7); }
        let tot: usize = rows.iter().map(|r| r.4).sum();
        println!("sky84 total _al verts {tot}; empty _al {}", rows.iter().filter(|r| r.4 == 0).count());
        for s in ["sr2_skybox", "sr2_alwaysloaded"] {
            match city.mesh(s) { Ok(c) => { let (mut lo, mut hi) = (Vec3::splat(1e9), Vec3::splat(-1e9)); for p in &c.mesh.positions { lo = lo.min(Vec3::from(*p)); hi = hi.max(Vec3::from(*p)); } println!("sky84 {s}: {} verts {} idx bounds {lo:.0}..{hi:.0}", c.mesh.positions.len(), c.mesh.indices.len()); } Err(e) => println!("sky84 {s}: {e:#}") }
        }
        Ok(())
    }
}

/// sky84: STILWATER_SKY84 (default OFF, =1 on): whole-city _al LOD resident (far ring render-only) + retail 3-point SR2 fog
/// (no 100% fog wall at Fog_End_Distance; only the far plane fades to the sky).
pub(crate) fn sky84_on() -> bool {
    static K: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *K.get_or_init(|| match std::env::var("STILWATER_SKY84").as_deref() { Ok("1") => true, Ok("0") => false, _ => crate::sr2_sky85::on() }) // sky85: on with SKY85 unless SKY84=0
}
static SKY84_LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// sky84: far-ring _al installs per stream call (STILWATER_SKY84_FAR, default 2).
fn sky84_far_budget() -> usize {
    static K: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *K.get_or_init(|| std::env::var("STILWATER_SKY84_FAR").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(2))
}
/// sky84: SR2 fog setup: retail 3-point fog in the shader; the fog_end edge (fade to sky) moves out to the far plane.
fn sky84_fog(renderer: &mut Renderer) {
    renderer.lighting.sr2_fog84 = sky84_on();
    renderer.lighting.sr2_win85 = crate::sr2_sky85::on(); // sky85: retail lit-window layers
    if sky84_on() { renderer.lighting.fog_end = crate::FAR * 0.98; }
}
#[cfg(test)]
mod sky85_probe {
    use super::*;
    /// sky85: material census of every district _al LOD (+ full chunks within 1300 m of the pier): time-of-day window shaders,
    /// their maps and timing constants.
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn sky85_probe() -> Result<()> {
        let city = City::open()?;
        let names: std::collections::HashMap<u32, &str> = ["bb-tod-window1_s", "bb-tod-window2_s", "bb-tod-window3_s", "bb-tod-window4_s", "sr2-simple-tod-window3_s", "sr2-illumscroll1_s"].iter().map(|n| (sr_hash::volition_crc(n.as_bytes()), *n)).collect();
        let pier = Vec2::new(-300.0, -708.0);
        let mut al_tris = 0usize;
        crate::sr2_sky85::AL85.with(|a| a.set(true));
        for d in &city.districts { if let Ok(c) = city.mesh(&format!("{}_al", d.stem)) { al_tris += c.mesh.indices.len() / 3; } }
        let dump = |tag: &str| {
            crate::sr2_city84::MATS84.with(|m| { let m = m.borrow(); let mut v: Vec<_> = m.iter().collect(); v.sort_by_key(|x| std::cmp::Reverse(x.1.1));
                for (crc, (d, t, sl)) in v.iter().take(30) { println!("sky85mat {tag} {crc:08x} {:26} draws {d:5} tris {t:8} e.g. {sl:?}", names.get(crc).copied().unwrap_or("")); } });
            crate::sr2_city84::MATS84.with(|m| m.borrow_mut().clear());
        };
        println!("sky85 _al total tris {al_tris}");
        dump("al");
        crate::sr2_sky85::AL85.with(|a| a.set(false));
        let mut nfull = 0;
        for d in &city.districts {
            let dist = (d.min - pier).max(pier - d.max).max(Vec2::ZERO).length();
            if dist < 1300. { if city.mesh(&d.stem).is_ok() { nfull += 1; } }
        }
        println!("sky85 full chunks within 1300 m: {nfull}");
        dump("full");
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
            let mut nm: std::collections::HashMap<u32, String> = std::collections::HashMap::new();
            for v in &inst.vpps { for e in &v.entries { let st = e.name.rsplit_once('.').map(|x| x.0).unwrap_or(&e.name).to_ascii_lowercase(); nm.entry(sr_hash::volition_crc(st.as_bytes())).or_insert(st); } }
            let mut al: std::collections::BTreeMap<(u32, String), (usize, usize, Vec<f32>)> = std::collections::BTreeMap::new();
            crate::sr2_sky85::TOD85.with(|v| for (sh, sl, b, t, a) in v.borrow().iter() { if *a { let e = al.entry((*sh, sl.join(","))).or_insert((0, 0, b.clone())); e.0 += 1; e.1 += t; } });
            let mut shs = std::collections::BTreeSet::new();
            for ((sh, sl), (n, t, b)) in &al { shs.insert(*sh); if *n >= 3 || *t >= 300 { println!("sky85al {} x{n} tris {t} slots {sl} b {:?}", nm.get(sh).map_or("?", |s| s.as_str()), b.iter().map(|f| (f * 1000.).round() / 1000.).collect::<Vec<_>>()); } }
            println!("sky85al distinct materials {}", al.len());
            let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s85/sky85"); let _ = std::fs::create_dir_all(&out);
            for sh in shs { let Some(n) = nm.get(&sh) else { println!("sky85al shader {sh:08x} no name"); continue };
                println!("sky85al shader {sh:08x} = {n}");
                for f in [format!("{n}.fxo_pc"), format!("{}.fxo_pc", n.trim_end_matches("_s"))] { if let Some(d) = inst.read(&f) { let _ = std::fs::write(out.join(&f), d); } } }
        }
        crate::sr2_sky85::TOD85.with(|v| {
            let v = v.borrow();
            let mut seen = std::collections::BTreeMap::new();
            for (sh, sl, b, t, al) in v.iter() {
                if !names.contains_key(sh) { continue; }
                let key = format!("{} al={al} b4..12 {:?} b16..24 {:?}", names.get(sh).copied().unwrap_or("?"), b.get(4..12).map(|x| x.iter().map(|f| (f * 1000.).round() / 1000.).collect::<Vec<_>>()), b.get(12..24).map(|x| x.iter().map(|f| (f * 1000.).round() / 1000.).collect::<Vec<_>>()));
                let e = seen.entry(key).or_insert((0usize, 0usize, sl.clone(), b.len())); e.0 += 1; e.1 += t;
            }
            for (k, (n, t, sl, bl)) in &seen { println!("sky85tod {k} x{n} tris {t} blen {bl} e.g. {sl:?}"); }
        });
        Ok(())
    }
}
