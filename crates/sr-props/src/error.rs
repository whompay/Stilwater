// SPDX-License-Identifier: Apache-2.0
use thiserror::Error;

/// Errors raised while decoding a prop placement or its collision data.
#[derive(Debug, Error)]
pub enum PropError {
    #[error("chunk: {0}")]
    Chunk(#[from] sr_chunk::Error),
    #[error("binary data: {0}")]
    Binary(#[from] sr_formats::bytes::ParseError),
    #[error("table: {0}")]
    Table(String),
    #[error("collision: {0}")]
    Collision(String),
    #[error("invalid prop data: {0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, PropError>;

