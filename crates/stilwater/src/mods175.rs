// SPDX-License-Identifier: Apache-2.0
//! mods175 (USER s175: "a Mods section in the main menu, where the player can choose whatever they want before loading into the
//! game ... goal is to make this EXTREMELY moddable"): the mods/ folder. This file = manifests, choices, load order, the active
//! set and every safety check on files that come from strangers. Menu: mods175_menu.rs, game side: mods175_app.rs, scripts:
//! mods175_lua.rs. Guide for modders: docs/MODDING.md. STILWATER_MODS175=0 = c174_1 behaviour (no menu row, no mods/ folder).
//!
//! `<exe dir>/mods/<id>/mod.toml` + content folders buildings/ props/ missions/ textures/ files/ scripts/. The player's choices are
//! in `<exe dir>/mods.txt`. The menu only changes choices; [`apply`] (new game / load game) turns them into the ACTIVE set with a
//! new generation number, which bldmod / propmod / the texture lookup key their caches by, so nothing needs a restart (except
//! files/ overrides of tables that the engine reads at startup: the menu says so).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// Manifest format this engine reads.
pub const FORMAT: i64 = 1;
const MAX_MANIFEST: u64 = 64 << 10;
const MAX_MODS: usize = 256;
const MAX_FILES: usize = 4096;
/// Largest mesh file (.swpm; the bowling alley shell is 85 MB).
pub const MAX_MESH: u64 = 192 << 20;
pub const MAX_IMAGE: u64 = 32 << 20;
pub const MAX_IMAGE_DIM: u32 = 4096;
pub const MAX_OVERRIDE: u64 = 32 << 20;
pub const MAX_SCRIPT: u64 = 1 << 20;

/// Switch (default ON, STILWATER_MODS175=0 = old).
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MODS175").map_or(true, |v| v.trim() != "0"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameTag {
    Sr1,
    Sr2,
    Both,
}
impl GameTag {
    fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "sr1" => Self::Sr1,
            "sr2" => Self::Sr2,
            "both" => Self::Both,
            _ => return None,
        })
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Sr1 => "SAINTS ROW",
            Self::Sr2 => "SAINTS ROW 2",
            Self::Both => "BOTH",
        }
    }
    /// Does a mod with this tag run in game `g` (Sr1 / Sr2)?
    pub fn runs_in(self, g: GameTag) -> bool {
        self == GameTag::Both || self == g || g == GameTag::Both
    }
}

/// textures/ and files/ of mods replace the game's: default ON since s176 (looked at: out/s176/mods176/e1.jpg f1.jpg), STILWATER_MODS175_FILES=0 = off.
pub fn overrides_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MODS175_FILES").map_or(true, |v| v.trim() != "0"))
}
/// missions/ and scripts/ of mods: default ON since s176 (looked at: out/s176/mods176/s5_play.jpg), STILWATER_MODS175_PLAY=0 = off.
pub fn play_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    on() && *ON.get_or_init(|| std::env::var("STILWATER_MODS175_PLAY").map_or(true, |v| v.trim() != "0"))
}

/// Engine features a manifest can turn on (`features = ["bowling"]`).
pub const FEATURES: [&str; 2] = ["bowling", "basketball"];
static FEATURE_ON: [AtomicBool; 2] = [AtomicBool::new(true), AtomicBool::new(true)];
/// Is an engine feature on in the running game? (Changes only in [`apply`].)
pub fn feature(name: &str) -> bool {
    if !on() {
        return true;
    }
    ensure();
    FEATURES.iter().position(|f| *f == name).is_none_or(|i| FEATURE_ON[i].load(Ordering::Relaxed))
}

/// Content found in a mod folder (every path checked: inside the folder, right kind, size limit).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Content {
    pub buildings: Vec<PathBuf>,
    pub props: Vec<PathBuf>,
    pub missions: Vec<PathBuf>,
    /// texture name (lower case, no extension) -> png
    pub textures: Vec<(String, PathBuf)>,
    /// game file name (lower case) -> file
    pub files: Vec<(String, PathBuf)>,
    pub script: Option<PathBuf>,
}
impl Content {
    /// "2 buildings, 1 mission" for the details pane.
    pub fn summary(&self, features: &[String]) -> String {
        let mut v: Vec<String> = features.iter().map(|f| format!("built-in {f} game")).collect();
        for (n, one, many) in [
            (self.buildings.len(), "building part", "building parts"),
            (self.props.len(), "prop", "props"),
            (self.missions.len(), "mission", "missions"),
            (self.textures.len(), "texture", "textures"),
            (self.files.len(), "game file", "game files"),
            (usize::from(self.script.is_some()), "script", "scripts"),
        ] {
            if n > 0 {
                v.push(format!("{n} {}", if n == 1 { one } else { many }));
            }
        }
        v.join(", ")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mod {
    pub id: String,
    pub name: String,
    pub author: String,
    pub version: String,
    pub description: String,
    pub game: GameTag,
    pub order: i64,
    pub requires: Vec<String>,
    pub conflicts: Vec<String>,
    pub features: Vec<String>,
    pub default_on: bool,
    /// None = a built-in entry (no folder installed).
    pub dir: Option<PathBuf>,
    pub preview: Option<PathBuf>,
    pub content: Content,
    pub warnings: Vec<String>,
    /// Why this mod can not be used (the rest of the list is not affected).
    pub error: Option<String>,
    /// mods176: changes when any file of the mod changes (a modder saves his model, opens MODS and loads the game again).
    pub stamp: u64,
}
impl Mod {
    fn blank(id: &str) -> Self {
        Mod {
            id: id.to_owned(),
            name: id.to_owned(),
            author: String::new(),
            version: String::new(),
            description: String::new(),
            game: GameTag::Both,
            order: 100,
            requires: Vec::new(),
            conflicts: Vec::new(),
            features: Vec::new(),
            default_on: false,
            dir: None,
            preview: None,
            content: Content::default(),
            warnings: Vec::new(),
            error: None,
            stamp: 0,
        }
    }
}

// ---------------------------------------------------------------- manifest: a small TOML subset
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Str(String),
    Int(i64),
    Bool(bool),
    List(Vec<String>),
    /// Valid-looking TOML this engine has no use for (floats, dates, inline tables): kept so newer manifests still load.
    Other,
}

/// `key = value` lines, `# comments`, `[section]` headers (key becomes `section.key`), "strings" with \" \\ \n \t escapes,
/// 'literal strings', """multi-line strings""", integers, true / false, lists of strings (may span lines).
pub fn parse_manifest(text: &str) -> Result<Vec<(String, Val)>, String> {
    let c: Vec<char> = text.trim_start_matches('\u{feff}').replace("\r\n", "\n").chars().collect();
    let mut p = P { c, i: 0, line: 1 };
    let mut out: Vec<(String, Val)> = Vec::new();
    let mut section = String::new();
    loop {
        p.blank(true);
        let Some(ch) = p.peek() else { break };
        if ch == '[' {
            let start = p.i;
            while p.peek().is_some_and(|x| x != '\n') {
                p.next();
            }
            let l: String = p.c[start..p.i].iter().collect();
            let l = l.split('#').next().unwrap_or("").trim().to_owned();
            if !l.ends_with(']') {
                return Err(format!("line {}: bad [section]", p.line));
            }
            section = l.trim_matches(|x| x == '[' || x == ']').trim().to_ascii_lowercase() + ".";
            continue;
        }
        let line = p.line;
        let mut key = String::new();
        while let Some(x) = p.peek() {
            if x.is_ascii_alphanumeric() || matches!(x, '_' | '-' | '.' | '"') {
                if x != '"' {
                    key.push(x.to_ascii_lowercase());
                }
                p.next();
            } else {
                break;
            }
        }
        p.blank(false);
        if key.is_empty() || p.peek() != Some('=') {
            return Err(format!("line {line}: expected key = value"));
        }
        p.next();
        p.blank(false);
        let v = p.value().map_err(|e| format!("line {}: {e}", p.line))?;
        p.blank(false);
        if p.peek().is_some_and(|x| x != '\n') {
            return Err(format!("line {}: text after the value of {key}", p.line));
        }
        let key = format!("{section}{key}");
        if out.iter().any(|(k, _)| *k == key) {
            return Err(format!("line {line}: {key} is set twice"));
        }
        out.push((key, v));
    }
    Ok(out)
}

struct P {
    c: Vec<char>,
    i: usize,
    line: usize,
}
impl P {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }
    fn next(&mut self) -> Option<char> {
        let x = self.peek()?;
        self.i += 1;
        if x == '\n' {
            self.line += 1;
        }
        Some(x)
    }
    /// Skip spaces and comments (and line ends).
    fn blank(&mut self, lines: bool) {
        while let Some(x) = self.peek() {
            if x == '#' {
                while self.peek().is_some_and(|y| y != '\n') {
                    self.next();
                }
            } else if x == '\n' {
                if !lines {
                    return;
                }
                self.next();
            } else if x.is_whitespace() {
                self.next();
            } else {
                return;
            }
        }
    }
    fn at(&self, s: &str) -> bool {
        s.chars().enumerate().all(|(k, x)| self.c.get(self.i + k) == Some(&x))
    }
    fn string(&mut self) -> Result<String, String> {
        let q = self.next().ok_or("missing string")?;
        let triple = self.c.get(self.i) == Some(&q) && self.c.get(self.i + 1) == Some(&q);
        if triple {
            self.next();
            self.next();
            if self.peek() == Some('\n') {
                self.next();
            }
        }
        let end: String = if triple { [q; 3].iter().collect() } else { q.to_string() };
        let mut s = String::new();
        loop {
            if self.at(&end) {
                for _ in 0..end.len() {
                    self.next();
                }
                return Ok(s);
            }
            match self.next() {
                None => return Err("string without end quote".into()),
                Some('\n') if !triple => return Err("string without end quote".into()),
                Some('\\') if q == '"' => match self.next() {
                    Some('n') => s.push('\n'),
                    Some('t') => s.push(' '),
                    Some('"') => s.push('"'),
                    Some('\\') => s.push('\\'),
                    Some('\n') if triple => {
                        while self.peek().is_some_and(char::is_whitespace) {
                            self.next();
                        }
                    }
                    _ => return Err("bad \\ escape (write \\\\ for a backslash)".into()),
                },
                Some(x) => s.push(x),
            }
        }
    }
    fn value(&mut self) -> Result<Val, String> {
        match self.peek() {
            Some('"' | '\'') => Ok(Val::Str(self.string()?)),
            Some('[') => {
                self.next();
                let mut v = Vec::new();
                let mut plain = true;
                loop {
                    self.blank(true);
                    match self.peek() {
                        Some(']') => {
                            self.next();
                            return Ok(if plain { Val::List(v) } else { Val::Other });
                        }
                        Some(',') => {
                            self.next();
                        }
                        Some('"' | '\'') => v.push(self.string()?),
                        Some(_) => {
                            plain = false;
                            if self.word().is_empty() {
                                return Err("bad list".into());
                            }
                        }
                        None => return Err("list without ]".into()),
                    }
                }
            }
            Some('{') => {
                while let Some(x) = self.next() {
                    if x == '}' {
                        return Ok(Val::Other);
                    }
                    if x == '\n' {
                        break;
                    }
                }
                Err("{ without }".into())
            }
            Some(_) => {
                let w = self.word();
                Ok(match w.as_str() {
                    "true" => Val::Bool(true),
                    "false" => Val::Bool(false),
                    "" => return Err("missing value".into()),
                    _ => match w.replace('_', "").parse::<i64>() {
                        Ok(n) => Val::Int(n),
                        Err(_) if w.starts_with(|x: char| x.is_ascii_digit() || x == '-' || x == '+') => Val::Other,
                        Err(_) => return Err(format!("{w}: text needs quotes")),
                    },
                })
            }
            None => Err("missing value".into()),
        }
    }
    fn word(&mut self) -> String {
        let mut w = String::new();
        while let Some(x) = self.peek() {
            if x.is_whitespace() || matches!(x, ',' | ']' | '#') {
                break;
            }
            w.push(x);
            self.next();
        }
        w
    }
}

/// Text from a manifest as the menu shows it: no control characters, limited length.
fn clean(s: &str, max: usize) -> String {
    let t: String = s.chars().map(|c| if c == '\n' { c } else if c.is_control() { ' ' } else { c }).collect();
    let t = t.trim();
    if t.chars().count() > max { t.chars().take(max.saturating_sub(3)).collect::<String>() + "..." } else { t.to_owned() }
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 40 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Manifest text -> mod (no file access). Problems that make the mod unusable go to `error`, the rest to `warnings`.
pub fn from_manifest(id: &str, text: &str) -> Mod {
    let mut m = Mod::blank(id);
    let kv = match parse_manifest(text) {
        Ok(kv) => kv,
        Err(e) => {
            m.error = Some(format!("mod.toml: {e}"));
            return m;
        }
    };
    let mut err: Option<String> = None;
    let mut bad = |e: String| {
        err.get_or_insert(e);
    };
    let mut format = None;
    let mut game = None;
    let mut preview = None;
    for (k, v) in kv {
        match (k.as_str(), v) {
            ("format", Val::Int(n)) => format = Some(n),
            ("id", Val::Str(s)) => {
                if s != id {
                    bad(format!("id is \"{}\" but the folder is called {id}: they must be the same", clean(&s, 40)));
                }
            }
            ("name", Val::Str(s)) => m.name = clean(&s, 40).replace('\n', " "),
            ("author", Val::Str(s)) => m.author = clean(&s, 40).replace('\n', " "),
            ("version", Val::Str(s)) => m.version = clean(&s, 16).replace('\n', " "),
            ("version", Val::Int(n)) => m.version = n.to_string(),
            ("description", Val::Str(s)) => m.description = clean(&s, 1200),
            ("game", Val::Str(s)) => match GameTag::parse(&s) {
                Some(g) => game = Some(g),
                None => bad(format!("game = \"{}\": must be \"sr1\", \"sr2\" or \"both\"", clean(&s, 20))),
            },
            ("order", Val::Int(n)) => m.order = n.clamp(-1_000_000, 1_000_000),
            ("default", Val::Bool(b)) => m.default_on = b,
            ("requires", Val::List(l)) => m.requires = l,
            ("conflicts", Val::List(l)) => m.conflicts = l,
            ("preview", Val::Str(s)) => preview = Some(s),
            ("features", Val::List(l)) => {
                for f in l {
                    if FEATURES.contains(&f.as_str()) {
                        m.features.push(f);
                    } else {
                        bad(format!("feature \"{}\" is not in this version of Stilwater", clean(&f, 30)));
                    }
                }
            }
            (k @ ("format" | "id" | "name" | "author" | "version" | "description" | "game" | "order" | "default" | "requires" | "conflicts" | "preview" | "features"), _) => {
                bad(format!("{k}: wrong kind of value"));
            }
            (k, _) => m.warnings.push(format!("unknown key {k} ignored")),
        }
    }
    match format {
        None => bad("format = 1 is missing".into()),
        Some(n) if n > FORMAT => bad(format!("made for a newer Stilwater (format {n})")),
        Some(n) if n < 1 => bad("format must be 1".into()),
        _ => {}
    }
    match game {
        Some(g) => m.game = g,
        None => bad("game is missing (\"sr1\", \"sr2\" or \"both\")".into()),
    }
    if m.name.is_empty() {
        m.name = id.to_owned();
    }
    for l in [&mut m.requires, &mut m.conflicts] {
        l.retain(|x| x != id);
        l.truncate(32);
        if let Some(x) = l.iter().find(|x| !valid_id(x)) {
            bad(format!("\"{}\" is not a mod id", clean(x, 40)));
        }
    }
    m.preview = preview.map(PathBuf::from); // checked against the folder in load_mod
    m.error = err;
    m
}

// ---------------------------------------------------------------- paths and sizes
/// A path from a mod file -> the real file. Must stay inside `base`: no absolute paths, drives, `..`, nor links that leave it.
pub fn safe_file(base: &Path, rel: &str, max: u64) -> Result<PathBuf, String> {
    let shown = clean(rel, 60);
    let rel = rel.trim();
    if rel.is_empty() || rel.len() > 200 || rel.contains([':', '\0']) || rel.starts_with(['/', '\\']) {
        return Err(format!("{shown}: not a path inside the mod folder"));
    }
    let mut p = base.to_path_buf();
    for part in rel.split(['/', '\\']) {
        if part.is_empty() || part == "." || part == ".." || part.ends_with([' ', '.']) {
            return Err(format!("{shown}: not a path inside the mod folder"));
        }
        p.push(part);
    }
    check_file(base, &p, max).map_err(|e| format!("{shown}: {e}"))
}

/// Links resolved: is `p` a regular file inside `base`, at most `max` bytes?
fn check_file(base: &Path, p: &Path, max: u64) -> Result<PathBuf, String> {
    let root = base.canonicalize().map_err(|e| e.to_string())?;
    let real = p.canonicalize().map_err(|_| "file not found".to_string())?;
    if !real.starts_with(&root) {
        return Err("points outside the mod folder".into());
    }
    let md = std::fs::metadata(&real).map_err(|e| e.to_string())?;
    if !md.is_file() {
        return Err("not a file".into());
    }
    if md.len() > max {
        return Err(format!("too big ({} MB, limit {} MB)", md.len() >> 20, max >> 20));
    }
    Ok(p.to_path_buf())
}

/// Read a file of at most `max` bytes (checked while reading: the size may change after the check).
pub fn read_limited(p: &Path, max: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let f = std::fs::File::open(p).map_err(|e| e.to_string())?;
    let mut v = Vec::new();
    f.take(max + 1).read_to_end(&mut v).map_err(|e| e.to_string())?;
    if v.len() as u64 > max { Err(format!("too big (limit {} MB)", max >> 20)) } else { Ok(v) }
}

/// Files with extension `ext` directly in `<base>/<sub>`, sorted by name; a bad one is an error of the mod.
fn files_in(base: &Path, sub: &str, ext: &[&str], max: u64, all: bool) -> Result<Vec<PathBuf>, String> {
    let d = base.join(sub);
    let Ok(rd) = std::fs::read_dir(&d) else { return Ok(Vec::new()) };
    let mut v = Vec::new();
    for e in rd.flatten().take(MAX_FILES + 1) {
        let p = e.path();
        let x = p.extension().map(|x| x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !ext.contains(&x.as_str()) {
            if all && p.is_file() {
                return Err(format!("{sub}/{}: this kind of file can not be replaced by a mod", clean(&name, 60)));
            }
            continue;
        }
        check_file(base, &p, max).map_err(|e| format!("{sub}/{}: {e}", clean(&name, 60)))?;
        v.push(p);
    }
    if v.len() > MAX_FILES {
        return Err(format!("{sub}: more than {MAX_FILES} files"));
    }
    v.sort();
    Ok(v)
}

fn lower_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}
fn lower_stem(p: &Path) -> String {
    p.file_stem().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// Game files a mod may replace: data only. No .lua: the game's own script host has the full Lua library (io, os), so a
/// stranger's script must run in the sandbox of scripts/ instead.
pub const OVERRIDE_EXT: [&str; 3] = ["xtbl", "cts", "txt"];

/// One folder of mods/ -> mod (never fails: problems are in `error`).
pub fn load_mod(dir: &Path) -> Mod {
    let id = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !valid_id(&id) {
        let mut m = Mod::blank(&clean(&id, 40));
        m.error = Some("folder name: use only a-z, 0-9, _ and - (it is the mod's id)".into());
        return m;
    }
    let file = match safe_file(dir, "mod.toml", MAX_MANIFEST) {
        Ok(f) => f,
        Err(e) => {
            let mut m = Mod::blank(&id);
            m.error = Some(e);
            return m;
        }
    };
    let mut m = match read_limited(&file, MAX_MANIFEST).and_then(|b| String::from_utf8(b).map_err(|_| "mod.toml: save it as UTF-8 text".into())) {
        Ok(t) => from_manifest(&id, &t),
        Err(e) => {
            let mut m = Mod::blank(&id);
            m.error = Some(e);
            m
        }
    };
    m.dir = Some(dir.to_path_buf());
    m.stamp = stamp176(dir);
    if let Some(p) = m.preview.take() {
        match safe_file(dir, &p.to_string_lossy(), 8 << 20) {
            Ok(f) => m.preview = Some(f),
            Err(e) => m.warnings.push(format!("preview {e}")),
        }
    }
    if m.error.is_none() {
        match scan_content(dir) {
            Ok(c) => m.content = c,
            Err(e) => m.error = Some(e),
        }
    }
    if m.content.script.is_some() {
        m.default_on = false; // a script never starts by itself: the player turns it on
    }
    m
}

/// mods176: sizes + times of all files of a mod (links are not followed, at most MAX_FILES files, 6 folders deep).
fn stamp176(dir: &Path) -> u64 {
    fn walk(d: &Path, deep: u32, left: &mut usize, h: &mut u64) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        let mut v: Vec<_> = rd.flatten().take(MAX_FILES).collect();
        v.sort_by_key(|e| e.file_name());
        for e in v {
            let Ok(md) = e.metadata() else { continue };
            if *left == 0 {
                return;
            }
            *left -= 1;
            if md.is_dir() {
                if deep > 0 {
                    walk(&e.path(), deep - 1, left, h);
                }
                continue;
            }
            let t = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_nanos() as u64);
            for x in e.file_name().to_string_lossy().bytes().map(u64::from).chain([md.len(), t]) {
                *h = (*h ^ x).wrapping_mul(0x0100_0000_01b3).rotate_left(5);
            }
        }
    }
    let (mut left, mut h) = (MAX_FILES, 0xcbf2_9ce4_8422_2325);
    walk(dir, 6, &mut left, &mut h);
    h
}

fn scan_content(dir: &Path) -> Result<Content, String> {
    let buildings = files_in(dir, "buildings", &["bld"], 1 << 20, false)?;
    let props = files_in(dir, "props", &["swpm", "obj"], MAX_MESH, false)?; // mods176: + .obj
    let missions = files_in(dir, "missions", &["txt"], 1 << 20, false)?;
    let textures = files_in(dir, "textures", &["png"], MAX_IMAGE, false)?.into_iter().map(|p| (lower_stem(&p), p)).collect();
    let files = files_in(dir, "files", &OVERRIDE_EXT, MAX_OVERRIDE, true)?.into_iter().map(|p| (lower_name(&p), p)).collect();
    let script = dir.join("scripts").join("main.lua");
    let script = if script.exists() { Some(check_file(dir, &script, MAX_SCRIPT).map_err(|e| format!("scripts/main.lua: {e}"))?) } else { None };
    Ok(Content { buildings, props, missions, textures, files, script })
}

// ---------------------------------------------------------------- the list of installed mods
fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_else(|| ".".into())
}
pub fn mods_dir() -> PathBuf {
    std::env::var("STILWATER_MODS_DIR").map_or_else(|_| exe_dir().join("mods"), PathBuf::from)
}
fn choice_file() -> PathBuf {
    std::env::var("STILWATER_MODS_FILE").map_or_else(|_| exe_dir().join("mods.txt"), PathBuf::from)
}
/// The old buildmods/ folder (bldmod.rs).
fn buildmods_dir() -> PathBuf {
    std::env::var("STILWATER_BLDMOD_DIR").map_or_else(|_| exe_dir().join("buildmods"), PathBuf::from)
}

pub const BOWLING_TEXT: &str = "Gutter Ball Lanes: a run-down 80s bowling alley on the burnt-out lot in the Projects. Walk in, step up to a lane and press E for a full ten-frame game. Other people bowl, eat and hang around inside.\n\nTurned off, the lot is back to the way Saints Row shipped it.";
pub const BASKETBALL_TEXT: &str = "Streetball on the Projects court. Walk onto the court and press E: 1 on 1, or 3 on 3 with the Saints against the Vice Kings, Los Carnales or the Westside Rollerz, first to 21.\n\nThe data used in this project was obtained from mocap.cs.cmu.edu (CMU Graphics Lab Motion Capture Database).";

fn builtin(id: &str, name: &str, text: &str) -> Mod {
    Mod { name: name.into(), author: "Whompay".into(), version: "1.0".into(), description: text.into(), game: GameTag::Sr1, order: 10, features: vec![id.into()], default_on: true, ..Mod::blank(id) }
}

/// Every mod folder, plus the two engine games when no installed mod provides them.
pub fn scan(dir: &Path, buildmods: &Path) -> Vec<Mod> {
    let mut v: Vec<Mod> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).filter(|p| !lower_name(p).starts_with(['.', '_'])).collect();
        dirs.sort();
        if dirs.len() > MAX_MODS {
            log::warn!("mods175: {} folders in {}, only the first {MAX_MODS} are read", dirs.len(), dir.display());
            dirs.truncate(MAX_MODS);
        }
        for d in dirs {
            v.push(std::panic::catch_unwind(|| load_mod(&d)).unwrap_or_else(|_| {
                let mut m = Mod::blank(&clean(&lower_name(&d), 40));
                m.error = Some("could not be read".into());
                m
            }));
        }
    }
    let has = |v: &[Mod], f: &str| v.iter().any(|m| m.id == f || m.features.iter().any(|x| x == f));
    if !has(&v, "bowling") && buildmods.join("bowling.bld").is_file() {
        v.push(builtin("bowling", "Bowling", BOWLING_TEXT));
    }
    if !has(&v, "basketball") {
        v.push(builtin("basketball", "Basketball", BASKETBALL_TEXT));
    }
    v.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
    for m in &v {
        for w in &m.warnings {
            log::warn!("mods175: {}: {w}", m.id);
        }
        if let Some(e) = &m.error {
            log::warn!("mods175: {} can not be used: {e}", m.id);
        }
    }
    v
}

// ---------------------------------------------------------------- choices
pub type Choices = HashMap<String, bool>;
pub fn parse_choices(text: &str) -> Choices {
    text.lines()
        .filter_map(|l| l.split('#').next()?.split_once('='))
        .filter_map(|(k, v)| {
            let b = match v.trim().to_ascii_lowercase().as_str() {
                "on" | "1" | "true" => true,
                "off" | "0" | "false" => false,
                _ => return None,
            };
            let k = k.trim().to_ascii_lowercase();
            valid_id(&k).then_some((k, b))
        })
        .collect()
}
fn choices_text(c: &Choices) -> String {
    let mut v: Vec<_> = c.iter().collect();
    v.sort();
    let mut s = String::from("# Stilwater mods: id = on / off (written by the MODS menu)\r\n");
    for (k, b) in v {
        s += &format!("{k} = {}\r\n", if *b { "on" } else { "off" });
    }
    s
}
pub fn chosen(m: &Mod, c: &Choices) -> bool {
    c.get(&m.id).copied().unwrap_or(m.default_on)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Active,
    Off,
    OtherGame,
    /// Chosen, but can not run now (requirement / conflict).
    Blocked(String),
    Broken(String),
}

/// Which mods run in `game`. Order = the order of `mods` ((order, id), see scan): of two conflicting mods the later one stops.
pub fn resolve(mods: &[Mod], c: &Choices, game: GameTag) -> Vec<Status> {
    let mut st: Vec<Status> = mods
        .iter()
        .map(|m| match &m.error {
            Some(e) => Status::Broken(e.clone()),
            None if !chosen(m, c) => Status::Off,
            None if !m.game.runs_in(game) => Status::OtherGame,
            None => Status::Active,
        })
        .collect();
    let name = |id: &str| mods.iter().find(|m| m.id == id).map_or_else(|| id.to_owned(), |m| m.name.clone());
    for i in 0..mods.len() {
        if st[i] != Status::Active {
            continue;
        }
        if let Some(j) = (0..i).find(|&j| st[j] == Status::Active && (mods[i].conflicts.contains(&mods[j].id) || mods[j].conflicts.contains(&mods[i].id))) {
            st[i] = Status::Blocked(format!("Does not work together with {}", mods[j].name));
        }
    }
    loop {
        let mut changed = false;
        for i in 0..mods.len() {
            if st[i] != Status::Active {
                continue;
            }
            if let Some(r) = mods[i].requires.iter().find(|r| !mods.iter().zip(&st).any(|(m, s)| m.id == **r && *s == Status::Active)) {
                let there = mods.iter().any(|m| m.id == *r);
                st[i] = Status::Blocked(if there { format!("Needs {} to be on", name(r)) } else { format!("Needs the mod \"{r}\", which is not installed") });
                changed = true;
            }
        }
        if !changed {
            return st;
        }
    }
}

/// Turn a mod on / off: also turns on what it requires and off what it conflicts with. Returns what else changed, for the menu.
pub fn set_choice(mods: &[Mod], c: &mut Choices, id: &str, on: bool) -> Option<String> {
    c.insert(id.to_owned(), on);
    if !on {
        return None;
    }
    let (mut also_on, mut also_off) = (Vec::new(), Vec::new());
    let mut todo = vec![id.to_owned()];
    let mut seen: HashSet<String> = HashSet::new();
    while let Some(x) = todo.pop() {
        if !seen.insert(x.clone()) {
            continue;
        }
        let Some(m) = mods.iter().find(|m| m.id == x) else { continue };
        if m.id != id && !chosen(m, c) {
            c.insert(x.clone(), true);
            also_on.push(m.name.clone());
        }
        for o in mods.iter().filter(|o| o.id != m.id && (m.conflicts.contains(&o.id) || o.conflicts.contains(&m.id))) {
            if chosen(o, c) && !seen.contains(&o.id) {
                c.insert(o.id.clone(), false);
                also_off.push(o.name.clone());
            }
        }
        todo.extend(m.requires.iter().cloned());
    }
    let mut t = Vec::new();
    if !also_on.is_empty() {
        t.push(format!("{} turned on too", also_on.join(", ")));
    }
    if !also_off.is_empty() {
        t.push(format!("{} turned off", also_off.join(", ")));
    }
    (!t.is_empty()).then(|| t.join(", "))
}

// ---------------------------------------------------------------- the active set
/// What the running game uses. Replaced as a whole by [`apply`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Active {
    /// (mod id, .bld file)
    pub buildings: Vec<(String, PathBuf)>,
    pub props: Vec<(String, PathBuf)>,
    pub missions: Vec<(String, PathBuf)>,
    pub textures: HashMap<String, PathBuf>,
    pub files: HashMap<String, PathBuf>,
    /// (mod id, main.lua)
    pub scripts: Vec<(String, PathBuf)>,
    pub features: [bool; 2],
    /// File names of installed mods (on or off): skipped in the old buildmods/ and propmods/ folders.
    pub owned: HashSet<String>,
    /// buildmods/bowling*.bld belongs to the built-in Bowling entry and it is off.
    pub no_old_bowling: bool,
    /// mods176: active mod -> Mod::stamp (caches of parsed content use it as a part of their key).
    pub stamps: HashMap<String, u64>,
}

pub fn build_active(mods: &[Mod], st: &[Status]) -> Active {
    let mut a = Active::default();
    let mut provided = [false; 2];
    for (m, s) in mods.iter().zip(st) {
        for p in m.content.buildings.iter().chain(&m.content.props) {
            a.owned.insert(lower_name(p));
        }
        for f in &m.features {
            if let Some(i) = FEATURES.iter().position(|x| x == f) {
                provided[i] = true;
                a.features[i] |= *s == Status::Active;
            }
        }
        if *s != Status::Active {
            continue;
        }
        let id = |p: &PathBuf| (m.id.clone(), p.clone());
        a.stamps.insert(m.id.clone(), m.stamp);
        a.buildings.extend(m.content.buildings.iter().map(id));
        a.props.extend(m.content.props.iter().map(id));
        a.missions.extend(m.content.missions.iter().map(id));
        a.scripts.extend(m.content.script.iter().map(id));
        a.textures.extend(m.content.textures.iter().cloned()); // later mods win
        a.files.extend(m.content.files.iter().cloned());
    }
    for i in 0..2 {
        a.features[i] |= !provided[i]; // nobody claims it: as before mods existed
    }
    a.no_old_bowling = !a.features[0];
    a
}

struct State {
    mods: Vec<Mod>,
    choices: Choices,
    /// files/ of the active set at startup (tables are read once).
    boot_files: HashMap<String, PathBuf>,
}
fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| {
        let mods = scan(&mods_dir(), &buildmods_dir());
        let mut choices = std::fs::read_to_string(choice_file()).map(|t| parse_choices(&t)).unwrap_or_default();
        if let Ok(v) = std::env::var("STILWATER_MODS175_SET") {
            choices.extend(parse_choices(&v.replace([',', ';'], "\n"))); // QA: "bowling=off;basketball=on"
        }
        Mutex::new(State { mods, choices, boot_files: HashMap::new() })
    })
}
fn lock(m: &Mutex<State>) -> std::sync::MutexGuard<'_, State> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
fn cur() -> &'static RwLock<Arc<Active>> {
    static C: OnceLock<RwLock<Arc<Active>>> = OnceLock::new();
    C.get_or_init(|| {
        let mut s = lock(state());
        let st = resolve(&s.mods, &s.choices, GameTag::Sr1);
        let a = build_active(&s.mods, &st);
        s.boot_files = a.files.clone();
        for i in 0..2 {
            FEATURE_ON[i].store(a.features[i], Ordering::Relaxed);
        }
        log::info!("mods175: {} mod(s) in {}: {}", s.mods.len(), mods_dir().display(), s.mods.iter().zip(&st).map(|(m, t)| format!("{} by {} [{:?}]", m.name, m.author, t)).collect::<Vec<_>>().join(", "));
        RwLock::new(Arc::new(a))
    })
}
fn ensure() {
    let _ = cur();
}
static GEN: AtomicU32 = AtomicU32::new(0);
/// Changes when the active set changes: caches of mod content compare it.
pub fn generation() -> u32 {
    GEN.load(Ordering::Acquire)
}
/// (generation, active set).
pub fn active() -> (u32, Arc<Active>) {
    let g = cur().read().unwrap_or_else(|e| e.into_inner());
    (generation(), g.clone())
}

/// What a changed active set touches in the running engine.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Change {
    /// buildings / props / textures: the city has to be built again
    pub world: bool,
    pub bowling: bool,
    pub basketball: bool,
    pub missions: bool,
    pub scripts: bool,
}

/// Make the player's choices the active set of the SR1 game that starts now. None = nothing changed.
pub fn apply() -> Option<Change> {
    if !on() {
        return None;
    }
    let old = active().1;
    let new = {
        let s = lock(state());
        let st = resolve(&s.mods, &s.choices, GameTag::Sr1);
        log::info!("mods175: game starts with: {}", s.mods.iter().zip(&st).map(|(m, t)| format!("{} {:?}", m.id, t)).collect::<Vec<_>>().join(", "));
        build_active(&s.mods, &st)
    };
    if *old == new {
        return None;
    }
    // mods176: mods that stayed on but whose files changed on disk
    let edited: HashSet<&String> = new.stamps.iter().filter(|(k, v)| old.stamps.get(*k).is_some_and(|o| o != *v)).map(|x| x.0).collect();
    let edited_tex: Vec<String> = new.textures.iter().filter(|(_, p)| edited.contains(&owner(p))).map(|x| x.0.clone()).collect();
    let ch = Change {
        world: new.buildings.iter().chain(&new.props).any(|x| edited.contains(&x.0)) || !edited_tex.is_empty() || old.buildings != new.buildings || old.props != new.props || old.textures != new.textures || old.no_old_bowling != new.no_old_bowling || old.owned != new.owned,
        bowling: old.features[0] != new.features[0],
        basketball: old.features[1] != new.features[1],
        missions: old.missions != new.missions,
        scripts: old.scripts != new.scripts,
    };
    for i in 0..2 {
        FEATURE_ON[i].store(new.features[i], Ordering::Relaxed);
    }
    RUNTIME.lock().unwrap_or_else(|e| e.into_inner()).retain(|(i, _)| !edited.contains(i)); // looked at again
    if !edited_tex.is_empty() {
        CHANGED_TEX176.lock().unwrap_or_else(|e| e.into_inner()).extend(edited_tex);
    }
    if old.textures != new.textures {
        let t = |a: &Active, b: &Active| a.textures.iter().filter(|(k, v)| b.textures.get(*k) != Some(*v)).map(|(k, _)| k.clone()).collect::<Vec<_>>();
        CHANGED_TEX176.lock().unwrap_or_else(|e| e.into_inner()).extend(t(&old, &new).into_iter().chain(t(&new, &old)));
    }
    let mut g = cur().write().unwrap_or_else(|e| e.into_inner());
    *g = Arc::new(new);
    GEN.fetch_add(1, Ordering::AcqRel);
    Some(ch)
}

/// mods176: textures whose replacement changed since the last call (names without extension).
static CHANGED_TEX176: Mutex<std::collections::BTreeSet<String>> = Mutex::new(std::collections::BTreeSet::new());
pub fn take_changed_textures176() -> HashSet<String> {
    std::mem::take(&mut *CHANGED_TEX176.lock().unwrap_or_else(|e| e.into_inner())).into_iter().collect()
}

/// Problems found while loading content (mesh does not parse, script error): shown in the menu, the mod's part is skipped.
static RUNTIME: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
pub fn report(id: &str, msg: impl Into<String>) {
    let msg = msg.into();
    log::warn!("mods175: {id}: {msg}");
    let mut r = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    if r.len() < 200 && !r.iter().any(|(i, m)| i == id && *m == msg) {
        r.push((id.to_owned(), msg));
    }
}

// ---------------------------------------------------------------- what the menu shows
#[derive(Clone, Debug)]
pub struct Entry {
    pub m: Mod,
    pub chosen: bool,
    pub status: Status,
    pub problems: Vec<String>,
    /// files/ changed since the exe started: takes effect after a restart
    pub restart: bool,
}
/// Said in the menu: parts of a mod this version does not use.
fn not_yet(c: &Content) -> Option<String> {
    let mut v = Vec::new();
    if !play_on() && !c.missions.is_empty() { v.push("missions"); }
    if !play_on() && c.script.is_some() { v.push("scripts"); }
    if !overrides_on() && !c.textures.is_empty() { v.push("textures"); }
    if !overrides_on() && !c.files.is_empty() { v.push("game files"); }
    (!v.is_empty()).then(|| format!("Not used by this version of Stilwater yet: {}", v.join(", ")))
}
/// The list for the menu (`rescan` = read the mods folder again: a folder dropped in while the game runs shows up).
pub fn entries(rescan: bool) -> Vec<Entry> {
    ensure();
    let mut s = lock(state());
    if rescan {
        s.mods = scan(&mods_dir(), &buildmods_dir());
    }
    let (a, b) = (resolve(&s.mods, &s.choices, GameTag::Sr1), resolve(&s.mods, &s.choices, GameTag::Sr2));
    let run = RUNTIME.lock().unwrap_or_else(|e| e.into_inner());
    s.mods
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let on = chosen(m, &s.choices) && m.error.is_none();
            let booted = m.content.files.iter().any(|(n, p)| s.boot_files.get(n) == Some(p));
            Entry {
                chosen: on,
                status: if m.game == GameTag::Sr2 { b[i].clone() } else { a[i].clone() },
                problems: run.iter().filter(|(id, _)| *id == m.id).map(|x| x.1.clone()).chain(not_yet(&m.content)).collect(),
                restart: overrides_on() && !m.content.files.is_empty() && on != booted,
                m: m.clone(),
            }
        })
        .collect()
}
/// Menu toggle (saved at once). Returns a message about other mods it changed.
pub fn toggle(id: &str) -> Option<String> {
    ensure();
    let mut s = lock(state());
    let m = s.mods.iter().find(|m| m.id == id)?;
    if m.error.is_some() {
        return None;
    }
    let to = !chosen(m, &s.choices);
    let State { mods, choices, .. } = &mut *s;
    let msg = set_choice(mods, choices, id, to);
    log::info!("mods175: menu: {id} {}", if to { "on" } else { "off" });
    if let Err(e) = std::fs::write(choice_file(), choices_text(choices)) {
        log::warn!("mods175: {}: {e}", choice_file().display());
        return Some("Your choice could not be saved (mods.txt)".into());
    }
    msg
}

// ---------------------------------------------------------------- images
/// PNG -> RGBA8 (at most `max_dim` on a side; the header is checked before anything is allocated).
pub fn decode_png(data: &[u8], max_dim: u32) -> Result<(u32, u32, Vec<u8>), String> {
    let mut d = png::Decoder::new_with_limits(std::io::Cursor::new(data), png::Limits { bytes: 128 << 20 });
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = d.read_info().map_err(|e| format!("not a usable PNG ({e})"))?;
    let (w, h) = (r.info().width, r.info().height);
    if w == 0 || h == 0 || w > max_dim || h > max_dim {
        return Err(format!("image is {w}x{h}, limit {max_dim}x{max_dim}"));
    }
    let size = r.output_buffer_size().filter(|n| *n <= max_dim as usize * max_dim as usize * 4).ok_or("image too big")?;
    let mut buf = vec![0u8; size];
    let f = r.next_frame(&mut buf).map_err(|e| format!("not a usable PNG ({e})"))?;
    buf.truncate(f.buffer_size());
    let rgba: Vec<u8> = match f.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Indexed => return Err("palette image not expanded".into()),
    };
    if rgba.len() != w as usize * h as usize * 4 { Err("image data has the wrong size".into()) } else { Ok((w, h, rgba)) }
}
/// PNG file -> engine texture with mips.
pub fn load_texture(p: &Path, name: &str, max_dim: u32) -> Result<sr_render::TextureData, String> {
    let (w, h, rgba) = decode_png(&read_limited(p, MAX_IMAGE)?, max_dim)?;
    Ok(sr_render::texture::from_rgba175(name, w, h, rgba))
}

/// Texture lookup hook (assets.rs `texture`): the PNG of an active mod for this game texture, if any.
pub fn texture_override(name: &str) -> Option<sr_render::TextureData> {
    if !on() || !overrides_on() {
        return None;
    }
    let (gn, a) = active();
    if a.textures.is_empty() {
        return None;
    }
    let l = name.to_ascii_lowercase();
    let stem = l.rsplit_once('.').map_or(l.as_str(), |x| x.0);
    let p = a.textures.get(stem)?;
    // mods176: every chunk asks again for its textures (18504: one street picture decoded 60 times): keep the decoded ones of this
    // mod set, up to PIC_CACHE bytes; a picture that can not be used is remembered too
    const PIC_CACHE: usize = 128 << 20;
    type Pics = (u32, usize, HashMap<String, Option<Arc<sr_render::TextureData>>>);
    static C: Mutex<Option<Pics>> = Mutex::new(None);
    if let Some(t) = C.lock().unwrap_or_else(|e| e.into_inner()).as_ref().filter(|c| c.0 == gn).and_then(|c| c.2.get(stem).cloned()) {
        return t.map(|t| sr_render::TextureData { name: name.to_owned(), ..(*t).clone() });
    }
    let t = match load_texture(p, name, MAX_IMAGE_DIM) {
        Ok(t) => {
            log::info!("mods175: texture {name} from {}", p.display());
            Some(t)
        }
        Err(e) => {
            report(&owner(p), format!("textures/{}: {e}", lower_name(p)));
            None
        }
    };
    let mut c = C.lock().unwrap_or_else(|e| e.into_inner());
    if c.as_ref().is_none_or(|x| x.0 != gn) {
        *c = Some((gn, 0, HashMap::new()));
    }
    if let Some((_, used, pics)) = c.as_mut() {
        let size = t.as_ref().map_or(0, |t| t.levels.iter().map(Vec::len).sum::<usize>());
        if *used + size <= PIC_CACHE && !pics.contains_key(stem) {
            *used += size;
            pics.insert(stem.to_owned(), t.clone().map(Arc::new));
        }
    }
    t
}
/// mods176: texture hook of sr-character (people, cars, weapons). Decoded once per mod set.
fn char_override176(name: &str) -> Option<Arc<sr_formats::peg::DecodedTexture>> {
    type Pics = HashMap<String, Option<Arc<sr_formats::peg::DecodedTexture>>>;
    static C: Mutex<Option<(u32, Pics)>> = Mutex::new(None);
    let (gn, a) = active();
    if a.textures.is_empty() {
        return None;
    }
    let l = name.to_ascii_lowercase();
    if l.ends_with(".tgn") && !a.textures.contains_key(l.trim_end_matches(".tgn")) {
        return None;
    }
    let stem = l.rsplit_once('.').map_or(l.as_str(), |x| x.0);
    let p = a.textures.get(stem)?;
    let mut c = C.lock().unwrap_or_else(|e| e.into_inner());
    if c.as_ref().is_none_or(|x| x.0 != gn) {
        *c = Some((gn, HashMap::new()));
    }
    let pics = &mut c.as_mut()?.1;
    pics.entry(stem.to_owned())
        .or_insert_with(|| match read_limited(p, MAX_IMAGE).and_then(|b| decode_png(&b, MAX_IMAGE_DIM)) {
            Ok((w, h, rgba)) => {
                log::info!("mods175: texture {name} from {} (model)", p.display());
                let has_cutout = rgba.chunks_exact(4).any(|p| p[3] < 128);
                Some(Arc::new(sr_formats::peg::DecodedTexture { name: name.to_owned(), width: w as usize, height: h as usize, format: 0x192, rgba, has_cutout }))
            }
            Err(e) => {
                report(&owner(p), format!("textures/{}: {e}", lower_name(p)));
                None
            }
        })
        .clone()
}
/// Id of the mod a content file belongs to (`<mods>/<id>/<kind>/<file>`).
fn owner(p: &Path) -> String {
    p.parent().and_then(Path::parent).map(lower_name).unwrap_or_default()
}

/// Game file lookup hook (sr-formats PackSet): the replacement for a game file, if an active mod has one. Never .lua.
fn file_override(name: &str) -> Option<Vec<u8>> {
    let (_, a) = active();
    if a.files.is_empty() {
        return None;
    }
    let p = a.files.get(&name.to_ascii_lowercase())?;
    match read_limited(p, MAX_OVERRIDE).and_then(|b| check_table(&lower_name(p), &b).map(|()| b)) {
        Ok(b) => {
            log::info!("mods175: game file {name} from {}", p.display());
            Some(b)
        }
        Err(e) => {
            report(&owner(p), format!("files/{}: {e}", lower_name(p)));
            None
        }
    }
}
/// A replaced .xtbl must be well-formed enough for the engine's readers: every tag closed in order.
pub fn check_table(name: &str, b: &[u8]) -> Result<(), String> {
    if !name.ends_with(".xtbl") {
        return Ok(());
    }
    let t = String::from_utf8_lossy(b);
    let mut stack: Vec<String> = Vec::new();
    let mut rest = &*t;
    let mut any = false;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        if let Some(r) = rest.strip_prefix("!--") {
            rest = &r[r.find("-->").ok_or("comment without -->")? + 3..];
            continue;
        }
        let j = rest.find('>').ok_or("tag without >")?;
        let tag = rest[..j].trim().to_owned();
        rest = &rest[j + 1..];
        if tag.starts_with(['?', '!']) || tag.ends_with('/') {
            continue;
        }
        any = true;
        if let Some(c) = tag.strip_prefix('/') {
            match stack.pop() {
                Some(o) if o == c.trim() => {}
                Some(o) => return Err(format!("<{}> closed by </{}>", clean(&o, 40), clean(c, 40))),
                None => return Err(format!("</{}> was never opened", clean(c, 40))),
            }
        } else {
            stack.push(tag.split_whitespace().next().unwrap_or("").to_owned());
            if stack.len() > 200 {
                return Err("tags nested too deep".into());
            }
        }
    }
    if let Some(o) = stack.pop() {
        return Err(format!("<{}> is never closed", clean(&o, 40)));
    }
    if any { Ok(()) } else { Err("no table in this file".into()) }
}
/// main.rs, before any game file is read.
pub fn init() {
    if on() {
        ensure();
        if overrides_on() {
            sr_formats::vpp::set_override_hook175(file_override);
            // people, cars, weapons: default OFF, not looked at in the game yet (STILWATER_MODS176_CHARTEX=1 = try)
            if std::env::var("STILWATER_MODS176_CHARTEX").is_ok_and(|v| v.trim() == "1") {
                sr_character::set_texture_hook176(char_override176);
            }
        }
    }
}

#[cfg(test)]
#[path = "mods175_tests.rs"]
mod tests;
