// SPDX-License-Identifier: Apache-2.0
//! play150 SLATE150 (#254, #193): world transforms of the cutscene slates. A slate is a world marker of the level: every
//! `sr_city_stream` `.bbchunk_xbox2` carries a slate list (name, position, 3x3 matrix). The `.cts` files only repeat the
//! position (`CS_$IngamePos`, orientation always `[I]`, 14 activity scenes not at all), so scenes whose slate is TURNED were
//! played unturned around the right point: cameras in walls, actors inside pillars.
//! Table VERIFIED retail data, read with _agents/scene12/sl.py (all 209 chunks); yaw = atan2(-X.z, X.x) of the matrix.

use glam::Vec3;

/// STILWATER_SLATE150=0 = old (CS_$IngamePos, yaw 0 / other scene's CTS / activity start).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SLATE150").map_or(true, |v| v.trim() != "0"))
}

/// Game-space (origin, yaw) of slate `name` for cutscene `stem`. A name can sit in several chunks: the candidate nearest to the
/// scene's own CS_$IngamePos wins, else the first; the stage sets of the final cutscenes only serve those scenes.
pub fn find(stem: &str, name: &str, ingame: Option<Vec3>) -> Option<(Vec3, f32)> {
    let fin = stem.to_ascii_lowercase().contains("final");
    let mut c: Vec<_> = SLATES.iter().filter(|s| s.0.eq_ignore_ascii_case(name) && (fin || !s.1.starts_with("sr_finalcutscene"))).collect();
    if let Some(p) = ingame { c.sort_by(|a, b| Vec3::from(a.2).distance(p).total_cmp(&Vec3::from(b.2).distance(p))); }
    c.first().map(|s| (Vec3::from(s.2), s.3))
}

/// (slate, chunk, game-space origin, yaw rad).
#[rustfmt::skip]
const SLATES: &[(&str, &str, [f32; 3], f32)] = &[
    ("cutsceneinfo01", "sr_chunk02_church", [-746.2972, -1.9232, 77.2455], -1.58975),
    ("hitman_airport", "sr_chunk14_hotel2", [207.2948, -2.7574, 1287.8037], 2.45521),
    ("slate_airport_hanger", "sr_chunk24", [572.3751, -3.3818, 1555.6801], -1.13446),
    ("slate_airport_runway", "sr_chunk24", [1080.8291, -3.5504, 1471.0267], 0.43625),
    ("slate_airport_stripclub", "sr_chunk14_sc", [415.8895, -3.3752, 1290.3561], 0.62200),
    ("slate_angelo_bedroom", "sr_chunk14_lopez", [510.8795, 9.3475, 974.8868], 2.49581),
    ("slate_angelo_livingroom", "sr_chunk14_lopez", [464.0894, 8.3876, 963.8485], 1.76272),
    ("slate_anthony_2nd_fl", "sr_chunk38_greens", [-222.7034, 37.1626, -1734.6270], 0.00000),
    ("slate_anthony_condo", "sr_chunk38", [-223.6129, 31.6388, -1735.3286], 0.00000),
    ("slate_arena", "sr_chunk09_arena", [803.4766, -0.2068, -465.0312], 0.00000),
    ("slate_barrio_camera", "sr_chunk15", [-28.2977, 0.0000, 797.9213], 0.00000),
    ("slate_barrio_police", "sr_chunk14", [118.5847, -3.9408, 930.5176], 1.58734),
    ("slate_brothel_barrio", "sr_chunk16", [-202.6209, -2.9091, 588.2372], 1.94606),
    ("slate_chinatown_camera", "sr_chunk12", [368.4668, 0.0000, 581.0740], 0.00000),
    ("slate_chopshop_seaport", "sr_chunk19_chs", [-766.9233, 3.3019, 857.8353], 0.00000),
    ("slate_chopsop_downtown", "sr_chunk31_chpshp", [20.7963, 21.2178, -1306.2878], 0.08242),
    ("slate_chpshp_ct_01", "sr_chunk12_chop", [285.0700, -3.7389, 299.6545], 2.04110),
    ("slate_chruch_yard", "sr_chunk02", [-736.3210, -3.8436, 102.3981], 0.00000),
    ("slate_church_dexroom", "sr_chunk02_church", [-761.6723, -2.0685, 75.2462], -0.00140),
    ("slate_church_johnnyroom", "sr_chunk02_church", [-754.4744, -1.8832, 95.0652], -0.00140),
    ("slate_church_juliusroom", "sr_chunk02_church", [-770.5872, -2.0614, 88.1786], 2.05726),
    ("slate_church_main", "sr_chunk02_church", [-752.3552, -1.6848, 79.8737], 0.45246),
    ("slate_clothing_store", "sr_chunk04_cs", [-406.8897, -3.7893, 95.6271], 0.00000),
    ("slate_docks", "sr_chunk21", [-740.8754, -0.8641, 1692.8365], 0.00000),
    ("slate_drawbridge", "sr_chunk07", [15.5208, 23.5846, -431.0059], 0.00000),
    ("slate_drug_factory", "sr_chunk17", [-712.0110, 7.7621, 590.9846], 0.00000),
    ("slate_drug_suburbs", "sr_chunk40", [259.1607, 23.6127, -1928.0104], 1.57080),
    ("slate_druglab_museum", "sr_chunk34", [-1237.5674, -2.4701, -1244.6566], -1.14993),
    ("slate_escort_redlight", "sr_chunk06_sc", [-90.6536, -1.9465, -240.8901], -0.00980),
    ("slate_escort_sub", "sr_chunk39_sc", [406.7914, 20.4233, -1709.6732], 0.00000),
    ("slate_fin1_airport", "sr_finalcutscene_1", [658.7045, -0.0346, -0.8444], 0.00000),
    ("slate_fin1_chopshop", "sr_finalcutscene_1", [443.0831, 0.0031, -1.0081], 0.00000),
    ("slate_fin1_church", "sr_finalcutscene_1", [-2.4892, -0.0061, -1.6036], 0.00000),
    ("slate_fin1_greenscondo", "sr_finalcutscene_1", [355.1079, 0.0009, -0.7399], 0.00000),
    ("slate_fin1_luzbar", "sr_finalcutscene_1", [883.2916, 0.2249, -1.5160], 0.00000),
    ("slate_fin1_street", "sr_finalcutscene_1", [441.0186, -3.9964, -227.3962], 0.00000),
    ("slate_fin1_strip", "sr_finalcutscene_1", [1005.4972, -0.7070, 5.3872], 0.00000),
    ("slate_fin1_troybar", "sr_finalcutscene_1", [1204.8497, 0.0172, -0.1038], 0.00000),
    ("slate_finalcutscene_2", "sr_finalcutscene_2", [0.0000, 0.0000, 0.0000], 0.00000),
    ("slate_freckle_bitches", "sr_chunk01", [-999.4726, -3.5908, -178.7009], 2.20517),
    ("slate_freckle_bitches", "sr_chunk34", [-941.7914, 22.0692, -1317.5576], 0.00000),
    ("slate_freckle_bitches", "sr_chunk34", [-934.5544, 21.8308, -1334.7419], 0.00000),
    ("slate_friendlyfire", "sr_chunk02_gunshop", [-672.4294, -3.8129, 124.2739], 0.50596),
    ("slate_gasstation", "sr_chunk01", [-995.1368, -3.4716, -215.4608], -1.54435),
    ("slate_hijack_truck", "sr_chunk05", [-138.6742, -2.8100, 370.0863], 1.57080),
    ("slate_hijack_truck", "sr_chunk34", [-1237.5713, -2.4662, -1232.4983], -1.11398),
    ("slate_hijacking", "sr_chunk30b", [186.8059, 17.5180, -1557.8518], -1.57080),
    ("slate_hijacking_airport", "sr_chunk24", [579.5956, -2.8800, 1385.8682], 2.52194),
    ("slate_hitman_sunnyvale", "sr_chunk07_bar", [337.9615, -3.8480, -140.0042], 0.00000),
    ("slate_hmansion_byard", "sr_chunk14", [494.3122, 1.7313, 957.5051], 1.76272),
    ("slate_ins_china", "sr_chunk12_lo", [472.6689, -3.5331, 694.8196], 2.12769),
    ("slate_ins_down", "sr_chunk35", [-705.9155, 23.4540, -1104.5726], 2.77190),
    ("slate_johnny_apartment", "sr_chunk04b", [-735.1102, -4.0000, -204.2395], -0.05240),
    ("slate_lawoffice_barrio", "sr_chunk16_law", [-136.5847, -3.7850, 554.0184], 3.10819),
    ("slate_lc03_s01_row", "sr_chunk04b", [-737.7391, -3.9917, -199.3784], 0.00000),
    ("slate_loanshark_downtown", "sr_chunk32_lo", [-480.2952, 55.5065, -758.5252], 2.35618),
    ("slate_pimp_trailer", "sr_chunk10", [923.6725, -3.9070, 80.5545], 0.75050),
    ("slate_pimping_redlight", "sr_chunk07_pmp", [-8.1461, -1.9071, -300.8542], 0.00000),
    ("slate_pimping_saintsrow", "sr_chunk05", [-520.2390, -3.9488, 329.6870], -0.43625),
    ("slate_popclub", "sr_chunk39", [547.8738, 21.1716, -1697.2607], -1.27012),
    ("slate_projects_camera", "sr_chunk07", [77.6778, 0.0000, -436.3605], 0.00000),
    ("slate_racing_airport", "sr_chunk24", [800.6224, -3.8350, 1404.2344], -1.16929),
    ("slate_racing_ashland", "sr_chunk09", [663.8462, -3.7361, -549.8124], 0.29061),
    ("slate_racing_downtown", "sr_chunk33", [-1134.2025, 15.7683, -1126.6862], -1.28456),
    ("slate_record_outside01", "sr_chunk32_ms", [-424.1236, 16.9381, -946.0286], 0.00000),
    ("slate_record_studio01", "sr_chunk32_ms", [-450.2465, 17.6496, -929.8602], 0.00000),
    ("slate_samsons_garage", "sr_chunk02_mec", [-910.0310, -3.7071, 59.6719], 0.00000),
    ("slate_samsons_street", "sr_chunk02", [-873.6976, -4.0000, 65.5256], -0.26578),
    ("slate_smansion_enter", "sr_chunk40", [365.5745, 28.9331, -2084.3130], 1.34389),
    ("slate_smansion_living", "sr_chunk40", [330.5309, 34.1880, -2094.3989], 1.29200),
    ("slate_smansion_main", "sr_chunk40", [329.8028, 34.3223, -2097.5488], 0.54119),
    ("slate_sr_liquorstore", "sr_chunk02", [-720.5388, -3.4164, 49.4642], 0.50621),
    ("slate_strip_lot", "sr_chunk14", [371.2566, -4.0595, 1237.1831], 0.57594),
    ("slate_tea_chinatown", "sr_chunk12", [348.9762, -3.7899, 380.4472], 2.55021),
    ("slate_theft_apts", "sr_chunk11", [820.0830, -3.8036, 339.1236], 0.05521),
    ("slate_truck_unload", "sr_chunk18", [-1158.6874, 12.2089, 657.1644], -2.35618),
    ("slate_tss_intro", "sr_chunk05", [-567.4083, -3.8540, 288.2020], 0.00000),
    ("slate_vand_highend", "sr_chunk37b_nc", [-352.2848, 33.3516, -1562.1042], -3.12359),
    ("slate_vand_highend", "sr_finalcutscene_1", [893.5276, 3.5611, -11.0994], 0.01800),
    ("slate_vand_train", "sr_chunk13_nc", [131.4304, -3.9004, 546.6960], 1.57080),
    ("slate_vk01_warehouse", "sr_chunk06", [65.7312, -3.7805, -161.5711], 2.47830),
    ("slate_vk05_scene02", "sr_chunk32_ms3", [-424.1236, 16.9381, -946.0286], 0.00000),
    ("slate_vk06b_scene02", "sr_chunk32_ms2", [-424.1236, 16.9381, -946.0286], 0.00000),
    ("slate_vk07_scene02", "sr_chunk34", [-961.8503, 21.7496, -1238.5142], 0.00000),
    ("slate_vk09_scene02", "sr_chunk34_vk09", [-883.2529, 27.6314, -1246.3704], 0.00740),
    ("slate_vkboardroom", "sr_chunk34_vk09", [-885.6000, 152.6447, -1246.0571], 0.00000),
    ("slate_vkboardroom_vk3", "sr_chunk34_vk09", [-885.6000, 152.6447, -1246.0571], 0.00000),
    ("slate_vkpenthouse_ground", "sr_chunk34", [-874.4334, 22.3219, -1249.0773], 0.00000),
    ("slate_vkpolice01", "sr_chunk08_vk4a", [291.2312, 3.9248, 146.9067], -0.15716),
    ("slate_wr03_scene02", "sr_chunk11", [718.7262, -3.5945, 338.1851], 0.00000),
    ("slate_wr07_scene01", "sr_chunk09", [1126.8992, 3.7665, -834.9428], 0.00000),
    ("slate_wr08_scene02", "sr_chunk03", [-787.2802, 0.0000, 246.9183], 0.00000),
    ("slate_wr09_scene02", "sr_chunk40", [479.8698, 22.5414, -1797.1427], 0.00000),
    ("slate_wr09_scene04", "sr_chunk01", [-919.3527, 15.2784, -339.9524], 2.05931),
    ("slate_wr_poolhall", "sr_chunk09_ph", [589.6185, 1.7383, -577.9844], 1.88491),
    ("slate_wr_poolhall_room", "sr_chunk09_ph", [589.6917, 1.7009, -576.8188], 1.88491),
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slate150_picks_the_right_candidate() {
        let (p, y) = find("hijacking_truckyard", "slate_hijack_truck", Some(Vec3::new(-138.6742, -2.81, 370.0863))).unwrap();
        assert!((p.x + 138.674).abs() < 0.1 && (y - std::f32::consts::FRAC_PI_2).abs() < 0.01);
        assert!(find("vandalism_highend", "slate_vand_highend", None).unwrap().0.y > 30.0);
        assert!(find("tss_final01", "slate_fin1_street", None).is_some() && find("lc01", "slate_fin1_street", None).is_none());
    }
}
