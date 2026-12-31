// SPDX-License-Identifier: Apache-2.0
use sr_tables::TableError;

#[derive(Debug, thiserror::Error)]
pub enum MissionError {
    #[error("table error: {0}")]
    Table(#[from] TableError),
    #[error("mission source error: {0}")]
    Source(String),
    #[error("mission is not registered: {0}")]
    UnknownMission(String),
    #[error("mission is not available: {0}")]
    NotAvailable(String),
    #[error("another mission or activity is active")]
    Busy,
    #[error("mission is not active: {0}")]
    NotActive(String),
    #[error("activity is not registered: {0}")]
    UnknownActivity(String),
    #[error("activity is not available: {0}")]
    ActivityNotAvailable(String),
    #[error("activity is not active: {0}")]
    ActivityNotActive(String),
    #[error("invalid registration: {0}")]
    InvalidRegistration(String),
}

