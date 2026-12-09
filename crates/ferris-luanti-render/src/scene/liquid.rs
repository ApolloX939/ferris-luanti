//! Liquids: still ones as cubes, flowing ones sloping to their level
//! (`content_mapblock.cpp`).

use std::sync::Arc;

use ferris_luanti_proto::content::{CONTENT_AIR, CONTENT_IGNORE, ContentFeatures, DrawType};

use super::{Builder, CORNER_UV, Here, Lit, Map, SIDES, turned};

/// Whether two definitions are the still and flowing forms of one liquid.
fn same_liquid(a: &ContentFeatures, b: &ContentFeatures) -> bool {
    matches!(a.draw_type, DrawType::Liquid | DrawType::FlowingLiquid)
        && matches!(b.draw_type, DrawType::Liquid | DrawType::FlowingLiquid)
        && a.liquid_alternative_source == b.liquid_alternative_source
        && a.liquid_alternative_flowing == b.liquid_alternative_flowing
}

/// Whether nothing can be seen through a node of this kind, so a side against
/// it need not be drawn.
fn blocks_the_view(draw_type: DrawType) -> bool {
    matches!(draw_type, DrawType::Normal | DrawType::PlantlikeRooted)
}

/// One of the nine nodes around a flowing one, level with it.
#[derive(Clone, Copy, Default)]
struct Beside {
    air: bool,
    source: bool,
    flowing: bool,
    /// How high its liquid stands, from the middle of the node.
    level: f32,
    /// Whether the node above it is the same liquid.
    covered: bool,
    blocks: bool,
}

/// How high the surface is at the corner shared by four of them
/// (`getCornerLevel`).
fn corner_level(four: [Beside; 4]) -> f32 {
    if four.iter().any(|n| n.covered || n.source) {
        return 0.5;
    }
    if four.iter().filter(|n| n.air).count() >= 2 {
        return -0.5 + 0.02;
    }
    let levels: Vec<f32> = four.iter().filter(|n| n.flowing).map(|n| n.level).collect();
    if levels.is_empty() {
        return 0.0;
    }
    levels.iter().sum::<f32>() / levels.len() as f32
}

impl Builder<'_, '_> {
    /// A still liquid: a cube, but seen through, and seen from inside.
    pub(super) fn still_liquid(
        &mut self,
        here: &Here,
        map: &Map<'_>,
        definition: &mut impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
    ) {
        for (side, (toward, corners)) in SIDES.iter().enumerate() {
            let Some(next) = map.node(here.next(*toward)) else {
                continue;
            };
            if next.content == here.node.content || next.content == CONTENT_IGNORE {
                continue;
            }
            if next.content != CONTENT_AIR
                && definition(next.content).is_some_and(|f| {
                    blocks_the_view(f.draw_type) || same_liquid(&here.features, &f)
                })
            {
                continue;
            }
            let (tile, quarters) = here.turns()[side];
            let corners = corners.map(|c| c.map(|v| f32::from(v) * 0.5));
            self.quad(
                here,
                tile,
                corners,
                CORNER_UV.map(|uv| turned(uv, quarters)),
                Lit::Liquid(side),
            );
        }
    }

    /// A flowing liquid (`drawLiquidNode`).
    pub(super) fn flowing_liquid(
        &mut self,
        here: &Here,
        map: &Map<'_>,
        definition: &mut impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
    ) {
        let features = &here.features;
        let range = i32::from(features.liquid_range.clamp(1, 8));
        let mut name_of = |content: u16| definition(content).map(|f| (f.name.clone(), f.draw_type));
        let source = &features.liquid_alternative_source;
        let flowing = &features.liquid_alternative_flowing;
        let mut is_this = |toward: [i8; 3]| {
            let node = map.node(here.next(toward))?;
            if matches!(node.content, CONTENT_IGNORE | CONTENT_AIR) {
                return None;
            }
            let (name, draw_type) = name_of(node.content)?;
            Some((node, &name == source, &name == flowing, draw_type))
        };
        // by z, then x, each from -1 to 1
        let around: [[Beside; 3]; 3] = std::array::from_fn(|z| {
            std::array::from_fn(|x| {
                let (x, z) = (x as i8 - 1, z as i8 - 1);
                let mut beside = Beside {
                    level: -0.5,
                    ..Beside::default()
                };
                let Some(node) = map.node(here.next([x, 0, z])) else {
                    return beside;
                };
                if node.content == CONTENT_IGNORE {
                    return beside;
                }
                beside.air = node.content == CONTENT_AIR;
                if let Some((node, source, flows, draw_type)) = is_this([x, 0, z]) {
                    beside.source = source;
                    beside.flowing = flows;
                    beside.blocks = blocks_the_view(draw_type);
                    if source {
                        beside.level = 0.5;
                    } else if flows {
                        let level = (i32::from(node.param2 & 7) - (8 - range)).max(0);
                        beside.level = -0.5 + (level as f32 + 0.5) / range as f32;
                    }
                }
                beside.covered = is_this([x, 1, z]).is_some_and(|(_, s, f, _)| s || f);
                beside
            })
        });
        // the corners by z, then x: 0 is toward -
        let levels: [[f32; 2]; 2] = std::array::from_fn(|k| {
            std::array::from_fn(|i| {
                corner_level([
                    around[k][i],
                    around[k][i + 1],
                    around[k + 1][i],
                    around[k + 1][i + 1],
                ])
            })
        });
        let covered = around[1][1].covered;
        let below = is_this([0, -1, 0]);
        let draw_bottom =
            !below.is_some_and(|(_, s, f, draw_type)| s || f || blocks_the_view(draw_type));
        let (top_tile, side_tile) = (&features.special_tiles[0], &features.special_tiles[1]);

        // each side's way, and its two ends as 0 or 1 along x and z
        let sides: [([i8; 2], [[usize; 2]; 2]); 4] = [
            ([1, 0], [[1, 1], [1, 0]]),
            ([-1, 0], [[0, 0], [0, 1]]),
            ([0, 1], [[0, 1], [1, 1]]),
            ([0, -1], [[1, 0], [0, 0]]),
        ];
        for ([x, z], ends) in sides {
            let next = around[(z + 1) as usize][(x + 1) as usize];
            let same = next.source || next.flowing;
            // none between two of the liquid, unless this one reaches higher
            if (same && (!covered || next.covered)) || next.blocks {
                continue;
            }
            let mut uv = [[0.0; 2]; 4];
            let corners = std::array::from_fn(|j| {
                let (end, bottom) = [(0, true), (1, true), (1, false), (0, false)][j];
                let [x, z] = ends[end];
                let mut v = f32::from(u8::from(bottom));
                let height = if bottom {
                    if same { levels[z][x] } else { -0.5 }
                } else if covered {
                    0.5
                } else {
                    v += 0.5 - levels[z][x];
                    levels[z][x]
                };
                uv[j] = [end as f32, v];
                [x as f32 - 0.5, height, z as f32 - 0.5]
            });
            self.face(
                here,
                side_tile,
                side_tile.backface_culling,
                corners,
                uv,
                Lit::Flat { up: 0 },
            );
        }
        if !covered {
            let corners = [
                [-0.5, levels[1][0], 0.5],
                [0.5, levels[1][1], 0.5],
                [0.5, levels[0][1], -0.5],
                [-0.5, levels[0][0], -0.5],
            ];
            let uv = surface_uv(levels, [here.at[2] as f32, here.at[0] as f32]);
            self.face(
                here,
                top_tile,
                top_tile.backface_culling,
                corners,
                uv,
                Lit::Flat { up: 0 },
            );
        }
        if draw_bottom {
            let corners = SIDES[1].1.map(|c| c.map(|v| f32::from(v) * 0.5));
            self.face(
                here,
                top_tile,
                top_tile.backface_culling,
                corners,
                CORNER_UV,
                Lit::Flat { up: 0 },
            );
        }
    }
}

/// Where the texture of a flowing surface is, turned to run the way the liquid
/// does (`drawLiquidTop`).
fn surface_uv(levels: [[f32; 2]; 2], position: [f32; 2]) -> [[f32; 2]; 4] {
    let toward_z = levels[0][0] + levels[0][1] - (levels[1][0] + levels[1][1]);
    let toward_x = levels[0][0] + levels[1][0] - (levels[0][1] + levels[1][1]);
    let length = toward_x.hypot(toward_z);
    let [cos, sin] = if length > 0.0 {
        [toward_x / length, toward_z / length]
    } else {
        [1.0, 0.0]
    };
    let rotate = |[u, v]: [f32; 2]| [cos * u - sin * v, sin * u + cos * v];
    let shift = rotate(position).map(|v| v - v.floor());
    let mut uv = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]].map(|[u, v]: [f32; 2]| {
        let [u, v] = rotate([u - 0.5, v - 0.5]);
        [u + 0.5 + shift[0], v + 0.5 + shift[1]]
    });
    uv.swap(0, 2);
    uv
}

#[cfg(test)]
mod tests {
    use ferris_luanti_proto::content::{AlphaMode, ContentFeatures, DrawType};

    use crate::scene::Mesh;
    use crate::scene::testing::{bounds, corners, faces, mesh, near, shaped, stone};
    use crate::scene::tests::STONE;

    const SOURCE: u16 = 20;
    const FLOWING: u16 = 21;

    fn liquid(name: &str, draw_type: DrawType) -> ContentFeatures {
        shaped(name, draw_type, |f| {
            f.alpha = AlphaMode::Blend;
            f.liquid_alternative_source = "source".to_string();
            f.liquid_alternative_flowing = "flowing".to_string();
            f.liquid_range = 8;
            f.special_tiles[0].name = "flowtop.png".to_string();
            f.special_tiles[1].name = "flowside.png".to_string();
        })
    }

    fn drawn(range: u8, nodes: &[([i16; 3], u16, u8)]) -> Mesh {
        let mut flowing = liquid("flowing", DrawType::FlowingLiquid);
        flowing.liquid_range = range;
        mesh(
            nodes,
            &[
                (STONE, stone()),
                (SOURCE, liquid("source", DrawType::Liquid)),
                (FLOWING, flowing),
            ],
        )
    }

    /// The flowing node at 5, 5, 5 and the same all round it.
    fn pool(param2: u8) -> Vec<([i16; 3], u16, u8)> {
        let mut nodes = Vec::new();
        for x in 4..7 {
            for z in 4..7 {
                nodes.push(([x, 5, z], FLOWING, param2));
            }
        }
        nodes
    }

    /// The heights of the corners of the surface of the node at 5, 5, 5.
    fn surface(mesh: &Mesh) -> [f32; 4] {
        let top = faces(mesh, "flowtop")
            .map(corners)
            .find(|c| {
                let middle = |a: usize| c.iter().map(|p| p[a]).sum::<f32>() / 4.0;
                near([middle(0), 0.0, middle(2)], [5.0, 0.0, 5.0])
                    && middle(1) > 4.5
                    && middle(1) <= 5.5
            })
            .unwrap_or_default();
        top.map(|corner| corner[1])
    }

    #[test]
    fn a_source_is_a_cube_seen_from_both_sides() {
        let mesh = drawn(8, &[([5, 5, 5], SOURCE, 0)]);
        assert_eq!(faces(&mesh, "source").count(), 6);
        assert!(mesh.faces.iter().all(|f| f.alpha == AlphaMode::Blend));
    }

    #[test]
    fn a_source_has_no_side_against_a_cube_or_its_own_liquid() {
        let mesh = drawn(8, &[([5, 5, 5], SOURCE, 0), ([6, 5, 5], STONE, 0)]);
        assert_eq!(faces(&mesh, "source").count(), 5);
        // the cube is whole behind the water
        assert_eq!(faces(&mesh, "stone").count(), 6);
        // two stills have five sides each; beside a flowing one, five
        for (next, sides) in [(SOURCE, 10), (FLOWING, 5)] {
            let mesh = drawn(8, &[([5, 5, 5], SOURCE, 0), ([6, 5, 5], next, 7)]);
            assert_eq!(faces(&mesh, "source").count(), sides, "{next}");
        }
    }

    #[test]
    fn a_pool_lies_at_its_level() {
        // level 7 of a range of 8
        let mesh = drawn(8, &pool(7));
        assert_eq!(surface(&mesh), [5.4375; 4]);
        // a shorter range counts from the top
        assert_eq!(surface(&drawn(4, &pool(7))), [5.375; 4]);
    }

    #[test]
    fn a_trickle_alone_lies_flat_on_the_ground() {
        let mesh = drawn(8, &[([5, 5, 5], FLOWING, 7)]);
        assert_eq!(surface(&mesh), [5.0 - 0.48; 4]);
        // with its bottom and four sides
        assert_eq!(faces(&mesh, "flowtop").count(), 2);
        assert_eq!(faces(&mesh, "flowside").count(), 4);
        let on_stone = drawn(8, &[([5, 5, 5], FLOWING, 7), ([5, 4, 5], STONE, 0)]);
        assert_eq!(faces(&on_stone, "flowtop").count(), 1);
    }

    #[test]
    fn it_rises_to_a_source_next_to_it() {
        let mut nodes = pool(3);
        nodes.retain(|n| n.0 != [6, 5, 5]);
        nodes.push(([6, 5, 5], SOURCE, 0));
        // the corners go round from -x +z: those at +x are full
        let heights = surface(&drawn(8, &nodes));
        assert_eq!([heights[1], heights[2]], [5.5, 5.5]);
        assert!(heights[0] < 5.0 && heights[3] < 5.0);
    }

    #[test]
    fn under_more_of_it_there_is_no_surface() {
        let mesh = drawn(8, &[([5, 5, 5], FLOWING, 7), ([5, 6, 5], FLOWING, 7)]);
        assert_eq!(surface(&mesh), [0.0; 4]);
        // the lower node's sides reach all the way up
        let lower = faces(&mesh, "flowside")
            .map(corners)
            .filter(|c| c.iter().all(|p| p[1] <= 5.5))
            .map(|c| c.map(|p| p[1]).into_iter().fold(0.0, f32::max))
            .collect::<Vec<_>>();
        assert_eq!(lower, [5.5; 4]);
    }

    #[test]
    fn a_still_surfaces_texture_is_placed_as_luanti_places_it() {
        let mesh = drawn(8, &pool(7));
        let top = faces(&mesh, "flowtop").find(|face| {
            let c = corners(face);
            let middle = |a: usize| c.iter().map(|p| p[a]).sum::<f32>() / 4.0;
            near([middle(0), 0.0, middle(2)], [5.0, 0.0, 5.0]) && middle(1) > 4.5
        });
        let uv = top.map(|face| face.corners.map(|c| c.uv));
        assert_eq!(uv, Some([[1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0]]));
        assert_eq!(bounds(&mesh, "flowtop").1[1], 5.4375);
    }
}
