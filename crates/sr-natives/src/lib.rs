// SPDX-License-Identifier: Apache-2.0
//! Static metadata for the Lua natives used while booting the city and the
//! first story mission.
//!
//! [`NATIVES`] is deliberately metadata-only: it does not execute game code.
//! A host can use `native()` for dispatch lookup, present the argument/result
//! contract to an implementation, and use `call_frequency` to prioritize
//! native coverage.

mod catalog;
mod vpp;

pub mod types;

pub use catalog::NATIVES;
pub use types::{Confidence, NativeSpec, ParamSpec, ReturnSpec, Subsystem, ValueType};

/// Find a native by its exact registered Lua name.
pub fn native(name: &str) -> Option<&'static NativeSpec> {
    NATIVES.iter().find(|spec| spec.name == name)
}

/// Find all registered aliases that point at one recompiled function address.
pub fn aliases(address: u32) -> impl Iterator<Item = &'static NativeSpec> {
    NATIVES.iter().filter(move |spec| spec.address == address)
}

/// Return the catalogue sorted by the already-audited call-frequency order.
/// The static slice itself is in that order, so this is a cheap iterator.
pub fn by_frequency() -> impl Iterator<Item = &'static NativeSpec> {
    NATIVES.iter()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Read;
    use std::path::Path;

    #[test]
    fn catalogue_is_unique_and_sorted() {
        assert_eq!(NATIVES.len(), 150);
        for (index, spec) in NATIVES.iter().enumerate() {
            assert!(!spec.name.is_empty(), "empty native at {index}");
            assert!(
                !spec.semantics.is_empty(),
                "empty semantics for {}",
                spec.name
            );
            assert!(spec.address != 0, "missing address for {}", spec.name);
            if let Some(next) = NATIVES.get(index + 1) {
                assert!(
                    spec.call_frequency >= next.call_frequency,
                    "frequency order at {}",
                    spec.name
                );
            }
            assert!(
                NATIVES[..index].iter().all(|other| other.name != spec.name),
                "duplicate {}",
                spec.name
            );
        }
    }

    #[test]
    fn aliases_are_explicit() {
        let aliases: Vec<_> = aliases(0x824d_c170).map(|s| s.name).collect();
        assert!(aliases.contains(&"stronghold_enable"));
        assert!(aliases.contains(&"stronghold_disable"));
        assert!(aliases.contains(&"set_mission_author"));
    }

    #[test]
    fn parse_real_packfile_headers_when_available() -> Result<(), Box<dyn std::error::Error>> {
        let Ok(root) = std::env::var("SR1_PACKFILES") else {
            return Ok(());
        };
        let root = Path::new(&root);
        let mut parsed = 0usize;
        for entry in std::fs::read_dir(root)? {
            let path = entry?.path();
            if path.extension().and_then(|s| s.to_str()) != Some("vpp_xbox2") {
                continue;
            }
            let mut bytes = vec![0u8; 2048];
            File::open(&path)?.read_exact(&mut bytes)?;
            let header = crate::vpp::parse_vpp_header(&bytes)?;
            assert!(header.entry_count > 0, "{} has no entries", path.display());
            assert_eq!(
                header.directory_size / 28,
                header.entry_count,
                "{} directory count",
                path.display()
            );
            parsed += 1;
        }
        assert!(
            parsed > 0,
            "SR1_PACKFILES had no VPP archives: {}",
            root.display()
        );
        Ok(())
    }
}
