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
//! ([`Worker::dropped_events`]).
//!
//! # Requests that take a while
//!
//! Walks (`GoTo`, `WalkPath`) and commands (`RunCommand`, `ListCommands`)
//! take a while, and other requests are answered meanwhile. [`Worker::request`]
//! waits for them all the same; [`Worker::start`] returns an id at once, and
//! what the request came to arrives among the events:
//! `{"RequestDone": {"id": 1, "result": ...}}`, or `error` in the place of
//! `result`. These are never dropped.
//!
//! - `{"Cancel": {"id": 1}}` gives one up, and `{"Cancel": {}}` all of them,
//!   those a [`Worker::request`] on another thread waits for included.
//! - A new walk, `Walk` or `SetPosition` replaces the walk under way.
//! - A command waits until the one before it has its answer. `SendCommand` and
//!   `SendChat` do not wait: what they bring back can end up in that answer.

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
mod samples;
#[cfg(test)]
mod testing;
mod viewers;
mod worker;

pub use failure::Failure;
pub use form::FormStep;
pub use login::{Login, MemorySettings};
pub use queue::{MAX_QUEUED_EVENTS, Next, Notify};
pub use request::{Region, Request};
pub use worker::Worker;
