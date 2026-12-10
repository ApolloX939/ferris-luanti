//! X-ray: seeing through the nodes chosen for it.

use std::collections::BTreeSet;

use ferris_luanti::proto::content::{ContentFeatures, DrawType, TileDef};

/// Which nodes are seen through.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct XRay {
    /// The names of the nodes.
    pub(crate) nodes: BTreeSet<String>,
}

impl XRay {
    /// Leaves a node undrawn, if it is one of the chosen.
    pub(crate) fn redefine(&self, node: &mut ContentFeatures) {
        if !self.nodes.contains(&node.name) {
            return;
        }
        node.draw_type = DrawType::Airlike;
        node.overlay_tiles = std::array::from_fn(|_| TileDef::default());
    }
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
    fn only_the_chosen_nodes_are_hidden() {
        let xray = XRay {
            nodes: ["default:stone".to_string()].into(),
        };
        let (mut stone, mut ore) = (node("default:stone"), node("default:ore"));
        xray.redefine(&mut stone);
        xray.redefine(&mut ore);
        assert_eq!(stone.draw_type, DrawType::Airlike);
        assert_eq!(ore, node("default:ore"));
    }
}
