//! Wavefront OBJ, as Luanti reads it (`COBJMeshFileLoader`).

use super::{MAX_TRIANGLES, Model, ModelVertex, Part, facing};

/// A part being gathered.
#[derive(Default)]
struct Piece {
    group: String,
    vertices: Vec<ModelVertex>,
    triangles: Vec<[usize; 3]>,
    /// Whether some corner had no normal.
    unfaced: bool,
}

/// The numbers after a line's keyword; what is missing or not a number is 0.
fn numbers<'a, const N: usize>(words: impl Iterator<Item = &'a str>) -> [f32; N] {
    let mut found = [0.0; N];
    for (slot, word) in found.iter_mut().zip(words) {
        *slot = word
            .parse()
            .ok()
            .filter(|v: &f32| v.is_finite())
            .unwrap_or(0.0);
    }
    found
}

/// The entry a face names: counted from 1, or from the end if negative.
fn entry<T: Copy>(list: &[T], word: Option<&str>) -> Option<T> {
    let number: i64 = word?.parse().ok()?;
    let index = if number < 0 {
        i64::try_from(list.len()).ok()? + number
    } else {
        number - 1
    };
    list.get(usize::try_from(index).ok()?).copied()
}

pub(super) fn load(bytes: &[u8]) -> Option<Model> {
    let text = String::from_utf8_lossy(bytes);
    let (mut positions, mut normals, mut uvs) = (Vec::new(), Vec::new(), Vec::new());
    let mut pieces = vec![Piece::default()];
    let mut current = 0;
    let (mut group, mut material) = (String::new(), String::new());
    let mut changed = false;
    let mut triangles = 0;
    for line in text.split(['\n', '\r']) {
        let mut words = line.split_ascii_whitespace();
        match words.next() {
            // x is mirrored, and textures are counted from the top
            Some("v") => {
                let [x, y, z] = numbers(words);
                positions.push([-x, y, z]);
            }
            Some("vn") => {
                let [x, y, z] = numbers(words);
                normals.push([-x, y, z]);
            }
            Some("vt") => {
                let [u, v] = numbers(words);
                uvs.push([u, 1.0 - v]);
            }
            Some("g") => {
                group = words.next().unwrap_or("default").to_string();
                changed = true;
            }
            Some("usemtl") => {
                material = words.next().unwrap_or_default().to_string();
                changed = true;
            }
            Some("f") => {
                // Luanti reads no material files, so a named material is
                // never one it has: in a group it starts a new part, and
                // outside one it changes nothing
                if std::mem::take(&mut changed) {
                    let known = material
                        .is_empty()
                        .then(|| pieces.iter().position(|p| p.group == group))
                        .flatten();
                    if let Some(known) = known {
                        current = known;
                    } else if !group.is_empty() {
                        current = pieces.len();
                        pieces.push(Piece {
                            group: group.clone(),
                            ..Piece::default()
                        });
                    }
                }
                let piece = &mut pieces[current];
                let first = piece.vertices.len();
                for word in words {
                    let mut indices = word.split('/');
                    let position = entry(&positions, indices.next())?;
                    let uv = entry(&uvs, indices.next()).unwrap_or_default();
                    let normal = entry(&normals, indices.next());
                    piece.unfaced |= normal.is_none();
                    piece.vertices.push(ModelVertex {
                        position,
                        normal: normal.unwrap_or_default(),
                        uv,
                    });
                }
                let corners = piece.vertices.len() - first;
                if corners < 3 {
                    return None;
                }
                triangles += corners - 2;
                if triangles > MAX_TRIANGLES {
                    return None;
                }
                for i in 1..corners - 1 {
                    piece.triangles.push([first + i + 1, first + i, first]);
                }
            }
            _ => {}
        }
    }
    let parts: Vec<Part> = pieces
        .into_iter()
        .filter(|piece| !piece.triangles.is_empty())
        .enumerate()
        .map(|(texture, mut piece)| {
            // a first normal of no length means none of them can be trusted
            let blank = piece
                .triangles
                .first()
                .is_some_and(|t| piece.vertices[t[2]].normal == [0.0; 3]);
            if piece.unfaced || blank {
                for triangle in &piece.triangles {
                    let normal = facing(triangle.map(|i| piece.vertices[i].position));
                    for &i in triangle {
                        piece.vertices[i].normal = normal;
                    }
                }
            }
            Part {
                texture,
                vertices: piece.vertices,
                triangles: piece.triangles,
                binding: Default::default(),
            }
        })
        .collect();
    (!parts.is_empty()).then_some(Model {
        parts,
        nodes_per_unit: 1.0,
        joints: Vec::new(),
        tracks: Vec::new(),
    })
}
