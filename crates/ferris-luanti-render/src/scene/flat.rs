//! What is drawn as flat pictures: plants, torches, signs, rails and fire
//! (`content_mapblock.cpp`).

use ferris_luanti_proto::content::{CONTENT_AIR, CONTENT_IGNORE, DrawType, ParamType2};
use ferris_luanti_proto::content::{ContentFeatures, TileDef};
use ferris_luanti_proto::nodebox::wall_mounted;
use std::sync::Arc;

use super::{Builder, CORNER_UV, Here, Lit, Map};

/// Two of a point's coordinates turned about the third by `degrees`, as
/// Irrlicht's `rotateXZBy`, `rotateXYBy` and `rotateYZBy` turn them.
pub(super) fn turn(point: &mut [f32; 3], first: usize, second: usize, degrees: f32) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (a, b) = (point[first], point[second]);
    point[first] = a * cos - b * sin;
    point[second] = a * sin + b * cos;
}

const X: usize = 0;
const Y: usize = 1;
const Z: usize = 2;

/// An upright picture facing -z, from `bottom` up to `top`.
fn upright(half: f32, bottom: f32, top: f32) -> [[f32; 3]; 4] {
    [
        [-half, top, 0.0],
        [half, top, 0.0],
        [half, bottom, 0.0],
        [-half, bottom, 0.0],
    ]
}

/// Luanti's `PseudoRandom`.
struct Random(i32);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 = (self.0 as u32)
            .wrapping_mul(1_103_515_245)
            .wrapping_add(12345) as i32;
        // signed division, as Luanti keeps for compatibility
        (self.0 / 65536) as u32 % 32768
    }

    /// One of 16 parts of 1.
    fn sixteenth(&mut self) -> f32 {
        (self.next() % 16) as f32 / 16.0
    }
}

impl Builder<'_, '_> {
    /// The two to four pictures of a plant standing at `up` nodes above the
    /// node (`drawPlantlike`).
    fn plant(&mut self, here: &Here, tile: &TileDef, up: i32) {
        let features = &here.features;
        let param2 = here.node.param2;
        // where in its map block, which is what Luanti's randomness uses
        let [x, y, z] = [here.at[X], here.at[Y], here.at[Z]].map(|c| c.rem_euclid(16));
        let y = y + up;
        let mut half = 0.5 * features.visual_scale;
        let (mut style, mut spin, mut height) = (0, 0.0, 1.0);
        let mut offset = [0.0, up as f32, 0.0];
        let mut drop = false;
        match features.param_type_2 {
            ParamType2::Meshoptions => {
                style = param2 & 0x07;
                if param2 & 0x10 != 0 {
                    half *= std::f32::consts::SQRT_2;
                }
                if param2 & 0x08 != 0 {
                    let mut random = Random(x << 8 | z | y << 16);
                    offset[X] = random.sixteenth() * 0.29 - 0.145;
                    offset[Z] = random.sixteenth() * 0.29 - 0.145;
                }
                drop = param2 & 0x20 != 0;
            }
            ParamType2::Degrotate => spin = 1.5 * f32::from(param2 % 240),
            ParamType2::ColoredDegrotate => spin = 15.0 * f32::from((param2 & 0x1f) % 24),
            ParamType2::Leveled => height = f32::from(param2) / 16.0,
            _ => {}
        }
        let wall = wall_mounted(features, here.node);
        if features.draw_type == DrawType::PlantlikeRooted {
            match wall {
                0 => offset[Y] += 2.0,
                2..=5 => {
                    offset[X] -= 1.0;
                    offset[Y] += 1.0;
                }
                _ => {}
            }
        }
        // each picture's turn, and how far it stands off the middle: all of
        // it, or only its top
        let pictures: &[(f32, f32, bool)] = match style {
            0 => &[(46.0, 0.0, false), (-44.0, 0.0, false)],
            1 => &[(91.0, 0.0, false), (1.0, 0.0, false)],
            2 => &[(121.0, 0.0, false), (241.0, 0.0, false), (1.0, 0.0, false)],
            3 => &[
                (1.0, 0.25, false),
                (91.0, 0.25, false),
                (181.0, 0.25, false),
                (271.0, 0.25, false),
            ],
            4 => &[
                (1.0, -0.5, true),
                (91.0, -0.5, true),
                (181.0, -0.5, true),
                (271.0, -0.5, true),
            ],
            _ => &[],
        };
        let uv = CORNER_UV.map(|[u, v]| [u, v * height]);
        for (number, &(angle, aside, top_only)) in pictures.iter().enumerate() {
            let mut corners = upright(half, -0.5, -0.5 + 2.0 * half * height);
            if drop {
                let seed = number as i32 | x << 16 | z << 8 | y << 24;
                offset[Y] = -Random(seed).sixteenth() * 0.125;
            }
            for corner in corners.iter_mut().take(if top_only { 2 } else { 4 }) {
                corner[Z] += aside;
            }
            for corner in &mut corners {
                turn(corner, X, Z, angle + spin);
                for axis in 0..3 {
                    corner[axis] += offset[axis];
                }
                match wall {
                    0 => {
                        turn(corner, Y, Z, 180.0);
                        turn(corner, X, Z, 180.0);
                    }
                    2 => turn(corner, X, Y, 90.0),
                    3 => {
                        turn(corner, X, Y, -90.0);
                        turn(corner, Y, Z, 180.0);
                    }
                    4 => {
                        turn(corner, Y, Z, -90.0);
                        turn(corner, X, Y, 90.0);
                    }
                    5 => {
                        turn(corner, Y, Z, 90.0);
                        turn(corner, X, Y, 90.0);
                    }
                    _ => {}
                }
            }
            let lit = Lit::Flat { up: up as i8 };
            self.face(here, tile, tile.backface_culling, corners, uv, lit);
        }
    }

    pub(super) fn plantlike(&mut self, here: &Here) {
        self.plant(here, &here.features.tiles[0], 0);
    }

    /// The plant of a rooted node; the node itself is drawn as a cube.
    pub(super) fn rooted(&mut self, here: &Here) {
        self.plant(here, &here.features.special_tiles[0], 1);
    }

    pub(super) fn torch(&mut self, here: &Here) {
        let wall = wall_mounted(&here.features, here.node);
        let tile = match wall {
            1 | 7 => 0,
            0 | 6 => 1,
            _ => 2,
        };
        let half = 0.5 * here.features.visual_scale;
        let mut corners = upright(half, -half, half);
        for corner in &mut corners {
            match wall {
                0 | 6 => corner[Y] += 0.5 - half,
                1 | 7 => corner[Y] += half - 0.5,
                _ => corner[X] += 0.5 - half,
            }
            let angle = match wall {
                0 | 7 => -45.0,
                1 | 6 => 45.0,
                3 => 180.0,
                4 => 90.0,
                5 => -90.0,
                _ => 0.0,
            };
            turn(corner, X, Z, angle);
        }
        let tile = &here.features.tiles[tile];
        self.face(here, tile, false, corners, CORNER_UV, Lit::Flat { up: 0 });
    }

    pub(super) fn sign(&mut self, here: &Here) {
        let wall = wall_mounted(&here.features, here.node);
        let half = 0.5 * here.features.visual_scale;
        let off = 0.5 - 1.0 / 16.0;
        // on the wall at +x
        let mut corners = [
            [off, half, half],
            [off, half, -half],
            [off, -half, -half],
            [off, -half, half],
        ];
        for corner in &mut corners {
            match wall {
                0 => turn(corner, X, Y, 90.0),
                1 => turn(corner, X, Y, -90.0),
                3 => turn(corner, X, Z, 180.0),
                4 => turn(corner, X, Z, 90.0),
                5 => turn(corner, X, Z, -90.0),
                6 => {
                    turn(corner, X, Y, 90.0);
                    turn(corner, X, Z, 90.0);
                }
                7 => {
                    turn(corner, X, Y, -90.0);
                    turn(corner, X, Z, -90.0);
                }
                _ => {}
            }
        }
        self.face(
            here,
            &here.features.tiles[0],
            false,
            corners,
            CORNER_UV,
            Lit::Flat { up: 0 },
        );
    }

    pub(super) fn fire(&mut self, here: &Here, map: &Map<'_>) {
        // what there is to burn on: +z, +y, +x, -z, -y, -x
        let around = [
            [0, 0, 1],
            [0, 1, 0],
            [1, 0, 0],
            [0, 0, -1],
            [0, -1, 0],
            [-1, 0, 0],
        ]
        .map(|toward| {
            map.node(here.next(toward)).is_some_and(|next| {
                !matches!(next.content, CONTENT_IGNORE | CONTENT_AIR)
                    && next.content != here.node.content
            })
        });
        let [back, above, right, front, below, left] = around;
        let basic = below || around == [false; 6];
        let half = 0.5 * here.features.visual_scale;
        let tile = &here.features.tiles[0];
        let mut sheet = |angle: f32, lean: f32, aside: f32, up: f32| {
            let mut corners = upright(half, -0.5, -0.5 + 2.0 * half);
            for corner in &mut corners {
                turn(corner, Y, Z, lean);
                corner[Z] += aside;
                turn(corner, X, Z, angle);
                corner[Y] += up;
            }
            self.face(
                here,
                tile,
                tile.backface_culling,
                corners,
                CORNER_UV,
                Lit::Flat { up: 0 },
            );
        };
        for (angle, burns) in [(0.0, back), (90.0, left), (180.0, front), (270.0, right)] {
            if basic || burns {
                sheet(angle, -10.0, 0.4, 0.0);
            } else if above {
                sheet(angle, 70.0, 0.47, 0.484);
            }
        }
        if basic {
            sheet(45.0, 0.0, 0.0, 0.0);
            sheet(-45.0, 0.0, 0.0, 0.0);
        }
    }

    pub(super) fn rail(
        &mut self,
        here: &Here,
        map: &Map<'_>,
        definition: &mut impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
    ) {
        const GROUP: &str = "connect_to_raillike";
        let group = here.features.groups.get(GROUP).copied().unwrap_or(0);
        let mut same = |toward: [i8; 3]| {
            map.node(here.next(toward)).is_some_and(|next| {
                next.content == here.node.content
                    || definition(next.content).is_some_and(|f| {
                        f.draw_type == DrawType::Raillike
                            && f.groups.get(GROUP).copied().unwrap_or(0) == group
                    })
            })
        };
        // which of +z, -z, -x, +x have a rail, level, above or below
        let mut joined = 0;
        let mut climbs = None;
        let ways: [([i8; 2], f32); 4] = [
            ([0, 1], 0.0),
            ([0, -1], 180.0),
            ([-1, 0], 90.0),
            ([1, 0], -90.0),
        ];
        for (way, ([x, z], slope)) in ways.into_iter().enumerate() {
            let above = same([x, 1, z]);
            if above {
                climbs = Some(slope);
            }
            if above || same([x, 0, z]) || same([x, -1, z]) {
                joined |= 1 << way;
            }
        }
        /// For each set of ways joined, the tile (straight, curved, junction,
        /// crossing) and its turn.
        const KINDS: [(usize, f32); 16] = [
            (0, 0.0),
            (0, 0.0),
            (0, 0.0),
            (0, 0.0),
            (0, 90.0),
            (1, 180.0),
            (1, 270.0),
            (2, 180.0),
            (0, 90.0),
            (1, 90.0),
            (1, 0.0),
            (2, 0.0),
            (0, 90.0),
            (2, 90.0),
            (2, 270.0),
            (3, 0.0),
        ];
        let (tile, angle) = climbs.map_or(KINDS[joined], |slope| (0, slope));
        let off = 1.0 / 64.0;
        let high = if climbs.is_some() { 0.5 } else { -0.5 };
        let mut corners = [
            [-0.5, high + off, 0.5],
            [0.5, high + off, 0.5],
            [0.5, -0.5 + off, -0.5],
            [-0.5, -0.5 + off, -0.5],
        ];
        for corner in &mut corners {
            turn(corner, X, Z, angle);
        }
        self.face(
            here,
            &here.features.tiles[tile],
            false,
            corners,
            CORNER_UV,
            Lit::Flat { up: 0 },
        );
    }
}

#[cfg(test)]
mod tests {
    use ferris_luanti_proto::content::{ContentFeatures, DrawType, ParamType2};

    use crate::scene::Mesh;
    use crate::scene::testing::{bounds, corners, faces, mesh, near, shaped, stone};
    use crate::scene::tests::STONE;

    const SHAPE: u16 = 10;

    fn flat(draw_type: DrawType, change: impl FnOnce(&mut ContentFeatures)) -> ContentFeatures {
        shaped("flat", draw_type, |f| {
            for tile in &mut f.tiles {
                tile.backface_culling = false;
            }
            change(f);
        })
    }

    /// The mesh of the shape at 5, 5, 5 and anything else.
    fn drawn(shape: ContentFeatures, param2: u8, others: &[([i16; 3], u16)]) -> Mesh {
        let mut nodes = vec![([5, 5, 5], SHAPE, param2)];
        nodes.extend(others.iter().map(|&(p, content)| (p, content, 0)));
        mesh(&nodes, &[(STONE, stone()), (SHAPE, shape)])
    }

    #[test]
    fn a_plant_is_two_crossed_pictures_of_the_first_tile() {
        let mesh = drawn(flat(DrawType::Plantlike, |_| {}), 0, &[]);
        assert_eq!(mesh.faces.len(), 2);
        assert_eq!(faces(&mesh, "flat_top").count(), 2);
        assert!(mesh.faces.iter().all(|f| !f.backface_culling));
        let (low, high) = bounds(&mesh, "flat");
        assert_eq!((low[1], high[1]), (4.5, 5.5));
        // turned 46 and -44 degrees, half a node to each side
        let reach = 0.5 * 44f32.to_radians().cos();
        assert!((high[0] - 5.0 - reach).abs() < 0.001, "{high:?}");
        assert_eq!(
            mesh.faces[0].corners.map(|c| c.uv),
            [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]
        );
    }

    #[test]
    fn meshoptions_choose_the_pattern_and_size() {
        let plant = || {
            flat(DrawType::Plantlike, |f| {
                f.param_type_2 = ParamType2::Meshoptions;
            })
        };
        for (style, quads) in [(0, 2), (1, 2), (2, 3), (3, 4), (4, 4)] {
            assert_eq!(drawn(plant(), style, &[]).faces.len(), quads, "{style}");
        }
        let (low, high) = bounds(&drawn(plant(), 0x10, &[]), "flat");
        assert_eq!(low[1], 4.5);
        assert!((high[1] - (4.5 + std::f32::consts::SQRT_2)).abs() < 0.001);
    }

    #[test]
    fn meshoptions_can_move_a_plant_about_as_luanti_does() {
        let plant = flat(DrawType::Plantlike, |f| {
            f.param_type_2 = ParamType2::Meshoptions;
        });
        // to the side by 0x08, and each picture down by 0x20; the values are
        // what Luanti's generator gives for the node 5, 5, 5 of its block
        let mesh = drawn(plant, 0x08 | 0x20, &[]);
        let middle = |face: usize, a: usize| {
            let corners = corners(&mesh.faces[face]);
            corners.iter().map(|c| c[a]).sum::<f32>() / 4.0
        };
        assert!(near(
            [middle(0, 0), middle(0, 1), middle(0, 2)],
            [5.018_125, 5.0 - 0.078_125, 5.054_375]
        ));
        assert!((middle(1, 1) - 5.0).abs() < 0.001);
    }

    #[test]
    fn a_leveled_plant_is_as_tall_as_param2_says_and_repeats() {
        let plant = flat(DrawType::Plantlike, |f| {
            f.param_type_2 = ParamType2::Leveled
        });
        let mesh = drawn(plant, 32, &[]);
        assert_eq!(bounds(&mesh, "flat").1[1], 6.5);
        assert_eq!(mesh.faces[0].corners[2].uv, [1.0, 2.0]);
    }

    #[test]
    fn degrotate_turns_a_plant() {
        let plant = flat(DrawType::Plantlike, |f| {
            f.param_type_2 = ParamType2::Degrotate
        });
        // 60 steps of a degree and a half
        let mesh = drawn(plant, 60, &[]);
        let reach = 0.5 * 46f32.to_radians().cos();
        assert!((bounds(&mesh, "flat").1[0] - 5.0 - reach).abs() < 0.02);
        assert!(corners(&mesh.faces[0])[0][0] > 5.0);
    }

    #[test]
    fn a_rooted_plant_is_a_cube_with_the_special_tile_above() {
        let rooted = flat(DrawType::PlantlikeRooted, |f| {
            f.special_tiles[0].name = "kelp.png".to_string();
        });
        let mesh = drawn(rooted, 0, &[]);
        assert_eq!(faces(&mesh, "flat").count(), 6);
        assert_eq!(faces(&mesh, "kelp").count(), 2);
        let (low, high) = bounds(&mesh, "kelp");
        assert_eq!((low[1], high[1]), (5.5, 6.5));
    }

    #[test]
    fn a_rooted_plants_base_hides_a_cubes_side() {
        let rooted = flat(DrawType::PlantlikeRooted, |_| {});
        let mesh = drawn(rooted, 0, &[([6, 5, 5], STONE)]);
        assert_eq!(faces(&mesh, "stone").count(), 5);
        assert_eq!(faces(&mesh, "flat").count(), 5);
    }

    #[test]
    fn a_torch_stands_or_hangs_or_leans_on_a_wall() {
        let torch = || {
            flat(DrawType::Torchlike, |f| {
                f.param_type_2 = ParamType2::Wallmounted;
                f.visual_scale = 0.5;
            })
        };
        for (wall, tile) in [(1, "flat_top"), (0, "flat_bottom"), (2, "flat_east")] {
            let mesh = drawn(torch(), wall, &[]);
            assert_eq!(mesh.faces.len(), 1, "{wall}");
            assert_eq!(faces(&mesh, tile).count(), 1, "{wall}");
        }
        assert_eq!(bounds(&drawn(torch(), 1, &[]), "flat").0[1], 4.5);
        assert_eq!(bounds(&drawn(torch(), 0, &[]), "flat").1[1], 5.5);
        // on the walls at +x, -x, +z and -z
        for (wall, axis, end) in [(2, 0, 5.5), (3, 0, 4.5), (4, 2, 5.5), (5, 2, 4.5)] {
            let (low, high) = bounds(&drawn(torch(), wall, &[]), "flat");
            let touches = if end > 5.0 { high[axis] } else { low[axis] };
            assert!((touches - end).abs() < 0.001, "{wall}: {low:?} {high:?}");
        }
    }

    #[test]
    fn a_sign_lies_just_off_its_wall() {
        let sign = || {
            flat(DrawType::Signlike, |f| {
                f.param_type_2 = ParamType2::Wallmounted;
            })
        };
        let off = 0.5 - 1.0 / 16.0;
        for (wall, axis, at) in [
            (0, 1, 5.0 + off),
            (1, 1, 5.0 - off),
            (2, 0, 5.0 + off),
            (3, 0, 5.0 - off),
            (4, 2, 5.0 + off),
            (5, 2, 5.0 - off),
        ] {
            let (low, high) = bounds(&drawn(sign(), wall, &[]), "flat");
            assert!((low[axis] - at).abs() < 0.001, "{wall}: {low:?}");
            assert!((high[axis] - at).abs() < 0.001, "{wall}: {high:?}");
        }
    }

    #[test]
    fn fire_burns_on_what_is_around_it() {
        let fire = || flat(DrawType::Firelike, |_| {});
        // on its own, or on the floor: all round and crossed in the middle
        assert_eq!(drawn(fire(), 0, &[]).faces.len(), 6);
        let floor = drawn(fire(), 0, &[([5, 4, 5], STONE)]);
        assert_eq!(faces(&floor, "flat").count(), 6);
        // under a ceiling: flames lie against it
        let ceiling = drawn(fire(), 0, &[([5, 6, 5], STONE)]);
        assert_eq!(faces(&ceiling, "flat").count(), 4);
        assert!(bounds(&ceiling, "flat").0[1] > 5.0);
        // on one wall: one sheet leans against it
        let wall = drawn(fire(), 0, &[([5, 5, 6], STONE)]);
        assert_eq!(faces(&wall, "flat").count(), 1);
        assert!(bounds(&wall, "flat").0[2] > 5.0);
    }

    #[test]
    fn a_rail_takes_its_shape_from_the_rails_around_it() {
        let rail = || {
            flat(DrawType::Raillike, |f| {
                f.groups.insert("connect_to_raillike".to_string(), 1);
            })
        };
        let alone = drawn(rail(), 0, &[]);
        assert_eq!(faces(&alone, "flat_top").count(), 1);
        let (low, high) = bounds(&alone, "flat");
        assert_eq!((low[1], high[1]), (4.515_625, 4.515_625));
        // two at right angles make a curve, three a junction, four a crossing
        let (east, north) = (([6, 5, 5], SHAPE), ([5, 5, 6], SHAPE));
        let (west, south) = (([4, 5, 5], SHAPE), ([5, 5, 4], SHAPE));
        for (others, tile) in [
            (vec![east, north], "flat_bottom"),
            (vec![east, north, west], "flat_east"),
            (vec![east, north, west, south], "flat_west"),
        ] {
            let mesh = drawn(rail(), 0, &others);
            let here = mesh.faces.iter().find(|f| {
                let c = corners(f);
                let middle = |a: usize| c.iter().map(|p| p[a]).sum::<f32>() / 4.0;
                near([middle(0), 0.0, middle(2)], [5.0, 0.0, 5.0])
            });
            let name = here.map(|f| mesh.textures[f.texture].name.clone());
            assert_eq!(name, Some(format!("{tile}.png")));
        }
    }

    #[test]
    fn a_rail_climbs_to_one_above() {
        let rail = flat(DrawType::Raillike, |_| {});
        let mesh = drawn(rail, 0, &[([6, 6, 5], SHAPE)]);
        let slope = mesh
            .faces
            .iter()
            .map(corners)
            .find(|c| c.iter().any(|p| p[1] > 5.0) && c.iter().any(|p| p[1] < 5.0))
            .unwrap_or_default();
        // high at the +x end
        assert!(
            slope.iter().all(|p| (p[1] > 5.0) == (p[0] > 5.0)),
            "{slope:?}"
        );
    }
}
