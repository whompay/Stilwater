// SPDX-License-Identifier: Apache-2.0
// sr2tbl41: new file - Saints Row 2 PC data tables (`.xtbl` XML inside misc/patch vpp_pc) and
// an asset index (member name -> container) over every retail vpp_pc (+ nested str2_pc).
//! SR2 PC tables.
//!
//! - [`parse_xml`]: small dependency-free XML tree reader (elements + text; attributes are
//!   skipped, comments / `<?..?>` / `<!..>` ignored, CDATA kept as text). SR2 `.xtbl` files are
//!   `<root><Table><Record>..</Record>..</Table><TableTemplates>..<EntryCategories>..</root>`.
//! - [`Sr2Tables`]: finds an `.xtbl` by name in the install (patch overrides misc/common).
//! - [`Sr2AssetIndex`]: every member name of every vpp_pc and str2_pc, for fast file lookups.
//!
//! Never panics on bad data: malformed input returns `Err`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::bytes::{ParseError, Result};
use crate::sr2_vpp::{find_sr2_install, Sr2Vpp};

// ---------------------------------------------------------------------------------------------
// XML
// ---------------------------------------------------------------------------------------------

/// One XML element: name, its own (concatenated, entity-decoded) text and child elements.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct XElem {
    pub name: String,
    pub text: String,
    pub children: Vec<XElem>,
}

impl XElem {
    /// Trimmed own text.
    pub fn text(&self) -> &str {
        self.text.trim()
    }
    /// First child with this name (ASCII case-insensitive).
    pub fn child(&self, name: &str) -> Option<&XElem> {
        self.children.iter().find(|c| c.name.eq_ignore_ascii_case(name))
    }
    /// All children with this name.
    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a XElem> + 'a {
        self.children.iter().filter(move |c| c.name.eq_ignore_ascii_case(name))
    }
    /// Element at a `/`-separated path of child names (first match at each level).
    pub fn at(&self, path: &str) -> Option<&XElem> {
        let mut e = self;
        for p in path.split('/').filter(|p| !p.is_empty()) {
            e = e.child(p)?;
        }
        Some(e)
    }
    /// Trimmed text at a path ("" text counts as present).
    pub fn get(&self, path: &str) -> Option<&str> {
        self.at(path).map(|e| e.text())
    }
    /// Non-empty text at a path.
    pub fn str(&self, path: &str) -> Option<&str> {
        self.get(path).filter(|s| !s.is_empty())
    }
    pub fn f32(&self, path: &str) -> Option<f32> {
        self.str(path)?.parse().ok()
    }
    pub fn i32(&self, path: &str) -> Option<i32> {
        let s = self.str(path)?;
        s.parse().ok().or_else(|| s.parse::<f32>().ok().map(|f| f as i32))
    }
    /// "True"/"False" (also 1/0, yes/no).
    pub fn bool(&self, path: &str) -> Option<bool> {
        match self.str(path)?.to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Some(true),
            "false" | "0" | "no" => Some(false),
            _ => None,
        }
    }
    /// Depth-first walk over this element and all descendants.
    pub fn walk(&self, f: &mut dyn FnMut(&XElem, usize)) {
        fn go(e: &XElem, d: usize, f: &mut dyn FnMut(&XElem, usize)) {
            f(e, d);
            for c in &e.children {
                go(c, d + 1, f);
            }
        }
        go(self, 0, f);
    }
}

fn decode_entities(s: &str, out: &mut String) {
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(j) = rest.find(';').filter(|&j| j <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..j];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[j + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
}

fn bad(msg: String) -> ParseError {
    ParseError::Invalid(msg)
}

/// Parse an XML document; returns its root element.
pub fn parse_xml(bytes: &[u8]) -> Result<XElem> {
    let owned;
    // UTF-16LE (retail patch MultiTemp.xtbl): BOM FF FE or a NUL as 2nd byte.
    let utf16 = bytes.len() >= 2 && ((bytes[0] == 0xff && bytes[1] == 0xfe) || (bytes[1] == 0 && bytes[0] != 0));
    let s: &str = if utf16 {
        let u: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        owned = String::from_utf16_lossy(&u);
        &owned
    } else { match std::str::from_utf8(bytes) {
        Ok(s) => s,
        Err(_) => {
            // Latin-1 fallback (every byte is a char).
            owned = bytes.iter().map(|&b| b as char).collect::<String>();
            &owned
        }
    } };
    let s = s.trim_start_matches('\u{feff}');
    let mut stack: Vec<XElem> = vec![XElem { name: String::new(), ..Default::default() }];
    let mut pos = 0usize;
    while pos < s.len() {
        let rest = &s[pos..];
        let Some(lt) = rest.find('<') else {
            if let Some(top) = stack.last_mut() {
                decode_entities(rest, &mut top.text);
            }
            break;
        };
        if lt > 0 {
            if let Some(top) = stack.last_mut() {
                decode_entities(&rest[..lt], &mut top.text);
            }
        }
        let tag = &rest[lt..];
        let at = pos + lt;
        if tag.starts_with("<!--") {
            let end = tag.find("-->").ok_or_else(|| bad(format!("xml: unterminated comment at {at}")))?;
            pos = at + end + 3;
        } else if tag.starts_with("<![CDATA[") {
            let end = tag.find("]]>").ok_or_else(|| bad(format!("xml: unterminated CDATA at {at}")))?;
            if let Some(top) = stack.last_mut() {
                top.text.push_str(&tag[9..end]);
            }
            pos = at + end + 3;
        } else if tag.starts_with("<?") {
            let end = tag.find("?>").ok_or_else(|| bad(format!("xml: unterminated <? at {at}")))?;
            pos = at + end + 2;
        } else if tag.starts_with("<!") {
            let end = tag.find('>').ok_or_else(|| bad(format!("xml: unterminated <! at {at}")))?;
            pos = at + end + 1;
        } else if let Some(close) = tag.strip_prefix("</") {
            let end = close.find('>').ok_or_else(|| bad(format!("xml: unterminated close tag at {at}")))?;
            // Retail xbox360_text.xtbl has tag names with spaces ("<Xbox 360_Identifier>"):
            // the open tag keeps the first token, so compare that.
            let name = close[..end].trim().split_whitespace().next().unwrap_or("");
            if stack.len() < 2 {
                return Err(bad(format!("xml: stray </{name}> at {at}")));
            }
            let e = stack.pop().unwrap();
            if !e.name.eq_ignore_ascii_case(name) {
                return Err(bad(format!("xml: </{name}> closes <{}> at {at}", e.name)));
            }
            stack.last_mut().unwrap().children.push(e);
            pos = at + 2 + end + 1;
        } else {
            // Open tag; honour quotes when looking for '>'.
            let b = tag.as_bytes();
            let mut i = 1;
            let mut q = 0u8;
            while i < b.len() {
                let c = b[i];
                if q != 0 {
                    if c == q {
                        q = 0;
                    }
                } else if c == b'"' || c == b'\'' {
                    q = c;
                } else if c == b'>' {
                    break;
                }
                i += 1;
            }
            if i >= b.len() {
                return Err(bad(format!("xml: unterminated tag at {at}")));
            }
            let inner = &tag[1..i];
            let self_close = inner.ends_with('/');
            let inner = inner.trim_end_matches('/');
            let name_end = inner.find(|c: char| c.is_whitespace()).unwrap_or(inner.len());
            let name = &inner[..name_end];
            if name.is_empty() {
                return Err(bad(format!("xml: empty tag name at {at}")));
            }
            let e = XElem { name: name.to_string(), ..Default::default() };
            if self_close {
                stack.last_mut().unwrap().children.push(e);
            } else {
                if stack.len() > 4096 {
                    return Err(bad("xml: nesting deeper than 4096".into()));
                }
                stack.push(e);
            }
            pos = at + i + 1;
        }
    }
    if stack.len() != 1 {
        return Err(bad(format!("xml: {} unclosed element(s), innermost <{}>", stack.len() - 1, stack.last().unwrap().name)));
    }
    let doc = stack.pop().unwrap();
    doc.children.into_iter().next().ok_or_else(|| bad("xml: no root element".into()))
}

/// A parsed `.xtbl`: the root plus the `<Table>` records.
#[derive(Debug, Clone)]
pub struct Xtbl {
    pub name: String,
    pub root: XElem,
}

impl Xtbl {
    pub fn parse(name: &str, bytes: &[u8]) -> Result<Xtbl> {
        let root = parse_xml(bytes).map_err(|e| bad(format!("{name}: {e}")))?;
        Ok(Xtbl { name: name.to_string(), root })
    }
    /// Records under `<Table>` (empty when the file has no `<Table>`).
    pub fn records(&self) -> &[XElem] {
        self.root.child("Table").map(|t| t.children.as_slice()).unwrap_or(&[])
    }
    /// Record whose `<Name>` matches (case-insensitive).
    pub fn get(&self, name: &str) -> Option<&XElem> {
        self.records().iter().find(|r| r.get("Name").is_some_and(|n| n.eq_ignore_ascii_case(name)))
    }
}

// ---------------------------------------------------------------------------------------------
// Install access
// ---------------------------------------------------------------------------------------------

/// The vpp_pc archives of the SR2 install, opened once (index only).
pub struct Sr2Install {
    pub dir: PathBuf,
    pub vpps: Vec<Sr2Vpp>,
}

impl Sr2Install {
    pub fn open(dir: impl AsRef<Path>) -> Result<Sr2Install> {
        let dir = dir.as_ref().to_path_buf();
        let rd = std::fs::read_dir(&dir).map_err(|e| bad(format!("{}: {e}", dir.display())))?;
        let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("vpp_pc"))).collect();
        paths.sort();
        let vpps = paths.iter().filter_map(|p| Sr2Vpp::open(p).ok()).collect();
        Ok(Sr2Install { dir, vpps })
    }
    pub fn find_default() -> Option<Sr2Install> {
        Sr2Install::open(find_sr2_install()?).ok()
    }
    fn vpp_name(v: &Sr2Vpp) -> String {
        v.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
    }
    /// Bytes of a top-level member. patch*.vpp_pc wins over every other archive.
    pub fn read(&self, member: &str) -> Option<Vec<u8>> {
        let order = |v: &Sr2Vpp| if Self::vpp_name(v).to_ascii_lowercase().starts_with("patch") { 0 } else { 1 };
        let mut hits: Vec<&Sr2Vpp> = self.vpps.iter().filter(|v| v.find(member).is_some()).collect();
        hits.sort_by_key(|v| order(v));
        let v = hits.first()?;
        v.read(v.find(member)?).ok()
    }
    /// A parsed `.xtbl` by table name (`"vehicles"` or `"vehicles.xtbl"`).
    pub fn xtbl(&self, name: &str) -> Result<Xtbl> {
        let file = if name.to_ascii_lowercase().ends_with(".xtbl") { name.to_string() } else { format!("{name}.xtbl") };
        let bytes = self.read(&file).ok_or_else(|| bad(format!("{file}: not in any vpp_pc")))?;
        Xtbl::parse(&file, &bytes)
    }
}

// ---------------------------------------------------------------------------------------------
// Asset index
// ---------------------------------------------------------------------------------------------

/// Where one member lives: `container` is the vpp_pc file name; `inner` is the str2_pc member
/// of that vpp_pc when the file sits inside a str2_pc.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetRef {
    pub name: String,
    pub container: String,
    pub inner: Option<String>,
    pub size: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Sr2AssetIndex {
    pub assets: Vec<AssetRef>,
    by_name: HashMap<String, Vec<usize>>,
}

impl Sr2AssetIndex {
    fn push(&mut self, a: AssetRef) {
        self.by_name.entry(a.name.to_ascii_lowercase()).or_default().push(self.assets.len());
        self.assets.push(a);
    }
    /// Every place a member name (`name.ext`, case-insensitive) is stored.
    pub fn find(&self, name: &str) -> impl Iterator<Item = &AssetRef> {
        self.by_name.get(&name.to_ascii_lowercase()).into_iter().flatten().map(move |&i| &self.assets[i])
    }
    pub fn len(&self) -> usize {
        self.assets.len()
    }
    pub fn is_empty(&self) -> bool {
        self.assets.is_empty()
    }
    /// Text form: one `name\tcontainer\tinner\tsize` line per asset (inner `-` when top-level).
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        for a in &self.assets {
            s.push_str(&format!("{}\t{}\t{}\t{}\n", a.name, a.container, a.inner.as_deref().unwrap_or("-"), a.size));
        }
        s
    }
    pub fn from_text(t: &str) -> Sr2AssetIndex {
        let mut ix = Sr2AssetIndex::default();
        for l in t.lines() {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() != 4 {
                continue;
            }
            let inner = (f[2] != "-").then(|| f[2].to_string());
            ix.push(AssetRef { name: f[0].into(), container: f[1].into(), inner, size: f[3].parse().unwrap_or(0) });
        }
        ix
    }
    /// Index every member of every vpp_pc; with `nested`, also open every str2_pc member
    /// (reads those bytes - slow, do it once and keep [`Sr2AssetIndex::to_text`]).
    /// Returns the index and the str2_pc members that did not parse.
    pub fn build(inst: &Sr2Install, nested: bool) -> (Sr2AssetIndex, Vec<String>) {
        let mut ix = Sr2AssetIndex::default();
        let mut fails = Vec::new();
        for v in &inst.vpps {
            let vn = Sr2Install::vpp_name(v);
            for e in &v.entries {
                ix.push(AssetRef { name: e.name.clone(), container: vn.clone(), inner: None, size: e.size });
                if nested && e.extension().eq_ignore_ascii_case("str2_pc") {
                    match v.read(e).and_then(|b| Sr2Vpp::parse(&b)) {
                        Ok(s) => {
                            for m in &s.entries {
                                ix.push(AssetRef { name: m.name.clone(), container: vn.clone(), inner: Some(e.name.clone()), size: m.size });
                            }
                        }
                        Err(err) => fails.push(format!("{vn}/{}: {err}", e.name)),
                    }
                }
            }
        }
        (ix, fails)
    }
}

// ---------------------------------------------------------------------------------------------
// Typed views: vehicles, spawn groups / categories, characters (sr2tbl41)
// ---------------------------------------------------------------------------------------------
//
// Chain (VERIFIED from retail text, s41):
//   spawn_info_categories.xtbl <Category> (Default Spawn, Downtown, Barrio, ...) lists
//     <Groups><Group><Name>,<DayChance>,<NightChance>,<DayCap>,<NightCap> + <CarDay>/<PedDay>..
//   spawn_info_groups.xtbl <Group> lists <Characters><Character>preset</> and
//     <Vehicles><Vehicle><Name>car</><Chance>?</></>, <Spline_Type> (All Roads/Surface Roads/
//     Highway Only/Boat/...), <GeneralFlags><Flag>vehicle_only|unique..</>
//   vehicles.xtbl = 130 names; each has <name>_veh.xtbl (Group, Display_Name, Maximum_Speed,
//     Engine/Torque, Axles, ParkingSpawn, Useable_by_AI_LIFE ..); <Group> names a
//     vehicle_groups.xtbl <Vehicle_Group> (Mass, engine RPMs, axles springs, steering ..).
//     Model files: <name>.car_pc + .g_car_pc + .cvtf (meshes.vpp_pc), .peg_pc (pegs.vpp_pc),
//     .g_peg_pc (textures.vpp_pc).
//   preset <p>_pre.xtbl <Preset><Character>c</> ; c_cha.xtbl <Character><Model><Filename>
//     c.cmeshx</> (runtime c.cmesh_pc + c.g_cmesh_pc in meshes.vpp_pc), Rig SR2_Main_Rig.rigx,
//     Morph c.morphx (c.morph_pc), Anim_Set, Height; c.xtbl <Mesh><Variants><Variant> = Weight,
//     Gender, Race, Variant_IDs/Vid_group (VID_list per body part), Materials, Personas.
// GUESSED: a <Vehicle> without <Chance> has weight 1.0; vehicle _veh fields override the
// vehicle_group defaults; ambient weight = group chance spread evenly over its entries.

/// One axle (fields present in the `_veh` file override the group's).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sr2Axle {
    pub name: String,
    pub steers: Option<bool>,
    pub handbrake: Option<bool>,
    pub engine_torque: Option<f32>,
    pub friction: Option<f32>,
    pub max_friction: Option<f32>,
    pub braking_torque: Option<f32>,
    pub spring_length: Option<f32>,
    pub spring_strength: Option<f32>,
    pub damp_comp: Option<f32>,
    pub damp_exp: Option<f32>,
}

impl Sr2Axle {
    fn from(e: &XElem) -> Sr2Axle {
        Sr2Axle {
            name: e.get("Name").unwrap_or("").to_string(),
            steers: e.bool("Wheel_Does_Steer"),
            handbrake: e.bool("Wheel_Does_Handbrake"),
            engine_torque: e.f32("Wheel_Engine_Torque"),
            friction: e.f32("Wheel_Friction"),
            max_friction: e.f32("Wheel_Max_Friction"),
            braking_torque: e.f32("Wheel_Braking_Torque"),
            spring_length: e.f32("Wheel_Spring_Length"),
            spring_strength: e.f32("Wheel_Spring_Strength"),
            damp_comp: e.f32("Wheel_Damp_Comp"),
            damp_exp: e.f32("Wheel_Damp_Exp"),
        }
    }
    fn or(&self, g: &Sr2Axle) -> Sr2Axle {
        Sr2Axle {
            name: if self.name.is_empty() || self.name == "Axle" { g.name.clone() } else { self.name.clone() },
            steers: self.steers.or(g.steers),
            handbrake: self.handbrake.or(g.handbrake),
            engine_torque: self.engine_torque.or(g.engine_torque),
            friction: self.friction.or(g.friction),
            max_friction: self.max_friction.or(g.max_friction),
            braking_torque: self.braking_torque.or(g.braking_torque),
            spring_length: self.spring_length.or(g.spring_length),
            spring_strength: self.spring_strength.or(g.spring_strength),
            damp_comp: self.damp_comp.or(g.damp_comp),
            damp_exp: self.damp_exp.or(g.damp_exp),
        }
    }
}

/// Handling numbers, merged vehicle-over-group. `None` = in neither table.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sr2Handling {
    pub mass: Option<f32>,
    pub max_speed: Option<f32>,
    pub max_speed_nitrous: Option<f32>,
    pub torque: Option<f32>,
    pub min_rpm: Option<f32>,
    pub opt_rpm: Option<f32>,
    pub max_rpm: Option<f32>,
    pub max_steering_angle: Option<f32>,
    pub max_speed_steering: Option<f32>,
    pub center_of_mass_y: Option<f32>,
    pub viscosity_friction: Option<f32>,
    pub yaw_torque_factor: Option<f32>,
    pub roll_torque_factor: Option<f32>,
    pub pitch_torque_factor: Option<f32>,
    pub extra_gravity: Option<f32>,
    pub ai_max_braking_decel: Option<f32>,
    pub ai_max_radial_accel: Option<f32>,
    pub max_hitpoints: Option<f32>,
    pub diff_gear_ratio: Option<f32>,
    pub gear_ratios: Vec<f32>,
    pub axles: Vec<Sr2Axle>,
}

impl Sr2Handling {
    fn from(e: &XElem) -> Sr2Handling {
        Sr2Handling {
            mass: e.f32("Mass"),
            max_speed: e.f32("Maximum_Speed"),
            max_speed_nitrous: e.f32("Maximum_Speed_With_Nitrous"),
            torque: e.f32("Engine/Torque"),
            min_rpm: e.f32("Engine/Min_RPM"),
            opt_rpm: e.f32("Engine/Opt_RPM"),
            max_rpm: e.f32("Engine/Max_RPM"),
            max_steering_angle: e.f32("Steering/Max_Steering_Angle"),
            max_speed_steering: e.f32("Steering/Max_Speed_Steering"),
            center_of_mass_y: e.f32("Center_Of_Mass_Y_Offset"),
            viscosity_friction: e.f32("Viscosity_Friction"),
            yaw_torque_factor: e.f32("Yaw_Torque_Factor"),
            roll_torque_factor: e.f32("Roll_Torque_Factor"),
            pitch_torque_factor: e.f32("Pitch_Torque_Factor"),
            extra_gravity: e.f32("Aerodynamics/Extra_Gravity"),
            ai_max_braking_decel: e.f32("AI_Max_Braking_Decel"),
            ai_max_radial_accel: e.f32("AI_Max_Radial_Accel"),
            max_hitpoints: e.f32("Max_Hitpoints"),
            diff_gear_ratio: e.f32("Transmission/Diff_Gear_Ratio"),
            gear_ratios: e.at("Transmission/Gear_Ratios").map(|g| g.children.iter().filter_map(|c| c.text().parse().ok()).collect()).unwrap_or_default(),
            axles: e.at("Axles").map(|a| a.children_named("Axle").map(Sr2Axle::from).collect()).unwrap_or_default(),
        }
    }
    /// `self` (vehicle) over `g` (group).
    fn or(&self, g: &Sr2Handling) -> Sr2Handling {
        let n = self.axles.len().max(g.axles.len());
        let axles = (0..n)
            .map(|i| match (self.axles.get(i), g.axles.get(i)) {
                (Some(a), Some(b)) => a.or(b),
                (Some(a), None) => a.clone(),
                (None, Some(b)) => b.clone(),
                (None, None) => Sr2Axle::default(),
            })
            .collect();
        Sr2Handling {
            mass: self.mass.or(g.mass),
            max_speed: self.max_speed.or(g.max_speed),
            max_speed_nitrous: self.max_speed_nitrous.or(g.max_speed_nitrous),
            torque: self.torque.or(g.torque),
            min_rpm: self.min_rpm.or(g.min_rpm),
            opt_rpm: self.opt_rpm.or(g.opt_rpm),
            max_rpm: self.max_rpm.or(g.max_rpm),
            max_steering_angle: self.max_steering_angle.or(g.max_steering_angle),
            max_speed_steering: self.max_speed_steering.or(g.max_speed_steering),
            center_of_mass_y: self.center_of_mass_y.or(g.center_of_mass_y),
            viscosity_friction: self.viscosity_friction.or(g.viscosity_friction),
            yaw_torque_factor: self.yaw_torque_factor.or(g.yaw_torque_factor),
            roll_torque_factor: self.roll_torque_factor.or(g.roll_torque_factor),
            pitch_torque_factor: self.pitch_torque_factor.or(g.pitch_torque_factor),
            extra_gravity: self.extra_gravity.or(g.extra_gravity),
            ai_max_braking_decel: self.ai_max_braking_decel.or(g.ai_max_braking_decel),
            ai_max_radial_accel: self.ai_max_radial_accel.or(g.ai_max_radial_accel),
            max_hitpoints: self.max_hitpoints.or(g.max_hitpoints),
            diff_gear_ratio: self.diff_gear_ratio.or(g.diff_gear_ratio),
            gear_ratios: if self.gear_ratios.is_empty() { g.gear_ratios.clone() } else { self.gear_ratios.clone() },
            axles,
        }
    }
}

/// One SR2 vehicle (`vehicles.xtbl` name + `<name>_veh.xtbl` + its vehicle_group).
#[derive(Debug, Clone)]
pub struct Sr2Vehicle {
    pub name: String,
    pub display_name: String,
    /// vehicle_groups.xtbl group ("Car - compact", "SUV", "Motorcycle", "Boat", ...).
    pub group: String,
    pub vehicle_class: String,
    pub value: Option<i32>,
    pub parking_spawn: bool,
    pub ai_usable: bool,
    pub handling: Sr2Handling,
    /// Raw `<Vehicle>` record of `_veh.xtbl` (None if the file is missing).
    pub raw: Option<XElem>,
}

impl Sr2Vehicle {
    /// Road vehicle (not boat/heli/plane/train/trailer) - GUESSED from group names.
    pub fn is_road(&self) -> bool {
        !matches!(self.group.as_str(), "Boat" | "Jetski" | "Helicopter" | "Airplane" | "El Train" | "Trailers" | "Truck - trailer")
    }
    pub fn is_bike(&self) -> bool {
        self.group == "Motorcycle"
    }
    /// Member names of the model files (exist in meshes/pegs/textures vpp_pc for all 130).
    pub fn model_files(&self) -> [String; 5] {
        let n = &self.name;
        [format!("{n}.car_pc"), format!("{n}.g_car_pc"), format!("{n}.cvtf"), format!("{n}.peg_pc"), format!("{n}.g_peg_pc")]
    }
}

/// Entry of a spawn group's vehicle list.
#[derive(Debug, Clone, PartialEq)]
pub struct Sr2GroupVehicle {
    pub name: String,
    /// `<Chance>` as written (None when absent; see [`Sr2GroupVehicle::weight`]).
    pub chance: Option<f32>,
}

impl Sr2GroupVehicle {
    /// GUESSED: absent Chance = 1.0.
    pub fn weight(&self) -> f32 {
        self.chance.unwrap_or(1.0).max(0.0)
    }
}

/// `spawn_info_groups.xtbl` `<Group>`.
#[derive(Debug, Clone)]
pub struct Sr2SpawnGroup {
    pub name: String,
    pub team: String,
    /// Character preset names (npc_young_male_generic, npc_rich_male_car, ...).
    pub characters: Vec<String>,
    pub vehicles: Vec<Sr2GroupVehicle>,
    pub spline_type: String,
    pub flags: Vec<String>,
    pub drunk_pct_day: Option<f32>,
    pub drunk_pct_night: Option<f32>,
}

impl Sr2SpawnGroup {
    pub fn has_flag(&self, f: &str) -> bool {
        self.flags.iter().any(|x| x.eq_ignore_ascii_case(f))
    }
    /// Drives on roads (All Roads / Surface Roads / Highway Only / Taxi).
    pub fn road_traffic(&self) -> bool {
        matches!(self.spline_type.as_str(), "All Roads" | "Surface Roads" | "Highway Only" | "Taxi")
    }
}

/// A group reference inside a category.
#[derive(Debug, Clone, PartialEq)]
pub struct Sr2CategoryGroup {
    pub name: String,
    pub day_chance: f32,
    pub night_chance: f32,
    pub day_cap: i32,
    pub night_cap: i32,
    pub item_carried: String,
    pub carry_percent: f32,
}

/// `spawn_info_categories.xtbl` `<Category>` (an area's spawn mix).
#[derive(Debug, Clone)]
pub struct Sr2SpawnCategory {
    pub name: String,
    pub groups: Vec<Sr2CategoryGroup>,
    pub car_day: f32,
    pub car_night: f32,
    pub ped_day: f32,
    pub ped_night: f32,
    pub law_cap: Option<i32>,
    pub law_spawn_group: String,
}

/// A character (`<c>_cha.xtbl`) with its runtime files.
#[derive(Debug, Clone, Default)]
pub struct Sr2Character {
    pub name: String,
    /// `<Model><Filename>` as written (e.g. `npc_young_male_generic.cmeshx`).
    pub model: String,
    pub rig: String,
    pub morph: String,
    pub anim_set: String,
    pub height: Option<f32>,
    pub height_class: String,
}

impl Sr2Character {
    fn stem(f: &str) -> &str {
        f.rsplit_once('.').map(|(s, _)| s).unwrap_or(f)
    }
    /// Runtime mesh member: `<stem>.cmesh_pc` (+ `.g_cmesh_pc`) in meshes.vpp_pc.
    pub fn cmesh_pc(&self) -> String {
        format!("{}.cmesh_pc", Self::stem(&self.model))
    }
    pub fn g_cmesh_pc(&self) -> String {
        format!("{}.g_cmesh_pc", Self::stem(&self.model))
    }
    /// `sr2_main_rig.rig_pc` style member name.
    pub fn rig_pc(&self) -> String {
        format!("{}.rig_pc", Self::stem(&self.rig))
    }
    pub fn morph_pc(&self) -> String {
        format!("{}.morph_pc", Self::stem(&self.morph))
    }
    /// Texture pack members `<stem>.peg_pc` / `.g_peg_pc` (pegs/textures vpp_pc).
    pub fn peg_pc(&self) -> String {
        format!("{}.peg_pc", Self::stem(&self.model))
    }
}

/// One body-part slot choice of a variant: pick one entry by `chance` (percent).
#[derive(Debug, Clone, PartialEq)]
pub struct Sr2VidChance {
    pub description: String,
    pub vids: Vec<u32>,
    pub obscured: Vec<u32>,
    pub chance: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sr2VidGroup {
    pub name: String,
    pub chances: Vec<Sr2VidChance>,
}

/// `<c>.xtbl` `<Mesh><Variants><Variant>`.
#[derive(Debug, Clone)]
pub struct Sr2Variant {
    pub name: String,
    pub weight: f32,
    pub gender: String,
    pub race: String,
    pub character_type: String,
    pub vid_groups: Vec<Sr2VidGroup>,
    pub personas: Vec<String>,
    /// Raw record (materials, colour schemes, morph sets).
    pub raw: XElem,
}

fn nums(s: Option<&str>) -> Vec<u32> {
    s.unwrap_or("").split_whitespace().filter_map(|t| t.parse().ok()).collect()
}

impl Sr2Variant {
    fn from(v: &XElem) -> Sr2Variant {
        let vid_groups = v
            .at("Variant_IDs")
            .map(|g| {
                g.children_named("Vid_group")
                    .map(|vg| Sr2VidGroup {
                        name: vg.get("Name").unwrap_or("").to_string(),
                        chances: vg
                            .at("Vid_chances")
                            .map(|c| {
                                c.children_named("Vid_chance")
                                    .map(|vc| Sr2VidChance {
                                        description: vc.get("Description").unwrap_or("").to_string(),
                                        vids: nums(vc.get("VID_list")),
                                        obscured: nums(vc.get("Obscured_VID_List")),
                                        chance: vc.f32("Chance").unwrap_or(0.0),
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Sr2Variant {
            name: v.get("Name").unwrap_or("").to_string(),
            weight: v.f32("Weight").unwrap_or(0.0),
            gender: v.get("Gender").unwrap_or("").to_string(),
            race: v.get("Race").unwrap_or("").to_string(),
            character_type: v.get("Character_Type").unwrap_or("").to_string(),
            vid_groups,
            personas: v.at("Personas").map(|p| p.children_named("Persona").filter_map(|x| x.str("Name").map(String::from)).collect()).unwrap_or_default(),
            raw: v.clone(),
        }
    }
    /// Deterministic pick of one VID set: for each group, the entry where `roll(group_index)`
    /// in 0..100 falls (groups whose chances sum < 100 can pick nothing). Obscured VIDs removed.
    pub fn pick_vids(&self, mut roll: impl FnMut(usize) -> f32) -> Vec<u32> {
        let mut out = Vec::new();
        let mut hide = Vec::new();
        for (i, g) in self.vid_groups.iter().enumerate() {
            let r = roll(i);
            let mut acc = 0.0;
            for c in &g.chances {
                acc += c.chance;
                if r < acc {
                    out.extend_from_slice(&c.vids);
                    hide.extend_from_slice(&c.obscured);
                    break;
                }
            }
        }
        out.retain(|v| !hide.contains(v));
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// An ambient traffic car with its normalised weight in a category.
#[derive(Debug, Clone)]
pub struct AmbientCar {
    pub name: String,
    /// Normalised share: sum over its groups of chance * cap / group size (GUESSED rule).
    pub weight: f32,
    /// Sum of its groups' day/night caps (max alive at once; retail semantics GUESSED).
    pub cap: i32,
    /// Groups it came from (for drivers: their `characters`).
    pub groups: Vec<String>,
}

/// An ambient ped preset with its normalised weight in a category.
#[derive(Debug, Clone)]
pub struct AmbientPed {
    pub preset: String,
    pub character: String,
    /// Normalised share: sum over its groups of chance * cap / group size (GUESSED rule).
    pub weight: f32,
    /// Sum of its groups' caps.
    pub cap: i32,
    pub groups: Vec<String>,
}

/// All SR2 spawn/vehicle/character tables, parsed once.
#[derive(Debug, Clone, Default)]
pub struct Sr2Tables {
    pub vehicles: Vec<Sr2Vehicle>,
    pub groups: Vec<Sr2SpawnGroup>,
    pub categories: Vec<Sr2SpawnCategory>,
    /// preset name (lowercase) -> character name.
    pub presets: HashMap<String, String>,
    /// character name (lowercase) -> character.
    pub characters: HashMap<String, Sr2Character>,
    /// Asset index (every member of every vpp_pc).
    pub index: Sr2AssetIndex,
    /// Problems met while loading (missing files, parse errors) - load never fails for these.
    pub warnings: Vec<String>,
}

/// Category to use on the SR1 map until areas are mapped (GUESSED: broadest civilian mix).
pub const SR2_DEFAULT_CATEGORY: &str = "Default Spawn";

impl Sr2Tables {
    /// Parse everything from the install (a few hundred small xtbl reads; call once at startup
    /// or on first use, never per frame). Errors only when the core tables are missing.
    pub fn load(inst: &Sr2Install) -> Result<Sr2Tables> {
        let mut t = Sr2Tables { index: Sr2AssetIndex::build(inst, false).0, ..Default::default() };
        // vehicle groups
        let mut vgroups: HashMap<String, Sr2Handling> = HashMap::new();
        let mut vclass: HashMap<String, String> = HashMap::new();
        let vg = inst.xtbl("vehicle_groups")?;
        for g in vg.records() {
            let n = g.get("Name").unwrap_or("").to_string();
            vclass.insert(n.to_ascii_lowercase(), g.get("VehicleClass").unwrap_or("").to_string());
            vgroups.insert(n.to_ascii_lowercase(), Sr2Handling::from(g));
        }
        // vehicles
        let list = inst.xtbl("vehicles")?;
        for r in list.records() {
            let Some(name) = r.str("Name") else { continue };
            let veh = inst.xtbl(&format!("{name}_veh")).ok();
            let rec = veh.as_ref().and_then(|x| x.records().first().cloned());
            if rec.is_none() {
                t.warnings.push(format!("{name}_veh.xtbl missing or empty"));
            }
            let e = rec.clone().unwrap_or_default();
            let group = e.get("Group").unwrap_or("").to_string();
            let gk = group.to_ascii_lowercase();
            let own = Sr2Handling::from(&e);
            let handling = match vgroups.get(&gk) {
                Some(g) => own.or(g),
                None => {
                    if !group.is_empty() {
                        t.warnings.push(format!("{name}: vehicle group '{group}' not in vehicle_groups"));
                    }
                    own
                }
            };
            t.vehicles.push(Sr2Vehicle {
                name: name.to_string(),
                display_name: e.get("Display_Name").unwrap_or("").to_string(),
                vehicle_class: vclass.get(&gk).cloned().unwrap_or_default(),
                group,
                value: e.i32("Value"),
                parking_spawn: e.i32("ParkingSpawn").is_some_and(|v| v != 0),
                ai_usable: e.bool("Useable_by_AI_LIFE").unwrap_or(true),
                handling,
                raw: rec,
            });
        }
        // spawn groups
        let sg = inst.xtbl("spawn_info_groups")?;
        for g in sg.records() {
            let list = |path: &str, item: &str| -> Vec<String> { g.at(path).map(|c| c.children_named(item).map(|x| x.text().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default() };
            t.groups.push(Sr2SpawnGroup {
                name: g.get("Name").unwrap_or("").to_string(),
                team: g.get("Team").unwrap_or("").to_string(),
                characters: list("Characters", "Character"),
                vehicles: g
                    .at("Vehicles")
                    .map(|v| v.children_named("Vehicle").filter_map(|x| Some(Sr2GroupVehicle { name: x.str("Name")?.to_string(), chance: x.f32("Chance") })).collect())
                    .unwrap_or_default(),
                spline_type: g.get("Spline_Type").unwrap_or("").to_string(),
                flags: list("GeneralFlags", "Flag"),
                drunk_pct_day: g.f32("spawn_drunk_pct_day"),
                drunk_pct_night: g.f32("spawn_drunk_pct_night"),
            });
        }
        // categories
        let sc = inst.xtbl("spawn_info_categories")?;
        for c in sc.records() {
            t.categories.push(Sr2SpawnCategory {
                name: c.get("Name").unwrap_or("").to_string(),
                groups: c
                    .at("Groups")
                    .map(|g| {
                        g.children_named("Group")
                            .map(|x| Sr2CategoryGroup {
                                name: x.get("Name").unwrap_or("").to_string(),
                                day_chance: x.f32("DayChance").unwrap_or(0.0),
                                night_chance: x.f32("NightChance").unwrap_or(0.0),
                                day_cap: x.i32("DayCap").unwrap_or(0),
                                night_cap: x.i32("NightCap").unwrap_or(0),
                                item_carried: x.get("Item_Carried").unwrap_or("").to_string(),
                                carry_percent: x.f32("Carry_Percent").unwrap_or(0.0),
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
                car_day: c.f32("CarDay").unwrap_or(1.0),
                car_night: c.f32("CarNight").unwrap_or(1.0),
                ped_day: c.f32("PedDay").unwrap_or(1.0),
                ped_night: c.f32("PedNight").unwrap_or(1.0),
                law_cap: c.i32("LawCap"),
                law_spawn_group: c.get("Law_Spawn_Group").unwrap_or("").to_string(),
            });
        }
        // presets + characters named by any group
        let mut want: Vec<String> = t.groups.iter().flat_map(|g| g.characters.iter().cloned()).collect();
        want.sort_by_key(|s| s.to_ascii_lowercase());
        want.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        for p in want {
            let ch = match inst.xtbl(&format!("{p}_pre")) {
                Ok(x) => x.records().first().and_then(|r| r.str("Character").map(String::from)).unwrap_or_else(|| p.clone()),
                Err(_) => p.clone(),
            };
            t.presets.insert(p.to_ascii_lowercase(), ch.clone());
            let key = ch.to_ascii_lowercase();
            if t.characters.contains_key(&key) {
                continue;
            }
            match inst.xtbl(&format!("{ch}_cha")) {
                Ok(x) => {
                    if let Some(r) = x.records().first() {
                        t.characters.insert(
                            key,
                            Sr2Character {
                                name: r.get("Name").unwrap_or(&ch).to_string(),
                                model: r.get("Model/Filename").unwrap_or("").to_string(),
                                rig: r.get("Rig/Filename").unwrap_or("").to_string(),
                                morph: r.get("Morph/Filename").unwrap_or("").to_string(),
                                anim_set: r.get("Anim_Set").unwrap_or("").to_string(),
                                height: r.f32("Height"),
                                height_class: r.get("Height_Class").unwrap_or("").to_string(),
                            },
                        );
                    }
                }
                Err(e) => t.warnings.push(format!("preset {p} -> character {ch}: {e}")),
            }
        }
        Ok(t)
    }

    /// Install found via [`find_sr2_install`]; None when SR2 is not installed or tables fail.
    pub fn load_default() -> Option<Sr2Tables> {
        Sr2Tables::load(&Sr2Install::find_default()?).ok()
    }

    pub fn vehicle(&self, name: &str) -> Option<&Sr2Vehicle> {
        self.vehicles.iter().find(|v| v.name.eq_ignore_ascii_case(name))
    }
    pub fn group(&self, name: &str) -> Option<&Sr2SpawnGroup> {
        self.groups.iter().find(|g| g.name.eq_ignore_ascii_case(name))
    }
    pub fn category(&self, name: &str) -> Option<&Sr2SpawnCategory> {
        self.categories.iter().find(|c| c.name.eq_ignore_ascii_case(name))
    }
    /// SR2 category for an SR1 spawn category name (the engine resolves SR1 categories per
    /// chunk in peds.rs resolve_category). Same name in SR2 (Barrio, Chinatown, Downtown,
    /// Docks, Saints Row, Airport, Apartments, Projects, Red Light, Truck Yard, Factory,
    /// High End Retail, Museum, WR Suburb ...: VERIFIED present in both) -> that one;
    /// "VK Suburb" -> "Suburbs Expansion" (GUESSED); anything else -> SR2_DEFAULT_CATEGORY.
    pub fn category_for_sr1(&self, sr1: &str) -> &str {
        let live = |c: &&Sr2SpawnCategory| c.groups.iter().any(|g| g.day_chance > 0.0 || g.night_chance > 0.0);
        let alias = match sr1.trim().to_ascii_lowercase().as_str() {
            "vk suburb" => "Suburbs Expansion",
            "train yard" => "Truck Yard",
            _ => sr1.trim(),
        };
        self.categories.iter().filter(live).find(|c| c.name.eq_ignore_ascii_case(alias)).map(|c| c.name.as_str()).unwrap_or(SR2_DEFAULT_CATEGORY)
    }

    /// Character for a preset (or a character name).
    pub fn character(&self, preset_or_char: &str) -> Option<&Sr2Character> {
        let k = preset_or_char.to_ascii_lowercase();
        let ch = self.presets.get(&k).map(|c| c.to_ascii_lowercase()).unwrap_or(k);
        self.characters.get(&ch)
    }
    /// Where a member lives (first hit).
    pub fn locate(&self, member: &str) -> Option<&AssetRef> {
        self.index.find(member).next()
    }

    /// Road cars of a category, weights summing to 1: filler groups (see
    /// [`Sr2Tables::split_groups`]) and special groups mixed by [`SR2_SPECIAL_MAX_SHARE`]. Inside each
    /// part every road-traffic group gets its day or night chance x cap (GUESSED: expected share; plain chance gave 71% buses), spread over
    /// its vehicles by their chance; enforce `cap` per entry when spawning; road vehicles whose car_pc is in
    /// the install only.
    pub fn ambient_cars(&self, category: &str, night: bool) -> Vec<AmbientCar> {
        self.ambient_mix47(category, night, false)
    }

    /// bike47: like [`Self::ambient_cars`] but KEEPS motorbikes (group `Motorcycle`). Retail spawn
    /// groups list bikes as ordinary traffic vehicles (VERIFIED spawn_info_groups.xtbl: e.g.
    /// "City - Civilian - Generic Middle" has bike_rocket01/standard01/standard02, All Roads), but
    /// every bike_*_veh.xtbl says Useable_by_AI_LIFE False, which ambient_cars treats as "no AI".
    /// Here that flag is ignored for bikes only (GUESSED: it gates AI life behaviours, not traffic).
    pub fn ambient_vehicles47(&self, category: &str, night: bool) -> Vec<AmbientCar> {
        self.ambient_mix47(category, night, true)
    }

    fn ambient_mix47(&self, category: &str, night: bool, bikes: bool) -> Vec<AmbientCar> {
        let Some(c) = self.category(category) else { return Vec::new() };
        let (filler, special) = self.split_groups(c);
        let mut f = self.cars_from(&filler, night, bikes);
        let mut sp = self.cars_from(&special, night, bikes);
        mix(&mut f, &mut sp, |a| &mut a.weight);
        let mut out = f;
        for a in sp {
            match out.iter_mut().find(|b| b.name.eq_ignore_ascii_case(&a.name)) {
                Some(b) => {
                    b.weight += a.weight;
                    b.cap += a.cap;
                    b.groups.extend(a.groups);
                }
                None => out.push(a),
            }
        }
        out.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        out
    }

    /// Splits a category into its filler groups (cap >= 50: the general population, e.g.
    /// "City - Civilian - Generic Middle") and the special groups (bus, taxi, meter maid ..).
    /// Categories without a live filler (Saints Row, Barrio..) borrow the filler of
    /// [`SR2_DEFAULT_CATEGORY`]. GUESSED rule (retail picker not decoded yet).
    pub fn split_groups(&self, c: &Sr2SpawnCategory) -> (Vec<Sr2CategoryGroup>, Vec<Sr2CategoryGroup>) {
        let live = |g: &Sr2CategoryGroup| g.day_chance > 0.0 || g.night_chance > 0.0;
        let (mut filler, special): (Vec<_>, Vec<_>) = c.groups.iter().filter(|g| live(g)).cloned().partition(|g| g.day_cap.max(g.night_cap) >= 50);
        if filler.is_empty() {
            if let Some(d) = self.category(SR2_DEFAULT_CATEGORY) {
                filler = d.groups.iter().filter(|g| live(g) && g.day_cap.max(g.night_cap) >= 50).cloned().collect();
            }
        }
        (filler, special)
    }

    fn cars_from(&self, groups: &[Sr2CategoryGroup], night: bool, bikes: bool) -> Vec<AmbientCar> { // bike47: + bikes
        let mut out: Vec<AmbientCar> = Vec::new();
        for cg in groups {
            let gc = if night { cg.night_chance } else { cg.day_chance };
            let cap = if night { cg.night_cap } else { cg.day_cap };
            let Some(g) = self.group(&cg.name) else { continue };
            if gc <= 0.0 || cap <= 0 || !g.road_traffic() || g.team.eq_ignore_ascii_case("Police") {
                continue;
            }
            let ok: Vec<&Sr2GroupVehicle> = g.vehicles.iter().filter(|v| v.weight() > 0.0 && self.vehicle(&v.name).is_some_and(|x| x.is_road() && (x.ai_usable || (bikes && x.is_bike()))) && self.locate(&format!("{}.car_pc", v.name)).is_some()).collect();
            let sum: f32 = ok.iter().map(|v| v.weight()).sum();
            for v in ok {
                let w = gc * cap as f32 * v.weight() / sum;
                match out.iter_mut().find(|a| a.name.eq_ignore_ascii_case(&v.name)) {
                    Some(a) => {
                        a.weight += w;
                        a.cap += cap;
                        a.groups.push(g.name.clone());
                    }
                    None => out.push(AmbientCar { name: v.name.clone(), weight: w, cap, groups: vec![g.name.clone()] }),
                }
            }
        }
        out
    }

    /// Walking peds of a category, weights summing to 1 (groups flagged vehicle_only and
    /// non-civilian teams skipped; presets whose cmesh_pc is not in the install skipped).
    pub fn ambient_peds(&self, category: &str, night: bool) -> Vec<AmbientPed> {
        let Some(c) = self.category(category) else { return Vec::new() };
        let (filler, special) = self.split_groups(c);
        let mut f = self.peds_from(&filler, night);
        let mut sp = self.peds_from(&special, night);
        mix(&mut f, &mut sp, |a| &mut a.weight);
        let mut out = f;
        for a in sp {
            match out.iter_mut().find(|b| b.preset.eq_ignore_ascii_case(&a.preset)) {
                Some(b) => {
                    b.weight += a.weight;
                    b.cap += a.cap;
                    b.groups.extend(a.groups);
                }
                None => out.push(a),
            }
        }
        out.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        out
    }

    fn peds_from(&self, groups: &[Sr2CategoryGroup], night: bool) -> Vec<AmbientPed> {
        let mut out: Vec<AmbientPed> = Vec::new();
        for cg in groups {
            let gc = if night { cg.night_chance } else { cg.day_chance };
            let cap = if night { cg.night_cap } else { cg.day_cap };
            let Some(g) = self.group(&cg.name) else { continue };
            if gc <= 0.0 || cap <= 0 || g.has_flag("vehicle_only") || !g.team.eq_ignore_ascii_case("Civilian") {
                continue;
            }
            let ok: Vec<(&String, &Sr2Character)> = g.characters.iter().filter_map(|p| Some((p, self.character(p)?))).filter(|(_, ch)| self.locate(&ch.cmesh_pc()).is_some()).collect();
            let n = ok.len() as f32;
            for (p, ch) in ok {
                let w = gc * cap as f32 / n;
                match out.iter_mut().find(|a| a.preset.eq_ignore_ascii_case(p)) {
                    Some(a) => {
                        a.weight += w;
                        a.cap += cap;
                        a.groups.push(g.name.clone());
                    }
                    None => out.push(AmbientPed { preset: p.clone(), character: ch.name.clone(), weight: w, cap, groups: vec![g.name.clone()] }),
                }
            }
        }
        out
    }
}

/// Most a mix gives the special groups (buses, taxis, work vans ..): their share is
/// S/(S+F) of the raw chance*cap sums, capped here (GUESSED, tune by eye). Spawners must
/// also enforce each entry's `cap` (max alive at once).
pub const SR2_SPECIAL_MAX_SHARE: f32 = 0.25;

/// Scales filler `f` and special `sp` (raw chance*cap weights) to sum to 1 together.
fn mix<T>(f: &mut [T], sp: &mut [T], mut w: impl FnMut(&mut T) -> &mut f32) {
    let fs: f32 = f.iter_mut().map(|x| *w(x)).sum();
    let ss: f32 = sp.iter_mut().map(|x| *w(x)).sum();
    let share = if fs <= 0.0 { 1.0 } else if ss <= 0.0 { 0.0 } else { (ss / (ss + fs)).min(SR2_SPECIAL_MAX_SHARE) };
    normalise(f, &mut w);
    normalise(sp, &mut w);
    for x in f.iter_mut() {
        *w(x) *= 1.0 - share;
    }
    for x in sp.iter_mut() {
        *w(x) *= share;
    }
}

fn normalise<T>(v: &mut [T], mut w: impl FnMut(&mut T) -> &mut f32) {
    let s: f32 = v.iter_mut().map(|x| *w(x)).sum();
    if s > 0.0 {
        for x in v.iter_mut() {
            *w(x) /= s;
        }
    }
}

/// Variants of a character from `<c>.xtbl` (large: 100-800 KB of XML; load on demand + cache).
pub fn load_variants(inst: &Sr2Install, character: &str) -> Result<Vec<Sr2Variant>> {
    let x = inst.xtbl(character)?;
    let mesh = x.records().first().ok_or_else(|| bad(format!("{character}.xtbl: no <Mesh>")))?;
    Ok(mesh.at("Variants").map(|v| v.children_named("Variant").map(Sr2Variant::from).collect()).unwrap_or_default())
}

// bike42: retail SR2 motorcycle block of <name>_veh.xtbl (<Vehicle_Type><Motorcycle>), present on all 9
// bike_* vehicles (VERIFIED: xtbl dumps _engine_scratch/s41/sr2/sr2tbl41/xtbl/bike_*_veh.xtbl.common).
// Units as written in the table (degrees, deg/s GUESSED for *_Speed). Absent element = None.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Sr2Motorcycle {
    /// Leaning/Max_Lean_Angle (deg): 20..40 retail.
    pub max_lean_angle: Option<f32>,
    /// Leaning/Max_Lean_Speed (deg/s GUESSED).
    pub max_lean_speed: Option<f32>,
    /// Leaning/Max_Return_Speed (deg/s GUESSED).
    pub max_return_speed: Option<f32>,
    pub lean_damp_angle: Option<f32>,
    pub return_damp_angle: Option<f32>,
    /// Turn_Speed_Multiplier (3.75..4 retail; meaning GUESSED).
    pub turn_speed_multiplier: Option<f32>,
    /// Motorcycle/Max_Steering_Angle (10..12 retail; GUESSED = steering angle at high speed).
    pub max_steering_angle: Option<f32>,
    pub air_max_roll_speed: Option<f32>,
    pub air_max_pitch_speed: Option<f32>,
    pub wheelie_balance_angle: Option<f32>,
    pub wheelie_max_speed: Option<f32>,
    pub drifting_possible: Option<bool>,
    /// Character_Animation_Set of the vehicle (e.g. anim_moto_rocket) - rider clips.
    pub anim_set: Option<String>,
    /// Vehicle_Interaction_Info (e.g. "bike rocket").
    pub interaction: Option<String>,
}

impl Sr2Motorcycle {
    /// `veh` = the `<Vehicle>` record of `_veh.xtbl`. None when it has no `Vehicle_Type/Motorcycle`.
    pub fn from_vehicle(veh: &XElem) -> Option<Sr2Motorcycle> {
        let m = veh.at("Vehicle_Type/Motorcycle")?;
        Some(Sr2Motorcycle {
            max_lean_angle: m.f32("Leaning/Max_Lean_Angle"),
            max_lean_speed: m.f32("Leaning/Max_Lean_Speed"),
            max_return_speed: m.f32("Leaning/Max_Return_Speed"),
            lean_damp_angle: m.f32("Leaning/Lean_Damp_Angle"),
            return_damp_angle: m.f32("Leaning/Return_Damp_Angle"),
            turn_speed_multiplier: m.f32("Turn_Speed_Multiplier"),
            max_steering_angle: m.f32("Max_Steering_Angle"),
            air_max_roll_speed: m.f32("Air_Control/Max_Roll_Speed"),
            air_max_pitch_speed: m.f32("Air_Control/Max_Pitch_Speed"),
            wheelie_balance_angle: m.f32("Wheelie/Balance_Angle"),
            wheelie_max_speed: m.f32("Wheelie/Max_Wheelie_Speed"),
            drifting_possible: m.bool("Drifting_Possible"),
            anim_set: veh.str("Character_Animation_Set").map(str::to_string),
            interaction: veh.str("Vehicle_Interaction_Info").map(str::to_string),
        })
    }
}

impl Sr2Handling {
    /// bike42: handling of one `<Vehicle>` record alone (no group merge) - for tests / tools.
    pub fn from_vehicle(e: &XElem) -> Sr2Handling {
        Sr2Handling::from(e)
    }
}

impl Sr2Vehicle {
    /// bike42: the retail motorcycle block (None for cars / missing _veh).
    pub fn motorcycle(&self) -> Option<Sr2Motorcycle> {
        self.raw.as_ref().and_then(Sr2Motorcycle::from_vehicle)
    }
}


// ---------------------------------------------------------------------------------------------
// bike44: vehicle paint choices (Codex s25-sr2_bikepaint44, structure checked on the dumped xtbls)
// ---------------------------------------------------------------------------------------------

/// Retail paint pools + colour sets: `vehicle_cust_color_pool.xtbl` (Color/Name ->
/// Grid/Shader_Values[Base_Paint_Color]/Value/Vector_Element/Vector X Y Z, 0-255) and
/// `vehicle_cust_color_sets.xtbl` (Color_Set/Name -> Color_Grid/Color_Element/Color pool names).
#[derive(Debug, Default, Clone)]
pub struct Sr2ColorTables {
    pub pool: HashMap<String, [f32; 3]>,
    pub sets: HashMap<String, Vec<String>>,
}

impl Sr2ColorTables {
    pub fn load(inst: &Sr2Install) -> Result<Sr2ColorTables> {
        let mut t = Sr2ColorTables::default();
        for c in inst.xtbl("vehicle_cust_color_pool")?.records() {
            let Some(name) = c.str("Name") else { continue };
            let Some(g) = c.child("Grid") else { continue };
            for sv in g.children_named("Shader_Values") {
                if sv.get("Shader_Variable").is_some_and(|v| v.eq_ignore_ascii_case("Base_Paint_Color"))
                    && let Some(v) = sv.at("Value/Vector_Element/Vector")
                    && let (Some(x), Some(y), Some(z)) = (v.f32("X"), v.f32("Y"), v.f32("Z"))
                {
                    t.pool.insert(name.to_ascii_lowercase(), [x, y, z]);
                }
            }
        }
        for c in inst.xtbl("vehicle_cust_color_sets")?.records() {
            let Some(name) = c.str("Name") else { continue };
            let list: Vec<String> = c.child("Color_Grid").map(|g| g.children_named("Color_Element").filter_map(|e| e.str("Color")).map(|s| s.to_ascii_lowercase()).collect()).unwrap_or_default();
            t.sets.insert(name.to_ascii_lowercase(), list);
        }
        Ok(t)
    }

    /// Body paint choices of one vehicle table (e.g. `bike_dirt01.xtbl`): every Variant (Weight) x
    /// Color_Chance (Weight, normalised per Color_Group) x the `Body Color` / `Body Color1` choice,
    /// a Color_Set split evenly over its pool members. Returns (rgb 0-255, weight); unresolved names dropped.
    pub fn body_paints(&self, veh: &Xtbl) -> Vec<([f32; 3], f32)> {
        let mut out: Vec<([f32; 3], f32)> = Vec::new();
        let mut variants: Vec<&XElem> = Vec::new();
        fn collect<'a>(e: &'a XElem, out: &mut Vec<&'a XElem>) {
            for c in &e.children {
                if c.name.eq_ignore_ascii_case("Variant") { out.push(c) } else { collect(c, out) }
            }
        }
        collect(&veh.root, &mut variants);
        for v in variants {
            let vw = v.f32("Weight").unwrap_or(0.0);
            if vw <= 0.0 {
                continue;
            }
            let Some(colors) = v.child("Colors") else { continue };
            for g in colors.children_named("Color_Group") {
                let Some(ch) = g.child("Color_Chances") else { continue };
                let chances: Vec<&XElem> = ch.children_named("Color_Chance").collect();
                let total: f32 = chances.iter().map(|c| c.f32("Weight").unwrap_or(0.0).max(0.0)).sum();
                if total <= 0.0 {
                    continue;
                }
                for c in chances {
                    let cw = c.f32("Weight").unwrap_or(0.0).max(0.0) / total;
                    let Some(body) = c.child("Color_Choices").and_then(|cc| cc.children_named("Color_Choice").find(|x| x.get("Slot").is_some_and(|s| s.eq_ignore_ascii_case("Body Color") || s.eq_ignore_ascii_case("Body Color1")))) else { continue };
                    let names: Vec<String> = if let Some(p) = body.str("Color/Color_Pool") {
                        vec![p.to_ascii_lowercase()]
                    } else if let Some(sn) = body.str("Color/Color_Set") {
                        self.sets.get(&sn.to_ascii_lowercase()).cloned().unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    let rgbs: Vec<[f32; 3]> = names.iter().filter_map(|n| self.pool.get(n).copied()).collect();
                    for rgb in &rgbs {
                        out.push((*rgb, vw * cw / rgbs.len() as f32));
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    // bike44: every SR2 bike resolves retail body paints (needs the install; skipped without it).
    #[test]
    fn bike44_bike_paints() {
        let Some(inst) = Sr2Install::find_default() else { return };
        let t = Sr2ColorTables::load(&inst).unwrap();
        eprintln!("bike44: {} pool colours, {} colour sets", t.pool.len(), t.sets.len());
        for b in ["bike_standard01", "bike_standard02", "bike_rocket01", "bike_rocket02", "bike_exotic01", "bike_chopper01", "bike_moped01", "bike_dirt01", "bike_pocket01"] {
            let x = inst.xtbl(b).unwrap();
            let p = t.body_paints(&x);
            let w: f32 = p.iter().map(|c| c.1).sum();
            eprintln!("bike44 paints {b}: {} choices, weight {w:.1}, first {:?}", p.len(), p.iter().take(3).map(|c| c.0).collect::<Vec<_>>());
            assert!(!p.is_empty(), "{b}: no body paint");
        }
    }
    // bike44: dump the bike paint tables (raw retail xtbl bytes) for reading from bash.
    #[test]
    #[ignore]
    fn bike44_dump_paint_xtbls() {
        let Some(inst) = Sr2Install::find_default() else { return };
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s44/sr2/bike44");
        std::fs::create_dir_all(&out).unwrap();
        for m in ["bike_standard01.xtbl", "bike_dirt01.xtbl", "bike_exotic01.xtbl", "vehicle_cust_color_pool.xtbl", "vehicle_cust_color_sets.xtbl"] {
            if let Some(b) = inst.read(m) {
                std::fs::write(out.join(m), &b).unwrap();
                eprintln!("bike44 dump {m}: {} bytes", b.len());
            }
        }
    }
    use super::*;

    #[test]
    fn xml_basic_shapes() {
        let x = br#"<?xml version="1.0"?><root><Table><Vehicle><Name>car &amp; co</Name><Speed>3.5</Speed><Flag/><!-- c --><Sub a="x>y"><V>1</V></Sub></Vehicle><Vehicle><Name>b</Name></Vehicle></Table></root>"#;
        let t = Xtbl::parse("t.xtbl", x).unwrap();
        assert_eq!(t.records().len(), 2);
        let r = t.get("CAR & CO").unwrap();
        assert_eq!(r.f32("Speed"), Some(3.5));
        assert_eq!(r.i32("Sub/V"), Some(1));
        assert!(r.child("Flag").is_some());
        assert!(t.get("b").is_some());
    }

    #[test]
    fn xml_malformed_errs() {
        for bad in [&b"<a><b></a>"[..], b"<a>", b"<a><!-- x", b"</a>", b"<", b"", b"<a x='>"] {
            assert!(parse_xml(bad).is_err(), "{:?}", String::from_utf8_lossy(bad));
        }
    }

    fn scratch() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s41/sr2/sr2tbl41")
    }

    /// sr2tbl41 tool: SR2TBL_DUMP=1 writes every .xtbl of the install + per-vpp listings +
    /// the nested asset index into _engine_scratch/s41/sr2/sr2tbl41.
    #[test]
    fn sr2tbl41_dump() {
        if std::env::var_os("SR2TBL_DUMP").is_none() {
            return;
        }
        let Some(inst) = Sr2Install::find_default() else {
            eprintln!("sr2tbl41: SR2 install not found - SKIPPED");
            return;
        };
        let out = scratch();
        let xd = out.join("xtbl");
        std::fs::create_dir_all(&xd).unwrap();
        let mut n = 0;
        let mut parsed = 0;
        let mut fails = Vec::new();
        for v in &inst.vpps {
            let vn = Sr2Install::vpp_name(v);
            for e in v.entries.iter().filter(|e| e.extension().eq_ignore_ascii_case("xtbl")) {
                let b = v.read(e).unwrap();
                n += 1;
                match Xtbl::parse(&e.name, &b) {
                    Ok(_) => parsed += 1,
                    Err(err) => fails.push(format!("{vn}/{}: {err}", e.name)),
                }
                std::fs::write(xd.join(format!("{}.{}", e.name, vn.trim_end_matches(".vpp_pc"))), &b).unwrap();
            }
        }
        eprintln!("sr2tbl41: {n} xtbl, {parsed} parse, fails {fails:?}");
        let t = std::time::Instant::now();
        let (ix, sfail) = Sr2AssetIndex::build(&inst, true);
        eprintln!("sr2tbl41: asset index {} entries in {:.1}s, str2 fails {} {:?}", ix.len(), t.elapsed().as_secs_f32(), sfail.len(), sfail.iter().take(5).collect::<Vec<_>>());
        std::fs::write(out.join("asset_index.tsv"), ix.to_text()).unwrap();
        let mut ext: std::collections::BTreeMap<String, usize> = Default::default();
        for a in &ix.assets {
            *ext.entry(a.name.rsplit_once('.').map(|x| x.1).unwrap_or("").to_ascii_lowercase()).or_default() += 1;
        }
        eprintln!("sr2tbl41: by ext {ext:?}");
    }

    /// Retail: every table loads; lists written to _engine_scratch/s41/sr2/sr2tbl41/*.tsv.
    #[test]
    fn sr2tbl41_retail_views() {
        let Some(inst) = Sr2Install::find_default() else {
            eprintln!("sr2tbl41: SR2 install not found - SKIPPED");
            return;
        };
        let t = Sr2Tables::load(&inst).expect("core tables");
        let with_veh = t.vehicles.iter().filter(|v| v.raw.is_some()).count();
        let with_mass = t.vehicles.iter().filter(|v| v.handling.mass.is_some()).count();
        let with_model = t.vehicles.iter().filter(|v| t.locate(&format!("{}.car_pc", v.name)).is_some()).count();
        eprintln!("sr2tbl41: vehicles {} (_veh {with_veh}, mass {with_mass}, car_pc {with_model}) groups {} categories {} presets {} characters {} warnings {}", t.vehicles.len(), t.groups.len(), t.categories.len(), t.presets.len(), t.characters.len(), t.warnings.len());
        for w in t.warnings.iter().take(20) {
            eprintln!("sr2tbl41: warn {w}");
        }
        let with_cmesh = t.characters.values().filter(|c| t.locate(&c.cmesh_pc()).is_some()).count();
        eprintln!("sr2tbl41: characters with cmesh_pc {with_cmesh}/{}", t.characters.len());
        assert_eq!(t.vehicles.len(), 130);
        assert!(with_model >= 120);
        let out = scratch();
        let _ = std::fs::create_dir_all(&out);
        let mut s = String::from("name\tdisplay\tgroup\tclass\tmass\tmax_speed\ttorque\tparking\tai\troad\tcar_pc_container\tcar_pc_bytes\n");
        for v in &t.vehicles {
            let a = t.locate(&format!("{}.car_pc", v.name));
            let h = &v.handling;
            s.push_str(&format!("{}\t{}\t{}\t{}\t{:?}\t{:?}\t{:?}\t{}\t{}\t{}\t{}\t{}\n", v.name, v.display_name, v.group, v.vehicle_class, h.mass, h.max_speed, h.torque, v.parking_spawn, v.ai_usable, v.is_road(), a.map(|a| a.container.as_str()).unwrap_or("-"), a.map(|a| a.size).unwrap_or(0)));
        }
        std::fs::write(out.join("vehicles.tsv"), s).unwrap();
        let mut s = String::from("category\tnight\tkind\tname\tweight\tcap\tfile\tgroups\n");
        for c in [SR2_DEFAULT_CATEGORY, "Downtown", "Barrio", "Saints Row", "Suburbs Expansion", "Docks"] {
            for night in [false, true] {
                let cars = t.ambient_cars(c, night);
                let peds = t.ambient_peds(c, night);
                eprintln!("sr2tbl41: {c} night={night}: {} cars, {} peds; top car {:?} top ped {:?}", cars.len(), peds.len(), cars.first().map(|a| (&a.name, a.weight)), peds.first().map(|a| (&a.preset, a.weight)));
                for a in &cars {
                    s.push_str(&format!("{c}\t{night}\tcar\t{}\t{:.4}\t{}\t{}.car_pc\t{}\n", a.name, a.weight, a.cap, a.name, a.groups.join(",")));
                }
                for a in &peds {
                    let ch = t.character(&a.preset).unwrap();
                    s.push_str(&format!("{c}\t{night}\tped\t{}\t{:.4}\t{}\t{}\t{}\n", a.preset, a.weight, a.cap, ch.cmesh_pc(), a.groups.join(",")));
                }
            }
        }
        std::fs::write(out.join("ambient.tsv"), s).unwrap();
        assert!(!t.ambient_cars(SR2_DEFAULT_CATEGORY, false).is_empty());
        for c in ["Default Spawn", "Phase 5 Default", "Barrio", "Chinatown", "Downtown", "Docks", "Saints Row", "Airport", "Apartments", "Projects", "Red Light", "Truck Yard", "Factory", "High End Retail", "Museum", "VK Suburb", "WR Suburb", "Race Track", "Train Yard"] {
            let m = t.category_for_sr1(c);
            let cars = t.ambient_cars(m, false);
            let filler: f32 = cars.iter().filter(|a| a.cap >= 50).map(|a| a.weight).sum();
            eprintln!("sr2tbl41: sr1 '{c}' -> sr2 '{m}': {} cars (filler share {filler:.2}), top3 {:?}", cars.len(), cars.iter().take(3).map(|a| (&a.name, (a.weight * 1000.0).round() / 1000.0, a.cap)).collect::<Vec<_>>());
        }
        assert!(!t.ambient_peds("Downtown", false).is_empty());
        let vars = load_variants(&inst, "npc_young_male_generic").unwrap();
        let v0 = &vars[0];
        let mut k = 0u32;
        let vids = v0.pick_vids(|_| { k = k.wrapping_mul(1103515245).wrapping_add(12345); (k >> 8) as f32 / 16777216.0 * 100.0 });
        eprintln!("sr2tbl41: npc_young_male_generic {} variants, v0 '{}' w {} {} groups -> vids {vids:?}", vars.len(), v0.name, v0.weight, v0.vid_groups.len());
        assert!(vars.len() >= 10);
    }

    // bike42: motorcycle block parse from a retail-shaped snippet (values of bike_standard01_veh).
    #[test]
    fn bike42_motorcycle_block() {
        let x = br#"<Vehicle><Name>bike_standard01</Name><Mass>350</Mass><Maximum_Speed>70</Maximum_Speed><Character_Animation_Set>anim_moto_rocket</Character_Animation_Set><Vehicle_Type><Motorcycle><Leaning><Max_Lean_Angle>30</Max_Lean_Angle><Max_Lean_Speed>50</Max_Lean_Speed><Max_Return_Speed>55</Max_Return_Speed><Lean_Damp_Angle>1</Lean_Damp_Angle><Return_Damp_Angle>1</Return_Damp_Angle></Leaning><Turn_Speed_Multiplier>3.8</Turn_Speed_Multiplier><Max_Steering_Angle>12</Max_Steering_Angle><Drifting_Possible>Yes</Drifting_Possible></Motorcycle></Vehicle_Type></Vehicle>"#;
        let e = parse_xml(x).unwrap();
        let v = if e.name.eq_ignore_ascii_case("Vehicle") { e.clone() } else { e.child("Vehicle").cloned().unwrap() };
        let m = Sr2Motorcycle::from_vehicle(&v).unwrap();
        assert_eq!(m.max_lean_angle, Some(30.0));
        assert_eq!(m.max_return_speed, Some(55.0));
        assert_eq!(m.turn_speed_multiplier, Some(3.8));
        assert_eq!(m.max_steering_angle, Some(12.0));
        assert_eq!(m.drifting_possible, Some(true));
        assert_eq!(m.anim_set.as_deref(), Some("anim_moto_rocket"));
        assert_eq!(Sr2Handling::from_vehicle(&v).mass, Some(350.0));
        assert!(Sr2Motorcycle::from_vehicle(&parse_xml(b"<Vehicle><Name>car</Name></Vehicle>").unwrap()).is_none());
    }

    // bike42: retail - every Motorcycle-group vehicle has the motorcycle block; print the table.
    #[test]
    fn bike42_retail_bikes() {
        let Some(inst) = Sr2Install::find_default() else {
            eprintln!("bike42: SR2 install not found - SKIPPED");
            return;
        };
        let t = Sr2Tables::load(&inst).expect("core tables");
        let bikes: Vec<_> = t.vehicles.iter().filter(|v| v.is_bike()).collect();
        for v in &bikes {
            let m = v.motorcycle().unwrap_or_default();
            let h = &v.handling;
            eprintln!("bike42: {} '{}' mass {:?} vmax {:?} torque {:?} steer {:?} lean {:?} lean_spd {:?} ret {:?} tsm {:?} msteer {:?} anim {:?} car_pc {}", v.name, v.display_name, h.mass, h.max_speed, h.torque, h.max_steering_angle,
                m.max_lean_angle, m.max_lean_speed, m.max_return_speed, m.turn_speed_multiplier, m.max_steering_angle, m.anim_set, t.locate(&format!("{}.car_pc", v.name)).is_some());
        }
        let with = bikes.iter().filter(|v| v.motorcycle().is_some_and(|m| m.max_lean_angle.is_some())).count();
        eprintln!("bike42: bikes {} with motorcycle block {with}", bikes.len());
        assert!(bikes.len() >= 9 && with == bikes.len());
    }
}
