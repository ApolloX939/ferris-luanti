//! What ferris-luanti's bindings for other languages share: a thread that
//! drives a client, takes requests and queues what happens, all as JSON.
//!
//! A [`Worker`] is one client. It runs on a thread of its own, so a binding
//! needs no async runtime: [`Worker::request`] blocks until it has the answer,
//! and [`Worker::next_event`] gives what happened, in order.
//!
//! A [`Login`] says how to join, a [`Request`] what to do or read, and both are
//! read from JSON. A request is named after what it does: `"Players"`, or
//! `{"SendChat": {"text": "hello"}}`.
//!
//! ```no_run
//! use std::time::Duration;
//! use ferris_luanti_bindings::{Login, Next, Request, Worker};
//!
//! # fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let login: Login = serde_json::from_str(
//!     r#"{"server": "127.0.0.1:30000", "password": "secret",
//!         "config": {"player_name": "bot"}}"#,
//! )?;
//! let worker = Worker::login(login)?;
//! let hello: Request = serde_json::from_str(r#"{"SendChat": {"text": "hello"}}"#)?;
//! worker.request(hello)?;
//! while let Next::Event(event) = worker.next_event(Duration::from_secs(10)) {
//!     println!("{event}");
//! }
//! worker.request(Request::Disconnect)?;
//! # Ok(())
//! # }
//! ```
//!
//! Events the program does not read wait in a queue of
//! [`MAX_QUEUED_EVENTS`]; beyond that the oldest are dropped and counted
//! ([`Worker::dropped_events`]). While a long request runs, such as `GoTo`,
//! events go on being queued, but other requests wait for it.

mod events;
mod failure;
mod form;
mod login;
mod long;
mod media;
mod queue;
mod reads;
mod remember;
mod request;
#[cfg(test)]
mod testing;
mod worker;

pub use failure::Failure;
pub use form::FormStep;
pub use login::{Login, MemorySettings};
pub use queue::{MAX_QUEUED_EVENTS, Next, Notify};
pub use request::{Region, Request};
pub use worker::Worker;
