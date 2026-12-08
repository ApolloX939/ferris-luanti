//! What a player does with its hands and feet: walking a path, wielding an
//! item, and looking at, punching and right-clicking a node.
//!
//! Where to stand, and in what order to do things, is for the program to
//! decide.

use std::fmt;
use std::time::Duration;

use ferris_luanti_proto::message::{InteractAction, PointedThing};
use ferris_luanti_proto::wire::{V3f, V3s16};
use tokio::time::{Instant, timeout_at};

use super::{Client, ClientError};
use crate::path::{Follow, PathError, PathFollower, PathOptions};
use crate::physics::WalkInput;
use crate::session::{AuthProvider, Session, WalkError};

/// Why an action could not be done.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ActionError {
    /// The player has none of this item.
    NoItem(String),
    /// No way to the place could be found.
    Path(PathError),
    /// Walking failed.
    Walk(WalkError),
    /// Walking made no progress, or took too long.
    Stuck,
}

impl fmt::Display for ActionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoItem(item) => write!(f, "the player has no {item}"),
            Self::Path(e) => write!(f, "no way there: {e}"),
            Self::Walk(e) => write!(f, "cannot walk: {e}"),
            Self::Stuck => f.write_str("walking got stuck"),
        }
    }
}

impl std::error::Error for ActionError {}

impl From<ActionError> for ClientError {
    fn from(e: ActionError) -> Self {
        Self::Action(e)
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

/// How often the player's walk is stepped, in seconds: as often as the
/// server wants positions.
const WALK_STEP: f32 = 0.09;

/// How long the server has to move a stack into the hotbar.
const MOVE_WAIT: Duration = Duration::from_secs(3);

/// A walk along a path, taken a step at a time, for a program that has other
/// things to do while it walks. [`Client::walk_path`] does all of it.
///
/// Whenever [`due`](Self::due) comes, call [`step`](Self::step), and keep
/// reading the client's events in between.
#[derive(Debug)]
pub struct PathWalk {
    follower: PathFollower,
    next: Instant,
    end: Instant,
}

impl PathWalk {
    /// Walks `path`, as [`Client::find_path`] gives it, taking at most
    /// `limit`.
    pub fn new(path: Vec<V3s16>, limit: Duration) -> Self {
        let now = Instant::now();
        Self {
            follower: PathFollower::new(path),
            next: now,
            end: now + limit,
        }
    }

    /// When the next step is to be taken.
    pub fn due(&self) -> Instant {
        self.next
    }

    fn overdue(&self) -> bool {
        Instant::now() > self.end
    }

    /// Takes a step. `None` while there is more to walk.
    pub fn step<A: AuthProvider>(
        &mut self,
        client: &mut Client<A>,
    ) -> Option<Result<(), ClientError>> {
        if self.overdue() {
            return Some(Err(ActionError::Stuck.into()));
        }
        // a late step is not made up for with a burst of them
        self.next = (self.next + Duration::from_secs_f32(WALK_STEP)).max(Instant::now());
        let Some(position) = client.session.player().position() else {
            return Some(Err(ActionError::Walk(WalkError::NoPosition).into()));
        };
        let walked = match self.follower.next_input(position, WALK_STEP) {
            Follow::Walk(input) => client.walk(input, WALK_STEP),
            Follow::Arrived => return Some(Self::stop(client)),
            Follow::Stuck => return Some(Err(ActionError::Stuck.into())),
        };
        walked.err().map(|e| Err(ActionError::Walk(e).into()))
    }

    /// Stands still, as at the end of a walk: for one given up on the way.
    pub fn stop<A: AuthProvider>(client: &mut Client<A>) -> Result<(), ClientError> {
        client
            .walk(WalkInput::default(), WALK_STEP)
            .map_err(|e| ActionError::Walk(e).into())
    }
}

impl<A: AuthProvider> Client<A> {
    /// Walks the player along `path` (from
    /// [`find_path`](Self::find_path)) with [`PathFollower`], stepping the
    /// walk every 0.09 seconds (as often as the server wants positions) and
    /// reading events in between, which still come from
    /// [`next_event`](Self::next_event).
    /// [`ActionError::Stuck`] if it makes no progress or `limit` passes.
    pub async fn walk_path(
        &mut self,
        path: Vec<V3s16>,
        limit: Duration,
    ) -> Result<(), ClientError> {
        self.hold_waiting_events();
        let mut walk = PathWalk::new(path, limit);
        loop {
            if walk.overdue() {
                return Err(ActionError::Stuck.into());
            }
            if let Ok(read) = timeout_at(walk.due(), self.read_event()).await {
                let Some(event) = read? else {
                    return Err(ClientError::NoAnswer);
                };
                self.held.push_back(event);
                continue;
            }
            if let Some(done) = walk.step(self) {
                return done;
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
        let path = self.find_path(to, options).map_err(ActionError::Path)?;
        self.walk_path(path, limit).await
    }

    /// Selects a hotbar slot holding `item`, first moving a stack of it
    /// from the rest of the main list into the last hotbar slot (swapping
    /// what is there) if the hotbar has none. Returns the slot.
    pub async fn wield_item(&mut self, item: &str) -> Result<u16, ClientError> {
        let hotbar = self.session.hotbar_size();
        let no_item = || ActionError::NoItem(item.to_string());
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
            self.wait_until(MOVE_WAIT, moved).await?;
            last
        };
        let slot = u16::try_from(slot).map_err(|_| no_item())?;
        if self.session.player().wield_index() != slot {
            self.set_wield_index(slot).await?;
        }
        Ok(slot)
    }

    /// Punches the node at `pos` with what the player wields, as a player
    /// does: looks at it, and starts digging it and stops at once, which is
    /// a punch. The node has to be within reach.
    pub async fn punch_node(&mut self, pos: V3s16) -> Result<(), ClientError> {
        self.look_at(pos);
        let above = V3s16 {
            y: pos.y + 1,
            ..pos
        };
        self.start_digging(pos, above).await?;
        self.interact(InteractAction::StopDigging, PointedThing::Nothing)
            .await
    }

    /// Right-clicks the node at `pos` as a player does: looks at it and uses
    /// it, with an empty hand if the hotbar has an empty slot (so as not to
    /// place what it holds), which opens a form or does whatever the node
    /// does. The server ignores a node out of reach.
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: i16, y: i16, z: i16) -> V3s16 {
        V3s16 { x, y, z }
    }

    #[test]
    fn looking_at_a_node_points_at_its_center() {
        let eye = V3f {
            x: 0.0,
            y: 1.0,
            z: 0.0,
        };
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
