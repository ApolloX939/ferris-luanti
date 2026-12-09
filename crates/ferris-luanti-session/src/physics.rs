//! A small model of how a player walks: gravity, jumping, swimming,
//! climbing, sneaking and collision with solid nodes.
//!
//! Luanti's server does not simulate clients. It checks that a reported move
//! is no faster than the player's speed limits allows (`checkMovementCheat`
//! in `player_sao.cpp`, which budgets walking time) and otherwise believes
//! the position. A bot that walks therefore needs a model of its own so it
//! does not walk through walls or hang in the air; this is a simplified
//! version of the client's (`LocalPlayer::move`, `LocalPlayer::applyControl`,
//! `ClientEnvironment::step` and `collisionMoveSimple`), not a copy. What it
//! does and does not do:
//!
//! - Accelerates toward the walking speed (the server's
//!   `movement_acceleration_default` on the ground and `_air` in the air),
//!   falls with gravity, and jumps.
//! - Collides with nodes that are `walkable`, using their collision boxes:
//!   fixed, leveled, wallmounted and connected boxes, and every `facedir`
//!   orientation. Nodes in unloaded blocks and `ignore` count as solid, so a
//!   bot does not walk off the known map.
//! - Steps up ledges of up to 0.6 nodes, as the client does.
//! - Swims: in a node with `liquid_move_physics` it sinks slowly, rises when
//!   jumping and descends when sneaking, and nodes with `move_resistance`
//!   slow it down.
//! - Climbs nodes that are `climbable` (jump goes up, sneak goes down, no
//!   gravity).
//! - Sneaks: slower, and it does not walk off the edge of the node it stands
//!   on. The "sneak glitch" and "sneak ladder" tricks are not modeled.
//! - Collides with the objects it is given (see [`Solids::objects`]).
//! - Slippery nodes (the `slippery` group) change the speed slowly, bouncy
//!   ones (`bouncy`) throw it back up, and `disable_jump` and
//!   `disable_descend` do what they say.
//! - Fast movement, flying and noclip, when the player has the privilege
//!   and asks for them in [`WalkInput`]; and autojump.
//! - The client settings that change the controls (`aux1_descends`,
//!   `pitch_move`, `always_fly_fast`) and the physics override's sneak glitch
//!   (with its "sneak ladder").
//! - Does **not** model being attached to another object, which the
//!   session handles (it carries the player instead of walking it).
//!
//! The functions are pure and know nothing of the session.

use ferris_luanti_proto::content::{
    Aabb, ContentFeatures, DrawType, LiquidType, NodeBox, ParamType2,
};
use ferris_luanti_proto::map::Node;
use ferris_luanti_proto::wire::{V3f, V3s16};

/// Luanti's length unit: ten per node. The server's movement settings and
/// the client's physics are written in it; this module keeps nodes.
pub const BS: f32 = 10.0;

/// The size of the player's collision box, in nodes, relative to its feet
/// (`PlayerSAO` constructor).
pub const PLAYER_BOX: Aabb = Aabb {
    min: V3f {
        x: -0.3,
        y: 0.0,
        z: -0.3,
    },
    max: V3f {
        x: 0.3,
        y: 1.77,
        z: 0.3,
    },
};

/// How high a ledge the player steps up without jumping
/// (`PLAYER_DEFAULT_STEPHEIGHT`, nodes).
pub const STEP_HEIGHT: f32 = 0.6;

/// The client doubles the gravity setting: "the factor 2 for gravity is
/// arbitrary" (`ClientEnvironment::step`).
pub const GRAVITY_FACTOR: f32 = 2.0;

/// The fastest the player is allowed to fall, in nodes per second. A bound
/// to keep a long fall from tunnelling through a node; Luanti has no such
/// limit, so this is Ferris Luanti's own.
pub const TERMINAL_VELOCITY: f32 = 50.0;

/// The largest distance moved in one step of the collision search, so a
/// fast fall does not skip over a thin floor.
const MAX_STEP: f32 = 0.2;

/// A little space left between the player and what it touches, so floating
/// point error does not leave it inside a node.
const SKIN: f32 = 1e-4;

/// The node a position is in: Luanti's `floatToInt`, which rounds half up.
fn cell(c: f32) -> i32 {
    (c + 0.5).floor() as i32
}

fn node_at(x: f32, y: f32, z: f32) -> Option<V3s16> {
    Some(V3s16 {
        x: i16::try_from(cell(x)).ok()?,
        y: i16::try_from(cell(y)).ok()?,
        z: i16::try_from(cell(z)).ok()?,
    })
}

/// How a node hurts a player who is in it (the server applies both,
/// `PlayerSAO::step`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Hazard {
    /// Health lost each second with any part of the body in the node.
    pub damage_per_second: u32,
    /// With the head in the node, breath runs out, and then this much health
    /// is lost every two seconds.
    pub drowning: u8,
}

impl Hazard {
    /// Whether the node hurts at all.
    pub fn is_dangerous(self) -> bool {
        self.damage_per_second > 0 || self.drowning > 0
    }
}

/// How fast a landing may be, in nodes per second, before it hurts.
const FALL_TOLERANCE: f32 = 14.0;

/// A landing, or another stop of a fall, in the last [`step`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Impact {
    /// The change of the vertical speed, in nodes per second.
    pub speed: f32,
    /// The node that stopped the fall, or `None` for an object.
    pub node: Option<V3s16>,
}

/// The health a landing at `speed` takes (`ClientEnvironment::step`), given
/// the `fall_damage_add_percent` groups of the node landed on and of the
/// player. Luanti leaves the player's out when it lands on an object.
pub fn fall_damage(speed: f32, node_percent: i16, player_percent: i16) -> u16 {
    let factor = |percent: i16| 1.0 + f32::from(percent) / 100.0;
    let factor = factor(node_percent) * factor(player_percent);
    let over = factor * speed - FALL_TOLERANCE;
    if factor > 0.0 && over > 0.0 {
        // the cast saturates
        (over + 0.5) as u16
    } else {
        0
    }
}

/// What a node does to a body in it or on it (the parts of
/// `ContentFeatures` that `LocalPlayer::move` reads).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Medium {
    /// `liquid_move_physics`: swim in it.
    pub liquid_move_physics: bool,
    /// `move_resistance`: how much it slows movement (0 to 255).
    pub move_resistance: u8,
    /// `climbable`.
    pub climbable: bool,
    /// The `slippery` group: standing on it, speed changes more slowly.
    pub slippery: i16,
    /// The `bouncy` group: the percentage of a fall's speed that is kept
    /// going up again. Negative means a bounce a jump cannot add to.
    pub bouncy: i16,
    /// The `disable_jump` group, on the node stood on or the one above it.
    pub disable_jump: bool,
    /// The `disable_descend` group: no sinking or climbing down.
    pub disable_descend: bool,
    /// How it hurts.
    pub hazard: Hazard,
    /// The `fall_damage_add_percent` group: how much harder or softer a
    /// landing on it is.
    pub fall_damage_add_percent: i16,
}

impl Medium {
    /// The medium of a node definition.
    pub fn of(features: &ContentFeatures) -> Self {
        let group = |name: &str| features.groups.get(name).copied().unwrap_or(0);
        Self {
            hazard: Hazard {
                damage_per_second: features.damage_per_second,
                drowning: features.drowning,
            },
            liquid_move_physics: features.liquid_move_physics,
            move_resistance: features.move_resistance,
            climbable: features.climbable,
            slippery: group("slippery"),
            bouncy: group("bouncy"),
            fall_damage_add_percent: group("fall_damage_add_percent"),
            disable_jump: group("disable_jump") != 0,
            disable_descend: group("disable_descend") != 0,
        }
    }
}

/// The player's body: where it is and how fast it moves, in nodes and nodes
/// per second.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Body {
    /// Feet position.
    pub position: V3f,
    /// Velocity.
    pub velocity: V3f,
    /// Whether the last step ended on something solid below.
    pub on_ground: bool,
    /// What the last step found about the surroundings; carry it from one
    /// call of [`step`] to the next.
    pub state: BodyState,
}

/// What the body knows about its surroundings between steps. It starts out
/// as the default (not in a liquid, not climbing, not sneaking).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BodyState {
    /// In a liquid, with the hysteresis the client uses: the threshold to
    /// leave is higher than the one to enter (`LocalPlayer::in_liquid`).
    pub in_liquid: bool,
    /// In a liquid by the node at the feet (`in_liquid_stable`).
    pub in_liquid_stable: bool,
    /// Touching a climbable node.
    pub is_climbing: bool,
    /// The `move_resistance` of the node it is in.
    pub move_resistance: u8,
    /// The node it keeps standing on while sneaking.
    pub sneak_node: Option<SneakNode>,
    /// A "sneak ladder" was found beside the sneak node (only with the
    /// sneak glitch).
    pub sneak_ladder: bool,
    /// The node it last landed on.
    pub standing_node: Option<V3s16>,
    /// Whether it could jump (or bounce) as the last step ended.
    pub can_jump: bool,
    /// The last step found a `disable_jump` node under it.
    pub disable_jump: bool,
    /// The last step found a `disable_descend` node under it.
    pub disable_descend: bool,
    /// The hardest stop of a fall in the last step, if there was one.
    pub impact: Option<Impact>,
    /// Jumping because walking into something that a jump would clear
    /// (autojump), for this many more seconds.
    pub autojump_time: f32,
}

/// The node a sneaking body will not walk off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SneakNode {
    /// Its position.
    pub pos: V3s16,
    /// The box around its collision boxes, relative to the node's center.
    pub top: Aabb,
}

/// The physics settings, from the server's `TOCLIENT_MOVEMENT` and the
/// player's physics override (in nodes, and nodes per second).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    /// Walking speed.
    pub walk_speed: f32,
    /// Sneaking speed.
    pub crouch_speed: f32,
    /// Climbing speed.
    pub climb_speed: f32,
    /// Speed when moving fast (`movement_speed_fast`).
    pub fast_speed: f32,
    /// Upward speed of a jump.
    pub jump_speed: f32,
    /// Downward acceleration (already including [`GRAVITY_FACTOR`]).
    pub gravity: f32,
    /// Downward acceleration when in a liquid (twice `movement_liquid_sink`).
    pub liquid_gravity: f32,
    /// How fast the speed follows the wanted one on the ground, in nodes
    /// per second squared.
    pub acceleration_default: f32,
    /// The same in the air.
    pub acceleration_air: f32,
    /// The same when moving fast.
    pub acceleration_fast: f32,
    /// The physics override's `speed`: it scales the wanted speeds and the
    /// accelerations.
    pub speed_factor: f32,
    /// `movement_liquid_fluidity` in `BS` units, where a bigger number lets
    /// the player move through liquids more easily.
    pub fluidity: f32,
    /// `movement_liquid_fluidity_smooth` in `BS` units.
    pub fluidity_smooth: f32,
    /// Whether sneaking works (the physics override's `sneak`).
    pub sneak: bool,
    /// The physics override's `sneak_glitch`: a sneaking body may climb up
    /// onto a ledge it hangs over, and a sneak ladder is possible.
    pub sneak_glitch: bool,
    /// The player has the `fly` privilege, so [`WalkInput::free_move`] works.
    pub fly_allowed: bool,
    /// The player has the `fast` privilege, so [`WalkInput::fast_move`] works.
    pub fast_allowed: bool,
    /// The player has the `noclip` privilege, so [`WalkInput::noclip`] works.
    pub noclip_allowed: bool,
    /// The collision box.
    pub collision_box: Aabb,
    /// How high a ledge can be stepped up.
    pub step_height: f32,
}

impl Default for Params {
    /// Luanti's default settings (`defaultsettings.cpp`), for before the
    /// server has sent its own: `movement_speed_walk` 4, `_crouch` 1.35,
    /// `_climb` 3, `_fast` 20, `_jump` 6.5, `movement_acceleration_default` 3,
    /// `_air` 2, `_fast` 10,
    /// `movement_liquid_fluidity` 1, `_smooth` 0.5, `_sink` 10 and
    /// `movement_gravity` 9.81. The accelerations are ten times as big in
    /// nodes per second squared (`Client::handleCommand_Movement` multiplies
    /// by `BS`, and `applyControl` again).
    fn default() -> Self {
        Self {
            walk_speed: 4.0,
            crouch_speed: 1.35,
            climb_speed: 3.0,
            fast_speed: 20.0,
            jump_speed: 6.5,
            gravity: 9.81 * GRAVITY_FACTOR,
            liquid_gravity: 10.0 * GRAVITY_FACTOR,
            acceleration_default: 3.0 * BS,
            acceleration_air: 2.0 * BS,
            acceleration_fast: 10.0 * BS,
            speed_factor: 1.0,
            fluidity: BS,
            fluidity_smooth: 0.5 * BS,
            sneak: true,
            sneak_glitch: false,
            fly_allowed: false,
            fast_allowed: false,
            noclip_allowed: false,
            collision_box: PLAYER_BOX,
            step_height: STEP_HEIGHT,
        }
    }
}

/// What the player is trying to do for a step.
///
/// Besides what the player does it holds the client settings that change
/// the controls (`fast_move`, `free_move`, `noclip`, `autojump`,
/// `aux1_descends`, `pitch_move` and `always_fly_fast`), which are the
/// client's own and not sent to the server. The default is Luanti's: all off
/// but `always_fly_fast`.
///
/// More settings may be added, so outside this crate the struct is made with
/// [`WalkInput::new`] or [`WalkInput::toward`] and the `with_` methods, or
/// from [`WalkInput::default`] by assigning to its fields:
///
/// ```
/// use ferris_luanti_session::physics::WalkInput;
///
/// // walking east, sneaking, with autojump on
/// let input = WalkInput::new(270.0, 1.0).with_sneak(true).with_autojump(true);
/// assert!(input.sneak && input.autojump && input.always_fly_fast);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default, deny_unknown_fields))]
pub struct WalkInput {
    /// The direction to walk, in degrees as Luanti measures yaw: 0 is
    /// toward +z and 90 toward -x.
    pub heading: f32,
    /// How fast, from 0 (stand still) to 1 (walking speed).
    pub speed: f32,
    /// Whether to jump, if standing on something. In a liquid or on a
    /// climbable node it goes up instead.
    pub jump: bool,
    /// Whether to sneak: walk slowly without falling off edges. In a liquid
    /// or on a climbable node (without jumping) it goes down instead.
    pub sneak: bool,
    /// Whether the "fast" key (aux1) is held. With `fast_move` it makes
    /// walking, swimming and climbing fast.
    pub aux1: bool,
    /// Whether fast movement is on (the client's `fast_move` setting), if
    /// the player has the `fast` privilege ([`Params::fast_allowed`]).
    pub fast_move: bool,
    /// Whether flying is on (the client's `free_move` setting), if the
    /// player has the `fly` privilege ([`Params::fly_allowed`]): no
    /// gravity, jump goes up and sneak goes down. Together with
    /// `fast_move` it is fast, as `always_fly_fast` is on by default.
    pub free_move: bool,
    /// Whether noclip is on (the client's `noclip` setting), when flying
    /// and the player has the `noclip` privilege
    /// ([`Params::noclip_allowed`]): nothing is collided with.
    pub noclip: bool,
    /// Whether to jump by itself when walking into something a jump
    /// clears (the client's `autojump` setting).
    pub autojump: bool,
    /// The `aux1_descends` setting: the fast key (`aux1`) goes down when
    /// flying, swimming and climbing instead of making them fast, and
    /// sneak no longer does. Fast flying is then on whenever `fast_move`
    /// is.
    pub aux1_descends: bool,
    /// The `always_fly_fast` setting (on by default): flying with
    /// `fast_move` is fast without holding `aux1`.
    pub always_fly_fast: bool,
    /// The `pitch_move` setting: when flying or swimming, walking forward
    /// goes where the player looks, up or down ([`pitch`](Self::pitch)),
    /// and swimming that way does not sink.
    pub pitch_move: bool,
    /// How far down the player looks, in degrees (Luanti's pitch: positive is
    /// down, negative up). Only used with `pitch_move`, which takes the
    /// player to be walking the way it looks.
    pub pitch: f32,
}

impl Default for WalkInput {
    fn default() -> Self {
        Self {
            heading: 0.0,
            speed: 0.0,
            jump: false,
            sneak: false,
            aux1: false,
            fast_move: false,
            free_move: false,
            noclip: false,
            autojump: false,
            aux1_descends: false,
            always_fly_fast: true,
            pitch_move: false,
            pitch: 0.0,
        }
    }
}

impl WalkInput {
    /// Walking in a direction (degrees: 0 is +z, 90 is -x) at a speed from 0
    /// to 1, with nothing else asked for.
    pub fn new(heading: f32, speed: f32) -> Self {
        Self {
            heading,
            speed,
            ..Self::default()
        }
    }

    /// Sets [`jump`](Self::jump).
    pub fn with_jump(mut self, on: bool) -> Self {
        self.jump = on;
        self
    }

    /// Sets [`sneak`](Self::sneak).
    pub fn with_sneak(mut self, on: bool) -> Self {
        self.sneak = on;
        self
    }

    /// Sets [`aux1`](Self::aux1).
    pub fn with_aux1(mut self, on: bool) -> Self {
        self.aux1 = on;
        self
    }

    /// Sets [`fast_move`](Self::fast_move).
    pub fn with_fast_move(mut self, on: bool) -> Self {
        self.fast_move = on;
        self
    }

    /// Sets [`free_move`](Self::free_move).
    pub fn with_free_move(mut self, on: bool) -> Self {
        self.free_move = on;
        self
    }

    /// Sets [`noclip`](Self::noclip).
    pub fn with_noclip(mut self, on: bool) -> Self {
        self.noclip = on;
        self
    }

    /// Sets [`autojump`](Self::autojump).
    pub fn with_autojump(mut self, on: bool) -> Self {
        self.autojump = on;
        self
    }

    /// Sets [`aux1_descends`](Self::aux1_descends).
    pub fn with_aux1_descends(mut self, on: bool) -> Self {
        self.aux1_descends = on;
        self
    }

    /// Sets [`always_fly_fast`](Self::always_fly_fast).
    pub fn with_always_fly_fast(mut self, on: bool) -> Self {
        self.always_fly_fast = on;
        self
    }

    /// Sets [`pitch_move`](Self::pitch_move).
    pub fn with_pitch_move(mut self, on: bool) -> Self {
        self.pitch_move = on;
        self
    }

    /// Sets [`pitch`](Self::pitch).
    pub fn with_pitch(mut self, degrees: f32) -> Self {
        self.pitch = degrees;
        self
    }

    /// Walking at full speed from `from` toward `to` (ignoring height);
    /// standing still if they are above each other.
    pub fn toward(from: V3f, to: V3f) -> Self {
        let (dx, dz) = (to.x - from.x, to.z - from.z);
        if dx.hypot(dz) < 1e-3 {
            return Self::default();
        }
        // yaw 0 faces +z and 90 faces -x
        Self {
            heading: (-dx).atan2(dz).to_degrees().rem_euclid(360.0),
            speed: 1.0,
            ..Self::default()
        }
    }

    /// The unit direction vector of the heading (x, z).
    fn direction(&self) -> (f32, f32) {
        let a = self.heading.to_radians();
        (-a.sin(), a.cos())
    }
}

/// The face bits of `getNeighbors`: which sides of a connected node box have
/// something to connect to.
pub mod face {
    /// The node above (+y).
    pub const TOP: u8 = 1;
    /// The node below (-y).
    pub const BOTTOM: u8 = 2;
    /// The node in front (-z).
    pub const FRONT: u8 = 4;
    /// The node to the left (-x).
    pub const LEFT: u8 = 8;
    /// The node behind (+z).
    pub const BACK: u8 = 16;
    /// The node to the right (+x).
    pub const RIGHT: u8 = 32;

    /// Each face with the offset of the neighbor it looks at.
    pub const NEIGHBORS: [(u8, (i16, i16, i16)); 6] = [
        (TOP, (0, 1, 0)),
        (BOTTOM, (0, -1, 0)),
        (FRONT, (0, 0, -1)),
        (LEFT, (-1, 0, 0)),
        (BACK, (0, 0, 1)),
        (RIGHT, (1, 0, 0)),
    ];
}

fn is_connected_nodebox(features: &ContentFeatures) -> bool {
    features.draw_type == DrawType::Nodebox && matches!(features.node_box, NodeBox::Connected(_))
}

/// Whether a node has boxes that depend on its neighbors, so its collision
/// boxes need [`connected_neighbors`] (`MapNode::getNeighbors`).
pub fn needs_neighbors(features: &ContentFeatures) -> bool {
    is_connected_nodebox(features)
}

/// Whether a connected node box (`from`, a node with content id `from_id`)
/// connects to the neighbor `to` on one `face`
/// (`NodeDefManager::nodeboxConnects`).
fn connects(
    from: &ContentFeatures,
    from_id: u16,
    to: Node,
    to_features: &ContentFeatures,
    face: u8,
) -> bool {
    if !is_connected_nodebox(from) || !from.connects_to_ids.contains(&to.content) {
        return false;
    }
    if is_connected_nodebox(to_features) {
        // "ignores actually looking if back connection exists"
        return to_features.connects_to_ids.contains(&from_id);
    }
    let sides = to_features.connect_sides;
    if sides == 0 {
        // a regular node: connect no matter what
        return true;
    }
    let turns = matches!(
        to_features.param_type_2,
        ParamType2::Facedir
            | ParamType2::ColoredFacedir
            | ParamType2::FourDir
            | ParamType2::ColoredFourDir
    );
    if turns && face >= face::FRONT {
        // the sides the node declares are for facedir 0: turn them with it
        // (arbitrary facedir axes are not looked at, as in Luanti)
        let table: [u8; 4] = match face {
            face::FRONT => [4, 32, 16, 8],
            face::LEFT => [8, 4, 32, 16],
            face::BACK => [16, 8, 4, 32],
            _ => [32, 16, 8, 4],
        };
        return sides & table[usize::from(to.param2 & 3)] != 0;
    }
    sides & face != 0
}

/// Which sides of a node with a connected node box have something to
/// connect to (`MapNode::getNeighbors`). `neighbor` gives the node and
/// definition at an offset from this one, or `None` where there is nothing
/// known. Zero for any other node.
pub fn connected_neighbors(
    features: &ContentFeatures,
    node: Node,
    mut neighbor: impl FnMut(V3s16) -> Option<(Node, ContentFeatures)>,
) -> u8 {
    if !is_connected_nodebox(features) {
        return 0;
    }
    let mut mask = 0;
    for (bit, (x, y, z)) in face::NEIGHBORS {
        if let Some((n, f)) = neighbor(V3s16 { x, y, z })
            && connects(features, node.content, n, &f, bit)
        {
            mask |= bit;
        }
    }
    mask
}

/// `MapNode::getLevel`: how full a leveled or liquid node is, of 64 for a
/// leveled one.
fn node_level(features: &ContentFeatures, node: Node) -> u8 {
    // LIQUID_LEVEL_MASK, LIQUID_LEVEL_SOURCE and LEVELED_MASK in mapnode.h
    if features.liquid_type == LiquidType::Source {
        return 8;
    }
    if features.param_type_2 == ParamType2::FlowingLiquid
        || features.liquid_type == LiquidType::Flowing
    {
        return node.param2 & 0x07;
    }
    if features.param_type_2 == ParamType2::Leveled {
        let level = node.param2 & 0x7f;
        if level != 0 {
            return level;
        }
    }
    features.leveled.min(features.leveled_max)
}

/// `wallmounted_to_facedir` in `directiontables.cpp`.
const WALLMOUNTED_TO_FACEDIR: [u8; 8] = [20, 0, 17, 15, 8, 6, 21, 1];

/// `MapNode::getFaceDir` with wallmounted nodes allowed.
fn face_dir(features: &ContentFeatures, node: Node) -> u8 {
    match features.param_type_2 {
        ParamType2::Facedir | ParamType2::ColoredFacedir => (node.param2 & 0x1f) % 24,
        ParamType2::FourDir | ParamType2::ColoredFourDir => node.param2 & 3,
        ParamType2::Wallmounted | ParamType2::ColoredWallmounted => {
            WALLMOUNTED_TO_FACEDIR[usize::from(node.param2 & 7)]
        }
        _ => 0,
    }
}

/// `MapNode::getWallMounted`: 0 to 7, which wall it is on.
fn wall_mounted(features: &ContentFeatures, node: Node) -> u8 {
    match features.param_type_2 {
        ParamType2::Wallmounted | ParamType2::ColoredWallmounted => node.param2 & 7,
        _ if matches!(
            features.draw_type,
            DrawType::Signlike
                | DrawType::Torchlike
                | DrawType::Plantlike
                | DrawType::PlantlikeRooted
        ) =>
        {
            1
        }
        _ => 0,
    }
}

/// Which plane a rotation turns in.
#[derive(Clone, Copy)]
enum Plane {
    Xz,
    Xy,
    Yz,
}

/// Irrlicht's `rotateXZBy`, `rotateXYBy` and `rotateYZBy`, for multiples of
/// 90 degrees (`vector3d.h`): `(a, b)` goes to `(a cos - b sin, a sin + b cos)`.
/// Note that these turn the other way round to what the names suggest for
/// `rotateXZBy`, which is why facedir 1 is a turn of -90.
fn rotate(v: V3f, plane: Plane, degrees: i32) -> V3f {
    let (cs, sn) = match degrees.rem_euclid(360) {
        0 => (1.0, 0.0),
        90 => (0.0, 1.0),
        180 => (-1.0, 0.0),
        _ => (0.0, -1.0), // 270, which is -90
    };
    let turn = |a: f32, b: f32| (a * cs - b * sn, a * sn + b * cs);
    match plane {
        Plane::Xz => {
            let (x, z) = turn(v.x, v.z);
            V3f { x, y: v.y, z }
        }
        Plane::Xy => {
            let (x, y) = turn(v.x, v.y);
            V3f { x, y, z: v.z }
        }
        Plane::Yz => {
            let (y, z) = turn(v.y, v.z);
            V3f { x: v.x, y, z }
        }
    }
}

/// Turns both corners and puts the smaller one first (`aabb3f::repair`).
fn turned(b: Aabb, plane: Plane, degrees: i32) -> Aabb {
    let (p, q) = (rotate(b.min, plane, degrees), rotate(b.max, plane, degrees));
    Aabb {
        min: V3f {
            x: p.x.min(q.x),
            y: p.y.min(q.y),
            z: p.z.min(q.z),
        },
        max: V3f {
            x: p.x.max(q.x),
            y: p.y.max(q.y),
            z: p.z.max(q.z),
        },
    }
}

/// The collision boxes of a node, relative to the node's center, in nodes
/// (`transformNodeBox` in `mapnode.cpp`).
///
/// `neighbors` is what [`connected_neighbors`] found, for connected boxes
/// (give 0 for other nodes). A definition that is not `walkable` has no
/// boxes.
pub fn collision_boxes(features: &ContentFeatures, node: Node, neighbors: u8) -> Vec<Aabb> {
    if !features.walkable {
        return Vec::new();
    }
    // Without fixed boxes of its own a node collides as it is drawn
    // (`MapNode::getCollisionBoxes`)
    let own = match &features.collision_box {
        NodeBox::Fixed(boxes) | NodeBox::Leveled(boxes) => !boxes.is_empty(),
        NodeBox::Connected(c) => !c.fixed.is_empty(),
        NodeBox::Regular | NodeBox::WallMounted { .. } => false,
    };
    let shape = if own {
        &features.collision_box
    } else {
        &features.node_box
    };
    match shape {
        NodeBox::Regular => vec![FULL_NODE],
        NodeBox::Fixed(boxes) | NodeBox::Leveled(boxes) => {
            let leveled = matches!(shape, NodeBox::Leveled(_));
            let dir = face_dir(features, node);
            let (axis, turns) = (dir >> 2, i32::from(dir & 3));
            boxes
                .iter()
                .map(|&b| {
                    let mut b = b;
                    if leveled {
                        b.max.y = -0.5 + f32::from(node_level(features, node)) / 64.0;
                    }
                    b = match turns {
                        1 => turned(b, Plane::Xz, -90),
                        2 => turned(b, Plane::Xz, 180),
                        3 => turned(b, Plane::Xz, 90),
                        _ => turned(b, Plane::Xz, 0),
                    };
                    match axis {
                        1 => turned(b, Plane::Yz, 90),
                        2 => turned(b, Plane::Yz, -90),
                        3 => turned(b, Plane::Xy, -90),
                        4 => turned(b, Plane::Xy, 90),
                        5 => turned(b, Plane::Xy, -180),
                        _ => b,
                    }
                })
                .collect()
        }
        NodeBox::WallMounted { top, bottom, side } => {
            let wall = wall_mounted(features, node);
            vec![match wall {
                0 => *top,
                6 => turned(*top, Plane::Xz, 90),
                1 => *bottom,
                7 => turned(*bottom, Plane::Xz, -90),
                2 => turned(*side, Plane::Xz, 180),
                3 => turned(*side, Plane::Xz, 0),
                4 => turned(*side, Plane::Xz, -90),
                _ => turned(*side, Plane::Xz, 90),
            }]
        }
        NodeBox::Connected(c) => {
            let pick = |bit: u8, connected: &[Aabb], disconnected: &[Aabb]| {
                if neighbors & bit != 0 {
                    connected.to_vec()
                } else {
                    disconnected.to_vec()
                }
            };
            let mut out = c.fixed.clone();
            out.extend(pick(face::TOP, &c.connect_top, &c.disconnected_top));
            out.extend(pick(
                face::BOTTOM,
                &c.connect_bottom,
                &c.disconnected_bottom,
            ));
            out.extend(pick(face::FRONT, &c.connect_front, &c.disconnected_front));
            out.extend(pick(face::LEFT, &c.connect_left, &c.disconnected_left));
            out.extend(pick(face::BACK, &c.connect_back, &c.disconnected_back));
            out.extend(pick(face::RIGHT, &c.connect_right, &c.disconnected_right));
            if neighbors == 0 {
                out.extend(c.disconnected.iter().copied());
            }
            if neighbors < 4 {
                out.extend(c.disconnected_sides.iter().copied());
            }
            out
        }
    }
}

/// A full cube, the shape of most nodes and of everything not known.
pub const FULL_NODE: Aabb = Aabb {
    min: V3f {
        x: -0.5,
        y: -0.5,
        z: -0.5,
    },
    max: V3f {
        x: 0.5,
        y: 0.5,
        z: 0.5,
    },
};

/// What [`step`] asks to know about the world.
pub trait Solids {
    /// Pushes the collision boxes of the node at `pos` (relative to its
    /// center) onto `out`. Unknown or unloaded nodes should give a full
    /// cube.
    fn boxes(&mut self, pos: V3s16, out: &mut Vec<Aabb>);

    /// What the node at `pos` does to a body in it, or `None` if it is not
    /// known (an unloaded block). The default knows of no liquids or
    /// ladders.
    fn medium(&mut self, _pos: V3s16) -> Option<Medium> {
        None
    }

    /// The collision boxes of the objects near the body (other players and
    /// mobs that are `physical` and collide with objects), in world
    /// coordinates and nodes.
    fn objects(&self) -> &[Aabb] {
        &[]
    }
}

impl<F: FnMut(V3s16, &mut Vec<Aabb>)> Solids for F {
    fn boxes(&mut self, pos: V3s16, out: &mut Vec<Aabb>) {
        self(pos, out)
    }
}

/// Advances the body by `dt` seconds (at most 0.25; more is cut) with the
/// given intent.
pub fn step(body: &mut Body, input: WalkInput, params: &Params, dt: f32, world: &mut impl Solids) {
    let dt = if dt.is_finite() {
        dt.clamp(0.0, 0.25)
    } else {
        0.0
    };
    // sub-steps, so no move is longer than MAX_STEP
    let speed = (params
        .walk_speed
        .max(params.climb_speed)
        .max(params.fast_speed)
        * params.speed_factor)
        .max(params.jump_speed)
        .max(TERMINAL_VELOCITY);
    let steps = ((speed * dt / MAX_STEP).ceil() as usize).clamp(1, 64);
    let sub = dt / steps as f32;
    body.state.impact = None;
    for _ in 0..steps {
        sub_step(body, input, params, sub, world);
    }
}

/// `LocalPlayer::move`'s first part: whether the body is in a liquid or
/// climbing, from where it was.
fn update_medium(body: &mut Body, free_move: bool, world: &mut impl Solids) {
    let p = body.position;
    let medium_at = |dy: f32, world: &mut dyn FnMut(V3s16) -> Option<Medium>| {
        node_at(p.x, p.y + dy, p.z).and_then(world)
    };
    let mut lookup = |pos: V3s16| world.medium(pos);
    let st = &mut body.state;
    // going in is decided higher up than coming out
    let probe = if st.in_liquid { 0.1 } else { 0.5 };
    match medium_at(probe, &mut lookup) {
        Some(m) => {
            st.in_liquid = m.liquid_move_physics;
            st.move_resistance = m.move_resistance;
        }
        None => st.in_liquid = false,
    }
    st.in_liquid_stable = medium_at(0.0, &mut lookup).is_some_and(|m| m.liquid_move_physics);
    let (a, b) = (medium_at(0.5, &mut lookup), medium_at(-0.2, &mut lookup));
    st.is_climbing = match (a, b) {
        (Some(a), Some(b)) => (a.climbable || b.climbable) && !free_move,
        _ => false,
    };
}

/// The strongest bounce of a `bouncy` group, as a percentage, of the node
/// at `pos`, and its sign kept.
fn bouncy_of(world: &mut impl Solids, pos: Option<V3s16>) -> i16 {
    pos.and_then(|p| world.medium(p)).map_or(0, |m| m.bouncy)
}

fn sub_step(body: &mut Body, input: WalkInput, params: &Params, dt: f32, world: &mut impl Solids) {
    let state = body.state;
    let free_move = input.free_move && params.fly_allowed;
    let fast_move = input.fast_move && params.fast_allowed;
    let noclip = free_move && input.noclip && params.noclip_allowed;
    let in_liquid_any = state.in_liquid || state.in_liquid_stable;
    let climbing = state.is_climbing;
    let factor = params.speed_factor;
    let fast = params.fast_speed;

    // autojump presses the jump key for a short while
    let mut autojump_time = state.autojump_time;
    let autojumping = autojump_time > 0.0;
    if autojumping {
        autojump_time -= dt;
    }
    let jump = input.jump || autojumping;
    let can_jump = (state.can_jump || (body.on_ground && !climbing && !state.disable_jump))
        && params.jump_speed != 0.0;

    // what the controls ask for (`LocalPlayer::applyControl`)
    let (aux1, aux1_descends, always_fly_fast) =
        (input.aux1, input.aux1_descends, input.always_fly_fast);
    let fast_climb = fast_move && aux1 && !aux1_descends;
    let mut superspeed = always_fly_fast && free_move && fast_move;
    let mut swimming_vertical = false;
    let mut speed_v = 0.0;
    if aux1_descends {
        // the fast key goes down
        if free_move && fast_move {
            superspeed = true;
        }
        if aux1 {
            if free_move {
                speed_v = -if fast_move { fast } else { params.walk_speed };
            } else if in_liquid_any && !state.disable_descend {
                speed_v = -params.walk_speed;
                swimming_vertical = true;
            } else if climbing && !state.disable_descend {
                speed_v = -params.climb_speed;
            } else if fast_move {
                superspeed = true;
            }
        }
    } else {
        if aux1 && !climbing && fast_move {
            superspeed = true;
        }
        // sneak goes down, if the jump key is not held
        if input.sneak && !jump {
            if free_move {
                speed_v = -if fast_move && (aux1 || always_fly_fast) {
                    fast
                } else {
                    params.walk_speed
                };
            } else if in_liquid_any && !state.disable_descend {
                speed_v = -if fast_climb { fast } else { params.walk_speed };
                swimming_vertical = true;
            } else if climbing && !state.disable_descend {
                speed_v = -if fast_climb { fast } else { params.climb_speed };
            }
        }
    }
    if jump {
        if free_move {
            if !input.sneak {
                let quick = if aux1_descends || always_fly_fast {
                    fast_move
                } else {
                    fast_move && aux1
                };
                speed_v = if quick { fast } else { params.walk_speed };
            }
        } else if can_jump {
            // "speedJ.Y >= -0.5f * BS" in BS units
            if body.velocity.y >= -0.5 {
                body.velocity.y = params.jump_speed;
            }
        } else if state.in_liquid && !state.disable_jump && !input.sneak {
            speed_v = if fast_climb { fast } else { params.walk_speed };
            swimming_vertical = true;
        } else if climbing && !state.disable_jump && !input.sneak {
            speed_v = if fast_climb { fast } else { params.climb_speed };
        }
    }
    // a heading or speed that is not a number means standing still
    let (dx, dz, along) = if input.heading.is_finite() && input.speed.is_finite() {
        let (dx, dz) = input.direction();
        let top = if superspeed || (climbing && fast_climb) || (in_liquid_any && fast_climb) {
            fast
        } else if input.sneak && !free_move && !in_liquid_any {
            params.crouch_speed
        } else {
            params.walk_speed
        };
        (dx, dz, input.speed.clamp(0.0, 1.0) * top)
    } else {
        (0.0, 0.0, 0.0)
    };
    // how fast the speed may change this step
    let (inc_h, inc_v) = if (!body.on_ground && !free_move && !climbing && !state.in_liquid)
        || (!free_move && can_jump && jump)
    {
        let fast_air = superspeed || (fast_move && input.aux1);
        (
            if fast_air {
                params.acceleration_fast
            } else {
                params.acceleration_air
            } * dt,
            0.0,
        )
    } else if superspeed || (climbing && fast_climb) || (in_liquid_any && fast_climb) {
        let inc = params.acceleration_fast * dt;
        (inc, inc)
    } else {
        let inc = params.acceleration_default * dt;
        (inc, inc)
    };
    // slippery ground: the speed changes slowly (`LocalPlayer::getSlipFactor`)
    let slip = if !free_move && !in_liquid_any {
        let node = state.sneak_node.map(|n| n.pos).or(state.standing_node);
        let slippery = node
            .and_then(|p| world.medium(p))
            .map_or(0, |m| i32::from(m.slippery));
        if slippery >= 1 {
            let level = if dx * along == 0.0 && dz * along == 0.0 {
                slippery * 2
            } else {
                slippery
            };
            (1.0 / (level as f32 + 1.0)).clamp(0.001, 1.0)
        } else {
            1.0
        }
    } else {
        1.0
    };
    let (inc_h, inc_v) = (inc_h * factor * slip, inc_v * factor);
    // looking up or down steers the speed when flying or swimming; swimming
    // that way does not sink
    let pitch_move = (free_move || state.in_liquid) && input.pitch_move && input.pitch.is_finite();
    let swimming_pitch = pitch_move && state.in_liquid && along.hypot(speed_v) > 0.01;
    // `LocalPlayer::accelerate`, in a frame where "forward" is the heading
    // and, with `pitch_move`, tilted by the pitch about the sideways axis
    let (fx, fz) = if input.heading.is_finite() {
        input.direction()
    } else {
        (0.0, 1.0)
    };
    let (sx, sz) = (-fz, fx);
    let pitch = if pitch_move {
        input.pitch.to_radians()
    } else {
        0.0
    };
    let (cp, sp) = (pitch.cos(), pitch.sin());
    let v = body.velocity;
    let (fwd, side, up) = (v.x * fx + v.z * fz, v.x * sx + v.z * sz, v.y);
    // into the tilted frame (`rotateYZBy(-pitch)`)
    let (up_t, fwd_t) = (up * cp + fwd * sp, -up * sp + fwd * cp);
    let want_h = (along * factor - fwd_t).hypot(side);
    let (d_fwd, d_side) = if inc_h > 0.0 && want_h > 0.0 {
        let k = if want_h > inc_h { inc_h / want_h } else { 1.0 };
        ((along * factor - fwd_t) * k, -side * k)
    } else {
        (0.0, 0.0)
    };
    let d_up = if inc_v > 0.0 {
        (speed_v * factor - up_t).clamp(-inc_v, inc_v)
    } else {
        0.0
    };
    // and back (`rotateYZBy(pitch)`)
    let (d_up_w, d_fwd_w) = (d_up * cp - d_fwd * sp, d_up * sp + d_fwd * cp);
    body.velocity.x += d_fwd_w * fx + d_side * sx;
    body.velocity.z += d_fwd_w * fz + d_side * sz;
    body.velocity.y += d_up_w;

    // gravity, and liquids pulling the speed down (`ClientEnvironment::step`)
    let mut gravity = 0.0;
    if !free_move {
        gravity = if !climbing && !state.in_liquid {
            params.gravity
        } else if !climbing && !swimming_vertical && !swimming_pitch {
            params.liquid_gravity
        } else {
            0.0
        };
        if state.move_resistance > 0 {
            const RESISTANCE_FACTOR: f32 = 0.3;
            let fluidity = params.fluidity.max(0.001);
            let smooth = params.fluidity_smooth.max(0.0);
            let v = [
                body.velocity.x * BS,
                body.velocity.y * BS,
                body.velocity.z * BS,
            ];
            let wanted = v.map(|c| {
                if in_liquid_any {
                    -c / fluidity
                } else {
                    -c / BS
                }
            });
            let len =
                (wanted[0] * wanted[0] + wanted[1] * wanted[1] + wanted[2] * wanted[2]).sqrt();
            if len > 0.0 {
                let mut dl = if in_liquid_any { len.min(smooth) } else { len };
                dl *= f32::from(state.move_resistance) * RESISTANCE_FACTOR
                    + (1.0 - RESISTANCE_FACTOR);
                let k = dl * dt * 100.0 / len;
                body.velocity.x += wanted[0] * k / BS;
                body.velocity.y += wanted[1] * k / BS;
                body.velocity.z += wanted[2] * k / BS;
            }
        }
    }
    body.velocity.y = (body.velocity.y - gravity * dt).max(-TERMINAL_VELOCITY);

    if noclip {
        // flying through everything: just move (`LocalPlayer::move`)
        body.position.x += body.velocity.x * dt;
        body.position.y += body.velocity.y * dt;
        body.position.z += body.velocity.z * dt;
        body.on_ground = false;
        body.state.autojump_time = 0.0;
        return;
    }

    // where it is now decides what it is in during the move
    let initial_position = body.position;
    let initial_velocity = body.velocity;
    update_medium(body, free_move, world);
    let could_sneak = input.sneak
        && params.sneak
        && !free_move
        && !body.state.in_liquid
        && !body.state.is_climbing;

    // vertical first: it decides whether there is ground to stand on
    let wanted_y = body.velocity.y * dt;
    // standing on the ground still looks a hair below, to know it is there
    let probe = if body.on_ground && wanted_y <= 0.0 {
        -0.01
    } else {
        wanted_y
    };
    let (moved_y, hit_y) = move_axis(body.position, 1, probe, params, world);
    body.position.y += moved_y;
    let blocked_y = (moved_y - probe).abs() > 1e-6;
    let mut bounced = false;
    let mut bouncy_contact = 0;
    if blocked_y {
        let falling = body.velocity.y;
        let bouncy = bouncy_of(world, hit_y);
        if bouncy != 0 && body.velocity.y.abs() > 3.0 {
            // "BS * 3.0f": faster than 3 nodes a second bounces
            body.velocity.y *= -f32::from(bouncy.abs()) / 100.0;
            bounced = true;
        } else {
            body.velocity.y = 0.0;
        }
        if falling < 0.0 && probe < 0.0 {
            let speed = body.velocity.y - falling;
            if body.state.impact.is_none_or(|i| speed > i.speed) {
                body.state.impact = Some(Impact { speed, node: hit_y });
            }
        }
        if probe < 0.0 && hit_y.is_some() {
            body.state.standing_node = hit_y;
        }
        // jumping off a bouncy node is possible whenever it was bounced from
        if body.velocity.y > 0.0 {
            bouncy_contact = bouncy;
        }
    }
    body.on_ground = blocked_y && probe < 0.0 && !bounced;

    // horizontal, one axis at a time, stepping up small ledges
    let mut horizontal_collision = false;
    for axis in [0usize, 2] {
        let wanted = axis_of(body.velocity, axis) * dt;
        if wanted == 0.0 {
            continue;
        }
        let (moved, hit) = move_axis(body.position, axis, wanted, params, world);
        if (moved - wanted).abs() > 1e-6 && body.on_ground {
            // blocked: can it go over?
            let (lift, _) = move_axis(body.position, 1, params.step_height, params, world);
            if lift > 0.0 {
                let mut raised = body.position;
                raised.y += lift;
                let (over, _) = move_axis(raised, axis, wanted, params, world);
                if over.abs() > moved.abs() + 1e-6 {
                    body.position = raised;
                    add_axis(&mut body.position, axis, over);
                    // settle back down onto the ledge
                    let (down, _) = move_axis(body.position, 1, -lift, params, world);
                    body.position.y += down;
                    continue;
                }
            }
        }
        add_axis(&mut body.position, axis, moved);
        if (moved - wanted).abs() > 1e-6 {
            horizontal_collision |= hit.is_some();
            let bouncy = bouncy_of(world, hit);
            if bouncy != 0 && axis_of(body.velocity, axis).abs() > 3.0 {
                let v = axis_of(body.velocity, axis) * -f32::from(bouncy.abs()) / 100.0;
                set_axis(&mut body.velocity, axis, v);
            } else {
                set_axis(&mut body.velocity, axis, 0.0);
            }
        }
    }

    let sneak_can_jump = if could_sneak {
        sneak(body, params, dt, world)
    } else {
        body.state.sneak_node = None;
        false
    };

    // what was stood on decides whether jumping and sinking are allowed
    let flags = |world: &mut dyn FnMut(V3s16) -> Option<Medium>, pos: Option<V3s16>| {
        let here = pos.and_then(&mut *world);
        let above = pos
            .and_then(|p| {
                Some(V3s16 {
                    y: p.y.checked_add(1)?,
                    ..p
                })
            })
            .and_then(&mut *world);
        let any =
            |f: fn(&Medium) -> bool| here.as_ref().is_some_and(f) || above.as_ref().is_some_and(f);
        (any(|m| m.disable_jump), any(|m| m.disable_descend))
    };
    let standing = body
        .state
        .sneak_node
        .map(|n| n.pos)
        .or(body.state.standing_node);
    let (disable_jump, disable_descend) = flags(&mut |p| world.medium(p), standing);
    body.state.disable_jump = disable_jump;
    body.state.disable_descend = disable_descend;
    let mut can_jump =
        ((body.on_ground && !body.state.is_climbing) || sneak_can_jump || bouncy_contact != 0)
            && !disable_jump;
    // jumping or sneaking while bouncing adds to the bounce
    let mut jump_speed = params.jump_speed;
    if can_jump && jump_speed != 0.0 && (jump || input.sneak) && bouncy_contact > 0 {
        if !jump {
            jump_speed = -body.velocity.y / 3.0;
        } else {
            jump_speed /= 1.0 + body.velocity.y * 2.8 / jump_speed;
        }
        body.velocity.y += jump_speed;
        can_jump = false;
    } else if body.velocity.y > jump_speed && bouncy_contact < 0 {
        // an uncontrollable bounce is limited to a normal jump
        can_jump = false;
    }
    body.state.can_jump = can_jump && jump_speed != 0.0;

    body.state.autojump_time = autojump_time.max(0.0);
    if input.autojump && !autojumping {
        let moving = input.speed.is_finite() && input.speed > 0.0;
        let could = body.state.can_jump && !jump && !input.sneak && moving;
        if could
            && horizontal_collision
            && head_is_clear(body.position, params, world)
            && a_jump_would_get_further(
                initial_position,
                initial_velocity,
                body.position,
                gravity,
                dt,
                params,
                world,
            )
        {
            body.state.autojump_time = 0.1;
        }
    }
}

/// `handleAutojump`'s head test: nothing solid just above the body.
fn head_is_clear(position: V3f, params: &Params, world: &mut impl Solids) -> bool {
    let b = params.collision_box;
    let top = position.y + b.max.y * 0.99;
    let (x0, x1) = (position.x + b.min.x * 0.99, position.x + b.max.x * 0.99);
    let (z0, z1) = (position.z + b.min.z * 0.99, position.z + b.max.z * 0.99);
    let (Some(lo), Some(hi)) = (node_at(x0, top, z0), node_at(x1, top, z1)) else {
        return false;
    };
    let Some(y) = hi.y.checked_add(1) else {
        return false;
    };
    let mut boxes = Vec::new();
    for z in lo.z..=hi.z {
        for x in lo.x..=hi.x {
            boxes.clear();
            world.boxes(V3s16 { x, y, z }, &mut boxes);
            if !boxes.is_empty() {
                return false;
            }
        }
    }
    true
}

/// `handleAutojump`'s other test: whether the body, at the top of a jump and
/// without stepping, gets further horizontally than it did by running.
fn a_jump_would_get_further(
    initial: V3f,
    velocity: V3f,
    after: V3f,
    gravity: f32,
    dt: f32,
    params: &Params,
    world: &mut impl Solids,
) -> bool {
    if gravity <= 0.0 {
        return false;
    }
    // the height of a jump: v^2 / 2g
    let height = params.jump_speed * params.jump_speed / (2.0 * gravity);
    let mut at = V3f {
        y: initial.y + height,
        ..initial
    };
    for axis in [0usize, 2] {
        let (moved, _) = move_axis(at, axis, axis_of(velocity, axis) * dt, params, world);
        add_axis(&mut at, axis, moved);
    }
    let run = (after.x - initial.x).powi(2) + (after.z - initial.z).powi(2);
    let jump = (at.x - initial.x).powi(2) + (at.z - initial.z).powi(2);
    jump > run * 1.01
}

/// The box around a node's collision boxes, or `None` if it has none (it is
/// not walkable).
fn bounds(world: &mut impl Solids, pos: V3s16) -> Option<Aabb> {
    let mut boxes = Vec::new();
    world.boxes(pos, &mut boxes);
    let first = *boxes.first()?;
    Some(boxes.iter().fold(first, |a, b| Aabb {
        min: V3f {
            x: a.min.x.min(b.min.x),
            y: a.min.y.min(b.min.y),
            z: a.min.z.min(b.min.z),
        },
        max: V3f {
            x: a.max.x.max(b.max.x),
            y: a.max.y.max(b.max.y),
            z: a.max.z.max(b.max.z),
        },
    }))
}

/// Whether the body, put at `position`, would be inside something solid
/// (`collision_check_intersection`).
fn intersects(position: V3f, params: &Params, world: &mut impl Solids) -> bool {
    let b = params.collision_box;
    let lo = [
        position.x + b.min.x,
        position.y + b.min.y,
        position.z + b.min.z,
    ];
    let hi = [
        position.x + b.max.x,
        position.y + b.max.y,
        position.z + b.max.z,
    ];
    let overlaps = |center: [f32; 3], other: &Aabb| {
        let (omin, omax) = (
            [other.min.x, other.min.y, other.min.z],
            [other.max.x, other.max.y, other.max.z],
        );
        (0..3).all(|i| center[i] + omax[i] > lo[i] + SKIN && center[i] + omin[i] < hi[i] - SKIN)
    };
    let mut boxes = Vec::new();
    for x in cell(lo[0])..=cell(hi[0]) {
        for y in cell(lo[1])..=cell(hi[1]) {
            for z in cell(lo[2])..=cell(hi[2]) {
                let (Ok(nx), Ok(ny), Ok(nz)) =
                    (i16::try_from(x), i16::try_from(y), i16::try_from(z))
                else {
                    continue;
                };
                boxes.clear();
                world.boxes(
                    V3s16 {
                        x: nx,
                        y: ny,
                        z: nz,
                    },
                    &mut boxes,
                );
                let center = [f32::from(nx), f32::from(ny), f32::from(nz)];
                if boxes.iter().any(|o| overlaps(center, o)) {
                    return true;
                }
            }
        }
    }
    world.objects().iter().any(|o| overlaps([0.0; 3], o))
}

/// Keeps a sneaking body on the node it stands on (`LocalPlayer::move`'s
/// sneak part and `updateSneakNode`). With the sneak glitch it can also
/// climb up onto a ledge, and a "sneak ladder" lets it jump in the air.
/// Returns whether it may jump because of it.
fn sneak(body: &mut Body, params: &Params, dt: f32, world: &mut impl Solids) -> bool {
    let b = params.collision_box;
    // 0.49 of the box's size keeps the middle just on the node; beside a
    // sneak ladder it is 0.4 of a node
    let (max_x, max_z) = if body.state.sneak_ladder {
        (0.4, 0.4)
    } else {
        ((b.max.x - b.min.x) * 0.49, (b.max.z - b.min.z) * 0.49)
    };
    let mut can_jump = false;
    if let Some(sn) = body.state.sneak_node {
        let c = [
            f32::from(sn.pos.x),
            f32::from(sn.pos.y),
            f32::from(sn.pos.z),
        ];
        let (bmin, bmax) = (
            [
                c[0] + sn.top.min.x,
                c[1] + sn.top.min.y,
                c[2] + sn.top.min.z,
            ],
            [
                c[0] + sn.top.max.x,
                c[1] + sn.top.max.y,
                c[2] + sn.top.max.z,
            ],
        );
        let y_diff = bmax[1] - body.position.y;
        if y_diff < STEP_HEIGHT {
            let x = body.position.x.clamp(bmin[0] - max_x, bmax[0] + max_x);
            let z = body.position.z.clamp(bmin[2] - max_z, bmax[2] + max_z);
            if x != body.position.x {
                body.velocity.x = 0.0;
            }
            if z != body.position.z {
                body.velocity.z = 0.0;
            }
            body.position.x = x;
            body.position.z = z;
        }
        if y_diff > 0.0 && body.velocity.y <= 0.0 {
            // rise onto the ledge smoothly; with the glitch, up to any height
            // that is free
            let check_y = body.position.y + y_diff * dt * 22.0 + 0.01;
            let free = params.sneak_glitch
                && !intersects(
                    V3f {
                        y: check_y,
                        ..body.position
                    },
                    params,
                    world,
                );
            if y_diff < STEP_HEIGHT || free {
                body.position.y = check_y.min(bmax[1]);
                body.velocity.y = 0.0;
            }
        }
        // jumping is allowed on the edge, and beside a sneak ladder
        can_jump = (body.on_ground && body.velocity.y == 0.0) || body.state.sneak_ladder;
    }
    let (node, ladder) = find_sneak_node(body, params, max_x, max_z, world);
    body.state.sneak_node = node;
    body.state.sneak_ladder = ladder;
    can_jump
}

/// `updateSneakNode`: the node to keep standing on, and whether a sneak
/// ladder was found by it.
fn find_sneak_node(
    body: &Body,
    params: &Params,
    max_x: f32,
    max_z: f32,
    world: &mut impl Solids,
) -> (Option<SneakNode>, bool) {
    // how far from the node's middle the body may be; just over half a node
    const ALLOWED: f32 = 0.5 + 0.05;
    let pos = body.position;
    let current = match body.state.sneak_node {
        Some(sn) => node_at(pos.x, pos.y - (sn.top.max.y - 0.02), pos.z),
        None => node_at(pos.x, pos.y - 0.02, pos.z),
    };
    let Some(current) = current else {
        return (None, false);
    };
    // keep the old one while it is still under the body
    if let Some(sn) = body.state.sneak_node
        && sn.pos == current
        && bounds(world, current).is_some()
    {
        return (Some(sn), body.state.sneak_ladder);
    }
    let height = ((params.collision_box.max.y - params.collision_box.min.y).ceil() as i16).max(0);
    let mut best: Option<(f32, SneakNode)> = None;
    for (dx, dz) in [
        (0, 0),
        (1, 0),
        (-1, 0),
        (0, 1),
        (0, -1),
        (1, 1),
        (-1, 1),
        (1, -1),
        (-1, -1),
    ] {
        let (Some(x), Some(z)) = (current.x.checked_add(dx), current.z.checked_add(dz)) else {
            return (None, false);
        };
        let p = V3s16 { x, y: current.y, z };
        let Some(top) = bounds(world, p) else {
            continue;
        };
        let center = [
            f32::from(p.x) + (top.min.x + top.max.x) / 2.0,
            f32::from(p.z) + (top.min.z + top.max.z) / 2.0,
        ];
        let (ddx, ddz) = (pos.x - center[0], pos.z - center[1]);
        let dist = ddx * ddx + ddz * ddz;
        if best.is_some_and(|(d, _)| dist > d)
            || ddx.abs() > ALLOWED + max_x
            || ddz.abs() > ALLOWED + max_z
        {
            continue;
        }
        // and the nodes above must be open: all of the body's height, or
        // with the glitch (the old way) just the one above
        let open = |world: &mut dyn FnMut(i16) -> bool, n: i16| (1..=n).all(world);
        let mut is_open = |y: i16| {
            p.y.checked_add(y)
                .is_some_and(|y| bounds(world, V3s16 { y, ..p }).is_none())
        };
        let clear = if params.sneak_glitch {
            open(&mut is_open, 1)
        } else {
            open(&mut is_open, height)
        };
        if clear {
            best = Some((dist, SneakNode { pos: p, top }));
        }
    }
    let Some((_, node)) = best else {
        return (None, false);
    };
    // a sneak ladder: solid two nodes above the sneak node, open three
    let mut ladder = false;
    if params.sneak_glitch {
        let solid_at = |world: &mut dyn FnMut(i16) -> Option<bool>, y: i16| world(y);
        let mut at = |y: i16| {
            node.pos
                .y
                .checked_add(y)
                .map(|y| bounds(world, V3s16 { y, ..node.pos }).is_some())
        };
        if solid_at(&mut at, 2) == Some(true) {
            ladder = solid_at(&mut at, 3) == Some(false);
        }
    }
    (Some(node), ladder)
}

fn axis_of(v: V3f, axis: usize) -> f32 {
    [v.x, v.y, v.z][axis]
}

fn add_axis(v: &mut V3f, axis: usize, delta: f32) {
    let value = axis_of(*v, axis) + delta;
    set_axis(v, axis, value);
}

fn set_axis(v: &mut V3f, axis: usize, value: f32) {
    match axis {
        0 => v.x = value,
        1 => v.y = value,
        _ => v.z = value,
    }
}

/// How far the body at `position` can move along `axis` by `wanted`
/// without entering a solid box. The result is `wanted` or less in the same
/// direction.
fn move_axis(
    position: V3f,
    axis: usize,
    wanted: f32,
    params: &Params,
    world: &mut impl Solids,
) -> (f32, Option<V3s16>) {
    if wanted == 0.0 {
        return (0.0, None);
    }
    let lo = |v: V3f| [v.x, v.y, v.z];
    let (pmin, pmax) = (lo(params.collision_box.min), lo(params.collision_box.max));
    let pos = lo(position);
    // the player's box before and after the move
    let mut min = [0.0; 3];
    let mut max = [0.0; 3];
    for i in 0..3 {
        min[i] = pos[i] + pmin[i];
        max[i] = pos[i] + pmax[i];
    }
    let mut swept_min = min;
    let mut swept_max = max;
    if wanted > 0.0 {
        swept_max[axis] += wanted;
    } else {
        swept_min[axis] += wanted;
    }
    let mut result = wanted;
    // the node that limited the move most (none for an object)
    let mut hit: Option<V3s16> = None;
    let mut limit = |center: [f32; 3], b: &Aabb, node: Option<V3s16>| {
        let (bmin, bmax) = (lo(b.min), lo(b.max));
        // overlap on the two other axes, with the skin as slack
        let overlaps = (0..3)
            .filter(|&i| i != axis)
            .all(|i| center[i] + bmax[i] > min[i] + SKIN && center[i] + bmin[i] < max[i] - SKIN);
        if !overlaps {
            return;
        }
        if wanted > 0.0 {
            // a box ahead of the player's front face
            let gap = center[axis] + bmin[axis] - max[axis];
            if gap >= -SKIN {
                let allowed = (gap - SKIN).max(0.0);
                if allowed < result {
                    result = allowed;
                    hit = node;
                }
            }
        } else {
            let gap = center[axis] + bmax[axis] - min[axis];
            if gap <= SKIN {
                let allowed = (gap + SKIN).min(0.0);
                if allowed > result {
                    result = allowed;
                    hit = node;
                }
            }
        }
    };
    let mut boxes = Vec::new();
    for x in cell(swept_min[0]) - 1..=cell(swept_max[0]) + 1 {
        for y in cell(swept_min[1]) - 1..=cell(swept_max[1]) + 1 {
            for z in cell(swept_min[2]) - 1..=cell(swept_max[2]) + 1 {
                let (Ok(nx), Ok(ny), Ok(nz)) =
                    (i16::try_from(x), i16::try_from(y), i16::try_from(z))
                else {
                    continue;
                };
                boxes.clear();
                world.boxes(
                    V3s16 {
                        x: nx,
                        y: ny,
                        z: nz,
                    },
                    &mut boxes,
                );
                let center = [f32::from(nx), f32::from(ny), f32::from(nz)];
                for b in &boxes {
                    limit(
                        center,
                        b,
                        Some(V3s16 {
                            x: nx,
                            y: ny,
                            z: nz,
                        }),
                    );
                }
            }
        }
    }
    // objects, whose boxes are where they are rather than in a node
    for b in world.objects() {
        limit([0.0; 3], b, None);
    }
    (result, hit)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat floor of full nodes whose top is at y = 0.5, a wall of full
    /// nodes at x = 5, and whatever else a test adds.
    struct Test {
        solid: Vec<V3s16>,
        floor_y: i16,
        wall_x: Option<i16>,
        /// Nodes that can be swum in, with a `move_resistance` of 1.
        liquid: Vec<V3s16>,
        /// Nodes that can be climbed, and are not solid.
        ladder: Vec<V3s16>,
        /// Nodes at `x` above this are missing, which is open air.
        gap_after_x: Option<i16>,
        /// Boxes of objects, in world coordinates.
        objects: Vec<Aabb>,
        /// Slippery, bouncy and other group values of nodes.
        groups: std::collections::HashMap<V3s16, Medium>,
        /// What the floor nodes are made of.
        floor: Medium,
    }

    impl Solids for Test {
        fn boxes(&mut self, pos: V3s16, out: &mut Vec<Aabb>) {
            let hole = self.gap_after_x.is_some_and(|x| pos.x > x && pos.y <= 0);
            let solid = (pos.y <= self.floor_y && !hole)
                || self.wall_x.is_some_and(|x| pos.x >= x)
                || self.solid.contains(&pos);
            if solid {
                out.push(FULL_NODE);
            }
        }

        fn objects(&self) -> &[Aabb] {
            &self.objects
        }

        fn medium(&mut self, pos: V3s16) -> Option<Medium> {
            let mut m = self.groups.get(&pos).copied().unwrap_or_else(|| {
                if pos.y <= self.floor_y {
                    self.floor
                } else {
                    Medium::default()
                }
            });
            m.liquid_move_physics = self.liquid.contains(&pos);
            m.move_resistance = u8::from(self.liquid.contains(&pos));
            m.climbable = self.ladder.contains(&pos);
            Some(m)
        }
    }

    fn world() -> Test {
        Test {
            solid: vec![],
            floor_y: 0,
            wall_x: None,
            liquid: vec![],
            ladder: vec![],
            gap_after_x: None,
            objects: vec![],
            groups: Default::default(),
            floor: Medium::default(),
        }
    }

    fn column(x: i16, z: i16, ys: std::ops::RangeInclusive<i16>) -> Vec<V3s16> {
        ys.map(|y| V3s16 { x, y, z }).collect()
    }

    fn at(x: f32, y: f32, z: f32) -> Body {
        Body {
            position: V3f { x, y, z },
            ..Body::default()
        }
    }

    fn run(body: &mut Body, input: WalkInput, seconds: f32, w: &mut Test) {
        let p = Params::default();
        let mut left = seconds;
        while left > 0.0 {
            let dt = left.min(0.05);
            step(body, input, &p, dt, w);
            left -= dt;
        }
    }

    // heading 270 is +x: yaw 90 faces -x
    const EAST: WalkInput = WalkInput {
        heading: 270.0,
        speed: 1.0,
        jump: false,
        sneak: false,
        aux1: false,
        fast_move: false,
        free_move: false,
        noclip: false,
        autojump: false,
        aux1_descends: false,
        always_fly_fast: true,
        pitch_move: false,
        pitch: 0.0,
    };

    #[test]
    fn a_falling_body_lands_on_the_floor_and_stays() {
        let mut w = world();
        let mut b = at(0.0, 5.0, 0.0);
        run(&mut b, WalkInput::default(), 3.0, &mut w);
        assert!(b.on_ground);
        // the floor's top is at 0.5
        assert!((b.position.y - 0.5).abs() < 0.01, "{:?}", b.position);
        run(&mut b, WalkInput::default(), 1.0, &mut w);
        assert!((b.position.y - 0.5).abs() < 0.01);
        assert_eq!(b.velocity.y, 0.0);
    }

    #[test]
    fn walking_goes_at_the_walking_speed_in_the_heading_direction() {
        let mut w = world();
        let mut b = at(0.0, 0.5, 0.0);
        run(&mut b, EAST, 1.0, &mut w);
        // it speeds up over the first 0.13 s, which costs 4^2 / (2 * 30)
        assert!((b.position.x - 3.733).abs() < 0.05, "{:?}", b.position);
        assert!(b.position.z.abs() < 0.01);
        // yaw 0 is +z
        let mut b = at(0.0, 0.5, 0.0);
        run(
            &mut b,
            WalkInput {
                heading: 0.0,
                speed: 0.5,
                jump: false,
                ..WalkInput::default()
            },
            1.0,
            &mut w,
        );
        assert!((b.position.z - 1.933).abs() < 0.05, "{:?}", b.position);
    }

    #[test]
    fn a_wall_stops_the_body_without_going_through_it() {
        let mut w = world();
        w.wall_x = Some(5);
        let mut b = at(0.0, 0.5, 0.0);
        run(&mut b, EAST, 3.0, &mut w);
        // the wall's face is at 4.5 and the body is 0.3 wide
        assert!((b.position.x - 4.2).abs() < 0.01, "{:?}", b.position);
        assert!(b.velocity.x.abs() < 0.01, "{:?}", b.velocity);
    }

    #[test]
    fn a_ledge_of_half_a_node_is_stepped_up_and_a_full_node_is_not() {
        // a slab: top at 0.5 + 0.5 = 1.0
        struct Slab(Test);
        impl Solids for Slab {
            fn boxes(&mut self, pos: V3s16, out: &mut Vec<Aabb>) {
                if pos.x >= 3 && pos.y == 1 {
                    out.push(Aabb {
                        min: V3f {
                            x: -0.5,
                            y: -0.5,
                            z: -0.5,
                        },
                        max: V3f {
                            x: 0.5,
                            y: 0.0,
                            z: 0.5,
                        },
                    });
                } else {
                    self.0.boxes(pos, out);
                }
            }
        }
        let mut w = Slab(world());
        let mut b = at(0.0, 0.5, 0.0);
        let p = Params::default();
        for _ in 0..80 {
            step(&mut b, EAST, &p, 0.05, &mut w);
        }
        assert!(b.position.x > 5.0, "{:?}", b.position);
        assert!((b.position.y - 1.0).abs() < 0.02, "{:?}", b.position);

        // a full node high ledge blocks
        let mut w = world();
        w.solid.push(V3s16 { x: 3, y: 1, z: 0 });
        let mut b = at(0.0, 0.5, 0.0);
        run(&mut b, EAST, 3.0, &mut w);
        assert!((b.position.x - 2.2).abs() < 0.02, "{:?}", b.position);
        assert!((b.position.y - 0.5).abs() < 0.01);
    }

    #[test]
    fn a_jump_clears_a_full_node_and_comes_down_on_top() {
        let mut w = world();
        w.solid.push(V3s16 { x: 3, y: 1, z: 0 });
        let mut b = at(0.0, 0.5, 0.0);
        let p = Params::default();
        let mut peak: f32 = 0.0;
        for i in 0..200 {
            // jump whenever standing, which carries the body up and over
            let input = WalkInput { jump: true, ..EAST };
            let _ = i;
            step(&mut b, input, &p, 0.04, &mut w);
            peak = peak.max(b.position.y);
        }
        assert!(b.position.x > 4.0, "{:?}", b.position);
        assert!(peak > 1.5, "peak {peak}");
    }

    #[test]
    fn one_jump_rises_by_speed_squared_over_twice_the_gravity() {
        let mut w = world();
        let mut b = at(0.0, 0.5, 0.0);
        let p = Params::default();
        // 6.5 nodes/s with gravity 19.62: 6.5^2 / (2 * 19.62) = 1.077
        step(
            &mut b,
            WalkInput {
                jump: true,
                ..WalkInput::default()
            },
            &p,
            0.02,
            &mut w,
        );
        let mut peak: f32 = 0.0;
        for _ in 0..100 {
            step(&mut b, WalkInput::default(), &p, 0.02, &mut w);
            peak = peak.max(b.position.y);
        }
        assert!((peak - 0.5 - 1.077).abs() < 0.1, "peak {peak}");
        assert!(b.on_ground, "back down");
    }

    #[test]
    fn the_unloaded_world_is_solid_and_stops_a_fall() {
        // everything below y = 0 and beyond x = 2 is "unknown"
        let mut w = |p: V3s16, out: &mut Vec<Aabb>| {
            if p.y <= 0 || p.x >= 2 {
                out.push(FULL_NODE);
            }
        };
        let mut b = at(0.0, 3.0, 0.0);
        let p = Params::default();
        for _ in 0..100 {
            step(&mut b, EAST, &p, 0.05, &mut w);
        }
        assert!(b.position.x < 1.8 && b.position.y > 0.4, "{:?}", b.position);
    }

    #[test]
    fn a_long_step_does_not_tunnel_and_junk_input_is_harmless() {
        let mut w = world();
        let mut b = at(0.0, 20.0, 0.0);
        let p = Params::default();
        for _ in 0..40 {
            step(&mut b, WalkInput::default(), &p, 10.0, &mut w);
        }
        assert!(b.position.y > 0.4, "{:?}", b.position);
        for bad in [f32::NAN, f32::INFINITY, -1.0] {
            step(
                &mut b,
                WalkInput {
                    heading: bad,
                    speed: bad,
                    jump: true,
                    ..WalkInput::default()
                },
                &p,
                bad,
                &mut w,
            );
            assert!(
                b.position.x.is_finite() && b.position.y.is_finite() && b.position.z.is_finite()
            );
        }
    }

    #[test]
    fn facedir_rotates_a_stairs_box_about_the_vertical_axis() {
        let stair = ContentFeatures {
            walkable: true,
            param_type_2: ParamType2::Facedir,
            collision_box: NodeBox::Fixed(vec![
                Aabb {
                    min: V3f {
                        x: -0.5,
                        y: -0.5,
                        z: -0.5,
                    },
                    max: V3f {
                        x: 0.5,
                        y: 0.0,
                        z: 0.5,
                    },
                },
                Aabb {
                    min: V3f {
                        x: -0.5,
                        y: 0.0,
                        z: 0.0,
                    },
                    max: V3f {
                        x: 0.5,
                        y: 0.5,
                        z: 0.5,
                    },
                },
            ]),
            ..ContentFeatures::default()
        };
        let upper = |param2| {
            collision_boxes(
                &stair,
                Node {
                    content: 1,
                    param1: 0,
                    param2,
                },
                0,
            )[1]
        };
        // facedir 0: the upper step is at the back, +z; a quarter turn puts it at +x
        assert_eq!((upper(0).min.z, upper(0).max.z), (0.0, 0.5));
        assert_eq!((upper(1).min.x, upper(1).max.x), (0.0, 0.5));
        assert_eq!((upper(2).min.z, upper(2).max.z), (-0.5, 0.0));
        // a node that is not walkable has no boxes
        let air = ContentFeatures {
            walkable: false,
            ..stair
        };
        assert!(collision_boxes(&air, Node::new(0), 0).is_empty());
    }

    #[test]
    fn a_node_without_its_own_collision_box_collides_as_it_is_drawn() {
        let lower_half = Aabb {
            max: V3f {
                x: 0.5,
                y: 0.0,
                z: 0.5,
            },
            ..FULL_NODE
        };
        // a slab or stair gives only its node box
        for collision_box in [
            NodeBox::Regular,
            NodeBox::Fixed(Vec::new()),
            NodeBox::Connected(Box::default()),
        ] {
            let slab = ContentFeatures {
                walkable: true,
                node_box: NodeBox::Fixed(vec![lower_half]),
                collision_box,
                ..ContentFeatures::default()
            };
            assert_eq!(collision_boxes(&slab, Node::new(1), 0), [lower_half]);
        }
    }

    fn features(collision_box: NodeBox) -> ContentFeatures {
        ContentFeatures {
            walkable: true,
            collision_box,
            ..ContentFeatures::default()
        }
    }

    fn bx(min: (f32, f32, f32), max: (f32, f32, f32)) -> Aabb {
        Aabb {
            min: V3f {
                x: min.0,
                y: min.1,
                z: min.2,
            },
            max: V3f {
                x: max.0,
                y: max.1,
                z: max.2,
            },
        }
    }

    fn with_param2(param2: u8) -> Node {
        Node {
            content: 1,
            param1: 0,
            param2,
        }
    }

    #[test]
    fn a_leveled_box_is_as_high_as_its_level() {
        let slab = ContentFeatures {
            param_type_2: ParamType2::Leveled,
            ..features(NodeBox::Leveled(vec![FULL_NODE]))
        };
        // 32 of 64 is half a node: from -0.5 to 0
        assert_eq!(collision_boxes(&slab, with_param2(32), 0)[0].max.y, 0.0);
        assert_eq!(collision_boxes(&slab, with_param2(64), 0)[0].max.y, 0.5);
        // param2 0 falls back on the definition's own level
        let fixed = ContentFeatures {
            leveled: 16,
            leveled_max: 127,
            ..slab
        };
        assert_eq!(collision_boxes(&fixed, with_param2(0), 0)[0].max.y, -0.25);
    }

    #[test]
    fn facedir_axes_turn_a_box_onto_the_other_sides() {
        let f = ContentFeatures {
            param_type_2: ParamType2::Facedir,
            ..features(NodeBox::Fixed(vec![bx((-0.5, -0.5, 0.0), (0.5, 0.5, 0.5))]))
        };
        let b = |p| collision_boxes(&f, with_param2(p), 0)[0];
        // axis 1 points at +z: the box that was at +z goes to the bottom
        let down = b(4);
        assert_eq!((down.min.y, down.max.y), (-0.5, 0.0));
        assert_eq!((down.min.z, down.max.z), (-0.5, 0.5));
        // axis 5 (facedir 20) is upside down: +z stays and nothing else moves
        let flipped = b(20);
        assert_eq!((flipped.min.y, flipped.max.y), (-0.5, 0.5));
        assert_eq!((flipped.min.z, flipped.max.z), (0.0, 0.5));
        // axis 3 (+x) turns it in the xy plane: z is not touched
        let side = b(12);
        assert_eq!((side.min.z, side.max.z), (0.0, 0.5));
        // a value over 23 wraps, as Luanti reads it
        assert_eq!(b(24), b(0));
    }

    #[test]
    fn wallmounted_boxes_follow_the_wall() {
        // Luanti only ever collides with a wall-mounted shape as a node box
        let f = ContentFeatures {
            walkable: true,
            param_type_2: ParamType2::Wallmounted,
            node_box: NodeBox::WallMounted {
                top: bx((-0.5, 0.4, -0.5), (0.5, 0.5, 0.5)),
                bottom: bx((-0.5, -0.5, -0.5), (0.5, -0.4, 0.5)),
                side: bx((-0.5, -0.5, -0.5), (-0.4, 0.5, 0.5)),
            },
            ..ContentFeatures::default()
        };
        let b = |p| collision_boxes(&f, with_param2(p), 0)[0];
        assert_eq!(b(0).min.y, 0.4);
        assert_eq!(b(1).max.y, -0.4);
        // -x is the box as it is, +x the same turned half way
        assert_eq!((b(3).min.x, b(3).max.x), (-0.5, -0.4));
        assert_eq!((b(2).min.x, b(2).max.x), (0.4, 0.5));
        // +z and -z turn it a quarter each way
        assert_eq!((b(4).min.z, b(4).max.z), (0.4, 0.5));
        assert_eq!((b(5).min.z, b(5).max.z), (-0.5, -0.4));
    }

    #[test]
    fn a_connected_box_depends_on_what_is_beside_it() {
        use ferris_luanti_proto::content::ConnectedBoxes;
        let post = bx((-0.1, -0.5, -0.1), (0.1, 0.5, 0.1));
        let arm = bx((-0.5, -0.1, -0.1), (-0.1, 0.1, 0.1));
        let lone = bx((-0.3, -0.5, -0.3), (0.3, -0.4, 0.3));
        let boxes = NodeBox::Connected(Box::new(ConnectedBoxes {
            fixed: vec![post],
            connect_left: vec![arm],
            disconnected_sides: vec![lone],
            ..ConnectedBoxes::default()
        }));
        let fence = ContentFeatures {
            draw_type: DrawType::Nodebox,
            node_box: boxes.clone(),
            connects_to_ids: vec![2],
            ..features(boxes)
        };
        let at = |dx, neighbor: Option<u16>| {
            connected_neighbors(&fence, Node::new(1), |d| {
                (d.x == dx && d.y == 0 && d.z == 0)
                    .then_some(neighbor)
                    .flatten()
                    .map(|c| (Node::new(c), ContentFeatures::default()))
            })
        };
        // a node that is in the list, on the left (-x), and one that is not
        assert_eq!(at(-1, Some(2)), face::LEFT);
        assert_eq!(at(-1, Some(3)), 0);
        assert_eq!(at(1, Some(2)), face::RIGHT);
        assert_eq!(
            collision_boxes(&fence, Node::new(1), face::LEFT),
            vec![post, arm]
        );
        assert_eq!(collision_boxes(&fence, Node::new(1), 0), vec![post, lone]);
        // not a connected box: nothing to look at
        assert_eq!(
            connected_neighbors(
                &features(NodeBox::Regular),
                Node::new(1),
                |_| unreachable!()
            ),
            0
        );
    }

    #[test]
    fn a_node_declaring_connect_sides_is_connected_to_only_on_those() {
        let fence = ContentFeatures {
            draw_type: DrawType::Nodebox,
            node_box: NodeBox::Connected(Box::default()),
            connects_to_ids: vec![2],
            ..ContentFeatures::default()
        };
        // a facedir node that connects only on its front (4) when turned 0
        let door = ContentFeatures {
            connect_sides: face::FRONT,
            param_type_2: ParamType2::Facedir,
            ..ContentFeatures::default()
        };
        let neighbors = |param2: u8, dir: (i16, i16, i16)| {
            connected_neighbors(&fence, Node::new(1), |d| {
                ((d.x, d.y, d.z) == dir).then(|| {
                    (
                        Node {
                            content: 2,
                            param1: 0,
                            param2,
                        },
                        door.clone(),
                    )
                })
            })
        };
        // the fence looks at the door from the door's back (+z side of the
        // fence is the door's front when the door is turned half way)
        assert_eq!(neighbors(0, (0, 0, 1)), 0);
        assert_eq!(neighbors(0, (0, 0, -1)), face::FRONT);
        assert_eq!(neighbors(2, (0, 0, 1)), face::BACK);
        // above and below the sides do not matter
        assert_eq!(neighbors(0, (0, 1, 0)), 0);
    }

    #[test]
    fn an_object_blocks_the_way_and_can_be_stood_on() {
        let mut w = world();
        // a mob a node wide and two high, 3 nodes east
        w.objects = vec![bx((2.5, 0.5, -0.5), (3.5, 2.5, 0.5))];
        let mut b = at(0.0, 0.5, 0.0);
        run(&mut b, EAST, 2.0, &mut w);
        // stopped by its face at 2.5, with the body's half width
        assert!((b.position.x - 2.2).abs() < 0.01, "{:?}", b.position);
        // dropped from above it, the body stands on top
        let mut b = at(3.0, 6.0, 0.0);
        run(&mut b, WalkInput::default(), 2.0, &mut w);
        assert!(b.on_ground);
        assert!((b.position.y - 2.5).abs() < 0.01, "{:?}", b.position);
    }

    #[test]
    fn walking_speeds_up_and_the_air_is_slower_to_turn() {
        let mut w = world();
        let mut b = at(0.0, 0.5, 0.0);
        b.on_ground = true;
        let p = Params::default();
        step(&mut b, EAST, &p, 0.02, &mut w);
        // 30 nodes a second squared for 0.02 s
        assert!((b.velocity.x - 0.6).abs() < 0.01, "{:?}", b.velocity);
        run(&mut b, EAST, 0.5, &mut w);
        assert!((b.velocity.x - 4.0).abs() < 0.01);
        // in the air only 20 nodes a second squared: a fall of 2 nodes takes
        // 0.45 s, in which standing still turns into 4 nodes a second only
        // slowly
        let mut b = at(0.0, 3.0, 0.0);
        step(&mut b, EAST, &p, 0.02, &mut w);
        assert!((b.velocity.x - 0.4).abs() < 0.01, "{:?}", b.velocity);
    }

    #[test]
    fn a_body_sinks_slowly_in_a_liquid_and_swims_up_when_jumping() {
        let mut w = world();
        // a pool a few nodes wide
        w.liquid = (-3..=3)
            .flat_map(|x| (-3..=3).flat_map(move |z| (1..=8).map(move |y| V3s16 { x, y, z })))
            .collect();
        let p = Params::default();
        let mut b = at(0.0, 6.0, 0.0);
        run(&mut b, WalkInput::default(), 1.0, &mut w);
        let sunk = 6.0 - b.position.y;
        assert!(b.state.in_liquid, "{:?}", b.state);
        // the client holds the speed near zero and gravity only gets a hundredth
        // of a second to pull at it in each step, so it is a slow sink:
        // free fall for a second would be 20 nodes
        assert!(sunk > 0.02 && sunk < 1.0, "sank {sunk}");
        // held jump rises
        let mut up = at(0.0, 2.0, 0.0);
        let input = WalkInput {
            jump: true,
            ..WalkInput::default()
        };
        for _ in 0..40 {
            step(&mut up, input, &p, 0.025, &mut w);
        }
        assert!(up.position.y > 3.5, "{:?}", up.position);
        // sneaking goes down
        let mut down = at(0.0, 7.0, 0.0);
        let input = WalkInput {
            sneak: true,
            ..WalkInput::default()
        };
        for _ in 0..20 {
            step(&mut down, input, &p, 0.025, &mut w);
        }
        assert!(down.position.y < 7.0 - 0.5, "{:?}", down.position);
    }

    #[test]
    fn a_ladder_is_climbed_with_jump_and_holds_still_without_input() {
        let mut w = world();
        w.ladder = column(0, 0, 1..=10);
        let p = Params::default();
        let mut b = at(0.0, 0.5, 0.0);
        let up = WalkInput {
            jump: true,
            ..WalkInput::default()
        };
        for _ in 0..40 {
            step(&mut b, up, &p, 0.025, &mut w);
        }
        // 3 nodes a second for a second, less the speeding up
        assert!(b.position.y > 3.0 && b.position.y < 4.0, "{:?}", b.position);
        assert!(b.state.is_climbing);
        let held = b.position.y;
        run(&mut b, WalkInput::default(), 1.0, &mut w);
        assert!((b.position.y - held).abs() < 0.3, "{:?}", b.position);
        // and sneaking goes down
        let down = WalkInput {
            sneak: true,
            ..WalkInput::default()
        };
        for _ in 0..40 {
            step(&mut b, down, &p, 0.025, &mut w);
        }
        assert!(b.position.y < held - 1.5, "{:?}", b.position);
    }

    #[test]
    fn sneaking_stops_at_the_edge_and_walking_goes_over() {
        // solid ground up to x = 0, then nothing
        let go = WalkInput {
            sneak: true,
            ..EAST
        };
        let mut w = world();
        w.gap_after_x = Some(0);
        let mut b = at(-1.0, 0.5, 0.0);
        run(&mut b, go, 3.0, &mut w);
        // the middle may reach 0.49 of the body's width past the node's edge
        assert!(b.position.x < 0.5 + 0.6 * 0.49 + 0.01, "{:?}", b.position);
        assert!(b.position.x > 0.5, "{:?}", b.position);
        assert!((b.position.y - 0.5).abs() < 0.01, "{:?}", b.position);
        // a sneak is slower: 1.35 nodes a second, so 1.5 nodes take over a second
        let mut b = at(-1.0, 0.5, 0.0);
        run(&mut b, go, 0.5, &mut w);
        assert!(b.position.x < -1.0 + 0.5 * 1.35 + 0.01, "{:?}", b.position);
        // without sneaking it falls
        let mut b = at(-1.0, 0.5, 0.0);
        run(&mut b, EAST, 3.0, &mut w);
        assert!(b.position.y < -1.0, "{:?}", b.position);
        // a game can turn sneaking off
        let mut b = at(-1.0, 0.5, 0.0);
        let p = Params {
            sneak: false,
            ..Params::default()
        };
        for _ in 0..120 {
            step(&mut b, go, &p, 0.025, &mut w);
        }
        assert!(b.position.y < -1.0, "{:?}", b.position);
    }

    fn allowed() -> Params {
        Params {
            fly_allowed: true,
            fast_allowed: true,
            noclip_allowed: true,
            ..Params::default()
        }
    }

    fn run_with(body: &mut Body, input: WalkInput, p: &Params, seconds: f32, w: &mut Test) {
        let mut left = seconds;
        while left > 0.0 {
            let dt = left.min(0.05);
            step(body, input, p, dt, w);
            left -= dt;
        }
    }

    #[test]
    fn slippery_ground_changes_the_speed_slowly() {
        let mut w = world();
        w.floor.slippery = 3;
        let mut b = at(0.0, 0.5, 0.0);
        run(&mut b, WalkInput::default(), 0.1, &mut w);
        assert!(b.state.standing_node.is_some());
        run(&mut b, EAST, 0.2, &mut w);
        // a quarter of 30 nodes a second squared
        assert!(b.velocity.x > 1.0 && b.velocity.x < 2.0, "{:?}", b.velocity);
        let going = b.velocity.x;
        run(&mut b, WalkInput::default(), 0.2, &mut w);
        // standing still doubles the slipperiness: a seventh
        assert!(
            b.velocity.x > 0.3 && b.velocity.x < going - 0.5,
            "{:?}",
            b.velocity
        );
    }

    #[test]
    fn bouncy_ground_throws_the_body_back_up() {
        let peak_after_landing = |bouncy: i16| {
            let mut w = world();
            w.floor.bouncy = bouncy;
            let mut b = at(0.0, 5.0, 0.0);
            let p = Params::default();
            let (mut landed, mut peak) = (false, 0.0f32);
            for _ in 0..400 {
                step(&mut b, WalkInput::default(), &p, 0.02, &mut w);
                landed |= b.on_ground || b.velocity.y > 0.0;
                if landed {
                    peak = peak.max(b.position.y);
                }
            }
            peak
        };
        // the whole fall back, and a quarter of it with half the speed
        assert!(peak_after_landing(100) > 4.0, "{}", peak_after_landing(100));
        let half = peak_after_landing(50);
        assert!(half > 1.2 && half < 2.4, "{half}");
        // not bouncy: nothing
        assert!(peak_after_landing(0) < 0.6);
    }

    #[test]
    fn jumping_off_a_bouncy_node_adds_to_the_bounce() {
        let mut w = world();
        w.floor.bouncy = 50;
        let p = Params::default();
        let drop = |jump: bool, w: &mut Test| {
            let mut b = at(0.0, 4.0, 0.0);
            let input = WalkInput {
                jump,
                ..WalkInput::default()
            };
            let (mut landed, mut peak) = (false, 0.0f32);
            for _ in 0..300 {
                step(&mut b, input, &p, 0.02, w);
                landed |= b.position.y < 1.0;
                if landed {
                    peak = peak.max(b.position.y);
                }
            }
            peak
        };
        assert!(drop(true, &mut w) > drop(false, &mut w) + 0.3);
    }

    #[test]
    fn disable_jump_stops_jumping_and_swimming_up() {
        let mut w = world();
        w.floor.disable_jump = true;
        let mut b = at(0.0, 0.5, 0.0);
        let jump = WalkInput {
            jump: true,
            ..WalkInput::default()
        };
        run(&mut b, jump, 1.0, &mut w);
        assert!((b.position.y - 0.5).abs() < 0.01, "{:?}", b.position);
        // and without the group the same jump goes up
        let mut w = world();
        let mut b = at(0.0, 0.5, 0.0);
        let mut peak: f32 = 0.0;
        for _ in 0..20 {
            step(&mut b, jump, &Params::default(), 0.05, &mut w);
            peak = peak.max(b.position.y);
        }
        assert!(peak > 1.0);
    }

    #[test]
    fn disable_descend_stops_sinking_on_purpose() {
        let sunk = |disable: bool| {
            let mut w = world();
            w.floor.disable_descend = disable;
            w.liquid = (-3..=3)
                .flat_map(|x| (-3..=3).flat_map(move |z| (1..=8).map(move |y| V3s16 { x, y, z })))
                .collect();
            let mut b = at(0.0, 7.0, 0.0);
            // it stands on the floor node as far as the climbing rules know
            b.state.standing_node = Some(V3s16 { x: 0, y: 0, z: 0 });
            let down = WalkInput {
                sneak: true,
                ..WalkInput::default()
            };
            run(&mut b, down, 0.5, &mut w);
            7.0 - b.position.y
        };
        assert!(sunk(false) > 0.5);
        assert!(sunk(true) < 0.2);
    }

    #[test]
    fn fast_movement_needs_the_privilege_and_the_setting() {
        let fast = WalkInput {
            fast_move: true,
            aux1: true,
            ..EAST
        };
        let top = |p: &Params, input: WalkInput| {
            let mut w = world();
            let mut b = at(0.0, 0.5, 0.0);
            run_with(&mut b, input, p, 1.0, &mut w);
            b.velocity.x
        };
        assert!((top(&allowed(), fast) - 20.0).abs() < 0.1);
        // no privilege, or not turned on, or the key not held: walking
        assert!((top(&Params::default(), fast) - 4.0).abs() < 0.1);
        assert!(
            (top(
                &allowed(),
                WalkInput {
                    fast_move: false,
                    ..fast
                }
            ) - 4.0)
                .abs()
                < 0.1
        );
        assert!(
            (top(
                &allowed(),
                WalkInput {
                    aux1: false,
                    ..fast
                }
            ) - 4.0)
                .abs()
                < 0.1
        );
    }

    #[test]
    fn flying_has_no_gravity_and_goes_up_and_down_with_jump_and_sneak() {
        let fly = WalkInput {
            free_move: true,
            ..WalkInput::default()
        };
        let mut w = world();
        let mut b = at(0.0, 5.0, 0.0);
        run_with(&mut b, fly, &allowed(), 1.0, &mut w);
        assert!((b.position.y - 5.0).abs() < 0.01, "{:?}", b.position);
        run_with(
            &mut b,
            WalkInput { jump: true, ..fly },
            &allowed(),
            1.0,
            &mut w,
        );
        assert!(b.position.y > 8.0, "{:?}", b.position);
        let high = b.position.y;
        run_with(
            &mut b,
            WalkInput { sneak: true, ..fly },
            &allowed(),
            1.0,
            &mut w,
        );
        assert!(b.position.y < high - 1.0, "{:?}", b.position);
        // fast flying is 20 nodes a second
        let mut b = at(0.0, 5.0, 0.0);
        let fast = WalkInput {
            fast_move: true,
            ..fly
        };
        run_with(
            &mut b,
            WalkInput { jump: true, ..fast },
            &allowed(),
            1.0,
            &mut w,
        );
        assert!(b.position.y > 14.0, "{:?}", b.position);
        // without the privilege it is just falling
        let mut b = at(0.0, 5.0, 0.0);
        run_with(&mut b, fly, &Params::default(), 1.0, &mut w);
        assert!(b.position.y < 3.0, "{:?}", b.position);
    }

    #[test]
    fn noclip_goes_through_walls_but_only_when_allowed() {
        let ghost = WalkInput {
            free_move: true,
            noclip: true,
            ..EAST
        };
        let mut w = world();
        w.wall_x = Some(3);
        let mut b = at(0.0, 5.0, 0.0);
        run_with(&mut b, ghost, &allowed(), 2.0, &mut w);
        assert!(b.position.x > 6.0, "{:?}", b.position);
        // flying alone is stopped by the wall
        let mut b = at(0.0, 5.0, 0.0);
        run_with(
            &mut b,
            WalkInput {
                noclip: false,
                ..ghost
            },
            &allowed(),
            2.0,
            &mut w,
        );
        assert!(b.position.x < 3.0, "{:?}", b.position);
        let mut b = at(0.0, 5.0, 0.0);
        let p = Params {
            noclip_allowed: false,
            ..allowed()
        };
        run_with(&mut b, ghost, &p, 2.0, &mut w);
        assert!(b.position.x < 3.0, "{:?}", b.position);
    }

    #[test]
    fn autojump_climbs_a_ledge_a_step_cannot() {
        // a node high ledge across the way, and nothing above it
        let mut w = world();
        w.solid.push(V3s16 { x: 3, y: 1, z: 0 });
        let go = |autojump: bool, w: &mut Test| {
            let mut b = at(0.0, 0.5, 0.0);
            let input = WalkInput { autojump, ..EAST };
            run_with(&mut b, input, &Params::default(), 3.0, w);
            b.position
        };
        assert!(go(false, &mut w).x < 2.6, "{:?}", go(false, &mut w));
        let p = go(true, &mut w);
        // up, over, and down the other side
        assert!(p.x > 4.0, "{p:?}");
        // a ceiling over the ledge: no point in jumping
        w.solid.push(V3s16 { x: 3, y: 3, z: 0 });
        w.solid.push(V3s16 { x: 2, y: 3, z: 0 });
        w.solid.push(V3s16 { x: 1, y: 3, z: 0 });
        w.solid.push(V3s16 { x: 0, y: 3, z: 0 });
        assert!(go(true, &mut w).x < 2.6);
    }

    #[test]
    fn aux1_descends_sends_the_fast_key_down_and_leaves_sneak_alone() {
        let fly = WalkInput {
            free_move: true,
            aux1_descends: true,
            ..WalkInput::default()
        };
        let drop = |input: WalkInput| {
            let mut w = world();
            let mut b = at(0.0, 8.0, 0.0);
            run_with(&mut b, input, &allowed(), 1.0, &mut w);
            8.0 - b.position.y
        };
        assert!(drop(WalkInput { aux1: true, ..fly }) > 2.5);
        // sneak does nothing now, and without the setting it is the other way round
        assert!(drop(WalkInput { sneak: true, ..fly }).abs() < 0.01);
        let sneak = WalkInput {
            sneak: true,
            aux1_descends: false,
            ..fly
        };
        assert!(drop(sneak) > 2.5);
        // fast flying needs no key with the setting, nor without always_fly_fast
        let across = |input: WalkInput| {
            let mut w = world();
            let mut b = at(0.0, 8.0, 0.0);
            run_with(&mut b, input, &allowed(), 1.0, &mut w);
            b.velocity.x
        };
        let fast = WalkInput {
            fast_move: true,
            ..EAST
        };
        let fly_fast = WalkInput {
            free_move: true,
            ..fast
        };
        assert!((across(fly_fast) - 20.0).abs() < 0.1);
        let slow = WalkInput {
            always_fly_fast: false,
            ..fly_fast
        };
        assert!((across(slow) - 4.0).abs() < 0.1);
        assert!((across(WalkInput { aux1: true, ..slow }) - 20.0).abs() < 0.1);
        assert!(
            (across(WalkInput {
                aux1_descends: true,
                ..slow
            }) - 20.0)
                .abs()
                < 0.1
        );
        // as a turbo key on the ground
        assert!(
            (across(WalkInput {
                aux1: true,
                free_move: false,
                ..fast
            }) - 20.0)
                .abs()
                < 0.1
        );
    }

    #[test]
    fn always_fly_fast_off_makes_going_up_fast_only_with_the_key() {
        let up = |always: bool, aux1: bool| {
            let mut w = world();
            let mut b = at(0.0, 8.0, 0.0);
            let input = WalkInput {
                free_move: true,
                fast_move: true,
                jump: true,
                always_fly_fast: always,
                aux1,
                ..WalkInput::default()
            };
            run_with(&mut b, input, &allowed(), 1.0, &mut w);
            b.velocity.y
        };
        assert!((up(true, false) - 20.0).abs() < 0.1);
        assert!((up(false, false) - 4.0).abs() < 0.1);
        assert!((up(false, true) - 20.0).abs() < 0.1);
    }

    #[test]
    fn pitch_move_goes_where_the_player_looks() {
        let fly = |pitch_move: bool, pitch: f32| {
            let mut w = world();
            let mut b = at(0.0, 8.0, 0.0);
            let input = WalkInput {
                free_move: true,
                pitch_move,
                pitch,
                ..EAST
            };
            run_with(&mut b, input, &allowed(), 1.0, &mut w);
            b.velocity
        };
        // looking 45 degrees down, forward is forward and down
        let v = fly(true, 45.0);
        assert!(
            (v.x - 2.83).abs() < 0.05 && (v.y + 2.83).abs() < 0.05,
            "{v:?}"
        );
        // up is negative
        assert!((fly(true, -45.0).y - 2.83).abs() < 0.05);
        // without the setting, or looking ahead, it is level
        assert!(fly(false, 45.0).y.abs() < 0.01);
        assert!(fly(true, 0.0).y.abs() < 0.01);
        // junk pitch is ignored
        assert!(fly(true, f32::NAN).y.abs() < 0.01);
    }

    #[test]
    fn swimming_the_way_one_looks_does_not_sink() {
        let mut w = world();
        w.liquid = (-6..=6)
            .flat_map(|x| (-3..=3).flat_map(move |z| (1..=8).map(move |y| V3s16 { x, y, z })))
            .collect();
        let sunk = |pitch_move: bool, w: &mut Test| {
            let mut b = at(-5.0, 6.0, 0.0);
            let input = WalkInput {
                pitch_move,
                ..WalkInput { speed: 0.5, ..EAST }
            };
            run_with(&mut b, input, &Params::default(), 1.0, w);
            6.0 - b.position.y
        };
        assert!(sunk(false, &mut w) > 0.02);
        assert!(sunk(true, &mut w).abs() < 0.01);
    }

    #[test]
    fn the_sneak_glitch_looks_at_one_node_above_and_finds_ladders() {
        // a ceiling two nodes over the floor node the body stands on
        let world_with = |ceiling: &[i16]| {
            let mut w = world();
            for &y in ceiling {
                w.solid.push(V3s16 { x: 0, y, z: 0 });
            }
            w
        };
        let body = at(0.0, 0.5, 0.0);
        let find = |glitch: bool, ceiling: &[i16]| {
            let params = Params {
                sneak_glitch: glitch,
                ..Params::default()
            };
            find_sneak_node(&body, &params, 0.294, 0.294, &mut world_with(ceiling))
        };
        // the head room above the node is the body's height normally
        assert_eq!(find(false, &[2]), (None, false));
        // and just one node with the glitch, where the solid node two above
        // with an open one over it is a sneak ladder
        let (node, ladder) = find(true, &[2]);
        assert_eq!(node.map(|n| n.pos), Some(V3s16 { x: 0, y: 0, z: 0 }));
        assert!(ladder);
        assert!(!find(true, &[2, 3]).1);
        // without a ceiling it is found by both, and no ladder
        assert_eq!(
            find(false, &[]).0.map(|n| n.pos),
            Some(V3s16 { x: 0, y: 0, z: 0 })
        );
        assert!(!find(true, &[]).1);
    }

    #[test]
    fn the_sneak_glitch_lifts_a_body_up_a_high_ledge_where_there_is_room() {
        // the node it sneaks on has its top 4 nodes over the feet
        let high = SneakNode {
            pos: V3s16 { x: 0, y: 4, z: 0 },
            top: FULL_NODE,
        };
        let lifted = |glitch: bool, free: bool| {
            let mut w = world();
            if !free {
                // something solid where the body would be lifted to
                w.solid.push(V3s16 { x: 0, y: 3, z: 0 });
            }
            let mut b = at(0.0, 0.5, 0.0);
            b.state.sneak_node = Some(high);
            let params = Params {
                sneak_glitch: glitch,
                ..Params::default()
            };
            sneak(&mut b, &params, 0.01, &mut w);
            b.position.y - 0.5
        };
        assert!(lifted(true, true) > 0.5);
        assert_eq!(lifted(false, true), 0.0);
        assert_eq!(lifted(true, false), 0.0);
    }

    #[test]
    fn walking_toward_a_point_picks_the_matching_heading() {
        let o = V3f::default();
        let to = |x, z| WalkInput::toward(o, V3f { x, y: 0.0, z });
        assert_eq!(to(0.0, 5.0).heading, 0.0);
        assert!((to(-5.0, 0.0).heading - 90.0).abs() < 0.01);
        assert!((to(5.0, 0.0).heading - 270.0).abs() < 0.01);
        assert_eq!(to(0.0, 0.0).speed, 0.0);
    }

    #[test]
    fn a_fall_hurts_above_fourteen_nodes_a_second() {
        assert_eq!(fall_damage(14.0, 0, 0), 0);
        assert_eq!(fall_damage(14.4, 0, 0), 0);
        assert_eq!(fall_damage(14.6, 0, 0), 1);
        assert_eq!(fall_damage(20.0, 0, 0), 6);
        // a soft node or armor scales the speed before the allowance
        assert_eq!(fall_damage(20.0, -50, 0), 0);
        assert_eq!(fall_damage(20.0, 0, 50), 16);
        assert_eq!(fall_damage(20.0, -100, 0), 0);
        assert_eq!(fall_damage(f32::NAN, 0, 0), 0);
    }
}
