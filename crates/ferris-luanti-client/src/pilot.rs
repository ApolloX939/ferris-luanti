//! Steering the bot from the window: the mouse turns its head and Luanti's
//! keys walk it.

use eframe::egui::{self, Key, Vec2};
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
}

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
