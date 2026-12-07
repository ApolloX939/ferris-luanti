//! The TA4 move controller and turn controller: they move or turn blocks
//! a player has marked, as a player does with their forms.
//!
//! A player records a controller's blocks: a press on `Record`, a punch on
//! each block to move, then `Done`, which keeps them (a move controller
//! up to the server's limit, a turn controller 16) and, for a move
//! controller, the path from A to B as `x,y,z` (`0,3,0` is 3 up). A move
//! controller then moves the blocks along the path (`Move A-B`) and back
//! (`Move B-A`); a turn controller turns them a quarter to the left or
//! right around a center, by default the first block recorded. Neither needs power.

use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use super::super::{ModError, NODE_FORM, field, plain, read_in};
use super::Techage;
use crate::client::ClientError;
use crate::command::ReplyTiming;
use crate::session::AuthProvider;

/// The TA4 move controller.
pub const MOVE_CONTROLLER: &str = "techage:ta4_movecontroller";

/// The TA4 turn controller.
pub const TURN_CONTROLLER: &str = "techage:ta4_turncontroller";

/// A move or turn controller, as the client sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Controller {
    /// Where it is.
    pub pos: V3s16,
    /// Whether it turns blocks, not moves them.
    pub turns: bool,
    /// What its form says, such as `Recording...`, or `2 block positions are
    /// stored.`
    pub status: String,
    /// How many block positions it has stored, if its status says.
    pub blocks: Option<u32>,
    /// The path from A to B, if one is stored (a move controller).
    pub path: Option<String>,
}

/// The controller at `pos`, a node named `name` with `metadata`.
pub fn controller(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<Controller> {
    if name != MOVE_CONTROLLER && name != TURN_CONTROLLER {
        return None;
    }
    let status = plain(field(metadata, "status").unwrap_or(""));
    let blocks = status
        .split_once(' ')
        .filter(|(_, rest)| rest.starts_with("block positions"))
        .and_then(|(n, _)| n.parse().ok());
    Some(Controller {
        pos,
        turns: name == TURN_CONTROLLER,
        status,
        blocks,
        path: field(metadata, "path")
            .filter(|p| !p.is_empty())
            .map(str::to_string),
    })
}

impl<A: AuthProvider> Techage<'_, A> {
    /// The controller at `pos`. `None` if the client has none there.
    #[must_use]
    pub fn controller(&self, pos: V3s16) -> Option<Controller> {
        read_in(self.client.session(), pos, controller)
    }

    /// Records `blocks` as the blocks of the controller at `pos`, as a
    /// player does: presses `Record`, punches each block (the player walks
    /// within reach of each), and presses `Done`. For a move controller
    /// `path` is the path from A to B, `x,y,z`. Returns the controller once
    /// it says the positions are stored. [`ModError::NotAvailable`] if the
    /// client has no controller there.
    pub async fn record_blocks(
        &mut self,
        pos: V3s16,
        blocks: &[V3s16],
        path: Option<&str>,
    ) -> Result<Controller, ClientError> {
        self.controller(pos).ok_or(ModError::NotAvailable)?;
        self.submit(pos, "record", None).await?;
        self.wait_for_controller(pos, |c| c.status.starts_with("Recording"))
            .await?;
        for block in blocks {
            self.client.punch_node(*block).await?;
        }
        // back to the controller, whose form needs the player near
        self.client
            .come_within_reach(pos, &std::collections::HashSet::new())
            .await?;
        self.submit(pos, "done", path).await?;
        let count = u32::try_from(blocks.len()).unwrap_or(u32::MAX);
        self.wait_for_controller(pos, |c| c.blocks == Some(count))
            .await
    }

    /// Moves the recorded blocks of the move controller at `pos` from A to
    /// B, or from B to A if `back`, with its buttons `Move A-B` and `Move
    /// B-A`. The blocks move for some seconds.
    pub async fn move_blocks(&mut self, pos: V3s16, back: bool) -> Result<(), ClientError> {
        let c = self.controller(pos).ok_or(ModError::NotAvailable)?;
        if c.turns {
            return Err(ModError::NotAvailable.into());
        }
        self.submit(pos, if back { "moveBA" } else { "moveAB" }, None)
            .await
    }

    /// Turns the recorded blocks of the turn controller at `pos` a quarter
    /// to the left or right around the first block recorded (a wrench can set
    /// another center).
    pub async fn turn_blocks(&mut self, pos: V3s16, left: bool) -> Result<(), ClientError> {
        let c = self.controller(pos).ok_or(ModError::NotAvailable)?;
        if !c.turns {
            return Err(ModError::NotAvailable.into());
        }
        self.submit(pos, if left { "left" } else { "right" }, None)
            .await
    }

    /// Presses `button` in the form of the controller at `pos`, with `path`
    /// typed into its path field if there is one.
    async fn submit(
        &mut self,
        pos: V3s16,
        button: &str,
        path: Option<&str>,
    ) -> Result<(), ClientError> {
        let mut form = self
            .client
            .session()
            .node_formspec(pos)
            .ok_or(ModError::NotAvailable)?;
        if let Some(path) = path {
            form.set_text("path", path);
        }
        let answer = form.press(button).ok_or(ModError::NotAvailable)?;
        self.client.send_node_fields(pos, NODE_FORM, &answer).await
    }

    /// Waits until the controller at `pos` is as `done` says.
    pub async fn wait_for_controller(
        &mut self,
        pos: V3s16,
        done: impl Fn(&Controller) -> bool,
    ) -> Result<Controller, ClientError> {
        self.client
            .wait_until(ReplyTiming::default().limit, |s| {
                read_in(s, pos, controller).is_some_and(|c| done(&c))
            })
            .await?;
        self.controller(pos)
            .ok_or_else(|| ModError::NoAnswer.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: V3s16 = V3s16 { x: 1, y: 2, z: 3 };

    fn meta(fields: &[(&str, &str)]) -> NodeMetadata {
        let mut metadata = NodeMetadata::default();
        for (name, value) in fields {
            metadata
                .fields
                .insert((*name).to_string(), value.as_bytes().to_vec());
        }
        metadata
    }

    #[test]
    fn a_controller_says_how_many_blocks_it_has() {
        let c = controller(
            AT,
            MOVE_CONTROLLER,
            &meta(&[
                ("status", "3 block positions are stored."),
                ("path", "0,3,0"),
            ]),
        )
        .unwrap();
        assert_eq!(
            (c.blocks, c.path.as_deref(), c.turns),
            (Some(3), Some("0,3,0"), false)
        );
        let recording =
            controller(AT, TURN_CONTROLLER, &meta(&[("status", "Recording...")])).unwrap();
        assert_eq!((recording.blocks, recording.turns), (None, true));
        assert!(controller(AT, "default:stone", &meta(&[])).is_none());
    }
}
