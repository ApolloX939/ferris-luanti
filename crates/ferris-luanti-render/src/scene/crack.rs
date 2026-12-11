//! The cracks that spread over a node as it is dug.

use ferris_luanti_proto::content::Aabb;
use ferris_luanti_proto::wire::V3f;

use super::{AlphaMode, Face, Frame, Mesh, Texture};
use crate::canvas::Vertex;
use crate::image::Image;

/// The picture of the cracks, its stages one above the other, which a game
/// may send. Luanti's own client has one that servers do not send.
const FILE: &str = "crack_anylength.png";

/// How far outside a box the cracks are, so as to be seen on it.
const OUT: f32 = 0.001;

/// Cracks of our own, for a game that sends none: the pixels of a 16 by 16
/// picture that each stage adds to those before.
const STAGES: [&[(u8, u8)]; 5] = [
    &[(7, 7), (8, 8), (7, 8), (9, 8)],
    &[(6, 6), (5, 6), (10, 7), (11, 6), (7, 9), (7, 10)],
    &[(4, 5), (4, 4), (12, 6), (13, 5), (6, 11), (6, 12), (10, 10)],
    &[
        (3, 3),
        (2, 3),
        (14, 4),
        (15, 4),
        (5, 13),
        (11, 11),
        (12, 12),
        (8, 5),
        (8, 4),
    ],
    &[
        (1, 2),
        (0, 1),
        (9, 3),
        (9, 2),
        (5, 14),
        (4, 15),
        (13, 13),
        (14, 14),
        (2, 9),
        (3, 9),
        (1, 10),
    ],
];

/// The picture of the cracks when `done`, from 0 to 1, of a dig is over.
fn picture(done: f32, media: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> String {
    let stages = |count: u32| ((done * count as f32) as u32).min(count - 1);
    let sent = media(FILE).and_then(|file| Image::from_png(&file).ok());
    if let Some(image) = sent
        && image.height() >= image.width()
    {
        let count = image.height() / image.width();
        return format!("{FILE}^[verticalframe:{count}:{}", stages(count));
    }
    let mut name = String::from("[fill:16x16:#00000000");
    let upto = stages(STAGES.len() as u32) as usize;
    for (x, y) in STAGES[..=upto].iter().copied().flatten() {
        name.push_str(&format!("^[fill:1x1:{x},{y}:#000000b0"));
    }
    name
}

/// Adds to `mesh` the cracks over the `boxes` of the node whose middle is
/// `node`, `done` (from 0 to 1) of the way through its dig.
pub fn crack(
    mesh: &mut Mesh,
    node: V3f,
    boxes: &[Aabb],
    done: f32,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
) {
    if boxes.is_empty() {
        return;
    }
    let texture = mesh.textures.len();
    mesh.textures.push(Texture {
        name: picture(done.clamp(0.0, 1.0), media),
        frame: Frame::Whole,
    });
    let middle = [node.x, node.y, node.z];
    for boxed in boxes {
        let min = [boxed.min.x - OUT, boxed.min.y - OUT, boxed.min.z - OUT];
        let max = [boxed.max.x + OUT, boxed.max.y + OUT, boxed.max.z + OUT];
        for axis in 0..3 {
            // across and up, as a side is looked at; y is up on all four
            let (across, up) = [(2, 1), (0, 2), (0, 1)][axis];
            for plane in [min[axis], max[axis]] {
                let corner = |a: f32, b: f32| {
                    let mut at = [0.0; 3];
                    (at[axis], at[across], at[up]) = (plane, a, b);
                    Vertex {
                        position: V3f {
                            x: at[0],
                            y: at[1],
                            z: at[2],
                        },
                        // by place in the node, so a small box shows a part
                        uv: [a - middle[across] + 0.5, 0.5 - (b - middle[up])],
                        color: [1.0; 3],
                    }
                };
                mesh.faces.push(Face {
                    corners: [
                        corner(min[across], max[up]),
                        corner(max[across], max[up]),
                        corner(max[across], min[up]),
                        corner(min[across], min[up]),
                    ],
                    texture,
                    backface_culling: false,
                    alpha: AlphaMode::Blend,
                    other_diagonal: false,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nothing(_: &str) -> Option<Vec<u8>> {
        None
    }

    #[test]
    fn the_cracks_spread_as_the_dig_goes_on() {
        let marks = |name: String| name.matches("^[fill:1x1").count();
        let (early, late) = (picture(0.0, &mut nothing), picture(1.0, &mut nothing));
        assert!(marks(early) < marks(late));
        // a stage of the game's own picture, if it sends one
        let mut file = Image::new(2, 8, [0; 4]).to_png();
        assert_eq!(
            picture(0.6, &mut |_| Some(std::mem::take(&mut file))),
            "crack_anylength.png^[verticalframe:4:2"
        );
    }

    #[test]
    fn every_side_of_the_node_is_cracked() {
        let v = |x| V3f { x, y: x, z: x };
        let mut mesh = Mesh::default();
        let node = Aabb {
            min: v(1.5),
            max: v(2.5),
        };
        crack(&mut mesh, v(2.0), &[node], 0.5, &mut nothing);
        assert_eq!((mesh.textures.len(), mesh.faces.len()), (1, 6));
    }
}
