//! Showing things on their way from where they were to where they are said to
//! be, so that they move every frame and not only when the bot says so.

use std::collections::HashMap;
use std::time::Duration;

use ferris_luanti::proto::wire::V3f;
use ferris_luanti::screenshot::{Pose, Shown};

/// How long a step takes to show, at least: about as often as a client says
/// where it is.
const SHORTEST: Duration = Duration::from_millis(100);

/// The most, for what is told of less often. News further apart than this is
/// of something that stood still in between.
const LONGEST: Duration = Duration::from_millis(200);

/// Farther than this at once, in nodes, is not a step but a jump.
const JUMP: f32 = 5.0;

/// A place and a turn, in nodes and degrees.
type Place = (V3f, V3f);

/// One thing on its way.
#[derive(Debug, Clone, Copy)]
struct Glide {
    from: Place,
    to: Place,
    start: Duration,
    over: Duration,
}

impl Glide {
    /// One that is there already.
    fn at(place: Place, now: Duration) -> Self {
        Self {
            from: place,
            to: place,
            start: now,
            over: Duration::ZERO,
        }
    }

    /// Where it is shown, and whether it is still on its way.
    fn shown(&self, now: Duration) -> (Place, bool) {
        let gone = now.saturating_sub(self.start);
        if gone >= self.over {
            return (self.to, false);
        }
        let part = gone.as_secs_f32() / self.over.as_secs_f32();
        let between = |a: f32, b: f32| a + (b - a) * part;
        // the short way round
        let turned = |a: f32, b: f32| a + ((b - a + 180.0).rem_euclid(360.0) - 180.0) * part;
        let (from, to) = (self.from, self.to);
        let position = V3f {
            x: between(from.0.x, to.0.x),
            y: between(from.0.y, to.0.y),
            z: between(from.0.z, to.0.z),
        };
        let rotation = V3f {
            x: turned(from.1.x, to.1.x),
            y: turned(from.1.y, to.1.y),
            z: turned(from.1.z, to.1.z),
        };
        ((position, rotation), true)
    }

    /// Takes in where it is now said to be.
    fn head_for(&mut self, to: Place, now: Duration) {
        if to == self.to {
            return;
        }
        let ((position, rotation), _) = self.shown(now);
        let far = [
            to.0.x - position.x,
            to.0.y - position.y,
            to.0.z - position.z,
        ];
        if far.iter().map(|d| d * d).sum::<f32>() > JUMP * JUMP {
            *self = Self::at(to, now);
            return;
        }
        let since = now.saturating_sub(self.start);
        let over = if since > LONGEST {
            SHORTEST
        } else {
            since.max(SHORTEST)
        };
        *self = Self {
            from: (position, rotation),
            to,
            start: now,
            over,
        };
    }
}

/// Where the player and the objects are shown.
#[derive(Debug, Default)]
pub(crate) struct Motion {
    player: Option<Glide>,
    objects: HashMap<u16, Glide>,
}

impl Motion {
    /// Takes in where everything is said to be at `now`, and says where to
    /// show what is not there yet, and whether anything is on its way.
    pub(crate) fn sample(
        &mut self,
        now: Duration,
        player: Option<Pose>,
        objects: impl IntoIterator<Item = (u16, V3f, V3f)>,
    ) -> (Shown, bool) {
        let mut shown = Shown::default();
        let mut moving = false;
        if let Some(pose) = player {
            let turn = V3f {
                x: pose.pitch,
                y: pose.yaw,
                z: 0.0,
            };
            let to = (pose.feet, turn);
            let glide = self.player.get_or_insert_with(|| Glide::at(to, now));
            glide.head_for(to, now);
            let ((feet, turn), on_its_way) = glide.shown(now);
            moving |= on_its_way;
            shown.player = Some(Pose {
                feet,
                pitch: turn.x,
                yaw: turn.y,
            });
        } else {
            self.player = None;
        }
        let mut before = std::mem::take(&mut self.objects);
        for (id, position, rotation) in objects {
            let to = (position, rotation);
            let mut glide = before.remove(&id).unwrap_or_else(|| Glide::at(to, now));
            glide.head_for(to, now);
            let (place, on_its_way) = glide.shown(now);
            if on_its_way {
                moving = true;
                shown.objects.insert(id, place);
            }
            self.objects.insert(id, glide);
        }
        (shown, moving)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn at(x: f32, yaw: f32) -> (V3f, V3f) {
        let v = |x, y| V3f { x, y, z: 0.0 };
        (v(x, 0.0), v(0.0, yaw))
    }

    fn pose(x: f32, yaw: f32) -> Pose {
        Pose {
            feet: at(x, 0.0).0,
            pitch: 0.0,
            yaw,
        }
    }

    /// Where one object is shown, and whether it is on its way.
    fn object(motion: &mut Motion, now: u64, to: (V3f, V3f)) -> ((f32, f32), bool) {
        let (shown, moving) = motion.sample(ms(now), None, [(2, to.0, to.1)]);
        let (position, rotation) = shown.objects.get(&2).copied().unwrap_or(to);
        ((position.x, rotation.y), moving)
    }

    #[test]
    fn a_step_is_glided_from_where_it_is_shown() {
        let mut motion = Motion::default();
        assert_eq!(object(&mut motion, 0, at(1.0, 0.0)), ((1.0, 0.0), false));
        // news of a step: it starts from where it was
        assert_eq!(object(&mut motion, 1000, at(2.0, 0.0)), ((1.0, 0.0), true));
        assert_eq!(object(&mut motion, 1050, at(2.0, 0.0)), ((1.5, 0.0), true));
        assert_eq!(object(&mut motion, 1100, at(2.0, 0.0)), ((2.0, 0.0), false));
    }

    #[test]
    fn a_step_takes_as_long_as_the_news_of_steps_are_apart() {
        let mut motion = Motion::default();
        object(&mut motion, 0, at(0.0, 0.0));
        object(&mut motion, 1000, at(1.0, 0.0));
        // 150 ms later, halfway from the 1.0 it has got to
        assert_eq!(object(&mut motion, 1150, at(2.0, 0.0)), ((1.0, 0.0), true));
        assert_eq!(object(&mut motion, 1225, at(2.0, 0.0)), ((1.5, 0.0), true));
        assert_eq!(object(&mut motion, 1300, at(2.0, 0.0)), ((2.0, 0.0), false));
    }

    #[test]
    fn a_turn_goes_the_short_way_round() {
        let mut motion = Motion::default();
        object(&mut motion, 0, at(0.0, 350.0));
        object(&mut motion, 1000, at(0.0, 10.0));
        let ((_, yaw), _) = object(&mut motion, 1050, at(0.0, 10.0));
        assert_eq!(yaw.rem_euclid(360.0), 0.0);
    }

    #[test]
    fn a_jump_is_not_glided() {
        let mut motion = Motion::default();
        object(&mut motion, 0, at(0.0, 0.0));
        assert_eq!(
            object(&mut motion, 1000, at(20.0, 90.0)),
            ((20.0, 90.0), false)
        );
    }

    #[test]
    fn the_player_glides_and_looks_round() {
        let mut motion = Motion::default();
        let none = [];
        motion.sample(ms(0), Some(pose(0.0, 0.0)), none);
        motion.sample(ms(1000), Some(pose(1.0, 180.0)), none);
        let (shown, moving) = motion.sample(ms(1050), Some(pose(1.0, 180.0)), none);
        let half = shown.player.unwrap();
        assert_eq!((half.feet.x, half.yaw.abs(), moving), (0.5, 90.0, true));
    }

    #[test]
    fn what_is_gone_is_forgotten() {
        let mut motion = Motion::default();
        object(&mut motion, 0, at(0.0, 0.0));
        motion.sample(ms(10), None, []);
        // the id is another's now
        assert_eq!(object(&mut motion, 20, at(3.0, 0.0)), ((3.0, 0.0), false));
    }
}
