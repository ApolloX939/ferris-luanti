//! The shape of a node: the boxes its definition gives it, turned the way it
//! faces and joined to its neighbors (`transformNodeBox` and
//! `MapNode::getNeighbors` in `mapnode.cpp`).

use crate::content::{Aabb, ContentFeatures, DrawType, LiquidType, NodeBox, ParamType2};
use crate::map::Node;
use crate::wire::{V3f, V3s16};

/// The face bits of `getNeighbors`: which sides of a connected node box have
/// something to connect to.
pub mod face {
    /// The node above (+y).
    pub const TOP: u8 = 1;
    /// The node below (-y).
    pub const BOTTOM: u8 = 2;
    /// The node in front (-z).
    pub const FRONT: u8 = 4;
    /// The node to the left (-x).
    pub const LEFT: u8 = 8;
    /// The node behind (+z).
    pub const BACK: u8 = 16;
    /// The node to the right (+x).
    pub const RIGHT: u8 = 32;

    /// Each face with the offset of the neighbor it looks at.
    pub const NEIGHBORS: [(u8, (i16, i16, i16)); 6] = [
        (TOP, (0, 1, 0)),
        (BOTTOM, (0, -1, 0)),
        (FRONT, (0, 0, -1)),
        (LEFT, (-1, 0, 0)),
        (BACK, (0, 0, 1)),
        (RIGHT, (1, 0, 0)),
    ];
}

fn is_connected_nodebox(features: &ContentFeatures) -> bool {
    features.draw_type == DrawType::Nodebox && matches!(features.node_box, NodeBox::Connected(_))
}

/// Whether a node has boxes that depend on its neighbors, so its collision
/// boxes need [`connected_neighbors`] (`MapNode::getNeighbors`).
pub fn needs_neighbors(features: &ContentFeatures) -> bool {
    is_connected_nodebox(features)
}

/// Whether a connected node box (`from`, a node with content id `from_id`)
/// connects to the neighbor `to` on one `face`
/// (`NodeDefManager::nodeboxConnects`).
fn connects(
    from: &ContentFeatures,
    from_id: u16,
    to: Node,
    to_features: &ContentFeatures,
    face: u8,
) -> bool {
    if !is_connected_nodebox(from) || !from.connects_to_ids.contains(&to.content) {
        return false;
    }
    if is_connected_nodebox(to_features) {
        // "ignores actually looking if back connection exists"
        return to_features.connects_to_ids.contains(&from_id);
    }
    let sides = to_features.connect_sides;
    if sides == 0 {
        // a regular node: connect no matter what
        return true;
    }
    let turns = matches!(
        to_features.param_type_2,
        ParamType2::Facedir
            | ParamType2::ColoredFacedir
            | ParamType2::FourDir
            | ParamType2::ColoredFourDir
    );
    if turns && face >= face::FRONT {
        // the sides the node declares are for facedir 0: turn them with it
        // (arbitrary facedir axes are not looked at, as in Luanti)
        let table: [u8; 4] = match face {
            face::FRONT => [4, 32, 16, 8],
            face::LEFT => [8, 4, 32, 16],
            face::BACK => [16, 8, 4, 32],
            _ => [32, 16, 8, 4],
        };
        return sides & table[usize::from(to.param2 & 3)] != 0;
    }
    sides & face != 0
}

/// Which sides of a node with a connected node box have something to
/// connect to (`MapNode::getNeighbors`). `neighbor` gives the node and
/// definition at an offset from this one, or `None` where there is nothing
/// known. Zero for any other node.
pub fn connected_neighbors(
    features: &ContentFeatures,
    node: Node,
    mut neighbor: impl FnMut(V3s16) -> Option<(Node, ContentFeatures)>,
) -> u8 {
    if !is_connected_nodebox(features) {
        return 0;
    }
    let mut mask = 0;
    for (bit, (x, y, z)) in face::NEIGHBORS {
        if let Some((n, f)) = neighbor(V3s16 { x, y, z })
            && connects(features, node.content, n, &f, bit)
        {
            mask |= bit;
        }
    }
    mask
}

/// How full a leveled or liquid node is, of 64 for a leveled one
/// (`MapNode::getLevel`).
pub fn level(features: &ContentFeatures, node: Node) -> u8 {
    // LIQUID_LEVEL_MASK, LIQUID_LEVEL_SOURCE and LEVELED_MASK in mapnode.h
    if features.liquid_type == LiquidType::Source {
        return 8;
    }
    if features.param_type_2 == ParamType2::FlowingLiquid
        || features.liquid_type == LiquidType::Flowing
    {
        return node.param2 & 0x07;
    }
    if features.param_type_2 == ParamType2::Leveled {
        let level = node.param2 & 0x7f;
        if level != 0 {
            return level;
        }
    }
    features.leveled.min(features.leveled_max)
}

/// `wallmounted_to_facedir` in `directiontables.cpp`.
const WALLMOUNTED_TO_FACEDIR: [u8; 8] = [20, 0, 17, 15, 8, 6, 21, 1];

/// Which of the 24 ways a node is turned, 0 if its `param2` does not say
/// (`MapNode::getFaceDir` with wallmounted nodes allowed).
pub fn face_dir(features: &ContentFeatures, node: Node) -> u8 {
    match features.param_type_2 {
        ParamType2::Facedir | ParamType2::ColoredFacedir => (node.param2 & 0x1f) % 24,
        ParamType2::FourDir | ParamType2::ColoredFourDir => node.param2 & 3,
        ParamType2::Wallmounted | ParamType2::ColoredWallmounted => {
            WALLMOUNTED_TO_FACEDIR[usize::from(node.param2 & 7)]
        }
        _ => 0,
    }
}

/// Which wall a node is on, 0 to 7 (`MapNode::getWallMounted`).
pub fn wall_mounted(features: &ContentFeatures, node: Node) -> u8 {
    match features.param_type_2 {
        ParamType2::Wallmounted | ParamType2::ColoredWallmounted => node.param2 & 7,
        _ if matches!(
            features.draw_type,
            DrawType::Signlike
                | DrawType::Torchlike
                | DrawType::Plantlike
                | DrawType::PlantlikeRooted
        ) =>
        {
            1
        }
        _ => 0,
    }
}

/// Which plane a rotation turns in.
#[derive(Clone, Copy)]
enum Plane {
    Xz,
    Xy,
    Yz,
}

/// Irrlicht's `rotateXZBy`, `rotateXYBy` and `rotateYZBy`, for multiples of
/// 90 degrees (`vector3d.h`): `(a, b)` goes to `(a cos - b sin, a sin + b cos)`.
/// Note that these turn the other way round to what the names suggest for
/// `rotateXZBy`, which is why facedir 1 is a turn of -90.
fn rotate(v: V3f, plane: Plane, degrees: i32) -> V3f {
    let (cs, sn) = match degrees.rem_euclid(360) {
        0 => (1.0, 0.0),
        90 => (0.0, 1.0),
        180 => (-1.0, 0.0),
        _ => (0.0, -1.0), // 270, which is -90
    };
    let turn = |a: f32, b: f32| (a * cs - b * sn, a * sn + b * cs);
    match plane {
        Plane::Xz => {
            let (x, z) = turn(v.x, v.z);
            V3f { x, y: v.y, z }
        }
        Plane::Xy => {
            let (x, y) = turn(v.x, v.y);
            V3f { x, y, z: v.z }
        }
        Plane::Yz => {
            let (y, z) = turn(v.y, v.z);
            V3f { x: v.x, y, z }
        }
    }
}

/// Turns both corners and puts the smaller one first (`aabb3f::repair`).
fn turned(b: Aabb, plane: Plane, degrees: i32) -> Aabb {
    let (p, q) = (rotate(b.min, plane, degrees), rotate(b.max, plane, degrees));
    Aabb {
        min: V3f {
            x: p.x.min(q.x),
            y: p.y.min(q.y),
            z: p.z.min(q.z),
        },
        max: V3f {
            x: p.x.max(q.x),
            y: p.y.max(q.y),
            z: p.z.max(q.z),
        },
    }
}

/// The boxes of one of a node's shapes (its `node_box`, `selection_box` or
/// `collision_box`), relative to the node's center, in nodes.
///
/// `neighbors` is what [`connected_neighbors`] found, for connected boxes
/// (give 0 for other nodes).
pub fn boxes(shape: &NodeBox, features: &ContentFeatures, node: Node, neighbors: u8) -> Vec<Aabb> {
    match shape {
        NodeBox::Regular => vec![FULL_NODE],
        NodeBox::Fixed(boxes) | NodeBox::Leveled(boxes) => {
            let leveled = matches!(shape, NodeBox::Leveled(_));
            let dir = face_dir(features, node);
            let (axis, turns) = (dir >> 2, i32::from(dir & 3));
            boxes
                .iter()
                .map(|&b| {
                    let mut b = b;
                    if leveled {
                        b.max.y = -0.5 + f32::from(level(features, node)) / 64.0;
                    }
                    b = match turns {
                        1 => turned(b, Plane::Xz, -90),
                        2 => turned(b, Plane::Xz, 180),
                        3 => turned(b, Plane::Xz, 90),
                        _ => turned(b, Plane::Xz, 0),
                    };
                    match axis {
                        1 => turned(b, Plane::Yz, 90),
                        2 => turned(b, Plane::Yz, -90),
                        3 => turned(b, Plane::Xy, -90),
                        4 => turned(b, Plane::Xy, 90),
                        5 => turned(b, Plane::Xy, -180),
                        _ => b,
                    }
                })
                .collect()
        }
        NodeBox::WallMounted { top, bottom, side } => {
            let wall = wall_mounted(features, node);
            vec![match wall {
                0 => *top,
                6 => turned(*top, Plane::Xz, 90),
                1 => *bottom,
                7 => turned(*bottom, Plane::Xz, -90),
                2 => turned(*side, Plane::Xz, 180),
                3 => turned(*side, Plane::Xz, 0),
                4 => turned(*side, Plane::Xz, -90),
                _ => turned(*side, Plane::Xz, 90),
            }]
        }
        NodeBox::Connected(c) => {
            let pick = |bit: u8, connected: &[Aabb], disconnected: &[Aabb]| {
                if neighbors & bit != 0 {
                    connected.to_vec()
                } else {
                    disconnected.to_vec()
                }
            };
            let mut out = c.fixed.clone();
            out.extend(pick(face::TOP, &c.connect_top, &c.disconnected_top));
            out.extend(pick(
                face::BOTTOM,
                &c.connect_bottom,
                &c.disconnected_bottom,
            ));
            out.extend(pick(face::FRONT, &c.connect_front, &c.disconnected_front));
            out.extend(pick(face::LEFT, &c.connect_left, &c.disconnected_left));
            out.extend(pick(face::BACK, &c.connect_back, &c.disconnected_back));
            out.extend(pick(face::RIGHT, &c.connect_right, &c.disconnected_right));
            if neighbors == 0 {
                out.extend(c.disconnected.iter().copied());
            }
            if neighbors < 4 {
                out.extend(c.disconnected_sides.iter().copied());
            }
            out
        }
    }
}

/// A full cube, the shape of most nodes and of everything not known.
pub const FULL_NODE: Aabb = Aabb {
    min: V3f {
        x: -0.5,
        y: -0.5,
        z: -0.5,
    },
    max: V3f {
        x: 0.5,
        y: 0.5,
        z: 0.5,
    },
};
