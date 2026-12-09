//! Maps and definitions for the tests of the scene.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use ferris_luanti_proto::content::{ContentFeatures, DrawType};
use ferris_luanti_proto::map::Node;

use super::tests::{STONE, at, block, definition};
use super::{Mesh, of_blocks};

/// A definition whose tiles are named after the node and the side.
pub(crate) fn shaped(
    name: &str,
    draw_type: DrawType,
    change: impl FnOnce(&mut ContentFeatures),
) -> ContentFeatures {
    let mut f = ContentFeatures {
        name: name.to_string(),
        draw_type,
        ..ContentFeatures::default()
    };
    let sides = ["top", "bottom", "east", "west", "north", "south"];
    for (tile, side) in f.tiles.iter_mut().zip(sides) {
        tile.name = format!("{name}_{side}.png");
    }
    change(&mut f);
    f
}

pub(crate) fn stone() -> ContentFeatures {
    definition(STONE).unwrap().as_ref().clone()
}

/// The mesh of `nodes` (position, content, param2) in one block of air.
pub(crate) fn mesh(nodes: &[([i16; 3], u16, u8)], definitions: &[(u16, ContentFeatures)]) -> Mesh {
    let mut block = block(&[]);
    for &([x, y, z], content, param2) in nodes {
        let node = Node {
            param2,
            ..Node::new(content)
        };
        block.set_node(at(x, y, z), node);
    }
    let lookup = |content: u16| {
        let found = definitions.iter().find(|(id, _)| *id == content);
        found.map(|(_, f)| Arc::new(f.clone()))
    };
    of_blocks(&[(at(0, 0, 0), &block)], lookup, &mut |_| None)
}
