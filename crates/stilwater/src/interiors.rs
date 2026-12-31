// SPDX-License-Identifier: Apache-2.0
//! interior8/interior9: SR1 interiors (cribs, stores, clubs, mission rooms).
//!
//! SR1 keeps building interiors in *variant* chunks (`sr_chunk02_gunshop`,
//! `sr_chunk04b_crib` ...) that are not part of the exterior stream. The
//! retail world CTS files (amb_*, shops_sr_city, pb_sr_city ...) reference the
//! store/world ones, so in free roam they are always available when the player
//! is near; mission/cutscene variants (lc01 labs, `_cs` sets ...) only come in
//! through the mission. This module decides which variants are wanted; the
//! world streams them through `World::set_variants` (draw + collision).
//!
//! Table: research\interiors\interiors.txt (chunk, centre in GAME space x y z,
//! category from the CTS that reference the chunk, a navpoint inside). Centre
//! is the variant's geometry centre (VERIFIED by research InteriorLab teleports
//! for 85 of them); engine space = (-x, y, z).
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Store / service (shops_sr_city, amb_* store CTS): always on when near.
    Shop,
    /// Referenced by a world/ambient CTS (crib, clubs, church ...): always on when near.
    World,
    /// Mission-only room (lc01 labs ...): only via the mission.
    Mission,
    /// Cutscene set: only via a cutscene/mission.
    Cutscene,
    /// No CTS reference found.
    Unreferenced,
}

pub struct Interior {
    pub chunk: &'static str,
    /// Geometry centre, GAME space (0,0.3,0 = unknown).
    pub game: [f32; 3],
    pub kind: Kind,
    /// CTS reference / navpoint inside ("-" = none).
    pub navpoint: &'static str,
}

impl Interior {
    pub fn known_pos(&self) -> bool {
        self.game[0] != 0.0 || self.game[2] != 0.0
    }
    /// Centre in engine space.
    pub fn engine_pos(&self) -> Vec3 {
        Vec3::new(-self.game[0], self.game[1], self.game[2])
    }
    pub fn free_roam(&self) -> bool {
        matches!(self.kind, Kind::Shop | Kind::World) && self.known_pos()
    }
}

/// Free roam: variant switched on inside this horizontal distance of its centre ...
pub const ENTER_RADIUS: f32 = 110.0;
/// ... and off again outside this one (hysteresis, no load/unload flicker).
pub const LEAVE_RADIUS: f32 = 150.0;

pub fn find(chunk: &str) -> Option<&'static Interior> {
    let c = chunk.trim_end_matches(".bbchunk_xbox2");
    INTERIORS.iter().find(|i| i.chunk.eq_ignore_ascii_case(c))
}

/// Picks the variant chunks to stream: free-roam interiors near `pos` plus the
/// mission's own variants. Call once per frame; returns `true` when the set changed.
#[derive(Default)]
pub struct InteriorStreamer {
    pub active: Vec<String>,
    /// STILWATER_NO_INTERIORS=1 -> only mission variants (old behaviour, A/B tests).
    pub disabled: bool,
    /// interior9: push the (possibly empty) set to the world once.
    pub first: bool,
    /// int154: story state (tower / yacht), see [`Story154`].
    pub story: Story154,
}

impl InteriorStreamer {
    pub fn new() -> Self {
        let disabled = std::env::var("STILWATER_NO_INTERIORS").is_ok_and(|v| v != "0");
        if disabled {
            log::info!("interior8: free-roam interiors disabled (STILWATER_NO_INTERIORS)");
        }
        Self { active: Vec::new(), disabled, first: true, story: Story154::default() }
    }

    pub fn update(&mut self, pos: Vec3, mission: &[String]) -> bool {
        let mut want: Vec<String> = Vec::new();
        if !self.disabled {
            for i in INTERIORS.iter().filter(|i| i.free_roam()) {
                let c = i.engine_pos();
                let d = Vec3::new(c.x - pos.x, 0.0, c.z - pos.z).length();
                let on = self.active.iter().any(|a| a.eq_ignore_ascii_case(i.chunk));
                if d < ENTER_RADIUS || (on && d < LEAVE_RADIUS) {
                    want.push(i.chunk.to_owned());
                }
            }
            if int154_on() {
                // int154: retail trigger box / real geometry box of every chunk that belongs in free roam.
                for b in BOXES154.iter().filter(|b| self.story.allows(b.chunk)) {
                    let on = self.active.iter().any(|a| a.eq_ignore_ascii_case(b.chunk));
                    if b.wanted(pos, on) && !want.iter().any(|w| w == b.chunk) {
                        want.push(b.chunk.to_owned());
                    }
                }
                want.extend(force154().iter().cloned());
            }
        }
        for m in mission {
            let m = m.to_ascii_lowercase();
            if int154_on() && is_tower154(&m) && m != self.story.tower_chunk() {
                continue; // int154: vk05.cts names sr_chunk32_ms AND _ms3 (same tower twice); the script state picks one
            }
            if !want.contains(&m) {
                want.push(m);
            }
        }
        want.sort();
        if want != self.active {
            log::info!("interior8: interiors near {:.0},{:.0},{:.0}: {:?}", pos.x, pos.y, pos.z, want);
            self.active = want;
            true
        } else {
            false
        }
    }
}

const fn d(chunk: &'static str, x: f32, y: f32, z: f32, kind: Kind, navpoint: &'static str) -> Interior {
    Interior { chunk, game: [x, y, z], kind, navpoint }
}

pub static INTERIORS: &[Interior] = &[
    d("sr_chunk02_church", -766.11, 3.53, 73.10, Kind::World, "amb_saintsrow_neg_church_b"),
    d("sr_chunk02_gunshop", -666.57, -2.51, 120.17, Kind::Shop, "amb_saintsrow_clud_gunshop3"),
    d("sr_chunk02_liquor", -703.10, -3.24, 42.99, Kind::Shop, "shops_sr_city_$nav003"),
    d("sr_chunk02_mec", -915.27, -0.70, 58.36, Kind::Mission, "amb_saintsrow_neg_garage"),
    d("sr_chunk03_min", -825.61, 2.31, 352.65, Kind::World, "amb_saintsrow_ministronghold"),
    d("sr_chunk04_cs", -407.94, -3.49, 95.02, Kind::Shop, "shops_sr_city_$clothing"),
    d("sr_chunk04_ps", -411.26, 3.12, -25.14, Kind::Shop, "amb_saintsrow_neg_plasticsurg_a"),
    d("sr_chunk04b_crib", -654.44, 2.46, -156.52, Kind::World, "amb_saintsrow_crib_roomtone"),
    d("sr_chunk05_ls", -259.92, -1.23, 407.26, Kind::Shop, "amb_truckyard_neg_liquor"),
    d("sr_chunk05_mec01", -451.00, -3.48, 269.12, Kind::Shop, "amb_saintsrow_rimexcluder1"),
    d("sr_chunk05_mec02", -70.36, -3.68, 373.54, Kind::Shop, "shops_sr_city_$truck_mech_ala1"),
    d("sr_chunk05_stream", 0.00, 0.30, 0.00, Kind::Unreferenced, "-"),
    d("sr_chunk05_wh", -142.15, 0.30, 375.36, Kind::World, "amb_truckyard_neg_hijacking_a"),
    d("sr_chunk06_cs", -72.09, -3.22, 73.20, Kind::Shop, "shops_sr_city_$red_cloth_clerk"),
    d("sr_chunk06_mt", -188.05, -2.32, 64.96, Kind::World, "amb_redlight_int_theater"),
    d("sr_chunk06_rt", 0.00, 0.30, 0.00, Kind::World, "-"),
    d("sr_chunk06_sc", 0.00, 0.30, 0.00, Kind::World, "-"),
    d("sr_chunk06_tt", -26.76, -3.43, -81.20, Kind::Shop, "shops_sr_city_$tattoo"),
    d("sr_chunk06_vk3b", 32.74, 1.64, 24.76, Kind::Mission, "vk03a_$c001"),
    d("sr_chunk07_bar", 342.15, 3.01, -141.50, Kind::World, "amb_projects_amb_bar"),
    d("sr_chunk07_loft", 391.93, 7.21, -242.21, Kind::World, "projects_$c-loft-int05"),
    d("sr_chunk07_ls", 82.92, -3.52, -342.34, Kind::Shop, "shops_sr_city_$liquor"),
    d("sr_chunk07_pmp", 0.00, 0.30, 0.00, Kind::Cutscene, "-"),
    d("sr_chunk07_vk1", 0.00, 0.30, 0.00, Kind::Mission, "-"),
    d("sr_chunk08_ls", 306.76, -3.55, -12.92, Kind::Shop, "shops_sr_city_$liquor"),
    d("sr_chunk08_vk4a", 271.59, -2.09, 142.07, Kind::Mission, "amb_projects_clud_basement"),
    d("sr_chunk08_vk4a_lobby", 272.12, 1.65, 146.55, Kind::World, "amb_projects_neg_police"),
    d("sr_chunk09_arena", 802.30, -3.37, -467.47, Kind::World, "amb_racetrack_arenacrowd"),
    d("sr_chunk09_cs", 527.21, -3.49, -454.94, Kind::Shop, "shops_sr_city_$clothing"),
    d("sr_chunk09_linwh", 0.00, 0.30, 0.00, Kind::Unreferenced, "-"),
    d("sr_chunk09_mec", 834.95, -3.55, -237.22, Kind::Shop, "shops_sr_city_$nav038"),
    d("sr_chunk09_ph", 585.44, 5.56, -570.07, Kind::Mission, "amb_racetrack_neg_bar"),
    d("sr_chunk10_cs", 800.01, -3.36, 50.94, Kind::Shop, "shops_sr_city_$clothing"),
    d("sr_chunk10_mt", 640.23, -3.44, -35.86, Kind::Shop, "shops_sr_city_$theatre001"),
    d("sr_chunk10_trailer", 0.00, 0.30, 0.00, Kind::Cutscene, "-"),
    d("sr_chunk11_chs", 0.00, 0.30, 0.00, Kind::Cutscene, "-"),
    d("sr_chunk11_gs", 638.05, 0.83, 452.02, Kind::Shop, "amb_apts_reverb_gunstore"),
    d("sr_chunk11_ms", 1025.53, 0.09, 277.72, Kind::Shop, "amb_apts_reverb_musicstore"),
    d("sr_chunk11b_stream", 0.00, 0.30, 0.00, Kind::Unreferenced, "-"),
    d("sr_chunk11b_stream2", 0.00, 0.30, 0.00, Kind::Unreferenced, "-"),
    d("sr_chunk12_chop", 0.00, 0.30, 0.00, Kind::Cutscene, "-"),
    d("sr_chunk12_hs", 710.61, -3.59, 583.59, Kind::Shop, "shops_sr_city_$apart_hair_fol1"),
    d("sr_chunk12_js", 386.02, -3.34, 537.00, Kind::Shop, "shops_sr_city_$nav030"),
    d("sr_chunk12_lo", 0.00, 0.30, 0.00, Kind::Cutscene, "-"),
    d("sr_chunk12_ls", 595.76, -3.50, 596.24, Kind::Shop, "shops_sr_city_$liquor"),
    d("sr_chunk12_mec", 296.69, -3.55, 502.99, Kind::Shop, "shops_sr_city_$nav017"),
    d("sr_chunk12_tea", 348.41, -3.40, 374.14, Kind::World, "wr_hitman01_$activate"),
    d("sr_chunk12_tt", 417.63, -1.53, 452.31, Kind::Shop, "amb_chinatown_amb_tattoo"),
    d("sr_chunk13_cs", 208.58, -3.54, 592.42, Kind::Shop, "shops_sr_city_$truck_cloth_fol1"),
    d("sr_chunk13_hs", -1.06, -3.49, 510.72, Kind::Shop, "shops_sr_city_$hair"),
    d("sr_chunk13_lc1", -78.12, -3.35, 488.52, Kind::Mission, "lc01_$execute"),
    d("sr_chunk13_nc", 126.97, -3.51, 546.44, Kind::World, "lc_vandal01_$activate"),
    d("sr_chunk13_ps", -51.38, -2.88, 690.40, Kind::Shop, "theft_sr_city_$bario_surg_npc001"),
    d("sr_chunk14_cs", 234.38, -3.55, 1017.28, Kind::Shop, "shops_sr_city_$bario_cloth_fol3"),
    d("sr_chunk14_hotel", 228.77, -2.66, 1283.65, Kind::Shop, "pb_sr_city_$air1_1_1nr"),
    d("sr_chunk14_hotel2", 212.39, -0.92, 1290.05, Kind::World, "amb_airport_amb_hotel_muzak"),
    d("sr_chunk14_lopez", 496.68, 2.56, 989.38, Kind::Mission, "lc09_dining3"),
    d("sr_chunk14_sc", 419.87, -2.43, 1284.92, Kind::World, "amb_airport_neg_stripclub"),
    d("sr_chunk15_ms", -76.30, -3.18, 1028.57, Kind::Shop, "shops_sr_city_$bario_mus_fol3"),
    d("sr_chunk15_power", -95.03, -3.39, 1167.64, Kind::World, "barrio_$n_sh_nwreinf"),
    d("sr_chunk16_broth", -205.65, 0.70, 600.73, Kind::World, "amb_barrio_amb_brothel_b"),
    d("sr_chunk16_dl", 0.00, 0.30, 0.00, Kind::Mission, "-"),
    d("sr_chunk16_law", 0.00, 0.30, 0.00, Kind::Cutscene, "-"),
    d("sr_chunk18_mec", -1094.63, 5.37, 795.82, Kind::Shop, "amb_factory_amb_mechanic_a"),
    d("sr_chunk18_plastics", -1225.51, 12.95, 598.00, Kind::Mission, "amb_factory_plastic_machines"),
    d("sr_chunk18_steelmill", -930.07, 17.77, 560.81, Kind::World, "amb_factory_Mill_random_1"),
    d("sr_chunk19_chs", 0.00, 0.30, 0.00, Kind::Cutscene, "-"),
    d("sr_chunk19_tt", -1024.01, -1.62, 1106.88, Kind::Shop, "shops_sr_city_$docks_tat_ala1"),
    d("sr_chunk20_dl", 0.00, 0.30, 0.00, Kind::Unreferenced, "-"),
    d("sr_chunk23_gs", -191.16, -3.30, 1367.96, Kind::Shop, "shops_sr_city_$docks_gun_fol1"),
    d("sr_chunk23_ls", -382.96, 3.94, 1274.25, Kind::Shop, "shops_sr_city_$docks_liq_ala2"),
    d("sr_chunk23_mec", -157.29, -3.50, 1294.66, Kind::Shop, "shops_sr_city_$barrio_mech_clerk"),
    d("sr_chunk30_vkmart", 55.17, 21.78, -1576.63, Kind::World, "vksuburb_Vk_x_m_thug1-01#017"),
    d("sr_chunk30b_cs", 382.65, 17.69, -1584.48, Kind::Shop, "shops_sr_city_$burbs_cloth_ala1"),
    d("sr_chunk30b_gs", 154.46, 22.07, -1556.15, Kind::Shop, "shops_sr_city_$burbs_gun_fol1"),
    d("sr_chunk30b_mec", 165.94, 22.27, -1640.99, Kind::Shop, "shops_sr_city_$burbs_car_ala2"),
    d("sr_chunk30b_wh", 223.01, 24.55, -1584.77, Kind::World, "amb_wrsuburb_vent_6"),
    d("sr_chunk31_chpshp", 0.00, 0.30, 0.00, Kind::Cutscene, "-"),
    d("sr_chunk31_cs", -195.91, 17.27, -967.88, Kind::Shop, "shops_sr_city_$clothing"),
    d("sr_chunk31_parkg", 51.69, 18.97, -1222.05, Kind::World, "downtown_$t-parking-save"),
    d("sr_chunk31_tat", -230.06, 20.06, -1145.18, Kind::Shop, "shops_sr_city_$down_tat_clerk"),
    d("sr_chunk32_lo", 0.00, 0.30, 0.00, Kind::Cutscene, "-"),
    d("sr_chunk32_ms", 0.00, 0.30, 0.00, Kind::Mission, "-"),
    d("sr_chunk32_ms2", 0.00, 0.30, 0.00, Kind::Cutscene, "-"),
    d("sr_chunk32_ms3", -428.97, 17.74, -942.94, Kind::Mission, "vk05_tanya_path05"),
    d("sr_chunk32_yacht", 0.00, 0.30, 0.00, Kind::Unreferenced, "-"),
    d("sr_chunk33_gs", -865.03, 19.03, -937.06, Kind::Shop, "amb_downtown_neg_gunstore"),
    d("sr_chunk33_ms", -1091.96, 20.00, -999.92, Kind::Shop, "amb_downtown_neg_musicstore"),
    d("sr_chunk34_vk09", -888.89, 160.45, -1266.11, Kind::Mission, "vk09_bar02"),
    d("sr_chunk34_wh", 0.00, 0.30, 0.00, Kind::Cutscene, "-"),
    d("sr_chunk35_dup", -899.10, 12.74, -1264.19, Kind::World, "amb_downtown_shgrg_rmtone_1"),
    d("sr_chunk35_lo", 0.00, 0.30, 0.00, Kind::Cutscene, "-"),
    d("sr_chunk35_ls", -559.49, 31.95, -1405.78, Kind::Shop, "amb_museum_amb_liquor"),
    d("sr_chunk35_ps", -479.40, 24.93, -1310.60, Kind::Shop, "shops_sr_city_$plastic"),
    d("sr_chunk36_mt", -924.51, 26.03, -1666.07, Kind::Shop, "amb_museum_neg_maxtheatre"),
    d("sr_chunk37_her", 0.00, 0.30, 0.00, Kind::Unreferenced, "-"),
    d("sr_chunk37_hs", -407.74, 29.17, -1415.08, Kind::Shop, "shops_sr_city_$high_hair_front1"),
    d("sr_chunk37_js", -361.74, 29.14, -1471.18, Kind::Shop, "theft_sr_city_$high_jewel_npc002"),
    d("sr_chunk37b_cs", -466.96, 30.26, -1481.78, Kind::Shop, "vk06a_store2"),
    d("sr_chunk37b_nc", -332.59, 30.31, -1559.87, Kind::World, "pb_sr_city_$hig2_3_1nr"),
    d("sr_chunk38_greens", -238.66, 39.32, -1734.25, Kind::World, "amb_highend_neg_greens_b"),
    d("sr_chunk38_liq", 9.32, 26.39, -1735.70, Kind::Shop, "shops_sr_city_$condo_liq_out"),
    d("sr_chunk38_ps", -234.60, 21.80, -1871.20, Kind::Shop, "shops_sr_city_$condo_surg_front"),
    d("sr_chunk38_stream", 0.00, 0.30, 0.00, Kind::Unreferenced, "-"),
    d("sr_chunk39_apt", 488.29, 26.94, -1448.24, Kind::World, "wrsuburb_$c_sh_apart_f3_b1"),
    d("sr_chunk39_js", 545.30, 7.03, -1415.07, Kind::Shop, "shops_sr_city_$burbs_jewel_ala1"),
    d("sr_chunk39_mec", 609.24, 18.85, -1530.51, Kind::Shop, "shops_sr_city_$nav042"),
    d("sr_chunk39_nc", 555.34, 24.71, -1703.03, Kind::World, "amb_wrsuburb_neg_nightclub"),
    d("sr_chunk39_sc", 406.45, 25.53, -1706.70, Kind::World, "amb_wrsuburb_neg_stripclub"),
    d("sr_chunk40_musicstore", 369.08, 23.22, -1797.23, Kind::Shop, "shops_sr_city_$burbs_mus_000"),
    d("sr_chunk40_price", 342.28, 36.61, -2110.69, Kind::World, "amb_wrsuburb_neg_mansion"),
    d("sr_chunk40_stream", 0.00, 0.30, 0.00, Kind::Unreferenced, "-"),
    d("sr_hwy04_apt", 0.00, 0.30, 0.00, Kind::Unreferenced, "-"),
];

/// interior9: `--probe-doors`: which collision triangles / static objects sit
/// in the doorways (crib blue door blocks, gunshop door does not). Logs I9PROBE lines.
pub fn probe_doors() {
    {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else {
            eprintln!("SR1_PACKFILES not set, skipping");
            return;
        };
        let Ok(packs) = sr_formats::vpp::PackSet::open_dir(dir) else { return };
        let probes: [(&str, [f32; 3]); 6] = [
            ("sr_chunk04b", [658.5, -2.0, -149.5]),
            ("sr_chunk04b_crib", [658.5, -2.0, -149.5]),
            ("sr_chunk04b", [651.0, -3.0, -151.6]),
            ("sr_chunk04b_crib", [651.0, -3.0, -151.6]),
            ("sr_chunk02", [678.3, -3.0, 118.9]),
            ("sr_chunk02_gunshop", [678.3, -3.0, 118.9]),
        ];
        for (chunk, p) in probes {
            let Ok(data) = packs.read(&format!("{chunk}.bbchunk_xbox2")) else {
                eprintln!("I9PROBE {chunk}: missing");
                continue;
            };
            let c = sr_chunk::parse(&data).ok();
            let r = 1.6f32;
            match sr_collision::extract(&data) {
                Ok((cm, _)) => {
                    let mut per: std::collections::BTreeMap<u32, (usize, [f32; 3], [f32; 3])> = Default::default();
                    for (t, tri) in cm.triangles.iter().enumerate() {
                        let v: Vec<[f32; 3]> = tri.iter().map(|&i| cm.vertices[i as usize]).collect();
                        let lo = [0, 1, 2].map(|k| v.iter().map(|q| q[k]).fold(f32::MAX, f32::min));
                        let hi = [0, 1, 2].map(|k| v.iter().map(|q| q[k]).fold(f32::MIN, f32::max));
                        if (0..3).all(|k| lo[k] <= p[k] + r && hi[k] >= p[k] - r) {
                            let inst = cm.instances.get(t).copied().unwrap_or(u32::MAX);
                            let e = per.entry(inst).or_insert((0, [f32::MAX; 3], [f32::MIN; 3]));
                            e.0 += 1;
                            for k in 0..3 {
                                e.1[k] = e.1[k].min(lo[k]);
                                e.2[k] = e.2[k].max(hi[k]);
                            }
                        }
                    }
                    for (inst, (n, lo, hi)) in per {
                        let names: Vec<&str> = c
                            .as_ref()
                            .map(|c| c.objects.iter().filter(|o| o.instance == Some(inst as usize)).map(|o| o.name.as_str()).collect())
                            .unwrap_or_default();
                        eprintln!("I9PROBE {chunk} coll inst {inst} tris {n} {lo:?}..{hi:?} {names:?}");
                    }
                }
                Err(e) => eprintln!("I9PROBE {chunk}: collision {e}"),
            }
            if let Some(c) = &c {
                for o in &c.objects {
                    let n = o.name.to_ascii_lowercase();
                    let far = (0..3).all(|k| o.bounds_min[k] <= p[k] + 30.0 && o.bounds_max[k] >= p[k] - 30.0);
                    if far && (n.contains("door") || n.contains("mover") || n.contains("gate") || n.contains("entr")) {
                        eprintln!("I9DOOR {chunk} obj {} inst {:?} flags {:#x} {:?}..{:?}", o.name, o.instance, o.flags, o.bounds_min, o.bounds_max);
                    }
                }
                for o in &c.objects {
                    let near = (0..3).all(|k| o.bounds_min[k] <= p[k] + 3.0 && o.bounds_max[k] >= p[k] - 3.0);
                    if near {
                        eprintln!("I9PROBE {chunk} obj {} inst {:?} flags {:#x} {:?}..{:?}", o.name, o.instance, o.flags, o.bounds_min, o.bounds_max);
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// int154 (#287 USER: "a lot of interiors still don't load"), switch STILWATER_INT154 (=0 old: centre + 110 m radius only).
//
// RETAIL RULE (VERIFIED, exe 8250FB68 = the stream trigger query): the city holds one 3D trigger volume per chunk (44-byte
// descriptors, read from the running game: InteriorLab log, 160 descriptors) and streams EVERY interior whose volume holds
// the player, in free roam too: shops, clubs and also the mission rooms and the cutscene sets (they stand inside their own
// closed buildings). Kind::Mission / Kind::Cutscene / Kind::Unreferenced are only "which .cts names it", not a reason to hide
// it. The exceptions, per chunk:
//  - sr_chunk32_ms / _ms2 / _ms3: the SAME 150 m tower three times. 8250FD14.. swaps the name by the number that the script
//    call music_studio_set_state wrote (824D40F0): 0 = ms, 1 = ms2 (vk02 end, vk06b end), 2 = ms3 (vk03a / vk05 start).
//  - sr_chunk32_yacht: skipped while yacht_set_state (824D4128) is 0; only the finale (tss03 unlock, mission_global.lua) sets 1.
//  - sr_chunk34_vk09: geometry box cut at y 140 (penthouse on the roof), its retail trigger is the lift on the ground.
//  - *_stream, sr_chunk37_her, sr_hwy04_apt: their static objects are the base city's own ones once more (05_stream 120/120,
//    11b_stream 40/40, 11b_stream2 113/114, 38_stream 54/54, 40_stream 119/120, 37_her 13/13, hwy04_apt 102/102, same name +
//    same box): retail shows them while the base chunk is NOT streamed. We stream the base chunk, so never drawn (double).
// Boxes: ENGINE space lo xyz, hi xyz. `geo` = the chunk's own geometry (chunk header cut by its static objects), `trig` = retail.

pub fn int154_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_INT154").as_deref() != Ok("0"))
}

/// QA: STILWATER_INT154_FORCE=chunk,chunk = these are always on.
fn force154() -> &'static [String] {
    static F: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    F.get_or_init(|| std::env::var("STILWATER_INT154_FORCE").map(|v| v.split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect()).unwrap_or_default())
}

/// Chunks whose geometry the streamed base city already has (see above).
pub const DOUBLE154: [&str; 7] =
    ["sr_chunk05_stream", "sr_chunk11b_stream", "sr_chunk11b_stream2", "sr_chunk37_her", "sr_chunk38_stream", "sr_chunk40_stream", "sr_hwy04_apt"];
const TOWER154: [&str; 3] = ["sr_chunk32_ms", "sr_chunk32_ms2", "sr_chunk32_ms3"];

pub fn is_tower154(chunk: &str) -> bool {
    TOWER154.iter().any(|t| t.eq_ignore_ascii_case(chunk))
}

/// The retail script states that pick chunks, derived from the story (music_studio_set_state / yacht_set_state calls in
/// vk02.lua:470, vk03a.lua:144, vk05.lua:136, vk06b.lua:369, mission_global.lua:767), so saves need no new field.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Story154 {
    pub tower: u8,
    pub yacht: bool,
}

impl Story154 {
    pub fn new(done: &[String], active: Option<&str>) -> Self {
        let has = |m: &str| done.iter().any(|d| d.eq_ignore_ascii_case(m));
        let runs = |m: &str| active.is_some_and(|a| a.eq_ignore_ascii_case(m));
        let tower = if runs("vk03a") || runs("vk05") {
            2
        } else if has("vk06b") {
            1
        } else if has("vk03a") || has("vk05") {
            2
        } else if has("vk02") {
            1
        } else {
            0
        };
        Self { tower, yacht: has("tss03") || runs("tss03") || has(crate::sr1fix57::FIN112_SEEN) }
    }
    pub fn tower_chunk(&self) -> &'static str {
        TOWER154[usize::from(self.tower.min(2))]
    }
    /// May this chunk stream in free roam now?
    pub fn allows(&self, chunk: &str) -> bool {
        if is_tower154(chunk) {
            return chunk == self.tower_chunk();
        }
        if chunk == "sr_chunk32_yacht" {
            return self.yacht;
        }
        !DOUBLE154.contains(&chunk)
    }
}

/// A cutscene's chunks on top of the active set: its tower version replaces the free-roam one.
pub fn with_cutscene154(active: &[String], chunks: &[String]) -> Vec<String> {
    let tower = int154_on() && chunks.iter().any(|c| is_tower154(c.trim_end_matches(".bbchunk_xbox2")));
    active.iter().filter(|a| !(tower && is_tower154(a))).chain(chunks).cloned().collect()
}

pub struct Box154 {
    pub chunk: &'static str,
    pub geo: [i16; 6],
    pub trig: [i16; 6],
}

/// Metres outside the box (x/z); None = too far above / below.
fn out154(b: &[i16; 6], p: Vec3) -> Option<f32> {
    let f = |k: usize| f32::from(b[k]);
    if p.y < f(1) - 40.0 || p.y > f(4) + 40.0 {
        return None;
    }
    let dx = (f(0) - p.x).max(p.x - f(3)).max(0.0);
    let dz = (f(2) - p.z).max(p.z - f(5)).max(0.0);
    Some(dx.max(dz))
}

impl Box154 {
    pub fn wanted(&self, p: Vec3, on: bool) -> bool {
        let m = if on { 30.0 } else { 0.0 }; // hysteresis
        out154(&self.trig, p).is_some_and(|d| d <= 10.0 + m) || out154(&self.geo, p).is_some_and(|d| d <= 30.0 + m)
    }
}

/// world.rs capped: variant `stem` is streamed even when its base chunk is not one of the few full chunks: you stand in or
/// next to it, or it is a building of its own (the tower, seen from far away, retail trigger 770 x 600 m).
pub fn alone154(stem: &str, pos: Vec3) -> bool {
    int154_on() && (is_tower154(stem) || BOXES154.iter().find(|b| b.chunk.eq_ignore_ascii_case(stem)).is_some_and(|b| out154(&b.geo, pos).is_some_and(|d| d <= 60.0)))
}

/// night169: is `p` inside the geometry box of a known interior (+1 m)? (NIGHTLIGHT169 keeps the old ambient indoors.)
pub fn inside169(p: Vec3) -> bool {
    BOXES154.iter().any(|b| {
        let f = |k: usize| f32::from(b.geo[k]);
        p.x >= f(0) - 1.0 && p.x <= f(3) + 1.0 && p.y >= f(1) - 1.0 && p.y <= f(4) + 1.0 && p.z >= f(2) - 1.0 && p.z <= f(5) + 1.0
    })
}

/// int154 QA: STILWATER_INT154_TOUR="name,x,y,z,yaw,pitch;..." (ENGINE space, feet): the player stands at every spot for
/// STILWATER_INT154_WAIT s (default 8), shot <STILWATER_INT154_TAG>_<name>_a (asked yaw) and _b (yaw + 150), one log line
/// `int154 TOUR` per spot: chunks live, resident or not, feet height, ground under the feet, frame time. Unset = nothing.
pub fn tour154_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_INT154_TOUR").is_ok_and(|v| !v.trim().is_empty()))
}

#[derive(Default)]
struct Tour154 {
    stops: Vec<(String, [f32; 5])>,
    at: usize,
    t: f32,
    fly: f32,
    begun: bool,
    dts: Vec<f32>,
    most: usize,
}

pub fn tour154(
    dt: f32,
    blocked: bool,
    keys: &mut std::collections::HashSet<winit::keyboard::KeyCode>,
    player: &mut crate::player::Player,
    camera: &mut sr_render::FlyCamera,
    live: &[String],
    world: &crate::world::World,
) -> (bool, Option<String>) {
    thread_local!(static T: std::cell::RefCell<Tour154> = std::cell::RefCell::new(Tour154::default()));
    T.with(|c| {
        let mut q = c.borrow_mut();
        let env = |k: &str| std::env::var(k).ok();
        if !q.begun {
            q.begun = true;
            q.stops = env("STILWATER_INT154_TOUR").unwrap_or_default().split(';').filter_map(|s| {
                let w: Vec<&str> = s.split(',').map(str::trim).collect();
                let f = |k: usize| w.get(k).and_then(|v| v.parse::<f32>().ok());
                Some((w.first()?.to_string(), [f(1)?, f(2)?, f(3)?, f(4).unwrap_or(0.0), f(5).unwrap_or(-5.0)]))
            }).collect();
            let hard = 120 + q.stops.len() as u64 * 40;
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(hard));
                log::error!("int154 tour: watchdog exit");
                crate::exit147(4);
            });
        }
        if blocked {
            return (false, None);
        }
        // "^name" = free camera at x,y,z (yaw, pitch), one shot; "~name" = glide there from the last camera position at
        // STILWATER_INT154_SPEED m/s (default 22), log line with the frame times of the glide (streaming cost route).
        if let Some((name, [x, y, z, yaw, pitch])) = q.stops.get(q.at).cloned()
            && (name.starts_with('^') || name.starts_with('~'))
        {
            keys.clear();
            if player.active {
                player.toggle(camera);
            }
            let to = Vec3::new(x, y, z);
            (camera.yaw_deg, camera.pitch_deg) = (yaw, pitch);
            if q.t == 0.0 {
                q.dts.clear();
                q.most = 0;
            }
            q.t += dt;
            q.most = q.most.max(live.len());
            if name.starts_with('~') {
                let v = env("STILWATER_INT154_SPEED").and_then(|v| v.parse::<f32>().ok()).unwrap_or(22.0);
                q.dts.push(dt);
                let d = to - camera.pos;
                camera.pos += d.normalize_or_zero() * (v * dt.min(0.1)).min(d.length());
                if d.length() < 0.5 {
                    let mut s = std::mem::take(&mut q.dts);
                    s.sort_by(f32::total_cmp);
                    let ms = |k: usize| s.get(k.min(s.len() - 1)).copied().unwrap_or(0.0) * 1000.0;
                    let n = s.len();
                    let over = |m: f32| s.iter().filter(|d| **d > m / 1000.0).count();
                    log::info!(
                        "int154 GLIDE {name}: {n} frames {:.1} s mean {:.2} median {:.2} p95 {:.2} p99 {:.2} worst {:.1} ms, over 25 ms {} over 33 ms {} over 50 ms {}, most live {} resident chunks {}",
                        q.t, s.iter().sum::<f32>() / n as f32 * 1000.0, ms(n / 2), ms(n * 95 / 100), ms(n * 99 / 100), ms(n - 1), over(25.0), over(33.0), over(50.0), q.most, world.loaded_count()
                    );
                    q.t = 0.0;
                    q.at += 1;
                }
                return (false, None);
            }
            camera.pos = to;
            let wait = env("STILWATER_INT154_WAIT").and_then(|v| v.parse::<f32>().ok()).unwrap_or(8.0);
            if q.t >= wait {
                log::info!("int154 AIR {name}: {x:.0} {y:.0} {z:.0} live {live:?}");
                q.t = 0.0;
                q.at += 1;
                let tag = env("STILWATER_INT154_TAG").unwrap_or_else(|| "int154".into());
                return (false, Some(format!("{tag}_{}", name.replace('^', "air_"))));
            }
            return (false, None);
        }
        if !player.active {
            q.fly += dt;
            if q.fly > 1.0 {
                q.fly = 0.0;
                player.toggle(camera);
            }
            return (false, None);
        }
        keys.clear();
        let Some((name, [x, y, z, yaw, pitch])) = q.stops.get(q.at).cloned() else { return (true, None) };
        let wait = env("STILWATER_INT154_WAIT").and_then(|v| v.parse::<f32>().ok()).unwrap_or(8.0);
        let before = q.t;
        if before == 0.0 {
            player.place(Vec3::new(x, y, z), yaw.to_radians());
            q.dts.clear();
        }
        q.t += dt;
        let t = q.t;
        if before < wait * 0.6 && t >= wait * 0.6 {
            player.place(Vec3::new(x, y, z), yaw.to_radians()); // again: after a jump the room's floor was not loaded yet
        }
        camera.yaw_deg = if t < wait + 0.5 { yaw } else { yaw + 150.0 };
        camera.pitch_deg = pitch;
        if t > wait * 0.5 && t < wait {
            q.dts.push(dt);
        }
        let tag = env("STILWATER_INT154_TAG").unwrap_or_else(|| "int154".into());
        if before < wait && t >= wait {
            let p = player.position();
            let up: Vec<&str> = live.iter().filter(|l| world.slots.iter().any(|s| s.is_resident() && s.name.trim_end_matches(".bbchunk_xbox2").eq_ignore_ascii_case(l))).map(String::as_str).collect();
            let mut d = q.dts.clone();
            d.sort_by(f32::total_cmp);
            let ms = |k: usize| d.get(k).copied().unwrap_or(0.0) * 1000.0;
            log::info!(
                "int154 TOUR {name}: asked {x:.1} {y:.1} {z:.1} feet {:.1} {:.2} {:.1} ground {:?} live {live:?} resident {up:?} frame median {:.2} p95 {:.2} ms",
                p.x, p.y, p.z, player.ground_at(p + Vec3::Y * 0.3), ms(d.len() / 2), ms(d.len() * 95 / 100)
            );
            return (false, Some(format!("{tag}_{name}_a")));
        }
        if before < wait + 1.2 && t >= wait + 1.2 {
            q.t = 0.0;
            q.at += 1;
            return (false, Some(format!("{tag}_{name}_b")));
        }
        (false, None)
    })
}

const fn b(chunk: &'static str, geo: [i16; 6], trig: [i16; 6]) -> Box154 {
    Box154 { chunk, geo, trig }
}

pub static BOXES154: &[Box154] = &[
    b("sr_chunk02_church", [728, -4, 59, 779, 22, 103], [709, -6, 47, 817, 30, 128]),
    b("sr_chunk02_gunshop", [655, -4, 108, 678, 1, 129], [615, -7, 60, 725, 13, 163]),
    b("sr_chunk02_liquor", [695, -4, 34, 717, 3, 57], [663, -7, -6, 753, 13, 89]),
    b("sr_chunk02_mec", [906, -4, 37, 926, 2, 69], [804, -7, 4, 947, 13, 157]),
    b("sr_chunk03_min", [814, -4, 338, 839, 2, 366], [743, -5, 313, 900, 14, 451]),
    b("sr_chunk04_cs", [395, -5, 84, 422, 2, 100], [288, -7, 19, 553, 13, 140]),
    b("sr_chunk04_ps", [406, -5, -33, 421, 1, -19], [382, -7, -48, 453, 13, 24]),
    b("sr_chunk04b_crib", [643, -4, -167, 663, 1, -147], [623, -7, -176, 671, 13, -122]),
    b("sr_chunk05_ls", [250, -4, 397, 271, 1, 423], [236, -7, 378, 298, 13, 445]),
    b("sr_chunk05_mec01", [442, -4, 263, 460, 1, 281], [363, -11, 205, 473, 19, 357]),
    b("sr_chunk05_mec02", [67, -5, 365, 85, 1, 383], [51, -6, 356, 105, 13, 401]),
    b("sr_chunk05_stream", [36, -7, 259, 312, 30, 488], [-12, 14, 394, 215, 35, 571]),
    b("sr_chunk05_wh", [123, -3, 358, 153, 6, 387], [115, -7, 312, 236, 13, 438]),
    b("sr_chunk06_cs", [59, -10, 60, 97, 2, 86], [36, -7, -1, 124, 13, 110]),
    b("sr_chunk06_mt", [176, -8, 52, 199, 1, 74], [164, -7, 38, 220, 13, 94]),
    b("sr_chunk06_rt", [129, -4, -174, 171, 9, -123], [63, -12, -201, 194, 41, -65]),
    b("sr_chunk06_sc", [58, -4, -254, 112, 3, -203], [-1, -7, -317, 188, 15, -158]),
    b("sr_chunk06_tt", [18, -4, -92, 35, 1, -71], [0, -7, -128, 92, 13, -27]),
    b("sr_chunk06_vk3b", [-102, -6, -6, -1, 14, 125], [-87, -7, -7, -4, 34, 81]),
    b("sr_chunk07_bar", [-349, -4, -147, -329, 1, -136], [-361, -4, -163, -315, 15, -118]),
    b("sr_chunk07_loft", [-406, -5, -250, -378, 14, -232], [-451, -11, -303, -296, 29, -188]),
    b("sr_chunk07_ls", [-94, -5, -348, -72, 1, -324], [-114, -7, -367, -59, 13, -315]),
    b("sr_chunk07_pmp", [-5, -2, -312, 24, 2, -288], [-22, -7, -321, 27, 13, -274]),
    b("sr_chunk07_vk1", [-65, -5, -179, -22, 6, -135], [-95, -7, -186, -5, 13, -93]),
    b("sr_chunk08_ls", [-314, -4, -26, -293, 1, -7], [-334, -7, -43, -284, 13, 12]),
    b("sr_chunk08_vk4a", [-297, -7, 130, -248, 10, 162], [-296, -6, 117, -248, 20, 162]),
    b("sr_chunk08_vk4a_lobby", [-296, -2, 131, -265, 10, 159], [-330, -7, 59, -202, 46, 183]),
    b("sr_chunk09_arena", [-890, -7, -567, -714, 44, -372], [-844, -27, -356, -778, 124, -311]),
    b("sr_chunk09_cs", [-534, -4, -467, -513, 2, -445], [-564, -7, -488, -499, 13, -424]),
    b("sr_chunk09_linwh", [-1146, 1, -843, -1083, 14, -777], [-1282, -27, -900, -959, 124, -424]),
    b("sr_chunk09_mec", [-846, -5, -253, -827, 1, -234], [-856, -7, -271, -672, 13, -138]),
    b("sr_chunk09_ph", [-601, -5, -582, -571, 7, -556], [-623, -7, -607, -557, 13, -540]),
    b("sr_chunk10_cs", [-816, -4, 43, -791, 1, 66], [-818, -7, 12, -714, 13, 99]),
    b("sr_chunk10_mt", [-661, -4, -53, -619, 3, -4], [-702, -7, -75, -599, 13, 14]),
    b("sr_chunk10_trailer", [-929, -5, 79, -920, 0, 87], [-1021, -7, -46, -817, 13, 188]),
    b("sr_chunk11_chs", [-737, -4, 297, -713, 4, 332], [-774, -7, 287, -686, 13, 350]),
    b("sr_chunk11_gs", [-647, -8, 367, -572, 32, 461], [-666, -7, 417, -620, 13, 472]),
    b("sr_chunk11_ms", [-1042, -4, 274, -1001, 3, 285], [-1063, -7, 254, -997, 13, 303]),
    b("sr_chunk11b_stream", [-599, -8, 367, -447, 33, 524], [-768, -7, 370, -522, 13, 601]),
    b("sr_chunk11b_stream2", [-624, -22, 641, -448, 46, 812], [-651, -45, 820, -300, 56, 1168]),
    b("sr_chunk12_chop", [-300, -4, 292, -270, 3, 319], [-309, -7, 256, -168, 47, 389]),
    b("sr_chunk12_hs", [-731, -4, 581, -706, 3, 595], [-774, -7, 542, -664, 13, 606]),
    b("sr_chunk12_js", [-399, -4, 526, -377, 3, 548], [-419, -7, 482, -341, 13, 567]),
    b("sr_chunk12_lo", [-477, -4, 682, -463, 3, 703], [-513, -7, 653, -428, 13, 730]),
    b("sr_chunk12_ls", [-617, -9, 586, -585, 1, 617], [-633, -7, 559, -552, 13, 635]),
    b("sr_chunk12_mec", [-299, -4, 493, -280, 1, 511], [-342, -7, 462, -240, 13, 571]),
    b("sr_chunk12_tea", [-357, -8, 371, -330, 6, 405], [-382, -7, 345, -317, 13, 422]),
    b("sr_chunk12_tt", [-424, -4, 447, -411, 1, 458], [-437, -7, 412, -398, 13, 481]),
    b("sr_chunk13_cs", [-218, -4, 581, -198, 1, 598], [-235, -7, 548, -189, 13, 611]),
    b("sr_chunk13_hs", [-7, -4, 502, 5, 1, 517], [-22, -7, 484, 24, 13, 547]),
    b("sr_chunk13_lc1", [68, -4, 480, 88, 6, 496], [42, -7, 455, 88, 13, 518]),
    b("sr_chunk13_nc", [-141, -5, 523, -122, 2, 555], [-156, -7, 513, -109, 13, 576]),
    b("sr_chunk13_ps", [40, -8, 677, 96, 74, 757], [-3, -7, 566, 67, 40, 805]),
    b("sr_chunk14_cs", [-239, -5, 1006, -221, 1, 1027], [-270, -7, 983, -192, 13, 1045]),
    b("sr_chunk14_hotel", [-247, -5, 1252, -209, 5, 1307], [-313, -6, 1190, -164, 14, 1343]),
    b("sr_chunk14_hotel2", [-242, -4, 1276, -198, 4, 1307], [-255, -8, 1252, -200, 13, 1309]),
    b("sr_chunk14_lopez", [-526, -1, 919, -442, 17, 1020], [-613, -8, 885, -372, 26, 1112]),
    b("sr_chunk14_sc", [-430, -4, 1269, -404, 4, 1298], [-459, -7, 1245, -361, 13, 1341]),
    b("sr_chunk15_ms", [59, -4, 1021, 101, 3, 1030], [15, -8, 986, 157, 11, 1071]),
    b("sr_chunk15_power", [90, -5, 1156, 129, 16, 1201], [39, -8, 1130, 170, 37, 1247]),
    b("sr_chunk16_broth", [175, -5, 576, 213, 7, 613], [165, -6, 570, 229, 13, 632]),
    b("sr_chunk16_dl", [454, -1, 547, 478, 7, 573], [416, -3, 516, 503, 16, 601]),
    b("sr_chunk16_law", [130, -4, 552, 143, 1, 570], [117, -6, 538, 166, 13, 583]),
    b("sr_chunk18_mec", [1083, 2, 785, 1106, 8, 808], [1018, -17, 665, 1203, 25, 857]),
    b("sr_chunk18_plastics", [1215, 12, 569, 1239, 22, 613], [1199, 6, 535, 1270, 32, 660]),
    b("sr_chunk18_steelmill", [905, -11, 543, 963, 28, 582], [903, -6, 542, 967, 95, 595]),
    b("sr_chunk19_chs", [759, 3, 847, 782, 11, 870], [718, -2, 811, 835, 18, 938]),
    b("sr_chunk19_tt", [1016, -6, 1098, 1037, 3, 1116], [981, -5, 1055, 1067, 14, 1148]),
    b("sr_chunk20_dl", [1172, -4, 1409, 1214, 10, 1449], [1159, -7, 1397, 1224, 13, 1458]),
    b("sr_chunk23_gs", [185, -4, 1358, 199, 2, 1375], [167, -5, 1341, 218, 14, 1390]),
    b("sr_chunk23_ls", [378, 3, 1264, 400, 9, 1282], [365, 1, 1253, 418, 20, 1299]),
    b("sr_chunk23_mec", [149, -4, 1288, 173, 1, 1312], [127, -5, 1275, 186, 14, 1330]),
    b("sr_chunk30_vkmart", [-74, -1, -1600, -32, 30, -1548], [-98, 19, -1650, -25, 39, -1542]),
    b("sr_chunk30b_cs", [-394, 17, -1597, -366, 23, -1572], [-450, 13, -1649, -313, 41, -1523]),
    b("sr_chunk30b_gs", [-163, 21, -1563, -147, 29, -1549], [-164, 19, -1583, -126, 39, -1542]),
    b("sr_chunk30b_mec", [-169, 21, -1646, -150, 27, -1628], [-172, 19, -1650, -136, 39, -1604]),
    b("sr_chunk30b_wh", [-230, 18, -1586, -201, 27, -1555], [-234, 19, -1650, -171, 39, -1523]),
    b("sr_chunk31_chpshp", [-28, 20, -1320, -8, 28, -1295], [-47, 19, -1322, 51, 38, -1252]),
    b("sr_chunk31_cs", [179, 16, -983, 208, 23, -955], [143, 13, -1004, 235, 32, -912]),
    b("sr_chunk31_parkg", [-117, 18, -1341, -9, 47, -1161], [-357, 5, -1442, 175, 66, -1044]),
    b("sr_chunk31_tat", [218, 19, -1159, 239, 24, -1137], [209, 19, -1160, 255, 38, -1116]),
    b("sr_chunk32_lo", [464, 15, -786, 485, 61, -747], [464, 11, -788, 485, 86, -746]),
    b("sr_chunk32_ms", [410, 16, -964, 493, 169, -890], [95, -20, -1176, 864, 99, -578]),
    b("sr_chunk32_ms2", [410, 15, -964, 493, 169, -890], [-2100, -734, -1038, -2057, -715, -995]),
    b("sr_chunk32_ms3", [410, 15, -964, 493, 169, -890], [-2116, -734, -983, -2073, -715, -941]),
    b("sr_chunk32_yacht", [758, -8, -801, 795, 8, -774], [551, -41, -966, 1118, 64, -548]),
    b("sr_chunk33_gs", [856, 14, -946, 874, 20, -929], [844, 13, -978, 911, 33, -913]),
    b("sr_chunk33_ms", [1082, 17, -1009, 1101, 23, -992], [1067, 14, -1026, 1114, 34, -978]),
    b("sr_chunk34_vk09", [863, 140, -1298, 923, 181, -1227], [913, 9, -1253, 919, 21, -1247]),
    b("sr_chunk34_wh", [1222, -3, -1254, 1250, 6, -1224], [1155, -8, -1368, 1321, 30, -1203]),
    b("sr_chunk35_dup", [859, -3, -1308, 935, 20, -1224], [578, -3, -1554, 1112, 101, -1051]),
    b("sr_chunk35_lo", [698, 23, -1117, 712, 28, -1096], [682, 20, -1136, 723, 39, -1092]),
    b("sr_chunk35_ls", [551, 30, -1416, 568, 36, -1395], [539, 27, -1427, 570, 47, -1390]),
    b("sr_chunk35_ps", [473, 24, -1325, 487, 31, -1294], [456, 20, -1327, 488, 40, -1290]),
    b("sr_chunk36_mt", [903, 23, -1684, 941, 34, -1651], [840, 16, -1748, 1014, 48, -1577]),
    b("sr_chunk37_her", [226, 17, -1401, 400, 158, -1235], [24, 5, -1246, 350, 38, -1132]),
    b("sr_chunk37_hs", [401, 28, -1417, 421, 33, -1400], [382, 27, -1464, 459, 47, -1408]),
    b("sr_chunk37_js", [352, 29, -1475, 367, 37, -1458], [285, 27, -1474, 383, 47, -1406]),
    b("sr_chunk37b_cs", [460, 29, -1493, 474, 37, -1471], [423, 27, -1549, 478, 47, -1464]),
    b("sr_chunk37b_nc", [319, 29, -1578, 358, 46, -1548], [282, 28, -1600, 370, 48, -1478]),
    b("sr_chunk38_greens", [208, 37, -1738, 243, 42, -1722], [192, 28, -1760, 261, 48, -1694]),
    b("sr_chunk38_liq", [-33, 21, -1771, 17, 32, -1721], [-125, 6, -1889, 88, 61, -1674]),
    b("sr_chunk38_ps", [200, 20, -1899, 248, 28, -1854], [92, 0, -2021, 299, 58, -1823]),
    b("sr_chunk38_stream", [376, 30, -1808, 489, 118, -1679], [356, 28, -1729, 514, 60, -1650]),
    b("sr_chunk39_apt", [-501, 14, -1483, -427, 31, -1425], [-526, 10, -1515, -398, 42, -1411]),
    b("sr_chunk39_js", [-554, 6, -1423, -539, 14, -1404], [-567, 5, -1439, -526, 24, -1388]),
    b("sr_chunk39_mec", [-626, 18, -1539, -606, 23, -1520], [-637, 16, -1557, -596, 36, -1507]),
    b("sr_chunk39_nc", [-574, 21, -1720, -537, 31, -1690], [-636, 15, -1746, -508, 41, -1637]),
    b("sr_chunk39_sc", [-423, 20, -1729, -395, 27, -1697], [-439, 16, -1746, -373, 36, -1697]),
    b("sr_chunk40_musicstore", [-383, 22, -1816, -361, 30, -1777], [-407, 19, -1846, -331, 39, -1757]),
    b("sr_chunk40_price", [-364, 0, -2134, -319, 43, -2088], [-565, -23, -2306, -175, 152, -1872]),
    b("sr_chunk40_stream", [-280, -10, -1745, -142, 34, -1677], [-298, 27, -1698, -69, 50, -1657]),
    b("sr_hwy04_apt", [-840, -5, 203, -597, 18, 332], [-871, 2, 99, -526, 50, 243]),
];

#[cfg(test)]
mod int154_tests {
    use super::*;

    fn set(s: &mut InteriorStreamer, p: [f32; 3]) -> Vec<String> {
        s.active.clear();
        s.update(Vec3::from(p), &[]);
        s.active.clone()
    }

    /// Every chunk of the table has a box, and standing in the middle of its room streams it, unless the rules above say why not.
    #[test]
    fn int154_no_walkin_without_position() {
        assert_eq!(INTERIORS.len(), BOXES154.len());
        let mut s = InteriorStreamer { story: Story154 { tower: 0, yacht: true }, ..Default::default() };
        for i in INTERIORS {
            let b = BOXES154.iter().find(|b| b.chunk == i.chunk).unwrap_or_else(|| panic!("{} has no box", i.chunk));
            let g = b.geo.map(f32::from);
            assert!(g[0] < g[3] && g[1] < g[4] && g[2] < g[5], "{} empty box", i.chunk);
            if i.known_pos() {
                let e = i.engine_pos();
                assert!(out154(&b.geo, e).is_some_and(|d| d <= 4.0), "{} box is not round its navpoint", i.chunk);
            }
            let got = set(&mut s, [(g[0] + g[3]) * 0.5, g[1] + 1.0, (g[2] + g[5]) * 0.5]);
            let skip = DOUBLE154.contains(&i.chunk) || (is_tower154(i.chunk) && i.chunk != "sr_chunk32_ms");
            assert_eq!(got.iter().any(|c| c == i.chunk), !skip, "{}", i.chunk);
            // ... and from every wall of it (big interiors: the door is far from the centre)
            if !skip {
                for p in [[g[0], g[1] + 1.0, g[2]], [g[3], g[1] + 1.0, g[5]], [g[0], g[1] + 1.0, g[5]], [g[3], g[1] + 1.0, g[2]]] {
                    assert!(set(&mut s, p).iter().any(|c| c == i.chunk), "{} at {p:?}", i.chunk);
                }
            }
        }
    }

    /// USER shot s152/06: the vk01 club.
    #[test]
    fn int154_user_club() {
        let mut s = InteriorStreamer::default();
        assert!(set(&mut s, [58.2, -2.0, -229.0]).iter().any(|c| c == "sr_chunk06_sc"));
    }

    #[test]
    fn int154_tower_and_yacht_states() {
        let d = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(Story154::new(&[], None).tower_chunk(), "sr_chunk32_ms");
        assert_eq!(Story154::new(&d(&["vk01", "vk02"]), None).tower_chunk(), "sr_chunk32_ms2");
        assert_eq!(Story154::new(&d(&["vk02"]), Some("vk03a")).tower_chunk(), "sr_chunk32_ms3");
        assert_eq!(Story154::new(&d(&["vk02", "vk03a", "vk05", "vk06b"]), None).tower_chunk(), "sr_chunk32_ms2");
        assert!(!Story154::new(&d(&["wr09"]), None).allows("sr_chunk32_yacht"));
        assert!(Story154::new(&d(&["tss03"]), None).allows("sr_chunk32_yacht"));
        // vk05.cts names two versions of the tower; only the script's one streams.
        let mut s = InteriorStreamer { story: Story154 { tower: 2, yacht: false }, ..Default::default() };
        s.update(Vec3::new(450.0, 18.0, -920.0), &d(&["sr_chunk32_ms3", "sr_chunk32_ms"]));
        assert_eq!(s.active.iter().filter(|c| is_tower154(c)).count(), 1);
        assert_eq!(with_cutscene154(&s.active, &d(&["sr_chunk32_ms2"])).iter().filter(|c| is_tower154(c)).count(), 1);
    }

    /// Streaming cost: never more than 5 interiors live at once anywhere in the city (old rule: 4).
    #[test]
    fn int154_live_count() {
        let mut s = InteriorStreamer { story: Story154 { tower: 0, yacht: true }, ..Default::default() };
        let mut most = 0;
        for x in (-1100..1500).step_by(25) {
            for z in (-2150..1650).step_by(25) {
                most = most.max(set(&mut s, [x as f32, 0.0, z as f32]).len()).max(set(&mut s, [x as f32, 25.0, z as f32]).len());
            }
        }
        assert!(most <= 5, "{most} interiors live at once");
    }

    /// Report (cargo test ... int154_blocked -- --ignored --nocapture, needs SR1_PACKFILES): road / pavement navmesh spots of
    /// the base city that the collision of an interior chunk covers (something stands 0.4 .. 1.9 m above the mesh).
    #[test]
    #[ignore]
    fn int154_blocked() {
        let packs = sr_formats::vpp::PackSet::open_dir(std::env::var("SR1_PACKFILES").unwrap()).unwrap();
        let s = Story154 { tower: 0, yacht: true };
        let mut base: std::collections::HashMap<&str, Option<sr_collision::CollisionMesh>> = Default::default();
        let mut nav: std::collections::HashMap<String, Vec<(bool, [f32; 3])>> = Default::default();
        for b in BOXES154.iter().filter(|b| s.allows(b.chunk)) {
            let Ok(data) = packs.read(&format!("{}.bbchunk_xbox2", b.chunk)) else { println!("BLK {} missing", b.chunk); continue };
            let Ok((cm, _)) = sr_collision::extract(&data) else { println!("BLK {} no collision", b.chunk); continue };
            let g = b.geo.map(f32::from);
            let mut hit: [Vec<[i32; 3]>; 2] = Default::default();
            let mut seen = [0usize; 2];
            // every city chunk may own the street in front of it
            for c in ["02", "03", "04", "04b", "05", "06", "07", "08", "09", "10", "11", "11b", "12", "13", "14", "15", "16", "17", "18", "19", "20", "31", "32", "33", "34", "35", "36", "37", "38", "39", "40"] {
                let pts = nav.entry(c.into()).or_insert_with(|| {
                    let mut v = vec![];
                    let Ok(d) = packs.read(&format!("sr_chunk{c}.bbchunk_xbox2")) else { return v };
                    let Ok(m) = sr_ai::navmesh::chunk_navmeshes(&d) else { return v };
                    for (road, m) in [(true, m.vehicle), (false, m.pedestrian)] {
                        let Some(m) = m else { continue };
                        for t in &m.triangles {
                            let p = t.vertices.map(|i| m.points[i as usize]);
                            let [a, b, c] = p;
                            let n = ((b - a).length().max((c - a).length()) / 1.5).ceil().clamp(1.0, 40.0) as i32;
                            for i in 0..n {
                                for j in 0..n - i {
                                    let q = a + (b - a) * ((i as f32 + 0.33) / n as f32) + (c - a) * ((j as f32 + 0.33) / n as f32);
                                    v.push((road, q.to_array()));
                                }
                            }
                        }
                    }
                    v
                });
                for (road, p) in pts.iter().filter(|(_, p)| p[0] > g[0] - 2.0 && p[0] < g[3] + 2.0 && p[2] > g[2] - 2.0 && p[2] < g[5] + 2.0 && p[1] > g[1] - 3.0 && p[1] < g[4] + 3.0) {
                    let k = usize::from(!road);
                    seen[k] += 1;
                    if cm.raycast([p[0], p[1] + 1.9, p[2]], [0.0, -1.0, 0.0]).is_some_and(|t| t < 1.5)
                        && !base.entry(c).or_insert_with(|| packs.read(&format!("sr_chunk{c}.bbchunk_xbox2")).ok().and_then(|d| sr_collision::extract(&d).ok()).map(|e| e.0)).as_ref().is_some_and(|m| m.raycast([p[0], p[1] + 1.9, p[2]], [0.0, -1.0, 0.0]).is_some_and(|t| t < 1.5))
                    {
                        hit[k].push([p[0] as i32, (p[1] * 10.0) as i32, p[2] as i32]);
                    }
                }
            }
            println!("BLK {} road {}/{} walk {}/{} e.g. {:?} {:?}", b.chunk, hit[0].len(), seen[0], hit[1].len(), seen[1], hit[0].iter().step_by(hit[0].len() / 5 + 1).collect::<Vec<_>>(), hit[1].iter().step_by(hit[1].len() / 5 + 1).collect::<Vec<_>>());
        }
    }

    /// int156 report (SHADOWOCC156 census): every chunk object named *shadowocc* or without object flag 0x10000000.
    #[test]
    #[ignore]
    fn int156_occ_census() {
        let packs = sr_formats::vpp::PackSet::open_dir(std::env::var("SR1_PACKFILES").unwrap()).unwrap();
        let names: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.clone()).collect();
        let (mut occ, mut noflag, mut all) = (0, 0, 0);
        for n in names {
            let Ok(d) = packs.read(&n) else { continue };
            let Ok(k) = sr_chunk::parse(&d) else { println!("CEN {n} parse error"); continue };
            for o in &k.objects {
                all += 1;
                let so = o.name.to_ascii_lowercase().contains("shadowocc");
                let nf = o.flags & 0x1000_0000 == 0;
                occ += usize::from(so);
                noflag += usize::from(nf);
                if so || nf {
                    println!("CEN {n} {} flags {:#x} occ {so} inst {:?} {:.0?} {:.0?}", o.name, o.flags, o.instance, o.bounds_min, o.bounds_max);
                }
            }
        }
        println!("CEN total objects {all} shadowocc {occ} without 0x10000000 {noflag}");
    }

    /// int156 report: per object of the chunks in INT156_INST: object flags, instance flags, meshes / triangles drawn (normal parse)
    /// and present with no instance skip mask (what the instance-flag rules drop).
    #[test]
    #[ignore]
    fn int156_inst() {
        let packs = sr_formats::vpp::PackSet::open_dir(std::env::var("SR1_PACKFILES").unwrap()).unwrap();
        for c in std::env::var("INT156_INST").unwrap_or("sr_chunk09_linwh,sr_chunk20_dl".into()).split(',') {
            let d = packs.read(&format!("{c}.bbchunk_xbox2")).unwrap();
            let l = sr_chunk::layout::walk(&d).unwrap();
            let locals = sr_chunk::local_meshes(&d, &l).unwrap();
            let k = sr_chunk::build(&d, &l, &locals).unwrap();
            let all = sr_chunk::build_masked(&d, &l, &locals, 0).unwrap();
            let tris = |ch: &sr_chunk::Chunk, i: usize| ch.meshes.iter().filter(|m| m.instance == i).map(|m| m.indices.len() / 3).sum::<usize>();
            for (i, inst) in all.instances.iter().enumerate() {
                let o = all.objects.iter().find(|o| o.instance == Some(i));
                println!("INS {c} #{i} {} objflags {:#x} instflags {:#x} tris drawn {} all {}", o.map_or("-", |o| o.name.as_str()), o.map_or(0, |o| o.flags), inst.flags, tris(&k, i), tris(&all, i));
            }
        }
    }

    /// Report: static objects of the chunks in INT154_OBJ (default: the odd looking ones).
    #[test]
    #[ignore]
    fn int154_objects() {
        let packs = sr_formats::vpp::PackSet::open_dir(std::env::var("SR1_PACKFILES").unwrap()).unwrap();
        for c in std::env::var("INT154_OBJ").unwrap_or("sr_chunk09_linwh,sr_chunk19_chs,sr_chunk20_dl,sr_chunk09_ph".into()).split(',') {
            let d = packs.read(&format!("{c}.bbchunk_xbox2")).unwrap();
            let k = sr_chunk::parse(&d).unwrap();
            for o in &k.objects {
                println!("OBJ {c} {} flags {:#x} inst {:?} {:.0?} {:.0?}", o.name, o.flags, o.instance, o.bounds_min, o.bounds_max);
            }
        }
    }
}
