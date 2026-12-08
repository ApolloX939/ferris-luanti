//! What ferris-luanti's bindings for other languages share: a thread that
//! drives a client, takes requests and queues what happens, all as JSON.

#[allow(dead_code)] // used by the worker, which comes next
mod queue;

pub use queue::{MAX_QUEUED_EVENTS, Next};
