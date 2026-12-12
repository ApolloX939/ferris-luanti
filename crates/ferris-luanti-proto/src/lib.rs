//! Wire types and codecs for the Luanti protocol, with no I/O.
//!
//! Everything here works on byte slices and values, so it can be tested
//! without a socket. What the bytes are, and where in Luanti's source each
//! fact comes from, is in the repository's `PROTOCOL.md`. Everything is read
//! as untrusted: malformed input is a typed error, not a panic.
//!
//! Most programs use this through the `ferris-luanti` crate, as
//! `ferris_luanti::proto`.
//!
//! | Module | What it holds |
//! |---|---|
//! | [`wire`] | `V3f` and `V3s16`, and the readers and writers of the wire types |
//! | [`message`] | `ToServer` and `ToClient`: every command, encoded and decoded |
//! | [`transport`] | Packet framing, reliability and splitting |
//! | [`compress`] | The compression payloads use |
//! | [`content`] | Item and node definitions, read when asked for |
//! | [`map`] | Nodes, map blocks and block coordinates |
//! | [`nodemeta`], [`nodebox`] | A node's metadata, and the boxes that make its shape |
//! | [`object`] | Active objects: properties, animations, attachments, commands |
//! | [`inventory`] | Item stacks, lists and the actions that change them |
//! | [`formspec`] | The menu language: parser, typed elements, layout, and answering |
//! | [`hud`] | What the server puts on the screen |
//! | [`dig`] | How long a node takes to dig, and tool reach |
//! | [`text`] | Color and translation markup |
//!
//! ```
//! use ferris_luanti_proto::formspec::{Form, Formspec};
//!
//! let mut form = Form::new(Formspec::parse("field[name;Name;]button[0,1;2,1;ok;OK]"));
//! form.set_text("name", "Ferris");
//! let answer = form.press("ok").expect("there is such a button");
//! assert_eq!(answer.fields["name"], "Ferris");
//! ```

pub mod compress;
pub mod content;
pub mod dig;
pub mod formspec;
pub mod hud;
pub mod inventory;
pub mod map;
pub mod message;
pub mod nodebox;
pub mod nodemeta;
pub mod object;
#[cfg(test)]
mod testutil;
pub mod text;
pub mod transport;
pub mod wire;
