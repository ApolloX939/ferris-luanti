//! A model's bones and key frames, and posing it by them, as Luanti does
//! (`SkinnedMesh`, `AnimatedMeshSceneNode`).

use std::collections::BTreeMap;

use ferris_luanti_proto::object::{BoneOverride, TrackId};
use ferris_luanti_proto::wire::V3f;

use super::{Model, ModelVertex, Part, Placing, unit};

/// A turn as Luanti writes it (`core::quaternion`): x, y, z, w. It turns the
/// opposite way from the usual.
pub(super) type Turn = [f32; 4];

/// No turn at all.
pub(super) const UNTURNED: Turn = [0.0, 0.0, 0.0, 1.0];

/// The most bones that may move one corner.
const WEIGHTS: usize = 4;

/// Where a joint is within its parent, in parts that can be animated.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Trs {
    pub(super) moved: [f32; 3],
    pub(super) turn: Turn,
    pub(super) scale: [f32; 3],
}

impl Default for Trs {
    fn default() -> Self {
        Self {
            moved: [0.0; 3],
            turn: UNTURNED,
            scale: [1.0; 3],
        }
    }
}

impl Trs {
    pub(super) fn placing(&self) -> Placing {
        Placing::of(self.moved, self.scale, self.turn)
    }
}

/// Where a joint is when nothing moves it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Rest {
    Parts(Trs),
    /// A matrix, which cannot be taken apart again.
    Whole(Placing),
}

impl Rest {
    pub(super) fn placing(&self) -> Placing {
        match self {
            Self::Parts(parts) => parts.placing(),
            Self::Whole(whole) => *whole,
        }
    }
}

/// A bone, or any other node of the model that things can hang from.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Joint {
    pub(super) name: String,
    /// Which joint it is in; always one before it.
    pub(super) parent: Option<usize>,
    pub(super) rest: Rest,
    /// Takes a corner from the model into the joint, if the file says how;
    /// otherwise it follows from where the joint rests.
    pub(super) inverse_bind: Option<Placing>,
}

/// The key frames of one thing, in order.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Channel<T> {
    pub(super) frames: Vec<(f32, T)>,
    /// Whether it jumps from key to key.
    pub(super) steps: bool,
}

impl<T> Default for Channel<T> {
    fn default() -> Self {
        Self {
            frames: Vec::new(),
            steps: false,
        }
    }
}

impl<T: Copy> Channel<T> {
    /// Adds a key, unless it is not after the one before.
    pub(super) fn push(&mut self, frame: f32, value: T) {
        if self.frames.last().is_none_or(|&(last, _)| frame > last) {
            self.frames.push((frame, value));
        }
    }

    fn end(&self) -> f32 {
        self.frames.last().map_or(0.0, |&(frame, _)| frame)
    }

    fn at(&self, frame: f32, between: impl Fn(T, T, f32) -> T) -> Option<T> {
        let next = self.frames.partition_point(|&(at, _)| at < frame);
        let Some(&(to, after)) = self.frames.get(next) else {
            return self.frames.last().map(|&(_, value)| value);
        };
        let Some(&(from, before)) = next.checked_sub(1).and_then(|i| self.frames.get(i)) else {
            return Some(after);
        };
        Some(if self.steps {
            before
        } else {
            between(before, after, (frame - from) / (to - from))
        })
    }
}

/// How one joint moves in a track.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct JointKeys {
    pub(super) joint: usize,
    pub(super) moved: Channel<[f32; 3]>,
    pub(super) turn: Channel<Turn>,
    pub(super) scale: Channel<[f32; 3]>,
}

/// One animation of a model.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Track {
    pub(super) name: String,
    pub(super) joints: Vec<JointKeys>,
}

impl Track {
    /// The last frame any of it has a key at.
    fn end(&self) -> f32 {
        self.joints
            .iter()
            .flat_map(|j| [j.moved.end(), j.turn.end(), j.scale.end()])
            .fold(0.0, f32::max)
    }
}

/// The bones that move one corner, and by how much of each.
pub(super) type Weights = [(usize, f32); WEIGHTS];

/// Gives a corner another bone, in place of its weakest if it is full.
pub(super) fn weigh(weights: &mut Weights, joint: usize, weight: f32) {
    let weakest = weights.iter_mut().min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some(weakest) = weakest.filter(|w| w.1 <= weight) {
        *weakest = (joint, weight);
    }
}

/// What moves a part's corners.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) enum Binding {
    #[default]
    Still,
    /// All of it hangs from one joint.
    Joint(usize),
    /// Each corner by its own bones.
    Weighted(Vec<Weights>),
}

/// An animation that is playing.
#[derive(Debug, Clone, PartialEq)]
pub struct Playing {
    /// Which of the model's tracks.
    pub track: TrackId,
    /// The first and last frame it plays between.
    pub frames: [f32; 2],
    /// Whether it starts again at the end.
    pub looping: bool,
    /// The frame it started at.
    pub start: f32,
    /// How many frames it has gone since, less than none when playing
    /// backwards.
    pub gone: f32,
}

impl Playing {
    /// The frame it is at in a track whose last key is at `end`.
    fn frame(&self, end: f32) -> f32 {
        let last = self.frames[1].min(end).max(0.0);
        let first = self.frames[0].min(last).max(0.0);
        let at = self.start.clamp(first, last) + self.gone;
        if !self.looping {
            at.clamp(first, last)
        } else if last > first {
            (at - first).rem_euclid(last - first) + first
        } else {
            first
        }
    }
}

/// How a model is to be posed.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pose<'a> {
    /// The animations playing, the one that counts most first: a bone moved
    /// by one is not moved by those after it.
    pub playing: &'a [Playing],
    /// The bones the server has moved, by name.
    pub bones: Option<&'a BTreeMap<String, BoneOverride>>,
}

/// One turn after another (`quaternion::operator*`).
fn combined([x, y, z, w]: Turn, [a, b, c, d]: Turn) -> Turn {
    [
        d * x + a * w + b * z - c * y,
        d * y + b * w + c * x - a * z,
        d * z + c * w + a * y - b * x,
        d * w - a * x - b * y - c * z,
    ]
}

/// The other way round.
fn inverse([x, y, z, w]: Turn) -> Turn {
    [-x, -y, -z, w]
}

/// A turn of so many degrees about each axis (`quaternion::set`).
fn euler(degrees: [f32; 3]) -> Turn {
    let [(sr, cr), (sp, cp), (sy, cy)] = degrees.map(|d| (d.to_radians() / 2.0).sin_cos());
    [
        sr * cp * cy - cr * sp * sy,
        cr * sp * cy + sr * cp * sy,
        cr * cp * sy - sr * sp * cy,
        cr * cp * cy + sr * sp * sy,
    ]
}

/// Part of the way from one turn to another, the short way (`slerp`).
fn slerp(from: Turn, to: Turn, part: f32) -> Turn {
    let mut angle: f32 = (0..4).map(|i| from[i] * to[i]).sum();
    let from = if angle < 0.0 {
        angle = -angle;
        from.map(|v| -v)
    } else {
        from
    };
    // nearly the same turn: go straight (`Placing::of` evens out the length)
    let (a, b) = if angle > 0.999 {
        (1.0 - part, part)
    } else {
        let whole = angle.acos();
        let of = |part: f32| (whole * part).sin() / whole.sin();
        (of(1.0 - part), of(part))
    };
    std::array::from_fn(|i| from[i] * a + to[i] * b)
}

fn lerp(from: [f32; 3], to: [f32; 3], part: f32) -> [f32; 3] {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * part)
}

/// A bone as the server has changed it.
fn changed(mut bone: Trs, change: &BoneOverride) -> Trs {
    let three = |v: V3f| [v.x, v.y, v.z];
    let moved = three(change.position.vector);
    let scale = three(change.scale.vector);
    let turn = euler(three(change.rotation.vector));
    bone.moved = if change.position.absolute {
        moved
    } else {
        std::array::from_fn(|i| bone.moved[i] + moved[i])
    };
    bone.scale = if change.scale.absolute {
        scale
    } else {
        std::array::from_fn(|i| bone.scale[i] * scale[i])
    };
    // the server's turn is meant for the bone's turn the other way round
    bone.turn = inverse(if change.rotation.absolute {
        turn
    } else {
        combined(turn, inverse(bone.turn))
    });
    bone
}

impl Model {
    fn track(&self, which: &TrackId) -> Option<&Track> {
        match which {
            TrackId::Number(n) => self.tracks.get(usize::from(*n)),
            TrackId::Name(name) if name.is_empty() => None,
            TrackId::Name(name) => self.tracks.iter().find(|t| &t.name == name),
        }
    }

    /// The joint of a name: the least deeply nested, if there are several.
    pub(super) fn joint(&self, name: &str) -> Option<usize> {
        let depth = |i: usize| {
            std::iter::successors(self.joints[i].parent, |&p| self.joints[p].parent).count()
        };
        (0..self.joints.len())
            .filter(|&i| self.joints[i].name == name)
            .min_by_key(|&i| depth(i))
    }

    /// Where each joint is, given where each is within its parent.
    fn global(&self, local: impl Iterator<Item = Placing>) -> Vec<Placing> {
        let mut global: Vec<Placing> = Vec::with_capacity(self.joints.len());
        for (joint, local) in self.joints.iter().zip(local) {
            let parent = joint.parent.and_then(|p| global.get(p));
            global.push(parent.map_or(local, |parent| parent.within(&local)));
        }
        global
    }

    /// Where a joint of a name is in a pose, if there is one.
    pub(crate) fn joint_placing(&self, pose: &Pose<'_>, name: &str) -> Option<Placing> {
        let joint = self.joint(name)?;
        self.global(self.local(pose).into_iter())
            .get(joint)
            .copied()
    }

    /// Where each joint is within its parent in a pose.
    fn local(&self, pose: &Pose<'_>) -> Vec<Placing> {
        let mut moved: Vec<Option<Trs>> = vec![None; self.joints.len()];
        for playing in pose.playing {
            let Some(track) = self.track(&playing.track) else {
                continue;
            };
            let frame = playing.frame(track.end());
            for keys in &track.joints {
                let Some(slot @ None) = moved.get_mut(keys.joint) else {
                    continue;
                };
                let mut bone = match self.joints[keys.joint].rest {
                    Rest::Parts(parts) => parts,
                    Rest::Whole(_) => Trs::default(),
                };
                bone.moved = keys.moved.at(frame, lerp).unwrap_or(bone.moved);
                bone.turn = keys.turn.at(frame, slerp).unwrap_or(bone.turn);
                bone.scale = keys.scale.at(frame, lerp).unwrap_or(bone.scale);
                *slot = Some(bone);
            }
        }
        for (name, change) in pose.bones.into_iter().flatten() {
            let Some(i) = self.joint(name) else {
                continue;
            };
            // a joint given as a matrix cannot be changed
            if let (None, Rest::Parts(rest)) = (moved[i], self.joints[i].rest) {
                moved[i] = Some(rest);
            }
            moved[i] = moved[i].map(|bone| changed(bone, change));
        }
        self.joints
            .iter()
            .zip(moved)
            .map(|(joint, moved)| moved.map_or_else(|| joint.rest.placing(), |m| m.placing()))
            .collect()
    }

    /// The model's parts as they are in a pose.
    pub fn posed(&self, pose: &Pose<'_>) -> Vec<Part> {
        let rest = self.global(self.joints.iter().map(|j| j.rest.placing()));
        let global = self.global(self.local(pose).into_iter());
        // from where a corner rests to where its bone has taken it
        let skins: Vec<Placing> = (self.joints.iter().zip(&global).zip(&rest))
            .map(|((joint, now), rest)| {
                now.within(&joint.inverse_bind.unwrap_or_else(|| rest.inverse()))
            })
            .collect();
        let mut parts = self.parts.clone();
        for part in &mut parts {
            match &part.binding {
                Binding::Still => {}
                &Binding::Joint(j) => {
                    if let (Some(now), Some(rest)) = (global.get(j), rest.get(j)) {
                        let hung = now.within(&rest.inverse());
                        for vertex in &mut part.vertices {
                            vertex.position = hung.point(vertex.position);
                            vertex.normal = unit(hung.direction(vertex.normal));
                        }
                    }
                }
                Binding::Weighted(weights) => {
                    for (vertex, weights) in part.vertices.iter_mut().zip(weights) {
                        *vertex = skinned(*vertex, weights, &skins);
                    }
                }
            }
        }
        parts
    }
}

/// A corner moved by its bones, each as much as it weighs.
fn skinned(vertex: ModelVertex, weights: &Weights, skins: &[Placing]) -> ModelVertex {
    let total: f32 = weights.iter().map(|w| w.1).sum();
    if total <= 0.0 {
        return vertex;
    }
    let (mut position, mut normal) = ([0.0; 3], [0.0; 3]);
    for &(joint, weight) in weights {
        let Some(skin) = skins.get(joint).filter(|_| weight > 0.0) else {
            continue;
        };
        let (at, facing) = (skin.point(vertex.position), skin.direction(vertex.normal));
        for a in 0..3 {
            position[a] += at[a] * weight / total;
            normal[a] += facing[a] * weight;
        }
    }
    ModelVertex {
        position,
        normal: unit(normal),
        ..vertex
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use ferris_luanti_proto::object::BoneProperty;

    fn joint(name: &str, parent: Option<usize>, moved: [f32; 3]) -> Joint {
        Joint {
            name: name.into(),
            parent,
            rest: Rest::Parts(Trs {
                moved,
                ..Trs::default()
            }),
            inverse_bind: None,
        }
    }

    /// One corner at (1, 0, 0) facing +x, bound as given.
    fn model(binding: Binding, joints: Vec<Joint>, tracks: Vec<Track>) -> Model {
        Model {
            parts: vec![Part {
                texture: 0,
                vertices: vec![ModelVertex {
                    position: [1.0, 0.0, 0.0],
                    normal: [1.0, 0.0, 0.0],
                    uv: [0.0; 2],
                }],
                triangles: Vec::new(),
                binding,
            }],
            nodes_per_unit: 1.0,
            joints,
            tracks,
        }
    }

    fn weighted(weights: &[(usize, f32)]) -> Binding {
        let mut all = Weights::default();
        for &(joint, weight) in weights {
            weigh(&mut all, joint, weight);
        }
        Binding::Weighted(vec![all])
    }

    /// A track moving a joint from where it is up to `y` by frame 10.
    fn rising(name: &str, joint: usize, y: f32) -> Track {
        let mut keys = JointKeys {
            joint,
            ..JointKeys::default()
        };
        keys.moved.push(0.0, [0.0; 3]);
        keys.moved.push(10.0, [0.0, y, 0.0]);
        Track {
            name: name.into(),
            joints: vec![keys],
        }
    }

    fn playing(track: u16, start: f32, gone: f32) -> Playing {
        Playing {
            track: TrackId::Number(track),
            frames: [0.0, 100.0],
            looping: true,
            start,
            gone,
        }
    }

    fn corner(model: &Model, pose: &Pose<'_>) -> ModelVertex {
        model.posed(pose)[0].vertices[0]
    }

    fn at(model: &Model, playing: &[Playing]) -> [f32; 3] {
        let pose = Pose {
            playing,
            bones: None,
        };
        corner(model, &pose).position
    }

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 0.001)
    }

    fn one_bone() -> Model {
        model(
            weighted(&[(0, 1.0)]),
            vec![joint("arm", None, [0.0; 3])],
            vec![rising("walk", 0, 10.0)],
        )
    }

    #[test]
    fn a_corner_goes_where_its_bone_does() {
        let model = one_bone();
        assert!(near(at(&model, &[]), [1.0, 0.0, 0.0]));
        assert!(near(at(&model, &[playing(0, 5.0, 0.0)]), [1.0, 5.0, 0.0]));
        assert!(near(at(&model, &[playing(0, 5.0, 2.0)]), [1.0, 7.0, 0.0]));
        let mut named = playing(0, 5.0, 0.0);
        named.track = TrackId::Name("walk".into());
        assert!(near(at(&model, &[named.clone()]), [1.0, 5.0, 0.0]));
        // a track the model does not have moves nothing
        named.track = TrackId::Name("run".into());
        assert!(near(at(&model, &[named]), [1.0, 0.0, 0.0]));
        assert!(near(at(&model, &[playing(3, 5.0, 0.0)]), [1.0, 0.0, 0.0]));
    }

    #[test]
    fn frames_go_round_or_stop_within_what_the_model_has() {
        let model = one_bone();
        // the range 0 to 100 is only 0 to 10 in this model
        assert!(near(at(&model, &[playing(0, 0.0, 23.0)]), [1.0, 3.0, 0.0]));
        assert!(near(at(&model, &[playing(0, 0.0, -3.0)]), [1.0, 7.0, 0.0]));
        let mut once = playing(0, 0.0, 23.0);
        once.looping = false;
        assert!(near(at(&model, &[once.clone()]), [1.0, 10.0, 0.0]));
        once.frames = [4.0, 4.0];
        assert!(near(at(&model, &[once.clone()]), [1.0, 4.0, 0.0]));
        once.looping = true;
        assert!(near(at(&model, &[once]), [1.0, 4.0, 0.0]));
    }

    #[test]
    fn the_first_playing_track_to_move_a_bone_wins() {
        let model = model(
            weighted(&[(0, 1.0)]),
            vec![joint("arm", None, [0.0; 3])],
            vec![rising("a", 0, 10.0), rising("b", 0, 100.0)],
        );
        let (a, b) = (playing(0, 5.0, 0.0), playing(1, 5.0, 0.0));
        assert!(near(at(&model, &[b.clone(), a.clone()]), [1.0, 50.0, 0.0]));
        assert!(near(at(&model, &[a, b]), [1.0, 5.0, 0.0]));
    }

    #[test]
    fn a_turn_between_keys_is_part_of_the_way() {
        // a half turn about y, the middle of which is a quarter
        let mut keys = JointKeys::default();
        keys.turn.push(0.0, UNTURNED);
        keys.turn.push(10.0, [0.0, 1.0, 0.0, 0.0]);
        let track = Track {
            name: String::new(),
            joints: vec![keys],
        };
        let model = model(
            weighted(&[(0, 1.0)]),
            vec![joint("arm", None, [0.0; 3])],
            vec![track],
        );
        let at = at(&model, &[playing(0, 5.0, 0.0)]);
        assert!(
            near(at, [0.0, 0.0, 1.0]) || near(at, [0.0, 0.0, -1.0]),
            "{at:?}"
        );
        let turned = corner(
            &model,
            &Pose {
                playing: &[playing(0, 5.0, 0.0)],
                bones: None,
            },
        );
        assert!(near(turned.normal, at), "{turned:?}");
    }

    #[test]
    fn keys_that_step_are_held_until_the_next() {
        let mut model = one_bone();
        model.tracks[0].joints[0].moved.steps = true;
        assert!(near(at(&model, &[playing(0, 9.0, 0.0)]), [1.0, 0.0, 0.0]));
    }

    #[test]
    fn a_bone_carries_those_within_it_and_shares_a_corner() {
        // the corner is half on a child of the rising bone, half on a still one
        let model = model(
            weighted(&[(1, 1.0), (2, 1.0)]),
            vec![
                joint("arm", None, [0.0; 3]),
                joint("hand", Some(0), [1.0, 0.0, 0.0]),
                joint("still", None, [0.0; 3]),
            ],
            vec![rising("walk", 0, 10.0)],
        );
        assert!(near(at(&model, &[playing(0, 4.0, 0.0)]), [1.0, 2.0, 0.0]));
    }

    #[test]
    fn a_hanging_part_goes_with_its_joint() {
        let model = model(
            Binding::Joint(0),
            vec![joint("lid", None, [0.0, 1.0, 0.0])],
            vec![rising("open", 0, 10.0)],
        );
        // it rests at y = 1, where its corners already are; keys replace that
        assert!(near(at(&model, &[playing(0, 5.0, 0.0)]), [1.0, 4.0, 0.0]));
    }

    fn property(x: f32, y: f32, z: f32, absolute: bool) -> BoneProperty {
        BoneProperty {
            vector: V3f { x, y, z },
            absolute,
            interpolation: 0.0,
        }
    }

    fn overridden(model: &Model, change: BoneOverride) -> [f32; 3] {
        let bones = BTreeMap::from([("arm".to_string(), change)]);
        let playing = [playing(0, 5.0, 0.0)];
        let pose = Pose {
            playing: &playing,
            bones: Some(&bones),
        };
        corner(model, &pose).position
    }

    fn unchanged() -> BoneOverride {
        BoneOverride {
            position: property(0.0, 0.0, 0.0, false),
            rotation: property(0.0, 0.0, 0.0, false),
            scale: property(1.0, 1.0, 1.0, false),
        }
    }

    #[test]
    fn the_server_can_move_a_bone_on_top_of_the_animation_or_instead() {
        let model = one_bone();
        assert!(near(overridden(&model, unchanged()), [1.0, 5.0, 0.0]));
        let mut change = unchanged();
        change.position = property(0.0, 1.0, 0.0, false);
        change.scale = property(3.0, 1.0, 1.0, false);
        assert!(near(overridden(&model, change), [3.0, 6.0, 0.0]));
        change.position.absolute = true;
        assert!(near(overridden(&model, change), [3.0, 1.0, 0.0]));
        // a quarter turn about z, which takes +x down (Luanti's way round)
        let mut change = unchanged();
        change.rotation = property(0.0, 0.0, 90.0, false);
        let turned = overridden(&model, change);
        assert!(
            near(turned, [0.0, 6.0, 0.0]) || near(turned, [0.0, 4.0, 0.0]),
            "{turned:?}"
        );
        // a bone it does not have
        let bones = BTreeMap::from([("tail".to_string(), change)]);
        let pose = Pose {
            playing: &[],
            bones: Some(&bones),
        };
        assert!(near(corner(&model, &pose).position, [1.0, 0.0, 0.0]));
    }

    #[test]
    fn a_corner_keeps_the_four_bones_that_move_it_most() {
        let mut weights = Weights::default();
        for (joint, weight) in [(0, 0.1), (1, 0.5), (2, 0.3), (3, 0.2), (4, 0.4), (5, 0.05)] {
            weigh(&mut weights, joint, weight);
        }
        let mut joints: Vec<usize> = weights.iter().map(|w| w.0).collect();
        joints.sort_unstable();
        assert_eq!(joints, [1, 2, 3, 4]);
    }
}
