//! Active objects: the other players, mobs and items the server tells the
//! client about.
//!
//! The server announces an object with an id, a type byte and "initialization
//! data" ([`ObjectInit`]), then changes it with small messages
//! ([`ObjectCommand`]). All of it is verified against Luanti 5.18.0:
//! `Server::SendActiveObjectRemoveAdd`, `PlayerSAO::getClientInitializationData`,
//! `LuaEntitySAO::getClientInitializationData` and `UnitSAO::generateUpdatePositionCommand`
//! on the server, `GenericCAO::processInitData` and `GenericCAO::processMessage` on the client.
//!
//! Positions here are raw wire floats in `BS` units (ten per node), like the
//! rest of the protocol layer; the client crate converts.

use crate::content::Aabb;
use crate::wire::{Color, Reader, V2f, V3f, WireError};

/// `ACTIVEOBJECT_TYPE_GENERIC` (`activeobject.h`). Both players and Lua
/// entities are sent with this type (`getSendType` in `player_sao.h` and
/// `luaentity_sao.h`).
pub const ACTIVEOBJECT_TYPE_GENERIC: u8 = 101;

/// `AO_CMD_UPDATE_POSITION` (`activeobject.h`: the second command, 1).
pub const AO_CMD_UPDATE_POSITION: u8 = 1;

/// `AO_CMD_SET_PROPERTIES` (`activeobject.h`: the first command, 0).
pub const AO_CMD_SET_PROPERTIES: u8 = 0;
/// `AO_CMD_SET_TEXTURE_MOD` (2).
pub const AO_CMD_SET_TEXTURE_MOD: u8 = 2;
/// `AO_CMD_SET_SPRITE` (3).
pub const AO_CMD_SET_SPRITE: u8 = 3;
/// `AO_CMD_PUNCHED` (4).
pub const AO_CMD_PUNCHED: u8 = 4;
/// `AO_CMD_UPDATE_ARMOR_GROUPS` (5).
pub const AO_CMD_UPDATE_ARMOR_GROUPS: u8 = 5;
/// `AO_CMD_SET_ANIMATION` (6).
pub const AO_CMD_SET_ANIMATION: u8 = 6;
/// `AO_CMD_SET_BONE_POSITION` (7).
pub const AO_CMD_SET_BONE_POSITION: u8 = 7;
/// `AO_CMD_ATTACH_TO` (8).
pub const AO_CMD_ATTACH_TO: u8 = 8;
/// `AO_CMD_SET_PHYSICS_OVERRIDE` (9).
pub const AO_CMD_SET_PHYSICS_OVERRIDE: u8 = 9;
/// `AO_CMD_SPAWN_INFANT` (11; 10 is obsolete).
pub const AO_CMD_SPAWN_INFANT: u8 = 11;
/// `AO_CMD_SET_ANIMATION_SPEED` (12).
pub const AO_CMD_SET_ANIMATION_SPEED: u8 = 12;
/// `AO_CMD_STOP_ANIMATION` (13, since 5.17).
pub const AO_CMD_STOP_ANIMATION: u8 = 13;

/// The only object properties version Luanti's client reads
/// (`ObjectProperties::deSerialize`).
const PROPERTIES_VERSION: u8 = 4;

/// The oldest initialization data version (`GenericCAO::processInitData`
/// rejects anything below 1).
const MIN_INIT_VERSION: u8 = 1;

/// What the server says about a new object.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ObjectInit {
    /// A player's name, or the entity's registered name.
    pub name: String,
    /// Whether this is a player.
    pub is_player: bool,
    /// The id again (the announcement carries it too). Not trusted over the
    /// announcement's.
    pub id: u16,
    /// Where it is, in `BS` units.
    pub position: V3f,
    /// Rotation in degrees (x pitch, y yaw, z roll).
    pub rotation: V3f,
    /// Health points.
    pub hp: u16,
    /// The messages sent along with it, each one a complete message as
    /// [`ObjectCommand::decode`] reads it: properties, armor groups,
    /// attachment, and so on.
    pub messages: Vec<Vec<u8>>,
}

impl ObjectInit {
    /// Decodes initialization data.
    ///
    /// A version of 0 is rejected (`UnsupportedVersion`), as Luanti's client
    /// does; newer versions are read the same way.
    pub fn decode(data: &[u8]) -> Result<Self, WireError> {
        let mut r = Reader::new(data);
        if r.u8()? < MIN_INIT_VERSION {
            return Err(WireError::UnsupportedVersion);
        }
        let name = r.text()?;
        let is_player = r.bool()?;
        let id = r.u16()?;
        let position = r.v3f()?;
        let rotation = r.v3f()?;
        let hp = r.u16()?;
        let count = r.u8()?;
        let mut messages = Vec::new();
        for _ in 0..count {
            messages.push(r.long_string()?.to_vec());
        }
        Ok(Self {
            name,
            is_player,
            id,
            position,
            rotation,
            hp,
            messages,
        })
    }

    /// Encodes it the way a server would, for tests and fake servers.
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        use crate::wire::Writer;
        let mut w = Writer::new();
        w.u8(1);
        w.string(self.name.as_bytes())?;
        w.bool(self.is_player);
        w.u16(self.id);
        w.v3f(self.position);
        w.v3f(self.rotation);
        w.u16(self.hp);
        w.u8(u8::try_from(self.messages.len()).map_err(|_| WireError::TooMany)?);
        for m in &self.messages {
            w.long_string(m)?;
        }
        Ok(w.into_bytes())
    }
}

/// Whether an object can be pointed at (`PointabilityType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Pointable {
    /// Can be pointed through.
    Not,
    /// Can be pointed at. Unknown values count as this, as in Luanti.
    #[default]
    Yes,
    /// Pointed at, and blocks what is behind it.
    Blocking,
}

/// An object's properties (`AO_CMD_SET_PROPERTIES`), as
/// `ObjectProperties::deSerialize` reads them in Luanti 5.18.0. Fields the
/// server leaves out because it is older than the field keep their defaults.
/// Lengths are in nodes, as in the `object_properties` of Lua.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ObjectProperties {
    /// Most health points.
    pub hp_max: u16,
    /// Whether it collides with the map.
    pub physical: bool,
    /// The collision box, relative to the object's position.
    pub collision_box: Aabb,
    /// The selection box.
    pub selection_box: Aabb,
    /// Whether it can be pointed at.
    pub pointable: Pointable,
    /// The visual (`sprite`, `mesh`, `item`, ...), as the server names it.
    pub visual: String,
    /// The visual's size.
    pub visual_size: V3f,
    /// Its textures.
    pub textures: Vec<String>,
    /// Sprite sheet divisions.
    pub sprite_div: (i16, i16),
    /// Where the first sprite is.
    pub initial_sprite_base_pos: (i16, i16),
    /// Whether it is drawn.
    pub is_visible: bool,
    /// Whether its steps make sounds.
    pub makes_footstep_sound: bool,
    /// Degrees per second it turns by itself.
    pub automatic_rotate: f32,
    /// The mesh file, for the `mesh` visual.
    pub mesh: String,
    /// Colors for the mesh's textures.
    pub colors: Vec<Color>,
    /// Whether it collides with other objects.
    pub collide_with_objects: bool,
    /// How high a ledge it steps up.
    pub step_height: f32,
    /// Whether it turns to face where it moves.
    pub automatic_face_movement_dir: bool,
    /// Degrees added to that direction.
    pub automatic_face_movement_dir_offset: f32,
    /// Whether back faces are culled.
    pub backface_culling: bool,
    /// The text above its head.
    pub nametag: String,
    /// The nametag's color.
    pub nametag_color: Color,
    /// Most degrees per second it turns toward its movement.
    pub automatic_face_movement_max_rotation_per_sec: f32,
    /// Text shown when pointed at.
    pub infotext: String,
    /// The item shown for the `wielditem` visual.
    pub wield_item: String,
    /// How much light it gives off by itself.
    pub glow: i8,
    /// Most breath points.
    pub breath_max: u16,
    /// How high above its position the eyes are.
    pub eye_height: f32,
    /// The field of view when zooming.
    pub zoom_fov: f32,
    /// Whether the textures' alpha is used.
    pub use_texture_alpha: bool,
    /// A texture modifier shown when it is damaged.
    pub damage_texture_modifier: String,
    /// Whether light shades it.
    pub shaded: bool,
    /// Whether it shows on the minimap. `None` if the server did not say (the
    /// client then shows players only).
    pub show_on_minimap: Option<bool>,
    /// The nametag's background; `None` is the default one.
    pub nametag_bgcolor: Option<Color>,
    /// Whether the selection box turns with the object.
    pub rotate_selection_box: bool,
    /// The node for the `node` visual: content id, param1, param2.
    pub node: (u16, u8, u8),
    /// The nametag's font size, if set.
    pub nametag_font_size: Option<u32>,
    /// Whether the nametag is scaled by distance.
    pub nametag_scale_z: bool,
    /// How it steps up (`step_up_mode`: 0 is the old way, 1 the new one).
    pub step_up_mode: u8,
}

impl Default for ObjectProperties {
    /// The defaults of `ObjectProperties` (`object_properties.cpp`).
    fn default() -> Self {
        let b = |a: f32, b: f32| Aabb {
            min: V3f { x: a, y: a, z: a },
            max: V3f { x: b, y: b, z: b },
        };
        Self {
            hp_max: 10,
            physical: false,
            collision_box: b(-0.5, 0.5),
            selection_box: b(-0.5, 0.5),
            pointable: Pointable::Yes,
            visual: "sprite".into(),
            visual_size: V3f {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
            textures: Vec::new(),
            sprite_div: (1, 1),
            initial_sprite_base_pos: (0, 0),
            is_visible: true,
            makes_footstep_sound: false,
            automatic_rotate: 0.0,
            mesh: String::new(),
            colors: Vec::new(),
            collide_with_objects: true,
            step_height: 0.0,
            automatic_face_movement_dir: false,
            automatic_face_movement_dir_offset: 0.0,
            backface_culling: true,
            nametag: String::new(),
            nametag_color: Color {
                a: 255,
                r: 255,
                g: 255,
                b: 255,
            },
            automatic_face_movement_max_rotation_per_sec: -1.0,
            infotext: String::new(),
            wield_item: String::new(),
            glow: 0,
            breath_max: 0,
            eye_height: 1.625,
            zoom_fov: 0.0,
            use_texture_alpha: false,
            damage_texture_modifier: "^[brighten".into(),
            shaded: true,
            show_on_minimap: None,
            nametag_bgcolor: None,
            rotate_selection_box: false,
            node: (0, 0, 0),
            nametag_font_size: None,
            nametag_scale_z: false,
            step_up_mode: 0,
        }
    }
}

/// `NULL_BGCOLOR` in `object_properties.cpp`: the nametag background that
/// means "not set".
const NULL_BGCOLOR: Color = Color {
    a: 0,
    r: 1,
    g: 1,
    b: 1,
};

impl ObjectProperties {
    /// Decodes a properties message body (after the command id). Version 4 is
    /// the only one Luanti reads; fields added in later releases are optional
    /// at the end.
    pub fn decode(data: &[u8]) -> Result<Self, WireError> {
        let mut r = Reader::new(data);
        if r.u8()? != PROPERTIES_VERSION {
            return Err(WireError::UnsupportedVersion);
        }
        let aabb = |r: &mut Reader<'_>| -> Result<Aabb, WireError> {
            Ok(Aabb {
                min: r.v3f()?,
                max: r.v3f()?,
            })
        };
        let mut p = Self {
            hp_max: r.u16()?,
            physical: r.bool()?,
            ..Self::default()
        };
        r.u32()?; // the removed weight
        p.collision_box = aabb(&mut r)?;
        p.selection_box = aabb(&mut r)?;
        p.pointable = match r.u8()? {
            0 => Pointable::Not,
            2 => Pointable::Blocking,
            _ => Pointable::Yes,
        };
        p.visual = r.text()?;
        p.visual_size = r.v3f()?;
        let count = r.u16()?;
        p.textures = (0..count).map(|_| r.text()).collect::<Result<_, _>>()?;
        p.sprite_div = (r.i16()?, r.i16()?);
        p.initial_sprite_base_pos = (r.i16()?, r.i16()?);
        p.is_visible = r.bool()?;
        p.makes_footstep_sound = r.bool()?;
        p.automatic_rotate = r.f32()?;
        p.mesh = r.text()?;
        let count = r.u16()?;
        p.colors = (0..count).map(|_| r.color()).collect::<Result<_, _>>()?;
        p.collide_with_objects = r.bool()?;
        p.step_height = r.f32()?;
        p.automatic_face_movement_dir = r.bool()?;
        p.automatic_face_movement_dir_offset = r.f32()?;
        p.backface_culling = r.bool()?;
        p.nametag = r.text()?;
        p.nametag_color = r.color()?;
        p.automatic_face_movement_max_rotation_per_sec = r.f32()?;
        p.infotext = r.text()?;
        p.wield_item = r.text()?;
        p.glow = r.i8()?;
        p.breath_max = r.u16()?;
        p.eye_height = r.f32()?;
        p.zoom_fov = r.f32()?;
        p.use_texture_alpha = r.bool()?;
        // each later group is all-or-nothing, and optional (5.3, 5.4, 5.7,
        // 5.12, 5.14 and 5.16)
        if r.remaining() == 0 {
            return Ok(p);
        }
        p.damage_texture_modifier = r.text()?;
        p.shaded = r.bool()?;
        if r.remaining() == 0 {
            return Ok(p);
        }
        p.show_on_minimap = Some(r.bool()?);
        let bg = r.color()?;
        p.nametag_bgcolor = (bg != NULL_BGCOLOR).then_some(bg);
        if r.remaining() == 0 {
            return Ok(p);
        }
        p.rotate_selection_box = r.bool()?;
        if r.remaining() == 0 {
            return Ok(p);
        }
        p.node = (r.u16()?, r.u8()?, r.u8()?);
        if r.remaining() == 0 {
            return Ok(p);
        }
        let size = r.u32()?;
        p.nametag_font_size = (size != u32::MAX).then_some(size);
        p.nametag_scale_z = r.bool()?;
        if r.remaining() == 0 {
            return Ok(p);
        }
        p.step_up_mode = r.u8()?;
        Ok(p)
    }

    /// Encodes the properties the way a server would (version 4, every
    /// field), for tests and fake servers.
    pub fn encode(&self) -> Result<Vec<u8>, WireError> {
        use crate::wire::Writer;
        let mut w = Writer::new();
        w.u8(PROPERTIES_VERSION);
        w.u16(self.hp_max);
        w.bool(self.physical);
        w.u32(0);
        for b in [self.collision_box, self.selection_box] {
            w.v3f(b.min);
            w.v3f(b.max);
        }
        w.u8(match self.pointable {
            Pointable::Not => 0,
            Pointable::Yes => 1,
            Pointable::Blocking => 2,
        });
        w.string(self.visual.as_bytes())?;
        w.v3f(self.visual_size);
        w.u16(u16::try_from(self.textures.len()).map_err(|_| WireError::TooMany)?);
        for t in &self.textures {
            w.string(t.as_bytes())?;
        }
        for v in [self.sprite_div, self.initial_sprite_base_pos] {
            w.i16(v.0);
            w.i16(v.1);
        }
        w.bool(self.is_visible);
        w.bool(self.makes_footstep_sound);
        w.f32(self.automatic_rotate);
        w.string(self.mesh.as_bytes())?;
        w.u16(u16::try_from(self.colors.len()).map_err(|_| WireError::TooMany)?);
        for c in &self.colors {
            w.color(*c);
        }
        w.bool(self.collide_with_objects);
        w.f32(self.step_height);
        w.bool(self.automatic_face_movement_dir);
        w.f32(self.automatic_face_movement_dir_offset);
        w.bool(self.backface_culling);
        w.string(self.nametag.as_bytes())?;
        w.color(self.nametag_color);
        w.f32(self.automatic_face_movement_max_rotation_per_sec);
        w.string(self.infotext.as_bytes())?;
        w.string(self.wield_item.as_bytes())?;
        w.i8(self.glow);
        w.u16(self.breath_max);
        w.f32(self.eye_height);
        w.f32(self.zoom_fov);
        w.bool(self.use_texture_alpha);
        w.string(self.damage_texture_modifier.as_bytes())?;
        w.bool(self.shaded);
        w.bool(self.show_on_minimap.unwrap_or(false));
        w.color(self.nametag_bgcolor.unwrap_or(NULL_BGCOLOR));
        w.bool(self.rotate_selection_box);
        w.u16(self.node.0);
        w.u8(self.node.1);
        w.u8(self.node.2);
        w.u32(self.nametag_font_size.unwrap_or(u32::MAX));
        w.bool(self.nametag_scale_z);
        w.u8(self.step_up_mode);
        Ok(w.into_bytes())
    }
}

/// What an object is attached to (`AO_CMD_ATTACH_TO`).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Attachment {
    /// The parent's object id; 0 means detached.
    pub parent: u16,
    /// The parent's bone, empty for none.
    pub bone: String,
    /// Offset from the parent, in `BS` units.
    pub position: V3f,
    /// Rotation relative to the parent, in degrees.
    pub rotation: V3f,
    /// Whether it stays visible to its own client.
    pub force_visible: bool,
}

/// Which animation track of a mesh (`scene::TrackId`). Servers before 5.17
/// have only track number 0. A track can be named two ways, which only the
/// mesh can match up, so a name and a number are different keys here.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TrackId {
    /// By number, counting from 0.
    Number(u16),
    /// By the name the mesh gives it.
    Name(String),
}

impl Default for TrackId {
    fn default() -> Self {
        Self::Number(0)
    }
}

impl TrackId {
    /// `readTrackIdentifier` (`content_cao.cpp`): a number is sent plus one,
    /// and 0 means a name follows.
    fn read(r: &mut Reader<'_>) -> Result<Self, WireError> {
        match r.u16()? {
            0 => Ok(Self::Name(r.text()?)),
            n => Ok(Self::Number(n - 1)),
        }
    }

    /// The track field of a message from 5.17 on, or track 0 if the message
    /// has ended, as an older server's does.
    fn read_optional(r: &mut Reader<'_>) -> Result<Self, WireError> {
        if r.remaining() == 0 {
            Ok(Self::default())
        } else {
            Self::read(r)
        }
    }

    fn write(&self, w: &mut crate::wire::Writer) {
        match self {
            Self::Number(n) => w.u16(n.saturating_add(1)),
            Self::Name(name) => {
                w.u16(0);
                let _ = w.string(name.as_bytes());
            }
        }
    }
}

/// How one track plays (`AO_CMD_SET_ANIMATION`).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Animation {
    /// First and last frame.
    pub frame_range: V2f,
    /// Frames per second.
    pub fps: f32,
    /// Seconds to blend from the previous animation.
    pub blend: f32,
    /// Whether it repeats.
    pub looping: bool,
    /// Which track wins where tracks move the same bone (higher wins). 0 from
    /// a server before 5.17.
    pub priority: i32,
    /// The frame to start from, if the server said (5.17 and later).
    pub current_frame: Option<f32>,
}

/// A sprite sheet animation (`AO_CMD_SET_SPRITE`).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Sprite {
    /// The first sprite's column and row in the sheet.
    pub base: (i16, i16),
    /// How many frames, down the sheet.
    pub frames: u16,
    /// Seconds each frame is shown.
    pub frame_length: f32,
    /// Whether the column follows the angle the object is seen from.
    pub select_by_yaw_pitch: bool,
}

/// One part of a [`BoneOverride`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BoneProperty {
    /// The value: a position in the mesh's own units, Euler angles in
    /// degrees, or scale factors.
    pub vector: V3f,
    /// Whether it replaces what the animation gives the bone, rather than
    /// being added to it (or multiplied, for the scale).
    pub absolute: bool,
    /// Seconds to glide there from the previous value.
    pub interpolation: f32,
}

/// How a bone of a mesh is moved (`AO_CMD_SET_BONE_POSITION`): the values the
/// server last set. Ferris Luanti does not work out the values part-way through a
/// glide.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct BoneOverride {
    /// Where the bone is.
    pub position: BoneProperty,
    /// How it is turned.
    pub rotation: BoneProperty,
    /// How it is scaled.
    pub scale: BoneProperty,
}

/// How a game changes the player's physics (`AO_CMD_SET_PHYSICS_OVERRIDE`,
/// `PlayerPhysicsOverride`). The numbers are multipliers of the server's
/// movement settings; 1 changes nothing. Only the player's own object gets
/// this message.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PhysicsOverride {
    /// Multiplies all speeds.
    pub speed: f32,
    /// Multiplies the jump speed.
    pub jump: f32,
    /// Multiplies gravity.
    pub gravity: f32,
    /// Whether sneaking works.
    pub sneak: bool,
    /// Whether the sneak glitch (climbing out over an edge) works.
    pub sneak_glitch: bool,
    /// Whether the new movement code is used.
    pub new_move: bool,
    /// Multiplies the climbing speed.
    pub speed_climb: f32,
    /// Multiplies the sneaking speed.
    pub speed_crouch: f32,
    /// Multiplies how fast liquids move the player.
    pub liquid_fluidity: f32,
    /// Multiplies the smoothing at the liquid's surface.
    pub liquid_fluidity_smooth: f32,
    /// Multiplies how fast the player sinks.
    pub liquid_sink: f32,
    /// Multiplies the normal acceleration.
    pub acceleration_default: f32,
    /// Multiplies the acceleration in the air.
    pub acceleration_air: f32,
    /// Multiplies the fast speed.
    pub speed_fast: f32,
    /// Multiplies the fast acceleration.
    pub acceleration_fast: f32,
    /// Multiplies the walking speed.
    pub speed_walk: f32,
}

impl Default for PhysicsOverride {
    /// No change (`PlayerPhysicsOverride` in `player.h`).
    fn default() -> Self {
        Self {
            speed: 1.0,
            jump: 1.0,
            gravity: 1.0,
            sneak: true,
            sneak_glitch: false,
            new_move: true,
            speed_climb: 1.0,
            speed_crouch: 1.0,
            liquid_fluidity: 1.0,
            liquid_fluidity_smooth: 1.0,
            liquid_sink: 1.0,
            acceleration_default: 1.0,
            acceleration_air: 1.0,
            speed_fast: 1.0,
            acceleration_fast: 1.0,
            speed_walk: 1.0,
        }
    }
}

impl PhysicsOverride {
    fn read(r: &mut Reader<'_>) -> Result<Self, WireError> {
        let mut p = Self {
            speed: r.f32()?,
            jump: r.f32()?,
            gravity: r.f32()?,
            // the three flags are sent inverted, so that a server that sends
            // nothing more means true (and they are the old ones' only fields)
            sneak: r.u8()? == 0,
            sneak_glitch: r.u8()? == 0,
            new_move: r.u8()? == 0,
            ..Self::default()
        };
        // since 5.8
        if r.remaining() > 0 {
            p.speed_climb = r.f32()?;
            p.speed_crouch = r.f32()?;
            p.liquid_fluidity = r.f32()?;
            p.liquid_fluidity_smooth = r.f32()?;
            p.liquid_sink = r.f32()?;
            p.acceleration_default = r.f32()?;
            p.acceleration_air = r.f32()?;
        }
        // since 5.9
        if r.remaining() > 0 {
            p.speed_fast = r.f32()?;
            p.acceleration_fast = r.f32()?;
            p.speed_walk = r.f32()?;
        }
        Ok(p)
    }

    fn write(&self, w: &mut crate::wire::Writer) {
        w.f32(self.speed);
        w.f32(self.jump);
        w.f32(self.gravity);
        w.u8(u8::from(!self.sneak));
        w.u8(u8::from(!self.sneak_glitch));
        w.u8(u8::from(!self.new_move));
        for v in [
            self.speed_climb,
            self.speed_crouch,
            self.liquid_fluidity,
            self.liquid_fluidity_smooth,
            self.liquid_sink,
            self.acceleration_default,
            self.acceleration_air,
            self.speed_fast,
            self.acceleration_fast,
            self.speed_walk,
        ] {
            w.f32(v);
        }
    }
}

/// A new position for an object (`AO_CMD_UPDATE_POSITION`).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PositionUpdate {
    /// Where it is, in `BS` units.
    pub position: V3f,
    /// Velocity, `BS` units per second.
    pub velocity: V3f,
    /// Acceleration, `BS` units per second squared.
    pub acceleration: V3f,
    /// Rotation in degrees.
    pub rotation: V3f,
    /// Whether to glide to the position rather than jump.
    pub interpolate: bool,
    /// Whether this is the last step of a movement.
    pub is_end: bool,
    /// Seconds the glide should take.
    pub update_interval: f32,
}

/// A message about one object. Every command of Luanti 5.18.0 is decoded
/// except the obsolete one (10).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ObjectCommand {
    /// `AO_CMD_SET_PROPERTIES`.
    SetProperties(Box<ObjectProperties>),
    /// `AO_CMD_UPDATE_POSITION`.
    UpdatePosition(PositionUpdate),
    /// `AO_CMD_PUNCHED`: the object was hit; this is its health afterward.
    Punched {
        /// Health points left.
        hp: u16,
    },
    /// `AO_CMD_UPDATE_ARMOR_GROUPS`: the whole new list.
    ArmorGroups(Vec<(String, i16)>),
    /// `AO_CMD_SET_ANIMATION`: starts or replaces a track.
    SetAnimation {
        /// Which track.
        track: TrackId,
        /// How it plays.
        animation: Animation,
    },
    /// `AO_CMD_SET_ANIMATION_SPEED`: changes a playing track's speed.
    SetAnimationSpeed {
        /// Which track.
        track: TrackId,
        /// Frames per second.
        fps: f32,
    },
    /// `AO_CMD_STOP_ANIMATION`: ends a track.
    StopAnimation {
        /// Which track.
        track: TrackId,
    },
    /// `AO_CMD_SET_TEXTURE_MOD`: a texture modifier for the whole object,
    /// empty for none.
    SetTextureModifier(String),
    /// `AO_CMD_SET_SPRITE`.
    SetSprite(Sprite),
    /// `AO_CMD_SET_BONE_POSITION`.
    SetBone {
        /// The bone's name.
        bone: String,
        /// How it is moved.
        change: BoneOverride,
    },
    /// `AO_CMD_SPAWN_INFANT`: sent about a parent, naming an object that is
    /// attached to it.
    SpawnInfant {
        /// The child's id.
        child: u16,
        /// The child's object type, as the server sends it.
        kind: u8,
    },
    /// `AO_CMD_ATTACH_TO`.
    AttachTo(Attachment),
    /// `AO_CMD_SET_PHYSICS_OVERRIDE`.
    SetPhysicsOverride(PhysicsOverride),
    /// Any other command, by its id.
    Other(u8),
}

impl BoneOverride {
    fn read(r: &mut Reader<'_>) -> Result<Self, WireError> {
        let position = r.v3f()?;
        let rotation = r.v3f()?;
        let part = |vector, absolute| BoneProperty {
            vector,
            absolute,
            interpolation: 0.0,
        };
        // before protocol 44 there is nothing more, and the two replace what
        // the animation gives the bone
        if r.remaining() == 0 {
            let one = V3f {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            };
            return Ok(Self {
                position: part(position, true),
                rotation: part(rotation, true),
                scale: part(one, false),
            });
        }
        let scale = r.v3f()?;
        let times = (r.f32()?, r.f32()?, r.f32()?);
        let absolute = r.u8()?;
        let part = |vector, interpolation, bit: u8| BoneProperty {
            vector,
            absolute: absolute & bit != 0,
            interpolation,
        };
        Ok(Self {
            position: part(position, times.0, 1),
            rotation: part(rotation, times.1, 2),
            scale: part(scale, times.2, 4),
        })
    }

    fn write(&self, w: &mut crate::wire::Writer) {
        let parts = [self.position, self.rotation, self.scale];
        for part in parts {
            w.v3f(part.vector);
        }
        for part in parts {
            w.f32(part.interpolation);
        }
        w.u8(u8::from(self.position.absolute)
            | u8::from(self.rotation.absolute) << 1
            | u8::from(self.scale.absolute) << 2);
    }
}

impl ObjectCommand {
    /// Decodes one message (without the id or length that frame it).
    ///
    /// A position update that is cut short is an error; Luanti's client
    /// reports a `SerializationError` for it and keeps the object.
    pub fn decode(data: &[u8]) -> Result<Self, WireError> {
        let mut r = Reader::new(data);
        match r.u8()? {
            AO_CMD_SET_PROPERTIES => Ok(Self::SetProperties(Box::new(ObjectProperties::decode(
                r.rest(),
            )?))),
            AO_CMD_PUNCHED => Ok(Self::Punched { hp: r.u16()? }),
            AO_CMD_UPDATE_ARMOR_GROUPS => {
                let count = r.u16()?;
                let mut groups = Vec::new();
                for _ in 0..count {
                    groups.push((r.text()?, r.i16()?));
                }
                Ok(Self::ArmorGroups(groups))
            }
            AO_CMD_SET_ANIMATION => {
                let frame_range = r.v2f()?;
                let fps = r.f32()?;
                let blend = r.f32()?;
                // sent inverted, so a server that sends nothing means true
                let looping = r.u8()? == 0;
                let mut animation = Animation {
                    frame_range,
                    fps,
                    blend,
                    looping,
                    priority: 0,
                    current_frame: None,
                };
                let mut track = TrackId::default();
                // since 5.17
                if r.remaining() > 0 {
                    track = TrackId::read(&mut r)?;
                    animation.priority = r.i32()?;
                    // never below the first frame, as the client has it
                    animation.current_frame = Some(r.f32()?.max(0.0));
                }
                Ok(Self::SetAnimation { track, animation })
            }
            AO_CMD_SET_ANIMATION_SPEED => {
                let fps = r.f32()?;
                let track = TrackId::read_optional(&mut r)?;
                Ok(Self::SetAnimationSpeed { track, fps })
            }
            AO_CMD_STOP_ANIMATION => Ok(Self::StopAnimation {
                track: TrackId::read(&mut r)?,
            }),
            AO_CMD_SET_TEXTURE_MOD => Ok(Self::SetTextureModifier(r.text()?)),
            AO_CMD_SET_SPRITE => Ok(Self::SetSprite(Sprite {
                base: (r.i16()?, r.i16()?),
                frames: r.u16()?,
                frame_length: r.f32()?,
                select_by_yaw_pitch: r.u8()? != 0,
            })),
            AO_CMD_SET_BONE_POSITION => Ok(Self::SetBone {
                bone: r.text()?,
                change: BoneOverride::read(&mut r)?,
            }),
            AO_CMD_SPAWN_INFANT => Ok(Self::SpawnInfant {
                child: r.u16()?,
                kind: r.u8()?,
            }),
            AO_CMD_ATTACH_TO => Ok(Self::AttachTo(Attachment {
                parent: r.u16()?,
                bone: r.text()?,
                position: r.v3f()?,
                rotation: r.v3f()?,
                // from 5.4; older servers leave it out
                force_visible: r.remaining() > 0 && r.u8()? != 0,
            })),
            AO_CMD_SET_PHYSICS_OVERRIDE => {
                Ok(Self::SetPhysicsOverride(PhysicsOverride::read(&mut r)?))
            }
            AO_CMD_UPDATE_POSITION => {
                let position = r.v3f()?;
                let velocity = r.v3f()?;
                let acceleration = r.v3f()?;
                let rotation = r.v3f()?;
                let interpolate = r.u8()? != 0;
                let is_end = r.u8()? != 0;
                let update_interval = r.f32()?;
                Ok(Self::UpdatePosition(PositionUpdate {
                    position,
                    velocity,
                    acceleration,
                    rotation,
                    interpolate,
                    is_end,
                    update_interval,
                }))
            }
            other => Ok(Self::Other(other)),
        }
    }

    /// Encodes a command the way a server would, for tests and fake servers.
    /// Properties that cannot be encoded (a string over 64 KiB) give just the
    /// command id; `Other` commands encode as just their id.
    pub fn encode(&self) -> Vec<u8> {
        use crate::wire::Writer;
        let mut w = Writer::new();
        match self {
            Self::SetProperties(p) => {
                w.u8(AO_CMD_SET_PROPERTIES);
                if let Ok(bytes) = p.encode() {
                    w.raw(&bytes);
                }
            }
            Self::Punched { hp } => {
                w.u8(AO_CMD_PUNCHED);
                w.u16(*hp);
            }
            Self::ArmorGroups(groups) => {
                w.u8(AO_CMD_UPDATE_ARMOR_GROUPS);
                w.u16(u16::try_from(groups.len()).unwrap_or(u16::MAX));
                for (name, rating) in groups.iter().take(usize::from(u16::MAX)) {
                    let _ = w.string(name.as_bytes());
                    w.i16(*rating);
                }
            }
            Self::SetPhysicsOverride(p) => {
                w.u8(AO_CMD_SET_PHYSICS_OVERRIDE);
                p.write(&mut w);
            }
            Self::AttachTo(a) => {
                w.u8(AO_CMD_ATTACH_TO);
                w.u16(a.parent);
                let _ = w.string(a.bone.as_bytes());
                w.v3f(a.position);
                w.v3f(a.rotation);
                w.u8(u8::from(a.force_visible));
            }
            Self::UpdatePosition(p) => {
                w.u8(AO_CMD_UPDATE_POSITION);
                w.v3f(p.position);
                w.v3f(p.velocity);
                w.v3f(p.acceleration);
                w.v3f(p.rotation);
                w.u8(u8::from(p.interpolate));
                w.u8(u8::from(p.is_end));
                w.f32(p.update_interval);
                w.u8(1); // do_interpolate_rotation, which the client ignores
            }
            Self::SetAnimation { track, animation } => {
                w.u8(AO_CMD_SET_ANIMATION);
                w.v2f(animation.frame_range);
                w.f32(animation.fps);
                w.f32(animation.blend);
                w.u8(u8::from(!animation.looping));
                // an older server's layout when it says all there is to say
                let old = *track == TrackId::default()
                    && animation.priority == 0
                    && animation.current_frame.is_none();
                if !old {
                    track.write(&mut w);
                    w.i32(animation.priority);
                    w.f32(animation.current_frame.unwrap_or(0.0));
                }
            }
            Self::SetAnimationSpeed { track, fps } => {
                w.u8(AO_CMD_SET_ANIMATION_SPEED);
                w.f32(*fps);
                if *track != TrackId::default() {
                    track.write(&mut w);
                }
            }
            Self::StopAnimation { track } => {
                w.u8(AO_CMD_STOP_ANIMATION);
                track.write(&mut w);
            }
            Self::SetTextureModifier(modifier) => {
                w.u8(AO_CMD_SET_TEXTURE_MOD);
                let _ = w.string(modifier.as_bytes());
            }
            Self::SetSprite(sprite) => {
                w.u8(AO_CMD_SET_SPRITE);
                w.i16(sprite.base.0);
                w.i16(sprite.base.1);
                w.u16(sprite.frames);
                w.f32(sprite.frame_length);
                w.u8(u8::from(sprite.select_by_yaw_pitch));
            }
            Self::SetBone { bone, change } => {
                w.u8(AO_CMD_SET_BONE_POSITION);
                let _ = w.string(bone.as_bytes());
                change.write(&mut w);
            }
            Self::SpawnInfant { child, kind } => {
                w.u8(AO_CMD_SPAWN_INFANT);
                w.u16(*child);
                w.u8(*kind);
            }
            Self::Other(c) => w.u8(*c),
        }
        w.into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Rng;

    fn v(x: f32, y: f32, z: f32) -> V3f {
        V3f { x, y, z }
    }

    fn sample() -> ObjectInit {
        ObjectInit {
            name: "singleplayer".into(),
            is_player: true,
            id: 7,
            position: v(10.0, 20.0, -30.0),
            rotation: v(0.0, 90.0, 0.0),
            hp: 20,
            messages: vec![vec![0, 1, 2], vec![]],
        }
    }

    #[test]
    fn init_data_round_trips() {
        let init = sample();
        assert_eq!(ObjectInit::decode(&init.encode().unwrap()).unwrap(), init);
    }

    #[test]
    fn truncated_init_data_is_an_error_not_a_panic() {
        let bytes = sample().encode().unwrap();
        for cut in 0..bytes.len() {
            assert!(ObjectInit::decode(&bytes[..cut]).is_err(), "cut at {cut}");
        }
    }

    #[test]
    fn init_data_version_zero_is_rejected() {
        let mut bytes = sample().encode().unwrap();
        bytes[0] = 0;
        assert_eq!(
            ObjectInit::decode(&bytes),
            Err(WireError::UnsupportedVersion)
        );
    }

    #[test]
    fn a_huge_message_length_does_not_allocate() {
        let mut bytes = sample().encode().unwrap();
        // the first message's u32 length is right after the count byte
        let at = bytes.len() - (4 + 3 + 4);
        bytes[at..at + 4].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(ObjectInit::decode(&bytes).is_err());
    }

    #[test]
    fn position_update_round_trips_and_truncation_fails() {
        let cmd = ObjectCommand::UpdatePosition(PositionUpdate {
            position: v(1.0, 2.0, 3.0),
            velocity: v(0.5, 0.0, -0.5),
            acceleration: v(0.0, -10.0, 0.0),
            rotation: v(0.0, 45.0, 0.0),
            interpolate: true,
            is_end: false,
            update_interval: 0.1,
        });
        let bytes = cmd.encode();
        assert_eq!(ObjectCommand::decode(&bytes).unwrap(), cmd);
        // the trailing do_interpolate_rotation byte is optional
        let required = bytes.len() - 1;
        assert_eq!(ObjectCommand::decode(&bytes[..required]).unwrap(), cmd);
        for cut in 1..required {
            assert_eq!(
                ObjectCommand::decode(&bytes[..cut]),
                Err(WireError::Truncated)
            );
        }
        assert_eq!(ObjectCommand::decode(&[]), Err(WireError::Truncated));
    }

    /// The numbers are those of `ActiveObjectCommand` in `activeobject.h`
    /// (counting from 0 in the order listed there), written out by hand so
    /// that a mistake in the constants shows up.
    #[test]
    fn command_numbers_are_those_of_luanti() {
        assert_eq!(
            [
                AO_CMD_SET_PROPERTIES,
                AO_CMD_UPDATE_POSITION,
                AO_CMD_PUNCHED,
                AO_CMD_UPDATE_ARMOR_GROUPS,
                AO_CMD_SET_ANIMATION,
                AO_CMD_ATTACH_TO,
                AO_CMD_SET_PHYSICS_OVERRIDE,
                AO_CMD_SET_TEXTURE_MOD,
                AO_CMD_SET_SPRITE,
                AO_CMD_SET_BONE_POSITION,
                AO_CMD_SPAWN_INFANT,
                AO_CMD_SET_ANIMATION_SPEED,
                AO_CMD_STOP_ANIMATION,
            ],
            [0, 1, 4, 5, 6, 8, 9, 2, 3, 7, 11, 12, 13]
        );
        // a punch (4), and a physics override (9, speed 2, jump 3, gravity
        // 4 and the three inverted flags) from raw bytes
        assert_eq!(
            ObjectCommand::decode(&[4, 0, 7]).unwrap(),
            ObjectCommand::Punched { hp: 7 }
        );
        let mut raw = vec![9];
        for v in [2.0f32, 3.0, 4.0] {
            raw.extend(v.to_be_bytes());
        }
        raw.extend([0, 1, 0]);
        let ObjectCommand::SetPhysicsOverride(p) = ObjectCommand::decode(&raw).unwrap() else {
            panic!("not a physics override");
        };
        assert_eq!((p.speed, p.jump, p.gravity), (2.0, 3.0, 4.0));
        assert_eq!((p.sneak, p.sneak_glitch, p.new_move), (true, false, true));
    }

    #[test]
    fn other_commands_are_named_not_parsed() {
        // the obsolete one, and one no version has
        for id in [10, 200] {
            assert_eq!(
                ObjectCommand::decode(&[id, 9, 9]).unwrap(),
                ObjectCommand::Other(id)
            );
        }
    }

    /// Bytes written out as `unit_sao.cpp` and `luaentity_sao.cpp` do.
    #[derive(Default)]
    struct Bytes(Vec<u8>);

    impl Bytes {
        fn new(command: u8) -> Self {
            Self(vec![command])
        }
        fn raw(mut self, b: &[u8]) -> Self {
            self.0.extend_from_slice(b);
            self
        }
        fn floats(mut self, values: &[f32]) -> Self {
            for v in values {
                self.0.extend(v.to_be_bytes());
            }
            self
        }
        fn short(self, v: u16) -> Self {
            self.raw(&v.to_be_bytes())
        }
        fn string(self, s: &str) -> Self {
            self.short(s.len() as u16).raw(s.as_bytes())
        }
    }

    /// Decodes to `expected`, round-trips, and fails (without panicking) when
    /// cut anywhere but at the lengths in `whole`.
    fn check(bytes: &[u8], expected: ObjectCommand, whole: &[usize]) {
        assert_eq!(ObjectCommand::decode(bytes).unwrap(), expected);
        assert_eq!(ObjectCommand::decode(&expected.encode()).unwrap(), expected);
        for cut in 1..bytes.len() {
            let got = ObjectCommand::decode(&bytes[..cut]);
            assert_eq!(got.is_ok(), whole.contains(&cut), "cut at {cut}: {got:?}");
        }
    }

    fn animation() -> Animation {
        Animation {
            frame_range: V2f { x: 1.0, y: 40.0 },
            fps: 30.0,
            blend: 0.5,
            looping: false,
            priority: 0,
            current_frame: None,
        }
    }

    #[test]
    fn animations_of_old_and_new_servers_are_read() {
        // before 5.17: no track, priority or frame
        let old = Bytes::new(6).floats(&[1.0, 40.0, 30.0, 0.5]).raw(&[1]);
        let old_len = old.0.len();
        check(
            &old.0,
            ObjectCommand::SetAnimation {
                track: TrackId::Number(0),
                animation: animation(),
            },
            &[],
        );
        // a track number is sent plus one; a name follows a 0
        for (track_bytes, track) in [
            (Bytes::default().short(3), TrackId::Number(2)),
            (
                Bytes::default().short(0).string("walk"),
                TrackId::Name("walk".into()),
            ),
        ] {
            let new = Bytes(old.0.clone())
                .raw(&track_bytes.0)
                .raw(&(-7i32).to_be_bytes())
                .floats(&[12.0]);
            check(
                &new.0,
                ObjectCommand::SetAnimation {
                    track,
                    animation: Animation {
                        priority: -7,
                        current_frame: Some(12.0),
                        ..animation()
                    },
                },
                &[old_len],
            );
        }
    }

    #[test]
    fn animation_speed_and_stop_are_read() {
        let old = Bytes::new(12).floats(&[8.0]);
        check(
            &old.0,
            ObjectCommand::SetAnimationSpeed {
                track: TrackId::Number(0),
                fps: 8.0,
            },
            &[],
        );
        let new = Bytes(old.0.clone()).short(0).string("run");
        check(
            &new.0,
            ObjectCommand::SetAnimationSpeed {
                track: TrackId::Name("run".into()),
                fps: 8.0,
            },
            &[5],
        );
        check(
            &Bytes::new(13).short(1).0,
            ObjectCommand::StopAnimation {
                track: TrackId::Number(0),
            },
            &[],
        );
    }

    #[test]
    fn texture_modifier_sprite_and_infant_are_read() {
        check(
            &Bytes::new(2).string("^[brighten").0,
            ObjectCommand::SetTextureModifier("^[brighten".into()),
            &[],
        );
        check(
            &Bytes::new(3)
                .short(1)
                .short(0xffff)
                .short(4)
                .floats(&[0.25])
                .raw(&[1])
                .0,
            ObjectCommand::SetSprite(Sprite {
                base: (1, -1),
                frames: 4,
                frame_length: 0.25,
                select_by_yaw_pitch: true,
            }),
            &[],
        );
        check(
            &Bytes::new(11).short(258).raw(&[101]).0,
            ObjectCommand::SpawnInfant {
                child: 258,
                kind: 101,
            },
            &[],
        );
    }

    #[test]
    fn bone_overrides_of_old_and_new_servers_are_read() {
        let property = |x: f32, absolute: bool, interpolation: f32| BoneProperty {
            vector: v(x, x + 1.0, x + 2.0),
            absolute,
            interpolation,
        };
        let old = Bytes::new(7)
            .string("Head")
            .floats(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        let old_len = old.0.len();
        // before protocol 44 position and rotation replaced the animation's
        let mut unscaled = property(1.0, false, 0.0);
        unscaled.vector = v(1.0, 1.0, 1.0);
        check(
            &old.0,
            ObjectCommand::SetBone {
                bone: "Head".into(),
                change: BoneOverride {
                    position: property(1.0, true, 0.0),
                    rotation: property(4.0, true, 0.0),
                    scale: unscaled,
                },
            },
            &[],
        );
        // since: scale, three glide times and a bit per absolute part
        let new = Bytes(old.0.clone())
            .floats(&[7.0, 8.0, 9.0, 0.1, 0.2, 0.3])
            .raw(&[0b101]);
        check(
            &new.0,
            ObjectCommand::SetBone {
                bone: "Head".into(),
                change: BoneOverride {
                    position: property(1.0, true, 0.1),
                    rotation: property(4.0, false, 0.2),
                    scale: property(7.0, true, 0.3),
                },
            },
            &[old_len],
        );
    }

    fn props() -> ObjectProperties {
        ObjectProperties {
            hp_max: 20,
            physical: true,
            collision_box: Aabb {
                min: v(-0.3, 0.0, -0.3),
                max: v(0.3, 1.7, 0.3),
            },
            pointable: Pointable::Blocking,
            visual: "mesh".into(),
            textures: vec!["a.png".into(), "b.png".into()],
            colors: vec![Color {
                a: 255,
                r: 1,
                g: 2,
                b: 3,
            }],
            nametag: "bob".into(),
            eye_height: 1.5,
            show_on_minimap: Some(true),
            nametag_bgcolor: Some(Color {
                a: 9,
                r: 8,
                g: 7,
                b: 6,
            }),
            node: (5, 6, 7),
            nametag_font_size: Some(12),
            step_up_mode: 1,
            ..ObjectProperties::default()
        }
    }

    #[test]
    fn properties_round_trip() {
        let p = props();
        assert_eq!(ObjectProperties::decode(&p.encode().unwrap()).unwrap(), p);
        let cmd = ObjectCommand::SetProperties(Box::new(p));
        assert_eq!(ObjectCommand::decode(&cmd.encode()).unwrap(), cmd);
    }

    /// The length of the part of properties every server sends, up to and
    /// including `use_texture_alpha`: the rest is the optional groups
    /// (modifier and shaded, minimap and background, selection box turning,
    /// node, font size and scale, step up mode).
    fn required_len(full: &[u8]) -> usize {
        let modifier = 2 + ObjectProperties::default().damage_texture_modifier.len();
        full.len() - modifier - 1 - (1 + 4) - 1 - 4 - (4 + 1) - 1
    }

    #[test]
    fn properties_from_an_older_server_keep_defaults_for_the_rest() {
        let full = ObjectProperties::default().encode().unwrap();
        let base = required_len(&full);
        let p = ObjectProperties::decode(&full[..base]).unwrap();
        assert_eq!(p, ObjectProperties::default());
        assert_eq!(p.show_on_minimap, None);
        // cut inside a later group is still an error
        assert_eq!(
            ObjectProperties::decode(&full[..base + 1]),
            Err(WireError::Truncated)
        );
    }

    #[test]
    fn properties_reject_other_versions_and_truncation() {
        let mut bytes = props().encode().unwrap();
        for cut in 0..required_len(&bytes) {
            assert!(
                ObjectProperties::decode(&bytes[..cut]).is_err(),
                "cut {cut}"
            );
        }
        bytes[0] = 3;
        assert_eq!(
            ObjectProperties::decode(&bytes),
            Err(WireError::UnsupportedVersion)
        );
    }

    #[test]
    fn physics_override_round_trips_and_older_layouts_work() {
        let p = PhysicsOverride {
            speed: 2.0,
            jump: 1.5,
            gravity: 0.25,
            sneak: false,
            sneak_glitch: true,
            new_move: false,
            speed_climb: 3.0,
            speed_walk: 0.5,
            ..PhysicsOverride::default()
        };
        let cmd = ObjectCommand::SetPhysicsOverride(p);
        let bytes = cmd.encode();
        assert_eq!(ObjectCommand::decode(&bytes).unwrap(), cmd);
        // 5.9 added 3 floats and 5.8 added 7 after the flags (1 + 12 + 3)
        let flags = 1 + 12 + 3;
        let old = ObjectCommand::decode(&bytes[..flags]).unwrap();
        let ObjectCommand::SetPhysicsOverride(old) = old else {
            panic!("not a physics override");
        };
        assert_eq!((old.speed, old.sneak, old.sneak_glitch), (2.0, false, true));
        assert_eq!((old.speed_climb, old.speed_walk), (1.0, 1.0));
        let five_eight = ObjectCommand::decode(&bytes[..flags + 28]).unwrap();
        let ObjectCommand::SetPhysicsOverride(five_eight) = five_eight else {
            panic!("not a physics override");
        };
        assert_eq!((five_eight.speed_climb, five_eight.speed_walk), (3.0, 1.0));
        // a cut inside any part is an error
        for cut in (1..flags)
            .chain(flags + 1..flags + 28)
            .chain(flags + 29..bytes.len())
        {
            assert!(ObjectCommand::decode(&bytes[..cut]).is_err(), "cut {cut}");
        }
    }

    #[test]
    fn small_commands_round_trip() {
        let cmds = [
            ObjectCommand::Punched { hp: 3 },
            ObjectCommand::ArmorGroups(vec![("fleshy".into(), 100), ("x".into(), -5)]),
            ObjectCommand::AttachTo(Attachment {
                parent: 4,
                bone: "Head".into(),
                position: v(0.0, 5.0, 0.0),
                rotation: v(0.0, 90.0, 0.0),
                force_visible: true,
            }),
        ];
        for cmd in cmds {
            let bytes = cmd.encode();
            assert_eq!(ObjectCommand::decode(&bytes).unwrap(), cmd);
            for cut in 1..bytes.len() {
                // the attachment's last byte is optional
                if matches!(cmd, ObjectCommand::AttachTo(_)) && cut == bytes.len() - 1 {
                    continue;
                }
                assert!(ObjectCommand::decode(&bytes[..cut]).is_err(), "cut {cut}");
            }
        }
    }

    #[test]
    fn random_garbage_never_panics() {
        let mut rng = Rng::new(0x0b7e_c700_0000_0001);
        for _ in 0..2000 {
            let bytes = rng.bytes(120);
            let _ = ObjectInit::decode(&bytes);
            let _ = ObjectCommand::decode(&bytes);
            // and with each command id in front, to reach every decoder
            for id in 0..=AO_CMD_STOP_ANIMATION {
                let mut message = vec![id];
                message.extend_from_slice(&bytes);
                let _ = ObjectCommand::decode(&message);
            }
        }
    }
}
