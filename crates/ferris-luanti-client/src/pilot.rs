//! Steering the bot from the window: the mouse turns its head and its
//! buttons dig and place, and Luanti's keys walk it and choose what it
//! holds.

use eframe::egui::{self, Key, PointerButton, Vec2};
use ferris_luanti::viewer::link::Moves;

/// Degrees the head turns for each unit the mouse moves, Luanti's default
/// sensitivity.
const SENSITIVITY: f32 = 0.2;

/// How far the head can look up or down, as in Luanti.
const STEEPEST: f32 = 89.5;

/// The steering under way.
#[derive(Debug, Default)]
pub(crate) struct Pilot {
    /// Pitch and yaw, while the mouse is captured.
    pub(crate) look: Option<(f32, f32)>,
    /// The keys last told of, with what is switched on.
    pub(crate) moves: Moves,
    /// The left and right mouse buttons last told of.
    buttons: (bool, bool),
    /// The hotbar slot last chosen and not yet seen taken in hand.
    pub(crate) chosen: Option<u16>,
}

/// Luanti's keys for the first ten hotbar slots.
const SLOTS: [Key; 10] = [
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
    Key::Num6,
    Key::Num7,
    Key::Num8,
    Key::Num9,
    Key::Num0,
];

impl Pilot {
    /// Turns the head by what the mouse moved, and says where it looks if
    /// that is somewhere new.
    pub(crate) fn turn(&mut self, mouse: Vec2) -> Option<(f32, f32)> {
        let (pitch, yaw) = self.look?;
        if mouse == Vec2::ZERO {
            return None;
        }
        let pitch = (pitch + mouse.y * SENSITIVITY).clamp(-STEEPEST, STEEPEST);
        let yaw = (yaw - mouse.x * SENSITIVITY).rem_euclid(360.0);
        self.look = Some((pitch, yaw));
        self.look
    }

    /// Takes in the keys as they are, and gives them if they changed.
    pub(crate) fn keys(&mut self, input: &egui::InputState) -> Option<Moves> {
        let held = self.look.is_some();
        let down = |key| held && input.key_down(key);
        // each press switches
        let switched = |on: bool, key| on != (held && input.key_pressed(key));
        self.told(Moves {
            forward: down(Key::W),
            back: down(Key::S),
            left: down(Key::A),
            right: down(Key::D),
            jump: down(Key::Space),
            sneak: held && input.modifiers.shift,
            aux1: down(Key::E),
            fly: switched(self.moves.fly, Key::K),
            fast: switched(self.moves.fast, Key::J),
            noclip: switched(self.moves.noclip, Key::H),
        })
    }

    /// The buttons as they change, each change in turn so that a click
    /// within one frame is not lost: the left and the right one.
    pub(crate) fn buttons(&mut self, input: &egui::InputState) -> Vec<(bool, bool)> {
        let mut told = Vec::new();
        if self.look.is_none() {
            return told;
        }
        for event in &input.events {
            let egui::Event::PointerButton {
                button, pressed, ..
            } = event
            else {
                continue;
            };
            let mut buttons = self.buttons;
            match button {
                PointerButton::Primary => buttons.0 = *pressed,
                PointerButton::Secondary => buttons.1 = *pressed,
                _ => continue,
            }
            if std::mem::replace(&mut self.buttons, buttons) != buttons {
                told.push(buttons);
            }
        }
        told
    }

    /// The hotbar slot chosen with a number key or the wheel, which steps
    /// from `holding` around a hotbar of `size` slots.
    pub(crate) fn slot(
        &mut self,
        input: &egui::InputState,
        holding: u16,
        size: u16,
    ) -> Option<u16> {
        self.look?;
        let mut chosen = None;
        for event in &input.events {
            match event {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    ..
                } => {
                    if let Some(slot) = SLOTS.iter().position(|k| k == key) {
                        chosen = u16::try_from(slot).ok();
                    }
                }
                egui::Event::MouseWheel { delta, .. } if size > 0 && delta.y != 0.0 => {
                    let from = chosen.or(self.chosen).unwrap_or(holding) % size;
                    // toward oneself is the next one
                    let step = if delta.y < 0.0 { 1 } else { size - 1 };
                    chosen = Some((from + step) % size);
                }
                _ => {}
            }
        }
        if chosen.is_some() {
            self.chosen = chosen;
        }
        chosen
    }

    /// Whether the button that digs is held, which has objects passed over.
    pub(crate) fn digging(&self) -> bool {
        self.buttons.0
    }

    /// Lets go of the mouse buttons, and says whether any were held.
    pub(crate) fn let_go_of_buttons(&mut self) -> bool {
        std::mem::take(&mut self.buttons) != (false, false)
    }

    /// Lets the mouse and the keys go, keeping what is switched on.
    pub(crate) fn let_go(&mut self) -> Option<Moves> {
        self.look = None;
        self.told(Moves {
            fly: self.moves.fly,
            fast: self.moves.fast,
            noclip: self.moves.noclip,
            ..Moves::default()
        })
    }

    fn told(&mut self, moves: Moves) -> Option<Moves> {
        (std::mem::replace(&mut self.moves, moves) != moves).then_some(moves)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wheel_steps_around_the_hotbar() {
        let mut pilot = Pilot {
            look: Some((0.0, 0.0)),
            ..Pilot::default()
        };
        let mut wheel = |up: f32, holding| {
            let mut input = egui::InputState::default();
            input.events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: Vec2::new(0.0, up),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            });
            pilot.slot(&input, holding, 8)
        };
        assert_eq!(wheel(-1.0, 7), Some(0));
        // from the one chosen, though not yet seen taken in hand
        assert_eq!(wheel(-1.0, 7), Some(1));
        assert_eq!(wheel(1.0, 7), Some(0));
        assert_eq!(wheel(1.0, 7), Some(7));
    }
}
