//! X-ray: seeing through the nodes chosen for it.

use std::collections::BTreeSet;

use ferris_luanti::proto::content::{AlphaMode, ContentFeatures, DrawType, TileDef};
use ferris_luanti_render::image::Image;

/// The name the outline's texture goes by.
pub(crate) const OUTLINE: &str = "ferris_xray_outline.png";

/// Which nodes are seen through, and how they are shown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct XRay {
    /// The names of the nodes.
    pub(crate) nodes: BTreeSet<String>,
    /// Whether their edges show, rather than nothing.
    pub(crate) outline: bool,
}

impl XRay {
    /// Changes how a node is drawn, if it is one of the chosen.
    pub(crate) fn redefine(&self, node: &mut ContentFeatures) {
        if !self.nodes.contains(&node.name) {
            return;
        }
        node.tiles = Default::default();
        node.overlay_tiles = Default::default();
        if self.outline {
            node.draw_type = DrawType::Glasslike;
            node.alpha = AlphaMode::Clip;
            node.tiles = std::array::from_fn(|_| TileDef {
                name: OUTLINE.into(),
                backface_culling: true,
                ..TileDef::default()
            });
        } else {
            node.draw_type = DrawType::Airlike;
        }
    }
}

/// A square that is clear but for a white edge, as a PNG file.
pub(crate) fn outline() -> Vec<u8> {
    const SIDE: u32 = 16;
    let mut image = Image::new(SIDE, SIDE, [0; 4]);
    for along in 0..SIDE {
        for (x, y) in [(along, 0), (along, SIDE - 1), (0, along), (SIDE - 1, along)] {
            image.set_pixel(x, y, [255; 4]);
        }
    }
    image.to_png()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str) -> ContentFeatures {
        ContentFeatures {
            name: name.into(),
            draw_type: DrawType::Normal,
            ..ContentFeatures::default()
        }
    }

    #[test]
    fn only_the_chosen_nodes_are_hidden_or_outlined() {
        let mut xray = XRay {
            nodes: ["default:stone".to_string()].into(),
            outline: false,
        };
        let (mut stone, mut ore) = (node("default:stone"), node("default:ore"));
        xray.redefine(&mut stone);
        xray.redefine(&mut ore);
        assert_eq!(stone.draw_type, DrawType::Airlike);
        assert_eq!(ore, node("default:ore"));

        xray.outline = true;
        let mut stone = node("default:stone");
        xray.redefine(&mut stone);
        assert_eq!(stone.draw_type, DrawType::Glasslike);
        assert!(stone.tiles.iter().all(|tile| tile.name == OUTLINE));
    }

    #[test]
    fn the_outline_is_an_edge_around_nothing() {
        let image = Image::from_png(&outline()).unwrap();
        assert_eq!(image.pixel(0, 7), Some([255; 4]));
        assert_eq!(image.pixel(7, 15), Some([255; 4]));
        assert_eq!(image.pixel(7, 7), Some([0; 4]));
    }
}
