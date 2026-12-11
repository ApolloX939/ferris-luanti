//! How bright each corner of a face is, as Luanti works it out
//! (`content_mapblock.cpp`, `mapblock_mesh.cpp`, `light.cpp` and the node
//! shader).

use std::collections::HashMap;
use std::sync::Arc;

use ferris_luanti_proto::content::{
    CONTENT_AIR, CONTENT_IGNORE, ContentFeatures, DrawType, ParamType,
};
use ferris_luanti_proto::map::MapBlock;
use ferris_luanti_proto::message::Lighting;
use ferris_luanti_proto::wire::V3s16;

use super::{Map, SIDES};
use crate::image::Rgba;

/// How a scene is lit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Light {
    /// Everything as bright as its texture, whatever the map says. Faces are
    /// still shaded by the way they point, so that shapes can be told apart.
    Full,
    /// As a player sees it: the light stored in the map, dark in caves and at
    /// night.
    Server {
        /// How bright sunlight is, from 0 to 1000
        /// (`Session::day_night_ratio`).
        day_night_ratio: u16,
        /// What the server set for the view (`Session::lighting`).
        lighting: Lighting,
    },
}

/// The color of the sunlight at a day/night ratio (`get_sunlight_color`).
fn sunlight_color(ratio: u16) -> [f32; 3] {
    let ratio = f32::from(ratio) / 1000.0;
    [ratio - 0.04, ratio - 0.04, 0.98 * ratio + 0.078]
}

impl Light {
    /// A plain color for the sky behind a scene lit this way: Luanti's daytime
    /// horizon, darkened as the sunlight is. A sky set by the server is not
    /// followed.
    pub fn sky(self) -> Rgba {
        const DAY: [u8; 3] = [144, 211, 246];
        let falls = match self {
            Self::Full => [1.0; 3],
            Self::Server {
                day_night_ratio, ..
            } => sunlight_color(day_night_ratio),
        };
        let [r, g, b] =
            std::array::from_fn(|c| (f32::from(DAY[c]) * falls[c]).round().clamp(0.0, 255.0) as u8);
        [r, g, b, 255]
    }
}

/// Day and night light at a point, each from 0 to 255.
type Pair = [u8; 2];

/// What lighting needs to know of a kind of node.
#[derive(Clone, Copy)]
pub(super) struct Kind {
    /// Whether `param1` holds its light.
    holds: bool,
    /// Whether it is a solid cube.
    solid: bool,
    /// Whether light passes through it.
    passes: bool,
    source: u8,
}

impl Kind {
    fn of(features: &ContentFeatures) -> Self {
        Self {
            holds: features.param_type == ParamType::Light,
            solid: matches!(
                features.draw_type,
                DrawType::Normal | DrawType::PlantlikeRooted
            ),
            passes: features.light_propagates,
            source: features.light_source,
        }
    }
}

struct Server {
    ratio: u16,
    /// The brightness of each of the map's 16 light levels.
    levels: [u8; 16],
    /// The power the darkening of corners is raised to.
    corner_power: f32,
}

/// How a face of a node is lit (`content_mapblock.cpp`).
#[derive(Clone, Copy)]
pub(super) enum Lit {
    /// The side of a cube with this number, lit from the nodes before it.
    Side(usize),
    /// A side of a still liquid, lit from the nodes around its own.
    Liquid(usize),
    /// A side of a box in the node, lit from the node's corners; what faces
    /// up keeps any direct sunlight. The box is shown `scale` times its size.
    Box { side: usize, scale: f32 },
    /// A pane of glass: lit from the node's corners, shaded as a side.
    Pane(usize),
    /// A picture standing in the node `up` above, lit from its corners and
    /// not shaded.
    Flat { up: i8 },
    /// A piece of a model, lit as a box is but by the way each of its
    /// corners faces.
    Model { normals: [[f32; 3]; 4] },
}

impl Lit {
    /// The way a corner faces, if it is shaded for it.
    fn normal(self, corner: usize) -> Option<[f32; 3]> {
        match self {
            Self::Side(side) | Self::Liquid(side) | Self::Pane(side) => {
                Some(SIDES[side].0.map(f32::from))
            }
            Self::Box { side, .. } => Some(SIDES[side].0.map(f32::from)),
            Self::Model { normals } => Some(normals[corner]),
            Self::Flat { .. } => None,
        }
    }

    /// Whether the face may be split along either diagonal.
    pub(super) fn picks_diagonal(self) -> bool {
        matches!(self, Self::Side(_) | Self::Liquid(_) | Self::Box { .. })
    }
}

/// The light at the eight corners of a node, where x is bit 4 of the number,
/// y bit 2 and z bit 1.
#[derive(Clone, Copy)]
struct Frame {
    light: [Pair; 8],
    /// Whether there is direct sunlight on the upright edge through a corner.
    sunlit: [bool; 8],
}

impl Frame {
    /// The light at a point given from the node's middle, with `boost` of any
    /// direct sunlight (`blendLight`).
    fn at(&self, point: [f32; 3], boost: f32) -> Pair {
        // a little beyond the node, as far as Luanti lets it reach
        let [x, y, z] = point.map(|c| (c + 0.5).clamp(-1.0, 2.0));
        let (mut day, mut night) = (0.0, 0.0);
        for k in 0..8 {
            let along = |bit: usize, t: f32| if k & bit != 0 { t } else { 1.0 - t };
            let weight = along(4, x) * along(2, y) * along(1, z);
            let plain = f32::from(self.light[k][0]);
            let sun = if self.sunlit[k] { 255.0 } else { plain };
            day += weight * ((1.0 - boost) * plain + boost * sun);
            night += weight * f32::from(self.light[k][1]);
        }
        [day, night].map(|v| v.round().clamp(0.0, 255.0) as u8)
    }
}

/// Works out the colors of the corners of faces.
pub(super) struct Lighter {
    server: Option<Server>,
    kinds: HashMap<u16, Kind>,
    /// The node whose corners were last worked out, and what they were.
    frame: Option<([i32; 3], Frame)>,
    /// Whether faces are darkened for the way they point.
    shades: bool,
}

/// The brightness Luanti's client gives each light level unless the server
/// says otherwise (`set_light_curve` with the default settings).
fn light_curve() -> [u8; 16] {
    let mut levels = [0u8; 16];
    for i in 1..15 {
        let x = i as f32 / 15.0;
        let boost = 0.2 * (-0.5 * ((x - 0.5) / 0.2).powi(2)).exp();
        let brightness = ((-0.5 * x + 1.5) * x) * x + boost;
        let level = (255.0 * brightness).clamp(0.0, 255.0) as u8;
        // each level is brighter than the one before
        levels[i] = level.max(levels[i - 1].min(254) + 1);
    }
    levels[15] = 255;
    levels
}

/// How much a face is darkened for the way it points (`applyFacesShading`).
pub(super) fn shading([x, y, z]: [f32; 3]) -> f32 {
    let (x2, y2, z2) = (x * x, y * y, z * z);
    if y < 0.0 {
        0.670_820 * x2 + 0.447_213 * y2 + 0.836_660 * z2
    } else if x2 > 1e-3 || z2 > 1e-3 {
        0.670_820 * x2 + y2 + 0.836_660 * z2
    } else {
        1.0
    }
}

impl Lighter {
    pub(super) fn new(
        light: Light,
        blocks: &[(V3s16, &MapBlock)],
        definition: &mut impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
    ) -> Self {
        let mut kinds = HashMap::from([(CONTENT_AIR, Kind::of(&ContentFeatures::air()))]);
        for node in blocks.iter().flat_map(|(_, block)| block.nodes()) {
            if node.content != CONTENT_IGNORE
                && !kinds.contains_key(&node.content)
                && let Some(features) = definition(node.content)
            {
                kinds.insert(node.content, Kind::of(&features));
            }
        }
        let server = match light {
            Light::Full => None,
            Light::Server {
                day_night_ratio,
                lighting,
            } => {
                let gamma = lighting.ambient_occlusion_gamma;
                Some(Server {
                    ratio: day_night_ratio,
                    levels: lighting.light_curve.unwrap_or_else(light_curve),
                    corner_power: if gamma == 0.0 { 0.0 } else { 1.0 / gamma },
                })
            }
        };
        Self {
            server,
            kinds,
            frame: None,
            shades: true,
        }
    }

    /// Adds the kinds it knows to those in `kept`, and takes on those.
    pub(super) fn learn(&mut self, kept: &mut HashMap<u16, Kind>) {
        kept.extend(self.kinds.drain());
        self.kinds.clone_from(kept);
    }

    /// Gives faces nothing but their tile's color, for a node that will be lit
    /// as the object it is.
    pub(super) fn unshaded() -> Self {
        Self {
            server: None,
            kinds: HashMap::new(),
            frame: None,
            shades: false,
        }
    }

    /// The light at the corner of node `p` toward `corner`, from the eight
    /// nodes that meet there (`getSmoothLightCorner`).
    fn corner(
        server: &Server,
        kinds: &HashMap<u16, Kind>,
        map: &Map<'_>,
        p: [i32; 3],
        corner: [i8; 3],
    ) -> Pair {
        // the node itself, the three beside it, the three across an edge and
        // the one across the corner
        const USED: [[i32; 3]; 8] = [
            [0, 0, 0],
            [1, 0, 0],
            [0, 1, 0],
            [0, 0, 1],
            [1, 1, 0],
            [1, 0, 1],
            [0, 1, 1],
            [1, 1, 1],
        ];
        let decode = |level: u8| u32::from(server.levels[usize::from(level.min(15))]);
        let (mut shut, mut counted, mut source) = (0u32, 0u32, 0u8);
        let (mut day, mut night, mut sunlit) = (0u32, 0u32, false);
        // adds the node numbered `i`; whether light gets past it
        let mut add = |i: usize, obstructed: bool, shut: &mut u32| {
            if obstructed {
                *shut += 1;
                return false;
            }
            let at = std::array::from_fn(|a| p[a] + USED[i][a] * i32::from(corner[a]));
            let found = map.node(at).and_then(|n| Some((n, kinds.get(&n.content)?)));
            let Some((node, kind)) = found else {
                return true;
            };
            source = source.max(kind.source);
            if kind.holds && !kind.solid {
                let by_day = kind.source.max(node.param1 & 0x0f);
                sunlit |= by_day == 15;
                day += decode(by_day);
                night += decode(kind.source.max(node.param1 >> 4));
                counted += 1;
            } else {
                *shut += 1;
            }
            kind.passes
        };
        add(0, false, &mut shut);
        let [one, two, three] = [1, 2, 3].map(|i| !add(i, false, &mut shut));
        let edges = [one && two, one && three, two && three];
        let mut behind = true;
        for (k, &obstructed) in edges.iter().enumerate() {
            if add(k + 4, obstructed, &mut shut) {
                behind = false;
            }
        }
        if add(7, behind, &mut shut) {
            // light wraps round the nodes
            shut = shut.saturating_sub(3);
            for (k, &obstructed) in edges.iter().enumerate() {
                add(k + 4, !obstructed, &mut shut);
            }
        }
        let mut light = [day, night].map(|sum| sum.checked_div(counted).unwrap_or(0));
        if sunlit {
            light[0] = 255;
        }
        // brighter around light sources, whose corners are not darkened
        let glow = decode(source);
        let darkening: f32 = match shut {
            0..=4 => 1.0,
            5 => 0.75,
            6 => 0.5,
            _ => 0.25,
        };
        let darkening = darkening.powf(server.corner_power);
        light.map(|value| {
            if glow >= value {
                glow as u8
            } else {
                (value as f32 * darkening).round() as u8
            }
        })
    }

    /// The light of each corner of a face of the node at `at`, if the map's
    /// light is used. `points` are the corners from the node's middle.
    pub(super) fn corners(
        &mut self,
        map: &Map<'_>,
        at: [i32; 3],
        lit: Lit,
        points: &[[f32; 3]; 4],
    ) -> Option<[Pair; 4]> {
        let server = self.server.as_ref()?;
        let kinds = &self.kinds;
        // the node whose corners light a face inside it, and how high it is
        let up = match lit {
            Lit::Side(side) | Lit::Liquid(side) => {
                let (toward, corners) = SIDES[side];
                let before = matches!(lit, Lit::Side(_));
                return Some(corners.map(|vertex| {
                    if before {
                        let p = std::array::from_fn(|a| at[a] + i32::from(toward[a]));
                        let corner = std::array::from_fn(|a| vertex[a] - 2 * toward[a]);
                        Self::corner(server, kinds, map, p, corner)
                    } else {
                        Self::corner(server, kinds, map, at, vertex)
                    }
                }));
            }
            Lit::Flat { up } => up,
            Lit::Box { .. } | Lit::Pane(_) | Lit::Model { .. } => 0,
        };
        let node = [at[0], at[1] + i32::from(up), at[2]];
        let frame = match self.frame {
            Some((last, frame)) if last == node => frame,
            _ => {
                let light: [Pair; 8] = std::array::from_fn(|k| {
                    let corner = [4, 2, 1].map(|bit| if k & bit != 0 { 1 } else { -1 });
                    Self::corner(server, kinds, map, node, corner)
                });
                // direct sunlight at a corner reaches the one below or above
                let sunlit = std::array::from_fn(|k| light[k][0] == 255 || light[k ^ 2][0] == 255);
                let frame = Frame { light, sunlit };
                self.frame = Some((node, frame));
                frame
            }
        };
        Some(std::array::from_fn(|i| {
            let [x, y, z] = points[i];
            let boost = |normal: [f32; 3]| normal[1].max(0.0);
            match lit {
                Lit::Box { side, scale } => {
                    let up = boost(SIDES[side].0.map(f32::from));
                    frame.at([x, y, z].map(|c| c / scale), up)
                }
                Lit::Model { normals } => frame.at([x, y, z], boost(normals[i])),
                _ => frame.at([x, y - f32::from(up), z], 0.0),
            }
        }))
    }

    /// The light inside whichever of `places` is brightest, for an object
    /// that glows by `glow`, if the map's light is used (`updateLight`).
    pub(super) fn at_object(&self, map: &Map<'_>, places: &[[i32; 3]], glow: i8) -> Option<Pair> {
        let server = self.server.as_ref()?;
        let decode = |level: u8| {
            let glowing = (i32::from(level) + i32::from(glow)).clamp(0, 15);
            server.levels[glowing as usize]
        };
        let found = places.iter().filter_map(|&at| {
            let node = map.node(at)?;
            let kind = self.kinds.get(&node.content)?;
            let bank = |stored: u8| {
                decode(if kind.holds {
                    stored.max(kind.source)
                } else {
                    kind.source
                })
            };
            Some([bank(node.param1 & 0x0f), bank(node.param1 >> 4)])
        });
        // in the open where nothing is known
        Some(
            found
                .max_by_key(|light| light[0].max(light[1]))
                .unwrap_or([255, 0]),
        )
    }

    /// The color an object's texture is multiplied by where it faces
    /// `normal`.
    pub(super) fn object_color(
        &self,
        light: Option<Pair>,
        glow: i8,
        shaded: bool,
        normal: [f32; 3],
    ) -> [f32; 3] {
        // a glow below none takes no notice of the light
        let Ok(glow) = u8::try_from(glow) else {
            return [1.0; 3];
        };
        let shade = if shaded && glow == 0 {
            shading(normal)
        } else {
            1.0
        };
        match (&self.server, light) {
            (Some(server), Some(light)) => seen(server.ratio, light, glow, [shade; 3]),
            _ => [shade; 3],
        }
    }

    /// The color a corner's texture is multiplied by, given its light, the
    /// way its face points and the tile's own color.
    pub(super) fn color(
        &self,
        light: Option<Pair>,
        source: u8,
        lit: Lit,
        corner: usize,
        tile: Rgba,
    ) -> [f32; 3] {
        let shade = match lit.normal(corner) {
            // a light source is the same on every side
            Some(normal) if self.shades && source == 0 => shading(normal),
            _ => 1.0,
        };
        let tint: [f32; 3] = std::array::from_fn(|c| f32::from(tile[c]) / 255.0 * shade);
        match (&self.server, light) {
            (Some(server), Some(light)) => seen(server.ratio, light, source, tint),
            _ => tint,
        }
    }
}

/// The color on screen of a tint under this light (`encode_light` and the
/// node shader).
fn seen(ratio: u16, [day, night]: Pair, source: u8, tint: [f32; 3]) -> [f32; 3] {
    let day = u32::from(day);
    let night = (u32::from(night) + u32::from(source) * 5 / 2).min(255);
    // where there is night light too, the light is taken to be lamps'
    let (sunlight, level) = if day < night {
        (0, night / 2)
    } else if let Some(share) = (255 * night).checked_div(day) {
        (255 - share, day / 2)
    } else {
        return [0.0; 3];
    };
    let sunlight = sunlight as f32 / 255.0;
    let sun = sunlight_color(ratio);
    let mut color: [f32; 3] = std::array::from_fn(|c| {
        let falling = sunlight * sun[c] + (1.0 - sunlight) * 1.04;
        tint[c] * (level as f32 / 255.0) * falling * 2.0
    });
    // a little bluer in the dark
    let brightness = color.iter().sum::<f32>() / 3.0;
    color[2] += (0.021 - (0.2 * brightness - 0.021).abs() + 0.07 * brightness).max(0.0);
    color.map(|c| c.clamp(0.0, 1.0))
}

/// The color of the light a player is given.
pub(super) fn player(ratio: u16, light: Pair) -> [f32; 3] {
    seen(ratio, light, 0, [1.0; 3])
}

/// What the held item's texture is multiplied by. Luanti blends the light of
/// the player's place with the sunlight for the player, and its shader blends
/// the result with it once more.
pub(super) fn wielded(ratio: u16, [day, night]: Pair) -> [f32; 3] {
    let once = player(ratio, [day, night]);
    // the share of the light that is the sun's
    let share = if day < night {
        0.0
    } else {
        (255 * u32::from(night))
            .checked_div(u32::from(day))
            .map_or(0.0, |lamps| (255 - lamps) as f32 / 255.0)
    };
    let sun = sunlight_color(ratio);
    let mut color: [f32; 3] =
        std::array::from_fn(|c| once[c] * (share * sun[c] + (1.0 - share) * 1.04) * 2.0);
    let brightness = color.iter().sum::<f32>() / 3.0;
    color[2] += (0.021 - (0.2 * brightness - 0.021).abs() + 0.07 * brightness).max(0.0);
    color.map(|c| c.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use ferris_luanti_proto::content::{Aabb, ContentFeatures, DrawType, NodeBox, ParamType};
    use ferris_luanti_proto::message::Lighting;
    use ferris_luanti_proto::wire::V3f;

    use super::Light;
    use crate::scene::Mesh;
    use crate::scene::testing::{corners, faces, lit, shaped, stone};
    use crate::scene::tests::STONE;

    const LAMP: u16 = 30;

    /// `param1` in full sunlight: day light 15, night light 0.
    const SUN: u8 = 0x0f;

    fn server(day_night_ratio: u16) -> Light {
        Light::Server {
            day_night_ratio,
            lighting: Lighting::default(),
        }
    }

    /// Stone at 5, 5, 5 (and any other nodes) in air of this `param1`.
    fn scene(param1: u8, others: &[([i16; 3], u16, u8)], light: Light) -> Mesh {
        let lamp = shaped("lamp", DrawType::Normal, |f| {
            f.param_type = ParamType::Light;
            f.light_source = 14;
        });
        let mut nodes = vec![([5, 5, 5], STONE, 0)];
        nodes.extend_from_slice(others);
        lit(&nodes, &[(STONE, stone()), (LAMP, lamp)], param1, light)
    }

    /// The colors of the corners of the face showing `texture` that has
    /// `at` on `axis` for all its corners and is around 5, 5.
    fn colors(mesh: &Mesh, texture: &str) -> [[f32; 3]; 4] {
        let face = faces(mesh, texture).find(|face| {
            let c = corners(face);
            let middle = |a: usize| c.iter().map(|p| p[a]).sum::<f32>() / 4.0;
            (middle(0) - 5.0).abs() <= 0.5 && (middle(2) - 5.0).abs() <= 0.5
        });
        face.map(|f| f.corners.map(|c| c.color)).unwrap_or_default()
    }

    #[track_caller]
    fn same(got: [f32; 3], expected: [f32; 3]) {
        assert!(
            (0..3).all(|c| (got[c] - expected[c]).abs() < 0.002),
            "{got:?} is not {expected:?}"
        );
    }

    #[test]
    fn at_full_brightness_only_the_way_a_face_points_shades_it() {
        let mesh = scene(0, &[], Light::Full);
        same(colors(&mesh, "stone_top")[0], [1.0; 3]);
        same(colors(&mesh, "stone_bottom")[0], [0.447_213; 3]);
        same(colors(&mesh, "stone_east")[0], [0.670_82; 3]);
        same(colors(&mesh, "stone_north")[0], [0.836_66; 3]);
    }

    #[test]
    fn sunlight_dims_toward_night_and_turns_blue() {
        // half of 255, doubled, in the color of the sunlight
        let day = scene(SUN, &[], server(1000));
        same(colors(&day, "stone_top")[0], [0.956, 0.956, 1.0]);
        let night = scene(SUN, &[], server(175));
        same(colors(&night, "stone_top")[0], [0.134_5, 0.134_5, 0.268]);
    }

    #[test]
    fn with_no_light_it_is_black() {
        let mesh = scene(0, &[], server(1000));
        assert!(mesh.faces.iter().all(|f| f.corners[0].color == [0.0; 3]));
    }

    #[test]
    fn a_lamp_lights_what_is_beside_it_and_is_not_shaded_itself() {
        let mesh = scene(0, &[([6, 5, 6], LAMP, 0)], server(175));
        // the lamp is in the air before the stone's north face, to the east
        let beside = colors(&mesh, "stone_north")[0];
        assert!(beside[0] > 0.7, "{beside:?}");
        same(colors(&mesh, "stone_south")[0], [0.0; 3]);
        // a source glows on every side alike
        let side = |name| colors_of(&mesh, name);
        same(side("lamp_top"), side("lamp_bottom"));
        assert!(side("lamp_bottom")[0] > 0.9);
    }

    fn colors_of(mesh: &Mesh, texture: &str) -> [f32; 3] {
        faces(mesh, texture)
            .next()
            .map(|f| f.corners[0].color)
            .unwrap_or_default()
    }

    /// A floor of stone around 5, 4, 5 and a stone standing east of the
    /// middle of it.
    fn corner_of_a_wall(lighting: Lighting) -> Mesh {
        let mut nodes = vec![([6, 5, 5], STONE, 0)];
        for x in 4..7 {
            for z in 4..7 {
                nodes.push(([x, 4, z], STONE, 0));
            }
        }
        let light = Light::Server {
            day_night_ratio: 1000,
            lighting,
        };
        lit(&nodes, &[(STONE, stone())], SUN, light)
    }

    /// The color of the floor's middle top face at each corner, by whether
    /// the corner is at the wall.
    fn floor(mesh: &Mesh) -> ([f32; 3], [f32; 3]) {
        let top = faces(mesh, "stone_top").find(|face| {
            let c = corners(face);
            let middle = |a: usize| c.iter().map(|p| p[a]).sum::<f32>() / 4.0;
            [middle(0), middle(1), middle(2)] == [5.0, 4.5, 5.0]
        });
        let find = |x: f32| {
            top.and_then(|f| f.corners.iter().find(|c| c.position.x == x))
                .map(|c| c.color)
                .unwrap_or_default()
        };
        (find(5.5), find(4.5))
    }

    #[test]
    fn corners_against_a_wall_are_darker() {
        let (at_wall, open) = floor(&corner_of_a_wall(Lighting::default()));
        same(open, [0.956, 0.956, 1.0]);
        // 255 darkened by 0.75 to the power of 1 / 1.8 is 217
        same(at_wall, [0.813, 0.813, 0.897]);
    }

    #[test]
    fn the_server_can_turn_that_off() {
        let lighting = Lighting {
            ambient_occlusion_gamma: 0.0,
            ..Lighting::default()
        };
        let (at_wall, open) = floor(&corner_of_a_wall(lighting));
        same(at_wall, open);
    }

    #[test]
    fn the_server_can_set_how_bright_each_level_is() {
        let mut curve = [0; 16];
        curve[10] = 100;
        let lighting = Lighting {
            light_curve: Some(curve),
            ..Lighting::default()
        };
        let light = Light::Server {
            day_night_ratio: 1000,
            lighting,
        };
        let mesh = scene(10, &[], light);
        same(colors(&mesh, "stone_top")[0], [0.376, 0.376, 0.415]);
    }

    #[test]
    fn a_face_is_split_between_the_corners_that_differ_least() {
        // only the corners at the wall are dark, so both diagonals differ
        // alike and the usual one stays
        let mesh = corner_of_a_wall(Lighting::default());
        assert!(mesh.faces.iter().any(|f| !f.other_diagonal));
        // on a floor, a stone diagonally above one corner darkens it alone
        let split = |stone_at: [i16; 3]| {
            let mut nodes = vec![(stone_at, STONE, 0)];
            for x in 4..7 {
                for z in 4..7 {
                    nodes.push(([x, 4, z], STONE, 0));
                }
            }
            let mesh = lit(&nodes, &[(STONE, stone())], SUN, server(1000));
            let top = faces(&mesh, "stone_top").find(|face| {
                let c = corners(face);
                let middle = |a: usize| c.iter().map(|p| p[a]).sum::<f32>() / 4.0;
                [middle(0), middle(1), middle(2)] == [5.0, 4.5, 5.0]
            });
            top.map(|f| f.other_diagonal)
        };
        // the second corner dark: split through the first and third
        assert_eq!(split([6, 5, 6]), Some(false));
        // the first dark: through the second and fourth
        assert_eq!(split([4, 5, 6]), Some(true));
    }

    const SHAPE: u16 = 31;
    const DAY: [f32; 3] = [0.956, 0.956, 1.0];

    fn shape(draw_type: DrawType) -> ContentFeatures {
        shaped("shape", draw_type, |f| {
            f.param_type = ParamType::Light;
            f.light_propagates = true;
            f.node_box = NodeBox::Fixed(vec![Aabb {
                min: V3f {
                    x: -0.5,
                    y: -0.5,
                    z: -0.5,
                },
                max: V3f {
                    x: 0.5,
                    y: 0.0,
                    z: 0.5,
                },
            }]);
            f.special_tiles[0].name = "shape_flowing.png".to_string();
            f.special_tiles[1].name = "shape_flowside.png".to_string();
        })
    }

    /// The shape at 5, 5, 5 and stones, in air in full sunlight at noon.
    fn sunny(features: ContentFeatures, stones: &[[i16; 3]]) -> Mesh {
        let mut nodes = vec![([5, 5, 5], SHAPE, 0)];
        nodes.extend(stones.iter().map(|&p| (p, STONE, 0)));
        let definitions = [(STONE, stone()), (SHAPE, features)];
        lit(&nodes, &definitions, SUN, server(1000))
    }

    /// A color darkened for the way a face points; blue keeps its extra.
    fn shaded(factor: f32) -> [f32; 3] {
        let level = 127.0 / 255.0 * factor;
        let (r, b) = (level * 1.92, level * 2.116);
        let brightness = (r + r + b) / 3.0;
        let bluer = 0.021 - (0.2 * brightness - 0.021).abs() + 0.07 * brightness;
        [r, r, (b + bluer.max(0.0)).min(1.0)]
    }

    #[test]
    fn plants_are_lit_evenly_whichever_way_they_face() {
        let mesh = sunny(shape(DrawType::Plantlike), &[]);
        for corner in mesh.faces.iter().flat_map(|f| f.corners) {
            same(corner.color, DAY);
        }
        let dark = lit(
            &[([5, 5, 5], SHAPE, 0)],
            &[(SHAPE, shape(DrawType::Plantlike))],
            0,
            server(1000),
        );
        same(dark.faces[0].corners[0].color, [0.0; 3]);
    }

    #[test]
    fn boxes_and_glass_are_shaded_by_the_way_they_face() {
        for draw_type in [DrawType::Nodebox, DrawType::Allfaces, DrawType::Glasslike] {
            let mesh = sunny(shape(draw_type), &[]);
            let color = |texture| colors_of(&mesh, texture);
            // every side of glass shows the first tile
            if draw_type == DrawType::Glasslike {
                same(color("shape_top"), DAY);
                continue;
            }
            same(color("shape_top"), DAY);
            same(color("shape_east"), shaded(0.670_82));
            same(color("shape_north"), shaded(0.836_66));
        }
        let glass = sunny(shape(DrawType::Glasslike), &[]);
        let east = glass
            .faces
            .iter()
            .find(|f| f.corners.iter().all(|c| c.position.x == 5.5));
        same(
            east.map(|f| f.corners[0].color).unwrap_or_default(),
            shaded(0.670_82),
        );
    }

    #[test]
    fn what_faces_up_in_a_sunlit_node_keeps_the_sun_by_a_wall() {
        let mut stones = vec![[6, 5, 5]];
        for x in 4..7 {
            for z in 4..7 {
                stones.push([x, 4, z]);
            }
        }
        let mesh = sunny(shape(DrawType::Nodebox), &stones);
        let top = faces(&mesh, "shape_top").next();
        for corner in top.map(|f| f.corners).into_iter().flatten() {
            same(corner.color, DAY);
        }
        // a side is darker toward the wall
        let south = faces(&mesh, "shape_south").next();
        let red = |x: f32| {
            let corner = south.and_then(|f| f.corners.iter().find(|c| c.position.x == x));
            corner.map_or(0.0, |c| c.color[0])
        };
        assert!(red(5.5) < red(4.5) - 0.01, "{} {}", red(5.5), red(4.5));
    }

    #[test]
    fn a_flowing_liquid_is_not_shaded() {
        let mesh = sunny(shape(DrawType::FlowingLiquid), &[]);
        assert!(!mesh.faces.is_empty());
        for corner in mesh.faces.iter().flat_map(|f| f.corners) {
            same(corner.color, DAY);
        }
    }

    #[test]
    fn a_rooted_plant_takes_its_light_from_the_node_above() {
        let mut features = shape(DrawType::PlantlikeRooted);
        features.param_type = ParamType::None;
        features.special_tiles[0].name = "kelp.png".to_string();
        // walled in below and around, where the node itself has no light
        let walls = [[4, 5, 5], [6, 5, 5], [5, 5, 4], [5, 5, 6], [5, 4, 5]];
        let mesh = sunny(features, &walls);
        for corner in faces(&mesh, "kelp").flat_map(|f| f.corners) {
            same(corner.color, DAY);
        }
    }

    #[test]
    fn the_sky_darkens_with_the_sunlight() {
        assert_eq!(Light::Full.sky(), [144, 211, 246, 255]);
        assert_eq!(server(1000).sky(), [138, 203, 255, 255]);
        assert_eq!(server(175).sky(), [19, 28, 61, 255]);
    }
}
