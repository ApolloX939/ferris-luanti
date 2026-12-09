//! Blitz3D B3D, as Luanti reads it (`CB3DMeshFileLoader`).

use std::collections::HashMap;

use super::skeleton::{Binding, Channel, Joint, JointKeys, Rest, Track, Trs, Weights, weigh};
use super::{MAX_JOINTS, MAX_TRIANGLES, Model, ModelVertex, Part, Placing, smooth_normals, unit};

/// The most corners a file may have.
const MAX_VERTICES: usize = 3 * MAX_TRIANGLES;
/// The most nodes may be nested in one another.
const MAX_DEPTH: usize = 64;
/// A texture flag: it uses the second set of texture positions.
const SECOND_SET: i32 = 65_536;

/// What is left to read of a chunk.
#[derive(Clone, Copy)]
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (first, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*first)
    }

    fn int(&mut self) -> Option<i32> {
        self.take().map(i32::from_le_bytes)
    }

    fn floats<const N: usize>(&mut self) -> Option<[f32; N]> {
        let mut values = [0.0; N];
        for value in &mut values {
            let read = f32::from_le_bytes(self.take()?);
            *value = if read.is_finite() { read } else { 0.0 };
        }
        Some(values)
    }

    /// Text up to a zero byte.
    fn text(&mut self) -> Option<String> {
        let end = self.0.iter().position(|&b| b == 0)?;
        let text = String::from_utf8_lossy(&self.0[..end]).into_owned();
        self.0 = &self.0[end + 1..];
        Some(text)
    }

    /// The next chunk: its name and what is in it.
    fn chunk(&mut self) -> Option<([u8; 4], Bytes<'a>)> {
        let name = self.take()?;
        let size = usize::try_from(self.int()?).ok()?;
        let (inside, rest) = self.0.split_at_checked(size)?;
        self.0 = rest;
        Some((name, Bytes(inside)))
    }
}

#[derive(Default)]
struct Reader {
    /// Each texture's flags and scale.
    textures: Vec<(i32, [f32; 2])>,
    /// Each brush's scale of texture positions.
    brushes: Vec<Option<[f32; 2]>>,
    vertices: Vec<ModelVertex>,
    parts: Vec<Part>,
    /// How many sets of triangles there have been, used or not.
    sets: usize,
    triangles: usize,
    /// Whether anything in it can move: weights or key frames.
    moves: bool,
    joints: Vec<Joint>,
    /// Where the corners of the last mesh begin.
    mesh: usize,
    /// Which corner each bone weighs on, and how much.
    weights: Vec<(usize, usize, f32)>,
    /// Which corner of the file each corner of each part is.
    sources: Vec<Vec<usize>>,
    /// The one animation, if there are any keys.
    track: Option<Track>,
}

impl Reader {
    fn textures(&mut self, mut bytes: Bytes<'_>) -> Option<()> {
        while !bytes.0.is_empty() {
            bytes.text()?;
            let flags = bytes.int()?;
            bytes.int()?;
            let [_, _, x, y, _] = bytes.floats()?;
            self.textures.push((flags, [x, y]));
        }
        Some(())
    }

    fn brushes(&mut self, mut bytes: Bytes<'_>) -> Option<()> {
        let count = usize::try_from(bytes.int()?).ok()?;
        while !bytes.0.is_empty() {
            bytes.text()?;
            bytes.floats::<5>()?;
            bytes.int()?;
            bytes.int()?;
            let mut used = [None; 4];
            for i in 0..count {
                let id = bytes.int()?;
                if let Some(slot) = used.get_mut(i) {
                    *slot = usize::try_from(id)
                        .ok()
                        .and_then(|id| self.textures.get(id).copied());
                }
            }
            if used[0].is_some_and(|(flags, _)| flags & SECOND_SET != 0) {
                used.swap(0, 1);
            }
            let first = used.into_iter().flatten().next();
            self.brushes.push(first.map(|(_, scale)| scale));
        }
        Some(())
    }

    fn node(
        &mut self,
        mut bytes: Bytes<'_>,
        parent: &Placing,
        within: Option<usize>,
        depth: usize,
    ) -> Option<()> {
        if depth > MAX_DEPTH || self.joints.len() >= MAX_JOINTS {
            return None;
        }
        let name = bytes.text()?;
        let moved = bytes.floats()?;
        let scale = bytes.floats()?;
        // written w, x, y, z
        let [w, x, y, z] = bytes.floats()?;
        let turn = [x, y, z, w];
        let rest = Trs { moved, turn, scale };
        let placing = parent.within(&rest.placing());
        let joint = self.joints.len();
        self.joints.push(Joint {
            name,
            parent: within,
            rest: Rest::Parts(rest),
            inverse_bind: None,
        });
        while !bytes.0.is_empty() {
            let (name, mut inside) = bytes.chunk()?;
            match &name {
                b"NODE" => self.node(inside, &placing, Some(joint), depth + 1)?,
                b"MESH" => self.mesh(inside, &placing)?,
                // vertex and weight pairs
                b"BONE" => {
                    while !inside.0.is_empty() {
                        let corner = usize::try_from(inside.int()?).ok()?;
                        let corner = self.mesh.checked_add(corner)?;
                        let [weight] = inside.floats()?;
                        if corner >= self.vertices.len() || self.weights.len() >= MAX_VERTICES * 4 {
                            return None;
                        }
                        if weight > 0.0 {
                            self.weights.push((corner, joint, weight));
                            self.moves = true;
                        }
                    }
                }
                // flags, then frames if it has any
                b"KEYS" => self.keys(inside, joint)?,
                _ => {}
            }
        }
        Some(())
    }

    /// Key frames of a joint. Luanti heeds only a joint's first set.
    fn keys(&mut self, mut bytes: Bytes<'_>, joint: usize) -> Option<()> {
        let flags = bytes.int()?;
        self.moves |= !bytes.0.is_empty();
        let mut keys = JointKeys {
            joint,
            moved: Channel::default(),
            turn: Channel::default(),
            scale: Channel::default(),
        };
        while !bytes.0.is_empty() {
            // counted from 1 in the file, from 0 in Luanti
            let frame = (bytes.int()?.max(1) - 1) as f32;
            let before = bytes.0.len();
            if flags & 1 != 0 {
                keys.moved.push(frame, bytes.floats()?);
            }
            if flags & 2 != 0 {
                keys.scale.push(frame, bytes.floats()?);
            }
            if flags & 4 != 0 {
                let [w, x, y, z] = bytes.floats()?;
                keys.turn.push(frame, [x, y, z, w]);
            }
            // flags for nothing would leave frame numbers alone to be read
            if bytes.0.len() == before {
                break;
            }
        }
        let track = self.track.get_or_insert_with(Track::default);
        if track.joints.last().is_none_or(|last| last.joint != joint) {
            track.joints.push(keys);
        }
        Some(())
    }

    fn mesh(&mut self, mut bytes: Bytes<'_>, placing: &Placing) -> Option<()> {
        bytes.int()?;
        let first = self.vertices.len();
        self.mesh = first;
        let mut faced = false;
        while !bytes.0.is_empty() {
            let (name, inside) = bytes.chunk()?;
            match &name {
                b"VRTS" => faced = self.corners(inside, placing)?,
                b"TRIS" => self.part(inside, first, faced)?,
                _ => {}
            }
        }
        Some(())
    }

    /// Reads corners; says whether they came with normals.
    fn corners(&mut self, mut bytes: Bytes<'_>, placing: &Placing) -> Option<bool> {
        let flags = bytes.int()?;
        let sets = usize::try_from(bytes.int()?).ok().filter(|&n| n < 3)?;
        let each = usize::try_from(bytes.int()?).ok().filter(|&n| n < 4)?;
        while !bytes.0.is_empty() {
            if self.vertices.len() >= MAX_VERTICES {
                return None;
            }
            let position = bytes.floats()?;
            let normal = if flags & 1 != 0 {
                bytes.floats()?
            } else {
                [0.0; 3]
            };
            if flags & 2 != 0 {
                bytes.floats::<4>()?;
            }
            let mut uv = [0.0; 2];
            for set in 0..sets {
                for i in 0..each {
                    let [value] = bytes.floats()?;
                    let wanted = (set == 0 && each >= 2).then(|| uv.get_mut(i));
                    if let Some(slot) = wanted.flatten() {
                        *slot = value;
                    }
                }
            }
            self.vertices.push(ModelVertex {
                position: placing.point(position),
                normal: unit(placing.direction(normal)),
                uv,
            });
        }
        Some(flags & 1 != 0)
    }

    /// A set of triangles of the corners from `first` on.
    fn part(&mut self, mut bytes: Bytes<'_>, first: usize, faced: bool) -> Option<()> {
        let brush = bytes.int()?;
        let scale = match usize::try_from(brush) {
            Ok(brush) => *self.brushes.get(brush)?,
            Err(_) if brush == -1 => None,
            Err(_) => return None,
        };
        let texture = self.sets;
        self.sets += 1;
        let mut part = Part {
            texture,
            vertices: Vec::new(),
            triangles: Vec::new(),
            binding: Default::default(),
        };
        let mut used = HashMap::new();
        let mut sources = Vec::new();
        while !bytes.0.is_empty() {
            self.triangles += 1;
            if self.triangles > MAX_TRIANGLES {
                return None;
            }
            let mut triangle = [0; 3];
            for corner in &mut triangle {
                let index = first.checked_add(usize::try_from(bytes.int()?).ok()?)?;
                let mut vertex = *self.vertices.get(index)?;
                if let Some([x, y]) = scale {
                    vertex.uv = [vertex.uv[0] * x, vertex.uv[1] * y];
                }
                *corner = *used.entry(index).or_insert_with(|| {
                    part.vertices.push(vertex);
                    sources.push(index);
                    part.vertices.len() - 1
                });
            }
            part.triangles.push(triangle);
        }
        if !faced {
            smooth_normals(&mut part);
        }
        if !part.triangles.is_empty() {
            self.parts.push(part);
            self.sources.push(sources);
        }
        Some(())
    }
}

impl Reader {
    /// Gives each part's corners the bones that weigh on them.
    fn bind(&mut self) {
        if self.weights.is_empty() {
            return;
        }
        let mut corners = vec![Weights::default(); self.vertices.len()];
        for &(corner, joint, weight) in &self.weights {
            weigh(&mut corners[corner], joint, weight);
        }
        for (part, sources) in self.parts.iter_mut().zip(&self.sources) {
            let weights: Vec<Weights> = sources.iter().map(|&i| corners[i]).collect();
            if weights.iter().flatten().any(|w| w.1 > 0.0) {
                part.binding = Binding::Weighted(weights);
            }
        }
    }
}

pub(super) fn load(bytes: &[u8]) -> Option<Model> {
    let (name, mut inside) = Bytes(bytes).chunk()?;
    if &name != b"BB3D" {
        return None;
    }
    inside.int()?;
    let mut reader = Reader::default();
    while !inside.0.is_empty() {
        let (name, chunk) = inside.chunk()?;
        match &name {
            b"TEXS" => reader.textures(chunk)?,
            b"BRUS" => reader.brushes(chunk)?,
            b"NODE" => reader.node(chunk, &Placing::NONE, None, 0)?,
            _ => {}
        }
    }
    reader.bind();
    (!reader.parts.is_empty()).then_some(Model {
        nodes_per_unit: if reader.moves { 0.1 } else { 1.0 },
        parts: reader.parts,
        joints: reader.joints,
        tracks: reader.track.into_iter().collect(),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use ferris_luanti_proto::object::TrackId;

    use super::super::{MAX_JOINTS, Playing, Pose};
    use super::*;

    fn chunk(name: &str, body: &[u8]) -> Vec<u8> {
        let mut out = name.as_bytes().to_vec();
        out.extend((body.len() as i32).to_le_bytes());
        out.extend(body);
        out
    }

    fn ints(values: &[i32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn floats(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// A node: where it is, its scale, its rotation as w, x, y, z, and what
    /// is in it.
    fn node(at: [f32; 3], scale: [f32; 3], turn: [f32; 4], inside: &[Vec<u8>]) -> Vec<u8> {
        let mut body = b"name\0".to_vec();
        body.extend(floats(&at));
        body.extend(floats(&scale));
        body.extend(floats(&turn));
        body.extend(inside.concat());
        chunk("NODE", &body)
    }

    fn plain(inside: &[Vec<u8>]) -> Vec<u8> {
        node([0.0; 3], [1.0; 3], [1.0, 0.0, 0.0, 0.0], inside)
    }

    /// Corners with a position and a texture position each.
    fn corners() -> Vec<u8> {
        let mut body = ints(&[0, 1, 2]);
        body.extend(floats(&[1.0, 0.0, 0.0, 0.0, 0.0]));
        body.extend(floats(&[0.0, 1.0, 0.0, 0.5, 0.0]));
        body.extend(floats(&[0.0, 0.0, 0.0, 0.5, 1.0]));
        chunk("VRTS", &body)
    }

    fn triangles(brush: i32, indices: &[i32]) -> Vec<u8> {
        let mut body = ints(&[brush]);
        body.extend(ints(indices));
        chunk("TRIS", &body)
    }

    fn mesh(inside: &[Vec<u8>]) -> Vec<u8> {
        let mut body = ints(&[-1]);
        body.extend(inside.concat());
        chunk("MESH", &body)
    }

    fn file(inside: &[Vec<u8>]) -> Vec<u8> {
        let mut body = ints(&[1]);
        body.extend(inside.concat());
        chunk("BB3D", &body)
    }

    fn triangle() -> Vec<u8> {
        mesh(&[corners(), triangles(-1, &[0, 1, 2])])
    }

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 0.001)
    }

    #[test]
    fn a_mesh_is_read_with_its_triangles_and_made_up_normals() {
        let model = load(&file(&[plain(&[triangle()])])).unwrap();
        let part = &model.parts[0];
        assert_eq!(part.triangles, [[0, 1, 2]]);
        assert_eq!(part.vertices[1].position, [0.0, 1.0, 0.0]);
        assert_eq!(part.vertices[1].uv, [0.5, 0.0]);
        for vertex in &part.vertices {
            assert!(near(vertex.normal, [0.0, 0.0, 1.0]), "{vertex:?}");
        }
        // a still model counts a unit as a node
        assert_eq!(model.nodes_per_unit, 1.0);
    }

    #[test]
    fn a_node_places_scales_and_turns_what_is_in_it() {
        // a quarter turn about y, which Luanti takes the other way round
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let inner = node(
            [0.0; 3],
            [2.0, 1.0, 1.0],
            [half, 0.0, half, 0.0],
            &[triangle()],
        );
        let outer = node([0.0, 2.0, 0.0], [1.0; 3], [1.0, 0.0, 0.0, 0.0], &[inner]);
        let model = load(&file(&[outer])).unwrap();
        let part = &model.parts[0];
        assert!(near(part.vertices[0].position, [0.0, 2.0, 2.0]), "{part:?}");
        assert!(near(part.vertices[0].normal, [-1.0, 0.0, 0.0]), "{part:?}");
    }

    #[test]
    fn each_set_of_triangles_has_the_next_texture() {
        let two = mesh(&[
            corners(),
            triangles(-1, &[0, 1, 2]),
            triangles(-1, &[2, 1, 0]),
        ]);
        let model = load(&file(&[plain(&[two])])).unwrap();
        let slots: Vec<usize> = model.parts.iter().map(|p| p.texture).collect();
        assert_eq!(slots, [0, 1]);
        assert_eq!(model.parts[1].vertices[0].position, [0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_brushs_texture_scales_the_texture_positions() {
        let mut texture = b"a.png\0".to_vec();
        texture.extend(ints(&[1, 2]));
        texture.extend(floats(&[0.0, 0.0, 2.0, 3.0, 0.0]));
        let mut brush = ints(&[1]);
        brush.extend(b"b\0");
        brush.extend(floats(&[1.0, 1.0, 1.0, 1.0, 0.0]));
        brush.extend(ints(&[1, 0, 0]));
        let model = load(&file(&[
            chunk("TEXS", &texture),
            chunk("BRUS", &brush),
            plain(&[mesh(&[corners(), triangles(0, &[0, 1, 2])])]),
        ]))
        .unwrap();
        assert_eq!(model.parts[0].vertices[2].uv, [1.0, 3.0]);
    }

    #[test]
    fn a_model_that_can_move_counts_ten_units_as_a_node() {
        let mut keys = ints(&[1, 1]);
        keys.extend(floats(&[0.0, 0.0, 0.0]));
        let mut weight = ints(&[0]);
        weight.extend(floats(&[1.0]));
        for moving in [chunk("KEYS", &keys), chunk("BONE", &weight)] {
            let model = load(&file(&[plain(&[triangle(), moving])])).unwrap();
            assert_eq!(model.nodes_per_unit, 0.1);
        }
        // a bone that moves nothing does not count
        let model = load(&file(&[plain(&[triangle(), chunk("BONE", &[])])])).unwrap();
        assert_eq!(model.nodes_per_unit, 1.0);
    }

    #[test]
    fn a_broken_file_is_no_model() {
        let good = file(&[plain(&[triangle()])]);
        // cut off anywhere
        for length in 0..good.len() {
            assert_eq!(load(&good[..length]), None, "{length}");
        }
        // a corner that is not there
        let bad = mesh(&[corners(), triangles(-1, &[0, 1, 3])]);
        assert_eq!(load(&file(&[plain(&[bad])])), None);
        // no triangles at all
        assert_eq!(load(&file(&[plain(&[])])), None);
    }

    #[test]
    fn nodes_nested_too_deep_are_refused() {
        let mut deep = plain(&[triangle()]);
        for _ in 0..100 {
            deep = plain(&[deep]);
        }
        assert_eq!(load(&file(&[deep])), None);
    }

    fn named(name: &str, inside: &[Vec<u8>]) -> Vec<u8> {
        let mut body = name.as_bytes().to_vec();
        body.push(0);
        body.extend(floats(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0]));
        body.extend(inside.concat());
        chunk("NODE", &body)
    }

    fn weights(vertices: &[i32]) -> Vec<u8> {
        let body: Vec<u8> = vertices
            .iter()
            .flat_map(|&v| [ints(&[v]), floats(&[1.0])].concat())
            .collect();
        chunk("BONE", &body)
    }

    /// Keys of where a node is: a frame, counted from 1, and a height.
    fn heights(keys: &[(i32, f32)]) -> Vec<u8> {
        let mut body = ints(&[1]);
        for &(frame, y) in keys {
            body.extend(ints(&[frame]));
            body.extend(floats(&[0.0, y, 0.0]));
        }
        chunk("KEYS", &body)
    }

    fn heights_at(model: &Model, frame: f32) -> Vec<f32> {
        let playing = [Playing {
            track: TrackId::Number(0),
            frames: [0.0, 100.0],
            looping: false,
            start: frame,
            gone: 0.0,
        }];
        let pose = Pose {
            playing: &playing,
            bones: None,
        };
        let parts = model.posed(&pose);
        parts[0].vertices.iter().map(|v| v.position[1]).collect()
    }

    #[test]
    fn bones_move_the_corners_they_weigh_on_by_their_key_frames() {
        let bone = named(
            "arm",
            &[
                weights(&[0, 2]),
                heights(&[(1, 0.0), (11, 10.0)]),
                // only the first set of keys counts
                heights(&[(1, 50.0)]),
            ],
        );
        let model = load(&file(&[plain(&[triangle(), bone])])).unwrap();
        assert_eq!(model.joint("arm"), Some(1));
        // the corners are at 0, 1 and 0; the second is on no bone
        assert_eq!(heights_at(&model, 5.0), [5.0, 1.0, 5.0]);
        assert_eq!(heights_at(&model, 99.0), [10.0, 1.0, 10.0]);
    }

    #[test]
    fn a_weight_on_a_corner_that_is_not_there_breaks_the_file() {
        let bone = named("arm", &[weights(&[3])]);
        assert_eq!(load(&file(&[plain(&[triangle(), bone])])), None);
    }

    #[test]
    fn too_many_joints_are_refused() {
        let mut many = vec![triangle()];
        many.extend(std::iter::repeat_n(plain(&[]), MAX_JOINTS));
        assert_eq!(load(&file(&[plain(&many)])), None);
    }
}
