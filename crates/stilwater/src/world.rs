// SPDX-License-Identifier: Apache-2.0
//! Background loading and distance-based streaming.
//!
//! Loader threads parse geometry and decode textures (CPU only) and send
//! results over a channel; the main thread uploads a few per frame.
//!
//! Every slot's state is owned by the main thread. A slot is `Queued` from
//! the moment its job is submitted until its result has been handled. When
//! the main thread re-plans it first drains the jobs that no worker has
//! started yet (those slots go back to `Idle`) and then submits the new,
//! nearest-first list, so a chunk is never requested twice and stale
//! requests for chunks the camera has left are dropped before they start.
//!
//! The city scene comes from `sr_city.bbcity_xbox2` (via `sr-world`): one
//! slot per exterior chunk with its streaming rectangle, so no chunk has to
//! be parsed to learn where it is.

use crate::assets::{Assets, lower, stem};
use glam::Vec3;
use sr_render::{GpuMesh, MeshData, Renderer, TextureData};
use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Job {
    /// Parse only to learn the bounds.
    Probe(String),
    /// Parse, build the mesh and decode its textures.
    Load(String),
}

impl Job {
    fn name(&self) -> &str {
        match self {
            Job::Probe(n) | Job::Load(n) => n,
        }
    }
}

pub enum Loaded {
    Bounds { name: String, min: Vec3, max: Vec3, ground: f32 },
    Mesh { name: String, mesh: MeshData, textures: Vec<TextureData>, millis: u128, lanes: Option<sr_ai::roads::LaneGraph>, prep: Option<Box<Prep>> }, // adopt7: traffic lanes; perf15: prep
    Failed { name: String, error: String },
}

/// perf15: main-thread-free chunk data, computed on the loader thread: the
/// whole-chunk scans (bounds, ground, water grid) and the chunk split into GPU
/// parts of at most PART_VERTS vertices, uploaded one part per frame.
pub struct Prep {
    pub bounds: (Vec3, Vec3),
    pub ground: Option<f32>,
    pub water: Option<crate::water::WaterSurface>,
    pub triangles: usize,
    pub draws: usize,
    pub parts: Vec<sr_render::PreparedMesh>, // perf15: packed on the loader (sr-render staged API)
    pub cs107: usize, // tree107: trailing parts not drawn during cutscenes
    pub cs131: Vec<(Vec3, Vec3)>, // play131 CSCAM131: boxes of the parts just before the cs107 tail (hidden while a cutscene camera is inside)
}

/// perf15: vertices per uploaded part (~1/5 of a big city chunk, ~5-10 ms to upload).
const PART_VERTS: usize = 131_072;
/// perf15: mesh bytes written per frame (queue.write_buffer copies them to staging).
const PART_BYTES: usize = 2 << 20; // s22-startup_hitch: keep each near mesh step below hitch size
// s22-startup_hitch: a single texture upload must not consume the whole frame.
const TEX_BYTES: usize = 1 << 20;
const CAP_HYSTERESIS: f32 = 180.0;

/// perf15: split `mesh` into parts of about `max_verts` vertices each, keeping
/// draw order and every layer draw in the same part as the base draw before it.
pub fn split_mesh(mesh: MeshData, max_verts: usize) -> Vec<MeshData> {
    let n = mesh.positions.len();
    if n <= max_verts {
        return vec![mesh];
    }
    let mut remap = vec![u32::MAX; n];
    let mut touched: Vec<usize> = Vec::new();
    let mut parts = Vec::new();
    let blank = |name: &str| MeshData { name: name.to_owned(), ..Default::default() };
    let mut cur = blank(&mesh.name);
    for d in &mesh.draws {
        if !d.kind.is_layer() && cur.positions.len() >= max_verts {
            for &i in &touched {
                remap[i] = u32::MAX;
            }
            touched.clear();
            parts.push(std::mem::replace(&mut cur, blank(&mesh.name)));
        }
        let (a, c) = (d.first_index as usize, d.index_count as usize);
        let Some(src) = mesh.indices.get(a..a + c) else { continue };
        let first = cur.indices.len() as u32;
        for &i in src {
            let i = i as usize;
            if i >= n {
                cur.indices.push(0);
                continue;
            }
            if remap[i] == u32::MAX {
                remap[i] = cur.positions.len() as u32;
                touched.push(i);
                cur.positions.push(mesh.positions[i]);
                if !mesh.normals.is_empty() {
                    cur.normals.push(mesh.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]));
                }
                if !mesh.uvs.is_empty() {
                    cur.uvs.push(mesh.uvs.get(i).copied().unwrap_or([0.0; 2]));
                }
                if !mesh.uvs1.is_empty() {
                    cur.uvs1.push(mesh.uvs1.get(i).copied().unwrap_or([0.0; 2]));
                }
                if !mesh.uvs2.is_empty() {
                    cur.uvs2.push(mesh.uvs2.get(i).copied().unwrap_or([0.0; 2]));
                }
            }
            cur.indices.push(remap[i]);
        }
        let mut nd = d.clone();
        nd.first_index = first;
        nd.index_count = c as u32;
        cur.draws.push(nd);
    }
    if !cur.indices.is_empty() {
        parts.push(cur);
    }
    parts
}

struct Shared {
    queue: Mutex<VecDeque<Job>>,
    cv: Condvar,
    stop: AtomicBool,
    in_flight: Mutex<HashSet<String>>,
}

pub struct Loader {
    shared: Arc<Shared>,
    rx: Receiver<Loaded>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Loader {
    pub fn new(assets: Arc<Assets>, workers: usize) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            stop: AtomicBool::new(false),
            in_flight: Mutex::new(HashSet::new()),
        });
        let (tx, rx) = channel();
        let threads = (0..workers.max(1))
            .map(|i| {
                let (shared, tx, assets) = (shared.clone(), tx.clone(), assets.clone());
                std::thread::Builder::new()
                    .name(format!("loader{i}"))
                    .spawn(move || worker(shared, tx, assets))
                    .expect("spawn loader thread")
            })
            .collect();
        Self { shared, rx, threads }
    }

    /// Remove and return every job no worker has started yet.
    pub fn take_queued(&self) -> Vec<Job> {
        self.shared.queue.lock().unwrap_or_else(|e| e.into_inner()).drain(..).collect()
    }

    /// Append jobs (in priority order).
    pub fn submit(&self, jobs: Vec<Job>) {
        if jobs.is_empty() {
            return;
        }
        let mut q = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.extend(jobs);
        self.shared.cv.notify_all();
    }

    pub fn try_recv(&self) -> Option<Loaded> {
        self.rx.try_recv().ok()
    }

    pub fn recv_timeout(&self, d: Duration) -> Option<Loaded> {
        self.rx.recv_timeout(d).ok()
    }

    pub fn pending(&self) -> usize {
        self.shared.queue.lock().unwrap_or_else(|e| e.into_inner()).len()
            + self.shared.in_flight.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.queue.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.shared.cv.notify_all();
        // Do not join: a worker may be in the middle of a long job. Workers
        // exit on their own after it; the process exits without waiting.
        self.threads.clear();
    }
}

fn worker(shared: Arc<Shared>, tx: Sender<Loaded>, assets: Arc<Assets>) {
    loop {
        let job = {
            let mut q = shared.queue.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if shared.stop.load(Ordering::SeqCst) {
                    return;
                }
                if let Some(j) = q.pop_front() {
                    shared.in_flight.lock().unwrap_or_else(|e| e.into_inner()).insert(j.name().to_owned());
                    break j;
                }
                q = shared.cv.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        let name = job.name().to_owned();
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| run_job(&assets, &job)))
            .unwrap_or_else(|p| {
                let msg = p
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_else(|| "panic".into());
                Loaded::Failed { name: name.clone(), error: format!("panic while loading: {msg}") }
            });
        shared.in_flight.lock().unwrap_or_else(|e| e.into_inner()).remove(&name);
        if tx.send(result).is_err() {
            return;
        }
    }
}

/// Geometry plus the texture names it needs and the PEGs to search first.
struct Built {
    mesh: MeshData,
    cs107: Option<MeshData>, // tree107: trees not drawn during cutscenes (own trailing GPU part)
    cs131: Vec<MeshData>, // play131 CSCAM131: objects hidden while a cutscene camera is inside their box
    preferred_pegs: Vec<String>,
    lanes: Option<sr_ai::roads::LaneGraph>, // adopt7: traffic lane graph (worker thread)
}

/// tree107: a cutscene is playing (app sets it each frame): chunks leave out their cutscene-hidden tree parts.
pub static CS_HIDE107: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// play131 CSCAM131: the cutscene camera position (app sets it each frame while CS_HIDE107 is set).
/// play131b #169 CSPAD131: the CSCAM131 objects are also skipped while the cutscene camera is within 1 m (GUESSED) of
/// their box: tss_main_story_intro shot 23 ('Any other comments?', t 71.2-72.5) starts 0.5-0.6 m in front of the unnamed
/// church mesh #318 + CH_DexTrim17 (outside their boxes) = dark slab over 3/4 of the frame. STILWATER_CSPAD131=0 = old.
pub fn cspad131_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CSPAD131").as_deref() != Ok("0"))
}
pub static CS_CAM131: std::sync::Mutex<Option<[f32; 3]>> = std::sync::Mutex::new(None);
/// world138 CSWALL138 (#193, USER s137 shot 10, tss_main_story_intro t 2.8 s): Julius stands with his right side inside the box
/// of CH_DexIntWall01b (bones R-Hand z 79.2 < box z max 79.75, job world12 14701) and his right arm vanishes into the wall from
/// cameras OUTSIDE the box (CSCAM131 does not fire). Retail .lua/.cts have no level-object hide list (VERIFIED, world137); retail
/// look unknown (GUESSED fix): the app sets this while tss_main_story_intro plays -> the first CSCAM131 part (CH_DexIntWall01b,
/// chunk.rs order) is not drawn for the whole cutscene. STILWATER_CSWALL138=0 = old.
pub static CS_WALL138: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn cswall138_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // play150: caused by the unturned scene, see chunk.rs cscam131_on (STILWATER_CSWALL138=1 forces the old hide)
    *ON.get_or_init(|| match std::env::var("STILWATER_CSWALL138").as_deref() { Ok("0") => false, Ok("1") => true, _ => !crate::cutscene::slate150::on() })
}

/// adopt7: build traffic lane graphs while loading chunks (set when traffic is on).
pub static TRAFFIC_LANES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn build(assets: &Assets, name: &str) -> Result<Built, String> {
    let data = assets.read(name).map_err(|e| e.to_string())?;
    let lname = lower(name);
    if lname.ends_with(".bbchunk_xbox2") { crate::night38::on_chunk(&lname, &data); } // night38: level lights
    let own_peg = format!("{}.peg_xbox2", stem(&lname));
    let mut cs123: Option<MeshData> = None; // coord123 CSOBJ123: cutscene-hidden static objects
    let mut cs131: Vec<MeshData> = Vec::new(); // play131 CSCAM131
    let mut mesh = if lname.ends_with(".bbchunk_xbox2") {
        let (m, cs, cam) = crate::chunk::build_cs123(&data, name)?;
        cs123 = cs;
        cs131 = cam; // play131
        m
    } else if lname.ends_with("mesh_xbox2") {
        build_v28_mesh(&data, name)?
    } else {
        return Err(format!("{name}: unknown asset type"));
    };
    let mut preferred = vec![own_peg];
    // world: the chunk's SpeedTrees (their PEGs are added to `preferred`).
    if lname == SEA_CHUNK {
        // world: only its water (sky helpers, poles and walls are not drawn here).
        mesh.draws.retain(|d| d.kind == sr_render::DrawKind::Water);
    }
    let mut tree_pegs = Vec::new();
    let trees = if lname.ends_with(".bbchunk_xbox2") && std::env::var("STILWATER_NOTREES122_QA").is_err() /* cine122 QA: no SpeedTrees (#90 A/B) */ { crate::trees::append_where(assets, &data, &mut mesh, &mut tree_pegs, |p| !crate::trees::cs_hidden107(p)) } else { 0 };
    // tree107: the cutscene-hidden trees go to their own mesh (uploaded as the chunk's last part).
    let cs107 = if lname.ends_with(".bbchunk_xbox2") && lname != SEA_CHUNK {
        let mut m = MeshData { name: format!("{name}#tree107"), ..Default::default() };
        let n = crate::trees::append_where(assets, &data, &mut m, &mut tree_pegs, crate::trees::cs_hidden107);
        if n > 0 { m.sanitize(); log::info!("tree107: {name}: {n} cutscene-hidden tree(s)"); Some(m) } else { None }
    } else { None };
    // coord123 CSOBJ123: cutscene-hidden static objects join the tree107 cutscene-hidden part (drawn in gameplay only)
    let cs107 = match (cs107, cs123) {
        (Some(mut a), Some(mut b)) => { b.sanitize(); a.append(b); Some(a) }
        (None, Some(mut b)) => { b.sanitize(); b.name = format!("{name}#cs123"); Some(b) }
        (a, None) => a,
    };
    if trees > 0 {
        log::debug!("{name}: {trees} trees");
    }
    mesh.sanitize();
    if lname.ends_with(".bbchunk_xbox2") {
        // Chunk variants (sr_chunk12_al etc.) share the base chunk's PEG.
        if let Some(base) = lname.strip_prefix("sr_chunk") {
            let digits: String = base.chars().take_while(|c| c.is_ascii_digit() || *c == 'b').collect();
            preferred.push(format!("sr_chunk{digits}.peg_xbox2"));
        }
        preferred.push("sr_alwaysload.peg_xbox2".into());
        preferred.push("sr_alwaysload_user.peg_xbox2".into());
    }
    preferred.extend(tree_pegs); // world
    preferred.dedup();
    // adopt7: lane graph from the chunk's vehicle navmesh (None for interiors / no roads).
    let lanes = if lname.ends_with(".bbchunk_xbox2") && TRAFFIC_LANES.load(std::sync::atomic::Ordering::Relaxed) {
        sr_ai::roads::LaneGraph::from_chunk(&data).ok()
    } else {
        None
    };
    let cs131 = cs131.into_iter().map(|mut m| { m.sanitize(); m }).collect(); // play131
    Ok(Built { mesh, cs107, cs131, preferred_pegs: preferred, lanes })
}

fn run_job(assets: &Arc<Assets>, job: &Job) -> Loaded {
    let t = Instant::now();
    let name = job.name().to_owned();
    let built = match build(assets, &name) {
        Ok(b) => b,
        Err(error) => return Loaded::Failed { name, error },
    };
    match job {
        Job::Probe(_) => {
            let (min, max) = built.mesh.bounds();
            let ground = ground_estimate(&built.mesh).unwrap_or(min.y);
            Loaded::Bounds { name, min, max, ground }
        }
        Job::Load(_) => {
            let mut wanted: Vec<String> = built.mesh.draws.iter().chain(built.cs107.iter().flat_map(|m| m.draws.iter())).chain(built.cs131.iter().flat_map(|m| m.draws.iter())) /* play131 */.flat_map(|d| [d.texture.clone(), d.normal.clone()]).flatten().collect(); // tree107
            // world2: water material maps.
            wanted.extend(built.mesh.draws.iter().filter_map(|d| d.water.as_deref()).flat_map(|w| w.textures().cloned()));
            wanted.extend(crate::props_dyn::chunk_textures(&name)); // props29: knockable props' textures (props_dyn cut them from the mesh)
            wanted.sort_by_key(|n| lower(n));
            wanted.dedup_by_key(|n| lower(n));
            let mut textures = Vec::with_capacity(wanted.len());
            let mut missing = Vec::new();
            for tex in &wanted {
                match assets.texture(tex, &built.preferred_pegs) {
                    Some(t) => textures.push(t),
                    None => missing.push(tex.clone()),
                }
            }
            if !missing.is_empty() && !assets.index_ready() && assets.wait_index(Duration::from_secs(20)) {
                // Shared textures outside the known PEGs: retry with the index.
                missing.retain(|tex| match assets.texture(tex, &built.preferred_pegs) {
                    Some(t) => {
                        textures.push(t);
                        false
                    }
                    None => true,
                });
            }
            if !missing.is_empty() {
                log::info!(
                    "{name}: {} of {} textures missing (e.g. {})",
                    missing.len(),
                    wanted.len(),
                    missing.iter().take(4).cloned().collect::<Vec<_>>().join(", ")
                );
            }
            // perf15: whole-mesh scans + the GPU split here, not on the main thread.
            let mesh = built.mesh;
            let (prep, mesh) = if lower(&name) == SEA_CHUNK {
                (None, mesh)
            } else {
                let bounds = mesh.bounds();
                let ground = ground_estimate(&mesh);
                let water = crate::water::WaterSurface::from_mesh(&mesh);
                let (triangles, draws) = (mesh.indices.len() / 3, mesh.draws.len());
                let mut parts: Vec<_> = split_mesh(mesh, PART_VERTS).iter().filter_map(sr_render::prepare_mesh).collect();
                // play131 CSCAM131: one part per object (with its box) before the cs107 tail
                let mut cs131 = Vec::new();
                for m in &built.cs131 { if let Some(p) = sr_render::prepare_mesh(m) { cs131.push(m.bounds()); parts.push(p); } }
                let cs107: Vec<_> = built.cs107.iter().filter_map(sr_render::prepare_mesh).collect(); // tree107
                let cs107_n = cs107.len();
                parts.extend(cs107);
                (Some(Box::new(Prep { bounds, ground, water, triangles, draws, parts, cs107: cs107_n, cs131 })), MeshData::default())
            };
            Loaded::Mesh { name, mesh, textures, millis: t.elapsed().as_millis(), lanes: built.lanes, prep } // adopt7; perf15: prep

        }
    }
}

/// A rough street-level height: 20th percentile of vertex heights
/// (buildings add many vertices above the street, few below it).
fn ground_estimate(mesh: &MeshData) -> Option<f32> {
    let mut ys: Vec<f32> = mesh.positions.iter().step_by(7).map(|p| p[1]).filter(|y| y.is_finite()).collect();
    if ys.is_empty() {
        return None;
    }
    ys.sort_by(|a, b| a.total_cmp(b));
    Some(ys[ys.len() / 5])
}

/// Static object mesh (`.smesh_xbox2` / `.cmesh_xbox2`), LOD 0, at the origin.
pub fn build_v28_mesh(data: &[u8], name: &str) -> Result<MeshData, String> {
    use sr_formats::mesh;
    let m = mesh::parse(data).map_err(|e| format!("{name}: {e}"))?;
    let lod = m.lods.first().ok_or_else(|| format!("{name}: no LODs"))?;
    let g = mesh::lod_geometry(data, lod);
    let draws = g
        .draws
        .iter()
        .map(|&(first, count, material)| sr_render::DrawRange {
            first_index: first,
            index_count: count,
            texture: m.diffuse_texture(material as usize).map(str::to_owned),
            kind: sr_render::DrawKind::Opaque,
            ..Default::default()
        })
        .collect();
    Ok(MeshData { name: name.to_owned(), positions: g.positions, normals: g.normals, uvs: g.uvs, indices: g.indices, draws, ..Default::default() }) // world: + uvs1/uvs2
}

pub enum SlotState {
    Idle,
    /// A job was submitted; its result has not been handled yet.
    Queued,
    Loaded(Vec<GpuMesh>), // perf15: one GPU mesh per uploaded part
    /// Headless (`--plan`): geometry and textures were built, nothing uploaded.
    Ready { triangles: usize },
    Failed,
}

pub struct Slot {
    pub name: String,
    /// Streaming rectangle (engine space, Y unbounded) from the city index.
    pub rect: Option<(Vec3, Vec3)>,
    /// Bounds of the loaded geometry (or of a probe).
    pub bounds: Option<(Vec3, Vec3)>,
    pub ground: Option<f32>,
    pub state: SlotState,
    probe_failed: bool,
    requested: Option<Instant>,
    pub loads: u32,
    /// mission: false = switched-off variant chunk (not streamed, no collision).
    pub enabled: bool,
    /// mission: added by `set_variants`.
    pub variant: bool,
    /// world2: water triangles of the loaded geometry (height queries).
    pub water: Option<std::sync::Arc<crate::water::WaterSurface>>,
    /// adopt7: traffic lane graph of the resident chunk.
    pub lanes: Option<std::sync::Arc<sr_ai::roads::LaneGraph>>,
    /// load30: failed full loads so far and when the last one failed (STREAM30 retries a failed chunk).
    pub fails: u32,
    failed_at: Option<Instant>,
    /// tree107: trailing GPU parts of the loaded chunk that are not drawn during cutscenes.
    pub cs107: usize,
    /// play131 CSCAM131: boxes of the parts just before the cs107 tail (skipped while a cutscene camera is inside one).
    pub cs131: Vec<(Vec3, Vec3)>,
}

/// load30: STILWATER_STREAM30=0 = old streaming pick (220 m resident sticky, no near must-have, no retry).
pub fn stream30() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STREAM30").map_or(true, |v| v.trim() != "0"))
}
/// load30: a chunk whose geometry box is this close (x/z) is always wanted (capped plan may overflow max_full).
const NEAR30: f32 = 100.0;
/// world121 (#46, STILWATER_LOOK121, default ON; =0 old): the capped plan also ranks chunks by their distance to where
/// the camera will be in LOOK121_SECS (smoothed velocity, max LOOK121_MAX m), so the detail of the chunk you drive
/// back into is requested seconds earlier instead of when you are already in it. GUESSED (retail streamer not decoded).
pub fn look121() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LOOK121").map_or(true, |v| v.trim() != "0"))
}
const LOOK121_SECS: f32 = 4.0;
const LOOK121_MAX: f32 = 160.0;
const MUST_EXTRA30: usize = 2;
/// load30: a resident chunk the capped plan no longer wants stays while its footprint is this close.
const KEEP30: f32 = 250.0;
/// load30: metric: in-range chunk = geometry box within this x/z distance; "stuck" = not resident this long.
const STUCK_RANGE30: f32 = 100.0;
const STUCK_SECS30: f32 = 5.0;

impl Slot {
    /// The box used for streaming decisions.
    fn stream_box(&self) -> Option<(Vec3, Vec3)> {
        self.rect.or(self.bounds)
    }

    pub fn is_resident(&self) -> bool {
        matches!(self.state, SlotState::Loaded(_) | SlotState::Ready { .. })
    }
}

fn aabb_distance(p: Vec3, min: Vec3, max: Vec3) -> f32 {
    (p.clamp(min, max) - p).length()
}

/// Where to put the camera when the user gave no `--pos`.
#[derive(Clone, Copy, Debug)]
pub enum StartHint {
    /// Above the street of a chunk: centre (x/z) and estimated street height.
    Ground { centre: Vec3, ground: f32 },
    /// An exact engine-space position and orientation (degrees).
    Exact { pos: Vec3, yaw: f32, pitch: f32 },
}

/// Scene description: file name and (when known) streaming rectangle.
pub struct Scene {
    pub entries: Vec<(String, Option<(Vec3, Vec3)>)>,
    pub start: Option<StartHint>,
}

/// New-game start, `tss01_player_church_start` in `tss01.cts` (raw game
/// space, feet on the street in front of the church in sr_chunk02).
const CHURCH_START_GAME: Vec3 = Vec3::new(-734.855_8, -3.855, 103.277_05);
const EYE_HEIGHT: f32 = 1.8;

/// The exterior city from `sr_city.bbcity_xbox2`: every `sr_chunkNN[b]` with
/// its streaming rectangle. A chunk whose file is missing is replaced by its
/// `_AL` distant layer when that exists. Highway (`sr_hwyNN`) and variant
/// chunks are left out: their geometry duplicates the exterior chunks.
pub fn city_scene(assets: &Assets) -> Option<Scene> {
    let data = match assets.read("sr_city.bbcity_xbox2") {
        Ok(d) => d,
        Err(e) => {
            log::warn!("city index: {e}");
            return None;
        }
    };
    let city = match sr_world::parse_city(&data) {
        Ok(c) => c,
        Err(e) => {
            log::warn!("city index: {e}");
            return None;
        }
    };
    let mut entries = Vec::new();
    for c in city.exterior_chunks() {
        let file = format!("{}.bbchunk_xbox2", lower(&c.name));
        let file = if assets.contains(&file) {
            file
        } else if let Some(al) = c.distant.as_ref().map(|n| format!("{}.bbchunk_xbox2", lower(n))).filter(|f| assets.contains(f)) {
            log::info!("{} missing, using {al}", c.name);
            al
        } else {
            log::warn!("{}: no chunk file", c.name);
            continue;
        };
        entries.push((file, Some(c.engine_bounds())));
    }
    log::info!(
        "city index: {} records, {} exterior chunks streamed by rectangle ({} highway / {} variant chunks not streamed)",
        city.records.len(),
        entries.len(),
        city.chunks.iter().filter(|c| c.kind == sr_world::ChunkKind::Highway).count(),
        city.chunks.iter().filter(|c| c.kind == sr_world::ChunkKind::Variant).count(),
    );
    let pos = sr_world::game_to_engine(CHURCH_START_GAME) + Vec3::Y * EYE_HEIGHT;
    Some(Scene { entries, start: Some(StartHint::Exact { pos, yaw: START_YAW, pitch: START_PITCH }) })
}

const START_YAW: f32 = 0.0;
const START_PITCH: f32 = 5.0;

/// Nominal street-level Y range used only to give rectangles a finite height
/// when no geometry is loaded yet.
const NOMINAL_Y: (f32, f32) = (-50.0, 200.0);

pub struct World {
    pub slots: Vec<Slot>,
    index: HashMap<String, usize>,
    pub loader: Loader,
    pub radius: f32,
    /// Keep everything once loaded (screenshot mode / small scenes).
    pub never_unload: bool,
    pub start: Option<StartHint>,
    pending: VecDeque<Loaded>,
    last_plan: Option<Instant>,
    last_plan_pos: Vec3,
    pub uploaded_bytes: usize,
    /// far: the always-loaded low-detail city (`_al` chunks), drawn where
    /// the full chunk is not resident. None = off (`--no-far`, single files).
    pub far: Option<crate::far::FarCity>,
    /// world: the open sea (`sr_alwaysload01` WaterMesh tiles at y -6.02), loaded
    /// once and always drawn; the chunks' own water planes are at y -16.
    sea: Option<GpuMesh>,
    sea_pending: bool,
    /// world2: the sea's water surface (height queries).
    sea_water: Option<crate::water::WaterSurface>,
    /// perf15: the chunk whose textures are being uploaded a few per frame
    /// (one whole chunk = 1000+ textures = a 100-500 ms main-thread frame).
    staging: Option<Staging>,
    /// perf21: at most this many detailed (non-variant) chunks resident (retail: 2 chunk
    /// pools, stream manager 82510A58 / trigger query 8250FB68 list capacity 2); the rest
    /// of the city is the `_al` far layer. usize::MAX = everything within `radius`.
    pub max_full: usize,
    /// perf21: slots chosen by the last plan (capped set).
    want: Vec<usize>,
    /// load30: since when each in-range chunk is not resident (metric), last metric log, totals.
    lod_since: HashMap<usize, Instant>,
    s30_log: Option<Instant>,
    s30_tick: Option<Instant>,
    pub s30_stuck_events: u32,
    pub s30_stuck_max: f32,
    s30_stuck_now: HashSet<usize>,
    look121: Option<(Vec3, Instant, Vec3)>, // world121 (#46): (last pos, when, smoothed velocity) for the streaming lookahead
}

/// perf21: `sr_chunk02_church.bbchunk_xbox2` -> `sr_chunk02.bbchunk_xbox2` (variant -> base chunk).
fn variant_base(name: &str) -> Option<String> {
    let n = lower(name);
    let stem = n.strip_suffix(".bbchunk_xbox2")?;
    let cut = stem.get(8..)?.find('_')? + 8;
    Some(format!("{}.bbchunk_xbox2", &stem[..cut]))
}

/// perf21: x/z distance from `p` to a box and to its centre.
fn xz_dist(p: Vec3, (lo, hi): (Vec3, Vec3)) -> (f32, f32) {
    let q = glam::Vec2::new(p.x, p.z);
    let (a, b) = (glam::Vec2::new(lo.x, lo.z), glam::Vec2::new(hi.x, hi.z));
    ((q.clamp(a, b) - q).length(), ((a + b) * 0.5 - q).length())
}

/// perf21: live-game cap on detailed chunks (STILWATER_FULL_CHUNKS overrides, 0 = no cap).
pub fn full_chunks_default() -> usize {
    match std::env::var("STILWATER_FULL_CHUNKS").ok().and_then(|v| v.trim().parse::<usize>().ok()) {
        Some(0) => usize::MAX,
        Some(n) => n,
        None => FULL_CHUNKS, // perf22: retail-like capped streaming DEFAULT ON (STILWATER_FULL_CHUNKS=0 = old everything-within-radius)
    }
}
/// perf21: default number of detailed chunks kept resident in the live game.
pub const FULL_CHUNKS: usize = 3;

/// perf15: a loaded chunk part-way through its texture upload. `held` keeps the
/// uploaded textures alive (the renderer's cache is weak) until the mesh owns them.
struct Staging {
    l: Loaded,
    next: usize,
    held: Vec<Arc<sr_render::GpuTexture>>,
    gpu: Vec<GpuMesh>,
    up_ms: f32,
    cur: Option<sr_render::MeshUpload>,
    tex: Option<sr_render::TextureUpload>,
    skipped: u32, // load30: frames the mesh step was skipped for budget
}

/// world: the global always-loaded chunk holding the sea surface tiles.
const SEA_CHUNK: &str = "sr_alwaysload01.bbchunk_xbox2";

impl World {
    /// coord123 CREATOR123 (#110): streamed chunks still waiting to go up to the GPU (accepted, not uploaded yet).
    /// perf147 LODWAIT147: settled() for a plan made within 20 m of `pos` (right after a teleport the last plan is
    /// still the old place, whose wanted set may all be resident).
    pub fn settled_here147(&self, pos: Vec3) -> bool {
        self.last_plan_pos.distance(pos) < 20.0 && self.settled(pos)
    }

    pub fn uploads_waiting123(&self) -> bool {
        !self.pending.is_empty() || self.staging.is_some()
    }

    pub fn new(assets: Arc<Assets>, names: Vec<(String, Option<(Vec3, Vec3)>)>, radius: f32, workers: usize) -> Self {
        // Fast (header scan or cache); loads that miss textures wait for it.
        assets.start_index();
        let mut slots: Vec<Slot> = Vec::with_capacity(names.len());
        let mut index = HashMap::new();
        for (name, rect) in names {
            if index.contains_key(&lower(&name)) {
                continue;
            }
            index.insert(lower(&name), slots.len());
            slots.push(Slot {
                name,
                rect,
                bounds: None,
                ground: None,
                state: SlotState::Idle,
                probe_failed: false,
                requested: None,
                loads: 0,
                enabled: true,
                variant: false,
                water: None, // world2
                lanes: None, // adopt7
                fails: 0, // load30
                failed_at: None, // load30
                cs107: 0, // tree107
                cs131: Vec::new(), // play131
            });
        }
        let sea = assets.contains(SEA_CHUNK); // world
        Self {
            slots,
            index,
            loader: Loader::new(assets, workers),
            radius,
            never_unload: false,
            start: None,
            pending: VecDeque::new(),
            last_plan: None,
            last_plan_pos: Vec3::splat(f32::MAX),
            uploaded_bytes: 0,
            far: None,
            sea: None,
            sea_pending: false,
            sea_water: None, // world2
            staging: None, // perf15
            max_full: usize::MAX, // perf21
            want: Vec::new(),     // perf21
            lod_since: HashMap::new(), // load30
            s30_log: None,
            s30_tick: None,
            s30_stuck_events: 0,
            s30_stuck_max: 0.0,
            s30_stuck_now: HashSet::new(),
            look121: None, // world121
        }
        .with_sea(sea) // world
    }

    /// world: queue the sea once when streaming city chunks and the file exists.
    fn with_sea(mut self, sea: bool) -> Self {
        let city = self.slots.iter().any(|s| lower(&s.name).starts_with("sr_chunk"));
        if city && sea {
            self.sea_pending = true;
            self.loader.submit(vec![Job::Load(SEA_CHUNK.to_owned())]);
        }
        self
    }

    /// far: start loading the distant (`_al`) layer of every streamed city
    /// chunk on a background thread, nearest to the start position first.
    pub fn start_far(&mut self, assets: Arc<Assets>) {
        let streamed: Vec<String> = self.slots.iter().map(|s| s.name.clone()).collect();
        let sources = crate::far::city_sources(&assets, &streamed);
        let near = match self.start {
            Some(StartHint::Exact { pos, .. }) => Some(pos),
            Some(StartHint::Ground { centre, .. }) => Some(centre),
            None => None,
        };
        self.far = Some(crate::far::FarCity::start(assets, sources, near));
    }

    /// far: receive and upload finished far layers (headless when `renderer` is None).
    fn update_far(&mut self, renderer: Option<&mut Renderer>, budget: Duration) {
        let index = &self.index;
        if let Some(far) = &mut self.far {
            far.update(renderer, budget, |covers| index.get(&lower(covers)).copied());
        }
    }

    /// far: true when the far layer is off or completely loaded.
    pub fn far_done(&self) -> bool {
        self.far.as_ref().is_none_or(|f| f.done())
    }

    /// world2: height of the highest water surface over (x, z) among the
    /// resident chunks and the sea, or `None` where there is no water.
    pub fn water_height_at(&self, x: f32, z: f32) -> Option<f32> {
        let mut best = self.sea_water.as_ref().and_then(|w| w.height_at(x, z));
        for slot in self.slots.iter().filter(|s| s.is_resident()) {
            let Some(w) = &slot.water else { continue };
            if let Some(h) = w.height_at(x, z) {
                best = Some(best.map_or(h, |b: f32| b.max(h)));
            }
        }
        best
    }

    /// mods176: resident chunks (file name, bounds) for the modder tools.
    pub fn resident176(&self) -> impl Iterator<Item = (&str, Option<(Vec3, Vec3)>)> {
        self.slots.iter().filter(|s| s.is_resident()).map(|s| (s.name.as_str(), s.bounds))
    }

    pub fn loaded_count(&self) -> usize {
        self.slots.iter().filter(|s| s.is_resident()).count()
    }

    pub fn failed_count(&self) -> usize {
        self.slots.iter().filter(|s| matches!(s.state, SlotState::Failed) || s.probe_failed).count()
    }

    pub fn unprobed_count(&self) -> usize {
        self.slots
            .iter()
            .filter(|s| s.stream_box().is_none() && !s.probe_failed && !matches!(s.state, SlotState::Failed))
            .count()
    }

    /// Everything to draw: resident full chunks, then the far (`_al`) layers
    /// of the chunks that are not resident (the game's AL draw table rule).
    pub fn meshes(&self) -> impl Iterator<Item = &GpuMesh> {
        self.chunk_meshes()
            .chain(self.far.iter().flat_map(move |f| f.visible(move |i| self.slots[i].is_resident())))
            .chain(self.sea.iter()) // world
    }

    /// Resident full chunks only.
    pub fn chunk_meshes(&self) -> impl Iterator<Item = &GpuMesh> {
        let hide = CS_HIDE107.load(std::sync::atomic::Ordering::Relaxed); // tree107
        let cam = if hide { CS_CAM131.lock().ok().and_then(|g| *g).map(Vec3::from) } else { None }; // play131 CSCAM131
        let pad = Vec3::splat(if cspad131_on() { 1.0 } else { 0.0 }); // play131b CSPAD131
        let wall138 = hide && CS_WALL138.load(std::sync::atomic::Ordering::Relaxed); // world138 CSWALL138
        self.slots.iter().flat_map(move |s| {
            let m: &[GpuMesh] = match &s.state { SlotState::Loaded(m) => m.as_slice(), _ => &[] };
            let n = m.len();
            let end = if hide { n.saturating_sub(s.cs107) } else { n };
            let a131 = n.saturating_sub(s.cs107 + s.cs131.len()); // play131: first CSCAM131 part
            m[..end].iter().enumerate().filter(move |(j, _)| {
                /* play131 CSCAM131: skip the object part while the cutscene camera is inside its box */
                !(*j >= a131 && cam.is_some_and(|c| s.cs131.get(*j - a131).is_some_and(|(lo, hi)| c.cmpge(*lo - pad).all() && c.cmple(*hi + pad).all())))
                    && !(wall138 && *j == a131 && !s.cs131.is_empty()) /* world138 CSWALL138: CH_DexIntWall01b */
            }).map(|(_, g)| g)
        })
    }

    pub fn triangles(&self) -> usize {
        self.meshes().map(|m| m.triangles).sum()
    }

    /// Union of the known geometry bounds, else of the streaming rectangles
    /// (with a nominal street-level height).
    pub fn combined_bounds(&self) -> Option<(Vec3, Vec3)> {
        let union = |it: &mut dyn Iterator<Item = (Vec3, Vec3)>| {
            let first = it.next()?;
            Some(it.fold(first, |(lo, hi), (a, b)| (lo.min(a), hi.max(b))))
        };
        union(&mut self.slots.iter().filter_map(|s| s.bounds).filter(|(a, b)| a != b)).or_else(|| {
            union(&mut self.slots.iter().filter_map(|s| s.rect).map(|(a, b)| {
                (Vec3::new(a.x, NOMINAL_Y.0, a.z), Vec3::new(b.x, NOMINAL_Y.1, b.z))
            }))
        })
    }

    /// Start point for the camera: the scene's own start (city), else the
    /// chunk nearest the centre of the scene at its estimated street height.
    pub fn start_hint(&self) -> Option<StartHint> {
        if self.start.is_some() {
            return self.start;
        }
        let (lo, hi) = self.combined_bounds()?;
        let c = (lo + hi) * 0.5;
        let s = self
            .slots
            .iter()
            .filter(|s| s.bounds.is_some() && s.ground.is_some())
            .min_by(|a, b| {
                let d = |s: &Slot| {
                    let (l, h) = s.bounds.unwrap_or_default();
                    ((l + h) * 0.5 - c).truncate().length()
                };
                d(a).total_cmp(&d(b))
            })?;
        let (l, h) = s.bounds?;
        Some(StartHint::Ground { centre: (l + h) * 0.5, ground: s.ground? })
    }

    /// Distance from `pos` to a slot's streaming box, and to its centre (x/z)
    /// as a tie-breaker when the camera is inside several boxes.
    fn distance(&self, s: &Slot, pos: Vec3) -> Option<(f32, f32)> {
        if !s.enabled {
            return None;
        }
        let (lo, hi) = s.stream_box()?;
        let c = Vec3::new((lo.x + hi.x) * 0.5, pos.y, (lo.z + hi.z) * 0.5);
        Some((aabb_distance(pos, lo, hi), c.distance(pos)))
    }

    /// The chunks that should be resident at `pos`, nearest first.
    pub fn wanted_at(&self, pos: Vec3) -> Vec<(usize, f32)> {
        let mut v: Vec<(usize, f32, f32)> = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let (d, dc) = self.distance(s, pos)?;
                (d <= self.radius).then_some((i, d, dc))
            })
            .collect();
        v.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)));
        if self.max_full != usize::MAX && !self.never_unload {
            return self.capped(pos, v); // perf21
        }
        v.into_iter().map(|(i, d, _)| (i, d)).collect()
    }

    /// perf21: keep the `max_full` best detailed chunks: nearest geometry bounds (the
    /// streaming rect until the chunk was loaded once), then nearest centre; resident or
    /// in-flight chunks get a 60 m bonus so a boundary does not thrash. Variants
    /// (interiors) come with their base chunk only.
    fn capped(&self, pos: Vec3, v: Vec<(usize, f32, f32)>) -> Vec<(usize, f32)> {
        let s30 = stream30(); // load30
        let ahead = self.ahead121(pos); // world121 (#46)
        let key = |i: usize| {
            let s = &self.slots[i];
            // load30: before the first load use the chunk's _al layer box (same footprint as the
            // geometry) instead of the 800-1300 m trigger rect, which is 0 m away for ~6 chunks.
            let geo = if s30 { s.bounds.or_else(|| self.al_bounds(i)) } else { s.bounds };
            let Some(b) = geo.or(s.rect) else { return f32::MAX };
            let (mut bd, cd) = xz_dist(pos, b);
            if s30 && let Some(g) = self.geo_dist(i, pos) { bd = g; } // load30: footprint distance
            if let Some(a) = ahead { bd = bd.min(self.geo_dist(i, a).unwrap_or_else(|| xz_dist(a, b).0) + 20.0); } // world121 (#46): lookahead (+20 m: the chunk you are in still wins ties)
            // s22-startup_hitch: 60 m was crossed in ~1.4 s at the air benchmark
            // speed, causing a loaded chunk to be evicted and requested again.
            // load30: 220 m let three resident chunks behind a moving car outrank the chunk the car is
            // in (it stayed _al until the old ones were 200+ m away). Retention of the old detail is
            // done by capped_out (resident until radius + CAP_HYSTERESIS), so a small bonus is enough.
            let sticky = if s30 {
                if s.is_resident() { 40.0 } else if matches!(s.state, SlotState::Queued) { 30.0 } else { 0.0 }
            } else if s.is_resident() { 220.0 } else if matches!(s.state, SlotState::Queued) { 120.0 } else { 0.0 };
            bd + 0.25 * cd - sticky
        };
        let mut base: Vec<(usize, f32, f32)> = v.iter().filter(|e| !self.slots[e.0].variant).map(|&(i, d, _)| (i, d, key(i))).collect();
        base.sort_by(|a, b| a.2.total_cmp(&b.2));
        // load30: chunks whose geometry is within NEAR30 always come in (never an _al chunk next to the camera).
        let must: Vec<(usize, f32, f32)> = if s30 { base.iter().skip(self.max_full).filter(|e| self.geo_dist(e.0, pos).is_some_and(|d| d <= NEAR30) || ahead.is_some_and(|a| self.geo_dist(e.0, a).is_some_and(|d| d <= NEAR30 * 0.5))).take(MUST_EXTRA30).copied().collect() } else { Vec::new() }; // world121: + chunks the lookahead point is in
        base.truncate(self.max_full);
        base.extend(must);
        let chosen: Vec<&str> = base.iter().map(|e| self.slots[e.0].name.as_str()).collect();
        let mut out: Vec<(usize, f32)> = base.iter().map(|e| (e.0, e.1)).collect();
        for &(i, d, _) in &v {
            let s = &self.slots[i];
            if s.variant && (variant_base(&s.name).is_none_or(|b| chosen.iter().any(|c| lower(c) == b)) || crate::interiors::alone154(s.name.trim_end_matches(".bbchunk_xbox2"), pos)) { // int154: an interior you stand in does not need its base chunk
                out.push((i, d));
            }
        }
        out.sort_by(|a, b| a.1.total_cmp(&b.1));
        out
    }

    /// perf21: true when a capped plan no longer wants slot `i`.
    fn capped_out(&self, i: usize, pos: Vec3) -> bool {
        if self.max_full == usize::MAX || self.never_unload || self.last_plan.is_none() || self.want.contains(&i) {
            return false;
        }
        // s22-startup_hitch: retain the old resident detail until it is well
        // outside the trigger radius; this is independent of the cap winner.
        let s = &self.slots[i];
        if stream30() {
            // load30: the old rect test (radius + 180 m from an 800-1300 m trigger rect) kept every chunk
            // ever loaded within ~1.5 km (10 resident after one drive, fps -35 %). Keep the old detail
            // while its footprint is within KEEP30 of the camera.
            return !(s.is_resident() && self.geo_dist(i, pos).is_some_and(|d| d <= KEEP30));
        }
        !(s.is_resident() && self.distance(s, pos).is_some_and(|(d, _)| d <= self.radius + CAP_HYSTERESIS))
    }

    /// load30: union of the `_al` far-layer boxes standing for slot `i` (geometry footprint before first load).
    fn al_bounds(&self, i: usize) -> Option<(Vec3, Vec3)> {
        let far = self.far.as_ref()?;
        far.layers.iter().filter(|l| l.slot == Some(i)).map(|l| l.bounds).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    /// load30: x/z distance from `pos` to slot `i`'s geometry: nearest occupied cell of its `_al` layer
    /// footprint (chunk boxes overlap by hundreds of metres), else its box; None when unknown.
    fn geo_dist(&self, i: usize, pos: Vec3) -> Option<f32> {
        let s = &self.slots[i];
        if !s.enabled {
            return None;
        }
        if let Some(far) = &self.far {
            let d = far.layers.iter().filter(|l| l.slot == Some(i) && !l.cells.is_empty()).map(|l| crate::far::cells_dist(&l.cells, pos.x, pos.z)).fold(f32::MAX, f32::min);
            if d < f32::MAX {
                return Some(d);
            }
        }
        s.bounds.or_else(|| self.al_bounds(i)).map(|b| xz_dist(pos, b).0)
    }

    /// load30: metric "in-range chunks stuck at LOD": every enabled exterior chunk whose geometry is within
    /// STUCK_RANGE30 of `pos` but not resident; logged every 2 s while any exist, stuck = > STUCK_SECS30.
    fn stuck_metric(&mut self, pos: Vec3) {
        if self.never_unload || self.s30_tick.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) {
            return;
        }
        let now = Instant::now();
        self.s30_tick = Some(now);
        let mut near: Vec<usize> = Vec::new();
        for i in 0..self.slots.len() {
            let s = &self.slots[i];
            if s.variant || s.is_resident() {
                continue;
            }
            if self.geo_dist(i, pos).is_some_and(|d| d <= STUCK_RANGE30) {
                near.push(i);
            }
        }
        self.lod_since.retain(|i, _| near.contains(i));
        let mut stuck = 0;
        for &i in &near {
            let age = self.lod_since.entry(i).or_insert(now).elapsed().as_secs_f32();
            if age > STUCK_SECS30 {
                stuck += 1;
                self.s30_stuck_max = self.s30_stuck_max.max(age);
                if self.s30_stuck_now.insert(i) {
                    self.s30_stuck_events += 1;
                }
            }
        }
        self.s30_stuck_now.retain(|i| near.contains(i));
        if !near.is_empty() && self.s30_log.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
            self.s30_log = Some(now);
            let list: Vec<String> = near
                .iter()
                .map(|&i| {
                    let s = &self.slots[i];
                    let st = match s.state { SlotState::Idle => "idle", SlotState::Queued => "queued", SlotState::Failed => "failed", _ => "res" };
                    format!("{} {:.0}m {st} {:.1}s{}", s.name.trim_end_matches(".bbchunk_xbox2"), self.geo_dist(i, pos).unwrap_or(-1.0), self.lod_since.get(&i).map_or(0.0, |t| t.elapsed().as_secs_f32()), if self.want.contains(&i) { " want" } else { "" })
                })
                .collect();
            let res = self.slots.iter().filter(|s| s.is_resident() && !s.variant).count();
            log::info!("stream30: near-at-LOD {} stuck(>{STUCK_SECS30}s) {stuck} events {} max {:.1}s resident {res} pending {} staging {} | {}", near.len(), self.s30_stuck_events, self.s30_stuck_max, self.pending.len(), self.staging.is_some(), list.join(", "));
        }
    }

    /// Unload far chunks and recompute the job queue for the camera position.
    pub fn plan(&mut self, pos: Vec3) {
        // Jobs nobody started: give them back so they can be re-prioritised.
        let mut requeue = Vec::new(); // world: the sea job is not a slot
        for job in self.loader.take_queued() {
            if lower(job.name()) == SEA_CHUNK {
                requeue.push(job);
                continue;
            }
            if let Some(&i) = self.index.get(&lower(job.name())) {
                self.slots[i].state = SlotState::Idle;
                self.slots[i].requested = None;
            }
        }
        // load30: a failed full load is retried (8 s later, up to 3 times) instead of leaving the chunk _al forever.
        if stream30() {
            for s in self.slots.iter_mut() {
                if matches!(s.state, SlotState::Failed) && s.fails < 3 && s.failed_at.is_some_and(|t| t.elapsed() > Duration::from_secs(8)) {
                    log::info!("stream30: retry {} (failed {}x)", s.name, s.fails);
                    s.state = SlotState::Idle;
                    s.probe_failed = false;
                }
            }
        }
        // mission: switched-off variants go even when nothing else unloads.
        for s in self.slots.iter_mut().filter(|s| !s.enabled && s.is_resident()) {
            log::info!("unloaded {} (variant off)", s.name);
            s.state = SlotState::Idle;
        }
        // perf21: the capped set; a resident chunk outside it is unloaded only once every
        // wanted chunk is up (its detail stays on screen until the new chunk replaces it).
        let wanted_now = self.wanted_at(pos);
        self.want = wanted_now.iter().map(|w| w.0).collect();
        let all_up = self.want.iter().all(|&i| matches!(self.slots[i].state, SlotState::Loaded(_) | SlotState::Ready { .. } | SlotState::Failed));
        if !self.never_unload {
            let keep = self.radius * 1.25;
            for i in 0..self.slots.len() {
                let far = self.distance(&self.slots[i], pos).is_none_or(|(d, _)| d > keep);
                let far = far || !self.slots[i].enabled; // mission
                let far = far || (all_up && self.capped_out(i, pos)); // perf21 // s22-startup_hitch
                let s = &mut self.slots[i];
                if s.is_resident() && far {
                    log::info!("unloaded {}", s.name);
                    // Dropping the GpuMesh frees its buffers; textures go
                    // with the last mesh that uses them.
                    s.state = SlotState::Idle;
                }
            }
        }
        let mut jobs: Vec<Job> = requeue;
        jobs.extend(
            wanted_now.into_iter().filter(|&(i, _)| matches!(self.slots[i].state, SlotState::Idle)).map(|(i, _)| Job::Load(self.slots[i].name.clone())),
        );
        jobs.extend(
            self.slots
                .iter()
                .filter(|s| s.enabled && matches!(s.state, SlotState::Idle) && s.stream_box().is_none() && !s.probe_failed)
                .map(|s| Job::Probe(s.name.clone())),
        );
        let now = Instant::now();
        for job in &jobs {
            if let Some(&i) = self.index.get(&lower(job.name())) {
                self.slots[i].state = SlotState::Queued;
                self.slots[i].requested.get_or_insert(now);
            }
        }
        self.loader.submit(jobs);
        self.last_plan = Some(now);
        self.last_plan_pos = pos;
    }

    /// mission: the variant chunks (interiors such as `sr_chunk13_LC1`) to
    /// stream next to their base chunk; every other variant added earlier is
    /// switched off. A variant gets its base chunk's streaming rectangle (the
    /// city index gives variants their parent's rectangle too).
    pub fn set_variants(&mut self, stems: &[String]) {
        let wanted: Vec<String> = stems.iter().map(|s| format!("{}.bbchunk_xbox2", lower(s))).collect();
        let mut changed = false;
        for s in self.slots.iter_mut().filter(|s| s.variant) {
            let on = wanted.contains(&lower(&s.name));
            changed |= s.enabled != on;
            s.enabled = on;
        }
        for file in wanted {
            if self.index.contains_key(&file) {
                continue;
            }
            let stem = file.trim_end_matches(".bbchunk_xbox2");
            // interior9: base = first two '_' segments (sr_chunk08_vk4a_lobby -> sr_chunk08)
            let base = { let mut it = stem.splitn(3, '_'); match (it.next(), it.next(), it.next()) { (Some(a), Some(b), Some(_)) => Some(format!("{a}_{b}.bbchunk_xbox2")), _ => None } };
            let rect = base.and_then(|b| self.index.get(&b).and_then(|&i| self.slots[i].rect));
            log::info!("world: variant {file} streamed (rect from base: {})", rect.is_some());
            self.index.insert(file.clone(), self.slots.len());
            self.slots.push(Slot {
                name: file,
                rect,
                bounds: None,
                ground: None,
                state: SlotState::Idle,
                probe_failed: false,
                requested: None,
                loads: 0,
                enabled: true,
                variant: true,
                water: None, // world2
                lanes: None, // adopt7
                fails: 0, // load30
                failed_at: None, // load30
                cs107: 0, // tree107
                cs131: Vec::new(), // play131
            });
            changed = true;
        }
        if changed {
            self.last_plan = None;
        }
    }

    /// Streaming boxes of the chunks that get collision (switched-off variants left out).
    pub fn collision_boxes(&self) -> impl Iterator<Item = (&str, Option<(Vec3, Vec3)>)> {
        self.slots.iter().filter(|s| s.enabled).map(|s| (s.name.as_str(), s.rect.or(s.bounds)))
    }

    /// Receive loader results, upload within `budget`, re-plan periodically.
    /// world121 (#46): camera position LOOK121_SECS ahead (None when off / standing).
    fn ahead121(&self, pos: Vec3) -> Option<Vec3> {
        let (_, _, v) = self.look121?;
        let d = Vec3::new(v.x, 0.0, v.z) * LOOK121_SECS;
        let l = d.length();
        (look121() && stream30() && l > 15.0).then(|| pos + d * (l.min(LOOK121_MAX) / l))
    }

    pub fn update(&mut self, pos: Vec3, renderer: &mut Renderer, budget: Duration) {
        let start = Instant::now();
        if look121() { // world121 (#46): smoothed camera velocity (teleports > 60 m reset it)
            let now = Instant::now();
            self.look121 = Some(match self.look121 {
                Some((p, t, v)) => {
                    let dt = now.duration_since(t).as_secs_f32();
                    if dt < 0.05 { (p, t, v) } else if pos.distance(p) > 60.0 || dt > 1.0 { (pos, now, Vec3::ZERO) } else { (pos, now, v.lerp((pos - p) / dt, (dt / 0.5).min(1.0))) }
                }
                None => (pos, now, Vec3::ZERO),
            });
        }
        let mut changed = false;
        while let Some(l) = self.loader.try_recv() {
            changed |= self.accept(l);
        }
        crate::perf15::sub("w.accept", start.elapsed().as_secs_f32() * 1000.0); // perf15
        // perf15: textures go up a few per frame within `budget`; the chunk's mesh
        // goes up alone in a later frame (at most one mesh per frame).
        let mut uploaded = 0;
        loop {
            if self.staging.is_none() {
                let Some(l) = self.pending.pop_front() else { break };
                if self.will_drop(&l, pos) || !matches!(l, Loaded::Mesh { .. }) {
                    self.upload(l, Some(renderer), pos); // dropped / not a mesh: cheap
                    uploaded += 1;
                    continue;
                }
            self.staging = Some(Staging { l, next: 0, held: Vec::new(), gpu: Vec::new(), up_ms: 0.0, cur: None, tex: None, skipped: 0 });
            }
            let t = Instant::now();
            let Some(st) = self.staging.as_mut() else { break };
            let Loaded::Mesh { textures, .. } = &st.l else { break };
            while st.next < textures.len() && start.elapsed() < budget {
                if st.tex.is_none() {
                    let data = textures[st.next].clone();
                    match renderer.begin_texture_upload(data) {
                        Ok(t) => { st.held.push(t); st.next += 1; }
                        Err(up) => st.tex = Some(up),
                    }
                }
                if let Some(up) = st.tex.as_mut() {
                    let mut bytes = TEX_BYTES;
                    if let Some(t) = renderer.step_texture_upload(up, &mut bytes) {
                        st.held.push(t);
                        st.tex = None;
                        st.next += 1;
                    } else {
                        break;
                    }
                }
            }
            crate::props_dyn::pin_textures(renderer); // props29: keep the knockable props' textures (no chunk draw holds them)
            crate::perf15::sub("w.tex", t.elapsed().as_secs_f32() * 1000.0);
            // load30: on slow frames (accept/textures > budget/4 every frame) the mesh part never went up and
            // every later chunk waited behind this one; after 3 skipped frames one part goes up anyway.
            let starved = stream30() && st.next >= textures.len() && uploaded == 0 && st.skipped >= 3;
            if !starved && (st.next < textures.len() || uploaded > 0 || start.elapsed() > budget / 4) {
                if st.next >= textures.len() { st.skipped += 1; }
                break; // budget spent: the rest (or the mesh) next frame
            }
            st.skipped = 0; // load30
            // perf15: one mesh part per frame; the chunk shows when its last part is up.
            let t = Instant::now();
            if let Loaded::Mesh { prep: Some(prep), .. } = &mut st.l
                && (st.cur.is_some() || !prep.parts.is_empty())
            {
                // perf15: vertex/index bytes go up PART_BYTES per frame (render15 staged API).
                if st.cur.is_none() {
                    st.cur = Some(renderer.begin_mesh_upload(prep.parts.remove(0)));
                    crate::perf15::sub("w.pbeg", t.elapsed().as_secs_f32() * 1000.0); // perf23: buffer creation cost
                }
                if let Some(up) = st.cur.as_mut() {
                    let mut bytes = PART_BYTES;
                    if renderer.step_mesh_upload(up, &mut bytes)
                        && let Some(up) = st.cur.take()
                    {
                        let tf = Instant::now(); // perf23
                        st.gpu.extend(renderer.finish_mesh_upload(up));
                        crate::perf15::sub("w.pfin", tf.elapsed().as_secs_f32() * 1000.0); // perf23
                    }
                }
                st.up_ms += t.elapsed().as_secs_f32() * 1000.0;
                crate::perf15::sub("w.part", t.elapsed().as_secs_f32() * 1000.0);
                break;
            }
            let Some(st) = self.staging.take() else { break };
            let staged = st.gpu.len();
            self.upload_parts(st.l, Some(renderer), pos, st.gpu, st.up_ms);
            drop(st.held);
            let _ = staged;
            crate::perf15::sub("w.mesh", t.elapsed().as_secs_f32() * 1000.0);
            uploaded += 1;
            break;
        }
        // far: near chunks first; far layers get what is left (at least one per frame).
        let t = Instant::now(); // perf15
        self.update_far(Some(renderer), budget.saturating_sub(start.elapsed()));
        crate::perf15::sub("w.far", t.elapsed().as_secs_f32() * 1000.0); // perf15
        let t = Instant::now(); // perf15
        self.maybe_replan(pos, changed || uploaded > 0);
        crate::perf15::sub("w.replan", t.elapsed().as_secs_f32() * 1000.0); // perf15
        self.stuck_metric(pos); // load30
    }

    /// Headless version of [`World::update`]: results are marked `Ready`.
    pub fn update_headless(&mut self, pos: Vec3) {
        let mut changed = false;
        while let Some(l) = self.loader.try_recv() {
            changed |= self.accept(l);
        }
        while let Some(l) = self.pending.pop_front() {
            self.upload(l, None, pos);
            changed = true;
        }
        self.update_far(None, Duration::from_millis(50));
        self.maybe_replan(pos, changed);
    }

    fn maybe_replan(&mut self, pos: Vec3, changed: bool) {
        let replan = match self.last_plan {
            None => true,
            Some(t) => {
                changed
                    || (t.elapsed() > Duration::from_millis(250) && pos.distance(self.last_plan_pos) > 10.0)
                    || t.elapsed() > Duration::from_secs(2)
            }
        };
        if replan {
            self.plan(pos);
        }
    }

    /// scene24: every switched-on variant chunk (cutscene / mission interior) with a streaming rectangle is
    /// resident (or failed). Cutscene warm-up waits for this so lc01 does not open on the outside of the church.
    pub fn variants_ready(&self) -> bool {
        self.slots.iter().filter(|s| s.variant && s.enabled && s.rect.is_some()).all(|s| matches!(s.state, SlotState::Loaded(_) | SlotState::Ready { .. } | SlotState::Failed))
    }

    /// load30: the detail the last plan wants is up (every wanted chunk resident or failed, nothing waiting for
    /// upload) and no exterior chunk within STUCK_RANGE30 of `pos` is drawn as its `_al` layer. Cutscene warm-up
    /// keeps the screen black until this holds (no chunk pop-in in the opening shot).
    pub fn settled(&self, pos: Vec3) -> bool {
        if self.last_plan.is_none() || !self.pending.is_empty() || self.staging.is_some() {
            return false;
        }
        let wanted_up = self.want.iter().all(|&i| matches!(self.slots[i].state, SlotState::Loaded(_) | SlotState::Ready { .. } | SlotState::Failed));
        wanted_up && !(0..self.slots.len()).any(|i| !self.slots[i].variant && !self.slots[i].is_resident() && !matches!(self.slots[i].state, SlotState::Failed) && self.geo_dist(i, pos).is_some_and(|d| d <= STUCK_RANGE30))
    }

    /// True when nothing is queued, loading or waiting for upload.
    pub fn idle(&self) -> bool {
        self.pending.is_empty() && !self.sea_pending && !self.slots.iter().any(|s| matches!(s.state, SlotState::Queued))
    }

    /// Blocking: load everything near `pos` (screenshot / plan mode).
    /// `renderer` = None loads without a GPU (slots become `Ready`).
    pub fn load_all_near(&mut self, pos_fn: impl Fn(&World) -> Vec3, mut renderer: Option<&mut Renderer>, timeout: Duration) {
        let start = Instant::now();
        loop {
            let pos = pos_fn(self);
            self.plan(pos);
            if self.idle() {
                break;
            }
            while !self.idle() {
                if start.elapsed() > timeout {
                    log::warn!("load timeout");
                    return;
                }
                if let Some(l) = self.loader.recv_timeout(Duration::from_millis(100)) {
                    self.accept(l);
                }
                while let Some(l) = self.pending.pop_front() {
                    self.upload(l, renderer.as_deref_mut(), pos);
                    if let Some(r) = renderer.as_deref() {
                        r.wait_idle(); // release staging memory per chunk (GPU OOM otherwise)
                    }
                }
                self.update_far(renderer.as_deref_mut(), Duration::from_millis(50));
            }
        }
        // far: the screenshot / plan also waits for the far layer.
        while !self.far_done() {
            if start.elapsed() > timeout {
                log::warn!("far: load timeout");
                return;
            }
            self.update_far(renderer.as_deref_mut(), Duration::from_millis(200));
            std::thread::sleep(Duration::from_millis(20));
        }
        if let Some(far) = &self.far {
            let hidden = far.hidden_count(|i| self.slots[i].is_resident());
            log::info!("far: {} distant layers drawn, {hidden} hidden by their resident full chunk", far.layers.len() - hidden);
        }
    }

    /// Returns true when slot states changed in a way that needs a re-plan.
    fn accept(&mut self, l: Loaded) -> bool {
        let name = match &l {
            Loaded::Bounds { name, .. } | Loaded::Mesh { name, .. } | Loaded::Failed { name, .. } => lower(name),
        };
        if name == SEA_CHUNK {
            // world: the sea is not a slot.
            match l {
                Loaded::Mesh { .. } => self.pending.push_back(l),
                Loaded::Failed { error, .. } => {
                    log::warn!("sea: {error}");
                    self.sea_pending = false;
                }
                Loaded::Bounds { .. } => {}
            }
            return false;
        }
        let Some(&i) = self.index.get(&name) else { return false };
        let slot = &mut self.slots[i];
        match l {
            Loaded::Bounds { min, max, ground, .. } => {
                slot.bounds = Some((min, max));
                slot.ground = Some(ground);
                slot.state = SlotState::Idle;
                slot.requested = None;
                true
            }
            Loaded::Failed { error, .. } => {
                log::warn!("skipping {}: {error}", slot.name);
                slot.probe_failed = true;
                slot.state = SlotState::Failed;
                slot.fails += 1; // load30
                slot.failed_at = Some(Instant::now());
                true
            }
            mesh @ Loaded::Mesh { .. } => {
                self.pending.push_back(mesh);
                false
            }
        }
    }

    /// perf15: the same "arrived but no longer near" test as `upload`, before any GPU work.
    fn will_drop(&self, l: &Loaded, pos: Vec3) -> bool {
        let Loaded::Mesh { name, .. } = l else { return false };
        if self.never_unload || lower(name) == SEA_CHUNK {
            return false;
        }
        let Some(&i) = self.index.get(&lower(name)) else { return false };
        let s = &self.slots[i];
        let far = self.distance(s, pos).is_none_or(|(d, _)| d > self.radius * 1.25);
        let far = far || self.capped_out(i, pos); // perf21 // s22-startup_hitch
        far && !(s.bounds.is_none() && s.rect.is_none())
    }

    fn upload(&mut self, l: Loaded, renderer: Option<&mut Renderer>, pos: Vec3) {
        self.upload_parts(l, renderer, pos, Vec::new(), 0.0); // perf15
    }

    /// perf15: finish a chunk. `done` = parts already uploaded on earlier frames
    /// (`up_ms` their upload time); parts still in the prep are uploaded now.
    fn upload_parts(&mut self, l: Loaded, renderer: Option<&mut Renderer>, pos: Vec3, mut done: Vec<GpuMesh>, up_ms: f32) {
        let Loaded::Mesh { name, mesh, textures, millis, lanes, prep } = l else { return };
        if lower(&name) == SEA_CHUNK || prep.is_none() {
            // world: always-drawn sea, never unloaded.
            self.sea_pending = false;
            self.sea_water = crate::water::WaterSurface::from_mesh(&mesh); // world2
            if let Some(w) = &self.sea_water {
                log::info!("sea water: {} tris, y {:.2}..{:.2}, {:.4} uv/m", w.triangles(), w.min_height, w.max_height, w.uv_per_metre);
            }
            if let Some(renderer) = renderer {
                let _held: Vec<_> = textures.iter().map(|t| renderer.upload_texture(t)).collect();
                self.sea = renderer.upload_mesh(&mesh);
            }
            log::info!("sea: {} triangles, {} draws, load {millis} ms", mesh.indices.len() / 3, mesh.draws.len());
            return;
        }
        let Some(mut prep) = prep else { return };
        let Some(&i) = self.index.get(&lower(&name)) else { return };
        let parts_total = done.len() + prep.parts.len(); // tree107: all parts incl. the cutscene-hidden trailing ones
        self.slots[i].lanes = lanes.map(std::sync::Arc::new); // adopt7
        let (min, max) = prep.bounds;
        let new_bounds = self.slots[i].bounds.is_none();
        self.slots[i].bounds = Some((min, max));
        if self.slots[i].ground.is_none() {
            self.slots[i].ground = prep.ground;
        }
        let waited = self.slots[i].requested.take().map(|t| t.elapsed().as_millis()).unwrap_or(0);
        let far = self.distance(&self.slots[i], pos).is_none_or(|(d, _)| d > self.radius * 1.25);
        let far = far || self.capped_out(i, pos); // perf21 // s22-startup_hitch
        if !self.never_unload && far && !(new_bounds && self.slots[i].rect.is_none()) {
            log::info!("{name}: arrived but no longer near, dropped");
            self.slots[i].state = SlotState::Idle;
            return;
        }
        let tex_bytes: usize = textures.iter().map(|t| t.byte_size()).sum();
        self.slots[i].loads += 1;
        self.slots[i].water = prep.water.take().map(std::sync::Arc::new); // world2; perf15: built on the loader
        if let Some(w) = &self.slots[i].water {
            log::info!("{name}: water {} tris, y {:.2}..{:.2}, {:.4} uv/m", w.triangles(), w.min_height, w.max_height, w.uv_per_metre);
        }
        let Some(renderer) = renderer else {
            log::info!(
                "ready {name}: {} tris, {} draws, {} textures ({:.1} MB), load {millis} ms, {waited} ms after request",
                prep.triangles,
                prep.draws,
                textures.len(),
                tex_bytes as f32 / 1048576.0
            );
            self.slots[i].state = SlotState::Ready { triangles: prep.triangles };
            return;
        };
        let t = Instant::now();
        // Keep the textures alive (Arc) until the mesh holds them.
        // perf15: a staged chunk (done non-empty) already holds its textures.
        let _held: Vec<_> = if done.is_empty() { textures.iter().map(|t| renderer.upload_texture(t)).collect() } else { Vec::new() };
        crate::props_dyn::pin_textures(renderer); // props29
        for p in prep.parts.drain(..) {
            // perf15: blocking path (screenshots / load_all_near): whole part at once.
            let mut up = renderer.begin_mesh_upload(p);
            let mut bytes = usize::MAX;
            renderer.step_mesh_upload(&mut up, &mut bytes);
            done.extend(renderer.finish_mesh_upload(up));
        }
        let n_tex = textures.len();
        std::thread::spawn(move || drop(textures)); // perf15: free ~40 MB of CPU data off the main thread
        if done.is_empty() {
            log::warn!("{name}: empty mesh");
            self.slots[i].state = SlotState::Failed;
            self.slots[i].fails = 3; // load30: empty is not transient
            return;
        }
        self.uploaded_bytes += done.iter().map(|g| g.bytes).sum::<usize>() + tex_bytes;
        log::info!(
            "loaded {name}: {} tris, {} draws, {} parts, {} textures ({:.1} MB), load {millis} ms, upload {:.0} ms, {waited} ms after request",
            prep.triangles,
            prep.draws,
            done.len(),
            n_tex,
            tex_bytes as f32 / 1048576.0,
            up_ms + t.elapsed().as_secs_f32() * 1000.0
        );
        // tree107: trailing parts are the cutscene-hidden trees only if every part arrived (else hide nothing).
        self.slots[i].cs107 = if done.len() == parts_total { prep.cs107 } else { 0 };
        self.slots[i].cs131 = if done.len() == parts_total { std::mem::take(&mut prep.cs131) } else { Vec::new() }; // play131
        self.slots[i].state = SlotState::Loaded(done);
    }

    /// adopt7: lane graphs of the resident chunks (traffic follows chunk streaming).
    pub fn traffic_lanes(&self) -> impl Iterator<Item = (&str, &std::sync::Arc<sr_ai::roads::LaneGraph>)> {
        self.slots.iter().filter(|s| s.is_resident()).filter_map(|s| s.lanes.as_ref().map(|g| (s.name.as_str(), g)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capped_release_margin_exceeds_old_sticky_window() {
        assert!(CAP_HYSTERESIS > 60.0);
        assert_eq!(TEX_BYTES, 1 << 20);
    }
}
