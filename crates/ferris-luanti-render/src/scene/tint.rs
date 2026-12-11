//! The color laid over the whole view when the eye is inside a node, as in
//! water (`ClientMap::renderPostFx`).

use std::sync::Arc;

use ferris_luanti_proto::content::{ContentFeatures, DrawType};
use ferris_luanti_proto::map::MapBlock;
use ferris_luanti_proto::wire::{V3f, V3s16};

use super::light::{self, Lighter};
use super::{Light, Map};
use crate::image::Rgba;

/// What is laid over everything seen from `eye` (in nodes) by a player whose
/// feet are at `feet`: the color the node there gives, or black inside a solid
/// one if that is `blinding`, as it is to one without noclip looking through
/// its own eyes. Nothing, with no alpha, in the open or where the map is not known.
/// `blocks`, `definition` and `light` are as [`of_blocks`](super::of_blocks)
/// takes them.
pub fn view_tint(
    blocks: &[(V3s16, &MapBlock)],
    eye: V3f,
    feet: V3f,
    mut definition: impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
    light: Light,
    blinding: bool,
) -> Rgba {
    let map = Map::of(blocks);
    let node = map.node([eye.x, eye.y, eye.z].map(|c| c.round() as i32));
    let Some(features) = node.and_then(|n| definition(n.content)) else {
        return [0; 4];
    };
    if blinding
        && matches!(
            features.draw_type,
            DrawType::Normal | DrawType::PlantlikeRooted
        )
    {
        return [0, 0, 0, 255];
    }
    let color = features.post_effect_color;
    let mut tint = [color.r, color.g, color.b, color.a];
    if features.post_effect_color_shaded
        && let Light::Server {
            day_night_ratio, ..
        } = light
    {
        let lighter = Lighter::new(light, blocks, &mut definition);
        let lit = super::held::light_place(feet);
        if let Some(pair) = lighter.at_object(&map, &[lit], 0) {
            let shade = light::player(day_night_ratio, pair);
            for (part, shade) in tint.iter_mut().zip(shade) {
                *part = (f32::from(*part) * shade).round() as u8;
            }
        }
    }
    tint
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use ferris_luanti_proto::content::CONTENT_AIR;
    use ferris_luanti_proto::map::Node;
    use ferris_luanti_proto::message::Lighting;
    use ferris_luanti_proto::wire::Color;

    use super::*;
    use crate::scene::testing::shaped;
    use crate::scene::tests::STONE;

    const WATER: u16 = 20;
    const MURK: u16 = 21;

    fn nodes(content: u16) -> Option<Arc<ContentFeatures>> {
        let liquid = |name, shaded| {
            Arc::new(shaped(name, DrawType::Liquid, |f| {
                f.post_effect_color = Color {
                    a: 100,
                    r: 10,
                    g: 60,
                    b: 200,
                };
                f.post_effect_color_shaded = shaded;
            }))
        };
        match content {
            CONTENT_AIR => Some(Arc::new(ContentFeatures::air())),
            STONE => Some(Arc::new(shaped("stone", DrawType::Normal, |_| {}))),
            WATER => Some(liquid("water", false)),
            MURK => Some(liquid("murk", true)),
            _ => None,
        }
    }

    /// The tint at 3, 3, 3 in a block all of one node, in the dark of night.
    fn tint_in(content: u16, light: Light) -> Rgba {
        let block = MapBlock::filled(Node::new(content));
        let at = V3s16 { x: 0, y: 0, z: 0 };
        let eye = V3f {
            x: 3.0,
            y: 3.0,
            z: 3.0,
        };
        view_tint(&[(at, &block)], eye, eye, nodes, light, true)
    }

    #[test]
    fn the_node_at_the_eye_colors_what_is_seen() {
        assert_eq!(tint_in(CONTENT_AIR, Light::Full), [0; 4]);
        assert_eq!(tint_in(WATER, Light::Full), [10, 60, 200, 100]);
        // inside a solid node nothing is seen
        assert_eq!(tint_in(STONE, Light::Full), [0, 0, 0, 255]);
        // nor is anything said of a place that is not known
        let eye = V3f::default();
        assert_eq!(view_tint(&[], eye, eye, nodes, Light::Full, true), [0; 4]);
    }

    #[test]
    fn a_shaded_color_is_as_dark_as_the_place() {
        let night = Light::Server {
            day_night_ratio: 0,
            lighting: Lighting::default(),
        };
        assert_eq!(tint_in(WATER, night), [10, 60, 200, 100]);
        assert_eq!(tint_in(MURK, night), [0, 0, 0, 100]);
        assert_eq!(tint_in(MURK, Light::Full), [10, 60, 200, 100]);
    }
}
