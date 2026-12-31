// SPDX-License-Identifier: Apache-2.0
//! Versioned engine save files for Saints Row PC (play2: adopted from the
//! saves seam; + the LOOK section for the creator's player look).
//!
//! This is deliberately an engine-owned format.  No retail save sample or
//! title-specific serializer was recovered, so this module never claims that
//! its `SRS1` bytes match the Xbox content blob.  Fields are explicit and
//! big-endian, sections are independently checksummed, and unknown sections
//! are ignored so the menu can load a newer save with an older executable.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MAGIC: [u8; 4] = *b"SRS1";
pub const CURRENT_VERSION: u16 = 2;
pub const MIN_VERSION: u16 = 1;
pub const HEADER_SIZE: usize = 0x30;
pub const DIRECTORY_ENTRY_SIZE: usize = 0x18;
pub const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_ITEMS: usize = 100_000;

const META: u32 = 1;
const WORLD: u32 = 2;
const PROGRESSION: u32 = 3;
const PLAYER: u32 = 4;
const INVENTORY: u32 = 5;
const VEHICLE: u32 = 6;
const STATS: u32 = 7;
const CRIBS: u32 = 8;
/// play2: the creator's `PlayerLook` text (one string per line).
const LOOK: u32 = 9;

/// A save request cannot write transient mission/activity state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SaveAvailability {
    Allowed,
    ActiveMission,
    ActiveActivity,
    NoSavePoint,
}

/// Where the save was initiated.  The first three are verified world save
/// interaction classes; `PauseMenu` is the engine's menu save path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum SaveSource {
    Crib = 0,
    Church = 1,
    Stronghold = 2,
    PauseMenu = 3,
}
impl Default for SaveSource {
    fn default() -> Self {
        Self::PauseMenu
    }
}

/// A world save interaction and its spawn location.
#[derive(Clone, Debug, PartialEq)]
pub struct SavePoint {
    pub id: String,
    pub navpoint: String,
    pub kind: SavePointKind,
    pub unlocked: bool,
    pub position: [f32; 3],
}
/// Verified save-point categories from mission/save research.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum SavePointKind {
    Crib = 0,
    Church = 1,
    CapturedStronghold = 2,
}
impl Default for SavePointKind {
    fn default() -> Self {
        Self::Crib
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MissionRecord {
    pub id: String,
    pub completed: bool,
    pub unlocked: bool,
    pub attempts: u16,
    pub completion_time_ms: u64,
    pub cash_rewarded: i32,
    pub respect_rewarded: i32,
    pub props_rewarded: i32,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ActivityRecord {
    pub id: String,
    pub completed_tiers: u32,
    pub best_tier: u8,
    pub cash_earned: i64,
    pub props_earned: i32,
}
#[derive(Clone, Debug, PartialEq)]
pub struct StrongholdRecord {
    pub id: String,
    pub captured: bool,
    pub owner: String,
    pub props: i32,
    pub cash: i32,
}
#[derive(Clone, Debug, PartialEq)]
pub struct CribRecord {
    pub id: String,
    pub navpoint: String,
    pub respawn_navpoint: String,
    pub garage_id: String,
    pub unlocked: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct WeaponState {
    pub id: String,
    pub owned: bool,
    pub equipped: bool,
    pub magazine: u16,
    pub reserve: u32,
}
#[derive(Clone, Debug, PartialEq)]
pub struct StoredVehicle {
    pub id: String,
    pub model: String,
    pub garage_id: String,
    pub colour: [f32; 4],
    pub damaged: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub enum StatValue {
    Integer(i64),
    Money(i64),
    Milliseconds(i64),
    Float(f32),
    Complex {
        completed: u32,
        total: u32,
        extra: Vec<u8>,
    },
}
#[derive(Clone, Debug, PartialEq)]
pub struct StatEntry {
    pub id: String,
    pub value: StatValue,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerState {
    pub position: [f32; 3],
    pub yaw: f32,
    pub health: f32,
    pub cash: i64,
    pub notoriety_police: f32,
    pub notoriety_gangs: BTreeMap<String, f32>,
    pub weapons: Vec<WeaponState>,
    pub current_vehicle: Option<String>,
}
impl Default for PlayerState {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            yaw: 0.0,
            health: 1000.0,
            cash: 0,
            notoriety_police: 0.0,
            notoriety_gangs: BTreeMap::new(),
            weapons: Vec::new(),
            current_vehicle: None,
        }
    }
}

/// Complete authoritative state.  Active mission/activity objects are
/// intentionally absent; the caller must finish/cancel them before saving.
#[derive(Clone, Debug, PartialEq)]
pub struct SaveGame {
    pub display_name: String,
    pub profile_id: String,
    pub engine_build_id: String,
    pub source: SaveSource,
    pub last_save_point_id: Option<String>,
    pub play_time_ms: u64,
    pub timestamp_ms: u64,
    pub sequence: u64,
    pub player: PlayerState,
    pub missions: Vec<MissionRecord>,
    pub activities: Vec<ActivityRecord>,
    pub unlocked_items: Vec<String>,
    pub strongholds: Vec<StrongholdRecord>,
    pub cribs: Vec<CribRecord>,
    pub vehicles: Vec<StoredVehicle>,
    pub stats: Vec<StatEntry>,
    pub time_of_day_minutes: u32,
    pub active_district: String,
    pub total_respect: i32,
    pub props: i32,
    pub unlocked_save_points: Vec<String>,
    /// play2: `PlayerLook::to_text` of the character creator (empty = default look).
    pub player_look: String,
}
impl Default for SaveGame {
    fn default() -> Self {
        Self {
            display_name: "New Save".into(),
            profile_id: String::new(),
            engine_build_id: String::new(),
            source: SaveSource::default(),
            last_save_point_id: None,
            play_time_ms: 0,
            timestamp_ms: 0,
            sequence: 0,
            player: PlayerState::default(),
            missions: Vec::new(),
            activities: Vec::new(),
            unlocked_items: Vec::new(),
            strongholds: Vec::new(),
            cribs: Vec::new(),
            vehicles: Vec::new(),
            stats: Vec::new(),
            time_of_day_minutes: 720,
            active_district: String::new(),
            total_respect: 0,
            props: 0,
            unlocked_save_points: Vec::new(),
            player_look: String::new(),
        }
    }
}

/// Errors returned for malformed bytes or failed filesystem operations.
#[derive(Debug)]
pub enum SaveError {
    Invalid(&'static str),
    UnsupportedVersion(u16),
    Bounds,
    Utf8,
    Checksum,
    DuplicateSection(u32),
    TooManyItems,
    Io(io::Error),
}
impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(s) => write!(f, "invalid save: {s}"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported save version {v}"),
            Self::Bounds => write!(f, "save bounds error"),
            Self::Utf8 => write!(f, "save text is not UTF-8"),
            Self::Checksum => write!(f, "save checksum mismatch"),
            Self::DuplicateSection(id) => write!(f, "duplicate section {id}"),
            Self::TooManyItems => write!(f, "save item limit exceeded"),
            Self::Io(e) => e.fmt(f),
        }
    }
}
impl std::error::Error for SaveError {}
impl From<io::Error> for SaveError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

#[derive(Default)]
struct W {
    b: Vec<u8>,
}
impl W {
    fn u8(&mut self, v: u8) {
        self.b.push(v)
    }
    fn u16(&mut self, v: u16) {
        self.b.extend_from_slice(&v.to_be_bytes())
    }
    fn u32(&mut self, v: u32) {
        self.b.extend_from_slice(&v.to_be_bytes())
    }
    fn u64(&mut self, v: u64) {
        self.b.extend_from_slice(&v.to_be_bytes())
    }
    fn i32(&mut self, v: i32) {
        self.u32(v as u32)
    }
    fn i64(&mut self, v: i64) {
        self.u64(v as u64)
    }
    fn f32(&mut self, v: f32) -> Result<(), SaveError> {
        if !v.is_finite() {
            return Err(SaveError::Invalid("non-finite float"));
        }
        self.u32(v.to_bits());
        Ok(())
    }
    fn bytes(&mut self, b: &[u8]) {
        self.b.extend_from_slice(b)
    }
    fn string(&mut self, s: &str) -> Result<(), SaveError> {
        if s.len() > u16::MAX as usize {
            return Err(SaveError::Invalid("string too long"));
        }
        self.u16(s.len() as u16);
        self.bytes(s.as_bytes());
        Ok(())
    }
    fn strings(&mut self, xs: &[String]) -> Result<(), SaveError> {
        count(xs.len(), &mut self.b)?;
        for x in xs {
            self.string(x)?;
        }
        Ok(())
    }
}
fn count(n: usize, out: &mut Vec<u8>) -> Result<(), SaveError> {
    if n > MAX_ITEMS || n > u32::MAX as usize {
        return Err(SaveError::TooManyItems);
    }
    out.extend_from_slice(&(n as u32).to_be_bytes());
    Ok(())
}

struct R<'a> {
    b: &'a [u8],
    p: usize,
}
fn fixed<const N: usize>(b: &[u8]) -> Result<[u8; N], SaveError> {
    b.try_into().map_err(|_| SaveError::Bounds)
}
impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], SaveError> {
        let e = self.p.checked_add(n).ok_or(SaveError::Bounds)?;
        if e > self.b.len() {
            return Err(SaveError::Bounds);
        }
        let x = &self.b[self.p..e];
        self.p = e;
        Ok(x)
    }
    fn u8(&mut self) -> Result<u8, SaveError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, SaveError> {
        Ok(u16::from_be_bytes(fixed(self.take(2)?)?))
    }
    fn u32(&mut self) -> Result<u32, SaveError> {
        Ok(u32::from_be_bytes(fixed(self.take(4)?)?))
    }
    fn u64(&mut self) -> Result<u64, SaveError> {
        Ok(u64::from_be_bytes(fixed(self.take(8)?)?))
    }
    fn i32(&mut self) -> Result<i32, SaveError> {
        Ok(self.u32()? as i32)
    }
    fn i64(&mut self) -> Result<i64, SaveError> {
        Ok(self.u64()? as i64)
    }
    fn f32(&mut self) -> Result<f32, SaveError> {
        let x = f32::from_bits(self.u32()?);
        if !x.is_finite() {
            return Err(SaveError::Invalid("non-finite float"));
        }
        Ok(x)
    }
    fn string(&mut self) -> Result<String, SaveError> {
        let n = self.u16()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| SaveError::Utf8)
    }
    fn strings(&mut self) -> Result<Vec<String>, SaveError> {
        let n = self.u32()? as usize;
        if n > MAX_ITEMS {
            return Err(SaveError::TooManyItems);
        }
        let mut a = Vec::with_capacity(n.min(1024));
        for _ in 0..n {
            a.push(self.string()?)
        }
        Ok(a)
    }
    fn done(&self) -> bool {
        self.p == self.b.len()
    }
}

fn put_vec3(w: &mut W, v: [f32; 3]) -> Result<(), SaveError> {
    for x in v {
        w.f32(x)?
    }
    Ok(())
}
fn get_vec3(r: &mut R<'_>) -> Result<[f32; 3], SaveError> {
    Ok([r.f32()?, r.f32()?, r.f32()?])
}
fn crc32(bytes: &[u8]) -> u32 {
    let mut c = !0u32;
    for &x in bytes {
        c ^= x as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xedb88320
            } else {
                c >> 1
            }
        }
    }
    !c
}

fn meta(s: &SaveGame) -> Result<Vec<u8>, SaveError> {
    let mut w = W::default();
    w.u16(1);
    w.string(&s.display_name)?;
    w.string(&s.profile_id)?;
    w.string(&s.engine_build_id)?;
    w.u8(s.source as u8);
    w.u8(0);
    w.u8(0);
    w.u8(0);
    w.string(s.last_save_point_id.as_deref().unwrap_or(""))?;
    w.u64(s.play_time_ms);
    w.u64(s.timestamp_ms);
    w.u64(s.sequence);
    Ok(w.b)
}
fn world(s: &SaveGame) -> Result<Vec<u8>, SaveError> {
    let mut w = W::default();
    w.u16(1);
    w.string(&s.active_district)?;
    w.u32(s.time_of_day_minutes.min(1439));
    w.i32(s.total_respect);
    w.i32(s.props);
    w.strings(&s.unlocked_save_points)?;
    count(s.strongholds.len(), &mut w.b)?;
    for x in &s.strongholds {
        w.string(&x.id)?;
        w.u8(x.captured as u8);
        w.string(&x.owner)?;
        w.i32(x.props);
        w.i32(x.cash)
    }
    Ok(w.b)
}
fn progression(s: &SaveGame) -> Result<Vec<u8>, SaveError> {
    let mut w = W::default();
    w.u16(2);
    count(s.missions.len(), &mut w.b)?;
    for x in &s.missions {
        w.string(&x.id)?;
        w.u8(x.completed as u8);
        w.u8(x.unlocked as u8);
        w.u16(x.attempts);
        w.u64(x.completion_time_ms);
        w.i32(x.cash_rewarded);
        w.i32(x.respect_rewarded);
        w.i32(x.props_rewarded)
    }
    count(s.activities.len(), &mut w.b)?;
    for x in &s.activities {
        w.string(&x.id)?;
        w.u32(x.completed_tiers);
        w.u8(x.best_tier);
        w.u8(0);
        w.u16(0);
        w.i64(x.cash_earned);
        w.i32(x.props_earned)
    }
    Ok(w.b)
}
fn player(s: &SaveGame) -> Result<Vec<u8>, SaveError> {
    let mut w = W::default();
    w.u16(2);
    put_vec3(&mut w, s.player.position)?;
    w.f32(s.player.yaw)?;
    w.f32(s.player.health)?;
    w.i64(s.player.cash);
    w.f32(s.player.notoriety_police)?;
    count(s.player.notoriety_gangs.len(), &mut w.b)?;
    for (x, v) in &s.player.notoriety_gangs {
        w.string(x)?;
        w.f32(*v)?
    }
    w.string(s.player.current_vehicle.as_deref().unwrap_or(""))?;
    Ok(w.b)
}
fn inventory(s: &SaveGame) -> Result<Vec<u8>, SaveError> {
    let mut w = W::default();
    w.u16(1);
    count(s.player.weapons.len(), &mut w.b)?;
    for x in &s.player.weapons {
        w.string(&x.id)?;
        w.u8(x.owned as u8);
        w.u8(x.equipped as u8);
        w.u16(x.magazine);
        w.u32(x.reserve)
    }
    w.strings(&s.unlocked_items)?;
    Ok(w.b)
}
fn vehicles(s: &SaveGame) -> Result<Vec<u8>, SaveError> {
    let mut w = W::default();
    w.u16(1);
    count(s.vehicles.len(), &mut w.b)?;
    for x in &s.vehicles {
        w.string(&x.id)?;
        w.string(&x.model)?;
        w.string(&x.garage_id)?;
        for c in x.colour {
            w.f32(c)?
        }
        w.u8(x.damaged as u8)
    }
    Ok(w.b)
}
fn stats(s: &SaveGame) -> Result<Vec<u8>, SaveError> {
    let mut w = W::default();
    w.u16(1);
    count(s.stats.len(), &mut w.b)?;
    for x in &s.stats {
        w.string(&x.id)?;
        match &x.value {
            StatValue::Integer(v) => {
                w.u8(0);
                w.i64(*v)
            }
            StatValue::Money(v) => {
                w.u8(1);
                w.i64(*v)
            }
            StatValue::Milliseconds(v) => {
                w.u8(2);
                w.i64(*v)
            }
            StatValue::Float(v) => {
                w.u8(3);
                w.f32(*v)?
            }
            StatValue::Complex {
                completed,
                total,
                extra,
            } => {
                w.u8(4);
                w.u32(*completed);
                w.u32(*total);
                count(extra.len(), &mut w.b)?;
                w.bytes(extra)
            }
        }
    }
    Ok(w.b)
}
fn cribs(s: &SaveGame) -> Result<Vec<u8>, SaveError> {
    let mut w = W::default();
    w.u16(1);
    count(s.cribs.len(), &mut w.b)?;
    for x in &s.cribs {
        w.string(&x.id)?;
        w.string(&x.navpoint)?;
        w.string(&x.respawn_navpoint)?;
        w.string(&x.garage_id)?;
        w.u8(x.unlocked as u8)
    }
    Ok(w.b)
}

fn look(s: &SaveGame) -> Result<Vec<u8>, SaveError> {
    let mut w = W::default();
    w.u16(1);
    let lines: Vec<String> = s.player_look.split('\n').map(str::to_owned).collect();
    w.strings(&lines)?;
    Ok(w.b)
}

fn read_look(s: &mut SaveGame, b: &[u8]) -> Result<(), SaveError> {
    let mut r = R { b, p: 0 };
    let _ = r.u16()?;
    s.player_look = r.strings()?.join("\n");
    Ok(())
}

/// Serialize one save to the checksummed `SRS1` format.
pub fn encode(save: &SaveGame) -> Result<Vec<u8>, SaveError> {
    let sections = [
        (META, meta(save)?),
        (WORLD, world(save)?),
        (PROGRESSION, progression(save)?),
        (PLAYER, player(save)?),
        (INVENTORY, inventory(save)?),
        (VEHICLE, vehicles(save)?),
        (STATS, stats(save)?),
        (CRIBS, cribs(save)?),
        (LOOK, look(save)?),
    ];
    let dir = HEADER_SIZE + sections.len() * DIRECTORY_ENTRY_SIZE;
    let mut out = vec![0; dir];
    out[0..4].copy_from_slice(&MAGIC);
    out[4..6].copy_from_slice(&CURRENT_VERSION.to_be_bytes());
    out[8..12].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
    out[12..16].copy_from_slice(&(sections.len() as u32).to_be_bytes());
    out[16..24].copy_from_slice(&save.sequence.to_be_bytes());
    out[24..32].copy_from_slice(&save.timestamp_ms.to_be_bytes());
    out[32..36].copy_from_slice(&(HEADER_SIZE as u32).to_be_bytes());
    out[36..40].copy_from_slice(&((sections.len() * DIRECTORY_ENTRY_SIZE) as u32).to_be_bytes());
    let mut pos = dir as u32;
    for (i, (id, data)) in sections.iter().enumerate() {
        let d = HEADER_SIZE + i * DIRECTORY_ENTRY_SIZE;
        out[d..d + 4].copy_from_slice(&id.to_be_bytes());
        out[d + 8..d + 12].copy_from_slice(&pos.to_be_bytes());
        out[d + 12..d + 16].copy_from_slice(&(data.len() as u32).to_be_bytes());
        out[d + 16..d + 20].copy_from_slice(&crc32(data).to_be_bytes());
        out.extend_from_slice(data);
        pos = pos
            .checked_add(data.len() as u32)
            .ok_or(SaveError::Bounds)?
    }
    out[40..44].copy_from_slice(&(dir as u32).to_be_bytes());
    out[44..48].copy_from_slice(&0u32.to_be_bytes());
    let c = crc32(&out);
    out[44..48].copy_from_slice(&c.to_be_bytes());
    Ok(out)
}

fn section<'a>(map: &mut BTreeMap<u32, &'a [u8]>, id: u32, b: &'a [u8]) -> Result<(), SaveError> {
    if map.insert(id, b).is_some() {
        return Err(SaveError::DuplicateSection(id));
    }
    Ok(())
}
fn read_meta(s: &mut SaveGame, b: &[u8], version: u16) -> Result<(), SaveError> {
    let mut r = R { b, p: 0 };
    let _sv = r.u16()?;
    s.display_name = r.string()?;
    s.profile_id = r.string()?;
    s.engine_build_id = r.string()?;
    s.source = match r.u8()? {
        0 => SaveSource::Crib,
        1 => SaveSource::Church,
        2 => SaveSource::Stronghold,
        3 => SaveSource::PauseMenu,
        _ => return Err(SaveError::Invalid("source")),
    };
    r.take(3)?;
    let p = r.string()?;
    s.last_save_point_id = if p.is_empty() { None } else { Some(p) };
    s.play_time_ms = r.u64()?;
    if version >= 2 {
        s.timestamp_ms = r.u64()?;
        s.sequence = r.u64()?
    }
    if version >= 2 && !r.done() {
        return Err(SaveError::Invalid("meta trailing bytes"));
    }
    Ok(())
}
fn read_world(s: &mut SaveGame, b: &[u8]) -> Result<(), SaveError> {
    let mut r = R { b, p: 0 };
    let _ = r.u16()?;
    s.active_district = r.string()?;
    s.time_of_day_minutes = r.u32()?.min(1439);
    s.total_respect = r.i32()?;
    s.props = r.i32()?;
    s.unlocked_save_points = r.strings()?;
    let n = r.u32()? as usize;
    if n > MAX_ITEMS {
        return Err(SaveError::TooManyItems);
    }
    for _ in 0..n {
        s.strongholds.push(StrongholdRecord {
            id: r.string()?,
            captured: r.u8()? != 0,
            owner: r.string()?,
            props: r.i32()?,
            cash: r.i32()?,
        })
    }
    if !r.done() {
        return Err(SaveError::Invalid("world trailing bytes"));
    }
    Ok(())
}
fn read_progression(s: &mut SaveGame, b: &[u8]) -> Result<(), SaveError> {
    let mut r = R { b, p: 0 };
    let _sv = r.u16()?;
    let n = r.u32()? as usize;
    if n > MAX_ITEMS {
        return Err(SaveError::TooManyItems);
    }
    for _ in 0..n {
        s.missions.push(MissionRecord {
            id: r.string()?,
            completed: r.u8()? != 0,
            unlocked: r.u8()? != 0,
            attempts: r.u16()?,
            completion_time_ms: r.u64()?,
            cash_rewarded: r.i32()?,
            respect_rewarded: r.i32()?,
            props_rewarded: r.i32()?,
        })
    }
    let n = r.u32()? as usize;
    if n > MAX_ITEMS {
        return Err(SaveError::TooManyItems);
    }
    for _ in 0..n {
        s.activities.push(ActivityRecord {
            id: r.string()?,
            completed_tiers: r.u32()?,
            best_tier: {
                let x = r.u8()?;
                r.take(3)?;
                x
            },
            cash_earned: r.i64()?,
            props_earned: r.i32()?,
        })
    }
    if !r.done() {
        return Err(SaveError::Invalid("progression trailing bytes"));
    }
    Ok(())
}
fn read_player(s: &mut SaveGame, b: &[u8], version: u16) -> Result<(), SaveError> {
    let mut r = R { b, p: 0 };
    let _sv = r.u16()?;
    s.player.position = get_vec3(&mut r)?;
    s.player.yaw = r.f32()?;
    s.player.health = r.f32()?;
    s.player.cash = r.i64()?;
    s.player.notoriety_police = r.f32()?;
    let n = r.u32()? as usize;
    if n > MAX_ITEMS {
        return Err(SaveError::TooManyItems);
    }
    for _ in 0..n {
        s.player.notoriety_gangs.insert(r.string()?, r.f32()?);
    }
    let v = r.string()?;
    s.player.current_vehicle = if v.is_empty() { None } else { Some(v) };
    if version == 1 {
        s.timestamp_ms = 0
    }
    s.player.health = s.player.health.clamp(0.0, 1000.0);
    if !r.done() {
        return Err(SaveError::Invalid("player trailing bytes"));
    }
    Ok(())
}
fn read_inventory(s: &mut SaveGame, b: &[u8]) -> Result<(), SaveError> {
    let mut r = R { b, p: 0 };
    let _ = r.u16()?;
    let n = r.u32()? as usize;
    if n > MAX_ITEMS {
        return Err(SaveError::TooManyItems);
    }
    for _ in 0..n {
        s.player.weapons.push(WeaponState {
            id: r.string()?,
            owned: r.u8()? != 0,
            equipped: r.u8()? != 0,
            magazine: r.u16()?,
            reserve: r.u32()?,
        })
    }
    s.unlocked_items = r.strings()?;
    if !r.done() {
        return Err(SaveError::Invalid("inventory trailing bytes"));
    }
    Ok(())
}
fn read_vehicles(s: &mut SaveGame, b: &[u8]) -> Result<(), SaveError> {
    let mut r = R { b, p: 0 };
    let _ = r.u16()?;
    let n = r.u32()? as usize;
    if n > MAX_ITEMS {
        return Err(SaveError::TooManyItems);
    }
    for _ in 0..n {
        s.vehicles.push(StoredVehicle {
            id: r.string()?,
            model: r.string()?,
            garage_id: r.string()?,
            colour: [r.f32()?, r.f32()?, r.f32()?, r.f32()?],
            damaged: r.u8()? != 0,
        })
    }
    if !r.done() {
        return Err(SaveError::Invalid("vehicle trailing bytes"));
    }
    Ok(())
}
fn read_stats(s: &mut SaveGame, b: &[u8]) -> Result<(), SaveError> {
    let mut r = R { b, p: 0 };
    let _ = r.u16()?;
    let n = r.u32()? as usize;
    if n > MAX_ITEMS {
        return Err(SaveError::TooManyItems);
    }
    for _ in 0..n {
        let id = r.string()?;
        let value = match r.u8()? {
            0 => StatValue::Integer(r.i64()?),
            1 => StatValue::Money(r.i64()?),
            2 => StatValue::Milliseconds(r.i64()?),
            3 => StatValue::Float(r.f32()?),
            4 => {
                let c = r.u32()?;
                let t = r.u32()?;
                let n = r.u32()? as usize;
                if n > MAX_FILE_BYTES {
                    return Err(SaveError::Bounds);
                }
                StatValue::Complex {
                    completed: c,
                    total: t,
                    extra: r.take(n)?.to_vec(),
                }
            }
            _ => return Err(SaveError::Invalid("stat type")),
        };
        s.stats.push(StatEntry { id, value })
    }
    if !r.done() {
        return Err(SaveError::Invalid("stats trailing bytes"));
    }
    Ok(())
}
fn read_cribs(s: &mut SaveGame, b: &[u8]) -> Result<(), SaveError> {
    let mut r = R { b, p: 0 };
    let _ = r.u16()?;
    let n = r.u32()? as usize;
    if n > MAX_ITEMS {
        return Err(SaveError::TooManyItems);
    }
    for _ in 0..n {
        s.cribs.push(CribRecord {
            id: r.string()?,
            navpoint: r.string()?,
            respawn_navpoint: r.string()?,
            garage_id: r.string()?,
            unlocked: r.u8()? != 0,
        })
    }
    if !r.done() {
        return Err(SaveError::Invalid("crib trailing bytes"));
    }
    Ok(())
}

/// Parse and validate a save from an in-memory byte slice.
pub fn decode(bytes: &[u8]) -> Result<SaveGame, SaveError> {
    if bytes.len() < HEADER_SIZE || bytes.len() > MAX_FILE_BYTES {
        return Err(SaveError::Bounds);
    }
    if bytes[0..4] != MAGIC {
        return Err(SaveError::Invalid("magic"));
    }
    let version = u16::from_be_bytes(fixed(&bytes[4..6])?);
    if !(MIN_VERSION..=CURRENT_VERSION).contains(&version) {
        return Err(SaveError::UnsupportedVersion(version));
    }
    let hs = u32::from_be_bytes(fixed(&bytes[8..12])?) as usize;
    if hs < HEADER_SIZE || hs > bytes.len() {
        return Err(SaveError::Bounds);
    }
    let count = u32::from_be_bytes(fixed(&bytes[12..16])?) as usize;
    if count > MAX_ITEMS {
        return Err(SaveError::TooManyItems);
    }
    let doff = u32::from_be_bytes(fixed(&bytes[32..36])?) as usize;
    let dsize = u32::from_be_bytes(fixed(&bytes[36..40])?) as usize;
    let poff = u32::from_be_bytes(fixed(&bytes[40..44])?) as usize;
    if doff < hs
        || dsize
            != count
                .checked_mul(DIRECTORY_ENTRY_SIZE)
                .ok_or(SaveError::Bounds)?
        || doff.checked_add(dsize).ok_or(SaveError::Bounds)? != poff
        || poff > bytes.len()
    {
        return Err(SaveError::Bounds);
    }
    let expected = u32::from_be_bytes(fixed(&bytes[44..48])?);
    let mut checked = bytes.to_vec();
    checked[44..48].fill(0);
    if crc32(&checked) != expected {
        return Err(SaveError::Checksum);
    }
    let mut sections = BTreeMap::new();
    for i in 0..count {
        let d = doff + i * DIRECTORY_ENTRY_SIZE;
        let id = u32::from_be_bytes(fixed(&bytes[d..d + 4])?);
        let off = u32::from_be_bytes(fixed(&bytes[d + 8..d + 12])?) as usize;
        let len = u32::from_be_bytes(fixed(&bytes[d + 12..d + 16])?) as usize;
        let c = u32::from_be_bytes(fixed(&bytes[d + 16..d + 20])?);
        let end = off.checked_add(len).ok_or(SaveError::Bounds)?;
        if off < poff || end > bytes.len() || crc32(&bytes[off..end]) != c {
            return Err(SaveError::Checksum);
        }
        section(&mut sections, id, &bytes[off..end])?
    }
    let mut s = SaveGame::default();
    s.sequence = u64::from_be_bytes(fixed(&bytes[16..24])?);
    s.timestamp_ms = u64::from_be_bytes(fixed(&bytes[24..32])?);
    for (id, b) in sections {
        match id {
            META => read_meta(&mut s, b, version)?,
            WORLD => read_world(&mut s, b)?,
            PROGRESSION => read_progression(&mut s, b)?,
            PLAYER => read_player(&mut s, b, version)?,
            INVENTORY => read_inventory(&mut s, b)?,
            VEHICLE => read_vehicles(&mut s, b)?,
            STATS => read_stats(&mut s, b)?,
            CRIBS => read_cribs(&mut s, b)?,
            LOOK => read_look(&mut s, b)?,
            _ => {}
        }
    }
    Ok(s)
}

/// Slot manager used by the menu/executable.  Slot indexes 0..=2 are normal
/// slots; autosave is a separate file and never overwrites a manual slot.
pub struct SaveStore {
    root: PathBuf,
}
impl SaveStore {
    pub fn next_to_exe(exe: impl AsRef<Path>) -> Result<Self, SaveError> {
        let p = exe
            .as_ref()
            .parent()
            .ok_or(SaveError::Invalid("exe has no parent"))?;
        Ok(Self::new(p.join("saves")))
    }
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn path(&self, slot: u8) -> Result<PathBuf, SaveError> {
        if slot > 2 {
            return Err(SaveError::Invalid("slot must be 0..2"));
        }
        Ok(self.root.join(format!("save_{slot:02}.srs")))
    }
    pub fn autosave_path(&self) -> PathBuf {
        self.root.join("autosave.srs")
    }
    pub fn load(&self, slot: u8) -> Result<Option<SaveGame>, SaveError> {
        let p = self.path(slot)?;
        read_optional(&p)
    }
    pub fn load_autosave(&self) -> Result<Option<SaveGame>, SaveError> {
        read_optional(&self.autosave_path())
    }
    pub fn save(&self, slot: u8, save: &SaveGame) -> Result<(), SaveError> {
        let p = self.path(slot)?;
        write_atomic(&p, save)
    }
    pub fn save_autosave(&self, save: &SaveGame) -> Result<(), SaveError> {
        write_atomic(&self.autosave_path(), save)
    }
    pub fn list(&self) -> Result<Vec<(u8, SaveGame)>, SaveError> {
        let mut out = Vec::new();
        for i in 0..3 {
            if let Some(s) = self.load(i)? {
                out.push((i, s))
            }
        }
        Ok(out)
    }
}
fn read_optional(path: &Path) -> Result<Option<SaveGame>, SaveError> {
    match fs::read(path) {
        Ok(b) => decode(&b).map(Some),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn write_atomic(path: &Path, save: &SaveGame) -> Result<(), SaveError> {
    let bytes = encode(save)?;
    fs::create_dir_all(
        path.parent()
            .ok_or(SaveError::Invalid("save path has no parent"))?,
    )?;
    let mut tmp = path.to_owned();
    tmp.set_extension("srs.tmp");
    fs::write(&tmp, &bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Returns the stable default save locations evidenced by the shipped CTS/Lua.
/// Runtime world data may add captured strongholds after their save trigger is
/// enabled; these records are not fabricated here.
pub fn stock_save_points() -> Vec<SavePoint> {
    vec![
        SavePoint {
            id: "barrio_crib".into(),
            navpoint: "barrio_$crib_save000".into(),
            kind: SavePointKind::Crib,
            unlocked: true,
            position: [0.0; 3],
        },
        SavePoint {
            id: "saints_row_church".into(),
            navpoint: "amb_saintsrow_churchint1".into(),
            kind: SavePointKind::Church,
            unlocked: true,
            position: [0.0; 3],
        },
    ]
}

/// Mission success hook: apply a reward exactly once and request autosave.
pub fn autosave_after_mission_success(
    store: &SaveStore,
    save: &mut SaveGame,
    mission_id: &str,
    cash: i32,
    respect: i32,
    props: i32,
    now_ms: u64,
) -> Result<bool, SaveError> {
    if let Some(m) = save
        .missions
        .iter_mut()
        .find(|m| m.id.eq_ignore_ascii_case(mission_id))
    {
        if m.completed {
            return Ok(false);
        }
        m.completed = true;
        m.completion_time_ms = now_ms;
        m.cash_rewarded = cash;
        m.respect_rewarded = respect;
        m.props_rewarded = props
    } else {
        save.missions.push(MissionRecord {
            id: mission_id.to_owned(),
            completed: true,
            unlocked: false,
            attempts: 1,
            completion_time_ms: now_ms,
            cash_rewarded: cash,
            respect_rewarded: respect,
            props_rewarded: props,
        })
    }
    save.props = save.props.saturating_add(props);
    save.total_respect = save.total_respect.saturating_add(respect);
    save.player.cash = save.player.cash.saturating_add(i64::from(cash));
    save.timestamp_ms = now_ms;
    save.sequence = save.sequence.saturating_add(1);
    store.save_autosave(save)?;
    Ok(true)
}

/// Current Unix time in milliseconds for callers that do not have a clock.
pub fn unix_time_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|x| x.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> SaveGame {
        let mut s = SaveGame::default();
        s.display_name = "Round trip".into();
        s.profile_id = "p1".into();
        s.engine_build_id = "test".into();
        s.source = SaveSource::Crib;
        s.last_save_point_id = Some("barrio_crib".into());
        s.timestamp_ms = 42;
        s.sequence = 7;
        s.player.position = [1.0, 2.0, 3.0];
        s.player.health = 875.0;
        s.player.cash = 1234;
        s.player.current_vehicle = Some("car01".into());
        s.player.weapons.push(WeaponState {
            id: "glock21c".into(),
            owned: true,
            equipped: true,
            magazine: 12,
            reserve: 96,
        });
        s.player.notoriety_gangs.insert("los_carnales".into(), 75.0);
        s.missions.push(MissionRecord {
            id: "lc01".into(),
            completed: true,
            unlocked: false,
            attempts: 1,
            completion_time_ms: 40,
            cash_rewarded: 100,
            respect_rewarded: 50,
            props_rewarded: 0,
        });
        s.activities.push(ActivityRecord {
            id: "lc_racing01".into(),
            completed_tiers: 3,
            best_tier: 2,
            cash_earned: 500,
            props_earned: 20,
        });
        s.unlocked_items.push("weapon_glock21c".into());
        s.vehicles.push(StoredVehicle {
            id: "car01".into(),
            model: "car_2dr_sports05".into(),
            garage_id: "barrio".into(),
            colour: [1.0, 0.2, 0.1, 1.0],
            damaged: false,
        });
        s.stats.push(StatEntry {
            id: "cash_earned".into(),
            value: StatValue::Money(500),
        });
        s.cribs.push(CribRecord {
            id: "barrio".into(),
            navpoint: "barrio_$crib_save000".into(),
            respawn_navpoint: "barrio_$crib_save000".into(),
            garage_id: "barrio".into(),
            unlocked: true,
        });
        s
    }
    #[test]
    fn round_trip() {
        let s = sample();
        assert_eq!(decode(&encode(&s).unwrap()).unwrap(), s)
    }
    #[test]
    fn corrupt_file_rejected() {
        let s = sample();
        let mut b = encode(&s).unwrap();
        b[100] ^= 0x40;
        assert!(matches!(decode(&b), Err(SaveError::Checksum)))
    }
    #[test]
    fn truncation_rejected() {
        let b = encode(&sample()).unwrap();
        assert!(decode(&b[..b.len() - 1]).is_err())
    }
    #[test]
    fn header_round_trip_is_stable() {
        let s = sample();
        let b = encode(&s).unwrap();
        assert_eq!(&b[0..4], b"SRS1");
        assert_eq!(
            u16::from_be_bytes(b[4..6].try_into().unwrap()),
            CURRENT_VERSION
        );
        assert!(decode(&b).is_ok())
    }
    #[test]
    fn unknown_section_is_skipped() {
        let mut b = encode(&sample()).unwrap();
        // Re-label META as a future section while retaining its valid payload
        // and per-section checksum.  The decoder must ignore it, not fail.
        b[0x30..0x34].copy_from_slice(&999u32.to_be_bytes());
        b[44..48].fill(0);
        let checksum = crc32(&b);
        b[44..48].copy_from_slice(&checksum.to_be_bytes());
        let loaded = decode(&b).unwrap();
        assert_eq!(loaded.player.health, sample().player.health);
        assert_eq!(loaded.display_name, "New Save");
    }
    #[test]
    fn version_one_upgrade_defaults_timestamp() {
        let s = sample();
        let mut b = encode(&s).unwrap();
        b[4..6].copy_from_slice(&1u16.to_be_bytes());
        b[44..48].fill(0);
        let c = crc32(&b);
        b[44..48].copy_from_slice(&c.to_be_bytes());
        let x = decode(&b).unwrap();
        assert_eq!(x.timestamp_ms, 0);
        assert_eq!(x.sequence, s.sequence)
    }
    #[test]
    fn mission_success_is_one_shot() {
        let root = std::env::temp_dir().join(format!("sr-save-test-{}", unix_time_ms()));
        let store = SaveStore::new(&root);
        let mut s = sample();
        assert!(autosave_after_mission_success(&store, &mut s, "new01", 1, 2, 3, 9).unwrap());
        assert!(!autosave_after_mission_success(&store, &mut s, "new01", 1, 2, 3, 10).unwrap());
        assert!(store.load_autosave().unwrap().is_some());
    }
    #[test]
    fn path_rejects_fourth_slot() {
        assert!(SaveStore::new("x").path(3).is_err())
    }
}
