//! Ferris Luanti: a library for the Luanti client <-> server protocol.
//!
//! Ferris Luanti lets a program join a [Luanti](https://www.luanti.org/) server and
//! act as a player: chat, run commands, read and change inventories, answer
//! formspecs, see the map, other players and objects, dig, place and walk. It
//! does no rendering, audio or input handling.
//!
//! The [API guide](https://github.com/ApolloX939/ferris-luanti/blob/master/API.md)
//! is a tour of all of it, and the pages here are the reference.
//!
//! # A first program
//!
//! [`Client::login`] connects, logs in and waits until the join is
//! complete. After that, call actions on the client and read what happens
//! with [`Client::next_event`]; the state those events describe (map,
//! inventory, position, other players) is kept in [`Client::session`].
//!
//! ```no_run
//! use ferris_luanti::prelude::*;
//!
//! #[tokio::main(flavor = "current_thread")]
//! async fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let mut bot = Client::login("127.0.0.1:30000", "ferris", "secret").await?;
//!     bot.send_chat("hello, I am a bot").await?;
//!
//!     while let Some(event) = bot.next_event().await? {
//!         match event {
//!             Event::Chat { message, .. } => println!("{}", unescape_enriched(&message)),
//!             Event::HealthChanged { hp, .. } => println!("hp {hp}"),
//!             _ => {}
//!         }
//!     }
//!     Ok(())
//! }
//! ```
//!
//! `next_event` also drives the connection (acknowledgements, resends,
//! position reports, and pending digs), so keep calling it, or use
//! `tokio::select!` with your own timers as the examples do.
//!
//! # What is where
//!
//! | You want | Look at |
//! |---|---|
//! | Connect, log in, send actions | [`Client`] |
//! | Settings (media, map, view range, chat pace) | [`Config`] |
//! | What happened | [`Event`] |
//! | The state of the world | [`Session`] and, through it, [`world::World`], [`player::Player`], the inventory |
//! | Coming back after a kick or a lost connection | [`Client::set_reconnect`] with a [`reconnect::Reconnect`] |
//! | Chat and commands | [`Client::send_chat`], [`Client::send_command`], [`Event::Chat`] |
//! | A command's replies, and the list of commands | [`Client::run_command`], [`Client::list_commands`] |
//! | The map and other players | [`world::World`]: nodes, [`world::ActiveObject`]s, the player list |
//! | Digging and placing | [`Client::dig`], [`Client::stop_digging`], [`Client::place`] |
//! | Wielding, punching and right-clicking a node | [`Client::wield_item`], [`Client::punch_node`], [`Client::right_click`] |
//! | Punching and right-clicking an object | [`Client::punch`], [`Client::interact_object`] |
//! | Nodes that hurt | [`Session::hazard_at`]; the pathfinder keeps out of them |
//! | Walking | [`Client::walk`] with [`physics::WalkInput`] |
//! | Going somewhere | [`Client::go_to`], or [`Client::find_path`] and [`Client::walk_path`] |
//! | Inventories | [`Session::inventory`], [`Client::move_items`], [`Client::craft`] |
//! | Menus (formspecs) | [`Event::ShowFormspec`], [`Session::open_form`], [`Session::shown_form`], [`proto::formspec::Form`] |
//!
//! The protocol layer (messages, wire types, the formspec parser) is in
//! [`proto`], free of I/O and testable on byte slices. The session logic in
//! [`session`] is free of I/O too: it consumes packets and timestamps and
//! produces packets, and [`Client`] is the glue to a UDP socket on tokio.
//!
//! # Formspecs without a server
//!
//! Formspecs parse offline, so a form can be examined and answered in plain
//! code:
//!
//! ```
//! use ferris_luanti::proto::formspec::{Form, Formspec};
//!
//! let spec = Formspec::parse("field[name;Your name;Alice]button_exit[1,1;2,1;ok;OK]");
//! let mut form = Form::new(spec);
//! form.set_text("name", "Bob");
//! let answer = form.press("ok").expect("there is such a button");
//! assert_eq!(answer.fields["name"], "Bob");
//! assert_eq!(answer.fields["ok"], "OK");
//! assert!(answer.quits());
//! ```
//!
//! # Long-term memory
//!
//! The `storage` feature, off by default, adds `storage`: remembering the map and
//! inventories in SQLite or PostgreSQL, recorded as they arrive
//! (`storage::recorder::Recorder`) and read back (`storage::memory::Memory`).
//!
//! # Screenshots
//!
//! The `screenshot` feature, off by default, adds `screenshot`: a PNG of what
//! the client sees, in the first or third person.
//!
//! # JSON
//!
//! The `serde` feature, off by default, adds `Serialize` and `Deserialize` to
//! the data types in [`proto`] and to what a program passes to the session and
//! gets from it, such as [`Config`], [`Event`] and the errors.
//!
//! - Variants are named as serde names them by default: `"Ready"`, or
//!   `{"HealthChanged": {"hp": 19, "damage_effect": true}}`.
//! - Settings, such as [`Config`], need only what differs from the default
//!   (for [`Config`], a `player_name`), and refuse a name they do not know.
//!   The media cache is a program's own object and is left out.
//! - Times are seconds, with fractions.
//! - An object's animations are a list of pairs, as a track cannot be the key
//!   of a JSON object.
//! - [`ClientError`] and [`net::TransportError`] are only written: an I/O
//!   error of the system's is just its message.
//!
//! # Safety toward servers
//!
//! Treat everything a server sends as untrusted: Ferris Luanti returns typed errors
//! for malformed data rather than panicking. Be considerate to servers you
//! do not run: a bot is a player, and its chat is read by people.

pub use ferris_luanti_proto as proto;
pub use ferris_luanti_session::client::{self, Client, ClientError};
pub use ferris_luanti_session::session::{self, AuthIntent, Config, Event, MediaPolicy, Session};
pub use ferris_luanti_session::{
    command, media_cache, net, path, physics, player, reconnect, srp, transport, world,
};
#[cfg(feature = "screenshot")]
pub mod screenshot;
#[cfg(feature = "viewer")]
pub mod viewer;
/// Long-term memory (the `storage` feature).
#[cfg(feature = "storage")]
pub use ferris_luanti_storage as storage;

/// The names most programs want, for `use ferris_luanti::prelude::*;`.
pub mod prelude {
    pub use ferris_luanti_proto::formspec::{Element, Form, Formspec, Submission};
    pub use ferris_luanti_proto::inventory::{
        Inventory, InventoryAction, InventoryList, InventoryLocation, ItemStack,
    };
    pub use ferris_luanti_proto::message::{ChatKind, InteractAction, PointedThing};
    pub use ferris_luanti_proto::text::unescape_enriched;
    pub use ferris_luanti_proto::wire::{V3f, V3s16};
    pub use ferris_luanti_session::client::actions::ActionError;
    pub use ferris_luanti_session::client::{Client, ClientError};
    pub use ferris_luanti_session::command::{
        CommandFailure, CommandInfo, CommandReply, HelpError, ReplyTiming,
    };
    pub use ferris_luanti_session::path::{PathError, PathOptions};
    pub use ferris_luanti_session::physics::{Hazard, WalkInput};
    pub use ferris_luanti_session::reconnect::{Reconnect, ReconnectCause};
    pub use ferris_luanti_session::session::{
        AuthIntent, ChatLimits, Config, DigError, Event, InteractError, MediaPolicy, Session,
        WalkError,
    };
    pub use ferris_luanti_session::srp::SrpLogin;
    pub use ferris_luanti_session::world::{ActiveObject, World};
}

/// Settings and records that may gain fields in any release. A program reads
/// and sets their fields, but does not build them, so a new field breaks no
/// program:
///
/// ```
/// use ferris_luanti::command::{CommandInfo, ReplyTiming};
/// use ferris_luanti::session::ChatLimits;
/// use ferris_luanti::world::ActiveObject;
/// use ferris_luanti::Config;
///
/// let mut config = Config::new("ferris");
/// config.view_range = 2;
/// let mut chat = ChatLimits::default();
/// chat.burst = 1.0;
/// let mut timing = ReplyTiming::default();
/// timing.quiet = std::time::Duration::from_secs(1);
/// fn read(object: &ActiveObject, command: &CommandInfo) -> (u16, bool) {
///     (object.id, command.allowed)
/// }
/// ```
///
/// ```compile_fail
/// let config = ferris_luanti::Config::new("ferris");
/// let built = ferris_luanti::Config { ..config };
/// ```
///
/// ```compile_fail
/// use ferris_luanti::session::ChatLimits;
/// let built = ChatLimits { ..ChatLimits::default() };
/// ```
///
/// ```compile_fail
/// use ferris_luanti::command::ReplyTiming;
/// let built = ReplyTiming { ..ReplyTiming::default() };
/// ```
///
/// ```compile_fail
/// use ferris_luanti::world::ActiveObject;
/// fn build(object: ActiveObject) -> ActiveObject {
///     ActiveObject { ..object }
/// }
/// ```
///
/// ```compile_fail
/// use ferris_luanti::command::CommandInfo;
/// fn build(command: CommandInfo) -> CommandInfo {
///     CommandInfo { ..command }
/// }
/// ```
#[cfg(doctest)]
pub mod may_gain_fields {}
