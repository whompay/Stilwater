// SPDX-License-Identifier: Apache-2.0
//! The far city: the game's always-loaded low-detail layer (`_al` chunks).
//!
//! How the game does it (verified at runtime in the recompiled game, see
//! `research/HANDOFF-2026-09-29-perf-air-view.md` on the PC, and against the
//! data here):
//! - Every exterior chunk `sr_chunkNN[b]` has one low-detail copy
//!   `sr_chunkNN[b]_al.bbchunk_xbox2` (same version-85 chunk format, no PEG
//!   of its own). All of them are loaded once into the "chunk always loaded"
//!   pool and stay resident for the whole session; the city index names them
//!   (`<chunk>_AL` records without a streaming rectangle).
//! - Only up to two detailed chunks are streamed in at a time (stream manager
//!   `82510A58` asks the trigger-box query `8250FB68` for at most 2).
//! - Each frame `82128848` resets the AL draw table (one byte per AL id) to
//!   "draw", then for every detailed chunk in the loaded list: while the chunk
//!   is still arriving (flags +0x14 bit 0x20) its own slot is hidden and its
//!   AL stays drawn; once ready the AL slot (chunk +9 = AL id) is hidden.
//!   (A PVS-culled detailed chunk hides itself instead; `Skip_al` and the
//!   script call `city_no_render_al(true)` turn the AL layer off.)
//! - AL objects carry per-object fade distances of roughly 830-1130 m
//!   (measured in game); beyond that the game shows nothing but haze.
//!
//! This module does the same with the engine's streaming: every AL chunk is
//! loaded once on a background thread, each one is drawn while its full chunk
//! is not resident and hidden as soon as the full chunk is (our `Loaded`
//! state = the game's "ready"). Deliberate difference: AL layers are drawn up
//! to the far plane (no 1 km per-object fade), so the skyline shows from the
//! air. `sr_alwaysload01` (the global always-loaded chunk, drawn always by
//! the game) is not part of this layer: it holds 890 `WaterMesh_` tiles at
//! y -6.02, sky helper objects (Sun/Moon/Stars/Atmosphere/Cloud Layer),
//! barrier poles and `DemoWallNew` pieces, no buildings. PVS is not used (the
//! game uses it only to hide detailed chunks, never AL ones).
//!
//! Textures (verified over all 40 AL chunks): every AL texture is in
//! `sr_alwaysload.peg_xbox2` or `sr_alwaysload_user.peg_xbox2` (misc2), none
//! needs the base chunk PEG, so the far layer costs no chunk PEG reads. Data:
//! 40 layers, 460,695 triangles, 1,592 draws (a full chunk is 300k-1.1M).

use crate::assets::{Assets, lower, stem};
use glam::Vec3;
use sr_render::{GpuMesh, MeshData, PreparedMesh, Renderer, TextureData, TextureUpload, MeshUpload, GpuTexture};
use std::collections::VecDeque;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// One far layer to load: the AL file and the full chunk file it stands in for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FarSource {
    /// Pack entry, e.g. `sr_chunk02_al.bbchunk_xbox2` (lower case).
    pub file: String,
    /// The full chunk that replaces it when resident, e.g. `sr_chunk02.bbchunk_xbox2`.
    pub covers: String,
}

/// The AL layers for a city: one per exterior chunk whose `_al` file exists.
/// `streamed` is the list of files the near streamer uses; a chunk whose full
/// file is missing is streamed as its AL file, so it gets no far layer.
pub fn city_sources(assets: &Assets, streamed: &[String]) -> Vec<FarSource> {
    let streamed: Vec<String> = streamed.iter().map(|s| lower(s)).collect();
    let mut out = Vec::new();
    if let Some(city) = assets.read("sr_city.bbcity_xbox2").ok().and_then(|d| sr_world::parse_city(&d).ok()) {
        for c in city.exterior_chunks() {
            let Some(al) = &c.distant else { continue };
            let file = format!("{}.bbchunk_xbox2", lower(al));
            let covers = format!("{}.bbchunk_xbox2", lower(&c.name));
            if assets.contains(&file) && !streamed.contains(&file) {
                out.push(FarSource { file, covers });
            }
        }
    }
    if out.is_empty() {
        // No city index: every `sr_chunkNN[b]_al` with its base name.
        for n in assets.names() {
            let n = lower(&n);
            if let Some(base) = canonical_base(stem(&n)) {
                let covers = format!("{base}.bbchunk_xbox2");
                if !streamed.contains(&n) {
                    out.push(FarSource { file: n, covers });
                }
            }
        }
    }
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out.dedup();
    out
}

/// `sr_chunk04b_al` -> `sr_chunk04b`; mission/interior ALs (`sr_chunk32_ms_al`) -> None.
fn canonical_base(asset_stem: &str) -> Option<String> {
    let body = asset_stem.strip_prefix("sr_chunk")?.strip_suffix("_al")?;
    let digits = body.strip_suffix('b').unwrap_or(body);
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then(|| format!("sr_chunk{body}"))
}

/// PEGs searched for an AL chunk's textures.
fn preferred_pegs(src: &FarSource) -> Vec<String> {
    vec![
        "sr_alwaysload.peg_xbox2".into(),
        "sr_alwaysload_user.peg_xbox2".into(),
        format!("{}.peg_xbox2", stem(&src.covers)),
    ]
}

/// A loaded AL chunk (CPU side), built on the far thread.
pub struct FarBuilt {
    pub src: FarSource,
    pub mesh: MeshData,
    pub textures: Vec<TextureData>,
    pub missing_textures: usize,
    pub millis: u128,
    // s22-startup_hitch: packed on the far worker; GPU writes are staged.
    pub parts: Vec<PreparedMesh>,
    /// load30: x/z footprint of the layer (OCC_CELL cells touched by its triangles).
    pub cells: Arc<Vec<(i32, i32)>>,
}

/// load30: footprint cell size (m) of a far layer; streaming measures "distance to a chunk" to its
/// nearest occupied cell (the chunks' bounding boxes overlap by hundreds of metres).
pub const OCC_CELL: f32 = 32.0;

/// load30: cells touched by the triangles' x/z boxes (conservative), sorted + deduped.
pub fn occupancy(mesh: &MeshData) -> Vec<(i32, i32)> {
    let mut set: std::collections::HashSet<(i32, i32)> = Default::default();
    let c = |v: f32| (v / OCC_CELL).floor() as i32;
    for t in mesh.indices.chunks_exact(3) {
        let Some(ps) = t.iter().map(|&i| mesh.positions.get(i as usize).copied()).collect::<Option<Vec<[f32; 3]>>>() else { continue };
        if ps.iter().any(|p| !p[0].is_finite() || !p[2].is_finite()) { continue; }
        let (x0, x1) = (ps.iter().map(|p| p[0]).fold(f32::MAX, f32::min), ps.iter().map(|p| p[0]).fold(f32::MIN, f32::max));
        let (z0, z1) = (ps.iter().map(|p| p[2]).fold(f32::MAX, f32::min), ps.iter().map(|p| p[2]).fold(f32::MIN, f32::max));
        let (cx0, cx1, cz0, cz1) = (c(x0), c(x1), c(z0), c(z1));
        if (cx1 - cx0 + 1) * (cz1 - cz0 + 1) > 4096 { continue; } // bad data
        for x in cx0..=cx1 { for z in cz0..=cz1 { set.insert((x, z)); } }
    }
    let mut v: Vec<(i32, i32)> = set.into_iter().collect();
    v.sort_unstable();
    v
}

/// load30: x/z distance from (x, z) to the nearest occupied cell (f32::MAX when empty).
pub fn cells_dist(cells: &[(i32, i32)], x: f32, z: f32) -> f32 {
    let mut best = f32::MAX;
    for &(cx, cz) in cells {
        let (lx, lz) = (cx as f32 * OCC_CELL, cz as f32 * OCC_CELL);
        let dx = (lx - x).max(x - lx - OCC_CELL).max(0.0);
        let dz = (lz - z).max(z - lz - OCC_CELL).max(0.0);
        let d = dx * dx + dz * dz;
        if d < best { best = d; }
    }
    if best == f32::MAX { best } else { best.sqrt() }
}

/// Parse one AL chunk and decode its textures (no GPU).
pub fn build(assets: &Arc<Assets>, src: &FarSource, with_textures: bool) -> Result<FarBuilt, String> {
    let t = Instant::now();
    let data = assets.read(&src.file).map_err(|e| format!("{}: {e}", src.file))?;
    let mut mesh = crate::chunk::build(&data, &src.file)?;
    mesh.sanitize();
    let mut textures = Vec::new();
    let mut missing = 0;
    if with_textures {
        let pegs = preferred_pegs(src);
        let mut retry = Vec::new();
        for tex in mesh.texture_names() {
            match assets.texture(&tex, &pegs) {
                Some(t) => textures.push(t),
                None => retry.push(tex),
            }
        }
        if !retry.is_empty() && (assets.index_ready() || assets.wait_index(Duration::from_secs(20))) {
            retry.retain(|tex| match assets.texture(tex, &pegs) {
                Some(t) => {
                    textures.push(t);
                    false
                }
                None => true,
            });
        }
        missing = retry.len();
    }
    let parts = crate::world::split_mesh(mesh.clone(), usize::MAX).into_iter().filter_map(|m| sr_render::prepare_mesh(&m)).collect();
    let cells = Arc::new(occupancy(&mesh)); // load30
    Ok(FarBuilt { src: src.clone(), mesh, textures, missing_textures: missing, millis: t.elapsed().as_millis(), parts, cells })
}

enum Msg {
    Built(Box<FarBuilt>),
    Failed { file: String, error: String },
    Done,
}

pub enum LayerState {
    /// Uploaded and drawable.
    Gpu(GpuMesh),
    /// Headless (`--plan`): built, nothing uploaded.
    Ready,
}

pub struct FarLayer {
    pub file: String,
    pub covers: String,
    /// Index of the near-streaming slot of `covers`, when the world has one.
    pub slot: Option<usize>,
    pub bounds: (Vec3, Vec3),
    pub triangles: usize,
    pub texture_bytes: usize,
    pub state: LayerState,
    pub cells: Arc<Vec<(i32, i32)>>, // load30
}

/// The far layer: a background loader plus the uploaded AL meshes.
pub struct FarCity {
    rx: Receiver<Msg>,
    stop: Arc<AtomicBool>,
    pending: VecDeque<FarBuilt>,
    pub layers: Vec<FarLayer>,
    pub expected: usize,
    pub failed: usize,
    loader_done: bool,
    started: Instant,
    logged_done: bool,
    staging: Option<FarStaging>, // s22-startup_hitch
}

/// perf24: drop big CPU-side buffers (meshes, texture levels) on a helper thread;
/// freeing tens of MB on the main thread showed up as 10-40 ms `w.far` frames.
pub(crate) fn defer_drop<T: Send + 'static>(t: T) {
    use std::sync::{Mutex, OnceLock, mpsc::Sender};
    type Job = Box<dyn Send>;
    static TX: OnceLock<Option<Mutex<Sender<Job>>>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        std::thread::Builder::new().name("drop".into()).spawn(move || while let Ok(j) = rx.recv() { drop(j) }).ok().map(|_| Mutex::new(tx))
    });
    let job: Job = Box::new(t);
    if let Some(tx) = tx
        && let Ok(tx) = tx.lock()
    {
        let _ = tx.send(job);
    }
}

struct FarStaging {
    tex_bytes: usize, // perf24
    b: FarBuilt,
    next: usize,
    tex: Option<TextureUpload>,
    held: Vec<std::sync::Arc<GpuTexture>>,
    parts: Vec<GpuMesh>,
    mesh: Option<MeshUpload>,
}

impl FarCity {
    /// Start loading `sources` on one background thread, nearest to `near`
    /// first (when given). Textures are decoded unless `headless_geometry_only`.
    pub fn start(assets: Arc<Assets>, mut sources: Vec<FarSource>, near: Option<Vec3>) -> Self {
        assets.start_index();
        if let Some(p) = near {
            // Bounds are unknown before parsing; the city rectangle is a good proxy.
            let rects = assets.read("sr_city.bbcity_xbox2").ok().and_then(|d| sr_world::parse_city(&d).ok());
            if let Some(city) = rects {
                let dist = |s: &FarSource| {
                    city.find(stem(&s.covers))
                        .map(|c| {
                            let (lo, hi) = c.engine_bounds();
                            let q = Vec3::new(p.x.clamp(lo.x, hi.x), p.y, p.z.clamp(lo.z, hi.z));
                            q.distance(p)
                        })
                        .unwrap_or(f32::MAX)
                };
                sources.sort_by(|a, b| dist(a).total_cmp(&dist(b)));
            }
        }
        let expected = sources.len();
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = stop.clone();
        let spawned = std::thread::Builder::new().name("far".into()).spawn(move || {
            for src in sources {
                if stop2.load(Ordering::SeqCst) {
                    return;
                }
                let r = std::panic::catch_unwind(AssertUnwindSafe(|| build(&assets, &src, true)))
                    .unwrap_or_else(|_| Err(format!("{}: panic while loading", src.file)));
                let msg = match r {
                    Ok(b) => Msg::Built(Box::new(b)),
                    Err(error) => Msg::Failed { file: src.file.clone(), error },
                };
                if tx.send(msg).is_err() {
                    return;
                }
            }
            let _ = tx.send(Msg::Done);
        });
        if let Err(e) = spawned {
            log::warn!("far: cannot start loader thread: {e}");
        }
        log::info!("far: loading {expected} distant (_al) chunks in the background");
        Self {
            rx,
            stop,
            pending: VecDeque::new(),
            layers: Vec::new(),
            expected,
            failed: 0,
            loader_done: expected == 0,
            started: Instant::now(),
            logged_done: false,
            staging: None,
        }
    }

    /// Receive finished layers; upload them within `budget` (`renderer` =
    /// None marks them ready without a GPU). `slot_of` maps a full-chunk file
    /// to its streaming slot.
    pub fn update(&mut self, mut renderer: Option<&mut Renderer>, budget: Duration, slot_of: impl Fn(&str) -> Option<usize>) {
        let tr = Instant::now(); // perf24
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Built(b) => self.pending.push_back(*b),
                Msg::Failed { file, error } => {
                    log::warn!("far: skipping {file}: {error}");
                    self.failed += 1;
                }
                Msg::Done => self.loader_done = true,
            }
        }
        // Headless plans have no frame budget and need no GPU staging.
        if renderer.is_none() {
            while let Some(b) = self.pending.pop_front() {
                let texture_bytes: usize = b.textures.iter().map(|t| t.byte_size()).sum();
                let triangles = b.mesh.indices.len() / 3;
                self.layers.push(FarLayer { slot: slot_of(&b.src.covers), file: b.src.file, covers: b.src.covers, bounds: b.mesh.bounds(), triangles, texture_bytes, state: LayerState::Ready, cells: b.cells.clone() });
            }
        }
        let Some(r) = renderer.as_deref_mut() else { return };
        crate::perf15::sub("w.far.recv", tr.elapsed().as_secs_f32() * 1000.0); // perf24
        let t = Instant::now();
        let mut first = true; // perf23: at least one staged step per frame even when the near chunks used the budget
        while first || t.elapsed() < budget {
            first = false;
            if self.staging.is_none() {
                let Some(b) = self.pending.pop_front() else { break };
                let tex_bytes: usize = b.textures.iter().map(|t| t.byte_size()).sum(); // perf24: before levels are moved out
                self.staging = Some(FarStaging { b, next: 0, tex: None, held: Vec::new(), parts: Vec::new(), mesh: None, tex_bytes });
            }
            let Some(st) = self.staging.as_mut() else { break };
            if st.next < st.b.textures.len() {
                if st.tex.is_none() {
                    // perf24: move the mip levels out (was a full clone of every far texture = big alloc+copy on the main thread)
                    let src = &mut st.b.textures[st.next];
                    let data = TextureData { name: src.name.clone(), width: src.width, height: src.height, format: src.format, levels: std::mem::take(&mut src.levels), alpha: src.alpha, border_clear: src.border_clear };
                    match r.begin_texture_upload(data) { Ok(tex) => { st.held.push(tex); st.next += 1; }, Err(up) => st.tex = Some(up) }
                }
                if let Some(up) = st.tex.as_mut() {
                    crate::perf15::sub("w.far.tex", t.elapsed().as_secs_f32() * 1000.0); // perf23 (cumulative before this step)
                    let mut bytes = 1 << 20;
                    if let Some(tex) = r.step_texture_upload(up, &mut bytes) { st.held.push(tex); st.tex = None; st.next += 1; } else { break; }
                }
                continue;
            }
            if st.mesh.is_none() && !st.b.parts.is_empty() {
                let tb = Instant::now(); // perf23
                st.mesh = Some(r.begin_mesh_upload(st.b.parts.remove(0)));
                crate::perf15::sub("w.far.beg", tb.elapsed().as_secs_f32() * 1000.0); // perf23
                continue; // perf23: buffer creation alone in this step
            }
            if let Some(up) = st.mesh.as_mut() {
                let mut bytes = 2 << 20; // s22-startup_hitch: bound far mesh writes per frame
                let tb = Instant::now(); // perf23
                if r.step_mesh_upload(up, &mut bytes) && let Some(up) = st.mesh.take() { if let Some(g) = r.finish_mesh_upload(up) { st.parts.push(g); } }
                crate::perf15::sub("w.far.mesh", tb.elapsed().as_secs_f32() * 1000.0); // perf23
                continue;
            }
            let Some(st) = self.staging.take() else { break };
            let tf = Instant::now(); // perf24
            let texture_bytes: usize = st.tex_bytes;
            let triangles = st.b.mesh.indices.len() / 3;
            if st.parts.is_empty() { self.failed += 1; defer_drop(st.b); continue; }
            let FarBuilt { src, mesh, textures, cells, .. } = st.b;
            let file = src.file;
            let covers = src.covers;
            let bounds = mesh.bounds();
            defer_drop((mesh, textures)); // perf24: free the CPU copies off the main thread
            crate::perf15::sub("w.far.fin", tf.elapsed().as_secs_f32() * 1000.0); // perf24
            let Some(gpu) = st.parts.into_iter().next() else { self.failed += 1; continue };
            self.layers.push(FarLayer { slot: slot_of(&covers), file, covers, bounds, triangles, texture_bytes, state: LayerState::Gpu(gpu), cells });
            // s22-startup_hitch: remaining parts are retained as separate far meshes
            // only when the renderer returns one; the common split yields one part.
        }
        if self.done() && !self.logged_done {
            self.logged_done = true;
            log::info!(
                "far: {} of {} distant chunks resident ({} failed), {} tris, {:.1} MB textures (sum over layers; shared ones are uploaded once), {:.1}s",
                self.layers.len(),
                self.expected,
                self.failed,
                self.triangles(),
                self.layers.iter().map(|l| l.texture_bytes).sum::<usize>() as f32 / 1048576.0,
                self.started.elapsed().as_secs_f32()
            );
        }
    }

    /// Everything loaded (or failed) and uploaded.
    pub fn done(&self) -> bool {
        self.pending.is_empty() && self.staging.is_none() && (self.loader_done || self.layers.len() + self.failed >= self.expected)
    }

    pub fn triangles(&self) -> usize {
        self.layers.iter().map(|l| l.triangles).sum()
    }

    /// Far meshes to draw: every layer whose full chunk is not resident.
    pub fn visible<'a>(&'a self, resident: impl Fn(usize) -> bool + 'a) -> impl Iterator<Item = &'a GpuMesh> + 'a {
        self.layers.iter().filter(move |l| !l.slot.is_some_and(&resident)).filter_map(|l| match &l.state {
            LayerState::Gpu(g) => Some(g),
            LayerState::Ready => None,
        })
    }

    /// Number of layers currently hidden by their resident full chunk.
    pub fn hidden_count(&self, resident: impl Fn(usize) -> bool) -> usize {
        self.layers.iter().filter(|l| l.slot.is_some_and(&resident)).count()
    }
}

impl Drop for FarCity {
    fn drop(&mut self) {
        // The thread finishes its current chunk and exits; never joined.
        self.stop.store(true, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn canonical_names() {
        assert_eq!(canonical_base("sr_chunk01_al").as_deref(), Some("sr_chunk01"));
        assert_eq!(canonical_base("sr_chunk04b_al").as_deref(), Some("sr_chunk04b"));
        assert_eq!(canonical_base("sr_chunk32_ms_al"), None);
        assert_eq!(canonical_base("sr_chunk01"), None);
        assert_eq!(canonical_base("sr_alwaysload01"), None);
    }

    #[test]
    fn layer_hidden_while_full_chunk_resident() {
        let (_tx, rx) = channel();
        let mut far = FarCity {
            rx,
            stop: Arc::new(AtomicBool::new(false)),
            pending: VecDeque::new(),
            layers: Vec::new(),
            expected: 3,
            failed: 0,
            loader_done: true,
            started: Instant::now(),
            logged_done: false,
            staging: None,
        };
        let layer = |file: &str, slot: Option<usize>| FarLayer {
            file: file.into(),
            covers: String::new(),
            slot,
            bounds: (Vec3::ZERO, Vec3::ONE),
            triangles: 10,
            texture_bytes: 0,
            state: LayerState::Ready,
            cells: Arc::new(Vec::new()), // load30
        };
        far.layers = vec![layer("a_al", Some(0)), layer("b_al", Some(1)), layer("c_al", None)];
        assert_eq!(far.hidden_count(|i| i == 1), 1);
        assert_eq!(far.hidden_count(|_| false), 0);
        assert_eq!(far.hidden_count(|_| true), 2, "a layer without a slot is never hidden");
        assert!(far.done());
    }

    /// Whole-city census on the real data: every AL layer parses, has
    /// finite bounds inside the city rectangle and stands for an exterior chunk.
    #[test]
    fn real_far_city_census() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let assets = Arc::new(Assets::open(Some(Path::new(&dir)), &[], false).expect("open packfiles"));
        let city = sr_world::parse_city(&assets.read("sr_city.bbcity_xbox2").expect("city")).expect("parse city");
        // City rectangle in engine space (X mirrored), with a margin for
        // geometry that hangs over the rectangle edge (piers, sea walls).
        let (a, b) = (sr_world::game_to_engine(city.min.with_y(0.0)), sr_world::game_to_engine(city.max.with_y(0.0)));
        let (mut clo, mut chi) = (a.min(b), a.max(b));
        // The header rectangle is smaller than the map (sr_chunk39's airport
        // reaches ~550 m past it): use its union with every exterior rectangle.
        for c in city.exterior_chunks() {
            let (lo, hi) = c.engine_bounds();
            clo = clo.min(lo.with_y(0.0));
            chi = chi.max(hi.with_y(0.0));
        }
        println!("city rect (engine x/z): {:.0},{:.0} .. {:.0},{:.0}", clo.x, clo.z, chi.x, chi.z);
        // Every layer must map to a streaming slot of the city scene.
        let scene = crate::world::city_scene(&assets).expect("city scene");
        let streamed: Vec<String> = scene.entries.iter().map(|(n, _)| lower(n)).collect();
        let sources = city_sources(&assets, &streamed);
        for s in &sources {
            assert!(streamed.contains(&s.covers), "{} covers {} which is not streamed", s.file, s.covers);
        }
        assert_eq!(sources.len(), city.exterior_chunks().count(), "one AL per exterior chunk");
        let (mut tris, mut draws, mut texn, mut missing) = (0usize, 0usize, 0usize, 0usize);
        let mut outside = Vec::new();
        for s in &sources {
            assert!(assets.contains(&s.covers), "{} has no full chunk", s.file);
            let b = build(&assets, s, false).expect("AL chunk builds");
            let (lo, hi) = b.mesh.bounds();
            let n = b.mesh.indices.len() / 3;
            assert!(n > 0, "{} is empty", s.file);
            assert!(lo.is_finite() && hi.is_finite() && lo.cmple(hi).all(), "{}: bad bounds", s.file);
            // Compare against the full chunk's streaming rectangle.
            let rect = city.find(stem(&s.covers)).map(|c| c.engine_bounds()).expect("rect");
            let inside_city = lo.x >= clo.x - 200.0 && hi.x <= chi.x + 200.0 && lo.z >= clo.z - 200.0 && hi.z <= chi.z + 200.0;
            if !inside_city {
                let full = crate::chunk::build(&assets.read(&s.covers).expect("full chunk"), &s.covers).expect("full chunk builds");
                let (flo, fhi) = full.bounds();
                println!("{}: AL x {:.0}..{:.0} z {:.0}..{:.0}; full chunk x {:.0}..{:.0} z {:.0}..{:.0}; rect x {:.0}..{:.0} z {:.0}..{:.0}; city {clo}..{chi}", s.file, lo.x, hi.x, lo.z, hi.z, flo.x, fhi.x, flo.z, fhi.z, rect.0.x, rect.1.x, rect.0.z, rect.1.z);
                // Allowed only where the full chunk itself reaches as far
                // (sr_chunk39: both reach x -2293, ~470 m past every rectangle).
                let m = Vec3::splat(1.0);
                if !(lo.cmpge(flo - m).all() && hi.cmple(fhi + m).all()) {
                    outside.push(s.file.clone());
                }
            }
            let c = (lo + hi) * 0.5;
            let centre_in_rect = c.x >= rect.0.x && c.x <= rect.1.x && c.z >= rect.0.z && c.z <= rect.1.z;
            let texs = b.mesh.texture_names();
            let pegs = preferred_pegs(s);
            let miss = texs.iter().filter(|t| assets.texture(t, &pegs).is_none()).count();
            println!(
                "{:30} {n:7} tris {:4} draws  x {:6.0}..{:6.0} y {:5.0}..{:5.0} z {:6.0}..{:6.0}  centre in rect {centre_in_rect}  textures {} (missing in own PEGs {miss})",
                s.file,
                b.mesh.draws.len(),
                lo.x,
                hi.x,
                lo.y,
                hi.y,
                lo.z,
                hi.z,
                texs.len()
            );
            assert!(centre_in_rect, "{}: centre outside its chunk rectangle", s.file);
            tris += n;
            draws += b.mesh.draws.len();
            texn += texs.len();
            missing += miss;
        }
        println!("far city: {} AL layers, {tris} triangles, {draws} draws, {texn} texture refs ({missing} not in base/always-load PEGs)", sources.len());
        assert!(outside.is_empty(), "outside the city box: {outside:?}");
        assert!(tris > 100_000);
    }
}
