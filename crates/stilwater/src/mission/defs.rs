// SPDX-License-Identifier: Apache-2.0
//! Mission layout data: navpoints, triggers, humans, groups and movers from
//! the mission's `.cts` files (`lc01.cts`, `mission_start.cts`), and the
//! localized string table (`US_Strings.txt`).
//!
//! Coordinates: `.cts` positions are raw game space; engine space mirrors X
//! (`(-x, y, z)`, the sr-world rule, verified for `tss01.cts` navpoints by the
//! exe's church start). Orientation `[a]` is a yaw in radians in game space;
//! the mirrored engine yaw is `-a` (guess, only used to face spawned NPCs).

use glam::Vec3;
use std::collections::HashMap;

/// Raw game position -> engine position.
pub fn game_to_engine(v: Vec3) -> Vec3 {
    Vec3::new(-v.x, v.y, v.z)
}

/// Engine position -> raw game position.
pub fn engine_to_game(v: Vec3) -> Vec3 {
    Vec3::new(-v.x, v.y, v.z)
}

#[derive(Clone, Debug)]
pub struct Nav {
    pub name: String,
    /// Engine space.
    pub pos: Vec3,
    /// Raw game space (for trigger boxes).
    pub game_pos: Vec3,
    /// Game-space yaw (radians) when the orientation is a single angle.
    pub yaw: Option<f32>,
    /// mis178 NAT178: forward row of a full 3x3 orientation (script camera navpoints), engine space.
    pub fwd178: Option<Vec3>,
}

impl Nav {
    /// mis178: look direction of the navpoint (camera_look_through).
    pub fn look178(&self) -> Vec3 {
        self.fwd178.unwrap_or_else(|| { let y = self.engine_yaw(); Vec3::new(y.sin(), 0.0, y.cos()) })
    }
    /// Facing in the exe's convention (radians, rotation about +Y).
    pub fn engine_yaw(&self) -> f32 {
        -self.yaw.unwrap_or(0.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Sphere(f32),
    /// Game-space box relative to the start navpoint (min, max).
    Box(Vec3, Vec3),
}

#[derive(Clone, Debug)]
pub struct TriggerDef {
    pub name: String,
    pub shape: Shape,
    pub start_nav: String,
    pub disabled: bool,
}

#[derive(Clone, Debug)]
pub struct HumanDef {
    pub name: String,
    pub char_type: String,
    pub start_nav: String,
    pub team: Option<String>,
    pub group: Option<String>,
    pub attack_on_sight: bool,
    pub leash: Option<f32>,
    pub variant: Option<String>,
    /// loot125 (#133): retail `+Item` (held weapon; dropped at the body on death).
    pub item: Option<String>,
}

/// front24: a `.cts` `#Vehicles` entry (mission car, spawned by group / vehicle_show).
#[derive(Clone, Debug)]
pub struct VehicleDef {
    pub name: String,
    pub vehicle_type: String,
    pub start_nav: String,
    pub group: Option<String>,
}

#[derive(Clone, Debug)]
pub struct MoverDef {
    pub name: String,
    pub object: Option<String>,
    pub chunk: Option<String>,
}

/// Everything placed by the mission's `.cts` files, looked up by lower-case name.
#[derive(Clone, Debug, Default)]
pub struct MissionDefs {
    pub navs: HashMap<String, Nav>,
    pub triggers: HashMap<String, TriggerDef>,
    pub humans: Vec<HumanDef>,
    pub groups: Vec<String>,
    pub movers: HashMap<String, MoverDef>,
    /// front24: mission vehicles (`#Vehicles`).
    pub vehicles: Vec<VehicleDef>,
    /// Variant chunks (interiors, `sr_chunk13_LC1`) named by `+Chunk` /
    /// `$Chunk` on any object: the mission's rooms only exist in these, so
    /// the world streams them next to their base chunk while the mission runs.
    pub variant_chunks: Vec<String>,
}

/// `sr_chunk13_LC1` -> true, `sr_chunk13` / `sr_chunk04b` -> false.
pub fn is_variant_chunk(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    let rest = l.strip_prefix("sr_chunk").or_else(|| l.strip_prefix("sr_hwy")).unwrap_or("");
    let tail = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    let tail = tail.strip_prefix('b').unwrap_or(tail);
    tail.starts_with('_') && tail.len() > 1 && tail != "_al"
}

fn key(s: &str) -> String {
    s.to_ascii_lowercase()
}

fn numbers(v: &sr_cutscene::Value) -> Vec<f32> {
    match v {
        sr_cutscene::Value::Vector(v) => v.clone(),
        sr_cutscene::Value::Number(n) => vec![*n],
        other => other
            .to_string()
            .split(|c: char| c.is_ascii_whitespace() || c == ',' || c == '[' || c == ']' || c == '<' || c == '>')
            .filter_map(|t| t.parse::<f32>().ok())
            .collect(),
    }
}

impl MissionDefs {
    /// play130 #168 GPS130: navpoints of an always-loaded district `.cts` (saintsrow.cts) that the mission files do not
    /// define themselves. Retail missions point GPS at them (tss02.lua:234 mission_waypoint_add("saintsrow_church1_gps"),
    /// VERIFIED saintsrow.cts:596). Navpoints only (no triggers / humans / vehicles), never overriding mission ones.
    pub fn add_global_navs(&mut self, bytes: &[u8]) -> anyhow::Result<usize> {
        let mut g = MissionDefs::default();
        g.add_cts(bytes)?;
        let mut n = 0;
        for (k, v) in g.navs { if !self.navs.contains_key(&k) { self.navs.insert(k, v); n += 1; } }
        Ok(n)
    }

    /// Add one `.cts` file. Malformed objects are skipped.
    pub fn add_cts(&mut self, bytes: &[u8]) -> anyhow::Result<()> {
        let file = sr_cutscene::parse(bytes).map_err(|e| anyhow::anyhow!("cts: {e}"))?;
        for kind in ["Navpoint", "Trigger", "Human", "Mover", "Vehicle"] {
            for o in file.objects_named(kind) {
                let chunk = o
                    .attribute("Chunk")
                    .or_else(|| o.field("Chunk"))
                    .and_then(|f| f.value.as_text())
                    .map(|t| t.trim().to_owned());
                if let Some(c) = chunk.filter(|c| is_variant_chunk(c))
                    && !self.variant_chunks.iter().any(|v| v.eq_ignore_ascii_case(&c))
                {
                    self.variant_chunks.push(c);
                }
            }
        }
        for o in file.objects_named("Navpoint") {
            let Some(name) = o.name.clone() else { continue };
            let Some(p) = o.field("Pos").map(|f| numbers(&f.value)).filter(|v| v.len() == 3) else { continue };
            let game_pos = Vec3::new(p[0], p[1], p[2]);
            let fwd178 = o.field("Orient").map(|f| numbers(&f.value)).filter(|m| m.len() == 9).map(|m| game_to_engine(Vec3::new(m[6], m[7], m[8]))); // mis178
            let yaw = o.field("Orient").and_then(|f| f.value.as_text()).and_then(|t| t.trim().parse::<f32>().ok());
            self.navs.insert(key(&name), Nav { name, pos: game_to_engine(game_pos), game_pos, yaw, fwd178 });
        }
        for o in file.objects_named("Trigger") {
            let Some(name) = o.name.clone() else { continue };
            let text = |k: &str| o.field(k).and_then(|f| f.value.as_text()).map(str::to_owned);
            let kind = text("Trigger type").unwrap_or_default().to_ascii_lowercase();
            let shape = if kind == "sphere" {
                let r = o.field("Sphere radius").map(|f| numbers(&f.value)).and_then(|v| v.first().copied()).unwrap_or(1.0);
                Shape::Sphere(r.max(0.0))
            } else {
                let b = o.field("Box size").map(|f| numbers(&f.value)).unwrap_or_default();
                if b.len() != 6 {
                    log::warn!("mission: trigger {name}: box size {b:?}");
                    continue;
                }
                Shape::Box(Vec3::new(b[0], b[1], b[2]), Vec3::new(b[3], b[4], b[5]))
            };
            let start_nav = text("Start nav").unwrap_or_else(|| name.clone());
            let disabled = o.attribute("Disabled").is_some();
            self.triggers.insert(key(&name), TriggerDef { name, shape, start_nav, disabled });
        }
        for o in file.objects_named("Human") {
            let Some(name) = o.name.clone() else { continue };
            let text = |k: &str| o.field(k).and_then(|f| f.value.as_text()).map(str::to_owned);
            let attr = |k: &str| o.attribute(k).and_then(|f| f.value.as_text()).map(str::to_owned);
            let Some(char_type) = text("Char type") else { continue };
            self.humans.push(HumanDef {
                start_nav: text("Start nav").unwrap_or_else(|| name.clone()),
                team: attr("Team"),
                group: attr("Group"),
                attack_on_sight: o.attribute("AttackPlayerOnSight").is_some(),
                leash: o.attribute("Leash distance").map(|f| numbers(&f.value)).and_then(|v| v.first().copied()),
                variant: attr("Variant"),
                item: attr("Item"), // loot125
                name,
                char_type,
            });
        }
        for o in file.objects_named("Group") {
            if let Some(n) = o.name.clone() {
                self.groups.push(n);
            }
        }
        // front24: mission vehicles ($Vehicle / $Vehicle type / $Start nav / $Group).
        for o in file.objects_named("Vehicle") {
            let Some(name) = o.name.clone() else { continue };
            let text = |k: &str| o.field(k).and_then(|f| f.value.as_text()).map(|t| t.trim().to_owned());
            let Some(vehicle_type) = text("Vehicle type") else { continue };
            if self.vehicles.iter().any(|v| v.name.eq_ignore_ascii_case(&name)) { continue; }
            let vehicle_type = crate::gang178::mission_type178(vehicle_type, o.attribute("Variant").and_then(|f| f.value.as_text())); // gang178 GANGVAR178: the retail gang paint of mission cars
            self.vehicles.push(VehicleDef {
                start_nav: text("Start nav").unwrap_or_else(|| name.clone()),
                group: text("Group").or_else(|| o.attribute("Group").and_then(|f| f.value.as_text()).map(|t| t.trim().to_owned())),
                vehicle_type,
                name,
            });
        }
        for o in file.objects_named("Mover") {
            let Some(name) = o.name.clone() else { continue };
            let text = |k: &str| o.field(k).and_then(|f| f.value.as_text()).map(str::to_owned);
            self.movers.insert(key(&name), MoverDef { object: text("Object Name"), chunk: text("Chunk"), name });
        }
        Ok(())
    }

    pub fn nav(&self, name: &str) -> Option<&Nav> {
        self.navs.get(&key(name))
    }

    pub fn trigger(&self, name: &str) -> Option<&TriggerDef> {
        self.triggers.get(&key(name))
    }

    pub fn human(&self, name: &str) -> Option<&HumanDef> {
        self.humans.iter().find(|h| h.name.eq_ignore_ascii_case(name))
    }

    pub fn group_members(&self, group: &str) -> Vec<&HumanDef> {
        self.humans.iter().filter(|h| h.group.as_deref().is_some_and(|g| g.eq_ignore_ascii_case(group))).collect()
    }

    /// Is the engine-space point inside the trigger volume?
    pub fn trigger_contains(&self, t: &TriggerDef, p: Vec3) -> bool {
        let Some(nav) = self.nav(&t.start_nav) else { return false };
        match &t.shape {
            Shape::Sphere(r) => (p - nav.pos).length() <= *r,
            Shape::Box(lo, hi) => {
                // Box in the navpoint's frame (game space, yaw about +Y).
                let d = engine_to_game(p) - nav.game_pos;
                let a = -nav.yaw.unwrap_or(0.0);
                let (s, c) = a.sin_cos();
                let l = Vec3::new(c * d.x + s * d.z, d.y, -s * d.x + c * d.z);
                // Some vertical slack: the player capsule origin is the feet.
                l.x >= lo.x && l.x <= hi.x && l.z >= lo.z && l.z <= hi.z && l.y >= lo.y - 1.0 && l.y <= hi.y + 1.0
            }
        }
    }

    /// Engine position of the trigger centre.
    pub fn trigger_center(&self, t: &TriggerDef) -> Option<Vec3> {
        self.nav(&t.start_nav).map(|n| n.pos)
    }
}

// ---------------------------------------------------------------- strings

/// `US_Strings.txt`: UTF-16 LE text, a `BINTEXT` header line, then
/// `KEY=value` lines (verified on the retail file).
#[derive(Clone, Debug, Default)]
pub struct Strings {
    map: HashMap<String, String>,
    /// play139 #178 HELP139: retail mission_help.xtbl Text Name -> DisplayText (e.g. tss01_help_sprint -> TUT_SPRINT_MESSAGE).
    help139: HashMap<String, String>,
}

/// play139 #178: STILWATER_HELP139=0 = old (help keys looked up in US_Strings only).
pub fn help139_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HELP139").as_deref() != Ok("0"))
}

impl Strings {
    pub fn parse(bytes: &[u8]) -> Self {
        let text = if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
            let u: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&u)
        } else if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
            let u: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&u)
        } else {
            bytes.iter().map(|&b| b as char).collect()
        };
        let mut map = HashMap::new();
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let k = k.trim();
                if !k.is_empty() {
                    map.insert(key(k), v.trim_end_matches('\r').to_string());
                }
            }
        }
        Self { map, help139: HashMap::new() }
    }

    /// play139 #178: add the retail mission_help.xtbl `<Text><Name>k</Name><DisplayText>v</DisplayText>` aliases.
    pub fn add_mission_help139(&mut self, xtbl: &[u8]) -> usize {
        let x = String::from_utf8_lossy(xtbl);
        let mut n = 0;
        for part in x.split("<Text>").skip(1) {
            let tag = |t: &str| part.split_once(&format!("<{t}>")).and_then(|(_, r)| r.split_once(&format!("</{t}>"))).map(|(v, _)| v.trim().to_string());
            if let (Some(name), Some(dt)) = (tag("Name"), tag("DisplayText")) {
                if !name.is_empty() && !dt.is_empty() && !name.eq_ignore_ascii_case(&dt) {
                    self.help139.insert(key(&name), dt);
                    n += 1;
                }
            }
        }
        n
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn get(&self, k: &str) -> Option<&str> {
        self.map.get(&key(k)).map(String::as_str)
    }

    /// Script tag -> text: the tag itself, then `MSN_<tag>` (the mission
    /// convention: `lc01_objective` -> `MSN_LC01_OBJECTIVE`, verified for
    /// lc01's three tags). Unknown tags come back unchanged.
    pub fn resolve(&self, tag: &str) -> String {
        if let Some(dt) = self.help139.get(&key(tag)) { /* play139 HELP139: retail mission_help DisplayText first */
            if let Some(v) = self.get(dt).or_else(|| self.get(&format!("MSN_{dt}"))) {
                return v.to_owned();
            }
        }
        self.get(tag).or_else(|| self.get(&format!("MSN_{tag}"))).map(str::to_owned).unwrap_or_else(|| tag.to_owned())
    }

    /// front25: resolve + substitute, retail markup kept (for the rich objective line).
    pub fn format_rich(&self, tag: &str, args: &[String]) -> String {
        substitute(&self.resolve(tag), args)
    }

    /// Resolve and substitute `%s` / `%d` with `args` in order; strip markup.
    pub fn format(&self, tag: &str, args: &[String]) -> String {
        strip_markup(&substitute(&self.resolve(tag), args))
    }
}

/// Replace `%s`, `%d`, `%i`, `%f` in order; `%%` -> `%`.
pub fn substitute(s: &str, args: &[String]) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    let mut n = 0;
    while let Some(c) = it.next() {
        if c == '%' {
            match it.peek().copied() {
                Some('s' | 'd' | 'i' | 'f') => {
                    it.next();
                    out.push_str(args.get(n).map(String::as_str).unwrap_or(""));
                    n += 1;
                    continue;
                }
                Some('%') => {
                    it.next();
                    out.push('%');
                    continue;
                }
                _ => {}
            }
        }
        out.push(c);
    }
    out
}

/// Drop `<red>`, `</red>`, `<img ...>` tags.
pub fn strip_markup(s: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in s.chars() {
        match c {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTS: &str = "#Navpoints\r\n$Navpoint:\t\"a\"\r\n$Type:\t\"ground\"\r\n$Pos:\t<-10 1 5>\r\n$Orient:\t[I]\r\n+Chunk:\t\"sr_chunk13_LC1\"\r\n\r\n\
$Navpoint:\t\"b\"\r\n$Pos:\t<0 0 0>\r\n$Orient:\t[1.5708]\r\n#Triggers\r\n$Trigger:\t\"t\"\r\n$Trigger type:\t\"sphere\"\r\n\
$Start nav:\t\"a\"\r\n+Disabled\r\n$Sphere radius:\t5.0\r\n\r\n$Trigger:\t\"bx\"\r\n$Trigger type:\t\"bounding box\"\r\n\
$Start nav:\t\"b\"\r\n$Box size:\t-1 0 -3 1 2 3\r\n#Humans\r\n$Human:\t\"h\"\r\n$Char type:\t\"LC_X_M_Killa1-01\"\r\n\
$Start nav:\t\"a\"\r\n+Team:\t\"Los Carnales\"\r\n+AttackPlayerOnSight\r\n+Group:\t\"g\"\r\n#Movers\r\n$Mover:\t\"m\"\r\n\
$Object Name:\t\"DrugStillA01\"\r\n#End\r\n";

    #[test]
    fn parses_cts_layout_and_mirrors_x() {
        let mut d = MissionDefs::default();
        d.add_cts(CTS.as_bytes()).unwrap();
        let a = d.nav("A").unwrap();
        assert_eq!(a.pos, Vec3::new(10.0, 1.0, 5.0));
        assert!(a.yaw.is_none());
        assert_eq!(d.variant_chunks, vec!["sr_chunk13_LC1".to_string()]);
        assert!((d.nav("b").unwrap().yaw.unwrap() - 1.5708).abs() < 1e-4);
        let t = d.trigger("t").unwrap();
        assert!(t.disabled);
        assert_eq!(t.shape, Shape::Sphere(5.0));
        assert!(d.trigger_contains(t, Vec3::new(12.0, 1.0, 5.0)));
        assert!(!d.trigger_contains(t, Vec3::new(16.0, 1.0, 5.0)));
        // Box rotated 90 degrees: the long local Z axis lies along game X.
        let bx = d.trigger("bx").unwrap();
        assert!(!bx.disabled);
        assert!(d.trigger_contains(bx, Vec3::new(2.5, 0.5, 0.0)));
        assert!(!d.trigger_contains(bx, Vec3::new(0.0, 0.5, 2.5)));
        let h = d.human("h").unwrap();
        assert!(h.attack_on_sight);
        assert_eq!(h.team.as_deref(), Some("Los Carnales"));
        assert_eq!(d.group_members("G").len(), 1);
        assert_eq!(d.movers["m"].object.as_deref(), Some("DrugStillA01"));
    }

    #[test]
    fn strings_resolve_with_msn_prefix_and_format() {
        let mut b = vec![0xFF, 0xFE];
        for u in "BINTEXT\r\n\r\nMSN_LC01_OBJECTIVE=Labs Left: %s\r\nMSN_LC01_START=Go to the <red>labs</red>.\r\n".encode_utf16() {
            b.extend_from_slice(&u.to_le_bytes());
        }
        let s = Strings::parse(&b);
        assert_eq!(s.format("lc01_objective", &["2".into()]), "Labs Left: 2");
        assert_eq!(s.format("lc01_start", &[]), "Go to the labs.");
        assert_eq!(s.format("nope", &[]), "nope");
    }

    #[test]
    fn variant_chunk_names() {
        assert!(is_variant_chunk("sr_chunk13_LC1"));
        assert!(is_variant_chunk("sr_chunk16_DL"));
        assert!(is_variant_chunk("sr_chunk02_church"));
        assert!(!is_variant_chunk("sr_chunk13"));
        assert!(!is_variant_chunk("sr_chunk04b"));
        assert!(!is_variant_chunk("sr_chunk13_al"));
        assert!(!is_variant_chunk("mission_start"));
    }
}
