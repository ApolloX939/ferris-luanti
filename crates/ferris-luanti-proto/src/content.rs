//! Item and node definitions, as the server sends them after login.
//!
//! [`ItemDefinitions::decode`] and [`NodeDefinitions::decode`] take the
//! decompressed bodies of `TOCLIENT_ITEMDEF` and `TOCLIENT_NODEDEF` (see
//! [`ToClient::ItemDef`](crate::message::ToClient::ItemDef)). The layouts are
//! read from Luanti 5.18.0's `ItemDefinition::deSerialize`,
//! `ContentFeatures::deSerialize` and the types they use (`itemdef.cpp`,
//! `nodedef.cpp`, `tool.cpp`, `tileanimation.cpp`, `sound_spec.cpp`,
//! `util/pointabilities.cpp`); see `PROTOCOL.md` at the repository root.
//!
//! The decoders follow Luanti's client closely:
//!
//! - An unknown enum value falls back to the same default Luanti picks
//!   instead of failing, so a newer server's extra values do not break
//!   joining.
//! - Each item and node is wrapped in its own length-prefixed string, and
//!   fields appended by newer servers after the last one Ferris Luanti knows are
//!   ignored. Fields added by *older* servers' successors are optional on
//!   the wire (Luanti checks `canRead`); they take Luanti's default when
//!   absent.
//! - A version or value Luanti rejects (`SerializationError`) is an error
//!   here too.
//! - Protocol 46 (Luanti 5.10.0) and newer are handled. The one layout
//!   difference among them is that item images have no animation before
//!   protocol 51; the `_for` functions take the server's protocol.

use std::collections::{BTreeMap, HashMap};

mod lazy;
pub use lazy::{LazyItemDefinitions, LazyNodeDefinitions};

use crate::message::LATEST_PROTOCOL_VERSION;
use crate::wire::{Color, Reader, V3f, WireError};

/// `CONTENT_UNKNOWN`: the id a client uses for nodes it has no definition for
/// (`mapnode.h`, verified).
pub const CONTENT_UNKNOWN: u16 = 125;
/// `CONTENT_AIR` (`mapnode.h`, verified). Never sent in `TOCLIENT_NODEDEF`.
pub const CONTENT_AIR: u16 = 126;
/// `CONTENT_IGNORE` (`mapnode.h`, verified). Never sent in `TOCLIENT_NODEDEF`.
pub const CONTENT_IGNORE: u16 = 127;

/// Highest light level a node can emit (`LIGHT_MAX` in `light.h`, verified).
pub const LIGHT_MAX: u8 = 14;

/// The oldest `ContentFeatures` version Ferris Luanti reads (`CONTENTFEATURES_VERSION`,
/// `nodedef.h`, verified).
const CONTENT_FEATURES_VERSION: u8 = 13;
/// Tiles with special roles per node (`CF_SPECIAL_COUNT`, `nodedef.h`).
const SPECIAL_TILES: usize = 6;
/// Tiles per node face set.
const FACE_TILES: usize = 6;

/// Default `leveled_max` (`LEVELED_MAX` = `LEVELED_MASK` = 0x7F, `mapnode.h`).
const LEVELED_MAX: u8 = 0x7F;

fn unsupported_below(version: u8, minimum: u8) -> Result<(), WireError> {
    if version < minimum {
        Err(WireError::UnsupportedVersion)
    } else {
        Ok(())
    }
}

/// `u16` count, then `(string, i16)` pairs (`ItemGroupList`). A repeated name
/// keeps the last value, like Luanti's map.
fn read_groups(r: &mut Reader<'_>) -> Result<BTreeMap<String, i16>, WireError> {
    let count = r.u16()?;
    let mut groups = BTreeMap::new();
    for _ in 0..count {
        let name = r.text()?;
        groups.insert(name, r.i16()?);
    }
    Ok(groups)
}

fn read_bool(r: &mut Reader<'_>) -> Result<bool, WireError> {
    r.bool()
}

// ---------------------------------------------------------------------------
// Shared pieces
// ---------------------------------------------------------------------------

/// A sound, as `SoundSpec::serializeSimple` sends it: name, gain, pitch,
/// fade (`sound_spec.cpp`, verified).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SoundSpec {
    /// Sound group name; empty for none.
    pub name: String,
    /// Volume multiplier.
    pub gain: f32,
    /// Pitch multiplier.
    pub pitch: f32,
    /// Fade-in/out time.
    pub fade: f32,
}

impl Default for SoundSpec {
    fn default() -> Self {
        Self {
            name: String::new(),
            gain: 1.0,
            pitch: 1.0,
            fade: 0.0,
        }
    }
}

impl SoundSpec {
    fn read(r: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(Self {
            name: r.text()?,
            gain: r.f32()?,
            pitch: r.f32()?,
            fade: r.f32()?,
        })
    }
}

/// A texture animation (`TileAnimationParams`, `tileanimation.cpp`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TileAnimation {
    /// Not animated (type 0, and any type Ferris Luanti does not know).
    #[default]
    None,
    /// Frames stacked vertically (type 1).
    VerticalFrames {
        /// Width of the aspect ratio of one frame.
        aspect_w: u16,
        /// Height of the aspect ratio of one frame.
        aspect_h: u16,
        /// Length of the whole animation in seconds.
        length: f32,
    },
    /// A grid of frames (type 2).
    Sheet2d {
        /// Frames across.
        frames_w: u8,
        /// Frames down.
        frames_h: u8,
        /// Seconds per frame.
        frame_length: f32,
    },
}

impl TileAnimation {
    fn read(r: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(match r.u8()? {
            1 => Self::VerticalFrames {
                aspect_w: r.u16()?,
                aspect_h: r.u16()?,
                length: r.f32()?,
            },
            2 => Self::Sheet2d {
                frames_w: r.u8()?,
                frames_h: r.u8()?,
                frame_length: r.f32()?,
            },
            _ => Self::None,
        })
    }
}

/// An axis-aligned box (`aabb3f`), two [`V3f`] corners. In the boxes of node
/// and object definitions the unit is one node, so a full node reaches from
/// -0.5 to 0.5 around its middle, as a mod writes it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Aabb {
    /// Minimum corner.
    pub min: V3f,
    /// Maximum corner.
    pub max: V3f,
}

impl Aabb {
    /// A box of a node's shape. The wire has ten units to a node
    /// (`read_nodebox` multiplies by `BS`).
    fn read(r: &mut Reader<'_>) -> Result<Self, WireError> {
        let mut corner = || {
            let V3f { x, y, z } = r.v3f()?;
            Ok::<_, WireError>(V3f {
                x: x / 10.0,
                y: y / 10.0,
                z: z / 10.0,
            })
        };
        Ok(Self {
            min: corner()?,
            max: corner()?,
        })
    }
}

/// How a thing can be pointed at (`PointabilityType`). Unknown values read as
/// [`Pointable::Yes`], as in Luanti.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Pointable {
    /// Can be pointed at.
    #[default]
    Yes,
    /// Cannot be pointed at.
    No,
    /// Blocks the pointing ray without being selectable.
    Blocking,
}

impl Pointable {
    fn from_u8(v: u8) -> Self {
        // POINTABLE_NOT is 0 and POINTABLE 1, as the old bool was sent
        match v {
            0 => Self::No,
            2 => Self::Blocking,
            _ => Self::Yes,
        }
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, WireError> {
        Ok(Self::from_u8(r.u8()?))
    }
}

// ---------------------------------------------------------------------------
// Items
// ---------------------------------------------------------------------------

/// The kind of an item (`ItemType`). Unknown values read as
/// [`ItemType::None`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ItemType {
    /// A plain item.
    #[default]
    None,
    /// Placeable as a node.
    Node,
    /// A craftitem.
    Craft,
    /// A tool.
    Tool,
}

impl ItemType {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Node,
            2 => Self::Craft,
            3 => Self::Tool,
            _ => Self::None,
        }
    }
}

/// What a touch does (`TouchInteractionMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TouchMode {
    /// Long press digs, short press places.
    LongDigShortPlace,
    /// Short press digs, long press places.
    ShortDigLongPlace,
    /// Depends on the user's client setting.
    #[default]
    User,
}

/// Touch behavior for each kind of target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TouchInteraction {
    /// When pointing at nothing.
    pub pointed_nothing: TouchMode,
    /// When pointing at a node.
    pub pointed_node: TouchMode,
    /// When pointing at an object.
    pub pointed_object: TouchMode,
}

impl TouchInteraction {
    fn read(r: &mut Reader<'_>) -> Result<Self, WireError> {
        // an out-of-range value keeps the default (`TouchInteractionMode_USER`)
        let mode = |v: u8| match v {
            0 => Some(TouchMode::LongDigShortPlace),
            1 => Some(TouchMode::ShortDigLongPlace),
            2 => Some(TouchMode::User),
            _ => None,
        };
        let mut t = Self::default();
        if let Some(m) = mode(r.u8()?) {
            t.pointed_nothing = m;
        }
        if let Some(m) = mode(r.u8()?) {
            t.pointed_node = m;
        }
        if let Some(m) = mode(r.u8()?) {
            t.pointed_object = m;
        }
        Ok(t)
    }
}

/// The first protocol with animated item images.
const ITEM_ANIMATION_PROTOCOL: u16 = 51;

/// An item image and its animation (`ItemImageDef`).
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ItemImage {
    /// Texture name.
    pub name: String,
    /// Animation.
    pub animation: TileAnimation,
}

impl ItemImage {
    /// Before protocol 51 an item image is only its name
    /// (`ItemImageDef::serialize`).
    fn read(r: &mut Reader<'_>, protocol: u16) -> Result<Self, WireError> {
        Ok(Self {
            name: r.text()?,
            animation: if protocol < ITEM_ANIMATION_PROTOCOL {
                TileAnimation::None
            } else {
                TileAnimation::read(r)?
            },
        })
    }
}

/// How fast a tool digs one group (`ToolGroupCap`).
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ToolGroupCap {
    /// How many uses before the tool wears out.
    pub uses: i16,
    /// Highest level this tool can dig.
    pub max_level: i16,
    /// Dig time in seconds for each level: `(level, seconds)`.
    pub times: Vec<(i16, f32)>,
}

/// What a tool can do (`ToolCapabilities`, `tool.cpp`).
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ToolCapabilities {
    /// Seconds between full-strength punches.
    pub full_punch_interval: f32,
    /// Highest `level` group of a node that still drops its item.
    pub max_drop_level: i16,
    /// Digging abilities by group.
    pub group_caps: BTreeMap<String, ToolGroupCap>,
    /// Damage dealt by group.
    pub damage_groups: BTreeMap<String, i16>,
    /// Punches before the tool wears out; 0 for older layouts.
    pub punch_attack_uses: u16,
}

impl ToolCapabilities {
    fn decode(data: &[u8]) -> Result<Self, WireError> {
        let mut r = Reader::new(data);
        let version = r.u8()?;
        unsupported_below(version, 4)?;
        let full_punch_interval = r.f32()?;
        let max_drop_level = r.i16()?;
        let mut group_caps = BTreeMap::new();
        for _ in 0..r.u32()? {
            let name = r.text()?;
            let uses = r.i16()?;
            let max_level = r.i16()?;
            let mut times = Vec::new();
            for _ in 0..r.u32()? {
                times.push((r.i16()?, r.f32()?));
            }
            group_caps.insert(
                name,
                ToolGroupCap {
                    uses,
                    max_level,
                    times,
                },
            );
        }
        let mut damage_groups = BTreeMap::new();
        for _ in 0..r.u32()? {
            let name = r.text()?;
            damage_groups.insert(name, r.i16()?);
        }
        let punch_attack_uses = if version >= 5 { r.u16()? } else { 0 };
        Ok(Self {
            full_punch_interval,
            max_drop_level,
            group_caps,
            damage_groups,
            punch_attack_uses,
        })
    }
}

/// How an item's wear bar is colored (`WearBarParams`).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct WearBar {
    /// Whether colors blend between stops.
    pub blend_linear: bool,
    /// `(position 0..=1, color)` stops, in the order sent.
    pub stops: Vec<(f32, Color)>,
}

impl WearBar {
    fn read(r: &mut Reader<'_>) -> Result<Self, WireError> {
        if r.u8()? > 1 {
            return Err(WireError::UnsupportedVersion);
        }
        let blend_linear = match r.u8()? {
            0 => false,
            1 => true,
            _ => return Err(WireError::Invalid),
        };
        let count = r.u16()?;
        if count == 0 {
            return Err(WireError::Invalid);
        }
        let mut stops = Vec::new();
        for _ in 0..count {
            let key = r.f32()?;
            if !(0.0..=1.0).contains(&key) && !key.is_nan() {
                return Err(WireError::Invalid);
            }
            stops.push((key, r.color()?));
        }
        Ok(Self {
            blend_linear,
            stops,
        })
    }
}

/// What can be pointed at, by name and group (`Pointabilities`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Pointabilities {
    /// Per node name.
    pub nodes: BTreeMap<String, Pointable>,
    /// Per node group.
    pub node_groups: BTreeMap<String, Pointable>,
    /// Per object name.
    pub objects: BTreeMap<String, Pointable>,
    /// Per object group.
    pub object_groups: BTreeMap<String, Pointable>,
}

impl Pointabilities {
    fn decode(data: &[u8]) -> Result<Self, WireError> {
        fn map(r: &mut Reader<'_>) -> Result<BTreeMap<String, Pointable>, WireError> {
            let mut out = BTreeMap::new();
            for _ in 0..r.u32()? {
                let name = r.text()?;
                out.insert(name, Pointable::read(r)?);
            }
            Ok(out)
        }
        let mut r = Reader::new(data);
        if r.u8()? != 0 {
            return Err(WireError::UnsupportedVersion);
        }
        Ok(Self {
            nodes: map(&mut r)?,
            node_groups: map(&mut r)?,
            objects: map(&mut r)?,
            object_groups: map(&mut r)?,
        })
    }
}

/// One item's definition (`ItemDefinition`).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ItemDefinition {
    /// Kind of item.
    pub item_type: ItemType,
    /// Registered name, such as `default:stone`.
    pub name: String,
    /// Full description.
    pub description: String,
    /// One-line description; empty from servers before 5.4.
    pub short_description: String,
    /// Inventory image.
    pub inventory_image: ItemImage,
    /// Image shown when wielded.
    pub wield_image: ItemImage,
    /// Image drawn over the inventory image.
    pub inventory_overlay: ItemImage,
    /// Image drawn over the wield image.
    pub wield_overlay: ItemImage,
    /// Wield image scale.
    pub wield_scale: V3f,
    /// Largest stack.
    pub stack_max: i16,
    /// Whether the item can be used (`on_use`).
    pub usable: bool,
    /// Whether liquids are pointable with this item.
    pub liquids_pointable: bool,
    /// Tool abilities, if any.
    pub tool_capabilities: Option<ToolCapabilities>,
    /// Groups and their ratings.
    pub groups: BTreeMap<String, i16>,
    /// Node to predict when placing, client side.
    pub node_placement_prediction: String,
    /// Sound on placing.
    pub sound_place: SoundSpec,
    /// Sound on a failed placement.
    pub sound_place_failed: SoundSpec,
    /// Sound on use.
    pub sound_use: SoundSpec,
    /// Sound on use in air.
    pub sound_use_air: SoundSpec,
    /// Pointing range, or negative for the default.
    pub range: f32,
    /// Palette image.
    pub palette_image: String,
    /// Color.
    pub color: Color,
    /// `param2` to predict when placing.
    pub place_param2: Option<u8>,
    /// Whether wallmounted placement may rotate vertically.
    pub wallmounted_rotate_vertical: bool,
    /// Touch behavior.
    pub touch_interaction: TouchInteraction,
    /// Per-item pointability overrides.
    pub pointabilities: Option<Pointabilities>,
    /// Wear bar look.
    pub wear_bar: Option<WearBar>,
}

impl ItemDefinition {
    /// Reads just the name of an encoded item, after the checks that do not
    /// need the rest of it (the version).
    fn peek_name(data: &[u8]) -> Result<String, WireError> {
        let mut r = Reader::new(data);
        unsupported_below(r.u8()?, 6)?;
        let _item_type = r.u8()?;
        r.text()
    }

    fn decode(data: &[u8], protocol: u16) -> Result<Self, WireError> {
        let mut r = Reader::new(data);
        unsupported_below(r.u8()?, 6)?;
        let item_type = ItemType::from_u8(r.u8()?);
        let name = r.text()?;
        let description = r.text()?;
        let inventory_image = ItemImage::read(&mut r, protocol)?;
        let wield_image = ItemImage::read(&mut r, protocol)?;
        let wield_scale = r.v3f()?;
        let stack_max = r.i16()?;
        let usable = read_bool(&mut r)?;
        let liquids_pointable = read_bool(&mut r)?;
        let tool_bytes = r.string()?;
        let tool_capabilities = if tool_bytes.is_empty() {
            None
        } else {
            Some(ToolCapabilities::decode(tool_bytes)?)
        };
        let groups = read_groups(&mut r)?;
        let node_placement_prediction = r.text()?;
        let sound_place = SoundSpec::read(&mut r)?;
        let sound_place_failed = SoundSpec::read(&mut r)?;
        let range = r.f32()?;
        let palette_image = r.text()?;
        let color = r.color()?;
        let inventory_overlay = ItemImage::read(&mut r, protocol)?;
        let wield_overlay = ItemImage::read(&mut r, protocol)?;

        let mut def = Self {
            item_type,
            name,
            description,
            short_description: String::new(),
            inventory_image,
            wield_image,
            inventory_overlay,
            wield_overlay,
            wield_scale,
            stack_max,
            usable,
            liquids_pointable,
            tool_capabilities,
            groups,
            node_placement_prediction,
            sound_place,
            sound_place_failed,
            sound_use: SoundSpec::default(),
            sound_use_air: SoundSpec::default(),
            range,
            palette_image,
            color,
            place_param2: None,
            wallmounted_rotate_vertical: false,
            touch_interaction: TouchInteraction::default(),
            pointabilities: None,
            wear_bar: None,
        };

        // Fields appended by later Luanti versions, each present only if the
        // sender is new enough (`canRead` in `ItemDefinition::deSerialize`).
        // >= 5.4.0-dev
        if r.remaining() == 0 {
            return Ok(def);
        }
        def.short_description = r.text()?;
        // >= 5.5.0-dev has nothing for protocol 44 and up
        // >= 5.7.0-dev
        if r.remaining() == 0 {
            return Ok(def);
        }
        def.sound_use = SoundSpec::read(&mut r)?;
        def.sound_use_air = SoundSpec::read(&mut r)?;
        // >= 5.8.0-dev
        if r.remaining() == 0 {
            return Ok(def);
        }
        if read_bool(&mut r)? {
            def.place_param2 = Some(r.u8()?);
        }
        // >= 5.9.0-dev
        if r.remaining() == 0 {
            return Ok(def);
        }
        def.wallmounted_rotate_vertical = read_bool(&mut r)?;
        def.touch_interaction = TouchInteraction::read(&mut r)?;
        let pointability_bytes = r.string()?;
        if !pointability_bytes.is_empty() {
            def.pointabilities = Some(Pointabilities::decode(pointability_bytes)?);
        }
        if read_bool(&mut r)? {
            def.wear_bar = Some(WearBar::read(&mut r)?);
        }
        Ok(def)
    }
}

/// All item definitions and aliases (`ItemDefManager`).
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ItemDefinitions {
    items: BTreeMap<String, ItemDefinition>,
    aliases: BTreeMap<String, String>,
}

impl ItemDefinitions {
    /// Decodes the decompressed body of `TOCLIENT_ITEMDEF`, as a server of
    /// the latest protocol writes it.
    pub fn decode(data: &[u8]) -> Result<Self, WireError> {
        Self::decode_for(data, LATEST_PROTOCOL_VERSION)
    }

    /// The same for a server speaking `protocol`.
    pub fn decode_for(data: &[u8], protocol: u16) -> Result<Self, WireError> {
        let mut r = Reader::new(data);
        if r.u8()? != 0 {
            return Err(WireError::UnsupportedVersion);
        }
        let mut defs = Self::default();
        for _ in 0..r.u16()? {
            let item = ItemDefinition::decode(r.string()?, protocol)?;
            defs.items.insert(item.name.clone(), item);
        }
        for _ in 0..r.u16()? {
            let alias = r.text()?;
            let target = r.text()?;
            defs.aliases.insert(alias, target);
        }
        Ok(defs)
    }

    /// Number of items.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether there are no items.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Looks up an item by name, following one level of alias (Luanti does
    /// not chain aliases).
    pub fn get(&self, name: &str) -> Option<&ItemDefinition> {
        let name = self.aliases.get(name).map_or(name, String::as_str);
        self.items.get(name)
    }

    /// All items, ordered by name.
    pub fn iter(&self) -> impl Iterator<Item = &ItemDefinition> {
        self.items.values()
    }

    /// All aliases, as `(alias, target)`.
    pub fn aliases(&self) -> impl Iterator<Item = (&str, &str)> {
        self.aliases.iter().map(|(a, t)| (a.as_str(), t.as_str()))
    }
}

// ---------------------------------------------------------------------------
// Nodes
// ---------------------------------------------------------------------------

/// How a node is drawn (`NodeDrawType`). Unknown values read as
/// [`DrawType::Normal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum DrawType {
    /// A basic solid block.
    #[default]
    Normal,
    /// Nothing is drawn.
    Airlike,
    /// Liquid source.
    Liquid,
    /// Flowing liquid.
    FlowingLiquid,
    /// Glass-like.
    Glasslike,
    /// Leaves-like.
    Allfaces,
    /// `Allfaces` or `Normal` by client setting.
    AllfacesOptional,
    /// Torch-like.
    Torchlike,
    /// Sign-like.
    Signlike,
    /// Plant-like.
    Plantlike,
    /// Fence-like.
    Fencelike,
    /// Rail-like.
    Raillike,
    /// Drawn from node boxes.
    Nodebox,
    /// Framed glass.
    GlasslikeFramed,
    /// Fire-like.
    Firelike,
    /// Framed glass, or plain by client setting.
    GlasslikeFramedOptional,
    /// A mesh.
    Mesh,
    /// Plant-like, growing from the node below.
    PlantlikeRooted,
}

impl DrawType {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Airlike,
            2 => Self::Liquid,
            3 => Self::FlowingLiquid,
            4 => Self::Glasslike,
            5 => Self::Allfaces,
            6 => Self::AllfacesOptional,
            7 => Self::Torchlike,
            8 => Self::Signlike,
            9 => Self::Plantlike,
            10 => Self::Fencelike,
            11 => Self::Raillike,
            12 => Self::Nodebox,
            13 => Self::GlasslikeFramed,
            14 => Self::Firelike,
            15 => Self::GlasslikeFramedOptional,
            16 => Self::Mesh,
            17 => Self::PlantlikeRooted,
            _ => Self::Normal,
        }
    }
}

/// What `param1` means (`ContentParamType`). Unknown values read as `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ParamType {
    /// Unused.
    #[default]
    None,
    /// Light.
    Light,
}

/// What `param2` means (`ContentParamType2`). Unknown values read as `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ParamType2 {
    /// Unused.
    #[default]
    None,
    /// A full 8-bit value.
    Full,
    /// Flowing liquid properties.
    FlowingLiquid,
    /// Facing direction with axis rotation.
    Facedir,
    /// Wall-mounted direction.
    Wallmounted,
    /// Level.
    Leveled,
    /// Rotation in 1.5 degree steps.
    Degrotate,
    /// Mesh options for plantlike nodes.
    Meshoptions,
    /// Palette color index.
    Color,
    /// Color plus facedir.
    ColoredFacedir,
    /// Color plus wallmounted.
    ColoredWallmounted,
    /// Glasslike liquid level.
    GlasslikeLiquidLevel,
    /// Color plus degrotate.
    ColoredDegrotate,
    /// Four directions.
    FourDir,
    /// Color plus four directions.
    ColoredFourDir,
}

impl ParamType2 {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Full,
            2 => Self::FlowingLiquid,
            3 => Self::Facedir,
            4 => Self::Wallmounted,
            5 => Self::Leveled,
            6 => Self::Degrotate,
            7 => Self::Meshoptions,
            8 => Self::Color,
            9 => Self::ColoredFacedir,
            10 => Self::ColoredWallmounted,
            11 => Self::GlasslikeLiquidLevel,
            12 => Self::ColoredDegrotate,
            13 => Self::FourDir,
            14 => Self::ColoredFourDir,
            _ => Self::None,
        }
    }
}

/// Liquid behavior (`LiquidType`). Unknown values read as `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum LiquidType {
    /// Not a liquid.
    #[default]
    None,
    /// Flowing liquid.
    Flowing,
    /// Liquid source.
    Source,
}

/// How transparency works (`AlphaMode`). Unknown values, and the legacy
/// compatibility value, read as `Opaque`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AlphaMode {
    /// Alpha-blended.
    Blend,
    /// Fully transparent or fully opaque per pixel.
    Clip,
    /// Opaque.
    #[default]
    Opaque,
}

/// How a tile's texture is aligned (`AlignStyle`). Unknown values read as
/// `Node`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum AlignStyle {
    /// Aligned to the node.
    #[default]
    Node,
    /// Aligned to the world.
    World,
    /// Per the definition's `scale`.
    UserDefined,
}

/// Several boxes per direction, for connected nodeboxes (`NodeBoxConnected`).
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ConnectedBoxes {
    /// Always-present boxes.
    pub fixed: Vec<Aabb>,
    /// Added when connected on top.
    pub connect_top: Vec<Aabb>,
    /// Added when connected below.
    pub connect_bottom: Vec<Aabb>,
    /// Added when connected in front.
    pub connect_front: Vec<Aabb>,
    /// Added when connected left.
    pub connect_left: Vec<Aabb>,
    /// Added when connected behind.
    pub connect_back: Vec<Aabb>,
    /// Added when connected right.
    pub connect_right: Vec<Aabb>,
    /// Added when not connected on top.
    pub disconnected_top: Vec<Aabb>,
    /// Added when not connected below.
    pub disconnected_bottom: Vec<Aabb>,
    /// Added when not connected in front.
    pub disconnected_front: Vec<Aabb>,
    /// Added when not connected left.
    pub disconnected_left: Vec<Aabb>,
    /// Added when not connected behind.
    pub disconnected_back: Vec<Aabb>,
    /// Added when not connected right.
    pub disconnected_right: Vec<Aabb>,
    /// Added when not connected at all.
    pub disconnected: Vec<Aabb>,
    /// Added when not connected on any side.
    pub disconnected_sides: Vec<Aabb>,
}

/// A node's shape (`NodeBox`).
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum NodeBox {
    /// A full cube.
    #[default]
    Regular,
    /// Fixed boxes.
    Fixed(Vec<Aabb>),
    /// Fixed boxes whose height follows `param2`.
    Leveled(Vec<Aabb>),
    /// Boxes for each mounting position.
    WallMounted {
        /// Mounted on a ceiling.
        top: Aabb,
        /// Mounted on a floor.
        bottom: Aabb,
        /// Mounted on a wall.
        side: Aabb,
    },
    /// Boxes that depend on neighbors.
    Connected(Box<ConnectedBoxes>),
}

impl NodeBox {
    fn read(r: &mut Reader<'_>) -> Result<Self, WireError> {
        fn boxes(r: &mut Reader<'_>) -> Result<Vec<Aabb>, WireError> {
            let count = r.u16()?;
            let mut out = Vec::new();
            for _ in 0..count {
                out.push(Aabb::read(r)?);
            }
            Ok(out)
        }
        unsupported_below(r.u8()?, 6)?;
        Ok(match r.u8()? {
            1 => Self::Fixed(boxes(r)?),
            2 => Self::WallMounted {
                top: Aabb::read(r)?,
                bottom: Aabb::read(r)?,
                side: Aabb::read(r)?,
            },
            3 => Self::Leveled(boxes(r)?),
            4 => Self::Connected(Box::new(ConnectedBoxes {
                fixed: boxes(r)?,
                connect_top: boxes(r)?,
                connect_bottom: boxes(r)?,
                connect_front: boxes(r)?,
                connect_left: boxes(r)?,
                connect_back: boxes(r)?,
                connect_right: boxes(r)?,
                disconnected_top: boxes(r)?,
                disconnected_bottom: boxes(r)?,
                disconnected_front: boxes(r)?,
                disconnected_left: boxes(r)?,
                disconnected_back: boxes(r)?,
                disconnected_right: boxes(r)?,
                disconnected: boxes(r)?,
                disconnected_sides: boxes(r)?,
            })),
            _ => Self::Regular,
        })
    }
}

/// A face texture (`TileDef`).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TileDef {
    /// Texture name.
    pub name: String,
    /// Animation.
    pub animation: TileAnimation,
    /// Whether back faces are culled.
    pub backface_culling: bool,
    /// Tileable horizontally.
    pub tileable_horizontal: bool,
    /// Tileable vertically.
    pub tileable_vertical: bool,
    /// Tint, if the tile has its own color (alpha is 255).
    pub color: Option<Color>,
    /// Texture scale; 0 means unset.
    pub scale: u8,
    /// Alignment.
    pub align_style: AlignStyle,
}

impl TileDef {
    fn read(r: &mut Reader<'_>) -> Result<Self, WireError> {
        const BACKFACE_CULLING: u16 = 1 << 0;
        const TILEABLE_HORIZONTAL: u16 = 1 << 1;
        const TILEABLE_VERTICAL: u16 = 1 << 2;
        const HAS_COLOR: u16 = 1 << 3;
        const HAS_SCALE: u16 = 1 << 4;
        const HAS_ALIGN_STYLE: u16 = 1 << 5;

        unsupported_below(r.u8()?, 6)?;
        let name = r.text()?;
        let animation = TileAnimation::read(r)?;
        let flags = r.u16()?;
        let color = if flags & HAS_COLOR != 0 {
            let (red, green, blue) = (r.u8()?, r.u8()?, r.u8()?);
            Some(Color {
                a: 255,
                r: red,
                g: green,
                b: blue,
            })
        } else {
            None
        };
        let scale = if flags & HAS_SCALE != 0 { r.u8()? } else { 0 };
        let align_style = if flags & HAS_ALIGN_STYLE != 0 {
            match r.u8()? {
                1 => AlignStyle::World,
                2 => AlignStyle::UserDefined,
                _ => AlignStyle::Node,
            }
        } else {
            AlignStyle::Node
        };
        Ok(Self {
            name,
            animation,
            backface_culling: flags & BACKFACE_CULLING != 0,
            tileable_horizontal: flags & TILEABLE_HORIZONTAL != 0,
            tileable_vertical: flags & TILEABLE_VERTICAL != 0,
            color,
            scale,
            align_style,
        })
    }

    fn read_array<const N: usize>(r: &mut Reader<'_>) -> Result<[Self; N], WireError> {
        let mut tiles = Vec::with_capacity(N);
        for _ in 0..N {
            tiles.push(Self::read(r)?);
        }
        tiles.try_into().map_err(|_| WireError::Invalid)
    }
}

/// One node type's definition (`ContentFeatures`).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ContentFeatures {
    /// Registered name, such as `default:stone`.
    pub name: String,
    /// Groups and their ratings.
    pub groups: BTreeMap<String, i16>,
    /// Meaning of `param1`.
    pub param_type: ParamType,
    /// Meaning of `param2`.
    pub param_type_2: ParamType2,
    /// How the node is drawn.
    pub draw_type: DrawType,
    /// Mesh file, for mesh nodes.
    pub mesh: String,
    /// Visual scale.
    pub visual_scale: f32,
    /// The six face tiles.
    pub tiles: [TileDef; FACE_TILES],
    /// The six overlay tiles.
    pub overlay_tiles: [TileDef; FACE_TILES],
    /// Special tiles, such as flowing liquid.
    pub special_tiles: [TileDef; SPECIAL_TILES],
    /// Transparency mode.
    pub alpha: AlphaMode,
    /// Node color.
    pub color: Color,
    /// Palette image name.
    pub palette_name: String,
    /// Waving type for leaves and plants.
    pub waving: u8,
    /// Sides a connected node connects on.
    pub connect_sides: u8,
    /// Ids of nodes this one connects to.
    pub connects_to_ids: Vec<u16>,
    /// Color drawn when the camera is inside.
    pub post_effect_color: Color,
    /// Whether that color is affected by light.
    pub post_effect_color_shaded: bool,
    /// Default level for leveled nodes.
    pub leveled: u8,
    /// Highest level.
    pub leveled_max: u8,
    /// Whether light passes through.
    pub light_propagates: bool,
    /// Whether sunlight passes through.
    pub sunlight_propagates: bool,
    /// Light emitted, 0 to [`LIGHT_MAX`].
    pub light_source: u8,
    /// Whether mapgen may replace it.
    pub is_ground_content: bool,
    /// Whether players collide with it.
    pub walkable: bool,
    /// How it can be pointed at.
    pub pointable: Pointable,
    /// Whether it can be dug.
    pub diggable: bool,
    /// Whether it can be climbed.
    pub climbable: bool,
    /// Whether nodes can be placed into it.
    pub buildable_to: bool,
    /// Whether right-clicking does something.
    pub rightclickable: bool,
    /// Damage per second to a player inside.
    pub damage_per_second: u32,
    /// Liquid kind.
    pub liquid_type: LiquidType,
    /// Whether movement inside is liquid-like.
    pub liquid_move_physics: bool,
    /// The flowing version of this liquid.
    pub liquid_alternative_flowing: String,
    /// The source version of this liquid.
    pub liquid_alternative_source: String,
    /// Liquid viscosity.
    pub liquid_viscosity: u8,
    /// Whether a liquid source can regenerate.
    pub liquid_renewable: bool,
    /// How far liquid flows.
    pub liquid_range: u8,
    /// Breath lost per second inside.
    pub drowning: u8,
    /// Whether liquids may flood it.
    pub floodable: bool,
    /// Movement resistance inside.
    pub move_resistance: u8,
    /// Shape for drawing.
    pub node_box: NodeBox,
    /// Shape for selecting.
    pub selection_box: NodeBox,
    /// Shape for collision.
    pub collision_box: NodeBox,
    /// Footstep sound.
    pub sound_footstep: SoundSpec,
    /// Sound while digging.
    pub sound_dig: SoundSpec,
    /// Sound after digging.
    pub sound_dug: SoundSpec,
    /// Legacy simple facedir.
    pub legacy_facedir_simple: bool,
    /// Legacy wallmounted.
    pub legacy_wallmounted: bool,
    /// Node predicted to replace it when dug, client side.
    pub node_dig_prediction: String,
}

impl ContentFeatures {
    /// Reads just the name of an encoded node, after the version check.
    fn peek_name(data: &[u8]) -> Result<String, WireError> {
        let mut r = Reader::new(data);
        unsupported_below(r.u8()?, CONTENT_FEATURES_VERSION)?;
        r.text()
    }

    fn decode(data: &[u8]) -> Result<Self, WireError> {
        let mut r = Reader::new(data);
        unsupported_below(r.u8()?, CONTENT_FEATURES_VERSION)?;
        let name = r.text()?;
        let groups = read_groups(&mut r)?;
        let param_type = match r.u8()? {
            1 => ParamType::Light,
            _ => ParamType::None,
        };
        let param_type_2 = ParamType2::from_u8(r.u8()?);
        let draw_type = DrawType::from_u8(r.u8()?);
        let mesh = r.text()?;
        let visual_scale = r.f32()?;
        if r.u8()? != FACE_TILES as u8 {
            return Err(WireError::Invalid);
        }
        let tiles = TileDef::read_array::<FACE_TILES>(&mut r)?;
        let overlay_tiles = TileDef::read_array::<FACE_TILES>(&mut r)?;
        if r.u8()? != SPECIAL_TILES as u8 {
            return Err(WireError::Invalid);
        }
        let special_tiles = TileDef::read_array::<SPECIAL_TILES>(&mut r)?;
        let legacy_alpha = r.u8()?;
        let (red, green, blue) = (r.u8()?, r.u8()?, r.u8()?);
        let palette_name = r.text()?;
        let waving = r.u8()?;
        let connect_sides = r.u8()?;
        let mut connects_to_ids = Vec::new();
        for _ in 0..r.u16()? {
            connects_to_ids.push(r.u16()?);
        }
        let post_effect_color = r.color()?;
        let leveled = r.u8()?;
        let light_propagates = read_bool(&mut r)?;
        let sunlight_propagates = read_bool(&mut r)?;
        let light_source = r.u8()?.min(LIGHT_MAX);
        let is_ground_content = read_bool(&mut r)?;
        let walkable = read_bool(&mut r)?;
        let pointable = Pointable::read(&mut r)?;
        let diggable = read_bool(&mut r)?;
        let climbable = read_bool(&mut r)?;
        let buildable_to = read_bool(&mut r)?;
        let rightclickable = read_bool(&mut r)?;
        let damage_per_second = r.u32()?;
        let liquid_type = match r.u8()? {
            1 => LiquidType::Flowing,
            2 => LiquidType::Source,
            _ => LiquidType::None,
        };
        let liquid_alternative_flowing = r.text()?;
        let liquid_alternative_source = r.text()?;
        let liquid_viscosity = r.u8()?;
        let liquid_renewable = read_bool(&mut r)?;
        let liquid_range = r.u8()?;
        let drowning = r.u8()?;
        let floodable = read_bool(&mut r)?;
        let node_box = NodeBox::read(&mut r)?;
        let selection_box = NodeBox::read(&mut r)?;
        let collision_box = NodeBox::read(&mut r)?;
        let sound_footstep = SoundSpec::read(&mut r)?;
        let sound_dig = SoundSpec::read(&mut r)?;
        let sound_dug = SoundSpec::read(&mut r)?;
        let legacy_facedir_simple = read_bool(&mut r)?;
        let legacy_wallmounted = read_bool(&mut r)?;

        let mut f = Self {
            name,
            groups,
            param_type,
            param_type_2,
            draw_type,
            mesh,
            visual_scale,
            tiles,
            overlay_tiles,
            special_tiles,
            // set below; the legacy value is only used when the explicit
            // mode (>= 5.4) is missing
            alpha: AlphaMode::Opaque,
            color: Color {
                a: 255,
                r: red,
                g: green,
                b: blue,
            },
            palette_name,
            waving,
            connect_sides,
            connects_to_ids,
            post_effect_color,
            post_effect_color_shaded: false,
            leveled,
            leveled_max: LEVELED_MAX,
            light_propagates,
            sunlight_propagates,
            light_source,
            is_ground_content,
            walkable,
            pointable,
            diggable,
            climbable,
            buildable_to,
            rightclickable,
            damage_per_second,
            liquid_type,
            liquid_move_physics: liquid_type != LiquidType::None,
            liquid_alternative_flowing,
            liquid_alternative_source,
            liquid_viscosity,
            liquid_renewable,
            liquid_range,
            drowning,
            floodable,
            move_resistance: liquid_viscosity,
            node_box,
            selection_box,
            collision_box,
            sound_footstep,
            sound_dig,
            sound_dug,
            legacy_facedir_simple,
            legacy_wallmounted,
            node_dig_prediction: String::new(),
        };
        f.alpha = f.alpha_from_legacy(legacy_alpha);

        // Fields appended by later Luanti versions (`canRead` chain in
        // `ContentFeatures::deSerialize`).
        f.node_dig_prediction = r.text()?;
        // >= 5.3.0-dev
        if r.remaining() == 0 {
            return Ok(f);
        }
        f.leveled_max = r.u8()?;
        // >= 5.4.0-dev
        if r.remaining() == 0 {
            return Ok(f);
        }
        f.alpha = match r.u8()? {
            0 => AlphaMode::Blend,
            1 => AlphaMode::Clip,
            _ => AlphaMode::Opaque,
        };
        // >= 5.5.0-dev
        if r.remaining() == 0 {
            return Ok(f);
        }
        f.move_resistance = r.u8()?;
        f.liquid_move_physics = read_bool(&mut r)?;
        // >= 5.8.0-dev
        if r.remaining() == 0 {
            return Ok(f);
        }
        f.post_effect_color_shaded = read_bool(&mut r)?;
        Ok(f)
    }

    /// `ContentFeatures::setAlphaFromLegacy`: servers before 5.4 send only a
    /// legacy alpha byte, whose meaning depends on the draw type.
    fn alpha_from_legacy(&self, legacy: u8) -> AlphaMode {
        let opaque = legacy == 255;
        match self.draw_type {
            DrawType::Normal => {
                if opaque {
                    AlphaMode::Opaque
                } else {
                    AlphaMode::Clip
                }
            }
            DrawType::Liquid | DrawType::FlowingLiquid => {
                if opaque {
                    AlphaMode::Opaque
                } else {
                    AlphaMode::Blend
                }
            }
            _ => {
                if opaque {
                    AlphaMode::Clip
                } else {
                    AlphaMode::Blend
                }
            }
        }
    }
}

impl Default for TileDef {
    /// Luanti's defaults (`TileDef` in `nodedef.h`): culled back faces and
    /// tiling in both directions.
    fn default() -> Self {
        Self {
            name: String::new(),
            animation: TileAnimation::None,
            backface_culling: true,
            tileable_horizontal: true,
            tileable_vertical: true,
            color: None,
            scale: 0,
            align_style: AlignStyle::Node,
        }
    }
}

impl Default for ContentFeatures {
    /// The defaults a node starts with before a game's definitions are
    /// applied (`ContentFeatures::reset` in `nodedef.cpp`, verified): solid,
    /// pointable, diggable, with `dig_immediate` group 2.
    fn default() -> Self {
        Self {
            name: String::new(),
            groups: BTreeMap::from([("dig_immediate".to_string(), 2)]),
            param_type: ParamType::None,
            param_type_2: ParamType2::None,
            draw_type: DrawType::Normal,
            mesh: String::new(),
            visual_scale: 1.0,
            tiles: std::array::from_fn(|_| TileDef::default()),
            overlay_tiles: std::array::from_fn(|_| TileDef::default()),
            special_tiles: std::array::from_fn(|_| TileDef::default()),
            alpha: AlphaMode::Opaque,
            color: Color {
                a: 255,
                r: 255,
                g: 255,
                b: 255,
            },
            palette_name: String::new(),
            waving: 0,
            connect_sides: 0,
            connects_to_ids: Vec::new(),
            post_effect_color: Color::default(),
            post_effect_color_shaded: false,
            leveled: 0,
            leveled_max: LEVELED_MAX,
            light_propagates: false,
            sunlight_propagates: false,
            light_source: 0,
            is_ground_content: false,
            walkable: true,
            pointable: Pointable::Yes,
            diggable: true,
            climbable: false,
            buildable_to: false,
            rightclickable: true,
            damage_per_second: 0,
            liquid_type: LiquidType::None,
            liquid_move_physics: false,
            liquid_alternative_flowing: String::new(),
            liquid_alternative_source: String::new(),
            liquid_viscosity: 0,
            liquid_renewable: true,
            liquid_range: 8,
            drowning: 0,
            floodable: false,
            move_resistance: 0,
            node_box: NodeBox::Regular,
            selection_box: NodeBox::Regular,
            collision_box: NodeBox::Regular,
            sound_footstep: SoundSpec::default(),
            sound_dig: SoundSpec {
                name: "__group".to_string(),
                ..SoundSpec::default()
            },
            sound_dug: SoundSpec::default(),
            legacy_facedir_simple: false,
            legacy_wallmounted: false,
            node_dig_prediction: "air".to_string(),
        }
    }
}

impl ContentFeatures {
    /// The built-in `unknown` node (id [`CONTENT_UNKNOWN`]), which a client
    /// shows for ids it has no definition for: a solid, diggable node.
    /// Defined in `NodeDefManager::clear`, verified; the server never sends
    /// it.
    pub fn unknown() -> Self {
        let mut f = Self {
            name: "unknown".to_string(),
            ..Self::default()
        };
        for tile in &mut f.tiles {
            tile.name = "unknown_node.png".to_string();
        }
        f
    }

    /// The built-in `air` node (id [`CONTENT_AIR`]): drawn as nothing, not
    /// walkable, not pointable, light and sunlight pass through, and
    /// buildable-to. Defined in `NodeDefManager::clear`, verified.
    pub fn air() -> Self {
        Self {
            name: "air".to_string(),
            draw_type: DrawType::Airlike,
            param_type: ParamType::Light,
            light_propagates: true,
            sunlight_propagates: true,
            walkable: false,
            pointable: Pointable::No,
            diggable: false,
            buildable_to: true,
            floodable: true,
            is_ground_content: true,
            ..Self::default()
        }
    }

    /// The built-in `ignore` node (id [`CONTENT_IGNORE`]): what stands in
    /// for a position the map does not know. Like air, but it blocks light.
    /// Defined in `NodeDefManager::clear`, verified.
    pub fn ignore() -> Self {
        Self {
            name: "ignore".to_string(),
            draw_type: DrawType::Airlike,
            walkable: false,
            pointable: Pointable::No,
            diggable: false,
            buildable_to: true,
            is_ground_content: true,
            ..Self::default()
        }
    }

    /// The built-in features for a built-in content id.
    pub fn builtin(id: u16) -> Option<Self> {
        match id {
            CONTENT_UNKNOWN => Some(Self::unknown()),
            CONTENT_AIR => Some(Self::air()),
            CONTENT_IGNORE => Some(Self::ignore()),
            _ => None,
        }
    }
}

/// All node definitions (`NodeDefManager`).
///
/// The server never sends the three built-in nodes ([`CONTENT_UNKNOWN`],
/// [`CONTENT_AIR`], [`CONTENT_IGNORE`]); their ids and names are known
/// ([`id_of`](Self::id_of), [`name_of`](Self::name_of)) but their features are
/// not included here.
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct NodeDefinitions {
    nodes: BTreeMap<u16, ContentFeatures>,
    ids: HashMap<String, u16>,
}

impl NodeDefinitions {
    /// Decodes the decompressed body of `TOCLIENT_NODEDEF`.
    ///
    /// Like Luanti, it skips entries for the built-in ids, with an empty
    /// name, or whose name already has a different id.
    pub fn decode(data: &[u8]) -> Result<Self, WireError> {
        let mut r = Reader::new(data);
        unsupported_below(r.u8()?, 1)?;
        let count = r.u16()?;
        let body = r.long_string()?;
        let mut r = Reader::new(body);
        let mut defs = Self::default();
        for _ in 0..count {
            let id = r.u16()?;
            let f = ContentFeatures::decode(r.string()?)?;
            if matches!(id, CONTENT_UNKNOWN | CONTENT_AIR | CONTENT_IGNORE) || f.name.is_empty() {
                continue;
            }
            if defs
                .ids
                .get(&f.name)
                .is_some_and(|&existing| existing != id)
            {
                continue;
            }
            defs.ids.insert(f.name.clone(), id);
            defs.nodes.insert(id, f);
        }
        Ok(defs)
    }

    /// Number of sent node definitions (not counting the built-ins).
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether none were sent.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The definition for a content id. Built-in ids have none here.
    pub fn get(&self, id: u16) -> Option<&ContentFeatures> {
        self.nodes.get(&id)
    }

    /// The definition for a node name.
    pub fn get_by_name(&self, name: &str) -> Option<&ContentFeatures> {
        self.id_of(name).and_then(|id| self.nodes.get(&id))
    }

    /// The content id of a node name, including the built-ins `air`,
    /// `ignore` and `unknown`.
    pub fn id_of(&self, name: &str) -> Option<u16> {
        match name {
            "air" => Some(CONTENT_AIR),
            "ignore" => Some(CONTENT_IGNORE),
            "unknown" => Some(CONTENT_UNKNOWN),
            _ => self.ids.get(name).copied(),
        }
    }

    /// The name of a content id, including the built-ins.
    pub fn name_of(&self, id: u16) -> Option<&str> {
        match id {
            CONTENT_AIR => Some("air"),
            CONTENT_IGNORE => Some("ignore"),
            CONTENT_UNKNOWN => Some("unknown"),
            _ => self.nodes.get(&id).map(|f| f.name.as_str()),
        }
    }

    /// All definitions, ordered by id.
    pub fn iter(&self) -> impl Iterator<Item = (u16, &ContentFeatures)> {
        self.nodes.iter().map(|(&id, f)| (id, f))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Rng;
    use crate::wire::Writer;

    // Hand-assembled from the serialize functions in the Luanti source,
    // independently of the decoders above.

    fn latest(data: &[u8]) -> Result<ItemDefinition, WireError> {
        ItemDefinition::decode(data, LATEST_PROTOCOL_VERSION)
    }

    fn s(w: &mut Writer, text: &str) {
        w.string(text.as_bytes()).unwrap();
    }

    fn image(w: &mut Writer, name: &str, animation: u8) {
        s(w, name);
        w.u8(animation);
        match animation {
            1 => {
                w.u16(1);
                w.u16(2);
                w.f32(3.0);
            }
            2 => {
                w.u8(4);
                w.u8(5);
                w.f32(0.5);
            }
            _ => {}
        }
    }

    fn sound(w: &mut Writer, name: &str) {
        s(w, name);
        w.f32(0.5);
        w.f32(1.5);
        w.f32(0.25);
    }

    fn wrap(inner: Writer) -> Vec<u8> {
        inner.into_bytes()
    }

    fn tool_caps() -> Vec<u8> {
        let mut w = Writer::new();
        w.u8(5);
        w.f32(1.2);
        w.i16(2);
        w.u32(1);
        s(&mut w, "cracky");
        w.i16(20);
        w.i16(3);
        w.u32(2);
        w.i16(1);
        w.f32(4.0);
        w.i16(2);
        w.f32(2.0);
        w.u32(1);
        s(&mut w, "fleshy");
        w.i16(4);
        w.u16(77);
        wrap(w)
    }

    #[test]
    fn pointability_is_read_as_luanti_numbers_it() {
        // PointabilityType: POINTABLE_NOT, POINTABLE, POINTABLE_BLOCKING,
        // the first two as the old `pointable` bool was sent
        assert_eq!(Pointable::from_u8(0), Pointable::No);
        assert_eq!(Pointable::from_u8(1), Pointable::Yes);
        assert_eq!(Pointable::from_u8(2), Pointable::Blocking);
        assert_eq!(Pointable::from_u8(99), Pointable::Yes);
    }

    fn pointabilities() -> Vec<u8> {
        let mut w = Writer::new();
        w.u8(0);
        w.u32(1);
        s(&mut w, "default:water");
        w.u8(0); // not pointable (POINTABLE_NOT is 0)
        w.u32(1);
        s(&mut w, "liquid");
        w.u8(2); // blocking
        w.u32(0);
        w.u32(1);
        s(&mut w, "x");
        w.u8(99); // unknown reads as pointable
        wrap(w)
    }

    /// An item. `tail` says how many of the later-added field groups the
    /// "server" sends: 0 none, 1 short description, 2 use sounds, 3 place
    /// param2, 4 the 5.9 fields (everything).
    fn item(name: &str, tail: u8) -> Vec<u8> {
        item_for(name, tail, LATEST_PROTOCOL_VERSION)
    }

    /// The item as a server of that protocol writes it.
    fn item_for(name: &str, tail: u8, protocol: u16) -> Vec<u8> {
        // before protocol 51 an image is only its name
        let image = |w: &mut Writer, texture: &str, animation: u8| {
            if protocol < 51 {
                s(w, texture);
            } else {
                image(w, texture, animation);
            }
        };
        let mut w = Writer::new();
        w.u8(6);
        w.u8(3); // tool
        s(&mut w, name);
        s(&mut w, "A long description");
        image(&mut w, "inv.png", 1);
        image(&mut w, "wield.png", 0);
        w.v3f(V3f {
            x: 1.0,
            y: 2.0,
            z: 3.0,
        });
        w.i16(99);
        w.bool(true);
        w.bool(false);
        w.string(&tool_caps()).unwrap();
        w.u16(2);
        s(&mut w, "cracky");
        w.i16(3);
        s(&mut w, "stone");
        w.i16(-1);
        s(&mut w, "default:stone");
        sound(&mut w, "place");
        sound(&mut w, "place_failed");
        w.f32(4.5);
        s(&mut w, "palette.png");
        w.color(Color {
            a: 255,
            r: 10,
            g: 20,
            b: 30,
        });
        image(&mut w, "overlay.png", 2);
        image(&mut w, "", 0);
        if tail >= 1 {
            s(&mut w, "short");
        }
        if tail >= 2 {
            sound(&mut w, "use");
            sound(&mut w, "use_air");
        }
        if tail >= 3 {
            w.bool(true);
            w.u8(7);
        }
        if tail >= 4 {
            w.bool(true);
            w.u8(1);
            w.u8(0);
            w.u8(9); // invalid mode: keeps the default
            w.string(&pointabilities()).unwrap();
            w.bool(true);
            w.u8(1);
            w.u8(1);
            w.u16(2);
            w.f32(0.0);
            w.color(Color {
                a: 255,
                r: 255,
                g: 0,
                b: 0,
            });
            w.f32(1.0);
            w.color(Color {
                a: 255,
                r: 0,
                g: 255,
                b: 0,
            });
        }
        w.into_bytes()
    }

    fn item_defs(items: &[Vec<u8>], aliases: &[(&str, &str)]) -> Vec<u8> {
        let mut w = Writer::new();
        w.u8(0);
        w.u16(items.len() as u16);
        for i in items {
            w.string(i).unwrap();
        }
        w.u16(aliases.len() as u16);
        for (a, t) in aliases {
            s(&mut w, a);
            s(&mut w, t);
        }
        w.into_bytes()
    }

    #[test]
    fn item_images_have_no_animation_before_protocol_51() {
        let blob = item_defs(&[item_for("default:pick", 4, 50)], &[]);
        let new = ItemDefinitions::decode(&item_defs(&[item("default:pick", 4)], &[])).unwrap();
        let new = new.get("default:pick").unwrap();
        let old = ItemDefinitions::decode_for(&blob, 50).unwrap();
        let old = old.get("default:pick").unwrap();
        assert_eq!(old.inventory_image.name, "inv.png");
        assert_eq!(old.inventory_image.animation, TileAnimation::None);
        assert_eq!(old.wield_overlay, ItemImage::default());
        // everything else reads the same
        assert_eq!(old.palette_image, new.palette_image);
        assert_eq!(old.wear_bar, new.wear_bar);
        let lazy = LazyItemDefinitions::index_for(blob.clone(), 50).unwrap();
        assert_eq!(lazy.get("default:pick").unwrap().as_ref(), Some(old));
        assert!(lazy.parse_all().is_ok());
        for cut in 0..blob.len() {
            assert!(ItemDefinitions::decode_for(&blob[..cut], 50).is_err());
        }
    }

    #[test]
    fn decodes_a_complete_item() {
        let d = latest(&item("default:pick", 4)).unwrap();
        assert_eq!(d.item_type, ItemType::Tool);
        assert_eq!(d.name, "default:pick");
        assert_eq!(d.description, "A long description");
        assert_eq!(d.short_description, "short");
        assert_eq!(
            d.inventory_image,
            ItemImage {
                name: "inv.png".into(),
                animation: TileAnimation::VerticalFrames {
                    aspect_w: 1,
                    aspect_h: 2,
                    length: 3.0
                }
            }
        );
        assert_eq!(
            d.inventory_overlay.animation,
            TileAnimation::Sheet2d {
                frames_w: 4,
                frames_h: 5,
                frame_length: 0.5
            }
        );
        assert_eq!(d.wield_scale.z, 3.0);
        assert_eq!(d.stack_max, 99);
        assert!(d.usable && !d.liquids_pointable);
        let tool = d.tool_capabilities.unwrap();
        assert_eq!(tool.full_punch_interval, 1.2);
        assert_eq!(tool.max_drop_level, 2);
        assert_eq!(tool.punch_attack_uses, 77);
        assert_eq!(tool.damage_groups["fleshy"], 4);
        let cracky = &tool.group_caps["cracky"];
        assert_eq!((cracky.uses, cracky.max_level), (20, 3));
        assert_eq!(cracky.times, vec![(1, 4.0), (2, 2.0)]);
        assert_eq!(d.groups["cracky"], 3);
        assert_eq!(d.groups["stone"], -1);
        assert_eq!(d.node_placement_prediction, "default:stone");
        assert_eq!(d.sound_place.name, "place");
        assert_eq!(d.sound_place.gain, 0.5);
        assert_eq!(d.sound_place.pitch, 1.5);
        assert_eq!(d.sound_place.fade, 0.25);
        assert_eq!(d.sound_use.name, "use");
        assert_eq!(d.sound_use_air.name, "use_air");
        assert_eq!(d.range, 4.5);
        assert_eq!(d.palette_image, "palette.png");
        assert_eq!(d.color.to_argb(), 0xff0a141e);
        assert_eq!(d.place_param2, Some(7));
        assert!(d.wallmounted_rotate_vertical);
        assert_eq!(
            d.touch_interaction.pointed_nothing,
            TouchMode::ShortDigLongPlace
        );
        assert_eq!(
            d.touch_interaction.pointed_node,
            TouchMode::LongDigShortPlace
        );
        assert_eq!(d.touch_interaction.pointed_object, TouchMode::User);
        let p = d.pointabilities.unwrap();
        assert_eq!(p.nodes["default:water"], Pointable::No);
        assert_eq!(p.node_groups["liquid"], Pointable::Blocking);
        assert_eq!(p.object_groups["x"], Pointable::Yes);
        let bar = d.wear_bar.unwrap();
        assert!(bar.blend_linear);
        assert_eq!(bar.stops.len(), 2);
        assert_eq!(bar.stops[1].0, 1.0);
    }

    #[test]
    fn older_servers_omit_later_fields_and_get_defaults() {
        let old = latest(&item("a", 0)).unwrap();
        assert_eq!(old.short_description, "");
        assert_eq!(old.sound_use, SoundSpec::default());
        assert_eq!(old.place_param2, None);
        assert_eq!(old.touch_interaction, TouchInteraction::default());
        assert!(old.pointabilities.is_none() && old.wear_bar.is_none());
        // each prefix of the optional groups is accepted
        assert_eq!(latest(&item("a", 1)).unwrap().short_description, "short");
        assert_eq!(latest(&item("a", 2)).unwrap().sound_use.name, "use");
        assert_eq!(latest(&item("a", 3)).unwrap().place_param2, Some(7));
    }

    #[test]
    fn fields_added_by_newer_servers_are_ignored() {
        let mut bytes = item("a", 4);
        bytes.extend_from_slice(b"future fields");
        assert!(latest(&bytes).is_ok());
    }

    #[test]
    fn item_versions_and_bad_values_are_rejected_like_luanti() {
        let mut old = item("a", 4);
        old[0] = 5;
        assert_eq!(latest(&old), Err(WireError::UnsupportedVersion));
        // tool capabilities version 3 is too old
        let mut caps = tool_caps();
        caps[0] = 3;
        assert_eq!(
            ToolCapabilities::decode(&caps),
            Err(WireError::UnsupportedVersion)
        );
        // an unknown item type reads as `None`
        let mut unknown = item("a", 0);
        unknown[1] = 200;
        assert_eq!(latest(&unknown).unwrap().item_type, ItemType::None);
        // a wear bar with no stops, or a stop out of range, is invalid
        let mut bar = Writer::new();
        bar.u8(1);
        bar.u8(0);
        bar.u16(0);
        assert_eq!(
            WearBar::read(&mut Reader::new(&bar.into_bytes())),
            Err(WireError::Invalid)
        );
        let mut bar = Writer::new();
        bar.u8(1);
        bar.u8(0);
        bar.u16(1);
        bar.f32(1.5);
        bar.color(Color::default());
        assert_eq!(
            WearBar::read(&mut Reader::new(&bar.into_bytes())),
            Err(WireError::Invalid)
        );
    }

    #[test]
    fn item_manager_resolves_aliases() {
        let blob = item_defs(
            &[item("default:pick", 4), item("default:stone", 0)],
            &[("pick", "default:pick"), ("stone", "default:stone")],
        );
        let defs = ItemDefinitions::decode(&blob).unwrap();
        assert_eq!(defs.len(), 2);
        assert_eq!(defs.get("default:pick").unwrap().name, "default:pick");
        assert_eq!(defs.get("pick").unwrap().name, "default:pick");
        assert!(defs.get("nonexistent").is_none());
        assert_eq!(defs.aliases().count(), 2);
        assert_eq!(defs.iter().count(), 2);
        // an empty manager is valid
        assert!(
            ItemDefinitions::decode(&item_defs(&[], &[]))
                .unwrap()
                .is_empty()
        );
        // a wrong manager version is not
        let mut bad = blob;
        bad[0] = 1;
        assert_eq!(
            ItemDefinitions::decode(&bad),
            Err(WireError::UnsupportedVersion)
        );
    }

    #[test]
    fn every_truncation_of_item_definitions_is_an_error() {
        let blob = item_defs(&[item("default:pick", 4)], &[("p", "default:pick")]);
        assert!(ItemDefinitions::decode(&blob).is_ok());
        for cut in 0..blob.len() {
            assert!(
                ItemDefinitions::decode(&blob[..cut]).is_err(),
                "cut at {cut} was accepted"
            );
        }
    }

    // ---- nodes -----------------------------------------------------------

    fn aabb(w: &mut Writer, lo: f32, hi: f32) {
        w.v3f(V3f {
            x: lo,
            y: lo,
            z: lo,
        });
        w.v3f(V3f {
            x: hi,
            y: hi,
            z: hi,
        });
    }

    fn tile(w: &mut Writer, name: &str, flags: u16) {
        w.u8(6);
        s(w, name);
        w.u8(0); // no animation
        w.u16(flags);
        if flags & (1 << 3) != 0 {
            w.u8(1);
            w.u8(2);
            w.u8(3);
        }
        if flags & (1 << 4) != 0 {
            w.u8(8);
        }
        if flags & (1 << 5) != 0 {
            w.u8(1);
        }
    }

    /// A node. `tail` is how many of the later field groups follow: 0 only
    /// the dig prediction, 1 +leveled max, 2 +alpha, 3 +move resistance,
    /// 4 +shaded post effect color (everything).
    fn feature(name: &str, draw: u8, nodebox: u8, tail: u8) -> Vec<u8> {
        let mut w = Writer::new();
        w.u8(13);
        s(&mut w, name);
        w.u16(2);
        s(&mut w, "cracky");
        w.i16(3);
        s(&mut w, "bouncy");
        w.i16(-4);
        w.u8(1); // light
        w.u8(3); // facedir
        w.u8(draw);
        s(&mut w, "model.obj");
        w.f32(2.0);
        w.u8(6);
        for i in 0..6 {
            // the first tile has every optional part
            tile(
                &mut w,
                &format!("t{i}.png"),
                if i == 0 { 0b111111 } else { 0 },
            );
        }
        for i in 0..6 {
            tile(&mut w, &format!("o{i}.png"), 0);
        }
        w.u8(6);
        for i in 0..6 {
            tile(&mut w, &format!("s{i}.png"), 0);
        }
        w.u8(128); // legacy alpha
        w.u8(10);
        w.u8(20);
        w.u8(30);
        s(&mut w, "palette.png");
        w.u8(2); // waving
        w.u8(0x0f); // connect sides
        w.u16(2);
        w.u16(300);
        w.u16(301);
        w.color(Color {
            a: 40,
            r: 1,
            g: 2,
            b: 3,
        });
        w.u8(5); // leveled
        w.bool(true);
        w.bool(false);
        w.u8(200); // light source: clamped to 14
        w.bool(true); // ground content
        w.bool(true); // walkable
        w.u8(2); // blocking
        w.bool(true);
        w.bool(false);
        w.bool(true);
        w.bool(false);
        w.u32(7);
        w.u8(2); // liquid source
        s(&mut w, "water_flowing");
        s(&mut w, "water_source");
        w.u8(4);
        w.bool(true);
        w.u8(6);
        w.u8(1);
        w.bool(false);
        // node box
        match nodebox {
            1 => {
                w.u8(6);
                w.u8(1);
                w.u16(2);
                // on the wire ten units are one node
                aabb(&mut w, -5.0, 5.0);
                aabb(&mut w, 0.0, 2.5);
            }
            4 => {
                w.u8(6);
                w.u8(4);
                for n in 0..15u16 {
                    // 15 lists; list n holds n % 2 boxes
                    w.u16(n % 2);
                    for _ in 0..n % 2 {
                        aabb(&mut w, -1.0, 1.0);
                    }
                }
            }
            7 => {
                w.u8(6);
                w.u8(77); // not a nodebox type
            }
            _ => {
                w.u8(6);
                w.u8(0);
            }
        }
        // selection box: wallmounted
        w.u8(6);
        w.u8(2);
        aabb(&mut w, 0.0, 1.0);
        aabb(&mut w, 1.0, 2.0);
        aabb(&mut w, 2.0, 3.0);
        // collision box: leveled
        w.u8(6);
        w.u8(3);
        w.u16(0);
        sound(&mut w, "step");
        sound(&mut w, "dig");
        sound(&mut w, "dug");
        w.bool(true);
        w.bool(false);
        s(&mut w, "air");
        if tail >= 1 {
            w.u8(64);
        }
        if tail >= 2 {
            w.u8(1); // clip
        }
        if tail >= 3 {
            w.u8(9);
            w.bool(true);
        }
        if tail >= 4 {
            w.bool(true);
        }
        w.into_bytes()
    }

    fn node_defs(nodes: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let mut body = Writer::new();
        for (id, f) in nodes {
            body.u16(*id);
            body.string(f).unwrap();
        }
        let mut w = Writer::new();
        w.u8(1);
        w.u16(nodes.len() as u16);
        w.long_string(&body.into_bytes()).unwrap();
        w.into_bytes()
    }

    #[test]
    fn decodes_a_complete_node() {
        let f = ContentFeatures::decode(&feature("default:stone", 12, 1, 4)).unwrap();
        assert_eq!(f.name, "default:stone");
        assert_eq!(f.groups["cracky"], 3);
        assert_eq!(f.groups["bouncy"], -4);
        assert_eq!(f.param_type, ParamType::Light);
        assert_eq!(f.param_type_2, ParamType2::Facedir);
        assert_eq!(f.draw_type, DrawType::Nodebox);
        assert_eq!(f.mesh, "model.obj");
        assert_eq!(f.visual_scale, 2.0);
        assert_eq!(f.tiles[0].name, "t0.png");
        assert!(f.tiles[0].backface_culling);
        assert!(f.tiles[0].tileable_horizontal && f.tiles[0].tileable_vertical);
        assert_eq!(
            f.tiles[0].color,
            Some(Color {
                a: 255,
                r: 1,
                g: 2,
                b: 3
            })
        );
        assert_eq!(f.tiles[0].scale, 8);
        assert_eq!(f.tiles[0].align_style, AlignStyle::World);
        assert_eq!(f.tiles[1].align_style, AlignStyle::Node);
        assert_eq!(f.tiles[5].name, "t5.png");
        assert_eq!(f.overlay_tiles[3].name, "o3.png");
        assert_eq!(f.special_tiles[5].name, "s5.png");
        assert_eq!(f.color.to_argb(), 0xff0a141e);
        assert_eq!(f.palette_name, "palette.png");
        assert_eq!(f.waving, 2);
        assert_eq!(f.connect_sides, 0x0f);
        assert_eq!(f.connects_to_ids, vec![300, 301]);
        assert_eq!(f.post_effect_color.a, 40);
        assert_eq!(f.leveled, 5);
        assert!(f.light_propagates && !f.sunlight_propagates);
        assert_eq!(f.light_source, LIGHT_MAX, "clamped");
        assert!(f.is_ground_content && f.walkable);
        assert_eq!(f.pointable, Pointable::Blocking);
        assert!(f.diggable && !f.climbable && f.buildable_to && !f.rightclickable);
        assert_eq!(f.damage_per_second, 7);
        assert_eq!(f.liquid_type, LiquidType::Source);
        assert_eq!(f.liquid_alternative_flowing, "water_flowing");
        assert_eq!(f.liquid_alternative_source, "water_source");
        assert_eq!(f.liquid_viscosity, 4);
        assert!(f.liquid_renewable);
        assert_eq!(f.liquid_range, 6);
        assert_eq!(f.drowning, 1);
        assert!(!f.floodable);
        let boxed = |lo: f32, hi: f32| Aabb {
            min: V3f {
                x: lo,
                y: lo,
                z: lo,
            },
            max: V3f {
                x: hi,
                y: hi,
                z: hi,
            },
        };
        // in nodes, as a mod writes them
        assert_eq!(
            f.node_box,
            NodeBox::Fixed(vec![boxed(-0.5, 0.5), boxed(0.0, 0.25)])
        );
        assert!(matches!(f.selection_box, NodeBox::WallMounted { .. }));
        assert_eq!(f.collision_box, NodeBox::Leveled(vec![]));
        assert_eq!(f.sound_footstep.name, "step");
        assert_eq!(f.sound_dig.name, "dig");
        assert_eq!(f.sound_dug.name, "dug");
        assert!(f.legacy_facedir_simple && !f.legacy_wallmounted);
        assert_eq!(f.node_dig_prediction, "air");
        assert_eq!(f.leveled_max, 64);
        assert_eq!(f.alpha, AlphaMode::Clip);
        assert_eq!(f.move_resistance, 9);
        assert!(f.liquid_move_physics);
        assert!(f.post_effect_color_shaded);
    }

    #[test]
    fn older_servers_omit_later_node_fields_and_get_defaults() {
        let f = ContentFeatures::decode(&feature("a", 0, 0, 0)).unwrap();
        assert_eq!(f.leveled_max, LEVELED_MAX);
        // the legacy alpha 128 on a normal node: clipped
        assert_eq!(f.alpha, AlphaMode::Clip);
        // defaults derived from the liquid fields
        assert_eq!(f.move_resistance, f.liquid_viscosity);
        assert!(f.liquid_move_physics, "liquid_type is Source");
        assert!(!f.post_effect_color_shaded);
        for tail in 1..=4 {
            assert!(ContentFeatures::decode(&feature("a", 0, 0, tail)).is_ok());
        }
    }

    #[test]
    fn legacy_alpha_depends_on_the_draw_type() {
        // (draw type, expected for 128, expected for 255)
        let cases = [
            (0, AlphaMode::Clip, AlphaMode::Opaque),
            (2, AlphaMode::Blend, AlphaMode::Opaque),
            (3, AlphaMode::Blend, AlphaMode::Opaque),
            (9, AlphaMode::Blend, AlphaMode::Clip),
        ];
        for (draw, translucent, solid) in cases {
            let mut bytes = feature("a", draw, 0, 0);
            let f = ContentFeatures::decode(&bytes).unwrap();
            assert_eq!(f.alpha, translucent, "draw {draw}");
            // patch the legacy alpha byte (right after the 6+6+6 tiles)
            let at = bytes
                .windows(4)
                .position(|w| w == [128, 10, 20, 30])
                .unwrap();
            bytes[at] = 255;
            assert_eq!(ContentFeatures::decode(&bytes).unwrap().alpha, solid);
        }
    }

    #[test]
    fn connected_node_boxes_read_all_fifteen_lists() {
        let f = ContentFeatures::decode(&feature("fence", 12, 4, 4)).unwrap();
        let NodeBox::Connected(c) = f.node_box else {
            panic!("not connected");
        };
        // list n holds n % 2 boxes, in the order fixed, connect_top, ...
        assert_eq!(c.fixed.len(), 0);
        assert_eq!(c.connect_top.len(), 1);
        assert_eq!(c.connect_bottom.len(), 0);
        assert_eq!(c.connect_front.len(), 1);
        assert_eq!(c.connect_right.len(), 0);
        assert_eq!(c.disconnected.len(), 1);
        assert_eq!(c.disconnected_sides.len(), 0);
    }

    #[test]
    fn unknown_node_enums_fall_back_like_luanti() {
        let f = ContentFeatures::decode(&feature("a", 99, 0, 0)).unwrap();
        assert_eq!(f.draw_type, DrawType::Normal);
        // an unknown nodebox type reads as regular
        assert_eq!(
            ContentFeatures::decode(&feature("a", 0, 7, 0))
                .unwrap()
                .node_box,
            NodeBox::Regular
        );
    }

    #[test]
    fn bad_node_structure_is_rejected() {
        let mut old = feature("a", 0, 0, 0);
        old[0] = 12;
        assert_eq!(
            ContentFeatures::decode(&old),
            Err(WireError::UnsupportedVersion)
        );
        // a wrong tile count
        let mut bytes = feature("a", 0, 0, 0);
        let at = bytes.windows(9).position(|w| w == b"model.obj").unwrap() + 9 + 4;
        assert_eq!(bytes[at], 6);
        bytes[at] = 5;
        assert_eq!(ContentFeatures::decode(&bytes), Err(WireError::Invalid));
    }

    #[test]
    fn node_manager_skips_builtins_empty_names_and_conflicts() {
        let blob = node_defs(&[
            (0, feature("default:stone", 0, 0, 4)),
            (1, feature("default:dirt", 0, 0, 4)),
            (CONTENT_AIR, feature("air", 1, 0, 4)),
            (CONTENT_IGNORE, feature("ignore", 1, 0, 4)),
            (CONTENT_UNKNOWN, feature("unknown", 0, 0, 4)),
            (2, feature("", 0, 0, 4)),
            // same name, different id: ignored
            (3, feature("default:stone", 0, 0, 4)),
            (200, feature("mod:far", 0, 0, 4)),
        ]);
        let defs = NodeDefinitions::decode(&blob).unwrap();
        assert_eq!(defs.len(), 3);
        assert_eq!(defs.id_of("default:stone"), Some(0));
        assert_eq!(defs.id_of("mod:far"), Some(200));
        assert_eq!(defs.name_of(1), Some("default:dirt"));
        assert_eq!(defs.get(0).unwrap().name, "default:stone");
        assert_eq!(
            defs.get_by_name("default:dirt").unwrap().name,
            "default:dirt"
        );
        assert!(defs.get(2).is_none() && defs.get(3).is_none());
        // the built-ins have ids and names but no features here
        assert_eq!(defs.id_of("air"), Some(CONTENT_AIR));
        assert_eq!(defs.id_of("ignore"), Some(CONTENT_IGNORE));
        assert_eq!(defs.name_of(CONTENT_UNKNOWN), Some("unknown"));
        assert!(defs.get(CONTENT_AIR).is_none());
        assert_eq!(defs.iter().count(), 3);
        // a repeated id replaces the earlier node of that id
        let again = node_defs(&[(5, feature("a", 0, 0, 0)), (5, feature("b", 0, 0, 0))]);
        assert_eq!(
            NodeDefinitions::decode(&again).unwrap().name_of(5),
            Some("b")
        );
    }

    #[test]
    fn every_truncation_of_node_definitions_is_an_error() {
        let blob = node_defs(&[(0, feature("a", 12, 4, 4)), (1, feature("b", 0, 1, 2))]);
        assert!(NodeDefinitions::decode(&blob).is_ok());
        for cut in 0..blob.len() {
            assert!(
                NodeDefinitions::decode(&blob[..cut]).is_err(),
                "cut at {cut} was accepted"
            );
        }
    }

    #[test]
    fn damaged_definitions_never_panic() {
        let items = item_defs(&[item("x", 4), item("y", 0)], &[("a", "x")]);
        let nodes = node_defs(&[(0, feature("a", 12, 4, 4)), (1, feature("b", 0, 1, 2))]);
        let mut rng = Rng::new(0xdef5_0000_1234_5678);
        for _ in 0..2000 {
            for original in [&items, &nodes] {
                let mut bytes = original.clone();
                match rng.below(3) {
                    0 => bytes.truncate(rng.below(bytes.len() + 1)),
                    1 => {
                        for _ in 0..1 + rng.below(6) {
                            let i = rng.below(bytes.len());
                            bytes[i] ^= 1 << rng.below(8);
                        }
                    }
                    _ => {
                        let at = rng.below(bytes.len());
                        for b in &mut bytes[at..] {
                            *b = rng.next() as u8;
                        }
                    }
                }
                // any outcome but a panic (or a huge allocation) is fine
                let _ = ItemDefinitions::decode(&bytes);
                let _ = NodeDefinitions::decode(&bytes);
            }
        }
    }

    #[test]
    fn huge_counts_do_not_allocate_or_hang() {
        // item manager claiming 65535 items but carrying none
        assert!(ItemDefinitions::decode(&[0, 0xff, 0xff]).is_err());
        // tool capabilities claiming 4 billion group caps
        let mut w = Writer::new();
        w.u8(5);
        w.f32(1.0);
        w.i16(0);
        w.u32(u32::MAX);
        assert_eq!(
            ToolCapabilities::decode(&w.into_bytes()),
            Err(WireError::Truncated)
        );
        // pointabilities claiming 4 billion entries
        let mut w = Writer::new();
        w.u8(0);
        w.u32(u32::MAX);
        assert_eq!(
            Pointabilities::decode(&w.into_bytes()),
            Err(WireError::Truncated)
        );
    }

    // ---- lazy definitions ------------------------------------------------

    fn sample_items() -> Vec<u8> {
        item_defs(
            &[item("default:pick", 4), item("default:stone", 0)],
            &[("pick", "default:pick")],
        )
    }

    fn sample_nodes() -> Vec<u8> {
        node_defs(&[
            (0, feature("default:stone", 0, 0, 4)),
            (1, feature("default:fence", 12, 4, 4)),
            (CONTENT_AIR, feature("air", 1, 0, 4)),
            (2, feature("", 0, 0, 4)),
            (3, feature("default:stone", 0, 0, 4)),
            (200, feature("mod:far", 0, 1, 2)),
        ])
    }

    #[test]
    fn lazy_items_agree_with_the_eager_parse() {
        let lazy = LazyItemDefinitions::index(sample_items()).unwrap();
        let eager = ItemDefinitions::decode(&sample_items()).unwrap();
        assert_eq!(lazy.len(), 2);
        assert_eq!(
            lazy.names().collect::<Vec<_>>(),
            ["default:pick", "default:stone"]
        );
        assert!(lazy.contains("default:pick") && lazy.contains("pick"));
        assert!(!lazy.contains("nonexistent"));
        for name in ["default:pick", "default:stone", "pick"] {
            assert_eq!(lazy.get(name).unwrap().as_ref(), eager.get(name));
        }
        assert_eq!(lazy.get("nonexistent").unwrap(), None);
        assert_eq!(
            lazy.aliases().collect::<Vec<_>>(),
            [("pick", "default:pick")]
        );
        assert_eq!(lazy.parse_all().unwrap(), eager);
        assert_eq!(lazy.raw(), sample_items());
        assert!(
            LazyItemDefinitions::index(item_defs(&[], &[]))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn lazy_nodes_agree_with_the_eager_parse() {
        let lazy = LazyNodeDefinitions::index(sample_nodes()).unwrap();
        let eager = NodeDefinitions::decode(&sample_nodes()).unwrap();
        // the built-in, the empty name and the conflicting id are skipped
        assert_eq!(lazy.len(), 3);
        assert_eq!(
            lazy.names().collect::<Vec<_>>(),
            [(0, "default:stone"), (1, "default:fence"), (200, "mod:far")]
        );
        assert_eq!(lazy.id_of("default:fence"), Some(1));
        assert_eq!(lazy.id_of("air"), Some(CONTENT_AIR));
        assert_eq!(lazy.name_of(200), Some("mod:far"));
        assert_eq!(lazy.name_of(CONTENT_UNKNOWN), Some("unknown"));
        assert_eq!(lazy.name_of(2), None);
        for id in [0, 1, 200] {
            assert_eq!(lazy.get(id).unwrap().as_ref(), eager.get(id));
        }
        // the built-ins have features although the server never sent them
        assert_eq!(lazy.get(CONTENT_AIR).unwrap(), Some(ContentFeatures::air()));
        assert_eq!(
            lazy.get(CONTENT_UNKNOWN).unwrap(),
            Some(ContentFeatures::unknown())
        );
        assert_eq!(lazy.get(9999).unwrap(), None);
        assert_eq!(
            lazy.get_by_name("mod:far").unwrap().as_ref(),
            eager.get_by_name("mod:far")
        );
        assert_eq!(lazy.get_by_name("nope").unwrap(), None);
        assert_eq!(lazy.parse_all().unwrap(), eager);
        assert!(
            LazyNodeDefinitions::index(node_defs(&[]))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_bad_entry_is_found_when_asked_for_not_when_indexed() {
        // a valid item name, then the entry ends: the index only needs the name
        let mut w = Writer::new();
        w.u8(6);
        w.u8(1);
        s(&mut w, "broken:item");
        let items = item_defs(&[item("fine", 4), w.into_bytes()], &[]);
        let lazy = LazyItemDefinitions::index(items).unwrap();
        assert!(lazy.get("fine").unwrap().is_some());
        assert_eq!(lazy.get("broken:item"), Err(WireError::Truncated));
        assert_eq!(lazy.parse_all(), Err(WireError::Truncated));

        let mut w = Writer::new();
        w.u8(13);
        s(&mut w, "broken:node");
        let nodes = node_defs(&[(0, feature("fine", 0, 0, 4)), (1, w.into_bytes())]);
        let lazy = LazyNodeDefinitions::index(nodes).unwrap();
        assert!(lazy.get_by_name("fine").unwrap().is_some());
        assert_eq!(lazy.get(1), Err(WireError::Truncated));
        assert_eq!(lazy.parse_all(), Err(WireError::Truncated));
    }

    #[test]
    fn indexing_rejects_what_it_can_see_is_wrong() {
        let items = sample_items();
        let nodes = sample_nodes();
        for cut in 0..items.len() {
            assert!(
                LazyItemDefinitions::index(items[..cut].to_vec()).is_err(),
                "items cut at {cut}"
            );
        }
        for cut in 0..nodes.len() {
            assert!(
                LazyNodeDefinitions::index(nodes[..cut].to_vec()).is_err(),
                "nodes cut at {cut}"
            );
        }
        // wrong manager versions and entry versions
        let mut bad = sample_items();
        bad[0] = 1;
        assert_eq!(
            LazyItemDefinitions::index(bad),
            Err(WireError::UnsupportedVersion)
        );
        let mut old = item("old", 0);
        old[0] = 5;
        assert_eq!(
            LazyItemDefinitions::index(item_defs(&[old], &[])),
            Err(WireError::UnsupportedVersion)
        );
        let mut old = feature("old", 0, 0, 0);
        old[0] = 12;
        assert_eq!(
            LazyNodeDefinitions::index(node_defs(&[(0, old)])),
            Err(WireError::UnsupportedVersion)
        );
    }

    #[test]
    fn damaged_lazy_definitions_never_panic() {
        let items = sample_items();
        let nodes = sample_nodes();
        let mut rng = Rng::new(0x1a2b_0000_dead_beef);
        for _ in 0..2000 {
            for original in [&items, &nodes] {
                let mut bytes = original.clone();
                for _ in 0..1 + rng.below(6) {
                    let i = rng.below(bytes.len());
                    bytes[i] ^= 1 << rng.below(8);
                }
                if let Ok(lazy) = LazyItemDefinitions::index(bytes.clone()) {
                    let names: Vec<String> = lazy.names().map(str::to_string).collect();
                    for name in names {
                        let _ = lazy.get(&name);
                    }
                    let _ = lazy.parse_all();
                }
                if let Ok(lazy) = LazyNodeDefinitions::index(bytes) {
                    let ids: Vec<u16> = lazy.names().map(|(id, _)| id).collect();
                    for id in ids {
                        let _ = lazy.get(id);
                    }
                    let _ = lazy.parse_all();
                }
            }
        }
    }

    /// Run with
    /// `cargo test -p ferris-luanti-proto --release lazy_vs_eager -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing, for humans"]
    fn lazy_vs_eager_on_a_server_sized_set() {
        use std::time::Instant;
        let items: Vec<Vec<u8>> = (0..26_000)
            .map(|i| item(&format!("mod:item{i}"), 4))
            .collect();
        let nodes: Vec<(u16, Vec<u8>)> = (0..24_000u16)
            .map(|i| (i, feature(&format!("mod:node{i}"), 12, 4, 4)))
            .collect();
        let item_blob = item_defs(&items, &[]);
        let node_blob = node_defs(&nodes);
        println!(
            "{} KB of items, {} KB of nodes",
            item_blob.len() / 1000,
            node_blob.len() / 1000
        );

        let t = Instant::now();
        let lazy_items = LazyItemDefinitions::index(item_blob.clone()).unwrap();
        let lazy_nodes = LazyNodeDefinitions::index(node_blob.clone()).unwrap();
        println!("index both:          {:?}", t.elapsed());

        let t = Instant::now();
        let _ = lazy_items.get("mod:item5000").unwrap().unwrap();
        let _ = lazy_nodes.get_by_name("mod:node5000").unwrap().unwrap();
        println!("look up one of each: {:?}", t.elapsed());

        let t = Instant::now();
        let _ = ItemDefinitions::decode(&item_blob).unwrap();
        let _ = NodeDefinitions::decode(&node_blob).unwrap();
        println!("parse everything:    {:?}", t.elapsed());
    }

    #[test]
    fn builtin_nodes_follow_luantis_definitions() {
        let air = ContentFeatures::builtin(CONTENT_AIR).unwrap();
        assert_eq!(air.name, "air");
        assert!(!air.walkable && air.buildable_to && air.floodable);
        assert_eq!(air.pointable, Pointable::No);
        assert!(air.light_propagates && air.sunlight_propagates);
        assert_eq!(air.draw_type, DrawType::Airlike);
        assert_eq!(air.param_type, ParamType::Light);

        let ignore = ContentFeatures::builtin(CONTENT_IGNORE).unwrap();
        assert!(!ignore.walkable && ignore.buildable_to && !ignore.diggable);
        assert!(
            !ignore.light_propagates,
            "ignore blocks light, air does not"
        );

        let unknown = ContentFeatures::builtin(CONTENT_UNKNOWN).unwrap();
        assert!(unknown.walkable && unknown.diggable);
        assert_eq!(unknown.tiles[3].name, "unknown_node.png");
        assert_eq!(unknown.groups["dig_immediate"], 2);

        assert!(ContentFeatures::builtin(0).is_none());
        assert!(ContentFeatures::builtin(CONTENT_IGNORE + 1).is_none());
    }

    #[test]
    fn defaults_match_luantis_reset() {
        let f = ContentFeatures::default();
        assert!(f.walkable && f.diggable && f.rightclickable && f.liquid_renewable);
        assert_eq!(
            (f.liquid_range, f.leveled_max, f.visual_scale),
            (8, 127, 1.0)
        );
        assert_eq!(f.sound_dig.name, "__group");
        assert_eq!(f.node_dig_prediction, "air");
        let t = TileDef::default();
        assert!(t.backface_culling && t.tileable_horizontal && t.tileable_vertical);
    }
}
