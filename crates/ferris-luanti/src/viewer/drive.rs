//! Doing with the bot what the viewer in control asks.

use std::collections::VecDeque;
use std::time::Duration;

use ferris_luanti_proto::formspec::Submission;
use ferris_luanti_proto::inventory::InventoryAction;
use ferris_luanti_proto::wire::{V3f, V3s16};
use ferris_luanti_session::physics::WalkInput;

use super::hands::Buttons;
use super::link::{Answered, Moves};
use crate::session::{AuthProvider, Session};

/// How often a step of walking is taken, as often as the server wants
/// positions.
pub(super) const STEP: Duration = Duration::from_millis(90);

/// What the viewer in control has asked and is not done yet.
#[derive(Debug, Default)]
pub(super) struct Wishes {
    /// The keys it holds.
    pub(super) moves: Moves,
    /// Where it last turned the head to, pitch and yaw.
    pub(super) look: Option<(f32, f32)>,
    /// Lines to say.
    pub(super) chat: VecDeque<String>,
    /// The mouse buttons it holds.
    pub(super) buttons: Buttons,
    /// The hotbar slot it last chose.
    pub(super) wield: Option<u16>,
    /// What it has done with items and forms, in order.
    pub(super) deeds: VecDeque<Deed>,
    /// Whether a viewer has control.
    pub(super) controlled: bool,
}

/// Something done with items or a form.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Deed {
    Inventory(InventoryAction),
    Answer { form: Answered, fields: Submission },
}

/// What of a player can be driven.
pub(super) trait Body {
    fn position(&self) -> Option<V3f>;
    fn yaw(&self) -> f32;
    /// Whether it stands, or hangs still if it is `flying`.
    fn at_rest(&self, flying: bool) -> bool;
    /// Whether a step of walking with `input` would take it lower.
    fn would_fall(&mut self, input: WalkInput) -> bool;
    fn look(&mut self, pitch: f32, yaw: f32);
    fn walk(&mut self, input: WalkInput, dt: f32);
    fn say(&mut self, line: &str, now: Duration);
    fn deed(&mut self, deed: Deed);
}

impl<A: AuthProvider> Body for Session<A> {
    fn position(&self) -> Option<V3f> {
        self.player().position()
    }

    fn yaw(&self) -> f32 {
        self.player().yaw()
    }

    fn at_rest(&self, flying: bool) -> bool {
        let speed = self.player().speed();
        let still = [speed.x, speed.y, speed.z].iter().all(|v| v.abs() < 0.01);
        still && (flying || self.player().on_ground())
    }

    fn would_fall(&mut self, input: WalkInput) -> bool {
        Session::would_fall(self, input)
    }

    fn look(&mut self, pitch: f32, yaw: f32) {
        self.set_look(pitch, yaw);
    }

    fn walk(&mut self, input: WalkInput, dt: f32) {
        // a bot that cannot walk yet does not
        let _ = Session::walk(self, input, dt);
    }

    fn say(&mut self, line: &str, now: Duration) {
        // one that cannot be said, such as to a full queue, is let go
        let _ = self.send_chat(line, now);
    }

    fn deed(&mut self, deed: Deed) {
        // one the server cannot be sent is let go
        let _ = match deed {
            Deed::Inventory(action) => self.inventory_action(action),
            Deed::Answer {
                form: Answered::Server(formname),
                fields,
            } => self.send_form_fields(&formname, &fields),
            Deed::Answer {
                form: Answered::Node([x, y, z]),
                fields,
            } => {
                // a node's own form has no name
                self.send_node_fields(V3s16 { x, y, z }, "", &fields)
            }
        };
    }
}

/// The walking under way.
#[derive(Debug, Default)]
pub(super) struct Drive {
    /// When the next step is due, while there is walking to do.
    next: Option<Duration>,
    /// The keys last acted on.
    moves: Moves,
    /// Where the last step left the player.
    left_at: Option<V3f>,
    /// Where the player was the last time it was looked at.
    seen_at: Option<V3f>,
}

impl Drive {
    /// Does what is wished, and says when to be called again.
    pub(super) fn act(
        &mut self,
        body: &mut impl Body,
        wishes: &mut Wishes,
        now: Duration,
    ) -> Option<Duration> {
        if let Some((pitch, yaw)) = wishes.look.take() {
            body.look(pitch, yaw);
        }
        for deed in wishes.deeds.drain(..) {
            body.deed(deed);
        }
        for line in wishes.chat.drain(..) {
            body.say(&line, now);
        }
        let moves = wishes.moves;
        let held = [
            moves.forward,
            moves.back,
            moves.left,
            moves.right,
            moves.jump,
            moves.sneak,
        ]
        .contains(&true);
        if moves != self.moves {
            // a new key is acted on at once, as is switching flying off
            self.moves = moves;
            self.next = Some(now);
            self.left_at = body.position();
        }
        // what it stands on may have been dug away. One that something else
        // is moving is left to it
        let here = body.position();
        let still = std::mem::replace(&mut self.seen_at, here) == here;
        if self.next.is_none()
            && wishes.controlled
            && still
            && body.would_fall(input(moves, body.yaw()))
        {
            self.next = Some(now);
            self.left_at = here;
        }
        let due = self.next?;
        // with no key held it only comes to rest, unless something else is
        // moving the player, which is then left to it
        if !held && body.position() != self.left_at {
            self.next = None;
            return None;
        }
        if now < due {
            return Some(due);
        }
        body.walk(input(moves, body.yaw()), STEP.as_secs_f32());
        self.left_at = body.position();
        self.seen_at = self.left_at;
        // a late step is not made up for with a burst of them
        self.next = (held || !body.at_rest(moves.fly)).then(|| (due + STEP).max(now));
        self.next
    }
}

/// The keys as a step of walking, for a player facing `yaw`.
fn input(moves: Moves, yaw: f32) -> WalkInput {
    let along = f32::from(i8::from(moves.forward) - i8::from(moves.back));
    let aside = f32::from(i8::from(moves.left) - i8::from(moves.right));
    let walking = along != 0.0 || aside != 0.0;
    let mut input = WalkInput::default();
    input.heading = yaw + aside.atan2(along).to_degrees();
    input.speed = if walking { 1.0 } else { 0.0 };
    input.jump = moves.jump;
    input.sneak = moves.sneak;
    input.aux1 = moves.aux1;
    input.free_move = moves.fly;
    input.fast_move = moves.fast;
    input.noclip = moves.noclip;
    input
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Puppet {
        at: V3f,
        yaw: f32,
        /// Steps before it is at rest.
        settles_in: u32,
        /// Whether nothing holds it up.
        unsupported: bool,
        steps: Vec<WalkInput>,
        said: Vec<String>,
        done: Vec<Deed>,
    }

    impl Body for Puppet {
        fn position(&self) -> Option<V3f> {
            Some(self.at)
        }

        fn yaw(&self) -> f32 {
            self.yaw
        }

        fn at_rest(&self, _: bool) -> bool {
            self.settles_in == 0
        }

        fn would_fall(&mut self, input: WalkInput) -> bool {
            self.unsupported && !input.free_move
        }

        fn look(&mut self, _: f32, yaw: f32) {
            self.yaw = yaw;
        }

        fn walk(&mut self, input: WalkInput, _: f32) {
            self.settles_in = self.settles_in.saturating_sub(1);
            self.at.z += 1.0;
            self.steps.push(input);
        }

        fn say(&mut self, line: &str, _: Duration) {
            self.said.push(line.into());
        }

        fn deed(&mut self, deed: Deed) {
            self.done.push(deed);
        }
    }

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn forward() -> Wishes {
        let mut wishes = Wishes::default();
        wishes.moves.forward = true;
        wishes
    }

    #[test]
    fn nothing_wished_is_nothing_done() {
        let mut bot = Puppet::default();
        let next = Drive::default().act(&mut bot, &mut Wishes::default(), ms(0));
        assert_eq!((next, bot.steps.len()), (None, 0));
    }

    #[test]
    fn a_held_key_walks_a_step_at_a_time_the_way_the_head_is_turned() {
        let (mut bot, mut drive) = (Puppet::default(), Drive::default());
        let mut wishes = forward();
        wishes.moves.left = true;
        wishes.look = Some((10.0, 90.0));
        assert_eq!(drive.act(&mut bot, &mut wishes, ms(0)), Some(ms(90)));
        // not before the next is due
        assert_eq!(drive.act(&mut bot, &mut wishes, ms(50)), Some(ms(90)));
        assert_eq!(drive.act(&mut bot, &mut wishes, ms(90)), Some(ms(180)));
        assert_eq!(bot.steps.len(), 2);
        assert_eq!((bot.steps[0].heading, bot.steps[0].speed), (135.0, 1.0));
    }

    #[test]
    fn letting_go_comes_to_rest() {
        let (mut bot, mut drive) = (Puppet::default(), Drive::default());
        drive.act(&mut bot, &mut forward(), ms(0));
        // in the air
        bot.settles_in = 3;
        let mut nothing = Wishes::default();
        assert_eq!(drive.act(&mut bot, &mut nothing, ms(20)), Some(ms(110)));
        assert_eq!(bot.steps.last().map(|step| step.speed), Some(0.0));
        assert_eq!(drive.act(&mut bot, &mut nothing, ms(110)), Some(ms(200)));
        assert_eq!(drive.act(&mut bot, &mut nothing, ms(200)), None);
        assert_eq!(bot.steps.len(), 4);
    }

    #[test]
    fn coming_to_rest_gives_way_to_whatever_else_moves_the_player() {
        let (mut bot, mut drive) = (Puppet::default(), Drive::default());
        drive.act(&mut bot, &mut forward(), ms(0));
        bot.settles_in = 9;
        drive.act(&mut bot, &mut Wishes::default(), ms(20));
        // the program walks it
        bot.at.x += 1.0;
        assert_eq!(drive.act(&mut bot, &mut Wishes::default(), ms(110)), None);
        assert_eq!(bot.steps.len(), 2);
    }

    #[test]
    fn one_left_with_nothing_under_it_falls_if_the_viewer_has_control() {
        let (mut bot, mut drive) = (Puppet::default(), Drive::default());
        let mut idle = Wishes {
            controlled: true,
            ..Wishes::default()
        };
        drive.act(&mut bot, &mut idle, ms(0));
        // what it stood on is dug away
        (bot.unsupported, bot.settles_in) = (true, 2);
        assert_eq!(drive.act(&mut bot, &mut idle, ms(500)), Some(ms(590)));
        assert_eq!(drive.act(&mut bot, &mut idle, ms(590)), None);
        assert_eq!(bot.steps.len(), 2);
    }

    #[test]
    fn it_hangs_while_flying_or_while_the_program_has_it() {
        let (mut bot, mut drive) = (Puppet::default(), Drive::default());
        bot.unsupported = true;
        let mut program = Wishes::default();
        drive.act(&mut bot, &mut program, ms(0));
        drive.act(&mut bot, &mut program, ms(500));
        let mut flying = Wishes::default();
        (flying.controlled, flying.moves.fly) = (true, true);
        drive.act(&mut bot, &mut flying, ms(600));
        let steps = bot.steps.len();
        drive.act(&mut bot, &mut flying, ms(900));
        assert_eq!(bot.steps.len(), steps);
    }

    #[test]
    fn what_is_done_with_items_and_forms_is_done_once_in_order() {
        let (mut bot, mut drive) = (Puppet::default(), Drive::default());
        let deeds = [
            Deed::Inventory(InventoryAction::Craft {
                count: 1,
                craft_inv: ferris_luanti_proto::inventory::InventoryLocation::CurrentPlayer,
            }),
            Deed::Answer {
                form: Answered::Server("sign".into()),
                fields: Submission::default(),
            },
        ];
        let mut wishes = Wishes::default();
        wishes.deeds.extend(deeds.clone());
        drive.act(&mut bot, &mut wishes, ms(0));
        drive.act(&mut bot, &mut wishes, ms(1));
        assert_eq!(bot.done, deeds);
    }

    #[test]
    fn a_line_is_said_once() {
        let (mut bot, mut drive) = (Puppet::default(), Drive::default());
        let mut wishes = Wishes::default();
        wishes.chat.push_back("hello".into());
        drive.act(&mut bot, &mut wishes, ms(0));
        drive.act(&mut bot, &mut wishes, ms(1));
        assert_eq!(bot.said, ["hello"]);
    }
}
