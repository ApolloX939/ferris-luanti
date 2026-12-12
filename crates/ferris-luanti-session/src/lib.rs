//! Session state, networking, world and pathfinder for a Luanti client.
//!
//! Built on [`ferris_luanti_proto`]. The logic here is sans-I/O: it consumes
//! packets and timestamps and produces packets, so it can be tested without a
//! socket.
//!
//! | Module | What it holds |
//! |---|---|
//! | [`client`] | `Client`: a session on a UDP socket, with the actions a player does |
//! | [`session`] | The join handshake and the state it keeps, as a state machine; `Config` and `Event` |
//! | [`world`] | The copy of the map, and the objects and players in range |
//! | [`player`] | The local player |
//! | [`physics`] | A model of how a player walks, jumps, swims and falls |
//! | [`path`] | Finding a way on foot, and following it |
//! | [`pointing`] | What a player points at |
//! | [`command`] | Chat commands, their replies, and the `/help` list |
//! | [`reconnect`] | When a lost connection is worth another try |
//! | [`srp`] | SRP login as Luanti 5.18.0 does it |
//! | [`net`], [`transport`] | The tokio UDP driver, and the reliable connection under it |
//! | [`media_cache`], [`http_media`] | Keeping media files, and fetching them from remote servers |
//! | [`hud`] | What the server put on the screen |
//!
//! Most programs use this through the `ferris-luanti` crate, which has the
//! guide to it.

pub mod client;
pub mod command;
mod daylight;
pub mod http_media;
pub mod hud;
mod light;
pub mod media_cache;
pub mod net;
pub mod path;
pub mod physics;
mod playback;
pub mod player;
pub mod pointing;
pub mod reconnect;
#[cfg(feature = "serde")]
mod seconds;
pub mod session;
pub mod srp;
pub mod transport;
pub mod world;
