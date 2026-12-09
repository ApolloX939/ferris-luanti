//! The item the player holds, seen in front of the eye (`Camera::update` and
//! `Camera::drawWieldedTool` in Luanti's `camera.cpp`).

use std::sync::Arc;

use ferris_luanti_proto::content::ContentFeatures;
use ferris_luanti_proto::inventory::ItemStack;
use ferris_luanti_proto::map::MapBlock;
use ferris_luanti_proto::wire::{V3f, V3s16};

use super::light::{Lighter, shading};
use super::{Item, Light, Map, Mesh, light, mesh, objects};

/// Where the item is, from the eye: to the right, up and ahead, in the units
/// of an item's faces, tenths of a node.
const POSITION: [f32; 3] = [55.0, -35.0, 65.0];

/// How it is turned about x, then y, then z, in degrees.
const ROTATION: [f32; 3] = [-100.0, 120.0, -100.0];

/// How high above the feet the light the held item is given is taken from,
/// in nodes (`LocalPlayer::getLightPosition`).
const LIGHT_HEIGHT: f32 = 1.5;

/// `point` turned by [`ROTATION`] (`matrix4::setRotationDegrees` in Irrlicht).
fn turned([x, y, z]: [f32; 3]) -> [f32; 3] {
    let [(sr, cr), (sp, cp), (sy, cy)] = ROTATION.map(|a| a.to_radians().sin_cos());
    [
        x * cp * cy + y * (sr * sp * cy - cr * sy) + z * (cr * sp * cy + sr * sy),
        x * cp * sy + y * (sr * sp * sy + cr * cy) + z * (cr * sp * sy - sr * cy),
        x * -sp + y * sr * cp + z * cr * cp,
    ]
}

/// The node whose light a player with their feet at `position` is given.
pub(super) fn light_place(position: V3f) -> [i32; 3] {
    [position.x, position.y + LIGHT_HEIGHT, position.z].map(|c| c.round() as i32)
}

/// How bright the held item of a player whose feet are at `position` is drawn,
/// for each of red, green and blue. `blocks`, `definition` and `light` are as
/// [`of_blocks`](super::of_blocks) takes them.
pub fn held_light(
    blocks: &[(V3s16, &MapBlock)],
    position: V3f,
    mut definition: impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
    light: Light,
) -> [f32; 3] {
    let Light::Server {
        day_night_ratio, ..
    } = light
    else {
        return [1.0; 3];
    };
    let lighter = Lighter::new(light, blocks, &mut definition);
    let map = Map::of(blocks);
    let eye = light_place(position);
    let Some(pair) = lighter.at_object(&map, &[eye], 0) else {
        return [1.0; 3];
    };
    light::wielded(day_night_ratio, pair)
}

/// The faces of the item a player holds, where the eye sees them: x to the
/// right, y up and z ahead, in nodes. `stack` is the selected stack, or the
/// hand's if that is empty, and `light` is what [`held_light`] gives.
///
/// Empty for an empty stack if `items` knows no hand.
pub fn of_held_item(
    stack: &ItemStack,
    mut definition: impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
    items: &mut dyn FnMut(&str) -> Option<Item>,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    light: [f32; 3],
) -> Mesh {
    if stack.name.is_empty() && items("").is_none() {
        return Mesh::default();
    }
    let map = Map::of(&[]);
    let mut built = super::Builder {
        mesh: Mesh::default(),
        textures: Default::default(),
        map: &map,
        lighter: Lighter::unshaded(),
        model_faces: mesh::MAX_MODEL_FACES,
        models: objects::Models::new(),
        palettes: Default::default(),
    };
    let faces = built.item(stack, true, &mut definition, items, media);
    for mut face in faces {
        for corner in &mut face.corners {
            let p = corner.position;
            let at = turned([p.x, p.y, p.z]);
            let [x, y, z] = std::array::from_fn(|i| (at[i] + POSITION[i]) / 10.0);
            corner.position = V3f { x, y, z };
        }
        let [a, b, c, _] = face
            .corners
            .map(|c| [c.position.x, c.position.y, c.position.z]);
        let one: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
        let two: [f32; 3] = std::array::from_fn(|i| c[i] - a[i]);
        let normal = [
            one[1] * two[2] - one[2] * two[1],
            one[2] * two[0] - one[0] * two[2],
            one[0] * two[1] - one[1] * two[0],
        ];
        let length = normal.iter().map(|v| v * v).sum::<f32>().sqrt();
        let shade = if length > 0.0 {
            shading(normal.map(|v| v / length))
        } else {
            1.0
        };
        for corner in &mut face.corners {
            corner.color = std::array::from_fn(|i| corner.color[i] * shade * light[i]);
        }
        built.mesh.faces.push(face);
    }
    built.mesh
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use ferris_luanti_proto::content::CONTENT_AIR;
    use ferris_luanti_proto::map::Node;
    use ferris_luanti_proto::message::Lighting;

    use super::super::item::tests::{items, media, nodes};
    use super::*;
    use crate::scene::testing::near;

    fn v(x: f32, y: f32, z: f32) -> V3f {
        V3f { x, y, z }
    }

    fn held(item: &str, light: [f32; 3]) -> Mesh {
        let stack = ItemStack::new(item, 1);
        of_held_item(&stack, nodes, &mut items, &mut media, light)
    }

    fn close(a: V3f, b: [f32; 3]) -> bool {
        near([a.x, a.y, a.z], b)
    }

    #[test]
    fn it_is_low_to_the_right_and_turned() {
        let mesh = held("stick", [1.0; 3]);
        // the front's top corners, as Luanti places and turns them
        let front = &mesh.faces[0].corners;
        assert!(
            close(front[0].position, [5.081, -2.740, 9.200]),
            "{:?}",
            front[0].position
        );
        assert!(
            close(front[1].position, [5.429, -0.771, 5.735]),
            "{:?}",
            front[1].position
        );
    }

    #[test]
    fn the_light_where_the_player_stands_and_the_way_a_face_points_shade_it() {
        let bright = held("stick", [1.0; 3]);
        let dim = held("stick", [0.5, 0.25, 0.0]);
        let shade = bright.faces[0].corners[0].color[0];
        // the front points mostly down and to the side, so it is darkened
        assert!(shade > 0.4 && shade < 0.95, "{shade}");
        let color = dim.faces[0].corners[0].color;
        assert!(near(color, [shade * 0.5, shade * 0.25, 0.0]), "{color:?}");
    }

    #[test]
    fn a_node_is_held_as_a_node() {
        assert_eq!(held("stone", [1.0; 3]).faces.len(), 6);
    }

    #[test]
    fn nothing_is_held_when_the_hand_is_not_defined() {
        assert!(held("", [1.0; 3]).faces.is_empty());
        // but an item nothing is known of is still shown
        assert!(!held("mystery", [1.0; 3]).faces.is_empty());
    }

    /// The light of a block of air with this `param1` all through.
    fn light_in(param1: u8, light: Light) -> [f32; 3] {
        let mut node = Node::new(CONTENT_AIR);
        node.param1 = param1;
        let block = MapBlock::filled(node);
        let at = V3s16 { x: 0, y: 0, z: 0 };
        held_light(&[(at, &block)], v(3.0, 3.0, 3.0), nodes, light)
    }

    #[test]
    fn it_is_as_bright_as_the_place_of_the_eyes() {
        let server = |day_night_ratio| Light::Server {
            day_night_ratio,
            lighting: Lighting::default(),
        };
        assert_eq!(light_in(0x0f, Light::Full), [1.0; 3]);
        assert_eq!(light_in(0, server(1000)), [0.0; 3]);
        let noon = light_in(0x0f, server(1000));
        assert!(near(noon, [1.0; 3]), "{noon:?}");
        // Luanti darkens it once for the player and again when drawing it:
        // a ratio of 500 lets through 0.46 of the sun's red
        let dusk = light_in(0x0f, server(500));
        assert!((dusk[0] - 0.4215).abs() < 0.01, "{dusk:?}");
        // where no block is known, it is as in the open
        let unknown = held_light(&[], v(0.0, 0.0, 0.0), nodes, server(1000));
        assert!(near(unknown, [1.0; 3]), "{unknown:?}");
    }
}
