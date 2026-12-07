//! Building as a player does: a [`Step`] at a time, walking to within reach
//! of each node, wielding its item and placing it against a neighbor.
//!
//! [`Client::build`] does the work; the functions here are the plain parts
//! of it: where the player may stand to reach a node ([`standing_spots`]),
//! whether the player's body is in a node's way ([`body_overlaps`]) and
//! which neighbor a node is placed against ([`support`]).

use std::collections::HashSet;
use std::fmt;
use std::time::Duration;

use ferris_luanti_proto::content::Pointable;
use ferris_luanti_proto::message::{InteractAction, PointedThing};
use ferris_luanti_proto::wire::{V3f, V3s16};
use tokio::time::{Instant, timeout_at};

use super::{Client, ClientError};
use crate::mods::ModError;
use crate::path::{Follow, PathError, PathFollower, PathOptions};
use crate::physics::WalkInput;
use crate::session::{AuthProvider, Session, WalkError};

/// One node of a plan: where it goes and the item that is placed there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// Where the node goes.
    pub at: V3s16,
    /// The item placed there, such as `default:dirt`.
    pub item: String,
    /// Which way the player is to be from the node when placing it, for a
    /// node that turns to face the player (Luanti's `facedir` and `4dir`
    /// nodes, by the way from the player's feet to the node). `None` for
    /// any way.
    pub facing: Option<Facing>,
}

impl Step {
    /// The item `item` placed at `at`.
    pub fn new(at: V3s16, item: impl Into<String>) -> Self {
        Self {
            at,
            item: item.into(),
            facing: None,
        }
    }

    /// The same, placed with the player `facing` the node.
    #[must_use]
    pub fn facing(mut self, facing: Facing) -> Self {
        self.facing = Some(facing);
        self
    }
}

/// The way a player faces a node it places: the direction from the
/// player to the node. A node that turns to face the player shows it its
/// front, so its right (as the player sees it) is a quarter turn clockwise
/// from this, seen from above: facing +z, the right is +x.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Facing {
    /// Toward +x (east).
    PlusX,
    /// Toward -x (west).
    MinusX,
    /// Toward +z (north).
    PlusZ,
    /// Toward -z (south).
    MinusZ,
}

impl Facing {
    /// Whether a player with its feet at `from` faces the node `to` this
    /// way, as Luanti decides it (`dir_to_facedir`: the larger of the x
    /// and z distances, z when they are equal), by at least `margin`.
    pub fn faces(self, from: V3f, to: V3s16, margin: f32) -> bool {
        let dx = f32::from(to.x) - from.x;
        let dz = f32::from(to.z) - from.z;
        match self {
            Self::PlusX => dx - dz.abs() > margin,
            Self::MinusX => -dx - dz.abs() > margin,
            Self::PlusZ => dz - dx.abs() >= margin && dz > 0.0,
            Self::MinusZ => -dz - dx.abs() >= margin && dz < 0.0,
        }
    }
}

/// The pitch and yaw, in degrees as Luanti has them (pitch down is
/// positive; yaw 0 faces +z and 90 faces -x), that look from `eye` at the
/// center of the node `target`.
pub fn look_at(eye: V3f, target: V3s16) -> (f32, f32) {
    let dx = f32::from(target.x) - eye.x;
    let dy = f32::from(target.y) - eye.y;
    let dz = f32::from(target.z) - eye.z;
    let pitch = -dy.atan2(dx.hypot(dz)).to_degrees();
    let yaw = (-dx).atan2(dz).to_degrees().rem_euclid(360.0);
    (pitch, yaw)
}

/// Why building stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum BuildError {
    /// The player has none of this item.
    NoItem(String),
    /// Nothing beside this place to put a node against.
    NoSupport(V3s16),
    /// No place to stand within reach of this one could be walked to.
    NoStandingSpot(V3s16),
    /// The way to a place to stand could not be found.
    Path(PathError),
    /// Walking failed.
    Walk(WalkError),
    /// Walking made no progress, or took too long.
    Stuck,
    /// The server did not put a node at this place in time.
    NotPlaced(V3s16),
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoItem(item) => write!(f, "the player has no {item}"),
            Self::NoSupport(p) => write!(f, "nothing to place against at {p:?}"),
            Self::NoStandingSpot(p) => write!(f, "nowhere to stand within reach of {p:?}"),
            Self::Path(e) => write!(f, "no way to stand: {e}"),
            Self::Walk(e) => write!(f, "cannot walk: {e}"),
            Self::Stuck => f.write_str("walking got stuck"),
            Self::NotPlaced(p) => write!(f, "the server did not place a node at {p:?}"),
        }
    }
}

impl std::error::Error for BuildError {}

/// How far past its reach the player places: Luanti's client points at a
/// node's nearest face, which may be this much nearer than its center, the
/// distance the server measures.
pub const FACE_ALLOWANCE: f32 = 0.5;

/// How much the larger distance (x or z) from a place to stand to a node
/// must be beyond the smaller for the player there to face it the right
/// way, standing up to 0.3 off center.
const SPOT_FACING_MARGIN: f32 = 0.7;

/// The same for where the player stands, which is exact.
const FACING_MARGIN: f32 = 0.05;

/// How long the server has to put a node where it was placed.
pub const PLACE_WAIT: Duration = Duration::from_secs(3);

/// Half the width of the player's body, in nodes.
const BODY_HALF_WIDTH: f32 = 0.3;

/// How tall the player's body is, in nodes.
const BODY_HEIGHT: f32 = 1.77;

/// Whether the body of a player at `position` (its feet) is in the node at
/// `node`, so that placing one there would wall the player in.
pub fn body_overlaps(position: V3f, node: V3s16) -> bool {
    let overlaps = |low: f32, high: f32, n: i16| {
        let n = f32::from(n);
        low < n + 0.5 && high > n - 0.5
    };
    overlaps(
        position.x - BODY_HALF_WIDTH,
        position.x + BODY_HALF_WIDTH,
        node.x,
    ) && overlaps(position.y, position.y + BODY_HEIGHT, node.y)
        && overlaps(
            position.z - BODY_HALF_WIDTH,
            position.z + BODY_HALF_WIDTH,
            node.z,
        )
}

/// The places (feet nodes) from which a player could place a node at
/// `target`: its eyes, `eye_height` above its feet, are within `reach` plus
/// [`FACE_ALLOWANCE`] of the node's center, its body cannot be in the
/// node's way even when it stands a little off center, it faces the node
/// the way `facing` says (if it says), and neither its feet nor its head is
/// in `keep_clear`. Nearest to `near` first. Whether one can
/// be stood on is for the path search to say.
pub fn standing_spots(
    target: V3s16,
    reach: f32,
    eye_height: f32,
    near: V3f,
    keep_clear: &HashSet<V3s16>,
    facing: Option<Facing>,
) -> Vec<V3s16> {
    let limit = reach + FACE_ALLOWANCE;
    // whole nodes, so a little more than the reach
    let span = limit.ceil() as i16 + 1;
    let mut spots = Vec::new();
    for dx in -span..=span {
        for dz in -span..=span {
            for dy in -span..=span {
                let spot = V3s16 {
                    x: target.x + dx,
                    y: target.y + dy,
                    z: target.z + dz,
                };
                // a body up to 0.3 off center is in the nodes around it, its
                // feet and head
                let in_the_way = dx.abs() <= 1 && dz.abs() <= 1 && (0..=1).contains(&-dy);
                let head = V3s16 {
                    y: spot.y + 1,
                    ..spot
                };
                if in_the_way || keep_clear.contains(&spot) || keep_clear.contains(&head) {
                    continue;
                }
                let eye = V3f {
                    x: f32::from(spot.x),
                    y: f32::from(spot.y) - 0.5 + eye_height,
                    z: f32::from(spot.z),
                };
                // still facing it when standing a little off center
                let faces = facing.is_none_or(|f| f.faces(eye, target, SPOT_FACING_MARGIN));
                if faces && distance(eye, target) <= limit {
                    spots.push(spot);
                }
            }
        }
    }
    let from_near = |p: &V3s16| {
        let feet = V3f {
            x: f32::from(p.x),
            y: f32::from(p.y) - 0.5,
            z: f32::from(p.z),
        };
        let (dx, dy, dz) = (feet.x - near.x, feet.y - near.y, feet.z - near.z);
        dx * dx + dy * dy + dz * dz
    };
    spots.sort_by(|a, b| from_near(a).total_cmp(&from_near(b)));
    spots
}

/// How far the center of the node `node` is from `from`, in nodes.
fn distance(from: V3f, node: V3s16) -> f32 {
    let (dx, dy, dz) = (
        f32::from(node.x) - from.x,
        f32::from(node.y) - from.y,
        f32::from(node.z) - from.z,
    );
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// The neighbor of `target` to place a node against: the first that
/// `solid` accepts, below first, then the four sides, then above.
pub fn support(target: V3s16, mut solid: impl FnMut(V3s16) -> bool) -> Option<V3s16> {
    let V3s16 { x, y, z } = target;
    [
        V3s16 { x, y: y - 1, z },
        V3s16 { x: x - 1, y, z },
        V3s16 { x: x + 1, y, z },
        V3s16 { x, y, z: z - 1 },
        V3s16 { x, y, z: z + 1 },
        V3s16 { x, y: y + 1, z },
    ]
    .into_iter()
    .find(|&p| solid(p))
}

/// How often the player's walk is stepped, in seconds: as often as the
/// server wants positions.
const WALK_STEP: f32 = 0.09;

/// The longest a walk to a place to stand may take.
const WALK_LIMIT: Duration = Duration::from_secs(30);

/// How many places to stand that cannot be walked to, or that the walk
/// gets stuck on the way to, are tried for one node before giving up. One
/// that cannot be stood on costs little and does not count.
const SPOTS_TRIED: usize = 8;

/// How many places to look for a way to, for one placement, before giving
/// up: there may be many that cannot be reached (on top of what is being
/// built, say) before one that can.
const SPOTS_SEARCHED: usize = 48;

/// The name of the node at `pos`, if its block and the definitions are
/// known.
fn node_name<A: AuthProvider>(session: &Session<A>, pos: V3s16) -> Option<String> {
    let node = session.world().node(pos)?;
    session.node_name(node.content).map(str::to_string)
}

/// How many of `item` the player's main list holds.
fn count_of<A: AuthProvider>(session: &Session<A>, item: &str) -> u32 {
    session.inventory().list("main").map_or(0, |list| {
        list.items
            .iter()
            .filter(|s| s.name == item)
            .map(|s| u32::from(s.count))
            .sum()
    })
}

impl From<BuildError> for ClientError {
    fn from(e: BuildError) -> Self {
        Self::Build(e)
    }
}

impl<A: AuthProvider> Client<A> {
    /// Walks the player along `path` (from
    /// [`find_path`](Self::find_path)) with [`PathFollower`], stepping the
    /// walk every 0.09 seconds (as often as the server wants positions) and
    /// reading events in between, which still come from
    /// [`next_event`](Self::next_event).
    /// [`BuildError::Stuck`] if it makes no progress or `limit` passes.
    pub async fn walk_path(
        &mut self,
        path: Vec<V3s16>,
        limit: Duration,
    ) -> Result<(), ClientError> {
        self.hold_waiting_events();
        let mut follower = PathFollower::new(path);
        let step = Duration::from_secs_f32(WALK_STEP);
        let end = Instant::now() + limit;
        let mut next = Instant::now();
        loop {
            if Instant::now() > end {
                return Err(BuildError::Stuck.into());
            }
            if let Ok(read) = timeout_at(next, self.read_event()).await {
                let Some(event) = read? else {
                    return Err(ModError::NoAnswer.into());
                };
                self.held.push_back(event);
                continue;
            }
            next += step;
            let position = self
                .session
                .player()
                .position()
                .ok_or(BuildError::Walk(WalkError::NoPosition))?;
            match follower.next_input(position, WALK_STEP) {
                Follow::Walk(input) => self.walk(input, WALK_STEP).map_err(BuildError::Walk)?,
                Follow::Arrived => {
                    self.walk(WalkInput::default(), WALK_STEP)
                        .map_err(BuildError::Walk)?;
                    return Ok(());
                }
                Follow::Stuck => return Err(BuildError::Stuck.into()),
            }
        }
    }

    /// Finds a way on foot to the node `to` and walks it. See
    /// [`walk_path`](Self::walk_path).
    pub async fn go_to(
        &mut self,
        to: V3s16,
        options: &PathOptions,
        limit: Duration,
    ) -> Result<(), ClientError> {
        let path = self.find_path(to, options).map_err(BuildError::Path)?;
        self.walk_path(path, limit).await
    }

    /// Selects a hotbar slot holding `item`, first moving a stack of it
    /// from the rest of the main list into the last hotbar slot (swapping
    /// what is there) if the hotbar has none. Returns the slot.
    pub async fn wield_item(&mut self, item: &str) -> Result<u16, ClientError> {
        let hotbar = self.session.hotbar_size();
        let no_item = || BuildError::NoItem(item.to_string());
        let found = self
            .session
            .inventory()
            .list("main")
            .and_then(|list| {
                list.items
                    .iter()
                    .position(|s| s.name == item && s.count > 0)
            })
            .ok_or_else(no_item)?;
        let Some(last) = hotbar.checked_sub(1) else {
            return Err(no_item().into());
        };
        let slot = if found < hotbar {
            found
        } else {
            let (from, to) = (
                u32::try_from(found).map_err(|_| no_item())?,
                u32::try_from(last).map_err(|_| no_item())?,
            );
            self.move_items(0, "main", from, "main", to).await?;
            let moved = |s: &Session<A>| {
                s.inventory()
                    .item("main", last)
                    .is_some_and(|s| s.name == item)
            };
            self.wait_until(PLACE_WAIT, moved).await?;
            last
        };
        let slot = u16::try_from(slot).map_err(|_| no_item())?;
        if self.session.player().wield_index() != slot {
            self.set_wield_index(slot).await?;
        }
        Ok(slot)
    }

    /// Walks to a place from which the node at `target` is within reach of
    /// what the player wields and its body is not in the node's way, unless
    /// it is at one already. It never stands in `keep_clear`. See
    /// [`standing_spots`].
    pub async fn come_within_reach(
        &mut self,
        target: V3s16,
        keep_clear: &HashSet<V3s16>,
    ) -> Result<(), ClientError> {
        self.come_within_reach_facing(target, None, keep_clear)
            .await
    }

    /// [`come_within_reach`](Self::come_within_reach), to a place from
    /// which the player faces the node as `facing` says (if it says).
    pub async fn come_within_reach_facing(
        &mut self,
        target: V3s16,
        facing: Option<Facing>,
        keep_clear: &HashSet<V3s16>,
    ) -> Result<(), ClientError> {
        let position = self
            .session
            .player()
            .position()
            .ok_or(BuildError::Walk(WalkError::NoPosition))?;
        let reach = self.session.reach()?;
        let eye_height = self.session.eye_height();
        let eye = V3f {
            y: position.y + eye_height,
            ..position
        };
        let faces = facing.is_none_or(|f| f.faces(position, target, FACING_MARGIN));
        if faces
            && distance(eye, target) <= reach + FACE_ALLOWANCE
            && !body_overlaps(position, target)
        {
            return Ok(());
        }
        let options = PathOptions::default().with_max_visited(4000);
        let mut tries = 0;
        let mut searched = 0;
        for spot in standing_spots(target, reach, eye_height, position, keep_clear, facing) {
            if tries == SPOTS_TRIED || searched == SPOTS_SEARCHED {
                break;
            }
            let path = match self.find_path(spot, &options) {
                Ok(path) => path,
                Err(PathError::NoPosition) => {
                    return Err(BuildError::Walk(WalkError::NoPosition).into());
                }
                Err(PathError::GoalNotStandable) => continue,
                Err(_) => {
                    searched += 1;
                    continue;
                }
            };
            match self.walk_path(path, WALK_LIMIT).await {
                Ok(()) => return Ok(()),
                Err(ClientError::Build(BuildError::Stuck)) => tries += 1,
                Err(e) => return Err(e),
            }
        }
        Err(BuildError::NoStandingSpot(target).into())
    }

    /// Reads events for `time`, sending nothing of its own; they still
    /// come from [`next_event`](Self::next_event).
    pub async fn pause(&mut self, time: Duration) -> Result<(), ClientError> {
        match self.wait_until(time, |_| false).await {
            Ok(()) | Err(ClientError::Mod(ModError::NoAnswer)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Punches the node at `pos` with what the player wields, as a player
    /// does: walks within reach, looks at it, and starts digging it and
    /// stops at once, which is a punch.
    pub async fn punch_node(&mut self, pos: V3s16) -> Result<(), ClientError> {
        self.come_within_reach(pos, &HashSet::new()).await?;
        self.look_at(pos);
        let above = V3s16 {
            y: pos.y + 1,
            ..pos
        };
        self.start_digging(pos, above).await?;
        self.interact(InteractAction::StopDigging, PointedThing::Nothing)
            .await
    }

    /// Right-clicks the node at `pos` as a player does: walks within reach,
    /// looks at it and uses it, with an empty hand if the hotbar has an
    /// empty slot (so as not to place what it holds), which opens a form
    /// or does whatever the node does.
    pub async fn right_click(&mut self, pos: V3s16) -> Result<(), ClientError> {
        let hotbar = self.session.hotbar_size();
        let empty = self.session.inventory().list("main").and_then(|l| {
            l.items
                .iter()
                .take(hotbar)
                .position(ferris_luanti_proto::inventory::ItemStack::is_empty)
        });
        if let Some(slot) = empty.and_then(|s| u16::try_from(s).ok())
            && self.session.player().wield_index() != slot
        {
            self.set_wield_index(slot).await?;
        }
        self.come_within_reach(pos, &HashSet::new()).await?;
        self.look_at(pos);
        let above = V3s16 {
            y: pos.y + 1,
            ..pos
        };
        self.place(pos, above).await
    }

    /// Turns the player to look at the center of the node `target`, as a
    /// player looks at what it places or uses. See [`look_at`].
    pub fn look_at(&mut self, target: V3s16) {
        let Some(position) = self.session.player().position() else {
            return;
        };
        let eye = V3f {
            y: position.y + self.session.eye_height(),
            ..position
        };
        let (pitch, yaw) = look_at(eye, target);
        self.set_look(pitch, yaw);
    }

    /// Whether a node can be placed against the node at `pos`: it is known,
    /// and walkable, and not one a placed node replaces.
    fn holds_a_node(&mut self, pos: V3s16) -> bool {
        let Some(node) = self.session.world().node(pos) else {
            return false;
        };
        matches!(
            self.session.node_features(node.content),
            Ok(Some(f)) if f.walkable && !f.buildable_to
        )
    }

    /// Whether the node at `pos` does something of its own when
    /// right-clicked.
    fn rightclickable(&mut self, pos: V3s16) -> bool {
        let Some(node) = self.session.world().node(pos) else {
            return false;
        };
        matches!(self.session.node_features(node.content), Ok(Some(f)) if f.rightclickable)
    }

    /// Whether the node at `pos` is one a placed node replaces and that can
    /// be pointed at, such as a flame or tall grass (not air).
    fn replaceable(&mut self, pos: V3s16) -> bool {
        let Some(node) = self.session.world().node(pos) else {
            return false;
        };
        matches!(
            self.session.node_features(node.content),
            Ok(Some(f)) if f.buildable_to && f.pointable == Pointable::Yes
        )
    }

    /// Places `step`'s item at its place as a player does: wields it, comes
    /// within reach (never standing in `keep_clear`), places it against a
    /// neighbor ([`support`], sneaking if that one does something when
    /// right-clicked), or into the node there if that is one a
    /// placed node replaces (one that can be pointed at, such as a
    /// flame), and waits for the server to have put a node
    /// there and taken the item.
    pub async fn place_step(
        &mut self,
        step: &Step,
        keep_clear: &HashSet<V3s16>,
    ) -> Result<(), ClientError> {
        let at = step.at;
        let before = node_name(&self.session, at);
        self.wield_item(&step.item).await?;
        self.come_within_reach_facing(at, step.facing, keep_clear)
            .await?;
        self.look_at(at);
        // pointed at, a node a placed one replaces is where it goes
        let (under, above) = if self.replaceable(at) {
            (at, V3s16 { y: at.y + 1, ..at })
        } else {
            let under = support(at, |p| self.holds_a_node(p)).ok_or(BuildError::NoSupport(at))?;
            (under, at)
        };
        let count = count_of(&self.session, &step.item);
        // a node that does something when right-clicked is placed against
        // sneaking
        if self.rightclickable(under) {
            self.place_sneaking(under, above).await?;
        } else {
            self.place(under, above).await?;
        }
        let placed = |s: &Session<A>| node_name(s, at).is_some_and(|n| Some(&n) != before.as_ref());
        match self.wait_until(PLACE_WAIT, placed).await {
            Err(ClientError::Mod(ModError::NoAnswer)) => {
                return Err(BuildError::NotPlaced(at).into());
            }
            other => other?,
        }
        // the inventory comes a little after the node; the next step may
        // need it. An item a game does not use up never changes.
        let taken = |s: &Session<A>| count_of(s, &step.item) < count;
        match self.wait_until(PLACE_WAIT, taken).await {
            Err(ClientError::Mod(ModError::NoAnswer)) | Ok(()) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Builds `plan` in order, a [`place_step`](Self::place_step) at a
    /// time. The player never stands where a later step goes, nor in
    /// `keep_clear`; a plan is to be in an order that gives each node a
    /// neighbor to be placed against when its turn comes.
    pub async fn build(&mut self, plan: &[Step], keep_clear: &[V3s16]) -> Result<(), ClientError> {
        let mut clear: HashSet<V3s16> = keep_clear
            .iter()
            .copied()
            .chain(plan.iter().map(|s| s.at))
            .collect();
        for step in plan {
            if !keep_clear.contains(&step.at) {
                clear.remove(&step.at);
            }
            self.place_step(step, &clear).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: i16, y: i16, z: i16) -> V3s16 {
        V3s16 { x, y, z }
    }

    fn f(x: f32, y: f32, z: f32) -> V3f {
        V3f { x, y, z }
    }

    #[test]
    fn the_body_is_in_the_nodes_it_touches() {
        // standing at the center of node (0, 0, 0), feet at -0.5
        let at = f(0.0, -0.5, 0.0);
        assert!(body_overlaps(at, p(0, 0, 0)));
        assert!(body_overlaps(at, p(0, 1, 0)), "the head");
        assert!(!body_overlaps(at, p(0, 2, 0)));
        assert!(!body_overlaps(at, p(0, -1, 0)), "only resting on it");
        assert!(!body_overlaps(at, p(1, 0, 0)));
        // 0.3 off center reaches into the next node
        assert!(body_overlaps(f(0.3, -0.5, 0.0), p(1, 0, 0)));
    }

    #[test]
    fn standing_spots_are_in_reach_and_out_of_the_way() {
        let target = p(10, 5, -3);
        let keep_clear = HashSet::from([p(6, 5, -3), p(14, 4, -3)]);
        let near = f(0.0, 4.5, 0.0);
        let spots = standing_spots(target, 4.0, 1.625, near, &keep_clear, None);
        assert!(!spots.is_empty());
        for spot in &spots {
            let eye = f(
                f32::from(spot.x),
                f32::from(spot.y) - 0.5 + 1.625,
                f32::from(spot.z),
            );
            assert!(distance(eye, target) <= 4.5, "{spot:?}");
            // standing anywhere within 0.3 of the center keeps clear of it
            for (dx, dz) in [(-0.3, -0.3), (0.3, 0.3), (-0.3, 0.3), (0.3, -0.3)] {
                let feet = f(
                    f32::from(spot.x) + dx,
                    f32::from(spot.y) - 0.5,
                    f32::from(spot.z) + dz,
                );
                assert!(!body_overlaps(feet, target), "{spot:?}");
            }
            assert!(!keep_clear.contains(spot), "{spot:?}");
            assert!(
                !keep_clear.contains(&p(spot.x, spot.y + 1, spot.z)),
                "{spot:?}"
            );
        }
        // below the target, beside it, and on top of it are all there
        assert!(spots.contains(&p(12, 4, -3)));
        assert!(spots.contains(&p(10, 6, -3)));
        assert!(!spots.contains(&p(6, 5, -3)), "the feet are kept clear");
        assert!(!spots.contains(&p(14, 3, -3)), "the head is kept clear");
        assert!(spots.contains(&p(14, 2, -3)) || spots.contains(&p(13, 3, -3)));
        // nearest to `near` first
        let from_near = |s: &V3s16| {
            let (dx, dy, dz) = (f32::from(s.x), f32::from(s.y) - 0.5 - 4.5, f32::from(s.z));
            dx * dx + dy * dy + dz * dz
        };
        assert!(
            spots
                .windows(2)
                .all(|w| from_near(&w[0]) <= from_near(&w[1]))
        );
    }

    #[test]
    fn a_node_is_placed_against_what_is_below_first() {
        let target = p(0, 0, 0);
        assert_eq!(support(target, |_| true), Some(p(0, -1, 0)));
        assert_eq!(
            support(target, |q| q == p(0, 0, 1) || q == p(0, 1, 0)),
            Some(p(0, 0, 1))
        );
        assert_eq!(support(target, |q| q == p(0, 1, 0)), Some(p(0, 1, 0)));
        assert_eq!(support(target, |_| false), None);
    }

    #[test]
    fn facing_is_decided_by_the_larger_distance() {
        let node = p(0, 0, 0);
        // the player south of the node faces north (+z)
        assert!(Facing::PlusZ.faces(f(0.0, -0.5, -2.0), node, 0.05));
        assert!(!Facing::PlusX.faces(f(0.0, -0.5, -2.0), node, 0.05));
        assert!(Facing::MinusX.faces(f(3.0, -0.5, 1.0), node, 0.05));
        // equal distances are z, as in Luanti
        assert!(Facing::MinusZ.faces(f(1.0, -0.5, 1.0), node, 0.0));
        assert!(!Facing::MinusX.faces(f(1.0, -0.5, 1.0), node, 0.0));
        // a margin keeps clear of the diagonal
        assert!(!Facing::PlusZ.faces(f(-1.5, -0.5, -2.0), node, 0.7));
    }

    #[test]
    fn standing_spots_can_face_one_way() {
        let target = p(0, 0, 0);
        let spots = standing_spots(
            target,
            4.0,
            1.625,
            f(0.0, -0.5, -5.0),
            &HashSet::new(),
            Some(Facing::PlusZ),
        );
        assert!(!spots.is_empty());
        for spot in &spots {
            assert!(spot.z < 0, "{spot:?}");
            // anywhere within 0.3 of its center
            for (dx, dz) in [(-0.3, -0.3), (0.3, 0.3), (-0.3, 0.3), (0.3, -0.3)] {
                let feet = f(
                    f32::from(spot.x) + dx,
                    f32::from(spot.y) - 0.5,
                    f32::from(spot.z) + dz,
                );
                assert!(Facing::PlusZ.faces(feet, target, 0.0), "{spot:?}");
            }
        }
    }

    #[test]
    fn looking_at_a_node_points_at_its_center() {
        let eye = f(0.0, 1.0, 0.0);
        let (pitch, yaw) = look_at(eye, p(0, 1, 5));
        assert!(pitch.abs() < 1e-4 && yaw.abs() < 1e-4, "{pitch} {yaw}");
        let (_, yaw) = look_at(eye, p(-5, 1, 0));
        assert!((yaw - 90.0).abs() < 1e-3, "{yaw}");
        let (_, yaw) = look_at(eye, p(5, 1, 0));
        assert!((yaw - 270.0).abs() < 1e-3, "{yaw}");
        // below the eyes is looking down
        let (pitch, _) = look_at(eye, p(0, 0, 1));
        assert!((pitch - 45.0).abs() < 1e-3, "{pitch}");
    }
}
