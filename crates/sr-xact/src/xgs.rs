// SPDX-License-Identifier: Apache-2.0
//! Xbox 360 XACT global settings (`FSGX`, big-endian).
//!
//! Saints Row's version-39 header is verified as: `0x00` magic, `0x04:u16`
//! tool version, `0x06:u16` CRC, `0x08:u8` platform (`7` is Xbox 360), counts
//! at `0x09/0x0b/0x11/0x13/0x15` for categories, variables, RPCs, DSP
//! presets, and DSP parameters, then unaligned `u32` offsets at `0x17` through
//! `0x3f`: category data, variable data, an unknown table, category-name
//! indices, another unknown table, variable-name indices, category strings,
//! variable strings, RPCs, DSP presets, and DSP parameters. Name-index records
//! are 6 bytes (`string_offset:u32, unknown:u16`).
//!
//! Category records in the retail file occupy 10 bytes each. Variable records
//! are kept as raw bytes because their version-39 field meanings and exact
//! width are not established; the parser still exposes every variable name and
//! its corresponding 16-byte record when present. Unknown/RPC/DSP regions are
//! represented by their offsets and counts so a later engine layer can decode
//! them without reparsing the file.

use crate::{Error, be_u16, be_u32, c_string, invalid, range};

#[derive(Clone, Debug)]
pub struct Category {
    pub name: String,
    pub raw: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Variable {
    pub name: String,
    pub raw: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct GlobalSettings {
    pub version: u16,
    pub crc: u16,
    pub platform: u8,
    pub category_count: u16,
    pub variable_count: u16,
    pub rpc_count: u16,
    pub dsp_preset_count: u16,
    pub dsp_parameter_count: u16,
    pub offsets: [u32; 11],
    pub categories: Vec<Category>,
    pub variables: Vec<Variable>,
}

impl GlobalSettings {
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        if data.get(..4) != Some(b"FSGX".as_slice()) {
            return Err(invalid("XGS magic is not FSGX"));
        }
        range(data, 0, 0x43)?;
        let version = be_u16(data, 4)?;
        let crc = be_u16(data, 6)?;
        let platform = data[8];
        let category_count = be_u16(data, 9)?;
        let variable_count = be_u16(data, 11)?;
        let rpc_count = be_u16(data, 17)?;
        let dsp_preset_count = be_u16(data, 19)?;
        let dsp_parameter_count = be_u16(data, 21)?;
        let mut offsets = [0u32; 11];
        for (index, slot) in offsets.iter_mut().enumerate() {
            *slot = be_u32(data, 0x17 + index * 4)?;
        }

        let category_offset =
            usize::try_from(offsets[0]).map_err(|_| invalid("category offset"))?;
        let variable_offset =
            usize::try_from(offsets[1]).map_err(|_| invalid("variable offset"))?;
        let category_name_index =
            usize::try_from(offsets[3]).map_err(|_| invalid("category name index offset"))?;
        let variable_name_index =
            usize::try_from(offsets[5]).map_err(|_| invalid("variable name index offset"))?;
        let category_names =
            usize::try_from(offsets[6]).map_err(|_| invalid("category names offset"))?;
        let variable_names =
            usize::try_from(offsets[7]).map_err(|_| invalid("variable names offset"))?;

        let mut category_names_vec = Vec::with_capacity(usize::from(category_count));
        for index in 0..usize::from(category_count) {
            let name_offset = usize::try_from(be_u32(data, category_name_index + index * 6)?)
                .map_err(|_| invalid("category string offset"))?;
            category_names_vec.push(c_string(data, name_offset)?);
        }
        let mut variable_names_vec = Vec::with_capacity(usize::from(variable_count));
        for index in 0..usize::from(variable_count) {
            let name_offset = usize::try_from(be_u32(data, variable_name_index + index * 6)?)
                .map_err(|_| invalid("variable string offset"))?;
            variable_names_vec.push(c_string(data, name_offset)?);
        }

        let mut categories = Vec::with_capacity(category_names_vec.len());
        for (index, name) in category_names_vec.into_iter().enumerate() {
            let raw = range(data, category_offset + index * 10, 10)?.to_vec();
            categories.push(Category { name, raw });
        }

        let mut variables = Vec::with_capacity(variable_names_vec.len());
        for (index, name) in variable_names_vec.into_iter().enumerate() {
            let at = variable_offset
                .checked_add(
                    index
                        .checked_mul(16)
                        .ok_or_else(|| invalid("variable table overflow"))?,
                )
                .ok_or_else(|| invalid("variable table overflow"))?;
            let raw = range(data, at, 16)?.to_vec();
            variables.push(Variable { name, raw });
        }

        let _ = category_names;
        let _ = variable_names;
        Ok(Self {
            version,
            crc,
            platform,
            category_count,
            variable_count,
            rpc_count,
            dsp_preset_count,
            dsp_parameter_count,
            offsets,
            categories,
            variables,
        })
    }
}
