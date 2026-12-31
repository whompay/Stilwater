// SPDX-License-Identifier: Apache-2.0
//! Known compiled SR1 material/shader parameter IDs.
//!
//! These values are opaque IDs in `.smesh_xbox2`, `.cmesh_xbox2`, vehicle,
//! and chunk material records.  The shipped material records do not retain
//! the source parameter spelling, so the meanings below are semantic
//! identifications from real asset use, not claims that (for example)
//! `volition_hash("diffuse")` equals `0x69B48F91`.

/// Common base-colour texture parameter IDs: standard/skin/hair families.
pub const DIFFUSE_SLOTS: [u32; 3] = [0x69B4_8F91, 0x12CB_5C0B, 0x3A86_3498];
pub const HAIR_GRAIN: u32 = 0x3A86_3498;
pub const HAIR_OPACITY: u32 = 0xA5C4_7DDB;
pub const HAIR_COLOUR: u32 = 0x760A_4FB1;
pub const HAIR_SHEEN: u32 = 0xA064_F3C9;
pub const GLASS_SHADER: u32 = 0xFCAE_7DF7;
pub const GLASS_COLOUR: u32 = 0x5BDF_ABB1;
pub const PAINT_SHADER: u32 = 0xEE1B_D219;
pub const PAINT_DIRT: u32 = 0x94B4_90E8;
pub const TINT: u32 = 0x03E0_B860;

/// Hashes used by the viewer as non-colour texture slots.
pub const NON_COLOUR_SLOTS: [u32; 9] = [
    0x2808_EB90,
    0xE848_C9CA,
    0x473C_3D1A,
    0x6A59_04CF,
    0xCF3A_18B6,
    0xC596_A112,
    0x5C9F_F0A8,
    0x80AB_3F75,
    0x8918_B5E6,
];

/// A semantic label for a known compiled parameter ID.
pub fn known_parameter_meaning(hash: u32) -> Option<&'static str> {
    Some(match hash {
        0x69B4_8F91 => "diffuse/base colour texture slot",
        0x12CB_5C0B => "alternate diffuse texture slot",
        0x3A86_3498 => "alternate diffuse or hair grain texture slot",
        HAIR_OPACITY => "hair opacity texture slot",
        HAIR_COLOUR => "hair colour constant",
        HAIR_SHEEN => "hair sheen constant",
        TINT => "material tint constant",
        GLASS_SHADER => "glass shader",
        GLASS_COLOUR => "glass colour constant",
        PAINT_SHADER => "vehicle paint shader",
        PAINT_DIRT => "vehicle paint dirt texture slot",
        0x2808_EB90 => "normal/detail-normal texture slot",
        0xE848_C9CA => "specular texture slot",
        0xC596_A112 => "decal/shadow texture slot",
        0x5C9F_F0A8 => "decal/shadow texture slot",
        0x6A59_04CF => "detail/auxiliary texture slot",
        0xCF3A_18B6 => "secondary/composited diffuse texture slot",
        0x473C_3D1A | 0x80AB_3F75 | 0x8918_B5E6 => "auxiliary/environment texture slot",
        _ => return None,
    })
}
