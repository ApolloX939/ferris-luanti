//! Letting a viewer watch a bot.
//!
//! A bot program accepts viewers with [`Viewers`]:
//!
//! ```no_run
//! # async fn demo(mut client: ferris_luanti::Client<ferris_luanti::srp::SrpLogin>)
//! # -> std::io::Result<()> {
//! use ferris_luanti::viewer::{Options, Viewers};
//!
//! let viewers = Viewers::listen(Options::default())?;
//! viewers.watch(&mut client);
//! println!("watch at {} with {}", viewers.address(), viewers.token());
//! viewers.activity("Looking for trees");
//! # Ok(())
//! # }
//! ```
//!
//! Viewers are sent to while the client runs, as in
//! [`next_event`](crate::Client::next_event). None is ever sent the server
//! password.

mod drive;
mod hands;
pub mod link;
pub mod seal;
mod server;
mod viewing;

pub use server::{Options, Viewers};
pub use viewing::{Asker, Incoming, connect};
