//! Node boxes, leaves and glass.

use std::sync::Arc;

use ferris_luanti_proto::content::{
    Aabb, AlphaMode, ContentFeatures, DrawType, ParamType2, TileDef,
};
use ferris_luanti_proto::map::Node;
use ferris_luanti_proto::nodebox;
use ferris_luanti_proto::wire::V3f;

use super::{Builder, CORNER_UV, Here, Lit, Map, SIDES, turned};

/// The corners of one side of a box, from the node's middle.
fn side_of(shape: &Aabb, corners: &[[i8; 3]; 4]) -> [[f32; 3]; 4] {
    let (min, max) = (shape.min, shape.max);
    let (min, max) = ([min.x, min.y, min.z], [max.x, max.y, max.z]);
    corners.map(|c| std::array::from_fn(|a| if c[a] < 0 { min[a] } else { max[a] }))
}

/// Where in their textures a box's sides are, so that they show the part of a
/// full cube's that they cover (`generateCuboidTextureCoords`).
fn box_uv(shape: &Aabb, side: usize) -> [[f32; 2]; 4] {
    let [x1, y1, z1] = [shape.min.x, shape.min.y, shape.min.z].map(|v| v + 0.5);
    let [x2, y2, z2] = [shape.max.x, shape.max.y, shape.max.z].map(|v| v + 0.5);
    let [u1, v1, u2, v2] = match side {
        0 => [x1, 1.0 - z2, x2, 1.0 - z1],
        1 => [x1, z1, x2, z2],
        2 => [z1, 1.0 - y2, z2, 1.0 - y1],
        3 => [1.0 - z2, 1.0 - y2, 1.0 - z1, 1.0 - y1],
        4 => [1.0 - x2, 1.0 - y2, 1.0 - x1, 1.0 - y1],
        _ => [x1, 1.0 - y2, x2, 1.0 - y1],
    };
    [[u1, v1], [u2, v1], [u2, v2], [u1, v2]]
}

/// Which sides of a box need not be drawn, a bit each in the order of the
/// tiles: those that touch a solid cube, and in an opaque node those toward
/// more of the same where the box reaches both ways across (`getNodeBoxMask`).
fn hidden_sides(shape: &Aabb, opaque: bool, solid: u8, same: u8) -> u8 {
    let (min, max) = (shape.min, shape.max);
    let ends = [(max.y, min.y), (max.x, min.x), (max.z, min.z)];
    if ends.iter().any(|&(high, low)| high > 0.5 || low < -0.5) {
        return 0;
    }
    let (mut touching, mut across) = (0u8, 0u8);
    for (axis, &(high, low)) in ends.iter().enumerate() {
        let bits = u8::from(high == 0.5) | u8::from(low == -0.5) << 1;
        touching |= bits << (axis * 2);
        if opaque && bits == 3 {
            across |= 3 << (axis * 2);
        }
    }
    (touching & solid) | (across & same)
}

impl Builder<'_, '_> {
    /// A node drawn from its node box.
    pub(super) fn node_box(
        &mut self,
        here: &Here,
        map: &Map<'_>,
        definition: &mut impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
    ) {
        let features = &here.features;
        let turns_with_param2 = matches!(
            features.param_type_2,
            ParamType2::Facedir
                | ParamType2::ColoredFacedir
                | ParamType2::FourDir
                | ParamType2::ColoredFourDir
                | ParamType2::Wallmounted
                | ParamType2::ColoredWallmounted
        );
        let leveled = features.param_type_2 == ParamType2::Leveled;
        let (mut solid, mut same) = (0u8, 0u8);
        for (side, (toward, _)) in SIDES.iter().enumerate() {
            let Some(next) = map.node(here.next(*toward)) else {
                continue;
            };
            if next.content == here.node.content
                && (!turns_with_param2 || next.param2 == here.node.param2)
                && (!leveled || here.node.param2 <= next.param2)
            {
                same |= 1 << side;
            }
            if definition(next.content).is_some_and(|f| f.draw_type == DrawType::Normal) {
                solid |= 1 << side;
            }
        }
        let joined = nodebox::connected_neighbors(features, here.node, |d| {
            let node: Node = map.node(here.next([d.x as i8, d.y as i8, d.z as i8]))?;
            let features = definition(node.content)?;
            Some((node, features.as_ref().clone()))
        });
        let opaque = features.alpha == AlphaMode::Opaque;
        let scale = features.visual_scale;
        for shape in nodebox::boxes(&features.node_box, features, here.node, joined) {
            let hidden = hidden_sides(&shape, opaque, solid, same);
            for (side, (_, corners)) in SIDES.iter().enumerate() {
                if hidden & (1 << side) != 0 {
                    continue;
                }
                let (tile, quarters) = here.turns()[side];
                let corners = side_of(&shape, corners).map(|c| c.map(|v| v * scale));
                let uv = box_uv(&shape, side).map(|uv| turned(uv, quarters));
                self.quad(here, tile, corners, uv, Lit::Box { side, scale });
            }
        }
    }

    /// Leaves: a cube with all its sides.
    pub(super) fn all_faces(&mut self, here: &Here) {
        for (side, (_, corners)) in SIDES.iter().enumerate() {
            let (tile, quarters) = here.turns()[side];
            let corners = corners.map(|c| c.map(|v| f32::from(v) * 0.5));
            self.quad(
                here,
                tile,
                corners,
                CORNER_UV.map(|uv| turned(uv, quarters)),
                Lit::Box { side, scale: 1.0 },
            );
        }
    }

    /// Glass: the first tile on every side that is not against more of the
    /// same.
    pub(super) fn glass(&mut self, here: &Here, map: &Map<'_>) {
        for (side, (toward, corners)) in SIDES.iter().enumerate() {
            let next = map.node(here.next(*toward));
            if next.is_some_and(|next| next.content == here.node.content) {
                continue;
            }
            let corners = corners.map(|c| c.map(|v| f32::from(v) * 0.5));
            self.quad(here, 0, corners, CORNER_UV, Lit::Pane(side));
        }
    }

    /// A box of one tile all round, given where in it each side is (as the two
    /// opposite corners) and the quarter turns of it.
    fn cuboid(
        &mut self,
        here: &Here,
        tile: &TileDef,
        shape: &Aabb,
        uv: &[[f32; 4]; 6],
        quarters: u8,
    ) {
        for (side, (_, corners)) in SIDES.iter().enumerate() {
            let [u1, v1, u2, v2] = uv[side];
            let uv = [[u1, v1], [u2, v1], [u2, v2], [u1, v2]].map(|uv| turned(uv, quarters));
            let corners = side_of(shape, corners);
            let lit = Lit::Box { side, scale: 1.0 };
            self.face(here, tile, tile.backface_culling, corners, uv, lit);
        }
    }

    /// A box whose sides show the part of a cube's that they cover.
    fn fitted(&mut self, here: &Here, tile: &TileDef, shape: &Aabb) {
        let uv = std::array::from_fn(|side| {
            let [[u1, v1], _, [u2, v2], _] = box_uv(shape, side);
            [u1, v1, u2, v2]
        });
        self.cuboid(here, tile, shape, &uv, 0);
    }

    /// Glass with a frame round each stretch of it
    /// (`drawGlasslikeFramedNode`).
    pub(super) fn framed_glass(&mut self, here: &Here, map: &Map<'_>) {
        const A: f32 = 0.5;
        const B: f32 = 0.438;
        const G: f32 = 0.47;
        let features = &here.features;
        let tank = features.param_type_2 == ParamType2::GlasslikeLiquidLevel;
        let param2 = if tank { here.node.param2 } else { 0 };
        let (merge_sideways, merge_upward) = (param2 & 128 == 0, param2 & 64 == 0);
        // which of the 6 neighbors and the 12 across an edge are the same
        // glass, merging
        let same: [bool; 18] = std::array::from_fn(|i| {
            let toward = NEIGHBORS[i];
            let upright = toward[0] == 0 && toward[2] == 0;
            let wanted = match (merge_sideways, merge_upward) {
                (true, true) => true,
                (false, true) => i < 6 && upright,
                (true, false) => toward[1] == 0,
                (false, false) => false,
            };
            wanted
                && map
                    .node(here.next(toward))
                    .is_some_and(|next| next.content == here.node.content)
        });
        let turns = here.turns();
        let frame = &features.tiles[turns[0].0];
        for (corners, [one, other, across]) in &EDGES {
            let hidden = if same[*across] {
                same[*one] && same[*other]
            } else {
                same[*one] != same[*other]
            };
            if hidden {
                continue;
            }
            let at = |c: i8| match c {
                -2 => -A,
                -1 => -B,
                1 => B,
                _ => A,
            };
            let [x1, y1, z1, x2, y2, z2] = corners.map(at);
            self.fitted(here, frame, &aabb([x1, y1, z1], [x2, y2, z2]));
        }
        let pane = &features.tiles[turns[1].0];
        for (i, toward) in NEIGHBORS.iter().take(6).enumerate() {
            if same[i] {
                continue;
            }
            let Some(side) = SIDES.iter().position(|(way, _)| way == toward) else {
                continue;
            };
            let corners = SIDES[side].1.map(|c| {
                std::array::from_fn(|a| {
                    let depth = if toward[a] == 0 { A } else { G };
                    f32::from(c[a]) * depth
                })
            });
            self.face(
                here,
                pane,
                pane.backface_culling,
                corners,
                CORNER_UV,
                Lit::Pane(side),
            );
        }
        let level = param2 & 63;
        if level > 0 {
            let reach = |i: usize| if same[i] { G } else { B };
            let top = (f32::from(level) / 63.0) * 2.0 - 1.0;
            let liquid = aabb(
                [-reach(5), -reach(4), -reach(3)],
                [reach(2), reach(1) * top, reach(0)],
            );
            self.fitted(here, &features.special_tiles[0], &liquid);
        }
    }

    /// A post, with two rails to a fence post at +x and at +z
    /// (`drawFencelikeNode`).
    pub(super) fn fence(
        &mut self,
        here: &Here,
        map: &Map<'_>,
        definition: &mut impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
    ) {
        const POST: f32 = 0.125;
        const BAR: f32 = 0.0625;
        const LENGTH: f32 = 0.5 - POST;
        let tile = &here.features.tiles[0];
        let post = aabb([-POST, -0.5, -POST], [POST, 0.5, POST]);
        // the wood runs along the post
        self.cuboid(here, tile, &post, &POST_UV, 1);
        for along in [0, 2] {
            let mut toward = [0i8; 3];
            toward[along] = 1;
            let joined = map.node(here.next(toward)).is_some_and(|next| {
                definition(next.content).is_some_and(|f| f.draw_type == DrawType::Fencelike)
            });
            if !joined {
                continue;
            }
            for height in [0.25, -0.25] {
                let mut min = [-BAR, height - BAR, -BAR];
                let mut max = [BAR, height + BAR, BAR];
                (min[along], max[along]) = (0.5 - LENGTH, 0.5 + LENGTH);
                let uv = if along == 0 { &RAIL_X_UV } else { &RAIL_Z_UV };
                self.cuboid(here, tile, &aabb(min, max), uv, 0);
            }
        }
    }
}

fn aabb(min: [f32; 3], max: [f32; 3]) -> Aabb {
    let v = |[x, y, z]: [f32; 3]| V3f { x, y, z };
    Aabb {
        min: v(min),
        max: v(max),
    }
}

/// The 6 neighbors and the 12 across an edge, in Luanti's order
/// (`g_26dirs`).
const NEIGHBORS: [[i8; 3]; 18] = [
    [0, 0, 1],
    [0, 1, 0],
    [1, 0, 0],
    [0, 0, -1],
    [0, -1, 0],
    [-1, 0, 0],
    [-1, 1, 0],
    [1, 1, 0],
    [0, 1, 1],
    [0, 1, -1],
    [-1, 0, 1],
    [1, 0, 1],
    [-1, 0, -1],
    [1, 0, -1],
    [-1, -1, 0],
    [1, -1, 0],
    [0, -1, 1],
    [0, -1, -1],
];

/// The twelve edges of a framed glass: each box's two corners (2 is the
/// node's outside and 1 the frame's inside), then the two neighbors beside the
/// edge and the one across it.
const EDGES: [([i8; 6], [usize; 3]); 12] = [
    ([1, 1, -2, 2, 2, 2], [1, 2, 7]),
    ([-2, 1, -2, -1, 2, 2], [1, 5, 6]),
    ([1, -2, -2, 2, -1, 2], [4, 2, 15]),
    ([-2, -2, -2, -1, -1, 2], [4, 5, 14]),
    ([1, -2, 1, 2, 2, 2], [2, 0, 11]),
    ([1, -2, -2, 2, 2, -1], [2, 3, 13]),
    ([-2, -2, 1, -1, 2, 2], [5, 0, 10]),
    ([-2, -2, -2, -1, 2, -1], [5, 3, 12]),
    ([-2, 1, 1, 2, 2, 2], [0, 1, 8]),
    ([-2, -2, 1, 2, -1, 2], [0, 4, 16]),
    ([-2, -2, -2, 2, -1, -1], [3, 4, 17]),
    ([-2, 1, -2, 2, 2, -1], [3, 1, 9]),
];

const POST_UV: [[f32; 4]; 6] = [
    [0.375, 0.375, 0.625, 0.625],
    [0.375, 0.375, 0.625, 0.625],
    [0.0, 0.0, 0.25, 1.0],
    [0.25, 0.0, 0.5, 1.0],
    [0.5, 0.0, 0.75, 1.0],
    [0.75, 0.0, 1.0, 1.0],
];

const RAIL_X_UV: [[f32; 4]; 6] = [
    [0.0, 0.125, 1.0, 0.25],
    [0.0, 0.25, 1.0, 0.375],
    [0.375, 0.375, 0.5, 0.5],
    [0.625, 0.625, 0.75, 0.75],
    [0.0, 0.5, 1.0, 0.625],
    [0.0, 0.875, 1.0, 1.0],
];

const RAIL_Z_UV: [[f32; 4]; 6] = [
    [0.1875, 0.0625, 0.3125, 0.3125],
    [0.25, 0.0625, 0.375, 0.3125],
    [0.0, 0.5625, 1.0, 0.6875],
    [0.0, 0.375, 1.0, 0.5],
    [0.375, 0.375, 0.5, 0.5],
    [0.625, 0.625, 0.75, 0.75],
];

#[cfg(test)]
mod tests {
    use ferris_luanti_proto::content::{
        Aabb, ConnectedBoxes, ContentFeatures, DrawType, NodeBox, ParamType2,
    };
    use ferris_luanti_proto::wire::V3f;

    use crate::scene::Mesh;
    use crate::scene::testing::{bounds, corners, faces, mesh, near, shaped, stone};
    use crate::scene::tests::STONE;

    const SHAPE: u16 = 10;

    fn boxed(min: [f32; 3], max: [f32; 3]) -> Aabb {
        let v = |[x, y, z]: [f32; 3]| V3f { x, y, z };
        Aabb {
            min: v(min),
            max: v(max),
        }
    }

    /// The lower half of a node.
    fn slab() -> ContentFeatures {
        shaped("slab", DrawType::Nodebox, |f| {
            f.node_box = NodeBox::Fixed(vec![boxed([-0.5, -0.5, -0.5], [0.5, 0.0, 0.5])]);
        })
    }

    /// A mesh of `nodes`, each with its content and param2, where `SHAPE` is
    /// defined as given.
    fn drawn(shape: ContentFeatures, nodes: &[([i16; 3], u16, u8)]) -> Mesh {
        mesh(nodes, &[(STONE, stone()), (SHAPE, shape)])
    }

    #[test]
    fn a_node_box_is_drawn_in_its_shape() {
        let mesh = drawn(slab(), &[([5, 5, 5], SHAPE, 0)]);
        assert_eq!(mesh.faces.len(), 6);
        assert_eq!(bounds(&mesh, "slab"), ([4.5, 4.5, 4.5], [5.5, 5.0, 5.5]));
    }

    #[test]
    fn a_boxs_texture_is_the_part_of_a_cubes_that_it_covers() {
        let mesh = drawn(slab(), &[([5, 5, 5], SHAPE, 0)]);
        let side = faces(&mesh, "slab_south").next().map(|f| f.corners);
        let uv = side.map(|corners| corners.map(|c| c.uv));
        assert_eq!(uv, Some([[0.0, 0.5], [1.0, 0.5], [1.0, 1.0], [0.0, 1.0]]));
    }

    #[test]
    fn facedir_turns_the_box_and_its_textures() {
        let half = shaped("half", DrawType::Nodebox, |f| {
            f.param_type_2 = ParamType2::Facedir;
            f.node_box = NodeBox::Fixed(vec![boxed([-0.5, -0.5, 0.0], [0.5, 0.5, 0.5])]);
        });
        let mesh = drawn(half, &[([5, 5, 5], SHAPE, 1)]);
        assert_eq!(bounds(&mesh, "half"), ([5.0, 4.5, 4.5], [5.5, 5.5, 5.5]));
        // the east side of a turned node shows the north tile
        assert_eq!(bounds(&mesh, "half_north").0[0], 5.5);
    }

    #[test]
    fn a_side_against_a_cube_is_left_out_if_it_touches_it() {
        let mesh = drawn(slab(), &[([5, 5, 5], SHAPE, 0), ([5, 4, 5], STONE, 0)]);
        assert_eq!(faces(&mesh, "slab").count(), 5);
        assert_eq!(faces(&mesh, "slab_bottom").count(), 0);
        // the cube is whole: a slab does not hide it
        assert_eq!(faces(&mesh, "stone").count(), 6);
        // a cube above does not touch a slab
        let mesh = drawn(slab(), &[([5, 5, 5], SHAPE, 0), ([5, 6, 5], STONE, 0)]);
        assert_eq!(faces(&mesh, "slab").count(), 6);
    }

    #[test]
    fn sides_between_two_that_fill_the_way_across_are_left_out() {
        let pair = [([5, 5, 5], SHAPE, 0), ([6, 5, 5], SHAPE, 0)];
        assert_eq!(drawn(slab(), &pair).faces.len(), 10);
    }

    #[test]
    fn connected_boxes_reach_toward_what_they_connect_to() {
        let fence = || {
            shaped("fence", DrawType::Nodebox, |f| {
                f.connects_to_ids = vec![STONE];
                f.node_box = NodeBox::Connected(Box::new(ConnectedBoxes {
                    fixed: vec![boxed([-0.1, -0.5, -0.1], [0.1, 0.5, 0.1])],
                    connect_right: vec![boxed([0.1, 0.0, -0.1], [0.5, 0.2, 0.1])],
                    ..ConnectedBoxes::default()
                }));
            })
        };
        let alone = drawn(fence(), &[([5, 5, 5], SHAPE, 0)]);
        assert_eq!(faces(&alone, "fence").count(), 6);
        let joined = drawn(fence(), &[([5, 5, 5], SHAPE, 0), ([6, 5, 5], STONE, 0)]);
        // the arm's end is against the stone
        assert_eq!(faces(&joined, "fence").count(), 11);
        assert_eq!(bounds(&joined, "fence").1[0], 5.5);
    }

    #[test]
    fn the_visual_scale_grows_a_box_about_its_middle() {
        let mut big = slab();
        big.visual_scale = 2.0;
        let mesh = drawn(big, &[([5, 5, 5], SHAPE, 0)]);
        assert_eq!(bounds(&mesh, "slab"), ([4.0, 4.0, 4.0], [6.0, 5.0, 6.0]));
    }

    #[test]
    fn leaves_show_every_side_of_every_node() {
        for draw_type in [DrawType::Allfaces, DrawType::AllfacesOptional] {
            let leaves = shaped("leaves", draw_type, |_| {});
            let pair = [([5, 5, 5], SHAPE, 0), ([6, 5, 5], SHAPE, 0)];
            assert_eq!(drawn(leaves, &pair).faces.len(), 12);
        }
    }

    #[test]
    fn glass_leaves_out_only_the_sides_against_more_of_itself() {
        for draw_type in [DrawType::Glasslike, DrawType::GlasslikeFramedOptional] {
            let glass = || shaped("glass", draw_type, |_| {});
            let pair = [([5, 5, 5], SHAPE, 0), ([6, 5, 5], SHAPE, 0)];
            assert_eq!(drawn(glass(), &pair).faces.len(), 10);
            let mesh = drawn(glass(), &[([5, 5, 5], SHAPE, 0), ([6, 5, 5], STONE, 0)]);
            assert_eq!(faces(&mesh, "glass").count(), 6);
            // every side shows the first tile
            assert_eq!(faces(&mesh, "glass_top").count(), 6);
        }
    }

    #[test]
    fn a_leveled_box_is_as_high_as_param2_says() {
        let snow = shaped("snow", DrawType::Nodebox, |f| {
            f.param_type_2 = ParamType2::Leveled;
            f.node_box = NodeBox::Leveled(vec![boxed([-0.5, -0.5, -0.5], [0.5, 0.5, 0.5])]);
            f.leveled_max = 127;
        });
        let mesh = drawn(snow, &[([5, 5, 5], SHAPE, 16)]);
        assert_eq!(bounds(&mesh, "snow").1[1], 4.75);
        assert_eq!(mesh.textures.len(), 6);
    }

    fn framed() -> ContentFeatures {
        shaped("framed", DrawType::GlasslikeFramed, |f| {
            f.special_tiles[0].name = "water.png".to_string();
        })
    }

    #[test]
    fn framed_glass_has_a_frame_of_the_first_tile_and_panes_of_the_second() {
        let mesh = drawn(framed(), &[([5, 5, 5], SHAPE, 0)]);
        // twelve edges, each a box
        assert_eq!(faces(&mesh, "framed_top").count(), 72);
        assert_eq!(faces(&mesh, "framed_bottom").count(), 6);
        assert_eq!(bounds(&mesh, "framed_top"), ([4.5; 3], [5.5; 3]));
        // the panes are just inside the node
        let (low, high) = bounds(&mesh, "framed_bottom");
        assert!(near(low, [4.5; 3]) && near(high, [5.5; 3]));
        assert!(faces(&mesh, "framed_bottom").all(|face| (0..3).any(|a| {
            corners(face)
                .iter()
                .all(|c| ((c[a] - 5.0).abs() - 0.47).abs() < 0.001)
        })));
    }

    #[test]
    fn framed_glass_side_by_side_shares_one_frame() {
        let pair = [([5, 5, 5], SHAPE, 0), ([6, 5, 5], SHAPE, 0)];
        let mesh = drawn(framed(), &pair);
        assert_eq!(faces(&mesh, "framed_top").count(), 2 * 8 * 6);
        assert_eq!(faces(&mesh, "framed_bottom").count(), 10);
    }

    #[test]
    fn a_glass_tank_shows_its_liquid_up_to_the_level() {
        let mut tank = framed();
        tank.param_type_2 = ParamType2::GlasslikeLiquidLevel;
        let mesh = drawn(tank.clone(), &[([5, 5, 5], SHAPE, 0)]);
        assert_eq!(faces(&mesh, "water").count(), 0);
        let full = drawn(tank.clone(), &[([5, 5, 5], SHAPE, 63)]);
        assert_eq!(faces(&full, "water").count(), 6);
        assert!((bounds(&full, "water").1[1] - 5.438).abs() < 0.001);
        // the bits above 63 are whether it merges sideways and upward
        let pair = [([5, 5, 5], SHAPE, 128 + 64), ([6, 5, 5], SHAPE, 128 + 64)];
        assert_eq!(faces(&drawn(tank, &pair), "framed_bottom").count(), 12);
    }

    #[test]
    fn a_fence_is_a_post_with_rails_to_the_next_one() {
        let fence = || shaped("fence", DrawType::Fencelike, |_| {});
        let alone = drawn(fence(), &[([5, 5, 5], SHAPE, 0)]);
        assert_eq!(alone.faces.len(), 6);
        assert_eq!(
            bounds(&alone, "fence"),
            ([4.875, 4.5, 4.875], [5.125, 5.5, 5.125])
        );
        // every side of it shows the first tile
        assert_eq!(faces(&alone, "fence_top").count(), 6);
        for next in [[6, 5, 5], [5, 5, 6]] {
            let pair = [([5, 5, 5], SHAPE, 0), (next, SHAPE, 0)];
            // two posts, and two rails from one to the other
            assert_eq!(drawn(fence(), &pair).faces.len(), 24);
        }
    }
}
