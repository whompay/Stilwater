// SPDX-License-Identifier: Apache-2.0
//! Focused parser/bridge tests. Real-packfile enumeration lives beside the
//! database loader and is skipped when `SR1_PACKFILES` is not configured.

use super::*;
use sr_tables::{Table, TableSet};

fn table(file: &str, xml: &str) -> Table { Table::parse(file, xml.as_bytes()).expect("synthetic XML is valid") }

#[test]
fn mission_table_aliases_are_typed() {
    let t = table("missions.xtbl", r#"<root><Table><Mission><Name>x</Name><Unlock>u</Unlock><Cleanup>c</Cleanup><Start>s</Start><Cash>4</Cash><Respect>5</Respect><Respect_Cost>6</Respect_Cost><Start_Location>n</Start_Location><Triggerless>true</Triggerless></Mission></Table></root>"#);
    let missions = parse_mission_table(&t);
    assert_eq!(missions.len(), 1);
    assert_eq!(missions[0].id, "x");
    assert_eq!(missions[0].cash_reward, 4);
    assert!(missions[0].triggerless);
}

#[test]
fn activity_nested_levels_and_opponents_are_kept() {
    let registry = table("sr_city_activities.xtbl", r#"<root><Table><Activity><Name>race</Name><Type>Racing</Type><File><Filename>race.xtbl</Filename></File></Activity></Table></root>"#);
    let data = table("race.xtbl", r#"<root><Table><Activity><Name>race</Name><Start_Location>race_start</Start_Location><Levels><Level><Name>race_l1</Name><Cash_Award>100</Cash_Award><Props_Award>700</Props_Award><Opponents><OppElement><Opponent>PD_X_M</Opponent><Vehicle>car</Vehicle><Skill>2</Skill></OppElement></Opponents></Level></Levels><Custom><Value>kept</Value></Custom></Activity></Table></root>"#);
    let values = parser::parse_activity(&registry, Some(&data));
    assert_eq!(values[0].start_location.as_deref(), Some("race_start"));
    assert_eq!(values[0].levels[0].props_award, 700);
    assert_eq!(values[0].levels[0].opponents[0].skill, Some(2));
    assert!(values[0].fields.iter().any(|x| x.path == "Custom/Value" && x.value == "kept"));
}

#[test]
fn mission_db_loads_optional_realistic_tables_without_missions_xtbl() {
    let city = br#"<root><Table><Activity><Name>race</Name><Type>Racing</Type><File><Filename>race.xtbl</Filename></File></Activity></Table></root>"#.to_vec();
    let race = br#"<root><Table><Activity><Name>race</Name><Start_Location>start</Start_Location><Levels><Level><Name>l1</Name><Cash_Award>10</Cash_Award></Level></Levels></Activity></Table></root>"#.to_vec();
    let props = br#"<root><Table><Activity><Name>tagging</Name><Num_Props>500</Num_Props></Activity></Table></root>"#.to_vec();
    let help = br#"<root><Table><String><Name>LC01</Name><Texts><Text><Name>lc01_start</Name><DisplayText>MSN_LC01_START</DisplayText><Duration>7</Duration></Text></Texts></String></Table></root>"#.to_vec();
    let respects = br#"<root><Table><Respect><Name>Respect</Name><Grid><Element><Respect>0</Respect><Bonus>0</Bonus></Element></Grid></Respect></Table></root>"#.to_vec();
    let tables = TableSet::new(move |name| match name.to_ascii_lowercase().as_str() {
        "sr_city_activities.xtbl" => Some(city.clone()), "race.xtbl" => Some(race.clone()), "props.xtbl" => Some(props.clone()),
        "mission_help.xtbl" => Some(help.clone()), "customization_respect_levels.xtbl" => Some(respects.clone()), _ => None,
    });
    let db = MissionDb::load(&tables).unwrap();
    assert!(db.mission("lc01").is_some());
    assert_eq!(db.activities[0].levels[0].cash_award, 10);
    assert_eq!(db.props[0].props, 500);
    assert_eq!(db.mission_help[0].key, "lc01_start");
}

#[test]
fn stronghold_source_keeps_cost_callbacks_and_gang_reward() {
    let source = r#"
        POWER_REQUIRED_PROPS = 400
        function sh_success() props_add("los_carnales", 250) end
        stronghold_set_cost("sh", POWER_REQUIRED_PROPS)
        on_stronghold_takeover_start("sh_start", "sh")
        on_stronghold_takeover_success("sh_success", "sh")
        on_stronghold_reset("sh_reset", "sh")
    "#;
    let found = parse_stronghold_script(source);
    assert_eq!(found[0].required_props, 400);
    assert_eq!(found[0].success_fn.as_deref(), Some("sh_success"));
    assert_eq!(found[0].gang.as_deref(), Some("los_carnales"));
    assert_eq!(found[0].props_reward, 250);
}

#[test]
fn help_parser_handles_missing_display_text_and_duration() {
    let t = table("mission_help.xtbl", r#"<root><Table><String><Name>G</Name><Texts><Text><Name>x</Name></Text></Texts></String></Table></root>"#);
    let h = parse_mission_help(&t);
    assert_eq!(h[0].key, "x");
    assert_eq!(h[0].duration_seconds, 7.0);
    assert!(h[0].display_text.is_none());
}

