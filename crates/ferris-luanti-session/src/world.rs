//! The client's copy of the map.
//!
//! [`World`] holds the map blocks the server has sent and answers questions
//! about nodes at positions. It is plain data with no I/O: the
//! [`Session`](crate::session::Session) updates it as messages arrive, and
//! programs read it through [`Session::world`](crate::session::Session::world).
//!
//! The server sends only the blocks near the player, so most of the world is
//! unknown: [`World::node`] returns `None` for a position whose block has not
//! been received, which is different from air. A block the server stops
//! sending is not removed by itself; see [`World::remove_block`] and the note
//! on memory there.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ferris_luanti_proto::content::CONTENT_AIR;
use ferris_luanti_proto::map::{MapBlock, Node, block_pos_of};
use ferris_luanti_proto::message::BS;
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::object::{
    Animation, Attachment, BoneOverride, ObjectCommand, ObjectInit, ObjectProperties,
    PhysicsOverride, PositionUpdate, Sprite, TrackId,
};
use ferris_luanti_proto::wire::{V3f, V3s16};

/// The six neighboring directions, in the order [`World::neighbors`]
/// returns them: +x, -x, +y, -y, +z, -z.
pub const DIRECTIONS: [V3s16; 6] = [
    V3s16 { x: 1, y: 0, z: 0 },
    V3s16 { x: -1, y: 0, z: 0 },
    V3s16 { x: 0, y: 1, z: 0 },
    V3s16 { x: 0, y: -1, z: 0 },
    V3s16 { x: 0, y: 0, z: 1 },
    V3s16 { x: 0, y: 0, z: -1 },
];

/// The position `offset` away from `p`, or `None` if it leaves the range a
/// position can represent.
pub fn offset(p: V3s16, offset: V3s16) -> Option<V3s16> {
    Some(V3s16 {
        x: p.x.checked_add(offset.x)?,
        y: p.y.checked_add(offset.y)?,
        z: p.z.checked_add(offset.z)?,
    })
}

/// A thing in the world that is not a node: a player, a mob, a dropped item.
/// The server calls these active objects and sends the ones near the
/// player. The local player's own object is among them.
///
/// Positions are in **nodes**, like [`Player`](crate::player::Player)'s. Ferris Luanti
/// does not move an object between updates: the position is where the server
/// last said it was, and `velocity` and `acceleration` are there for a
/// program that wants to extrapolate.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ActiveObject {
    /// The id the server knows it by. Ids are reused after an object is
    /// removed.
    pub id: u16,
    /// A player's name, or the registered name of an entity (such as
    /// `__builtin:item`).
    pub name: String,
    /// Whether it is a player.
    pub is_player: bool,
    /// Where it is, in nodes.
    pub position: V3f,
    /// Nodes per second.
    pub velocity: V3f,
    /// Nodes per second squared.
    pub acceleration: V3f,
    /// Pitch, yaw and roll in degrees (x, y, z).
    pub rotation: V3f,
    /// Health points as of the last time the server said.
    pub hp: u16,
    /// Its properties, once the server has sent them (it normally does
    /// along with the announcement).
    pub properties: Option<ObjectProperties>,
    /// What it is attached to, if anything.
    pub attachment: Option<Attachment>,
    /// The animation tracks that are playing. A server before 5.17 uses
    /// track number 0 only.
    #[cfg_attr(feature = "serde", serde(with = "tracks"))]
    pub animations: BTreeMap<TrackId, Animation>,
    /// Bones the server has moved, by name.
    pub bones: BTreeMap<String, BoneOverride>,
    /// The texture modifier on the whole object, empty for none.
    pub texture_modifier: String,
    /// The sprite sheet animation, if the server has set one.
    pub sprite: Option<Sprite>,
    /// The ids of the objects attached to this one, as far as the server has
    /// said. One may not be a known object (yet).
    pub children: BTreeSet<u16>,
    /// Its armor groups (name and rating), as the server last sent them.
    pub armor_groups: Vec<(String, i16)>,
    /// The physics override the server set. Only the player's own object
    /// gets one.
    pub physics_override: Option<PhysicsOverride>,
}

fn nodes(v: V3f) -> V3f {
    V3f {
        x: v.x / BS,
        y: v.y / BS,
        z: v.z / BS,
    }
}

/// An object's animations in JSON, as a list of pairs: the keys of a JSON
/// object can only be text, and a track is a number or a name.
#[cfg(feature = "serde")]
mod tracks {
    use std::collections::BTreeMap;

    use ferris_luanti_proto::object::{Animation, TrackId};
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(
        tracks: &BTreeMap<TrackId, Animation>,
        to: S,
    ) -> Result<S::Ok, S::Error> {
        to.collect_seq(tracks)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        from: D,
    ) -> Result<BTreeMap<TrackId, Animation>, D::Error> {
        let pairs = Vec::<(TrackId, Animation)>::deserialize(from)?;
        Ok(pairs.into_iter().collect())
    }
}

impl ActiveObject {
    /// An object the server announced, from its initialization data.
    pub(crate) fn from_init(id: u16, init: &ObjectInit) -> Self {
        Self {
            id,
            name: init.name.clone(),
            is_player: init.is_player,
            position: nodes(init.position),
            velocity: V3f::default(),
            acceleration: V3f::default(),
            rotation: init.rotation,
            hp: init.hp,
            properties: None,
            attachment: None,
            animations: BTreeMap::new(),
            bones: BTreeMap::new(),
            texture_modifier: String::new(),
            sprite: None,
            children: BTreeSet::new(),
            armor_groups: Vec::new(),
            physics_override: None,
        }
    }

    /// An object whose initialization data could not be read. Luanti's
    /// release builds keep such an object too (`addActiveObject` catches the
    /// error and registers it anyway), so later messages still find it.
    pub(crate) fn unknown(id: u16) -> Self {
        Self {
            id,
            name: String::new(),
            is_player: false,
            position: V3f::default(),
            velocity: V3f::default(),
            acceleration: V3f::default(),
            rotation: V3f::default(),
            hp: 0,
            properties: None,
            attachment: None,
            animations: BTreeMap::new(),
            bones: BTreeMap::new(),
            texture_modifier: String::new(),
            sprite: None,
            children: BTreeSet::new(),
            armor_groups: Vec::new(),
            physics_override: None,
        }
    }

    /// Applies a command that changes the object other than its position.
    /// Returns whether it changed the object (`UpdatePosition`, commands
    /// Ferris Luanti does not read and changes to a track that is not playing do
    /// not). [`World`] keeps the parents' lists of children.
    pub(crate) fn apply(&mut self, command: ObjectCommand) -> bool {
        match command {
            ObjectCommand::SetProperties(p) => self.properties = Some(*p),
            ObjectCommand::Punched { hp } => self.hp = hp,
            ObjectCommand::ArmorGroups(groups) => self.armor_groups = groups,
            ObjectCommand::SetAnimation { track, animation } => {
                self.animations.insert(track, animation);
            }
            ObjectCommand::SetAnimationSpeed { track, fps } => {
                match self.animations.get_mut(&track) {
                    Some(animation) => animation.fps = fps,
                    None => return false,
                }
            }
            ObjectCommand::StopAnimation { track } => {
                return self.animations.remove(&track).is_some();
            }
            ObjectCommand::SetBone { bone, change } => {
                self.bones.insert(bone, change);
            }
            ObjectCommand::SetTextureModifier(modifier) => self.texture_modifier = modifier,
            ObjectCommand::SetSprite(sprite) => self.sprite = Some(sprite),
            ObjectCommand::SpawnInfant { child, .. } => return self.children.insert(child),
            ObjectCommand::SetPhysicsOverride(p) => self.physics_override = Some(p),
            // a parent of 0 means detached (`setAttachment`)
            ObjectCommand::AttachTo(a) => self.attachment = (a.parent != 0).then_some(a),
            // a position, a command Ferris Luanti does not read, and any it learns later
            _ => return false,
        }
        true
    }

    /// The id of what it is attached to, 0 for nothing.
    fn parent(&self) -> u16 {
        self.attachment.as_ref().map_or(0, |a| a.parent)
    }

    pub(crate) fn apply_position(&mut self, update: &PositionUpdate) {
        self.position = nodes(update.position);
        self.velocity = nodes(update.velocity);
        self.acceleration = nodes(update.acceleration);
        self.rotation = update.rotation;
    }
}

/// A rotation as the rows of its matrix, and a position: where an object is
/// and which way it faces, in the world.
type Transform = ([[f32; 3]; 3], V3f);

/// The longest chain of attachments followed; a longer one (or a loop, which
/// Luanti refuses to make) leaves the object where it says it is.
const MAX_ATTACHMENT_DEPTH: u8 = 16;

fn multiply(a: &[[f32; 3]; 3], b: &[[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}

fn rotate(r: &[[f32; 3]; 3], v: V3f) -> V3f {
    V3f {
        x: r[0][0] * v.x + r[0][1] * v.y + r[0][2] * v.z,
        y: r[1][0] * v.x + r[1][1] * v.y + r[1][2] * v.z,
        z: r[2][0] * v.x + r[2][1] * v.y + r[2][2] * v.z,
    }
}

/// How an object's own rotation (pitch, yaw, roll in degrees, as in
/// `ActiveObject::rotation`) turns things: `setPitchYawRollRad` in Luanti's
/// `util/numeric.cpp`, which client and server give the angles negated. The rows are what its matrix's elements 0, 4, 8; 1, 5,
/// 9 and 2, 6, 10 make.
fn pitch_yaw_roll(rotation: V3f) -> [[f32; 3]; 3] {
    let (a1, a2, a3) = (
        f64::from(-rotation.z.to_radians()),
        f64::from(-rotation.x.to_radians()),
        f64::from(-rotation.y.to_radians()),
    );
    let (c1, s1, c2, s2, c3, s3) = (a1.cos(), a1.sin(), a2.cos(), a2.sin(), a3.cos(), a3.sin());
    let m = |v: f64| v as f32;
    [
        [
            m(s1 * s2 * s3 + c1 * c3),
            m(c1 * s2 * s3 - s1 * c3),
            m(c2 * s3),
        ],
        [m(s1 * c2), m(c1 * c2), m(-s2)],
        [
            m(s1 * s2 * c3 - c1 * s3),
            m(c1 * s2 * c3 + s1 * s3),
            m(c2 * c3),
        ],
    ]
}

/// The rotation of an attachment (`CMatrix4::setRotationRadians` in Irrlicht,
/// which Luanti uses for it): pitch, yaw and roll in degrees.
fn euler(rotation: V3f) -> [[f32; 3]; 3] {
    let (p, y, r) = (
        f64::from(rotation.x.to_radians()),
        f64::from(rotation.y.to_radians()),
        f64::from(rotation.z.to_radians()),
    );
    let (cp, sp, cy, sy, cr, sr) = (p.cos(), p.sin(), y.cos(), y.sin(), r.cos(), r.sin());
    let m = |v: f64| v as f32;
    [
        [
            m(cy * cr),
            m(sp * sy * cr - cp * sr),
            m(cp * sy * cr + sp * sr),
        ],
        [
            m(cy * sr),
            m(sp * sy * sr + cp * cr),
            m(cp * sy * sr - sp * cr),
        ],
        [m(-sy), m(sp * cy), m(cp * cy)],
    ]
}

/// A node's metadata in a block, if it has any: empty metadata is none.
fn carried(block: &MapBlock, at: V3s16) -> Option<&NodeMetadata> {
    block.metadata(at).filter(|m| !m.is_empty())
}

/// How a block the server sent again differs from the one there was.
#[derive(Debug, Default)]
pub(crate) struct BlockChanges {
    /// The nodes that differ, with what they are now.
    pub(crate) nodes: Vec<(V3s16, Node)>,
    /// The nodes whose metadata differs.
    pub(crate) metadata: Vec<V3s16>,
}

/// The map blocks, the objects and the player names received so far.
#[derive(Debug, Default)]
pub struct World {
    blocks: HashMap<V3s16, MapBlock>,
    objects: HashMap<u16, ActiveObject>,
    players: BTreeSet<String>,
}

impl World {
    /// An empty world.
    pub fn new() -> Self {
        Self::default()
    }

    /// The block at a block position (not a node position).
    pub fn block(&self, pos: V3s16) -> Option<&MapBlock> {
        self.blocks.get(&pos)
    }

    /// Every loaded block with its position, in no particular order.
    pub fn blocks(&self) -> impl Iterator<Item = (V3s16, &MapBlock)> {
        self.blocks.iter().map(|(&pos, block)| (pos, block))
    }

    /// How many blocks are loaded.
    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }

    /// Whether the block containing node position `p` is loaded.
    pub fn is_loaded(&self, p: V3s16) -> bool {
        self.blocks.contains_key(&block_pos_of(p))
    }

    /// The node at `p`, or `None` if its block has not been received.
    pub fn node(&self, p: V3s16) -> Option<Node> {
        self.blocks.get(&block_pos_of(p)).map(|block| block.node(p))
    }

    /// The six nodes next to `p`, in [`DIRECTIONS`] order. An entry is `None`
    /// where that neighbor's block is not loaded.
    pub fn neighbors(&self, p: V3s16) -> [Option<Node>; 6] {
        DIRECTIONS.map(|d| offset(p, d).and_then(|q| self.node(q)))
    }

    /// Stores a block, replacing any earlier one at that position (the server
    /// resends a block when it changes).
    pub fn insert_block(&mut self, pos: V3s16, block: MapBlock) {
        self.blocks.insert(pos, block);
    }

    /// Puts a block the server sent in place of what was there, and returns
    /// what differs from that: nothing if the block is new.
    pub(crate) fn replace_block(&mut self, pos: V3s16, block: MapBlock) -> BlockChanges {
        let mut changes = BlockChanges::default();
        let Some(old) = self.blocks.insert(pos, block) else {
            return changes;
        };
        let new = &self.blocks[&pos];
        let first = |c: i16| c.wrapping_mul(16);
        for z in 0..16 {
            for y in 0..16 {
                for x in 0..16 {
                    let at = V3s16 {
                        x: first(pos.x).wrapping_add(x),
                        y: first(pos.y).wrapping_add(y),
                        z: first(pos.z).wrapping_add(z),
                    };
                    let node = new.node(at);
                    if node != old.node(at) {
                        changes.nodes.push((at, node));
                    }
                    if carried(new, at) != carried(&old, at) {
                        changes.metadata.push(at);
                    }
                }
            }
        }
        changes
    }

    /// Forgets a block and returns it.
    ///
    /// The server sends every block within its view range and Ferris Luanti keeps
    /// them all, at about 16 KB each. A long-running program that moves a
    /// lot can drop blocks it no longer needs with this. Luanti's own client
    /// also tells the server (`TOSERVER_DELETEDBLOCKS`) so that it will send
    /// the block again if the player returns; Ferris Luanti does not yet.
    pub fn remove_block(&mut self, pos: V3s16) -> Option<MapBlock> {
        self.blocks.remove(&pos)
    }

    /// Replaces the node at `p`. Returns false, changing nothing, if its
    /// block is not loaded (Luanti's client ignores such changes too).
    pub fn set_node(&mut self, p: V3s16, node: Node) -> bool {
        match self.blocks.get_mut(&block_pos_of(p)) {
            Some(block) => {
                block.set_node(p, node);
                true
            }
            None => false,
        }
    }

    /// The metadata of the node at `p` (a chest's inventory, a sign's text),
    /// if the node has any and its block is loaded.
    pub fn metadata(&self, p: V3s16) -> Option<&NodeMetadata> {
        self.blocks.get(&block_pos_of(p))?.metadata(p)
    }

    /// Sets the metadata of the node at `p`. Returns false, changing
    /// nothing, if its block is not loaded.
    pub(crate) fn set_metadata(&mut self, p: V3s16, metadata: NodeMetadata) -> bool {
        match self.blocks.get_mut(&block_pos_of(p)) {
            Some(block) => {
                block.set_metadata(p, metadata);
                true
            }
            None => false,
        }
    }

    pub(crate) fn remove_metadata(&mut self, p: V3s16) {
        if let Some(block) = self.blocks.get_mut(&block_pos_of(p)) {
            block.remove_metadata(p);
        }
    }

    /// The object with this id, if the server has announced it and not
    /// removed it since.
    pub fn object(&self, id: u16) -> Option<&ActiveObject> {
        self.objects.get(&id)
    }

    /// Where an object is in the world, in nodes. For an object attached to
    /// another (`ActiveObject::attachment`) that is the parent's position
    /// moved by the attachment's offset, turned the way the parent faces, all
    /// the way up the chain; the bone it is attached to is not looked at, so
    /// that offset is from the parent's origin. Otherwise it is the
    /// object's own `position`. `None` for an unknown object.
    pub fn position_of(&self, id: u16) -> Option<V3f> {
        Some(self.transform_of(id, 0)?.1)
    }

    fn transform_of(&self, id: u16, depth: u8) -> Option<Transform> {
        let object = self.objects.get(&id)?;
        if depth < MAX_ATTACHMENT_DEPTH
            && let Some(a) = &object.attachment
        {
            // an attachment to an object not known (yet) does not apply
            if let Some((r, t)) = self.transform_of(a.parent, depth + 1) {
                let local = nodes(a.position);
                let offset = rotate(&r, local);
                return Some((
                    multiply(&r, &euler(a.rotation)),
                    V3f {
                        x: t.x + offset.x,
                        y: t.y + offset.y,
                        z: t.z + offset.z,
                    },
                ));
            }
        }
        Some((pitch_yaw_roll(object.rotation), object.position))
    }

    /// Every known object, in no particular order.
    pub fn objects(&self) -> impl Iterator<Item = &ActiveObject> {
        self.objects.values()
    }

    /// The known player object with this name, if it is in range. (The
    /// [player list](Self::players) also has players that are out of range.)
    pub fn player_object(&self, name: &str) -> Option<&ActiveObject> {
        self.objects
            .values()
            .find(|o| o.is_player && o.name == name)
    }

    /// The names of the players on the server, as the server's player list
    /// has them. This includes players too far away to have an object.
    pub fn players(&self) -> &BTreeSet<String> {
        &self.players
    }

    /// Stores an object. Returns false, changing nothing, if the id is
    /// already in use (Luanti's client refuses a duplicate id too).
    pub(crate) fn add_object(&mut self, object: ActiveObject) -> bool {
        match self.objects.entry(object.id) {
            std::collections::hash_map::Entry::Occupied(_) => false,
            std::collections::hash_map::Entry::Vacant(v) => {
                let (id, parent) = (object.id, object.parent());
                v.insert(object);
                self.move_child(id, 0, parent);
                true
            }
        }
    }

    pub(crate) fn remove_object(&mut self, id: u16) -> bool {
        match self.objects.remove(&id) {
            Some(object) => {
                self.move_child(id, object.parent(), 0);
                true
            }
            None => false,
        }
    }

    /// Applies a command to a known object, as [`ActiveObject::apply`] does,
    /// and keeps its parents' lists of children right.
    pub(crate) fn apply_to_object(&mut self, id: u16, command: ObjectCommand) -> bool {
        let Some(object) = self.objects.get_mut(&id) else {
            return false;
        };
        let before = object.parent();
        let changed = object.apply(command);
        let after = object.parent();
        self.move_child(id, before, after);
        changed
    }

    /// Takes `child` off one parent's list and puts it on another's; 0 is no
    /// parent, and a parent that is not known keeps no list.
    fn move_child(&mut self, child: u16, from: u16, to: u16) {
        if from == to {
            return;
        }
        if let Some(parent) = self.objects.get_mut(&from) {
            parent.children.remove(&child);
        }
        if let Some(parent) = self.objects.get_mut(&to) {
            parent.children.insert(child);
        }
    }

    pub(crate) fn object_mut(&mut self, id: u16) -> Option<&mut ActiveObject> {
        self.objects.get_mut(&id)
    }

    pub(crate) fn add_player_names(&mut self, names: impl IntoIterator<Item = String>) {
        self.players.extend(names);
    }

    pub(crate) fn remove_player_names(&mut self, names: &[String]) {
        for n in names {
            self.players.remove(n);
        }
    }

    /// Replaces the node at `p` with air, as `TOCLIENT_REMOVENODE` does.
    /// Returns false if its block is not loaded.
    pub fn remove_node(&mut self, p: V3s16) -> bool {
        self.set_node(p, Node::new(CONTENT_AIR))
    }
}

/// An item lying in the world.
///
/// A dropped item is an entity (`__builtin:item`), but the server does not
/// send an entity's name; it is known by what it shows, its `wield_item`
/// property, which is its item string (such as `default:gravel 2`).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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

#[cfg(test)]
mod tests {
    use super::*;
    use ferris_luanti_proto::object::ObjectProperties;
    #[cfg(feature = "serde")]
    use ferris_luanti_proto::wire::V2f;

    fn v(x: i16, y: i16, z: i16) -> V3s16 {
        V3s16 { x, y, z }
    }

    fn stone() -> Node {
        Node {
            content: 7,
            param1: 1,
            param2: 2,
        }
    }

    fn object_at(id: u16, x: f32, y: f32, z: f32, yaw: f32) -> ActiveObject {
        let mut o = ActiveObject::unknown(id);
        o.position = V3f { x, y, z };
        o.rotation = V3f {
            x: 0.0,
            y: yaw,
            z: 0.0,
        };
        o
    }

    fn attach(o: &mut ActiveObject, parent: u16, x: f32, y: f32, z: f32) {
        o.attachment = Some(Attachment {
            parent,
            bone: String::new(),
            position: V3f { x, y, z },
            rotation: V3f::default(),
            force_visible: false,
        });
    }

    fn near(a: V3f, x: f32, y: f32, z: f32) -> bool {
        (a.x - x).abs() < 1e-4 && (a.y - y).abs() < 1e-4 && (a.z - z).abs() < 1e-4
    }

    #[test]
    fn an_attached_object_is_where_its_parent_puts_it() {
        let mut w = World::new();
        assert_eq!(w.position_of(1), None);
        w.add_object(object_at(1, 10.0, 5.0, 0.0, 0.0));
        let mut child = object_at(2, 99.0, 99.0, 99.0, 0.0);
        // 10 wire units (one node) along z, in the parent's frame
        attach(&mut child, 1, 0.0, 10.0, 10.0);
        w.add_object(child);
        // a parent that faces yaw 0 does not turn it
        assert!(near(w.position_of(2).unwrap(), 10.0, 6.0, 1.0));
        // unattached objects are where they say
        assert!(near(w.position_of(1).unwrap(), 10.0, 5.0, 0.0));
        // yaw 90 faces -x, and what is in front goes with it
        w.object_mut(1).unwrap().rotation.y = 90.0;
        assert!(
            near(w.position_of(2).unwrap(), 9.0, 6.0, 0.0),
            "{:?}",
            w.position_of(2)
        );
        // pitch and roll are turned the same way round as yaw
        w.object_mut(1).unwrap().rotation = V3f {
            x: 90.0,
            y: 0.0,
            z: 0.0,
        };
        let at = w.position_of(2).unwrap();
        assert!(near(at, 10.0, 6.0, -1.0), "{at:?}");
    }

    #[test]
    fn attachments_chain_and_a_missing_or_looping_parent_is_ignored() {
        let mut w = World::new();
        w.add_object(object_at(1, 0.0, 0.0, 0.0, 0.0));
        let mut b = object_at(2, 0.0, 0.0, 0.0, 0.0);
        attach(&mut b, 1, 10.0, 0.0, 0.0);
        w.add_object(b);
        let mut c = object_at(3, 0.0, 0.0, 0.0, 0.0);
        attach(&mut c, 2, 0.0, 0.0, 10.0);
        w.add_object(c);
        assert!(near(w.position_of(3).unwrap(), 1.0, 0.0, 1.0));
        // a child of an object that is not known is where it says it is
        let mut d = object_at(4, 7.0, 8.0, 9.0, 0.0);
        attach(&mut d, 77, 10.0, 10.0, 10.0);
        w.add_object(d);
        assert!(near(w.position_of(4).unwrap(), 7.0, 8.0, 9.0));
        // objects attached to each other (which Luanti does not allow) give
        // some position and do not hang
        let mut e = object_at(5, 1.0, 1.0, 1.0, 0.0);
        let mut f = object_at(6, 2.0, 2.0, 2.0, 0.0);
        attach(&mut e, 6, 10.0, 0.0, 0.0);
        attach(&mut f, 5, 10.0, 0.0, 0.0);
        w.add_object(e);
        w.add_object(f);
        assert!(w.position_of(5).is_some());
    }

    #[test]
    fn unknown_positions_are_none_not_air() {
        let w = World::new();
        assert_eq!(w.node(v(0, 0, 0)), None);
        assert!(!w.is_loaded(v(0, 0, 0)));
        assert_eq!(w.block_count(), 0);
        assert_eq!(w.neighbors(v(0, 0, 0)), [None; 6]);
    }

    #[test]
    fn nodes_are_found_through_their_blocks() {
        let mut w = World::new();
        let mut block = MapBlock::filled(Node::new(CONTENT_AIR));
        block.set_node(v(3, 4, 5), stone());
        w.insert_block(v(0, 0, 0), block);
        // block (-1, 0, 0) too, with a marker at its last x column
        let mut left = MapBlock::filled(Node::new(CONTENT_AIR));
        left.set_node(v(15, 4, 5), Node::new(9));
        w.insert_block(v(-1, 0, 0), left);

        assert_eq!(w.node(v(3, 4, 5)), Some(stone()));
        assert_eq!(w.node(v(3, 4, 6)), Some(Node::new(CONTENT_AIR)));
        assert_eq!(w.node(v(-1, 4, 5)), Some(Node::new(9)));
        assert_eq!(w.node(v(16, 4, 5)), None, "block (1,0,0) is not loaded");
        assert_eq!(w.node(v(3, 16, 5)), None);
        assert!(w.is_loaded(v(15, 15, 15)) && !w.is_loaded(v(16, 0, 0)));
    }

    #[test]
    fn neighbors_cross_block_borders_and_the_edge_of_the_loaded_area() {
        let mut w = World::new();
        let mut block = MapBlock::filled(Node::new(CONTENT_AIR));
        block.set_node(v(0, 0, 0), stone());
        block.set_node(v(1, 0, 0), Node::new(11));
        w.insert_block(v(0, 0, 0), block);
        let n = w.neighbors(v(0, 0, 0));
        assert_eq!(n[0], Some(Node::new(11)), "+x");
        assert_eq!(n[1], None, "-x is in a block that is not loaded");
        assert_eq!(n[2], Some(Node::new(CONTENT_AIR)), "+y");
        assert_eq!(n[3], None);
        assert_eq!(n[4], Some(Node::new(CONTENT_AIR)), "+z");
        assert_eq!(n[5], None);
    }

    #[test]
    fn positions_at_the_edge_of_the_representable_range_do_not_overflow() {
        let w = World::new();
        assert_eq!(w.neighbors(v(i16::MAX, i16::MAX, i16::MAX)), [None; 6]);
        assert_eq!(w.neighbors(v(i16::MIN, i16::MIN, i16::MIN)), [None; 6]);
        assert_eq!(offset(v(i16::MAX, 0, 0), v(1, 0, 0)), None);
        assert_eq!(offset(v(1, 2, 3), v(-1, -2, -3)), Some(v(0, 0, 0)));
    }

    #[test]
    fn nodes_change_only_where_a_block_is_loaded() {
        let mut w = World::new();
        assert!(!w.set_node(v(1, 1, 1), stone()));
        assert!(!w.remove_node(v(1, 1, 1)));
        w.insert_block(v(0, 0, 0), MapBlock::filled(Node::new(3)));
        assert!(w.set_node(v(1, 1, 1), stone()));
        assert_eq!(w.node(v(1, 1, 1)), Some(stone()));
        assert!(w.remove_node(v(1, 1, 1)));
        assert_eq!(w.node(v(1, 1, 1)), Some(Node::new(CONTENT_AIR)));
        // others are untouched
        assert_eq!(w.node(v(2, 2, 2)), Some(Node::new(3)));
    }

    #[test]
    fn a_resent_block_replaces_the_old_one_and_blocks_can_be_dropped() {
        let mut w = World::new();
        w.insert_block(v(2, 0, 0), MapBlock::filled(Node::new(1)));
        w.insert_block(v(2, 0, 0), MapBlock::filled(Node::new(2)));
        assert_eq!(w.block_count(), 1);
        assert_eq!(w.node(v(32, 0, 0)), Some(Node::new(2)));
        assert_eq!(w.blocks().count(), 1);
        assert!(w.remove_block(v(2, 0, 0)).is_some());
        assert!(w.remove_block(v(2, 0, 0)).is_none());
        assert_eq!(w.node(v(32, 0, 0)), None);
    }

    fn item_object(id: u16, visual: &str, wield_item: &str, x: f32) -> ActiveObject {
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
        let gravel = dropped_item(&item_object(7, "wielditem", "default:gravel 2", 1.4)).unwrap();
        assert_eq!(
            (gravel.id, gravel.name.as_str(), gravel.count),
            (7, "default:gravel", 2)
        );
        assert_eq!(gravel.node(), V3s16 { x: 1, y: 0, z: 0 });
        let one = dropped_item(&item_object(8, "item", "default:flint", 0.0)).unwrap();
        assert_eq!(one.count, 1);
        assert!(dropped_item(&item_object(9, "mesh", "default:gravel", 0.0)).is_none());
        assert!(dropped_item(&item_object(9, "wielditem", "", 0.0)).is_none());
    }

    #[cfg(feature = "serde")]
    #[test]
    fn an_animated_object_comes_back_from_json_as_it_was() {
        let mut object = object_at(7, 1.0, 2.0, 3.0, 90.0);
        let animation = Animation {
            frame_range: V2f { x: 0.0, y: 40.0 },
            fps: 30.0,
            blend: 0.0,
            looping: true,
            priority: 1,
            current_frame: None,
        };
        // JSON has only text for the key of an object, and a track is a
        // number or a name
        object.animations.insert(TrackId::Number(0), animation);
        object
            .animations
            .insert(TrackId::Name("walk".into()), animation);
        let json = serde_json::to_value(&object).unwrap();
        assert_eq!(json["animations"][0][0], serde_json::json!({"Number": 0}));
        assert_eq!(
            serde_json::from_value::<ActiveObject>(json).unwrap(),
            object
        );
    }
}
