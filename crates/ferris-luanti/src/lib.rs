//! Ferris Luanti: a library for the Luanti client <-> server protocol.
//!
//! Ferris Luanti lets a program join a [Luanti](https://www.luanti.org/) server and
//! act as a player: chat, run commands, read and change inventories, answer
//! formspecs, see the map, other players and objects, dig, place and walk. It
//! does no rendering, audio or input handling.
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
//! | Digging and placing | [`Client::dig`], [`Client::place`], [`Client::punch`] |
//! | Nodes that hurt | [`Session::hazard_at`]; the pathfinder keeps out of them |
//! | Recipes and item search | [`Client::unified_inventory`] or [`Client::i3`], on servers with either mod (`i3` refuses a [`Config::formspec_version`] below 6); [`Client::sbz_ui`] on Skyblock: Zero |
//! | Armor worn, and the totals | [`Client::armor`], on servers with `3d_armor` |
//! | Item networks | [`Client::logistica`], on servers with `logistica` |
//! | What attacks | [`Session::hostility`], [`Session::is_hostile_object`], [`Event::UnexplainedDamage`] |
//! | Walking | [`Client::walk`] with [`physics::WalkInput`]; [`Client::find_path`] and [`path::PathFollower`] to go somewhere |
//! | Inventories | [`Session::inventory`], [`Client::move_items`], [`Client::craft`] |
//! | Menus (formspecs) | [`Event::ShowFormspec`], [`Session::open_form`], [`proto::formspec::Form`] |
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
//! The `storage` feature, off by default, adds `storage`: remembering the map,
//! inventories and attackers in SQLite or PostgreSQL, recorded as they arrive
//! (`storage::recorder::Recorder`) and read back (`storage::memory::Memory`).
//!
//! # JSON
//!
//! The `serde` feature, off by default, adds `Serialize` and `Deserialize` to
//! the data types in [`proto`]. The session types, such as [`Event`], do not
//! have them.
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
    command, hostility, media_cache, mods, net, path, physics, player, reconnect, srp, world,
};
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
    pub use ferris_luanti_session::client::{Client, ClientError};
    pub use ferris_luanti_session::command::{
        CommandFailure, CommandInfo, CommandReply, HelpError, ReplyTiming,
    };
    pub use ferris_luanti_session::hostility::{Hostility, Subject, Verdict};
    pub use ferris_luanti_session::mods::{Ingredient, ModError, Recipe};
    pub use ferris_luanti_session::path::PathOptions;
    pub use ferris_luanti_session::physics::{Hazard, WalkInput};
    pub use ferris_luanti_session::reconnect::{Reconnect, ReconnectCause};
    pub use ferris_luanti_session::session::{
        AuthIntent, ChatLimits, Config, DigError, Event, InteractError, MediaPolicy, Session,
        WalkError,
    };
    pub use ferris_luanti_session::srp::SrpLogin;
    pub use ferris_luanti_session::world::{ActiveObject, World};
}
