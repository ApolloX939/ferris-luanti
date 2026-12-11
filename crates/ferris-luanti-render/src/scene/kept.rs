//! The world's faces kept block by block, so that a change to the map has
//! only the faces near it made again.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ferris_luanti_proto::content::ContentFeatures;
use ferris_luanti_proto::map::{MapBlock, Node};
use ferris_luanti_proto::wire::V3s16;

use super::light::{Kind, Light, Lighter};
use super::{Builder, Map, Mesh, Texture, mesh, objects};
use crate::image::Rgba;

/// How near the side of its block a node has to be for a change to it to
/// show in the block over that side.
const REACH: usize = 2;

/// What of a world has been made into faces, for [`of_world_kept`]. It is good
/// for one server's definitions and media only, and for one way of reading
/// the definitions: start a new one where either changes.
#[derive(Default)]
pub struct Chunks {
    light: Option<Light>,
    blocks: HashMap<V3s16, Chunk>,
    kinds: HashMap<u16, Kind>,
    models: objects::Models,
    palettes: HashMap<String, Option<Vec<Rgba>>>,
}

/// The faces of one block, and the nodes they were made from.
struct Chunk {
    nodes: Vec<Node>,
    mesh: Mesh,
    /// How many of the faces models may make are among them.
    modeled: usize,
}

impl Chunks {
    /// The blocks whose faces are no longer what `blocks` give.
    fn stale(&self, blocks: &[(V3s16, &MapBlock)]) -> HashSet<V3s16> {
        let mut stale = HashSet::new();
        let mut mark = |at: V3s16, along: [&[i16]; 3]| {
            for &x in along[0] {
                for &y in along[1] {
                    for &z in along[2] {
                        stale.insert(V3s16 {
                            x: at.x.saturating_add(x),
                            y: at.y.saturating_add(y),
                            z: at.z.saturating_add(z),
                        });
                    }
                }
            }
        };
        const ALL: &[i16] = &[-1, 0, 1];
        for &(at, block) in blocks {
            let Some(chunk) = self.blocks.get(&at) else {
                mark(at, [ALL; 3]);
                continue;
            };
            if chunk.nodes == block.nodes() {
                continue;
            }
            let changed = chunk.nodes.iter().zip(block.nodes()).enumerate();
            for (index, _) in changed.filter(|(_, (old, new))| old != new) {
                let toward = |at: usize| -> &[i16] {
                    if at < REACH {
                        &[-1, 0]
                    } else if at >= 16 - REACH {
                        &[0, 1]
                    } else {
                        &[0]
                    }
                };
                let along = [index % 16, index / 16 % 16, index / 256].map(toward);
                mark(at, along);
            }
        }
        // what is gone no longer hides or lights what was beside it
        let here: HashSet<V3s16> = blocks.iter().map(|&(at, _)| at).collect();
        for &at in self.blocks.keys().filter(|at| !here.contains(at)) {
            mark(at, [ALL; 3]);
        }
        stale
    }
}

/// As [`super::of_world`] with no objects, making again only the faces that
/// `chunks` does not already hold. Also gives how many blocks were made.
pub fn of_world_kept(
    chunks: &mut Chunks,
    blocks: &[(V3s16, &MapBlock)],
    mut definition: impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
    media: &mut dyn FnMut(&str) -> Option<Vec<u8>>,
    light: Light,
) -> (Mesh, usize) {
    // another light colors every face anew
    if chunks.light.replace(light) != Some(light) {
        chunks.blocks.clear();
    }
    let stale = chunks.stale(blocks);
    chunks
        .blocks
        .retain(|at, _| !stale.contains(at) && blocks.iter().any(|(here, _)| here == at));
    let new: Vec<_> = blocks
        .iter()
        .copied()
        .filter(|(at, _)| !chunks.blocks.contains_key(at))
        .collect();
    let map = Map::of(blocks);
    let mut lighter = Lighter::new(light, &new, &mut definition);
    // the blocks beside the new ones may have kinds of nodes they have not
    lighter.learn(&mut chunks.kinds);
    let modeled: usize = chunks.blocks.values().map(|chunk| chunk.modeled).sum();
    let mut built = Builder {
        mesh: Mesh::default(),
        textures: HashMap::new(),
        map: &map,
        lighter,
        model_faces: mesh::MAX_MODEL_FACES.saturating_sub(modeled),
        models: std::mem::take(&mut chunks.models),
        palettes: std::mem::take(&mut chunks.palettes),
    };
    for &(at, block) in &new {
        let before = built.model_faces;
        built.block(at, block, &mut definition, media);
        let chunk = Chunk {
            nodes: block.nodes().to_vec(),
            mesh: std::mem::take(&mut built.mesh),
            modeled: before - built.model_faces,
        };
        built.textures.clear();
        chunks.blocks.insert(at, chunk);
    }
    chunks.models = built.models;
    chunks.palettes = built.palettes;
    (joined(blocks, &chunks.blocks), new.len())
}

/// The faces of all the blocks in one mesh.
fn joined(blocks: &[(V3s16, &MapBlock)], chunks: &HashMap<V3s16, Chunk>) -> Mesh {
    let mut whole = Mesh::default();
    let mut textures: HashMap<&Texture, usize> = HashMap::new();
    let faces = chunks.values().map(|chunk| chunk.mesh.faces.len()).sum();
    whole.faces.reserve(faces);
    for chunk in blocks.iter().filter_map(|(at, _)| chunks.get(at)) {
        let numbers: Vec<usize> = chunk
            .mesh
            .textures
            .iter()
            .map(|texture| {
                *textures.entry(texture).or_insert_with(|| {
                    whole.textures.push(texture.clone());
                    whole.textures.len() - 1
                })
            })
            .collect();
        whole.faces.extend(chunk.mesh.faces.iter().map(|face| {
            let mut face = face.clone();
            face.texture = numbers[face.texture];
            face
        }));
    }
    whole
}

#[cfg(test)]
mod tests {
    use ferris_luanti_proto::content::CONTENT_AIR;

    use super::*;
    use crate::camera::Camera;
    use crate::scene::of_world;
    use crate::scene::tests::{STONE, at, definition};

    /// Each face with its texture's name, in an order of its own.
    fn faces(mesh: &Mesh) -> Vec<String> {
        let mut faces: Vec<String> = mesh
            .faces
            .iter()
            .map(|face| {
                let name = &mesh.textures[face.texture].name;
                format!("{name} {:?}", face.corners)
            })
            .collect();
        faces.sort();
        faces
    }

    fn whole(blocks: &[(V3s16, &MapBlock)]) -> Vec<String> {
        let camera = Camera::at(Default::default());
        let nothing = &mut |_: &str| None;
        let mesh = of_world(
            blocks,
            &[],
            &camera,
            definition,
            &mut |_| None,
            nothing,
            Light::Full,
        );
        faces(&mesh)
    }

    #[test]
    fn only_the_blocks_a_change_shows_in_are_made_again() {
        let mut kept = Chunks::default();
        let stones = MapBlock::filled(Node::new(STONE));
        let (mut left, right, far) = (stones.clone(), stones.clone(), stones);
        let (a, b, c) = (at(0, 0, 0), at(1, 0, 0), at(5, 0, 0));
        let mut made = |blocks: &[(V3s16, &MapBlock)]| {
            let nothing = &mut |_: &str| None;
            let (mesh, made) = of_world_kept(&mut kept, blocks, definition, nothing, Light::Full);
            assert_eq!(faces(&mesh), whole(blocks));
            made
        };
        let all = [(a, &left), (b, &right), (c, &far)];
        assert_eq!(made(&all), 3);
        assert_eq!(made(&all), 0);
        // in the middle of a block, it shows nowhere else
        left.set_node(at(8, 8, 8), Node::new(CONTENT_AIR));
        assert_eq!(made(&[(a, &left), (b, &right), (c, &far)]), 1);
        // at its side, in the block over that side too
        left.set_node(at(15, 8, 8), Node::new(CONTENT_AIR));
        assert_eq!(made(&[(a, &left), (b, &right), (c, &far)]), 2);
        // a block that is gone uncovers its neighbor
        assert_eq!(made(&[(a, &left), (c, &far)]), 1);
    }
}
