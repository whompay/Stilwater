# sr-props

`sr-props` decodes world-prop placement and physics metadata from Saints Row 1
version-85 `.bbchunk_xbox2` files. It is an incoming crate: adopt it into the
workspace after review, without changing the existing `sr-chunk` crate.

## API

```rust
let tables = sr_props::PropTables::from_table_set(&table_set)?;
let set = sr_props::PropSet::parse(&chunk_bytes, &tables)?;
for prop in &set.instances {
    let mesh = &prop.mesh;
    let world = prop.transform.matrix; // engine space; X is mirrored
    let collision = &prop.collision;
}

// Concise API used by the world loader:
let props = sr_props::PropSet::for_chunk(&chunk_bytes, &table_set)?;
```

`PropInstance` contains `mesh`, an engine-space `Transform`, typed `Collision`,
`PropKind`, and `PropParams`. `MeshRef::asset_name` identifies an external
`.smesh_xbox2`/version-28 asset when the placement name contains one; those bytes
can be decoded with `parse_external_mesh`, which delegates to
`sr-formats::mesh::parse`.

Static object instances use the chunk instance transform. Mover instances use
the 96-byte file-side mover transform. `Collision::Mesh` contains MOPP-selected
mesh-local triangles already mirrored into engine coordinates; applying the
instance transform produces world collision. `Collision::Bounds` is a local
mesh-AABB fallback only.

`BreakableRuntime` implements the table-driven damage/dislodge/death/expiry
state machine without coupling it to Rapier. `MoverController` implements the
script-facing action and `door_lock` state gate while preserving action names as
opaque IDs. `Collision::world_bounds` and `Collision::transformed_triangles`
are convenience methods for the physics adapter.

## What is verified

The implementation follows the checked-in evidence:

* `sr-chunk::layout::walk` decodes the big-endian front layout, including static
  records, instances, mesh entries, vertex buffers, materials, and the Havok
  collision byte range.
* `sr-chunk::tail::walk` lands at EOF and identifies `movers404` as a count,
  96-byte records, and a following opaque blob. Mover `id` (+8), position (+12),
  row rotation (+24), scale (+60), flags (+88), and raw bytes are preserved.
* The collision decoder follows `research/backrooms/mopp.py`: `PPOM` blocks are
  64-byte aligned relative to the collision blob; terminal keys map to
  `(batch << 16) | (batch_first_index + strip_position)`; the batch material id
  is retained as `surface_id`; degenerate and unresolved triangles are skipped.
  The final chunk-wide MOPP block is deliberately not treated as a triangle
  mesh.
* `level_objects.xtbl` fields for health, accepted damage, weight, material,
  friction, restitution, damping, lifetime, anchoring/dislodging, collision
  sounds, death effects, flags, COM, and action emitters are decoded into
  `LevelObjectDef`.
* `mesh_mover_actions.xtbl` names and the script-facing action/door state API
  are represented. The stock action names are opaque IDs, not hard-coded
  open/close semantics.
* The tail walk is retained as named raw sections. `spawns900` can be inspected
  as 84-byte `Placement900` records, but its fields are not promoted to a
  claimed pickup/light schema.

The real-data test opens every non-`_al` `sr_chunk*.bbchunk_xbox2` entry when
`SR1_PACKFILES` is set and prints counts by kind.

## Conservative/guessed boundaries

The HKCM `block556`, mover blob, runtime object table, dynamic Havok shape
binding, complete mover-to-static-object identity mapping, action keyframes,
and pickup table were not decoded by the available evidence. They remain raw or
explicitly marked as heuristic:

* `PropParams::Mover::hkcm` and `raw_blob` retain bytes for a later decoder.
* Static-object +64/+68/+72 matching to mover +8 is attempted only as a raw-ID
  match; if it fails, the current candidate order is a fallback and
  `object_match_is_verified` is false.
* `PickupParams::classify` only recognizes pickup/cash/collectible names. It
  does not claim that `spawns900` is a pickup list. In the inspected stock city
  chunks, the header-900 count was zero.
* No static MOPP shape is reused for a moved prop. Movers get their own mesh
  collision if a matching chunk mesh exists, otherwise the local AABB fallback.
* The action controller advances an opaque action timer and exposes door lock
  gating; it does not invent transform keyframes or remove collision when a door
  is locked.

## Testing

The adopting agent should run, from `stilwater`, after adding the crate to the
workspace:

```text
SR1_PACKFILES=..\extracted\packfiles cargo test -p sr-props --test real_data -- --nocapture
```

The incoming author did not run Cargo or the shared build/benchmark runner.

