//! Everything that reads bytes from outside the program, as a function that
//! takes any bytes and must neither panic nor run away.
//!
//! The tests here feed each one mangled copies of valid input and plain
//! noise. `cargo fuzz` (see the `fuzz` folder) feeds them what a coverage
//! guided fuzzer finds.

mod seeds;
#[cfg(test)]
mod tests;

use std::io::Cursor;
use std::time::Duration;

use ferris_luanti::proto::compress::{zlib_decompress, zstd_decompress};
use ferris_luanti::proto::content::{
    ItemDefinitions, LazyItemDefinitions, LazyNodeDefinitions, NodeDefinitions,
};
use ferris_luanti::proto::formspec::Formspec;
use ferris_luanti::proto::inventory::{Inventory, ItemStack};
use ferris_luanti::proto::map::MapBlock;
use ferris_luanti::proto::message::{PointedThing, ToClient};
use ferris_luanti::proto::nodemeta::{MetaPositions, read_list};
use ferris_luanti::proto::object::{ObjectCommand, ObjectInit, ObjectProperties};
use ferris_luanti::proto::text::{translate_without_catalog, unescape_enriched};
use ferris_luanti::proto::transport::packet::Packet;
use ferris_luanti::viewer::link::{Hello, ToBot, ToViewer};
use ferris_luanti::viewer::seal;
use ferris_luanti_bindings::Request;
use ferris_luanti_render::{model, texture};
use ferris_luanti_session::session::Mirror;
use ferris_luanti_session::transport::connection::Connection;

/// One thing that reads bytes.
pub struct Target {
    /// What it is called: `cargo fuzz run` takes the name.
    pub name: &'static str,
    /// Reads the bytes. Anything it makes of them is fine, but it may not
    /// panic or run away.
    pub run: fn(&[u8]),
    /// Valid input, for the fuzzer to start from and the tests to mangle.
    pub seeds: fn() -> Vec<Vec<u8>>,
}

/// The one with this name, for the fuzzer binaries.
pub fn run(name: &str, data: &[u8]) {
    match targets().into_iter().find(|t| t.name == name) {
        Some(target) => (target.run)(data),
        None => unreachable!("no fuzz target called {name}"),
    }
}

/// All of them.
pub fn targets() -> Vec<Target> {
    macro_rules! target {
        ($name:literal, $run:expr, $seeds:expr) => {
            Target {
                name: $name,
                run: $run,
                seeds: $seeds,
            }
        };
    }
    vec![
        target!("packet", packet, seeds::packets),
        target!("connection", connection, seeds::packets),
        target!("message", message, seeds::messages),
        target!("session", session, seeds::sessions),
        target!("node_defs", node_defs, seeds::node_defs),
        target!("item_defs", item_defs, seeds::item_defs),
        target!("map_block", map_block, seeds::blocks),
        target!("node_meta", node_meta, seeds::metas),
        target!("inventory", inventory, seeds::inventories),
        target!("object", object, seeds::objects),
        target!("formspec", formspec, seeds::formspecs),
        target!("text", text, seeds::texts),
        target!("compress", compress, seeds::compressed),
        target!("link", link, seeds::links),
        target!("seal", sealed, seeds::links),
        target!("request", request, seeds::requests),
        target!("texture", texture, seeds::textures),
        target!("model", model, seeds::models),
    ]
}

/// A string of whatever the bytes are.
fn lossy(data: &[u8]) -> String {
    String::from_utf8_lossy(data).into_owned()
}

fn packet(data: &[u8]) {
    if let Ok(packet) = Packet::decode(data) {
        // what is read is written as it was
        let _ = Packet::decode(&packet.encode());
    }
}

fn connection(data: &[u8]) {
    let mut connection = Connection::new(Duration::ZERO);
    // as one datagram, and as the same ones cut up
    let _ = connection.handle_datagram(data, Duration::ZERO);
    for (at, part) in data.chunks(97).enumerate() {
        let now = Duration::from_millis(at as u64);
        let _ = connection.handle_datagram(part, now);
    }
    while connection.poll_transmit().is_some() {}
}

fn message(data: &[u8]) {
    for protocol in [37, 46, 51] {
        if let Ok(message) = ToClient::decode_for(data, protocol) {
            let _ = message.encode();
        }
    }
    let _ = ToClient::decode(data);
    let _ = PointedThing::decode(data);
}

/// A list of messages, each with the length of it before: the state of a
/// session after all of them.
fn session(data: &[u8]) {
    let Ok(mut copy) = Mirror::new("fuzz", 51, Duration::ZERO) else {
        return;
    };
    let mut rest = data;
    let mut now = Duration::ZERO;
    while let Some((length, after)) = rest.split_first_chunk::<2>() {
        let length = usize::from(u16::from_be_bytes(*length)).min(after.len());
        let (payload, after) = after.split_at(length);
        now += Duration::from_millis(50);
        let _ = copy.apply_payload(payload, now);
        rest = after;
    }
    let _ = copy.session().snapshot(now);
}

fn node_defs(data: &[u8]) {
    if let Ok(lazy) = LazyNodeDefinitions::index(data.to_vec()) {
        let _ = lazy.parse_all();
        let names: Vec<u16> = lazy.names().map(|(id, _)| id).take(64).collect();
        for id in names {
            let _ = lazy.get(id);
        }
    }
    let _ = NodeDefinitions::decode(data);
}

fn item_defs(data: &[u8]) {
    for protocol in [46, 51] {
        if let Ok(lazy) = LazyItemDefinitions::index_for(data.to_vec(), protocol) {
            let _ = lazy.parse_all();
            let names: Vec<String> = lazy.names().take(64).map(str::to_string).collect();
            for name in names {
                let _ = lazy.get(&name);
            }
        }
        let _ = ItemDefinitions::decode_for(data, protocol);
    }
}

fn map_block(data: &[u8]) {
    if let Ok(block) = MapBlock::decode_network(data) {
        let _ = block.encode_network();
    }
}

fn node_meta(data: &[u8]) {
    for positions in [MetaPositions::InBlock, MetaPositions::Absolute] {
        let _ = read_list(data, positions);
    }
}

fn inventory(data: &[u8]) {
    let _ = ItemStack::parse(data);
    let mut kept = Inventory::new();
    if kept.update(data).is_ok() {
        let _ = kept.serialize();
    }
    let _ = Inventory::new().update_prefix(data);
}

fn object(data: &[u8]) {
    let _ = ObjectInit::decode(data);
    let _ = ObjectProperties::decode(data);
    if let Ok(command) = ObjectCommand::decode(data) {
        let _ = command.encode();
    }
}

fn formspec(data: &[u8]) {
    let text = lossy(data);
    let spec = Formspec::parse(&text);
    let _ = Formspec::parse_with_prepend(&text, &text);
    let mut form = ferris_luanti::proto::formspec::Form::new(spec);
    // working what was read
    let _ = form.press("a");
    let _ = form.select_item("a", 1);
    let _ = form.select_tab("a", 1);
    let _ = form.close();
}

fn text(data: &[u8]) {
    let text = lossy(data);
    let _ = unescape_enriched(&text);
    let _ = translate_without_catalog(&text);
}

fn compress(data: &[u8]) {
    let _ = zlib_decompress(data, 1 << 20);
    let _ = zstd_decompress(data, 1 << 20);
}

fn link(data: &[u8]) {
    let _ = ToBot::read(&mut Cursor::new(data));
    let _ = ToViewer::read(&mut Cursor::new(data));
    let _ = Hello::read(&mut Cursor::new(data));
}

fn sealed(data: &[u8]) {
    let mut sent = Vec::new();
    let _ = seal::answer(&mut Cursor::new(data), &mut sent, "token");
}

fn request(data: &[u8]) {
    let _ = serde_json::from_slice::<Request>(data);
}

/// The first line is a texture's name and the rest is the file it names.
fn texture(data: &[u8]) {
    let (name, file) = match data.iter().position(|&b| b == b'\n') {
        Some(end) => (&data[..end], &data[end + 1..]),
        None => (data, &data[..0]),
    };
    let mut media = |_: &str| Some(file.to_vec());
    let _ = texture::make(&lossy(name), &mut media);
}

/// The first line is a file's name and the rest is the file.
fn model(data: &[u8]) {
    let (name, file) = match data.iter().position(|&b| b == b'\n') {
        Some(end) => (&data[..end], &data[end + 1..]),
        None => (data, &data[..0]),
    };
    let _ = model::load(&lossy(name), file);
}
