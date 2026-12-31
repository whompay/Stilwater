// SPDX-License-Identifier: Apache-2.0
//! Bounded parser for cutscene light-set XTBL records.

use glam::{Quat, Vec3};

#[derive(Clone, Debug, PartialEq)]
pub struct LightRecord {
    pub name: String,
    pub kind: String,
    pub color: Vec3,
    pub multiplier: f32,
    pub position: Vec3,
    pub orientation: Quat,
    pub hotspot: (f32, f32),
    pub attenuation: (f32, f32),
    pub slate: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShotLightSet { pub enabled: Vec<String>, pub disabled: Vec<String> }

fn field<'a>(block: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>"); let close = format!("</{name}>");
    let start = block.find(&open)?.checked_add(open.len())?;
    let end = block[start..].find(&close)?.checked_add(start)?;
    Some(block[start..end].trim())
}
fn nums<const N: usize>(s: &str) -> Option<[f32; N]> {
    let mut out = [0.0; N]; let mut it = s.split_whitespace().map(str::parse::<f32>);
    for x in &mut out { *x = it.next()?.ok()?; if !x.is_finite() { return None; } } Some(out)
}
/// Parses retail `<LightProperties>` records. Malformed records are skipped.
pub fn parse_records(bytes: &[u8]) -> Result<Vec<LightRecord>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "light-set is not UTF-8".to_owned())?;
    let mut out = Vec::new(); let mut rest = text; let mut blocks = 0usize; // scene13: count complete blocks
    while let Some(a) = rest.find("<LightProperties>") {
        rest = &rest[a + 17..]; let Some(b) = rest.find("</LightProperties>") else { break };
        let block = &rest[..b]; rest = &rest[b + 18..]; blocks += 1;
        let Some(name) = field(block, "Name").filter(|s| !s.is_empty()) else { continue };
        let Some(color) = field(block, "Color").and_then(nums::<3>) else { continue };
        let Some(position) = field(block, "Position").and_then(nums::<3>) else { continue };
        let Some(q) = field(block, "Orientation").and_then(nums::<4>) else { continue };
        let Some(att) = field(block, "Attenuation").and_then(nums::<2>) else { continue };
        let Some(hot) = field(block, "Hotspot").and_then(nums::<2>) else { continue };
        let multiplier = field(block, "Multiplier").and_then(|s| s.parse().ok()).filter(|x: &f32| x.is_finite()).unwrap_or(1.0);
        out.push(LightRecord { name: name.to_owned(), kind: field(block, "Type").unwrap_or("omni").to_owned(), color: Vec3::from_array(color), multiplier, position: Vec3::from_array(position), orientation: Quat::from_xyzw(q[0], q[1], q[2], q[3]), hotspot: (hot[0], hot[1]), attenuation: (att[0], att[1]), slate: field(block, "Slate_Name").unwrap_or("").to_owned() });
    }
    if blocks > 0 && out.is_empty() /* scene13: a truncated open tag alone is not an error */ { return Err("no valid light records".to_owned()); }
    Ok(out)
}

/// scene24: the light set's `<Ambients_Grid>` (Level_Ambient, Character_Ambient) as 0..1 colours
/// (VERIFIED data, e.g. lc01_scene01 65/65/65 + 80/80/80). Applied by the cutscene runtime while the
/// set's lights are on (how retail applies it = GUESSED: replaces the outdoor ambient).
pub fn parse_ambient(bytes: &[u8]) -> Option<(Vec3, Vec3)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let rgb = |name: &str| -> Option<Vec3> {
        let b = field(text, name)?;
        let c = |n: &str| field(b, n).and_then(|v| v.parse::<f32>().ok()).filter(|x| x.is_finite());
        Some(Vec3::new(c("R")?, c("G")?, c("B")?) / 255.0)
    };
    let level = rgb("Level_Ambient")?;
    Some((level, rgb("Character_Ambient").unwrap_or(level)))
}

/// tod105 (s105, USER SR1 #8 initiation end cutscene blown out): a `_lightsets.xtbl` holds one `<LightSet>` per
/// time of day (tss01_scene02: Midday1 1000-1759, Sunset 1800-2158, Midnight 0-500, Moon Rise1 2159-2359, Dawn2
/// 501-959, VERIFIED bytes), each with its own lights + ambient grid. Old code flattened ALL sets into one pool and
/// the no-light_set_lights rule (scene24) switched all 34 lights on at once (5 rigs stacked -> faces white).
/// Retail = the set whose StartTime..EndTime (HHMM) contains the clock (GUESSED: inclusive, first match; no match
/// -> nearest start before the clock). STILWATER_TOD105=0 = old flattened pool.
pub fn tod105_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TOD105").as_deref() != Ok("0"))
}

static CS_HOUR105: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x4140_0000); // 12.0
/// tod105: the game clock (hours), set by the app every frame; read when a cutscene def loads.
pub fn set_cs_hour105(h: f32) { if h.is_finite() { CS_HOUR105.store(h.to_bits(), std::sync::atomic::Ordering::Relaxed); } }
pub fn cs_hour105() -> f32 { f32::from_bits(CS_HOUR105.load(std::sync::atomic::Ordering::Relaxed)) }

/// tod105: (set name, that set's records, that set's ambient) for the clock `hour`. None = fewer than 2 time
/// sets in the file (keep the old whole-file parse).
pub fn pick_set105(bytes: &[u8], hour: f32) -> Option<(String, Vec<LightRecord>, Option<(Vec3, Vec3)>)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut sets: Vec<(&str, i32, i32)> = Vec::new();
    let mut rest = text;
    while let Some(a) = rest.find("<LightSet>") {
        rest = &rest[a + 10..];
        let Some(b) = rest.find("</LightSet>") else { break };
        let block = &rest[..b];
        rest = &rest[b + 11..];
        let t = |n: &str| field(block, n).and_then(|v| v.parse::<i32>().ok());
        if let (Some(st), Some(en)) = (t("StartTime"), t("EndTime")) { sets.push((block, st, en)); }
    }
    if sets.len() < 2 { return None; }
    let h = hour.rem_euclid(24.0);
    let hhmm = (h.floor() as i32) * 100 + ((h.fract() * 60.0).floor() as i32).min(59);
    let pick = sets.iter().find(|(_, st, en)| (*st..=*en).contains(&hhmm))
        .or_else(|| sets.iter().filter(|(_, st, _)| *st <= hhmm).max_by_key(|(_, st, _)| *st))
        .or_else(|| sets.iter().max_by_key(|(_, st, _)| *st))?;
    let name = field(pick.0, "Name").unwrap_or("?").to_owned();
    let recs = parse_records(pick.0.as_bytes()).ok()?;
    Some((name, recs, parse_ambient(pick.0.as_bytes())))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_verified_omni_shape() {
        let x = br#"<LightProperties><Name>BB Omni01</Name><Type>omni</Type><Color>0.977 0.867 0.526</Color><Multiplier>0.65</Multiplier><Position>9.03852 1.98399 -1.89251</Position><Orientation>-0.5 -0.5001 0.5001 0.5</Orientation><Hotspot>0 0</Hotspot><Attenuation>0.5 4.825</Attenuation><Slate_Name>slate_TSS_intro</Slate_Name></LightProperties>"#;
        let r = parse_records(x).unwrap(); assert_eq!(r.len(), 1); assert_eq!(r[0].name, "BB Omni01"); assert!((r[0].multiplier - 0.65).abs() < 1e-6);
    }
    #[test]
    fn parses_ambient_grid() {
        let x = b"<Ambients_Grid><Ambient_Value><Level_Ambient><R>65</R><G>65</G><B>65</B></Level_Ambient><Character_Ambient><R>80</R><G>80</G><B>80</B></Character_Ambient></Ambient_Value></Ambients_Grid>";
        let (l, c) = parse_ambient(x).unwrap(); assert!((l.x - 65.0 / 255.0).abs() < 1e-6); assert!((c.y - 80.0 / 255.0).abs() < 1e-6);
    }
    #[test]
    fn tod105_picks_the_clock_set() {
        let lp = |n: &str| format!("<LightProperties><Name>{n}</Name><Type>omni</Type><Color>1 1 1</Color><Multiplier>1</Multiplier><Position>0 0 0</Position><Orientation>0 0 0 1</Orientation><Hotspot>0 0</Hotspot><Attenuation>1 2</Attenuation></LightProperties>");
        let x = format!("<LightSet><Name>Midday1</Name><StartTime>1000</StartTime><EndTime>1759</EndTime><Lights>{}{}</Lights></LightSet><LightSet><Name>Midnight</Name><StartTime>0</StartTime><EndTime>500</EndTime><Lights>{}</Lights></LightSet><LightSet><Name>Sunset</Name><StartTime>1800</StartTime><EndTime>2158</EndTime><Lights>{}</Lights></LightSet>", lp("a"), lp("b"), lp("c"), lp("d"));
        let (n, r, _) = pick_set105(x.as_bytes(), 13.5).unwrap(); assert_eq!(n, "Midday1"); assert_eq!(r.len(), 2);
        assert_eq!(pick_set105(x.as_bytes(), 2.0).unwrap().0, "Midnight");
        assert_eq!(pick_set105(x.as_bytes(), 18.0).unwrap().0, "Sunset");
        assert_eq!(pick_set105(x.as_bytes(), 7.0).unwrap().0, "Midnight"); // gap 501-959 -> latest start before
        assert!(pick_set105(lp("z").as_bytes(), 12.0).is_none());
    }
    #[test]
    fn malformed_record_is_not_a_panic() { assert!(parse_records(b"<LightProperties><Name>x</Name></LightProperties>").is_err()); assert!(parse_records(b"<LightProperties>").is_ok()); }
}
