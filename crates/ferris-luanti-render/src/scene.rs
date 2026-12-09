//! The faces there are to draw, worked out from map blocks.

use std::collections::HashMap;
use std::sync::Arc;

use ferris_luanti_proto::content::{CONTENT_AIR, CONTENT_IGNORE, ContentFeatures, DrawType};
use ferris_luanti_proto::map::MapBlock;
use ferris_luanti_proto::wire::{V3f, V3s16};

use crate::canvas::Vertex;

/// A flat four-cornered piece of the world.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    /// The corners, clockwise from the texture's top left as seen from the
    /// front.
    pub corners: [Vertex; 4],
    /// Which of [`Mesh::textures`] it shows.
    pub texture: usize,
    /// Whether it cannot be seen from behind.
    pub backface_culling: bool,
}

/// Faces and the textures they show.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    /// Texture names, as the node definitions have them.
    pub textures: Vec<String>,
    /// The faces.
    pub faces: Vec<Face>,
}

/// The six sides of a node in the order of its tiles: +y, -y, +x, -x, +z, -z.
/// For each, where the neighbor is, and the corners as half steps from the
/// node's middle, clockwise from the texture's top left (`setupCuboidVertices`
/// in Luanti's `content_mapblock.cpp`).
const SIDES: [([i8; 3], [[i8; 3]; 4]); 6] = [
    ([0, 1, 0], [[-1, 1, 1], [1, 1, 1], [1, 1, -1], [-1, 1, -1]]),
    (
        [0, -1, 0],
        [[-1, -1, -1], [1, -1, -1], [1, -1, 1], [-1, -1, 1]],
    ),
    ([1, 0, 0], [[1, 1, -1], [1, 1, 1], [1, -1, 1], [1, -1, -1]]),
    (
        [-1, 0, 0],
        [[-1, 1, 1], [-1, 1, -1], [-1, -1, -1], [-1, -1, 1]],
    ),
    ([0, 0, 1], [[1, 1, 1], [-1, 1, 1], [-1, -1, 1], [1, -1, 1]]),
    (
        [0, 0, -1],
        [[-1, 1, -1], [1, 1, -1], [1, -1, -1], [-1, -1, -1]],
    ),
];

/// Where in its texture each of a side's corners is.
const CORNER_UV: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

/// The faces of the nodes in `blocks`, each block with its block position.
/// `definition` gives the definition of a content id.
///
/// A cube's side is left out where it cannot be seen: against another cube or
/// the same node, and against a block that is not in `blocks`.
pub fn of_blocks(
    blocks: &[(V3s16, &MapBlock)],
    mut definition: impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
) -> Mesh {
    let by_position: HashMap<V3s16, &MapBlock> = blocks.iter().copied().collect();
    let node = |p: [i32; 3]| {
        let [x, y, z] = p.map(|c| i16::try_from(c.div_euclid(16)));
        let block = by_position.get(&V3s16 {
            x: x.ok()?,
            y: y.ok()?,
            z: z.ok()?,
        })?;
        let [x, y, z] = p.map(|c| c.rem_euclid(16) as usize);
        block.nodes().get(x + y * 16 + z * 256).copied()
    };
    let mut mesh = Mesh::default();
    let mut textures: HashMap<String, usize> = HashMap::new();
    for &(position, block) in blocks {
        for (index, here) in block.nodes().iter().enumerate() {
            if matches!(here.content, CONTENT_AIR | CONTENT_IGNORE) {
                continue;
            }
            let Some(features) = definition(here.content) else {
                continue;
            };
            if features.draw_type != DrawType::Normal {
                continue;
            }
            let p = [
                i32::from(position.x) * 16 + (index % 16) as i32,
                i32::from(position.y) * 16 + (index / 16 % 16) as i32,
                i32::from(position.z) * 16 + (index / 256) as i32,
            ];
            for (side, (toward, corners)) in SIDES.iter().enumerate() {
                let next = std::array::from_fn(|i| p[i] + i32::from(toward[i]));
                let Some(next) = node(next) else {
                    continue;
                };
                let hidden = next.content == here.content
                    || next.content == CONTENT_IGNORE
                    || (next.content != CONTENT_AIR
                        && definition(next.content)
                            .is_some_and(|f| f.draw_type == DrawType::Normal));
                if hidden {
                    continue;
                }
                let tile = &features.tiles[side];
                let texture = *textures.entry(tile.name.clone()).or_insert_with(|| {
                    mesh.textures.push(tile.name.clone());
                    mesh.textures.len() - 1
                });
                let corners = std::array::from_fn(|i| {
                    let [x, y, z] =
                        std::array::from_fn(|a| p[a] as f32 + f32::from(corners[i][a]) * 0.5);
                    Vertex {
                        position: V3f { x, y, z },
                        uv: CORNER_UV[i],
                        color: [1.0; 3],
                    }
                });
                mesh.faces.push(Face {
                    corners,
                    texture,
                    backface_culling: tile.backface_culling,
                });
            }
        }
    }
    mesh
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used)]

    use ferris_luanti_proto::map::Node;

    use super::*;

    pub(crate) const STONE: u16 = 1;
    pub(crate) const DIRT: u16 = 2;
    pub(crate) const EMPTY: u16 = 3;

    /// Stone and dirt are cubes whose tiles are named after the node and the
    /// side; "empty" draws nothing.
    pub(crate) fn definition(content: u16) -> Option<Arc<ContentFeatures>> {
        let (name, draw_type) = match content {
            STONE => ("stone", DrawType::Normal),
            DIRT => ("dirt", DrawType::Normal),
            EMPTY => ("empty", DrawType::Airlike),
            // as a session answers for an id without a definition
            _ => return Some(Arc::new(ContentFeatures::unknown())),
        };
        let mut f = ContentFeatures {
            name: name.to_string(),
            draw_type,
            ..ContentFeatures::default()
        };
        let sides = ["top", "bottom", "east", "west", "north", "south"];
        for (tile, side) in f.tiles.iter_mut().zip(sides) {
            tile.name = format!("{name}_{side}.png");
        }
        Some(Arc::new(f))
    }

    pub(crate) fn at(x: i16, y: i16, z: i16) -> V3s16 {
        V3s16 { x, y, z }
    }

    /// A block of air with `nodes` in it.
    pub(crate) fn block(nodes: &[(V3s16, u16)]) -> MapBlock {
        let mut block = MapBlock::filled(Node::new(CONTENT_AIR));
        for &(p, content) in nodes {
            block.set_node(p, Node::new(content));
        }
        block
    }

    fn faces(nodes: &[(V3s16, u16)]) -> usize {
        let block = block(nodes);
        of_blocks(&[(at(0, 0, 0), &block)], definition).faces.len()
    }

    #[test]
    fn a_node_alone_has_six_faces() {
        assert_eq!(faces(&[(at(5, 5, 5), STONE)]), 6);
        assert_eq!(faces(&[]), 0);
    }

    #[test]
    fn faces_between_cubes_are_left_out() {
        for neighbor in [STONE, DIRT] {
            assert_eq!(faces(&[(at(5, 5, 5), STONE), (at(6, 5, 5), neighbor)]), 10);
        }
    }

    #[test]
    fn a_face_next_to_what_is_not_a_cube_is_kept() {
        assert_eq!(faces(&[(at(5, 5, 5), STONE), (at(6, 5, 5), EMPTY)]), 6);
    }

    #[test]
    fn an_undefined_node_is_drawn_as_unknown() {
        let block = block(&[(at(5, 5, 5), 999)]);
        let mesh = of_blocks(&[(at(0, 0, 0), &block)], definition);
        assert_eq!(mesh.textures, ["unknown_node.png"]);
        assert_eq!(mesh.faces.len(), 6);
    }

    #[test]
    fn a_face_toward_an_unreceived_block_is_left_out() {
        // as in Luanti, where what has not arrived is "ignore"
        assert_eq!(faces(&[(at(0, 5, 5), STONE)]), 5);
        assert_eq!(faces(&[(at(0, 0, 0), STONE)]), 3);
    }

    #[test]
    fn neighbors_are_found_across_blocks() {
        let (west, east) = (
            block(&[(at(15, 5, 5), STONE)]),
            block(&[(at(0, 5, 5), DIRT)]),
        );
        let blocks = [(at(0, 0, 0), &west), (at(1, 0, 0), &east)];
        assert_eq!(of_blocks(&blocks, definition).faces.len(), 10);
    }

    #[test]
    fn a_face_is_where_its_node_is() {
        // node 2 of block -1 along x is at x = -14
        let block = block(&[(at(2, 5, 7), STONE)]);
        let mesh = of_blocks(&[(at(-1, 0, 0), &block)], definition);
        for face in &mesh.faces {
            for corner in face.corners {
                let p = corner.position;
                assert_eq!(
                    [(p.x + 14.0).abs(), (p.y - 5.0).abs(), (p.z - 7.0).abs()],
                    [0.5; 3]
                );
            }
        }
    }
}
