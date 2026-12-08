//! Why a request, or the connection, failed.

use std::fmt;

use ferris_luanti::ClientError;
use ferris_luanti::storage::memory::StorageError;
use serde::Serialize;
use serde_json::{Value, json};

/// Why a request, or the connection, failed.
#[derive(Debug, Serialize)]
#[non_exhaustive]
pub enum Failure {
    /// The library's error.
    Client(ClientError),
    /// The request cannot be right.
    Invalid(String),
    /// Long-term memory failed.
    Storage(String),
    /// The client has left: nothing more can be asked of it.
    Closed,
    /// The program, or a request that replaced it, gave the request up.
    Canceled,
}

impl Failure {
    /// The failure for another language: what to show, and what to match on.
    pub fn to_json(&self) -> Value {
        json!({
            "message": self.to_string(),
            "error": serde_json::to_value(self).unwrap_or_default(),
        })
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Client(e) => e.fmt(f),
            Self::Invalid(why) => write!(f, "that request cannot be done: {why}"),
            Self::Storage(why) => write!(f, "long-term memory failed: {why}"),
            Self::Closed => f.write_str("the client has left"),
            Self::Canceled => f.write_str("the request was canceled"),
        }
    }
}

impl std::error::Error for Failure {}

impl From<ClientError> for Failure {
    fn from(e: ClientError) -> Self {
        Self::Client(e)
    }
}

impl From<StorageError> for Failure {
    fn from(e: StorageError) -> Self {
        Self::Storage(e.to_string())
    }
}
