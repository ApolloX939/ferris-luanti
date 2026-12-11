//! A copy of a session's state, kept somewhere else.
//!
//! [`Session::snapshot`] writes what a session holds as the messages a server
//! would send to bring about the same state, and a [`Mirror`] takes such
//! messages in, followed by the ones the server goes on sending the session.
//! A viewer watches a bot this way without logging in itself.

use ferris_luanti_proto::hud::{HUD_PARAM_HOTBAR_IMAGE, HUD_PARAM_HOTBAR_SELECTED_IMAGE};
use ferris_luanti_proto::message::{AddedObject, HUD_PARAM_HOTBAR_ITEMCOUNT, ObjectMessage};
use ferris_luanti_proto::object::{ACTIVEOBJECT_TYPE_GENERIC, PositionUpdate};

use super::*;
use crate::world::ActiveObject;

/// What a [`Mirror`] has in place of a login.
#[derive(Debug)]
pub struct NoLogin;

impl AuthProvider for NoLogin {
    fn start(&mut self, _: Mechanism, _: &str) -> Result<ToServer, AuthError> {
        Err(AuthError("a mirror does not log in".into()))
    }

    fn challenge(&mut self, _: &[u8], _: &[u8]) -> Result<ToServer, AuthError> {
        Err(AuthError("a mirror does not log in".into()))
    }
}

/// A copy of another session's state. It sends nothing.
pub struct Mirror {
    session: Session<NoLogin>,
}

impl Mirror {
    /// An empty copy of a session with a server that speaks `protocol`, for
    /// the player of this name.
    pub fn new(player_name: &str, protocol: u16, now: Duration) -> Result<Self, SessionError> {
        let mut config = Config::new(player_name);
        // no definitions or media are waited for, and the session the copy is
        // of has dropped what it dropped
        config.join_timeout = None;
        config.block_margin = None;
        let mut session = Session::new(config, NoLogin, now)?;
        session.state = State::Joining;
        session.server_protocol = Some(protocol);
        session.outbox.clear();
        Ok(Self { session })
    }

    /// The state, to read.
    pub fn session(&self) -> &Session<NoLogin> {
        &self.session
    }

    /// What the player would point at with this look, as
    /// [`Session::pointed_toward`] has it; without `objects`, only nodes.
    pub fn pointed(&mut self, pitch: f32, yaw: f32, objects: bool) -> Option<Pointed> {
        // nothing is pointed at while that cannot be told
        self.session.point(pitch, yaw, objects).ok().flatten()
    }

    /// Takes in a message, such as one of [`Session::snapshot`]'s, and
    /// returns what it changed.
    pub fn apply(&mut self, message: ToClient, now: Duration) -> Result<Vec<Event>, SessionError> {
        let handled = self.session.handle_message(message, now);
        self.drain(handled)
    }

    /// Takes in a message as the server wrote it to the other session.
    pub fn apply_payload(
        &mut self,
        payload: &[u8],
        now: Duration,
    ) -> Result<Vec<Event>, SessionError> {
        let handled = self.session.dispatch(payload, now);
        self.drain(handled)
    }

    /// Puts the player where the other session has it. The server is not
    /// told of the other session's own moves, so no message of its says.
    pub fn place(&mut self, position: V3f, pitch: f32, yaw: f32, wield_index: u16) {
        let player = &mut self.session.player;
        player.set_position(position);
        player.set_look(pitch, yaw);
        player.set_wield_index(wield_index);
    }

    /// Says whether the other session's player goes through nodes, which no
    /// message of the server's says either.
    pub fn set_noclip(&mut self, on: bool) {
        self.session.noclip = on;
    }

    /// Throws away what the session wants sent and hands out what happened.
    fn drain(&mut self, handled: Result<(), SessionError>) -> Result<Vec<Event>, SessionError> {
        self.session.outbox.clear();
        self.session.block_acks.clear();
        let events = std::iter::from_fn(|| self.session.poll_event()).collect();
        handled.map(|()| events)
    }
}

impl<A: AuthProvider> Session<A> {
    /// What the session holds, as messages that bring an empty [`Mirror`] to
    /// the same state at `now`. They are in the latest protocol's layout,
    /// for [`Mirror::apply`].
    ///
    /// Not kept: how far animations have run, how old the chat lines are,
    /// a form the server has open, and which hotbar slot is chosen (see
    /// [`Mirror::place`]).
    pub fn snapshot(&self, now: Duration) -> Vec<ToClient> {
        let mut out = Vec::new();
        if let Some(defs) = &self.content.item_defs {
            out.push(ToClient::ItemDef {
                data: defs.data().to_vec(),
            });
        }
        if let Some(defs) = &self.content.node_defs {
            out.push(ToClient::NodeDef {
                data: defs.data().to_vec(),
            });
        }
        self.snapshot_player(&mut out);
        self.snapshot_sky(&mut out, now);
        self.snapshot_screen(&mut out);
        self.snapshot_world(&mut out);
        for line in self.hud.chat(now) {
            out.push(ToClient::ChatMessage {
                kind: ChatKind::Raw,
                sender: String::new(),
                message: line.to_string(),
                timestamp: 0,
            });
        }
        // last: a mirror takes the position from this, and nothing after it
        // moves the player
        if let Some(position) = self.player.position() {
            out.push(ToClient::MovePlayer {
                position: wire(position),
                pitch: self.player.pitch(),
                yaw: self.player.yaw(),
            });
        }
        out
    }

    fn snapshot_player(&self, out: &mut Vec<ToClient>) {
        let player = &self.player;
        if let Some(movement) = player.movement() {
            out.push(ToClient::Movement(*movement));
        }
        out.push(ToClient::Privileges(
            player.privileges().iter().cloned().collect(),
        ));
        if let Some(hp) = player.hp() {
            out.push(ToClient::Hp {
                hp,
                damage_effect: false,
            });
        }
        if let Some(breath) = player.breath() {
            out.push(ToClient::Breath(breath));
        }
        let [first, third] = self.eye_offsets.map(wire);
        out.push(ToClient::EyeOffset {
            first,
            third,
            third_front: third,
        });
    }

    fn snapshot_sky(&self, out: &mut Vec<ToClient>, now: Duration) {
        if let Some((time, speed)) = self.daylight.time(now) {
            out.push(ToClient::TimeOfDay { time, speed });
        }
        if let Some(ratio) = self.daylight.fixed() {
            out.push(ToClient::DayNightOverride {
                enabled: true,
                ratio,
            });
        }
        out.push(ToClient::Lighting(self.daylight.lighting));
    }

    /// The HUD, the inventories and the forms.
    fn snapshot_screen(&self, out: &mut Vec<ToClient>) {
        out.push(ToClient::HudSetFlags {
            flags: self.hud.flags(),
            mask: u32::MAX,
        });
        let count = i32::from(self.player.hotbar_itemcount());
        let params = [
            (HUD_PARAM_HOTBAR_ITEMCOUNT, count.to_be_bytes().to_vec()),
            (HUD_PARAM_HOTBAR_IMAGE, self.hud.hotbar_image().into()),
            (
                HUD_PARAM_HOTBAR_SELECTED_IMAGE,
                self.hud.hotbar_selected_image().into(),
            ),
        ];
        out.extend(
            params
                .into_iter()
                .map(|(param, value)| ToClient::HudSetParam { param, value }),
        );
        out.extend(
            self.hud
                .elements()
                .iter()
                .map(|(&id, element)| ToClient::HudAdd {
                    id,
                    element: element.clone(),
                }),
        );
        out.push(ToClient::Inventory {
            data: self.inventory.serialize(),
            skip_wield_anim: true,
        });
        out.extend(
            self.detached
                .iter()
                .map(|(name, inventory)| ToClient::DetachedInventory {
                    name: name.clone(),
                    data: Some(inventory.serialize()),
                }),
        );
        if let Some(formspec) = &self.inventory_formspec {
            out.push(ToClient::InventoryFormspec(formspec.clone()));
        }
        out.push(ToClient::FormspecPrepend(self.formspec_prepend.clone()));
    }

    /// The map, the player list and the objects.
    fn snapshot_world(&self, out: &mut Vec<ToClient>) {
        out.extend(self.world.blocks().map(|(pos, block)| ToClient::BlockData {
            pos,
            data: block.encode_network(),
        }));
        out.push(ToClient::UpdatePlayerList {
            kind: PlayerListKind::Init,
            names: self.world.players().iter().cloned().collect(),
        });
        let mut added = Vec::new();
        let mut commands = Vec::new();
        for object in self.world.objects() {
            let init = ObjectInit {
                name: object.name.clone(),
                is_player: object.is_player,
                id: object.id,
                position: wire(object.position),
                rotation: object.rotation,
                hp: object.hp,
                messages: Vec::new(),
            };
            // a name too long to write leaves an object with none
            added.push(AddedObject {
                id: object.id,
                kind: ACTIVEOBJECT_TYPE_GENERIC,
                init: init.encode().unwrap_or_default(),
            });
            commands.extend(state_of(object).into_iter().map(|command| ObjectMessage {
                id: object.id,
                data: command.encode(),
            }));
        }
        out.push(ToClient::ActiveObjectRemoveAdd {
            removed: Vec::new(),
            added,
        });
        // one at a time, so that no message grows past what it can say
        out.extend(
            commands
                .into_iter()
                .map(|command| ToClient::ActiveObjectMessages(vec![command])),
        );
    }
}

/// A position in the wire's units.
fn wire(nodes: V3f) -> V3f {
    V3f {
        x: nodes.x * BS,
        y: nodes.y * BS,
        z: nodes.z * BS,
    }
}

/// The commands that give a newly added object this one's state.
fn state_of(object: &ActiveObject) -> Vec<ObjectCommand> {
    let mut commands = Vec::new();
    if let Some(properties) = &object.properties {
        commands.push(ObjectCommand::SetProperties(Box::new(properties.clone())));
    }
    commands.push(ObjectCommand::ArmorGroups(object.armor_groups.clone()));
    commands.extend(object.animations.iter().map(|(track, &animation)| {
        ObjectCommand::SetAnimation {
            track: track.clone(),
            animation,
        }
    }));
    commands.extend(
        object
            .bones
            .iter()
            .map(|(bone, &change)| ObjectCommand::SetBone {
                bone: bone.clone(),
                change,
            }),
    );
    if !object.texture_modifier.is_empty() {
        commands.push(ObjectCommand::SetTextureModifier(
            object.texture_modifier.clone(),
        ));
    }
    commands.extend(object.sprite.map(ObjectCommand::SetSprite));
    commands.extend(
        object
            .physics_override
            .map(ObjectCommand::SetPhysicsOverride),
    );
    commands.extend(object.attachment.clone().map(ObjectCommand::AttachTo));
    commands.extend(
        object
            .children
            .iter()
            .map(|&child| ObjectCommand::SpawnInfant {
                child,
                kind: ACTIVEOBJECT_TYPE_GENERIC,
            }),
    );
    commands.push(ObjectCommand::UpdatePosition(PositionUpdate {
        position: wire(object.position),
        velocity: wire(object.velocity),
        acceleration: wire(object.acceleration),
        rotation: object.rotation,
        interpolate: false,
        is_end: true,
        update_interval: 0.0,
    }));
    commands
}

#[cfg(test)]
mod tests {
    use ferris_luanti_proto::hud::{HUD_FLAG_CROSSHAIR, HudElement, HudKind};
    use ferris_luanti_proto::inventory::InventoryList;
    use ferris_luanti_proto::message::Movement;
    use ferris_luanti_proto::nodemeta::NodeMetadata;
    use ferris_luanti_proto::object::{Animation, Attachment, ObjectProperties};
    use ferris_luanti_proto::wire::V2f;

    use super::*;

    const PROTOCOL: u16 = LATEST_PROTOCOL_VERSION;

    fn v(x: f32, y: f32, z: f32) -> V3f {
        V3f { x, y, z }
    }

    fn mirror() -> Mirror {
        Mirror::new("ada", PROTOCOL, Duration::ZERO).unwrap()
    }

    fn object(id: u16, name: &str) -> AddedObject {
        AddedObject {
            id,
            kind: ACTIVEOBJECT_TYPE_GENERIC,
            init: ObjectInit {
                name: name.into(),
                is_player: id == 1,
                id,
                position: v(10.0, 20.0, 30.0),
                rotation: v(0.0, 90.0, 0.0),
                hp: 7,
                messages: Vec::new(),
            }
            .encode()
            .unwrap(),
        }
    }

    fn command(id: u16, command: ObjectCommand) -> ObjectMessage {
        ObjectMessage {
            id,
            data: command.encode(),
        }
    }

    fn inventory(item: &[u8]) -> Vec<u8> {
        let mut inventory = Inventory::new();
        inventory.set_list(InventoryList {
            name: "main".into(),
            width: 8,
            items: vec![ItemStack::parse(item).unwrap(), ItemStack::default()],
        });
        inventory.serialize()
    }

    /// Something of everything a session keeps.
    fn messages() -> Vec<ToClient> {
        let node = Node {
            content: 5,
            param1: 6,
            param2: 7,
        };
        let mut block = MapBlock::filled(node);
        let mut metadata = NodeMetadata::default();
        metadata
            .fields
            .insert("infotext".into(), b"a chest".to_vec());
        block.set_metadata(V3s16 { x: 1, y: 2, z: 3 }, metadata);
        vec![
            ToClient::ItemDef {
                data: vec![0, 0, 0, 0, 0],
            },
            ToClient::NodeDef {
                data: vec![1, 0, 0, 0, 0, 0, 0],
            },
            ToClient::Movement(Movement {
                speed_walk: 4.0,
                gravity: 9.81,
                ..Movement::default()
            }),
            ToClient::Privileges(vec!["interact".into(), "shout".into()]),
            ToClient::Hp {
                hp: 13,
                damage_effect: false,
            },
            ToClient::Breath(9),
            ToClient::EyeOffset {
                first: v(0.0, 5.0, 0.0),
                third: v(10.0, 0.0, -10.0),
                third_front: v(10.0, 0.0, -10.0),
            },
            ToClient::TimeOfDay {
                time: 6000,
                speed: 72.0,
            },
            ToClient::DayNightOverride {
                enabled: true,
                ratio: 30000,
            },
            ToClient::Lighting(Lighting {
                saturation: 0.5,
                ..Lighting::default()
            }),
            ToClient::HudSetFlags {
                flags: 0,
                mask: HUD_FLAG_CROSSHAIR,
            },
            ToClient::HudSetParam {
                param: HUD_PARAM_HOTBAR_ITEMCOUNT,
                value: 12_i32.to_be_bytes().to_vec(),
            },
            ToClient::HudSetParam {
                param: HUD_PARAM_HOTBAR_IMAGE,
                value: b"bar.png".to_vec(),
            },
            ToClient::HudAdd {
                id: 4,
                element: HudElement {
                    kind: HudKind::Text,
                    text: "score".into(),
                    ..HudElement::default()
                },
            },
            ToClient::Inventory {
                data: inventory(b"default:dirt 3"),
                skip_wield_anim: false,
            },
            ToClient::DetachedInventory {
                name: "creative".into(),
                data: Some(inventory(b"default:stone")),
            },
            ToClient::InventoryFormspec("size[8,9]".into()),
            ToClient::FormspecPrepend("bgcolor[#000]".into()),
            ToClient::BlockData {
                pos: V3s16 { x: 1, y: 0, z: -1 },
                data: block.encode_network(),
            },
            ToClient::UpdatePlayerList {
                kind: PlayerListKind::Init,
                names: vec!["ada".into(), "bob".into()],
            },
            ToClient::ActiveObjectRemoveAdd {
                removed: Vec::new(),
                added: vec![object(1, "ada"), object(2, "mobs:cow")],
            },
            ToClient::ActiveObjectMessages(vec![
                command(
                    2,
                    ObjectCommand::SetProperties(Box::new(ObjectProperties {
                        nametag: "Daisy".into(),
                        ..ObjectProperties::default()
                    })),
                ),
                command(2, ObjectCommand::ArmorGroups(vec![("fleshy".into(), 80)])),
                command(
                    2,
                    ObjectCommand::SetAnimation {
                        track: TrackId::default(),
                        animation: Animation {
                            frame_range: V2f { x: 1.0, y: 30.0 },
                            fps: 15.0,
                            blend: 0.0,
                            looping: true,
                            priority: 0,
                            current_frame: None,
                        },
                    },
                ),
                command(2, ObjectCommand::SetTextureModifier("^[brighten".into())),
                command(
                    2,
                    ObjectCommand::AttachTo(Attachment {
                        parent: 1,
                        bone: "Head".into(),
                        position: v(0.0, 10.0, 0.0),
                        rotation: v(0.0, 0.0, 0.0),
                        force_visible: true,
                    }),
                ),
                command(
                    1,
                    ObjectCommand::SpawnInfant {
                        child: 2,
                        kind: 101,
                    },
                ),
                command(
                    1,
                    ObjectCommand::UpdatePosition(PositionUpdate {
                        position: v(40.0, 50.0, 60.0),
                        velocity: v(10.0, 0.0, 0.0),
                        acceleration: v(0.0, -100.0, 0.0),
                        rotation: v(0.0, 180.0, 0.0),
                        interpolate: false,
                        is_end: false,
                        update_interval: 0.1,
                    }),
                ),
            ]),
            ToClient::ChatMessage {
                kind: ChatKind::Normal,
                sender: "bob".into(),
                message: "hello".into(),
                timestamp: 1,
            },
            ToClient::MovePlayer {
                position: v(15.0, 25.0, 35.0),
                pitch: 10.0,
                yaw: 20.0,
            },
        ]
    }

    #[track_caller]
    fn assert_same(a: &Mirror, b: &Mirror, now: Duration) {
        let (a, b) = (a.session(), b.session());
        assert_eq!(a.player(), b.player());
        assert_eq!(a.inventory(), b.inventory());
        assert_eq!(a.hud(), b.hud());
        assert_eq!(
            a.detached_inventory("creative"),
            b.detached_inventory("creative")
        );
        assert_eq!(a.inventory_formspec(), b.inventory_formspec());
        assert_eq!(a.formspec_prepend(), b.formspec_prepend());
        assert_eq!(a.camera_position(true), b.camera_position(true));
        assert_eq!(a.camera_position(false), b.camera_position(false));
        assert_eq!(a.time_of_day(now), b.time_of_day(now));
        assert_eq!(a.day_night_ratio(now), b.day_night_ratio(now));
        assert_eq!(a.lighting(), b.lighting());
        assert_eq!(a.item_defs().is_some(), b.item_defs().is_some());
        assert_eq!(a.node_defs().is_some(), b.node_defs().is_some());
        assert_eq!(a.world().players(), b.world().players());
        let blocks = |s: &Session<NoLogin>| {
            let mut blocks: Vec<_> = s
                .world()
                .blocks()
                .map(|(p, b)| (p.x, p.y, p.z, b.clone()))
                .collect();
            blocks.sort_by_key(|b| (b.0, b.1, b.2));
            blocks
        };
        assert_eq!(blocks(a), blocks(b));
        let objects = |s: &Session<NoLogin>| {
            let mut objects: Vec<_> = s.world().objects().cloned().collect();
            objects.sort_by_key(|o| o.id);
            objects
        };
        assert_eq!(objects(a), objects(b));
    }

    #[test]
    fn a_snapshot_brings_an_empty_mirror_to_the_same_state() {
        let now = Duration::from_secs(1);
        let mut source = mirror();
        for message in messages() {
            source.apply(message, now).unwrap();
        }
        // what the test compares is there to be compared
        let s = source.session();
        assert_eq!(s.player().hp(), Some(13));
        assert_eq!(s.world().block_count(), 1);
        assert_eq!(s.world().objects().count(), 2);
        assert_eq!(s.hud().elements().len(), 1);

        let mut copy = mirror();
        for message in source.session().snapshot(now) {
            // as it goes between the two: written out and read back
            let bytes = message.encode().unwrap();
            copy.apply(ToClient::decode(&bytes).unwrap(), now).unwrap();
        }
        assert_same(&source, &copy, now);
    }

    #[test]
    fn a_mirror_takes_the_servers_bytes_and_the_other_sessions_moves() {
        let mut m = mirror();
        let now = Duration::ZERO;
        let events = m
            .apply_payload(&ToClient::Breath(4).encode().unwrap(), now)
            .unwrap();
        assert_eq!(events, [Event::BreathChanged { breath: 4 }]);
        assert!(m.apply_payload(&[0], now).is_err());
        m.place(v(1.0, 2.0, 3.0), 4.0, 5.0, 6);
        let player = m.session().player();
        assert_eq!(player.position(), Some(v(1.0, 2.0, 3.0)));
        assert_eq!((player.pitch(), player.yaw()), (4.0, 5.0));
        assert_eq!(player.wield_index(), 6);
    }
}
