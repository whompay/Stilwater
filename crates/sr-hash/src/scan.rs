// SPDX-License-Identifier: Apache-2.0
//! Hash recovery helpers and the packfile-wide real-data audit.

use std::collections::HashSet;
use std::path::Path;

use thiserror::Error;

use crate::{HashAlgorithm, HashMapping, hash_with, parse_rig};

#[derive(Debug, Error)]
pub enum ScanError {
    #[error("packfile error: {0}")]
    Packfile(#[from] sr_formats::bytes::ParseError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Extract printable ASCII runs from arbitrary decoded game data.
pub fn extract_ascii_strings(data: &[u8], minimum_len: usize) -> Vec<String> {
    if minimum_len == 0 {
        return Vec::new();
    }
    let mut result = Vec::new();
    let mut start = None;
    for index in 0..=data.len() {
        let printable = data
            .get(index)
            .is_some_and(|byte| (0x20..=0x7e).contains(byte));
        match (start, printable) {
            (None, true) => start = Some(index),
            (Some(begin), false) => {
                if index.saturating_sub(begin) >= minimum_len {
                    result.push(String::from_utf8_lossy(&data[begin..index]).into_owned());
                }
                start = None;
            }
            _ => {}
        }
    }
    result
}

/// Brute-force observed words against extracted strings and all supported
/// hash families.  Duplicate strings are removed, but distinct algorithms are
/// retained, which makes collisions visible to the caller.
pub fn recover_mappings<I, J, S>(observed: I, strings: J) -> Vec<HashMapping>
where
    I: IntoIterator<Item = u32>,
    J: IntoIterator<Item = S>,
    S: AsRef<[u8]>,
{
    let observed: HashSet<u32> = observed.into_iter().collect();
    let mut mappings = Vec::new();
    let mut seen = HashSet::new();
    for string in strings {
        let bytes = string.as_ref();
        let text = String::from_utf8_lossy(bytes).into_owned();
        for algorithm in [
            HashAlgorithm::Volition,
            HashAlgorithm::VolitionCrc,
            HashAlgorithm::Fnv1,
            HashAlgorithm::Fnv1a,
        ] {
            let hash = hash_with(algorithm, bytes);
            if observed.contains(&hash) && seen.insert((algorithm, hash, text.clone())) {
                mappings.push(HashMapping {
                    algorithm,
                    hash,
                    text: text.clone(),
                });
            }
        }
    }
    mappings.sort_by_key(|mapping| (mapping.hash, mapping.text.clone()));
    mappings
}

/// Summary produced by [`scan_packfiles`].
#[derive(Clone, Debug, Default)]
pub struct PackfileScan {
    pub archives: usize,
    pub files: usize,
    pub decoded_bytes: u64,
    pub rigs: usize,
    pub bones: usize,
    pub strings: usize,
}

/// Read and audit every VPP entry under `dir`.
///
/// Rig entries are fully parsed and every bone hash is checked.  Other entries
/// are decoded and scanned for printable strings so callers can feed their
/// words to [`recover_mappings`] without reimplementing VPP traversal.
pub fn scan_packfiles(dir: impl AsRef<Path>) -> Result<PackfileScan, ScanError> {
    let packset = sr_formats::vpp::PackSet::open_dir(dir)?;
    let mut result = PackfileScan {
        archives: packset.archives.len(),
        ..PackfileScan::default()
    };
    for archive in &packset.archives {
        for entry in &archive.entries {
            let data = archive.read(entry)?;
            result.files += 1;
            result.decoded_bytes = result.decoded_bytes.saturating_add(data.len() as u64);
            let strings = extract_ascii_strings(&data, 3);
            result.strings += strings.len();
            if entry.extension().eq_ignore_ascii_case("rig_xbox2") {
                let rig = parse_rig(&data).map_err(|error| {
                    sr_formats::bytes::ParseError::Invalid(format!("{}: {error}", entry.name))
                })?;
                result.rigs += 1;
                result.bones += rig.bones.len();
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use crate::{RigError, parse_rig};

    /// Parse every `.rig_xbox2` in `$SR1_PACKFILES` and check every bone hash.
    /// (A full [`super::scan_packfiles`] decodes several GB; it is not run here.)
    #[test]
    fn every_real_rig_hashes() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else {
            eprintln!("SR1_PACKFILES not set; skipping");
            return;
        };
        let packs = sr_formats::vpp::PackSet::open_dir(dir).expect("packfiles open");
        let (mut ok, mut total, mut bones) = (0usize, 0usize, 0usize);
        let mut failures = Vec::new();
        for (archive, entry) in packs.by_extension("rig_xbox2") {
            total += 1;
            let data = archive.read(entry).expect("rig entry decodes");
            match parse_rig(&data) {
                Ok(rig) => {
                    ok += 1;
                    bones += rig.bones.len();
                }
                Err(error @ RigError::BoneHashMismatch { .. }) => {
                    failures.push(format!("{}: {error}", entry.name))
                }
                Err(error) => failures.push(format!("{}: {error}", entry.name)),
            }
        }
        println!("sr-hash: {ok}/{total} rigs parse, {bones} bone hashes verified");
        for failure in failures.iter().take(10) {
            println!("  FAIL {failure}");
        }
        assert_eq!(ok, total);
    }
}
