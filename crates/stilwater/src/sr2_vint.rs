// SPDX-License-Identifier: Apache-2.0
//! sr2ui59: retail Saints Row 2 interface runtime.
//!
//! Loads the retail `.vint_doc` documents (object trees: groups, bitmaps, texts, clips,
//! animations/tweens) and runs their retail Lua scripts (`menu_base.lua`, `pcr01.lua`, `vint_lib.lua`)
//! against the `vint_*` natives below, the way the SR2 PC exe does. Output = screen quads drawn with
//! the retail bitmap sheets (`bitmap_sheets.xtbl` rects on `ui_bms_*` pegs) and the retail fonts
//! (`fnt_head_n` / `fnt_body_n` .vf3_pc). 1280x720 virtual space, scaled to the window.
//!
//! VERIFIED (sr2pcr58 + this module): vint_doc layout, property crc = sr2_name_crc(name), the
//! transform rules (child pos = parent pos + parent scale * anchor; content at pos + scale * offset;
//! offset never moves children), tween property names (loop_mode, max_loops, start/end_value_type).
//! GUESSED: font name mapping (header_* -> fnt_head_n, thin*/body* -> fnt_body_n), the 0xeb591915
//! flag = tile/crop (source_se cuts/repeats the image), additive_alpha = light added to the picture (theme189; was: normal alpha).

use mlua::{Lua, MultiValue, Value};
use sr_formats::sr2_tables::Sr2Install;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// vint property / name hash (same CRC as sr2_name_crc: reflected 0xEDB88320, init 0, lower-case).
pub const fn vcrc(s: &str) -> u32 {
    let b = s.as_bytes();
    let mut h = 0u32;
    let mut i = 0;
    while i < b.len() {
        h ^= b[i].to_ascii_lowercase() as u32;
        let mut k = 0;
        while k < 8 {
            h = if h & 1 != 0 { (h >> 1) ^ 0xEDB8_8320 } else { h >> 1 };
            k += 1;
        }
        i += 1;
    }
    h
}

pub mod p {
    use super::vcrc;
    pub const ANCHOR: u32 = vcrc("anchor");
    pub const OFFSET: u32 = vcrc("offset");
    pub const SCALE: u32 = vcrc("scale");
    pub const TINT: u32 = vcrc("tint");
    pub const ALPHA: u32 = vcrc("alpha");
    pub const VISIBLE: u32 = vcrc("visible");
    pub const DEPTH: u32 = vcrc("depth");
    pub const ROTATION: u32 = vcrc("rotation");
    pub const IMAGE: u32 = vcrc("image");
    pub const IMAGE_CRC: u32 = vcrc("image_crc");
    pub const SOURCE_SE: u32 = vcrc("source_se");
    pub const TEXT_TAG: u32 = vcrc("text_tag");
    pub const TEXT_TAG_CRC: u32 = vcrc("text_tag_crc");
    pub const FONT: u32 = vcrc("font");
    pub const TEXT_SCALE: u32 = vcrc("text_scale");
    pub const FORCE_CASE: u32 = vcrc("force_case");
    pub const AUTO_OFFSET: u32 = vcrc("auto_offset");
    pub const CLIP_SIZE: u32 = vcrc("clip_size");
    pub const CLIP_ENABLED: u32 = vcrc("clip_enabled");
    pub const BLEND189: u32 = 0xc229_df54; // theme189: GUESSED name; "additive_alpha" on glints
    pub const RENDER_MODE: u32 = vcrc("render_mode");
    pub const TILE: u32 = 0xeb59_1915; // GUESSED name; 1 on bitmaps whose source_se crops/repeats
    // animation / tween
    pub const TARGET_NAME: u32 = vcrc("target_name");
    pub const TARGET_PROPERTY: u32 = vcrc("target_property");
    pub const TARGET_HANDLE: u32 = vcrc("target_handle");
    pub const START_VALUE: u32 = vcrc("start_value");
    pub const END_VALUE: u32 = vcrc("end_value");
    pub const START_TIME: u32 = vcrc("start_time");
    pub const DURATION: u32 = vcrc("duration");
    pub const END_EVENT: u32 = vcrc("end_event");
    pub const START_EVENT: u32 = vcrc("start_event"); // audio71
    /// audio71: internal marker 'start_event already fired' (cleared by rearm)
    pub const STARTED71: u32 = vcrc("__audio71_started");
    pub const PER_FRAME_EVENT: u32 = vcrc("per_frame_event");
    pub const IS_PAUSED: u32 = vcrc("is_paused");
    pub const STATE: u32 = vcrc("state");
    pub const LOOP_MODE: u32 = vcrc("loop_mode");
    pub const MAX_LOOPS: u32 = vcrc("max_loops");
    pub const ALGORITHM: u32 = vcrc("algorithm");
    pub const START_ANGLE: u32 = vcrc("start_angle");
    pub const END_ANGLE: u32 = vcrc("end_angle");
    pub const WORD_WRAP: u32 = vcrc("word_wrap");
    pub const WRAP_WIDTH: u32 = vcrc("wrap_width");
    pub const HORZ_ALIGN: u32 = vcrc("horz_align");
    pub const LINE_FRAME_ENABLE: u32 = vcrc("line_frame_enable");
    pub const LINE_FRAME_W: u32 = vcrc("line_frame_w");
    pub const LINE_FRAME_M: u32 = vcrc("line_frame_m");
    pub const LINE_FRAME_E: u32 = vcrc("line_frame_e");
}

#[derive(Clone, Debug, PartialEq)]
pub enum PV {
    I(i64),
    F(f32),
    S(String),
    B(bool),
    V2([f32; 2]),
    V3([f32; 3]),
}

impl PV {
    fn f(&self) -> Option<f32> {
        match self { PV::F(v) => Some(*v), PV::I(v) => Some(*v as f32), PV::B(b) => Some(*b as i32 as f32), _ => None }
    }
    fn truthy(&self) -> bool {
        match self { PV::B(b) => *b, PV::I(v) => *v != 0, PV::F(v) => *v != 0.0, PV::S(s) => !s.is_empty() && s != "false", _ => true }
    }
    fn v2(&self) -> Option<[f32; 2]> {
        match self { PV::V2(v) => Some(*v), PV::V3(v) => Some([v[0], v[1]]), PV::F(v) => Some([*v, *v]), PV::I(v) => Some([*v as f32; 2]), _ => None }
    }
    fn v3(&self) -> Option<[f32; 3]> {
        match self { PV::V3(v) => Some(*v), PV::F(v) => Some([*v; 3]), _ => None }
    }
    fn s(&self) -> Option<&str> {
        match self { PV::S(s) => Some(s), _ => None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Group, Bitmap, Circle, Text, Clip, Anim, Tween, Other }

impl Kind {
    fn of(s: &str) -> Kind {
        match s.to_ascii_lowercase().as_str() {
            "group" => Kind::Group,
            "bitmap" => Kind::Bitmap,
            "bitmap_circle" => Kind::Circle,
            "text" => Kind::Text,
            "clip" => Kind::Clip,
            "animation" => Kind::Anim,
            "tween" => Kind::Tween,
            _ => Kind::Other,
        }
    }
}

/// One parsed vint_doc object (before instancing).
#[derive(Clone, Debug)]
pub struct PObj {
    pub name: String,
    pub kind: String,
    pub props: Vec<(u32, PV)>,
    pub children: Vec<PObj>,
}

#[derive(Clone, Debug, Default)]
pub struct PDoc {
    pub pegs: Vec<String>,
    pub meta: Vec<(String, String)>,
    pub objs: Vec<PObj>,
}

/// Parse a retail `.vint_doc` (format in sr2pcr58.md, VERIFIED on pcr01/menu_base).
pub fn parse_doc(d: &[u8]) -> Option<PDoc> {
    let u32_ = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let f32_ = |o: usize| u32_(o).map(f32::from_bits);
    if u32_(0)? != 0x3027 { return None; }
    let st = u32_(0x16)? as usize;
    let n = u32_(st)? as usize;
    if n > 100_000 { return None; }
    let base = st + 8 + 4 * n;
    let mut strs = Vec::with_capacity(n);
    for i in 0..n {
        let o = base + u32_(st + 8 + 4 * i)? as usize;
        let e = d.get(o..)?.iter().position(|c| *c == 0)? + o;
        strs.push(d[o..e].iter().map(|&c| c as char).collect::<String>());
    }
    let s = |i: u32| strs.get(i as usize).cloned().unwrap_or_default();
    let npeg = u32_(0x12)? as usize;
    let mut o = 0x1e;
    let mut doc = PDoc::default();
    for _ in 0..npeg { doc.pegs.push(s(u32_(o + 1)?)); o += 5; }
    let nmeta = match u32_(0x0e)? { m @ 0..=16 => m as usize, _ => 2 };
    for _ in 0..nmeta { doc.meta.push((s(u32_(o)?), s(u32_(o + 4)?))); o += 8; }
    fn obj(d: &[u8], o: &mut usize, s: &dyn Fn(u32) -> String, u32_: &dyn Fn(usize) -> Option<u32>, f32_: &dyn Fn(usize) -> Option<f32>, depth: u32) -> Option<PObj> {
        if depth > 64 { return None; }
        let name = s(u32_(*o)?);
        let kind = s(u32_(*o + 4)?);
        let nch = u16::from_le_bytes([*d.get(*o + 8)?, *d.get(*o + 9)?]) as usize;
        let po = u32_(*o + 11)? as usize;
        *o = po;
        let mut props = Vec::new();
        loop {
            let t = *d.get(*o)?;
            if t == 0 { break; }
            let h = u32_(*o + 1)?;
            *o += 5;
            let v = match t {
                1 => { let v = u32_(*o)? as i32 as i64; *o += 4; PV::I(v) }
                2 => { let v = u32_(*o)? as i64; *o += 4; PV::I(v) }
                3 => { let v = f32_(*o)?; *o += 4; PV::F(v) }
                4 => { let v = s(u32_(*o)?); *o += 4; PV::S(v) }
                5 => { let v = *d.get(*o)?; *o += 1; PV::B(v != 0) }
                6 => { let v = [f32_(*o)?, f32_(*o + 4)?, f32_(*o + 8)?]; *o += 12; PV::V3(v) }
                7 => { let v = [f32_(*o)?, f32_(*o + 4)?]; *o += 8; PV::V2(v) }
                _ => return None,
            };
            props.push((h, v));
        }
        *o += 1;
        let mut children = Vec::with_capacity(nch);
        for _ in 0..nch { children.push(obj(d, o, s, u32_, f32_, depth + 1)?); }
        Some(PObj { name, kind, props, children })
    }
    while o < st {
        match obj(d, &mut o, &s, &u32_, &f32_, 0) {
            Some(x) => doc.objs.push(x),
            None => break,
        }
    }
    Some(doc)
}

/// Runtime object.
#[derive(Clone, Debug)]
pub struct Obj {
    pub name: String,
    pub kind: Kind,
    pub props: HashMap<u32, PV>,
    pub children: Vec<u32>,
    pub parent: u32,
    pub alive: bool,
    /// tween: finished and its final value written
    pub done: bool,
}

impl Obj {
    fn get(&self, k: u32) -> Option<&PV> { self.props.get(&k) }
    fn v2(&self, k: u32, d: [f32; 2]) -> [f32; 2] { self.get(k).and_then(PV::v2).unwrap_or(d) }
    fn f(&self, k: u32, d: f32) -> f32 { self.get(k).and_then(PV::f).unwrap_or(d) }
    fn visible(&self) -> bool { self.get(p::VISIBLE).is_none_or(PV::truthy) }
}

pub struct Doc {
    pub name: String,
    pub root: u32,
    pub alive: bool,
    pub t0: f64,
}

struct Sub {
    event: String,
    func: String,
    prio: i64,
    alive: bool,
    repeat: Option<f32>,
}

/// A bitmap: texture key + pixel rect + atlas size.
#[derive(Clone, Debug)]
pub struct Img {
    pub tex: String,
    pub rect: [f32; 4],
    pub atlas: [f32; 2],
}

pub struct Font {
    pub font: sr_font::Font,
    pub tex: String,
    pub size: [f32; 2],
}

/// Decoded texture kept on the CPU (uploaded once to the overlay renderer).
pub struct CpuTex {
    pub w: u32,
    pub h: u32,
    pub rgba: Arc<Vec<u8>>,
}

pub struct Ui {
    pub inst: Arc<Sr2Install>,
    pub objs: Vec<Obj>,
    pub docs: Vec<Doc>,
    pub time: f64,
    pub dt: f32,
    subs: Vec<Sub>,
    pub strings: HashMap<u32, String>,
    /// image name (lower) -> sheet name, rect
    sheet_rects: HashMap<String, (String, [u16; 4])>,
    image_crc: HashMap<u32, String>,
    /// texture name (lower, no .tga) -> peg stem
    peg_of: HashMap<String, String>,
    pub tex: HashMap<String, CpuTex>,
    tex_missing: HashSet<String>,
    pub uploaded: HashSet<String>,
    pub fonts: HashMap<String, Font>,
    /// queued Lua calls (function, args as handles/strings) from tweens
    events: Vec<(String, u32)>,
    pub sounds: Vec<String>,
    pub camera_focus: Option<String>,
    pub log_errors: Vec<String>,
    /// open dialog boxes: handle -> Lua callback (dialog_box_create_internal)
    pub dialogs: HashMap<i64, String>,
    next_dialog: i64,
    /// data items (handle = index + 1): name, group, values, alive
    pub items: Vec<DataItem>,
    /// (item or group name, event, Lua function, is_group)
    item_subs: Vec<(String, String, String, bool)>,
    /// ui62: vint_dataresponder_request(responder, lua_func, ...) calls waiting for the game side (Hud60 answers them)
    pub responder_reqs: Vec<(String, String, Vec<DV>)>,
    /// mouse63: screen rect [x0 y0 x1 y1] of every object drawn by the last render (own quads only)
    pub rects63: HashMap<u32, [f32; 4]>,
}

/// A game -> Lua data value (vint_dataitem_get returns these in order).
#[derive(Clone, Debug, PartialEq)]
pub enum DV { Nil, B(bool), N(f64), S(String) }

#[derive(Clone, Debug)]
pub struct DataItem {
    pub name: String,
    pub group: Option<String>,
    pub values: Vec<DV>,
    pub alive: bool,
}

pub type UiRc = Rc<RefCell<Ui>>;

pub(crate) const TEX_PREFIX: &str = "sr2ui:";

impl Ui {
    pub fn new(inst: Arc<Sr2Install>) -> Ui {
        let t0 = std::time::Instant::now();
        let mut ui = Ui {
            inst,
            objs: vec![Obj { name: String::new(), kind: Kind::Other, props: HashMap::new(), children: vec![], parent: 0, alive: false, done: false }],
            docs: Vec::new(),
            time: 0.0,
            dt: 1.0 / 60.0,
            subs: Vec::new(),
            strings: HashMap::new(),
            sheet_rects: HashMap::new(),
            image_crc: HashMap::new(),
            peg_of: HashMap::new(),
            tex: HashMap::new(),
            tex_missing: HashSet::new(),
            uploaded: HashSet::new(),
            fonts: HashMap::new(),
            events: Vec::new(),
            sounds: Vec::new(),
            camera_focus: None,
            log_errors: Vec::new(),
            dialogs: HashMap::new(),
            next_dialog: 1,
            items: Vec::new(),
            item_subs: Vec::new(),
            responder_reqs: Vec::new(),
            rects63: HashMap::new(), // mouse63
        };
        for f in ["static_US.le_strings", "platform_PC_US.le_strings"] {
            if let Some(d) = ui.inst.read(f) { crate::sr2_cutscene::load_le_strings(&d, &mut ui.strings); }
        }
        if let Some(d) = ui.inst.read("bitmap_sheets.xtbl") { ui.load_sheets(&String::from_utf8_lossy(&d)); }
        // peg index: every texture name inside the interface pegs
        let inst = ui.inst.clone();
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            if !(vn.starts_with("pegs") || vn.starts_with("common") || vn.starts_with("patch")) { continue; }
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if !l.ends_with(".peg_pc") || l.ends_with(".g_peg_pc") { continue; }
                if !(l.starts_with("ui_") || l.starts_with("interface") || l.starts_with("fnt_")) { continue; }
                let Ok(d) = v.read(e) else { continue };
                let Ok(pg) = sr_formats::sr2_peg::parse(&d) else { continue };
                let stem = l.trim_end_matches(".peg_pc").to_string();
                for b in &pg.entries {
                    let bn = b.name.to_ascii_lowercase();
                    let bn = bn.trim_end_matches(".tga").trim_end_matches(".dds").to_string();
                    ui.peg_of.entry(bn).or_insert_with(|| stem.clone());
                }
            }
        }
        // global root: safe_frame + root_animation (engine-owned objects the scripts find by name)
        let root = ui.new_obj("vint_global", Kind::Group, 0);
        ui.new_obj("safe_frame", Kind::Group, root);
        ui.new_obj("root_animation", Kind::Anim, root);
        ui.docs.push(Doc { name: "vint_global".into(), root, alive: true, t0: 0.0 });
        log::info!("sr2ui59: ui runtime {} strings, {} sheet images, {} peg textures in {:.0} ms", ui.strings.len(), ui.sheet_rects.len(), ui.peg_of.len(), t0.elapsed().as_secs_f32() * 1000.0);
        ui
    }

    fn load_sheets(&mut self, x: &str) {
        let tag = |s: &str, t: &str| -> Option<String> {
            let a = s.find(&format!("<{t}>"))? + t.len() + 2;
            let b = s[a..].find(&format!("</{t}>"))? + a;
            Some(s[a..b].trim().to_string())
        };
        for sheet in x.split("<BitmapSheets>").skip(1) {
            let sheet = sheet.split("</BitmapSheets>").next().unwrap_or("");
            let Some(sname) = tag(sheet, "Name") else { continue };
            for pr in sheet.split("<Properties>").skip(1) {
                let pr = pr.split("</Properties>").next().unwrap_or("");
                let (Some(n), Some(x0), Some(y0), Some(w), Some(h)) = (tag(pr, "Name"), tag(pr, "StartX"), tag(pr, "StartY"), tag(pr, "ImageWidth"), tag(pr, "ImageHeight")) else { continue };
                let num = |v: String| v.parse::<u16>().unwrap_or(0);
                let l = n.to_ascii_lowercase();
                self.image_crc.insert(vcrc(&l), l.clone());
                self.sheet_rects.insert(l, (sname.to_ascii_lowercase(), [num(x0), num(y0), num(w), num(h)]));
            }
        }
    }

    pub fn new_obj(&mut self, name: &str, kind: Kind, parent: u32) -> u32 {
        let h = self.objs.len() as u32;
        self.objs.push(Obj { name: name.to_string(), kind, props: HashMap::new(), children: vec![], parent, alive: true, done: false });
        if parent != 0 && let Some(pp) = self.objs.get_mut(parent as usize) { pp.children.push(h); }
        h
    }

    fn instance(&mut self, o: &PObj, parent: u32) -> u32 {
        let h = self.new_obj(&o.name, Kind::of(&o.kind), parent);
        self.objs[h as usize].props = o.props.iter().cloned().collect();
        for c in &o.children { self.instance(c, h); }
        h
    }

    pub fn obj(&self, h: u32) -> Option<&Obj> { self.objs.get(h as usize).filter(|o| o.alive && h != 0) }
    fn obj_mut(&mut self, h: u32) -> Option<&mut Obj> { if h == 0 { return None; } self.objs.get_mut(h as usize).filter(|o| o.alive) }

    /// Load a document's objects (no Lua). Returns the doc handle (1-based).
    pub fn load_doc_objects(&mut self, name: &str) -> Option<u32> {
        let d = self.inst.read(&format!("{name}.vint_doc"))?;
        let pd = parse_doc(&d)?;
        let root = self.new_obj(name, Kind::Group, 0);
        for o in &pd.objs { self.instance(o, root); }
        self.docs.push(Doc { name: name.to_string(), root, alive: true, t0: self.time });
        log::info!("sr2ui59: doc {name}: {} top objects, pegs {:?}, meta {:?}", pd.objs.len(), pd.pegs, pd.meta);
        Some(self.docs.len() as u32)
    }

    pub fn doc_find(&self, name: &str) -> u32 {
        self.docs.iter().position(|d| d.alive && d.name.eq_ignore_ascii_case(name)).map_or(0, |i| i as u32 + 1)
    }

    fn find_under(&self, h: u32, name: &str) -> u32 {
        let Some(o) = self.obj(h) else { return 0 };
        for &c in &o.children {
            if let Some(co) = self.obj(c) && co.name.eq_ignore_ascii_case(name) { return c; }
        }
        for &c in &o.children {
            let r = self.find_under(c, name);
            if r != 0 { return r; }
        }
        0
    }

    pub fn find(&self, name: &str, parent: u32, doc: u32) -> u32 {
        if parent != 0 { return self.find_under(parent, name); }
        if doc != 0 {
            return self.docs.get(doc as usize - 1).filter(|d| d.alive).map_or(0, |d| self.find_under(d.root, name));
        }
        // global objects first, then documents newest first
        for d in self.docs.iter().rev().filter(|d| d.alive) {
            let r = self.find_under(d.root, name);
            if r != 0 { return r; }
        }
        0
    }

    pub fn clone_obj(&mut self, h: u32, parent: Option<u32>) -> u32 {
        let Some(o) = self.obj(h).cloned() else { return 0 };
        let parent = parent.filter(|p| *p != 0).unwrap_or(o.parent);
        let n = self.new_obj(&o.name, o.kind, parent);
        self.objs[n as usize].props = o.props.clone();
        for c in o.children { self.clone_obj(c, Some(n)); }
        n
    }

    pub fn destroy(&mut self, h: u32) {
        let Some(o) = self.obj_mut(h) else { return };
        o.alive = false;
        let (parent, children) = (o.parent, std::mem::take(&mut o.children));
        for c in children { self.destroy(c); }
        if let Some(pp) = self.objs.get_mut(parent as usize) { pp.children.retain(|c| *c != h); }
    }

    pub fn unload_doc(&mut self, doc: u32) {
        let Some(d) = self.docs.get_mut(doc.wrapping_sub(1) as usize) else { return };
        d.alive = false;
        let r = d.root;
        self.destroy(r);
    }

    /// Reset tween "done" flags of `h` and its tween children (start_time / pause / state change).
    fn rearm(&mut self, h: u32) {
        let kids = match self.obj_mut(h) { Some(o) => { o.done = false; o.props.remove(&p::STARTED71); o.children.clone() } None => return }; // audio71
        for c in kids { if let Some(o) = self.obj_mut(c) && o.kind == Kind::Tween { o.done = false; o.props.remove(&p::STARTED71); } }
    }

    /// ui62: name of the document an object belongs to (walks up to its root).
    pub fn doc_name_of(&self, mut h: u32) -> Option<String> {
        for _ in 0..64 {
            if let Some(d) = self.docs.iter().find(|d| d.alive && d.root == h) { return Some(d.name.clone()); }
            let o = self.objs.get(h as usize)?;
            if o.parent == 0 || o.parent == h { return None; }
            h = o.parent;
        }
        None
    }

    pub fn set_prop(&mut self, h: u32, name: &str, v: PV) {
        let k = vcrc(name);
        if k == p::IMAGE_CRC {
            let c = match v { PV::I(c) => c as u32, PV::F(f) => f as i64 as u32, _ => return };
            if let Some(n) = self.image_crc.get(&c).cloned() && let Some(o) = self.obj_mut(h) { o.props.insert(p::IMAGE, PV::S(n)); }
            return;
        }
        let rearm = k == p::START_TIME || k == p::IS_PAUSED || k == p::STATE || k == p::TARGET_HANDLE;
        let Some(o) = self.obj_mut(h) else { return };
        if k == p::TEXT_TAG { o.props.remove(&p::TEXT_TAG_CRC); }
        if k == p::TEXT_TAG_CRC { o.props.remove(&p::TEXT_TAG); }
        o.props.insert(k, v);
        if rearm { self.rearm(h); }
    }

    /// Image lookup: bitmap sheet rect, else a whole peg texture.
    pub fn image(&mut self, name: &str) -> Option<Img> {
        let mut l = name.to_ascii_lowercase();
        if let Some(x) = l.strip_suffix(".tga") { l = x.to_string(); } // ui62: completion_init_wall passes "ui_ct_wall_<x>.tga"
        if let Some(p) = crate::app::sr2_pad187::hint187(&l) { l = p.to_string(); } // pad187: button hints of the menus
        // play180: SR2 PC's bitmap_sheets points 360 A, 360 X and PS3 cross at the Enter key's picture (VERIFIED: same rect), so
        // these come from the engine's glyph sheets, scaled to the 34 px of the retail 360 B / PS3 circle beside them.
        if let Some(b) = match l.as_str() { "play180_btn_a" => Some(crate::input_device::PadBtn::A), "play180_btn_x" => Some(crate::input_device::PadBtn::X), _ => None } {
            if let Some((tex, r, at)) = crate::input_device::sprite180(b) {
                let k = 34.0 / r[3].max(1.0);
                return Some(Img { tex: tex.to_string(), rect: r.map(|v| v * k), atlas: at.map(|v| v * k) });
            }
            l = "ui_ctrl_pc_key_enter".into();
        }
        // PC exe button names that are not in bitmap_sheets: ui_ctrl_PC_btn_enter -> ui_ctrl_PC_key_enter (GUESSED alias)
        if !self.sheet_rects.contains_key(&l) && l.contains("_pc_btn_") { let k = l.replace("_pc_btn_", "_pc_key_"); if self.sheet_rects.contains_key(&k) { l = k; } }
        if let Some((sheet, r)) = self.sheet_rects.get(&l).cloned() {
            let t = self.ensure_tex(&sheet)?;
            return Some(Img { tex: format!("{TEX_PREFIX}{sheet}"), rect: r.map(f32::from), atlas: t });
        }
        let t = self.ensure_tex(&l)?;
        Some(Img { tex: format!("{TEX_PREFIX}{l}"), rect: [0.0, 0.0, t[0], t[1]], atlas: t })
    }

    /// Decode a peg texture once (CPU copy). Returns its size.
    pub fn ensure_tex(&mut self, name: &str) -> Option<[f32; 2]> {
        let l = name.to_ascii_lowercase();
        if let Some(t) = self.tex.get(&l) { return Some([t.w as f32, t.h as f32]); }
        if self.tex_missing.contains(&l) { return None; }
        let r = (|| {
            let stem = self.peg_of.get(&l)?.clone();
            let pg = sr_formats::sr2_peg::parse(&self.inst.read(&format!("{stem}.peg_pc"))?).ok()?;
            let g = self.inst.read(&format!("{stem}.g_peg_pc"))?;
            let e = pg.entries.iter().find(|e| { let n = e.name.to_ascii_lowercase(); n.trim_end_matches(".tga").trim_end_matches(".dds") == l })?;
            let img = sr_formats::sr2_peg::decode(&g, e, 0, 0).ok()?;
            Some(CpuTex { w: img.width as u32, h: img.height as u32, rgba: Arc::new(img.rgba) })
        })();
        match r {
            Some(t) => { let s = [t.w as f32, t.h as f32]; self.tex.insert(l, t); Some(s) }
            None => { log::warn!("sr2ui59: texture {l} not found"); self.tex_missing.insert(l); None }
        }
    }

    /// Retail font name -> loaded font (GUESSED mapping, see module doc).
    pub fn font(&mut self, name: &str) -> Option<&Font> {
        let n = name.to_ascii_lowercase();
        let file = if n.starts_with("header") || n.starts_with("head") { "fnt_head_n" } else { "fnt_body_n" };
        if !self.fonts.contains_key(file) {
            let f = sr_font::Font::parse(&self.inst.read(&format!("{file}.vf3_pc"))?).ok()?;
            let bm = f.bitmap_name.to_ascii_lowercase();
            let bm = bm.trim_end_matches(".tga").to_string();
            let size = self.ensure_tex(&bm)?;
            self.fonts.insert(file.to_string(), Font { font: f, tex: format!("{TEX_PREFIX}{bm}"), size });
        }
        self.fonts.get(file)
    }

    /// Displayed text of a text object.
    pub fn text_of(&self, o: &Obj) -> String {
        let t = match (o.get(p::TEXT_TAG_CRC), o.get(p::TEXT_TAG)) {
            (Some(PV::I(c)), _) => self.strings.get(&(*c as u32)).cloned().unwrap_or_default(),
            (Some(PV::F(c)), _) => self.strings.get(&(*c as u32)).cloned().unwrap_or_default(),
            (_, Some(PV::S(s))) => self.strings.get(&vcrc(s)).cloned().unwrap_or_else(|| s.clone()),
            (_, Some(PV::F(v))) => format!("{v}"),
            (_, Some(PV::I(v))) => format!("{v}"),
            _ => String::new(),
        };
        let t = strip_tags(&t);
        let t = if t.contains("_IMG}") || t.contains("{MENU_UP}") { if prompt95_on() { key_imgs95(&t) } else { key_imgs62(&t) } } else { t }; // ui62; prompt95: inline key icon
        // ui62: unfilled "{0}" (completion pretitle COMPLETION_MISSION_NUMBER 'Mission {0}' is passed unfilled by the
        // retail Lua) -> dropped (GUESSED: retail text engine)
        let t = if t.contains("{0}") || t.contains("{1}") { (0..4).fold(t, |t, i| t.replace(&format!("{{{i}}}"), "")).trim().to_string() } else { t };
        match o.get(p::FORCE_CASE).and_then(PV::s) { Some(c) if c.eq_ignore_ascii_case("upper") => t.to_uppercase(), Some(c) if c.eq_ignore_ascii_case("lower") => t.to_lowercase(), _ => t }
    }

    /// Unscaled size (vint "unscaled_size"): bitmaps source_se, texts measured at text_scale.
    pub fn unscaled_size(&mut self, h: u32) -> [f32; 2] {
        let Some(o) = self.obj(h).cloned() else { return [0.0; 2] };
        match o.kind {
            Kind::Bitmap | Kind::Circle => o.get(p::SOURCE_SE).and_then(PV::v2).or_else(|| {
                let img = o.get(p::IMAGE).and_then(PV::s).map(str::to_string)?;
                self.image(&img).map(|i| [i.rect[2], i.rect[3]])
            }).unwrap_or([0.0; 2]),
            Kind::Text => {
                let ts = o.v2(p::TEXT_SCALE, [1.0, 1.0]);
                match self.text_lines(&o) { Some((lines, lh)) => [lines.iter().map(|l| l.1).fold(0.0, f32::max) * ts[0], lh * lines.len() as f32 * ts[1]], None => [0.0; 2] }
            }
            Kind::Clip => o.v2(p::CLIP_SIZE, [0.0; 2]),
            _ => [0.0, 0.0],
        }
    }

    /// Advance tweens. Queued end_event calls are run by [`run_events`].
    pub fn tick(&mut self, dt: f32) {
        self.dt = dt;
        self.time += dt as f64;
        let now = self.time;
        let n = self.objs.len();
        for h in 1..n as u32 {
            let (parent, done) = match self.obj(h) { Some(o) if o.kind == Kind::Tween => (o.parent, o.done), _ => continue };
            if done { continue; }
            let t = &self.objs[h as usize];
            let (base, anim_target, doc_root) = match self.obj(parent) {
                Some(a) if a.kind == Kind::Anim => {
                    if a.get(p::IS_PAUSED).is_some_and(PV::truthy) { continue; }
                    let base = a.f(p::START_TIME, self.doc_t0_of(parent) as f32) as f64;
                    let at = a.get(p::TARGET_HANDLE).and_then(PV::f).map_or(0, |v| v as u32);
                    (base + t.f(p::START_TIME, 0.0) as f64, at, self.doc_root_of(parent))
                }
                _ => {
                    if t.get(p::IS_PAUSED).is_some_and(PV::truthy) { continue; }
                    if let Some(PV::S(s)) = t.get(p::STATE) && (s.eq_ignore_ascii_case("disabled") || s.eq_ignore_ascii_case("paused")) { continue; }
                    (t.f(p::START_TIME, 0.0) as f64, 0, self.doc_root_of(parent))
                }
            };
            let local = now - base;
            if local < 0.0 { continue; }
            // audio71: retail tween start_event (completion.lua: fail / pass / text / cash stingers fire when their tween starts)
            if crate::sr2_audio67::audio71_on() && !self.objs[h as usize].props.contains_key(&p::STARTED71) {
                let se = self.objs[h as usize].get(p::START_EVENT).and_then(PV::s).map(str::to_string);
                self.objs[h as usize].props.insert(p::STARTED71, PV::F(1.0));
                if let Some(e) = se && !e.is_empty() { self.events.push((e, h)); }
            }
            let t = &self.objs[h as usize];
            let dur = t.f(p::DURATION, 0.0).max(0.0) as f64;
            let mode = t.get(p::LOOP_MODE).and_then(PV::s).unwrap_or("none").to_ascii_lowercase();
            let max_loops = t.f(p::MAX_LOOPS, 0.0) as i64;
            let (frac, fin) = if dur <= 1e-6 { (1.0, true) } else {
                let ph = local / dur;
                let k = ph.floor() as i64;
                let fr = ph - ph.floor();
                match mode.as_str() {
                    "bounce" => { if max_loops > 0 && k >= max_loops { (if max_loops % 2 == 1 { 1.0 } else { 0.0 }, true) } else if k % 2 == 1 { (1.0 - fr, false) } else { (fr, false) } }
                    "cycle" | "loop" => { if max_loops > 0 && k >= max_loops { (1.0, true) } else { (fr, false) } }
                    _ => if ph >= 1.0 { (1.0, true) } else { (ph, false) },
                }
            };
            let (Some(sv), Some(ev)) = (t.get(p::START_VALUE).cloned(), t.get(p::END_VALUE).cloned()) else { continue };
            let prop = t.get(p::TARGET_PROPERTY).and_then(PV::s).unwrap_or("").to_string();
            let target = match t.get(p::TARGET_HANDLE).and_then(PV::f) {
                Some(v) if v > 0.0 => v as u32,
                _ => {
                    let tn = t.get(p::TARGET_NAME).and_then(PV::s).unwrap_or("").to_string();
                    if anim_target != 0 { if self.obj(anim_target).is_some_and(|o| o.name.eq_ignore_ascii_case(&tn)) { anim_target } else { self.find_under(anim_target, &tn) } } else { self.find_under(doc_root, &tn) }
                }
            };
            let frac = frac as f32;
            let val = match (&sv, &ev) {
                (PV::V2(a), PV::V2(b)) => PV::V2([a[0] + (b[0] - a[0]) * frac, a[1] + (b[1] - a[1]) * frac]),
                (PV::V3(a), PV::V3(b)) => PV::V3([a[0] + (b[0] - a[0]) * frac, a[1] + (b[1] - a[1]) * frac, a[2] + (b[2] - a[2]) * frac]),
                (a, b) => match (a.f(), b.f()) { (Some(a), Some(b)) => PV::F(a + (b - a) * frac), _ => if fin { b.clone() } else { a.clone() } },
            };
            if target != 0 && !prop.is_empty() && let Some(o) = self.obj_mut(target) { o.props.insert(vcrc(&prop), val); }
            // yacht86f: retail tween per_frame_event (hud_gsi.lua hud_gsi_frame_animate grows the GSI box with it; was never called ->
            // box stuck at the 20 px start width, meter clipped). Marked with \u{1}: frame() passes event "per_frame_event".
            if crate::sr2_yacht86::on() && let Some(e) = self.objs[h as usize].get(p::PER_FRAME_EVENT).and_then(PV::s).map(str::to_string) && !e.is_empty() { self.events.push((format!("\u{1}{e}"), h)); }
            if fin {
                let ee = self.objs[h as usize].get(p::END_EVENT).and_then(PV::s).map(str::to_string);
                self.objs[h as usize].done = true;
                if let Some(e) = ee && !e.is_empty() { self.events.push((e, h)); }
            }
        }
    }

    fn doc_root_of(&self, mut h: u32) -> u32 {
        while let Some(o) = self.obj(h) { if o.parent == 0 { return h; } h = o.parent; }
        0
    }
    fn doc_t0_of(&self, h: u32) -> f64 {
        let r = self.doc_root_of(h);
        self.docs.iter().find(|d| d.root == r).map_or(0.0, |d| d.t0)
    }

    /// mouse63: union of the last-render screen rects of `h` and everything under it (None = not drawn).
    pub fn rect_deep63(&self, h: u32) -> Option<[f32; 4]> {
        let mut acc: Option<[f32; 4]> = None;
        let mut stack = vec![h];
        let mut n = 0;
        while let Some(c) = stack.pop() {
            n += 1;
            if n > 4096 { break; }
            if let Some(r) = self.rects63.get(&c) {
                acc = Some(match acc { Some(a) => [a[0].min(r[0]), a[1].min(r[1]), a[2].max(r[2]), a[3].max(r[3])], None => *r });
            }
            if let Some(o) = self.obj(c) { stack.extend(o.children.iter().copied()); }
        }
        acc
    }
    pub fn take_events(&mut self) -> Vec<(String, u32)> { std::mem::take(&mut self.events) }

    /// Show / hide a whole document.
    pub fn set_doc_visible(&mut self, name: &str, on: bool) {
        let r = self.docs.iter().find(|d| d.alive && d.name.eq_ignore_ascii_case(name)).map(|d| d.root);
        if let Some(r) = r && let Some(o) = self.obj_mut(r) { o.props.insert(p::VISIBLE, PV::B(on)); }
    }

    fn item_subscribers(&self, name: &str, event: &str, group: bool) -> Vec<String> {
        self.item_subs.iter().filter(|(n, e, _, g)| *g == group && n.eq_ignore_ascii_case(name) && e.eq_ignore_ascii_case(event)).map(|s| s.2.clone()).collect()
    }

    /// Subscribed Lua functions for an input event, best priority first.
    fn subscribers(&self, event: &str) -> Vec<String> {
        let mut v: Vec<&Sub> = self.subs.iter().filter(|s| s.alive && s.event.eq_ignore_ascii_case(event)).collect();
        v.sort_by_key(|s| s.prio);
        v.into_iter().map(|s| s.func.clone()).collect()
    }

    /// Draw every live document into `out` (window pixels).
    pub fn render(&mut self, out: &mut Vec<sr_ui::UiQuad>, w: f32, h: f32) {
        // sr2pcrui60: STILWATER_SR2PCRUI60_DUMP=N logs every bitmap quad of the N-th render call
        static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        DUMP60.with(|d| d.set(std::env::var("STILWATER_SR2PCRUI60_DUMP").ok().and_then(|v| v.parse::<u32>().ok()).is_some_and(|k| k > 0 && n > 0 && n % k == 0)));
        let s = (w / 1280.0).min(h / 720.0);
        let base = Xf { pos: [(w - 1280.0 * s) * 0.5, (h - 720.0 * s) * 0.5], scale: [s, s], alpha: 1.0, tint: [1.0; 3] };
        let pause180 = self.doc_find("pause_menu") != 0; // play180: retail pause menu: menu_base parks the cash / style cluster beside the frame
        // play180: with the retail pause menu open, questions go over everything (dialog_box.vint_doc: document_depth -2000), also over
        // vint_global, which holds the menu's list frame.
        let top180 = |d: &Doc| pause180 && d.name.eq_ignore_ascii_case("dialog_box");
        let order180: Vec<usize> = (0..self.docs.len()).filter(|&i| { let d = &self.docs[i]; d.alive && d.name != "vint_global" && !top180(d) }).collect();
        let mut roots: Vec<(u32, bool)> = order180.iter().map(|&i| &self.docs[i]).map(|d| (d.root, { let n = d.name.to_ascii_lowercase(); n.starts_with("hud") || n == "tutorial" || (pause180 && n == "menu_base") })).collect();
        roots.extend(self.docs.iter().filter(|d| d.alive && d.name == "vint_global").map(|d| (d.root, false)));
        roots.extend(self.docs.iter().filter(|d| d.alive && top180(d)).map(|d| (d.root, false))); // play180
        self.rects63.clear(); // mouse63
        // coord77 HUDCLIP77: retail parks HUD elements (cash change, msg boxes) just outside 1280x720; on windows wider/taller than 16:9
        // the pillarbox margins showed them (user: half '$' + white box at the right edge). Clip hud* + tutorial docs to the 1280x720 safe rect (9688: tutorial window sliver at the right edge).
        let safe = [base.pos[0], base.pos[1], base.pos[0] + 1280.0 * s, base.pos[1] + 720.0 * s];
        // hud88: full-screen effects (hud 'vignettes' = low-health blood/red edges, the 'vignette' doc = fine-aim dim) are laid out on the
        // 1280x720 frame; draw them with the frame stretched over the WHOLE viewport (else on 21:9 / 4:3 they stopped at the 16:9 safe rect).
        FULL88.with(|c| c.set(if hud88_on() { Some([w / 1280.0, h / 720.0, safe[0], safe[1], safe[2], safe[3], w, h]) } else { None }));
        let docs88: Vec<String> = order180.iter().map(|&i| &self.docs[i]).map(|d| d.name.to_ascii_lowercase()).collect();
        // hud93: background bitmaps covering the whole 1280x720 frame (completion brick wall, black fades, loading/backdrop art)
        // are scaled about the window centre to COVER the window (aspect kept, overflow cropped); text/newspaper stay in the frame.
        let full93 = if hud93_on() && ((w - (safe[2] - safe[0])).abs() > 1.0 || (h - (safe[3] - safe[1])).abs() > 1.0) { Some([safe[0], safe[1], safe[2], safe[3], w, h]) } else { None };
        for (i, (r, hud)) in roots.into_iter().enumerate() {
            FULL93.with(|c| c.set(if docs88.get(i).is_some_and(|n| n == "pause_map") { None } else { full93 })); // hud93: map pins must stay on the map art
            if hud88_on() && docs88.get(i).is_some_and(|n| n == "vignette") { self.draw(r, Xf { pos: [0.0, 0.0], scale: [w / 1280.0, h / 720.0], alpha: 1.0, tint: [1.0; 3] }, None, out); continue; } // hud88
            self.draw(r, base, if hud && hudclip77_on() { Some(safe) } else { None }, out);
        }
        FULL93.with(|c| c.set(None));
    }

    /// hud93: a bitmap whose screen rect covers the whole 16:9 frame `f` (= [x0 y0 x1 y1] of the frame, window w h) is scaled
    /// about the window centre by the smallest k >= 1 that makes it cover the window. Rotated bitmaps, bitmaps under a vint
    /// clip object and smaller elements are unchanged. Returns (pivot, origin, scale, clip).
    #[allow(clippy::type_complexity)]
    fn cover93(&mut self, o: &Obj, pos: [f32; 2], origin: [f32; 2], sc: [f32; 2], clip: Option<[f32; 4]>, f: [f32; 6]) -> ([f32; 2], [f32; 2], [f32; 2], Option<[f32; 4]>) {
        let keep = (pos, origin, sc, clip);
        let safe = [f[0], f[1], f[2], f[3]];
        if clip.is_some_and(|c| c != safe) || o.f(p::ROTATION, 0.0).sin().abs() > 0.01 { return keep; }
        let Some(name) = o.get(p::IMAGE).and_then(PV::s).map(str::to_string) else { return keep };
        let Some(img) = self.image(&name) else { return keep };
        let src = o.v2(p::SOURCE_SE, [img.rect[2], img.rect[3]]);
        let (a, b) = (origin[0], origin[0] + sc[0] * src[0]);
        let (xa, xb) = (a.min(b), a.max(b));
        let (a, b) = (origin[1], origin[1] + sc[1] * src[1]);
        let (ya, yb) = (a.min(b), a.max(b));
        let (tx, ty) = (0.012 * (f[2] - f[0]), 0.012 * (f[3] - f[1]));
        if !(xa <= f[0] + tx && xb >= f[2] - tx && ya <= f[1] + ty && yb >= f[3] - ty) { return keep; }
        let (w, h) = (f[4], f[5]);
        let (cx, cy) = (w * 0.5, h * 0.5);
        let mut k = 1.0f32;
        if xa > 0.0 && xa < cx { k = k.max(cx / (cx - xa)); }
        if xb < w && xb > cx { k = k.max((w - cx) / (xb - cx)); }
        if ya > 0.0 && ya < cy { k = k.max(cy / (cy - ya)); }
        if yb < h && yb > cy { k = k.max((h - cy) / (yb - cy)); }
        let k = k.min(4.0);
        let t = |q: [f32; 2]| [cx + (q[0] - cx) * k, cy + (q[1] - cy) * k];
        if DUMP60.with(|d| d.get()) { log::info!("hud93 cover {} img {name} rect [{xa:.0} {ya:.0} {xb:.0} {yb:.0}] k {k:.3}", o.name); }
        (t(pos), t(origin), [sc[0] * k, sc[1] * k], None)
    }

    fn draw(&mut self, h: u32, px: Xf, clip: Option<[f32; 4]>, out: &mut Vec<sr_ui::UiQuad>) {
        let Some(o) = self.obj(h).cloned() else { return };
        if !o.visible() || matches!(o.kind, Kind::Anim | Kind::Tween) { return; }
        // hud88: the hud doc's 'vignettes' group (low-health red edges) covers the whole viewport, not the 16:9 safe rect
        let full88 = FULL88.with(|c| c.get());
        let (px, clip) = match full88 { Some(f) if o.name == "vignettes" => (Xf { pos: [0.0, 0.0], scale: [f[0], f[1]], ..px }, None), _ => (px, clip) };
        // hud88: sniper scope - its black surround stops at the 1280x720 frame edge; fill the pillar/letterbox margins too
        if let Some(f) = full88 && o.name == "sniper" {
            let a = px.alpha * o.f(p::ALPHA, 1.0).clamp(0.0, 1.0) * 0.8;
            let ([x0, y0, x1, y1], [w, hh]) = ([f[2], f[3], f[4], f[5]], [f[6], f[7]]);
            for r in [[0.0, 0.0, w, y0], [0.0, y1, w, hh], [0.0, y0, x0, y1], [x1, y0, w, y1]] {
                if r[2] - r[0] > 0.5 && r[3] - r[1] > 0.5 && a > 0.001 { out.push(sr_ui::UiQuad::solid(r[0], r[1], r[2] - r[0], r[3] - r[1], [0.0, 0.0, 0.0, a])); }
            }
        }
        let anchor = o.v2(p::ANCHOR, [0.0, 0.0]);
        let scale = o.v2(p::SCALE, [1.0, 1.0]);
        let pos = [px.pos[0] + px.scale[0] * anchor[0], px.pos[1] + px.scale[1] * anchor[1]];
        let sc = [px.scale[0] * scale[0], px.scale[1] * scale[1]];
        let alpha = px.alpha * o.f(p::ALPHA, 1.0).clamp(0.0, 1.0);
        let tint = o.get(p::TINT).and_then(PV::v3).unwrap_or([1.0; 3]);
        let tint = [px.tint[0] * tint[0], px.tint[1] * tint[1], px.tint[2] * tint[2]];
        if alpha <= 0.001 { return; }
        let mut offset = o.v2(p::OFFSET, [0.0, 0.0]);
        if matches!(o.kind, Kind::Text) && let Some(PV::S(ao)) = o.get(p::AUTO_OFFSET) {
            let sz = self.unscaled_size(h);
            offset = auto_offset(ao, sz).unwrap_or(offset);
        }
        // hud88: under a non-uniform parent scale (full-viewport vignettes) a quarter-turned bitmap's local x runs along screen y:
        // its own rect takes the swapped parent scale (S*R = R*S' for +-90 deg). Uniform scale (every other HUD element) = unchanged.
        let sc_own = if (px.scale[0] - px.scale[1]).abs() > 1e-4 && o.f(p::ROTATION, 0.0).sin().abs() > 0.7 { [px.scale[1] * scale[0], px.scale[0] * scale[1]] } else { sc };
        let origin = [pos[0] + sc_own[0] * offset[0], pos[1] + sc_own[1] * offset[1]];
        let mut clip = clip;
        let colour = [tint[0], tint[1], tint[2], alpha];
        let n0 = out.len(); // mouse63
        match o.kind {
            Kind::Bitmap => { // hud88: sc_own (== sc unless non-uniform + rotated); hud93: cover93 for full-frame backgrounds
                let (p9, o9, s9, c9) = match FULL93.with(|c| c.get()) { Some(f) => self.cover93(&o, pos, origin, sc_own, clip, f), None => (pos, origin, sc_own, clip) };
                self.draw_bitmap(&o, p9, o9, s9, colour, c9, out)
            }
            Kind::Circle => self.draw_circle(&o, origin, sc, colour, out),
            Kind::Text => self.draw_text(&o, origin, sc, colour, clip, out),
            Kind::Clip => {
                if o.get(p::CLIP_ENABLED).is_none_or(PV::truthy) {
                    let cs = o.v2(p::CLIP_SIZE, [0.0, 0.0]);
                    let r = [origin[0], origin[1], origin[0] + cs[0] * sc[0].abs(), origin[1] + cs[1] * sc[1].abs()];
                    clip = Some(match clip { Some(c) => [c[0].max(r[0]), c[1].max(r[1]), c[2].min(r[2]), c[3].min(r[3])], None => r });
                }
            }
            _ => {}
        }
        if out.len() > n0 { // mouse63: remember where this object landed on screen (mouse hit tests)
            let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for q in &out[n0..] { r[0] = r[0].min(q.pos[0]); r[1] = r[1].min(q.pos[1]); r[2] = r[2].max(q.pos[0] + q.size[0]); r[3] = r[3].max(q.pos[1] + q.size[1]); }
            self.rects63.insert(h, r);
        }
        let mut kids: Vec<(f32, usize, u32)> = o.children.iter().enumerate().filter_map(|(i, &c)| self.obj(c).map(|co| (co.f(p::DEPTH, 0.0), i, c))).collect();
        // higher depth = further back = drawn first; equal depth keeps document order reversed (later = behind) GUESSED
        kids.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
        let cx = Xf { pos, scale: sc, alpha, tint };
        for (_, _, c) in kids { self.draw(c, cx, clip, out); }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_bitmap(&mut self, o: &Obj, pos: [f32; 2], origin: [f32; 2], sc: [f32; 2], colour: [f32; 4], clip: Option<[f32; 4]>, out: &mut Vec<sr_ui::UiQuad>) {
        let Some(name) = o.get(p::IMAGE).and_then(PV::s).map(str::to_string) else { return };
        let Some(img) = self.image(&name) else { return };
        let mut src = o.v2(p::SOURCE_SE, [img.rect[2], img.rect[3]]);
        let tile = o.get(p::TILE).is_some_and(PV::truthy);
        // sr2pcrui60: the 0xeb591915 flag CROPS the sheet image to source_se (from its top-left); a
        // source_se larger than the image is clamped, never repeated. Evidence: menu_base.lua sets
        // small_thumb_bg source_se (w-5, 45) on the 28 px tall ui_menu_tmp_box_b_bg and small_thumb_ns
        // (w-22, 69) on the 45 px box_b_m -> repeating drew a second box under every slider thumb.
        // No static vint_doc object asks for more than its image (checked pcr01 + menu_base).
        let tile = if tile && pcrui60_on() { src = [src[0].min(img.rect[2]), src[1].min(img.rect[3])]; false } else { tile };
        let crop = o.get(p::TILE).is_some_and(PV::truthy) && pcrui60_on();
        let add = o.get(p::BLEND189).and_then(PV::s) == Some("additive_alpha") && crate::menu_theme189::enabled(); // theme189
        let n189 = out.len();
        let rot = o.f(p::ROTATION, 0.0);
        // tiles along each axis: (local start, length, uv fraction)
        let split = |n: f32, img_n: f32| -> Vec<(f32, f32, f32)> {
            if !tile || img_n <= 0.0 { return vec![(0.0, n, 1.0)]; }
            let mut v = Vec::new();
            let mut at = 0.0;
            while at < n - 0.01 && v.len() < 256 { let l = (n - at).min(img_n); v.push((at, l, l / img_n)); at += l; }
            v
        };
        let fr = |v: Vec<(f32, f32, f32)>, n: f32, img_n: f32| if crop && img_n > 0.0 { vec![(0.0, n, n / img_n)] } else { v }; // sr2pcrui60
        for (lx, wx, ux) in fr(split(src[0], img.rect[2]), src[0], img.rect[2]) {
            for (ly, hy, uy) in fr(split(src[1], img.rect[3]), src[1], img.rect[3]) {
                let (u0, v0) = (img.rect[0] / img.atlas[0], img.rect[1] / img.atlas[1]);
                let (u1, v1) = ((img.rect[0] + img.rect[2] * ux) / img.atlas[0], (img.rect[1] + img.rect[3] * uy) / img.atlas[1]);
                // screen rect (handles mirroring by negative scale)
                let x0 = origin[0] + sc[0] * lx;
                let x1 = origin[0] + sc[0] * (lx + wx);
                let y0 = origin[1] + sc[1] * ly;
                let y1 = origin[1] + sc[1] * (ly + hy);
                let (xa, xb, ua, ub) = if x1 >= x0 { (x0, x1, u0, u1) } else { (x1, x0, u1, u0) };
                let (ya, yb, va, vb) = if y1 >= y0 { (y0, y1, v0, v1) } else { (y1, y0, v1, v0) };
                push_quad(out, &img.tex, [xa, ya, xb, yb], [ua, va, ub, vb], colour, rot, pos, clip);
                if DUMP60.with(|d| d.get()) { log::info!("pcrui60 dump {} img {} rect [{xa:.0} {ya:.0} {xb:.0} {yb:.0}] rot {rot:.2} rgba {colour:?} clip {clip:?}", o.name, name); } // sr2pcrui60
            }
        }
        if add { for q in &mut out[n189..] { q.mask = sr_ui::UiMask::Add; } } // theme189
    }

    /// prompt95: widths (font units) of the inline key images in `txt`, drawn K95H line heights tall at their sheet aspect.
    fn img_w95(&mut self, txt: &str, lh: f32) -> HashMap<String, f32> {
        let mut m = HashMap::new();
        for (t, img) in segs95(txt) { if img && !m.contains_key(&t) { let w = self.image(&t).map_or(0.0, |i| i.rect[2] / i.rect[3].max(1.0) * lh * K95H + lh * K95PAD); m.insert(t, w); } }
        m
    }

    /// Text split into lines (word wrap at wrap_width when word_wrap is on); widths in font units, + line height.
    pub fn text_lines(&mut self, o: &Obj) -> Option<(Vec<(String, f32)>, f32)> {
        let txt = self.text_of(o);
        let ts = o.v2(p::TEXT_SCALE, [1.0, 1.0]);
        let wrap = o.get(p::WORD_WRAP).is_some_and(PV::truthy);
        let ww = o.f(p::WRAP_WIDTH, 0.0);
        let fname = o.get(p::FONT).and_then(PV::s).unwrap_or("thin").to_string();
        let lh = self.font(&fname)?.font.height() as f32;
        let iw95 = if txt.contains(K95A) { self.img_w95(&txt, lh) } else { HashMap::new() }; // prompt95
        let f = &self.font(&fname)?.font;
        let meas = |s: &str| if iw95.is_empty() { f.measure(s) } else { measure95(f, s, &iw95) }; // prompt95
        let max_w = if wrap && ww > 1.0 && ts[0] > 1e-4 { ww / ts[0] } else { f32::INFINITY };
        let mut lines = Vec::new();
        for para in txt.split('\n') {
            let mut cur = String::new();
            for word in para.split(' ') {
                let cand = if cur.is_empty() { word.to_string() } else { format!("{cur} {word}") };
                if !cur.is_empty() && meas(&cand) > max_w { let w = meas(&cur); lines.push((std::mem::take(&mut cur), w)); cur = word.to_string(); } else { cur = cand; }
            }
            let w = meas(&cur);
            lines.push((cur, w));
        }
        Some((lines, lh))
    }

    fn draw_circle(&mut self, o: &Obj, origin: [f32; 2], sc: [f32; 2], colour: [f32; 4], out: &mut Vec<sr_ui::UiQuad>) {
        let Some(name) = o.get(p::IMAGE).and_then(PV::s).map(str::to_string) else { return };
        let Some(img) = self.image(&name) else { return };
        let src = o.v2(p::SOURCE_SE, [img.rect[2], img.rect[3]]);
        let (a0, a1) = (o.f(p::START_ANGLE, 0.0), o.f(p::END_ANGLE, std::f32::consts::TAU));
        if (a1 - a0).abs() < 1e-4 { return; }
        // vint angles: radians clockwise from +x on screen (GUESSED); UiMask arc: clockwise from 12 o'clock
        let h = std::f32::consts::FRAC_PI_2;
        let (mut m0, mut m1) = (a0.min(a1) + h, a0.max(a1) + h);
        let (x0, x1) = (origin[0], origin[0] + src[0] * sc[0]);
        let (y0, y1) = (origin[1], origin[1] + src[1] * sc[1]);
        let mut uv = [img.rect[0] / img.atlas[0], img.rect[1] / img.atlas[1], (img.rect[0] + img.rect[2]) / img.atlas[0], (img.rect[1] + img.rect[3]) / img.atlas[1]];
        if x1 < x0 { uv.swap(0, 2); let (a, b) = (std::f32::consts::TAU - m1, std::f32::consts::TAU - m0); m0 = a; m1 = b; }
        if y1 < y0 { uv.swap(1, 3); let (a, b) = (std::f32::consts::PI - m1, std::f32::consts::PI - m0); m0 = a; m1 = b; }
        let (xa, xb, ya, yb) = (x0.min(x1), x0.max(x1), y0.min(y1), y0.max(y1));
        out.push(sr_ui::UiQuad { texture: Some(img.tex.clone()), uv: sr_ui::rect_uv(uv), mask: sr_ui::UiMask::Arc { start: m0, end: m1 }, ..sr_ui::UiQuad::solid(xa, ya, xb - xa, yb - ya, colour) });
    }

    /// wheel82: inline images of a text ('51/[image:ui_hud_infinity]', retail hud.lua ammo text) - strip_tags drops them.
    fn inline82(&self, o: &Obj) -> Vec<String> {
        let t = match (o.get(p::TEXT_TAG_CRC), o.get(p::TEXT_TAG)) {
            (Some(PV::I(c)), _) => self.strings.get(&(*c as u32)).cloned().unwrap_or_default(),
            (Some(PV::F(c)), _) => self.strings.get(&(*c as u32)).cloned().unwrap_or_default(),
            (_, Some(PV::S(s))) => self.strings.get(&vcrc(s)).cloned().unwrap_or_else(|| s.clone()),
            _ => String::new(),
        };
        let mut v = Vec::new();
        let mut rest = t.as_str();
        while let Some(i) = rest.find("[image:") { let r = &rest[i + 7..]; let Some(j) = r.find(']') else { break }; v.push(r[..j].trim().to_string()); rest = &r[j + 1..]; }
        v
    }

    fn draw_text(&mut self, o: &Obj, origin: [f32; 2], sc: [f32; 2], colour: [f32; 4], clip: Option<[f32; 4]>, out: &mut Vec<sr_ui::UiQuad>) {
        let Some((mut lines, lh)) = self.text_lines(o) else { return };
        let imgs82 = self.inline82(o); // wheel82
        // wheel82: inline images go after the last line (GUESSED: retail puts them where the tag is; hud ammo has it at the end),
        // height 0.8 line, the line's width grows by them (alignment)
        let mut iw82 = Vec::new();
        for n in &imgs82 { if let Some(i) = self.image(n) { iw82.push((i.clone(), i.rect[2] / i.rect[3].max(1.0) * lh * 0.8)); } }
        let extra82: f32 = iw82.iter().map(|x| x.1).sum();
        if let Some(l) = lines.last_mut() { l.1 += extra82; }
        if lines.iter().all(|l| l.0.trim().is_empty()) && iw82.is_empty() { return; }
        let ts = o.v2(p::TEXT_SCALE, [1.0, 1.0]);
        let center = o.get(p::HORZ_ALIGN).and_then(PV::s).is_some_and(|a| a.eq_ignore_ascii_case("center"));
        let right = o.get(p::HORZ_ALIGN).and_then(PV::s).is_some_and(|a| a.eq_ignore_ascii_case("right"));
        let maxw = lines.iter().map(|l| l.1).fold(0.0, f32::max);
        let frame = o.get(p::LINE_FRAME_ENABLE).is_some_and(PV::truthy);
        let fr: Vec<Option<String>> = [p::LINE_FRAME_W, p::LINE_FRAME_M, p::LINE_FRAME_E].iter().map(|k| o.get(*k).and_then(PV::s).map(str::to_string)).collect();
        let (sx, sy) = (ts[0] * sc[0], ts[1] * sc[1]);
        if sx.abs() < 1e-4 || sy.abs() < 1e-4 { return; }
        for (i, (line, w)) in lines.iter().enumerate() {
            // horz_align: lines inside the block (block width maxw starts at origin; center = centred on origin GUESSED from hud_msg nw+center)
            let lx = if center { -w * 0.5 } else if right { maxw - w } else { 0.0 };
            let ly = lh * i as f32;
            if frame && !line.trim().is_empty() {
                let (x0, y0, x1, y1) = (origin[0] + lx * sx, origin[1] + ly * sy, origin[0] + (lx + w) * sx, origin[1] + (ly + lh) * sy);
                let hgt = y1 - y0;
                let mut put = |n: &Option<String>, xa: f32, xb: f32, me: &mut Self| {
                    let Some(n) = n else { return };
                    let Some(img) = me.image(n) else { return };
                    let uv = [img.rect[0] / img.atlas[0], img.rect[1] / img.atlas[1], (img.rect[0] + img.rect[2]) / img.atlas[0], (img.rect[1] + img.rect[3]) / img.atlas[1]];
                    if xb > xa { push_quad(out, &img.tex, [xa, y0, xb, y0 + hgt], uv, [1.0, 1.0, 1.0, colour[3]], 0.0, origin, clip); }
                };
                let cap = |me: &mut Self, n: &Option<String>| n.as_ref().and_then(|n| me.image(n)).map_or(0.0, |i| i.rect[2] * hgt / i.rect[3].max(1.0));
                let (cw, ce) = (cap(self, &fr[0]), cap(self, &fr[2]));
                put(&fr[0], x0 - cw, x0, self);
                put(&fr[1], x0, x1, self);
                put(&fr[2], x1, x1 + ce, self);
            }
            let fname = o.get(p::FONT).and_then(PV::s).unwrap_or("thin").to_string();
            let Some(f) = self.font(&fname) else { return };
            let tex = f.tex.clone();
            let (aw, ah) = (f.size[0], f.size[1]);
            if line.contains(K95A) { // prompt95: text runs + inline retail key icons (ui_ctrl_PC_key_*)
                let segs = segs95(line);
                let iw = self.img_w95(line, lh);
                let Some(f) = self.font(&fname) else { return };
                let mut runs: Vec<(f32, String, bool)> = Vec::new(); // (x, text or image, is_image)
                let mut x = 0.0;
                for (t, img) in segs {
                    if img { let w = iw.get(&t).copied().unwrap_or(0.0); runs.push((x, t, true)); x += w; } else { runs.push((x, t.clone(), false)); x += adv95(&f.font, &t); }
                }
                let ftex = f.tex.clone();
                let quads: Vec<(f32, Vec<sr_font::GlyphQuad>)> = runs.iter().filter(|r| !r.2).map(|r| (r.0, f.font.layout(&r.1, 0.0, 0.0, 1.0))).collect();
                for (x0, qs) in quads { for g in qs {
                    let r = [origin[0] + (lx + x0 + g.x) * sx, origin[1] + (ly + g.y) * sy, origin[0] + (lx + x0 + g.x + g.w) * sx, origin[1] + (ly + g.y + g.h) * sy];
                    let uv = [g.atlas_x as f32 / aw, g.atlas_y as f32 / ah, (g.atlas_x + g.atlas_w) as f32 / aw, (g.atlas_y + g.atlas_h) as f32 / ah];
                    push_quad(out, &ftex, r, uv, colour, 0.0, origin, clip);
                } }
                for (x0, n, _) in runs.iter().filter(|r| r.2) {
                    let Some(img) = self.image(n) else { continue };
                    let w = iw.get(n).copied().unwrap_or(0.0);
                    let (y0, y1) = (ly + lh * (1.0 - K95H) * 0.5, ly + lh * (1.0 + K95H) * 0.5);
                    let uv = [img.rect[0] / img.atlas[0], img.rect[1] / img.atlas[1], (img.rect[0] + img.rect[2]) / img.atlas[0], (img.rect[1] + img.rect[3]) / img.atlas[1]];
                    let r = [origin[0] + (lx + x0) * sx, origin[1] + y0 * sy, origin[0] + (lx + x0 + w) * sx, origin[1] + y1 * sy];
                    push_quad(out, &img.tex, r, uv, [1.0, 1.0, 1.0, colour[3]], 0.0, origin, clip); // key art keeps its own colours (GUESSED)
                }
            } else {
            for g in f.font.layout(line, 0.0, 0.0, 1.0) {
                let r = [origin[0] + (lx + g.x) * sx, origin[1] + (ly + g.y) * sy, origin[0] + (lx + g.x + g.w) * sx, origin[1] + (ly + g.y + g.h) * sy];
                let uv = [g.atlas_x as f32 / aw, g.atlas_y as f32 / ah, (g.atlas_x + g.atlas_w) as f32 / aw, (g.atlas_y + g.atlas_h) as f32 / ah];
                push_quad(out, &tex, r, uv, colour, 0.0, origin, clip);
            }
            } // prompt95
            if i + 1 == lines.len() && !iw82.is_empty() { // wheel82: inline images after the text
                let mut x = lx + (w - extra82);
                for (img, iw) in &iw82 {
                    let uv = [img.rect[0] / img.atlas[0], img.rect[1] / img.atlas[1], (img.rect[0] + img.rect[2]) / img.atlas[0], (img.rect[1] + img.rect[3]) / img.atlas[1]];
                    let r = [origin[0] + x * sx, origin[1] + (ly + lh * 0.1) * sy, origin[0] + (x + iw) * sx, origin[1] + (ly + lh * 0.9) * sy];
                    push_quad(out, &img.tex, r, uv, colour, 0.0, origin, clip);
                    x += iw;
                }
            }
        }
    }

    #[allow(dead_code)]
    fn draw_text_old(&mut self, o: &Obj, origin: [f32; 2], sc: [f32; 2], colour: [f32; 4], clip: Option<[f32; 4]>, out: &mut Vec<sr_ui::UiQuad>) {
        let txt = self.text_of(o);
        if txt.trim().is_empty() { return; }
        let ts = o.v2(p::TEXT_SCALE, [1.0, 1.0]);
        let fname = o.get(p::FONT).and_then(PV::s).unwrap_or("thin").to_string();
        let Some(f) = self.font(&fname) else { return };
        let (sx, sy) = (ts[0] * sc[0], ts[1] * sc[1]);
        if sx.abs() < 1e-4 || sy.abs() < 1e-4 { return; }
        let tex = f.tex.clone();
        let (aw, ah) = (f.size[0], f.size[1]);
        let quads = f.font.layout(&txt, 0.0, 0.0, 1.0);
        for g in quads {
            let r = [origin[0] + g.x * sx, origin[1] + g.y * sy, origin[0] + (g.x + g.w) * sx, origin[1] + (g.y + g.h) * sy];
            let uv = [g.atlas_x as f32 / aw, g.atlas_y as f32 / ah, (g.atlas_x + g.atlas_w) as f32 / aw, (g.atlas_y + g.atlas_h) as f32 / ah];
            push_quad(out, &tex, r, uv, colour, 0.0, origin, clip);
        }
    }

    /// Upload decoded textures the renderer does not have yet.
    pub fn upload(&mut self, renderer: &mut sr_render::Renderer) {
        if pcrui60_on() { renderer.set_overlay_gamma(true); } // sr2pcrui60: retail gamma-space UI blending this frame
        for (k, t) in &self.tex {
            if self.uploaded.contains(k) { continue; }
            let td = sr_render::TextureData::from_rgba(&format!("{TEX_PREFIX}{k}"), t.w, t.h, (*t.rgba).clone());
            renderer.upload_overlay_texture(&td);
            self.uploaded.insert(k.clone());
        }
    }
}

#[derive(Clone, Copy)]
struct Xf {
    pos: [f32; 2],
    scale: [f32; 2],
    alpha: f32,
    tint: [f32; 3],
}

thread_local! { static DUMP60: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

/// sr2pcrui60 fixes (gamma-space UI blending, crop flag clamp, ...). STILWATER_SR2PCRUI60=0 = s59 behaviour.
pub(crate) fn pcrui60_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2PCRUI60").map_or(true, |v| v != "0"))
}

/// auto_offset code -> offset for an element of size `sz` (n/s/e/w/ne/nw/se/sw/c).
fn auto_offset(code: &str, sz: [f32; 2]) -> Option<[f32; 2]> {
    let c = code.to_ascii_lowercase();
    let x = if c.contains('w') { 0.0 } else if c.contains('e') { -sz[0] } else { -sz[0] * 0.5 };
    let y = if c.contains('n') { 0.0 } else if c.contains('s') { -sz[1] } else { -sz[1] * 0.5 };
    if c.is_empty() { None } else { Some([x, y]) }
}

/// Retail strings carry markup like `[format]...[/format]` and `[img]..[/img]`; keep the plain text (GUESSED).
/// ui62: control placeholders in retail strings ("Press {PAUSE_MENU_IMG} to continue"). Retail PC draws the bound
/// key's icon (exe side); we write our PC key names. Mapping = this engine's SR2 bindings (GUESSED vs retail PC).
pub fn key_imgs62(s: &str) -> String {
    const K: &[(&str, &str)] = &[
        ("PAUSE_MENU_IMG", "[Esc]"), ("ATTACK_PRIMARY_IMG", "[Left Mouse]"), ("ATTACK_SECONDARY_IMG", "[Right Mouse]"),
        ("SPRINT_IMG", "[Shift]"), ("MENU_SELECT_IMG", "[Enter]"), ("MENU_BACK_IMG", "[Esc]"), ("WEAPON_MENU_IMG", "[Mouse Wheel]"),
        ("WEAPON_SELECT_IMG", "[Mouse Wheel]"), ("JUMP_IMG", "[Space]"), ("CROUCH_IMG", "[Ctrl]"), ("ACTION_IMG", "[E]"),
        ("MAP_IMG", "[M]"), ("RELOAD_IMG", "[R]"), ("FINE_AIM_IMG", "[Right Mouse]"),
    ];
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        match tail.find('}') {
            Some(j) if tail[..j].ends_with("_IMG") => {
                let n = &tail[..j];
                let k = crate::app::sr2_pad187::glyph187(n).map(|g| g.1.to_string()).or_else(|| K.iter().find(|(a, _)| *a == n).map(|(_, b)| b.trim_matches(['[', ']']).to_string())).unwrap_or_else(|| n.trim_end_matches("_IMG").replace('_', " "));
                out.push_str(&k);
                rest = &tail[j + 1..];
            }
            _ => { out.push('{'); rest = tail; }
        }
    }
    out.push_str(rest);
    out
}

/// prompt95 (STILWATER_PROMPT95, default ON, =0 = ui62 plain key names): retail PC draws the bound key's icon inline
/// for {*_IMG} (exe side). Image = bitmap_sheets ui_ctrl_PC_key_<key> (retail PC sheet). Key binds = this engine's SR2
/// bindings (same table as key_imgs62, GUESSED vs retail PC defaults); size/position of the icon in the line GUESSED.
pub(crate) fn prompt95_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PROMPT95").as_deref() != Ok("0"))
}
const K95A: char = '\u{E000}';
const K95B: char = '\u{E001}';
const K95H: f32 = 0.9; // icon height in line heights (GUESSED)
const K95PAD: f32 = 0.08; // gap after the icon in line heights (GUESSED; the 47x41 key art has its own margin)

pub fn key_imgs95(s: &str) -> String {
    const K: &[(&str, &str)] = &[
        ("PAUSE_MENU_IMG", "esc"), ("ATTACK_PRIMARY_IMG", "lmb"), ("ATTACK_SECONDARY_IMG", "rmb"), ("SPRINT_IMG", "shift"),
        ("MENU_SELECT_IMG", "enter"), ("MENU_BACK_IMG", "esc"), ("JUMP_IMG", "space"), ("CROUCH_IMG", "ctrl"), ("ACTION_IMG", "e"),
        ("MAP_IMG", "m"), ("RELOAD_IMG", "r"), ("FINE_AIM_IMG", "rmb"),
    ];
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        match tail.find('}') {
            // play180: {MENU_UP} / {MENU_DOWN} in the playlist tips
            Some(j) if crate::sr2_audio180::token_img(&tail[..j]).is_some() => {
                let k = crate::sr2_audio180::token_img(&tail[..j]).unwrap_or("");
                if !k.is_empty() { out.push(K95A); out.push_str(k); out.push(K95B); }
                rest = &tail[j + 1..];
            }
            Some(j) if tail[..j].ends_with("_IMG") => {
                let n = &tail[..j];
                if let Some(g) = crate::app::sr2_pad187::glyph187(n) { out.push(K95A); out.push_str(g.0); out.push(K95B); } // pad187
                else { match K.iter().find(|(a, _)| *a == n) {
                    Some((_, k)) => { out.push(K95A); out.push_str("ui_ctrl_pc_key_"); out.push_str(k); out.push(K95B); }
                    None => out.push_str(&key_imgs62(&rest[i..i + j + 2])),
                } }
                rest = &tail[j + 1..];
            }
            _ => { out.push('{'); rest = tail; }
        }
    }
    out.push_str(rest);
    out
}

/// prompt95: split a line into (text, false) / (image name, true) runs.
fn segs95(s: &str) -> Vec<(String, bool)> {
    let mut v = Vec::new();
    let mut rest = s;
    while let Some(i) = rest.find(K95A) {
        if i > 0 { v.push((rest[..i].to_string(), false)); }
        let tail = &rest[i + K95A.len_utf8()..];
        let j = tail.find(K95B).unwrap_or(tail.len());
        v.push((tail[..j].to_ascii_lowercase(), true));
        rest = if j < tail.len() { &tail[j + K95B.len_utf8()..] } else { "" };
    }
    if !rest.is_empty() { v.push((rest.to_string(), false)); }
    v
}

/// prompt95: pen advance of a text run incl. trailing spaces (Font::measure stops at the last glyph).
fn adv95(f: &sr_font::Font, t: &str) -> f32 {
    let tr = t.trim_end_matches(' ');
    let sp = f.glyph(32).map_or(f.height() as i32 / 3, |g| g.advance).max(1) + f.spacing;
    f.measure(tr) + (t.len() - tr.len()) as f32 * sp as f32 + if tr.is_empty() { 0.0 } else { f.spacing.max(0) as f32 }
}

/// prompt95: width of a line with inline images.
fn measure95(f: &sr_font::Font, s: &str, iw: &HashMap<String, f32>) -> f32 {
    segs95(s).iter().map(|(t, img)| if *img { iw.get(t).copied().unwrap_or(0.0) } else { adv95(f, t) }).sum()
}

fn strip_tags(s: &str) -> String {
    if !s.contains('[') { return s.to_string(); }
    let mut out = String::new();
    let mut depth = 0;
    for ch in s.chars() {
        match ch { '[' => depth += 1, ']' if depth > 0 => depth -= 1, c if depth == 0 => out.push(c), _ => {} }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn push_quad(out: &mut Vec<sr_ui::UiQuad>, tex: &str, r: [f32; 4], uv: [f32; 4], colour: [f32; 4], rot: f32, pivot: [f32; 2], clip: Option<[f32; 4]>) {
    let [mut x0, mut y0, mut x1, mut y1] = r;
    let [mut u0, mut v0, mut u1, mut v1] = uv;
    if rot.abs() > 1e-4 {
        // rotate around the element's anchor point: move the quad centre, rotate in place
        let (c, s) = (rot.cos(), rot.sin());
        let (cx, cy) = ((x0 + x1) * 0.5 - pivot[0], (y0 + y1) * 0.5 - pivot[1]);
        let (nx, ny) = (pivot[0] + cx * c - cy * s, pivot[1] + cx * s + cy * c);
        let (hw, hh) = ((x1 - x0) * 0.5, (y1 - y0) * 0.5);
        // coord77 HUDCLIP77: rotated quads ignored the clip (9690 dump: hud lockon_1, rot 90 deg, x 1881 = the white bar at the
        // right edge). Drop a rotated quad whose rotated bounds lie fully outside the clip (no partial clip for rotated quads).
        if let Some(k) = clip && hudclip77_on() {
            let (ex, ey) = (hw.abs() * c.abs() + hh.abs() * s.abs(), hw.abs() * s.abs() + hh.abs() * c.abs());
            if nx + ex <= k[0] || nx - ex >= k[2] || ny + ey <= k[1] || ny - ey >= k[3] { return; }
        }
        out.push(sr_ui::UiQuad { texture: Some(tex.to_string()), uv: sr_ui::rect_uv([u0, v0, u1, v1]), rotation: rot, ..sr_ui::UiQuad::solid(nx - hw, ny - hh, hw * 2.0, hh * 2.0, colour) });
        return;
    }
    if let Some(c) = clip {
        let (w, h) = (x1 - x0, y1 - y0);
        if w <= 0.0 || h <= 0.0 { return; }
        let (du, dv) = ((u1 - u0) / w, (v1 - v0) / h);
        if x0 < c[0] { u0 += (c[0] - x0) * du; x0 = c[0]; }
        if x1 > c[2] { u1 -= (x1 - c[2]) * du; x1 = c[2]; }
        if y0 < c[1] { v0 += (c[1] - y0) * dv; y0 = c[1]; }
        if y1 > c[3] { v1 -= (y1 - c[3]) * dv; y1 = c[3]; }
        if x1 <= x0 || y1 <= y0 { return; }
    }
    out.push(sr_ui::UiQuad { texture: Some(tex.to_string()), uv: sr_ui::rect_uv([u0, v0, u1, v1]), ..sr_ui::UiQuad::solid(x0, y0, x1 - x0, y1 - y0, colour) });
}

// ---------------------------------------------------------------------------------------------
// Lua side
// ---------------------------------------------------------------------------------------------

fn num(v: Option<&Value>) -> Option<f64> {
    match v? { Value::Integer(i) => Some(*i as f64), Value::Number(n) => Some(*n), Value::Boolean(b) => Some(*b as i32 as f64), Value::String(s) => s.to_string_lossy().trim().parse().ok(), _ => None }
}
fn hnd(v: Option<&Value>) -> u32 { num(v).map_or(0, |n| if n > 0.0 { n as u32 } else { 0 }) }
fn vstr(v: Option<&Value>) -> Option<String> {
    match v? { Value::String(s) => Some(s.to_string_lossy().to_string()), Value::Integer(i) => Some(i.to_string()), Value::Number(n) => Some(n.to_string()), _ => None }
}
fn ret(v: impl IntoIterator<Item = Value>) -> mlua::Result<MultiValue> { Ok(MultiValue::from_iter(v)) }

/// Lua 5.0 -> 5.1: `for k, v in tbl do` (implicit pairs) -> `for k, v in pairs(tbl) do`.
pub fn compat_source(src: &str) -> String {
    let mut out = String::with_capacity(src.len() + 256);
    for line in src.split_inclusive('\n') {
        let t = line.trim_start();
        if t.starts_with("for ") && let Some(i) = line.find(" in ") && let Some(j) = line[i..].find(" do").map(|j| j + i) {
            let expr = line[i + 4..j].trim();
            if !expr.is_empty() && !expr.contains('(') && !expr.contains(',') {
                out.push_str(&line[..i + 4]);
                out.push_str(&format!("pairs({expr})"));
                out.push_str(&line[j..]);
                continue;
            }
        }
        out.push_str(line);
    }
    out
}

const PRELUDE: &str = r#"
floor = math.floor
ceil = math.ceil
abs = math.abs
sqrt = math.sqrt
min = math.min
max = math.max
function delay(duration)
    if duration == nil then duration = 0 end
    local elapsed_time = 0.0
    repeat
        thread_yield()
        elapsed_time = elapsed_time + get_frame_time()
    until (elapsed_time >= duration)
end
function debug_print(...) end
"#;

/// A Lua state running retail vint documents.
pub struct VintHost {
    pub ui: UiRc,
    pub host: Rc<sr_script::ScriptHost>,
}

impl VintHost {
    pub fn new(inst: Arc<Sr2Install>) -> anyhow::Result<VintHost> {
        let ui = Rc::new(RefCell::new(Ui::new(inst.clone())));
        let src = inst.clone();
        let host = Rc::new(sr_script::ScriptHost::new(Box::new(move |n| src.read(n))).map_err(|e| anyhow::anyhow!("lua: {e}"))?);
        host.set_instruction_limit(2_000_000_000);
        host.lua().load(PRELUDE).set_name("=sr2ui_prelude").exec().map_err(|e| anyhow::anyhow!("prelude: {e}"))?;
        let vh = VintHost { ui, host };
        vh.install().map_err(|e| anyhow::anyhow!("natives: {e}"))?;
        if let Some(d) = inst.read("vint_lib.lua") {
            let s = compat_source(&sr_script::decode_source(&d));
            if let Err(e) = vh.host.load_source("vint_lib.lua", &s) { log::warn!("sr2ui59: vint_lib.lua: {e}"); }
        }
        Ok(vh)
    }

    fn install(&self) -> mlua::Result<()> {
        let h = &self.host;
        let ui = self.ui.clone();
        h.register("vint_object_find", move |_, a| {
            let name = vstr(a.get(0)).unwrap_or_default();
            let r = ui.borrow().find(&name, hnd(a.get(1)), hnd(a.get(2)));
            ret([Value::Integer(r as i64)])
        })?;
        let ui = self.ui.clone();
        h.register("vint_object_clone", move |_, a| {
            let r = ui.borrow_mut().clone_obj(hnd(a.get(0)), Some(hnd(a.get(1))));
            ret([Value::Integer(r as i64)])
        })?;
        let ui = self.ui.clone();
        h.register("vint_object_destroy", move |_, a| { ui.borrow_mut().destroy(hnd(a.get(0))); ret([]) })?;
        let ui = self.ui.clone();
        h.register("vint_object_create", move |_, a| {
            let name = vstr(a.get(0)).unwrap_or_default();
            let kind = Kind::of(&vstr(a.get(1)).unwrap_or_default());
            let mut u = ui.borrow_mut();
            let parent = match hnd(a.get(2)) { 0 => u.find("safe_frame", 0, 0), p => p };
            let r = u.new_obj(&name, kind, parent);
            ret([Value::Integer(r as i64)])
        })?;
        let ui = self.ui.clone();
        h.register("vint_set_property", move |_, a| {
            let hh = hnd(a.get(0));
            let Some(name) = vstr(a.get(1)) else { return ret([]) };
            let vals: Vec<&Value> = a.iter().skip(2).collect();
            let k = vcrc(&name);
            let v = match vals.first() {
                Some(Value::String(s)) => PV::S(s.to_string_lossy().to_string()),
                Some(Value::Boolean(b)) => PV::B(*b),
                Some(Value::Nil) | None => { if let Some(o) = ui.borrow_mut().obj_mut(hh) { o.props.remove(&k); } return ret([]); }
                _ => {
                    let ns: Vec<f32> = vals.iter().filter_map(|v| num(Some(v))).map(|f| f as f32).collect();
                    match ns.len() {
                        0 => return ret([]),
                        1 if k == p::VISIBLE => PV::B(ns[0] != 0.0),
                        1 if k == p::TEXT_TAG_CRC || k == p::IMAGE_CRC => PV::I(num(vals.first().copied()).unwrap_or(0.0) as i64),
                        1 => PV::F(ns[0]),
                        2 => PV::V2([ns[0], ns[1]]),
                        _ => PV::V3([ns[0], ns[1], ns[2]]),
                    }
                }
            };
            // ui62: a bitmap whose image the script changes takes the new image's own size (retail: completion btn_1 has
            // source_se 150x34 from the doc and gets a 360/PC button icon; thing_image 8x8 gets a 475x326 news clipping).
            // GUESSED engine rule, applied to the ui62 docs only (completion, tutorial).
            if k == p::IMAGE && let PV::S(_) = &v { let mut u = ui.borrow_mut(); if matches!(u.doc_name_of(hh).as_deref(), Some("completion") | Some("tutorial")) && let Some(o) = u.obj_mut(hh) { o.props.remove(&p::SOURCE_SE); } }
            ui.borrow_mut().set_prop(hh, &name, v);
            ret([])
        })?;
        let lua_ = self.host.lua();
        let _ = lua_.load("function vint_set_property_typed(t, h, p, a, b, c, d) vint_set_property(h, p, a, b, c, d) end").set_name("=sr2ui_typed").exec();
        let ui = self.ui.clone();
        h.register("vint_get_property", move |lua, a| {
            let hh = hnd(a.get(0));
            let Some(name) = vstr(a.get(1)) else { return ret([]) };
            let k = vcrc(&name);
            let mut u = ui.borrow_mut();
            let Some(o) = u.obj(hh).cloned() else { return ret([Value::Nil]) };
            let f2 = |v: [f32; 2]| ret([Value::Number(v[0] as f64), Value::Number(v[1] as f64)]);
            if k == vcrc("unscaled_size") { let s = u.unscaled_size(hh); return f2(s); }
            if k == vcrc("screen_size") { let s = u.unscaled_size(hh); let sc = o.v2(p::SCALE, [1.0, 1.0]); return f2([s[0] * sc[0], s[1] * sc[1]]); }
            if k == p::SOURCE_SE && o.get(k).is_none() { let s = u.unscaled_size(hh); return f2(s); }
            let v = match o.get(k) {
                Some(v) => v.clone(),
                None => match k {
                    x if x == p::SCALE => PV::V2([1.0, 1.0]),
                    x if x == p::ANCHOR || x == p::OFFSET => PV::V2([0.0, 0.0]),
                    x if x == p::TINT => PV::V3([1.0; 3]),
                    x if x == p::ALPHA => PV::F(1.0),
                    x if x == p::VISIBLE => PV::B(true),
                    x if x == p::CLIP_SIZE => PV::V2([0.0, 0.0]),
                    _ => PV::F(0.0),
                },
            };
            match v {
                PV::I(i) => ret([Value::Integer(i)]),
                PV::F(f) => ret([Value::Number(f as f64)]),
                PV::B(b) => ret([Value::Boolean(b)]),
                PV::S(s) => ret([Value::String(lua.create_string(&s)?)]),
                PV::V2(v) => f2(v),
                PV::V3(v) => ret([Value::Number(v[0] as f64), Value::Number(v[1] as f64), Value::Number(v[2] as f64)]),
            }
        })?;
        let ui = self.ui.clone();
        h.register("vint_document_find", move |_, a| { let r = ui.borrow().doc_find(&vstr(a.get(0)).unwrap_or_default()); ret([Value::Integer(r as i64)]) })?;
        let ui = self.ui.clone();
        let weak = Rc::downgrade(&self.host);
        h.register("vint_document_load", move |_, a| {
            let name = vstr(a.get(0)).unwrap_or_default();
            let Some(host) = weak.upgrade() else { return ret([Value::Integer(0)]) };
            let r = load_doc(&ui, &host, &name);
            ret([Value::Integer(r as i64)])
        })?;
        let ui = self.ui.clone();
        let weak = Rc::downgrade(&self.host);
        h.register("vint_document_unload", move |_, a| {
            let d = hnd(a.get(0));
            let name = ui.borrow().docs.get(d.wrapping_sub(1) as usize).map(|x| x.name.clone());
            if let (Some(n), Some(host)) = (name, weak.upgrade()) { call_global(&host, &format!("{n}_cleanup"), vec![]); }
            ui.borrow_mut().unload_doc(d);
            ret([])
        })?;
        let ui = self.ui.clone();
        h.register("vint_get_time_index", move |_, _| ret([Value::Number(ui.borrow().time)]))?;
        let ui = self.ui.clone();
        h.register("get_frame_time", move |_, _| ret([Value::Number(ui.borrow().dt as f64)]))?;
        let ui = self.ui.clone();
        h.register("vint_subscribe_to_input_event", move |_, a| {
            let mut u = ui.borrow_mut();
            u.subs.push(Sub { event: vstr(a.get(1)).unwrap_or_default(), func: vstr(a.get(2)).unwrap_or_default(), prio: num(a.get(3)).map_or(50, |v| v as i64), alive: true, repeat: None });
            ret([Value::Integer(u.subs.len() as i64)])
        })?;
        let ui = self.ui.clone();
        h.register("vint_unsubscribe_to_input_event", move |_, a| { let i = hnd(a.get(0)); if let Some(s) = ui.borrow_mut().subs.get_mut(i.wrapping_sub(1) as usize) { s.alive = false; } ret([]) })?;
        let ui = self.ui.clone();
        h.register("vint_set_input_params", move |_, a| { let i = hnd(a.get(0)); if let Some(s) = ui.borrow_mut().subs.get_mut(i.wrapping_sub(1) as usize) { s.repeat = num(a.get(1)).map(|v| v as f32); } ret([]) })?;
        let ui = self.ui.clone();
        h.register("vint_insert_values_in_string", move |lua, a| {
            // ui62: the format and the values may be string tags ("COMPLETION_MISSION_FAILED" = "{0} FAILED") -> resolve first
            let tag = |x: String| -> String { ui.borrow().strings.get(&vcrc(&x)).cloned().unwrap_or(x) };
            let mut s = tag(vstr(a.get(0)).unwrap_or_default());
            if let Some(Value::Table(t)) = a.get(1) {
                for i in 0..10 {
                    let v = t.raw_get::<Value>(i).ok().and_then(|v| vstr(Some(&v))).map(tag);
                    if let Some(v) = v { s = s.replace(&format!("{{{i}}}"), &v); }
                }
            }
            ret([Value::String(lua.create_string(&s)?)])
        })?;
        h.register("vint_hack_is_std_res", |_, _| ret([Value::Boolean(false)]))?;
        h.register("get_language", |lua, _| ret([Value::String(lua.create_string("US")?)]))?;
        h.register("pause_menu_is_using_southpaw_control_scheme", |_, _| ret([Value::Boolean(false)]))?;
        // 1234567 -> "1,234,567" (retail PC US formatting GUESSED)
        h.register("format_int_to_string", |lua, a| {
            let v = num(a.get(0)).unwrap_or(0.0) as i64;
            let s = v.abs().to_string();
            let mut o = String::new();
            for (i, c) in s.chars().enumerate() { if i > 0 && (s.len() - i) % 3 == 0 { o.push(','); } o.push(c); }
            if v < 0 { o.insert(0, '-'); }
            ret([Value::String(lua.create_string(&o)?)])
        })?;
        let ui = self.ui.clone();
        h.register("vint_object_rename", move |_, a| { let hh = hnd(a.get(0)); if let Some(n) = vstr(a.get(1)) && let Some(o) = ui.borrow_mut().obj_mut(hh) { o.name = n; } ret([]) })?;
        let ui = self.ui.clone();
        h.register("vint_dataitem_get", move |lua, a| {
            let i = hnd(a.get(0));
            let vals = ui.borrow().items.get(i.wrapping_sub(1) as usize).map(|d| d.values.clone()).unwrap_or_default();
            let mut out = Vec::with_capacity(vals.len());
            for v in vals { out.push(match v { DV::Nil => Value::Nil, DV::B(b) => Value::Boolean(b), DV::N(n) => Value::Number(n), DV::S(s) => Value::String(lua.create_string(&s)?) }); }
            ret(out)
        })?;
        let ui = self.ui.clone();
        h.register("vint_dataitem_add_subscription", move |_, a| { ui.borrow_mut().item_subs.push((vstr(a.get(0)).unwrap_or_default(), vstr(a.get(1)).unwrap_or_default(), vstr(a.get(2)).unwrap_or_default(), false)); ret([Value::Integer(1)]) })?;
        let ui = self.ui.clone();
        h.register("vint_datagroup_add_subscription", move |_, a| { ui.borrow_mut().item_subs.push((vstr(a.get(0)).unwrap_or_default(), vstr(a.get(1)).unwrap_or_default(), vstr(a.get(2)).unwrap_or_default(), true)); ret([Value::Integer(1)]) })?;
        // ui62: data responders (tutorial_responder, completion_populate, pause menu ...): queued for the game side
        // vint_lib.lua's vint_dataresponder_request = internal request + thread_yield until vint_dataresponder_finished
        // (VERIFIED vint_lib.lua:119); we answer every request in the same frame -> finished is always true.
        h.register("vint_dataresponder_finished", |_, _| ret([Value::Boolean(true)]))?;
        let ui = self.ui.clone();
        h.register("vint_internal_dataresponder_request", move |_, a| {
            let vals: Vec<DV> = a.iter().skip(2).map(|v| match v { Value::Boolean(b) => DV::B(*b), Value::Integer(i) => DV::N(*i as f64), Value::Number(n) => DV::N(*n), Value::String(s) => DV::S(s.to_string_lossy().to_string()), _ => DV::Nil }).collect();
            ui.borrow_mut().responder_reqs.push((vstr(a.get(0)).unwrap_or_default(), vstr(a.get(1)).unwrap_or_default(), vals));
            ret([])
        })?;
        h.register("get_platform", |lua, _| ret([Value::String(lua.create_string("PC")?)]))?;
        h.register("get_ps3_button_swap", |_, _| ret([Value::Boolean(false)]))?;
        h.register("get_pending_game_play_mode", |lua, _| ret([Value::String(lua.create_string("Single player")?)]))?;
        h.register("peg_load", |_, _| ret([]))?;
        h.register("peg_unload", |_, _| ret([]))?;
        let ui = self.ui.clone();
        h.register("audio_play", move |_, a| { let mut hd = 0; if let Some(s) = vstr(a.get(0)) { if crate::sr2_sfx61::on62() { if crate::sr2_audio67::audio71_on() { hd = crate::sr2_sfx61::ui71(&s); } else { crate::sr2_sfx61::ui61(&s); } } let mut u = ui.borrow_mut(); if u.sounds.len() > 256 { u.sounds.clear(); } u.sounds.push(s); } ret([Value::Integer(hd)]) })?; // sound62: vint UI sounds play (SYS_* cues) // audio71: handle returned, list capped
        // audio71: retail vint_lib.lua vint_init_general_audio() turns every Menu_sound_* name into audio_get_audio_id(name); this was
        // an unregistered stub (nil) -> every menu/creator/dialog/completion audio_play(nil) was silent. The id = the cue name itself.
        h.register("audio_get_audio_id", |lua, a| { if crate::sr2_audio67::audio71_on() && let Some(s) = vstr(a.get(0)) { return ret([Value::String(lua.create_string(&s)?)]); } ret([]) })?;
        h.register("audio_stop", |_, a| { if crate::sr2_audio67::audio71_on() && let Some(n) = num(a.get(0)) { crate::sr2_sfx61::stop71(n as i64); } ret([]) })?; // audio71
        h.register("audio_fade_out", |_, a| { if crate::sr2_audio67::audio71_on() && let Some(n) = num(a.get(0)) { crate::sr2_sfx61::stop71(n as i64); } ret([]) })?; // audio71 (fade length ignored: 50 ms in completion.lua)
        let ui = self.ui.clone();
        h.register("store_set_camera_pos", move |_, a| { ui.borrow_mut().camera_focus = vstr(a.get(0)); ret([]) })?;
        // dialog boxes (engine side of dialog_box.lua, GUESSED from its calls): create -> dialog_box_open_internal;
        // set_result(handle, idx, action): CLOSE (2) -> animate out + callback(idx, action); NAVIGATE (3) -> callback.
        let ui = self.ui.clone();
        h.register("dialog_box_create_internal", move |lua, a| {
            let v: Vec<Value> = a.iter().cloned().collect();
            let g = |i: usize| v.get(i).cloned().unwrap_or(Value::Nil);
            let handle = { let mut u = ui.borrow_mut(); let hd = u.next_dialog; u.next_dialog += 1; u.dialogs.insert(hd, vstr(v.get(2)).unwrap_or_default()); hd };
            let default = match g(10) { Value::Nil => Value::Integer(0), x => x };
            // dialog_box_open_internal(handle, header, body, default, is_spinner, is_confirmation, priority, fullscreen_fade, o1..o4)
            let args = vec![Value::Integer(handle), g(0), g(1), default, g(5), g(4), g(3), Value::Boolean(false), g(6), g(7), g(8), g(9)];
            if let Ok(Value::Function(f)) = lua.globals().raw_get::<Value>("dialog_box_open_internal") && let Err(e) = f.call::<MultiValue>(MultiValue::from_iter(args)) { log::warn!("sr2ui59 dialog_box_open_internal: {e}"); }
            ret([Value::Integer(handle)])
        })?;
        let ui = self.ui.clone();
        h.register("dialog_box_set_result", move |lua, a| {
            let hd = num(a.get(0)).unwrap_or(0.0) as i64;
            let idx = num(a.get(1)).unwrap_or(-1.0) as i64;
            let action = num(a.get(2)).unwrap_or(0.0) as i64;
            let cb = if action == 2 || action == 1 { ui.borrow_mut().dialogs.remove(&hd) } else { ui.borrow().dialogs.get(&hd).cloned() };
            if (action == 2 || action == 1) && let Ok(Value::Function(f)) = lua.globals().raw_get::<Value>("dialog_box_close") && let Err(e) = f.call::<MultiValue>(MultiValue::from_iter([Value::Boolean(true)])) { log::warn!("sr2ui59 dialog_box_close: {e}"); }
            if let Some(cb) = cb && let Ok(Value::Function(f)) = lua.globals().raw_get::<Value>(cb.as_str()) && let Err(e) = f.call::<MultiValue>(MultiValue::from_iter([Value::Integer(idx), Value::Integer(action)])) { log::warn!("sr2ui59 dialog cb {cb}: {e}"); }
            ret([])
        })?;
        let weak = Rc::downgrade(&self.host);
        h.register("thread_new", move |_, a| {
            let Some(host) = weak.upgrade() else { return ret([Value::Integer(-1)]) };
            let name = vstr(a.get(0)).unwrap_or_default();
            let args: Vec<Value> = a.iter().skip(1).cloned().collect();
            match host.spawn(&name, args) { Ok(Some(t)) => ret([Value::Integer(t)]), _ => ret([Value::Integer(-1)]) }
        })?;
        Ok(())
    }

    /// Load a document + its Lua (+ doc_dependency first) and call `<name>_init`.
    pub fn load(&self, name: &str) -> u32 { load_doc(&self.ui, &self.host, name) }

    /// One frame: tweens, their end events, Lua threads.
    pub fn frame(&self, dt: f32) {
        self.ui.borrow_mut().tick(dt);
        let ev = self.ui.borrow_mut().take_events();
        for (f, th) in ev {
            let (f, kind) = match f.strip_prefix('\u{1}') { Some(x) => (x.to_string(), "per_frame_event"), None => (f, "tween_end") }; // yacht86f
            let s = self.host.lua().create_string(kind).map(Value::String).unwrap_or(Value::Nil);
            call_global(&self.host, &f, vec![Value::Integer(th as i64), s]);
        }
        self.host.tick(dt as f64);
        for e in self.host.errors().iter().skip(self.ui.borrow().log_errors.len()) { log::warn!("sr2ui59 lua: {e}"); }
        let n = self.host.errors().len();
        let mut u = self.ui.borrow_mut();
        while u.log_errors.len() < n { u.log_errors.push(String::new()); }
    }

    /// ui62: call a global Lua function with game data values. False if it does not exist.
    pub fn call(&self, name: &str, args: &[DV]) -> bool {
        let lua = self.host.lua();
        let vals: Vec<Value> = args.iter().map(|v| match v { DV::Nil => Value::Nil, DV::B(b) => Value::Boolean(*b), DV::N(n) => Value::Number(*n), DV::S(s) => lua.create_string(s).map(Value::String).unwrap_or(Value::Nil) }).collect();
        call_global(&self.host, name, vals)
    }

    /// ui62: take the queued vint_dataresponder_request calls (responder, Lua function, extra args).
    pub fn take_requests(&self) -> Vec<(String, String, Vec<DV>)> { std::mem::take(&mut self.ui.borrow_mut().responder_reqs) }

    /// Send an input event ("nav_up", "select", "back", "scroll_left", ...) to its subscribers.
    pub fn input(&self, event: &str) -> bool {
        let subs = self.ui.borrow().subscribers(event);
        if subs.is_empty() { return false; }
        for f in subs {
            let ev = self.host.lua().create_string(event).map(Value::String).unwrap_or(Value::Nil);
            call_global(&self.host, &f, vec![Value::Nil, ev, Value::Number(1.0)]);
        }
        true
    }

    pub fn render(&self, out: &mut Vec<sr_ui::UiQuad>, w: f32, h: f32) { self.ui.borrow_mut().render(out, w, h); }

    fn fire(&self, funcs: Vec<String>, h: u32, event: &str) {
        for f in funcs {
            let ev = self.host.lua().create_string(event).map(Value::String).unwrap_or(Value::Nil);
            call_global(&self.host, &f, vec![Value::Integer(h as i64), ev]);
        }
    }

    /// Game side of a data item (sr2_local_player_status, ...): store + "update" to subscribers when it changed.
    pub fn set_item(&self, name: &str, values: Vec<DV>) {
        let (h, changed, subs) = {
            let mut u = self.ui.borrow_mut();
            let i = match u.items.iter().position(|d| d.group.is_none() && d.name.eq_ignore_ascii_case(name)) {
                Some(i) => i,
                None => { u.items.push(DataItem { name: name.to_string(), group: None, values: Vec::new(), alive: true }); u.items.len() - 1 }
            };
            let changed = u.items[i].values != values;
            u.items[i].values = values;
            (i as u32 + 1, changed, u.item_subscribers(name, "update", false))
        };
        if changed { self.fire(subs, h, "update"); }
    }

    /// Data group row insert (hud_messages, ...). Returns the row handle.
    pub fn group_insert(&self, group: &str, values: Vec<DV>) -> u32 {
        let (h, subs) = {
            let mut u = self.ui.borrow_mut();
            u.items.push(DataItem { name: String::new(), group: Some(group.to_string()), values, alive: true });
            (u.items.len() as u32, u.item_subscribers(group, "insert", true))
        };
        self.fire(subs, h, "insert");
        h
    }

    pub fn group_update(&self, h: u32, values: Vec<DV>) {
        let (g, subs) = {
            let mut u = self.ui.borrow_mut();
            let Some(d) = u.items.get_mut(h.wrapping_sub(1) as usize) else { return };
            d.values = values;
            let g = d.group.clone().unwrap_or_default();
            let s = u.item_subscribers(&g, "update", true);
            (g, s)
        };
        let _ = g;
        self.fire(subs, h, "update");
    }

    pub fn group_remove(&self, h: u32) {
        let subs = {
            let u = self.ui.borrow();
            let Some(d) = u.items.get(h.wrapping_sub(1) as usize) else { return };
            u.item_subscribers(d.group.as_deref().unwrap_or(""), "remove", true)
        };
        self.fire(subs, h, "remove");
        if let Some(d) = self.ui.borrow_mut().items.get_mut(h.wrapping_sub(1) as usize) { d.alive = false; }
    }
}

/// Call a global Lua function by name (logs errors). Returns false if it does not exist.
pub fn call_global(host: &sr_script::ScriptHost, name: &str, args: Vec<Value>) -> bool {
    let f = host.lua().globals().raw_get::<Value>(name);
    let Ok(Value::Function(f)) = f else { return false };
    if let Err(e) = f.call::<MultiValue>(MultiValue::from_iter(args)) { log::warn!("sr2ui59 lua {name}: {e}"); }
    true
}

fn load_doc(ui: &UiRc, host: &sr_script::ScriptHost, name: &str) -> u32 {
    let existing = ui.borrow().doc_find(name);
    if existing != 0 { return existing; }
    let Some(d) = ui.borrow().inst.read(&format!("{name}.vint_doc")) else { log::warn!("sr2ui59: no {name}.vint_doc"); return 0 };
    let Some(pd) = parse_doc(&d) else { log::warn!("sr2ui59: {name}.vint_doc did not parse"); return 0 };
    for (k, v) in &pd.meta { if k.eq_ignore_ascii_case("doc_dependency") { load_doc(ui, host, v); } }
    let Some(dh) = ui.borrow_mut().load_doc_objects(name) else { return 0 };
    for (_, lf) in pd.meta.iter().filter(|(k, _)| k.eq_ignore_ascii_case("lua_script_file")) {
        let src = ui.borrow().inst.read(lf).or_else(|| ui.borrow().inst.read(&format!("{lf}.lua"))); // play180: pause_menu.vint_doc names its script without .lua
        match src {
            Some(s) => { let s = compat_source(&sr_script::decode_source(&s)); if let Err(e) = host.load_source(lf, &s) { log::warn!("sr2ui59: {lf}: {e}"); } }
            None => log::warn!("sr2ui59: script {lf} missing"),
        }
    }
    call_global(host, &format!("{name}_init"), vec![]);
    dh
}

thread_local! {
    static FULL93: std::cell::Cell<Option<[f32; 6]>> = const { std::cell::Cell::new(None) };
    /// hud93: test override of STILWATER_HUD93 (None = env).
    pub(crate) static HUD93_TEST: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}
/// hud93: full-screen background bitmaps (completion/failure brick wall, black fades, backdrops) cover the whole window at any
/// aspect. Default ON, STILWATER_HUD93=0 = old (drawn inside the centred 16:9 frame, game visible in the side bars).
pub(crate) fn hud93_on() -> bool {
    if let Some(v) = HUD93_TEST.with(|c| c.get()) { return v; }
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_HUD93").map_or(true, |v| v.trim() != "0"))
}
thread_local! { static FULL88: std::cell::Cell<Option<[f32; 8]>> = const { std::cell::Cell::new(None) }; }
/// hud88: full-screen HUD effects (low-health vignette, fine-aim vignette doc, sniper surround) cover the whole window at any
/// size/aspect. Default ON, STILWATER_HUD88=0 = old (stopped at the 16:9 safe rect).
pub(crate) fn hud88_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_HUD88").map_or(true, |v| v.trim() != "0"))
}

/// hud88: height of the 16:9 HUD frame inside a w x h window (engine-drawn text sizes: was raw h -> too big on 4:3).
pub(crate) fn ui_h88(w: f32, h: f32) -> f32 { if hud88_on() { h.min(w * 9.0 / 16.0) } else { h } }
/// hud88: (left x, width) of the 16:9 HUD frame inside a w x h window (old = whole width).
pub(crate) fn ui_x88(w: f32, h: f32) -> (f32, f32) { if hud88_on() { let fw = w.min(h * 16.0 / 9.0); ((w - fw) * 0.5, fw) } else { (0.0, w) } }

/// coord77: STILWATER_HUDCLIP77=0 = old (HUD docs not clipped to the 1280x720 safe rect).
pub(crate) fn hudclip77_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_HUDCLIP77").map_or(true, |v| v.trim() != "0"))
}
