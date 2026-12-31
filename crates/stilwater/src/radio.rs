// SPDX-License-Identifier: Apache-2.0
//! Saints Row 1 car-radio tables and scheduling seam.
//!
//! This module is deliberately renderer/audio-output independent.  `RadioTables`
//! parses the four retail XTBLs, `RadioDirector` chooses the next authored
//! segment, and `load_track` is the loader-thread-only bridge to the existing
//! XACT/XMA runtime.  It never retains a decoded music bank after a track.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use sr_formats::vpp::PackSet;
use sr_tables::{Element, Table};
use stilwater_audio::{SoundClip, SoundStore};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum RadioError {
    #[error("{0} table is malformed or empty")]
    Table(&'static str),
    #[error("{record}: missing {field}")]
    Missing { record: String, field: &'static str },
    #[error("{record}: invalid {field}={value}")]
    Invalid { record: String, field: &'static str, value: String },
    #[error("station {station} refers to missing group {group}")]
    MissingGroup { station: String, group: String },
    #[error("group {group} refers to missing music set {music}")]
    MissingMusic { group: String, music: String },
    #[error("audio bank: {0}")]
    Audio(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] pub struct StationId(pub usize);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] pub struct GroupId(pub usize);

#[derive(Clone, Debug, PartialEq)] pub struct MusicTrack { pub filename: String, pub play_time: Option<f32> }
impl MusicTrack { pub fn cue(&self) -> &str { self.filename.strip_suffix(".wav").or_else(|| self.filename.strip_suffix(".WAV")).unwrap_or(&self.filename) } }
#[derive(Clone, Debug, PartialEq)] pub struct MusicSet { pub name: String, pub tracks: Vec<MusicTrack>, pub volume: f32, pub audio_banks: Vec<String> }
#[derive(Clone, Debug, PartialEq)] pub enum GroupKind {
    Single { music: String, ducking: f32 },
    IntroSong { intro: String, song: String, ducking: f32, intro_offset: f32 }, // audio14: + IntroSet/Offset
    SongOutro { song: String, outro: String, ducking: f32, outro_offset: f32 }, // audio33: + Outro/Offset (s before the song end)
    Commercial { selector: String },
    News { music: String },
    Empty,
}
#[derive(Clone, Debug, PartialEq)] pub struct RadioGroup { pub name: String, pub kind: GroupKind }
#[derive(Clone, Debug, PartialEq)] pub struct Station { pub id: StationId, pub name: String, pub playlist: Vec<GroupId> }
#[derive(Clone, Debug, PartialEq)] pub struct RadioEvent { pub name: String, pub kind: String, pub post_time_hours: f32, pub max_times_played: u32 }
#[derive(Clone, Debug, PartialEq)] pub struct RadioTables { pub stations: Vec<Station>, pub groups: Vec<RadioGroup>, pub music: Vec<MusicSet>, pub events: Vec<RadioEvent> }

/// Vehicle radio capability read from authored Foley paths. A few special
/// records expose only one cue, so capability is the union of both fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VehicleRadioInfo {
    pub name: String,
    pub has_radio: bool,
    pub radio_switch: bool,
    pub radio_on_off: bool,
}

fn key(s: &str) -> String { s.trim().to_ascii_lowercase() }
fn req(e: &Element, field: &'static str, record: &str) -> Result<String, RadioError> { e.text_at(field).map(str::to_owned).ok_or_else(|| RadioError::Missing { record: record.into(), field }) }
fn number(e: &Element, field: &'static str, default: f32, record: &str) -> Result<f32, RadioError> { match e.text_at(field) { None => Ok(default), Some(v) => v.parse().map_err(|_| RadioError::Invalid { record: record.into(), field, value: v.into() }) } }

impl RadioTables {
    pub fn parse(radio: &[u8], groups: &[u8], music: &[u8], events: Option<&[u8]>) -> Result<Self, RadioError> {
        let rt = Table::parse("radio.xtbl", radio).map_err(|_| RadioError::Table("radio"))?;
        let gt = Table::parse("radio_groups.xtbl", groups).map_err(|_| RadioError::Table("radio_groups"))?;
        let mt = Table::parse("music.xtbl", music).map_err(|_| RadioError::Table("music"))?;
        let music = mt.records().iter().map(parse_music).collect::<Result<Vec<_>, _>>()?;
        let groups = gt.records().iter().map(parse_group).collect::<Result<Vec<_>, _>>()?;
        let by_group: HashMap<String, GroupId> = groups.iter().enumerate().map(|(i, g)| (key(&g.name), GroupId(i))).collect();
        let mut stations = Vec::new();
        for r in rt.records() {
            let name = req(r, "Name", "radio")?;
            if name.eq_ignore_ascii_case("Event Testing") || name.to_ascii_uppercase().ends_with("_DEATH") || !r.name.eq_ignore_ascii_case("Station") { continue; }
            let mut playlist = Vec::new();
            if let Some(p) = r.path("Playlist") { for e in p.children_named("Entry") { let g = req(e, "Group", &name)?; playlist.push(*by_group.get(&key(&g)).ok_or_else(|| RadioError::MissingGroup { station: name.clone(), group: g })?); } }
            stations.push(Station { id: StationId(stations.len()), name, playlist });
        }
        if stations.is_empty() { return Err(RadioError::Table("radio")); }
        let music_names: HashSet<String> = music.iter().map(|m| key(&m.name)).collect();
        let missing = groups.iter().flat_map(|g| group_music(&g.kind)).filter(|m| !music_names.contains(&key(m))).count(); // audio14: retail data has gaps (empty intro names): skip at play time, don't fail
        if missing > 0 { log::info!("radio: {missing} group references to missing music sets (skipped)"); }
        let events = events.map(parse_events).transpose()?.unwrap_or_default();
        Ok(Self { stations, groups, music, events })
    }
    pub fn from_packs(packs: &PackSet) -> Result<Self, RadioError> {
        let read = |n: &'static str| packs.read(n).map_err(|_| RadioError::Table(n)); // audio14: static name
        let radio = read("radio.xtbl")?;
        let groups = read("radio_groups.xtbl")?;
        let music = read("music.xtbl")?;
        let events = packs.read("radio_events.xtbl").ok();
        Self::parse(&radio, &groups, &music, events.as_deref())
    }
    pub fn station_named(&self, name: &str) -> Option<StationId> { self.stations.iter().find(|s| s.name.eq_ignore_ascii_case(name)).map(|s| s.id) }
    pub fn music_named(&self, name: &str) -> Option<&MusicSet> { self.music.iter().find(|m| key(&m.name) == key(name)) }
    pub fn station_playlist(&self, id: StationId) -> Option<&[GroupId]> { self.stations.get(id.0).map(|s| s.playlist.as_slice()) }
}

pub fn parse_vehicle_radio(bytes: &[u8]) -> Result<Vec<VehicleRadioInfo>, RadioError> {
    let table = Table::parse("vehicles.xtbl", bytes).map_err(|_| RadioError::Table("vehicles"))?;
    let mut out = Vec::with_capacity(table.records().len());
    for record in table.records() {
        let name = req(record, "Name", "vehicles")?;
        let radio_switch = record.path("Foley/RadioSwitch").is_some();
        let radio_on_off = record.path("Foley/RadioOnOff").is_some();
        out.push(VehicleRadioInfo { name, has_radio: radio_switch || radio_on_off, radio_switch, radio_on_off });
    }
    if out.is_empty() { return Err(RadioError::Table("vehicles")); }
    Ok(out)
}

fn parse_music(r: &Element) -> Result<MusicSet, RadioError> {
    let name = req(r, "Name", "music")?; let mut tracks = Vec::new();
    if let Some(ts) = r.path("Tracks") { for t in ts.children_named("Music_Set") { if let Some(f) = t.text_at("Track/Filename") { tracks.push(MusicTrack { filename: f.into(), play_time: t.f32_at("Play_Time") }); } } }
    let banks = r.text_at("AudioBanks").unwrap_or("").split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect();
    Ok(MusicSet { name, tracks, volume: number(r, "Volume", 1.0, "music")?, audio_banks: banks })
}
fn parse_group(r: &Element) -> Result<RadioGroup, RadioError> {
    let name = req(r, "Name", "radio_groups")?;
    let kind = if let Some(s) = r.path("Single") { GroupKind::Single { music: req(s, "Track", &name)?, ducking: number(s, "Ducking", 0.0, &name)? } }
    else if let Some(s) = r.path("IntroSong") { GroupKind::IntroSong { intro: s.text_at("Intro/IntroSet/Track").or_else(|| s.text_at("Intro/Track")).or_else(|| s.text_at("IntroSet/Track")) /* audio14: retail nests Intro/IntroSet/Track */.unwrap_or("").into(), song: s.text_at("Song/Track").unwrap_or("").into(), ducking: number(s, "Song/Ducking", 0.0, &name)?, intro_offset: number(s, "Intro/IntroSet/Offset", 0.0, &name)? } }
    else if let Some(s) = r.path("SongOutro") { GroupKind::SongOutro { song: s.text_at("Song/Track").unwrap_or("").into(), outro: s.text_at("Outro/Track").unwrap_or("").into(), ducking: number(s, "Song/Ducking", 0.0, &name)?, outro_offset: number(s, "Outro/Offset", 0.0, &name)? /* audio33 */ } }
    else if let Some(v) = r.text_at("ComEvent") { GroupKind::Commercial { selector: v.into() } }
    else if let Some(v) = r.text_at("NewsEvent") { GroupKind::News { music: v.into() } }
    else { GroupKind::Empty };
    Ok(RadioGroup { name, kind })
}
fn group_music(k: &GroupKind) -> Vec<&str> { match k { GroupKind::Single { music, .. } => vec![music], GroupKind::IntroSong { intro, song, .. } => vec![intro, song], GroupKind::SongOutro { song, outro, .. } => vec![song, outro], GroupKind::News { music } => vec![music], _ => Vec::new() } }
fn parse_events(bytes: &[u8]) -> Result<Vec<RadioEvent>, RadioError> { let t = Table::parse("radio_events.xtbl", bytes).map_err(|_| RadioError::Table("radio_events"))?; t.records().iter().map(|r| Ok(RadioEvent { name: req(r, "Name", "radio_events")?, kind: r.text_at("EventType").unwrap_or("Other").into(), post_time_hours: number(r, "Post_Time", 0.0, "radio_events")?, max_times_played: r.i64_at("MaxTimesPlayed").unwrap_or(0).max(0) as u32 })).collect() }

#[derive(Clone, Debug, PartialEq)] pub enum Segment { Track { music: String, variation: usize, offset: f32, ducking: f32, intro: Option<(String, f32)> }, Event { selector: String }, Silence { seconds: f32 } }
#[derive(Clone, Debug, PartialEq)] pub struct Scheduled { pub station: StationId, pub group: GroupId, pub segment: Segment }
#[derive(Clone, Debug)] struct Cursor { group: usize, track: usize, current: Option<Scheduled>, elapsed: f32 }
#[derive(Clone, Debug)] pub struct RadioDirector { tables: Arc<RadioTables>, active: StationId, cursors: Vec<Cursor>, rng: u64 }
impl RadioDirector {
    pub fn new(tables: Arc<RadioTables>) -> Result<Self, RadioError> { if tables.stations.is_empty() { return Err(RadioError::Table("radio")); } let n = tables.stations.len(); Ok(Self { tables, active: StationId(0), cursors: (0..n).map(|_| Cursor { group: 0, track: 0, current: None, elapsed: 0.0 }).collect(), rng: 0x9E37_79B9_7F4A_7C15 }) }
    pub fn tables(&self) -> &RadioTables { &self.tables }
    pub fn station(&self) -> StationId { self.active }
    pub fn switch_to(&mut self, id: StationId) { if id.0 < self.cursors.len() { self.active = id; } }
    pub fn next(&mut self) { self.active = StationId((self.active.0 + 1) % self.cursors.len()); }
    pub fn previous(&mut self) { self.active = StationId((self.active.0 + self.cursors.len() - 1) % self.cursors.len()); }
    pub fn seek_on_entry(&mut self, seconds: f32) { if let Some(c) = self.cursors.get_mut(self.active.0) { c.elapsed = seconds.max(0.0); } }
    pub fn update(&mut self, dt: f32) -> Option<Scheduled> {
        let i = self.active.0;
        let station = self.tables.stations.get(i)?;
        let c = self.cursors.get_mut(i)?;
        c.elapsed += if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        if let Some(current) = &c.current {
            // Commercial/news selection is dispatched by the app/audio layer.
            // Keep its placeholder finite so a missing event asset cannot
            // permanently stall the station playlist.
            if matches!(current.segment, Segment::Event { .. }) && c.elapsed >= 20.0 {
                c.current = None;
                c.elapsed = 0.0;
                c.group = c.group.saturating_add(1);
            } else {
                return c.current.clone();
            }
        }
        if station.playlist.is_empty() { return None; }
        for _ in 0..station.playlist.len() {
            let gid = station.playlist[c.group % station.playlist.len()];
            let g = self.tables.groups.get(gid.0)?;
            let intro = match &g.kind { GroupKind::IntroSong { intro, intro_offset, .. } if !intro.is_empty() && self.tables.music_named(intro).is_some() => Some((intro.clone(), *intro_offset)), _ => None }; // audio14: DJ intro over the song
            let (music, ducking) = match &g.kind {
                GroupKind::Single { music, ducking } => (music.clone(), *ducking),
                GroupKind::IntroSong { song, ducking, .. } => (song.clone(), *ducking),
                GroupKind::SongOutro { song, ducking, .. } => (song.clone(), *ducking),
                GroupKind::News { music } => (music.clone(), 0.0),
                GroupKind::Commercial { selector } => {
                    c.current = Some(Scheduled { station: self.active, group: gid, segment: Segment::Event { selector: selector.clone() } });
                    c.elapsed = 0.0;
                    return c.current.clone();
                }
                GroupKind::Empty => { c.group = c.group.wrapping_add(1); continue },
            };
            let Some(set) = self.tables.music_named(&music) else { c.group = c.group.wrapping_add(1); continue };
            if set.tracks.is_empty() { c.group = c.group.wrapping_add(1); continue; }
            self.rng ^= self.rng << 7;
            self.rng ^= self.rng >> 9;
            let v = (self.rng as usize) % set.tracks.len();
            c.current = Some(Scheduled { station: self.active, group: gid, segment: Segment::Track { music, variation: v, offset: 0.0, ducking, intro } });
            c.elapsed = 0.0;
            return c.current.clone();
        }
        None
    }
    /// audio14: jump the active station's playlist to entry `group` (tune in somewhere in the rotation).
    pub fn set_group(&mut self, group: usize) { if let Some(c) = self.cursors.get_mut(self.active.0) { c.group = group; c.current = None; c.elapsed = 0.0; } }
    pub fn finish(&mut self) { if let Some(c) = self.cursors.get_mut(self.active.0) { c.current = None; c.elapsed = 0.0; c.group += 1; c.track = 0; } }
}

#[derive(Clone, Copy, Debug)] pub struct RadioMix { pub user: f32, pub focus: f32, pub ducking: f32, pub muted: bool }
impl Default for RadioMix { fn default() -> Self { Self { user: 1.0, focus: 1.0, ducking: 0.0, muted: false } } }
impl RadioMix { pub fn gain(self, authored: f32) -> f32 { if self.muted { 0.0 } else { (authored * self.user * self.focus * (1.0 - self.ducking.clamp(0.0, 1.0))).clamp(0.0, 2.0) } } }

pub fn load_track(packs: &PackSet, store: &mut SoundStore, bank: &str, cue: &str) -> Result<SoundClip, RadioError> { let clip = store.load(bank, cue).map_err(|e| RadioError::Audio(e.to_string()))?; store.clear_cache(); let _ = packs; Ok(clip) }

#[cfg(test)]
mod tests { use super::*; const R: &[u8] = br#"<root><Table><Station><Name>OFF</Name><Playlist/></Station><Station><Name>FM</Name><Playlist><Entry><Group>G</Group></Entry></Playlist></Station></Table></root>"#; const G: &[u8] = br#"<root><Table><RadioGroups><Name>G</Name><Single><Track>M</Track></Single></RadioGroups></Table></root>"#; const M: &[u8] = br#"<root><Table><Music_Set><Name>M</Name><Tracks><Music_Set><Track><Filename>x.wav</Filename></Track></Music_Set></Tracks><AudioBanks>Music_GenX</AudioBanks></Music_Set></Table></root>"#; #[test] fn parse_and_cycle() { let t = Arc::new(RadioTables::parse(R, G, M, None).unwrap()); let mut d = RadioDirector::new(t).unwrap(); d.next(); assert!(matches!(d.update(0.016).unwrap().segment, Segment::Track { .. })); } #[test] fn malformed_is_error() { assert!(RadioTables::parse(b"bad", G, M, None).is_err()); } #[test] fn mix_mutes() { assert_eq!(RadioMix { muted: true, ..Default::default() }.gain(1.0), 0.0); } }

#[cfg(test)]
mod vehicle_tests {
    use super::*;

    #[test]
    fn vehicle_radio_is_data_driven() {
        let bytes = br#"<root><Table>
            <Vehicle><Name>radio_car</Name><Foley><RadioSwitch>A</RadioSwitch></Foley></Vehicle>
            <Vehicle><Name>silent_car</Name><Foley><Horn>H</Horn></Foley></Vehicle>
        </Table></root>"#;
        let rows = parse_vehicle_radio(bytes).unwrap();
        assert_eq!(rows[0].has_radio, true);
        assert_eq!(rows[0].radio_on_off, false);
        assert_eq!(rows[1].has_radio, false);
    }

    #[test]
    fn real_radio_tables_are_optional() {
        let Ok(root) = std::env::var("SR1_PACKFILES") else { return };
        let packs = PackSet::open_dir(root).unwrap();
        let read = |name: &str| packs.read(name).or_else(|_| packs.read(&format!("{name}.xtbl"))).unwrap();
        let tables = RadioTables::parse(&read("radio.xtbl"), &read("radio_groups.xtbl"), &read("music.xtbl"), packs.read("radio_events.xtbl").ok().as_deref()).unwrap();
        assert!(tables.stations.len() >= 14);
        assert!(tables.station_named("OFF").is_some());
        assert!(tables.stations.iter().filter(|s| !s.name.eq_ignore_ascii_case("OFF")).all(|s| !s.playlist.is_empty()));
    }
}
