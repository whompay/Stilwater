// SPDX-License-Identifier: Apache-2.0
use crate::math::Transform;
use crate::MoverRecord;
use std::collections::HashMap;

/// Index of file-side mover records by their verified object identifier.
#[derive(Clone, Debug, Default)]
pub struct MoverCatalog {
    pub records: Vec<MoverRecord>,
    by_id: HashMap<u32, usize>,
}

impl MoverCatalog {
    pub fn new(records: Vec<MoverRecord>) -> Self {
        let mut by_id = HashMap::new();
        for (i, record) in records.iter().enumerate() { by_id.entry(record.id).or_insert(i); }
        Self { records, by_id }
    }
    pub fn find_id(&self, id: u32) -> Option<&MoverRecord> { self.by_id.get(&id).and_then(|i| self.records.get(*i)) }
    pub fn index_of(&self, id: u32) -> Option<usize> { self.by_id.get(&id).copied() }
    pub fn poses(&self) -> impl Iterator<Item = MoverPose<'_>> { self.records.iter().enumerate().map(|(record_index, record)| MoverPose { record_index, record, transform: record.transform(), active: true }) }
    pub fn validate(&self) -> MoverValidation {
        let mut result = MoverValidation::default();
        for record in &self.records {
            if !record.position.iter().all(|v| v.is_finite()) || !record.rotation.iter().flatten().all(|v| v.is_finite()) { result.non_finite_transforms += 1; }
            if !record.scale.is_finite() || record.scale == 0.0 { result.invalid_scales += 1; }
        }
        result.duplicate_ids = self.records.len().saturating_sub(self.by_id.len());
        result
    }
}

#[derive(Clone, Debug)]
pub struct MoverPose<'a> {
    pub record_index: usize,
    pub record: &'a MoverRecord,
    pub transform: Transform,
    pub active: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MoverValidation {
    pub duplicate_ids: usize,
    pub non_finite_transforms: usize,
    pub invalid_scales: usize,
}

/// Update a pose from a caller-provided engine transform while retaining the
/// source record. This is the adapter point for decoded action keyframes.
pub fn pose_with_transform<'a>(record_index: usize, record: &'a MoverRecord, transform: Transform) -> MoverPose<'a> {
    MoverPose { record_index, record, transform, active: true }
}

