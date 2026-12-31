// SPDX-License-Identifier: Apache-2.0
//! Parsers for the real XTBL records and the Lua registration layer.

use crate::error::MissionError;
use crate::model::*;
use sr_tables::{Element, Table};
use std::collections::HashMap;

fn text(e: &Element, path: &str) -> Option<String> {
    e.text_at(path).map(str::trim).filter(|x| !x.is_empty()).map(ToOwned::to_owned)
}
fn i32_at(e: &Element, path: &str) -> i32 { e.i64_at(path).unwrap_or(0) as i32 }
fn f32_at(e: &Element, path: &str) -> Option<f32> { e.f32_at(path) }
fn first_text(e: &Element, paths: &[&str]) -> Option<String> {
    paths.iter().find_map(|p| text(e, p))
}
fn first_i32(e: &Element, paths: &[&str]) -> i32 {
    paths.iter().find_map(|p| e.i64_at(p).map(|v| v as i32)).unwrap_or(0)
}

pub fn parse_props(table: &Table) -> Vec<PropsEntry> {
    table.records().iter().map(|r| PropsEntry {
        id: text(r, "Name").unwrap_or_default(),
        props: i32_at(r, "Num_Props"),
        category: r.path("_Editor/Category").and_then(|x| text(x, "")),
    }).filter(|x| !x.id.is_empty()).collect()
}

/// Parse a tool/mod-provided `missions.xtbl` if one is present. Stock SR1
/// does not ship this table, but accepting it makes the loader useful for
/// extracted variants and preserves the same typed registration shape.
pub fn parse_mission_table(table: &Table) -> Vec<MissionDefinition> {
    table.records().iter().filter_map(|r| {
        let id = first_text(r, &["Name", "ID"])?;
        let triggerless = r.bool_at("Triggerless").unwrap_or(false);
        Some(MissionDefinition {
            id: id.clone(),
            unlock_fn: first_text(r, &["Unlock_Function", "Unlock"]).unwrap_or_else(|| format!("{id}_unlock")),
            cleanup_fn: first_text(r, &["Cleanup_Function", "Cleanup"]).unwrap_or_else(|| format!("{id}_cleanup")),
            start_fn: first_text(r, &["Start_Function", "Start"]).unwrap_or_else(|| format!("{id}_start")),
            success_fn: first_text(r, &["Success_Function", "Success"]),
            start_navpoint: first_text(r, &["Start_Navpoint", "Start_Location"]),
            icon: first_text(r, &["Minimap_Icon", "Icon"]),
            cash_reward: first_i32(r, &["Cash_Award", "Cash_Reward", "Cash"]),
            respect_reward: first_i32(r, &["Respect_Award", "Respect_Reward", "Respect"]),
            respect_required: first_i32(r, &["Respect_Cost", "Respect_Required", "Props_Required"]),
            optional_callbacks: [first_text(r, &["Optional_Function_1", "Optional1"]), first_text(r, &["Optional_Function_2", "Optional2"])],
            triggerless,
            script_file: first_text(r, &["Script_File", "Lua_File"]).unwrap_or_else(|| format!("{id}.lua")),
            cts_file: first_text(r, &["Cts_File", "CTS_File"]).or_else(|| Some(format!("{id}.cts"))),
            source_line: None,
            reward_semantics: RewardSemantics::Unknown,
        })
    }).collect()
}

pub fn parse_respect_levels(table: &Table) -> Vec<RespectLevel> {
    table.records().iter().flat_map(|r| {
        r.path("Grid").into_iter().flat_map(|grid| grid.children.iter())
            .filter(|x| x.name.eq_ignore_ascii_case("Element"))
            .map(|x| RespectLevel { minimum: i32_at(x, "Respect"), bonus: i32_at(x, "Bonus") })
    }).collect()
}

pub fn parse_mission_help(table: &Table) -> Vec<MissionHelpEntry> {
    let mut out = Vec::new();
    for record in table.records() {
        let group = text(record, "Name").unwrap_or_default();
        if let Some(texts) = record.path("Texts") {
            for item in texts.children.iter().filter(|x| x.name.eq_ignore_ascii_case("Text")) {
                if let Some(key) = text(item, "Name") {
                    out.push(MissionHelpEntry {
                        group: group.clone(),
                        key,
                        display_text: text(item, "DisplayText"),
                        duration_seconds: f32_at(item, "Duration").unwrap_or(7.0),
                    });
                }
            }
        }
    }
    out
}

pub fn parse_activity(table: &Table, data: Option<&Table>) -> Vec<ActivityDefinition> {
    table.records().iter().map(|r| {
        let id = text(r, "Name").unwrap_or_default();
        let kind = text(r, "Type").unwrap_or_default();
        let file = first_text(r, &["File/Filename", "Filename", "File"]).unwrap_or_default();
        let data_record = data.and_then(|t| t.records().first());
        let mut activity = ActivityDefinition {
            id,
            activity_type: kind,
            data_table: file,
            start_location: data_record.and_then(|x| first_text(x, &["Start_Location", "StartLocation", "Start_Navpoint"])),
            end_location: data_record.and_then(|x| first_text(x, &["End_Location", "EndLocation"])),
            warp_location: data_record.and_then(|x| first_text(x, &["Warp_Location", "WarpLocation"])),
            cutscene: data_record.and_then(|x| text(x, "Cutscene")),
            display_name: data_record.and_then(|x| text(x, "DisplayName")),
            max_cash: data_record.map(|x| first_i32(x, &["Max_Cash", "MaxCash"])).unwrap_or(0),
            max_props: data_record.map(|x| first_i32(x, &["Max_Props", "MaxProps"])).unwrap_or(0),
            unlockable: data_record.and_then(|x| text(x, "Unlockable")),
            unlockables: data_record.map(|x| list_text(x, "Unlockables", "Unlockable")).unwrap_or_default(),
            levels: data_record.map(parse_levels).unwrap_or_default(),
            fields: data_record.map(flatten_fields).unwrap_or_default(),
        };
        if activity.unlockable.is_none() { activity.unlockable = activity.unlockables.first().cloned(); }
        activity
    }).filter(|x| !x.id.is_empty()).collect()
}

fn list_text(e: &Element, path: &str, child: &str) -> Vec<String> {
    e.path(path).map(|x| x.children.iter().filter(|c| c.name.eq_ignore_ascii_case(child))
        .filter_map(|c| text(c, "")).collect()).unwrap_or_default()
}

fn flatten_fields(record: &Element) -> Vec<ActivityField> {
    let mut out = Vec::new();
    for child in &record.children {
        if child.name.eq_ignore_ascii_case("_Editor") { continue; }
        flatten(child, child.name.clone(), &mut out);
    }
    out
}

fn flatten(e: &Element, path: String, out: &mut Vec<ActivityField>) {
    if e.children.is_empty() {
        if !e.text.trim().is_empty() { out.push(ActivityField { path, value: e.text.trim().to_owned() }); }
        return;
    }
    let mut emitted = false;
    for child in &e.children {
        if child.name.eq_ignore_ascii_case("_Editor") { continue; }
        emitted = true;
        flatten(child, format!("{path}/{}", child.name), out);
    }
    if !emitted && !e.text.trim().is_empty() { out.push(ActivityField { path, value: e.text.trim().to_owned() }); }
}

fn parse_levels(record: &Element) -> Vec<ActivityLevel> {
    let Some(levels) = record.path("Levels") else { return Vec::new(); };
    levels.children.iter().filter(|x| x.name.eq_ignore_ascii_case("Level")).map(|x| {
        let mut level = ActivityLevel {
            id: text(x, "Name").unwrap_or_default(),
            display_name: text(x, "DisplayName"),
            cash_award: first_i32(x, &["Cash_Award", "CashAward"]),
            props_award: first_i32(x, &["Props_Award", "PropsAward"]),
            start_point: first_text(x, &["StartPoint", "Start_Location"]),
            end_point: first_text(x, &["EndPoint", "End_Location"]),
            duration_seconds: f32_at(x, "Duration").or_else(|| f32_at(x, "Time_Limit")),
            fields: flatten_fields(x),
            opponents: Vec::new(),
        };
        if let Some(opponents) = x.path("Opponents") {
            level.opponents = opponents.children.iter().filter(|o| o.name.eq_ignore_ascii_case("OppElement") || o.name.eq_ignore_ascii_case("Opponent"))
                .map(|o| ActivityOpponent {
                    character: first_text(o, &["Opponent", "Character", "Character_Info"]),
                    display_name: text(o, "DisplayName"),
                    vehicle: text(o, "Vehicle"),
                    skill: o.i64_at("Skill").map(|x| x as i32),
                }).collect();
        }
        level
    }).collect()
}

#[derive(Clone, Debug, Default)]
pub struct LuaCatalog {
    pub missions: Vec<MissionDefinition>,
    pub strongholds: Vec<StrongholdDefinition>,
    pub constants: HashMap<String, LuaValue>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum LuaValue { String(String), Number(f64), Bool(bool), Symbol(String), Empty }

impl LuaValue {
    fn as_string(&self) -> Option<String> {
        match self { Self::String(x) | Self::Symbol(x) => Some(x.clone()), Self::Number(x) => Some(x.to_string()), Self::Bool(x) => Some(x.to_string()), Self::Empty => None }
    }
    fn as_i32(&self) -> Option<i32> {
        match self { Self::Number(x) => Some(*x as i32), Self::String(x) => x.parse().ok(), Self::Symbol(_) | Self::Bool(_) | Self::Empty => None }
    }
}

/// Parse the mission registration layer in `mission_global.lua`.
///
/// Verified syntax is deliberately handled without a Lua parser: calls are
/// split on top-level commas while respecting strings, comments, and nested
/// parentheses. Unknown expressions remain `Symbol` values instead of being
/// converted to zero silently.
pub fn parse_mission_global(source: &str) -> Result<LuaCatalog, MissionError> {
    let constants = parse_constants(source);
    let mut missions = Vec::new();
    for (name, args, line) in find_calls(source, &["mission_add", "mission_add_triggerless"])? {
        let triggerless = name.eq_ignore_ascii_case("mission_add_triggerless");
        let need = if triggerless { 7 } else { 9 };
        if args.len() < need { return Err(MissionError::InvalidRegistration(format!("{name} at line {line}: expected at least {need} arguments"))); }
        let val = |idx: usize| resolve_arg(&args[idx], &constants);
        let id = val(0).as_string().unwrap_or_default();
        if id.is_empty() { continue; }
        let (unlock_fn, cleanup_fn, start_navpoint, start_fn, icon, cash, respect, required, opt1, opt2) = if triggerless {
            (val(1).as_string().unwrap_or_default(), val(2).as_string().unwrap_or_default(), None,
             val(3).as_string().unwrap_or_default(), None, val(4).as_i32().unwrap_or(0),
             val(5).as_i32().unwrap_or(0), val(6).as_i32().unwrap_or(0),
             args.get(7).map(|x| resolve_arg(x, &constants).as_string().unwrap_or_default()),
             args.get(8).map(|x| resolve_arg(x, &constants).as_string().unwrap_or_default()))
        } else {
            (val(1).as_string().unwrap_or_default(), val(2).as_string().unwrap_or_default(),
             Some(val(3).as_string().unwrap_or_default()), val(4).as_string().unwrap_or_default(),
             Some(val(5).as_string().unwrap_or_default()), val(6).as_i32().unwrap_or(0),
             val(7).as_i32().unwrap_or(0), val(8).as_i32().unwrap_or(0),
             args.get(9).map(|x| resolve_arg(x, &constants).as_string().unwrap_or_default()),
             args.get(10).map(|x| resolve_arg(x, &constants).as_string().unwrap_or_default()))
        };
        let clean = |x: Option<String>| x.filter(|s| !s.is_empty());
        let id_for_file = id.clone();
        missions.push(MissionDefinition {
            id,
            unlock_fn,
            cleanup_fn,
            start_fn,
            success_fn: clean(opt1.clone()),
            start_navpoint: start_navpoint.and_then(|x| (!x.is_empty()).then_some(x)),
            icon: icon.and_then(|x| (!x.is_empty()).then_some(x)),
            cash_reward: cash,
            respect_reward: respect,
            respect_required: required,
            optional_callbacks: [clean(opt1), clean(opt2)],
            triggerless,
            script_file: format!("{id_for_file}.lua"),
            cts_file: Some(format!("{id_for_file}.cts")),
            source_line: Some(line),
            reward_semantics: RewardSemantics::RetailRespectSlot,
        });
    }
    Ok(LuaCatalog { strongholds: parse_strongholds(source, &constants), missions, constants })
}

fn parse_constants(source: &str) -> HashMap<String, LuaValue> {
    let mut values = HashMap::new();
    for line in source.lines() {
        let code = line.split("--").next().unwrap_or("").trim();
        let Some((lhs, rhs)) = code.split_once('=') else { continue; };
        let name = lhs.trim();
        if name.is_empty() || name.contains(' ') || name.contains('(') { continue; }
        let value = parse_value(rhs.trim());
        values.insert(name.to_owned(), value);
    }
    for _ in 0..4 {
        let copy = values.clone();
        for value in values.values_mut() {
            if let LuaValue::Symbol(name) = value {
                if let Some(repl) = copy.get(name) { *value = repl.clone(); }
            }
        }
    }
    values
}

fn parse_value(raw: &str) -> LuaValue {
    let t = raw.trim().trim_end_matches(';').trim();
    if t.is_empty() { return LuaValue::Empty; }
    if (t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')) {
        return LuaValue::String(t[1..t.len().saturating_sub(1)].to_owned());
    }
    if t.eq_ignore_ascii_case("true") { return LuaValue::Bool(true); }
    if t.eq_ignore_ascii_case("false") { return LuaValue::Bool(false); }
    if let Ok(n) = t.parse::<f64>() { return LuaValue::Number(n); }
    LuaValue::Symbol(t.to_owned())
}

fn resolve_arg(raw: &str, constants: &HashMap<String, LuaValue>) -> LuaValue {
    let value = parse_value(raw);
    if let LuaValue::Symbol(x) = &value {
        if let Some(resolved) = constants.get(x) { return resolved.clone(); }
    }
    value
}

fn find_calls(source: &str, names: &[&str]) -> Result<Vec<(String, Vec<String>, u32)>, MissionError> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'-' && bytes.get(i + 1) == Some(&b'-') { i = skip_line(bytes, i); continue; }
        if bytes[i] == b'\'' || bytes[i] == b'"' { i = skip_string(bytes, i); continue; }
        if is_ident_start(bytes[i]) {
            let start = i;
            i += 1;
            while i < bytes.len() && is_ident_continue(bytes[i]) { i += 1; }
            let ident = &source[start..i];
            if !names.iter().any(|n| ident.eq_ignore_ascii_case(n)) { continue; }
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() { j += 1; }
            if bytes.get(j) != Some(&b'(') { continue; }
            let end = matching_paren(bytes, j).ok_or_else(|| MissionError::Source(format!("unclosed {ident}")))?;
            let args = split_args(&source[j + 1..end]);
            let line = source[..start].bytes().filter(|x| *x == b'\n').count() as u32 + 1;
            out.push((ident.to_owned(), args, line));
            i = end + 1;
        } else { i += 1; }
    }
    Ok(out)
}

fn parse_strongholds(source: &str, constants: &HashMap<String, LuaValue>) -> Vec<StrongholdDefinition> {
    let mut map: HashMap<String, StrongholdDefinition> = HashMap::new();
    let mut pending_rewards: Vec<(Option<String>, String, i32)> = Vec::new();
    for (name, args, line) in find_calls(source, &["stronghold_set_cost", "on_stronghold_takeover_start", "on_stronghold_takeover_success", "on_stronghold_reset", "props_add"]).unwrap_or_default() {
        let value = |idx: usize| args.get(idx).map(|x| resolve_arg(x, constants).as_string().unwrap_or_default()).unwrap_or_default();
        match name.to_ascii_lowercase().as_str() {
            "stronghold_set_cost" => { let id=value(0); if id.is_empty(){continue} ensure_stronghold(&mut map, &id); if let Some(d)=map.get_mut(&id) { d.required_props=resolve_arg(args.get(1).map(String::as_str).unwrap_or("0"),constants).as_i32().unwrap_or(0); d.source_line=Some(line); } }
            "on_stronghold_takeover_start" => { let id=value(1); if id.is_empty(){continue} ensure_stronghold(&mut map, &id); if let Some(d)=map.get_mut(&id) { d.start_fn=Some(value(0)); } }
            "on_stronghold_takeover_success" => { let id=value(1); if id.is_empty(){continue} ensure_stronghold(&mut map, &id); if let Some(d)=map.get_mut(&id) { d.success_fn=Some(value(0)); } }
            "on_stronghold_reset" => { let id=value(1); if id.is_empty(){continue} ensure_stronghold(&mut map, &id); if let Some(d)=map.get_mut(&id) { d.reset_fn=Some(value(0)); } }
            "props_add" => {
                let gang=value(0);
                let reward=resolve_arg(args.get(1).map(String::as_str).unwrap_or("0"),constants).as_i32().unwrap_or(0);
                if gang.is_empty(){continue}
                let function = function_at_line(source, line);
                pending_rewards.push((function, gang, reward));
            }
            _ => {}
        }
    }
    for (function, gang, reward) in pending_rewards {
        for d in map.values_mut().filter(|d| function.as_deref().is_some_and(|f| d.success_fn.as_deref()==Some(f))) {
            d.gang=Some(gang.clone());
            d.props_reward=d.props_reward.saturating_add(reward);
        }
    }
    map.into_values().collect()
}

fn ensure_stronghold(map: &mut HashMap<String, StrongholdDefinition>, id: &str) {
    map.entry(id.to_owned()).or_insert_with(|| StrongholdDefinition { id: id.to_owned(), ..Default::default() });
}

fn function_at_line(source: &str, line: u32) -> Option<String> {
    source.lines().take(line as usize).collect::<Vec<_>>().into_iter().rev().find_map(|raw| {
        let s=raw.trim();
        let rest=s.strip_prefix("function ")?;
        let name=rest.split('(').next()?.trim();
        (!name.is_empty()).then_some(name.to_owned())
    })
}

/// Parse stronghold setup callbacks from a district Lua source. Strongholds
/// are configured in district scripts rather than in an XTBL registry.
pub fn parse_stronghold_script(source: &str) -> Vec<StrongholdDefinition> {
    let constants = parse_constants(source);
    parse_strongholds(source, &constants)
}

fn is_ident_start(x: u8) -> bool { x.is_ascii_alphabetic() || x == b'_' }
fn is_ident_continue(x: u8) -> bool { x.is_ascii_alphanumeric() || x == b'_' }
fn skip_line(b: &[u8], mut i: usize) -> usize { while i < b.len() && b[i] != b'\n' { i += 1; } i }
fn skip_string(b: &[u8], mut i: usize) -> usize {
    let q = b[i];
    i += 1;
    while i < b.len() {
        if b[i] == b'\\' {
            i = i.saturating_add(2);
            continue;
        }
        if b[i] == q { return i + 1; }
        i += 1;
    }
    b.len()
}
fn matching_paren(b: &[u8], open: usize) -> Option<usize> { let mut depth=0; let mut i=open; while i<b.len(){ match b[i]{ b'\''|b'"'=>i=skip_string(b,i), b'-' if b.get(i+1)==Some(&b'-')=>i=skip_line(b,i), b'('=>{depth+=1;i+=1}, b')'=>{depth-=1;if depth==0{return Some(i)}i+=1}, _=>i+=1 } } None }
fn split_args(s: &str) -> Vec<String> { let b=s.as_bytes(); let mut out=Vec::new();let mut start=0;let mut depth=0;let mut i=0;while i<b.len(){match b[i]{b'\''|b'"'=>i=skip_string(b,i),b'('|b'{'|b'['=>{depth+=1;i+=1},b')'|b'}'|b']'=>{depth-=1;i+=1},b',' if depth==0=>{out.push(s[start..i].trim().to_owned());start=i+1;i+=1},_=>i+=1}} if start<s.len(){out.push(s[start..].trim().to_owned())} out }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_lua_registration_and_constants() {
        let src = "MISSION_REQUIRED_PROPS=2000\nfunction x() mission_add(\"lc01\",\"u\",\"c\",\"mission_start_lc01\",\"s\",ICON,5,0,MISSION_REQUIRED_PROPS,\"ok\") end";
        let c = parse_mission_global(src).unwrap();
        assert_eq!(c.missions.len(), 1);
        assert_eq!(c.missions[0].respect_required, 2000);
        assert_eq!(c.missions[0].success_fn.as_deref(), Some("ok"));
    }
    #[test]
    fn splits_nested_arguments() {
        let src = "mission_add_triggerless(\"x\", \"u\", \"c\", \"s\", 1, 2, f(1,2))";
        let c = parse_mission_global(src).unwrap();
        assert_eq!(c.missions.len(), 1);
        assert_eq!(c.missions[0].respect_required, 0);
    }
}
