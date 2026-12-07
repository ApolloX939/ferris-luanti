//! Items lying in the world, and picking them up as a player does: by
//! punching them.
//!
//! A dropped item is an entity (`__builtin:item`), but the server does not
//! send an entity's name; it is known by what it shows, its `wield_item`
//! property, which is its item string (such as `default:gravel 2`).

use std::collections::HashSet;
use std::time::Duration;

use ferris_luanti_proto::wire::{V3f, V3s16};

use super::{Client, ClientError};
use crate::path::feet_node;
use crate::session::AuthProvider;
use crate::world::{ActiveObject, World};

/// How long the server has to take a punched item away.
const PICK_UP_WAIT: Duration = Duration::from_secs(3);

/// An item lying in the world.
#[derive(Debug, Clone, PartialEq)]
pub struct DroppedItem {
    /// The object's id.
    pub id: u16,
    /// The item's name, such as `default:gravel`.
    pub name: String,
    /// How many.
    pub count: u16,
    /// Where it is, in nodes.
    pub position: V3f,
}

impl DroppedItem {
    /// The node it is in.
    pub fn node(&self) -> V3s16 {
        let r = |v: f32| (v + 0.5).floor() as i16;
        V3s16 {
            x: r(self.position.x),
            y: r(self.position.y),
            z: r(self.position.z),
        }
    }
}

/// The item `object` is, if it is a dropped item: not a player, shown as an
/// item (the `wielditem` or `item` visual) with an item string.
pub fn dropped_item(object: &ActiveObject) -> Option<DroppedItem> {
    let properties = object.properties.as_ref()?;
    if object.is_player
        || properties.wield_item.is_empty()
        || !matches!(properties.visual.as_str(), "wielditem" | "item")
    {
        return None;
    }
    let mut words = properties.wield_item.split_whitespace();
    let name = words.next()?.to_string();
    let count = words.next().map_or(Some(1), |c| c.parse().ok())?;
    Some(DroppedItem {
        id: object.id,
        name,
        count,
        position: object.position,
    })
}

/// The dropped items within `radius` nodes of `near`, nearest first.
pub fn dropped_items_near(world: &World, near: V3f, radius: f32) -> Vec<DroppedItem> {
    let distance = |p: V3f| {
        let (dx, dy, dz) = (p.x - near.x, p.y - near.y, p.z - near.z);
        (dx * dx + dy * dy + dz * dz).sqrt()
    };
    let mut items: Vec<DroppedItem> = world
        .objects()
        .filter_map(dropped_item)
        .filter(|item| distance(item.position) <= radius)
        .collect();
    items.sort_by(|a, b| distance(a.position).total_cmp(&distance(b.position)));
    items
}

impl<A: AuthProvider> Client<A> {
    /// Picks up `item` as a player does: walks within reach of it (never
    /// standing in `keep_clear`) and punches it, and waits for the server
    /// to take it away, which it does once the player has room for it.
    pub async fn pick_up(
        &mut self,
        item: &DroppedItem,
        keep_clear: &HashSet<V3s16>,
    ) -> Result<(), ClientError> {
        let target = item.node();
        // the player's feet may be where the item lies
        if self
            .session
            .player()
            .position()
            .and_then(feet_node)
            .is_none_or(|feet| feet != target)
        {
            self.come_within_reach(target, keep_clear).await?;
        }
        self.punch(item.id).await?;
        let id = item.id;
        self.wait_until(PICK_UP_WAIT, |s| s.world().object(id).is_none())
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferris_luanti_proto::object::{ObjectInit, ObjectProperties};

    fn object(id: u16, visual: &str, wield_item: &str, x: f32) -> ActiveObject {
        let init = ObjectInit {
            name: String::new(),
            is_player: false,
            id,
            // in tenths of a node
            position: V3f {
                x: x * 10.0,
                y: 0.0,
                z: 0.0,
            },
            rotation: V3f::default(),
            hp: 1,
            messages: vec![],
        };
        let mut object = ActiveObject::from_init(id, &init);
        object.properties = Some(ObjectProperties {
            visual: visual.into(),
            wield_item: wield_item.into(),
            ..ObjectProperties::default()
        });
        object
    }

    #[test]
    fn a_dropped_item_is_known_by_what_it_shows() {
        let gravel = dropped_item(&object(7, "wielditem", "default:gravel 2", 1.4)).unwrap();
        assert_eq!(
            (gravel.id, gravel.name.as_str(), gravel.count),
            (7, "default:gravel", 2)
        );
        assert_eq!(gravel.node(), V3s16 { x: 1, y: 0, z: 0 });
        let one = dropped_item(&object(8, "item", "default:flint", 0.0)).unwrap();
        assert_eq!(one.count, 1);
        assert!(dropped_item(&object(9, "mesh", "default:gravel", 0.0)).is_none());
        assert!(dropped_item(&object(9, "wielditem", "", 0.0)).is_none());
    }
}
