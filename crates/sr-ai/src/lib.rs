// SPDX-License-Identifier: Apache-2.0
//! Ambient traffic and pedestrian simulation for the Saints Row world.
//!
//! The crate has three deliberately separate layers. [`nav`] reads the exact
//! big-endian `nav908` payload and the separate PVS/PVSV visibility formats.
//! [`graph`] holds a world-space lane/sidewalk graph built from decoded points
//! and links. [`simulation`] advances cars and pedestrians without rendering or
//! engine state. [`tables`] turns the retail XTBL population data into a safe,
//! deterministic selection model.

mod error;
pub mod graph;
pub mod diagnostics;
pub mod nav;
pub mod navmesh;
pub mod roads;
pub mod path;
pub mod population;
pub mod simulation;
pub mod spawns;
pub mod tables;
pub mod world_nav;

pub use error::Error;
pub use diagnostics::{validate_all, GraphDiagnostics, NavDiagnostics, PopulationDiagnostics, PvsDiagnostics};
pub use graph::{GraphBuilder, GraphEdge, GraphNode, Intersection, LaneKind, NavPoint, NavPointKind, WorldGraph};
pub use nav::{parse_chunk_nav, ChunkNav, NavCounts, NavRecord28, NavRecord24, NavReferenceReport, PvsFile, PvsvFile, RawNavSection, ResolvedNavRecord};
pub use path::{graph_bounds, nearest_edge, project_to_edge, shortest_route, EdgeProjection, GraphBounds, Route, SpatialGraphBuilder, SpatialGraphConfig};
pub use population::{select_pedestrian, select_vehicle, ActivePopulation, PopulationProfile, PopulationResolver, SpawnSelection};
pub use simulation::{AgentKind, AgentState, PedMode, SimConfig, TrafficSim};
pub use spawns::{engine_to_game, game_to_engine, parse_cts_regions, CoordinateSpace, PopulationBudget, SpawnCap, SpawnRegion, SpawnRegionIndex};
pub use tables::{DistrictPopulation, PopulationCategory, PopulationTables, SpawnGroup, SpawnGroupKind, TimeOfDay};
pub use world_nav::{WorldNav, WorldNavChunk};

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    #[test]
    fn graph_and_simulation_are_deterministic() {
        let mut b = GraphBuilder::new();
        let a = b.add_point(NavPoint::road(Vec3::new(0.0, 0.0, 0.0)));
        let c = b.add_point(NavPoint::road(Vec3::new(80.0, 0.0, 0.0)));
        b.link(a, c, LaneKind::RegularTraffic, 10.0).expect("valid link");
        b.link(c, a, LaneKind::RegularTraffic, 10.0).expect("valid link");
        let graph = b.finish().expect("valid graph");
        let tables = PopulationTables::default();
        let mut sim = TrafficSim::new(graph, tables);
        let first = sim.update(0.016, Vec3::new(-80.0, 0.0, 0.0)).to_vec();
        let second = sim.update(0.016, Vec3::new(-80.0, 0.0, 0.0)).to_vec();
        assert_eq!(first.len(), second.len());
    }

    #[test]
    fn real_chunks_parse_when_configured() {
        if std::env::var_os("SR1_PACKFILES").is_none() { return; }
        let packs = sr_formats::vpp::PackSet::open_default().expect("SR1_PACKFILES must be readable");
        let (mut seen, mut ok) = (0usize, 0usize);
        for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
            let bytes = archive.read(entry).expect("chunk entry must be readable");
            // Only retail v85 chunks carry nav908 (gdc_buildings2 is an older v57 demo chunk).
            if bytes.len() >= 8 && u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) != 85 { println!("skip {} (not v85)", entry.name); continue; }
            seen += 1;
            match parse_chunk_nav(&bytes) {
                Ok(chunk) => { assert_eq!(chunk.counts.total_bytes(), chunk.raw.len()); ok += 1; }
                Err(e) => println!("nav FAIL {}: {e}", entry.name),
            }
        }
        println!("chunk nav: {ok}/{seen} parse");
        assert!(seen > 0, "SR1_PACKFILES contains no .bbchunk_xbox2 entries");
        assert_eq!(ok, seen, "every retail chunk's nav908 section must parse");
    }

    #[test]
    fn real_population_tables_parse_when_configured() {
        if std::env::var_os("SR1_PACKFILES").is_none() { return; }
        let set = sr_tables::TableSet::open_default().expect("SR1_PACKFILES must be readable");
        let tables = PopulationTables::from_tables(&set).expect("population tables parse");
        assert!(!tables.categories.is_empty());
        assert!(!tables.neighborhoods.is_empty());
        assert!(tables.lane_speed(LaneKind::Highway) > tables.lane_speed(LaneKind::RegularTraffic));
    }

    #[test]
    fn real_visibility_files_parse_when_present() {
        if std::env::var_os("SR1_PACKFILES").is_none() { return; }
        let packs = sr_formats::vpp::PackSet::open_default().expect("SR1_PACKFILES must be readable");
        for (_, entry) in packs.by_extension("pvsv_xbox2").take(16) {
            let bytes = packs.read(&entry.name).expect("PVSV entry must be readable");
            let file = PvsvFile::parse(&bytes).expect("retail PVSV must parse");
            assert_eq!(file.portals.len(), file.portal_hulls.len());
            assert_eq!(file.volumes.len(), file.volume_hulls.len());
        }
        for (_, entry) in packs.by_extension("pvs_xbox2").take(16) {
            let bytes = packs.read(&entry.name).expect("PVS entry must be readable");
            assert!(PvsFile::parse(&bytes).is_ok(), "retail PVS header must parse");
        }
    }

    #[test]
    fn graph_components_are_reported_without_recursion() {
        let points = vec![NavPoint::road(Vec3::ZERO), NavPoint::road(Vec3::X), NavPoint::road(Vec3::new(100.0, 0.0, 0.0))];
        let mut builder = GraphBuilder::new();
        let a = builder.add_point(points[0].clone()); let b = builder.add_point(points[1].clone()); let c = builder.add_point(points[2].clone());
        builder.link(a, b, LaneKind::RegularTraffic, 10.0).expect("first link");
        builder.link(b, a, LaneKind::RegularTraffic, 10.0).expect("return link");
        let graph = builder.finish().expect("graph");
        assert_eq!(graph.connected_components().len(), 2);
        assert!(!graph.is_connected());
        assert_eq!(graph.node(c).map(|n| n.position), Some(points[2].position));
    }
}
