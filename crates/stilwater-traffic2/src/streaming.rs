// SPDX-License-Identifier: Apache-2.0
//! Read-only streaming metadata used by traffic admission.
//!
//! The vehicle FPBB surface supplies the road shape.  The separate nav908 and
//! PVS/PVSV records still matter to the streamer: nav908 is the chunk's
//! candidate/portal metadata and PVSV supplies visibility volumes.  Keeping
//! them beside the derived graph prevents traffic from being spawned in a
//! chunk that has no valid navigation payload or outside an admitted volume.

use glam::Vec3;
use sr_ai::{parse_chunk_nav, ChunkNav, PvsFile, PvsvFile};

#[derive(Clone, Debug)]
pub struct StreamTrafficChunk {
    pub nav: ChunkNav,
    pub pvs: Option<PvsFile>,
    pub pvsv: Option<PvsvFile>,
}

impl StreamTrafficChunk {
    pub fn parse(chunk: &[u8], pvs: Option<&[u8]>, pvsv: Option<&[u8]>) -> Result<Self, String> {
        let nav = parse_chunk_nav(chunk).map_err(|e| e.to_string())?;
        let pvs = pvs.map(PvsFile::parse).transpose().map_err(|e| e.to_string())?;
        let pvsv = pvsv.map(PvsvFile::parse).transpose().map_err(|e| e.to_string())?;
        Ok(Self { nav, pvs, pvsv })
    }
    pub fn admits(&self, point: Vec3) -> bool {
        match &self.pvsv {
            Some(v) if v.volume_count() > 0 => (0..v.volume_count()).any(|i| v.contains_volume(i, point)),
            _ => true,
        }
    }
    pub fn nav_records(&self) -> usize { self.nav.counts.records_28 }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_stream_metadata_is_an_error() { assert!(StreamTrafficChunk::parse(&[], None, None).is_err()); }
}
