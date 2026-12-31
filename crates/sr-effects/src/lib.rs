// SPDX-License-Identifier: Apache-2.0
//! Saints Row 1 Xbox 360 particle effects (`.effect_xbox2`).
//!
//! The shipped files are compiled `WB17` resources.  All integers and IEEE
//! floats are big-endian.  The following layout is verified against the
//! distinct `.effect_xbox2` files in the retail packfiles (the real-file test
//! below also walks every pack entry when `SR1_PACKFILES` is set):
//!
//! | offset | layout | confidence |
//! |---:|---|---|
//! | `0x00` | four-byte magic `WB17` | verified |
//! | `0x04` | `u32` version, `5` in the retail corpus | verified |
//! | `0x08`, `0x0c` | `u32` flags/reserved words, normally zero | verified as words; meaning unknown |
//! | `0x10`, `0x14` | two `f32` resource-level envelope values | locations verified; timing/bounds meaning guessed |
//! | `0x18`, `0x1c` | texture count and offset of a table of texture-string pointers | verified |
//! | `0x20..0x4c` | six additional count/offset pairs | verified as section words; meanings are not all identified |
//! | `0x28`, `0x2c` | count and offset of the particle-emitter section | verified |
//! | `section + 0x00..0x13` | five-word section preamble before the first record | verified bytes; meanings unknown |
//! | `section + 0x14 + n*0xb4` | fixed-size emitter record | verified |
//! | record `+0x00` | `u32` type/resource hash | verified; hash names are not recovered |
//! | record `+0x04..0x28` | ten `u32` descriptor words | verified as words; meanings unknown |
//! | record `+0x2c` | `u32` parameter-kind/descriptor word | verified as a word; meaning guessed |
//! | record `+0x30..0x74` | eighteen `f32` scalar parameter words | verified as floats; individual meanings guessed |
//! | record `+0x78..0x9c` | five `(u32 count, u32 offset)` payload descriptors | verified; payload meaning is type-dependent |
//! | record `+0xa0..0xb0` | five trailing `u32` words | verified as words; meanings unknown |
//! | texture table | `count` big-endian offsets followed by NUL-terminated names | verified |
//!
//! The emitter record is intentionally exposed as raw scalar words and typed
//! payload channels.  Some channels are one-value constants, some are XYZ
//! vectors, and some are long arrays.  No single channel meaning is safe to
//! assert for every effect: the corpus contains particle, light, mesh-like,
//! and cutscene-authored resources in the same container.  [`Curve::sample`]
//! gives a deterministic normalized-time interpolation for scalar use, while
//! [`Curve::sample_vec3`] treats consecutive XYZ triplets as vector keys.
//!
//! [`Effect::evaluate`] provides a small CPU-side spawn/update view.  Its
//! `spawn_rate` and `particle_lifetime` fields are explicitly heuristic
//! projections of scalar words 0 and 1; use `parameter_words` and `channels`
//! for renderer/gameplay-accurate work until the original emitter property
//! hashes are named.  This keeps the parser useful without presenting guesses
//! as verified format facts.

use glam::Vec3;
use sr_formats::bytes::{ParseError, Reader, cstr_at};
use thiserror::Error;

/// The compiled effect magic.
pub const MAGIC: [u8; 4] = *b"WB17";
/// The only effect version present in the SR1 Xbox 360 packfiles.
pub const VERSION: u32 = 5;
/// Bytes in one emitter record.
pub const EMITTER_RECORD_SIZE: usize = 0xb4;
const EMITTER_SECTION_PREAMBLE: usize = 0x14;
const MAX_COUNT: u32 = 1_000_000;
const MAX_TEXTURES: u32 = 16_384;

/// Errors returned by [`Effect::parse`].
#[derive(Debug, Error)]
pub enum Error {
    #[error("effect data: {0}")]
    Parse(#[from] ParseError),
    #[error("effect data: {0}")]
    Invalid(String),
}

/// One count/offset pair from the compiled effect header.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SectionHeader {
    pub count: u32,
    pub offset: u32,
}

/// A texture name referenced by an effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextureRef {
    /// Offset of the NUL-terminated name in the effect file.
    pub name_offset: u32,
    pub name: String,
}

/// A payload channel from one emitter record.
#[derive(Clone, Debug, Default)]
pub struct Curve {
    /// The count word exactly as stored. `0xffff_ffff` is an absent channel.
    pub count: u32,
    /// The file offset exactly as stored.
    pub offset: u32,
    /// Big-endian `f32` values at `offset`. Empty for an absent channel.
    pub values: Vec<f32>,
}

impl Curve {
    /// Sample this channel as a scalar curve over normalized time `[0, 1]`.
    /// Values outside that interval are clamped. Empty channels return zero.
    #[must_use]
    pub fn sample(&self, normalized_time: f32) -> f32 {
        if self.values.is_empty() {
            return 0.0;
        }
        if self.values.len() == 1 {
            return self.values[0];
        }
        let t = normalized_time.clamp(0.0, 1.0);
        if !t.is_finite() {
            return self.values[0];
        }
        let x = t * (self.values.len() - 1) as f32;
        let i = x.floor() as usize;
        let j = (i + 1).min(self.values.len() - 1);
        let f = x - i as f32;
        self.values[i] + (self.values[j] - self.values[i]) * f
    }

    /// Sample this channel as a vector curve made of consecutive XYZ triplets.
    /// A one-triplet channel is a constant vector; incomplete trailing values
    /// are ignored. Empty or sub-triplet channels return [`Vec3::ZERO`].
    #[must_use]
    pub fn sample_vec3(&self, normalized_time: f32) -> Vec3 {
        let key_count = self.values.len() / 3;
        if key_count == 0 {
            return Vec3::ZERO;
        }
        if key_count == 1 {
            return Vec3::from_slice(&self.values[..3]);
        }
        let t = normalized_time.clamp(0.0, 1.0);
        if !t.is_finite() {
            return Vec3::from_slice(&self.values[..3]);
        }
        let x = t * (key_count - 1) as f32;
        let i = x.floor() as usize;
        let j = (i + 1).min(key_count - 1);
        let f = x - i as f32;
        let a = Vec3::from_slice(&self.values[i * 3..i * 3 + 3]);
        let b = Vec3::from_slice(&self.values[j * 3..j * 3 + 3]);
        a.lerp(b, f)
    }
}

/// One compiled particle-emitter record.
#[derive(Clone, Debug)]
pub struct Emitter {
    /// Byte offset of this record in the source effect.
    pub source_offset: usize,
    /// Resource/type hash at record `+0x00`.
    pub type_hash: u32,
    /// Ten descriptor words at record `+0x04..0x28`.
    pub descriptor_words: [u32; 10],
    /// Word at record `+0x2c`; its exact property-table meaning is unknown.
    pub parameter_kind: u32,
    /// Eighteen scalar words at record `+0x30..0x74`.
    pub parameter_words: [f32; 18],
    /// Five count/offset payload channels at record `+0x78..0x9c`.
    pub channels: [Curve; 5],
    /// Five trailing words at record `+0xa0..0xb0`.
    pub tail_words: [u32; 5],
}

/// The evaluated, renderer-facing view of an emitter at one time.
#[derive(Clone, Debug)]
pub struct EmitterEvaluation {
    pub time_seconds: f32,
    pub normalized_time: f32,
    /// Heuristic: non-negative scalar parameter word 0.
    pub spawn_rate: f32,
    /// Heuristic: non-negative scalar parameter word 1.
    pub particle_lifetime: f32,
    /// Scalar interpolation of each of the five raw payload channels.
    pub channel_values: [f32; 5],
    /// XYZ-triplet interpolation of each of the five raw payload channels.
    pub channel_vectors: [Vec3; 5],
    /// The unmodified fixed scalar words, useful for type-specific decoding.
    pub parameter_words: [f32; 18],
}

impl Emitter {
    /// Evaluate spawn/update values at `time_seconds` using `duration_seconds`
    /// as the normalized curve interval. Non-positive durations use one
    /// second. Time is clamped to the interval.
    #[must_use]
    pub fn evaluate(&self, time_seconds: f32, duration_seconds: f32) -> EmitterEvaluation {
        let duration = if duration_seconds.is_finite() && duration_seconds > 0.0 {
            duration_seconds
        } else {
            1.0
        };
        let time = if time_seconds.is_finite() {
            time_seconds.clamp(0.0, duration)
        } else {
            0.0
        };
        let normalized_time = time / duration;
        let channel_values = std::array::from_fn(|i| self.channels[i].sample(normalized_time));
        let channel_vectors =
            std::array::from_fn(|i| self.channels[i].sample_vec3(normalized_time));
        EmitterEvaluation {
            time_seconds: time,
            normalized_time,
            spawn_rate: finite_nonnegative(self.parameter_words[0]),
            particle_lifetime: finite_nonnegative(self.parameter_words[1]),
            channel_values,
            channel_vectors,
            parameter_words: self.parameter_words,
        }
    }

    /// Integrate the heuristic spawn rate over a time interval and return a
    /// bounded integer spawn count. This is a convenience for a prototype
    /// particle loop; type-specific emitters should use their raw words.
    #[must_use]
    pub fn spawn_count(&self, from_seconds: f32, to_seconds: f32, duration_seconds: f32) -> u32 {
        let from = from_seconds.min(to_seconds);
        let to = from_seconds.max(to_seconds);
        let dt = (to - from).max(0.0);
        let rate = self.evaluate(from, duration_seconds).spawn_rate;
        if !dt.is_finite() || !rate.is_finite() {
            return 0;
        }
        (rate * dt).floor().clamp(0.0, u32::MAX as f32) as u32
    }
}

/// A parsed `.effect_xbox2` resource.
#[derive(Clone, Debug)]
pub struct Effect {
    pub version: u32,
    pub flags: u32,
    pub reserved: u32,
    /// Two resource-level floats at `0x10` and `0x14`; locations are verified,
    /// but their exact meanings are not. The first is used as a duration hint
    /// only when it is finite and positive.
    pub envelope: [f32; 2],
    /// Header sections in source order: `(0x18,0x1c)` through `(0x48,0x4c)`.
    pub sections: [SectionHeader; 7],
    pub textures: Vec<TextureRef>,
    pub emitters: Vec<Emitter>,
}

impl Effect {
    /// Parse one compiled effect from an in-memory big-endian byte slice.
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        let reader = Reader::new(data);
        if data.get(..4) != Some(MAGIC.as_slice()) {
            let found = data.get(..4).unwrap_or(data);
            return Err(Error::Invalid(format!(
                "bad magic: expected WB17, found {found:?}"
            )));
        }
        let version = reader.peek_u32(4)?;
        if version != VERSION {
            return Err(Error::Invalid(format!(
                "unsupported effect version {version}"
            )));
        }
        let flags = reader.peek_u32(8)?;
        let reserved = reader.peek_u32(0x0c)?;
        let envelope = [reader.peek_f32(0x10)?, reader.peek_f32(0x14)?];

        let mut sections = [SectionHeader::default(); 7];
        for (i, section) in sections.iter_mut().enumerate() {
            let at = 0x18 + i * 8;
            section.count = reader.peek_u32(at)?;
            section.offset = reader.peek_u32(at + 4)?;
        }

        let textures = read_textures(data, sections[0])?;
        let emitters = read_emitters(data, sections[2])?;
        Ok(Self {
            version,
            flags,
            reserved,
            envelope,
            sections,
            textures,
            emitters,
        })
    }

    /// The first resource-level float when it is a usable positive duration.
    #[must_use]
    pub fn duration_seconds(&self) -> Option<f32> {
        (self.envelope[0].is_finite() && self.envelope[0] > 0.0).then_some(self.envelope[0])
    }

    /// Evaluate every emitter using the resource duration hint, or one second
    /// when the header value is not usable.
    #[must_use]
    pub fn evaluate(&self, time_seconds: f32) -> Vec<EmitterEvaluation> {
        let duration = self.duration_seconds().unwrap_or(1.0);
        self.emitters
            .iter()
            .map(|e| e.evaluate(time_seconds, duration))
            .collect()
    }

    /// Evaluate every emitter with an explicit duration. This is useful when a
    /// caller has a gameplay lifetime from an effect instance or script.
    #[must_use]
    pub fn evaluate_with_duration(
        &self,
        time_seconds: f32,
        duration_seconds: f32,
    ) -> Vec<EmitterEvaluation> {
        self.emitters
            .iter()
            .map(|e| e.evaluate(time_seconds, duration_seconds))
            .collect()
    }
}

fn finite_nonnegative(value: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

fn read_textures(data: &[u8], section: SectionHeader) -> Result<Vec<TextureRef>, Error> {
    if section.count == 0 {
        return Ok(Vec::new());
    }
    if section.count > MAX_TEXTURES {
        return Err(Error::Invalid(format!(
            "implausible texture count {}",
            section.count
        )));
    }
    let table = section.offset as usize;
    let bytes = (section.count as usize)
        .checked_mul(4)
        .ok_or_else(|| Error::Invalid("texture pointer table overflows".into()))?;
    table
        .checked_add(bytes)
        .filter(|&end| end <= data.len())
        .ok_or_else(|| {
            Error::Invalid(format!(
                "texture pointer table at {table:#x} is outside the file"
            ))
        })?;
    let reader = Reader::new(data);
    let mut textures = Vec::with_capacity(section.count as usize);
    for i in 0..section.count as usize {
        let pointer = reader.peek_u32(table + i * 4)?;
        let name = cstr_at(data, pointer as usize)?;
        textures.push(TextureRef {
            name_offset: pointer,
            name,
        });
    }
    Ok(textures)
}

fn read_emitters(data: &[u8], section: SectionHeader) -> Result<Vec<Emitter>, Error> {
    if section.count == 0 {
        return Ok(Vec::new());
    }
    if section.count > MAX_COUNT {
        return Err(Error::Invalid(format!(
            "implausible emitter count {}",
            section.count
        )));
    }
    let section_offset = section.offset as usize;
    let base = section_offset
        .checked_add(EMITTER_SECTION_PREAMBLE)
        .ok_or_else(|| Error::Invalid("emitter section offset overflows".into()))?;
    let bytes = (section.count as usize)
        .checked_mul(EMITTER_RECORD_SIZE)
        .ok_or_else(|| Error::Invalid("emitter section size overflows".into()))?;
    let end = base
        .checked_add(bytes)
        .ok_or_else(|| Error::Invalid("emitter section end overflows".into()))?;
    if end > data.len() {
        return Err(Error::Invalid(format!(
            "emitter section {base:#x}..{end:#x} is outside the file"
        )));
    }
    let mut emitters = Vec::with_capacity(section.count as usize);
    for index in 0..section.count as usize {
        let source_offset = base + index * EMITTER_RECORD_SIZE;
        emitters.push(read_emitter(data, source_offset)?);
    }
    Ok(emitters)
}

fn read_emitter(data: &[u8], source_offset: usize) -> Result<Emitter, Error> {
    let mut reader = Reader::at(data, source_offset);
    let type_hash = reader.u32()?;
    let mut descriptor_words = [0u32; 10];
    for word in &mut descriptor_words {
        *word = reader.u32()?;
    }
    let parameter_kind = reader.u32()?;
    let mut parameter_words = [0.0f32; 18];
    for word in &mut parameter_words {
        *word = reader.f32()?;
    }
    let mut channels = std::array::from_fn(|_| Curve::default());
    for channel in &mut channels {
        channel.count = reader.u32()?;
        channel.offset = reader.u32()?;
        if channel.count != 0 && channel.count != u32::MAX {
            if channel.count > MAX_COUNT {
                return Err(Error::Invalid(format!(
                    "emitter channel count {} at {source_offset:#x} is implausible",
                    channel.count
                )));
            }
            let mut payload = Reader::at(data, channel.offset as usize);
            channel.values = (0..channel.count as usize)
                .map(|_| payload.f32())
                .collect::<Result<Vec<_>, _>>()?;
        }
    }
    let mut tail_words = [0u32; 5];
    for word in &mut tail_words {
        *word = reader.u32()?;
    }
    Ok(Emitter {
        source_offset,
        type_hash,
        descriptor_words,
        parameter_kind,
        parameter_words,
        channels,
        tail_words,
    })
}

#[cfg(test)]
mod tests {
    use super::Effect;
    use sr_formats::vpp::PackSet;

    #[test]
    fn parse_every_real_effect_when_packfiles_are_available() {
        let Ok(pack_dir) = std::env::var("SR1_PACKFILES") else {
            return;
        };
        let packs = PackSet::open_dir(pack_dir).expect("open SR1_PACKFILES");
        let mut count = 0usize;
        for (archive, entry) in packs.by_extension("effect_xbox2") {
            let data = archive.read(entry).expect("read effect entry");
            let effect = Effect::parse(&data).unwrap_or_else(|error| {
                panic!("{} in {}: {error}", entry.name, archive.path.display())
            });
            assert_eq!(effect.version, 5);
            for emitter in &effect.emitters {
                let _ = emitter.evaluate(0.0, effect.duration_seconds().unwrap_or(1.0));
            }
            println!(
                "  {}: {} bytes, envelope {:?}, {} emitters, textures {:?}, sections {:?}",
                entry.name,
                data.len(),
                effect.envelope,
                effect.emitters.len(),
                effect.textures.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
                effect.sections.iter().map(|s| (s.count, s.offset)).collect::<Vec<_>>()
            );
            count += 1;
        }
        println!("sr-effects: {count}/{count} real .effect_xbox2 entries parse");
        assert!(count > 0, "SR1_PACKFILES has no .effect_xbox2 entries");
    }
}
