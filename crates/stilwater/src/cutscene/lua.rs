// SPDX-License-Identifier: Apache-2.0
//! The generated per-cutscene Lua ("One Button Export"): `cutscene_main`
//! starts `thread_new_cutscene_shot("shotN", N)`, and each `shotN()` teleports
//! actors to slate-local positions and starts their numbered clips. We do not
//! run it; the calls are read into a [`ShotPlan`] per shot.

use glam::Vec3;

#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    /// Actor, slate-local game position, slate.
    Teleport(String, Vec3, String),
    /// Actor, clip name (without extension).
    Action(String, String),
    FadeIn(f32),
    FadeOut(f32),
    Audio(String, String),
    Slate(String),
    Letterbox(bool),
    /// cutscene10: character_hide / character_show (actor).
    Hide(String),
    Show(String),
    /// cutscene10: set_time_of_day(h, m) -> hours.
    TimeOfDay(f32),
    /// s13-cs_lc01: scene Lua explicitly enables/disables the level light
    /// pool; preserve this state for the app/world renderer to apply.
    LevelLights(bool),
    /// cutscene10: set_far_clip(metres).
    FarClip(f32),
    /// cutscene10: inv_item_equip(item, actor).
    Equip(String, String),
    /// scene12: delay(seconds) inside a shot thread: later calls happen that much later.
    Delay(f32),
    /// s11-lights: names and desired state from `light_set_lights`.
    LightSet(Vec<String>, bool),
    /// Anything else (name, raw arguments) - logged, ignored.
    Other(String, String),
}

// s13-cs_lc01: `Teleport` retains its slate argument and `Slate` retains
// select_slate; def.rs consumes both at the corresponding shot boundary.

#[derive(Clone, Debug, Default)]
pub struct ShotPlan {
    /// 0-based shot index.
    pub index: usize,
    pub calls: Vec<Call>,
}

#[derive(Clone, Debug, Default)]
pub struct LuaPlan {
    pub shots: Vec<ShotPlan>,
    pub chunks: Vec<String>,
    pub end_calls: Vec<Call>,
    /// actseq112: every other function body (scripted_eventN threads started by thread_new in a shot).
    pub funcs: Vec<(String, Vec<Call>)>,
}

fn args(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut q = false;
    for c in raw.chars() {
        match c {
            '"' => q = !q,
            ',' if !q => out.push(std::mem::take(&mut cur).trim().to_owned()),
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_owned());
    }
    out
}

fn num(s: Option<&String>) -> f32 {
    s.and_then(|s| s.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(0.0)
}

fn call(name: &str, raw: &str) -> Call {
    let a = args(raw);
    let s = |i: usize| a.get(i).cloned().unwrap_or_default();
    match name {
        "light_set_lights" => {
            let names = raw.split('"').enumerate().filter_map(|(i, s)| (i % 2 == 1).then_some(s.to_owned())).collect();
            let enabled = raw.rsplit(',').next().map(|s| s.trim().eq_ignore_ascii_case("true")).unwrap_or(false);
            Call::LightSet(names, enabled)
        }
        "teleport_to_slate_pos" => Call::Teleport(s(0), Vec3::new(num(a.get(1)), num(a.get(2)), num(a.get(3))), s(4)),
        "play_custom_action_do" => Call::Action(s(0), s(1)),
        "fade_in" => Call::FadeIn(num(a.first()).max(0.0)),
        "fade_out" => Call::FadeOut(num(a.first()).max(0.0)),
        "delay" => Call::Delay(num(a.first()).max(0.0)), // scene12
        "audio_play" => Call::Audio(s(0), s(1)),
        "select_slate" => Call::Slate(s(0)),
        "letterbox_fade_in" => Call::Letterbox(true),
        "letterbox_fade_out" => Call::Letterbox(false),
        "character_hide" => Call::Hide(s(0)),
        "character_show" => Call::Show(s(0)),
        "set_time_of_day" => Call::TimeOfDay(num(a.first()) + num(a.get(1)) / 60.0),
        "set_level_lights" | "time_of_day_lights_enable" => Call::LevelLights(
            a.first().map(|s| s.trim().eq_ignore_ascii_case("true")).unwrap_or(true),
        ),
        "set_far_clip" => Call::FarClip(num(a.first())),
        "inv_item_equip" => Call::Equip(s(0), s(1)),
        "set_human_cutscene_weapon" if super::csp112_on() => Call::Equip(s(0), s(1)), // csp112
        _ => Call::Other(name.to_owned(), raw.to_owned()),
    }
}

/// Calls `name(args)` on one line (comments stripped).
fn line_calls(line: &str) -> Vec<(String, String)> {
    let line = line.split("--").next().unwrap_or("");
    let mut out = Vec::new();
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_alphabetic() || b[i] == b'_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let name = &line[s..i];
            if i < b.len() && b[i] == b'(' {
                let mut depth = 0;
                let mut q = false;
                let a0 = i + 1;
                while i < b.len() {
                    match b[i] {
                        b'"' => q = !q,
                        b'(' if !q => depth += 1,
                        b')' if !q => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    i += 1;
                }
                let a1 = i.min(line.len());
                if name != "function" {
                    out.push((name.to_owned(), line[a0.min(a1)..a1].to_owned()));
                }
            }
        }
        i += 1;
    }
    out
}

pub fn parse(src: &str) -> LuaPlan {
    let mut plan = LuaPlan::default();
    // shot function name -> index
    let mut shot_fn: Vec<(String, usize)> = Vec::new();
    let mut bodies: Vec<(String, Vec<(String, String)>)> = Vec::new();
    let mut cur: Option<(String, Vec<(String, String)>)> = None;
    let mut tables: Vec<(String, String)> = Vec::new(); // cutscene11
    for line in src.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("function ") {
            if let Some(c) = cur.take() {
                bodies.push(c);
            }
            let name = rest.split('(').next().unwrap_or("").trim().to_owned();
            cur = Some((name, Vec::new()));
            continue;
        }
        if t == "end" {
            if let Some(c) = cur.take() {
                bodies.push(c);
            }
            continue;
        }
        // cutscene11: `local x = {"a", "b"}` tables feed light_set_lights(x, n, on).
        if let Some(rest) = t.strip_prefix("local ")
            && let Some((var, val)) = rest.split_once('=')
            && val.trim_start().starts_with('{')
        {
            tables.push((var.trim().to_owned(), val.trim().to_owned()));
            continue;
        }
        if let Some((_, calls)) = cur.as_mut() {
            for (n, raw) in line_calls(t) {
                let first = raw.split(',').next().unwrap_or("").trim().to_owned();
                let raw = match tables.iter().rev().find(|(v, _)| *v == first) {
                    Some((_, tbl)) if n == "light_set_lights" => format!("{tbl}{}", &raw[raw.find(',').unwrap_or(raw.len())..]),
                    _ => raw,
                };
                calls.push((n, raw));
            }
        }
    }
    if let Some(c) = cur.take() {
        bodies.push(c);
    }
    for (f, calls) in &bodies {
        if f == "cutscene_main" {
            for (n, a) in calls {
                let a = args(a);
                if n == "thread_new_cutscene_shot" {
                    if let (Some(fname), Some(i)) = (a.first(), a.get(1).and_then(|s| s.parse::<usize>().ok())) {
                        shot_fn.push((fname.clone(), i.saturating_sub(1)));
                    }
                } else if matches!(n.as_str(), "load_chunk" | "load_chunks") {
                    // s13-cs_lc01: both forms occur in shipped scene Lua. The
                    // second form is used for an interior/variant pair; keep
                    // every non-empty argument so the caller can request the
                    // complete authored chunk set.
                    plan.chunks.extend(a.into_iter().filter(|c| !c.is_empty() && !c.eq_ignore_ascii_case("true") && !c.eq_ignore_ascii_case("false"))); // scene14: load_chunk(name, true) flag is not a chunk
                }
            }
        }
    }
    for (fname, index) in shot_fn {
        // cine119 #42: Lua keeps the LAST definition of a function name. tss_intro.lua defines shot9() twice (an empty one,
        // then the real one with the shot 9 light set + 6 actor clips); taking the first froze the VK/WR group for 1.3 s
        // (38.07-39.40) and dropped the shot's light set. VERIFIED research/interiors/lua/tss_intro.lua; the only cutscene
        // Lua with a duplicate shot function there. STILWATER_LUADUP119=0 = old (first definition).
        let last = super::cine119::luadup_on();
        let pick = |f: &&(String, Vec<(String, String)>)| f.0 == fname;
        let found = if last { bodies.iter().rev().find(pick) } else { bodies.iter().find(pick) };
        let calls = found.map(|(_, c)| c.iter().map(|(n, a)| call(n, a)).collect()).unwrap_or_default();
        plan.shots.push(ShotPlan { index, calls });
    }
    plan.shots.sort_by_key(|s| s.index);
    if let Some((_, c)) = bodies.iter().find(|(f, _)| f == "cutscene_end") {
        plan.end_calls = c.iter().map(|(n, a)| call(n, a)).collect();
    }
    // actseq112: thread bodies for def.rs (scripted_eventN play_action_sequence)
    plan.funcs = bodies.iter().filter(|(f, _)| f.starts_with("scripted_event")).map(|(f, c)| (f.clone(), c.iter().map(|(n, a)| call(n, a)).collect())).collect();
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_generated_shape() {
        let src = "function cutscene_main()\n\tload_chunk(\"sr_chunk02_church\", true )\n\tthread_new_cutscene_shot(\"shot1\", 1)\n\tthread_new_cutscene_shot(\"shot2\", 2)\nend\n\nfunction shot1()\n\tselect_slate(\"s\")\n\tfade_in(0.5)\n\tteleport_to_slate_pos(\"CS_dex\", -1.33242, 0.0, -1.88947, \"s\")\n\tplay_custom_action_do(\"CS_dex\", \"lc01_scene01_dex_1\")\nend\nfunction shot2()\n\tfade_out(0.5)\nend\n";
        let p = parse(src);
        assert_eq!(p.chunks, vec!["sr_chunk02_church".to_string()]);
        assert_eq!(p.shots.len(), 2);
        assert_eq!(p.shots[0].calls[1], Call::FadeIn(0.5));
        assert!(matches!(&p.shots[0].calls[2], Call::Teleport(a, v, _) if a == "CS_dex" && (v.x + 1.33242).abs() < 1e-4));
        assert_eq!(p.shots[0].calls[3], Call::Action("CS_dex".into(), "lc01_scene01_dex_1".into()));
        assert_eq!(p.shots[1].calls[0], Call::FadeOut(0.5));
    }

    #[test]
    fn retains_slate_on_teleport_and_selection() {
        let p = parse("function cutscene_main()\nthread_new_cutscene_shot(\"shot1\", 1)\nend\nfunction shot1()\nselect_slate(\"row\")\nteleport_to_slate_pos(\"CS_car\", 1, 2, 3, \"row\")\nend\n");
        assert!(matches!(&p.shots[0].calls[0], Call::Slate(s) if s == "row"));
        assert!(matches!(&p.shots[0].calls[1], Call::Teleport(a, p, s) if a == "CS_car" && *p == Vec3::new(1.0, 2.0, 3.0) && s == "row"));
    }

    #[test]
    fn preserves_interior_chunk_variants() {
        let p = parse(
            "function cutscene_main()\nload_chunks(\"sr_chunk02_church\", \"sr_chunk04b\")\nend\n",
        );
        assert_eq!(p.chunks, ["sr_chunk02_church", "sr_chunk04b"]);
    }
}
