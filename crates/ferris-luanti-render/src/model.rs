//! 3D model files, read the way Luanti reads them.

/// A corner of a model's triangles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelVertex {
    /// Where it is, in the file's units, in Luanti's directions.
    pub position: [f32; 3],
    /// The way the surface points there.
    pub normal: [f32; 3],
    /// Where in the texture, from its top left.
    pub uv: [f32; 2],
}

/// A piece of a model with one texture.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    /// Which of the textures given with the model it shows.
    pub texture: usize,
    /// The corners.
    pub vertices: Vec<ModelVertex>,
    /// The triangles, each three of `vertices`, clockwise from the front.
    pub triangles: Vec<[usize; 3]>,
}

/// A model read from a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    /// Its pieces.
    pub parts: Vec<Part>,
    /// How many nodes one of the file's units is, when the model is a node.
    pub nodes_per_unit: f32,
}

/// The most triangles a model may have; one of more is refused.
pub const MAX_TRIANGLES: usize = 65_536;

/// Reads a model file, which `name`'s ending says the kind of. `.obj` and `.b3d`
/// are read so far. `None` if it cannot be read.
pub fn load(name: &str, bytes: &[u8]) -> Option<Model> {
    let (_, ending) = name.rsplit_once('.')?;
    match ending.to_ascii_lowercase().as_str() {
        "b3d" => b3d::load(bytes),
        "obj" => obj::load(bytes),
        _ => None,
    }
}

/// The way a triangle faces, if it has any area.
fn facing([a, b, c]: [[f32; 3]; 3]) -> [f32; 3] {
    let one: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
    let two: [f32; 3] = std::array::from_fn(|i| c[i] - a[i]);
    let cross = [
        one[1] * two[2] - one[2] * two[1],
        one[2] * two[0] - one[0] * two[2],
        one[0] * two[1] - one[1] * two[0],
    ];
    let length = cross.iter().map(|v| v * v).sum::<f32>().sqrt();
    if length > 0.0 {
        cross.map(|v| v / length)
    } else {
        [0.0; 3]
    }
}

mod b3d;
mod obj;

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// A square facing +z, a unit across.
    const SQUARE: &str = "
# a comment
v 0 0 0
v 1 0 0
v 1 1 0
v 0 1 0
vt 0 0
vt 1 0
vt 1 1
vt 0 1
vn 0 0 1
";

    fn obj(text: &str) -> Option<Model> {
        load("shape.obj", text.as_bytes())
    }

    fn square(faces: &str) -> Model {
        obj(&format!("{SQUARE}{faces}")).unwrap()
    }

    #[test]
    fn obj_is_mirrored_and_its_textures_run_downward() {
        let model = square("f 1/1/1 2/2/1 3/3/1 4/4/1\n");
        assert_eq!(model.parts.len(), 1);
        let part = &model.parts[0];
        assert_eq!(part.texture, 0);
        let positions: Vec<[f32; 3]> = part.vertices.iter().map(|v| v.position).collect();
        assert_eq!(
            positions,
            [
                [0.0, 0.0, 0.0],
                [-1.0, 0.0, 0.0],
                [-1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0]
            ]
        );
        assert_eq!(part.vertices[0].uv, [0.0, 1.0]);
        assert_eq!(part.vertices[2].uv, [1.0, 0.0]);
        assert_eq!(part.vertices[0].normal, [0.0, 0.0, 1.0]);
        // a fan of triangles, each wound the other way
        assert_eq!(part.triangles, [[2, 1, 0], [3, 2, 0]]);
        assert_eq!(model.nodes_per_unit, 1.0);
    }

    #[test]
    fn indices_may_count_from_the_end_and_leave_parts_out() {
        let model = square("f -4//-1 -3//-1 -2//-1\n");
        let part = &model.parts[0];
        assert_eq!(part.vertices[1].position, [-1.0, 0.0, 0.0]);
        assert_eq!(part.vertices[1].uv, [0.0, 0.0]);
        assert_eq!(part.vertices[1].normal, [0.0, 0.0, 1.0]);
    }

    #[test]
    fn missing_normals_are_worked_out() {
        let model = square("f 1 2 3\n");
        for vertex in &model.parts[0].vertices {
            assert_eq!(vertex.normal, [0.0, 0.0, 1.0]);
        }
    }

    /// The texture slot and number of triangles of each part.
    fn parts(faces: &str) -> Vec<(usize, usize)> {
        let model = square(faces);
        model
            .parts
            .iter()
            .map(|p| (p.texture, p.triangles.len()))
            .collect()
    }

    #[test]
    fn groups_are_parts_each_with_the_next_texture() {
        let faces = "g a\nf 1 2 3\ng b\nf 1 2 3\ng a\nf 1 2 3\n";
        assert_eq!(parts(faces), [(0, 2), (1, 1)]);
    }

    #[test]
    fn a_material_named_in_a_group_always_starts_a_part() {
        // as Luanti does, which reads no material files
        let faces = "g a\nusemtl x\nf 1 2 3\nusemtl y\nf 1 2 3\nusemtl x\nf 1 2 3\n";
        assert_eq!(parts(faces), [(0, 1), (1, 1), (2, 1)]);
    }

    #[test]
    fn materials_without_groups_make_no_parts() {
        let faces = "usemtl x\nf 1 2 3\nusemtl y\nf 1 2 3\n";
        assert_eq!(parts(faces), [(0, 2)]);
    }

    #[test]
    fn a_broken_file_is_no_model() {
        for faces in ["f 1 2 9\n", "f 1 2\n", ""] {
            assert_eq!(obj(&format!("{SQUARE}{faces}")), None, "{faces:?}");
        }
        assert_eq!(load("shape.xyz", b"v 0 0 0"), None);
    }

    #[test]
    fn a_model_of_too_many_triangles_is_refused() {
        let faces = "f 1 2 3\n".repeat(MAX_TRIANGLES + 1);
        assert_eq!(obj(&format!("{SQUARE}{faces}")), None);
    }
}
