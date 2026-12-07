//! TA5 teleport blocks: two blocks of the same kind, up to 500 nodes
//! apart, that pass items (the tube block) or liquids (the pipe block)
//! between them.
//!
//! A new block is not connected, and its form is the pairing form. One
//! block, the server, is given a name; the other, the client, chooses that
//! name from the names that wait, once. Pairing takes 30 experience
//! points of the player ([`Techage::offer_teleport`] and
//! [`Techage::connect_teleport`] say if there are too few). A connected block
//! is a machine like others: it needs power (12 ku) and is started with
//! its form's button.

use ferris_luanti_proto::formspec::Element;
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::V3s16;

use super::super::{ModError, NODE_FORM, field, flatten, read_in};
use super::Techage;
use crate::client::ClientError;
use crate::command::ReplyTiming;
use crate::session::AuthProvider;

/// The TA5 teleport block for items.
pub const TELE_TUBE: &str = "techage:ta5_tele_tube";

/// The TA5 teleport block for liquids.
pub const TELE_PIPE: &str = "techage:ta5_tele_pipe";

/// The button that saves the pairing form.
const SAVE: &str = "save";

/// A teleport block, as the client sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Teleport {
    /// Where it is.
    pub pos: V3s16,
    /// Whether it moves liquids (the pipe block), not items.
    pub liquids: bool,
    /// The name it was given, if it is a server (or was).
    pub name: Option<String>,
    /// Where the block it is paired with is. `None` until it is paired.
    pub peer: Option<V3s16>,
    /// What the block says about its connection.
    pub status: String,
}

/// The teleport block at `pos`, a node named `name` with `metadata`.
pub fn teleport(pos: V3s16, name: &str, metadata: &NodeMetadata) -> Option<Teleport> {
    if name != TELE_TUBE && name != TELE_PIPE {
        return None;
    }
    Some(Teleport {
        pos,
        liquids: name == TELE_PIPE,
        name: field(metadata, "conn_name")
            .filter(|n| !n.is_empty())
            .map(str::to_string),
        peer: field(metadata, "tele_peer_pos").and_then(position),
        status: field(metadata, "tele_status")
            .unwrap_or_default()
            .to_string(),
    })
}

/// A position as Luanti writes it, `(x,y,z)`.
fn position(text: &str) -> Option<V3s16> {
    let mut parts = text.trim().strip_prefix('(')?.strip_suffix(')')?.split(',');
    let mut next = || parts.next()?.trim().parse::<f32>().ok();
    let (x, y, z) = (next()?, next()?, next()?);
    #[allow(clippy::cast_possible_truncation)]
    Some(V3s16 {
        x: x.round() as i16,
        y: y.round() as i16,
        z: z.round() as i16,
    })
}

impl<A: AuthProvider> Techage<'_, A> {
    /// The teleport block at `pos`. `None` if the client has none there.
    #[must_use]
    pub fn teleport(&self, pos: V3s16) -> Option<Teleport> {
        read_in(self.client.session(), pos, teleport)
    }

    /// Gives the unpaired block at `pos` the name `name`, as a player does
    /// in its form, so that another block can be paired with it. Returns
    /// the block once it has the name.
    pub async fn offer_teleport(
        &mut self,
        pos: V3s16,
        name: &str,
    ) -> Result<Teleport, ClientError> {
        let block = self.teleport(pos).ok_or(ModError::NotAvailable)?;
        if block.peer.is_some() {
            return Err(ModError::NotAvailable.into());
        }
        let mut form = self
            .client
            .session()
            .node_formspec(pos)
            .ok_or(ModError::NotAvailable)?;
        if !form.set_text("conn_name", name) {
            return Err(ModError::NotAvailable.into());
        }
        let mut answer = form.press(SAVE).ok_or(ModError::NotAvailable)?;
        // with no names waiting the dropdown has only its empty choice, which
        // the block takes for "no remote": without the field it would take
        // the save for a client's
        answer.fields.entry("remote_name".to_string()).or_default();
        self.client
            .send_node_fields(pos, NODE_FORM, &answer)
            .await?;
        let wanted = Some(name.to_string());
        self.wait_for_teleport(pos, |t| t.name == wanted).await
    }

    /// Pairs the unpaired block at `pos` with the one named `name` (see
    /// [`offer_teleport`](Self::offer_teleport)). Returns the block once it
    /// is paired. [`ModError::NoAnswer`] if the name does not wait, or the
    /// player has too few experience points (the block's status says).
    pub async fn connect_teleport(
        &mut self,
        pos: V3s16,
        name: &str,
    ) -> Result<Teleport, ClientError> {
        let block = self.teleport(pos).ok_or(ModError::NotAvailable)?;
        if block.peer.is_some() {
            return Err(ModError::NotAvailable.into());
        }
        // the choices are made when the form is, so a right click makes it
        // again, with the names that wait now
        self.client.right_click(pos).await?;
        let limit = ReplyTiming::default().limit;
        self.client
            .wait_until(limit, |s| {
                s.node_formspec(pos).is_some_and(|f| {
                    choices(f.formspec().elements.as_slice()).contains(&name.to_string())
                })
            })
            .await?;
        let mut form = self
            .client
            .session()
            .node_formspec(pos)
            .ok_or(ModError::NotAvailable)?;
        let index = choices(form.formspec().elements.as_slice())
            .iter()
            .position(|c| c == name)
            .ok_or(ModError::NotAvailable)?;
        let chosen = form
            .select_item("remote_name", index + 1)
            .ok_or(ModError::NotAvailable)?;
        self.client
            .send_node_fields(pos, NODE_FORM, &chosen)
            .await?;
        let answer = form.press(SAVE).ok_or(ModError::NotAvailable)?;
        self.client
            .send_node_fields(pos, NODE_FORM, &answer)
            .await?;
        self.wait_for_teleport(pos, |t| t.peer.is_some()).await
    }

    /// Waits until the teleport block at `pos` is as `done` says, as the
    /// client sees it. [`ModError::NoAnswer`] if it is not in time.
    pub async fn wait_for_teleport(
        &mut self,
        pos: V3s16,
        done: impl Fn(&Teleport) -> bool,
    ) -> Result<Teleport, ClientError> {
        self.client
            .wait_until(ReplyTiming::default().limit, |s| {
                read_in(s, pos, teleport).is_some_and(|t| done(&t))
            })
            .await?;
        self.teleport(pos).ok_or_else(|| ModError::NoAnswer.into())
    }
}

/// The names the pairing form's dropdown offers.
fn choices(elements: &[Element]) -> Vec<String> {
    let mut all = Vec::new();
    flatten(elements, &mut all);
    all.into_iter()
        .find_map(|e| match e {
            Element::Dropdown { name, items, .. } if name == "remote_name" => Some(items.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: V3s16 = V3s16 { x: 1, y: 2, z: 3 };

    fn metadata(fields: &[(&str, &str)]) -> NodeMetadata {
        let mut metadata = NodeMetadata::default();
        for (name, value) in fields {
            metadata
                .fields
                .insert((*name).to_string(), value.as_bytes().to_vec());
        }
        metadata
    }

    #[test]
    fn an_unpaired_block_has_no_peer() {
        let block = teleport(
            AT,
            TELE_TUBE,
            &metadata(&[("tele_status", "not connected"), ("tele_peer_pos", "")]),
        )
        .unwrap();
        assert_eq!(block.peer, None);
        assert_eq!(block.name, None);
        assert!(!block.liquids);
    }

    #[test]
    fn a_paired_block_knows_its_peer() {
        let block = teleport(
            AT,
            TELE_PIPE,
            &metadata(&[("conn_name", "a"), ("tele_peer_pos", "(40,5,-7)")]),
        )
        .unwrap();
        assert_eq!(block.peer, Some(V3s16 { x: 40, y: 5, z: -7 }));
        assert_eq!(block.name.as_deref(), Some("a"));
        assert!(block.liquids);
    }

    #[test]
    fn other_nodes_are_no_teleport_blocks() {
        assert!(teleport(AT, "default:stone", &metadata(&[])).is_none());
    }
}
