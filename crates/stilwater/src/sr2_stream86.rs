// SPDX-License-Identifier: Apache-2.0
//! stream86 (session 86): asynchronous SR2 city streaming (STILWATER_STREAM86, default ON, =0 old; notes docs/agent_notes/stream86.md).
//!
//! boat85 decoded the mid ring (310..900 m) on ONE worker, 2 chunks in flight, nearest first, and every near-ring (< 310 m) full
//! chunk was still installed synchronously on the main thread (read + decode + texture decode + collision BVH = 100-700 ms hitches);
//! cutscenes widened that synchronous ring to 600 m (3.6 s freeze at TSSP01-02). Here:
//!  - N worker threads (STILWATER_STREAM86_THREADS, default cores-2 clamped 2..3; at most `threads` decoded chunks in RAM at once) share ONE priority queue that the main thread
//!    re-sorts on every stream pass (distance from the point the camera will be at in STILWATER_STREAM86_AHEAD s, view direction);
//!  - near-ring chunks are async too: the worker reads, decodes, decodes the full-res textures and builds the collision BVH
//!    (sr_physics::StaticShape); the main thread only uploads (time-sliced, STILWATER_STREAM86_UP ms per frame) and inserts the shape;
//!    meanwhile the district shows its mid-ring chunk (if resident) or its `_al` (with collision);
//!  - only districts closer than STILWATER_STREAM86_SYNC m (default 60) are still installed synchronously (the ground under the player);
//!  - textures already resident are not decoded again (shared key set).
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

fn envf(k: &str, d: f32) -> f32 { std::env::var(k).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d) }

/// stream86: master switch STILWATER_STREAM86 (default ON, =0 old boat85 single-worker mid ring + sync near ring).
pub(crate) fn on() -> bool {
    static K: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *K.get_or_init(|| {
        let v = std::env::var("STILWATER_STREAM86").map_or(true, |v| v.trim() != "0");
        log::info!("stream86: on {v} threads {} sync {:.0} m ahead {:.1} s upload {:.1} ms/frame", threads(), sync_r(), ahead(), up_ms());
        v
    })
}
fn threads() -> usize {
    static K: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *K.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        envf("STILWATER_STREAM86_THREADS", cores.saturating_sub(2).clamp(2, 3) as f32).clamp(1., 16.) as usize
    })
}
/// stream86: districts closer than this (m, to the bounds) are installed synchronously when missing (ground under the player).
pub(crate) fn sync_r() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| envf("STILWATER_STREAM86_SYNC", 60.).max(0.))
}
/// stream86: prefetch horizon (s): rings are also filled around camera + velocity * ahead.
pub(crate) fn ahead() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| envf("STILWATER_STREAM86_AHEAD", 3.).clamp(0., 10.))
}
/// stream86: sync radius (m) for teleports / load / cutscene slates (stream_at): the rest of the near ring streams async.
pub(crate) fn tp_sync() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| envf("STILWATER_STREAM86_TPSYNC", 150.).max(0.))
}
fn up_ms() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| envf("STILWATER_STREAM86_UP", 4.).clamp(0.5, 50.))
}
/// stream86: ring hysteresis (m): a resident chunk is kept until it is this much further out than the ring edge.
pub(crate) const HYST: f32 = 60.;
/// stream86: below this distance a pending near chunk shows the district `_al` (collision), not the mid stand-in.
pub(crate) const STANDIN_AL: f32 = 150.;

/// Texture keys known to be resident on the GPU (workers skip decoding them). Pruned by the main thread.
static RES86: Mutex<Option<HashSet<String>>> = Mutex::new(None);
fn res_snapshot() -> HashSet<String> { RES86.lock().map(|g| g.clone().unwrap_or_default()).unwrap_or_default() }
fn res_add<'a>(keys: impl Iterator<Item = &'a String>) { if let Ok(mut g) = RES86.lock() { let s = g.get_or_insert_with(HashSet::new); for k in keys { s.insert(k.clone()); } } }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind { Near, Mid, Far }
impl Kind { fn name(self) -> &'static str { match self { Kind::Near => "near", Kind::Mid => "mid", Kind::Far => "far" } } }
/// stream86: FAR ring outer radius (m to the district bounds; 0 = off): districts between BOAT85_MID and this get a render-only full
/// chunk with only the big instances (STILWATER_STREAM86_FARMIN m) and tiny textures (STILWATER_STREAM86_FARTEX px) = the skyline
/// past 900 m (was flat `_al` ground shells: the 'far away buildings' that never loaded).
pub(crate) fn far_r() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| { let v = envf("STILWATER_STREAM86_FAR", 2000.).clamp(0., 6000.); log::info!("stream86: far ring to {v:.0} m min {:.0} m tex {} px max {}", far_min(), far_tex(), far_max()); v })
}
fn far_min() -> f32 { envf("STILWATER_STREAM86_FARMIN", 14.) } // 24 m left roofs/canopies floating over dropped supports (10749)
fn far_tex() -> usize { envf("STILWATER_STREAM86_FARTEX", 128.).max(8.) as usize }
pub(crate) fn far_max() -> usize {
    static K: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *K.get_or_init(|| envf("STILWATER_STREAM86_FARMAX", 90.) as usize)
}
pub(crate) const FAR_SUFFIX: &str = "|f86";
/// stream86: vertices per GPU upload (a 800k-vertex near chunk took one 30-105 ms upload_mesh frame; now ~6 frames of ~10 ms).
const PART_V: usize = 160_000;
/// stream86: split a mesh by draw index ranges (ranges never share vertices in SR2 chunk decode) into parts of <= `max_v` vertices.
fn split86(mesh: sr_render::MeshData, max_v: usize) -> Vec<sr_render::MeshData> {
    if mesh.positions.len() <= max_v { return vec![mesh]; }
    let mut ranges: Vec<(u32, u32)> = mesh.draws.iter().map(|d| (d.first_index, d.index_count)).collect();
    ranges.sort_unstable(); ranges.dedup();
    let n = mesh.positions.len();
    let mut map = vec![u32::MAX; n];
    let mut parts: Vec<sr_render::MeshData> = Vec::new();
    let mut touched: Vec<usize> = Vec::new();
    let mut remap: HashMap<(u32, u32), (usize, u32, u32)> = HashMap::new();
    let new_part = |parts: &mut Vec<sr_render::MeshData>| { let k = parts.len(); parts.push(sr_render::MeshData { name: if k == 0 { mesh.name.clone() } else { format!("{}#p{k}", mesh.name) }, ..Default::default() }); };
    new_part(&mut parts);
    for (f, c) in ranges {
        let Some(idx) = mesh.indices.get(f as usize..(f + c) as usize) else { continue };
        if parts.last().is_some_and(|p| !p.positions.is_empty() && p.positions.len() + idx.len() > max_v) {
            for &t in &touched { map[t] = u32::MAX; } touched.clear();
            new_part(&mut parts);
        }
        let pi = parts.len() - 1;
        let p = &mut parts[pi];
        let start = p.indices.len() as u32;
        for &i in idx {
            let i = i as usize; if i >= n { continue; }
            if map[i] == u32::MAX {
                map[i] = p.positions.len() as u32; touched.push(i);
                p.positions.push(mesh.positions[i]);
                p.normals.push(mesh.normals.get(i).copied().unwrap_or([0., 1., 0.]));
                p.uvs.push(mesh.uvs.get(i).copied().unwrap_or_default());
                p.uvs1.push(mesh.uvs1.get(i).copied().unwrap_or_default());
                p.uvs2.push(mesh.uvs2.get(i).copied().unwrap_or_default());
            }
            p.indices.push(map[i]);
        }
        remap.insert((f, c), (pi, start, p.indices.len() as u32 - start));
    }
    for d in mesh.draws {
        if let Some(&(pi, f, c)) = remap.get(&(d.first_index, d.index_count)) { let mut d = d; d.first_index = f; d.index_count = c; parts[pi].draws.push(d); }
    }
    parts.retain(|p| !p.draws.is_empty() && !p.indices.is_empty());
    for p in parts.iter_mut() { p.sanitize(); }
    parts
}
/// stream86: vertex-clustering grid (m) for the render-only rings (0 = off): MID default 1 m, FAR default 2.5 m.
fn grid(kind: Kind) -> f32 {
    match kind { Kind::Near => 0., Kind::Mid => envf("STILWATER_STREAM86_MIDGRID", 1.0), Kind::Far => envf("STILWATER_STREAM86_FARGRID", 2.5) }
}
/// stream86: far-LOD simplification on the worker: vertices of one draw range that fall in the same `g` m grid cell are merged
/// (first vertex keeps its position/UVs), degenerate triangles dropped. Facades (big quads) stay, window frames / ledges / small
/// props collapse. Draws sharing one index range (base + layers) keep sharing it. Decal layers are dropped at this range.
fn decimate86(mesh: &mut sr_render::MeshData, g: f32) {
    use sr_render::DrawKind;
    mesh.draws.retain(|d| !matches!(d.kind, DrawKind::Decal1 | DrawKind::Decal2));
    let mut ranges: Vec<(u32, u32)> = mesh.draws.iter().map(|d| (d.first_index, d.index_count)).collect();
    ranges.sort_unstable(); ranges.dedup();
    let n = mesh.positions.len();
    let (mut np, mut nn, mut nu, mut nu1, mut nu2, mut ni) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut remap = HashMap::new();
    let mut cell: HashMap<(i32, i32, i32), u32> = HashMap::new();
    for (f, c) in ranges {
        let start = ni.len() as u32;
        cell.clear();
        let Some(idx) = mesh.indices.get(f as usize..(f + c) as usize) else { continue };
        for t in idx.chunks_exact(3) {
            let mut o = [0u32; 3];
            for (j, &i) in t.iter().enumerate() {
                let i = i as usize; if i >= n { o = [0, 0, 0]; break; }
                let p = mesh.positions[i];
                let k = ((p[0] / g).round() as i32, (p[1] / g).round() as i32, (p[2] / g).round() as i32);
                o[j] = *cell.entry(k).or_insert_with(|| {
                    np.push(p);
                    nn.push(mesh.normals.get(i).copied().unwrap_or([0., 1., 0.]));
                    nu.push(mesh.uvs.get(i).copied().unwrap_or_default());
                    nu1.push(mesh.uvs1.get(i).copied().unwrap_or_default());
                    nu2.push(mesh.uvs2.get(i).copied().unwrap_or_default());
                    (np.len() - 1) as u32
                });
            }
            if o[0] != o[1] && o[1] != o[2] && o[0] != o[2] { ni.extend_from_slice(&o); }
        }
        remap.insert((f, c), (start, ni.len() as u32 - start));
    }
    for d in mesh.draws.iter_mut() { if let Some(&(f, c)) = remap.get(&(d.first_index, d.index_count)) { d.first_index = f; d.index_count = c; } }
    mesh.draws.retain(|d| d.index_count > 0);
    mesh.positions = np; mesh.normals = nn; mesh.uvs = nu; mesh.uvs1 = nu1; mesh.uvs2 = nu2; mesh.indices = ni;
    mesh.sanitize();
}
pub(crate) fn far_key(stem: &str) -> String { format!("{stem}_far86") }

struct Job {
    key: String,
    stem: String,
    kind: Kind,
    skip: HashSet<usize>,
    prio: f32,
    queued: Instant,
}
struct Q {
    jobs: Vec<Job>,
    quit: bool,
    /// jobs being worked on + results not yet uploaded (RAM bound: a decoded full chunk is 100-500 MB)
    out: usize,
    cap: usize,
    /// near (full-res textures, 100-500 MB decoded) jobs out: at most NEAR_CAP at once
    near_out: usize,
}
const NEAR_CAP: usize = 1;
pub(crate) struct Done {
    key: String,
    stem: String,
    kind: Kind,
    /// the chunk mesh split into parts of <= PART_V vertices (one GPU upload per frame each; part 0 = the key)
    parts: Vec<sr_render::MeshData>,
    colors: HashMap<String, crate::sr2_chunk::DiffuseColor>,
    tex: Vec<sr_render::TextureData>,
    shape: Option<sr_physics::StaticShape>,
    cpu: Option<Vec<u8>>,
    doors93: Vec<crate::sr2_door93::Leaf93>, // door93: usable city door leaves (left out of the chunk mesh)
    verts0: usize,
    queued: Instant,
    started: Instant,
    work_ms: f32,
    tex_ms: f32,
    phys_ms: f32,
}
/// A chunk that became resident this frame (the map inserts the mesh + collision).
pub(crate) struct Installed {
    pub key: String,
    pub kind: Kind,
    pub gpu: Option<sr_render::GpuMesh>,
    /// extra render parts of a big chunk ('<key>#p<n>'), resident together with the key
    pub extra: Vec<(String, sr_render::GpuMesh)>,
    pub shape: Option<sr_physics::StaticShape>,
    pub doors93: Vec<crate::sr2_door93::Leaf93>, // door93
}

fn work(read: &dyn Fn(&str) -> Option<Vec<u8>>, job: &Job) -> Option<Done> {
    let started = Instant::now();
    let Some(cpu) = read(&format!("{}.chunk_pc", job.stem)) else { log::info!("stream86: {} has no .chunk_pc", job.stem); return None };
    let Some(gpu) = read(&format!("{}.g_chunk_pc", job.stem)) else { log::info!("stream86: {} has no .g_chunk_pc (no full chunk)", job.stem); return None };
    let mut chunk = None;
    // door93: near city chunk -> usable door leaves become door61 leaves (decoded here, left out of the mesh)
    let doors93 = if job.kind == Kind::Near { crate::sr2_door93::leaves(&job.stem, &cpu, &gpu) } else { Vec::new() };
    let skip93: HashSet<usize>;
    let job_skip = if doors93.is_empty() { &job.skip } else { skip93 = job.skip.iter().copied().chain(doors93.iter().map(|d| d.idx)).collect(); &skip93 };
    // mid ring: small instances dropped (boat85 MIN); a district made only of small buildings came out EMPTY -> it stayed an _al
    // ground shell forever (boat85 'failed'): retry with a smaller cut, then none.
    let mins = match job.kind { Kind::Mid => vec![crate::sr2_boat85::min_size(), 5., 0.], Kind::Far => vec![far_min(), crate::sr2_boat85::min_size(), 5.], Kind::Near => vec![0.] };
    for min in mins {
        crate::sr2_boat85::MIN85.with(|c| c.set(min));
        let r = crate::sr2_chunk::decode_skip(&cpu, &gpu, &job.stem, job_skip); // door93: + leaves
        crate::sr2_boat85::MIN85.with(|c| c.set(0.));
        match r {
            Ok(c) if !c.mesh.indices.is_empty() => { if job.kind != Kind::Near && min < if job.kind == Kind::Mid { crate::sr2_boat85::min_size() } else { far_min() } { log::info!("stream86: {} {} ring: empty with the default cut -> kept instances >= {min:.0} m", job.stem, job.kind.name()); } chunk = Some(c); break; }
            Ok(_) => continue,
            Err(e) => { log::warn!("stream86: {} decode: {e:#}", job.stem); return None; }
        }
    }
    let Some(chunk) = chunk else { log::info!("stream86: {} has no drawable instances", job.stem); return None };
    let mut mesh = chunk.mesh;
    let t1 = Instant::now();
    let skip = res_snapshot();
    let mut verts0 = mesh.positions.len();
    let (tex, shape, cpu) = match job.kind {
        Kind::Mid | Kind::Far => {
            // far ring shares the mid ring's 128 px texture set (one texture + one renderer pair group per bitmap, not two);
            // STILWATER_STREAM86_FARTEX < 128 = own smaller set (old 10747-10751 behaviour: 64 px under '|f86')
            let (suffix, tmax) = if job.kind == Kind::Mid || far_tex() >= crate::sr2_boat85::tex_max() { (crate::sr2_boat85::SUFFIX, crate::sr2_boat85::tex_max()) } else { (FAR_SUFFIX, far_tex()) };
            mesh.name = job.key.clone();
            let g = grid(job.kind);
            if g > 0. { let v0 = mesh.positions.len(); decimate86(&mut mesh, g); log::debug!("stream86: {} decimate {g} m {v0} -> {} verts", job.key, mesh.positions.len()); verts0 = v0; }
            for d in mesh.draws.iter_mut() {
                if d.kind != sr_render::DrawKind::Night { d.normal = None; } // boat85: no normal maps at range (VRAM)
                for t in [&mut d.texture, &mut d.normal] {
                    if let Some(s) = t.as_mut() && s.starts_with("sr2:") { s.push_str(suffix); }
                }
            }
            let tex = crate::sr2_assets::texture_data86(&mesh, &job.stem, &chunk.colors, suffix, tmax, &skip);
            (tex, None, None)
        }
        Kind::Near => {
            let tex = crate::sr2_assets::texture_data86(&mesh, &job.stem, &chunk.colors, "", 512, &skip);
            // collision exactly as WalkMap::install (col65 props / chunk collision / render triangles)
            let shape = if crate::sr2_col65::on() && !chunk.collision_triangles.is_empty() {
                let (v, t) = crate::sr2_col65::add_props(&job.stem, Some(&cpu), job_skip, &chunk.collision_vertices, &chunk.collision_triangles);
                sr_physics::StaticShape::build(&v, &t).ok()
            } else if !chunk.collision_triangles.is_empty() {
                sr_physics::StaticShape::build(&chunk.collision_vertices, &chunk.collision_triangles).ok()
            } else {
                let tris = mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect::<Vec<_>>();
                sr_physics::StaticShape::build(&mesh.positions, &tris).ok()
            };
            (tex, shape, Some(cpu))
        }
    };
    if job.kind == Kind::Near { // hooks of WalkMap::install (global tables, safe here)
        crate::sr2_water78::note_full(&job.key, &mesh); // water78
        crate::sr2_audio67::surf_chunk69(&job.key, &mesh); // audio69: footstep surfaces
        if crate::sr2_intlight69::on() { crate::sr2_intlight69::chunk69(&job.key, cpu.clone()); } // next69: chunk level lights
    }
    let parts = split86(mesh, PART_V);
    let t2 = Instant::now();
    let tex_ms = if job.kind != Kind::Near { (t2 - t1).as_secs_f32() * 1000. } else { 0. };
    Some(Done {
        key: job.key.clone(), stem: job.stem.clone(), kind: job.kind, parts, colors: chunk.colors, tex, shape, cpu, doors93,
        verts0, queued: job.queued, started, work_ms: (t2 - started).as_secs_f32() * 1000., tex_ms, phys_ms: if job.kind == Kind::Near { (t2 - t1).as_secs_f32() * 1000. } else { 0. },
    })
}

fn worker(q: Arc<(Mutex<Q>, Condvar)>, out: Sender<Result<Done, (String, Kind)>>) {
    let Some(root) = sr_formats::sr2_vpp::find_sr2_install() else { return };
    let archives: Vec<_> = ["city_load", "chunks1", "chunks2", "chunks3", "chunks4"].iter()
        .filter_map(|p| sr_formats::sr2_vpp::Sr2Vpp::open(root.join(format!("{p}.vpp_pc"))).ok()).collect();
    let read = |name: &str| -> Option<Vec<u8>> { archives.iter().find_map(|a| a.find(name).and_then(|e| a.read(e).ok())) };
    loop {
        let job = {
            let (m, cv) = &*q;
            let Ok(mut g) = m.lock() else { return };
            let i = loop {
                if g.quit { return; }
                if g.out < g.cap {
                    // lowest priority value first (near jobs only while fewer than NEAR_CAP are out: RAM)
                    let near_ok = g.near_out < NEAR_CAP;
                    if let Some(i) = g.jobs.iter().enumerate().filter(|j| near_ok || j.1.kind == Kind::Mid).min_by(|a, b| a.1.prio.total_cmp(&b.1.prio)).map(|x| x.0) { break i; }
                }
                g = match cv.wait(g) { Ok(g) => g, Err(_) => return };
            };
            g.out += 1;
            if g.jobs[i].kind == Kind::Near { g.near_out += 1; }
            g.jobs.swap_remove(i)
        };
        let r = work(&read, &job).ok_or((job.key.clone(), job.kind));
        if out.send(r).is_err() { return; }
    }
}

/// A worker result being uploaded over several frames.
struct Cur {
    d: Done,
    next_tex: usize,
    keep: Vec<Arc<sr_render::GpuTexture>>,
    tex_ms: f32,
    arrived: Instant,
    gpu: Vec<Option<sr_render::GpuMesh>>,
    mesh_ms: f32,
    max_mesh_ms: f32,
}
#[derive(Default)]
pub(crate) struct Loader86 {
    q: Option<Arc<(Mutex<Q>, Condvar)>>,
    rx: Option<Receiver<Result<Done, (String, Kind)>>>,
    /// keys asked for and not finished (queued, being worked on, or uploading)
    pending: HashSet<String>,
    /// keys wanted by the last stream pass (a result for anything else is dropped)
    wanted: HashSet<String>,
    /// chunk being uploaded over several frames: (data, next texture, textures kept alive, upload ms so far, arrived)
    cur: Option<Cur>,
    n_ok: [usize; 3],
    sum_ms: [f32; 3],
    prune_t: Option<Instant>,
}
impl Drop for Loader86 {
    fn drop(&mut self) {
        if let Some(q) = &self.q && let Ok(mut g) = q.0.lock() { g.quit = true; g.jobs.clear(); q.1.notify_all(); }
    }
}

impl Loader86 {
    pub(crate) fn is_pending(&self, key: &str) -> bool { self.pending.contains(key) }
    /// a worker result was consumed (uploaded / dropped / failed): one more job may start
    fn release(&self, near: bool) { if let Some(q) = &self.q && let Ok(mut g) = q.0.lock() { g.out = g.out.saturating_sub(1); if near { g.near_out = g.near_out.saturating_sub(1); } drop(g); q.1.notify_all(); } }
    pub(crate) fn n_pending(&self) -> usize { self.pending.len() }
    fn start(&mut self) {
        if self.q.is_some() { return; }
        let q = Arc::new((Mutex::new(Q { jobs: Vec::new(), quit: false, out: 0, cap: threads(), near_out: 0 }), Condvar::new()));
        let (tx, rx) = channel();
        for i in 0..threads() {
            let (q2, tx2) = (q.clone(), tx.clone());
            let _ = std::thread::Builder::new().name(format!("stream86_{i}")).spawn(move || worker(q2, tx2));
        }
        self.q = Some(q);
        self.rx = Some(rx);
    }
    /// One stream pass's complete want list: (key, stem, kind, skip, priority; lower = sooner). Replaces the queue:
    /// not-started jobs no longer wanted are dropped, the rest re-prioritised, new keys added.
    pub(crate) fn request(&mut self, list: Vec<(String, String, Kind, HashSet<usize>, f32)>) {
        self.start();
        let Some(q) = self.q.clone() else { return };
        let Ok(mut g) = q.0.lock() else { return };
        let want: HashMap<String, f32> = list.iter().map(|x| (x.0.clone(), x.4)).collect();
        let pending = &mut self.pending;
        g.jobs.retain_mut(|j| match want.get(j.key.as_str()) { Some(p) => { j.prio = *p; true } None => { pending.remove(&j.key); false } });
        let now = Instant::now();
        for (key, stem, kind, skip, prio) in list {
            if self.pending.contains(&key) { continue; }
            self.pending.insert(key.clone());
            g.jobs.push(Job { key, stem, kind, skip, prio, queued: now });
        }
        self.wanted = want.into_keys().collect();
        drop(g);
        q.1.notify_all();
    }

    /// Main thread, every frame (also in cutscenes): upload finished chunks, time-sliced (textures until the frame budget is
    /// spent, the mesh at the start of a frame of its own). Returns chunks that became resident.
    pub(crate) fn poll(&mut self, renderer: &mut sr_render::Renderer) -> Vec<Result<Installed, String>> {
        let mut out = Vec::new();
        let Some(rx) = self.rx.as_ref() else { return out };
        // prune the resident-texture set every 2 s (textures die with their last mesh)
        if self.prune_t.is_none_or(|t| t.elapsed().as_secs_f32() > 2.) {
            self.prune_t = Some(Instant::now());
            if let Ok(mut g) = RES86.lock() && let Some(s) = g.as_mut() { s.retain(|k| renderer.texture(k).is_some()); }
        }
        let t0 = Instant::now();
        let budget = up_ms() / 1000.;
        loop {
            if self.cur.is_none() {
                match rx.try_recv() {
                    Err(_) => break,
                    Ok(Err((key, kind))) => { self.pending.remove(&key); self.release(kind == Kind::Near); log::warn!("stream86: {key} failed"); out.push(Err(key)); continue; }
                    Ok(Ok(d)) => {
                        if !self.wanted.contains(&d.key) { self.pending.remove(&d.key); self.release(d.kind == Kind::Near); log::info!("stream86m: drop {} (no longer wanted)", d.key); continue; } // no longer wanted (moved away)
                        self.cur = Some(Cur { d, next_tex: 0, keep: Vec::new(), tex_ms: 0., arrived: Instant::now(), gpu: Vec::new(), mesh_ms: 0., max_mesh_ms: 0. });
                    }
                }
            }
            let Some(c) = self.cur.as_mut() else { break };
            if c.next_tex < c.d.tex.len() {
                let t1 = Instant::now();
                while c.next_tex < c.d.tex.len() && t0.elapsed().as_secs_f32() < budget {
                    let t = &c.d.tex[c.next_tex];
                    c.keep.push(renderer.texture(&t.name).unwrap_or_else(|| renderer.upload_texture(t)));
                    c.next_tex += 1;
                }
                c.tex_ms += t1.elapsed().as_secs_f32() * 1000.;
                if c.next_tex < c.d.tex.len() { break; }
            }
            // meshes: one part per frame, only at the start of a frame's budget (a big part alone can take 5-15 ms)
            if t0.elapsed().as_secs_f32() > budget * 0.25 { break; }
            if c.gpu.len() < c.d.parts.len() {
                let t2 = Instant::now();
                let p = &c.d.parts[c.gpu.len()];
                // textures the worker skipped as resident but which died since: fill them now (rare)
                if c.d.kind == Kind::Near { c.keep.extend(crate::sr2_assets::world_textures(renderer, p, &c.d.stem, &c.d.colors)); }
                c.gpu.push(renderer.upload_mesh(p));
                let ms = t2.elapsed().as_secs_f32() * 1000.;
                c.mesh_ms += ms; c.max_mesh_ms = c.max_mesh_ms.max(ms);
                if c.gpu.len() < c.d.parts.len() { break; } // next part next frame
            }
            let Some(Cur { d, keep, tex_ms, arrived, gpu, mesh_ms, max_mesh_ms, .. }) = self.cur.take() else { break };
            self.pending.remove(&d.key);
            self.release(d.kind == Kind::Near);
            drop(keep);
            for p in &d.parts { res_add(p.texture_names().iter()); }
            let now = Instant::now();
            let total = (now - d.queued).as_secs_f32() * 1000.;
            let k = d.kind as usize;
            self.n_ok[k] += 1; self.sum_ms[k] += total;
            let verts: usize = d.parts.iter().map(|p| p.positions.len()).sum();
            log::info!("stream86m: res {} {} q->res {:.0} ms (q->start {:.0}, work {:.0} [tex {:.0} phys/tex {:.0}], wait {:.0}, upload tex {:.1} ms mesh {:.1} hooks 0.0 max {max_mesh_ms:.1} ms in {} parts) {} verts (decoded {}) {} tex | avg {} {:.0} ms n {}",
                d.key, d.kind.name(), total, (d.started - d.queued).as_secs_f32() * 1000., d.work_ms, d.tex_ms, d.phys_ms,
                (arrived - d.started).as_secs_f32() * 1000. - d.work_ms, tex_ms, mesh_ms, d.parts.len(), verts, d.verts0, d.tex.len(),
                d.kind.name(), self.sum_ms[k] / self.n_ok[k] as f32, self.n_ok[k]);
            let mut it = gpu.into_iter();
            let g = it.next().flatten();
            let extra = it.zip(d.parts.iter().skip(1)).filter_map(|(g, p)| g.map(|g| (p.name.clone(), g))).collect();
            out.push(Ok(Installed { key: d.key, kind: d.kind, gpu: g, extra, shape: d.shape, doors93: d.doors93 }));
            break; // one mesh per frame
        }
        out
    }
}
