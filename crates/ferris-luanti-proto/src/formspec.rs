//! Formspecs: the text language servers use to describe menus and forms,
//! and the answers a client sends back.
//!
//! A formspec is a run of elements like `button[1,1;2,1;ok;OK]`. Luanti's
//! client splits the text on `]`, each element on its first `[`, and its
//! arguments on `;` and `,`, where a backslash keeps the next character from
//! counting (`split` and `unescape_string` in `util/string.h`;
//! `GUIFormSpecMenu::regenerateGui` and `parseElement`; verified against
//! 5.18.0). Argument counts are checked per element, and an element that
//! does not fit is logged and skipped. This module does the same, except
//! that an element it does not model, or cannot read, is kept as
//! [`Element::Other`] so that nothing is lost.
//!
//! Positions and sizes are the numbers as written. Whether they are in the
//! old coordinate system or "real coordinates"
//! ([`Formspec::uses_real_coordinates`]) decides how a client lays them out;
//! [`Formspec::layout`] works that out.
//!
//! [`Form`] holds the state a user would change (text typed, boxes ticked)
//! and builds the field list the server expects (`GUIFormSpecMenu::acceptInput`).

mod hypertext;
mod layout;

pub use layout::{Layout, Placed};

use std::collections::BTreeMap;

use crate::inventory::InventoryLocation;
use crate::nodemeta::NodeMetadata;
use crate::text::translate_without_catalog;
use crate::wire::V3s16;

/// How deeply containers may nest; deeper ones are kept as [`Element::Other`]
/// so a hostile formspec cannot make the tree arbitrarily deep.
pub const MAX_NESTING: usize = 32;

/// A position, as written.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Pos {
    /// Horizontal.
    pub x: f32,
    /// Vertical.
    pub y: f32,
}

/// A width and a height, as written.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Size {
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

/// An inventory a `list[]` or `listring[]` refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ListLocation {
    /// `context` (or `current_name`): whatever the formspec belongs to, usually the node that
    /// was clicked.
    Context,
    /// A named inventory.
    Inventory(InventoryLocation),
}

/// The sort of button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ButtonKind {
    /// `button`
    Normal,
    /// `button_exit`: closes the form.
    Exit,
    /// `button_url`: opens a link.
    Url,
    /// `button_url_exit`
    UrlExit,
}

/// The sort of text input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum FieldKind {
    /// `field`
    Text,
    /// `pwdfield`
    Password,
    /// `textarea`
    TextArea,
}

/// What a tooltip belongs to.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TooltipTarget {
    /// The element of this name.
    Element(String),
    /// An area of the form.
    Area {
        /// Position.
        pos: Pos,
        /// Size.
        size: Size,
    },
}

/// One column of a table (`tablecolumns[]`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TableColumn {
    /// `text`, `image`, `color`, `indent` or `tree`.
    pub kind: String,
    /// Its options as name and value (the value empty if none was given).
    pub options: Vec<(String, String)>,
}

/// One element of a formspec.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Element {
    /// `container[x,y]` ... `container_end[]`
    Container {
        /// Where its contents are offset to.
        pos: Pos,
        /// What is inside.
        elements: Vec<Element>,
    },
    /// `scroll_container[x,y;w,h;scrollbar name;orientation;factor;padding]`
    ScrollContainer {
        /// Position.
        pos: Pos,
        /// Visible size.
        size: Size,
        /// The scrollbar that scrolls it.
        scrollbar: String,
        /// `vertical` or `horizontal`.
        orientation: String,
        /// How much one step scrolls, if given.
        factor: Option<f32>,
        /// Extra space after the contents, if given.
        padding: Option<f32>,
        /// What is inside.
        elements: Vec<Element>,
    },
    /// `label[x,y;text]` (or `label[x,y;w,h;text]` in real coordinates)
    Label {
        /// Position.
        pos: Pos,
        /// Size, if given.
        size: Option<Size>,
        /// The text.
        text: String,
    },
    /// `vertlabel[x,y;text]`
    VertLabel {
        /// Position.
        pos: Pos,
        /// The text.
        text: String,
    },
    /// `image[x,y;w,h;texture;middle]` (the old `image[x,y;texture]` has no
    /// size)
    Image {
        /// Position.
        pos: Pos,
        /// Size, if given.
        size: Option<Size>,
        /// Texture name.
        texture: String,
        /// The 9-slice middle, if given.
        middle: Option<String>,
    },
    /// `item_image[x,y;w,h;item name]`
    ItemImage {
        /// Position.
        pos: Pos,
        /// Size.
        size: Size,
        /// Item name.
        item: String,
    },
    /// `button`, `button_exit`, `button_url` and `button_url_exit`
    Button {
        /// Position.
        pos: Pos,
        /// Size.
        size: Size,
        /// The name the server gets when it is pressed.
        name: String,
        /// The text on it.
        label: String,
        /// What kind.
        kind: ButtonKind,
        /// The link of a URL button.
        url: Option<String>,
    },
    /// `image_button[x,y;w,h;texture;name;label;noclip;drawborder;pressed]`
    /// and `image_button_exit`
    ImageButton {
        /// Position.
        pos: Pos,
        /// Size.
        size: Size,
        /// Texture name.
        texture: String,
        /// The name the server gets when it is pressed.
        name: String,
        /// The text on it.
        label: String,
        /// Whether it closes the form.
        exit: bool,
        /// Whether it has a button's face behind the texture.
        draw_border: bool,
        /// The texture while it is pressed, if given.
        pressed: Option<String>,
    },
    /// `item_image_button[x,y;w,h;item name;name;label]`
    ItemImageButton {
        /// Position.
        pos: Pos,
        /// Size.
        size: Size,
        /// Item name.
        item: String,
        /// The name the server gets when it is pressed.
        name: String,
        /// The text on it.
        label: String,
    },
    /// `field`, `pwdfield` and `textarea`. The old
    /// `field[name;label;default]` has no position or size.
    Field {
        /// Position, if given.
        pos: Option<Pos>,
        /// Size, if given.
        size: Option<Size>,
        /// The field's name in the answer.
        name: String,
        /// Its label.
        label: String,
        /// Its starting text.
        default: String,
        /// What kind.
        kind: FieldKind,
    },
    /// `checkbox[x,y;name;label;selected]`
    Checkbox {
        /// Position.
        pos: Pos,
        /// The name in the answer.
        name: String,
        /// Its label.
        label: String,
        /// Whether it starts ticked.
        selected: bool,
    },
    /// `dropdown[x,y;w;name;item1,item2;selected;index event]`
    Dropdown {
        /// Position.
        pos: Pos,
        /// Size (the height is 0 if not given).
        size: Size,
        /// The name in the answer.
        name: String,
        /// The choices.
        items: Vec<String>,
        /// The choice at the start, counting from 1, if the formspec says;
        /// `Some(0)` is "none", and without it the first is chosen.
        selected: Option<usize>,
        /// Whether the answer is the choice's number, not its text.
        index_event: bool,
    },
    /// `tabheader[x,y;name;caption1,caption2;current;transparent;border]`,
    /// or with `height` or `width,height` before the name
    TabHeader {
        /// Position: the bottom left corner.
        pos: Pos,
        /// Width, if given (otherwise the form's).
        width: Option<f32>,
        /// Height, if given.
        height: Option<f32>,
        /// The name in the answer.
        name: String,
        /// The tabs.
        captions: Vec<String>,
        /// The tab at the start, counting from 1.
        current: usize,
        /// Whether it has no background.
        transparent: bool,
        /// Whether it draws a border.
        draw_border: bool,
    },
    /// `scrollbar[x,y;w,h;orientation;name;value]`
    Scrollbar {
        /// Position.
        pos: Pos,
        /// Size.
        size: Size,
        /// Whether it runs up and down.
        vertical: bool,
        /// The name in the answer.
        name: String,
        /// Where it starts.
        value: i32,
    },
    /// `textlist[x,y;w,h;name;item1,item2;selected;transparent]`
    TextList {
        /// Position.
        pos: Pos,
        /// Size.
        size: Size,
        /// The name in the answer.
        name: String,
        /// The rows.
        items: Vec<String>,
        /// The row selected at the start, counting from 1; 0 for none.
        selected: usize,
        /// Whether it has no background.
        transparent: bool,
    },
    /// `table[x,y;w,h;name;cell1,cell2;selected]`
    Table {
        /// Position.
        pos: Pos,
        /// Size.
        size: Size,
        /// The name in the answer.
        name: String,
        /// All cells, row by row (see `tablecolumns[]`, which is an
        /// [`Element::Other`]).
        cells: Vec<String>,
        /// The row selected at the start, counting from 1; 0 for none.
        selected: usize,
    },
    /// `list[inventory location;list name;x,y;w,h;start index]`
    List {
        /// The inventory.
        location: ListLocation,
        /// The list in it.
        name: String,
        /// Position.
        pos: Pos,
        /// Size in slots.
        size: Size,
        /// The first slot shown.
        start: usize,
    },
    /// `listring[inventory location;list name]`, or `listring[]` to cycle
    /// through all lists shown
    ListRing(Option<(ListLocation, String)>),
    /// `box[x,y;w,h;color]`
    Box {
        /// Position.
        pos: Pos,
        /// Size.
        size: Size,
        /// Color as written.
        color: String,
    },
    /// `hypertext[x,y;w,h;name;text]`
    Hypertext {
        /// Position.
        pos: Pos,
        /// Size.
        size: Size,
        /// Its name.
        name: String,
        /// The markup text.
        text: String,
    },
    /// `style[selectors;name=value;...]` and `style_type[...]`, which apply
    /// to the elements after it.
    Style {
        /// Whether the selectors name element types (`style_type`) rather
        /// than elements.
        by_type: bool,
        /// Names or types, each perhaps with `:state+state`, as written.
        selectors: Vec<String>,
        /// The properties, names in lower case.
        properties: Vec<(String, String)>,
    },
    /// `tooltip[element;text;bgcolor;color]` or
    /// `tooltip[x,y;w,h;text;bgcolor;color]`
    Tooltip {
        /// What it belongs to.
        target: TooltipTarget,
        /// The text.
        text: String,
        /// Background and text color, if given.
        colors: Option<(String, String)>,
    },
    /// `hypertip[element;static pos;width;name;text]` or, for an area,
    /// `hypertip[x,y;w,h;static pos;width;name;text]`
    HyperTip {
        /// What it belongs to.
        target: TooltipTarget,
        /// Where it always shows; `None` follows the pointer.
        static_pos: Option<Pos>,
        /// Its width in `em`.
        width: f32,
        /// Its name.
        name: String,
        /// The markup text.
        text: String,
    },
    /// `background[x,y;w,h;texture;auto_clip]` and `background9[...;middle]`
    Background {
        /// Position (an offset with `auto_clip`).
        pos: Pos,
        /// Size (unused with `auto_clip`).
        size: Size,
        /// Texture name.
        texture: String,
        /// Whether it fills the form.
        auto_clip: bool,
        /// The 9-slice middle, if given.
        middle: Option<String>,
        /// Whether it was written `background9`.
        nine_slice: bool,
    },
    /// `bgcolor[color;fullscreen;fullscreen color]`; `None` where left empty
    /// or out
    BgColor {
        /// The form's background color.
        color: Option<String>,
        /// `true`, `false`, `both` or `neither`: which colors are drawn.
        fullscreen: Option<String>,
        /// The color behind the whole screen.
        fullscreen_color: Option<String>,
    },
    /// `listcolors[slot;hovered;border;tooltip bg;tooltip color]`
    ListColors {
        /// Slot background.
        slot: String,
        /// Slot background under the pointer.
        hovered: String,
        /// Slot border, if given.
        border: Option<String>,
        /// The default tooltip colors, if given.
        tooltip: Option<(String, String)>,
    },
    /// `listimages[slot;hovered]`; `None` where left empty
    ListImages {
        /// Slot background image.
        slot: Option<String>,
        /// Slot image under the pointer.
        hovered: Option<String>,
    },
    /// `tablecolumns[type,option=value,...;...]`, for the tables after it
    TableColumns(Vec<TableColumn>),
    /// `tableoptions[name=value;...]`, for the tables after it
    TableOptions(Vec<(String, String)>),
    /// `scrollbaroptions[name=value;...]`, for the scrollbars after it
    ScrollbarOptions(Vec<(String, String)>),
    /// `animated_image[x,y;w,h;name;texture;frames;duration;start;middle]`
    AnimatedImage {
        /// Position.
        pos: Pos,
        /// Size.
        size: Size,
        /// The name in the answer.
        name: String,
        /// Texture of the frames, one above the other.
        texture: String,
        /// How many frames.
        frames: u32,
        /// Milliseconds per frame; 0 stays on one.
        frame_duration: u32,
        /// The frame it starts on, counting from 1.
        frame_start: u32,
        /// The 9-slice middle, if given.
        middle: Option<String>,
    },
    /// `model[x,y;w,h;name;mesh;textures;rotation;continuous;mouse;loop;speed]`
    Model {
        /// Position.
        pos: Pos,
        /// Size.
        size: Size,
        /// Its name.
        name: String,
        /// Mesh file.
        mesh: String,
        /// Textures.
        textures: Vec<String>,
        /// Starting rotation in degrees (x, y), if given.
        rotation: Option<Pos>,
        /// Whether it keeps turning.
        continuous: bool,
        /// Whether the mouse turns it.
        mouse_control: bool,
        /// Animation frames to loop, if given.
        frame_loop: Option<(f32, f32)>,
        /// Frames per second, if given.
        speed: Option<f32>,
    },
    /// `button_key[x,y;w,h;name;key]`: shows a key and captures another
    ButtonKey {
        /// Position.
        pos: Pos,
        /// Size.
        size: Size,
        /// The name in the answer.
        name: String,
        /// The key it shows at the start (such as `KEY_SPACE`).
        key: String,
    },
    /// `set_focus[name;force]`
    SetFocus {
        /// The element to focus.
        name: String,
        /// Whether to do so even when the form is sent again.
        force: bool,
    },
    /// Any element not modeled here and any modeled one whose arguments do
    /// not fit.
    Other {
        /// The element's name.
        name: String,
        /// Its arguments, split on `;`, with escapes still in.
        args: Vec<String>,
    },
}

/// A parsed formspec.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Formspec {
    /// `formspec_version[n]`, 1 if absent.
    pub version: u32,
    /// `size[w,h,fixed]`.
    pub size: Option<(Size, bool)>,
    /// `position[x,y]`.
    pub position: Option<Pos>,
    /// `anchor[x,y]`.
    pub anchor: Option<Pos>,
    /// `padding[x,y]`.
    pub padding: Option<Pos>,
    /// `real_coordinates[bool]`, `None` if the formspec does not say. See
    /// [`uses_real_coordinates`](Self::uses_real_coordinates).
    pub real_coordinates: Option<bool>,
    /// `no_prepend[]`: the server's prepended formspec is not applied.
    pub no_prepend: bool,
    /// `allow_close[]`; true unless it says false.
    pub allow_close: bool,
    /// `field_close_on_enter[name;bool]`: which fields close the form on
    /// Enter, where the formspec says. Others do (the default).
    pub close_on_enter: BTreeMap<String, bool>,
    /// `field_enter_after_edit[name;bool]`: which fields press Enter when
    /// editing ends (Android only).
    pub enter_after_edit: BTreeMap<String, bool>,
    /// Everything else, in order.
    pub elements: Vec<Element>,
}

impl Default for Formspec {
    fn default() -> Self {
        Self {
            version: 1,
            size: None,
            position: None,
            anchor: None,
            padding: None,
            real_coordinates: None,
            no_prepend: false,
            allow_close: true,
            close_on_enter: BTreeMap::new(),
            enter_after_edit: BTreeMap::new(),
            elements: Vec::new(),
        }
    }
}

/// `split`: cuts at `delim` unless escaped; the escape characters stay.
fn split_escaped(s: &str, delim: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for c in s.chars() {
        if escaped {
            current.push('\\');
            current.push(c);
            escaped = false;
        } else if c == delim {
            parts.push(std::mem::take(&mut current));
        } else if c == '\\' {
            escaped = true;
        } else {
            current.push(c);
        }
    }
    parts.push(current);
    parts
}

/// `unescape_string`: drops each backslash and keeps what follows it.
pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `is_yes`: "y", "yes", "true", or a non-zero number.
fn is_yes(s: &str) -> bool {
    let s = s.trim().to_ascii_lowercase();
    s == "y" || s == "yes" || s == "true" || leading_int(&s) != 0
}

/// `atoi`: the integer a string starts with, 0 if none.
fn leading_int(s: &str) -> i64 {
    let s = s.trim_start();
    let (sign, rest) = match s.strip_prefix('-') {
        Some(r) => (-1, r),
        None => (1, s.strip_prefix('+').unwrap_or(s)),
    };
    let digits: String = rest
        .chars()
        .take_while(char::is_ascii_digit)
        .take(18)
        .collect();
    sign * digits.parse::<i64>().unwrap_or(0)
}

fn number(s: &str) -> Option<f32> {
    s.trim().parse::<f32>().ok().filter(|f| f.is_finite())
}

/// `a,b` as two numbers.
fn pair(s: &str) -> Option<(f32, f32)> {
    let parts = split_escaped(s, ',');
    if parts.len() != 2 {
        return None;
    }
    Some((number(&parts[0])?, number(&parts[1])?))
}

fn pos(s: &str) -> Option<Pos> {
    pair(s).map(|(x, y)| Pos { x, y })
}

fn size(s: &str) -> Option<Size> {
    pair(s).map(|(w, h)| Size { w, h })
}

fn list_location(s: &str) -> Option<ListLocation> {
    let s = s.trim();
    // Luanti takes `current_name` for `context`
    if s == "context" || s == "current_name" {
        return Some(ListLocation::Context);
    }
    let (kind, rest) = s.split_once(':').unwrap_or((s, ""));
    Some(ListLocation::Inventory(match kind {
        "current_player" => InventoryLocation::CurrentPlayer,
        "player" => InventoryLocation::Player(rest.to_string()),
        "detached" => InventoryLocation::Detached(rest.to_string()),
        "nodemeta" => {
            let c: Vec<_> = rest.split(',').collect();
            if c.len() != 3 {
                return None;
            }
            InventoryLocation::NodeMeta(V3s16 {
                x: c[0].trim().parse().ok()?,
                y: c[1].trim().parse().ok()?,
                z: c[2].trim().parse().ok()?,
            })
        }
        _ => return None,
    }))
}

/// The text unescaped, `None` if there is none.
fn given(s: &str) -> Option<String> {
    (!s.is_empty()).then(|| unescape(s))
}

/// `name=value`, split at the first `=`; the value is empty without one.
fn option(s: &str) -> (String, String) {
    let s = unescape(s);
    match s.split_once('=') {
        Some((name, value)) => (name.to_string(), value.to_string()),
        None => (s, String::new()),
    }
}

/// A tooltip's target from the first argument or two, and how many it took.
fn tooltip_target(args: &[String]) -> Option<(TooltipTarget, usize)> {
    let first = args.first()?;
    if split_escaped(first, ',').len() < 2 {
        return Some((TooltipTarget::Element(first.clone()), 1));
    }
    let area = TooltipTarget::Area {
        pos: pos(first)?,
        size: size(args.get(1)?)?,
    };
    Some((area, 2))
}

fn style(by_type: bool, args: &[String]) -> Option<Element> {
    let (selectors, rest) = args.split_first()?;
    if rest.is_empty() {
        return None;
    }
    let mut properties = Vec::new();
    for part in rest {
        let (name, value) = part.split_once('=')?;
        properties.push((
            name.trim().to_ascii_lowercase(),
            unescape(value).trim().to_string(),
        ));
    }
    Some(Element::Style {
        by_type,
        selectors: split_escaped(selectors, ','),
        properties,
    })
}

fn tooltip(args: &[String]) -> Option<Element> {
    let (target, used) = tooltip_target(args)?;
    let rest = &args[used..];
    let colors = match rest {
        [_] => None,
        [_, background, color] => Some((background.clone(), color.clone())),
        _ => return None,
    };
    Some(Element::Tooltip {
        target,
        text: unescape(rest.first()?),
        colors,
    })
}

fn hypertip(args: &[String]) -> Option<Element> {
    let (target, used) = tooltip_target(args)?;
    let [static_pos, width, name, text] = args.get(used..)? else {
        return None;
    };
    Some(Element::HyperTip {
        target,
        static_pos: if static_pos.is_empty() {
            None
        } else {
            Some(pos(static_pos)?)
        },
        width: number(width)?,
        name: name.clone(),
        text: text.clone(),
    })
}

fn model(args: &[String]) -> Option<Element> {
    let a = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
    let range = |s: &str| pair(s);
    Some(Element::Model {
        pos: pos(a(0))?,
        size: size(a(1))?,
        name: unescape(a(2)),
        mesh: unescape(a(3)),
        textures: items(a(4)),
        rotation: pos(a(5)),
        continuous: is_yes(a(6)),
        mouse_control: a(7).is_empty() || is_yes(a(7)),
        frame_loop: range(a(8)),
        speed: number(a(9)),
    })
}

fn animated_image(args: &[String]) -> Option<Element> {
    let a = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
    let frames = a(4).trim().parse::<u32>().ok()?;
    // the first unless said; the client keeps it within the frames
    let start = u32::try_from(leading_int(a(6))).unwrap_or(1);
    Some(Element::AnimatedImage {
        pos: pos(a(0))?,
        size: size(a(1))?,
        name: a(2).to_string(),
        texture: unescape(a(3)),
        frames,
        frame_duration: a(5).trim().parse().ok()?,
        frame_start: start.clamp(1, frames.max(1)),
        middle: (args.len() == 8).then(|| a(7).to_string()),
    })
}

/// A comma list, each item unescaped; an empty text is no items.
fn items(s: &str) -> Vec<String> {
    if s.is_empty() {
        return Vec::new();
    }
    split_escaped(s, ',').iter().map(|i| unescape(i)).collect()
}

impl Formspec {
    /// Parses a formspec. Never fails: what cannot be read is kept as
    /// [`Element::Other`].
    pub fn parse(text: &str) -> Self {
        let mut spec = Self::default();
        // a stack of containers being filled; the bottom is the top level
        let mut stack: Vec<(Frame, Vec<Element>)> = Vec::new();
        let mut top: Vec<Element> = Vec::new();
        for token in split_escaped(text, ']') {
            let Some((name, args)) = token.split_once('[') else {
                continue;
            };
            let name = name.trim().to_string();
            let args = split_escaped(args, ';');
            let parsed = spec.element(&name, &args);
            match parsed {
                Parsed::Done => {}
                Parsed::Element(e) => top.push(e),
                Parsed::Open(frame) => {
                    if stack.len() < MAX_NESTING {
                        stack.push((frame, std::mem::take(&mut top)));
                    } else {
                        top.push(Element::Other { name, args });
                    }
                }
                Parsed::Close(kind) => {
                    // a stray end, or one of the wrong kind, is ignored
                    if stack.last().is_some_and(|(f, _)| f.kind() == kind)
                        && let Some((frame, mut parent)) = stack.pop()
                    {
                        parent.push(frame.finish(std::mem::take(&mut top)));
                        top = parent;
                    }
                }
            }
        }
        // containers never closed hold what they got
        while let Some((frame, mut parent)) = stack.pop() {
            parent.push(frame.finish(std::mem::take(&mut top)));
            top = parent;
        }
        spec.elements = top;
        spec
    }

    /// Reads one element, applying header elements to `self`.
    fn element(&mut self, name: &str, args: &[String]) -> Parsed {
        let other = || {
            Parsed::Element(Element::Other {
                name: name.to_string(),
                args: args.to_vec(),
            })
        };
        let n = args.len();
        let a = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
        match name {
            "formspec_version" => {
                if let Ok(v) = a(0).trim().parse::<u32>() {
                    self.version = v;
                }
                Parsed::Done
            }
            "size" => {
                let c = split_escaped(a(0), ',');
                match (c.len(), number(&c[0]), c.get(1).and_then(|s| number(s))) {
                    (2 | 3, Some(w), Some(h)) => {
                        let fixed = c.get(2).is_some_and(|s| is_yes(s));
                        self.size = Some((Size { w, h }, fixed));
                        Parsed::Done
                    }
                    _ => other(),
                }
            }
            "position" | "anchor" | "padding" => match pos(a(0)) {
                Some(p) => {
                    match name {
                        "position" => self.position = Some(p),
                        "anchor" => self.anchor = Some(p),
                        _ => self.padding = Some(p),
                    }
                    Parsed::Done
                }
                None => other(),
            },
            "no_prepend" => {
                self.no_prepend = true;
                Parsed::Done
            }
            "real_coordinates" => {
                self.real_coordinates = Some(is_yes(a(0)));
                Parsed::Done
            }
            "allow_close" => {
                self.allow_close = is_yes(a(0));
                Parsed::Done
            }
            "field_close_on_enter" if n == 2 => {
                self.close_on_enter.insert(a(0).to_string(), is_yes(a(1)));
                Parsed::Done
            }
            "field_enter_after_edit" if n == 2 => {
                self.enter_after_edit.insert(a(0).to_string(), is_yes(a(1)));
                Parsed::Done
            }
            "style" | "style_type" => match style(name == "style_type", args) {
                Some(e) => Parsed::Element(e),
                None => other(),
            },
            "tooltip" => tooltip(args).map_or_else(other, Parsed::Element),
            "hypertip" => hypertip(args).map_or_else(other, Parsed::Element),
            "model" if (5..=10).contains(&n) => model(args).map_or_else(other, Parsed::Element),
            "animated_image" if (6..=8).contains(&n) => {
                animated_image(args).map_or_else(other, Parsed::Element)
            }
            "background" | "background9" if (3..=5).contains(&n) => match (pos(a(0)), size(a(1))) {
                (Some(pos), Some(size)) => Parsed::Element(Element::Background {
                    pos,
                    size,
                    texture: unescape(a(2)),
                    auto_clip: is_yes(a(3)),
                    middle: (n == 5).then(|| a(4).to_string()),
                    nine_slice: name == "background9",
                }),
                _ => other(),
            },
            "bgcolor" if (1..=3).contains(&n) => Parsed::Element(Element::BgColor {
                color: given(a(0)),
                fullscreen: given(a(1)),
                fullscreen_color: given(a(2)),
            }),
            "listcolors" if matches!(n, 2 | 3 | 5) => Parsed::Element(Element::ListColors {
                slot: a(0).to_string(),
                hovered: a(1).to_string(),
                border: (n >= 3).then(|| a(2).to_string()),
                tooltip: (n == 5).then(|| (a(3).to_string(), a(4).to_string())),
            }),
            "listimages" if n == 2 => Parsed::Element(Element::ListImages {
                slot: given(a(0)),
                hovered: given(a(1)),
            }),
            "tablecolumns" => Parsed::Element(Element::TableColumns(
                args.iter()
                    .map(|column| {
                        let parts = split_escaped(column, ',');
                        let mut parts = parts.iter();
                        TableColumn {
                            kind: parts.next().cloned().unwrap_or_default(),
                            options: parts.map(|p| option(p)).collect(),
                        }
                    })
                    .collect(),
            )),
            "tableoptions" => Parsed::Element(Element::TableOptions(
                args.iter().map(|p| option(p)).collect(),
            )),
            "scrollbaroptions" => Parsed::Element(Element::ScrollbarOptions(
                args.iter().map(|p| option(p)).collect(),
            )),
            "button_key" if n == 4 => match (pos(a(0)), size(a(1))) {
                (Some(pos), Some(size)) => Parsed::Element(Element::ButtonKey {
                    pos,
                    size,
                    name: a(2).to_string(),
                    key: unescape(a(3)),
                }),
                _ => other(),
            },
            "set_focus" if n == 1 || n == 2 => Parsed::Element(Element::SetFocus {
                name: a(0).to_string(),
                force: is_yes(a(1)),
            }),
            "container" if n == 1 => match pos(a(0)) {
                Some(pos) => Parsed::Open(Frame::Container(pos)),
                None => other(),
            },
            "container_end" => Parsed::Close(FrameKind::Container),
            "scroll_container" if (4..=6).contains(&n) => match (pos(a(0)), size(a(1))) {
                (Some(pos), Some(size)) => Parsed::Open(Frame::Scroll {
                    pos,
                    size,
                    scrollbar: a(2).to_string(),
                    orientation: a(3).to_string(),
                    factor: number(a(4)),
                    padding: number(a(5)),
                }),
                _ => other(),
            },
            "scroll_container_end" => Parsed::Close(FrameKind::Scroll),
            "label" if n == 2 || n == 3 => {
                let (size, text) = if n == 3 {
                    (size(a(1)), a(2))
                } else {
                    (None, a(1))
                };
                match pos(a(0)) {
                    Some(pos) if n == 2 || size.is_some() => Parsed::Element(Element::Label {
                        pos,
                        size,
                        text: unescape(text),
                    }),
                    _ => other(),
                }
            }
            "vertlabel" if n == 2 => match pos(a(0)) {
                Some(pos) => Parsed::Element(Element::VertLabel {
                    pos,
                    text: unescape(a(1)),
                }),
                None => other(),
            },
            "image" if (2..=4).contains(&n) => {
                if n == 2 {
                    match pos(a(0)) {
                        Some(pos) => Parsed::Element(Element::Image {
                            pos,
                            size: None,
                            texture: unescape(a(1)),
                            middle: None,
                        }),
                        None => other(),
                    }
                } else {
                    match (pos(a(0)), size(a(1))) {
                        (Some(pos), Some(size)) => Parsed::Element(Element::Image {
                            pos,
                            size: Some(size),
                            texture: unescape(a(2)),
                            middle: (n == 4).then(|| a(3).to_string()),
                        }),
                        _ => other(),
                    }
                }
            }
            "item_image" if n == 3 => match (pos(a(0)), size(a(1))) {
                (Some(pos), Some(size)) => Parsed::Element(Element::ItemImage {
                    pos,
                    size,
                    item: unescape(a(2)),
                }),
                _ => other(),
            },
            "button" | "button_exit" | "button_url" | "button_url_exit" => {
                let url_kind = name.starts_with("button_url");
                if n != if url_kind { 5 } else { 4 } {
                    return other();
                }
                match (pos(a(0)), size(a(1))) {
                    (Some(pos), Some(size)) => Parsed::Element(Element::Button {
                        pos,
                        size,
                        name: a(2).to_string(),
                        label: unescape(a(3)),
                        kind: match name {
                            "button" => ButtonKind::Normal,
                            "button_exit" => ButtonKind::Exit,
                            "button_url" => ButtonKind::Url,
                            _ => ButtonKind::UrlExit,
                        },
                        url: url_kind.then(|| unescape(a(4))),
                    }),
                    _ => other(),
                }
            }
            "image_button" | "image_button_exit" if (5..=8).contains(&n) && n != 6 => {
                match (pos(a(0)), size(a(1))) {
                    (Some(pos), Some(size)) => Parsed::Element(Element::ImageButton {
                        pos,
                        size,
                        texture: unescape(a(2)),
                        name: a(3).to_string(),
                        label: unescape(a(4)),
                        exit: name == "image_button_exit",
                        draw_border: n < 7 || matches!(a(6), "true" | "yes" | ""),
                        pressed: (n == 8).then(|| unescape(a(7))),
                    }),
                    _ => other(),
                }
            }
            "item_image_button" if n == 5 => match (pos(a(0)), size(a(1))) {
                (Some(pos), Some(size)) => Parsed::Element(Element::ItemImageButton {
                    pos,
                    size,
                    item: unescape(a(2)),
                    name: a(3).to_string(),
                    label: unescape(a(4)),
                }),
                _ => other(),
            },
            "field" | "textarea" if n >= 3 => {
                if n == 3 || n == 4 {
                    // the old form: name, label, default
                    return Parsed::Element(Element::Field {
                        pos: None,
                        size: None,
                        name: a(0).to_string(),
                        label: unescape(a(1)),
                        default: unescape(a(2)),
                        kind: FieldKind::Text,
                    });
                }
                match (pos(a(0)), size(a(1))) {
                    (Some(pos), Some(size)) => Parsed::Element(Element::Field {
                        pos: Some(pos),
                        size: Some(size),
                        name: a(2).to_string(),
                        label: unescape(a(3)),
                        default: unescape(a(4)),
                        kind: if name == "textarea" {
                            FieldKind::TextArea
                        } else {
                            FieldKind::Text
                        },
                    }),
                    _ => other(),
                }
            }
            "pwdfield" if n == 4 => match (pos(a(0)), size(a(1))) {
                (Some(pos), Some(size)) => Parsed::Element(Element::Field {
                    pos: Some(pos),
                    size: Some(size),
                    name: a(2).to_string(),
                    label: unescape(a(3)),
                    default: String::new(),
                    kind: FieldKind::Password,
                }),
                _ => other(),
            },
            "checkbox" if n == 3 || n == 4 => match pos(a(0)) {
                Some(pos) => Parsed::Element(Element::Checkbox {
                    pos,
                    name: a(1).to_string(),
                    label: unescape(a(2)),
                    selected: n == 4 && is_yes(a(3)),
                }),
                None => other(),
            },
            "dropdown" if n == 5 || n == 6 => {
                let geom = split_escaped(a(1), ',');
                let size = match geom.len() {
                    1 => number(&geom[0]).map(|w| Size { w, h: 0.0 }),
                    2 => self::size(a(1)),
                    _ => None,
                };
                match (pos(a(0)), size) {
                    (Some(pos), Some(size)) => Parsed::Element(Element::Dropdown {
                        pos,
                        size,
                        name: a(2).to_string(),
                        items: items(a(3)),
                        selected: (!a(4).trim().is_empty())
                            .then(|| usize::try_from(leading_int(a(4))).unwrap_or(0)),
                        index_event: n == 6 && is_yes(a(5)),
                    }),
                    _ => other(),
                }
            }
            "tabheader" if matches!(n, 4 | 6 | 7) => {
                let with_height = n == 7;
                let i = usize::from(with_height);
                // `height`, or `width,height`
                let (width, height) = match pair(a(1)) {
                    _ if !with_height => (None, None),
                    Some((w, h)) => (Some(w), Some(h)),
                    None => (None, number(a(1))),
                };
                match pos(a(0)) {
                    Some(pos) if !with_height || height.is_some() => {
                        Parsed::Element(Element::TabHeader {
                            pos,
                            width,
                            height,
                            name: a(1 + i).to_string(),
                            captions: items(a(2 + i)),
                            current: usize::try_from(leading_int(a(3 + i))).unwrap_or(1),
                            transparent: n >= 6 && is_yes(a(4 + i)),
                            draw_border: n < 6 || is_yes(a(5 + i)),
                        })
                    }
                    _ => other(),
                }
            }
            "scrollbar" if n == 5 => match (pos(a(0)), size(a(1))) {
                (Some(pos), Some(size)) => Parsed::Element(Element::Scrollbar {
                    pos,
                    size,
                    vertical: a(2) == "vertical",
                    name: a(3).to_string(),
                    value: i32::try_from(leading_int(a(4))).unwrap_or(0),
                }),
                _ => other(),
            },
            "textlist" if (4..=6).contains(&n) => match (pos(a(0)), size(a(1))) {
                (Some(pos), Some(size)) => Parsed::Element(Element::TextList {
                    pos,
                    size,
                    name: a(2).to_string(),
                    items: items(a(3)),
                    selected: usize::try_from(leading_int(a(4))).unwrap_or(0),
                    transparent: n == 6 && is_yes(a(5)),
                }),
                _ => other(),
            },
            "table" if n == 4 || n == 5 => match (pos(a(0)), size(a(1))) {
                (Some(pos), Some(size)) => Parsed::Element(Element::Table {
                    pos,
                    size,
                    name: a(2).to_string(),
                    cells: items(a(3)),
                    selected: usize::try_from(leading_int(a(4))).unwrap_or(0),
                }),
                _ => other(),
            },
            "list" if n == 4 || n == 5 => match (list_location(a(0)), pos(a(2)), size(a(3))) {
                (Some(location), Some(pos), Some(size)) => Parsed::Element(Element::List {
                    location,
                    name: a(1).to_string(),
                    pos,
                    size,
                    start: if n == 5 {
                        usize::try_from(leading_int(a(4))).unwrap_or(0)
                    } else {
                        0
                    },
                }),
                _ => other(),
            },
            "listring" if n == 1 && a(0).is_empty() || n == 0 => {
                Parsed::Element(Element::ListRing(None))
            }
            "listring" if n == 2 => match list_location(a(0)) {
                Some(l) => Parsed::Element(Element::ListRing(Some((l, a(1).to_string())))),
                None => other(),
            },
            "box" if n == 3 => match (pos(a(0)), size(a(1))) {
                (Some(pos), Some(size)) => Parsed::Element(Element::Box {
                    pos,
                    size,
                    color: a(2).to_string(),
                }),
                _ => other(),
            },
            "hypertext" if n == 4 => match (pos(a(0)), size(a(1))) {
                (Some(pos), Some(size)) => Parsed::Element(Element::Hypertext {
                    pos,
                    size,
                    name: a(2).to_string(),
                    text: a(3).to_string(),
                }),
                _ => other(),
            },
            _ => other(),
        }
    }

    /// Whether positions and sizes are in "real coordinates": what
    /// `real_coordinates[]` says, and without it, `formspec_version` 2 and
    /// later (`GUIFormSpecMenu::regenerateGui`).
    pub fn uses_real_coordinates(&self) -> bool {
        self.real_coordinates.unwrap_or(self.version >= 2)
    }

    /// Replaces `${name}` in the default text of fields and in labels with
    /// the node metadata field of that name (`NodeMetadataFormSource::resolveText`:
    /// only when the whole text is `${name}`; a missing field gives an empty
    /// text). Call it for a formspec taken from a node's metadata.
    pub fn resolve_metadata(&mut self, meta: &NodeMetadata) {
        fn resolve(text: &mut String, meta: &NodeMetadata) {
            if let Some(name) = text.strip_prefix("${").and_then(|t| t.strip_suffix('}')) {
                *text = meta.text(name).unwrap_or_default();
            }
        }
        fn walk(elements: &mut [Element], meta: &NodeMetadata) {
            for e in elements {
                match e {
                    Element::Field { default, .. } => resolve(default, meta),
                    Element::Label { text, .. } | Element::VertLabel { text, .. } => {
                        resolve(text, meta);
                    }
                    Element::Container { elements, .. }
                    | Element::ScrollContainer { elements, .. } => walk(elements, meta),
                    _ => {}
                }
            }
        }
        walk(&mut self.elements, meta);
    }

    /// Joins the formspec the server asked to put in front of all others
    /// (`TOCLIENT_FORMSPEC_PREPEND`) with this one, unless this one says
    /// `no_prepend[]`. `text` is the formspec's source, which must be what
    /// this was parsed from.
    pub fn parse_with_prepend(text: &str, prepend: &str) -> Self {
        let own = Self::parse(text);
        if own.no_prepend || prepend.is_empty() {
            return own;
        }
        // like Luanti, the prepended text comes first as plain text
        Self::parse(&format!("{prepend}{text}"))
    }
}

/// What reading one element came to.
enum Parsed {
    /// A header element, applied.
    Done,
    /// An element.
    Element(Element),
    /// The start of a container.
    Open(Frame),
    /// The end of a container.
    Close(FrameKind),
}

#[derive(PartialEq, Eq)]
enum FrameKind {
    Container,
    Scroll,
}

/// A container being filled.
enum Frame {
    Container(Pos),
    Scroll {
        pos: Pos,
        size: Size,
        scrollbar: String,
        orientation: String,
        factor: Option<f32>,
        padding: Option<f32>,
    },
}

impl Frame {
    fn kind(&self) -> FrameKind {
        match self {
            Self::Container(_) => FrameKind::Container,
            Self::Scroll { .. } => FrameKind::Scroll,
        }
    }

    fn finish(self, elements: Vec<Element>) -> Element {
        match self {
            Self::Container(pos) => Element::Container { pos, elements },
            Self::Scroll {
                pos,
                size,
                scrollbar,
                orientation,
                factor,
                padding,
            } => Element::ScrollContainer {
                pos,
                size,
                scrollbar,
                orientation,
                factor,
                padding,
                elements,
            },
        }
    }
}

/// What a form's answer to the server is: the fields of
/// `TOSERVER_INVENTORY_FIELDS` or `TOSERVER_NODEMETA_FIELDS`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Submission {
    /// Field name to value. Luanti's client uses a sorted map too.
    pub fields: BTreeMap<String, String>,
}

impl Submission {
    /// Whether the form is closing (`quit` is `true`).
    pub fn quits(&self) -> bool {
        self.fields.get("quit").is_some_and(|v| v == "true")
    }
}

/// An input of a form, with what it holds if that goes with later answers.
#[derive(Debug, Clone, PartialEq)]
enum State {
    Text(String),
    Checkbox,
    Dropdown {
        items: Vec<String>,
        selected: Option<usize>,
        index_event: bool,
    },
    Tab,
    Scroll {
        value: i32,
        min: i32,
        max: i32,
    },
    /// An animated image, which sends the frame it shows.
    Frame(u32),
    /// A key button.
    Key,
    /// Hypertext, with the actions that can be clicked in it.
    Hypertext(Vec<String>),
    /// A table or text list.
    Rows {
        text_list: bool,
    },
}

/// A formspec that is open: the text typed, the entries chosen, and so on.
///
/// Answers follow Luanti's client (`GUIFormSpecMenu::acceptInput` and
/// `OnEvent`). Text fields, dropdowns, scrollbars and animated images go with
/// every answer (an animated image as the frame it starts on, though in a
/// real client that moves with time).
/// A checkbox, tab header, table, text list or key button goes **only** in the answer
/// made when it changes, which Luanti sends at once: so
/// [`set_checked`](Self::set_checked) and its kin return that answer, for you
/// to send. The other answers come from [`press`](Self::press),
/// [`enter`](Self::enter), the key methods and [`close`](Self::close).
#[derive(Debug, Clone, PartialEq)]
pub struct Form {
    spec: Formspec,
    inputs: Vec<(String, State)>,
    /// Buttons by name, with their label and whether they close the form.
    buttons: Vec<(String, String, bool)>,
}

impl Form {
    /// Opens a formspec with each input at its starting value.
    pub fn new(spec: Formspec) -> Self {
        let mut form = Self {
            spec,
            inputs: Vec::new(),
            buttons: Vec::new(),
        };
        let elements = std::mem::take(&mut form.spec.elements);
        // `scrollbaroptions[]` holds for the scrollbars after it
        form.collect(&elements, &mut (0, 1000));
        form.spec.elements = elements;
        form
    }

    fn collect(&mut self, elements: &[Element], limits: &mut (i32, i32)) {
        for e in elements {
            match e {
                Element::Container { elements, .. } | Element::ScrollContainer { elements, .. } => {
                    self.collect(elements, limits);
                }
                Element::ScrollbarOptions(options) => {
                    for (name, value) in options {
                        let value = i32::try_from(leading_int(value)).unwrap_or(0);
                        match name.as_str() {
                            "min" => limits.0 = value,
                            "max" => limits.1 = value,
                            _ => {}
                        }
                    }
                }
                Element::AnimatedImage {
                    name, frame_start, ..
                } => self.inputs.push((name.clone(), State::Frame(*frame_start))),
                Element::ButtonKey { name, .. } => {
                    self.inputs.push((name.clone(), State::Key));
                }
                Element::Hypertext { name, text, .. } => {
                    // escaped for the formspec, then translated, then read
                    let markup = translate_without_catalog(&unescape(text));
                    self.inputs
                        .push((name.clone(), State::Hypertext(hypertext::actions(&markup))));
                }
                Element::Button {
                    name, label, kind, ..
                } => self.buttons.push((
                    name.clone(),
                    // only these send back the translated label
                    // (`parseButton`); image buttons and dropdowns do not
                    translate_without_catalog(label),
                    matches!(kind, ButtonKind::Exit | ButtonKind::UrlExit),
                )),
                Element::ImageButton {
                    name, label, exit, ..
                } => self.buttons.push((name.clone(), label.clone(), *exit)),
                Element::ItemImageButton { name, label, .. } => {
                    self.buttons.push((name.clone(), label.clone(), false));
                }
                Element::Field { name, default, .. } => {
                    self.inputs
                        .push((name.clone(), State::Text(default.clone())));
                }
                Element::Checkbox { name, .. } => {
                    self.inputs.push((name.clone(), State::Checkbox));
                }
                Element::Dropdown {
                    name,
                    items,
                    selected,
                    index_event,
                    ..
                } => {
                    // the first choice unless the formspec names one; 0 is
                    // `setSelected(-1)`, and a number out of range changes
                    // nothing
                    let sel = match *selected {
                        Some(0) => None,
                        Some(n) if n <= items.len() => Some(n - 1),
                        _ => (!items.is_empty()).then_some(0),
                    };
                    self.inputs.push((
                        name.clone(),
                        State::Dropdown {
                            items: items.clone(),
                            selected: sel,
                            index_event: *index_event,
                        },
                    ));
                }
                Element::TabHeader { name, .. } => {
                    self.inputs.push((name.clone(), State::Tab));
                }
                Element::Scrollbar { name, value, .. } => {
                    let (min, max) = (limits.0, limits.1.max(limits.0));
                    let value = (*value).clamp(min, max);
                    self.inputs
                        .push((name.clone(), State::Scroll { value, min, max }));
                }
                Element::TextList { name, .. } => self
                    .inputs
                    .push((name.clone(), State::Rows { text_list: true })),
                Element::Table { name, .. } => self
                    .inputs
                    .push((name.clone(), State::Rows { text_list: false })),
                _ => {}
            }
        }
    }

    /// The formspec this form shows.
    pub fn formspec(&self) -> &Formspec {
        &self.spec
    }

    /// The names of the inputs, in the order they appear.
    pub fn input_names(&self) -> impl Iterator<Item = &str> {
        self.inputs.iter().map(|(n, _)| n.as_str())
    }

    /// The names of the buttons.
    pub fn button_names(&self) -> impl Iterator<Item = &str> {
        self.buttons.iter().map(|(n, _, _)| n.as_str())
    }

    /// Where an input is. A later one of the same name wins, as in answers.
    fn find(&self, name: &str) -> Option<usize> {
        self.inputs.iter().rposition(|(n, _)| n == name)
    }

    /// The fields of an answer: what always goes, and the input that
    /// `changed`, with its value.
    fn answer(&self, changed: Option<(usize, String)>) -> BTreeMap<String, String> {
        // a change of dropdown leaves the other dropdowns out
        let alone = changed
            .as_ref()
            .is_some_and(|(i, _)| matches!(self.inputs.get(*i), Some((_, State::Dropdown { .. }))));
        let mut fields = BTreeMap::new();
        for (name, state) in &self.inputs {
            let value = match state {
                State::Text(t) => Some(t.clone()),
                State::Dropdown {
                    items,
                    selected,
                    index_event,
                } if !alone => selected.and_then(|i| dropdown_value(items, i, *index_event)),
                State::Scroll { value, .. } => Some(format!("VAL:{value}")),
                State::Frame(frame) => Some(frame.to_string()),
                _ => None,
            };
            // an input without a name is only shown
            if let Some(v) = value
                && !name.is_empty()
            {
                fields.insert(name.clone(), v);
            }
        }
        if let Some((i, value)) = changed
            && let Some((name, _)) = self.inputs.get(i)
        {
            fields.insert(name.clone(), value);
        }
        fields
    }

    /// Types text into a field. False if there is no such field. Typing sends
    /// nothing: the text goes with the next answer.
    pub fn set_text(&mut self, name: &str, text: &str) -> bool {
        match self.find(name).and_then(|i| self.inputs.get_mut(i)) {
            Some((_, State::Text(t))) => {
                *t = text.to_string();
                true
            }
            _ => false,
        }
    }

    /// Ticks or clears a checkbox: the answer to send. `None` if there is no
    /// such checkbox.
    #[must_use = "Luanti sends this answer when a checkbox changes"]
    pub fn set_checked(&mut self, name: &str, checked: bool) -> Option<Submission> {
        let i = self.find(name)?;
        matches!(self.inputs.get(i)?.1, State::Checkbox).then(|| Submission {
            fields: self.answer(Some((i, checked.to_string()))),
        })
    }

    /// Chooses an entry of a dropdown, counting from 1: the answer to send,
    /// which leaves other dropdowns out. `None` if there is no such dropdown
    /// or entry.
    #[must_use = "Luanti sends this answer when a dropdown changes"]
    pub fn select_item(&mut self, name: &str, index: usize) -> Option<Submission> {
        let i = self.find(name)?;
        let value = match self.inputs.get_mut(i)? {
            (
                _,
                State::Dropdown {
                    items,
                    selected,
                    index_event,
                },
            ) if (1..=items.len()).contains(&index) => {
                *selected = Some(index - 1);
                dropdown_value(items, index - 1, *index_event)?
            }
            _ => return None,
        };
        Some(Submission {
            fields: self.answer(Some((i, value))),
        })
    }

    /// Chooses a tab, counting from 1: the answer to send. `None` if there is
    /// no such tab header.
    #[must_use = "Luanti sends this answer when the tab changes"]
    pub fn select_tab(&mut self, name: &str, index: usize) -> Option<Submission> {
        let i = self.find(name)?;
        (matches!(self.inputs.get(i)?.1, State::Tab) && index >= 1).then(|| Submission {
            fields: self.answer(Some((i, index.to_string()))),
        })
    }

    /// Moves a scrollbar: the answer to send. `None` if there is no such
    /// scrollbar.
    #[must_use = "Luanti sends this answer when a scrollbar moves"]
    pub fn set_scroll(&mut self, name: &str, value: i32) -> Option<Submission> {
        let i = self.find(name)?;
        let value = match self.inputs.get_mut(i)? {
            (_, State::Scroll { value: v, min, max }) => {
                *v = value.clamp(*min, *max);
                *v
            }
            _ => return None,
        };
        Some(Submission {
            fields: self.answer(Some((i, format!("CHG:{value}")))),
        })
    }

    /// Gives a `button_key` a new key, named as Luanti names keys
    /// (`KEY_SPACE`, `KEY_KEY_W`): the answer to send. `None` if there is no
    /// such key button.
    #[must_use = "Luanti sends this answer when a key is captured"]
    pub fn set_key(&mut self, name: &str, key: &str) -> Option<Submission> {
        let i = self.find(name)?;
        matches!(self.inputs.get(i)?.1, State::Key).then(|| Submission {
            fields: self.answer(Some((i, key.to_string()))),
        })
    }

    /// The actions that can be clicked in a `hypertext[]`
    /// (`<action name=...>`), in order. Empty if there is no such element.
    pub fn actions(&self, name: &str) -> &[String] {
        match self.find(name).and_then(|i| self.inputs.get(i)) {
            Some((_, State::Hypertext(actions))) => actions,
            _ => &[],
        }
    }

    /// Clicks an action in a `hypertext[]`: the answer to send, with the
    /// element's name as `action:` and the action's name. `None` if it has no
    /// such action. A link the action also names is not opened.
    #[must_use = "Luanti sends this answer when an action is clicked"]
    pub fn click_action(&mut self, name: &str, action: &str) -> Option<Submission> {
        let i = self.find(name)?;
        self.actions(name)
            .iter()
            .any(|a| a == action)
            .then(|| Submission {
                fields: self.answer(Some((i, format!("action:{action}")))),
            })
    }

    /// Selects a row of a table or text list, counting from 1, optionally as
    /// a double click: the answer to send. `None` if there is no such table
    /// or list.
    #[must_use = "Luanti sends this answer when a row is selected"]
    pub fn select_row(&mut self, name: &str, row: usize, double_click: bool) -> Option<Submission> {
        let i = self.find(name)?;
        let State::Rows { text_list } = self.inputs.get(i)?.1 else {
            return None;
        };
        if row == 0 {
            return None;
        }
        let kind = if double_click { "DCL" } else { "CHG" };
        // a table also says the column: the first, as Ferris Luanti has no columns
        let value = if text_list {
            format!("{kind}:{row}")
        } else {
            format!("{kind}:{row}:1")
        };
        Some(Submission {
            fields: self.answer(Some((i, value))),
        })
    }

    /// Presses a button: the fields that always go, the button's name with
    /// its label as the value, and `quit` for a button that closes the form.
    /// `None` if there is no such button.
    pub fn press(&mut self, button: &str) -> Option<Submission> {
        let (name, label, exit) = self
            .buttons
            .iter()
            .rev()
            .find(|(n, _, _)| n == button)?
            .clone();
        let mut fields = BTreeMap::new();
        if exit {
            fields.insert("quit".to_string(), "true".to_string());
        }
        fields.extend(self.answer(None));
        fields.insert(name, label);
        Some(Submission { fields })
    }

    /// Presses Enter in a text field: the fields that always go, plus
    /// `key_enter` and `key_enter_field`, and, unless the formspec has
    /// `field_close_on_enter[name;false]`, `quit` (or `try_quit` with
    /// `allow_close[false]`): Enter submits and closes the form
    /// (`GUIFormSpecMenu::trySubmitClose`). This is how a sign is saved.
    /// `None` if there is no such field.
    pub fn enter(&mut self, field: &str) -> Option<Submission> {
        if !matches!(
            self.find(field).and_then(|i| self.inputs.get(i)),
            Some((_, State::Text(_)))
        ) {
            return None;
        }
        let closes = self.spec.close_on_enter.get(field).copied().unwrap_or(true);
        let mut sub = self.key("key_enter", closes);
        sub.fields
            .insert("key_enter_field".to_string(), field.to_string());
        Some(sub)
    }

    /// Presses Enter with no text field in focus: `key_enter`, and the form
    /// closes (or, with `allow_close[false]`, `try_quit`).
    pub fn key_enter(&mut self) -> Submission {
        self.key("key_enter", true)
    }

    /// Presses the up arrow: `key_up` with the fields that always go. (Chat
    /// consoles and the like use it for their history.)
    pub fn key_up(&mut self) -> Submission {
        self.key("key_up", false)
    }

    /// Presses the down arrow: `key_down`.
    pub fn key_down(&mut self) -> Submission {
        self.key("key_down", false)
    }

    fn key(&self, key: &str, closes: bool) -> Submission {
        let mut fields = self.answer(None);
        fields.insert(key.to_string(), "true".to_string());
        if closes {
            let quit = if self.spec.allow_close {
                "quit"
            } else {
                "try_quit"
            };
            fields.insert(quit.to_string(), "true".to_string());
        }
        Submission { fields }
    }

    /// Dismisses the form, as the Escape key does: just `quit`, or, if the
    /// formspec said `allow_close[false]`, the fields that always go and
    /// `try_quit`.
    pub fn close(&mut self) -> Submission {
        let mut fields = BTreeMap::new();
        if self.spec.allow_close {
            fields.insert("quit".to_string(), "true".to_string());
        } else {
            fields = self.answer(None);
            fields.insert("try_quit".to_string(), "true".to_string());
        }
        Submission { fields }
    }

    /// An answer with no button or key: only the fields that always go.
    pub fn submit(&mut self) -> Submission {
        Submission {
            fields: self.answer(None),
        }
    }
}

/// What a dropdown's choice is sent as: its text, or its number from 1.
fn dropdown_value(items: &[String], index: usize, index_event: bool) -> Option<String> {
    let item = items.get(index)?;
    Some(if index_event {
        (index + 1).to_string()
    } else {
        item.clone()
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_short_tab_header_says_which_tab_is_current() {
        let spec = super::Formspec::parse("tabheader[0,1;a;one,two;2]");
        assert!(matches!(
            spec.elements[..],
            [super::Element::TabHeader { current: 2, .. }]
        ));
    }

    #[test]
    fn an_image_button_keeps_whether_it_has_a_border() {
        let spec = super::Formspec::parse(
            "image_button[0,0;1,1;a.png;one;]\
             image_button[0,0;1,1;a.png;two;;false;false;b.png]",
        );
        let shown: Vec<_> = spec
            .elements
            .iter()
            .filter_map(|element| match element {
                super::Element::ImageButton {
                    draw_border,
                    pressed,
                    ..
                } => Some((*draw_border, pressed.as_deref())),
                _ => None,
            })
            .collect();
        assert_eq!(shown, [(true, None), (false, Some("b.png"))]);
    }

    #[test]
    fn a_plain_button_answers_with_its_translated_label() {
        // as `core.formspec_escape(core.translate("m", "Save @1", "it"))`
        let marked = "\x1b(T@m)Save \x1bFit\x1bE\x1bE";
        let text = format!(
            "button[0,0;1,1;a;{marked}]button_exit[0,1;1,1;b;{marked}]\
             image_button[0,2;1,1;x.png;c;{marked}]\
             item_image_button[0,3;1,1;air;d;{marked}]\
             dropdown[0,4;1;e;{marked};1]"
        );
        let mut form = super::Form::new(super::Formspec::parse(&text));
        for button in ["a", "b"] {
            assert_eq!(form.press(button).unwrap().fields[button], "Save it");
        }
        // Luanti translates nothing else that it sends back
        for button in ["c", "d"] {
            let answer = form.press(button).unwrap();
            assert_eq!(answer.fields[button], marked);
            assert_eq!(answer.fields["e"], marked);
        }
    }

    use super::*;
    use crate::testutil::Rng;

    fn p(x: f32, y: f32) -> Pos {
        Pos { x, y }
    }

    fn s(w: f32, h: f32) -> Size {
        Size { w, h }
    }

    #[test]
    fn a_typical_form_is_read() {
        let f = Formspec::parse(
            "formspec_version[6]size[8,4]real_coordinates[true]\n\
             label[0.5,0.5;Name:]\n\
             field[1,1;3,1;name;Your name;Alice]\n\
             checkbox[1,2;loud;Shout;true]\n\
             button[1,3;2,1;ok;OK]\n\
             button_exit[3,3;2,1;cancel;Cancel]",
        );
        assert_eq!(f.version, 6);
        assert_eq!(f.size, Some((s(8.0, 4.0), false)));
        assert!(f.real_coordinates == Some(true) && f.allow_close);
        assert_eq!(f.elements.len(), 5);
        assert_eq!(
            f.elements[1],
            Element::Field {
                pos: Some(p(1.0, 1.0)),
                size: Some(s(3.0, 1.0)),
                name: "name".into(),
                label: "Your name".into(),
                default: "Alice".into(),
                kind: FieldKind::Text,
            }
        );
        assert!(matches!(
            &f.elements[4],
            Element::Button { kind: ButtonKind::Exit, name, .. } if name == "cancel"
        ));
    }

    #[test]
    fn escapes_keep_separators_and_brackets_in_text() {
        let f = Formspec::parse(r"label[0,0;a\;b \] c\\d]label[0,1;x]");
        assert_eq!(
            f.elements[0],
            Element::Label {
                pos: p(0.0, 0.0),
                size: None,
                text: r"a;b ] c\d".into()
            }
        );
        // an escape at the very end is dropped; the rest still reads
        assert_eq!(f.elements.len(), 2);
        assert_eq!(unescape(r"a\"), "a");
    }

    #[test]
    fn old_style_fields_have_no_position() {
        let f = Formspec::parse("field[text;;${text}]");
        assert_eq!(
            f.elements[0],
            Element::Field {
                pos: None,
                size: None,
                name: "text".into(),
                label: String::new(),
                default: "${text}".into(),
                kind: FieldKind::Text,
            }
        );
    }

    #[test]
    fn containers_nest_and_unclosed_ones_are_closed_at_the_end() {
        let f = Formspec::parse(
            "container[1,1]label[0,0;a]container[2,2]label[0,0;b]container_end[]container_end[]label[5,5;c]\
             scroll_container[0,0;4,4;sb;vertical;0.1]label[0,0;d]",
        );
        assert_eq!(f.elements.len(), 3);
        let Element::Container { elements, pos } = &f.elements[0] else {
            panic!("{:?}", f.elements[0]);
        };
        assert_eq!(*pos, p(1.0, 1.0));
        assert!(
            matches!(&elements[1], Element::Container { elements: inner, .. } if inner.len() == 1)
        );
        assert!(
            matches!(&f.elements[2], Element::ScrollContainer { elements, factor: Some(_), .. } if elements.len() == 1)
        );
        // a stray end is ignored
        assert_eq!(
            Formspec::parse("container_end[]label[0,0;a]")
                .elements
                .len(),
            1
        );
    }

    #[test]
    fn nesting_is_bounded() {
        let deep = "container[0,0]".repeat(MAX_NESTING + 40);
        let f = Formspec::parse(&deep);
        let mut depth = 0;
        let mut list = &f.elements;
        while let Some(Element::Container { elements, .. }) = list.first() {
            depth += 1;
            list = elements;
        }
        assert!(depth <= MAX_NESTING, "{depth}");
    }

    #[test]
    fn elements_with_the_wrong_arguments_or_unknown_ones_are_kept_as_other() {
        let f = Formspec::parse(
            "button[1,1;ok]styled[ok;bgcolor=red]button[a,b;1,1;n;l]foo[bar]no brackets here",
        );
        assert_eq!(f.elements.len(), 4);
        for e in &f.elements {
            assert!(matches!(e, Element::Other { .. }), "{e:?}");
        }
        assert!(
            matches!(&f.elements[1], Element::Other { name, args } if name == "styled" && args.len() == 2)
        );
    }

    #[test]
    fn lists_and_rings_name_their_inventories() {
        let f = Formspec::parse(
            "list[nodemeta:1,-2,3;main;0,0;8,4;]list[current_player;main;0,5;8,1;8]listring[context;main]listring[]list[bogus:x;a;0,0;1,1]",
        );
        assert_eq!(
            f.elements[0],
            Element::List {
                location: ListLocation::Inventory(InventoryLocation::NodeMeta(V3s16 {
                    x: 1,
                    y: -2,
                    z: 3
                })),
                name: "main".into(),
                pos: p(0.0, 0.0),
                size: s(8.0, 4.0),
                start: 0,
            }
        );
        assert!(matches!(
            &f.elements[1],
            Element::List {
                start: 8,
                location: ListLocation::Inventory(InventoryLocation::CurrentPlayer),
                ..
            }
        ));
        assert_eq!(
            f.elements[2],
            Element::ListRing(Some((ListLocation::Context, "main".into())))
        );
        assert_eq!(f.elements[3], Element::ListRing(None));
        assert!(matches!(&f.elements[4], Element::Other { .. }));
    }

    #[test]
    fn current_name_is_the_context() {
        // Luanti reads `current_name` as `context` (parseList, parseListRing)
        let f = Formspec::parse("list[current_name;src;0,0;2,2;]listring[current_name;dst]");
        assert!(matches!(
            &f.elements[0],
            Element::List {
                location: ListLocation::Context,
                ..
            }
        ));
        assert_eq!(
            f.elements[1],
            Element::ListRing(Some((ListLocation::Context, "dst".into())))
        );
    }

    #[test]
    fn metadata_fills_in_default_texts() {
        let mut f =
            Formspec::parse("field[text;;${text}]label[0,0;${missing}]label[0,1;${text} too]");
        let mut meta = NodeMetadata::default();
        meta.fields.insert("text".into(), b"hello".to_vec());
        f.resolve_metadata(&meta);
        assert!(matches!(&f.elements[0], Element::Field { default, .. } if default == "hello"));
        assert!(matches!(&f.elements[1], Element::Label { text, .. } if text.is_empty()));
        // only a whole `${name}` is replaced
        assert!(matches!(&f.elements[2], Element::Label { text, .. } if text == "${text} too"));
    }

    #[test]
    fn the_prepended_formspec_comes_first_unless_refused() {
        let with = Formspec::parse_with_prepend("label[0,0;x]", "bgcolor[red]");
        assert_eq!(with.elements.len(), 2);
        let without = Formspec::parse_with_prepend("no_prepend[]label[0,0;x]", "bgcolor[red]");
        assert_eq!(without.elements.len(), 1);
        assert!(without.no_prepend);
    }

    fn sample_form() -> Form {
        Form::new(Formspec::parse(
            "size[8,8]field[1,1;3,1;name;Name;Alice]pwdfield[1,2;3,1;pw;Password]\
             textarea[1,3;3,2;notes;Notes;]checkbox[1,5;loud;Shout;true]\
             dropdown[4,1;3;color;red,green,blue;2]dropdown[4,2;3;level;a,b;;true]\
             tabheader[0,0;tabs;One,Two,Three;2;false;true]scrollbar[0,7;4,0.5;horizontal;vol;30]\
             textlist[4,3;3,2;tl;x,y,z;]table[4,5;3,2;tbl;a,b,c,d;2]\
             button[1,7;2,1;ok;OK]button_exit[3,7;2,1;done;Done]",
        ))
    }

    /// The names in an answer.
    fn names(answer: &Submission) -> Vec<&str> {
        answer.fields.keys().map(String::as_str).collect()
    }

    /// What goes with every answer: the text fields, dropdowns and
    /// scrollbars (`send` in `GUIFormSpecMenu`'s field list).
    const ALWAYS: [&str; 6] = ["color", "level", "name", "notes", "pw", "vol"];

    fn with(extra: &[&'static str]) -> Vec<&'static str> {
        let mut all: Vec<_> = ALWAYS.iter().chain(extra).copied().collect();
        all.sort_unstable();
        all
    }

    #[test]
    fn a_button_sends_the_fields_that_always_go_and_itself() {
        let mut form = sample_form();
        let sub = form.press("ok").unwrap();
        assert_eq!(names(&sub), with(&["ok"]));
        let f = &sub.fields;
        assert_eq!(f["name"], "Alice");
        assert_eq!(f["pw"], "");
        assert_eq!(f["color"], "green");
        // `level` starts on its first entry; index events give the number
        assert_eq!(f["level"], "1");
        assert_eq!(f["vol"], "VAL:30");
        assert_eq!(f["ok"], "OK");
        assert!(!sub.quits());
        assert!(form.press("done").unwrap().quits());
        assert!(form.press("nope").is_none());
        // a field without a name is only a label, and is not sent
        let mut form = Form::new(Formspec::parse(
            "field[0,0;1,1;;Label;x]textarea[0,1;1,1;;L;y]button[0,2;1,1;b;B]",
        ));
        assert_eq!(names(&form.press("b").unwrap()), ["b"]);
    }

    #[test]
    fn ticking_and_picking_send_their_input_at_once_and_only_then() {
        let mut form = sample_form();
        assert!(form.set_text("name", "Bob"));
        assert!(!form.set_text("loud", "x"));

        let sub = form.set_checked("loud", false).unwrap();
        assert_eq!(names(&sub), with(&["loud"]));
        assert_eq!(
            (&*sub.fields["loud"], &*sub.fields["name"]),
            ("false", "Bob")
        );
        assert!(!sub.quits());
        let sub = form.select_tab("tabs", 3).unwrap();
        assert_eq!(names(&sub), with(&["tabs"]));
        assert_eq!(sub.fields["tabs"], "3");
        let sub = form.select_row("tl", 2, true).unwrap();
        assert_eq!(names(&sub), with(&["tl"]));
        assert_eq!(sub.fields["tl"], "DCL:2");
        let sub = form.select_row("tbl", 1, false).unwrap();
        assert_eq!(sub.fields["tbl"], "CHG:1:1");
        // none of the four goes with a button pressed afterwards
        assert_eq!(names(&form.press("ok").unwrap()), with(&["ok"]));

        assert!(form.set_checked("name", true).is_none());
        assert!(form.select_tab("tabs", 0).is_none());
        assert!(form.select_row("nope", 1, false).is_none());
    }

    #[test]
    fn a_changed_dropdown_goes_alone_and_a_scrollbar_says_so_once() {
        let mut form = sample_form();
        // the other dropdown stays out of the answer to this change
        let sub = form.select_item("color", 3).unwrap();
        assert_eq!(names(&sub), ["color", "name", "notes", "pw", "vol"]);
        assert_eq!(sub.fields["color"], "blue");
        let sub = form.select_item("level", 2).unwrap();
        assert_eq!(names(&sub), ["level", "name", "notes", "pw", "vol"]);
        assert_eq!(sub.fields["level"], "2");
        assert!(form.select_item("color", 9).is_none());

        let sub = form.set_scroll("vol", 55).unwrap();
        assert_eq!(names(&sub), with(&[]));
        assert_eq!(sub.fields["vol"], "CHG:55");
        // later answers just give where it is, and both dropdowns
        let sub = form.press("ok").unwrap();
        assert_eq!(sub.fields["vol"], "VAL:55");
        assert_eq!(
            (&*sub.fields["color"], &*sub.fields["level"]),
            ("blue", "2")
        );
        assert!(form.set_scroll("name", 1).is_none());
    }

    #[test]
    fn keys_pressed_in_a_form_are_reported() {
        let mut form = sample_form();
        for (sub, key) in [(form.key_up(), "key_up"), (form.key_down(), "key_down")] {
            assert_eq!(names(&sub), with(&[key]));
            assert_eq!(sub.fields[key], "true");
            assert!(!sub.quits());
        }
        // Enter outside a text field submits and closes
        let sub = form.key_enter();
        assert_eq!(names(&sub), with(&["key_enter", "quit"]));
        assert!(sub.quits());
        let mut locked = Form::new(Formspec::parse("allow_close[false]field[a;;x]"));
        let sub = locked.key_enter();
        assert_eq!(names(&sub), ["a", "key_enter", "try_quit"]);
    }

    #[test]
    fn enter_and_escape_follow_luantis_rules() {
        let mut form = sample_form();
        let sub = form.enter("name").unwrap();
        assert_eq!(sub.fields["key_enter"], "true");
        assert_eq!(sub.fields["key_enter_field"], "name");
        assert_eq!(sub.fields["name"], "Alice");
        // Enter submits and closes, by default
        assert!(sub.quits());
        assert!(form.enter("loud").is_none());
        let mut stays = Form::new(Formspec::parse(
            "field_close_on_enter[a;false]field[a;;x]field[b;;y]",
        ));
        assert!(!stays.enter("a").unwrap().quits());
        assert!(stays.enter("b").unwrap().quits());
        let mut locked = Form::new(Formspec::parse("allow_close[false]field[a;;x]"));
        let sub = locked.enter("a").unwrap();
        assert_eq!(sub.fields["try_quit"], "true");
        assert!(!sub.quits());
        // escape: only `quit`
        let esc = form.close();
        assert_eq!(esc.fields.len(), 1);
        assert!(esc.quits());
        // with allow_close[false] it only asks to quit
        let mut locked = Form::new(Formspec::parse("allow_close[false]field[a;;x]"));
        let esc = locked.close();
        assert_eq!(esc.fields["try_quit"], "true");
        assert_eq!(esc.fields["a"], "x");
        assert!(!esc.quits());
    }

    #[test]
    fn a_dropdown_started_on_zero_selects_nothing_and_a_bad_number_is_ignored() {
        let mut form = Form::new(Formspec::parse(
            "dropdown[0,0;2;none;a,b;0]dropdown[0,1;2;bad;a,b;9]dropdown[0,2;2;empty;;1]",
        ));
        let f = form.submit().fields;
        assert!(!f.contains_key("none"));
        assert_eq!(f["bad"], "a");
        assert!(!f.contains_key("empty"));
    }

    #[test]
    fn inputs_inside_containers_count_and_the_last_of_a_name_wins() {
        let mut form = Form::new(Formspec::parse(
            "container[0,0]field[0,0;1,1;a;;first]container_end[]field[0,1;1,1;a;;second]",
        ));
        assert_eq!(form.submit().fields["a"], "second");
        assert!(form.set_text("a", "x"));
        assert_eq!(form.submit().fields["a"], "x");
    }

    /// The one element a formspec holds.
    fn one(text: &str) -> Element {
        let mut elements = Formspec::parse(text).elements;
        assert_eq!(elements.len(), 1, "{text}: {elements:?}");
        elements.remove(0)
    }

    fn text(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn styles_and_table_settings_are_read() {
        assert_eq!(
            one("style[a,b:hovered+pressed;BgColor= red ;noclip=true]"),
            Element::Style {
                by_type: false,
                selectors: vec!["a".into(), "b:hovered+pressed".into()],
                properties: pairs(&[("bgcolor", "red"), ("noclip", "true")]),
            }
        );
        assert!(matches!(
            one("style_type[button;border=false]"),
            Element::Style { by_type: true, .. }
        ));
        assert_eq!(
            one("tableoptions[border=false;opendepth=2;odd]"),
            Element::TableOptions(pairs(&[
                ("border", "false"),
                ("opendepth", "2"),
                ("odd", "")
            ]))
        );
        assert_eq!(
            one("tablecolumns[color;text,align=right,width=3]"),
            Element::TableColumns(vec![
                TableColumn {
                    kind: "color".into(),
                    options: vec![],
                },
                TableColumn {
                    kind: "text".into(),
                    options: pairs(&[("align", "right"), ("width", "3")]),
                },
            ])
        );
        assert_eq!(
            one("scrollbaroptions[min=-5;max=20]"),
            Element::ScrollbarOptions(pairs(&[("min", "-5"), ("max", "20")]))
        );
    }

    #[test]
    fn colors_and_backgrounds_are_read() {
        assert_eq!(
            one("bgcolor[#000;both;#fff]"),
            Element::BgColor {
                color: text("#000"),
                fullscreen: text("both"),
                fullscreen_color: text("#fff"),
            }
        );
        assert_eq!(
            one("bgcolor[;true]"),
            Element::BgColor {
                color: None,
                fullscreen: text("true"),
                fullscreen_color: None,
            }
        );
        assert_eq!(
            one("listcolors[#111;#222;#333;#444;#555]"),
            Element::ListColors {
                slot: "#111".into(),
                hovered: "#222".into(),
                border: text("#333"),
                tooltip: Some(("#444".into(), "#555".into())),
            }
        );
        assert_eq!(
            one("listimages[a.png;]"),
            Element::ListImages {
                slot: text("a.png"),
                hovered: None,
            }
        );
        assert_eq!(
            one("background[1,2;3,4;bg.png]"),
            Element::Background {
                pos: p(1.0, 2.0),
                size: s(3.0, 4.0),
                texture: "bg.png".into(),
                auto_clip: false,
                middle: None,
                nine_slice: false,
            }
        );
        assert_eq!(
            one("background9[0,0;1,1;bg.png;true;4,4]"),
            Element::Background {
                pos: p(0.0, 0.0),
                size: s(1.0, 1.0),
                texture: "bg.png".into(),
                auto_clip: true,
                middle: text("4,4"),
                nine_slice: true,
            }
        );
    }

    #[test]
    fn tooltips_focus_and_enter_after_edit_are_read() {
        let named = TooltipTarget::Element("ok".into());
        let area = TooltipTarget::Area {
            pos: p(1.0, 2.0),
            size: s(3.0, 4.0),
        };
        assert_eq!(
            one("tooltip[ok;Press\\; here]"),
            Element::Tooltip {
                target: named.clone(),
                text: "Press; here".into(),
                colors: None,
            }
        );
        assert_eq!(
            one("tooltip[1,2;3,4;Here;#000;#fff]"),
            Element::Tooltip {
                target: area.clone(),
                text: "Here".into(),
                colors: Some(("#000".into(), "#fff".into())),
            }
        );
        assert_eq!(
            one("hypertip[ok;;20;tip;<b>x</b>]"),
            Element::HyperTip {
                target: named,
                static_pos: None,
                width: 20.0,
                name: "tip".into(),
                text: "<b>x</b>".into(),
            }
        );
        assert_eq!(
            one("hypertip[1,2;3,4;5,6;20;tip;x]"),
            Element::HyperTip {
                target: area,
                static_pos: Some(p(5.0, 6.0)),
                width: 20.0,
                name: "tip".into(),
                text: "x".into(),
            }
        );
        assert_eq!(
            one("set_focus[ok;true]"),
            Element::SetFocus {
                name: "ok".into(),
                force: true,
            }
        );
        let spec = Formspec::parse("field_enter_after_edit[a;true]");
        assert!(spec.elements.is_empty());
        assert!(spec.enter_after_edit["a"]);
    }

    #[test]
    fn animated_images_models_and_key_buttons_are_read() {
        assert_eq!(
            one("animated_image[0,0;1,1;anim;a.png;4;100;3;2]"),
            Element::AnimatedImage {
                pos: p(0.0, 0.0),
                size: s(1.0, 1.0),
                name: "anim".into(),
                texture: "a.png".into(),
                frames: 4,
                frame_duration: 100,
                frame_start: 3,
                middle: text("2"),
            }
        );
        assert_eq!(
            one("model[0,0;1,1;m;x.b3d;a.png,b.png;10,20;true;false;1,5;30]"),
            Element::Model {
                pos: p(0.0, 0.0),
                size: s(1.0, 1.0),
                name: "m".into(),
                mesh: "x.b3d".into(),
                textures: vec!["a.png".into(), "b.png".into()],
                rotation: Some(p(10.0, 20.0)),
                continuous: true,
                mouse_control: false,
                frame_loop: Some((1.0, 5.0)),
                speed: Some(30.0),
            }
        );
        // the last five may be left out; the mouse works unless said not to
        assert!(matches!(
            one("model[0,0;1,1;m;x.b3d;a.png]"),
            Element::Model {
                rotation: None,
                continuous: false,
                mouse_control: true,
                frame_loop: None,
                speed: None,
                ..
            }
        ));
        assert_eq!(
            one("button_key[0,0;2,1;jump;KEY_SPACE]"),
            Element::ButtonKey {
                pos: p(0.0, 0.0),
                size: s(2.0, 1.0),
                name: "jump".into(),
                key: "KEY_SPACE".into(),
            }
        );
    }

    #[test]
    fn badly_formed_new_elements_are_kept_as_other() {
        for bad in [
            "style[a]",
            "style[a;novalue]",
            "listcolors[#111]",
            "listcolors[#111;#222;#333;#444]",
            "listimages[a]",
            "background[1;2,3;x]",
            "tooltip[ok;a;#000]",
            "hypertip[ok;;x;n;t]",
            "animated_image[0,0;1,1;a;t;many;1]",
            "model[0,0;1,1;m;x]",
            "button_key[0,0;2,1;jump]",
            "set_focus[]x[",
        ] {
            let spec = Formspec::parse(bad);
            if bad.starts_with("set_focus") {
                continue;
            }
            assert!(
                matches!(spec.elements.as_slice(), [Element::Other { .. }]),
                "{bad}: {:?}",
                spec.elements
            );
        }
    }

    #[test]
    fn animated_images_key_buttons_and_scroll_limits_shape_answers() {
        let mut form = Form::new(Formspec::parse(
            "scrollbar[0,0;4,1;horizontal;free;5000]\
             scrollbaroptions[min=10;max=20]\
             container[0,0]scrollbar[0,1;4,1;horizontal;vol;3]container_end[]\
             animated_image[0,0;1,1;anim;a.png;4;100;3]\
             animated_image[0,0;1,1;first;a.png;4;100]\
             button_key[0,0;2,1;jump;KEY_SPACE]button[0,2;1,1;ok;OK]",
        ));
        let f = form.press("ok").unwrap().fields;
        // 0 to 1000 until the formspec says otherwise, and for later bars
        assert_eq!(f["free"], "VAL:1000");
        assert_eq!(f["vol"], "VAL:10");
        assert_eq!((&*f["anim"], &*f["first"]), ("3", "1"));
        // a key goes only in the answer to its own change
        assert!(!f.contains_key("jump"));
        let sub = form.set_key("jump", "KEY_KEY_W").unwrap();
        assert_eq!(sub.fields["jump"], "KEY_KEY_W");
        assert_eq!(sub.fields["vol"], "VAL:10");
        assert!(!form.press("ok").unwrap().fields.contains_key("jump"));
        assert!(form.set_key("vol", "KEY_SPACE").is_none());
        assert_eq!(form.set_scroll("vol", 99).unwrap().fields["vol"], "CHG:20");
        assert_eq!(form.press("ok").unwrap().fields["vol"], "VAL:20");
    }

    #[test]
    fn random_garbage_never_panics() {
        let mut rng = Rng::new(0xf0e5_bec0_0000_0007);
        const BITS: [&str; 24] = [
            "style[",
            "tooltip[",
            "hypertip[",
            "model[",
            "animated_image[",
            "button_key[",
            "listcolors[",
            "tablecolumns[",
            "scrollbaroptions[",
            "background9[",
            "button[",
            "field[",
            "]",
            ";",
            ",",
            "\\",
            "container[",
            "dropdown[",
            "1,2",
            "x",
            "container_end[]",
            "list[",
            "checkbox[",
            "scrollbar[",
        ];
        for _ in 0..3000 {
            let text: String = (0..rng.below(40))
                .map(|_| BITS[rng.below(BITS.len())])
                .collect();
            let spec = Formspec::parse(&text);
            let mut form = Form::new(spec);
            let _ = form.submit();
            let _ = form.close();
        }
        // and arbitrary bytes as text
        for _ in 0..500 {
            let text = String::from_utf8_lossy(&rng.bytes(200)).into_owned();
            let _ = Form::new(Formspec::parse(&text)).submit();
        }
    }
}
