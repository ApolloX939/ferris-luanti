//! What ferris-luanti's bindings for other languages share: a thread that
//! drives a client, takes requests and queues what happens, all as JSON.

mod events;
mod failure;
mod form;
mod login;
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
