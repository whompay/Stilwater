// SPDX-License-Identifier: Apache-2.0
//! Ambient traffic adoption bundle for the Stilwater executable.
//!
//! The public surface is intentionally split into pure data/graph code and an
//! executable adapter.  `lane_graph` turns streamed vehicle FPBB surfaces into
//! conservative derived lanes; `director` owns the lifetime and AI of moving
//! cars.  `population` and its sibling modules are the table-backed density
//! layer copied from the population deliverable.  `hijack` is the existing
//! animation/seat state machine and is exposed unchanged for the exe adapter.

// adopt7: population/hijack/policy modules (audit.rs clips.rs hijack*.rs policy.rs population.rs region.rs
// response.rs runtime.rs selectors.rs traffic_rules.rs) were copies of other bundles that do not compile
// against this crate root; they are kept on disk but not built. The exe uses peds.rs population + drive.rs entry.
pub mod director;
pub mod lane_graph;
// s9-lanes: authored-lane investigation and conservative FPBB fallback.
pub mod sr1_lanes;
pub mod streaming;
// traffic19: road-surface masks from the collision textures (lane fit + ground-truth metric).
pub mod road_mask;
// traffic20: the retail SR1 traffic lane network (sr_city.bbcity_xbox2).
pub mod retail_net;
pub mod junc143; // bugs143: junction right-of-way by turn lanes (#219)
pub use road_mask::{RoadMask, RoadMasks, Surface};

pub use director::{Density, DriveMetrics, DriveTally, FlatGround, TrafficCar, TrafficConfig, TrafficDirector,
    TrafficEvent, TrafficEventKind, TrafficObservation, TrafficView, Truth, VehicleFactory};
pub use lane_graph::{LaneConfig, LaneEdge, LaneGraph, LaneHit, LaneNode, SpawnPoint};
pub use sr1_lanes::{parse_chunk_lanes, sanitize_graph, two_way_lane_offsets};
pub use streaming::StreamTrafficChunk;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_graph_starts_empty_and_safe() {
        let d = TrafficDirector::default();
        assert!(d.graph.edges.is_empty());
        assert!(LaneGraph::default().nearest_lane(glam::Vec3::ZERO).is_none());
    }
}
