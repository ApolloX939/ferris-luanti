//! glTF 2.0, `.gltf` and `.glb`, as Luanti reads it (`CGLTFMeshFileLoader`).
//!
//! glTF is right-handed and Luanti left-handed: z is negated and triangles
//! are wound the other way.

use base64::Engine as _;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use serde_json::Value;

use super::skeleton::{Binding, Channel, Joint, JointKeys, Rest, Track, Trs, Turn, Weights, weigh};
use super::{MAX_JOINTS, MAX_TRIANGLES, Model, ModelVertex, Part, Placing, smooth_normals, unit};

/// The most corners a file may have.
const MAX_VERTICES: usize = 3 * MAX_TRIANGLES;
/// A part has fewer corners than this.
const PART_VERTICES: usize = 65_535;
/// The most key frames a file may have, all told.
const MAX_KEYS: usize = 1 << 20;
/// What a buffer's data may be given as in the document itself.
const DATA_URIS: [&str; 2] = [
    "data:application/octet-stream;base64,",
    "data:application/gltf-buffer;base64,",
];
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// The kinds of number in a buffer.
const U8: u64 = 5121;
const U16: u64 = 5123;
const U32: u64 = 5125;
const F32: u64 = 5126;

/// A whole number that may be left out, in which case it is zero.
fn offset(value: &Value) -> Option<usize> {
    if value.is_null() {
        Some(0)
    } else {
        index(value)
    }
}

fn index(value: &Value) -> Option<usize> {
    usize::try_from(value.as_u64()?).ok()
}

/// So many numbers, or `default` if there are none given.
fn numbers<const N: usize>(value: &Value, default: [f32; N]) -> Option<[f32; N]> {
    if value.is_null() {
        return Some(default);
    }
    let given = value.as_array().filter(|a| a.len() == N)?;
    let mut out = default;
    for (to, from) in out.iter_mut().zip(given) {
        *to = from.as_f64()? as f32;
    }
    Some(out)
}

/// A point or direction in Luanti's directions: z the other way.
fn mirrored([x, y, z]: [f32; 3]) -> [f32; 3] {
    [x, y, -z]
}

/// A turn in Luanti's directions and way of writing it.
fn turned([x, y, z, w]: Turn) -> Turn {
    [x, y, -z, w]
}

/// A matrix given by columns, in Luanti's directions.
fn matrix(m: [f32; 16]) -> Placing {
    let sign = |i: usize| if i == 2 { -1.0 } else { 1.0 };
    Placing {
        rows: std::array::from_fn(|r| std::array::from_fn(|c| m[c * 4 + r] * sign(r) * sign(c))),
        moved: mirrored([m[12], m[13], m[14]]),
    }
}

/// Puts keys into a channel, unless it has some already.
fn fill<T: Copy>(
    channel: &mut Channel<T>,
    steps: bool,
    times: &[f64],
    values: &[T],
    convert: impl Fn(T) -> T,
) {
    if !channel.frames.is_empty() {
        return;
    }
    channel.steps = steps;
    for (&time, &value) in times.iter().zip(values) {
        channel.push(time as f32, convert(value));
    }
}

/// Where a node is within its parent.
fn rest(node: &Value) -> Option<Rest> {
    Some(if node["matrix"].is_null() {
        Rest::Parts(Trs {
            moved: mirrored(numbers(&node["translation"], [0.0; 3])?),
            turn: turned(numbers(&node["rotation"], [0.0, 0.0, 0.0, 1.0])?),
            scale: numbers(&node["scale"], [1.0; 3])?,
        })
    } else {
        Rest::Whole(matrix(numbers(&node["matrix"], [0.0; 16])?))
    })
}

/// The nodes as joints, each after the one it is in.
struct Joints {
    joints: Vec<Joint>,
    /// Which joint each node is, if it can be reached.
    of_node: Vec<Option<usize>>,
    /// The meshes, in the order Luanti comes to them: which, its node's joint
    /// and where that is, and its skin.
    meshes: Vec<(usize, usize, Placing, Option<usize>)>,
}

struct Document {
    json: Value,
    buffers: Vec<Vec<u8>>,
}

impl Document {
    fn new(text: &[u8], mut binary: Option<&[u8]>) -> Option<Self> {
        let json: Value = serde_json::from_slice(text).ok()?;
        if !json["extensionsRequired"].is_null() {
            return None;
        }
        let mut buffers = Vec::new();
        for buffer in json["buffers"].as_array()? {
            let length = index(&buffer["byteLength"])?;
            let mut data = match (binary.take(), buffer["uri"].as_str()) {
                // the first buffer of a binary file, which may be padded
                (Some(binary), None) if binary.len() <= length.saturating_add(3) => binary.to_vec(),
                (None, Some(uri)) => {
                    let encoded = DATA_URIS.iter().find_map(|p| uri.strip_prefix(p))?;
                    BASE64.decode(encoded).ok()?
                }
                _ => return None,
            };
            if data.len() < length {
                return None;
            }
            data.truncate(length);
            buffers.push(data);
        }
        Some(Self { json, buffers })
    }

    /// The bytes of a view and how far apart its values are, if it says.
    fn view(&self, which: &Value) -> Option<(&[u8], Option<usize>)> {
        let view = self.json["bufferViews"].get(index(which)?)?;
        let buffer = self.buffers.get(index(&view["buffer"])?)?;
        let start = offset(&view["byteOffset"])?;
        let end = start.checked_add(index(&view["byteLength"])?)?;
        let stride = match &view["byteStride"] {
            Value::Null => None,
            given => Some(index(given)?),
        };
        Some((buffer.get(start..end)?, stride))
    }

    /// `count` groups of `width` numbers of a kind, from where `source` says.
    fn read(&self, source: &Value, kind: u64, width: usize, count: usize) -> Option<Vec<f64>> {
        let size = match kind {
            U8 => 1,
            U16 => 2,
            U32 | F32 => 4,
            _ => return None,
        };
        let (bytes, stride) = self.view(&source["bufferView"])?;
        let stride = stride.unwrap_or(size * width);
        let start = offset(&source["byteOffset"])?;
        let mut out = Vec::new();
        for i in 0..count {
            let at = i.checked_mul(stride)?.checked_add(start)?;
            let group = bytes.get(at..at.checked_add(size * width)?)?;
            for number in group.chunks_exact(size) {
                out.push(match *number {
                    [a] => f64::from(a),
                    [a, b] => f64::from(u16::from_le_bytes([a, b])),
                    [a, b, c, d] if kind == U32 => f64::from(u32::from_le_bytes([a, b, c, d])),
                    [a, b, c, d] => {
                        let read = f32::from_le_bytes([a, b, c, d]);
                        f64::from(if read.is_finite() { read } else { 0.0 })
                    }
                    _ => return None,
                });
            }
        }
        Some(out)
    }

    /// An accessor's kind of number and its values, `width` to each; it may
    /// have no more than `limit` of those groups.
    fn values(&self, which: &Value, width: usize, limit: usize) -> Option<(u64, Vec<f64>)> {
        let accessor = self.json["accessors"].get(index(which)?)?;
        let shape = match width {
            1 => "SCALAR",
            2 => "VEC2",
            3 => "VEC3",
            4 => "VEC4",
            16 => "MAT4",
            _ => return None,
        };
        if accessor["type"].as_str()? != shape {
            return None;
        }
        let kind = accessor["componentType"].as_u64()?;
        let count = index(&accessor["count"]).filter(|n| (1..=limit).contains(n))?;
        let mut values = if accessor["bufferView"].is_null() {
            vec![0.0; count * width]
        } else {
            self.read(accessor, kind, width, count)?
        };
        // some of them may be given again
        let sparse = &accessor["sparse"];
        if !sparse.is_null() {
            let changed = index(&sparse["count"]).filter(|&n| n <= count)?;
            let places = &sparse["indices"];
            let places = self.read(places, places["componentType"].as_u64()?, 1, changed)?;
            let new = self.read(&sparse["values"], kind, width, changed)?;
            for (place, new) in places.iter().zip(new.chunks_exact(width)) {
                let at = (*place as usize).checked_mul(width)?;
                values.get_mut(at..at + width)?.copy_from_slice(new);
            }
        }
        Some((kind, values))
    }

    /// The corners of a primitive, mirrored and placed.
    fn corners(&self, attributes: &Value, placing: &Placing) -> Option<Vec<ModelVertex>> {
        let (kind, positions) = self.values(&attributes["POSITION"], 3, PART_VERTICES - 1)?;
        if kind != F32 {
            return None;
        }
        let count = positions.len() / 3;
        let normals = match &attributes["NORMAL"] {
            Value::Null => vec![0.0; positions.len()],
            which => {
                let (kind, normals) = self.values(which, 3, count)?;
                (kind == F32 && normals.len() == positions.len()).then_some(normals)?
            }
        };
        let uvs = match &attributes["TEXCOORD_0"] {
            Value::Null => vec![0.0; count * 2],
            which => {
                let (kind, uvs) = self.values(which, 2, count)?;
                let whole = match kind {
                    U8 => f64::from(u8::MAX),
                    U16 => f64::from(u16::MAX),
                    F32 => 1.0,
                    _ => return None,
                };
                (uvs.len() == count * 2).then(|| uvs.iter().map(|v| v / whole).collect())?
            }
        };
        let (positions, _) = positions.as_chunks::<3>();
        let (normals, _) = normals.as_chunks::<3>();
        let (uvs, _) = uvs.as_chunks::<2>();
        let corner = |((position, normal), uv): ((&[f64; 3], &[f64; 3]), &[f64; 2])| ModelVertex {
            position: placing.point(mirrored(position.map(|v| v as f32))),
            normal: unit(placing.direction(mirrored(normal.map(|v| v as f32)))),
            uv: uv.map(|v| v as f32),
        };
        Some(positions.iter().zip(normals).zip(uvs).map(corner).collect())
    }

    /// The triangles of a primitive with so many corners.
    fn triangles(&self, which: &Value, corners: usize) -> Option<Vec<[usize; 3]>> {
        // taken from the last backwards, which winds them the other way
        let indices: Vec<usize> = if which.is_null() {
            (0..corners).rev().collect()
        } else {
            let (kind, values) = self.values(which, 1, 3 * MAX_TRIANGLES)?;
            // the largest number of a kind is not allowed
            let end = match kind {
                U8 => f64::from(u8::MAX),
                U16 | U32 => f64::from(u16::MAX),
                _ => return None,
            };
            values
                .iter()
                .rev()
                .map(|&v| (v < end && (v as usize) < corners).then_some(v as usize))
                .collect::<Option<_>>()?
        };
        let (triangles, rest) = indices.as_chunks::<3>();
        rest.is_empty().then(|| triangles.to_vec())
    }

    /// The nodes as joints, going down from those that are in no other.
    fn joints(&self) -> Option<Joints> {
        let nodes = self.json["nodes"].as_array()?;
        if nodes.len() > MAX_JOINTS {
            return None;
        }
        let children = |node: &Value| -> Option<Vec<usize>> {
            match &node["children"] {
                Value::Null => Some(Vec::new()),
                given => given.as_array()?.iter().map(index).collect(),
            }
        };
        let mut child = vec![false; nodes.len()];
        for node in nodes {
            for i in children(node)? {
                // two parents would let the nodes go round in a ring
                if std::mem::replace(child.get_mut(i)?, true) {
                    return None;
                }
            }
        }
        let mut waiting: Vec<(usize, Option<usize>, Placing)> = (0..nodes.len())
            .rev()
            .filter(|&i| !child[i])
            .map(|i| (i, None, Placing::NONE))
            .collect();
        let mut out = Joints {
            joints: Vec::new(),
            of_node: vec![None; nodes.len()],
            meshes: Vec::new(),
        };
        while let Some((i, parent, around)) = waiting.pop() {
            let node = &nodes[i];
            let rest = rest(node)?;
            let here = around.within(&rest.placing());
            let joint = out.joints.len();
            out.of_node[i] = Some(joint);
            out.joints.push(Joint {
                name: node["name"].as_str().unwrap_or_default().to_string(),
                parent,
                rest,
                inverse_bind: None,
            });
            if !node["mesh"].is_null() {
                let skin = match &node["skin"] {
                    Value::Null => None,
                    which => Some(index(which)?),
                };
                out.meshes.push((index(&node["mesh"])?, joint, here, skin));
            }
            let children = children(node)?.into_iter().rev();
            waiting.extend(children.map(|i| (i, Some(joint), here)));
        }
        Some(out)
    }

    /// The joints of a skin, in its order.
    fn skin(&self, which: usize, joints: &Joints) -> Option<Vec<usize>> {
        let named = self.json["skins"].get(which)?["joints"].as_array()?;
        if named.len() > MAX_JOINTS {
            return None;
        }
        let joint = |node| *joints.of_node.get(index(node)?)?;
        named.iter().map(joint).collect()
    }

    /// Tells the joints of every skin how it was bound to them.
    fn bind(&self, joints: &mut Joints) -> Option<()> {
        let Some(skins) = self.json["skins"].as_array() else {
            return Some(());
        };
        if skins.len() > MAX_JOINTS {
            return None;
        }
        for (which, skin) in skins.iter().enumerate() {
            if skin["inverseBindMatrices"].is_null() {
                continue;
            }
            let named = self.skin(which, joints)?;
            let (kind, values) = self.values(&skin["inverseBindMatrices"], 16, MAX_JOINTS)?;
            let (matrices, _) = values.as_chunks::<16>();
            if kind != F32 || matrices.len() < named.len() {
                return None;
            }
            for (joint, values) in named.into_iter().zip(matrices) {
                joints.joints[joint].inverse_bind = Some(matrix(values.map(|v| v as f32)));
            }
        }
        Some(())
    }

    /// The bones that weigh on each corner of a skinned primitive.
    fn weights(&self, attributes: &Value, bones: &[usize], corners: usize) -> Option<Vec<Weights>> {
        let mut weights = vec![Weights::default(); corners];
        // four bones in each set; no more than a few sets count for anything
        for set in 0..4 {
            let joints = &attributes[format!("JOINTS_{set}")];
            if joints.is_null() {
                break;
            }
            let (kind, joints) = self.values(joints, 4, corners)?;
            if kind != U8 && kind != U16 {
                return None;
            }
            let (kind, strengths) =
                self.values(&attributes[format!("WEIGHTS_{set}")], 4, corners)?;
            let whole = match kind {
                U8 => f64::from(u8::MAX),
                U16 => f64::from(u16::MAX),
                F32 => 1.0,
                _ => return None,
            };
            if joints.len() != corners * 4 || strengths.len() != corners * 4 {
                return None;
            }
            for (i, (&joint, &strength)) in joints.iter().zip(&strengths).enumerate() {
                if strength > 0.0 {
                    let bone = *bones.get(joint as usize)?;
                    weigh(&mut weights[i / 4], bone, (strength / whole) as f32);
                }
            }
        }
        Some(weights)
    }

    /// An animation, whose frames are seconds.
    fn track(&self, animation: &Value, joints: &Joints, left: &mut usize) -> Option<Track> {
        let mut track = Track {
            name: animation["name"].as_str().unwrap_or_default().to_string(),
            joints: Vec::new(),
        };
        let mut of_joint = vec![None; joints.joints.len()];
        for channel in animation["channels"].as_array()? {
            let target = &channel["target"];
            if target["node"].is_null() {
                continue;
            }
            let node = index(&target["node"])?;
            let Some(joint) = *joints.of_node.get(node)? else {
                continue;
            };
            // a joint given as a matrix may not be animated
            if matches!(joints.joints[joint].rest, Rest::Whole(_)) {
                continue;
            }
            let sampler = animation["samplers"].get(index(&channel["sampler"])?)?;
            let steps = match sampler["interpolation"].as_str() {
                None | Some("LINEAR") => false,
                Some("STEP") => true,
                Some(_) => return None,
            };
            let width = match target["path"].as_str()? {
                "translation" | "scale" => 3,
                "rotation" => 4,
                _ => return None,
            };
            let (kind, times) = self.values(&sampler["input"], 1, *left)?;
            *left -= times.len();
            let (value_kind, values) = self.values(&sampler["output"], width, times.len())?;
            if kind != F32 || value_kind != F32 || values.len() != times.len() * width {
                return None;
            }
            let at = *of_joint[joint].get_or_insert_with(|| {
                track.joints.push(JointKeys {
                    joint,
                    ..JointKeys::default()
                });
                track.joints.len() - 1
            });
            let keys = &mut track.joints[at];
            let values: Vec<f32> = values.iter().map(|&v| v as f32).collect();
            let (three, _) = values.as_chunks::<3>();
            let (four, _) = values.as_chunks::<4>();
            let path = target["path"].as_str()?;
            match path {
                "translation" => fill(&mut keys.moved, steps, &times, three, mirrored),
                "scale" => fill(&mut keys.scale, steps, &times, three, |v| v),
                _ => fill(&mut keys.turn, steps, &times, four, turned),
            }
        }
        Some(track)
    }

    fn model(&self) -> Option<Model> {
        let mut parts: Vec<Part> = Vec::new();
        let (mut primitives, mut triangles, mut corners) = (0, 0, 0);
        let mut joints = self.joints()?;
        self.bind(&mut joints)?;
        for &(mesh, joint, placed, skin) in &joints.meshes {
            // a skinned mesh is placed by its bones alone
            let (placing, bones) = match skin {
                None => (placed, None),
                Some(skin) => (Placing::NONE, Some(self.skin(skin, &joints)?)),
            };
            for primitive in self.json["meshes"].get(mesh)?["primitives"].as_array()? {
                primitives += 1;
                if primitives > MAX_TRIANGLES {
                    return None;
                }
                let attributes = &primitive["attributes"];
                // nothing but triangles (4, which is what is meant if unsaid)
                if attributes["POSITION"].is_null()
                    || primitive["mode"].as_u64().is_some_and(|mode| mode != 4)
                {
                    continue;
                }
                let vertices = self.corners(attributes, &placing)?;
                let part = Part {
                    texture: match &primitive["material"] {
                        Value::Null => parts.len(),
                        material => {
                            let material = self.json["materials"].get(index(material)?)?;
                            let texture = &material["pbrMetallicRoughness"]["baseColorTexture"];
                            if texture.is_null() {
                                parts.len()
                            } else {
                                index(&texture["index"])?
                            }
                        }
                    },
                    triangles: self.triangles(&primitive["indices"], vertices.len())?,
                    vertices,
                    binding: Binding::Still,
                };
                let mut part = part;
                part.binding = match &bones {
                    None => Binding::Joint(joint),
                    Some(_) if attributes["JOINTS_0"].is_null() => Binding::Still,
                    Some(bones) => {
                        Binding::Weighted(self.weights(attributes, bones, part.vertices.len())?)
                    }
                };
                triangles += part.triangles.len();
                corners += part.vertices.len();
                if triangles > MAX_TRIANGLES || corners > MAX_VERTICES {
                    return None;
                }
                parts.push(part);
            }
        }
        let mut left = MAX_KEYS;
        let tracks = match &self.json["animations"] {
            Value::Null => Vec::new(),
            given => given
                .as_array()?
                .iter()
                .take(MAX_JOINTS)
                .map(|animation| self.track(animation, &joints, &mut left))
                .collect::<Option<_>>()?,
        };
        // one part without normals has them all worked out again
        let faced = |p: &Part| p.vertices.first().is_none_or(|v| v.normal != [0.0; 3]);
        if !parts.iter().all(faced) {
            parts.iter_mut().for_each(smooth_normals);
        }
        (!parts.is_empty()).then_some(Model {
            // unlike other still models, not scaled up by ten
            nodes_per_unit: 0.1,
            parts,
            joints: joints.joints,
            tracks,
        })
    }
}

pub(super) fn load(text: &[u8]) -> Option<Model> {
    Document::new(text, None)?.model()
}

/// The next chunk of a binary file: its kind, what is in it, and what is
/// after it.
fn chunk(bytes: &[u8]) -> Option<(&[u8; 4], &[u8], &[u8])> {
    let (length, rest) = bytes.split_first_chunk::<4>()?;
    let (kind, rest) = rest.split_first_chunk::<4>()?;
    let length = usize::try_from(u32::from_le_bytes(*length)).ok()?;
    if length % 4 != 0 {
        return None;
    }
    let (inside, rest) = rest.split_at_checked(length)?;
    Some((kind, inside, rest))
}

pub(super) fn load_binary(bytes: &[u8]) -> Option<Model> {
    let (header, rest) = bytes.split_first_chunk::<12>()?;
    let length = u32::try_from(bytes.len()).ok()?;
    if header[..4] != *b"glTF"
        || header[4..8] != 2u32.to_le_bytes()
        || header[8..] != length.to_le_bytes()
    {
        return None;
    }
    let (kind, text, mut rest) = chunk(rest)?;
    if kind != b"JSON" {
        return None;
    }
    let mut binary = None;
    let mut first = true;
    while !rest.is_empty() {
        let (kind, inside, after) = chunk(rest)?;
        match kind {
            b"BIN\0" if first => binary = Some(inside),
            b"BIN\0" | b"JSON" => return None,
            _ => {}
        }
        (first, rest) = (false, after);
    }
    Document::new(text, binary)?.model()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use base64::prelude::BASE64_STANDARD;
    use serde_json::{Value, json};

    use ferris_luanti_proto::object::TrackId;

    use super::super::{MAX_JOINTS, MAX_TRIANGLES, Playing, Pose};
    use super::*;

    fn floats(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn shorts(values: &[u16]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// A triangle facing +z, glTF's front: corners (0,0,0), (1,0,0) and
    /// (0,1,0), their normals, texture positions and indices.
    fn data() -> Vec<u8> {
        let mut out = floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        out.extend(floats(&[0.0, 0.0, 1.0].repeat(3)));
        out.extend(floats(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0]));
        out.extend(shorts(&[0, 1, 2, 0]));
        out
    }

    fn document() -> Value {
        json!({
            "asset": {"version": "2.0"},
            "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{
                "attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2},
                "indices": 3,
            }]}],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC2"},
                {"bufferView": 3, "componentType": 5123, "count": 3, "type": "SCALAR"},
            ],
            "bufferViews": [
                {"buffer": 0, "byteOffset": 0, "byteLength": 36},
                {"buffer": 0, "byteOffset": 36, "byteLength": 36},
                {"buffer": 0, "byteOffset": 72, "byteLength": 24},
                {"buffer": 0, "byteOffset": 96, "byteLength": 6},
            ],
            "buffers": [{"byteLength": 104}],
        })
    }

    /// The `.gltf` file of a document, with `data` as its first buffer.
    fn text(mut document: Value, data: &[u8]) -> Vec<u8> {
        let uri = format!(
            "data:application/octet-stream;base64,{}",
            BASE64_STANDARD.encode(data)
        );
        document["buffers"][0]["uri"] = json!(uri);
        document.to_string().into_bytes()
    }

    fn read(document: Value) -> Option<Model> {
        load(&text(document, &data()))
    }

    fn chunk(kind: &[u8; 4], body: &[u8], padding: u8) -> Vec<u8> {
        let mut body = body.to_vec();
        body.resize(body.len().next_multiple_of(4), padding);
        let mut out = (body.len() as u32).to_le_bytes().to_vec();
        out.extend(kind);
        out.extend(body);
        out
    }

    fn glb(chunks: &[Vec<u8>]) -> Vec<u8> {
        let body = chunks.concat();
        let mut out = b"glTF".to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend((body.len() as u32 + 12).to_le_bytes());
        out.extend(body);
        out
    }

    fn positions(model: &Model) -> Vec<[f32; 3]> {
        let part = &model.parts[0];
        part.vertices.iter().map(|v| v.position).collect()
    }

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 0.001)
    }

    #[test]
    fn a_mesh_is_mirrored_and_wound_the_other_way() {
        let model = read(document()).unwrap();
        let part = &model.parts[0];
        assert_eq!(
            positions(&model),
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        );
        assert_eq!(part.vertices[0].normal, [0.0, 0.0, -1.0]);
        assert_eq!(part.vertices[2].uv, [0.0, 1.0]);
        assert_eq!(part.triangles, [[2, 1, 0]]);
        assert_eq!(part.texture, 0);
        // not scaled up as other still models are
        assert_eq!(model.nodes_per_unit, 0.1);
    }

    #[test]
    fn a_binary_file_keeps_its_buffer_beside_the_document() {
        let json = chunk(b"JSON", document().to_string().as_bytes(), b' ');
        let bin = chunk(b"BIN\0", &data(), 0);
        let file = glb(&[json.clone(), bin.clone()]);
        assert_eq!(load_binary(&file), read(document()));
        assert!(load_binary(&file).is_some());
        // cut off anywhere
        for length in 0..file.len() {
            assert_eq!(load_binary(&file[..length]), None, "{length}");
        }
        assert_eq!(load_binary(&glb(&[bin.clone(), json.clone()])), None);
        assert_eq!(load_binary(&glb(&[json.clone(), bin.clone(), bin])), None);
        assert_eq!(load_binary(&glb(&[json])), None);
    }

    #[test]
    fn nodes_place_what_is_in_them_and_in_their_children() {
        // the child is listed first; its parent doubles x, turns a quarter
        // about y (+x to -z) and moves it up
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let mut moved = document();
        moved["nodes"] = json!([
            {"mesh": 0, "translation": [0, 0, 1]},
            {"children": [0], "translation": [0, 2, 0],
             "rotation": [0, half, 0, half], "scale": [2, 1, 1]},
        ]);
        let model = read(moved).unwrap();
        // (1,0,0) + (0,0,1), doubled, is (2,0,1); turned (1,0,-2); moved; mirrored
        assert!(near(positions(&model)[1], [1.0, 2.0, 2.0]), "{model:?}");
        assert!(
            near(model.parts[0].vertices[0].normal, [1.0, 0.0, 0.0]),
            "{model:?}"
        );
    }

    #[test]
    fn a_node_may_be_placed_by_a_matrix() {
        let mut moved = document();
        // by columns: move by (1, 2, 3)
        moved["nodes"][0]["matrix"] = json!([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 1, 2, 3, 1]);
        let model = read(moved).unwrap();
        assert_eq!(positions(&model)[1], [2.0, 2.0, -3.0]);
    }

    #[test]
    fn a_skinned_mesh_is_not_placed_by_its_node() {
        let mut skinned = document();
        skinned["nodes"] = json!([{"mesh": 0, "skin": 0, "translation": [5, 5, 5]}]);
        skinned["skins"] = json!([{"joints": [0]}]);
        let model = read(skinned).unwrap();
        assert_eq!(positions(&model)[1], [1.0, 0.0, 0.0]);
    }

    #[test]
    fn a_part_has_the_texture_its_material_names() {
        let mut two = document();
        let primitive = two["meshes"][0]["primitives"][0].clone();
        let mut textured = primitive.clone();
        textured["material"] = json!(0);
        two["meshes"][0]["primitives"] = json!([textured, primitive]);
        two["materials"] = json!([{"pbrMetallicRoughness": {"baseColorTexture": {"index": 3}}}]);
        let model = read(two).unwrap();
        // without one, a part has the texture of its place in the file
        let slots: Vec<usize> = model.parts.iter().map(|p| p.texture).collect();
        assert_eq!(slots, [3, 1]);
    }

    #[test]
    fn corners_without_indices_are_taken_in_turn() {
        let mut plain = document();
        plain["meshes"][0]["primitives"][0] = json!({"attributes": {"POSITION": 0}});
        let model = read(plain).unwrap();
        let part = &model.parts[0];
        assert_eq!(part.triangles, [[2, 1, 0]]);
        assert_eq!(part.vertices[0].uv, [0.0, 0.0]);
        // and the normals are worked out
        for vertex in &part.vertices {
            assert!(near(vertex.normal, [0.0, 0.0, -1.0]), "{vertex:?}");
        }
    }

    #[test]
    fn values_may_be_spaced_apart_in_a_buffer() {
        // positions and normals taken in turns
        let mut mixed = Vec::new();
        for at in [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
            mixed.extend(floats(&at));
            mixed.extend(floats(&[0.0, 0.0, 1.0]));
        }
        mixed.extend(&data()[72..]);
        let mut spaced = document();
        spaced["bufferViews"][0] = json!({"buffer": 0, "byteLength": 72, "byteStride": 24});
        spaced["accessors"][1] = json!({
            "bufferView": 0, "byteOffset": 12, "componentType": 5126, "count": 3, "type": "VEC3",
        });
        assert_eq!(load(&text(spaced, &mixed)), read(document()));
    }

    #[test]
    fn texture_positions_may_be_fractions_of_a_whole_number() {
        let mut whole = data();
        whole.truncate(72);
        whole.extend([0, 0, 255, 0, 0, 255, 0, 0]);
        whole.extend(&data()[96..]);
        let mut bytes = document();
        bytes["accessors"][2]["componentType"] = json!(5121);
        bytes["bufferViews"][2]["byteLength"] = json!(6);
        bytes["bufferViews"][3]["byteOffset"] = json!(80);
        bytes["buffers"][0]["byteLength"] = json!(88);
        let model = load(&text(bytes, &whole)).unwrap();
        assert_eq!(model.parts[0].vertices[1].uv, [1.0, 0.0]);
    }

    #[test]
    fn a_sparse_accessor_changes_only_some_values() {
        let mut changed = data();
        // the second corner moves to (9, 0, 0)
        changed.extend(shorts(&[1, 0]));
        changed.extend(floats(&[9.0, 0.0, 0.0]));
        let mut sparse = document();
        sparse["buffers"][0]["byteLength"] = json!(120);
        let views = sparse["bufferViews"].as_array_mut().unwrap();
        views.push(json!({"buffer": 0, "byteOffset": 104, "byteLength": 2}));
        views.push(json!({"buffer": 0, "byteOffset": 108, "byteLength": 12}));
        sparse["accessors"][0]["sparse"] = json!({
            "count": 1,
            "indices": {"bufferView": 4, "componentType": 5123},
            "values": {"bufferView": 5},
        });
        let model = load(&text(sparse, &changed)).unwrap();
        assert_eq!(positions(&model)[1], [9.0, 0.0, 0.0]);
        assert_eq!(positions(&model)[2], [0.0, 1.0, 0.0]);
    }

    #[test]
    fn only_triangles_are_drawn() {
        let mut lines = document();
        let mut line = lines["meshes"][0]["primitives"][0].clone();
        line["mode"] = json!(1);
        let triangles = lines["meshes"][0]["primitives"][0].clone();
        lines["meshes"][0]["primitives"] = json!([line, triangles]);
        let model = read(lines).unwrap();
        assert_eq!(model.parts.len(), 1);
        assert_eq!(model.parts[0].texture, 0);
    }

    #[test]
    fn a_broken_file_is_no_model() {
        let changes: [(&str, Value); 14] = [
            ("/extensionsRequired", json!(["x"])),
            ("/nodes/0/mesh", json!(7)),
            ("/nodes/0/children", json!([0])),
            ("/nodes/0/children", json!([4])),
            ("/meshes/0/primitives/0/indices", json!(9)),
            ("/accessors/0/count", json!(4)),
            ("/accessors/0/count", json!(u64::MAX)),
            ("/accessors/0/componentType", json!(5123)),
            ("/accessors/1/count", json!(2)),
            ("/accessors/3/count", json!(2)),
            ("/bufferViews/0/byteLength", json!(1000)),
            ("/bufferViews/0/byteOffset", json!(u64::MAX)),
            ("/bufferViews/0/buffer", json!(1)),
            ("/buffers/0/byteLength", json!(1000)),
        ];
        for (at, value) in changes {
            let mut broken = document();
            let (parent, key) = at.rsplit_once('/').unwrap();
            let parent = broken.pointer_mut(parent).unwrap();
            parent[key] = value;
            assert_eq!(read(broken), None, "{at}");
        }
        // an index to a corner that is not there
        let mut data = data();
        data[96] = 3;
        assert_eq!(load(&text(document(), &data)), None);
        // not a document, or one that wants a file beside it
        assert_eq!(load(b"{"), None);
        let mut outside = document();
        outside["buffers"][0]["uri"] = json!("a.bin");
        assert_eq!(load(outside.to_string().as_bytes()), None);
    }

    #[test]
    fn a_model_of_too_many_triangles_is_refused() {
        // one mesh drawn by many nodes
        let mut many = document();
        let primitive = many["meshes"][0]["primitives"][0].clone();
        many["meshes"][0]["primitives"] = Value::Array(vec![primitive; 32]);
        many["nodes"] = Value::Array(vec![json!({"mesh": 0}); MAX_TRIANGLES / 32 + 1]);
        assert_eq!(read(many), None);
    }

    /// Adds values to the document: a view and an accessor of them. Returns
    /// the accessor's number.
    fn add(
        document: &mut Value,
        data: &mut Vec<u8>,
        kind: u32,
        shape: &str,
        count: usize,
        bytes: &[u8],
    ) -> usize {
        data.resize(data.len().next_multiple_of(4), 0);
        let view = document["bufferViews"].as_array().unwrap().len();
        let views = document["bufferViews"].as_array_mut().unwrap();
        views.push(json!({"buffer": 0, "byteOffset": data.len(), "byteLength": bytes.len()}));
        data.extend(bytes);
        document["buffers"][0]["byteLength"] = json!(data.len());
        let accessors = document["accessors"].as_array_mut().unwrap();
        accessors.push(
            json!({"bufferView": view, "componentType": kind, "type": shape, "count": count}),
        );
        accessors.len() - 1
    }

    /// An animation taking node `node` to `to` along `path` in two seconds.
    fn animate(document: &mut Value, data: &mut Vec<u8>, node: usize, path: &str, to: [f32; 3]) {
        let times = add(document, data, 5126, "SCALAR", 2, &floats(&[0.0, 2.0]));
        let values = [[0.0; 3], to].concat();
        let values = add(document, data, 5126, "VEC3", 2, &floats(&values));
        document["animations"] = json!([{
            "name": "go",
            "samplers": [{"input": times, "output": values}],
            "channels": [{"sampler": 0, "target": {"node": node, "path": path}}],
        }]);
    }

    fn halfway(model: &Model) -> Vec<[f32; 3]> {
        let playing = [Playing {
            track: TrackId::Name("go".into()),
            frames: [0.0, 100.0],
            looping: false,
            start: 1.0,
            gone: 0.0,
        }];
        let pose = Pose {
            playing: &playing,
            bones: None,
        };
        let parts = model.posed(&pose);
        parts[0].vertices.iter().map(|v| v.position).collect()
    }

    #[test]
    fn a_node_that_is_animated_takes_its_mesh_with_it() {
        let (mut moving, mut data) = (document(), data());
        moving["nodes"][0]["name"] = json!("lid");
        animate(&mut moving, &mut data, 0, "translation", [0.0, 0.0, 4.0]);
        let model = load(&text(moving, &data)).unwrap();
        assert_eq!(model.joint("lid"), Some(0));
        // two seconds are two frames, and z is mirrored
        assert!(near(halfway(&model)[1], [1.0, 0.0, -2.0]), "{model:?}");
    }

    #[test]
    fn a_skinned_mesh_follows_the_joints_it_is_weighted_to() {
        let (mut skinned, mut data) = (document(), data());
        let joints = add(
            &mut skinned,
            &mut data,
            5121,
            "VEC4",
            3,
            &[0, 0, 0, 0].repeat(3),
        );
        // the first corner has no weight
        let weights = [[0.0; 4], [1.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0]].concat();
        let weights = add(&mut skinned, &mut data, 5126, "VEC4", 3, &floats(&weights));
        // the joint is bound where it was one along z
        let mut matrix = [0.0; 16];
        for i in 0..4 {
            matrix[i * 5] = 1.0;
        }
        matrix[14] = -1.0;
        let bound = add(&mut skinned, &mut data, 5126, "MAT4", 1, &floats(&matrix));
        let attributes = &mut skinned["meshes"][0]["primitives"][0]["attributes"];
        attributes["JOINTS_0"] = json!(joints);
        attributes["WEIGHTS_0"] = json!(weights);
        skinned["skins"] = json!([{"joints": [1], "inverseBindMatrices": bound}]);
        skinned["nodes"] = json!([
            {"mesh": 0, "skin": 0},
            {"name": "bone", "translation": [0, 0, 1]},
        ]);
        animate(&mut skinned, &mut data, 1, "translation", [0.0, 6.0, 0.0]);
        let model = load(&text(skinned, &data)).unwrap();
        let at = halfway(&model);
        assert!(near(at[0], [0.0, 0.0, 0.0]), "{at:?}");
        // from z = 1 bound, to y = 3: the corner goes with it, less that 1
        assert!(near(at[1], [1.0, 3.0, 1.0]), "{at:?}");
    }

    #[test]
    fn an_animation_luanti_cannot_play_breaks_the_file() {
        let (mut moving, mut data) = (document(), data());
        animate(&mut moving, &mut data, 0, "translation", [0.0; 3]);
        for (at, value) in [
            ("/animations/0/samplers/0", json!("CUBICSPLINE")),
            ("/animations/0/channels/0/target", json!("weights")),
        ] {
            let mut broken = moving.clone();
            let key = if at.ends_with("target") {
                "path"
            } else {
                "interpolation"
            };
            broken.pointer_mut(at).unwrap()[key] = value;
            assert_eq!(load(&text(broken, &data)), None, "{at}");
        }
    }

    #[test]
    fn too_many_nodes_are_refused() {
        let mut many = document();
        let mut nodes = vec![json!({}); MAX_JOINTS];
        nodes.push(json!({"mesh": 0}));
        many["nodes"] = Value::Array(nodes);
        assert_eq!(read(many), None);
    }
}
