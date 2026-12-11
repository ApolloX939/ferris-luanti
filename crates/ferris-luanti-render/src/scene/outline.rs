//! The lines around what is pointed at (Luanti's selection box, black, and
//! about two pixels wide however far off).

use ferris_luanti_proto::content::Aabb;
use ferris_luanti_proto::wire::V3f;

use super::{AlphaMode, Face, Frame, Mesh, Texture};
use crate::canvas::Vertex;

/// How far outside a box its lines are, so as not to be lost in what is there.
const OUT: f32 = 0.002;

/// Adds the edges of `boxes`, as seen from `eye`, to `mesh`.
pub fn outline(mesh: &mut Mesh, boxes: &[Aabb], eye: V3f) {
    if boxes.is_empty() {
        return;
    }
    let texture = mesh.textures.len();
    mesh.textures.push(Texture {
        name: "[fill:1x1:#000000".into(),
        frame: Frame::Whole,
    });
    for boxed in boxes {
        let min = [boxed.min.x - OUT, boxed.min.y - OUT, boxed.min.z - OUT];
        let max = [boxed.max.x + OUT, boxed.max.y + OUT, boxed.max.z + OUT];
        let eye = [eye.x, eye.y, eye.z];
        let away: f32 = (0..3)
            .map(|a| ((min[a] + max[a]) / 2.0 - eye[a]).powi(2))
            .sum();
        let width = (away.sqrt() * 0.003).max(0.005);
        // each side of the box has a strip along each of its four edges
        for axis in 0..3 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            for plane in [min[axis], max[axis]] {
                let across = |from: f32, to: f32| (from, from + (to - from).signum() * width);
                for (along_u, along_v) in [
                    ((min[u], max[u]), across(min[v], max[v])),
                    ((min[u], max[u]), across(max[v], min[v])),
                    (across(min[u], max[u]), (min[v], max[v])),
                    (across(max[u], min[u]), (min[v], max[v])),
                ] {
                    let corner = |a: f32, b: f32| {
                        let mut at = [0.0; 3];
                        (at[axis], at[u], at[v]) = (plane, a, b);
                        Vertex {
                            position: V3f {
                                x: at[0],
                                y: at[1],
                                z: at[2],
                            },
                            uv: [0.0, 0.0],
                            color: [1.0; 3],
                        }
                    };
                    mesh.faces.push(Face {
                        corners: [
                            corner(along_u.0, along_v.0),
                            corner(along_u.1, along_v.0),
                            corner(along_u.1, along_v.1),
                            corner(along_u.0, along_v.1),
                        ],
                        texture,
                        backface_culling: false,
                        alpha: AlphaMode::Opaque,
                        other_diagonal: false,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_gets_thin_lines_along_its_edges() {
        let v = |x| V3f { x, y: x, z: x };
        let mut mesh = Mesh::default();
        outline(&mut mesh, &[], v(0.0));
        assert_eq!(mesh, Mesh::default());
        let node = Aabb {
            min: v(1.5),
            max: v(2.5),
        };
        outline(&mut mesh, &[node], v(0.0));
        assert_eq!((mesh.textures.len(), mesh.faces.len()), (1, 24));
        for face in &mesh.faces {
            let spread = |of: fn(&V3f) -> f32| {
                let all = face.corners.map(|c| of(&c.position));
                all.iter().fold(f32::MIN, |a, &b| a.max(b))
                    - all.iter().fold(f32::MAX, |a, &b| a.min(b))
            };
            let mut sides = [spread(|p| p.x), spread(|p| p.y), spread(|p| p.z)];
            sides.sort_by(f32::total_cmp);
            // flat, narrow, and as long as the edge
            assert!(sides[0] < 1e-6 && sides[1] < 0.02 && sides[2] > 1.0);
        }
    }
}
