//! Nodes drawn from model files (`drawMeshNode`).

use ferris_luanti_proto::content::ParamType2;
use ferris_luanti_proto::nodebox::{face_dir, wall_mounted};

use super::flat::turn;
use super::{Builder, Here, Lit};
use crate::model::Model;

/// The most faces the models of one scene may make. Past it, further model
/// nodes are left out, so a server cannot have a picture take all memory.
pub(super) const MAX_MODEL_FACES: usize = 500_000;

const X: usize = 0;
const Y: usize = 1;
const Z: usize = 2;

/// The facedir that stands a model against each wall
/// (`wallmounted_to_facedir`).
const MOUNTED: [u8; 8] = [20, 0, 17, 15, 8, 6, 21, 1];

/// How a node's model is turned: a facedir, or degrees about the upright.
fn turning(here: &Here) -> (u8, f32) {
    let features = &here.features;
    let param2 = here.node.param2;
    match features.param_type_2 {
        ParamType2::Facedir
        | ParamType2::ColoredFacedir
        | ParamType2::FourDir
        | ParamType2::ColoredFourDir => (face_dir(features, here.node), 0.0),
        ParamType2::Wallmounted | ParamType2::ColoredWallmounted => {
            let wall = wall_mounted(features, here.node);
            (MOUNTED[usize::from(wall & 7)], 0.0)
        }
        ParamType2::Degrotate => (0, 1.5 * f32::from(param2 % 240)),
        ParamType2::ColoredDegrotate => (0, 15.0 * f32::from((param2 & 0x1f) % 24)),
        _ => (0, 0.0),
    }
}

/// A point or direction turned with its node (`rotateMeshBy6dFacedir`).
fn turned_with(mut point: [f32; 3], (facedir, degrees): (u8, f32)) -> [f32; 3] {
    match facedir & 3 {
        1 => turn(&mut point, X, Z, -90.0),
        2 => turn(&mut point, X, Z, 180.0),
        3 => turn(&mut point, X, Z, 90.0),
        _ => {}
    }
    match facedir >> 2 {
        1 => turn(&mut point, Y, Z, 90.0),
        2 => turn(&mut point, Y, Z, -90.0),
        3 => turn(&mut point, X, Y, -90.0),
        4 => turn(&mut point, X, Y, 90.0),
        5 => turn(&mut point, X, Y, -180.0),
        _ => {}
    }
    if facedir == 0 && degrees != 0.0 {
        turn(&mut point, X, Z, degrees);
    }
    point
}

impl Builder<'_, '_> {
    /// A node drawn from its model.
    pub(super) fn model(&mut self, here: &Here, model: &Model) {
        let triangles: usize = model.parts.iter().map(|p| p.triangles.len()).sum();
        let Some(left) = self.model_faces.checked_sub(triangles) else {
            return;
        };
        self.model_faces = left;
        let scale = model.nodes_per_unit * here.features.visual_scale;
        let turning = turning(here);
        for part in &model.parts {
            // a node has six tiles; further parts show the last
            let tile = part.texture.min(5);
            let vertices: Vec<_> = part
                .vertices
                .iter()
                .map(|v| {
                    let position = turned_with(v.position.map(|c| c * scale), turning);
                    (position, turned_with(v.normal, turning), v.uv)
                })
                .collect();
            for &[a, b, c] in &part.triangles {
                // a face has four corners: a triangle's last is there twice
                let corners = [a, b, c, c].map(|i| vertices[i]);
                let lit = Lit::Model {
                    normals: corners.map(|c| c.1),
                };
                self.quad(here, tile, corners.map(|c| c.0), corners.map(|c| c.2), lit);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Arc;

    use ferris_luanti_proto::content::{ContentFeatures, DrawType, ParamType, ParamType2};
    use ferris_luanti_proto::map::{MapBlock, Node};

    use crate::scene::testing::{bounds, faces, near, shaped};
    use crate::scene::tests::at;
    use crate::scene::{Light, Mesh, of_blocks};

    const SHAPE: u16 = 40;

    /// A flag standing in the east half of the node, facing south, in two
    /// groups. The file's x is mirrored.
    const FLAG: &str = "
v -0.5 0 0
v 0 0 0
v -0.5 0.5 0
v 0 0.5 0
vt 0 0
vt 1 0
vt 1 1
vn 0 0 -1
g cloth
f 1/1/1 3/2/1 4/3/1
g pole
f 1/1/1 4/2/1 2/3/1
";

    fn flag(change: impl FnOnce(&mut ContentFeatures)) -> ContentFeatures {
        shaped("flag", DrawType::Mesh, |f| {
            f.mesh = "flag.obj".to_string();
            f.param_type = ParamType::Light;
            change(f);
        })
    }

    /// The flag at each of `places` with this `param2`.
    fn drawn(features: ContentFeatures, param2: u8, places: &[[i16; 3]]) -> (Mesh, usize) {
        let mut block = MapBlock::filled(Node::new(126));
        for &[x, y, z] in places {
            let node = Node {
                param2,
                ..Node::new(SHAPE)
            };
            block.set_node(at(x, y, z), node);
        }
        let features = Arc::new(features);
        let mut loaded = 0;
        let mesh = of_blocks(
            &[(at(0, 0, 0), &block)],
            |content| (content == SHAPE).then(|| features.clone()),
            &mut |name| {
                loaded += 1;
                (name == "flag.obj").then(|| FLAG.as_bytes().to_vec())
            },
            Light::Full,
        );
        (mesh, loaded)
    }

    #[test]
    fn a_model_stands_in_its_node_each_part_with_its_tile() {
        let (mesh, loaded) = drawn(flag(|_| {}), 0, &[[5, 5, 5], [8, 5, 5]]);
        assert_eq!(mesh.faces.len(), 4);
        // read once, however many nodes there are
        assert_eq!(loaded, 1);
        assert_eq!(faces(&mesh, "flag_top").count(), 2);
        assert_eq!(faces(&mesh, "flag_bottom").count(), 2);
        let (low, high) = bounds(&mesh, "flag");
        assert_eq!(low, [5.0, 5.0, 5.0]);
        assert_eq!(high, [8.5, 5.5, 5.0]);
        // a triangle is a face whose last two corners are one
        let face = &mesh.faces[0];
        assert_eq!(face.corners[2], face.corners[3]);
        assert!(face.backface_culling);
    }

    #[test]
    fn the_visual_scale_grows_a_model() {
        let (mesh, _) = drawn(flag(|f| f.visual_scale = 2.0), 0, &[[5, 5, 5]]);
        assert_eq!(bounds(&mesh, "flag").1, [6.0, 6.0, 5.0]);
    }

    /// Where the flag of the node at 5, 5, 5 reaches.
    #[track_caller]
    fn reaches(param_type_2: ParamType2, param2: u8, low: [f32; 3], high: [f32; 3]) {
        let features = flag(|f| f.param_type_2 = param_type_2);
        let (mesh, _) = drawn(features, param2, &[[5, 5, 5]]);
        let found = bounds(&mesh, "flag");
        assert!(near(found.0, low) && near(found.1, high), "{found:?}");
    }

    #[test]
    fn facedir_turns_a_model() {
        // a quarter turn: from east to south
        reaches(ParamType2::Facedir, 1, [5.0, 5.0, 4.5], [5.0, 5.5, 5.0]);
        // upside down
        reaches(ParamType2::Facedir, 20, [4.5, 4.5, 5.0], [5.0, 5.0, 5.0]);
    }

    #[test]
    fn a_wall_mounted_model_turns_to_its_wall() {
        // on the floor it is as in the file
        reaches(ParamType2::Wallmounted, 1, [5.0, 5.0, 5.0], [5.5, 5.5, 5.0]);
        // on the ceiling, upside down
        reaches(ParamType2::Wallmounted, 0, [4.5, 4.5, 5.0], [5.0, 5.0, 5.0]);
    }

    #[test]
    fn degrotate_turns_a_model_by_degrees() {
        // 60 steps of a degree and a half: from east to north
        reaches(ParamType2::Degrotate, 60, [5.0, 5.0, 5.0], [5.0, 5.5, 5.5]);
    }

    #[test]
    fn a_model_is_shaded_by_the_way_it_faces() {
        let (mesh, _) = drawn(flag(|_| {}), 0, &[[5, 5, 5]]);
        assert_eq!(mesh.faces[0].corners[0].color, [0.836_66; 3]);
        let (turned, _) = drawn(
            flag(|f| f.param_type_2 = ParamType2::Facedir),
            1,
            &[[5, 5, 5]],
        );
        let red = turned.faces[0].corners[0].color[0];
        assert!((red - 0.670_82).abs() < 0.001, "{red}");
    }

    #[test]
    fn a_node_whose_model_is_missing_is_not_drawn() {
        let features = flag(|f| f.mesh = "gone.obj".to_string());
        let (mesh, _) = drawn(features, 0, &[[5, 5, 5]]);
        assert_eq!(mesh.faces.len(), 0);
    }

    #[test]
    fn models_past_the_budget_are_left_out() {
        let big = format!(
            "v 0 0 0\nv 1 0 0\nv 1 1 0\n{}",
            "f 1 2 3\n".repeat(crate::model::MAX_TRIANGLES)
        );
        let features = Arc::new(flag(|_| {}));
        let mut block = MapBlock::filled(Node::new(126));
        for x in 0..12 {
            block.set_node(at(x, 5, 5), Node::new(SHAPE));
        }
        let mesh = of_blocks(
            &[(at(0, 0, 0), &block)],
            |content| (content == SHAPE).then(|| features.clone()),
            &mut |_| Some(big.clone().into_bytes()),
            Light::Full,
        );
        let whole = super::MAX_MODEL_FACES / crate::model::MAX_TRIANGLES;
        assert_eq!(mesh.faces.len(), whole * crate::model::MAX_TRIANGLES);
    }
}
