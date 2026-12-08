//! The local player: where it is and what the server has told it about
//! itself.
//!
//! Positions here are in **nodes** (the wire uses units ten times larger,
//! `BS` in `constants.h`; the conversion happens at the edge). Ferris Luanti does
//! no physics: where the player is comes from the server's placements and
//! from whatever the program sets, and the server only checks that moves are
//! not faster than allowed (`Server::process_PlayerPos`, then
//! `checkMovementCheat`), putting the player back and telling it if they are.

use std::collections::BTreeSet;

use ferris_luanti_proto::message::Movement;
use ferris_luanti_proto::wire::V3f;

/// The default field of view: 72 degrees, in radians (Luanti's `fov`
/// setting default).
pub const DEFAULT_FOV: f32 = 72.0 * std::f32::consts::PI / 180.0;

/// The local player's state.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Player {
    position: Option<V3f>,
    speed: V3f,
    pitch: f32,
    yaw: f32,
    fov: f32,
    view_range: u8,
    hp: Option<u16>,
    breath: Option<u16>,
    privileges: BTreeSet<String>,
    wield_index: u16,
    hotbar_itemcount: u8,
    movement: Option<Movement>,
    on_ground: bool,
}

impl Player {
    pub(crate) fn new(view_range: u8) -> Self {
        Self {
            position: None,
            speed: V3f::default(),
            pitch: 0.0,
            yaw: 0.0,
            fov: DEFAULT_FOV,
            view_range,
            hp: None,
            breath: None,
            privileges: BTreeSet::new(),
            wield_index: 0,
            hotbar_itemcount: ferris_luanti_proto::message::HUD_HOTBAR_ITEMCOUNT_DEFAULT,
            movement: None,
            on_ground: false,
        }
    }

    /// Where the player is (its feet), in nodes, once the server has placed
    /// it. A node at integer coordinates is centered on them, so a player
    /// standing on the node at `y = 0` is at about `y = 0.5`.
    pub fn position(&self) -> Option<V3f> {
        self.position
    }

    /// The velocity, in nodes per second. Ferris Luanti does not simulate it, so
    /// this is 0 unless a program says otherwise.
    pub fn speed(&self) -> V3f {
        self.speed
    }

    /// Looking up or down, in degrees.
    pub fn pitch(&self) -> f32 {
        self.pitch
    }

    /// Looking around, in degrees.
    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    /// The field of view reported to the server, in radians.
    pub fn fov(&self) -> f32 {
        self.fov
    }

    /// How many blocks around the player the server is asked to send. See
    /// [`Config::view_range`](crate::session::Config::view_range).
    pub fn view_range(&self) -> u8 {
        self.view_range
    }

    /// Health points, once the server has sent them.
    pub fn hp(&self) -> Option<u16> {
        self.hp
    }

    /// Breath, once the server has sent it.
    pub fn breath(&self) -> Option<u16> {
        self.breath
    }

    /// The selected hotbar slot, counting from 0. It starts at 0, as in
    /// Luanti's client, and is sent with every interaction.
    pub fn wield_index(&self) -> u16 {
        self.wield_index
    }

    /// The server's movement physics (`TOCLIENT_MOVEMENT`), once sent.
    pub fn movement(&self) -> Option<&Movement> {
        self.movement.as_ref()
    }

    /// Whether the last [`Session::walk`](crate::session::Session::walk)
    /// ended standing on something. False until then: Ferris Luanti does not
    /// know where the ground is from the server's reports alone.
    pub fn on_ground(&self) -> bool {
        self.on_ground
    }

    /// The privileges the server has granted, once it has sent them.
    pub fn privileges(&self) -> &BTreeSet<String> {
        &self.privileges
    }

    /// Whether the player has a privilege (such as `shout` or `interact`).
    pub fn has_privilege(&self, name: &str) -> bool {
        self.privileges.contains(name)
    }

    pub(crate) fn set_position(&mut self, position: V3f) {
        self.position = Some(position);
    }

    pub(crate) fn add_position(&mut self, delta: V3f) {
        if let Some(p) = &mut self.position {
            p.x += delta.x;
            p.y += delta.y;
            p.z += delta.z;
        }
    }

    pub(crate) fn set_look(&mut self, pitch: f32, yaw: f32) {
        self.pitch = pitch;
        self.yaw = yaw;
    }

    pub(crate) fn set_view_range(&mut self, blocks: u8) {
        self.view_range = blocks;
    }

    /// How many slots the server says the hotbar has (8 until it says
    /// otherwise). The slots that exist are also limited by the size of the
    /// `main` list; see [`Session::hotbar_size`](crate::session::Session::hotbar_size).
    pub fn hotbar_itemcount(&self) -> u8 {
        self.hotbar_itemcount
    }

    pub(crate) fn set_hotbar_itemcount(&mut self, count: u8) {
        self.hotbar_itemcount = count;
    }

    pub(crate) fn set_wield_index(&mut self, slot: u16) {
        self.wield_index = slot;
    }

    pub(crate) fn set_movement(&mut self, movement: Movement) {
        self.movement = Some(movement);
    }

    pub(crate) fn set_on_ground(&mut self, on_ground: bool) {
        self.on_ground = on_ground;
    }

    pub(crate) fn set_speed(&mut self, speed: V3f) {
        self.speed = speed;
    }

    pub(crate) fn set_hp(&mut self, hp: u16) {
        self.hp = Some(hp);
    }

    pub(crate) fn set_breath(&mut self, breath: u16) {
        self.breath = Some(breath);
    }

    pub(crate) fn set_privileges(&mut self, privileges: BTreeSet<String>) {
        self.privileges = privileges;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_player_knows_nothing_yet() {
        let p = Player::new(4);
        assert_eq!(p.position(), None);
        assert_eq!((p.hp(), p.breath()), (None, None));
        assert!(p.privileges().is_empty() && !p.has_privilege("shout"));
        assert_eq!(p.view_range(), 4);
        // 72 degrees in the byte the server gets: 1.2566 * 80 = 100
        assert_eq!((p.fov() * 80.0) as u8, 100);
    }

    #[test]
    fn a_relative_move_needs_a_position_to_move_from() {
        let mut p = Player::new(0);
        p.add_position(V3f {
            x: 1.0,
            y: 1.0,
            z: 1.0,
        });
        assert_eq!(p.position(), None);
        p.set_position(V3f {
            x: 1.0,
            y: 2.0,
            z: 3.0,
        });
        p.add_position(V3f {
            x: 0.5,
            y: -1.0,
            z: 0.0,
        });
        assert_eq!(
            p.position(),
            Some(V3f {
                x: 1.5,
                y: 1.0,
                z: 3.0
            })
        );
    }
}
