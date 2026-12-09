//! Maps and definitions for the tests of the scene.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use ferris_luanti_proto::content::{CONTENT_AIR, ContentFeatures, DrawType};
use ferris_luanti_proto::map::{MapBlock, Node};

use super::tests::{STONE, at, definition};
use super::{Face, Light, Mesh, of_blocks};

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
    lit(nodes, definitions, 0, Light::Full)
}

/// The same, with air of this `param1`, lit as told.
pub(crate) fn lit(
    nodes: &[([i16; 3], u16, u8)],
    definitions: &[(u16, ContentFeatures)],
    param1: u8,
    light: Light,
) -> Mesh {
    let mut block = MapBlock::filled(Node {
        param1,
        ..Node::new(CONTENT_AIR)
    });
    for &([x, y, z], content, param2) in nodes {
        let node = Node {
            param1,
            param2,
            ..Node::new(content)
        };
        block.set_node(at(x, y, z), node);
    }
    let lookup = |content: u16| {
        let found = definitions.iter().find(|(id, _)| *id == content);
        found.map(|(_, f)| Arc::new(f.clone()))
    };
    of_blocks(&[(at(0, 0, 0), &block)], lookup, &mut |_| None, light)
}

/// The faces showing a texture that begins with `name`.
pub(crate) fn faces<'a>(mesh: &'a Mesh, name: &'a str) -> impl Iterator<Item = &'a Face> {
    mesh.faces
        .iter()
        .filter(move |f| mesh.textures[f.texture].name.starts_with(name))
}

/// A face's corners as plain triples.
pub(crate) fn corners(face: &Face) -> [[f32; 3]; 4] {
    face.corners
        .map(|c| [c.position.x, c.position.y, c.position.z])
}

/// The least and greatest of each coordinate over the faces showing a texture
/// that begins with `name`.
pub(crate) fn bounds(mesh: &Mesh, name: &str) -> ([f32; 3], [f32; 3]) {
    let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in faces(mesh, name).flat_map(corners) {
        for a in 0..3 {
            low[a] = low[a].min(p[a]);
            high[a] = high[a].max(p[a]);
        }
    }
    (low, high)
}

/// Whether two triples are the same, give or take rounding.
pub(crate) fn near(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < 0.001)
}
