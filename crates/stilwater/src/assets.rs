// SPDX-License-Identifier: Apache-2.0
//! Game file access: loose extracted files (searched first) and VPP packfiles,
//! plus texture lookup across PEG containers.
//!
//! Texture lookup order for a texture name requested by an asset:
//! 1. the asset's own PEG (`<stem>.peg_xbox2`),
//! 2. a global index over every PEG that is not a city chunk PEG (`sr_chunk*`).
//!    It is built on a background thread at startup. Building it reads only
//!    the PEG headers (`0x18 + 0x48 * count` bytes, inflating just that prefix
//!    of compressed entries) and the result is cached in `texindex.cache` next
//!    to the executable, keyed by the archive names, sizes and modification
//!    times (and the loose folders' file lists). A load that misses textures
//!    waits a bounded time for the index, then retries.
//! Names are compared case-insensitively, then without extension.

use anyhow::{Result, anyhow};
use sr_formats::peg;
use sr_formats::vpp::PackSet;
use sr_render::TextureData;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const INDEX_CACHE_MAGIC: &str = "stilwater texindex v1";

const PEG_CACHE_BYTES: usize = 384 << 20;
/// mem148 PEGCACHE148 (#259, default ON; STILWATER_PEGCACHE148=0 = old 384 MB, =N = N MB): the whole-PEG LRU
/// cache is private memory the decoded textures already copy; default cap 128 MB (GUESSED, measured in ABBA).
fn peg_cache_bytes148() -> usize {
    static V: OnceLock<usize> = OnceLock::new();
    *V.get_or_init(|| match std::env::var("STILWATER_PEGCACHE148").ok().and_then(|v| v.trim().parse::<usize>().ok()) {
        Some(0) => PEG_CACHE_BYTES,
        Some(mb) => mb << 20,
        None => 128 << 20,
    })
}

pub struct Assets {
    packs: Option<PackSet>,
    /// lower-case file name -> path
    loose: HashMap<String, PathBuf>,
    peg_cache: Mutex<VecDeque<(String, Arc<Vec<u8>>)>>,
    /// lower-case texture name (and stem) -> PEG file names containing it
    global_index: OnceLock<HashMap<String, Vec<String>>>,
    index_started: AtomicBool,
    index_cache: Option<PathBuf>,
    pub allow_bc: bool,
    /// The packfiles folder (other loaders open their own `PackSet` on it).
    pub packs_dir: Option<PathBuf>,
}

pub fn lower(s: &str) -> String {
    s.to_ascii_lowercase()
}

pub fn stem(name: &str) -> &str {
    name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name)
}

impl Assets {
    pub fn open(packfiles: Option<&Path>, loose_dirs: &[PathBuf], allow_bc: bool) -> Result<Self> {
        let packs = match packfiles {
            Some(dir) => match PackSet::open_dir(dir) {
                Ok(p) => {
                    log::info!(
                        "packfiles: {} ({} archives, {} files)",
                        dir.display(),
                        p.archives.len(),
                        p.archives.iter().map(|a| a.entries.len()).sum::<usize>()
                    );
                    Some(p)
                }
                Err(e) => {
                    log::error!("cannot open packfiles in {}: {e}", dir.display());
                    None
                }
            },
            None => None,
        };
        let mut loose = HashMap::new();
        for dir in loose_dirs {
            match std::fs::read_dir(dir) {
                Ok(rd) => {
                    let mut n = 0;
                    for e in rd.flatten() {
                        let p = e.path();
                        if p.is_file()
                            && let Some(name) = p.file_name().and_then(|n| n.to_str())
                        {
                            loose.entry(lower(name)).or_insert(p);
                            n += 1;
                        }
                    }
                    log::info!("loose files: {} ({n} files)", dir.display());
                }
                Err(e) => log::error!("cannot read loose dir {}: {e}", dir.display()),
            }
        }
        if packs.is_none() && loose.is_empty() {
            return Err(anyhow!("no game data: give --packfiles <dir> and/or --loose <dir>"));
        }
        let packs_dir = packfiles.filter(|_| packs.is_some()).map(Path::to_path_buf);
        let index_cache = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("texindex.cache")));
        Ok(Self {
            packs,
            loose,
            peg_cache: Mutex::new(VecDeque::new()),
            global_index: OnceLock::new(),
            index_started: AtomicBool::new(false),
            index_cache,
            allow_bc,
            packs_dir,
        })
    }

    pub fn contains(&self, name: &str) -> bool {
        self.loose.contains_key(&lower(name)) || self.packs.as_ref().is_some_and(|p| p.contains(name))
    }

    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        if let Some(path) = self.loose.get(&lower(name)) {
            return std::fs::read(path).map_err(|e| anyhow!("{}: {e}", path.display()));
        }
        match &self.packs {
            Some(p) => p.read(name).map_err(|e| anyhow!("{name}: {e}")),
            None => Err(anyhow!("not found: {name}")),
        }
    }

    /// Every known file name (loose first, then packfiles), deduplicated, lower-case.
    pub fn names(&self) -> Vec<String> {
        let mut seen: HashMap<String, ()> = HashMap::new();
        let mut out = Vec::new();
        for n in self.loose.keys() {
            if seen.insert(n.clone(), ()).is_none() {
                out.push(n.clone());
            }
        }
        if let Some(p) = &self.packs {
            for a in &p.archives {
                for e in &a.entries {
                    let n = lower(&e.name);
                    if seen.insert(n.clone(), ()).is_none() {
                        out.push(n);
                    }
                }
            }
        }
        out.sort();
        out
    }

    /// Whole PEG file bytes, cached (LRU by total bytes).
    pub fn peg(&self, name: &str) -> Option<Arc<Vec<u8>>> {
        let key = lower(name);
        {
            let mut cache = self.peg_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(i) = cache.iter().position(|(n, _)| *n == key) {
                let item = cache.remove(i).unwrap();
                let data = item.1.clone();
                cache.push_back(item);
                return Some(data);
            }
        }
        if !self.contains(&key) {
            return None;
        }
        let data = match self.read(&key) {
            Ok(d) => Arc::new(d),
            Err(e) => {
                log::warn!("peg {key}: {e}");
                return None;
            }
        };
        let mut cache = self.peg_cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.push_back((key, data.clone()));
        let mut total: usize = cache.iter().map(|(_, d)| d.len()).sum();
        while total > peg_cache_bytes148() && cache.len() > 1 { // mem148 PEGCACHE148
            if let Some((_, d)) = cache.pop_front() {
                total -= d.len();
            }
        }
        Some(data)
    }

    /// Start building the global texture index in the background (once).
    pub fn start_index(self: &Arc<Self>) {
        if self.index_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        let _ = std::thread::Builder::new().name("texindex".into()).spawn(move || {
            me.build_index();
        });
    }

    pub fn index_ready(&self) -> bool {
        self.global_index.get().is_some()
    }

    /// Wait until the global index is ready (or `timeout` passes).
    pub fn wait_index(self: &Arc<Self>, timeout: Duration) -> bool {
        self.start_index();
        let t = Instant::now();
        while !self.index_ready() {
            if t.elapsed() >= timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }

    /// Identifies the data the index was built from: archive names, sizes
    /// and modification times, loose folders and their file names.
    fn index_key(&self) -> String {
        let mut key = String::from("v2;"); // world: v2 = PEG headers read with the +0x14 entry count
        let stamp = |p: &Path| {
            std::fs::metadata(p)
                .map(|m| {
                    let mt = m
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    format!("{}:{mt}", m.len())
                })
                .unwrap_or_else(|_| "?".into())
        };
        if let Some(p) = &self.packs {
            for a in &p.archives {
                let name = a.path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                key.push_str(&format!("{name}={};", stamp(&a.path)));
            }
        }
        let mut loose: Vec<(&String, &PathBuf)> = self.loose.iter().filter(|(n, _)| n.ends_with(".peg_xbox2")).collect();
        loose.sort();
        for (n, p) in loose {
            key.push_str(&format!("loose {n}={};", stamp(p)));
        }
        key
    }

    /// PEG header bytes only (entry table), without reading texture data.
    fn peg_header(&self, name: &str) -> Option<Vec<u8>> {
        if self.loose.contains_key(&lower(name)) {
            return self.read(name).ok();
        }
        let packs = self.packs.as_ref()?;
        let (archive, entry) = packs.lookup(name)?;
        if archive.flags & sr_formats::vpp::FLAG_CONDENSED != 0 {
            return packs.read(name).ok();
        }
        use std::io::{Read, Seek, SeekFrom};
        let mut f = std::fs::File::open(&archive.path).ok()?;
        f.seek(SeekFrom::Start(entry.offset)).ok()?;
        let compressed = archive.flags & sr_formats::vpp::FLAG_COMPRESSED != 0;
        let raw = std::io::BufReader::with_capacity(16 << 10, f.take(entry.stored_size as u64));
        let mut r: Box<dyn Read> = if compressed { Box::new(flate2::read::ZlibDecoder::new(raw)) } else { Box::new(raw) };
        let total = entry.decoded_size as usize;
        let mut head = vec![0u8; 0x18.min(total)];
        r.read_exact(&mut head).ok()?;
        if head.len() < 0x18 || &head[0..4] != b"VKEG" {
            return Some(head);
        }
        // world: the entry count at +0x14 (animated frames add entries past the
        // +0x10 texture count); reading only +0x10 entries dropped the last textures.
        let count = u16::from_be_bytes([head[0x10], head[0x11]]).max(u16::from_be_bytes([head[0x14], head[0x15]])) as usize;
        let want = (0x18 + count * 0x48).min(total);
        head.resize(want, 0);
        r.read_exact(&mut head[0x18..]).ok()?;
        Some(head)
    }

    fn load_index_cache(&self, key: &str) -> Option<HashMap<String, Vec<String>>> {
        let path = self.index_cache.as_ref()?;
        let text = std::fs::read_to_string(path).ok()?;
        let mut lines = text.lines();
        if lines.next()? != INDEX_CACHE_MAGIC || lines.next()? != key {
            return None;
        }
        let mut index: HashMap<String, Vec<String>> = HashMap::new();
        for line in lines {
            let mut parts = line.split('\t');
            let Some(peg_name) = parts.next() else { continue };
            for tex in parts {
                index.entry(tex.to_owned()).or_default().push(peg_name.to_owned());
            }
        }
        Some(index)
    }

    fn save_index_cache(&self, key: &str, per_peg: &[(String, Vec<String>)]) {
        let Some(path) = &self.index_cache else { return };
        let mut text = format!("{INDEX_CACHE_MAGIC}\n{key}\n");
        for (peg_name, names) in per_peg {
            text.push_str(peg_name);
            for n in names {
                text.push('\t');
                text.push_str(n);
            }
            text.push('\n');
        }
        // Write then rename so a crash never leaves a half-written cache.
        let tmp = path.with_extension("cache.tmp");
        match std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, path)) {
            Ok(()) => log::info!("texture index cached in {}", path.display()),
            Err(e) => log::warn!("cannot write {}: {e}", path.display()),
        }
    }

    fn build_index(&self) {
        self.global_index.get_or_init(|| {
            let t = Instant::now();
            let key = self.index_key();
            if let Some(index) = self.load_index_cache(&key) {
                log::info!("texture index: {} names from cache in {:.2}s", index.len(), t.elapsed().as_secs_f32());
                return index;
            }
            let pegs: Vec<String> = self
                .names()
                .into_iter()
                .filter(|n| n.ends_with(".peg_xbox2") && !n.starts_with("sr_chunk"))
                .collect();
            let mut per_peg = Vec::with_capacity(pegs.len());
            for peg_name in &pegs {
                let Some(data) = self.peg_header(peg_name) else { continue };
                let Ok(entries) = peg::entries(&data) else { continue };
                let mut names: Vec<String> = Vec::with_capacity(entries.len() * 2);
                for e in entries {
                    let n = lower(&e.name);
                    let s = stem(&n).to_owned();
                    if s != n {
                        names.push(s);
                    }
                    names.push(n);
                }
                names.sort();
                names.dedup();
                per_peg.push((peg_name.clone(), names));
            }
            let mut index: HashMap<String, Vec<String>> = HashMap::new();
            for (peg_name, names) in &per_peg {
                for n in names {
                    index.entry(n.clone()).or_default().push(peg_name.clone());
                }
            }
            log::info!(
                "texture index: {} names from {} PEG headers in {:.2}s",
                index.len(),
                pegs.len(),
                t.elapsed().as_secs_f32()
            );
            self.save_index_cache(&key, &per_peg);
            index
        });
    }

    fn texture_from(&self, peg_name: &str, tex: &str) -> Option<Result<TextureData, String>> {
        let data = self.peg(peg_name)?;
        let entries = peg::entries(&data).ok()?;
        let want = lower(tex);
        let want_stem = stem(&want).to_owned();
        let entry = entries
            .iter()
            .find(|e| lower(&e.name) == want)
            // world13: stem fallback only between the same texture kind; a missing
            // colour map (missing.tga) must not bind a normal map (missing.tgn).
            .or_else(|| {
                let want_n = want.ends_with(".tgn");
                entries.iter().find(|e| {
                    let n = lower(&e.name);
                    stem(&n) == want_stem && n.ends_with(".tgn") == want_n
                })
            })?;
        Some(sr_render::texture::from_peg(&data, entry, self.allow_bc).map(|mut t| {
            t.name = tex.to_owned();
            t
        }))
    }

    /// mods176: a file straight from the packfiles, never a mod's replacement (modder tools).
    pub fn packs_read176(&self, name: &str) -> Option<Vec<u8>> {
        let (a, e) = self.packs.as_ref()?.lookup(name)?;
        a.read(e).ok()
    }
    /// mods176: the game's own picture as RGBA8, never a mod's (modder tools).
    pub fn original176(&self, tex: &str, preferred: &[String]) -> Option<(u32, u32, Vec<u8>)> {
        let want = lower(tex);
        let cands = self.global_index.get().and_then(|i| i.get(&want).or_else(|| i.get(stem(&want))));
        for p in preferred.iter().chain(cands.into_iter().flatten()) {
            let Some(data) = self.peg(p) else { continue };
            let Ok(entries) = peg::entries(&data) else { continue };
            let ok = |e: &&peg::PegEntry| peg::is_colour_format(e.format);
            let e = entries.iter().filter(ok).find(|e| lower(&e.name) == want).or_else(|| entries.iter().filter(ok).find(|e| stem(&lower(&e.name)) == stem(&want) && !lower(&e.name).ends_with(".tgn")));
            if let Some(d) = e.and_then(|e| peg::decode(&data, e).ok()) {
                return Some((d.width as u32, d.height as u32, d.rgba));
            }
        }
        None
    }

    /// Find and decode a texture. `preferred` PEGs are searched first; the
    /// global index is used only if it is already built (never blocks).
    pub fn texture(&self, tex: &str, preferred: &[String]) -> Option<TextureData> {
        if let Some(t) = crate::mods175::texture_override(tex) {
            return Some(t); // mods175: a mod's PNG
        }
        let mut last_err = None;
        for p in preferred {
            match self.texture_from(p, tex) {
                Some(Ok(t)) => return Some(t),
                Some(Err(e)) => last_err = Some(e),
                None => {}
            }
        }
        let want = lower(tex);
        let cands = self.global_index.get().and_then(|index| index.get(&want).or_else(|| index.get(stem(&want))));
        if let Some(cands) = cands {
            for p in cands {
                match self.texture_from(p, tex) {
                    Some(Ok(t)) => return Some(t),
                    Some(Err(e)) => last_err = Some(e),
                    None => {}
                }
            }
        }
        match last_err {
            Some(e) => log::debug!("texture {tex}: {e}"),
            None => log::debug!("texture {tex}: not found"),
        }
        None
    }
}
