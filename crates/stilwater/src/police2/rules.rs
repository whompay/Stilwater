// SPDX-License-Identifier: Apache-2.0
//! Police response tables and a checked, big-endian adapter format.
//!
//! The values in [`RETAIL_LEVELS`] and the response rows are transcribed from
//! `notoriety_levels.xtbl` and `notoriety_spawn.xtbl`.  The table files are
//! XML in the shipped data; this module deliberately does not pretend that
//! XML is a binary format.  [`parse_policy_bytes`] is the small BE wire format
//! used when an adopter has already selected rows from XTBL.  It makes the
//! hand-off to the executable deterministic and keeps malformed input safe.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LevelRule {
    pub level: u8,
    pub point_limit: f32,
    pub first_decay_seconds: f32,
    pub decay_points_per_second: f32,
    pub roadblock_min_seconds: Option<f32>,
    pub roadblock_max_seconds: Option<f32>,
}

/// Verified points/decay rows. Level 5 intentionally has no decay.
pub const RETAIL_LEVELS: [LevelRule; 6] = [
    LevelRule {
        level: 0,
        point_limit: 0.0,
        first_decay_seconds: 15.0,
        decay_points_per_second: 1.0,
        roadblock_min_seconds: None,
        roadblock_max_seconds: None,
    },
    LevelRule {
        level: 1,
        point_limit: 75.0,
        first_decay_seconds: 8.0,
        decay_points_per_second: 3.0,
        roadblock_min_seconds: None,
        roadblock_max_seconds: None,
    },
    LevelRule {
        level: 2,
        point_limit: 300.0,
        first_decay_seconds: 8.0,
        decay_points_per_second: 5.0,
        roadblock_min_seconds: None,
        roadblock_max_seconds: None,
    },
    LevelRule {
        level: 3,
        point_limit: 700.0,
        first_decay_seconds: 8.0,
        decay_points_per_second: 5.0,
        roadblock_min_seconds: Some(15.0),
        roadblock_max_seconds: Some(30.0),
    },
    LevelRule {
        level: 4,
        point_limit: 1200.0,
        first_decay_seconds: 8.0,
        decay_points_per_second: 5.0,
        roadblock_min_seconds: Some(10.0),
        roadblock_max_seconds: Some(20.0),
    },
    LevelRule {
        level: 5,
        point_limit: 2500.0,
        first_decay_seconds: 0.0,
        decay_points_per_second: 0.0,
        roadblock_min_seconds: Some(10.0),
        roadblock_max_seconds: Some(20.0),
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceTier {
    Officer,
    Fbi,
    Swat,
    Helicopter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeaponKind {
    Glock,
    PumpShotgun,
    M16,
    DesertEagle,
    Grenade,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResponseRow {
    pub tier: ResourceTier,
    pub level: u8,
    pub min_seconds: f32,
    pub max_seconds: f32,
    pub occupants: u8,
    pub vehicles: u8,
    pub npc_cap: u8,
    pub character: &'static str,
    pub vehicle: &'static str,
    pub weapons: &'static [(WeaponKind, f32)],
}

const GLOCK: &[(WeaponKind, f32)] = &[(WeaponKind::Glock, 1.0)];
const L3: &[(WeaponKind, f32)] = &[(WeaponKind::Glock, 0.6), (WeaponKind::PumpShotgun, 0.4)];
const L4: &[(WeaponKind, f32)] = &[(WeaponKind::Glock, 0.4), (WeaponKind::PumpShotgun, 0.6)];
const L5: &[(WeaponKind, f32)] = &[(WeaponKind::Glock, 0.3), (WeaponKind::PumpShotgun, 0.7)];
const FBI: &[(WeaponKind, f32)] = &[
    (WeaponKind::DesertEagle, 0.5),
    (WeaponKind::PumpShotgun, 0.2),
    (WeaponKind::Grenade, 0.3),
];
const RB3: &[(WeaponKind, f32)] = &[(WeaponKind::PumpShotgun, 0.7), (WeaponKind::M16, 0.3)];
const RB4: &[(WeaponKind, f32)] = &[
    (WeaponKind::PumpShotgun, 0.4),
    (WeaponKind::M16, 0.4),
    (WeaponKind::Grenade, 0.2),
];
const RB5: &[(WeaponKind, f32)] = &[(WeaponKind::M16, 0.8), (WeaponKind::Grenade, 0.2)];
const HELI: &[(WeaponKind, f32)] = &[(WeaponKind::M16, 1.0)];

pub const RESPONSE_ROWS: &[ResponseRow] = &[
    ResponseRow {
        tier: ResourceTier::Officer,
        level: 2,
        min_seconds: 25.0,
        max_seconds: 35.0,
        occupants: 2,
        vehicles: 1,
        npc_cap: 4,
        character: "LW_X_M_Officer_01",
        vehicle: "car_4dr_police01",
        weapons: GLOCK,
    },
    ResponseRow {
        tier: ResourceTier::Officer,
        level: 3,
        min_seconds: 20.0,
        max_seconds: 25.0,
        occupants: 2,
        vehicles: 2,
        npc_cap: 6,
        character: "LW_X_M_Officer_01",
        vehicle: "car_4dr_police01",
        weapons: L3,
    },
    ResponseRow {
        tier: ResourceTier::Officer,
        level: 4,
        min_seconds: 15.0,
        max_seconds: 20.0,
        occupants: 2,
        vehicles: 3,
        npc_cap: 8,
        character: "LW_X_M_Officer_01",
        vehicle: "car_4dr_police01",
        weapons: L4,
    },
    ResponseRow {
        tier: ResourceTier::Officer,
        level: 5,
        min_seconds: 10.0,
        max_seconds: 15.0,
        occupants: 2,
        vehicles: 3,
        npc_cap: 8,
        character: "LW_X_M_Officer_01",
        vehicle: "car_4dr_police01",
        weapons: L5,
    },
    ResponseRow {
        tier: ResourceTier::Fbi,
        level: 5,
        min_seconds: 10.0,
        max_seconds: 15.0,
        occupants: 2,
        vehicles: 3,
        npc_cap: 8,
        character: "LW_X_M_FBI-01",
        vehicle: "suv_4dr_fbi01",
        weapons: FBI,
    },
    ResponseRow {
        tier: ResourceTier::Swat,
        level: 3,
        min_seconds: 12.0,
        max_seconds: 25.0,
        occupants: 3,
        vehicles: 2,
        npc_cap: 5,
        character: "lw_w_m_swat01",
        vehicle: "van_2dr_riot01",
        weapons: RB3,
    },
    ResponseRow {
        tier: ResourceTier::Swat,
        level: 4,
        min_seconds: 10.0,
        max_seconds: 20.0,
        occupants: 3,
        vehicles: 2,
        npc_cap: 5,
        character: "lw_w_m_swat01",
        vehicle: "van_2dr_riot01",
        weapons: RB4,
    },
    ResponseRow {
        tier: ResourceTier::Swat,
        level: 5,
        min_seconds: 10.0,
        max_seconds: 20.0,
        occupants: 3,
        vehicles: 2,
        npc_cap: 5,
        character: "lw_w_m_swat01",
        vehicle: "van_2dr_riot01",
        weapons: RB5,
    },
    ResponseRow {
        tier: ResourceTier::Helicopter,
        level: 4,
        min_seconds: 8.0,
        max_seconds: 15.0,
        occupants: 4,
        vehicles: 1,
        npc_cap: 4,
        character: "lw_w_m_swat01",
        vehicle: "heli_4dr_police01",
        weapons: HELI,
    },
    ResponseRow {
        tier: ResourceTier::Helicopter,
        level: 5,
        min_seconds: 8.0,
        max_seconds: 15.0,
        occupants: 4,
        vehicles: 1,
        npc_cap: 4,
        character: "lw_w_m_swat01",
        vehicle: "heli_4dr_police01",
        weapons: HELI,
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    Short,
    Magic,
    Version(u16),
    Count(usize),
    InvalidFloat,
    InvalidRange,
    InvalidEnum(u8),
    Trailing(usize),
}
impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid police policy: {self:?}")
    }
}
impl std::error::Error for ParseError {}

/// Selected response rows serialized as `POL2`, version 1, BE. Each row is:
/// tier u8, level u8, min f32, max f32, occupants u8, vehicles u8, npc_cap u8.
pub fn parse_policy_bytes(
    bytes: &[u8],
) -> Result<Vec<(ResourceTier, u8, f32, f32, u8, u8, u8)>, ParseError> {
    let mut r = Reader {
        b: bytes,
        p: 0,
        last_u16: 0,
    };
    if r.take(4)? != b"POL2" {
        return Err(ParseError::Magic);
    }
    if r.u16()? != 1 {
        return Err(ParseError::Version(r.last_u16));
    }
    let count = usize::from(r.u16()?);
    if count > 64 {
        return Err(ParseError::Count(count));
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let tier = match r.u8()? {
            0 => ResourceTier::Officer,
            1 => ResourceTier::Fbi,
            2 => ResourceTier::Swat,
            3 => ResourceTier::Helicopter,
            n => return Err(ParseError::InvalidEnum(n)),
        };
        let level = r.u8()?;
        let min = r.f32()?;
        let max = r.f32()?;
        let occupants = r.u8()?;
        let vehicles = r.u8()?;
        let cap = r.u8()?;
        if !min.is_finite() || !max.is_finite() {
            return Err(ParseError::InvalidFloat);
        }
        if max < min || occupants == 0 || vehicles == 0 || cap == 0 {
            return Err(ParseError::InvalidRange);
        }
        out.push((tier, level, min, max, occupants, vehicles, cap));
    }
    if r.p != bytes.len() {
        return Err(ParseError::Trailing(bytes.len() - r.p));
    }
    Ok(out)
}

struct Reader<'a> {
    b: &'a [u8],
    p: usize,
    last_u16: u16,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ParseError> {
        let e = self.p.checked_add(n).ok_or(ParseError::Short)?;
        if e > self.b.len() {
            return Err(ParseError::Short);
        }
        let v = &self.b[self.p..e];
        self.p = e;
        Ok(v)
    }
    fn u8(&mut self) -> Result<u8, ParseError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, ParseError> {
        let b = self.take(2)?;
        let v = u16::from_be_bytes([b[0], b[1]]);
        self.last_u16 = v;
        Ok(v)
    }
    fn f32(&mut self) -> Result<f32, ParseError> {
        let b = self.take(4)?;
        Ok(f32::from_bits(u32::from_be_bytes([b[0], b[1], b[2], b[3]])))
    }
}

pub fn level_for_points(points: f32) -> u8 {
    if !points.is_finite() {
        return if points.is_sign_positive() { 5 } else { 0 };
    }
    RETAIL_LEVELS
        .iter()
        .enumerate()
        .rev()
        .find(|(_, r)| points >= r.point_limit)
        .map_or(0, |(i, _)| i as u8)
}

pub fn row_for(tier: ResourceTier, level: u8) -> Option<&'static ResponseRow> {
    RESPONSE_ROWS
        .iter()
        .rev()
        .find(|r| r.tier == tier && level >= r.level)
}

pub fn weighted_weapon(row: &ResponseRow, sample: f32) -> WeaponKind {
    let mut x = sample.clamp(0.0, 0.999_999);
    for &(weapon, weight) in row.weapons {
        if x < weight {
            return weapon;
        }
        x -= weight;
    }
    row.weapons.last().map_or(WeaponKind::Glock, |x| x.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thresholds_match_research() {
        assert_eq!(
            [
                0.0, 74.9, 75.0, 299.9, 300.0, 699.9, 700.0, 1199.9, 1200.0, 2500.0
            ]
            .map(level_for_points),
            [0, 0, 1, 1, 2, 2, 3, 3, 4, 5]
        );
    }
    #[test]
    fn parser_is_bounded_and_big_endian() {
        let mut b = b"POL2".to_vec();
        b.extend_from_slice(&1u16.to_be_bytes());
        b.extend_from_slice(&1u16.to_be_bytes());
        b.extend_from_slice(&[0, 2]);
        b.extend_from_slice(&25f32.to_bits().to_be_bytes());
        b.extend_from_slice(&35f32.to_bits().to_be_bytes());
        b.extend_from_slice(&[2, 1, 4]);
        let x = parse_policy_bytes(&b).unwrap();
        assert_eq!(x[0].2, 25.0);
        assert!(parse_policy_bytes(&b[..8]).is_err());
    }
    #[test]
    fn weighted_selection_uses_rows() {
        assert_eq!(
            weighted_weapon(row_for(ResourceTier::Officer, 3).unwrap(), 0.9),
            WeaponKind::PumpShotgun
        );
    }
}
