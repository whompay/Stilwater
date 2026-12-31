// SPDX-License-Identifier: Apache-2.0
//! Hash algorithms and the small, auditable mapping API.

/// Hash families useful when identifying a 32-bit field in SR1 data.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum HashAlgorithm {
    /// Verified against the name-hash array of all 246 shipped rigs.
    Volition,
    /// Documented by Gibbed.Volition as `HashVolitionCRC`.
    VolitionCrc,
    /// Documented by Gibbed.Volition as `HashFNV32` (FNV-1, not FNV-1a).
    Fnv1,
    /// Conventional FNV-1a; useful as a negative/control candidate.
    Fnv1a,
}

/// A recovered hash-to-string relation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HashMapping {
    pub algorithm: HashAlgorithm,
    pub hash: u32,
    pub text: String,
}

#[inline]
fn lower_ascii(byte: u8) -> u8 {
    if byte.is_ascii_uppercase() {
        byte + (b'a' - b'A')
    } else {
        byte
    }
}

/// Volition's name hash: `hash = rol32(hash, 6) ^ lower_ascii(byte)`.
///
/// This is verified by the retail rig table, including `Root = 0x01CEEBB4`,
/// `Pelvis = 0x64B77A2F`, and `Head = 0x01A64824`.
pub fn volition_hash(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0u32, |hash, &byte| {
        hash.rotate_left(6) ^ u32::from(lower_ascii(byte))
    })
}

/// Volition's lowercase CRC-32 property hash.
///
/// The table form in Gibbed.Volition is equivalent to this bit-at-a-time
/// implementation: polynomial `0xEDB88320`, initial value zero, no final XOR.
pub fn volition_crc(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0u32, |mut hash, &byte| {
        hash ^= u32::from(lower_ascii(byte));
        for _ in 0..8 {
            hash = if hash & 1 != 0 {
                (hash >> 1) ^ 0xEDB8_8320
            } else {
                hash >> 1
            };
        }
        hash
    })
}

/// Gibbed.Volition's lowercase FNV-1 variant.
///
/// It multiplies before XORing each byte and returns zero for an empty input,
/// rather than returning the FNV offset basis.
pub fn fnv1_hash(bytes: &[u8]) -> u32 {
    if bytes.is_empty() {
        return 0;
    }
    bytes.iter().fold(0x811C_9DC5u32, |hash, &byte| {
        hash.wrapping_mul(0x0100_0193) ^ u32::from(lower_ascii(byte))
    })
}

/// Conventional lowercase FNV-1a, retained as a comparison candidate.
pub fn fnv1a_hash(bytes: &[u8]) -> u32 {
    if bytes.is_empty() {
        return 0;
    }
    bytes.iter().fold(0x811C_9DC5u32, |hash, &byte| {
        (hash ^ u32::from(lower_ascii(byte))).wrapping_mul(0x0100_0193)
    })
}

/// Hash a byte string with an explicitly selected family.
pub fn hash_with(algorithm: HashAlgorithm, bytes: &[u8]) -> u32 {
    match algorithm {
        HashAlgorithm::Volition => volition_hash(bytes),
        HashAlgorithm::VolitionCrc => volition_crc(bytes),
        HashAlgorithm::Fnv1 => fnv1_hash(bytes),
        HashAlgorithm::Fnv1a => fnv1a_hash(bytes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_bone_hashes() {
        assert_eq!(volition_hash(b"Root"), 0x01CE_EBB4);
        assert_eq!(volition_hash(b"Pelvis"), 0x64B7_7A2F);
        assert_eq!(volition_hash(b"Head"), 0x01A6_4824);
        assert_eq!(volition_hash(b"root"), volition_hash(b"ROOT"));
    }

    #[test]
    fn reference_empty_values() {
        assert_eq!(volition_hash(b""), 0);
        assert_eq!(volition_crc(b""), 0);
        assert_eq!(fnv1_hash(b""), 0);
        assert_eq!(fnv1a_hash(b""), 0);
    }

    #[test]
    fn diffuse_is_not_the_compiled_material_id() {
        assert_eq!(volition_hash(b"diffuse"), 0x279F_4AFF);
        assert_eq!(volition_crc(b"diffuse"), 0x33CD_090F);
        assert_eq!(fnv1_hash(b"diffuse"), 0x637D_AA05);
        assert_eq!(fnv1a_hash(b"diffuse"), 0x546E_2A3D);
        assert_ne!(volition_hash(b"diffuse"), crate::material::DIFFUSE_SLOTS[0]);
    }
}
