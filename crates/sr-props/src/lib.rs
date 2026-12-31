// SPDX-License-Identifier: Apache-2.0
//! Placement and physics metadata for world props in Saints Row 1 chunks.
//!
//! The crate deliberately keeps three format layers separate:
//!
//! * the front of a version-85 `.bbchunk_xbox2` is decoded through `sr-chunk`;
//! * the mesh-entry Havok MOPP blocks are decoded here into collision triangles;
//! * the `level_objects.xtbl` table is decoded into gameplay parameters.
//!
//! The main entry point is [`PropSet::for_chunk`].  It returns one instance for
//! each named static object, each file-side mover, and each otherwise-unclaimed
//! render instance.  Mover/HKCM data that is not understood is retained as raw
//! bytes instead of being guessed into a collision shape.

mod actions;
mod collision;
mod error;
mod math;
mod mover;
mod placement;
mod scene;
mod surface;
mod tables;
mod breakable;
mod tail;
mod trees;

pub use actions::{ActionId, ActionState, DoorState, MoverController};
pub use breakable::{BreakableRuntime, BreakableState, PropEvent};
pub use collision::{Aabb, Collision, CollisionTriangle, MeshCollision, MoppBlockInfo};
pub use error::{PropError, Result};
pub use math::{engine_transform, Transform};
pub use mover::{pose_with_transform, MoverCatalog, MoverPose, MoverValidation};
pub use placement::{parse_external_mesh, MeshRef, MoverRecord, MoverRuntime, PropInstance, PropKind, PropParams, PropSet};
pub use scene::{build_static_collision, flatten_world_triangles, parse_static_records, CollisionScene, PlacedCollision, StaticRecordRaw};
pub use surface::{classify as classify_surface, summarize_mesh, SurfaceKind, SurfaceMaterial};
pub use tables::{
    ActionEmitterSet, AnchorDef, CollisionSound, DamageMask, DamageSource, LevelObjectDef, ObjectFlags,
    PickupKind, PickupParams, PropTables,
};
pub use tail::{parse_spawns900, Placement900, RawTailSection};
pub use trees::{tree_hash, tree_placements, TreePlacement};

/// Parse a chunk and return its prop instances using tables loaded from a
/// [`sr_tables::TableSet`].  This is the concise API used by the world loader.
pub fn for_chunk(chunk: &[u8], tables: &sr_tables::TableSet) -> Result<Vec<PropInstance>> {
    PropSet::for_chunk(chunk, tables)
}

#[cfg(test)]
mod tests {
    use super::{engine_transform, Collision, PickupParams};
    use glam::Vec3;

    #[test]
    fn engine_transform_mirrors_translation_and_point() {
        let t = engine_transform([4.0, 2.0, -3.0], [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], 2.0);
        assert_eq!(t.position, Vec3::new(-4.0, 2.0, -3.0));
        // Local points are engine-space (already X-mirrored, like sr-chunk vertices): M = S*R*S*scale + mirrored t.
        assert_eq!(t.matrix.transform_point3(Vec3::new(1.0, 1.0, 1.0)), Vec3::new(-2.0, 4.0, -1.0));
    }

    #[test]
    fn pickup_classification_stays_explicit() {
        assert_eq!(PickupParams::classify("health_pickup").and_then(|p| p.kind), Some(crate::PickupKind::Health));
        assert!(PickupParams::classify("ordinary_barstool").is_none());
        assert!(matches!(Collision::None, Collision::None));
    }
}

