//! Node boxes, leaves and glass.

use std::sync::Arc;

use ferris_luanti_proto::content::{Aabb, AlphaMode, ContentFeatures, DrawType, ParamType2};
use ferris_luanti_proto::map::Node;
use ferris_luanti_proto::nodebox;

use super::{Builder, CORNER_UV, Here, Map, SIDES, turned};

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

impl Builder {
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
                self.quad(here, tile, corners, uv);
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
            );
        }
    }

    /// Glass: the first tile on every side that is not against more of the
    /// same.
    pub(super) fn glass(&mut self, here: &Here, map: &Map<'_>) {
        for (toward, corners) in &SIDES {
            let next = map.node(here.next(*toward));
            if next.is_some_and(|next| next.content == here.node.content) {
                continue;
            }
            let corners = corners.map(|c| c.map(|v| f32::from(v) * 0.5));
            self.quad(here, 0, corners, CORNER_UV);
        }
    }
}

#[cfg(test)]
mod tests {
    use ferris_luanti_proto::content::{
        Aabb, ConnectedBoxes, ContentFeatures, DrawType, NodeBox, ParamType2,
    };
    use ferris_luanti_proto::wire::V3f;

    use crate::scene::testing::{mesh, shaped, stone};
    use crate::scene::tests::STONE;
    use crate::scene::{Face, Mesh};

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

    /// The least and greatest of each coordinate over faces showing a texture
    /// that begins with `name`.
    fn bounds(mesh: &Mesh, name: &str) -> ([f32; 3], [f32; 3]) {
        let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
        for face in faces(mesh, name) {
            for c in face.corners {
                let p = [c.position.x, c.position.y, c.position.z];
                for a in 0..3 {
                    low[a] = low[a].min(p[a]);
                    high[a] = high[a].max(p[a]);
                }
            }
        }
        (low, high)
    }

    fn faces<'a>(mesh: &'a Mesh, name: &'a str) -> impl Iterator<Item = &'a Face> {
        mesh.faces
            .iter()
            .filter(move |f| mesh.textures[f.texture].name.starts_with(name))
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
}
