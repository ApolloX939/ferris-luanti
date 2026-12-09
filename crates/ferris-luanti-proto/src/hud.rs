//! What the server puts on the player's screen: HUD elements, which of
//! Luanti's own parts of the screen show, and the hotbar's look. Verified
//! against Luanti 5.18.0 (`hud_element.h`, `Server::SendHUDAdd` and
//! `Client::handleCommand_Hud*`).

use crate::wire::{Reader, V2f, V3f, WireError, Writer};

/// `HUD_FLAG_HOTBAR_VISIBLE`: the hotbar may be shown.
pub const HUD_FLAG_HOTBAR: u32 = 1 << 0;
/// `HUD_FLAG_HEALTHBAR_VISIBLE`.
pub const HUD_FLAG_HEALTHBAR: u32 = 1 << 1;
/// `HUD_FLAG_CROSSHAIR_VISIBLE`.
pub const HUD_FLAG_CROSSHAIR: u32 = 1 << 2;
/// `HUD_FLAG_WIELDITEM_VISIBLE`: the held item is shown in the player's hand.
pub const HUD_FLAG_WIELDITEM: u32 = 1 << 3;
/// `HUD_FLAG_BREATHBAR_VISIBLE`.
pub const HUD_FLAG_BREATHBAR: u32 = 1 << 4;
/// `HUD_FLAG_MINIMAP_VISIBLE`.
pub const HUD_FLAG_MINIMAP: u32 = 1 << 5;
/// `HUD_FLAG_MINIMAP_RADAR_VISIBLE`.
pub const HUD_FLAG_MINIMAP_RADAR: u32 = 1 << 6;
/// `HUD_FLAG_BASIC_DEBUG`.
pub const HUD_FLAG_BASIC_DEBUG: u32 = 1 << 7;
/// `HUD_FLAG_CHAT_VISIBLE`.
pub const HUD_FLAG_CHAT: u32 = 1 << 8;

/// What shows until the server says otherwise (`Player::Player`).
pub const HUD_FLAGS_DEFAULT: u32 = (1 << 9) - 1;

/// `HUD_PARAM_HOTBAR_IMAGE`: the [`HudSetParam`](crate::message::ToClient::HudSetParam)
/// parameter for the picture behind the hotbar.
pub const HUD_PARAM_HOTBAR_IMAGE: u16 = 2;
/// `HUD_PARAM_HOTBAR_SELECTED_IMAGE`: the picture around the chosen slot.
pub const HUD_PARAM_HOTBAR_SELECTED_IMAGE: u16 = 3;

/// `HUD_DIR_LEFT_RIGHT` and the rest: which way the parts of a statbar or an
/// inventory element go.
pub const HUD_DIR_LEFT_RIGHT: u32 = 0;
/// `HUD_DIR_RIGHT_LEFT`.
pub const HUD_DIR_RIGHT_LEFT: u32 = 1;
/// `HUD_DIR_TOP_BOTTOM`.
pub const HUD_DIR_TOP_BOTTOM: u32 = 2;
/// `HUD_DIR_BOTTOM_TOP`.
pub const HUD_DIR_BOTTOM_TOP: u32 = 3;

/// `HUD_STYLE_BOLD`.
pub const HUD_STYLE_BOLD: u32 = 1;
/// `HUD_STYLE_ITALIC`.
pub const HUD_STYLE_ITALIC: u32 = 2;
/// `HUD_STYLE_MONO`.
pub const HUD_STYLE_MONO: u32 = 4;

/// What a HUD element is (`HudElementType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum HudKind {
    /// A picture.
    #[default]
    Image,
    /// Text.
    Text,
    /// A row of pictures that stands for an amount, such as hearts.
    Statbar,
    /// A row of slots of an inventory list.
    Inventory,
    /// A name and distance at a place in the world.
    Waypoint,
    /// A picture at a place in the world.
    ImageWaypoint,
    /// A picture that shows which way the player faces.
    Compass,
    /// The minimap.
    Minimap,
    /// The hotbar.
    Hotbar,
    /// A kind this library does not know: Luanti's client ignores it.
    Unknown(u8),
}

impl HudKind {
    pub(crate) fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Image,
            1 => Self::Text,
            2 => Self::Statbar,
            3 => Self::Inventory,
            4 => Self::Waypoint,
            5 => Self::ImageWaypoint,
            6 => Self::Compass,
            7 => Self::Minimap,
            8 => Self::Hotbar,
            other => Self::Unknown(other),
        }
    }

    fn to_u8(self) -> u8 {
        match self {
            Self::Image => 0,
            Self::Text => 1,
            Self::Statbar => 2,
            Self::Inventory => 3,
            Self::Waypoint => 4,
            Self::ImageWaypoint => 5,
            Self::Compass => 6,
            Self::Minimap => 7,
            Self::Hotbar => 8,
            Self::Unknown(other) => other,
        }
    }
}

/// One thing the server has put on the screen (`HudElement`). What the fields
/// mean depends on the [`kind`](Self::kind), as the Lua API's `hud_add`
/// describes.
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct HudElement {
    /// What it is.
    pub kind: HudKind,
    /// Where on the screen, from 0 to 1 across and down.
    pub pos: V2f,
    /// A name, for waypoints the text shown.
    pub name: String,
    /// A scale.
    pub scale: V2f,
    /// Text or a texture name.
    pub text: String,
    /// A number: a color, an amount, a count of slots.
    pub number: u32,
    /// A second number: the most of a statbar, the chosen slot, a precision.
    pub item: u32,
    /// Which way parts go, one of the `HUD_DIR_*`.
    pub dir: u32,
    /// Which part of the element is at [`pos`](Self::pos): -1, 0 or 1 across
    /// and down.
    pub align: V2f,
    /// Pixels from there.
    pub offset: V2f,
    /// Where in the world, for waypoints.
    pub world_pos: V3f,
    /// A size in pixels, or for text how much larger than usual.
    pub size: V2f,
    /// Which elements are drawn first: the lower.
    pub z_index: i16,
    /// A second texture name.
    pub text2: String,
    /// Bold, italic and monospace for text, as the `HUD_STYLE_*` bits.
    pub style: u32,
    /// Whether it goes when the player hides the HUD.
    pub hideable: bool,
}

/// A size as protocol 52 and up write it, or as two whole numbers before.
fn read_size(r: &mut Reader<'_>, protocol: u16) -> Result<V2f, WireError> {
    if protocol >= 52 {
        r.v2f()
    } else {
        Ok(V2f {
            x: r.i32()? as f32,
            y: r.i32()? as f32,
        })
    }
}

impl HudElement {
    /// Reads what `TOCLIENT_HUDADD` holds after the id, as a server of this
    /// protocol writes it. A server of an earlier version leaves off the
    /// fields it does not have, which keep their defaults.
    pub(crate) fn read(r: &mut Reader<'_>, protocol: u16) -> Result<Self, WireError> {
        let mut e = Self {
            kind: HudKind::from_u8(r.u8()?),
            pos: r.v2f()?,
            name: r.text()?,
            scale: r.v2f()?,
            text: r.text()?,
            number: r.u32()?,
            item: r.u32()?,
            dir: r.u32()?,
            align: r.v2f()?,
            offset: r.v2f()?,
            world_pos: r.v3f()?,
            size: V2f::default(),
            hideable: true,
            ..Self::default()
        };
        e.size = read_size(r, protocol)?;
        // each version of Luanti added fields at the end
        if r.remaining() == 0 {
            return Ok(e);
        }
        e.z_index = r.i16()?;
        if r.remaining() == 0 {
            return Ok(e);
        }
        e.text2 = r.text()?;
        if r.remaining() == 0 {
            return Ok(e);
        }
        e.style = r.u32()?;
        if r.remaining() == 0 {
            return Ok(e);
        }
        e.hideable = r.u8()? % 2 == 1;
        Ok(e)
    }

    pub(crate) fn write(&self, w: &mut Writer) -> Result<(), WireError> {
        w.u8(self.kind.to_u8());
        w.v2f(self.pos);
        w.string(self.name.as_bytes())?;
        w.v2f(self.scale);
        w.string(self.text.as_bytes())?;
        w.u32(self.number);
        w.u32(self.item);
        w.u32(self.dir);
        w.v2f(self.align);
        w.v2f(self.offset);
        w.v3f(self.world_pos);
        w.v2f(self.size);
        w.i16(self.z_index);
        w.string(self.text2.as_bytes())?;
        w.u32(self.style);
        w.u8(u8::from(self.hideable));
        Ok(())
    }
}

/// One field of an element the server changes (`HudElementStat`), with its
/// new value.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum HudChange {
    /// [`HudElement::pos`].
    Pos(V2f),
    /// [`HudElement::name`].
    Name(String),
    /// [`HudElement::scale`].
    Scale(V2f),
    /// [`HudElement::text`].
    Text(String),
    /// [`HudElement::number`].
    Number(u32),
    /// [`HudElement::item`].
    Item(u32),
    /// [`HudElement::dir`].
    Dir(u32),
    /// [`HudElement::align`].
    Align(V2f),
    /// [`HudElement::offset`].
    Offset(V2f),
    /// [`HudElement::world_pos`].
    WorldPos(V3f),
    /// [`HudElement::size`].
    Size(V2f),
    /// [`HudElement::z_index`].
    ZIndex(u32),
    /// [`HudElement::text2`].
    Text2(String),
    /// [`HudElement::style`].
    Style(u32),
    /// [`HudElement::hideable`].
    Hideable(u32),
}

impl HudChange {
    /// Reads the stat and value that follow the id of `TOCLIENT_HUDCHANGE`.
    /// `None` for a stat this does not know, which Luanti's client ignores.
    pub(crate) fn read(r: &mut Reader<'_>, protocol: u16) -> Result<Option<Self>, WireError> {
        Ok(Some(match r.u8()? {
            0 => Self::Pos(r.v2f()?),
            1 => Self::Name(r.text()?),
            2 => Self::Scale(r.v2f()?),
            3 => Self::Text(r.text()?),
            4 => Self::Number(r.u32()?),
            5 => Self::Item(r.u32()?),
            6 => Self::Dir(r.u32()?),
            7 => Self::Align(r.v2f()?),
            8 => Self::Offset(r.v2f()?),
            9 => Self::WorldPos(r.v3f()?),
            10 => Self::Size(read_size(r, protocol)?),
            11 => Self::ZIndex(r.u32()?),
            12 => Self::Text2(r.text()?),
            13 => Self::Style(r.u32()?),
            14 => Self::Hideable(r.u32()?),
            _ => return Ok(None),
        }))
    }

    pub(crate) fn write(&self, w: &mut Writer) -> Result<(), WireError> {
        match self {
            Self::Pos(v) => (w.u8(0), w.v2f(*v)),
            Self::Name(s) => (w.u8(1), w.string(s.as_bytes())?),
            Self::Scale(v) => (w.u8(2), w.v2f(*v)),
            Self::Text(s) => (w.u8(3), w.string(s.as_bytes())?),
            Self::Number(n) => (w.u8(4), w.u32(*n)),
            Self::Item(n) => (w.u8(5), w.u32(*n)),
            Self::Dir(n) => (w.u8(6), w.u32(*n)),
            Self::Align(v) => (w.u8(7), w.v2f(*v)),
            Self::Offset(v) => (w.u8(8), w.v2f(*v)),
            Self::WorldPos(v) => (w.u8(9), w.v3f(*v)),
            Self::Size(v) => (w.u8(10), w.v2f(*v)),
            Self::ZIndex(n) => (w.u8(11), w.u32(*n)),
            Self::Text2(s) => (w.u8(12), w.string(s.as_bytes())?),
            Self::Style(n) => (w.u8(13), w.u32(*n)),
            Self::Hideable(n) => (w.u8(14), w.u32(*n)),
        };
        Ok(())
    }

    /// Puts the new value in an element.
    pub fn apply(&self, e: &mut HudElement) {
        match self {
            Self::Pos(v) => e.pos = *v,
            Self::Name(s) => e.name.clone_from(s),
            Self::Scale(v) => e.scale = *v,
            Self::Text(s) => e.text.clone_from(s),
            Self::Number(n) => e.number = *n,
            Self::Item(n) => e.item = *n,
            Self::Dir(n) => e.dir = *n,
            Self::Align(v) => e.align = *v,
            Self::Offset(v) => e.offset = *v,
            Self::WorldPos(v) => e.world_pos = *v,
            Self::Size(v) => e.size = *v,
            // as Luanti does: the low 16 bits of the number
            Self::ZIndex(n) => e.z_index = *n as i16,
            Self::Text2(s) => e.text2.clone_from(s),
            Self::Style(n) => e.style = *n,
            Self::Hideable(n) => e.hideable = *n != 0,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn v2(x: f32, y: f32) -> V2f {
        V2f { x, y }
    }

    fn statbar() -> HudElement {
        HudElement {
            kind: HudKind::Statbar,
            pos: v2(0.5, 1.0),
            name: "health".into(),
            scale: v2(1.0, 1.0),
            text: "heart.png".into(),
            number: 18,
            item: 20,
            dir: HUD_DIR_LEFT_RIGHT,
            align: v2(-1.0, -1.0),
            offset: v2(-262.0, -112.0),
            world_pos: V3f::default(),
            size: v2(24.0, 24.0),
            z_index: -3,
            text2: "heart_gone.png".into(),
            style: HUD_STYLE_BOLD | HUD_STYLE_MONO,
            hideable: true,
        }
    }

    fn written(e: &HudElement) -> Vec<u8> {
        let mut w = Writer::new();
        e.write(&mut w).unwrap();
        w.into_bytes()
    }

    #[test]
    fn an_element_is_read_as_it_is_written() {
        let e = statbar();
        let bytes = written(&e);
        let mut r = Reader::new(&bytes);
        assert_eq!(HudElement::read(&mut r, 54).unwrap(), e);
        assert_eq!(r.remaining(), 0);
        let unknown = HudElement {
            kind: HudKind::Unknown(77),
            hideable: false,
            ..e
        };
        let bytes = written(&unknown);
        assert_eq!(
            HudElement::read(&mut Reader::new(&bytes), 54).unwrap(),
            unknown
        );
    }

    #[test]
    fn an_older_server_leaves_off_what_it_does_not_have() {
        let e = statbar();
        let bytes = written(&e);
        // the fields from z_index on are 2 + (2 + 14) + 4 + 1 bytes
        let before_z = bytes.len() - (2 + 2 + 14 + 4 + 1);
        for (kept, z_index, text2, style, hideable) in [
            (before_z, 0, "", 0, true),
            (before_z + 2, -3, "", 0, true),
            (before_z + 2 + 16, -3, "heart_gone.png", 0, true),
            (before_z + 2 + 16 + 4, -3, "heart_gone.png", 5, true),
        ] {
            let got = HudElement::read(&mut Reader::new(&bytes[..kept]), 54).unwrap();
            assert_eq!(got.z_index, z_index);
            assert_eq!(got.text2, text2);
            assert_eq!(got.hideable, hideable);
            assert_eq!(
                got.style,
                if style == 0 {
                    0
                } else {
                    HUD_STYLE_BOLD | HUD_STYLE_MONO
                }
            );
        }
    }

    #[test]
    fn before_protocol_52_a_size_is_two_whole_numbers() {
        let mut bytes = written(&statbar());
        // swap the size's two floats (24, 24) for two integers; they are the
        // eight bytes before the z_index
        let at = bytes.len() - (2 + 16 + 4 + 1) - 8;
        bytes[at..at + 8].copy_from_slice(&[0, 0, 0, 30, 0, 0, 0, 40]);
        let e = HudElement::read(&mut Reader::new(&bytes), 51).unwrap();
        assert_eq!(e.size, v2(30.0, 40.0));
        assert_eq!(e.text2, "heart_gone.png");
    }

    #[test]
    fn a_change_is_read_as_it_is_written_and_applied() {
        let mut e = statbar();
        for change in [
            HudChange::Number(7),
            HudChange::Text("bubble.png".into()),
            HudChange::Offset(v2(3.0, 4.0)),
            HudChange::ZIndex(0x1_0005),
            HudChange::Hideable(0),
            HudChange::WorldPos(V3f {
                x: 1.0,
                y: 2.0,
                z: 3.0,
            }),
            HudChange::Size(v2(5.0, 6.0)),
        ] {
            let mut w = Writer::new();
            change.write(&mut w).unwrap();
            let bytes = w.into_bytes();
            let read = HudChange::read(&mut Reader::new(&bytes), 54).unwrap();
            assert_eq!(read.as_ref(), Some(&change));
            change.apply(&mut e);
        }
        assert_eq!(e.number, 7);
        assert_eq!(e.text, "bubble.png");
        assert_eq!(e.offset, v2(3.0, 4.0));
        assert_eq!(e.z_index, 5);
        assert!(!e.hideable);
        assert_eq!(e.size, v2(5.0, 6.0));
    }

    #[test]
    fn a_change_to_a_stat_that_is_not_known_is_ignored() {
        assert_eq!(HudChange::read(&mut Reader::new(&[15]), 54).unwrap(), None);
    }
}
