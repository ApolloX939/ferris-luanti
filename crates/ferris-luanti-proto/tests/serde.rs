//! The JSON form of the public data types (the `serde` feature).
#![cfg(feature = "serde")]
// helpers outside `#[test]` functions may unwrap too
#![allow(clippy::unwrap_used)]

use std::fmt::Debug;

use ferris_luanti_proto::content::{ContentFeatures, ItemDefinitions, NodeDefinitions};
use ferris_luanti_proto::dig::DigParams;
use ferris_luanti_proto::formspec::{Element, Formspec, Submission};
use ferris_luanti_proto::inventory::{Inventory, InventoryAction, InventoryLocation, ItemStack};
use ferris_luanti_proto::map::{MapBlock, Node};
use ferris_luanti_proto::message::{ToClient, ToServer};
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::object::{ObjectCommand, ObjectInit, ObjectProperties};
use ferris_luanti_proto::transport::packet::{DecodeError, Packet};
use ferris_luanti_proto::wire::{Color, V3f, V3s16, WireError};
use serde::Serialize;
use serde::de::DeserializeOwned;

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + Debug>(value: &T) {
    let json = serde_json::to_string(value).unwrap();
    assert_eq!(&serde_json::from_str::<T>(&json).unwrap(), value, "{json}");
}

fn has_json_form<T: Serialize + DeserializeOwned>() {}

#[test]
fn the_main_public_types_have_a_json_form() {
    has_json_form::<ContentFeatures>();
    has_json_form::<ItemDefinitions>();
    has_json_form::<NodeDefinitions>();
    has_json_form::<DigParams>();
    has_json_form::<Element>();
    has_json_form::<ToClient>();
    has_json_form::<ToServer>();
    has_json_form::<ObjectCommand>();
    has_json_form::<ObjectInit>();
    has_json_form::<ObjectProperties>();
    has_json_form::<Packet>();
    has_json_form::<DecodeError>();
    has_json_form::<WireError>();
}

#[test]
fn values_come_back_from_json_as_they_were() {
    round_trip(&V3s16 { x: -1, y: 2, z: 3 });
    round_trip(&V3f {
        x: 0.5,
        y: -2.0,
        z: 1.0e6,
    });
    round_trip(&Color {
        a: 255,
        r: 1,
        g: 2,
        b: 3,
    });

    let mut stack = ItemStack::new("default:dirt", 3);
    stack.metadata.insert("note".into(), vec![0, 159, 255]);
    round_trip(&stack);
    round_trip(&Inventory::new());
    round_trip(&InventoryAction::Craft {
        count: 1,
        craft_inv: InventoryLocation::CurrentPlayer,
    });
    round_trip(&Formspec::parse("size[8,9]button[0,0;2,1;ok;OK]"));
    round_trip(&Submission::default());
    round_trip(&ToServer::Chat {
        message: "hello".into(),
    });
    round_trip(&NodeDefinitions::default());
    round_trip(&ItemDefinitions::default());
}

#[test]
fn a_map_block_keeps_its_nodes_and_metadata() {
    let mut block = MapBlock::filled(Node::new(7));
    let at = V3s16 { x: 1, y: 2, z: 3 };
    block.set_node(at, Node::new(9));
    let mut metadata = NodeMetadata::default();
    metadata.fields.insert("text".into(), b"sign".to_vec());
    block.set_metadata(at, metadata);
    round_trip(&block);
}

#[test]
fn a_map_block_without_all_its_nodes_is_refused() {
    let mut json = serde_json::to_value(MapBlock::filled(Node::new(7))).unwrap();
    json["nodes"].as_array_mut().unwrap().pop();
    assert!(serde_json::from_value::<MapBlock>(json).is_err());
}
