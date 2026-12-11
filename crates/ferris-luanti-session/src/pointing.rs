//! What a player points at: the node or object its look falls on, within
//! reach, as Luanti's client finds it (`Environment::continueRaycast`).
//! [`Session::pointed`](crate::session::Session::pointed) asks for the
//! player.

use ferris_luanti_proto::content::{Aabb, Pointable};
use ferris_luanti_proto::message::PointedThing;
use ferris_luanti_proto::wire::V3f;
use std::collections::BTreeMap;

/// What is pointed at.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[non_exhaustive]
pub struct Pointed {
    /// The node or object, as the server is told of it
    /// ([`PointedThing::Nothing`] is never here).
    pub thing: PointedThing,
    /// The boxes it is pointed at by, in nodes in the world: where an
    /// outline around it goes.
    pub boxes: Vec<Aabb>,
}

/// Which way a player with this look faces: a unit vector.
pub(crate) fn direction(pitch: f32, yaw: f32) -> V3f {
    let (sin_pitch, cos_pitch) = pitch.to_radians().sin_cos();
    let (sin_yaw, cos_yaw) = yaw.to_radians().sin_cos();
    V3f {
        x: -sin_yaw * cos_pitch,
        y: -sin_pitch,
        z: cos_yaw * cos_pitch,
    }
}

/// Where the ray enters a box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Hit {
    /// How far along the ray, in nodes.
    pub distance: f32,
    /// The point it enters at.
    pub point: V3f,
    /// Which way the side it enters by faces. From inside a box, back
    /// toward where the look comes from.
    pub normal: [i16; 3],
    /// The middle of the box hit.
    pub center: V3f,
}

/// A look from a point, as far as it reaches or to the nearest box found.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cast {
    from: [f32; 3],
    along: [f32; 3],
    reach: f32,
}

impl Cast {
    /// `along` is a unit vector.
    pub fn new(from: V3f, along: V3f, reach: f32) -> Self {
        Self {
            from: [from.x, from.y, from.z],
            along: [along.x, along.y, along.z],
            reach,
        }
    }

    /// Where the ray enters a box within what is left of the reach, and the
    /// axis of the side it enters by (`None` from inside).
    fn enters(&self, boxed: &Aabb) -> Option<(f32, Option<usize>)> {
        let min = [boxed.min.x, boxed.min.y, boxed.min.z];
        let max = [boxed.max.x, boxed.max.y, boxed.max.z];
        let (mut enter, mut leave, mut side) = (0.0f32, self.reach, None);
        for axis in 0..3 {
            let (from, along) = (self.from[axis], self.along[axis]);
            if along.abs() < 1e-9 {
                if from < min[axis] || from > max[axis] {
                    return None;
                }
                continue;
            }
            let (a, b) = ((min[axis] - from) / along, (max[axis] - from) / along);
            let (near, far) = if a < b { (a, b) } else { (b, a) };
            if near > enter {
                (enter, side) = (near, Some(axis));
            }
            leave = leave.min(far);
        }
        (enter <= leave).then_some((enter, side))
    }

    /// Whether the ray goes through a box, however it compares to others.
    pub fn crosses(&self, boxed: &Aabb) -> bool {
        self.enters(boxed).is_some()
    }

    /// The nearest of the boxes of one thing that the ray enters. If it
    /// does, only what is nearer counts from then on.
    pub fn test(&mut self, boxes: &[Aabb]) -> Option<Hit> {
        let mut nearest = None;
        for boxed in boxes {
            let Some((distance, side)) = self.enters(boxed) else {
                continue;
            };
            self.reach = distance;
            let normal = match side {
                Some(axis) => {
                    let mut n = [0; 3];
                    n[axis] = if self.along[axis] > 0.0 { -1 } else { 1 };
                    n
                }
                None => {
                    // back along the axis the look runs along most
                    let most = (0..3).fold(0, |a, b| {
                        if self.along[b].abs() > self.along[a].abs() {
                            b
                        } else {
                            a
                        }
                    });
                    let mut n = [0; 3];
                    n[most] = if self.along[most] > 0.0 { -1 } else { 1 };
                    n
                }
            };
            let at = |axis: usize| self.from[axis] + self.along[axis] * distance;
            let middle = |a: f32, b: f32| (a + b) / 2.0;
            nearest = Some(Hit {
                distance,
                point: V3f {
                    x: at(0),
                    y: at(1),
                    z: at(2),
                },
                normal,
                center: V3f {
                    x: middle(boxed.min.x, boxed.max.x),
                    y: middle(boxed.min.y, boxed.max.y),
                    z: middle(boxed.min.z, boxed.max.z),
                },
            });
        }
        nearest
    }
}

/// What an item's pointabilities say of a thing by its name or else its
/// groups, or `None` if nothing (`pointabilities.cpp`). Of several groups,
/// pointable wins over not, and not over blocking.
pub(crate) fn overridden(
    names: &BTreeMap<String, Pointable>,
    group_rules: &BTreeMap<String, Pointable>,
    name: &str,
    has_group: impl Fn(&str) -> bool,
) -> Option<Pointable> {
    if let Some(found) = names.get(name) {
        return Some(*found);
    }
    let mut result = None;
    for (group, pointable) in group_rules {
        if !has_group(group) {
            continue;
        }
        match pointable {
            Pointable::Yes => return Some(Pointable::Yes),
            Pointable::No => result = Some(Pointable::No),
            Pointable::Blocking => {
                result.get_or_insert(Pointable::Blocking);
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f32, y: f32, z: f32) -> V3f {
        V3f { x, y, z }
    }

    /// A node-sized box about a place.
    fn cube(x: f32, y: f32, z: f32) -> Aabb {
        Aabb {
            min: v(x - 0.5, y - 0.5, z - 0.5),
            max: v(x + 0.5, y + 0.5, z + 0.5),
        }
    }

    const AHEAD: V3f = V3f {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };

    #[test]
    fn the_nearest_box_on_the_ray_is_hit_on_the_side_facing_it() {
        let mut cast = Cast::new(v(0.0, 0.0, 0.0), AHEAD, 4.0);
        assert!(cast.test(&[cube(0.0, 0.0, 3.0)]).is_some());
        let hit = cast.test(&[cube(0.0, 0.0, 2.0)]).unwrap();
        assert_eq!((hit.distance, hit.normal), (1.5, [0, 0, -1]));
        // farther than the nearest so far
        assert!(cast.test(&[cube(0.0, 0.0, 3.0)]).is_none());
    }

    #[test]
    fn what_is_beside_behind_or_out_of_reach_is_not_hit() {
        let mut cast = Cast::new(v(0.0, 0.0, 0.0), AHEAD, 4.0);
        for boxed in [
            cube(2.0, 0.0, 2.0),
            cube(0.0, 0.0, -2.0),
            cube(0.0, 0.0, 5.0),
        ] {
            assert!(cast.test(&[boxed]).is_none(), "{boxed:?}");
        }
    }

    #[test]
    fn a_side_is_told_from_a_slanting_look() {
        // down and ahead onto the top of a node
        let down = v(0.0, -0.8, 0.6);
        let mut cast = Cast::new(v(0.0, 2.0, 0.0), down, 4.0);
        let hit = cast.test(&[cube(0.0, 0.0, 1.0)]).unwrap();
        assert_eq!(hit.normal, [0, 1, 0]);
    }

    #[test]
    fn from_inside_a_box_it_is_hit_at_once() {
        let mut cast = Cast::new(v(0.0, 0.0, 0.0), AHEAD, 4.0);
        let hit = cast.test(&[cube(0.0, 0.0, 0.0)]).unwrap();
        assert_eq!((hit.distance, hit.normal), (0.0, [0, 0, -1]));
    }

    #[test]
    fn an_item_says_by_name_or_else_group_what_it_points_at() {
        let names = BTreeMap::from([("a".to_string(), Pointable::No)]);
        let groups = BTreeMap::from([
            ("hard".to_string(), Pointable::Blocking),
            ("soft".to_string(), Pointable::Yes),
            ("far".to_string(), Pointable::No),
        ]);
        let of = |name, has: &[&str]| overridden(&names, &groups, name, |g| has.contains(&g));
        // a name comes before any group
        assert_eq!(of("a", &["soft"]), Some(Pointable::No));
        assert_eq!(of("b", &["hard", "soft", "far"]), Some(Pointable::Yes));
        assert_eq!(of("b", &["hard", "far"]), Some(Pointable::No));
        assert_eq!(of("b", &["hard"]), Some(Pointable::Blocking));
        assert_eq!(of("b", &[]), None);
    }

    #[test]
    fn a_look_goes_where_luanti_has_it_go() {
        let near =
            |a: V3f, b: V3f| (a.x - b.x).abs() + (a.y - b.y).abs() + (a.z - b.z).abs() < 1e-5;
        assert!(near(direction(0.0, 0.0), v(0.0, 0.0, 1.0)));
        assert!(near(direction(0.0, 90.0), v(-1.0, 0.0, 0.0)));
        assert!(near(direction(90.0, 0.0), v(0.0, -1.0, 0.0)));
    }
}
