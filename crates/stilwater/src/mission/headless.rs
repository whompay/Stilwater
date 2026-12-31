// SPDX-License-Identifier: Apache-2.0
//! Headless mission run against a fake world: a scripted player walks to the
//! waypoint, into every enabled trigger near it and to the in-world kill
//! markers, "shoots" the NPCs there and destroys the equipment. Used by the
//! unit test and by `stilwater --mission-headless lc01` (prints the trace).

use super::defs::{MissionDefs, Strings};
use super::script::{Command, MissionScript, Outcome, Source};
use glam::Vec3;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Result of [`run`].
#[derive(Debug, Default)]
pub struct Report {
    pub outcome: Option<Outcome>,
    pub seconds: f32,
    pub trace: Vec<String>,
    /// Objective / help texts as shown (resolved through the string table).
    pub texts: Vec<String>,
    pub commands: Vec<String>,
    pub errors: Vec<String>,
    pub stubbed: Vec<String>,
    pub movers_destroyed: Vec<String>,
    pub kills: usize,
}

struct FakeActor {
    pos: Vec3,
    goal: Option<(Vec3, f32)>,
    alive: bool,
}

/// Mission data + script for `mission` from a source provider.
pub fn load(source: Source, mission: &str) -> anyhow::Result<(MissionScript, Strings)> {
    let mut defs = MissionDefs::default();
    for f in ["mission_start.cts", &format!("{mission}.cts")] {
        match source(f) {
            Some(b) => defs.add_cts(&b)?,
            None => anyhow::bail!("{f} not found"),
        }
    }
    let strings = source("US_Strings.txt").map(|b| Strings::parse(&b)).unwrap_or_default();
    let script = MissionScript::load(source, Rc::new(defs), mission)?;
    Ok((script, strings))
}

/// Run `mission` for at most `max_seconds` of simulated time at 30 Hz.
pub fn run(source: Source, mission: &str, max_seconds: f32) -> anyhow::Result<Report> {
    let (mut script, strings) = load(source, mission)?;
    let defs = script.defs();
    let mut rep = Report::default();
    let start = defs.nav(&script.info.start_nav).map(|n| n.pos).unwrap_or_default();
    let mut player = start;
    let mut actors: HashMap<String, FakeActor> = HashMap::new();
    let mut visited: HashSet<String> = HashSet::new();
    let mut last_texts = (String::new(), String::new());
    script.set_player(player, false);
    script.start();
    // s15-tss01_fail: mirror the exe's CTS-group bootstrap in the fake world.
    if mission.eq_ignore_ascii_case("tss01") {
        script.bootstrap_group("tss01_fighters");
    }
    // mission21: fake notoriety (team -> level, seconds at that level), party, purchases.
    let mut noto: HashMap<String, (u8, f32)> = HashMap::new();
    let mut followers: HashSet<String> = HashSet::new();
    let dt = 1.0 / 30.0;
    let mut t = 0.0f32;
    // mission33: the fake player takes a car when the script polls for one (the marked mission car if any).
    let (mut polls, mut poll_t, mut car): (u64, f32, Option<String>) = (0, 0.0, None);
    while t < max_seconds {
        t += dt;
        poll_t += dt;
        if poll_t > 1.0 {
            poll_t = 0.0;
            let p = script.call_count("is_player_in_vehicle") + script.call_count("get_char_in_vehicle");
            if p.saturating_sub(polls) > 10 && car.is_none() {
                let v = script.view();
                let name = v.veh_markers.first().map(|m| { player = m.1; m.0.clone() }).unwrap_or_else(|| "#any#".into());
                rep.texts.push(format!("{t:6.1}s mission33: fake player gets into {name}"));
                if name == "#any#" { script.set_player_in_vehicle(true); } else { script.report_vehicle_enter(&name, "#PLAYER#"); }
                car = Some(name);
            }
            polls = p;
        }
        if let Some(c) = car.as_ref().filter(|c| *c != "#any#") { script.report_vehicle_pos(c, player); script.report_vehicle_speed(c, 30.0); script.report_vehicle_speed("#PLAYER#", 30.0); } // mission34: fake fast driving
        // Apply commands.
        for c in script.take_commands() {
            rep.commands.push(format!("{c:?}"));
            match c {
                Command::SpawnGroup(g) => {
                    for h in defs.group_members(&g) {
                        let pos = defs.nav(&h.start_nav).map(|n| n.pos).unwrap_or_default();
                        actors.insert(h.name.to_ascii_lowercase(), FakeActor { pos, goal: None, alive: true });
                    }
                }
                Command::DestroyGroup(g) => {
                    for h in defs.group_members(&g) {
                        actors.remove(&h.name.to_ascii_lowercase());
                    }
                }
                Command::TeleportPlayer { pos, .. } => player = pos,
                Command::TeleportActor { actor, pos, .. } => {
                    if let Some(a) = actors.get_mut(&actor.to_ascii_lowercase()) {
                        a.pos = pos;
                    }
                }
                Command::MoveTo { actor, target, speed, .. } => {
                    if let Some(a) = actors.get_mut(&actor.to_ascii_lowercase()) {
                        a.goal = Some((target, 1.4 * speed.max(0.5)));
                    }
                }
                // mission21: retail decay: a raised gang level drops one level per NOTORIETY_STEP seconds.
                Command::NotorietyMin { team, level } => {
                    let e = noto.entry(team.to_ascii_lowercase()).or_insert((0, 0.0));
                    if e.0 < level {
                        *e = (level, 0.0);
                    }
                }
                Command::NotorietyReset { team } => {
                    noto.remove(&team.to_ascii_lowercase());
                }
                Command::PartyAdd(n) => {
                    followers.insert(n.to_ascii_lowercase());
                }
                Command::PartyDismiss(n) => {
                    followers.remove(&n.to_ascii_lowercase());
                }
                _ => {}
            }
        }
        // NPCs walk.
        for a in actors.values_mut().filter(|a| a.alive) {
            if let Some((g, v)) = a.goal {
                let d = Vec3::new(g.x - a.pos.x, 0.0, g.z - a.pos.z);
                let step = v * dt;
                if d.length() <= step {
                    a.pos = Vec3::new(g.x, a.pos.y, g.z);
                    a.goal = None;
                } else {
                    a.pos += d.normalize() * step;
                }
            }
        }
        // The player: wait out the cutscene, then go to the next point.
        let view = script.view();
        if view.cutscene.is_none() && view.outcome.is_none() {
            // play16: an `add_marker_npc` kill target (tss01 waves) comes first: walk up and punch it out.
            let marked = view.npc_markers.iter().min_by(|a, b| {
                (a.1 - player).length().partial_cmp(&(b.1 - player).length()).unwrap_or(std::cmp::Ordering::Equal)
            });
            if let Some((name, _)) = marked {
                let ap = actors.get(name).map(|a| a.pos).unwrap_or(player);
                let d = ap - player;
                let step = 6.0 * dt;
                if d.length() <= 1.2 {
                    if let Some(a) = actors.get_mut(name).filter(|a| a.alive) {
                        a.alive = false;
                        rep.kills += 1;
                    }
                } else {
                    player += d.normalize() * step;
                }
            }
            let target = if marked.is_some() { None } else { next_target(&script, &defs, player, &mut visited) };
            if let Some(target) = target {
                let d = target - player;
                let step = 8.0 * dt;
                player = if d.length() <= step { target } else { player + d.normalize() * step };
            }
            // At a kill marker: shoot everyone near, destroy the equipment.
            for (nav, pos) in &view.ingame {
                if (player - *pos).length() < 3.0 {
                    for (_, a) in actors.iter_mut().filter(|(n, a)| a.alive && (a.pos - player).length() < 60.0 && !followers.contains(&n.to_ascii_lowercase())) { // front22: never shoot party members (tss01a Troy -> lc07_fail_troy)
                        a.alive = false;
                        rep.kills += 1;
                    }
                    for m in script.live_movers() {
                        if super::equipment_nav(&m).eq_ignore_ascii_case(nav) {
                            rep.movers_destroyed.push(m.clone());
                            script.mover_destroyed(&m);
                        }
                    }
                }
            }
        }
        // mission21: notoriety decay, followers at the player, a gun bought at an open gun store.
        for (team, e) in noto.iter_mut() {
            e.1 += dt;
            if e.0 > 0 && e.1 > NOTORIETY_STEP {
                *e = (e.0 - 1, 0.0);
            }
            script.set_notoriety(team, e.0);
        }
        for f in &followers {
            if let Some(a) = actors.get_mut(f) {
                a.pos = player + Vec3::new(1.5, 0.0, 0.0);
            }
        }
        for (n, tr) in &defs.triggers {
            if n.contains("gun_store") && script.trigger_enabled(n) && defs.trigger_center(tr).is_some_and(|c| (c - player).length() < 25.0) {
                script.set_inventory_item("glock", true);
            }
        }
        script.set_player(player, false);
        for (n, a) in &actors {
            script.report_actor(n, a.pos, a.alive);
        }
        script.tick(dt);
        let view = script.view();
        let obj = view.objective.as_ref().map(|(k, a)| strings.format(k, a)).unwrap_or_default();
        let help = view.help.as_ref().map(|(k, a)| strings.format(k, a)).unwrap_or_default();
        if obj != last_texts.0 && !obj.is_empty() {
            rep.texts.push(format!("{t:6.1}s objective: {obj}"));
        }
        if help != last_texts.1 && !help.is_empty() {
            rep.texts.push(format!("{t:6.1}s help: {help}"));
        }
        last_texts = (obj, help);
        if view.outcome.is_some() {
            // A few more frames for the cleanup / success functions.
            for _ in 0..5 {
                script.tick(dt);
            }
            rep.outcome = view.outcome;
            break;
        }
    }
    rep.seconds = t;
    rep.commands.extend(script.take_commands().iter().map(|c| format!("{c:?}")));
    rep.trace = script.trace();
    rep.errors = script.errors();
    rep.stubbed = script.stubbed();
    Ok(rep)
}

/// Waypoint first; once near it (or with a kill marker active), every
/// enabled trigger within 150 m not yet entered, then the kill markers.
fn next_target(script: &MissionScript, defs: &MissionDefs, player: Vec3, visited: &mut HashSet<String>) -> Option<Vec3> {
    let view = script.view();
    if let Some((_, pos)) = view.ingame.first() {
        // Enabled box triggers near the marker (lab entries) first.
        let mut best: Option<(f32, String, Vec3)> = None;
        for (n, t) in &defs.triggers {
            if visited.contains(n) || !script.trigger_enabled(n) || matches!(t.shape, super::defs::Shape::Sphere(_)) {
                continue;
            }
            let Some(c) = defs.trigger_center(t) else { continue };
            let d = (c - player).length();
            if d < 150.0 && best.as_ref().is_none_or(|b| d < b.0) {
                best = Some((d, n.clone(), c));
            }
        }
        if let Some((d, n, c)) = best {
            if d < 0.3 || defs.trigger_contains(&defs.triggers[&n], player) {
                visited.insert(n);
            } else {
                return Some(c);
            }
        }
        return Some(*pos);
    }
    if let Some((_, pos)) = view.waypoint {
        // mission21: at the waypoint, step into the enabled box triggers right there (tss01a's Freckle
        // Bitch's drop-off is a trigger next to its gps navpoint).
        if (pos - player).length() < 0.5 {
            let mut best: Option<(f32, String, Vec3)> = None;
            for (n, t) in &defs.triggers {
                if visited.contains(n) || !script.trigger_enabled(n) || n.contains("leave") {
                    continue;
                }
                let Some(c) = defs.trigger_center(t) else { continue };
                let d = (c - player).length();
                if d < 40.0 && best.as_ref().is_none_or(|b| d < b.0) {
                    best = Some((d, n.clone(), c));
                }
            }
            if let Some((d, n, c)) = best {
                if d < 0.3 || defs.trigger_contains(&defs.triggers[&n], player) {
                    visited.insert(n);
                } else {
                    return Some(c);
                }
            }
        }
        return Some(pos);
    }
    None
}

/// mission21: seconds per notoriety level in the fake world (retail decay GUESSED).
const NOTORIETY_STEP: f32 = 10.0;

#[cfg(test)]
mod tests {
    use super::*;

    fn packs() -> Option<Source> {
        let dir = std::env::var("SR1_PACKFILES").ok()?;
        let p = std::sync::Arc::new(sr_formats::vpp::PackSet::open_dir(&dir).ok()?);
        Some(Rc::new(move |n: &str| p.read(n).ok()))
    }

    /// lc01's shipped script runs start to finish against the fake world.
    #[test]
    fn lc01_runs_to_success_headless() {
        let Some(src) = packs() else {
            eprintln!("SR1_PACKFILES not set: skipped");
            return;
        };
        let rep = run(src, "lc01", 900.0).expect("run");
        for l in &rep.texts {
            println!("{l}");
        }
        for l in &rep.trace {
            println!("trace {l}");
        }
        println!("stubbed: {:?}", rep.stubbed);
        println!("errors: {:?}", rep.errors);
        println!("outcome {:?} after {:.1}s, kills {}, movers {:?}", rep.outcome, rep.seconds, rep.kills, rep.movers_destroyed);
        assert!(rep.errors.is_empty(), "script errors: {:?}", rep.errors);
        assert_eq!(rep.outcome, Some(Outcome::Success));
        assert_eq!(rep.movers_destroyed.len(), 2);
        assert!(rep.texts.iter().any(|t| t.contains("Labs Left: 2")));
        assert!(rep.texts.iter().any(|t| t.contains("Labs Left: 0")));
        assert!(rep.commands.iter().any(|c| c.starts_with("Reward")));
    }
}
