//! The mouse buttons of the viewer in control, done with the bot as Luanti's
//! client does them (`Game::processPlayerInteraction`).

use std::time::Duration;

use ferris_luanti_proto::message::{InteractAction, PointedThing};
use ferris_luanti_proto::wire::V3s16;

use crate::session::{AuthProvider, Session};

/// `repeat_place_time`.
const PLACE_AGAIN: Duration = Duration::from_millis(250);
/// `object_hit_delay`.
const HIT_AGAIN: Duration = Duration::from_millis(200);
/// The wait after a punch, or a node dug at once, before digging.
const PAUSE: Duration = Duration::from_millis(150);
/// The longest wait after a node dug.
const LONGEST_PAUSE: Duration = Duration::from_millis(300);
/// The stages of the cracks, which set the wait after a node dug.
const CRACKS: u32 = 5;
/// How long a node dug is left for the server to take away.
const GONE: Duration = Duration::from_secs(1);

/// The mouse buttons: left digs and punches, right places and uses.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Buttons {
    pub(super) dig: bool,
    pub(super) place: bool,
    /// Pressed since last looked, though maybe let go again.
    pub(super) dig_pressed: bool,
    pub(super) place_pressed: bool,
}

/// What of a player can be handled.
pub(super) trait Grip {
    /// What is pointed at; without `objects`, only nodes.
    fn pointed(&mut self, objects: bool) -> Option<PointedThing>;
    /// The content of a node.
    fn content_at(&self, pos: V3s16) -> Option<u16>;
    /// Whether what is wielded has a use of its own.
    fn usable(&self) -> bool;
    /// The buttons held, for the server.
    fn hold(&mut self, dig: bool, place: bool);
    /// Starts digging, and says for how long; `None` if it cannot be dug.
    fn dig(&mut self, pos: V3s16, now: Duration) -> Option<Duration>;
    /// The node whose dig is not finished yet.
    fn digging(&self) -> Option<V3s16>;
    fn interact(&mut self, action: InteractAction, thing: PointedThing);
}

/// A node under the left button.
#[derive(Debug, Clone, Copy)]
struct Dig {
    pos: V3s16,
    /// How long the dig takes, or `None` for a node only punched.
    takes: Option<Duration>,
}

/// What the buttons have under way.
#[derive(Debug, Default)]
pub(super) struct Hands {
    held: (bool, bool),
    dig: Option<Dig>,
    /// A node has been dug at since the left button went down, so objects
    /// are not looked for.
    on_node: bool,
    dig_from: Duration,
    hit_from: Duration,
    place_from: Duration,
    /// A node just dug, its content, and until when it is not dug again.
    dug: Option<(V3s16, Option<u16>, Duration)>,
}

impl Hands {
    /// Gives up a dig under way, as when something else is taken in hand.
    pub(super) fn let_go(&mut self, body: &mut impl Grip) {
        if self.dig.take().is_some() {
            body.interact(InteractAction::StopDigging, PointedThing::Nothing);
        }
    }

    /// Does what the buttons ask, and says whether to be called again.
    pub(super) fn act(&mut self, body: &mut impl Grip, buttons: Buttons, now: Duration) -> bool {
        let dig = buttons.dig || buttons.dig_pressed;
        let place = buttons.place || buttons.place_pressed;
        if self.held != (buttons.dig, buttons.place) {
            self.held = (buttons.dig, buttons.place);
            body.hold(buttons.dig, buttons.place);
        }
        if !dig {
            self.on_node = false;
        }
        if !dig && !place && self.dig.is_none() {
            return false;
        }
        let pointed = body.pointed(!self.on_node);
        if let Some(under_way) = self.dig {
            if under_way.takes.is_some() && body.digging() != Some(under_way.pos) {
                self.finished(body, under_way, now);
            } else {
                let away = !matches!(pointed,
                    Some(PointedThing::Node { under, .. }) if under == under_way.pos);
                // a node dug at once goes even for the shortest click
                let released = !dig && under_way.takes != Some(Duration::ZERO);
                if away || released {
                    self.let_go(body);
                }
            }
        }
        if dig && body.usable() {
            if buttons.dig_pressed {
                body.interact(
                    InteractAction::Use,
                    pointed.unwrap_or(PointedThing::Nothing),
                );
            }
        } else {
            match pointed {
                Some(thing @ PointedThing::Node { under, .. }) => {
                    if dig {
                        self.start(body, thing, under, now);
                    }
                    if place && (buttons.place_pressed || now >= self.place_from) {
                        body.interact(InteractAction::Place, thing);
                        self.place_from = now + PLACE_AGAIN;
                    }
                }
                Some(thing @ PointedThing::Object(_)) => {
                    if dig {
                        if buttons.dig_pressed || now >= self.hit_from {
                            body.interact(InteractAction::StartDigging, thing);
                            self.hit_from = now + HIT_AGAIN;
                            self.dig_from = now + PAUSE;
                        }
                    } else if buttons.place_pressed {
                        body.interact(InteractAction::Place, thing);
                    }
                }
                Some(PointedThing::Nothing) | None => {
                    if buttons.place_pressed && !dig {
                        body.interact(InteractAction::Activate, PointedThing::Nothing);
                    }
                }
            }
        }
        buttons.dig || buttons.place || self.dig.is_some()
    }

    fn start(&mut self, body: &mut impl Grip, thing: PointedThing, pos: V3s16, now: Duration) {
        if self.dig.is_some() || now < self.dig_from {
            return;
        }
        if let Some((dug, content, until)) = self.dug
            && dug == pos
            && now < until
            && body.content_at(pos) == content
        {
            return;
        }
        let takes = body.dig(pos, now);
        if takes.is_none() {
            body.interact(InteractAction::StartDigging, thing);
        }
        self.dig = Some(Dig { pos, takes });
        self.on_node = true;
    }

    fn finished(&mut self, body: &mut impl Grip, done: Dig, now: Duration) {
        let takes = done.takes.unwrap_or_default();
        let pause = if takes.is_zero() {
            PAUSE
        } else {
            (takes / CRACKS).min(LONGEST_PAUSE)
        };
        self.dig = None;
        self.dig_from = now + pause;
        self.dug = Some((done.pos, body.content_at(done.pos), now + GONE));
    }
}

impl<A: AuthProvider> Grip for Session<A> {
    fn pointed(&mut self, objects: bool) -> Option<PointedThing> {
        // nothing is pointed at while that cannot be told
        let pointed = if objects {
            Session::pointed(self)
        } else {
            self.pointed_node()
        };
        pointed.ok().flatten().map(|p| p.thing)
    }

    fn content_at(&self, pos: V3s16) -> Option<u16> {
        self.world().node(pos).map(|n| n.content)
    }

    fn usable(&self) -> bool {
        self.wielded_item()
            .filter(|stack| !stack.name.is_empty())
            .and_then(|stack| self.item_defs()?.get(&stack.name).ok()?)
            .is_some_and(|definition| definition.usable)
    }

    fn hold(&mut self, dig: bool, place: bool) {
        let keys = self.held_keys();
        self.set_held_keys(crate::session::Keys { dig, place, ..keys });
    }

    fn dig(&mut self, pos: V3s16, now: Duration) -> Option<Duration> {
        let params = Session::dig(self, pos, now).ok()?;
        Some(Duration::from_secs_f32(params.time.clamp(0.0, 3600.0)))
    }

    fn digging(&self) -> Option<V3s16> {
        Session::digging(self).map(|dig| dig.pos)
    }

    fn interact(&mut self, action: InteractAction, thing: PointedThing) {
        // one the server cannot be sent is let go
        let _ = Session::interact(self, action, thing);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE: V3s16 = V3s16 { x: 1, y: 2, z: 3 };

    fn node(under: V3s16) -> PointedThing {
        PointedThing::Node {
            under,
            above: V3s16 {
                y: under.y + 1,
                ..under
            },
        }
    }

    struct Puppet {
        pointed: Option<PointedThing>,
        usable: bool,
        takes: Option<Duration>,
        digging: Option<V3s16>,
        done: Vec<(InteractAction, PointedThing)>,
        digs: u32,
    }

    impl Puppet {
        fn facing(pointed: PointedThing) -> Self {
            Self {
                pointed: Some(pointed),
                usable: false,
                takes: Some(ms(1000)),
                digging: None,
                done: Vec::new(),
                digs: 0,
            }
        }

        fn actions(&self) -> Vec<InteractAction> {
            self.done.iter().map(|(action, _)| *action).collect()
        }
    }

    impl Grip for Puppet {
        fn pointed(&mut self, _: bool) -> Option<PointedThing> {
            self.pointed
        }
        fn content_at(&self, _: V3s16) -> Option<u16> {
            Some(1)
        }
        fn usable(&self) -> bool {
            self.usable
        }
        fn hold(&mut self, _: bool, _: bool) {}
        fn dig(&mut self, pos: V3s16, _: Duration) -> Option<Duration> {
            self.takes?;
            self.digging = Some(pos);
            self.digs += 1;
            self.takes
        }
        fn digging(&self) -> Option<V3s16> {
            self.digging
        }
        fn interact(&mut self, action: InteractAction, thing: PointedThing) {
            if action == InteractAction::StopDigging {
                self.digging = None;
            }
            self.done.push((action, thing));
        }
    }

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    const LEFT: Buttons = Buttons {
        dig: true,
        place: false,
        dig_pressed: false,
        place_pressed: false,
    };
    const CLICK_LEFT: Buttons = Buttons {
        dig: true,
        place: false,
        dig_pressed: true,
        place_pressed: false,
    };
    const RIGHT: Buttons = Buttons {
        dig: false,
        place: true,
        dig_pressed: false,
        place_pressed: false,
    };
    const CLICK_RIGHT: Buttons = Buttons {
        dig: false,
        place: true,
        dig_pressed: false,
        place_pressed: true,
    };
    const NONE: Buttons = Buttons {
        dig: false,
        place: false,
        dig_pressed: false,
        place_pressed: false,
    };

    #[test]
    fn holding_left_digs_and_letting_go_stops() {
        let (mut bot, mut hands) = (Puppet::facing(node(NODE)), Hands::default());
        assert!(hands.act(&mut bot, CLICK_LEFT, ms(0)));
        assert!(hands.act(&mut bot, LEFT, ms(90)));
        assert_eq!((bot.digs, bot.digging), (1, Some(NODE)));
        assert!(!hands.act(&mut bot, NONE, ms(180)));
        assert_eq!(bot.actions(), [InteractAction::StopDigging]);
    }

    #[test]
    fn looking_at_another_node_digs_that_one() {
        let (mut bot, mut hands) = (Puppet::facing(node(NODE)), Hands::default());
        hands.act(&mut bot, CLICK_LEFT, ms(0));
        let other = V3s16 { x: 5, ..NODE };
        bot.pointed = Some(node(other));
        hands.act(&mut bot, LEFT, ms(90));
        assert_eq!(bot.actions(), [InteractAction::StopDigging]);
        assert_eq!((bot.digs, bot.digging), (2, Some(other)));
    }

    #[test]
    fn the_next_node_waits_a_moment_and_the_dug_one_is_given_time_to_go() {
        let (mut bot, mut hands) = (Puppet::facing(node(NODE)), Hands::default());
        hands.act(&mut bot, CLICK_LEFT, ms(0));
        bot.digging = None;
        hands.act(&mut bot, LEFT, ms(1000));
        // a fifth of the dig time has not gone by
        bot.pointed = Some(node(V3s16 { x: 5, ..NODE }));
        hands.act(&mut bot, LEFT, ms(1100));
        assert_eq!(bot.digs, 1);
        hands.act(&mut bot, LEFT, ms(1200));
        assert_eq!(bot.digs, 2);
        // the same node, still there: not before the server has had a second
        bot.digging = None;
        hands.act(&mut bot, LEFT, ms(2300));
        hands.act(&mut bot, LEFT, ms(2900));
        assert_eq!(bot.digs, 2);
        hands.act(&mut bot, LEFT, ms(3300));
        assert_eq!(bot.digs, 3);
    }

    #[test]
    fn a_node_that_cannot_be_dug_is_punched_once() {
        let (mut bot, mut hands) = (Puppet::facing(node(NODE)), Hands::default());
        bot.takes = None;
        hands.act(&mut bot, CLICK_LEFT, ms(0));
        hands.act(&mut bot, LEFT, ms(500));
        assert_eq!(bot.actions(), [InteractAction::StartDigging]);
    }

    #[test]
    fn a_click_takes_a_node_that_is_dug_at_once() {
        let (mut bot, mut hands) = (Puppet::facing(node(NODE)), Hands::default());
        bot.takes = Some(ms(0));
        assert!(hands.act(&mut bot, CLICK_LEFT, ms(0)));
        hands.act(&mut bot, NONE, ms(20));
        assert_eq!(bot.digging, Some(NODE));
        bot.digging = None;
        assert!(!hands.act(&mut bot, NONE, ms(90)));
        assert!(bot.done.is_empty());
    }

    #[test]
    fn holding_right_places_again_and_again() {
        let (mut bot, mut hands) = (Puppet::facing(node(NODE)), Hands::default());
        hands.act(&mut bot, CLICK_RIGHT, ms(0));
        hands.act(&mut bot, RIGHT, ms(90));
        hands.act(&mut bot, RIGHT, ms(270));
        assert_eq!(bot.done, [(InteractAction::Place, node(NODE)); 2]);
    }

    #[test]
    fn an_object_is_punched_while_held_and_right_clicked_once() {
        let thing = PointedThing::Object(7);
        let (mut bot, mut hands) = (Puppet::facing(thing), Hands::default());
        hands.act(&mut bot, CLICK_LEFT, ms(0));
        hands.act(&mut bot, LEFT, ms(90));
        hands.act(&mut bot, LEFT, ms(200));
        assert_eq!(bot.done, [(InteractAction::StartDigging, thing); 2]);
        bot.done.clear();
        hands.act(&mut bot, CLICK_RIGHT, ms(300));
        hands.act(&mut bot, RIGHT, ms(900));
        assert_eq!(bot.done, [(InteractAction::Place, thing)]);
    }

    #[test]
    fn at_nothing_a_right_click_activates_and_a_usable_item_is_used() {
        let (mut bot, mut hands) = (Puppet::facing(node(NODE)), Hands::default());
        bot.pointed = None;
        hands.act(&mut bot, CLICK_RIGHT, ms(0));
        assert_eq!(bot.actions(), [InteractAction::Activate]);
        bot.done.clear();
        bot.usable = true;
        bot.pointed = Some(node(NODE));
        hands.act(&mut bot, CLICK_LEFT, ms(90));
        hands.act(&mut bot, LEFT, ms(900));
        assert_eq!(bot.actions(), [InteractAction::Use]);
        assert_eq!(bot.digs, 0);
    }
}
