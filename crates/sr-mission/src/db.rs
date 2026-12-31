// SPDX-License-Identifier: Apache-2.0
//! Static database assembly from the shipped tables.

use crate::error::MissionError;
use crate::model::*;
use crate::parser::{parse_activity, parse_mission_global, parse_mission_help, parse_mission_table, parse_props, parse_respect_levels, parse_stronghold_script, LuaCatalog};
use sr_tables::TableSet;

#[derive(Clone, Debug, Default)]
pub struct MissionDb {
    pub missions: Vec<MissionDefinition>,
    pub activities: Vec<ActivityDefinition>,
    pub activity_types: Vec<ActivityTypeDefinition>,
    pub strongholds: Vec<StrongholdDefinition>,
    pub props: Vec<PropsEntry>,
    pub respect_levels: Vec<RespectLevel>,
    pub mission_help: Vec<MissionHelpEntry>,
}

impl MissionDb {
    /// Load all mission-related XTBL data available through `sr-tables`.
    ///
    /// There is no retail `missions.xtbl`: `mission_global.lua` owns story
    /// registration. The returned mission vector starts with the recovered
    /// stock catalog so the exe can boot without a second file API. Use
    /// [`Self::load_with_lua`] when the packfile Lua bytes are available to
    /// replace that catalog with exact registrations and constants.
    pub fn load(tables: &TableSet) -> Result<Self, MissionError> {
        let city = tables.get("sr_city_activities")?;
        let mut activities = Vec::new();
        for record in city.records() {
            let id = record.text_at("Name").unwrap_or_default();
            let one = parse_activity(&city, None).into_iter().find(|x| x.id.eq_ignore_ascii_case(id));
            let Some(base) = one else { continue };
            let data = tables.get(&base.data_table).ok();
            let parsed = parse_activity(&city, data.as_deref()).into_iter().find(|x| x.id.eq_ignore_ascii_case(id)).unwrap_or(base);
            activities.push(parsed);
        }
        if activities.is_empty() { activities = parse_activity(&city, None); }

        let mut missions = stock_missions();
        if let Ok(table) = tables.get("missions") { missions = dedup_missions([missions, parse_mission_table(&table)].concat()); }
        let props = tables.get("props").ok().map(|t| parse_props(&t)).unwrap_or_default();
        let respect_levels = tables.get("customization_respect_levels").ok().map(|t| parse_respect_levels(&t)).unwrap_or_default();
        let mission_help = tables.get("mission_help").ok().map(|t| parse_mission_help(&t)).unwrap_or_default();
        let activity_types = tables.get("activity_types").ok().map(|t| parse_activity_types(&t)).unwrap_or_default();
        Ok(Self { missions, activities, activity_types, strongholds: stock_strongholds(), props, respect_levels, mission_help })
    }

    /// Load tables and then parse the exact Lua registration layer. This is
    /// the preferred integration path when `mission_global.lua` was read from
    /// `sr-formats::vpp::PackSet` by the exe or script host.
    pub fn load_with_lua(tables: &TableSet, source: &str) -> Result<Self, MissionError> {
        let mut db = Self::load(tables)?;
        let LuaCatalog { missions, strongholds, .. } = parse_mission_global(source)?;
        if !missions.is_empty() { db.missions = dedup_missions(missions); }
        if !strongholds.is_empty() { db.strongholds = dedup_strongholds(strongholds); }
        Ok(db)
    }

    /// Like [`Self::load_with_lua`], but also accepts district script sources.
    /// Stronghold setup (`stronghold_set_cost`, takeover callbacks, and save
    /// trigger logic) lives in those files, not in `mission_global.lua`.
    pub fn load_with_scripts(tables: &TableSet, mission_source: &str, district_sources: &[&str]) -> Result<Self, MissionError> {
        let mut db = Self::load_with_lua(tables, mission_source)?;
        let mut parsed = Vec::new();
        for source in district_sources { parsed.extend(parse_stronghold_script(source)); }
        if !parsed.is_empty() {
            let mut all = std::mem::take(&mut db.strongholds);
            all.extend(parsed);
            db.strongholds = dedup_strongholds(all);
        }
        Ok(db)
    }

    pub fn mission(&self, id: &str) -> Option<&MissionDefinition> { self.missions.iter().find(|x| x.id.eq_ignore_ascii_case(id)) }
    pub fn activity(&self, id: &str) -> Option<&ActivityDefinition> { self.activities.iter().find(|x| x.id.eq_ignore_ascii_case(id)) }
    pub fn stronghold(&self, id: &str) -> Option<&StrongholdDefinition> { self.strongholds.iter().find(|x| x.id.eq_ignore_ascii_case(id)) }
    pub fn help(&self, key: &str) -> Option<&MissionHelpEntry> { self.mission_help.iter().find(|x| x.key.eq_ignore_ascii_case(key)) }

    pub fn available(&self, progress: &Progress) -> Vec<MissionId> {
        self.missions.iter().filter(|m| {
            !Progress::contains_ci(&progress.completed, &m.id)
                && Progress::contains_ci(&progress.unlocked, &m.id)
                && progress.respect >= m.respect_required
        }).map(|m| m.id.clone()).collect()
    }

    pub fn state(&self, id: &str, progress: &Progress, active: Option<&str>) -> MissionState {
        if active.is_some_and(|x| x.eq_ignore_ascii_case(id)) { return MissionState::Active; }
        if Progress::contains_ci(&progress.completed, id) { return MissionState::Completed; }
        if self.available(progress).iter().any(|x| x.eq_ignore_ascii_case(id)) { return MissionState::Available; }
        if Progress::contains_ci(&progress.failed, id) { return MissionState::Failed; }
        MissionState::Locked
    }
}

fn parse_activity_types(table: &sr_tables::Table) -> Vec<ActivityTypeDefinition> {
    table.records().iter().filter_map(|r| {
        let name = r.text_at("Name")?.to_owned();
        let unlockables = r.path("Unlockables").map(|x| x.children.iter().filter(|c| c.name.eq_ignore_ascii_case("Unlockable")).map(|c| c.text.clone()).collect()).unwrap_or_default();
        Some(ActivityTypeDefinition { name, unlockables })
    }).collect()
}

fn mission(id: &str, cash: i32, respect: i32, required: i32, triggerless: bool) -> MissionDefinition {
    MissionDefinition {
        id: id.to_owned(),
        unlock_fn: format!("{id}_unlock"),
        cleanup_fn: format!("{id}_cleanup"),
        start_fn: format!("{id}_start"),
        success_fn: Some(format!("{id}_success")),
        start_navpoint: (!triggerless).then(|| format!("mission_start_{id}")),
        icon: (!triggerless).then(|| "radar_genstarta".to_owned()),
        cash_reward: cash,
        respect_reward: respect,
        respect_required: required,
        optional_callbacks: [Some(format!("{id}_success")), None],
        triggerless,
        script_file: format!("{id}.lua"),
        cts_file: Some(format!("{id}.cts")),
        source_line: None,
        reward_semantics: RewardSemantics::RetailRespectSlot,
    }
}

fn stock_missions() -> Vec<MissionDefinition> {
    let mut out = vec![
        mission("v_a_t", 0, 0, 0, true), mission("test_ghost", 0, 0, 0, true), mission("profiling", 0, 0, 0, true),
        mission("lc01", 0, 0, 0, false), mission("lc02", 500, 0, 2000, false), mission("lc03", 750, 0, 2000, false),
        mission("lc04", 0, 0, 2000, false), mission("lc05", 0, 0, 2000, false), mission("lc06", 1500, 0, 2000, false),
        mission("lc07", 3000, 0, 2000, false), mission("lc08", 0, 0, 2000, false), mission("lc09", 0, 0, 2000, false), mission("lc10", 0, 0, 2000, false),
        mission("tss01", 200, 0, 0, false), /* rew112: 500 was the is_compressed_prologue() branch; retail TSS01_RESPECT_REWARD = 0 */ mission("tss01a", 500, 500, 0, false), mission("tss02", 0, 0, 2000, false),
        mission("tss03", 3000, 0, 0, false), mission("tss04", 5000, 0, 0, false), mission("tss05", 0, 0, 0, false),
        mission("vk01", 0, 0, 2000, false), mission("vk02", 0, 0, 2000, false), mission("vk03a", 0, 0, 2000, false),
        mission("vk04a", 1000, 0, 2000, false), mission("vk05", 0, 0, 2000, false), mission("vk06a", 0, 0, 2000, false),
        mission("vk06b", 0, 0, 2000, false), mission("vk07", 0, 0, 2000, false), mission("vk08", 0, 0, 2000, false),
        mission("vk09", 0, 0, 2000, false), mission("vkx", 1500, 0, 0, true),
        mission("wr01", 500, 0, 2000, false), mission("wr02", 0, 0, 2000, false), mission("wr03", 0, 0, 2000, false),
        mission("wr04", 1500, 0, 2000, false), mission("wr05", 2000, 0, 2000, false), mission("wr06", 0, 0, 2000, false),
        mission("wr07", 3000, 0, 0, false), mission("wr08", 4000, 0, 2000, false), mission("wr09", 5000, 0, 2000, false),
    ];
    if let Some(m) = out.iter_mut().find(|x| x.id == "lc01") { m.start_fn = "lc01_start".to_owned(); }
    out
}

fn stock_strongholds() -> Vec<StrongholdDefinition> {
    [
        "barrio_stronghold", "docks_stronghold_ware", "docks_sh_peninsula", "factory_sh_steel", "factory_sh_oil",
        "downtown_sh_parking", "vksuburb_sh_grocery", "redlight_sh_rooftop", "projects_sh_loft", "projects_police",
        "wrsuburb_stronghold_apart", "wrsuburb_stronghold_price", "racetrack_stronghold_store", "truckyard_stronghold",
    ].into_iter().map(|id| StrongholdDefinition { id: id.to_owned(), ..Default::default() }).collect()
}

fn dedup_missions(input: Vec<MissionDefinition>) -> Vec<MissionDefinition> {
    let mut out: Vec<MissionDefinition> = Vec::new();
    for item in input {
        if let Some(index) = out.iter().position(|x| x.id.eq_ignore_ascii_case(&item.id)) { out[index] = item; } else { out.push(item); }
    }
    out
}
fn dedup_strongholds(input: Vec<StrongholdDefinition>) -> Vec<StrongholdDefinition> {
    let mut out: Vec<StrongholdDefinition> = Vec::new();
    for item in input {
        if let Some(index) = out.iter().position(|x| x.id.eq_ignore_ascii_case(&item.id)) { out[index] = item; } else { out.push(item); }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stock_catalog_has_first_story_mission() {
        let m = stock_missions().into_iter().find(|x| x.id == "lc01").unwrap();
        assert_eq!(m.start_navpoint.as_deref(), Some("mission_start_lc01"));
        assert_eq!(m.script_file, "lc01.lua");
    }
    #[test]
    fn real_data_when_configured() {
        if std::env::var_os("SR1_PACKFILES").is_none() { return; }
        let tables = TableSet::open_default().expect("packfiles");
        let db = MissionDb::load(&tables).expect("activity table");
        assert!(db.activities.len() >= 20);
        assert!(!db.props.is_empty());
        assert_eq!(db.respect_levels.len(), 5);
        assert!(db.mission_help.len() > 100);
    }
}
