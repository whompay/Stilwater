// SPDX-License-Identifier: Apache-2.0
//! Notoriety points, decay, response dispatch, and faction spawn selection.

use crate::data::{
    EventRules, NotorietyLevelDef, NotorietyTables, SpawnLevelDef, SpawnProfileDef,
    SpawnResourceDef, WeaponChoiceDef,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Faction {
    Police,
    LosCarnales,
    ViceKings,
    Rollers,
}
impl Faction {
    pub const ALL: [Self; 4] = [
        Self::Police,
        Self::LosCarnales,
        Self::ViceKings,
        Self::Rollers,
    ];
    pub fn table_name(self) -> &'static str {
        match self {
            Self::Police => "police",
            Self::LosCarnales => "los carnales",
            Self::ViceKings => "vice lords",
            Self::Rollers => "rollers",
        }
    }
    pub fn script_name(self) -> &'static str {
        match self {
            Self::Police => "police",
            Self::LosCarnales => "los_carnales",
            Self::ViceKings => "vice_kings",
            Self::Rollers => "rollers",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NotorietyEvent {
    Burglary,
    Carjacking,
    CivilianAssault,
    CivilianShooting,
    CivilianKill,
    ElTrainExplosion,
    ElTrainDestroy,
    GangAlert,
    GangAssault,
    GangKill,
    GangShooting,
    GenericGang,
    GenericPolice,
    GovernmentCarTheft,
    GovernmentCarDestroy,
    HelicopterDestroy,
    PoliceAlert,
    PoliceAssault,
    PoliceShooting,
    PoliceKill,
    Robbery,
    Tagging,
    CarAssault,
    FirearmDischarge,
}
impl NotorietyEvent {
    pub fn name(self) -> &'static str {
        match self {
            Self::Burglary => "burglary",
            Self::Carjacking => "carjacking",
            Self::CivilianAssault => "civilian assault",
            Self::CivilianShooting => "civilian shooting",
            Self::CivilianKill => "civilian kill",
            Self::ElTrainExplosion => "el train explosion",
            Self::ElTrainDestroy => "el train destroy",
            Self::GangAlert => "gang alert",
            Self::GangAssault => "gang assault",
            Self::GangKill => "gang kill",
            Self::GangShooting => "gang shooting",
            Self::GenericGang => "generic gang",
            Self::GenericPolice => "generic police",
            Self::GovernmentCarTheft => "government car theft",
            Self::GovernmentCarDestroy => "government car destroy",
            Self::HelicopterDestroy => "helicopter destroy",
            Self::PoliceAlert => "police alert",
            Self::PoliceAssault => "police assault",
            Self::PoliceShooting => "police shooting",
            Self::PoliceKill => "police kill",
            Self::Robbery => "robbery",
            Self::Tagging => "tagging",
            Self::CarAssault => "car assault",
            Self::FirearmDischarge => "firearm discharge",
        }
    }
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "burglary" => Some(Self::Burglary),
            "carjacking" => Some(Self::Carjacking),
            "civilian assault" => Some(Self::CivilianAssault),
            "civilian shooting" => Some(Self::CivilianShooting),
            "civilian kill" => Some(Self::CivilianKill),
            "el train explosion" => Some(Self::ElTrainExplosion),
            "el train destroy" => Some(Self::ElTrainDestroy),
            "gang alert" => Some(Self::GangAlert),
            "gang assault" => Some(Self::GangAssault),
            "gang kill" => Some(Self::GangKill),
            "gang shooting" => Some(Self::GangShooting),
            "generic gang" => Some(Self::GenericGang),
            "generic police" => Some(Self::GenericPolice),
            "government car theft" => Some(Self::GovernmentCarTheft),
            "government car destroy" => Some(Self::GovernmentCarDestroy),
            "helicopter destroy" => Some(Self::HelicopterDestroy),
            "police alert" => Some(Self::PoliceAlert),
            "police assault" => Some(Self::PoliceAssault),
            "police shooting" => Some(Self::PoliceShooting),
            "police kill" => Some(Self::PoliceKill),
            "robbery" => Some(Self::Robbery),
            "tagging" => Some(Self::Tagging),
            "car assault" => Some(Self::CarAssault),
            "firearm discharge" => Some(Self::FirearmDischarge),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchChannel {
    Ordinary,
    Roadblock,
    Helicopter,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResponseResource {
    pub level: u8,
    pub chance: f32,
    pub tag_name: String,
    pub npc_name: String,
    pub vehicle_name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResponseProfile {
    pub faction: Faction,
    pub ordinary: Option<SpawnProfileDef>,
    pub roadblock: Option<SpawnProfileDef>,
    pub helicopter: Option<SpawnProfileDef>,
}
impl ResponseProfile {
    pub fn default_named(faction: Faction) -> Self {
        Self {
            faction,
            ordinary: None,
            roadblock: None,
            helicopter: None,
        }
    }
    pub fn install(&mut self, channel: &str, profile: SpawnProfileDef) {
        match channel {
            "ordinary" => self.ordinary = Some(profile),
            "roadblock" => self.roadblock = Some(profile),
            "helicopter" => self.helicopter = Some(profile),
            _ => {}
        }
    }
    pub fn profile(&self, channel: DispatchChannel) -> Option<&SpawnProfileDef> {
        match channel {
            DispatchChannel::Ordinary => self.ordinary.as_ref(),
            DispatchChannel::Roadblock => self.roadblock.as_ref(),
            DispatchChannel::Helicopter => self.helicopter.as_ref(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DispatchRequest {
    pub faction: Faction,
    pub level: u8,
    pub channel: DispatchChannel,
    pub due_seconds: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpawnRequest {
    pub dispatch: DispatchRequest,
    pub npc_name: String,
    pub vehicle_name: String,
    pub tag_name: String,
    pub weapon_name: Option<String>,
    pub max_vehicle_occupants: u32,
    pub max_vehicles: u32,
    pub npc_cap: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NotorietyState {
    pub points: f32,
    pub level: u8,
    pub min_points: f32,
    pub max_points: Option<f32>,
    pub detected: bool,
    pub force_no_spawn: bool,
    pub desired_vehicle_count: Option<u32>,
    pub last_increase_seconds: Option<f32>,
    pub next_decay_seconds: f32,
    pub next_spawn_seconds: f32,
}
impl Default for NotorietyState {
    fn default() -> Self {
        Self {
            points: 0.0,
            level: 0,
            min_points: 0.0,
            max_points: None,
            detected: false,
            force_no_spawn: false,
            desired_vehicle_count: None,
            last_increase_seconds: None,
            next_decay_seconds: f32::INFINITY,
            next_spawn_seconds: f32::INFINITY,
        }
    }
}

#[derive(Clone, Debug)]
struct PendingEvent {
    faction: Faction,
    event: NotorietyEvent,
    due_seconds: f32,
    witnessed: bool, // cops147 NOTOR147: detection state when the event happened
    mult: f32, // gang175 NOTOR175: points factor (rocket launcher 3)
}

#[derive(Clone, Debug)]
pub struct Notoriety {
    pub tables: NotorietyTables,
    pub states: BTreeMap<Faction, NotorietyState>,
    pub responses: BTreeMap<Faction, ResponseProfile>,
    pending: Vec<PendingEvent>,
    pub deterministic_seed: u64,
    /// cops147 NOTOR147 (#264): retail event rules (exe sub_821D2840 / sub_821D2178), set by the game
    /// (STILWATER_NOTOR147, default ON there); false = old reading (tests / tools).
    pub retail147: bool,
}

impl Default for Notoriety {
    fn default() -> Self {
        let tables = NotorietyTables::retail_defaults();
        Self::new(tables)
    }
}

impl Notoriety {
    pub fn new(tables: NotorietyTables) -> Self {
        let responses = tables.response_profiles();
        let states = Faction::ALL
            .into_iter()
            .map(|f| (f, NotorietyState::default()))
            .collect();
        Self {
            tables,
            states,
            responses,
            pending: Vec::new(),
            deterministic_seed: 0x5341_494E_5453_3152,
            retail147: false, // cops147
        }
    }

    pub fn from_tables(tables: &NotorietyTables) -> Self {
        Self::new(tables.clone())
    }
    pub fn state(&self, faction: Faction) -> &NotorietyState {
        self.states
            .get(&faction)
            .expect("all factions are initialized")
    }
    pub fn state_mut(&mut self, faction: Faction) -> &mut NotorietyState {
        self.states.entry(faction).or_default()
    }
    pub fn level_for(&self, points: f32) -> u8 {
        self.tables
            .levels
            .iter()
            .filter(|l| points >= l.limit)
            .max_by_key(|l| l.level)
            .map(|l| l.level)
            .unwrap_or(0)
    }
    fn level_def(&self, level: u8) -> NotorietyLevelDef {
        self.tables
            .levels
            .iter()
            .find(|l| l.level == level)
            .copied()
            .unwrap_or(NotorietyLevelDef {
                level,
                limit: 0.0,
                first_decay_seconds: 0.0,
                decay_rate_points_per_second: 0.0,
                roadblock_spawn_min_seconds: None,
                roadblock_spawn_max_seconds: None,
            })
    }
    fn bounded(&self, faction: Faction, points: f32) -> f32 {
        let state = self.state(faction);
        points
            .max(state.min_points)
            .min(state.max_points.unwrap_or(f32::INFINITY))
            .max(0.0)
    }

    pub fn set_detected(&mut self, faction: Faction, detected: bool) {
        self.state_mut(faction).detected = detected;
    }
    pub fn set_min(&mut self, faction: Faction, min_points: f32, now: f32) {
        let p = self.state(faction).points.max(min_points);
        {
            let state = self.state_mut(faction);
            state.min_points = min_points.max(0.0);
        }
        self.set_points(faction, p, now);
    }
    pub fn set_max(&mut self, faction: Faction, max_points: Option<f32>, now: f32) {
        {
            let state = self.state_mut(faction);
            state.max_points = max_points.map(|v| v.max(0.0));
        }
        let p = self.state(faction).points;
        self.set_points(faction, p, now);
    }
    pub fn set_points(&mut self, faction: Faction, points: f32, now: f32) {
        let bounded = self.bounded(faction, points);
        let level = self.level_for(bounded);
        let first = self.level_def(level).first_decay_seconds;
        let state = self.state_mut(faction);
        state.points = bounded;
        state.level = level;
        state.last_increase_seconds = Some(now);
        state.next_decay_seconds = now + first;
        if level < 2 {
            state.next_spawn_seconds = f32::INFINITY;
        } else if !state.next_spawn_seconds.is_finite() {
            state.next_spawn_seconds = now;
        }
    }
    pub fn add_points(&mut self, faction: Faction, points: f32, now: f32) {
        let old = self.state(faction).points;
        self.set_points(faction, old + points.max(0.0), now);
    }
    pub fn get_points(&self, faction: Faction) -> f32 {
        self.state(faction).points
    }
    pub fn get_level(&self, faction: Faction) -> u8 {
        self.state(faction).level
    }
    pub fn reset(&mut self, faction: Faction, now: f32) {
        let min = self.state(faction).min_points;
        self.set_points(faction, min, now);
        self.state_mut(faction).detected = false;
    }

    /// gang175 NOTOR175 (#264): retail sub_821D2468: a repeated / capped event only restarts the decay delay of the current level.
    pub fn refresh175(&mut self, faction: Faction, now: f32) {
        let first = self.level_def(self.state(faction).level).first_decay_seconds;
        if self.state(faction).points > 0.0 { self.state_mut(faction).next_decay_seconds = now + first; }
    }

    /// gang175 NOTOR175: `add_event` with the retail sender's flags: `mult` = 3 for rocket launchers (sub_821D2840 r7), `detected`
    /// forced for police / gang victims.
    pub fn add_event175(&mut self, faction: Faction, event: NotorietyEvent, now: f32, detected: bool, mult: f32) -> bool {
        self.refresh175(faction, now);
        let ok = self.add_event(faction, event, now);
        if ok && let Some(p) = self.pending.last_mut() { p.mult = mult; p.witnessed |= detected; }
        ok
    }

    /// Queue a retail activity. The XTBL delay is milliseconds and is stored
    /// as seconds. The actual point addition occurs in `tick`.
    pub fn add_event(&mut self, faction: Faction, event: NotorietyEvent, now: f32) -> bool {
        let Some(rule) = self.tables.event(event.name()) else {
            return false;
        };
        let selected = if faction == Faction::Police {
            rule.police
        } else {
            rule.gang
        };
        // An event with no points can still raise the level to its floor
        // (`firearm discharge`: 0 points, level 1..1).
        let witnessed = self.state(faction).detected;
        if self.retail147 {
            // cops147 NOTOR147: retail gate (sub_821D2840: level > Max_Level -> return; sub_821D2178: level >= Max_Level
            // -> 0 points). Undetected Check_Detection events still count (quarter points), so no detection reject here.
            if self.state(faction).level >= selected.max_level {
                return false;
            }
            self.pending.push(PendingEvent { faction, event, due_seconds: now + rule.delay_seconds.max(0.0), witnessed, mult: 1.0 });
            return true;
        }
        if selected.points == 0.0 && selected.min_level == 0 {
            return false;
        }
        if selected.check_detection && !self.state(faction).detected {
            return false;
        }
        self.pending.push(PendingEvent {
            faction,
            event,
            due_seconds: now + rule.delay_seconds.max(0.0),
            witnessed,
            mult: 1.0,
        });
        true
    }

    /// cops147 NOTOR147: retail notoriety_levels.xtbl NotorietyLevelLimit is the points needed to go from level L-1 to L
    /// (exe sub_821D1820 stores it at 0x82B2BAB4[L-1]; sub_821D2178 keeps the progress INSIDE the level at state+12 and
    /// steps up while progress >= table[level], subtracting it). Our points stay on the old cumulative scale (HUD fill,
    /// QA, mission notoriety_set use it): segment L -> L+1 = limit(L+1) - limit(L) of ours = limit(L+1) of retail.
    fn seg147(&self, level: u8) -> (f32, f32) {
        let lim = |l: u8| self.tables.levels.iter().find(|x| x.level == l).map(|x| x.limit);
        match (lim(level), lim(level.saturating_add(1))) {
            (Some(a), Some(b)) if b > a => (a, b),
            _ => (lim(level).unwrap_or(0.0), f32::INFINITY),
        }
    }
    /// Retail progress inside `level` for our cumulative points.
    fn prog147(&self, level: u8, points: f32) -> f32 {
        let (a, b) = self.seg147(level);
        if !b.is_finite() { return 0.0; }
        (points - a).max(0.0) * b / (b - a)
    }
    /// Our cumulative points for a retail (level, progress).
    fn points147(&self, level: u8, prog: f32) -> f32 {
        let (a, b) = self.seg147(level);
        if !b.is_finite() { return a; }
        a + prog.max(0.0) * (b - a) / b
    }
    /// Retail sub_821D2108: points still needed (retail scale) to reach `target` from (level, prog).
    fn need147(&self, level: u8, prog: f32, target: u8) -> f32 {
        if level >= target { return 0.0; }
        let mut n = self.seg147(level).1 - prog;
        for l in level + 1..target { n += self.seg147(l).1; }
        n
    }
    /// cops147 NOTOR147: retail sub_821D2178 (positive points path) for one event. Returns the new cumulative points.
    pub fn retail_points147(&self, faction: Faction, points: f32, min_level: u8, max_level: u8, witnessed: bool) -> f32 {
        let st = self.state(faction);
        let old = st.points;
        let mut level = self.level_for(old);
        if level >= max_level || level >= 5 { return old; }
        let mut prog = self.prog147(level, old);
        let p = points.max(0.0).trunc();
        let mut add = if witnessed {
            // detected: full points; below Min_Level at least up to the start of Min_Level
            if level < min_level { p.max(self.need147(level, prog, min_level)) } else { p }
        } else {
            // not detected: points / 4 (integer), at least 1 (srawi 2 / addze; li 1)
            ((p as i32) / 4).max(1) as f32
        };
        add = add.min(self.need147(level, prog, max_level));
        prog += add;
        let start = level;
        while level < 5 {
            let seg = self.seg147(level).1;
            if !seg.is_finite() || prog < seg { break; }
            prog -= seg;
            level += 1;
        }
        if level >= 5 { prog = 0.0; }
        if level != start && level < 5 {
            // retail: after a level up the bar starts at least 25 % into the new level (0x82005218 = 0.25)
            prog = prog.max(0.25 * self.seg147(level).1);
        }
        self.points147(level, prog).max(old)
    }
    /// cops147 NOTOR147: decay per second on our scale (retail decays the in-level progress by NotorietyDecayRate).
    fn decay_scale147(&self, level: u8) -> f32 {
        if !self.retail147 { return 1.0; }
        let (a, b) = self.seg147(level);
        if b.is_finite() { (b - a) / b } else { 1.0 }
    }

    fn apply_event(&mut self, faction: Faction, event: NotorietyEvent, now: f32, witnessed: bool, mult: f32) -> bool {
        let Some(rule) = self.tables.event(event.name()) else {
            return false;
        };
        let selected = if faction == Faction::Police {
            rule.police
        } else {
            rule.gang
        };
        if self.retail147 {
            // cops147 NOTOR147: Check_Detection false = always counted as detected (sub_821D2840 r27 = 1)
            let det = witnessed || !selected.check_detection;
            let old = self.state(faction).points;
            let new = self.retail_points147(faction, selected.points * mult, selected.min_level, selected.max_level, det);
            if new <= old { return false; }
            self.set_points(faction, new, now);
            return true;
        }
        if selected.points == 0.0 && selected.min_level == 0 {
            return false;
        }
        if selected.check_detection && !self.state(faction).detected {
            return false;
        }
        let old = self.state(faction).points;
        let new = self.event_points(old, selected.points, selected.min_level, selected.max_level);
        if new <= old {
            return false;
        }
        self.set_points(faction, new, now);
        true
    }

    /// Points after an event: `Min_Level` is the level the event raises
    /// notoriety to at least, `Max_Level` the level it cannot push past
    /// (0 = no cap); points already above the cap are kept.
    ///
    /// Reading of `notoriety.xtbl` (not from code): `firearm discharge` has
    /// 0 points and levels 1..1, `police alert`/`gang alert` 75 points (=
    /// the level-1 limit) and levels 1..1, `helicopter destroy` 5..5. As a
    /// gate ("only counts while the level is within min..max") the first would
    /// do nothing and civilian kills (min 1) would never start notoriety from
    /// level 0, so the floor/cap reading is used.
    pub fn event_points(&self, old: f32, points: f32, min_level: u8, max_level: u8) -> f32 {
        let limit = |level: u8| self.tables.levels.iter().find(|l| l.level == level).map(|l| l.limit);
        let mut new = old + points.max(0.0);
        if max_level != 0
            && let Some(next) = limit(max_level.saturating_add(1))
        {
            // Stay just below the next level's limit.
            new = new.min((next - 0.01).max(old));
        }
        if let Some(floor) = limit(min_level) {
            new = new.max(floor);
        }
        new.max(old)
    }

    /// Advance decay and return newly due ordinary/roadblock/helicopter
    /// dispatch requests. Request selection is deterministic and contains no
    /// random number generator or wall-clock read.
    pub fn tick(&mut self, now: f32, dt_seconds: f32) -> Vec<DispatchRequest> {
        let dt = dt_seconds.max(0.0);
        let mut ready = Vec::new();
        let mut pending = std::mem::take(&mut self.pending);
        pending.sort_by(|a, b| a.due_seconds.total_cmp(&b.due_seconds));
        let mut keep = Vec::new();
        for event in pending {
            if event.due_seconds <= now {
                self.apply_event(event.faction, event.event, now, event.witnessed, event.mult);
            } else {
                keep.push(event);
            }
        }
        self.pending = keep;
        for faction in Faction::ALL {
            let level = self.state(faction).level;
            let def = self.level_def(level);
            let next_decay = self.state(faction).next_decay_seconds;
            if now >= next_decay && def.decay_rate_points_per_second > 0.0 && dt > 0.0 {
                let p = self.state(faction).points;
                let min = self.state(faction).min_points;
                let new_p = (p - def.decay_rate_points_per_second * self.decay_scale147(level) * dt).max(min); // cops147
                let level2 = self.level_for(new_p);
                let state = self.state_mut(faction);
                state.points = new_p;
                state.level = level2;
            }
            let state = self.state(faction).clone();
            if state.force_no_spawn
                || state.level < 2
                || !state.next_spawn_seconds.is_finite()
                || now < state.next_spawn_seconds
            {
                continue;
            }
            ready.extend(self.dispatch_for(faction, DispatchChannel::Ordinary, now));
            let response = self.responses.get(&faction);
            if faction == Faction::Police
                && state.level >= 3
                && response.and_then(|p| p.roadblock.as_ref()).is_some()
            {
                ready.extend(self.dispatch_for(faction, DispatchChannel::Roadblock, now));
            }
            if faction == Faction::Police
                && state.level >= 4
                && response.and_then(|p| p.helicopter.as_ref()).is_some()
            {
                ready.extend(self.dispatch_for(faction, DispatchChannel::Helicopter, now));
            }
            let delay = self.spawn_delay(
                faction,
                DispatchChannel::Ordinary,
                state.level,
                state.next_spawn_seconds,
                now,
            );
            self.state_mut(faction).next_spawn_seconds = now + delay;
        }
        ready
    }

    fn dispatch_for(
        &self,
        faction: Faction,
        channel: DispatchChannel,
        now: f32,
    ) -> Vec<DispatchRequest> {
        vec![DispatchRequest {
            faction,
            level: self.state(faction).level,
            channel,
            due_seconds: now,
        }]
    }
    fn spawn_delay(
        &self,
        faction: Faction,
        channel: DispatchChannel,
        level: u8,
        seed: f32,
        now: f32,
    ) -> f32 {
        let Some(profile) = self
            .responses
            .get(&faction)
            .and_then(|p| p.profile(channel))
        else {
            return 30.0;
        };
        let Some(row) = profile.level(level) else {
            return 30.0;
        };
        let lo = row.min_spawn_seconds.max(0.0);
        let hi = row.max_spawn_seconds.max(lo);
        if hi <= lo {
            return lo;
        }
        let x = deterministic_unit(
            self.deterministic_seed
                ^ faction as u64
                ^ channel as u64
                ^ level as u64
                ^ seed.to_bits() as u64
                ^ now.to_bits() as u64,
        );
        lo + (hi - lo) * x
    }

    pub fn force_no_spawn(&mut self, faction: Faction, enabled: bool) {
        self.state_mut(faction).force_no_spawn = enabled;
    }
    pub fn set_desired_vehicle_count(&mut self, faction: Faction, count: Option<u32>) {
        self.state_mut(faction).desired_vehicle_count = count;
    }

    /// Select concrete NPC/vehicle/weapon data for a dispatch. The supplied
    /// `sample` is a deterministic value in [0,1); callers can use a replay
    /// stream, while tests can pass a fixed value.
    pub fn realize_spawn(
        &self,
        request: &DispatchRequest,
        tag: Option<&str>,
        sample: f32,
    ) -> Option<SpawnRequest> {
        let profile = self
            .responses
            .get(&request.faction)?
            .profile(request.channel)?;
        let level = profile.level(request.level)?;
        let resources: Vec<&SpawnResourceDef> = profile.resources_at(request.level, tag).collect();
        let resource = weighted_resource(&resources, sample)?;
        let weapons: Vec<&WeaponChoiceDef> = profile
            .weapons_at(request.level, Some(&resource.tag_name))
            .collect();
        let weapon_name =
            weighted_weapon(&weapons, (sample * 1.618_033_9).fract()).map(|w| w.weapon.clone());
        Some(SpawnRequest {
            dispatch: request.clone(),
            npc_name: resource.npc_name.clone(),
            vehicle_name: resource.vehicle_name.clone(),
            tag_name: resource.tag_name.clone(),
            weapon_name,
            max_vehicle_occupants: level.max_vehicle_occupants,
            max_vehicles: level.max_vehicles,
            npc_cap: level.npc_cap,
        })
    }
}

fn weighted_resource<'a>(
    rows: &[&'a SpawnResourceDef],
    sample: f32,
) -> Option<&'a SpawnResourceDef> {
    let total: f32 = rows.iter().map(|r| r.chance.max(0.0)).sum();
    if total <= 0.0 {
        return rows.first().copied();
    }
    let mut cursor = sample.clamp(0.0, 0.999_999) * total;
    for row in rows {
        cursor -= row.chance.max(0.0);
        if cursor <= 0.0 {
            return Some(row);
        }
    }
    rows.last().copied()
}
fn weighted_weapon<'a>(rows: &[&'a WeaponChoiceDef], sample: f32) -> Option<&'a WeaponChoiceDef> {
    let total: f32 = rows.iter().map(|r| r.chance.max(0.0)).sum();
    if total <= 0.0 {
        return rows.first().copied();
    }
    let mut cursor = sample.clamp(0.0, 0.999_999) * total;
    for row in rows {
        cursor -= row.chance.max(0.0);
        if cursor <= 0.0 {
            return Some(row);
        }
    }
    rows.last().copied()
}
fn deterministic_unit(mut x: u64) -> f32 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    (x as f64 / u64::MAX as f64) as f32
}

impl NotorietyTables {
    /// Data-only fallback for headless tests. Real runs should call `load`.
    pub fn retail_defaults() -> Self {
        let levels = vec![
            NotorietyLevelDef {
                level: 0,
                limit: 0.0,
                first_decay_seconds: 15.0,
                decay_rate_points_per_second: 1.0,
                roadblock_spawn_min_seconds: None,
                roadblock_spawn_max_seconds: None,
            },
            NotorietyLevelDef {
                level: 1,
                limit: 75.0,
                first_decay_seconds: 8.0,
                decay_rate_points_per_second: 3.0,
                roadblock_spawn_min_seconds: None,
                roadblock_spawn_max_seconds: None,
            },
            NotorietyLevelDef {
                level: 2,
                limit: 300.0,
                first_decay_seconds: 8.0,
                decay_rate_points_per_second: 5.0,
                roadblock_spawn_min_seconds: None,
                roadblock_spawn_max_seconds: None,
            },
            NotorietyLevelDef {
                level: 3,
                limit: 700.0,
                first_decay_seconds: 8.0,
                decay_rate_points_per_second: 5.0,
                roadblock_spawn_min_seconds: Some(15.0),
                roadblock_spawn_max_seconds: Some(30.0),
            },
            NotorietyLevelDef {
                level: 4,
                limit: 1200.0,
                first_decay_seconds: 8.0,
                decay_rate_points_per_second: 5.0,
                roadblock_spawn_min_seconds: Some(10.0),
                roadblock_spawn_max_seconds: Some(20.0),
            },
            NotorietyLevelDef {
                level: 5,
                limit: 2500.0,
                first_decay_seconds: 0.0,
                decay_rate_points_per_second: 0.0,
                roadblock_spawn_min_seconds: Some(10.0),
                roadblock_spawn_max_seconds: Some(20.0),
            },
        ];
        let mut events = BTreeMap::new();
        let add = |events: &mut BTreeMap<String, EventRules>,
                   event: NotorietyEvent,
                   gang: (f32, u8, u8, bool),
                   police: (f32, u8, u8, bool)| {
            events.insert(
                event.name().to_string(),
                EventRules {
                    gang: crate::data::NotorietyEventRule {
                        points: gang.0,
                        min_level: gang.1,
                        max_level: gang.2,
                        check_detection: gang.3,
                    },
                    police: crate::data::NotorietyEventRule {
                        points: police.0,
                        min_level: police.1,
                        max_level: police.2,
                        check_detection: police.3,
                    },
                    delay_seconds: 0.5,
                },
            );
        };
        add(
            &mut events,
            NotorietyEvent::Burglary,
            (10.0, 1, 3, true),
            (100.0, 2, 3, false),
        );
        add(
            &mut events,
            NotorietyEvent::Carjacking,
            (10.0, 1, 2, false),
            (10.0, 1, 2, true),
        );
        add(
            &mut events,
            NotorietyEvent::CivilianAssault,
            (0.0, 0, 0, false),
            (10.0, 1, 0, true),
        );
        add(
            &mut events,
            NotorietyEvent::CivilianShooting,
            (0.0, 0, 0, false),
            (20.0, 1, 2, true),
        );
        add(
            &mut events,
            NotorietyEvent::CivilianKill,
            (0.0, 0, 0, false),
            (55.0, 1, 3, true),
        );
        add(
            &mut events,
            NotorietyEvent::ElTrainExplosion,
            (0.0, 0, 0, false),
            (30.0, 1, 3, false),
        );
        add(
            &mut events,
            NotorietyEvent::ElTrainDestroy,
            (0.0, 0, 0, false),
            (50.0, 2, 3, true),
        );
        add(
            &mut events,
            NotorietyEvent::GangAlert,
            (75.0, 1, 1, true),
            (0.0, 0, 0, false),
        );
        add(
            &mut events,
            NotorietyEvent::GangAssault,
            (90.0, 1, 1, false),
            (0.0, 0, 0, false),
        );
        add(
            &mut events,
            NotorietyEvent::GangKill,
            (75.0, 1, 5, false),
            (0.0, 0, 0, false),
        );
        add(
            &mut events,
            NotorietyEvent::GangShooting,
            (50.0, 1, 2, false),
            (0.0, 0, 0, false),
        );
        add(
            &mut events,
            NotorietyEvent::GovernmentCarTheft,
            (0.0, 0, 0, false),
            (10.0, 1, 2, true),
        );
        add(
            &mut events,
            NotorietyEvent::GovernmentCarDestroy,
            (0.0, 0, 0, false),
            (20.0, 1, 4, false),
        );
        add(
            &mut events,
            NotorietyEvent::HelicopterDestroy,
            (0.0, 0, 0, false),
            (100.0, 5, 5, false),
        );
        add(
            &mut events,
            NotorietyEvent::PoliceAlert,
            (0.0, 0, 0, false),
            (75.0, 1, 1, true),
        );
        add(
            &mut events,
            NotorietyEvent::PoliceAssault,
            (0.0, 0, 0, false),
            (90.0, 1, 1, false),
        );
        add(
            &mut events,
            NotorietyEvent::PoliceShooting,
            (0.0, 0, 0, false),
            (50.0, 1, 2, false),
        );
        add(
            &mut events,
            NotorietyEvent::PoliceKill,
            (0.0, 0, 0, false),
            (75.0, 1, 5, false),
        );
        add(
            &mut events,
            NotorietyEvent::Robbery,
            (20.0, 0, 3, false),
            (50.0, 1, 3, false),
        );
        add(
            &mut events,
            NotorietyEvent::Tagging,
            (1.0, 0, 4, false),
            (0.0, 0, 0, false),
        );
        add(
            &mut events,
            NotorietyEvent::CarAssault,
            (1.0, 1, 1, true),
            (1.0, 1, 1, true),
        );
        add(
            &mut events,
            NotorietyEvent::FirearmDischarge,
            (0.0, 0, 0, false),
            (0.0, 1, 1, false),
        );

        let level_rows = |rows: &[(u8, f32, f32, u32, u32, u32)]| {
            rows.iter()
                .map(
                    |&(
                        level,
                        min_spawn_seconds,
                        max_spawn_seconds,
                        max_vehicle_occupants,
                        max_vehicles,
                        npc_cap,
                    )| {
                        (
                            level,
                            SpawnLevelDef {
                                level,
                                min_spawn_seconds,
                                max_spawn_seconds,
                                max_vehicle_occupants,
                                max_vehicles,
                                npc_cap,
                            },
                        )
                    },
                )
                .collect::<BTreeMap<_, _>>()
        };
        let resource =
            |level: u8, chance: f32, tag: &str, npc: &str, vehicle: &str| SpawnResourceDef {
                level,
                chance,
                tag_name: tag.into(),
                npc_name: npc.into(),
                vehicle_name: vehicle.into(),
            };
        let weapon = |level: u8, chance: f32, tag: &str, class: &str, name: &str| WeaponChoiceDef {
            level,
            chance,
            tag_name: tag.into(),
            weapon_class: class.into(),
            weapon: name.into(),
            throw_weapon_chance: 0.0,
        };
        let mut spawn_profiles = BTreeMap::new();
        spawn_profiles.insert(
            "police".into(),
            SpawnProfileDef {
                name: "police".into(),
                levels: level_rows(&[
                    (2, 25.0, 35.0, 2, 1, 4),
                    (3, 20.0, 25.0, 2, 2, 6),
                    (4, 15.0, 20.0, 2, 3, 8),
                    (5, 10.0, 15.0, 2, 3, 8),
                ]),
                resources: vec![
                    resource(2, 1.0, "cop", "LW_X_M_Officer_01", "car_4dr_police01"),
                    resource(3, 1.0, "cop", "LW_X_M_Officer_01", "car_4dr_police01"),
                    resource(4, 1.0, "cop", "LW_X_M_Officer_01", "car_4dr_police01"),
                    resource(5, 0.2, "cop", "LW_X_M_Officer_01", "car_4dr_police01"),
                    resource(5, 0.8, "fbi", "LW_X_M_FBI-01", "suv_4dr_fbi01"),
                ],
                weapons: vec![
                    weapon(2, 1.0, "cop", "pistol", "glock"),
                    weapon(3, 0.6, "cop", "pistol", "glock"),
                    weapon(3, 0.4, "cop", "shotgun", "pump_action_shotgun"),
                    weapon(4, 0.4, "cop", "pistol", "glock"),
                    weapon(4, 0.6, "cop", "shotgun", "pump_action_shotgun"),
                    weapon(5, 0.3, "cop", "pistol", "glock"),
                    weapon(5, 0.7, "cop", "shotgun", "pump_action_shotgun"),
                    weapon(5, 0.5, "fbi", "pistol", "desert eagle"),
                    weapon(5, 0.2, "fbi", "shotgun", "pump_action_shotgun"),
                    weapon(5, 0.3, "fbi", "thrown", "grenade"),
                ],
            },
        );
        spawn_profiles.insert(
            "police_roadblock".into(),
            SpawnProfileDef {
                name: "police_roadblock".into(),
                levels: level_rows(&[
                    (3, 12.0, 25.0, 3, 2, 5),
                    (4, 10.0, 20.0, 3, 2, 5),
                    (5, 10.0, 20.0, 3, 2, 5),
                ]),
                resources: vec![
                    resource(3, 1.0, "riot", "lw_w_m_swat01", "van_2dr_riot01"),
                    resource(4, 1.0, "riot", "lw_w_m_swat01", "van_2dr_riot01"),
                    resource(5, 1.0, "riot", "lw_w_m_swat01", "van_2dr_riot01"),
                ],
                weapons: vec![
                    weapon(3, 0.7, "riot", "shotgun", "pump_action_shotgun"),
                    weapon(3, 0.3, "riot", "rifle", "m16"),
                    weapon(4, 0.4, "riot", "shotgun", "pump_action_shotgun"),
                    weapon(4, 0.4, "riot", "rifle", "m16"),
                    weapon(4, 0.2, "riot", "thrown", "grenade"),
                    weapon(5, 0.8, "riot", "rifle", "m16"),
                    weapon(5, 0.2, "riot", "thrown", "grenade"),
                ],
            },
        );
        spawn_profiles.insert(
            "police_heli".into(),
            SpawnProfileDef {
                name: "police_heli".into(),
                levels: level_rows(&[(4, 8.0, 15.0, 4, 1, 4), (5, 8.0, 15.0, 4, 1, 4)]),
                resources: vec![
                    resource(4, 1.0, "heli", "lw_w_m_swat01", "heli_4dr_police01"),
                    resource(5, 1.0, "heli", "lw_w_m_swat01", "heli_4dr_police01"),
                ],
                weapons: vec![
                    weapon(4, 1.0, "heli", "rifle", "m16"),
                    weapon(5, 1.0, "heli", "rifle", "m16"),
                ],
            },
        );
        let gang_levels = level_rows(&[
            (2, 30.0, 35.0, 1, 1, 4),
            (3, 20.0, 25.0, 2, 2, 6),
            (4, 15.0, 20.0, 3, 3, 8),
            (5, 10.0, 15.0, 4, 2, 8),
        ]);
        let gang_weapons = vec![
            weapon(2, 1.0, "gang", "pistol", "beretta"),
            weapon(3, 0.7, "gang", "pistol", "beretta"),
            weapon(3, 0.2, "gang", "smg", "tec9"),
            weapon(3, 0.05, "gang", "smg", "mac10"),
            weapon(3, 0.05, "gang", "pistol", "magnum"),
            weapon(4, 0.15, "gang", "pistol", "beretta"),
            weapon(4, 0.15, "gang", "smg", "tec9"),
            weapon(4, 0.3, "gang", "shotgun", "twelve_gauge"),
            weapon(4, 0.2, "gang", "pistol", "magnum"),
            weapon(4, 0.1, "gang", "smg", "mac10"),
            weapon(5, 0.25, "gang", "pistol", "magnum"),
            weapon(5, 0.2, "gang", "smg", "mac10"),
            weapon(5, 0.15, "gang", "rpg", "rpg_launcher"),
            weapon(5, 0.4, "gang", "rifle", "ak47"),
        ];
        spawn_profiles.insert(
            "los carnales".into(),
            SpawnProfileDef {
                name: "los carnales".into(),
                levels: gang_levels.clone(),
                resources: vec![
                    resource(2, 1.0, "gang", "LC_X_M_Thug1-01", "car_4dr_std06"),
                    resource(3, 1.0, "gang", "LC_X_M_Thug2-01", "car_2dr_muscle03"),
                    resource(4, 1.0, "gang", "LC_X_M_Killa1-01", "car_2dr_standard02"),
                    resource(5, 0.5, "gang", "LC_X_M_Killa1-01", "car_4dr_classic01"),
                    resource(5, 0.5, "gang", "LC_X_M_Killa2-01", "truck_2dr_classic01"),
                ],
                weapons: gang_weapons.clone(),
            },
        );
        spawn_profiles.insert(
            "vice lords".into(),
            SpawnProfileDef {
                name: "vice lords".into(),
                levels: gang_levels.clone(),
                resources: vec![
                    resource(2, 1.0, "gang", "VK_X_M_Thug1-01", "car_4dr_std01"),
                    resource(3, 1.0, "gang", "VK_X_M_Thug2-02", "car_4dr_lowrider01"),
                    resource(4, 1.0, "gang", "VK_X_M_Killa1-03", "car_2dr_luxury02"),
                    resource(5, 0.5, "gang", "VK_X_M_Killa1-02", "car_4dr_luxury01"),
                    resource(5, 0.5, "gang", "VK_X_M_Killa1-02", "van_4dr_01"),
                ],
                weapons: gang_weapons.clone(),
            },
        );
        spawn_profiles.insert(
            "rollers".into(),
            SpawnProfileDef {
                name: "rollers".into(),
                levels: gang_levels,
                resources: vec![
                    resource(2, 1.0, "gang", "WR_X_M_Thug2-01", "car_2dr_compact03"),
                    resource(3, 1.0, "gang", "WR_X_M_Thug1-01", "car_4dr_standard03"),
                    resource(4, 1.0, "gang", "WR_X_M_Killa2-01", "car_4dr_sports01"),
                    resource(5, 0.5, "gang", "WR_X_M_Killa2-03", "suv_4dr_luxury06"),
                    resource(5, 0.5, "gang", "WR_X_M_Killa2-02", "car_4dr_luxury03"),
                ],
                weapons: gang_weapons,
            },
        );
        NotorietyTables {
            levels,
            events,
            spawn_profiles,
            despawn: Vec::new(),
        }
    }
}
