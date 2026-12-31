// SPDX-License-Identifier: Apache-2.0

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("chunk parser: {0}")]
    Chunk(String),
    #[error("table parser: {0}")]
    Table(String),
    #[error("invalid navigation data: {0}")]
    InvalidNav(String),
    #[error("invalid PVS data: {0}")]
    InvalidPvs(String),
    #[error("invalid graph: {0}")]
    InvalidGraph(String),
    #[error("numeric overflow while reading {what}")]
    Overflow { what: &'static str },
}

impl From<sr_chunk::Error> for Error {
    fn from(value: sr_chunk::Error) -> Self { Self::Chunk(value.to_string()) }
}

impl From<sr_tables::TableError> for Error {
    fn from(value: sr_tables::TableError) -> Self { Self::Table(value.to_string()) }
}

