//! Long-term memory of the Luanti world and inventories.
//!
//! A bot sees the map a block at a time and forgets blocks far from it. This
//! crate keeps them, in SQLite or PostgreSQL, so that a bot can come back and
//! know what it saw, and where things were.
//!
//! - [`recorder`] writes what a bot sees as it arrives.
//! - [`memory`] reads it back: a block, the blocks in a region, a chest's
//!   inventory, or where an item was seen. Every record belongs to a server
//!   named by the program, so two servers never mix.
//! - [`block`] is a block as it is remembered, with its nodes named so that a
//!   server's renumbering does not matter.
//!
//! The `ferris-luanti` crate has it as `ferris_luanti::storage`, with its
//! `storage` feature.

pub mod block;
pub mod memory;
pub mod recorder;
