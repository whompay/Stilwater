// SPDX-License-Identifier: Apache-2.0
//! dev144 (#150): Mission creator v1. OFF by default: nothing here runs unless the USER presses M in director
//! mode (F10) or sets STILWATER_CM144=<file>. The custom mission is turned into a RETAIL-FORMAT mission that
//! the normal story-mission code runs unchanged: a generated `cm144.lua` (retail natives only: mission_add,
//! group_create, on_death, on_trigger, trigger_enable, objective_text, mission_end_success, ...), a generated
//! `cm144.cts` (navpoints, sphere trigger, human + group in the retail .cts text layout) and two string-table
//! lines. [`wrap`] serves them to `Mission::new("cm144")` in front of the packfiles; any other mission name
//! gets the packfile source unchanged.
//!
//! File format (plain text, `key = value`, `#` comments; positions are ENGINE coordinates, the same numbers
//! as the P-key log / --pos; facing in degrees). See docs/agent_notes/dev144.md for the USER guide.
//!   title = Kill the dealer
//!   objective = kill            (kill | goto)
//!   start = 400.0 -4.0 372.0 0  (x y z facing: the mission start marker)
//!   actor = 410.0 -4.0 380.0 0  (kill: the target; goto: optional extra NPC standing there)
//!   actor_type = LC_X_M_Killa1-01
//!   goal = 420.0 -4.0 390.0     (goto: the point to reach)
//!   goal_radius = 4
//!   text = Kill the dealer.     (objective line on the HUD)
//!   cash = 500
//!   respect = 100
use glam::Vec3;
use std::sync::Mutex;

pub const ID: &str = "cm144";
/// Key 8 cycles these retail character types (any other retail type works in the file).
pub const ACTOR_TYPES: [&str; 6] = ["LC_X_M_Killa1-01", "LC_X_M_Thug1-01", "TS_X_M_Thug2-01", "WR_X_M_Thug1-01", "VK_X_M_Killa1-02", "WR_X_F_Thug1-01"];

#[derive(Clone, Debug, PartialEq)]
pub struct Custom {
    pub title: String,
    pub kill: bool,
    pub start: Option<(Vec3, f32)>,
    pub actor: Option<(Vec3, f32)>,
    pub actor_type: String,
    pub goal: Option<Vec3>,
    pub goal_radius: f32,
    pub text: String,
    pub cash: i64,
    pub respect: i64,
}

impl Default for Custom {
    fn default() -> Self {
        Self { title: "Custom mission".into(), kill: true, start: None, actor: None, actor_type: "LC_X_M_Killa1-01".into(), goal: None, goal_radius: 4.0, text: String::new(), cash: 500, respect: 100 }
    }
}

fn v3(s: &str) -> Option<(Vec3, f32)> {
    let n: Vec<f32> = s.split_whitespace().filter_map(|x| x.trim_matches(',').parse().ok()).collect();
    (n.len() >= 3).then(|| (Vec3::new(n[0], n[1], n[2]), n.get(3).copied().unwrap_or(0.0)))
}

impl Custom {
    pub fn parse(text: &str) -> anyhow::Result<Self> {
        let mut c = Custom::default();
        for (i, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() { continue; }
            let Some((k, v)) = line.split_once('=') else { anyhow::bail!("line {}: expected key = value", i + 1) };
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            match k.as_str() {
                "title" => c.title = v.to_string(),
                "objective" => c.kill = match v.to_ascii_lowercase().as_str() { "kill" => true, "goto" | "go to" => false, o => anyhow::bail!("line {}: objective {o:?} (kill | goto)", i + 1) },
                "start" => c.start = Some(v3(v).ok_or_else(|| anyhow::anyhow!("line {}: start = x y z [facing]", i + 1))?),
                "actor" => c.actor = Some(v3(v).ok_or_else(|| anyhow::anyhow!("line {}: actor = x y z [facing]", i + 1))?),
                "actor_type" => c.actor_type = v.to_string(),
                "goal" => c.goal = Some(v3(v).ok_or_else(|| anyhow::anyhow!("line {}: goal = x y z", i + 1))?.0),
                "goal_radius" => c.goal_radius = v.parse().unwrap_or(4.0),
                "text" => c.text = v.to_string(),
                "cash" => c.cash = v.parse().unwrap_or(0),
                "respect" => c.respect = v.parse().unwrap_or(0),
                _ => log::warn!("cm144: line {}: unknown key {k}", i + 1),
            }
        }
        c.check()?;
        Ok(c)
    }

    pub fn check(&self) -> anyhow::Result<()> {
        if self.start.is_none() { anyhow::bail!("no start marker (key 1)"); }
        if self.kill && self.actor.is_none() { anyhow::bail!("objective kill needs an actor (key 2)"); }
        if !self.kill && self.goal.is_none() { anyhow::bail!("objective goto needs a goal point (key 3)"); }
        Ok(())
    }

    pub fn to_text(&self) -> String {
        let p = |v: Vec3, f: Option<f32>| match f { Some(f) => format!("{:.2} {:.2} {:.2} {:.0}", v.x, v.y, v.z, f), None => format!("{:.2} {:.2} {:.2}", v.x, v.y, v.z) };
        let mut s = String::from("# stilwater custom mission v1 (dev144 mission creator). Engine coordinates, facing in degrees.\n");
        s += &format!("title = {}\nobjective = {}\n", self.title, if self.kill { "kill" } else { "goto" });
        if let Some((v, f)) = self.start { s += &format!("start = {}\n", p(v, Some(f))); }
        if let Some((v, f)) = self.actor { s += &format!("actor = {}\n", p(v, Some(f))); }
        s += &format!("actor_type = {}\n", self.actor_type);
        if let Some(v) = self.goal { s += &format!("goal = {}\n", p(v, None)); }
        s += &format!("goal_radius = {}\ntext = {}\ncash = {}\nrespect = {}\n", self.goal_radius, self.objective_text(), self.cash, self.respect);
        s
    }

    pub fn objective_text(&self) -> String {
        if !self.text.trim().is_empty() { return self.text.trim().to_string(); }
        if self.kill { "Kill the target.".into() } else { "Go to the marked location.".into() }
    }

    /// Retail-layout .cts text (game space = engine X mirrored, orient = -engine yaw).
    pub fn cts(&self) -> String {
        let nav = |name: &str, v: Vec3, deg: f32| {
            let g = crate::mission::defs::engine_to_game(v);
            format!("$Navpoint:\t\"{name}\"\r\n$Type:\t\"ground\"\r\n$Pos:\t<{:.3} {:.3} {:.3}>\r\n$Orient:\t[{:.4}]\r\n\r\n", g.x, g.y, g.z, -deg.to_radians())
        };
        let mut s = String::from("#Navpoints\r\n");
        if let Some((v, f)) = self.start { s += &nav(&format!("{ID}_start_nav"), v, f); }
        if let Some((v, f)) = self.actor { s += &nav(&format!("{ID}_target_nav"), v, f); }
        if let Some(v) = self.goal { s += &nav(&format!("{ID}_goal_nav"), v, 0.0); }
        if !self.kill && self.goal.is_some() {
            s += &format!("#Triggers\r\n$Trigger:\t\"{ID}_goal\"\r\n$Trigger type:\t\"sphere\"\r\n$Start nav:\t\"{ID}_goal_nav\"\r\n+Disabled\r\n$Sphere radius:\t{:.1}\r\n\r\n", self.goal_radius.max(1.0));
        }
        if self.actor.is_some() {
            s += &format!("#Humans\r\n$Human:\t\"{ID}_target\"\r\n$Char type:\t\"{}\"\r\n$Start nav:\t\"{ID}_target_nav\"\r\n", self.actor_type);
            if self.kill { s += "+Team:\t\"Los Carnales\"\r\n+AttackPlayerOnSight\r\n"; }
            s += &format!("+Group:\t\"{ID}_group\"\r\n\r\n#Groups\r\n$Group:\t\"{ID}_group\"\r\n\r\n");
        }
        s += "#End\r\n";
        s
    }

    /// The mission script: retail natives / ug_lib wrappers only.
    pub fn lua(&self) -> String {
        let mut s = format!("-- dev144 generated custom mission: {}\r\n", self.title.replace(['\r', '\n'], " "));
        s += &format!("function {ID}_init()\r\n\tmission_add(\"{ID}\", \"{ID}_unlock\", \"{ID}_cleanup\", \"{ID}_start_nav\", \"{ID}_start\", LC_MISSION_START_ICON, {}, {}, 0, \"{ID}_success\")\r\nend\r\n", self.cash, self.respect);
        s += &format!("function {ID}_unlock()\r\nend\r\nfunction {ID}_success()\r\nend\r\nfunction {ID}_cleanup()\r\n\tobjective_text_clear()\r\nend\r\n");
        s += &format!("function {ID}_start()\r\n");
        if self.actor.is_some() { s += &format!("\tgroup_create(\"{ID}_group\", true)\r\n"); }
        if self.kill {
            s += &format!("\tadd_marker_npc(\"{ID}_target\", MINIMAP_ICON_KILL, INGAME_EFFECT_KILL)\r\n\ton_death(\"{ID}_done\", \"{ID}_target\")\r\n");
        } else {
            s += &format!("\ton_trigger(\"{ID}_done\", \"{ID}_goal\")\r\n\ttrigger_enable(\"{ID}_goal\")\r\n\tingame_effect_add_trigger(\"{ID}_goal\", INGAME_EFFECT_LOCATION)\r\n\tminimap_icon_add_trigger(\"{ID}_goal\", MINIMAP_ICON_LOCATION)\r\n");
        }
        s += &format!("\tobjective_text(\"{ID}_obj\")\r\nend\r\n");
        s += &format!("function {ID}_done()\r\n\tobjective_text_clear()\r\n\tmission_end_success(\"{ID}\")\r\nend\r\n");
        s
    }

    fn strings(&self) -> Vec<(String, String)> {
        vec![(format!("{ID}_obj"), self.objective_text()), (format!("MSN_{ID}_DISPLAY_NAME"), self.title.clone())]
    }
}

/// The custom mission served by [`wrap`] (None = no custom mission registered).
static ACTIVE: Mutex<Option<Custom>> = Mutex::new(None);
/// The draft the director keys 1-4 edit.
static DRAFT: Mutex<Option<Custom>> = Mutex::new(None);

pub fn register(c: Custom) { log::info!("cm144: registered custom mission {:?} ({})", c.title, if c.kill { "kill" } else { "goto" }); *ACTIVE.lock().unwrap_or_else(|e| e.into_inner()) = Some(c); }

/// Mission::new hook: for `cm144` with a registered custom mission, serve the generated files in front of the
/// packfiles; every other mission (and cm144 without a registration) gets `src` back unchanged.
pub fn wrap(name: &str, src: crate::mission::script::Source) -> crate::mission::script::Source {
    if !name.eq_ignore_ascii_case(ID) { return src; }
    let Some(c) = ACTIVE.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return src };
    let (lua, cts, strings) = (c.lua().into_bytes(), c.cts().into_bytes(), c.strings());
    log::info!("cm144: serving generated {ID}.lua ({} B) + {ID}.cts ({} B)", lua.len(), cts.len());
    std::rc::Rc::new(move |n: &str| {
        if n.eq_ignore_ascii_case(&format!("{ID}.lua")) { return Some(lua.clone()); }
        if n.eq_ignore_ascii_case(&format!("{ID}.cts")) { return Some(cts.clone()); }
        if n.eq_ignore_ascii_case("US_Strings.txt") {
            let b = src(n).unwrap_or_default();
            let mut text = if b.len() >= 2 && b[0] == 0xFF && b[1] == 0xFE {
                String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
            } else { b.iter().map(|&x| x as char).collect() };
            for (k, v) in &strings { text.push_str(&format!("\r\n{k}={v}")); }
            text.push_str("\r\n");
            let mut out = vec![0xFF, 0xFE];
            for u in text.encode_utf16() { out.extend_from_slice(&u.to_le_bytes()); }
            return Some(out);
        }
        src(n)
    })
}

/// Folder for custom mission files: `custom_missions` next to the exe.
pub fn dir() -> std::path::PathBuf {
    std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("custom_missions"))).unwrap_or_else(|| "custom_missions".into())
}
pub fn default_file() -> std::path::PathBuf { dir().join(format!("{ID}.txt")) }

pub fn load_file(path: &std::path::Path) -> anyhow::Result<Custom> {
    let t = std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    Custom::parse(&t)
}

// ---- director keys (1-7 while M is on) ---------------------------------------------------------------

fn draft<R>(f: impl FnOnce(&mut Custom) -> R) -> R {
    let mut g = DRAFT.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() { *g = Some(load_file(&default_file()).unwrap_or_default()); }
    f(g.as_mut().unwrap())
}

/// 1 start marker, 2 actor, 3 goal at `at` (crosshair point, facing = camera heading in degrees);
/// 4 toggles kill / goto; 5 saves. Returns the message for the overlay. 6 / 7 (load + play) run in app/dir144.rs.
pub fn edit(key: u8, at: Option<Vec3>, facing_deg: f32) -> String {
    match key {
        1 | 2 | 3 => {
            let Some(p) = at else { return "nothing under the crosshair (aim at the ground)".into() };
            draft(|c| match key {
                1 => { c.start = Some((p, facing_deg)); format!("start marker at {:.1} {:.1} {:.1}", p.x, p.y, p.z) }
                2 => { c.actor = Some((p, facing_deg + 180.0)); format!("actor ({}) at {:.1} {:.1} {:.1}", c.actor_type, p.x, p.y, p.z) }
                _ => { c.goal = Some(p); format!("goal point at {:.1} {:.1} {:.1}", p.x, p.y, p.z) }
            })
        }
        8 => draft(|c| {
            let i = ACTOR_TYPES.iter().position(|t| t.eq_ignore_ascii_case(&c.actor_type)).map_or(0, |i| (i + 1) % ACTOR_TYPES.len());
            c.actor_type = ACTOR_TYPES[i].to_string();
            format!("actor type {}", c.actor_type)
        }),
        4 => draft(|c| { c.kill = !c.kill; c.text.clear(); format!("objective: {}", if c.kill { "KILL the actor" } else { "GO TO the goal point" }) }),
        5 => draft(|c| match c.check() {
            Err(e) => format!("not saved: {e}"),
            Ok(()) => {
                let path = default_file();
                let r = std::fs::create_dir_all(dir()).and_then(|_| std::fs::write(&path, c.to_text()));
                match r { Ok(()) => format!("saved {}", path.display()), Err(e) => format!("save failed {}: {e}", path.display()) }
            }
        }),
        _ => String::new(),
    }
}

/// The draft for 6 / 7: the saved file if there is one, else the current draft (must be complete).
pub fn for_play() -> anyhow::Result<Custom> {
    match load_file(&default_file()) {
        Ok(c) => { *DRAFT.lock().unwrap_or_else(|e| e.into_inner()) = Some(c.clone()); Ok(c) }
        Err(e) => {
            let d = DRAFT.lock().unwrap_or_else(|e| e.into_inner()).clone();
            match d { Some(c) => { c.check()?; Ok(c) } None => Err(e) }
        }
    }
}

pub fn overlay_lines() -> Vec<String> {
    let c = DRAFT.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default();
    let p = |v: Option<Vec3>| v.map_or("-".to_string(), |v| format!("{:.0} {:.0} {:.0}", v.x, v.y, v.z));
    vec![
        "MISSION CREATOR  1 start marker  2 actor  3 goal point  4 kill/goto".into(),
        "5 save   6 play now   7 load (walk into the start marker)   8 actor type".into(),
        format!("objective {}   start {}", if c.kill { "KILL the actor" } else { "GO TO the goal" }, p(c.start.map(|s| s.0))),
        format!("actor {} ({})   goal {}", p(c.actor.map(|s| s.0)), c.actor_type, p(c.goal)),
        format!("file custom_missions/{ID}.txt next to the exe"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mission::script::Outcome;

    fn sample(kill: bool) -> Custom {
        // church yard (tss01 start area), engine space
        Custom { title: "Test".into(), kill, start: Some((Vec3::new(400.0, -4.0, 372.0), 0.0)), actor: Some((Vec3::new(410.0, -4.0, 380.0), 0.0)),
                 goal: Some(Vec3::new(420.0, -4.0, 390.0)), ..Default::default() }
    }

    #[test]
    fn cm144_text_round_trip() {
        for k in [true, false] {
            let c = sample(k);
            let back = Custom::parse(&c.to_text()).unwrap();
            assert_eq!(back.kill, k);
            assert!((back.start.unwrap().0 - c.start.unwrap().0).length() < 0.01);
            assert!((back.goal.unwrap() - c.goal.unwrap()).length() < 0.01);
        }
        assert!(Custom::parse("objective = kill\n").is_err());
    }

    #[test]
    fn cm144_cts_parses() {
        let mut d = crate::mission::defs::MissionDefs::default();
        d.add_cts(sample(false).cts().as_bytes()).unwrap();
        assert!((d.nav("cm144_start_nav").unwrap().pos - Vec3::new(400.0, -4.0, 372.0)).length() < 0.01);
        assert!(d.trigger("cm144_goal").is_some());
        assert_eq!(d.group_members("cm144_group").len(), 1);
    }

    /// End to end on the real packfiles (ug_lib.lua + mission_global.lua) against the headless fake world.
    #[test]
    fn cm144_runs_to_success_headless() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { eprintln!("SR1_PACKFILES not set: skipped"); return };
        let p = std::sync::Arc::new(sr_formats::vpp::PackSet::open_dir(&dir).unwrap());
        for kill in [true, false] {
            register(sample(kill));
            let base: crate::mission::script::Source = std::rc::Rc::new({ let p = p.clone(); move |n: &str| p.read(n).ok() });
            let src = wrap(ID, base);
            let rep = crate::mission::headless::run(src, ID, 300.0).expect("run");
            for l in &rep.texts { println!("cm144 kill={kill} text {l}"); }
            for l in rep.trace.iter().take(60) { println!("cm144 kill={kill} trace {l}"); }
            println!("cm144 kill={kill} stubbed {:?}", rep.stubbed);
            println!("cm144 kill={kill} errors {:?}", rep.errors);
            println!("cm144 kill={kill} outcome {:?} after {:.1}s kills {}", rep.outcome, rep.seconds, rep.kills);
            assert!(rep.errors.is_empty(), "script errors: {:?}", rep.errors);
            assert_eq!(rep.outcome, Some(Outcome::Success));
            assert!(rep.texts.iter().any(|t| t.contains(&sample(kill).objective_text())), "objective text shown");
        }
    }
}
