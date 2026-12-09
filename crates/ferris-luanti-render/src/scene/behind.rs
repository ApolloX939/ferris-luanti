//! Where the third-person view is seen from: behind the player, and no
//! farther back than there is room for (`Camera::update`).

use std::sync::Arc;

use ferris_luanti_proto::content::ContentFeatures;
use ferris_luanti_proto::map::MapBlock;
use ferris_luanti_proto::wire::{V3f, V3s16};

use super::Map;
use crate::camera::Camera;

/// The camera of the third-person view: `eye`, the first-person camera,
/// moved back along the way it looks. `feet` is where the player stands (in
/// nodes), and `blocks` and `definition` are as
/// [`of_blocks`](super::of_blocks) takes them.
pub fn behind(
    blocks: &[(V3s16, &MapBlock)],
    eye: Camera,
    feet: V3f,
    mut definition: impl FnMut(u16) -> Option<Arc<ContentFeatures>>,
) -> Camera {
    let map = Map::of(blocks);
    let (sin_yaw, cos_yaw) = eye.yaw.to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = eye.pitch.to_radians().sin_cos();
    let ahead = [-sin_yaw * cos_pitch, -sin_pitch, cos_yaw * cos_pitch];
    let from = [eye.position.x, eye.position.y, eye.position.z];
    let mut at = [from[0], from[1] + 0.2, from[2]];
    let mut stopped = false;
    // in tenths of a node, from one node back to two and three quarters
    for step in 10..=27u8 {
        let far = f32::from(step) / 10.0;
        at[0] = from[0] - ahead[0] * far;
        at[2] = from[2] - ahead[2] * far;
        // close to the head it stays a little over the eye
        if step > 12 {
            at[1] = from[1] - ahead[1] * far;
        }
        let node = map.node(at.map(|c| c.round() as i32));
        if node
            .and_then(|n| definition(n.content))
            .is_some_and(|f| f.walkable)
        {
            for (at, ahead) in at.iter_mut().zip(ahead) {
                *at += ahead * 0.5;
            }
            stopped = true;
            break;
        }
    }
    if stopped {
        at[1] = at[1].min(feet.y + 2.0);
    }
    let [x, y, z] = at;
    Camera {
        position: V3f { x, y, z },
        ..eye
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use ferris_luanti_proto::content::{CONTENT_AIR, DrawType};

    use super::*;
    use crate::scene::testing::{near, shaped};
    use crate::scene::tests::{STONE, at, block};

    const GRASS: u16 = 20;

    fn nodes(content: u16) -> Option<Arc<ContentFeatures>> {
        match content {
            CONTENT_AIR => Some(Arc::new(ContentFeatures::air())),
            STONE => Some(Arc::new(shaped("stone", DrawType::Normal, |f| {
                f.walkable = true;
            }))),
            GRASS => Some(Arc::new(shaped("grass", DrawType::Plantlike, |f| {
                f.walkable = false;
            }))),
            _ => None,
        }
    }

    /// Where an eye at 5, 5, 8 sees from, over feet at 5, 3.375, 8, with
    /// these nodes about.
    fn from(pitch: f32, placed: &[(V3s16, u16)]) -> [f32; 3] {
        let block = block(placed);
        let v = |x, y, z| V3f { x, y, z };
        let mut eye = Camera::at(v(5.0, 5.0, 8.0));
        eye.pitch = pitch;
        let seen = behind(&[(at(0, 0, 0), &block)], eye, v(5.0, 3.375, 8.0), nodes);
        assert_eq!((seen.yaw, seen.pitch, seen.fov), (0.0, pitch, eye.fov));
        [seen.position.x, seen.position.y, seen.position.z]
    }

    #[test]
    fn it_is_behind_against_the_way_the_player_looks() {
        let level = from(0.0, &[]);
        assert!(near(level, [5.0, 5.0, 5.3]), "{level:?}");
        // looking down, it is higher: 2.7 along a line 30 degrees down
        let down = from(30.0, &[]);
        assert!(near(down, [5.0, 6.35, 5.662]), "{down:?}");
        // what can be walked through is not in the way
        assert_eq!(from(0.0, &[(at(5, 5, 6), GRASS)]), level);
    }

    #[test]
    fn it_stops_short_of_a_wall() {
        // the wall's face is at 6.5, and the first step past it, to 6.4, is
        // taken back by half a node
        let seen = from(0.0, &[(at(5, 5, 6), STONE)]);
        assert!(near(seen, [5.0, 5.0, 6.9]), "{seen:?}");
    }

    #[test]
    fn stopped_looking_down_it_is_no_higher_than_two_nodes_over_the_feet() {
        // an overhang above and behind the head
        let wall: Vec<_> = (6..10).map(|y| (at(5, y, 7), STONE)).collect();
        let seen = from(60.0, &wall);
        assert!((seen[1] - 5.375).abs() < 0.001, "{seen:?}");
    }
}
