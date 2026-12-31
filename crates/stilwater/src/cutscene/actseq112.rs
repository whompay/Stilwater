// SPDX-License-Identifier: Apache-2.0
//! actseq112 (s112, SR1_ISSUES #6 leftover): cutscene `scripted_eventN` threads call
//! `play_action_sequence(npc, "Taunt 3", ...)` (ug_lib.lua). Retail semantics (ug_lib.lua
//! play_action_or_state, VERIFIED): an entry that is an animation STATE is set and held for one
//! cycle, then stays (looping); an ACTION plays once, then the NPC is back in its current state;
//! a number entry is a delay. Names resolve through the actor's anim-set table (`GML1.xtbl` etc.):
//! `<Group><group>Default</group><States><State><ID>` / `<Actions><Action><ID>` -> Animation/Filename
//! (VERIFIED GML1: "Taunt 3" = gml1_bs_sd_taunt_c, "interaction gang sign stand 1" = GML1_BS_SD_Sign_A,
//! "idle variant 6" = gml1_bs_sd_idle_g, "surrender" state = gml1_bs_su), following Parent_Skeleton.
//! STILWATER_ACTSEQ112=0 = old (no action sequences, the actor only loops the idle105 stand clip).

/// One resolved entry of a play_action_sequence call.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// clip name (no extension), true = animation state (loops after its first cycle).
    Clip(String, bool),
    /// numeric entry = delay(seconds).
    Wait(f32),
}

/// A play_action_sequence call: absolute cutscene time (shot start + delays) and its entries.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub t: f32,
    pub steps: Vec<Step>,
}

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ACTSEQ112").map_or(true, |v| v.trim() != "0"))
}

/// `play_action_sequence("CS_x", "a", 0.5, "b")` raw args -> (actor, entries). Numbers -> Err(delay).
pub fn parse_args(raw: &str) -> Option<(String, Vec<Result<String, f32>>)> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut q = false;
    for c in raw.chars() {
        match c {
            '"' => { q = !q; cur.push(c); }
            ',' if !q => parts.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    parts.push(cur);
    let mut it = parts.into_iter().map(|p| p.trim().to_owned()).filter(|p| !p.is_empty());
    let actor = it.next()?.trim_matches('"').to_owned();
    let entries = it.map(|p| if p.starts_with('"') { Ok(p.trim_matches('"').to_owned()) } else { Err(p.parse::<f32>().unwrap_or(0.0)) }).collect();
    Some((actor, entries))
}

/// Anim-set table lookup: ("Taunt 3") -> (clip, is_state). Default group first, then the other groups,
/// then Parent_Skeleton. None if the set has no such state/action.
pub fn resolve(tables: &sr_tables::TableSet, anim_set: &str, name: &str) -> Option<(String, bool)> {
    fn find(e: &sr_tables::Element, name: &str) -> Option<(String, bool)> {
        let is_state = e.name.eq_ignore_ascii_case("State");
        if is_state || e.name.eq_ignore_ascii_case("Action") {
            let id = e.text_at("ID")?;
            if id.trim().eq_ignore_ascii_case(name.trim()) {
                let f = e.text_at("Animation/Filename")?;
                let clip = f.trim().to_ascii_lowercase();
                let clip = clip.trim_end_matches(".animx").to_owned();
                return Some((clip, is_state));
            }
            return None;
        }
        e.children.iter().find_map(|c| find(c, name))
    }
    let mut set = anim_set.trim().to_owned();
    let mut seen: Vec<String> = Vec::new();
    while !set.is_empty() && seen.len() < 8 && !seen.iter().any(|s| s.eq_ignore_ascii_case(&set)) {
        seen.push(set.clone());
        let t = tables.get(&set).ok()?;
        let rec = t.records().first()?;
        let groups: Vec<&sr_tables::Element> = rec.child_ci("Groups").map(|g| g.children.iter().collect()).unwrap_or_default();
        let default = groups.iter().filter(|g| g.text_at("group").is_some_and(|n| n.trim().eq_ignore_ascii_case("Default")));
        let others = groups.iter().filter(|g| !g.text_at("group").is_some_and(|n| n.trim().eq_ignore_ascii_case("Default")));
        if let Some(r) = default.chain(others).find_map(|g| find(g, name)) {
            return Some(r);
        }
        set = rec.text_at("Parent_Skeleton").unwrap_or("").trim().to_owned();
    }
    None
}

/// The clip an actor shows at time `t` from its action-sequence events (sorted by time), or None
/// (= before the first event, or an action finished with no state set before: caller uses its stand
/// loop). `dur` = clip duration (None = clip missing, skipped). Returns (clip, local time).
pub fn sample<'a>(events: &'a [Event], dur: impl Fn(&str) -> Option<f32>, t: f32) -> Option<(&'a str, f32)> {
    // (start, clip, state, duration)
    let mut segs: Vec<(f32, &'a str, bool, f32)> = Vec::new();
    for ev in events {
        if ev.t > t {
            break;
        }
        segs.retain(|s| s.0 < ev.t); // a later thread takes over the NPC
        let mut cur = ev.t;
        for s in &ev.steps {
            match s {
                Step::Wait(w) => cur += w.max(0.0),
                Step::Clip(c, state) => {
                    let Some(d) = dur(c.as_str()).filter(|d| *d > 1.0e-4) else { continue };
                    segs.push((cur, c.as_str(), *state, d));
                    cur += d;
                }
            }
        }
    }
    let i = segs.iter().rposition(|s| s.0 <= t)?;
    let (start, clip, state, d) = segs[i];
    if state {
        return Some((clip, (t - start).rem_euclid(d)));
    }
    if t < start + d {
        return Some((clip, t - start));
    }
    // action over: back to the last state set before it (looping), else the caller's stand loop
    segs[..i].iter().rev().find(|s| s.2).map(|s| (s.1, (t - s.0).rem_euclid(s.3)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actseq112_args() {
        let (a, e) = parse_args(r#""CS_stander03", "Taunt 3", 0.5, "idle variant 1""#).unwrap();
        assert_eq!(a, "CS_stander03");
        assert_eq!(e, vec![Ok("Taunt 3".to_owned()), Err(0.5), Ok("idle variant 1".to_owned())]);
    }

    #[test]
    fn actseq112_sample() {
        let ev = vec![
            Event { t: 1.0, steps: vec![Step::Clip("stand".into(), true)] },
            Event { t: 10.0, steps: vec![Step::Clip("taunt".into(), false), Step::Clip("taunt".into(), false)] },
        ];
        let dur = |c: &str| Some(if c == "stand" { 2.0 } else { 3.0 });
        assert_eq!(sample(&ev, dur, 0.5), None);
        assert_eq!(sample(&ev, dur, 4.0), Some(("stand", 1.0)));
        assert_eq!(sample(&ev, dur, 11.0), Some(("taunt", 1.0)));
        assert_eq!(sample(&ev, dur, 14.0), Some(("taunt", 1.0)));
        assert_eq!(sample(&ev, dur, 17.0), Some(("stand", 0.0)));
        let only_action = vec![Event { t: 0.0, steps: vec![Step::Clip("taunt".into(), false)] }];
        assert_eq!(sample(&only_action, dur, 4.0), None);
    }
}
