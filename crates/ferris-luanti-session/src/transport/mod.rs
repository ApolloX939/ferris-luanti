//! Transport-layer state machines: connection, reliability, and payload splitting.
//!
//! Everything here is pure: time is passed in as a [`std::time::Duration`]
//! offset from an arbitrary monotonic start, never read from a clock.

pub mod connection;
pub mod reliable;
pub mod split;
